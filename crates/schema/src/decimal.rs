//! Fixed-point decimal primitives backed strictly by [`rust_decimal::Decimal`].
//!
//! All types in this module serialize and deserialize exclusively as canonical
//! base-10 JSON strings (e.g., `"1250.00"`, `"19.00"`, `"2.5"`) to prevent
//! IEEE-754 floating-point drift across JSON clients.
//!
//! Canonical decimal strings MUST NOT contain:
//! - JSON numbers (only JSON strings are accepted during deserialization)
//! - leading or trailing whitespace
//! - leading `+` signs
//! - scientific notation (`e` / `E`)
//! - redundant leading integer zeros (e.g., `"05.00"` or `"00"`)
//! - negative zero (`"-0"`, `"-0.0"`, `"-0.00"`, etc.)

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use rust_decimal::{Decimal, RoundingStrategy};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{DecimalKind, SchemaError};

/// Parses a canonical base-10 decimal string and enforces scale, sign, and non-negative-zero rules.
fn parse_canonical_decimal(
    raw: &str,
    kind: DecimalKind,
    max_scale: u32,
    allow_negative: bool,
) -> Result<Decimal, SchemaError> {
    if raw.is_empty() {
        return Err(SchemaError::InvalidDecimal {
            kind,
            input: raw.to_owned(),
            reason: "empty string",
        });
    }

    if raw.bytes().any(|b| b.is_ascii_whitespace()) {
        return Err(SchemaError::InvalidDecimal {
            kind,
            input: raw.to_owned(),
            reason: "whitespace is not allowed",
        });
    }

    if raw.starts_with('+') {
        return Err(SchemaError::InvalidDecimal {
            kind,
            input: raw.to_owned(),
            reason: "leading '+' sign is not allowed",
        });
    }

    let (is_negative, unsigned) = match raw.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, raw),
    };

    if unsigned.is_empty() {
        return Err(SchemaError::InvalidDecimal {
            kind,
            input: raw.to_owned(),
            reason: "missing digits after '-'",
        });
    }

    if unsigned.contains(['e', 'E']) {
        return Err(SchemaError::InvalidDecimal {
            kind,
            input: raw.to_owned(),
            reason: "scientific notation is not allowed",
        });
    }

    let mut parts = unsigned.split('.');
    let int_part = parts.next().unwrap_or_default();
    let frac_part = parts.next();

    if parts.next().is_some() {
        return Err(SchemaError::InvalidDecimal {
            kind,
            input: raw.to_owned(),
            reason: "multiple decimal points are not allowed",
        });
    }

    if int_part.is_empty() || !int_part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SchemaError::InvalidDecimal {
            kind,
            input: raw.to_owned(),
            reason: "integer part must consist of ASCII digits",
        });
    }

    if int_part.len() > 1 && int_part.starts_with('0') {
        return Err(SchemaError::InvalidDecimal {
            kind,
            input: raw.to_owned(),
            reason: "leading zeros are not allowed",
        });
    }

    if let Some(frac) = frac_part
        && (frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(SchemaError::InvalidDecimal {
            kind,
            input: raw.to_owned(),
            reason: "fractional part must consist of one or more ASCII digits",
        });
    }

    let all_zero_digits = int_part.bytes().all(|b| b == b'0')
        && frac_part.is_none_or(|f| f.bytes().all(|b| b == b'0'));

    if is_negative && all_zero_digits {
        return Err(SchemaError::InvalidDecimal {
            kind,
            input: raw.to_owned(),
            reason: "negative zero is not allowed",
        });
    }

    if is_negative && !allow_negative {
        return Err(SchemaError::NegativeValueNotAllowed {
            kind,
            value: raw.to_owned(),
        });
    }

    let decimal = Decimal::from_str_exact(raw).map_err(|_| SchemaError::InvalidDecimal {
        kind,
        input: raw.to_owned(),
        reason: "decimal value out of range or malformed",
    })?;

    if decimal.scale() > max_scale {
        return Err(SchemaError::ScaleExceeded {
            kind,
            scale: decimal.scale(),
            max_scale,
        });
    }

    Ok(decimal)
}

