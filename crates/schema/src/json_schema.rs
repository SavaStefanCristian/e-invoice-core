//! JSON Schema export for the canonical EN 16931 [`Invoice`] document.

use schemars::{Schema, schema_for};
use serde_json::Value;

use crate::error::SchemaError;
use crate::invoice::Invoice;

/// Generates the JSON Schema for the canonical EN 16931 [`Invoice`] model.
#[must_use]
pub fn invoice_json_schema() -> Schema {
    schema_for!(Invoice)
}

/// Exports the canonical EN 16931 [`Invoice`] JSON Schema as a [`serde_json::Value`].
pub fn invoice_json_schema_value() -> Result<Value, SchemaError> {
    serde_json::to_value(invoice_json_schema())
        .map_err(|e| SchemaError::JsonSchemaSerialization(e.to_string()))
}

/// Exports the canonical EN 16931 [`Invoice`] JSON Schema as a pretty-printed JSON string.
pub fn invoice_json_schema_pretty() -> Result<String, SchemaError> {
    serde_json::to_string_pretty(&invoice_json_schema())
        .map_err(|e| SchemaError::JsonSchemaSerialization(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::{invoice_json_schema_pretty, invoice_json_schema_value};

    #[test]
    fn exported_json_schema_is_valid_and_enforces_string_decimals() {
        let pretty = invoice_json_schema_pretty().expect("pretty json schema");
        let parsed: serde_json::Value = serde_json::from_str(&pretty).expect("valid json");
        let value = invoice_json_schema_value().expect("value json schema");
        assert_eq!(parsed, value);

        assert!(value.get("$schema").and_then(|v| v.as_str()).is_some());
        assert_eq!(value.get("title").and_then(|v| v.as_str()), Some("Invoice"));
        assert_eq!(
            value.get("additionalProperties").and_then(|v| v.as_bool()),
            Some(false)
        );

        let defs = value
            .get("$defs")
            .and_then(|v| v.as_object())
            .expect("$defs object");

        for decimal_def in ["Money", "UnitPrice", "Quantity", "Rate"] {
            let def = defs
                .get(decimal_def)
                .unwrap_or_else(|| panic!("missing $defs.{decimal_def}"));
            assert_eq!(
                def.get("type").and_then(|v| v.as_str()),
                Some("string"),
                "{decimal_def} must be encoded as JSON string in schema"
            );
            assert!(
                def.get("pattern").and_then(|v| v.as_str()).is_some(),
                "{decimal_def} must declare a canonical regex pattern"
            );
        }

        // Verify ISO 8601 calendar date fields emit string + date format schemas.
        let props = value
            .get("properties")
            .and_then(|v| v.as_object())
            .expect("root properties object");

        let issue_date = props.get("issue_date").expect("issue_date property");
        assert_eq!(
            issue_date.get("type").and_then(|v| v.as_str()),
            Some("string"),
            "issue_date must have type string"
        );
        assert_eq!(
            issue_date.get("format").and_then(|v| v.as_str()),
            Some("date"),
            "issue_date must have format date"
        );

        for opt_date_field in ["due_date", "delivery_date"] {
            let prop = props
                .get(opt_date_field)
                .unwrap_or_else(|| panic!("missing {opt_date_field} property"));
            let has_string_date = prop
                .get("type")
                .and_then(|v| v.as_array())
                .is_some_and(|arr| arr.iter().any(|t| t.as_str() == Some("string")))
                && prop.get("format").and_then(|v| v.as_str()) == Some("date");
            assert!(
                has_string_date,
                "{opt_date_field} must emit nullable string date schema, got: {prop}"
            );
        }
    }
}
