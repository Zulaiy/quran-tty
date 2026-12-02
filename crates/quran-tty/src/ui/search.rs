//! Search: query line with scope chips, result list with the match
//! highlighted, and a preview of the selected result.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use quran_tty_core::{Rgba, SearchHit, SearchScope, Word, WordKind};

use super::chrome::{self, bold, fg, put, put_fit, put_segs, Status};
use super::image::{ink_extent, place_fitted, text_image, Image};
use super::{gfx_label, slots, Chrome};
use crate::app::palette::revelation_name;
use crate::app::{scope_name, App};
use crate::gfx::Paint;
use crate::pixels::{cells_for, HAlign};
use crate::text::{width, wrap};
use crate::theme;

/// Zero-width markers put around the match before wrapping, so the
/// highlight survives the wrap. Neither is whitespace.
const HIT_ON: char = '\u{2060}';
const HIT_OFF: char = '\u{2061}';

/// Most words of an ayah rendered for a one-line result.
const ROW_WORDS: usize = 14;

/// `text` with the match marked, cut to a window around the match when the
/// text is longer than `budget` cells.
pub fn mark_match(text: &str, span: Option<(usize, usize)>, budget: usize) -> String {
    let valid = span.filter(|&(a, b)| a < b && b <= text.len() && text.is_char_boundary(a) && text.is_char_boundary(b));
    let Some((a, mut b)) = valid else { return text.to_string() };
    // Take in any combining marks that follow the match, so the highlight
    // never splits a letter from its diacritics.
    while let Some(c) = text[b..].chars().next() {
        if unicode_width::UnicodeWidthChar::width(c) != Some(0) {
            break;
        }
        b += c.len_utf8();
    }
    let mut start = 0;
    if width(&text[..b]) > budget {
        // Start a few words before the match, on a word boundary.
        let lead = budget / 3;
        let mut from = a;
        let mut cells = 0;
        for (i, c) in text[..a].char_indices().rev() {
            cells += unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
            if cells > lead {
                break;
            }
            if c.is_whitespace() {
                from = i + c.len_utf8();
            }
        }
        start = from;
    }
    let mut out = String::with_capacity(text.len() + 8);
    if start > 0 {
        out.push_str("… ");
    }
    out.push_str(&text[start..a]);
    out.push(HIT_ON);
    out.push_str(&text[a..b]);
    out.push(HIT_OFF);
    out.push_str(&text[b..]);
    out
}

/// Write a line that may contain match markers. `in_hit` carries the state
/// from one wrapped line to the next.
#[allow(clippy::too_many_arguments)]
fn put_marked(buf: &mut Buffer, x: u16, y: u16, max: u16, line: &str, base: Style, hit: Style, in_hit: &mut bool) {
    let mut used = 0u16;
    let mut piece = String::new();
    let flush = |buf: &mut Buffer, piece: &mut String, used: &mut u16, on: bool| {
        if !piece.is_empty() && *used < max {
            *used += put(buf, x + *used, y, max - *used, piece, if on { hit } else { base });
        }
        piece.clear();
    };
    for c in line.chars() {
        match c {
            HIT_ON => {
                flush(buf, &mut piece, &mut used, *in_hit);
                *in_hit = true;
            }
            HIT_OFF => {
                flush(buf, &mut piece, &mut used, *in_hit);
                *in_hit = false;
            }
            c => piece.push(c),
        }
    }
    flush(buf, &mut piece, &mut used, *in_hit);
}

fn strip_marks(s: &str) -> String {
    s.chars().filter(|c| *c != HIT_ON && *c != HIT_OFF).collect()
}

enum Arabic {
    Image { img: Image, rows: u16 },
    /// Marked text (text renderer).
    Text(String),
    None,
}

struct RowPlan {
    hit: SearchHit,
    arabic: Arabic,
    /// Marked, wrapped translation lines.
    lines: Vec<String>,
}

