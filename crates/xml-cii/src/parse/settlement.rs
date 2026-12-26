//! UN/CEFACT CII D16B header trade settlement parsing (`ApplicableHeaderTradeSettlement`).

use e_invoice_schema::{
    AllowanceChargeReasonCode, BillingPeriod, CreditTransfer, CurrencyCode,
    DocumentAllowanceCharge, MonetaryTotals, Money, ParseError, PaymentInstructions,
    PaymentMeansCode, PrecedingInvoiceReference, Rate, TaxBreakdown, VatCategoryCode,
    VatExemptionReasonCode,
};
use jiff::civil::Date;

use super::reader::{
    CiiXmlReader, ElementStart, NS_QDT, NS_RAM, NS_UDT, optional_non_empty, parse_charge_indicator,
    parse_typed, require_non_empty, set_singleton, validate_vat_type_code,
};

pub(crate) struct HeaderSettlement {
    pub(crate) currency_code: CurrencyCode,
    pub(crate) tax_currency_code: Option<CurrencyCode>,
    pub(crate) due_date: Option<Date>,
    pub(crate) billing_period: Option<BillingPeriod>,
    pub(crate) payment: Option<PaymentInstructions>,
    pub(crate) document_allowances_charges: Vec<DocumentAllowanceCharge>,
    pub(crate) tax_breakdown: Vec<TaxBreakdown>,
    pub(crate) totals: MonetaryTotals,
    pub(crate) preceding_invoices: Vec<PrecedingInvoiceReference>,
}

struct RawMonetarySummation {
    xpath: String,
    line_net_total: Option<Money>,
    charges_total: Option<Money>,
    allowances_total: Option<Money>,
    tax_exclusive_amount: Option<Money>,
    tax_totals: Vec<(CurrencyCode, Money, String)>,
    rounding_amount: Option<Money>,
    tax_inclusive_amount: Option<Money>,
    prepaid_amount: Option<Money>,
    payable_amount: Option<Money>,
}

struct RawPaymentMeans {
    means_code: PaymentMeansCode,
    credit_transfer: Option<CreditTransfer>,
}

struct RawPaymentTerms {
    terms_description: Option<String>,
    due_date: Option<Date>,
}

