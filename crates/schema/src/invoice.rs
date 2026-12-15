//! Canonical EN 16931 JSON invoice domain model (`v1.0`).
//!
//! Every struct and field carries its exact EN 16931 Business Term (`BT-*`) or
//! Business Group (`BG-*`) identifier. Optional fields accept either omission or
//! explicit `null` on deserialization (`#[serde(default)]`), serialize `None` as
//! explicit `null` for exact lossless round-trips, and reject unknown keys via
//! `#[serde(deny_unknown_fields)]`.

use std::fmt;
use std::str::FromStr;

use jiff::civil::Date;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::codes::{
    AllowanceChargeReasonCode, CountryCode, CurrencyCode, DocumentTypeCode,
    ElectronicAddressScheme, IdentifierScheme, PaymentMeansCode, UnitCode, VatCategoryCode,
    VatExemptionReasonCode,
};
use crate::decimal::{Money, Quantity, Rate, UnitPrice};
use crate::error::SchemaError;

/// Canonical EN 16931 JSON schema version discriminator (`"1.0"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
pub enum SchemaVersion {
    /// Canonical EN 16931 JSON schema version `1.0`.
    #[default]
    #[serde(rename = "1.0")]
    V1,
}

impl SchemaVersion {
    /// Returns the canonical version string (`"1.0"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::V1 => "1.0",
        }
    }
}

impl fmt::Display for SchemaVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SchemaVersion {
    type Err = SchemaError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "1.0" => Ok(Self::V1),
            other => Err(SchemaError::UnsupportedSchemaVersion {
                version: other.to_owned(),
            }),
        }
    }
}

/// Canonical EN 16931 invoice or credit note document (`v1.0`).
///
/// Profile-independent representation compiled into CII D16B or UBL 2.1 XML using a
/// [`crate::ProfileSpec`] from [`crate::ProfileRegistry`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Invoice {
    /// Canonical JSON schema version discriminator (`"1.0"`).
    pub schema_version: SchemaVersion,

    /// Invoice number (`BT-1`).
    pub id: String,

    /// Invoice issue date (`BT-2`, ISO 8601 `YYYY-MM-DD`).
    pub issue_date: Date,

    /// Payment due date (`BT-9`, ISO 8601 `YYYY-MM-DD`).
    #[serde(default)]
    pub due_date: Option<Date>,

    /// Actual delivery date (`BT-72`, ISO 8601 `YYYY-MM-DD`).
    #[serde(default)]
    pub delivery_date: Option<Date>,

    /// Invoice type code (`BT-3`, UNTDID 1001).
    pub type_code: DocumentTypeCode,

    /// Invoice currency code (`BT-5`, ISO 4217 alpha-3).
    pub currency_code: CurrencyCode,

    /// VAT accounting currency code (`BT-6`, ISO 4217 alpha-3), when different from `BT-5`.
    #[serde(default)]
    pub tax_currency_code: Option<CurrencyCode>,

    /// Buyer reference (`BT-10`; optional in base EN 16931, mandatory in XRechnung `BR-DE-15`).
    #[serde(default)]
    pub buyer_reference: Option<String>,

    /// Purchase order reference (`BT-13`).
    #[serde(default)]
    pub purchase_order_reference: Option<String>,

    /// Contract reference (`BT-12`).
    #[serde(default)]
    pub contract_reference: Option<String>,

    /// Invoicing / billing period (`BG-14`).
    #[serde(default)]
    pub billing_period: Option<BillingPeriod>,

    /// Preceding invoice references (`BG-3`).
    #[serde(default)]
    pub preceding_invoices: Vec<PrecedingInvoiceReference>,

    /// Free-text invoice notes (`BG-1`).
    #[serde(default)]
    pub notes: Vec<InvoiceNote>,

    /// Seller party details (`BG-4`).
    pub seller: Seller,

    /// Buyer party details (`BG-7`).
    pub buyer: Buyer,

    /// Payment terms (`BT-20`) and payment instructions (`BG-16`, `BG-17`).
    #[serde(default)]
    pub payment: Option<PaymentInstructions>,

    /// Document-level allowances (`BG-20`) and charges (`BG-21`).
    #[serde(default)]
    pub document_allowances_charges: Vec<DocumentAllowanceCharge>,

    /// Invoice line items (`BG-25`).
    pub lines: Vec<InvoiceLine>,

    /// VAT breakdown entries (`BG-23`).
    pub tax_breakdown: Vec<TaxBreakdown>,

    /// Document monetary totals (`BG-22`).
    pub totals: MonetaryTotals,
}

