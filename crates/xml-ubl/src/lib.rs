//! Deterministic OASIS UBL 2.1 `Invoice` and `CreditNote` XML compiler (with synchronized
//! `XML XPath -> RFC 6901 JSON Pointer` source maps) and hardened namespace-aware inbound parser.
//!
//! Targets EN 16931 (`en16931-ubl`), XRechnung 3.0.2 UBL (`xrechnung-3.0.2-ubl`),
//! and OpenPeppol BIS Billing 3.0 (`peppol-bis-3.0`).

#![deny(missing_docs)]

mod emit;
mod parse;
mod writer;

use e_invoice_schema::{CompileError, CompiledXml, Invoice, ProfileSpec, XmlCompiler};

pub use parse::{UblParser, parse_ubl, parse_ubl_with_limits};

/// Crate version constant matching `Cargo.toml`.
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Deterministic OASIS UBL 2.1 `Invoice` / `CreditNote` XML compiler.
#[derive(Debug, Clone, Copy, Default)]
pub struct UblCompiler;

impl UblCompiler {
    /// Creates a new [`UblCompiler`].
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl XmlCompiler for UblCompiler {
    fn compile(
        &self,
        invoice: &Invoice,
        profile: &ProfileSpec,
    ) -> Result<CompiledXml, CompileError> {
        emit::emit_ubl(invoice, profile)
    }
}

/// Compiles a canonical [`Invoice`] into deterministic OASIS UBL 2.1 XML bytes
/// and a synchronized [`e_invoice_schema::SourceMap`].
pub fn compile_ubl(invoice: &Invoice, profile: &ProfileSpec) -> Result<CompiledXml, CompileError> {
    UblCompiler::new().compile(invoice, profile)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use e_invoice_schema::{CompileError, Invoice, ProfileId, XmlCompiler, XmlSyntax};

    use super::{CRATE_VERSION, UblCompiler, compile_ubl};

    fn load_fixture(rel: &str) -> Invoice {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("fixtures")
            .join(rel);
        let raw = fs::read_to_string(&path).expect("read fixture");
        serde_json::from_str(&raw).expect("parse fixture")
    }

    #[test]
    fn crate_version_is_non_empty() {
        assert!(!CRATE_VERSION.is_empty());
    }

    #[test]
    fn rejects_cii_profile_with_syntax_mismatch() {
        let inv = load_fixture("valid/01_standard_domestic_b2b.json");
        let err = compile_ubl(&inv, ProfileId::En16931Cii.spec()).expect_err("must reject CII");
        assert_eq!(
            err,
            CompileError::SyntaxMismatch {
                expected: XmlSyntax::Ubl21,
                actual: XmlSyntax::CiiD16b,
                profile: ProfileId::En16931Cii,
            }
        );
    }

    #[test]
    fn compilation_is_byte_identical_utf8_without_bom_and_tracks_source_map() {
        let inv = load_fixture("valid/02_multi_rate_allowances_charges.json");
        let spec = ProfileId::XRechnung302Ubl.spec();
        let first = UblCompiler::new().compile(&inv, spec).expect("compile 1");
        let second = UblCompiler::new().compile(&inv, spec).expect("compile 2");

        assert_eq!(
            first.xml_bytes, second.xml_bytes,
            "UBL output must be deterministic"
        );
        assert_eq!(first.source_map, second.source_map);
        assert!(
            !first.xml_bytes.starts_with(&[0xEF, 0xBB, 0xBF]),
            "must not emit UTF-8 BOM"
        );

        let xml = first.as_xml_str().expect("valid UTF-8");
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert!(xml.contains("<ubl:Invoice "));
        assert!(xml.contains("<cbc:InvoiceTypeCode>380</cbc:InvoiceTypeCode>"));
        assert!(xml.contains(
            "<cbc:ProfileID>urn:fdc:peppol.eu:2017:poacc:billing:01:1.0</cbc:ProfileID>"
        ));

        let line2_net = first.source_map.get(
            "/Q{urn:oasis:names:specification:ubl:schema:xsd:Invoice-2}Invoice[1]/Q{urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2}InvoiceLine[2]/Q{urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2}LineExtensionAmount[1]",
        );
        assert_eq!(line2_net, Some("/lines/1/net_amount"));
    }

    #[test]
    fn credit_note_switches_root_maps_due_date_to_payment_means_and_rejects_unmappable_due_date() {
        let cn = load_fixture("valid/05_credit_note_381_preceding_ref.json");
        let compiled = compile_ubl(&cn, ProfileId::XRechnung302Ubl.spec()).expect("credit note");
        let xml = compiled.as_xml_str().expect("utf8");
        assert!(xml.contains("<ubl:CreditNote "));
        assert!(xml.contains("<cbc:CreditNoteTypeCode>381</cbc:CreditNoteTypeCode>"));
        assert!(xml.contains("<cac:CreditNoteLine>"));
        assert!(xml.contains("<cbc:CreditedQuantity unitCode=\"HUR\">2</cbc:CreditedQuantity>"));
        assert!(
            !xml.contains("<cbc:DueDate>"),
            "CreditNote must never emit root cbc:DueDate"
        );
        assert!(xml.contains("<cbc:PaymentDueDate>2026-11-18</cbc:PaymentDueDate>"));

        // CreditNote with due_date and no payment.means_code MUST return UnsupportedMapping
        let mut unmappable = cn;
        unmappable.payment = None;
        let err = compile_ubl(&unmappable, ProfileId::En16931Ubl.spec())
            .expect_err("must reject unmappable CreditNote due_date");
        assert!(matches!(
            err,
            CompileError::UnsupportedMapping {
                field: "/due_date",
                ..
            }
        ));
    }

    #[test]
    fn category_o_dual_currency_and_peppol_profile_emit_expected_elements() {
        let cat_o = load_fixture("valid/04_not_subject_to_vat_o.json");
        let compiled_o = compile_ubl(&cat_o, ProfileId::En16931Ubl.spec()).expect("cat O");
        let xml_o = compiled_o.as_xml_str().expect("utf8");
        assert!(!xml_o.contains("<cbc:Percent>"));
        assert!(xml_o.contains("<cbc:CompanyID>12/345/67890</cbc:CompanyID>"));

        let dual = load_fixture("valid/06_dual_currency_bt6_bt111.json");
        let compiled_dual = compile_ubl(&dual, ProfileId::PeppolBis30.spec()).expect("peppol dual");
        let xml_dual = compiled_dual.as_xml_str().expect("utf8");
        assert!(xml_dual.contains(
            "urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0"
        ));
        assert!(xml_dual.contains("<cbc:TaxCurrencyCode>RON</cbc:TaxCurrencyCode>"));
        assert!(xml_dual.contains("<cbc:TaxAmount currencyID=\"EUR\">190.00</cbc:TaxAmount>"));
        assert!(xml_dual.contains("<cbc:TaxAmount currencyID=\"RON\">945.25</cbc:TaxAmount>"));
    }
}
