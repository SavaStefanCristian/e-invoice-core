//! Shared syntax-agnostic inbound XML parsing contract, resource limits,
//! profile detection metadata, structured warnings, and error types.
//!
//! Implemented by `crates/xml-cii` (UN/CEFACT CII D16B) and `crates/xml-ubl`
//! (OASIS UBL 2.1 `Invoice` and `CreditNote`) per `docs/specs/inbound-parsing.md`.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::invoice::Invoice;
use crate::profile::{ProfileId, ProfileRegistry, XmlSyntax};

/// Default maximum inbound XML payload size in bytes (10 MiB).
pub const DEFAULT_MAX_XML_BYTES: usize = 10 * 1024 * 1024;

/// Default maximum XML element nesting depth.
pub const DEFAULT_MAX_XML_DEPTH: usize = 64;

/// Default maximum XML streaming events processed per document.
pub const DEFAULT_MAX_XML_EVENTS: usize = 500_000;

/// Default maximum decoded byte length for any single text or CDATA node (64 KiB).
pub const DEFAULT_MAX_TEXT_NODE_BYTES: usize = 64 * 1024;

/// Default maximum number of invoice line items (`BG-25`) accepted per document.
pub const DEFAULT_MAX_INVOICE_LINES: usize = 10_000;

/// Resource and security bounds enforced when parsing untrusted inbound XML documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParseLimits {
    /// Maximum allowed raw XML input byte length.
    pub max_bytes: usize,
    /// Maximum allowed XML element nesting depth.
    pub max_depth: usize,
    /// Maximum allowed total XML events processed before aborting.
    pub max_events: usize,
    /// Maximum allowed decoded byte length for any single text or CDATA element value.
    pub max_text_len: usize,
    /// Maximum allowed number of invoice line items (`BG-25`).
    pub max_lines: usize,
}

impl ParseLimits {
    /// Constructs [`ParseLimits`] initialized to the workspace default security bounds.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_bytes: DEFAULT_MAX_XML_BYTES,
            max_depth: DEFAULT_MAX_XML_DEPTH,
            max_events: DEFAULT_MAX_XML_EVENTS,
            max_text_len: DEFAULT_MAX_TEXT_NODE_BYTES,
            max_lines: DEFAULT_MAX_INVOICE_LINES,
        }
    }
}

impl Default for ParseLimits {
    fn default() -> Self {
        Self::new()
    }
}

/// Identifies which [`ParseLimits`] bound was exceeded while parsing an inbound XML document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParseLimitKind {
    /// Raw XML byte size exceeded [`ParseLimits::max_bytes`].
    MaxBytes,
    /// Element nesting depth exceeded [`ParseLimits::max_depth`].
    MaxDepth,
    /// Total XML event count exceeded [`ParseLimits::max_events`].
    MaxEvents,
    /// Accumulated text/CDATA node byte length exceeded [`ParseLimits::max_text_len`].
    MaxTextLen,
    /// Invoice line count (`BG-25`) exceeded [`ParseLimits::max_lines`].
    MaxLines,
}

impl ParseLimitKind {
    /// Returns the canonical `snake_case` identifier for this resource limit.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MaxBytes => "max_bytes",
            Self::MaxDepth => "max_depth",
            Self::MaxEvents => "max_events",
            Self::MaxTextLen => "max_text_len",
            Self::MaxLines => "max_lines",
        }
    }
}

impl fmt::Display for ParseLimitKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Detected syntax, raw EN 16931 context URNs (`BT-24` / `BT-23`), and matched
/// [`ProfileId`] extracted from an inbound XML document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DetectedProfile {
    /// XML syntax detected from the root element and namespace URI.
    pub syntax: XmlSyntax,

    /// Matched registered [`ProfileId`], or `None` if `customization_id` belongs to an
    /// unrecognized CIUS or extension profile.
    #[serde(default)]
    pub profile_id: Option<ProfileId>,

    /// Raw `BT-24` Specification / Customization identifier URN.
    pub customization_id: String,

    /// Optional raw `BT-23` Business process / Profile identifier URN.
    #[serde(default)]
    pub business_process_id: Option<String>,
}

