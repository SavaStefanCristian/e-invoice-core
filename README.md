# e-invoice-core

Pure-Rust EU e-invoice compiler, inbound parser, and compliance toolchain targeting EN 16931 (XRechnung, Factur-X / ZUGFeRD, and Peppol BIS) with deterministic CII/UBL XML generation, hardened inbound XML & hybrid PDF/A-3b parsing, and sandboxed PDF/A-3b rendering.

> **Status:** Bidirectional EN 16931 support (`v0.1.0` outbound baseline + inbound CII/UBL/PDF parsing on `main` (unreleased)). All library crates, the standalone `e-invoice` CLI binary, synthetic golden fixtures, and local Docker KoSIT + `veraPDF` compliance tests are implemented. See [`SPEC.md`](SPEC.md), [`docs/specs/inbound-parsing.md`](docs/specs/inbound-parsing.md), and [`CHANGELOG.md`](CHANGELOG.md).

## Roadmap & Acceptance Gates

| Gate | Milestone | Status |
| :--- | :--- | :--- |
| Gate 1 | Canonical EN 16931 JSON schema, `rust_decimal` types, profile registry, and JSON Schema export (`crates/schema`) | Complete |
| Gate 2 | Checksum-pinned local Docker compliance oracles (KoSIT Validator + `veraPDF` REST) and client (`crates/validator-client`) | Complete |
| Gate 3 | Pure-Rust Tier-1 validator (`crates/tier1-validator`), CII D16B & UBL 2.1 compilers (`crates/xml-cii`, `crates/xml-ubl`), and `SourceMap` | Complete |
| Gate 4 | Sandboxed Typst PDF/A-3b & SVG renderer with Factur-X/ZUGFeRD/XRechnung XMP merging (`crates/pdf-renderer`) | Complete |
| Gate 5 | Standalone `e-invoice` CLI (`crates/cli`), offline & Docker-backed end-to-end tests, and `v0.1.0` documentation | Complete |
| Inbound Parsing (Unreleased) | Hardened CII D16B & UBL 2.1 XML parsers, bounded hybrid PDF/A-3b XML extraction, and CLI `parse` / inbound `validate` & `preview-svg` | Complete |

## Supported Profiles (`v0.1.0`)

| Profile ID | XML Syntax | Hybrid PDF/A-3b | Embedded XML |
| :--- | :--- | :--- | :--- |
| `en16931-cii` | CII D16B | Optional | `factur-x.xml` |
| `en16931-ubl` | UBL 2.1 | No | — |
| `facturx-1.09.2-en16931` | CII D16B | Default | `factur-x.xml` |
| `xrechnung-3.0.2-cii` | CII D16B | Optional | `xrechnung.xml` |
| `xrechnung-3.0.2-ubl` | UBL 2.1 | No | — |
| `peppol-bis-3.0` | UBL 2.1 | No | — |

## Installation

### Prebuilt Binaries (GitHub Releases)

