//! Shared vocabulary for quran-tty.
//!
//! This crate is the contract between the other crates:
//!
//! * `quran-tty-data` implements [`QuranStore`]
//! * `quran-tty-render` implements [`PageRenderer`]
//! * `quran-tty` (the app) consumes both through these traits
//!
//! Keep it small. Add to it rather than changing what exists, because the
//! other crates are written against it in parallel.

pub use anyhow::{Error, Result};

/// Mushaf page number, 1-based (1..=604 for the Madani 15-line layout).
pub type PageNo = u16;

/// A verse reference such as 2:255.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AyahRef {
    pub surah: u16,
    pub ayah: u16,
}

impl AyahRef {
    pub const fn new(surah: u16, ayah: u16) -> Self {
        Self { surah, ayah }
    }
}

impl std::fmt::Display for AyahRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.surah, self.ayah)
    }
}

impl std::str::FromStr for AyahRef {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        let (a, b) = s
            .trim()
            .split_once(':')
            .ok_or_else(|| anyhow::anyhow!("expected surah:ayah, got {s:?}"))?;
        Ok(Self { surah: a.trim().parse()?, ayah: b.trim().parse()? })
    }
}

// ---------------------------------------------------------------------------
// Text model
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordKind {
    /// An ordinary word (pause marks attached to it are part of its text).
    Word,
    /// The end-of-ayah marker carrying the ayah number.
    AyahEnd,
}

/// One slot on a mushaf line. In the Madani layout every word, and every
/// end-of-ayah marker, has a sequential id (1..=83668 for QPC V1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    /// Sequential id within the mushaf layout. Lines refer to id ranges.
    pub id: u32,
    pub at: AyahRef,
    /// Mushaf page this word sits on (selects the page font for `glyph`).
    pub page: PageNo,
    /// 1-based position inside the ayah (the end marker comes last).
    pub position: u16,
    pub kind: WordKind,
    /// Unicode Uthmani text. Used with Unicode fonts, for search and for copy.
    pub text: String,
    /// Glyph code for the page-specific font of this mushaf (QPC V1: the
    /// `code_v1` string, to be drawn with that page's own font file).
    pub glyph: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// The ornamented surah title band.
    SurahName { surah: u16 },
    /// A basmala on its own line (not counted as an ayah, except in surah 1
    /// where it is ayah 1 and arrives as an ordinary `Ayahs` line).
    Basmala,
    /// Ordinary text: words and ayah-end markers.
    Ayahs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// 1-based line slot on the page (1..=15 in the Madani layout).
    pub number: u8,
    pub kind: LineKind,
    /// Centred lines are set at natural width in the middle of the line;
    /// other lines are justified to the full width.
    pub centered: bool,
    /// Empty for `SurahName` and `Basmala`.
    pub words: Vec<Word>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub number: PageNo,
    /// Only the lines that exist; a page can use fewer than `lines_per_page`.
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MushafInfo {
    /// Stable identifier, e.g. "qpc-v1".
    pub id: String,
    /// Human name, e.g. "Madinah 1405H".
    pub name: String,
    pub pages: PageNo,
    pub lines_per_page: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Revelation {
    Meccan,
    Medinan,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Surah {
    pub number: u16,
    /// Arabic name without the word "surah", e.g. "الفاتحة".
    pub name_ar: String,
    /// Transliterated name, e.g. "Al-Fātiḥah".
    pub name_translit: String,
    /// English meaning, e.g. "The Opening".
    pub name_en: String,
    pub ayah_count: u16,
    pub revelation: Revelation,
    pub first_page: PageNo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ayah {
    pub at: AyahRef,
    /// Unicode Uthmani text of the whole ayah, without the end marker.
    pub text: String,
    pub page: PageNo,
    pub juz: u8,
    pub hizb: u8,
    /// Primary translation, if one is installed.
    pub translation: Option<String>,
    /// Full-ayah transliteration, if available.
    pub transliteration: Option<String>,
}

/// Word-by-word study data for one word of an ayah.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordInfo {
    pub word: Word,
    pub transliteration: Option<String>,
    /// Short English gloss.
    pub gloss: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageMeta {
    pub number: PageNo,
    pub juz: u8,
    pub hizb: u8,
    /// First ayah that starts or continues on this page.
    pub first_ayah: AyahRef,
    pub last_ayah: AyahRef,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchScope {
    Translation,
    /// Arabic text, matched with diacritics and letter variants folded.
    Arabic,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub at: AyahRef,
    /// Byte range of the match inside the searched text (translation or
    /// Arabic), for highlighting. `None` when not known.
    pub span: Option<(usize, usize)>,
}

/// A translation of the meanings, installed or on offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Translation {
    /// Stable identifier, e.g. `en.pickthall`.
    pub id: String,
    /// Short name shown in lists, e.g. "Pickthall".
    pub name: String,
    pub translator: String,
    /// Language as a tag or plain name, e.g. `en` or `english`.
    pub language: String,
    pub year: Option<u16>,
    /// Written right to left. A terminal may not shape such text well.
    pub rtl: bool,
    /// What is known about the licence.
    pub licence: String,
    /// Part of the verified database (as opposed to added by the user).
    pub builtin: bool,
}

/// Read access to the Quran text, layout and study data.
pub trait QuranStore {
    fn mushaf(&self) -> Result<MushafInfo>;
    fn surahs(&self) -> Result<Vec<Surah>>;
    fn page(&self, number: PageNo) -> Result<Page>;
    fn page_meta(&self, number: PageNo) -> Result<PageMeta>;
    fn page_of(&self, at: AyahRef) -> Result<PageNo>;
    fn ayah(&self, at: AyahRef) -> Result<Ayah>;
    fn surah_ayahs(&self, surah: u16) -> Result<Vec<Ayah>>;
    fn ayah_words(&self, at: AyahRef) -> Result<Vec<WordInfo>>;
    /// Hits in mushaf order.
    fn search(&self, query: &str, scope: SearchScope, limit: usize) -> Result<Vec<SearchHit>>;

    // Translations. The defaults describe a store that has none beyond
    // whatever `Ayah::translation` carries.

    /// Installed translations, built-in ones first.
    fn translations(&self) -> Result<Vec<Translation>> {
        Ok(Vec::new())
    }

    /// Id of the translation used for [`Ayah::translation`] and for
    /// translation search.
    fn primary_translation(&self) -> Option<String> {
        None
    }

    fn set_primary_translation(&mut self, id: &str) -> Result<()> {
        anyhow::bail!("translation {id:?} is not installed")
    }

    /// One ayah in one installed translation.
    fn translation_text(&self, _id: &str, _at: AyahRef) -> Result<Option<String>> {
        Ok(None)
    }

    /// Add a translation. `texts` holds every ayah in mushaf order
    /// (1:1, 1:2, … 114:6), as plain text.
    fn install_translation(&mut self, _translation: &Translation, _texts: &[String]) -> Result<()> {
        anyhow::bail!("this data source cannot store translations")
    }

    /// Remove a translation the user added. Built-in ones cannot be removed.
    fn remove_translation(&mut self, id: &str) -> Result<()> {
        anyhow::bail!("translation {id:?} cannot be removed")
    }
}

// ---------------------------------------------------------------------------
// Pixels
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const TRANSPARENT: Rgba = Rgba(0, 0, 0, 0);
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Rgba(r, g, b, 255)
    }
}

/// Pixel rectangle, origin top-left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Straight (non-premultiplied) 8-bit RGBA, row-major, `width * height * 4` bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Bitmap {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height, data: vec![0; width as usize * height as usize * 4] }
    }
}

