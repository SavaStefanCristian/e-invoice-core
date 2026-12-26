//! Versioned EN 16931 Profile Registry decoupling canonical invoice semantics from
//! target XML syntaxes, CIUS overlays, and hybrid PDF/A-3b metadata.
//!
//! Profiles are immutable once released; regulatory upgrades register new [`ProfileId`]
//! variants rather than altering existing profile URNs or rules.

use std::fmt;
use std::str::FromStr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::codes::DocumentTypeCode;
use crate::error::SchemaError;

/// Target XML syntax binding for an e-invoice profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum XmlSyntax {
    /// UN/CEFACT Cross Industry Invoice (SCRDM CII D16B).
    #[serde(rename = "cii-d16b")]
    CiiD16b,
    /// OASIS Universal Business Language 2.1 (`Invoice` / `CreditNote`).
    #[serde(rename = "ubl-2.1")]
    Ubl21,
}

impl XmlSyntax {
    /// Returns the canonical syntax identifier string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CiiD16b => "cii-d16b",
            Self::Ubl21 => "ubl-2.1",
        }
    }
}

impl fmt::Display for XmlSyntax {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Profile-specific CIUS rule overlay dispatched by downstream Tier-1 validators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum ProfileOverlay {
    /// Base CEN EN 16931 rules only (includes Factur-X EN 16931).
    #[serde(rename = "en16931-core")]
    En16931Core,
    /// German CIUS XRechnung 3.0.x (`BR-DE-*` rules).
    #[serde(rename = "xrechnung-3.0")]
    XRechnung30,
    /// OpenPeppol BIS Billing 3.0 (`PEPPOL-EN16931-*` rules).
    #[serde(rename = "peppol-bis-3.0")]
    PeppolBis30,
}

/// Versioned profile identifier supported by `e-invoice-core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum ProfileId {
    /// Plain CEN EN 16931 over UN/CEFACT CII D16B (`en16931-cii`).
    #[serde(rename = "en16931-cii")]
    En16931Cii,
    /// Plain CEN EN 16931 over OASIS UBL 2.1 (`en16931-ubl`).
    #[serde(rename = "en16931-ubl")]
    En16931Ubl,
    /// Factur-X 1.09.2 / ZUGFeRD 2.5.2 EN 16931 profile (`facturx-1.09.2-en16931`).
    #[serde(rename = "facturx-1.09.2-en16931")]
    FacturX1092En16931,
    /// German CIUS XRechnung 3.0.2 over CII D16B (`xrechnung-3.0.2-cii`).
    #[serde(rename = "xrechnung-3.0.2-cii")]
    XRechnung302Cii,
    /// German CIUS XRechnung 3.0.2 over UBL 2.1 (`xrechnung-3.0.2-ubl`).
    #[serde(rename = "xrechnung-3.0.2-ubl")]
    XRechnung302Ubl,
    /// OpenPeppol BIS Billing 3.0 over UBL 2.1 (`peppol-bis-3.0`).
    #[serde(rename = "peppol-bis-3.0")]
    PeppolBis30,
}

impl ProfileId {
    /// Returns the canonical profile identifier string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::En16931Cii => "en16931-cii",
            Self::En16931Ubl => "en16931-ubl",
            Self::FacturX1092En16931 => "facturx-1.09.2-en16931",
            Self::XRechnung302Cii => "xrechnung-3.0.2-cii",
            Self::XRechnung302Ubl => "xrechnung-3.0.2-ubl",
            Self::PeppolBis30 => "peppol-bis-3.0",
        }
    }

    /// Returns the immutable [`ProfileSpec`] registered for this profile.
    #[must_use]
    pub const fn spec(self) -> &'static ProfileSpec {
        ProfileRegistry::get(self)
    }
}