/// Invoicing / billing period (`BG-14`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BillingPeriod {
    /// Invoicing period start date (`BT-73`, ISO 8601 `YYYY-MM-DD`).
    #[serde(default)]
    pub start_date: Option<Date>,

    /// Invoicing period end date (`BT-74`, ISO 8601 `YYYY-MM-DD`).
    #[serde(default)]
    pub end_date: Option<Date>,
}

/// Preceding invoice reference (`BG-3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PrecedingInvoiceReference {
    /// Preceding invoice number (`BT-25`).
    pub id: String,

    /// Preceding invoice issue date (`BT-26`, ISO 8601 `YYYY-MM-DD`).
    #[serde(default)]
    pub issue_date: Option<Date>,
}

/// Invoice note (`BG-1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvoiceNote {
    /// Optional UNTDID 4451 note subject code (`BT-21`).
    #[serde(default)]
    pub subject_code: Option<String>,

    /// Free-text invoice note content (`BT-22`).
    pub text: String,
}

/// Seller party (`BG-4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Seller {
    /// Seller legal name (`BT-27`).
    pub name: String,

    /// Seller trading / business name (`BT-28`).
    #[serde(default)]
    pub trading_name: Option<String>,

    /// Seller VAT identifier (`BT-31`; MUST be `None` for Category `O` per `BR-O-02`).
    #[serde(default)]
    pub vat_id: Option<String>,

    /// Seller local tax registration identifier (`BT-32`, e.g., German Steuernummer).
    #[serde(default)]
    pub tax_registration_id: Option<String>,

    /// Seller legal registration identifier (`BT-30`, `BT-30-1`).
    #[serde(default)]
    pub legal_registration_id: Option<LegalIdentifier>,

    /// Seller electronic address (`BT-34`, `BT-34-1`).
    #[serde(default)]
    pub electronic_address: Option<ElectronicAddress>,

    /// Seller postal address (`BG-5`).
    pub address: PostalAddress,

    /// Seller contact details (`BG-6`; optional in EN 16931, mandatory in XRechnung `BR-DE-2`).
    #[serde(default)]
    pub contact: Option<Contact>,
}

/// Buyer party (`BG-7`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Buyer {
    /// Buyer legal name (`BT-44`).
    pub name: String,

    /// Buyer VAT identifier (`BT-48`; MUST be `None` for Category `O` per `BR-O-02`).
    #[serde(default)]
    pub vat_id: Option<String>,

    /// Buyer legal registration identifier (`BT-47`, `BT-47-1`).
    #[serde(default)]
    pub legal_registration_id: Option<LegalIdentifier>,

    /// Buyer electronic address (`BT-49`, `BT-49-1`).
    #[serde(default)]
    pub electronic_address: Option<ElectronicAddress>,

    /// Buyer postal address (`BG-8`).
    pub address: PostalAddress,

    /// Buyer contact details (`BG-9`).
    #[serde(default)]
    pub contact: Option<Contact>,
}

/// Legal registration identifier (`BT-30`/`BT-30-1` for Seller, `BT-47`/`BT-47-1` for Buyer).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LegalIdentifier {
    /// Legal registration identifier value (`BT-30` / `BT-47`).
    pub id: String,

    /// Optional ISO 6523 ICD scheme identifier (`BT-30-1` / `BT-47-1`).
    #[serde(default)]
    pub scheme_id: Option<IdentifierScheme>,
}

