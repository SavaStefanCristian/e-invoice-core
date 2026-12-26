//! UN/CEFACT CII D16B trade party parsing (`SellerTradeParty` `BG-4` & `BuyerTradeParty` `BG-7`).

use e_invoice_schema::{
    Buyer, Contact, CountryCode, ElectronicAddress, ElectronicAddressScheme, IdentifierScheme,
    LegalIdentifier, ParseError, ParseWarningKind, PostalAddress, Seller,
};

use super::reader::{
    CiiXmlReader, ElementStart, NS_RAM, optional_non_empty, parse_typed, require_non_empty,
    set_singleton,
};

struct RawTradeParty {
    name: Option<String>,
    trading_name: Option<String>,
    legal_registration_id: Option<LegalIdentifier>,
    contact: Option<Contact>,
    address: Option<PostalAddress>,
    electronic_address: Option<ElectronicAddress>,
    vat_id: Option<String>,
    tax_registration_id: Option<String>,
}

/// Parses `ram:SellerTradeParty` (`BG-4`).
pub(crate) fn parse_seller(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Seller, ParseError> {
    let raw = parse_trade_party(r, elem, true)?;
    let name = raw.name.ok_or_else(|| ParseError::MissingField {
        field: "/seller/name",
        xml_xpath: elem.xpath.clone(),
    })?;
    let address = raw.address.ok_or_else(|| ParseError::MissingField {
        field: "/seller/address",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(Seller {
        name,
        trading_name: raw.trading_name,
        vat_id: raw.vat_id,
        tax_registration_id: raw.tax_registration_id,
        legal_registration_id: raw.legal_registration_id,
        electronic_address: raw.electronic_address,
        address,
        contact: raw.contact,
    })
}

/// Parses `ram:BuyerTradeParty` (`BG-7`).
pub(crate) fn parse_buyer(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Buyer, ParseError> {
    let raw = parse_trade_party(r, elem, false)?;
    let name = raw.name.ok_or_else(|| ParseError::MissingField {
        field: "/buyer/name",
        xml_xpath: elem.xpath.clone(),
    })?;
    let address = raw.address.ok_or_else(|| ParseError::MissingField {
        field: "/buyer/address",
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(Buyer {
        name,
        vat_id: raw.vat_id,
        legal_registration_id: raw.legal_registration_id,
        electronic_address: raw.electronic_address,
        address,
        contact: raw.contact,
    })
}

fn parse_trade_party(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
    is_seller: bool,
) -> Result<RawTradeParty, ParseError> {
    let mut party = RawTradeParty {
        name: None,
        trading_name: None,
        legal_registration_id: None,
        contact: None,
        address: None,
        electronic_address: None,
        vat_id: None,
        tax_registration_id: None,
    };

    if elem.is_empty {
        return Ok(party);
    }

    let name_field = if is_seller {
        "/seller/name"
    } else {
        "/buyer/name"
    };
    let addr_field = if is_seller {
        "/seller/address"
    } else {
        "/buyer/address"
    };
    let legal_field = if is_seller {
        "/seller/legal_registration_id"
    } else {
        "/buyer/legal_registration_id"
    };
    let eas_field = if is_seller {
        "/seller/electronic_address"
    } else {
        "/buyer/electronic_address"
    };
    let vat_field = if is_seller {
        "/seller/vat_id"
    } else {
        "/buyer/vat_id"
    };

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "Name") {
            let text = require_non_empty(r.read_text(&child)?, name_field, &child.xpath)?;
            set_singleton(&mut party.name, text, name_field, &child.xpath)?;
        } else if child.is(NS_RAM, "SpecifiedLegalOrganization") {
            parse_legal_organization(r, &child, is_seller, legal_field, &mut party)?;
        } else if child.is(NS_RAM, "DefinedTradeContact") {
            if party.contact.is_some() {
                r.warn_and_skip_repeated(
                    &child,
                    "Ignored additional DefinedTradeContact; canonical Invoice v1.0 models a single party contact.",
                )?;
            } else {
                party.contact = parse_contact(r, &child, is_seller)?;
            }
        } else if child.is(NS_RAM, "PostalTradeAddress") {
            let address = parse_postal_address(r, &child, is_seller)?;
            set_singleton(&mut party.address, address, addr_field, &child.xpath)?;
        } else if child.is(NS_RAM, "URIUniversalCommunication") {
            let eas = parse_electronic_address(r, &child, is_seller)?;
            set_singleton(&mut party.electronic_address, eas, eas_field, &child.xpath)?;
        } else if child.is(NS_RAM, "SpecifiedTaxRegistration") {
            parse_tax_registration(r, &child, is_seller, vat_field, &mut party)?;
        } else if child.is(NS_RAM, "ID") || child.is(NS_RAM, "GlobalID") {
            let bt = if is_seller { "BT-29" } else { "BT-46" };
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped optional EN 16931 party identifier `{}` ({bt}).",
                    child.local
                ),
            )?;
        } else if child.is(NS_RAM, "Description") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 Seller additional legal information `Description` (BT-33).",
            )?;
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

    Ok(party)
}

fn parse_legal_organization(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
    is_seller: bool,
    legal_field: &'static str,
    party: &mut RawTradeParty,
) -> Result<(), ParseError> {
    if elem.is_empty {
        return Ok(());
    }

    let id_field = if is_seller {
        "/seller/legal_registration_id/id"
    } else {
        "/buyer/legal_registration_id/id"
    };
    let scheme_field = if is_seller {
        "/seller/legal_registration_id/scheme_id"
    } else {
        "/buyer/legal_registration_id/scheme_id"
    };

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "ID") {
            let scheme_id = match child.attrs.get("schemeID") {
                Some(raw_scheme) => Some(parse_typed::<IdentifierScheme>(
                    raw_scheme,
                    scheme_field,
                    &child.xpath,
                )?),
                None => None,
            };
            let id = require_non_empty(r.read_text(&child)?, id_field, &child.xpath)?;
            set_singleton(
                &mut party.legal_registration_id,
                LegalIdentifier { id, scheme_id },
                legal_field,
                &child.xpath,
            )?;
        } else if child.is(NS_RAM, "TradingBusinessName") {
            if is_seller {
                if let Some(tn) = optional_non_empty(r.read_text(&child)?) {
                    set_singleton(
                        &mut party.trading_name,
                        tn,
                        "/seller/trading_name",
                        &child.xpath,
                    )?;
                }
            } else {
                r.warn_and_skip_unmapped(
                    &child,
                    "Unmapped optional EN 16931 Buyer trading name `TradingBusinessName` (BT-45).",
                )?;
            }
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside SpecifiedLegalOrganization.",
                    child.local
                ),
            )?;
        }
    }

    Ok(())
}

