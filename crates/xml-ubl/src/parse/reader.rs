//! Hardened streaming namespace-aware XML reader for untrusted OASIS UBL 2.1
//! `Invoice` and `CreditNote` documents.
//!
//! Enforces strict UTF-8 / BOM / XML declaration checks, blocks `<!DOCTYPE` and custom
//! `&entity;` references, enforces [`ParseLimits`] (including zero bounds without underflow),
//! matches elements strictly on `(namespace_uri, local_name)`, tracks canonical normalized
//! XPaths, records non-fatal [`ParseWarning`] entries for unmapped subtrees, and accumulates
//! deferred document-currency `@currencyID` checks.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::str::FromStr;

use e_invoice_schema::{
    CurrencyCode, ParseError, ParseLimitKind, ParseLimits, ParseWarning, ParseWarningKind,
};
use jiff::civil::Date;
use quick_xml::escape::EscapeError;
use quick_xml::events::{BytesDecl, BytesRef, BytesStart, Event};
use quick_xml::name::ResolveResult;
use quick_xml::{Error as XmlError, NsReader, XmlVersion};

pub(crate) const NS_UBL_INVOICE: &str = "urn:oasis:names:specification:ubl:schema:xsd:Invoice-2";
pub(crate) const NS_UBL_CREDIT_NOTE: &str =
    "urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2";
pub(crate) const NS_CAC: &str =
    "urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2";
pub(crate) const NS_CBC: &str =
    "urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2";

const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];
const UTF32_BE_BOM: [u8; 4] = [0x00, 0x00, 0xFE, 0xFF];
const UTF32_LE_BOM: [u8; 4] = [0xFF, 0xFE, 0x00, 0x00];
const UTF16_BE_BOM: [u8; 2] = [0xFE, 0xFF];
const UTF16_LE_BOM: [u8; 2] = [0xFF, 0xFE];

/// Detected OASIS UBL 2.1 root document kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UblDocKind {
    /// `Invoice` (`urn:oasis:names:specification:ubl:schema:xsd:Invoice-2`).
    Invoice,
    /// `CreditNote` (`urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2`).
    CreditNote,
}

struct PathFrame {
    path: String,
    child_counts: BTreeMap<String, usize>,
}

/// Decoded start/empty XML element header with resolved namespace URI, local name,
/// canonical normalized XPath, and unqualified data attributes.
pub(crate) struct ElementStart {
    pub(crate) ns: Option<String>,
    pub(crate) local: String,
    pub(crate) xpath: String,
    pub(crate) attrs: BTreeMap<String, String>,
    pub(crate) is_empty: bool,
}

impl ElementStart {
    /// Returns `true` when this element matches `(expected_ns, expected_local)`.
    pub(crate) fn is(&self, expected_ns: &str, expected_local: &str) -> bool {
        self.ns.as_deref() == Some(expected_ns) && self.local == expected_local
    }
}

/// Streaming namespace-aware XML reader with security limits, XPath tracking, and
/// deferred document-currency `@currencyID` verification.
pub(crate) struct UblXmlReader<'a> {
    reader: NsReader<&'a [u8]>,
    limits: ParseLimits,
    event_count: usize,
    frames: Vec<PathFrame>,
    root_counts: BTreeMap<String, usize>,
    warnings: Vec<ParseWarning>,
    doc_currency_checks: Vec<(CurrencyCode, String)>,
}

impl<'a> UblXmlReader<'a> {
    /// Validates payload size, BOM, and UTF-8 encoding, then initializes a hardened [`NsReader`].
    pub(crate) fn new(xml_bytes: &'a [u8], limits: ParseLimits) -> Result<Self, ParseError> {
        if xml_bytes.len() > limits.max_bytes {
            return Err(ParseError::LimitExceeded {
                limit: ParseLimitKind::MaxBytes,
                actual: xml_bytes.len(),
                max: limits.max_bytes,
            });
        }

        if xml_bytes.starts_with(&UTF32_BE_BOM) {
            return Err(ParseError::UnsupportedEncoding {
                encoding: "UTF-32BE".to_owned(),
            });
        }
        if xml_bytes.starts_with(&UTF32_LE_BOM) {
            return Err(ParseError::UnsupportedEncoding {
                encoding: "UTF-32LE".to_owned(),
            });
        }
        if xml_bytes.starts_with(&UTF16_BE_BOM) {
            return Err(ParseError::UnsupportedEncoding {
                encoding: "UTF-16BE".to_owned(),
            });
        }
        if xml_bytes.starts_with(&UTF16_LE_BOM) {
            return Err(ParseError::UnsupportedEncoding {
                encoding: "UTF-16LE".to_owned(),
            });
        }

        let payload = xml_bytes.strip_prefix(&UTF8_BOM).unwrap_or(xml_bytes);
        let xml_str = std::str::from_utf8(payload).map_err(|err| ParseError::InvalidUtf8 {
            message: err.to_string(),
        })?;

        let mut reader = NsReader::from_str(xml_str);
        reader.config_mut().check_end_names = true;
        reader.config_mut().expand_empty_elements = false;
        // CRITICAL: keep global trim_text disabled so spaces adjacent to entity references
        // (e.g., `"A &amp; B"`) are never stripped across split Text/GeneralRef events.
        reader.config_mut().trim_text(false);

        Ok(Self {
            reader,
            limits,
            event_count: 0,
            frames: Vec::new(),
            root_counts: BTreeMap::new(),
            warnings: Vec::new(),
            doc_currency_checks: Vec::new(),
        })
    }

