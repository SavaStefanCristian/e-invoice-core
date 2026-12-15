//! Unified validation report and diagnostic contract shared across Tier-1 Rust
//! validation, Tier-2 KoSIT Schematron/XSD validation, and `veraPDF` PDF/A-3b checks.
//!
//! Mirrors the canonical diagnostic contract in `SPEC.md` §5.

use std::fmt;

use schemars::JsonSchema;
use serde::de;
use serde::{Deserialize, Deserializer, Serialize};

use crate::profile::ProfileId;

/// Validation execution tier that produced a [`ValidationReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum ValidationTier {
    /// Pure-Rust Tier-1 structural, arithmetic, and profile preflight validation.
    #[serde(rename = "tier1_rust")]
    Tier1Rust,
    /// Tier-2 KoSIT Validator XML Schema and Schematron oracle validation.
    #[serde(rename = "tier2_kosit")]
    Tier2Kosit,
    /// ISO 19005-3 PDF/A-3b validation executed by `veraPDF`.
    #[serde(rename = "pdfa3_verapdf")]
    PdfA3VeraPdf,
}

impl ValidationTier {
    /// Returns the canonical string representation of this validation tier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tier1Rust => "tier1_rust",
            Self::Tier2Kosit => "tier2_kosit",
            Self::PdfA3VeraPdf => "pdfa3_verapdf",
        }
    }
}

impl fmt::Display for ValidationTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Severity level of an individual [`Diagnostic`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum Severity {
    /// Fatal compliance violation that renders the document invalid.
    #[serde(rename = "error")]
    Error,
    /// Non-fatal compliance warning that does not reject the document.
    #[serde(rename = "warning")]
    Warning,
}

impl Severity {
    /// Returns the canonical string representation of this severity level.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }

    /// Returns `true` if this severity is [`Severity::Error`].
    #[must_use]
    pub const fn is_error(self) -> bool {
        matches!(self, Self::Error)
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Originating validator subsystem for a [`Diagnostic`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum DiagnosticSource {
    /// Pure-Rust Tier-1 preflight validator (`crates/tier1-validator`).
    #[serde(rename = "tier1")]
    Tier1,
    /// KoSIT Validator daemon (XSD / Schematron SVRL).
    #[serde(rename = "kosit")]
    Kosit,
    /// `veraPDF` PDF/A-3b validator.
    #[serde(rename = "verapdf")]
    VeraPdf,
}

impl DiagnosticSource {
    /// Returns the canonical string representation of this diagnostic source.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tier1 => "tier1",
            Self::Kosit => "kosit",
            Self::VeraPdf => "verapdf",
        }
    }
}

impl fmt::Display for DiagnosticSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Single structured compliance diagnostic emitted by Tier-1, KoSIT, or `veraPDF`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Diagnostic {
    /// Regulatory rule identifier (e.g., `"BR-CO-15"`, `"BR-DE-15"`, `"PEPPOL-EN16931-R010"`).
    pub rule_id: String,

    /// Diagnostic severity (`error` or `warning`).
    pub severity: Severity,

    /// Optional RFC 6901 JSON Pointer targeting the offending canonical invoice field
    /// (e.g., `"/totals/tax_inclusive_amount"`).
    #[serde(default)]
    pub json_pointer: Option<String>,

    /// Optional raw XML XPath location reported by Tier-2 KoSIT Schematron validation.
    #[serde(default)]
    pub xml_xpath: Option<String>,

    /// Developer-facing explanation of the rule violation.
    pub message: String,

    /// Optional actionable fix instruction.
    #[serde(default)]
    pub hint: Option<String>,

    /// Validator subsystem that produced this diagnostic.
    pub source: DiagnosticSource,
}

/// Unified compliance validation report produced by Tier-1, KoSIT, or `veraPDF`.
///
/// Invariant: [`Self::valid`] is guaranteed never to be `true` when any diagnostic
/// in [`Self::diagnostics`] has [`Severity::Error`]. Constructors, mutators, and
/// JSON deserialization all enforce this invariant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ValidationReport {
    /// Target e-invoice profile validated against.
    pub profile: ProfileId,

    /// Whether the validated document passed this validation tier.
    ///
    /// Always `false` whenever [`Self::diagnostics`] contains any [`Severity::Error`].
    pub valid: bool,

    /// Validation tier that produced this report.
    pub tier: ValidationTier,

    /// Ordered list of emitted compliance diagnostics.
    #[serde(default)]
    pub diagnostics: Vec<Diagnostic>,
}

impl ValidationReport {
    /// Constructs a [`ValidationReport`] whose `valid` flag is derived directly from
    /// the absence of [`Severity::Error`] entries in `diagnostics`.
    #[must_use]
    pub fn new(profile: ProfileId, tier: ValidationTier, diagnostics: Vec<Diagnostic>) -> Self {
        let valid = !diagnostics.iter().any(|d| d.severity.is_error());
        Self {
            profile,
            valid,
            tier,
            diagnostics,
        }
    }

    /// Constructs a [`ValidationReport`] with an explicit oracle acceptance flag,
    /// clamping `valid` to `false` whenever any [`Severity::Error`] diagnostic is present.
    #[must_use]
    pub fn with_validity(
        profile: ProfileId,
        tier: ValidationTier,
        valid: bool,
        diagnostics: Vec<Diagnostic>,
    ) -> Self {
        let has_errors = diagnostics.iter().any(|d| d.severity.is_error());
        Self {
            profile,
            valid: valid && !has_errors,
            tier,
            diagnostics,
        }
    }

    /// Appends a [`Diagnostic`] and automatically sets `valid = false` if its severity
    /// is [`Severity::Error`].
    pub fn push(&mut self, diagnostic: Diagnostic) {
        if diagnostic.severity.is_error() {
            self.valid = false;
        }
        self.diagnostics.push(diagnostic);
    }

    /// Returns `true` only when `self.valid` is `true` and zero error diagnostics exist.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.valid && !self.has_errors()
    }

    /// Returns `true` if any diagnostic has [`Severity::Error`].
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity.is_error())
    }

    /// Returns the number of diagnostics with [`Severity::Error`].
    #[must_use]
    pub fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity.is_error())
            .count()
    }

    /// Returns the number of diagnostics with [`Severity::Warning`].
    #[must_use]
    pub fn warning_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
            .count()
    }

    /// Returns `true` if any diagnostic matches the given `rule_id`.
    #[must_use]
    pub fn has_rule(&self, rule_id: &str) -> bool {
        self.diagnostics.iter().any(|d| d.rule_id == rule_id)
    }
}

