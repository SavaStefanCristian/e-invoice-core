//! Exact fixed-point EN 16931 arithmetic and VAT bucket reconciliation (`BR-CO-10`..`BR-CO-17`,
//! `BR-DEC-*`, `BR-*-08`, and line net reconciliation).
//!
//! Uses exclusively [`rust_decimal::Decimal`] with checked operations, explicit
//! `MidpointAwayFromZero` rounding to scale 2, and [`BTreeMap`] for 100% deterministic
//! diagnostic ordering.

use std::collections::BTreeMap;

use e_invoice_schema::{Invoice, Money, ProfileOverlay, ProfileSpec, Rate, VatCategoryCode};
use rust_decimal::Decimal;

use crate::DiagnosticSink;

/// Deterministic VAT aggregation key.
///
/// Standard-rated (`S`) buckets are keyed by `(category, Some(normalized_rate))` so distinct
/// positive rates (e.g., 19% and 7%) stay separate. All other categories (`Z`, `E`, `AE`, `K`,
/// `G`, `O`) permit at most one `BG-23` breakdown entry per category (`BR-Z/E/AE/IC/G/O-01`)
/// and are keyed by `(category, None)` so EN 16931 `BR-48` (`rate = None`) and XRechnung
/// `BR-DE-14` (`rate = Some(0)`) reconcile identically for Category `O`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct VatBucketKey {
    category: &'static str,
    rate: Option<Decimal>,
}

impl VatBucketKey {
    fn from_category_and_rate(category: VatCategoryCode, rate: Option<Rate>) -> Self {
        let normalized_rate = if category == VatCategoryCode::StandardRate {
            rate.map(|r| r.as_decimal().normalize())
        } else {
            None
        };
        Self {
            category: category.as_str(),
            rate: normalized_rate,
        }
    }
}

fn checked_add(a: Decimal, b: Decimal) -> Option<Decimal> {
    a.checked_add(b)
}

fn checked_sub(a: Decimal, b: Decimal) -> Option<Decimal> {
    a.checked_sub(b)
}

/// Checks defensive `BR-DEC-*` max-2-decimal invariant on a [`Money`] amount.
fn check_money_scale(
    money: Money,
    rule_id: &'static str,
    pointer: impl Into<String>,
    sink: &mut DiagnosticSink,
) {
    if money.scale() > Money::MAX_SCALE {
        sink.error(
            rule_id,
            pointer,
            format!("Monetary amount `{money}` exceeds the EN 16931 maximum of 2 decimal places."),
        );
    }
}

