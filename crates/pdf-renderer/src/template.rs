//! Shared deterministic Typst template compiler used by both PDF/A-3b and SVG rendering.
//!
//! All three templates (`ClassicEu`, `ModernMinimal`, `CompactB2b`) use strictly Regular
//! and Bold weights (zero italic / `#emph`), strictly escaped Typst string literals, and
//! pure-Rust `Decimal`/`Date` formatting for guaranteed visual parity between PDF and SVG.

use std::fmt::Write as _;

use e_invoice_schema::{Contact, Invoice, InvoiceLine, PostalAddress};

use crate::config::{LayoutConfig, TemplateId};
use crate::format::{
    escape_typst_string, format_date, format_money, format_quantity, format_rate, format_unit_price,
};
use crate::locale::{LocaleLabels, labels_for};

/// Generates deterministic, strictly escaped Typst source for `invoice` and `layout`.
///
/// Both [`crate::PdfRenderer::render_pdfa3`] and [`crate::PdfRenderer::render_svg`] invoke
/// this exact function so PDF/A-3b pages and SVG preview pages are guaranteed to share
/// identical typography, layout, and pagination.
#[must_use]
pub(crate) fn generate_typst_source(invoice: &Invoice, layout: &LayoutConfig) -> String {
    let labels = labels_for(layout.locale);
    let style = TemplateStyle::for_template(layout.template_id);
    let mut out = String::with_capacity(8192);

    write_document_preamble(&mut out, invoice, layout, labels, style);
    write_header(&mut out, invoice, layout, labels, style);
    write_parties_and_metadata(&mut out, invoice, layout, labels, style);
    write_lines_table(&mut out, invoice, layout, labels, style);
    write_document_allowances_charges(&mut out, invoice, layout, labels, style);
    write_vat_and_totals(&mut out, invoice, layout, labels, style);
    write_payment_section(&mut out, invoice, layout, labels, style);
    write_notes_section(&mut out, invoice, labels, style);

    out
}

#[derive(Debug, Clone, Copy)]
struct TemplateStyle {
    margin_x: &'static str,
    margin_top: &'static str,
    margin_bottom: &'static str,
    body_size: &'static str,
    small_size: &'static str,
    title_size: &'static str,
    heading_size: &'static str,
    cell_inset_x: &'static str,
    cell_inset_y: &'static str,
    section_gap: &'static str,
    template: TemplateId,
}

impl TemplateStyle {
    const fn for_template(template: TemplateId) -> Self {
        match template {
            TemplateId::ClassicEu => Self {
                margin_x: "16mm",
                margin_top: "16mm",
                margin_bottom: "22mm",
                body_size: "9pt",
                small_size: "7.8pt",
                title_size: "18pt",
                heading_size: "9.5pt",
                cell_inset_x: "5pt",
                cell_inset_y: "4.5pt",
                section_gap: "11pt",
                template,
            },
            TemplateId::ModernMinimal => Self {
                margin_x: "17mm",
                margin_top: "14mm",
                margin_bottom: "22mm",
                body_size: "9pt",
                small_size: "7.8pt",
                title_size: "20pt",
                heading_size: "9.5pt",
                cell_inset_x: "5pt",
                cell_inset_y: "5pt",
                section_gap: "13pt",
                template,
            },
            TemplateId::CompactB2b => Self {
                margin_x: "12mm",
                margin_top: "12mm",
                margin_bottom: "18mm",
                body_size: "8pt",
                small_size: "7pt",
                title_size: "14pt",
                heading_size: "8.5pt",
                cell_inset_x: "3.5pt",
                cell_inset_y: "3pt",
                section_gap: "7pt",
                template,
            },
        }
    }
}