/// Validates an already-constructed [`Decimal`] against scale, sign, and negative-zero invariants.
fn validate_decimal(
    value: Decimal,
    kind: DecimalKind,
    max_scale: u32,
    allow_negative: bool,
) -> Result<Decimal, SchemaError> {
    if value.is_zero() && value.is_sign_negative() {
        return Err(SchemaError::InvalidDecimal {
            kind,
            input: value.to_string(),
            reason: "negative zero is not allowed",
        });
    }

    if !allow_negative && value.is_sign_negative() {
        return Err(SchemaError::NegativeValueNotAllowed {
            kind,
            value: value.to_string(),
        });
    }

    if value.scale() > max_scale {
        return Err(SchemaError::ScaleExceeded {
            kind,
            scale: value.scale(),
            max_scale,
        });
    }

    Ok(value)
}

/// Fixed-point monetary amount with at most 2 decimal places (`BR-DEC-*`).
///
/// Used for all EN 16931 document totals (`BG-22`), VAT breakdown amounts (`BG-23`),
/// line net amounts (`BT-131`), and allowance/charge amounts (`BG-20`/`BG-21`/`BG-27`/`BG-28`).
/// Signed to support negative line items, rounding adjustments (`BT-114`), and net negative
/// payable amounts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Money(Decimal);

impl Money {
    /// Maximum allowed fractional decimal places per EN 16931 `BR-DEC-*`.
    pub const MAX_SCALE: u32 = 2;

    /// Constructs a [`Money`] value from a [`Decimal`], rejecting scale > 2 and negative zero.
    ///
    /// Never silently rounds or truncates. Use [`Self::from_decimal_rounded`] when explicit
    /// EN 16931 rounding is desired.
    pub fn new(value: Decimal) -> Result<Self, SchemaError> {
        validate_decimal(value, DecimalKind::Money, Self::MAX_SCALE, true).map(Self)
    }

    /// Rounds an arbitrary [`Decimal`] to 2 decimal places using [`RoundingStrategy::MidpointAwayFromZero`].
    ///
    /// Normalizes `-0.00` (e.g., from rounding `-0.001`) to positive `"0.00"`.
    #[must_use]
    pub fn from_decimal_rounded(value: Decimal) -> Self {
        let mut rounded =
            value.round_dp_with_strategy(Self::MAX_SCALE, RoundingStrategy::MidpointAwayFromZero);
        if rounded.is_zero() && rounded.is_sign_negative() {
            rounded.set_sign_positive(true);
        }
        Self(rounded)
    }

    /// Returns `0.00` (scale 2).
    #[must_use]
    pub const fn zero() -> Self {
        Self(Decimal::from_parts(0, 0, 0, false, Self::MAX_SCALE))
    }

    /// Returns the underlying [`Decimal`].
    #[must_use]
    pub const fn as_decimal(&self) -> Decimal {
        self.0
    }

    /// Consumes `self` and returns the underlying [`Decimal`].
    #[must_use]
    pub const fn into_inner(self) -> Decimal {
        self.0
    }

    /// Returns the explicit fractional scale (`0..=2`).
    #[must_use]
    pub const fn scale(&self) -> u32 {
        self.0.scale()
    }

    /// Returns `true` if this amount equals zero.
    #[must_use]
    pub const fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    /// Returns `true` if this amount is strictly less than zero.
    #[must_use]
    pub const fn is_negative(&self) -> bool {
        self.0.is_sign_negative() && !self.0.is_zero()
    }

    /// Returns `true` if this amount is strictly greater than zero.
    #[must_use]
    pub const fn is_positive(&self) -> bool {
        self.0.is_sign_positive() && !self.0.is_zero()
    }

    /// Checked addition preserving scale <= 2 and avoiding negative zero.
    #[must_use]
    pub fn checked_add(self, rhs: Self) -> Option<Self> {
        let mut sum = self.0.checked_add(rhs.0)?;
        if sum.is_zero() && sum.is_sign_negative() {
            sum.set_sign_positive(true);
        }
        Some(Self(sum))
    }

    /// Checked subtraction preserving scale <= 2 and avoiding negative zero.
    #[must_use]
    pub fn checked_sub(self, rhs: Self) -> Option<Self> {
        let mut diff = self.0.checked_sub(rhs.0)?;
        if diff.is_zero() && diff.is_sign_negative() {
            diff.set_sign_positive(true);
        }
        Some(Self(diff))
    }

