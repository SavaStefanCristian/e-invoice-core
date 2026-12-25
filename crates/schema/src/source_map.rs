//! Deterministic `XML XPath -> RFC 6901 JSON Pointer` source map, XPath dialect
//! canonicalizer, and [`XPathResolver`] strategy contract.
//!
//! Shared across `crates/xml-cii`, `crates/xml-ubl`, and `crates/validator-client` so
//! KoSIT VARL/SVRL diagnostics resolve cleanly back to canonical JSON fields without
//! circular or HTTP dependencies in the XML compilers.

use std::collections::BTreeMap;
use std::fmt::Write as _;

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

/// Normalizes a raw XML XPath expression from KoSIT VARL/SVRL into canonical local-name
/// indexed form (`/LocalName[1]/Child[2]`).
///
/// Handles all XPath dialects emitted by pinned KoSIT/Schematron engines:
/// 1. XPath 3.0 EQName (`SchXslt 1.10.1` in CEN EN 16931 & XRechnung):
///    `/Q{urn:...}Invoice[1]/Q{urn:...}InvoiceLine[2]/@Q{}unitCode`
/// 2. ISO Schematron `namespace-uri()` predicates:
///    `/*:CrossIndustryInvoice[namespace-uri()='urn:...'][1]/*:SupplyChainTradeTransaction[1]`
/// 3. Namespace-prefixed paths (including omitted `[1]` on root/singletons):
///    `/ubl:Invoice/cac:InvoiceLine[2]/cbc:LineExtensionAmount`
/// 4. Factur-X `schematron-get-full-path-3` paths:
///    `/rsm:CrossIndustryInvoice/rsm:SupplyChainTradeTransaction[1]/...`
///
/// Trailing attribute steps (`@attr`, `@Q{}attr`) are stripped so resolution targets the
/// owning element registered in [`SourceMap`].
#[must_use]
pub fn normalize_xpath(raw_xpath: &str) -> String {
    let trimmed = raw_xpath.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let segments = split_xpath_segments(trimmed);
    let mut normalized = String::with_capacity(trimmed.len());

    for seg in segments {
        let seg = seg.trim();
        if seg.is_empty() || seg.starts_with('@') {
            continue;
        }

        let Some((local_name, index)) = parse_xpath_segment(seg) else {
            continue;
        };
        if local_name.is_empty() {
            continue;
        }

        normalized.push('/');
        normalized.push_str(local_name);
        let _ = write!(normalized, "[{index}]");
    }

    normalized
}

/// Splits an XPath expression on `/` characters that occur outside `{...}`, `[...]`,
/// single quotes, and double quotes (preventing splits inside `http://...` namespace URIs).
fn split_xpath_segments(input: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut brace_depth: usize = 0;
    let mut bracket_depth: usize = 0;
    let mut in_single = false;
    let mut in_double = false;
    let mut start: usize = 0;

    for (idx, ch) in input.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '{' if !in_single && !in_double => brace_depth = brace_depth.saturating_add(1),
            '}' if !in_single && !in_double => brace_depth = brace_depth.saturating_sub(1),
            '[' if !in_single && !in_double => bracket_depth = bracket_depth.saturating_add(1),
            ']' if !in_single && !in_double => bracket_depth = bracket_depth.saturating_sub(1),
            '/' if !in_single && !in_double && brace_depth == 0 && bracket_depth == 0 => {
                if idx > start
                    && let Some(slice) = input.get(start..idx)
                {
                    segments.push(slice);
                }
                start = idx + 1;
            }
            _ => {}
        }
    }

    if start < input.len()
        && let Some(tail) = input.get(start..)
    {
        segments.push(tail);
    }

    segments
}

/// Extracts `(local_name, 1_based_index)` from a single XPath element step.
fn parse_xpath_segment(segment: &str) -> Option<(&str, usize)> {
    // Strip leading EQName `Q{namespace-uri}` if present.
    let without_eqname = if let Some(after_q) = segment.strip_prefix("Q{") {
        let close = after_q.find('}')?;
        after_q.get(close + 1..)?
    } else {
        segment
    };

    // Split element name from any `[...]` predicates.
    let (name_part, predicates) = match without_eqname.find('[') {
        Some(pos) => (
            without_eqname.get(..pos).unwrap_or_default(),
            without_eqname.get(pos..).unwrap_or_default(),
        ),
        None => (without_eqname, ""),
    };

    // Strip any `prefix:` or `*:` qualifier.
    let local_name = match name_part.rfind(':') {
        Some(colon) => name_part.get(colon + 1..).unwrap_or_default(),
        None => name_part,
    }
    .trim();

    if local_name.is_empty() || local_name == "*" {
        return None;
    }

    let index = extract_positional_index(predicates).unwrap_or(1);
    Some((local_name, index))
}

/// Scans bracketed XPath predicates and returns the first positive integer positional predicate.
fn extract_positional_index(predicates: &str) -> Option<usize> {
    let mut rest = predicates;
    while let Some(open) = rest.find('[') {
        let after_open = rest.get(open + 1..)?;
        let close = find_matching_bracket(after_open)?;
        let inner = after_open.get(..close)?.trim();
        if !inner.is_empty()
            && inner.bytes().all(|b| b.is_ascii_digit())
            && let Ok(n) = inner.parse::<usize>()
            && n >= 1
        {
            return Some(n);
        }
        rest = after_open.get(close + 1..).unwrap_or_default();
    }
    None
}