    /// Returns the configured [`ParseLimits`].
    pub(crate) const fn limits(&self) -> &ParseLimits {
        &self.limits
    }

    /// Consumes the reader and returns all accumulated non-fatal warnings in document order.
    pub(crate) fn into_warnings(self) -> Vec<ParseWarning> {
        self.warnings
    }

    /// Appends a structured non-fatal warning.
    pub(crate) fn push_warning(
        &mut self,
        kind: ParseWarningKind,
        xml_xpath: String,
        namespace_uri: Option<String>,
        message: impl Into<String>,
    ) {
        self.warnings.push(ParseWarning {
            kind,
            xml_xpath,
            namespace_uri,
            message: message.into(),
        });
    }

    /// Records a single `UnmappedElement` warning for `elem` and safely skips its subtree
    /// while continuing to enforce all security and resource limits.
    pub(crate) fn warn_and_skip_unmapped(
        &mut self,
        elem: &ElementStart,
        message: impl Into<String>,
    ) -> Result<(), ParseError> {
        self.push_warning(
            ParseWarningKind::UnmappedElement,
            elem.xpath.clone(),
            elem.ns.clone(),
            message,
        );
        self.skip_subtree(elem)
    }

    /// Records a single `RepeatedElementIgnored` warning for `elem` and safely skips its subtree
    /// while continuing to enforce all security and resource limits.
    pub(crate) fn warn_and_skip_repeated(
        &mut self,
        elem: &ElementStart,
        message: impl Into<String>,
    ) -> Result<(), ParseError> {
        self.push_warning(
            ParseWarningKind::RepeatedElementIgnored,
            elem.xpath.clone(),
            elem.ns.clone(),
            message,
        );
        self.skip_subtree(elem)
    }

    /// Reads a monetary amount leaf element with a required `@currencyID` attribute,
    /// returning both the parsed decimal value and its validated [`CurrencyCode`].
    pub(crate) fn read_amount_with_currency<T>(
        &mut self,
        elem: &ElementStart,
        field: &'static str,
    ) -> Result<(T, CurrencyCode), ParseError>
    where
        T: FromStr,
        T::Err: std::fmt::Display,
    {
        let raw_ccy = elem
            .attrs
            .get("currencyID")
            .ok_or_else(|| ParseError::MissingField {
                field: "@currencyID",
                xml_xpath: elem.xpath.clone(),
            })?;
        let ccy = parse_typed::<CurrencyCode>(raw_ccy, "@currencyID", &elem.xpath)?;
        let raw = self.read_text(elem)?;
        let value = parse_typed::<T>(&raw, field, &elem.xpath)?;
        Ok((value, ccy))
    }

    /// Reads a document-currency (`BT-5`) monetary amount leaf element, requiring a valid
    /// `@currencyID` and deferring equality verification against `DocumentCurrencyCode` (`BT-5`)
    /// until document finalization.
    pub(crate) fn read_doc_currency_amount<T>(
        &mut self,
        elem: &ElementStart,
        field: &'static str,
    ) -> Result<T, ParseError>
    where
        T: FromStr,
        T::Err: std::fmt::Display,
    {
        let (value, ccy) = self.read_amount_with_currency::<T>(elem, field)?;
        self.doc_currency_checks.push((ccy, elem.xpath.clone()));
        Ok(value)
    }

