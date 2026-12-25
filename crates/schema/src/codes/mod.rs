//! Typed EN 16931 code lists anchored to the pinned CEN EN 16931 `1.3.16` ruleset.
//!
//! Compact, stable EN 16931 code lists are validated via `binary_search` against sorted
//! static tables extracted directly from the pinned Schematron artefacts (`BR-CL-*`).
//! [`UnitCode`] (`BR-CL-23`, 2,162 UNECE Rec 20/21 codes) enforces the canonical format
//! `^[A-Z0-9]{2,3}$` on parse and exposes [`UnitCode::is_standard_en16931_unit`] for
//! membership checks against the pinned table.

mod tables;

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::decimal::Rate;
use crate::error::SchemaError;

/// Performs an O(log n) lookup in a sorted static code table without panicking or indexing.
fn lookup_static(table: &'static [&'static str], value: &str) -> Option<&'static str> {
    table
        .binary_search(&value)
        .ok()
        .and_then(|idx| table.get(idx).copied())
}

/// EN 16931 Document Type Code (`BT-3`, UNTDID 1001).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum DocumentTypeCode {
    /// `380` — Commercial invoice.
    #[serde(rename = "380")]
    CommercialInvoice,
    /// `381` — Credit note.
    #[serde(rename = "381")]
    CreditNote,
    /// `384` — Corrected invoice.
    #[serde(rename = "384")]
    CorrectedInvoice,
    /// `389` — Self-billed invoice.
    #[serde(rename = "389")]
    SelfBilledInvoice,
}

impl DocumentTypeCode {
    /// Returns the canonical UNTDID 1001 code string (`"380"`, `"381"`, `"384"`, `"389"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CommercialInvoice => "380",
            Self::CreditNote => "381",
            Self::CorrectedInvoice => "384",
            Self::SelfBilledInvoice => "389",
        }
    }

    /// Returns `true` when this document type maps to OASIS UBL 2.1 `CreditNote` (`381`).
    #[must_use]
    pub const fn is_credit_note(self) -> bool {
        matches!(self, Self::CreditNote)
    }
}

impl fmt::Display for DocumentTypeCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DocumentTypeCode {
    type Err = SchemaError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "380" => Ok(Self::CommercialInvoice),
            "381" => Ok(Self::CreditNote),
            "384" => Ok(Self::CorrectedInvoice),
            "389" => Ok(Self::SelfBilledInvoice),
            other => Err(SchemaError::InvalidCode {
                code_list: "UNTDID 1001 (BT-3)",
                value: other.to_owned(),
            }),
        }
    }
}

/// EN 16931 VAT Category Code (`BT-118`, `BT-151`, `BT-95`, `BT-102`, UNCL 5305).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum VatCategoryCode {
    /// `S` — Standard rate (requires a strictly positive VAT rate; forbids exemption reason).
    #[serde(rename = "S")]
    StandardRate,
    /// `Z` — Zero rated goods (requires rate `0`; forbids exemption reason).
    #[serde(rename = "Z")]
    ZeroRated,
    /// `E` — Exempt from tax (requires rate `0` per `BR-E-05`/`06`/`07` and `BR-48`; requires exemption reason).
    #[serde(rename = "E")]
    Exempt,
    /// `AE` — VAT Reverse Charge (requires rate `0`; requires exemption reason and both VAT IDs).
    #[serde(rename = "AE")]
    ReverseCharge,
    /// `K` — VAT exempt for EEA intra-community supply of goods and services (requires rate `0`; requires exemption reason and both VAT IDs).
    #[serde(rename = "K")]
    IntraCommunitySupply,
    /// `G` — Free export item, tax not charged (requires rate `0`; requires exemption reason).
    #[serde(rename = "G")]
    ExportOutsideEu,
    /// `O` — Services outside scope of tax / Not subject to VAT (forbids rate; requires exemption reason).
    #[serde(rename = "O")]
    NotSubjectToVat,
}

