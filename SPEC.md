# Technical Specification — `e-invoice-core` (v1.0)

**License:** Apache-2.0
**Language & Edition:** Rust (pinned MSRV in workspace `Cargo.toml`)
**Role:** Open-source, stateless EU e-invoice compiler, Tier-1 preflight validator, sandboxed Typst PDF/A-3b & SVG renderer, XPath-to-JSON-Pointer error mapper, and local compliance oracle client.

---

## 1. Scope & Non-Goals

### In Scope (v1.0)
- Canonical EN 16931 JSON invoice schema (`v1.0`) with fixed-point decimal string encoding and explicit EN 16931 `BT-*` / `BG-*` mappings.
- Versioned Profile Registry supporting:
  - `en16931-cii` (plain UN/CEFACT CII D16B)
  - `en16931-ubl` (plain OASIS UBL 2.1)
  - `facturx-1.09.2-en16931` (Factur-X 1.09.2 / ZUGFeRD 2.5.2 EN 16931 profile, CII + hybrid PDF/A-3b)
  - `xrechnung-3.0.2-cii` (German CIUS XRechnung 3.0.2, CII XML + optional hybrid PDF/A-3b)
  - `xrechnung-3.0.2-ubl` (German CIUS XRechnung 3.0.2, UBL 2.1 XML)
  - `peppol-bis-3.0` (OpenPeppol BIS Billing 3.0, UBL 2.1 XML)
- Pure-Rust Tier-1 validation (structure, cardinalities, code lists, EN 16931 arithmetic `BR-CO-10`..`BR-CO-17`, VAT category invariants, and profile rules) with zero JVM or network dependencies.
- Deterministic XML compilation with synchronized `XML XPath -> RFC 6901 JSON Pointer` source maps and missing-field rule overrides.
- Sandboxed Typst rendering to both **PDF/A-3b** and **SVG** from a structured JSON `LayoutConfig`, plus PDF/A-3b XML attachment and XMP extension schema merging.
- Local Docker compliance oracle integration (`KoSIT Validator` + `Saxon-HE` + `veraPDF`).
- Standalone native CLI (`compile`, `validate`, `preview-svg`).

### Explicit Non-Goals (Out of Scope for v1.0)
- **No SaaS / Control-Plane Code:** No HTTP API server, multi-tenancy, authentication, Stripe billing, PostgreSQL, S3/R2 storage, or web UI (all live in `e-invoice-cloud`).
- **No Network Transport / Clearance:** No Peppol AS4 Access Point, France PDP, Romania e-Factura, or Italy SdI transmission.
- **No Non-EN 16931 National Tax Schemas:** Poland KSeF (`FA(2)`/`FA(3)`) is excluded from v1.
- **No Silent VAT Auto-Resolution:** The compiler never guesses or mutates VAT categories, exemption codes, or legal exemption text from seller/buyer VAT IDs.
- **No Inbound E-Invoice Parsing in v1.0:** Reverse XML/PDF-to-JSON ingestion is deferred to v1.1 (see [`docs/specs/inbound-parsing.md`](docs/specs/inbound-parsing.md) for the v1.1 inbound parsing design specification).

---

## 2. Workspace Architecture & Crate Dependency Graph

Crates MUST form a strict directed acyclic graph (DAG) with zero circular dependencies:

```text
crates/schema                (types, rust_decimal, profile registry, JSON Schema export)
  ├── crates/tier1-validator   (pure-Rust structural + arithmetic + profile validation)
  ├── crates/xml-cii           (UN/CEFACT CII D16B emitter + SourceMap)
  ├── crates/xml-ubl           (OASIS UBL 2.1 Invoice/CreditNote emitter + SourceMap)
  ├── crates/pdf-renderer      (isolated PdfRenderer trait, sandboxed Typst, PDF/A-3b XMP merger)
  └── crates/validator-client  (KoSIT HTTP client, veraPDF wrapper, SVRL -> Diagnostic mapper)
        ├── crates/cli               (native binary composing all library crates)
        └── crates/compliance-tests  (Docker-backed KoSIT + veraPDF oracle integration suite)
```

### Architectural Invariants
- **Library Panic Safety:** Zero `.unwrap()`, `.expect()`, or `panic!()` in non-test code across all library crates. Every fallible operation returns typed `thiserror` errors.
- **Typst Encapsulation:** `typst*` crates are private dependencies of `crates/pdf-renderer`. No `typst::*` types appear in any public API outside `crates/pdf-renderer`.
- **Zero-JVM Core:** `schema`, `tier1-validator`, `xml-cii`, `xml-ubl`, and `pdf-renderer` compile and pass all tests under `just check` with zero JVM, Docker, or network dependencies.

---

## 3. Versioned Profile Registry (`crates/schema`)

Profiles decouple canonical invoice semantics from target syntax and regulatory versions (allowing future profiles such as `xrechnung-4.0.0-*` or `en16931-2026-*` without breaking `v1` callers).

