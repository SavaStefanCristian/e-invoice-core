//! Deterministic human-readable (`text`) and structured (`json`) output formatters.

use std::io::Write;

use e_invoice_pdf::ExtractedXmlAsset;
use e_invoice_schema::{
    Diagnostic, ParseWarning, ParsedInvoice, ProfileId, ProfileSpec, Severity, ValidationReport,
    XmlSyntax,
};
use serde::Serialize;

use crate::cli::OutputFormat;
use crate::error::CliError;
use crate::io::write_line_stream;

/// Structured JSON envelope emitted by `e-invoice compile --format json`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct CompileOutput {
    /// Target e-invoice profile identifier.
    pub(crate) profile: ProfileId,
    /// Target XML syntax binding.
    pub(crate) syntax: XmlSyntax,
    /// Whether all executed validation tiers succeeded.
    pub(crate) valid: bool,
    /// Written output destinations (`None` when not requested or when validation failed).
    pub(crate) outputs: CompileOutputPaths,
    /// Validation reports collected in execution order.
    pub(crate) reports: Vec<ValidationReport>,
}

/// Output artifact paths recorded inside [`CompileOutput`].
#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct CompileOutputPaths {
    /// Written XML file path (if `--out-xml` was supplied and validation passed).
    pub(crate) xml: Option<String>,
    /// Written PDF/A-3b file path (if `--out-pdf` was supplied and validation passed).
    pub(crate) pdf: Option<String>,
}

/// Structured JSON envelope emitted by `e-invoice preview-svg --format json`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct PreviewSvgOutput {
    /// Number of rendered SVG pages.
    pub(crate) page_count: usize,
    /// Ordered list of written per-page SVG file paths.
    pub(crate) files: Vec<String>,
}

/// Structured summary of a registered [`ProfileSpec`] for `e-invoice profiles`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ProfileSummary {
    /// Canonical versioned profile identifier.
    pub(crate) id: ProfileId,
    /// Target XML syntax (`cii-d16b` or `ubl-2.1`).
    pub(crate) syntax: XmlSyntax,
    /// EN 16931 `BT-24` CustomizationID URN.
    pub(crate) customization_id: &'static str,
    /// Optional EN 16931 `BT-23` ProfileID URN.
    pub(crate) default_profile_id: Option<&'static str>,
    /// Whether hybrid PDF/A-3b output is supported.
    pub(crate) supports_hybrid_pdf: bool,
    /// Whether hybrid PDF/A-3b is enabled by default for this profile.
    pub(crate) hybrid_pdf_by_default: bool,
    /// Embedded XML filename inside hybrid PDF/A-3b output, if supported.
    pub(crate) embedded_filename: Option<&'static str>,
}

impl From<&ProfileSpec> for ProfileSummary {
    fn from(spec: &ProfileSpec) -> Self {
        Self {
            id: spec.id,
            syntax: spec.syntax,
            customization_id: spec.customization_id,
            default_profile_id: spec.default_profile_id,
            supports_hybrid_pdf: spec.supports_hybrid_pdf(),
            hybrid_pdf_by_default: spec.hybrid_pdf_by_default(),
            embedded_filename: spec.hybrid_config.map(|cfg| cfg.embedded_filename),
        }
    }
}

/// Serializes `value` as pretty-printed JSON followed by a trailing newline.
pub(crate) fn write_pretty_json<T: Serialize>(
    writer: &mut dyn Write,
    stream_name: &'static str,
    value: &T,
) -> Result<(), CliError> {
    let rendered = serde_json::to_string_pretty(value)?;
    write_line_stream(writer, stream_name, &rendered)
}

/// Writes a [`ValidationReport`] in either `json` or `text` format.
pub(crate) fn write_validation_report(
    writer: &mut dyn Write,
    stream_name: &'static str,
    report: &ValidationReport,
    format: OutputFormat,
) -> Result<(), CliError> {
    match format {
        OutputFormat::Json => write_pretty_json(writer, stream_name, report),
        OutputFormat::Text => write_validation_report_text(writer, stream_name, report),
    }
}

/// Writes a concise, human-readable [`ValidationReport`].
pub(crate) fn write_validation_report_text(
    writer: &mut dyn Write,
    stream_name: &'static str,
    report: &ValidationReport,
) -> Result<(), CliError> {
    let status = if report.is_valid() {
        "VALID"
    } else {
        "INVALID"
    };
    write_line_stream(
        writer,
        stream_name,
        &format!(
            "{status} | profile={} | tier={} | errors={} warnings={}",
            report.profile,
            report.tier,
            report.error_count(),
            report.warning_count(),
        ),
    )?;
    for diag in &report.diagnostics {
        write_diagnostic_text(writer, stream_name, diag)?;
    }
    Ok(())
}