impl fmt::Display for ProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProfileId {
    type Err = SchemaError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "en16931-cii" => Ok(Self::En16931Cii),
            "en16931-ubl" => Ok(Self::En16931Ubl),
            "facturx-1.09.2-en16931" => Ok(Self::FacturX1092En16931),
            "xrechnung-3.0.2-cii" => Ok(Self::XRechnung302Cii),
            "xrechnung-3.0.2-ubl" => Ok(Self::XRechnung302Ubl),
            "peppol-bis-3.0" => Ok(Self::PeppolBis30),
            other => Err(SchemaError::UnknownProfile {
                profile_id: other.to_owned(),
            }),
        }
    }
}

/// Hybrid PDF/A-3b XML attachment and Factur-X/ZUGFeRD XMP metadata specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HybridPdfSpec {
    /// Whether hybrid PDF/A-3b output is enabled by default for this profile.
    pub default_enabled: bool,
    /// Embedded XML filename inside the PDF/A-3b `/Filespec` (e.g., `"factur-x.xml"` or `"xrechnung.xml"`).
    pub embedded_filename: &'static str,
    /// PDF/A-3 `/AFRelationship` name without leading slash (e.g., `"Alternative"`).
    pub af_relationship: &'static str,
    /// Factur-X XMP `fx:ConformanceLevel` value (e.g., `"EN 16931"` or `"XRECHNUNG"`).
    pub conformance_level: &'static str,
    /// Factur-X XMP `fx:Version` value (e.g., `"1.0"` or `"3.0"`).
    pub fx_version: &'static str,
}

/// Immutable specification for a registered e-invoice profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProfileSpec {
    /// Canonical versioned profile identifier.
    pub id: ProfileId,
    /// Target XML syntax binding (`CII D16B` or `UBL 2.1`).
    pub syntax: XmlSyntax,
    /// CIUS compliance rule overlay applied during validation.
    pub overlay: ProfileOverlay,
    /// EN 16931 `BT-24` Specification / Customization identifier URN.
    pub customization_id: &'static str,
    /// Optional EN 16931 `BT-23` Business process / Profile identifier URN.
    pub default_profile_id: Option<&'static str>,
    /// Hybrid PDF/A-3b packaging configuration (`Some` for CII profiles, `None` for UBL profiles).
    pub hybrid_config: Option<HybridPdfSpec>,
    /// Pinned KoSIT Validator scenario `<name>` for invoices (and CII credit notes).
    pub kosit_scenario_id: &'static str,
    /// Optional KoSIT Validator scenario `<name>` override for UBL `CreditNote` (`BT-3 = 381`).
    pub kosit_credit_note_scenario_id: Option<&'static str>,
}

impl ProfileSpec {
    /// Returns the expected KoSIT scenario `<name>` for the given [`DocumentTypeCode`].
    #[must_use]
    pub const fn kosit_scenario_for(&self, doc_type: DocumentTypeCode) -> &'static str {
        if doc_type.is_credit_note()
            && let Some(cn) = self.kosit_credit_note_scenario_id
        {
            return cn;
        }
        self.kosit_scenario_id
    }

    /// Returns `true` if this profile supports hybrid PDF/A-3b XML embedding.
    #[must_use]
    pub const fn supports_hybrid_pdf(&self) -> bool {
        self.hybrid_config.is_some()
    }

    /// Returns `true` if hybrid PDF/A-3b output is enabled by default for this profile.
    #[must_use]
    pub const fn hybrid_pdf_by_default(&self) -> bool {
        match self.hybrid_config {
            Some(cfg) => cfg.default_enabled,
            None => false,
        }
    }
}

const SPEC_EN16931_CII: ProfileSpec = ProfileSpec {
    id: ProfileId::En16931Cii,
    syntax: XmlSyntax::CiiD16b,
    overlay: ProfileOverlay::En16931Core,
    customization_id: "urn:cen.eu:en16931:2017",
    default_profile_id: None,
    hybrid_config: Some(HybridPdfSpec {
        default_enabled: false,
        embedded_filename: "factur-x.xml",
        af_relationship: "Alternative",
        conformance_level: "EN 16931",
        fx_version: "1.0",
    }),
    kosit_scenario_id: "EN16931 (CII)",
    kosit_credit_note_scenario_id: None,
};

