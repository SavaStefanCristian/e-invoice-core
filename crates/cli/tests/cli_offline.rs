//! Pure-Rust, offline integration tests for the standalone `e-invoice` CLI binary.
//!
//! Runs under `just check` with zero Docker, JVM, or network dependencies.

use std::error::Error;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use e_invoice_pdf::layout_config_json_schema;
use e_invoice_schema::{
    DiagnosticSource, Invoice, ParseWarningKind, ParsedInvoice, ProfileId, ProfileRegistry,
    Severity, ValidationReport, ValidationTier, XmlSyntax, invoice_json_schema_pretty,
};
use serde_json::Value;

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Minimal zero-dependency RAII temporary directory cleaned up on drop.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Result<Self, std::io::Error> {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "e-invoice-cli-test-{}-{}-{label}",
            std::process::id(),
            id
        ));
        fs::create_dir_all(&dir)?;
        Ok(Self { path: dir })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_e-invoice")
}

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join(rel)
}

fn run_cli(args: &[&str]) -> Result<Output, std::io::Error> {
    Command::new(bin_path()).args(args).output()
}

fn run_cli_with_stdin(args: &[&str], stdin_bytes: &[u8]) -> TestResult<Output> {
    let mut child = Command::new(bin_path())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(stdin_bytes)?;
    }
    Ok(child.wait_with_output()?)
}

fn exit_code(output: &Output) -> Option<i32> {
    output.status.code()
}

#[test]
fn help_and_version_exit_zero_and_usage_errors_exit_one() -> TestResult {
    for flag in ["--help", "--version", "compile"] {
        let args: &[&str] = if flag == "compile" {
            &["compile", "--help"]
        } else {
            &[flag]
        };
        let out = run_cli(args)?;
        assert_eq!(exit_code(&out), Some(0), "args={args:?}");
        assert!(!out.stdout.is_empty());
        if flag == "--version" {
            assert_eq!(
                String::from_utf8(out.stdout)?,
                format!("e-invoice {}\n", env!("CARGO_PKG_VERSION")),
            );
        }
    }

    // Usage errors MUST exit 1 (never clap's default 2, reserved for compliance failures).
    let inv = fixture("valid/01_standard_domestic_b2b.json");
    let inv_str = inv.to_string_lossy();
    let bad_invocations: &[&[&str]] = &[
        &[],
        &["--does-not-exist"],
        &["unknown-subcommand"],
        &["validate", "--input", &inv_str],
        &[
            "validate",
            "--profile",
            "unknown-profile-1.0",
            "--input",
            &inv_str,
        ],
        &[
            "validate",
            "--profile",
            "en16931-ubl",
            "--input",
            &inv_str,
            "--tier1-only",
            "--kosit-url",
            "http://127.0.0.1:8081",
        ],
        &[
            "compile",
            "--profile",
            "facturx-1.09.2-en16931",
            "--input",
            &inv_str,
        ],
        &[
            "compile",
            "--profile",
            "facturx-1.09.2-en16931",
            "--input",
            &inv_str,
            "--out-xml",
            "a.xml",
            "--verify-pdfa",
        ],
        &[
            "compile",
            "--profile",
            "facturx-1.09.2-en16931",
            "--input",
            &inv_str,
            "--out-pdf",
            "a.pdf",
            "--verapdf-url",
            "http://127.0.0.1:8084",
        ],
    ];

    for args in bad_invocations {
        let out = run_cli(args)?;
        assert_eq!(
            exit_code(&out),
            Some(1),
            "expected exit 1 for {args:?}, got {:?}, stderr={}",
            exit_code(&out),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!out.stderr.is_empty(), "expected stderr for {args:?}");
    }

    Ok(())
}

