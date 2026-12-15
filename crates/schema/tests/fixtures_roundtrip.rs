//! Integration tests verifying all synthetic golden fixtures under `fixtures/`.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use e_invoice_schema::{ElectronicAddressScheme, Invoice, Money, Rate};
use rust_decimal::Decimal;

type TestResult<T = ()> = Result<T, Box<dyn Error>>;
type VatBucketKey = (&'static str, Option<Rate>);

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
}

fn sorted_json_files(dir: &Path) -> TestResult<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

fn verify_lossless_roundtrip(path: &Path) -> TestResult<Invoice> {
    let raw = fs::read_to_string(path)?;
    let raw_value: serde_json::Value = serde_json::from_str(&raw)?;
    let invoice: Invoice = serde_json::from_str(&raw)?;

    let reserialized = serde_json::to_string_pretty(&invoice)?;
    let reserialized_value: serde_json::Value = serde_json::from_str(&reserialized)?;

    assert_eq!(
        reserialized_value,
        raw_value,
        "JSON value round-trip mismatch for {}",
        path.display()
    );

    let reparsed: Invoice = serde_json::from_str(&reserialized)?;
    assert_eq!(
        reparsed,
        invoice,
        "Invoice struct round-trip mismatch for {}",
        path.display()
    );

    Ok(invoice)
}

fn assert_synthetic_zero_pii(path: &Path, invoice: &Invoice) {
    let check_email = |label: &str, email: &str| {
        assert!(
            email.ends_with(".invalid"),
            "{}: {label} `{email}` must use RFC 2606 `.invalid` domain",
            path.display()
        );
    };

    if let Some(contact) = &invoice.seller.contact
        && let Some(email) = &contact.email
    {
        check_email("seller.contact.email", email);
    }
    if let Some(contact) = &invoice.buyer.contact
        && let Some(email) = &contact.email
    {
        check_email("buyer.contact.email", email);
    }
    if let Some(eas) = &invoice.seller.electronic_address
        && eas.scheme_id == ElectronicAddressScheme::EM
    {
        check_email("seller.electronic_address.value", &eas.value);
    }
    if let Some(eas) = &invoice.buyer.electronic_address
        && eas.scheme_id == ElectronicAddressScheme::EM
    {
        check_email("buyer.electronic_address.value", &eas.value);
    }
}