fn parse_contact(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
    is_seller: bool,
) -> Result<Option<Contact>, ParseError> {
    if elem.is_empty {
        return Ok(None);
    }

    let name_field = if is_seller {
        "/seller/contact/name"
    } else {
        "/buyer/contact/name"
    };
    let phone_field = if is_seller {
        "/seller/contact/phone"
    } else {
        "/buyer/contact/phone"
    };
    let email_field = if is_seller {
        "/seller/contact/email"
    } else {
        "/buyer/contact/email"
    };

    let mut name: Option<String> = None;
    let mut phone: Option<String> = None;
    let mut email: Option<String> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "PersonName") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut name, val, name_field, &child.xpath)?;
            }
        } else if child.is(NS_RAM, "TelephoneUniversalCommunication") {
            if let Some(val) =
                read_single_nested_text(r, &child, NS_RAM, "CompleteNumber", phone_field)?
            {
                set_singleton(&mut phone, val, phone_field, &child.xpath)?;
            }
        } else if child.is(NS_RAM, "EmailURIUniversalCommunication") {
            if let Some(val) = read_single_nested_text(r, &child, NS_RAM, "URIID", email_field)? {
                set_singleton(&mut email, val, email_field, &child.xpath)?;
            }
        } else if child.is(NS_RAM, "DepartmentName") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional CII contact element `DepartmentName`.",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside DefinedTradeContact.",
                    child.local
                ),
            )?;
        }
    }

    if name.is_none() && phone.is_none() && email.is_none() {
        Ok(None)
    } else {
        Ok(Some(Contact { name, phone, email }))
    }
}

