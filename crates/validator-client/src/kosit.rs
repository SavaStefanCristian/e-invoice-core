//! Blocking HTTP client for the local KoSIT Validator daemon (`GET /server/health`, `POST /`).

use std::time::Duration;

use e_invoice_schema::{ProfileId, ValidationReport, ValidationTier};
use reqwest::header::CONTENT_TYPE;

use crate::endpoints::normalize_base_url;
use crate::error::{MAX_ERROR_SNIPPET_CHARS, OracleError, truncate_snippet};
use crate::kosit_report::{KositHealth, KositReport, parse_kosit_health, parse_kosit_report};
use crate::resolver::XPathResolver;

/// Default connect timeout for oracle HTTP clients.
pub(crate) const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Default per-request timeout for oracle HTTP clients.
pub(crate) const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Detailed output returned by [`KositClient::validate_xml_detailed`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KositValidationResult {
    /// HTTP status code returned by KoSIT (`200` for accepted, `406` for rejected).
    pub http_status: u16,
    /// Normalized unified validation report (`Tier2Kosit`).
    pub report: ValidationReport,
    /// Full parsed KoSIT VARL report including matched scenario name and `Information` messages.
    pub kosit_report: KositReport,
}

/// Blocking HTTP client targeting a single KoSIT Validator daemon instance.
#[derive(Debug, Clone)]
pub struct KositClient {
    base_url: String,
    http: reqwest::blocking::Client,
}

impl KositClient {
    /// Creates a new [`KositClient`] with default connect (5s) and request (30s) timeouts.
    pub fn new(base_url: impl AsRef<str>) -> Result<Self, OracleError> {
        Self::with_timeout(base_url, DEFAULT_REQUEST_TIMEOUT)
    }

    /// Creates a new [`KositClient`] with an explicit per-request timeout.
    pub fn with_timeout(base_url: impl AsRef<str>, timeout: Duration) -> Result<Self, OracleError> {
        let http = reqwest::blocking::Client::builder()
            .connect_timeout(DEFAULT_CONNECT_TIMEOUT)
            .timeout(timeout)
            .build()
            .map_err(OracleError::HttpClientInit)?;
        Self::with_http_client(base_url, http)
    }

    /// Creates a new [`KositClient`] sharing an existing [`reqwest::blocking::Client`].
    pub fn with_http_client(
        base_url: impl AsRef<str>,
        http: reqwest::blocking::Client,
    ) -> Result<Self, OracleError> {
        let base_url = normalize_base_url(base_url.as_ref())?;
        Ok(Self { base_url, http })
    }

    /// Returns the normalized base URL of this KoSIT daemon.
    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Queries `GET /server/health` and verifies that KoSIT responds with HTTP `200 OK` and status `UP`.
    pub fn health(&self) -> Result<KositHealth, OracleError> {
        let endpoint = format!("{}/server/health", self.base_url);
        let resp =
            self.http
                .get(&endpoint)
                .send()
                .map_err(|source| OracleError::HttpTransport {
                    endpoint: endpoint.clone(),
                    source,
                })?;

        let status = resp.status().as_u16();
        let bytes = resp.bytes().map_err(|source| OracleError::HttpTransport {
            endpoint: endpoint.clone(),
            source,
        })?;
        let text = String::from_utf8_lossy(&bytes);

        if status != 200 {
            return Err(OracleError::UnhealthyService {
                endpoint,
                status,
                body_snippet: truncate_snippet(&text, MAX_ERROR_SNIPPET_CHARS),
            });
        }

        let health = parse_kosit_health(&bytes).map_err(|_| OracleError::UnhealthyService {
            endpoint: endpoint.clone(),
            status,
            body_snippet: truncate_snippet(&text, MAX_ERROR_SNIPPET_CHARS),
        })?;

        if !health.status.eq_ignore_ascii_case("UP") {
            return Err(OracleError::UnhealthyService {
                endpoint,
                status,
                body_snippet: truncate_snippet(&text, MAX_ERROR_SNIPPET_CHARS),
            });
        }

        Ok(health)
    }

    /// Validates raw CII/UBL XML bytes against KoSIT (`POST /`) for `profile` without XPath resolution.
    pub fn validate_xml(
        &self,
        profile: ProfileId,
        xml_bytes: &[u8],
    ) -> Result<ValidationReport, OracleError> {
        self.validate_xml_detailed(profile, xml_bytes, None)
            .map(|res| res.report)
    }

    /// Validates raw CII/UBL XML bytes against KoSIT (`POST /`) and resolves SVRL XPaths via `resolver`.
    pub fn validate_xml_with_resolver(
        &self,
        profile: ProfileId,
        xml_bytes: &[u8],
        resolver: &dyn XPathResolver,
    ) -> Result<ValidationReport, OracleError> {
        self.validate_xml_detailed(profile, xml_bytes, Some(resolver))
            .map(|res| res.report)
    }

    /// Validates raw CII/UBL XML bytes against KoSIT (`POST /`) and returns the full [`KositValidationResult`].
    ///
    /// - HTTP `200 OK` -> `ValidationReport { valid: true, .. }` (clamped to `false` if any `Error` exists).
    /// - HTTP `406 Not Acceptable` -> expected invalid-document path -> `ValidationReport { valid: false, .. }`
    ///   (or [`OracleError::UnmatchedScenario`] / [`OracleError::MalformedXml`] if `<rep:noScenarioMatched>`).
    /// - HTTP `422 Unprocessable Entity` -> [`OracleError::MalformedXml`] when `val-xml` failed, else
    ///   [`OracleError::UnmatchedScenario`].
    /// - HTTP `400 Bad Request` -> [`OracleError::MalformedXml`].
    /// - When `scenario_matched == true`, verifies that the matched KoSIT scenario name belongs to
    ///   `profile.spec()`, returning [`OracleError::ScenarioMismatch`] otherwise.
    pub fn validate_xml_detailed(
        &self,
        profile: ProfileId,
        xml_bytes: &[u8],
        resolver: Option<&dyn XPathResolver>,
    ) -> Result<KositValidationResult, OracleError> {
        if xml_bytes.is_empty() {
            return Err(OracleError::InvalidInput {
                reason: "XML payload must not be empty",
            });
        }

        let endpoint = format!("{}/", self.base_url);
        let resp = self
            .http
            .post(&endpoint)
            .header(CONTENT_TYPE, "application/xml")
            .body(xml_bytes.to_vec())
            .send()
            .map_err(|source| OracleError::HttpTransport {
                endpoint: endpoint.clone(),
                source,
            })?;

        let status = resp.status().as_u16();
        let body = resp.bytes().map_err(|source| OracleError::HttpTransport {
            endpoint: endpoint.clone(),
            source,
        })?;

        interpret_kosit_http_response(&endpoint, profile, status, &body, resolver)
    }
}

/// Pure status-and-body classifier for KoSIT HTTP validation responses (tested offline).
pub(crate) fn interpret_kosit_http_response(
    endpoint: &str,
    profile: ProfileId,
    status: u16,
    body: &[u8],
    resolver: Option<&dyn XPathResolver>,
) -> Result<KositValidationResult, OracleError> {
    match status {
        200 | 406 | 422 | 400 => match parse_kosit_report(body) {
            Ok(kosit_report) => {
                // Distinguish unmatched scenario vs XML well-formedness failure BEFORE checking
                // ScenarioMismatch so unmatched scenarios always yield `UnmatchedScenario`.
                if !kosit_report.scenario_matched {
                    let detail = kosit_report.summary_detail();
                    if kosit_report.has_wellformedness_error || status == 400 {
                        return Err(OracleError::MalformedXml {
                            endpoint: endpoint.to_owned(),
                            status,
                            detail,
                        });
                    }
                    return Err(OracleError::UnmatchedScenario {
                        endpoint: endpoint.to_owned(),
                        status,
                        detail,
                    });
                }

                // `scenario_matched == true` is guaranteed here: verify matched scenario belongs to `profile`.
                let spec = profile.spec();
                let mut expected = vec![spec.kosit_scenario_id];
                if let Some(cn) = spec.kosit_credit_note_scenario_id {
                    expected.push(cn);
                }
                if let Some(ref actual) = kosit_report.matched_scenario
                    && !expected.contains(&actual.as_str())
                {
                    return Err(OracleError::ScenarioMismatch {
                        profile,
                        expected,
                        actual: actual.clone(),
                    });
                }

                let mut report = kosit_report.to_validation_report(profile, resolver);
                // HTTP 406 (or any non-200 status) can never produce `valid == true`, and
                // `ValidationReport::with_validity` guarantees `valid` is never `true` with Error diagnostics.
                report = ValidationReport::with_validity(
                    profile,
                    ValidationTier::Tier2Kosit,
                    status == 200 && report.valid,
                    report.diagnostics,
                );

                Ok(KositValidationResult {
                    http_status: status,
                    report,
                    kosit_report,
                })
            }
            Err(parse_err) => {
                let text = String::from_utf8_lossy(body);
                let detail = truncate_snippet(&text, MAX_ERROR_SNIPPET_CHARS);
                match status {
                    400 => Err(OracleError::MalformedXml {
                        endpoint: endpoint.to_owned(),
                        status,
                        detail,
                    }),
                    422 => Err(OracleError::UnmatchedScenario {
                        endpoint: endpoint.to_owned(),
                        status,
                        detail,
                    }),
                    _ => Err(parse_err),
                }
            }
        },
        _ => {
            let text = String::from_utf8_lossy(body);
            Err(OracleError::UnexpectedHttpStatus {
                endpoint: endpoint.to_owned(),
                status,
                body_snippet: truncate_snippet(&text, MAX_ERROR_SNIPPET_CHARS),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use e_invoice_schema::ProfileId;

    use super::{KositClient, interpret_kosit_http_response};
    use crate::error::OracleError;

    #[test]
    fn rejects_empty_xml_input_without_network() {
        let client = KositClient::new("http://127.0.0.1:8081").expect("valid client");
        let err = client
            .validate_xml(ProfileId::En16931Ubl, b"")
            .expect_err("empty xml must fail");
        assert!(matches!(err, OracleError::InvalidInput { .. }));
    }

    #[test]
    fn unmatched_scenario_returns_unmatched_and_never_scenario_mismatch() {
        let body = br#"<?xml version="1.0" encoding="UTF-8"?>
<rep:report xmlns:rep="http://www.xoev.de/de/validator/varl/1" varlVersion="1.0.0" valid="false">
  <rep:noScenarioMatched>
    <rep:validationStepResult id="val-xml" valid="true"/>
  </rep:noScenarioMatched>
  <rep:assessment><rep:reject/></rep:assessment>
</rep:report>"#;

        for status in [406, 422] {
            let err = interpret_kosit_http_response(
                "http://127.0.0.1:8081/",
                ProfileId::XRechnung302Ubl,
                status,
                body,
                None,
            )
            .expect_err("unmatched scenario");
            assert!(
                matches!(err, OracleError::UnmatchedScenario { .. }),
                "expected UnmatchedScenario for HTTP {status}, got {err:?}"
            );
        }
    }

    #[test]
    fn malformed_xml_with_val_xml_failure_returns_malformed_xml() {
        let body = br#"<?xml version="1.0" encoding="UTF-8"?>
<rep:report xmlns:rep="http://www.xoev.de/de/validator/varl/1" varlVersion="1.0.0" valid="false">
  <rep:noScenarioMatched>
    <rep:validationStepResult id="val-xml" valid="false">
      <rep:message id="val-xml.1" level="error" code="generic-error">SXXP0003 parse error</rep:message>
    </rep:validationStepResult>
  </rep:noScenarioMatched>
  <rep:assessment><rep:reject/></rep:assessment>
</rep:report>"#;

        for status in [400, 406, 422] {
            let err = interpret_kosit_http_response(
                "http://127.0.0.1:8081/",
                ProfileId::XRechnung302Ubl,
                status,
                body,
                None,
            )
            .expect_err("malformed xml");
            assert!(
                matches!(err, OracleError::MalformedXml { .. }),
                "expected MalformedXml for HTTP {status}, got {err:?}"
            );
        }
    }

    #[test]
    fn scenario_mismatch_triggers_only_when_scenario_matched_differs_from_profile() {
        let plain_en16931_report = br#"<?xml version="1.0" encoding="UTF-8"?>
<rep:report xmlns:rep="http://www.xoev.de/de/validator/varl/1"
            xmlns:s="http://www.xoev.de/de/validator/framework/1/scenarios"
            varlVersion="1.0.0" valid="true">
  <rep:scenarioMatched>
    <s:scenario><s:name>EN16931 (UBL Invoice)</s:name></s:scenario>
    <rep:validationStepResult id="val-xsd" valid="true"/>
  </rep:scenarioMatched>
  <rep:assessment><rep:accept/></rep:assessment>
</rep:report>"#;

        // Matching profile succeeds
        let ok = interpret_kosit_http_response(
            "http://127.0.0.1:8081/",
            ProfileId::En16931Ubl,
            200,
            plain_en16931_report,
            None,
        )
        .expect("matching scenario succeeds");
        assert!(ok.report.valid);
        assert_eq!(ok.http_status, 200);

        // Wrong profile returns ScenarioMismatch
        let err = interpret_kosit_http_response(
            "http://127.0.0.1:8081/",
            ProfileId::XRechnung302Ubl,
            200,
            plain_en16931_report,
            None,
        )
        .expect_err("wrong scenario must fail");
        assert!(matches!(
            err,
            OracleError::ScenarioMismatch {
                profile: ProfileId::XRechnung302Ubl,
                ..
            }
        ));
    }

    #[test]
    fn plain_400_and_422_and_500_without_report_body_map_cleanly() {
        assert!(matches!(
            interpret_kosit_http_response(
                "http://127.0.0.1:8081/",
                ProfileId::En16931Cii,
                400,
                b"Bad Request",
                None
            ),
            Err(OracleError::MalformedXml { status: 400, .. })
        ));
        assert!(matches!(
            interpret_kosit_http_response(
                "http://127.0.0.1:8081/",
                ProfileId::En16931Cii,
                422,
                b"Unprocessable Entity",
                None
            ),
            Err(OracleError::UnmatchedScenario { status: 422, .. })
        ));
        assert!(matches!(
            interpret_kosit_http_response(
                "http://127.0.0.1:8081/",
                ProfileId::En16931Cii,
                503,
                b"Service Unavailable",
                None
            ),
            Err(OracleError::UnexpectedHttpStatus { status: 503, .. })
        ));
    }
}
