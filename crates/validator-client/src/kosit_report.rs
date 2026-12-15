//! Pure-Rust streaming XML parser for KoSIT Validator VARL reports (`<rep:report>`),
//! standalone Schematron SVRL (`<svrl:schematron-output>`), and `/server/health` responses.
//!
//! Matches the pinned report schema (`report.xsd`) and severity-override logic
//! (`default-report.xsl` `rep:custom-level(.)`) in `compliance/cache/`.

use std::collections::BTreeMap;

use e_invoice_schema::{
    Diagnostic, DiagnosticSource, ProfileId, Severity, ValidationReport, ValidationTier,
};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use crate::error::OracleError;
use crate::resolver::XPathResolver;

/// Error/severity level emitted inside a KoSIT VARL `<rep:message>` or `<s:customLevel>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KositMessageLevel {
    /// Fatal compliance violation (`level="error"`).
    Error,
    /// Non-fatal compliance warning (`level="warning"`).
    Warning,
    /// Informational notice (`level="information"`), preserved on [`KositReport`] and
    /// omitted when normalizing into [`ValidationReport::diagnostics`].
    Information,
}

impl KositMessageLevel {
    /// Parses a KoSIT/SVRL severity level token (`error`/`fatal`, `warning`/`warn`, `information`/`info`).
    fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "warning" | "warn" => Self::Warning,
            "information" | "info" => Self::Information,
            _ => Self::Error,
        }
    }

    /// Maps this KoSIT level into the unified [`Severity`], omitting [`Self::Information`].
    #[must_use]
    pub const fn to_severity(self) -> Option<Severity> {
        match self {
            Self::Error => Some(Severity::Error),
            Self::Warning => Some(Severity::Warning),
            Self::Information => None,
        }
    }
}

/// KoSIT final assessment recommendation (`<rep:assessment>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KositAssessment {
    /// Document accepted (`<rep:accept>`).
    Accept,
    /// Document rejected (`<rep:reject>`).
    Reject,
}

/// Parsed `<rep:message>` entry from a KoSIT VARL report (or standalone SVRL assertion).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KositMessage {
    /// Report-unique message identifier (`@id`, e.g., `"val-sch.1.1"`).
    pub id: Option<String>,
    /// Regulatory rule or Xerces XSD error code (`@code`, e.g., `"BR-CO-15"`, `"cvc-complex-type.2.4.a"`).
    pub code: String,
    /// Raw severity level before scenario `<s:customLevel>` overrides (`@level`).
    pub raw_level: KositMessageLevel,
    /// Effective severity level after applying scenario `<s:customLevel>` overrides
    /// per KoSIT `default-report.xsl` (`rep:custom-level(.)`).
    pub effective_level: KositMessageLevel,
    /// Raw XML XPath location reported by Schematron (`@xpathLocation` / `@location`).
    pub xpath_location: Option<String>,
    /// 1-based XML line number reported by Xerces XSD/well-formedness checks (`@lineNumber`).
    pub line_number: Option<u32>,
    /// 1-based XML column number reported by Xerces XSD/well-formedness checks (`@columnNumber`).
    pub column_number: Option<u32>,
    /// Normalized human-readable message text.
    pub text: String,
    /// Enclosing `<rep:validationStepResult @id>` (e.g., `"val-xml"`, `"val-xsd"`, `"val-sch.1"`).
    pub step_id: Option<String>,
}

/// Structured representation of a parsed KoSIT VARL XML report (`<rep:report>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KositReport {
    /// Value of the root `@valid` attribute (`<rep:report valid="...">`).
    ///
    /// Note: KoSIT sets `@valid="false"` even when `<rep:assessment>` contains `<rep:accept>`
    /// if a warning-level message is present. Use [`Self::is_accepted`] for acceptance status.
    pub report_valid: bool,
    /// `true` when `<rep:scenarioMatched>` was present; `false` when `<rep:noScenarioMatched>` was present.
    pub scenario_matched: bool,
    /// Matched KoSIT scenario `<s:name>` (e.g., `"EN16931 XRechnung (UBL Invoice)"`).
    pub matched_scenario: Option<String>,
    /// Final KoSIT recommendation (`Accept` or `Reject`) from `<rep:assessment>`.
    pub assessment: Option<KositAssessment>,
    /// `true` when `<rep:validationStepResult id="val-xml" valid="false">` reported an XML syntax failure.
    pub has_wellformedness_error: bool,
    /// All parsed messages across XML well-formedness, XSD, and Schematron validation steps,
    /// including `Information`-level entries.
    pub messages: Vec<KositMessage>,
}

impl KositReport {
    /// Returns `true` when a scenario matched, KoSIT emitted `<rep:accept>`, and zero
    /// effective `Error`-level messages are present.
    #[must_use]
    pub fn is_accepted(&self) -> bool {
        self.scenario_matched
            && self.assessment == Some(KositAssessment::Accept)
            && !self
                .messages
                .iter()
                .any(|m| m.effective_level == KositMessageLevel::Error)
    }

