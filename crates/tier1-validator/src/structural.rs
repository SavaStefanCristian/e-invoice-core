//! Structural, cardinality, code-list, date, payment, and party presence checks (`BR-*`).

use e_invoice_schema::{
    CountryCode, Invoice, PaymentMeansCode, ProfileOverlay, ProfileSpec, Severity,
};

use crate::DiagnosticSink;

/// Sorted UNCL 4451 note subject codes (`BT-21`, pinned CEN EN 16931 `1.3.16` `BR-CL-08`).
const UNCL_4451_SUBJECT_CODES: &[&str] = &[
    "AAA", "AAB", "AAC", "AAD", "AAE", "AAF", "AAG", "AAI", "AAJ", "AAK", "AAL", "AAM", "AAN",
    "AAO", "AAP", "AAQ", "AAR", "AAS", "AAT", "AAU", "AAV", "AAW", "AAX", "AAY", "AAZ", "ABA",
    "ABB", "ABC", "ABD", "ABE", "ABF", "ABG", "ABH", "ABI", "ABJ", "ABK", "ABL", "ABM", "ABN",
    "ABO", "ABP", "ABQ", "ABR", "ABS", "ABT", "ABU", "ABV", "ABW", "ABX", "ABZ", "ACA", "ACB",
    "ACC", "ACD", "ACE", "ACF", "ACG", "ACH", "ACI", "ACJ", "ACK", "ACL", "ACM", "ACN", "ACO",
    "ACP", "ACQ", "ACR", "ACS", "ACT", "ACU", "ACV", "ACW", "ACX", "ACY", "ACZ", "ADA", "ADB",
    "ADC", "ADD", "ADE", "ADF", "ADG", "ADH", "ADI", "ADJ", "ADK", "ADL", "ADM", "ADN", "ADO",
    "ADP", "ADQ", "ADR", "ADS", "ADT", "ADU", "ADV", "ADW", "ADX", "ADY", "ADZ", "AEA", "AEB",
    "AEC", "AED", "AEE", "AEF", "AEG", "AEH", "AEI", "AEJ", "AEK", "AEL", "AEM", "AEN", "AEO",
    "AEP", "AEQ", "AER", "AES", "AET", "AEU", "AEV", "AEW", "AEX", "AEY", "AEZ", "AFA", "AFB",
    "AFC", "AFD", "AFE", "AFF", "AFG", "AFH", "AFI", "AFJ", "AFK", "AFL", "AFM", "AFN", "AFO",
    "AFP", "AFQ", "AFR", "AFS", "AFT", "AFU", "AFV", "AFW", "AFX", "AFY", "AFZ", "AGA", "AGB",
    "AGC", "AGD", "AGE", "AGF", "AGG", "AGH", "AGI", "AGJ", "AGK", "AGL", "AGM", "AGN", "AGO",
    "AGP", "AGQ", "AGR", "AGS", "AGT", "AGU", "AGV", "AGW", "AGX", "AGY", "AGZ", "AHA", "AHB",
    "AHC", "AHD", "AHE", "AHF", "AHG", "AHH", "AHI", "AHJ", "AHK", "AHL", "AHM", "AHN", "AHO",
    "AHP", "AHQ", "AHR", "AHS", "AHT", "AHU", "AHV", "AHW", "AHX", "AHY", "AHZ", "AIA", "AIB",
    "AIC", "AID", "AIE", "AIF", "AIG", "AIH", "AII", "AIJ", "AIK", "AIL", "AIM", "AIN", "AIO",
    "AIP", "AIQ", "AIR", "AIS", "AIT", "AIU", "AIV", "AIW", "AIX", "AIY", "AIZ", "AJA", "AJB",
    "ALC", "ALD", "ALE", "ALF", "ALG", "ALH", "ALI", "ALJ", "ALK", "ALL", "ALM", "ALN", "ALO",
    "ALP", "ALQ", "ARR", "ARS", "AUT", "AUU", "AUV", "AUW", "AUX", "AUY", "AUZ", "AVA", "AVB",
    "AVC", "AVD", "AVE", "AVF", "BAG", "BAH", "BAI", "BAJ", "BAK", "BAL", "BAM", "BAN", "BAO",
    "BAP", "BAQ", "BAR", "BAS", "BLC", "BLD", "BLE", "BLF", "BLG", "BLH", "BLI", "BLJ", "BLK",
    "BLL", "BLM", "BLN", "BLO", "BLP", "BLQ", "BLR", "BLS", "BLT", "BLU", "BLV", "BLW", "BLX",
    "BLY", "BLZ", "BMA", "BMB", "BMC", "BMD", "BME", "CCI", "CEX", "CHG", "CIP", "CLP", "CLR",
    "COI", "CUR", "CUS", "DAR", "DCL", "DEL", "DIN", "DOC", "DUT", "EUR", "FBC", "GBL", "GEN",
    "GS7", "HAN", "HAZ", "ICN", "IIN", "IMI", "IND", "INS", "INV", "IRP", "ITR", "ITS", "LAN",
    "LIN", "LOI", "MCO", "MDH", "MKS", "ORI", "OSI", "PAC", "PAI", "PAY", "PKG", "PKT", "PMD",
    "PMT", "PRD", "PRF", "PRI", "PUR", "QIN", "QQD", "QUT", "RAH", "REG", "RET", "REV", "RQR",
    "SAF", "SIC", "SIN", "SLR", "SPA", "SPG", "SPH", "SPP", "SPT", "SRN", "SSR", "SUR", "TCA",
    "TDT", "TRA", "TRR", "TXD", "WHI", "ZZZ",
];

