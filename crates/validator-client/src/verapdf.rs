//! Blocking HTTP client for the local `veraPDF` REST container (`verapdf/rest:v1.30.4`).
//!
//! Restricted to compliance tests, CI, template verification, and explicit `--verify-pdfa`
//! audit workflows — never invoked on synchronous live compilation paths.

use std::time::Duration;

use e_invoice_schema::{ProfileId, ValidationReport};
use reqwest::blocking::multipart::{Form, Part};
use reqwest::header::ACCEPT;

use crate::endpoints::normalize_base_url;
use crate::error::{MAX_ERROR_SNIPPET_CHARS, OracleError, truncate_snippet};
use crate::kosit::{DEFAULT_CONNECT_TIMEOUT, DEFAULT_REQUEST_TIMEOUT};
use crate::verapdf_report::{
    VeraPdfInfo, VeraPdfSummary, parse_verapdf_info, parse_verapdf_report,
};

/// Detailed output returned by [`VeraPdfClient::validate_pdfa3_detailed`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VeraPdfValidationResult {
    /// HTTP status code returned by `veraPDF` REST (`200`).
    pub http_status: u16,
    /// Normalized unified validation report (`PdfA3VeraPdf`).
    pub report: ValidationReport,
    /// Rule and check summary statistics from `veraPDF`.
    pub summary: VeraPdfSummary,
}

/// Blocking HTTP client targeting a `veraPDF` REST service (`GET /api/info`, `POST /api/validate/3b`).
#[derive(Debug, Clone)]
pub struct VeraPdfClient {
    base_url: String,
    http: reqwest::blocking::Client,
}

impl VeraPdfClient {
    /// Creates a new [`VeraPdfClient`] with default connect (5s) and request (30s) timeouts.
    pub fn new(base_url: impl AsRef<str>) -> Result<Self, OracleError> {
        Self::with_timeout(base_url, DEFAULT_REQUEST_TIMEOUT)
    }

    /// Creates a new [`VeraPdfClient`] with an explicit per-request timeout.
    pub fn with_timeout(base_url: impl AsRef<str>, timeout: Duration) -> Result<Self, OracleError> {
        let http = reqwest::blocking::Client::builder()
            .connect_timeout(DEFAULT_CONNECT_TIMEOUT)
            .timeout(timeout)
            .build()
            .map_err(OracleError::HttpClientInit)?;
        Self::with_http_client(base_url, http)
    }

    /// Creates a new [`VeraPdfClient`] sharing an existing [`reqwest::blocking::Client`].
    pub fn with_http_client(
        base_url: impl AsRef<str>,
        http: reqwest::blocking::Client,
    ) -> Result<Self, OracleError> {
        let base_url = normalize_base_url(base_url.as_ref())?;
        Ok(Self { base_url, http })
    }

    /// Returns the normalized base URL of this `veraPDF` REST service.
    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Queries `GET /api/info` and verifies that `veraPDF` responds with HTTP `200 OK`.
    pub fn health(&self) -> Result<VeraPdfInfo, OracleError> {
        let endpoint = format!("{}/api/info", self.base_url);
        let resp = self
            .http
            .get(&endpoint)
            .header(ACCEPT, "application/json")
            .send()
            .map_err(|source| OracleError::HttpTransport {
                endpoint: endpoint.clone(),
                source,
            })?;

        let status = resp.status().as_u16();
        let bytes = resp.bytes().map_err(|source| OracleError::HttpTransport {
            endpoint: endpoint.clone(),
            source,
        })?;
        let text = String::from_utf8_lossy(&bytes);

        if status != 200 {
            return Err(OracleError::UnhealthyService {
                endpoint,
                status,
                body_snippet: truncate_snippet(&text, MAX_ERROR_SNIPPET_CHARS),
            });
        }

        parse_verapdf_info(&bytes).map_err(|_| OracleError::UnhealthyService {
            endpoint,
            status,
            body_snippet: truncate_snippet(&text, MAX_ERROR_SNIPPET_CHARS),
        })
    }

    /// Validates PDF bytes against ISO 19005-3 (`PDF/A-3b`) via `POST /api/validate/3b`.
    pub fn validate_pdfa3(
        &self,
        profile: ProfileId,
        pdf_bytes: &[u8],
    ) -> Result<ValidationReport, OracleError> {
        self.validate_pdfa3_detailed(profile, pdf_bytes)
            .map(|res| res.report)
    }

    /// Validates PDF bytes against ISO 19005-3 (`PDF/A-3b`) and returns full [`VeraPdfValidationResult`].
    pub fn validate_pdfa3_detailed(
        &self,
        profile: ProfileId,
        pdf_bytes: &[u8],
    ) -> Result<VeraPdfValidationResult, OracleError> {
        if pdf_bytes.is_empty() {
            return Err(OracleError::InvalidInput {
                reason: "PDF payload must not be empty",
            });
        }

        let endpoint = format!("{}/api/validate/3b", self.base_url);
        let file_part = Part::bytes(pdf_bytes.to_vec())
            .file_name("invoice.pdf")
            .mime_str("application/pdf")
            .map_err(OracleError::HttpClientInit)?;
        let form = Form::new().part("file", file_part);

        let resp = self
            .http
            .post(&endpoint)
            .header(ACCEPT, "application/json")
            .multipart(form)
            .send()
            .map_err(|source| OracleError::HttpTransport {
                endpoint: endpoint.clone(),
                source,
            })?;

        let status = resp.status().as_u16();
        let body = resp.bytes().map_err(|source| OracleError::HttpTransport {
            endpoint: endpoint.clone(),
            source,
        })?;

        if status == 200 {
            let (report, summary) = parse_verapdf_report(&endpoint, profile, &body)?;
            return Ok(VeraPdfValidationResult {
                http_status: status,
                report,
                summary,
            });
        }

        let text = String::from_utf8_lossy(&body);
        let snippet = truncate_snippet(&text, MAX_ERROR_SNIPPET_CHARS);
        if matches!(status, 400 | 415 | 422) {
            return Err(OracleError::MalformedPdf {
                endpoint,
                detail: format!("HTTP {status}: {snippet}"),
            });
        }

        Err(OracleError::UnexpectedHttpStatus {
            endpoint,
            status,
            body_snippet: snippet,
        })
    }
}

#[cfg(test)]
mod tests {
    use e_invoice_schema::ProfileId;

    use super::VeraPdfClient;
    use crate::error::OracleError;

    #[test]
    fn rejects_empty_pdf_input_without_network() {
        let client = VeraPdfClient::new("http://127.0.0.1:8084").expect("valid client");
        let err = client
            .validate_pdfa3(ProfileId::FacturX1092En16931, b"")
            .expect_err("empty pdf must fail");
        assert!(matches!(err, OracleError::InvalidInput { .. }));
    }
}