/// Finds the closing `]` matching an already-opened `[` while skipping quoted strings.
fn find_matching_bracket(s: &str) -> Option<usize> {
    let mut depth: usize = 0;
    let mut in_single = false;
    let mut in_double = false;

    for (idx, ch) in s.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '[' if !in_single && !in_double => depth = depth.saturating_add(1),
            ']' if !in_single && !in_double => {
                if depth == 0 {
                    return Some(idx);
                }
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    None
}

/// Deterministic mapping from canonicalized XML XPaths to RFC 6901 JSON Pointers.
///
/// Built alongside XML emission by `crates/xml-cii` and `crates/xml-ubl` and passed
/// directly to `crates/validator-client` via [`XPathResolver`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceMap {
    entries: BTreeMap<String, String>,
}

impl SourceMap {
    /// Creates an empty [`SourceMap`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    /// Registers an XML XPath (normalized automatically) to an RFC 6901 JSON Pointer.
    pub fn insert(&mut self, xpath: impl AsRef<str>, json_pointer: impl Into<String>) {
        let key = normalize_xpath(xpath.as_ref());
        if !key.is_empty() {
            self.entries.insert(key, json_pointer.into());
        }
    }

    /// Inserts an already-normalized canonical XPath key without re-parsing.
    pub fn insert_normalized(
        &mut self,
        normalized_xpath: impl Into<String>,
        json_pointer: impl Into<String>,
    ) {
        let key = normalized_xpath.into();
        if !key.is_empty() {
            self.entries.insert(key, json_pointer.into());
        }
    }

    /// Looks up the exact JSON Pointer registered for `raw_xpath` after canonicalization.
    #[must_use]
    pub fn get(&self, raw_xpath: &str) -> Option<&str> {
        let normalized = normalize_xpath(raw_xpath);
        self.entries.get(&normalized).map(String::as_str)
    }

    /// Returns the number of registered XPath entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if no XPath mappings are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the underlying deterministically ordered `BTreeMap` of normalized XPaths to JSON Pointers.
    #[must_use]
    pub const fn entries(&self) -> &BTreeMap<String, String> {
        &self.entries
    }

    /// Resolves `(rule_id, raw_xpath)` to a canonical JSON Pointer and optional developer hint.
    ///
    /// Resolution priority per `SPEC.md` §6:
    /// 1. Document-level rule-ID override table (missing fields and document-root / totals rules).
    /// 2. Context-scoped rule-ID child overrides (indexed containers such as `/lines/{i}/tax` -> `/lines/{i}/tax/rate_percent`).
    /// 3. Exact normalized XPath match in this source map, falling back to the longest registered ancestor prefix.
    #[must_use]
    pub fn resolve(&self, rule_id: &str, raw_xpath: Option<&str>) -> ResolvedLocation {
        let hint = rule_hint(rule_id).map(str::to_owned);

        // Step 1: Document-level rule overrides (root/totals/missing-field rules).
        if let Some(pointer) = document_rule_override(rule_id) {
            return ResolvedLocation {
                json_pointer: Some(pointer.to_owned()),
                hint,
            };
        }

        // Step 2 & 3: Normalize XPath, resolve exact or longest-ancestor pointer,
        // and apply any context-scoped child override for indexed elements.
        let base_pointer = raw_xpath.and_then(|xp| self.lookup_with_ancestor_fallback(xp));

        let json_pointer = base_pointer.map(|base| apply_scoped_rule_override(rule_id, base));

        ResolvedLocation { json_pointer, hint }
    }

    /// Looks up `raw_xpath` exactly, or walks up ancestor segments until a registered container matches.
    fn lookup_with_ancestor_fallback(&self, raw_xpath: &str) -> Option<&str> {
        let normalized = normalize_xpath(raw_xpath);
        if normalized.is_empty() {
            return None;
        }

        let mut current = normalized.as_str();
        loop {
            if let Some(ptr) = self.entries.get(current) {
                return Some(ptr.as_str());
            }
            match current.rfind('/') {
                Some(0) | None => return None,
                Some(pos) => {
                    current = current.get(..pos)?;
                }
            }
        }
    }
}

impl XPathResolver for SourceMap {
    fn resolve(&self, rule_id: &str, xml_xpath: Option<&str>) -> ResolvedLocation {
        Self::resolve(self, rule_id, xml_xpath)
    }
}

