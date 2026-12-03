//! Study view: one ayah per row, translation underneath; the selected ayah
//! is expanded with a card per word, and a side panel shows the selected
//! word. Root, lemma and grammar are not in the data contract yet, so the
//! panel leaves them out rather than inventing them.

use std::rc::Rc;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use quran_tty_core::{AyahRef, Rgba, Word, WordInfo, WordKind};

use super::chrome::{self, bold, fg, italic, put, put_center, put_fit, put_right, Status};
use super::image::{ink_extent, place_fitted, place_window, text_image, Image};
use super::reader::position_label;
use super::{gfx_label, slots, Chrome};
use crate::app::{App, Hit};
use crate::gfx::Paint;
use crate::pixels::{self, cells_for, HAlign};
use crate::text::wrap;
use crate::theme;

const CARD_W: u16 = 18;
const CARD_GAP: u16 = 1;
/// Card rows shown at once (a long ayah has more words than fit).
const CARD_ROWS: usize = 2;

pub(super) enum Arabic {
    /// `top`: pixels scrolled off when the image is taller than `rows`.
    Image { img: Image, rows: u16, top: u32 },
    Text(Vec<String>),
    Failed(String),
}

impl Arabic {
    pub(super) fn rows(&self) -> u16 {
        match self {
            Arabic::Image { rows, .. } => *rows,
            Arabic::Text(lines) => lines.len() as u16,
            Arabic::Failed(_) => 1,
        }
    }
}

struct Cards {
    words: Vec<WordInfo>,
    per_row: usize,
    first_row: usize,
    rows_shown: usize,
    img_rows: u16,
    /// Lines given to the gloss (1 or 2).
    gloss_rows: u16,
}

impl Cards {
    /// Border, picture, transliteration, gloss.
    fn card_height(&self) -> u16 {
        self.img_rows + 3 + self.gloss_rows
    }

    fn height(&self) -> u16 {
        self.rows_shown as u16 * self.card_height()
    }

    /// Show the card row that holds word `sel`.
    fn scroll_to(&mut self, sel: usize) {
        let total = self.words.len().div_ceil(self.per_row);
        self.rows_shown = self.rows_shown.clamp(1, total);
        let sel_row = sel.min(self.words.len() - 1) / self.per_row;
        self.first_row = (sel_row / self.rows_shown * self.rows_shown).min(total - self.rows_shown);
    }
}

struct RowPlan {
    at: AyahRef,
    selected: bool,
    arabic: Arabic,
    translation: Vec<String>,
    translit: Vec<String>,
    cards: Option<Cards>,
}

impl RowPlan {
    fn height(&self) -> u16 {
        let mut h = self.arabic.rows() + self.translation.len() as u16 + self.translit.len() as u16;
        if let Some(c) = &self.cards {
            h += 1 + c.height();
        }
        // The selected row ends with a blank line; every row with a rule.
        h + u16::from(self.selected) + 1
    }
}

fn cut_lines(mut lines: Vec<String>, max: usize) -> Vec<String> {
    if lines.len() > max {
        lines.truncate(max.max(1));
        if let Some(last) = lines.last_mut() {
            last.push_str(" …");
        }
    }
    lines
}

/// Font size in pixels for a multiple of the cell height.
pub(super) fn font_px(app: &App, lines: f32) -> f32 {
    (app.gfx().cell_px().1 as f32 * lines * app.zoom()).max(4.0)
}

