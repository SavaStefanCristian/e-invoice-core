//! Strict UN/CEFACT CII D16B / Factur-X 1.09.2 EN 16931 XML emission.

use e_invoice_schema::{
    CompileError, CompiledXml, Contact, DocumentAllowanceCharge, ElectronicAddress, Invoice,
    InvoiceLine, LegalIdentifier, LineAllowanceCharge, PostalAddress, ProfileSpec, TaxBreakdown,
    XmlSyntax,
};
use jiff::civil::Date;

use crate::writer::TrackedXmlWriter;

const NS_RSM: &str = "urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100";
const NS_RAM: &str =
    "urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100";
const NS_QDT: &str = "urn:un:unece:uncefact:data:standard:QualifiedDataType:100";
const NS_UDT: &str = "urn:un:unece:uncefact:data:standard:UnqualifiedDataType:100";

fn non_empty(opt: &Option<String>) -> Option<&str> {
    opt.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

fn format_date_102(date: Date) -> String {
    format!("{:04}{:02}{:02}", date.year(), date.month(), date.day())
}

fn contact_has_fields(contact: &Contact) -> bool {
    non_empty(&contact.name).is_some()
        || non_empty(&contact.phone).is_some()
        || non_empty(&contact.email).is_some()
}

/// Compiles `invoice` into deterministic UN/CEFACT CII D16B XML and a synchronized `SourceMap`.
pub(crate) fn emit_cii(
    invoice: &Invoice,
    profile: &ProfileSpec,
) -> Result<CompiledXml, CompileError> {
    if profile.syntax != XmlSyntax::CiiD16b {
        return Err(CompileError::SyntaxMismatch {
            expected: XmlSyntax::CiiD16b,
            actual: profile.syntax,
            profile: profile.id,
        });
    }

    let mut w = TrackedXmlWriter::new()?;

    w.start(
        "rsm:CrossIndustryInvoice",
        &[
            ("xmlns:rsm", NS_RSM),
            ("xmlns:ram", NS_RAM),
            ("xmlns:qdt", NS_QDT),
            ("xmlns:udt", NS_UDT),
        ],
        Some(""),
    )?;

    emit_document_context(&mut w, profile)?;
    emit_exchanged_document(&mut w, invoice)?;
    emit_supply_chain_trade_transaction(&mut w, invoice)?;

    w.end("rsm:CrossIndustryInvoice")?;

    let (xml_bytes, source_map) = w.into_parts();
    Ok(CompiledXml {
        profile: profile.id,
        xml_bytes,
        source_map,
    })
}

fn emit_document_context(
    w: &mut TrackedXmlWriter,
    profile: &ProfileSpec,
) -> Result<(), CompileError> {
    w.start("rsm:ExchangedDocumentContext", &[], None)?;

    if let Some(process_id) = profile.default_profile_id {
        w.start(
            "ram:BusinessProcessSpecifiedDocumentContextParameter",
            &[],
            None,
        )?;
        w.text_elem("ram:ID", &[], process_id, None)?;
        w.end("ram:BusinessProcessSpecifiedDocumentContextParameter")?;
    }

    w.start("ram:GuidelineSpecifiedDocumentContextParameter", &[], None)?;
    w.text_elem("ram:ID", &[], profile.customization_id, None)?;
    w.end("ram:GuidelineSpecifiedDocumentContextParameter")?;

    w.end("rsm:ExchangedDocumentContext")
}

fn emit_exchanged_document(
    w: &mut TrackedXmlWriter,
    invoice: &Invoice,
) -> Result<(), CompileError> {
    w.start("rsm:ExchangedDocument", &[], None)?;

    w.text_elem("ram:ID", &[], &invoice.id, Some("/id"))?;
    w.text_elem(
        "ram:TypeCode",
        &[],
        invoice.type_code.as_str(),
        Some("/type_code"),
    )?;

    w.start("ram:IssueDateTime", &[], Some("/issue_date"))?;
    let issue_102 = format_date_102(invoice.issue_date);
    w.text_elem(
        "udt:DateTimeString",
        &[("format", "102")],
        &issue_102,
        Some("/issue_date"),
    )?;
    w.end("ram:IssueDateTime")?;

    for (idx, note) in invoice.notes.iter().enumerate() {
        let note_ptr = format!("/notes/{idx}");
        w.start("ram:IncludedNote", &[], Some(&note_ptr))?;
        w.text_elem(
            "ram:Content",
            &[],
            &note.text,
            Some(&format!("{note_ptr}/text")),
        )?;
        if let Some(sc) = non_empty(&note.subject_code) {
            w.text_elem(
                "ram:SubjectCode",
                &[],
                sc,
                Some(&format!("{note_ptr}/subject_code")),
            )?;
        }
        w.end("ram:IncludedNote")?;
    }

    w.end("rsm:ExchangedDocument")
}

fn emit_supply_chain_trade_transaction(
    w: &mut TrackedXmlWriter,
    invoice: &Invoice,
) -> Result<(), CompileError> {
    w.start("rsm:SupplyChainTradeTransaction", &[], None)?;

    for (idx, line) in invoice.lines.iter().enumerate() {
        emit_line_item(w, idx, line)?;
    }

    emit_header_trade_agreement(w, invoice)?;
    emit_header_trade_delivery(w, invoice)?;
    emit_header_trade_settlement(w, invoice)?;

    w.end("rsm:SupplyChainTradeTransaction")
}

fn emit_line_item(
    w: &mut TrackedXmlWriter,
    idx: usize,
    line: &InvoiceLine,
) -> Result<(), CompileError> {
    let line_ptr = format!("/lines/{idx}");
    w.start("ram:IncludedSupplyChainTradeLineItem", &[], Some(&line_ptr))?;

    // 1. AssociatedDocumentLineDocument
    w.start("ram:AssociatedDocumentLineDocument", &[], None)?;
    w.text_elem("ram:LineID", &[], &line.id, Some(&format!("{line_ptr}/id")))?;
    w.end("ram:AssociatedDocumentLineDocument")?;

    // 2. SpecifiedTradeProduct (strict XSD order: GlobalID, SellerAssignedID, Name, Description)
    let item_ptr = format!("{line_ptr}/item");
    w.start("ram:SpecifiedTradeProduct", &[], Some(&item_ptr))?;
    if let Some(ref std_id) = line.item.standard_id {
        w.text_elem(
            "ram:GlobalID",
            &[("schemeID", std_id.scheme_id.as_str())],
            &std_id.id,
            Some(&format!("{item_ptr}/standard_id")),
        )?;
    }
    if let Some(sku) = non_empty(&line.item.seller_id) {
        w.text_elem(
            "ram:SellerAssignedID",
            &[],
            sku,
            Some(&format!("{item_ptr}/seller_id")),
        )?;
    }
    w.text_elem(
        "ram:Name",
        &[],
        &line.item.name,
        Some(&format!("{item_ptr}/name")),
    )?;
    if let Some(desc) = non_empty(&line.item.description) {
        w.text_elem(
            "ram:Description",
            &[],
            desc,
            Some(&format!("{item_ptr}/description")),
        )?;
    }
    w.end("ram:SpecifiedTradeProduct")?;

    // 3. SpecifiedLineTradeAgreement (BG-29)
    let price_ptr = format!("{line_ptr}/price");
    w.start("ram:SpecifiedLineTradeAgreement", &[], Some(&price_ptr))?;
    w.start("ram:NetPriceProductTradePrice", &[], Some(&price_ptr))?;
    let price_str = line.price.net_amount.to_string();
    w.text_elem(
        "ram:ChargeAmount",
        &[],
        &price_str,
        Some(&format!("{price_ptr}/net_amount")),
    )?;
    if let Some(base_qty) = line.price.base_quantity {
        let base_str = base_qty.to_string();
        if let Some(ref base_unit) = line.price.base_quantity_unit_code {
            w.text_elem(
                "ram:BasisQuantity",
                &[("unitCode", base_unit.as_str())],
                &base_str,
                Some(&format!("{price_ptr}/base_quantity")),
            )?;
        } else {
            w.text_elem(
                "ram:BasisQuantity",
                &[],
                &base_str,
                Some(&format!("{price_ptr}/base_quantity")),
            )?;
        }
    }
    w.end("ram:NetPriceProductTradePrice")?;
    w.end("ram:SpecifiedLineTradeAgreement")?;

    // 4. SpecifiedLineTradeDelivery
    w.start("ram:SpecifiedLineTradeDelivery", &[], None)?;
    let qty_str = line.quantity.to_string();
    w.text_elem(
        "ram:BilledQuantity",
        &[("unitCode", line.unit_code.as_str())],
        &qty_str,
        Some(&format!("{line_ptr}/quantity")),
    )?;
    w.end("ram:SpecifiedLineTradeDelivery")?;

    // 5. SpecifiedLineTradeSettlement
    w.start("ram:SpecifiedLineTradeSettlement", &[], None)?;

    let tax_ptr = format!("{line_ptr}/tax");
    w.start("ram:ApplicableTradeTax", &[], Some(&tax_ptr))?;
    w.text_elem("ram:TypeCode", &[], "VAT", None)?;
    w.text_elem(
        "ram:CategoryCode",
        &[],
        line.tax.category_code.as_str(),
        Some(&format!("{tax_ptr}/category_code")),
    )?;
    if let Some(rate) = line.tax.rate_percent {
        let rate_str = rate.to_string();
        w.text_elem(
            "ram:RateApplicablePercent",
            &[],
            &rate_str,
            Some(&format!("{tax_ptr}/rate_percent")),
        )?;
    }
    w.end("ram:ApplicableTradeTax")?;

    for (ac_idx, ac) in line.allowances_charges.iter().enumerate() {
        emit_line_allowance_charge(w, idx, ac_idx, ac)?;
    }

    w.start(
        "ram:SpecifiedTradeSettlementLineMonetarySummation",
        &[],
        None,
    )?;
    let net_str = line.net_amount.to_string();
    w.text_elem(
        "ram:LineTotalAmount",
        &[],
        &net_str,
        Some(&format!("{line_ptr}/net_amount")),
    )?;
    w.end("ram:SpecifiedTradeSettlementLineMonetarySummation")?;

    w.end("ram:SpecifiedLineTradeSettlement")?;
    w.end("ram:IncludedSupplyChainTradeLineItem")
}

fn emit_line_allowance_charge(
    w: &mut TrackedXmlWriter,
    line_idx: usize,
    ac_idx: usize,
    ac: &LineAllowanceCharge,
) -> Result<(), CompileError> {
    let ac_ptr = format!("/lines/{line_idx}/allowances_charges/{ac_idx}");
    w.start("ram:SpecifiedTradeAllowanceCharge", &[], Some(&ac_ptr))?;

    w.start(
        "ram:ChargeIndicator",
        &[],
        Some(&format!("{ac_ptr}/is_charge")),
    )?;
    w.text_elem(
        "udt:Indicator",
        &[],
        if ac.is_charge { "true" } else { "false" },
        Some(&format!("{ac_ptr}/is_charge")),
    )?;
    w.end("ram:ChargeIndicator")?;

    if let Some(pct) = ac.percentage {
        let pct_str = pct.to_string();
        w.text_elem(
            "ram:CalculationPercent",
            &[],
            &pct_str,
            Some(&format!("{ac_ptr}/percentage")),
        )?;
    }
    if let Some(base) = ac.base_amount {
        let base_str = base.to_string();
        w.text_elem(
            "ram:BasisAmount",
            &[],
            &base_str,
            Some(&format!("{ac_ptr}/base_amount")),
        )?;
    }
    let amt_str = ac.amount.to_string();
    w.text_elem(
        "ram:ActualAmount",
        &[],
        &amt_str,
        Some(&format!("{ac_ptr}/amount")),
    )?;

    if let Some(rc) = ac.reason_code {
        w.text_elem(
            "ram:ReasonCode",
            &[],
            rc.as_str(),
            Some(&format!("{ac_ptr}/reason_code")),
        )?;
    }
    if let Some(reason) = non_empty(&ac.reason) {
        w.text_elem("ram:Reason", &[], reason, Some(&format!("{ac_ptr}/reason")))?;
    }

    w.end("ram:SpecifiedTradeAllowanceCharge")
}

fn emit_header_trade_agreement(
    w: &mut TrackedXmlWriter,
    invoice: &Invoice,
) -> Result<(), CompileError> {
    w.start("ram:ApplicableHeaderTradeAgreement", &[], None)?;

    if let Some(buyer_ref) = non_empty(&invoice.buyer_reference) {
        w.text_elem(
            "ram:BuyerReference",
            &[],
            buyer_ref,
            Some("/buyer_reference"),
        )?;
    }

    // SellerTradeParty (BG-4)
    emit_trade_party(
        w,
        "ram:SellerTradeParty",
        "/seller",
        &invoice.seller.name,
        invoice.seller.trading_name.as_ref(),
        invoice.seller.legal_registration_id.as_ref(),
        invoice.seller.contact.as_ref(),
        &invoice.seller.address,
        invoice.seller.electronic_address.as_ref(),
        invoice.seller.vat_id.as_ref(),
        invoice.seller.tax_registration_id.as_ref(),
    )?;

    // BuyerTradeParty (BG-7)
    emit_trade_party(
        w,
        "ram:BuyerTradeParty",
        "/buyer",
        &invoice.buyer.name,
        None,
        invoice.buyer.legal_registration_id.as_ref(),
        invoice.buyer.contact.as_ref(),
        &invoice.buyer.address,
        invoice.buyer.electronic_address.as_ref(),
        invoice.buyer.vat_id.as_ref(),
        None,
    )?;

    if let Some(po) = non_empty(&invoice.purchase_order_reference) {
        w.start(
            "ram:BuyerOrderReferencedDocument",
            &[],
            Some("/purchase_order_reference"),
        )?;
        w.text_elem(
            "ram:IssuerAssignedID",
            &[],
            po,
            Some("/purchase_order_reference"),
        )?;
        w.end("ram:BuyerOrderReferencedDocument")?;
    }

    if let Some(contract) = non_empty(&invoice.contract_reference) {
        w.start(
            "ram:ContractReferencedDocument",
            &[],
            Some("/contract_reference"),
        )?;
        w.text_elem(
            "ram:IssuerAssignedID",
            &[],
            contract,
            Some("/contract_reference"),
        )?;
        w.end("ram:ContractReferencedDocument")?;
    }

    w.end("ram:ApplicableHeaderTradeAgreement")
}

#[allow(clippy::too_many_arguments)]
fn emit_trade_party(
    w: &mut TrackedXmlWriter,
    tag: &str,
    base_ptr: &str,
    name: &str,
    trading_name: Option<&String>,
    legal_id: Option<&LegalIdentifier>,
    contact: Option<&Contact>,
    address: &PostalAddress,
    electronic_address: Option<&ElectronicAddress>,
    vat_id: Option<&String>,
    tax_reg_id: Option<&String>,
) -> Result<(), CompileError> {
    w.start(tag, &[], Some(base_ptr))?;

    w.text_elem("ram:Name", &[], name, Some(&format!("{base_ptr}/name")))?;

    let trading = trading_name.map(|s| s.trim()).filter(|s| !s.is_empty());
    if legal_id.is_some() || trading.is_some() {
        w.start(
            "ram:SpecifiedLegalOrganization",
            &[],
            Some(&format!("{base_ptr}/legal_registration_id")),
        )?;
        if let Some(legal) = legal_id {
            if let Some(scheme) = legal.scheme_id {
                w.text_elem(
                    "ram:ID",
                    &[("schemeID", scheme.as_str())],
                    &legal.id,
                    Some(&format!("{base_ptr}/legal_registration_id/id")),
                )?;
            } else {
                w.text_elem(
                    "ram:ID",
                    &[],
                    &legal.id,
                    Some(&format!("{base_ptr}/legal_registration_id/id")),
                )?;
            }
        }
        if let Some(tn) = trading {
            w.text_elem(
                "ram:TradingBusinessName",
                &[],
                tn,
                Some(&format!("{base_ptr}/trading_name")),
            )?;
        }
        w.end("ram:SpecifiedLegalOrganization")?;
    }

    if let Some(c) = contact
        && contact_has_fields(c)
    {
        let c_ptr = format!("{base_ptr}/contact");
        w.start("ram:DefinedTradeContact", &[], Some(&c_ptr))?;
        if let Some(n) = non_empty(&c.name) {
            w.text_elem("ram:PersonName", &[], n, Some(&format!("{c_ptr}/name")))?;
        }
        if let Some(phone) = non_empty(&c.phone) {
            w.start(
                "ram:TelephoneUniversalCommunication",
                &[],
                Some(&format!("{c_ptr}/phone")),
            )?;
            w.text_elem(
                "ram:CompleteNumber",
                &[],
                phone,
                Some(&format!("{c_ptr}/phone")),
            )?;
            w.end("ram:TelephoneUniversalCommunication")?;
        }
        if let Some(email) = non_empty(&c.email) {
            w.start(
                "ram:EmailURIUniversalCommunication",
                &[],
                Some(&format!("{c_ptr}/email")),
            )?;
            w.text_elem("ram:URIID", &[], email, Some(&format!("{c_ptr}/email")))?;
            w.end("ram:EmailURIUniversalCommunication")?;
        }
        w.end("ram:DefinedTradeContact")?;
    }

    // PostalTradeAddress (strict XSD order: PostcodeCode, LineOne, LineTwo, CityName, CountryID, CountrySubDivisionName)
    let addr_ptr = format!("{base_ptr}/address");
    w.start("ram:PostalTradeAddress", &[], Some(&addr_ptr))?;
    if let Some(postcode) = non_empty(&address.postal_code) {
        w.text_elem(
            "ram:PostcodeCode",
            &[],
            postcode,
            Some(&format!("{addr_ptr}/postal_code")),
        )?;
    }
    if let Some(line1) = non_empty(&address.line1) {
        w.text_elem(
            "ram:LineOne",
            &[],
            line1,
            Some(&format!("{addr_ptr}/line1")),
        )?;
    }
    if let Some(line2) = non_empty(&address.line2) {
        w.text_elem(
            "ram:LineTwo",
            &[],
            line2,
            Some(&format!("{addr_ptr}/line2")),
        )?;
    }
    if let Some(city) = non_empty(&address.city) {
        w.text_elem("ram:CityName", &[], city, Some(&format!("{addr_ptr}/city")))?;
    }
    w.text_elem(
        "ram:CountryID",
        &[],
        address.country_code.as_str(),
        Some(&format!("{addr_ptr}/country_code")),
    )?;
    if let Some(subdiv) = non_empty(&address.country_subdivision) {
        w.text_elem(
            "ram:CountrySubDivisionName",
            &[],
            subdiv,
            Some(&format!("{addr_ptr}/country_subdivision")),
        )?;
    }
    w.end("ram:PostalTradeAddress")?;

    if let Some(eas) = electronic_address
        && !eas.value.trim().is_empty()
    {
        let eas_ptr = format!("{base_ptr}/electronic_address");
        w.start("ram:URIUniversalCommunication", &[], Some(&eas_ptr))?;
        w.text_elem(
            "ram:URIID",
            &[("schemeID", eas.scheme_id.as_str())],
            &eas.value,
            Some(&format!("{eas_ptr}/value")),
        )?;
        w.end("ram:URIUniversalCommunication")?;
    }

    if let Some(vat) = vat_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let vat_ptr = format!("{base_ptr}/vat_id");
        w.start("ram:SpecifiedTaxRegistration", &[], Some(&vat_ptr))?;
        w.text_elem("ram:ID", &[("schemeID", "VA")], vat, Some(&vat_ptr))?;
        w.end("ram:SpecifiedTaxRegistration")?;
    }

    if let Some(fc) = tax_reg_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let fc_ptr = format!("{base_ptr}/tax_registration_id");
        w.start("ram:SpecifiedTaxRegistration", &[], Some(&fc_ptr))?;
        w.text_elem("ram:ID", &[("schemeID", "FC")], fc, Some(&fc_ptr))?;
        w.end("ram:SpecifiedTaxRegistration")?;
    }

    w.end(tag)
}

