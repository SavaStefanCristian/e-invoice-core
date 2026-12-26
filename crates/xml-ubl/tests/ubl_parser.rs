//! Offline pure-Rust integration tests for the hardened OASIS UBL 2.1 `Invoice` and `CreditNote`
//! inbound parser:
//! - Exact fixture round-trips (6 golden valid fixtures x 3 UBL profiles = 18 cases)
//! - Byte-for-byte re-compile idempotency
//! - Extended canonical fields (`384`/`389`, `#CODE#` notes, buyer contact, negative rounding/qty,
//!   line charge with percentage & base amount, `CreditNote` `PaymentTerms`-only & `PaymentDueDate`)
//! - Real-world interoperability (renamed prefixes, default namespaces, UTF-8 BOM, comments,
//!   CDATA, entity spacing, unmapped EN 16931 elements, Category O rates, reversed dual-currency)
//! - Adversarial security & malformed input rejection (DTD/XXE, Billion Laughs, custom entities,
//!   non-UTF-8, tight/zero `ParseLimits`, mismatched root/child combinations, duplicate singletons,
//!   missing/mismatched `@currencyID`, non-canonical decimals, bad dates/booleans/codes)

use std::error::Error;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use e_invoice_schema::{
    AllowanceChargeReasonCode, Contact, DocumentTypeCode, Invoice, InvoiceNote,
    LineAllowanceCharge, Money, ParseError, ParseLimitKind, ParseLimits, ParseWarningKind,
    PaymentInstructions, ProfileId, Quantity, Rate, XmlCompiler, XmlParser, XmlSyntax,
};
use e_invoice_xml_ubl::{UblCompiler, UblParser, compile_ubl, parse_ubl, parse_ubl_with_limits};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

const VALID_FIXTURES: &[&str] = &[
    "valid/01_standard_domestic_b2b.json",
    "valid/02_multi_rate_allowances_charges.json",
    "valid/03_eu_reverse_charge_ae.json",
    "valid/04_not_subject_to_vat_o.json",
    "valid/05_credit_note_381_preceding_ref.json",
    "valid/06_dual_currency_bt6_bt111.json",
];

const UBL_PROFILES: &[ProfileId] = &[
    ProfileId::En16931Ubl,
    ProfileId::XRechnung302Ubl,
    ProfileId::PeppolBis30,
];

fn load_fixture(rel: &str) -> TestResult<Invoice> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join(rel);
    let raw = fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&raw)?)
}

fn compiled_fixture_xml(rel: &str, profile: ProfileId) -> TestResult<String> {
    let inv = load_fixture(rel)?;
    let compiled = compile_ubl(&inv, profile.spec())?;
    Ok(String::from_utf8(compiled.xml_bytes)?)
}

#[test]
fn roundtrip_and_recompile_idempotency_across_all_golden_fixtures_and_ubl_profiles() -> TestResult {
    let compiler = UblCompiler::new();
    let parser = UblParser::new();

    for &fixture in VALID_FIXTURES {
        let original = load_fixture(fixture)?;
        let original_json = serde_json::to_value(&original)?;

        for &profile in UBL_PROFILES {
            let spec = profile.spec();
            let first = compiler.compile(&original, spec)?;
            let parsed = parser.parse(&first.xml_bytes)?;

            assert_eq!(
                parsed.invoice, original,
                "canonical Invoice mismatch on round-trip for {fixture} ({profile})"
            );

            // Verifying JSON equality catches any rust_decimal scale/trailing-zero drift
            // that Decimal::eq alone would treat as equal.
            let parsed_json = serde_json::to_value(&parsed.invoice)?;
            assert_eq!(
                parsed_json, original_json,
                "JSON/scale fidelity mismatch on round-trip for {fixture} ({profile})"
            );

            assert_eq!(parsed.detected_profile.syntax, XmlSyntax::Ubl21);
            assert_eq!(parsed.detected_profile.profile_id, Some(profile));
            assert_eq!(
                parsed.detected_profile.customization_id,
                spec.customization_id
            );
            assert_eq!(
                parsed.detected_profile.business_process_id.as_deref(),
                spec.default_profile_id
            );
            assert!(
                !parsed.has_warnings() && parsed.warning_count() == 0,
                "unexpected warnings on clean compiled UBL for {fixture} ({profile}): {:?}",
                parsed.warnings
            );

            // Byte-for-byte re-compile idempotency.
            let recompiled = compiler.compile(&parsed.invoice, spec)?;
            assert_eq!(
                recompiled.xml_bytes, first.xml_bytes,
                "re-compiled UBL XML is not byte-identical for {fixture} ({profile})"
            );
        }
    }

    Ok(())
}

