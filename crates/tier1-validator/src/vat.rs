//! Explicit EN 16931 VAT category invariant checks (`BR-S-*`, `BR-Z-*`, `BR-E-*`,
//! `BR-AE-*`, `BR-IC-*`, `BR-G-*`, `BR-O-*`, `BR-48`).
//!
//! Enforces strict validation with zero silent VAT auto-resolution or mutation.

use e_invoice_schema::{CountryCode, Invoice, ProfileOverlay, ProfileSpec, Rate, VatCategoryCode};

use crate::DiagnosticSink;

fn is_non_empty(opt: Option<&str>) -> bool {
    opt.is_some_and(|s| !s.trim().is_empty())
}

/// Validates all VAT category rate, exemption, VAT-ID, and Category `O` exclusivity rules.
pub(crate) fn check_vat_categories(
    invoice: &Invoice,
    profile: &ProfileSpec,
    sink: &mut DiagnosticSink,
) {
    let has_seller_vat = is_non_empty(invoice.seller.vat_id.as_deref());
    let has_seller_tax = is_non_empty(invoice.seller.tax_registration_id.as_deref());
    let has_buyer_vat = is_non_empty(invoice.buyer.vat_id.as_deref());
    let is_german_domestic = invoice.seller.address.country_code == CountryCode::DE
        && invoice.buyer.address.country_code == CountryCode::DE;
    let require_bg23_rate_for_o = profile.overlay == ProfileOverlay::XRechnung30
        || (profile.overlay == ProfileOverlay::PeppolBis30 && is_german_domestic);

    let mut has_category_o = false;
    let mut has_non_o_line = false;
    let mut has_non_o_doc_allowance = false;
    let mut has_non_o_doc_charge = false;
    let mut has_non_o_breakdown = false;

    // 1. Line-level VAT category & rate checks (BT-151 / BT-152)
    for (idx, line) in invoice.lines.iter().enumerate() {
        let cat = line.tax.category_code;
        let rate = line.tax.rate_percent;
        let rate_ptr = format!("/lines/{idx}/tax/rate_percent");

        if cat == VatCategoryCode::NotSubjectToVat {
            has_category_o = true;
        } else {
            has_non_o_line = true;
        }

        check_item_level_rate(cat, rate, Level::Line, &rate_ptr, sink);
        check_party_tax_ids_for_category(
            cat,
            Level::Line,
            has_seller_vat,
            has_seller_tax,
            has_buyer_vat,
            sink,
        );
    }

    // 2. Document-level allowance/charge VAT category & rate checks (BT-95/96, BT-102/103)
    for (idx, ac) in invoice.document_allowances_charges.iter().enumerate() {
        let cat = ac.tax_category_code;
        let rate = ac.tax_rate_percent;
        let level = if ac.is_charge {
            Level::DocCharge
        } else {
            Level::DocAllowance
        };
        let rate_ptr = format!("/document_allowances_charges/{idx}/tax_rate_percent");

        if cat == VatCategoryCode::NotSubjectToVat {
            has_category_o = true;
        } else if ac.is_charge {
            has_non_o_doc_charge = true;
        } else {
            has_non_o_doc_allowance = true;
        }

        check_item_level_rate(cat, rate, level, &rate_ptr, sink);
        check_party_tax_ids_for_category(
            cat,
            level,
            has_seller_vat,
            has_seller_tax,
            has_buyer_vat,
            sink,
        );
    }

    // 3. VAT breakdown (BG-23) checks (BT-118, BT-119, BT-117, BT-120/121)
    for (idx, tb) in invoice.tax_breakdown.iter().enumerate() {
        let cat = tb.category_code;
        let rate = tb.rate_percent;
        let tb_ptr = format!("/tax_breakdown/{idx}");

        if cat == VatCategoryCode::NotSubjectToVat {
            has_category_o = true;
        } else {
            has_non_o_breakdown = true;
        }

        // BG-23 rate presence & value (BR-48, BR-DE-14 / DE-R-014, category-specific checks)
        if !cat.is_breakdown_rate_allowed(rate, require_bg23_rate_for_o) {
            if cat == VatCategoryCode::NotSubjectToVat && require_bg23_rate_for_o && rate.is_none()
            {
                let (rule_id, msg) = if profile.overlay == ProfileOverlay::PeppolBis30 {
                    (
                        "DE-R-014",
                        "Peppol BIS Billing 3.0 requires VAT category rate (BT-119) on every VAT breakdown (BG-23) when both seller and buyer are located in Germany (e.g., `\"0.00\"` for Category `O`).",
                    )
                } else {
                    (
                        "BR-DE-14",
                        "XRechnung requires VAT category rate (BT-119) on every VAT breakdown (BG-23), including `\"0.00\"` for Category `O`.",
                    )
                };
                sink.error(rule_id, format!("{tb_ptr}/rate_percent"), msg);
            } else if rate.is_none() {
                sink.error(
                    "BR-48",
                    format!("{tb_ptr}/rate_percent"),
                    format!(
                        "VAT breakdown (BG-23) with category `{cat}` must specify VAT category rate (BT-119)."
                    ),
                );
            } else {
                let rule_id = match cat {
                    VatCategoryCode::StandardRate => "BR-S-05",
                    VatCategoryCode::ZeroRated => "BR-Z-05",
                    VatCategoryCode::Exempt => "BR-E-05",
                    VatCategoryCode::ReverseCharge => "BR-AE-05",
                    VatCategoryCode::IntraCommunitySupply => "BR-IC-05",
                    VatCategoryCode::ExportOutsideEu => "BR-G-05",
                    VatCategoryCode::NotSubjectToVat => "BR-O-05",
                };
                sink.error(
                    rule_id,
                    format!("{tb_ptr}/rate_percent"),
                    format!(
                        "Invalid VAT breakdown rate `{}` (BT-119) for VAT category `{cat}`.",
                        rate.map_or_else(|| "null".to_owned(), |r| r.to_string())
                    ),
                );
            }
        }

        // Zero tax amount invariant for non-standard categories (BR-Z/E/AE/IC/G/O-09)
        if cat != VatCategoryCode::StandardRate && !tb.tax_amount.is_zero() {
            let rule_id = match cat {
                VatCategoryCode::ZeroRated => "BR-Z-09",
                VatCategoryCode::Exempt => "BR-E-09",
                VatCategoryCode::ReverseCharge => "BR-AE-09",
                VatCategoryCode::IntraCommunitySupply => "BR-IC-09",
                VatCategoryCode::ExportOutsideEu => "BR-G-09",
                VatCategoryCode::NotSubjectToVat => "BR-O-09",
                VatCategoryCode::StandardRate => "BR-S-09",
            };
            sink.error(
                rule_id,
                format!("{tb_ptr}/tax_amount"),
                format!(
                    "VAT breakdown tax amount `{}` (BT-117) for category `{cat}` shall equal `0.00`.",
                    tb.tax_amount
                ),
            );
        }

        // Exemption reason / code invariants (BR-S/Z/E/AE/IC/G/O-10)
        let has_exemption_reason = is_non_empty(tb.exemption_reason.as_deref());
        let has_exemption_code = tb.exemption_reason_code.is_some();

        if cat.forbids_exemption_reason() && (has_exemption_reason || has_exemption_code) {
            let rule_id = match cat {
                VatCategoryCode::StandardRate => "BR-S-10",
                VatCategoryCode::ZeroRated => "BR-Z-10",
                _ => "BR-S-10",
            };
            let ptr = if has_exemption_reason {
                format!("{tb_ptr}/exemption_reason")
            } else {
                format!("{tb_ptr}/exemption_reason_code")
            };
            sink.error(
                rule_id,
                ptr,
                format!(
                    "VAT breakdown (BG-23) with category `{cat}` shall not contain a VAT exemption reason or reason code."
                ),
            );
        }

        if cat.requires_exemption_reason() && !has_exemption_reason && !has_exemption_code {
            let rule_id = match cat {
                VatCategoryCode::Exempt => "BR-E-10",
                VatCategoryCode::ReverseCharge => "BR-AE-10",
                VatCategoryCode::IntraCommunitySupply => "BR-IC-10",
                VatCategoryCode::ExportOutsideEu => "BR-G-10",
                VatCategoryCode::NotSubjectToVat => "BR-O-10",
                _ => "BR-E-10",
            };
            sink.error(
                rule_id,
                format!("{tb_ptr}/exemption_reason"),
                format!(
                    "VAT breakdown (BG-23) with category `{cat}` shall specify a VAT exemption reason (BT-120) or exemption reason code (BT-121)."
                ),
            );
        }
    }

    // 4. Category `O` exclusivity across entire invoice (BR-O-11..BR-O-14)
    if has_category_o {
        if has_non_o_breakdown {
            sink.error(
                "BR-O-11",
                "/tax_breakdown",
                "An Invoice containing Category `O` (Not subject to VAT) shall not contain other VAT breakdown categories.",
            );
        }
        if has_non_o_line {
            sink.error(
                "BR-O-12",
                "/lines",
                "An Invoice containing Category `O` (Not subject to VAT) shall not contain lines with other VAT categories.",
            );
        }
        if has_non_o_doc_allowance {
            sink.error(
                "BR-O-13",
                "/document_allowances_charges",
                "An Invoice containing Category `O` (Not subject to VAT) shall not contain document allowances with other VAT categories.",
            );
        }
        if has_non_o_doc_charge {
            sink.error(
                "BR-O-14",
                "/document_allowances_charges",
                "An Invoice containing Category `O` (Not subject to VAT) shall not contain document charges with other VAT categories.",
            );
        }
    }
}