fn write_document_preamble(
    out: &mut String,
    invoice: &Invoice,
    layout: &LayoutConfig,
    labels: LocaleLabels,
    style: TemplateStyle,
) {
    let doc_title = format!(
        "{} {}",
        labels.document_title(invoice.type_code),
        invoice.id
    );
    let title_lit = escape_typst_string(&doc_title);
    let author_lit = escape_typst_string(&invoice.seller.name);
    let primary_lit = escape_typst_string(layout.primary_color.as_str());
    let accent_lit = escape_typst_string(layout.accent_color.as_str());
    let font_lit = escape_typst_string(layout.font_family.typst_family_name());
    let lang_lit = escape_typst_string(layout.locale.as_str());
    let paper_lit = escape_typst_string(layout.page_size.typst_paper_name());
    let page_lbl = escape_typst_string(labels.page_label);
    let of_lbl = escape_typst_string(labels.of_label);

    let _ = writeln!(out, "#let primary = rgb({primary_lit})");
    let _ = writeln!(out, "#let accent = rgb({accent_lit})");
    let _ = writeln!(out, "#let ink = rgb(\"#111827\")");
    let _ = writeln!(out, "#let muted = rgb(\"#4B5563\")");
    let _ = writeln!(out, "#let border = rgb(\"#D1D5DB\")");
    let _ = writeln!(out, "#let surface = rgb(\"#F8FAFC\")");

    // Set `date: auto` so `typst_pdf::PdfOptions::timestamp` controls exact UTC metadata sync.
    let _ = writeln!(
        out,
        "#set document(title: {title_lit}, author: {author_lit}, date: auto)"
    );
    let _ = writeln!(
        out,
        "#set text(font: {font_lit}, size: {}, fill: ink, lang: {lang_lit})",
        style.body_size
    );
    let _ = writeln!(out, "#set par(leading: 0.52em, spacing: 0.55em)");

    // Build footer content markup with strictly escaped string literals + deterministic page counter.
    let mut footer_lines_markup = String::new();
    for (idx, line) in layout.footer_lines.iter().enumerate() {
        if idx > 0 {
            footer_lines_markup.push_str("#linebreak()");
        }
        let lit = escape_typst_string(line);
        let _ = write!(footer_lines_markup, "#{lit}");
    }
    let left_footer = if footer_lines_markup.is_empty() {
        let fallback = format!(
            "{} — {}",
            invoice.seller.name,
            invoice.seller.address.country_code.as_str()
        );
        format!("#{}", escape_typst_string(&fallback))
    } else {
        footer_lines_markup
    };

    let _ = writeln!(
        out,
        "#set page(\n  paper: {paper_lit},\n  margin: (x: {}, top: {}, bottom: {}),\n  footer: [\n    #line(length: 100%, stroke: 0.5pt + border)\n    #v(3pt)\n    #grid(\n      columns: (1fr, auto),\n      align: (left, right),\n      text(size: {}, fill: muted)[{left_footer}],\n      text(size: {}, fill: muted)[#context {{ text({page_lbl}) + [ ] + counter(page).display() + [ ] + text({of_lbl}) + [ ] + str(counter(page).final().first()) }}],\n    )\n  ],\n)",
        style.margin_x, style.margin_top, style.margin_bottom, style.small_size, style.small_size
    );
}

fn write_header(
    out: &mut String,
    invoice: &Invoice,
    layout: &LayoutConfig,
    labels: LocaleLabels,
    style: TemplateStyle,
) {
    let doc_title = escape_typst_string(labels.document_title(invoice.type_code));
    let inv_id = escape_typst_string(&invoice.id);
    let seller_name = escape_typst_string(&invoice.seller.name);
    let trading_name = invoice
        .seller
        .trading_name
        .as_deref()
        .map(escape_typst_string);

    if style.template == TemplateId::ModernMinimal {
        let _ = writeln!(
            out,
            "#rect(width: 100%, height: 3.5pt, fill: accent, stroke: none)"
        );
        let _ = writeln!(out, "#v(6pt)");
    }

    let logo_block = match &layout.logo {
        Some(asset) => {
            let vpath = escape_typst_string(asset.format.virtual_path());
            let logo_h = match style.template {
                TemplateId::CompactB2b => "10mm",
                _ => "13mm",
            };
            format!("image({vpath}, height: {logo_h}, fit: \"contain\")")
        }
        None => String::new(),
    };

    let _ = writeln!(out, "#grid(");
    let _ = writeln!(out, "  columns: (1fr, auto),");
    let _ = writeln!(out, "  gutter: 12pt,");
    let _ = writeln!(out, "  align: (left + top, right + top),");

    // Left cell: optional logo + seller legal/trading name
    let _ = writeln!(out, "  [");
    if !logo_block.is_empty() {
        let _ = writeln!(out, "    #{logo_block}");
        let _ = writeln!(out, "    #v(4pt)");
    }
    let _ = writeln!(
        out,
        "    #text(size: {}, weight: \"bold\", fill: primary)[#{seller_name}]",
        match style.template {
            TemplateId::CompactB2b => "10.5pt",
            _ => "12pt",
        }
    );
    if let Some(tn) = trading_name {
        let _ = writeln!(
            out,
            "    #linebreak()#text(size: {}, fill: muted)[#{tn}]",
            style.small_size
        );
    }
    let _ = writeln!(out, "  ],");

    // Right cell: document title + invoice number
    let _ = writeln!(out, "  [");
    match style.template {
        TemplateId::ClassicEu => {
            let _ = writeln!(
                out,
                "    #block(fill: surface, stroke: 0.75pt + primary, inset: (x: 10pt, y: 6pt), radius: 2pt)["
            );
            let _ = writeln!(
                out,
                "      #text(size: {}, weight: \"bold\", fill: primary)[#{doc_title}]",
                style.title_size
            );
            let _ = writeln!(
                out,
                "      #linebreak()#text(size: {}, weight: \"bold\", fill: accent)[#{inv_id}]",
                style.heading_size
            );
            let _ = writeln!(out, "    ]");
        }
        TemplateId::ModernMinimal => {
            let _ = writeln!(
                out,
                "    #text(size: {}, weight: \"bold\", fill: accent)[#{doc_title}]",
                style.title_size
            );
            let _ = writeln!(
                out,
                "    #linebreak()#text(size: 10pt, weight: \"bold\", fill: primary)[#{inv_id}]"
            );
        }
        TemplateId::CompactB2b => {
            let _ = writeln!(
                out,
                "    #text(size: {}, weight: \"bold\", fill: primary)[#{doc_title}]",
                style.title_size
            );
            let _ = writeln!(
                out,
                "    #linebreak()#text(size: 9pt, weight: \"bold\", fill: accent)[#{inv_id}]"
            );
        }
    }
    let _ = writeln!(out, "  ],");
    let _ = writeln!(out, ")");

    match style.template {
        TemplateId::ClassicEu => {
            let _ = writeln!(out, "#v(5pt)");
            let _ = writeln!(out, "#line(length: 100%, stroke: 1.2pt + accent)");
        }
        TemplateId::ModernMinimal => {
            let _ = writeln!(out, "#v(6pt)");
            let _ = writeln!(out, "#line(length: 100%, stroke: 0.5pt + border)");
        }
        TemplateId::CompactB2b => {
            let _ = writeln!(out, "#v(4pt)");
            let _ = writeln!(out, "#line(length: 100%, stroke: 0.8pt + primary)");
        }
    }
    let _ = writeln!(out, "#v({})", style.section_gap);
}

