//! Strict OASIS UBL 2.1 `Invoice` (`380`/`384`/`389`) and `CreditNote` (`381`) XML emission.

use e_invoice_schema::{
    CompileError, CompiledXml, Contact, DocumentAllowanceCharge, ElectronicAddress, Invoice,
    InvoiceLine, LegalIdentifier, LineAllowanceCharge, PostalAddress, ProfileSpec, TaxBreakdown,
    XmlSyntax,
};
use jiff::civil::Date;

use crate::writer::TrackedXmlWriter;

const NS_UBL_INVOICE: &str = "urn:oasis:names:specification:ubl:schema:xsd:Invoice-2";
const NS_UBL_CREDIT_NOTE: &str = "urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2";
const NS_CAC: &str = "urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2";
const NS_CBC: &str = "urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2";

fn non_empty(opt: &Option<String>) -> Option<&str> {
    opt.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

fn format_date_iso(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

fn contact_has_fields(contact: &Contact) -> bool {
    non_empty(&contact.name).is_some()
        || non_empty(&contact.phone).is_some()
        || non_empty(&contact.email).is_some()
}

/// Compiles `invoice` into deterministic OASIS UBL 2.1 XML and a synchronized `SourceMap`.
pub(crate) fn emit_ubl(
    invoice: &Invoice,
    profile: &ProfileSpec,
) -> Result<CompiledXml, CompileError> {
    if profile.syntax != XmlSyntax::Ubl21 {
        return Err(CompileError::SyntaxMismatch {
            expected: XmlSyntax::Ubl21,
            actual: profile.syntax,
            profile: profile.id,
        });
    }

    let is_credit_note = invoice.type_code.is_credit_note();

    // UBL 2.1 CreditNote has no document-level `cbc:DueDate`; `BT-9` maps to
    // `cac:PaymentMeans/cbc:PaymentDueDate`, which requires `payment.means_code` (BT-81).
    // Never silently drop `due_date`.
    if is_credit_note
        && invoice.due_date.is_some()
        && invoice
            .payment
            .as_ref()
            .and_then(|p| p.means_code)
            .is_none()
    {
        return Err(CompileError::UnsupportedMapping {
            field: "/due_date",
            reason: "OASIS UBL 2.1 CreditNote (type_code 381) has no document-level cbc:DueDate; BT-9 maps to cac:PaymentMeans/cbc:PaymentDueDate and therefore requires payment.means_code (BT-81)".to_owned(),
        });
    }

    let (root_tag, root_ns, type_code_tag) = if is_credit_note {
        (
            "ubl:CreditNote",
            NS_UBL_CREDIT_NOTE,
            "cbc:CreditNoteTypeCode",
        )
    } else {
        ("ubl:Invoice", NS_UBL_INVOICE, "cbc:InvoiceTypeCode")
    };

    let ccy = invoice.currency_code.as_str();
    let mut w = TrackedXmlWriter::new()?;

    w.start(
        root_tag,
        &[
            ("xmlns:ubl", root_ns),
            ("xmlns:cac", NS_CAC),
            ("xmlns:cbc", NS_CBC),
        ],
        Some(""),
    )?;

    // 1. CustomizationID (BT-24) & optional ProfileID (BT-23)
    w.text_elem("cbc:CustomizationID", &[], profile.customization_id, None)?;
    if let Some(process_id) = profile.default_profile_id {
        w.text_elem("cbc:ProfileID", &[], process_id, None)?;
    }

    // 2. ID (BT-1), IssueDate (BT-2), DueDate (BT-9 on Invoice only), TypeCode (BT-3)
    w.text_elem("cbc:ID", &[], &invoice.id, Some("/id"))?;
    let issue_iso = format_date_iso(invoice.issue_date);
    w.text_elem("cbc:IssueDate", &[], &issue_iso, Some("/issue_date"))?;
    if !is_credit_note && let Some(due_date) = invoice.due_date {
        let due_iso = format_date_iso(due_date);
        w.text_elem("cbc:DueDate", &[], &due_iso, Some("/due_date"))?;
    }
    w.text_elem(
        type_code_tag,
        &[],
        invoice.type_code.as_str(),
        Some("/type_code"),
    )?;

    // 3. Notes (BG-1: `#CODE#text` when subject_code is present per BR-CL-08)
    for (idx, note) in invoice.notes.iter().enumerate() {
        let note_ptr = format!("/notes/{idx}/text");
        if let Some(sc) = non_empty(&note.subject_code) {
            let formatted = format!("#{sc}#{}", note.text);
            w.text_elem("cbc:Note", &[], &formatted, Some(&note_ptr))?;
        } else {
            w.text_elem("cbc:Note", &[], &note.text, Some(&note_ptr))?;
        }
    }

    // 4. DocumentCurrencyCode (BT-5), TaxCurrencyCode (BT-6), BuyerReference (BT-10)
    w.text_elem("cbc:DocumentCurrencyCode", &[], ccy, Some("/currency_code"))?;
    if let Some(tcc) = invoice.tax_currency_code {
        w.text_elem(
            "cbc:TaxCurrencyCode",
            &[],
            tcc.as_str(),
            Some("/tax_currency_code"),
        )?;
    }
    if let Some(buyer_ref) = non_empty(&invoice.buyer_reference) {
        w.text_elem(
            "cbc:BuyerReference",
            &[],
            buyer_ref,
            Some("/buyer_reference"),
        )?;
    }

    // 5. InvoicePeriod (BG-14)
    if let Some(ref bp) = invoice.billing_period
        && (bp.start_date.is_some() || bp.end_date.is_some())
    {
        w.start("cac:InvoicePeriod", &[], Some("/billing_period"))?;
        if let Some(start) = bp.start_date {
            let s = format_date_iso(start);
            w.text_elem("cbc:StartDate", &[], &s, Some("/billing_period/start_date"))?;
        }
        if let Some(end) = bp.end_date {
            let e = format_date_iso(end);
            w.text_elem("cbc:EndDate", &[], &e, Some("/billing_period/end_date"))?;
        }
        w.end("cac:InvoicePeriod")?;
    }

    // 6. OrderReference (BT-13)
    if let Some(po) = non_empty(&invoice.purchase_order_reference) {
        w.start("cac:OrderReference", &[], Some("/purchase_order_reference"))?;
        w.text_elem("cbc:ID", &[], po, Some("/purchase_order_reference"))?;
        w.end("cac:OrderReference")?;
    }

    // 7. BillingReference (BG-3: preceding invoices)
    for (idx, prev) in invoice.preceding_invoices.iter().enumerate() {
        let prev_ptr = format!("/preceding_invoices/{idx}");
        w.start("cac:BillingReference", &[], Some(&prev_ptr))?;
        w.start("cac:InvoiceDocumentReference", &[], Some(&prev_ptr))?;
        w.text_elem("cbc:ID", &[], &prev.id, Some(&format!("{prev_ptr}/id")))?;
        if let Some(issue_date) = prev.issue_date {
            let d = format_date_iso(issue_date);
            w.text_elem(
                "cbc:IssueDate",
                &[],
                &d,
                Some(&format!("{prev_ptr}/issue_date")),
            )?;
        }
        w.end("cac:InvoiceDocumentReference")?;
        w.end("cac:BillingReference")?;
    }

    // 8. ContractDocumentReference (BT-12)
    if let Some(contract) = non_empty(&invoice.contract_reference) {
        w.start(
            "cac:ContractDocumentReference",
            &[],
            Some("/contract_reference"),
        )?;
        w.text_elem("cbc:ID", &[], contract, Some("/contract_reference"))?;
        w.end("cac:ContractDocumentReference")?;
    }

    // 9. AccountingSupplierParty (BG-4)
    w.start("cac:AccountingSupplierParty", &[], Some("/seller"))?;
    emit_party(
        &mut w,
        "/seller",
        &invoice.seller.name,
        invoice.seller.trading_name.as_ref(),
        invoice.seller.legal_registration_id.as_ref(),
        invoice.seller.electronic_address.as_ref(),
        &invoice.seller.address,
        invoice.seller.vat_id.as_ref(),
        invoice.seller.tax_registration_id.as_ref(),
        invoice.seller.contact.as_ref(),
    )?;
    w.end("cac:AccountingSupplierParty")?;

    // 10. AccountingCustomerParty (BG-7)
    w.start("cac:AccountingCustomerParty", &[], Some("/buyer"))?;
    emit_party(
        &mut w,
        "/buyer",
        &invoice.buyer.name,
        None,
        invoice.buyer.legal_registration_id.as_ref(),
        invoice.buyer.electronic_address.as_ref(),
        &invoice.buyer.address,
        invoice.buyer.vat_id.as_ref(),
        None,
        invoice.buyer.contact.as_ref(),
    )?;
    w.end("cac:AccountingCustomerParty")?;

    // 11. Delivery (BT-72)
    if let Some(delivery_date) = invoice.delivery_date {
        w.start("cac:Delivery", &[], Some("/delivery_date"))?;
        let d = format_date_iso(delivery_date);
        w.text_elem("cbc:ActualDeliveryDate", &[], &d, Some("/delivery_date"))?;
        w.end("cac:Delivery")?;
    }

    // 12. PaymentMeans (BG-16 / BG-17 + BT-9 PaymentDueDate on CreditNote)
    if let Some(ref payment) = invoice.payment
        && let Some(means) = payment.means_code
    {
        w.start("cac:PaymentMeans", &[], Some("/payment"))?;
        w.text_elem(
            "cbc:PaymentMeansCode",
            &[],
            means.as_str(),
            Some("/payment/means_code"),
        )?;
        if is_credit_note && let Some(due_date) = invoice.due_date {
            let due_iso = format_date_iso(due_date);
            w.text_elem("cbc:PaymentDueDate", &[], &due_iso, Some("/due_date"))?;
        }
        if let Some(rem) = non_empty(&payment.remittance_information) {
            w.text_elem(
                "cbc:PaymentID",
                &[],
                rem,
                Some("/payment/remittance_information"),
            )?;
        }
        if let Some(ref ct) = payment.credit_transfer {
            w.start(
                "cac:PayeeFinancialAccount",
                &[],
                Some("/payment/credit_transfer"),
            )?;
            w.text_elem(
                "cbc:ID",
                &[],
                &ct.iban,
                Some("/payment/credit_transfer/iban"),
            )?;
            if let Some(acc_name) = non_empty(&ct.account_name) {
                w.text_elem(
                    "cbc:Name",
                    &[],
                    acc_name,
                    Some("/payment/credit_transfer/account_name"),
                )?;
            }
            if let Some(bic) = non_empty(&ct.bic) {
                w.start(
                    "cac:FinancialInstitutionBranch",
                    &[],
                    Some("/payment/credit_transfer/bic"),
                )?;
                w.text_elem("cbc:ID", &[], bic, Some("/payment/credit_transfer/bic"))?;
                w.end("cac:FinancialInstitutionBranch")?;
            }
            w.end("cac:PayeeFinancialAccount")?;
        }
        w.end("cac:PaymentMeans")?;
    }

    // 13. PaymentTerms (BT-20)
    if let Some(terms) = invoice
        .payment
        .as_ref()
        .and_then(|p| non_empty(&p.terms_description))
    {
        w.start("cac:PaymentTerms", &[], Some("/payment/terms_description"))?;
        w.text_elem("cbc:Note", &[], terms, Some("/payment/terms_description"))?;
        w.end("cac:PaymentTerms")?;
    }

    // 14. Document-level AllowanceCharge (BG-20 / BG-21)
    for (idx, ac) in invoice.document_allowances_charges.iter().enumerate() {
        emit_document_allowance_charge(&mut w, idx, ac, ccy)?;
    }

    // 15. TaxTotal #1 (Document currency BT-5 with TaxSubtotal BG-23 entries)
    w.start("cac:TaxTotal", &[], Some("/totals/tax_total"))?;
    let tax_total_str = invoice.totals.tax_total.to_string();
    w.text_elem(
        "cbc:TaxAmount",
        &[("currencyID", ccy)],
        &tax_total_str,
        Some("/totals/tax_total"),
    )?;
    for (idx, tb) in invoice.tax_breakdown.iter().enumerate() {
        emit_tax_subtotal(&mut w, idx, tb, ccy)?;
    }
    w.end("cac:TaxTotal")?;

    // 16. TaxTotal #2 (Accounting currency BT-6 / BT-111 with NO TaxSubtotal per PEPPOL R053/R054)
    if let (Some(tcc), Some(acc_tax)) = (
        invoice.tax_currency_code,
        invoice.totals.tax_total_in_accounting_currency,
    ) {
        w.start(
            "cac:TaxTotal",
            &[],
            Some("/totals/tax_total_in_accounting_currency"),
        )?;
        let acc_str = acc_tax.to_string();
        w.text_elem(
            "cbc:TaxAmount",
            &[("currencyID", tcc.as_str())],
            &acc_str,
            Some("/totals/tax_total_in_accounting_currency"),
        )?;
        w.end("cac:TaxTotal")?;
    }

    // 17. LegalMonetaryTotal (BG-22)
    // Strict UBL MonetaryTotalType order: LineExtensionAmount, TaxExclusiveAmount,
    // TaxInclusiveAmount, AllowanceTotalAmount, ChargeTotalAmount, PrepaidAmount,
    // PayableRoundingAmount, PayableAmount.
    w.start("cac:LegalMonetaryTotal", &[], Some("/totals"))?;
    let line_ext = invoice.totals.line_net_total.to_string();
    w.text_elem(
        "cbc:LineExtensionAmount",
        &[("currencyID", ccy)],
        &line_ext,
        Some("/totals/line_net_total"),
    )?;
    let tax_excl = invoice.totals.tax_exclusive_amount.to_string();
    w.text_elem(
        "cbc:TaxExclusiveAmount",
        &[("currencyID", ccy)],
        &tax_excl,
        Some("/totals/tax_exclusive_amount"),
    )?;
    let tax_incl = invoice.totals.tax_inclusive_amount.to_string();
    w.text_elem(
        "cbc:TaxInclusiveAmount",
        &[("currencyID", ccy)],
        &tax_incl,
        Some("/totals/tax_inclusive_amount"),
    )?;
    if let Some(allowances) = invoice.totals.allowances_total {
        let s = allowances.to_string();
        w.text_elem(
            "cbc:AllowanceTotalAmount",
            &[("currencyID", ccy)],
            &s,
            Some("/totals/allowances_total"),
        )?;
    }
    if let Some(charges) = invoice.totals.charges_total {
        let s = charges.to_string();
        w.text_elem(
            "cbc:ChargeTotalAmount",
            &[("currencyID", ccy)],
            &s,
            Some("/totals/charges_total"),
        )?;
    }
    if let Some(prepaid) = invoice.totals.prepaid_amount {
        let s = prepaid.to_string();
        w.text_elem(
            "cbc:PrepaidAmount",
            &[("currencyID", ccy)],
            &s,
            Some("/totals/prepaid_amount"),
        )?;
    }
    if let Some(rounding) = invoice.totals.rounding_amount {
        let s = rounding.to_string();
        w.text_elem(
            "cbc:PayableRoundingAmount",
            &[("currencyID", ccy)],
            &s,
            Some("/totals/rounding_amount"),
        )?;
    }
    let payable = invoice.totals.payable_amount.to_string();
    w.text_elem(
        "cbc:PayableAmount",
        &[("currencyID", ccy)],
        &payable,
        Some("/totals/payable_amount"),
    )?;
    w.end("cac:LegalMonetaryTotal")?;

    // 18. Lines (cac:InvoiceLine or cac:CreditNoteLine)
    for (idx, line) in invoice.lines.iter().enumerate() {
        emit_line(&mut w, idx, line, ccy, is_credit_note)?;
    }

    w.end(root_tag)?;

    let (xml_bytes, source_map) = w.into_parts();
    Ok(CompiledXml {
        profile: profile.id,
        xml_bytes,
        source_map,
    })
}

#[allow(clippy::too_many_arguments)]
fn emit_party(
    w: &mut TrackedXmlWriter,
    base_ptr: &str,
    name: &str,
    trading_name: Option<&String>,
    legal_id: Option<&LegalIdentifier>,
    electronic_address: Option<&ElectronicAddress>,
    address: &PostalAddress,
    vat_id: Option<&String>,
    tax_reg_id: Option<&String>,
    contact: Option<&Contact>,
) -> Result<(), CompileError> {
    // Strict UBL PartyType order: EndpointID, PartyName, PostalAddress, PartyTaxScheme,
    // PartyLegalEntity, Contact.
    w.start("cac:Party", &[], Some(base_ptr))?;

    if let Some(eas) = electronic_address
        && !eas.value.trim().is_empty()
    {
        w.text_elem(
            "cbc:EndpointID",
            &[("schemeID", eas.scheme_id.as_str())],
            &eas.value,
            Some(&format!("{base_ptr}/electronic_address")),
        )?;
    }

    if let Some(tn) = trading_name.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        w.start(
            "cac:PartyName",
            &[],
            Some(&format!("{base_ptr}/trading_name")),
        )?;
        w.text_elem(
            "cbc:Name",
            &[],
            tn,
            Some(&format!("{base_ptr}/trading_name")),
        )?;
        w.end("cac:PartyName")?;
    }

    // PostalAddress: StreetName, AdditionalStreetName, CityName, PostalZone, CountrySubentity, Country
    let addr_ptr = format!("{base_ptr}/address");
    w.start("cac:PostalAddress", &[], Some(&addr_ptr))?;
    if let Some(line1) = non_empty(&address.line1) {
        w.text_elem(
            "cbc:StreetName",
            &[],
            line1,
            Some(&format!("{addr_ptr}/line1")),
        )?;
    }
    if let Some(line2) = non_empty(&address.line2) {
        w.text_elem(
            "cbc:AdditionalStreetName",
            &[],
            line2,
            Some(&format!("{addr_ptr}/line2")),
        )?;
    }
    if let Some(city) = non_empty(&address.city) {
        w.text_elem("cbc:CityName", &[], city, Some(&format!("{addr_ptr}/city")))?;
    }
    if let Some(postal) = non_empty(&address.postal_code) {
        w.text_elem(
            "cbc:PostalZone",
            &[],
            postal,
            Some(&format!("{addr_ptr}/postal_code")),
        )?;
    }
    if let Some(subdiv) = non_empty(&address.country_subdivision) {
        w.text_elem(
            "cbc:CountrySubentity",
            &[],
            subdiv,
            Some(&format!("{addr_ptr}/country_subdivision")),
        )?;
    }
    w.start(
        "cac:Country",
        &[],
        Some(&format!("{addr_ptr}/country_code")),
    )?;
    w.text_elem(
        "cbc:IdentificationCode",
        &[],
        address.country_code.as_str(),
        Some(&format!("{addr_ptr}/country_code")),
    )?;
    w.end("cac:Country")?;
    w.end("cac:PostalAddress")?;

    // PartyTaxScheme for VAT ID (BT-31 / BT-48)
    if let Some(vat) = vat_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let vat_ptr = format!("{base_ptr}/vat_id");
        w.start("cac:PartyTaxScheme", &[], Some(&vat_ptr))?;
        w.text_elem("cbc:CompanyID", &[], vat, Some(&vat_ptr))?;
        w.start("cac:TaxScheme", &[], None)?;
        w.text_elem("cbc:ID", &[], "VAT", None)?;
        w.end("cac:TaxScheme")?;
        w.end("cac:PartyTaxScheme")?;
    }

    // PartyTaxScheme for seller local tax registration ID (BT-32, TaxScheme != VAT)
    if let Some(tax_id) = tax_reg_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let tax_ptr = format!("{base_ptr}/tax_registration_id");
        w.start("cac:PartyTaxScheme", &[], Some(&tax_ptr))?;
        w.text_elem("cbc:CompanyID", &[], tax_id, Some(&tax_ptr))?;
        w.start("cac:TaxScheme", &[], None)?;
        w.text_elem("cbc:ID", &[], "FC", None)?;
        w.end("cac:TaxScheme")?;
        w.end("cac:PartyTaxScheme")?;
    }

    // PartyLegalEntity (BT-27/BT-44 + optional BT-30/BT-47)
    w.start("cac:PartyLegalEntity", &[], Some(base_ptr))?;
    w.text_elem(
        "cbc:RegistrationName",
        &[],
        name,
        Some(&format!("{base_ptr}/name")),
    )?;
    if let Some(legal) = legal_id {
        let legal_ptr = format!("{base_ptr}/legal_registration_id/id");
        if let Some(scheme) = legal.scheme_id {
            w.text_elem(
                "cbc:CompanyID",
                &[("schemeID", scheme.as_str())],
                &legal.id,
                Some(&legal_ptr),
            )?;
        } else {
            w.text_elem("cbc:CompanyID", &[], &legal.id, Some(&legal_ptr))?;
        }
    }
    w.end("cac:PartyLegalEntity")?;

    // Contact (BG-6 / BG-9)
    if let Some(c) = contact
        && contact_has_fields(c)
    {
        let c_ptr = format!("{base_ptr}/contact");
        w.start("cac:Contact", &[], Some(&c_ptr))?;
        if let Some(n) = non_empty(&c.name) {
            w.text_elem("cbc:Name", &[], n, Some(&format!("{c_ptr}/name")))?;
        }
        if let Some(phone) = non_empty(&c.phone) {
            w.text_elem("cbc:Telephone", &[], phone, Some(&format!("{c_ptr}/phone")))?;
        }
        if let Some(email) = non_empty(&c.email) {
            w.text_elem(
                "cbc:ElectronicMail",
                &[],
                email,
                Some(&format!("{c_ptr}/email")),
            )?;
        }
        w.end("cac:Contact")?;
    }

    w.end("cac:Party")
}