impl VatCategoryCode {
    /// Returns the canonical UNCL 5305 code string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StandardRate => "S",
            Self::ZeroRated => "Z",
            Self::Exempt => "E",
            Self::ReverseCharge => "AE",
            Self::IntraCommunitySupply => "K",
            Self::ExportOutsideEu => "G",
            Self::NotSubjectToVat => "O",
        }
    }

    /// Returns `true` if a VAT rate MUST NOT be present at the line or document
    /// allowance/charge level (`BT-152`, `BT-96`, `BT-103` for Category `O`, per
    /// `BR-O-05`/`BR-O-06`/`BR-O-07`).
    ///
    /// Note: at the VAT breakdown (`BG-23`, `BT-119`) level, EN 16931 `BR-48` makes `BT-119`
    /// optional for Category `O` while XRechnung `BR-DE-14` requires `0`. Use
    /// [`Self::is_breakdown_rate_allowed`] for `BG-23` checks.
    #[must_use]
    pub const fn forbids_rate(self) -> bool {
        matches!(self, Self::NotSubjectToVat)
    }

    /// Returns `true` if a strictly positive VAT rate (`> 0`) is required (`S`, per `BR-S-05`/`06`/`07`).
    #[must_use]
    pub const fn requires_positive_rate(self) -> bool {
        matches!(self, Self::StandardRate)
    }

    /// Returns `true` if an explicit VAT rate equal to `0` is required (`Z`, `E`, `AE`, `K`, `G`).
    #[must_use]
    pub const fn requires_zero_rate(self) -> bool {
        matches!(
            self,
            Self::ZeroRated
                | Self::Exempt
                | Self::ReverseCharge
                | Self::IntraCommunitySupply
                | Self::ExportOutsideEu
        )
    }

    /// Returns `true` if `rate` satisfies EN 16931 line / document allowance / document charge
    /// VAT rate semantics (`BT-152`, `BT-96`, `BT-103`):
    /// - `S`: `Some(r)` where `r > 0` (`BR-S-05`/`06`/`07`)
    /// - `Z`, `E`, `AE`, `K`, `G`: `Some(r)` where `r == 0` (`BR-Z/E/AE/IC/G-05..07`)
    /// - `O`: `None` (`BR-O-05`/`06`/`07`)
    ///
    /// For `BG-23` VAT breakdown entries (`BT-119`), use [`Self::is_breakdown_rate_allowed`].
    #[must_use]
    pub const fn is_rate_allowed(self, rate: Option<Rate>) -> bool {
        match self {
            Self::StandardRate => matches!(rate, Some(r) if r.is_positive()),
            Self::ZeroRated
            | Self::Exempt
            | Self::ReverseCharge
            | Self::IntraCommunitySupply
            | Self::ExportOutsideEu => matches!(rate, Some(r) if r.is_zero()),
            Self::NotSubjectToVat => rate.is_none(),
        }
    }

    /// Returns `true` if `rate` satisfies VAT breakdown (`BG-23`, `BT-119`) rate semantics:
    /// - `S`: `Some(r)` where `r > 0`
    /// - `Z`, `E`, `AE`, `K`, `G`: `Some(r)` where `r == 0` (`BR-48`)
    /// - `O`:
    ///   - When `require_rate_for_not_subject == false` (EN 16931 / Factur-X / Peppol `BR-48`):
    ///     `None` or `Some(0)`
    ///   - When `require_rate_for_not_subject == true` (XRechnung `BR-DE-14`):
    ///     `Some(0)` required
    #[must_use]
    pub const fn is_breakdown_rate_allowed(
        self,
        rate: Option<Rate>,
        require_rate_for_not_subject: bool,
    ) -> bool {
        match self {
            Self::NotSubjectToVat => {
                if require_rate_for_not_subject {
                    matches!(rate, Some(r) if r.is_zero())
                } else {
                    match rate {
                        None => true,
                        Some(r) => r.is_zero(),
                    }
                }
            }
            _ => self.is_rate_allowed(rate),
        }
    }

    /// Returns `true` if `BG-23` MUST provide an exemption reason text (`BT-120`) or code (`BT-121`).
    #[must_use]
    pub const fn requires_exemption_reason(self) -> bool {
        matches!(
            self,
            Self::Exempt
                | Self::ReverseCharge
                | Self::IntraCommunitySupply
                | Self::ExportOutsideEu
                | Self::NotSubjectToVat
        )
    }

    /// Returns `true` if `BG-23` MUST NOT provide an exemption reason (`S`, `Z`).
    #[must_use]
    pub const fn forbids_exemption_reason(self) -> bool {
        matches!(self, Self::StandardRate | Self::ZeroRated)
    }
}

impl fmt::Display for VatCategoryCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for VatCategoryCode {
    type Err = SchemaError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "S" => Ok(Self::StandardRate),
            "Z" => Ok(Self::ZeroRated),
            "E" => Ok(Self::Exempt),
            "AE" => Ok(Self::ReverseCharge),
            "K" => Ok(Self::IntraCommunitySupply),
            "G" => Ok(Self::ExportOutsideEu),
            "O" => Ok(Self::NotSubjectToVat),
            other => Err(SchemaError::InvalidCode {
                code_list: "UNCL 5305 (BR-CL-18)",
                value: other.to_owned(),
            }),
        }
    }
}

/// Macro generating copyable, zero-allocation static-table-backed EN 16931 code newtypes.
macro_rules! define_static_code {
    (
        $(#[$meta:meta])*
        pub struct $name:ident {
            table: $table:path,
            code_list: $code_list:literal,
            schema_name: $schema_name:literal,
            pattern: $pattern:literal,
            description: $description:literal,
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(&'static str);

        impl $name {
            /// Parses and validates a code against the pinned EN 16931 code list.
            pub fn new(code: &str) -> Result<Self, SchemaError> {
                lookup_static($table, code)
                    .map(Self)
                    .ok_or_else(|| SchemaError::InvalidCode {
                        code_list: $code_list,
                        value: code.to_owned(),
                    })
            }

            /// Returns the canonical code string slice.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                self.0
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.0)
            }
        }

        impl FromStr for $name {
            type Err = SchemaError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::new(s)
            }
        }

        impl TryFrom<&str> for $name {
            type Error = SchemaError;

            fn try_from(value: &str) -> Result<Self, Self::Error> {
                Self::new(value)
            }
        }

        impl TryFrom<String> for $name {
            type Error = SchemaError;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::new(&value)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct CodeVisitor;

                impl Visitor<'_> for CodeVisitor {
                    type Value = $name;

                    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                        formatter.write_str(concat!("a valid ", $code_list, " code string"))
                    }

                    fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                        $name::new(v).map_err(E::custom)
                    }
                }

                deserializer.deserialize_str(CodeVisitor)
            }
        }

        impl JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                Cow::Borrowed($schema_name)
            }

            fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
                json_schema!({
                    "type": "string",
                    "pattern": $pattern,
                    "description": $description
                })
            }
        }
    };
}