impl DetectedProfile {
    /// Constructs a [`DetectedProfile`] from the detected [`XmlSyntax`] and raw `BT-24` / `BT-23` URNs,
    /// resolving `profile_id` via [`ProfileRegistry::detect_for_syntax`].
    #[must_use]
    pub fn from_urns(
        syntax: XmlSyntax,
        customization_id: String,
        business_process_id: Option<String>,
    ) -> Self {
        let profile_id = ProfileRegistry::detect_for_syntax(syntax, &customization_id);
        Self {
            syntax,
            profile_id,
            customization_id,
            business_process_id,
        }
    }
}

/// Structured category for a non-fatal inbound [`ParseWarning`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParseWarningKind {
    /// A valid or optional XML element/subtree not modeled in canonical [`Invoice`] `v1.0`.
    UnmappedElement,
    /// An optional XML attribute not modeled in canonical [`Invoice`] `v1.0`.
    UnmappedAttribute,
    /// A repeated occurrence of a legitimately repeatable XML block whose canonical `v1.0`
    /// representation is singular (first occurrence kept).
    RepeatedElementIgnored,
    /// The document's `BT-24` customization URN did not match any registered [`ProfileId`].
    UnrecognizedProfile,
}

impl ParseWarningKind {
    /// Returns the canonical `snake_case` identifier for this warning category.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnmappedElement => "unmapped_element",
            Self::UnmappedAttribute => "unmapped_attribute",
            Self::RepeatedElementIgnored => "repeated_element_ignored",
            Self::UnrecognizedProfile => "unrecognized_profile",
        }
    }
}

impl fmt::Display for ParseWarningKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Non-fatal structured warning emitted during inbound XML parsing when valid or optional
/// content cannot be represented in canonical [`Invoice`] `v1.0` without silent data loss.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParseWarning {
    /// Structured warning category.
    pub kind: ParseWarningKind,

    /// Normalized local-name XML XPath of the element that triggered the warning
    /// (e.g., `"/CrossIndustryInvoice[1]/SupplyChainTradeTransaction[1]/ApplicableHeaderTradeAgreement[1]/SpecifiedProcuringProject[1]"`).
    pub xml_xpath: String,

    /// Optional bound XML namespace URI of the element.
    #[serde(default)]
    pub namespace_uri: Option<String>,

    /// Developer-facing explanation (including EN 16931 `BT-*`/`BG-*` context where known).
    pub message: String,
}

/// Result of parsing an inbound EN 16931 XML invoice into canonical [`Invoice`] `v1.0`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParsedInvoice {
    /// Parsed canonical EN 16931 invoice (`v1.0`).
    pub invoice: Invoice,

    /// Detected XML syntax, raw `BT-24`/`BT-23` URNs, and matched registered profile (if any).
    pub detected_profile: DetectedProfile,

    /// Deterministic document-order list of non-fatal warnings for unmapped elements,
    /// attributes, ignored repeated non-critical blocks, or unrecognized CIUS profiles.
    #[serde(default)]
    pub warnings: Vec<ParseWarning>,
}

impl ParsedInvoice {
    /// Returns `true` if one or more non-fatal warnings were emitted during parsing.
    #[must_use]
    pub fn has_warnings(&self) -> bool {
        !self.warnings.is_empty()
    }

    /// Returns the number of non-fatal warnings emitted during parsing.
    #[must_use]
    pub fn warning_count(&self) -> usize {
        self.warnings.len()
    }
}

