//! OASIS UBL 2.1 payment, document allowance/charge, tax total, and legal monetary total parsing.

use e_invoice_schema::{
    AllowanceChargeReasonCode, CreditTransfer, CurrencyCode, DocumentAllowanceCharge,
    MonetaryTotals, Money, ParseError, ParseWarningKind, PaymentMeansCode, Rate, TaxBreakdown,
    VatCategoryCode, VatExemptionReasonCode,
};
use jiff::civil::Date;

use super::reader::{
    ElementStart, NS_CAC, NS_CBC, UblDocKind, UblXmlReader, optional_non_empty, parse_bool_strict,
    parse_iso_date, parse_typed, parse_vat_tax_scheme, read_single_optional_id, require_non_empty,
    set_singleton,
};

pub(crate) struct RawPaymentMeans {
    pub(crate) means_code: PaymentMeansCode,
    pub(crate) due_date: Option<Date>,
    pub(crate) remittance_information: Option<String>,
    pub(crate) credit_transfer: Option<CreditTransfer>,
}

pub(crate) struct RawTaxTotal {
    pub(crate) xpath: String,
    pub(crate) tax_amount: Money,
    pub(crate) tax_currency: CurrencyCode,
    pub(crate) tax_amount_xpath: String,
    pub(crate) subtotals: Vec<TaxBreakdown>,
}

pub(crate) struct RawLegalMonetaryTotal {
    pub(crate) xpath: String,
    pub(crate) line_net_total: Option<Money>,
    pub(crate) tax_exclusive_amount: Option<Money>,
    pub(crate) tax_inclusive_amount: Option<Money>,
    pub(crate) allowances_total: Option<Money>,
    pub(crate) charges_total: Option<Money>,
    pub(crate) prepaid_amount: Option<Money>,
    pub(crate) rounding_amount: Option<Money>,
    pub(crate) payable_amount: Option<Money>,
}