define_static_code! {
    /// ISO 4217 alpha-3 currency code (`BT-5`, `BT-6`), validated against pinned EN 16931 `BR-CL-04`.
    pub struct CurrencyCode {
        table: tables::ISO_4217_CURRENCIES,
        code_list: "ISO 4217 (BR-CL-04)",
        schema_name: "CurrencyCode",
        pattern: "^[A-Z]{3}$",
        description: "ISO 4217 alpha-3 currency code (EN 16931 BT-5 / BT-6, BR-CL-04).",
    }
}

impl CurrencyCode {
    /// Euro (`EUR`).
    pub const EUR: Self = Self("EUR");
    /// Romanian Leu (`RON`).
    pub const RON: Self = Self("RON");
    /// Polish Zloty (`PLN`).
    pub const PLN: Self = Self("PLN");
    /// Swedish Krona (`SEK`).
    pub const SEK: Self = Self("SEK");
    /// Danish Krone (`DKK`).
    pub const DKK: Self = Self("DKK");
    /// Czech Koruna (`CZK`).
    pub const CZK: Self = Self("CZK");
    /// Hungarian Forint (`HUF`).
    pub const HUF: Self = Self("HUF");
    /// Swiss Franc (`CHF`).
    pub const CHF: Self = Self("CHF");
    /// Pound Sterling (`GBP`).
    pub const GBP: Self = Self("GBP");
    /// US Dollar (`USD`).
    pub const USD: Self = Self("USD");
}

define_static_code! {
    /// ISO 3166-1 alpha-2 country code (`BT-40`, `BT-55`, `BT-80`), validated against pinned EN 16931 `BR-CL-14`.
    pub struct CountryCode {
        table: tables::ISO_3166_COUNTRIES,
        code_list: "ISO 3166-1 alpha-2 (BR-CL-14)",
        schema_name: "CountryCode",
        pattern: "^[A-Z0-9]{2}$",
        description: "ISO 3166-1 alpha-2 country code including EN 16931 extensions 1A and XI (BT-40 / BT-55 / BT-80, BR-CL-14).",
    }
}

impl CountryCode {
    /// Germany (`DE`).
    pub const DE: Self = Self("DE");
    /// France (`FR`).
    pub const FR: Self = Self("FR");
    /// Belgium (`BE`).
    pub const BE: Self = Self("BE");
    /// Romania (`RO`).
    pub const RO: Self = Self("RO");
    /// Netherlands (`NL`).
    pub const NL: Self = Self("NL");
    /// Spain (`ES`).
    pub const ES: Self = Self("ES");
    /// Slovakia (`SK`).
    pub const SK: Self = Self("SK");
    /// Greece (`GR`).
    pub const GR: Self = Self("GR");
    /// Italy (`IT`).
    pub const IT: Self = Self("IT");
    /// Austria (`AT`).
    pub const AT: Self = Self("AT");
    /// Poland (`PL`).
    pub const PL: Self = Self("PL");

    /// Returns `true` if `prefix` is a valid EN 16931 VAT identifier 2-character country prefix (`BR-CO-09`).
    ///
    /// Accepts every code in `BR-CL-14` plus `"EL"` (Greece VAT prefix).
    #[must_use]
    pub fn is_valid_vat_prefix(prefix: &str) -> bool {
        prefix == "EL" || lookup_static(tables::ISO_3166_COUNTRIES, prefix).is_some()
    }
}

define_static_code! {
    /// CEF Electronic Address Scheme (EAS) code (`BT-34-1`, `BT-49-1`), validated against pinned `BR-CL-25`.
    pub struct ElectronicAddressScheme {
        table: tables::CEF_EAS_SCHEMES,
        code_list: "CEF EAS (BR-CL-25)",
        schema_name: "ElectronicAddressScheme",
        pattern: "^([A-Z]{2}|[0-9]{4})$",
        description: "CEF Electronic Address Scheme identifier (EN 16931 BT-34-1 / BT-49-1, BR-CL-25).",
    }
}

