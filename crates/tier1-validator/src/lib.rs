//! Pure-Rust Tier-1 preflight structural, arithmetic, VAT category, code-list, and
//! CIUS profile validator for canonical EN 16931 invoices (`v1.0`).
//!
//! Operates completely offline with zero JVM, Docker, or network dependencies, emitting
//! deterministic [`ValidationReport`] instances (`ValidationTier::Tier1Rust`) with exact
//! EN 16931 / XRechnung / Peppol `rule_id`s and RFC 6901 `json_pointer`s.

#![deny(missing_docs)]

mod arithmetic;
mod iban;
mod profile;
mod structural;
mod vat;

use std::collections::BTreeSet;

use e_invoice_schema::{
    Diagnostic, DiagnosticSource, Invoice, ProfileId, ProfileSpec, Severity, ValidationReport,
    ValidationTier, rule_hint,
};

/// Crate version constant matching `Cargo.toml`.
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Pure-Rust stateless Tier-1 preflight validator.
#[derive(Debug, Clone, Copy, Default)]
pub struct Tier1Validator;

impl Tier1Validator {
    /// Creates a new [`Tier1Validator`].
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Validates `invoice` against base EN 16931 rules and the profile overlay in `profile`.
    #[must_use]
    pub fn validate(&self, invoice: &Invoice, profile: &ProfileSpec) -> ValidationReport {
        let mut sink = DiagnosticSink::new();

        structural::check_structural(invoice, profile, &mut sink);
        arithmetic::check_arithmetic(invoice, profile, &mut sink);
        vat::check_vat_categories(invoice, profile, &mut sink);
        profile::check_profile_overlay(invoice, profile, &mut sink);

        ValidationReport::new(
            profile.id,
            ValidationTier::Tier1Rust,
            sink.into_diagnostics(),
        )
    }
}

/// Validates `invoice` against the registered [`ProfileSpec`] for `profile` using [`Tier1Validator`].
#[must_use]
pub fn validate_invoice(invoice: &Invoice, profile: ProfileId) -> ValidationReport {
    Tier1Validator::new().validate(invoice, profile.spec())
}

/// Internal accumulator producing deterministic diagnostics enriched with [`rule_hint`].
pub(crate) struct DiagnosticSink {
    diagnostics: Vec<Diagnostic>,
    emitted_once: BTreeSet<(String, String)>,
}

impl DiagnosticSink {
    fn new() -> Self {
        Self {
            diagnostics: Vec::new(),
            emitted_once: BTreeSet::new(),
        }
    }

    pub(crate) fn push(
        &mut self,
        rule_id: &str,
        severity: Severity,
        json_pointer: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.diagnostics.push(Diagnostic {
            rule_id: rule_id.to_owned(),
            severity,
            json_pointer: Some(json_pointer.into()),
            xml_xpath: None,
            message: message.into(),
            hint: rule_hint(rule_id).map(str::to_owned),
            source: DiagnosticSource::Tier1,
        });
    }

    pub(crate) fn error(
        &mut self,
        rule_id: &str,
        json_pointer: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.push(rule_id, Severity::Error, json_pointer, message);
    }

    pub(crate) fn error_once(
        &mut self,
        rule_id: &str,
        json_pointer: impl Into<String>,
        message: impl Into<String>,
    ) {
        let ptr = json_pointer.into();
        if self.emitted_once.insert((rule_id.to_owned(), ptr.clone())) {
            self.error(rule_id, ptr, message);
        }
    }

    pub(crate) fn warning(
        &mut self,
        rule_id: &str,
        json_pointer: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.push(rule_id, Severity::Warning, json_pointer, message);
    }

