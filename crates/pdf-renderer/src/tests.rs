use std::fs;
use std::path::Path;
use std::str::FromStr;
use std::sync::mpsc;
use std::time::Duration;

use e_invoice_schema::{
    CurrencyCode, Invoice, Money, ProfileId, Quantity, Rate, UnitPrice, XmlCompiler,
};
use e_invoice_xml_cii::CiiCompiler;
use jiff::civil::Date;
use lopdf::{Document, Object};
use typst::World;
use typst::diag::FileError;
use typst::syntax::package::{PackageSpec, PackageVersion};
use typst::syntax::{RootedPath, VirtualPath, VirtualRoot};
use typst::text::{FontVariant, FontWeight};

use crate::fonts::BundledFonts;
use crate::format::{
    escape_typst_string, format_date, format_money, format_quantity, format_rate, format_unit_price,
};
use crate::template::generate_typst_source;
use crate::world::VirtualWorld;
use crate::xmp::{
    FACTURX_XMP_NAMESPACE, PDFA_EXTENSION_NS, PDFA_PROPERTY_NS, PDFA_SCHEMA_NS, merge_facturx_xmp,
};
use crate::{
    CRATE_VERSION, EmbeddedXmlAsset, FontFamily, HexColor, LayoutConfig, Locale, LogoAsset,
    LogoFormat, MAX_LOGO_BYTES, PageSize, PdfRenderer, RenderError, RenderLimits, ShowColumns,
    TemplateId, TypstPdfRenderer, layout_config_json_schema,
};

fn load_fixture(rel: &str) -> Invoice {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join(rel);
    let raw = fs::read_to_string(&path).expect("read fixture");
    serde_json::from_str(&raw).expect("parse fixture")
}

/// Minimal valid 1x1 opaque RGB PNG.
const VALID_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xE0, 0x2F, 0xCB, 0x03,
    0x00, 0x01, 0x8B, 0x00, 0xF4, 0x3C, 0xC5, 0x20, 0x2A, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

const VALID_SVG: &[u8] =
    br##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="32" viewBox="0 0 80 32">
  <defs><linearGradient id="g1"><stop offset="0%" stop-color="#0F766E"/></linearGradient></defs>
  <rect x="0" y="0" width="80" height="32" fill="url(#g1)"/>
  <use href="#g1"/>
</svg>"##;

#[test]
fn crate_version_is_non_empty() {
    assert!(!CRATE_VERSION.is_empty());
}

#[test]
fn bundled_fonts_cover_all_families_weights_and_eu_diacritics() {
    let fonts = BundledFonts::global().expect("load bundled fonts");
    let book = fonts.book();

    for family in FontFamily::all() {
        let key = family.typst_family_name().to_lowercase();
        assert!(
            book.contains_family(&key),
            "bundled font book missing family `{}`",
            family.typst_family_name()
        );
        let regular_idx = book
            .select(
                &key,
                FontVariant {
                    weight: FontWeight::REGULAR,
                    ..FontVariant::default()
                },
            )
            .expect("Regular face");
        let bold_idx = book
            .select(
                &key,
                FontVariant {
                    weight: FontWeight::BOLD,
                    ..FontVariant::default()
                },
            )
            .expect("Bold face");
        assert_ne!(
            regular_idx,
            bold_idx,
            "{} must have distinct Regular and Bold faces",
            family.typst_family_name()
        );
    }

    // Verify full EU Latin Extended + Romanian comma-below + currency glyph coverage on every face.
    let required_chars = concat!(
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
        "äöüßÄÖÜẞ",           // German
        "éèêëàâçîïôùûœ«»",    // French
        "șȘțȚăĂâÂîÎ",         // Romanian (comma-below U+0219/U+0218/U+021B/U+021A)
        "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ", // Polish
        "čďĺľňŕšťžČĎĹĽŇŔŠŤŽ", // Slovak
        "áéíóúñ¿¡ÁÉÍÓÚÑ",     // Spanish
        "€£$—–·"              // Currencies & punctuation
    );

    for font in fonts.all_fonts() {
        let info = font.info();
        for ch in required_chars.chars() {
            assert!(
                info.coverage.contains(u32::from(ch)),
                "bundled font `{}` (weight {:?}) missing glyph U+{:04X} (`{ch}`)",
                info.family,
                info.variant.weight,
                u32::from(ch)
            );
        }
    }
}