Download the archive for your platform together with `SHA256SUMS.txt` from [GitHub Releases](https://github.com/SavaStefanCristian/e-invoice-core/releases):

> **Note:** Prebuilt `v0.1.0` release binaries cover the outbound compilation and validation baseline. Inbound `e-invoice parse` and XML/PDF support on `validate` / `preview-svg` are currently available when building from `main` (ahead of the next release).

| Platform | Target Triple | Archive |
| :--- | :--- | :--- |
| Linux (`x86_64`) | `x86_64-unknown-linux-gnu` | `e-invoice-v0.1.0-x86_64-unknown-linux-gnu.tar.gz` |
| Linux (`arm64`) | `aarch64-unknown-linux-gnu` | `e-invoice-v0.1.0-aarch64-unknown-linux-gnu.tar.gz` |
| macOS (Apple Silicon) | `aarch64-apple-darwin` | `e-invoice-v0.1.0-aarch64-apple-darwin.tar.gz` |
| Windows (`x86_64`) | `x86_64-pc-windows-msvc` | `e-invoice-v0.1.0-x86_64-pc-windows-msvc.zip` |

Verify the checksum before extracting:

```bash
# Linux (example: x86_64)
sha256sum --ignore-missing -c SHA256SUMS.txt
tar -xzf e-invoice-v0.1.0-x86_64-unknown-linux-gnu.tar.gz
./e-invoice-v0.1.0-x86_64-unknown-linux-gnu/e-invoice --version

# macOS (Apple Silicon)
shasum -a 256 --ignore-missing -c SHA256SUMS.txt
tar -xzf e-invoice-v0.1.0-aarch64-apple-darwin.tar.gz
./e-invoice-v0.1.0-aarch64-apple-darwin/e-invoice --version
```

```powershell
# Windows (PowerShell)
Get-FileHash .\e-invoice-v0.1.0-x86_64-pc-windows-msvc.zip -Algorithm SHA256
# Compare the hash against the matching line in SHA256SUMS.txt, then extract:
Expand-Archive .\e-invoice-v0.1.0-x86_64-pc-windows-msvc.zip -DestinationPath .
.\e-invoice-v0.1.0-x86_64-pc-windows-msvc\e-invoice.exe --version
```

### Build from Source

Requires the Rust toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml) (installed automatically by `rustup`):

```bash
# Build the release CLI binary
cargo build --release --locked -p e-invoice-cli --bin e-invoice
./target/release/e-invoice --version

# Or install directly into ~/.cargo/bin
cargo install --locked --path crates/cli
```

## CLI Usage (`e-invoice`)

All default `parse`, `validate`, `preview-svg`, and `compile` commands run **100% offline** with zero JVM or Docker calls. Local KoSIT and `veraPDF` oracle checks are strictly opt-in behind `--kosit-url` and `--verify-pdfa`. Parent directories for `--out`, `--out-xml`, `--out-pdf`, and `schema --out` are created automatically (`out/` is gitignored).

```bash
# List registered profiles
cargo run -p e-invoice-cli -- profiles

# Export canonical Invoice or LayoutConfig JSON Schema
cargo run -p e-invoice-cli -- schema --target invoice --out out/invoice.schema.json
cargo run -p e-invoice-cli -- schema --target layout --out out/layout.schema.json

# Offline Tier-1 validation (JSON by default, or concise text)
cargo run -p e-invoice-cli -- validate \
  --profile xrechnung-3.0.2-ubl \
  --input fixtures/valid/01_standard_domestic_b2b.json \
  --format text

# Compile deterministic Factur-X CII XML + hybrid PDF/A-3b
cargo run -p e-invoice-cli -- compile \
  --profile facturx-1.09.2-en16931 \
  --input fixtures/valid/01_standard_domestic_b2b.json \
  --out-xml out/invoice.xml \
  --out-pdf out/invoice.pdf

# Compile deterministic UBL XML to stdout (reading JSON from stdin with `-`)
cargo run -p e-invoice-cli -- compile \
  --profile xrechnung-3.0.2-ubl \
  --input - \
  --out-xml - < fixtures/valid/01_standard_domestic_b2b.json > out/xrechnung.xml

# Parse inbound CII XML, UBL 2.1 XML, or hybrid Factur-X/ZUGFeRD PDF/A-3b into canonical JSON
cargo run -p e-invoice-cli -- parse \
  --input out/invoice.pdf \
  --out out/parsed.json

# Parse with full ParsedInvoice envelope (`invoice`, `detected_profile`, `warnings`), reading from stdin
cargo run -p e-invoice-cli -- parse \
  --input - \
  --envelope < out/xrechnung.xml

# Validate inbound XML or hybrid PDF directly (profile auto-detected; pass `--profile` to override)
cargo run -p e-invoice-cli -- validate \
  --input out/invoice.pdf \
  --format text

# Render deterministic per-page SVG previews directly from JSON, XML, or hybrid PDF
cargo run -p e-invoice-cli -- preview-svg \
  --input out/invoice.pdf \
  --out-dir out/preview
```

### Optional Local Oracle Verification (Docker)

After starting the four pinned local oracle containers with `just oracle-up` (`kosit-xrechnung` `:8081`, `kosit-facturx` `:8082`, `kosit-peppol` `:8083`, and `verapdf` `:8084`):

