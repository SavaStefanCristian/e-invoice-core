//! Helper constants and utilities for Docker-backed KoSIT and `veraPDF` compliance integration tests.

use std::fs;
use std::path::{Path, PathBuf};

pub use e_invoice_validator_client::{
    DEFAULT_KOSIT_FACTURX_URL, DEFAULT_KOSIT_PEPPOL_URL, DEFAULT_KOSIT_XRECHNUNG_URL,
    DEFAULT_VERAPDF_URL, OracleClient, OracleEndpoints,
};

/// Returns the path to the synthetic XML smoke fixtures directory inside `crates/compliance-tests/fixtures`.
#[must_use]
pub fn xml_fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

/// Reads a synthetic XML smoke fixture by filename under `crates/compliance-tests/fixtures/`.
pub fn read_xml_fixture(filename: &str) -> Result<String, std::io::Error> {
    fs::read_to_string(xml_fixtures_dir().join(filename))
}

/// Returns the path to the workspace-root canonical JSON `fixtures/` directory.
#[must_use]
pub fn canonical_fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
}

/// Reads a raw canonical JSON fixture relative to workspace-root `fixtures/`.
pub fn read_canonical_fixture_raw(rel_path: &str) -> Result<String, std::io::Error> {
    fs::read_to_string(canonical_fixtures_dir().join(rel_path))
}

/// Constructs a byte-exact minimal syntactically valid PDF 1.4 document (intentionally non-PDF/A-3b)
/// for deterministic `veraPDF` REST smoke testing.
#[must_use]
pub fn minimal_non_pdfa_pdf_bytes() -> Vec<u8> {
    let header = b"%PDF-1.4\n";
    let objects: [&[u8]; 3] = [
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>\nendobj\n",
    ];

    let mut out = Vec::with_capacity(512);
    out.extend_from_slice(header);

    let mut offsets = Vec::with_capacity(objects.len());
    for obj in objects {
        offsets.push(out.len());
        out.extend_from_slice(obj);
    }

    let xref_offset = out.len();
    out.extend_from_slice(b"xref\n0 4\n0000000000 65535 f \n");
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n").as_bytes(),
    );
    out
}
