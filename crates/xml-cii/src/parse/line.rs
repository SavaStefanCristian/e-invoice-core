//! UN/CEFACT CII D16B invoice line item parsing (`IncludedSupplyChainTradeLineItem`, `BG-25`).

use e_invoice_schema::{
    AllowanceChargeReasonCode, IdentifierScheme, InvoiceLine, Item, ItemPrice, LineAllowanceCharge,
    LineTax, Money, ParseError, Quantity, Rate, StandardItemIdentifier, UnitCode, UnitPrice,
    VatCategoryCode,
};

use super::reader::{
    CiiXmlReader, ElementStart, NS_RAM, optional_non_empty, parse_charge_indicator, parse_typed,
    require_non_empty, set_singleton, validate_vat_type_code,
};

/// Parses a single `ram:IncludedSupplyChainTradeLineItem` (`BG-25`).
pub(crate) fn parse_line_item(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<InvoiceLine, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/id",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut line_id: Option<String> = None;
    let mut item: Option<Item> = None;
    let mut price: Option<ItemPrice> = None;
    let mut delivery: Option<(Quantity, UnitCode)> = None;
    let mut settlement: Option<LineSettlement> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "AssociatedDocumentLineDocument") {
            let id = parse_line_document(r, &child)?;
            set_singleton(&mut line_id, id, "/lines[]/id", &child.xpath)?;
        } else if child.is(NS_RAM, "SpecifiedTradeProduct") {
            let parsed = parse_trade_product(r, &child)?;
            set_singleton(&mut item, parsed, "/lines[]/item", &child.xpath)?;
        } else if child.is(NS_RAM, "SpecifiedLineTradeAgreement") {
            let parsed = parse_line_agreement(r, &child)?;
            set_singleton(&mut price, parsed, "/lines[]/price", &child.xpath)?;
        } else if child.is(NS_RAM, "SpecifiedLineTradeDelivery") {
            let parsed = parse_line_delivery(r, &child)?;
            set_singleton(&mut delivery, parsed, "/lines[]/quantity", &child.xpath)?;
        } else if child.is(NS_RAM, "SpecifiedLineTradeSettlement") {
            let parsed = parse_line_settlement(r, &child)?;
            set_singleton(&mut settlement, parsed, "/lines[]/net_amount", &child.xpath)?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside IncludedSupplyChainTradeLineItem.",
                    child.local
                ),
            )?;
        }
    }

    let id = line_id.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/id",
        xml_xpath: elem.xpath.clone(),
    })?;
    let item = item.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/item",
        xml_xpath: elem.xpath.clone(),
    })?;
    let price = price.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/price",
        xml_xpath: elem.xpath.clone(),
    })?;
    let (quantity, unit_code) = delivery.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/quantity",
        xml_xpath: elem.xpath.clone(),
    })?;
    let settlement = settlement.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/net_amount",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(InvoiceLine {
        id,
        quantity,
        unit_code,
        net_amount: settlement.net_amount,
        price,
        item,
        tax: settlement.tax,
        allowances_charges: settlement.allowances_charges,
    })
}

fn parse_line_document(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<String, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/id",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut line_id: Option<String> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "LineID") {
            let id = require_non_empty(r.read_text(&child)?, "/lines[]/id", &child.xpath)?;
            set_singleton(&mut line_id, id, "/lines[]/id", &child.xpath)?;
        } else if child.is(NS_RAM, "IncludedNote") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 invoice line note `IncludedNote` (BT-127).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside AssociatedDocumentLineDocument.",
                    child.local
                ),
            )?;
        }
    }

    line_id.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/id",
        xml_xpath: elem.xpath.clone(),
    })
}