impl ElectronicAddressScheme {
    /// Electronic mail (`EM`).
    pub const EM: Self = Self("EM");
    /// German Leitweg-ID (`0204`).
    pub const LEITWEG_ID: Self = Self("0204");
    /// GS1 Global Location Number (`0088`).
    pub const GLN: Self = Self("0088");
    /// German VAT registration number (`9930`).
    pub const DE_VAT: Self = Self("9930");
    /// French SIREN (`0002`).
    pub const FR_SIREN: Self = Self("0002");
    /// Belgian Crossroads Bank for Enterprises (`0208`).
    pub const BE_CBE: Self = Self("0208");
    /// Romanian CIF (`9947`).
    pub const RO_CIF: Self = Self("9947");

    /// Returns `true` if this EAS code belongs to the pinned OpenPeppol BIS Billing `3.0.21`
    /// EAS subset (`PEPPOL-EN16931-CL008`, which excludes non-Peppol CEF codes such as `EM`).
    #[must_use]
    pub fn is_peppol_eas(self) -> bool {
        tables::PEPPOL_EAS_SCHEMES.binary_search(&self.0).is_ok()
    }
}

define_static_code! {
    /// ISO 6523 ICD identifier scheme code (`BT-30-1`, `BT-47-1`, `BT-157-1`), validated against pinned `BR-CL-10`/`11`/`21`.
    pub struct IdentifierScheme {
        table: tables::ISO_6523_ICD_SCHEMES,
        code_list: "ISO 6523 ICD (BR-CL-10/11/21)",
        schema_name: "IdentifierScheme",
        pattern: "^[0-9]{4}$",
        description: "ISO 6523 ICD identifier scheme code (EN 16931 BT-30-1 / BT-47-1 / BT-157-1, BR-CL-10 / BR-CL-11 / BR-CL-21).",
    }
}

impl IdentifierScheme {
    /// French SIREN (`0002`).
    pub const FR_SIREN: Self = Self("0002");
    /// GS1 Global Location Number (`0088`).
    pub const GLN: Self = Self("0088");
    /// GS1 Global Trade Item Number / GTIN (`0160`).
    pub const GTIN: Self = Self("0160");
    /// Legal Entity Identifier / LEI (`0199`).
    pub const LEI: Self = Self("0199");
}

define_static_code! {
    /// UNTDID 4461 payment means code (`BT-81`), validated against pinned EN 16931 `BR-CL-16`.
    pub struct PaymentMeansCode {
        table: tables::UNTDID_4461_PAYMENT_MEANS,
        code_list: "UNTDID 4461 (BR-CL-16)",
        schema_name: "PaymentMeansCode",
        pattern: "^([0-9]{1,2}|ZZZ)$",
        description: "UNTDID 4461 payment means type code (EN 16931 BT-81, BR-CL-16).",
    }
}

impl PaymentMeansCode {
    /// In cash (`10`).
    pub const CASH: Self = Self("10");
    /// Credit transfer (`30`).
    pub const CREDIT_TRANSFER: Self = Self("30");
    /// Bank card (`48`).
    pub const BANK_CARD: Self = Self("48");
    /// SEPA credit transfer (`58`).
    pub const SEPA_CREDIT_TRANSFER: Self = Self("58");
    /// SEPA direct debit (`59`).
    pub const SEPA_DIRECT_DEBIT: Self = Self("59");
    /// Clearing between partners / standing agreement (`97`).
    pub const STANDING_AGREEMENT: Self = Self("97");

    /// Returns `true` for credit transfer codes (`30` or `58`).
    #[must_use]
    pub fn is_credit_transfer(self) -> bool {
        self == Self::CREDIT_TRANSFER || self == Self::SEPA_CREDIT_TRANSFER
    }

    /// Returns `true` for SEPA credit transfer (`58`).
    #[must_use]
    pub fn is_sepa_credit_transfer(self) -> bool {
        self == Self::SEPA_CREDIT_TRANSFER
    }
}

define_static_code! {
    /// CEF VATEX VAT exemption reason code (`BT-121`), validated against pinned EN 16931 `BR-CL-22`.
    pub struct VatExemptionReasonCode {
        table: tables::CEF_VATEX_EXEMPTION_CODES,
        code_list: "CEF VATEX (BR-CL-22)",
        schema_name: "VatExemptionReasonCode",
        pattern: "^VATEX-[A-Z0-9-]+$",
        description: "CEF VATEX VAT exemption reason code (EN 16931 BT-121, BR-CL-22).",
    }
}

impl VatExemptionReasonCode {
    /// Reverse charge (`VATEX-EU-AE`).
    pub const VATEX_EU_AE: Self = Self("VATEX-EU-AE");
    /// Intra-community supply (`VATEX-EU-IC`).
    pub const VATEX_EU_IC: Self = Self("VATEX-EU-IC");
    /// Export outside the EU (`VATEX-EU-G`).
    pub const VATEX_EU_G: Self = Self("VATEX-EU-G");
    /// Not subject to VAT (`VATEX-EU-O`).
    pub const VATEX_EU_O: Self = Self("VATEX-EU-O");
    /// Exempt based on article 132 of Council Directive 2006/112/EC (`VATEX-EU-132`).
    pub const VATEX_EU_132: Self = Self("VATEX-EU-132");
}