| `ProfileId` | Syntax | `BT-24` CustomizationID | `BT-23` ProfileID | Hybrid PDF? | Embedded Filename | `AFRelationship` | XMP `fx:ConformanceLevel` | XMP `fx:Version` |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `en16931-cii` | CII D16B | `urn:cen.eu:en16931:2017` | Optional | Optional | `factur-x.xml` | `/Alternative` | `EN 16931` | `1.0` |
| `en16931-ubl` | UBL 2.1 | `urn:cen.eu:en16931:2017` | Optional | No | N/A | N/A | N/A | N/A |
| `facturx-1.09.2-en16931` | CII D16B | `urn:cen.eu:en16931:2017` | Optional | Yes (default) | `factur-x.xml` | `/Alternative` | `EN 16931` | `1.0` |
| `xrechnung-3.0.2-cii` | CII D16B | `urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0` | `urn:fdc:peppol.eu:2017:poacc:billing:01:1.0` | Optional | `xrechnung.xml` | `/Alternative` | `XRECHNUNG` | `3.0` |
| `xrechnung-3.0.2-ubl` | UBL 2.1 | `urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0` | `urn:fdc:peppol.eu:2017:poacc:billing:01:1.0` | No | N/A | N/A | N/A | N/A |
| `peppol-bis-3.0` | UBL 2.1 | `urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0` | `urn:fdc:peppol.eu:2017:poacc:billing:01:1.0` | No | N/A | N/A | N/A | N/A |

- Each `ProfileSpec` exposes: `id`, `syntax`, `customization_id`, `default_profile_id`, `hybrid_config: Option<HybridPdfSpec>`, `kosit_scenario_id`, and optional `kosit_credit_note_scenario_id`.
- Profiles are immutable once released; regulatory upgrades register a new `ProfileId` rather than silently altering existing IDs.

---

## 4. Canonical EN 16931 JSON Schema (`v1.0`)

### Primitive Encoding & Precision Rules
- **Fixed-Point Decimals (`Money`, `Rate`, `Quantity`, `UnitPrice`):** Serialized and deserialized strictly as **JSON strings** (e.g., `"1250.00"`, `"19.00"`, `"2.5"`) via `rust_decimal::serde::str` to prevent IEEE-754 float drift across JSON clients.
  - `Money` (all document totals, VAT breakdown amounts, line net amounts, allowance/charge amounts): max **2 decimal places** (`BR-DEC-*`).
  - `UnitPrice` (`BT-146`) and `Quantity` (`BT-129`, `BT-149`): no 2-decimal EN 16931 restriction; preserve exact caller scale up to 8 decimal places without silent truncation.
  - `Rate` (`BT-119`, `BT-152`, `BT-96`, `BT-103`, percentages): non-negative decimal percentage (e.g., `"19.00"`, `"7.5"`, `"0"`).
- **Dates:** ISO 8601 calendar dates `YYYY-MM-DD` (`jiff::civil::Date`). Serialized to CII format `102` (`YYYYMMDD`) and UBL `YYYY-MM-DD`.
- **Validated Code Newtypes / Enums:**
  - Currency (`BT-5`, `BT-6`): ISO 4217 alpha-3 (`EUR`, `RON`, `PLN`, `SEK`, `DKK`, `CZK`, `HUF`, `CHF`, `GBP`, `USD`, etc.)
  - Country (`BT-40`, `BT-55`, `BT-80`): ISO 3166-1 alpha-2 (`DE`, `FR`, `BE`, `RO`, `NL`, `ES`, `SK`, `GR`, etc.)
  - Document Type (`BT-3`): UNTDID 1001 (`380` Commercial Invoice, `381` Credit Note, `384` Corrected Invoice, `389` Self-Billed Invoice)
  - VAT Category (`BT-118`, `BT-151`, `BT-95`, `BT-102`): UNCL 5305 (`S` Standard, `Z` Zero-rated, `E` Exempt, `AE` Reverse Charge, `K` Intra-EU Supply, `G` Export, `O` Not Subject to VAT)
  - Unit of Measure (`BT-130`): UNECE Rec 20 / Rec 21 (e.g., `C62`, `HUR`, `DAY`, `MON`, `KGM`, `LTR`, `XPP`)
  - Electronic Address Scheme (`BT-34-1`, `BT-49-1`): CEF EAS code list (e.g., `EM`, `0204`, `0088`, `9930`, `0002`, `0208`)
  - Legal / Identifier Scheme (`BT-30-1`, `BT-47-1`): ISO 6523 ICD code list (`BR-CL-10`, `BR-CL-11`)
  - Payment Means (`BT-81`): UNTDID 4461 (e.g., `30` Credit Transfer, `58` SEPA Credit Transfer, `48` Bank Card, `59` SEPA Direct Debit)
  - Allowance / Charge Reason Codes (`BT-98`, `BT-140` UNTDID 5189; `BT-105`, `BT-145` UNTDID 7161)

### Complete Canonical JSON Structure

