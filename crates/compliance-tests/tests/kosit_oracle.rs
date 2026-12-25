use compliance_tests::{OracleClient, OracleEndpoints, read_xml_fixture};
use e_invoice_schema::{DiagnosticSource, DocumentTypeCode, ProfileId, Severity, ValidationTier};
use e_invoice_validator_client::{OracleError, ResolvedLocation, XPathResolver};

struct TestRuleResolver;

impl XPathResolver for TestRuleResolver {
    fn resolve(&self, rule_id: &str, _xml_xpath: Option<&str>) -> ResolvedLocation {
        match rule_id {
            "BR-CO-15" => ResolvedLocation {
                json_pointer: Some("/totals/tax_inclusive_amount".to_owned()),
                hint: Some(
                    "Set totals.tax_inclusive_amount = tax_exclusive_amount + tax_total."
                        .to_owned(),
                ),
            },
            "BR-DE-15" => ResolvedLocation {
                json_pointer: Some("/buyer_reference".to_owned()),
                hint: Some("Provide buyer_reference (BT-10) for XRechnung 3.0.2.".to_owned()),
            },
            _ => ResolvedLocation::default(),
        }
    }
}

#[test]
fn valid_synthetic_xml_samples_return_200_and_match_expected_scenarios() {
    let oracle = OracleClient::from_env().expect("oracle client");

    let cases = [
        (
            ProfileId::XRechnung302Ubl,
            DocumentTypeCode::CommercialInvoice,
            "xrechnung_3_0_2_ubl_invoice.xml",
        ),
        (
            ProfileId::XRechnung302Ubl,
            DocumentTypeCode::CreditNote,
            "xrechnung_3_0_2_ubl_creditnote.xml",
        ),
        (
            ProfileId::XRechnung302Cii,
            DocumentTypeCode::CommercialInvoice,
            "xrechnung_3_0_2_cii_invoice.xml",
        ),
        (
            ProfileId::En16931Ubl,
            DocumentTypeCode::CommercialInvoice,
            "en16931_ubl_invoice.xml",
        ),
        (
            ProfileId::En16931Cii,
            DocumentTypeCode::CommercialInvoice,
            "en16931_cii_invoice.xml",
        ),
        (
            ProfileId::FacturX1092En16931,
            DocumentTypeCode::CommercialInvoice,
            "facturx_1_09_2_en16931_cii.xml",
        ),
        (
            ProfileId::PeppolBis30,
            DocumentTypeCode::CommercialInvoice,
            "peppol_bis_3_0_ubl_invoice.xml",
        ),
        (
            ProfileId::PeppolBis30,
            DocumentTypeCode::CreditNote,
            "peppol_bis_3_0_ubl_creditnote.xml",
        ),
    ];

    for (profile, doc_type, fixture) in cases {
        let xml = read_xml_fixture(fixture).expect("read xml fixture");
        let res = oracle
            .validate_xml_detailed(profile, xml.as_bytes(), None)
            .unwrap_or_else(|err| panic!("{fixture} failed against KoSIT for {profile}: {err}"));

        assert_eq!(
            res.http_status, 200,
            "{fixture} should return HTTP 200 OK for {profile}"
        );
        assert!(
            res.report.is_valid(),
            "{fixture} should be valid for {profile}, diagnostics: {:?}",
            res.report.diagnostics
        );
        assert_eq!(res.report.profile, profile);
        assert_eq!(res.report.tier, ValidationTier::Tier2Kosit);
        assert_eq!(res.report.error_count(), 0);
        if profile == ProfileId::PeppolBis30 {
            assert_eq!(
                res.report.warning_count(),
                0,
                "{fixture} emitted unexpected Peppol warnings: {:?}",
                res.report.diagnostics
            );
        }
        assert_eq!(
            res.kosit_report.matched_scenario.as_deref(),
            Some(profile.spec().kosit_scenario_for(doc_type)),
            "unexpected matched KoSIT scenario for {fixture}"
        );
    }
}

