---
trigger: glob
globs: "**/crates/pdf-renderer/**, **/templates/**"
description: "Sandboxed Typst rendering, asset normalization, SVG/PDF parity, and PDF/A-3b XMP merging rules."
---

# Typst Rendering & PDF/A-3b Post-Processing Rules

1. **Isolate Typst Dependencies:** Never expose `typst::*` types outside `crates/pdf-renderer`. Expose only domain types (`LayoutConfig`, `RenderOutput`, `RenderError`) behind the `PdfRenderer` trait so upstream Typst API/MSRV churn stays contained.
2. **Strict Sandbox & Determinism:**
   - Implement a custom virtual `World` backed exclusively by in-memory assets, pinned bundled fonts, and explicit document timestamps (never host clock or system fonts).
   - Block all host filesystem reads and disable `@preview` / network package resolution.
   - Enforce bounded execution timeouts and recursion limits on every render call.
3. **Asset Normalization:** Never pass raw PDF files as embedded images into Typst when targeting PDF/A-3b. Reject or convert user logos/letterheads to SVG or PNG before compilation.
4. **PDF & SVG Parity:** Compile both PDF/A-3b output and SVG previews from the exact same `LayoutConfig -> Typst` generator and identical pinned font set.
5. **PDF/A-3b Attachment & XMP Merging:**
   - Attach the compiled XML (e.g., `factur-x.xml`) with valid `/AF` array entry and `/AFRelationship` (`/Data` or `/Alternative` per profile spec).
   - Parse Typst's existing XMP metadata packet, keep the XMP stream uncompressed, and **merge** the Factur-X/ZUGFeRD `pdfaExtension:schemas` `<rdf:li>` entry into the existing `rdf:Bag`. Never emit a second `pdfaExtension:schemas` property.
   - Preserve Typst's ICC output intent, embedded font subsets, and cross-reference integrity.
6. **Mandatory `veraPDF` Gate:** Every change to templates, bundled fonts, attachment flags, or XMP merging must pass both `veraPDF` (ISO 19005-3 PDF/A-3b) and KoSIT XML extraction checks in `just test-compliance`.
