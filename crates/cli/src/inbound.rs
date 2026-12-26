//! Thin inbound format detection and parsing composition for `e-invoice`.
//!
//! Composes `e-invoice-pdf::extract_embedded_xml`, `e-invoice-xml-cii::parse_cii`, and
//! `e-invoice-xml-ubl::parse_ubl` without duplicating XML parsing or `lopdf` logic.

use std::path::Path;

use e_invoice_pdf::{DEFAULT_MAX_PDF_BYTES, ExtractedXmlAsset, extract_embedded_xml};
use e_invoice_schema::{Invoice, ParseError, ParsedInvoice};
use e_invoice_xml_cii::parse_cii;
use e_invoice_xml_ubl::parse_ubl;

use crate::cli::{InputFormat, ParseInputFormat};
use crate::error::CliError;
use crate::io::read_input_bytes;

/// Result of parsing an inbound XML (CII / UBL) or hybrid PDF/A-3b document.
#[derive(Debug, Clone)]
pub(crate) struct InboundParseResult {
    /// Canonical parsed invoice, detected profile (with hybrid PDF XMP refinement), and warnings.
    pub(crate) parsed: ParsedInvoice,
    /// Original inbound XML bytes (or bounded-decompressed XML bytes extracted from PDF).
    pub(crate) raw_xml_bytes: Vec<u8>,
    /// Embedded PDF attachment and XMP metadata when the input was a hybrid PDF.
    pub(crate) pdf_asset: Option<ExtractedXmlAsset>,
}

/// Invoice loaded from either canonical JSON or an inbound XML / hybrid PDF artifact.
#[derive(Debug, Clone)]
pub(crate) enum LoadedInvoice {
    /// Canonical EN 16931 `Invoice` `v1.0` JSON.
    Json(Box<Invoice>),
    /// Parsed inbound CII XML, UBL 2.1 XML, or hybrid PDF/A-3b.
    Inbound(Box<InboundParseResult>),
}

