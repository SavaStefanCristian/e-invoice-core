//! Deterministic Factur-X 1.09.2 / ZUGFeRD 2.5.2 / XRechnung XMP extension schema merger.
//!
//! Parses Typst's existing PDF/A-3b XMP metadata packet with `quick-xml`, preserves
//! `pdfaid:part` (`3`), `pdfaid:conformance` (`B`), `<?xpacket ...?>` wrappers, and all
//! existing `/Info`-synchronized properties, and merges the Factur-X `fx:*` properties
//! and ISO 19005-3 `pdfaExtension:schemas` declaration without ever emitting a duplicate
//! `pdfaExtension:schemas` element.

use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};

use crate::attachment::EmbeddedXmlAsset;
use crate::error::RenderError;

/// Factur-X 1.0 / ZUGFeRD 2.x XMP namespace URI.
pub(crate) const FACTURX_XMP_NAMESPACE: &str =
    "urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#";

/// ISO 19005-3 PDF/A Extension Schema namespace URI (`pdfaExtension`).
pub(crate) const PDFA_EXTENSION_NS: &str = "http://www.aiim.org/pdfa/ns/extension/";

/// ISO 19005-3 PDF/A Schema namespace URI (`pdfaSchema`).
pub(crate) const PDFA_SCHEMA_NS: &str = "http://www.aiim.org/pdfa/ns/schema#";

/// ISO 19005-3 PDF/A Property namespace URI (`pdfaProperty`).
pub(crate) const PDFA_PROPERTY_NS: &str = "http://www.aiim.org/pdfa/ns/property#";

/// Merges Factur-X/ZUGFeRD XMP properties and extension schema into an existing PDF/A-3b
/// XMP metadata packet, returning the updated UTF-8 XMP XML string.
pub(crate) fn merge_facturx_xmp(
    existing_xmp: &str,
    embedded_xml: &EmbeddedXmlAsset,
) -> Result<String, RenderError> {
    let scan = scan_xmp(existing_xmp)?;

    if !scan.has_pdfaid_part_3 || !scan.has_pdfaid_conformance_b {
        return Err(RenderError::XmpMerge {
            reason: "base XMP packet is missing pdfaid:part=3 or pdfaid:conformance=B".to_owned(),
        });
    }

    let Some(rdf_close_start) = scan.rdf_close_start else {
        return Err(RenderError::XmpMerge {
            reason: "base XMP packet is missing closing </rdf:RDF> element".to_owned(),
        });
    };

    let fx_description = build_fx_description(embedded_xml);
    let fx_schema_li = build_fx_schema_li();

    let merged = match scan.existing_schemas_bag_close_start {
        Some(bag_close_start) => {
            if bag_close_start >= rdf_close_start {
                return Err(RenderError::XmpMerge {
                    reason: "invalid XMP structure: pdfaExtension:schemas rdf:Bag closes after </rdf:RDF>".to_owned(),
                });
            }
            let prefix =
                existing_xmp
                    .get(..bag_close_start)
                    .ok_or_else(|| RenderError::XmpMerge {
                        reason: "invalid UTF-8 boundary before existing </rdf:Bag>".to_owned(),
                    })?;
            let middle = existing_xmp
                .get(bag_close_start..rdf_close_start)
                .ok_or_else(|| RenderError::XmpMerge {
                    reason: "invalid UTF-8 boundary between </rdf:Bag> and </rdf:RDF>".to_owned(),
                })?;
            let suffix =
                existing_xmp
                    .get(rdf_close_start..)
                    .ok_or_else(|| RenderError::XmpMerge {
                        reason: "invalid UTF-8 boundary at </rdf:RDF>".to_owned(),
                    })?;

            let mut out = String::with_capacity(
                existing_xmp.len() + fx_schema_li.len() + fx_description.len() + 16,
            );
            out.push_str(prefix);
            out.push('\n');
            out.push_str(&fx_schema_li);
            out.push('\n');
            out.push_str(middle);
            out.push('\n');
            out.push_str(&fx_description);
            out.push('\n');
            out.push_str(suffix);
            out
        }
        None => {
            let ext_description = build_extension_schema_description(&fx_schema_li);
            let prefix =
                existing_xmp
                    .get(..rdf_close_start)
                    .ok_or_else(|| RenderError::XmpMerge {
                        reason: "invalid UTF-8 boundary before </rdf:RDF>".to_owned(),
                    })?;
            let suffix =
                existing_xmp
                    .get(rdf_close_start..)
                    .ok_or_else(|| RenderError::XmpMerge {
                        reason: "invalid UTF-8 boundary at </rdf:RDF>".to_owned(),
                    })?;

            let mut out = String::with_capacity(
                existing_xmp.len() + ext_description.len() + fx_description.len() + 16,
            );
            out.push_str(prefix);
            out.push('\n');
            out.push_str(&fx_description);
            out.push('\n');
            out.push_str(&ext_description);
            out.push('\n');
            out.push_str(suffix);
            out
        }
    };

    verify_merged_xmp(&merged)?;
    Ok(merged)
}

