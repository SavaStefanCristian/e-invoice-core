//! Implementation of `e-invoice parse` (`docs/specs/inbound-parsing.md` §7.3).

use std::io::Write;

use crate::cli::{OutputFormat, ParseArgs};
use crate::commands::CommandOutcome;
use crate::error::CliError;
use crate::inbound::parse_xml_or_pdf;
use crate::io::{is_stdio_path, write_bytes_to_file, write_line_stream};
use crate::output::{write_parse_summary_text, write_parse_warnings, write_pretty_json};

/// Executes `e-invoice parse`, converting inbound CII XML, UBL 2.1 XML, or hybrid PDF/A-3b
/// into canonical `Invoice` JSON (default), a `ParsedInvoice` JSON envelope (`--envelope`),
/// or a human-readable summary (`--format text`).
pub(crate) fn run(
    args: ParseArgs,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> Result<CommandOutcome, CliError> {
    let out_to_stdout = args.out.as_deref().is_some_and(is_stdio_path);
    if out_to_stdout && args.format == OutputFormat::Text {
        return Err(CliError::InvalidOption(
            "cannot combine `--out -` with `--format text` because both write to stdout".to_owned(),
        ));
    }

    let out_file = args.out.as_deref().filter(|p| !is_stdio_path(p));

    let result = parse_xml_or_pdf(&args.input, args.input_format)?;

    // Strict warnings gate: never write `--out` when warnings reject the document (exit 2).
    if args.strict_warnings && result.parsed.has_warnings() {
        match args.format {
            OutputFormat::Json if args.envelope && out_file.is_none() => {
                write_pretty_json(stdout, "stdout", &result.parsed)?;
            }
            OutputFormat::Json => {
                write_parse_warnings(stderr, "stderr", &result.parsed.warnings)?;
            }
            OutputFormat::Text => {
                write_parse_summary_text(
                    stderr,
                    "stderr",
                    &result.parsed,
                    result.pdf_asset.as_ref(),
                    None,
                )?;
            }
        }
        return Ok(CommandOutcome::ValidationFailed);
    }

    if let Some(out_path) = out_file {
        let mut rendered = serialize_parse_json(&result.parsed, args.envelope)?;
        rendered.push('\n');
        write_bytes_to_file(out_path, rendered.as_bytes())?;

        match args.format {
            OutputFormat::Json => {
                if !args.envelope && result.parsed.has_warnings() {
                    write_parse_warnings(stderr, "stderr", &result.parsed.warnings)?;
                }
            }
            OutputFormat::Text => {
                let dest = out_path.display().to_string();
                write_parse_summary_text(
                    stdout,
                    "stdout",
                    &result.parsed,
                    result.pdf_asset.as_ref(),
                    Some(&dest),
                )?;
            }
        }
    } else {
        match args.format {
            OutputFormat::Json => {
                let rendered = serialize_parse_json(&result.parsed, args.envelope)?;
                write_line_stream(stdout, "stdout", &rendered)?;
                if !args.envelope && result.parsed.has_warnings() {
                    write_parse_warnings(stderr, "stderr", &result.parsed.warnings)?;
                }
            }
            OutputFormat::Text => {
                write_parse_summary_text(
                    stdout,
                    "stdout",
                    &result.parsed,
                    result.pdf_asset.as_ref(),
                    None,
                )?;
            }
        }
    }

    Ok(CommandOutcome::Success)
}

fn serialize_parse_json(
    parsed: &e_invoice_schema::ParsedInvoice,
    envelope: bool,
) -> Result<String, CliError> {
    if envelope {
        Ok(serde_json::to_string_pretty(parsed)?)
    } else {
        Ok(serde_json::to_string_pretty(&parsed.invoice)?)
    }
}