/// Structured errors returned when parsing untrusted inbound XML into canonical [`Invoice`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ParseError {
    /// Input XML bytes failed strict UTF-8 decoding.
    #[error("inbound XML is not valid UTF-8: {message}")]
    InvalidUtf8 {
        /// Underlying UTF-8 validation error description.
        message: String,
    },

    /// Input XML used or declared a non-UTF-8 character encoding (e.g., UTF-16 BOM or `ISO-8859-1`).
    #[error("unsupported XML character encoding `{encoding}` (only UTF-8 is permitted)")]
    UnsupportedEncoding {
        /// Detected BOM or declared XML encoding identifier.
        encoding: String,
    },

    /// Input XML contained a forbidden `<!DOCTYPE` declaration (blocked to prevent DTD/XXE attacks).
    #[error("forbidden XML DOCTYPE declaration rejected for security")]
    ForbiddenDtd,

    /// Input XML referenced a custom or external XML entity (`<!ENTITY` / `&custom;`).
    #[error("forbidden XML entity reference `&{name};` rejected for security")]
    ForbiddenEntity {
        /// Unrecognized entity name encountered in text or attribute content.
        name: String,
    },

    /// Input XML exceeded a configured [`ParseLimits`] security bound.
    #[error("inbound XML exceeded {limit} limit: actual {actual} > max {max}")]
    LimitExceeded {
        /// Which resource limit was exceeded.
        limit: ParseLimitKind,
        /// Observed count or byte length that triggered rejection.
        actual: usize,
        /// Configured maximum permitted bound.
        max: usize,
    },

    /// Input XML was syntactically malformed, truncated, had mismatched tags, undeclared prefixes,
    /// or trailing non-whitespace content outside the root element.
    #[error("malformed XML: {message}")]
    MalformedXml {
        /// Human-readable XML syntax failure description.
        message: String,
    },

    /// Root element local name or namespace URI did not match the expected EN 16931 syntax.
    #[error(
        "unexpected root element `{local_name}` (namespace `{namespace_uri:?}`): expected {expected}"
    )]
    UnexpectedRoot {
        /// Description of the expected root element and namespace URI.
        expected: &'static str,
        /// Actual root element local name.
        local_name: String,
        /// Actual bound root element namespace URI, if any.
        namespace_uri: Option<String>,
    },

    /// A mandatory canonical EN 16931 field, attribute, or XML container was missing.
    #[error("missing required field `{field}` at `{xml_xpath}`")]
    MissingField {
        /// Canonical field path or EN 16931 identifier (e.g., `"/id"`, `"@currencyID"`).
        field: &'static str,
        /// Normalized XML XPath where the field was expected.
        xml_xpath: String,
    },

    /// A modeled field contained an invalid decimal, code-list value, boolean, duplicate critical
    /// singleton, or domain-rule violation.
    #[error("invalid value `{value}` for `{field}` at `{xml_xpath}`: {reason}")]
    InvalidValue {
        /// Canonical field path or identifier.
        field: &'static str,
        /// Normalized XML XPath of the offending element or attribute.
        xml_xpath: String,
        /// Raw offending string value.
        value: String,
        /// Human-readable explanation of why the value was rejected.
        reason: String,
    },

    /// A modeled date field failed format or calendar date validation.
    #[error("invalid date `{value}` for `{field}` at `{xml_xpath}`: {reason}")]
    InvalidDate {
        /// Canonical date field path (e.g., `"/issue_date"`).
        field: &'static str,
        /// Normalized XML XPath of the offending date element.
        xml_xpath: String,
        /// Raw offending date string or format attribute.
        value: String,
        /// Human-readable explanation of the date validation failure.
        reason: String,
    },
}

/// Shared interface implemented by hardened inbound EN 16931 XML syntax parsers.
pub trait XmlParser {
    /// Parses untrusted XML bytes using [`ParseLimits::default`].
    fn parse(&self, xml_bytes: &[u8]) -> Result<ParsedInvoice, ParseError> {
        self.parse_with_limits(xml_bytes, &ParseLimits::default())
    }

