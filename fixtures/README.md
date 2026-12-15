# Synthetic Golden Invoice Fixtures

This directory stores synthetic golden valid and invalid canonical EN 16931 JSON invoice fixtures used by unit tests (`crates/schema`) and the local compliance oracle suite (`crates/compliance-tests`).

## Directory Taxonomy

- `valid/` — Valid canonical EN 16931 JSON invoices covering all 6 golden classes from `SPEC.md`:
  1. `01_standard_domestic_b2b.json` — Standard domestic B2B (`S` VAT).
  2. `02_multi_rate_allowances_charges.json` — Multi-rate VAT (`19%` + `7%`) with line allowance, document allowance, document charge, fractional quantity, and high-precision `UnitPrice`.
  3. `03_eu_reverse_charge_ae.json` — Cross-border EU reverse charge (`AE` + `VATEX-EU-AE`).
  4. `04_not_subject_to_vat_o.json` — Category `O` not subject to VAT (`rate_percent: null`, `VATEX-EU-O`, no VAT IDs per `BR-O-02`).
  5. `05_credit_note_381_preceding_ref.json` — Credit note (`381`) referencing a preceding invoice (`BG-3`).
  6. `06_dual_currency_bt6_bt111.json` — Dual-currency invoice (`BT-6` + `BT-111` + `BT-113` prepayment).
- `invalid/compliance/` — Schema-valid canonical JSON fixtures containing single targeted business-rule violations (`BR-CO-15`, `BR-CO-10`, `BR-O-05`, `BR-DE-15`, `BR-DE-2`, `PEPPOL-EN16931-R010`). These MUST deserialize cleanly in `crates/schema` so Tier-1 and KoSIT emit exact `rule_id` and `json_pointer` diagnostics.
- `invalid/schema/` — Schema-invalid JSON fixtures that MUST fail deserialization in `crates/schema` (JSON float money, excess money scale, negative rate, invalid currency/VAT category codes, invalid date, unsupported schema version, unknown field).

## Rules

- **Strictly Synthetic / Zero PII:** Never commit real customer invoices, real names, real email addresses, real VAT IDs, or real IBANs. Use synthetic company names, `.invalid` domains, synthetic VAT IDs, and test IBANs only.
- **Deterministic:** Pin all dates and amounts; fixtures must not depend on host timezones, system fonts, or live network access.
- **Never Weaken Failing Fixtures:** If a compliance check fails, fix the compiler or validator — never relax a fixture to force tests green.
