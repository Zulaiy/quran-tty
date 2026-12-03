//! The home screen: carry on reading, find a surah, juz or page, and the
//! way to everything else.

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Style;

use super::chrome::{self, bold, fg, put, put_fit, put_right, Status};
use super::image::{page_image, place_fitted};
use super::{gfx_label, slots, Chrome, PAGE_ASPECT};
use crate::app::{App, Hit, HomeTab};
use crate::gfx::Paint;
use crate::pixels::HAlign;
use crate::text::width;
use crate::theme;

pub fn draw(app: &mut App, buf: &mut Buffer, body: Rect) -> Chrome {
    let (left_w, right_w) = match body.width {
        w if w >= 120 => (42, 32),
        w if w >= 84 => (38, 0),
        _ => (0, 0),
    };
    let (left, rest) = chrome::take_left(body, left_w);
    let (mid, right) = chrome::take_right(rest, right_w);
    if left_w > 0 {
        left_column(app, buf, chrome::inset(left, 2, 1));
    }
    middle(app, buf, chrome::inset(mid, 2, 1), left_w == 0);
    if right_w > 0 {
        right_column(app, buf, chrome::inset(right, 2, 1));
    }
    let today = app.progress.pages_today(app.today);
    let status = Status {
        chip: "HOME",
        chip_bg: theme::ACCENT,
        pos: format!("{} surahs · {} pages", app.surahs.len(), app.info.pages),
        info: format!("today {today} of {} pages", app.progress.goal),
        right: app.info.name.clone(),
        gfx: gfx_label(app),
    };
    let hints = if app.home.editing {
        vec![("↵", "open"), ("↑/↓", "choose"), ("tab", "surah · juz · page"), ("esc", "done")]
    } else {
        vec![
            ("↵", "open"),
            ("c", "continue"),
            ("/", "find"),
            ("tab", "surah · juz · page"),
            ("J", "journey"),
            ("R", "review"),
            (",", "settings"),
            ("q", "quit"),
        ]
    };
    Chrome { hints, status }
}

