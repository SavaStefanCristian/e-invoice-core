//! Offline pure-Rust integration tests for the hardened UN/CEFACT CII D16B inbound parser:
//! - Exact fixture round-trips (6 golden valid fixtures x 3 CII profiles)
//! - Byte-for-byte re-compile idempotency
//! - Real-world interoperability (renamed prefixes, default namespaces, BOM, entities,
//!   unmapped EN 16931 elements, Category O rates, payment & currency edge cases)
//! - Adversarial security & malformed input rejection (DTD/XXE, Billion Laughs, custom
//!   entities, non-UTF-8, tight/zero ParseLimits, smuggling duplicate singletons, bad fields)

use std::error::Error;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use e_invoice_schema::{
    AllowanceChargeReasonCode, Contact, DocumentTypeCode, Invoice, LineAllowanceCharge, Money,
    ParseError, ParseLimitKind, ParseLimits, ParseWarningKind, ProfileId, Quantity, Rate,
    XmlCompiler, XmlParser, XmlSyntax,
};
use e_invoice_xml_cii::{CiiCompiler, CiiParser, compile_cii, parse_cii, parse_cii_with_limits};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

const VALID_FIXTURES: &[&str] = &[
    "valid/01_standard_domestic_b2b.json",
    "valid/02_multi_rate_allowances_charges.json",
    "valid/03_eu_reverse_charge_ae.json",
    "valid/04_not_subject_to_vat_o.json",
    "valid/05_credit_note_381_preceding_ref.json",
    "valid/06_dual_currency_bt6_bt111.json",
];

const CII_PROFILES: &[ProfileId] = &[
    ProfileId::En16931Cii,
    ProfileId::FacturX1092En16931,
    ProfileId::XRechnung302Cii,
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
    let compiled = compile_cii(&inv, profile.spec())?;
    Ok(String::from_utf8(compiled.xml_bytes)?)
}

#[test]
fn roundtrip_and_recompile_idempotency_across_all_golden_fixtures_and_cii_profiles() -> TestResult {
    let compiler = CiiCompiler::new();
    let parser = CiiParser::new();

    for &fixture in VALID_FIXTURES {
        let original = load_fixture(fixture)?;
        let original_json = serde_json::to_value(&original)?;

        for &profile in CII_PROFILES {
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

            assert_eq!(parsed.detected_profile.syntax, XmlSyntax::CiiD16b);
            assert_eq!(
                parsed.detected_profile.customization_id,
                spec.customization_id
            );
            assert_eq!(
                parsed.detected_profile.business_process_id.as_deref(),
                spec.default_profile_id
            );

            // Standalone CII XML for both en16931-cii and facturx-1.09.2-en16931 carries
            // identical BT-24 ("urn:cen.eu:en16931:2017") and resolves to En16931Cii.
            let expected_detected = match profile {
                ProfileId::XRechnung302Cii => Some(ProfileId::XRechnung302Cii),
                ProfileId::En16931Cii | ProfileId::FacturX1092En16931 => {
                    Some(ProfileId::En16931Cii)
                }
                ProfileId::En16931Ubl | ProfileId::XRechnung302Ubl | ProfileId::PeppolBis30 => None,
            };
            assert_eq!(parsed.detected_profile.profile_id, expected_detected);
            assert!(
                !parsed.has_warnings() && parsed.warning_count() == 0,
                "unexpected warnings on clean compiled CII for {fixture} ({profile}): {:?}",
                parsed.warnings
            );

            // Byte-for-byte re-compile idempotency.
            let recompiled = compiler.compile(&parsed.invoice, spec)?;
            assert_eq!(
                recompiled.xml_bytes, first.xml_bytes,
                "re-compiled CII XML is not byte-identical for {fixture} ({profile})"
            );
        }
    }

    Ok(())
}

#[test]
fn roundtrips_extended_canonical_fields_notes_buyer_contact_rounding_and_line_charge() -> TestResult
{
    let mut invoice = load_fixture("valid/02_multi_rate_allowances_charges.json")?;
    invoice.type_code = DocumentTypeCode::CorrectedInvoice; // 384
    invoice.notes[0].subject_code = Some("REG".to_owned());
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

    let compiled = compile_cii(&invoice, ProfileId::En16931Cii.spec())?;
    let parsed = parse_cii(&compiled.xml_bytes)?;

    assert_eq!(parsed.invoice, invoice);
    assert_eq!(
        serde_json::to_value(&parsed.invoice)?,
        serde_json::to_value(&invoice)?
    );
    assert!(parsed.warnings.is_empty());

    let recompiled = compile_cii(&parsed.invoice, ProfileId::En16931Cii.spec())?;
    assert_eq!(recompiled.xml_bytes, compiled.xml_bytes);
    Ok(())
}

