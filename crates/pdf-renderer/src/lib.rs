//! Sandboxed Typst PDF/A-3b and SVG renderer with Factur-X/ZUGFeRD XMP extension merging.

/// Crate version constant verifying workspace wiring during bootstrap.
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::CRATE_VERSION;

    #[test]
    fn crate_version_is_non_empty() {
        assert!(!CRATE_VERSION.is_empty());
    }
}