    /// Checked negation preserving positive zero.
    #[must_use]
    pub fn checked_neg(self) -> Option<Self> {
        if self.0.is_zero() {
            return Some(self);
        }
        Some(Self(-self.0))
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for Money {
    type Err = SchemaError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_canonical_decimal(s, DecimalKind::Money, Self::MAX_SCALE, true).map(Self)
    }
}

impl TryFrom<Decimal> for Money {
    type Error = SchemaError;

    fn try_from(value: Decimal) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<Money> for Decimal {
    fn from(value: Money) -> Self {
        value.0
    }
}

impl Serialize for Money {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}

impl<'de> Deserialize<'de> for Money {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MoneyVisitor;

        impl Visitor<'_> for MoneyVisitor {
            type Value = Money;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(
                    "a canonical fixed-point Money decimal string with at most 2 decimal places",
                )
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Money::from_str(v).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(MoneyVisitor)
    }
}

impl JsonSchema for Money {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Money")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^-?(0|[1-9]\\d*)(\\.\\d{1,2})?$",
            "description": "Fixed-point monetary amount encoded as a canonical base-10 decimal string with at most 2 decimal places (EN 16931 BR-DEC-*). Negative zero is rejected."
        })
    }
}

/// Fixed-point item net unit price (`BT-146`) preserving exact caller scale up to 8 decimal places.
///
/// Signed at the schema deserialization layer so downstream Tier-1 validation can emit
/// structured `BR-27` diagnostics with exact JSON Pointers when a negative unit price is supplied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct UnitPrice(Decimal);

impl UnitPrice {
    /// Maximum permitted fractional decimal places.
    pub const MAX_SCALE: u32 = 8;

    /// Constructs a [`UnitPrice`] from a [`Decimal`], rejecting scale > 8 and negative zero.
    pub fn new(value: Decimal) -> Result<Self, SchemaError> {
        validate_decimal(value, DecimalKind::UnitPrice, Self::MAX_SCALE, true).map(Self)
    }

    /// Returns the underlying [`Decimal`].
    #[must_use]
    pub const fn as_decimal(&self) -> Decimal {
        self.0
    }

    /// Consumes `self` and returns the underlying [`Decimal`].
    #[must_use]
    pub const fn into_inner(self) -> Decimal {
        self.0
    }

    /// Returns the explicit fractional scale (`0..=8`).
    #[must_use]
    pub const fn scale(&self) -> u32 {
        self.0.scale()
    }

    /// Returns `true` if this price equals zero.
    #[must_use]
    pub const fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    /// Returns `true` if this price is strictly less than zero (violating EN 16931 `BR-27`).
    #[must_use]
    pub const fn is_negative(&self) -> bool {
        self.0.is_sign_negative() && !self.0.is_zero()
    }
}

impl fmt::Display for UnitPrice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for UnitPrice {
    type Err = SchemaError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_canonical_decimal(s, DecimalKind::UnitPrice, Self::MAX_SCALE, true).map(Self)
    }
}

impl TryFrom<Decimal> for UnitPrice {
    type Error = SchemaError;

    fn try_from(value: Decimal) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<UnitPrice> for Decimal {
    fn from(value: UnitPrice) -> Self {
        value.0
    }
}

impl Serialize for UnitPrice {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}

impl<'de> Deserialize<'de> for UnitPrice {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct UnitPriceVisitor;

        impl Visitor<'_> for UnitPriceVisitor {
            type Value = UnitPrice;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a canonical fixed-point UnitPrice decimal string with at most 8 decimal places")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                UnitPrice::from_str(v).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(UnitPriceVisitor)
    }
}

impl JsonSchema for UnitPrice {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("UnitPrice")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^-?(0|[1-9]\\d*)(\\.\\d{1,8})?$",
            "description": "Fixed-point item net unit price (EN 16931 BT-146) encoded as a canonical base-10 decimal string preserving exact caller scale up to 8 decimal places. Negative zero is rejected."
        })
    }
}

/// Fixed-point quantity (`BT-129`, `BT-149`) preserving exact caller scale up to 8 decimal places.
///
/// Signed to allow negative invoiced quantities (`BT-129`) on commercial invoices; Tier-1
/// validation enforces `base_quantity > 0` for `BT-149`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Quantity(Decimal);

