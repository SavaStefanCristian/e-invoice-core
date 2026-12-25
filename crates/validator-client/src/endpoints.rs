//! Oracle endpoint configuration and profile-to-daemon routing.
//!
//! KoSIT daemons are isolated per ruleset bundle (`kosit-xrechnung` vs `kosit-facturx` vs
//! `kosit-peppol`) to avoid scenario matcher collisions on `urn:cen.eu:en16931:2017`.

use std::env;

use e_invoice_schema::ProfileId;

use crate::error::OracleError;

/// Default base URL for the local EN 16931 + XRechnung 3.0.2 KoSIT daemon.
pub const DEFAULT_KOSIT_XRECHNUNG_URL: &str = "http://127.0.0.1:8081";

/// Default base URL for the local Factur-X 1.09.2 / ZUGFeRD 2.5.2 KoSIT daemon.
pub const DEFAULT_KOSIT_FACTURX_URL: &str = "http://127.0.0.1:8082";

/// Default base URL for the local Peppol BIS Billing 3.0 KoSIT daemon.
pub const DEFAULT_KOSIT_PEPPOL_URL: &str = "http://127.0.0.1:8083";

/// Default base URL for the local `veraPDF` REST service.
pub const DEFAULT_VERAPDF_URL: &str = "http://127.0.0.1:8084";

/// Environment variable overriding [`OracleEndpoints::kosit_xrechnung_url`].
pub const ENV_KOSIT_XRECHNUNG_URL: &str = "KOSIT_XRECHNUNG_URL";

/// Environment variable overriding [`OracleEndpoints::kosit_facturx_url`].
pub const ENV_KOSIT_FACTURX_URL: &str = "KOSIT_FACTURX_URL";

/// Environment variable overriding [`OracleEndpoints::kosit_peppol_url`].
pub const ENV_KOSIT_PEPPOL_URL: &str = "KOSIT_PEPPOL_URL";

/// Environment variable overriding [`OracleEndpoints::verapdf_url`].
pub const ENV_VERAPDF_URL: &str = "VERAPDF_URL";

/// Validates and normalizes an HTTP(S) base URL by trimming whitespace and trailing slashes.
pub(crate) fn normalize_base_url(raw: &str) -> Result<String, OracleError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(OracleError::InvalidBaseUrl {
            url: raw.to_owned(),
            reason: "base URL must not be empty",
        });
    }

    let rest = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .ok_or_else(|| OracleError::InvalidBaseUrl {
            url: raw.to_owned(),
            reason: "base URL must start with `http://` or `https://`",
        })?;

    if rest.trim_matches('/').is_empty() {
        return Err(OracleError::InvalidBaseUrl {
            url: raw.to_owned(),
            reason: "base URL must include a host",
        });
    }

    Ok(trimmed.trim_end_matches('/').to_owned())
}

/// Configured base URLs for local KoSIT and `veraPDF` compliance oracle services.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OracleEndpoints {
    /// Base URL for the EN 16931 (CII/UBL) and XRechnung 3.0.2 (CII/UBL) KoSIT daemon.
    pub kosit_xrechnung_url: String,

    /// Base URL for the Factur-X 1.09.2 / ZUGFeRD 2.5.2 KoSIT daemon.
    pub kosit_facturx_url: String,

    /// Base URL for the Peppol BIS Billing 3.0 KoSIT daemon (defaults to
    /// `Some("http://127.0.0.1:8083")`; may be set to `None` to disable Peppol routing).
    pub kosit_peppol_url: Option<String>,

    /// Base URL for the `veraPDF` REST service.
    pub verapdf_url: String,
}

impl Default for OracleEndpoints {
    fn default() -> Self {
        Self::local_defaults()
    }
}

impl OracleEndpoints {
    /// Returns the local Docker Compose default loopback endpoints (`:8081`–`:8084`).
    #[must_use]
    pub fn local_defaults() -> Self {
        Self {
            kosit_xrechnung_url: DEFAULT_KOSIT_XRECHNUNG_URL.to_owned(),
            kosit_facturx_url: DEFAULT_KOSIT_FACTURX_URL.to_owned(),
            kosit_peppol_url: Some(DEFAULT_KOSIT_PEPPOL_URL.to_owned()),
            verapdf_url: DEFAULT_VERAPDF_URL.to_owned(),
        }
    }

    /// Reads oracle endpoints from environment variables, falling back to [`Self::local_defaults`].
    ///
    /// Reads `KOSIT_XRECHNUNG_URL`, `KOSIT_FACTURX_URL`, `KOSIT_PEPPOL_URL`, and `VERAPDF_URL`.
    /// Blank or whitespace-only values are ignored.
    #[must_use]
    pub fn from_env() -> Self {
        let mut endpoints = Self::local_defaults();

        if let Some(url) = non_empty_env(ENV_KOSIT_XRECHNUNG_URL) {
            endpoints.kosit_xrechnung_url = url;
        }
        if let Some(url) = non_empty_env(ENV_KOSIT_FACTURX_URL) {
            endpoints.kosit_facturx_url = url;
        }
        if let Some(url) = non_empty_env(ENV_KOSIT_PEPPOL_URL) {
            endpoints.kosit_peppol_url = Some(url);
        }
        if let Some(url) = non_empty_env(ENV_VERAPDF_URL) {
            endpoints.verapdf_url = url;
        }

        endpoints
    }

