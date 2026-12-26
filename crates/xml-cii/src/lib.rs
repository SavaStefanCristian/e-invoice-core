//! Deterministic UN/CEFACT CII D16B XML compiler with synchronized
//! `XML XPath -> RFC 6901 JSON Pointer` source maps.
//!
//! Targets EN 16931 (`en16931-cii`), Factur-X 1.09.2 / ZUGFeRD 2.5.2 (`facturx-1.09.2-en16931`),
//! and XRechnung 3.0.2 CII (`xrechnung-3.0.2-cii`).

#![deny(missing_docs)]

mod emit;
mod parse;
mod writer;

use e_invoice_schema::{CompileError, CompiledXml, Invoice, ProfileSpec, XmlCompiler};

pub use parse::{CiiParser, parse_cii, parse_cii_with_limits};

/// Crate version constant matching `Cargo.toml`.
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Deterministic UN/CEFACT Cross Industry Invoice (CII D16B) XML compiler.
#[derive(Debug, Clone, Copy, Default)]
pub struct CiiCompiler;

impl CiiCompiler {
    /// Creates a new [`CiiCompiler`].
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl XmlCompiler for CiiCompiler {
    fn compile(
        &self,
        invoice: &Invoice,
        profile: &ProfileSpec,
    ) -> Result<CompiledXml, CompileError> {
        emit::emit_cii(invoice, profile)
    }
}

/// Compiles a canonical [`Invoice`] into deterministic UN/CEFACT CII D16B XML bytes
/// and a synchronized [`e_invoice_schema::SourceMap`].
pub fn compile_cii(invoice: &Invoice, profile: &ProfileSpec) -> Result<CompiledXml, CompileError> {
    CiiCompiler::new().compile(invoice, profile)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use e_invoice_schema::{CompileError, Invoice, ProfileId, XmlCompiler, XmlSyntax};

    use super::{CRATE_VERSION, CiiCompiler, compile_cii};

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
    fn rejects_ubl_profile_with_syntax_mismatch() {
        let inv = load_fixture("valid/01_standard_domestic_b2b.json");
        let err = compile_cii(&inv, ProfileId::En16931Ubl.spec()).expect_err("must reject UBL");
        assert_eq!(
            err,
            CompileError::SyntaxMismatch {
                expected: XmlSyntax::CiiD16b,
                actual: XmlSyntax::Ubl21,
                profile: ProfileId::En16931Ubl,
            }
        );
    }

    #[test]
    fn compilation_is_byte_identical_utf8_without_bom_and_tracks_source_map() {
        let inv = load_fixture("valid/02_multi_rate_allowances_charges.json");
        let spec = ProfileId::XRechnung302Cii.spec();
        let first = CiiCompiler::new().compile(&inv, spec).expect("compile 1");
        let second = CiiCompiler::new().compile(&inv, spec).expect("compile 2");

        assert_eq!(
            first.xml_bytes, second.xml_bytes,
            "CII output must be deterministic"
        );
        assert_eq!(first.source_map, second.source_map);
        assert!(
            !first.xml_bytes.starts_with(&[0xEF, 0xBB, 0xBF]),
            "must not emit UTF-8 BOM"
        );

        let xml = first.as_xml_str().expect("valid UTF-8");
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert!(
            xml.contains("urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0")
        );
        assert!(xml.contains("<ram:BusinessProcessSpecifiedDocumentContextParameter>"));

        // Verify SourceMap tracks second line item cleanly
        let line2_net = first.source_map.get(
            "/rsm:CrossIndustryInvoice/rsm:SupplyChainTradeTransaction[1]/ram:IncludedSupplyChainTradeLineItem[2]/ram:SpecifiedLineTradeSettlement[1]/ram:SpecifiedTradeSettlementLineMonetarySummation[1]/ram:LineTotalAmount[1]",
        );
        assert_eq!(line2_net, Some("/lines/1/net_amount"));
    }

    #[test]
    fn category_o_omits_rate_element_and_credit_note_uses_qdt_preceding_date() {
        let cat_o = load_fixture("valid/04_not_subject_to_vat_o.json");
        let compiled_o = compile_cii(&cat_o, ProfileId::FacturX1092En16931.spec()).expect("cat O");
        let xml_o = compiled_o.as_xml_str().expect("utf8");
        assert!(
            !xml_o.contains("RateApplicablePercent"),
            "Category O with rate_percent=None must omit RateApplicablePercent"
        );
        assert!(!xml_o.contains("BusinessProcessSpecifiedDocumentContextParameter"));

        let cn = load_fixture("valid/05_credit_note_381_preceding_ref.json");
        let compiled_cn = compile_cii(&cn, ProfileId::En16931Cii.spec()).expect("credit note");
        let xml_cn = compiled_cn.as_xml_str().expect("utf8");
        assert!(xml_cn.contains("<ram:TypeCode>381</ram:TypeCode>"));
        assert!(
            xml_cn.contains("<qdt:DateTimeString format=\"102\">20261015</qdt:DateTimeString>")
        );

        let dual = load_fixture("valid/06_dual_currency_bt6_bt111.json");
        let compiled_dual = compile_cii(&dual, ProfileId::En16931Cii.spec()).expect("dual ccy");
        let xml_dual = compiled_dual.as_xml_str().expect("utf8");
        assert!(xml_dual.contains("<ram:TaxCurrencyCode>RON</ram:TaxCurrencyCode>"));
        assert!(
            xml_dual.contains("<ram:TaxTotalAmount currencyID=\"EUR\">190.00</ram:TaxTotalAmount>")
        );
        assert!(
            xml_dual.contains("<ram:TaxTotalAmount currencyID=\"RON\">945.25</ram:TaxTotalAmount>")
        );
    }
}
