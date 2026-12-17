//! Implementation of `e-invoice schema` (JSON Schema export).

use std::io::Write;

use e_invoice_pdf::layout_config_json_schema;
use e_invoice_schema::invoice_json_schema_pretty;

use crate::cli::{SchemaArgs, SchemaTarget};
use crate::commands::CommandOutcome;
use crate::error::CliError;
use crate::io::{is_stdio_path, write_bytes_to_file, write_line_stream};

/// Executes `e-invoice schema`, emitting pretty-printed JSON Schema to stdout or `--out <PATH>`.
pub(crate) fn run(args: SchemaArgs, stdout: &mut dyn Write) -> Result<CommandOutcome, CliError> {
    let pretty = match args.target {
        SchemaTarget::Invoice => invoice_json_schema_pretty()?,
        SchemaTarget::Layout => serde_json::to_string_pretty(&layout_config_json_schema())?,
    };

    match args.out.as_deref() {
        Some(path) if !is_stdio_path(path) => {
            let mut payload = pretty;
            payload.push('\n');
            write_bytes_to_file(path, payload.as_bytes())?;
        }
        _ => {
            write_line_stream(stdout, "stdout", &pretty)?;
        }
    }

    Ok(CommandOutcome::Success)
}