fn emit_document_allowance_charge(
    w: &mut TrackedXmlWriter,
    idx: usize,
    ac: &DocumentAllowanceCharge,
    ccy: &str,
) -> Result<(), CompileError> {
    let ac_ptr = format!("/document_allowances_charges/{idx}");
    w.start("cac:AllowanceCharge", &[], Some(&ac_ptr))?;

    w.text_elem(
        "cbc:ChargeIndicator",
        &[],
        if ac.is_charge { "true" } else { "false" },
        Some(&format!("{ac_ptr}/is_charge")),
    )?;
    if let Some(rc) = ac.reason_code {
        w.text_elem(
            "cbc:AllowanceChargeReasonCode",
            &[],
            rc.as_str(),
            Some(&format!("{ac_ptr}/reason_code")),
        )?;
    }
    if let Some(reason) = non_empty(&ac.reason) {
        w.text_elem(
            "cbc:AllowanceChargeReason",
            &[],
            reason,
            Some(&format!("{ac_ptr}/reason")),
        )?;
    }
    if let Some(pct) = ac.percentage {
        let s = pct.to_string();
        w.text_elem(
            "cbc:MultiplierFactorNumeric",
            &[],
            &s,
            Some(&format!("{ac_ptr}/percentage")),
        )?;
    }
    let amt = ac.amount.to_string();
    w.text_elem(
        "cbc:Amount",
        &[("currencyID", ccy)],
        &amt,
        Some(&format!("{ac_ptr}/amount")),
    )?;
    if let Some(base) = ac.base_amount {
        let s = base.to_string();
        w.text_elem(
            "cbc:BaseAmount",
            &[("currencyID", ccy)],
            &s,
            Some(&format!("{ac_ptr}/base_amount")),
        )?;
    }

    w.start("cac:TaxCategory", &[], Some(&ac_ptr))?;
    w.text_elem(
        "cbc:ID",
        &[],
        ac.tax_category_code.as_str(),
        Some(&format!("{ac_ptr}/tax_category_code")),
    )?;
    if let Some(rate) = ac.tax_rate_percent {
        let s = rate.to_string();
        w.text_elem(
            "cbc:Percent",
            &[],
            &s,
            Some(&format!("{ac_ptr}/tax_rate_percent")),
        )?;
    }
    w.start("cac:TaxScheme", &[], None)?;
    w.text_elem("cbc:ID", &[], "VAT", None)?;
    w.end("cac:TaxScheme")?;
    w.end("cac:TaxCategory")?;

    w.end("cac:AllowanceCharge")
}