    /// Normalizes this parsed KoSIT report into the unified [`ValidationReport`] contract.
    ///
    /// `Information`-level messages are omitted from [`ValidationReport::diagnostics`],
    /// while `Error` and `Warning` messages are mapped and optionally enriched via `resolver`.
    #[must_use]
    pub fn to_validation_report(
        &self,
        profile: ProfileId,
        resolver: Option<&dyn XPathResolver>,
    ) -> ValidationReport {
        let diagnostics = self
            .messages
            .iter()
            .filter_map(|msg| {
                let severity = msg.effective_level.to_severity()?;
                let resolved = resolver
                    .map(|r| r.resolve(&msg.code, msg.xpath_location.as_deref()))
                    .unwrap_or_default();
                Some(Diagnostic {
                    rule_id: msg.code.clone(),
                    severity,
                    json_pointer: resolved.json_pointer,
                    xml_xpath: msg.xpath_location.clone(),
                    message: msg.text.clone(),
                    hint: resolved.hint,
                    source: DiagnosticSource::Kosit,
                })
            })
            .collect();

        ValidationReport::with_validity(
            profile,
            ValidationTier::Tier2Kosit,
            self.is_accepted(),
            diagnostics,
        )
    }

    /// Returns a concise human-readable summary of error messages for error reporting.
    #[must_use]
    pub fn summary_detail(&self) -> String {
        let msgs: Vec<&str> = self
            .messages
            .iter()
            .map(|m| m.text.as_str())
            .filter(|t| !t.is_empty())
            .take(3)
            .collect();
        if msgs.is_empty() {
            if !self.scenario_matched {
                "no validation scenario matched the submitted XML document".to_owned()
            } else {
                "validation rejected without detailed messages".to_owned()
            }
        } else {
            msgs.join("; ")
        }
    }
}

/// Parsed response from KoSIT's `GET /server/health` endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KositHealth {
    /// Health status string (e.g., `"UP"`).
    pub status: String,
    /// Reported KoSIT application name (e.g., `"KoSIT Validator"`).
    pub application_name: Option<String>,
    /// Reported KoSIT application version (e.g., `"1.6.3"`).
    pub application_version: Option<String>,
}

/// Collapses runs of Unicode whitespace into single ASCII spaces and trims ends (XPath `normalize-space`).
fn normalize_space(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut first = true;
    for part in input.split_whitespace() {
        if !first {
            out.push(' ');
        }
        first = false;
        out.push_str(part);
    }
    out
}

/// Decodes a `quick-xml` general entity reference (`&lt;`, `&amp;`, numeric char refs, etc.).
fn append_general_ref(
    target: &mut String,
    raw_ref: &quick_xml::events::BytesRef<'_>,
) -> Result<(), OracleError> {
    if let Some(ch) = raw_ref
        .resolve_char_ref()
        .map_err(|e| OracleError::InvalidKositReport {
            message: format!("invalid numeric character reference in XML: {e}"),
        })?
    {
        target.push(ch);
        return Ok(());
    }

    let name = raw_ref
        .decode()
        .map_err(|e| OracleError::InvalidKositReport {
            message: format!("invalid UTF-8 in XML entity reference: {e}"),
        })?;
    match name.as_ref() {
        "lt" => target.push('<'),
        "gt" => target.push('>'),
        "amp" => target.push('&'),
        "apos" => target.push('\''),
        "quot" => target.push('"'),
        other => {
            target.push('&');
            target.push_str(other);
            target.push(';');
        }
    }
    Ok(())
}

/// Extracts all attributes of a start/empty element keyed by their namespace-stripped local name.
fn read_attrs(
    reader: &Reader<&[u8]>,
    start: &BytesStart<'_>,
) -> Result<BTreeMap<String, String>, OracleError> {
    let mut map = BTreeMap::new();
    for attr_res in start.attributes() {
        let attr = attr_res.map_err(|e| OracleError::InvalidKositReport {
            message: format!("malformed XML attribute: {e}"),
        })?;
        let key_bytes = attr.key.local_name();
        let key = std::str::from_utf8(key_bytes.as_ref())
            .map_err(|e| OracleError::InvalidKositReport {
                message: format!("non-UTF-8 attribute name: {e}"),
            })?
            .to_owned();
        let value = attr
            .decoded_and_normalized_value(XmlVersion::Explicit1_0, reader.decoder())
            .map_err(|e| OracleError::InvalidKositReport {
                message: format!("malformed XML attribute value for `{key}`: {e}"),
            })?
            .into_owned();
        map.insert(key, value);
    }
    Ok(map)
}