/// Writes a single diagnostic entry in deterministic human-readable form.
fn write_diagnostic_text(
    writer: &mut dyn Write,
    stream_name: &'static str,
    diag: &Diagnostic,
) -> Result<(), CliError> {
    let severity = match diag.severity {
        Severity::Error => "ERROR",
        Severity::Warning => "WARNING",
    };
    let location = match diag.json_pointer.as_deref() {
        Some(ptr) if !ptr.is_empty() => format!(" at {ptr}"),
        _ => String::new(),
    };
    write_line_stream(
        writer,
        stream_name,
        &format!(
            "  [{severity}] {} ({}){location}",
            diag.rule_id, diag.source
        ),
    )?;
    write_line_stream(writer, stream_name, &format!("          {}", diag.message))?;
    if let Some(xpath) = diag.xml_xpath.as_deref().filter(|s| !s.is_empty()) {
        write_line_stream(writer, stream_name, &format!("          xpath: {xpath}"))?;
    }
    if let Some(hint) = diag.hint.as_deref().filter(|s| !s.is_empty()) {
        write_line_stream(writer, stream_name, &format!("          hint: {hint}"))?;
    }
    Ok(())
}

/// Writes a human-readable summary of a successful `compile` invocation, including any warnings.
pub(crate) fn write_compile_success_text(
    writer: &mut dyn Write,
    stream_name: &'static str,
    summary: &CompileOutput,
) -> Result<(), CliError> {
    let mut targets = Vec::new();
    if let Some(xml) = &summary.outputs.xml {
        targets.push(format!("xml={xml}"));
    }
    if let Some(pdf) = &summary.outputs.pdf {
        targets.push(format!("pdf={pdf}"));
    }
    let warnings: usize = summary
        .reports
        .iter()
        .map(ValidationReport::warning_count)
        .sum();
    let tiers: Vec<&str> = summary.reports.iter().map(|r| r.tier.as_str()).collect();

    write_line_stream(
        writer,
        stream_name,
        &format!(
            "COMPILED | profile={} | syntax={} | tiers={} | warnings={} | {}",
            summary.profile,
            summary.syntax,
            tiers.join(","),
            warnings,
            targets.join(", "),
        ),
    )?;

    for report in &summary.reports {
        for diag in &report.diagnostics {
            write_diagnostic_text(writer, stream_name, diag)?;
        }
    }
    Ok(())
}

/// Writes the `preview-svg` summary in `text` or `json` format.
pub(crate) fn write_preview_output(
    writer: &mut dyn Write,
    stream_name: &'static str,
    summary: &PreviewSvgOutput,
    format: OutputFormat,
) -> Result<(), CliError> {
    match format {
        OutputFormat::Json => write_pretty_json(writer, stream_name, summary),
        OutputFormat::Text => {
            let noun = if summary.page_count == 1 {
                "page"
            } else {
                "pages"
            };
            write_line_stream(
                writer,
                stream_name,
                &format!("RENDERED | {} {noun}", summary.page_count),
            )?;
            for file in &summary.files {
                write_line_stream(writer, stream_name, &format!("  {file}"))?;
            }
            Ok(())
        }
    }
}

/// Writes concise non-fatal inbound [`ParseWarning`] lines to `writer` (typically `stderr`).
pub(crate) fn write_parse_warnings(
    writer: &mut dyn Write,
    stream_name: &'static str,
    warnings: &[ParseWarning],
) -> Result<(), CliError> {
    for warning in warnings {
        write_line_stream(
            writer,
            stream_name,
            &format!(
                "warning [{}] at {}: {}",
                warning.kind, warning.xml_xpath, warning.message
            ),
        )?;
    }
    Ok(())
}