/// Parses `ram:ApplicableHeaderTradeSettlement`.
pub(crate) fn parse_header_settlement(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<HeaderSettlement, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/currency_code",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut remittance_information: Option<String> = None;
    let mut tax_currency_code: Option<CurrencyCode> = None;
    let mut currency_code: Option<CurrencyCode> = None;
    let mut payment_means: Option<RawPaymentMeans> = None;
    let mut tax_breakdown = Vec::new();
    let mut billing_period: Option<BillingPeriod> = None;
    let mut document_allowances_charges = Vec::new();
    let mut payment_terms: Option<RawPaymentTerms> = None;
    let mut raw_totals: Option<RawMonetarySummation> = None;
    let mut preceding_invoices = Vec::new();

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "PaymentReference") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(
                    &mut remittance_information,
                    val,
                    "/payment/remittance_information",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_RAM, "TaxCurrencyCode") {
            let raw = r.read_text(&child)?;
            let ccy = parse_typed::<CurrencyCode>(&raw, "/tax_currency_code", &child.xpath)?;
            set_singleton(
                &mut tax_currency_code,
                ccy,
                "/tax_currency_code",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "InvoiceCurrencyCode") {
            let raw = r.read_text(&child)?;
            let ccy = parse_typed::<CurrencyCode>(&raw, "/currency_code", &child.xpath)?;
            set_singleton(&mut currency_code, ccy, "/currency_code", &child.xpath)?;
        } else if child.is(NS_RAM, "SpecifiedTradeSettlementPaymentMeans") {
            if payment_means.is_some() {
                r.warn_and_skip_repeated(
                    &child,
                    "Ignored additional SpecifiedTradeSettlementPaymentMeans; canonical Invoice v1.0 models a single PaymentInstructions.",
                )?;
            } else {
                payment_means = Some(parse_payment_means(r, &child)?);
            }
        } else if child.is(NS_RAM, "ApplicableTradeTax") {
            tax_breakdown.push(parse_tax_breakdown(r, &child)?);
        } else if child.is(NS_RAM, "BillingSpecifiedPeriod") {
            let parsed = parse_billing_period(r, &child)?;
            if let Some(bp) = parsed {
                set_singleton(&mut billing_period, bp, "/billing_period", &child.xpath)?;
            }
        } else if child.is(NS_RAM, "SpecifiedTradeAllowanceCharge") {
            document_allowances_charges.push(parse_document_allowance_charge(r, &child)?);
        } else if child.is(NS_RAM, "SpecifiedTradePaymentTerms") {
            if payment_terms.is_some() {
                r.warn_and_skip_repeated(
                    &child,
                    "Ignored additional SpecifiedTradePaymentTerms; canonical Invoice v1.0 models a single payment terms block.",
                )?;
            } else {
                payment_terms = Some(parse_payment_terms(r, &child)?);
            }
        } else if child.is(NS_RAM, "SpecifiedTradeSettlementHeaderMonetarySummation") {
            let parsed = parse_monetary_summation(r, &child)?;
            set_singleton(&mut raw_totals, parsed, "/totals", &child.xpath)?;
        } else if child.is(NS_RAM, "InvoiceReferencedDocument") {
            preceding_invoices.push(parse_preceding_invoice(r, &child)?);
        } else if child.is(NS_RAM, "CreditorReferenceID") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 bank assigned creditor identifier `CreditorReferenceID` (BT-90).",
            )?;
        } else if child.is(NS_RAM, "PayeeTradeParty") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 Payee party `PayeeTradeParty` (BG-10).",
            )?;
        } else if child.is(NS_RAM, "ReceivableSpecifiedTradeAccountingAccount") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 buyer accounting reference `ReceivableSpecifiedTradeAccountingAccount` (BT-19).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside ApplicableHeaderTradeSettlement.",
                    child.local
                ),
            )?;
        }
    }

    let currency_code = currency_code.ok_or_else(|| ParseError::MissingField {
        field: "/currency_code",
        xml_xpath: elem.xpath.clone(),
    })?;

    if tax_breakdown.is_empty() {
        return Err(ParseError::MissingField {
            field: "/tax_breakdown",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let raw_totals = raw_totals.ok_or_else(|| ParseError::MissingField {
        field: "/totals",
        xml_xpath: elem.xpath.clone(),
    })?;
    let totals = finalize_monetary_totals(raw_totals, currency_code, tax_currency_code)?;

    let (terms_description, due_date) = match payment_terms {
        Some(terms) => (terms.terms_description, terms.due_date),
        None => (None, None),
    };
    let (means_code, credit_transfer) = match payment_means {
        Some(pm) => (Some(pm.means_code), pm.credit_transfer),
        None => (None, None),
    };

    let payment = if means_code.is_some()
        || remittance_information.is_some()
        || terms_description.is_some()
        || credit_transfer.is_some()
    {
        Some(PaymentInstructions {
            means_code,
            remittance_information,
            terms_description,
            credit_transfer,
        })
    } else {
        None
    };

    Ok(HeaderSettlement {
        currency_code,
        tax_currency_code,
        due_date,
        billing_period,
        payment,
        document_allowances_charges,
        tax_breakdown,
        totals,
        preceding_invoices,
    })
}

fn parse_payment_means(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<RawPaymentMeans, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/payment/means_code",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut means_code: Option<PaymentMeansCode> = None;
    let mut account: Option<(String, Option<String>)> = None;
    let mut bic: Option<(String, String)> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "TypeCode") {
            let raw = r.read_text(&child)?;
            let code = parse_typed::<PaymentMeansCode>(&raw, "/payment/means_code", &child.xpath)?;
            set_singleton(&mut means_code, code, "/payment/means_code", &child.xpath)?;
        } else if child.is(NS_RAM, "PayeePartyCreditorFinancialAccount") {
            if account.is_some() {
                r.warn_and_skip_repeated(
                    &child,
                    "Ignored additional PayeePartyCreditorFinancialAccount; canonical Invoice v1.0 models a single CreditTransfer.",
                )?;
            } else {
                account = parse_creditor_account(r, &child)?;
            }
        } else if child.is(NS_RAM, "PayeeSpecifiedCreditorFinancialInstitution") {
            if let Some(parsed_bic) = parse_creditor_institution(r, &child)? {
                set_singleton(
                    &mut bic,
                    (parsed_bic, child.xpath.clone()),
                    "/payment/credit_transfer/bic",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_RAM, "Information") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 payment means text `Information` (BT-82).",
            )?;
        } else if child.is(NS_RAM, "ApplicableTradeSettlementFinancialCard") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 payment card information `ApplicableTradeSettlementFinancialCard` (BG-18).",
            )?;
        } else if child.is(NS_RAM, "PayerPartyDebtorFinancialAccount") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 direct debit debtor account `PayerPartyDebtorFinancialAccount` (BG-19).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside SpecifiedTradeSettlementPaymentMeans.",
                    child.local
                ),
            )?;
        }
    }

    let means_code = means_code.ok_or_else(|| ParseError::MissingField {
        field: "/payment/means_code",
        xml_xpath: elem.xpath.clone(),
    })?;

    let credit_transfer = match (account, bic) {
        (Some((iban, account_name)), bic_opt) => Some(CreditTransfer {
            iban,
            account_name,
            bic: bic_opt.map(|(b, _)| b),
        }),
        (None, Some((_, bic_xpath))) => {
            return Err(ParseError::MissingField {
                field: "/payment/credit_transfer/iban",
                xml_xpath: bic_xpath,
            });
        }
        (None, None) => None,
    };

    Ok(RawPaymentMeans {
        means_code,
        credit_transfer,
    })
}

