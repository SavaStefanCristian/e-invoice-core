# Synthetic Golden Invoice Fixtures

This directory stores synthetic golden valid and invalid canonical EN 16931 JSON invoice fixtures used by unit tests and the local compliance oracle suite (`crates/compliance-tests`).

## Rules

- **Strictly Synthetic / Zero PII:** Never commit real customer invoices, real names, real email addresses, real VAT IDs, or real IBANs. Use synthetic company names, `.invalid` domains, synthetic VAT IDs, and test IBANs only.
- **Deterministic:** Pin all dates and amounts; fixtures must not depend on host timezones, system fonts, or live network access.
- **Never Weaken Failing Fixtures:** If a compliance check fails, fix the compiler or validator — never relax a fixture to force tests green.
