//! Popups: the `:` jump palette, the `?` key map, the marks list and the
//! doctor report. Each draws itself over the dimmed screen and returns the
//! rectangle it covers.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

use super::chrome::{self, bold, fg, put, put_fit, put_right, put_segs};
use crate::app::{App, Catalogue, CatalogueStatus, HelpState, Overlay, Palette, Reciters, Section, TafsirSources};
use crate::doctor::Mark;
use crate::keymap::{self, KeyGroup};
use crate::text::{width, wrap};
use crate::theme;

pub fn draw(app: &mut App, buf: &mut Buffer, area: Rect) -> Rect {
    match &app.overlay {
        Overlay::None => Rect::default(),
        Overlay::Palette(p) => palette(buf, area, p),
        Overlay::Help(h) => help(buf, area, h, app.pages_ltr),
        Overlay::Marks { sel } => marks(app, buf, area, *sel),
        Overlay::Doctor => doctor(app, buf, area),
        Overlay::Catalogue(c) => catalogue(app, buf, area, c),
        Overlay::Reciters(r) => reciters(app, buf, area, r),
        Overlay::TafsirSources(s) => tafsir_sources(app, buf, area, s),
        Overlay::Settings(s) => {
            let s = s.clone();
            super::settings::draw(app, buf, area, &s)
        }
    }
}

// ---------------------------------------------------------------------------
// Choose a reciter
// ---------------------------------------------------------------------------

/// One row of a [`pick_list`]: its label, a dim note after it, and whether
/// it is the one in use.
struct Pick {
    label: String,
    note: String,
    current: bool,
}

/// A popup with a list to choose one thing from. `loaded` is `None` while
/// the list is being fetched.
#[allow(clippy::too_many_arguments)]
fn pick_list(
    buf: &mut Buffer,
    area: Rect,
    title: &str,
    what: &str,
    max_w: u16,
    loaded: &Option<std::result::Result<(), String>>,
    items: &[Pick],
    sel: usize,
) -> Rect {
    let w = area.width.saturating_sub(4).min(max_w);
    let h = area.height.saturating_sub(2).min(items.len().max(3) as u16 + 6);
    if w < 24 || h < 6 {
        let rect = Rect::new(area.x, area.bottom().saturating_sub(1), area.width, area.height.min(1));
        chrome::clear(buf, rect, Style::new().bg(theme::POP_BG));
        put_fit(buf, rect.x, rect.y, rect.width, &format!("{what}: the window is too small"), fg(theme::DIM));
        return rect;
    }
    let rect = Rect::new(area.x + (area.width - w) / 2, area.y + ((area.height - h) / 2).min(3), w, h);
    let inner = popup(buf, rect);
    put(buf, inner.x + 2, inner.y, inner.width.saturating_sub(4), title, bold(theme::ACCENT));
    chrome::hrule(buf, Rect::new(inner.x, inner.y + 1, inner.width, 1), theme::BORDER);
    let key = fg(theme::BRIGHT);
    let dim = fg(theme::DIM);
    let (rest, foot) = footer(buf, inner, 1);
    if foot.height > 0 {
        put_segs(
            buf,
            foot.x + 2,
            foot.y,
            inner.width.saturating_sub(4),
            &[("↑↓", key), (" move  ", dim), ("↵", key), (" choose  ", dim), ("esc", key), (" close", dim)],
        );
    }
    let list = Rect::new(rest.x, rest.y + 2, rest.width, rest.height.saturating_sub(2));
    match loaded {
        None => {
            put_fit(buf, list.x + 2, list.y, list.width.saturating_sub(4), &format!("Fetching the list of {what}…"), dim);
        }
        Some(Err(e)) => {
            for (i, l) in wrap(&format!("Could not fetch the list: {e}"), list.width.saturating_sub(4) as usize)
                .iter()
                .enumerate()
                .take(list.height as usize)
            {
                put_fit(buf, list.x + 2, list.y + i as u16, list.width - 4, l, fg(theme::ERROR));
            }
        }
        Some(Ok(())) => {
            let rows = list.height as usize;
            let first = sel.saturating_sub(rows.saturating_sub(1));
            for (n, item) in items.iter().enumerate().skip(first).take(rows) {
                let y = list.y + (n - first) as u16;
                let selected = n == sel;
                if selected {
                    chrome::fill(buf, Rect::new(list.x, y, list.width, 1), Style::new().bg(theme::POP_SEL));
                    chrome::fill(buf, Rect::new(list.x, y, 1, 1), Style::new().bg(theme::ACCENT));
                }
                let style = if selected { bold(theme::BRIGHT) } else { fg(theme::TEXT) };
                // The note on the right gives way to a long label.
                let tail = if item.current { "in use".to_string() } else { item.note.clone() };
                let room = list.width.saturating_sub(4);
                let label_w = width(&item.label) as u16;
                let tail_fits = !tail.is_empty() && label_w + width(&tail) as u16 + 2 <= room;
                let label_room = if tail_fits { room - width(&tail) as u16 - 2 } else { room };
                put_fit(buf, list.x + 2, y, label_room, &item.label, style);
                if tail_fits {
                    let tail_style = if item.current { fg(theme::TEAL) } else { dim };
                    put_right(buf, Rect::new(list.x, y, list.width - 2, 1), &tail, tail_style);
                }
            }
        }
    }
    rect
}