#[test]
fn roundtrips_extended_canonical_fields_notes_buyer_contact_rounding_and_credit_note_variants()
-> TestResult {
    // 1. Corrected invoice (384) with #SUBJECT_CODE# note, plain #-prefixed note, buyer contact,
    //    negative rounding_amount, negative line quantity, and line charge with percentage & base.
    let mut invoice = load_fixture("valid/02_multi_rate_allowances_charges.json")?;
    invoice.type_code = DocumentTypeCode::CorrectedInvoice; // 384
    invoice.notes[0].subject_code = Some("REG".to_owned());
    invoice.notes.push(InvoiceNote {
        subject_code: None,
        text: "#12345 internal tracking reference".to_owned(),
    });
    invoice.buyer.contact = Some(Contact {
        name: Some("Clara Beispiel".to_owned()),
        phone: Some("+49 89 123456".to_owned()),
        email: Some("clara@helios-example.invalid".to_owned()),
    });
    invoice.totals.rounding_amount = Some(Money::from_str("-0.01")?);
    invoice.totals.payable_amount = Money::from_str("1207.78")?;
    invoice.lines[1]
        .allowances_charges
        .push(LineAllowanceCharge {
            is_charge: true,
            amount: Money::from_str("5.00")?,
            base_amount: Some(Money::from_str("50.00")?),
            percentage: Some(Rate::from_str("10.00")?),
            reason: Some("Handling surcharge".to_owned()),
            reason_code: Some(AllowanceChargeReasonCode::FREIGHT_SERVICE),
        });
    invoice.lines[1].quantity = Quantity::from_str("-2.5")?;

    let compiled = compile_ubl(&invoice, ProfileId::En16931Ubl.spec())?;
    let parsed = parse_ubl(&compiled.xml_bytes)?;
    assert_eq!(parsed.invoice, invoice);
    assert_eq!(
        serde_json::to_value(&parsed.invoice)?,
        serde_json::to_value(&invoice)?
    );
    assert!(parsed.warnings.is_empty());
    let recompiled = compile_ubl(&parsed.invoice, ProfileId::En16931Ubl.spec())?;
    assert_eq!(recompiled.xml_bytes, compiled.xml_bytes);

    // 2. Self-billed invoice (389) with due_date and payment == None.
    let mut self_billed = load_fixture("valid/01_standard_domestic_b2b.json")?;
    self_billed.type_code = DocumentTypeCode::SelfBilledInvoice; // 389
    self_billed.delivery_date = None;
    self_billed.payment = None;
    let compiled_sb = compile_ubl(&self_billed, ProfileId::En16931Ubl.spec())?;
    let parsed_sb = parse_ubl(&compiled_sb.xml_bytes)?;
    assert_eq!(parsed_sb.invoice, self_billed);
    assert!(parsed_sb.invoice.due_date.is_some());
    assert_eq!(parsed_sb.invoice.payment, None);
    assert!(parsed_sb.warnings.is_empty());

    // 3. CreditNote (381) with PaymentTerms-only (no PaymentMeans, due_date == None).
    let mut cn_terms_only = load_fixture("valid/05_credit_note_381_preceding_ref.json")?;
    cn_terms_only.due_date = None;
    cn_terms_only.payment = Some(PaymentInstructions {
        means_code: None,
        remittance_information: None,
        terms_description: Some("Offset against next invoice".to_owned()),
        credit_transfer: None,
    });
    let compiled_cn = compile_ubl(&cn_terms_only, ProfileId::En16931Ubl.spec())?;
    let parsed_cn = parse_ubl(&compiled_cn.xml_bytes)?;
    assert_eq!(parsed_cn.invoice, cn_terms_only);
    assert!(parsed_cn.warnings.is_empty());
    let recompiled_cn = compile_ubl(&parsed_cn.invoice, ProfileId::En16931Ubl.spec())?;
    assert_eq!(recompiled_cn.xml_bytes, compiled_cn.xml_bytes);

    Ok(())
}

#[test]
fn interop_arbitrary_namespace_prefixes_and_default_namespaces_for_invoice_and_credit_note()
-> TestResult {
    // 1. Invoice: rename every prefix (ubl -> inv, cac -> c, cbc -> b) + default namespace.
    let inv_orig = load_fixture("valid/02_multi_rate_allowances_charges.json")?;
    let inv_xml = compiled_fixture_xml(
        "valid/02_multi_rate_allowances_charges.json",
        ProfileId::PeppolBis30,
    )?;

    let inv_renamed = inv_xml
        .replace("xmlns:ubl=", "xmlns:inv=")
        .replace("xmlns:cac=", "xmlns:c=")
        .replace("xmlns:cbc=", "xmlns:b=")
        .replace("<ubl:", "<inv:")
        .replace("</ubl:", "</inv:")
        .replace("<cac:", "<c:")
        .replace("</cac:", "</c:")
        .replace("<cbc:", "<b:")
        .replace("</cbc:", "</b:");

    let parsed_inv_renamed = parse_ubl(inv_renamed.as_bytes())?;
    assert_eq!(parsed_inv_renamed.invoice, inv_orig);
    assert_eq!(
        parsed_inv_renamed.detected_profile.profile_id,
        Some(ProfileId::PeppolBis30)
    );
    assert!(parsed_inv_renamed.warnings.is_empty());

    let inv_default = inv_xml
        .replace(
            "xmlns:ubl=\"urn:oasis:names:specification:ubl:schema:xsd:Invoice-2\"",
            "xmlns=\"urn:oasis:names:specification:ubl:schema:xsd:Invoice-2\"",
        )
        .replace("<ubl:", "<")
        .replace("</ubl:", "</");
    let parsed_inv_default = parse_ubl(inv_default.as_bytes())?;
    assert_eq!(parsed_inv_default.invoice, inv_orig);
    assert!(parsed_inv_default.warnings.is_empty());

    // 2. CreditNote: rename every prefix (ubl -> cn, cac -> a, cbc -> b) + default namespace.
    let cn_orig = load_fixture("valid/05_credit_note_381_preceding_ref.json")?;
    let cn_xml = compiled_fixture_xml(
        "valid/05_credit_note_381_preceding_ref.json",
        ProfileId::XRechnung302Ubl,
    )?;

    let cn_renamed = cn_xml
        .replace("xmlns:ubl=", "xmlns:cn=")
        .replace("xmlns:cac=", "xmlns:a=")
        .replace("xmlns:cbc=", "xmlns:b=")
        .replace("<ubl:", "<cn:")
        .replace("</ubl:", "</cn:")
        .replace("<cac:", "<a:")
        .replace("</cac:", "</a:")
        .replace("<cbc:", "<b:")
        .replace("</cbc:", "</b:");

    let parsed_cn_renamed = parse_ubl(cn_renamed.as_bytes())?;
    assert_eq!(parsed_cn_renamed.invoice, cn_orig);
    assert_eq!(
        parsed_cn_renamed.detected_profile.profile_id,
        Some(ProfileId::XRechnung302Ubl)
    );
    assert!(parsed_cn_renamed.warnings.is_empty());

    let cn_default = cn_xml
        .replace(
            "xmlns:ubl=\"urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2\"",
            "xmlns=\"urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2\"",
        )
        .replace("<ubl:", "<")
        .replace("</ubl:", "</");
    let parsed_cn_default = parse_ubl(cn_default.as_bytes())?;
    assert_eq!(parsed_cn_default.invoice, cn_orig);
    assert!(parsed_cn_default.warnings.is_empty());

    Ok(())
}