/// The Arabic of an ayah, sized for `content_w` cells.
pub(super) fn arabic_of(app: &mut App, at: AyahRef, selected: bool, content_w: u16, max_rows: u16) -> Arabic {
    let all = match app.words_of(at) {
        Ok(w) => w,
        Err(e) => return Arabic::Failed(e.to_string()),
    };
    if app.gfx().paint_mode() == Paint::Text {
        let mut text: Vec<String> = Vec::new();
        for w in all.iter() {
            match w.word.kind {
                WordKind::Word => text.push(w.word.text.clone()),
                WordKind::AyahEnd => text.push(format!("﴿{}﴾", w.word.text)),
            }
        }
        return Arabic::Text(cut_lines(wrap(&text.join(" "), content_w.max(1) as usize), max_rows as usize));
    }
    let words: Vec<Word> = all.iter().map(|w| w.word.clone()).collect();
    let (cw, ch) = app.gfx().cell_px();
    let highlight = if selected {
        all.iter().filter(|w| w.word.kind == WordKind::Word).nth(app.word).map(|w| w.word.id)
    } else {
        None
    };
    let size = font_px(app, if selected { 1.45 } else { 1.25 });
    match text_image(app, &words, content_w as u32 * cw as u32, size, theme::on_dark(selected), highlight) {
        Ok(img) => {
            let rows = cells_for(img.0.bitmap.height, ch).clamp(1, max_rows.max(1));
            let top = scroll_for(&img, highlight, rows as u32 * ch as u32);
            Arabic::Image { img, rows, top }
        }
        Err(e) => Arabic::Failed(e.to_string()),
    }
}

/// For an image taller than its `view_h` pixels: how far to scroll so the
/// highlighted word is in view.
fn scroll_for(img: &Image, word: Option<u32>, view_h: u32) -> u32 {
    let full = img.0.bitmap.height;
    if full <= view_h {
        return 0;
    }
    let Some(b) = word.and_then(|id| img.0.words.iter().find(|b| b.word_id == id)) else { return 0 };
    (b.rect.y + b.rect.h / 2).saturating_sub(view_h / 2).min(full - view_h)
}

fn plan_row(app: &mut App, at: AyahRef, selected: bool, content_w: u16, body_h: u16) -> RowPlan {
    let ayah = app.ayah_data(at).ok();
    let max_arabic = if selected { (body_h / 2).max(3) } else { 6 };
    let arabic = arabic_of(app, at, selected, content_w, max_arabic);
    let text_w = content_w.max(1) as usize;
    let translation = match ayah.as_ref().and_then(|a| a.translation.as_ref()) {
        Some(t) => cut_lines(wrap(t, text_w), if selected { 6 } else { 2 }),
        None => vec![],
    };
    let translit = match ayah.as_ref().and_then(|a| a.transliteration.as_ref()) {
        Some(t) if selected => cut_lines(wrap(t, text_w), 2),
        _ => vec![],
    };
    let mut cards = None;
    if selected && content_w >= CARD_W {
        let words: Vec<WordInfo> = app
            .words_of(at)
            .map(|w| w.iter().filter(|w| w.word.kind == WordKind::Word).cloned().collect())
            .unwrap_or_default();
        if !words.is_empty() {
            let per_row = ((content_w + CARD_GAP) / (CARD_W + CARD_GAP)).max(1) as usize;
            // All cards share the height of the first word's image.
            let img_rows = match app.gfx().paint_mode() {
                Paint::Text => 1,
                _ => {
                    let (cw, ch) = app.gfx().cell_px();
                    let size = font_px(app, 1.1);
                    text_image(app, &[words[0].word.clone()], (CARD_W - 2) as u32 * cw as u32, size, theme::on_dark(true), None)
                        .map_or(2, |img| cells_for(img.0.bitmap.height, ch).clamp(1, 3))
                }
            };
            let inner_w = (CARD_W - 2) as usize;
            let long_gloss = words.iter().any(|w| w.gloss.as_deref().is_some_and(|g| crate::text::width(g) > inner_w));
            let mut c = Cards { words, per_row, first_row: 0, rows_shown: CARD_ROWS, img_rows, gloss_rows: if long_gloss { 2 } else { 1 } };
            c.scroll_to(app.word);
            cards = Some(c);
        }
    }
    let mut plan = RowPlan { at, selected, arabic, translation, translit, cards };
    // A selected row taller than the screen gives up card rows first, then
    // Arabic rows (the picture scrolls to the selected word instead).
    if selected && plan.height() > body_h {
        if let Some(c) = &mut plan.cards {
            c.rows_shown = 1;
            c.scroll_to(app.word);
        }
        let over = plan.height().saturating_sub(body_h);
        if let Arabic::Image { img, rows, top } = &mut plan.arabic {
            let (_, ch) = app.gfx().cell_px();
            *rows = rows.saturating_sub(over).max(3.min(*rows));
            let word = app.words_of(at).ok().and_then(|all| {
                all.iter().filter(|w| w.word.kind == WordKind::Word).nth(app.word).map(|w| w.word.id)
            });
            *top = scroll_for(img, word, *rows as u32 * ch as u32);
        }
    }
    plan
}

