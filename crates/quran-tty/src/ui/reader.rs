//! The reader: the mushaf page with a surah list and an ayah panel, or the
//! compact line view on small terminals.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use quran_tty_core::{LineKind, Result, Rgba, WordKind};

use super::chrome::{self, bold, fg, italic, put, put_fit, put_right, put_segs, Status};
use super::image::{
    line_window, marked, page_image, page_layer, place_fitted, place_window, viewport_top, PageLayer, MISTAKE, SPOKEN_WORD,
    SUSPECTED,
};
use super::{gfx_label, slots, Chrome, PAGE_ASPECT};
use crate::app::palette::revelation_name;
use crate::app::App;
use crate::gfx::Paint;
use crate::pixels::HAlign;
use crate::text::{width, wrap};
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReaderLayout {
    /// Surah list, page, ayah panel.
    Three,
    /// Page and ayah panel.
    Two,
    /// A few lines of the page above the translation.
    Compact,
}

/// Which reader layout a terminal of this size gets.
pub fn reader_layout(width: u16, height: u16) -> ReaderLayout {
    if width < 100 || height < 30 {
        ReaderLayout::Compact
    } else if width >= 120 {
        ReaderLayout::Three
    } else {
        ReaderLayout::Two
    }
}

/// "1 Al-Fātiḥah · 1:5 / 7"
pub fn position_label(app: &App) -> String {
    let count = app.surah(app.cur.surah).map_or(0, |s| s.ayah_count);
    format!("{} {} · {} / {}", app.cur.surah, app.surah_name(app.cur.surah), app.cur, count)
}

pub fn draw(app: &mut App, buf: &mut Buffer, full: Rect, body: Rect) -> Chrome {
    let layout = reader_layout(full.width, full.height);
    let (juz, hizb) = app.ayah_data(app.cur).map_or((0, 0), |a| (a.juz, a.hizb));
    let hints = vec![
        ("j/k", "ayah"),
        ("h/l", "page"),
        ("/", "search"),
        (":", "jump"),
        ("v", "study"),
        ("space", "play"),
        ("r", "recite"),
        ("m", "mark"),
    ];
    let status = match layout {
        ReaderLayout::Compact => {
            compact(app, buf, body);
            let count = app.surah(app.cur.surah).map_or(0, |s| s.ayah_count);
            Status {
                chip: "PAGE",
                chip_bg: theme::ACCENT,
                pos: format!("{} / {}", app.cur, count),
                info: format!("{}×{} · line view", full.width, full.height),
                right: String::new(),
                gfx: gfx_label(app),
            }
        }
        _ => {
            let left_w = if layout == ReaderLayout::Three { (full.width / 5).clamp(24, 32) } else { 0 };
            let right_w = (full.width as u32 * 24 / 100).clamp(30, 38) as u16;
            let (left, rest) = chrome::take_left(body, left_w);
            let (mid, right) = chrome::take_right(rest, right_w);
            if left_w > 0 {
                let (list, rule) = chrome::take_right(left, 1);
                chrome::vrule(buf, rule, theme::BORDER);
                surah_list(app, buf, list);
            }
            let (rule, panel) = chrome::take_left(right, 1);
            chrome::vrule(buf, rule, theme::BORDER);
            ayah_panel(app, buf, panel);
            page_pane(app, buf, chrome::inset(mid, 2, 1), false);
            Status {
                chip: "PAGE",
                chip_bg: theme::ACCENT,
                pos: position_label(app),
                info: format!("Juz {juz} · Hizb {hizb} · Page {}", app.page),
                right: app.info.name.clone(),
                gfx: gfx_label(app),
            }
        }
    };
    Chrome { hints, status }
}

// ---------------------------------------------------------------------------
// Panes
// ---------------------------------------------------------------------------