#[test]
fn mutated_samples_return_406_with_parseable_svrl_diagnostics_across_daemons() {
    let oracle = OracleClient::from_env().expect("oracle client");

    // 1. Mutate XRechnung UBL TaxInclusiveAmount -> BR-CO-15 on :8081 (+ verify XPathResolver hook)
    let xr_ubl = read_xml_fixture("xrechnung_3_0_2_ubl_invoice.xml").expect("read xr ubl");
    let mutated_xr_ubl = xr_ubl.replace(
        "<cbc:TaxInclusiveAmount currencyID=\"EUR\">1190.00</cbc:TaxInclusiveAmount>",
        "<cbc:TaxInclusiveAmount currencyID=\"EUR\">1200.00</cbc:TaxInclusiveAmount>",
    );
    assert_ne!(mutated_xr_ubl, xr_ubl, "mutation must modify XML");

    let res_ubl = oracle
        .validate_xml_detailed(
            ProfileId::XRechnung302Ubl,
            mutated_xr_ubl.as_bytes(),
            Some(&TestRuleResolver),
        )
        .expect("406 must return Ok(KositValidationResult)");
    assert_eq!(res_ubl.http_status, 406);
    assert!(!res_ubl.report.valid);
    assert!(!res_ubl.report.is_valid());
    let br_co_15 = res_ubl
        .report
        .diagnostics
        .iter()
        .find(|d| d.rule_id == "BR-CO-15")
        .unwrap_or_else(|| {
            panic!(
                "expected BR-CO-15 in diagnostics, got: {:?}",
                res_ubl.report.diagnostics
            )
        });
    assert_eq!(br_co_15.severity, Severity::Error);
    assert_eq!(br_co_15.source, DiagnosticSource::Kosit);
    assert!(
        br_co_15.xml_xpath.as_deref().is_some_and(|x| !x.is_empty()),
        "expected non-empty xml_xpath on BR-CO-15: {br_co_15:?}"
    );
    assert_eq!(
        br_co_15.json_pointer.as_deref(),
        Some("/totals/tax_inclusive_amount")
    );
    assert!(br_co_15.hint.is_some());

    // 2. Remove BuyerReference (BT-10) on XRechnung UBL -> BR-DE-15 on :8081
    let missing_bt10 = xr_ubl.replace(
        "<cbc:BuyerReference>04011000-12345-67</cbc:BuyerReference>",
        "",
    );
    let res_de15 = oracle
        .validate_xml_detailed(
            ProfileId::XRechnung302Ubl,
            missing_bt10.as_bytes(),
            Some(&TestRuleResolver),
        )
        .expect("406 for BR-DE-15");
    assert_eq!(res_de15.http_status, 406);
    assert!(!res_de15.report.valid);
    let br_de_15 = res_de15
        .report
        .diagnostics
        .iter()
        .find(|d| d.rule_id == "BR-DE-15")
        .unwrap_or_else(|| {
            panic!(
                "expected BR-DE-15 in diagnostics, got: {:?}",
                res_de15.report.diagnostics
            )
        });
    assert_eq!(br_de_15.json_pointer.as_deref(), Some("/buyer_reference"));

    // 3. Mutate XRechnung CII GrandTotalAmount -> BR-CO-15 on :8081
    let xr_cii = read_xml_fixture("xrechnung_3_0_2_cii_invoice.xml").expect("read xr cii");
    let mutated_xr_cii = xr_cii.replace(
        "<ram:GrandTotalAmount>1190.00</ram:GrandTotalAmount>",
        "<ram:GrandTotalAmount>1200.00</ram:GrandTotalAmount>",
    );
    let res_cii = oracle
        .validate_xml_detailed(ProfileId::XRechnung302Cii, mutated_xr_cii.as_bytes(), None)
        .expect("406 for CII BR-CO-15");
    assert_eq!(res_cii.http_status, 406);
    assert!(!res_cii.report.valid);
    assert!(
        res_cii.report.has_rule("BR-CO-15"),
        "expected BR-CO-15 for mutated XRechnung CII, got: {:?}",
        res_cii.report.diagnostics
    );

    // 4. Mutate Factur-X CII GrandTotalAmount -> BR-CO-15 on isolated Factur-X daemon (:8082)
    let fx_cii = read_xml_fixture("facturx_1_09_2_en16931_cii.xml").expect("read facturx cii");
    let mutated_fx = fx_cii.replace(
        "<ram:GrandTotalAmount>1190.00</ram:GrandTotalAmount>",
        "<ram:GrandTotalAmount>1200.00</ram:GrandTotalAmount>",
    );
    let res_fx = oracle
        .validate_xml_detailed(ProfileId::FacturX1092En16931, mutated_fx.as_bytes(), None)
        .expect("406 for Factur-X BR-CO-15");
    assert_eq!(res_fx.http_status, 406);
    assert!(!res_fx.report.valid);
    assert!(
        res_fx.report.has_rule("BR-CO-15"),
        "expected BR-CO-15 from Factur-X daemon, got: {:?}",
        res_fx.report.diagnostics
    );

    // 5. Mutate Peppol UBL on isolated Peppol daemon (:8083): BR-CO-15, PEPPOL-EN16931-R010, CL008
    let peppol_ubl = read_xml_fixture("peppol_bis_3_0_ubl_invoice.xml").expect("read peppol ubl");
    let mutated_peppol_co15 = peppol_ubl.replace(
        "<cbc:TaxInclusiveAmount currencyID=\"EUR\">1190.00</cbc:TaxInclusiveAmount>",
        "<cbc:TaxInclusiveAmount currencyID=\"EUR\">1200.00</cbc:TaxInclusiveAmount>",
    );
    let res_peppol_co15 = oracle
        .validate_xml_detailed(
            ProfileId::PeppolBis30,
            mutated_peppol_co15.as_bytes(),
            Some(&TestRuleResolver),
        )
        .expect("406 for Peppol BR-CO-15");
    assert_eq!(res_peppol_co15.http_status, 406);
    assert!(!res_peppol_co15.report.valid);
    let peppol_co15_diag = res_peppol_co15
        .report
        .diagnostics
        .iter()
        .find(|d| d.rule_id == "BR-CO-15")
        .unwrap_or_else(|| {
            panic!(
                "expected BR-CO-15 from Peppol daemon, got: {:?}",
                res_peppol_co15.report.diagnostics
            )
        });
    assert_eq!(
        peppol_co15_diag.json_pointer.as_deref(),
        Some("/totals/tax_inclusive_amount")
    );
    assert!(
        peppol_co15_diag
            .xml_xpath
            .as_deref()
            .is_some_and(|x| !x.is_empty())
    );

    let missing_buyer_eas = peppol_ubl.replace(
        "<cbc:EndpointID schemeID=\"9930\">DE888888888</cbc:EndpointID>",
        "",
    );
    let res_peppol_r010 = oracle
        .validate_xml_detailed(ProfileId::PeppolBis30, missing_buyer_eas.as_bytes(), None)
        .expect("406 for Peppol R010");
    assert_eq!(res_peppol_r010.http_status, 406);
    assert!(res_peppol_r010.report.has_rule("PEPPOL-EN16931-R010"));

    let em_scheme = peppol_ubl.replace(
        "<cbc:EndpointID schemeID=\"9930\">DE999999999</cbc:EndpointID>",
        "<cbc:EndpointID schemeID=\"EM\">billing@nordlicht-example.invalid</cbc:EndpointID>",
    );
    let res_peppol_cl008 = oracle
        .validate_xml_detailed(ProfileId::PeppolBis30, em_scheme.as_bytes(), None)
        .expect("406 for Peppol CL008");
    assert_eq!(res_peppol_cl008.http_status, 406);
    assert!(res_peppol_cl008.report.has_rule("PEPPOL-EN16931-CL008"));

    // 6. Mutate UBL to trigger XSD schema error (invalid date format -> cvc-*)
    let bad_xsd = xr_ubl.replace(
        "<cbc:IssueDate>2026-10-15</cbc:IssueDate>",
        "<cbc:IssueDate>not-a-date</cbc:IssueDate>",
    );
    let res_xsd = oracle
        .validate_xml_detailed(ProfileId::XRechnung302Ubl, bad_xsd.as_bytes(), None)
        .expect("406 for XSD violation");
    assert_eq!(res_xsd.http_status, 406);
    assert!(!res_xsd.report.valid);
    assert!(
        res_xsd
            .report
            .diagnostics
            .iter()
            .any(|d| d.rule_id.starts_with("cvc-") && d.severity == Severity::Error),
        "expected cvc-* XSD error in diagnostics, got: {:?}",
        res_xsd.report.diagnostics
    );
}

