//! Shared XML compilation output, error, and [`XmlCompiler`] trait contract.
//!
//! Implemented by `crates/xml-cii` (UN/CEFACT CII D16B) and `crates/xml-ubl`
//! (OASIS UBL 2.1 `Invoice` and `CreditNote`).

use thiserror::Error;

use crate::invoice::Invoice;
use crate::profile::{ProfileId, ProfileSpec, XmlSyntax};
use crate::source_map::SourceMap;

/// Deterministic XML compilation result paired with its synchronized [`SourceMap`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledXml {
    /// Target e-invoice profile used during compilation.
    pub profile: ProfileId,
    /// UTF-8 XML document bytes (without BOM, with explicit XML declaration).
    pub xml_bytes: Vec<u8>,
    /// Synchronized `XML XPath -> RFC 6901 JSON Pointer` mapping recorded during emission.
    pub source_map: SourceMap,
}

impl CompiledXml {
    /// Returns the compiled XML payload as a UTF-8 string slice when valid UTF-8.
    #[must_use]
    pub fn as_xml_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.xml_bytes).ok()
    }
}

/// Errors produced when compiling a canonical [`Invoice`] into CII D16B or UBL 2.1 XML.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CompileError {
    /// The supplied [`ProfileSpec`] targets a different XML syntax than this compiler supports.
    #[error("profile `{profile}` expects XML syntax `{actual}`, but compiler targets `{expected}`")]
    SyntaxMismatch {
        /// XML syntax implemented by the invoked compiler.
        expected: XmlSyntax,
        /// XML syntax configured on the requested profile.
        actual: XmlSyntax,
        /// Requested profile identifier.
        profile: ProfileId,
    },

    /// A canonical field combination cannot be faithfully represented in the target XML syntax
    /// without silently dropping data (e.g., UBL 2.1 `CreditNote` with `due_date` but no `payment.means_code`).
    #[error("cannot map canonical field `{field}` in target XML syntax: {reason}")]
    UnsupportedMapping {
        /// Canonical field path or identifier that could not be mapped.
        field: &'static str,
        /// Explanation of the target syntax restriction.
        reason: String,
    },

    /// Low-level XML writer failure while serializing events into UTF-8 bytes.
    #[error("XML serialization failed: {message}")]
    XmlSerialization {
        /// Underlying writer error description.
        message: String,
    },
}

/// Shared interface implemented by deterministic EN 16931 XML syntax compilers.
pub trait XmlCompiler {
    /// Compiles a canonical [`Invoice`] for `profile` into deterministic UTF-8 XML bytes
    /// and a synchronized [`SourceMap`].
    fn compile(
        &self,
        invoice: &Invoice,
        profile: &ProfileSpec,
    ) -> Result<CompiledXml, CompileError>;
}