fn emit_tax_subtotal(
    w: &mut TrackedXmlWriter,
    idx: usize,
    tb: &TaxBreakdown,
    ccy: &str,
) -> Result<(), CompileError> {
    let tb_ptr = format!("/tax_breakdown/{idx}");
    w.start("cac:TaxSubtotal", &[], Some(&tb_ptr))?;

    let taxable = tb.taxable_amount.to_string();
    w.text_elem(
        "cbc:TaxableAmount",
        &[("currencyID", ccy)],
        &taxable,
        Some(&format!("{tb_ptr}/taxable_amount")),
    )?;
    let tax = tb.tax_amount.to_string();
    w.text_elem(
        "cbc:TaxAmount",
        &[("currencyID", ccy)],
        &tax,
        Some(&format!("{tb_ptr}/tax_amount")),
    )?;

    // Strict UBL TaxCategoryType order: ID, Percent, TaxExemptionReasonCode,
    // TaxExemptionReason, TaxScheme.
    w.start("cac:TaxCategory", &[], Some(&tb_ptr))?;
    w.text_elem(
        "cbc:ID",
        &[],
        tb.category_code.as_str(),
        Some(&format!("{tb_ptr}/category_code")),
    )?;
    if let Some(rate) = tb.rate_percent {
        let s = rate.to_string();
        w.text_elem(
            "cbc:Percent",
            &[],
            &s,
            Some(&format!("{tb_ptr}/rate_percent")),
        )?;
    }
    if let Some(code) = tb.exemption_reason_code {
        w.text_elem(
            "cbc:TaxExemptionReasonCode",
            &[],
            code.as_str(),
            Some(&format!("{tb_ptr}/exemption_reason_code")),
        )?;
    }
    if let Some(reason) = non_empty(&tb.exemption_reason) {
        w.text_elem(
            "cbc:TaxExemptionReason",
            &[],
            reason,
            Some(&format!("{tb_ptr}/exemption_reason")),
        )?;
    }
    w.start("cac:TaxScheme", &[], None)?;
    w.text_elem("cbc:ID", &[], "VAT", None)?;
    w.end("cac:TaxScheme")?;
    w.end("cac:TaxCategory")?;

    w.end("cac:TaxSubtotal")
}

