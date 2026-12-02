//! Tafsir view: the ayah on top, the commentary underneath as one long
//! scroll of headings and paragraphs.
//!
//! Paragraphs a terminal can show are terminal text. Paragraphs in Arabic
//! script (quoted ayahs in an English tafsir, or a whole Arabic tafsir) are
//! drawn as pictures like every other piece of Arabic in quran-tty, because
//! terminals do not join Arabic letters reliably. In text mode they are
//! left to the terminal.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use quran_tty_core::{AyahRef, Word, WordKind};

use super::chrome::{self, bold, fg, put, put_fit, put_right, Status};
use super::image::{place_window, prose_image, Image};
use super::reader::position_label;
use super::study::{arabic_of, draw_arabic, font_px};
use super::{gfx_label, slots, Chrome};
use crate::app::{App, TafsirLayout, TafsirStatus};
use crate::cache::mix;
use crate::gfx::Paint;
use crate::pixels::cells_for;
use crate::tafsir::{Block, Entry};
use crate::text::wrap;
use crate::theme;

/// Widest the text column gets: longer lines are tiring to read.
const MAX_TEXT_W: u16 = 96;
/// Arabic prose size, in cell heights.
const PROSE_LINES: f32 = 1.3;

/// The words of an Arabic paragraph, in the shape the renderer takes. With
/// no glyph code they are set in the Unicode font.
fn prose_words(text: &str) -> Vec<Word> {
    text.split_whitespace()
        .enumerate()
        .map(|(i, w)| Word {
            id: i as u32 + 1,
            at: AyahRef::new(0, 0),
            page: 0,
            position: (i as u16).saturating_add(1),
            kind: WordKind::Word,
            text: w.to_string(),
            glyph: None,
        })
        .collect()
}

/// An Arabic paragraph as a picture `cols` cells wide, when pictures can be
/// shown and the font can draw it.
fn arabic_image(app: &mut App, text: &str, cols: u16) -> Option<Image> {
    if app.gfx().paint_mode() == Paint::Text {
        return None;
    }
    let (cw, _) = app.gfx().cell_px();
    let size = font_px(app, PROSE_LINES);
    prose_image(app, text, &prose_words(text), cols as u32 * cw as u32, size, theme::on_dark(false)).ok()
}

/// Rows a block takes at `cols` columns.
fn block_rows(app: &mut App, block: &Block, cols: u16) -> u16 {
    let lines = |s: &str| wrap(s, cols.max(1) as usize).len().min(u16::MAX as usize) as u16;
    match block {
        Block::Heading(s) | Block::Text(s) => lines(s),
        Block::Arabic(s) => match arabic_image(app, s, cols) {
            Some(img) => cells_for(img.0.bitmap.height, app.gfx().cell_px().1).max(1),
            None => lines(s),
        },
    }
}

/// Blank rows above block `i`: one between blocks, two above a heading,
/// none between two Arabic paragraphs (their pictures carry a margin).
fn gap_before(blocks: &[Block], i: usize) -> u16 {
    if i == 0 {
        return 0;
    }
    match (&blocks[i - 1], &blocks[i]) {
        (_, Block::Heading(_)) => 2,
        (Block::Arabic(_), Block::Arabic(_)) => 0,
        _ => 1,
    }
}

/// Heights of all blocks at this width, measured once and kept.
fn layout(app: &mut App, entry: &Entry, cols: u16) -> Vec<u16> {
    let (cw, ch) = app.gfx().cell_px();
    let text_mode = app.gfx().paint_mode() == Paint::Text;
    let key = mix(
        entry as *const Entry as u64,
        &[cols as u64, cw as u64, ch as u64, app.zoom().to_bits() as u64, text_mode as u64, entry.blocks.len() as u64],
    );
    if let Some(l) = app.tafsir.layout.as_ref().filter(|l| l.key == key) {
        return l.rows.clone();
    }
    let rows: Vec<u16> = entry.blocks.iter().map(|b| block_rows(app, b, cols)).collect();
    app.tafsir.layout = Some(TafsirLayout { key, rows: rows.clone() });
    rows
}

