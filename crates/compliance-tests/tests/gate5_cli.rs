//! Docker-backed end-to-end compliance tests invoking the real `e-invoice` CLI binary
//! against the local KoSIT Validator (`kosit-xrechnung`, `kosit-facturx`, `kosit-peppol`)
//! and `veraPDF` REST oracles.
//!
//! Runs exclusively under `just test-compliance` / `just ci` (never under `just check`).

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use compliance_tests::{OracleEndpoints, canonical_fixtures_dir};
use e_invoice_schema::{DiagnosticSource, Severity, ValidationReport, ValidationTier};
use lopdf::{Document, Object, ObjectId};
use serde_json::Value;

static CLI_BIN: OnceLock<PathBuf> = OnceLock::new();
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "e-invoice-gate5-cli-{}-{}-{label}",
            std::process::id(),
            id
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self { path: dir }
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

/// Builds the real `e-invoice` binary once via `env!("CARGO")` with `--locked --offline`
/// and returns its exact executable path parsed from Cargo's JSON artifact stream.
fn e_invoice_bin() -> &'static Path {
    CLI_BIN
        .get_or_init(|| {
            let mut cmd = Command::new(env!("CARGO"));
            cmd.args([
                "build",
                "--locked",
                "--offline",
                "--message-format=json-render-diagnostics",
                "-p",
                "e-invoice-cli",
                "--bin",
                "e-invoice",
            ]);
            if cfg!(not(debug_assertions)) {
                cmd.arg("--release");
            }
            let output = cmd.output().expect("spawn cargo build for e-invoice-cli");
            assert!(
                output.status.success(),
                "failed to build e-invoice binary:\nstderr:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );

            let stdout = String::from_utf8(output.stdout).expect("cargo json output utf-8");
            for line in stdout.lines() {
                let Ok(msg) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                if msg.get("reason").and_then(Value::as_str) == Some("compiler-artifact")
                    && msg.pointer("/target/name").and_then(Value::as_str) == Some("e-invoice")
                    && let Some(exe) = msg.get("executable").and_then(Value::as_str)
                {
                    return PathBuf::from(exe);
                }
            }
            panic!("cargo build succeeded without reporting an `e-invoice` executable artifact");
        })
        .as_path()
}

fn run_cli(args: &[&str]) -> Output {
    Command::new(e_invoice_bin())
        .args(args)
        .output()
        .expect("execute e-invoice CLI")
}

fn fixture(rel: &str) -> String {
    canonical_fixtures_dir()
        .join(rel)
        .to_string_lossy()
        .into_owned()
}

/// Extracts the embedded XML payload named `expected_filename` from a PDF/A-3b file using `lopdf`.
fn extract_embedded_xml(pdf_bytes: &[u8], expected_filename: &str) -> Vec<u8> {
    let doc = Document::load_mem(pdf_bytes).expect("parse generated PDF with lopdf");
    let catalog_id = doc
        .trailer
        .get(b"Root")
        .expect("trailer /Root")
        .as_reference()
        .expect("/Root ref");
    let catalog = doc.get_dictionary(catalog_id).expect("catalog dict");
    let af_arr = catalog
        .get(b"AF")
        .expect("catalog /AF")
        .as_array()
        .expect("/AF array");
    let filespec_id: ObjectId = af_arr[0].as_reference().expect("/AF[0] ref");
    let filespec = doc.get_dictionary(filespec_id).expect("Filespec dict");
    assert_eq!(
        filespec.get(b"F").expect("/F").as_str().expect("/F str"),
        expected_filename.as_bytes()
    );
    let ef_dict = filespec
        .get(b"EF")
        .expect("/EF")
        .as_dict()
        .expect("/EF dict");
    let stream_id = ef_dict
        .get(b"F")
        .expect("/EF /F")
        .as_reference()
        .expect("ref");
    let stream = match doc.get_object(stream_id).expect("EmbeddedFile") {
        Object::Stream(s) => s,
        other => panic!("expected EmbeddedFile stream, got {other:?}"),
    };
    if stream.is_compressed() {
        stream
            .decompressed_content()
            .expect("decompress embedded XML")
    } else {
        stream.content.clone()
    }
}

