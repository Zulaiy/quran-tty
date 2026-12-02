//! Page renderer for quran-tty: turns a mushaf page into pixels that look like the
//! printed Madinah mushaf, line for line.
//!
//! Terminals cannot shape Arabic reliably, so quran-tty draws the text itself. The
//! glyphs come from the King Fahd Complex page fonts ("QPC V1", one font per
//! page, one glyph per word), which reproduce the calligraphy and the
//! justification of the 1405H print. This crate lays the words out on the
//! page's fifteen line slots, fills the outlines with anti-aliasing and
//! returns a straight-alpha RGBA bitmap plus the box of every word.
//!
//! ```no_run
//! use quran_tty_core::{PageOptions, PageRenderer, Theme};
//! use quran_tty_render::{FontConfig, Renderer};
//!
//! # fn demo(page: &quran_tty_core::Page) -> quran_tty_core::Result<()> {
//! let mut renderer = Renderer::new(FontConfig::from_data_dir("data"));
//! let rendered = renderer.render_page(
//!     page,
//!     &PageOptions { width: 940, height: 1520, theme: Theme::CREAM, highlight: None, frame: true },
//! )?;
//! assert_eq!(rendered.bitmap.data.len(), 940 * 1520 * 4);
//! # Ok(()) }
//! ```
//!
//! Fonts are looked up lazily and missing ones are not an error: a page
//! whose font has not been downloaded yet is set from the Unicode text with
//! the fallback font, and titles fall back from the calligraphic title font
//! to a ruled band with the name in the fallback font.

mod fonts;
mod page;
mod raster;
mod surah_names;
mod text;
mod words;

use quran_tty_core::{Page, PageNo, PageOptions, PageRenderer, Rendered, Result, TextOptions, Word};

pub use fonts::FontConfig;
pub use page::{page_metrics, PageMetrics, PAGE_ASPECT};

/// Which of the fonts a page needs are present and usable right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontStatus {
    /// The page's own QPC font (`p{N}.ttf`): the real mushaf glyphs.
    pub page_font: bool,
    /// The title font (`QCF_BSML.ttf`): surah names, basmala, title band.
    pub header_font: bool,
    /// The Unicode fallback font.
    pub fallback_font: bool,
}

/// Renders mushaf pages and runs of words. Implements [`PageRenderer`].
///
/// Keeps parsed fonts, glyph outlines and rasterised glyphs between calls (a
/// small LRU of page fonts, a bounded cache of glyph masks), so it should be
/// created once and reused: drawing a page a second time, with the highlight
/// somewhere else, is several times faster than the first.
pub struct Renderer {
    fonts: fonts::FontSet,
    masks: raster::MaskCache,
}

impl Renderer {
    /// Creates a renderer. Nothing is read from disk until the first render.
    pub fn new(fonts: FontConfig) -> Self {
        Renderer { fonts: fonts::FontSet::new(fonts), masks: raster::MaskCache::default() }
    }

    /// The font locations this renderer was built with.
    pub fn font_config(&self) -> &FontConfig {
        self.fonts.config()
    }

    /// Checks (and loads) the fonts a page would be drawn with.
    pub fn font_status(&mut self, page: PageNo) -> FontStatus {
        self.fonts.begin();
        FontStatus {
            page_font: self.fonts.page(page).is_some(),
            header_font: self.fonts.header().is_some(),
            fallback_font: self.fonts.fallback().is_some(),
        }
    }

    /// Drops every cached font, for example after font files were replaced.
    /// Newly *added* files are picked up without this.
    pub fn clear_cache(&mut self) {
        self.fonts.clear();
        self.masks.clear();
    }
}

impl PageRenderer for Renderer {
    fn render_page(&mut self, page: &Page, opts: &PageOptions) -> Result<Rendered> {
        page::render_page(&mut self.fonts, &mut self.masks, page, opts)
    }

    fn render_text(&mut self, words: &[Word], opts: &TextOptions) -> Result<Rendered> {
        text::render_text(&mut self.fonts, &mut self.masks, words, opts)
    }
}