/// Decodes the namespace-stripped local name of an element tag.
fn local_name_str(bytes: &[u8]) -> Result<String, OracleError> {
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|e| OracleError::InvalidKositReport {
            message: format!("non-UTF-8 XML element name: {e}"),
        })
}

/// Returns `true` when the active element stack ends with `suffix`.
fn stack_ends_with(stack: &[String], suffix: &[&str]) -> bool {
    if stack.len() < suffix.len() {
        return false;
    }
    let start = stack.len() - suffix.len();
    stack
        .get(start..)
        .is_some_and(|tail| tail.iter().zip(suffix.iter()).all(|(a, b)| a == b))
}

struct PendingMessage {
    id: Option<String>,
    code: String,
    raw_level: KositMessageLevel,
    xpath_location: Option<String>,
    line_number: Option<u32>,
    column_number: Option<u32>,
    step_id: Option<String>,
    text: String,
}

/// Parses a KoSIT VARL XML validation report (`<rep:report xmlns:rep="http://www.xoev.de/de/validator/varl/1">`).
///
/// Extracts matched scenario metadata, `<s:customLevel>` severity overrides, `<rep:message>` entries,
/// `<rep:noScenarioMatched>` / `val-xml` well-formedness failures, and `<rep:assessment>` status,
/// while skipping embedded XHTML `<rep:explanation>` blocks.
pub fn parse_kosit_report(xml: &[u8]) -> Result<KositReport, OracleError> {
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut stack: Vec<String> = Vec::new();

    let mut saw_report_root = false;
    let mut report_valid = false;
    let mut scenario_matched = false;
    let mut matched_scenario: Option<String> = None;
    let mut assessment: Option<KositAssessment> = None;
    let mut has_wellformedness_error = false;

    let mut explanation_depth: usize = 0;
    let mut current_step_id: Option<String> = None;
    let mut custom_levels: BTreeMap<String, KositMessageLevel> = BTreeMap::new();
    let mut pending_custom_level: Option<(KositMessageLevel, String)> = None;
    let mut capturing_scenario_name = false;
    let mut scenario_name_buf = String::new();
    let mut pending_message: Option<PendingMessage> = None;
    let mut messages: Vec<KositMessage> = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = local_name_str(e.local_name().as_ref())?;
                if explanation_depth > 0 {
                    explanation_depth += 1;
                    buf.clear();
                    continue;
                }
                if name == "explanation" {
                    explanation_depth = 1;
                    buf.clear();
                    continue;
                }

                let attrs = read_attrs(&reader, e)?;
                stack.push(name.clone());

                if stack.len() == 1 {
                    if name != "report" {
                        return Err(OracleError::InvalidKositReport {
                            message: format!("expected `<report>` root element, found `<{name}>`"),
                        });
                    }
                    saw_report_root = true;
                    report_valid = attrs.get("valid").is_some_and(|v| v.trim() == "true");
                } else if stack_ends_with(&stack, &["report", "scenarioMatched"]) {
                    scenario_matched = true;
                } else if stack_ends_with(&stack, &["report", "noScenarioMatched"]) {
                    scenario_matched = false;
                } else if stack_ends_with(&stack, &["scenarioMatched", "scenario", "name"])
                    && matched_scenario.is_none()
                {
                    capturing_scenario_name = true;
                    scenario_name_buf.clear();
                } else if name == "customLevel" && stack.iter().any(|s| s == "scenario") {
                    let level = attrs
                        .get("level")
                        .map_or(KositMessageLevel::Error, |v| KositMessageLevel::parse(v));
                    pending_custom_level = Some((level, String::new()));
                } else if name == "validationStepResult" {
                    let step_id = attrs.get("id").cloned();
                    let step_valid = attrs.get("valid").map(|v| v.trim() == "true");
                    if step_id.as_deref() == Some("val-xml") && step_valid == Some(false) {
                        has_wellformedness_error = true;
                    }
                    current_step_id = step_id;
                } else if name == "message"
                    && stack
                        .get(stack.len().saturating_sub(2))
                        .is_some_and(|parent| parent == "validationStepResult")
                {
                    let raw_level = attrs
                        .get("level")
                        .map_or(KositMessageLevel::Error, |v| KositMessageLevel::parse(v));
                    if current_step_id.as_deref() == Some("val-xml")
                        && raw_level == KositMessageLevel::Error
                    {
                        has_wellformedness_error = true;
                    }
                    let code = attrs
                        .get("code")
                        .cloned()
                        .filter(|c| !c.trim().is_empty())
                        .unwrap_or_else(|| "UNSPECIFIC".to_owned());
                    pending_message = Some(PendingMessage {
                        id: attrs.get("id").cloned(),
                        code,
                        raw_level,
                        xpath_location: attrs
                            .get("xpathLocation")
                            .map(|v| v.trim().to_owned())
                            .filter(|v| !v.is_empty()),
                        line_number: attrs.get("lineNumber").and_then(|v| v.trim().parse().ok()),
                        column_number: attrs
                            .get("columnNumber")
                            .and_then(|v| v.trim().parse().ok()),
                        step_id: current_step_id.clone(),
                        text: String::new(),
                    });
                } else if stack_ends_with(&stack, &["report", "assessment", "accept"]) {
                    assessment = Some(KositAssessment::Accept);
                } else if stack_ends_with(&stack, &["report", "assessment", "reject"]) {
                    assessment = Some(KositAssessment::Reject);
                }
            }
            Ok(Event::Empty(ref e)) => {
                if explanation_depth > 0 {
                    buf.clear();
                    continue;
                }
                let name = local_name_str(e.local_name().as_ref())?;
                let attrs = read_attrs(&reader, e)?;

                if stack.is_empty() {
                    if name != "report" {
                        return Err(OracleError::InvalidKositReport {
                            message: format!(
                                "expected `<report>` root element, found empty `<{name}/>`"
                            ),
                        });
                    }
                    saw_report_root = true;
                    report_valid = attrs.get("valid").is_some_and(|v| v.trim() == "true");
                } else if stack_ends_with(&stack, &["report"]) && name == "noScenarioMatched" {
                    scenario_matched = false;
                } else if stack_ends_with(&stack, &["report", "assessment"]) && name == "accept" {
                    assessment = Some(KositAssessment::Accept);
                } else if stack_ends_with(&stack, &["report", "assessment"]) && name == "reject" {
                    assessment = Some(KositAssessment::Reject);
                } else if name == "validationStepResult" {
                    let step_id = attrs.get("id").map(String::as_str);
                    let step_valid = attrs.get("valid").map(|v| v.trim() == "true");
                    if step_id == Some("val-xml") && step_valid == Some(false) {
                        has_wellformedness_error = true;
                    }
                } else if name == "message"
                    && stack.last().is_some_and(|p| p == "validationStepResult")
                {
                    let raw_level = attrs
                        .get("level")
                        .map_or(KositMessageLevel::Error, |v| KositMessageLevel::parse(v));
                    if current_step_id.as_deref() == Some("val-xml")
                        && raw_level == KositMessageLevel::Error
                    {
                        has_wellformedness_error = true;
                    }
                    let code = attrs
                        .get("code")
                        .cloned()
                        .filter(|c| !c.trim().is_empty())
                        .unwrap_or_else(|| "UNSPECIFIC".to_owned());
                    messages.push(KositMessage {
                        id: attrs.get("id").cloned(),
                        code,
                        raw_level,
                        effective_level: raw_level,
                        xpath_location: attrs
                            .get("xpathLocation")
                            .map(|v| v.trim().to_owned())
                            .filter(|v| !v.is_empty()),
                        line_number: attrs.get("lineNumber").and_then(|v| v.trim().parse().ok()),
                        column_number: attrs
                            .get("columnNumber")
                            .and_then(|v| v.trim().parse().ok()),
                        text: String::new(),
                        step_id: current_step_id.clone(),
                    });
                }
            }
            Ok(Event::Text(ref e)) => {
                if explanation_depth > 0 {
                    buf.clear();
                    continue;
                }
                let text = e.decode().map_err(|err| OracleError::InvalidKositReport {
                    message: format!("invalid UTF-8 in XML text node: {err}"),
                })?;
                if capturing_scenario_name {
                    scenario_name_buf.push_str(&text);
                } else if let Some((_, ref mut cl_buf)) = pending_custom_level {
                    cl_buf.push_str(&text);
                } else if let Some(ref mut msg) = pending_message {
                    msg.text.push_str(&text);
                }
            }
            Ok(Event::CData(ref e)) => {
                if explanation_depth > 0 {
                    buf.clear();
                    continue;
                }
                let text = e.decode().map_err(|err| OracleError::InvalidKositReport {
                    message: format!("invalid UTF-8 in XML CDATA node: {err}"),
                })?;
                if capturing_scenario_name {
                    scenario_name_buf.push_str(&text);
                } else if let Some((_, ref mut cl_buf)) = pending_custom_level {
                    cl_buf.push_str(&text);
                } else if let Some(ref mut msg) = pending_message {
                    msg.text.push_str(&text);
                }
            }
            Ok(Event::GeneralRef(ref e)) => {
                if explanation_depth > 0 {
                    buf.clear();
                    continue;
                }
                if capturing_scenario_name {
                    append_general_ref(&mut scenario_name_buf, e)?;
                } else if let Some((_, ref mut cl_buf)) = pending_custom_level {
                    append_general_ref(cl_buf, e)?;
                } else if let Some(ref mut msg) = pending_message {
                    append_general_ref(&mut msg.text, e)?;
                }
            }
            Ok(Event::End(ref e)) => {
                if explanation_depth > 0 {
                    explanation_depth -= 1;
                    buf.clear();
                    continue;
                }
                let name = local_name_str(e.local_name().as_ref())?;
                if capturing_scenario_name && name == "name" {
                    let normalized = normalize_space(&scenario_name_buf);
                    if !normalized.is_empty() {
                        matched_scenario = Some(normalized);
                    }
                    capturing_scenario_name = false;
                    scenario_name_buf.clear();
                } else if name == "customLevel"
                    && let Some((level, tokens)) = pending_custom_level.take()
                {
                    for token in tokens.split_whitespace() {
                        custom_levels.insert(token.to_owned(), level);
                    }
                } else if name == "message"
                    && let Some(msg) = pending_message.take()
                {
                    messages.push(KositMessage {
                        id: msg.id,
                        code: msg.code,
                        raw_level: msg.raw_level,
                        effective_level: msg.raw_level,
                        xpath_location: msg.xpath_location,
                        line_number: msg.line_number,
                        column_number: msg.column_number,
                        text: normalize_space(&msg.text),
                        step_id: msg.step_id,
                    });
                } else if name == "validationStepResult" {
                    current_step_id = None;
                }
                stack.pop();
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(OracleError::InvalidKositReport {
                    message: format!("XML parse error in KoSIT report: {e}"),
                });
            }
            _ => {}
        }
        buf.clear();
    }

    if !saw_report_root {
        return Err(OracleError::InvalidKositReport {
            message: "empty or missing `<report>` root element in KoSIT response".to_owned(),
        });
    }

    // Apply `<s:customLevel>` overrides identically to `default-report.xsl` `rep:custom-level(.)`.
    for msg in &mut messages {
        if msg.code != "PROCESSING_ERROR"
            && let Some(&override_level) = custom_levels.get(&msg.code)
        {
            msg.effective_level = override_level;
        }
    }

    Ok(KositReport {
        report_valid,
        scenario_matched,
        matched_scenario,
        assessment,
        has_wellformedness_error,
        messages,
    })
}

