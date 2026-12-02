//! Compare view: one ayah, its Arabic on top, and every installed
//! translation underneath, with a side panel for choosing which are shown
//! and which one is primary.
//!
//! The mockup's "where they differ" strip is not here: it needs word-level
//! alignment between translations, which nothing provides.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use quran_tty_core::Translation;

use super::chrome::{self, bold, fg, italic, put, put_fit, put_right, Status};
use super::reader::position_label;
use super::study::{arabic_of, draw_arabic};
use super::{gfx_label, slots, Chrome};
use crate::app::App;
use crate::text::wrap;
use crate::theme;

/// Width of the name column in front of each translation.
const NAME_W: u16 = 20;

fn credit(t: &Translation) -> String {
    match t.year {
        Some(y) => format!("{} · {y}", t.language),
        None => t.language.clone(),
    }
}

struct Row<'a> {
    t: &'a Translation,
    hidden: bool,
    lines: Vec<String>,
}

impl Row<'_> {
    /// Text lines (at least the two of the name column) plus a rule.
    fn height(&self) -> u16 {
        if self.hidden {
            2
        } else {
            (self.lines.len() as u16).max(2) + 1
        }
    }
}

fn side_panel(app: &App, buf: &mut Buffer, area: Rect) {
    let inner = chrome::inset(area, 2, 1);
    if inner.is_empty() {
        return;
    }
    let mut y = inner.y;
    let bottom = inner.bottom();
    let line = |buf: &mut Buffer, y: &mut u16, s: &str, style: Style| {
        if *y < bottom {
            put_fit(buf, inner.x, *y, inner.width, s, style);
        }
        *y += 1;
    };
    line(buf, &mut y, "SOURCES", fg(theme::DIM));
    for (i, t) in app.translations.iter().enumerate() {
        if y >= bottom {
            break;
        }
        let on = !app.hidden.contains(&t.id);
        let cursor = i == app.compare_sel;
        if cursor {
            chrome::fill(buf, Rect::new(area.x + 1, y, area.width.saturating_sub(1), 1), Style::new().bg(theme::SEL_BG));
        }
        let mut x = inner.x;
        x += put(buf, x, y, 4, if on { "[x] " } else { "[ ] " }, fg(if on { theme::ACCENT } else { theme::DIM }));
        let name_style = if cursor { bold(theme::BRIGHT) } else { fg(if on { theme::TEXT } else { theme::DIM }) };
        put_fit(buf, x, y, inner.right().saturating_sub(x), &t.name, name_style);
        let tail = credit(t);
        if crate::text::width(&t.name) + crate::text::width(&tail) + 6 <= inner.width as usize {
            put_right(buf, Rect::new(inner.x, y, inner.width, 1), &tail, fg(theme::DIM));
        }
        y += 1;
    }
    line(buf, &mut y, "", fg(theme::DIM));
    if y < bottom {
        let x = inner.x + put(buf, inner.x, y, 2, "a ", fg(theme::BRIGHT));
        put_fit(buf, x, y, inner.right().saturating_sub(x), "add another…", fg(theme::DIM));
    }
    y += 2;

    line(buf, &mut y, "PRIMARY", fg(theme::DIM));
    match app.primary_info() {
        Some(t) => line(buf, &mut y, &t.name, fg(theme::BRIGHT)),
        None => line(buf, &mut y, "none", fg(theme::DIM)),
    }
    for l in wrap("Shown beside the page. P on a row changes it.", inner.width as usize) {
        line(buf, &mut y, &l, fg(theme::DIM));
    }
    y += 1;

    if let Some(t) = app.translations.get(app.compare_sel) {
        line(buf, &mut y, "SELECTED", fg(theme::DIM));
        line(buf, &mut y, &t.translator, fg(theme::TEXT));
        for l in wrap(&t.licence, inner.width as usize) {
            line(buf, &mut y, &l, fg(theme::DIM));
        }
        if t.rtl {
            for l in wrap("Right-to-left text: how it looks depends on your terminal.", inner.width as usize) {
                line(buf, &mut y, &l, fg(theme::DIM));
            }
        }
    }
}

