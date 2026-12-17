//! Public [`PdfRenderer`] trait and concrete sandboxed [`TypstPdfRenderer`] implementation.

use std::sync::mpsc;
use std::thread;

use e_invoice_schema::Invoice;
use jiff::civil::Date;
use typst::diag::SourceResult;
use typst::foundations::{Datetime, Smart};
use typst_pdf::{PdfOptions, PdfStandard, PdfStandards, Timestamp};
use typst_svg::SvgOptions;

use crate::attachment::EmbeddedXmlAsset;
use crate::config::{LayoutConfig, RenderLimits};
use crate::error::RenderError;
use crate::fonts::BundledFonts;
use crate::pdfa3::finalize_hybrid_pdfa3;
use crate::template::generate_typst_source;
use crate::world::VirtualWorld;

/// Public rendering boundary isolating all Typst and PDF/A-3b internals (`SPEC.md` §7).
///
/// No `typst::*` or `lopdf::*` types appear anywhere in this trait or its parameters.
pub trait PdfRenderer: Send + Sync {
    /// Renders `invoice` with `layout` into an ISO 19005-3 **PDF/A-3b** hybrid document
    /// embedding `embedded_xml` and its merged Factur-X/ZUGFeRD/XRechnung XMP metadata.
    fn render_pdfa3(
        &self,
        invoice: &Invoice,
        layout: &LayoutConfig,
        embedded_xml: &EmbeddedXmlAsset,
    ) -> Result<Vec<u8>, RenderError>;

    /// Renders `invoice` with `layout` into deterministic per-page **SVG** strings using the
    /// exact same Typst template generator and bundled font database as [`Self::render_pdfa3`].
    fn render_svg(
        &self,
        invoice: &Invoice,
        layout: &LayoutConfig,
    ) -> Result<Vec<String>, RenderError>;
}

/// Pure-Rust, offline, sandboxed, deterministic Typst renderer producing PDF/A-3b and SVG output.
#[derive(Debug, Clone)]
pub struct TypstPdfRenderer {
    limits: RenderLimits,
}

impl TypstPdfRenderer {
    /// Creates a new [`TypstPdfRenderer`] with default limits (2,000 ms timeout, 50-page cap)
    /// and eagerly validates that all bundled fonts initialize cleanly.
    pub fn new() -> Result<Self, RenderError> {
        Self::with_limits(RenderLimits::default())
    }

    /// Creates a new [`TypstPdfRenderer`] with explicit [`RenderLimits`].
    pub fn with_limits(limits: RenderLimits) -> Result<Self, RenderError> {
        limits.validate()?;
        let _ = BundledFonts::global()?;
        Ok(Self { limits })
    }

    /// Returns the configured [`RenderLimits`].
    #[must_use]
    pub const fn limits(&self) -> RenderLimits {
        self.limits
    }

    pub(crate) fn run_sandboxed<R, F>(
        &self,
        world: VirtualWorld,
        export_fn: F,
    ) -> Result<R, RenderError>
    where
        R: Send + 'static,
        F: FnOnce(&VirtualWorld, usize) -> Result<R, RenderError> + Send + 'static,
    {
        let timeout = self.limits.compile_timeout;
        let max_pages = self.limits.max_pages;
        let timeout_ms = u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX);

        let (tx, rx) = mpsc::channel();
        let spawn_res = thread::Builder::new()
            .name("e-invoice-typst".to_owned())
            .spawn(move || {
                let res = export_fn(&world, max_pages);
                // Ignore send errors when the caller already timed out and dropped `rx`.
                let _ = tx.send(res);
            });

        if let Err(err) = spawn_res {
            return Err(RenderError::TypstCompile {
                diagnostics: format!("failed to spawn sandboxed Typst worker thread: {err}"),
            });
        }

        match rx.recv_timeout(timeout) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(RenderError::CompileTimeout { timeout_ms }),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(RenderError::TypstCompile {
                diagnostics: "sandboxed Typst worker terminated unexpectedly".to_owned(),
            }),
        }
    }
}

impl PdfRenderer for TypstPdfRenderer {
    fn render_pdfa3(
        &self,
        invoice: &Invoice,
        layout: &LayoutConfig,
        embedded_xml: &EmbeddedXmlAsset,
    ) -> Result<Vec<u8>, RenderError> {
        layout.validate()?;
        embedded_xml.validate()?;

        let source = generate_typst_source(invoice, layout);
        let world = VirtualWorld::new(source, layout.logo.as_ref(), invoice.issue_date)?;
        let issue_date = invoice.issue_date;
        let ident = build_deterministic_ident(invoice, layout, embedded_xml);

        let base_pdf = self.run_sandboxed(world, move |w, max_pages| {
            compile_and_export_base_pdfa3(w, max_pages, issue_date, ident)
        })?;

        finalize_hybrid_pdfa3(&base_pdf, embedded_xml, issue_date)
    }

