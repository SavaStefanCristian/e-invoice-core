//! Hardened, namespace-aware OASIS UBL 2.1 `Invoice` and `CreditNote` inbound XML parser.
//!
//! Parses untrusted OASIS UBL 2.1 (`Invoice` or `CreditNote`) XML bytes into canonical
//! [`Invoice`] (`v1.0`) paired with [`DetectedProfile`] and structured non-fatal
//! [`ParseWarning`] diagnostics.

mod line;
mod party;
mod reader;
mod settlement;

use e_invoice_schema::{
    BillingPeriod, Buyer, CurrencyCode, DetectedProfile, DocumentAllowanceCharge, DocumentTypeCode,
    Invoice, InvoiceLine, InvoiceNote, ParseError, ParseLimitKind, ParseLimits, ParseWarningKind,
    ParsedInvoice, PaymentInstructions, PrecedingInvoiceReference, SchemaVersion, Seller,
    XmlParser, XmlSyntax,
};
use jiff::civil::Date;

use self::line::parse_line;
use self::party::{parse_customer_party, parse_supplier_party};
use self::reader::{
    ElementStart, NS_CAC, NS_CBC, NS_UBL_CREDIT_NOTE, NS_UBL_INVOICE, UblDocKind, UblXmlReader,
    optional_non_empty, parse_iso_date, parse_typed, read_single_optional_id, require_non_empty,
    set_singleton,
};
use self::settlement::{
    RawLegalMonetaryTotal, RawPaymentMeans, RawTaxTotal, finalize_monetary_totals,
    finalize_tax_totals, parse_document_allowance_charge, parse_legal_monetary_total,
    parse_payment_means, parse_payment_terms, parse_tax_total,
};

/// Hardened namespace-aware OASIS UBL 2.1 (`Invoice` / `CreditNote`) inbound parser.
#[derive(Debug, Clone, Copy, Default)]
pub struct UblParser;

