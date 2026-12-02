//! Font loading, glyph outlines and shaping.
//!
//! Three kinds of font are in play:
//!
//! * **Page fonts** (`p{N}.ttf`, QPC V1): one glyph per word of that page.
//!   A word's `glyph` string is one or more characters, each mapped by the
//!   font's cmap to a ready-made word (or pause mark) outline. No shaping.
//! * **The title font** (`QCF_BSML.ttf`): surah names, the basmala and the
//!   ornamental title band, again one glyph per code point.
//! * **The fallback font** (Amiri Quran): an ordinary OpenType font, shaped
//!   with rustybuzz from the Unicode text.
//!
//! Outlines are kept as `tiny_skia::Path`s in font units (y up) and cached, so
//! a re-render only pays for filling.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;

use quran_tty_core::PageNo;

/// Axis-aligned box in font units, y up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bounds {
    pub x_min: f32,
    pub y_min: f32,
    pub x_max: f32,
    pub y_max: f32,
}

impl Bounds {
    pub fn union(self, o: Bounds) -> Bounds {
        Bounds {
            x_min: self.x_min.min(o.x_min),
            y_min: self.y_min.min(o.y_min),
            x_max: self.x_max.max(o.x_max),
            y_max: self.y_max.max(o.y_max),
        }
    }
    pub fn width(&self) -> f32 {
        self.x_max - self.x_min
    }
    pub fn height(&self) -> f32 {
        self.y_max - self.y_min
    }
}

/// One glyph outline, in font units with y pointing up.
pub(crate) struct Glyph {
    /// `None` for blank glyphs (spaces).
    pub path: Option<tiny_skia::Path>,
    pub bounds: Option<Bounds>,
}

/// A glyph placed inside a [`Run`].
#[derive(Clone)]
pub(crate) struct Placed {
    pub glyph: Arc<Glyph>,
    /// Offset of the glyph origin from the run's left end, font units.
    pub x: f32,
    /// Offset above the baseline, font units.
    pub y: f32,
}

/// A word (or a title piece) ready to draw: glyphs positioned left to right
/// from the run's left end on the baseline, measured in font units.
pub(crate) struct Run {
    pub glyphs: Vec<Placed>,
    /// Total advance, font units.
    pub advance: f32,
    pub units_per_em: f32,
    /// Set for runs shaped with the Unicode fallback font.
    pub fallback: bool,
}

impl Run {
    /// Advance in ems of the run's own font.
    pub fn advance_em(&self) -> f32 {
        self.advance / self.units_per_em
    }

    /// Ink box relative to the run origin, font units.
    pub fn ink(&self) -> Option<Bounds> {
        let mut acc: Option<Bounds> = None;
        for p in &self.glyphs {
            if let Some(b) = p.glyph.bounds {
                let b = Bounds {
                    x_min: b.x_min + p.x,
                    x_max: b.x_max + p.x,
                    y_min: b.y_min + p.y,
                    y_max: b.y_max + p.y,
                };
                acc = Some(acc.map_or(b, |a| a.union(b)));
            }
        }
        acc
    }
}

/// One closed contour of an outline, recorded so that it can be judged
/// before it goes into the path.
#[derive(Default)]
struct Contour {
    segments: Vec<Segment>,
    bounds: Option<Bounds>,
}