#[test]
fn interop_arbitrary_namespace_prefixes_and_default_namespaces() -> TestResult {
    // Fixture 05 exercises all 4 CII namespaces including qdt:DateTimeString (BG-3).
    let original = load_fixture("valid/05_credit_note_381_preceding_ref.json")?;
    let xml = compiled_fixture_xml(
        "valid/05_credit_note_381_preceding_ref.json",
        ProfileId::XRechnung302Cii,
    )?;

    // 1. Rename every namespace prefix (rsm -> cii, ram -> a, qdt -> q, udt -> u).
    let renamed = xml
        .replace("xmlns:rsm=", "xmlns:cii=")
        .replace("xmlns:ram=", "xmlns:a=")
        .replace("xmlns:qdt=", "xmlns:q=")
        .replace("xmlns:udt=", "xmlns:u=")
        .replace("<rsm:", "<cii:")
        .replace("</rsm:", "</cii:")
        .replace("<ram:", "<a:")
        .replace("</ram:", "</a:")
        .replace("<qdt:", "<q:")
        .replace("</qdt:", "</q:")
        .replace("<udt:", "<u:")
        .replace("</udt:", "</u:");

    let parsed_renamed = parse_cii(renamed.as_bytes())?;
    assert_eq!(parsed_renamed.invoice, original);
    assert_eq!(
        parsed_renamed.detected_profile.profile_id,
        Some(ProfileId::XRechnung302Cii)
    );
    assert!(parsed_renamed.warnings.is_empty());

    // 2. Default namespace for rsm root elements + scoped default namespace for ram subtree.
    let default_ns_xml = xml
        .replace(
            "xmlns:rsm=\"urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100\"",
            "xmlns=\"urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100\"",
        )
        .replace("<rsm:", "<")
        .replace("</rsm:", "</")
        .replace(
            "<ram:GuidelineSpecifiedDocumentContextParameter>\n      <ram:ID>urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0</ram:ID>\n    </ram:GuidelineSpecifiedDocumentContextParameter>",
            "<GuidelineSpecifiedDocumentContextParameter xmlns=\"urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100\">\n      <ID>urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0</ID>\n    </GuidelineSpecifiedDocumentContextParameter>",
        );

    let parsed_default = parse_cii(default_ns_xml.as_bytes())?;
    assert_eq!(parsed_default.invoice, original);
    assert_eq!(
        parsed_default.detected_profile.profile_id,
        Some(ProfileId::XRechnung302Cii)
    );
    assert!(parsed_default.warnings.is_empty());
    Ok(())
}

#[test]
fn interop_utf8_bom_comments_cdata_and_entity_spacing() -> TestResult {
    let mut original = load_fixture("valid/01_standard_domestic_b2b.json")?;
    original.seller.name = "Nordlicht & Partner <EU> GmbH".to_owned();
    original.notes[0].text = "Price: 100 € — Mulțumim (A & B)".to_owned();

    let xml = String::from_utf8(compile_cii(&original, ProfileId::En16931Cii.spec())?.xml_bytes)?;

    // Inject UTF-8 BOM, XML comments, CDATA, and numeric character references around spaces.
    let with_extras = xml
        .replace(
            "<ram:Name>Nordlicht &amp; Partner &lt;EU&gt; GmbH</ram:Name>",
            "<ram:Name><!-- seller -->Nordlicht &amp; Partner &lt;EU&gt; GmbH</ram:Name>",
        )
        .replace(
            "<ram:Content>Price: 100 € — Mulțumim (A &amp; B)</ram:Content>",
            "<ram:Content><![CDATA[Price: 100 ]]>&#x20AC;<![CDATA[ — Mul]]>&#x021B;umim (A &amp; B)</ram:Content>",
        );

    let mut bom_bytes = vec![0xEF, 0xBB, 0xBF];
    bom_bytes.extend_from_slice(with_extras.as_bytes());

    let parsed = parse_cii(&bom_bytes)?;
    assert_eq!(parsed.invoice, original);
    assert!(parsed.warnings.is_empty());
    Ok(())
}

