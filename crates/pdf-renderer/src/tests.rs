use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::str::FromStr;
use std::sync::mpsc;
use std::time::Duration;

use e_invoice_schema::{
    Contact, CurrencyCode, Invoice, Money, ProfileId, Quantity, Rate, UnitPrice, XmlCompiler,
};
use e_invoice_xml_cii::CiiCompiler;
use jiff::civil::Date;
use lopdf::{Document, Object};
use typst::World;
use typst::diag::{FileError, SourceResult};
use typst::layout::{Abs, Frame, FrameItem, Point, Transform};
use typst::syntax::package::{PackageSpec, PackageVersion};
use typst::syntax::{RootedPath, VirtualPath, VirtualRoot};
use typst::text::{FontStyle, FontVariant, FontWeight};
use typst_pdf::PdfOptions;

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

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

const LEAKED_TYPST_TOKENS: &[&str] = &[
    "text(",
    "text(weight:",
    "weight:",
    "weight: \"bold\"",
    "weight: \u{201C}bold\u{201D}",
    "strong(",
    "align(",
    "linebreak(",
    "#[",
    "] [",
];

struct RenderedTextRun {
    page_idx: usize,
    x_tenth_pt: i64,
    y_tenth_pt: i64,
    width_tenth_pt: i64,
    text: String,
    weight: FontWeight,
    style: FontStyle,
}

struct RenderedPageText {
    page_width_tenth_pt: i64,
    runs: Vec<RenderedTextRun>,
}

fn to_tenth_pt(abs: Abs) -> i64 {
    (abs.to_pt() * 10.0).round() as i64
}

fn constrain_paged_for_test<T>(_doc: &T, _witness: fn(&T, &PdfOptions) -> SourceResult<Vec<u8>>) {}

fn load_fixture_res(rel: &str) -> TestResult<Invoice> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join(rel);
    let raw = fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&raw)?)
}

fn collect_frame_text_runs(
    page_idx: usize,
    frame: &Frame,
    transform: Transform,
    out: &mut Vec<RenderedTextRun>,
) {
    for (pos, item) in frame.items() {
        let item_ts = transform.pre_concat(Transform::translate(pos.x, pos.y));
        match item {
            FrameItem::Group(group) => {
                let group_ts = item_ts.pre_concat(group.transform);
                collect_frame_text_runs(page_idx, &group.frame, group_ts, out);
            }
            FrameItem::Text(text) => {
                let origin = Point::zero().transform(item_ts);
                let info = text.font.info();
                out.push(RenderedTextRun {
                    page_idx,
                    x_tenth_pt: to_tenth_pt(origin.x),
                    y_tenth_pt: to_tenth_pt(origin.y),
                    width_tenth_pt: to_tenth_pt(text.width()),
                    text: text.text.to_string(),
                    weight: info.variant.weight,
                    style: info.variant.style,
                });
            }
            FrameItem::Shape(_, _)
            | FrameItem::Image(_, _, _)
            | FrameItem::Link(_, _)
            | FrameItem::Tag(_) => {}
        }
    }
}