fn emit_line(
    w: &mut TrackedXmlWriter,
    idx: usize,
    line: &InvoiceLine,
    ccy: &str,
    is_credit_note: bool,
) -> Result<(), CompileError> {
    let line_ptr = format!("/lines/{idx}");
    let (line_tag, qty_tag) = if is_credit_note {
        ("cac:CreditNoteLine", "cbc:CreditedQuantity")
    } else {
        ("cac:InvoiceLine", "cbc:InvoicedQuantity")
    };

    w.start(line_tag, &[], Some(&line_ptr))?;
    w.text_elem("cbc:ID", &[], &line.id, Some(&format!("{line_ptr}/id")))?;

    let qty = line.quantity.to_string();
    w.text_elem(
        qty_tag,
        &[("unitCode", line.unit_code.as_str())],
        &qty,
        Some(&format!("{line_ptr}/quantity")),
    )?;

    let net = line.net_amount.to_string();
    w.text_elem(
        "cbc:LineExtensionAmount",
        &[("currencyID", ccy)],
        &net,
        Some(&format!("{line_ptr}/net_amount")),
    )?;

    for (ac_idx, ac) in line.allowances_charges.iter().enumerate() {
        emit_line_allowance_charge(w, idx, ac_idx, ac, ccy)?;
    }

    // Item (strict UBL ItemType order: Description BEFORE Name!)
    let item_ptr = format!("{line_ptr}/item");
    w.start("cac:Item", &[], Some(&item_ptr))?;
    if let Some(desc) = non_empty(&line.item.description) {
        w.text_elem(
            "cbc:Description",
            &[],
            desc,
            Some(&format!("{item_ptr}/description")),
        )?;
    }
    w.text_elem(
        "cbc:Name",
        &[],
        &line.item.name,
        Some(&format!("{item_ptr}/name")),
    )?;
    if let Some(sku) = non_empty(&line.item.seller_id) {
        w.start(
            "cac:SellersItemIdentification",
            &[],
            Some(&format!("{item_ptr}/seller_id")),
        )?;
        w.text_elem("cbc:ID", &[], sku, Some(&format!("{item_ptr}/seller_id")))?;
        w.end("cac:SellersItemIdentification")?;
    }
    if let Some(ref std_id) = line.item.standard_id {
        w.start(
            "cac:StandardItemIdentification",
            &[],
            Some(&format!("{item_ptr}/standard_id")),
        )?;
        w.text_elem(
            "cbc:ID",
            &[("schemeID", std_id.scheme_id.as_str())],
            &std_id.id,
            Some(&format!("{item_ptr}/standard_id")),
        )?;
        w.end("cac:StandardItemIdentification")?;
    }

    let tax_ptr = format!("{line_ptr}/tax");
    w.start("cac:ClassifiedTaxCategory", &[], Some(&tax_ptr))?;
    w.text_elem(
        "cbc:ID",
        &[],
        line.tax.category_code.as_str(),
        Some(&format!("{tax_ptr}/category_code")),
    )?;
    if let Some(rate) = line.tax.rate_percent {
        let s = rate.to_string();
        w.text_elem(
            "cbc:Percent",
            &[],
            &s,
            Some(&format!("{tax_ptr}/rate_percent")),
        )?;
    }
    w.start("cac:TaxScheme", &[], None)?;
    w.text_elem("cbc:ID", &[], "VAT", None)?;
    w.end("cac:TaxScheme")?;
    w.end("cac:ClassifiedTaxCategory")?;
    w.end("cac:Item")?;

    // Price (BG-29)
    let price_ptr = format!("{line_ptr}/price");
    w.start("cac:Price", &[], Some(&price_ptr))?;
    let price = line.price.net_amount.to_string();
    w.text_elem(
        "cbc:PriceAmount",
        &[("currencyID", ccy)],
        &price,
        Some(&format!("{price_ptr}/net_amount")),
    )?;
    if let Some(base_qty) = line.price.base_quantity {
        let base_str = base_qty.to_string();
        if let Some(ref base_unit) = line.price.base_quantity_unit_code {
            w.text_elem(
                "cbc:BaseQuantity",
                &[("unitCode", base_unit.as_str())],
                &base_str,
                Some(&format!("{price_ptr}/base_quantity")),
            )?;
        } else {
            w.text_elem(
                "cbc:BaseQuantity",
                &[],
                &base_str,
                Some(&format!("{price_ptr}/base_quantity")),
            )?;
        }
    }
    w.end("cac:Price")?;

    w.end(line_tag)
}