fn closed_loopback_url() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral loopback port");
    let addr = listener.local_addr().expect("local addr");
    drop(listener);
    format!("http://{addr}")
}

#[test]
fn cli_compile_passes_live_kosit_and_verapdf_for_facturx_and_xrechnung() {
    let endpoints = OracleEndpoints::from_env();
    let dir = TempDir::new("compile-live");
    let inv = fixture("valid/01_standard_domestic_b2b.json");

    // 1. Factur-X 1.09.2: XML + hybrid PDF/A-3b verified against kosit-facturx & veraPDF
    let fx_xml = dir.path().join("out/facturx.xml");
    let fx_pdf = dir.path().join("out/facturx.pdf");
    let fx_out = run_cli(&[
        "compile",
        "--profile",
        "facturx-1.09.2-en16931",
        "--input",
        &inv,
        "--out-xml",
        &fx_xml.to_string_lossy(),
        "--out-pdf",
        &fx_pdf.to_string_lossy(),
        "--kosit-url",
        &endpoints.kosit_facturx_url,
        "--verify-pdfa",
        "--verapdf-url",
        &endpoints.verapdf_url,
        "--format",
        "json",
    ]);
    assert_eq!(
        fx_out.status.code(),
        Some(0),
        "facturx compile failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&fx_out.stdout),
        String::from_utf8_lossy(&fx_out.stderr)
    );

    let summary: Value = serde_json::from_slice(&fx_out.stdout).expect("compile JSON summary");
    assert_eq!(summary.get("valid").and_then(Value::as_bool), Some(true));
    let reports = summary
        .get("reports")
        .and_then(Value::as_array)
        .expect("reports array");
    assert_eq!(
        reports.len(),
        3,
        "expected tier1, kosit, and verapdf reports"
    );
    let tiers: Vec<&str> = reports
        .iter()
        .filter_map(|r| r.get("tier").and_then(Value::as_str))
        .collect();
    assert_eq!(tiers, vec!["tier1_rust", "tier2_kosit", "pdfa3_verapdf"]);

    let xml_bytes = fs::read(&fx_xml).expect("read facturx.xml");
    let pdf_bytes = fs::read(&fx_pdf).expect("read facturx.pdf");
    assert_eq!(
        extract_embedded_xml(&pdf_bytes, "factur-x.xml"),
        xml_bytes,
        "embedded factur-x.xml must match standalone compiled XML byte-for-byte"
    );

    // 2. XRechnung 3.0.2 CII hybrid PDF verified using VERAPDF_URL env fallback
    let xr_pdf = dir.path().join("out/xrechnung-cii.pdf");
    let xr_cii_out = Command::new(e_invoice_bin())
        .env("VERAPDF_URL", &endpoints.verapdf_url)
        .args([
            "compile",
            "--profile",
            "xrechnung-3.0.2-cii",
            "--input",
            &inv,
            "--out-pdf",
            &xr_pdf.to_string_lossy(),
            "--kosit-url",
            &endpoints.kosit_xrechnung_url,
            "--verify-pdfa",
        ])
        .output()
        .expect("run xrechnung-cii compile");
    assert_eq!(
        xr_cii_out.status.code(),
        Some(0),
        "xrechnung-cii compile failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&xr_cii_out.stdout),
        String::from_utf8_lossy(&xr_cii_out.stderr)
    );
    let xr_pdf_bytes = fs::read(&xr_pdf).expect("read xrechnung-cii.pdf");
    assert!(!extract_embedded_xml(&xr_pdf_bytes, "xrechnung.xml").is_empty());

    // 3. XRechnung 3.0.2 UBL credit note verified against kosit-xrechnung
    let cn = fixture("valid/05_credit_note_381_preceding_ref.json");
    let xr_ubl_xml = dir.path().join("out/credit-note.xml");
    let xr_ubl_out = run_cli(&[
        "compile",
        "--profile",
        "xrechnung-3.0.2-ubl",
        "--input",
        &cn,
        "--out-xml",
        &xr_ubl_xml.to_string_lossy(),
        "--kosit-url",
        &endpoints.kosit_xrechnung_url,
    ]);
    assert_eq!(
        xr_ubl_out.status.code(),
        Some(0),
        "xrechnung-ubl credit note compile failed:\nstderr={}",
        String::from_utf8_lossy(&xr_ubl_out.stderr)
    );
    assert!(xr_ubl_xml.exists());
}

