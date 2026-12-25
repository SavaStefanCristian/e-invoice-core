use std::str::FromStr;

use compliance_tests::{OracleClient, read_canonical_fixture_raw};
use e_invoice_schema::{
    CompiledXml, CountryCode, DiagnosticSource, ElectronicAddress, ElectronicAddressScheme,
    Invoice, Money, ProfileId, Rate, Severity, ValidationTier, XmlCompiler, XmlSyntax,
};
use e_invoice_tier1::validate_invoice;
use e_invoice_xml_cii::CiiCompiler;
use e_invoice_xml_ubl::UblCompiler;

fn load_canonical_invoice(rel_path: &str) -> Invoice {
    let raw = read_canonical_fixture_raw(rel_path)
        .unwrap_or_else(|e| panic!("failed to read fixture `{rel_path}`: {e}"));
    serde_json::from_str(&raw)
        .unwrap_or_else(|e| panic!("failed to parse fixture `{rel_path}`: {e}"))
}

fn compile_for_profile(invoice: &Invoice, profile: ProfileId) -> CompiledXml {
    let spec = profile.spec();
    let compiled = match spec.syntax {
        XmlSyntax::CiiD16b => CiiCompiler::new().compile(invoice, spec),
        XmlSyntax::Ubl21 => UblCompiler::new().compile(invoice, spec),
    }
    .unwrap_or_else(|err| panic!("compile failed for {profile}: {err}"));

    // Determinism invariant: compiling a second time produces byte-identical XML and SourceMap.
    let second = match spec.syntax {
        XmlSyntax::CiiD16b => CiiCompiler::new().compile(invoice, spec),
        XmlSyntax::Ubl21 => UblCompiler::new().compile(invoice, spec),
    }
    .unwrap_or_else(|err| panic!("second compile failed for {profile}: {err}"));
    assert_eq!(
        compiled.xml_bytes, second.xml_bytes,
        "non-deterministic XML output for {profile}"
    );
    assert_eq!(compiled.source_map, second.source_map);

    compiled
}

fn assert_valid_end_to_end(
    oracle: &OracleClient,
    label: &str,
    invoice: &Invoice,
    profile: ProfileId,
) {
    let tier1 = validate_invoice(invoice, profile);
    assert!(
        tier1.is_valid(),
        "{label}: expected Tier-1 valid for {profile}, diagnostics: {:?}",
        tier1.diagnostics
    );
    assert_eq!(tier1.tier, ValidationTier::Tier1Rust);

    let compiled = compile_for_profile(invoice, profile);
    let res = oracle
        .validate_xml_detailed(profile, &compiled.xml_bytes, Some(&compiled.source_map))
        .unwrap_or_else(|err| {
            let xml = compiled.as_xml_str().unwrap_or("<non-utf8>");
            panic!("{label}: KoSIT call failed for {profile}: {err}\nXML:\n{xml}")
        });

    assert_eq!(
        res.http_status,
        200,
        "{label}: expected HTTP 200 from KoSIT for {profile}, diagnostics: {:?}\nXML:\n{}",
        res.report.diagnostics,
        compiled.as_xml_str().unwrap_or("<non-utf8>")
    );
    assert!(
        res.report.is_valid(),
        "{label}: expected KoSIT valid for {profile}, diagnostics: {:?}",
        res.report.diagnostics
    );
    assert_eq!(res.report.profile, profile);
    assert_eq!(res.report.tier, ValidationTier::Tier2Kosit);
    assert_eq!(res.report.error_count(), 0);
    if profile == ProfileId::PeppolBis30 {
        assert_eq!(
            res.report.warning_count(),
            0,
            "{label}: unexpected Peppol KoSIT warnings: {:?}",
            res.report.diagnostics
        );
    }
    assert_eq!(
        res.kosit_report.matched_scenario.as_deref(),
        Some(profile.spec().kosit_scenario_for(invoice.type_code)),
        "{label}: unexpected matched KoSIT scenario for {profile}"
    );
}