fn assert_exact_en16931_arithmetic(path: &Path, invoice: &Invoice) {
    assert!(
        !invoice.lines.is_empty(),
        "{}: lines must be non-empty",
        path.display()
    );
    assert!(
        !invoice.tax_breakdown.is_empty(),
        "{}: tax_breakdown must be non-empty",
        path.display()
    );

    // Line-level net amount reconciliation + bucket accumulation for VAT breakdown
    let mut line_net_sum = Decimal::ZERO;
    let mut buckets: BTreeMap<VatBucketKey, Decimal> = BTreeMap::new();

    for line in &invoice.lines {
        assert!(
            line.tax
                .category_code
                .is_rate_allowed(line.tax.rate_percent),
            "{}: line `{}` has disallowed VAT rate {:?} for category {}",
            path.display(),
            line.id,
            line.tax.rate_percent,
            line.tax.category_code
        );

        let base_qty = line.price.effective_base_quantity().as_decimal();
        assert!(
            base_qty > Decimal::ZERO,
            "{}: base_quantity must be > 0",
            path.display()
        );

        let mut line_charges = Decimal::ZERO;
        let mut line_allowances = Decimal::ZERO;
        for ac in &line.allowances_charges {
            if ac.is_charge {
                line_charges += ac.amount.as_decimal();
            } else {
                line_allowances += ac.amount.as_decimal();
            }
        }

        let expected_line_net = Money::from_decimal_rounded(
            (line.quantity.as_decimal() * (line.price.net_amount.as_decimal() / base_qty))
                + line_charges
                - line_allowances,
        );
        assert_eq!(
            line.net_amount,
            expected_line_net,
            "{}: line `{}` net_amount mismatch",
            path.display(),
            line.id
        );

        line_net_sum += line.net_amount.as_decimal();

        let key = (line.tax.category_code.as_str(), line.tax.rate_percent);
        *buckets.entry(key).or_insert(Decimal::ZERO) += line.net_amount.as_decimal();
    }

    // Document-level allowances & charges
    let mut doc_allowances = Decimal::ZERO;
    let mut doc_charges = Decimal::ZERO;
    let mut has_doc_allowances = false;
    let mut has_doc_charges = false;

    for ac in &invoice.document_allowances_charges {
        assert!(
            ac.tax_category_code.is_rate_allowed(ac.tax_rate_percent),
            "{}: document allowance/charge has disallowed rate {:?} for category {}",
            path.display(),
            ac.tax_rate_percent,
            ac.tax_category_code
        );

        let signed_delta = if ac.is_charge {
            has_doc_charges = true;
            doc_charges += ac.amount.as_decimal();
            ac.amount.as_decimal()
        } else {
            has_doc_allowances = true;
            doc_allowances += ac.amount.as_decimal();
            -ac.amount.as_decimal()
        };

        let key = (ac.tax_category_code.as_str(), ac.tax_rate_percent);
        *buckets.entry(key).or_insert(Decimal::ZERO) += signed_delta;
    }

    // BR-CO-10
    assert_eq!(
        invoice.totals.line_net_total.as_decimal(),
        line_net_sum,
        "{}: BR-CO-10 line_net_total mismatch",
        path.display()
    );

    // BR-CO-11
    let allowances_total = invoice
        .totals
        .allowances_total
        .map_or(Decimal::ZERO, Money::into_inner);
    if has_doc_allowances || invoice.totals.allowances_total.is_some() {
        assert_eq!(
            allowances_total,
            doc_allowances,
            "{}: BR-CO-11 allowances_total mismatch",
            path.display()
        );
    }

    // BR-CO-12
    let charges_total = invoice
        .totals
        .charges_total
        .map_or(Decimal::ZERO, Money::into_inner);
    if has_doc_charges || invoice.totals.charges_total.is_some() {
        assert_eq!(
            charges_total,
            doc_charges,
            "{}: BR-CO-12 charges_total mismatch",
            path.display()
        );
    }

    // BR-CO-13
    assert_eq!(
        invoice.totals.tax_exclusive_amount.as_decimal(),
        line_net_sum - allowances_total + charges_total,
        "{}: BR-CO-13 tax_exclusive_amount mismatch",
        path.display()
    );

    // VAT breakdown reconciliation & BR-CO-17
    assert_eq!(
        invoice.tax_breakdown.len(),
        buckets.len(),
        "{}: tax_breakdown count does not match distinct (category, rate) buckets",
        path.display()
    );

    let mut tax_sum = Decimal::ZERO;
    for tb in &invoice.tax_breakdown {
        assert!(
            tb.category_code.is_rate_allowed(tb.rate_percent),
            "{}: tax_breakdown has disallowed rate {:?} for category {}",
            path.display(),
            tb.rate_percent,
            tb.category_code
        );

        let key = (tb.category_code.as_str(), tb.rate_percent);
        let expected_taxable = buckets.get(&key).copied();
        assert_eq!(
            Some(tb.taxable_amount.as_decimal()),
            expected_taxable,
            "{}: VAT taxable_amount mismatch for {:?}",
            path.display(),
            key
        );

        let expected_tax = match tb.rate_percent {
            Some(rate) => {
                Money::from_decimal_rounded(tb.taxable_amount.as_decimal() * rate.as_fraction())
            }
            None => Money::zero(),
        };
        assert_eq!(
            tb.tax_amount,
            expected_tax,
            "{}: BR-CO-17 VAT tax_amount mismatch for {:?}",
            path.display(),
            key
        );

        tax_sum += tb.tax_amount.as_decimal();
    }

    // BR-CO-14
    assert_eq!(
        invoice.totals.tax_total.as_decimal(),
        tax_sum,
        "{}: BR-CO-14 tax_total mismatch",
        path.display()
    );

    // BR-CO-15
    assert_eq!(
        invoice.totals.tax_inclusive_amount.as_decimal(),
        invoice.totals.tax_exclusive_amount.as_decimal() + invoice.totals.tax_total.as_decimal(),
        "{}: BR-CO-15 tax_inclusive_amount mismatch",
        path.display()
    );

    // BR-CO-16
    let prepaid = invoice
        .totals
        .prepaid_amount
        .map_or(Decimal::ZERO, Money::into_inner);
    let rounding = invoice
        .totals
        .rounding_amount
        .map_or(Decimal::ZERO, Money::into_inner);
    assert_eq!(
        invoice.totals.payable_amount.as_decimal(),
        invoice.totals.tax_inclusive_amount.as_decimal() - prepaid + rounding,
        "{}: BR-CO-16 payable_amount mismatch",
        path.display()
    );

    // Dual-currency check (BR-53)
    if let Some(tax_ccy) = invoice.tax_currency_code {
        assert_ne!(
            tax_ccy,
            invoice.currency_code,
            "{}: BR-53 tax_currency_code must differ from currency_code",
            path.display()
        );
        assert!(
            invoice.totals.tax_total_in_accounting_currency.is_some(),
            "{}: BR-53 tax_total_in_accounting_currency must be present when tax_currency_code is set",
            path.display()
        );
    }
}