#[test]
fn interop_unmapped_optional_elements_and_repeated_blocks_emit_structured_warnings() -> TestResult {
    let original = load_fixture("valid/01_standard_domestic_b2b.json")?;
    let xml = compiled_fixture_xml("valid/01_standard_domestic_b2b.json", ProfileId::En16931Cii)?;

    // Inject valid optional unmodeled EN 16931 CII elements + a repeated payment means block.
    let enriched = xml
        .replace(
            "<ram:SellerAssignedID>SKU-GROWTH</ram:SellerAssignedID>",
            "<ram:SellerAssignedID>SKU-GROWTH</ram:SellerAssignedID><ram:BuyerAssignedID>BUYER-SKU-9</ram:BuyerAssignedID>",
        )
        .replace(
            "<ram:NetPriceProductTradePrice>",
            "<ram:GrossPriceProductTradePrice><ram:ChargeAmount>110.00</ram:ChargeAmount></ram:GrossPriceProductTradePrice><ram:NetPriceProductTradePrice>",
        )
        .replace(
            "<ram:LineOne>Musterstrasse 1</ram:LineOne>",
            "<ram:LineOne>Musterstrasse 1</ram:LineOne><ram:LineThree>Rear Courtyard</ram:LineThree>",
        )
        .replace(
            "<ram:BuyerOrderReferencedDocument>",
            "<ram:SpecifiedProcuringProject><ram:ID>PRJ-2026-42</ram:ID><ram:Name>Cloud Migration</ram:Name></ram:SpecifiedProcuringProject><ram:BuyerOrderReferencedDocument>",
        )
        .replace(
            "<ram:ActualDeliverySupplyChainEvent>",
            "<ram:ShipToTradeParty><ram:Name>Warehouse North</ram:Name></ram:ShipToTradeParty><ram:ActualDeliverySupplyChainEvent>",
        )
        .replace(
            "<ram:InvoiceCurrencyCode>EUR</ram:InvoiceCurrencyCode>",
            "<ram:InvoiceCurrencyCode>EUR</ram:InvoiceCurrencyCode><ram:PayeeTradeParty><ram:Name>Factoring Bank AG</ram:Name></ram:PayeeTradeParty>",
        )
        .replace(
            "</ram:SpecifiedTradeSettlementPaymentMeans>",
            "</ram:SpecifiedTradeSettlementPaymentMeans><ram:SpecifiedTradeSettlementPaymentMeans><ram:TypeCode>30</ram:TypeCode></ram:SpecifiedTradeSettlementPaymentMeans>",
        );

    let parsed = parse_cii(enriched.as_bytes())?;
    assert_eq!(parsed.invoice, original);
    assert!(parsed.has_warnings());

    let warning_xpaths: Vec<(&str, ParseWarningKind)> = parsed
        .warnings
        .iter()
        .map(|w| (w.xml_xpath.as_str(), w.kind))
        .collect();

    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        xp.ends_with("/SpecifiedTradeProduct[1]/BuyerAssignedID[1]")
            && *kind == ParseWarningKind::UnmappedElement
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        xp.ends_with("/SpecifiedLineTradeAgreement[1]/GrossPriceProductTradePrice[1]")
            && *kind == ParseWarningKind::UnmappedElement
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        xp.ends_with("/PostalTradeAddress[1]/LineThree[1]")
            && *kind == ParseWarningKind::UnmappedElement
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        xp.ends_with("/ApplicableHeaderTradeAgreement[1]/SpecifiedProcuringProject[1]")
            && *kind == ParseWarningKind::UnmappedElement
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        xp.ends_with("/ApplicableHeaderTradeDelivery[1]/ShipToTradeParty[1]")
            && *kind == ParseWarningKind::UnmappedElement
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        xp.ends_with("/ApplicableHeaderTradeSettlement[1]/PayeeTradeParty[1]")
            && *kind == ParseWarningKind::UnmappedElement
    }));
    assert!(warning_xpaths.iter().any(|(xp, kind)| {
        xp.ends_with("/ApplicableHeaderTradeSettlement[1]/SpecifiedTradeSettlementPaymentMeans[2]")
            && *kind == ParseWarningKind::RepeatedElementIgnored
    }));
    // Exactly 1 warning per skipped subtree (not flooded with child leaf warnings).
    assert_eq!(parsed.warning_count(), 7);
    Ok(())
}

