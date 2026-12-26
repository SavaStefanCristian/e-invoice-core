use compliance_tests::{OracleClient, minimal_non_pdfa_pdf_bytes, read_canonical_fixture_raw};
use e_invoice_pdf::{
    EmbeddedXmlAsset, FontFamily, HexColor, LayoutConfig, Locale, LogoAsset, LogoFormat, PageSize,
    PdfRenderer, RenderError, ShowColumns, TemplateId, TypstPdfRenderer, extract_embedded_xml,
};
use e_invoice_schema::{Invoice, ProfileId, ValidationTier, XmlCompiler};
use e_invoice_xml_cii::{CiiCompiler, parse_cii};
use lopdf::{Document, Object, ObjectId};

fn load_canonical_invoice(rel_path: &str) -> Invoice {
    let raw = read_canonical_fixture_raw(rel_path)
        .unwrap_or_else(|e| panic!("failed to read fixture `{rel_path}`: {e}"));
    serde_json::from_str(&raw)
        .unwrap_or_else(|e| panic!("failed to parse fixture `{rel_path}`: {e}"))
}

/// Minimal valid 1x1 opaque teal RGB PNG (69 bytes, IHDR + IDAT + IEND).
const SAMPLE_PNG_LOGO: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xE0, 0x2F, 0xCB, 0x03,
    0x00, 0x01, 0x8B, 0x00, 0xF4, 0x3C, 0xC5, 0x20, 0x2A, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

/// Valid minimal sandboxed SVG logo (no DOCTYPE, no script, no external refs).
const SAMPLE_SVG_LOGO: &[u8] =
    br##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="40" viewBox="0 0 120 40">
  <rect x="2" y="2" width="116" height="36" rx="6" fill="#0F766E"/>
  <circle cx="24" cy="20" r="10" fill="#FFFFFF"/>
  <rect x="44" y="14" width="58" height="12" rx="3" fill="#FFFFFF"/>
</svg>"##;

#[derive(Debug)]
struct InspectedHybridPdf {
    xml_bytes: Vec<u8>,
    page_count: usize,
    xmp_packet: String,
}