fn emit_header_trade_delivery(
    w: &mut TrackedXmlWriter,
    invoice: &Invoice,
) -> Result<(), CompileError> {
    if let Some(delivery_date) = invoice.delivery_date {
        w.start(
            "ram:ApplicableHeaderTradeDelivery",
            &[],
            Some("/delivery_date"),
        )?;
        w.start(
            "ram:ActualDeliverySupplyChainEvent",
            &[],
            Some("/delivery_date"),
        )?;
        w.start("ram:OccurrenceDateTime", &[], Some("/delivery_date"))?;
        let d102 = format_date_102(delivery_date);
        w.text_elem(
            "udt:DateTimeString",
            &[("format", "102")],
            &d102,
            Some("/delivery_date"),
        )?;
        w.end("ram:OccurrenceDateTime")?;
        w.end("ram:ActualDeliverySupplyChainEvent")?;
        w.end("ram:ApplicableHeaderTradeDelivery")
    } else {
        // CII XSD mandates 1..1 ApplicableHeaderTradeDelivery even when empty.
        w.empty("ram:ApplicableHeaderTradeDelivery", &[], None)
    }
}

fn emit_header_trade_settlement(
    w: &mut TrackedXmlWriter,
    invoice: &Invoice,
) -> Result<(), CompileError> {
    w.start("ram:ApplicableHeaderTradeSettlement", &[], None)?;

    // 1. PaymentReference (BT-83)
    if let Some(rem) = invoice
        .payment
        .as_ref()
        .and_then(|p| non_empty(&p.remittance_information))
    {
        w.text_elem(
            "ram:PaymentReference",
            &[],
            rem,
            Some("/payment/remittance_information"),
        )?;
    }

    // 2. TaxCurrencyCode (BT-6) MUST precede InvoiceCurrencyCode (BT-5)
    if let Some(tcc) = invoice.tax_currency_code {
        w.text_elem(
            "ram:TaxCurrencyCode",
            &[],
            tcc.as_str(),
            Some("/tax_currency_code"),
        )?;
    }

    // 3. InvoiceCurrencyCode (BT-5)
    w.text_elem(
        "ram:InvoiceCurrencyCode",
        &[],
        invoice.currency_code.as_str(),
        Some("/currency_code"),
    )?;

    // 4. SpecifiedTradeSettlementPaymentMeans (BG-16 / BG-17)
    if let Some(ref payment) = invoice.payment
        && let Some(means) = payment.means_code
    {
        w.start(
            "ram:SpecifiedTradeSettlementPaymentMeans",
            &[],
            Some("/payment"),
        )?;
        w.text_elem(
            "ram:TypeCode",
            &[],
            means.as_str(),
            Some("/payment/means_code"),
        )?;

        if let Some(ref ct) = payment.credit_transfer {
            w.start(
                "ram:PayeePartyCreditorFinancialAccount",
                &[],
                Some("/payment/credit_transfer"),
            )?;
            w.text_elem(
                "ram:IBANID",
                &[],
                &ct.iban,
                Some("/payment/credit_transfer/iban"),
            )?;
            if let Some(acc_name) = non_empty(&ct.account_name) {
                w.text_elem(
                    "ram:AccountName",
                    &[],
                    acc_name,
                    Some("/payment/credit_transfer/account_name"),
                )?;
            }
            w.end("ram:PayeePartyCreditorFinancialAccount")?;

            if let Some(bic) = non_empty(&ct.bic) {
                w.start(
                    "ram:PayeeSpecifiedCreditorFinancialInstitution",
                    &[],
                    Some("/payment/credit_transfer/bic"),
                )?;
                w.text_elem("ram:BICID", &[], bic, Some("/payment/credit_transfer/bic"))?;
                w.end("ram:PayeeSpecifiedCreditorFinancialInstitution")?;
            }
        }

        w.end("ram:SpecifiedTradeSettlementPaymentMeans")?;
    }

    // 5. ApplicableTradeTax (BG-23)
    for (idx, tb) in invoice.tax_breakdown.iter().enumerate() {
        emit_tax_breakdown(w, idx, tb)?;
    }

    // 6. BillingSpecifiedPeriod (BG-14)
    if let Some(ref bp) = invoice.billing_period
        && (bp.start_date.is_some() || bp.end_date.is_some())
    {
        w.start("ram:BillingSpecifiedPeriod", &[], Some("/billing_period"))?;
        if let Some(start) = bp.start_date {
            w.start("ram:StartDateTime", &[], Some("/billing_period/start_date"))?;
            let s102 = format_date_102(start);
            w.text_elem(
                "udt:DateTimeString",
                &[("format", "102")],
                &s102,
                Some("/billing_period/start_date"),
            )?;
            w.end("ram:StartDateTime")?;
        }
        if let Some(end) = bp.end_date {
            w.start("ram:EndDateTime", &[], Some("/billing_period/end_date"))?;
            let e102 = format_date_102(end);
            w.text_elem(
                "udt:DateTimeString",
                &[("format", "102")],
                &e102,
                Some("/billing_period/end_date"),
            )?;
            w.end("ram:EndDateTime")?;
        }
        w.end("ram:BillingSpecifiedPeriod")?;
    }

    // 7. SpecifiedTradeAllowanceCharge (BG-20 / BG-21)
    for (idx, ac) in invoice.document_allowances_charges.iter().enumerate() {
        emit_document_allowance_charge(w, idx, ac)?;
    }

    // 8. SpecifiedTradePaymentTerms (BT-20 & BT-9)
    let terms_desc = invoice
        .payment
        .as_ref()
        .and_then(|p| non_empty(&p.terms_description));
    if terms_desc.is_some() || invoice.due_date.is_some() {
        w.start("ram:SpecifiedTradePaymentTerms", &[], Some("/payment"))?;
        if let Some(desc) = terms_desc {
            w.text_elem(
                "ram:Description",
                &[],
                desc,
                Some("/payment/terms_description"),
            )?;
        }
        if let Some(due) = invoice.due_date {
            w.start("ram:DueDateDateTime", &[], Some("/due_date"))?;
            let due_102 = format_date_102(due);
            w.text_elem(
                "udt:DateTimeString",
                &[("format", "102")],
                &due_102,
                Some("/due_date"),
            )?;
            w.end("ram:DueDateDateTime")?;
        }
        w.end("ram:SpecifiedTradePaymentTerms")?;
    }

    // 9. SpecifiedTradeSettlementHeaderMonetarySummation (BG-22)
    // Strict CII order: LineTotalAmount, ChargeTotalAmount, AllowanceTotalAmount,
    // TaxBasisTotalAmount, TaxTotalAmount(s), RoundingAmount, GrandTotalAmount,
    // TotalPrepaidAmount, DuePayableAmount.
    w.start(
        "ram:SpecifiedTradeSettlementHeaderMonetarySummation",
        &[],
        Some("/totals"),
    )?;
    let line_total = invoice.totals.line_net_total.to_string();
    w.text_elem(
        "ram:LineTotalAmount",
        &[],
        &line_total,
        Some("/totals/line_net_total"),
    )?;
    if let Some(charges) = invoice.totals.charges_total {
        let s = charges.to_string();
        w.text_elem(
            "ram:ChargeTotalAmount",
            &[],
            &s,
            Some("/totals/charges_total"),
        )?;
    }
    if let Some(allowances) = invoice.totals.allowances_total {
        let s = allowances.to_string();
        w.text_elem(
            "ram:AllowanceTotalAmount",
            &[],
            &s,
            Some("/totals/allowances_total"),
        )?;
    }
    let tax_excl = invoice.totals.tax_exclusive_amount.to_string();
    w.text_elem(
        "ram:TaxBasisTotalAmount",
        &[],
        &tax_excl,
        Some("/totals/tax_exclusive_amount"),
    )?;
    let tax_total = invoice.totals.tax_total.to_string();
    w.text_elem(
        "ram:TaxTotalAmount",
        &[("currencyID", invoice.currency_code.as_str())],
        &tax_total,
        Some("/totals/tax_total"),
    )?;
    if let (Some(tcc), Some(acc_tax)) = (
        invoice.tax_currency_code,
        invoice.totals.tax_total_in_accounting_currency,
    ) {
        let acc_str = acc_tax.to_string();
        w.text_elem(
            "ram:TaxTotalAmount",
            &[("currencyID", tcc.as_str())],
            &acc_str,
            Some("/totals/tax_total_in_accounting_currency"),
        )?;
    }
    if let Some(rounding) = invoice.totals.rounding_amount {
        let s = rounding.to_string();
        w.text_elem(
            "ram:RoundingAmount",
            &[],
            &s,
            Some("/totals/rounding_amount"),
        )?;
    }
    let grand_total = invoice.totals.tax_inclusive_amount.to_string();
    w.text_elem(
        "ram:GrandTotalAmount",
        &[],
        &grand_total,
        Some("/totals/tax_inclusive_amount"),
    )?;
    if let Some(prepaid) = invoice.totals.prepaid_amount {
        let s = prepaid.to_string();
        w.text_elem(
            "ram:TotalPrepaidAmount",
            &[],
            &s,
            Some("/totals/prepaid_amount"),
        )?;
    }
    let due_payable = invoice.totals.payable_amount.to_string();
    w.text_elem(
        "ram:DuePayableAmount",
        &[],
        &due_payable,
        Some("/totals/payable_amount"),
    )?;
    w.end("ram:SpecifiedTradeSettlementHeaderMonetarySummation")?;

    // 10. InvoiceReferencedDocument (BG-3; FormattedIssueDateTime uses qdt:DateTimeString!)
    for (idx, prev) in invoice.preceding_invoices.iter().enumerate() {
        let prev_ptr = format!("/preceding_invoices/{idx}");
        w.start("ram:InvoiceReferencedDocument", &[], Some(&prev_ptr))?;
        w.text_elem(
            "ram:IssuerAssignedID",
            &[],
            &prev.id,
            Some(&format!("{prev_ptr}/id")),
        )?;
        if let Some(issue_date) = prev.issue_date {
            let date_ptr = format!("{prev_ptr}/issue_date");
            w.start("ram:FormattedIssueDateTime", &[], Some(&date_ptr))?;
            let d102 = format_date_102(issue_date);
            w.text_elem(
                "qdt:DateTimeString",
                &[("format", "102")],
                &d102,
                Some(&date_ptr),
            )?;
            w.end("ram:FormattedIssueDateTime")?;
        }
        w.end("ram:InvoiceReferencedDocument")?;
    }

    w.end("ram:ApplicableHeaderTradeSettlement")
}