impl RowPlan {
    fn arabic_rows(&self) -> u16 {
        match &self.arabic {
            Arabic::Image { rows, .. } => *rows,
            Arabic::Text(_) => 1,
            Arabic::None => 0,
        }
    }

    fn height(&self) -> u16 {
        (self.arabic_rows() + self.lines.len() as u16).max(2) + 1
    }
}

/// Which word of the ayah a byte offset into its text falls in.
fn word_at_offset(text: &str, offset: usize) -> usize {
    text.char_indices().take_while(|(i, _)| *i < offset).filter(|(_, c)| *c == ' ').count()
}

fn plan_row(app: &mut App, hit: &SearchHit, content_w: u16) -> RowPlan {
    let ayah = app.ayah_data(hit.at).ok();
    let scope = app.search.scope;
    let all = app.words_of(hit.at).ok();
    let text_mode = app.gfx().paint_mode() == Paint::Text;

    let arabic = match (&all, &ayah) {
        (Some(all), Some(ayah)) if text_mode => {
            let span = if scope == SearchScope::Arabic { hit.span } else { None };
            let _ = all;
            Arabic::Text(mark_match(&ayah.text, span, content_w as usize))
        }
        (Some(all), Some(ayah)) => {
            // In the Arabic scope the match is shown by highlighting the
            // word it starts in.
            let real: Vec<&Word> = all.iter().map(|w| &w.word).filter(|w| w.kind == WordKind::Word).collect();
            let highlight = match (scope, hit.span) {
                (SearchScope::Arabic, Some((a, _))) if a <= ayah.text.len() => {
                    real.get(word_at_offset(&ayah.text, a)).map(|w| w.id)
                }
                _ => None,
            };
            // Start the excerpt at the highlighted word when it is far in.
            let hi_index = highlight.and_then(|id| all.iter().position(|w| w.word.id == id)).unwrap_or(0);
            let first = if hi_index >= ROW_WORDS { hi_index.saturating_sub(2) } else { 0 };
            let words: Vec<Word> = all.iter().skip(first).take(ROW_WORDS).map(|w| w.word.clone()).collect();
            let (cw, ch) = app.gfx().cell_px();
            let size = (ch as f32 * 1.1 * app.zoom()).max(4.0);
            match text_image(app, &words, content_w as u32 * cw as u32, size, theme::on_dark(false), highlight) {
                // One line of Arabic: later lines are cut off.
                Ok(img) => {
                    let rows = cells_for(img.0.bitmap.height, ch).clamp(1, 2);
                    Arabic::Image { img, rows }
                }
                Err(_) => Arabic::None,
            }
        }
        _ => Arabic::None,
    };

    let budget = (content_w as usize * 2).saturating_sub(4);
    let lines = match ayah.as_ref().and_then(|a| a.translation.as_ref()) {
        Some(t) => {
            let span = if scope == SearchScope::Translation { hit.span } else { None };
            let mut lines = wrap(&mark_match(t, span, budget), content_w.max(1) as usize);
            if lines.len() > 2 {
                lines.truncate(2);
                lines[1].push_str(" …");
            }
            lines
        }
        None => vec![],
    };
    RowPlan { hit: hit.clone(), arabic, lines }
}