fn emit_line_allowance_charge(
    w: &mut TrackedXmlWriter,
    line_idx: usize,
    ac_idx: usize,
    ac: &LineAllowanceCharge,
    ccy: &str,
) -> Result<(), CompileError> {
    let ac_ptr = format!("/lines/{line_idx}/allowances_charges/{ac_idx}");
    w.start("cac:AllowanceCharge", &[], Some(&ac_ptr))?;

    w.text_elem(
        "cbc:ChargeIndicator",
        &[],
        if ac.is_charge { "true" } else { "false" },
        Some(&format!("{ac_ptr}/is_charge")),
    )?;
    if let Some(rc) = ac.reason_code {
        w.text_elem(
            "cbc:AllowanceChargeReasonCode",
            &[],
            rc.as_str(),
            Some(&format!("{ac_ptr}/reason_code")),
        )?;
    }
    if let Some(reason) = non_empty(&ac.reason) {
        w.text_elem(
            "cbc:AllowanceChargeReason",
            &[],
            reason,
            Some(&format!("{ac_ptr}/reason")),
        )?;
    }
    if let Some(pct) = ac.percentage {
        let s = pct.to_string();
        w.text_elem(
            "cbc:MultiplierFactorNumeric",
            &[],
            &s,
            Some(&format!("{ac_ptr}/percentage")),
        )?;
    }
    let amt = ac.amount.to_string();
    w.text_elem(
        "cbc:Amount",
        &[("currencyID", ccy)],
        &amt,
        Some(&format!("{ac_ptr}/amount")),
    )?;
    if let Some(base) = ac.base_amount {
        let s = base.to_string();
        w.text_elem(
            "cbc:BaseAmount",
            &[("currencyID", ccy)],
            &s,
            Some(&format!("{ac_ptr}/base_amount")),
        )?;
    }

    w.end("cac:AllowanceCharge")
}