impl UblParser {
    /// Creates a new [`UblParser`].
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl XmlParser for UblParser {
    fn parse_with_limits(
        &self,
        xml_bytes: &[u8],
        limits: &ParseLimits,
    ) -> Result<ParsedInvoice, ParseError> {
        parse_ubl_with_limits(xml_bytes, limits)
    }
}

/// Parses untrusted OASIS UBL 2.1 (`Invoice` or `CreditNote`) XML bytes into a
/// [`ParsedInvoice`] using [`ParseLimits::default`].
pub fn parse_ubl(xml_bytes: &[u8]) -> Result<ParsedInvoice, ParseError> {
    parse_ubl_with_limits(xml_bytes, &ParseLimits::default())
}

/// Parses untrusted OASIS UBL 2.1 (`Invoice` or `CreditNote`) XML bytes into a
/// [`ParsedInvoice`] enforcing explicit [`ParseLimits`].
pub fn parse_ubl_with_limits(
    xml_bytes: &[u8],
    limits: &ParseLimits,
) -> Result<ParsedInvoice, ParseError> {
    let mut r = UblXmlReader::new(xml_bytes, *limits)?;
    let root = r.read_root()?;

    let doc_kind = if root.is(NS_UBL_INVOICE, "Invoice") {
        UblDocKind::Invoice
    } else if root.is(NS_UBL_CREDIT_NOTE, "CreditNote") {
        UblDocKind::CreditNote
    } else {
        return Err(ParseError::UnexpectedRoot {
            expected: "Invoice (urn:oasis:names:specification:ubl:schema:xsd:Invoice-2) or CreditNote (urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2)",
            local_name: root.local,
            namespace_uri: root.ns,
        });
    };

    let mut customization: Option<(String, String)> = None;
    let mut business_process_id: Option<String> = None;
    let mut id: Option<String> = None;
    let mut issue_date: Option<Date> = None;
    let mut root_due_date: Option<Date> = None;
    let mut type_code: Option<DocumentTypeCode> = None;
    let mut notes: Vec<InvoiceNote> = Vec::new();
    let mut currency_code: Option<CurrencyCode> = None;
    let mut tax_currency_code: Option<CurrencyCode> = None;
    let mut buyer_reference: Option<String> = None;
    let mut billing_period: Option<BillingPeriod> = None;
    let mut purchase_order_reference: Option<String> = None;
    let mut preceding_invoices: Vec<PrecedingInvoiceReference> = Vec::new();
    let mut contract_reference: Option<String> = None;
    let mut seller: Option<Seller> = None;
    let mut buyer: Option<Buyer> = None;
    let mut delivery: Option<Option<Date>> = None;
    let mut payment_means: Option<RawPaymentMeans> = None;
    let mut payment_terms: Option<Option<String>> = None;
    let mut document_allowances_charges: Vec<DocumentAllowanceCharge> = Vec::new();
    let mut raw_tax_totals: Vec<RawTaxTotal> = Vec::new();
    let mut raw_totals: Option<RawLegalMonetaryTotal> = None;
    let mut lines: Vec<InvoiceLine> = Vec::new();

    if !root.is_empty {
        while let Some(child) = r.next_child()? {
            if child.is(NS_CBC, "CustomizationID") {
                let val = require_non_empty(
                    r.read_text(&child)?,
                    "/detected_profile/customization_id",
                    &child.xpath,
                )?;
                set_singleton(
                    &mut customization,
                    (val, child.xpath.clone()),
                    "/detected_profile/customization_id",
                    &child.xpath,
                )?;
            } else if child.is(NS_CBC, "ProfileID") {
                if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                    set_singleton(
                        &mut business_process_id,
                        val,
                        "/detected_profile/business_process_id",
                        &child.xpath,
                    )?;
                }
            } else if child.is(NS_CBC, "ID") {
                let val = require_non_empty(r.read_text(&child)?, "/id", &child.xpath)?;
                set_singleton(&mut id, val, "/id", &child.xpath)?;
            } else if child.is(NS_CBC, "IssueDate") {
                let raw = r.read_text(&child)?;
                let date = parse_iso_date(&raw, "/issue_date", &child.xpath)?;
                set_singleton(&mut issue_date, date, "/issue_date", &child.xpath)?;
            } else if child.is(NS_CBC, "DueDate") {
                match doc_kind {
                    UblDocKind::Invoice => {
                        let raw = r.read_text(&child)?;
                        let date = parse_iso_date(&raw, "/due_date", &child.xpath)?;
                        set_singleton(&mut root_due_date, date, "/due_date", &child.xpath)?;
                    }
                    UblDocKind::CreditNote => {
                        return Err(ParseError::InvalidValue {
                            field: "/due_date",
                            xml_xpath: child.xpath,
                            value: child.local,
                            reason: "OASIS UBL 2.1 CreditNote does not allow root cbc:DueDate; BT-9 maps to cac:PaymentMeans/cbc:PaymentDueDate".to_owned(),
                        });
                    }
                }
            } else if child.is(NS_CBC, "InvoiceTypeCode") {
                match doc_kind {
                    UblDocKind::Invoice => {
                        let raw = r.read_text(&child)?;
                        let code =
                            parse_typed::<DocumentTypeCode>(&raw, "/type_code", &child.xpath)?;
                        if code.is_credit_note() {
                            return Err(ParseError::InvalidValue {
                                field: "/type_code",
                                xml_xpath: child.xpath,
                                value: code.as_str().to_owned(),
                                reason: "CreditNote type code `381` is not allowed inside UBL Invoice; expected CreditNote root".to_owned(),
                            });
                        }
                        set_singleton(&mut type_code, code, "/type_code", &child.xpath)?;
                    }
                    UblDocKind::CreditNote => {
                        return Err(ParseError::InvalidValue {
                            field: "/type_code",
                            xml_xpath: child.xpath,
                            value: child.local,
                            reason: "cbc:InvoiceTypeCode is not allowed inside CreditNote; expected cbc:CreditNoteTypeCode".to_owned(),
                        });
                    }
                }
            } else if child.is(NS_CBC, "CreditNoteTypeCode") {
                match doc_kind {
                    UblDocKind::CreditNote => {
                        let raw = r.read_text(&child)?;
                        let code =
                            parse_typed::<DocumentTypeCode>(&raw, "/type_code", &child.xpath)?;
                        if !code.is_credit_note() {
                            return Err(ParseError::InvalidValue {
                                field: "/type_code",
                                xml_xpath: child.xpath,
                                value: code.as_str().to_owned(),
                                reason: format!(
                                    "Invoice type code `{code}` is not allowed inside UBL CreditNote; expected `381`"
                                ),
                            });
                        }
                        set_singleton(&mut type_code, code, "/type_code", &child.xpath)?;
                    }
                    UblDocKind::Invoice => {
                        return Err(ParseError::InvalidValue {
                            field: "/type_code",
                            xml_xpath: child.xpath,
                            value: child.local,
                            reason: "cbc:CreditNoteTypeCode is not allowed inside Invoice; expected cbc:InvoiceTypeCode".to_owned(),
                        });
                    }
                }
            } else if child.is(NS_CBC, "Note") {
                let raw = r.read_text(&child)?;
                notes.push(parse_ubl_note(&raw, &child.xpath)?);
            } else if child.is(NS_CBC, "DocumentCurrencyCode") {
                let raw = r.read_text(&child)?;
                let ccy = parse_typed::<CurrencyCode>(&raw, "/currency_code", &child.xpath)?;
                set_singleton(&mut currency_code, ccy, "/currency_code", &child.xpath)?;
            } else if child.is(NS_CBC, "TaxCurrencyCode") {
                let raw = r.read_text(&child)?;
                let ccy = parse_typed::<CurrencyCode>(&raw, "/tax_currency_code", &child.xpath)?;
                set_singleton(
                    &mut tax_currency_code,
                    ccy,
                    "/tax_currency_code",
                    &child.xpath,
                )?;
            } else if child.is(NS_CBC, "BuyerReference") {
                if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                    set_singleton(&mut buyer_reference, val, "/buyer_reference", &child.xpath)?;
                }
            } else if child.is(NS_CAC, "InvoicePeriod") {
                if let Some(bp) = parse_invoice_period(&mut r, &child)? {
                    set_singleton(&mut billing_period, bp, "/billing_period", &child.xpath)?;
                }
            } else if child.is(NS_CAC, "OrderReference") {
                if let Some(po) = parse_order_reference(&mut r, &child)? {
                    set_singleton(
                        &mut purchase_order_reference,
                        po,
                        "/purchase_order_reference",
                        &child.xpath,
                    )?;
                }
            } else if child.is(NS_CAC, "BillingReference") {
                preceding_invoices.push(parse_billing_reference(&mut r, &child)?);
            } else if child.is(NS_CAC, "ContractDocumentReference") {
                if let Some(contract) =
                    read_single_optional_id(&mut r, &child, "/contract_reference")?
                {
                    set_singleton(
                        &mut contract_reference,
                        contract,
                        "/contract_reference",
                        &child.xpath,
                    )?;
                }
            } else if child.is(NS_CAC, "AccountingSupplierParty") {
                let parsed = parse_supplier_party(&mut r, &child)?;
                set_singleton(&mut seller, parsed, "/seller", &child.xpath)?;
            } else if child.is(NS_CAC, "AccountingCustomerParty") {
                let parsed = parse_customer_party(&mut r, &child)?;
                set_singleton(&mut buyer, parsed, "/buyer", &child.xpath)?;
            } else if child.is(NS_CAC, "Delivery") {
                let parsed = parse_delivery(&mut r, &child)?;
                set_singleton(&mut delivery, parsed, "/delivery_date", &child.xpath)?;
            } else if child.is(NS_CAC, "PaymentMeans") {
                if payment_means.is_some() {
                    r.warn_and_skip_repeated(
                        &child,
                        "Ignored additional PaymentMeans; canonical Invoice v1.0 models a single PaymentInstructions.",
                    )?;
                } else {
                    payment_means = Some(parse_payment_means(&mut r, &child, doc_kind)?);
                }
            } else if child.is(NS_CAC, "PaymentTerms") {
                if payment_terms.is_some() {
                    r.warn_and_skip_repeated(
                        &child,
                        "Ignored additional PaymentTerms; canonical Invoice v1.0 models a single payment terms block.",
                    )?;
                } else {
                    payment_terms = Some(parse_payment_terms(&mut r, &child)?);
                }
            } else if child.is(NS_CAC, "AllowanceCharge") {
                document_allowances_charges.push(parse_document_allowance_charge(&mut r, &child)?);
            } else if child.is(NS_CAC, "TaxTotal") {
                raw_tax_totals.push(parse_tax_total(&mut r, &child)?);
            } else if child.is(NS_CAC, "LegalMonetaryTotal") {
                let parsed = parse_legal_monetary_total(&mut r, &child)?;
                set_singleton(&mut raw_totals, parsed, "/totals", &child.xpath)?;
            } else if child.is(NS_CAC, "InvoiceLine") {
                match doc_kind {
                    UblDocKind::Invoice => {
                        let next_len = lines.len().saturating_add(1);
                        if next_len > r.limits().max_lines {
                            return Err(ParseError::LimitExceeded {
                                limit: ParseLimitKind::MaxLines,
                                actual: next_len,
                                max: r.limits().max_lines,
                            });
                        }
                        lines.push(parse_line(&mut r, &child, doc_kind)?);
                    }
                    UblDocKind::CreditNote => {
                        return Err(ParseError::InvalidValue {
                            field: "/lines",
                            xml_xpath: child.xpath,
                            value: child.local,
                            reason: "cac:InvoiceLine is not allowed inside CreditNote; expected cac:CreditNoteLine".to_owned(),
                        });
                    }
                }
            } else if child.is(NS_CAC, "CreditNoteLine") {
                match doc_kind {
                    UblDocKind::CreditNote => {
                        let next_len = lines.len().saturating_add(1);
                        if next_len > r.limits().max_lines {
                            return Err(ParseError::LimitExceeded {
                                limit: ParseLimitKind::MaxLines,
                                actual: next_len,
                                max: r.limits().max_lines,
                            });
                        }
                        lines.push(parse_line(&mut r, &child, doc_kind)?);
                    }
                    UblDocKind::Invoice => {
                        return Err(ParseError::InvalidValue {
                            field: "/lines",
                            xml_xpath: child.xpath,
                            value: child.local,
                            reason: "cac:CreditNoteLine is not allowed inside Invoice; expected cac:InvoiceLine".to_owned(),
                        });
                    }
                }
            } else {
                warn_unmapped_root_child(&mut r, &child, &root.local)?;
            }
        }
    }

    r.finish_document()?;

    let (customization_id, customization_xpath) =
        customization.ok_or_else(|| ParseError::MissingField {
            field: "/detected_profile/customization_id",
            xml_xpath: root.xpath.clone(),
        })?;
    let id = id.ok_or_else(|| ParseError::MissingField {
        field: "/id",
        xml_xpath: root.xpath.clone(),
    })?;
    let issue_date = issue_date.ok_or_else(|| ParseError::MissingField {
        field: "/issue_date",
        xml_xpath: root.xpath.clone(),
    })?;
    let type_code = type_code.ok_or_else(|| ParseError::MissingField {
        field: "/type_code",
        xml_xpath: root.xpath.clone(),
    })?;
    let currency_code = currency_code.ok_or_else(|| ParseError::MissingField {
        field: "/currency_code",
        xml_xpath: root.xpath.clone(),
    })?;
    let seller = seller.ok_or_else(|| ParseError::MissingField {
        field: "/seller",
        xml_xpath: root.xpath.clone(),
    })?;
    let buyer = buyer.ok_or_else(|| ParseError::MissingField {
        field: "/buyer",
        xml_xpath: root.xpath.clone(),
    })?;
    let raw_totals = raw_totals.ok_or_else(|| ParseError::MissingField {
        field: "/totals",
        xml_xpath: root.xpath.clone(),
    })?;
    if lines.is_empty() {
        return Err(ParseError::MissingField {
            field: "/lines",
            xml_xpath: root.xpath.clone(),
        });
    }

    // Finalize TaxTotal entries before global BT-5 @currencyID check so an illegal
    // TaxSubtotal inside an accounting-currency TaxTotal (BT-111) reports its specific error.
    let (tax_total, tax_total_in_accounting_currency, tax_breakdown) = finalize_tax_totals(
        raw_tax_totals,
        currency_code,
        tax_currency_code,
        &root.xpath,
    )?;

    r.verify_doc_currencies(currency_code)?;

    let totals = finalize_monetary_totals(raw_totals, tax_total, tax_total_in_accounting_currency)?;

    let detected_profile =
        DetectedProfile::from_urns(XmlSyntax::Ubl21, customization_id, business_process_id);
    if detected_profile.profile_id.is_none() {
        r.push_warning(
            ParseWarningKind::UnrecognizedProfile,
            customization_xpath,
            Some(NS_CBC.to_owned()),
            format!(
                "Customization ID `{}` (BT-24) does not match any registered UBL profile.",
                detected_profile.customization_id
            ),
        );
    }

    let (means_code, pm_due_date, remittance_information, credit_transfer) = match payment_means {
        Some(pm) => (
            Some(pm.means_code),
            pm.due_date,
            pm.remittance_information,
            pm.credit_transfer,
        ),
        None => (None, None, None, None),
    };
    let terms_description = payment_terms.flatten();
    let due_date = root_due_date.or(pm_due_date);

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

    let invoice = Invoice {
        schema_version: SchemaVersion::V1,
        id,
        issue_date,
        due_date,
        delivery_date: delivery.flatten(),
        type_code,
        currency_code,
        tax_currency_code,
        buyer_reference,
        purchase_order_reference,
        contract_reference,
        billing_period,
        preceding_invoices,
        notes,
        seller,
        buyer,
        payment,
        document_allowances_charges,
        lines,
        tax_breakdown,
        totals,
    };

    Ok(ParsedInvoice {
        invoice,
        detected_profile,
        warnings: r.into_warnings(),
    })
}

