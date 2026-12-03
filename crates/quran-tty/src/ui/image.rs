//! From "this ayah, this rectangle" to pixels on screen: render through the
//! cache, crop or pad to a whole number of cells, then either paint cells
//! (half-blocks) or record an image request (overlay backends).

use std::rc::Rc;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use quran_tty_core::{AyahRef, Bitmap, PageNo, PageOptions, Rendered, Result, Rgba, TextOptions, Theme, Word};

use crate::app::App;
use crate::cache::{mix, RenderKey};
use crate::gfx::{ImageRequest, Paint};
use crate::pixels::{self, HAlign};
use crate::theme::theme_key;

/// A rendered image and the number that identifies its pixels.
pub type Image = (Rc<Rendered>, u64);

/// The mushaf page at exactly `width` x `height` pixels.
pub fn page_image(
    app: &mut App,
    page: PageNo,
    width: u32,
    height: u32,
    frame: bool,
    highlight: Option<AyahRef>,
) -> Result<Image> {
    let theme = app.theme.core();
    page_image_themed(app, page, width, height, frame, highlight, theme)
}

/// One layer of a page drawn in two layers, for overlay backends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageLayer {
    /// Paper and the highlight, no ink. Changes when the selected ayah does.
    Base,
    /// Ink, markers and frame on a transparent background. Changes only
    /// with the page.
    Ink,
}

impl PageLayer {
    /// The colours that make the renderer draw only this layer.
    pub fn theme(self, full: Theme) -> Theme {
        match self {
            PageLayer::Base => Theme { ink: Rgba::TRANSPARENT, marker: Rgba::TRANSPARENT, ..full },
            PageLayer::Ink => Theme { paper: Rgba::TRANSPARENT, ..full },
        }
    }
}

/// One layer of the page. Both layers are laid out identically (same size,
/// same frame setting), so stacking `Ink` on `Base` gives the whole page.
pub fn page_layer(
    app: &mut App,
    layer: PageLayer,
    page: PageNo,
    width: u32,
    height: u32,
    frame: bool,
    highlight: Option<AyahRef>,
) -> Result<Image> {
    let theme = layer.theme(app.theme.core());
    let highlight = if layer == PageLayer::Base { highlight } else { None };
    page_image_themed(app, page, width, height, frame, highlight, theme)
}

fn page_image_themed(
    app: &mut App,
    page: PageNo,
    width: u32,
    height: u32,
    frame: bool,
    highlight: Option<AyahRef>,
    theme: Theme,
) -> Result<Image> {
    let key = RenderKey::Page { page, width, height, theme: theme_key(&theme), highlight, frame };
    let id = key.id();
    let data = app.page_data(page)?;
    let opts = PageOptions { width, height, theme, highlight, frame };
    let App { cache, renderer, .. } = app;
    let img = cache.get_or_render(key, || renderer.render_page(&data, &opts))?;
    Ok((img, id))
}

/// A run of words wrapped to `width` pixels.
pub fn text_image(
    app: &mut App,
    words: &[Word],
    width: u32,
    font_px: f32,
    theme: Theme,
    highlight_word: Option<u32>,
) -> Result<Image> {
    let key = RenderKey::Text {
        first_word: words.first().map_or(0, |w| w.id),
        count: words.len() as u32,
        width,
        font_cpx: (font_px * 100.0).round().max(0.0) as u32,
        theme: theme_key(&theme),
        highlight_word,
    };
    let id = key.id();
    let opts = TextOptions { width, font_px, theme, highlight_word };
    let App { cache, renderer, .. } = app;
    let img = cache.get_or_render(key, || renderer.render_text(words, &opts))?;
    Ok((img, id))
}

