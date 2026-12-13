# e-invoice-core

High-assurance, pure-Rust EU e-invoice compiler and compliance toolchain targeting EN 16931 (XRechnung, Factur-X / ZUGFeRD, and Peppol BIS) with deterministic CII/UBL XML generation and sandboxed PDF/A-3b rendering.

> **Status:** Early bootstrap. Workspace layout, CI, license/security policies, and local Docker compliance oracles are verified; crate implementation starts at Gate 1. See [`SPEC.md`](SPEC.md) for the full architecture and specification.

## Workspace Layout

* `crates/schema` — Canonical EN 16931 JSON schema, fixed-point decimal types, and versioned profile registry
* `crates/tier1-validator` — Pure-Rust Tier-1 structural, arithmetic, and profile validator
* `crates/xml-cii` — UN/CEFACT CII D16B compiler with XPath-to-JSON-Pointer source maps
* `crates/xml-ubl` — OASIS UBL 2.1 Invoice/CreditNote compiler with source maps
* `crates/pdf-renderer` — Sandboxed Typst PDF/A-3b and SVG renderer with Factur-X XMP merging
* `crates/validator-client` — Client for KoSIT Validator and veraPDF REST oracles
* `crates/cli` — Standalone `e-invoice` CLI binary
* `crates/compliance-tests` — Docker-backed integration tests against official compliance oracles

## Prerequisites

* Rust toolchain (pinned via `rust-toolchain.toml`, installed automatically by `rustup`)
* `just` and `cargo-deny` (`cargo install --locked just cargo-deny`)
* Docker with Compose v2 (for local KoSIT and veraPDF compliance oracles)

## Local Verification

```bash
just check            # Formatting, Clippy, unit tests, and rustdoc
just deny             # RustSec advisories, license allowlist, and dependency bans
just test-compliance  # Fetch pinned compliance bundles, start oracles, run integration tests
```

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
