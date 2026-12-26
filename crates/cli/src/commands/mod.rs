//! Subcommand dispatch and shared XML compiler wiring.

mod compile;
mod parse;
mod preview;
mod profiles;
mod schema;
mod validate;

use std::io::Write;

use e_invoice_schema::{CompileError, CompiledXml, Invoice, ProfileSpec, XmlCompiler, XmlSyntax};
use e_invoice_xml_cii::CiiCompiler;
use e_invoice_xml_ubl::UblCompiler;

use crate::cli::Command;
use crate::error::CliError;

/// Non-error terminal outcome of a CLI subcommand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommandOutcome {
    /// Completed cleanly (`exit 0`).
    Success,
    /// Compliance / validation failure with structured diagnostics emitted (`exit 2`).
    ValidationFailed,
}

/// Dispatches a parsed [`Command`] to its handler.
pub(crate) fn dispatch(
    command: Command,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> Result<CommandOutcome, CliError> {
    match command {
        Command::Compile(args) => compile::run(args, stdout, stderr),
        Command::Parse(args) => parse::run(args, stdout, stderr),
        Command::Validate(args) => validate::run(args, stdout, stderr),
        Command::PreviewSvg(args) => preview::run(args, stdout, stderr),
        Command::Schema(args) => schema::run(args, stdout),
        Command::Profiles(args) => profiles::run(args, stdout),
    }
}

/// Compiles `invoice` for `spec` using the registered [`XmlCompiler`] for `spec.syntax`.
pub(crate) fn compile_xml(
    invoice: &Invoice,
    spec: &ProfileSpec,
) -> Result<CompiledXml, CompileError> {
    match spec.syntax {
        XmlSyntax::CiiD16b => CiiCompiler::new().compile(invoice, spec),
        XmlSyntax::Ubl21 => UblCompiler::new().compile(invoice, spec),
    }
}