fn warn_unmapped_root_child(
    r: &mut UblXmlReader<'_>,
    child: &ElementStart,
    root_local: &str,
) -> Result<(), ParseError> {
    let msg = if child.is(NS_CAC, "ProjectReference") {
        "Unmapped optional EN 16931 project reference `ProjectReference` (BT-11).".to_owned()
    } else if child.is(NS_CBC, "AccountingCost") {
        "Unmapped optional EN 16931 buyer accounting reference `AccountingCost` (BT-19).".to_owned()
    } else if child.is(NS_CAC, "AdditionalDocumentReference") {
        "Unmapped optional EN 16931 additional supporting/object reference `AdditionalDocumentReference` (BG-24/BT-18).".to_owned()
    } else if child.is(NS_CAC, "DespatchDocumentReference") {
        "Unmapped optional EN 16931 despatch advice reference `DespatchDocumentReference` (BT-16)."
            .to_owned()
    } else if child.is(NS_CAC, "ReceiptDocumentReference") {
        "Unmapped optional EN 16931 receiving advice reference `ReceiptDocumentReference` (BT-15)."
            .to_owned()
    } else if child.is(NS_CAC, "OriginatorDocumentReference") {
        "Unmapped optional EN 16931 tender or lot reference `OriginatorDocumentReference` (BT-17)."
            .to_owned()
    } else if child.is(NS_CAC, "PayeeParty") {
        "Unmapped optional EN 16931 Payee party `PayeeParty` (BG-10).".to_owned()
    } else if child.is(NS_CAC, "TaxRepresentativeParty") {
        "Unmapped optional EN 16931 Seller tax representative `TaxRepresentativeParty` (BG-11)."
            .to_owned()
    } else if child.is(NS_CBC, "TaxPointDate") {
        "Unmapped optional EN 16931 VAT point date `TaxPointDate` (BT-7).".to_owned()
    } else if child.is(NS_CBC, "UBLVersionID") {
        "Unmapped optional UBL header element `UBLVersionID`.".to_owned()
    } else {
        format!(
            "Unmapped top-level element `{}` inside `{root_local}`.",
            child.local
        )
    };

    r.warn_and_skip_unmapped(child, msg)
}