    /// Verifies that every recorded document-currency monetary amount carried
    /// `@currencyID == expected` (`BT-5`).
    pub(crate) fn verify_doc_currencies(&self, expected: CurrencyCode) -> Result<(), ParseError> {
        for (ccy, xpath) in &self.doc_currency_checks {
            if *ccy != expected {
                return Err(ParseError::InvalidValue {
                    field: "@currencyID",
                    xml_xpath: xpath.clone(),
                    value: ccy.as_str().to_owned(),
                    reason: format!(
                        "monetary amount currencyID `{ccy}` does not match DocumentCurrencyCode `{expected}` (BT-5)"
                    ),
                });
            }
        }
        Ok(())
    }

    /// Reads the document prolog and returns the root [`ElementStart`].
    pub(crate) fn read_root(&mut self) -> Result<ElementStart, ParseError> {
        loop {
            let (resolved, event) = self.read_raw_event()?;
            match event {
                Event::Decl(decl) => validate_xml_decl(&decl)?,
                Event::DocType(_) => return Err(ParseError::ForbiddenDtd),
                Event::Start(e) => {
                    return self.build_element_start(resolved, &e, false);
                }
                Event::Empty(e) => {
                    return self.build_element_start(resolved, &e, true);
                }
                Event::Text(t) => {
                    let s = t.decode().map_err(|err| ParseError::MalformedXml {
                        message: format!("invalid XML text in prolog: {err}"),
                    })?;
                    if !s.trim().is_empty() {
                        return Err(ParseError::MalformedXml {
                            message: "unexpected non-whitespace text before root element"
                                .to_owned(),
                        });
                    }
                }
                Event::GeneralRef(r) => {
                    let mut tmp = String::new();
                    self.append_general_ref(&mut tmp, &r)?;
                    if !tmp.trim().is_empty() {
                        return Err(ParseError::MalformedXml {
                            message: "unexpected character reference before root element"
                                .to_owned(),
                        });
                    }
                }
                Event::CData(_) => {
                    return Err(ParseError::MalformedXml {
                        message: "unexpected CDATA section before root element".to_owned(),
                    });
                }
                Event::Comment(_) | Event::PI(_) => {}
                Event::End(_) => {
                    return Err(ParseError::MalformedXml {
                        message: "unexpected closing tag before root element".to_owned(),
                    });
                }
                Event::Eof => {
                    return Err(ParseError::MalformedXml {
                        message: "empty XML document: missing root element".to_owned(),
                    });
                }
            }
        }
    }

    /// Verifies that only whitespace, comments, or processing instructions follow the root element.
    pub(crate) fn finish_document(&mut self) -> Result<(), ParseError> {
        loop {
            let (_resolved, event) = self.read_raw_event()?;
            match event {
                Event::Eof => return Ok(()),
                Event::DocType(_) => return Err(ParseError::ForbiddenDtd),
                Event::Decl(_) => {
                    return Err(ParseError::MalformedXml {
                        message: "unexpected XML declaration after root element".to_owned(),
                    });
                }
                Event::Start(_) | Event::Empty(_) => {
                    return Err(ParseError::MalformedXml {
                        message: "unexpected second root element after document end".to_owned(),
                    });
                }
                Event::Text(t) => {
                    let s = t.decode().map_err(|err| ParseError::MalformedXml {
                        message: format!("invalid XML text after root element: {err}"),
                    })?;
                    if !s.trim().is_empty() {
                        return Err(ParseError::MalformedXml {
                            message: "unexpected trailing content after root element".to_owned(),
                        });
                    }
                }
                Event::GeneralRef(r) => {
                    let mut tmp = String::new();
                    self.append_general_ref(&mut tmp, &r)?;
                    if !tmp.trim().is_empty() {
                        return Err(ParseError::MalformedXml {
                            message: "unexpected trailing character reference after root element"
                                .to_owned(),
                        });
                    }
                }
                Event::CData(_) => {
                    return Err(ParseError::MalformedXml {
                        message: "unexpected trailing CDATA section after root element".to_owned(),
                    });
                }
                Event::Comment(_) | Event::PI(_) => {}
                Event::End(_) => {
                    return Err(ParseError::MalformedXml {
                        message: "unexpected closing tag after root element".to_owned(),
                    });
                }
            }
        }
    }