    /// Configures an explicit Peppol BIS 3.0 KoSIT daemon base URL.
    #[must_use]
    pub fn with_peppol_url(mut self, url: impl Into<String>) -> Self {
        self.kosit_peppol_url = Some(url.into());
        self
    }

    /// Resolves the KoSIT daemon base URL responsible for validating `profile`.
    ///
    /// Routes `FacturX1092En16931` to the isolated Factur-X daemon and `PeppolBis30` to the
    /// optional Peppol daemon (returning [`OracleError::EndpointNotConfigured`] if unset).
    pub fn kosit_url_for(&self, profile: ProfileId) -> Result<&str, OracleError> {
        match profile {
            ProfileId::En16931Cii
            | ProfileId::En16931Ubl
            | ProfileId::XRechnung302Cii
            | ProfileId::XRechnung302Ubl => Ok(self.kosit_xrechnung_url.as_str()),
            ProfileId::FacturX1092En16931 => Ok(self.kosit_facturx_url.as_str()),
            ProfileId::PeppolBis30 => self
                .kosit_peppol_url
                .as_deref()
                .filter(|u| !u.trim().is_empty())
                .ok_or(OracleError::EndpointNotConfigured { profile }),
        }
    }
}

fn non_empty_env(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use e_invoice_schema::ProfileId;

    use super::{
        DEFAULT_KOSIT_FACTURX_URL, DEFAULT_KOSIT_PEPPOL_URL, DEFAULT_KOSIT_XRECHNUNG_URL,
        OracleEndpoints, normalize_base_url,
    };
    use crate::error::OracleError;

    #[test]
    fn normalize_base_url_trims_slashes_and_rejects_invalid_schemes() {
        assert_eq!(
            normalize_base_url("http://127.0.0.1:8081/").expect("valid http"),
            "http://127.0.0.1:8081"
        );
        assert_eq!(
            normalize_base_url("  https://oracle.example.invalid/// ").expect("valid https"),
            "https://oracle.example.invalid"
        );
        assert!(matches!(
            normalize_base_url(""),
            Err(OracleError::InvalidBaseUrl { .. })
        ));
        assert!(matches!(
            normalize_base_url("ftp://127.0.0.1:8081"),
            Err(OracleError::InvalidBaseUrl { .. })
        ));
        assert!(matches!(
            normalize_base_url("http:///"),
            Err(OracleError::InvalidBaseUrl { .. })
        ));
    }

    #[test]
    fn routes_profiles_to_isolated_kosit_daemons_and_handles_unconfigured_peppol() {
        let endpoints = OracleEndpoints::local_defaults();

        assert_eq!(
            endpoints
                .kosit_url_for(ProfileId::En16931Cii)
                .expect("en16931-cii"),
            DEFAULT_KOSIT_XRECHNUNG_URL
        );
        assert_eq!(
            endpoints
                .kosit_url_for(ProfileId::En16931Ubl)
                .expect("en16931-ubl"),
            DEFAULT_KOSIT_XRECHNUNG_URL
        );
        assert_eq!(
            endpoints
                .kosit_url_for(ProfileId::XRechnung302Cii)
                .expect("xr-cii"),
            DEFAULT_KOSIT_XRECHNUNG_URL
        );
        assert_eq!(
            endpoints
                .kosit_url_for(ProfileId::XRechnung302Ubl)
                .expect("xr-ubl"),
            DEFAULT_KOSIT_XRECHNUNG_URL
        );
        assert_eq!(
            endpoints
                .kosit_url_for(ProfileId::FacturX1092En16931)
                .expect("facturx"),
            DEFAULT_KOSIT_FACTURX_URL
        );

        assert_eq!(
            endpoints
                .kosit_url_for(ProfileId::PeppolBis30)
                .expect("default peppol"),
            DEFAULT_KOSIT_PEPPOL_URL
        );

        let custom_peppol = endpoints.clone().with_peppol_url("http://127.0.0.1:9083");
        assert_eq!(
            custom_peppol
                .kosit_url_for(ProfileId::PeppolBis30)
                .expect("custom peppol"),
            "http://127.0.0.1:9083"
        );

        let mut without_peppol = endpoints;
        without_peppol.kosit_peppol_url = None;
        assert!(matches!(
            without_peppol.kosit_url_for(ProfileId::PeppolBis30),
            Err(OracleError::EndpointNotConfigured {
                profile: ProfileId::PeppolBis30
            })
        ));
    }
}
