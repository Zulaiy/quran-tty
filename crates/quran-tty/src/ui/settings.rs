//! The settings page: fields in groups, each with its control, and the open
//! dropdown on top. Every control records where it is, for the mouse.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

use super::chrome::{self, bold, fg, put, put_fit, put_right, put_segs};
use super::overlays::{footer, popup};
use crate::app::{App, Control, Hit, SettingClick, Settings, FIELDS};
use crate::text::width;
use crate::theme;

/// Columns: the label, then the control.
const LABEL_W: u16 = 14;
const CONTROL_W: u16 = 30;
/// Most options a dropdown shows at once.
const DROP_ROWS: usize = 8;
/// Cells of a `−`/`+` bar.
const BAR_W: u16 = 12;

enum Line {
    Head(&'static str),
    Blank,
    Field(usize),
}

fn lines() -> Vec<Line> {
    let mut out = Vec::new();
    let mut section = "";
    for (i, f) in FIELDS.iter().enumerate() {
        if f.section() != section {
            if !out.is_empty() {
                out.push(Line::Blank);
            }
            section = f.section();
            out.push(Line::Head(section));
        }
        out.push(Line::Field(i));
    }
    out
}

pub fn draw(app: &mut App, buf: &mut Buffer, area: Rect, s: &Settings) -> Rect {
    let lines = lines();
    let w = area.width.saturating_sub(4).min(LABEL_W + CONTROL_W + 34);
    // Border, title, rule, a blank, the lines, footer and its rule.
    let h = area.height.saturating_sub(2).min(lines.len() as u16 + 8);
    if w < LABEL_W + 24 || h < 9 {
        let rect = Rect::new(area.x, area.bottom().saturating_sub(1), area.width, area.height.min(1));
        chrome::clear(buf, rect, Style::new().bg(theme::POP_BG));
        put_fit(buf, rect.x, rect.y, rect.width, "settings: the window is too small", fg(theme::DIM));
        return rect;
    }
    let rect = Rect::new(area.x + (area.width - w) / 2, area.y + ((area.height - h) / 2).min(2), w, h);
    if s.open.is_some() {
        // A click anywhere on the page closes the open list; what is under
        // the pointer, drawn later, comes first.
        app.hits.push((rect, Hit::Setting(s.sel, SettingClick::Close)));
    }
    let inner = popup(buf, rect);
    put(buf, inner.x + 2, inner.y, inner.width.saturating_sub(4), "Settings", bold(theme::ACCENT));
    let note = match &s.last {
        Some(cmd) => format!("same as {cmd}"),
        None => "saved as you go".to_string(),
    };
    let note_style = if s.last.is_some() { fg(theme::TEAL) } else { fg(theme::DIM) };
    put_right(buf, Rect::new(inner.x, inner.y, inner.width.saturating_sub(2), 1), &note, note_style);
    chrome::hrule(buf, Rect::new(inner.x, inner.y + 1, inner.width, 1), theme::BORDER);

    let (rest, foot) = footer(buf, inner, 1);
    if foot.height > 0 {
        let key = fg(theme::BRIGHT);
        let dim = fg(theme::DIM);
        let segs: &[(&str, Style)] = if s.open.is_some() {
            &[("j/k", key), (" move  ", dim), ("↵", key), (" choose  ", dim), ("esc", key), (" back", dim)]
        } else {
            &[("j/k", key), (" field  ", dim), ("h/l", key), (" change  ", dim), ("↵", key), (" open  ", dim), ("esc", key), (" close", dim)]
        };
        put_segs(buf, foot.x + 2, foot.y, foot.width.saturating_sub(4), segs);
    }

    let body = Rect::new(rest.x, rest.y + 3, rest.width, rest.height.saturating_sub(3));
    let rows = body.height as usize;
    let sel_line = lines.iter().position(|l| matches!(l, Line::Field(i) if *i == s.sel)).unwrap_or(0);
    // Keep the selected field in view, with its heading when there is room.
    let first = (sel_line + 1).saturating_sub(rows).min(lines.len().saturating_sub(rows));
    let x0 = body.x + 2;
    let cx = x0 + LABEL_W;
    let cw = CONTROL_W.min(body.right().saturating_sub(cx + 1));
    let mut open_box = None;
    for (n, line) in lines.iter().enumerate().skip(first).take(rows) {
        let y = body.y + (n - first) as u16;
        let i = match line {
            Line::Blank => continue,
            Line::Head(t) => {
                put(buf, x0, y, body.width.saturating_sub(4), t, fg(theme::DIM));
                continue;
            }
            Line::Field(i) => *i,
        };
        let field = FIELDS[i];
        let row = Rect::new(body.x, y, body.width, 1);
        let selected = i == s.sel;
        if selected {
            chrome::fill(buf, row, Style::new().bg(theme::POP_SEL));
            chrome::fill(buf, Rect::new(body.x, y, 1, 1), Style::new().bg(theme::ACCENT));
        }
        app.hits.push((row, Hit::Setting(i, SettingClick::Open)));
        let label_style = if selected { bold(theme::BRIGHT) } else { fg(theme::TEXT) };
        put_fit(buf, x0, y, LABEL_W - 1, field.label(), label_style);

        let used = match app.setting(field) {
            Control::Choice { options, current } => {
                let open = selected && s.open.is_some();
                let value = options.get(current).cloned().unwrap_or_default();
                let b = Rect::new(cx, y, cw, 1);
                field_box(buf, b, &value, if open { "▴" } else { "▾" }, open);
                if open {
                    open_box = Some((b, options, current));
                }
                cw
            }
            Control::Picker(value) => {
                field_box(buf, Rect::new(cx, y, cw, 1), &value, "›", false);
                cw
            }
            Control::Toggle { options, current } => {
                let mut x = cx;
                for (j, o) in options.iter().enumerate() {
                    let label = format!(" {o} ");
                    let style = if j == current {
                        bold(theme::BG).bg(theme::ACCENT)
                    } else {
                        fg(theme::SOFT).bg(theme::SEL_BG)
                    };
                    let n = put(buf, x, y, (cx + cw).saturating_sub(x), &label, style);
                    app.hits.push((Rect::new(x, y, n, 1), Hit::Setting(i, SettingClick::Pick(j))));
                    x += n + 1;
                }
                x.saturating_sub(cx)
            }
            Control::Step { value, frac } => {
                let button = fg(theme::BRIGHT).bg(theme::SEL_BG);
                put(buf, cx, y, 3, " − ", button);
                app.hits.push((Rect::new(cx, y, 3, 1), Hit::Setting(i, SettingClick::Step(-1))));
                let filled = (frac.clamp(0.0, 1.0) * BAR_W as f32).round() as u16;
                for k in 0..BAR_W {
                    let c = if k < filled { theme::ACCENT } else { theme::BORDER };
                    put(buf, cx + 4 + k, y, 1, "━", fg(c));
                }
                let plus = cx + 5 + BAR_W;
                put(buf, plus, y, 3, " + ", button);
                app.hits.push((Rect::new(plus, y, 3, 1), Hit::Setting(i, SettingClick::Step(1))));
                put(buf, plus + 4, y, 6, &value, bold(theme::BRIGHT));
                BAR_W + 13
            }
            Control::Off(why) => {
                put_fit(buf, cx + 1, y, cw.saturating_sub(1), why, fg(theme::DIMMER));
                continue;
            }
        };
        // The note, where there is room after the control.
        let hx = cx + used.max(cw) + 2;
        let help = field.help();
        if hx + width(help) as u16 + 2 <= body.right() {
            put(buf, hx, y, body.right() - hx, help, fg(theme::DIMMER));
        }
    }

    if let (Some((b, options, current)), Some(hi)) = (open_box, s.open) {
        // Clear of the footer: the list opens upwards near the bottom.
        let within = Rect::new(inner.x, inner.y + 2, inner.width, body.bottom().saturating_sub(inner.y + 2));
        dropdown(app, buf, within, b, &options, current, hi, s.sel);
    }
    rect
}

/// A field that opens something: its value and a sign at the right.
fn field_box(buf: &mut Buffer, b: Rect, value: &str, sign: &str, open: bool) {
    chrome::fill(buf, b, Style::new().bg(theme::SEL_BG));
    let style = if open { bold(theme::ACCENT) } else { fg(theme::BRIGHT) };
    put_fit(buf, b.x + 1, b.y, b.width.saturating_sub(4), value, style.bg(theme::SEL_BG));
    put(buf, b.right().saturating_sub(2), b.y, 1, sign, fg(theme::DIM).bg(theme::SEL_BG));
}

/// The open list, under its field (above it when there is no room below).
#[allow(clippy::too_many_arguments)]
fn dropdown(app: &mut App, buf: &mut Buffer, within: Rect, b: Rect, options: &[String], current: usize, hi: usize, field: usize) {
    let shown = options.len().min(DROP_ROWS);
    let h = shown as u16 + 2;
    let y = if b.y + 1 + h <= within.bottom() { b.y + 1 } else { b.y.saturating_sub(h).max(within.y) };
    let rect = Rect::new(b.x, y, b.width, h).intersection(within);
    if rect.height < 3 {
        return;
    }
    let inner = popup(buf, rect);
    let first = (hi + 1).saturating_sub(inner.height as usize);
    for (n, o) in options.iter().enumerate().skip(first).take(inner.height as usize) {
        let y = inner.y + (n - first) as u16;
        let row = Rect::new(inner.x, y, inner.width, 1);
        if n == hi {
            chrome::fill(buf, row, Style::new().bg(theme::POP_SEL));
        }
        if n == current {
            put(buf, inner.x + 1, y, 1, "✓", bold(theme::ACCENT));
        }
        let style = if n == hi { bold(theme::BRIGHT) } else { fg(theme::TEXT) };
        put_fit(buf, inner.x + 3, y, inner.width.saturating_sub(4), o, style);
        app.hits.push((row, Hit::Setting(field, SettingClick::Pick(n))));
    }
}
