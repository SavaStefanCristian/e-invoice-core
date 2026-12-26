//! Implementation of `e-invoice validate` (`SPEC.md` §9, `docs/specs/inbound-parsing.md` §7.3).

use std::io::Write;

use e_invoice_schema::{ProfileId, SourceMap};
use e_invoice_tier1::validate_invoice;
use e_invoice_validator_client::KositClient;

use crate::cli::ValidateArgs;
use crate::commands::{CommandOutcome, compile_xml};
use crate::error::CliError;
use crate::inbound::{LoadedInvoice, load_invoice_any};
use crate::output::{write_parse_warnings, write_validation_report};

/// Executes `e-invoice validate` on canonical JSON, CII/UBL XML, or hybrid PDF/A-3b inputs,
/// writing the resulting `ValidationReport` to stdout and any non-fatal parse warnings to stderr.
pub(crate) fn run(
    args: ValidateArgs,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> Result<CommandOutcome, CliError> {
    let loaded = load_invoice_any(&args.input, args.input_format)?;

    let report = match loaded {
        LoadedInvoice::Json(invoice) => {
            let profile = args.profile.ok_or_else(|| {
                CliError::InvalidOption(
                    "`--profile <PROFILE_ID>` is required for JSON inputs; profile auto-detection is only supported for XML and hybrid PDF inputs".to_owned(),
                )
            })?;
            let spec = profile.spec();
            match args.kosit_url.as_deref() {
                Some(kosit_url) => {
                    let compiled = compile_xml(&invoice, spec)?;
                    let client = KositClient::new(kosit_url)?;
                    client.validate_xml_with_resolver(
                        spec.id,
                        &compiled.xml_bytes,
                        &compiled.source_map,
                    )?
                }
                None => {
                    let _ = args.tier1_only;
                    validate_invoice(&invoice, spec.id)
                }
            }
        }
        LoadedInvoice::Inbound(inbound) => {
            if inbound.parsed.has_warnings() {
                write_parse_warnings(stderr, "stderr", &inbound.parsed.warnings)?;
            }

            let profile = resolve_inbound_profile(
                args.profile,
                inbound.parsed.detected_profile.profile_id,
                &inbound.parsed.detected_profile.customization_id,
            )?;
            let spec = profile.spec();

            match args.kosit_url.as_deref() {
                Some(kosit_url) => {
                    if inbound.parsed.detected_profile.syntax != spec.syntax {
                        return Err(CliError::InvalidOption(format!(
                            "inbound {} XML cannot be validated directly against KoSIT with {} profile `{}`; specify a matching syntax profile",
                            inbound.parsed.detected_profile.syntax, spec.syntax, profile
                        )));
                    }

                    // Best-effort SourceMap for JSON Pointer resolution; falls back to an empty
                    // SourceMap (which still supplies all document-level rule overrides and hints).
                    let resolver = if !inbound.parsed.has_warnings() {
                        compile_xml(&inbound.parsed.invoice, spec)
                            .map(|c| c.source_map)
                            .unwrap_or_default()
                    } else {
                        SourceMap::new()
                    };

                    let client = KositClient::new(kosit_url)?;
                    client.validate_xml_with_resolver(spec.id, &inbound.raw_xml_bytes, &resolver)?
                }
                None => {
                    let _ = args.tier1_only;
                    validate_invoice(&inbound.parsed.invoice, spec.id)
                }
            }
        }
    };

    let valid = report.is_valid();
    write_validation_report(stdout, "stdout", &report, args.format)?;

    if valid {
        Ok(CommandOutcome::Success)
    } else {
        Ok(CommandOutcome::ValidationFailed)
    }
}

fn resolve_inbound_profile(
    explicit: Option<ProfileId>,
    detected: Option<ProfileId>,
    customization_id: &str,
) -> Result<ProfileId, CliError> {
    if let Some(profile) = explicit {
        return Ok(profile);
    }
    detected.ok_or_else(|| {
        CliError::InvalidOption(format!(
            "could not auto-detect a registered profile for customization ID `{customization_id}`; pass `--profile <PROFILE_ID>` explicitly"
        ))
    })
}