#[test]
fn protocol_errors_distinguish_unmatched_malformed_mismatch_and_unconfigured_peppol() {
    let oracle = OracleClient::from_env().expect("oracle client");

    // 1. Well-formed XML matching no scenario -> OracleError::UnmatchedScenario
    let unmatched = oracle
        .validate_xml(
            ProfileId::XRechnung302Ubl,
            b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><Unknown/>",
        )
        .expect_err("unknown XML must fail with UnmatchedScenario");
    assert!(
        matches!(unmatched, OracleError::UnmatchedScenario { .. }),
        "expected UnmatchedScenario, got: {unmatched:?}"
    );

    // 2. Non-well-formed XML -> OracleError::MalformedXml
    let malformed = oracle
        .validate_xml(ProfileId::XRechnung302Ubl, b"<Broken><xml")
        .expect_err("malformed XML must fail with MalformedXml");
    assert!(
        matches!(malformed, OracleError::MalformedXml { .. }),
        "expected MalformedXml, got: {malformed:?}"
    );

    // 3. Plain EN 16931 UBL XML validated against XRechnung302Ubl -> OracleError::ScenarioMismatch
    let en_ubl = read_xml_fixture("en16931_ubl_invoice.xml").expect("read en16931 ubl");
    let mismatch = oracle
        .validate_xml(ProfileId::XRechnung302Ubl, en_ubl.as_bytes())
        .expect_err("plain EN 16931 XML must not silently pass as XRechnung");
    assert!(
        matches!(
            mismatch,
            OracleError::ScenarioMismatch {
                profile: ProfileId::XRechnung302Ubl,
                ..
            }
        ),
        "expected ScenarioMismatch, got: {mismatch:?}"
    );

    // 4. Plain EN 16931 UBL XML sent to kosit-peppol (:8083) -> OracleError::UnmatchedScenario
    let peppol_unmatched = oracle
        .validate_xml(ProfileId::PeppolBis30, en_ubl.as_bytes())
        .expect_err("plain EN 16931 XML must not match a scenario on kosit-peppol");
    assert!(
        matches!(peppol_unmatched, OracleError::UnmatchedScenario { .. }),
        "expected UnmatchedScenario on kosit-peppol, got: {peppol_unmatched:?}"
    );

    // 5. Explicit `kosit_peppol_url = None` -> OracleError::EndpointNotConfigured
    let mut endpoints_without_peppol = OracleEndpoints::local_defaults();
    endpoints_without_peppol.kosit_peppol_url = None;
    let disabled_peppol_oracle =
        OracleClient::new(endpoints_without_peppol).expect("oracle without peppol");
    let peppol_err = disabled_peppol_oracle
        .validate_xml(ProfileId::PeppolBis30, en_ubl.as_bytes())
        .expect_err("unconfigured Peppol must return EndpointNotConfigured");
    assert!(
        matches!(
            peppol_err,
            OracleError::EndpointNotConfigured {
                profile: ProfileId::PeppolBis30
            }
        ),
        "expected EndpointNotConfigured, got: {peppol_err:?}"
    );
}
