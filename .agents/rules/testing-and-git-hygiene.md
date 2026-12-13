---
trigger: model_decision
description: "Use when writing or structuring tests, adding fixtures, editing Cargo.toml or deny.toml, updating CI workflows, or managing .gitignore and git hygiene."
---

# Testing Discipline, Dependencies & Repository Hygiene

1. **Test Placement & Zero-`#[ignore]` Policy:**
   - Fast unit, property, and pure-Rust integration tests live inside their respective crates and run under `just check`.
   - Docker-dependent KoSIT and `veraPDF` tests live exclusively in `crates/compliance-tests/` and run under `just test-compliance`.
   - Never use `#[ignore]` to bypass broken tests or separate slow suites.
2. **Synthetic & Deterministic Fixtures:**
   - Use strictly synthetic company names, IBANs, and test VAT IDs in `fixtures/`—never real customer invoices or personal data.
   - All tests must be deterministic (pinned dates, no dependence on host timezone, system fonts, or live internet access).
3. **`.gitignore` & Working Tree Hygiene:**
   - Update `.gitignore` immediately whenever new scripts, crates, or tools produce untracked caches, rendered artifacts, or downloaded compliance packs.
   - Keep `.agents/` and `Cargo.lock` committed. Run `git status` before finishing any task to verify no temporary artifacts or binaries are untracked or staged.
4. **Open-Core Dependency Hygiene:**
   - Keep crate dependencies lean and permissive-license compatible per `deny.toml` (`MIT`, `Apache-2.0`, `BSD`, `MPL-2.0`). Never add GPL/AGPL Rust crates without explicit maintainer approval.
   - Run `just deny` after any `Cargo.toml` or `Cargo.lock` edit.
5. **CI Parity:** Never add a check to `.github/workflows/ci.yml` that cannot be invoked identically via `justfile` locally.
