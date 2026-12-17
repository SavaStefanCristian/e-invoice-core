//! Implementation of `e-invoice validate` (`SPEC.md` §9).

use std::io::Write;

use e_invoice_tier1::validate_invoice;
use e_invoice_validator_client::KositClient;

use crate::cli::ValidateArgs;
use crate::commands::{CommandOutcome, compile_xml};
use crate::error::CliError;
use crate::io::load_invoice;
use crate::output::write_validation_report;

/// Executes `e-invoice validate` and writes the resulting `ValidationReport` to stdout.
pub(crate) fn run(args: ValidateArgs, stdout: &mut dyn Write) -> Result<CommandOutcome, CliError> {
    let spec = args.profile.spec();
    let invoice = load_invoice(&args.input)?;

    let report = match args.kosit_url.as_deref() {
        Some(kosit_url) => {
            // `--kosit-url` selects Tier-2 directly (`[--tier1-only | --kosit-url <URL>]`),
            // emitting `tier2_kosit` diagnostics with `xml_xpath` and resolved `json_pointer`.
            let compiled = compile_xml(&invoice, spec)?;
            let client = KositClient::new(kosit_url)?;
            client.validate_xml_with_resolver(spec.id, &compiled.xml_bytes, &compiled.source_map)?
        }
        None => {
            // Default and explicit `--tier1-only`: offline pure-Rust Tier-1 validation.
            let _ = args.tier1_only;
            validate_invoice(&invoice, spec.id)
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
