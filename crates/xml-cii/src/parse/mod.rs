//! Hardened, namespace-aware UN/CEFACT CII D16B inbound XML parser.
//!
//! Parses untrusted UN/CEFACT Cross Industry Invoice (`CrossIndustryInvoice`) XML bytes into
//! canonical [`Invoice`] (`v1.0`) paired with [`DetectedProfile`] and structured non-fatal
//! [`ParseWarning`] diagnostics.

mod line;
mod party;
mod reader;
mod settlement;

use e_invoice_schema::{
    Buyer, DetectedProfile, DocumentTypeCode, Invoice, InvoiceLine, InvoiceNote, ParseError,
    ParseLimitKind, ParseLimits, ParseWarningKind, ParsedInvoice, SchemaVersion, Seller, XmlParser,
    XmlSyntax,
};
use jiff::civil::Date;

use self::line::parse_line_item;
use self::party::{parse_buyer, parse_seller};
use self::reader::{
    CiiXmlReader, ElementStart, NS_RAM, NS_RSM, NS_UDT, optional_non_empty, parse_typed,
    require_non_empty, set_singleton,
};
use self::settlement::{HeaderSettlement, parse_header_settlement};

/// Hardened namespace-aware UN/CEFACT Cross Industry Invoice (CII D16B) inbound parser.
#[derive(Debug, Clone, Copy, Default)]
pub struct CiiParser;

impl CiiParser {
    /// Creates a new [`CiiParser`].
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl XmlParser for CiiParser {
    fn parse_with_limits(
        &self,
        xml_bytes: &[u8],
        limits: &ParseLimits,
    ) -> Result<ParsedInvoice, ParseError> {
        parse_cii_with_limits(xml_bytes, limits)
    }
}

/// Parses untrusted UN/CEFACT CII D16B XML bytes into a [`ParsedInvoice`] using
/// [`ParseLimits::default`].
pub fn parse_cii(xml_bytes: &[u8]) -> Result<ParsedInvoice, ParseError> {
    parse_cii_with_limits(xml_bytes, &ParseLimits::default())
}

/// Parses untrusted UN/CEFACT CII D16B XML bytes into a [`ParsedInvoice`] enforcing
/// explicit [`ParseLimits`].
pub fn parse_cii_with_limits(
    xml_bytes: &[u8],
    limits: &ParseLimits,
) -> Result<ParsedInvoice, ParseError> {
    let mut r = CiiXmlReader::new(xml_bytes, *limits)?;
    let root = r.read_root()?;

    if !root.is(NS_RSM, "CrossIndustryInvoice") {
        return Err(ParseError::UnexpectedRoot {
            expected: "CrossIndustryInvoice in namespace urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100",
            local_name: root.local,
            namespace_uri: root.ns,
        });
    }

    let mut context: Option<DocumentContext> = None;
    let mut document: Option<ExchangedDocument> = None;
    let mut transaction: Option<TradeTransaction> = None;

    if !root.is_empty {
        while let Some(child) = r.next_child()? {
            if child.is(NS_RSM, "ExchangedDocumentContext") {
                let parsed = parse_document_context(&mut r, &child)?;
                set_singleton(
                    &mut context,
                    parsed,
                    "/detected_profile/customization_id",
                    &child.xpath,
                )?;
            } else if child.is(NS_RSM, "ExchangedDocument") {
                let parsed = parse_exchanged_document(&mut r, &child)?;
                set_singleton(&mut document, parsed, "/id", &child.xpath)?;
            } else if child.is(NS_RSM, "SupplyChainTradeTransaction") {
                let parsed = parse_trade_transaction(&mut r, &child)?;
                set_singleton(&mut transaction, parsed, "/lines", &child.xpath)?;
            } else {
                r.warn_and_skip_unmapped(
                    &child,
                    format!(
                        "Unmapped top-level element `{}` inside CrossIndustryInvoice.",
                        child.local
                    ),
                )?;
            }
        }
    }

    r.finish_document()?;

    let context = context.ok_or_else(|| ParseError::MissingField {
        field: "/detected_profile/customization_id",
        xml_xpath: root.xpath.clone(),
    })?;
    let document = document.ok_or_else(|| ParseError::MissingField {
        field: "/id",
        xml_xpath: root.xpath.clone(),
    })?;
    let transaction = transaction.ok_or_else(|| ParseError::MissingField {
        field: "/lines",
        xml_xpath: root.xpath.clone(),
    })?;

    let detected_profile = DetectedProfile::from_urns(
        XmlSyntax::CiiD16b,
        context.customization_id,
        context.business_process_id,
    );
    if detected_profile.profile_id.is_none() {
        r.push_warning(
            ParseWarningKind::UnrecognizedProfile,
            context.customization_xpath,
            Some(NS_RAM.to_owned()),
            format!(
                "Customization ID `{}` (BT-24) does not match any registered CII profile.",
                detected_profile.customization_id
            ),
        );
    }

    let invoice = Invoice {
        schema_version: SchemaVersion::V1,
        id: document.id,
        issue_date: document.issue_date,
        due_date: transaction.settlement.due_date,
        delivery_date: transaction.delivery_date,
        type_code: document.type_code,
        currency_code: transaction.settlement.currency_code,
        tax_currency_code: transaction.settlement.tax_currency_code,
        buyer_reference: transaction.agreement.buyer_reference,
        purchase_order_reference: transaction.agreement.purchase_order_reference,
        contract_reference: transaction.agreement.contract_reference,
        billing_period: transaction.settlement.billing_period,
        preceding_invoices: transaction.settlement.preceding_invoices,
        notes: document.notes,
        seller: transaction.agreement.seller,
        buyer: transaction.agreement.buyer,
        payment: transaction.settlement.payment,
        document_allowances_charges: transaction.settlement.document_allowances_charges,
        lines: transaction.lines,
        tax_breakdown: transaction.settlement.tax_breakdown,
        totals: transaction.settlement.totals,
    };

    Ok(ParsedInvoice {
        invoice,
        detected_profile,
        warnings: r.into_warnings(),
    })
}

struct DocumentContext {
    customization_id: String,
    customization_xpath: String,
    business_process_id: Option<String>,
}

fn parse_document_context(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<DocumentContext, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/detected_profile/customization_id",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut customization: Option<(String, String)> = None;
    let mut business_process_id: Option<String> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "GuidelineSpecifiedDocumentContextParameter") {
            let (id, id_xpath) =
                read_required_context_id(r, &child, "/detected_profile/customization_id")?;
            set_singleton(
                &mut customization,
                (id, id_xpath),
                "/detected_profile/customization_id",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "BusinessProcessSpecifiedDocumentContextParameter") {
            if let Some(id) =
                read_optional_context_id(r, &child, "/detected_profile/business_process_id")?
            {
                set_singleton(
                    &mut business_process_id,
                    id,
                    "/detected_profile/business_process_id",
                    &child.xpath,
                )?;
            }
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside ExchangedDocumentContext.",
                    child.local
                ),
            )?;
        }
    }

    let (customization_id, customization_xpath) =
        customization.ok_or_else(|| ParseError::MissingField {
            field: "/detected_profile/customization_id",
            xml_xpath: elem.xpath.clone(),
        })?;

    Ok(DocumentContext {
        customization_id,
        customization_xpath,
        business_process_id,
    })
}