```bash
# Tier-2 KoSIT validation for XRechnung 3.0.2 (resolves SVRL XPaths back to RFC 6901 JSON Pointers)
cargo run -p e-invoice-cli -- validate \
  --profile xrechnung-3.0.2-ubl \
  --input fixtures/valid/01_standard_domestic_b2b.json \
  --kosit-url http://127.0.0.1:8081

# Tier-2 KoSIT validation directly on an inbound Factur-X PDF/A-3b (profile auto-detected)
cargo run -p e-invoice-cli -- validate \
  --input out/invoice.pdf \
  --kosit-url http://127.0.0.1:8082

# Tier-2 KoSIT validation for Peppol BIS Billing 3.0 against kosit-peppol (:8083)
cargo run -p e-invoice-cli -- validate \
  --profile peppol-bis-3.0 \
  --input fixtures/valid/01_standard_domestic_b2b.json \
  --kosit-url http://127.0.0.1:8083

# Compile with explicit KoSIT XML check and veraPDF PDF/A-3b check
cargo run -p e-invoice-cli -- compile \
  --profile facturx-1.09.2-en16931 \
  --input fixtures/valid/01_standard_domestic_b2b.json \
  --out-pdf out/verified.pdf \
  --kosit-url http://127.0.0.1:8082 \
  --verify-pdfa
```

*(Pass `--verapdf-url <URL>` alongside `--verify-pdfa` to override `VERAPDF_URL` / `http://127.0.0.1:8084`.)*

### Exit Codes

* `0` — Success (compiled/parsed cleanly, invoice valid, or `--help` / `--version`).
* `1` — Operational, CLI usage, I/O, malformed/schema-invalid JSON, XML/PDF parse/security-limit, unsupported asset, or oracle connectivity error.
* `2` — Compliance/validation failure or `parse --strict-warnings` rejection (structured diagnostics emitted; `compile`/`parse` write no output files).

## Workspace Layout

* `crates/schema` — Canonical EN 16931 JSON schema, fixed-point decimal types, versioned profile registry, and shared inbound parse contract
* `crates/tier1-validator` — Pure-Rust Tier-1 structural, arithmetic, and profile validator
* `crates/xml-cii` — UN/CEFACT CII D16B compiler (with source maps) and hardened namespace-aware inbound parser
* `crates/xml-ubl` — OASIS UBL 2.1 Invoice/CreditNote compiler (with source maps) and hardened namespace-aware inbound parser
* `crates/pdf-renderer` — Sandboxed Typst PDF/A-3b and SVG renderer, Factur-X XMP merger, and bounded hybrid PDF XML extractor
* `crates/validator-client` — Client for KoSIT Validator and `veraPDF` REST oracles
* `crates/cli` — Standalone `e-invoice` CLI binary (`compile`, `parse`, `validate`, `preview-svg`, `schema`, `profiles`)
* `crates/compliance-tests` — Docker-backed integration tests against official compliance oracles

## Prerequisites

* Rust toolchain (pinned via `rust-toolchain.toml`, installed automatically by `rustup`)
* `just` and `cargo-deny` (`cargo install --locked just cargo-deny`)
* Docker with Compose v2 (for local KoSIT and `veraPDF` compliance oracles)

## Local Verification

```bash
just check            # Formatting, Clippy, unit/CLI tests (offline), and rustdoc
just deny             # RustSec advisories, license allowlist, and dependency bans
just test-compliance  # Fetch pinned compliance bundles, start oracles, run integration tests
just ci               # Full locked CI gate (mirrors .github/workflows/ci.yml)
```

## License

Licensed under the [Apache License, Version 2.0](LICENSE) (`Apache-2.0`).

> **Disclaimer:** This software is provided "as is" under the Apache License, Version 2.0 (`Apache-2.0`), without warranty of any kind, express or implied.  
> It is a technical e-invoicing compilation and validation tool, not legal or tax advice, and does not guarantee regulatory or tax compliance in any jurisdiction.