#[test]
fn interop_utf8_bom_comments_cdata_and_entity_spacing() -> TestResult {
    let mut original = load_fixture("valid/01_standard_domestic_b2b.json")?;
    original.seller.name = "Nordlicht & Partner <EU> GmbH".to_owned();
    original.notes[0].text = "Price: 100 € — Mulțumim (A & B)".to_owned();

    let xml = String::from_utf8(compile_ubl(&original, ProfileId::En16931Ubl.spec())?.xml_bytes)?;

    let with_extras = xml
        .replace(
            "<cbc:RegistrationName>Nordlicht &amp; Partner &lt;EU&gt; GmbH</cbc:RegistrationName>",
            "<cbc:RegistrationName><!-- seller -->Nordlicht &amp; Partner &lt;EU&gt; GmbH</cbc:RegistrationName>",
        )
        .replace(
            "<cbc:Note>Price: 100 € — Mulțumim (A &amp; B)</cbc:Note>",
            "<cbc:Note><![CDATA[Price: 100 ]]>&#x20AC;<![CDATA[ — Mul]]>&#x021B;umim (A &amp; B)</cbc:Note>",
        );

    let mut bom_bytes = vec![0xEF, 0xBB, 0xBF];
    bom_bytes.extend_from_slice(with_extras.as_bytes());

    let parsed = parse_ubl(&bom_bytes)?;
    assert_eq!(parsed.invoice, original);
    assert!(parsed.warnings.is_empty());
    Ok(())
}

#[test]
fn interop_unmapped_optional_elements_attributes_and_repeated_blocks_emit_structured_warnings()
-> TestResult {
    let original = load_fixture("valid/01_standard_domestic_b2b.json")?;
    let xml = compiled_fixture_xml("valid/01_standard_domestic_b2b.json", ProfileId::En16931Ubl)?;

    // Inject valid optional unmodeled EN 16931 UBL elements, BT-82 @name attribute,
    // Invoice PaymentMeans/PaymentDueDate, Buyer PartyName (BT-45), and repeated PaymentMeans/Terms.
    let enriched = xml
        .replace(
            "<cbc:BuyerReference>04011000-12345-67</cbc:BuyerReference>",
            "<cbc:BuyerReference>04011000-12345-67</cbc:BuyerReference><cbc:AccountingCost>CC-4200</cbc:AccountingCost>",
        )
        .replace(
            "</cac:OrderReference>",
            "</cac:OrderReference><cac:AdditionalDocumentReference><cbc:ID>DOC-99</cbc:ID></cac:AdditionalDocumentReference><cac:ProjectReference><cbc:ID>PRJ-2026-42</cbc:ID></cac:ProjectReference>",
        )
        .replace(
            "<cbc:StreetName>Musterstrasse 1</cbc:StreetName>",
            "<cbc:StreetName>Musterstrasse 1</cbc:StreetName><cac:AddressLine><cbc:Line>Rear Courtyard</cbc:Line></cac:AddressLine>",
        )
        .replace(
            "<cac:AccountingCustomerParty>\n    <cac:Party>",
            "<cac:AccountingCustomerParty>\n    <cac:Party><cac:PartyName><cbc:Name>Helios Consulting</cbc:Name></cac:PartyName>",
        )
        .replace(
            "<cac:Delivery>",
            "<cac:PayeeParty><cac:PartyName><cbc:Name>Factoring Bank AG</cbc:Name></cac:PartyName></cac:PayeeParty><cac:Delivery>",
        )
        .replace(
            "<cbc:PaymentMeansCode>58</cbc:PaymentMeansCode>",
            "<cbc:PaymentMeansCode name=\"SEPA credit transfer\">58</cbc:PaymentMeansCode><cbc:PaymentDueDate>2026-11-14</cbc:PaymentDueDate>",
        )
        .replace(
            "</cac:PaymentMeans>",
            "</cac:PaymentMeans><cac:PaymentMeans><cbc:PaymentMeansCode>30</cbc:PaymentMeansCode></cac:PaymentMeans>",
        )
        .replace(
            "</cac:PaymentTerms>",
            "</cac:PaymentTerms><cac:PaymentTerms><cbc:Note>Secondary terms</cbc:Note></cac:PaymentTerms>",
        )
        .replace(
            "<cac:SellersItemIdentification>",
            "<cac:BuyersItemIdentification><cbc:ID>BUYER-SKU-9</cbc:ID></cac:BuyersItemIdentification><cac:SellersItemIdentification>",
        );

    let parsed = parse_ubl(enriched.as_bytes())?;
    assert_eq!(parsed.invoice, original);
    assert!(parsed.has_warnings());

    let warning_xpaths: Vec<(&str, ParseWarningKind)> = parsed
        .warnings
        .iter()
        .map(|w| (w.xml_xpath.as_str(), w.kind))
        .collect();

    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        *xp == "/Invoice[1]/AccountingCost[1]" && *kind == ParseWarningKind::UnmappedElement
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        *xp == "/Invoice[1]/AdditionalDocumentReference[1]"
            && *kind == ParseWarningKind::UnmappedElement
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        *xp == "/Invoice[1]/ProjectReference[1]" && *kind == ParseWarningKind::UnmappedElement
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        xp.ends_with("/PostalAddress[1]/AddressLine[1]")
            && *kind == ParseWarningKind::UnmappedElement
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        xp.ends_with("/AccountingCustomerParty[1]/Party[1]/PartyName[1]")
            && *kind == ParseWarningKind::UnmappedElement
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        *xp == "/Invoice[1]/PayeeParty[1]" && *kind == ParseWarningKind::UnmappedElement
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        *xp == "/Invoice[1]/PaymentMeans[1]/PaymentMeansCode[1]"
            && *kind == ParseWarningKind::UnmappedAttribute
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        *xp == "/Invoice[1]/PaymentMeans[1]/PaymentDueDate[1]"
            && *kind == ParseWarningKind::UnmappedElement
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        *xp == "/Invoice[1]/PaymentMeans[2]" && *kind == ParseWarningKind::RepeatedElementIgnored
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        *xp == "/Invoice[1]/PaymentTerms[2]" && *kind == ParseWarningKind::RepeatedElementIgnored
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        xp.ends_with("/InvoiceLine[1]/Item[1]/BuyersItemIdentification[1]")
            && *kind == ParseWarningKind::UnmappedElement
    }));
    // Exactly 1 warning per skipped subtree (not flooded with nested leaf warnings).
    assert_eq!(parsed.warning_count(), 11);
    Ok(())
}