#[derive(Clone, Copy)]
enum Segment {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

impl Contour {
    fn touch(&mut self, x: f32, y: f32) {
        let point = Bounds { x_min: x, y_min: y, x_max: x, y_max: y };
        self.bounds = Some(self.bounds.map_or(point, |b| b.union(point)));
    }
}

#[derive(Default)]
struct Sink {
    contours: Vec<Contour>,
}

impl Sink {
    fn current(&mut self) -> &mut Contour {
        if self.contours.is_empty() {
            self.contours.push(Contour::default());
        }
        self.contours.last_mut().expect("just ensured")
    }
}

impl ttf_parser::OutlineBuilder for Sink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.contours.push(Contour::default());
        let c = self.current();
        c.segments.push(Segment::Move(x, y));
        c.touch(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let c = self.current();
        c.segments.push(Segment::Line(x, y));
        c.touch(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let c = self.current();
        c.segments.push(Segment::Quad(x1, y1, x, y));
        c.touch(x1, y1);
        c.touch(x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let c = self.current();
        c.segments.push(Segment::Cubic(x1, y1, x2, y2, x, y));
        c.touch(x1, y1);
        c.touch(x2, y2);
        c.touch(x, y);
    }
    fn close(&mut self) {
        self.current().segments.push(Segment::Close);
    }
}

/// A contour no larger than this (in ems, both ways) that also sits this far
/// (in ems) from everything else in the glyph is tracing dust, not writing.
/// The smallest real marks, the dots, are twice this size and sit right next
/// to their letter.
const SPECK_SIZE_EM: f32 = 0.035;
const SPECK_DISTANCE_EM: f32 = 0.25;

/// Drops stray specks from an outline.
///
/// A few of the QPC page fonts carry a contour of a pixel or less far away
/// from the word it belongs to (page 158 has one 3600 units, almost two ems,
/// to the left of its glyph). Printed, it is an invisible fleck; here it would
/// be a grey dot in the margin and, worse, would count as the word's ink.
fn without_specks(contours: Vec<Contour>, units_per_em: f32) -> Vec<Contour> {
    let size = SPECK_SIZE_EM * units_per_em;
    let distance = SPECK_DISTANCE_EM * units_per_em;
    let small = |b: &Bounds| b.width() <= size && b.height() <= size;
    // The body: everything that is certainly not a speck.
    let body = contours
        .iter()
        .filter_map(|c| c.bounds)
        .filter(|b| !small(b))
        .reduce(Bounds::union);
    let Some(body) = body else { return contours };
    contours
        .into_iter()
        .filter(|c| match c.bounds {
            Some(b) if small(&b) => {
                b.x_max >= body.x_min - distance
                    && b.x_min <= body.x_max + distance
                    && b.y_max >= body.y_min - distance
                    && b.y_min <= body.y_max + distance
            }
            _ => true,
        })
        .collect()
}

fn build_glyph(face: &ttf_parser::Face<'_>, id: ttf_parser::GlyphId) -> Glyph {
    let mut sink = Sink::default();
    let _ = face.outline_glyph(id, &mut sink);
    let mut builder = tiny_skia::PathBuilder::new();
    for contour in without_specks(sink.contours, f32::from(face.units_per_em())) {
        for segment in contour.segments {
            match segment {
                Segment::Move(x, y) => builder.move_to(x, y),
                Segment::Line(x, y) => builder.line_to(x, y),
                Segment::Quad(x1, y1, x, y) => builder.quad_to(x1, y1, x, y),
                Segment::Cubic(x1, y1, x2, y2, x, y) => builder.cubic_to(x1, y1, x2, y2, x, y),
                Segment::Close => builder.close(),
            }
        }
    }
    let path = builder.finish();
    let bounds = path.as_ref().map(|p| {
        let b = p.bounds();
        Bounds { x_min: b.left(), y_min: b.top(), x_max: b.right(), y_max: b.bottom() }
    });
    Glyph { path, bounds }
}

/// Upper bound on cached runs per font; a mushaf page has about 150 words, a
/// long study session with the fallback font a few thousand distinct ones.
const MAX_CACHED_RUNS: usize = 8192;

/// A parsed font with its outline and run caches.
pub(crate) struct Font {
    data: Arc<Vec<u8>>,
    pub units_per_em: f32,
    glyphs: HashMap<u16, Arc<Glyph>>,
    runs: HashMap<String, Option<Arc<Run>>>,
}

impl Font {
    pub fn load(path: &Path) -> Option<Font> {
        Font::from_bytes(std::fs::read(path).ok()?)
    }

    pub fn from_bytes(data: Vec<u8>) -> Option<Font> {
        let units_per_em = {
            let face = ttf_parser::Face::parse(&data, 0).ok()?;
            f32::from(face.units_per_em())
        };
        if units_per_em <= 0.0 {
            return None;
        }
        Some(Font { data: Arc::new(data), units_per_em, glyphs: HashMap::new(), runs: HashMap::new() })
    }

    fn glyph(&mut self, face: &ttf_parser::Face<'_>, id: ttf_parser::GlyphId) -> Arc<Glyph> {
        self.glyphs.entry(id.0).or_insert_with(|| Arc::new(build_glyph(face, id))).clone()
    }

    fn remember(&mut self, key: &str, run: Option<Arc<Run>>) -> Option<Arc<Run>> {
        if self.runs.len() >= MAX_CACHED_RUNS {
            self.runs.clear();
        }
        self.runs.insert(key.to_owned(), run.clone());
        run
    }

    /// A run made of one ready-made glyph per character of `code`, laid out
    /// right to left (the first character is the rightmost glyph). This is
    /// how the QPC page fonts and the title font are used.
    ///
    /// `None` when a character is not in the font or nothing would be drawn.
    pub fn code_run(&mut self, code: &str) -> Option<Arc<Run>> {
        if let Some(hit) = self.runs.get(code) {
            return hit.clone();
        }
        let data = self.data.clone();
        let run = (|| {
            let face = ttf_parser::Face::parse(&data, 0).ok()?;
            let mut items = Vec::new();
            let mut total = 0.0f32;
            for ch in code.chars() {
                let id = face.glyph_index(ch).filter(|id| id.0 != 0)?;
                let advance = f32::from(face.glyph_hor_advance(id).unwrap_or(0));
                items.push((self.glyph(&face, id), advance));
                total += advance;
            }
            if !items.iter().any(|(g, _)| g.path.is_some()) {
                return None;
            }
            let mut pen = total;
            let glyphs = items
                .into_iter()
                .map(|(glyph, advance)| {
                    pen -= advance;
                    Placed { glyph, x: pen, y: 0.0 }
                })
                .collect();
            Some(Arc::new(Run { glyphs, advance: total, units_per_em: self.units_per_em, fallback: false }))
        })();
        self.remember(code, run)
    }

    /// Shapes Arabic `text` with the font's OpenType tables. The result is in
    /// visual order. Characters the font lacks come out as its `.notdef`
    /// glyph rather than failing the whole word. `None` only when the font
    /// itself cannot be used.
    pub fn shape(&mut self, text: &str) -> Option<Arc<Run>> {
        if let Some(hit) = self.runs.get(text) {
            return hit.clone();
        }
        let data = self.data.clone();
        let run = (|| {
            let face = rustybuzz::Face::from_slice(&data, 0)?;
            let mut buffer = rustybuzz::UnicodeBuffer::new();
            buffer.push_str(text);
            // No bidi pass is needed for single words, with one exception:
            // U+06DD END OF AYAH and its digits form a number, which runs
            // left to right; shaped that way the font tucks the digits
            // inside the ornament.
            buffer.set_direction(if text.starts_with('\u{06DD}') {
                rustybuzz::Direction::LeftToRight
            } else {
                rustybuzz::Direction::RightToLeft
            });
            buffer.set_script(rustybuzz::script::ARABIC);
            if let Ok(lang) = rustybuzz::Language::from_str("ar") {
                buffer.set_language(lang);
            }
            let shaped = rustybuzz::shape(&face, &[], buffer);
            let mut glyphs = Vec::with_capacity(shaped.len());
            let mut pen = 0.0f32;
            for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
                let id = ttf_parser::GlyphId(u16::try_from(info.glyph_id).ok()?);
                glyphs.push(Placed {
                    glyph: self.glyph(&face, id),
                    x: pen + pos.x_offset as f32,
                    y: pos.y_offset as f32,
                });
                pen += pos.x_advance as f32;
            }
            Some(Arc::new(Run { glyphs, advance: pen, units_per_em: self.units_per_em, fallback: true }))
        })();
        self.remember(text, run)
    }

    /// Width of the font's space, font units.
    pub fn space_advance(&self) -> f32 {
        ttf_parser::Face::parse(&self.data, 0)
            .ok()
            .and_then(|face| {
                let id = face.glyph_index(' ')?;
                face.glyph_hor_advance(id)
            })
            .map_or(self.units_per_em * 0.25, f32::from)
    }
}

/// Where the renderer finds its fonts. Missing files are not an error: the
/// renderer degrades to the next best font and picks files up as soon as
/// they appear on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontConfig {
    /// Directory holding the page fonts `p1.ttf` .. `p604.ttf` (QPC V1).
    pub page_font_dir: PathBuf,
    /// `QCF_BSML.ttf`: surah names, basmala and the title band.
    pub header_font: Option<PathBuf>,
    /// A Unicode Quran font (Amiri Quran) used when a page font is missing.
    pub fallback_font: Option<PathBuf>,
}