#[test]
fn layout_config_json_roundtrip_and_schema_validation() {
    let logo = LogoAsset::from_bytes(VALID_PNG.to_vec()).expect("valid PNG");
    let cfg = LayoutConfig {
        template_id: TemplateId::ModernMinimal,
        locale: Locale::Ro,
        primary_color: HexColor::new("#1a2b3c").expect("hex"),
        accent_color: HexColor::new("#0f766e").expect("hex"),
        font_family: FontFamily::IBMPlexSans,
        logo: Some(logo),
        page_size: PageSize::Letter,
        show_columns: ShowColumns {
            sku: false,
            unit: true,
            vat_rate: true,
            discount: false,
        },
        footer_lines: vec!["Line 1".to_owned(), "Line 2".to_owned()],
    };
    assert_eq!(cfg.primary_color.as_str(), "#1A2B3C");
    cfg.validate().expect("valid config");

    let json = serde_json::to_string_pretty(&cfg).expect("serialize");
    let parsed: LayoutConfig = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed, cfg);

    // Unknown field must be rejected.
    let bad_json = r#"{"template_id":"classic-eu","unknown":true}"#;
    assert!(serde_json::from_str::<LayoutConfig>(bad_json).is_err());

    // Invalid hex color rejected.
    assert!(HexColor::new("#FFF").is_err());
    assert!(HexColor::new("123456").is_err());
    assert!(HexColor::new("#12345G").is_err());

    // Footer bounds enforced.
    let too_many = LayoutConfig {
        footer_lines: vec!["a".to_owned(); 5],
        ..LayoutConfig::default()
    };
    assert!(matches!(
        too_many.validate(),
        Err(RenderError::InvalidLayoutConfig {
            field: "footer_lines",
            ..
        })
    ));

    let too_long = LayoutConfig {
        footer_lines: vec!["x".repeat(161)],
        ..LayoutConfig::default()
    };
    assert!(matches!(
        too_long.validate(),
        Err(RenderError::InvalidLayoutConfig {
            field: "footer_lines",
            ..
        })
    ));

    // JSON Schema exports cleanly with strict objects.
    let schema = layout_config_json_schema();
    let val = serde_json::to_value(schema).expect("schema json");
    assert_eq!(
        val.get("additionalProperties").and_then(|v| v.as_bool()),
        Some(false)
    );
}

#[test]
fn logo_validation_rejects_raw_pdf_disallowed_formats_oversized_and_unsafe_svgs() {
    let raw_pdf = b"%PDF-1.7\n1 0 obj << /Type /Catalog >> endobj\n%%EOF".to_vec();
    assert!(matches!(
        LogoAsset::from_bytes(raw_pdf.clone()),
        Err(RenderError::UnsupportedAssetFormat { ref detected }) if detected == "application/pdf"
    ));
    assert!(matches!(
        LogoAsset::new(LogoFormat::Png, raw_pdf.clone()),
        Err(RenderError::UnsupportedAssetFormat { ref detected }) if detected == "application/pdf"
    ));
    assert!(matches!(
        LogoAsset::new(LogoFormat::Svg, raw_pdf),
        Err(RenderError::UnsupportedAssetFormat { ref detected }) if detected == "application/pdf"
    ));

    // Disallowed JPEG
    assert!(matches!(
        LogoAsset::from_bytes(vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]),
        Err(RenderError::UnsupportedAssetFormat { ref detected }) if detected == "image/jpeg"
    ));

    // Exceeds 2 MiB
    let mut oversized = VALID_PNG.to_vec();
    oversized.resize(MAX_LOGO_BYTES + 1, 0);
    assert!(matches!(
        LogoAsset::from_bytes(oversized),
        Err(RenderError::AssetTooLarge { .. })
    ));

    // PNG with IHDR width = 5000 (> 4096)
    let mut huge_png = VALID_PNG.to_vec();
    huge_png[16..20].copy_from_slice(&5000u32.to_be_bytes());
    assert!(matches!(
        LogoAsset::new(LogoFormat::Png, huge_png),
        Err(RenderError::AssetDimensionsExceeded { width: 5000, .. })
    ));

    // Valid sandboxed SVG with internal `#g1` fragment accepted
    let valid_svg = LogoAsset::from_bytes(VALID_SVG.to_vec()).expect("valid SVG");
    assert_eq!(valid_svg.format, LogoFormat::Svg);

    // Unsafe SVGs rejected with InvalidAsset
    let unsafe_svgs: &[&[u8]] = &[
        br#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://example.invalid"><svg xmlns="http://www.w3.org/2000/svg"/>"#,
        br#"<!DOCTYPE svg [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><svg xmlns="http://www.w3.org/2000/svg">&xxe;</svg>"#,
        br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#,
        br#"<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"/>"#,
        br#"<svg xmlns="http://www.w3.org/2000/svg"><image href="http://example.invalid/x.png"/></svg>"#,
        br#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><image xlink:href="https://example.invalid/x.png"/></svg>"#,
        br#"<svg xmlns="http://www.w3.org/2000/svg"><image href="file:///etc/passwd"/></svg>"#,
        br#"<svg xmlns="http://www.w3.org/2000/svg"><image href="data:application/pdf;base64,JVBERi0="/></svg>"#,
    ];
    for svg in unsafe_svgs {
        assert!(
            matches!(
                LogoAsset::new(LogoFormat::Svg, svg.to_vec()),
                Err(RenderError::InvalidAsset { .. })
            ),
            "expected InvalidAsset for unsafe SVG: {}",
            String::from_utf8_lossy(svg)
        );
    }

    // Oversized SVG width rejected
    let huge_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="5000" height="100"/>"#;
    assert!(matches!(
        LogoAsset::new(LogoFormat::Svg, huge_svg.to_vec()),
        Err(RenderError::AssetDimensionsExceeded { width: 5000, .. })
    ));
}

