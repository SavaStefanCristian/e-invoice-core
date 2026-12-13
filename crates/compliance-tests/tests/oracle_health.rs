use std::time::Duration;

use compliance_tests::{
    DEFAULT_KOSIT_FACTURX_URL, DEFAULT_KOSIT_XRECHNUNG_URL, DEFAULT_VERAPDF_URL,
};

fn env_or_default(var: &str, default: &str) -> String {
    std::env::var(var).unwrap_or_else(|_| default.to_string())
}

#[test]
fn compliance_oracle_endpoints_are_healthy() {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("HTTP client should construct");

    let kosit_endpoints = [
        env_or_default("KOSIT_XRECHNUNG_URL", DEFAULT_KOSIT_XRECHNUNG_URL),
        env_or_default("KOSIT_FACTURX_URL", DEFAULT_KOSIT_FACTURX_URL),
    ];

    for base_url in kosit_endpoints {
        let resp = client
            .get(format!("{base_url}/server/health"))
            .send()
            .expect("KoSIT daemon should be reachable");
        assert!(
            resp.status().is_success(),
            "KoSIT health check failed at {base_url}: {}",
            resp.status()
        );
        let body = resp.text().expect("KoSIT health response should be UTF-8");
        assert!(
            body.contains("UP"),
            "KoSIT health check at {base_url} did not report UP: {body}"
        );
    }

    let verapdf_url = env_or_default("VERAPDF_URL", DEFAULT_VERAPDF_URL);
    let verapdf = client
        .get(format!("{verapdf_url}/api/info"))
        .send()
        .expect("veraPDF REST service should be reachable");
    assert!(
        verapdf.status().is_success(),
        "veraPDF health check failed at {verapdf_url}: {}",
        verapdf.status()
    );
}
