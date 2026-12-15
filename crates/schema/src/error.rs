//! Structured domain error types for the canonical EN 16931 schema crate.

use std::fmt;

use thiserror::Error;

/// Discriminator identifying which fixed-point decimal primitive failed validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecimalKind {
    /// Monetary amount (`Money`, max 2 decimal places per `BR-DEC-*`).
    Money,
    /// Item net unit price (`UnitPrice`, `BT-146`, max 8 decimal places).
    UnitPrice,
    /// Invoiced or price base quantity (`Quantity`, `BT-129`/`BT-149`, max 8 decimal places).
    Quantity,
    /// Non-negative percentage or VAT rate (`Rate`, `BT-119`/`BT-152`/`BT-96`/`BT-103`, max 8 decimal places).
    Rate,
}

impl fmt::Display for DecimalKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Money => f.write_str("Money"),
            Self::UnitPrice => f.write_str("UnitPrice"),
            Self::Quantity => f.write_str("Quantity"),
            Self::Rate => f.write_str("Rate"),
        }
    }
}

/// Errors produced when constructing, parsing, or exporting canonical EN 16931 schema types.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SchemaError {
    /// A fixed-point decimal string violated canonical base-10 formatting rules.
    #[error("invalid {kind} decimal string `{input}`: {reason}")]
    InvalidDecimal {
        /// Which decimal primitive rejected the input.
        kind: DecimalKind,
        /// The raw rejected string value.
        input: String,
        /// Explanation of the format violation.
        reason: &'static str,
    },

    /// A fixed-point decimal exceeded the maximum permitted fractional scale.
    #[error("{kind} scale {scale} exceeds maximum allowed scale {max_scale}")]
    ScaleExceeded {
        /// Which decimal primitive rejected the value.
        kind: DecimalKind,
        /// The actual scale of the input value.
        scale: u32,
        /// The maximum scale permitted for this type.
        max_scale: u32,
    },

    /// A negative value was supplied to a non-negative decimal primitive.
    #[error("{kind} must not be negative, got `{value}`")]
    NegativeValueNotAllowed {
        /// Which decimal primitive rejected the value.
        kind: DecimalKind,
        /// String representation of the rejected negative value.
        value: String,
    },

    /// A code value does not belong to the required EN 16931 code list or format.
    #[error("invalid {code_list} code `{value}`")]
    InvalidCode {
        /// Name and identifier of the EN 16931 code list.
        code_list: &'static str,
        /// The rejected code string.
        value: String,
    },

    /// A profile identifier string did not match any registered profile in [`crate::ProfileRegistry`].
    #[error("unknown profile identifier `{profile_id}`")]
    UnknownProfile {
        /// The unrecognized profile identifier string.
        profile_id: String,
    },

    /// The canonical invoice `schema_version` field is unsupported.
    #[error("unsupported canonical schema version `{version}` (expected `1.0`)")]
    UnsupportedSchemaVersion {
        /// The unrecognized schema version string.
        version: String,
    },

    /// Exporting the generated JSON Schema to a JSON value or string failed.
    #[error("failed to serialize JSON Schema: {0}")]
    JsonSchemaSerialization(String),
}
