//! Implementation of `e-invoice compile` (`SPEC.md` §9).

use std::io::Write;

use e_invoice_pdf::{EmbeddedXmlAsset, PdfRenderer, RenderError, TypstPdfRenderer};
use e_invoice_schema::ValidationReport;
use e_invoice_tier1::validate_invoice;
use e_invoice_validator_client::{KositClient, OracleEndpoints, VeraPdfClient};

use crate::cli::{CompileArgs, OutputFormat};
use crate::commands::{CommandOutcome, compile_xml};
use crate::error::CliError;
use crate::io::{is_stdio_path, load_invoice, load_layout, write_all_stream, write_bytes_to_file};
use crate::output::{
    CompileOutput, CompileOutputPaths, write_compile_success_text, write_pretty_json,
    write_validation_report_text,
};

/// Executes `e-invoice compile` with strict validate-before-write semantics.
pub(crate) fn run(
    args: CompileArgs,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> Result<CommandOutcome, CliError> {
    let spec = args.profile.spec();
    validate_option_guards(&args, spec.supports_hybrid_pdf())?;

    let xml_to_stdout = args.out_xml.as_deref().is_some_and(is_stdio_path);

    // 1. Load & validate inputs before doing any rendering or writing.
    let invoice = load_invoice(&args.input)?;
    let layout = if args.out_pdf.is_some() {
        Some(load_layout(args.layout.as_deref())?)
    } else {
        None
    };

    let mut reports = Vec::new();

    // 2. Always execute pure-Rust Tier-1 validation before emitting any output (SPEC.md §9).
    let tier1_report = validate_invoice(&invoice, spec.id);
    let tier1_valid = tier1_report.is_valid();
    reports.push(tier1_report);
    if !tier1_valid {
        return emit_validation_failure(spec.id, spec.syntax, reports, args.format, stdout, stderr);
    }

    // 3. Compile deterministic CII or UBL XML + synchronized SourceMap.
    let compiled = compile_xml(&invoice, spec)?;

    // 4. Optional Tier-2 KoSIT verification (strictly gated on explicit `--kosit-url`).
    if let Some(kosit_url) = args.kosit_url.as_deref() {
        let client = KositClient::new(kosit_url)?;
        let kosit_report = client.validate_xml_with_resolver(
            spec.id,
            &compiled.xml_bytes,
            &compiled.source_map,
        )?;
        let kosit_valid = kosit_report.is_valid();
        reports.push(kosit_report);
        if !kosit_valid {
            return emit_validation_failure(
                spec.id,
                spec.syntax,
                reports,
                args.format,
                stdout,
                stderr,
            );
        }
    }

    // 5. Optional hybrid PDF/A-3b rendering (+ optional `veraPDF` check strictly gated on `--verify-pdfa`).
    let pdf_bytes = if let Some(layout_cfg) = layout.as_ref() {
        let embedded_xml = EmbeddedXmlAsset::from_compiled_xml(&compiled, spec)?;
        let renderer = TypstPdfRenderer::new()?;
        let rendered = renderer.render_pdfa3(&invoice, layout_cfg, &embedded_xml)?;

        if args.verify_pdfa {
            let verapdf_url = match args.verapdf_url.as_deref() {
                Some(explicit) => explicit.to_owned(),
                None => OracleEndpoints::from_env().verapdf_url,
            };
            let verapdf_client = VeraPdfClient::new(verapdf_url)?;
            let verapdf_report = verapdf_client.validate_pdfa3(spec.id, &rendered)?;
            let verapdf_valid = verapdf_report.is_valid();
            reports.push(verapdf_report);
            if !verapdf_valid {
                return emit_validation_failure(
                    spec.id,
                    spec.syntax,
                    reports,
                    args.format,
                    stdout,
                    stderr,
                );
            }
        }

        Some(rendered)
    } else {
        None
    };

    // 6. All active validations passed — write output artifacts now.
    let mut outputs = CompileOutputPaths::default();
    if let Some(xml_path) = args.out_xml.as_deref() {
        if xml_to_stdout {
            write_all_stream(stdout, "stdout", &compiled.xml_bytes)?;
            outputs.xml = Some("stdout".to_owned());
        } else {
            write_bytes_to_file(xml_path, &compiled.xml_bytes)?;
            outputs.xml = Some(xml_path.display().to_string());
        }
    }

    if let (Some(pdf_path), Some(bytes)) = (args.out_pdf.as_deref(), pdf_bytes.as_deref()) {
        write_bytes_to_file(pdf_path, bytes)?;
        outputs.pdf = Some(pdf_path.display().to_string());
    }

    let summary = CompileOutput {
        profile: spec.id,
        syntax: spec.syntax,
        valid: true,
        outputs,
        reports,
    };

    match args.format {
        OutputFormat::Json => write_pretty_json(stdout, "stdout", &summary)?,
        OutputFormat::Text => {
            if xml_to_stdout {
                write_compile_success_text(stderr, "stderr", &summary)?;
            } else {
                write_compile_success_text(stdout, "stdout", &summary)?;
            }
        }
    }

    Ok(CommandOutcome::Success)
}

fn validate_option_guards(args: &CompileArgs, supports_hybrid_pdf: bool) -> Result<(), CliError> {
    if args.out_xml.is_none() && args.out_pdf.is_none() {
        return Err(CliError::InvalidOption(
            "specify at least one output: `--out-xml <PATH>` and/or `--out-pdf <PATH>`".to_owned(),
        ));
    }

    if args.out_xml.as_deref().is_some_and(is_stdio_path) && args.format == OutputFormat::Json {
        return Err(CliError::InvalidOption(
            "cannot combine `--out-xml -` with `--format json` because both write to stdout"
                .to_owned(),
        ));
    }

    if args.out_pdf.as_deref().is_some_and(is_stdio_path) {
        return Err(CliError::InvalidOption(
            "`--out-pdf` must be a file path, not `-` (binary PDF cannot be written to stdout)"
                .to_owned(),
        ));
    }

    if let (Some(xml), Some(pdf)) = (&args.out_xml, &args.out_pdf)
        && xml == pdf
    {
        return Err(CliError::InvalidOption(
            "`--out-xml` and `--out-pdf` must not point to the same path".to_owned(),
        ));
    }

    if is_stdio_path(&args.input) && args.layout.as_deref().is_some_and(is_stdio_path) {
        return Err(CliError::InvalidOption(
            "cannot read both `--input` and `--layout` from stdin (`-`)".to_owned(),
        ));
    }

    if args.out_pdf.is_some() && !supports_hybrid_pdf {
        return Err(CliError::Render(RenderError::HybridPdfUnsupported {
            profile: args.profile,
        }));
    }

    Ok(())
}

fn emit_validation_failure(
    profile: e_invoice_schema::ProfileId,
    syntax: e_invoice_schema::XmlSyntax,
    reports: Vec<ValidationReport>,
    format: OutputFormat,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> Result<CommandOutcome, CliError> {
    match format {
        OutputFormat::Json => {
            let summary = CompileOutput {
                profile,
                syntax,
                valid: false,
                outputs: CompileOutputPaths::default(),
                reports,
            };
            write_pretty_json(stdout, "stdout", &summary)?;
        }
        OutputFormat::Text => {
            if let Some(failing) = reports.last() {
                write_validation_report_text(stderr, "stderr", failing)?;
            }
        }
    }
    Ok(CommandOutcome::ValidationFailed)
}