#[test]
fn decimal_and_date_formatting_respects_locale_without_floats() {
    let dt = Date::constant(2026, 10, 15);
    assert_eq!(format_date(dt, Locale::En), "2026-10-15");
    assert_eq!(format_date(dt, Locale::De), "15.10.2026");
    assert_eq!(format_date(dt, Locale::Ro), "15.10.2026");
    assert_eq!(format_date(dt, Locale::Fr), "15/10/2026");
    assert_eq!(format_date(dt, Locale::Es), "15/10/2026");
    assert_eq!(format_date(dt, Locale::Nl), "15-10-2026");

    let eur = CurrencyCode::from_str("EUR").expect("EUR");
    let ron = CurrencyCode::from_str("RON").expect("RON");
    let amount = Money::from_str("1207.79").expect("money");
    assert_eq!(format_money(amount, eur, Locale::En), "€1,207.79");
    assert_eq!(format_money(amount, eur, Locale::De), "1.207,79\u{00A0}€");
    assert_eq!(
        format_money(amount, eur, Locale::Fr),
        "1\u{202F}207,79\u{00A0}€"
    );
    assert_eq!(format_money(amount, ron, Locale::Ro), "1.207,79\u{00A0}RON");

    // Preserve exact precision on UnitPrice (e.g. 19.995) and Quantity (2.5).
    let up = UnitPrice::from_str("19.995").expect("unit price");
    assert_eq!(format_unit_price(up, eur, Locale::En), "€19.995");
    assert_eq!(format_unit_price(up, eur, Locale::De), "19,995\u{00A0}€");

    let qty = Quantity::from_str("2.5").expect("qty");
    assert_eq!(format_quantity(qty, Locale::En), "2.5");
    assert_eq!(format_quantity(qty, Locale::De), "2,5");

    let rate = Rate::from_str("19.00").expect("rate");
    assert_eq!(format_rate(rate, Locale::De), "19,00%");
    assert_eq!(format_rate(rate, Locale::Fr), "19,00\u{202F}%");
}

#[test]
fn virtual_world_blocks_arbitrary_files_and_preview_packages() {
    let dt = Date::constant(2026, 10, 15);
    let world = VirtualWorld::new("= Hello".to_owned(), None, dt).expect("virtual world");

    // Arbitrary project path blocked
    let host_vpath = VirtualPath::new("/etc/passwd").expect("vpath");
    let host_id = RootedPath::new(VirtualRoot::Project, host_vpath).intern();
    assert!(matches!(
        world.source(host_id),
        Err(FileError::AccessDenied)
    ));
    assert_eq!(world.file(host_id), Err(FileError::AccessDenied));

    // @preview package import blocked
    let pkg = PackageSpec {
        namespace: "preview".into(),
        name: "evil".into(),
        version: PackageVersion {
            major: 0,
            minor: 1,
            patch: 0,
        },
    };
    let pkg_vpath = VirtualPath::new("/lib.typ").expect("vpath");
    let pkg_id = RootedPath::new(VirtualRoot::Package(pkg), pkg_vpath).intern();
    assert!(matches!(world.source(pkg_id), Err(FileError::AccessDenied)));
    assert_eq!(world.file(pkg_id), Err(FileError::AccessDenied));

    // Deterministic date from invoice.issue_date
    let today = world.today(None).expect("today");
    assert_eq!(today.year(), Some(2026));
    assert_eq!(today.month(), Some(10));
    assert_eq!(today.day(), Some(15));
}