#[test]
fn cli_validate_kosit_url_runs_tier2_directly_and_resolves_json_pointers() {
    let endpoints = OracleEndpoints::from_env();

    // Valid invoice -> exit 0, tier2_kosit
    let valid_inv = fixture("valid/01_standard_domestic_b2b.json");
    let ok = run_cli(&[
        "validate",
        "--profile",
        "xrechnung-3.0.2-ubl",
        "--input",
        &valid_inv,
        "--kosit-url",
        &endpoints.kosit_xrechnung_url,
        "--format",
        "json",
    ]);
    assert_eq!(
        ok.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let ok_report: ValidationReport = serde_json::from_slice(&ok.stdout).expect("parse report");
    assert!(ok_report.is_valid());
    assert_eq!(ok_report.tier, ValidationTier::Tier2Kosit);

    // Negative fixtures (also caught by Tier-1) MUST still run Tier-2 directly on `validate --kosit-url`
    // and return `tier2_kosit` with non-empty `xml_xpath`, exact `json_pointer`, and `hint`.
    for (rel, expected_rule, expected_ptr) in [
        (
            "invalid/compliance/01_br_co_15_tax_inclusive_mismatch.json",
            "BR-CO-15",
            "/totals/tax_inclusive_amount",
        ),
        (
            "invalid/compliance/04_br_de_15_missing_buyer_reference.json",
            "BR-DE-15",
            "/buyer_reference",
        ),
        (
            "invalid/compliance/05_br_de_2_missing_seller_contact.json",
            "BR-DE-2",
            "/seller/contact",
        ),
    ] {
        let inv = fixture(rel);
        let res = run_cli(&[
            "validate",
            "--profile",
            "xrechnung-3.0.2-ubl",
            "--input",
            &inv,
            "--kosit-url",
            &endpoints.kosit_xrechnung_url,
            "--format",
            "json",
        ]);
        assert_eq!(
            res.status.code(),
            Some(2),
            "{rel}: stdout={}, stderr={}",
            String::from_utf8_lossy(&res.stdout),
            String::from_utf8_lossy(&res.stderr)
        );
        let report: ValidationReport = serde_json::from_slice(&res.stdout).expect("parse report");
        assert!(!report.is_valid());
        assert_eq!(report.tier, ValidationTier::Tier2Kosit);
        let diag = report
            .diagnostics
            .iter()
            .find(|d| d.rule_id == expected_rule)
            .unwrap_or_else(|| {
                panic!(
                    "{rel}: expected {expected_rule}, got {:?}",
                    report.diagnostics
                )
            });
        assert_eq!(diag.severity, Severity::Error);
        assert_eq!(diag.source, DiagnosticSource::Kosit);
        assert_eq!(diag.json_pointer.as_deref(), Some(expected_ptr));
        assert!(diag.xml_xpath.as_deref().is_some_and(|xp| !xp.is_empty()));
        assert!(diag.hint.is_some());
    }
}

#[test]
fn cli_compile_short_circuits_on_tier1_and_unreachable_oracles_exit_one() {
    let endpoints = OracleEndpoints::from_env();
    let dir = TempDir::new("compile-errors");

    // On `compile`, Tier-1 runs first and short-circuits before contacting KoSIT (even with a closed port).
    let dead_url = closed_loopback_url();
    let bad_inv = fixture("invalid/compliance/01_br_co_15_tax_inclusive_mismatch.json");
    let out_xml = dir.path().join("no-write/out.xml");
    let comp_bad = run_cli(&[
        "compile",
        "--profile",
        "xrechnung-3.0.2-ubl",
        "--input",
        &bad_inv,
        "--out-xml",
        &out_xml.to_string_lossy(),
        "--kosit-url",
        &dead_url,
        "--format",
        "json",
    ]);
    assert_eq!(comp_bad.status.code(), Some(2));
    assert!(!out_xml.exists());
    let summary: Value = serde_json::from_slice(&comp_bad.stdout).expect("compile json");
    assert_eq!(
        summary.pointer("/reports/0/tier").and_then(Value::as_str),
        Some("tier1_rust")
    );
    assert_eq!(
        summary
            .get("reports")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );

    // Unreachable KoSIT on valid invoice -> exit 1
    let valid_inv = fixture("valid/01_standard_domestic_b2b.json");
    let val_dead = run_cli(&[
        "validate",
        "--profile",
        "xrechnung-3.0.2-ubl",
        "--input",
        &valid_inv,
        "--kosit-url",
        &dead_url,
    ]);
    assert_eq!(val_dead.status.code(), Some(1));

    // Unreachable veraPDF on valid hybrid compile -> exit 1, no PDF written
    let out_pdf = dir.path().join("no-write-pdf/out.pdf");
    let pdf_dead = run_cli(&[
        "compile",
        "--profile",
        "facturx-1.09.2-en16931",
        "--input",
        &valid_inv,
        "--out-pdf",
        &out_pdf.to_string_lossy(),
        "--kosit-url",
        &endpoints.kosit_facturx_url,
        "--verify-pdfa",
        "--verapdf-url",
        &dead_url,
    ]);
    assert_eq!(pdf_dead.status.code(), Some(1));
    assert!(!out_pdf.exists());
}

#[test]
fn cli_compile_and_validate_pass_live_kosit_peppol_and_resolve_json_pointers() {
    let endpoints = OracleEndpoints::from_env();
    let peppol_url = endpoints
        .kosit_peppol_url
        .as_deref()
        .expect("default kosit_peppol_url should be configured");
    let dir = TempDir::new("peppol-live");

    // 1. Compile valid UBL Invoice against live kosit-peppol (:8083)
    let valid_inv = fixture("valid/01_standard_domestic_b2b.json");
    let peppol_xml = dir.path().join("out/peppol-invoice.xml");
    let comp_inv = run_cli(&[
        "compile",
        "--profile",
        "peppol-bis-3.0",
        "--input",
        &valid_inv,
        "--out-xml",
        &peppol_xml.to_string_lossy(),
        "--kosit-url",
        peppol_url,
        "--format",
        "json",
    ]);
    assert_eq!(
        comp_inv.status.code(),
        Some(0),
        "peppol compile failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&comp_inv.stdout),
        String::from_utf8_lossy(&comp_inv.stderr)
    );
    let summary: Value = serde_json::from_slice(&comp_inv.stdout).expect("compile JSON summary");
    assert_eq!(summary.get("valid").and_then(Value::as_bool), Some(true));
    let reports = summary
        .get("reports")
        .and_then(Value::as_array)
        .expect("reports array");
    let tiers: Vec<&str> = reports
        .iter()
        .filter_map(|r| r.get("tier").and_then(Value::as_str))
        .collect();
    assert_eq!(tiers, vec!["tier1_rust", "tier2_kosit"]);
    assert!(peppol_xml.exists());

    // 2. Compile valid UBL CreditNote (381) against live kosit-peppol (:8083)
    let valid_cn = fixture("valid/05_credit_note_381_preceding_ref.json");
    let peppol_cn_xml = dir.path().join("out/peppol-credit-note.xml");
    let comp_cn = run_cli(&[
        "compile",
        "--profile",
        "peppol-bis-3.0",
        "--input",
        &valid_cn,
        "--out-xml",
        &peppol_cn_xml.to_string_lossy(),
        "--kosit-url",
        peppol_url,
    ]);
    assert_eq!(
        comp_cn.status.code(),
        Some(0),
        "peppol credit note compile failed:\nstderr={}",
        String::from_utf8_lossy(&comp_cn.stderr)
    );
    let cn_str = fs::read_to_string(&peppol_cn_xml).expect("read credit note XML");
    assert!(cn_str.contains("<ubl:CreditNote "));

    // 3. Validate valid invoice directly against live kosit-peppol (:8083)
    let val_ok = run_cli(&[
        "validate",
        "--profile",
        "peppol-bis-3.0",
        "--input",
        &valid_inv,
        "--kosit-url",
        peppol_url,
        "--format",
        "json",
    ]);
    assert_eq!(
        val_ok.status.code(),
        Some(0),
        "peppol validate failed:\nstderr={}",
        String::from_utf8_lossy(&val_ok.stderr)
    );
    let ok_report: ValidationReport = serde_json::from_slice(&val_ok.stdout).expect("parse report");
    assert!(ok_report.is_valid());
    assert_eq!(ok_report.tier, ValidationTier::Tier2Kosit);
    assert_eq!(ok_report.warning_count(), 0);

    // 4. Validate negative fixtures directly against live kosit-peppol (:8083) with JSON pointers
    for (rel, expected_rule, expected_ptr) in [
        (
            "invalid/compliance/06_peppol_r010_missing_buyer_eas.json",
            "PEPPOL-EN16931-R010",
            "/buyer/electronic_address",
        ),
        (
            "valid/04_not_subject_to_vat_o.json",
            "DE-R-014",
            "/tax_breakdown/0/rate_percent",
        ),
    ] {
        let inv = fixture(rel);
        let res = run_cli(&[
            "validate",
            "--profile",
            "peppol-bis-3.0",
            "--input",
            &inv,
            "--kosit-url",
            peppol_url,
            "--format",
            "json",
        ]);
        assert_eq!(
            res.status.code(),
            Some(2),
            "{rel}: stdout={}, stderr={}",
            String::from_utf8_lossy(&res.stdout),
            String::from_utf8_lossy(&res.stderr)
        );
        let report: ValidationReport = serde_json::from_slice(&res.stdout).expect("parse report");
        assert!(!report.is_valid());
        assert_eq!(report.tier, ValidationTier::Tier2Kosit);
        let diag = report
            .diagnostics
            .iter()
            .find(|d| d.rule_id == expected_rule)
            .unwrap_or_else(|| {
                panic!(
                    "{rel}: expected {expected_rule}, got {:?}",
                    report.diagnostics
                )
            });
        assert_eq!(diag.severity, Severity::Error);
        assert_eq!(diag.source, DiagnosticSource::Kosit);
        assert_eq!(diag.json_pointer.as_deref(), Some(expected_ptr));
        assert!(diag.xml_xpath.as_deref().is_some_and(|xp| !xp.is_empty()));
        assert!(diag.hint.is_some());
    }

    // 5. Compile short-circuits on Tier-1 for Peppol R010 before contacting KoSIT
    let dead_url = closed_loopback_url();
    let bad_r010 = fixture("invalid/compliance/06_peppol_r010_missing_buyer_eas.json");
    let no_write = dir.path().join("no-write/peppol.xml");
    let comp_bad = run_cli(&[
        "compile",
        "--profile",
        "peppol-bis-3.0",
        "--input",
        &bad_r010,
        "--out-xml",
        &no_write.to_string_lossy(),
        "--kosit-url",
        &dead_url,
        "--format",
        "json",
    ]);
    assert_eq!(comp_bad.status.code(), Some(2));
    assert!(!no_write.exists());
}
