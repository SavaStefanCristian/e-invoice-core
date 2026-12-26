//! Safe, panic-free input loading and output writing helpers for `e-invoice`.

use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write, stdin};
use std::path::Path;

use e_invoice_pdf::LayoutConfig;
use e_invoice_schema::Invoice;

use crate::error::CliError;

/// Returns `true` if `path` is the standard `-` stdin/stdout sentinel.
pub(crate) fn is_stdio_path(path: &Path) -> bool {
    path.as_os_str() == OsStr::new("-")
}

/// Reads raw bytes from `path` (or from `stdin` when `path` is `-`), capped at `max_bytes`.
///
/// Reads at most `max_bytes + 1` bytes so oversized files or unbounded stdin pipes fail cleanly
/// with [`CliError::InputTooLarge`] without unbounded memory allocation.
pub(crate) fn read_input_bytes(
    path: &Path,
    max_bytes: usize,
) -> Result<(Vec<u8>, String), CliError> {
    if is_stdio_path(path) {
        let mut lock = stdin().lock();
        read_bounded_stream(&mut lock, "stdin", max_bytes)
    } else {
        let label = path.display().to_string();
        let mut file = fs::File::open(path).map_err(|source| CliError::Io {
            action: "read",
            path: label.clone(),
            source,
        })?;
        read_bounded_stream(&mut file, &label, max_bytes)
    }
}

fn read_bounded_stream(
    reader: &mut dyn Read,
    label: &str,
    max_bytes: usize,
) -> Result<(Vec<u8>, String), CliError> {
    let cap = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut limited = reader.take(cap);
    let mut buf = Vec::new();
    limited
        .read_to_end(&mut buf)
        .map_err(|source| CliError::Io {
            action: "read",
            path: label.to_owned(),
            source,
        })?;
    if buf.len() > max_bytes {
        return Err(CliError::InputTooLarge {
            path: label.to_owned(),
            max_bytes,
        });
    }
    Ok((buf, label.to_owned()))
}

/// Reads a UTF-8 text payload from `path`, or from `stdin` when `path` is `-`.
pub(crate) fn read_input_to_string(path: &Path) -> Result<(String, String), CliError> {
    if is_stdio_path(path) {
        let mut buf = String::new();
        stdin()
            .lock()
            .read_to_string(&mut buf)
            .map_err(|source| CliError::Io {
                action: "read",
                path: "stdin".to_owned(),
                source,
            })?;
        Ok((buf, "stdin".to_owned()))
    } else {
        let label = path.display().to_string();
        let content = fs::read_to_string(path).map_err(|source| CliError::Io {
            action: "read",
            path: label.clone(),
            source,
        })?;
        Ok((content, label))
    }
}

/// Loads and deserializes a canonical EN 16931 [`Invoice`] from `path` (or stdin for `-`).
pub(crate) fn load_invoice(path: &Path) -> Result<Invoice, CliError> {
    let (raw, label) = read_input_to_string(path)?;
    serde_json::from_str(&raw).map_err(|source| CliError::InvoiceJson {
        path: label,
        source,
    })
}

/// Loads, deserializes, and validates an optional [`LayoutConfig`], defaulting to
/// [`LayoutConfig::default`] when `path` is `None`.
pub(crate) fn load_layout(path: Option<&Path>) -> Result<LayoutConfig, CliError> {
    let layout = match path {
        Some(p) => {
            let (raw, label) = read_input_to_string(p)?;
            serde_json::from_str::<LayoutConfig>(&raw).map_err(|source| CliError::LayoutJson {
                path: label,
                source,
            })?
        }
        None => LayoutConfig::default(),
    };
    layout.validate()?;
    Ok(layout)
}

/// Ensures `path`'s non-empty parent directories exist and writes `bytes` to `path`.
pub(crate) fn write_bytes_to_file(path: &Path, bytes: &[u8]) -> Result<(), CliError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| CliError::Io {
            action: "create parent directory for",
            path: path.display().to_string(),
            source,
        })?;
    }
    fs::write(path, bytes).map_err(|source| CliError::Io {
        action: "write",
        path: path.display().to_string(),
        source,
    })
}

/// Writes `bytes` to `writer`, returning a typed [`CliError::Io`] on failure (e.g., broken pipe).
pub(crate) fn write_all_stream(
    writer: &mut dyn Write,
    stream_name: &'static str,
    bytes: &[u8],
) -> Result<(), CliError> {
    writer.write_all(bytes).map_err(|source| CliError::Io {
        action: "write",
        path: stream_name.to_owned(),
        source,
    })
}

/// Writes `line` followed by a trailing `\n` to `writer`.
pub(crate) fn write_line_stream(
    writer: &mut dyn Write,
    stream_name: &'static str,
    line: &str,
) -> Result<(), CliError> {
    write_all_stream(writer, stream_name, line.as_bytes())?;
    write_all_stream(writer, stream_name, b"\n")
}