#[derive(Debug, Default)]
struct XmpScan {
    has_pdfaid_part_3: bool,
    has_pdfaid_conformance_b: bool,
    schemas_element_count: usize,
    existing_schemas_bag_close_start: Option<usize>,
    rdf_close_start: Option<usize>,
    fx_properties_seen: usize,
}

fn scan_xmp(xmp: &str) -> Result<XmpScan, RenderError> {
    let mut reader = Reader::from_str(xmp);
    reader.config_mut().check_end_names = true;

    let mut scan = XmpScan::default();
    let mut in_schemas_depth: usize = 0;
    let mut in_schemas_bag_depth: usize = 0;
    let mut in_pdfaid_part = false;
    let mut in_pdfaid_conformance = false;

    loop {
        let pos_before = usize::try_from(reader.buffer_position()).unwrap_or(0);
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let qname = e.name();
                let raw_name =
                    std::str::from_utf8(qname.as_ref()).map_err(|_| RenderError::XmpMerge {
                        reason: "XMP element name is not valid UTF-8".to_owned(),
                    })?;
                let local = local_name(raw_name);

                inspect_description_attributes(e, &mut scan)?;

                if is_pdfa_extension_schemas(raw_name) {
                    scan.schemas_element_count += 1;
                    in_schemas_depth += 1;
                } else if in_schemas_depth > 0 && local == "Bag" {
                    in_schemas_bag_depth += 1;
                } else if is_pdfaid_part(raw_name) {
                    in_pdfaid_part = true;
                } else if is_pdfaid_conformance(raw_name) {
                    in_pdfaid_conformance = true;
                } else if is_fx_property(raw_name) {
                    scan.fx_properties_seen += 1;
                }
            }
            Ok(Event::Empty(ref e)) => {
                let qname = e.name();
                let raw_name =
                    std::str::from_utf8(qname.as_ref()).map_err(|_| RenderError::XmpMerge {
                        reason: "XMP element name is not valid UTF-8".to_owned(),
                    })?;
                inspect_description_attributes(e, &mut scan)?;
                if is_pdfa_extension_schemas(raw_name) {
                    scan.schemas_element_count += 1;
                }
            }
            Ok(Event::Text(ref t)) => {
                if in_pdfaid_part || in_pdfaid_conformance {
                    let decoded = t.decode().map_err(|err| RenderError::XmpMerge {
                        reason: format!("failed to decode XMP text node: {err}"),
                    })?;
                    let trimmed = decoded.trim();
                    if in_pdfaid_part && trimmed == "3" {
                        scan.has_pdfaid_part_3 = true;
                    }
                    if in_pdfaid_conformance && trimmed.eq_ignore_ascii_case("B") {
                        scan.has_pdfaid_conformance_b = true;
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let qname = e.name();
                let raw_name =
                    std::str::from_utf8(qname.as_ref()).map_err(|_| RenderError::XmpMerge {
                        reason: "XMP closing tag is not valid UTF-8".to_owned(),
                    })?;
                let local = local_name(raw_name);

                if in_schemas_bag_depth > 0 && local == "Bag" {
                    in_schemas_bag_depth -= 1;
                    if in_schemas_bag_depth == 0 && scan.existing_schemas_bag_close_start.is_none()
                    {
                        scan.existing_schemas_bag_close_start = find_tag_start(xmp, pos_before);
                    }
                } else if is_pdfa_extension_schemas(raw_name) && in_schemas_depth > 0 {
                    in_schemas_depth -= 1;
                } else if is_pdfaid_part(raw_name) {
                    in_pdfaid_part = false;
                } else if is_pdfaid_conformance(raw_name) {
                    in_pdfaid_conformance = false;
                } else if local == "RDF" {
                    scan.rdf_close_start = find_tag_start(xmp, pos_before);
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(err) => {
                return Err(RenderError::XmpMerge {
                    reason: format!("malformed XMP XML: {err}"),
                });
            }
        }
    }

    Ok(scan)
}

fn find_tag_start(xml: &str, hint_pos: usize) -> Option<usize> {
    let tail = xml.get(hint_pos..)?;
    let rel = tail.find('<')?;
    Some(hint_pos + rel)
}

fn inspect_description_attributes(
    e: &quick_xml::events::BytesStart<'_>,
    scan: &mut XmpScan,
) -> Result<(), RenderError> {
    for attr_res in e.attributes() {
        let attr = attr_res.map_err(|err| RenderError::XmpMerge {
            reason: format!("malformed XMP attribute: {err}"),
        })?;
        let key = std::str::from_utf8(attr.key.as_ref()).map_err(|_| RenderError::XmpMerge {
            reason: "XMP attribute name is not valid UTF-8".to_owned(),
        })?;
        let val = attr
            .normalized_value(XmlVersion::Explicit1_0)
            .map_err(|err| RenderError::XmpMerge {
                reason: format!("failed to decode XMP attribute `{key}`: {err}"),
            })?;
        if is_pdfaid_part(key) && val.trim() == "3" {
            scan.has_pdfaid_part_3 = true;
        } else if is_pdfaid_conformance(key) && val.trim().eq_ignore_ascii_case("B") {
            scan.has_pdfaid_conformance_b = true;
        }
    }
    Ok(())
}

fn local_name(qname: &str) -> &str {
    qname.rsplit(':').next().unwrap_or(qname)
}

fn is_pdfa_extension_schemas(qname: &str) -> bool {
    qname == "pdfaExtension:schemas"
        || (qname.contains(':')
            && local_name(qname) == "schemas"
            && qname.starts_with("pdfaExtension"))
}

fn is_pdfaid_part(qname: &str) -> bool {
    qname == "pdfaid:part"
}

fn is_pdfaid_conformance(qname: &str) -> bool {
    qname == "pdfaid:conformance"
}

fn is_fx_property(qname: &str) -> bool {
    matches!(
        qname,
        "fx:DocumentType" | "fx:DocumentFileName" | "fx:Version" | "fx:ConformanceLevel"
    )
}

fn xml_escape_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

fn build_fx_description(embedded_xml: &EmbeddedXmlAsset) -> String {
    let filename = xml_escape_text(&embedded_xml.filename);
    let version = xml_escape_text(&embedded_xml.fx_version);
    let conformance = xml_escape_text(&embedded_xml.conformance_level);

    // Per Factur-X 1.09.2 / ZUGFeRD 2.5.2 & SPEC.md §7, fx:DocumentType is always "INVOICE"
    // for both commercial invoices (380) and credit notes (381).
    format!(
        "    <rdf:Description rdf:about=\"\" xmlns:fx=\"{FACTURX_XMP_NAMESPACE}\">\n\
         \x20     <fx:DocumentType>INVOICE</fx:DocumentType>\n\
         \x20     <fx:DocumentFileName>{filename}</fx:DocumentFileName>\n\
         \x20     <fx:Version>{version}</fx:Version>\n\
         \x20     <fx:ConformanceLevel>{conformance}</fx:ConformanceLevel>\n\
         \x20   </rdf:Description>"
    )
}

fn build_fx_schema_li() -> String {
    format!(
        "          <rdf:li rdf:parseType=\"Resource\" xmlns:pdfaSchema=\"{PDFA_SCHEMA_NS}\" xmlns:pdfaProperty=\"{PDFA_PROPERTY_NS}\">\n\
         \x20           <pdfaSchema:schema>Factur-X PDFA Extension Schema</pdfaSchema:schema>\n\
         \x20           <pdfaSchema:namespaceURI>{FACTURX_XMP_NAMESPACE}</pdfaSchema:namespaceURI>\n\
         \x20           <pdfaSchema:prefix>fx</pdfaSchema:prefix>\n\
         \x20           <pdfaSchema:property>\n\
         \x20             <rdf:Seq>\n\
         \x20               <rdf:li rdf:parseType=\"Resource\">\n\
         \x20                 <pdfaProperty:name>DocumentFileName</pdfaProperty:name>\n\
         \x20                 <pdfaProperty:valueType>Text</pdfaProperty:valueType>\n\
         \x20                 <pdfaProperty:category>external</pdfaProperty:category>\n\
         \x20                 <pdfaProperty:description>The name of the embedded XML document</pdfaProperty:description>\n\
         \x20               </rdf:li>\n\
         \x20               <rdf:li rdf:parseType=\"Resource\">\n\
         \x20                 <pdfaProperty:name>DocumentType</pdfaProperty:name>\n\
         \x20                 <pdfaProperty:valueType>Text</pdfaProperty:valueType>\n\
         \x20                 <pdfaProperty:category>external</pdfaProperty:category>\n\
         \x20                 <pdfaProperty:description>The type of the hybrid document in capital letters, e.g. INVOICE or ORDER</pdfaProperty:description>\n\
         \x20               </rdf:li>\n\
         \x20               <rdf:li rdf:parseType=\"Resource\">\n\
         \x20                 <pdfaProperty:name>Version</pdfaProperty:name>\n\
         \x20                 <pdfaProperty:valueType>Text</pdfaProperty:valueType>\n\
         \x20                 <pdfaProperty:category>external</pdfaProperty:category>\n\
         \x20                 <pdfaProperty:description>The actual version of the standard applying to the embedded XML document</pdfaProperty:description>\n\
         \x20               </rdf:li>\n\
         \x20               <rdf:li rdf:parseType=\"Resource\">\n\
         \x20                 <pdfaProperty:name>ConformanceLevel</pdfaProperty:name>\n\
         \x20                 <pdfaProperty:valueType>Text</pdfaProperty:valueType>\n\
         \x20                 <pdfaProperty:category>external</pdfaProperty:category>\n\
         \x20                 <pdfaProperty:description>The conformance level of the embedded XML document</pdfaProperty:description>\n\
         \x20               </rdf:li>\n\
         \x20             </rdf:Seq>\n\
         \x20           </pdfaSchema:property>\n\
         \x20         </rdf:li>"
    )
}

fn build_extension_schema_description(fx_schema_li: &str) -> String {
    format!(
        "    <rdf:Description rdf:about=\"\" xmlns:pdfaExtension=\"{PDFA_EXTENSION_NS}\" xmlns:pdfaSchema=\"{PDFA_SCHEMA_NS}\" xmlns:pdfaProperty=\"{PDFA_PROPERTY_NS}\">\n\
         \x20     <pdfaExtension:schemas>\n\
         \x20       <rdf:Bag>\n\
         {fx_schema_li}\n\
         \x20       </rdf:Bag>\n\
         \x20     </pdfaExtension:schemas>\n\
         \x20   </rdf:Description>"
    )
}

fn verify_merged_xmp(merged: &str) -> Result<(), RenderError> {
    let scan = scan_xmp(merged)?;
    if !scan.has_pdfaid_part_3 || !scan.has_pdfaid_conformance_b {
        return Err(RenderError::XmpMerge {
            reason: "merged XMP lost pdfaid:part=3 or pdfaid:conformance=B".to_owned(),
        });
    }
    if scan.schemas_element_count != 1 {
        return Err(RenderError::XmpMerge {
            reason: format!(
                "merged XMP must contain exactly 1 pdfaExtension:schemas element, found {}",
                scan.schemas_element_count
            ),
        });
    }
    if scan.fx_properties_seen != 4 {
        return Err(RenderError::XmpMerge {
            reason: format!(
                "merged XMP must contain all 4 Factur-X fx:* properties, found {}",
                scan.fx_properties_seen
            ),
        });
    }
    Ok(())
}
