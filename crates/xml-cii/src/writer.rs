//! Streaming `quick-xml` writer that automatically records canonicalized
//! `XML XPath -> RFC 6901 JSON Pointer` entries into a [`SourceMap`] on every emitted element.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use e_invoice_schema::{CompileError, SourceMap};
use quick_xml::Writer;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};

struct Frame {
    path: String,
    child_counts: BTreeMap<String, usize>,
}

/// Deterministic indented XML writer synchronized with a [`SourceMap`].
pub(crate) struct TrackedXmlWriter {
    writer: Writer<Vec<u8>>,
    frames: Vec<Frame>,
    root_counts: BTreeMap<String, usize>,
    source_map: SourceMap,
}

impl TrackedXmlWriter {
    pub(crate) fn new() -> Result<Self, CompileError> {
        let mut writer = Writer::new_with_indent(Vec::new(), b' ', 2);
        writer
            .write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))
            .map_err(map_xml_err)?;
        Ok(Self {
            writer,
            frames: Vec::new(),
            root_counts: BTreeMap::new(),
            source_map: SourceMap::new(),
        })
    }

    /// Starts a non-empty XML element, tracking its canonical normalized XPath.
    pub(crate) fn start(
        &mut self,
        qualified_name: &str,
        attrs: &[(&str, &str)],
        json_pointer: Option<&str>,
    ) -> Result<(), CompileError> {
        let xpath = self.next_xpath(qualified_name);
        if let Some(ptr) = json_pointer {
            self.source_map.insert_normalized(xpath.clone(), ptr);
        }
        self.frames.push(Frame {
            path: xpath,
            child_counts: BTreeMap::new(),
        });

        let mut elem = BytesStart::new(qualified_name);
        for &(key, value) in attrs {
            elem.push_attribute((key, value));
        }
        self.writer
            .write_event(Event::Start(elem))
            .map_err(map_xml_err)
    }

    /// Closes the current XML element.
    pub(crate) fn end(&mut self, qualified_name: &str) -> Result<(), CompileError> {
        self.frames.pop();
        self.writer
            .write_event(Event::End(BytesEnd::new(qualified_name)))
            .map_err(map_xml_err)
    }

    /// Writes a self-closing empty XML element (used solely for XSD-mandatory empty containers
    /// such as `<ram:ApplicableHeaderTradeDelivery/>`).
    pub(crate) fn empty(
        &mut self,
        qualified_name: &str,
        attrs: &[(&str, &str)],
        json_pointer: Option<&str>,
    ) -> Result<(), CompileError> {
        let xpath = self.next_xpath(qualified_name);
        if let Some(ptr) = json_pointer {
            self.source_map.insert_normalized(xpath, ptr);
        }

        let mut elem = BytesStart::new(qualified_name);
        for &(key, value) in attrs {
            elem.push_attribute((key, value));
        }
        self.writer
            .write_event(Event::Empty(elem))
            .map_err(map_xml_err)
    }

    /// Writes a leaf XML element containing strictly escaped text content.
    pub(crate) fn text_elem(
        &mut self,
        qualified_name: &str,
        attrs: &[(&str, &str)],
        text: &str,
        json_pointer: Option<&str>,
    ) -> Result<(), CompileError> {
        self.start(qualified_name, attrs, json_pointer)?;
        self.writer
            .write_event(Event::Text(BytesText::new(text)))
            .map_err(map_xml_err)?;
        self.end(qualified_name)
    }

    /// Finalizes the UTF-8 XML byte buffer and its synchronized [`SourceMap`].
    pub(crate) fn into_parts(self) -> (Vec<u8>, SourceMap) {
        let mut bytes = self.writer.into_inner();
        if !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }
        (bytes, self.source_map)
    }

    fn next_xpath(&mut self, qualified_name: &str) -> String {
        let local = local_name(qualified_name);
        let (parent_path, count) = match self.frames.last_mut() {
            Some(parent) => {
                let entry = parent.child_counts.entry(local.to_owned()).or_insert(0);
                *entry += 1;
                (parent.path.as_str(), *entry)
            }
            None => {
                let entry = self.root_counts.entry(local.to_owned()).or_insert(0);
                *entry += 1;
                ("", *entry)
            }
        };

        let mut xpath = String::with_capacity(parent_path.len() + local.len() + 8);
        xpath.push_str(parent_path);
        xpath.push('/');
        xpath.push_str(local);
        let _ = write!(xpath, "[{count}]");
        xpath
    }
}

fn local_name(qualified_name: &str) -> &str {
    match qualified_name.rsplit_once(':') {
        Some((_, local)) => local,
        None => qualified_name,
    }
}

fn map_xml_err(err: std::io::Error) -> CompileError {
    CompileError::XmlSerialization {
        message: err.to_string(),
    }
}