#[test]
fn interop_unrecognized_cius_profile_preserves_raw_urn_and_emits_warning() -> TestResult {
    let xml = compiled_fixture_xml("valid/01_standard_domestic_b2b.json", ProfileId::En16931Cii)?
        .replace(
            "urn:cen.eu:en16931:2017",
            "urn:cen.eu:en16931:2017#conformant#urn:factur-x.eu:1p0:extended",
        );

    let parsed = parse_cii(xml.as_bytes())?;
    assert_eq!(parsed.detected_profile.profile_id, None);
    assert_eq!(
        parsed.detected_profile.customization_id,
        "urn:cen.eu:en16931:2017#conformant#urn:factur-x.eu:1p0:extended"
    );
    assert_eq!(parsed.warning_count(), 1);
    assert_eq!(
        parsed.warnings[0].kind,
        ParseWarningKind::UnrecognizedProfile
    );
    Ok(())
}

#[test]
fn interop_category_o_preserves_both_omitted_rate_and_explicit_zero_rate() -> TestResult {
    // 1. Omitted RateApplicablePercent -> None (EN 16931 / Factur-X BR-48).
    let base = load_fixture("valid/04_not_subject_to_vat_o.json")?;
    let xml_omitted = compiled_fixture_xml(
        "valid/04_not_subject_to_vat_o.json",
        ProfileId::FacturX1092En16931,
    )?;
    let parsed_omitted = parse_cii(xml_omitted.as_bytes())?;
    assert_eq!(parsed_omitted.invoice.lines[0].tax.rate_percent, None);
    assert_eq!(parsed_omitted.invoice.tax_breakdown[0].rate_percent, None);
    assert_eq!(parsed_omitted.invoice, base);

    // 2. Explicit 0.00 on BG-23 VAT breakdown -> Some("0.00") (XRechnung BR-DE-14), no silent coercion.
    let mut with_zero_rate = base;
    let zero_rate = Rate::from_str("0.00")?;
    with_zero_rate.tax_breakdown[0].rate_percent = Some(zero_rate);
    let compiled_zero = compile_cii(&with_zero_rate, ProfileId::XRechnung302Cii.spec())?;
    let parsed_zero = parse_cii(&compiled_zero.xml_bytes)?;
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
    Ok(())
}

#[test]
fn interop_reversed_dual_currency_tax_totals_empty_delivery_and_due_date_without_payment()
-> TestResult {
    // 1. Reversed BT-111 (RON) before BT-110 (EUR).
    let dual = load_fixture("valid/06_dual_currency_bt6_bt111.json")?;
    let xml = compiled_fixture_xml(
        "valid/06_dual_currency_bt6_bt111.json",
        ProfileId::En16931Cii,
    )?
    .replace(
        "<ram:TaxTotalAmount currencyID=\"EUR\">190.00</ram:TaxTotalAmount>\n        <ram:TaxTotalAmount currencyID=\"RON\">945.25</ram:TaxTotalAmount>",
        "<ram:TaxTotalAmount currencyID=\"RON\">945.25</ram:TaxTotalAmount>\n        <ram:TaxTotalAmount currencyID=\"EUR\">190.00</ram:TaxTotalAmount>",
    );
    let parsed_dual = parse_cii(xml.as_bytes())?;
    assert_eq!(parsed_dual.invoice, dual);

    // 2. due_date present with payment == None, and expanded empty ApplicableHeaderTradeDelivery.
    let mut no_payment = load_fixture("valid/01_standard_domestic_b2b.json")?;
    no_payment.delivery_date = None;
    no_payment.payment = None;
    let compiled = compile_cii(&no_payment, ProfileId::En16931Cii.spec())?;
    let expanded_delivery = String::from_utf8(compiled.xml_bytes)?.replace(
        "<ram:ApplicableHeaderTradeDelivery/>",
        "<ram:ApplicableHeaderTradeDelivery></ram:ApplicableHeaderTradeDelivery>",
    );
    let parsed = parse_cii(expanded_delivery.as_bytes())?;
    assert_eq!(parsed.invoice, no_payment);
    assert_eq!(parsed.invoice.payment, None);
    assert!(parsed.invoice.due_date.is_some());
    assert_eq!(parsed.invoice.delivery_date, None);
    Ok(())
}