/// Independently inspects a hybrid PDF/A-3b file using `lopdf` and extracts the embedded XML.
fn inspect_and_extract_hybrid_pdf(
    pdf_bytes: &[u8],
    expected_filename: &str,
    expected_af_relationship: &str,
    expected_conformance_level: &str,
    expected_fx_version: &str,
) -> InspectedHybridPdf {
    let doc = Document::load_mem(pdf_bytes).expect("PDF must parse cleanly in lopdf");

    // 1. ISO 19005-3 §6.1.2 binary header mark (>= 4 bytes >= 128)
    assert!(
        doc.binary_mark.len() >= 4 && doc.binary_mark.iter().all(|&b| b >= 128),
        "expected >= 4 binary mark bytes >= 128, got {:?}",
        doc.binary_mark
    );

    // 2. ISO 19005-3 §6.1.3 trailer /ID array of 2 byte strings
    let id_arr = doc
        .trailer
        .get(b"ID")
        .expect("trailer /ID")
        .as_array()
        .expect("trailer /ID array");
    assert_eq!(id_arr.len(), 2, "trailer /ID must have 2 elements");

    let catalog_id = doc
        .trailer
        .get(b"Root")
        .expect("trailer /Root")
        .as_reference()
        .expect("/Root reference");
    let catalog = doc.get_dictionary(catalog_id).expect("catalog dict");

    // 3. Page count from /Pages /Count
    let pages_id = catalog
        .get(b"Pages")
        .expect("catalog /Pages")
        .as_reference()
        .expect("/Pages ref");
    let pages_dict = doc.get_dictionary(pages_id).expect("/Pages dict");
    let page_count = usize::try_from(
        pages_dict
            .get(b"Count")
            .expect("/Pages /Count")
            .as_i64()
            .expect("/Count integer"),
    )
    .expect("non-negative page count");

    // 4. ISO 19005-3 §6.2.4 /OutputIntents present
    let output_intents = catalog
        .get(b"OutputIntents")
        .expect("catalog /OutputIntents");
    let intents_arr = match output_intents {
        Object::Array(a) => a,
        Object::Reference(id) => doc
            .get_object(*id)
            .expect("indirect /OutputIntents")
            .as_array()
            .expect("/OutputIntents array"),
        other => panic!("unexpected /OutputIntents object: {other:?}"),
    };
    assert!(
        !intents_arr.is_empty(),
        "catalog /OutputIntents must not be empty"
    );

    // 5. Catalog /AF array -> /Filespec
    let af_arr = catalog
        .get(b"AF")
        .expect("catalog /AF")
        .as_array()
        .expect("catalog /AF array");
    assert!(
        !af_arr.is_empty(),
        "catalog /AF must reference embedded XML filespec"
    );
    let af_filespec_id = af_arr[0]
        .as_reference()
        .expect("/AF[0] must be a Filespec reference");

    // 6. Catalog /Names -> /EmbeddedFiles -> /Names name tree
    let names_dict = match catalog.get(b"Names").expect("catalog /Names") {
        Object::Dictionary(d) => d,
        Object::Reference(id) => doc.get_dictionary(*id).expect("indirect /Names dict"),
        other => panic!("unexpected /Names object: {other:?}"),
    };
    let ef_tree = match names_dict
        .get(b"EmbeddedFiles")
        .expect("/Names /EmbeddedFiles")
    {
        Object::Dictionary(d) => d,
        Object::Reference(id) => doc
            .get_dictionary(*id)
            .expect("indirect /EmbeddedFiles dict"),
        other => panic!("unexpected /EmbeddedFiles object: {other:?}"),
    };
    let ef_names = ef_tree
        .get(b"Names")
        .expect("/EmbeddedFiles /Names")
        .as_array()
        .expect("/EmbeddedFiles /Names array");

    let mut tree_filespec_id: Option<ObjectId> = None;
    for pair in ef_names.as_chunks::<2>().0 {
        if let [Object::String(k, _), Object::Reference(id)] = pair
            && k.as_slice() == expected_filename.as_bytes()
        {
            tree_filespec_id = Some(*id);
        }
    }
    let tree_filespec_id = tree_filespec_id
        .unwrap_or_else(|| panic!("expected `{expected_filename}` in /Names/EmbeddedFiles tree"));
    assert_eq!(
        tree_filespec_id, af_filespec_id,
        "/AF and /Names/EmbeddedFiles must reference the exact same /Filespec object"
    );

    // 7. Verify /Filespec and /EmbeddedFile stream metadata
    let filespec = doc
        .get_dictionary(af_filespec_id)
        .expect("Filespec dictionary");
    assert_eq!(
        filespec
            .get(b"Type")
            .expect("/Type")
            .as_name()
            .expect("name"),
        b"Filespec"
    );
    assert_eq!(
        filespec.get(b"F").expect("/F").as_str().expect("str"),
        expected_filename.as_bytes()
    );
    assert_eq!(
        filespec.get(b"UF").expect("/UF").as_str().expect("str"),
        expected_filename.as_bytes()
    );
    assert_eq!(
        filespec
            .get(b"AFRelationship")
            .expect("/AFRelationship")
            .as_name()
            .expect("name"),
        expected_af_relationship.as_bytes()
    );
    assert!(
        !filespec
            .get(b"Desc")
            .expect("/Desc")
            .as_str()
            .expect("str")
            .is_empty(),
        "/Filespec /Desc must be non-empty"
    );

    let ef_dict = filespec
        .get(b"EF")
        .expect("/Filespec /EF")
        .as_dict()
        .expect("/EF dict");
    let stream_id = ef_dict
        .get(b"F")
        .expect("/EF /F")
        .as_reference()
        .expect("/EF /F reference");
    assert_eq!(
        ef_dict
            .get(b"UF")
            .expect("/EF /UF")
            .as_reference()
            .expect("/EF /UF reference"),
        stream_id
    );

    let ef_stream = doc
        .get_object(stream_id)
        .expect("EmbeddedFile object")
        .as_stream()
        .expect("EmbeddedFile stream");
    assert_eq!(
        ef_stream
            .dict
            .get(b"Type")
            .expect("/Type")
            .as_name()
            .expect("name"),
        b"EmbeddedFile"
    );
    assert_eq!(
        ef_stream
            .dict
            .get(b"Subtype")
            .expect("/Subtype")
            .as_name()
            .expect("name"),
        b"text/xml"
    );

    let xml_bytes = if ef_stream.is_compressed() {
        ef_stream
            .decompressed_content()
            .expect("decompress embedded XML stream")
    } else {
        ef_stream.content.clone()
    };

    let params = ef_stream
        .dict
        .get(b"Params")
        .expect("/EmbeddedFile /Params")
        .as_dict()
        .expect("/Params dict");
    let recorded_size = params
        .get(b"Size")
        .expect("/Params /Size")
        .as_i64()
        .expect("/Size int");
    assert_eq!(
        recorded_size,
        i64::try_from(xml_bytes.len()).expect("len"),
        "/Params /Size must equal uncompressed XML byte length"
    );
    let mod_date = std::str::from_utf8(
        params
            .get(b"ModDate")
            .expect("/Params /ModDate")
            .as_str()
            .expect("/ModDate string"),
    )
    .expect("ASCII ModDate");
    assert!(
        mod_date.starts_with("D:") && mod_date.ends_with('Z'),
        "unexpected /Params /ModDate `{mod_date}`"
    );

    // 8. Verify uncompressed /Metadata XMP packet & Factur-X extension schema
    let meta_id = catalog
        .get(b"Metadata")
        .expect("catalog /Metadata")
        .as_reference()
        .expect("/Metadata ref");
    let meta_stream = doc
        .get_object(meta_id)
        .expect("Metadata object")
        .as_stream()
        .expect("Metadata stream");
    assert!(
        !meta_stream.is_compressed() && meta_stream.dict.get(b"Filter").is_err(),
        "ISO 19005-3 requires /Metadata XMP stream to be uncompressed"
    );
    let xmp_packet =
        String::from_utf8(meta_stream.content.clone()).expect("XMP metadata must be UTF-8");

    assert_eq!(
        xmp_packet.matches("<pdfaExtension:schemas").count(),
        1,
        "XMP must contain exactly ONE pdfaExtension:schemas element:\n{xmp_packet}"
    );
    assert!(xmp_packet.contains("http://www.aiim.org/pdfa/ns/extension/"));
    assert!(xmp_packet.contains("http://www.aiim.org/pdfa/ns/schema#"));
    assert!(xmp_packet.contains("http://www.aiim.org/pdfa/ns/property#"));
    assert!(xmp_packet.contains("urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#"));
    assert!(xmp_packet.contains("<fx:DocumentType>INVOICE</fx:DocumentType>"));
    assert!(xmp_packet.contains(&format!(
        "<fx:DocumentFileName>{expected_filename}</fx:DocumentFileName>"
    )));
    assert!(xmp_packet.contains(&format!(
        "<fx:ConformanceLevel>{expected_conformance_level}</fx:ConformanceLevel>"
    )));
    assert!(xmp_packet.contains(&format!("<fx:Version>{expected_fx_version}</fx:Version>")));

    InspectedHybridPdf {
        xml_bytes,
        page_count,
        xmp_packet,
    }
}