    fn render_svg(
        &self,
        invoice: &Invoice,
        layout: &LayoutConfig,
    ) -> Result<Vec<String>, RenderError> {
        layout.validate()?;

        let source = generate_typst_source(invoice, layout);
        let world = VirtualWorld::new(source, layout.logo.as_ref(), invoice.issue_date)?;

        self.run_sandboxed(world, compile_and_export_svg)
    }
}

/// Zero-cost type witness constraining `typst::compile`'s generic output `T` to `PagedDocument`
/// using `typst_pdf::pdf`'s signature without adding `typst-layout` as a direct dependency.
fn constrain_paged<T>(_doc: &T, _witness: fn(&T, &PdfOptions) -> SourceResult<Vec<u8>>) {}

fn format_typst_errors(errors: &[typst::diag::SourceDiagnostic]) -> String {
    errors
        .iter()
        .map(|d| d.message.as_str())
        .collect::<Vec<_>>()
        .join("; ")
}

fn compile_and_export_base_pdfa3(
    world: &VirtualWorld,
    max_pages: usize,
    issue_date: Date,
    ident: String,
) -> Result<Vec<u8>, RenderError> {
    let warned = typst::compile(world);
    let document = warned.output.map_err(|errs| RenderError::TypstCompile {
        diagnostics: format_typst_errors(&errs),
    })?;
    constrain_paged(&document, typst_pdf::pdf);

    let page_count = document.pages().len();
    if page_count > max_pages {
        return Err(RenderError::PageLimitExceeded {
            page_count,
            max_pages,
        });
    }

    let standards =
        PdfStandards::new(&[PdfStandard::A_3b]).map_err(|err| RenderError::PdfExport {
            reason: format!("failed to configure PDF/A-3b standard: {}", err.message()),
        })?;

    let year = i32::from(issue_date.year());
    let month = u8::try_from(issue_date.month()).map_err(|_| RenderError::PdfExport {
        reason: format!("invalid issue_date month: {}", issue_date.month()),
    })?;
    let day = u8::try_from(issue_date.day()).map_err(|_| RenderError::PdfExport {
        reason: format!("invalid issue_date day: {}", issue_date.day()),
    })?;
    let dt = Datetime::from_ymd_hms(year, month, day, 0, 0, 0).ok_or_else(|| {
        RenderError::PdfExport {
            reason: format!("failed to construct UTC timestamp for issue_date {issue_date}"),
        }
    })?;

    let options = PdfOptions {
        ident: Smart::Custom(ident),
        creator: Smart::Custom(Some(format!(
            "e-invoice-core/{}",
            env!("CARGO_PKG_VERSION")
        ))),
        timestamp: Some(Timestamp::new_utc(dt)),
        page_ranges: None,
        standards,
        tagged: false,
        pretty: false,
    };

    typst_pdf::pdf(&document, &options).map_err(|errs| RenderError::PdfExport {
        reason: format_typst_errors(&errs),
    })
}

fn compile_and_export_svg(
    world: &VirtualWorld,
    max_pages: usize,
) -> Result<Vec<String>, RenderError> {
    let warned = typst::compile(world);
    let document = warned.output.map_err(|errs| RenderError::TypstCompile {
        diagnostics: format_typst_errors(&errs),
    })?;
    constrain_paged(&document, typst_pdf::pdf);

    let pages = document.pages();
    if pages.len() > max_pages {
        return Err(RenderError::PageLimitExceeded {
            page_count: pages.len(),
            max_pages,
        });
    }

    let opts = SvgOptions::default();
    Ok(pages
        .iter()
        .map(|page| typst_svg::svg(page, &opts))
        .collect())
}

fn build_deterministic_ident(
    invoice: &Invoice,
    layout: &LayoutConfig,
    embedded_xml: &EmbeddedXmlAsset,
) -> String {
    format!(
        "e-invoice-core:{}:{}:{}:{}:{}:{}:{}",
        invoice.id,
        invoice.issue_date,
        invoice.type_code.as_str(),
        layout.template_id.as_str(),
        layout.locale.as_str(),
        embedded_xml.filename,
        embedded_xml.conformance_level
    )
}