fn write_parties_and_metadata(
    out: &mut String,
    invoice: &Invoice,
    layout: &LayoutConfig,
    labels: LocaleLabels,
    style: TemplateStyle,
) {
    let seller_lines = format_party_lines(
        &invoice.seller.name,
        &invoice.seller.address,
        invoice.seller.vat_id.as_deref(),
        invoice.seller.tax_registration_id.as_deref(),
        invoice
            .seller
            .legal_registration_id
            .as_ref()
            .map(|r| r.id.as_str()),
        invoice.seller.contact.as_ref(),
        labels,
    );
    let buyer_lines = format_party_lines(
        &invoice.buyer.name,
        &invoice.buyer.address,
        invoice.buyer.vat_id.as_deref(),
        None,
        invoice
            .buyer
            .legal_registration_id
            .as_ref()
            .map(|r| r.id.as_str()),
        invoice.buyer.contact.as_ref(),
        labels,
    );

    let mut meta_rows: Vec<(&str, String, bool)> = Vec::new();
    meta_rows.push((labels.invoice_number, invoice.id.clone(), false));
    meta_rows.push((
        labels.issue_date,
        format_date(invoice.issue_date, layout.locale),
        false,
    ));
    if let Some(due) = invoice.due_date {
        meta_rows.push((labels.due_date, format_date(due, layout.locale), false));
    }
    if let Some(delivery) = invoice.delivery_date {
        meta_rows.push((
            labels.delivery_date,
            format_date(delivery, layout.locale),
            false,
        ));
    }
    if let Some(period) = &invoice.billing_period {
        let start = period
            .start_date
            .map(|d| format_date(d, layout.locale))
            .unwrap_or_else(|| labels.not_applicable.to_owned());
        let end = period
            .end_date
            .map(|d| format_date(d, layout.locale))
            .unwrap_or_else(|| labels.not_applicable.to_owned());
        meta_rows.push((labels.billing_period, format!("{start} – {end}"), true));
    }
    if let Some(buyer_ref) = &invoice.buyer_reference {
        meta_rows.push((labels.buyer_reference, buyer_ref.clone(), false));
    }
    if let Some(po_ref) = &invoice.purchase_order_reference {
        meta_rows.push((labels.po_reference, po_ref.clone(), false));
    }
    if let Some(contract_ref) = &invoice.contract_reference {
        meta_rows.push((labels.contract_reference, contract_ref.clone(), false));
    }
    for prec in &invoice.preceding_invoices {
        let value = match prec.issue_date {
            Some(dt) => format!("{} ({})", prec.id, format_date(dt, layout.locale)),
            None => prec.id.clone(),
        };
        meta_rows.push((labels.preceding_invoice, value, false));
    }

    let _ = writeln!(out, "#grid(");
    let _ = writeln!(out, "  columns: (1fr, 1fr, 1.4fr),");
    let _ = writeln!(out, "  gutter: 8pt,");
    let _ = writeln!(out, "  align: top,");

    write_party_card(out, labels.seller_heading, &seller_lines, style);
    write_party_card(out, labels.buyer_heading, &buyer_lines, style);

    // Metadata box
    let meta_box_args = match style.template {
        TemplateId::ClassicEu => "fill: surface, stroke: 0.5pt + border, inset: 6pt, radius: 2pt",
        TemplateId::ModernMinimal => "fill: surface, stroke: (left: 2pt + accent), inset: 6pt",
        TemplateId::CompactB2b => "fill: surface, stroke: 0.5pt + border, inset: 4.5pt",
    };
    let _ = writeln!(out, "  block(width: 100%, {meta_box_args})[");
    let _ = writeln!(out, "    #table(");
    let _ = writeln!(out, "      columns: (40%, 60%),");
    let _ = writeln!(out, "      stroke: none,");
    let _ = writeln!(out, "      inset: (x: 1.5pt, y: 1.8pt),");
    let _ = writeln!(out, "      align: (left + top, right + top),");
    for (k, v, no_wrap) in &meta_rows {
        let k_lit = escape_typst_string(k);
        let v_lit = escape_typst_string(v);
        if *no_wrap {
            let _ = writeln!(
                out,
                "      text(size: {}, fill: muted)[#{k_lit}], box(text(size: {}, weight: \"bold\")[#{v_lit}]),",
                style.small_size, style.small_size
            );
        } else {
            let _ = writeln!(
                out,
                "      text(size: {}, fill: muted)[#{k_lit}], text(size: {}, weight: \"bold\")[#{v_lit}],",
                style.small_size, style.small_size
            );
        }
    }
    let _ = writeln!(out, "    )");
    let _ = writeln!(out, "  ],");
    let _ = writeln!(out, ")");
    let _ = writeln!(out, "#v({})", style.section_gap);
}