/// EN 16931 Allowance or Charge Reason Code (`BT-98`/`BT-140` UNTDID 5189; `BT-105`/`BT-145` UNTDID 7161).
///
/// Accepts codes belonging to either UNTDID 5189 (`BR-CL-19`, allowances) or UNTDID 7161
/// (`BR-CL-20`, charges). Downstream Tier-1 validation verifies alignment with `is_charge`
/// via [`Self::is_allowance_code`] and [`Self::is_charge_code`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AllowanceChargeReasonCode(&'static str);

impl AllowanceChargeReasonCode {
    /// Allowance reason `95` — Discount (UNTDID 5189).
    pub const DISCOUNT: Self = Self("95");
    /// Allowance reason `100` — Special rebate (UNTDID 5189).
    pub const SPECIAL_REBATE: Self = Self("100");
    /// Charge reason `FC` — Freight service (UNTDID 7161).
    pub const FREIGHT_SERVICE: Self = Self("FC");
    /// Charge reason `DL` — Delivery (UNTDID 7161).
    pub const DELIVERY: Self = Self("DL");
    /// Charge reason `ADK` — Commercial hardware / general handling (`PACK` is `PC` / `ABL`, see `BR-CL-20`).
    pub const PACKAGING: Self = Self("ABL");

    /// Parses and validates a code against UNTDID 5189 (`BR-CL-19`) or UNTDID 7161 (`BR-CL-20`).
    pub fn new(code: &str) -> Result<Self, SchemaError> {
        lookup_static(tables::UNTDID_5189_ALLOWANCE_REASONS, code)
            .or_else(|| lookup_static(tables::UNTDID_7161_CHARGE_REASONS, code))
            .map(Self)
            .ok_or_else(|| SchemaError::InvalidCode {
                code_list: "UNTDID 5189 / 7161 (BR-CL-19/20)",
                value: code.to_owned(),
            })
    }

    /// Returns the canonical code string slice.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }

    /// Returns `true` if this code is a valid UNTDID 5189 allowance reason code (`BR-CL-19`).
    #[must_use]
    pub fn is_allowance_code(self) -> bool {
        lookup_static(tables::UNTDID_5189_ALLOWANCE_REASONS, self.0).is_some()
    }

    /// Returns `true` if this code is a valid UNTDID 7161 charge reason code (`BR-CL-20`).
    #[must_use]
    pub fn is_charge_code(self) -> bool {
        lookup_static(tables::UNTDID_7161_CHARGE_REASONS, self.0).is_some()
    }
}

impl AsRef<str> for AllowanceChargeReasonCode {
    fn as_ref(&self) -> &str {
        self.0
    }
}

impl fmt::Display for AllowanceChargeReasonCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl FromStr for AllowanceChargeReasonCode {
    type Err = SchemaError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl TryFrom<&str> for AllowanceChargeReasonCode {
    type Error = SchemaError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl TryFrom<String> for AllowanceChargeReasonCode {
    type Error = SchemaError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(&value)
    }
}

impl Serialize for AllowanceChargeReasonCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

impl<'de> Deserialize<'de> for AllowanceChargeReasonCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ReasonCodeVisitor;

        impl Visitor<'_> for ReasonCodeVisitor {
            type Value = AllowanceChargeReasonCode;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(
                    "a valid UNTDID 5189 (allowance) or UNTDID 7161 (charge) reason code",
                )
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                AllowanceChargeReasonCode::new(v).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(ReasonCodeVisitor)
    }
}

impl JsonSchema for AllowanceChargeReasonCode {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("AllowanceChargeReasonCode")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^([0-9]{2,3}|[A-Z]{2,3})$",
            "description": "Allowance reason code (UNTDID 5189, BT-98 / BT-140) or charge reason code (UNTDID 7161, BT-105 / BT-145)."
        })
    }
}

/// UNECE Recommendation 20 / 21 unit of measure code (`BT-130`, `BT-150`).
///
/// Enforces the canonical UNECE code format (`^[A-Z0-9]{2,3}$`) on deserialization so newly
/// introduced UNECE unit codes are not hard-blocked, and exposes [`Self::is_standard_en16931_unit`]
/// for membership lookup against the 2,162 codes pinned in EN 16931 `1.3.16` `BR-CL-23`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnitCode(Cow<'static, str>);

impl UnitCode {
    /// One / unit (`C62`).
    pub const C62: Self = Self(Cow::Borrowed("C62"));
    /// Piece (`H87`).
    pub const H87: Self = Self(Cow::Borrowed("H87"));
    /// Each (`EA`).
    pub const EA: Self = Self(Cow::Borrowed("EA"));
    /// Hour (`HUR`).
    pub const HUR: Self = Self(Cow::Borrowed("HUR"));
    /// Day (`DAY`).
    pub const DAY: Self = Self(Cow::Borrowed("DAY"));
    /// Month (`MON`).
    pub const MON: Self = Self(Cow::Borrowed("MON"));
    /// Kilogram (`KGM`).
    pub const KGM: Self = Self(Cow::Borrowed("KGM"));
    /// Litre (`LTR`).
    pub const LTR: Self = Self(Cow::Borrowed("LTR"));
    /// Piece (Rec 21 `XPP`).
    pub const XPP: Self = Self(Cow::Borrowed("XPP"));

