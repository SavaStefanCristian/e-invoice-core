//! ISO 19005-3 (PDF/A-3b) XML attachment and XMP metadata post-processor backed by `lopdf`.
//!
//! Takes a strict base PDF/A-3b document emitted by `typst-pdf` and attaches the compiled
//! EN 16931 CII XML payload with:
//! - `/EmbeddedFile` stream (`/Subtype /text#2Fxml`, `/Params << /Size ... /ModDate ... >>`)
//! - `/Filespec` dictionary (`/F`, `/UF`, `/Desc`, `/AFRelationship`, `/EF`)
//! - Catalog `/AF` array AND `/Names` -> `/EmbeddedFiles` name tree (sorted via `BTreeMap`)
//! - Uncompressed `/Metadata` XMP stream with merged Factur-X `pdfaExtension:schemas`
//! - Preserved binary header mark (`>= 4` bytes `>= 128`), trailer `/ID`, `/OutputIntents`,
//!   and embedded font subsets.

use std::collections::BTreeMap;

use jiff::civil::Date;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};

use crate::attachment::EmbeddedXmlAsset;
use crate::error::RenderError;
use crate::extract::{MAX_XMP_METADATA_BYTES, PdfExtractLimitKind, decode_stream_bounded};
use crate::xmp::merge_facturx_xmp;

/// Standard 4-byte binary header comment payload (`%âãÏÓ` once `lopdf` prepends `%`).
const DEFAULT_BINARY_MARK: [u8; 4] = [0xE2, 0xE3, 0xCF, 0xD3];

/// Attaches `embedded_xml` and merges Factur-X/ZUGFeRD XMP extension metadata into
/// `base_pdf_bytes`, returning deterministic ISO 19005-3 PDF/A-3b bytes.
pub(crate) fn finalize_hybrid_pdfa3(
    base_pdf_bytes: &[u8],
    embedded_xml: &EmbeddedXmlAsset,
    issue_date: Date,
) -> Result<Vec<u8>, RenderError> {
    let mut doc =
        Document::load_mem(base_pdf_bytes).map_err(|err| RenderError::PdfPostProcess {
            reason: format!("failed to load base PDF/A-3b document: {err}"),
        })?;

    ensure_binary_mark(&mut doc);
    ensure_trailer_id(&doc)?;

    let pdf_mod_date = format_pdf_utc_date(issue_date);
    let filespec_id = add_embedded_xml_objects(&mut doc, embedded_xml, &pdf_mod_date)?;

    let catalog_id = catalog_object_id(&doc)?;
    register_catalog_af(&mut doc, catalog_id, filespec_id)?;
    register_embedded_files_tree(&mut doc, catalog_id, &embedded_xml.filename, filespec_id)?;
    update_catalog_xmp(&mut doc, catalog_id, embedded_xml)?;

    let mut out = Vec::with_capacity(base_pdf_bytes.len() + embedded_xml.xml_bytes.len() + 4096);
    doc.save_to(&mut out)
        .map_err(|err| RenderError::PdfPostProcess {
            reason: format!("failed to serialize PDF/A-3b document: {err}"),
        })?;

    Ok(out)
}

fn ensure_binary_mark(doc: &mut Document) {
    let valid = doc.binary_mark.len() >= 4 && doc.binary_mark.iter().all(|&b| b >= 128);
    if !valid {
        doc.binary_mark = DEFAULT_BINARY_MARK.to_vec();
    }
}

fn ensure_trailer_id(doc: &Document) -> Result<(), RenderError> {
    let id_obj = doc
        .trailer
        .get(b"ID")
        .map_err(|_| RenderError::PdfPostProcess {
            reason: "base PDF/A-3b trailer is missing mandatory /ID entry".to_owned(),
        })?;
    let arr = id_obj.as_array().map_err(|_| RenderError::PdfPostProcess {
        reason: "base PDF/A-3b trailer /ID must be a two-element array".to_owned(),
    })?;
    if arr.len() != 2 {
        return Err(RenderError::PdfPostProcess {
            reason: format!(
                "base PDF/A-3b trailer /ID must have 2 elements, got {}",
                arr.len()
            ),
        });
    }
    Ok(())
}

fn format_pdf_utc_date(date: Date) -> String {
    format!(
        "D:{:04}{:02}{:02}000000Z",
        date.year(),
        date.month(),
        date.day()
    )
}

fn catalog_object_id(doc: &Document) -> Result<ObjectId, RenderError> {
    doc.trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|err| RenderError::PdfPostProcess {
            reason: format!("base PDF/A-3b trailer is missing /Root catalog reference: {err}"),
        })
}