impl Quantity {
    /// Maximum permitted fractional decimal places.
    pub const MAX_SCALE: u32 = 8;

    /// Constructs a [`Quantity`] from a [`Decimal`], rejecting scale > 8 and negative zero.
    pub fn new(value: Decimal) -> Result<Self, SchemaError> {
        validate_decimal(value, DecimalKind::Quantity, Self::MAX_SCALE, true).map(Self)
    }

    /// Returns the unit quantity `1` (scale 0), the EN 16931 default for `BT-149`.
    #[must_use]
    pub const fn one() -> Self {
        Self(Decimal::ONE)
    }

    /// Returns the underlying [`Decimal`].
    #[must_use]
    pub const fn as_decimal(&self) -> Decimal {
        self.0
    }

    /// Consumes `self` and returns the underlying [`Decimal`].
    #[must_use]
    pub const fn into_inner(self) -> Decimal {
        self.0
    }

    /// Returns the explicit fractional scale (`0..=8`).
    #[must_use]
    pub const fn scale(&self) -> u32 {
        self.0.scale()
    }

    /// Returns `true` if this quantity equals zero.
    #[must_use]
    pub const fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    /// Returns `true` if this quantity is strictly greater than zero.
    #[must_use]
    pub const fn is_positive(&self) -> bool {
        self.0.is_sign_positive() && !self.0.is_zero()
    }

    /// Returns `true` if this quantity is strictly less than zero.
    #[must_use]
    pub const fn is_negative(&self) -> bool {
        self.0.is_sign_negative() && !self.0.is_zero()
    }
}

impl fmt::Display for Quantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for Quantity {
    type Err = SchemaError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_canonical_decimal(s, DecimalKind::Quantity, Self::MAX_SCALE, true).map(Self)
    }
}

impl TryFrom<Decimal> for Quantity {
    type Error = SchemaError;

    fn try_from(value: Decimal) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<Quantity> for Decimal {
    fn from(value: Quantity) -> Self {
        value.0
    }
}

impl Serialize for Quantity {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}

impl<'de> Deserialize<'de> for Quantity {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct QuantityVisitor;

        impl Visitor<'_> for QuantityVisitor {
            type Value = Quantity;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(
                    "a canonical fixed-point Quantity decimal string with at most 8 decimal places",
                )
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Quantity::from_str(v).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(QuantityVisitor)
    }
}

impl JsonSchema for Quantity {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Quantity")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^-?(0|[1-9]\\d*)(\\.\\d{1,8})?$",
            "description": "Fixed-point quantity (EN 16931 BT-129 / BT-149) encoded as a canonical base-10 decimal string preserving exact caller scale up to 8 decimal places. Negative zero is rejected."
        })
    }
}

/// Non-negative fixed-point decimal percentage or VAT rate (`BT-119`, `BT-152`, `BT-96`, `BT-103`,
/// `BT-94`, `BT-101`, `BT-138`, `BT-143`), preserving exact caller scale up to 8 decimal places.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Rate(Decimal);

impl Rate {
    /// Maximum permitted fractional decimal places.
    pub const MAX_SCALE: u32 = 8;

    /// Constructs a [`Rate`] from a [`Decimal`], rejecting negative values, negative zero, and scale > 8.
    pub fn new(value: Decimal) -> Result<Self, SchemaError> {
        validate_decimal(value, DecimalKind::Rate, Self::MAX_SCALE, false).map(Self)
    }

    /// Returns `0` (scale 0).
    #[must_use]
    pub const fn zero() -> Self {
        Self(Decimal::ZERO)
    }

    /// Returns the underlying [`Decimal`] percentage value (e.g., `19.00` for 19%).
    #[must_use]
    pub const fn as_decimal(&self) -> Decimal {
        self.0
    }

    /// Consumes `self` and returns the underlying [`Decimal`].
    #[must_use]
    pub const fn into_inner(self) -> Decimal {
        self.0
    }

    /// Returns the explicit fractional scale (`0..=8`).
    #[must_use]
    pub const fn scale(&self) -> u32 {
        self.0.scale()
    }