/// Draw an Arabic block right-aligned in `area` (already clipped in height).
pub(super) fn draw_arabic(app: &mut App, buf: &mut Buffer, slot: u32, area: Rect, arabic: &Arabic, style: Style) {
    match arabic {
        Arabic::Image { img, top, .. } => {
            let (cw, ch) = app.gfx().cell_px();
            let cols = cells_for(img.0.bitmap.width, cw).min(area.width);
            let rect = Rect::new(area.right() - cols, area.y, cols, area.height);
            if img.0.bitmap.height > area.height as u32 * ch as u32 {
                // Taller than its rows: a window that follows the word.
                place_window(app, buf, slot, rect, img.1, &img.0.bitmap, *top);
            } else {
                place_fitted(app, buf, slot, rect, img.1, &img.0.bitmap, HAlign::Right, false, Rgba::TRANSPARENT);
            }
        }
        Arabic::Text(lines) => {
            for (i, l) in lines.iter().enumerate().take(area.height as usize) {
                put_right(buf, Rect::new(area.x, area.y + i as u16, area.width, 1), l, style);
            }
        }
        Arabic::Failed(e) => {
            put_fit(buf, area.x, area.y, area.width, e, fg(theme::ERROR));
        }
    }
}

/// A single word centred in `area`, as an image or as text.
pub(super) fn draw_word(app: &mut App, buf: &mut Buffer, slot: u32, area: Rect, word: &Word, size: f32, style: Style) {
    if area.is_empty() {
        return;
    }
    if app.gfx().paint_mode() == Paint::Text {
        put_center(buf, Rect::new(area.x, area.y + area.height / 2, area.width, 1), &word.text, style);
        return;
    }
    let (cw, _) = app.gfx().cell_px();
    let width = area.width as u32 * cw as u32;
    match text_image(app, std::slice::from_ref(word), width, size, theme::on_dark(true), None) {
        Ok((img, key)) => {
            // Cut to the ink so the word is centred whichever side the
            // renderer aligned it to.
            let (x, w) = ink_extent(&img, cw as u32 / 2);
            let cut: Rc<quran_tty_core::Bitmap> = Rc::new(pixels::crop(&img.bitmap, x, 0, w, img.bitmap.height));
            place_fitted(app, buf, slot, area, key, &cut, HAlign::Center, true, Rgba::TRANSPARENT);
        }
        Err(e) => {
            put_fit(buf, area.x, area.y, area.width, &e.to_string(), fg(theme::ERROR));
        }
    }
}

