//! Static bundled OFL-1.1 font registry for 100% offline, deterministic Typst rendering.
//!
//! Zero host system font discovery is performed. All Regular and Bold TrueType buffers are
//! compiled into the binary via `include_bytes!` and indexed once via [`OnceLock`].

use std::sync::OnceLock;

use typst::foundations::Bytes;
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;

use crate::error::RenderError;

const INTER_REGULAR: &[u8] = include_bytes!("../assets/fonts/inter/Inter-Regular.ttf");
const INTER_BOLD: &[u8] = include_bytes!("../assets/fonts/inter/Inter-Bold.ttf");

const IBM_PLEX_SANS_REGULAR: &[u8] =
    include_bytes!("../assets/fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf");
const IBM_PLEX_SANS_BOLD: &[u8] =
    include_bytes!("../assets/fonts/ibm-plex-sans/IBMPlexSans-Bold.ttf");

const LIBERATION_SANS_REGULAR: &[u8] =
    include_bytes!("../assets/fonts/liberation-sans/LiberationSans-Regular.ttf");
const LIBERATION_SANS_BOLD: &[u8] =
    include_bytes!("../assets/fonts/liberation-sans/LiberationSans-Bold.ttf");

const BUNDLED_FONT_BUFFERS: &[(&str, &[u8])] = &[
    ("Inter-Regular.ttf", INTER_REGULAR),
    ("Inter-Bold.ttf", INTER_BOLD),
    ("IBMPlexSans-Regular.ttf", IBM_PLEX_SANS_REGULAR),
    ("IBMPlexSans-Bold.ttf", IBM_PLEX_SANS_BOLD),
    ("LiberationSans-Regular.ttf", LIBERATION_SANS_REGULAR),
    ("LiberationSans-Bold.ttf", LIBERATION_SANS_BOLD),
];

/// Immutable in-memory font database shared across all sandboxed renders.
pub(crate) struct BundledFonts {
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
}

impl BundledFonts {
    /// Returns the lazily initialized global bundled font database.
    pub(crate) fn global() -> Result<&'static Self, RenderError> {
        static FONTS: OnceLock<Result<BundledFonts, RenderError>> = OnceLock::new();
        FONTS.get_or_init(Self::load).as_ref().map_err(Clone::clone)
    }

    fn load() -> Result<Self, RenderError> {
        let mut fonts = Vec::with_capacity(BUNDLED_FONT_BUFFERS.len());
        for &(name, raw) in BUNDLED_FONT_BUFFERS {
            let parsed: Vec<Font> = Font::iter(Bytes::new(raw)).collect();
            if parsed.is_empty() {
                return Err(RenderError::FontInit {
                    reason: format!("failed to parse bundled TrueType font `{name}`"),
                });
            }
            fonts.extend(parsed);
        }

        let book = LazyHash::new(FontBook::from_fonts(&fonts));
        Ok(Self { book, fonts })
    }

    /// Returns Typst's font metadata book.
    pub(crate) fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }

    /// Returns a font face by its index in [`Self::book`].
    pub(crate) fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }

    #[cfg(test)]
    pub(crate) fn all_fonts(&self) -> &[Font] {
        &self.fonts
    }
}