fn write_party_card(out: &mut String, heading: &str, lines: &[String], style: TemplateStyle) {
    let heading_lit = escape_typst_string(heading);
    let card_args = match style.template {
        TemplateId::ClassicEu => "stroke: 0.5pt + border, inset: 6pt, radius: 2pt",
        TemplateId::ModernMinimal => "stroke: (left: 2pt + primary), inset: (left: 7pt, y: 2pt)",
        TemplateId::CompactB2b => "stroke: 0.5pt + border, inset: 4.5pt",
    };
    let _ = writeln!(out, "  block(width: 100%, {card_args})[");
    let _ = writeln!(
        out,
        "    #text(size: {}, weight: \"bold\", fill: accent)[#{heading_lit}]",
        style.small_size
    );
    for (idx, line) in lines.iter().enumerate() {
        let lit = escape_typst_string(line);
        if idx == 0 {
            let _ = writeln!(out, "    #linebreak()#text(weight: \"bold\")[#{lit}]");
        } else {
            let _ = writeln!(
                out,
                "    #linebreak()#text(size: {})[#{lit}]",
                style.small_size
            );
        }
    }
    let _ = writeln!(out, "  ],");
}

fn format_party_lines(
    name: &str,
    address: &PostalAddress,
    vat_id: Option<&str>,
    tax_id: Option<&str>,
    reg_id: Option<&str>,
    contact: Option<&Contact>,
    labels: LocaleLabels,
) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(name.to_owned());
    if let Some(l1) = &address.line1 {
        lines.push(l1.clone());
    }
    if let Some(l2) = &address.line2 {
        lines.push(l2.clone());
    }

    let city_line = match (&address.postal_code, &address.city) {
        (Some(pc), Some(city)) => format!("{pc} {city}"),
        (Some(pc), None) => pc.clone(),
        (None, Some(city)) => city.clone(),
        (None, None) => String::new(),
    };
    let country_line = match &address.country_subdivision {
        Some(sub) => format!("{sub}, {}", address.country_code.as_str()),
        None => address.country_code.as_str().to_owned(),
    };
    if !city_line.is_empty() {
        lines.push(format!("{city_line}, {country_line}"));
    } else {
        lines.push(country_line);
    }

    if let Some(vat) = vat_id {
        lines.push(format!("{}: {vat}", labels.vat_id));
    }
    if let Some(tax) = tax_id {
        lines.push(format!("{}: {tax}", labels.tax_id));
    }
    if let Some(reg) = reg_id {
        lines.push(format!("{}: {reg}", labels.reg_id));
    }
    if let Some(c) = contact {
        let mut labeled = false;
        if let Some(n) = &c.name {
            lines.push(format!("{}: {n}", labels.contact));
            labeled = true;
        }
        if let Some(p) = &c.phone {
            let nb_phone = p.replace(' ', "\u{00A0}");
            if labeled {
                lines.push(nb_phone);
            } else {
                lines.push(format!("{}: {nb_phone}", labels.contact));
                labeled = true;
            }
        }
        if let Some(e) = &c.email {
            if !labeled {
                lines.push(format!("{}:", labels.contact));
            }
            lines.push(e.clone());
        }
    }
    lines
}

