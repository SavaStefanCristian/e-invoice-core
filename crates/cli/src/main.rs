//! Standalone `e-invoice` CLI binary for `e-invoice-core`.
//!
//! Composes `e-invoice-schema`, `e-invoice-tier1`, `e-invoice-xml-cii`,
//! `e-invoice-xml-ubl`, `e-invoice-pdf`, and `e-invoice-validator-client`
//! with deterministic exit codes (`0` success, `1` operational error,
//! `2` compliance/validation failure).

mod cli;
mod commands;
mod error;
mod inbound;
mod io;
mod output;

use std::io::{Write, stderr, stdout};
use std::process::ExitCode;

use clap::Parser;

use crate::cli::Cli;
use crate::commands::{CommandOutcome, dispatch};

/// Exit code `0`: success (compiled cleanly, invoice valid, or help/version printed).
const EXIT_SUCCESS: u8 = 0;

/// Exit code `1`: operational, CLI argument, I/O, malformed JSON, unsupported asset, or oracle error.
const EXIT_OPERATIONAL_ERROR: u8 = 1;

/// Exit code `2`: compliance or validation failure (structured diagnostics emitted).
const EXIT_VALIDATION_FAILURE: u8 = 2;

fn main() -> ExitCode {
    let parsed = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            // Map --help / --version to exit 0 and CLI usage errors to exit 1 so clap's
            // default exit code 2 never collides with compliance validation failures (SPEC.md §9).
            let code = if err.use_stderr() {
                let _ = write!(stderr().lock(), "{err}");
                EXIT_OPERATIONAL_ERROR
            } else {
                let _ = write!(stdout().lock(), "{err}");
                EXIT_SUCCESS
            };
            return ExitCode::from(code);
        }
    };

    let mut out = stdout().lock();
    let mut err = stderr().lock();

    match dispatch(parsed.command, &mut out, &mut err) {
        Ok(CommandOutcome::Success) => ExitCode::from(EXIT_SUCCESS),
        Ok(CommandOutcome::ValidationFailed) => ExitCode::from(EXIT_VALIDATION_FAILURE),
        Err(cli_err) => {
            let _ = writeln!(err, "error: {cli_err}");
            ExitCode::from(EXIT_OPERATIONAL_ERROR)
        }
    }
}