/// Parses a UBL `cbc:Note` (`BG-1`), splitting a leading `#[A-Z0-9]{3}#` subject-code prefix
/// (`BT-21`) from the free-text note body (`BT-22`).
fn parse_ubl_note(raw: &str, xml_xpath: &str) -> Result<InvoiceNote, ParseError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ParseError::InvalidValue {
            field: "/notes[]/text",
            xml_xpath: xml_xpath.to_owned(),
            value: String::new(),
            reason: "required field must not be empty".to_owned(),
        });
    }

    let bytes = trimmed.as_bytes();
    if bytes.first() == Some(&b'#')
        && bytes.get(4) == Some(&b'#')
        && let Some(code_slice) = bytes.get(1..4)
        && code_slice
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        let code = trimmed.get(1..4).unwrap_or_default().to_owned();
        let rest = trimmed.get(5..).unwrap_or_default().trim();
        if rest.is_empty() {
            return Err(ParseError::InvalidValue {
                field: "/notes[]/text",
                xml_xpath: xml_xpath.to_owned(),
                value: trimmed.to_owned(),
                reason: "note text after `#SUBJECT_CODE#` prefix must not be empty".to_owned(),
            });
        }
        return Ok(InvoiceNote {
            subject_code: Some(code),
            text: rest.to_owned(),
        });
    }

    Ok(InvoiceNote {
        subject_code: None,
        text: trimmed.to_owned(),
    })
}