    /// Reads the next child element of the current container, returning `Ok(None)` when the
    /// container's closing tag is reached (popping its frame).
    pub(crate) fn next_child(&mut self) -> Result<Option<ElementStart>, ParseError> {
        loop {
            let (resolved, event) = self.read_raw_event()?;
            match event {
                Event::DocType(_) => return Err(ParseError::ForbiddenDtd),
                Event::Decl(_) => {
                    return Err(ParseError::MalformedXml {
                        message: "unexpected XML declaration inside document body".to_owned(),
                    });
                }
                Event::Start(e) => {
                    let start = self.build_element_start(resolved, &e, false)?;
                    return Ok(Some(start));
                }
                Event::Empty(e) => {
                    let empty = self.build_element_start(resolved, &e, true)?;
                    return Ok(Some(empty));
                }
                Event::End(_) => {
                    self.frames.pop();
                    return Ok(None);
                }
                Event::Text(t) => {
                    let s = t.decode().map_err(|err| ParseError::MalformedXml {
                        message: format!("invalid UTF-8 in XML text node: {err}"),
                    })?;
                    if s.len() > self.limits.max_text_len {
                        return Err(ParseError::LimitExceeded {
                            limit: ParseLimitKind::MaxTextLen,
                            actual: s.len(),
                            max: self.limits.max_text_len,
                        });
                    }
                    if !s.trim().is_empty() {
                        return Err(ParseError::MalformedXml {
                            message: format!(
                                "unexpected character data `{}` inside container element",
                                s.trim()
                            ),
                        });
                    }
                }
                Event::CData(c) => {
                    let s = c.decode().map_err(|err| ParseError::MalformedXml {
                        message: format!("invalid UTF-8 in XML CDATA section: {err}"),
                    })?;
                    if s.len() > self.limits.max_text_len {
                        return Err(ParseError::LimitExceeded {
                            limit: ParseLimitKind::MaxTextLen,
                            actual: s.len(),
                            max: self.limits.max_text_len,
                        });
                    }
                    if !s.trim().is_empty() {
                        return Err(ParseError::MalformedXml {
                            message: "unexpected non-whitespace CDATA inside container element"
                                .to_owned(),
                        });
                    }
                }
                Event::GeneralRef(r) => {
                    let mut tmp = String::new();
                    self.append_general_ref(&mut tmp, &r)?;
                    if !tmp.trim().is_empty() {
                        return Err(ParseError::MalformedXml {
                            message: "unexpected character reference inside container element"
                                .to_owned(),
                        });
                    }
                }
                Event::Comment(_) | Event::PI(_) => {}
                Event::Eof => {
                    return Err(ParseError::MalformedXml {
                        message: "unexpected end of XML document before closing tag".to_owned(),
                    });
                }
            }
        }
    }

    /// Reads the complete text content of a leaf element, decoding CDATA and built-in/numeric
    /// character references while enforcing `max_text_len`, then trims leading/trailing whitespace.
    pub(crate) fn read_text(&mut self, elem: &ElementStart) -> Result<String, ParseError> {
        if elem.is_empty {
            return Ok(String::new());
        }

        let mut acc = String::new();
        loop {
            let (_resolved, event) = self.read_raw_event()?;
            match event {
                Event::DocType(_) => return Err(ParseError::ForbiddenDtd),
                Event::Decl(_) => {
                    return Err(ParseError::MalformedXml {
                        message: "unexpected XML declaration inside text element".to_owned(),
                    });
                }
                Event::Text(t) => {
                    let s = t.decode().map_err(|err| ParseError::MalformedXml {
                        message: format!("invalid UTF-8 in XML text node: {err}"),
                    })?;
                    self.append_bounded_text(&mut acc, &s)?;
                }
                Event::CData(c) => {
                    let s = c.decode().map_err(|err| ParseError::MalformedXml {
                        message: format!("invalid UTF-8 in XML CDATA node: {err}"),
                    })?;
                    self.append_bounded_text(&mut acc, &s)?;
                }
                Event::GeneralRef(r) => {
                    self.append_general_ref(&mut acc, &r)?;
                }
                Event::End(_) => {
                    self.frames.pop();
                    return Ok(acc.trim().to_owned());
                }
                Event::Start(_) | Event::Empty(_) => {
                    return Err(ParseError::MalformedXml {
                        message: format!(
                            "unexpected nested child element inside leaf element `{}`",
                            elem.xpath
                        ),
                    });
                }
                Event::Comment(_) | Event::PI(_) => {}
                Event::Eof => {
                    return Err(ParseError::MalformedXml {
                        message: format!("unexpected end of XML document inside `{}`", elem.xpath),
                    });
                }
            }
        }
    }