fn emit_tax_breakdown(
    w: &mut TrackedXmlWriter,
    idx: usize,
    tb: &TaxBreakdown,
) -> Result<(), CompileError> {
    // Strict TradeTaxType order: CalculatedAmount, TypeCode, ExemptionReason, BasisAmount,
    // CategoryCode, ExemptionReasonCode, RateApplicablePercent.
    let tb_ptr = format!("/tax_breakdown/{idx}");
    w.start("ram:ApplicableTradeTax", &[], Some(&tb_ptr))?;

    let tax_str = tb.tax_amount.to_string();
    w.text_elem(
        "ram:CalculatedAmount",
        &[],
        &tax_str,
        Some(&format!("{tb_ptr}/tax_amount")),
    )?;
    w.text_elem("ram:TypeCode", &[], "VAT", None)?;
    if let Some(reason) = non_empty(&tb.exemption_reason) {
        w.text_elem(
            "ram:ExemptionReason",
            &[],
            reason,
            Some(&format!("{tb_ptr}/exemption_reason")),
        )?;
    }
    let basis_str = tb.taxable_amount.to_string();
    w.text_elem(
        "ram:BasisAmount",
        &[],
        &basis_str,
        Some(&format!("{tb_ptr}/taxable_amount")),
    )?;
    w.text_elem(
        "ram:CategoryCode",
        &[],
        tb.category_code.as_str(),
        Some(&format!("{tb_ptr}/category_code")),
    )?;
    if let Some(code) = tb.exemption_reason_code {
        w.text_elem(
            "ram:ExemptionReasonCode",
            &[],
            code.as_str(),
            Some(&format!("{tb_ptr}/exemption_reason_code")),
        )?;
    }
    if let Some(rate) = tb.rate_percent {
        let rate_str = rate.to_string();
        w.text_elem(
            "ram:RateApplicablePercent",
            &[],
            &rate_str,
            Some(&format!("{tb_ptr}/rate_percent")),
        )?;
    }

    w.end("ram:ApplicableTradeTax")
}

