use compliance_tests::OracleClient;
use e_invoice_schema::ProfileId;

#[test]
fn compliance_oracle_endpoints_are_healthy() {
    let oracle = OracleClient::from_env().expect("oracle client should construct");

    for profile in [
        ProfileId::XRechnung302Ubl,
        ProfileId::FacturX1092En16931,
        ProfileId::PeppolBis30,
    ] {
        let kosit = oracle
            .kosit_for(profile)
            .expect("KoSIT endpoint should be configured");
        let health = kosit
            .health()
            .expect("KoSIT daemon should report healthy UP status");
        assert!(
            health.status.eq_ignore_ascii_case("UP"),
            "KoSIT health check at {} did not report UP: {health:?}",
            kosit.base_url()
        );
        assert_eq!(health.application_version.as_deref(), Some("1.6.3"));
    }

    let verapdf = oracle.verapdf().expect("veraPDF client should construct");
    let info = verapdf
        .health()
        .expect("veraPDF REST service should report healthy info");
    assert!(
        info.java_version.is_some(),
        "expected Java version metadata from veraPDF /api/info, got: {info:?}"
    );
}