    /// Returns `true` if this rate equals zero.
    #[must_use]
    pub const fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    /// Returns `true` if this rate is strictly greater than zero.
    #[must_use]
    pub const fn is_positive(&self) -> bool {
        !self.0.is_zero()
    }

    /// Converts this percentage rate to a multiplicative fraction (`rate / 100`).
    #[must_use]
    pub fn as_fraction(&self) -> Decimal {
        self.0 / Decimal::ONE_HUNDRED
    }
}

impl fmt::Display for Rate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for Rate {
    type Err = SchemaError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_canonical_decimal(s, DecimalKind::Rate, Self::MAX_SCALE, false).map(Self)
    }
}

impl TryFrom<Decimal> for Rate {
    type Error = SchemaError;

    fn try_from(value: Decimal) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<Rate> for Decimal {
    fn from(value: Rate) -> Self {
        value.0
    }
}

impl Serialize for Rate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}

impl<'de> Deserialize<'de> for Rate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RateVisitor;

        impl Visitor<'_> for RateVisitor {
            type Value = Rate;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a non-negative canonical fixed-point Rate decimal string with at most 8 decimal places")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Rate::from_str(v).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(RateVisitor)
    }
}

impl JsonSchema for Rate {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Rate")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^(0|[1-9]\\d*)(\\.\\d{1,8})?$",
            "description": "Non-negative fixed-point percentage or VAT rate (EN 16931 BT-119 / BT-152 / BT-96 / BT-103 / BT-94 / BT-101 / BT-138 / BT-143) encoded as a canonical base-10 decimal string up to 8 decimal places."
        })
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use rust_decimal::Decimal;

    use super::{Money, Quantity, Rate, UnitPrice};
    use crate::error::{DecimalKind, SchemaError};

    #[test]
    fn money_preserves_scale_on_json_roundtrip() {
        for raw in ["0", "0.0", "0.00", "1250.00", "19.5", "-42.75", "100"] {
            let json = format!("\"{raw}\"");
            let parsed: Money = serde_json::from_str(&json).expect("valid money string");
            let serialized = serde_json::to_string(&parsed).expect("serialize money");
            assert_eq!(serialized, json, "lossless round-trip failed for {raw}");
        }
    }

    #[test]
    fn money_rejects_json_numbers_and_excess_scale() {
        assert!(serde_json::from_str::<Money>("1250.00").is_err());
        assert!(serde_json::from_str::<Money>("100").is_err());

        for too_precise in ["10.005", "10.000", "-0.001", "0.123"] {
            let err = Money::from_str(too_precise).expect_err("must reject scale > 2");
            assert!(
                matches!(
                    err,
                    SchemaError::ScaleExceeded {
                        kind: DecimalKind::Money,
                        max_scale: 2,
                        ..
                    }
                ),
                "unexpected error for {too_precise}: {err:?}"
            );
        }
    }

    #[test]
    fn all_decimal_types_reject_negative_zero() {
        for neg_zero in ["-0", "-0.0", "-0.00", "-0.00000000"] {
            assert!(
                matches!(
                    Money::from_str(neg_zero),
                    Err(SchemaError::InvalidDecimal {
                        kind: DecimalKind::Money,
                        reason: "negative zero is not allowed",
                        ..
                    })
                ),
                "Money accepted negative zero: {neg_zero}"
            );
            assert!(
                matches!(
                    UnitPrice::from_str(neg_zero),
                    Err(SchemaError::InvalidDecimal {
                        kind: DecimalKind::UnitPrice,
                        reason: "negative zero is not allowed",
                        ..
                    })
                ),
                "UnitPrice accepted negative zero: {neg_zero}"
            );
            assert!(
                matches!(
                    Quantity::from_str(neg_zero),
                    Err(SchemaError::InvalidDecimal {
                        kind: DecimalKind::Quantity,
                        reason: "negative zero is not allowed",
                        ..
                    })
                ),
                "Quantity accepted negative zero: {neg_zero}"
            );
            assert!(
                matches!(
                    Rate::from_str(neg_zero),
                    Err(SchemaError::InvalidDecimal {
                        kind: DecimalKind::Rate,
                        reason: "negative zero is not allowed",
                        ..
                    })
                ),
                "Rate accepted negative zero: {neg_zero}"
            );
        }

        // Also reject programmatic rust_decimal negative zero.
        let mut neg_zero_dec = Decimal::ZERO;
        neg_zero_dec.set_sign_negative(true);
        assert!(Money::new(neg_zero_dec).is_err());
        assert!(UnitPrice::new(neg_zero_dec).is_err());
        assert!(Quantity::new(neg_zero_dec).is_err());
        assert!(Rate::new(neg_zero_dec).is_err());
    }

    #[test]
    fn decimal_parser_rejects_non_canonical_formats() {
        for bad in [
            "", " ", " 10.00", "10.00 ", "+10.00", "1e2", "1E-2", "00", "05.00", "-05.00", ".50",
            "10.", "10.0.0", "10,00", "-", "NaN", "Infinity",
        ] {
            assert!(
                Money::from_str(bad).is_err(),
                "Money should reject non-canonical input `{bad}`"
            );
            assert!(
                UnitPrice::from_str(bad).is_err(),
                "UnitPrice should reject non-canonical input `{bad}`"
            );
            assert!(
                Quantity::from_str(bad).is_err(),
                "Quantity should reject non-canonical input `{bad}`"
            );
            assert!(
                Rate::from_str(bad).is_err(),
                "Rate should reject non-canonical input `{bad}`"
            );
        }
    }

    #[test]
    fn money_rounding_uses_midpoint_away_from_zero_and_avoids_negative_zero() {
        let pos_half = Decimal::from_str_exact("10.005").expect("dec");
        assert_eq!(Money::from_decimal_rounded(pos_half).to_string(), "10.01");

        let neg_half = Decimal::from_str_exact("-10.005").expect("dec");
        assert_eq!(Money::from_decimal_rounded(neg_half).to_string(), "-10.01");

        let tiny_neg = Decimal::from_str_exact("-0.001").expect("dec");
        let rounded_zero = Money::from_decimal_rounded(tiny_neg);
        assert_eq!(rounded_zero.to_string(), "0.00");
        assert!(!rounded_zero.as_decimal().is_sign_negative());

        let zero_neg = Money::zero().checked_neg().expect("neg zero");
        assert_eq!(zero_neg.to_string(), "0.00");
    }

    #[test]
    fn unit_price_and_quantity_preserve_up_to_8_decimals_and_allow_signed() {
        let p = UnitPrice::from_str("0.12345678").expect("8 dp unit price");
        assert_eq!(p.scale(), 8);
        assert_eq!(p.to_string(), "0.12345678");
        assert!(!p.is_negative());

        let neg_p = UnitPrice::from_str("-5.25").expect("signed unit price for BR-27");
        assert!(neg_p.is_negative());

        assert!(matches!(
            UnitPrice::from_str("0.123456789"),
            Err(SchemaError::ScaleExceeded {
                kind: DecimalKind::UnitPrice,
                scale: 9,
                max_scale: 8,
            })
        ));

        let q = Quantity::from_str("-2.50000000").expect("signed 8 dp quantity");
        assert!(q.is_negative());
        assert_eq!(q.scale(), 8);
        assert_eq!(q.to_string(), "-2.50000000");

        assert!(matches!(
            Quantity::from_str("1.000000001"),
            Err(SchemaError::ScaleExceeded {
                kind: DecimalKind::Quantity,
                scale: 9,
                max_scale: 8,
            })
        ));
    }

    #[test]
    fn rate_rejects_negative_and_converts_to_fraction() {
        let r = Rate::from_str("19.00").expect("valid rate");
        assert_eq!(r.to_string(), "19.00");
        assert!(r.is_positive());
        assert_eq!(
            r.as_fraction(),
            Decimal::from_str_exact("0.19").expect("dec")
        );

        let zero = Rate::from_str("0").expect("zero rate");
        assert!(zero.is_zero());

        assert!(matches!(
            Rate::from_str("-19.00"),
            Err(SchemaError::NegativeValueNotAllowed {
                kind: DecimalKind::Rate,
                ..
            })
        ));
        assert!(matches!(
            Rate::from_str("0.123456789"),
            Err(SchemaError::ScaleExceeded {
                kind: DecimalKind::Rate,
                scale: 9,
                max_scale: 8,
            })
        ));
    }
}