#[test]
fn security_rejects_doctype_xxe_billion_laughs_and_custom_entities() -> TestResult {
    let valid = compiled_fixture_xml("valid/01_standard_domestic_b2b.json", ProfileId::En16931Cii)?;

    // 1. Simple DOCTYPE
    let doctype = valid.replacen(
        "<rsm:CrossIndustryInvoice",
        "<!DOCTYPE rsm:CrossIndustryInvoice SYSTEM \"cii.dtd\">\n<rsm:CrossIndustryInvoice",
        1,
    );
    assert_eq!(parse_cii(doctype.as_bytes()), Err(ParseError::ForbiddenDtd));

    // 2. XXE external file entity
    let xxe = valid.replacen(
        "<rsm:CrossIndustryInvoice",
        "<!DOCTYPE foo [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]>\n<rsm:CrossIndustryInvoice",
        1,
    );
    assert_eq!(parse_cii(xxe.as_bytes()), Err(ParseError::ForbiddenDtd));

    // 3. Billion Laughs entity expansion bomb
    let billion_laughs = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE lolz [
  <!ENTITY lol "lol">
  <!ENTITY lol2 "&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;">
  <!ENTITY lol3 "&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;">
]>
<rsm:CrossIndustryInvoice xmlns:rsm="urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100">&lol3;</rsm:CrossIndustryInvoice>"#;
    assert_eq!(
        parse_cii(billion_laughs.as_bytes()),
        Err(ParseError::ForbiddenDtd)
    );

    // 4. Custom entity reference in element text
    let custom_text_ent =
        valid.replace("<ram:ID>INV-2026-00001</ram:ID>", "<ram:ID>&xxe;</ram:ID>");
    assert_eq!(
        parse_cii(custom_text_ent.as_bytes()),
        Err(ParseError::ForbiddenEntity {
            name: "xxe".to_owned()
        })
    );

    // 5. Custom entity reference in attribute value
    let custom_attr_ent = valid.replace("unitCode=\"HUR\"", "unitCode=\"&xxe;\"");
    assert_eq!(
        parse_cii(custom_attr_ent.as_bytes()),
        Err(ParseError::ForbiddenEntity {
            name: "xxe".to_owned()
        })
    );

    // 6. Custom entity reference hidden inside a skipped unmapped element
    let hidden_ent = valid.replace(
        "<ram:BuyerOrderReferencedDocument>",
        "<ram:SpecifiedProcuringProject><ram:ID>&secret;</ram:ID></ram:SpecifiedProcuringProject><ram:BuyerOrderReferencedDocument>",
    );
    assert_eq!(
        parse_cii(hidden_ent.as_bytes()),
        Err(ParseError::ForbiddenEntity {
            name: "secret".to_owned()
        })
    );
    Ok(())
}

#[test]
fn security_rejects_invalid_utf8_and_non_utf8_encodings() -> TestResult {
    let valid = compiled_fixture_xml("valid/01_standard_domestic_b2b.json", ProfileId::En16931Cii)?;

    // Raw invalid UTF-8 bytes
    assert!(matches!(
        parse_cii(&[0x3C, 0xFF, 0xFE, 0x3E]),
        Err(ParseError::InvalidUtf8 { .. })
    ));

    // UTF-16 LE BOM
    assert_eq!(
        parse_cii(&[0xFF, 0xFE, 0x3C, 0x00]),
        Err(ParseError::UnsupportedEncoding {
            encoding: "UTF-16LE".to_owned()
        })
    );

    // UTF-16 BE BOM
    assert_eq!(
        parse_cii(&[0xFE, 0xFF, 0x00, 0x3C]),
        Err(ParseError::UnsupportedEncoding {
            encoding: "UTF-16BE".to_owned()
        })
    );

    // UTF-32 BE BOM
    assert_eq!(
        parse_cii(&[0x00, 0x00, 0xFE, 0xFF, 0x00]),
        Err(ParseError::UnsupportedEncoding {
            encoding: "UTF-32BE".to_owned()
        })
    );

    // XML declaration encoding="ISO-8859-1"
    let latin1 = valid.replace("encoding=\"UTF-8\"", "encoding=\"ISO-8859-1\"");
    assert_eq!(
        parse_cii(latin1.as_bytes()),
        Err(ParseError::UnsupportedEncoding {
            encoding: "ISO-8859-1".to_owned()
        })
    );
    Ok(())
}