/// Free Arabic text wrapped to `width` pixels. `words` are the words of
/// `text`, which also identifies the picture.
pub fn prose_image(app: &mut App, text: &str, words: &[Word], width: u32, font_px: f32, theme: Theme) -> Result<Image> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let key = RenderKey::Prose {
        text: h.finish(),
        width,
        font_cpx: (font_px * 100.0).round().max(0.0) as u32,
        theme: theme_key(&theme),
    };
    let id = key.id();
    let opts = TextOptions { width, font_px, theme, highlight_word: None };
    let App { cache, renderer, .. } = app;
    let img = cache.get_or_render(key, || renderer.render_text(words, &opts))?;
    Ok((img, id))
}

/// Put a bitmap that is already exactly `area` in size on screen.
fn place(app: &mut App, buf: &mut Buffer, slot: u32, area: Rect, key: u64, bitmap: Rc<Bitmap>) {
    if area.is_empty() || area.intersection(buf.area) != area {
        return;
    }
    match app.gfx.paint_mode() {
        Paint::Cells => app.gfx.paint(buf, area, &bitmap),
        // The terminal draws over these cells; they stay blank.
        Paint::Overlay => {
            let backdrop = match buf[(area.x, area.y)].bg {
                ratatui::style::Color::Rgb(r, g, b) => (r, g, b),
                _ => match crate::theme::BG {
                    ratatui::style::Color::Rgb(r, g, b) => (r, g, b),
                    _ => (0, 0, 0),
                },
            };
            app.images.push(ImageRequest { slot, area, key, z: super::slots::z(slot), bitmap, backdrop })
        }
        Paint::Text => {}
    }
}

/// One composed bitmap is kept per slot and reused while its key holds, so
/// an unchanged screen costs no pixel work.
fn composed(app: &mut App, slot: u32, key: u64, make: impl FnOnce() -> Bitmap) -> Rc<Bitmap> {
    if let Some((k, b)) = app.composed.get(&slot) {
        if *k == key {
            return b.clone();
        }
    }
    let b = Rc::new(make());
    app.composed.insert(slot, (key, b.clone()));
    b
}

/// Colour of the patch behind the word being recited.
pub const SPOKEN_WORD: Rgba = Rgba(0xE0, 0x96, 0x2A, 0x78);
/// Behind a word the recogniser heard go wrong, and one it only suspects.
pub const MISTAKE: Rgba = Rgba(0xD8, 0x3A, 0x3A, 0x70);
pub const SUSPECTED: Rgba = Rgba(0xD8, 0x3A, 0x3A, 0x30);

/// `img` with the given words marked, and the key of those pixels. The
/// marked copy is kept per slot, so a mark is drawn once however many
/// frames show it. When none of the words is in the image, `None`.
pub fn marked(app: &mut App, slot: u32, key: u64, img: &Rendered, marks: &[(u32, Rgba)]) -> Option<(Rc<Bitmap>, u64)> {
    let found: Vec<(quran_tty_core::Rect, Rgba)> = marks
        .iter()
        .filter_map(|(id, colour)| img.words.iter().find(|b| b.word_id == *id).map(|b| (b.rect, *colour)))
        .collect();
    if found.is_empty() {
        return None;
    }
    let mut parts = vec![0x5350_4f4b];
    for (id, colour) in marks {
        parts.push(*id as u64);
        parts.push(u32::from_be_bytes([colour.0, colour.1, colour.2, colour.3]) as u64);
    }
    let key = mix(key, &parts);
    // A cache entry of its own, apart from the slot's cropped bitmap.
    let bitmap = composed(app, slot | 0x4000_0000, key, || {
        let mut copy = img.bitmap.clone();
        for (rect, colour) in &found {
            // The box is as tall as the line slot; the patch hugs the word.
            let trim = rect.h / 7;
            pixels::tint_rect(
                &mut copy,
                rect.x.saturating_sub(2),
                rect.y + trim,
                rect.w + 4,
                rect.h.saturating_sub(trim * 2),
                rect.h / 5,
                *colour,
            );
        }
        copy
    });
    Some((bitmap, key))
}

/// The word the lens is on.
pub const LENS_WORD: Rgba = Rgba(0x6C, 0xC5, 0xB0, 0x70);

