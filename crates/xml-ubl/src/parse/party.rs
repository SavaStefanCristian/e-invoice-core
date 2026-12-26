//! OASIS UBL 2.1 party parsing (`AccountingSupplierParty` `BG-4` &
//! `AccountingCustomerParty` `BG-7`).

use e_invoice_schema::{
    Buyer, Contact, CountryCode, ElectronicAddress, ElectronicAddressScheme, IdentifierScheme,
    LegalIdentifier, ParseError, ParseWarningKind, PostalAddress, Seller,
};

use super::reader::{
    ElementStart, NS_CAC, NS_CBC, UblXmlReader, optional_non_empty, parse_typed, require_non_empty,
    set_singleton,
};

struct RawUblParty {
    name: Option<String>,
    trading_name: Option<String>,
    legal_registration_id: Option<LegalIdentifier>,
    electronic_address: Option<ElectronicAddress>,
    address: Option<PostalAddress>,
    vat_id: Option<String>,
    tax_registration_id: Option<String>,
    contact: Option<Contact>,
}

/// Parses `cac:AccountingSupplierParty` (`BG-4`).
pub(crate) fn parse_supplier_party(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Seller, ParseError> {
    let raw = parse_party_wrapper(r, elem, true)?;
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

/// Parses `cac:AccountingCustomerParty` (`BG-7`).
pub(crate) fn parse_customer_party(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Buyer, ParseError> {
    let raw = parse_party_wrapper(r, elem, false)?;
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

fn parse_party_wrapper(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
    is_seller: bool,
) -> Result<RawUblParty, ParseError> {
    let party_field = if is_seller { "/seller" } else { "/buyer" };

    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: party_field,
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut party: Option<RawUblParty> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_CAC, "Party") {
            let parsed = parse_party(r, &child, is_seller)?;
            set_singleton(&mut party, parsed, party_field, &child.xpath)?;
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

    party.ok_or_else(|| ParseError::MissingField {
        field: party_field,
        xml_xpath: elem.xpath.clone(),
    })
}

fn parse_party(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
    is_seller: bool,
) -> Result<RawUblParty, ParseError> {
    let mut party = RawUblParty {
        name: None,
        trading_name: None,
        legal_registration_id: None,
        electronic_address: None,
        address: None,
        vat_id: None,
        tax_registration_id: None,
        contact: None,
    };

    if elem.is_empty {
        return Ok(party);
    }

    let eas_val_field = if is_seller {
        "/seller/electronic_address/value"
    } else {
        "/buyer/electronic_address/value"
    };
    let eas_scheme_field = if is_seller {
        "/seller/electronic_address/scheme_id"
    } else {
        "/buyer/electronic_address/scheme_id"
    };
    let addr_field = if is_seller {
        "/seller/address"
    } else {
        "/buyer/address"
    };
    let vat_field = if is_seller {
        "/seller/vat_id"
    } else {
        "/buyer/vat_id"
    };

    let mut seen_legal_entity = false;

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "EndpointID") {
            let raw_scheme =
                child
                    .attrs
                    .get("schemeID")
                    .ok_or_else(|| ParseError::MissingField {
                        field: eas_scheme_field,
                        xml_xpath: child.xpath.clone(),
                    })?;
            let scheme_id =
                parse_typed::<ElectronicAddressScheme>(raw_scheme, eas_scheme_field, &child.xpath)?;
            let value = require_non_empty(r.read_text(&child)?, eas_val_field, &child.xpath)?;
            set_singleton(
                &mut party.electronic_address,
                ElectronicAddress { scheme_id, value },
                eas_val_field,
                &child.xpath,
            )?;
        } else if child.is(NS_CAC, "PartyIdentification") {
            let bt = if is_seller { "BT-29" } else { "BT-46" };
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped optional EN 16931 party identifier `PartyIdentification` ({bt})."
                ),
            )?;
        } else if child.is(NS_CAC, "PartyName") {
            if is_seller {
                if let Some(tn) = parse_party_name(r, &child)? {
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
                    "Unmapped optional EN 16931 Buyer trading name `PartyName` (BT-45).",
                )?;
            }
        } else if child.is(NS_CAC, "PostalAddress") {
            let address = parse_postal_address(r, &child, is_seller)?;
            set_singleton(&mut party.address, address, addr_field, &child.xpath)?;
        } else if child.is(NS_CAC, "PartyTaxScheme") {
            parse_party_tax_scheme(r, &child, is_seller, vat_field, &mut party)?;
        } else if child.is(NS_CAC, "PartyLegalEntity") {
            let legal_field = if is_seller {
                "/seller/name"
            } else {
                "/buyer/name"
            };
            if seen_legal_entity {
                return Err(ParseError::InvalidValue {
                    field: legal_field,
                    xml_xpath: child.xpath,
                    value: String::new(),
                    reason: format!(
                        "duplicate singleton element `PartyLegalEntity` for `{legal_field}`"
                    ),
                });
            }
            seen_legal_entity = true;
            parse_party_legal_entity(r, &child, is_seller, &mut party)?;
        } else if child.is(NS_CAC, "Contact") {
            if party.contact.is_some() {
                r.warn_and_skip_repeated(
                    &child,
                    "Ignored additional Contact; canonical Invoice v1.0 models a single party contact.",
                )?;
            } else {
                party.contact = parse_contact(r, &child, is_seller)?;
            }
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside Party.", child.local),
            )?;
        }
    }

    Ok(party)
}