/// Draw the part of the entry that is in view. Returns the total height.
fn draw_entry(app: &mut App, buf: &mut Buffer, area: Rect, entry: &Entry) -> u16 {
    let cols = area.width;
    let heights = layout(app, entry, cols);
    let total: u32 = heights.iter().enumerate().map(|(i, h)| (*h + gap_before(&entry.blocks, i)) as u32).sum();
    let total = total.min(u16::MAX as u32) as u16;
    app.tafsir.view_rows = area.height;
    app.tafsir.max_scroll = total.saturating_sub(area.height);
    app.tafsir.scroll = app.tafsir.scroll.min(app.tafsir.max_scroll);
    let (first, end) = (app.tafsir.scroll as u32, app.tafsir.scroll as u32 + area.height as u32);
    let ch = app.gfx().cell_px().1;

    let mut row = 0u32;
    for (i, block) in entry.blocks.iter().enumerate() {
        row += gap_before(&entry.blocks, i) as u32;
        let (top, bottom) = (row, row + heights[i] as u32);
        row = bottom;
        if bottom <= first {
            continue;
        }
        if top >= end {
            break;
        }
        // Rows of this block cut off above the view, and where it starts.
        let cut = first.saturating_sub(top) as u16;
        let y = area.y + top.saturating_sub(first) as u16;
        let shown = (bottom.min(end) - top.max(first)) as u16;
        match block {
            Block::Heading(s) | Block::Text(s) => {
                let style = if matches!(block, Block::Heading(_)) { bold(theme::ACCENT) } else { fg(theme::TEXT) };
                for (n, line) in wrap(s, cols.max(1) as usize).iter().enumerate().skip(cut as usize).take(shown as usize) {
                    put_fit(buf, area.x, y + (n as u16 - cut), cols, line, style);
                }
            }
            Block::Arabic(s) => match arabic_image(app, s, cols) {
                Some(img) => {
                    let rect = Rect::new(area.x, y, cols, shown);
                    let slot = slots::TAFSIR_BLOCK + (i as u32 % slots::TAFSIR_BLOCKS);
                    place_window(app, buf, slot, rect, img.1, &img.0.bitmap, cut as u32 * ch as u32);
                }
                None => {
                    for (n, line) in wrap(s, cols.max(1) as usize).iter().enumerate().skip(cut as usize).take(shown as usize) {
                        put_right(buf, Rect::new(area.x, y + (n as u16 - cut), cols, 1), line, fg(theme::BRIGHT));
                    }
                }
            },
        }
    }
    total
}

fn side_panel(app: &mut App, buf: &mut Buffer, area: Rect) {
    let inner = chrome::inset(area, 2, 1);
    if inner.is_empty() {
        return;
    }
    let mut y = inner.y;
    let bottom = inner.bottom();
    let w = inner.width as usize;
    let mut line = |buf: &mut Buffer, s: &str, style| {
        if y < bottom {
            put_fit(buf, inner.x, y, inner.width, s, style);
        }
        y += 1;
    };
    line(buf, "TAFSIR", fg(theme::DIM));
    for l in wrap(&app.tafsir.source.1, w) {
        line(buf, &l, fg(theme::BRIGHT));
    }
    if let Some(entry) = app.tafsir.entry().filter(|e| e.covers.len() > 1) {
        line(buf, "", fg(theme::DIM));
        line(buf, "COVERS", fg(theme::DIM));
        line(buf, &format!("{} together", entry.covers_label()), fg(theme::TEXT));
    }
    line(buf, "", fg(theme::DIM));
    // The ayah's meaning, for a reader who came for the commentary.
    let translation = app.ayah_data(app.cur).ok().and_then(|a| a.translation.clone());
    if let Some(t) = translation {
        line(buf, "TRANSLATION", fg(theme::DIM));
        for l in wrap(&t, w).into_iter().take(12) {
            line(buf, &l, fg(theme::TEXT));
        }
        line(buf, "", fg(theme::DIM));
    }
    for l in wrap("Fetched from quran.com when first read, then kept on this machine. s chooses another tafsir.", w) {
        line(buf, &l, fg(theme::DIMMER));
    }
}