fn read_required_context_id(
    r: &mut CiiXmlReader<'_>,
    wrapper: &ElementStart,
    field: &'static str,
) -> Result<(String, String), ParseError> {
    if wrapper.is_empty {
        return Err(ParseError::MissingField {
            field,
            xml_xpath: wrapper.xpath.clone(),
        });
    }

    let mut found: Option<(String, String)> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "ID") {
            let val = require_non_empty(r.read_text(&child)?, field, &child.xpath)?;
            set_singleton(&mut found, (val, child.xpath.clone()), field, &child.xpath)?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside `{}`.",
                    child.local, wrapper.local
                ),
            )?;
        }
    }

    found.ok_or_else(|| ParseError::MissingField {
        field,
        xml_xpath: wrapper.xpath.clone(),
    })
}

fn read_optional_context_id(
    r: &mut CiiXmlReader<'_>,
    wrapper: &ElementStart,
    field: &'static str,
) -> Result<Option<String>, ParseError> {
    if wrapper.is_empty {
        return Ok(None);
    }

    let mut found: Option<String> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "ID") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut found, val, field, &child.xpath)?;
            }
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside `{}`.",
                    child.local, wrapper.local
                ),
            )?;
        }
    }

    Ok(found)
}

struct ExchangedDocument {
    id: String,
    type_code: DocumentTypeCode,
    issue_date: Date,
    notes: Vec<InvoiceNote>,
}