#[test]
fn interop_unrecognized_cius_profile_preserves_raw_urn_and_emits_warning() -> TestResult {
    let xml = compiled_fixture_xml("valid/01_standard_domestic_b2b.json", ProfileId::En16931Ubl)?
        .replace(
            "urn:cen.eu:en16931:2017",
            "urn:cen.eu:en16931:2017#compliant#urn:efactura.mfinante.ro:CIUS-RO:1.0.1",
        );

    let parsed = parse_ubl(xml.as_bytes())?;
    assert_eq!(parsed.detected_profile.syntax, XmlSyntax::Ubl21);
    assert_eq!(parsed.detected_profile.profile_id, None);
    assert_eq!(
        parsed.detected_profile.customization_id,
        "urn:cen.eu:en16931:2017#compliant#urn:efactura.mfinante.ro:CIUS-RO:1.0.1"
    );
    assert_eq!(parsed.warning_count(), 1);
    assert_eq!(
        parsed.warnings[0].kind,
        ParseWarningKind::UnrecognizedProfile
    );
    Ok(())
}

#[test]
fn interop_category_o_preserves_omitted_vs_explicit_zero_rate_and_party_tax_schemes() -> TestResult
{
    // 1. Omitted Percent -> None (EN 16931 / Peppol BR-48), plus Seller non-VAT scheme ("TAX").
    let base = load_fixture("valid/04_not_subject_to_vat_o.json")?;
    let xml_omitted =
        compiled_fixture_xml("valid/04_not_subject_to_vat_o.json", ProfileId::En16931Ubl)?
            .replace("<cbc:ID>FC</cbc:ID>", "<cbc:ID>TAX</cbc:ID>");
    let parsed_omitted = parse_ubl(xml_omitted.as_bytes())?;
    assert_eq!(parsed_omitted.invoice.lines[0].tax.rate_percent, None);
    assert_eq!(parsed_omitted.invoice.tax_breakdown[0].rate_percent, None);
    assert_eq!(
        parsed_omitted.invoice.seller.tax_registration_id.as_deref(),
        Some("12/345/67890")
    );
    assert_eq!(parsed_omitted.invoice, base);
    assert!(parsed_omitted.warnings.is_empty());

    // 2. Explicit 0.00 on BG-23 TaxSubtotal -> Some("0.00") (XRechnung BR-DE-14), no silent coercion.
    let mut with_zero_rate = base;
    let zero_rate = Rate::from_str("0.00")?;
    with_zero_rate.tax_breakdown[0].rate_percent = Some(zero_rate);
    let compiled_zero = compile_ubl(&with_zero_rate, ProfileId::XRechnung302Ubl.spec())?;
    let parsed_zero = parse_ubl(&compiled_zero.xml_bytes)?;
    assert_eq!(parsed_zero.invoice.lines[0].tax.rate_percent, None);
    assert_eq!(
        parsed_zero.invoice.tax_breakdown[0].rate_percent,
        Some(zero_rate)
    );
    assert_eq!(
        parsed_zero.invoice.tax_breakdown[0]
            .rate_percent
            .map(|r| r.to_string()),
        Some("0.00".to_owned())
    );
    assert_eq!(parsed_zero.invoice, with_zero_rate);

    // 3. Non-VAT PartyTaxScheme on Buyer emits UnmappedElement warning without mutating buyer.vat_id.
    let buyer_local_tax = String::from_utf8(compiled_zero.xml_bytes)?.replace(
        "<cac:PartyLegalEntity>\n        <cbc:RegistrationName>Helios Beratung AG</cbc:RegistrationName>",
        "<cac:PartyTaxScheme><cbc:CompanyID>99/999/99999</cbc:CompanyID><cac:TaxScheme><cbc:ID>FC</cbc:ID></cac:TaxScheme></cac:PartyTaxScheme><cac:PartyLegalEntity>\n        <cbc:RegistrationName>Helios Beratung AG</cbc:RegistrationName>",
    );
    let parsed_buyer_tax = parse_ubl(buyer_local_tax.as_bytes())?;
    assert_eq!(parsed_buyer_tax.invoice.buyer.vat_id, None);
    assert_eq!(parsed_buyer_tax.warning_count(), 1);
    assert_eq!(
        parsed_buyer_tax.warnings[0].kind,
        ParseWarningKind::UnmappedElement
    );
    Ok(())
}

#[test]
fn interop_reversed_dual_currency_tax_total_order() -> TestResult {
    let dual = load_fixture("valid/06_dual_currency_bt6_bt111.json")?;
    let xml = compiled_fixture_xml(
        "valid/06_dual_currency_bt6_bt111.json",
        ProfileId::PeppolBis30,
    )?;

    let first_start = xml.find("<cac:TaxTotal>").ok_or("missing first TaxTotal")?;
    let second_start = xml[first_start + 1..]
        .find("<cac:TaxTotal>")
        .map(|off| first_start + 1 + off)
        .ok_or("missing second TaxTotal")?;
    let second_end = xml[second_start..]
        .find("</cac:TaxTotal>")
        .map(|off| second_start + off + "</cac:TaxTotal>".len())
        .ok_or("missing closing TaxTotal")?;

    let tax_total_1 = xml.get(first_start..second_start).ok_or("slice 1")?;
    let tax_total_2 = xml.get(second_start..second_end).ok_or("slice 2")?;

    let mut reversed = String::with_capacity(xml.len());
    reversed.push_str(xml.get(..first_start).ok_or("prefix")?);
    reversed.push_str(tax_total_2);
    reversed.push('\n');
    reversed.push_str(tax_total_1);
    reversed.push_str(xml.get(second_end..).ok_or("suffix")?);

    let parsed = parse_ubl(reversed.as_bytes())?;
    assert_eq!(parsed.invoice, dual);
    assert!(parsed.warnings.is_empty());
    Ok(())
}

