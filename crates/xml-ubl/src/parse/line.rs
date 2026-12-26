//! OASIS UBL 2.1 invoice/credit-note line parsing (`InvoiceLine` / `CreditNoteLine`, `BG-25`).

use e_invoice_schema::{
    AllowanceChargeReasonCode, IdentifierScheme, InvoiceLine, Item, ItemPrice, LineAllowanceCharge,
    LineTax, Money, ParseError, Quantity, Rate, StandardItemIdentifier, UnitCode, UnitPrice,
    VatCategoryCode,
};

use super::reader::{
    ElementStart, NS_CAC, NS_CBC, UblDocKind, UblXmlReader, optional_non_empty, parse_bool_strict,
    parse_typed, parse_vat_tax_scheme, read_single_optional_id, require_non_empty, set_singleton,
};

/// Parses a single `cac:InvoiceLine` or `cac:CreditNoteLine` (`BG-25`).
pub(crate) fn parse_line(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
    doc_kind: UblDocKind,
) -> Result<InvoiceLine, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/id",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let (expected_qty_tag, forbidden_qty_tag) = match doc_kind {
        UblDocKind::Invoice => ("InvoicedQuantity", "CreditedQuantity"),
        UblDocKind::CreditNote => ("CreditedQuantity", "InvoicedQuantity"),
    };

    let mut id: Option<String> = None;
    let mut qty_unit: Option<(Quantity, UnitCode)> = None;
    let mut net_amount: Option<Money> = None;
    let mut allowances_charges = Vec::new();
    let mut item_and_tax: Option<(Item, LineTax)> = None;
    let mut price: Option<ItemPrice> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "ID") {
            let val = require_non_empty(r.read_text(&child)?, "/lines[]/id", &child.xpath)?;
            set_singleton(&mut id, val, "/lines[]/id", &child.xpath)?;
        } else if child.is(NS_CBC, "Note") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 invoice line note `Note` (BT-127).",
            )?;
        } else if child.is(NS_CBC, expected_qty_tag) {
            let raw_unit = child
                .attrs
                .get("unitCode")
                .ok_or_else(|| ParseError::MissingField {
                    field: "/lines[]/unit_code",
                    xml_xpath: child.xpath.clone(),
                })?;
            let unit_code = parse_typed::<UnitCode>(raw_unit, "/lines[]/unit_code", &child.xpath)?;
            let raw = r.read_text(&child)?;
            let quantity = parse_typed::<Quantity>(&raw, "/lines[]/quantity", &child.xpath)?;
            set_singleton(
                &mut qty_unit,
                (quantity, unit_code),
                "/lines[]/quantity",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, forbidden_qty_tag) {
            return Err(ParseError::InvalidValue {
                field: "/lines[]/quantity",
                xml_xpath: child.xpath,
                value: child.local,
                reason: format!(
                    "mismatched line quantity element `{forbidden_qty_tag}` inside `{}`; expected `{expected_qty_tag}`",
                    elem.local
                ),
            });
        } else if child.is(NS_CBC, "LineExtensionAmount") {
            let val = r.read_doc_currency_amount::<Money>(&child, "/lines[]/net_amount")?;
            set_singleton(&mut net_amount, val, "/lines[]/net_amount", &child.xpath)?;
        } else if child.is(NS_CBC, "AccountingCost") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 line buyer accounting reference `AccountingCost` (BT-133).",
            )?;
        } else if child.is(NS_CAC, "InvoicePeriod") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 invoice line period `InvoicePeriod` (BG-26).",
            )?;
        } else if child.is(NS_CAC, "OrderLineReference") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 referenced purchase order line `OrderLineReference` (BT-132).",
            )?;
        } else if child.is(NS_CAC, "DocumentReference") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 line object identifier `DocumentReference` (BT-128).",
            )?;
        } else if child.is(NS_CAC, "AllowanceCharge") {
            allowances_charges.push(parse_line_allowance_charge(r, &child)?);
        } else if child.is(NS_CAC, "Item") {
            let parsed = parse_item(r, &child)?;
            set_singleton(&mut item_and_tax, parsed, "/lines[]/item", &child.xpath)?;
        } else if child.is(NS_CAC, "Price") {
            let parsed = parse_price(r, &child)?;
            set_singleton(&mut price, parsed, "/lines[]/price", &child.xpath)?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside `{}`.",
                    child.local, elem.local
                ),
            )?;
        }
    }

    let id = id.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/id",
        xml_xpath: elem.xpath.clone(),
    })?;
    let (quantity, unit_code) = qty_unit.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/quantity",
        xml_xpath: elem.xpath.clone(),
    })?;
    let net_amount = net_amount.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/net_amount",
        xml_xpath: elem.xpath.clone(),
    })?;
    let (item, tax) = item_and_tax.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/item",
        xml_xpath: elem.xpath.clone(),
    })?;
    let price = price.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/price",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(InvoiceLine {
        id,
        quantity,
        unit_code,
        net_amount,
        price,
        item,
        tax,
        allowances_charges,
    })
}

