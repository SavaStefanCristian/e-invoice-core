---
name: upgrade-compliance-rulesets
description: "Use ONLY when explicitly asked to upgrade pinned EN 16931, KoSIT Validator, XRechnung, Factur-X, Peppol, or veraPDF compliance bundles. Do not invoke during ordinary coding or debugging."
---

# Upgrade Compliance Rulesets

Execute this procedure only when explicitly upgrading regulatory rule versions or oracle binaries.

1. **Verify Official Releases Only:** Check official upstream release repositories for KoSIT Validator, KoSIT XRechnung configuration, CEN EN 16931 validation artefacts, FeRD/FNFE-MPE Factur-X, OpenPeppol BIS Billing 3.0, and `veraPDF`. Ignore third-party blog posts.
2. **Check Runtime Compatibility:** Confirm the upgraded KoSIT Validator and `veraPDF` releases match the pinned Java JRE version in `compliance/docker-compose.yml`.
3. **Pin Versions & Checksums:** Update version pins and SHA-256 checksums in `compliance/versions.lock` and `compliance/fetch-assets.sh`. Confirm downloaded archives land in ignored `compliance/cache/` and are never committed.
4. **Add Versioned Profile:** Register new profile versions in `crates/schema` without silently mutating existing production profile versions unless explicitly instructed.
5. **Rebuild & Run Full Gate:**
   - Run `just fetch-compliance` and `just oracle-up`.
   - Run `just ci` (`check`, `deny`, and `test-compliance`).
6. **Audit Regulatory Diffs:** For any failing golden fixture, inspect the exact upstream Schematron diff inside `compliance/cache/`, summarize the legal/technical rule change, and update emitters and synthetic fixtures accordingly.
7. **Verify Clean Tree:** Run `git status` to confirm only source files, `compliance/versions.lock`, scripts, and intentional fixture updates are modified.