#[test]
fn security_rejects_doctype_xxe_billion_laughs_and_custom_entities() -> TestResult {
    let valid = compiled_fixture_xml("valid/01_standard_domestic_b2b.json", ProfileId::En16931Ubl)?;

    // 1. Simple DOCTYPE
    let doctype = valid.replacen(
        "<ubl:Invoice",
        "<!DOCTYPE ubl:Invoice SYSTEM \"ubl.dtd\">\n<ubl:Invoice",
        1,
    );
    assert_eq!(parse_ubl(doctype.as_bytes()), Err(ParseError::ForbiddenDtd));

    // 2. XXE external file entity
    let xxe = valid.replacen(
        "<ubl:Invoice",
        "<!DOCTYPE foo [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]>\n<ubl:Invoice",
        1,
    );
    assert_eq!(parse_ubl(xxe.as_bytes()), Err(ParseError::ForbiddenDtd));

    // 3. Billion Laughs entity expansion bomb
    let billion_laughs = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE lolz [
  <!ENTITY lol "lol">
  <!ENTITY lol2 "&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;">
  <!ENTITY lol3 "&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;">
]>
<ubl:Invoice xmlns:ubl="urn:oasis:names:specification:ubl:schema:xsd:Invoice-2">&lol3;</ubl:Invoice>"#;
    assert_eq!(
        parse_ubl(billion_laughs.as_bytes()),
        Err(ParseError::ForbiddenDtd)
    );

    // 4. Custom entity reference in element text
    let custom_text_ent =
        valid.replace("<cbc:ID>INV-2026-00001</cbc:ID>", "<cbc:ID>&xxe;</cbc:ID>");
    assert_eq!(
        parse_ubl(custom_text_ent.as_bytes()),
        Err(ParseError::ForbiddenEntity {
            name: "xxe".to_owned()
        })
    );

    // 5. Custom entity reference in attribute value
    let custom_attr_ent = valid.replace("unitCode=\"HUR\"", "unitCode=\"&xxe;\"");
    assert_eq!(
        parse_ubl(custom_attr_ent.as_bytes()),
        Err(ParseError::ForbiddenEntity {
            name: "xxe".to_owned()
        })
    );

    // 6. Custom entity reference hidden inside a skipped unmapped element
    let hidden_ent = valid.replace(
        "<cac:OrderReference>",
        "<cac:ProjectReference><cbc:ID>&secret;</cbc:ID></cac:ProjectReference><cac:OrderReference>",
    );
    assert_eq!(
        parse_ubl(hidden_ent.as_bytes()),
        Err(ParseError::ForbiddenEntity {
            name: "secret".to_owned()
        })
    );
    Ok(())
}

#[test]
fn security_rejects_invalid_utf8_non_utf8_encodings_and_non_1_0_xml_version() -> TestResult {
    let valid = compiled_fixture_xml("valid/01_standard_domestic_b2b.json", ProfileId::En16931Ubl)?;

    // Raw invalid UTF-8 bytes
    assert!(matches!(
        parse_ubl(&[0x3C, 0xFF, 0xFE, 0x3E]),
        Err(ParseError::InvalidUtf8 { .. })
    ));

    // UTF-16 LE BOM
    assert_eq!(
        parse_ubl(&[0xFF, 0xFE, 0x3C, 0x00]),
        Err(ParseError::UnsupportedEncoding {
            encoding: "UTF-16LE".to_owned()
        })
    );

    // UTF-16 BE BOM
    assert_eq!(
        parse_ubl(&[0xFE, 0xFF, 0x00, 0x3C]),
        Err(ParseError::UnsupportedEncoding {
            encoding: "UTF-16BE".to_owned()
        })
    );

    // UTF-32 BE BOM
    assert_eq!(
        parse_ubl(&[0x00, 0x00, 0xFE, 0xFF, 0x00]),
        Err(ParseError::UnsupportedEncoding {
            encoding: "UTF-32BE".to_owned()
        })
    );

    // UTF-32 LE BOM
    assert_eq!(
        parse_ubl(&[0xFF, 0xFE, 0x00, 0x00, 0x3C]),
        Err(ParseError::UnsupportedEncoding {
            encoding: "UTF-32LE".to_owned()
        })
    );

    // XML declaration encoding="ISO-8859-1"
    let latin1 = valid.replace("encoding=\"UTF-8\"", "encoding=\"ISO-8859-1\"");
    assert_eq!(
        parse_ubl(latin1.as_bytes()),
        Err(ParseError::UnsupportedEncoding {
            encoding: "ISO-8859-1".to_owned()
        })
    );

    // XML declaration version="1.1"
    let xml11 = valid.replace("version=\"1.0\"", "version=\"1.1\"");
    assert!(matches!(
        parse_ubl(xml11.as_bytes()),
        Err(ParseError::MalformedXml { .. })
    ));
    Ok(())
}