/// `src` (a picture of `img`) with words covered over, for hifz: a rounded
/// patch of `colour` over each word, or over all but its first letter (the
/// right-hand end, Arabic being written from the right).
pub fn covered(
    app: &mut App,
    slot: u32,
    key: u64,
    src: &Bitmap,
    img: &Rendered,
    covers: &[(u32, crate::app::Cover)],
    colour: Rgba,
) -> Option<(Rc<Bitmap>, u64)> {
    use crate::app::Cover;
    let found: Vec<(quran_tty_core::Rect, Cover)> = covers
        .iter()
        .filter_map(|(id, c)| img.words.iter().find(|b| b.word_id == *id).map(|b| (b.rect, *c)))
        .collect();
    if found.is_empty() {
        return None;
    }
    let mut parts = vec![0x4849_465a, u32::from_be_bytes([colour.0, colour.1, colour.2, colour.3]) as u64];
    for (id, c) in covers {
        parts.push(*id as u64 * 2 + u64::from(*c == Cover::AllButFirst));
    }
    let key = mix(key, &parts);
    let bitmap = composed(app, slot | 0x2000_0000, key, || {
        let mut copy = src.clone();
        for (rect, cover) in &found {
            let trim = rect.h / 4;
            let w = match cover {
                Cover::Whole => rect.w + 2,
                // Leave the first letter: about a third of the word, or
                // more for a short one.
                Cover::AllButFirst => rect.w.saturating_sub((rect.w / 3).max(rect.h / 3)),
            };
            if w == 0 {
                continue;
            }
            pixels::tint_rect(&mut copy, rect.x.saturating_sub(1), rect.y + trim, w, rect.h.saturating_sub(trim * 2), rect.h / 6, colour);
        }
        copy
    });
    Some((bitmap, key))
}

/// Show `src` in `area`, padded with `fill` (or cut) to the cell grid.
#[allow(clippy::too_many_arguments)]
pub fn place_fitted(
    app: &mut App,
    buf: &mut Buffer,
    slot: u32,
    area: Rect,
    key: u64,
    src: &Bitmap,
    align: HAlign,
    vcenter: bool,
    fill: Rgba,
) {
    if area.is_empty() {
        return;
    }
    let (cw, ch) = app.gfx.cell_px();
    let (w, h) = (area.width as u32 * cw as u32, area.height as u32 * ch as u32);
    let fill_bits = u32::from_be_bytes([fill.0, fill.1, fill.2, fill.3]) as u64;
    let key = mix(key, &[w as u64, h as u64, align as u64, vcenter as u64, fill_bits]);
    let bitmap = composed(app, slot, key, || {
        if src.width == w && src.height == h {
            src.clone()
        } else {
            pixels::fit(src, w, h, align, vcenter, fill)
        }
    });
    place(app, buf, slot, area, key, bitmap);
}

/// Show the part of `src` that starts `top` pixels down, as tall as `area`.
pub fn place_window(app: &mut App, buf: &mut Buffer, slot: u32, area: Rect, key: u64, src: &Bitmap, top: u32) {
    if area.is_empty() {
        return;
    }
    let (cw, ch) = app.gfx.cell_px();
    let (w, h) = (area.width as u32 * cw as u32, area.height as u32 * ch as u32);
    let key = mix(key, &[w as u64, h as u64, top as u64, u64::MAX]);
    let bitmap = composed(app, slot, key, || pixels::crop(src, 0, top, w, h));
    place(app, buf, slot, area, key, bitmap);
}

