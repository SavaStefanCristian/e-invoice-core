//! Hardened, bounded embedded e-invoice XML extraction from hybrid PDF/A-3b files
//! (Factur-X / ZUGFeRD / XRechnung CII).
//!
//! Keeps `lopdf` strictly private inside `crates/pdf-renderer` and enforces hard bounds on:
//! - raw PDF input size (`max_pdf_bytes`) before parsing,
//! - `/ObjStm` decompression via a scoped RAII `thread_local!` load filter before `lopdf`
//!   unpacks object streams,
//! - embedded XML and `/Metadata` XMP decompression via incremental `flate2::read::ZlibDecoder`
//!   wrapped in `Read::take(max + 1)` (never calling unbounded `Stream::decompressed_content()`),
//! - indirect reference depth, object-graph cycle detection, `/Names -> /EmbeddedFiles`
//!   `/Kids` tree traversal, and embedded attachment counts.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fmt;
use std::io::Read;

use e_invoice_schema::{DEFAULT_MAX_XML_BYTES, DetectedProfile, ProfileId};
use flate2::read::ZlibDecoder;
use lopdf::{Dictionary, Document, LoadOptions, Object, ObjectId, Stream, decode_text_string};
use quick_xml::NsReader;
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::name::ResolveResult;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::RenderError;
use crate::xmp::FACTURX_XMP_NAMESPACE;

/// Default maximum inbound PDF payload size in bytes (25 MiB).
pub const DEFAULT_MAX_PDF_BYTES: usize = 25 * 1024 * 1024;

/// Default maximum decompressed embedded XML payload size in bytes (10 MiB, matching
/// [`e_invoice_schema::DEFAULT_MAX_XML_BYTES`]).
pub const DEFAULT_MAX_DECOMPRESSED_XML_BYTES: usize = DEFAULT_MAX_XML_BYTES;

/// Default maximum number of embedded file entries inspected in a PDF.
pub const DEFAULT_MAX_EMBEDDED_FILES: usize = 64;

/// Internal cap for decoded catalog `/Metadata` XMP streams (1 MiB).
pub(crate) const MAX_XMP_METADATA_BYTES: usize = 1024 * 1024;

/// Internal cumulative cap for decompressed `/ObjStm` object streams during PDF loading (16 MiB).
const MAX_OBJSTM_DECOMPRESSED_BYTES: usize = 16 * 1024 * 1024;

/// Internal cap on total indirect objects accepted while loading a single PDF.
const MAX_PDF_OBJECTS: usize = 200_000;

/// Maximum indirect reference resolution depth (prevents cyclic/deep chains).
const MAX_INDIRECTION_DEPTH: usize = 32;

/// Maximum `/Names -> /EmbeddedFiles` name tree nodes visited.
const MAX_NAME_TREE_NODES: usize = 1_024;

/// Maximum XML events processed while inspecting optional PDF XMP metadata.
const MAX_XMP_EVENTS: usize = 50_000;

/// Maximum XML element nesting depth while inspecting optional PDF XMP metadata.
const MAX_XMP_DEPTH: usize = 64;

/// Maximum text node byte length while inspecting optional PDF XMP metadata (64 KiB).
const MAX_XMP_TEXT_LEN: usize = 64 * 1024;

/// Legacy ZUGFeRD 2.0 XMP namespace URI.
const ZUGFERD_2_0_XMP_NAMESPACE: &str = "urn:ferd:pdfa:CrossIndustryDocument:invoice:2p0#";

/// Legacy ZUGFeRD 1.0 XMP namespace URI.
const ZUGFERD_1_0_XMP_NAMESPACE: &str = "urn:ferd:pdfa:CrossIndustryDocument:invoice:1p0#";

/// Order-X XMP namespace URI (explicitly rejected as a non-invoice hybrid document).
const ORDERX_XMP_NAMESPACE: &str = "urn:factur-x:pdfa:CrossIndustryDocument:order:1p0#";

/// Canonical Factur-X / ZUGFeRD / XRechnung embedded invoice XML filenames (case-insensitive).
const CANONICAL_INVOICE_FILENAMES: &[&str] =
    &["factur-x.xml", "zugferd-invoice.xml", "xrechnung.xml"];

/// Resource and security bounds enforced when extracting embedded XML from untrusted PDFs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PdfExtractLimits {
    /// Maximum allowed raw PDF input byte length (default: 25 MiB).
    pub max_pdf_bytes: usize,
    /// Maximum allowed decompressed embedded XML payload byte length (default: 10 MiB).
    pub max_decompressed_xml_bytes: usize,
    /// Maximum allowed number of distinct embedded files inspected in the PDF (default: 64).
    pub max_embedded_files: usize,
}

impl PdfExtractLimits {
    /// Constructs [`PdfExtractLimits`] initialized to the workspace default security bounds.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_pdf_bytes: DEFAULT_MAX_PDF_BYTES,
            max_decompressed_xml_bytes: DEFAULT_MAX_DECOMPRESSED_XML_BYTES,
            max_embedded_files: DEFAULT_MAX_EMBEDDED_FILES,
        }
    }
}

impl Default for PdfExtractLimits {
    fn default() -> Self {
        Self::new()
    }
}

/// Identifies which [`PdfExtractLimits`] or internal structural bound was exceeded while
/// extracting embedded XML from an untrusted PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PdfExtractLimitKind {
    /// Raw PDF byte size exceeded [`PdfExtractLimits::max_pdf_bytes`].
    MaxPdfBytes,
    /// Decompressed embedded XML payload exceeded [`PdfExtractLimits::max_decompressed_xml_bytes`].
    MaxDecompressedXmlBytes,
    /// Embedded attachment count exceeded [`PdfExtractLimits::max_embedded_files`].
    MaxEmbeddedFiles,
    /// Decompressed catalog `/Metadata` XMP stream exceeded internal safety cap.
    MaxXmpBytes,
    /// Decompressed `/ObjStm` object stream bytes exceeded internal safety cap.
    MaxObjStmBytes,
    /// Total PDF object count exceeded internal safety cap.
    MaxObjects,
    /// PDF indirect reference or name-tree depth exceeded internal safety cap.
    MaxObjectDepth,
}

