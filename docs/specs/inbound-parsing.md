# Technical Specification — Inbound E-Invoice Parsing

**Status:** Implemented across all 3 PRs on `main` (unreleased)  
**Baseline:** Extends [`SPEC.md`](../../SPEC.md) (`v1.0` outbound baseline) without modifying canonical `Invoice` (`v1.0`) JSON semantics  
**License:** Apache-2.0

---

## 1. Overview & 3-PR Delivery Roadmap

Inbound parsing converts untrusted EU e-invoice XML documents (UN/CEFACT CII D16B and OASIS UBL 2.1 `Invoice`/`CreditNote`) and Factur-X / ZUGFeRD / XRechnung hybrid PDF/A-3b files into the canonical EN 16931 [`Invoice`](../../crates/schema/src/invoice.rs) (`v1.0`) model, paired with detected profile metadata and structured non-fatal warnings.

| PR | Scope | Crates Touched |
| :--- | :--- | :--- |
| **PR 1** | Inbound specification (`docs/specs/inbound-parsing.md`), shared zero-new-dependency parse contract & resource limits (`ParseLimits`, `ParseWarning`, `DetectedProfile`, `ParsedInvoice`, `ParseError`, `XmlParser`), and hardened UN/CEFACT CII D16B inbound parser (`CiiParser`) with offline round-trip & security tests. | `crates/schema`, `crates/xml-cii` |
| **PR 2** | Hardened OASIS UBL 2.1 `Invoice` (`380`/`384`/`389`) and `CreditNote` (`381`) inbound parser (`UblParser`) implementing `XmlParser`, with full fixture round-trip, interoperability, and security tests. | `crates/xml-ubl` |
| **PR 3** | Bounded Factur-X / ZUGFeRD / XRechnung PDF XML extraction (`extract_embedded_xml` inside `crates/pdf-renderer`, keeping `lopdf` private), `e-invoice` CLI integration (`parse`, XML/PDF inputs for `validate` and `preview-svg`), live Docker compliance round-trip tests, and `README.md` CLI documentation. | `crates/pdf-renderer`, `crates/cli`, `crates/compliance-tests`, `README.md` |

### Non-Goals
- **No SaaS / Storage / Network Ingestion:** Strictly stateless byte-slice parsing; zero filesystem reads, zero HTTP calls, zero database/object-storage dependencies.
- **No Silent Tax or Business-Rule Repair:** Parsers decode XML faithfully into `Invoice` without inventing missing totals, guessing VAT rates, or mutating Category `O` rates. Compliance verification remains the explicit responsibility of `crates/tier1-validator` and `crates/validator-client`.
- **No Breaking Changes to Canonical `Invoice v1.0`:** Valid optional EN 16931 elements not yet modeled in `Invoice v1.0` emit structured `ParseWarning` entries rather than silently disappearing or altering the frozen v1.0 JSON schema.

---

## 2. Crate Ownership & Strict DAG Boundaries

Inbound parsing preserves the workspace's strict directed acyclic graph (DAG) with zero circular dependencies and zero new external crate dependencies in PR 1 and PR 2:

```text
crates/schema                (canonical Invoice v1.0, ProfileRegistry, ParseLimits, ParseWarning,
  │                           DetectedProfile, ParsedInvoice, ParseError, XmlParser)
  ├── crates/tier1-validator (unchanged: validates parsed Invoice against any ProfileSpec)
  ├── crates/xml-cii         (PR 1: CiiCompiler + CiiParser via quick_xml::NsReader)
  ├── crates/xml-ubl         (PR 2: UblCompiler + UblParser via quick_xml::NsReader)
  ├── crates/pdf-renderer    (PR 3: PdfRenderer + bounded extract_embedded_xml; lopdf stays private)
  └── crates/validator-client(unchanged: optional KoSIT / veraPDF verification)
        ├── crates/cli               (PR 3: `parse` + XML/PDF inputs on `validate`/`preview-svg`)
        └── crates/compliance-tests  (PR 3: live Docker oracle round-trip & hybrid PDF tests)
```

### Encapsulation Invariants
- **`quick-xml` (`>= 0.41`)** is used for streaming namespace-aware XML parsing inside `crates/xml-cii` and `crates/xml-ubl`; no `quick-xml` types leak into public APIs.
- **`lopdf` (`>= 0.42`)** remains strictly private to `crates/pdf-renderer`; callers extract embedded XML solely via `crates/pdf-renderer`'s public extraction API.
- **Zero Panics & Zero Floats:** Library code forbids `.unwrap()`, `.expect()`, `panic!()`, and `f32`/`f64` for financial data.
- **Deterministic Output:** Zero `HashMap`/`HashSet` iteration order leakage; warnings and collections preserve deterministic document order (`Vec` / `BTreeMap`).