/// Executes all EN 16931 exact decimal arithmetic checks (`BR-CO-10`..`BR-CO-17`, line net,
/// allowance/charge base-percentage checks, and VAT breakdown reconciliation).
pub(crate) fn check_arithmetic(
    invoice: &Invoice,
    profile: &ProfileSpec,
    sink: &mut DiagnosticSink,
) {
    let check_base_pct_pairing = matches!(
        profile.overlay,
        ProfileOverlay::XRechnung30 | ProfileOverlay::PeppolBis30
    );

    // Defensive BR-DEC-* checks on totals
    check_money_scale(
        invoice.totals.line_net_total,
        "BR-DEC-09",
        "/totals/line_net_total",
        sink,
    );
    if let Some(m) = invoice.totals.allowances_total {
        check_money_scale(m, "BR-DEC-10", "/totals/allowances_total", sink);
    }
    if let Some(m) = invoice.totals.charges_total {
        check_money_scale(m, "BR-DEC-11", "/totals/charges_total", sink);
    }
    check_money_scale(
        invoice.totals.tax_exclusive_amount,
        "BR-DEC-12",
        "/totals/tax_exclusive_amount",
        sink,
    );
    check_money_scale(
        invoice.totals.tax_total,
        "BR-DEC-13",
        "/totals/tax_total",
        sink,
    );
    check_money_scale(
        invoice.totals.tax_inclusive_amount,
        "BR-DEC-14",
        "/totals/tax_inclusive_amount",
        sink,
    );
    if let Some(m) = invoice.totals.tax_total_in_accounting_currency {
        check_money_scale(
            m,
            "BR-DEC-15",
            "/totals/tax_total_in_accounting_currency",
            sink,
        );
    }
    if let Some(m) = invoice.totals.prepaid_amount {
        check_money_scale(m, "BR-DEC-16", "/totals/prepaid_amount", sink);
    }
    if let Some(m) = invoice.totals.rounding_amount {
        check_money_scale(m, "BR-DEC-17", "/totals/rounding_amount", sink);
    }
    check_money_scale(
        invoice.totals.payable_amount,
        "BR-DEC-18",
        "/totals/payable_amount",
        sink,
    );

    // 1. Line net reconciliation & VAT bucket accumulation (BTreeMap for determinism)
    let mut line_net_sum = Decimal::ZERO;
    let mut expected_buckets: BTreeMap<VatBucketKey, Decimal> = BTreeMap::new();

    for (idx, line) in invoice.lines.iter().enumerate() {
        let line_ptr = format!("/lines/{idx}");
        check_money_scale(
            line.net_amount,
            "BR-DEC-23",
            format!("{line_ptr}/net_amount"),
            sink,
        );

        let mut line_charges = Decimal::ZERO;
        let mut line_allowances = Decimal::ZERO;

        for (ac_idx, ac) in line.allowances_charges.iter().enumerate() {
            let ac_ptr = format!("{line_ptr}/allowances_charges/{ac_idx}");
            let amt_rule = if ac.is_charge {
                "BR-DEC-27"
            } else {
                "BR-DEC-24"
            };
            let base_rule = if ac.is_charge {
                "BR-DEC-28"
            } else {
                "BR-DEC-25"
            };
            check_money_scale(ac.amount, amt_rule, format!("{ac_ptr}/amount"), sink);
            if let Some(b) = ac.base_amount {
                check_money_scale(b, base_rule, format!("{ac_ptr}/base_amount"), sink);
            }

            check_allowance_charge_percentage(
                ac.amount,
                ac.base_amount,
                ac.percentage,
                &ac_ptr,
                check_base_pct_pairing,
                sink,
            );

            if ac.is_charge {
                line_charges = match checked_add(line_charges, ac.amount.as_decimal()) {
                    Some(v) => v,
                    None => {
                        sink.error(
                            "PEPPOL-EN16931-R120",
                            format!("{line_ptr}/net_amount"),
                            "Decimal overflow summing line charge amounts.",
                        );
                        continue;
                    }
                };
            } else {
                line_allowances = match checked_add(line_allowances, ac.amount.as_decimal()) {
                    Some(v) => v,
                    None => {
                        sink.error(
                            "PEPPOL-EN16931-R120",
                            format!("{line_ptr}/net_amount"),
                            "Decimal overflow summing line allowance amounts.",
                        );
                        continue;
                    }
                };
            }
        }

        // Compute `(qty * price) / base_qty` first to avoid premature repeating-decimal truncation.
        let base_qty = line.price.effective_base_quantity().as_decimal();
        if base_qty > Decimal::ZERO {
            let computed_line = line
                .quantity
                .as_decimal()
                .checked_mul(line.price.net_amount.as_decimal())
                .and_then(|gross| gross.checked_div(base_qty))
                .and_then(|ext| checked_add(ext, line_charges))
                .and_then(|ext| checked_sub(ext, line_allowances));

            match computed_line {
                Some(raw) => {
                    let expected_net = Money::from_decimal_rounded(raw);
                    if line.net_amount.as_decimal() != expected_net.as_decimal() {
                        sink.error(
                            "PEPPOL-EN16931-R120",
                            format!("{line_ptr}/net_amount"),
                            format!(
                                "Line net amount `{}` (BT-131) does not equal expected `{expected_net}` = round2((qty * price) / base_qty + charges - allowances).",
                                line.net_amount
                            ),
                        );
                    }
                }
                None => {
                    sink.error(
                        "PEPPOL-EN16931-R120",
                        format!("{line_ptr}/net_amount"),
                        "Decimal overflow computing line net amount (BT-131).",
                    );
                }
            }
        }

        if let Some(sum) = checked_add(line_net_sum, line.net_amount.as_decimal()) {
            line_net_sum = sum;
        } else {
            sink.error(
                "BR-CO-10",
                "/totals/line_net_total",
                "Decimal overflow summing invoice line net amounts (BT-131).",
            );
        }

        let key =
            VatBucketKey::from_category_and_rate(line.tax.category_code, line.tax.rate_percent);
        let entry = expected_buckets.entry(key).or_insert(Decimal::ZERO);
        if let Some(updated) = checked_add(*entry, line.net_amount.as_decimal()) {
            *entry = updated;
        }
    }

    // 2. Document-level allowances & charges
    let mut doc_allowances_sum = Decimal::ZERO;
    let mut doc_charges_sum = Decimal::ZERO;
    let mut has_doc_allowances = false;
    let mut has_doc_charges = false;

    for (idx, ac) in invoice.document_allowances_charges.iter().enumerate() {
        let ac_ptr = format!("/document_allowances_charges/{idx}");
        let amt_rule = if ac.is_charge {
            "BR-DEC-05"
        } else {
            "BR-DEC-01"
        };
        let base_rule = if ac.is_charge {
            "BR-DEC-06"
        } else {
            "BR-DEC-02"
        };
        check_money_scale(ac.amount, amt_rule, format!("{ac_ptr}/amount"), sink);
        if let Some(b) = ac.base_amount {
            check_money_scale(b, base_rule, format!("{ac_ptr}/base_amount"), sink);
        }

        check_allowance_charge_percentage(
            ac.amount,
            ac.base_amount,
            ac.percentage,
            &ac_ptr,
            check_base_pct_pairing,
            sink,
        );

        let delta = if ac.is_charge {
            has_doc_charges = true;
            if let Some(sum) = checked_add(doc_charges_sum, ac.amount.as_decimal()) {
                doc_charges_sum = sum;
            }
            ac.amount.as_decimal()
        } else {
            has_doc_allowances = true;
            if let Some(sum) = checked_add(doc_allowances_sum, ac.amount.as_decimal()) {
                doc_allowances_sum = sum;
            }
            -ac.amount.as_decimal()
        };

        let key = VatBucketKey::from_category_and_rate(ac.tax_category_code, ac.tax_rate_percent);
        let entry = expected_buckets.entry(key).or_insert(Decimal::ZERO);
        if let Some(updated) = checked_add(*entry, delta) {
            *entry = updated;
        }
    }

    // 3. BR-CO-10: Sum of Invoice line net amounts
    let expected_line_total = Money::from_decimal_rounded(line_net_sum);
    if invoice.totals.line_net_total.as_decimal() != expected_line_total.as_decimal() {
        sink.error(
            "BR-CO-10",
            "/totals/line_net_total",
            format!(
                "Sum of Invoice line net amounts `{}` (BT-106) must equal sum of lines `{expected_line_total}`.",
                invoice.totals.line_net_total
            ),
        );
    }

    // 4. BR-CO-11: Sum of document allowances
    let expected_allowances = Money::from_decimal_rounded(doc_allowances_sum);
    match invoice.totals.allowances_total {
        Some(actual) if !has_doc_allowances => {
            if actual.as_decimal() != Decimal::ZERO {
                sink.error(
                    "BR-CO-11",
                    "/totals/allowances_total",
                    format!(
                        "Document allowances total `{actual}` (BT-107) does not equal sum of document allowances `0.00`."
                    ),
                );
            }
        }
        Some(actual) => {
            if actual.as_decimal() != expected_allowances.as_decimal() {
                sink.error(
                    "BR-CO-11",
                    "/totals/allowances_total",
                    format!(
                        "Document allowances total `{actual}` (BT-107) must equal sum of document allowances `{expected_allowances}`."
                    ),
                );
            }
        }
        None if has_doc_allowances => {
            sink.error(
                "BR-CO-11",
                "/totals/allowances_total",
                format!(
                    "Document allowances total (BT-107) must be provided and equal `{expected_allowances}` when document allowances are present."
                ),
            );
        }
        None => {}
    }

    // 5. BR-CO-12: Sum of document charges
    let expected_charges = Money::from_decimal_rounded(doc_charges_sum);
    match invoice.totals.charges_total {
        Some(actual) if !has_doc_charges => {
            if actual.as_decimal() != Decimal::ZERO {
                sink.error(
                    "BR-CO-12",
                    "/totals/charges_total",
                    format!(
                        "Document charges total `{actual}` (BT-108) does not equal sum of document charges `0.00`."
                    ),
                );
            }
        }
        Some(actual) => {
            if actual.as_decimal() != expected_charges.as_decimal() {
                sink.error(
                    "BR-CO-12",
                    "/totals/charges_total",
                    format!(
                        "Document charges total `{actual}` (BT-108) must equal sum of document charges `{expected_charges}`."
                    ),
                );
            }
        }
        None if has_doc_charges => {
            sink.error(
                "BR-CO-12",
                "/totals/charges_total",
                format!(
                    "Document charges total (BT-108) must be provided and equal `{expected_charges}` when document charges are present."
                ),
            );
        }
        None => {}
    }

    // 6. BR-CO-13: tax_exclusive_amount = line_net_total - allowances_total + charges_total
    let allowances_total = invoice
        .totals
        .allowances_total
        .map_or(Decimal::ZERO, Money::into_inner);
    let charges_total = invoice
        .totals
        .charges_total
        .map_or(Decimal::ZERO, Money::into_inner);
    if let Some(expected_tax_excl) =
        checked_sub(invoice.totals.line_net_total.as_decimal(), allowances_total)
            .and_then(|v| checked_add(v, charges_total))
            .map(Money::from_decimal_rounded)
    {
        if invoice.totals.tax_exclusive_amount.as_decimal() != expected_tax_excl.as_decimal() {
            sink.error(
                "BR-CO-13",
                "/totals/tax_exclusive_amount",
                format!(
                    "Invoice total amount without VAT `{}` (BT-109) must equal `line_net_total - allowances_total + charges_total` (`{expected_tax_excl}`).",
                    invoice.totals.tax_exclusive_amount
                ),
            );
        }
    } else {
        sink.error(
            "BR-CO-13",
            "/totals/tax_exclusive_amount",
            "Decimal overflow computing tax_exclusive_amount (BT-109).",
        );
    }

    // 7. VAT breakdown reconciliation (BR-*-01, BR-*-08, BR-CO-17, BR-DEC-19/20)
    let mut tax_sum = Decimal::ZERO;
    let mut seen_buckets: BTreeMap<VatBucketKey, usize> = BTreeMap::new();

    for (idx, tb) in invoice.tax_breakdown.iter().enumerate() {
        let tb_ptr = format!("/tax_breakdown/{idx}");
        check_money_scale(
            tb.taxable_amount,
            "BR-DEC-19",
            format!("{tb_ptr}/taxable_amount"),
            sink,
        );
        check_money_scale(
            tb.tax_amount,
            "BR-DEC-20",
            format!("{tb_ptr}/tax_amount"),
            sink,
        );

        let key = VatBucketKey::from_category_and_rate(tb.category_code, tb.rate_percent);
        if seen_buckets.insert(key, idx).is_some() {
            sink.error(
                category_cardinality_rule(tb.category_code),
                tb_ptr.clone(),
                format!(
                    "Duplicate VAT breakdown (BG-23) entry for category `{}`.",
                    tb.category_code
                ),
            );
        }

        // Check taxable_amount against bucket sum
        match expected_buckets.get(&key).copied() {
            Some(expected_raw) => {
                let expected_taxable = Money::from_decimal_rounded(expected_raw);
                if tb.taxable_amount.as_decimal() != expected_taxable.as_decimal() {
                    sink.error(
                        category_taxable_rule(tb.category_code),
                        format!("{tb_ptr}/taxable_amount"),
                        format!(
                            "VAT breakdown taxable amount `{}` (BT-116) for category `{}` must equal `{expected_taxable}`.",
                            tb.taxable_amount, tb.category_code
                        ),
                    );
                }
            }
            None => {
                sink.error(
                    category_cardinality_rule(tb.category_code),
                    format!("{tb_ptr}/taxable_amount"),
                    format!(
                        "VAT breakdown (BG-23) for category `{}` has no matching lines or document allowances/charges.",
                        tb.category_code
                    ),
                );
            }
        }

        // BR-CO-17: tax_amount = round2(taxable_amount * rate_percent / 100)
        if tb.category_code == VatCategoryCode::NotSubjectToVat {
            if !tb.tax_amount.is_zero() {
                sink.error(
                    "BR-CO-17",
                    format!("{tb_ptr}/tax_amount"),
                    format!(
                        "VAT breakdown tax amount `{}` (BT-117) for Category `O` must equal `0.00`.",
                        tb.tax_amount
                    ),
                );
            }
        } else if let Some(rate) = tb.rate_percent {
            let expected_tax = tb
                .taxable_amount
                .as_decimal()
                .checked_mul(rate.as_decimal())
                .and_then(|v| v.checked_div(Decimal::ONE_HUNDRED))
                .map(Money::from_decimal_rounded);

            match expected_tax {
                Some(exp) if tb.tax_amount.as_decimal() != exp.as_decimal() => {
                    sink.error(
                        "BR-CO-17",
                        format!("{tb_ptr}/tax_amount"),
                        format!(
                            "VAT breakdown tax amount `{}` (BT-117) must equal `round2(taxable_amount * rate / 100)` (`{exp}`).",
                            tb.tax_amount
                        ),
                    );
                }
                None => {
                    sink.error(
                        "BR-CO-17",
                        format!("{tb_ptr}/tax_amount"),
                        "Decimal overflow computing VAT breakdown tax amount (BT-117).",
                    );
                }
                _ => {}
            }
        }

        if let Some(sum) = checked_add(tax_sum, tb.tax_amount.as_decimal()) {
            tax_sum = sum;
        } else {
            sink.error(
                "BR-CO-14",
                "/totals/tax_total",
                "Decimal overflow summing VAT breakdown tax amounts (BT-117).",
            );
        }
    }

    // Missing VAT breakdown buckets (deterministic order from BTreeMap)
    for (bucket_key, expected_raw) in &expected_buckets {
        if !seen_buckets.contains_key(bucket_key) {
            let expected_taxable = Money::from_decimal_rounded(*expected_raw);
            let rule_id = match bucket_key.category {
                "S" => "BR-S-01",
                "Z" => "BR-Z-01",
                "E" => "BR-E-01",
                "AE" => "BR-AE-01",
                "K" => "BR-IC-01",
                "G" => "BR-G-01",
                "O" => "BR-O-01",
                _ => "BR-CO-18",
            };
            sink.error(
                rule_id,
                "/tax_breakdown",
                format!(
                    "Missing VAT breakdown (BG-23) entry for category `{}` (rate {:?}) with expected taxable amount `{expected_taxable}`.",
                    bucket_key.category, bucket_key.rate
                ),
            );
        }
    }

    // 8. BR-CO-14: tax_total == sum(tax_breakdown[*].tax_amount)
    let expected_tax_total = Money::from_decimal_rounded(tax_sum);
    if invoice.totals.tax_total.as_decimal() != expected_tax_total.as_decimal() {
        sink.error(
            "BR-CO-14",
            "/totals/tax_total",
            format!(
                "Invoice total VAT amount `{}` (BT-110) must equal sum of VAT breakdown tax amounts `{expected_tax_total}`.",
                invoice.totals.tax_total
            ),
        );
    }

    // 9. BR-CO-15: tax_inclusive_amount == tax_exclusive_amount + tax_total
    if let Some(expected_tax_incl) = checked_add(
        invoice.totals.tax_exclusive_amount.as_decimal(),
        invoice.totals.tax_total.as_decimal(),
    )
    .map(Money::from_decimal_rounded)
    {
        if invoice.totals.tax_inclusive_amount.as_decimal() != expected_tax_incl.as_decimal() {
            sink.error(
                "BR-CO-15",
                "/totals/tax_inclusive_amount",
                format!(
                    "Invoice total amount with VAT `{}` (BT-112) must equal `tax_exclusive_amount + tax_total` (`{expected_tax_incl}`).",
                    invoice.totals.tax_inclusive_amount
                ),
            );
        }
    } else {
        sink.error(
            "BR-CO-15",
            "/totals/tax_inclusive_amount",
            "Decimal overflow computing tax_inclusive_amount (BT-112).",
        );
    }

    // 10. BR-CO-16: payable_amount == tax_inclusive_amount - prepaid_amount + rounding_amount
    let prepaid = invoice
        .totals
        .prepaid_amount
        .map_or(Decimal::ZERO, Money::into_inner);
    let rounding = invoice
        .totals
        .rounding_amount
        .map_or(Decimal::ZERO, Money::into_inner);
    if let Some(expected_payable) =
        checked_sub(invoice.totals.tax_inclusive_amount.as_decimal(), prepaid)
            .and_then(|v| checked_add(v, rounding))
            .map(Money::from_decimal_rounded)
    {
        if invoice.totals.payable_amount.as_decimal() != expected_payable.as_decimal() {
            sink.error(
                "BR-CO-16",
                "/totals/payable_amount",
                format!(
                    "Amount due for payment `{}` (BT-115) must equal `tax_inclusive_amount - prepaid_amount + rounding_amount` (`{expected_payable}`).",
                    invoice.totals.payable_amount
                ),
            );
        }
    } else {
        sink.error(
            "BR-CO-16",
            "/totals/payable_amount",
            "Decimal overflow computing payable_amount (BT-115).",
        );
    }
}