fn draw_row(app: &mut App, buf: &mut Buffer, area: Rect, plan: &RowPlan, selected: bool, slot: u32) {
    let h = plan.height().min(area.height);
    if h == 0 || area.width < 24 {
        return;
    }
    let body_h = h.min(plan.height() - 1);
    if selected {
        chrome::fill(buf, Rect::new(area.x, area.y, area.width, body_h), Style::new().bg(theme::POP_BG));
        for y in area.y..area.y + body_h {
            put(buf, area.x, y, 1, "▌", fg(theme::ACCENT));
        }
    }
    let at = plan.hit.at;
    let ref_row = area.y + (plan.arabic_rows().saturating_sub(1)).min(body_h.saturating_sub(1)) / 2;
    put(buf, area.x + 2, ref_row, 16, &at.to_string(), if selected { bold(theme::ACCENT) } else { bold(theme::TEXT) });
    if ref_row + 1 < area.y + body_h {
        let name = app.surah_name(at.surah).to_string();
        put_fit(buf, area.x + 2, ref_row + 1, 16, &name, fg(theme::DIM));
    }

    let content = Rect::new(area.x + 19, area.y, area.width - 21, body_h);
    let hit_style = Style::new().bg(theme::ACCENT).fg(theme::BG);
    let mut y = content.y;
    match &plan.arabic {
        Arabic::Image { img, rows } => {
            let rows = (*rows).min(content.height);
            let (cw, _) = app.gfx().cell_px();
            let cols = cells_for(img.0.bitmap.width, cw).min(content.width);
            let rect = Rect::new(content.right() - cols, y, cols, rows);
            place_fitted(app, buf, slot, rect, img.1, &img.0.bitmap, HAlign::Right, false, Rgba::TRANSPARENT);
            y += rows;
        }
        Arabic::Text(marked) => {
            let w = width(&strip_marks(marked)).min(content.width as usize) as u16;
            let mut on = false;
            put_marked(buf, content.right() - w, y, w, marked, fg(theme::TEXT), hit_style, &mut on);
            y += 1;
        }
        Arabic::None => {}
    }
    let mut on = false;
    for line in &plan.lines {
        if y >= content.bottom() {
            break;
        }
        put_marked(buf, content.x, y, content.width, line, fg(theme::TEXT), hit_style, &mut on);
        y += 1;
    }
    if plan.height() <= area.height {
        chrome::hrule(buf, Rect::new(area.x, area.y + plan.height() - 1, area.width, 1), theme::ROW_RULE);
    }
}

fn query_line(app: &App, buf: &mut Buffer, area: Rect) {
    if area.height == 0 || area.width < 6 {
        return;
    }
    let s = &app.search;
    let mut x = area.x + 2;
    x += put(buf, x, area.y, 2, "/", bold(theme::ACCENT)) + 1;

    // Right side: scope chips and the result count.
    let count = match (&s.ran, &s.error) {
        (_, Some(_)) => "search failed".to_string(),
        (None, _) => String::new(),
        (Some(_), _) if s.capped() => format!("first {} results", s.hits.len()),
        (Some(_), _) => format!("{} result{}", s.hits.len(), if s.hits.len() == 1 { "" } else { "s" }),
    };
    let chip = |scope: SearchScope| {
        let style = if s.scope == scope {
            Style::new().bg(theme::ACCENT).fg(theme::BG).add_modifier(Modifier::BOLD)
        } else {
            fg(theme::SOFT)
        };
        (format!(" {} ", scope_name(scope)), style)
    };
    let chips = [chip(SearchScope::Translation), chip(SearchScope::Arabic)];
    let right_w = chips.iter().map(|c| width(&c.0) as u16 + 1).sum::<u16>() + width(&count) as u16 + 2;
    let mut query_w = area.right().saturating_sub(x + 2);
    if area.width > right_w + 16 {
        let mut rx = area.right() - right_w;
        for (label, style) in &chips {
            rx += put(buf, rx, area.y, area.right() - rx, label, *style) + 1;
        }
        put(buf, rx, area.y, area.right().saturating_sub(rx), &count, fg(theme::DIM));
        query_w = (area.right() - right_w).saturating_sub(x + 2);
    }
    // Show the end of a query that is too long to fit.
    let mut shown = s.query.as_str();
    while width(shown) > query_w as usize {
        let mut it = shown.chars();
        it.next();
        shown = it.as_str();
    }
    x += put(buf, x, area.y, query_w, shown, fg(theme::BRIGHT));
    if s.editing {
        put(buf, x, area.y, 1, " ", Style::new().bg(theme::BRIGHT));
    }
}