impl<'de> Deserialize<'de> for ValidationReport {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ValidationReportWire {
            profile: ProfileId,
            valid: bool,
            tier: ValidationTier,
            #[serde(default)]
            diagnostics: Vec<Diagnostic>,
        }

        let wire = ValidationReportWire::deserialize(deserializer)?;
        let has_errors = wire.diagnostics.iter().any(|d| d.severity.is_error());
        if wire.valid && has_errors {
            return Err(de::Error::custom(
                "ValidationReport.valid cannot be true when error diagnostics are present",
            ));
        }

        Ok(Self {
            profile: wire.profile,
            valid: wire.valid,
            tier: wire.tier,
            diagnostics: wire.diagnostics,
        })
    }
}

#[cfg(test)]
mod tests {
    use schemars::schema_for;

    use super::{Diagnostic, DiagnosticSource, Severity, ValidationReport, ValidationTier};
    use crate::profile::ProfileId;

    fn sample_error_diagnostic() -> Diagnostic {
        Diagnostic {
            rule_id: "BR-CO-15".to_owned(),
            severity: Severity::Error,
            json_pointer: Some("/totals/tax_inclusive_amount".to_owned()),
            xml_xpath: Some("/Invoice[1]/LegalMonetaryTotal[1]/TaxInclusiveAmount[1]".to_owned()),
            message: "Invoice total amount with VAT must equal tax exclusive plus VAT total."
                .to_owned(),
            hint: Some("Set totals.tax_inclusive_amount = tax_exclusive + tax_total.".to_owned()),
            source: DiagnosticSource::Kosit,
        }
    }

    fn sample_warning_diagnostic() -> Diagnostic {
        Diagnostic {
            rule_id: "BR-CL-23".to_owned(),
            severity: Severity::Warning,
            json_pointer: None,
            xml_xpath: Some("/Invoice[1]/InvoiceLine[1]/InvoicedQuantity[1]".to_owned()),
            message: "Unit code is not in the standard EN 16931 subset.".to_owned(),
            hint: None,
            source: DiagnosticSource::Kosit,
        }
    }

    #[test]
    fn validation_report_and_diagnostic_roundtrip_json_losslessly() {
        let report = ValidationReport::new(
            ProfileId::XRechnung302Ubl,
            ValidationTier::Tier2Kosit,
            vec![sample_error_diagnostic(), sample_warning_diagnostic()],
        );
        assert!(!report.valid);
        assert!(!report.is_valid());
        assert_eq!(report.error_count(), 1);
        assert_eq!(report.warning_count(), 1);
        assert!(report.has_rule("BR-CO-15"));
        assert!(!report.has_rule("BR-DE-15"));

        let serialized = serde_json::to_string_pretty(&report).expect("serialize report");
        let parsed: ValidationReport =
            serde_json::from_str(&serialized).expect("deserialize report");
        assert_eq!(parsed, report);
    }

