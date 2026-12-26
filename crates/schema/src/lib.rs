//! Canonical EN 16931 JSON schema (`v1.0`), fixed-point decimal primitives,
//! typed EN 16931 code lists, versioned profile registry, and JSON Schema export.
//!
//! All monetary, price, quantity, and percentage types are backed strictly by
//! [`rust_decimal::Decimal`] and serialized exclusively as canonical base-10 JSON strings
//! to eliminate IEEE-754 floating-point drift.

#![deny(missing_docs)]

pub mod codes;
pub mod decimal;
pub mod diagnostic;
pub mod error;
pub mod invoice;
pub mod json_schema;
pub mod parse;
pub mod profile;
pub mod source_map;
pub mod xml;

pub use codes::{
    AllowanceChargeReasonCode, CountryCode, CurrencyCode, DocumentTypeCode,
    ElectronicAddressScheme, IdentifierScheme, PaymentMeansCode, UnitCode, VatCategoryCode,
    VatExemptionReasonCode,
};
pub use decimal::{Money, Quantity, Rate, UnitPrice};
pub use diagnostic::{Diagnostic, DiagnosticSource, Severity, ValidationReport, ValidationTier};
pub use error::{DecimalKind, SchemaError};
pub use invoice::{
    BillingPeriod, Buyer, Contact, CreditTransfer, DocumentAllowanceCharge, ElectronicAddress,
    Invoice, InvoiceLine, InvoiceNote, Item, ItemPrice, LegalIdentifier, LineAllowanceCharge,
    LineTax, MonetaryTotals, PaymentInstructions, PostalAddress, PrecedingInvoiceReference,
    SchemaVersion, Seller, StandardItemIdentifier, TaxBreakdown,
};
pub use json_schema::{invoice_json_schema, invoice_json_schema_pretty, invoice_json_schema_value};
pub use parse::{
    DEFAULT_MAX_INVOICE_LINES, DEFAULT_MAX_TEXT_NODE_BYTES, DEFAULT_MAX_XML_BYTES,
    DEFAULT_MAX_XML_DEPTH, DEFAULT_MAX_XML_EVENTS, DetectedProfile, ParseError, ParseLimitKind,
    ParseLimits, ParseWarning, ParseWarningKind, ParsedInvoice, XmlParser,
};
pub use profile::{
    HybridPdfSpec, ProfileId, ProfileOverlay, ProfileRegistry, ProfileSpec, XmlSyntax,
};
pub use source_map::{
    NoopResolver, ResolvedLocation, SourceMap, XPathResolver, normalize_xpath, rule_hint,
};
pub use xml::{CompileError, CompiledXml, XmlCompiler};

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