#[test]
fn security_enforces_all_parse_limits_including_zero_bounds_without_underflow() -> TestResult {
    let valid = compiled_fixture_xml(
        "valid/02_multi_rate_allowances_charges.json",
        ProfileId::En16931Ubl,
    )?;
    let bytes = valid.as_bytes();

    // 1. max_bytes (tight and zero)
    for max_bytes in [0, 64] {
        let limits = ParseLimits {
            max_bytes,
            ..ParseLimits::default()
        };
        assert_eq!(
            parse_ubl_with_limits(bytes, &limits),
            Err(ParseError::LimitExceeded {
                limit: ParseLimitKind::MaxBytes,
                actual: bytes.len(),
                max: max_bytes,
            })
        );
    }

    // 2. max_depth (tight, zero, and deep nesting hidden in an unmapped element)
    for max_depth in [0, 3] {
        let limits = ParseLimits {
            max_depth,
            ..ParseLimits::default()
        };
        assert_eq!(
            parse_ubl_with_limits(bytes, &limits),
            Err(ParseError::LimitExceeded {
                limit: ParseLimitKind::MaxDepth,
                actual: max_depth + 1,
                max: max_depth,
            })
        );
    }

    let deep_unmapped = valid.replace(
        "<cac:OrderReference>",
        "<cac:ProjectReference><cac:A><cac:B><cac:C><cac:D><cac:E/></cac:D></cac:C></cac:B></cac:A></cac:ProjectReference><cac:OrderReference>",
    );
    let depth_limits = ParseLimits {
        max_depth: 6,
        ..ParseLimits::default()
    };
    assert!(matches!(
        parse_ubl_with_limits(deep_unmapped.as_bytes(), &depth_limits),
        Err(ParseError::LimitExceeded {
            limit: ParseLimitKind::MaxDepth,
            max: 6,
            ..
        })
    ));

    // 3. max_events (tight and zero)
    for max_events in [0, 20] {
        let limits = ParseLimits {
            max_events,
            ..ParseLimits::default()
        };
        assert_eq!(
            parse_ubl_with_limits(bytes, &limits),
            Err(ParseError::LimitExceeded {
                limit: ParseLimitKind::MaxEvents,
                actual: max_events + 1,
                max: max_events,
            })
        );
    }

    // 4. max_text_len (tight, zero, and split across CDATA/entity chunks)
    for max_text_len in [0, 8] {
        let limits = ParseLimits {
            max_text_len,
            ..ParseLimits::default()
        };
        assert!(matches!(
            parse_ubl_with_limits(bytes, &limits),
            Err(ParseError::LimitExceeded {
                limit: ParseLimitKind::MaxTextLen,
                max,
                ..
            }) if max == max_text_len
        ));
    }

    let chunked_text = valid.replace(
        "<cbc:Note>Multi-rate VAT invoice with line allowance, document allowance, and freight charge.</cbc:Note>",
        "<cbc:Note>12345<![CDATA[67890]]>&amp;12345</cbc:Note>",
    );
    let chunk_limits = ParseLimits {
        max_text_len: 12,
        ..ParseLimits::default()
    };
    assert!(matches!(
        parse_ubl_with_limits(chunked_text.as_bytes(), &chunk_limits),
        Err(ParseError::LimitExceeded {
            limit: ParseLimitKind::MaxTextLen,
            max: 12,
            ..
        })
    ));

    // 5. max_lines (zero and 1 on 2-line fixture 02)
    for max_lines in [0, 1] {
        let limits = ParseLimits {
            max_lines,
            ..ParseLimits::default()
        };
        assert_eq!(
            parse_ubl_with_limits(bytes, &limits),
            Err(ParseError::LimitExceeded {
                limit: ParseLimitKind::MaxLines,
                actual: max_lines + 1,
                max: max_lines,
            })
        );
    }

    Ok(())
}

