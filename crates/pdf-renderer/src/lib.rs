//! Sandboxed, offline, deterministic Typst PDF/A-3b and SVG renderer with Factur-X / ZUGFeRD /
//! XRechnung XML attachment, ISO 19005-3 XMP extension schema merging, and bounded inbound
//! hybrid PDF XML extraction.
//!
//! All `typst*` and `lopdf` dependencies remain strictly private to this crate; callers
//! interact solely through [`PdfRenderer`], [`TypstPdfRenderer`], [`LayoutConfig`],
//! [`EmbeddedXmlAsset`], [`extract_embedded_xml`], [`extract_embedded_xml_with_limits`],
//! [`PdfExtractLimits`], [`ExtractedXmlAsset`], and [`RenderError`].

#![deny(missing_docs)]

mod attachment;
mod config;
mod error;
mod extract;
mod fonts;
mod format;
mod locale;
mod logo;
mod pdfa3;
mod renderer;
mod template;
mod world;
mod xmp;

pub use attachment::EmbeddedXmlAsset;
pub use config::{
    DEFAULT_COMPILE_TIMEOUT_MS, DEFAULT_MAX_PAGES, FontFamily, HexColor, LayoutConfig, Locale,
    MAX_FOOTER_LINE_CHARS, MAX_FOOTER_LINES, PageSize, RenderLimits, ShowColumns, TemplateId,
    layout_config_json_schema,
};
pub use error::RenderError;
pub use extract::{
    DEFAULT_MAX_DECOMPRESSED_XML_BYTES, DEFAULT_MAX_EMBEDDED_FILES, DEFAULT_MAX_PDF_BYTES,
    ExtractedXmlAsset, PdfExtractLimitKind, PdfExtractLimits, extract_embedded_xml,
    extract_embedded_xml_with_limits,
};
pub use logo::{LogoAsset, LogoFormat, MAX_LOGO_BYTES, MAX_LOGO_DIMENSION};
pub use renderer::{PdfRenderer, TypstPdfRenderer};

/// Crate version constant matching `Cargo.toml`.
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests;