/// Parses a standalone Schematron SVRL document (`<svrl:schematron-output>`) into [`KositMessage`] items.
///
/// Extracts `<svrl:failed-assert>` and `<svrl:successful-report>` entries along with their
/// `@id`, `@flag`/`@role`, `@location`, and `<svrl:text>` content.
pub fn parse_svrl(xml: &[u8]) -> Result<Vec<KositMessage>, OracleError> {
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut saw_root = false;
    let mut in_text = false;
    let mut pending: Option<PendingMessage> = None;
    let mut messages = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = local_name_str(e.local_name().as_ref())?;
                if !saw_root {
                    if name != "schematron-output" {
                        return Err(OracleError::InvalidKositReport {
                            message: format!(
                                "expected `<schematron-output>` SVRL root, found `<{name}>`"
                            ),
                        });
                    }
                    saw_root = true;
                } else if name == "failed-assert" || name == "successful-report" {
                    let attrs = read_attrs(&reader, e)?;
                    let level_str = attrs
                        .get("flag")
                        .or_else(|| attrs.get("role"))
                        .map_or("error", String::as_str);
                    let raw_level = KositMessageLevel::parse(level_str);
                    let code = attrs
                        .get("id")
                        .cloned()
                        .filter(|c| !c.trim().is_empty())
                        .unwrap_or_else(|| "UNSPECIFIC".to_owned());
                    pending = Some(PendingMessage {
                        id: attrs.get("id").cloned(),
                        code,
                        raw_level,
                        xpath_location: attrs
                            .get("location")
                            .map(|v| v.trim().to_owned())
                            .filter(|v| !v.is_empty()),
                        line_number: None,
                        column_number: None,
                        step_id: Some("svrl".to_owned()),
                        text: String::new(),
                    });
                } else if name == "text" && pending.is_some() {
                    in_text = true;
                }
            }
            Ok(Event::Empty(ref e)) => {
                let name = local_name_str(e.local_name().as_ref())?;
                if !saw_root {
                    if name != "schematron-output" {
                        return Err(OracleError::InvalidKositReport {
                            message: format!(
                                "expected `<schematron-output>` SVRL root, found `<{name}/>`"
                            ),
                        });
                    }
                    saw_root = true;
                }
            }
            Ok(Event::Text(ref e)) if in_text => {
                let text = e.decode().map_err(|err| OracleError::InvalidKositReport {
                    message: format!("invalid UTF-8 in SVRL text: {err}"),
                })?;
                if let Some(ref mut msg) = pending {
                    msg.text.push_str(&text);
                }
            }
            Ok(Event::CData(ref e)) if in_text => {
                let text = e.decode().map_err(|err| OracleError::InvalidKositReport {
                    message: format!("invalid UTF-8 in SVRL CDATA: {err}"),
                })?;
                if let Some(ref mut msg) = pending {
                    msg.text.push_str(&text);
                }
            }
            Ok(Event::GeneralRef(ref e)) if in_text => {
                if let Some(ref mut msg) = pending {
                    append_general_ref(&mut msg.text, e)?;
                }
            }
            Ok(Event::End(ref e)) => {
                let name = local_name_str(e.local_name().as_ref())?;
                if name == "text" {
                    in_text = false;
                } else if (name == "failed-assert" || name == "successful-report")
                    && let Some(msg) = pending.take()
                {
                    in_text = false;
                    messages.push(KositMessage {
                        id: msg.id,
                        code: msg.code,
                        raw_level: msg.raw_level,
                        effective_level: msg.raw_level,
                        xpath_location: msg.xpath_location,
                        line_number: None,
                        column_number: None,
                        text: normalize_space(&msg.text),
                        step_id: msg.step_id,
                    });
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(OracleError::InvalidKositReport {
                    message: format!("XML parse error in SVRL document: {e}"),
                });
            }
            _ => {}
        }
        buf.clear();
    }

    if !saw_root {
        return Err(OracleError::InvalidKositReport {
            message: "empty or missing `<schematron-output>` root element".to_owned(),
        });
    }

    Ok(messages)
}