fn check_allowance_charge_percentage(
    amount: Money,
    base_amount: Option<Money>,
    percentage: Option<Rate>,
    ac_ptr: &str,
    enforce_pairing: bool,
    sink: &mut DiagnosticSink,
) {
    match (base_amount, percentage) {
        (Some(base), Some(pct)) => {
            if let Some(expected) = base
                .as_decimal()
                .checked_mul(pct.as_decimal())
                .and_then(|v| v.checked_div(Decimal::ONE_HUNDRED))
                .map(Money::from_decimal_rounded)
                && amount.as_decimal() != expected.as_decimal()
            {
                sink.error(
                    "PEPPOL-EN16931-R040",
                    format!("{ac_ptr}/amount"),
                    format!(
                        "Allowance/charge amount `{amount}` must equal `round2(base_amount * percentage / 100)` (`{expected}`)."
                    ),
                );
            }
        }
        (None, Some(_)) if enforce_pairing => {
            sink.error(
                "PEPPOL-EN16931-R041",
                format!("{ac_ptr}/base_amount"),
                "Allowance/charge `base_amount` must be provided when `percentage` is supplied.",
            );
        }
        (Some(_), None) if enforce_pairing => {
            sink.error(
                "PEPPOL-EN16931-R042",
                format!("{ac_ptr}/percentage"),
                "Allowance/charge `percentage` must be provided when `base_amount` is supplied.",
            );
        }
        _ => {}
    }
}

const fn category_cardinality_rule(cat: VatCategoryCode) -> &'static str {
    match cat {
        VatCategoryCode::StandardRate => "BR-S-01",
        VatCategoryCode::ZeroRated => "BR-Z-01",
        VatCategoryCode::Exempt => "BR-E-01",
        VatCategoryCode::ReverseCharge => "BR-AE-01",
        VatCategoryCode::IntraCommunitySupply => "BR-IC-01",
        VatCategoryCode::ExportOutsideEu => "BR-G-01",
        VatCategoryCode::NotSubjectToVat => "BR-O-01",
    }
}

const fn category_taxable_rule(cat: VatCategoryCode) -> &'static str {
    match cat {
        VatCategoryCode::StandardRate => "BR-S-08",
        VatCategoryCode::ZeroRated => "BR-Z-08",
        VatCategoryCode::Exempt => "BR-E-08",
        VatCategoryCode::ReverseCharge => "BR-AE-08",
        VatCategoryCode::IntraCommunitySupply => "BR-IC-08",
        VatCategoryCode::ExportOutsideEu => "BR-G-08",
        VatCategoryCode::NotSubjectToVat => "BR-O-08",
    }
}