fn parse_party_name(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
) -> Result<Option<String>, ParseError> {
    if elem.is_empty {
        return Ok(None);
    }

    let mut name: Option<String> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "Name") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut name, val, "/seller/trading_name", &child.xpath)?;
            }
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside PartyName.", child.local),
            )?;
        }
    }

    Ok(name)
}

fn parse_postal_address(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
    is_seller: bool,
) -> Result<PostalAddress, ParseError> {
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
    let postcode_field = if is_seller {
        "/seller/address/postal_code"
    } else {
        "/buyer/address/postal_code"
    };
    let subdiv_field = if is_seller {
        "/seller/address/country_subdivision"
    } else {
        "/buyer/address/country_subdivision"
    };
    let country_field = if is_seller {
        "/seller/address/country_code"
    } else {
        "/buyer/address/country_code"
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
        if child.is(NS_CBC, "StreetName") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut line1, val, line1_field, &child.xpath)?;
            }
        } else if child.is(NS_CBC, "AdditionalStreetName") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut line2, val, line2_field, &child.xpath)?;
            }
        } else if child.is(NS_CBC, "CityName") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut city, val, city_field, &child.xpath)?;
            }
        } else if child.is(NS_CBC, "PostalZone") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut postal_code, val, postcode_field, &child.xpath)?;
            }
        } else if child.is(NS_CBC, "CountrySubentity") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut country_subdivision, val, subdiv_field, &child.xpath)?;
            }
        } else if child.is(NS_CAC, "AddressLine") {
            let bt = if is_seller { "BT-162" } else { "BT-163" };
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped optional EN 16931 address line 3 `AddressLine` ({bt})."),
            )?;
        } else if child.is(NS_CAC, "Country") {
            let code = parse_country(r, &child, country_field)?;
            set_singleton(&mut country_code, code, country_field, &child.xpath)?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside PostalAddress.", child.local),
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

fn parse_country(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
    field: &'static str,
) -> Result<CountryCode, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field,
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut code: Option<CountryCode> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "IdentificationCode") {
            let raw = r.read_text(&child)?;
            let parsed = parse_typed::<CountryCode>(&raw, field, &child.xpath)?;
            set_singleton(&mut code, parsed, field, &child.xpath)?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside Country.", child.local),
            )?;
        }
    }

    code.ok_or_else(|| ParseError::MissingField {
        field,
        xml_xpath: elem.xpath.clone(),
    })
}