    /// Validates that `code` conforms to UNECE Rec 20/21 format (`^[A-Z0-9]{2,3}$`).
    ///
    /// Standard EN 16931 `BR-CL-23` codes are stored zero-allocation as borrowed static slices.
    pub fn new(code: &str) -> Result<Self, SchemaError> {
        let valid_format = matches!(code.len(), 2 | 3)
            && code
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());

        if !valid_format {
            return Err(SchemaError::InvalidCode {
                code_list: "UNECE Rec 20/21 (BT-130/BT-150)",
                value: code.to_owned(),
            });
        }

        match lookup_static(tables::UNECE_REC20_21_UNITS, code) {
            Some(static_code) => Ok(Self(Cow::Borrowed(static_code))),
            None => Ok(Self(Cow::Owned(code.to_owned()))),
        }
    }

    /// Returns the unit code string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_ref()
    }

    /// Returns `true` if this unit code is present in the pinned EN 16931 `1.3.16` `BR-CL-23` list.
    #[must_use]
    pub fn is_standard_en16931_unit(&self) -> bool {
        lookup_static(tables::UNECE_REC20_21_UNITS, self.as_str()).is_some()
    }
}

impl AsRef<str> for UnitCode {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for UnitCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for UnitCode {
    type Err = SchemaError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl TryFrom<&str> for UnitCode {
    type Error = SchemaError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl TryFrom<String> for UnitCode {
    type Error = SchemaError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(&value)
    }
}

impl Serialize for UnitCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for UnitCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct UnitCodeVisitor;

        impl Visitor<'_> for UnitCodeVisitor {
            type Value = UnitCode;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a UNECE Rec 20/21 unit code string matching ^[A-Z0-9]{2,3}$")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                UnitCode::new(v).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(UnitCodeVisitor)
    }
}