const SPEC_EN16931_UBL: ProfileSpec = ProfileSpec {
    id: ProfileId::En16931Ubl,
    syntax: XmlSyntax::Ubl21,
    overlay: ProfileOverlay::En16931Core,
    customization_id: "urn:cen.eu:en16931:2017",
    default_profile_id: None,
    hybrid_config: None,
    kosit_scenario_id: "EN16931 (UBL Invoice)",
    kosit_credit_note_scenario_id: Some("EN16931 (UBL CreditNote)"),
};

const SPEC_FACTURX_1_09_2_EN16931: ProfileSpec = ProfileSpec {
    id: ProfileId::FacturX1092En16931,
    syntax: XmlSyntax::CiiD16b,
    overlay: ProfileOverlay::En16931Core,
    customization_id: "urn:cen.eu:en16931:2017",
    default_profile_id: None,
    hybrid_config: Some(HybridPdfSpec {
        default_enabled: true,
        embedded_filename: "factur-x.xml",
        af_relationship: "Alternative",
        conformance_level: "EN 16931",
        fx_version: "1.0",
    }),
    kosit_scenario_id: "ZUGFeRD 2.5.2/Factur-X 1.09.2 - Comfort (EN16931)",
    kosit_credit_note_scenario_id: None,
};

const SPEC_XRECHNUNG_3_0_2_CII: ProfileSpec = ProfileSpec {
    id: ProfileId::XRechnung302Cii,
    syntax: XmlSyntax::CiiD16b,
    overlay: ProfileOverlay::XRechnung30,
    customization_id: "urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0",
    default_profile_id: Some("urn:fdc:peppol.eu:2017:poacc:billing:01:1.0"),
    hybrid_config: Some(HybridPdfSpec {
        default_enabled: false,
        embedded_filename: "xrechnung.xml",
        af_relationship: "Alternative",
        conformance_level: "XRECHNUNG",
        fx_version: "3.0",
    }),
    kosit_scenario_id: "EN16931 XRechnung (CII)",
    kosit_credit_note_scenario_id: None,
};

const SPEC_XRECHNUNG_3_0_2_UBL: ProfileSpec = ProfileSpec {
    id: ProfileId::XRechnung302Ubl,
    syntax: XmlSyntax::Ubl21,
    overlay: ProfileOverlay::XRechnung30,
    customization_id: "urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0",
    default_profile_id: Some("urn:fdc:peppol.eu:2017:poacc:billing:01:1.0"),
    hybrid_config: None,
    kosit_scenario_id: "EN16931 XRechnung (UBL Invoice)",
    kosit_credit_note_scenario_id: Some("EN16931 XRechnung (UBL CreditNote)"),
};

const SPEC_PEPPOL_BIS_3_0: ProfileSpec = ProfileSpec {
    id: ProfileId::PeppolBis30,
    syntax: XmlSyntax::Ubl21,
    overlay: ProfileOverlay::PeppolBis30,
    customization_id: "urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0",
    default_profile_id: Some("urn:fdc:peppol.eu:2017:poacc:billing:01:1.0"),
    hybrid_config: None,
    kosit_scenario_id: "Peppol Billing BIS 3 - UBL Invoice",
    kosit_credit_note_scenario_id: Some("Peppol Billing BIS 3 - UBL CreditNote"),
};

const ALL_PROFILES: &[ProfileSpec] = &[
    SPEC_EN16931_CII,
    SPEC_EN16931_UBL,
    SPEC_FACTURX_1_09_2_EN16931,
    SPEC_XRECHNUNG_3_0_2_CII,
    SPEC_XRECHNUNG_3_0_2_UBL,
    SPEC_PEPPOL_BIS_3_0,
];

/// Immutable registry of all supported e-invoice profiles.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProfileRegistry;