fn parse_line_allowance_charge(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<LineAllowanceCharge, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/allowances_charges[]/is_charge",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut is_charge: Option<bool> = None;
    let mut reason_code: Option<AllowanceChargeReasonCode> = None;
    let mut reason: Option<String> = None;
    let mut percentage: Option<Rate> = None;
    let mut amount: Option<Money> = None;
    let mut base_amount: Option<Money> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "ChargeIndicator") {
            let raw = r.read_text(&child)?;
            let flag = parse_bool_strict(
                &raw,
                "/lines[]/allowances_charges[]/is_charge",
                &child.xpath,
            )?;
            set_singleton(
                &mut is_charge,
                flag,
                "/lines[]/allowances_charges[]/is_charge",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "AllowanceChargeReasonCode") {
            let raw = r.read_text(&child)?;
            let code = parse_typed::<AllowanceChargeReasonCode>(
                &raw,
                "/lines[]/allowances_charges[]/reason_code",
                &child.xpath,
            )?;
            set_singleton(
                &mut reason_code,
                code,
                "/lines[]/allowances_charges[]/reason_code",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "AllowanceChargeReason") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(
                    &mut reason,
                    val,
                    "/lines[]/allowances_charges[]/reason",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_CBC, "MultiplierFactorNumeric") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Rate>(
                &raw,
                "/lines[]/allowances_charges[]/percentage",
                &child.xpath,
            )?;
            set_singleton(
                &mut percentage,
                val,
                "/lines[]/allowances_charges[]/percentage",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "Amount") {
            let val = r.read_doc_currency_amount::<Money>(
                &child,
                "/lines[]/allowances_charges[]/amount",
            )?;
            set_singleton(
                &mut amount,
                val,
                "/lines[]/allowances_charges[]/amount",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "BaseAmount") {
            let val = r.read_doc_currency_amount::<Money>(
                &child,
                "/lines[]/allowances_charges[]/base_amount",
            )?;
            set_singleton(
                &mut base_amount,
                val,
                "/lines[]/allowances_charges[]/base_amount",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside line AllowanceCharge.",
                    child.local
                ),
            )?;
        }
    }

    let is_charge = is_charge.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/allowances_charges[]/is_charge",
        xml_xpath: elem.xpath.clone(),
    })?;
    let amount = amount.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/allowances_charges[]/amount",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(LineAllowanceCharge {
        is_charge,
        amount,
        base_amount,
        percentage,
        reason,
        reason_code,
    })
}

fn parse_item(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<(Item, LineTax), ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/item/name",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut description: Option<String> = None;
    let mut name: Option<String> = None;
    let mut seller_id: Option<String> = None;
    let mut standard_id: Option<StandardItemIdentifier> = None;
    let mut tax: Option<LineTax> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "Description") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(
                    &mut description,
                    val,
                    "/lines[]/item/description",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_CBC, "Name") {
            let val = require_non_empty(r.read_text(&child)?, "/lines[]/item/name", &child.xpath)?;
            set_singleton(&mut name, val, "/lines[]/item/name", &child.xpath)?;
        } else if child.is(NS_CAC, "BuyersItemIdentification") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 item buyer's identifier `BuyersItemIdentification` (BT-156).",
            )?;
        } else if child.is(NS_CAC, "SellersItemIdentification") {
            if let Some(sku) = read_single_optional_id(r, &child, "/lines[]/item/seller_id")? {
                set_singleton(&mut seller_id, sku, "/lines[]/item/seller_id", &child.xpath)?;
            }
        } else if child.is(NS_CAC, "StandardItemIdentification") {
            let parsed = parse_standard_item_id(r, &child)?;
            set_singleton(
                &mut standard_id,
                parsed,
                "/lines[]/item/standard_id",
                &child.xpath,
            )?;
        } else if child.is(NS_CAC, "OriginCountry") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 item country of origin `OriginCountry` (BT-159).",
            )?;
        } else if child.is(NS_CAC, "CommodityClassification") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 item classification `CommodityClassification` (BT-158).",
            )?;
        } else if child.is(NS_CAC, "ClassifiedTaxCategory") {
            let parsed = parse_classified_tax_category(r, &child)?;
            set_singleton(&mut tax, parsed, "/lines[]/tax", &child.xpath)?;
        } else if child.is(NS_CAC, "AdditionalItemProperty") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 item attribute `AdditionalItemProperty` (BG-32).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside Item.", child.local),
            )?;
        }
    }

    let name = name.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/item/name",
        xml_xpath: elem.xpath.clone(),
    })?;
    let tax = tax.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/tax",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok((
        Item {
            name,
            description,
            seller_id,
            standard_id,
        },
        tax,
    ))
}