/// Writes a concise human-readable summary of a parsed inbound XML or hybrid PDF invoice.
pub(crate) fn write_parse_summary_text(
    writer: &mut dyn Write,
    stream_name: &'static str,
    parsed: &ParsedInvoice,
    pdf_asset: Option<&ExtractedXmlAsset>,
    out_path: Option<&str>,
) -> Result<(), CliError> {
    let profile_label = parsed
        .detected_profile
        .profile_id
        .map_or("unrecognized", ProfileId::as_str);
    let mut header = format!(
        "PARSED | syntax={} | profile={} | id={} | type={} | date={} | payable={} {} | warnings={}",
        parsed.detected_profile.syntax,
        profile_label,
        parsed.invoice.id,
        parsed.invoice.type_code.as_str(),
        parsed.invoice.issue_date,
        parsed.invoice.totals.payable_amount,
        parsed.invoice.currency_code.as_str(),
        parsed.warning_count(),
    );
    if let Some(dest) = out_path {
        header.push_str(&format!(" | out={dest}"));
    }
    write_line_stream(writer, stream_name, &header)?;
    write_line_stream(
        writer,
        stream_name,
        &format!(
            "  customization_id: {}",
            parsed.detected_profile.customization_id
        ),
    )?;
    if let Some(bp) = parsed.detected_profile.business_process_id.as_deref() {
        write_line_stream(writer, stream_name, &format!("  business_process_id: {bp}"))?;
    }
    if let Some(asset) = pdf_asset {
        let mut pdf_line = format!("  pdf_attachment: {}", asset.filename);
        if let Some(rel) = asset.af_relationship.as_deref() {
            pdf_line.push_str(&format!(" (AFRelationship={rel})"));
        }
        if let Some(lvl) = asset.xmp_conformance_level.as_deref() {
            pdf_line.push_str(&format!(" | xmp_conformance={lvl}"));
        }
        if let Some(ver) = asset.xmp_fx_version.as_deref() {
            pdf_line.push_str(&format!(" | xmp_version={ver}"));
        }
        write_line_stream(writer, stream_name, &pdf_line)?;
    }
    for warning in &parsed.warnings {
        write_line_stream(
            writer,
            stream_name,
            &format!("  [WARNING] {} at {}", warning.kind, warning.xml_xpath),
        )?;
        write_line_stream(
            writer,
            stream_name,
            &format!("            {}", warning.message),
        )?;
    }
    Ok(())
}

/// Writes the registered profile summaries in `text` or `json` format.
pub(crate) fn write_profiles(
    writer: &mut dyn Write,
    stream_name: &'static str,
    profiles: &[ProfileSummary],
    format: OutputFormat,
) -> Result<(), CliError> {
    match format {
        OutputFormat::Json => write_pretty_json(writer, stream_name, &profiles),
        OutputFormat::Text => {
            write_line_stream(
                writer,
                stream_name,
                &format!(
                    "{:<26} {:<10} {:<10} {}",
                    "PROFILE", "SYNTAX", "HYBRID_PDF", "EMBEDDED_XML"
                ),
            )?;
            for p in profiles {
                let hybrid = if p.hybrid_pdf_by_default {
                    "default"
                } else if p.supports_hybrid_pdf {
                    "optional"
                } else {
                    "no"
                };
                let embedded = p.embedded_filename.unwrap_or("-");
                write_line_stream(
                    writer,
                    stream_name,
                    &format!(
                        "{:<26} {:<10} {:<10} {embedded}",
                        p.id.as_str(),
                        p.syntax.as_str(),
                        hybrid
                    ),
                )?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use e_invoice_schema::{
        Diagnostic, DiagnosticSource, ProfileId, Severity, ValidationReport, ValidationTier,
    };

    use super::write_validation_report_text;

    #[test]
    fn formats_validation_report_with_optional_fields() {
        let report = ValidationReport::new(
            ProfileId::XRechnung302Ubl,
            ValidationTier::Tier2Kosit,
            vec![
                Diagnostic {
                    rule_id: "BR-DE-15".to_owned(),
                    severity: Severity::Error,
                    json_pointer: Some("/buyer_reference".to_owned()),
                    xml_xpath: Some("/Invoice[1]".to_owned()),
                    message: "Missing buyer reference.".to_owned(),
                    hint: Some("Provide buyer_reference.".to_owned()),
                    source: DiagnosticSource::Kosit,
                },
                Diagnostic {
                    rule_id: "BR-CL-23".to_owned(),
                    severity: Severity::Warning,
                    json_pointer: None,
                    xml_xpath: None,
                    message: "Non-standard unit code.".to_owned(),
                    hint: None,
                    source: DiagnosticSource::Tier1,
                },
            ],
        );

        let mut buf = Vec::new();
        let res = write_validation_report_text(&mut buf, "stdout", &report);
        assert!(res.is_ok());

        let text = String::from_utf8(buf).unwrap_or_default();
        assert!(text.contains(
            "INVALID | profile=xrechnung-3.0.2-ubl | tier=tier2_kosit | errors=1 warnings=1"
        ));
        assert!(text.contains("[ERROR] BR-DE-15 (kosit) at /buyer_reference"));
        assert!(text.contains("xpath: /Invoice[1]"));
        assert!(text.contains("hint: Provide buyer_reference."));
        assert!(text.contains("[WARNING] BR-CL-23 (tier1)"));
    }

    #[test]
    fn formats_clean_valid_report() {
        let report =
            ValidationReport::new(ProfileId::En16931Cii, ValidationTier::Tier1Rust, Vec::new());
        let mut buf = Vec::new();
        let res = write_validation_report_text(&mut buf, "stdout", &report);
        assert!(res.is_ok());
        assert_eq!(
            String::from_utf8(buf).unwrap_or_default(),
            "VALID | profile=en16931-cii | tier=tier1_rust | errors=0 warnings=0\n"
        );
    }
}
