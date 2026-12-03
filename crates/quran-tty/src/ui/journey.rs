//! The journey map: every page, one row per juz, shaded by how often it was
//! read, beside what the selected page and juz hold.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};

use super::chrome::{self, fg, put, put_fit, put_segs, Status};
use super::home::goal_bar;
use super::{gfx_label, Chrome};
use crate::app::{App, Hit};
use crate::text::wrap;
use crate::theme;

/// Shades for pages read 0, 1, 2 and 3 or more times.
const SHADES: [Color; 4] = [theme::BORDER, Color::Rgb(0x5A, 0x4A, 0x28), Color::Rgb(0x9A, 0x7A, 0x3C), theme::ACCENT];
/// Pages whose every ayah is memorised.
const MEMORISED: Color = theme::CHIP_RECITE;

pub fn draw(app: &mut App, buf: &mut Buffer, body: Rect) -> Chrome {
    let table = app.juz_table();
    let widest = table.iter().map(|&(_, a, b)| b - a + 1).max().unwrap_or(20);
    let area = chrome::inset(body, 2, 1);
    // Two cells a page when they fit, one otherwise.
    let panel_w: u16 = if area.width >= 4 + widest * 2 + 40 { 36 } else { 0 };
    let cell = if area.width.saturating_sub(panel_w) >= 4 + widest * 2 + 2 { 2 } else { 1 };
    let (grid, panel) = chrome::take_right(area, panel_w);
    map(app, buf, grid, &table, cell);
    if panel_w > 0 {
        side(app, buf, chrome::inset(panel, 2, 0), &table);
    }
    let sel = app.journey.sel;
    let (done, total) = app.progress.khatm();
    let juz = table.iter().find(|&&(_, a, b)| sel >= a && sel <= b).map_or(0, |t| t.0);
    let status = Status {
        chip: "JOURNEY",
        chip_bg: theme::ACCENT,
        pos: format!("page {sel} · juz {juz}"),
        info: format!("khatm {}% · {done} of {total} pages", done * 100 / total.max(1)),
        right: app.info.name.clone(),
        gfx: gfx_label(app),
    };
    let hints = vec![("h/l", "page"), ("j/k", "juz"), ("↵", "open"), ("g", "first unread"), ("~", "home"), ("esc", "back")];
    Chrome { hints, status }
}

fn map(app: &mut App, buf: &mut Buffer, area: Rect, table: &[(u8, u16, u16)], cell: u16) {
    if area.height < 3 || area.width < 10 {
        return;
    }
    put(buf, area.x, area.y, area.width, "EVERY PAGE · one row per juz", fg(theme::DIM));
    let rows = area.height.saturating_sub(3) as usize;
    let (sel_row, _) = app.journey_cell(app.journey.sel);
    let top = if table.len() <= rows { 0 } else { sel_row.saturating_sub(rows / 2).min(table.len() - rows) };
    let rtl = !app.pages_ltr;
    let widest = table.iter().map(|&(_, a, b)| b - a + 1).max().unwrap_or(1);
    let grid_x = area.x + 4;
    let grid_w = widest * cell;
    for (r, &(juz, from, to)) in table.iter().enumerate().skip(top).take(rows) {
        let y = area.y + 2 + (r - top) as u16;
        let on_row = r == sel_row;
        put(buf, area.x, y, 3, &format!("{juz:>3}"), fg(if on_row { theme::ACCENT } else { theme::DIMMER }));
        for p in from..=to {
            let col = p - from;
            let x = if rtl { grid_x + grid_w - (col + 1) * cell } else { grid_x + col * cell };
            if x + cell > area.right() {
                continue;
            }
            let colour = if app.page_memorised(p) { MEMORISED } else { SHADES[app.progress.reads(p).min(3) as usize] };
            let selected = p == app.journey.sel;
            let style = if selected { fg(theme::BRIGHT).bg(theme::POP_SEL) } else { fg(colour) };
            let glyph = if selected { "◆" } else { "■" };
            put(buf, x, y, 1, glyph, style);
            if cell == 2 {
                put(buf, x + 1, y, 1, " ", if selected { Style::new().bg(theme::POP_SEL) } else { Style::new() });
            }
            app.hits.push((Rect::new(x, y, cell, 1), Hit::JourneyPage(p)));
        }
    }
    // The key, under the map.
    let ly = (area.y + 2 + rows.min(table.len()) as u16 + 1).min(area.bottom().saturating_sub(1));
    let dim = fg(theme::DIM);
    put_segs(
        buf,
        grid_x,
        ly,
        area.right().saturating_sub(grid_x),
        &[
            ("not read ", dim),
            ("■", fg(SHADES[0])),
            (" ", dim),
            ("■", fg(SHADES[1])),
            (" ", dim),
            ("■", fg(SHADES[2])),
            (" ", dim),
            ("■", fg(SHADES[3])),
            (" read often   ", dim),
            ("■", fg(MEMORISED)),
            (" memorised", dim),
        ],
    );
}