fn key_hit(c: char) -> Hit {
    Hit::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

fn left_column(app: &mut App, buf: &mut Buffer, area: Rect) {
    if area.width < 20 || area.height < 4 {
        return;
    }
    let mut y = area.y;
    put(buf, area.x, y, area.width, "qtty", bold(theme::ACCENT));
    put(buf, area.x, y + 1, area.width, "the Quran in your terminal", fg(theme::DIM));
    y += 3;

    // The continue card: a small picture of the page, and where it is.
    let pictures = app.gfx().paint_mode() != Paint::Text;
    let (cw, ch) = app.gfx().cell_px();
    let thumb_cols: u16 = if pictures { 12 } else { 0 };
    let thumb_rows = if pictures {
        ((thumb_cols as f32 * cw.max(1) as f32 / PAGE_ASPECT) / ch.max(1) as f32).round() as u16
    } else {
        0
    };
    let card_h = (thumb_rows.max(7) + 2).min(area.bottom().saturating_sub(y));
    if card_h >= 5 {
        let card = Rect::new(area.x, y, area.width, card_h);
        chrome::fill(buf, card, Style::new().bg(theme::POP_BG));
        chrome::frame(buf, card, theme::ACCENT);
        app.hits.push((card, key_hit('c')));
        let inner = chrome::inset(card, 2, 1);
        let mut tx = inner.x;
        if pictures && thumb_rows + 2 <= card_h + 1 && inner.width > thumb_cols + 16 {
            let rows = thumb_rows.min(inner.height);
            let rect = Rect::new(inner.x, inner.y, thumb_cols, rows);
            let (w, h) = (thumb_cols as u32 * cw as u32, rows as u32 * ch as u32);
            let page = app.page;
            let cur = app.cur;
            if let Ok((img, key)) = page_image(app, page, w, h, true, Some(cur)) {
                let paper = app.theme.core().paper;
                place_fitted(app, buf, slots::HOME_PAGE, rect, key, &img.bitmap, HAlign::Center, true, paper);
            }
            tx += thumb_cols + 2;
        }
        let tw = inner.right().saturating_sub(tx);
        let bg = |s: Style| s.bg(theme::POP_BG);
        let mut ty = inner.y;
        let line = |buf: &mut Buffer, ty: &mut u16, s: &str, style: Style| {
            if *ty < inner.bottom() {
                put_fit(buf, tx, *ty, tw, s, bg(style));
            }
            *ty += 1;
        };
        line(buf, &mut ty, "CONTINUE · c", fg(theme::DIM));
        let surah = format!("{} {}", app.cur.surah, app.surah_name(app.cur.surah));
        line(buf, &mut ty, &surah, bold(theme::BRIGHT));
        line(buf, &mut ty, &format!("ayah {} · page {}", app.cur.ayah, app.page), fg(theme::TEXT));
        line(buf, &mut ty, "", fg(theme::TEXT));
        line(buf, &mut ty, "TODAY", fg(theme::DIM));
        let goal = app.progress.goal.max(1);
        let done = app.progress.pages_today(app.today);
        if ty < inner.bottom() {
            goal_bar(buf, Rect::new(tx, ty, tw.min(24), 1), done, goal, theme::POP_BG);
        }
        ty += 1;
        let note = if done >= goal { format!("{done} pages · goal met") } else { format!("{done} of {goal} pages") };
        line(buf, &mut ty, &note, fg(theme::DIMMER));
        y += card_h + 1;
    }

    // The way to the other screens.
    if y < area.bottom() {
        put(buf, area.x, y, area.width, "GO TO", fg(theme::DIM));
        y += 1;
    }
    let (done, total) = app.progress.khatm();
    let due = app.progress.due(app.today).count();
    let actions: [(char, &str, String); 6] = [
        ('c', "Continue reading", String::new()),
        ('J', "Journey", format!("{}% of this khatm", done * 100 / total.max(1))),
        ('R', "Hifz review", if due == 0 { "nothing due".to_string() } else { format!("{due} due") }),
        ('s', "Search", String::new()),
        (',', "Settings", String::new()),
        ('?', "Every key", String::new()),
    ];
    for (k, label, note) in actions {
        if y >= area.bottom() {
            break;
        }
        let row = Rect::new(area.x, y, area.width, 1);
        app.hits.push((row, key_hit(k)));
        put(buf, area.x + 1, y, 2, &k.to_string(), bold(theme::BRIGHT));
        put_fit(buf, area.x + 4, y, area.width.saturating_sub(4), label, fg(theme::TEXT));
        if !note.is_empty() && width(label) + width(&note) + 6 < area.width as usize {
            let colour = if k == 'R' && due > 0 { theme::CHIP_RECITE } else { theme::DIMMER };
            put_right(buf, row, &note, fg(colour));
        }
        y += 1;
    }
}

/// `done` of `goal` as segments, or a bar when the goal is large.
pub fn goal_bar(buf: &mut Buffer, area: Rect, done: u16, goal: u16, bg: ratatui::style::Color) {
    let goal = goal.max(1);
    if goal * 3 <= area.width {
        for i in 0..goal {
            let colour = if i < done { theme::ACCENT } else { theme::BORDER };
            put(buf, area.x + i * 3, area.y, 2, "━━", fg(colour).bg(bg));
        }
    } else {
        let filled = (area.width as u32 * done.min(goal) as u32 / goal as u32) as u16;
        for i in 0..area.width {
            let colour = if i < filled { theme::ACCENT } else { theme::BORDER };
            put(buf, area.x + i, area.y, 1, "━", fg(colour).bg(bg));
        }
    }
}

fn middle(app: &mut App, buf: &mut Buffer, area: Rect, alone: bool) {
    if area.width < 16 || area.height < 4 {
        return;
    }
    let mut y = area.y;
    if alone {
        // No room for the card: one line says where reading stopped.
        let line = format!("c continue · {} {} · page {}", app.surah_name(app.cur.surah), app.cur, app.page);
        put_fit(buf, area.x, y, area.width, &line, fg(theme::ACCENT));
        app.hits.push((Rect::new(area.x, y, area.width, 1), key_hit('c')));
        y += 2;
    }

    // The find box.
    let label = "FIND ";
    put(buf, area.x, y, 5, label, fg(theme::DIM));
    let field = Rect::new(area.x + 5, y, area.width.saturating_sub(5), 1);
    chrome::fill(buf, field, Style::new().bg(theme::SEL_BG));
    app.hits.push((field, key_hit('/')));
    let editing = app.home.editing;
    if app.home.query.is_empty() && !editing {
        put_fit(buf, field.x + 1, y, field.width.saturating_sub(2), "a surah, 2:255, j 30 or p 300  ·  / to type", fg(theme::DIMMER).bg(theme::SEL_BG));
    } else {
        let used = put_fit(buf, field.x + 1, y, field.width.saturating_sub(3), &app.home.query, fg(theme::BRIGHT).bg(theme::SEL_BG));
        if editing {
            put(buf, field.x + 1 + used, y, 1, " ", Style::new().bg(theme::BRIGHT));
        }
    }
    y += 2;

    // Tabs.
    let mut x = area.x;
    for tab in HomeTab::ALL {
        let label = format!(" {} ", tab.label());
        let on = tab == app.home.tab;
        let style = if on { bold(theme::BG).bg(theme::ACCENT) } else { fg(theme::SOFT).bg(theme::SEL_BG) };
        let n = put(buf, x, y, area.right().saturating_sub(x), &label, style);
        app.hits.push((Rect::new(x, y, n, 1), Hit::HomeTab(tab)));
        x += n + 1;
    }
    y += 1;
    chrome::hrule(buf, Rect::new(area.x, y, area.width, 1), theme::ROW_RULE);
    y += 1;

    let rows = app.home_rows();
    let list = Rect::new(area.x, y, area.width, area.bottom().saturating_sub(y));
    if rows.is_empty() {
        put_fit(buf, list.x + 1, list.y, list.width, "Nothing matches. ↵ goes to a place such as 2:255 or p 42.", fg(theme::DIM));
        return;
    }
    let sel = app.home.sel.min(rows.len() - 1);
    let visible = list.height as usize;
    let top = if rows.len() <= visible { 0 } else { sel.saturating_sub(visible / 3).min(rows.len() - visible) };
    let arabic = app.gfx().paint_mode() == Paint::Text;
    let name_w: u16 = 22;
    let info_w: u16 = 14;
    for (i, row) in rows.iter().enumerate().skip(top).take(visible) {
        let ry = list.y + (i - top) as u16;
        let r = Rect::new(list.x, ry, list.width, 1);
        app.hits.push((r, Hit::HomeRow(i)));
        let selected = i == sel;
        if selected {
            chrome::fill(buf, r, Style::new().bg(theme::SEL_BG));
            chrome::fill(buf, Rect::new(list.x, ry, 1, 1), Style::new().bg(theme::ACCENT));
        }
        put(buf, list.x + 1, ry, 4, &format!("{:>4}", row.number), fg(if selected { theme::ACCENT } else { theme::DIMMER }));
        put_fit(buf, list.x + 7, ry, name_w, &row.name, fg(if selected { theme::BRIGHT } else { theme::TEXT }));
        let dx = list.x + 7 + name_w + 1;
        let tail = if arabic && !row.arabic.is_empty() { format!("{}  {}", row.info, row.arabic) } else { row.info.clone() };
        let tail_w = (width(&tail) as u16).max(info_w);
        let room = list.right().saturating_sub(dx + tail_w + 2);
        if room > 6 {
            put_fit(buf, dx, ry, room, &row.detail, fg(theme::DIM));
        }
        if list.width > name_w + tail_w + 10 {
            put_right(buf, Rect::new(list.x, ry, list.width.saturating_sub(1), 1), &tail, fg(theme::DIMMER));
        }
    }
}

fn right_column(app: &mut App, buf: &mut Buffer, area: Rect) {
    if area.width < 16 {
        return;
    }
    let mut y = area.y;
    let line = |buf: &mut Buffer, y: &mut u16, s: &str, style: Style| {
        if *y < area.bottom() {
            put_fit(buf, area.x, *y, area.width, s, style);
        }
        *y += 1;
    };
    line(buf, &mut y, "MARKS", fg(theme::DIM));
    if app.marks.is_empty() {
        line(buf, &mut y, "m then a letter, while reading", fg(theme::DIMMER));
    }
    let marks: Vec<(char, quran_tty_core::AyahRef)> = app.marks.iter().map(|(k, v)| (*k, *v)).collect();
    for (k, at) in marks.iter().take(8) {
        if y >= area.bottom() {
            break;
        }
        app.hits.push((Rect::new(area.x, y, area.width, 1), Hit::Jump(*at)));
        let x = area.x + put(buf, area.x, y, 2, &k.to_string(), bold(theme::ACCENT));
        let x = x + 1 + put(buf, x + 1, y, 8, &at.to_string(), fg(theme::BRIGHT));
        put_fit(buf, x + 1, y, area.right().saturating_sub(x + 1), app.surah_name(at.surah), fg(theme::DIM));
        y += 1;
    }
    y += 1;
    line(buf, &mut y, "RECENT", fg(theme::DIM));
    let recent: Vec<quran_tty_core::AyahRef> = app.progress.recent.iter().copied().filter(|r| r.surah != app.cur.surah).take(5).collect();
    if recent.is_empty() {
        line(buf, &mut y, "surahs you visit show here", fg(theme::DIMMER));
    }
    for at in recent {
        if y >= area.bottom() {
            break;
        }
        app.hits.push((Rect::new(area.x, y, area.width, 1), Hit::Jump(at)));
        let x = area.x + put(buf, area.x, y, 8, &at.to_string(), fg(theme::BRIGHT));
        put_fit(buf, x + 1, y, area.right().saturating_sub(x + 1), app.surah_name(at.surah), fg(theme::DIM));
        y += 1;
    }
    y += 1;
    line(buf, &mut y, "THIS SETUP", fg(theme::DIM));
    let pages = gfx_label(app);
    line(buf, &mut y, &format!("pages   {pages}"), fg(theme::SOFT));
    let reciter = app.listen.reciter.1.clone();
    line(buf, &mut y, &format!("audio   {reciter}"), fg(theme::SOFT));
    let translation = app.primary_info().map_or("none".to_string(), |t| t.name.clone());
    line(buf, &mut y, &format!("text    {translation}"), fg(theme::SOFT));
    let tafsir = app.tafsir.source.1.clone();
    line(buf, &mut y, &format!("tafsir  {tafsir}"), fg(theme::SOFT));
}