fn reciters(app: &App, buf: &mut Buffer, area: Rect, r: &Reciters) -> Rect {
    let items: Vec<Pick> = r
        .items
        .iter()
        .map(|i| Pick { label: i.label(), note: String::new(), current: i.id == app.listen.reciter.0 })
        .collect();
    pick_list(buf, area, "Reciter", "reciters", 64, &r.loaded, &items, r.sel)
}

// ---------------------------------------------------------------------------
// Choose a tafsir
// ---------------------------------------------------------------------------

fn tafsir_sources(app: &App, buf: &mut Buffer, area: Rect, s: &TafsirSources) -> Rect {
    let items: Vec<Pick> = s
        .items
        .iter()
        .map(|i| Pick { label: i.name.clone(), note: i.language.clone(), current: i.resource_id == app.tafsir.source.0 })
        .collect();
    pick_list(buf, area, "Tafsir", "tafsirs", 72, &s.loaded, &items, s.sel)
}

// ---------------------------------------------------------------------------
// Add a translation
// ---------------------------------------------------------------------------

fn catalogue(app: &App, buf: &mut Buffer, area: Rect, c: &Catalogue) -> Rect {
    let w = area.width.saturating_sub(4).min(92);
    let h = area.height.saturating_sub(2).min(26);
    if w < 30 || h < 7 {
        let rect = Rect::new(area.x, area.bottom().saturating_sub(1), area.width, area.height.min(1));
        chrome::clear(buf, rect, Style::new().bg(theme::POP_BG));
        put_fit(buf, rect.x, rect.y, rect.width, "add a translation: the window is too small", fg(theme::DIM));
        return rect;
    }
    let rect = Rect::new(area.x + (area.width - w) / 2, area.y + ((area.height - h) / 2).min(3), w, h);
    let inner = popup(buf, rect);
    let visible = c.visible();

    // Filter line.
    let x0 = inner.x + 2;
    let mut x = x0 + put(buf, x0, inner.y, 20, "add a translation ", bold(theme::ACCENT));
    x += put(buf, x, inner.y, inner.right().saturating_sub(x + 16), &c.filter, fg(theme::BRIGHT));
    cursor(buf, x, inner.y);
    let count = match &c.status {
        CatalogueStatus::Ready => format!("{} of {}", visible.len(), c.items.len()),
        _ => String::new(),
    };
    put_right(buf, Rect::new(inner.x, inner.y, inner.width - 2, 1), &count, fg(theme::DIM));
    chrome::hrule(buf, Rect::new(inner.x, inner.y + 1, inner.width, 1), theme::BORDER);

    let key = fg(theme::BRIGHT);
    let dim = fg(theme::DIM);
    let (rest, foot) = footer(buf, inner, 2);
    if foot.height > 0 {
        let fw = inner.width.saturating_sub(4);
        put_segs(
            buf,
            foot.x + 2,
            foot.y,
            fw,
            &[("type", key), (" to filter  ", dim), ("↑↓", key), (" move  ", dim), ("↵", key), (" add  ", dim), ("esc", key), (" close", dim)],
        );
        if foot.height >= 2 {
            put_fit(
                buf,
                foot.x + 2,
                foot.y + 1,
                fw,
                "Fetched from quran.com; each translation has its own terms.",
                dim,
            );
        }
    }

    let list = Rect::new(rest.x, rest.y + 2, rest.width, rest.height.saturating_sub(2));
    if list.height == 0 {
        return rect;
    }
    let note = |buf: &mut Buffer, text: &str, style: Style| {
        for (i, l) in wrap(text, list.width.saturating_sub(4) as usize).iter().enumerate().take(list.height as usize) {
            put_fit(buf, list.x + 2, list.y + i as u16, list.width - 4, l, style);
        }
    };
    match &c.status {
        CatalogueStatus::Loading => note(buf, "Fetching the list of translations…", dim),
        CatalogueStatus::Failed(e) => note(buf, &format!("Could not fetch the list: {e}"), fg(theme::ERROR)),
        CatalogueStatus::Installing(name) => note(buf, &format!("Fetching {name}…"), fg(theme::ACCENT)),
        CatalogueStatus::Ready if visible.is_empty() => note(buf, "Nothing matches. Try a language, such as \"english\".", dim),
        CatalogueStatus::Ready => {
            let rows = list.height as usize;
            let first = c.sel.saturating_sub(rows.saturating_sub(1));
            for (n, item) in visible.iter().enumerate().skip(first).take(rows) {
                let y = list.y + (n - first) as u16;
                let selected = n == c.sel;
                if selected {
                    chrome::fill(buf, Rect::new(list.x, y, list.width, 1), Style::new().bg(theme::POP_SEL));
                    chrome::fill(buf, Rect::new(list.x, y, 1, 1), Style::new().bg(theme::ACCENT));
                }
                let installed = app.translations.iter().any(|t| t.id == item.id());
                let mut x = list.x + 2;
                x += put_fit(buf, x, y, 13, &item.language, fg(theme::SOFT)).max(13) + 1;
                let tag = if installed { "installed" } else { "" };
                let tag_w = width(tag) as u16;
                let room = list.right().saturating_sub(x + tag_w + 3);
                let name_style = if selected { bold(theme::BRIGHT) } else { fg(theme::TEXT) };
                let used = put_fit(buf, x, y, room, &item.name, name_style);
                if item.author != item.name && room > used + 3 {
                    put_fit(buf, x + used + 2, y, room - used - 2, &item.author, dim);
                }
                if installed {
                    put_right(buf, Rect::new(list.x, y, list.width - 2, 1), tag, fg(theme::TEAL));
                }
            }
        }
    }
    rect
}