fn write_lines_table(
    out: &mut String,
    invoice: &Invoice,
    layout: &LayoutConfig,
    labels: LocaleLabels,
    style: TemplateStyle,
) {
    let cols = layout.show_columns;
    let mut col_widths: Vec<&'static str> = vec!["auto"]; // Pos
    let mut alignments: Vec<&'static str> = vec!["left"];
    let mut headers: Vec<&'static str> = vec![labels.col_pos];

    if cols.sku {
        col_widths.push("auto");
        alignments.push("left");
        headers.push(labels.col_sku);
    }
    col_widths.push("1fr"); // Description
    alignments.push("left");
    headers.push(labels.col_description);

    col_widths.push("auto"); // Qty
    alignments.push("right");
    headers.push(labels.col_qty);

    if cols.unit {
        col_widths.push("auto");
        alignments.push("left");
        headers.push(labels.col_unit);
    }
    col_widths.push("auto"); // Unit Price
    alignments.push("right");
    headers.push(labels.col_unit_price);

    if cols.discount {
        col_widths.push("auto");
        alignments.push("right");
        headers.push(labels.col_discount);
    }
    if cols.vat_rate {
        col_widths.push("auto");
        alignments.push("right");
        headers.push(labels.col_vat);
    }
    col_widths.push("auto"); // Net
    alignments.push("right");
    headers.push(labels.col_net);

    let table_stroke = match style.template {
        TemplateId::ClassicEu | TemplateId::CompactB2b => "0.5pt + border",
        TemplateId::ModernMinimal => "(x: none, top: none, bottom: 0.5pt + border)",
    };

    let _ = writeln!(out, "#table(");
    let _ = writeln!(out, "  columns: ({}),", col_widths.join(", "));
    let _ = writeln!(out, "  align: ({}),", alignments.join(", "));
    let _ = writeln!(
        out,
        "  inset: (x: {}, y: {}),",
        style.cell_inset_x, style.cell_inset_y
    );
    let _ = writeln!(out, "  stroke: {table_stroke},");
    let _ = writeln!(
        out,
        "  fill: (_, y) => if y == 0 {{ primary }} else if calc.odd(y) {{ none }} else {{ surface }},"
    );
    let _ = writeln!(out, "  table.header(");
    for h in &headers {
        let lit = escape_typst_string(h);
        let _ = writeln!(
            out,
            "    text(size: {}, weight: \"bold\", fill: white)[#{lit}],",
            style.small_size
        );
    }
    let _ = writeln!(out, "  ),");

    for line in &invoice.lines {
        write_invoice_line_cells(out, line, invoice, layout, labels, style);
    }

    let _ = writeln!(out, ")");
    let _ = writeln!(out, "#v({})", style.section_gap);
}

fn write_invoice_line_cells(
    out: &mut String,
    line: &InvoiceLine,
    invoice: &Invoice,
    layout: &LayoutConfig,
    labels: LocaleLabels,
    style: TemplateStyle,
) {
    let cols = layout.show_columns;
    let id_lit = escape_typst_string(&line.id);
    let _ = writeln!(out, "  [#{id_lit}],");

    if cols.sku {
        let sku = line
            .item
            .seller_id
            .as_deref()
            .unwrap_or(labels.not_applicable);
        let sku_lit = escape_typst_string(sku);
        let _ = writeln!(
            out,
            "  text(size: {}, fill: muted)[#{sku_lit}],",
            style.small_size
        );
    }

    // Item name + optional description
    let name_lit = escape_typst_string(&line.item.name);
    if let Some(desc) = &line.item.description {
        let desc_lit = escape_typst_string(desc);
        let _ = writeln!(
            out,
            "  [#text(weight: \"bold\")[#{name_lit}]#linebreak()#text(size: {}, fill: muted)[#{desc_lit}]],",
            style.small_size
        );
    } else {
        let _ = writeln!(out, "  text(weight: \"bold\")[#{name_lit}],");
    }

    let qty_lit = escape_typst_string(&format_quantity(line.quantity, layout.locale));
    let _ = writeln!(out, "  [#{qty_lit}],");

    if cols.unit {
        let unit_lit = escape_typst_string(line.unit_code.as_str());
        let _ = writeln!(
            out,
            "  text(size: {}, fill: muted)[#{unit_lit}],",
            style.small_size
        );
    }

    let mut price_str =
        format_unit_price(line.price.net_amount, invoice.currency_code, layout.locale);
    let base_qty = line.price.effective_base_quantity();
    if base_qty.as_decimal() != rust_decimal::Decimal::ONE {
        let base_str = format_quantity(base_qty, layout.locale);
        let _ = write!(price_str, " / {base_str}");
    }
    let price_lit = escape_typst_string(&price_str);
    let _ = writeln!(out, "  [#{price_lit}],");

    if cols.discount {
        let adj_text = if line.allowances_charges.is_empty() {
            labels.not_applicable.to_owned()
        } else {
            let parts: Vec<String> = line
                .allowances_charges
                .iter()
                .map(|ac| {
                    let sign = if ac.is_charge { "+" } else { "-" };
                    let amt = format_money(ac.amount, invoice.currency_code, layout.locale);
                    format!("{sign}{amt}")
                })
                .collect();
            parts.join(", ")
        };
        let adj_lit = escape_typst_string(&adj_text);
        let _ = writeln!(
            out,
            "  text(size: {}, fill: muted)[#{adj_lit}],",
            style.small_size
        );
    }

    if cols.vat_rate {
        let vat_str = match line.tax.rate_percent {
            Some(rate) => format!(
                "{} {}",
                line.tax.category_code.as_str(),
                format_rate(rate, layout.locale)
            ),
            None => format!(
                "{} ({})",
                line.tax.category_code.as_str(),
                labels.not_applicable
            ),
        };
        let vat_lit = escape_typst_string(&vat_str);
        let _ = writeln!(out, "  text(size: {})[#{vat_lit}],", style.small_size);
    }

    let net_lit = escape_typst_string(&format_money(
        line.net_amount,
        invoice.currency_code,
        layout.locale,
    ));
    let _ = writeln!(out, "  text(weight: \"bold\")[#{net_lit}],");
}