fn parse_exchanged_document(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<ExchangedDocument, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/id",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut id: Option<String> = None;
    let mut type_code: Option<DocumentTypeCode> = None;
    let mut issue_date: Option<Date> = None;
    let mut notes = Vec::new();

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "ID") {
            let val = require_non_empty(r.read_text(&child)?, "/id", &child.xpath)?;
            set_singleton(&mut id, val, "/id", &child.xpath)?;
        } else if child.is(NS_RAM, "TypeCode") {
            let raw = r.read_text(&child)?;
            let code = parse_typed::<DocumentTypeCode>(&raw, "/type_code", &child.xpath)?;
            set_singleton(&mut type_code, code, "/type_code", &child.xpath)?;
        } else if child.is(NS_RAM, "IssueDateTime") {
            let d = r.read_date_102_wrapper(&child, NS_UDT, "/issue_date")?;
            set_singleton(&mut issue_date, d, "/issue_date", &child.xpath)?;
        } else if child.is(NS_RAM, "IncludedNote") {
            notes.push(parse_included_note(r, &child)?);
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside ExchangedDocument.",
                    child.local
                ),
            )?;
        }
    }

    let id = id.ok_or_else(|| ParseError::MissingField {
        field: "/id",
        xml_xpath: elem.xpath.clone(),
    })?;
    let type_code = type_code.ok_or_else(|| ParseError::MissingField {
        field: "/type_code",
        xml_xpath: elem.xpath.clone(),
    })?;
    let issue_date = issue_date.ok_or_else(|| ParseError::MissingField {
        field: "/issue_date",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(ExchangedDocument {
        id,
        type_code,
        issue_date,
        notes,
    })
}

fn parse_included_note(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<InvoiceNote, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/notes[]/text",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut text: Option<String> = None;
    let mut subject_code: Option<String> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "Content") {
            let val = require_non_empty(r.read_text(&child)?, "/notes[]/text", &child.xpath)?;
            set_singleton(&mut text, val, "/notes[]/text", &child.xpath)?;
        } else if child.is(NS_RAM, "SubjectCode") {
            if let Some(sc) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut subject_code, sc, "/notes[]/subject_code", &child.xpath)?;
            }
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside IncludedNote.", child.local),
            )?;
        }
    }

    let text = text.ok_or_else(|| ParseError::MissingField {
        field: "/notes[]/text",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(InvoiceNote { subject_code, text })
}

struct TradeTransaction {
    lines: Vec<InvoiceLine>,
    agreement: HeaderAgreement,
    delivery_date: Option<Date>,
    settlement: HeaderSettlement,
}

fn parse_trade_transaction(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<TradeTransaction, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut lines = Vec::new();
    let mut agreement: Option<HeaderAgreement> = None;
    let mut delivery: Option<Option<Date>> = None;
    let mut settlement: Option<HeaderSettlement> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "IncludedSupplyChainTradeLineItem") {
            let next_len = lines.len().saturating_add(1);
            if next_len > r.limits().max_lines {
                return Err(ParseError::LimitExceeded {
                    limit: ParseLimitKind::MaxLines,
                    actual: next_len,
                    max: r.limits().max_lines,
                });
            }
            lines.push(parse_line_item(r, &child)?);
        } else if child.is(NS_RAM, "ApplicableHeaderTradeAgreement") {
            let parsed = parse_header_agreement(r, &child)?;
            set_singleton(&mut agreement, parsed, "/seller", &child.xpath)?;
        } else if child.is(NS_RAM, "ApplicableHeaderTradeDelivery") {
            let parsed = parse_header_delivery(r, &child)?;
            set_singleton(&mut delivery, parsed, "/delivery_date", &child.xpath)?;
        } else if child.is(NS_RAM, "ApplicableHeaderTradeSettlement") {
            let parsed = parse_header_settlement(r, &child)?;
            set_singleton(&mut settlement, parsed, "/totals", &child.xpath)?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside SupplyChainTradeTransaction.",
                    child.local
                ),
            )?;
        }
    }

    if lines.is_empty() {
        return Err(ParseError::MissingField {
            field: "/lines",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let agreement = agreement.ok_or_else(|| ParseError::MissingField {
        field: "/seller",
        xml_xpath: elem.xpath.clone(),
    })?;
    let settlement = settlement.ok_or_else(|| ParseError::MissingField {
        field: "/totals",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(TradeTransaction {
        lines,
        agreement,
        delivery_date: delivery.flatten(),
        settlement,
    })
}

struct HeaderAgreement {
    buyer_reference: Option<String>,
    seller: Seller,
    buyer: Buyer,
    purchase_order_reference: Option<String>,
    contract_reference: Option<String>,
}

fn parse_header_agreement(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<HeaderAgreement, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/seller",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut buyer_reference: Option<String> = None;
    let mut seller: Option<Seller> = None;
    let mut buyer: Option<Buyer> = None;
    let mut purchase_order_reference: Option<String> = None;
    let mut contract_reference: Option<String> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "BuyerReference") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut buyer_reference, val, "/buyer_reference", &child.xpath)?;
            }
        } else if child.is(NS_RAM, "SellerTradeParty") {
            let parsed = parse_seller(r, &child)?;
            set_singleton(&mut seller, parsed, "/seller", &child.xpath)?;
        } else if child.is(NS_RAM, "BuyerTradeParty") {
            let parsed = parse_buyer(r, &child)?;
            set_singleton(&mut buyer, parsed, "/buyer", &child.xpath)?;
        } else if child.is(NS_RAM, "BuyerOrderReferencedDocument") {
            if let Some(po) = read_issuer_assigned_id(r, &child, "/purchase_order_reference")? {
                set_singleton(
                    &mut purchase_order_reference,
                    po,
                    "/purchase_order_reference",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_RAM, "ContractReferencedDocument") {
            if let Some(contract) = read_issuer_assigned_id(r, &child, "/contract_reference")? {
                set_singleton(
                    &mut contract_reference,
                    contract,
                    "/contract_reference",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_RAM, "SpecifiedProcuringProject") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 project reference `SpecifiedProcuringProject` (BT-11).",
            )?;
        } else if child.is(NS_RAM, "SellerTaxRepresentativeTradeParty") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 Seller tax representative `SellerTaxRepresentativeTradeParty` (BG-11).",
            )?;
        } else if child.is(NS_RAM, "SellerOrderReferencedDocument") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 sales order reference `SellerOrderReferencedDocument` (BT-14).",
            )?;
        } else if child.is(NS_RAM, "AdditionalReferencedDocument") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 additional supporting/tender/object reference `AdditionalReferencedDocument` (BG-24/BT-17/BT-18).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside ApplicableHeaderTradeAgreement.",
                    child.local
                ),
            )?;
        }
    }

    let seller = seller.ok_or_else(|| ParseError::MissingField {
        field: "/seller",
        xml_xpath: elem.xpath.clone(),
    })?;
    let buyer = buyer.ok_or_else(|| ParseError::MissingField {
        field: "/buyer",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(HeaderAgreement {
        buyer_reference,
        seller,
        buyer,
        purchase_order_reference,
        contract_reference,
    })
}

fn read_issuer_assigned_id(
    r: &mut CiiXmlReader<'_>,
    wrapper: &ElementStart,
    field: &'static str,
) -> Result<Option<String>, ParseError> {
    if wrapper.is_empty {
        return Ok(None);
    }

    let mut found: Option<String> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "IssuerAssignedID") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut found, val, field, &child.xpath)?;
            }
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside `{}`.",
                    child.local, wrapper.local
                ),
            )?;
        }
    }

    Ok(found)
}

