//! Strictly sandboxed in-memory [`typst::World`] implementation.
//!
//! Guarantees zero host filesystem reads, zero `@preview` or network package imports,
//! zero host font discovery, and deterministic dates derived strictly from the invoice.

use std::sync::OnceLock;

use jiff::civil::Date;
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};

use crate::error::RenderError;
use crate::fonts::BundledFonts;
use crate::logo::LogoAsset;

const MAIN_VPATH: &str = "/main.typ";

/// Lazily initialized standard Typst library shared across all renders.
fn shared_library() -> &'static LazyHash<Library> {
    static LIB: OnceLock<LazyHash<Library>> = OnceLock::new();
    LIB.get_or_init(|| LazyHash::new(Library::default()))
}

/// Strictly sandboxed in-memory [`World`] for deterministic Typst invoice compilation.
pub(crate) struct VirtualWorld {
    library: &'static LazyHash<Library>,
    fonts: &'static BundledFonts,
    main_id: FileId,
    main_source: Source,
    logo: Option<(FileId, Bytes)>,
    issue_date: Date,
}

impl VirtualWorld {
    /// Builds a new sandboxed [`VirtualWorld`] containing only `main_typst_source`,
    /// an optional validated in-memory [`LogoAsset`], bundled fonts, and deterministic `issue_date`.
    pub(crate) fn new(
        main_typst_source: String,
        logo: Option<&LogoAsset>,
        issue_date: Date,
    ) -> Result<Self, RenderError> {
        let fonts = BundledFonts::global()?;
        let main_id = project_file_id(MAIN_VPATH)?;
        let main_source = Source::new(main_id, main_typst_source);

        let logo_entry = match logo {
            Some(asset) => {
                let logo_id = project_file_id(asset.format.virtual_path())?;
                Some((logo_id, Bytes::new(asset.bytes.clone())))
            }
            None => None,
        };

        Ok(Self {
            library: shared_library(),
            fonts,
            main_id,
            main_source,
            logo: logo_entry,
            issue_date,
        })
    }
}

fn project_file_id(path: &str) -> Result<FileId, RenderError> {
    let vpath = VirtualPath::new(path).map_err(|err| RenderError::TypstCompile {
        diagnostics: format!("invalid internal virtual path `{path}`: {err}"),
    })?;
    Ok(RootedPath::new(VirtualRoot::Project, vpath).intern())
}

impl World for VirtualWorld {
    fn library(&self) -> &LazyHash<Library> {
        self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        self.fonts.book()
    }

    fn main(&self) -> FileId {
        self.main_id
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main_id {
            Ok(self.main_source.clone())
        } else {
            Err(FileError::AccessDenied)
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.main_id {
            return Ok(Bytes::from_string(self.main_source.text().to_owned()));
        }
        if let Some((logo_id, bytes)) = &self.logo
            && id == *logo_id
        {
            return Ok(bytes.clone());
        }
        Err(FileError::AccessDenied)
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.font(index)
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        let year = i32::from(self.issue_date.year());
        let month = u8::try_from(self.issue_date.month()).ok()?;
        let day = u8::try_from(self.issue_date.day()).ok()?;
        Datetime::from_ymd(year, month, day)
    }
}