fn assert_invalid_end_to_end(
    oracle: &OracleClient,
    label: &str,
    invoice: &Invoice,
    profile: ProfileId,
    expected_rule: &str,
    expected_pointer: &str,
) {
    // 1. Tier-1 pure-Rust check
    let tier1 = validate_invoice(invoice, profile);
    assert!(
        !tier1.is_valid(),
        "{label}: expected Tier-1 invalid for {profile}"
    );
    let t1_diag = tier1
        .diagnostics
        .iter()
        .find(|d| d.rule_id == expected_rule)
        .unwrap_or_else(|| {
            panic!(
                "{label}: expected Tier-1 rule `{expected_rule}` for {profile}, got: {:?}",
                tier1.diagnostics
            )
        });
    assert_eq!(t1_diag.severity, Severity::Error);
    assert_eq!(t1_diag.source, DiagnosticSource::Tier1);
    assert_eq!(
        t1_diag.json_pointer.as_deref(),
        Some(expected_pointer),
        "{label}: unexpected Tier-1 json_pointer for {expected_rule} ({profile})"
    );
    assert!(
        t1_diag.hint.is_some(),
        "{label}: expected Tier-1 hint for {expected_rule}"
    );

    // 2. Compile & live KoSIT check with SourceMap XPathResolver
    let compiled = compile_for_profile(invoice, profile);
    let res = oracle
        .validate_xml_detailed(profile, &compiled.xml_bytes, Some(&compiled.source_map))
        .unwrap_or_else(|err| {
            panic!(
                "{label}: KoSIT call failed for {profile}: {err}\nXML:\n{}",
                compiled.as_xml_str().unwrap_or("<non-utf8>")
            )
        });

    assert_eq!(
        res.http_status, 406,
        "{label}: expected HTTP 406 from KoSIT for {profile}, diagnostics: {:?}",
        res.report.diagnostics
    );
    assert!(!res.report.is_valid());
    let kosit_diag = res
        .report
        .diagnostics
        .iter()
        .find(|d| d.rule_id == expected_rule)
        .unwrap_or_else(|| {
            panic!(
                "{label}: expected KoSIT rule `{expected_rule}` for {profile}, got: {:?}",
                res.report.diagnostics
            )
        });
    assert_eq!(kosit_diag.severity, Severity::Error);
    assert_eq!(kosit_diag.source, DiagnosticSource::Kosit);
    assert!(
        kosit_diag
            .xml_xpath
            .as_deref()
            .is_some_and(|xp| !xp.is_empty()),
        "{label}: expected non-empty xml_xpath on KoSIT diagnostic {kosit_diag:?}"
    );
    assert_eq!(
        kosit_diag.json_pointer.as_deref(),
        Some(expected_pointer),
        "{label}: unexpected KoSIT resolved json_pointer for {expected_rule} ({profile}); xpath={:?}",
        kosit_diag.xml_xpath
    );
    assert!(
        kosit_diag.hint.is_some(),
        "{label}: expected KoSIT hint for {expected_rule}"
    );
}

#[test]
fn valid_golden_fixtures_compile_to_cii_and_ubl_and_pass_tier1_and_kosit() {
    let oracle = OracleClient::from_env().expect("oracle client");

    let all_six_profiles = [
        ProfileId::En16931Cii,
        ProfileId::En16931Ubl,
        ProfileId::FacturX1092En16931,
        ProfileId::XRechnung302Cii,
        ProfileId::XRechnung302Ubl,
        ProfileId::PeppolBis30,
    ];

    for fixture in [
        "valid/01_standard_domestic_b2b.json",
        "valid/02_multi_rate_allowances_charges.json",
        "valid/03_eu_reverse_charge_ae.json",
        "valid/05_credit_note_381_preceding_ref.json",
        "valid/06_dual_currency_bt6_bt111.json",
    ] {
        let invoice = load_canonical_invoice(fixture);
        for profile in all_six_profiles {
            assert_valid_end_to_end(&oracle, fixture, &invoice, profile);
        }
    }

    // Fixture 04 (DE -> DE, Category O with tax_breakdown[0].rate_percent = null):
    // Passes EN 16931 (CII & UBL) and Factur-X 1.09.2.
    let cat_o = load_canonical_invoice("valid/04_not_subject_to_vat_o.json");
    for profile in [
        ProfileId::En16931Cii,
        ProfileId::En16931Ubl,
        ProfileId::FacturX1092En16931,
    ] {
        assert_valid_end_to_end(
            &oracle,
            "valid/04_not_subject_to_vat_o.json",
            &cat_o,
            profile,
        );
    }

    // Without silent tax injection, omitted BG-23 BT-119 on DE -> DE triggers BR-DE-14 on
    // XRechnung 3.0.2 and DE-R-014 on Peppol BIS 3.0 in BOTH Tier-1 and live KoSIT.
    for profile in [ProfileId::XRechnung302Cii, ProfileId::XRechnung302Ubl] {
        assert_invalid_end_to_end(
            &oracle,
            "valid/04_not_subject_to_vat_o.json (XRechnung BR-DE-14)",
            &cat_o,
            profile,
            "BR-DE-14",
            "/tax_breakdown/0/rate_percent",
        );
    }
    assert_invalid_end_to_end(
        &oracle,
        "valid/04_not_subject_to_vat_o.json (Peppol DE-R-014)",
        &cat_o,
        ProfileId::PeppolBis30,
        "DE-R-014",
        "/tax_breakdown/0/rate_percent",
    );

    // Passing Category O variant 1: DE -> DE with `tax_breakdown[0].rate_percent = Some(0.00)`
    // (keeping `lines[0].tax.rate_percent = None` per BR-O-05) passes BOTH Tier-1 and live KoSIT
    // across XRechnung 3.0.2 and Peppol BIS 3.0.
    let mut cat_o_bt119 = cat_o.clone();
    cat_o_bt119.tax_breakdown[0].rate_percent = Some(Rate::from_str("0.00").expect("0.00"));
    for profile in [
        ProfileId::XRechnung302Cii,
        ProfileId::XRechnung302Ubl,
        ProfileId::PeppolBis30,
    ] {
        assert_valid_end_to_end(
            &oracle,
            "valid/04_not_subject_to_vat_o.json (BT-119=0.00)",
            &cat_o_bt119,
            profile,
        );
    }

    // Passing Category O variant 2: cross-border DE -> FR with `tax_breakdown[0].rate_percent = None`
    // passes BOTH Tier-1 and live kosit-peppol (DE-R-014 does not apply cross-border).
    let mut cat_o_xborder = cat_o;
    cat_o_xborder.buyer.address.country_code = CountryCode::FR;
    assert_valid_end_to_end(
        &oracle,
        "valid/04_not_subject_to_vat_o.json (Peppol DE->FR cross-border)",
        &cat_o_xborder,
        ProfileId::PeppolBis30,
    );
}