fn parse_invoice_period(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Option<BillingPeriod>, ParseError> {
    if elem.is_empty {
        return Ok(None);
    }

    let mut start_date: Option<Date> = None;
    let mut end_date: Option<Date> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "StartDate") {
            let raw = r.read_text(&child)?;
            let date = parse_iso_date(&raw, "/billing_period/start_date", &child.xpath)?;
            set_singleton(
                &mut start_date,
                date,
                "/billing_period/start_date",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "EndDate") {
            let raw = r.read_text(&child)?;
            let date = parse_iso_date(&raw, "/billing_period/end_date", &child.xpath)?;
            set_singleton(
                &mut end_date,
                date,
                "/billing_period/end_date",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "DescriptionCode") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 VAT point date code `DescriptionCode` (BT-8).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside InvoicePeriod.", child.local),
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

fn parse_order_reference(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Option<String>, ParseError> {
    if elem.is_empty {
        return Ok(None);
    }

    let mut id: Option<String> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "ID") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut id, val, "/purchase_order_reference", &child.xpath)?;
            }
        } else if child.is(NS_CBC, "SalesOrderID") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 sales order reference `SalesOrderID` (BT-14).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside OrderReference.", child.local),
            )?;
        }
    }

    Ok(id)
}

fn parse_billing_reference(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<PrecedingInvoiceReference, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/preceding_invoices[]/id",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut preceding: Option<PrecedingInvoiceReference> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_CAC, "InvoiceDocumentReference") {
            let parsed = parse_invoice_document_reference(r, &child)?;
            set_singleton(
                &mut preceding,
                parsed,
                "/preceding_invoices[]/id",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside BillingReference.",
                    child.local
                ),
            )?;
        }
    }

    preceding.ok_or_else(|| ParseError::MissingField {
        field: "/preceding_invoices[]/id",
        xml_xpath: elem.xpath.clone(),
    })
}

