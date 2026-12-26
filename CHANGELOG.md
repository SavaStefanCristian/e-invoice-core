# Changelog

All notable changes to `e-invoice-core` will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- **Inbound Parsing Architecture Specification (`docs/specs/inbound-parsing.md`):** Documented the 3-PR inbound parsing design (crate DAG boundaries, `ParseLimits` and bounded PDF extraction security model, namespace-URI matching, non-silent `ParseWarning` policy, profile detection mapping, and planned PR 2 UBL / PR 3 PDF & CLI contracts).
- **Shared Inbound Parse Contract (`e-invoice-schema`):** Added zero-new-dependency syntax-agnostic inbound parsing types (`ParseLimits`, `ParseLimitKind`, `DetectedProfile`, `ParseWarning`, `ParseWarningKind`, `ParsedInvoice`, `ParseError`, `XmlParser`) and `ProfileRegistry::detect_for_syntax`.
- **Hardened UN/CEFACT CII D16B Inbound Parser (`e-invoice-xml-cii`):** Implemented namespace-aware streaming `CiiParser`, `parse_cii`, and `parse_cii_with_limits` over `quick_xml::NsReader` enforcing `ParseLimits`, strict UTF-8/BOM validation, `<!DOCTYPE`/custom-entity rejection, anti-smuggling duplicate singleton rejection, and structured `ParseWarning` emission for unmapped optional EN 16931 elements, backed by offline fixture round-trip, byte-for-byte idempotency, interoperability, and adversarial security tests.
- **Hardened OASIS UBL 2.1 Inbound Parser (`e-invoice-xml-ubl`):** Implemented namespace-aware streaming `UblParser`, `parse_ubl`, and `parse_ubl_with_limits` over `quick_xml::NsReader` supporting both `Invoice` (`380`/`384`/`389`) and `CreditNote` (`381`) roots with mismatched root/child rejection, `#CODE#text` note splitting, strict `@currencyID` validation across all monetary amounts and order-independent dual-currency `TaxTotal` resolution, full `ParseLimits`/UTF-8/DTD/entity/anti-smuggling parity with `CiiParser`, and offline round-trip, interoperability, and security tests.
- **Bounded Hybrid PDF/A-3b XML Extraction (`e-invoice-pdf`):** Implemented `extract_embedded_xml`, `extract_embedded_xml_with_limits`, `PdfExtractLimits`, `PdfExtractLimitKind`, and `ExtractedXmlAsset` (with `refine_detected_profile`) inside `crates/pdf-renderer` while keeping `lopdf` strictly private; enforces `max_pdf_bytes`, bounded streaming `flate2` `/FlateDecode` decompression (zero unbounded `lopdf::Stream::decompressed_content()` calls across library code), an RAII load-time `/ObjStm` decompression-bomb guard, bounded `/Metadata` XMP inspection (distinguishing `FacturX1092En16931` from standalone `En16931Cii` and rejecting Order-X), cycle-safe `/AF` and `/Names -> /EmbeddedFiles` `/Kids` traversal, and offline adversarial security tests.
- **Inbound CLI Parsing & Validation (`e-invoice-cli`, `compliance-tests`):** Added `e-invoice parse` (`--input-format`, `--out`, `--format json|text`, `--envelope`, `--strict-warnings`, bounded `-` stdin) and extended `e-invoice validate` (auto-detected profile for XML/PDF, direct raw XML posting to `--kosit-url`, non-fatal `ParseWarning` notes on `stderr`) and `e-invoice preview-svg` to accept CII XML, UBL 2.1 XML, and hybrid PDF/A-3b inputs, backed by offline CLI tests and live Docker `compile -> parse -> compile` and inbound `validate --kosit-url` compliance tests.
- **Pinned Live Peppol BIS Billing 3.0.21 KoSIT Oracle (`kosit-peppol`, `:8083`):** Pinned official `itplr-kosit/validator-configuration-bis` `release-3.0.21` (`validation-configuration-bis-3.0.21.zip`, SHA-256 verified) in `compliance/versions.lock` and `compliance/fetch-assets.sh`, and enabled `kosit-peppol` by default in `compliance/docker-compose.yml` alongside `kosit-xrechnung` (`:8081`), `kosit-facturx` (`:8082`), and `verapdf` (`:8084`).
- **Peppol EAS Subset & German Domestic `DE-R-*` Support (`e-invoice-schema`, `e-invoice-tier1`):** Added the pinned 82-code OpenPeppol BIS Billing `3.0.21` EAS subset (`ElectronicAddressScheme::is_peppol_eas`), enforced `PEPPOL-EN16931-CL008` and German domestic `DE-R-014` in `Tier1Validator` for `peppol-bis-3.0`, and mapped `PEPPOL-EN16931-CL008` and `DE-R-001`..`DE-R-028` rules with developer hints in `SourceMap`.
- **Live Peppol Compliance & CLI Test Coverage (`compliance-tests`):** Added `kosit-peppol` (`:8083`) health checks, synthetic Peppol UBL Invoice/CreditNote smoke fixtures, full golden valid/negative `gate3_pipeline` coverage, and end-to-end `e-invoice` CLI tests (`validate` and `compile` with `--profile peppol-bis-3.0 --kosit-url`).