#[test]
fn rejects_wrong_root_mismatched_root_children_malformed_xml_and_duplicate_singletons() -> TestResult
{
    let valid_inv =
        compiled_fixture_xml("valid/01_standard_domestic_b2b.json", ProfileId::En16931Ubl)?;
    let valid_cn = compiled_fixture_xml(
        "valid/05_credit_note_381_preceding_ref.json",
        ProfileId::En16931Ubl,
    )?;

    // Wrong root (CII CrossIndustryInvoice)
    let cii_root = b"<CrossIndustryInvoice xmlns=\"urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100\"/>";
    assert!(matches!(
        parse_ubl(cii_root),
        Err(ParseError::UnexpectedRoot { .. })
    ));

    // Unbound root namespace
    let unbound_root = b"<Invoice/>";
    assert!(matches!(
        parse_ubl(unbound_root),
        Err(ParseError::UnexpectedRoot {
            namespace_uri: None,
            ..
        })
    ));

    // Mismatched root/child combinations on Invoice:
    // - CreditNoteLine inside Invoice
    let cn_line_in_inv = valid_inv
        .replace("<cac:InvoiceLine>", "<cac:CreditNoteLine>")
        .replace("</cac:InvoiceLine>", "</cac:CreditNoteLine>");
    assert!(matches!(
        parse_ubl(cn_line_in_inv.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/lines",
            ..
        })
    ));

    // - CreditNoteTypeCode inside Invoice
    let cn_type_in_inv = valid_inv.replace(
        "<cbc:InvoiceTypeCode>380</cbc:InvoiceTypeCode>",
        "<cbc:CreditNoteTypeCode>381</cbc:CreditNoteTypeCode>",
    );
    assert!(matches!(
        parse_ubl(cn_type_in_inv.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/type_code",
            ..
        })
    ));

    // - InvoiceTypeCode=381 inside Invoice
    let code_381_in_inv = valid_inv.replace(
        "<cbc:InvoiceTypeCode>380</cbc:InvoiceTypeCode>",
        "<cbc:InvoiceTypeCode>381</cbc:InvoiceTypeCode>",
    );
    assert!(matches!(
        parse_ubl(code_381_in_inv.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/type_code",
            ..
        })
    ));

    // - CreditedQuantity inside InvoiceLine
    let credited_qty_in_inv = valid_inv
        .replace("<cbc:InvoicedQuantity", "<cbc:CreditedQuantity")
        .replace("</cbc:InvoicedQuantity>", "</cbc:CreditedQuantity>");
    assert!(matches!(
        parse_ubl(credited_qty_in_inv.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/lines[]/quantity",
            ..
        })
    ));

    // Mismatched root/child combinations on CreditNote:
    // - InvoiceLine inside CreditNote
    let inv_line_in_cn = valid_cn
        .replace("<cac:CreditNoteLine>", "<cac:InvoiceLine>")
        .replace("</cac:CreditNoteLine>", "</cac:InvoiceLine>");
    assert!(matches!(
        parse_ubl(inv_line_in_cn.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/lines",
            ..
        })
    ));

    // - InvoiceTypeCode inside CreditNote
    let inv_type_in_cn = valid_cn.replace(
        "<cbc:CreditNoteTypeCode>381</cbc:CreditNoteTypeCode>",
        "<cbc:InvoiceTypeCode>380</cbc:InvoiceTypeCode>",
    );
    assert!(matches!(
        parse_ubl(inv_type_in_cn.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/type_code",
            ..
        })
    ));

    // - CreditNoteTypeCode=380 inside CreditNote
    let code_380_in_cn = valid_cn.replace(
        "<cbc:CreditNoteTypeCode>381</cbc:CreditNoteTypeCode>",
        "<cbc:CreditNoteTypeCode>380</cbc:CreditNoteTypeCode>",
    );
    assert!(matches!(
        parse_ubl(code_380_in_cn.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/type_code",
            ..
        })
    ));

    // - Root cbc:DueDate inside CreditNote
    let root_due_in_cn = valid_cn.replace(
        "<cbc:IssueDate>2026-10-19</cbc:IssueDate>",
        "<cbc:IssueDate>2026-10-19</cbc:IssueDate><cbc:DueDate>2026-11-18</cbc:DueDate>",
    );
    assert!(matches!(
        parse_ubl(root_due_in_cn.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/due_date",
            ..
        })
    ));

    // - InvoicedQuantity inside CreditNoteLine
    let inv_qty_in_cn = valid_cn
        .replace("<cbc:CreditedQuantity", "<cbc:InvoicedQuantity")
        .replace("</cbc:CreditedQuantity>", "</cbc:InvoicedQuantity>");
    assert!(matches!(
        parse_ubl(inv_qty_in_cn.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/lines[]/quantity",
            ..
        })
    ));

    // Undeclared namespace prefix
    let bad_prefix = valid_inv.replace("<cbc:ID>INV-2026-00001</cbc:ID>", "<ghost:ID>1</ghost:ID>");
    assert!(matches!(
        parse_ubl(bad_prefix.as_bytes()),
        Err(ParseError::MalformedXml { .. })
    ));

    // Truncated XML
    let truncated = valid_inv.get(..valid_inv.len() / 2).unwrap_or_default();
    assert!(matches!(
        parse_ubl(truncated.as_bytes()),
        Err(ParseError::MalformedXml { .. })
    ));

    // Trailing second root element
    let trailing_root = format!("{valid_inv}<extra/>");
    assert!(matches!(
        parse_ubl(trailing_root.as_bytes()),
        Err(ParseError::MalformedXml { .. })
    ));

    // Duplicate critical singleton (invoice smuggling via second PayableAmount)
    let dup_payable = valid_inv.replace(
        "<cbc:PayableAmount currencyID=\"EUR\">1190.00</cbc:PayableAmount>",
        "<cbc:PayableAmount currencyID=\"EUR\">1190.00</cbc:PayableAmount><cbc:PayableAmount currencyID=\"EUR\">1.00</cbc:PayableAmount>",
    );
    assert!(matches!(
        parse_ubl(dup_payable.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/totals/payable_amount",
            ..
        })
    ));

    // Duplicate BT-5 TaxTotal
    let dup_tax_total = valid_inv.replace(
        "</cac:TaxTotal>",
        "</cac:TaxTotal><cac:TaxTotal><cbc:TaxAmount currencyID=\"EUR\">190.00</cbc:TaxAmount></cac:TaxTotal>",
    );
    assert!(matches!(
        parse_ubl(dup_tax_total.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/totals/tax_total",
            ..
        })
    ));

    Ok(())
}

