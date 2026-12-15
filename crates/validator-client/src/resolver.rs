//! Lightweight XPath-to-JSON-Pointer resolution hook for KoSIT diagnostics.
//!
//! Gate 3 XML compilers (`crates/xml-cii` and `crates/xml-ubl`) attach a concrete
//! `SourceMap` implementation of [`XPathResolver`] to enrich Tier-2 KoSIT diagnostics
//! with canonical RFC 6901 JSON Pointers and actionable developer hints.

/// Result of resolving a KoSIT rule ID and optional raw XML XPath back to the canonical JSON schema.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedLocation {
    /// Canonical RFC 6901 JSON Pointer (e.g., `"/totals/tax_inclusive_amount"`).
    pub json_pointer: Option<String>,
    /// Optional actionable fix hint for the triggered regulatory rule.
    pub hint: Option<String>,
}

/// Strategy trait mapping a KoSIT rule ID and optional XML XPath to a canonical JSON location.
pub trait XPathResolver {
    /// Resolves `(rule_id, xml_xpath)` into a [`ResolvedLocation`].
    fn resolve(&self, rule_id: &str, xml_xpath: Option<&str>) -> ResolvedLocation;
}

/// Default resolver that performs no XPath mapping and leaves `json_pointer` and `hint` as `None`.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopResolver;

impl XPathResolver for NoopResolver {
    fn resolve(&self, _rule_id: &str, _xml_xpath: Option<&str>) -> ResolvedLocation {
        ResolvedLocation::default()
    }
}