/// Clear a popup rectangle and draw its border. Returns the inside.
pub(super) fn popup(buf: &mut Buffer, rect: Rect) -> Rect {
    chrome::clear(buf, rect, Style::new().bg(theme::POP_BG).fg(theme::TEXT));
    chrome::frame(buf, rect, theme::POP_BORDER);
    chrome::inset(rect, 1, 1)
}

/// A one-cell block cursor.
fn cursor(buf: &mut Buffer, x: u16, y: u16) {
    put(buf, x, y, 1, " ", Style::new().bg(theme::BRIGHT));
}

/// A footer row inside a popup: darker background, a rule above.
pub(super) fn footer(buf: &mut Buffer, inner: Rect, rows: u16) -> (Rect, Rect) {
    let (rest, foot) = chrome::take_bottom(inner, rows + 1);
    if foot.height == 0 {
        return (rest, foot);
    }
    chrome::fill(buf, foot, Style::new().bg(theme::POP_FOOT));
    chrome::hrule(buf, Rect::new(foot.x, foot.y, foot.width, 1), theme::BORDER);
    (rest, Rect::new(foot.x, foot.y + 1, foot.width, foot.height - 1))
}

// ---------------------------------------------------------------------------
// Jump palette
// ---------------------------------------------------------------------------

enum Item {
    Header(Section),
    Row(usize),
    Blank,
}

