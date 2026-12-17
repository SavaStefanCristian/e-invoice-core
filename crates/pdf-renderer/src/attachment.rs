//! Embedded XML attachment metadata for ISO 19005-3 PDF/A-3b hybrid e-invoices
//! (Factur-X 1.09.2 / ZUGFeRD 2.5.2 / XRechnung 3.0.2 CII / EN 16931 CII).

use e_invoice_schema::{CompiledXml, HybridPdfSpec, ProfileId, ProfileSpec};

use crate::error::RenderError;

/// Validated XML attachment and Factur-X/ZUGFeRD XMP metadata descriptor (`SPEC.md` §7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedXmlAsset {
    /// Embedded filename inside the PDF `/Filespec` (`/F`, `/UF`) and XMP `fx:DocumentFileName`
    /// (e.g., `"factur-x.xml"` or `"xrechnung.xml"`).
    pub filename: String,
    /// Raw UTF-8 EN 16931 CII XML payload bytes.
    pub xml_bytes: Vec<u8>,
    /// PDF/A-3 `/AFRelationship` name without leading slash (e.g., `"Alternative"` or `"Data"`).
    pub af_relationship: String,
    /// Factur-X XMP `fx:ConformanceLevel` value (e.g., `"EN 16931"` or `"XRECHNUNG"`).
    pub conformance_level: String,
    /// Factur-X XMP `fx:Version` value (e.g., `"1.0"` or `"3.0"`).
    pub fx_version: String,
    /// Human-readable `/Desc` string attached to the PDF `/Filespec` dictionary.
    pub description: String,
}

impl EmbeddedXmlAsset {
    /// Builds an [`EmbeddedXmlAsset`] directly from a [`CompiledXml`] payload and its
    /// registered [`ProfileSpec`].
    ///
    /// Profiles without a [`HybridPdfSpec`] (all UBL 2.1 profiles) are rejected with
    /// [`RenderError::HybridPdfUnsupported`].
    pub fn from_compiled_xml(
        compiled: &CompiledXml,
        profile: &ProfileSpec,
    ) -> Result<Self, RenderError> {
        if compiled.profile != profile.id {
            return Err(RenderError::InvalidEmbeddedXml {
                field: "profile",
                reason: format!(
                    "compiled XML profile `{}` does not match profile spec `{}`",
                    compiled.profile, profile.id
                ),
            });
        }
        Self::from_hybrid_spec(
            profile.id,
            profile.hybrid_config,
            compiled.xml_bytes.clone(),
        )
    }

    /// Builds an [`EmbeddedXmlAsset`] from an optional [`HybridPdfSpec`] and raw XML bytes.
    pub fn from_hybrid_spec(
        profile: ProfileId,
        hybrid_spec: Option<HybridPdfSpec>,
        xml_bytes: Vec<u8>,
    ) -> Result<Self, RenderError> {
        let Some(spec) = hybrid_spec else {
            return Err(RenderError::HybridPdfUnsupported { profile });
        };

        let asset = Self {
            filename: spec.embedded_filename.to_owned(),
            xml_bytes,
            af_relationship: spec.af_relationship.to_owned(),
            conformance_level: spec.conformance_level.to_owned(),
            fx_version: spec.fx_version.to_owned(),
            description: format!("{} e-invoice XML ({})", spec.conformance_level, profile),
        };
        asset.validate()?;
        Ok(asset)
    }

    /// Validates all required PDF/A-3b attachment and Factur-X XMP metadata invariants.
    pub fn validate(&self) -> Result<(), RenderError> {
        if self.filename.trim().is_empty()
            || !self.filename.is_ascii()
            || self.filename.contains(['/', '\\', '\0'])
        {
            return Err(RenderError::InvalidEmbeddedXml {
                field: "filename",
                reason: "embedded XML filename must be a non-empty ASCII filename without path separators".to_owned(),
            });
        }
        if self.xml_bytes.is_empty() {
            return Err(RenderError::InvalidEmbeddedXml {
                field: "xml_bytes",
                reason: "embedded XML payload must not be empty".to_owned(),
            });
        }
        if std::str::from_utf8(&self.xml_bytes).is_err() {
            return Err(RenderError::InvalidEmbeddedXml {
                field: "xml_bytes",
                reason: "embedded XML payload must be valid UTF-8".to_owned(),
            });
        }
        if !matches!(
            self.af_relationship.as_str(),
            "Source" | "Data" | "Alternative" | "Supplement" | "Unspecified"
        ) {
            return Err(RenderError::InvalidEmbeddedXml {
                field: "af_relationship",
                reason: format!(
                    "unsupported PDF/A-3 AFRelationship `{}` (expected Source, Data, Alternative, Supplement, or Unspecified)",
                    self.af_relationship
                ),
            });
        }
        if self.conformance_level.trim().is_empty() {
            return Err(RenderError::InvalidEmbeddedXml {
                field: "conformance_level",
                reason: "fx:ConformanceLevel must not be empty".to_owned(),
            });
        }
        if self.fx_version.trim().is_empty() {
            return Err(RenderError::InvalidEmbeddedXml {
                field: "fx_version",
                reason: "fx:Version must not be empty".to_owned(),
            });
        }
        Ok(())
    }
}