/// Document-level rule-ID overrides for rules that fire on root/parent containers or absent elements.
fn document_rule_override(rule_id: &str) -> Option<&'static str> {
    match rule_id {
        // Core header & party presence
        "BR-02" => Some("/id"),
        "BR-03" => Some("/issue_date"),
        "BR-04" => Some("/type_code"),
        "BR-05" => Some("/currency_code"),
        "BR-06" => Some("/seller/name"),
        "BR-07" => Some("/buyer/name"),
        "BR-08" => Some("/seller/address"),
        "BR-09" => Some("/seller/address/country_code"),
        "BR-10" => Some("/buyer/address"),
        "BR-11" => Some("/buyer/address/country_code"),
        "BR-16" => Some("/lines"),
        "BR-CO-18" => Some("/tax_breakdown"),
        "BR-CO-19" => Some("/billing_period"),
        "BR-29" => Some("/billing_period/end_date"),
        "BR-CO-25" => Some("/due_date"),
        "BR-CO-26" => Some("/seller/legal_registration_id"),

        // Totals arithmetic & decimal precision
        "BR-12" | "BR-CO-10" | "BR-DEC-09" => Some("/totals/line_net_total"),
        "BR-CO-11" | "BR-DEC-10" => Some("/totals/allowances_total"),
        "BR-CO-12" | "BR-DEC-11" => Some("/totals/charges_total"),
        "BR-13" | "BR-CO-13" | "BR-DEC-12" => Some("/totals/tax_exclusive_amount"),
        "BR-CO-14" | "BR-DEC-13" => Some("/totals/tax_total"),
        "BR-14" | "BR-CO-15" | "BR-DEC-14" => Some("/totals/tax_inclusive_amount"),
        "BR-DEC-16" => Some("/totals/prepaid_amount"),
        "BR-DEC-17" => Some("/totals/rounding_amount"),
        "BR-15" | "BR-CO-16" | "BR-DEC-18" => Some("/totals/payable_amount"),

        // Dual currency
        "BR-53" | "BR-DEC-15" | "PEPPOL-EN16931-R054" | "PEPPOL-EN16931-R055" => {
            Some("/totals/tax_total_in_accounting_currency")
        }
        "PEPPOL-EN16931-R005" => Some("/tax_currency_code"),

        // Payment instructions
        "BR-49" => Some("/payment/means_code"),
        "BR-50" | "BR-61" | "BR-DE-19" | "DE-R-019" => Some("/payment/credit_transfer/iban"),

        // XRechnung 3.0.2 (BR-DE-*) & Peppol BIS 3.0 German domestic (DE-R-*) overrides
        "BR-DE-1" | "DE-R-001" => Some("/payment"),
        "BR-DE-2" | "DE-R-002" => Some("/seller/contact"),
        "BR-DE-3" | "DE-R-003" => Some("/seller/address/city"),
        "BR-DE-4" | "DE-R-004" => Some("/seller/address/postal_code"),
        "BR-DE-5" | "DE-R-005" => Some("/seller/contact/name"),
        "BR-DE-6" | "BR-DE-27" | "DE-R-006" | "DE-R-027" => Some("/seller/contact/phone"),
        "BR-DE-7" | "BR-DE-28" | "DE-R-007" | "DE-R-028" => Some("/seller/contact/email"),
        "BR-DE-8" | "DE-R-008" => Some("/buyer/address/city"),
        "BR-DE-9" | "DE-R-009" => Some("/buyer/address/postal_code"),
        "BR-DE-15" | "DE-R-015" => Some("/buyer_reference"),
        "BR-DE-16" | "DE-R-016" => Some("/seller/vat_id"),
        "BR-DE-17" | "DE-R-017" => Some("/type_code"),
        "BR-DE-18" | "DE-R-018" => Some("/payment/terms_description"),
        "BR-DE-23-a" | "DE-R-023-1" => Some("/payment/credit_transfer"),
        "BR-DE-26" | "DE-R-026" => Some("/preceding_invoices"),

        // Peppol BIS 3.0 (also embedded in XRechnung)
        "PEPPOL-EN16931-R003" => Some("/buyer_reference"),
        "PEPPOL-EN16931-R010" => Some("/buyer/electronic_address"),
        "PEPPOL-EN16931-R020" => Some("/seller/electronic_address"),

        _ => None,
    }
}