### Changed
- **`OracleEndpoints` Default Routing (`e-invoice-validator-client`):** `OracleEndpoints::local_defaults()` and `OracleEndpoints::from_env()` now default `kosit_peppol_url` to `Some("http://127.0.0.1:8083")` (preserving `OracleError::EndpointNotConfigured` when explicitly set to `None`).
- **Synthetic Golden Fixtures (`fixtures/`):** Updated seller/buyer `electronic_address` entries in `fixtures/valid/01..06.json` and `fixtures/invalid/compliance/01..06.json` from `EM` to Peppol-valid numeric EAS codes (`9930`, `0204`, `0002`, `9947`) so all fixtures validate cleanly across EN 16931, Factur-X, XRechnung, and Peppol BIS 3.0.

### Fixed
- **Peppol KoSIT Scenario Names (`e-invoice-schema`):** Updated `ProfileId::PeppolBis30` (`ProfileSpec`) scenario IDs to match the official KoSIT `scenarios.xml` names (`"Peppol Billing BIS 3 - UBL Invoice"` and `"Peppol Billing BIS 3 - UBL CreditNote"`).

## [0.1.0] - 2026-12-23

Initial open-source release completing Gates 1–5 of `e-invoice-core`.

### Added
- **Canonical EN 16931 Schema & Profile Registry (`e-invoice-schema`):** Strict `schema_version: "1.0"` JSON invoice/credit-note domain model with `rust_decimal` string-encoded money, price, quantity, and rate primitives, pinned CEN EN 16931 `1.3.16` code-list tables, JSON Schema (2020-12) export, and immutable profile registry (`en16931-cii`, `en16931-ubl`, `facturx-1.09.2-en16931`, `xrechnung-3.0.2-cii`, `xrechnung-3.0.2-ubl`, `peppol-bis-3.0`).
- **Pure-Rust Tier-1 Preflight Validator (`e-invoice-tier1`):** Offline structural, code-list, VAT category invariant, exact EN 16931 arithmetic (`BR-CO-10`..`BR-CO-17`), and XRechnung 3.0.2 / Peppol BIS 3.0 overlay checks emitting unified `Diagnostic` reports with RFC 6901 JSON Pointers.
- **Deterministic XML Compilers & Source Maps (`e-invoice-xml-cii`, `e-invoice-xml-ubl`):** UN/CEFACT CII D16B and OASIS UBL 2.1 (`Invoice` / `CreditNote`) compilers with synchronized `XML XPath -> RFC 6901 JSON Pointer` source maps and missing-field rule overrides.
- **Sandboxed Typst PDF/A-3b & SVG Renderer (`e-invoice-pdf`):** Offline `VirtualWorld` Typst renderer with bundled SIL OFL fonts (`Inter`, `IBM Plex Sans`, `Liberation Sans`), structured `LayoutConfig` (`classic-eu`, `modern-minimal`, `compact-b2b`; locales `en`, `de`, `fr`, `nl`, `ro`, `es`), PNG/SVG logo validation, ISO 19005-3 `/AF` + `/EmbeddedFiles` attachment, and safe Factur-X/ZUGFeRD/XRechnung XMP extension schema merging.
- **Local Compliance Oracle Client & Suite (`e-invoice-validator-client`, `compliance-tests`, `compliance/`):** Checksum-pinned Docker Compose oracle setup (`KoSIT Validator 1.6.3`, XRechnung 3.0.2, Factur-X 1.09.2, `veraPDF 1.30.4`), SVRL/JSON report normalizers, and synthetic golden valid/invalid fixtures (`fixtures/`).
- **Standalone CLI (`e-invoice-cli` / `e-invoice`):** Native binary providing `compile`, `validate`, `preview-svg`, `schema`, and `profiles` subcommands with deterministic exit codes (`0` success, `1` operational error, `2` compliance/validation failure).
- **Release Automation:** Tag-triggered GitHub Actions release workflow building, smoke-testing, packaging, and checksum-verifying prebuilt binaries across Linux (`x86_64`, `aarch64`), macOS (`aarch64`), and Windows (`x86_64`).

### Known Scope & Limitations
- Pre-`1.0` (`0.1.0`) release: Rust crate APIs and CLI flags may still evolve before `1.0.0`.
- Outbound compilation and validation only; inbound XML/PDF-to-JSON parsing is out of scope for `v0.1.0`.
- No network transport or clearance integrations (Peppol AS4, PDP, SdI, e-Factura) and no non-EN 16931 national tax schemas (e.g., KSeF).
- Peppol BIS 3.0 is validated via Tier-1 Rust rules and UBL compilation; its optional local KoSIT oracle bundle remains opt-in in `compliance/versions.lock`.

[Unreleased]: https://github.com/SavaStefanCristian/e-invoice-core/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/SavaStefanCristian/e-invoice-core/releases/tag/v0.1.0