fn preview(app: &mut App, buf: &mut Buffer, area: Rect) {
    let inner = chrome::inset(area, 2, 0);
    if inner.width < 10 || inner.height == 0 {
        return;
    }
    let Some(hit) = app.search.hits.get(app.search.sel).cloned() else {
        put_fit(buf, inner.x, inner.y, inner.width, "PREVIEW", fg(theme::DIM));
        return;
    };
    let at = hit.at;
    let mut y = inner.y;
    put_fit(buf, inner.x, y, inner.width, &format!("PREVIEW · {at}"), fg(theme::DIM));
    y += 2;
    let ayah = app.ayah_data(at).ok();
    let paper = app.theme.core().paper;
    let paper_style = Style::new().bg(app.theme.paper()).fg(app.theme.ink());
    let max_rows = (inner.bottom().saturating_sub(y) / 2).max(1);

    // The ayah on paper.
    if app.gfx().paint_mode() == Paint::Text {
        if let Some(a) = &ayah {
            let lines = wrap(&a.text, inner.width.saturating_sub(4).max(1) as usize);
            let rows = (lines.len() as u16 + 2).min(max_rows);
            chrome::clear(buf, Rect::new(inner.x, y, inner.width, rows), paper_style);
            for (i, l) in lines.iter().enumerate().take(rows.saturating_sub(2) as usize) {
                chrome::put_center(buf, Rect::new(inner.x + 2, y + 1 + i as u16, inner.width - 4, 1), l, paper_style);
            }
            y += rows + 1;
        }
    } else if let Ok(all) = app.words_of(at) {
        let words: Vec<Word> = all.iter().map(|w| w.word.clone()).collect();
        let (cw, ch) = app.gfx().cell_px();
        let size = (ch as f32 * 1.3 * app.zoom()).max(4.0);
        let inner_px = inner.width.saturating_sub(2).max(1) as u32 * cw as u32;
        if let Ok((img, key)) = text_image(app, &words, inner_px, size, app.theme.core(), None) {
            let rows = cells_for(img.bitmap.height, ch).clamp(1, max_rows);
            let rect = Rect::new(inner.x, y, inner.width, rows);
            // Centre the block of text on the paper, as the mockup does.
            let (ix, iw) = ink_extent(&img, cw as u32);
            let cut = crate::pixels::crop(&img.bitmap, ix, 0, iw, img.bitmap.height);
            place_fitted(app, buf, slots::PREVIEW, rect, key, &cut, HAlign::Center, false, paper);
            y += rows + 1;
        }
    }

    if let Some(t) = ayah.as_ref().and_then(|a| a.translation.as_ref()) {
        let lines = wrap(t, inner.width as usize);
        let room = inner.bottom().saturating_sub(y).saturating_sub(12).max(2) as usize;
        for (i, l) in lines.iter().enumerate().take(room) {
            if y >= inner.bottom() {
                return;
            }
            let last_shown = i + 1 == room && lines.len() > room;
            put_fit(buf, inner.x, y, inner.width, &if last_shown { format!("{l} …") } else { l.clone() }, fg(theme::BRIGHT));
            y += 1;
        }
        y += 1;
    }
    if y >= inner.bottom() {
        return;
    }
    chrome::hrule(buf, Rect::new(inner.x, y, inner.width, 1), theme::BORDER);
    y += 1;
    let surah = app.surah(at.surah).cloned();
    let items = [
        ("SURAH", format!("{} {}", at.surah, app.surah_name(at.surah))),
        ("REVELATION", surah.map_or(String::new(), |s| revelation_name(s.revelation).to_string())),
        ("JUZ", ayah.as_ref().map_or(String::new(), |a| a.juz.to_string())),
        ("PAGE", ayah.as_ref().map_or(String::new(), |a| format!("{} / {}", a.page, app.info.pages))),
    ];
    y += chrome::facts(buf, Rect::new(inner.x, y, inner.width, inner.bottom().saturating_sub(y)), &items) + 1;
    if y >= inner.bottom() {
        return;
    }
    chrome::hrule(buf, Rect::new(inner.x, y, inner.width, 1), theme::BORDER);
    y += 1;
    let key = fg(theme::BRIGHT);
    let dim = fg(theme::DIM);
    let help: [&[(&str, Style)]; 3] = [
        &[("↵", key), (" open on its mushaf page", dim)],
        &[("v", key), (" open in study view", dim)],
        &[("m", key), (" mark · ", dim), ("y", key), (" copy reference", dim)],
    ];
    for segs in help {
        if y >= inner.bottom() {
            break;
        }
        put_segs(buf, inner.x, y, inner.width, segs);
        y += 1;
    }
}