#[test]
fn security_enforces_all_parse_limits_including_zero_bounds_without_underflow() -> TestResult {
    let valid = compiled_fixture_xml(
        "valid/02_multi_rate_allowances_charges.json",
        ProfileId::En16931Cii,
    )?;
    let bytes = valid.as_bytes();

    // 1. max_bytes (tight and zero)
    for max_bytes in [0, 64] {
        let limits = ParseLimits {
            max_bytes,
            ..ParseLimits::default()
        };
        assert_eq!(
            parse_cii_with_limits(bytes, &limits),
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
            parse_cii_with_limits(bytes, &limits),
            Err(ParseError::LimitExceeded {
                limit: ParseLimitKind::MaxDepth,
                actual: max_depth + 1,
                max: max_depth,
            })
        );
    }

    let deep_unmapped = valid.replace(
        "<ram:BuyerOrderReferencedDocument>",
        "<ram:SpecifiedProcuringProject><ram:A><ram:B><ram:C><ram:D><ram:E/></ram:D></ram:C></ram:B></ram:A></ram:SpecifiedProcuringProject><ram:BuyerOrderReferencedDocument>",
    );
    let depth_limits = ParseLimits {
        max_depth: 7,
        ..ParseLimits::default()
    };
    assert!(matches!(
        parse_cii_with_limits(deep_unmapped.as_bytes(), &depth_limits),
        Err(ParseError::LimitExceeded {
            limit: ParseLimitKind::MaxDepth,
            max: 7,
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
            parse_cii_with_limits(bytes, &limits),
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
            parse_cii_with_limits(bytes, &limits),
            Err(ParseError::LimitExceeded {
                limit: ParseLimitKind::MaxTextLen,
                max,
                ..
            }) if max == max_text_len
        ));
    }

    let chunked_text = valid.replace(
        "<ram:Content>Multi-rate VAT invoice with line allowance, document allowance, and freight charge.</ram:Content>",
        "<ram:Content>12345<![CDATA[67890]]>&amp;12345</ram:Content>",
    );
    let chunk_limits = ParseLimits {
        max_text_len: 12,
        ..ParseLimits::default()
    };
    assert!(matches!(
        parse_cii_with_limits(chunked_text.as_bytes(), &chunk_limits),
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
            parse_cii_with_limits(bytes, &limits),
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
fn rejects_wrong_root_malformed_xml_and_duplicate_critical_singletons() -> TestResult {
    let valid = compiled_fixture_xml("valid/01_standard_domestic_b2b.json", ProfileId::En16931Cii)?;

    // Wrong root (UBL Invoice)
    let ubl_root = b"<Invoice xmlns=\"urn:oasis:names:specification:ubl:schema:xsd:Invoice-2\"/>";
    assert!(matches!(
        parse_cii(ubl_root),
        Err(ParseError::UnexpectedRoot { .. })
    ));

    // Unbound root namespace
    let unbound_root = b"<CrossIndustryInvoice/>";
    assert!(matches!(
        parse_cii(unbound_root),
        Err(ParseError::UnexpectedRoot {
            namespace_uri: None,
            ..
        })
    ));

    // Undeclared namespace prefix
    let bad_prefix = valid.replace("<ram:ID>INV-2026-00001</ram:ID>", "<ghost:ID>1</ghost:ID>");
    assert!(matches!(
        parse_cii(bad_prefix.as_bytes()),
        Err(ParseError::MalformedXml { .. })
    ));

    // Truncated XML
    let truncated = valid.get(..valid.len() / 2).unwrap_or_default();
    assert!(matches!(
        parse_cii(truncated.as_bytes()),
        Err(ParseError::MalformedXml { .. })
    ));

    // Trailing second root element
    let trailing_root = format!("{valid}<extra/>");
    assert!(matches!(
        parse_cii(trailing_root.as_bytes()),
        Err(ParseError::MalformedXml { .. })
    ));

    // Duplicate critical singleton (invoice smuggling via second DuePayableAmount)
    let dup_payable = valid.replace(
        "<ram:DuePayableAmount>1190.00</ram:DuePayableAmount>",
        "<ram:DuePayableAmount>1190.00</ram:DuePayableAmount><ram:DuePayableAmount>1.00</ram:DuePayableAmount>",
    );
    assert!(matches!(
        parse_cii(dup_payable.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/totals/payable_amount",
            ..
        })
    ));
    Ok(())
}

#[test]
fn rejects_missing_or_invalid_tax_total_currency_id_decimals_dates_codes_and_required_fields()
-> TestResult {
    let valid = compiled_fixture_xml("valid/01_standard_domestic_b2b.json", ProfileId::En16931Cii)?;

    // Missing @currencyID on TaxTotalAmount (no silent defaulting)
    let missing_ccy = valid.replace(
        "<ram:TaxTotalAmount currencyID=\"EUR\">190.00</ram:TaxTotalAmount>",
        "<ram:TaxTotalAmount>190.00</ram:TaxTotalAmount>",
    );
    assert!(matches!(
        parse_cii(missing_ccy.as_bytes()),
        Err(ParseError::MissingField {
            field: "@currencyID",
            ..
        })
    ));

    // Unrecognized @currencyID on TaxTotalAmount (USD when BT-5=EUR and BT-6=None)
    let wrong_ccy = valid.replace(
        "<ram:TaxTotalAmount currencyID=\"EUR\">190.00</ram:TaxTotalAmount>",
        "<ram:TaxTotalAmount currencyID=\"USD\">190.00</ram:TaxTotalAmount>",
    );
    assert!(matches!(
        parse_cii(wrong_ccy.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "@currencyID",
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
            "<ram:DuePayableAmount>1190.00</ram:DuePayableAmount>",
            &format!("<ram:DuePayableAmount>{bad_money}</ram:DuePayableAmount>"),
        );
        assert!(
            matches!(
                parse_cii(mutated.as_bytes()),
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
        "<ram:RateApplicablePercent>19.00</ram:RateApplicablePercent>",
        "<ram:RateApplicablePercent>-19.00</ram:RateApplicablePercent>",
    );
    assert!(matches!(
        parse_cii(neg_rate.as_bytes()),
        Err(ParseError::InvalidValue { .. })
    ));

    // Malformed dates & unsupported date format
    for bad_date in [
        "<udt:DateTimeString format=\"102\">2026-10-15</udt:DateTimeString>",
        "<udt:DateTimeString format=\"102\">20260230</udt:DateTimeString>",
        "<udt:DateTimeString format=\"203\">202610150000</udt:DateTimeString>",
        "<udt:DateTimeString>20261015</udt:DateTimeString>",
    ] {
        let mutated = valid.replace(
            "<udt:DateTimeString format=\"102\">20261015</udt:DateTimeString>",
            bad_date,
        );
        assert!(
            matches!(
                parse_cii(mutated.as_bytes()),
                Err(ParseError::InvalidDate { .. })
            ),
            "expected InvalidDate for `{bad_date}`"
        );
    }

    // Invalid code lists & non-VAT TypeCode
    let bad_doc_type = valid.replace(
        "<ram:TypeCode>380</ram:TypeCode>",
        "<ram:TypeCode>999</ram:TypeCode>",
    );
    assert!(matches!(
        parse_cii(bad_doc_type.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/type_code",
            ..
        })
    ));

    let bad_vat_type = valid.replacen(
        "<ram:TypeCode>VAT</ram:TypeCode>",
        "<ram:TypeCode>GST</ram:TypeCode>",
        1,
    );
    assert!(matches!(
        parse_cii(bad_vat_type.as_bytes()),
        Err(ParseError::InvalidValue { .. })
    ));

    let bad_country = valid.replacen(
        "<ram:CountryID>DE</ram:CountryID>",
        "<ram:CountryID>ZZ</ram:CountryID>",
        1,
    );
    assert!(matches!(
        parse_cii(bad_country.as_bytes()),
        Err(ParseError::InvalidValue {
            field: "/seller/address/country_code",
            ..
        })
    ));

    // Missing mandatory fields
    let missing_id = valid.replace("<ram:ID>INV-2026-00001</ram:ID>", "");
    assert!(matches!(
        parse_cii(missing_id.as_bytes()),
        Err(ParseError::MissingField { field: "/id", .. })
    ));

    let missing_guideline = valid.replace(
        "<ram:GuidelineSpecifiedDocumentContextParameter>\n      <ram:ID>urn:cen.eu:en16931:2017</ram:ID>\n    </ram:GuidelineSpecifiedDocumentContextParameter>",
        "",
    );
    assert!(matches!(
        parse_cii(missing_guideline.as_bytes()),
        Err(ParseError::MissingField {
            field: "/detected_profile/customization_id",
            ..
        })
    ));
    Ok(())
}