---

## 3. Security Threat Model & Resource Limits

Inbound invoices come from untrusted third-party suppliers and must be treated as adversarial input.

### 3.1 XML Resource Bounds (`ParseLimits`, `crates/schema`)

Every `XmlParser::parse_with_limits` call enforces the following hard bounds before or during streaming:

| Field | Default Constant | Default Value | Mitigated Threat |
| :--- | :--- | :--- | :--- |
| `max_bytes` | `DEFAULT_MAX_XML_BYTES` | `10 MiB` (`10 * 1024 * 1024`) | Memory exhaustion via oversized payloads |
| `max_depth` | `DEFAULT_MAX_XML_DEPTH` | `64` | Stack / path-buffer exhaustion via deeply nested tags |
| `max_events` | `DEFAULT_MAX_XML_EVENTS` | `500_000` | CPU / event-flood DoS (comments, PIs, empty tags) |
| `max_text_len` | `DEFAULT_MAX_TEXT_NODE_BYTES` | `64 KiB` (`65_536`) | Single-node text/CDATA/entity-chunk memory blowup |
| `max_lines` | `DEFAULT_MAX_INVOICE_LINES` | `10_000` | Line-item (`BG-25`) `Vec` amplification DoS |

- Custom tight limits (including `0`) MUST return `ParseError::LimitExceeded { limit, actual, max }` cleanly without integer underflow.
- All limits are enforced **even inside skipped unmapped subtrees**, preventing attackers from hiding deep nesting or event floods inside unrecognized elements.

### 3.2 Encoding, DTD/XXE, Entity, and Smuggling Defenses

1. **Strict UTF-8 & Optional UTF-8 BOM:**
   - Reject UTF-16 (`FE FF`, `FF FE`) and UTF-32 (`00 00 FE FF`, `FF FE 00 00`) BOMs with `ParseError::UnsupportedEncoding`.
   - Strip an optional leading UTF-8 BOM (`EF BB BF`) if present.
   - Validate the remaining bytes as strict UTF-8 (`ParseError::InvalidUtf8`).
   - If `<?xml ...?>` declares `encoding="..."`, require case-insensitive `"UTF-8"` (`ParseError::UnsupportedEncoding` otherwise); if `version="..."` is present, require `"1.0"` (`ParseError::MalformedXml` otherwise).
2. **DTD / XXE / Billion Laughs Blocking:**
   - Immediately reject any `<!DOCTYPE` event (`Event::DocType`) with `ParseError::ForbiddenDtd`.
   - Never expand custom `<!ENTITY` definitions. Decode `Event::GeneralRef` strictly for numeric character references (`&#...;`, `&#x...;`) and the 5 XML 1.0 predefined entities (`lt`, `gt`, `amp`, `apos`, `quot`); reject any other entity reference in text nodes **or** attribute values with `ParseError::ForbiddenEntity { name }`.
3. **Entity-Safe Text Accumulation:**
   - Global `quick_xml` text trimming MUST remain disabled so whitespace adjacent to entity references (e.g., `"A &amp; B"`) is preserved verbatim across split `Text`/`GeneralRef`/`CData` events. Trimming is applied once to the fully assembled text buffer after the closing tag.
4. **Anti-Smuggling Duplicate Singleton Rejection:**
   - Critical identity, currency, date, tax, and monetary singleton elements (e.g., `ExchangedDocument/ID`, `InvoiceCurrencyCode`, `DuePayableAmount`, `LineTotalAmount`) MUST reject duplicate occurrences with `ParseError::InvalidValue` rather than silently adopting first-wins or last-wins semantics (preventing parser-differential attacks against downstream KoSIT Schematron validation).
   - Legitimately repeatable EN 16931 blocks whose canonical `Invoice v1.0` model is singular (e.g., a second `SpecifiedTradeSettlementPaymentMeans`, `SpecifiedTradePaymentTerms`, or `DefinedTradeContact`) preserve the first occurrence and emit `ParseWarningKind::RepeatedElementIgnored`.
5. **Trailing Garbage Rejection:**
   - Only whitespace, comments, and processing instructions are permitted before the root element and after the root closing tag. A second root element or trailing non-whitespace text returns `ParseError::MalformedXml`.

### 3.3 Bounded PDF Extraction Security (PR 3, `crates/pdf-renderer`)

Extracting embedded XML from untrusted PDFs introduces PDF-specific DoS vectors (especially `FlateDecode` decompression bombs):

