//! Drawing. `draw` renders the whole app into a ratatui buffer and, for
//! overlay graphics backends, leaves the frame's image requests in the app
//! for `App::flush_images` to send once the buffer is on screen.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::Frame;

use crate::app::{hint_key, App, Hit, Mode, Overlay, Pending};
use crate::gfx::{GfxKind, Paint};
use crate::theme;

pub mod chrome;
mod compare;
mod home;
pub mod image;
mod journey;
mod overlays;
mod reader;
mod search;
mod settings;
mod study;
mod tafsir;
#[cfg(test)]
mod tests;

pub use image::PageLayer;
pub use reader::{reader_layout, ReaderLayout};

/// Image slots: a stable number for each place an image can appear.
pub mod slots {
    /// The mushaf page (reader and compact line view). With an overlay
    /// backend this is the paper and the highlight only.
    pub const PAGE: u32 = 1;
    /// Overlay backends: the page's ink, on top of `PAGE`. Moving the
    /// highlight then re-sends only the cheap bottom layer.
    pub const PAGE_INK: u32 = 2;
    /// The facing page of a two-page spread, and its ink.
    pub const PAGE2: u32 = 3;
    pub const PAGE2_INK: u32 = 4;

    /// Stacking order of a slot's image.
    pub fn z(slot: u32) -> i32 {
        if slot == PAGE_INK || slot == PAGE2_INK {
            2
        } else {
            1
        }
    }
    /// Study view: Arabic of the n-th visible ayah row.
    pub const STUDY_ROW: u32 = 100;
    /// Study view: the n-th visible word card.
    pub const WORD_CARD: u32 = 200;
    /// Study view: the large word in the side panel.
    pub const WORD_BIG: u32 = 300;
    /// Search: Arabic of the n-th visible result.
    pub const SEARCH_ROW: u32 = 400;
    /// Search: the preview.
    pub const PREVIEW: u32 = 500;
    /// Compare view: the ayah's Arabic.
    pub const COMPARE_AYAH: u32 = 600;
    /// Tafsir view: the ayah's Arabic.
    pub const TAFSIR_AYAH: u32 = 700;
    /// Tafsir view: the Arabic paragraphs in view, `TAFSIR_BLOCKS` of them.
    pub const TAFSIR_BLOCK: u32 = 710;
    pub const TAFSIR_BLOCKS: u32 = 100;
    /// Home screen: the page in the continue card.
    pub const HOME_PAGE: u32 = 800;
    /// The word lens: the word, large.
    pub const LENS_WORD: u32 = 900;
}

/// Mushaf page proportions, width over height, in pixels.
pub const PAGE_ASPECT: f32 = quran_tty_render::PAGE_ASPECT;

/// What a screen wants in the hint row and the status bar.
pub struct Chrome {
    pub hints: Vec<(&'static str, &'static str)>,
    pub status: chrome::Status<'static>,
}

impl App {
    /// Draw a frame. Pure: no terminal I/O happens here.
    pub fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        draw(self, area, frame.buffer_mut());
    }
}

/// "gfx kitty ✓" for the status bar.
pub fn gfx_label(app: &App) -> String {
    match app.gfx().kind() {
        GfxKind::Text => "gfx text".to_string(),
        kind => format!("gfx {} ✓", kind.name()),
    }
}

/// Count and pending keys, as vim shows them at the right of the status line.
fn pending_label(app: &App) -> String {
    let mut s = app.count.map(|n| n.to_string()).unwrap_or_default();
    match app.pending {
        Pending::G => s.push('g'),
        Pending::Mark => s.push('m'),
        Pending::None => {}
    }
    s
}

pub fn draw(app: &mut App, area: Rect, buf: &mut Buffer) {
    draw_screen(app, area, buf);
    // A sixel picture lives in its cells, and writing to them would erase
    // it: the frame skips them. When the picture goes, they are written
    // again (a skipped cell never equals a written one), which removes it.
    if app.gfx().inline() {
        for r in &app.images {
            let cells = r.area.intersection(buf.area);
            for y in cells.top()..cells.bottom() {
                for x in cells.left()..cells.right() {
                    buf[(x, y)].set_skip(true);
                }
            }
        }
    }
}