impl PdfExtractLimitKind {
    /// Returns the canonical `snake_case` identifier for this PDF extraction limit.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MaxPdfBytes => "max_pdf_bytes",
            Self::MaxDecompressedXmlBytes => "max_decompressed_xml_bytes",
            Self::MaxEmbeddedFiles => "max_embedded_files",
            Self::MaxXmpBytes => "max_xmp_bytes",
            Self::MaxObjStmBytes => "max_objstm_bytes",
            Self::MaxObjects => "max_objects",
            Self::MaxObjectDepth => "max_object_depth",
        }
    }
}

impl fmt::Display for PdfExtractLimitKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Extracted embedded e-invoice XML payload and PDF/XMP metadata from a hybrid PDF/A-3b file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedXmlAsset {
    /// Embedded attachment filename from `/Filespec` (`/UF` or `/F`) or the `/EmbeddedFiles` tree.
    pub filename: String,
    /// Bounded-decompressed raw XML bytes extracted from the PDF `/EmbeddedFile` stream.
    pub xml_bytes: Vec<u8>,
    /// Optional PDF/A-3 `/AFRelationship` name without leading slash (e.g., `"Alternative"`).
    pub af_relationship: Option<String>,
    /// Optional Factur-X / ZUGFeRD XMP `fx:ConformanceLevel` (e.g., `"EN 16931"` or `"XRECHNUNG"`).
    pub xmp_conformance_level: Option<String>,
    /// Optional Factur-X / ZUGFeRD XMP `fx:Version` (e.g., `"1.0"` or `"3.0"`).
    pub xmp_fx_version: Option<String>,
}

impl ExtractedXmlAsset {
    /// Refines a [`DetectedProfile`] produced by an XML parser using hybrid PDF XMP metadata.
    ///
    /// Standalone CII XML carrying `BT-24 = urn:cen.eu:en16931:2017` maps to
    /// [`ProfileId::En16931Cii`]. When the XML was extracted from a hybrid PDF whose Factur-X /
    /// ZUGFeRD XMP packet declares `ConformanceLevel` = `"EN 16931"` (or `"EN16931"` / `"COMFORT"`),
    /// this promotes `detected.profile_id` to [`ProfileId::FacturX1092En16931`]. All other
    /// profiles (`XRechnung302Cii`, UBL profiles, unrecognized CIUS URNs) remain unchanged.
    pub fn refine_detected_profile(&self, detected: &mut DetectedProfile) {
        if detected.profile_id == Some(ProfileId::En16931Cii)
            && let Some(level) = self.xmp_conformance_level.as_deref()
        {
            let trimmed = level.trim();
            if trimmed.eq_ignore_ascii_case("EN 16931")
                || trimmed.eq_ignore_ascii_case("EN16931")
                || trimmed.eq_ignore_ascii_case("COMFORT")
            {
                detected.profile_id = Some(ProfileId::FacturX1092En16931);
            }
        }
    }
}

/// Extracts the embedded e-invoice XML payload and XMP metadata from a hybrid PDF/A-3b file
/// using [`PdfExtractLimits::default`].
pub fn extract_embedded_xml(pdf_bytes: &[u8]) -> Result<ExtractedXmlAsset, RenderError> {
    extract_embedded_xml_with_limits(pdf_bytes, &PdfExtractLimits::default())
}

/// Extracts the embedded e-invoice XML payload and XMP metadata from an untrusted hybrid PDF
/// enforcing explicit [`PdfExtractLimits`].
pub fn extract_embedded_xml_with_limits(
    pdf_bytes: &[u8],
    limits: &PdfExtractLimits,
) -> Result<ExtractedXmlAsset, RenderError> {
    if pdf_bytes.len() > limits.max_pdf_bytes {
        return Err(RenderError::PdfExtractLimitExceeded {
            limit: PdfExtractLimitKind::MaxPdfBytes,
            actual: pdf_bytes.len(),
            max: limits.max_pdf_bytes,
        });
    }

    validate_pdf_header(pdf_bytes)?;

    let doc = load_pdf_bounded(pdf_bytes)?;

    if doc.is_encrypted() || doc.trailer.get(b"Encrypt").is_ok() {
        return Err(RenderError::EncryptedPdf);
    }

    let catalog = resolve_catalog(&doc)?;

    // Inspect optional catalog /Metadata XMP packet with bounded decompression and NsReader.
    let xmp = extract_catalog_xmp(&doc, catalog)?;

    if let Some(doc_type) = xmp.document_type.as_deref()
        && !doc_type.eq_ignore_ascii_case("INVOICE")
    {
        return Err(RenderError::UnsupportedEmbeddedDocument {
            document_type: doc_type.to_owned(),
            filename: xmp.document_filename,
        });
    }

    // Collect embedded file candidates from Catalog /AF and /Names -> /EmbeddedFiles.
    let candidates = collect_embedded_candidates(&doc, catalog, limits.max_embedded_files)?;

    let selected = select_invoice_candidate(&candidates, xmp.document_filename.as_deref())?;

    let ef_stream = resolve_stream(&doc, selected.stream_id)?;
    let xml_bytes = decode_stream_bounded(
        Some(&doc),
        ef_stream,
        limits.max_decompressed_xml_bytes,
        PdfExtractLimitKind::MaxDecompressedXmlBytes,
    )?;

    if xml_bytes.is_empty() {
        return Err(RenderError::InvalidPdf {
            reason: format!(
                "embedded XML attachment `{}` has an empty stream",
                selected.filename
            ),
        });
    }

    Ok(ExtractedXmlAsset {
        filename: selected.filename.clone(),
        xml_bytes,
        af_relationship: selected.af_relationship.clone(),
        xmp_conformance_level: xmp.conformance_level,
        xmp_fx_version: xmp.fx_version,
    })
}

/// Validates that `%PDF-` appears within the first 1,024 bytes per ISO 32000-1 §7.5.2.
fn validate_pdf_header(pdf_bytes: &[u8]) -> Result<(), RenderError> {
    if pdf_bytes.len() < 5 {
        return Err(RenderError::InvalidPdf {
            reason: "input is too short to be a PDF document".to_owned(),
        });
    }
    let prefix_len = pdf_bytes.len().min(1024);
    let prefix = &pdf_bytes[..prefix_len];
    if !prefix.windows(5).any(|w| w == b"%PDF-") {
        return Err(RenderError::InvalidPdf {
            reason: "missing `%PDF-` header signature".to_owned(),
        });
    }
    Ok(())
}