#[test]
fn validate_valid_golden_fixtures_matrix_and_xrechnung_category_o() -> TestResult {
    let all_six = [
        "valid/01_standard_domestic_b2b.json",
        "valid/02_multi_rate_allowances_charges.json",
        "valid/03_eu_reverse_charge_ae.json",
        "valid/04_not_subject_to_vat_o.json",
        "valid/05_credit_note_381_preceding_ref.json",
        "valid/06_dual_currency_bt6_bt111.json",
    ];

    for rel in all_six {
        let path = fixture(rel);
        let path_str = path.to_string_lossy();
        for profile in ["en16931-cii", "en16931-ubl", "facturx-1.09.2-en16931"] {
            let out = run_cli(&["validate", "--profile", profile, "--input", &path_str])?;
            assert_eq!(
                exit_code(&out),
                Some(0),
                "{rel} / {profile}: stdout={}, stderr={}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            let report: ValidationReport = serde_json::from_slice(&out.stdout)?;
            assert!(report.is_valid());
            assert_eq!(report.tier, ValidationTier::Tier1Rust);
            assert_eq!(report.profile.as_str(), profile);
        }
    }

    // XRechnung and Peppol BIS 3.0 pass 01..03, 05..06 and flag BR-DE-14 / DE-R-014 on fixture 04
    // (DE -> DE Category O without BT-119).
    for rel in [
        "valid/01_standard_domestic_b2b.json",
        "valid/02_multi_rate_allowances_charges.json",
        "valid/03_eu_reverse_charge_ae.json",
        "valid/05_credit_note_381_preceding_ref.json",
        "valid/06_dual_currency_bt6_bt111.json",
    ] {
        let path = fixture(rel);
        let path_str = path.to_string_lossy();
        for profile in [
            "xrechnung-3.0.2-cii",
            "xrechnung-3.0.2-ubl",
            "peppol-bis-3.0",
        ] {
            let out = run_cli(&[
                "validate",
                "--profile",
                profile,
                "--input",
                &path_str,
                "--tier1-only",
                "--format",
                "text",
            ])?;
            assert_eq!(
                exit_code(&out),
                Some(0),
                "{rel} / {profile}: stdout={}, stderr={}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(text.starts_with("VALID |"));
            assert!(text.contains(profile));
        }
    }

    let cat_o = fixture("valid/04_not_subject_to_vat_o.json");
    let cat_o_str = cat_o.to_string_lossy();
    for (profile, expected_rule) in [
        ("xrechnung-3.0.2-cii", "BR-DE-14"),
        ("xrechnung-3.0.2-ubl", "BR-DE-14"),
        ("peppol-bis-3.0", "DE-R-014"),
    ] {
        let out = run_cli(&["validate", "--profile", profile, "--input", &cat_o_str])?;
        assert_eq!(exit_code(&out), Some(2), "cat_o / {profile}");
        let report: ValidationReport = serde_json::from_slice(&out.stdout)?;
        assert!(!report.is_valid());
        assert!(report.diagnostics.iter().any(|d| {
            d.rule_id == expected_rule
                && d.json_pointer.as_deref() == Some("/tax_breakdown/0/rate_percent")
        }));
    }

    Ok(())
}

#[test]
fn validate_negative_compliance_fixtures_exit_two_with_exact_rule_and_pointer() -> TestResult {
    let cases = [
        (
            "invalid/compliance/01_br_co_15_tax_inclusive_mismatch.json",
            "en16931-ubl",
            "BR-CO-15",
            "/totals/tax_inclusive_amount",
        ),
        (
            "invalid/compliance/02_br_co_10_line_net_total_mismatch.json",
            "en16931-cii",
            "BR-CO-10",
            "/totals/line_net_total",
        ),
        (
            "invalid/compliance/03_br_o_05_category_o_with_rate.json",
            "en16931-cii",
            "BR-O-05",
            "/lines/0/tax/rate_percent",
        ),
        (
            "invalid/compliance/04_br_de_15_missing_buyer_reference.json",
            "xrechnung-3.0.2-ubl",
            "BR-DE-15",
            "/buyer_reference",
        ),
        (
            "invalid/compliance/05_br_de_2_missing_seller_contact.json",
            "xrechnung-3.0.2-cii",
            "BR-DE-2",
            "/seller/contact",
        ),
        (
            "invalid/compliance/06_peppol_r010_missing_buyer_eas.json",
            "peppol-bis-3.0",
            "PEPPOL-EN16931-R010",
            "/buyer/electronic_address",
        ),
    ];

    for (rel, profile, expected_rule, expected_ptr) in cases {
        let path = fixture(rel);
        let path_str = path.to_string_lossy();

        let out_json = run_cli(&[
            "validate",
            "--profile",
            profile,
            "--input",
            &path_str,
            "--format",
            "json",
        ])?;
        assert_eq!(exit_code(&out_json), Some(2), "{rel}");
        let report: ValidationReport = serde_json::from_slice(&out_json.stdout)?;
        assert!(!report.is_valid());
        assert_eq!(report.tier, ValidationTier::Tier1Rust);
        let matching = report.diagnostics.iter().find(|d| {
            d.rule_id == expected_rule
                && d.severity == Severity::Error
                && d.source == DiagnosticSource::Tier1
                && d.json_pointer.as_deref() == Some(expected_ptr)
                && d.hint.is_some()
        });
        assert!(
            matching.is_some(),
            "{rel}: expected {expected_rule} @ {expected_ptr}, got {:?}",
            report.diagnostics
        );

        let out_text = run_cli(&[
            "validate",
            "--profile",
            profile,
            "--input",
            &path_str,
            "--format",
            "text",
        ])?;
        assert_eq!(exit_code(&out_text), Some(2), "{rel} text");
        let text = String::from_utf8_lossy(&out_text.stdout);
        assert!(text.starts_with("INVALID |"));
        assert!(text.contains(expected_rule));
        assert!(text.contains(expected_ptr));
    }

    Ok(())
}

#[test]
fn schema_invalid_fixtures_exit_one_on_validate_and_compile() -> TestResult {
    let dir = TempDir::new("schema-invalid")?;
    let out_xml = dir.path().join("should_not_exist.xml");
    let out_xml_str = out_xml.to_string_lossy();

    let invalid_schema_fixtures = [
        "invalid/schema/01_float_money_number.json",
        "invalid/schema/02_money_excess_scale.json",
        "invalid/schema/03_negative_rate.json",
        "invalid/schema/04_invalid_currency_code.json",
        "invalid/schema/05_invalid_vat_category.json",
        "invalid/schema/06_invalid_date.json",
        "invalid/schema/07_unsupported_schema_version.json",
        "invalid/schema/08_unknown_field.json",
    ];

    for rel in invalid_schema_fixtures {
        let path = fixture(rel);
        let path_str = path.to_string_lossy();

        let val = run_cli(&["validate", "--profile", "en16931-ubl", "--input", &path_str])?;
        assert_eq!(exit_code(&val), Some(1), "validate {rel}");

        let comp = run_cli(&[
            "compile",
            "--profile",
            "en16931-ubl",
            "--input",
            &path_str,
            "--out-xml",
            &out_xml_str,
        ])?;
        assert_eq!(exit_code(&comp), Some(1), "compile {rel}");
        assert!(!out_xml.exists(), "must not create output file for {rel}");
    }

    Ok(())
}

#[test]
fn compile_is_deterministic_creates_parent_dirs_and_supports_stdio() -> TestResult {
    let dir = TempDir::new("compile-det")?;
    let inv_path = fixture("valid/01_standard_domestic_b2b.json");
    let inv_str = inv_path.to_string_lossy();
    let inv_bytes = fs::read(&inv_path)?;

    let xml_a = dir.path().join("nested/a/invoice.xml");
    let pdf_a = dir.path().join("nested/a/invoice.pdf");
    let xml_b = dir.path().join("nested/b/invoice.xml");
    let pdf_b = dir.path().join("nested/b/invoice.pdf");

    let run_a = run_cli(&[
        "compile",
        "--profile",
        "facturx-1.09.2-en16931",
        "--input",
        &inv_str,
        "--out-xml",
        &xml_a.to_string_lossy(),
        "--out-pdf",
        &pdf_a.to_string_lossy(),
        "--format",
        "json",
    ])?;
    assert_eq!(
        exit_code(&run_a),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&run_a.stderr)
    );
    let summary_a: Value = serde_json::from_slice(&run_a.stdout)?;
    assert_eq!(summary_a.get("valid").and_then(Value::as_bool), Some(true));
    assert_eq!(
        summary_a.get("profile").and_then(Value::as_str),
        Some("facturx-1.09.2-en16931")
    );
    assert_eq!(
        summary_a
            .get("reports")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );

    let run_b = run_cli(&[
        "compile",
        "--profile",
        "facturx-1.09.2-en16931",
        "--input",
        &inv_str,
        "--out-xml",
        &xml_b.to_string_lossy(),
        "--out-pdf",
        &pdf_b.to_string_lossy(),
    ])?;
    assert_eq!(exit_code(&run_b), Some(0));

    let bytes_xml_a = fs::read(&xml_a)?;
    let bytes_xml_b = fs::read(&xml_b)?;
    let bytes_pdf_a = fs::read(&pdf_a)?;
    let bytes_pdf_b = fs::read(&pdf_b)?;

    assert_eq!(bytes_xml_a, bytes_xml_b, "XML must be byte-identical");
    assert_eq!(bytes_pdf_a, bytes_pdf_b, "PDF/A-3b must be byte-identical");
    assert!(bytes_xml_a.starts_with(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
    assert!(bytes_pdf_a.starts_with(b"%PDF-"));

    // stdin -> stdout XML equals file bytes byte-for-byte
    let stdio_run = run_cli_with_stdin(
        &[
            "compile",
            "--profile",
            "facturx-1.09.2-en16931",
            "--input",
            "-",
            "--out-xml",
            "-",
        ],
        &inv_bytes,
    )?;
    assert_eq!(exit_code(&stdio_run), Some(0));
    assert_eq!(stdio_run.stdout, bytes_xml_a);
    assert!(String::from_utf8_lossy(&stdio_run.stderr).starts_with("COMPILED |"));

    // validate from stdin
    let val_stdin = run_cli_with_stdin(
        &[
            "validate",
            "--profile",
            "xrechnung-3.0.2-ubl",
            "--input",
            "-",
        ],
        &inv_bytes,
    )?;
    assert_eq!(exit_code(&val_stdin), Some(0));
    let report: ValidationReport = serde_json::from_slice(&val_stdin.stdout)?;
    assert!(report.is_valid());

    Ok(())
}

#[test]
fn compile_validates_before_writing_and_rejects_invalid_options() -> TestResult {
    let dir = TempDir::new("compile-guards")?;
    let bad_inv = fixture("invalid/compliance/01_br_co_15_tax_inclusive_mismatch.json");
    let bad_str = bad_inv.to_string_lossy();
    let out_dir_missing = dir.path().join("never_created");
    let out_xml = out_dir_missing.join("out.xml");
    let out_pdf = out_dir_missing.join("out.pdf");

    let out = run_cli(&[
        "compile",
        "--profile",
        "facturx-1.09.2-en16931",
        "--input",
        &bad_str,
        "--out-xml",
        &out_xml.to_string_lossy(),
        "--out-pdf",
        &out_pdf.to_string_lossy(),
        "--format",
        "json",
    ])?;
    assert_eq!(exit_code(&out), Some(2));
    assert!(
        !out_dir_missing.exists(),
        "must not create parent dirs on validation failure"
    );
    assert!(!out_xml.exists());
    assert!(!out_pdf.exists());

    let payload: Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(payload.get("valid").and_then(Value::as_bool), Some(false));
    assert!(payload.pointer("/outputs/xml").is_some_and(Value::is_null));
    assert!(payload.pointer("/outputs/pdf").is_some_and(Value::is_null));

    // Text mode failure prints diagnostics to stderr and leaves stdout empty.
    let out_text = run_cli(&[
        "compile",
        "--profile",
        "facturx-1.09.2-en16931",
        "--input",
        &bad_str,
        "--out-xml",
        &out_xml.to_string_lossy(),
    ])?;
    assert_eq!(exit_code(&out_text), Some(2));
    assert!(out_text.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out_text.stderr).contains("BR-CO-15"));

    let good_inv = fixture("valid/01_standard_domestic_b2b.json");
    let good_str = good_inv.to_string_lossy();
    let regular_file = dir.path().join("blocker");
    fs::write(&regular_file, b"not a directory")?;
    let impossible_out = regular_file.join("child.xml");

    let same_path = dir.path().join("same");
    let same_str = same_path.to_string_lossy();

    let ubl_pdf = dir.path().join("ubl.pdf");

    // Operational rejections (exit 1)
    let rejections: &[(&str, &[&str])] = &[
        (
            "ubl hybrid pdf unsupported",
            &[
                "compile",
                "--profile",
                "xrechnung-3.0.2-ubl",
                "--input",
                &good_str,
                "--out-pdf",
                &ubl_pdf.to_string_lossy(),
            ],
        ),
        (
            "out-pdf stdout",
            &[
                "compile",
                "--profile",
                "facturx-1.09.2-en16931",
                "--input",
                &good_str,
                "--out-pdf",
                "-",
            ],
        ),
        (
            "out-xml stdout + json format",
            &[
                "compile",
                "--profile",
                "facturx-1.09.2-en16931",
                "--input",
                &good_str,
                "--out-xml",
                "-",
                "--format",
                "json",
            ],
        ),
        (
            "same out-xml and out-pdf",
            &[
                "compile",
                "--profile",
                "facturx-1.09.2-en16931",
                "--input",
                &good_str,
                "--out-xml",
                &same_str,
                "--out-pdf",
                &same_str,
            ],
        ),
        (
            "invalid parent directory (regular file)",
            &[
                "compile",
                "--profile",
                "en16931-ubl",
                "--input",
                &good_str,
                "--out-xml",
                &impossible_out.to_string_lossy(),
            ],
        ),
        (
            "invalid kosit URL scheme",
            &[
                "compile",
                "--profile",
                "en16931-ubl",
                "--input",
                &good_str,
                "--out-xml",
                &same_str,
                "--kosit-url",
                "ftp://127.0.0.1:8081",
            ],
        ),
        (
            "invalid verapdf URL scheme",
            &[
                "compile",
                "--profile",
                "facturx-1.09.2-en16931",
                "--input",
                &good_str,
                "--out-pdf",
                &ubl_pdf.to_string_lossy(),
                "--verify-pdfa",
                "--verapdf-url",
                "ftp://127.0.0.1:8084",
            ],
        ),
    ];

    for (label, args) in rejections {
        let res = run_cli(args)?;
        assert_eq!(
            exit_code(&res),
            Some(1),
            "{label}: expected exit 1, got {:?}, stderr={}",
            exit_code(&res),
            String::from_utf8_lossy(&res.stderr)
        );
    }

    Ok(())
}

#[test]
fn preview_svg_is_deterministic_and_rejects_raw_pdf_logo() -> TestResult {
    let dir = TempDir::new("preview-svg")?;
    let inv = fixture("valid/02_multi_rate_allowances_charges.json");
    let inv_str = inv.to_string_lossy();

    let out_a = dir.path().join("svg_a");
    let out_b = dir.path().join("svg_b");

    let res_a = run_cli(&[
        "preview-svg",
        "--input",
        &inv_str,
        "--out-dir",
        &out_a.to_string_lossy(),
        "--format",
        "json",
    ])?;
    assert_eq!(exit_code(&res_a), Some(0));
    let json_a: Value = serde_json::from_slice(&res_a.stdout)?;
    assert_eq!(json_a.get("page_count").and_then(Value::as_u64), Some(1));

    let res_b = run_cli(&[
        "preview-svg",
        "--input",
        &inv_str,
        "--out-dir",
        &out_b.to_string_lossy(),
    ])?;
    assert_eq!(exit_code(&res_b), Some(0));
    assert!(String::from_utf8_lossy(&res_b.stdout).starts_with("RENDERED | 1 page"));

    let svg_a = fs::read(out_a.join("page-001.svg"))?;
    let svg_b = fs::read(out_b.join("page-001.svg"))?;
    assert!(svg_a.starts_with(b"<svg"));
    assert_eq!(svg_a, svg_b, "SVG previews must be byte-identical");

    // Layout containing a raw `%PDF-1.4\n` logo (base64: `JVBERi0xLjQK`) must be rejected on both commands.
    let bad_layout = dir.path().join("raw_pdf_logo.json");
    fs::write(
        &bad_layout,
        r#"{
  "template_id": "classic-eu",
  "locale": "ro",
  "logo": {
    "format": "png",
    "data_base64": "JVBERi0xLjQK"
  }
}"#,
    )?;
    let bad_layout_str = bad_layout.to_string_lossy();

    let svg_bad_dir = dir.path().join("svg_bad");
    let svg_rej = run_cli(&[
        "preview-svg",
        "--input",
        &inv_str,
        "--layout",
        &bad_layout_str,
        "--out-dir",
        &svg_bad_dir.to_string_lossy(),
    ])?;
    assert_eq!(exit_code(&svg_rej), Some(1));
    assert!(
        !svg_bad_dir.exists(),
        "must not create output dir when logo is rejected"
    );
    assert!(String::from_utf8_lossy(&svg_rej.stderr).contains("application/pdf"));

    let pdf_bad = dir.path().join("bad.pdf");
    let pdf_rej = run_cli(&[
        "compile",
        "--profile",
        "facturx-1.09.2-en16931",
        "--input",
        &inv_str,
        "--layout",
        &bad_layout_str,
        "--out-pdf",
        &pdf_bad.to_string_lossy(),
    ])?;
    assert_eq!(exit_code(&pdf_rej), Some(1));
    assert!(!pdf_bad.exists());
    assert!(String::from_utf8_lossy(&pdf_rej.stderr).contains("application/pdf"));

    // Existing regular file passed as --out-dir must exit 1.
    let blocker = dir.path().join("file_not_dir");
    fs::write(&blocker, b"x")?;
    let dir_rej = run_cli(&[
        "preview-svg",
        "--input",
        &inv_str,
        "--out-dir",
        &blocker.to_string_lossy(),
    ])?;
    assert_eq!(exit_code(&dir_rej), Some(1));

    Ok(())
}

#[test]
fn schema_and_profiles_subcommands_match_workspace_registry() -> TestResult {
    let dir = TempDir::new("schema-profiles")?;

    // Invoice schema to stdout
    let inv_schema_out = run_cli(&["schema"])?;
    assert_eq!(exit_code(&inv_schema_out), Some(0));
    let expected_inv = format!("{}\n", invoice_json_schema_pretty()?);
    assert_eq!(String::from_utf8(inv_schema_out.stdout)?, expected_inv);

    // Layout schema to nested file path
    let layout_schema_path = dir.path().join("schemas/layout.schema.json");
    let layout_schema_out = run_cli(&[
        "schema",
        "--target",
        "layout",
        "--out",
        &layout_schema_path.to_string_lossy(),
    ])?;
    assert_eq!(exit_code(&layout_schema_out), Some(0));
    assert!(layout_schema_out.stdout.is_empty());
    let expected_layout = format!(
        "{}\n",
        serde_json::to_string_pretty(&layout_config_json_schema())?
    );
    assert_eq!(fs::read_to_string(&layout_schema_path)?, expected_layout);

    // Profiles JSON
    let prof_json = run_cli(&["profiles", "--format", "json"])?;
    assert_eq!(exit_code(&prof_json), Some(0));
    let parsed: Vec<Value> = serde_json::from_slice(&prof_json.stdout)?;
    assert_eq!(parsed.len(), ProfileRegistry::all().len());
    for (item, spec) in parsed.iter().zip(ProfileRegistry::all().iter()) {
        assert_eq!(
            item.get("id").and_then(Value::as_str),
            Some(spec.id.as_str())
        );
        assert_eq!(
            item.get("syntax").and_then(Value::as_str),
            Some(spec.syntax.as_str())
        );
        assert_eq!(
            item.get("supports_hybrid_pdf").and_then(Value::as_bool),
            Some(spec.supports_hybrid_pdf())
        );
    }

    // Profiles text
    let prof_text = run_cli(&["profiles", "--format", "text"])?;
    assert_eq!(exit_code(&prof_text), Some(0));
    let text = String::from_utf8_lossy(&prof_text.stdout);
    assert!(text.contains(ProfileId::FacturX1092En16931.as_str()));
    assert!(text.contains(ProfileId::PeppolBis30.as_str()));
    assert!(text.contains("factur-x.xml"));
    assert!(text.contains("xrechnung.xml"));

    Ok(())
}

#[test]
fn parse_roundtrips_cii_ubl_invoice_credit_note_and_facturx_pdf_with_stdio() -> TestResult {
    let dir = TempDir::new("parse-roundtrip")?;
    let inv_path = fixture("valid/01_standard_domestic_b2b.json");
    let inv_str = inv_path.to_string_lossy();
    let expected_inv: Invoice = serde_json::from_str(&fs::read_to_string(&inv_path)?)?;

    let cn_path = fixture("valid/05_credit_note_381_preceding_ref.json");
    let cn_str = cn_path.to_string_lossy();
    let expected_cn: Invoice = serde_json::from_str(&fs::read_to_string(&cn_path)?)?;

    // Compile XML and hybrid PDF/A-3b artifacts across CII, UBL Invoice, UBL CreditNote, and Factur-X.
    let cii_en_xml = dir.path().join("en16931.cii.xml");
    let cii_xr_xml = dir.path().join("xrechnung.cii.xml");
    let cii_xr_pdf = dir.path().join("xrechnung.cii.pdf");
    let ubl_en_xml = dir.path().join("en16931.ubl.xml");
    let ubl_xr_xml = dir.path().join("xrechnung.ubl.xml");
    let ubl_peppol_xml = dir.path().join("peppol.ubl.xml");
    let ubl_cn_xml = dir.path().join("credit-note.ubl.xml");
    let fx_xml = dir.path().join("facturx.xml");
    let fx_pdf = dir.path().join("facturx.pdf");

    let compile_cases: &[(&str, &str, Option<&Path>, Option<&Path>)] = &[
        ("en16931-cii", &inv_str, Some(&cii_en_xml), None),
        (
            "xrechnung-3.0.2-cii",
            &inv_str,
            Some(&cii_xr_xml),
            Some(&cii_xr_pdf),
        ),
        ("en16931-ubl", &inv_str, Some(&ubl_en_xml), None),
        ("xrechnung-3.0.2-ubl", &inv_str, Some(&ubl_xr_xml), None),
        ("peppol-bis-3.0", &inv_str, Some(&ubl_peppol_xml), None),
        ("xrechnung-3.0.2-ubl", &cn_str, Some(&ubl_cn_xml), None),
        (
            "facturx-1.09.2-en16931",
            &inv_str,
            Some(&fx_xml),
            Some(&fx_pdf),
        ),
    ];

    for &(profile, input, out_xml, out_pdf) in compile_cases {
        let mut args = vec!["compile", "--profile", profile, "--input", input];
        let xml_s = out_xml.map(|p| p.to_string_lossy().into_owned());
        let pdf_s = out_pdf.map(|p| p.to_string_lossy().into_owned());
        if let Some(ref x) = xml_s {
            args.extend(["--out-xml", x]);
        }
        if let Some(ref p) = pdf_s {
            args.extend(["--out-pdf", p]);
        }
        let res = run_cli(&args)?;
        assert_eq!(
            exit_code(&res),
            Some(0),
            "compile {profile} failed: {}",
            String::from_utf8_lossy(&res.stderr)
        );
    }

    // Verify default JSON output (canonical Invoice) AND --envelope (ParsedInvoice with exact profile).
    let parse_cases: &[(&Path, &Invoice, XmlSyntax, ProfileId)] = &[
        (
            &cii_en_xml,
            &expected_inv,
            XmlSyntax::CiiD16b,
            ProfileId::En16931Cii,
        ),
        (
            &cii_xr_xml,
            &expected_inv,
            XmlSyntax::CiiD16b,
            ProfileId::XRechnung302Cii,
        ),
        (
            &cii_xr_pdf,
            &expected_inv,
            XmlSyntax::CiiD16b,
            ProfileId::XRechnung302Cii,
        ),
        (
            &ubl_en_xml,
            &expected_inv,
            XmlSyntax::Ubl21,
            ProfileId::En16931Ubl,
        ),
        (
            &ubl_xr_xml,
            &expected_inv,
            XmlSyntax::Ubl21,
            ProfileId::XRechnung302Ubl,
        ),
        (
            &ubl_peppol_xml,
            &expected_inv,
            XmlSyntax::Ubl21,
            ProfileId::PeppolBis30,
        ),
        (
            &ubl_cn_xml,
            &expected_cn,
            XmlSyntax::Ubl21,
            ProfileId::XRechnung302Ubl,
        ),
        // Standalone factur-x.xml has EN 16931 CII URN -> En16931Cii; hybrid PDF promotes to FacturX1092En16931.
        (
            &fx_xml,
            &expected_inv,
            XmlSyntax::CiiD16b,
            ProfileId::En16931Cii,
        ),
        (
            &fx_pdf,
            &expected_inv,
            XmlSyntax::CiiD16b,
            ProfileId::FacturX1092En16931,
        ),
    ];

    for &(artifact, expected, expected_syntax, expected_profile) in parse_cases {
        let art_str = artifact.to_string_lossy();

        // Default JSON emits canonical Invoice v1.0 directly.
        let bare = run_cli(&["parse", "--input", &art_str])?;
        assert_eq!(
            exit_code(&bare),
            Some(0),
            "parse {art_str} failed: {}",
            String::from_utf8_lossy(&bare.stderr)
        );
        assert!(
            bare.stderr.is_empty(),
            "expected zero warnings on {art_str}"
        );
        let parsed_inv: Invoice = serde_json::from_slice(&bare.stdout)?;
        assert_eq!(&parsed_inv, expected, "canonical mismatch on {art_str}");

        // --envelope emits full ParsedInvoice with detected_profile and warnings.
        let env_out = run_cli(&["parse", "--input", &art_str, "--envelope"])?;
        assert_eq!(exit_code(&env_out), Some(0));
        let envelope: ParsedInvoice = serde_json::from_slice(&env_out.stdout)?;
        assert_eq!(&envelope.invoice, expected);
        assert_eq!(envelope.detected_profile.syntax, expected_syntax);
        assert_eq!(envelope.detected_profile.profile_id, Some(expected_profile));
        assert!(envelope.warnings.is_empty());
    }

    // Stdin `-` works for both XML and binary Factur-X PDF.
    let ubl_cn_bytes = fs::read(&ubl_cn_xml)?;
    let stdin_xml = run_cli_with_stdin(&["parse", "--input", "-"], &ubl_cn_bytes)?;
    assert_eq!(exit_code(&stdin_xml), Some(0));
    assert_eq!(
        serde_json::from_slice::<Invoice>(&stdin_xml.stdout)?,
        expected_cn
    );

    let fx_pdf_bytes = fs::read(&fx_pdf)?;
    let stdin_pdf = run_cli_with_stdin(&["parse", "--input", "-", "--envelope"], &fx_pdf_bytes)?;
    assert_eq!(exit_code(&stdin_pdf), Some(0));
    let stdin_env: ParsedInvoice = serde_json::from_slice(&stdin_pdf.stdout)?;
    assert_eq!(stdin_env.invoice, expected_inv);
    assert_eq!(
        stdin_env.detected_profile.profile_id,
        Some(ProfileId::FacturX1092En16931)
    );

    // `--out <JSON> --format text` writes canonical JSON, prints text summary, and re-compiles byte-identically.
    let parsed_json = dir.path().join("out/parsed-facturx.json");
    let text_run = run_cli(&[
        "parse",
        "--input",
        &fx_pdf.to_string_lossy(),
        "--out",
        &parsed_json.to_string_lossy(),
        "--format",
        "text",
    ])?;
    assert_eq!(exit_code(&text_run), Some(0));
    let summary = String::from_utf8(text_run.stdout)?;
    assert!(summary.starts_with("PARSED | syntax=cii-d16b | profile=facturx-1.09.2-en16931"));
    assert!(summary.contains("pdf_attachment: factur-x.xml"));
    assert!(summary.contains("xmp_conformance=EN 16931"));

    let recompiled_xml = dir.path().join("out/recompiled.xml");
    let recomp = run_cli(&[
        "compile",
        "--profile",
        "facturx-1.09.2-en16931",
        "--input",
        &parsed_json.to_string_lossy(),
        "--out-xml",
        &recompiled_xml.to_string_lossy(),
    ])?;
    assert_eq!(exit_code(&recomp), Some(0));
    assert_eq!(
        fs::read(&recompiled_xml)?,
        fs::read(&fx_xml)?,
        "compile -> parse -> compile XML must match byte-for-byte"
    );

    Ok(())
}

#[test]
fn parse_warnings_strict_warnings_and_security_rejections() -> TestResult {
    let dir = TempDir::new("parse-security")?;
    let inv_path = fixture("valid/01_standard_domestic_b2b.json");
    let base_xml = dir.path().join("base.cii.xml");
    let comp = run_cli(&[
        "compile",
        "--profile",
        "en16931-cii",
        "--input",
        &inv_path.to_string_lossy(),
        "--out-xml",
        &base_xml.to_string_lossy(),
    ])?;
    assert_eq!(exit_code(&comp), Some(0));

    // Inject valid optional unmodeled EN 16931 BT-11 SpecifiedProcuringProject element.
    let raw_xml = fs::read_to_string(&base_xml)?;
    let with_unmapped = raw_xml.replacen(
        "</ram:ApplicableHeaderTradeAgreement>",
        "<ram:SpecifiedProcuringProject><ram:ID>PRJ-99</ram:ID><ram:Name>Demo</ram:Name></ram:SpecifiedProcuringProject></ram:ApplicableHeaderTradeAgreement>",
        1,
    );
    let warn_xml = dir.path().join("warn.cii.xml");
    fs::write(&warn_xml, with_unmapped)?;
    let warn_str = warn_xml.to_string_lossy();

    // Default JSON keeps stdout strictly canonical Invoice and emits warnings to stderr.
    let ok_warn = run_cli(&["parse", "--input", &warn_str])?;
    assert_eq!(exit_code(&ok_warn), Some(0));
    let _: Invoice = serde_json::from_slice(&ok_warn.stdout)?;
    assert!(
        String::from_utf8_lossy(&ok_warn.stderr).contains("warning [unmapped_element]"),
        "expected unmapped_element warning on stderr: {}",
        String::from_utf8_lossy(&ok_warn.stderr)
    );

    // --envelope embeds structured warning in JSON and leaves stderr quiet.
    let env_warn = run_cli(&["parse", "--input", &warn_str, "--envelope"])?;
    assert_eq!(exit_code(&env_warn), Some(0));
    let parsed_env: ParsedInvoice = serde_json::from_slice(&env_warn.stdout)?;
    assert_eq!(parsed_env.warnings.len(), 1);
    assert_eq!(
        parsed_env.warnings[0].kind,
        ParseWarningKind::UnmappedElement
    );

    // --strict-warnings exits 2 and writes NO output file.
    let no_write = dir.path().join("must_not_exist/parsed.json");
    let strict_out = run_cli(&[
        "parse",
        "--input",
        &warn_str,
        "--strict-warnings",
        "--out",
        &no_write.to_string_lossy(),
    ])?;
    assert_eq!(exit_code(&strict_out), Some(2));
    assert!(!no_write.exists(), "--strict-warnings must not write --out");
    assert!(String::from_utf8_lossy(&strict_out.stderr).contains("unmapped_element"));

    // --strict-warnings --envelope (stdout) exits 2 and emits ParsedInvoice envelope JSON.
    let strict_env = run_cli(&[
        "parse",
        "--input",
        &warn_str,
        "--strict-warnings",
        "--envelope",
    ])?;
    assert_eq!(exit_code(&strict_env), Some(2));
    let strict_parsed: ParsedInvoice = serde_json::from_slice(&strict_env.stdout)?;
    assert_eq!(strict_parsed.warnings.len(), 1);

    // Adversarial & malformed inputs MUST all exit 1.
    let xxe_path = dir.path().join("xxe.xml");
    fs::write(
        &xxe_path,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE foo [<!ENTITY xxe SYSTEM "file:///etc/passwd">]>
<rsm:CrossIndustryInvoice xmlns:rsm="urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100"/>"#,
    )?;

    let entity_path = dir.path().join("entity.xml");
    let entity_xml = raw_xml.replacen("INV-2026-00001", "INV-&custom;", 1);
    assert_ne!(entity_xml, raw_xml, "entity mutation must apply");
    fs::write(&entity_path, entity_xml)?;

    let truncated_xml = dir.path().join("truncated.xml");
    fs::write(&truncated_xml, "<rsm:CrossIndustryInvoice>")?;

    let unknown_root = dir.path().join("order.xml");
    fs::write(&unknown_root, r#"<Order xmlns="urn:example:order"/>"#)?;

    let bad_pdf = dir.path().join("corrupt.pdf");
    fs::write(&bad_pdf, b"%PDF-1.7\nnot a valid xref")?;

    let inv_json_str = inv_path.to_string_lossy();
    let bad_cases: &[(&str, &[&str])] = &[
        (
            "XXE DOCTYPE",
            &["parse", "--input", &xxe_path.to_string_lossy()],
        ),
        (
            "custom entity",
            &["parse", "--input", &entity_path.to_string_lossy()],
        ),
        (
            "truncated XML",
            &["parse", "--input", &truncated_xml.to_string_lossy()],
        ),
        (
            "unknown XML root",
            &["parse", "--input", &unknown_root.to_string_lossy()],
        ),
        (
            "corrupt PDF",
            &["parse", "--input", &bad_pdf.to_string_lossy()],
        ),
        ("JSON passed to parse", &["parse", "--input", &inv_json_str]),
        (
            "out stdout with text format",
            &[
                "parse",
                "--input",
                &base_xml.to_string_lossy(),
                "--out",
                "-",
                "--format",
                "text",
            ],
        ),
    ];

    for (label, args) in bad_cases {
        let out = run_cli(args)?;
        assert_eq!(
            exit_code(&out),
            Some(1),
            "{label}: expected exit 1, got {:?}, stderr={}",
            exit_code(&out),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!out.stderr.is_empty(), "{label}: expected error on stderr");
    }

    // Oversized XML (> 10 MiB default ParseLimits::max_bytes) via stdin exits 1 cleanly.
    let mut oversized = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><!-- ".to_vec();
    oversized.resize(10 * 1024 * 1024 + 512, b'x');
    oversized.extend_from_slice(b" --><Invoice/>");
    let over_res = run_cli_with_stdin(&["parse", "--input", "-"], &oversized)?;
    assert_eq!(exit_code(&over_res), Some(1));
    assert!(String::from_utf8_lossy(&over_res.stderr).contains("max_bytes"));

    Ok(())
}

#[test]
fn validate_and_preview_svg_accept_inbound_xml_and_hybrid_pdf() -> TestResult {
    let dir = TempDir::new("inbound-val-preview")?;
    let inv_path = fixture("valid/01_standard_domestic_b2b.json");
    let inv_str = inv_path.to_string_lossy();

    // Compile valid Factur-X PDF, XRechnung UBL XML, and EN 16931 CII XML.
    let fx_pdf = dir.path().join("facturx.pdf");
    let xr_ubl = dir.path().join("xrechnung.ubl.xml");
    let cii_xml = dir.path().join("en16931.cii.xml");

    assert_eq!(
        exit_code(&run_cli(&[
            "compile",
            "--profile",
            "facturx-1.09.2-en16931",
            "--input",
            &inv_str,
            "--out-pdf",
            &fx_pdf.to_string_lossy(),
        ])?),
        Some(0)
    );
    assert_eq!(
        exit_code(&run_cli(&[
            "compile",
            "--profile",
            "xrechnung-3.0.2-ubl",
            "--input",
            &inv_str,
            "--out-xml",
            &xr_ubl.to_string_lossy(),
        ])?),
        Some(0)
    );
    assert_eq!(
        exit_code(&run_cli(&[
            "compile",
            "--profile",
            "en16931-cii",
            "--input",
            &inv_str,
            "--out-xml",
            &cii_xml.to_string_lossy(),
        ])?),
        Some(0)
    );

    // 1. Auto-detected profile validation on Factur-X PDF -> exit 0, facturx-1.09.2-en16931
    let val_pdf = run_cli(&["validate", "--input", &fx_pdf.to_string_lossy()])?;
    assert_eq!(
        exit_code(&val_pdf),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&val_pdf.stderr)
    );
    let pdf_report: ValidationReport = serde_json::from_slice(&val_pdf.stdout)?;
    assert!(pdf_report.is_valid());
    assert_eq!(pdf_report.profile, ProfileId::FacturX1092En16931);
    assert_eq!(pdf_report.tier, ValidationTier::Tier1Rust);

    // 2. Auto-detected profile validation on XRechnung UBL XML -> exit 0, xrechnung-3.0.2-ubl
    let val_ubl = run_cli(&["validate", "--input", &xr_ubl.to_string_lossy()])?;
    assert_eq!(exit_code(&val_ubl), Some(0));
    let ubl_report: ValidationReport = serde_json::from_slice(&val_ubl.stdout)?;
    assert!(ubl_report.is_valid());
    assert_eq!(ubl_report.profile, ProfileId::XRechnung302Ubl);

    // 3. Inbound XML with non-fatal ParseWarning: stdout stays strictly valid ValidationReport JSON,
    //    warning is emitted to stderr.
    let warn_cii = dir.path().join("warn.cii.xml");
    let cii_text = fs::read_to_string(&cii_xml)?;
    fs::write(
        &warn_cii,
        cii_text.replacen(
            "</ram:ApplicableHeaderTradeAgreement>",
            "<ram:SpecifiedProcuringProject><ram:ID>P1</ram:ID><ram:Name>N</ram:Name></ram:SpecifiedProcuringProject></ram:ApplicableHeaderTradeAgreement>",
            1,
        ),
    )?;
    let val_warn = run_cli(&["validate", "--input", &warn_cii.to_string_lossy()])?;
    assert_eq!(exit_code(&val_warn), Some(0));
    let warn_report: ValidationReport = serde_json::from_slice(&val_warn.stdout)?;
    assert!(warn_report.is_valid());
    assert!(String::from_utf8_lossy(&val_warn.stderr).contains("warning [unmapped_element]"));

    // 4. Non-compliant inbound XML -> exit 2 with exact Tier-1 diagnostics.
    let bad_br_co_15 = dir.path().join("bad_br_co_15.cii.xml");
    let mutated_co15 = cii_text.replacen(
        "<ram:GrandTotalAmount>1190.00</ram:GrandTotalAmount>",
        "<ram:GrandTotalAmount>1191.00</ram:GrandTotalAmount>",
        1,
    );
    assert_ne!(mutated_co15, cii_text, "BR-CO-15 mutation must apply");
    fs::write(&bad_br_co_15, mutated_co15)?;
    let res_co15 = run_cli(&["validate", "--input", &bad_br_co_15.to_string_lossy()])?;
    assert_eq!(exit_code(&res_co15), Some(2));
    let rep_co15: ValidationReport = serde_json::from_slice(&res_co15.stdout)?;
    assert!(!rep_co15.is_valid());
    assert!(rep_co15.diagnostics.iter().any(|d| d.rule_id == "BR-CO-15"));

    let ubl_text = fs::read_to_string(&xr_ubl)?;
    let bad_br_de_15 = dir.path().join("bad_br_de_15.ubl.xml");
    let mutated_de15 = ubl_text.replacen(
        "<cbc:BuyerReference>04011000-12345-67</cbc:BuyerReference>",
        "",
        1,
    );
    assert_ne!(mutated_de15, ubl_text, "BR-DE-15 mutation must apply");
    fs::write(&bad_br_de_15, mutated_de15)?;
    let res_de15 = run_cli(&["validate", "--input", &bad_br_de_15.to_string_lossy()])?;
    assert_eq!(exit_code(&res_de15), Some(2));
    let rep_de15: ValidationReport = serde_json::from_slice(&res_de15.stdout)?;
    assert!(!rep_de15.is_valid());
    assert!(rep_de15.diagnostics.iter().any(|d| d.rule_id == "BR-DE-15"));

    // 5. Unrecognized CIUS URN without --profile exits 1; explicit --profile override succeeds.
    let unknown_cius = dir.path().join("unknown_cius.cii.xml");
    fs::write(
        &unknown_cius,
        cii_text.replacen(
            "urn:cen.eu:en16931:2017",
            "urn:cen.eu:en16931:2017#conformant#urn:example.invalid:custom:1.0",
            1,
        ),
    )?;
    let unrec_no_prof = run_cli(&["validate", "--input", &unknown_cius.to_string_lossy()])?;
    assert_eq!(exit_code(&unrec_no_prof), Some(1));
    let unrec_with_prof = run_cli(&[
        "validate",
        "--profile",
        "en16931-cii",
        "--input",
        &unknown_cius.to_string_lossy(),
    ])?;
    assert_eq!(exit_code(&unrec_with_prof), Some(0));

    // 6. Cross-syntax explicit --profile with --kosit-url fails cleanly with exit 1 (offline guard).
    let mismatch_kosit = run_cli(&[
        "validate",
        "--profile",
        "xrechnung-3.0.2-ubl",
        "--input",
        &cii_xml.to_string_lossy(),
        "--kosit-url",
        "http://127.0.0.1:8081",
    ])?;
    assert_eq!(exit_code(&mismatch_kosit), Some(1));
    assert!(String::from_utf8_lossy(&mismatch_kosit.stderr).contains("matching syntax profile"));

    // 7. Malformed / XXE XML exits 1 on both validate and preview-svg.
    let xxe_xml = dir.path().join("xxe_val.xml");
    fs::write(&xxe_xml, "<!DOCTYPE x [<!ENTITY a 'b'>]><Invoice/>")?;
    assert_eq!(
        exit_code(&run_cli(&[
            "validate",
            "--input",
            &xxe_xml.to_string_lossy()
        ])?),
        Some(1)
    );
    let xxe_svg_dir = dir.path().join("xxe_svg_out");
    assert_eq!(
        exit_code(&run_cli(&[
            "preview-svg",
            "--input",
            &xxe_xml.to_string_lossy(),
            "--out-dir",
            &xxe_svg_dir.to_string_lossy(),
        ])?),
        Some(1)
    );
    assert!(!xxe_svg_dir.exists());

    // 8. preview-svg on inbound Factur-X PDF and UBL XML produces byte-identical SVG to JSON input!
    let svg_json_dir = dir.path().join("svg_from_json");
    let svg_pdf_dir = dir.path().join("svg_from_pdf");
    let svg_ubl_dir = dir.path().join("svg_from_ubl");

    for (input_arg, out_dir) in [
        (inv_str.as_ref(), &svg_json_dir),
        (&fx_pdf.to_string_lossy() as &str, &svg_pdf_dir),
        (&xr_ubl.to_string_lossy() as &str, &svg_ubl_dir),
    ] {
        let res = run_cli(&[
            "preview-svg",
            "--input",
            input_arg,
            "--out-dir",
            &out_dir.to_string_lossy(),
        ])?;
        assert_eq!(
            exit_code(&res),
            Some(0),
            "preview-svg failed for {input_arg}: {}",
            String::from_utf8_lossy(&res.stderr)
        );
    }

    let svg_json = fs::read(svg_json_dir.join("page-001.svg"))?;
    let svg_pdf = fs::read(svg_pdf_dir.join("page-001.svg"))?;
    let svg_ubl = fs::read(svg_ubl_dir.join("page-001.svg"))?;
    assert_eq!(
        svg_pdf, svg_json,
        "PDF preview-svg must match JSON byte-for-byte"
    );
    assert_eq!(
        svg_ubl, svg_json,
        "UBL preview-svg must match JSON byte-for-byte"
    );

    Ok(())
}