fn assert_verapdf_3b_valid(
    oracle: &OracleClient,
    label: &str,
    profile: ProfileId,
    pdf_bytes: &[u8],
) {
    let res = oracle
        .validate_pdfa3_detailed(profile, pdf_bytes)
        .unwrap_or_else(|err| panic!("{label}: veraPDF call failed for {profile}: {err}"));

    assert_eq!(
        res.http_status, 200,
        "{label}: expected HTTP 200 from veraPDF"
    );
    assert!(
        res.report.is_valid(),
        "{label}: expected PDF/A-3b valid for {profile}, failed_rules={}, diagnostics: {:?}",
        res.summary.failed_rules,
        res.report.diagnostics
    );
    assert!(res.summary.compliant, "{label}: expected veraPDF compliant");
    assert_eq!(
        res.summary.failed_rules, 0,
        "{label}: failed_rules must be 0"
    );
    assert_eq!(
        res.summary.failed_checks, 0,
        "{label}: failed_checks must be 0"
    );
    assert_eq!(res.report.tier, ValidationTier::PdfA3VeraPdf);
    assert!(res.report.diagnostics.is_empty());
}

#[test]
fn all_six_golden_fixtures_produce_deterministic_verapdf_and_kosit_compliant_facturx_pdfs() {
    let oracle = OracleClient::from_env().expect("oracle client");
    let renderer = TypstPdfRenderer::new().expect("renderer init");
    let profile = ProfileId::FacturX1092En16931;
    let spec = profile.spec();
    let hybrid = spec.hybrid_config.expect("Factur-X hybrid config");
    let layout = LayoutConfig::default();

    for fixture in [
        "valid/01_standard_domestic_b2b.json",
        "valid/02_multi_rate_allowances_charges.json",
        "valid/03_eu_reverse_charge_ae.json",
        "valid/04_not_subject_to_vat_o.json",
        "valid/05_credit_note_381_preceding_ref.json",
        "valid/06_dual_currency_bt6_bt111.json",
    ] {
        let invoice = load_canonical_invoice(fixture);
        let compiled = CiiCompiler::new()
            .compile(&invoice, spec)
            .unwrap_or_else(|err| panic!("{fixture}: CII compile failed: {err}"));
        let attachment =
            EmbeddedXmlAsset::from_compiled_xml(&compiled, spec).expect("embedded XML asset");

        // 1. Render twice and assert byte-identical determinism for BOTH PDF and SVG.
        let pdf_a = renderer
            .render_pdfa3(&invoice, &layout, &attachment)
            .unwrap_or_else(|err| panic!("{fixture}: render_pdfa3 (1) failed: {err}"));
        let pdf_b = renderer
            .render_pdfa3(&invoice, &layout, &attachment)
            .unwrap_or_else(|err| panic!("{fixture}: render_pdfa3 (2) failed: {err}"));
        assert_eq!(
            pdf_a, pdf_b,
            "{fixture}: rendered PDF/A-3b must be byte-identical across repeated renders"
        );

        let svg_a = renderer
            .render_svg(&invoice, &layout)
            .unwrap_or_else(|err| panic!("{fixture}: render_svg (1) failed: {err}"));
        let svg_b = renderer
            .render_svg(&invoice, &layout)
            .unwrap_or_else(|err| panic!("{fixture}: render_svg (2) failed: {err}"));
        assert_eq!(
            svg_a, svg_b,
            "{fixture}: rendered SVG pages must be byte-identical across repeated renders"
        );

        // 2. Live veraPDF ISO 19005-3 (PDF/A-3b) validation
        assert_verapdf_3b_valid(&oracle, fixture, profile, &pdf_a);

        // 3. Independent black-box XML extraction + page parity + XMP verification
        let inspected = inspect_and_extract_hybrid_pdf(
            &pdf_a,
            hybrid.embedded_filename,
            hybrid.af_relationship,
            hybrid.conformance_level,
            hybrid.fx_version,
        );
        assert_eq!(
            svg_a.len(),
            inspected.page_count,
            "{fixture}: SVG page count must equal PDF page count"
        );
        assert!(
            svg_a.iter().all(|s| s.starts_with("<svg")),
            "{fixture}: every SVG page must start with <svg"
        );
        assert!(
            !inspected.xmp_packet.is_empty(),
            "{fixture}: XMP packet must be non-empty"
        );
        assert_eq!(
            inspected.xml_bytes, compiled.xml_bytes,
            "{fixture}: extracted XML must match compiled CII XML byte-for-byte"
        );

        // 3b. Bounded public extraction API parity & Factur-X XMP profile refinement
        let extracted = extract_embedded_xml(&pdf_a)
            .unwrap_or_else(|err| panic!("{fixture}: extract_embedded_xml failed: {err}"));
        assert_eq!(extracted.filename, hybrid.embedded_filename);
        assert_eq!(extracted.xml_bytes, compiled.xml_bytes);
        assert_eq!(
            extracted.af_relationship.as_deref(),
            Some(hybrid.af_relationship)
        );
        assert_eq!(
            extracted.xmp_conformance_level.as_deref(),
            Some(hybrid.conformance_level)
        );
        assert_eq!(extracted.xmp_fx_version.as_deref(), Some(hybrid.fx_version));
        let mut parsed = parse_cii(&extracted.xml_bytes)
            .unwrap_or_else(|err| panic!("{fixture}: parse_cii failed on extracted XML: {err}"));
        extracted.refine_detected_profile(&mut parsed.detected_profile);
        assert_eq!(
            parsed.detected_profile.profile_id,
            Some(ProfileId::FacturX1092En16931)
        );
        assert_eq!(parsed.invoice, invoice);

        // 4. Live kosit-facturx (:8082) validation of the extracted XML
        let kosit = oracle
            .validate_xml_detailed(profile, &inspected.xml_bytes, Some(&compiled.source_map))
            .unwrap_or_else(|err| panic!("{fixture}: KoSIT call failed on extracted XML: {err}"));
        assert_eq!(
            kosit.http_status, 200,
            "{fixture}: expected HTTP 200 from kosit-facturx, diagnostics: {:?}",
            kosit.report.diagnostics
        );
        assert!(
            kosit.report.is_valid(),
            "{fixture}: expected extracted XML valid in kosit-facturx: {:?}",
            kosit.report.diagnostics
        );
        assert_eq!(
            kosit.kosit_report.matched_scenario.as_deref(),
            Some(spec.kosit_scenario_for(invoice.type_code))
        );
    }
}

