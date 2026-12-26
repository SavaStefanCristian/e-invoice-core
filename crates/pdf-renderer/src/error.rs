//! Structured error types returned by [`crate::PdfRenderer`] and its supporting
//! configuration, asset validation, Typst compilation, and PDF/A-3b post-processing stages.

use e_invoice_schema::ProfileId;
use thiserror::Error;

use crate::extract::PdfExtractLimitKind;

/// Structured errors returned by `crates/pdf-renderer`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RenderError {
    /// A logo or image asset uses an unsupported or prohibited format (e.g., raw PDF input).
    #[error(
        "unsupported logo/asset format `{detected}`; only PNG and SVG are permitted for PDF/A-3b"
    )]
    UnsupportedAssetFormat {
        /// Detected or declared media type / format identifier (e.g., `"application/pdf"`).
        detected: String,
    },

    /// A logo or image asset exceeds the configured maximum byte size.
    #[error("logo/asset size {size_bytes} bytes exceeds maximum allowed {max_bytes} bytes")]
    AssetTooLarge {
        /// Actual asset byte size.
        size_bytes: usize,
        /// Configured maximum permitted byte size.
        max_bytes: usize,
    },

    /// A logo or image asset exceeds the configured maximum width or height.
    #[error("logo/asset dimensions {width}x{height} exceed maximum allowed {max_dimension}px")]
    AssetDimensionsExceeded {
        /// Parsed image width in pixels/user units.
        width: u32,
        /// Parsed image height in pixels/user units.
        height: u32,
        /// Configured maximum permitted dimension on either axis.
        max_dimension: u32,
    },

    /// A logo or image asset failed structural, encoding, or sandbox validation.
    #[error("invalid logo/asset payload: {reason}")]
    InvalidAsset {
        /// Human-readable description of the validation failure.
        reason: String,
    },

    /// A [`crate::LayoutConfig`] field failed validation.
    #[error("invalid layout configuration field `{field}`: {reason}")]
    InvalidLayoutConfig {
        /// Canonical field name in [`crate::LayoutConfig`].
        field: &'static str,
        /// Explanation of the constraint violation.
        reason: String,
    },

    /// The requested [`ProfileId`] does not support hybrid PDF/A-3b XML embedding.
    #[error("profile `{profile}` does not support hybrid PDF/A-3b XML embedding")]
    HybridPdfUnsupported {
        /// Target profile identifier lacking a [`e_invoice_schema::HybridPdfSpec`].
        profile: ProfileId,
    },

    /// The supplied [`crate::EmbeddedXmlAsset`] metadata or XML payload is invalid.
    #[error("invalid embedded XML attachment field `{field}`: {reason}")]
    InvalidEmbeddedXml {
        /// Offending field on [`crate::EmbeddedXmlAsset`].
        field: &'static str,
        /// Explanation of the validation failure.
        reason: String,
    },

    /// Initializing the bundled in-memory font database failed.
    #[error("bundled font initialization failed: {reason}")]
    FontInit {
        /// Underlying initialization failure description.
        reason: String,
    },

    /// Sandboxed Typst compilation returned one or more diagnostics.
    #[error("Typst compilation failed: {diagnostics}")]
    TypstCompile {
        /// Formatted Typst compiler diagnostics.
        diagnostics: String,
    },

    /// Typst compilation exceeded the configured wall-clock execution limit.
    #[error("Typst compilation exceeded timeout of {timeout_ms} ms")]
    CompileTimeout {
        /// Configured timeout limit in milliseconds.
        timeout_ms: u64,
    },

    /// Rendered document exceeded the configured maximum page cap.
    #[error("rendered document has {page_count} pages, exceeding limit of {max_pages}")]
    PageLimitExceeded {
        /// Actual rendered page count.
        page_count: usize,
        /// Configured maximum allowed page count.
        max_pages: usize,
    },

    /// Exporting the compiled Typst document to base PDF/A-3b failed.
    #[error("PDF/A-3b export failed: {reason}")]
    PdfExport {
        /// Underlying PDF export error description.
        reason: String,
    },

    /// Post-processing the base PDF/A-3b document via `lopdf` failed.
    #[error("PDF/A-3b post-processing failed: {reason}")]
    PdfPostProcess {
        /// Underlying post-processing error description.
        reason: String,
    },

    /// Parsing or merging the Factur-X/ZUGFeRD XMP extension schema failed.
    #[error("XMP metadata merge failed: {reason}")]
    XmpMerge {
        /// Underlying XMP merge error description.
        reason: String,
    },

    /// Inbound hybrid PDF extraction exceeded a configured [`crate::PdfExtractLimits`] security bound.
    #[error("inbound PDF exceeded {limit} limit: actual {actual} > max {max}")]
    PdfExtractLimitExceeded {
        /// Which PDF extraction resource limit was exceeded.
        limit: PdfExtractLimitKind,
        /// Observed byte length, count, or depth that triggered rejection.
        actual: usize,
        /// Configured maximum permitted bound.
        max: usize,
    },

    /// Inbound PDF bytes are malformed, truncated, cyclic, or not a valid PDF document.
    #[error("invalid PDF document: {reason}")]
    InvalidPdf {
        /// Human-readable description of the PDF structural or decoding failure.
        reason: String,
    },

    /// Inbound PDF is encrypted (ISO 19005-3 PDF/A-3b forbids encryption).
    #[error("encrypted PDF documents are not supported for e-invoice XML extraction")]
    EncryptedPdf,

    /// An embedded PDF stream used an unsupported compression filter or `/DecodeParms` predictor.
    #[error(
        "unsupported PDF stream filter `{filter}` (only uncompressed and FlateDecode are permitted)"
    )]
    UnsupportedPdfFilter {
        /// Filter or decode parameter description encountered on the stream.
        filter: String,
    },

    /// Valid PDF contained no embedded e-invoice XML attachment.
    #[error("no embedded e-invoice XML attachment found in PDF")]
    MissingEmbeddedXml,

    /// PDF contained multiple candidate XML attachments and no XMP metadata disambiguated them.
    #[error("ambiguous embedded XML attachments in PDF: {}", candidates.join(", "))]
    AmbiguousEmbeddedXml {
        /// Deterministically ordered candidate attachment filenames.
        candidates: Vec<String>,
    },

    /// PDF embeds a non-invoice hybrid document (e.g., Order-X / `order-x.xml`).
    #[error(
        "unsupported embedded hybrid document type `{document_type}`{}",
        filename.as_deref().map(|f| format!(" (`{f}`)")).unwrap_or_default()
    )]
    UnsupportedEmbeddedDocument {
        /// Detected document type (e.g., `"ORDER"`).
        document_type: String,
        /// Embedded filename if known (e.g., `"order-x.xml"`).
        filename: Option<String>,
    },
}