/// Colours for a rendered page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    /// Page background. Use [`Rgba::TRANSPARENT`] to draw ink only.
    pub paper: Rgba,
    pub ink: Rgba,
    /// Ayah-end markers, frame rules and the surah title band.
    pub marker: Rgba,
    /// Fill behind the highlighted ayah.
    pub highlight: Rgba,
}

impl Theme {
    pub const CREAM: Theme = Theme {
        paper: Rgba::rgb(0xF3, 0xEB, 0xD8),
        ink: Rgba::rgb(0x1E, 0x19, 0x12),
        marker: Rgba::rgb(0x8A, 0x6A, 0x2F),
        highlight: Rgba(0xE0, 0xB8, 0x66, 0x59),
    };
    pub const NIGHT: Theme = Theme {
        paper: Rgba::rgb(0x16, 0x1C, 0x24),
        ink: Rgba::rgb(0xE9, 0xE2, 0xD0),
        marker: Rgba::rgb(0xB8, 0x9A, 0x5E),
        highlight: Rgba(0xE0, 0xB8, 0x66, 0x2E),
    };
}

#[derive(Clone, Debug)]
pub struct PageOptions {
    /// Exact size of the image to produce, in device pixels.
    pub width: u32,
    pub height: u32,
    pub theme: Theme,
    /// Ayah to draw the highlight behind, if any.
    pub highlight: Option<AyahRef>,
    /// Draw the double-rule frame around the text block.
    pub frame: bool,
}

#[derive(Clone, Debug)]
pub struct TextOptions {
    /// Maximum width in device pixels; text wraps right-to-left inside it.
    pub width: u32,
    /// Nominal glyph size in device pixels (font em size).
    pub font_px: f32,
    pub theme: Theme,
    /// Word id to draw the highlight behind, if any.
    pub highlight_word: Option<u32>,
}

/// Where one word landed in a rendered image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WordBox {
    pub word_id: u32,
    pub at: AyahRef,
    pub rect: Rect,
}

#[derive(Clone, Debug)]
pub struct Rendered {
    pub bitmap: Bitmap,
    /// Every word drawn, in reading order.
    pub words: Vec<WordBox>,
}

/// Turns mushaf text into pixels.
pub trait PageRenderer {
    /// A whole page, line for line as the layout says, scaled to fit
    /// `opts.width` x `opts.height` exactly.
    fn render_page(&mut self, page: &Page, opts: &PageOptions) -> Result<Rendered>;

    /// A run of words (typically one ayah) wrapped to `opts.width`. The
    /// returned bitmap is as tall as the wrapped text needs.
    fn render_text(&mut self, words: &[Word], opts: &TextOptions) -> Result<Rendered>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ayah_ref_round_trips() {
        let r: AyahRef = "2:255".parse().unwrap();
        assert_eq!(r, AyahRef::new(2, 255));
        assert_eq!(r.to_string(), "2:255");
        assert!("2-255".parse::<AyahRef>().is_err());
    }
}