```json
{
  "schema_version": "1.0",
  "id": "INV-2026-00042",
  "issue_date": "2026-10-15",
  "due_date": "2026-11-14",
  "delivery_date": "2026-10-15",
  "type_code": "380",
  "currency_code": "EUR",
  "tax_currency_code": null,
  "buyer_reference": "04011000-12345-67",
  "purchase_order_reference": "PO-9912",
  "contract_reference": null,
  "billing_period": {
    "start_date": "2026-10-01",
    "end_date": "2026-10-31"
  },
  "preceding_invoices": [
    {
      "id": "INV-2026-00010",
      "issue_date": "2026-09-15"
    }
  ],
  "notes": [
    {
      "subject_code": null,
      "text": "Thank you for your business."
    }
  ],
  "seller": {
    "name": "Example Cloud GmbH",
    "trading_name": null,
    "vat_id": "DE999999999",
    "tax_registration_id": null,
    "legal_registration_id": { "id": "HRB 123456", "scheme_id": null },
    "electronic_address": { "scheme_id": "EM", "value": "billing@example.invalid" },
    "address": {
      "line1": "Musterstrasse 1",
      "line2": null,
      "city": "Berlin",
      "postal_code": "10115",
      "country_subdivision": null,
      "country_code": "DE"
    },
    "contact": {
      "name": "Max Mustermann",
      "phone": "+49 30 000000",
      "email": "billing@example.invalid"
    }
  },
  "buyer": {
    "name": "Acme Buyer SAS",
    "vat_id": "FR00999999999",
    "legal_registration_id": { "id": "999999999", "scheme_id": "0002" },
    "electronic_address": { "scheme_id": "EM", "value": "ap@acme.invalid" },
    "address": {
      "line1": "10 Rue de Beispiel",
      "line2": null,
      "city": "Paris",
      "postal_code": "75001",
      "country_subdivision": null,
      "country_code": "FR"
    },
    "contact": null
  },
  "payment": {
    "means_code": "58",
    "remittance_information": "INV-2026-00042",
    "terms_description": "Net 30 days",
    "credit_transfer": {
      "iban": "DE89370400440532013000",
      "account_name": "Example Cloud GmbH",
      "bic": "COBADEFFXXX"
    }
  },
  "document_allowances_charges": [
    {
      "is_charge": false,
      "amount": "50.00",
      "base_amount": "1000.00",
      "percentage": "5.00",
      "tax_category_code": "S",
      "tax_rate_percent": "19.00",
      "reason": "Early adoption discount",
      "reason_code": "95"
    }
  ],
  "lines": [
    {
      "id": "1",
      "quantity": "10",
      "unit_code": "HUR",
      "net_amount": "1000.00",
      "price": {
        "net_amount": "100.00",
        "base_quantity": "1",
        "base_quantity_unit_code": "HUR"
      },
      "item": {
        "name": "API Subscription - Growth Tier",
        "description": "Monthly metered e-invoice compilation",
        "seller_id": "SKU-GROWTH",
        "standard_id": null
      },
      "tax": {
        "category_code": "S",
        "rate_percent": "19.00"
      },
      "allowances_charges": [
        {
          "is_charge": false,
          "amount": "0.00",
          "base_amount": null,
          "percentage": null,
          "reason": null,
          "reason_code": null
        }
      ]
    }
  ],
  "tax_breakdown": [
    {
      "category_code": "S",
      "rate_percent": "19.00",
      "taxable_amount": "950.00",
      "tax_amount": "180.50",
      "exemption_reason": null,
      "exemption_reason_code": null
    }
  ],
  "totals": {
    "line_net_total": "1000.00",
    "allowances_total": "50.00",
    "charges_total": null,
    "tax_exclusive_amount": "950.00",
    "tax_total": "180.50",
    "tax_total_in_accounting_currency": null,
    "tax_inclusive_amount": "1130.50",
    "prepaid_amount": null,
    "rounding_amount": null,
    "payable_amount": "1130.50"
  }
}
```

### Mandatory EN 16931 BT/BG Field Mapping
Every struct field in `crates/schema` MUST carry a doc comment citing its EN 16931 ID:
- **Header:** `id` (`BT-1`), `issue_date` (`BT-2`), `type_code` (`BT-3`), `currency_code` (`BT-5`), `tax_currency_code` (`BT-6`), `due_date` (`BT-9`), `buyer_reference` (`BT-10`), `contract_reference` (`BT-12`), `purchase_order_reference` (`BT-13`), `payment.terms_description` (`BT-20`), `notes` (`BG-1`: `BT-21`, `BT-22`), `preceding_invoices` (`BG-3`: `BT-25`, `BT-26`), `delivery_date` (`BT-72`), `billing_period` (`BG-14`: `BT-73`, `BT-74`).
- **Seller (`BG-4`):** `name` (`BT-27`), `trading_name` (`BT-28`), `legal_registration_id` (`BT-30`, `BT-30-1`), `vat_id` (`BT-31`), `tax_registration_id` (`BT-32`), `electronic_address` (`BT-34`, `BT-34-1`), `address` (`BG-5`: `BT-35`..`BT-40`), `contact` (`BG-6`: `BT-41`..`BT-43`).
- **Buyer (`BG-7`):** `name` (`BT-44`), `legal_registration_id` (`BT-47`, `BT-47-1`), `vat_id` (`BT-48`), `electronic_address` (`BT-49`, `BT-49-1`), `address` (`BG-8`: `BT-50`..`BT-55`), `contact` (`BG-9`: `BT-56`..`BT-58`).
- **Payment (`BG-16`, `BG-17`):** `means_code` (`BT-81`), `remittance_information` (`BT-83`), `credit_transfer.iban` (`BT-84`), `account_name` (`BT-85`), `bic` (`BT-86`).
- **Document Allowances / Charges (`BG-20`, `BG-21`):** `is_charge`, `amount` (`BT-92`/`BT-99`), `base_amount` (`BT-93`/`BT-100`), `percentage` (`BT-94`/`BT-101`), `tax_category_code` (`BT-95`/`BT-102`), `tax_rate_percent` (`BT-96`/`BT-103`, `Option<Rate>`), `reason` (`BT-97`/`BT-104`), `reason_code` (`BT-98`/`BT-105`).
- **Lines (`BG-25`):** `id` (`BT-126`), `quantity` (`BT-129`), `unit_code` (`BT-130`), `net_amount` (`BT-131`), `price.net_amount` (`BT-146`), `price.base_quantity` (`BT-149`, defaults to `1`), `item.name` (`BT-153`), `item.description` (`BT-154`), `item.seller_id` (`BT-155`), `item.standard_id` (`BT-157`), `tax.category_code` (`BT-151`), `tax.rate_percent` (`BT-152`, `Option<Rate>`), `allowances_charges` (`BG-27`/`BG-28`: `BT-136`..`BT-145`).
- **VAT Breakdown (`BG-23`):** `category_code` (`BT-118`), `rate_percent` (`BT-119`, `Option<Rate>`), `taxable_amount` (`BT-116`), `tax_amount` (`BT-117`), `exemption_reason` (`BT-120`), `exemption_reason_code` (`BT-121`).
- **Totals (`BG-22`):** `line_net_total` (`BT-106`), `allowances_total` (`BT-107`, `Option<Money>`), `charges_total` (`BT-108`, `Option<Money>`), `tax_exclusive_amount` (`BT-109`), `tax_total` (`BT-110`), `tax_total_in_accounting_currency` (`BT-111`, `Option<Money>`), `tax_inclusive_amount` (`BT-112`), `prepaid_amount` (`BT-113`, `Option<Money>`), `rounding_amount` (`BT-114`, `Option<Money>`), `payable_amount` (`BT-115`).