pub fn draw(app: &mut App, buf: &mut Buffer, body: Rect) -> Chrome {
    let panel_w = if body.width >= 110 { 34 } else { 0 };
    let (main, side) = chrome::take_right(body, panel_w);
    if panel_w > 0 {
        let (rule, panel) = chrome::take_left(side, 1);
        chrome::vrule(buf, rule, theme::BORDER);
        side_panel(app, buf, panel);
    }

    let at = app.cur;
    let name = app.tafsir.source.1.clone();
    let inner = chrome::inset(main, 2, 0);
    let mut place = "…".to_string();
    if inner.width >= 20 && inner.height >= 4 {
        let mut y = inner.y;
        put(buf, inner.x, y, inner.width, &name, bold(theme::ACCENT));
        let covers = app.tafsir.entry().map(|e| e.covers_label()).filter(|_| app.tafsir.at == at).unwrap_or_else(|| at.to_string());
        if crate::text::width(&name) + crate::text::width(&covers) + 4 <= inner.width as usize {
            put_right(buf, Rect::new(inner.x, y, inner.width, 1), &covers, fg(theme::DIM));
        }
        y += 1;
        chrome::hrule(buf, Rect::new(main.x, y, main.width, 1), theme::BORDER);
        y += 1;

        // The ayah itself, kept in view while the commentary scrolls.
        let max_rows = (inner.height / 4).clamp(1, 6);
        let arabic = arabic_of(app, at, false, inner.width, max_rows);
        let rows = arabic.rows().min(inner.bottom().saturating_sub(y));
        draw_arabic(app, buf, slots::TAFSIR_AYAH, Rect::new(inner.x, y, inner.width, rows), &arabic, fg(theme::BRIGHT));
        y += rows;
        if y < inner.bottom() {
            chrome::hrule(buf, Rect::new(main.x, y, main.width, 1), theme::ROW_RULE);
            y += 1;
        }

        let cols = inner.width.min(MAX_TEXT_W);
        let area = Rect::new(inner.x, y, cols, inner.bottom().saturating_sub(y));
        let status = app.tafsir.status.clone();
        let note = |buf: &mut Buffer, lines: Vec<(String, ratatui::style::Style)>| {
            let mut y = area.y;
            for (text, style) in lines {
                for l in wrap(&text, cols.max(1) as usize) {
                    if y < area.bottom() {
                        put_fit(buf, area.x, y, cols, &l, style);
                    }
                    y += 1;
                }
            }
        };
        match status {
            _ if area.height == 0 => {}
            TafsirStatus::Loading => note(buf, vec![(format!("Fetching {name} for {at}…"), fg(theme::DIM))]),
            TafsirStatus::Failed(e) => note(
                buf,
                vec![
                    (format!("Could not get {name} for {at}: {e}"), fg(theme::ERROR)),
                    (String::new(), fg(theme::DIM)),
                    ("R tries again. s chooses another tafsir.".to_string(), fg(theme::DIM)),
                ],
            ),
            TafsirStatus::Ready(entry) if entry.blocks.is_empty() => note(
                buf,
                vec![
                    (format!("{name} has nothing for {at}."), fg(theme::DIM)),
                    (String::new(), fg(theme::DIM)),
                    ("J and K move to the next and previous ayah. s chooses another tafsir.".to_string(), fg(theme::DIM)),
                ],
            ),
            TafsirStatus::Ready(entry) => {
                let total = draw_entry(app, buf, area, &entry);
                let (scroll, max) = (app.tafsir.scroll, app.tafsir.max_scroll);
                place = match (scroll, max) {
                    (_, 0) => "all".to_string(),
                    (0, _) => "top".to_string(),
                    (s, m) if s >= m => "end".to_string(),
                    (s, _) => format!("{}%", (s as u32 + area.height as u32) * 100 / total.max(1) as u32),
                };
            }
        }
    }

    Chrome {
        hints: vec![("j/k", "scroll"), ("f/b", "page"), ("J/K", "ayah"), ("s", "tafsir"), ("esc", "back")],
        status: Status {
            chip: "TAFSIR",
            chip_bg: theme::CHIP_TAFSIR,
            pos: format!("{} · tafsir", position_label(app)),
            info: format!("{name} · {place}"),
            right: app.info.name.clone(),
            gfx: gfx_label(app),
        },
    }
}
