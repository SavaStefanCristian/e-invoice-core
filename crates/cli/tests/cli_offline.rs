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
    DiagnosticSource, ProfileId, ProfileRegistry, Severity, ValidationReport, ValidationTier,
    invoice_json_schema_pretty,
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