#[test]
fn rejects_currency_mismatches_non_canonical_decimals_bad_dates_codes_booleans_and_missing_fields()
-> TestResult {
    let valid = compiled_fixture_xml("valid/01_standard_domestic_b2b.json", ProfileId::En16931Ubl)?;

    // Missing @currencyID on TaxTotal/TaxAmount
    let missing_tax_ccy = valid.replacen(
        "<cbc:TaxAmount currencyID=\"EUR\">190.00</cbc:TaxAmount>",
        "<cbc:TaxAmount>190.00</cbc:TaxAmount>",
        1,
    );
    assert!(matches!(
        parse_ubl(missing_tax_ccy.as_bytes()),
        Err(ParseError::MissingField {
            field: "@currencyID",
            ..
        })
    ));

    // Unmatched @currencyID on TaxTotal/TaxAmount (USD when BT-5=EUR and BT-6=None)
    let wrong_tax_ccy = valid.replacen(
        "<cbc:TaxAmount currencyID=\"EUR\">190.00</cbc:TaxAmount>",
        "<cbc:TaxAmount currencyID=\"USD\">190.00</cbc:TaxAmount>",
        1,
    );
    assert!(matches!(
        parse_ubl(wrong_tax_ccy.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "@currencyID",
            ..
        })
    ));

    // Missing @currencyID on PayableAmount
    let missing_payable_ccy = valid.replace(
        "<cbc:PayableAmount currencyID=\"EUR\">1190.00</cbc:PayableAmount>",
        "<cbc:PayableAmount>1190.00</cbc:PayableAmount>",
    );
    assert!(matches!(
        parse_ubl(missing_payable_ccy.as_bytes()),
        Err(ParseError::MissingField {
            field: "@currencyID",
            ..
        })
    ));

    // Mismatched @currencyID on PayableAmount (USD != BT-5 EUR)
    let wrong_payable_ccy = valid.replace(
        "<cbc:PayableAmount currencyID=\"EUR\">1190.00</cbc:PayableAmount>",
        "<cbc:PayableAmount currencyID=\"USD\">1190.00</cbc:PayableAmount>",
    );
    assert!(matches!(
        parse_ubl(wrong_payable_ccy.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "@currencyID",
            ..
        })
    ));

    // TaxSubtotal illegally inside BT-6 accounting-currency TaxTotal
    let dual_xml = compiled_fixture_xml(
        "valid/06_dual_currency_bt6_bt111.json",
        ProfileId::En16931Ubl,
    )?;
    let illegal_bt6_subtotal = dual_xml.replace(
        "<cbc:TaxAmount currencyID=\"RON\">945.25</cbc:TaxAmount>",
        "<cbc:TaxAmount currencyID=\"RON\">945.25</cbc:TaxAmount><cac:TaxSubtotal><cbc:TaxableAmount currencyID=\"RON\">4975.00</cbc:TaxableAmount><cbc:TaxAmount currencyID=\"RON\">945.25</cbc:TaxAmount><cac:TaxCategory><cbc:ID>S</cbc:ID><cbc:Percent>19.00</cbc:Percent><cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme></cac:TaxCategory></cac:TaxSubtotal>",
    );
    assert!(matches!(
        parse_ubl(illegal_bt6_subtotal.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/tax_breakdown",
            ..
        })
    ));

    // Strictly reject non-canonical & malformed decimals (no silent normalization)
    for bad_money in [
        "+1190.00",
        "01190.00",
        ".50",
        "-0.00",
        "1190.005",
        "1e3",
        "not-a-number",
    ] {
        let mutated = valid.replace(
            "<cbc:PayableAmount currencyID=\"EUR\">1190.00</cbc:PayableAmount>",
            &format!("<cbc:PayableAmount currencyID=\"EUR\">{bad_money}</cbc:PayableAmount>"),
        );
        assert!(
            matches!(
                parse_ubl(mutated.as_bytes()),
                Err(ParseError::InvalidValue {
                    field: "/totals/payable_amount",
                    ..
                })
            ),
            "expected InvalidValue for bad money `{bad_money}`"
        );
    }

    // Negative Rate rejected
    let neg_rate = valid.replace(
        "<cbc:Percent>19.00</cbc:Percent>",
        "<cbc:Percent>-19.00</cbc:Percent>",
    );
    assert!(matches!(
        parse_ubl(neg_rate.as_bytes()),
        Err(ParseError::InvalidValue { .. })
    ));

    // Malformed ISO dates
    for bad_date in [
        "20261015",
        "2026-02-30",
        "2026-10-15Z",
        "2026-1-5",
        "not-a-date",
    ] {
        let mutated = valid.replace(
            "<cbc:IssueDate>2026-10-15</cbc:IssueDate>",
            &format!("<cbc:IssueDate>{bad_date}</cbc:IssueDate>"),
        );
        assert!(
            matches!(
                parse_ubl(mutated.as_bytes()),
                Err(ParseError::InvalidDate {
                    field: "/issue_date",
                    ..
                })
            ),
            "expected InvalidDate for `{bad_date}`"
        );
    }

    // Invalid ChargeIndicator boolean (non-strict `"1"` / `"TRUE"`)
    let with_ac = compiled_fixture_xml(
        "valid/02_multi_rate_allowances_charges.json",
        ProfileId::En16931Ubl,
    )?;
    for bad_bool in ["1", "0", "TRUE", "yes"] {
        let mutated = with_ac.replacen(
            "<cbc:ChargeIndicator>false</cbc:ChargeIndicator>",
            &format!("<cbc:ChargeIndicator>{bad_bool}</cbc:ChargeIndicator>"),
            1,
        );
        assert!(
            matches!(
                parse_ubl(mutated.as_bytes()),
                Err(ParseError::InvalidValue { .. })
            ),
            "expected InvalidValue for bad ChargeIndicator `{bad_bool}`"
        );
    }

    // Invalid code lists & non-VAT TaxScheme/ID
    let bad_doc_type = valid.replace(
        "<cbc:InvoiceTypeCode>380</cbc:InvoiceTypeCode>",
        "<cbc:InvoiceTypeCode>999</cbc:InvoiceTypeCode>",
    );
    assert!(matches!(
        parse_ubl(bad_doc_type.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/type_code",
            ..
        })
    ));

    let bad_tax_scheme = valid.replacen(
        "<cac:TaxCategory>\n        <cbc:ID>S</cbc:ID>\n        <cbc:Percent>19.00</cbc:Percent>\n        <cac:TaxScheme>\n          <cbc:ID>VAT</cbc:ID>",
        "<cac:TaxCategory>\n        <cbc:ID>S</cbc:ID>\n        <cbc:Percent>19.00</cbc:Percent>\n        <cac:TaxScheme>\n          <cbc:ID>GST</cbc:ID>",
        1,
    );
    assert!(matches!(
        parse_ubl(bad_tax_scheme.as_bytes()),
        Err(ParseError::InvalidValue { .. })
    ));

    let bad_country = valid.replacen(
        "<cbc:IdentificationCode>DE</cbc:IdentificationCode>",
        "<cbc:IdentificationCode>ZZ</cbc:IdentificationCode>",
        1,
    );
    assert!(matches!(
        parse_ubl(bad_country.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/seller/address/country_code",
            ..
        })
    ));

    // Empty text after #SUBJECT_CODE# note prefix
    let empty_coded_note = valid.replace(
        "<cbc:Note>Thank you for your business.</cbc:Note>",
        "<cbc:Note>#REG#</cbc:Note>",
    );
    assert!(matches!(
        parse_ubl(empty_coded_note.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/notes[]/text",
            ..
        })
    ));

    // Missing mandatory fields
    let missing_id = valid.replace("<cbc:ID>INV-2026-00001</cbc:ID>", "");
    assert!(matches!(
        parse_ubl(missing_id.as_bytes()),
        Err(ParseError::MissingField { field: "/id", .. })
    ));

    let missing_customization = valid.replace(
        "<cbc:CustomizationID>urn:cen.eu:en16931:2017</cbc:CustomizationID>",
        "",
    );
    assert!(matches!(
        parse_ubl(missing_customization.as_bytes()),
        Err(ParseError::MissingField {
            field: "/detected_profile/customization_id",
            ..
        })
    ));

    Ok(())
}