/// Where to scroll a page that is taller than its viewport so the selected
/// ayah is in view: centred when it fits, else its first line near the top.
pub fn viewport_top(img: &Rendered, at: AyahRef, view_h: u32) -> u32 {
    let full_h = img.bitmap.height;
    if full_h <= view_h {
        return 0;
    }
    let mut span: Option<(u32, u32)> = None;
    for b in img.words.iter().filter(|b| b.at == at) {
        let (y0, y1) = (b.rect.y, b.rect.y + b.rect.h);
        span = Some(span.map_or((y0, y1), |(a, z)| (a.min(y0), z.max(y1))));
    }
    let Some((y0, y1)) = span else { return 0 };
    let top = if y1 - y0 <= view_h {
        ((y0 + y1) / 2).saturating_sub(view_h / 2)
    } else {
        // Leave a little of the line above in view.
        y0.saturating_sub(view_h / 6)
    };
    top.min(full_h - view_h)
}

/// For the line view: a window of whole lines around the selected ayah.
/// Returns (top, height) in pixels, the height being at most `max_h`.
///
/// The distance between lines is measured from the word boxes, so this
/// makes no assumption about the renderer's margins.
pub fn line_window(img: &Rendered, at: AyahRef, max_h: u32, lines_per_page: u8) -> (u32, u32) {
    let full_h = img.bitmap.height;
    if full_h <= max_h {
        return (0, full_h);
    }
    let rough = (full_h / lines_per_page.max(1) as u32).max(1);
    // Vertical centres of the lines: word centres, merged when close.
    let mut centres: Vec<u32> = img.words.iter().map(|b| b.rect.y + b.rect.h / 2).collect();
    centres.sort_unstable();
    let mut lines: Vec<u32> = Vec::new();
    for c in centres {
        match lines.last() {
            Some(&last) if c - last < rough / 2 => {}
            _ => lines.push(c),
        }
    }
    let mut gaps: Vec<u32> = lines.windows(2).map(|w| w[1] - w[0]).filter(|g| *g < rough * 2).collect();
    gaps.sort_unstable();
    let pitch = gaps.get(gaps.len() / 2).copied().unwrap_or(rough).max(1);

    let mut span: Option<(u32, u32)> = None;
    for b in img.words.iter().filter(|b| b.at == at) {
        let c = b.rect.y + b.rect.h / 2;
        span = Some(span.map_or((c, c), |(a, z)| (a.min(c), z.max(c))));
    }
    let Some((first, last)) = span else { return (0, max_h.min(full_h)) };
    // Lines the ayah covers, and how many fit.
    let own = (last - first + pitch / 2) / pitch + 1;
    let mut fit = (max_h / pitch).max(1);
    // The same number of lines above and below the ayah.
    if fit > own && (fit - own) % 2 == 1 {
        fit -= 1;
    }
    let height = (fit * pitch).min(max_h);
    let before = if own >= fit { 0 } else { (fit - own) / 2 };
    let top = first.saturating_sub(pitch / 2 + before * pitch);
    // Stay on the block of text: no page margin above the first line or
    // below the last one while there are lines to show instead.
    let block_top = lines.first().map_or(0, |c| c.saturating_sub(pitch / 2));
    let block_end = lines.last().map_or(full_h, |c| (c + pitch / 2).min(full_h));
    let latest = block_end.saturating_sub(height).max(block_top);
    (top.clamp(block_top, latest).min(full_h - height), height)
}