#[test]
fn all_templates_eu_locales_fonts_diacritics_and_logos_pass_verapdf_and_kosit() {
    let oracle = OracleClient::from_env().expect("oracle client");
    let renderer = TypstPdfRenderer::new().expect("renderer init");
    let profile = ProfileId::FacturX1092En16931;
    let spec = profile.spec();
    let hybrid = spec.hybrid_config.expect("Factur-X hybrid config");

    // Enrich synthetic fixture with German, French, and Romanian diacritics (incl. ș/ț/ă/â/î).
    let mut invoice = load_canonical_invoice("valid/01_standard_domestic_b2b.json");
    invoice.seller.name = "Nordlicht Großhandel GmbH — Société & București".to_owned();
    invoice.seller.address.line1 = Some("Strada Ștefan cel Mare 14, München".to_owned());
    invoice.buyer.name = "Atelier Lumière & Constanța SA".to_owned();
    invoice.lines[0].item.name =
        "Consultanță tehnică, îngrijire și dezvoltare software (überprüfung)".to_owned();
    invoice.notes[0].text =
        "Mulțumim! Timișoara / Brașov — Façade & œuvre — Grüße aus Köln (€ / £).".to_owned();

    let compiled = CiiCompiler::new()
        .compile(&invoice, spec)
        .expect("compile CII with EU diacritics");
    let attachment =
        EmbeddedXmlAsset::from_compiled_xml(&compiled, spec).expect("embedded XML asset");

    let png_logo = LogoAsset::new(LogoFormat::Png, SAMPLE_PNG_LOGO.to_vec()).expect("PNG logo");
    let svg_logo = LogoAsset::new(LogoFormat::Svg, SAMPLE_SVG_LOGO.to_vec()).expect("SVG logo");

    // Cover every template (3), every EU locale (6), every bundled font (3), PNG + SVG logos,
    // A4 + Letter, and show_columns variations.
    let configs = [
        (
            "classic-eu / ro / Inter / PNG logo",
            LayoutConfig {
                template_id: TemplateId::ClassicEu,
                locale: Locale::Ro,
                primary_color: HexColor::new("#1E3A8A").expect("hex"),
                accent_color: HexColor::new("#0F766E").expect("hex"),
                font_family: FontFamily::Inter,
                logo: Some(png_logo),
                page_size: PageSize::A4,
                show_columns: ShowColumns::default(),
                footer_lines: vec![
                    "Nordlicht Großhandel GmbH · București · România".to_owned(),
                    "TVA / MwSt. / TVA — Document generat determinist".to_owned(),
                ],
            },
        ),
        (
            "modern-minimal / de / IBMPlexSans / SVG logo",
            LayoutConfig {
                template_id: TemplateId::ModernMinimal,
                locale: Locale::De,
                primary_color: HexColor::new("#111827").expect("hex"),
                accent_color: HexColor::new("#B45309").expect("hex"),
                font_family: FontFamily::IBMPlexSans,
                logo: Some(svg_logo),
                page_size: PageSize::A4,
                show_columns: ShowColumns {
                    sku: false,
                    unit: true,
                    vat_rate: true,
                    discount: false,
                },
                footer_lines: vec![
                    "Straße des 17. Juni · München · USt-IdNr. DE999999999".to_owned(),
                ],
            },
        ),
        (
            "compact-b2b / fr / LiberationSans / Letter",
            LayoutConfig {
                template_id: TemplateId::CompactB2b,
                locale: Locale::Fr,
                primary_color: HexColor::new("#0F172A").expect("hex"),
                accent_color: HexColor::new("#2563EB").expect("hex"),
                font_family: FontFamily::LiberationSans,
                logo: None,
                page_size: PageSize::Letter,
                show_columns: ShowColumns::default(),
                footer_lines: vec!["Société d'ingénierie — Façade & œuvre — Paris".to_owned()],
            },
        ),
        (
            "classic-eu / nl / IBMPlexSans",
            LayoutConfig {
                template_id: TemplateId::ClassicEu,
                locale: Locale::Nl,
                font_family: FontFamily::IBMPlexSans,
                ..LayoutConfig::default()
            },
        ),
        (
            "modern-minimal / es / LiberationSans",
            LayoutConfig {
                template_id: TemplateId::ModernMinimal,
                locale: Locale::Es,
                font_family: FontFamily::LiberationSans,
                ..LayoutConfig::default()
            },
        ),
        (
            "compact-b2b / en / Inter",
            LayoutConfig {
                template_id: TemplateId::CompactB2b,
                locale: Locale::En,
                font_family: FontFamily::Inter,
                ..LayoutConfig::default()
            },
        ),
    ];

    for (label, layout) in &configs {
        let pdf = renderer
            .render_pdfa3(&invoice, layout, &attachment)
            .unwrap_or_else(|err| panic!("{label}: render_pdfa3 failed: {err}"));
        let svgs = renderer
            .render_svg(&invoice, layout)
            .unwrap_or_else(|err| panic!("{label}: render_svg failed: {err}"));

        assert_verapdf_3b_valid(&oracle, label, profile, &pdf);

        let inspected = inspect_and_extract_hybrid_pdf(
            &pdf,
            hybrid.embedded_filename,
            hybrid.af_relationship,
            hybrid.conformance_level,
            hybrid.fx_version,
        );
        assert_eq!(
            svgs.len(),
            inspected.page_count,
            "{label}: SVG/PDF page mismatch"
        );
        assert_eq!(
            inspected.xml_bytes, compiled.xml_bytes,
            "{label}: extracted XML mismatch"
        );

        let kosit = oracle
            .validate_xml_detailed(profile, &inspected.xml_bytes, Some(&compiled.source_map))
            .unwrap_or_else(|err| panic!("{label}: kosit-facturx failed: {err}"));
        assert_eq!(kosit.http_status, 200);
        assert!(kosit.report.is_valid());
    }
}