#[test]
fn typst_escaping_neutralizes_injection_payloads_in_invoice_and_footer() {
    let escaped = escape_typst_string("#read(\"/etc/passwd\")\n$x^2$\\*bold*\0");
    assert_eq!(escaped, "\"#read(\\\"/etc/passwd\\\")\\n$x^2$\\\\*bold*\"");

    let renderer = TypstPdfRenderer::new().expect("renderer");
    let mut inv = load_fixture("valid/01_standard_domestic_b2b.json");
    inv.seller.name = "#read(\"/etc/passwd\") & #import \"@preview/evil:0.1.0\": *".to_owned();
    inv.lines[0].item.name = "$1 + 1 = 2$ *not bold* <label> @ref /* comment */".to_owned();
    inv.notes[0].text = "Line 1\nLine 2 \"quoted\" \\backslash\\".to_owned();

    let layout = LayoutConfig {
        footer_lines: vec!["#panic(\"boom\")".to_owned()],
        ..LayoutConfig::default()
    };

    let src = generate_typst_source(&inv, &layout);
    assert!(!src.contains("#emph"));

    let svgs = renderer
        .render_svg(&inv, &layout)
        .expect("SVG with hostile strings");
    assert_eq!(svgs.len(), 1);
    assert!(svgs[0].starts_with("<svg"));

    let spec = ProfileId::FacturX1092En16931.spec();
    let compiled = CiiCompiler::new().compile(&inv, spec).expect("CII");
    let asset = EmbeddedXmlAsset::from_compiled_xml(&compiled, spec).expect("asset");
    let pdf = renderer
        .render_pdfa3(&inv, &layout, &asset)
        .expect("PDF/A-3b with hostile strings");
    assert!(pdf.starts_with(b"%PDF-"));
}

#[test]
fn xmp_merger_handles_absent_and_preexisting_pdfa_extension_schemas_without_duplication() {
    let asset = EmbeddedXmlAsset {
        filename: "factur-x.xml".to_owned(),
        xml_bytes: b"<rsm:CrossIndustryInvoice/>".to_vec(),
        af_relationship: "Alternative".to_owned(),
        conformance_level: "EN 16931".to_owned(),
        fx_version: "1.0".to_owned(),
        description: "EN 16931 e-invoice XML".to_owned(),
    };

    // Branch 1: No preexisting pdfaExtension:schemas
    let xmp_without_ext = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    <rdf:Description rdf:about="" xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/" pdfaid:part="3" pdfaid:conformance="B"/>
  </rdf:RDF>
</x:xmpmeta>
<?xpacket end="r"?>"#;

    let merged_1 = merge_facturx_xmp(xmp_without_ext, &asset).expect("merge branch 1");
    assert_eq!(merged_1.matches("<pdfaExtension:schemas").count(), 1);
    assert!(merged_1.contains(FACTURX_XMP_NAMESPACE));
    assert!(merged_1.contains(PDFA_EXTENSION_NS));
    assert!(merged_1.contains(PDFA_SCHEMA_NS));
    assert!(merged_1.contains(PDFA_PROPERTY_NS));
    assert!(merged_1.contains("<fx:DocumentType>INVOICE</fx:DocumentType>"));
    assert!(merged_1.contains("<fx:DocumentFileName>factur-x.xml</fx:DocumentFileName>"));
    assert!(merged_1.contains("<fx:Version>1.0</fx:Version>"));
    assert!(merged_1.contains("<fx:ConformanceLevel>EN 16931</fx:ConformanceLevel>"));
    assert!(merged_1.contains("<pdfaProperty:category>external</pdfaProperty:category>"));
    assert!(merged_1.contains("<pdfaProperty:valueType>Text</pdfaProperty:valueType>"));
    assert!(merged_1.contains("<?xpacket end=\"r\"?>"));

    // Branch 2: Preexisting pdfaExtension:schemas <rdf:Bag> (must append inside existing Bag)
    let xmp_with_ext = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    <rdf:Description rdf:about="" xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/">
      <pdfaid:part>3</pdfaid:part>
      <pdfaid:conformance>B</pdfaid:conformance>
    </rdf:Description>
    <rdf:Description rdf:about="" xmlns:pdfaExtension="http://www.aiim.org/pdfa/ns/extension/" xmlns:pdfaSchema="http://www.aiim.org/pdfa/ns/schema#">
      <pdfaExtension:schemas>
        <rdf:Bag>
          <rdf:li rdf:parseType="Resource">
            <pdfaSchema:schema>Existing Schema</pdfaSchema:schema>
            <pdfaSchema:namespaceURI>http://example.invalid/ns#</pdfaSchema:namespaceURI>
            <pdfaSchema:prefix>ex</pdfaSchema:prefix>
          </rdf:li>
        </rdf:Bag>
      </pdfaExtension:schemas>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;

    let merged_2 = merge_facturx_xmp(xmp_with_ext, &asset).expect("merge branch 2");
    assert_eq!(
        merged_2.matches("<pdfaExtension:schemas").count(),
        1,
        "must never emit a second pdfaExtension:schemas block:\n{merged_2}"
    );
    assert!(merged_2.contains("Existing Schema"));
    assert!(merged_2.contains("Factur-X PDFA Extension Schema"));
    assert!(merged_2.contains("<fx:DocumentType>INVOICE</fx:DocumentType>"));
}