fn parse_standard_item_id(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<StandardItemIdentifier, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/item/standard_id/id",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut std_id: Option<StandardItemIdentifier> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "ID") {
            let raw_scheme =
                child
                    .attrs
                    .get("schemeID")
                    .ok_or_else(|| ParseError::MissingField {
                        field: "/lines[]/item/standard_id/scheme_id",
                        xml_xpath: child.xpath.clone(),
                    })?;
            let scheme_id = parse_typed::<IdentifierScheme>(
                raw_scheme,
                "/lines[]/item/standard_id/scheme_id",
                &child.xpath,
            )?;
            let id = require_non_empty(
                r.read_text(&child)?,
                "/lines[]/item/standard_id/id",
                &child.xpath,
            )?;
            set_singleton(
                &mut std_id,
                StandardItemIdentifier { id, scheme_id },
                "/lines[]/item/standard_id",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside StandardItemIdentification.",
                    child.local
                ),
            )?;
        }
    }

    std_id.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/item/standard_id/id",
        xml_xpath: elem.xpath.clone(),
    })
}

fn parse_classified_tax_category(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<LineTax, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/tax/category_code",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut category_code: Option<VatCategoryCode> = None;
    let mut rate_percent: Option<Rate> = None;
    let mut tax_scheme_seen: Option<()> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "ID") {
            let raw = r.read_text(&child)?;
            let code =
                parse_typed::<VatCategoryCode>(&raw, "/lines[]/tax/category_code", &child.xpath)?;
            set_singleton(
                &mut category_code,
                code,
                "/lines[]/tax/category_code",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "Percent") {
            let raw = r.read_text(&child)?;
            let rate = parse_typed::<Rate>(&raw, "/lines[]/tax/rate_percent", &child.xpath)?;
            set_singleton(
                &mut rate_percent,
                rate,
                "/lines[]/tax/rate_percent",
                &child.xpath,
            )?;
        } else if child.is(NS_CAC, "TaxScheme") {
            parse_vat_tax_scheme(r, &child, "/lines[]/tax/tax_scheme")?;
            set_singleton(
                &mut tax_scheme_seen,
                (),
                "/lines[]/tax/tax_scheme",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside ClassifiedTaxCategory.",
                    child.local
                ),
            )?;
        }
    }

    let category_code = category_code.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/tax/category_code",
        xml_xpath: elem.xpath.clone(),
    })?;
    tax_scheme_seen.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/tax/tax_scheme",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(LineTax {
        category_code,
        rate_percent,
    })
}

fn parse_price(r: &mut UblXmlReader<'_>, elem: &ElementStart) -> Result<ItemPrice, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/price/net_amount",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut net_amount: Option<UnitPrice> = None;
    let mut base_quantity: Option<Quantity> = None;
    let mut base_quantity_unit_code: Option<UnitCode> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "PriceAmount") {
            let val =
                r.read_doc_currency_amount::<UnitPrice>(&child, "/lines[]/price/net_amount")?;
            set_singleton(
                &mut net_amount,
                val,
                "/lines[]/price/net_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_CBC, "BaseQuantity") {
            let unit = match child.attrs.get("unitCode") {
                Some(raw_unit) => Some(parse_typed::<UnitCode>(
                    raw_unit,
                    "/lines[]/price/base_quantity_unit_code",
                    &child.xpath,
                )?),
                None => None,
            };
            let raw = r.read_text(&child)?;
            let qty = parse_typed::<Quantity>(&raw, "/lines[]/price/base_quantity", &child.xpath)?;
            set_singleton(
                &mut base_quantity,
                qty,
                "/lines[]/price/base_quantity",
                &child.xpath,
            )?;
            base_quantity_unit_code = unit;
        } else if child.is(NS_CAC, "AllowanceCharge") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 item price discount/gross price `AllowanceCharge` (BT-147/BT-148).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside Price.", child.local),
            )?;
        }
    }

    let net_amount = net_amount.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/price/net_amount",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(ItemPrice {
        net_amount,
        base_quantity,
        base_quantity_unit_code,
    })
}