/// Parses `cac:PaymentMeans` (`BG-16` / `BG-17`, plus `BT-9` `PaymentDueDate` on `CreditNote`).
pub(crate) fn parse_payment_means(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
    doc_kind: UblDocKind,
) -> Result<RawPaymentMeans, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/payment/means_code",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut means_code: Option<PaymentMeansCode> = None;
    let mut due_date: Option<Date> = None;
    let mut remittance_information: Option<String> = None;
    let mut credit_transfer: Option<CreditTransfer> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "PaymentMeansCode") {
            if child.attrs.contains_key("name") {
                r.push_warning(
                    ParseWarningKind::UnmappedAttribute,
                    child.xpath.clone(),
                    child.ns.clone(),
                    "Unmapped optional EN 16931 payment means text attribute `name` (BT-82).",
                );
            }
            let raw = r.read_text(&child)?;
            let code = parse_typed::<PaymentMeansCode>(&raw, "/payment/means_code", &child.xpath)?;
            set_singleton(&mut means_code, code, "/payment/means_code", &child.xpath)?;
        } else if child.is(NS_CBC, "PaymentDueDate") {
            match doc_kind {
                UblDocKind::CreditNote => {
                    let raw = r.read_text(&child)?;
                    let date = parse_iso_date(&raw, "/due_date", &child.xpath)?;
                    set_singleton(&mut due_date, date, "/due_date", &child.xpath)?;
                }
                UblDocKind::Invoice => {
                    r.warn_and_skip_unmapped(
                        &child,
                        "Unmapped UBL PaymentMeans element `PaymentDueDate` on Invoice; BT-9 maps to root `cbc:DueDate` on Invoice.",
                    )?;
                }
            }
        } else if child.is(NS_CBC, "PaymentID") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(
                    &mut remittance_information,
                    val,
                    "/payment/remittance_information",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_CAC, "PayeeFinancialAccount") {
            if credit_transfer.is_some() {
                r.warn_and_skip_repeated(
                    &child,
                    "Ignored additional PayeeFinancialAccount; canonical Invoice v1.0 models a single CreditTransfer.",
                )?;
            } else {
                credit_transfer = Some(parse_payee_financial_account(r, &child)?);
            }
        } else if child.is(NS_CAC, "CardAccount") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 payment card information `CardAccount` (BG-18).",
            )?;
        } else if child.is(NS_CAC, "PaymentMandate") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 direct debit mandate `PaymentMandate` (BG-19).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside PaymentMeans.", child.local),
            )?;
        }
    }

    let means_code = means_code.ok_or_else(|| ParseError::MissingField {
        field: "/payment/means_code",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(RawPaymentMeans {
        means_code,
        due_date,
        remittance_information,
        credit_transfer,
    })
}

fn parse_payee_financial_account(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<CreditTransfer, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/payment/credit_transfer/iban",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut iban: Option<String> = None;
    let mut account_name: Option<String> = None;
    let mut bic: Option<String> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "ID") {
            let val = require_non_empty(
                r.read_text(&child)?,
                "/payment/credit_transfer/iban",
                &child.xpath,
            )?;
            set_singleton(
                &mut iban,
                val,
                "/payment/credit_transfer/iban",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "Name") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(
                    &mut account_name,
                    val,
                    "/payment/credit_transfer/account_name",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_CAC, "FinancialInstitutionBranch") {
            if let Some(val) = read_single_optional_id(r, &child, "/payment/credit_transfer/bic")? {
                set_singleton(&mut bic, val, "/payment/credit_transfer/bic", &child.xpath)?;
            }
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside PayeeFinancialAccount.",
                    child.local
                ),
            )?;
        }
    }

    let iban = iban.ok_or_else(|| ParseError::MissingField {
        field: "/payment/credit_transfer/iban",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(CreditTransfer {
        iban,
        account_name,
        bic,
    })
}

/// Parses `cac:PaymentTerms` (`BT-20`).
pub(crate) fn parse_payment_terms(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Option<String>, ParseError> {
    if elem.is_empty {
        return Ok(None);
    }

    let mut note: Option<String> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "Note") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut note, val, "/payment/terms_description", &child.xpath)?;
            }
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside PaymentTerms.", child.local),
            )?;
        }
    }

    Ok(note)
}