fn parse_party_tax_scheme(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
    is_seller: bool,
    vat_field: &'static str,
    party: &mut RawUblParty,
) -> Result<(), ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: vat_field,
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut company_id: Option<(String, String)> = None;
    let mut tax_scheme_id: Option<String> = None;

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "CompanyID") {
            let val = require_non_empty(r.read_text(&child)?, vat_field, &child.xpath)?;
            set_singleton(
                &mut company_id,
                (val, child.xpath.clone()),
                vat_field,
                &child.xpath,
            )?;
        } else if child.is(NS_CAC, "TaxScheme") {
            let scheme = parse_tax_scheme_id(r, &child, vat_field)?;
            set_singleton(&mut tax_scheme_id, scheme, vat_field, &child.xpath)?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside PartyTaxScheme.", child.local),
            )?;
        }
    }

    let (company_id, company_xpath) = company_id.ok_or_else(|| ParseError::MissingField {
        field: vat_field,
        xml_xpath: elem.xpath.clone(),
    })?;
    let scheme_id = tax_scheme_id.ok_or_else(|| ParseError::MissingField {
        field: vat_field,
        xml_xpath: elem.xpath.clone(),
    })?;

    if scheme_id == "VAT" {
        set_singleton(&mut party.vat_id, company_id, vat_field, &company_xpath)?;
    } else if is_seller {
        set_singleton(
            &mut party.tax_registration_id,
            company_id,
            "/seller/tax_registration_id",
            &company_xpath,
        )?;
    } else {
        r.push_warning(
            ParseWarningKind::UnmappedElement,
            elem.xpath.clone(),
            elem.ns.clone(),
            format!("Unmapped non-VAT PartyTaxScheme (TaxScheme/ID `{scheme_id}`) on Buyer."),
        );
    }

    Ok(())
}

fn parse_tax_scheme_id(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
    field: &'static str,
) -> Result<String, ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field,
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut id: Option<String> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "ID") {
            let val = require_non_empty(r.read_text(&child)?, field, &child.xpath)?;
            set_singleton(&mut id, val, field, &child.xpath)?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside TaxScheme.", child.local),
            )?;
        }
    }

    id.ok_or_else(|| ParseError::MissingField {
        field,
        xml_xpath: elem.xpath.clone(),
    })
}

fn parse_party_legal_entity(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
    is_seller: bool,
    party: &mut RawUblParty,
) -> Result<(), ParseError> {
    let name_field = if is_seller {
        "/seller/name"
    } else {
        "/buyer/name"
    };
    let legal_field = if is_seller {
        "/seller/legal_registration_id"
    } else {
        "/buyer/legal_registration_id"
    };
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

    if elem.is_empty {
        return Err(ParseError::MissingField {
            field: name_field,
            xml_xpath: elem.xpath.clone(),
        });
    }

    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "RegistrationName") {
            let val = require_non_empty(r.read_text(&child)?, name_field, &child.xpath)?;
            set_singleton(&mut party.name, val, name_field, &child.xpath)?;
        } else if child.is(NS_CBC, "CompanyID") {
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
        } else if child.is(NS_CBC, "CompanyLegalForm") {
            r.warn_and_skip_unmapped(
                &child,
                "Unmapped optional EN 16931 Seller additional legal information `CompanyLegalForm` (BT-33).",
            )?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!(
                    "Unmapped element `{}` inside PartyLegalEntity.",
                    child.local
                ),
            )?;
        }
    }

    Ok(())
}

fn parse_contact(
    r: &mut UblXmlReader<'_>,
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
        if child.is(NS_CBC, "Name") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut name, val, name_field, &child.xpath)?;
            }
        } else if child.is(NS_CBC, "Telephone") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut phone, val, phone_field, &child.xpath)?;
            }
        } else if child.is(NS_CBC, "ElectronicMail") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut email, val, email_field, &child.xpath)?;
            }
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside Contact.", child.local),
            )?;
        }
    }

    if name.is_none() && phone.is_none() && email.is_none() {
        Ok(None)
    } else {
        Ok(Some(Contact { name, phone, email }))
    }
}