#[test]
fn xrechnung_cii_and_en16931_cii_hybrid_pdfs_pass_verapdf_and_kosit_and_ubl_is_rejected() {
    let oracle = OracleClient::from_env().expect("oracle client");
    let renderer = TypstPdfRenderer::new().expect("renderer init");
    let invoice = load_canonical_invoice("valid/02_multi_rate_allowances_charges.json");
    let layout = LayoutConfig {
        template_id: TemplateId::ClassicEu,
        locale: Locale::De,
        ..LayoutConfig::default()
    };

    for profile in [ProfileId::XRechnung302Cii, ProfileId::En16931Cii] {
        let spec = profile.spec();
        let hybrid = spec.hybrid_config.expect("CII hybrid config");
        let compiled = CiiCompiler::new()
            .compile(&invoice, spec)
            .unwrap_or_else(|err| panic!("{profile}: CII compile failed: {err}"));
        let attachment =
            EmbeddedXmlAsset::from_compiled_xml(&compiled, spec).expect("embedded XML asset");

        let pdf_1 = renderer
            .render_pdfa3(&invoice, &layout, &attachment)
            .unwrap_or_else(|err| panic!("{profile}: render_pdfa3 failed: {err}"));
        let pdf_2 = renderer
            .render_pdfa3(&invoice, &layout, &attachment)
            .unwrap_or_else(|err| panic!("{profile}: second render_pdfa3 failed: {err}"));
        assert_eq!(pdf_1, pdf_2, "{profile}: deterministic PDF output required");

        assert_verapdf_3b_valid(&oracle, profile.as_str(), profile, &pdf_1);

        let inspected = inspect_and_extract_hybrid_pdf(
            &pdf_1,
            hybrid.embedded_filename,
            hybrid.af_relationship,
            hybrid.conformance_level,
            hybrid.fx_version,
        );
        assert_eq!(inspected.xml_bytes, compiled.xml_bytes);

        let extracted = extract_embedded_xml(&pdf_1)
            .unwrap_or_else(|err| panic!("{profile}: extract_embedded_xml failed: {err}"));
        assert_eq!(extracted.filename, hybrid.embedded_filename);
        assert_eq!(extracted.xml_bytes, compiled.xml_bytes);
        let mut parsed = parse_cii(&extracted.xml_bytes)
            .unwrap_or_else(|err| panic!("{profile}: parse_cii failed: {err}"));
        extracted.refine_detected_profile(&mut parsed.detected_profile);
        let expected_refined = match profile {
            ProfileId::En16931Cii => ProfileId::FacturX1092En16931,
            other => other,
        };
        assert_eq!(parsed.detected_profile.profile_id, Some(expected_refined));
        assert_eq!(parsed.invoice, invoice);

        let kosit = oracle
            .validate_xml_detailed(profile, &inspected.xml_bytes, Some(&compiled.source_map))
            .unwrap_or_else(|err| panic!("{profile}: KoSIT failed on extracted XML: {err}"));
        assert_eq!(
            kosit.http_status, 200,
            "{profile}: expected HTTP 200 from kosit-xrechnung, diagnostics: {:?}",
            kosit.report.diagnostics
        );
        assert!(kosit.report.is_valid());
        assert_eq!(
            kosit.kosit_report.matched_scenario.as_deref(),
            Some(spec.kosit_scenario_for(invoice.type_code))
        );
    }

    // All UBL profiles have `hybrid_config: None` and must return RenderError::HybridPdfUnsupported.
    for ubl_profile in [
        ProfileId::En16931Ubl,
        ProfileId::XRechnung302Ubl,
        ProfileId::PeppolBis30,
    ] {
        let err = EmbeddedXmlAsset::from_hybrid_spec(
            ubl_profile,
            ubl_profile.spec().hybrid_config,
            b"<Invoice/>".to_vec(),
        )
        .expect_err("UBL profile must reject hybrid PDF");
        assert_eq!(
            err,
            RenderError::HybridPdfUnsupported {
                profile: ubl_profile
            }
        );
    }
}

