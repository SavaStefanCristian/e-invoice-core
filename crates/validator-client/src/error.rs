//! Structured error types for KoSIT Validator and `veraPDF` compliance oracle clients.

use e_invoice_schema::ProfileId;
use thiserror::Error;

/// Maximum number of Unicode scalar values retained in error response snippets.
pub(crate) const MAX_ERROR_SNIPPET_CHARS: usize = 512;

/// Truncates a response body to at most `max_chars` characters without slicing mid-UTF-8.
pub(crate) fn truncate_snippet(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    let mut out = String::new();
    for (idx, ch) in trimmed.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

/// Errors produced when communicating with or parsing responses from local compliance oracles.
#[derive(Debug, Error)]
pub enum OracleError {
    /// A configured oracle base URL was empty or did not use `http://` / `https://`.
    #[error("invalid oracle base URL `{url}`: {reason}")]
    InvalidBaseUrl {
        /// The rejected base URL string.
        url: String,
        /// Explanation of why the URL was rejected.
        reason: &'static str,
    },

    /// Caller supplied invalid input bytes (e.g., empty XML or PDF payload).
    #[error("invalid oracle input: {reason}")]
    InvalidInput {
        /// Explanation of why the input was rejected.
        reason: &'static str,
    },

    /// No oracle endpoint URL is configured for the requested profile.
    #[error("no KoSIT oracle endpoint configured for profile `{profile}`")]
    EndpointNotConfigured {
        /// Target e-invoice profile lacking a configured oracle URL.
        profile: ProfileId,
    },

    /// Failed to construct the underlying blocking HTTP client.
    #[error("failed to initialize oracle HTTP client: {0}")]
    HttpClientInit(#[source] reqwest::Error),

    /// HTTP transport, DNS, connection, or timeout error while contacting an oracle.
    #[error("HTTP transport error contacting `{endpoint}`: {source}")]
    HttpTransport {
        /// Request URL that failed.
        endpoint: String,
        /// Underlying `reqwest` transport error.
        #[source]
        source: reqwest::Error,
    },

    /// An oracle health check endpoint reported a non-healthy status.
    #[error("oracle health check failed at `{endpoint}` (HTTP {status}): {body_snippet}")]
    UnhealthyService {
        /// Health check URL.
        endpoint: String,
        /// HTTP status code returned by the health endpoint.
        status: u16,
        /// Truncated response body snippet.
        body_snippet: String,
    },

    /// An oracle returned an unexpected HTTP status code.
    #[error("unexpected HTTP {status} from `{endpoint}`: {body_snippet}")]
    UnexpectedHttpStatus {
        /// Request URL.
        endpoint: String,
        /// Unexpected HTTP status code.
        status: u16,
        /// Truncated response body snippet.
        body_snippet: String,
    },

    /// KoSIT could not match any validation scenario for the submitted XML (`BT-24` / root mismatch).
    #[error("KoSIT matched no scenario at `{endpoint}` (HTTP {status}): {detail}")]
    UnmatchedScenario {
        /// KoSIT validation endpoint URL.
        endpoint: String,
        /// HTTP status code returned by KoSIT (`406` or `422`).
        status: u16,
        /// Diagnostic detail extracted from the KoSIT response.
        detail: String,
    },

    /// Submitted XML was not well-formed or was rejected as malformed by KoSIT.
    #[error("malformed XML rejected by KoSIT at `{endpoint}` (HTTP {status}): {detail}")]
    MalformedXml {
        /// KoSIT validation endpoint URL.
        endpoint: String,
        /// HTTP status code returned by KoSIT (`400`, `406`, or `422`).
        status: u16,
        /// XML parser error detail reported by KoSIT.
        detail: String,
    },

    /// Submitted PDF could not be parsed by `veraPDF` (malformed or non-PDF bytes).
    #[error("malformed or unparseable PDF rejected by veraPDF at `{endpoint}`: {detail}")]
    MalformedPdf {
        /// `veraPDF` validation endpoint URL.
        endpoint: String,
        /// Exception detail reported by `veraPDF`.
        detail: String,
    },

    /// KoSIT matched a valid scenario, but it did not match the requested [`ProfileId`].
    #[error(
        "KoSIT scenario mismatch for profile `{profile}`: expected one of {expected:?}, got `{actual}`"
    )]
    ScenarioMismatch {
        /// Requested target profile.
        profile: ProfileId,
        /// Expected KoSIT scenario name(s) registered in [`e_invoice_schema::ProfileSpec`].
        expected: Vec<&'static str>,
        /// Actual KoSIT scenario `<name>` matched by the oracle.
        actual: String,
    },

    /// KoSIT returned an XML report body that could not be parsed or lacked required elements.
    #[error("invalid KoSIT XML report: {message}")]
    InvalidKositReport {
        /// Description of the report parse error.
        message: String,
    },

    /// `veraPDF` returned a JSON payload that could not be parsed or lacked expected fields.
    #[error("invalid veraPDF JSON report: {message}")]
    InvalidVeraPdfReport {
        /// Description of the JSON parse error.
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::truncate_snippet;

    #[test]
    fn truncate_snippet_preserves_utf8_boundaries() {
        assert_eq!(truncate_snippet("  hello  ", 10), "hello");
        assert_eq!(truncate_snippet("ăâîșț123", 5), "ăâîșț...");
        assert_eq!(truncate_snippet("short", 5), "short");
    }
}