fn write_document_allowances_charges(
    out: &mut String,
    invoice: &Invoice,
    layout: &LayoutConfig,
    labels: LocaleLabels,
    style: TemplateStyle,
) {
    if invoice.document_allowances_charges.is_empty() {
        return;
    }

    let heading_lit = escape_typst_string(labels.doc_adjustments_heading);
    let _ = writeln!(
        out,
        "#text(size: {}, weight: \"bold\", fill: primary)[#{heading_lit}]",
        style.heading_size
    );
    let _ = writeln!(out, "#v(3pt)");
    let _ = writeln!(out, "#table(");
    let _ = writeln!(out, "  columns: (auto, 1fr, auto, auto),");
    let _ = writeln!(out, "  align: (left, left, right, right),");
    let _ = writeln!(
        out,
        "  inset: (x: {}, y: {}),",
        style.cell_inset_x, style.cell_inset_y
    );
    let _ = writeln!(out, "  stroke: 0.5pt + border,");

    for ac in &invoice.document_allowances_charges {
        let kind = if ac.is_charge {
            labels.charge_label
        } else {
            labels.allowance_label
        };
        let reason = match (&ac.reason, &ac.reason_code) {
            (Some(r), Some(c)) => format!("{r} ({})", c.as_str()),
            (Some(r), None) => r.clone(),
            (None, Some(c)) => c.as_str().to_owned(),
            (None, None) => labels.not_applicable.to_owned(),
        };
        let vat = match ac.tax_rate_percent {
            Some(r) => format!(
                "{} {}",
                ac.tax_category_code.as_str(),
                format_rate(r, layout.locale)
            ),
            None => ac.tax_category_code.as_str().to_owned(),
        };
        let sign = if ac.is_charge { "+" } else { "-" };
        let amount = format!(
            "{sign}{}",
            format_money(ac.amount, invoice.currency_code, layout.locale)
        );

        let kind_lit = escape_typst_string(kind);
        let reason_lit = escape_typst_string(&reason);
        let vat_lit = escape_typst_string(&vat);
        let amt_lit = escape_typst_string(&amount);

        let _ = writeln!(
            out,
            "  text(size: {}, weight: \"bold\")[#{kind_lit}], text(size: {})[#{reason_lit}], text(size: {}, fill: muted)[#{vat_lit}], text(size: {}, weight: \"bold\")[#{amt_lit}],",
            style.small_size, style.small_size, style.small_size, style.small_size
        );
    }

    let _ = writeln!(out, ")");
    let _ = writeln!(out, "#v({})", style.section_gap);
}