fn extract_rendered_pages(
    invoice: &Invoice,
    layout: &LayoutConfig,
) -> TestResult<Vec<RenderedPageText>> {
    layout.validate()?;
    let source = generate_typst_source(invoice, layout);
    let world = VirtualWorld::new(source, layout.logo.as_ref(), invoice.issue_date)?;
    let warned = typst::compile(&world);
    let document = warned.output.map_err(|errs| {
        let msg = errs
            .iter()
            .map(|d| d.message.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        RenderError::TypstCompile { diagnostics: msg }
    })?;
    constrain_paged_for_test(&document, typst_pdf::pdf);

    let mut pages = Vec::with_capacity(document.pages().len());
    for (page_idx, page) in document.pages().iter().enumerate() {
        let mut runs = Vec::new();
        collect_frame_text_runs(page_idx, &page.frame, Transform::identity(), &mut runs);
        pages.push(RenderedPageText {
            page_width_tenth_pt: to_tenth_pt(page.frame.width()),
            runs,
        });
    }
    Ok(pages)
}

/// Groups shaped text runs on each page into visual lines sorted top-to-bottom, left-to-right.
fn visual_lines(pages: &[RenderedPageText]) -> Vec<String> {
    let mut lines = Vec::new();
    for page in pages {
        // Bucket by 0.5 pt (5 tenths of a point) to keep same-baseline runs together without float_cmp.
        let mut buckets: BTreeMap<i64, Vec<&RenderedTextRun>> = BTreeMap::new();
        for run in &page.runs {
            let key = run.y_tenth_pt / 5;
            buckets.entry(key).or_default().push(run);
        }
        for mut row in buckets.into_values() {
            row.sort_by_key(|r| (r.x_tenth_pt, r.page_idx));
            let line = row
                .into_iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            lines.push(line);
        }
    }
    lines
}

fn assert_no_leaked_typst_tokens(context: &str, haystack: &str) {
    for token in LEAKED_TYPST_TOKENS {
        assert!(
            !haystack.contains(token),
            "{context}: found leaked Typst syntax token `{token}` in:\n{haystack}"
        );
    }
}

fn template_margin_x_tenth_pt(template: TemplateId) -> i64 {
    let mm = match template {
        TemplateId::ClassicEu => 16.0,
        TemplateId::ModernMinimal => 17.0,
        TemplateId::CompactB2b => 12.0,
    };
    to_tenth_pt(Abs::mm(mm))
}

fn assert_billing_period_single_line(
    context: &str,
    pages: &[RenderedPageText],
    template: TemplateId,
    expected_range: &str,
) {
    let margin_x = template_margin_x_tenth_pt(template);
    let mut found = false;
    for page in pages {
        let content_right = page.page_width_tenth_pt - margin_x;
        for run in &page.runs {
            if run.text == expected_range {
                found = true;
                assert!(
                    run.x_tenth_pt + run.width_tenth_pt <= content_right + 1,
                    "{context}: billing period `{expected_range}` overflows right margin (right_edge={} > content_right={})",
                    run.x_tenth_pt + run.width_tenth_pt,
                    content_right
                );
            }
        }
    }
    assert!(
        found,
        "{context}: expected intact single-line billing period `{expected_range}` in rendered runs"
    );
}

#[test]
fn multi_rate_invoice_renders_without_leaked_typst_syntax_across_all_templates() -> TestResult {
    let renderer = TypstPdfRenderer::new()?;
    let invoice = load_fixture_res("valid/02_multi_rate_allowances_charges.json")?;

    for &template in TemplateId::all() {
        let layout = LayoutConfig {
            template_id: template,
            ..LayoutConfig::default()
        };
        let ctx = format!("02_multi_rate / {template}");

        // 1. Render via public `render_svg` and verify zero leaked Typst syntax in SVG output.
        let svgs = renderer.render_svg(&invoice, &layout)?;
        assert_eq!(svgs.len(), 1, "{ctx}: expected 1 SVG page");
        for (idx, svg) in svgs.iter().enumerate() {
            assert!(svg.starts_with("<svg"), "{ctx} page {idx}: invalid SVG");
            assert_no_leaked_typst_tokens(&format!("{ctx} svg page {idx}"), svg);
        }

        // 2. Inspect actual shaped `FrameItem::Text` runs (since typst-svg outlines glyphs as paths).
        let pages = extract_rendered_pages(&invoice, &layout)?;
        assert_eq!(pages.len(), svgs.len(), "{ctx}: SVG/frame page parity");

        let lines = visual_lines(&pages);
        let full_text = lines.join("\n");
        assert_no_leaked_typst_tokens(&format!("{ctx} rendered text"), &full_text);
        assert!(
            !full_text.contains("[Engineering") && !full_text.contains("[Technical"),
            "{ctx}: line-item titles must not be wrapped in literal brackets:\n{full_text}"
        );

        // Both line-item titles must render cleanly in Bold weight.
        let all_runs: Vec<&RenderedTextRun> = pages.iter().flat_map(|p| p.runs.iter()).collect();
        for title in ["Engineering Consulting", "Technical Reference Handbook"] {
            assert!(
                all_runs
                    .iter()
                    .any(|r| r.text == title && r.weight == FontWeight::BOLD),
                "{ctx}: expected bold line-item title `{title}` in rendered text runs"
            );
        }

        // Billing Period must stay intact on a single line without overflowing the content margin.
        assert_billing_period_single_line(&ctx, &pages, template, "2026-10-01 – 2026-10-31");

        // Seller contact fields must render on separate clean lines without `·` mashing or mid-number splits.
        assert!(
            !all_runs.iter().any(|r| r.text.contains("Max Mustermann ·")),
            "{ctx}: seller contact must not mash name and phone on one line with `·`"
        );
        assert!(
            all_runs.iter().any(|r| r.text == "Contact: Max Mustermann"),
            "{ctx}: expected `Contact: Max Mustermann` line"
        );
        assert!(
            all_runs
                .iter()
                .any(|r| r.text == "+49\u{00A0}30\u{00A0}0000001"),
            "{ctx}: expected intact non-breaking seller phone `+49 30 0000001` on one line"
        );
        assert!(
            all_runs
                .iter()
                .any(|r| r.text == "billing@nordlicht-example.invalid"),
            "{ctx}: expected intact seller email on its own line"
        );
    }

    Ok(())
}

#[test]
fn all_template_helpers_multiline_footer_and_contact_variants_never_leak_typst_markup() -> TestResult
{
    let renderer = TypstPdfRenderer::new()?;

    // 1. Multi-line `footer_lines`, `description: None`, and Buyer contact variants across all templates.
    let contact_cases = [
        (
            "full-contact",
            Some(Contact {
                name: Some("Erika Musterfrau".to_owned()),
                phone: Some("+49 89 1234567".to_owned()),
                email: Some("ap@helios-example.invalid".to_owned()),
            }),
            vec![
                "Contact: Erika Musterfrau",
                "+49\u{00A0}89\u{00A0}1234567",
                "ap@helios-example.invalid",
            ],
        ),
        (
            "phone-and-email",
            Some(Contact {
                name: None,
                phone: Some("+49 89 1234567".to_owned()),
                email: Some("ap@helios-example.invalid".to_owned()),
            }),
            vec![
                "Contact: +49\u{00A0}89\u{00A0}1234567",
                "ap@helios-example.invalid",
            ],
        ),
        (
            "email-only",
            Some(Contact {
                name: None,
                phone: None,
                email: Some("ap@helios-example.invalid".to_owned()),
            }),
            vec!["Contact:", "ap@helios-example.invalid"],
        ),
    ];

    for (case_name, buyer_contact, expected_contact_lines) in &contact_cases {
        let mut invoice = load_fixture_res("valid/02_multi_rate_allowances_charges.json")?;
        invoice.lines[0].item.description = None;
        invoice.buyer.contact = buyer_contact.clone();
        invoice.notes[0].subject_code = Some("REG".to_owned());

        let layout = LayoutConfig {
            footer_lines: vec![
                "Footer Line One".to_owned(),
                "Footer Line Two".to_owned(),
                "Footer Line Three".to_owned(),
            ],
            ..LayoutConfig::default()
        };
        let ctx = format!("multiline-footer / {case_name}");

        let pages = extract_rendered_pages(&invoice, &layout)?;
        let full_text = visual_lines(&pages).join("\n");
        assert_no_leaked_typst_tokens(&ctx, &full_text);

        let all_runs: Vec<&RenderedTextRun> = pages.iter().flat_map(|p| p.runs.iter()).collect();
        for footer_line in ["Footer Line One", "Footer Line Two", "Footer Line Three"] {
            assert!(
                all_runs.iter().any(|r| r.text == footer_line),
                "{ctx}: expected distinct footer line `{footer_line}` (no `+ linebreak()` leak)"
            );
        }
        assert!(
            all_runs
                .iter()
                .any(|r| r.text == "Engineering Consulting" && r.weight == FontWeight::BOLD),
            "{ctx}: description-less line-item title must render cleanly in Bold"
        );
        for expected in expected_contact_lines {
            assert!(
                all_runs.iter().any(|r| r.text == *expected),
                "{ctx}: expected intact buyer contact line `{expected}` in rendered runs:\n{full_text}"
            );
        }
    }

    // 2. All 6 golden fixtures across templates, bundled fonts, and locales: zero leaks, zero italics.
    let fixtures = [
        "valid/01_standard_domestic_b2b.json",
        "valid/02_multi_rate_allowances_charges.json",
        "valid/03_eu_reverse_charge_ae.json",
        "valid/04_not_subject_to_vat_o.json",
        "valid/05_credit_note_381_preceding_ref.json",
        "valid/06_dual_currency_bt6_bt111.json",
    ];

    for (idx, fixture_rel) in fixtures.iter().enumerate() {
        let invoice = load_fixture_res(fixture_rel)?;
        let template = TemplateId::all()[idx % TemplateId::all().len()];
        let font_family = FontFamily::all()[idx % FontFamily::all().len()];
        let locale = Locale::all()[idx % Locale::all().len()];
        let layout = LayoutConfig {
            template_id: template,
            font_family,
            locale,
            footer_lines: vec![
                "First footer line".to_owned(),
                "Second footer line".to_owned(),
            ],
            ..LayoutConfig::default()
        };
        let ctx = format!("{fixture_rel} / {template} / {font_family} / {locale}");

        let svgs = renderer.render_svg(&invoice, &layout)?;
        for svg in &svgs {
            assert_no_leaked_typst_tokens(&format!("{ctx} svg"), svg);
        }
        let pages = extract_rendered_pages(&invoice, &layout)?;
        let full_text = visual_lines(&pages).join("\n");
        assert_no_leaked_typst_tokens(&ctx, &full_text);

        for run in pages.iter().flat_map(|p| p.runs.iter()) {
            assert_eq!(
                run.style,
                FontStyle::Normal,
                "{ctx}: unexpected non-Normal font style on `{}`",
                run.text
            );
        }
    }

    // 3. Billing Period stays single-line across all 3 templates x all 3 bundled font families.
    let multi_rate = load_fixture_res("valid/02_multi_rate_allowances_charges.json")?;
    for &template in TemplateId::all() {
        for &font_family in FontFamily::all() {
            let layout = LayoutConfig {
                template_id: template,
                font_family,
                ..LayoutConfig::default()
            };
            let ctx = format!("billing-period / {template} / {font_family}");
            let pages = extract_rendered_pages(&multi_rate, &layout)?;
            assert_billing_period_single_line(&ctx, &pages, template, "2026-10-01 – 2026-10-31");
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// PR 3: Bounded Hybrid PDF XML Extraction & Security Tests
// ---------------------------------------------------------------------------

fn zlib_compress(data: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    use std::io::Write;
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    enc.write_all(data)?;
    Ok(enc.finish()?)
}

/// Builds a minimal valid PDF document with optional `/AF`, `/Names -> /EmbeddedFiles`,
/// and `/Metadata` XMP objects for targeted extraction and security tests.
fn build_synthetic_pdf(
    attachments: &[(&str, Vec<u8>, Option<&str>, bool)],
    xmp_bytes: Option<(Vec<u8>, bool)>,
    register_in_af: bool,
    register_in_names: bool,
) -> Result<Vec<u8>, Box<dyn Error>> {
    use lopdf::{Dictionary, Stream, StringFormat};

    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let page_id = doc.new_object_id();

    let mut page_dict = Dictionary::new();
    page_dict.set("Type", Object::Name(b"Page".to_vec()));
    page_dict.set("Parent", Object::Reference(pages_id));
    page_dict.set(
        "MediaBox",
        Object::Array(vec![0.into(), 0.into(), 595.into(), 842.into()]),
    );
    doc.objects.insert(page_id, Object::Dictionary(page_dict));

    let mut pages_dict = Dictionary::new();
    pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
    pages_dict.set("Count", Object::Integer(1));
    doc.objects.insert(pages_id, Object::Dictionary(pages_dict));

    let mut af_refs = Vec::new();
    let mut name_pairs = Vec::new();

    for (filename, content, subtype, compress) in attachments {
        let mut ef_dict = Dictionary::new();
        ef_dict.set("Type", Object::Name(b"EmbeddedFile".to_vec()));
        if let Some(st) = subtype {
            ef_dict.set("Subtype", Object::Name(st.as_bytes().to_vec()));
        }
        let stream_bytes = if *compress {
            ef_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
            zlib_compress(content)?
        } else {
            content.clone()
        };
        let ef_stream = Stream::new(ef_dict, stream_bytes).with_compression(false);
        let ef_id = doc.add_object(Object::Stream(ef_stream));

        let mut ef_ref_dict = Dictionary::new();
        ef_ref_dict.set("F", Object::Reference(ef_id));
        ef_ref_dict.set("UF", Object::Reference(ef_id));

        let mut filespec = Dictionary::new();
        filespec.set("Type", Object::Name(b"Filespec".to_vec()));
        filespec.set(
            "F",
            Object::String(filename.as_bytes().to_vec(), StringFormat::Literal),
        );
        filespec.set(
            "UF",
            Object::String(filename.as_bytes().to_vec(), StringFormat::Literal),
        );
        filespec.set("AFRelationship", Object::Name(b"Alternative".to_vec()));
        filespec.set("EF", Object::Dictionary(ef_ref_dict));
        let fs_id = doc.add_object(Object::Dictionary(filespec));

        af_refs.push(Object::Reference(fs_id));
        name_pairs.push(Object::String(
            filename.as_bytes().to_vec(),
            StringFormat::Literal,
        ));
        name_pairs.push(Object::Reference(fs_id));
    }

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));

    if register_in_af && !af_refs.is_empty() {
        catalog.set("AF", Object::Array(af_refs));
    }
    if register_in_names && !name_pairs.is_empty() {
        let mut ef_tree = Dictionary::new();
        ef_tree.set("Names", Object::Array(name_pairs));
        let ef_tree_id = doc.add_object(Object::Dictionary(ef_tree));

        let mut names = Dictionary::new();
        names.set("EmbeddedFiles", Object::Reference(ef_tree_id));
        let names_id = doc.add_object(Object::Dictionary(names));
        catalog.set("Names", Object::Reference(names_id));
    }
    if let Some((xmp_raw, compress_xmp)) = xmp_bytes {
        let mut meta_dict = Dictionary::new();
        meta_dict.set("Type", Object::Name(b"Metadata".to_vec()));
        meta_dict.set("Subtype", Object::Name(b"XML".to_vec()));
        let bytes = if compress_xmp {
            meta_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
            zlib_compress(&xmp_raw)?
        } else {
            xmp_raw
        };
        let meta_stream = Stream::new(meta_dict, bytes).with_compression(false);
        let meta_id = doc.add_object(Object::Stream(meta_stream));
        catalog.set("Metadata", Object::Reference(meta_id));
    }

    let catalog_id = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(catalog_id));

    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

#[test]
fn roundtrip_extracts_facturx_and_xrechnung_pdfs_and_refines_profile() -> Result<(), Box<dyn Error>>
{
    use crate::{
        DEFAULT_MAX_DECOMPRESSED_XML_BYTES, DEFAULT_MAX_EMBEDDED_FILES, DEFAULT_MAX_PDF_BYTES,
        PdfExtractLimits, extract_embedded_xml, extract_embedded_xml_with_limits,
    };

    let renderer = TypstPdfRenderer::new()?;
    let invoice = load_fixture_res("valid/01_standard_domestic_b2b.json")?;
    let layout = LayoutConfig::default();

    // 1. Factur-X 1.09.2 hybrid PDF -> factur-x.xml + XMP EN 16931 promotes En16931Cii -> FacturX1092En16931
    let fx_spec = ProfileId::FacturX1092En16931.spec();
    let fx_compiled = CiiCompiler::new().compile(&invoice, fx_spec)?;
    let fx_attachment = EmbeddedXmlAsset::from_compiled_xml(&fx_compiled, fx_spec)?;
    let fx_pdf = renderer.render_pdfa3(&invoice, &layout, &fx_attachment)?;

    let extracted_fx = extract_embedded_xml(&fx_pdf)?;
    assert_eq!(extracted_fx.filename, "factur-x.xml");
    assert_eq!(extracted_fx.xml_bytes, fx_compiled.xml_bytes);
    assert_eq!(extracted_fx.af_relationship.as_deref(), Some("Alternative"));
    assert_eq!(
        extracted_fx.xmp_conformance_level.as_deref(),
        Some("EN 16931")
    );
    assert_eq!(extracted_fx.xmp_fx_version.as_deref(), Some("1.0"));

    // Standalone CII XML resolves to En16931Cii; hybrid PDF refinement promotes to FacturX1092En16931.
    let mut parsed_fx = e_invoice_xml_cii::parse_cii(&extracted_fx.xml_bytes)?;
    assert_eq!(
        parsed_fx.detected_profile.profile_id,
        Some(ProfileId::En16931Cii)
    );
    extracted_fx.refine_detected_profile(&mut parsed_fx.detected_profile);
    assert_eq!(
        parsed_fx.detected_profile.profile_id,
        Some(ProfileId::FacturX1092En16931)
    );
    assert_eq!(parsed_fx.invoice, invoice);

    // Deduplication check: same Filespec in both /AF and /Names counts as 1 embedded file.
    let tight_one = PdfExtractLimits {
        max_pdf_bytes: DEFAULT_MAX_PDF_BYTES,
        max_decompressed_xml_bytes: DEFAULT_MAX_DECOMPRESSED_XML_BYTES,
        max_embedded_files: 1,
    };
    let extracted_one = extract_embedded_xml_with_limits(&fx_pdf, &tight_one)?;
    assert_eq!(extracted_one.xml_bytes, fx_compiled.xml_bytes);

    // 2. XRechnung 3.0.2 CII hybrid PDF -> xrechnung.xml + preserves XRechnung302Cii
    let xr_spec = ProfileId::XRechnung302Cii.spec();
    let xr_compiled = CiiCompiler::new().compile(&invoice, xr_spec)?;
    let xr_attachment = EmbeddedXmlAsset::from_compiled_xml(&xr_compiled, xr_spec)?;
    let xr_pdf = renderer.render_pdfa3(&invoice, &layout, &xr_attachment)?;

    let extracted_xr = extract_embedded_xml(&xr_pdf)?;
    assert_eq!(extracted_xr.filename, "xrechnung.xml");
    assert_eq!(extracted_xr.xml_bytes, xr_compiled.xml_bytes);
    assert_eq!(extracted_xr.af_relationship.as_deref(), Some("Alternative"));
    assert_eq!(
        extracted_xr.xmp_conformance_level.as_deref(),
        Some("XRECHNUNG")
    );
    assert_eq!(extracted_xr.xmp_fx_version.as_deref(), Some("3.0"));

    let mut parsed_xr = e_invoice_xml_cii::parse_cii(&extracted_xr.xml_bytes)?;
    assert_eq!(
        parsed_xr.detected_profile.profile_id,
        Some(ProfileId::XRechnung302Cii)
    );
    extracted_xr.refine_detected_profile(&mut parsed_xr.detected_profile);
    assert_eq!(
        parsed_xr.detected_profile.profile_id,
        Some(ProfileId::XRechnung302Cii)
    );

    // Defaults sanity & JSON round-trip of PdfExtractLimits
    let defaults = PdfExtractLimits::default();
    assert_eq!(defaults.max_pdf_bytes, DEFAULT_MAX_PDF_BYTES);
    assert_eq!(
        defaults.max_decompressed_xml_bytes,
        DEFAULT_MAX_DECOMPRESSED_XML_BYTES
    );
    assert_eq!(defaults.max_embedded_files, DEFAULT_MAX_EMBEDDED_FILES);
    let limits_json = serde_json::to_string(&defaults)?;
    let parsed_limits: PdfExtractLimits = serde_json::from_str(&limits_json)?;
    assert_eq!(parsed_limits, defaults);

    Ok(())
}

#[test]
fn extracts_zugferd_rdf_attr_xmp_kids_tree_uncompressed_and_compressed_objstm()
-> Result<(), Box<dyn Error>> {
    use crate::extract_embedded_xml;
    use lopdf::{Dictionary, ObjectStream, SaveOptions, Stream, StringFormat};

    let sample_xml =
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><rsm:CrossIndustryInvoice/>".to_vec();

    // 1. ZUGFeRD 2.0 RDF attribute shorthand + supplementary non-XML attachment + uncompressed stream
    let zf_xmp = br#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    <rdf:Description rdf:about=""
      xmlns:zf="urn:ferd:pdfa:CrossIndustryDocument:invoice:2p0#"
      zf:DocumentType="INVOICE"
      zf:DocumentFileName="ZUGFeRD-invoice.xml"
      zf:ConformanceLevel="COMFORT"
      zf:Version="2p0"/>
  </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#
        .to_vec();

    let zf_pdf = build_synthetic_pdf(
        &[
            (
                "terms.txt",
                b"Terms & Conditions".to_vec(),
                Some("text/plain"),
                false,
            ),
            (
                "ZUGFeRD-invoice.xml",
                sample_xml.clone(),
                Some("text/xml"),
                false,
            ),
        ],
        Some((zf_xmp, false)),
        false,
        true,
    )?;

    let extracted = extract_embedded_xml(&zf_pdf)?;
    assert_eq!(extracted.filename, "ZUGFeRD-invoice.xml");
    assert_eq!(extracted.xml_bytes, sample_xml);
    assert_eq!(extracted.xmp_conformance_level.as_deref(), Some("COMFORT"));
    assert_eq!(extracted.xmp_fx_version.as_deref(), Some("2p0"));

    // 2. Non-canonical single unambiguous XML attachment fallback (no XMP)
    let fallback_pdf = build_synthetic_pdf(
        &[(
            "supplier-custom.xml",
            sample_xml.clone(),
            Some("application/xml"),
            true,
        )],
        None,
        true,
        false,
    )?;
    let extracted_fb = extract_embedded_xml(&fallback_pdf)?;
    assert_eq!(extracted_fb.filename, "supplier-custom.xml");
    assert_eq!(extracted_fb.xml_bytes, sample_xml);

    // 3. Hierarchical /Names -> /EmbeddedFiles -> /Kids tree
    let mut doc = Document::load_mem(&fallback_pdf)?;
    let catalog_id = doc.trailer.get(b"Root")?.as_reference()?;
    let af_arr = doc
        .get_dictionary(catalog_id)?
        .get(b"AF")?
        .as_array()?
        .clone();
    let fs_ref = af_arr[0].clone();
    let mut leaf = Dictionary::new();
    leaf.set(
        "Names",
        Object::Array(vec![
            Object::String(b"factur-x.xml".to_vec(), StringFormat::Literal),
            fs_ref,
        ]),
    );
    let leaf_id = doc.add_object(Object::Dictionary(leaf));
    let mut root_tree = Dictionary::new();
    root_tree.set("Kids", Object::Array(vec![Object::Reference(leaf_id)]));
    let root_tree_id = doc.add_object(Object::Dictionary(root_tree));
    let mut names = Dictionary::new();
    names.set("EmbeddedFiles", Object::Reference(root_tree_id));
    let names_id = doc.add_object(Object::Dictionary(names));
    let cat_mut = doc.get_dictionary_mut(catalog_id)?;
    cat_mut.remove(b"AF");
    cat_mut.set("Names", Object::Reference(names_id));
    let mut kids_pdf = Vec::new();
    doc.save_to(&mut kids_pdf)?;

    let extracted_kids = extract_embedded_xml(&kids_pdf)?;
    assert_eq!(extracted_kids.xml_bytes, sample_xml);

    // 4. Positive test: valid PDF 1.5+ with a compressed /ObjStm containing /Filespec + compressed /EmbeddedFile
    let mut objstm_doc = Document::with_version("1.5");
    let pages_id = objstm_doc.new_object_id();
    let page_id = objstm_doc.new_object_id();
    let mut page_dict = Dictionary::new();
    page_dict.set("Type", Object::Name(b"Page".to_vec()));
    page_dict.set("Parent", Object::Reference(pages_id));
    objstm_doc
        .objects
        .insert(page_id, Object::Dictionary(page_dict));
    let mut pages_dict = Dictionary::new();
    pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
    pages_dict.set("Count", Object::Integer(1));
    objstm_doc
        .objects
        .insert(pages_id, Object::Dictionary(pages_dict));

    let mut ef_dict = Dictionary::new();
    ef_dict.set("Type", Object::Name(b"EmbeddedFile".to_vec()));
    ef_dict.set("Subtype", Object::Name(b"text/xml".to_vec()));
    ef_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
    let ef_stream = Stream::new(ef_dict, zlib_compress(&sample_xml)?).with_compression(false);
    let ef_id = objstm_doc.add_object(Object::Stream(ef_stream));

    let mut ef_refs = Dictionary::new();
    ef_refs.set("F", Object::Reference(ef_id));
    ef_refs.set("UF", Object::Reference(ef_id));
    let mut filespec = Dictionary::new();
    filespec.set("Type", Object::Name(b"Filespec".to_vec()));
    filespec.set(
        "F",
        Object::String(b"factur-x.xml".to_vec(), StringFormat::Literal),
    );
    filespec.set(
        "UF",
        Object::String(b"factur-x.xml".to_vec(), StringFormat::Literal),
    );
    filespec.set("AFRelationship", Object::Name(b"Alternative".to_vec()));
    filespec.set("EF", Object::Dictionary(ef_refs));
    let fs_id = objstm_doc.add_object(Object::Dictionary(filespec));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    catalog.set("AF", Object::Array(vec![Object::Reference(fs_id)]));
    let catalog_id = objstm_doc.add_object(Object::Dictionary(catalog));
    objstm_doc
        .trailer
        .set("Root", Object::Reference(catalog_id));

    // Pack the Filespec dictionary inside a compressed /ObjStm using lopdf's SaveOptions.
    let mut objstm_pdf = Vec::new();
    let save_opts = SaveOptions::builder().use_object_streams(true).build();
    objstm_doc.save_with_options(&mut objstm_pdf, save_opts)?;
    // Sanity check that the generated PDF actually contains a compressed /ObjStm.
    let _ = ObjectStream::builder();
    assert!(
        objstm_pdf
            .windows(b"/ObjStm".len())
            .any(|w| w == b"/ObjStm"),
        "expected compressed /ObjStm in synthetic PDF 1.5 document"
    );

    let extracted_objstm = extract_embedded_xml(&objstm_pdf)?;
    assert_eq!(extracted_objstm.filename, "factur-x.xml");
    assert_eq!(extracted_objstm.xml_bytes, sample_xml);

    Ok(())
}

#[test]
fn adversarial_pdfs_bombs_filters_encryption_cycles_and_zero_limits_fail_cleanly()
-> Result<(), Box<dyn Error>> {
    use crate::{
        PdfExtractLimitKind, PdfExtractLimits, extract_embedded_xml,
        extract_embedded_xml_with_limits,
    };
    use lopdf::{Dictionary, Stream};

    let sample_xml =
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><rsm:CrossIndustryInvoice/>".to_vec();

    // 1. Empty, non-PDF, and truncated inputs
    for raw in [
        b"".as_slice(),
        b"{\"hello\":1}",
        b"<Invoice/>",
        b"%PDF-1.7\n1 0 obj",
    ] {
        assert!(matches!(
            extract_embedded_xml(raw),
            Err(RenderError::InvalidPdf { .. })
        ));
    }

    // 2. Valid PDF with zero attachments -> MissingEmbeddedXml
    let empty_pdf = build_synthetic_pdf(&[], None, true, true)?;
    assert_eq!(
        extract_embedded_xml(&empty_pdf),
        Err(RenderError::MissingEmbeddedXml)
    );

    // 3. Order-X attachment and XMP DocumentType=ORDER rejected
    let orderx_pdf = build_synthetic_pdf(
        &[("order-x.xml", sample_xml.clone(), Some("text/xml"), true)],
        None,
        true,
        true,
    )?;
    assert!(matches!(
        extract_embedded_xml(&orderx_pdf),
        Err(RenderError::UnsupportedEmbeddedDocument { .. })
    ));

    let orderx_xmp = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    <rdf:Description rdf:about="" xmlns:fx="urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#">
      <fx:DocumentType>ORDER</fx:DocumentType>
      <fx:DocumentFileName>factur-x.xml</fx:DocumentFileName>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>"#
        .to_vec();
    let orderx_xmp_pdf = build_synthetic_pdf(
        &[("factur-x.xml", sample_xml.clone(), Some("text/xml"), true)],
        Some((orderx_xmp, false)),
        true,
        true,
    )?;
    assert!(matches!(
        extract_embedded_xml(&orderx_xmp_pdf),
        Err(RenderError::UnsupportedEmbeddedDocument { .. })
    ));

    // 4. Multiple ambiguous XML attachments (both canonical and non-canonical)
    let ambig_canon = build_synthetic_pdf(
        &[
            ("factur-x.xml", sample_xml.clone(), Some("text/xml"), true),
            ("xrechnung.xml", sample_xml.clone(), Some("text/xml"), true),
        ],
        None,
        true,
        true,
    )?;
    assert!(matches!(
        extract_embedded_xml(&ambig_canon),
        Err(RenderError::AmbiguousEmbeddedXml { .. })
    ));

    let ambig_generic = build_synthetic_pdf(
        &[
            ("a.xml", sample_xml.clone(), Some("text/xml"), true),
            ("b.xml", sample_xml.clone(), Some("text/xml"), true),
        ],
        None,
        true,
        true,
    )?;
    assert!(matches!(
        extract_embedded_xml(&ambig_generic),
        Err(RenderError::AmbiguousEmbeddedXml { .. })
    ));

    // 5. Raw PDF size cap (max_pdf_bytes, including 0)
    let valid_pdf = build_synthetic_pdf(
        &[("factur-x.xml", sample_xml.clone(), Some("text/xml"), true)],
        None,
        true,
        true,
    )?;
    for cap in [0usize, 16] {
        let err = extract_embedded_xml_with_limits(
            &valid_pdf,
            &PdfExtractLimits {
                max_pdf_bytes: cap,
                ..PdfExtractLimits::default()
            },
        );
        assert!(matches!(
            err,
            Err(RenderError::PdfExtractLimitExceeded {
                limit: PdfExtractLimitKind::MaxPdfBytes,
                max,
                ..
            }) if max == cap
        ));
    }

    // 6. Zero / tight max_embedded_files and max_decompressed_xml_bytes (no underflow!)
    assert!(matches!(
        extract_embedded_xml_with_limits(
            &valid_pdf,
            &PdfExtractLimits {
                max_embedded_files: 0,
                ..PdfExtractLimits::default()
            },
        ),
        Err(RenderError::PdfExtractLimitExceeded {
            limit: PdfExtractLimitKind::MaxEmbeddedFiles,
            actual: 1,
            max: 0,
        })
    ));
    assert!(matches!(
        extract_embedded_xml_with_limits(
            &valid_pdf,
            &PdfExtractLimits {
                max_decompressed_xml_bytes: 0,
                ..PdfExtractLimits::default()
            },
        ),
        Err(RenderError::PdfExtractLimitExceeded {
            limit: PdfExtractLimitKind::MaxDecompressedXmlBytes,
            max: 0,
            ..
        })
    ));

    // 7. Crafted FlateDecode decompression bomb on /EmbeddedFile (20 MiB zeros -> ~20 KiB PDF)
    let bomb_plain = vec![b'A'; 20 * 1024 * 1024];
    let bomb_pdf = build_synthetic_pdf(
        &[("factur-x.xml", bomb_plain, Some("text/xml"), true)],
        None,
        true,
        true,
    )?;
    assert!(
        bomb_pdf.len() < 128 * 1024,
        "compressed bomb PDF must be tiny ({} bytes) to prove streaming bound",
        bomb_pdf.len()
    );
    assert!(matches!(
        extract_embedded_xml(&bomb_pdf),
        Err(RenderError::PdfExtractLimitExceeded {
            limit: PdfExtractLimitKind::MaxDecompressedXmlBytes,
            ..
        })
    ));

    // 8. Crafted /Metadata XMP FlateDecode bomb (2 MiB zeros -> ~2 KiB)
    let xmp_bomb_pdf = build_synthetic_pdf(
        &[("factur-x.xml", sample_xml.clone(), Some("text/xml"), true)],
        Some((vec![b' '; 2 * 1024 * 1024], true)),
        true,
        true,
    )?;
    assert!(matches!(
        extract_embedded_xml(&xmp_bomb_pdf),
        Err(RenderError::PdfExtractLimitExceeded {
            limit: PdfExtractLimitKind::MaxXmpBytes,
            ..
        })
    ));

    // 9. Crafted /ObjStm FlateDecode bomb (20 MiB zeros -> ~20 KiB) rejected by RAII load guard,
    //    and subsequent normal extraction on the same thread succeeds cleanly.
    //    (`lopdf::Document::save_to` omits manually added `/ObjStm` objects, so save with a
    //    same-length `/NotStm` marker and patch those 7 bytes to `/ObjStm` preserving xref offsets.)
    let mut doc_objstm_bomb = Document::load_mem(&valid_pdf)?;
    let mut objstm_dict = Dictionary::new();
    objstm_dict.set("Type", Object::Name(b"NotStm".to_vec()));
    objstm_dict.set("N", Object::Integer(1));
    objstm_dict.set("First", Object::Integer(4));
    objstm_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
    let objstm_bomb_stream =
        Stream::new(objstm_dict, zlib_compress(&vec![b' '; 20 * 1024 * 1024])?)
            .with_compression(false);
    doc_objstm_bomb.add_object(Object::Stream(objstm_bomb_stream));
    let mut objstm_bomb_pdf = Vec::new();
    doc_objstm_bomb.save_to(&mut objstm_bomb_pdf)?;
    let marker_pos = objstm_bomb_pdf
        .windows(b"/NotStm".len())
        .position(|w| w == b"/NotStm")
        .ok_or("missing /NotStm marker in synthetic PDF")?;
    objstm_bomb_pdf[marker_pos..marker_pos + b"/NotStm".len()].copy_from_slice(b"/ObjStm");
    let objstm_bomb_res = extract_embedded_xml(&objstm_bomb_pdf);
    assert!(
        matches!(
            objstm_bomb_res,
            Err(RenderError::PdfExtractLimitExceeded {
                limit: PdfExtractLimitKind::MaxObjStmBytes,
                ..
            })
        ),
        "expected MaxObjStmBytes for /ObjStm bomb, got: {objstm_bomb_res:?}"
    );
    // Verify RAII Drop guard cleared thread-local state cleanly.
    assert_eq!(extract_embedded_xml(&valid_pdf)?.xml_bytes, sample_xml);

    // 10. XMP DTD injection rejected
    let dtd_xmp = b"<!DOCTYPE x [<!ENTITY a 'boom'>]><x:xmpmeta/>".to_vec();
    let dtd_xmp_pdf = build_synthetic_pdf(
        &[("factur-x.xml", sample_xml.clone(), Some("text/xml"), true)],
        Some((dtd_xmp, false)),
        true,
        true,
    )?;
    assert!(matches!(
        extract_embedded_xml(&dtd_xmp_pdf),
        Err(RenderError::InvalidPdf { .. })
    ));

    // 11. Unsupported filters (/LZWDecode, /FlateDecode + /Predictor 12) and /Filter /Crypt
    for (filter_name, predictor) in [
        (b"LZWDecode".as_slice(), None),
        (b"ASCII85Decode".as_slice(), None),
        (b"FlateDecode".as_slice(), Some(12i64)),
    ] {
        let mut doc = Document::load_mem(&valid_pdf)?;
        for obj in doc.objects.values_mut() {
            if let Object::Stream(stream) = obj
                && stream.dict.has_type(b"EmbeddedFile")
            {
                stream
                    .dict
                    .set("Filter", Object::Name(filter_name.to_vec()));
                if let Some(p) = predictor {
                    let mut dp = Dictionary::new();
                    dp.set("Predictor", Object::Integer(p));
                    stream.dict.set("DecodeParms", Object::Dictionary(dp));
                }
            }
        }
        let mut out = Vec::new();
        doc.save_to(&mut out)?;
        assert!(matches!(
            extract_embedded_xml(&out),
            Err(RenderError::UnsupportedPdfFilter { .. })
        ));
    }

    // Encrypted stream filter (/Crypt)
    let mut doc_crypt = Document::load_mem(&valid_pdf)?;
    for obj in doc_crypt.objects.values_mut() {
        if let Object::Stream(stream) = obj
            && stream.dict.has_type(b"EmbeddedFile")
        {
            stream.dict.set("Filter", Object::Name(b"Crypt".to_vec()));
        }
    }
    let mut crypt_pdf = Vec::new();
    doc_crypt.save_to(&mut crypt_pdf)?;
    assert_eq!(
        extract_embedded_xml(&crypt_pdf),
        Err(RenderError::EncryptedPdf)
    );

    // Encrypted PDF trailer (/Encrypt)
    let mut doc_enc = Document::load_mem(&valid_pdf)?;
    let mut enc_dict = Dictionary::new();
    enc_dict.set("Filter", Object::Name(b"Standard".to_vec()));
    enc_dict.set("V", Object::Integer(2));
    enc_dict.set("R", Object::Integer(3));
    enc_dict.set("Length", Object::Integer(128));
    enc_dict.set("P", Object::Integer(-4));
    enc_dict.set(
        "O",
        Object::String(vec![0u8; 32], lopdf::StringFormat::Hexadecimal),
    );
    enc_dict.set(
        "U",
        Object::String(vec![0u8; 32], lopdf::StringFormat::Hexadecimal),
    );
    let enc_id = doc_enc.add_object(Object::Dictionary(enc_dict));
    doc_enc.trailer.set("Encrypt", Object::Reference(enc_id));
    let mut enc_pdf = Vec::new();
    doc_enc.save_to(&mut enc_pdf)?;
    assert_eq!(
        extract_embedded_xml(&enc_pdf),
        Err(RenderError::EncryptedPdf)
    );

    // 12. Cyclic /Names -> /EmbeddedFiles -> /Kids self-reference fails cleanly without looping
    let mut doc_cycle = Document::load_mem(&empty_pdf)?;
    let cat_id = doc_cycle.trailer.get(b"Root")?.as_reference()?;
    let cycle_tree_id = doc_cycle.new_object_id();
    let mut cycle_tree = Dictionary::new();
    cycle_tree.set(
        "Kids",
        Object::Array(vec![Object::Reference(cycle_tree_id)]),
    );
    doc_cycle
        .objects
        .insert(cycle_tree_id, Object::Dictionary(cycle_tree));
    let mut names = Dictionary::new();
    names.set("EmbeddedFiles", Object::Reference(cycle_tree_id));
    let names_id = doc_cycle.add_object(Object::Dictionary(names));
    doc_cycle
        .get_dictionary_mut(cat_id)?
        .set("Names", Object::Reference(names_id));
    let mut cycle_pdf = Vec::new();
    doc_cycle.save_to(&mut cycle_pdf)?;
    assert!(matches!(
        extract_embedded_xml(&cycle_pdf),
        Err(RenderError::InvalidPdf { .. })
    ));

    Ok(())
}