pub fn draw(app: &mut App, buf: &mut Buffer, body: Rect) -> Chrome {
    let (top, rest) = chrome::take_top(body, if body.height >= 4 { 2 } else { 1 });
    query_line(app, buf, top);
    if top.height == 2 {
        chrome::hrule(buf, Rect::new(top.x, top.y + 1, top.width, 1), theme::BORDER);
    }
    let preview_w = if body.width >= 110 { 48 } else { 0 };
    let (list, side) = chrome::take_right(rest, preview_w);
    if preview_w > 0 {
        let (rule, panel) = chrome::take_left(side, 1);
        chrome::vrule(buf, rule, theme::BORDER);
        preview(app, buf, panel);
    }

    let n = app.search.hits.len();
    let sel = app.search.sel.min(n.saturating_sub(1));
    if list.height > 0 && list.width >= 24 {
        if n == 0 {
            let q = app.search.query.trim().to_string();
            let (text, style) = match (&app.search.error, &app.search.ran) {
                (Some(e), _) => (format!("search failed: {e}"), fg(theme::ERROR)),
                (None, Some((ran, _))) if *ran == q => (format!("no match for \"{q}\" in the {}", scope_name(app.search.scope)), fg(theme::DIM)),
                _ => ("type to search · tab switches scope".to_string(), fg(theme::DIM)),
            };
            put_fit(buf, list.x + 2, list.y + 1.min(list.height - 1), list.width - 4, &text, style);
        } else {
            let content_w = list.width - 21;
            // Up to two results of context above the selected one.
            let selected = plan_row(app, &app.search.hits[sel].clone(), content_w);
            let mut before: Vec<RowPlan> = Vec::new();
            let mut used = selected.height();
            for back in 1..=2usize {
                if sel < back {
                    break;
                }
                let plan = plan_row(app, &app.search.hits[sel - back].clone(), content_w);
                if used + plan.height() > list.height {
                    break;
                }
                used += plan.height();
                before.insert(0, plan);
            }
            let first = sel - before.len();
            let mut y = list.y;
            let mut slot = slots::SEARCH_ROW;
            let mut index = first;
            let footer_row = list.bottom() - 1;
            for plan in before.iter().chain(std::iter::once(&selected)) {
                let area = Rect::new(list.x, y, list.width, list.bottom().saturating_sub(y));
                draw_row(app, buf, area, plan, index == sel, slot);
                slot += 1;
                index += 1;
                y = (y + plan.height()).min(list.bottom());
            }
            // Later results, as long as a whole row fits above the footer.
            while index < n {
                let plan = plan_row(app, &app.search.hits[index].clone(), content_w);
                if y + plan.height() > footer_row {
                    break;
                }
                let area = Rect::new(list.x, y, list.width, footer_row - y);
                draw_row(app, buf, area, &plan, false, slot);
                slot += 1;
                index += 1;
                y += plan.height();
            }
            if index < n && y <= footer_row {
                let more = if app.search.capped() {
                    format!("↓ more results · showing the first {n} · sorted by mushaf order")
                } else {
                    "↓ more results · sorted by mushaf order".to_string()
                };
                put_fit(buf, list.x + 2, footer_row, list.width - 4, &more, fg(theme::DIM));
            }
        }
    }

    let q = app.search.query.trim();
    let pos = if n == 0 { format!("\"{q}\"") } else { format!("\"{q}\" · result {}", sel + 1) };
    Chrome {
        hints: vec![("j/k", "result"), ("tab", "scope"), ("n/N", "next/prev match"), ("↵", "open"), ("esc", "back")],
        status: Status {
            chip: "SEARCH",
            chip_bg: theme::CHIP_SEARCH,
            pos,
            info: format!("{} · {n} found", scope_name(app.search.scope)),
            right: String::new(),
            gfx: gfx_label(app),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_take_no_room_and_are_not_spaces() {
        assert_eq!(width(&format!("a{HIT_ON}b{HIT_OFF}c")), 3);
        assert!(!HIT_ON.is_whitespace() && !HIT_OFF.is_whitespace());
    }

    #[test]
    fn marks_the_match() {
        let t = "He is the Beneficent, the Merciful.";
        let a = t.find("Beneficent").unwrap();
        let m = mark_match(t, Some((a, a + 10)), 200);
        assert_eq!(m, format!("He is the {HIT_ON}Beneficent{HIT_OFF}, the Merciful."));
        assert_eq!(strip_marks(&m), t);
        // Bad spans are ignored rather than trusted.
        assert_eq!(mark_match(t, Some((30, 500)), 200), t);
        assert_eq!(mark_match(t, Some((5, 5)), 200), t);
        assert_eq!(mark_match("né", Some((2, 3)), 200), "né");
        assert_eq!(mark_match(t, None, 200), t);
    }

    #[test]
    fn a_match_takes_its_trailing_diacritics() {
        // Base letter + combining acute, then more text. A span that ends
        // after the base letter is widened over the combining mark.
        let t = "ae\u{301}z";
        let m = mark_match(t, Some((0, 2)), 200);
        assert_eq!(m, format!("{HIT_ON}ae\u{301}{HIT_OFF}z"));
    }

    #[test]
    fn long_text_is_windowed_around_the_match() {
        let t = format!("{} needle {}", "word ".repeat(40).trim(), "tail ".repeat(5).trim());
        let a = t.find("needle").unwrap();
        let m = mark_match(&t, Some((a, a + 6)), 60);
        assert!(m.starts_with("… "), "{m}");
        let before_hit = m.split(HIT_ON).next().unwrap();
        assert!(width(before_hit) < 40, "{m}");
        assert!(m.contains(&format!("{HIT_ON}needle{HIT_OFF}")));
    }

    #[test]
    fn highlight_survives_wrapping() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 2));
        let marked = format!("aa {HIT_ON}bb cc{HIT_OFF} dd");
        let lines = wrap(&marked, 5);
        assert_eq!(lines.len(), 2);
        let base = Style::new();
        let hit = Style::new().bg(theme::ACCENT);
        let mut on = false;
        for (i, l) in lines.iter().enumerate() {
            put_marked(&mut buf, 0, i as u16, 20, l, base, hit, &mut on);
        }
        assert_eq!(buf[(0, 0)].bg, ratatui::style::Color::Reset);
        assert_eq!(buf[(3, 0)].bg, theme::ACCENT);
        assert_eq!(buf[(0, 1)].bg, theme::ACCENT);
        assert_eq!(buf[(3, 1)].bg, ratatui::style::Color::Reset);
        assert_eq!(buf[(3, 0)].symbol(), "b");
    }

    #[test]
    fn finds_the_word_of_an_offset() {
        let t = "aa bb cc";
        assert_eq!(word_at_offset(t, 0), 0);
        assert_eq!(word_at_offset(t, 3), 1);
        assert_eq!(word_at_offset(t, 7), 2);
    }
}