impl FontConfig {
    /// The standard layout under quran-tty's data directory:
    /// `fonts/qpc-v1/p{N}.ttf`, `fonts/qpc-v1/QCF_BSML.ttf` and
    /// `fonts/open/AmiriQuran.ttf`.
    pub fn from_data_dir(data_dir: impl AsRef<Path>) -> Self {
        let fonts = data_dir.as_ref().join("fonts");
        FontConfig {
            page_font_dir: fonts.join("qpc-v1"),
            header_font: Some(fonts.join("qpc-v1").join("QCF_BSML.ttf")),
            fallback_font: Some(fonts.join("open").join("AmiriQuran.ttf")),
        }
    }

    /// Path of the font file for one mushaf page.
    pub fn page_font_path(&self, page: PageNo) -> PathBuf {
        self.page_font_dir.join(format!("p{page}.ttf"))
    }
}

/// How many page fonts stay parsed. Reading moves a page or two at a time,
/// and a font is about 150 KB plus its outlines.
const PAGE_FONT_CACHE: usize = 12;

/// The renderer's fonts: a small LRU of page fonts plus the two shared ones.
pub(crate) struct FontSet {
    config: FontConfig,
    /// Least recently used first.
    pages: Vec<(PageNo, Font)>,
    capacity: usize,
    /// Pages whose font was looked for and not found during this render.
    pages_missing: Vec<PageNo>,
    header: Option<Font>,
    header_tried: bool,
    fallback: Option<Font>,
    fallback_tried: bool,
}