#[test]
fn negative_compliance_fixtures_fail_tier1_and_kosit_with_exact_rule_id_and_json_pointer() {
    let oracle = OracleClient::from_env().expect("oracle client");

    // 1. BR-CO-15 -> /totals/tax_inclusive_amount
    let neg_co15 =
        load_canonical_invoice("invalid/compliance/01_br_co_15_tax_inclusive_mismatch.json");
    for profile in [
        ProfileId::En16931Cii,
        ProfileId::En16931Ubl,
        ProfileId::FacturX1092En16931,
        ProfileId::XRechnung302Cii,
        ProfileId::XRechnung302Ubl,
        ProfileId::PeppolBis30,
    ] {
        assert_invalid_end_to_end(
            &oracle,
            "01_br_co_15",
            &neg_co15,
            profile,
            "BR-CO-15",
            "/totals/tax_inclusive_amount",
        );
    }

    // 2. BR-CO-10 -> /totals/line_net_total
    let neg_co10 =
        load_canonical_invoice("invalid/compliance/02_br_co_10_line_net_total_mismatch.json");
    for profile in [
        ProfileId::En16931Cii,
        ProfileId::En16931Ubl,
        ProfileId::FacturX1092En16931,
        ProfileId::XRechnung302Cii,
        ProfileId::XRechnung302Ubl,
        ProfileId::PeppolBis30,
    ] {
        assert_invalid_end_to_end(
            &oracle,
            "02_br_co_10",
            &neg_co10,
            profile,
            "BR-CO-10",
            "/totals/line_net_total",
        );
    }

    // 3. BR-O-05 -> /lines/0/tax/rate_percent
    let neg_o05 = load_canonical_invoice("invalid/compliance/03_br_o_05_category_o_with_rate.json");
    for profile in [
        ProfileId::En16931Cii,
        ProfileId::En16931Ubl,
        ProfileId::FacturX1092En16931,
        ProfileId::PeppolBis30,
    ] {
        assert_invalid_end_to_end(
            &oracle,
            "03_br_o_05",
            &neg_o05,
            profile,
            "BR-O-05",
            "/lines/0/tax/rate_percent",
        );
    }

    // 4. BR-DE-15 -> /buyer_reference (missing-field override)
    let neg_de15 =
        load_canonical_invoice("invalid/compliance/04_br_de_15_missing_buyer_reference.json");
    for profile in [ProfileId::XRechnung302Cii, ProfileId::XRechnung302Ubl] {
        assert_invalid_end_to_end(
            &oracle,
            "04_br_de_15",
            &neg_de15,
            profile,
            "BR-DE-15",
            "/buyer_reference",
        );
    }

    // 5. BR-DE-2 -> /seller/contact (missing-field override)
    let neg_de2 =
        load_canonical_invoice("invalid/compliance/05_br_de_2_missing_seller_contact.json");
    for profile in [ProfileId::XRechnung302Cii, ProfileId::XRechnung302Ubl] {
        assert_invalid_end_to_end(
            &oracle,
            "05_br_de_2",
            &neg_de2,
            profile,
            "BR-DE-2",
            "/seller/contact",
        );
    }

    // 6. PEPPOL-EN16931-R010 -> /buyer/electronic_address
    // Verified on Tier-1 + live KoSIT across XRechnung 3.0.2 and live kosit-peppol (:8083).
    let neg_r010 =
        load_canonical_invoice("invalid/compliance/06_peppol_r010_missing_buyer_eas.json");
    for profile in [
        ProfileId::XRechnung302Cii,
        ProfileId::XRechnung302Ubl,
        ProfileId::PeppolBis30,
    ] {
        assert_invalid_end_to_end(
            &oracle,
            "06_peppol_r010",
            &neg_r010,
            profile,
            "PEPPOL-EN16931-R010",
            "/buyer/electronic_address",
        );
    }

    // 7. PEPPOL-EN16931-CL008 -> /seller/electronic_address/scheme_id & /buyer/electronic_address/scheme_id
    let mut neg_cl008 = load_canonical_invoice("valid/01_standard_domestic_b2b.json");
    neg_cl008.seller.electronic_address = Some(ElectronicAddress {
        scheme_id: ElectronicAddressScheme::EM,
        value: "billing@nordlicht-example.invalid".to_owned(),
    });
    assert_invalid_end_to_end(
        &oracle,
        "peppol_cl008_seller_em",
        &neg_cl008,
        ProfileId::PeppolBis30,
        "PEPPOL-EN16931-CL008",
        "/seller/electronic_address/scheme_id",
    );

    // 8. PEPPOL-EN16931-R003 -> /buyer_reference (missing both BT-10 and BT-13 on cross-border invoice)
    let mut neg_r003 = load_canonical_invoice("valid/03_eu_reverse_charge_ae.json");
    neg_r003.buyer_reference = None;
    neg_r003.purchase_order_reference = None;
    assert_invalid_end_to_end(
        &oracle,
        "peppol_r003_missing_refs",
        &neg_r003,
        ProfileId::PeppolBis30,
        "PEPPOL-EN16931-R003",
        "/buyer_reference",
    );

    // 9. German domestic DE-R-015 & DE-R-002 in live kosit-peppol resolve via SourceMap overrides
    for (label, inv, expected_rule, expected_ptr) in [
        (
            "04_br_de_15 (Peppol DE-R-015)",
            &neg_de15,
            "DE-R-015",
            "/buyer_reference",
        ),
        (
            "05_br_de_2 (Peppol DE-R-002)",
            &neg_de2,
            "DE-R-002",
            "/seller/contact",
        ),
    ] {
        let compiled = compile_for_profile(inv, ProfileId::PeppolBis30);
        let res = oracle
            .validate_xml_detailed(
                ProfileId::PeppolBis30,
                &compiled.xml_bytes,
                Some(&compiled.source_map),
            )
            .unwrap_or_else(|err| panic!("{label}: KoSIT call failed: {err}"));
        assert_eq!(res.http_status, 406, "{label}: expected HTTP 406");
        let diag = res
            .report
            .diagnostics
            .iter()
            .find(|d| d.rule_id == expected_rule)
            .unwrap_or_else(|| {
                panic!(
                    "{label}: expected {expected_rule}, got {:?}",
                    res.report.diagnostics
                )
            });
        assert_eq!(diag.json_pointer.as_deref(), Some(expected_ptr));
        assert!(diag.xml_xpath.as_deref().is_some_and(|xp| !xp.is_empty()));
        assert!(diag.hint.is_some());
    }
}