```rust
pub struct PdfExtractLimits {
    pub max_pdf_bytes: usize,              // Default: 25 MiB
    pub max_decompressed_xml_bytes: usize, // Default: 10 MiB (matches DEFAULT_MAX_XML_BYTES)
    pub max_embedded_files: usize,         // Default: 64
}
```

- Reject raw PDFs exceeding `max_pdf_bytes` before invoking `lopdf::Document::load_mem`.
- **Never** call unbounded `Stream::decompressed_content()` on untrusted embedded file streams. Decompress `/FlateDecode` streams incrementally using a bounded reader capped at `max_decompressed_xml_bytes + 1` bytes, aborting immediately with a typed decompression-limit error if the cap is exceeded.
- Inspect the PDF catalog `/AF` array and `/Names -> /EmbeddedFiles` name tree (plus optional XMP `fx:DocumentFileName`), matching canonical Factur-X / ZUGFeRD / XRechnung XML filenames (`factur-x.xml`, `zugferd-invoice.xml`, `xrechnung.xml`, or XMP-declared filename) and validating `/Subtype /text#2Fxml` or XML content before passing extracted bytes to `CiiParser`.

---

## 4. Namespace-URI Matching Rule

Real-world supplier invoices frequently rename XML prefixes (`ns0:`, `a:`, `cii:`, `inv:`) or use default namespaces (`xmlns="..."`). Both `CiiParser` (PR 1) and `UblParser` (PR 2) MUST use `quick_xml::NsReader` and dispatch strictly on `(namespace_uri, local_name)`. Hardcoded prefix string checks are forbidden.

- **Undeclared prefixes (`ResolveResult::Unknown`):** Rejected immediately with `ParseError::MalformedXml`.
- **Attributes:** Standard CII and UBL attributes (`format`, `unitCode`, `schemeID`, `currencyID`, `listID`) are unqualified (`ResolveResult::Unbound`). `xmlns` and `xmlns:*` declarations are ignored during attribute collection.

### Pinned Namespace URIs

| Syntax | Canonical Alias | Exact Namespace URI |
| :--- | :--- | :--- |
| CII D16B | `rsm` | `urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100` |
| CII D16B | `ram` | `urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100` |
| CII D16B | `qdt` | `urn:un:unece:uncefact:data:standard:QualifiedDataType:100` |
| CII D16B | `udt` | `urn:un:unece:uncefact:data:standard:UnqualifiedDataType:100` |
| UBL 2.1 | `ubl` (Invoice) | `urn:oasis:names:specification:ubl:schema:xsd:Invoice-2` |
| UBL 2.1 | `ubl` (CreditNote) | `urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2` |
| UBL 2.1 | `cac` | `urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2` |
| UBL 2.1 | `cbc` | `urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2` |

---

## 5. Non-Silent Unmapped Element Policy & Error Contract

- **Unknown / Unmodeled Valid Elements -> `ParseWarning`:**
  When a valid optional EN 16931 or extension element not modeled in `Invoice v1.0` is encountered (e.g., CII `ram:SpecifiedProcuringProject` `BT-11`, `ram:BuyerAssignedID` `BT-156`, `ram:LineThree` `BT-162`/`BT-163`, `ram:PayeeTradeParty` `BG-10`, `ram:ShipToTradeParty` `BG-13`, `ram:AdditionalReferencedDocument` `BG-24`, `ram:GrossPriceProductTradePrice` `BT-148`, `BuyerTradeParty/SpecifiedLegalOrganization/TradingBusinessName` `BT-45`), the parser emits **one** `ParseWarning` (`ParseWarningKind::UnmappedElement`) containing:
  - `xml_xpath`: canonical normalized local-name XPath (e.g., `/CrossIndustryInvoice[1]/SupplyChainTradeTransaction[1]/ApplicableHeaderTradeAgreement[1]/SpecifiedProcuringProject[1]`)
  - `namespace_uri`: bound XML namespace URI if present
  - `message`: concise description with EN 16931 `BT-*`/`BG-*` context where known
  and safely skips the element's descendants while continuing to enforce `ParseLimits`, DTD, and entity checks.
- **Unmodeled Attributes -> `ParseWarningKind::UnmappedAttribute`** (e.g., an unrecognized `SpecifiedTaxRegistration/ID/@schemeID` outside `VA`/`FC`).
- **Repeatable Non-Critical Blocks -> `ParseWarningKind::RepeatedElementIgnored`** (keeps first entry, warns on subsequent entries).
- **Malformed Modeled Values / Missing Required Fields -> `ParseError`:**
  Invalid decimals, unsupported date formats or calendar dates, invalid code-list values, missing mandatory fields (`BT-1`, `BT-2`, `BT-3`, `BT-5`, `BT-24`, `BG-4`, `BG-7`, `BG-22`, `BG-23`, `BG-25`, `@currencyID` on `TaxTotalAmount`, etc.), and duplicate critical singletons fail fast with typed `ParseError` variants carrying `field` and `xml_xpath`.