fn parse_creditor_account(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Option<(String, Option<String>)>, ParseError> {
    if elem.is_empty {
        return Ok(None);
    }

    let mut iban: Option<String> = None;
    let mut account_name: Option<String> = None;
    let mut saw_proprietary = false;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "IBANID") {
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
        } else if child.is(NS_RAM, "AccountName") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(
                    &mut account_name,
                    val,
                    "/payment/credit_transfer/account_name",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_RAM, "ProprietaryID") {
            saw_proprietary = true;
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped non-IBAN `ProprietaryID` inside PayeePartyCreditorFinancialAccount.",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside PayeePartyCreditorFinancialAccount.",
                    child.local
                ),
            )?;
        }
    }

    match iban {
        Some(iban) => Ok(Some((iban, account_name))),
        None if account_name.is_some() && !saw_proprietary => Err(ParseError::MissingField {
            field: "/payment/credit_transfer/iban",
            xml_xpath: elem.xpath.clone(),
        }),
        None => Ok(None),
    }
}

fn parse_creditor_institution(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Option<String>, ParseError> {
    if elem.is_empty {
        return Ok(None);
    }

    let mut bic: Option<String> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "BICID") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut bic, val, "/payment/credit_transfer/bic", &child.xpath)?;
            }
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside PayeeSpecifiedCreditorFinancialInstitution.",
                    child.local
                ),
            )?;
        }
    }

    Ok(bic)
}