    /// Parses untrusted XML bytes enforcing explicit [`ParseLimits`].
    fn parse_with_limits(
        &self,
        xml_bytes: &[u8],
        limits: &ParseLimits,
    ) -> Result<ParsedInvoice, ParseError>;
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_MAX_INVOICE_LINES, DEFAULT_MAX_TEXT_NODE_BYTES, DEFAULT_MAX_XML_BYTES,
        DEFAULT_MAX_XML_DEPTH, DEFAULT_MAX_XML_EVENTS, DetectedProfile, ParseError, ParseLimitKind,
        ParseLimits, ParseWarning, ParseWarningKind,
    };
    use crate::profile::{ProfileId, XmlSyntax};

    #[test]
    fn parse_limits_defaults_and_json_roundtrip() {
        let limits = ParseLimits::default();
        assert_eq!(limits.max_bytes, DEFAULT_MAX_XML_BYTES);
        assert_eq!(limits.max_depth, DEFAULT_MAX_XML_DEPTH);
        assert_eq!(limits.max_events, DEFAULT_MAX_XML_EVENTS);
        assert_eq!(limits.max_text_len, DEFAULT_MAX_TEXT_NODE_BYTES);
        assert_eq!(limits.max_lines, DEFAULT_MAX_INVOICE_LINES);

        let json = serde_json::to_string(&limits).expect("serialize ParseLimits");
        let parsed: ParseLimits = serde_json::from_str(&json).expect("deserialize ParseLimits");
        assert_eq!(parsed, limits);

        // Unknown fields are rejected.
        let bad = r#"{"max_bytes":1,"max_depth":1,"max_events":1,"max_text_len":1,"max_lines":1,"extra":true}"#;
        assert!(serde_json::from_str::<ParseLimits>(bad).is_err());
    }

    #[test]
    fn detected_profile_and_warning_roundtrip_json() {
        let detected = DetectedProfile::from_urns(
            XmlSyntax::CiiD16b,
            "urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0".to_owned(),
            Some("urn:fdc:peppol.eu:2017:poacc:billing:01:1.0".to_owned()),
        );
        assert_eq!(detected.profile_id, Some(ProfileId::XRechnung302Cii));

        let json = serde_json::to_string(&detected).expect("serialize DetectedProfile");
        let parsed: DetectedProfile =
            serde_json::from_str(&json).expect("deserialize DetectedProfile");
        assert_eq!(parsed, detected);

        let warning = ParseWarning {
            kind: ParseWarningKind::UnmappedElement,
            xml_xpath: "/CrossIndustryInvoice[1]/SupplyChainTradeTransaction[1]/ApplicableHeaderTradeAgreement[1]/SpecifiedProcuringProject[1]".to_owned(),
            namespace_uri: Some(
                "urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100"
                    .to_owned(),
            ),
            message: "Unmapped optional EN 16931 element SpecifiedProcuringProject (BT-11)."
                .to_owned(),
        };
        assert_eq!(warning.kind.to_string(), "unmapped_element");
        let w_json = serde_json::to_string(&warning).expect("serialize warning");
        let w_parsed: ParseWarning = serde_json::from_str(&w_json).expect("deserialize warning");
        assert_eq!(w_parsed, warning);
    }

    #[test]
    fn parse_error_display_is_informative() {
        let err = ParseError::LimitExceeded {
            limit: ParseLimitKind::MaxDepth,
            actual: 65,
            max: 64,
        };
        assert_eq!(
            err.to_string(),
            "inbound XML exceeded max_depth limit: actual 65 > max 64"
        );
        assert_eq!(ParseLimitKind::MaxBytes.as_str(), "max_bytes");
        assert_eq!(ParseLimitKind::MaxEvents.as_str(), "max_events");
        assert_eq!(ParseLimitKind::MaxTextLen.as_str(), "max_text_len");
        assert_eq!(ParseLimitKind::MaxLines.as_str(), "max_lines");
    }
}