#[test]
fn all_valid_fixtures_roundtrip_losslessly_and_satisfy_en16931_arithmetic() -> TestResult {
    let dir = fixtures_dir().join("valid");
    let files = sorted_json_files(&dir)?;
    assert_eq!(files.len(), 6, "expected exactly 6 valid golden fixtures");

    for path in files {
        let invoice = verify_lossless_roundtrip(&path)?;
        assert_synthetic_zero_pii(&path, &invoice);
        assert_exact_en16931_arithmetic(&path, &invoice);
    }
    Ok(())
}

#[test]
fn all_compliance_negative_fixtures_deserialize_and_roundtrip_cleanly() -> TestResult {
    let dir = fixtures_dir().join("invalid").join("compliance");
    let files = sorted_json_files(&dir)?;
    assert_eq!(
        files.len(),
        6,
        "expected exactly 6 compliance-negative fixtures"
    );

    for path in files {
        let invoice = verify_lossless_roundtrip(&path)?;
        assert_synthetic_zero_pii(&path, &invoice);
    }
    Ok(())
}

#[test]
fn all_schema_invalid_fixtures_fail_deserialization() -> TestResult {
    let dir = fixtures_dir().join("invalid").join("schema");
    let files = sorted_json_files(&dir)?;
    assert_eq!(files.len(), 8, "expected exactly 8 schema-invalid fixtures");

    for path in files {
        let raw = fs::read_to_string(&path)?;
        let result = serde_json::from_str::<Invoice>(&raw);
        assert!(
            result.is_err(),
            "schema-invalid fixture {} unexpectedly deserialized cleanly",
            path.display()
        );
    }
    Ok(())
}

#[test]
fn omitted_optional_fields_deserialize_identically_to_explicit_nulls() -> TestResult {
    let minimal_json = r#"{
      "schema_version": "1.0",
      "id": "INV-MIN-001",
      "issue_date": "2026-10-15",
      "type_code": "380",
      "currency_code": "EUR",
      "seller": {
        "name": "Nordlicht Cloud GmbH",
        "address": { "country_code": "DE" }
      },
      "buyer": {
        "name": "Helios Beratung AG",
        "address": { "country_code": "DE" }
      },
      "lines": [
        {
          "id": "1",
          "quantity": "1",
          "unit_code": "C62",
          "net_amount": "100.00",
          "price": { "net_amount": "100.00" },
          "item": { "name": "Consulting" },
          "tax": { "category_code": "S", "rate_percent": "19.00" }
        }
      ],
      "tax_breakdown": [
        {
          "category_code": "S",
          "rate_percent": "19.00",
          "taxable_amount": "100.00",
          "tax_amount": "19.00"
        }
      ],
      "totals": {
        "line_net_total": "100.00",
        "tax_exclusive_amount": "100.00",
        "tax_total": "19.00",
        "tax_inclusive_amount": "119.00",
        "payable_amount": "119.00"
      }
    }"#;

    let invoice: Invoice = serde_json::from_str(minimal_json)?;
    assert!(invoice.payment.is_none());
    assert!(invoice.notes.is_empty());
    assert!(invoice.preceding_invoices.is_empty());
    assert!(invoice.document_allowances_charges.is_empty());

    // Re-serialization emits explicit nulls and round-trips cleanly.
    let serialized = serde_json::to_string(&invoice)?;
    let value: serde_json::Value = serde_json::from_str(&serialized)?;
    assert_eq!(value.get("payment"), Some(&serde_json::Value::Null));
    assert_eq!(value.get("due_date"), Some(&serde_json::Value::Null));

    let reparsed: Invoice = serde_json::from_str(&serialized)?;
    assert_eq!(reparsed, invoice);
    Ok(())
}