fn parse_invoice_document_reference(
    r: &mut UblXmlReader<'_>,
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
        if child.is(NS_CBC, "ID") {
            let val = require_non_empty(
                r.read_text(&child)?,
                "/preceding_invoices[]/id",
                &child.xpath,
            )?;
            set_singleton(&mut id, val, "/preceding_invoices[]/id", &child.xpath)?;
        } else if child.is(NS_CBC, "IssueDate") {
            let raw = r.read_text(&child)?;
            let date = parse_iso_date(&raw, "/preceding_invoices[]/issue_date", &child.xpath)?;
            set_singleton(
                &mut issue_date,
                date,
                "/preceding_invoices[]/issue_date",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside InvoiceDocumentReference.",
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

fn parse_delivery(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Option<Date>, ParseError> {
    if elem.is_empty {
        return Ok(None);
    }

    let mut delivery_date: Option<Date> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "ActualDeliveryDate") {
            let raw = r.read_text(&child)?;
            let date = parse_iso_date(&raw, "/delivery_date", &child.xpath)?;
            set_singleton(&mut delivery_date, date, "/delivery_date", &child.xpath)?;
        } else if child.is(NS_CAC, "DeliveryLocation") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 deliver-to location `DeliveryLocation` (BT-71/BG-15).",
            )?;
        } else if child.is(NS_CAC, "DeliveryParty") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 deliver-to party `DeliveryParty` (BT-70).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside Delivery.", child.local),
            )?;
        }
    }

    Ok(delivery_date)
}
