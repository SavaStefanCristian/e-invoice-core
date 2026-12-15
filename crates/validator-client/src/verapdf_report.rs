//! Pure-Rust JSON parser for `veraPDF` REST (`verapdf/rest:v1.30.4`) responses.
//!
//! Covers both `GET /api/info` and `POST /api/validate/3b` (`Accept: application/json`),
//! mapping failed ISO 19005-3 rules into the unified [`ValidationReport`] contract and
//! `taskException` parse errors into [`OracleError::MalformedPdf`].

use e_invoice_schema::{
    Diagnostic, DiagnosticSource, ProfileId, Severity, ValidationReport, ValidationTier,
};
use serde::Deserialize;

use crate::error::OracleError;

/// Summary metadata returned by `veraPDF` `GET /api/info`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VeraPdfInfo {
    /// Operating system name reported by the container (e.g., `"Linux"`).
    pub os_name: Option<String>,
    /// Java runtime version reported by the container (e.g., `"11.0.33"`).
    pub java_version: Option<String>,
    /// Container host name reported by the service.
    pub server_host: Option<String>,
}

/// Summary statistics extracted from a `veraPDF` validation job result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VeraPdfSummary {
    /// Whether `veraPDF` declared the PDF compliant with the requested flavour (`3b`).
    pub compliant: bool,
    /// Name of the validation profile executed (e.g., `"PDF/A-3b validation profile"`).
    pub profile_name: Option<String>,
    /// Human-readable compliance statement from `veraPDF`.
    pub statement: Option<String>,
    /// Number of passed ISO 19005-3 rules.
    pub passed_rules: u64,
    /// Number of failed ISO 19005-3 rules.
    pub failed_rules: u64,
    /// Number of passed atomic checks.
    pub passed_checks: u64,
    /// Number of failed atomic checks.
    pub failed_checks: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawVeraPdfInfo {
    os: Option<RawInfoOs>,
    java: Option<RawInfoJava>,
    server: Option<RawInfoServer>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawInfoOs {
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawInfoJava {
    version: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawInfoServer {
    host_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawVeraPdfEnvelope {
    report: RawVeraPdfReport,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawVeraPdfReport {
    #[serde(default)]
    jobs: Vec<RawVeraPdfJob>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawVeraPdfJob {
    #[serde(default)]
    validation_result: Vec<RawValidationResult>,
    task_exception: Option<RawTaskException>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTaskException {
    #[serde(rename = "type")]
    exception_type: Option<String>,
    exception: Option<String>,
    exception_message: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawValidationResult {
    compliant: bool,
    profile_name: Option<String>,
    statement: Option<String>,
    details: Option<RawValidationDetails>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawValidationDetails {
    #[serde(default)]
    passed_rules: u64,
    #[serde(default)]
    failed_rules: u64,
    #[serde(default)]
    passed_checks: u64,
    #[serde(default)]
    failed_checks: u64,
    #[serde(default)]
    rule_summaries: Vec<RawRuleSummary>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRuleSummary {
    rule_status: Option<String>,
    specification: Option<String>,
    clause: Option<String>,
    test_number: Option<u32>,
    status: Option<String>,
    #[serde(default)]
    failed_checks: u64,
    description: Option<String>,
    object: Option<String>,
    test: Option<String>,
    #[serde(default)]
    checks: Vec<RawRuleCheck>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRuleCheck {
    status: Option<String>,
    context: Option<String>,
}

/// Parses the JSON payload returned by `veraPDF` `GET /api/info`.
pub fn parse_verapdf_info(json: &[u8]) -> Result<VeraPdfInfo, OracleError> {
    let raw: RawVeraPdfInfo =
        serde_json::from_slice(json).map_err(|e| OracleError::InvalidVeraPdfReport {
            message: format!("failed to parse veraPDF /api/info JSON: {e}"),
        })?;

    Ok(VeraPdfInfo {
        os_name: raw.os.and_then(|o| o.name),
        java_version: raw.java.and_then(|j| j.version),
        server_host: raw.server.and_then(|s| s.host_name),
    })
}

/// Formats a stable rule identifier such as `"ISO-19005-3:6.6.2.1-1"` from a `veraPDF` rule summary.
fn format_verapdf_rule_id(rule: &RawRuleSummary) -> String {
    let spec_tag = match rule.specification.as_deref() {
        Some(spec) if spec.contains("19005-3") => "ISO-19005-3".to_owned(),
        Some(spec) if !spec.trim().is_empty() => spec.trim().replace(' ', "-"),
        _ => "VERAPDF".to_owned(),
    };
    let clause = rule
        .clause
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown");

    match rule.test_number {
        Some(test_no) => format!("{spec_tag}:{clause}-{test_no}"),
        None => format!("{spec_tag}:{clause}"),
    }
}

/// Builds a concise developer-facing hint citing the PDF model object, assertion test, and context.
fn format_verapdf_hint(rule: &RawRuleSummary) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(obj) = rule
        .object
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("object `{obj}`"));
    }
    if let Some(test) = rule
        .test
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("test `{test}`"));
    }

    let contexts: Vec<&str> = rule
        .checks
        .iter()
        .filter(|c| {
            c.status
                .as_deref()
                .is_none_or(|s| s.eq_ignore_ascii_case("failed"))
        })
        .filter_map(|c| {
            c.context
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .take(3)
        .collect();
    if !contexts.is_empty() {
        parts.push(format!("at {}", contexts.join(", ")));
    }

    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" "))
    }
}

/// Parses a `verapdf/rest:v1.30.4` JSON validation response (`POST /api/validate/3b`).
///
/// Maps `taskException` payloads (malformed/unparseable PDF inputs) to [`OracleError::MalformedPdf`],
/// and maps `validationResult[0]` into a unified [`ValidationReport`] (`PdfA3VeraPdf`) + [`VeraPdfSummary`].
pub fn parse_verapdf_report(
    endpoint: &str,
    profile: ProfileId,
    json: &[u8],
) -> Result<(ValidationReport, VeraPdfSummary), OracleError> {
    let envelope: RawVeraPdfEnvelope =
        serde_json::from_slice(json).map_err(|e| OracleError::InvalidVeraPdfReport {
            message: format!("failed to parse veraPDF JSON report: {e}"),
        })?;

    let job = envelope.report.jobs.into_iter().next().ok_or_else(|| {
        OracleError::InvalidVeraPdfReport {
            message: "veraPDF JSON report contained no jobs".to_owned(),
        }
    })?;

    if let Some(exc) = job.task_exception {
        let kind = exc
            .exception_type
            .as_deref()
            .unwrap_or("EXCEPTION")
            .trim()
            .to_owned();
        let detail_msg = exc
            .exception_message
            .or(exc.exception)
            .unwrap_or_else(|| "veraPDF failed to process PDF stream".to_owned());
        return Err(OracleError::MalformedPdf {
            endpoint: endpoint.to_owned(),
            detail: format!("{kind}: {detail_msg}"),
        });
    }

    let result = job.validation_result.into_iter().next().ok_or_else(|| {
        OracleError::InvalidVeraPdfReport {
            message: "veraPDF job contained neither validationResult nor taskException".to_owned(),
        }
    })?;

    let details = result.details.unwrap_or(RawValidationDetails {
        passed_rules: 0,
        failed_rules: 0,
        passed_checks: 0,
        failed_checks: 0,
        rule_summaries: Vec::new(),
    });

    let mut diagnostics = Vec::new();
    for rule in &details.rule_summaries {
        let is_failed = rule
            .rule_status
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("FAILED"))
            || rule
                .status
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("failed"))
            || rule.failed_checks > 0;

        if !is_failed {
            continue;
        }

        let rule_id = format_verapdf_rule_id(rule);
        let message = rule
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("PDF/A-3b validation rule `{rule_id}` failed."));

        diagnostics.push(Diagnostic {
            rule_id,
            severity: Severity::Error,
            json_pointer: None,
            xml_xpath: None,
            message,
            hint: format_verapdf_hint(rule),
            source: DiagnosticSource::VeraPdf,
        });
    }

    let summary = VeraPdfSummary {
        compliant: result.compliant && diagnostics.is_empty(),
        profile_name: result.profile_name,
        statement: result.statement,
        passed_rules: details.passed_rules,
        failed_rules: details.failed_rules,
        passed_checks: details.passed_checks,
        failed_checks: details.failed_checks,
    };

    let report = ValidationReport::with_validity(
        profile,
        ValidationTier::PdfA3VeraPdf,
        result.compliant,
        diagnostics,
    );

    Ok((report, summary))
}

#[cfg(test)]
mod tests {
    use e_invoice_schema::{DiagnosticSource, ProfileId, Severity, ValidationTier};

    use super::{parse_verapdf_info, parse_verapdf_report};
    use crate::error::OracleError;

    /// Sanitized JSON fixture captured directly from `verapdf/rest:v1.30.4` `GET /api/info`.
    const FIXTURE_INFO_JSON: &[u8] = br#"{"os":{"name":"Linux","version":"6.18.0","architecture":"amd64"},"java":{"vendor":"Amazon.com Inc.","version":"11.0.33","architecture":"x64","home":"/opt/java/openjdk"},"server":{"ipAddress":"127.0.0.1","hostName":"verapdf-oracle","machAddress":"00-00-00-00-00-00"}}"#;

    /// Sanitized JSON fixture captured directly from `verapdf/rest:v1.30.4` `POST /api/validate/3b`
    /// for a minimal valid PDF 1.4 that fails PDF/A-3b checks.
    const FIXTURE_NON_COMPLIANT_3B_JSON: &[u8] = br#"{
      "report": {
        "buildInformation": {
          "releaseDetails": [
            { "id": "core", "version": "1.30.4", "buildDate": 1794229620000 },
            { "id": "verapdf-rest", "version": "1.30.4", "buildDate": 1794270240000 }
          ]
        },
        "jobs": [
          {
            "itemDetails": { "name": "synthetic_pdf14.pdf", "size": 329 },
            "validationResult": [
              {
                "details": {
                  "passedRules": 143,
                  "failedRules": 3,
                  "passedChecks": 39,
                  "failedChecks": 3,
                  "ruleSummaries": [
                    {
                      "ruleStatus": "FAILED",
                      "specification": "ISO 19005-3:2012",
                      "clause": "6.6.2.1",
                      "testNumber": 1,
                      "status": "failed",
                      "failedChecks": 1,
                      "description": "The Catalog dictionary of a conforming file shall contain the Metadata key whose value is a metadata stream as defined in ISO 32000-1:2008, 14.3.2.",
                      "object": "PDDocument",
                      "test": "containsMetadata == true",
                      "checks": [
                        { "status": "failed", "context": "root/document[0]", "errorArguments": [] }
                      ]
                    },
                    {
                      "ruleStatus": "FAILED",
                      "specification": "ISO 19005-3:2012",
                      "clause": "6.1.2",
                      "testNumber": 2,
                      "status": "failed",
                      "failedChecks": 1,
                      "description": "The aforementioned EOL marker shall be immediately followed by a % (25h) character followed by at least four bytes, each of whose encoded byte values shall have a decimal value greater than 127",
                      "object": "CosDocument",
                      "test": "headerByte1 > 127 && headerByte2 > 127 && headerByte3 > 127 && headerByte4 > 127",
                      "checks": [
                        { "status": "failed", "context": "root", "errorArguments": [] }
                      ]
                    },
                    {
                      "ruleStatus": "FAILED",
                      "specification": "ISO 19005-3:2012",
                      "clause": "6.1.3",
                      "testNumber": 1,
                      "status": "failed",
                      "failedChecks": 1,
                      "description": "The file trailer dictionary shall contain the ID keyword whose value shall be File Identifiers as defined in ISO 32000-1:2008, 14.4",
                      "object": "CosDocument",
                      "test": "lastID != null && lastID.length() > 0",
                      "checks": [
                        { "status": "failed", "context": "root", "errorArguments": [] }
                      ]
                    }
                  ]
                },
                "jobEndStatus": "normal",
                "profileName": "PDF/A-3b validation profile",
                "statement": "PDF file is not compliant with Validation Profile requirements.",
                "compliant": false
              }
            ]
          }
        ]
      }
    }"#;

    /// Sanitized compliant `verapdf/rest:v1.30.4` response fixture.
    const FIXTURE_COMPLIANT_3B_JSON: &[u8] = br#"{
      "report": {
        "jobs": [
          {
            "itemDetails": { "name": "synthetic_pdfa3b.pdf", "size": 4096 },
            "validationResult": [
              {
                "details": {
                  "passedRules": 146,
                  "failedRules": 0,
                  "passedChecks": 120,
                  "failedChecks": 0,
                  "ruleSummaries": []
                },
                "jobEndStatus": "normal",
                "profileName": "PDF/A-3b validation profile",
                "statement": "PDF file is compliant with Validation Profile requirements.",
                "compliant": true
              }
            ]
          }
        ]
      }
    }"#;

    /// Sanitized `taskException` fixture captured directly from `verapdf/rest:v1.30.4` when
    /// submitting malformed/non-PDF bytes.
    const FIXTURE_PARSE_EXCEPTION_JSON: &[u8] = br#"{
      "report": {
        "jobs": [
          {
            "itemDetails": { "name": "not_a_pdf.bin", "size": 27 },
            "taskException": {
              "exception": "Couldn't parse stream",
              "type": "PARSE",
              "exceptionMessage": "Exception: Couldn't parse stream caused by exception: End of file is reached",
              "executed": true,
              "success": false
            }
          }
        ]
      }
    }"#;

    #[test]
    fn parses_verapdf_api_info_fixture() {
        let info = parse_verapdf_info(FIXTURE_INFO_JSON).expect("valid /api/info");
        assert_eq!(info.os_name.as_deref(), Some("Linux"));
        assert_eq!(info.java_version.as_deref(), Some("11.0.33"));
        assert_eq!(info.server_host.as_deref(), Some("verapdf-oracle"));
    }

    #[test]
    fn parses_non_compliant_3b_report_into_unified_diagnostics() {
        let (report, summary) = parse_verapdf_report(
            "http://127.0.0.1:8084/api/validate/3b",
            ProfileId::FacturX1092En16931,
            FIXTURE_NON_COMPLIANT_3B_JSON,
        )
        .expect("parse non-compliant report");

        assert!(!report.valid);
        assert_eq!(report.profile, ProfileId::FacturX1092En16931);
        assert_eq!(report.tier, ValidationTier::PdfA3VeraPdf);
        assert_eq!(report.diagnostics.len(), 3);
        assert_eq!(summary.passed_rules, 143);
        assert_eq!(summary.failed_rules, 3);
        assert!(!summary.compliant);

        let first = &report.diagnostics[0];
        assert_eq!(first.rule_id, "ISO-19005-3:6.6.2.1-1");
        assert_eq!(first.severity, Severity::Error);
        assert_eq!(first.source, DiagnosticSource::VeraPdf);
        assert!(first.message.contains("Metadata"));
        assert!(
            first
                .hint
                .as_deref()
                .is_some_and(|h| h.contains("PDDocument") && h.contains("root/document[0]"))
        );

        assert!(report.has_rule("ISO-19005-3:6.1.2-2"));
        assert!(report.has_rule("ISO-19005-3:6.1.3-1"));
    }

    #[test]
    fn parses_compliant_3b_report() {
        let (report, summary) = parse_verapdf_report(
            "http://127.0.0.1:8084/api/validate/3b",
            ProfileId::FacturX1092En16931,
            FIXTURE_COMPLIANT_3B_JSON,
        )
        .expect("parse compliant report");

        assert!(report.valid);
        assert!(report.diagnostics.is_empty());
        assert!(summary.compliant);
        assert_eq!(summary.passed_rules, 146);
        assert_eq!(summary.failed_rules, 0);
    }

    #[test]
    fn maps_verapdf_parse_task_exception_to_malformed_pdf() {
        let err = parse_verapdf_report(
            "http://127.0.0.1:8084/api/validate/3b",
            ProfileId::FacturX1092En16931,
            FIXTURE_PARSE_EXCEPTION_JSON,
        )
        .expect_err("taskException must return MalformedPdf");

        assert!(matches!(err, OracleError::MalformedPdf { .. }));
        assert!(err.to_string().contains("PARSE"));
    }

    #[test]
    fn rejects_invalid_json_or_empty_jobs() {
        assert!(matches!(
            parse_verapdf_report(
                "http://127.0.0.1:8084/api/validate/3b",
                ProfileId::FacturX1092En16931,
                b"{not json"
            ),
            Err(OracleError::InvalidVeraPdfReport { .. })
        ));
        assert!(matches!(
            parse_verapdf_report(
                "http://127.0.0.1:8084/api/validate/3b",
                ProfileId::FacturX1092En16931,
                br#"{"report":{"jobs":[]}}"#
            ),
            Err(OracleError::InvalidVeraPdfReport { .. })
        ));
    }
}