    #[test]
    fn omitted_optional_diagnostic_fields_default_to_none_and_empty() {
        let json = r#"{
          "profile": "en16931-cii",
          "valid": true,
          "tier": "tier2_kosit",
          "diagnostics": [
            {
              "rule_id": "BR-CL-23",
              "severity": "warning",
              "message": "Non-standard unit code.",
              "source": "kosit"
            }
          ]
        }"#;

        let report: ValidationReport = serde_json::from_str(json).expect("valid report");
        assert!(report.is_valid());
        assert_eq!(report.warning_count(), 1);
        assert_eq!(report.error_count(), 0);
        assert_eq!(report.diagnostics[0].json_pointer, None);
        assert_eq!(report.diagnostics[0].xml_xpath, None);
        assert_eq!(report.diagnostics[0].hint, None);

        let minimal_no_diagnostics = r#"{
          "profile": "facturx-1.09.2-en16931",
          "valid": true,
          "tier": "pdfa3_verapdf"
        }"#;
        let minimal: ValidationReport =
            serde_json::from_str(minimal_no_diagnostics).expect("minimal report");
        assert!(minimal.is_valid());
        assert!(minimal.diagnostics.is_empty());
    }

    #[test]
    fn valid_is_never_true_when_error_diagnostic_exists() {
        // Constructor clamps `valid` to `false` when an error diagnostic is present.
        let clamped = ValidationReport::with_validity(
            ProfileId::XRechnung302Cii,
            ValidationTier::Tier2Kosit,
            true,
            vec![sample_error_diagnostic()],
        );
        assert!(!clamped.valid);
        assert!(!clamped.is_valid());

        // `push` transitions `valid` from `true` to `false` on error.
        let mut mutable = ValidationReport::new(
            ProfileId::XRechnung302Cii,
            ValidationTier::Tier1Rust,
            vec![sample_warning_diagnostic()],
        );
        assert!(mutable.is_valid());
        mutable.push(sample_error_diagnostic());
        assert!(!mutable.valid);
        assert!(!mutable.is_valid());

        // Explicit `valid = false` without error diagnostics stays `false`.
        let rejected_without_errors = ValidationReport::with_validity(
            ProfileId::En16931Ubl,
            ValidationTier::Tier2Kosit,
            false,
            vec![],
        );
        assert!(!rejected_without_errors.valid);
        assert!(!rejected_without_errors.is_valid());

        // Deserializing `valid: true` alongside an `error` diagnostic MUST fail.
        let inconsistent_json = r#"{
          "profile": "xrechnung-3.0.2-ubl",
          "valid": true,
          "tier": "tier2_kosit",
          "diagnostics": [
            {
              "rule_id": "BR-CO-15",
              "severity": "error",
              "message": "Mismatch",
              "source": "kosit"
            }
          ]
        }"#;
        assert!(serde_json::from_str::<ValidationReport>(inconsistent_json).is_err());
    }

    #[test]
    fn unknown_fields_are_rejected_on_report_and_diagnostic() {
        let bad_report = r#"{
          "profile": "en16931-ubl",
          "valid": true,
          "tier": "tier1_rust",
          "diagnostics": [],
          "extra": 1
        }"#;
        assert!(serde_json::from_str::<ValidationReport>(bad_report).is_err());

        let bad_diagnostic = r#"{
          "rule_id": "BR-01",
          "severity": "error",
          "message": "Missing ID",
          "source": "tier1",
          "unexpected": true
        }"#;
        assert!(serde_json::from_str::<Diagnostic>(bad_diagnostic).is_err());
    }

    #[test]
    fn validation_report_json_schema_exports_cleanly_with_strict_objects() {
        let schema = schema_for!(ValidationReport);
        let value = serde_json::to_value(schema).expect("serialize schema");
        assert_eq!(
            value.get("title").and_then(|v| v.as_str()),
            Some("ValidationReport")
        );
        assert_eq!(
            value.get("additionalProperties").and_then(|v| v.as_bool()),
            Some(false)
        );

        let defs = value
            .get("$defs")
            .and_then(|v| v.as_object())
            .expect("$defs object");
        let diag_def = defs.get("Diagnostic").expect("Diagnostic definition");
        assert_eq!(
            diag_def
                .get("additionalProperties")
                .and_then(|v| v.as_bool()),
            Some(false)
        );
    }
}
