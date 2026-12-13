//! Helper constants and utilities for Docker-backed KoSIT and veraPDF compliance integration tests.

/// Default base URL for the local EN 16931 + XRechnung KoSIT daemon.
pub const DEFAULT_KOSIT_XRECHNUNG_URL: &str = "http://127.0.0.1:8081";
/// Default base URL for the local Factur-X / ZUGFeRD KoSIT daemon.
pub const DEFAULT_KOSIT_FACTURX_URL: &str = "http://127.0.0.1:8082";
/// Default base URL for the local veraPDF REST service.
pub const DEFAULT_VERAPDF_URL: &str = "http://127.0.0.1:8084";