fn surah_list(app: &App, buf: &mut Buffer, area: Rect) {
    if area.height == 0 || area.width < 4 {
        return;
    }
    let total = app.surahs.len().to_string();
    put_segs(
        buf,
        area.x + 1,
        area.y,
        area.width.saturating_sub(1),
        &[("SURAHS ", fg(theme::DIM)), (total.as_str(), fg(theme::DIMMER))],
    );
    let rows = area.height.saturating_sub(1) as usize;
    if rows == 0 {
        return;
    }
    let sel = app.surahs.iter().position(|s| s.number == app.cur.surah).unwrap_or(0);
    // Keep the current surah about a third of the way down.
    let top = if app.surahs.len() <= rows { 0 } else { sel.saturating_sub(rows / 3).min(app.surahs.len() - rows) };
    let show_arabic = app.gfx().paint_mode() == Paint::Text;
    for (i, s) in app.surahs.iter().enumerate().skip(top).take(rows) {
        let y = area.y + 1 + (i - top) as u16;
        let row = Rect::new(area.x, y, area.width, 1);
        let selected = i == sel;
        if selected {
            chrome::fill(buf, row, Style::new().bg(theme::SEL_BG));
        }
        let num = format!("{:>3}", s.number);
        put(buf, area.x + 1, y, 3, &num, fg(if selected { theme::ACCENT } else { theme::DIMMER }));
        let name_w = area.width.saturating_sub(7);
        let used = put_fit(buf, area.x + 6, y, name_w, &s.name_translit, fg(if selected { theme::BRIGHT } else { theme::TEXT }));
        // Small Arabic in lists is left to the terminal, so only the text
        // renderer (where everything is) shows it.
        if show_arabic && name_w > used + 2 + width(&s.name_ar) as u16 {
            put_right(buf, Rect::new(area.x, y, area.width - 1, 1), &s.name_ar, fg(theme::SOFT));
        }
    }
}

/// A column that is filled from the top, one block after another.
struct Column {
    area: Rect,
    y: u16,
}

impl Column {
    fn new(area: Rect) -> Self {
        Self { area, y: area.y }
    }

    fn left(&self) -> u16 {
        self.area.bottom().saturating_sub(self.y)
    }

    fn line(&mut self, buf: &mut Buffer, s: &str, style: Style) {
        if self.left() > 0 {
            put_fit(buf, self.area.x, self.y, self.area.width, s, style);
            self.y += 1;
        }
    }

    /// Wrapped text, at most `max_lines` (the last one cut with `…`).
    fn para(&mut self, buf: &mut Buffer, s: &str, style: Style, max_lines: u16) {
        let lines = wrap(s, self.area.width.max(1) as usize);
        let allowed = max_lines.min(self.left()) as usize;
        for (i, l) in lines.iter().enumerate().take(allowed) {
            if i + 1 == allowed && lines.len() > allowed {
                let cut = format!("{l} …");
                put_fit(buf, self.area.x, self.y, self.area.width, &cut, style);
            } else {
                put(buf, self.area.x, self.y, self.area.width, l, style);
            }
            self.y += 1;
        }
    }

    fn gap(&mut self, n: u16) {
        self.y = (self.y + n).min(self.area.bottom());
    }

    fn rule(&mut self, buf: &mut Buffer) {
        if self.left() > 0 {
            chrome::hrule(buf, Rect::new(self.area.x, self.y, self.area.width, 1), theme::BORDER);
            self.y += 1;
        }
    }
}

