//! Command-line interface definitions for the `e-invoice` binary (`SPEC.md` §9).

use std::path::PathBuf;
use std::str::FromStr;

use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Args, Parser, Subcommand, ValueEnum};
use e_invoice_schema::{ProfileId, ProfileRegistry};

/// Pure-Rust EU e-invoice compiler, validator, and PDF/A-3b / SVG renderer.
#[derive(Debug, Parser)]
#[command(name = "e-invoice", version, about, propagate_version = false)]
pub(crate) struct Cli {
    /// Subcommand to execute.
    #[command(subcommand)]
    pub(crate) command: Command,
}

/// Supported CLI subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Validate and compile a canonical JSON invoice into deterministic XML and/or hybrid PDF/A-3b.
    Compile(CompileArgs),
    /// Validate a canonical JSON invoice against Tier-1 Rust rules or an explicit KoSIT daemon.
    Validate(ValidateArgs),
    /// Render deterministic per-page SVG previews using the identical Typst pipeline as `compile`.
    PreviewSvg(PreviewSvgArgs),
    /// Export the JSON Schema (2020-12) for canonical `Invoice` or `LayoutConfig` JSON documents.
    Schema(SchemaArgs),
    /// List all registered v1.0 e-invoice profiles from the workspace profile registry.
    Profiles(ProfilesArgs),
}

/// Output format for diagnostic reports and summaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum OutputFormat {
    /// Concise human-readable output.
    Text,
    /// Structured pretty-printed JSON output.
    Json,
}

/// JSON Schema document target for `e-invoice schema`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum SchemaTarget {
    /// Canonical EN 16931 invoice JSON schema (`v1.0`).
    Invoice,
    /// Structured PDF/SVG rendering layout configuration JSON schema.
    Layout,
}

/// Arguments for `e-invoice compile`.
#[derive(Debug, Args)]
pub(crate) struct CompileArgs {
    /// Target versioned e-invoice profile identifier.
    #[arg(short = 'p', long, value_name = "PROFILE_ID", value_parser = profile_value_parser())]
    pub(crate) profile: ProfileId,

    /// Path to canonical EN 16931 invoice JSON file, or `-` to read from stdin.
    #[arg(short = 'i', long, value_name = "INVOICE_JSON")]
    pub(crate) input: PathBuf,

    /// Optional path to `LayoutConfig` JSON file (requires `--out-pdf`).
    #[arg(short = 'l', long, value_name = "LAYOUT_JSON", requires = "out_pdf")]
    pub(crate) layout: Option<PathBuf>,

    /// Output path for deterministic UTF-8 XML, or `-` to write raw XML to stdout.
    #[arg(long, value_name = "PATH")]
    pub(crate) out_xml: Option<PathBuf>,

    /// Output path for hybrid ISO 19005-3 PDF/A-3b file (CII hybrid profiles only).
    #[arg(long, value_name = "PATH")]
    pub(crate) out_pdf: Option<PathBuf>,

    /// Optional explicit KoSIT Validator daemon base URL (e.g., `http://127.0.0.1:8081`).
    #[arg(long, value_name = "URL")]
    pub(crate) kosit_url: Option<String>,

    /// Explicitly verify generated PDF/A-3b bytes against a `veraPDF` REST oracle (requires `--out-pdf`).
    #[arg(long, requires = "out_pdf")]
    pub(crate) verify_pdfa: bool,

    /// Override `veraPDF` REST base URL when `--verify-pdfa` is passed (defaults to `VERAPDF_URL` or `http://127.0.0.1:8084`).
    #[arg(long, value_name = "URL", requires = "verify_pdfa")]
    pub(crate) verapdf_url: Option<String>,

    /// Output format for compilation status and validation diagnostics.
    #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
    pub(crate) format: OutputFormat,
}

/// Arguments for `e-invoice validate`.
#[derive(Debug, Args)]
pub(crate) struct ValidateArgs {
    /// Target versioned e-invoice profile identifier.
    #[arg(short = 'p', long, value_name = "PROFILE_ID", value_parser = profile_value_parser())]
    pub(crate) profile: ProfileId,

    /// Path to canonical EN 16931 invoice JSON file, or `-` to read from stdin.
    #[arg(short = 'i', long, value_name = "INVOICE_JSON")]
    pub(crate) input: PathBuf,

    /// Explicitly execute offline pure-Rust Tier-1 validation only (default behavior).
    #[arg(long, conflicts_with = "kosit_url")]
    pub(crate) tier1_only: bool,

    /// Compile XML + source map and validate directly against an explicit KoSIT Validator daemon URL.
    #[arg(long, value_name = "URL", conflicts_with = "tier1_only")]
    pub(crate) kosit_url: Option<String>,

    /// Output format for the `ValidationReport` emitted to stdout.
    #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Json)]
    pub(crate) format: OutputFormat,
}

/// Arguments for `e-invoice preview-svg`.
#[derive(Debug, Args)]
pub(crate) struct PreviewSvgArgs {
    /// Path to canonical EN 16931 invoice JSON file, or `-` to read from stdin.
    #[arg(short = 'i', long, value_name = "INVOICE_JSON")]
    pub(crate) input: PathBuf,

    /// Optional path to `LayoutConfig` JSON file.
    #[arg(short = 'l', long, value_name = "LAYOUT_JSON")]
    pub(crate) layout: Option<PathBuf>,

    /// Output directory where deterministic `page-NNN.svg` files will be written.
    #[arg(short = 'o', long, value_name = "DIR")]
    pub(crate) out_dir: PathBuf,

    /// Output format for the preview summary.
    #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
    pub(crate) format: OutputFormat,
}

/// Arguments for `e-invoice schema`.
#[derive(Debug, Args)]
pub(crate) struct SchemaArgs {
    /// Schema document to export.
    #[arg(short = 't', long, value_enum, default_value_t = SchemaTarget::Invoice)]
    pub(crate) target: SchemaTarget,

    /// Optional destination file path (writes to stdout when omitted or `-`).
    #[arg(short = 'o', long, value_name = "PATH")]
    pub(crate) out: Option<PathBuf>,
}

/// Arguments for `e-invoice profiles`.
#[derive(Debug, Args)]
pub(crate) struct ProfilesArgs {
    /// Output format for the registered profiles list.
    #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
    pub(crate) format: OutputFormat,
}

/// Builds a `clap` value parser backed directly by [`ProfileRegistry::all`].
fn profile_value_parser() -> impl TypedValueParser<Value = ProfileId> {
    let possible: Vec<&'static str> = ProfileRegistry::all()
        .iter()
        .map(|spec| spec.id.as_str())
        .collect();
    PossibleValuesParser::new(possible).try_map(|raw| ProfileId::from_str(&raw))
}