/// The horizontal extent of the words in an image, with a margin, as
/// (x, width). Used to centre a single word whatever side the renderer
/// aligned it to.
pub fn ink_extent(img: &Rendered, margin: u32) -> (u32, u32) {
    let w = img.bitmap.width;
    let mut span: Option<(u32, u32)> = None;
    for b in &img.words {
        let (x0, x1) = (b.rect.x, b.rect.x + b.rect.w);
        span = Some(span.map_or((x0, x1), |(a, z)| (a.min(x0), z.max(x1))));
    }
    match span {
        Some((x0, x1)) => {
            let x0 = x0.saturating_sub(margin);
            let x1 = (x1 + margin).min(w);
            (x0, x1.saturating_sub(x0).max(1))
        }
        None => (0, w),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quran_tty_core::WordBox;

    fn img(h: u32, boxes: &[(u16, u32, u32)]) -> Rendered {
        Rendered {
            bitmap: Bitmap::new(10, h),
            words: boxes
                .iter()
                .map(|&(ayah, y, bh)| WordBox {
                    word_id: 0,
                    at: AyahRef::new(1, ayah),
                    rect: quran_tty_core::Rect { x: 2, y, w: 4, h: bh },
                })
                .collect(),
        }
    }

    #[test]
    fn viewport_centres_the_selected_ayah() {
        let page = img(1000, &[(1, 100, 20), (2, 500, 20), (3, 950, 20)]);
        assert_eq!(viewport_top(&page, AyahRef::new(1, 2), 200), 410);
        // Clamped at both ends.
        assert_eq!(viewport_top(&page, AyahRef::new(1, 1), 400), 0);
        assert_eq!(viewport_top(&page, AyahRef::new(1, 3), 200), 800);
        // Unknown ayah, or a page that fits: top.
        assert_eq!(viewport_top(&page, AyahRef::new(9, 9), 200), 0);
        assert_eq!(viewport_top(&page, AyahRef::new(1, 2), 2000), 0);
    }

    #[test]
    fn viewport_starts_a_long_ayah_near_its_top() {
        let page = img(1000, &[(1, 300, 20), (1, 800, 20)]);
        let top = viewport_top(&page, AyahRef::new(1, 1), 120);
        assert!((300 - 120..=300).contains(&top), "{top}");
    }

    #[test]
    fn line_window_shows_whole_lines() {
        // Lines every 100 px starting at y = 50 (centres 60, 160, ...).
        let boxes: Vec<(u16, u32, u32)> = (0..10).map(|i| (i as u16 + 1, 50 + i * 100, 20)).collect();
        let page = img(1100, &boxes);
        // Three lines fit in 330 px: one above, the ayah's, one below.
        let (top, h) = line_window(&page, AyahRef::new(1, 5), 330, 15);
        assert_eq!(h, 300);
        assert_eq!(top, 460 - 50 - 100);
        // First line: nothing above it to show.
        let (top, _) = line_window(&page, AyahRef::new(1, 1), 330, 15);
        assert_eq!(top, 10);
        // Last line: the window ends with it, not in the bottom margin.
        let (top, h) = line_window(&page, AyahRef::new(1, 10), 330, 15);
        assert_eq!(top + h, 1010);
        // Room for a single line only.
        let (top, h) = line_window(&page, AyahRef::new(1, 5), 120, 15);
        assert_eq!((top, h), (410, 100));
        // A page that fits is shown whole; an unknown ayah starts at the top.
        assert_eq!(line_window(&page, AyahRef::new(1, 5), 2000, 15), (0, 1100));
        assert_eq!(line_window(&page, AyahRef::new(7, 7), 330, 15).0, 0);
    }

    #[test]
    fn line_window_keeps_a_two_line_ayah_together() {
        let boxes = [(1, 50, 20), (2, 150, 20), (2, 250, 20), (3, 350, 20), (4, 450, 20)];
        let page = img(600, &boxes);
        // Four lines fit: one above, the two of the ayah, one below.
        let (top, h) = line_window(&page, AyahRef::new(1, 2), 420, 6);
        assert_eq!((top, h), (10, 400));
        // Room for three: an uneven split is not used, the ayah stands alone.
        let (top, h) = line_window(&page, AyahRef::new(1, 2), 320, 6);
        assert_eq!((top, h), (110, 200));
        // Only two fit: exactly the ayah.
        let (top, h) = line_window(&page, AyahRef::new(1, 2), 200, 6);
        assert_eq!((top, h), (110, 200));
    }

    #[test]
    fn ink_extent_covers_the_words() {
        let page = img(10, &[(1, 0, 5)]);
        assert_eq!(ink_extent(&page, 1), (1, 6));
        assert_eq!(ink_extent(&page, 50), (0, 10));
        assert_eq!(ink_extent(&img(10, &[]), 3), (0, 10));
    }
}