/// Draw one row at `area.y`, clipped to `area`. Returns the next free slot.
fn draw_row(app: &mut App, buf: &mut Buffer, area: Rect, plan: &RowPlan, row_slot: u32, card_slot: &mut u32) {
    let h = plan.height().min(area.height);
    if h == 0 || area.width < 12 {
        return;
    }
    let bottom = area.y + h;
    let content = Rect::new(area.x + 10, area.y, area.width - 12, h);
    app.hits.push((Rect::new(area.x, area.y, area.width, h), Hit::Ayah(plan.at)));
    let (text_fg, ref_style) = if plan.selected {
        chrome::fill(buf, Rect::new(area.x, area.y, area.width, h.min(plan.height() - 1)), Style::new().bg(theme::POP_BG));
        for y in area.y..area.y + h.min(plan.height() - 1) {
            put(buf, area.x, y, 1, "▌", fg(theme::ACCENT));
        }
        (theme::BRIGHT, bold(theme::ACCENT))
    } else {
        (theme::SOFT, fg(theme::DIMMER))
    };

    let mut y = area.y;
    let a_rows = plan.arabic.rows().min(bottom - y);
    put(buf, area.x + 2, y + (a_rows.saturating_sub(1)) / 2, 7, &plan.at.to_string(), ref_style);
    let ink = if plan.selected { theme::BRIGHT } else { theme::TEXT };
    draw_arabic(app, buf, row_slot, Rect::new(content.x, y, content.width, a_rows), &plan.arabic, fg(ink));
    y += a_rows;

    for line in &plan.translation {
        if y >= bottom {
            return;
        }
        put(buf, content.x, y, content.width, line, fg(text_fg));
        y += 1;
    }
    for line in &plan.translit {
        if y >= bottom {
            return;
        }
        put(buf, content.x, y, content.width, line, italic(theme::DIM));
        y += 1;
    }

    if let Some(cards) = &plan.cards {
        y += 1;
        let card_h = cards.card_height();
        let sel = app.word.min(cards.words.len() - 1);
        let size = font_px(app, 1.1);
        for r in 0..cards.rows_shown {
            if y + card_h > bottom {
                return;
            }
            let start = (cards.first_row + r) * cards.per_row;
            for (i, w) in cards.words.iter().enumerate().skip(start).take(cards.per_row) {
                // Right to left: the first word of the row is on the right.
                let col = (i - start) as u16;
                let x = content.right() - (col + 1) * CARD_W - col * CARD_GAP;
                let rect = Rect::new(x, y, CARD_W, card_h);
                app.hits.push((rect, Hit::Word(i)));
                let on = i == sel;
                let (border, bg, gloss) = if on {
                    (theme::ACCENT, theme::POP_SEL, theme::ACCENT)
                } else {
                    (theme::BORDER, theme::BG, theme::TEXT)
                };
                chrome::clear(buf, rect, Style::new().bg(bg).fg(theme::TEXT));
                chrome::frame(buf, rect, border);
                let inner = chrome::inset(rect, 1, 1);
                draw_word(app, buf, *card_slot, Rect::new(inner.x, inner.y, inner.width, cards.img_rows), &w.word, size, fg(theme::BRIGHT));
                *card_slot += 1;
                let ty = inner.y + cards.img_rows;
                put_center(buf, Rect::new(inner.x, ty, inner.width, 1), w.transliteration.as_deref().unwrap_or(""), italic(theme::DIM));
                let gloss_lines = cut_lines(wrap(w.gloss.as_deref().unwrap_or(""), inner.width as usize), cards.gloss_rows as usize);
                for (n, line) in gloss_lines.iter().enumerate() {
                    put_center(buf, Rect::new(inner.x, ty + 1 + n as u16, inner.width, 1), line, fg(gloss));
                }
            }
            y += card_h;
        }
        if cards.words.len() > cards.rows_shown * cards.per_row && y < bottom {
            let shown_to = ((cards.first_row + cards.rows_shown) * cards.per_row).min(cards.words.len());
            let note = format!("words {}–{} of {}", cards.first_row * cards.per_row + 1, shown_to, cards.words.len());
            put_right(buf, Rect::new(content.x, y, content.width, 1), &note, fg(theme::DIMMER));
        }
    }

    // The rule that closes the row.
    if plan.height() <= area.height {
        chrome::hrule(buf, Rect::new(area.x, area.y + plan.height() - 1, area.width, 1), theme::ROW_RULE);
    }
}