---

## 5. Unified Diagnostic Model & Tier-1 Validator (`crates/tier1-validator`)

### Unified `Diagnostic` Contract
Tier-1 Rust validation, Tier-2 KoSIT Schematron, and `veraPDF` emit one consistent structure:

```rust
pub struct ValidationReport {
    pub profile: ProfileId,
    pub valid: bool,
    pub tier: ValidationTier, // Tier1Rust | Tier2Kosit | PdfA3VeraPdf
    pub diagnostics: Vec<Diagnostic>,
}

pub struct Diagnostic {
    pub rule_id: String,              // e.g. "BR-CO-15", "BR-DE-15", "PEPPOL-EN16931-R010"
    pub severity: Severity,           // Error | Warning
    pub json_pointer: Option<String>, // RFC 6901, e.g. "/totals/tax_inclusive_amount"
    pub xml_xpath: Option<String>,    // Present on Tier-2 KoSIT errors
    pub message: String,              // Developer-facing explanation
    pub hint: Option<String>,         // Actionable fix instruction
    pub source: DiagnosticSource,     // Tier1 | Kosit | VeraPdf
}
```

### Mandatory Tier-1 Checks (Pure Rust, Zero JVM)
1. **Structural & Presence Invariants (`BR-01`..`BR-65`):**
   - `lines.len() >= 1` (`BR-16`) and `tax_breakdown.len() >= 1` (`BR-CO-18`).
   - Non-empty trimmed strings for all required text fields (`id`, `seller.name`, `buyer.name`, `item.name`, etc.).
   - `due_date` (`BT-9`) OR `payment.terms_description` (`BT-20`) required when `totals.payable_amount > 0` (`BR-CO-25`).
   - `price.net_amount` (`BT-146`) MUST be `>= 0` (`BR-27`); `price.base_quantity` (`BT-149`), if present, MUST be `> 0`.
   - Every allowance/charge (`BG-20`/`BG-21`/`BG-27`/`BG-28`) MUST specify `reason` OR `reason_code` (`BR-33`, `BR-38`, `BR-42`, `BR-44`).
   - Dual currency (`BR-53`): If `tax_currency_code` (`BT-6`) is `Some`, `tax_currency_code != currency_code` and `totals.tax_total_in_accounting_currency` (`BT-111`) MUST be `Some`.
   - VAT ID prefix (`BR-CO-09`): Whenever `seller.vat_id` (`BT-31`) or `buyer.vat_id` (`BT-48`) is present, it MUST start with a valid ISO 3166-1 alpha-2 country code (or `EL` for Greece).