/// Parses a document-level `cac:AllowanceCharge` (`BG-20` / `BG-21`).
pub(crate) fn parse_document_allowance_charge(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<DocumentAllowanceCharge, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/document_allowances_charges[]/is_charge",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut is_charge: Option<bool> = None;
    let mut reason_code: Option<AllowanceChargeReasonCode> = None;
    let mut reason: Option<String> = None;
    let mut percentage: Option<Rate> = None;
    let mut amount: Option<Money> = None;
    let mut base_amount: Option<Money> = None;
    let mut tax_category: Option<(VatCategoryCode, Option<Rate>)> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "ChargeIndicator") {
            let raw = r.read_text(&child)?;
            let flag = parse_bool_strict(
                &raw,
                "/document_allowances_charges[]/is_charge",
                &child.xpath,
            )?;
            set_singleton(
                &mut is_charge,
                flag,
                "/document_allowances_charges[]/is_charge",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "AllowanceChargeReasonCode") {
            let raw = r.read_text(&child)?;
            let code = parse_typed::<AllowanceChargeReasonCode>(
                &raw,
                "/document_allowances_charges[]/reason_code",
                &child.xpath,
            )?;
            set_singleton(
                &mut reason_code,
                code,
                "/document_allowances_charges[]/reason_code",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "AllowanceChargeReason") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(
                    &mut reason,
                    val,
                    "/document_allowances_charges[]/reason",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_CBC, "MultiplierFactorNumeric") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Rate>(
                &raw,
                "/document_allowances_charges[]/percentage",
                &child.xpath,
            )?;
            set_singleton(
                &mut percentage,
                val,
                "/document_allowances_charges[]/percentage",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "Amount") {
            let val = r.read_doc_currency_amount::<Money>(
                &child,
                "/document_allowances_charges[]/amount",
            )?;
            set_singleton(
                &mut amount,
                val,
                "/document_allowances_charges[]/amount",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "BaseAmount") {
            let val = r.read_doc_currency_amount::<Money>(
                &child,
                "/document_allowances_charges[]/base_amount",
            )?;
            set_singleton(
                &mut base_amount,
                val,
                "/document_allowances_charges[]/base_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_CAC, "TaxCategory") {
            let parsed = parse_allowance_tax_category(r, &child)?;
            set_singleton(
                &mut tax_category,
                parsed,
                "/document_allowances_charges[]/tax_category_code",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside document AllowanceCharge.",
                    child.local
                ),
            )?;
        }
    }

    let is_charge = is_charge.ok_or_else(|| ParseError::MissingField {
        field: "/document_allowances_charges[]/is_charge",
        xml_xpath: elem.xpath.clone(),
    })?;
    let amount = amount.ok_or_else(|| ParseError::MissingField {
        field: "/document_allowances_charges[]/amount",
        xml_xpath: elem.xpath.clone(),
    })?;
    let (tax_category_code, tax_rate_percent) =
        tax_category.ok_or_else(|| ParseError::MissingField {
            field: "/document_allowances_charges[]/tax_category_code",
            xml_xpath: elem.xpath.clone(),
        })?;

    Ok(DocumentAllowanceCharge {
        is_charge,
        amount,
        base_amount,
        percentage,
        tax_category_code,
        tax_rate_percent,
        reason,
        reason_code,
    })
}

fn parse_allowance_tax_category(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<(VatCategoryCode, Option<Rate>), ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/document_allowances_charges[]/tax_category_code",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut category_code: Option<VatCategoryCode> = None;
    let mut rate_percent: Option<Rate> = None;
    let mut tax_scheme_seen: Option<()> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "ID") {
            let raw = r.read_text(&child)?;
            let code = parse_typed::<VatCategoryCode>(
                &raw,
                "/document_allowances_charges[]/tax_category_code",
                &child.xpath,
            )?;
            set_singleton(
                &mut category_code,
                code,
                "/document_allowances_charges[]/tax_category_code",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "Percent") {
            let raw = r.read_text(&child)?;
            let rate = parse_typed::<Rate>(
                &raw,
                "/document_allowances_charges[]/tax_rate_percent",
                &child.xpath,
            )?;
            set_singleton(
                &mut rate_percent,
                rate,
                "/document_allowances_charges[]/tax_rate_percent",
                &child.xpath,
            )?;
        } else if child.is(NS_CAC, "TaxScheme") {
            parse_vat_tax_scheme(r, &child, "/document_allowances_charges[]/tax_scheme")?;
            set_singleton(
                &mut tax_scheme_seen,
                (),
                "/document_allowances_charges[]/tax_scheme",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside document AllowanceCharge TaxCategory.",
                    child.local
                ),
            )?;
        }
    }

    let category_code = category_code.ok_or_else(|| ParseError::MissingField {
        field: "/document_allowances_charges[]/tax_category_code",
        xml_xpath: elem.xpath.clone(),
    })?;
    tax_scheme_seen.ok_or_else(|| ParseError::MissingField {
        field: "/document_allowances_charges[]/tax_scheme",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok((category_code, rate_percent))
}

/// Parses a single `cac:TaxTotal` block (`BT-110` + `BG-23` or `BT-111`).
pub(crate) fn parse_tax_total(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<RawTaxTotal, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/totals/tax_total",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut tax_amount: Option<(Money, CurrencyCode, String)> = None;
    let mut subtotals = Vec::new();

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "TaxAmount") {
            let (amount, ccy) =
                r.read_amount_with_currency::<Money>(&child, "/totals/tax_total")?;
            set_singleton(
                &mut tax_amount,
                (amount, ccy, child.xpath.clone()),
                "/totals/tax_total",
                &child.xpath,
            )?;
        } else if child.is(NS_CAC, "TaxSubtotal") {
            subtotals.push(parse_tax_subtotal(r, &child)?);
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside TaxTotal.", child.local),
            )?;
        }
    }

    let (tax_amount, tax_currency, tax_amount_xpath) =
        tax_amount.ok_or_else(|| ParseError::MissingField {
            field: "/totals/tax_total",
            xml_xpath: elem.xpath.clone(),
        })?;

    Ok(RawTaxTotal {
        xpath: elem.xpath.clone(),
        tax_amount,
        tax_currency,
        tax_amount_xpath,
        subtotals,
    })
}