/// Thread-local state enforcing bounded `/ObjStm` decompression and object count limits
/// during `lopdf::Document::load_mem_with_options`.
struct LoadGuardState {
    objects_seen: usize,
    total_objstm_bytes: usize,
    max_objstm_bytes: usize,
    error: Option<RenderError>,
}

thread_local! {
    static LOAD_GUARD: RefCell<Option<LoadGuardState>> = const { RefCell::new(None) };
}

/// RAII scope guard guaranteeing `LOAD_GUARD` is always reset on every exit path.
struct LoadGuardScope;

impl LoadGuardScope {
    fn enter(max_objstm_bytes: usize) -> Self {
        LOAD_GUARD.with(|cell| {
            *cell.borrow_mut() = Some(LoadGuardState {
                objects_seen: 0,
                total_objstm_bytes: 0,
                max_objstm_bytes,
                error: None,
            });
        });
        Self
    }

    fn take_error(&self) -> Option<RenderError> {
        LOAD_GUARD.with(|cell| {
            cell.borrow_mut()
                .as_mut()
                .and_then(|state| state.error.take())
        })
    }
}

impl Drop for LoadGuardScope {
    fn drop(&mut self) {
        LOAD_GUARD.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }
}

/// `lopdf` load-time filter invoked synchronously before `ObjectStream::new` runs.
///
/// Pre-decompresses `/ObjStm` streams in place using [`decode_stream_bounded`] and clears
/// their `/Filter` so `lopdf` never invokes unbounded `Stream::decompress()` on untrusted
/// object streams. Non-`ObjStm` streams are left untouched without cloning.
fn objstm_load_filter(object_id: ObjectId, object: &mut Object) -> Option<(ObjectId, Object)> {
    let should_continue = LOAD_GUARD.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return true;
        };

        if state.error.is_some() {
            return false;
        }

        state.objects_seen = state.objects_seen.saturating_add(1);
        if state.objects_seen > MAX_PDF_OBJECTS {
            state.error = Some(RenderError::PdfExtractLimitExceeded {
                limit: PdfExtractLimitKind::MaxObjects,
                actual: state.objects_seen,
                max: MAX_PDF_OBJECTS,
            });
            return false;
        }

        if let Object::Stream(stream) = object
            && stream.dict.has_type(b"ObjStm")
        {
            let remaining = state
                .max_objstm_bytes
                .saturating_sub(state.total_objstm_bytes);
            match decode_stream_bounded(
                None,
                stream,
                remaining,
                PdfExtractLimitKind::MaxObjStmBytes,
            ) {
                Ok(decompressed) => {
                    state.total_objstm_bytes =
                        state.total_objstm_bytes.saturating_add(decompressed.len());
                    stream.content = decompressed;
                    stream.dict.remove(b"Filter");
                    stream.dict.remove(b"DecodeParms");
                    return true;
                }
                Err(err) => {
                    state.error = Some(err);
                    return false;
                }
            }
        }

        true
    });

    if !should_continue {
        return None;
    }

    // Per ISO 32000-1 §7.5.7, streams cannot reside inside /ObjStm, so `lopdf` only invokes
    // `filter_func` on top-level streams (where it discards the returned `Object` and uses the
    // mutated `&mut Object` in place). Returning `Object::Null` avoids cloning large streams.
    // Non-stream objects CAN reside inside /ObjStm (where `lopdf` keeps the returned `Object`).
    if matches!(object, Object::Stream(_)) {
        Some((object_id, Object::Null))
    } else {
        Some((object_id, object.clone()))
    }
}

/// Loads `pdf_bytes` via `lopdf` with the RAII `/ObjStm` decompression and object-count guard.
fn load_pdf_bounded(pdf_bytes: &[u8]) -> Result<Document, RenderError> {
    let guard = LoadGuardScope::enter(MAX_OBJSTM_DECOMPRESSED_BYTES);
    let load_res =
        Document::load_mem_with_options(pdf_bytes, LoadOptions::with_filter(objstm_load_filter));
    let guard_err = guard.take_error();
    drop(guard);

    if let Some(err) = guard_err {
        return Err(err);
    }

    match load_res {
        Ok(doc) => Ok(doc),
        Err(lopdf::Error::Decryption(_)) => Err(RenderError::EncryptedPdf),
        Err(err) => Err(RenderError::InvalidPdf {
            reason: format!("failed to parse PDF structure: {err}"),
        }),
    }
}

/// Decodes a PDF stream enforcing a hard upper byte bound (`max_bytes`).
///
/// Only uncompressed streams and single-filter `/FlateDecode` streams without predictors
/// (`/Predictor` absent or `1`) are permitted. Never calls `lopdf::Stream::decompressed_content()`.
pub(crate) fn decode_stream_bounded(
    doc: Option<&Document>,
    stream: &Stream,
    max_bytes: usize,
    limit_kind: PdfExtractLimitKind,
) -> Result<Vec<u8>, RenderError> {
    let filters = extract_stream_filters(doc, &stream.dict)?;

    if filters.is_empty() {
        if stream.content.len() > max_bytes {
            return Err(RenderError::PdfExtractLimitExceeded {
                limit: limit_kind,
                actual: stream.content.len(),
                max: max_bytes,
            });
        }
        return Ok(stream.content.clone());
    }

    if filters.iter().any(|f| f == b"Crypt") {
        return Err(RenderError::EncryptedPdf);
    }

    if filters.len() != 1 || !(filters[0] == b"FlateDecode" || filters[0] == b"Fl") {
        let joined = filters
            .iter()
            .map(|f| String::from_utf8_lossy(f).into_owned())
            .collect::<Vec<_>>()
            .join(" -> ");
        return Err(RenderError::UnsupportedPdfFilter { filter: joined });
    }

    validate_flate_decode_parms(doc, &stream.dict)?;

    let cap = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut decoder = ZlibDecoder::new(stream.content.as_slice()).take(cap);
    let initial_cap = stream.content.len().min(max_bytes).min(64 * 1024);
    let mut out = Vec::with_capacity(initial_cap);
    let mut buf = [0u8; 8192];

    loop {
        match decoder.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let next_len = out.len().saturating_add(n);
                if next_len > max_bytes {
                    return Err(RenderError::PdfExtractLimitExceeded {
                        limit: limit_kind,
                        actual: next_len,
                        max: max_bytes,
                    });
                }
                out.extend_from_slice(&buf[..n]);
            }
            Err(err) => {
                return Err(RenderError::InvalidPdf {
                    reason: format!("corrupt FlateDecode stream: {err}"),
                });
            }
        }
    }

    Ok(out)
}