/// Parses the XML payload returned by KoSIT's `GET /server/health` endpoint.
pub(crate) fn parse_kosit_health(xml: &[u8]) -> Result<KositHealth, OracleError> {
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut status = String::new();
    let mut app_name = String::new();
    let mut app_version = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                stack.push(local_name_str(e.local_name().as_ref())?);
            }
            Ok(Event::Text(ref e)) => {
                let text = e.decode().map_err(|err| OracleError::InvalidKositReport {
                    message: format!("invalid UTF-8 in KoSIT health response: {err}"),
                })?;
                if stack_ends_with(&stack, &["healthtype", "status"]) {
                    status.push_str(&text);
                } else if stack_ends_with(&stack, &["application", "name"]) {
                    app_name.push_str(&text);
                } else if stack_ends_with(&stack, &["application", "version"]) {
                    app_version.push_str(&text);
                }
            }
            Ok(Event::End(_)) => {
                stack.pop();
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(OracleError::InvalidKositReport {
                    message: format!("invalid XML in KoSIT health response: {e}"),
                });
            }
            _ => {}
        }
        buf.clear();
    }

    let status = normalize_space(&status);
    if status.is_empty() {
        return Err(OracleError::InvalidKositReport {
            message: "missing `<status>` element in KoSIT health response".to_owned(),
        });
    }

    Ok(KositHealth {
        status,
        application_name: (!app_name.trim().is_empty()).then(|| normalize_space(&app_name)),
        application_version: (!app_version.trim().is_empty())
            .then(|| normalize_space(&app_version)),
    })
}