fn ayah_panel(app: &mut App, buf: &mut Buffer, area: Rect) {
    let inner = chrome::inset(area, 2, 0);
    if inner.width < 8 || inner.height == 0 {
        return;
    }
    let mut col = Column::new(inner);
    let at = app.cur;
    let ayah = match app.ayah_data(at) {
        Ok(a) => a,
        Err(e) => {
            col.para(buf, &e.to_string(), fg(theme::ERROR), 4);
            return;
        }
    };
    col.line(buf, &format!("AYAH {at}"), fg(theme::DIM));
    // Leave room for the facts below when the translation is very long.
    let budget = inner.height.saturating_sub(16).max(3);
    match &ayah.translation {
        Some(t) => {
            col.para(buf, t, fg(theme::BRIGHT), budget);
            // Whose words these are, as the mockup shows: "— Pickthall (1930)".
            if let Some(info) = app.primary_info() {
                let credit = match info.year {
                    Some(y) => format!("— {} ({y})", info.name),
                    None => format!("— {}", info.name),
                };
                col.line(buf, &credit, fg(theme::DIM));
            }
        }
        None => col.line(buf, "no translation installed", fg(theme::DIM)),
    }
    if let Some(t) = &ayah.transliteration {
        col.gap(1);
        col.line(buf, "TRANSLITERATION", fg(theme::DIM));
        col.para(buf, t, italic(theme::TEXT), 3);
    }
    col.gap(1);
    col.rule(buf);
    let revelation = app.surah(at.surah).map_or("", |s| revelation_name(s.revelation));
    let words = app.word_count(at);
    let items = [
        ("REVELATION", revelation.to_string()),
        ("JUZ · HIZB", format!("{} · {}", ayah.juz, ayah.hizb)),
        ("PAGE", format!("{} / {}", app.page, app.info.pages)),
        ("WORDS", words.to_string()),
    ];
    let used = chrome::facts(buf, Rect::new(inner.x, col.y, inner.width, col.left()), &items);
    col.gap(used + 1);
    col.rule(buf);
    if app.recite.active() || !app.recite.mistakes.is_empty() {
        heard_section(app, buf, &mut col);
        col.rule(buf);
    }
    col.line(buf, "BOOKMARKS", fg(theme::DIM));
    if app.marks.is_empty() {
        col.line(buf, "m then a letter marks an ayah", fg(theme::DIMMER));
    }
    let marks: Vec<(char, quran_tty_core::AyahRef)> = app.marks.iter().map(|(k, v)| (*k, *v)).collect();
    for (i, (letter, mark)) in marks.iter().enumerate() {
        if col.left() == 0 {
            break;
        }
        let dot = if i % 2 == 0 { theme::ACCENT } else { theme::TEAL };
        let name = format!(" {letter}  {}", app.surah_name(mark.surah));
        let x = inner.x + put(buf, inner.x, col.y, inner.width, "●", fg(dot));
        let refw = width(&mark.to_string()) as u16;
        put_fit(buf, x, col.y, inner.right().saturating_sub(x + refw + 1), &name, fg(theme::TEXT));
        put_right(buf, Rect::new(inner.x, col.y, inner.width, 1), &mark.to_string(), fg(theme::DIM));
        col.y += 1;
    }
}

/// What the recogniser has heard of the reader's recitation.
fn heard_section(app: &App, buf: &mut Buffer, col: &mut Column) {
    use crate::app::ReciteState;
    col.line(buf, "YOUR RECITATION", fg(theme::DIM));
    let r = &app.recite;
    let state = match r.state {
        ReciteState::Off => "stopped",
        ReciteState::Starting => "loading the recogniser …",
        ReciteState::Listening => "listening for where you are",
        ReciteState::Following => "following you",
        ReciteState::Lost => "lost the place",
        ReciteState::Finishing => "finishing …",
    };
    col.line(buf, state, fg(if r.state == ReciteState::Following { theme::CHIP_RECITE } else { theme::TEXT }));
    if r.mistakes.is_empty() {
        if r.active() {
            col.line(buf, "no mistakes heard", fg(theme::DIMMER));
        }
    } else {
        // The newest first: that is the one the reader wants to see.
        let room = col.left().saturating_sub(4).clamp(1, 6) as usize;
        for m in r.mistakes.iter().rev().take(room) {
            let line = format!("{}:{}  {}{}", m.at, m.word, m.label(), if m.confirmed { "" } else { " ?" });
            col.line(buf, &line, fg(if m.confirmed { theme::ERROR } else { theme::DIM }));
        }
        if r.mistakes.len() > room {
            col.line(buf, &format!("… and {} earlier", r.mistakes.len() - room), fg(theme::DIMMER));
        }
    }
    if !r.active() {
        col.line(buf, "r listens again", fg(theme::DIMMER));
    }
    col.gap(1);
}