/// Refines an indexed container JSON Pointer when a Schematron rule fires on a parent
/// element (e.g., `/lines/0/tax` + `BR-O-05` -> `/lines/0/tax/rate_percent`, or
/// `/tax_breakdown/0/category_code` + `BR-S-08` -> `/tax_breakdown/0/taxable_amount`).
fn apply_scoped_rule_override(rule_id: &str, base_pointer: &str) -> String {
    // Line-level VAT rate rules (context is `ClassifiedTaxCategory` in UBL / `ApplicableTradeTax` in CII).
    if matches!(
        rule_id,
        "BR-O-05" | "BR-S-05" | "BR-Z-05" | "BR-E-05" | "BR-AE-05" | "BR-IC-05" | "BR-G-05"
    ) && let Some(tax_root) = normalize_line_tax_container(base_pointer)
    {
        return format!("{tax_root}/rate_percent");
    }

    // Document-level allowance/charge VAT rate rules.
    if matches!(
        rule_id,
        "BR-O-06"
            | "BR-O-07"
            | "BR-S-06"
            | "BR-S-07"
            | "BR-Z-06"
            | "BR-Z-07"
            | "BR-E-06"
            | "BR-E-07"
            | "BR-AE-06"
            | "BR-AE-07"
            | "BR-IC-06"
            | "BR-IC-07"
            | "BR-G-06"
            | "BR-G-07"
    ) && let Some(ac_root) =
        normalize_indexed_container(base_pointer, "/document_allowances_charges/")
    {
        return format!("{ac_root}/tax_rate_percent");
    }

    // Party electronic address scheme code (PEPPOL-EN16931-CL008 fires on cbc:EndpointID).
    if rule_id == "PEPPOL-EN16931-CL008"
        && matches!(
            base_pointer,
            "/seller/electronic_address" | "/buyer/electronic_address"
        )
    {
        return format!("{base_pointer}/scheme_id");
    }

    // VAT breakdown (BG-23) scoped rules (in CII, some rules fire on `CategoryCode` child).
    if let Some(tb_root) = normalize_indexed_container(base_pointer, "/tax_breakdown/") {
        match rule_id {
            "BR-48" | "BR-DE-14" | "DE-R-014" => return format!("{tb_root}/rate_percent"),
            "BR-S-08" | "BR-Z-08" | "BR-E-08" | "BR-AE-08" | "BR-IC-08" | "BR-G-08" | "BR-O-08"
            | "BR-DEC-19" => {
                return format!("{tb_root}/taxable_amount");
            }
            "BR-CO-17" | "BR-S-09" | "BR-Z-09" | "BR-E-09" | "BR-AE-09" | "BR-IC-09"
            | "BR-G-09" | "BR-O-09" | "BR-DEC-20" => {
                return format!("{tb_root}/tax_amount");
            }
            "BR-S-10" | "BR-Z-10" | "BR-E-10" | "BR-AE-10" | "BR-IC-10" | "BR-G-10" | "BR-O-10" => {
                return format!("{tb_root}/exemption_reason");
            }
            _ => {}
        }
    }

    // Allowance/charge reason, reason_code, base/percentage pairing rules.
    if let Some(ac_root) = normalize_allowance_charge_container(base_pointer) {
        match rule_id {
            "BR-33" | "BR-38" | "BR-42" | "BR-44" | "BR-CO-21" | "BR-CO-22" | "BR-CO-23"
            | "BR-CO-24" => return format!("{ac_root}/reason"),
            "BR-CL-19" | "BR-CL-20" => return format!("{ac_root}/reason_code"),
            "PEPPOL-EN16931-R040" | "BR-DEC-01" | "BR-DEC-05" | "BR-DEC-24" | "BR-DEC-27" => {
                return format!("{ac_root}/amount");
            }
            "PEPPOL-EN16931-R041" | "BR-DEC-02" | "BR-DEC-06" | "BR-DEC-25" | "BR-DEC-28" => {
                return format!("{ac_root}/base_amount");
            }
            "PEPPOL-EN16931-R042" => return format!("{ac_root}/percentage"),
            _ => {}
        }
    }

    // Invoice line scoped rules.
    if let Some(line_root) = normalize_indexed_container(base_pointer, "/lines/") {
        match rule_id {
            "BR-25" => return format!("{line_root}/item/name"),
            "BR-26" | "BR-27" => return format!("{line_root}/price/net_amount"),
            "PEPPOL-EN16931-R120" | "BR-DEC-23" => return format!("{line_root}/net_amount"),
            "PEPPOL-EN16931-R121" => return format!("{line_root}/price/base_quantity"),
            "PEPPOL-EN16931-R130" => return format!("{line_root}/price/base_quantity_unit_code"),
            _ => {}
        }
    }

    base_pointer.to_owned()
}

/// Extracts `/lines/{idx}/tax` if `ptr` points at a line tax container or one of its children.
fn normalize_line_tax_container(ptr: &str) -> Option<String> {
    let line_root = normalize_indexed_container(ptr, "/lines/")?;
    let tax_prefix = format!("{line_root}/tax");
    if ptr == tax_prefix || ptr.starts_with(&format!("{tax_prefix}/")) || ptr == line_root {
        Some(tax_prefix)
    } else {
        None
    }
}

/// Extracts `<prefix><idx>` (e.g., `/tax_breakdown/0` or `/lines/2`) from a pointer at or below it.
fn normalize_indexed_container<'a>(ptr: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = ptr.strip_prefix(prefix)?;
    let idx_end = rest.find('/').unwrap_or(rest.len());
    let idx_part = rest.get(..idx_end)?;
    if idx_part.is_empty() || !idx_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    ptr.get(..prefix.len() + idx_end)
}

/// Extracts `/document_allowances_charges/{i}` or `/lines/{i}/allowances_charges/{j}` from `ptr`.
fn normalize_allowance_charge_container(ptr: &str) -> Option<&str> {
    if let Some(doc_ac) = normalize_indexed_container(ptr, "/document_allowances_charges/") {
        return Some(doc_ac);
    }
    let line_root = normalize_indexed_container(ptr, "/lines/")?;
    let after_line = ptr.get(line_root.len()..)?;
    let ac_prefix = "/allowances_charges/";
    let rest = after_line.strip_prefix(ac_prefix)?;
    let idx_end = rest.find('/').unwrap_or(rest.len());
    let idx_part = rest.get(..idx_end)?;
    if idx_part.is_empty() || !idx_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    ptr.get(..line_root.len() + ac_prefix.len() + idx_end)
}