- **Canonical Decimal Fidelity:**
  After trimming surrounding XML whitespace, decimal values are parsed strictly via `Money::from_str`, `UnitPrice::from_str`, `Quantity::from_str`, and `Rate::from_str` (`Decimal::from_str_exact`), preserving exact caller scale and rejecting non-canonical lexical forms (`+10.00`, `05.00`, `.5`, `-0.00`, scientific notation, or `Money` scale > 2).

---

## 6. Profile Detection Mapping

`DetectedProfile` records the detected `XmlSyntax`, the raw `BT-24` `customization_id`, the optional raw `BT-23` `business_process_id`, and `profile_id: Option<ProfileId>` resolved via `ProfileRegistry::detect_for_syntax`:

| XML Syntax | `BT-24` Customization ID | Standalone XML `profile_id` | Notes |
| :--- | :--- | :--- | :--- |
| `cii-d16b` | `urn:cen.eu:en16931:2017` | `Some(ProfileId::En16931Cii)` | Both `en16931-cii` and `facturx-1.09.2-en16931` emit identical standalone CII XML. PR 3 PDF extraction differentiates `FacturX1092En16931` via hybrid PDF/XMP metadata (`fx:ConformanceLevel`). |
| `cii-d16b` | `urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0` | `Some(ProfileId::XRechnung302Cii)` | Unambiguous. |
| `ubl-2.1` | `urn:cen.eu:en16931:2017` | `Some(ProfileId::En16931Ubl)` | Unambiguous (PR 2). |
| `ubl-2.1` | `urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0` | `Some(ProfileId::XRechnung302Ubl)` | Unambiguous (PR 2). |
| `ubl-2.1` | `urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0` | `Some(ProfileId::PeppolBis30)` | Unambiguous (PR 2). |
| Any | Any other CIUS/extension URN (e.g., Factur-X EXTENDED, CIUS-RO, XRechnung 2.3) | `None` | Raw `customization_id` is preserved verbatim and a `ParseWarningKind::UnrecognizedProfile` warning is emitted. |

---

## 7. Planned PR 2 (`crates/xml-ubl`) & PR 3 (`crates/pdf-renderer`, `crates/cli`) Contracts

### 7.1 PR 2 — OASIS UBL 2.1 Parser (`crates/xml-ubl`)

```rust
pub struct UblParser;
impl XmlParser for UblParser { /* ... */ }
pub fn parse_ubl(xml_bytes: &[u8]) -> Result<ParsedInvoice, ParseError>;
pub fn parse_ubl_with_limits(xml_bytes: &[u8], limits: &ParseLimits) -> Result<ParsedInvoice, ParseError>;
```

- Auto-detects root `(NS_UBL_INVOICE, "Invoice")` (`cbc:InvoiceTypeCode`, `cac:InvoiceLine`, `cbc:InvoicedQuantity`, root `cbc:DueDate`) vs. `(NS_UBL_CREDIT_NOTE, "CreditNote")` (`cbc:CreditNoteTypeCode`, `cac:CreditNoteLine`, `cbc:CreditedQuantity`, `cac:PaymentMeans/cbc:PaymentDueDate`).
- Splits UBL `cbc:Note` `#CODE#text` prefixes back into `InvoiceNote { subject_code, text }` when matching UNCL 4451 `#XXX#` syntax.
- Maps `cac:PartyTaxScheme` (`cac:TaxScheme/cbc:ID == "VAT"` -> `vat_id`; non-VAT -> Seller `tax_registration_id`) and dual-currency `cac:TaxTotal` elements via `@currencyID`.
- Requires a valid `CurrencyCode` `@currencyID` on every UBL monetary amount element (`LegalMonetaryTotal/*`, `TaxSubtotal/*`, `AllowanceCharge/*`, `LineExtensionAmount`, `PriceAmount`) and verifies `@currencyID == BT-5` (with `BT-111` `TaxTotal/cbc:TaxAmount` matched against `BT-6`).

### 7.2 PR 3 — Bounded Hybrid PDF Extraction (`crates/pdf-renderer`)