#[derive(Clone, Copy)]
enum Level {
    Line,
    DocAllowance,
    DocCharge,
}

fn check_item_level_rate(
    cat: VatCategoryCode,
    rate: Option<Rate>,
    level: Level,
    rate_ptr: &str,
    sink: &mut DiagnosticSink,
) {
    if cat.is_rate_allowed(rate) {
        return;
    }

    let rule_id = match (cat, level) {
        (VatCategoryCode::StandardRate, Level::Line) => "BR-S-05",
        (VatCategoryCode::StandardRate, Level::DocAllowance) => "BR-S-06",
        (VatCategoryCode::StandardRate, Level::DocCharge) => "BR-S-07",
        (VatCategoryCode::ZeroRated, Level::Line) => "BR-Z-05",
        (VatCategoryCode::ZeroRated, Level::DocAllowance) => "BR-Z-06",
        (VatCategoryCode::ZeroRated, Level::DocCharge) => "BR-Z-07",
        (VatCategoryCode::Exempt, Level::Line) => "BR-E-05",
        (VatCategoryCode::Exempt, Level::DocAllowance) => "BR-E-06",
        (VatCategoryCode::Exempt, Level::DocCharge) => "BR-E-07",
        (VatCategoryCode::ReverseCharge, Level::Line) => "BR-AE-05",
        (VatCategoryCode::ReverseCharge, Level::DocAllowance) => "BR-AE-06",
        (VatCategoryCode::ReverseCharge, Level::DocCharge) => "BR-AE-07",
        (VatCategoryCode::IntraCommunitySupply, Level::Line) => "BR-IC-05",
        (VatCategoryCode::IntraCommunitySupply, Level::DocAllowance) => "BR-IC-06",
        (VatCategoryCode::IntraCommunitySupply, Level::DocCharge) => "BR-IC-07",
        (VatCategoryCode::ExportOutsideEu, Level::Line) => "BR-G-05",
        (VatCategoryCode::ExportOutsideEu, Level::DocAllowance) => "BR-G-06",
        (VatCategoryCode::ExportOutsideEu, Level::DocCharge) => "BR-G-07",
        (VatCategoryCode::NotSubjectToVat, Level::Line) => "BR-O-05",
        (VatCategoryCode::NotSubjectToVat, Level::DocAllowance) => "BR-O-06",
        (VatCategoryCode::NotSubjectToVat, Level::DocCharge) => "BR-O-07",
    };

    let msg = match cat {
        VatCategoryCode::StandardRate => {
            "Standard-rated (`S`) items must specify a strictly positive VAT rate (> 0)."
        }
        VatCategoryCode::NotSubjectToVat => {
            "Not-subject-to-VAT (`O`) items shall not specify a VAT rate (`rate_percent` must be `null`)."
        }
        _ => {
            "Zero-rated / exempt / reverse-charge / intra-EU / export items must specify VAT rate `0`."
        }
    };

    sink.error(rule_id, rate_ptr, msg);
}

