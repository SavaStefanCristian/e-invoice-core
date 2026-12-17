//! Implementation of `e-invoice profiles` (registered profile listing).

use std::io::Write;

use e_invoice_schema::ProfileRegistry;

use crate::cli::ProfilesArgs;
use crate::commands::CommandOutcome;
use crate::error::CliError;
use crate::output::{ProfileSummary, write_profiles};

/// Executes `e-invoice profiles`, listing all registered v1.0 profiles deterministically.
pub(crate) fn run(args: ProfilesArgs, stdout: &mut dyn Write) -> Result<CommandOutcome, CliError> {
    let summaries: Vec<ProfileSummary> = ProfileRegistry::all()
        .iter()
        .map(ProfileSummary::from)
        .collect();
    write_profiles(stdout, "stdout", &summaries, args.format)?;
    Ok(CommandOutcome::Success)
}