2. **Exact Decimal Arithmetic (`rust_decimal`, `MidpointAwayFromZero`, scale 2):**
   - Treat `Option<Money>` optional total fields (`allowances_total`, `charges_total`, `prepaid_amount`, `rounding_amount`) as `0.00` during computation, and enforce max 2 decimal places (`BR-DEC-*`) on all `Money` fields.
   - `BR-CO-10`: `totals.line_net_total == sum(lines[*].net_amount)`
   - `BR-CO-11`: If `document_allowances` exist or `totals.allowances_total.is_some()`, `allowances_total == sum(doc allowances)`
   - `BR-CO-12`: If `document_charges` exist or `totals.charges_total.is_some()`, `charges_total == sum(doc charges)`
   - `BR-CO-13`: `totals.tax_exclusive_amount == line_net_total - allowances_total + charges_total`
   - `BR-CO-14`: `totals.tax_total == sum(tax_breakdown[*].tax_amount)`
   - `BR-CO-15`: `totals.tax_inclusive_amount == tax_exclusive_amount + tax_total`
   - `BR-CO-16`: `totals.payable_amount == tax_inclusive_amount - prepaid_amount + rounding_amount`
   - `BR-CO-17`: For every `tax_breakdown` entry:
     - If `category_code == O`: `tax_amount == 0.00` (`BR-O-09`).
     - Otherwise: `tax_amount == round2(taxable_amount * (rate_percent / 100))`.
   - Line net reconciliation: `line.net_amount == round2((quantity * (price.net_amount / base_quantity)) + sum(line_charges) - sum(line_allowances))`.
   - VAT breakdown reconciliation: Every distinct `(category_code, rate_percent)` across lines and document allowances/charges MUST have a matching `tax_breakdown` entry whose `taxable_amount` equals `sum(matching line net_amounts) + sum(matching doc charges) - sum(matching doc allowances)`.
3. **Explicit VAT Category Invariants (No Auto-Mutation):**
   - `S` (Standard): `rate_percent` MUST be `Some(r)` where `r > 0`; `exemption_reason` and `exemption_reason_code` MUST be `None` (`BR-S-05`, `BR-S-10`).
   - `Z` (Zero-rated): `rate_percent` MUST be `Some(0)`; `tax_amount == 0.00`.
   - `E`, `AE`, `K`, `G`: `rate_percent` MUST be `Some(0)`; `tax_amount == 0.00`; MUST provide `exemption_reason` OR `exemption_reason_code` (`BR-E-10`, `BR-AE-10`, `BR-IC-10`, `BR-G-10`).
   - `O` (Not subject to VAT): `rate_percent` MUST be **`None`** on lines and document allowances/charges (`BR-O-05`, `BR-O-06`, `BR-O-07`) and on `tax_breakdown` under base EN 16931 / Factur-X (`BR-48`); XRechnung (`BR-DE-14`) and German domestic Peppol BIS 3.0 (`DE-R-014`, when both seller and buyer are located in `DE`) require `tax_breakdown[*].rate_percent` (`BT-119`) to be `"0.00"` while line-level `rate_percent` stays `None`; `tax_amount == 0.00` (`BR-O-09`); MUST provide `exemption_reason` OR `exemption_reason_code` (`BR-O-10`); invoice may contain ONLY category `O` items when `O` is used (`BR-O-11`..`14`).
   - `AE` and `K`: Require both `seller.vat_id` and `buyer.vat_id` (`BR-AE-02`, `BR-IC-02`).
4. **Profile Overlay Rules:**
   - **XRechnung 3.0.2 (`BR-DE-*`):**
     - `BR-DE-1` / `BR-DE-23`: `payment` (`BG-16`) required; valid payment details matching `means_code` (e.g., `credit_transfer.iban` required for `30`/`58`).
     - `BR-DE-2`, `BR-DE-5`, `BR-DE-6`, `BR-DE-7`: Complete `seller.contact` (`name`, `phone`, `email`) mandatory.
     - `BR-DE-3`, `BR-DE-4`, `BR-DE-9`: `seller.address.city`, `seller.address.postal_code`, `buyer.address.city`, and `buyer.address.postal_code` mandatory.
     - `BR-DE-15`: `buyer_reference` (`BT-10`) mandatory.
     - Electronic addresses `BT-34` and `BT-49` mandatory with valid CEF EAS scheme.
   - **Peppol BIS 3.0 (`PEPPOL-EN16931-*`):**
     - `PEPPOL-EN16931-R003`: `buyer_reference` OR `purchase_order_reference` mandatory.
     - `PEPPOL-EN16931-R010` / `R020` / `CL008`: `buyer.electronic_address` and `seller.electronic_address` mandatory with a valid **Peppol EAS** scheme (excluding non-Peppol CEF codes such as `EM`).
     - `DE-R-014`: When both seller and buyer are located in Germany (`DE`), `tax_breakdown[*].rate_percent` (`BT-119`) is mandatory (e.g., `"0.00"` for Category `O`).

---

## 6. XML Compilers (`xml-cii`, `xml-ubl`) & Source-Map Contract

### Shared Compiler Trait
```rust
pub struct CompiledXml {
    pub profile: ProfileId,
    pub xml_bytes: Vec<u8>,
    pub source_map: SourceMap,
}

pub trait XmlCompiler {
    fn compile(&self, invoice: &Invoice, profile: &ProfileSpec) -> Result<CompiledXml, CompileError>;
}
```

### Syntax Specifics
1. **UN/CEFACT CII D16B (`crates/xml-cii`):**
   - Root: `rsm:CrossIndustryInvoice`
   - Namespaces:
     - `xmlns:rsm="urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100"`
     - `xmlns:ram="urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100"`
     - `xmlns:qdt="urn:un:unece:uncefact:data:standard:QualifiedDataType:100"`
     - `xmlns:udt="urn:un:unece:uncefact:data:standard:UnqualifiedDataType:100"`
   - Both Invoices (`380`) and Credit Notes (`381`) share `rsm:CrossIndustryInvoice` and set `rsm:ExchangedDocument/ram:TypeCode`.
   - Enforce strict CII D16B XSD element ordering (`ExchangedDocumentContext` -> `ExchangedDocument` -> `SupplyChainTradeTransaction`: `IncludedSupplyChainTradeLineItem` -> `ApplicableHeaderTradeAgreement` -> `ApplicableHeaderTradeDelivery` -> `ApplicableHeaderTradeSettlement`).
   - Omit `ram:RateApplicablePercent` completely when `rate_percent` is `None` (Category `O`).