/// Returns a concise, actionable developer hint for common EN 16931, XRechnung, and Peppol rules.
#[must_use]
pub fn rule_hint(rule_id: &str) -> Option<&'static str> {
    match rule_id {
        "BR-02" => Some("Provide a non-empty invoice identifier in `id` (BT-1)."),
        "BR-06" => Some("Provide a non-empty legal name in `seller.name` (BT-27)."),
        "BR-07" => Some("Provide a non-empty legal name in `buyer.name` (BT-44)."),
        "BR-16" => Some("Add at least one line item to `lines` (BG-25)."),
        "BR-25" => Some("Provide a non-empty item name in `lines[*].item.name` (BT-153)."),
        "BR-27" => Some("Set `lines[*].price.net_amount` (BT-146) to a non-negative value (>= 0)."),
        "BR-29" => {
            Some("Ensure `billing_period.end_date` (BT-74) is on or after `start_date` (BT-73).")
        }
        "BR-33" | "BR-38" | "BR-42" | "BR-44" | "BR-CO-21" | "BR-CO-22" | "BR-CO-23"
        | "BR-CO-24" => {
            Some("Provide a textual `reason` or a valid `reason_code` on every allowance/charge.")
        }
        "BR-48" => {
            Some("Provide `rate_percent` (BT-119) on every non-Category-O `tax_breakdown` entry.")
        }
        "BR-49" => {
            Some("Specify `payment.means_code` (BT-81) whenever payment instructions are provided.")
        }
        "BR-50" | "BR-61" => Some(
            "Provide `payment.credit_transfer.iban` (BT-84) for credit transfer payment means (30 or 58).",
        ),
        "BR-53" => Some(
            "Provide `totals.tax_total_in_accounting_currency` (BT-111) and ensure `tax_currency_code` (BT-6) differs from `currency_code` (BT-5).",
        ),
        "BR-55" => {
            Some("Provide a non-empty `id` (BT-25) on every `preceding_invoices` reference.")
        }
        "BR-CO-09" => Some(
            "Prefix `vat_id` with a valid ISO 3166-1 alpha-2 country code (or `EL` for Greece).",
        ),
        "BR-CO-10" => Some(
            "Set `totals.line_net_total` (BT-106) equal to the sum of `lines[*].net_amount` (BT-131).",
        ),
        "BR-CO-11" => Some(
            "Set `totals.allowances_total` (BT-107) equal to the sum of document allowances (BT-92).",
        ),
        "BR-CO-12" => Some(
            "Set `totals.charges_total` (BT-108) equal to the sum of document charges (BT-99).",
        ),
        "BR-CO-13" => Some(
            "Set `totals.tax_exclusive_amount` (BT-109) = `line_net_total - allowances_total + charges_total`.",
        ),
        "BR-CO-14" => Some(
            "Set `totals.tax_total` (BT-110) equal to the sum of `tax_breakdown[*].tax_amount` (BT-117).",
        ),
        "BR-CO-15" => {
            Some("Set `totals.tax_inclusive_amount` (BT-112) = `tax_exclusive_amount + tax_total`.")
        }
        "BR-CO-16" => Some(
            "Set `totals.payable_amount` (BT-115) = `tax_inclusive_amount - prepaid_amount + rounding_amount`.",
        ),
        "BR-CO-17" => Some(
            "Set `tax_breakdown[*].tax_amount` (BT-117) = `round2(taxable_amount * rate_percent / 100)`.",
        ),
        "BR-CO-18" => Some("Add at least one VAT breakdown entry to `tax_breakdown` (BG-23)."),
        "BR-CO-19" => {
            Some("Provide `billing_period.start_date` (BT-73), `end_date` (BT-74), or both.")
        }
        "BR-CO-25" => Some(
            "Provide `due_date` (BT-9) or `payment.terms_description` (BT-20) when `totals.payable_amount > 0`.",
        ),
        "BR-CO-26" => Some(
            "Provide `seller.vat_id` (BT-31) or `seller.legal_registration_id` (BT-30) so the seller is identifiable.",
        ),
        "BR-CL-08" => {
            Some("Use a valid UNCL 4451 subject code in `notes[*].subject_code` (BT-21).")
        }
        "BR-CL-19" => Some("Use a UNTDID 5189 allowance reason code when `is_charge` is `false`."),
        "BR-CL-20" => Some("Use a UNTDID 7161 charge reason code when `is_charge` is `true`."),
        "BR-CL-23" => Some("Use a standard EN 16931 UNECE Rec 20/21 unit code in `unit_code`."),
        "BR-S-05" | "BR-S-06" | "BR-S-07" => {
            Some("Provide a strictly positive `rate_percent` (> 0) for standard-rated (`S`) items.")
        }
        "BR-S-10" | "BR-Z-10" => Some(
            "Omit `exemption_reason` and `exemption_reason_code` for VAT categories `S` and `Z`.",
        ),
        "BR-Z-05" | "BR-Z-06" | "BR-Z-07" | "BR-E-05" | "BR-E-06" | "BR-E-07" | "BR-AE-05"
        | "BR-AE-06" | "BR-AE-07" | "BR-IC-05" | "BR-IC-06" | "BR-IC-07" | "BR-G-05"
        | "BR-G-06" | "BR-G-07" => Some(
            "Set `rate_percent` to `\"0.00\"` (or `\"0\"`) for VAT categories `Z`, `E`, `AE`, `K`, and `G`.",
        ),
        "BR-E-10" | "BR-AE-10" | "BR-IC-10" | "BR-G-10" | "BR-O-10" => Some(
            "Provide `exemption_reason` (BT-120) or `exemption_reason_code` (BT-121) on this VAT breakdown.",
        ),
        "BR-AE-02" | "BR-AE-03" | "BR-AE-04" | "BR-IC-02" | "BR-IC-03" | "BR-IC-04" => Some(
            "Provide both `seller.vat_id` (BT-31) and `buyer.vat_id` (BT-48) for `AE` / `K` supplies.",
        ),
        "BR-O-02" | "BR-O-03" | "BR-O-04" => Some(
            "Omit `seller.vat_id` (BT-31) and `buyer.vat_id` (BT-48) on Category `O` invoices.",
        ),
        "BR-O-05" | "BR-O-06" | "BR-O-07" => Some(
            "Set `rate_percent` to `null` (omit VAT rate) for Category `O` (Not subject to VAT) items.",
        ),
        "BR-O-09" | "BR-Z-09" | "BR-E-09" | "BR-AE-09" | "BR-IC-09" | "BR-G-09" => Some(
            "Set `tax_breakdown[*].tax_amount` (BT-117) to `\"0.00\"` for 0% / out-of-scope VAT categories.",
        ),
        "BR-O-11" | "BR-O-12" | "BR-O-13" | "BR-O-14" => {
            Some("Do not mix Category `O` with other VAT categories on the same invoice.")
        }
        "BR-DE-1" | "DE-R-001" => Some(
            "Provide `payment` instructions (BG-16) with `means_code` (BT-81) for XRechnung / German domestic Peppol.",
        ),
        "BR-DE-2" | "DE-R-002" => Some(
            "Provide `seller.contact` (BG-6: name, phone, email) for XRechnung / German domestic Peppol.",
        ),
        "BR-DE-3" | "DE-R-003" => {
            Some("Provide `seller.address.city` (BT-37) for XRechnung / German domestic Peppol.")
        }
        "BR-DE-4" | "DE-R-004" => Some(
            "Provide `seller.address.postal_code` (BT-38) for XRechnung / German domestic Peppol.",
        ),
        "BR-DE-5" | "DE-R-005" => {
            Some("Provide `seller.contact.name` (BT-41) for XRechnung / German domestic Peppol.")
        }
        "BR-DE-6" | "DE-R-006" => {
            Some("Provide `seller.contact.phone` (BT-42) for XRechnung / German domestic Peppol.")
        }
        "BR-DE-7" | "DE-R-007" => {
            Some("Provide `seller.contact.email` (BT-43) for XRechnung / German domestic Peppol.")
        }
        "BR-DE-8" | "DE-R-008" => {
            Some("Provide `buyer.address.city` (BT-52) for XRechnung / German domestic Peppol.")
        }
        "BR-DE-9" | "DE-R-009" => Some(
            "Provide `buyer.address.postal_code` (BT-53) for XRechnung / German domestic Peppol.",
        ),
        "BR-DE-14" | "DE-R-014" => Some(
            "Provide `tax_breakdown[*].rate_percent` (BT-119) on every VAT breakdown in XRechnung and German domestic Peppol (e.g., `\"0.00\"` for Category `O`).",
        ),
        "BR-DE-15" | "DE-R-015" => Some(
            "Provide `buyer_reference` (BT-10, e.g., Leitweg-ID) for XRechnung / German domestic Peppol.",
        ),
        "BR-DE-16" | "DE-R-016" => {
            Some("Provide `seller.vat_id` (BT-31) or `seller.tax_registration_id` (BT-32).")
        }
        "BR-DE-17" | "DE-R-017" => Some(
            "Use a supported UNTDID 1001 invoice/credit note `type_code` (BT-3) for German domestic invoices.",
        ),
        "BR-DE-18" | "DE-R-018" => Some(
            "Format `#SKONTO#` lines in `payment.terms_description` (BT-20) per XRechnung syntax.",
        ),
        "BR-DE-19" | "DE-R-019" => Some(
            "Verify that `payment.credit_transfer.iban` (BT-84) is a valid IBAN for SEPA (code 58).",
        ),
        "BR-DE-23-a" | "DE-R-023-1" => Some(
            "Provide `payment.credit_transfer` (BG-17) with `iban` for credit transfer means (30 or 58).",
        ),
        "BR-DE-26" | "DE-R-026" => {
            Some("Include `preceding_invoices` (BG-3) on corrected invoices (`type_code = 384`).")
        }
        "BR-DE-27" | "DE-R-027" => {
            Some("Include at least three digits in `seller.contact.phone` (BT-42).")
        }
        "BR-DE-28" | "DE-R-028" => {
            Some("Provide a syntactically valid email address in `seller.contact.email` (BT-43).")
        }
        "PEPPOL-EN16931-CL008" => Some(
            "Use a valid Peppol EAS `scheme_id` (e.g., `9930`, `0204`, `0088`, `0002`, `9947`); `EM` is excluded from Peppol BIS 3.0.",
        ),
        "PEPPOL-EN16931-R003" => Some(
            "Provide `buyer_reference` (BT-10) or `purchase_order_reference` (BT-13) for Peppol BIS 3.0.",
        ),
        "PEPPOL-EN16931-R005" => {
            Some("Ensure `tax_currency_code` (BT-6) differs from `currency_code` (BT-5).")
        }
        "PEPPOL-EN16931-R010" => {
            Some("Provide `buyer.electronic_address` (BT-49) with a valid CEF EAS `scheme_id`.")
        }
        "PEPPOL-EN16931-R020" => {
            Some("Provide `seller.electronic_address` (BT-34) with a valid CEF EAS `scheme_id`.")
        }
        "PEPPOL-EN16931-R040" => Some(
            "Ensure allowance/charge `amount` equals `round2(base_amount * percentage / 100)`.",
        ),
        "PEPPOL-EN16931-R041" => {
            Some("Provide `base_amount` whenever `percentage` is supplied on an allowance/charge.")
        }
        "PEPPOL-EN16931-R042" => {
            Some("Provide `percentage` whenever `base_amount` is supplied on an allowance/charge.")
        }
        "PEPPOL-EN16931-R055" => Some(
            "Ensure `totals.tax_total` (BT-110) and `totals.tax_total_in_accounting_currency` (BT-111) have the same sign.",
        ),
        "PEPPOL-EN16931-R120" => Some(
            "Ensure `lines[*].net_amount` (BT-131) = `round2((quantity * price.net_amount) / base_quantity + charges - allowances)`.",
        ),
        "PEPPOL-EN16931-R121" => {
            Some("Set `lines[*].price.base_quantity` (BT-149) to a positive value (> 0).")
        }
        "PEPPOL-EN16931-R130" => Some(
            "Ensure `lines[*].price.base_quantity_unit_code` (BT-150) matches `lines[*].unit_code` (BT-130).",
        ),
        _ if rule_id.starts_with("BR-DEC-") => {
            Some("Monetary amounts must have at most 2 decimal places (EN 16931 BR-DEC-*).")
        }
        _ if rule_id.starts_with("cvc-") => {
            Some("Fix XML Schema structural or datatype violation reported by Xerces.")
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{NoopResolver, ResolvedLocation, SourceMap, XPathResolver, normalize_xpath};

    #[test]
    fn normalizes_all_four_kosit_xpath_dialects() {
        // 1. SchXslt XPath 3.0 EQName (used by EN 16931 & XRechnung)
        assert_eq!(
            normalize_xpath(
                "/Q{urn:oasis:names:specification:ubl:schema:xsd:Invoice-2}Invoice[1]/Q{urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2}InvoiceLine[2]/Q{urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2}LineExtensionAmount[1]"
            ),
            "/Invoice[1]/InvoiceLine[2]/LineExtensionAmount[1]"
        );

        // EQName with `http://` slashes inside namespace URI and trailing attribute step
        assert_eq!(
            normalize_xpath(
                "/Q{http://example.invalid/ns/v1}Invoice[1]/Q{http://example.invalid/ns/v1}InvoiceLine[3]/@Q{}unitCode"
            ),
            "/Invoice[1]/InvoiceLine[3]"
        );

        // 2. ISO Schematron namespace-uri() predicate dialect
        assert_eq!(
            normalize_xpath(
                "/*:CrossIndustryInvoice[namespace-uri()='urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100'][1]/*:SupplyChainTradeTransaction[namespace-uri()='urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100'][1]/*:IncludedSupplyChainTradeLineItem[namespace-uri()='urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100'][2]"
            ),
            "/CrossIndustryInvoice[1]/SupplyChainTradeTransaction[1]/IncludedSupplyChainTradeLineItem[2]"
        );

        // 3. Prefixed XPath with omitted [1]
        assert_eq!(
            normalize_xpath("/ubl:Invoice/cac:LegalMonetaryTotal/cbc:TaxInclusiveAmount"),
            "/Invoice[1]/LegalMonetaryTotal[1]/TaxInclusiveAmount[1]"
        );

        // 4. Factur-X schematron-get-full-path-3 (root without [1], children with [1])
        assert_eq!(
            normalize_xpath(
                "/rsm:CrossIndustryInvoice/rsm:SupplyChainTradeTransaction[1]/ram:IncludedSupplyChainTradeLineItem[1]/ram:SpecifiedLineTradeSettlement[1]/ram:ApplicableTradeTax[1]"
            ),
            "/CrossIndustryInvoice[1]/SupplyChainTradeTransaction[1]/IncludedSupplyChainTradeLineItem[1]/SpecifiedLineTradeSettlement[1]/ApplicableTradeTax[1]"
        );
    }

    #[test]
    fn resolves_document_overrides_scoped_overrides_exact_and_ancestor_fallback() {
        let mut map = SourceMap::new();
        map.insert("/Invoice[1]", "");
        map.insert(
            "/Invoice[1]/LegalMonetaryTotal[1]/PayableAmount[1]",
            "/totals/payable_amount",
        );
        map.insert(
            "/Invoice[1]/InvoiceLine[1]/Item[1]/ClassifiedTaxCategory[1]",
            "/lines/0/tax",
        );
        map.insert(
            "/Invoice[1]/InvoiceLine[3]/Item[1]/ClassifiedTaxCategory[1]",
            "/lines/2/tax",
        );
        map.insert(
            "/CrossIndustryInvoice[1]/SupplyChainTradeTransaction[1]/ApplicableHeaderTradeSettlement[1]/ApplicableTradeTax[2]",
            "/tax_breakdown/1",
        );
        map.insert(
            "/CrossIndustryInvoice[1]/SupplyChainTradeTransaction[1]/ApplicableHeaderTradeSettlement[1]/ApplicableTradeTax[2]/CategoryCode[1]",
            "/tax_breakdown/1/category_code",
        );

        // Document-level missing-field override
        let de15 = map.resolve("BR-DE-15", Some("/Q{urn:oasis:...}Invoice[1]"));
        assert_eq!(de15.json_pointer.as_deref(), Some("/buyer_reference"));
        assert!(de15.hint.is_some());

        // Document-level totals override (BR-CO-15 fires on root `/Invoice[1]`)
        let co15 = map.resolve("BR-CO-15", Some("/ubl:Invoice[1]"));
        assert_eq!(
            co15.json_pointer.as_deref(),
            Some("/totals/tax_inclusive_amount")
        );

        // Context-scoped override on line index 0 and line index 2
        let o05_line0 = map.resolve(
            "BR-O-05",
            Some("/Q{urn:a}Invoice[1]/Q{urn:b}InvoiceLine[1]/Q{urn:b}Item[1]/Q{urn:b}ClassifiedTaxCategory[1]"),
        );
        assert_eq!(
            o05_line0.json_pointer.as_deref(),
            Some("/lines/0/tax/rate_percent")
        );

        let o05_line2 = map.resolve(
            "BR-O-05",
            Some("/ubl:Invoice[1]/cac:InvoiceLine[3]/cac:Item[1]/cac:ClassifiedTaxCategory[1]"),
        );
        assert_eq!(
            o05_line2.json_pointer.as_deref(),
            Some("/lines/2/tax/rate_percent")
        );

        // Context-scoped CII rule firing on CategoryCode child -> normalizes back to /tax_breakdown/1/taxable_amount
        let s08 = map.resolve(
            "BR-S-08",
            Some("/rsm:CrossIndustryInvoice/rsm:SupplyChainTradeTransaction[1]/ram:ApplicableHeaderTradeSettlement[1]/ram:ApplicableTradeTax[2]/ram:CategoryCode[1]"),
        );
        assert_eq!(
            s08.json_pointer.as_deref(),
            Some("/tax_breakdown/1/taxable_amount")
        );

        // Context-scoped BR-DE-14 on BG-23 index 1
        let de14 = map.resolve(
            "BR-DE-14",
            Some("/rsm:CrossIndustryInvoice/rsm:SupplyChainTradeTransaction[1]/ram:ApplicableHeaderTradeSettlement[1]/ram:ApplicableTradeTax[2]"),
        );
        assert_eq!(
            de14.json_pointer.as_deref(),
            Some("/tax_breakdown/1/rate_percent")
        );

        // Exact normalized XPath match for unknown rule
        let exact = map.resolve(
            "CUSTOM-RULE",
            Some("/ubl:Invoice/cac:LegalMonetaryTotal/cbc:PayableAmount"),
        );
        assert_eq!(
            exact.json_pointer.as_deref(),
            Some("/totals/payable_amount")
        );
        assert_eq!(exact.hint, None);

        // Longest ancestor prefix fallback
        let ancestor = map.resolve(
            "CUSTOM-RULE",
            Some("/ubl:Invoice[1]/cac:InvoiceLine[3]/cac:Item[1]/cac:ClassifiedTaxCategory[1]/cac:TaxScheme[1]/cbc:ID[1]"),
        );
        assert_eq!(ancestor.json_pointer.as_deref(), Some("/lines/2/tax"));

        // NoopResolver always returns empty
        assert_eq!(
            NoopResolver.resolve("BR-CO-15", Some("/Invoice[1]")),
            ResolvedLocation::default()
        );
    }

    #[test]
    fn resolves_peppol_cl008_and_german_peppol_de_r_rules_from_iso_schematron_xpaths() {
        let mut map = SourceMap::new();
        map.insert(
            "/Invoice[1]/AccountingSupplierParty[1]/Party[1]/EndpointID[1]",
            "/seller/electronic_address",
        );
        map.insert(
            "/Invoice[1]/AccountingCustomerParty[1]/Party[1]/EndpointID[1]",
            "/buyer/electronic_address",
        );
        map.insert("/Invoice[1]/TaxTotal[1]/TaxSubtotal[1]", "/tax_breakdown/0");

        let seller_cl008 = map.resolve(
            "PEPPOL-EN16931-CL008",
            Some("/*:Invoice[namespace-uri()='urn:oasis:names:specification:ubl:schema:xsd:Invoice-2'][1]/*:AccountingSupplierParty[namespace-uri()='urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2'][1]/*:Party[namespace-uri()='urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2'][1]/*:EndpointID[namespace-uri()='urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2'][1]"),
        );
        assert_eq!(
            seller_cl008.json_pointer.as_deref(),
            Some("/seller/electronic_address/scheme_id")
        );
        assert!(seller_cl008.hint.is_some());

        let buyer_cl008 = map.resolve(
            "PEPPOL-EN16931-CL008",
            Some("/*:Invoice[namespace-uri()='urn:oasis:names:specification:ubl:schema:xsd:Invoice-2'][1]/*:AccountingCustomerParty[namespace-uri()='urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2'][1]/*:Party[namespace-uri()='urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2'][1]/*:EndpointID[namespace-uri()='urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2'][1]"),
        );
        assert_eq!(
            buyer_cl008.json_pointer.as_deref(),
            Some("/buyer/electronic_address/scheme_id")
        );
        assert!(buyer_cl008.hint.is_some());

        let de_r_014 = map.resolve(
            "DE-R-014",
            Some("/*:Invoice[namespace-uri()='urn:oasis:names:specification:ubl:schema:xsd:Invoice-2'][1]/*:TaxTotal[namespace-uri()='urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2'][1]/*:TaxSubtotal[namespace-uri()='urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2'][1]"),
        );
        assert_eq!(
            de_r_014.json_pointer.as_deref(),
            Some("/tax_breakdown/0/rate_percent")
        );
        assert!(de_r_014.hint.is_some());

        let de_r_015 = map.resolve("DE-R-015", Some("/*:Invoice[1]"));
        assert_eq!(de_r_015.json_pointer.as_deref(), Some("/buyer_reference"));
        assert!(de_r_015.hint.is_some());

        let de_r_002 = map.resolve(
            "DE-R-002",
            Some("/*:Invoice[1]/*:AccountingSupplierParty[1]"),
        );
        assert_eq!(de_r_002.json_pointer.as_deref(), Some("/seller/contact"));
        assert!(de_r_002.hint.is_some());
    }
}