    /// Skips all content inside `elem` until its closing tag, still enforcing every security
    /// and resource limit (`max_depth`, `max_events`, `max_text_len`, `ForbiddenDtd`,
    /// `ForbiddenEntity`, undeclared prefixes).
    pub(crate) fn skip_subtree(&mut self, elem: &ElementStart) -> Result<(), ParseError> {
        if elem.is_empty {
            return Ok(());
        }

        let mut remaining_depth: usize = 1;
        let mut text_run_len: usize = 0;

        while remaining_depth > 0 {
            let (resolved, event) = self.read_raw_event()?;
            match event {
                Event::DocType(_) => return Err(ParseError::ForbiddenDtd),
                Event::Decl(_) => {
                    return Err(ParseError::MalformedXml {
                        message: "unexpected XML declaration inside document body".to_owned(),
                    });
                }
                Event::Start(e) => {
                    text_run_len = 0;
                    let _ = self.build_element_start(resolved, &e, false)?;
                    remaining_depth = remaining_depth.saturating_add(1);
                }
                Event::Empty(e) => {
                    text_run_len = 0;
                    let _ = self.build_element_start(resolved, &e, true)?;
                }
                Event::End(_) => {
                    text_run_len = 0;
                    self.frames.pop();
                    remaining_depth = remaining_depth.saturating_sub(1);
                }
                Event::Text(t) => {
                    let s = t.decode().map_err(|err| ParseError::MalformedXml {
                        message: format!("invalid UTF-8 in XML text node: {err}"),
                    })?;
                    text_run_len = text_run_len.saturating_add(s.len());
                    if text_run_len > self.limits.max_text_len {
                        return Err(ParseError::LimitExceeded {
                            limit: ParseLimitKind::MaxTextLen,
                            actual: text_run_len,
                            max: self.limits.max_text_len,
                        });
                    }
                }
                Event::CData(c) => {
                    let s = c.decode().map_err(|err| ParseError::MalformedXml {
                        message: format!("invalid UTF-8 in XML CDATA section: {err}"),
                    })?;
                    text_run_len = text_run_len.saturating_add(s.len());
                    if text_run_len > self.limits.max_text_len {
                        return Err(ParseError::LimitExceeded {
                            limit: ParseLimitKind::MaxTextLen,
                            actual: text_run_len,
                            max: self.limits.max_text_len,
                        });
                    }
                }
                Event::GeneralRef(r) => {
                    let mut tmp = String::new();
                    self.append_general_ref(&mut tmp, &r)?;
                    text_run_len = text_run_len.saturating_add(tmp.len());
                    if text_run_len > self.limits.max_text_len {
                        return Err(ParseError::LimitExceeded {
                            limit: ParseLimitKind::MaxTextLen,
                            actual: text_run_len,
                            max: self.limits.max_text_len,
                        });
                    }
                }
                Event::Comment(_) | Event::PI(_) => {}
                Event::Eof => {
                    return Err(ParseError::MalformedXml {
                        message: format!(
                            "unexpected end of XML document while skipping `{}`",
                            elem.xpath
                        ),
                    });
                }
            }
        }

        Ok(())
    }

    fn read_raw_event(&mut self) -> Result<(Option<String>, Event<'a>), ParseError> {
        let next_count = self.event_count.saturating_add(1);
        if next_count > self.limits.max_events {
            return Err(ParseError::LimitExceeded {
                limit: ParseLimitKind::MaxEvents,
                actual: next_count,
                max: self.limits.max_events,
            });
        }
        self.event_count = next_count;

        let (resolved, event) =
            self.reader
                .read_resolved_event()
                .map_err(|err| ParseError::MalformedXml {
                    message: err.to_string(),
                })?;

        let ns = match resolved {
            ResolveResult::Bound(ns_bytes) => {
                let s = std::str::from_utf8(ns_bytes.as_ref()).map_err(|err| {
                    ParseError::InvalidUtf8 {
                        message: err.to_string(),
                    }
                })?;
                Some(s.to_owned())
            }
            ResolveResult::Unbound => None,
            ResolveResult::Unknown(prefix) => {
                let prefix_str = String::from_utf8_lossy(&prefix);
                return Err(ParseError::MalformedXml {
                    message: format!("undeclared XML namespace prefix `{prefix_str}`"),
                });
            }
        };

        Ok((ns, event))
    }