fn parse_trade_product(r: &mut CiiXmlReader<'_>, elem: &ElementStart) -> Result<Item, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/item/name",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut name: Option<String> = None;
    let mut description: Option<String> = None;
    let mut seller_id: Option<String> = None;
    let mut standard_id: Option<StandardItemIdentifier> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "GlobalID") {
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
                &mut standard_id,
                StandardItemIdentifier { id, scheme_id },
                "/lines[]/item/standard_id",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "SellerAssignedID") {
            if let Some(sku) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut seller_id, sku, "/lines[]/item/seller_id", &child.xpath)?;
            }
        } else if child.is(NS_RAM, "BuyerAssignedID") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 item buyer's identifier `BuyerAssignedID` (BT-156).",
            )?;
        } else if child.is(NS_RAM, "Name") {
            let val = require_non_empty(r.read_text(&child)?, "/lines[]/item/name", &child.xpath)?;
            set_singleton(&mut name, val, "/lines[]/item/name", &child.xpath)?;
        } else if child.is(NS_RAM, "Description") {
            if let Some(desc) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(
                    &mut description,
                    desc,
                    "/lines[]/item/description",
                    &child.xpath,
                )?;
            }
        } else if child.is(NS_RAM, "ApplicableProductCharacteristic") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 item attribute `ApplicableProductCharacteristic` (BG-32).",
            )?;
        } else if child.is(NS_RAM, "DesignatedProductClassification") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 item classification `DesignatedProductClassification` (BT-158).",
            )?;
        } else if child.is(NS_RAM, "OriginTradeCountry") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 item country of origin `OriginTradeCountry` (BT-159).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside SpecifiedTradeProduct.",
                    child.local
                ),
            )?;
        }
    }

    let name = name.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/item/name",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(Item {
        name,
        description,
        seller_id,
        standard_id,
    })
}

fn parse_line_agreement(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<ItemPrice, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/price",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut price: Option<ItemPrice> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "NetPriceProductTradePrice") {
            let parsed = parse_net_price(r, &child)?;
            set_singleton(&mut price, parsed, "/lines[]/price", &child.xpath)?;
        } else if child.is(NS_RAM, "GrossPriceProductTradePrice") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 item gross price `GrossPriceProductTradePrice` (BT-148/BT-147).",
            )?;
        } else if child.is(NS_RAM, "BuyerOrderReferencedDocument") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 referenced purchase order line `BuyerOrderReferencedDocument` (BT-132).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside SpecifiedLineTradeAgreement.",
                    child.local
                ),
            )?;
        }
    }

    price.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/price/net_amount",
        xml_xpath: elem.xpath.clone(),
    })
}

fn parse_net_price(r: &mut CiiXmlReader<'_>, elem: &ElementStart) -> Result<ItemPrice, ParseError> {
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
        if child.is(NS_RAM, "ChargeAmount") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<UnitPrice>(&raw, "/lines[]/price/net_amount", &child.xpath)?;
            set_singleton(
                &mut net_amount,
                val,
                "/lines[]/price/net_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "BasisQuantity") {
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
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside NetPriceProductTradePrice.",
                    child.local
                ),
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

fn parse_line_delivery(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<(Quantity, UnitCode), ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/quantity",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut billed: Option<(Quantity, UnitCode)> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "BilledQuantity") {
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
                &mut billed,
                (quantity, unit_code),
                "/lines[]/quantity",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside SpecifiedLineTradeDelivery.",
                    child.local
                ),
            )?;
        }
    }

    billed.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/quantity",
        xml_xpath: elem.xpath.clone(),
    })
}

struct LineSettlement {
    tax: LineTax,
    allowances_charges: Vec<LineAllowanceCharge>,
    net_amount: Money,
}

fn parse_line_settlement(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<LineSettlement, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/tax",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut tax: Option<LineTax> = None;
    let mut allowances_charges = Vec::new();
    let mut net_amount: Option<Money> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "ApplicableTradeTax") {
            let parsed = parse_line_tax(r, &child)?;
            set_singleton(&mut tax, parsed, "/lines[]/tax", &child.xpath)?;
        } else if child.is(NS_RAM, "SpecifiedTradeAllowanceCharge") {
            allowances_charges.push(parse_line_allowance_charge(r, &child)?);
        } else if child.is(NS_RAM, "SpecifiedTradeSettlementLineMonetarySummation") {
            let amount = parse_line_monetary_summation(r, &child)?;
            set_singleton(&mut net_amount, amount, "/lines[]/net_amount", &child.xpath)?;
        } else if child.is(NS_RAM, "BillingSpecifiedPeriod") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 invoice line period `BillingSpecifiedPeriod` (BG-26).",
            )?;
        } else if child.is(NS_RAM, "AdditionalReferencedDocument") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 line object identifier `AdditionalReferencedDocument` (BT-128).",
            )?;
        } else if child.is(NS_RAM, "ReceivableSpecifiedTradeAccountingAccount") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 line buyer accounting reference `ReceivableSpecifiedTradeAccountingAccount` (BT-133).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside SpecifiedLineTradeSettlement.",
                    child.local
                ),
            )?;
        }
    }

    let tax = tax.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/tax",
        xml_xpath: elem.xpath.clone(),
    })?;
    let net_amount = net_amount.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/net_amount",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(LineSettlement {
        tax,
        allowances_charges,
        net_amount,
    })
}