fn palette(buf: &mut Buffer, area: Rect, p: &Palette) -> Rect {
    let w = area.width.saturating_sub(4).min(87);
    let h = area.height.saturating_sub(2).min(26);
    if w < 20 || h < 5 {
        // No room for a popup: one line with the input.
        let rect = Rect::new(area.x, area.bottom().saturating_sub(1), area.width, area.height.min(1));
        chrome::clear(buf, rect, Style::new().bg(theme::POP_BG));
        let x = rect.x + put(buf, rect.x, rect.y, 1, ":", bold(theme::ACCENT));
        put_fit(buf, x, rect.y, rect.width.saturating_sub(1), &p.input, fg(theme::BRIGHT));
        return rect;
    }
    let rect = Rect::new(area.x + (area.width - w) / 2, area.y + ((area.height - h) / 2).min(3), w, h);
    let inner = popup(buf, rect);

    // Input line.
    let count = match p.rows.len() {
        1 => "1 match".to_string(),
        n => format!("{n} matches"),
    };
    let x0 = inner.x + 2;
    let mut x = x0 + put(buf, x0, inner.y, 1, ":", bold(theme::ACCENT)) + 1;
    let count_w = width(&count) as u16;
    let input_w = inner.right().saturating_sub(x + count_w + 4);
    let mut shown = p.input.as_str();
    while width(shown) > input_w as usize {
        let mut it = shown.chars();
        it.next();
        shown = it.as_str();
    }
    x += put(buf, x, inner.y, input_w, shown, fg(theme::BRIGHT));
    cursor(buf, x, inner.y);
    put_right(buf, Rect::new(inner.x, inner.y, inner.width - 2, 1), &count, fg(theme::DIM));
    chrome::hrule(buf, Rect::new(inner.x, inner.y + 1, inner.width, 1), theme::BORDER);

    // Footer: what can be typed, and the keys. On a narrow popup the two
    // halves take a row each.
    let key = fg(theme::BRIGHT);
    let dim = fg(theme::DIM);
    let right = [("↑↓", key), (" move  ", dim), ("↵", key), (" open  ", dim), ("esc", key), (" close", dim)];
    let left = [
        ("2:255", key),
        (" ayah  ", dim),
        ("p 293", key),
        (" page  ", dim),
        ("j 15", key),
        (" juz  ", dim),
        ("/mercy", key),
        (" search text", dim),
    ];
    let (lw, rw) = (chrome::segs_width(&left), chrome::segs_width(&right));
    let fw = inner.width.saturating_sub(4);
    let one_row = fw >= lw + rw + 2;
    let (rest, foot) = footer(buf, inner, if one_row || h < 12 { 1 } else { 2 });
    if foot.height > 0 {
        let fx = foot.x + 2;
        if one_row {
            put_segs(buf, fx + fw - rw, foot.y, rw, &right);
            put_segs(buf, fx, foot.y, lw, &left);
        } else if foot.height >= 2 {
            put_segs(buf, fx, foot.y, fw, &left);
            put_segs(buf, fx, foot.y + 1, fw, &right);
        } else {
            put_segs(buf, fx, foot.y, fw, &right);
        }
    }

    // The list: section headers and rows, scrolled to keep the selection in view.
    let list = Rect::new(rest.x, rest.y + 2, rest.width, rest.height.saturating_sub(2));
    if list.height == 0 {
        return rect;
    }
    if p.rows.is_empty() {
        let text = p.error.clone().unwrap_or_else(|| "type a surah name, 2:255, p 293, j 15 or a command".to_string());
        let style = if p.error.is_some() { fg(theme::ERROR) } else { fg(theme::DIM) };
        put_fit(buf, list.x + 2, list.y + 1.min(list.height - 1), list.width.saturating_sub(4), &text, style);
        return rect;
    }
    let mut items: Vec<Item> = Vec::new();
    let mut sel_item = 0;
    let mut last: Option<Section> = None;
    for (i, row) in p.rows.iter().enumerate() {
        if last != Some(row.section) {
            if last.is_some() {
                items.push(Item::Blank);
            }
            items.push(Item::Header(row.section));
            last = Some(row.section);
        }
        if i == p.sel {
            sel_item = items.len();
        }
        items.push(Item::Row(i));
    }
    let visible = list.height as usize;
    let top = if items.len() <= visible {
        0
    } else if sel_item <= visible / 2 {
        // Near the start: keep the first header on screen.
        0
    } else {
        (sel_item - visible / 2).min(items.len() - visible)
    };
    for (n, item) in items.iter().enumerate().skip(top).take(visible) {
        let y = list.y + (n - top) as u16;
        match item {
            Item::Blank => {}
            Item::Header(section) => {
                put(buf, list.x + 2, y, list.width.saturating_sub(4), section.title(), fg(theme::DIM));
            }
            Item::Row(i) => {
                let row = &p.rows[*i];
                let selected = *i == p.sel;
                if selected {
                    chrome::fill(buf, Rect::new(list.x, y, list.width, 1), Style::new().bg(theme::POP_SEL));
                    put(buf, list.x, y, 1, "▌", fg(theme::ACCENT));
                }
                let (num_c, title_c) = if selected { (theme::ACCENT, theme::BRIGHT) } else { (theme::DIMMER, theme::TEXT) };
                let mut x = list.x + 2;
                if row.section == Section::Surahs {
                    put(buf, x, y, 4, &format!("{:>4}", row.number), fg(num_c));
                    x += 6;
                }
                let title_w = 16.min(list.right().saturating_sub(x + 2));
                put_fit(buf, x, y, title_w, &row.title, fg(title_c));
                x += title_w + 2;
                let meta_w = width(&row.meta) as u16;
                let room = list.right().saturating_sub(x + 2);
                if !row.meta.is_empty() && room > meta_w + 12 {
                    put_right(buf, Rect::new(list.x, y, list.width - 2, 1), &row.meta, fg(theme::DIM));
                    put_fit(buf, x, y, room - meta_w - 2, &row.detail, fg(theme::DIM));
                } else {
                    put_fit(buf, x, y, room, &row.detail, fg(theme::DIM));
                }
            }
        }
    }
    rect
}