fn parse_tax_breakdown(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<TaxBreakdown, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/tax_breakdown[]/category_code",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut type_code_seen: Option<()> = None;
    let mut tax_amount: Option<Money> = None;
    let mut taxable_amount: Option<Money> = None;
    let mut category_code: Option<VatCategoryCode> = None;
    let mut rate_percent: Option<Rate> = None;
    let mut exemption_reason: Option<String> = None;
    let mut exemption_reason_code: Option<VatExemptionReasonCode> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "CalculatedAmount") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Money>(&raw, "/tax_breakdown[]/tax_amount", &child.xpath)?;
            set_singleton(
                &mut tax_amount,
                val,
                "/tax_breakdown[]/tax_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "TypeCode") {
            let raw = r.read_text(&child)?;
            validate_vat_type_code(&raw, "/tax_breakdown[]/type_code", &child.xpath)?;
            set_singleton(
                &mut type_code_seen,
                (),
                "/tax_breakdown[]/type_code",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "ExemptionReason") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(
                    &mut exemption_reason,
                    val,
                    "/tax_breakdown[]/exemption_reason",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_RAM, "BasisAmount") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Money>(&raw, "/tax_breakdown[]/taxable_amount", &child.xpath)?;
            set_singleton(
                &mut taxable_amount,
                val,
                "/tax_breakdown[]/taxable_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "CategoryCode") {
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
        } else if child.is(NS_RAM, "ExemptionReasonCode") {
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
        } else if child.is(NS_RAM, "RateApplicablePercent") {
            let raw = r.read_text(&child)?;
            let rate = parse_typed::<Rate>(&raw, "/tax_breakdown[]/rate_percent", &child.xpath)?;
            set_singleton(
                &mut rate_percent,
                rate,
                "/tax_breakdown[]/rate_percent",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "TaxPointDate") || child.is(NS_RAM, "DueDateTypeCode") {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped optional EN 16931 VAT tax point element `{}` (BT-7/BT-8).",
                    child.local
                ),
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside header ApplicableTradeTax.",
                    child.local
                ),
            )?;
        }
    }

    let category_code = category_code.ok_or_else(|| ParseError::MissingField {
        field: "/tax_breakdown[]/category_code",
        xml_xpath: elem.xpath.clone(),
    })?;
    let taxable_amount = taxable_amount.ok_or_else(|| ParseError::MissingField {
        field: "/tax_breakdown[]/taxable_amount",
        xml_xpath: elem.xpath.clone(),
    })?;
    let tax_amount = tax_amount.ok_or_else(|| ParseError::MissingField {
        field: "/tax_breakdown[]/tax_amount",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(TaxBreakdown {
        category_code,
        rate_percent,
        taxable_amount,
        tax_amount,
        exemption_reason,
        exemption_reason_code,
    })
}

fn parse_billing_period(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Option<BillingPeriod>, ParseError> {
    if elem.is_empty {
        return Ok(None);
    }

    let mut start_date: Option<Date> = None;
    let mut end_date: Option<Date> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "StartDateTime") {
            let d = r.read_date_102_wrapper(&child, NS_UDT, "/billing_period/start_date")?;
            set_singleton(
                &mut start_date,
                d,
                "/billing_period/start_date",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "EndDateTime") {
            let d = r.read_date_102_wrapper(&child, NS_UDT, "/billing_period/end_date")?;
            set_singleton(&mut end_date, d, "/billing_period/end_date", &child.xpath)?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside BillingSpecifiedPeriod.",
                    child.local
                ),
            )?;
        }
    }

    if start_date.is_none() && end_date.is_none() {
        Ok(None)
    } else {
        Ok(Some(BillingPeriod {
            start_date,
            end_date,
        }))
    }
}

