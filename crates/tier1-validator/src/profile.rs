//! Profile-specific CIUS overlay validation (`XRechnung 3.0.2` `BR-DE-*` and
//! `Peppol BIS Billing 3.0` `PEPPOL-EN16931-*`).

use e_invoice_schema::{
    DocumentTypeCode, Invoice, PaymentMeansCode, ProfileOverlay, ProfileSpec, VatCategoryCode,
};

use crate::DiagnosticSink;
use crate::iban::{
    is_valid_iban, is_valid_xrechnung_email, is_valid_xrechnung_phone, is_valid_xrechnung_skonto,
};

fn is_non_empty(opt: Option<&str>) -> bool {
    opt.is_some_and(|s| !s.trim().is_empty())
}

/// Dispatches profile-specific CIUS overlay checks based on [`ProfileSpec::overlay`].
pub(crate) fn check_profile_overlay(
    invoice: &Invoice,
    profile: &ProfileSpec,
    sink: &mut DiagnosticSink,
) {
    match profile.overlay {
        ProfileOverlay::En16931Core => {}
        ProfileOverlay::XRechnung30 => check_xrechnung_30(invoice, sink),
        ProfileOverlay::PeppolBis30 => check_peppol_bis_30(invoice, sink),
    }
}

fn check_xrechnung_30(invoice: &Invoice, sink: &mut DiagnosticSink) {
    // BR-DE-15: Buyer reference (BT-10) mandatory
    if !is_non_empty(invoice.buyer_reference.as_deref()) {
        sink.error(
            "BR-DE-15",
            "/buyer_reference",
            "XRechnung requires `buyer_reference` (BT-10, e.g., Leitweg-ID).",
        );
    }

    // BR-DE-2, BR-DE-5, BR-DE-6, BR-DE-7, BR-DE-27, BR-DE-28: Seller contact (BG-6)
    match invoice.seller.contact {
        None => {
            sink.error(
                "BR-DE-2",
                "/seller/contact",
                "XRechnung requires Seller contact (BG-6).",
            );
        }
        Some(ref contact) => {
            if !is_non_empty(contact.name.as_deref()) {
                sink.error(
                    "BR-DE-5",
                    "/seller/contact/name",
                    "XRechnung requires Seller contact point name (BT-41).",
                );
            }
            match contact.phone.as_deref().filter(|s| !s.trim().is_empty()) {
                None => {
                    sink.error(
                        "BR-DE-6",
                        "/seller/contact/phone",
                        "XRechnung requires Seller contact telephone number (BT-42).",
                    );
                }
                Some(phone) if !is_valid_xrechnung_phone(phone) => {
                    sink.warning(
                        "BR-DE-27",
                        "/seller/contact/phone",
                        "Seller contact telephone number (BT-42) should contain at least three digits.",
                    );
                }
                Some(_) => {}
            }
            match contact.email.as_deref().filter(|s| !s.trim().is_empty()) {
                None => {
                    sink.error(
                        "BR-DE-7",
                        "/seller/contact/email",
                        "XRechnung requires Seller contact email address (BT-43).",
                    );
                }
                Some(email) if !is_valid_xrechnung_email(email) => {
                    sink.warning(
                        "BR-DE-28",
                        "/seller/contact/email",
                        "Seller contact email address (BT-43) should match standard email syntax.",
                    );
                }
                Some(_) => {}
            }
        }
    }

    // BR-DE-3, BR-DE-4: Seller city (BT-37) & postal code (BT-38)
    if !is_non_empty(invoice.seller.address.city.as_deref()) {
        sink.error(
            "BR-DE-3",
            "/seller/address/city",
            "XRechnung requires Seller city (BT-37).",
        );
    }
    if !is_non_empty(invoice.seller.address.postal_code.as_deref()) {
        sink.error(
            "BR-DE-4",
            "/seller/address/postal_code",
            "XRechnung requires Seller post code (BT-38).",
        );
    }

    // BR-DE-8, BR-DE-9: Buyer city (BT-52) & postal code (BT-53)
    if !is_non_empty(invoice.buyer.address.city.as_deref()) {
        sink.error(
            "BR-DE-8",
            "/buyer/address/city",
            "XRechnung requires Buyer city (BT-52).",
        );
    }
    if !is_non_empty(invoice.buyer.address.postal_code.as_deref()) {
        sink.error(
            "BR-DE-9",
            "/buyer/address/postal_code",
            "XRechnung requires Buyer post code (BT-53).",
        );
    }

    // Embedded PEPPOL-EN16931-R010 / R020 in XRechnung 3.0.2
    if invoice
        .buyer
        .electronic_address
        .as_ref()
        .is_none_or(|e| e.value.trim().is_empty())
    {
        sink.error(
            "PEPPOL-EN16931-R010",
            "/buyer/electronic_address",
            "Buyer electronic address (BT-49) must be provided.",
        );
    }
    if invoice
        .seller
        .electronic_address
        .as_ref()
        .is_none_or(|e| e.value.trim().is_empty())
    {
        sink.error(
            "PEPPOL-EN16931-R020",
            "/seller/electronic_address",
            "Seller electronic address (BT-34) must be provided.",
        );
    }

    // BR-DE-1, BR-DE-23-a, BR-DE-19, BR-DE-18: Payment instructions (BG-16)
    match invoice.payment {
        None => {
            sink.error(
                "BR-DE-1",
                "/payment",
                "XRechnung requires Payment instructions (BG-16).",
            );
        }
        Some(ref payment) => {
            if payment.means_code.is_none() {
                sink.error(
                    "BR-DE-1",
                    "/payment/means_code",
                    "XRechnung requires Payment instructions (BG-16) with `means_code` (BT-81).",
                );
            }
            if let Some(means) = payment.means_code
                && means.is_credit_transfer()
            {
                match payment.credit_transfer {
                    None => {
                        sink.error(
                            "BR-DE-23-a",
                            "/payment/credit_transfer",
                            "XRechnung requires Credit transfer (BG-17) when payment means code is 30 or 58.",
                        );
                    }
                    Some(ref ct) => {
                        if means == PaymentMeansCode::SEPA_CREDIT_TRANSFER
                            && !ct.iban.trim().is_empty()
                            && !is_valid_iban(&ct.iban)
                        {
                            sink.warning(
                                "BR-DE-19",
                                "/payment/credit_transfer/iban",
                                format!(
                                    "Payment account identifier `{}` (BT-84) should be a valid IBAN for SEPA credit transfer (code 58).",
                                    ct.iban
                                ),
                            );
                        }
                    }
                }
            }
            if let Some(ref terms) = payment.terms_description
                && !is_valid_xrechnung_skonto(terms)
            {
                sink.error(
                    "BR-DE-18",
                    "/payment/terms_description",
                    "Payment terms (BT-20) `#SKONTO#` segment violates XRechnung BR-DE-18 syntax.",
                );
            }
        }
    }

    // BR-DE-16: Seller VAT ID or local tax registration ID required for taxable VAT categories
    let uses_taxable_category = invoice
        .lines
        .iter()
        .any(|l| l.tax.category_code != VatCategoryCode::NotSubjectToVat)
        || invoice
            .document_allowances_charges
            .iter()
            .any(|ac| ac.tax_category_code != VatCategoryCode::NotSubjectToVat);
    let has_seller_tax_id = is_non_empty(invoice.seller.vat_id.as_deref())
        || is_non_empty(invoice.seller.tax_registration_id.as_deref());
    if uses_taxable_category && !has_seller_tax_id {
        sink.error(
            "BR-DE-16",
            "/seller/vat_id",
            "XRechnung requires `seller.vat_id` (BT-31) or `seller.tax_registration_id` (BT-32) when taxable VAT categories are used.",
        );
    }

    // BR-DE-26: Corrected invoice (384) should reference preceding invoice (BG-3)
    if invoice.type_code == DocumentTypeCode::CorrectedInvoice
        && invoice.preceding_invoices.is_empty()
    {
        sink.warning(
            "BR-DE-26",
            "/preceding_invoices",
            "Corrected invoices (`type_code = 384`) should include at least one preceding invoice reference (BG-3).",
        );
    }
}