#[cfg(test)]
mod tests {
    use e_invoice_schema::{DiagnosticSource, ProfileId, Severity, ValidationTier};

    use super::{
        KositAssessment, KositMessageLevel, parse_kosit_health, parse_kosit_report, parse_svrl,
    };
    use crate::error::OracleError;
    use crate::resolver::{ResolvedLocation, XPathResolver};

    struct StaticResolver;

    impl XPathResolver for StaticResolver {
        fn resolve(&self, rule_id: &str, _xml_xpath: Option<&str>) -> ResolvedLocation {
            match rule_id {
                "BR-CO-15" => ResolvedLocation {
                    json_pointer: Some("/totals/tax_inclusive_amount".to_owned()),
                    hint: Some("Check tax_exclusive_amount + tax_total.".to_owned()),
                },
                _ => ResolvedLocation::default(),
            }
        }
    }

    #[test]
    fn parses_accepted_report_with_custom_level_downgrade_and_information_omission() {
        // Mirrors pinned xrechnung/scenarios.xml customLevel overrides:
        // BR-CL-23 downgraded error->warning, CII-SR-475 downgraded warning->information.
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<rep:report xmlns:rep="http://www.xoev.de/de/validator/varl/1"
            xmlns:s="http://www.xoev.de/de/validator/framework/1/scenarios"
            varlVersion="1.0.0" valid="false">
  <rep:engine><rep:name>KoSIT Validator 1.6.3</rep:name></rep:engine>
  <rep:scenarioMatched>
    <s:scenario>
      <s:name>EN16931 XRechnung (CII)</s:name>
      <s:createReport>
        <s:resource><s:name>Validation report for XRechnung</s:name></s:resource>
        <s:customLevel level="warning">BR-CL-23 BR-CL-21</s:customLevel>
        <s:customLevel level="information">CII-SR-475 CII-SR-476</s:customLevel>
      </s:createReport>
    </s:scenario>
    <rep:validationStepResult id="val-xsd" valid="true"/>
    <rep:validationStepResult id="val-sch.1" valid="false">
      <rep:message id="val-sch.1.1" level="error" code="BR-CL-23" xpathLocation="/rsm:CrossIndustryInvoice[1]/rsm:SupplyChainTradeTransaction[1]">
        Unit code not in standard list.
      </rep:message>
      <rep:message id="val-sch.1.2" level="warning" code="CII-SR-475" xpathLocation="/rsm:CrossIndustryInvoice[1]">
        Informational CEN 1.3.16 note.
      </rep:message>
    </rep:validationStepResult>
  </rep:scenarioMatched>
  <rep:assessment>
    <rep:accept>
      <rep:explanation>
        <html xmlns="http://www.w3.org/1999/xhtml">
          <body><table><tr><td>HTML content with <message code="FAKE"/> ignored</td></tr></table></body>
        </html>
      </rep:explanation>
    </rep:accept>
  </rep:assessment>
</rep:report>"#;

        let parsed = parse_kosit_report(xml.as_bytes()).expect("valid KoSIT report");
        assert!(!parsed.report_valid);
        assert!(parsed.scenario_matched);
        assert_eq!(
            parsed.matched_scenario.as_deref(),
            Some("EN16931 XRechnung (CII)")
        );
        assert_eq!(parsed.assessment, Some(KositAssessment::Accept));
        assert!(parsed.is_accepted());
        assert_eq!(parsed.messages.len(), 2);
        assert_eq!(parsed.messages[0].raw_level, KositMessageLevel::Error);
        assert_eq!(
            parsed.messages[0].effective_level,
            KositMessageLevel::Warning
        );
        assert_eq!(parsed.messages[1].raw_level, KositMessageLevel::Warning);
        assert_eq!(
            parsed.messages[1].effective_level,
            KositMessageLevel::Information
        );

        let report = parsed.to_validation_report(ProfileId::XRechnung302Cii, None);
        assert!(report.valid);
        assert_eq!(report.tier, ValidationTier::Tier2Kosit);
        // Information message omitted; downgraded BR-CL-23 kept as Warning.
        assert_eq!(report.diagnostics.len(), 1);
        assert_eq!(report.diagnostics[0].rule_id, "BR-CL-23");
        assert_eq!(report.diagnostics[0].severity, Severity::Warning);
        assert_eq!(report.diagnostics[0].source, DiagnosticSource::Kosit);
    }