impl LoadedInvoice {
    /// Returns a reference to the canonical [`Invoice`].
    pub(crate) fn invoice(&self) -> &Invoice {
        match self {
            Self::Json(inv) => inv,
            Self::Inbound(res) => &res.parsed.invoice,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SniffedFormat {
    Json,
    Xml,
    Pdf,
}

/// Reads and parses an inbound CII XML, UBL 2.1 XML, or hybrid PDF/A-3b document.
pub(crate) fn parse_xml_or_pdf(
    path: &Path,
    requested: ParseInputFormat,
) -> Result<InboundParseResult, CliError> {
    let (bytes, label) = read_input_bytes(path, DEFAULT_MAX_PDF_BYTES)?;
    let format = match requested {
        ParseInputFormat::Xml => SniffedFormat::Xml,
        ParseInputFormat::Pdf => SniffedFormat::Pdf,
        ParseInputFormat::Auto => match sniff_bytes(&bytes) {
            Some(SniffedFormat::Pdf) => SniffedFormat::Pdf,
            Some(SniffedFormat::Xml) => SniffedFormat::Xml,
            Some(SniffedFormat::Json) => {
                return Err(CliError::InvalidOption(format!(
                    "`{label}` looks like JSON, but `e-invoice parse` accepts CII XML, UBL 2.1 XML, or hybrid PDF/A-3b"
                )));
            }
            None => {
                return Err(CliError::InvalidOption(format!(
                    "could not detect XML or PDF input format for `{label}`; pass `--input-format xml` or `--input-format pdf` explicitly"
                )));
            }
        },
    };

    match format {
        SniffedFormat::Xml => parse_raw_xml(bytes),
        SniffedFormat::Pdf => parse_hybrid_pdf(&bytes),
        SniffedFormat::Json => Err(CliError::InvalidOption(format!(
            "`{label}` is not an XML or PDF document"
        ))),
    }
}

/// Reads and loads an invoice from canonical JSON, CII/UBL XML, or hybrid PDF/A-3b.
pub(crate) fn load_invoice_any(
    path: &Path,
    requested: InputFormat,
) -> Result<LoadedInvoice, CliError> {
    let (bytes, label) = read_input_bytes(path, DEFAULT_MAX_PDF_BYTES)?;
    let format = match requested {
        InputFormat::Json => SniffedFormat::Json,
        InputFormat::Xml => SniffedFormat::Xml,
        InputFormat::Pdf => SniffedFormat::Pdf,
        InputFormat::Auto => sniff_bytes(&bytes).ok_or_else(|| {
            CliError::InvalidOption(format!(
                "could not detect JSON, XML, or PDF input format for `{label}`; pass `--input-format json|xml|pdf` explicitly"
            ))
        })?,
    };

    match format {
        SniffedFormat::Json => {
            let text = std::str::from_utf8(&bytes).map_err(|err| {
                CliError::InvalidOption(format!(
                    "invoice JSON from `{label}` is not valid UTF-8: {err}"
                ))
            })?;
            let invoice = serde_json::from_str(text).map_err(|source| CliError::InvoiceJson {
                path: label,
                source,
            })?;
            Ok(LoadedInvoice::Json(Box::new(invoice)))
        }
        SniffedFormat::Xml => Ok(LoadedInvoice::Inbound(Box::new(parse_raw_xml(bytes)?))),
        SniffedFormat::Pdf => Ok(LoadedInvoice::Inbound(Box::new(parse_hybrid_pdf(&bytes)?))),
    }
}

fn parse_raw_xml(xml_bytes: Vec<u8>) -> Result<InboundParseResult, CliError> {
    let parsed = parse_xml_auto(&xml_bytes)?;
    Ok(InboundParseResult {
        parsed,
        raw_xml_bytes: xml_bytes,
        pdf_asset: None,
    })
}

fn parse_hybrid_pdf(pdf_bytes: &[u8]) -> Result<InboundParseResult, CliError> {
    let asset = extract_embedded_xml(pdf_bytes)?;
    let mut parsed = parse_xml_auto(&asset.xml_bytes)?;
    asset.refine_detected_profile(&mut parsed.detected_profile);
    let raw_xml_bytes = asset.xml_bytes.clone();
    Ok(InboundParseResult {
        parsed,
        raw_xml_bytes,
        pdf_asset: Some(asset),
    })
}

/// Dispatches inbound XML strictly by root `(namespace_uri, local_name)` between `CiiParser`
/// and `UblParser` without duplicating XML parsing in `crates/cli`.
///
/// `parse_cii` stops immediately at the root opening tag on non-CII roots and returns
/// [`ParseError::UnexpectedRoot`]; all security/encoding/DTD/entity/limit errors fail fast
/// without falling through.
fn parse_xml_auto(xml_bytes: &[u8]) -> Result<ParsedInvoice, ParseError> {
    match parse_cii(xml_bytes) {
        Ok(parsed) => Ok(parsed),
        Err(ParseError::UnexpectedRoot {
            local_name,
            namespace_uri,
            ..
        }) => match parse_ubl(xml_bytes) {
            Ok(parsed) => Ok(parsed),
            Err(ParseError::UnexpectedRoot { .. }) => Err(ParseError::UnexpectedRoot {
                expected: "CII CrossIndustryInvoice or UBL 2.1 Invoice/CreditNote",
                local_name,
                namespace_uri,
            }),
            Err(ubl_err) => Err(ubl_err),
        },
        Err(cii_err) => Err(cii_err),
    }
}

/// Sniffs raw input bytes to distinguish PDF, XML, and JSON deterministically.
fn sniff_bytes(bytes: &[u8]) -> Option<SniffedFormat> {
    if bytes.starts_with(b"%PDF-") {
        return Some(SniffedFormat::Pdf);
    }

    // Route UTF-16 / UTF-32 BOMs to XML so the XML parser emits `UnsupportedEncoding`.
    if bytes.starts_with(&[0x00, 0x00, 0xFE, 0xFF])
        || bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00])
        || bytes.starts_with(&[0xFE, 0xFF])
        || bytes.starts_with(&[0xFF, 0xFE])
    {
        return Some(SniffedFormat::Xml);
    }

    // Strip optional UTF-8 BOM and leading ASCII whitespace before checking `<` vs `{`.
    let trimmed = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Some(&first) = trimmed.iter().find(|b| !b.is_ascii_whitespace()) {
        if first == b'<' {
            return Some(SniffedFormat::Xml);
        }
        if first == b'{' {
            return Some(SniffedFormat::Json);
        }
    }

    // ISO 32000-1 §7.5.2 allows `%PDF-` anywhere within the first 1,024 bytes.
    let prefix_len = bytes.len().min(1024);
    if bytes[..prefix_len].windows(5).any(|w| w == b"%PDF-") {
        return Some(SniffedFormat::Pdf);
    }

    None
}