fn write_vat_and_totals(
    out: &mut String,
    invoice: &Invoice,
    layout: &LayoutConfig,
    labels: LocaleLabels,
    style: TemplateStyle,
) {
    let vat_heading = escape_typst_string(labels.vat_breakdown_heading);
    let totals_heading = escape_typst_string(labels.totals_heading);
    let col_cat = escape_typst_string(labels.vat_category);
    let col_rate = escape_typst_string(labels.vat_rate);
    let col_base = escape_typst_string(labels.taxable_amount);
    let col_tax = escape_typst_string(labels.vat_amount);

    let _ = writeln!(out, "#grid(");
    let _ = writeln!(out, "  columns: (1.15fr, 0.85fr),");
    let _ = writeln!(out, "  gutter: 12pt,");
    let _ = writeln!(out, "  align: top,");

    // Left column: VAT breakdown table + exemption reasons
    let _ = writeln!(out, "  [");
    let _ = writeln!(
        out,
        "    #text(size: {}, weight: \"bold\", fill: primary)[#{vat_heading}]",
        style.heading_size
    );
    let _ = writeln!(out, "    #v(3pt)");
    let _ = writeln!(out, "    #table(");
    let _ = writeln!(out, "      columns: (auto, auto, 1fr, 1fr),");
    let _ = writeln!(out, "      align: (left, right, right, right),");
    let _ = writeln!(
        out,
        "      inset: (x: {}, y: {}),",
        style.cell_inset_x, style.cell_inset_y
    );
    let _ = writeln!(out, "      stroke: 0.5pt + border,");
    let _ = writeln!(
        out,
        "      fill: (_, y) => if y == 0 {{ surface }} else {{ none }},"
    );
    let _ = writeln!(
        out,
        "      text(size: {}, weight: \"bold\")[#{col_cat}], text(size: {}, weight: \"bold\")[#{col_rate}], text(size: {}, weight: \"bold\")[#{col_base}], text(size: {}, weight: \"bold\")[#{col_tax}],",
        style.small_size, style.small_size, style.small_size, style.small_size
    );

    let mut exemptions: Vec<String> = Vec::new();
    for tb in &invoice.tax_breakdown {
        let cat_lit = escape_typst_string(tb.category_code.as_str());
        let rate_str = match tb.rate_percent {
            Some(r) => format_rate(r, layout.locale),
            None => labels.not_applicable.to_owned(),
        };
        let rate_lit = escape_typst_string(&rate_str);
        let base_lit = escape_typst_string(&format_money(
            tb.taxable_amount,
            invoice.currency_code,
            layout.locale,
        ));
        let tax_lit = escape_typst_string(&format_money(
            tb.tax_amount,
            invoice.currency_code,
            layout.locale,
        ));

        let _ = writeln!(
            out,
            "      text(size: {})[#{cat_lit}], text(size: {})[#{rate_lit}], text(size: {})[#{base_lit}], text(size: {})[#{tax_lit}],",
            style.small_size, style.small_size, style.small_size, style.small_size
        );

        match (&tb.exemption_reason, &tb.exemption_reason_code) {
            (Some(reason), Some(code)) => {
                exemptions.push(format!(
                    "{}: {reason} ({})",
                    tb.category_code.as_str(),
                    code.as_str()
                ));
            }
            (Some(reason), None) => {
                exemptions.push(format!("{}: {reason}", tb.category_code.as_str()));
            }
            (None, Some(code)) => {
                exemptions.push(format!("{}: {}", tb.category_code.as_str(), code.as_str()));
            }
            (None, None) => {}
        }
    }
    let _ = writeln!(out, "    )");

    if !exemptions.is_empty() {
        let ex_lbl = escape_typst_string(labels.exemption_reason);
        let _ = writeln!(out, "    #v(4pt)");
        let _ = writeln!(
            out,
            "    #text(size: {}, weight: \"bold\", fill: muted)[#{ex_lbl}:]",
            style.small_size
        );
        for ex in &exemptions {
            let ex_lit = escape_typst_string(ex);
            let _ = writeln!(
                out,
                "    #linebreak()#text(size: {}, fill: muted)[#{ex_lit}]",
                style.small_size
            );
        }
    }
    let _ = writeln!(out, "  ],");

    // Right column: Totals summary box
    let totals = &invoice.totals;
    let totals_box_args = match style.template {
        TemplateId::ClassicEu => "fill: surface, stroke: 0.75pt + primary, inset: 7pt, radius: 2pt",
        TemplateId::ModernMinimal => "fill: surface, stroke: (top: 2pt + accent), inset: 7pt",
        TemplateId::CompactB2b => "fill: surface, stroke: 0.5pt + primary, inset: 5pt",
    };

    let _ = writeln!(out, "  block(width: 100%, {totals_box_args})[");
    let _ = writeln!(
        out,
        "    #text(size: {}, weight: \"bold\", fill: primary)[#{totals_heading}]",
        style.heading_size
    );
    let _ = writeln!(out, "    #v(3pt)");
    let _ = writeln!(out, "    #table(");
    let _ = writeln!(out, "      columns: (1fr, auto),");
    let _ = writeln!(out, "      align: (left, right),");
    let _ = writeln!(out, "      stroke: none,");
    let _ = writeln!(out, "      inset: (x: 2pt, y: 2pt),");

    write_total_row(
        out,
        labels.line_net_total,
        &format_money(totals.line_net_total, invoice.currency_code, layout.locale),
        style.small_size,
        false,
    );
    if let Some(allow) = totals.allowances_total {
        write_total_row(
            out,
            labels.allowances_total,
            &format!(
                "-{}",
                format_money(allow, invoice.currency_code, layout.locale)
            ),
            style.small_size,
            false,
        );
    }
    if let Some(chg) = totals.charges_total {
        write_total_row(
            out,
            labels.charges_total,
            &format!(
                "+{}",
                format_money(chg, invoice.currency_code, layout.locale)
            ),
            style.small_size,
            false,
        );
    }
    write_total_row(
        out,
        labels.tax_exclusive_total,
        &format_money(
            totals.tax_exclusive_amount,
            invoice.currency_code,
            layout.locale,
        ),
        style.small_size,
        false,
    );
    write_total_row(
        out,
        labels.tax_total,
        &format_money(totals.tax_total, invoice.currency_code, layout.locale),
        style.small_size,
        false,
    );
    if let (Some(tax_ccy), Some(tax_acc)) = (
        invoice.tax_currency_code,
        totals.tax_total_in_accounting_currency,
    ) {
        write_total_row(
            out,
            labels.tax_accounting_total,
            &format_money(tax_acc, tax_ccy, layout.locale),
            style.small_size,
            false,
        );
    }
    write_total_row(
        out,
        labels.tax_inclusive_total,
        &format_money(
            totals.tax_inclusive_amount,
            invoice.currency_code,
            layout.locale,
        ),
        style.body_size,
        true,
    );
    if let Some(prepaid) = totals.prepaid_amount {
        write_total_row(
            out,
            labels.prepaid_amount,
            &format!(
                "-{}",
                format_money(prepaid, invoice.currency_code, layout.locale)
            ),
            style.small_size,
            false,
        );
    }
    if let Some(rounding) = totals.rounding_amount {
        write_total_row(
            out,
            labels.rounding_amount,
            &format_money(rounding, invoice.currency_code, layout.locale),
            style.small_size,
            false,
        );
    }
    let _ = writeln!(out, "      table.hline(stroke: 0.75pt + accent),");
    let payable_lbl = escape_typst_string(labels.payable_amount);
    let payable_val = escape_typst_string(&format_money(
        totals.payable_amount,
        invoice.currency_code,
        layout.locale,
    ));
    let _ = writeln!(
        out,
        "      text(size: {}, weight: \"bold\", fill: accent)[#{payable_lbl}], text(size: {}, weight: \"bold\", fill: accent)[#{payable_val}],",
        style.heading_size, style.heading_size
    );

    let _ = writeln!(out, "    )");
    let _ = writeln!(out, "  ],");
    let _ = writeln!(out, ")");
    let _ = writeln!(out, "#v({})", style.section_gap);
}