2. **OASIS UBL 2.1 (`crates/xml-ubl`):**
   - Common namespaces:
     - `xmlns:cac="urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2"`
     - `xmlns:cbc="urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2"`
   - **Document Root Switching:**
     - `type_code` in `{380, 384, 389}` -> Root `Invoice` (`xmlns="urn:oasis:names:specification:ubl:schema:xsd:Invoice-2"`), `cbc:InvoiceTypeCode`, `cac:InvoiceLine`, `cbc:InvoicedQuantity`.
     - `type_code == 381` -> Root `CreditNote` (`xmlns="urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2"`), `cbc:CreditNoteTypeCode`, `cac:CreditNoteLine`, `cbc:CreditedQuantity`.
   - Emit `currencyID` matching `currency_code` (`BT-5`) on all monetary amounts EXCEPT `BT-111` (`TaxTotal/cbc:TaxAmount` in accounting currency), whose `currencyID` MUST equal `tax_currency_code` (`BT-6`).
   - Omit `cbc:Percent` completely when `rate_percent` is `None` (Category `O`).
3. **XML Serialization Hygiene:**
   - UTF-8 without BOM; explicit `<?xml version="1.0" encoding="UTF-8"?>` declaration.
   - Omit `None` optional elements completely (never emit empty XML elements like `<cbc:Note/>`).

### Deterministic `SourceMap` & Error Resolution Contract
KoSIT SVRL reports express locations in multiple XPath dialects (e.g., `/*:CrossIndustryInvoice[namespace-uri()=...][1]/...` or `/ubl:Invoice/cac:InvoiceLine[2]/...`), and missing-field rules fire on a *parent* node because the missing child element does not exist in the XML.

1. **Canonical XPath Normalization:** Strip all namespace prefixes and `namespace-uri()` predicates while retaining local element names and 1-based positional indices (defaulting omitted indices to `[1]`):
   - Example: `/CrossIndustryInvoice[1]/SupplyChainTradeTransaction[1]/IncludedSupplyChainTradeLineItem[2]/SpecifiedLineTradeSettlement[1]/SpecifiedTradeSettlementLineMonetarySummation[1]/LineTotalAmount[1]` -> `/lines/1/net_amount`
2. **Three-Step Resolution Priority (`SourceMap::resolve(rule_id, raw_xpath)`):**
   1. **Rule-ID Missing-Field Override Table:** When a known rule explicitly flags an absent required field (e.g., `BR-DE-15` -> `/buyer_reference`, `BR-DE-2` -> `/seller/contact`, `BR-DE-5` -> `/seller/contact/name`, `BR-DE-6` -> `/seller/contact/phone`, `BR-DE-7` -> `/seller/contact/email`, `PEPPOL-EN16931-R010` -> `/buyer/electronic_address`, `PEPPOL-EN16931-R020` -> `/seller/electronic_address`, `BR-CO-25` -> `/due_date`), resolve directly to that exact RFC 6901 JSON Pointer.
   2. **Exact Normalized XPath Match:** Look up the normalized XPath recorded during serialization -> exact leaf/element JSON Pointer.
   3. **Longest Ancestor Prefix Fallback:** Walk up parent XPath segments until a registered container matches (e.g., `/totals`, `/seller`, `/lines/1`).
3. **Rule Hint Enrichment:** Attach concise developer-facing hints for common `BR-*`, `BR-CO-*`, `BR-DE-*`, and `PEPPOL-*` rule IDs.

---

## 7. Sandboxed Typst Renderer & PDF/A-3b XMP Merger (`crates/pdf-renderer`)

### Public Boundary Trait
```rust
pub struct EmbeddedXmlAsset {
    pub filename: String,              // "factur-x.xml" or "xrechnung.xml"
    pub xml_bytes: Vec<u8>,
    pub af_relationship: String,       // "Alternative"
    pub conformance_level: String,     // "EN 16931" or "XRECHNUNG"
    pub fx_version: String,            // "1.0" or "3.0"
    pub description: String,           // e.g. "EN 16931 e-invoice XML"
}

pub trait PdfRenderer: Send + Sync {
    fn render_pdfa3(
        &self,
        invoice: &Invoice,
        layout: &LayoutConfig,
        embedded_xml: &EmbeddedXmlAsset,
    ) -> Result<Vec<u8>, RenderError>;

    fn render_svg(
        &self,
        invoice: &Invoice,
        layout: &LayoutConfig,
    ) -> Result<Vec<String>, RenderError>; // One SVG string per rendered page
}
```