// ---------------------------------------------------------------------------
// Help
// ---------------------------------------------------------------------------

/// One line of the key map grid.
enum HelpLine<'a> {
    Title(&'a str),
    Rule,
    /// An entry and the width of its group's key column.
    Key(&'a keymap::KeyHelp, u16),
    Blank,
}

fn column_lines<'a>(groups: &[&'a KeyGroup], filter: &str) -> Vec<HelpLine<'a>> {
    let mut out = Vec::new();
    for g in groups {
        let keys: Vec<&keymap::KeyHelp> = g.keys.iter().filter(|k| keymap::matches(k, filter)).collect();
        if keys.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(HelpLine::Blank);
        }
        out.push(HelpLine::Title(g.title));
        out.push(HelpLine::Rule);
        // Narrow layouts size the key column to the group's longest key.
        let key_w = g.keys.iter().map(|k| width(k.keys) as u16 + 2).max().unwrap_or(0).max(7);
        out.extend(keys.into_iter().map(|k| HelpLine::Key(k, key_w)));
    }
    out
}

fn help(buf: &mut Buffer, area: Rect, state: &HelpState, pages_ltr: bool) -> Rect {
    let w = area.width.saturating_sub(4).min(122);
    if w < 24 || area.height < 6 {
        let rect = Rect::new(area.x, area.y, area.width, area.height.min(1));
        chrome::clear(buf, rect, Style::new().bg(theme::POP_BG));
        put_fit(buf, rect.x, rect.y, rect.width, "? keys: the terminal is too small to list them", fg(theme::DIM));
        return rect;
    }
    // A column needs 13 cells of keys and 23 of description.
    let layout = if w >= 120 {
        keymap::COLUMNS_3
    } else if w >= 60 {
        keymap::COLUMNS_2
    } else {
        keymap::COLUMNS_1
    };
    let columns: Vec<Vec<HelpLine>> = layout.iter().map(|groups| column_lines(groups, &state.filter)).collect();
    let grid_h = columns.iter().map(Vec::len).max().unwrap_or(0).max(1) as u16;

    // The note about h and l. When it does not fit on one line it breaks
    // between its two sentences, so the command stays in one piece.
    let (why, how) = if pages_ltr {
        ("l turns the page forward because you chose :set pages ltr.", "A mushaf advances to the left: :set pages rtl")
    } else {
        ("h turns the page forward because a mushaf advances to the left.", "Prefer it the other way? :set pages ltr")
    };
    let note_w = w.saturating_sub(6).max(1) as usize;
    let note_lines = if width(why) + 1 + width(how) <= note_w {
        vec![format!("{why} {how}")]
    } else {
        let mut lines = wrap(why, note_w);
        lines.extend(wrap(how, note_w));
        lines
    };

    // border (2) + header (2) + blank + grid + blank + note (rule + lines)
    // + footer (rule + 1). The blank rows go first when height is short.
    let fixed = 2 + 2 + 1 + note_lines.len() as u16 + 2;
    let airy = fixed + grid_h + 2 <= area.height;
    let pad = u16::from(airy);
    let h = (fixed + grid_h + 2 * pad).min(area.height);
    let rect = Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h);
    let inner = popup(buf, rect);

    // Header.
    let x0 = inner.x + 2;
    let mut x = x0 + put(buf, x0, inner.y, 1, "?", bold(theme::ACCENT)) + 1;
    x += put(buf, x, inner.y, 5, "Keys", fg(theme::BRIGHT)) + 2;
    if state.filtering || !state.filter.is_empty() {
        x += put(buf, x, inner.y, 2, "/", bold(theme::ACCENT));
        x += put_fit(buf, x, inner.y, inner.right().saturating_sub(x + 3), &state.filter, fg(theme::BRIGHT));
        if state.filtering {
            cursor(buf, x, inner.y);
        }
    } else {
        put_fit(buf, x, inner.y, inner.right().saturating_sub(x + 2), "vim-style · the same keys mean the same thing on every screen", fg(theme::DIM));
    }
    chrome::hrule(buf, Rect::new(inner.x, inner.y + 1, inner.width, 1), theme::BORDER);

    // Footers, bottom up.
    let (rest, foot) = footer(buf, inner, 1);
    if foot.height > 0 {
        let key = fg(theme::BRIGHT);
        let dim = fg(theme::DIM);
        let fw = foot.width.saturating_sub(4);
        let used = put_segs(buf, foot.x + 2, foot.y, fw, &[("/", key), (" filter keys  ", dim), ("esc", key), (" close", dim)]);
        let legend = "dimmed keys are not in this build yet";
        if fw > used + width(legend) as u16 + 2 {
            put_right(buf, Rect::new(foot.x + 2, foot.y, fw, 1), legend, fg(theme::DIMMER));
        }
    }
    let (rest, note_area) = footer(buf, rest, note_lines.len() as u16);
    for (i, line) in note_lines.iter().enumerate().take(note_area.height as usize) {
        put(buf, note_area.x + 2, note_area.y + i as u16, note_area.width.saturating_sub(4), line, fg(theme::SOFT));
    }

    // The grid.
    let grid = Rect::new(rest.x + 2, rest.y + 2 + pad, rest.width.saturating_sub(4), rest.height.saturating_sub(2 + 2 * pad));
    if grid.height == 0 || grid.width < 10 {
        return rect;
    }
    if columns.iter().all(Vec::is_empty) {
        put_fit(buf, grid.x, grid.y, grid.width, &format!("no key matches \"{}\"", state.filter), fg(theme::DIM));
        return rect;
    }
    let overflow = grid_h.saturating_sub(grid.height);
    let scroll = state.scroll.min(overflow);
    let gap = 3u16;
    let n = columns.len() as u16;
    let col_w = (grid.width.saturating_sub(gap * (n - 1))) / n;
    for (c, lines) in columns.iter().enumerate() {
        let cx = grid.x + c as u16 * (col_w + gap);
        for (i, line) in lines.iter().enumerate().skip(scroll as usize).take(grid.height as usize) {
            let y = grid.y + (i as u16 - scroll);
            match line {
                HelpLine::Blank => {}
                HelpLine::Title(t) => {
                    put_fit(buf, cx, y, col_w, t, fg(theme::DIM));
                }
                HelpLine::Rule => chrome::hrule(buf, Rect::new(cx, y, col_w, 1), theme::BORDER),
                HelpLine::Key(k, group_key_w) => {
                    // The mockup's 13-cell key column when there is room.
                    let key_w = if col_w >= 36 { 13 } else { (*group_key_w).min(col_w) };
                    // Entries not in this build yet are listed but dimmed
                    // (the footer says what dimmed means).
                    let (key_style, does_style) =
                        if k.ready { (bold(theme::ACCENT), fg(theme::TEXT)) } else { (fg(theme::DIMMER), fg(theme::DIMMER)) };
                    put_fit(buf, cx, y, key_w, k.keys, key_style);
                    put_fit(buf, cx + key_w, y, col_w - key_w, k.does, does_style);
                }
            }
        }
    }
    if overflow > 0 {
        let more = if scroll < overflow { "↓ j/k scroll" } else { "↑ j/k scroll" };
        put_right(buf, Rect::new(grid.x, grid.bottom().saturating_sub(1), grid.width, 1), more, fg(theme::DIM));
    }
    rect
}