fn write_total_row(out: &mut String, label: &str, value: &str, size: &str, bold: bool) {
    let l_lit = escape_typst_string(label);
    let v_lit = escape_typst_string(value);
    if bold {
        let _ = writeln!(
            out,
            "      text(size: {size}, weight: \"bold\")[#{l_lit}], text(size: {size}, weight: \"bold\")[#{v_lit}],",
        );
    } else {
        let _ = writeln!(
            out,
            "      text(size: {size}, fill: muted)[#{l_lit}], text(size: {size})[#{v_lit}],",
        );
    }
}

fn write_payment_section(
    out: &mut String,
    invoice: &Invoice,
    _layout: &LayoutConfig,
    labels: LocaleLabels,
    style: TemplateStyle,
) {
    let Some(payment) = &invoice.payment else {
        return;
    };

    let mut rows: Vec<(&str, String)> = Vec::new();
    if let Some(terms) = &payment.terms_description {
        rows.push((labels.payment_terms, terms.clone()));
    }
    if let Some(means) = payment.means_code {
        rows.push((labels.payment_means, means.as_str().to_owned()));
    }
    if let Some(remit) = &payment.remittance_information {
        rows.push((labels.payment_reference, remit.clone()));
    }
    if let Some(ct) = &payment.credit_transfer {
        rows.push((labels.iban, ct.iban.clone()));
        if let Some(bic) = &ct.bic {
            rows.push((labels.bic, bic.clone()));
        }
        if let Some(acc) = &ct.account_name {
            rows.push((labels.account_name, acc.clone()));
        }
    }

    if rows.is_empty() {
        return;
    }

    let heading_lit = escape_typst_string(labels.payment_heading);
    let _ = writeln!(
        out,
        "#block(width: 100%, fill: surface, stroke: 0.5pt + border, inset: 6pt, radius: 2pt)["
    );
    let _ = writeln!(
        out,
        "  #text(size: {}, weight: \"bold\", fill: primary)[#{heading_lit}]",
        style.heading_size
    );
    let _ = writeln!(out, "  #v(3pt)");
    let _ = writeln!(out, "  #table(");
    let _ = writeln!(out, "    columns: (auto, 1fr),");
    let _ = writeln!(out, "    stroke: none,");
    let _ = writeln!(out, "    inset: (x: 3pt, y: 1.8pt),");
    for (k, v) in &rows {
        let k_lit = escape_typst_string(k);
        let v_lit = escape_typst_string(v);
        let _ = writeln!(
            out,
            "    text(size: {}, fill: muted)[#{k_lit}:], text(size: {}, weight: \"bold\")[#{v_lit}],",
            style.small_size, style.small_size
        );
    }
    let _ = writeln!(out, "  )");
    let _ = writeln!(out, "]");
    let _ = writeln!(out, "#v({})", style.section_gap);
}

fn write_notes_section(
    out: &mut String,
    invoice: &Invoice,
    labels: LocaleLabels,
    style: TemplateStyle,
) {
    if invoice.notes.is_empty() {
        return;
    }

    let heading_lit = escape_typst_string(labels.notes_heading);
    let _ = writeln!(
        out,
        "#text(size: {}, weight: \"bold\", fill: primary)[#{heading_lit}]",
        style.heading_size
    );
    let _ = writeln!(out, "#v(2pt)");
    for note in &invoice.notes {
        let text = match &note.subject_code {
            Some(code) => format!("[{code}] {}", note.text),
            None => note.text.clone(),
        };
        let lit = escape_typst_string(&text);
        let _ = writeln!(
            out,
            "#text(size: {}, fill: muted)[#{lit}]#linebreak()",
            style.small_size
        );
    }
}