    #[test]
    fn parses_rejected_report_with_custom_level_upgrade_and_resolver_enrichment() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<rep:report xmlns:rep="http://www.xoev.de/de/validator/varl/1"
            xmlns:s="http://www.xoev.de/de/validator/framework/1/scenarios"
            varlVersion="1.0.0" valid="false">
  <rep:scenarioMatched>
    <s:scenario>
      <s:name>EN16931 XRechnung (UBL Invoice)</s:name>
      <s:createReport>
        <s:customLevel level="error">UBL-CR-646</s:customLevel>
      </s:createReport>
    </s:scenario>
    <rep:validationStepResult id="val-xsd" valid="false">
      <rep:message id="val-xsd.1" level="error" code="cvc-complex-type.2.4.a" lineNumber="42" columnNumber="12">
        Invalid content starting with element &apos;cbc:Foo&apos; &amp; friends.
      </rep:message>
    </rep:validationStepResult>
    <rep:validationStepResult id="val-sch.1" valid="false">
      <rep:message id="val-sch.1.1" level="error" code="BR-CO-15" xpathLocation="/*:Invoice[1]/*:LegalMonetaryTotal[1]">
        [BR-CO-15]-Invoice total amount with VAT (BT-112) = BT-109 + BT-110.
      </rep:message>
      <rep:message id="val-sch.1.2" level="warning" code="UBL-CR-646" xpathLocation="/*:Invoice[1]">
        Sub invoice lines forbidden in CIUS.
      </rep:message>
    </rep:validationStepResult>
  </rep:scenarioMatched>
  <rep:assessment><rep:reject/></rep:assessment>
</rep:report>"#;

        let parsed = parse_kosit_report(xml.as_bytes()).expect("valid rejected report");
        assert!(!parsed.is_accepted());
        assert_eq!(parsed.messages.len(), 3);
        assert_eq!(parsed.messages[0].line_number, Some(42));
        assert_eq!(parsed.messages[0].column_number, Some(12));
        assert_eq!(
            parsed.messages[0].text,
            "Invalid content starting with element 'cbc:Foo' & friends."
        );
        // UBL-CR-646 upgraded from warning -> error
        assert_eq!(parsed.messages[2].raw_level, KositMessageLevel::Warning);
        assert_eq!(parsed.messages[2].effective_level, KositMessageLevel::Error);