fn check_party_tax_ids_for_category(
    cat: VatCategoryCode,
    level: Level,
    has_seller_vat: bool,
    has_seller_tax: bool,
    has_buyer_vat: bool,
    sink: &mut DiagnosticSink,
) {
    let suffix = match level {
        Level::Line => 2,
        Level::DocAllowance => 3,
        Level::DocCharge => 4,
    };

    match cat {
        VatCategoryCode::StandardRate | VatCategoryCode::ZeroRated | VatCategoryCode::Exempt => {
            if !has_seller_vat && !has_seller_tax {
                let rule_id = match (cat, suffix) {
                    (VatCategoryCode::StandardRate, 2) => "BR-S-02",
                    (VatCategoryCode::StandardRate, 3) => "BR-S-03",
                    (VatCategoryCode::StandardRate, _) => "BR-S-04",
                    (VatCategoryCode::ZeroRated, 2) => "BR-Z-02",
                    (VatCategoryCode::ZeroRated, 3) => "BR-Z-03",
                    (VatCategoryCode::ZeroRated, _) => "BR-Z-04",
                    (VatCategoryCode::Exempt, 2) => "BR-E-02",
                    (VatCategoryCode::Exempt, 3) => "BR-E-03",
                    _ => "BR-E-04",
                };
                sink.error_once(
                    rule_id,
                    "/seller/vat_id",
                    format!(
                        "Invoices containing VAT category `{cat}` must provide `seller.vat_id` (BT-31) or `seller.tax_registration_id` (BT-32)."
                    ),
                );
            }
        }
        VatCategoryCode::ReverseCharge => {
            let rule_id = match suffix {
                2 => "BR-AE-02",
                3 => "BR-AE-03",
                _ => "BR-AE-04",
            };
            if !has_seller_vat {
                sink.error_once(
                    rule_id,
                    "/seller/vat_id",
                    "Reverse-charge (`AE`) invoices require `seller.vat_id` (BT-31).",
                );
            }
            if !has_buyer_vat {
                sink.error_once(
                    rule_id,
                    "/buyer/vat_id",
                    "Reverse-charge (`AE`) invoices require `buyer.vat_id` (BT-48).",
                );
            }
        }
        VatCategoryCode::IntraCommunitySupply => {
            let rule_id = match suffix {
                2 => "BR-IC-02",
                3 => "BR-IC-03",
                _ => "BR-IC-04",
            };
            if !has_seller_vat {
                sink.error_once(
                    rule_id,
                    "/seller/vat_id",
                    "Intra-EU supply (`K`) invoices require `seller.vat_id` (BT-31).",
                );
            }
            if !has_buyer_vat {
                sink.error_once(
                    rule_id,
                    "/buyer/vat_id",
                    "Intra-EU supply (`K`) invoices require `buyer.vat_id` (BT-48).",
                );
            }
        }
        VatCategoryCode::ExportOutsideEu => {
            let rule_id = match suffix {
                2 => "BR-G-02",
                3 => "BR-G-03",
                _ => "BR-G-04",
            };
            if !has_seller_vat {
                sink.error_once(
                    rule_id,
                    "/seller/vat_id",
                    "Export (`G`) invoices require `seller.vat_id` (BT-31).",
                );
            }
        }
        VatCategoryCode::NotSubjectToVat => {
            let rule_id = match suffix {
                2 => "BR-O-02",
                3 => "BR-O-03",
                _ => "BR-O-04",
            };
            if has_seller_vat {
                sink.error_once(
                    rule_id,
                    "/seller/vat_id",
                    "Category `O` (Not subject to VAT) invoices shall not contain `seller.vat_id` (BT-31).",
                );
            }
            if has_buyer_vat {
                sink.error_once(
                    rule_id,
                    "/buyer/vat_id",
                    "Category `O` (Not subject to VAT) invoices shall not contain `buyer.vat_id` (BT-48).",
                );
            }
        }
    }
}