fn check_peppol_bis_30(invoice: &Invoice, sink: &mut DiagnosticSink) {
    // PEPPOL-EN16931-R003: buyer_reference OR purchase_order_reference required
    if !is_non_empty(invoice.buyer_reference.as_deref())
        && !is_non_empty(invoice.purchase_order_reference.as_deref())
    {
        sink.error(
            "PEPPOL-EN16931-R003",
            "/buyer_reference",
            "Peppol BIS Billing 3.0 requires `buyer_reference` (BT-10) or `purchase_order_reference` (BT-13).",
        );
    }

    // PEPPOL-EN16931-R010 / CL008: Buyer electronic address required with Peppol EAS scheme
    match invoice.buyer.electronic_address {
        Some(ref eas) if !eas.value.trim().is_empty() => {
            if !eas.scheme_id.is_peppol_eas() {
                sink.error(
                    "PEPPOL-EN16931-CL008",
                    "/buyer/electronic_address/scheme_id",
                    format!(
                        "Buyer electronic address scheme `{}` (BT-49-1) is not in the Peppol EAS code list (e.g., `EM` is excluded from Peppol BIS Billing 3.0).",
                        eas.scheme_id
                    ),
                );
            }
        }
        _ => {
            sink.error(
                "PEPPOL-EN16931-R010",
                "/buyer/electronic_address",
                "Buyer electronic address (BT-49) must be provided for Peppol BIS Billing 3.0.",
            );
        }
    }

    // PEPPOL-EN16931-R020 / CL008: Seller electronic address required with Peppol EAS scheme
    match invoice.seller.electronic_address {
        Some(ref eas) if !eas.value.trim().is_empty() => {
            if !eas.scheme_id.is_peppol_eas() {
                sink.error(
                    "PEPPOL-EN16931-CL008",
                    "/seller/electronic_address/scheme_id",
                    format!(
                        "Seller electronic address scheme `{}` (BT-34-1) is not in the Peppol EAS code list (e.g., `EM` is excluded from Peppol BIS Billing 3.0).",
                        eas.scheme_id
                    ),
                );
            }
        }
        _ => {
            sink.error(
                "PEPPOL-EN16931-R020",
                "/seller/electronic_address",
                "Seller electronic address (BT-34) must be provided for Peppol BIS Billing 3.0.",
            );
        }
    }
}
