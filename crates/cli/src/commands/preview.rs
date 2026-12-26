//! Implementation of `e-invoice preview-svg` (`SPEC.md` §9, `docs/specs/inbound-parsing.md` §7.3).

use std::fs;
use std::io::Write;

use e_invoice_pdf::{PdfRenderer, TypstPdfRenderer};

use crate::cli::PreviewSvgArgs;
use crate::commands::CommandOutcome;
use crate::error::CliError;
use crate::inbound::{LoadedInvoice, load_invoice_any};
use crate::io::{is_stdio_path, load_layout, write_bytes_to_file};
use crate::output::{PreviewSvgOutput, write_parse_warnings, write_preview_output};

/// Executes `e-invoice preview-svg`, writing deterministic `page-NNN.svg` files into `--out-dir`
/// from canonical JSON, CII/UBL XML, or hybrid PDF/A-3b input.
pub(crate) fn run(
    args: PreviewSvgArgs,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> Result<CommandOutcome, CliError> {
    if is_stdio_path(&args.input) && args.layout.as_deref().is_some_and(is_stdio_path) {
        return Err(CliError::InvalidOption(
            "cannot read both `--input` and `--layout` from stdin (`-`)".to_owned(),
        ));
    }

    let loaded = load_invoice_any(&args.input, args.input_format)?;
    if let LoadedInvoice::Inbound(ref inbound) = loaded
        && inbound.parsed.has_warnings()
    {
        write_parse_warnings(stderr, "stderr", &inbound.parsed.warnings)?;
    }
    let layout = load_layout(args.layout.as_deref())?;

    let renderer = TypstPdfRenderer::new()?;
    let pages = renderer.render_svg(loaded.invoice(), &layout)?;

    // Create output directory only after rendering succeeds (zero side effects on render error).
    fs::create_dir_all(&args.out_dir).map_err(|source| CliError::Io {
        action: "create output directory",
        path: args.out_dir.display().to_string(),
        source,
    })?;

    let mut written_files = Vec::with_capacity(pages.len());
    for (idx, svg) in pages.iter().enumerate() {
        let page_num = idx + 1;
        let file_path = args.out_dir.join(format!("page-{page_num:03}.svg"));
        write_bytes_to_file(&file_path, svg.as_bytes())?;
        written_files.push(file_path.display().to_string());
    }

    let summary = PreviewSvgOutput {
        page_count: written_files.len(),
        files: written_files,
    };
    write_preview_output(stdout, "stdout", &summary, args.format)?;

    Ok(CommandOutcome::Success)
}