fn parse_line_tax(r: &mut CiiXmlReader<'_>, elem: &ElementStart) -> Result<LineTax, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/tax/category_code",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut type_code_seen: Option<()> = None;
    let mut category_code: Option<VatCategoryCode> = None;
    let mut rate_percent: Option<Rate> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "TypeCode") {
            let raw = r.read_text(&child)?;
            validate_vat_type_code(&raw, "/lines[]/tax/type_code", &child.xpath)?;
            set_singleton(
                &mut type_code_seen,
                (),
                "/lines[]/tax/type_code",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "CategoryCode") {
            let raw = r.read_text(&child)?;
            let code =
                parse_typed::<VatCategoryCode>(&raw, "/lines[]/tax/category_code", &child.xpath)?;
            set_singleton(
                &mut category_code,
                code,
                "/lines[]/tax/category_code",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "RateApplicablePercent") {
            let raw = r.read_text(&child)?;
            let rate = parse_typed::<Rate>(&raw, "/lines[]/tax/rate_percent", &child.xpath)?;
            set_singleton(
                &mut rate_percent,
                rate,
                "/lines[]/tax/rate_percent",
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside line ApplicableTradeTax.",
                    child.local
                ),
            )?;
        }
    }

    let category_code = category_code.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/tax/category_code",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(LineTax {
        category_code,
        rate_percent,
    })
}

fn parse_line_allowance_charge(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<LineAllowanceCharge, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/allowances_charges[]/is_charge",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut is_charge: Option<bool> = None;
    let mut amount: Option<Money> = None;
    let mut base_amount: Option<Money> = None;
    let mut percentage: Option<Rate> = None;
    let mut reason: Option<String> = None;
    let mut reason_code: Option<AllowanceChargeReasonCode> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "ChargeIndicator") {
            let flag =
                parse_charge_indicator(r, &child, "/lines[]/allowances_charges[]/is_charge")?;
            set_singleton(
                &mut is_charge,
                flag,
                "/lines[]/allowances_charges[]/is_charge",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "CalculationPercent") {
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
        } else if child.is(NS_RAM, "BasisAmount") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Money>(
                &raw,
                "/lines[]/allowances_charges[]/base_amount",
                &child.xpath,
            )?;
            set_singleton(
                &mut base_amount,
                val,
                "/lines[]/allowances_charges[]/base_amount",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "ActualAmount") {
            let raw = r.read_text(&child)?;
            let val =
                parse_typed::<Money>(&raw, "/lines[]/allowances_charges[]/amount", &child.xpath)?;
            set_singleton(
                &mut amount,
                val,
                "/lines[]/allowances_charges[]/amount",
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "ReasonCode") {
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
        } else if child.is(NS_RAM, "Reason") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(
                    &mut reason,
                    val,
                    "/lines[]/allowances_charges[]/reason",
                    &child.xpath,
                )?;
            }
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside line SpecifiedTradeAllowanceCharge.",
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

fn parse_line_monetary_summation(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Money, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: "/lines[]/net_amount",
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut line_total: Option<Money> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "LineTotalAmount") {
            let raw = r.read_text(&child)?;
            let val = parse_typed::<Money>(&raw, "/lines[]/net_amount", &child.xpath)?;
            set_singleton(&mut line_total, val, "/lines[]/net_amount", &child.xpath)?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside SpecifiedTradeSettlementLineMonetarySummation.",
                    child.local
                ),
            )?;
        }
    }

    line_total.ok_or_else(|| ParseError::MissingField {
        field: "/lines[]/net_amount",
        xml_xpath: elem.xpath.clone(),
    })
}
