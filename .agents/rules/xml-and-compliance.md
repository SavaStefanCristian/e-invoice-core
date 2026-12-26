---
trigger: glob
globs: "**/crates/schema/**, **/crates/xml-cii/**, **/crates/xml-ubl/**, **/crates/tier1-validator/**, **/crates/validator-client/**, **/crates/compliance-tests/**, **/fixtures/**"
description: "EN 16931 schema, CII/UBL serialization, Tier-1 arithmetic validation, and XPath-to-JSON source-map rules."
---

# XML Compilation & EN 16931 Compliance Rules

1. **Semantic Fidelity:** Document every field in `crates/schema` with its exact EN 16931 Business Term (`BT-*`) or Business Group (`BG-*`) identifier.
2. **Profile Isolation:** Never hardcode country-specific CIUS requirements (e.g., XRechnung mandatory `BT-10`/`BG-6` or French `BR-FR` rules) into the base EN 16931 schema struct. Enforce them via the Versioned Profile Registry.
3. **Exact Arithmetic & Rounding:**
   - Implement EN 16931 calculation rules (`BR-CO-10` through `BR-CO-17`) in `crates/tier1-validator` using `rust_decimal::Decimal`.
   - Test boundary cases explicitly: zero-rate VAT, negative line items, credit notes (`TypeCode 381`), document-level allowances/charges, multi-rate VAT breakdowns, and half-cent rounding (`0.005`).
4. **XML Serialization Hygiene:**
   - Emit UTF-8 without BOM, an explicit XML declaration (`<?xml version="1.0" encoding="UTF-8"?>`), explicit namespace prefixes, and deterministic element ordering matching the profile's pinned UN/CEFACT CII or OASIS UBL 2.1 XSD.
   - Never emit empty optional XML elements that violate EN 16931 non-empty string constraints.
5. **Source-Map Parity:**
   - Every emitted leaf/group node capable of triggering a Schematron rule must register its RFC 6901 JSON Pointer (e.g., `/totals/payable_amount`) alongside its generated XML XPath.
   - When adding a new XML mapping or profile rule, add a negative test in `crates/compliance-tests/` verifying that the KoSIT SVRL failure resolves back to the exact JSON Pointer with an actionable hint.
6. **Zero-JVM Tier-1 Guarantee:** `crates/tier1-validator` must have zero JVM, Docker, or network dependencies so the open-source crates and CLI run standalone.

## Inbound XML Parsing & Untrusted Input Security

7. **Namespace-URI Matching Only:** Inbound parsers (`crates/xml-cii`, `crates/xml-ubl`) must use `quick_xml::NsReader` and match strictly on `(namespace_uri, local_name)`. Never match on hardcoded XML prefixes (`rsm:`, `ram:`, `udt:`, `qdt:`, `ubl:`, `cac:`, `cbc:`).
8. **Hardened Resource Limits & DTD/XXE Blocking:** Every inbound parser must enforce `ParseLimits` (`max_bytes`, `max_depth`, `max_events`, `max_text_len`, `max_lines` — including `0` bounds without integer underflow and inside skipped subtrees), validate strict UTF-8 (allowing an optional UTF-8 BOM while rejecting UTF-16/UTF-32 BOMs and non-UTF-8 XML declarations), and immediately reject `<!DOCTYPE` and non-built-in `&entity;` references in both element text and attributes.
9. **Non-Silent Unmapped Policy & Anti-Smuggling:** Valid optional EN 16931 elements not modeled in canonical `Invoice v1.0` must emit structured `ParseWarning` entries with normalized XPaths (one warning per skipped subtree) rather than being silently ignored. Duplicate critical financial/identity singletons must fail with typed `ParseError::InvalidValue` to prevent parser-differential smuggling.
10. **Exact Decimal & Zero-Inference Parsing:** Parse all monetary, quantity, price, and rate values strictly via `crates/schema`'s canonical `rust_decimal` types (`from_str` after trimming surrounding XML whitespace; zero floats, zero silent normalization, zero silent VAT category/rate inference).