### Structured `LayoutConfig` (v1)
Callers NEVER pass arbitrary raw Typst source in v1. They supply a validated JSON `LayoutConfig` compiled into strictly escaped Typst markup:
- `template_id`: Enum (`classic-eu`, `modern-minimal`, `compact-b2b`)
- `locale`: Enum (`en`, `de`, `fr`, `nl`, `ro`, `es`) for localized labels and number/date display formatting
- `primary_color` / `accent_color`: Validated `#RRGGBB` hex
- `font_family`: Enum selecting strictly from bundled permissive-licensed (OFL / Apache-2.0) fonts with full Latin Extended + currency glyph coverage (`DE`, `FR`, `RO` `ș/ț/ă/â/î`, `PL`, `SK`, `ES`, `NL`, `€`, `£`) — e.g., `Inter`, `IBMPlexSans`, `LiberationSans`
- `logo`: Optional validated image asset (`Png` or `Svg`, max 2 MB, bounded pixel dimensions; **raw PDF logos MUST be rejected with `RenderError::UnsupportedAssetFormat`**)
- `page_size`: `A4` (default) or `Letter`
- `show_columns`: `{ sku: bool, unit: bool, vat_rate: bool, discount: bool }`
- `footer_lines`: Bounded array of plain text strings (max 4 lines, max 160 chars each, strictly Typst-escaped)

### Sandbox & Determinism Rules
- Custom `VirtualWorld` backed solely by in-memory generated `.typ` source, validated logo bytes, and pinned bundled font buffers.
- Zero host filesystem reads; zero `@preview` or network package imports; fixed document creation timestamp derived deterministically from `invoice.issue_date` (or explicit caller parameter).
- Hard execution limits: bounded compile timeout (default 2,000 ms) and max page cap (default 50 pages).
- `render_pdfa3` and `render_svg` MUST call the exact same `generate_typst_source(invoice, layout)` function and font database for guaranteed visual parity.

### PDF/A-3b Attachment & XMP Extension Merging (Factur-X 1.09.2 / ZUGFeRD 2.5.2)
Output PDFs MUST pass ISO 19005-3 (`veraPDF` `3b` flavour) and Factur-X hybrid envelope rules (`BR-HYBRID-02`..`BR-HYBRID-15`):
1. Export base PDF from Typst in strict **PDF/A-3b** mode with embedded font subsets and sRGB ICC output intent.
2. Attach `embedded_xml.xml_bytes` with:
   - Embedded file stream carrying `/Type /EmbeddedFile`, `/Subtype /text#2Fxml`, and `/Params << /Size <bytes> /ModDate (D:...) >>` (required by ISO 19005-3 / `veraPDF`).
   - File specification dictionary carrying `/Type /Filespec`, `/F`, `/UF` (matching `embedded_xml.filename`), `/Desc`, `/AFRelationship /Alternative`, and `/EF << /F <stream_ref> /UF <stream_ref> >>`.
   - File specification registered in BOTH the document catalog `/AF` array AND `/Names` -> `/EmbeddedFiles` name tree.
3. **XMP Extension Schema Merge (Critical):**
   - Parse the PDF catalog's existing uncompressed `/Metadata` XMP packet, preserving Typst's `pdfaid:part` (`3`) and `pdfaid:conformance` (`B`) declarations.
   - Add the Factur-X properties under `xmlns:fx="urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#"`:
     - `fx:DocumentType` = `INVOICE` (for both Invoices and Credit Notes per Factur-X spec)
     - `fx:DocumentFileName` = `embedded_xml.filename` (`factur-x.xml` or `xrechnung.xml`)
     - `fx:Version` = `embedded_xml.fx_version` (`1.0` for Factur-X EN 16931; `3.0` for XRechnung 3.0)
     - `fx:ConformanceLevel` = `embedded_xml.conformance_level` (`EN 16931` or `XRECHNUNG`)
   - Inspect whether Typst's XMP packet already contains a `pdfaExtension:schemas` `<rdf:Bag>`:
     - **If present:** Append the Factur-X schema `<rdf:li rdf:parseType="Resource">` (declaring `pdfaSchema:schema`, `pdfaSchema:namespaceURI`, `pdfaSchema:prefix` = `fx`, and all 4 `pdfaSchema:property` items: `DocumentFileName`, `DocumentType`, `Version`, `ConformanceLevel`) inside the **existing** `rdf:Bag`.
     - **If absent:** Create one `pdfaExtension:schemas` `<rdf:Bag>` containing that `<rdf:li>`.
     - **NEVER emit a second `pdfaExtension:schemas` element.**
   - Write the updated `/Metadata` stream **uncompressed** (no `/Filter`), preserving Typst's ICC output intent, embedded font subsets, and cross-reference integrity.

---

## 8. Local Compliance Oracle (`validator-client` + `compliance/` + `compliance-tests`)

### Asset Pinning (`compliance/versions.lock`)
Pins exact release versions and SHA-256 checksums for:
- KoSIT Validator JAR + pinned Java 21 JRE container tag
- CEN EN 16931 validation artefacts
- KoSIT XRechnung 3.0.2 validation configuration (Schematron + XSDs)
- Factur-X 1.09.2 / ZUGFeRD 2.5.2 Schematron & CII XSDs
- OpenPeppol BIS Billing 3.0 Schematron & UBL 2.1 XSDs
- `veraPDF` release

`compliance/fetch-assets.sh` verifies SHA-256 checksums and unpacks strictly into `.gitignore`-d `compliance/cache/`.

