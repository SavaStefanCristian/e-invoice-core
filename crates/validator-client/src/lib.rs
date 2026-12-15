//! HTTP clients and pure-Rust report parsers for local KoSIT Validator and `veraPDF`
//! compliance oracles.
//!
//! - [`KositClient`] validates CII D16B and UBL 2.1 XML against local KoSIT Validator daemons
//!   and normalizes VARL/SVRL responses into [`ValidationReport`] (`Tier2Kosit`).
//! - [`VeraPdfClient`] validates PDF/A-3b documents against `veraPDF` REST (`3b` flavour)
//!   and normalizes failed ISO 19005-3 clauses into [`ValidationReport`] (`PdfA3VeraPdf`).
//! - [`OracleClient`] composes both clients with profile-based routing via [`OracleEndpoints`].

#![deny(missing_docs)]

pub mod client;
pub mod endpoints;
pub mod error;
pub mod kosit;
pub mod kosit_report;
pub mod resolver;
pub mod verapdf;
pub mod verapdf_report;

pub use client::OracleClient;
pub use e_invoice_schema::{
    Diagnostic, DiagnosticSource, ProfileId, Severity, ValidationReport, ValidationTier,
};
pub use endpoints::{
    DEFAULT_KOSIT_FACTURX_URL, DEFAULT_KOSIT_PEPPOL_URL, DEFAULT_KOSIT_XRECHNUNG_URL,
    DEFAULT_VERAPDF_URL, ENV_KOSIT_FACTURX_URL, ENV_KOSIT_PEPPOL_URL, ENV_KOSIT_XRECHNUNG_URL,
    ENV_VERAPDF_URL, OracleEndpoints,
};
pub use error::OracleError;
pub use kosit::{KositClient, KositValidationResult};
pub use kosit_report::{
    KositAssessment, KositHealth, KositMessage, KositMessageLevel, KositReport, parse_kosit_report,
    parse_svrl,
};
pub use resolver::{NoopResolver, ResolvedLocation, XPathResolver};
pub use verapdf::{VeraPdfClient, VeraPdfValidationResult};
pub use verapdf_report::{VeraPdfInfo, VeraPdfSummary, parse_verapdf_info, parse_verapdf_report};

/// Crate version constant matching `Cargo.toml`.
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::CRATE_VERSION;

    #[test]
    fn crate_version_is_non_empty() {
        assert!(!CRATE_VERSION.is_empty());
    }
}