fn draw_screen(app: &mut App, area: Rect, buf: &mut Buffer) {
    app.images.clear();
    app.hits.clear();
    app.popup = None;
    let area = area.intersection(buf.area);
    chrome::clear(buf, area, Style::new().bg(theme::BG).fg(theme::TEXT));
    if area.is_empty() {
        return;
    }

    // Bottom up: status bar, hint row, a rule; the rest is the screen.
    let h = area.height;
    let (rest, status_area) = chrome::take_bottom(area, 1);
    let (rest, hint_area) = chrome::take_bottom(rest, u16::from(h >= 4));
    let (body, rule_area) = chrome::take_bottom(rest, u16::from(h >= 8));

    let mut chrome_spec = match app.mode {
        Mode::Reader => reader::draw(app, buf, area, body),
        Mode::Study => study::draw(app, buf, body),
        Mode::Search => search::draw(app, buf, body),
        Mode::Compare => compare::draw(app, buf, body),
        Mode::Tafsir => tafsir::draw(app, buf, body),
        Mode::Home => home::draw(app, buf, body),
        Mode::Journey => journey::draw(app, buf, body),
    };
    // While something plays, the status bar says so on every screen.
    if let Some(label) = app.listen_label() {
        chrome_spec.status.chip = "LISTEN";
        chrome_spec.status.chip_bg = theme::CHIP_LISTEN;
        chrome_spec.status.info = label;
    }
    if let Some(label) = app.recite_label() {
        chrome_spec.status.chip = "RECITE";
        chrome_spec.status.chip_bg = theme::CHIP_RECITE;
        chrome_spec.status.info = label;
    }
    if app.mode == Mode::Reader {
        if let Some(label) = app.hifz_label() {
            chrome_spec.status.chip = "HIFZ";
            chrome_spec.status.chip_bg = theme::CHIP_RECITE;
            chrome_spec.status.info = label;
        }
    }
    let pending = pending_label(app);
    if !pending.is_empty() {
        chrome_spec.status.right = pending;
    }

    chrome::hrule(buf, rule_area, theme::BORDER);
    match &app.message {
        Some(m) => chrome::message(buf, hint_area, &m.text, m.error),
        None => {
            let spots = chrome::hints(buf, hint_area, &chrome_spec.hints, Some(("?", "help")));
            app.hits.extend(spots.into_iter().filter_map(|(r, k)| Some((r, Hit::Key(hint_key(&k)?)))));
        }
    }
    chrome::status(buf, status_area, &chrome_spec.status);

    if matches!(app.overlay, Overlay::None) {
        return;
    }
    // A popup: dim what is behind it, as the mockups do, then draw it over
    // the screen, clear of the hint row and the status bar.
    dim(buf, Rect::new(area.x, area.y, area.width, area.height - status_area.height));
    let room = Rect::new(area.x, area.y, area.width, area.height - status_area.height - hint_area.height);
    // While a popup is open it takes every key, so nothing behind it is
    // clickable; a click beside it closes it. A popup may record its own.
    app.hits.clear();
    let popup = overlays::draw(app, buf, room);
    app.popup = Some(popup);
    // The terminal would draw images over the popup, so the ones it covers
    // are withdrawn for as long as it is open.
    if app.gfx().paint_mode() == Paint::Overlay {
        app.images.retain(|r| !r.area.intersects(popup));
    }
}

/// Fade a region towards the background colour.
fn dim(buf: &mut Buffer, area: Rect) {
    let Color::Rgb(br, bg, bb) = theme::BG else { return };
    let fade = |c: Color| match c {
        Color::Rgb(r, g, b) => {
            let mix = |v: u8, base: u8| ((v as u32 * 30 + base as u32 * 70) / 100) as u8;
            Color::Rgb(mix(r, br), mix(g, bg), mix(b, bb))
        }
        other => other,
    };
    let area = area.intersection(buf.area);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.fg = fade(cell.fg);
                cell.bg = fade(cell.bg);
            }
        }
    }
}