### Oracle Client Protocols (`crates/validator-client`)
- **KoSIT HTTP Daemon Client:**
  - Health endpoint: `GET /server/health` -> HTTP `200 OK`.
  - Validation endpoint: `POST /` with `Content-Type: application/xml` and raw XML body.
  - Status handling:
    - `200 OK`: Document valid; parse returned KoSIT XML report -> `ValidationReport { valid: true, .. }`.
    - `406 Not Acceptable`: Document **invalid** (expected failure path, NOT a transport error); parse returned KoSIT XML report + SVRL assertions, run each through `SourceMap::resolve(rule_id, xpath)` -> `ValidationReport { valid: false, diagnostics, .. }`.
    - `422 Unprocessable Entity`: Return `OracleError::UnmatchedScenario` (no scenario matched `BT-24`/`CustomizationID`).
    - `400 Bad Request`: Return `OracleError::MalformedXml`.
- **veraPDF Client:**
  - Invokes the `veraPDF` container/CLI against PDF/A-3b bytes with `--flavour 3b --format json`, mapping failed ISO 19005-3 clauses into `ValidationReport` (`PdfA3VeraPdf`).
  - Never invoked on synchronous live compilation paths.

### Synthetic Golden Fixture Matrix (`fixtures/`)
All fixtures MUST use synthetic company names, `.invalid` domains, synthetic VAT IDs, and test IBANs (never real customer PII). Every profile MUST include:
- **Valid fixtures:**
  1. Standard domestic B2B invoice (`S` VAT)
  2. Multi-rate VAT invoice with document-level allowance + charge + line allowance
  3. Cross-border EU reverse-charge invoice (`AE` with exemption reason)
  4. Category `O` (not subject to VAT) invoice (`rate_percent: null`)
  5. Credit note (`TypeCode 381`) referencing a preceding invoice (`BG-3`)
  6. Dual-currency invoice (`BT-6` + `BT-111`)
- **Targeted negative fixtures (assert exact `rule_id` AND exact `json_pointer`):**
  1. Arithmetic mismatch (`BR-CO-15` -> `/totals/tax_inclusive_amount`)
  2. Line net total mismatch (`BR-CO-10` -> `/totals/line_net_total`)
  3. Category `O` carrying a rate (`BR-O-05` -> `/lines/0/tax/rate_percent`)
  4. Missing XRechnung `buyer_reference` (`BR-DE-15` -> `/buyer_reference`)
  5. Missing XRechnung seller contact (`BR-DE-2` -> `/seller/contact`)
  6. Missing Peppol buyer electronic address (`PEPPOL-EN16931-R010` -> `/buyer/electronic_address`)

---

## 9. Standalone CLI (`crates/cli`)

Binary name: `e-invoice` (working placeholder until final brand name).

### Subcommands
- `e-invoice compile --profile <PROFILE_ID> --input <INVOICE_JSON> [--layout <LAYOUT_JSON>] [--out-xml <PATH>] [--out-pdf <PATH>] [--kosit-url <URL>] [--verify-pdfa]`
  - Always executes Tier-1 Rust validation before emitting output.
  - Executes Tier-2 KoSIT validation when `--kosit-url` is provided.
  - Executes `veraPDF` only when `--verify-pdfa` is explicitly passed.
- `e-invoice validate --profile <PROFILE_ID> --input <INVOICE_JSON> [--tier1-only | --kosit-url <URL>] [--format json|text]`
  - Emits `ValidationReport` JSON to stdout (or concise human-readable diagnostics in `text` mode).
- `e-invoice preview-svg --input <INVOICE_JSON> [--layout <LAYOUT_JSON>] --out-dir <DIR>`
  - Renders deterministic per-page SVG files through the identical Typst pipeline used by `compile`.

### Exit Codes
- `0`: Success (compiled cleanly / invoice valid).
- `1`: Operational, I/O, malformed JSON, unsupported asset, or oracle connectivity error.
- `2`: Compliance / validation failure (structured diagnostics emitted).

---

## 10. Milestone Acceptance Gates (Build Order)

1. **Gate 1 (Schema & Profile Registry):** `crates/schema` round-trips all synthetic golden fixtures losslessly (including `Option<Rate>`, `BT-111`, allowances/charges, `BG-3`); JSON Schema exported; `just check` green.
2. **Gate 2 (Compliance Oracle):** `just fetch-compliance && just oracle-up` boots healthy KoSIT (`GET /server/health` = `200`) and `veraPDF` containers; official sample files return `200` and mutated samples return `406` with parseable SVRL.
3. **Gate 3 (Tier-1 + XML + Source Maps):** All 6 valid fixture classes compile to CII and UBL and pass KoSIT in `crates/compliance-tests`; all 6 negative fixtures fail with exact expected `rule_id` and `json_pointer` (including missing-field overrides).
4. **Gate 4 (Typst PDF/A-3b & SVG):** Hybrid PDFs pass BOTH `veraPDF` (`3b`) AND KoSIT XML extraction across all templates and EU locales (including Romanian/German/French diacritics); SVG previews match PDF layouts; raw PDF logo input returns typed `RenderError::UnsupportedAssetFormat`.
5. **Gate 5 (CLI & v1.0 Freeze):** `e-invoice` CLI passes end-to-end tests across all three subcommands and exit codes (`0`/`1`/`2`); `just ci` (`check`, `deny`, `test-compliance`) passes cleanly in GitHub Actions.