fn emit_document_allowance_charge(
    w: &mut TrackedXmlWriter,
    idx: usize,
    ac: &DocumentAllowanceCharge,
) -> Result<(), CompileError> {
    let ac_ptr = format!("/document_allowances_charges/{idx}");
    w.start("ram:SpecifiedTradeAllowanceCharge", &[], Some(&ac_ptr))?;

    w.start(
        "ram:ChargeIndicator",
        &[],
        Some(&format!("{ac_ptr}/is_charge")),
    )?;
    w.text_elem(
        "udt:Indicator",
        &[],
        if ac.is_charge { "true" } else { "false" },
        Some(&format!("{ac_ptr}/is_charge")),
    )?;
    w.end("ram:ChargeIndicator")?;

    if let Some(pct) = ac.percentage {
        let s = pct.to_string();
        w.text_elem(
            "ram:CalculationPercent",
            &[],
            &s,
            Some(&format!("{ac_ptr}/percentage")),
        )?;
    }
    if let Some(base) = ac.base_amount {
        let s = base.to_string();
        w.text_elem(
            "ram:BasisAmount",
            &[],
            &s,
            Some(&format!("{ac_ptr}/base_amount")),
        )?;
    }
    let amt = ac.amount.to_string();
    w.text_elem(
        "ram:ActualAmount",
        &[],
        &amt,
        Some(&format!("{ac_ptr}/amount")),
    )?;

    if let Some(rc) = ac.reason_code {
        w.text_elem(
            "ram:ReasonCode",
            &[],
            rc.as_str(),
            Some(&format!("{ac_ptr}/reason_code")),
        )?;
    }
    if let Some(reason) = non_empty(&ac.reason) {
        w.text_elem("ram:Reason", &[], reason, Some(&format!("{ac_ptr}/reason")))?;
    }

    w.start("ram:CategoryTradeTax", &[], Some(&ac_ptr))?;
    w.text_elem("ram:TypeCode", &[], "VAT", None)?;
    w.text_elem(
        "ram:CategoryCode",
        &[],
        ac.tax_category_code.as_str(),
        Some(&format!("{ac_ptr}/tax_category_code")),
    )?;
    if let Some(rate) = ac.tax_rate_percent {
        let s = rate.to_string();
        w.text_elem(
            "ram:RateApplicablePercent",
            &[],
            &s,
            Some(&format!("{ac_ptr}/tax_rate_percent")),
        )?;
    }
    w.end("ram:CategoryTradeTax")?;

    w.end("ram:SpecifiedTradeAllowanceCharge")
}