```rust
pub const DEFAULT_MAX_PDF_BYTES: usize = 25 * 1024 * 1024;
pub const DEFAULT_MAX_DECOMPRESSED_XML_BYTES: usize = DEFAULT_MAX_XML_BYTES;
pub const DEFAULT_MAX_EMBEDDED_FILES: usize = 64;

pub struct PdfExtractLimits {
    pub max_pdf_bytes: usize,
    pub max_decompressed_xml_bytes: usize,
    pub max_embedded_files: usize,
}

pub enum PdfExtractLimitKind {
    MaxPdfBytes,
    MaxDecompressedXmlBytes,
    MaxEmbeddedFiles,
    MaxXmpBytes,
    MaxObjStmBytes,
    MaxObjects,
    MaxObjectDepth,
}

pub struct ExtractedXmlAsset {
    pub filename: String,
    pub xml_bytes: Vec<u8>,
    pub af_relationship: Option<String>,
    pub xmp_conformance_level: Option<String>,
    pub xmp_fx_version: Option<String>,
}

impl ExtractedXmlAsset {
    pub fn refine_detected_profile(&self, detected: &mut DetectedProfile);
}

pub fn extract_embedded_xml(pdf_bytes: &[u8]) -> Result<ExtractedXmlAsset, RenderError>;
pub fn extract_embedded_xml_with_limits(
    pdf_bytes: &[u8],
    limits: &PdfExtractLimits,
) -> Result<ExtractedXmlAsset, RenderError>;
```

- Keeps `lopdf` 100% private inside `crates/pdf-renderer`.
- Enforces `PdfExtractLimits` (`max_pdf_bytes`, bounded streaming `flate2` `/FlateDecode` decompression capped at `max_decompressed_xml_bytes`, `max_embedded_files`), an RAII-scoped `/ObjStm` load guard, bounded `/Metadata` XMP decompression/inspection, encrypted PDF rejection, and cycle-safe `/AF` + `/Names -> /EmbeddedFiles` (`/Kids`) traversal.
- Attachment selection priority: reject non-`"INVOICE"` XMP `fx:DocumentType` (e.g., `"ORDER"`), match explicit XMP `fx:DocumentFileName`, match canonical filenames (`factur-x.xml`, `zugferd-invoice.xml`, `xrechnung.xml`), explicitly reject `order-x.xml`, and fall back only to a single unambiguous XML attachment (rejecting 0 or >=2).

### 7.3 PR 3 — Standalone CLI Integration (`crates/cli`)

- **New subcommand `e-invoice parse`:**
  ```text
  e-invoice parse --input <XML_OR_PDF> [--input-format auto|xml|pdf] [--out <JSON_PATH>] [--format json|text] [--envelope] [--strict-warnings]
  ```
  - Reads file or `-` stdin with a bounded read cap (`DEFAULT_MAX_PDF_BYTES`), auto-detects PDF (`%PDF-`) vs. CII/UBL XML (dispatched strictly by root namespace/element via `parse_cii` / `parse_ubl`), and refines hybrid Factur-X PDFs to `FacturX1092En16931` via XMP metadata.
  - Default `--format json` emits canonical `Invoice` `v1.0` JSON directly (pipeable into `e-invoice compile` / `validate`, with non-fatal warnings summarized on `stderr`); `--envelope` emits the full `ParsedInvoice` JSON envelope (`{ invoice, detected_profile, warnings }`); `--format text` prints a concise human-readable summary.
  - Exit codes: `0` parsed cleanly; `1` operational / I/O / parse / PDF / security-limit error; `2` rejected under `--strict-warnings` when parse warnings are present (writes no `--out` file).
- **Extended existing subcommands (`validate`, `preview-svg`):**
  - `validate --input <JSON_OR_XML_OR_PDF> [--input-format auto|json|xml|pdf] [--profile <PROFILE_ID>] [--tier1-only | --kosit-url <URL>] [--format json|text]`: parses XML/PDF inputs first, emits any non-fatal `ParseWarning` notes to `stderr` (keeping `stdout` strictly parseable), resolves `--profile` from explicit override or `detected_profile.profile_id` (`--profile` remains required for JSON inputs), and runs Tier-1 or direct original/extracted XML Tier-2 KoSIT validation with best-effort `SourceMap` resolution (exit `0` valid, `1` operational/parse/syntax-mismatch error, `2` compliance failure).
  - `preview-svg --input <JSON_OR_XML_OR_PDF> [--input-format auto|json|xml|pdf] [--layout <LAYOUT_JSON>] --out-dir <DIR> [--format text|json]`: renders deterministic per-page SVGs directly from canonical JSON or parsed inbound XML/PDF invoices via the identical Typst pipeline.
  - `compile` remains strictly canonical-JSON-only so callers explicitly compose `e-invoice parse | e-invoice compile` without silently dropping unmapped-element `ParseWarning`s.