#[test]
fn page_limit_and_worker_timeout_return_typed_errors() {
    // 1. PageLimitExceeded on a multi-page invoice with max_pages = 1
    let mut inv = load_fixture("valid/01_standard_domestic_b2b.json");
    let template_line = inv.lines[0].clone();
    for idx in 2..=60 {
        let mut line = template_line.clone();
        line.id = idx.to_string();
        inv.lines.push(line);
    }

    let strict_pages = TypstPdfRenderer::with_limits(RenderLimits {
        compile_timeout: Duration::from_millis(5_000),
        max_pages: 1,
    })
    .expect("renderer");
    let err = strict_pages
        .render_svg(&inv, &LayoutConfig::default())
        .expect_err("must exceed 1-page limit");
    assert!(matches!(
        err,
        RenderError::PageLimitExceeded {
            page_count,
            max_pages: 1
        } if page_count > 1
    ));

    // 2. Fast, deterministic, non-flaky worker-thread CompileTimeout test
    let short_timeout = TypstPdfRenderer::with_limits(RenderLimits {
        compile_timeout: Duration::from_millis(20),
        max_pages: 50,
    })
    .expect("renderer");
    let world = VirtualWorld::new("= Test".to_owned(), None, inv.issue_date).expect("world");
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let err = short_timeout
        .run_sandboxed(world, move |_w, _max_pages| {
            let _ = release_rx.recv_timeout(Duration::from_millis(250));
            Ok(())
        })
        .expect_err("worker exceeding timeout must return CompileTimeout");
    let _ = release_tx.send(());
    assert_eq!(err, RenderError::CompileTimeout { timeout_ms: 20 });
}