// ---------------------------------------------------------------------------
// Marks
// ---------------------------------------------------------------------------

fn marks(app: &App, buf: &mut Buffer, area: Rect, sel: usize) -> Rect {
    let n = app.marks.len() as u16;
    let w = area.width.saturating_sub(4).min(48);
    let h = (n + 6).min(area.height.saturating_sub(1));
    if w < 20 || h < 5 {
        return Rect::default();
    }
    let rect = Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h);
    let inner = popup(buf, rect);
    let x0 = inner.x + 2;
    let x = x0 + put(buf, x0, inner.y, 1, "'", bold(theme::ACCENT)) + 1;
    let x = x + put(buf, x, inner.y, 6, "Marks", fg(theme::BRIGHT)) + 2;
    put_fit(buf, x, inner.y, inner.right().saturating_sub(x + 2), "press a mark's letter", fg(theme::DIM));
    chrome::hrule(buf, Rect::new(inner.x, inner.y + 1, inner.width, 1), theme::BORDER);
    let (rest, foot) = footer(buf, inner, 1);
    if foot.height > 0 {
        let key = fg(theme::BRIGHT);
        let dim = fg(theme::DIM);
        put_segs(
            buf,
            foot.x + 2,
            foot.y,
            foot.width.saturating_sub(4),
            &[("↵", key), (" jump  ", dim), ("⌫", key), (" remove  ", dim), ("''", key), (" back  ", dim), ("esc", key), (" close", dim)],
        );
    }
    let list = Rect::new(rest.x, rest.y + 2, rest.width, rest.height.saturating_sub(2));
    let visible = list.height as usize;
    let sel = sel.min(app.marks.len().saturating_sub(1));
    let top = sel.saturating_sub(visible.saturating_sub(1));
    for (i, (letter, at)) in app.marks.iter().enumerate().skip(top).take(visible) {
        let y = list.y + (i - top) as u16;
        let selected = i == sel;
        if selected {
            chrome::fill(buf, Rect::new(list.x, y, list.width, 1), Style::new().bg(theme::POP_SEL));
            put(buf, list.x, y, 1, "▌", fg(theme::ACCENT));
        }
        put(buf, list.x + 2, y, 2, &letter.to_string(), bold(theme::ACCENT));
        put(buf, list.x + 6, y, 8, &at.to_string(), fg(if selected { theme::BRIGHT } else { theme::TEXT }));
        put_fit(buf, list.x + 15, y, list.right().saturating_sub(list.x + 17), app.surah_name(at.surah), fg(theme::DIM));
    }
    rect
}