/// Item standard identifier (`BT-157`) paired with its mandatory ISO 6523 ICD scheme (`BT-157-1`, `BR-64`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StandardItemIdentifier {
    /// Item standard identifier value (`BT-157`, e.g., GTIN / EAN).
    pub id: String,

    /// Mandatory ISO 6523 ICD scheme identifier (`BT-157-1`, e.g., `"0160"` for GTIN, per `BR-64`).
    pub scheme_id: IdentifierScheme,
}

/// Party electronic address (`BT-34`/`BT-34-1` for Seller, `BT-49`/`BT-49-1` for Buyer).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ElectronicAddress {
    /// CEF Electronic Address Scheme (EAS) identifier (`BT-34-1` / `BT-49-1`).
    pub scheme_id: ElectronicAddressScheme,

    /// Electronic address value (`BT-34` / `BT-49`).
    pub value: String,
}

/// Postal address (`BG-5` for Seller, `BG-8` for Buyer).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PostalAddress {
    /// Address line 1 (`BT-35` / `BT-50`).
    #[serde(default)]
    pub line1: Option<String>,

    /// Address line 2 (`BT-36` / `BT-51`).
    #[serde(default)]
    pub line2: Option<String>,

    /// City (`BT-37` / `BT-52`; optional in EN 16931, mandatory in XRechnung `BR-DE-3`/`BR-DE-8`).
    #[serde(default)]
    pub city: Option<String>,

    /// Post code (`BT-38` / `BT-53`; optional in EN 16931, mandatory in XRechnung `BR-DE-4`/`BR-DE-9`).
    #[serde(default)]
    pub postal_code: Option<String>,

    /// Country subdivision / region / state (`BT-39` / `BT-54`).
    #[serde(default)]
    pub country_subdivision: Option<String>,

    /// ISO 3166-1 alpha-2 country code (`BT-40` / `BT-55`, mandatory per `BR-09`/`BR-11`).
    pub country_code: CountryCode,
}

/// Party contact point (`BG-6` for Seller, `BG-9` for Buyer).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Contact {
    /// Contact point name (`BT-41` / `BT-56`).
    #[serde(default)]
    pub name: Option<String>,

    /// Contact telephone number (`BT-42` / `BT-57`).
    #[serde(default)]
    pub phone: Option<String>,

    /// Contact email address (`BT-43` / `BT-58`).
    #[serde(default)]
    pub email: Option<String>,
}

/// Payment terms (`BT-20`) and payment instructions (`BG-16`, `BG-17`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaymentInstructions {
    /// Payment means type code (`BT-81`, UNTDID 4461). Optional when supplying `BT-20` without `BG-16`.
    #[serde(default)]
    pub means_code: Option<PaymentMeansCode>,

    /// Remittance information / payment reference (`BT-83`).
    #[serde(default)]
    pub remittance_information: Option<String>,

    /// Payment terms textual description (`BT-20`).
    #[serde(default)]
    pub terms_description: Option<String>,

    /// Credit transfer bank account details (`BG-17`).
    #[serde(default)]
    pub credit_transfer: Option<CreditTransfer>,
}

/// Credit transfer bank account details (`BG-17`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreditTransfer {
    /// Payment account identifier / IBAN (`BT-84`).
    pub iban: String,

    /// Payment account name (`BT-85`).
    #[serde(default)]
    pub account_name: Option<String>,

    /// Payment service provider identifier / BIC (`BT-86`).
    #[serde(default)]
    pub bic: Option<String>,
}