fn parse_header_delivery(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Option<Date>, ParseError> {
    if elem.is_empty {
        return Ok(None);
    }

    let mut delivery_date: Option<Date> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "ActualDeliverySupplyChainEvent") {
            if let Some(date) = parse_actual_delivery_event(r, &child)? {
                set_singleton(&mut delivery_date, date, "/delivery_date", &child.xpath)?;
            }
        } else if child.is(NS_RAM, "ShipToTradeParty") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 deliver-to party `ShipToTradeParty` (BG-13).",
            )?;
        } else if child.is(NS_RAM, "DespatchAdviceReferencedDocument") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 despatch advice reference `DespatchAdviceReferencedDocument` (BT-16).",
            )?;
        } else if child.is(NS_RAM, "ReceivingAdviceReferencedDocument") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 receiving advice reference `ReceivingAdviceReferencedDocument` (BT-15).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside ApplicableHeaderTradeDelivery.",
                    child.local
                ),
            )?;
        }
    }

    Ok(delivery_date)
}

fn parse_actual_delivery_event(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Option<Date>, ParseError> {
    if elem.is_empty {
        return Ok(None);
    }

    let mut occurrence_date: Option<Date> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "OccurrenceDateTime") {
            let d = r.read_date_102_wrapper(&child, NS_UDT, "/delivery_date")?;
            set_singleton(&mut occurrence_date, d, "/delivery_date", &child.xpath)?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside ActualDeliverySupplyChainEvent.",
                    child.local
                ),
            )?;
        }
    }

    Ok(occurrence_date)
}