// ---------------------------------------------------------------------------
// Doctor
// ---------------------------------------------------------------------------

fn doctor(app: &App, buf: &mut Buffer, area: Rect) -> Rect {
    let w = area.width.saturating_sub(4).min(96);
    let value_w = w.saturating_sub(26).max(1) as usize;
    let lines: u16 = app.doctor.iter().map(|c| wrap(&c.value, value_w).len() as u16).sum();
    let wanted = lines + 13;
    let h = wanted.min(area.height.saturating_sub(1));
    if w < 30 || h < 6 {
        return Rect::default();
    }
    let rect = Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h);
    let inner = popup(buf, rect);
    let x0 = inner.x + 2;
    let text_w = inner.width.saturating_sub(4);
    put_segs(
        buf,
        x0,
        inner.y,
        text_w,
        &[("qtty doctor", fg(theme::BRIGHT)), ("  ", Style::new()), (concat!("quran-tty ", env!("CARGO_PKG_VERSION"), " · what quran-tty found out about this terminal"), fg(theme::DIM))],
    );
    chrome::hrule(buf, Rect::new(inner.x, inner.y + 1, inner.width, 1), theme::BORDER);
    let (rest, foot) = footer(buf, inner, 1);
    if foot.height > 0 {
        put(buf, foot.x + 2, foot.y, foot.width.saturating_sub(4), "press any key to go back to the reader", fg(theme::DIM));
    }
    let mut y = rest.y + 3;
    let bottom = rest.bottom();
    if app.doctor.is_empty() && y < bottom {
        put_fit(buf, x0, y, text_w, "no report: run `qtty doctor` from the shell", fg(theme::DIM));
        y += 1;
    }
    for c in &app.doctor {
        if y >= bottom {
            return rect;
        }
        let (mark, color) = match c.mark {
            Mark::Ok => ("✓", theme::TEAL),
            Mark::No => ("–", theme::DIM),
            Mark::Warn => ("!", theme::ACCENT),
        };
        put(buf, x0, y, 2, mark, fg(color));
        put_fit(buf, x0 + 3, y, 16.min(text_w.saturating_sub(3)), &c.key, fg(theme::DIM));
        // Long values continue on the next line, under the value column.
        for line in wrap(&c.value, text_w.saturating_sub(20).max(1) as usize) {
            if y >= bottom {
                return rect;
            }
            put(buf, x0 + 20, y, text_w.saturating_sub(20), &line, fg(theme::BRIGHT));
            y += 1;
        }
    }
    y += 1;
    if y < bottom {
        put_segs(
            buf,
            x0,
            y,
            text_w,
            &[("renderer → ", fg(theme::DIM)), (app.gfx().name(), bold(theme::ACCENT)), ("   override: ", fg(theme::DIM)), ("qtty --gfx kitty|sixel|blocks|text", fg(theme::BRIGHT)), (" or ", fg(theme::DIM)), (":set gfx …", fg(theme::BRIGHT))],
        );
        y += 2;
    }
    let blurb = "Arabic is drawn by quran-tty, not by the terminal: each ayah or page is shaped with a mushaf font into a picture, so joins, diacritics and right-to-left order are always right.";
    for line in wrap(blurb, text_w.max(1) as usize) {
        if y >= bottom {
            break;
        }
        put(buf, x0, y, text_w, &line, fg(theme::DIM));
        y += 1;
    }
    rect
}