    fn build_element_start(
        &mut self,
        ns: Option<String>,
        e: &BytesStart<'_>,
        is_empty: bool,
    ) -> Result<ElementStart, ParseError> {
        let new_depth = self.frames.len().saturating_add(1);
        if new_depth > self.limits.max_depth {
            return Err(ParseError::LimitExceeded {
                limit: ParseLimitKind::MaxDepth,
                actual: new_depth,
                max: self.limits.max_depth,
            });
        }

        let local_bytes = e.local_name();
        let local = std::str::from_utf8(local_bytes.as_ref())
            .map_err(|err| ParseError::InvalidUtf8 {
                message: err.to_string(),
            })?
            .to_owned();

        let xpath = self.next_xpath(&local);
        let attrs = self.read_attrs(e, &xpath)?;

        if !is_empty {
            self.frames.push(PathFrame {
                path: xpath.clone(),
                child_counts: BTreeMap::new(),
            });
        }

        Ok(ElementStart {
            ns,
            local,
            xpath,
            attrs,
            is_empty,
        })
    }

    fn read_attrs(
        &mut self,
        start: &BytesStart<'_>,
        elem_xpath: &str,
    ) -> Result<BTreeMap<String, String>, ParseError> {
        let mut map = BTreeMap::new();
        for attr_res in start.attributes() {
            let attr = attr_res.map_err(|err| ParseError::MalformedXml {
                message: format!("malformed XML attribute at `{elem_xpath}`: {err}"),
            })?;

            let raw_key = attr.key.as_ref();
            if raw_key == b"xmlns" || raw_key.starts_with(b"xmlns:") {
                continue;
            }

            let (attr_ns, attr_local_qname) = self.reader.resolver().resolve_attribute(attr.key);
            if let ResolveResult::Unknown(prefix) = attr_ns {
                let prefix_str = String::from_utf8_lossy(&prefix);
                return Err(ParseError::MalformedXml {
                    message: format!(
                        "undeclared XML namespace prefix `{prefix_str}` on attribute at `{elem_xpath}`"
                    ),
                });
            }

            let key = std::str::from_utf8(attr_local_qname.as_ref())
                .map_err(|err| ParseError::InvalidUtf8 {
                    message: err.to_string(),
                })?
                .to_owned();

            let value = attr
                .decoded_and_normalized_value(XmlVersion::Explicit1_0, self.reader.decoder())
                .map_err(|err| map_attr_decode_error(err, &attr.value, elem_xpath, &key))?
                .into_owned();

            if value.len() > self.limits.max_text_len {
                return Err(ParseError::LimitExceeded {
                    limit: ParseLimitKind::MaxTextLen,
                    actual: value.len(),
                    max: self.limits.max_text_len,
                });
            }

            if let ResolveResult::Bound(ns_bytes) = attr_ns {
                let ns_uri = std::str::from_utf8(ns_bytes.as_ref())
                    .ok()
                    .map(str::to_owned);
                self.push_warning(
                    ParseWarningKind::UnmappedAttribute,
                    elem_xpath.to_owned(),
                    ns_uri,
                    format!("Unmapped namespaced attribute `{key}` ignored."),
                );
                continue;
            }

            map.insert(key, value);
        }
        Ok(map)
    }

    fn next_xpath(&mut self, local_name: &str) -> String {
        let (parent_path, count) = match self.frames.last_mut() {
            Some(parent) => {
                let entry = parent
                    .child_counts
                    .entry(local_name.to_owned())
                    .or_insert(0);
                *entry += 1;
                (parent.path.as_str(), *entry)
            }
            None => {
                let entry = self.root_counts.entry(local_name.to_owned()).or_insert(0);
                *entry += 1;
                ("", *entry)
            }
        };

        let mut xpath = String::with_capacity(parent_path.len() + local_name.len() + 8);
        xpath.push_str(parent_path);
        xpath.push('/');
        xpath.push_str(local_name);
        let _ = write!(xpath, "[{count}]");
        xpath
    }

    fn append_bounded_text(&self, target: &mut String, chunk: &str) -> Result<(), ParseError> {
        let new_len = target.len().saturating_add(chunk.len());
        if new_len > self.limits.max_text_len {
            return Err(ParseError::LimitExceeded {
                limit: ParseLimitKind::MaxTextLen,
                actual: new_len,
                max: self.limits.max_text_len,
            });
        }
        target.push_str(chunk);
        Ok(())
    }

