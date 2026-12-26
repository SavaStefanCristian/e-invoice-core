//! Structured operational error type for the `e-invoice` CLI (mapped to exit code `1`).

use std::io;

use e_invoice_pdf::RenderError;
use e_invoice_schema::{CompileError, ParseError, SchemaError};
use e_invoice_validator_client::OracleError;
use thiserror::Error;

/// Operational, I/O, deserialization, rendering, or oracle error (exit code `1`).
///
/// Compliance and validation rejections are NOT represented as `CliError`; they are
/// returned as [`crate::commands::CommandOutcome::ValidationFailed`] (exit code `2`).
#[derive(Debug, Error)]
pub(crate) enum CliError {
    /// Invalid or conflicting CLI option combination detected during execution.
    #[error("{0}")]
    InvalidOption(String),

    /// Filesystem or stdio I/O failure.
    #[error("failed to {action} `{path}`: {source}")]
    Io {
        /// Human-readable operation description (e.g., `"read"`, `"write"`).
        action: &'static str,
        /// Target path or stream label (`"stdin"`, `"stdout"`, `"stderr"`).
        path: String,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },

    /// Canonical invoice JSON failed syntax or schema deserialization.
    #[error("invalid invoice JSON from `{path}`: {source}")]
    InvoiceJson {
        /// Input path or `"stdin"`.
        path: String,
        /// Underlying `serde_json` error.
        #[source]
        source: serde_json::Error,
    },

    /// Layout configuration JSON failed syntax or schema deserialization.
    #[error("invalid layout JSON from `{path}`: {source}")]
    LayoutJson {
        /// Input path or `"stdin"`.
        path: String,
        /// Underlying `serde_json` error.
        #[source]
        source: serde_json::Error,
    },

    /// Input payload exceeded the CLI bounded read size limit.
    #[error("input from `{path}` exceeded maximum allowed size of {max_bytes} bytes")]
    InputTooLarge {
        /// Input path or `"stdin"`.
        path: String,
        /// Configured hard byte limit.
        max_bytes: usize,
    },

    /// Inbound XML parsing, encoding, DTD/entity, or resource-limit failure.
    #[error(transparent)]
    Parse(#[from] ParseError),

    /// Schema registry or JSON Schema export error.
    #[error(transparent)]
    Schema(#[from] SchemaError),

    /// XML compilation error (e.g., syntax mismatch or unmappable canonical field).
    #[error(transparent)]
    Compile(#[from] CompileError),

    /// PDF/A-3b or SVG rendering / layout / asset validation error.
    #[error(transparent)]
    Render(#[from] RenderError),

    /// KoSIT or `veraPDF` oracle connectivity, configuration, or protocol error.
    #[error(transparent)]
    Oracle(#[from] OracleError),

    /// JSON serialization failed while emitting CLI output or JSON Schema.
    #[error("failed to serialize JSON output: {0}")]
    Serialize(#[from] serde_json::Error),
}