#[test]
fn all_golden_fixtures_render_deterministically_with_valid_pdfa3_structure_and_svg_parity() {
    let renderer = TypstPdfRenderer::new().expect("renderer");
    let spec = ProfileId::FacturX1092En16931.spec();
    let layout = LayoutConfig {
        logo: Some(LogoAsset::from_bytes(VALID_PNG.to_vec()).expect("PNG")),
        ..LayoutConfig::default()
    };

    for fixture in [
        "valid/01_standard_domestic_b2b.json",
        "valid/02_multi_rate_allowances_charges.json",
        "valid/03_eu_reverse_charge_ae.json",
        "valid/04_not_subject_to_vat_o.json",
        "valid/05_credit_note_381_preceding_ref.json",
        "valid/06_dual_currency_bt6_bt111.json",
    ] {
        let invoice = load_fixture(fixture);
        let compiled = CiiCompiler::new().compile(&invoice, spec).expect("CII");
        let asset = EmbeddedXmlAsset::from_compiled_xml(&compiled, spec).expect("asset");

        let pdf_1 = renderer
            .render_pdfa3(&invoice, &layout, &asset)
            .expect("render PDF 1");
        let pdf_2 = renderer
            .render_pdfa3(&invoice, &layout, &asset)
            .expect("render PDF 2");
        assert_eq!(pdf_1, pdf_2, "{fixture}: non-deterministic PDF output");

        let svg_1 = renderer
            .render_svg(&invoice, &layout)
            .expect("render SVG 1");
        let svg_2 = renderer
            .render_svg(&invoice, &layout)
            .expect("render SVG 2");
        assert_eq!(svg_1, svg_2, "{fixture}: non-deterministic SVG output");

        // Inspect structural invariants with lopdf
        let doc = Document::load_mem(&pdf_1).expect("parse rendered PDF");
        assert!(doc.binary_mark.len() >= 4 && doc.binary_mark.iter().all(|&b| b >= 128));
        assert!(doc.trailer.get(b"ID").is_ok());

        let catalog_id = doc
            .trailer
            .get(b"Root")
            .expect("/Root")
            .as_reference()
            .expect("ref");
        let catalog = doc.get_dictionary(catalog_id).expect("catalog");
        assert!(catalog.get(b"OutputIntents").is_ok());
        assert!(catalog.get(b"AF").is_ok());
        assert!(catalog.get(b"Names").is_ok());

        let pages_id = catalog
            .get(b"Pages")
            .expect("/Pages")
            .as_reference()
            .expect("ref");
        let page_count = doc
            .get_dictionary(pages_id)
            .expect("/Pages")
            .get(b"Count")
            .expect("/Count")
            .as_i64()
            .expect("count") as usize;
        assert_eq!(svg_1.len(), page_count, "{fixture}: SVG/PDF page parity");

        // Verify uncompressed /Metadata
        let meta_id = catalog
            .get(b"Metadata")
            .expect("/Metadata")
            .as_reference()
            .expect("ref");
        let meta_stream = doc
            .get_object(meta_id)
            .expect("meta")
            .as_stream()
            .expect("stream");
        assert!(!meta_stream.is_compressed());
        let xmp = std::str::from_utf8(&meta_stream.content).expect("UTF-8 XMP");
        assert_eq!(xmp.matches("<pdfaExtension:schemas").count(), 1);
        assert!(xmp.contains("<fx:DocumentType>INVOICE</fx:DocumentType>"));

        // Verify exact byte-for-byte embedded XML round-trip
        let af_ref = catalog.get(b"AF").expect("/AF").as_array().expect("array")[0]
            .as_reference()
            .expect("filespec ref");
        let fs = doc.get_dictionary(af_ref).expect("filespec");
        let ef_ref = fs
            .get(b"EF")
            .expect("/EF")
            .as_dict()
            .expect("dict")
            .get(b"F")
            .expect("/F")
            .as_reference()
            .expect("stream ref");
        let ef_stream = doc
            .get_object(ef_ref)
            .expect("ef")
            .as_stream()
            .expect("stream");
        let extracted = ef_stream.decompressed_content().expect("decompress XML");
        assert_eq!(extracted, compiled.xml_bytes);
        assert_eq!(
            ef_stream
                .dict
                .get(b"Subtype")
                .expect("/Subtype")
                .as_name()
                .expect("name"),
            b"text/xml"
        );
        assert!(matches!(
            ef_stream.dict.get(b"Params"),
            Ok(Object::Dictionary(_))
        ));
    }
}

#[test]
fn hybrid_pdf_profile_support_matches_profile_registry() {
    let inv = load_fixture("valid/01_standard_domestic_b2b.json");
    for cii_profile in [
        ProfileId::FacturX1092En16931,
        ProfileId::XRechnung302Cii,
        ProfileId::En16931Cii,
    ] {
        let spec = cii_profile.spec();
        let compiled = CiiCompiler::new().compile(&inv, spec).expect("CII");
        let asset = EmbeddedXmlAsset::from_compiled_xml(&compiled, spec).expect("hybrid CII");
        let hybrid = spec.hybrid_config.expect("hybrid_config");
        assert_eq!(asset.filename, hybrid.embedded_filename);
        assert_eq!(asset.conformance_level, hybrid.conformance_level);
        assert_eq!(asset.fx_version, hybrid.fx_version);
    }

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
        .expect_err("UBL must be rejected");
        assert_eq!(
            err,
            RenderError::HybridPdfUnsupported {
                profile: ubl_profile
            }
        );
    }
}
