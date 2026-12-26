# e-invoice-core — Agent Operating Rules

Open-source, pure-Rust EU e-invoice compiler and PDF/A-3b generator (EN 16931 / Factur-X / ZUGFeRD / XRechnung / Peppol BIS 3.0) with a local Docker compliance oracle.

## Repository Scope & Boundary
- **Open-Source Core Only:** Strictly stateless compilation, Tier-1 Rust validation, Typst PDF/SVG rendering, PDF/A-3b XMP packaging, the KoSIT/veraPDF client, and the CLI.
- **Hard Exclusion:** Never add SaaS control-plane features here (no SaaS auth, billing, multi-tenancy, PostgreSQL, S3/R2 storage, or web UIs). Those belong exclusively in the private `e-invoice-cloud` repository.
- **Primary Specs:** Read `@SPEC.md` and `@docs/specs/inbound-parsing.md` before designing or modifying schemas, compilers, inbound parsers, source maps, or PDF/A-3 pipelines.

## Workspace Layout
- `crates/schema/` — Canonical EN 16931 JSON schema, `rust_decimal` money types, versioned profile registry.
- `crates/tier1-validator/` — Pure Rust preflight validator (structure, cardinalities, EN 16931 arithmetic).
- `crates/xml-cii/` & `crates/xml-ubl/` — Deterministic XML emitters, hardened namespace-aware inbound parsers, and XPath-to-JSON-Pointer source maps.
- `crates/pdf-renderer/` — Sandboxed `PdfRenderer` trait (Typst + PDF/A-3b attachment & XMP merger) and bounded hybrid PDF XML extraction.
- `crates/validator-client/` — HTTP/CLI client for local KoSIT Validator & `veraPDF` oracle + SVRL normalizer.
- `crates/compliance-tests/` — Integration test suite executed against the local Docker compliance oracle.
- `crates/cli/` — Standalone native binary (`compile`, `parse`, `validate`, `preview-svg`, `schema`, `profiles`).
- `compliance/` — Version lockfile (`versions.lock`), checksum-pinned fetch scripts, and Docker Compose oracle.
- `fixtures/` — Synthetic golden valid and invalid invoice fixtures per profile.

## Workflow Discipline
1. **Plan First:** Before any multi-file or schema change, read the relevant section of `@SPEC.md` and affected crates, outline a brief plan, then implement.
2. **Test Every Change:** Add unit tests covering happy paths, boundary conditions, rounding edge cases, and failure modes. Every bug fix requires a regression test that fails before the fix and passes after.
3. **Git & `.gitignore` Hygiene:** Immediately update `.gitignore` whenever introducing new caches, build outputs, temporary rendered PDFs/XMLs, logs, or downloaded compliance artifacts. Never commit secrets, real invoice PII, or untracked downloads. Keep `.agents/` and `Cargo.lock` committed.
4. **Never Weaken Verification:** Never delete, skip (`#[ignore]`), relax, or mutate a failing compliance fixture, Schematron check, or `veraPDF` assertion to make tests pass. Fix the underlying compiler bug.

## Legal Compliance & Regulatory Ground Truth
- **Local Oracle Over Web Search:** Never use web search or model memory to verify EU tax or EN 16931 rules during normal coding. The sole authority is the locally pinned ruleset in `compliance/versions.lock` executed via `just test-compliance`.
- **Inspect Pin First:** When compliance fails, read the local SVRL output and pinned Schematron/XSD files directly rather than guessing.
- **Ruleset Upgrades:** Only consult upstream KoSIT, FeRD, or Peppol releases when explicitly running `/upgrade-compliance-rulesets`.

## Non-Negotiable Engineering Invariants
- **No Panics in Library Code:** Never use `.unwrap()`, `.expect()`, or `panic!()` in non-test library code (`crates/*`). Return structured `thiserror` error enums.
- **Exact Money Math:** Use `rust_decimal::Decimal` with explicit rounding for all monetary, quantity, and VAT calculations. Never use `f32` or `f64` for financial data.
- **No Silent Tax Inference:** Never auto-resolve VAT categories, exemption codes, or legal exemption text from VAT IDs. Require explicit input fields and reject invalid combinations clearly.
- **Deterministic Source Maps:** Every XML emitter change must keep the `XML XPath <-> Canonical JSON Pointer` map synchronized so KoSIT errors resolve back to developer JSON paths.
- **Hardened Inbound Parsing:** Match inbound XML strictly by `(namespace_uri, local_name)` via `quick_xml::NsReader`, enforce `ParseLimits`, reject `<!DOCTYPE`/`<!ENTITY` and non-UTF-8 encodings, emit structured `ParseWarning` entries for unmapped optional elements, and reject malformed fields or duplicate financial singletons with typed `ParseError`.
- **Sandboxed Rendering:** Isolate all `typst` crate calls inside `crates/pdf-renderer` with pinned fonts, timeouts, zero filesystem access, and disabled `@preview` network downloads.
- **XMP Merge Safety:** Merge Factur-X/ZUGFeRD `<rdf:li>` entries into Typst's existing `pdfaExtension:schemas` `rdf:Bag`. Never append a duplicate `pdfaExtension:schemas` block.
- **No `veraPDF` on Synchronous Compile:** Restrict `veraPDF` to `crates/compliance-tests/`, CI, template verification, and explicit strict/audit flags.

## Mandatory Verification Commands (Mirrors GitHub Actions CI)
Run via `just` (identical to `.github/workflows/ci.yml`):
- **Fast loop (after every code edit):** `just check`
- **Compliance gate (before completing any schema/XML/PDF task):** `just test-compliance`
- **Dependency & license audit (after editing `Cargo.toml`):** `just deny`