impl FontSet {
    pub fn new(config: FontConfig) -> Self {
        FontSet {
            config,
            pages: Vec::new(),
            capacity: PAGE_FONT_CACHE,
            pages_missing: Vec::new(),
            header: None,
            header_tried: false,
            fallback: None,
            fallback_tried: false,
        }
    }

    pub fn config(&self) -> &FontConfig {
        &self.config
    }

    /// Call at the start of every render: forget which files were missing so
    /// that fonts downloaded since the last render are found.
    pub fn begin(&mut self) {
        self.pages_missing.clear();
        self.header_tried = false;
        self.fallback_tried = false;
    }

    pub fn clear(&mut self) {
        self.pages.clear();
        self.header = None;
        self.fallback = None;
        self.begin();
    }

    pub fn page(&mut self, page: PageNo) -> Option<&mut Font> {
        if let Some(i) = self.pages.iter().position(|(n, _)| *n == page) {
            let entry = self.pages.remove(i);
            self.pages.push(entry);
        } else {
            if self.pages_missing.contains(&page) {
                return None;
            }
            match Font::load(&self.config.page_font_path(page)) {
                Some(font) => {
                    while self.pages.len() >= self.capacity.max(1) {
                        self.pages.remove(0);
                    }
                    self.pages.push((page, font));
                }
                None => {
                    self.pages_missing.push(page);
                    return None;
                }
            }
        }
        self.pages.last_mut().map(|(_, font)| font)
    }

    pub fn header(&mut self) -> Option<&mut Font> {
        if self.header.is_none() && !self.header_tried {
            self.header_tried = true;
            self.header = self.config.header_font.as_deref().and_then(Font::load);
        }
        self.header.as_mut()
    }