impl ProfileRegistry {
    /// Returns every registered [`ProfileSpec`] in deterministic order.
    #[must_use]
    pub const fn all() -> &'static [ProfileSpec] {
        ALL_PROFILES
    }

    /// Returns the [`ProfileSpec`] for a strongly typed [`ProfileId`].
    #[must_use]
    pub const fn get(id: ProfileId) -> &'static ProfileSpec {
        match id {
            ProfileId::En16931Cii => &SPEC_EN16931_CII,
            ProfileId::En16931Ubl => &SPEC_EN16931_UBL,
            ProfileId::FacturX1092En16931 => &SPEC_FACTURX_1_09_2_EN16931,
            ProfileId::XRechnung302Cii => &SPEC_XRECHNUNG_3_0_2_CII,
            ProfileId::XRechnung302Ubl => &SPEC_XRECHNUNG_3_0_2_UBL,
            ProfileId::PeppolBis30 => &SPEC_PEPPOL_BIS_3_0,
        }
    }

    /// Resolves a raw profile identifier string (e.g., from CLI flags) to its [`ProfileSpec`].
    pub fn lookup(raw_id: &str) -> Result<&'static ProfileSpec, SchemaError> {
        let id = ProfileId::from_str(raw_id)?;
        Ok(Self::get(id))
    }

    /// Detects the registered [`ProfileId`] matching a given [`XmlSyntax`] and raw EN 16931
    /// `BT-24` customization identifier URN.
    ///
    /// For standalone CII XML carrying `"urn:cen.eu:en16931:2017"` (shared by both
    /// [`ProfileId::En16931Cii`] and [`ProfileId::FacturX1092En16931`]), this returns
    /// `Some(ProfileId::En16931Cii)`. Returns `None` for unrecognized CIUS or extension URNs.
    #[must_use]
    pub fn detect_for_syntax(syntax: XmlSyntax, customization_id: &str) -> Option<ProfileId> {
        let trimmed = customization_id.trim();
        for spec in ALL_PROFILES {
            if spec.syntax == syntax && spec.customization_id == trimmed {
                return Some(spec.id);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::{ProfileId, ProfileOverlay, ProfileRegistry, XmlSyntax};
    use crate::codes::DocumentTypeCode;
    use crate::error::SchemaError;

    #[test]
    fn registry_contains_all_six_spec_profiles_with_exact_urns() {
        let all = ProfileRegistry::all();
        assert_eq!(all.len(), 6);

        for spec in all {
            assert_eq!(ProfileRegistry::get(spec.id), spec);
            assert_eq!(spec.id.spec(), spec);

            let looked_up = ProfileRegistry::lookup(spec.id.as_str()).expect("lookup by id");
            assert_eq!(looked_up, spec);

            // JSON round-trip of ProfileId
            let json = serde_json::to_string(&spec.id).expect("serialize profile id");
            let parsed: ProfileId = serde_json::from_str(&json).expect("deserialize profile id");
            assert_eq!(parsed, spec.id);
            assert_eq!(
                ProfileId::from_str(spec.id.as_str()).expect("from_str"),
                spec.id
            );
        }

        let fx = ProfileRegistry::get(ProfileId::FacturX1092En16931);
        assert_eq!(fx.syntax, XmlSyntax::CiiD16b);
        assert_eq!(fx.customization_id, "urn:cen.eu:en16931:2017");
        assert_eq!(fx.default_profile_id, None);
        assert!(fx.supports_hybrid_pdf());
        assert!(fx.hybrid_pdf_by_default());
        let fx_pdf = fx.hybrid_config.expect("factur-x hybrid config");
        assert_eq!(fx_pdf.embedded_filename, "factur-x.xml");
        assert_eq!(fx_pdf.af_relationship, "Alternative");
        assert_eq!(fx_pdf.conformance_level, "EN 16931");
        assert_eq!(fx_pdf.fx_version, "1.0");

        let xr_cii = ProfileRegistry::get(ProfileId::XRechnung302Cii);
        assert_eq!(xr_cii.syntax, XmlSyntax::CiiD16b);
        assert_eq!(xr_cii.overlay, ProfileOverlay::XRechnung30);
        assert_eq!(
            xr_cii.customization_id,
            "urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0"
        );
        assert_eq!(
            xr_cii.default_profile_id,
            Some("urn:fdc:peppol.eu:2017:poacc:billing:01:1.0")
        );
        assert!(xr_cii.supports_hybrid_pdf());
        assert!(!xr_cii.hybrid_pdf_by_default());
        let xr_pdf = xr_cii.hybrid_config.expect("xrechnung cii hybrid config");
        assert_eq!(xr_pdf.embedded_filename, "xrechnung.xml");
        assert_eq!(xr_pdf.conformance_level, "XRECHNUNG");
        assert_eq!(xr_pdf.fx_version, "3.0");

        let xr_ubl = ProfileRegistry::get(ProfileId::XRechnung302Ubl);
        assert_eq!(xr_ubl.syntax, XmlSyntax::Ubl21);
        assert!(!xr_ubl.supports_hybrid_pdf());
        assert_eq!(
            xr_ubl.kosit_scenario_for(DocumentTypeCode::CommercialInvoice),
            "EN16931 XRechnung (UBL Invoice)"
        );
        assert_eq!(
            xr_ubl.kosit_scenario_for(DocumentTypeCode::CreditNote),
            "EN16931 XRechnung (UBL CreditNote)"
        );

        let peppol = ProfileRegistry::get(ProfileId::PeppolBis30);
        assert_eq!(peppol.syntax, XmlSyntax::Ubl21);
        assert_eq!(peppol.overlay, ProfileOverlay::PeppolBis30);
        assert_eq!(
            peppol.customization_id,
            "urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0"
        );
        assert!(!peppol.supports_hybrid_pdf());
        assert_eq!(
            peppol.kosit_scenario_for(DocumentTypeCode::CommercialInvoice),
            "Peppol Billing BIS 3 - UBL Invoice"
        );
        assert_eq!(
            peppol.kosit_scenario_for(DocumentTypeCode::CreditNote),
            "Peppol Billing BIS 3 - UBL CreditNote"
        );
    }

    #[test]
    fn unknown_profile_returns_typed_error() {
        let err = ProfileRegistry::lookup("xrechnung-2.3-cii").expect_err("unknown profile");
        assert_eq!(
            err,
            SchemaError::UnknownProfile {
                profile_id: "xrechnung-2.3-cii".to_owned(),
            }
        );
    }

    #[test]
    fn detect_for_syntax_maps_all_registered_urns_and_returns_none_for_unknown() {
        assert_eq!(
            ProfileRegistry::detect_for_syntax(XmlSyntax::CiiD16b, "urn:cen.eu:en16931:2017"),
            Some(ProfileId::En16931Cii)
        );
        assert_eq!(
            ProfileRegistry::detect_for_syntax(
                XmlSyntax::CiiD16b,
                "urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0"
            ),
            Some(ProfileId::XRechnung302Cii)
        );
        assert_eq!(
            ProfileRegistry::detect_for_syntax(XmlSyntax::Ubl21, "urn:cen.eu:en16931:2017"),
            Some(ProfileId::En16931Ubl)
        );
        assert_eq!(
            ProfileRegistry::detect_for_syntax(
                XmlSyntax::Ubl21,
                "urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0"
            ),
            Some(ProfileId::XRechnung302Ubl)
        );
        assert_eq!(
            ProfileRegistry::detect_for_syntax(
                XmlSyntax::Ubl21,
                "urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0"
            ),
            Some(ProfileId::PeppolBis30)
        );
        // Peppol URN on CII syntax does not match any registered CII profile.
        assert_eq!(
            ProfileRegistry::detect_for_syntax(
                XmlSyntax::CiiD16b,
                "urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0"
            ),
            None
        );
        // Unrecognized CIUS / extension profile returns None.
        assert_eq!(
            ProfileRegistry::detect_for_syntax(
                XmlSyntax::CiiD16b,
                "urn:cen.eu:en16931:2017#conformant#urn:factur-x.eu:1p0:extended"
            ),
            None
        );
    }
}