fn is_non_empty(s: &str) -> bool {
    !s.trim().is_empty()
}

fn is_valid_vat_id_prefix(vat_id: &str) -> bool {
    let trimmed = vat_id.trim();
    if trimmed.len() < 3 {
        return false;
    }
    let Some(prefix) = trimmed.get(..2) else {
        return false;
    };
    CountryCode::is_valid_vat_prefix(prefix)
}

/// Executes all EN 16931 structural, presence, date, payment, and code-list checks.
pub(crate) fn check_structural(
    invoice: &Invoice,
    profile: &ProfileSpec,
    sink: &mut DiagnosticSink,
) {
    // Core required strings
    if !is_non_empty(&invoice.id) {
        sink.error(
            "BR-02",
            "/id",
            "An Invoice shall have an Invoice number (BT-1).",
        );
    }
    if !is_non_empty(&invoice.seller.name) {
        sink.error(
            "BR-06",
            "/seller/name",
            "An Invoice shall contain the Seller name (BT-27).",
        );
    }
    if !is_non_empty(&invoice.buyer.name) {
        sink.error(
            "BR-07",
            "/buyer/name",
            "An Invoice shall contain the Buyer name (BT-44).",
        );
    }

    // Required collection cardinalities
    if invoice.lines.is_empty() {
        sink.error(
            "BR-16",
            "/lines",
            "An Invoice shall have at least one Invoice line (BG-25).",
        );
    }
    if invoice.tax_breakdown.is_empty() {
        sink.error(
            "BR-CO-18",
            "/tax_breakdown",
            "An Invoice shall have at least one VAT breakdown group (BG-23).",
        );
    }

    // Seller automatic identification (BR-CO-26)
    let has_seller_vat = invoice.seller.vat_id.as_deref().is_some_and(is_non_empty);
    let has_seller_legal_id = invoice
        .seller
        .legal_registration_id
        .as_ref()
        .is_some_and(|l| is_non_empty(&l.id));
    if !has_seller_vat && !has_seller_legal_id {
        sink.error(
            "BR-CO-26",
            "/seller/legal_registration_id",
            "Seller VAT identifier (BT-31) or Seller legal registration identifier (BT-30) shall be present.",
        );
    }

    // VAT ID prefixes (BR-CO-09)
    if let Some(ref vat) = invoice.seller.vat_id
        && !is_valid_vat_id_prefix(vat)
    {
        sink.error(
            "BR-CO-09",
            "/seller/vat_id",
            format!(
                "Seller VAT identifier `{vat}` (BT-31) must start with a valid ISO 3166-1 alpha-2 country code (or `EL`)."
            ),
        );
    }
    if let Some(ref vat) = invoice.buyer.vat_id
        && !is_valid_vat_id_prefix(vat)
    {
        sink.error(
            "BR-CO-09",
            "/buyer/vat_id",
            format!(
                "Buyer VAT identifier `{vat}` (BT-48) must start with a valid ISO 3166-1 alpha-2 country code (or `EL`)."
            ),
        );
    }

    // Non-empty required fields inside optional party sub-objects
    if let Some(ref legal) = invoice.seller.legal_registration_id
        && !is_non_empty(&legal.id)
    {
        sink.error(
            "PEPPOL-EN16931-R008",
            "/seller/legal_registration_id/id",
            "Seller legal registration identifier (BT-30) must not be empty when provided.",
        );
    }
    if let Some(ref legal) = invoice.buyer.legal_registration_id
        && !is_non_empty(&legal.id)
    {
        sink.error(
            "PEPPOL-EN16931-R008",
            "/buyer/legal_registration_id/id",
            "Buyer legal registration identifier (BT-47) must not be empty when provided.",
        );
    }
    if let Some(ref eas) = invoice.seller.electronic_address
        && !is_non_empty(&eas.value)
    {
        sink.error(
            "PEPPOL-EN16931-R008",
            "/seller/electronic_address/value",
            "Seller electronic address (BT-34) must not be empty when provided.",
        );
    }
    if let Some(ref eas) = invoice.buyer.electronic_address
        && !is_non_empty(&eas.value)
    {
        sink.error(
            "PEPPOL-EN16931-R008",
            "/buyer/electronic_address/value",
            "Buyer electronic address (BT-49) must not be empty when provided.",
        );
    }

    // Billing period (BG-14: BR-CO-19 & BR-29)
    if let Some(ref bp) = invoice.billing_period {
        if bp.start_date.is_none() && bp.end_date.is_none() {
            sink.error(
                "BR-CO-19",
                "/billing_period",
                "If Invoicing period (BG-14) is provided, start_date (BT-73) or end_date (BT-74) shall be filled.",
            );
        }
        if let (Some(start), Some(end)) = (bp.start_date, bp.end_date)
            && end < start
        {
            sink.error(
                "BR-29",
                "/billing_period/end_date",
                format!(
                    "Invoicing period end date `{end}` (BT-74) must be on or after start date `{start}` (BT-73)."
                ),
            );
        }
    }

    // Preceding invoices (BG-3: BR-55)
    for (idx, prev) in invoice.preceding_invoices.iter().enumerate() {
        if !is_non_empty(&prev.id) {
            sink.error(
                "BR-55",
                format!("/preceding_invoices/{idx}/id"),
                "Each Preceding Invoice reference (BG-3) shall contain a non-empty identifier (BT-25).",
            );
        }
    }

    // Notes (BG-1: non-empty text, UNCL 4451 subject code BR-CL-08)
    for (idx, note) in invoice.notes.iter().enumerate() {
        if !is_non_empty(&note.text) {
            sink.error(
                "PEPPOL-EN16931-R008",
                format!("/notes/{idx}/text"),
                "Invoice note text (BT-22) must not be empty.",
            );
        }
        if let Some(ref code) = note.subject_code {
            let trimmed = code.trim();
            if UNCL_4451_SUBJECT_CODES.binary_search(&trimmed).is_err() {
                sink.error(
                    "BR-CL-08",
                    format!("/notes/{idx}/subject_code"),
                    format!(
                        "Invoice note subject code `{code}` (BT-21) is not a valid UNCL 4451 code."
                    ),
                );
            }
        }
    }

    // Payment due date or payment terms when payable_amount > 0 (BR-CO-25)
    let has_payment_terms = invoice
        .payment
        .as_ref()
        .and_then(|p| p.terms_description.as_deref())
        .is_some_and(is_non_empty);
    if invoice.totals.payable_amount.is_positive()
        && invoice.due_date.is_none()
        && !has_payment_terms
    {
        sink.error(
            "BR-CO-25",
            "/due_date",
            "When Amount due for payment (BT-115) is positive, either Payment due date (BT-9) or Payment terms (BT-20) shall be present.",
        );
    }

    // Payment instruction invariants (BR-49, BR-50, BR-61)
    if let Some(ref payment) = invoice.payment {
        if (payment.credit_transfer.is_some() || payment.remittance_information.is_some())
            && payment.means_code.is_none()
        {
            sink.error(
                "BR-49",
                "/payment/means_code",
                "Payment instruction (BG-16) shall specify Payment means type code (BT-81).",
            );
        }
        if let Some(ref ct) = payment.credit_transfer
            && !is_non_empty(&ct.iban)
        {
            sink.error(
                "BR-50",
                "/payment/credit_transfer/iban",
                "Payment account identifier / IBAN (BT-84) shall not be empty when Credit transfer (BG-17) is provided.",
            );
        }
        if payment
            .means_code
            .is_some_and(PaymentMeansCode::is_credit_transfer)
            && payment
                .credit_transfer
                .as_ref()
                .is_none_or(|ct| !is_non_empty(&ct.iban))
        {
            sink.error(
                "BR-61",
                "/payment/credit_transfer/iban",
                "Payment account identifier / IBAN (BT-84) shall be present for credit transfer payment means (30 or 58).",
            );
        }
    }

    // Dual currency invariants (BR-53, PEPPOL-EN16931-R005, R054, R055)
    if let Some(tax_ccy) = invoice.tax_currency_code {
        if tax_ccy == invoice.currency_code {
            sink.error(
                "PEPPOL-EN16931-R005",
                "/tax_currency_code",
                format!(
                    "VAT accounting currency code `{tax_ccy}` (BT-6) must differ from invoice currency code `{}` (BT-5).",
                    invoice.currency_code
                ),
            );
        }
        match invoice.totals.tax_total_in_accounting_currency {
            None => {
                sink.error(
                    "BR-53",
                    "/totals/tax_total_in_accounting_currency",
                    "Invoice total VAT amount in accounting currency (BT-111) shall be provided when VAT accounting currency code (BT-6) is present.",
                );
            }
            Some(acc_tax) => {
                let doc_tax = invoice.totals.tax_total;
                let same_sign = (acc_tax.as_decimal().is_sign_negative()
                    && doc_tax.as_decimal().is_sign_negative())
                    || (!acc_tax.is_negative() && !doc_tax.is_negative());
                if !same_sign {
                    sink.error(
                        "PEPPOL-EN16931-R055",
                        "/totals/tax_total_in_accounting_currency",
                        "Invoice total VAT amount (BT-110) and accounting-currency VAT amount (BT-111) must have the same sign.",
                    );
                }
            }
        }
    } else if invoice.totals.tax_total_in_accounting_currency.is_some() {
        sink.error(
            "PEPPOL-EN16931-R054",
            "/totals/tax_total_in_accounting_currency",
            "Invoice total VAT amount in accounting currency (BT-111) must only be provided when VAT accounting currency code (BT-6) is set.",
        );
    }

    // Document-level allowances & charges (BR-33, BR-38, BR-CL-19, BR-CL-20)
    for (idx, ac) in invoice.document_allowances_charges.iter().enumerate() {
        let base_ptr = format!("/document_allowances_charges/{idx}");
        let has_reason = ac.reason.as_deref().is_some_and(is_non_empty);
        if !has_reason && ac.reason_code.is_none() {
            let rule_id = if ac.is_charge { "BR-38" } else { "BR-33" };
            sink.error(
                rule_id,
                format!("{base_ptr}/reason"),
                "Each document-level allowance/charge must provide a reason text or reason code.",
            );
        }
        if let Some(code) = ac.reason_code {
            if !ac.is_charge && !code.is_allowance_code() {
                sink.error(
                    "BR-CL-19",
                    format!("{base_ptr}/reason_code"),
                    format!("Allowance reason code `{code}` (BT-98) must belong to UNTDID 5189."),
                );
            } else if ac.is_charge && !code.is_charge_code() {
                sink.error(
                    "BR-CL-20",
                    format!("{base_ptr}/reason_code"),
                    format!("Charge reason code `{code}` (BT-105) must belong to UNTDID 7161."),
                );
            }
        }
    }

    // Line-level structural checks (BR-21, BR-25, BR-27, BR-42, BR-44, BR-CL-19/20/23, R121, R130)
    let unit_severity = match profile.overlay {
        ProfileOverlay::XRechnung30 => Severity::Warning,
        ProfileOverlay::En16931Core | ProfileOverlay::PeppolBis30 => Severity::Error,
    };

    for (idx, line) in invoice.lines.iter().enumerate() {
        let line_ptr = format!("/lines/{idx}");
        if !is_non_empty(&line.id) {
            sink.error(
                "BR-21",
                format!("{line_ptr}/id"),
                "Each Invoice line (BG-25) shall have an Invoice line identifier (BT-126).",
            );
        }
        if !is_non_empty(&line.item.name) {
            sink.error(
                "BR-25",
                format!("{line_ptr}/item/name"),
                "Each Invoice line (BG-25) shall contain an Item name (BT-153).",
            );
        }
        if let Some(ref std_id) = line.item.standard_id
            && !is_non_empty(&std_id.id)
        {
            sink.error(
                "PEPPOL-EN16931-R008",
                format!("{line_ptr}/item/standard_id/id"),
                "Item standard identifier (BT-157) must not be empty when provided.",
            );
        }
        if line.price.net_amount.is_negative() {
            sink.error(
                "BR-27",
                format!("{line_ptr}/price/net_amount"),
                format!(
                    "Item net price `{}` (BT-146) shall not be negative.",
                    line.price.net_amount
                ),
            );
        }
        if let Some(base_qty) = line.price.base_quantity
            && !base_qty.is_positive()
        {
            sink.error(
                "PEPPOL-EN16931-R121",
                format!("{line_ptr}/price/base_quantity"),
                format!(
                    "Item price base quantity `{base_qty}` (BT-149) must be greater than zero."
                ),
            );
        }
        if let Some(ref base_unit) = line.price.base_quantity_unit_code {
            if base_unit != &line.unit_code {
                sink.error(
                    "PEPPOL-EN16931-R130",
                    format!("{line_ptr}/price/base_quantity_unit_code"),
                    format!(
                        "Price base quantity unit code `{base_unit}` (BT-150) must match invoiced quantity unit code `{}` (BT-130).",
                        line.unit_code
                    ),
                );
            }
            if !base_unit.is_standard_en16931_unit() {
                sink.push(
                    "BR-CL-23",
                    unit_severity,
                    format!("{line_ptr}/price/base_quantity_unit_code"),
                    format!(
                        "Price base quantity unit code `{base_unit}` (BT-150) is not in the standard EN 16931 UNECE Rec 20/21 subset."
                    ),
                );
            }
        }
        if !line.unit_code.is_standard_en16931_unit() {
            sink.push(
                "BR-CL-23",
                unit_severity,
                format!("{line_ptr}/unit_code"),
                format!(
                    "Invoiced quantity unit code `{}` (BT-130) is not in the standard EN 16931 UNECE Rec 20/21 subset.",
                    line.unit_code
                ),
            );
        }

        for (ac_idx, ac) in line.allowances_charges.iter().enumerate() {
            let ac_ptr = format!("{line_ptr}/allowances_charges/{ac_idx}");
            let has_reason = ac.reason.as_deref().is_some_and(is_non_empty);
            if !has_reason && ac.reason_code.is_none() {
                let rule_id = if ac.is_charge { "BR-44" } else { "BR-42" };
                sink.error(
                    rule_id,
                    format!("{ac_ptr}/reason"),
                    "Each line-level allowance/charge must provide a reason text or reason code.",
                );
            }
            if let Some(code) = ac.reason_code {
                if !ac.is_charge && !code.is_allowance_code() {
                    sink.error(
                        "BR-CL-19",
                        format!("{ac_ptr}/reason_code"),
                        format!("Line allowance reason code `{code}` (BT-140) must belong to UNTDID 5189."),
                    );
                } else if ac.is_charge && !code.is_charge_code() {
                    sink.error(
                        "BR-CL-20",
                        format!("{ac_ptr}/reason_code"),
                        format!(
                            "Line charge reason code `{code}` (BT-145) must belong to UNTDID 7161."
                        ),
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::UNCL_4451_SUBJECT_CODES;

    #[test]
    fn uncl_4451_table_is_strictly_sorted_and_unique() {
        for pair in UNCL_4451_SUBJECT_CODES.windows(2) {
            assert!(
                pair[0] < pair[1],
                "UNCL_4451_SUBJECT_CODES unsorted at `{}` >= `{}`",
                pair[0],
                pair[1]
            );
        }
    }
}