pub fn draw(app: &mut App, buf: &mut Buffer, body: Rect) -> Chrome {
    let panel_w = if body.width >= 100 { 36 } else { 0 };
    let (main, side) = chrome::take_right(body, panel_w);
    if panel_w > 0 {
        let (rule, panel) = chrome::take_left(side, 1);
        chrome::vrule(buf, rule, theme::BORDER);
        side_panel(app, buf, panel);
    }

    let at = app.cur;
    let shown = app.shown_translations().len();
    let total = app.translations.len();
    let inner = chrome::inset(main, 2, 0);
    if inner.width >= 20 && inner.height >= 3 {
        let mut y = inner.y;
        // Heading.
        put(buf, inner.x, y, inner.width, "Translations", bold(theme::ACCENT));
        let tally = if total == 0 { "none installed".to_string() } else { format!("{shown} shown · {total} installed") };
        put_right(buf, Rect::new(inner.x, y, inner.width, 1), &tally, fg(theme::DIM));
        y += 1;
        chrome::hrule(buf, Rect::new(main.x, y, main.width, 1), theme::BORDER);
        y += 1;

        // The ayah itself.
        let max_rows = (inner.height / 3).max(2);
        let arabic = arabic_of(app, at, false, inner.width, max_rows);
        let rows = arabic.rows().min(inner.bottom().saturating_sub(y));
        draw_arabic(app, buf, slots::COMPARE_AYAH, Rect::new(inner.x, y, inner.width, rows), &arabic, fg(theme::BRIGHT));
        y += rows;
        if let Some(t) = app.ayah_data(at).ok().and_then(|a| a.transliteration.clone()) {
            for l in wrap(&t, inner.width as usize).into_iter().take(2) {
                if y < inner.bottom() {
                    put_right(buf, Rect::new(inner.x, y, inner.width, 1), &l, italic(theme::DIM));
                }
                y += 1;
            }
        }
        y += 1;

        // One row per installed translation.
        let text_w = inner.width.saturating_sub(NAME_W + 2).max(10) as usize;
        let translations = app.translations.clone();
        let rows: Vec<Row> = translations
            .iter()
            .map(|t| {
                let hidden = app.hidden.contains(&t.id);
                let lines = if hidden {
                    Vec::new()
                } else {
                    match app.store().translation_text(&t.id, at) {
                        Ok(Some(text)) => wrap(&text, text_w),
                        Ok(None) => vec!["(no text for this ayah)".to_string()],
                        Err(e) => vec![format!("unreadable: {e}")],
                    }
                };
                Row { t, hidden, lines }
            })
            .collect();
        // Scroll so the selected row is in view.
        let room = inner.bottom().saturating_sub(y);
        let mut first = 0usize;
        while first < app.compare_sel
            && rows[first..=app.compare_sel.min(rows.len().saturating_sub(1))].iter().map(Row::height).sum::<u16>() > room
        {
            first += 1;
        }
        for (i, row) in rows.iter().enumerate().skip(first) {
            if y >= inner.bottom() {
                break;
            }
            let cursor = i == app.compare_sel;
            let h = row.height().min(inner.bottom() - y);
            let body_h = h.saturating_sub(1).max(1);
            if cursor {
                chrome::fill(buf, Rect::new(main.x, y, main.width, body_h), Style::new().bg(theme::SEL_BG));
                chrome::fill(buf, Rect::new(main.x, y, 1, body_h), Style::new().bg(theme::ACCENT));
            }
            let primary = app.primary.as_deref() == Some(row.t.id.as_str());
            let name_style = match (cursor, row.hidden) {
                (true, _) => bold(theme::ACCENT),
                (false, true) => fg(theme::DIM),
                (false, false) => bold(theme::TEXT),
            };
            put_fit(buf, inner.x, y, NAME_W, &row.t.name, name_style);
            if row.hidden {
                put_fit(buf, inner.x + NAME_W + 2, y, text_w as u16, "hidden · x shows it", fg(theme::DIM));
            } else {
                let second = if primary { format!("{} · primary", credit(row.t)) } else { credit(row.t) };
                if body_h >= 2 {
                    put_fit(buf, inner.x, y + 1, NAME_W, &second, fg(theme::DIM));
                }
                for (n, l) in row.lines.iter().enumerate().take(body_h as usize) {
                    put_fit(buf, inner.x + NAME_W + 2, y + n as u16, text_w as u16, l, fg(theme::BRIGHT));
                }
            }
            let rule_y = y + row.height() - 1;
            if rule_y < inner.bottom() {
                chrome::hrule(buf, Rect::new(main.x, rule_y, main.width, 1), theme::ROW_RULE);
            }
            y += row.height();
        }
        if total == 0 && y < inner.bottom() {
            put_fit(buf, inner.x, y, inner.width, "No translation is installed. Press a to add one.", fg(theme::DIM));
        }
    }

    Chrome {
        hints: vec![
            ("j/k", "translation"),
            ("J/K", "ayah"),
            ("x", "show/hide"),
            ("P", "make primary"),
            ("a", "add"),
            ("d", "remove"),
            ("esc", "back"),
        ],
        status: Status {
            chip: "STUDY",
            chip_bg: theme::TEAL,
            pos: format!("{} · compare", position_label(app)),
            info: match total {
                1 => "1 translation".to_string(),
                n => format!("{n} translations"),
            },
            right: app.info.name.clone(),
            gfx: gfx_label(app),
        },
    }
}