    fn append_general_ref(
        &self,
        target: &mut String,
        raw_ref: &BytesRef<'_>,
    ) -> Result<(), ParseError> {
        if let Some(ch) = raw_ref
            .resolve_char_ref()
            .map_err(|err| ParseError::MalformedXml {
                message: format!("invalid XML numeric character reference: {err}"),
            })?
        {
            let mut utf8 = [0u8; 4];
            let s = ch.encode_utf8(&mut utf8);
            return self.append_bounded_text(target, s);
        }

        let name = raw_ref.decode().map_err(|err| ParseError::InvalidUtf8 {
            message: err.to_string(),
        })?;
        let decoded = match name.as_ref() {
            "lt" => "<",
            "gt" => ">",
            "amp" => "&",
            "apos" => "'",
            "quot" => "\"",
            other => {
                return Err(ParseError::ForbiddenEntity {
                    name: other.to_owned(),
                });
            }
        };
        self.append_bounded_text(target, decoded)
    }
}

fn validate_xml_decl(decl: &BytesDecl<'_>) -> Result<(), ParseError> {
    let version = decl.version().map_err(|err| ParseError::MalformedXml {
        message: format!("malformed XML declaration version: {err}"),
    })?;
    if version.as_ref() != b"1.0" {
        let ver_str = String::from_utf8_lossy(version.as_ref());
        return Err(ParseError::MalformedXml {
            message: format!("unsupported XML version `{ver_str}` (only XML 1.0 is supported)"),
        });
    }

    if let Some(enc_res) = decl.encoding() {
        let enc_bytes = enc_res.map_err(|err| ParseError::MalformedXml {
            message: format!("malformed XML declaration encoding: {err}"),
        })?;
        let enc_str =
            std::str::from_utf8(enc_bytes.as_ref()).map_err(|err| ParseError::InvalidUtf8 {
                message: err.to_string(),
            })?;
        if !enc_str.trim().eq_ignore_ascii_case("UTF-8") {
            return Err(ParseError::UnsupportedEncoding {
                encoding: enc_str.trim().to_owned(),
            });
        }
    }

    Ok(())
}

fn map_attr_decode_error(
    err: XmlError,
    raw_value: &[u8],
    elem_xpath: &str,
    attr_name: &str,
) -> ParseError {
    if let XmlError::Escape(EscapeError::UnrecognizedEntity(range, _)) = &err {
        let name = raw_value
            .get(range.clone())
            .and_then(|slice| std::str::from_utf8(slice).ok())
            .map(|s| s.trim_start_matches('&').trim_end_matches(';').to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "unknown".to_owned());
        return ParseError::ForbiddenEntity { name };
    }
    ParseError::MalformedXml {
        message: format!("invalid attribute `{attr_name}` at `{elem_xpath}`: {err}"),
    }
}

/// Parses a strict OASIS UBL 2.1 ISO 8601 calendar date (`YYYY-MM-DD`, no timezone offset)
/// into [`Date`].
pub(crate) fn parse_iso_date(
    raw: &str,
    field: &'static str,
    xml_xpath: &str,
) -> Result<Date, ParseError> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() != 10 || bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return Err(ParseError::InvalidDate {
            field,
            xml_xpath: xml_xpath.to_owned(),
            value: trimmed.to_owned(),
            reason: "expected strict ISO 8601 YYYY-MM-DD date".to_owned(),
        });
    }

    let year_str = trimmed.get(0..4).unwrap_or_default();
    let month_str = trimmed.get(5..7).unwrap_or_default();
    let day_str = trimmed.get(8..10).unwrap_or_default();

    if !year_str.bytes().all(|b| b.is_ascii_digit())
        || !month_str.bytes().all(|b| b.is_ascii_digit())
        || !day_str.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(ParseError::InvalidDate {
            field,
            xml_xpath: xml_xpath.to_owned(),
            value: trimmed.to_owned(),
            reason: "expected ASCII digits in YYYY-MM-DD date".to_owned(),
        });
    }

    let year = year_str
        .parse::<i16>()
        .map_err(|_| ParseError::InvalidDate {
            field,
            xml_xpath: xml_xpath.to_owned(),
            value: trimmed.to_owned(),
            reason: "invalid year digits".to_owned(),
        })?;
    let month = month_str
        .parse::<i8>()
        .map_err(|_| ParseError::InvalidDate {
            field,
            xml_xpath: xml_xpath.to_owned(),
            value: trimmed.to_owned(),
            reason: "invalid month digits".to_owned(),
        })?;
    let day = day_str.parse::<i8>().map_err(|_| ParseError::InvalidDate {
        field,
        xml_xpath: xml_xpath.to_owned(),
        value: trimmed.to_owned(),
        reason: "invalid day digits".to_owned(),
    })?;

    Date::new(year, month, day).map_err(|err| ParseError::InvalidDate {
        field,
        xml_xpath: xml_xpath.to_owned(),
        value: trimmed.to_owned(),
        reason: err.to_string(),
    })
}