/// Extracts the ordered `/Filter` name list from a stream dictionary.
fn extract_stream_filters(
    doc: Option<&Document>,
    dict: &Dictionary,
) -> Result<Vec<Vec<u8>>, RenderError> {
    let Ok(raw_filter) = dict.get(b"Filter") else {
        return Ok(Vec::new());
    };
    let resolved = resolve_optional_object(doc, raw_filter)?;
    match resolved {
        Object::Null => Ok(Vec::new()),
        Object::Name(name) => Ok(vec![name.clone()]),
        Object::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let obj = resolve_optional_object(doc, item)?;
                match obj {
                    Object::Name(name) => out.push(name.clone()),
                    other => {
                        return Err(RenderError::InvalidPdf {
                            reason: format!(
                                "invalid entry in stream /Filter array: expected Name, got {}",
                                other.enum_variant()
                            ),
                        });
                    }
                }
            }
            Ok(out)
        }
        other => Err(RenderError::InvalidPdf {
            reason: format!(
                "invalid stream /Filter entry: expected Name or Array, got {}",
                other.enum_variant()
            ),
        }),
    }
}

/// Rejects `/DecodeParms` entries requesting image predictors (`/Predictor != 1`).
fn validate_flate_decode_parms(
    doc: Option<&Document>,
    dict: &Dictionary,
) -> Result<(), RenderError> {
    let Ok(raw_parms) = dict.get(b"DecodeParms") else {
        return Ok(());
    };
    let resolved = resolve_optional_object(doc, raw_parms)?;
    let parms_dict = match resolved {
        Object::Null => return Ok(()),
        Object::Dictionary(d) => Some(d),
        Object::Array(arr) => {
            if arr.is_empty() {
                None
            } else if arr.len() == 1 {
                match resolve_optional_object(doc, &arr[0])? {
                    Object::Null => None,
                    Object::Dictionary(d) => Some(d),
                    other => {
                        return Err(RenderError::InvalidPdf {
                            reason: format!(
                                "invalid stream /DecodeParms array entry: {}",
                                other.enum_variant()
                            ),
                        });
                    }
                }
            } else {
                return Err(RenderError::UnsupportedPdfFilter {
                    filter: "FlateDecode with multi-entry DecodeParms".to_owned(),
                });
            }
        }
        other => {
            return Err(RenderError::InvalidPdf {
                reason: format!(
                    "invalid stream /DecodeParms entry: {}",
                    other.enum_variant()
                ),
            });
        }
    };

    if let Some(d) = parms_dict
        && let Ok(pred_obj) = d.get(b"Predictor")
    {
        let resolved_pred = resolve_optional_object(doc, pred_obj)?;
        match resolved_pred {
            Object::Integer(1) => {}
            Object::Integer(p) => {
                return Err(RenderError::UnsupportedPdfFilter {
                    filter: format!("FlateDecode (Predictor={p})"),
                });
            }
            other => {
                return Err(RenderError::InvalidPdf {
                    reason: format!(
                        "invalid /DecodeParms /Predictor value: {}",
                        other.enum_variant()
                    ),
                });
            }
        }
    }

    Ok(())
}

/// Dereferences an indirect object reference if `doc` is provided, enforcing depth and cycle limits.
fn resolve_optional_object<'a>(
    doc: Option<&'a Document>,
    obj: &'a Object,
) -> Result<&'a Object, RenderError> {
    match doc {
        Some(d) => resolve_object(d, obj),
        None => match obj {
            Object::Reference(_) => Err(RenderError::InvalidPdf {
                reason: "indirect reference inside /ObjStm filter dictionary is not supported"
                    .to_owned(),
            }),
            other => Ok(other),
        },
    }
}

/// Resolves an arbitrary [`Object`] through indirect references with depth & cycle detection.
fn resolve_object<'a>(doc: &'a Document, obj: &'a Object) -> Result<&'a Object, RenderError> {
    match obj {
        Object::Reference(id) => resolve_object_id(doc, *id),
        other => Ok(other),
    }
}

/// Resolves an indirect [`ObjectId`] through any chained references with depth & cycle detection.
fn resolve_object_id(doc: &Document, mut id: ObjectId) -> Result<&Object, RenderError> {
    let mut visited = BTreeSet::new();
    let mut depth: usize = 0;

    loop {
        depth = depth.saturating_add(1);
        if depth > MAX_INDIRECTION_DEPTH {
            return Err(RenderError::PdfExtractLimitExceeded {
                limit: PdfExtractLimitKind::MaxObjectDepth,
                actual: depth,
                max: MAX_INDIRECTION_DEPTH,
            });
        }
        if !visited.insert(id) {
            return Err(RenderError::InvalidPdf {
                reason: format!("cyclic indirect object reference ({} {} R)", id.0, id.1),
            });
        }
        let obj = doc.get_object(id).map_err(|err| RenderError::InvalidPdf {
            reason: format!(
                "dangling indirect object reference ({} {} R): {err}",
                id.0, id.1
            ),
        })?;
        match obj {
            Object::Reference(next_id) => id = *next_id,
            other => return Ok(other),
        }
    }
}

/// Resolves an object (direct or indirect) as a [`Dictionary`], returning its optional indirect ID.
fn resolve_dict<'a>(
    doc: &'a Document,
    obj: &'a Object,
) -> Result<(Option<ObjectId>, &'a Dictionary), RenderError> {
    let target_id = if let Object::Reference(id) = obj {
        Some(*id)
    } else {
        None
    };
    let resolved = resolve_object(doc, obj)?;
    let dict = resolved.as_dict().map_err(|_| RenderError::InvalidPdf {
        reason: format!("expected PDF dictionary, got {}", resolved.enum_variant()),
    })?;
    Ok((target_id, dict))
}

/// Resolves a direct or indirect reference to a [`Stream`].
fn resolve_stream(doc: &Document, id: ObjectId) -> Result<&Stream, RenderError> {
    let obj = resolve_object_id(doc, id)?;
    obj.as_stream().map_err(|_| RenderError::InvalidPdf {
        reason: format!(
            "embedded file object ({} {} R) is not a PDF stream",
            id.0, id.1
        ),
    })
}