/// Document-level allowance (`BG-20`, `is_charge = false`) or charge (`BG-21`, `is_charge = true`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentAllowanceCharge {
    /// `false` for a document-level allowance (`BG-20`), `true` for a charge (`BG-21`).
    pub is_charge: bool,

    /// Allowance or charge net amount (`BT-92` / `BT-99`, max 2 decimal places).
    pub amount: Money,

    /// Optional base amount used with `percentage` (`BT-93` / `BT-100`, max 2 decimal places).
    #[serde(default)]
    pub base_amount: Option<Money>,

    /// Optional allowance or charge percentage (`BT-94` / `BT-101`).
    #[serde(default)]
    pub percentage: Option<Rate>,

    /// VAT category code (`BT-95` / `BT-102`, UNCL 5305).
    pub tax_category_code: VatCategoryCode,

    /// VAT rate percentage (`BT-96` / `BT-103`; MUST be `None` for Category `O`).
    #[serde(default)]
    pub tax_rate_percent: Option<Rate>,

    /// Allowance or charge textual reason (`BT-97` / `BT-104`).
    #[serde(default)]
    pub reason: Option<String>,

    /// Allowance reason code (`BT-98`, UNTDID 5189) or charge reason code (`BT-105`, UNTDID 7161).
    #[serde(default)]
    pub reason_code: Option<AllowanceChargeReasonCode>,
}

/// Invoice line (`BG-25`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvoiceLine {
    /// Invoice line identifier (`BT-126`).
    pub id: String,

    /// Invoiced quantity (`BT-129`, up to 8 decimal places).
    pub quantity: Quantity,

    /// Invoiced quantity unit of measure code (`BT-130`, UNECE Rec 20 / Rec 21).
    pub unit_code: UnitCode,

    /// Invoice line net amount (`BT-131`, max 2 decimal places).
    pub net_amount: Money,

    /// Line item price details (`BG-29`).
    pub price: ItemPrice,

    /// Item information (`BG-31`).
    pub item: Item,

    /// Line VAT information (`BG-30`).
    pub tax: LineTax,

    /// Line-level allowances (`BG-27`) and charges (`BG-28`).
    #[serde(default)]
    pub allowances_charges: Vec<LineAllowanceCharge>,
}

/// Item price details (`BG-29`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ItemPrice {
    /// Item net price (`BT-146`, up to 8 decimal places; Tier-1 enforces `>= 0` per `BR-27`).
    pub net_amount: UnitPrice,

    /// Item price base quantity (`BT-149`, defaults semantically to `1` when `None`).
    #[serde(default)]
    pub base_quantity: Option<Quantity>,

    /// Item price base quantity unit of measure code (`BT-150`, UNECE Rec 20 / Rec 21).
    #[serde(default)]
    pub base_quantity_unit_code: Option<UnitCode>,
}

impl ItemPrice {
    /// Returns the effective price base quantity (`BT-149`), defaulting to `1` when omitted.
    #[must_use]
    pub const fn effective_base_quantity(&self) -> Quantity {
        match self.base_quantity {
            Some(q) => q,
            None => Quantity::one(),
        }
    }
}

/// Item information (`BG-31`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Item {
    /// Item name (`BT-153`).
    pub name: String,

    /// Item description (`BT-154`).
    #[serde(default)]
    pub description: Option<String>,

    /// Item Seller's identifier / SKU (`BT-155`).
    #[serde(default)]
    pub seller_id: Option<String>,

    /// Item standard identifier (`BT-157`, `BT-157-1`, e.g., GTIN with scheme `0160`).
    #[serde(default)]
    pub standard_id: Option<StandardItemIdentifier>,
}

/// Line VAT information (`BG-30`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LineTax {
    /// Invoiced item VAT category code (`BT-151`, UNCL 5305).
    pub category_code: VatCategoryCode,

    /// Invoiced item VAT rate percentage (`BT-152`; MUST be `None` for Category `O`).
    #[serde(default)]
    pub rate_percent: Option<Rate>,
}

/// Line-level allowance (`BG-27`, `is_charge = false`) or charge (`BG-28`, `is_charge = true`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LineAllowanceCharge {
    /// `false` for a line-level allowance (`BG-27`), `true` for a charge (`BG-28`).
    pub is_charge: bool,

    /// Line allowance or charge amount (`BT-136` / `BT-141`, max 2 decimal places).
    pub amount: Money,

    /// Optional base amount (`BT-137` / `BT-142`, max 2 decimal places).
    #[serde(default)]
    pub base_amount: Option<Money>,

    /// Optional percentage (`BT-138` / `BT-143`).
    #[serde(default)]
    pub percentage: Option<Rate>,

    /// Textual reason (`BT-139` / `BT-144`).
    #[serde(default)]
    pub reason: Option<String>,

    /// Allowance reason code (`BT-140`, UNTDID 5189) or charge reason code (`BT-145`, UNTDID 7161).
    #[serde(default)]
    pub reason_code: Option<AllowanceChargeReasonCode>,
}

