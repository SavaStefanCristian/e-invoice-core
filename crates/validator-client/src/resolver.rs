//! Lightweight XPath-to-JSON-Pointer resolution hook for KoSIT diagnostics.
//!
//! Re-exports the canonical [`XPathResolver`], [`ResolvedLocation`], and [`NoopResolver`]
//! contracts from [`e_invoice_schema`] so Gate 3 XML compilers (`crates/xml-cii` and
//! `crates/xml-ubl`) attach [`e_invoice_schema::SourceMap`] directly to Tier-2 KoSIT
//! validation calls with zero adapter boilerplate.

pub use e_invoice_schema::{NoopResolver, ResolvedLocation, XPathResolver};