fn word_panel(app: &mut App, buf: &mut Buffer, area: Rect) {
    let inner = chrome::inset(area, 2, 0);
    if inner.width < 8 || inner.height == 0 {
        return;
    }
    let at = app.cur;
    let words: Vec<WordInfo> = app
        .words_of(at)
        .map(|w| w.iter().filter(|w| w.word.kind == WordKind::Word).cloned().collect())
        .unwrap_or_default();
    if words.is_empty() {
        put_fit(buf, inner.x, inner.y, inner.width, "no word data for this ayah", fg(theme::DIM));
        return;
    }
    let sel = app.word.min(words.len() - 1);
    let w = &words[sel];
    let mut y = inner.y;
    put_fit(buf, inner.x, y, inner.width, &format!("WORD {} OF {}", sel + 1, words.len()), fg(theme::DIM));
    y += 2;
    let big_rows = if app.gfx().paint_mode() == Paint::Text { 1 } else { 5.min(inner.bottom().saturating_sub(y)) };
    let size = font_px(app, 2.2);
    draw_word(app, buf, slots::WORD_BIG, Rect::new(inner.x, y, inner.width, big_rows), &w.word, size, fg(theme::BRIGHT));
    y += big_rows;
    let line = |buf: &mut Buffer, y: &mut u16, s: &str, style: Style| {
        if *y < inner.bottom() {
            put_center(buf, Rect::new(inner.x, *y, inner.width, 1), s, style);
            *y += 1;
        }
    };
    if let Some(t) = &w.transliteration {
        line(buf, &mut y, t, italic(theme::DIM));
    }
    if let Some(g) = &w.gloss {
        line(buf, &mut y, g, fg(theme::BRIGHT));
    }
    y += 1;
    if y < inner.bottom() {
        chrome::hrule(buf, Rect::new(inner.x, y, inner.width, 1), theme::BORDER);
        y += 1;
    }
    let items = [("AYAH", at.to_string()), ("PAGE", format!("{} / {}", w.word.page, app.info.pages))];
    chrome::facts(buf, Rect::new(inner.x, y, inner.width, inner.bottom().saturating_sub(y)), &items);
}

pub fn draw(app: &mut App, buf: &mut Buffer, body: Rect) -> Chrome {
    let panel_w = if body.width >= 100 { 38 } else { 0 };
    let (main, side) = chrome::take_right(body, panel_w);
    if panel_w > 0 {
        let (rule, panel) = chrome::take_left(side, 1);
        chrome::vrule(buf, rule, theme::BORDER);
        word_panel(app, buf, panel);
    }

    let at = app.cur;
    let count = app.surah(at.surah).map_or(at.ayah, |s| s.ayah_count);
    if main.width >= 14 && main.height > 0 {
        let content_w = main.width - 12;
        // Up to two ayahs of context above the selected one, fewer when the
        // selected row needs the room.
        let selected = plan_row(app, at, true, content_w, main.height);
        let mut before: Vec<RowPlan> = Vec::new();
        let mut used = selected.height();
        for back in 1..=2u16 {
            if at.ayah <= back {
                break;
            }
            let plan = plan_row(app, AyahRef::new(at.surah, at.ayah - back), false, content_w, main.height);
            if used + plan.height() > main.height {
                break;
            }
            used += plan.height();
            before.insert(0, plan);
        }
        let mut y = main.y;
        let mut row_slot = slots::STUDY_ROW;
        let mut card_slot = slots::WORD_CARD;
        for plan in before.iter().chain(std::iter::once(&selected)) {
            let area = Rect::new(main.x, y, main.width, main.bottom().saturating_sub(y));
            draw_row(app, buf, area, plan, row_slot, &mut card_slot);
            row_slot += 1;
            y = (y + plan.height()).min(main.bottom());
        }
        let mut next = at.ayah;
        while y < main.bottom() && next < count {
            next += 1;
            let plan = plan_row(app, AyahRef::new(at.surah, next), false, content_w, main.height);
            let area = Rect::new(main.x, y, main.width, main.bottom() - y);
            draw_row(app, buf, area, &plan, row_slot, &mut card_slot);
            row_slot += 1;
            y = (y + plan.height()).min(main.bottom());
        }
    }

    Chrome {
        hints: vec![("j/k", "ayah"), ("w/b", "word"), ("y", "copy ref"), ("m", "mark"), ("v", "page view")],
        status: Status {
            chip: "STUDY",
            chip_bg: theme::TEAL,
            pos: format!("{} · word {}", position_label(app), app.word + 1),
            info: "word-by-word".to_string(),
            right: app.info.name.clone(),
            gfx: gfx_label(app),
        },
    }
}