/// Resolves the document `/Root` catalog dictionary from the PDF trailer.
fn resolve_catalog(doc: &Document) -> Result<&Dictionary, RenderError> {
    let root_obj = doc
        .trailer
        .get(b"Root")
        .map_err(|_| RenderError::InvalidPdf {
            reason: "PDF trailer is missing mandatory /Root catalog reference".to_owned(),
        })?;
    let (_, catalog) = resolve_dict(doc, root_obj)?;
    Ok(catalog)
}

/// Metadata extracted from the PDF catalog's optional `/Metadata` XMP packet.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct XmpInvoiceMetadata {
    document_type: Option<String>,
    document_filename: Option<String>,
    conformance_level: Option<String>,
    fx_version: Option<String>,
}

/// Reads and parses optional Factur-X / ZUGFeRD XMP metadata from the catalog `/Metadata` stream.
fn extract_catalog_xmp(
    doc: &Document,
    catalog: &Dictionary,
) -> Result<XmpInvoiceMetadata, RenderError> {
    let Ok(meta_obj) = catalog.get(b"Metadata") else {
        return Ok(XmpInvoiceMetadata::default());
    };
    let resolved = resolve_object(doc, meta_obj)?;
    let Ok(stream) = resolved.as_stream() else {
        return Ok(XmpInvoiceMetadata::default());
    };

    let xmp_bytes = decode_stream_bounded(
        Some(doc),
        stream,
        MAX_XMP_METADATA_BYTES,
        PdfExtractLimitKind::MaxXmpBytes,
    )?;
    if xmp_bytes.is_empty() {
        return Ok(XmpInvoiceMetadata::default());
    }

    let xmp_str = std::str::from_utf8(&xmp_bytes).map_err(|_| RenderError::InvalidPdf {
        reason: "PDF catalog /Metadata XMP stream is not valid UTF-8".to_owned(),
    })?;

    parse_xmp_invoice_metadata(xmp_str)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum XmpFieldTarget {
    DocumentType,
    DocumentFileName,
    ConformanceLevel,
    Version,
}

fn is_invoice_xmp_namespace(ns: &[u8]) -> bool {
    ns == FACTURX_XMP_NAMESPACE.as_bytes()
        || ns == ZUGFERD_2_0_XMP_NAMESPACE.as_bytes()
        || ns == ZUGFERD_1_0_XMP_NAMESPACE.as_bytes()
}

fn is_orderx_xmp_namespace(ns: &[u8]) -> bool {
    ns == ORDERX_XMP_NAMESPACE.as_bytes()
}

fn match_xmp_field(local: &[u8]) -> Option<XmpFieldTarget> {
    match local {
        b"DocumentType" => Some(XmpFieldTarget::DocumentType),
        b"DocumentFileName" => Some(XmpFieldTarget::DocumentFileName),
        b"ConformanceLevel" => Some(XmpFieldTarget::ConformanceLevel),
        b"Version" => Some(XmpFieldTarget::Version),
        _ => None,
    }
}

fn apply_xmp_field(meta: &mut XmpInvoiceMetadata, target: XmpFieldTarget, raw_val: &str) {
    let trimmed = raw_val.trim();
    if trimmed.is_empty() {
        return;
    }
    match target {
        XmpFieldTarget::DocumentType => {
            if meta.document_type.is_none() {
                meta.document_type = Some(trimmed.to_owned());
            }
        }
        XmpFieldTarget::DocumentFileName => {
            if meta.document_filename.is_none() {
                meta.document_filename = Some(trimmed.to_owned());
            }
        }
        XmpFieldTarget::ConformanceLevel => {
            if meta.conformance_level.is_none() {
                meta.conformance_level = Some(trimmed.to_owned());
            }
        }
        XmpFieldTarget::Version => {
            if meta.fx_version.is_none() {
                meta.fx_version = Some(trimmed.to_owned());
            }
        }
    }
}

/// Parses Factur-X / ZUGFeRD / Order-X properties from an XMP XML packet using namespace-URI
/// matching (`quick_xml::NsReader`), handling both child elements and RDF attribute shorthand.
fn parse_xmp_invoice_metadata(xmp: &str) -> Result<XmpInvoiceMetadata, RenderError> {
    let mut reader = NsReader::from_str(xmp);
    reader.config_mut().check_end_names = true;
    reader.config_mut().expand_empty_elements = false;
    reader.config_mut().trim_text(false);

    let mut meta = XmpInvoiceMetadata::default();
    let mut events: usize = 0;
    let mut depth: usize = 0;
    let mut active_field: Option<(usize, XmpFieldTarget, String)> = None;

    loop {
        let (resolved, event) =
            reader
                .read_resolved_event()
                .map_err(|err| RenderError::InvalidPdf {
                    reason: format!("malformed PDF /Metadata XMP XML: {err}"),
                })?;

        events = events.saturating_add(1);
        if events > MAX_XMP_EVENTS {
            return Err(RenderError::PdfExtractLimitExceeded {
                limit: PdfExtractLimitKind::MaxXmpBytes,
                actual: events,
                max: MAX_XMP_EVENTS,
            });
        }

        match event {
            Event::DocType(_) => {
                return Err(RenderError::InvalidPdf {
                    reason: "forbidden DOCTYPE declaration inside PDF /Metadata XMP".to_owned(),
                });
            }
            Event::Start(ref e) => {
                depth = depth.saturating_add(1);
                if depth > MAX_XMP_DEPTH {
                    return Err(RenderError::PdfExtractLimitExceeded {
                        limit: PdfExtractLimitKind::MaxObjectDepth,
                        actual: depth,
                        max: MAX_XMP_DEPTH,
                    });
                }
                let (is_invoice_ns, is_order_ns) = match resolved {
                    ResolveResult::Bound(ns) => (
                        is_invoice_xmp_namespace(ns.as_ref()),
                        is_orderx_xmp_namespace(ns.as_ref()),
                    ),
                    _ => (false, false),
                };
                if is_order_ns {
                    apply_xmp_field(&mut meta, XmpFieldTarget::DocumentType, "ORDER");
                }
                if (is_invoice_ns || is_order_ns)
                    && let Some(target) = match_xmp_field(e.local_name().as_ref())
                    && active_field.is_none()
                {
                    active_field = Some((depth, target, String::new()));
                }
                inspect_xmp_attributes(reader.resolver(), e, &mut meta)?;
            }
            Event::Empty(ref e) => {
                let empty_depth = depth.saturating_add(1);
                if empty_depth > MAX_XMP_DEPTH {
                    return Err(RenderError::PdfExtractLimitExceeded {
                        limit: PdfExtractLimitKind::MaxObjectDepth,
                        actual: empty_depth,
                        max: MAX_XMP_DEPTH,
                    });
                }
                let is_order_ns = matches!(
                    resolved,
                    ResolveResult::Bound(ns) if is_orderx_xmp_namespace(ns.as_ref())
                );
                if is_order_ns {
                    apply_xmp_field(&mut meta, XmpFieldTarget::DocumentType, "ORDER");
                }
                inspect_xmp_attributes(reader.resolver(), e, &mut meta)?;
            }
            Event::Text(ref t) => {
                if let Some((_, _, ref mut acc)) = active_field {
                    let decoded = t.decode().map_err(|err| RenderError::InvalidPdf {
                        reason: format!("invalid UTF-8 in PDF /Metadata XMP text: {err}"),
                    })?;
                    append_xmp_text(acc, &decoded)?;
                }
            }
            Event::CData(ref c) => {
                if let Some((_, _, ref mut acc)) = active_field {
                    let decoded = c.decode().map_err(|err| RenderError::InvalidPdf {
                        reason: format!("invalid UTF-8 in PDF /Metadata XMP CDATA: {err}"),
                    })?;
                    append_xmp_text(acc, &decoded)?;
                }
            }
            Event::GeneralRef(ref r) => {
                let resolved_ref = decode_builtin_general_ref(r)?;
                if let Some((_, _, ref mut acc)) = active_field {
                    append_xmp_text(acc, &resolved_ref)?;
                }
            }
            Event::End(_) => {
                if let Some((field_depth, target, value)) = active_field.take() {
                    if field_depth == depth {
                        apply_xmp_field(&mut meta, target, &value);
                    } else {
                        active_field = Some((field_depth, target, value));
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) => {}
        }
    }

    Ok(meta)
}

fn append_xmp_text(acc: &mut String, piece: &str) -> Result<(), RenderError> {
    let next_len = acc.len().saturating_add(piece.len());
    if next_len > MAX_XMP_TEXT_LEN {
        return Err(RenderError::PdfExtractLimitExceeded {
            limit: PdfExtractLimitKind::MaxXmpBytes,
            actual: next_len,
            max: MAX_XMP_TEXT_LEN,
        });
    }
    acc.push_str(piece);
    Ok(())
}

fn decode_builtin_general_ref(r: &BytesRef<'_>) -> Result<String, RenderError> {
    let raw = r.decode().map_err(|err| RenderError::InvalidPdf {
        reason: format!("invalid UTF-8 in XMP entity reference: {err}"),
    })?;
    if let Some(ch) = r
        .resolve_char_ref()
        .map_err(|err| RenderError::InvalidPdf {
            reason: format!("invalid numeric character reference in XMP: {err}"),
        })?
    {
        return Ok(ch.to_string());
    }
    match raw.as_ref() {
        "lt" => Ok("<".to_owned()),
        "gt" => Ok(">".to_owned()),
        "amp" => Ok("&".to_owned()),
        "apos" => Ok("'".to_owned()),
        "quot" => Ok("\"".to_owned()),
        other => Err(RenderError::InvalidPdf {
            reason: format!("forbidden custom XML entity `&{other};` inside PDF /Metadata XMP"),
        }),
    }
}

fn inspect_xmp_attributes(
    resolver: &quick_xml::name::NamespaceResolver,
    e: &BytesStart<'_>,
    meta: &mut XmpInvoiceMetadata,
) -> Result<(), RenderError> {
    for attr_res in e.attributes() {
        let attr = attr_res.map_err(|err| RenderError::InvalidPdf {
            reason: format!("malformed attribute in PDF /Metadata XMP: {err}"),
        })?;
        let key_bytes = attr.key.as_ref();
        if key_bytes == b"xmlns" || key_bytes.starts_with(b"xmlns:") {
            continue;
        }
        let (resolved_ns, local) = resolver.resolve_attribute(attr.key);
        if let ResolveResult::Bound(ns) = resolved_ns {
            let is_order = is_orderx_xmp_namespace(ns.as_ref());
            if is_order {
                apply_xmp_field(meta, XmpFieldTarget::DocumentType, "ORDER");
            }
            if (is_invoice_xmp_namespace(ns.as_ref()) || is_order)
                && let Some(target) = match_xmp_field(local.as_ref())
            {
                let decoded = decode_xmp_attr_value(&attr)?;
                apply_xmp_field(meta, target, &decoded);
            }
        }
    }
    Ok(())
}

fn decode_xmp_attr_value(
    attr: &quick_xml::events::attributes::Attribute<'_>,
) -> Result<String, RenderError> {
    let raw = std::str::from_utf8(attr.value.as_ref()).map_err(|_| RenderError::InvalidPdf {
        reason: "non-UTF-8 attribute value in PDF /Metadata XMP".to_owned(),
    })?;
    if raw.len() > MAX_XMP_TEXT_LEN {
        return Err(RenderError::PdfExtractLimitExceeded {
            limit: PdfExtractLimitKind::MaxXmpBytes,
            actual: raw.len(),
            max: MAX_XMP_TEXT_LEN,
        });
    }
    // Reject custom entities inside attribute values; decode only XML 1.0 built-ins / numeric refs.
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp_idx) = rest.find('&') {
        out.push_str(&rest[..amp_idx]);
        let after_amp = &rest[amp_idx + 1..];
        let Some(semi_idx) = after_amp.find(';') else {
            return Err(RenderError::InvalidPdf {
                reason: "unterminated entity reference in PDF /Metadata XMP attribute".to_owned(),
            });
        };
        let entity = &after_amp[..semi_idx];
        match entity {
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "amp" => out.push('&'),
            "apos" => out.push('\''),
            "quot" => out.push('"'),
            num if num.starts_with('#') => {
                let code =
                    if let Some(hex) = num.strip_prefix("#x").or_else(|| num.strip_prefix("#X")) {
                        u32::from_str_radix(hex, 16)
                    } else {
                        num[1..].parse::<u32>()
                    }
                    .map_err(|_| RenderError::InvalidPdf {
                        reason: format!("invalid numeric character reference `&{entity};` in XMP"),
                    })?;
                let ch = char::from_u32(code).ok_or_else(|| RenderError::InvalidPdf {
                    reason: format!("invalid Unicode scalar `&{entity};` in XMP"),
                })?;
                out.push(ch);
            }
            other => {
                return Err(RenderError::InvalidPdf {
                    reason: format!(
                        "forbidden custom XML entity `&{other};` inside PDF /Metadata XMP attribute"
                    ),
                });
            }
        }
        rest = &after_amp[semi_idx + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[derive(Debug, Clone)]
struct EmbeddedCandidate {
    filespec_id: Option<ObjectId>,
    stream_id: ObjectId,
    filename: String,
    af_relationship: Option<String>,
    subtype: Option<String>,
}

/// Collects deduplicated embedded file candidates from Catalog `/AF` and `/Names -> /EmbeddedFiles`.
fn collect_embedded_candidates(
    doc: &Document,
    catalog: &Dictionary,
    max_embedded_files: usize,
) -> Result<Vec<EmbeddedCandidate>, RenderError> {
    let mut candidates: Vec<EmbeddedCandidate> = Vec::new();
    let mut seen_filespecs: BTreeSet<ObjectId> = BTreeSet::new();
    let mut seen_streams: BTreeSet<ObjectId> = BTreeSet::new();

    // 1. Catalog /AF (PDF/A-3 Associated Files)
    if let Ok(af_obj) = catalog.get(b"AF") {
        let resolved_af = resolve_object(doc, af_obj)?;
        if let Object::Array(entries) = resolved_af {
            for entry in entries {
                register_filespec_candidate(
                    doc,
                    entry,
                    None,
                    max_embedded_files,
                    &mut candidates,
                    &mut seen_filespecs,
                    &mut seen_streams,
                )?;
            }
        }
    }

    // 2. Catalog /Names -> /EmbeddedFiles name tree (leaf /Names and hierarchical /Kids)
    if let Ok(names_obj) = catalog.get(b"Names") {
        let (_, names_dict) = resolve_dict(doc, names_obj)?;
        if let Ok(ef_root_obj) = names_dict.get(b"EmbeddedFiles") {
            let mut visited_tree_nodes: BTreeSet<ObjectId> = BTreeSet::new();
            let mut nodes_visited: usize = 0;
            walk_embedded_files_tree(
                doc,
                ef_root_obj,
                0,
                &mut visited_tree_nodes,
                &mut nodes_visited,
                max_embedded_files,
                &mut candidates,
                &mut seen_filespecs,
                &mut seen_streams,
            )?;
        }
    }

    Ok(candidates)
}

#[allow(clippy::too_many_arguments)]
fn walk_embedded_files_tree(
    doc: &Document,
    node_obj: &Object,
    depth: usize,
    visited_nodes: &mut BTreeSet<ObjectId>,
    nodes_visited: &mut usize,
    max_embedded_files: usize,
    candidates: &mut Vec<EmbeddedCandidate>,
    seen_filespecs: &mut BTreeSet<ObjectId>,
    seen_streams: &mut BTreeSet<ObjectId>,
) -> Result<(), RenderError> {
    if depth > MAX_INDIRECTION_DEPTH {
        return Err(RenderError::PdfExtractLimitExceeded {
            limit: PdfExtractLimitKind::MaxObjectDepth,
            actual: depth,
            max: MAX_INDIRECTION_DEPTH,
        });
    }

    let (node_id, node_dict) = resolve_dict(doc, node_obj)?;
    if let Some(id) = node_id
        && !visited_nodes.insert(id)
    {
        return Err(RenderError::InvalidPdf {
            reason: format!("cyclic /EmbeddedFiles name tree node ({} {} R)", id.0, id.1),
        });
    }

    *nodes_visited = nodes_visited.saturating_add(1);
    if *nodes_visited > MAX_NAME_TREE_NODES {
        return Err(RenderError::PdfExtractLimitExceeded {
            limit: PdfExtractLimitKind::MaxObjectDepth,
            actual: *nodes_visited,
            max: MAX_NAME_TREE_NODES,
        });
    }

    if let Ok(names_obj) = node_dict.get(b"Names") {
        let resolved_names = resolve_object(doc, names_obj)?;
        if let Object::Array(pairs) = resolved_names {
            for pair in pairs.as_chunks::<2>().0 {
                let fallback_name = decode_pdf_string(&pair[0]).ok();
                register_filespec_candidate(
                    doc,
                    &pair[1],
                    fallback_name.as_deref(),
                    max_embedded_files,
                    candidates,
                    seen_filespecs,
                    seen_streams,
                )?;
            }
        }
    }

    if let Ok(kids_obj) = node_dict.get(b"Kids") {
        let resolved_kids = resolve_object(doc, kids_obj)?;
        if let Object::Array(kids) = resolved_kids {
            for kid in kids {
                walk_embedded_files_tree(
                    doc,
                    kid,
                    depth.saturating_add(1),
                    visited_nodes,
                    nodes_visited,
                    max_embedded_files,
                    candidates,
                    seen_filespecs,
                    seen_streams,
                )?;
            }
        }
    }

    Ok(())
}

fn register_filespec_candidate(
    doc: &Document,
    filespec_obj: &Object,
    tree_key_name: Option<&str>,
    max_embedded_files: usize,
    candidates: &mut Vec<EmbeddedCandidate>,
    seen_filespecs: &mut BTreeSet<ObjectId>,
    seen_streams: &mut BTreeSet<ObjectId>,
) -> Result<(), RenderError> {
    let (filespec_id, filespec_dict) = resolve_dict(doc, filespec_obj)?;

    // Deduplicate identical /Filespec registered in both /AF and /Names -> /EmbeddedFiles.
    if let Some(id) = filespec_id
        && seen_filespecs.contains(&id)
    {
        return Ok(());
    }

    // Resolve /EF dictionary -> /UF (preferred) or /F stream reference.
    let Ok(ef_obj) = filespec_dict.get(b"EF") else {
        return Ok(());
    };
    let (_, ef_dict) = resolve_dict(doc, ef_obj)?;

    let stream_ref_obj = ef_dict
        .get(b"UF")
        .or_else(|_| ef_dict.get(b"F"))
        .map_err(|_| RenderError::InvalidPdf {
            reason: "/Filespec /EF dictionary is missing /UF or /F stream reference".to_owned(),
        })?;
    let stream_id = stream_ref_obj
        .as_reference()
        .map_err(|_| RenderError::InvalidPdf {
            reason: "/Filespec /EF stream entry must be an indirect reference".to_owned(),
        })?;

    if seen_streams.contains(&stream_id) {
        if let Some(id) = filespec_id {
            seen_filespecs.insert(id);
        }
        return Ok(());
    }

    // Enforce max_embedded_files (including 0 without underflow).
    let next_count = candidates.len().saturating_add(1);
    if next_count > max_embedded_files {
        return Err(RenderError::PdfExtractLimitExceeded {
            limit: PdfExtractLimitKind::MaxEmbeddedFiles,
            actual: next_count,
            max: max_embedded_files,
        });
    }

    // Prefer /UF (Unicode filename) -> /F -> Name Tree key.
    let filename = filespec_dict
        .get(b"UF")
        .ok()
        .and_then(|o| resolve_object(doc, o).ok())
        .and_then(|o| decode_pdf_string(o).ok())
        .or_else(|| {
            filespec_dict
                .get(b"F")
                .ok()
                .and_then(|o| resolve_object(doc, o).ok())
                .and_then(|o| decode_pdf_string(o).ok())
        })
        .or_else(|| tree_key_name.map(str::to_owned))
        .unwrap_or_default();

    let af_relationship = filespec_dict
        .get(b"AFRelationship")
        .ok()
        .and_then(|o| resolve_object(doc, o).ok())
        .and_then(|o| o.as_name().ok())
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(str::to_owned);

    let ef_stream = resolve_stream(doc, stream_id)?;
    let subtype = ef_stream
        .dict
        .get(b"Subtype")
        .ok()
        .and_then(|o| resolve_object(doc, o).ok())
        .and_then(|o| o.as_name().ok())
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(str::to_owned);

    if let Some(id) = filespec_id {
        seen_filespecs.insert(id);
    }
    seen_streams.insert(stream_id);
    candidates.push(EmbeddedCandidate {
        filespec_id,
        stream_id,
        filename,
        af_relationship,
        subtype,
    });

    Ok(())
}

fn decode_pdf_string(obj: &Object) -> Result<String, RenderError> {
    decode_text_string(obj).map_err(|err| RenderError::InvalidPdf {
        reason: format!("failed to decode PDF text string: {err}"),
    })
}

/// Selects the single invoice XML candidate according to Factur-X / ZUGFeRD / XRechnung priority.
fn select_invoice_candidate<'a>(
    candidates: &'a [EmbeddedCandidate],
    xmp_filename: Option<&str>,
) -> Result<&'a EmbeddedCandidate, RenderError> {
    if candidates.is_empty() {
        return Err(RenderError::MissingEmbeddedXml);
    }

    // 1. Explicit XMP fx:DocumentFileName (highest priority).
    if let Some(target_name) = xmp_filename {
        if target_name.eq_ignore_ascii_case("order-x.xml") {
            return Err(RenderError::UnsupportedEmbeddedDocument {
                document_type: "ORDER".to_owned(),
                filename: Some(target_name.to_owned()),
            });
        }
        let matches: Vec<&EmbeddedCandidate> = candidates
            .iter()
            .filter(|c| c.filename.eq_ignore_ascii_case(target_name))
            .collect();
        return match matches.as_slice() {
            [only] => Ok(only),
            [] => Err(RenderError::MissingEmbeddedXml),
            many => Err(RenderError::AmbiguousEmbeddedXml {
                candidates: sorted_candidate_names(many),
            }),
        };
    }

    // 2. Canonical Factur-X / ZUGFeRD / XRechnung filenames.
    let canonical_matches: Vec<&EmbeddedCandidate> = candidates
        .iter()
        .filter(|c| {
            CANONICAL_INVOICE_FILENAMES
                .iter()
                .any(|name| c.filename.eq_ignore_ascii_case(name))
        })
        .collect();
    match canonical_matches.as_slice() {
        [only] => return Ok(only),
        many if many.len() > 1 => {
            return Err(RenderError::AmbiguousEmbeddedXml {
                candidates: sorted_candidate_names(many),
            });
        }
        _ => {}
    }

    // 3. Explicit rejection of Order-X attachment.
    if let Some(order_x) = candidates
        .iter()
        .find(|c| c.filename.eq_ignore_ascii_case("order-x.xml"))
    {
        return Err(RenderError::UnsupportedEmbeddedDocument {
            document_type: "ORDER".to_owned(),
            filename: Some(order_x.filename.clone()),
        });
    }

    // 4. Unambiguous single XML attachment fallback (by /Subtype or `.xml` extension).
    let xml_matches: Vec<&EmbeddedCandidate> =
        candidates.iter().filter(|c| is_xml_candidate(c)).collect();
    match xml_matches.as_slice() {
        [only] => Ok(only),
        [] => Err(RenderError::MissingEmbeddedXml),
        many => Err(RenderError::AmbiguousEmbeddedXml {
            candidates: sorted_candidate_names(many),
        }),
    }
}

fn is_xml_candidate(c: &EmbeddedCandidate) -> bool {
    let subtype_is_xml = c.subtype.as_deref().is_some_and(|st| {
        st.eq_ignore_ascii_case("text/xml") || st.eq_ignore_ascii_case("application/xml")
    });
    let name_is_xml = c.filename.to_ascii_lowercase().ends_with(".xml");
    subtype_is_xml || name_is_xml
}

fn sorted_candidate_names(matches: &[&EmbeddedCandidate]) -> Vec<String> {
    let mut names: Vec<String> = matches
        .iter()
        .map(|c| {
            if c.filename.is_empty() {
                match c.filespec_id {
                    Some((num, gen_num)) => format!("<unnamed:{num}:{gen_num}>"),
                    None => format!("<unnamed:stream:{}:{}>", c.stream_id.0, c.stream_id.1),
                }
            } else {
                c.filename.clone()
            }
        })
        .collect();
    names.sort();
    names
}