    pub fn fallback(&mut self) -> Option<&mut Font> {
        if self.fallback.is_none() && !self.fallback_tried {
            self.fallback_tried = true;
            self.fallback = self.config.fallback_font.as_deref().and_then(Font::load);
        }
        self.fallback.as_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_fonts() -> PathBuf {
        let root = match std::env::var_os("QURAN_TTY_DATA_DIR") {
            Some(dir) => PathBuf::from(dir),
            None => Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("data"),
        };
        root.join("fonts")
    }

    #[test]
    fn config_paths_follow_the_data_dir_layout() {
        let config = FontConfig::from_data_dir("/d");
        assert_eq!(config.page_font_path(3), PathBuf::from("/d/fonts/qpc-v1/p3.ttf"));
        assert_eq!(config.page_font_path(604), PathBuf::from("/d/fonts/qpc-v1/p604.ttf"));
        assert_eq!(config.header_font, Some(PathBuf::from("/d/fonts/qpc-v1/QCF_BSML.ttf")));
        assert_eq!(config.fallback_font, Some(PathBuf::from("/d/fonts/open/AmiriQuran.ttf")));
    }

    fn square(x: f32, y: f32, side: f32) -> Contour {
        let mut c = Contour::default();
        for (px, py) in [(x, y), (x + side, y), (x + side, y + side), (x, y + side)] {
            c.segments.push(if c.segments.is_empty() { Segment::Move(px, py) } else { Segment::Line(px, py) });
            c.touch(px, py);
        }
        c.segments.push(Segment::Close);
        c
    }

    #[test]
    fn stray_specks_are_dropped_but_dots_and_counters_stay() {
        let upm = 2048.0;
        let letter = || square(0.0, 0.0, 1200.0);
        let kept = |extra: Contour| without_specks(vec![letter(), extra], upm).len() == 2;
        // The fleck in page 158's font: 19 x 47 units, 3600 units to the left.
        assert!(!kept(square(-3633.0, 1882.0, 40.0)));
        // A dot is small but more than a speck, wherever it is.
        assert!(kept(square(-900.0, 1500.0, 150.0)));
        // A tiny counter inside the letter, or a tiny mark right beside it.
        assert!(kept(square(600.0, 600.0, 40.0)));
        assert!(kept(square(1300.0, 1250.0, 40.0)));
        // A glyph that is nothing but small things keeps them all.
        assert_eq!(without_specks(vec![square(0.0, 0.0, 40.0), square(3000.0, 0.0, 40.0)], upm).len(), 2);
    }

    #[test]
    fn the_flecks_in_the_page_fonts_are_gone() {
        let config = FontConfig::from_data_dir(data_fonts().parent().unwrap());
        // (page, code point of the word whose glyph carries a fleck far to
        // its left, in font units: -3633 on page 158, -1462 on page 556).
        for (page, code) in [(158u16, "\u{FB5A}"), (556, "\u{FB69}")] {
            let Some(mut font) = Font::load(&config.page_font_path(page)) else {
                eprintln!("SKIPPED the_flecks_in_the_page_fonts_are_gone: {} is missing", config.page_font_path(page).display());
                return;
            };
            let run = font.code_run(code).expect("the word is in its page font");
            let ink = run.ink().expect("ink");
            assert!(ink.x_min > -200.0, "page {page}: ink starts at {}", ink.x_min);
            assert!(ink.width() > 500.0 && ink.width() < run.advance + 700.0);
        }
    }

    #[test]
    fn garbage_is_not_a_font() {
        assert!(Font::from_bytes(Vec::new()).is_none());
        assert!(Font::from_bytes(b"<html>rate limited</html>".to_vec()).is_none());
    }

    #[test]
    fn missing_fonts_are_reported_not_cached() {
        let mut fonts = FontSet::new(FontConfig {
            page_font_dir: PathBuf::from("/nonexistent/quran-tty-fonts"),
            header_font: None,
            fallback_font: Some(PathBuf::from("/nonexistent/quran-tty-fonts/fallback.ttf")),
        });
        fonts.begin();
        assert!(fonts.page(1).is_none());
        assert!(fonts.page(1).is_none());
        assert_eq!(fonts.pages_missing, vec![1]);
        assert!(fonts.header().is_none());
        assert!(fonts.fallback().is_none());
        // A new render looks again, so a font downloaded meanwhile is found.
        fonts.begin();
        assert!(fonts.pages_missing.is_empty());
        assert!(!fonts.fallback_tried);
    }

    #[test]
    fn page_fonts_are_kept_least_recently_used_first() {
        let config = FontConfig::from_data_dir(data_fonts().parent().unwrap());
        let pages = [1u16, 2, 3, 604];
        if let Some(missing) = pages.iter().find(|p| !config.page_font_path(**p).exists()) {
            eprintln!("SKIPPED page_fonts_are_kept_least_recently_used_first: {} is missing", config.page_font_path(*missing).display());
            return;
        }
        let mut fonts = FontSet::new(config);
        fonts.capacity = 2;
        fonts.begin();
        let order = |fonts: &FontSet| fonts.pages.iter().map(|(n, _)| *n).collect::<Vec<_>>();
        assert!(fonts.page(1).is_some());
        assert!(fonts.page(2).is_some());
        assert_eq!(order(&fonts), [1, 2]);
        assert!(fonts.page(1).is_some());
        assert_eq!(order(&fonts), [2, 1], "a hit moves the font to the fresh end");
        assert!(fonts.page(3).is_some());
        assert_eq!(order(&fonts), [1, 3], "the stalest font is dropped");
        assert!(fonts.page(604).is_some());
        assert_eq!(order(&fonts), [3, 604]);
    }

    #[test]
    fn a_word_code_becomes_glyphs_laid_out_right_to_left() {
        let config = FontConfig::from_data_dir(data_fonts().parent().unwrap());
        let Some(mut font) = Font::load(&config.page_font_path(3)) else {
            eprintln!("SKIPPED a_word_code_becomes_glyphs_laid_out_right_to_left: {} is missing", config.page_font_path(3).display());
            return;
        };
        // Page 3, line 2: a word followed by its pause mark, two code points.
        let run = font.code_run("\u{FB62}\u{FB63}").expect("both code points are in the font");
        assert_eq!(run.glyphs.len(), 2);
        assert!(!run.fallback);
        assert!(run.glyphs[0].x > run.glyphs[1].x, "the first character is the rightmost glyph");
        assert_eq!(run.glyphs[1].x, 0.0);
        assert!(run.advance > 0.0 && run.advance_em() > 0.5);
        let ink = run.ink().expect("ink");
        assert!(ink.width() > 0.0 && ink.height() > 0.0);
        // Cached: the same Arc comes back.
        let again = font.code_run("\u{FB62}\u{FB63}").unwrap();
        assert!(Arc::ptr_eq(&run, &again));
        // A code point the font does not have is refused, not drawn as a box.
        assert!(font.code_run("\u{4E2D}").is_none());
    }
}