fn side(app: &mut App, buf: &mut Buffer, area: Rect, table: &[(u8, u16, u16)]) {
    let sel = app.journey.sel;
    let Some(&(juz, from, to)) = table.iter().find(|&&(_, a, b)| sel >= a && sel <= b) else { return };
    let mut y = area.y;
    let line = |buf: &mut Buffer, y: &mut u16, s: &str, style: Style| {
        if *y < area.bottom() {
            put_fit(buf, area.x, *y, area.width, s, style);
        }
        *y += 1;
    };
    line(buf, &mut y, &format!("PAGE {sel}"), fg(theme::DIM));
    if let Ok(meta) = app.meta(sel) {
        let name = app.surah_name(meta.first_ayah.surah).to_string();
        line(buf, &mut y, &format!("{name} · {}–{}", meta.first_ayah, meta.last_ayah), fg(theme::BRIGHT));
    }
    let reads = app.progress.reads(sel);
    let read = match reads {
        0 => "not read yet".to_string(),
        1 => "read once".to_string(),
        n => format!("read {n} times"),
    };
    let memorised = if app.page_memorised(sel) { " · memorised" } else { "" };
    line(buf, &mut y, &format!("{read}{memorised}"), fg(theme::SOFT));
    y += 1;
    line(buf, &mut y, &format!("JUZ {juz} · pages {from}–{to}"), fg(theme::DIM));
    let unread: Vec<u16> = (from..=to).filter(|&p| app.progress.reads(p) == 0).collect();
    let count = (to - from + 1) as usize;
    line(buf, &mut y, &format!("read {} of {count} pages", count - unread.len()), fg(theme::ACCENT));
    if !unread.is_empty() {
        let list: Vec<String> = unread.iter().map(|p| p.to_string()).collect();
        let text = format!("not yet: {}", list.join(" · "));
        for l in wrap(&text, area.width as usize).iter().take(3) {
            line(buf, &mut y, l, fg(theme::DIMMER));
        }
    }
    y += 1;
    if y < area.bottom() {
        chrome::hrule(buf, Rect::new(area.x, y, area.width, 1), theme::BORDER);
    }
    y += 2;
    let (done, total) = app.progress.khatm();
    line(buf, &mut y, "THIS KHATM", fg(theme::DIM));
    if y < area.bottom() {
        goal_bar(buf, Rect::new(area.x, y, area.width, 1), done as u16, total as u16, theme::BG);
    }
    y += 1;
    line(buf, &mut y, &format!("{done} of {total} pages"), fg(theme::BRIGHT));
    let goal = app.progress.goal.max(1) as usize;
    let days = (total - done).div_ceil(goal);
    line(buf, &mut y, &format!("{goal} a day → done in {days} days"), fg(theme::DIM));
    y += 1;
    let today = app.progress.pages_today(app.today);
    line(buf, &mut y, "TODAY", fg(theme::DIM));
    if y < area.bottom() {
        goal_bar(buf, Rect::new(area.x, y, area.width.min(24), 1), today, goal as u16, theme::BG);
    }
    y += 1;
    let note = if today as usize >= goal { format!("{today} pages · goal met") } else { format!("{today} of {goal} pages") };
    line(buf, &mut y, &note, fg(theme::SOFT));
    y += 1;
    for l in wrap("A page counts as read once you turn past it. ↵ opens a page; g finds the first unread.", area.width as usize) {
        line(buf, &mut y, &l, fg(theme::DIMMER));
    }
}