fn parse_tax_subtotal(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<TaxBreakdown, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/tax_breakdown[]/category_code",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut taxable_amount: Option<Money> = None;
    let mut tax_amount: Option<Money> = None;
    let mut category: Option<SubtotalCategory> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "TaxableAmount") {
            let val =
                r.read_doc_currency_amount::<Money>(&child, "/tax_breakdown[]/taxable_amount")?;
            set_singleton(
                &mut taxable_amount,
                val,
                "/tax_breakdown[]/taxable_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "TaxAmount") {
            let val = r.read_doc_currency_amount::<Money>(&child, "/tax_breakdown[]/tax_amount")?;
            set_singleton(
                &mut tax_amount,
                val,
                "/tax_breakdown[]/tax_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_CAC, "TaxCategory") {
            let parsed = parse_subtotal_tax_category(r, &child)?;
            set_singleton(
                &mut category,
                parsed,
                "/tax_breakdown[]/category_code",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside TaxSubtotal.", child.local),
            )?;
        }
    }

    let taxable_amount = taxable_amount.ok_or_else(|| ParseError::MissingField {
        field: "/tax_breakdown[]/taxable_amount",
        xml_xpath: elem.xpath.clone(),
    })?;
    let tax_amount = tax_amount.ok_or_else(|| ParseError::MissingField {
        field: "/tax_breakdown[]/tax_amount",
        xml_xpath: elem.xpath.clone(),
    })?;
    let category = category.ok_or_else(|| ParseError::MissingField {
        field: "/tax_breakdown[]/category_code",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(TaxBreakdown {
        category_code: category.category_code,
        rate_percent: category.rate_percent,
        taxable_amount,
        tax_amount,
        exemption_reason: category.exemption_reason,
        exemption_reason_code: category.exemption_reason_code,
    })
}

struct SubtotalCategory {
    category_code: VatCategoryCode,
    rate_percent: Option<Rate>,
    exemption_reason: Option<String>,
    exemption_reason_code: Option<VatExemptionReasonCode>,
}

fn parse_subtotal_tax_category(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<SubtotalCategory, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/tax_breakdown[]/category_code",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut category_code: Option<VatCategoryCode> = None;
    let mut rate_percent: Option<Rate> = None;
    let mut exemption_reason_code: Option<VatExemptionReasonCode> = None;
    let mut exemption_reason: Option<String> = None;
    let mut tax_scheme_seen: Option<()> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "ID") {
            let raw = r.read_text(&child)?;
            let code = parse_typed::<VatCategoryCode>(
                &raw,
                "/tax_breakdown[]/category_code",
                &child.xpath,
            )?;
            set_singleton(
                &mut category_code,
                code,
                "/tax_breakdown[]/category_code",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "Percent") {
            let raw = r.read_text(&child)?;
            let rate = parse_typed::<Rate>(&raw, "/tax_breakdown[]/rate_percent", &child.xpath)?;
            set_singleton(
                &mut rate_percent,
                rate,
                "/tax_breakdown[]/rate_percent",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "TaxExemptionReasonCode") {
            let raw = r.read_text(&child)?;
            let code = parse_typed::<VatExemptionReasonCode>(
                &raw,
                "/tax_breakdown[]/exemption_reason_code",
                &child.xpath,
            )?;
            set_singleton(
                &mut exemption_reason_code,
                code,
                "/tax_breakdown[]/exemption_reason_code",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "TaxExemptionReason") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(
                    &mut exemption_reason,
                    val,
                    "/tax_breakdown[]/exemption_reason",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_CAC, "TaxScheme") {
            parse_vat_tax_scheme(r, &child, "/tax_breakdown[]/tax_scheme")?;
            set_singleton(
                &mut tax_scheme_seen,
                (),
                "/tax_breakdown[]/tax_scheme",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside TaxSubtotal TaxCategory.",
                    child.local
                ),
            )?;
        }
    }

    let category_code = category_code.ok_or_else(|| ParseError::MissingField {
        field: "/tax_breakdown[]/category_code",
        xml_xpath: elem.xpath.clone(),
    })?;
    tax_scheme_seen.ok_or_else(|| ParseError::MissingField {
        field: "/tax_breakdown[]/tax_scheme",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(SubtotalCategory {
        category_code,
        rate_percent,
        exemption_reason,
        exemption_reason_code,
    })
}

/// Resolves collected `cac:TaxTotal` elements against `DocumentCurrencyCode` (`BT-5`) and
/// optional `TaxCurrencyCode` (`BT-6`) regardless of element order.
pub(crate) fn finalize_tax_totals(
    raw_tax_totals: Vec<RawTaxTotal>,
    currency_code: CurrencyCode,
    tax_currency_code: Option<CurrencyCode>,
    root_xpath: &str,
) -> Result<(Money, Option<Money>, Vec<TaxBreakdown>), ParseError> {
    let mut tax_total: Option<Money> = None;
    let mut tax_total_in_accounting_currency: Option<Money> = None;
    let mut tax_breakdown: Vec<TaxBreakdown> = Vec::new();
    let mut doc_tax_total_xpath: Option<String> = None;

    for raw in raw_tax_totals {
        if raw.tax_currency == currency_code {
            set_singleton(
                &mut tax_total,
                raw.tax_amount,
                "/totals/tax_total",
                &raw.tax_amount_xpath,
            )?;
            tax_breakdown = raw.subtotals;
            doc_tax_total_xpath = Some(raw.xpath);
        } else if tax_currency_code == Some(raw.tax_currency) {
            if !raw.subtotals.is_empty() {
                return Err(ParseError::InvalidValue {
                    field: "/tax_breakdown",
                    xml_xpath: raw.xpath,
                    value: raw.tax_currency.as_str().to_owned(),
                    reason: "accounting-currency TaxTotal (BT-111) must not contain TaxSubtotal breakdown entries".to_owned(),
                });
            }
            set_singleton(
                &mut tax_total_in_accounting_currency,
                raw.tax_amount,
                "/totals/tax_total_in_accounting_currency",
                &raw.tax_amount_xpath,
            )?;
        } else {
            return Err(ParseError::InvalidValue {
                field: "@currencyID",
                xml_xpath: raw.tax_amount_xpath,
                value: raw.tax_currency.as_str().to_owned(),
                reason: format!(
                    "TaxAmount currencyID `{}` does not match DocumentCurrencyCode `{currency_code}` (BT-5) or TaxCurrencyCode `{tax_currency_code:?}` (BT-6)",
                    raw.tax_currency
                ),
            });
        }
    }

    let tax_total = tax_total.ok_or_else(|| ParseError::MissingField {
        field: "/totals/tax_total",
        xml_xpath: root_xpath.to_owned(),
    })?;

    if tax_breakdown.is_empty() {
        return Err(ParseError::MissingField {
            field: "/tax_breakdown",
            xml_xpath: doc_tax_total_xpath.unwrap_or_else(|| root_xpath.to_owned()),
        });
    }

    Ok((tax_total, tax_total_in_accounting_currency, tax_breakdown))
}

/// Parses `cac:LegalMonetaryTotal` (`BG-22`).
pub(crate) fn parse_legal_monetary_total(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<RawLegalMonetaryTotal, ParseError> {
    let mut totals = RawLegalMonetaryTotal {
        xpath: elem.xpath.clone(),
        line_net_total: None,
        tax_exclusive_amount: None,
        tax_inclusive_amount: None,
        allowances_total: None,
        charges_total: None,
        prepaid_amount: None,
        rounding_amount: None,
        payable_amount: None,
    };

    if elem.is_empty {
        return Ok(totals);
    }

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "LineExtensionAmount") {
            let val = r.read_doc_currency_amount::<Money>(&child, "/totals/line_net_total")?;
            set_singleton(
                &mut totals.line_net_total,
                val,
                "/totals/line_net_total",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "TaxExclusiveAmount") {
            let val =
                r.read_doc_currency_amount::<Money>(&child, "/totals/tax_exclusive_amount")?;
            set_singleton(
                &mut totals.tax_exclusive_amount,
                val,
                "/totals/tax_exclusive_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "TaxInclusiveAmount") {
            let val =
                r.read_doc_currency_amount::<Money>(&child, "/totals/tax_inclusive_amount")?;
            set_singleton(
                &mut totals.tax_inclusive_amount,
                val,
                "/totals/tax_inclusive_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "AllowanceTotalAmount") {
            let val = r.read_doc_currency_amount::<Money>(&child, "/totals/allowances_total")?;
            set_singleton(
                &mut totals.allowances_total,
                val,
                "/totals/allowances_total",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "ChargeTotalAmount") {
            let val = r.read_doc_currency_amount::<Money>(&child, "/totals/charges_total")?;
            set_singleton(
                &mut totals.charges_total,
                val,
                "/totals/charges_total",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "PrepaidAmount") {
            let val = r.read_doc_currency_amount::<Money>(&child, "/totals/prepaid_amount")?;
            set_singleton(
                &mut totals.prepaid_amount,
                val,
                "/totals/prepaid_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "PayableRoundingAmount") {
            let val = r.read_doc_currency_amount::<Money>(&child, "/totals/rounding_amount")?;
            set_singleton(
                &mut totals.rounding_amount,
                val,
                "/totals/rounding_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "PayableAmount") {
            let val = r.read_doc_currency_amount::<Money>(&child, "/totals/payable_amount")?;
            set_singleton(
                &mut totals.payable_amount,
                val,
                "/totals/payable_amount",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside LegalMonetaryTotal.",
                    child.local
                ),
            )?;
        }
    }

    Ok(totals)
}

/// Validates mandatory `BG-22` fields and assembles [`MonetaryTotals`].
pub(crate) fn finalize_monetary_totals(
    raw: RawLegalMonetaryTotal,
    tax_total: Money,
    tax_total_in_accounting_currency: Option<Money>,
) -> Result<MonetaryTotals, ParseError> {
    let line_net_total = raw.line_net_total.ok_or_else(|| ParseError::MissingField {
        field: "/totals/line_net_total",
        xml_xpath: raw.xpath.clone(),
    })?;
    let tax_exclusive_amount =
        raw.tax_exclusive_amount
            .ok_or_else(|| ParseError::MissingField {
                field: "/totals/tax_exclusive_amount",
                xml_xpath: raw.xpath.clone(),
            })?;
    let tax_inclusive_amount =
        raw.tax_inclusive_amount
            .ok_or_else(|| ParseError::MissingField {
                field: "/totals/tax_inclusive_amount",
                xml_xpath: raw.xpath.clone(),
            })?;
    let payable_amount = raw.payable_amount.ok_or_else(|| ParseError::MissingField {
        field: "/totals/payable_amount",
        xml_xpath: raw.xpath.clone(),
    })?;

    Ok(MonetaryTotals {
        line_net_total,
        allowances_total: raw.allowances_total,
        charges_total: raw.charges_total,
        tax_exclusive_amount,
        tax_total,
        tax_total_in_accounting_currency,
        tax_inclusive_amount,
        prepaid_amount: raw.prepaid_amount,
        rounding_amount: raw.rounding_amount,
        payable_amount,
    })
}