fn read_single_nested_text(
    r: &mut CiiXmlReader<'_>,
    wrapper: &ElementStart,
    expected_ns: &str,
    expected_local: &str,
    field: &'static str,
) -> Result<Option<String>, ParseError> {
    if wrapper.is_empty {
        return Ok(None);
    }

    let mut value: Option<String> = None;
    while let Some(child) = r.next_child()? {
        if child.is(expected_ns, expected_local) {
            if let Some(v) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut value, v, field, &child.xpath)?;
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

    Ok(value)
}

fn parse_postal_address(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
    is_seller: bool,
) -> Result<PostalAddress, ParseError> {
    let country_field = if is_seller {
        "/seller/address/country_code"
    } else {
        "/buyer/address/country_code"
    };
    let postcode_field = if is_seller {
        "/seller/address/postal_code"
    } else {
        "/buyer/address/postal_code"
    };
    let line1_field = if is_seller {
        "/seller/address/line1"
    } else {
        "/buyer/address/line1"
    };
    let line2_field = if is_seller {
        "/seller/address/line2"
    } else {
        "/buyer/address/line2"
    };
    let city_field = if is_seller {
        "/seller/address/city"
    } else {
        "/buyer/address/city"
    };
    let subdiv_field = if is_seller {
        "/seller/address/country_subdivision"
    } else {
        "/buyer/address/country_subdivision"
    };

    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: country_field,
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut line1: Option<String> = None;
    let mut line2: Option<String> = None;
    let mut city: Option<String> = None;
    let mut postal_code: Option<String> = None;
    let mut country_subdivision: Option<String> = None;
    let mut country_code: Option<CountryCode> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "PostcodeCode") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut postal_code, val, postcode_field, &child.xpath)?;
            }
        } else if child.is(NS_RAM, "LineOne") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut line1, val, line1_field, &child.xpath)?;
            }
        } else if child.is(NS_RAM, "LineTwo") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut line2, val, line2_field, &child.xpath)?;
            }
        } else if child.is(NS_RAM, "LineThree") {
            let bt = if is_seller { "BT-162" } else { "BT-163" };
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped optional EN 16931 address line 3 `LineThree` ({bt})."),
            )?;
        } else if child.is(NS_RAM, "CityName") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut city, val, city_field, &child.xpath)?;
            }
        } else if child.is(NS_RAM, "CountryID") {
            let raw = r.read_text(&child)?;
            let code = parse_typed::<CountryCode>(&raw, country_field, &child.xpath)?;
            set_singleton(&mut country_code, code, country_field, &child.xpath)?;
        } else if child.is(NS_RAM, "CountrySubDivisionName") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut country_subdivision, val, subdiv_field, &child.xpath)?;
            }
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside PostalTradeAddress.",
                    child.local
                ),
            )?;
        }
    }

    let country_code = country_code.ok_or_else(|| ParseError::MissingField {
        field: country_field,
        xml_xpath: elem.xpath.clone(),
    })?;

    Ok(PostalAddress {
        line1,
        line2,
        city,
        postal_code,
        country_subdivision,
        country_code,
    })
}

fn parse_electronic_address(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
    is_seller: bool,
) -> Result<ElectronicAddress, ParseError> {
    let val_field = if is_seller {
        "/seller/electronic_address/value"
    } else {
        "/buyer/electronic_address/value"
    };
    let scheme_field = if is_seller {
        "/seller/electronic_address/scheme_id"
    } else {
        "/buyer/electronic_address/scheme_id"
    };

    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: val_field,
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut eas: Option<ElectronicAddress> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "URIID") {
            let raw_scheme =
                child
                    .attrs
                    .get("schemeID")
                    .ok_or_else(|| ParseError::MissingField {
                        field: scheme_field,
                        xml_xpath: child.xpath.clone(),
                    })?;
            let scheme_id =
                parse_typed::<ElectronicAddressScheme>(raw_scheme, scheme_field, &child.xpath)?;
            let value = require_non_empty(r.read_text(&child)?, val_field, &child.xpath)?;
            set_singleton(
                &mut eas,
                ElectronicAddress { scheme_id, value },
                val_field,
                &child.xpath,
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside URIUniversalCommunication.",
                    child.local
                ),
            )?;
        }
    }

    eas.ok_or_else(|| ParseError::MissingField {
        field: val_field,
        xml_xpath: elem.xpath.clone(),
    })
}

fn parse_tax_registration(
    r: &mut CiiXmlReader<'_>,
    elem: &ElementStart,
    is_seller: bool,
    vat_field: &'static str,
    party: &mut RawTradeParty,
) -> Result<(), ParseError> {
    if elem.is_empty {
        return Ok(());
    }

    while let Some(child) = r.next_child()? {
        if child.is(NS_RAM, "ID") {
            let scheme = child.attrs.get("schemeID").map(|s| s.trim().to_owned());
            let raw = r.read_text(&child)?;
            match scheme.as_deref() {
                Some("VA") => {
                    let vat = require_non_empty(raw, vat_field, &child.xpath)?;
                    set_singleton(&mut party.vat_id, vat, vat_field, &child.xpath)?;
                }
                Some("FC") if is_seller => {
                    let fc = require_non_empty(raw, "/seller/tax_registration_id", &child.xpath)?;
                    set_singleton(
                        &mut party.tax_registration_id,
                        fc,
                        "/seller/tax_registration_id",
                        &child.xpath,
                    )?;
                }
                Some(other) => {
                    r.push_warning(
                        ParseWarningKind::UnmappedAttribute,
                        child.xpath,
                        child.ns,
                        format!(
                            "Unmapped SpecifiedTaxRegistration/ID schemeID `{other}` on {}.",
                            if is_seller { "Seller" } else { "Buyer" }
                        ),
                    );
                }
                None => {
                    r.push_warning(
                        ParseWarningKind::UnmappedAttribute,
                        child.xpath,
                        child.ns,
                        "SpecifiedTaxRegistration/ID is missing schemeID (`VA` or `FC`) and was not mapped.",
                    );
                }
            }
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside SpecifiedTaxRegistration.",
                    child.local
                ),
            )?;
        }
    }

    Ok(())
}