/// VAT breakdown entry (`BG-23`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaxBreakdown {
    /// VAT category code (`BT-118`, UNCL 5305).
    pub category_code: VatCategoryCode,

    /// VAT category rate percentage (`BT-119`; optional for Category `O` per `BR-48`).
    #[serde(default)]
    pub rate_percent: Option<Rate>,

    /// VAT category taxable amount (`BT-116`, max 2 decimal places).
    pub taxable_amount: Money,

    /// VAT category tax amount (`BT-117`, max 2 decimal places).
    pub tax_amount: Money,

    /// VAT exemption reason text (`BT-120`).
    #[serde(default)]
    pub exemption_reason: Option<String>,

    /// VAT exemption reason code (`BT-121`, CEF VATEX).
    #[serde(default)]
    pub exemption_reason_code: Option<VatExemptionReasonCode>,
}

/// Document monetary totals (`BG-22`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MonetaryTotals {
    /// Sum of Invoice line net amounts (`BT-106`, `BR-CO-10`).
    pub line_net_total: Money,

    /// Sum of allowances on document level (`BT-107`, `BR-CO-11`).
    #[serde(default)]
    pub allowances_total: Option<Money>,

    /// Sum of charges on document level (`BT-108`, `BR-CO-12`).
    #[serde(default)]
    pub charges_total: Option<Money>,

    /// Invoice total amount without VAT (`BT-109`, `BR-CO-13`).
    pub tax_exclusive_amount: Money,

    /// Invoice total VAT amount (`BT-110`, `BR-CO-14`).
    pub tax_total: Money,

    /// Invoice total VAT amount in accounting currency (`BT-111`, required when `BT-6` is present per `BR-53`).
    #[serde(default)]
    pub tax_total_in_accounting_currency: Option<Money>,

    /// Invoice total amount with VAT (`BT-112`, `BR-CO-15`).
    pub tax_inclusive_amount: Money,

    /// Paid / prepaid amount (`BT-113`).
    #[serde(default)]
    pub prepaid_amount: Option<Money>,

    /// Rounding amount (`BT-114`).
    #[serde(default)]
    pub rounding_amount: Option<Money>,

    /// Amount due for payment (`BT-115`, `BR-CO-16`).
    pub payable_amount: Money,
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::{ItemPrice, SchemaVersion};
    use crate::decimal::{Quantity, UnitPrice};
    use crate::error::SchemaError;

    #[test]
    fn schema_version_parses_only_v1_0() {
        assert_eq!(
            SchemaVersion::from_str("1.0").expect("1.0"),
            SchemaVersion::V1
        );
        assert_eq!(SchemaVersion::V1.to_string(), "1.0");
        assert_eq!(
            SchemaVersion::from_str("2.0"),
            Err(SchemaError::UnsupportedSchemaVersion {
                version: "2.0".to_owned()
            })
        );
    }

    #[test]
    fn item_price_effective_base_quantity_defaults_to_one() {
        let price = ItemPrice {
            net_amount: UnitPrice::from_str("100.00").expect("price"),
            base_quantity: None,
            base_quantity_unit_code: None,
        };
        assert_eq!(price.effective_base_quantity(), Quantity::one());

        let with_base = ItemPrice {
            net_amount: UnitPrice::from_str("100.00").expect("price"),
            base_quantity: Some(Quantity::from_str("10").expect("qty")),
            base_quantity_unit_code: None,
        };
        assert_eq!(
            with_base.effective_base_quantity(),
            Quantity::from_str("10").expect("qty")
        );
    }
}