        let report = parsed.to_validation_report(ProfileId::XRechnung302Ubl, Some(&StaticResolver));
        assert!(!report.valid);
        assert_eq!(report.error_count(), 3);
        assert_eq!(
            report.diagnostics[1].json_pointer.as_deref(),
            Some("/totals/tax_inclusive_amount")
        );
        assert_eq!(
            report.diagnostics[1].hint.as_deref(),
            Some("Check tax_exclusive_amount + tax_total.")
        );
    }

    #[test]
    fn distinguishes_no_scenario_matched_from_xml_wellformedness_failure() {
        let unmatched_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<rep:report xmlns:rep="http://www.xoev.de/de/validator/varl/1" varlVersion="1.0.0" valid="false">
  <rep:noScenarioMatched>
    <rep:validationStepResult id="val-xml" valid="true"/>
  </rep:noScenarioMatched>
  <rep:assessment><rep:reject/></rep:assessment>
</rep:report>"#;
        let unmatched = parse_kosit_report(unmatched_xml.as_bytes()).expect("unmatched report");
        assert!(!unmatched.scenario_matched);
        assert!(!unmatched.has_wellformedness_error);

        let malformed_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<rep:report xmlns:rep="http://www.xoev.de/de/validator/varl/1" varlVersion="1.0.0" valid="false">
  <rep:noScenarioMatched>
    <rep:validationStepResult id="val-xml" valid="false">
      <rep:message id="val-xml.1" level="error" code="generic-error">SXXP0003 Error reported by XML parser</rep:message>
    </rep:validationStepResult>
  </rep:noScenarioMatched>
  <rep:assessment><rep:reject/></rep:assessment>
</rep:report>"#;
        let malformed = parse_kosit_report(malformed_xml.as_bytes()).expect("malformed report");
        assert!(!malformed.scenario_matched);
        assert!(malformed.has_wellformedness_error);
        assert_eq!(malformed.messages.len(), 1);
    }

    #[test]
    fn processing_error_never_overridden_by_custom_level() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<rep:report xmlns:rep="http://www.xoev.de/de/validator/varl/1"
            xmlns:s="http://www.xoev.de/de/validator/framework/1/scenarios"
            varlVersion="1.0.0" valid="false">
  <rep:scenarioMatched>
    <s:scenario>
      <s:name>EN16931 (CII)</s:name>
      <s:createReport>
        <s:customLevel level="information">PROCESSING_ERROR</s:customLevel>
      </s:createReport>
    </s:scenario>
    <rep:validationStepResult id="val-sch.1" valid="false">
      <rep:message id="val-sch.1.processing-error" level="error" code="PROCESSING_ERROR" xpathLocation="/">
        The Schematron validation did not produce an SVRL result.
      </rep:message>
    </rep:validationStepResult>
  </rep:scenarioMatched>
  <rep:assessment><rep:reject/></rep:assessment>
</rep:report>"#;

        let parsed = parse_kosit_report(xml.as_bytes()).expect("processing error report");
        assert_eq!(parsed.messages[0].effective_level, KositMessageLevel::Error);
        assert!(!parsed.is_accepted());
    }

    #[test]
    fn parses_standalone_svrl_document() {
        let svrl = r#"<?xml version="1.0" encoding="UTF-8"?>
<svrl:schematron-output xmlns:svrl="http://purl.oclc.org/dsdl/svrl">
  <svrl:failed-assert id="BR-DE-15" flag="fatal" location="/*:Invoice[1]">
    <svrl:text>Das Element "Buyer reference" (BT-10) muss übermittelt werden.</svrl:text>
  </svrl:failed-assert>
  <svrl:successful-report id="NOTE-1" role="warning" location="/*:Invoice[1]">
    <svrl:text>Advisory notice</svrl:text>
  </svrl:successful-report>
</svrl:schematron-output>"#;

        let msgs = parse_svrl(svrl.as_bytes()).expect("valid svrl");
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].code, "BR-DE-15");
        assert_eq!(msgs[0].effective_level, KositMessageLevel::Error);
        assert_eq!(msgs[0].xpath_location.as_deref(), Some("/*:Invoice[1]"));
        assert_eq!(msgs[1].code, "NOTE-1");
        assert_eq!(msgs[1].effective_level, KositMessageLevel::Warning);
    }

    #[test]
    fn parses_kosit_health_xml() {
        let health_xml = br#"<healthtype xmlns:ns2="http://www.xoev.de/de/validator/framework/1/daemon"><ns2:status>UP</ns2:status><ns2:application><ns2:name>KoSIT Validator</ns2:name><ns2:version>1.6.3</ns2:version></ns2:application></healthtype>"#;
        let health = parse_kosit_health(health_xml).expect("valid health xml");
        assert_eq!(health.status, "UP");
        assert_eq!(health.application_name.as_deref(), Some("KoSIT Validator"));
        assert_eq!(health.application_version.as_deref(), Some("1.6.3"));
    }

    #[test]
    fn rejects_non_report_root_element() {
        let err = parse_kosit_report(b"<Invoice/>").expect_err("wrong root");
        assert!(matches!(err, OracleError::InvalidKositReport { .. }));
    }
}