/// Parses a strictly formatted domain value (`Money`, `UnitPrice`, `Quantity`, `Rate`, or code list)
/// via [`FromStr`], mapping errors to [`ParseError::InvalidValue`].
pub(crate) fn parse_typed<T>(
    raw: &str,
    field: &'static str,
    xml_xpath: &str,
) -> Result<T, ParseError>
where
    T: FromStr,
    T::Err: std::fmt::Display,
{
    let trimmed = raw.trim();
    T::from_str(trimmed).map_err(|err| ParseError::InvalidValue {
        field,
        xml_xpath: xml_xpath.to_owned(),
        value: trimmed.to_owned(),
        reason: err.to_string(),
    })
}

/// Ensures a required text value is non-empty after trimming.
pub(crate) fn require_non_empty(
    raw: String,
    field: &'static str,
    xml_xpath: &str,
) -> Result<String, ParseError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ParseError::InvalidValue {
            field,
            xml_xpath: xml_xpath.to_owned(),
            value: String::new(),
            reason: "required field must not be empty".to_owned(),
        });
    }
    Ok(trimmed.to_owned())
}

/// Converts a trimmed optional text element into `Option<String>` (`None` when empty).
pub(crate) fn optional_non_empty(raw: String) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// Sets a critical singleton `Option<T>`, rejecting duplicate occurrences to prevent
/// parser-differential / invoice-smuggling attacks.
pub(crate) fn set_singleton<T>(
    slot: &mut Option<T>,
    value: T,
    field: &'static str,
    xml_xpath: &str,
) -> Result<(), ParseError> {
    if slot.is_some() {
        return Err(ParseError::InvalidValue {
            field,
            xml_xpath: xml_xpath.to_owned(),
            value: String::new(),
            reason: format!("duplicate singleton element for `{field}`"),
        });
    }
    *slot = Some(value);
    Ok(())
}

/// Parses a strict UBL boolean indicator (`"true"` or `"false"`).
pub(crate) fn parse_bool_strict(
    raw: &str,
    field: &'static str,
    xml_xpath: &str,
) -> Result<bool, ParseError> {
    match raw.trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(ParseError::InvalidValue {
            field,
            xml_xpath: xml_xpath.to_owned(),
            value: other.to_owned(),
            reason: "expected boolean `true` or `false`".to_owned(),
        }),
    }
}

/// Reads a single nested `cbc:ID` leaf text value from a wrapper container element
/// (e.g., `OrderReference`, `ContractDocumentReference`, `FinancialInstitutionBranch`,
/// `SellersItemIdentification`).
pub(crate) fn read_single_optional_id(
    r: &mut UblXmlReader<'_>,
    wrapper: &ElementStart,
    field: &'static str,
) -> Result<Option<String>, ParseError> {
    if wrapper.is_empty {
        return Ok(None);
    }

    let mut found: Option<String> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "ID") {
            if let Some(val) = optional_non_empty(r.read_text(&child)?) {
                set_singleton(&mut found, val, field, &child.xpath)?;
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

    Ok(found)
}

/// Parses `cac:TaxScheme` inside a VAT `TaxCategory` or `ClassifiedTaxCategory`,
/// validating that `cbc:ID` equals `"VAT"`.
pub(crate) fn parse_vat_tax_scheme(
    r: &mut UblXmlReader<'_>,
    elem: &ElementStart,
    field: &'static str,
) -> Result<(), ParseError> {
    if elem.is_empty {
        return Err(ParseError::MissingField {
            field,
            xml_xpath: elem.xpath.clone(),
        });
    }

    let mut seen_id: Option<()> = None;
    while let Some(child) = r.next_child()? {
        if child.is(NS_CBC, "ID") {
            let raw = r.read_text(&child)?;
            if raw != "VAT" {
                return Err(ParseError::InvalidValue {
                    field,
                    xml_xpath: child.xpath,
                    value: raw,
                    reason: "EN 16931 TaxScheme/ID must be `VAT`".to_owned(),
                });
            }
            set_singleton(&mut seen_id, (), field, &child.xpath)?;
        } else {
            r.warn_and_skip_unmapped(
                &child,
                format!("Unmapped element `{}` inside TaxScheme.", child.local),
            )?;
        }
    }

    seen_id.ok_or_else(|| ParseError::MissingField {
        field,
        xml_xpath: elem.xpath.clone(),
    })
}
