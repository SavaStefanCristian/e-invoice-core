//! Profile-routing facade combining KoSIT and `veraPDF` oracle clients over a shared HTTP pool.

use std::time::Duration;

use e_invoice_schema::{ProfileId, ValidationReport};

use crate::endpoints::OracleEndpoints;
use crate::error::OracleError;
use crate::kosit::{
    DEFAULT_CONNECT_TIMEOUT, DEFAULT_REQUEST_TIMEOUT, KositClient, KositValidationResult,
};
use crate::resolver::XPathResolver;
use crate::verapdf::{VeraPdfClient, VeraPdfValidationResult};

/// Unified compliance oracle client routing requests to the appropriate KoSIT daemon per
/// [`ProfileId`] and exposing the `veraPDF` REST client for PDF/A-3b verification.
#[derive(Debug, Clone)]
pub struct OracleClient {
    endpoints: OracleEndpoints,
    http: reqwest::blocking::Client,
}

impl OracleClient {
    /// Constructs an [`OracleClient`] from explicit [`OracleEndpoints`] with default timeouts.
    pub fn new(endpoints: OracleEndpoints) -> Result<Self, OracleError> {
        Self::with_timeout(endpoints, DEFAULT_REQUEST_TIMEOUT)
    }

    /// Constructs an [`OracleClient`] with an explicit per-request timeout.
    pub fn with_timeout(
        endpoints: OracleEndpoints,
        timeout: Duration,
    ) -> Result<Self, OracleError> {
        let http = reqwest::blocking::Client::builder()
            .connect_timeout(DEFAULT_CONNECT_TIMEOUT)
            .timeout(timeout)
            .build()
            .map_err(OracleError::HttpClientInit)?;
        Ok(Self { endpoints, http })
    }

    /// Constructs an [`OracleClient`] targeting the local Docker Compose defaults.
    pub fn local_defaults() -> Result<Self, OracleError> {
        Self::new(OracleEndpoints::local_defaults())
    }

    /// Constructs an [`OracleClient`] reading overrides from environment variables.
    pub fn from_env() -> Result<Self, OracleError> {
        Self::new(OracleEndpoints::from_env())
    }

    /// Returns the configured [`OracleEndpoints`].
    #[must_use]
    pub const fn endpoints(&self) -> &OracleEndpoints {
        &self.endpoints
    }

    /// Returns a [`KositClient`] bound to the daemon responsible for `profile`.
    pub fn kosit_for(&self, profile: ProfileId) -> Result<KositClient, OracleError> {
        let url = self.endpoints.kosit_url_for(profile)?;
        KositClient::with_http_client(url, self.http.clone())
    }

    /// Returns a [`VeraPdfClient`] bound to [`OracleEndpoints::verapdf_url`].
    pub fn verapdf(&self) -> Result<VeraPdfClient, OracleError> {
        VeraPdfClient::with_http_client(&self.endpoints.verapdf_url, self.http.clone())
    }

    /// Routes and validates XML bytes against the appropriate KoSIT daemon for `profile`.
    pub fn validate_xml(
        &self,
        profile: ProfileId,
        xml_bytes: &[u8],
    ) -> Result<ValidationReport, OracleError> {
        self.kosit_for(profile)?.validate_xml(profile, xml_bytes)
    }

    /// Routes and validates XML bytes against KoSIT and resolves SVRL XPaths via `resolver`.
    pub fn validate_xml_with_resolver(
        &self,
        profile: ProfileId,
        xml_bytes: &[u8],
        resolver: &dyn XPathResolver,
    ) -> Result<ValidationReport, OracleError> {
        self.kosit_for(profile)?
            .validate_xml_with_resolver(profile, xml_bytes, resolver)
    }

    /// Routes and validates XML bytes against KoSIT, returning full [`KositValidationResult`].
    pub fn validate_xml_detailed(
        &self,
        profile: ProfileId,
        xml_bytes: &[u8],
        resolver: Option<&dyn XPathResolver>,
    ) -> Result<KositValidationResult, OracleError> {
        self.kosit_for(profile)?
            .validate_xml_detailed(profile, xml_bytes, resolver)
    }

    /// Validates PDF/A-3b bytes against the configured `veraPDF` REST service.
    pub fn validate_pdfa3(
        &self,
        profile: ProfileId,
        pdf_bytes: &[u8],
    ) -> Result<ValidationReport, OracleError> {
        self.verapdf()?.validate_pdfa3(profile, pdf_bytes)
    }

    /// Validates PDF/A-3b bytes against `veraPDF`, returning full [`VeraPdfValidationResult`].
    pub fn validate_pdfa3_detailed(
        &self,
        profile: ProfileId,
        pdf_bytes: &[u8],
    ) -> Result<VeraPdfValidationResult, OracleError> {
        self.verapdf()?.validate_pdfa3_detailed(profile, pdf_bytes)
    }
}