    fn into_diagnostics(self) -> Vec<Diagnostic> {
        self.diagnostics
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::str::FromStr;

    use e_invoice_schema::{
        AllowanceChargeReasonCode, CountryCode, DocumentAllowanceCharge, DocumentTypeCode,
        ElectronicAddress, ElectronicAddressScheme, Invoice, LineAllowanceCharge, Money, ProfileId,
        Quantity, Rate, Severity, UnitCode, UnitPrice, ValidationTier, VatCategoryCode,
    };

    use super::{CRATE_VERSION, Tier1Validator, validate_invoice};

    fn load_fixture(rel: &str) -> Invoice {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("fixtures")
            .join(rel);
        let raw = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read fixture {}: {e}", path.display()));
        serde_json::from_str(&raw)
            .unwrap_or_else(|e| panic!("failed to parse fixture {}: {e}", path.display()))
    }

    #[test]
    fn crate_version_is_non_empty() {
        assert!(!CRATE_VERSION.is_empty());
    }

    #[test]
    fn all_six_valid_golden_fixtures_pass_en16931_and_facturx() {
        let fixtures = [
            "valid/01_standard_domestic_b2b.json",
            "valid/02_multi_rate_allowances_charges.json",
            "valid/03_eu_reverse_charge_ae.json",
            "valid/04_not_subject_to_vat_o.json",
            "valid/05_credit_note_381_preceding_ref.json",
            "valid/06_dual_currency_bt6_bt111.json",
        ];

        for fixture in fixtures {
            let invoice = load_fixture(fixture);
            for profile in [
                ProfileId::En16931Cii,
                ProfileId::En16931Ubl,
                ProfileId::FacturX1092En16931,
            ] {
                let report = validate_invoice(&invoice, profile);
                assert!(
                    report.is_valid(),
                    "{fixture} should pass Tier-1 for {profile}, diagnostics: {:?}",
                    report.diagnostics
                );
                assert_eq!(report.tier, ValidationTier::Tier1Rust);
                assert_eq!(report.profile, profile);
            }
        }
    }

    #[test]
    fn peppol_passes_valid_fixtures_enforces_cl008_and_german_domestic_de_r_014() {
        for fixture in [
            "valid/01_standard_domestic_b2b.json",
            "valid/02_multi_rate_allowances_charges.json",
            "valid/03_eu_reverse_charge_ae.json",
            "valid/05_credit_note_381_preceding_ref.json",
            "valid/06_dual_currency_bt6_bt111.json",
        ] {
            let invoice = load_fixture(fixture);
            let report = validate_invoice(&invoice, ProfileId::PeppolBis30);
            assert!(
                report.is_valid(),
                "{fixture} should pass Tier-1 for PeppolBis30, diagnostics: {:?}",
                report.diagnostics
            );
            assert_eq!(report.tier, ValidationTier::Tier1Rust);
            assert_eq!(report.profile, ProfileId::PeppolBis30);
        }

        // EM electronic address scheme fails PEPPOL-EN16931-CL008 on PeppolBis30
        // while remaining valid on EN 16931, Factur-X, and XRechnung.
        let mut with_em = load_fixture("valid/01_standard_domestic_b2b.json");
        with_em.seller.electronic_address = Some(ElectronicAddress {
            scheme_id: ElectronicAddressScheme::EM,
            value: "billing@nordlicht-example.invalid".to_owned(),
        });
        with_em.buyer.electronic_address = Some(ElectronicAddress {
            scheme_id: ElectronicAddressScheme::EM,
            value: "ap@helios-example.invalid".to_owned(),
        });
        let peppol_em = validate_invoice(&with_em, ProfileId::PeppolBis30);
        assert!(!peppol_em.is_valid());
        assert!(peppol_em.diagnostics.iter().any(|d| {
            d.rule_id == "PEPPOL-EN16931-CL008"
                && d.json_pointer.as_deref() == Some("/seller/electronic_address/scheme_id")
                && d.hint.is_some()
        }));
        assert!(peppol_em.diagnostics.iter().any(|d| {
            d.rule_id == "PEPPOL-EN16931-CL008"
                && d.json_pointer.as_deref() == Some("/buyer/electronic_address/scheme_id")
                && d.hint.is_some()
        }));
        for non_peppol in [
            ProfileId::En16931Cii,
            ProfileId::En16931Ubl,
            ProfileId::FacturX1092En16931,
            ProfileId::XRechnung302Cii,
            ProfileId::XRechnung302Ubl,
        ] {
            let rep = validate_invoice(&with_em, non_peppol);
            assert!(
                rep.is_valid(),
                "EM scheme must remain valid on {non_peppol}: {:?}",
                rep.diagnostics
            );
        }

        // Fixture 04 (DE -> DE, Category O, tax_breakdown[0].rate_percent = None) triggers DE-R-014
        let cat_o = load_fixture("valid/04_not_subject_to_vat_o.json");
        let rep_de = validate_invoice(&cat_o, ProfileId::PeppolBis30);
        assert!(!rep_de.is_valid());
        let de_r_014 = rep_de
            .diagnostics
            .iter()
            .find(|d| d.rule_id == "DE-R-014")
            .unwrap_or_else(|| panic!("expected DE-R-014, got: {:?}", rep_de.diagnostics));
        assert_eq!(
            de_r_014.json_pointer.as_deref(),
            Some("/tax_breakdown/0/rate_percent")
        );
        assert!(de_r_014.hint.is_some());

        // Passing variant 1: DE -> DE Category O with BG-23 rate_percent = 0.00 (line rate stays None)
        let mut cat_o_bt119 = cat_o.clone();
        cat_o_bt119.tax_breakdown[0].rate_percent = Some(Rate::from_str("0.00").expect("0.00"));
        let rep_bt119 = validate_invoice(&cat_o_bt119, ProfileId::PeppolBis30);
        assert!(
            rep_bt119.is_valid(),
            "Peppol DE->DE Category O with BT-119=0.00 should pass: {:?}",
            rep_bt119.diagnostics
        );

        // Passing variant 2: cross-border DE -> FR Category O with BG-23 rate_percent = None
        let mut cat_o_xborder = cat_o;
        cat_o_xborder.buyer.address.country_code = CountryCode::FR;
        let rep_xborder = validate_invoice(&cat_o_xborder, ProfileId::PeppolBis30);
        assert!(
            rep_xborder.is_valid(),
            "Peppol cross-border DE->FR Category O with BT-119=null should pass: {:?}",
            rep_xborder.diagnostics
        );
    }

    #[test]
    fn xrechnung_passes_valid_fixtures_and_flags_br_de_14_on_category_o_without_bt119() {
        for fixture in [
            "valid/01_standard_domestic_b2b.json",
            "valid/02_multi_rate_allowances_charges.json",
            "valid/03_eu_reverse_charge_ae.json",
            "valid/05_credit_note_381_preceding_ref.json",
            "valid/06_dual_currency_bt6_bt111.json",
        ] {
            let invoice = load_fixture(fixture);
            for profile in [ProfileId::XRechnung302Cii, ProfileId::XRechnung302Ubl] {
                let report = validate_invoice(&invoice, profile);
                assert!(
                    report.is_valid(),
                    "{fixture} should pass Tier-1 for {profile}, diagnostics: {:?}",
                    report.diagnostics
                );
            }
        }

        // Fixture 04 (Category O with tax_breakdown[0].rate_percent = None) triggers BR-DE-14 on XRechnung
        let cat_o = load_fixture("valid/04_not_subject_to_vat_o.json");
        for profile in [ProfileId::XRechnung302Cii, ProfileId::XRechnung302Ubl] {
            let report = validate_invoice(&cat_o, profile);
            assert!(!report.is_valid());
            let de14 = report
                .diagnostics
                .iter()
                .find(|d| d.rule_id == "BR-DE-14")
                .unwrap_or_else(|| panic!("expected BR-DE-14, got: {:?}", report.diagnostics));
            assert_eq!(
                de14.json_pointer.as_deref(),
                Some("/tax_breakdown/0/rate_percent")
            );
        }

        // In-memory XRechnung Category O variant with BG-23 rate = 0.00 (and line rate = None) passes!
        let mut cat_o_xr = cat_o;
        cat_o_xr.tax_breakdown[0].rate_percent = Some(Rate::from_str("0.00").expect("0.00"));
        for profile in [ProfileId::XRechnung302Cii, ProfileId::XRechnung302Ubl] {
            let report = validate_invoice(&cat_o_xr, profile);
            assert!(
                report.is_valid(),
                "XRechnung Category O with BG-23 rate 0.00 should pass Tier-1 for {profile}, diagnostics: {:?}",
                report.diagnostics
            );
        }
    }

    #[test]
    fn all_six_negative_compliance_fixtures_emit_exact_rule_id_and_json_pointer() {
        let cases = [
            (
                "invalid/compliance/01_br_co_15_tax_inclusive_mismatch.json",
                ProfileId::En16931Ubl,
                "BR-CO-15",
                "/totals/tax_inclusive_amount",
            ),
            (
                "invalid/compliance/02_br_co_10_line_net_total_mismatch.json",
                ProfileId::En16931Cii,
                "BR-CO-10",
                "/totals/line_net_total",
            ),
            (
                "invalid/compliance/03_br_o_05_category_o_with_rate.json",
                ProfileId::En16931Cii,
                "BR-O-05",
                "/lines/0/tax/rate_percent",
            ),
            (
                "invalid/compliance/04_br_de_15_missing_buyer_reference.json",
                ProfileId::XRechnung302Ubl,
                "BR-DE-15",
                "/buyer_reference",
            ),
            (
                "invalid/compliance/05_br_de_2_missing_seller_contact.json",
                ProfileId::XRechnung302Cii,
                "BR-DE-2",
                "/seller/contact",
            ),
            (
                "invalid/compliance/06_peppol_r010_missing_buyer_eas.json",
                ProfileId::PeppolBis30,
                "PEPPOL-EN16931-R010",
                "/buyer/electronic_address",
            ),
        ];

        for (fixture, profile, expected_rule, expected_ptr) in cases {
            let invoice = load_fixture(fixture);
            let report = validate_invoice(&invoice, profile);
            assert!(
                !report.is_valid(),
                "{fixture} must fail Tier-1 for {profile}"
            );
            let diag = report
                .diagnostics
                .iter()
                .find(|d| d.rule_id == expected_rule)
                .unwrap_or_else(|| {
                    panic!(
                        "{fixture}: expected rule `{expected_rule}`, got: {:?}",
                        report.diagnostics
                    )
                });
            assert_eq!(diag.severity, Severity::Error);
            assert_eq!(
                diag.json_pointer.as_deref(),
                Some(expected_ptr),
                "{fixture}: wrong json_pointer for {expected_rule}"
            );
            assert!(
                diag.hint.is_some(),
                "{fixture}: expected actionable hint for {expected_rule}"
            );
        }
    }

    #[test]
    fn repeating_decimal_base_quantity_computes_qty_mul_price_before_div() {
        // 3 * (10.00 / 3) would truncate if dividing first; (3 * 10.00) / 3 == 10.00 exactly!
        let mut inv = load_fixture("valid/01_standard_domestic_b2b.json");
        inv.lines[0].quantity = Quantity::from_str("3").expect("qty");
        inv.lines[0].price.net_amount = UnitPrice::from_str("10.00").expect("price");
        inv.lines[0].price.base_quantity = Some(Quantity::from_str("3").expect("base"));
        inv.lines[0].net_amount = Money::from_str("10.00").expect("net");
        inv.tax_breakdown[0].taxable_amount = Money::from_str("10.00").expect("taxable");
        inv.tax_breakdown[0].tax_amount = Money::from_str("1.90").expect("tax");
        inv.totals.line_net_total = Money::from_str("10.00").expect("line_net");
        inv.totals.tax_exclusive_amount = Money::from_str("10.00").expect("excl");
        inv.totals.tax_total = Money::from_str("1.90").expect("tax_total");
        inv.totals.tax_inclusive_amount = Money::from_str("11.90").expect("incl");
        inv.totals.payable_amount = Money::from_str("11.90").expect("payable");

        let report = validate_invoice(&inv, ProfileId::En16931Ubl);
        assert!(
            report.is_valid(),
            "exact (qty * price) / base_qty should pass: {:?}",
            report.diagnostics
        );
    }

    #[test]
    fn half_cent_rounding_and_negative_line_quantities_validate_cleanly() {
        // 1 * 0.005 -> 0.01 (MidpointAwayFromZero)
        let mut inv = load_fixture("valid/01_standard_domestic_b2b.json");
        inv.lines[0].quantity = Quantity::from_str("1").expect("qty");
        inv.lines[0].price.net_amount = UnitPrice::from_str("0.005").expect("price");
        inv.lines[0].net_amount = Money::from_str("0.01").expect("net");
        inv.tax_breakdown[0].taxable_amount = Money::from_str("0.01").expect("taxable");
        inv.tax_breakdown[0].tax_amount = Money::from_str("0.00").expect("tax");
        inv.totals.line_net_total = Money::from_str("0.01").expect("line_net");
        inv.totals.tax_exclusive_amount = Money::from_str("0.01").expect("excl");
        inv.totals.tax_total = Money::from_str("0.00").expect("tax_total");
        inv.totals.tax_inclusive_amount = Money::from_str("0.01").expect("incl");
        inv.totals.payable_amount = Money::from_str("0.01").expect("payable");

        assert!(validate_invoice(&inv, ProfileId::En16931Cii).is_valid());

        // Negative line quantity (-2 * 50.00 = -100.00) on commercial invoice
        inv.lines[0].quantity = Quantity::from_str("-2").expect("neg qty");
        inv.lines[0].price.net_amount = UnitPrice::from_str("50.00").expect("price");
        inv.lines[0].net_amount = Money::from_str("-100.00").expect("net");
        inv.tax_breakdown[0].taxable_amount = Money::from_str("-100.00").expect("taxable");
        inv.tax_breakdown[0].tax_amount = Money::from_str("-19.00").expect("tax");
        inv.totals.line_net_total = Money::from_str("-100.00").expect("line_net");
        inv.totals.tax_exclusive_amount = Money::from_str("-100.00").expect("excl");
        inv.totals.tax_total = Money::from_str("-19.00").expect("tax_total");
        inv.totals.tax_inclusive_amount = Money::from_str("-119.00").expect("incl");
        inv.totals.payable_amount = Money::from_str("-119.00").expect("payable");
        inv.due_date = None;
        inv.payment.as_mut().expect("payment").terms_description = None;

        // BR-CO-25 does not fire when payable_amount <= 0
        assert!(validate_invoice(&inv, ProfileId::En16931Ubl).is_valid());
    }

    #[test]
    fn enforces_structural_vat_code_list_and_boundary_error_modes() {
        let base = load_fixture("valid/01_standard_domestic_b2b.json");

        // BR-27: negative unit price
        let mut neg_price = base.clone();
        neg_price.lines[0].price.net_amount = UnitPrice::from_str("-1.00").expect("neg price");
        let rep = validate_invoice(&neg_price, ProfileId::En16931Ubl);
        assert!(rep.has_rule("BR-27"));

        // BR-CO-25: payable > 0 without due_date and without terms_description
        let mut no_due = base.clone();
        no_due.due_date = None;
        no_due.payment.as_mut().expect("payment").terms_description = None;
        let rep = validate_invoice(&no_due, ProfileId::En16931Ubl);
        assert!(rep.has_rule("BR-CO-25"));

        // BR-CO-09: invalid VAT prefix vs valid EL Greece prefix
        let mut bad_vat = base.clone();
        bad_vat.seller.vat_id = Some("ZZ123456789".to_owned());
        assert!(validate_invoice(&bad_vat, ProfileId::En16931Ubl).has_rule("BR-CO-09"));
        bad_vat.seller.vat_id = Some("EL123456789".to_owned());
        assert!(!validate_invoice(&bad_vat, ProfileId::En16931Ubl).has_rule("BR-CO-09"));

        // BR-CL-19 / BR-CL-20: charge reason code used on allowance
        let mut bad_rc = base.clone();
        bad_rc.lines[0]
            .allowances_charges
            .push(LineAllowanceCharge {
                is_charge: false,
                amount: Money::from_str("0.00").expect("0"),
                base_amount: None,
                percentage: None,
                reason: Some("Bad code".to_owned()),
                reason_code: Some(AllowanceChargeReasonCode::FREIGHT_SERVICE),
            });
        assert!(validate_invoice(&bad_rc, ProfileId::En16931Ubl).has_rule("BR-CL-19"));

        // BR-E-05: Exempt category with None rate MUST fail (Q5)
        let mut exempt_no_rate = base.clone();
        exempt_no_rate.lines[0].tax.category_code = VatCategoryCode::Exempt;
        exempt_no_rate.lines[0].tax.rate_percent = None;
        exempt_no_rate.tax_breakdown[0].category_code = VatCategoryCode::Exempt;
        exempt_no_rate.tax_breakdown[0].rate_percent = None;
        exempt_no_rate.tax_breakdown[0].tax_amount = Money::zero();
        exempt_no_rate.tax_breakdown[0].exemption_reason = Some("Exempt".to_owned());
        let rep = validate_invoice(&exempt_no_rate, ProfileId::En16931Ubl);
        assert!(rep.has_rule("BR-E-05"));
        assert!(rep.has_rule("BR-48"));

        // BR-O-11 / BR-O-12: mixing Category O with Category S fails
        let mut mixed_o = load_fixture("valid/04_not_subject_to_vat_o.json");
        mixed_o
            .document_allowances_charges
            .push(DocumentAllowanceCharge {
                is_charge: true,
                amount: Money::from_str("10.00").expect("10"),
                base_amount: None,
                percentage: None,
                tax_category_code: VatCategoryCode::StandardRate,
                tax_rate_percent: Some(Rate::from_str("19.00").expect("19")),
                reason: Some("Extra".to_owned()),
                reason_code: Some(AllowanceChargeReasonCode::FREIGHT_SERVICE),
            });
        let rep = validate_invoice(&mixed_o, ProfileId::En16931Cii);
        assert!(rep.has_rule("BR-O-14"));

        // BR-CL-23: non-standard unit code is warning on XRechnung, error on EN 16931
        let mut custom_unit = base.clone();
        custom_unit.lines[0].unit_code = UnitCode::from_str("ZZZ").expect("ZZZ");
        custom_unit.lines[0].price.base_quantity_unit_code =
            Some(UnitCode::from_str("ZZZ").expect("ZZZ"));
        let rep_xr = validate_invoice(&custom_unit, ProfileId::XRechnung302Ubl);
        assert!(rep_xr.is_valid());
        assert!(rep_xr.has_rule("BR-CL-23"));
        assert_eq!(rep_xr.warning_count(), 2);
        let rep_en = validate_invoice(&custom_unit, ProfileId::En16931Ubl);
        assert!(!rep_en.is_valid());
        assert!(rep_en.has_rule("BR-CL-23"));

        // BR-DE-26 warning on corrected invoice 384 without preceding_invoices
        let mut corr = base;
        corr.type_code = DocumentTypeCode::CorrectedInvoice;
        let rep_corr = Tier1Validator::new().validate(&corr, ProfileId::XRechnung302Ubl.spec());
        assert!(rep_corr.is_valid());
        assert!(rep_corr.has_rule("BR-DE-26"));
    }
}