impl JsonSchema for UnitCode {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("UnitCode")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^[A-Z0-9]{2,3}$",
            "description": "UNECE Rec 20 / Rec 21 unit of measure code (EN 16931 BT-130 / BT-150, BR-CL-23)."
        })
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::{
        AllowanceChargeReasonCode, CountryCode, CurrencyCode, DocumentTypeCode,
        ElectronicAddressScheme, IdentifierScheme, PaymentMeansCode, UnitCode, VatCategoryCode,
        VatExemptionReasonCode, tables,
    };
    use crate::decimal::Rate;

    fn assert_strictly_sorted_unique(name: &str, slice: &[&str]) {
        assert!(!slice.is_empty(), "{name} must not be empty");
        for pair in slice.windows(2) {
            assert!(
                pair[0] < pair[1],
                "{name} is not strictly sorted / unique at `{}` >= `{}`",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn all_pinned_code_tables_are_strictly_sorted_with_zero_duplicates() {
        assert_strictly_sorted_unique("ISO_4217_CURRENCIES", tables::ISO_4217_CURRENCIES);
        assert_strictly_sorted_unique("ISO_3166_COUNTRIES", tables::ISO_3166_COUNTRIES);
        assert_strictly_sorted_unique("ISO_6523_ICD_SCHEMES", tables::ISO_6523_ICD_SCHEMES);
        assert_strictly_sorted_unique(
            "UNTDID_4461_PAYMENT_MEANS",
            tables::UNTDID_4461_PAYMENT_MEANS,
        );
        assert_strictly_sorted_unique(
            "UNTDID_5189_ALLOWANCE_REASONS",
            tables::UNTDID_5189_ALLOWANCE_REASONS,
        );
        assert_strictly_sorted_unique(
            "UNTDID_7161_CHARGE_REASONS",
            tables::UNTDID_7161_CHARGE_REASONS,
        );
        assert_strictly_sorted_unique(
            "CEF_VATEX_EXEMPTION_CODES",
            tables::CEF_VATEX_EXEMPTION_CODES,
        );
        assert_strictly_sorted_unique("CEF_EAS_SCHEMES", tables::CEF_EAS_SCHEMES);
        assert_strictly_sorted_unique("PEPPOL_EAS_SCHEMES", tables::PEPPOL_EAS_SCHEMES);
        assert_strictly_sorted_unique("UNECE_REC20_21_UNITS", tables::UNECE_REC20_21_UNITS);
    }

    #[test]
    fn every_pinned_unit_code_passes_format_validator_and_membership_check() {
        for &code in tables::UNECE_REC20_21_UNITS {
            let parsed = UnitCode::from_str(code).unwrap_or_else(|e| {
                panic!("pinned unit code `{code}` failed UnitCode::from_str: {e}")
            });
            assert_eq!(parsed.as_str(), code);
            assert!(
                parsed.is_standard_en16931_unit(),
                "pinned unit code `{code}` must report is_standard_en16931_unit() == true"
            );
        }

        // Format-valid code outside BR-CL-23 is accepted by parser but reports non-standard.
        let custom = UnitCode::from_str("ZZZ").expect("format-valid 3-char code");
        assert!(!custom.is_standard_en16931_unit());

        // Format-invalid unit codes are rejected.
        for bad in ["", "A", "hur", "HUR1", "H-R", " 12"] {
            assert!(
                UnitCode::from_str(bad).is_err(),
                "UnitCode must reject `{bad}`"
            );
        }
    }

    #[test]
    fn vat_category_rate_and_exemption_helpers_match_en16931() {
        let zero = Some(Rate::from_str("0").expect("zero rate"));
        let zero_2dp = Some(Rate::from_str("0.00").expect("zero 2dp rate"));
        let pos = Some(Rate::from_str("19.00").expect("19% rate"));

        // S: strictly positive rate required; exemption reason forbidden
        assert!(VatCategoryCode::StandardRate.requires_positive_rate());
        assert!(VatCategoryCode::StandardRate.forbids_exemption_reason());
        assert!(!VatCategoryCode::StandardRate.requires_exemption_reason());
        assert!(VatCategoryCode::StandardRate.is_rate_allowed(pos));
        assert!(!VatCategoryCode::StandardRate.is_rate_allowed(zero));
        assert!(!VatCategoryCode::StandardRate.is_rate_allowed(None));

        // Z, E, AE, K, G: explicit 0 rate required
        for cat in [
            VatCategoryCode::ZeroRated,
            VatCategoryCode::Exempt,
            VatCategoryCode::ReverseCharge,
            VatCategoryCode::IntraCommunitySupply,
            VatCategoryCode::ExportOutsideEu,
        ] {
            assert!(cat.requires_zero_rate(), "{cat:?} must require zero rate");
            assert!(!cat.forbids_rate());
            assert!(cat.is_rate_allowed(zero));
            assert!(cat.is_rate_allowed(zero_2dp));
            assert!(!cat.is_rate_allowed(None));
            assert!(!cat.is_rate_allowed(pos));
            assert!(cat.is_breakdown_rate_allowed(zero, false));
            assert!(cat.is_breakdown_rate_allowed(zero, true));
            assert!(!cat.is_breakdown_rate_allowed(None, false));
            assert!(!cat.is_breakdown_rate_allowed(None, true));
        }
        assert!(VatCategoryCode::ZeroRated.forbids_exemption_reason());
        assert!(VatCategoryCode::Exempt.requires_exemption_reason());
        assert!(VatCategoryCode::ReverseCharge.requires_exemption_reason());
        assert!(VatCategoryCode::IntraCommunitySupply.requires_exemption_reason());
        assert!(VatCategoryCode::ExportOutsideEu.requires_exemption_reason());

        // O: forbids rate at line/allowance/charge level (BR-O-05/06/07);
        // BG-23 allows None or 0 under EN 16931 BR-48 and requires 0 under XRechnung BR-DE-14.
        assert!(VatCategoryCode::NotSubjectToVat.forbids_rate());
        assert!(!VatCategoryCode::NotSubjectToVat.requires_zero_rate());
        assert!(VatCategoryCode::NotSubjectToVat.requires_exemption_reason());
        assert!(VatCategoryCode::NotSubjectToVat.is_rate_allowed(None));
        assert!(!VatCategoryCode::NotSubjectToVat.is_rate_allowed(zero));
        assert!(!VatCategoryCode::NotSubjectToVat.is_rate_allowed(pos));
        assert!(VatCategoryCode::NotSubjectToVat.is_breakdown_rate_allowed(None, false));
        assert!(VatCategoryCode::NotSubjectToVat.is_breakdown_rate_allowed(zero, false));
        assert!(!VatCategoryCode::NotSubjectToVat.is_breakdown_rate_allowed(pos, false));
        assert!(!VatCategoryCode::NotSubjectToVat.is_breakdown_rate_allowed(None, true));
        assert!(VatCategoryCode::NotSubjectToVat.is_breakdown_rate_allowed(zero, true));
        assert!(!VatCategoryCode::NotSubjectToVat.is_breakdown_rate_allowed(pos, true));
    }

    #[test]
    fn code_constants_and_invalid_inputs() {
        // DocumentTypeCode
        assert_eq!(
            DocumentTypeCode::from_str("380").expect("380"),
            DocumentTypeCode::CommercialInvoice
        );
        assert!(DocumentTypeCode::CreditNote.is_credit_note());
        assert!(!DocumentTypeCode::CommercialInvoice.is_credit_note());
        assert!(DocumentTypeCode::from_str("999").is_err());

        // CurrencyCode
        for c in [
            CurrencyCode::EUR,
            CurrencyCode::RON,
            CurrencyCode::PLN,
            CurrencyCode::SEK,
            CurrencyCode::DKK,
            CurrencyCode::CZK,
            CurrencyCode::HUF,
            CurrencyCode::CHF,
            CurrencyCode::GBP,
            CurrencyCode::USD,
        ] {
            assert_eq!(
                CurrencyCode::from_str(c.as_str()).expect("const currency"),
                c
            );
        }
        assert!(CurrencyCode::from_str("ZZZ").is_err());
        assert!(CurrencyCode::from_str("eur").is_err());

        // CountryCode & VAT prefix
        for c in [
            CountryCode::DE,
            CountryCode::FR,
            CountryCode::BE,
            CountryCode::RO,
            CountryCode::NL,
            CountryCode::ES,
            CountryCode::SK,
            CountryCode::GR,
            CountryCode::IT,
            CountryCode::AT,
            CountryCode::PL,
        ] {
            assert_eq!(CountryCode::from_str(c.as_str()).expect("const country"), c);
            assert!(CountryCode::is_valid_vat_prefix(c.as_str()));
        }
        assert!(CountryCode::is_valid_vat_prefix("EL"));
        assert!(CountryCode::is_valid_vat_prefix("XI"));
        assert!(CountryCode::is_valid_vat_prefix("1A"));
        assert!(!CountryCode::is_valid_vat_prefix("XX"));
        assert!(!CountryCode::is_valid_vat_prefix("de"));
        assert!(CountryCode::from_str("XX").is_err());

        // EAS, ICD, PaymentMeans, VATEX
        for s in [
            ElectronicAddressScheme::EM,
            ElectronicAddressScheme::LEITWEG_ID,
            ElectronicAddressScheme::GLN,
            ElectronicAddressScheme::DE_VAT,
            ElectronicAddressScheme::FR_SIREN,
            ElectronicAddressScheme::BE_CBE,
            ElectronicAddressScheme::RO_CIF,
        ] {
            assert_eq!(
                ElectronicAddressScheme::from_str(s.as_str()).expect("const eas"),
                s
            );
        }
        assert!(!ElectronicAddressScheme::EM.is_peppol_eas());
        for peppol_scheme in [
            ElectronicAddressScheme::LEITWEG_ID,
            ElectronicAddressScheme::GLN,
            ElectronicAddressScheme::DE_VAT,
            ElectronicAddressScheme::FR_SIREN,
            ElectronicAddressScheme::BE_CBE,
            ElectronicAddressScheme::RO_CIF,
        ] {
            assert!(
                peppol_scheme.is_peppol_eas(),
                "{peppol_scheme} must be a valid Peppol EAS code"
            );
        }
        for &code in tables::PEPPOL_EAS_SCHEMES {
            let parsed = ElectronicAddressScheme::from_str(code).unwrap_or_else(|e| {
                panic!("Peppol EAS code `{code}` must be a valid CEF EAS code: {e}")
            });
            assert!(parsed.is_peppol_eas());
        }
        assert!(ElectronicAddressScheme::from_str("9999").is_err());

        for s in [
            IdentifierScheme::FR_SIREN,
            IdentifierScheme::GLN,
            IdentifierScheme::GTIN,
            IdentifierScheme::LEI,
        ] {
            assert_eq!(
                IdentifierScheme::from_str(s.as_str()).expect("const icd"),
                s
            );
        }
        assert!(IdentifierScheme::from_str("9999").is_err());

        for p in [
            PaymentMeansCode::CASH,
            PaymentMeansCode::CREDIT_TRANSFER,
            PaymentMeansCode::BANK_CARD,
            PaymentMeansCode::SEPA_CREDIT_TRANSFER,
            PaymentMeansCode::SEPA_DIRECT_DEBIT,
            PaymentMeansCode::STANDING_AGREEMENT,
        ] {
            assert_eq!(
                PaymentMeansCode::from_str(p.as_str()).expect("const payment"),
                p
            );
        }
        assert!(PaymentMeansCode::SEPA_CREDIT_TRANSFER.is_credit_transfer());
        assert!(PaymentMeansCode::SEPA_CREDIT_TRANSFER.is_sepa_credit_transfer());
        assert!(PaymentMeansCode::CREDIT_TRANSFER.is_credit_transfer());
        assert!(!PaymentMeansCode::BANK_CARD.is_credit_transfer());
        assert!(PaymentMeansCode::from_str("999").is_err());

        for v in [
            VatExemptionReasonCode::VATEX_EU_AE,
            VatExemptionReasonCode::VATEX_EU_IC,
            VatExemptionReasonCode::VATEX_EU_G,
            VatExemptionReasonCode::VATEX_EU_O,
            VatExemptionReasonCode::VATEX_EU_132,
        ] {
            assert_eq!(
                VatExemptionReasonCode::from_str(v.as_str()).expect("const vatex"),
                v
            );
        }
        assert!(VatExemptionReasonCode::from_str("VATEX-INVALID").is_err());

        // AllowanceChargeReasonCode
        let disc = AllowanceChargeReasonCode::from_str("95").expect("95");
        assert!(disc.is_allowance_code());
        assert!(!disc.is_charge_code());

        let freight = AllowanceChargeReasonCode::from_str("FC").expect("FC");
        assert!(freight.is_charge_code());
        assert!(!freight.is_allowance_code());

        assert_eq!(
            AllowanceChargeReasonCode::from_str(AllowanceChargeReasonCode::PACKAGING.as_str())
                .expect("packaging"),
            AllowanceChargeReasonCode::PACKAGING
        );
        assert!(AllowanceChargeReasonCode::from_str("NOPE").is_err());
    }
}