fn parse_document_allowance_charge(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<DocumentAllowanceCharge, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/document_allowances_charges[]/is_charge",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut is_charge: Option<bool> = None;
    let mut amount: Option<Money> = None;
    let mut base_amount: Option<Money> = None;
    let mut percentage: Option<Rate> = None;
    let mut reason: Option<String> = None;
    let mut reason_code: Option<AllowanceChargeReasonCode> = None;
    let mut category_tax: Option<(VatCategoryCode, Option<Rate>)> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "ChargeIndicator") {
            let flag =
                parse_charge_indicator(r, &child, "/document_allowances_charges[]/is_charge")?;
            set_singleton(
                &mut is_charge,
                flag,
                "/document_allowances_charges[]/is_charge",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "CalculationPercent") {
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
        } else if child.is(NS_RAM, "BasisAmount") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Money>(
                &raw,
                "/document_allowances_charges[]/base_amount",
                &child.xpath,
            )?;
            set_singleton(
                &mut base_amount,
                val,
                "/document_allowances_charges[]/base_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "ActualAmount") {
            let raw = r.read_text(&child)?;
            let val =
                parse_typed::<Money>(&raw, "/document_allowances_charges[]/amount", &child.xpath)?;
            set_singleton(
                &mut amount,
                val,
                "/document_allowances_charges[]/amount",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "ReasonCode") {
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
        } else if child.is(NS_RAM, "Reason") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(
                    &mut reason,
                    val,
                    "/document_allowances_charges[]/reason",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_RAM, "CategoryTradeTax") {
            let parsed = parse_category_trade_tax(r, &child)?;
            set_singleton(
                &mut category_tax,
                parsed,
                "/document_allowances_charges[]/tax_category_code",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside document SpecifiedTradeAllowanceCharge.",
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
        category_tax.ok_or_else(|| ParseError::MissingField {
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

fn parse_category_trade_tax(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<(VatCategoryCode, Option<Rate>), ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/document_allowances_charges[]/tax_category_code",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut type_code_seen: Option<()> = None;
    let mut category_code: Option<VatCategoryCode> = None;
    let mut rate_percent: Option<Rate> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "TypeCode") {
            let raw = r.read_text(&child)?;
            validate_vat_type_code(
                &raw,
                "/document_allowances_charges[]/tax_type_code",
                &child.xpath,
            )?;
            set_singleton(
                &mut type_code_seen,
                (),
                "/document_allowances_charges[]/tax_type_code",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "CategoryCode") {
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
        } else if child.is(NS_RAM, "RateApplicablePercent") {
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
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside CategoryTradeTax.",
                    child.local
                ),
            )?;
        }
    }

    let category_code = category_code.ok_or_else(|| ParseError::MissingField {
        field: "/document_allowances_charges[]/tax_category_code",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok((category_code, rate_percent))
}

fn parse_payment_terms(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<RawPaymentTerms, ParseError> {
    if elem.is_empty {
        return Ok(RawPaymentTerms {
            terms_description: None,
            due_date: None,
        });
    }

    let mut terms_description: Option<String> = None;
    let mut due_date: Option<Date> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "Description") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(
                    &mut terms_description,
                    val,
                    "/payment/terms_description",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_RAM, "DueDateDateTime") {
            let d = r.read_date_102_wrapper(&child, NS_UDT, "/due_date")?;
            set_singleton(&mut due_date, d, "/due_date", &child.xpath)?;
        } else if child.is(NS_RAM, "DirectDebitMandateID") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 mandate reference identifier `DirectDebitMandateID` (BT-89).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside SpecifiedTradePaymentTerms.",
                    child.local
                ),
            )?;
        }
    }

    Ok(RawPaymentTerms {
        terms_description,
        due_date,
    })
}

fn parse_monetary_summation(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<RawMonetarySummation, ParseError> {
    let mut sum = RawMonetarySummation {
        xpath: elem.xpath.clone(),
        line_net_total: None,
        charges_total: None,
        allowances_total: None,
        tax_exclusive_amount: None,
        tax_totals: Vec::new(),
        rounding_amount: None,
        tax_inclusive_amount: None,
        prepaid_amount: None,
        payable_amount: None,
    };

    if elem.is_empty {
        return Ok(sum);
    }

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "LineTotalAmount") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Money>(&raw, "/totals/line_net_total", &child.xpath)?;
            set_singleton(
                &mut sum.line_net_total,
                val,
                "/totals/line_net_total",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "ChargeTotalAmount") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Money>(&raw, "/totals/charges_total", &child.xpath)?;
            set_singleton(
                &mut sum.charges_total,
                val,
                "/totals/charges_total",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "AllowanceTotalAmount") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Money>(&raw, "/totals/allowances_total", &child.xpath)?;
            set_singleton(
                &mut sum.allowances_total,
                val,
                "/totals/allowances_total",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "TaxBasisTotalAmount") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Money>(&raw, "/totals/tax_exclusive_amount", &child.xpath)?;
            set_singleton(
                &mut sum.tax_exclusive_amount,
                val,
                "/totals/tax_exclusive_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "TaxTotalAmount") {
            let raw_ccy =
                child
                    .attrs
                    .get("currencyID")
                    .ok_or_else(|| ParseError::MissingField {
                        field: "@currencyID",
                        xml_xpath: child.xpath.clone(),
                    })?;
            let ccy = parse_typed::<CurrencyCode>(raw_ccy, "@currencyID", &child.xpath)?;
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Money>(&raw, "/totals/tax_total", &child.xpath)?;
            sum.tax_totals.push((ccy, val, child.xpath));
        } else if child.is(NS_RAM, "RoundingAmount") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Money>(&raw, "/totals/rounding_amount", &child.xpath)?;
            set_singleton(
                &mut sum.rounding_amount,
                val,
                "/totals/rounding_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "GrandTotalAmount") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Money>(&raw, "/totals/tax_inclusive_amount", &child.xpath)?;
            set_singleton(
                &mut sum.tax_inclusive_amount,
                val,
                "/totals/tax_inclusive_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "TotalPrepaidAmount") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Money>(&raw, "/totals/prepaid_amount", &child.xpath)?;
            set_singleton(
                &mut sum.prepaid_amount,
                val,
                "/totals/prepaid_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "DuePayableAmount") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Money>(&raw, "/totals/payable_amount", &child.xpath)?;
            set_singleton(
                &mut sum.payable_amount,
                val,
                "/totals/payable_amount",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside SpecifiedTradeSettlementHeaderMonetarySummation.",
                    child.local
                ),
            )?;
        }
    }

    Ok(sum)
}

fn finalize_monetary_totals(
    raw: RawMonetarySummation,
    currency_code: CurrencyCode,
    tax_currency_code: Option<CurrencyCode>,
) -> Result<MonetaryTotals, ParseError> {
    let mut tax_total: Option<Money> = None;
    let mut tax_total_in_accounting_currency: Option<Money> = None;

    for (ccy, amount, xpath) in raw.tax_totals {
        if ccy == currency_code {
            set_singleton(&mut tax_total, amount, "/totals/tax_total", &xpath)?;
        } else if tax_currency_code == Some(ccy) {
            set_singleton(
                &mut tax_total_in_accounting_currency,
                amount,
                "/totals/tax_total_in_accounting_currency",
                &xpath,
            )?;
        } else {
            return Err(ParseError::InvalidValue {
                field: "@currencyID",
                xml_xpath: xpath,
                value: ccy.as_str().to_owned(),
                reason: format!(
                    "TaxTotalAmount currencyID `{ccy}` does not match InvoiceCurrencyCode `{currency_code}` (BT-5) or TaxCurrencyCode `{tax_currency_code:?}` (BT-6)"
                ),
            });
        }
    }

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
    let tax_total = tax_total.ok_or_else(|| ParseError::MissingField {
        field: "/totals/tax_total",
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

fn parse_preceding_invoice(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<PrecedingInvoiceReference, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/preceding_invoices[]/id",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut id: Option<String> = None;
    let mut issue_date: Option<Date> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "IssuerAssignedID") {
            let val = require_non_empty(
                r.read_text(&child)?,
                "/preceding_invoices[]/id",
                &child.xpath,
            )?;
            set_singleton(&mut id, val, "/preceding_invoices[]/id", &child.xpath)?;
        } else if child.is(NS_RAM, "FormattedIssueDateTime") {
            let d = r.read_date_102_wrapper(&child, NS_QDT, "/preceding_invoices[]/issue_date")?;
            set_singleton(
                &mut issue_date,
                d,
                "/preceding_invoices[]/issue_date",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside InvoiceReferencedDocument.",
                    child.local
                ),
            )?;
        }
    }

    let id = id.ok_or_else(|| ParseError::MissingField {
        field: "/preceding_invoices[]/id",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(PrecedingInvoiceReference { id, issue_date })
}