#[test]
fn raw_pdf_logo_input_is_rejected_with_unsupported_asset_format() {
    let renderer = TypstPdfRenderer::new().expect("renderer init");
    let invoice = load_canonical_invoice("valid/01_standard_domestic_b2b.json");
    let spec = ProfileId::FacturX1092En16931.spec();
    let compiled = CiiCompiler::new().compile(&invoice, spec).expect("CII");
    let attachment = EmbeddedXmlAsset::from_compiled_xml(&compiled, spec).expect("asset");

    let raw_pdf = minimal_non_pdfa_pdf_bytes();
    assert!(matches!(
        LogoAsset::from_bytes(raw_pdf.clone()),
        Err(RenderError::UnsupportedAssetFormat { .. })
    ));

    // Even if a caller bypasses constructors and supplies raw PDF bytes inside LayoutConfig,
    // both `render_pdfa3` and `render_svg` reject it with `UnsupportedAssetFormat`.
    let poisoned_layout = LayoutConfig {
        logo: Some(LogoAsset {
            format: LogoFormat::Png,
            bytes: raw_pdf,
        }),
        ..LayoutConfig::default()
    };

    assert!(matches!(
        renderer.render_pdfa3(&invoice, &poisoned_layout, &attachment),
        Err(RenderError::UnsupportedAssetFormat { .. })
    ));
    assert!(matches!(
        renderer.render_svg(&invoice, &poisoned_layout),
        Err(RenderError::UnsupportedAssetFormat { .. })
    ));
}