#[test]
fn multi_line_scoped_source_map_resolves_second_line_index_against_live_kosit() {
    let oracle = OracleClient::from_env().expect("oracle client");
    let mut inv = load_canonical_invoice("valid/04_not_subject_to_vat_o.json");

    let mut line2 = inv.lines[0].clone();
    line2.id = "2".to_owned();
    line2.tax.rate_percent = Some(Rate::from_str("0.00").expect("0.00"));
    inv.lines.push(line2);
    inv.tax_breakdown[0].taxable_amount = Money::from_str("1500.00").expect("1500.00");
    inv.totals.line_net_total = Money::from_str("1500.00").expect("1500.00");
    inv.totals.tax_exclusive_amount = Money::from_str("1500.00").expect("1500.00");
    inv.totals.tax_inclusive_amount = Money::from_str("1500.00").expect("1500.00");
    inv.totals.payable_amount = Money::from_str("1500.00").expect("1500.00");

    for profile in [
        ProfileId::En16931Cii,
        ProfileId::En16931Ubl,
        ProfileId::FacturX1092En16931,
        ProfileId::PeppolBis30,
    ] {
        assert_invalid_end_to_end(
            &oracle,
            "multi-line BR-O-05 on lines[1]",
            &inv,
            profile,
            "BR-O-05",
            "/lines/1/tax/rate_percent",
        );
    }
}
