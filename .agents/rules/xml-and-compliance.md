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