fn add_embedded_xml_objects(
    doc: &mut Document,
    embedded_xml: &EmbeddedXmlAsset,
    pdf_mod_date: &str,
) -> Result<ObjectId, RenderError> {
    let uncompressed_size =
        i64::try_from(embedded_xml.xml_bytes.len()).map_err(|_| RenderError::PdfPostProcess {
            reason: "embedded XML payload exceeds i64 PDF integer range".to_owned(),
        })?;

    let mut params = Dictionary::new();
    params.set("Size", Object::Integer(uncompressed_size));
    params.set(
        "ModDate",
        Object::String(pdf_mod_date.as_bytes().to_vec(), StringFormat::Literal),
    );
    params.set(
        "CreationDate",
        Object::String(pdf_mod_date.as_bytes().to_vec(), StringFormat::Literal),
    );

    let mut ef_dict = Dictionary::new();
    ef_dict.set("Type", Object::Name(b"EmbeddedFile".to_vec()));
    // `lopdf` serializes `/` inside PDF names as `#2F`, producing `/Subtype /text#2Fxml`.
    ef_dict.set("Subtype", Object::Name(b"text/xml".to_vec()));
    ef_dict.set("Params", Object::Dictionary(params));

    let mut ef_stream = Stream::new(ef_dict, embedded_xml.xml_bytes.clone());
    ef_stream
        .compress()
        .map_err(|err| RenderError::PdfPostProcess {
            reason: format!("failed to compress embedded XML stream: {err}"),
        })?;
    let ef_id = doc.add_object(Object::Stream(ef_stream));

    let mut ef_refs = Dictionary::new();
    ef_refs.set("F", Object::Reference(ef_id));
    ef_refs.set("UF", Object::Reference(ef_id));

    let mut filespec = Dictionary::new();
    filespec.set("Type", Object::Name(b"Filespec".to_vec()));
    filespec.set(
        "F",
        Object::String(
            embedded_xml.filename.as_bytes().to_vec(),
            StringFormat::Literal,
        ),
    );
    filespec.set(
        "UF",
        Object::String(
            embedded_xml.filename.as_bytes().to_vec(),
            StringFormat::Literal,
        ),
    );
    filespec.set(
        "Desc",
        Object::String(
            embedded_xml.description.as_bytes().to_vec(),
            StringFormat::Literal,
        ),
    );
    filespec.set(
        "AFRelationship",
        Object::Name(embedded_xml.af_relationship.as_bytes().to_vec()),
    );
    filespec.set("EF", Object::Dictionary(ef_refs));

    Ok(doc.add_object(Object::Dictionary(filespec)))
}

fn register_catalog_af(
    doc: &mut Document,
    catalog_id: ObjectId,
    filespec_id: ObjectId,
) -> Result<(), RenderError> {
    let existing_af: Vec<Object> = {
        let catalog =
            doc.get_dictionary(catalog_id)
                .map_err(|err| RenderError::PdfPostProcess {
                    reason: format!("failed to read PDF catalog dictionary: {err}"),
                })?;
        match catalog.get(b"AF") {
            Ok(Object::Array(arr)) => arr.clone(),
            Ok(Object::Reference(af_id)) => doc
                .get_object(*af_id)
                .and_then(Object::as_array)
                .cloned()
                .map_err(|err| RenderError::PdfPostProcess {
                    reason: format!("invalid indirect /AF array on PDF catalog: {err}"),
                })?,
            _ => Vec::new(),
        }
    };

    let mut updated_af = existing_af;
    updated_af.push(Object::Reference(filespec_id));

    let catalog =
        doc.get_dictionary_mut(catalog_id)
            .map_err(|err| RenderError::PdfPostProcess {
                reason: format!("failed to mutate PDF catalog dictionary: {err}"),
            })?;
    catalog.set("AF", Object::Array(updated_af));
    Ok(())
}