/// The compact line view (see the 80×24 mockup).
fn compact(app: &mut App, buf: &mut Buffer, body: Rect) {
    let inner = chrome::inset(body, 2, 0);
    if inner.width < 4 || inner.height == 0 {
        return;
    }
    let at = app.cur;
    let surah = app.surah(at.surah).cloned();
    let ayah = app.ayah_data(at).ok();
    let h = inner.height;

    // Header: surah on the left, juz and page on the right.
    let mut y = inner.y;
    if h >= 3 {
        if let Some(s) = &surah {
            let right = format!("juz {} · page {} / {}", ayah.as_ref().map_or(0, |a| a.juz), app.page, app.info.pages);
            let right_w = width(&right) as u16;
            let show_right = inner.width > right_w + 16;
            if show_right {
                put_right(buf, Rect::new(inner.x, y, inner.width, 1), &right, fg(theme::DIM));
            }
            let num = s.number.to_string();
            let rest = format!(" · {} · {}", s.name_en, revelation_name(s.revelation));
            let avail = if show_right { inner.width - right_w - 2 } else { inner.width };
            put_segs(
                buf,
                inner.x,
                y,
                avail,
                &[
                    (num.as_str(), bold(theme::ACCENT)),
                    (" ", Style::new()),
                    (s.name_translit.as_str(), fg(theme::BRIGHT)),
                    (rest.as_str(), fg(theme::DIM)),
                ],
            );
        }
        y += 1;
    }

    // Progress through the surah, pinned to the bottom.
    let mut bottom = inner.bottom();
    if h >= 10 {
        bottom -= 1;
        let count = surah.as_ref().map_or(1, |s| s.ayah_count.max(1));
        let label = format!("ayah {} / {}", at.ayah, count);
        let lw = put(buf, inner.x, bottom, inner.width, &label, fg(theme::DIM));
        let tail = [("surahs ", fg(theme::DIM)), (":", fg(theme::BRIGHT))];
        let tw = chrome::segs_width(&tail);
        if inner.width > lw + tw + 6 {
            put_segs(buf, inner.right() - tw, bottom, tw, &tail);
            let bar = Rect::new(inner.x + lw + 1, bottom, inner.width - lw - tw - 2, 1);
            let filled = (bar.width as u32 * at.ayah as u32 / count as u32) as u16;
            for i in 0..bar.width {
                let (sym, color) = if i < filled { ("━", theme::ACCENT) } else { ("─", theme::BORDER) };
                put(buf, bar.x + i, bar.y, 1, sym, fg(color));
            }
        }
    }

    // Translation and transliteration under the lines.
    // The reference sits in its own column: 6 cells, more for "114:286".
    let ref_w = (width(&at.to_string()) as u16 + 2).max(6);
    let text_x = inner.x + ref_w;
    let text_w = inner.width.saturating_sub(ref_w).max(1);
    let translation = ayah.as_ref().and_then(|a| a.translation.clone());
    let translit = ayah.as_ref().and_then(|a| a.transliteration.clone());
    let t_lines = translation.as_ref().map_or(vec!["no translation installed".to_string()], |t| wrap(t, text_w as usize));
    let room = bottom.saturating_sub(y);
    let max_text = (room / 3).max(1).min(room);
    let t_rows = (t_lines.len() as u16).min(3).min(max_text);
    let tr_rows = u16::from(translit.is_some() && t_rows < max_text);
    let text_rows = t_rows + tr_rows;
    let gap = u16::from(room > text_rows + 3);
    let band_rows = room.saturating_sub(text_rows + gap);

    // The band takes what it needs for whole lines; the text follows it.
    let mut used_rows = 0;
    if band_rows > 0 {
        used_rows = page_pane(app, buf, Rect::new(inner.x, y, inner.width, band_rows), true).height;
    }
    let mut ty = y + used_rows + gap;
    if text_rows > 0 {
        put(buf, inner.x, ty, ref_w, &at.to_string(), bold(theme::ACCENT));
    }
    let t_style = if translation.is_some() { fg(theme::BRIGHT) } else { fg(theme::DIM) };
    for (i, line) in t_lines.iter().enumerate().take(t_rows as usize) {
        if i + 1 == t_rows as usize && t_lines.len() > t_rows as usize {
            put_fit(buf, text_x, ty, text_w, &format!("{line} …"), t_style);
        } else {
            put(buf, text_x, ty, text_w, line, t_style);
        }
        ty += 1;
    }
    if tr_rows > 0 {
        put_fit(buf, text_x, ty, text_w, translit.as_deref().unwrap_or(""), italic(theme::DIM));
    }
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

/// Draw the current page into `area`: the whole page keeping its aspect
/// ratio, or (`band`) a few lines of it as wide as the area allows.
/// Returns the rectangle the page took.
pub fn page_pane(app: &mut App, buf: &mut Buffer, area: Rect, band: bool) -> Rect {
    if area.width < 2 || area.height == 0 {
        return Rect::new(area.x, area.y, area.width, 0);
    }
    let result = match app.gfx().paint_mode() {
        Paint::Text => page_text(app, buf, area, band),
        _ => page_pixels(app, buf, area, band),
    };
    match result {
        Ok(used) => used,
        Err(e) => {
            let lines = wrap(&format!("cannot draw page {}: {e}", app.page), area.width as usize);
            for (i, l) in lines.iter().enumerate().take(area.height as usize) {
                put(buf, area.x, area.y + i as u16, area.width, l, fg(theme::ERROR));
            }
            Rect::new(area.x, area.y, area.width, (lines.len() as u16).min(area.height))
        }
    }
}

fn page_pixels(app: &mut App, buf: &mut Buffer, area: Rect, band: bool) -> Result<Rect> {
    let (cw, ch) = app.gfx().cell_px();
    let (cw, ch) = (cw.max(1) as u32, ch.max(1) as u32);
    let avail_w = (area.width as u32 * cw) as f32;
    let avail_h = (area.height as u32 * ch) as f32;
    // Width at which the whole page fits.
    let fit_w = avail_w.min(avail_h * PAGE_ASPECT);
    // The line view starts wide enough for about three lines; the page view
    // starts with the whole page. `+` and `-` zoom from there.
    let lines = app.info.lines_per_page.max(1);
    let base_w = if band { avail_w.min(avail_h * (lines as f32 / 3.0) * PAGE_ASPECT) } else { fit_w };
    let want_w = (base_w * app.zoom()).clamp(fit_w, avail_w);
    let cols = ((want_w / cw as f32).floor() as u16).clamp(1, area.width);
    let w_px = cols as u32 * cw;
    let full_h = (w_px as f32 / PAGE_ASPECT).round() as u32;
    let x = area.x + (area.width - cols) / 2;
    let paper = app.theme.core().paper;

    // Overlay backends get the page as two stacked images, so that moving
    // the highlight re-sends only the bottom one. Cell backends get one.
    let layers: &[(u32, Option<PageLayer>, Rgba)] = if app.gfx().paint_mode() == Paint::Overlay {
        &[(slots::PAGE, Some(PageLayer::Base), paper), (slots::PAGE_INK, Some(PageLayer::Ink), Rgba::TRANSPARENT)]
    } else {
        &[(slots::PAGE, None, paper)]
    };
    let cur = app.cur;
    let page = app.page;
    let marks = page_marks(app);
    let layer_image = |app: &mut App, layer: Option<PageLayer>, h: u32| match layer {
        Some(l) => page_layer(app, l, page, w_px, h, !band, Some(cur)),
        None => page_image(app, page, w_px, h, !band, Some(cur)),
    };

    if full_h <= area.height as u32 * ch + ch / 2 {
        // The whole page, to the nearest row.
        let rows = (((full_h + ch / 2) / ch) as u16).clamp(1, area.height);
        let y = if band { area.y } else { area.y + (area.height - rows) / 2 };
        let rect = Rect::new(x, y, cols, rows);
        for (n, &(slot, layer, fill)) in layers.iter().enumerate() {
            let (img, key) = layer_image(app, layer, rows as u32 * ch)?;
            // The word being recited is marked on the bottom layer.
            match Some(&marks).filter(|m| n == 0 && !m.is_empty()).and_then(|m| marked(app, slot, key, &img, m)) {
                Some((bitmap, key)) => place_fitted(app, buf, slot, rect, key, &bitmap, HAlign::Center, true, fill),
                None => place_fitted(app, buf, slot, rect, key, &img.bitmap, HAlign::Center, true, fill),
            }
        }
        return Ok(rect);
    }
    // Every layer has the same word boxes; the first decides the window.
    let (first, _) = layer_image(app, layers[0].1, full_h)?;
    let (rect, top) = if band {
        // Whole lines around the selected ayah.
        let (top, height) = line_window(&first, cur, area.height as u32 * ch, lines);
        let rows = (((height + ch / 2) / ch) as u16).clamp(1, area.height);
        // Rounding to rows may add or drop a few pixels; keep them centred.
        let shown = rows as u32 * ch;
        let top = (top + height / 2).saturating_sub(shown / 2).min(first.bitmap.height.saturating_sub(shown));
        (Rect::new(x, area.y, cols, rows), top)
    } else {
        // A window onto a page taller than the pane, following the ayah.
        (Rect::new(x, area.y, cols, area.height), viewport_top(&first, cur, area.height as u32 * ch))
    };
    for (n, &(slot, layer, _)) in layers.iter().enumerate() {
        let (img, key) = layer_image(app, layer, full_h)?;
        match Some(&marks).filter(|m| n == 0 && !m.is_empty()).and_then(|m| marked(app, slot, key, &img, m)) {
            Some((bitmap, key)) => place_window(app, buf, slot, rect, key, &bitmap, top),
            None => place_window(app, buf, slot, rect, key, &img.bitmap, top),
        }
    }
    Ok(rect)
}

/// Words to mark on the page: the one being recited, and what the
/// recogniser heard go wrong.
fn page_marks(app: &mut App) -> Vec<(u32, Rgba)> {
    let mut marks: Vec<(u32, Rgba)> = Vec::new();
    for m in &app.recite.mistakes {
        let colour = if m.confirmed { MISTAKE } else { SUSPECTED };
        marks.extend(m.word_ids.iter().map(|id| (*id, colour)));
    }
    if let Some(id) = app.spoken_word_id() {
        // A word is marked once: being said now outranks an old mistake.
        marks.retain(|(other, _)| *other != id);
        marks.push((id, SPOKEN_WORD));
    }
    marks
}

/// Text fallback: the page's words as terminal text on a paper-coloured
/// block. Shaping and direction are up to the terminal.
fn page_text(app: &mut App, buf: &mut Buffer, area: Rect, band: bool) -> Result<Rect> {
    let page = app.page_data(app.page)?;
    let paper = Style::new().bg(app.theme.paper()).fg(app.theme.ink());
    let marker = Style::new().bg(app.theme.paper()).fg(app.theme.marker());
    let selected = Style::new().bg(app.theme.highlight_on_paper()).fg(app.theme.ink());
    // The basmala line carries no words; its text is ayah 1:1.
    let basmala = match app.surahs.first() {
        Some(s) if s.number == 1 => app.ayah_data(quran_tty_core::AyahRef::new(1, 1)).ok().map(|a| a.text.clone()),
        _ => None,
    };

    let mut lines: Vec<Vec<(String, Style)>> = Vec::new();
    let mut current_line = 0usize;
    let mut found = false;
    for line in &page.lines {
        let mut segs: Vec<(String, Style)> = Vec::new();
        match line.kind {
            LineKind::SurahName { surah } => {
                let name = app.surah(surah).map_or(String::new(), |s| s.name_ar.clone());
                segs.push((format!("── سورة {name} ──"), marker.add_modifier(Modifier::BOLD)));
            }
            LineKind::Basmala => segs.push((basmala.clone().unwrap_or_else(|| "﷽".to_string()), paper)),
            LineKind::Ayahs => {
                for (i, w) in line.words.iter().enumerate() {
                    let on = w.at == app.cur;
                    if on && !found {
                        found = true;
                        current_line = lines.len();
                    }
                    let base = if on { selected } else { paper };
                    if i > 0 {
                        // The gap takes the highlight only inside the ayah.
                        let prev_on = line.words[i - 1].at == app.cur;
                        segs.push((" ".to_string(), if on && prev_on { selected } else { paper }));
                    }
                    match w.kind {
                        WordKind::Word => segs.push((w.text.clone(), base)),
                        WordKind::AyahEnd => {
                            segs.push((format!("﴿{}﴾", w.text), base.fg(app.theme.marker())))
                        }
                    }
                }
            }
        }
        lines.push(segs);
    }

    let block_w = area.width.min(72);
    // The line view shows a few lines around the ayah; the page view all of them.
    let wanted = if band { (lines.len() as u16).min(5) + 2 } else { lines.len() as u16 + 2 };
    let rows = wanted.min(area.height);
    let y = if band { area.y } else { area.y + (area.height - rows) / 2 };
    let block = Rect::new(area.x + (area.width - block_w) / 2, y, block_w, rows);
    chrome::clear(buf, block, paper);
    // One row of paper above and below when there is room; scroll otherwise.
    let pad = u16::from(rows >= 3);
    let visible = (rows - 2 * pad) as usize;
    let top = if lines.len() <= visible { 0 } else { current_line.saturating_sub(visible / 2).min(lines.len() - visible) };
    for (i, segs) in lines.iter().enumerate().skip(top).take(visible) {
        let y = block.y + pad + (i - top) as u16;
        let w: usize = segs.iter().map(|(s, _)| width(s)).sum();
        let x = block.x + (block.width.saturating_sub(w as u16)) / 2;
        let borrowed: Vec<(&str, Style)> = segs.iter().map(|(s, st)| (s.as_str(), *st)).collect();
        put_segs(buf, x, y, block.right().saturating_sub(x), &borrowed);
    }
    Ok(block)
}
