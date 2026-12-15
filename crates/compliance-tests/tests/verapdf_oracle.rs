use compliance_tests::{OracleClient, minimal_non_pdfa_pdf_bytes};
use e_invoice_schema::{DiagnosticSource, ProfileId, Severity, ValidationTier};
use e_invoice_validator_client::OracleError;

#[test]
fn verapdf_3b_reports_iso_19005_3_failures_for_non_pdfa_document() {
    let oracle = OracleClient::from_env().expect("oracle client");
    let pdf = minimal_non_pdfa_pdf_bytes();

    let res = oracle
        .validate_pdfa3_detailed(ProfileId::FacturX1092En16931, &pdf)
        .expect("veraPDF should parse valid PDF 1.4 and return non-compliant report");

    assert_eq!(res.http_status, 200);
    assert!(!res.report.valid);
    assert!(!res.report.is_valid());
    assert_eq!(res.report.profile, ProfileId::FacturX1092En16931);
    assert_eq!(res.report.tier, ValidationTier::PdfA3VeraPdf);
    assert!(!res.summary.compliant);
    assert!(res.summary.failed_rules > 0);
    assert!(
        !res.report.diagnostics.is_empty(),
        "expected ISO 19005-3 failure diagnostics for non-PDF/A PDF"
    );
    assert!(res.report.has_rule("ISO-19005-3:6.6.2.1-1"));

    for diag in &res.report.diagnostics {
        assert_eq!(diag.severity, Severity::Error);
        assert_eq!(diag.source, DiagnosticSource::VeraPdf);
        assert!(!diag.rule_id.is_empty());
        assert!(!diag.message.is_empty());
    }
}

#[test]
fn verapdf_3b_maps_malformed_non_pdf_bytes_to_malformed_pdf_error() {
    let oracle = OracleClient::from_env().expect("oracle client");
    let err = oracle
        .validate_pdfa3(
            ProfileId::FacturX1092En16931,
            b"not a valid pdf payload at all",
        )
        .expect_err("non-PDF bytes must return OracleError::MalformedPdf");

    assert!(
        matches!(err, OracleError::MalformedPdf { .. }),
        "expected OracleError::MalformedPdf, got: {err:?}"
    );
}