fn register_embedded_files_tree(
    doc: &mut Document,
    catalog_id: ObjectId,
    filename: &str,
    filespec_id: ObjectId,
) -> Result<(), RenderError> {
    // Collect any existing /Names -> /EmbeddedFiles entries into a deterministic BTreeMap.
    let mut entries: BTreeMap<Vec<u8>, Object> = BTreeMap::new();
    let existing_names_dict: Option<Dictionary> = {
        let catalog =
            doc.get_dictionary(catalog_id)
                .map_err(|err| RenderError::PdfPostProcess {
                    reason: format!("failed to read PDF catalog dictionary: {err}"),
                })?;
        match catalog.get(b"Names") {
            Ok(Object::Dictionary(d)) => Some(d.clone()),
            Ok(Object::Reference(id)) => Some(
                doc.get_dictionary(*id)
                    .map_err(|err| RenderError::PdfPostProcess {
                        reason: format!("invalid indirect /Names dictionary: {err}"),
                    })?
                    .clone(),
            ),
            _ => None,
        }
    };

    if let Some(names_dict) = &existing_names_dict {
        let ef_tree_opt: Option<Dictionary> = match names_dict.get(b"EmbeddedFiles") {
            Ok(Object::Dictionary(d)) => Some(d.clone()),
            Ok(Object::Reference(id)) => Some(
                doc.get_dictionary(*id)
                    .map_err(|err| RenderError::PdfPostProcess {
                        reason: format!("invalid indirect /EmbeddedFiles dictionary: {err}"),
                    })?
                    .clone(),
            ),
            _ => None,
        };

        if let Some(ef_tree) = ef_tree_opt
            && let Ok(Object::Array(arr)) = ef_tree.get(b"Names")
        {
            for pair in arr.as_chunks::<2>().0 {
                if let [Object::String(k, _), val] = pair {
                    entries.insert(k.clone(), val.clone());
                }
            }
        }
    }

    entries.insert(filename.as_bytes().to_vec(), Object::Reference(filespec_id));

    let mut flat_names = Vec::with_capacity(entries.len() * 2);
    for (k, v) in entries {
        flat_names.push(Object::String(k, StringFormat::Literal));
        flat_names.push(v);
    }

    let mut ef_tree_dict = Dictionary::new();
    ef_tree_dict.set("Names", Object::Array(flat_names));
    let ef_tree_id = doc.add_object(Object::Dictionary(ef_tree_dict));

    let mut updated_names = existing_names_dict.unwrap_or_default();
    updated_names.set("EmbeddedFiles", Object::Reference(ef_tree_id));
    let names_id = doc.add_object(Object::Dictionary(updated_names));

    let catalog =
        doc.get_dictionary_mut(catalog_id)
            .map_err(|err| RenderError::PdfPostProcess {
                reason: format!("failed to mutate PDF catalog dictionary: {err}"),
            })?;
    catalog.set("Names", Object::Reference(names_id));
    Ok(())
}

fn update_catalog_xmp(
    doc: &mut Document,
    catalog_id: ObjectId,
    embedded_xml: &EmbeddedXmlAsset,
) -> Result<(), RenderError> {
    let metadata_id = doc
        .get_dictionary(catalog_id)
        .and_then(|cat| cat.get(b"Metadata"))
        .and_then(Object::as_reference)
        .map_err(|err| RenderError::XmpMerge {
            reason: format!("base PDF/A-3b catalog is missing indirect /Metadata stream: {err}"),
        })?;

    let existing_xmp_bytes = {
        let stream = doc
            .get_object(metadata_id)
            .and_then(Object::as_stream)
            .map_err(|err| RenderError::XmpMerge {
                reason: format!("catalog /Metadata object is not a PDF stream: {err}"),
            })?;
        decode_stream_bounded(
            Some(doc),
            stream,
            MAX_XMP_METADATA_BYTES,
            PdfExtractLimitKind::MaxXmpBytes,
        )
        .map_err(|err| RenderError::XmpMerge {
            reason: format!("failed to decode base XMP metadata stream: {err}"),
        })?
    };

    let existing_xmp =
        std::str::from_utf8(&existing_xmp_bytes).map_err(|_| RenderError::XmpMerge {
            reason: "base XMP metadata stream is not valid UTF-8".to_owned(),
        })?;

    let merged_xmp = merge_facturx_xmp(existing_xmp, embedded_xml)?;
    let merged_bytes = merged_xmp.into_bytes();
    let merged_len = i64::try_from(merged_bytes.len()).map_err(|_| RenderError::XmpMerge {
        reason: "merged XMP metadata stream exceeds PDF integer length".to_owned(),
    })?;

    // ISO 19005-3 requires the /Metadata stream to be uncompressed (no /Filter or /DecodeParms).
    let mut meta_dict = Dictionary::new();
    meta_dict.set("Type", Object::Name(b"Metadata".to_vec()));
    meta_dict.set("Subtype", Object::Name(b"XML".to_vec()));
    meta_dict.set("Length", Object::Integer(merged_len));

    let meta_stream = Stream::new(meta_dict, merged_bytes).with_compression(false);
    doc.objects.insert(metadata_id, Object::Stream(meta_stream));

    Ok(())
}
