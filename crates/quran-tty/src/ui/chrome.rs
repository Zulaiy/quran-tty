//! Drawing primitives and the chrome every screen shares: the key hint row
//! and the vim-style status bar. Everything here clips to the buffer, so
//! callers may pass rectangles that hang off the screen.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::text::{truncate, width};
use crate::theme;

pub type Seg<'a> = (&'a str, Style);

pub fn fg(c: Color) -> Style {
    Style::new().fg(c)
}

pub fn bold(c: Color) -> Style {
    Style::new().fg(c).add_modifier(Modifier::BOLD)
}

pub fn italic(c: Color) -> Style {
    Style::new().fg(c).add_modifier(Modifier::ITALIC)
}

/// Set the style of every cell of `area` (keeping symbols).
pub fn fill(buf: &mut Buffer, area: Rect, style: Style) {
    buf.set_style(area.intersection(buf.area), style);
}

/// Blank every cell of `area` and give it `style`.
pub fn clear(buf: &mut Buffer, area: Rect, style: Style) {
    let area = area.intersection(buf.area);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.reset();
                cell.set_style(style);
            }
        }
    }
}

/// Write `s` at (`x`, `y`), at most `max` cells wide, clipped to the buffer.
/// Returns the number of cells written.
pub fn put(buf: &mut Buffer, x: u16, y: u16, max: u16, s: &str, style: Style) -> u16 {
    let a = buf.area;
    if max == 0 || y < a.top() || y >= a.bottom() || x < a.left() || x >= a.right() {
        return 0;
    }
    let max = max.min(a.right() - x);
    let (end, _) = buf.set_stringn(x, y, s, max as usize, style);
    end.saturating_sub(x)
}

/// Like [`put`], but cuts with `…` when `s` does not fit.
pub fn put_fit(buf: &mut Buffer, x: u16, y: u16, max: u16, s: &str, style: Style) -> u16 {
    if width(s) <= max as usize {
        put(buf, x, y, max, s, style)
    } else {
        put(buf, x, y, max, &truncate(s, max as usize), style)
    }
}

/// Write styled segments one after another. Returns the cells written.
pub fn put_segs(buf: &mut Buffer, x: u16, y: u16, max: u16, segs: &[Seg]) -> u16 {
    let mut used = 0u16;
    for (s, style) in segs {
        if used >= max {
            break;
        }
        used += put(buf, x.saturating_add(used), y, max - used, s, *style);
    }
    used
}

pub fn segs_width(segs: &[Seg]) -> u16 {
    segs.iter().map(|(s, _)| width(s)).sum::<usize>().min(u16::MAX as usize) as u16
}

/// Write `s` so it ends at the right edge of `area` (first row).
pub fn put_right(buf: &mut Buffer, area: Rect, s: &str, style: Style) -> u16 {
    let w = (width(s) as u16).min(area.width);
    let shown = truncate(s, w as usize);
    put(buf, area.right().saturating_sub(w), area.y, w, &shown, style)
}

/// Write `s` centred in the first row of `area`.
pub fn put_center(buf: &mut Buffer, area: Rect, s: &str, style: Style) -> u16 {
    let shown = truncate(s, area.width as usize);
    let w = width(&shown) as u16;
    put(buf, area.x + (area.width - w) / 2, area.y, w, &shown, style)
}

pub fn hrule(buf: &mut Buffer, area: Rect, color: Color) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }
    for x in area.left()..area.right() {
        if let Some(cell) = buf.cell_mut((x, area.y)) {
            cell.set_symbol("─");
            cell.fg = color;
        }
    }
}

pub fn vrule(buf: &mut Buffer, area: Rect, color: Color) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }
    for y in area.top()..area.bottom() {
        if let Some(cell) = buf.cell_mut((area.x, y)) {
            cell.set_symbol("│");
            cell.fg = color;
        }
    }
}

/// A rounded box outline around `area`.
pub fn frame(buf: &mut Buffer, area: Rect, color: Color) {
    let area = area.intersection(buf.area);
    if area.width < 2 || area.height < 2 {
        return;
    }
    let (l, r, t, b) = (area.left(), area.right() - 1, area.top(), area.bottom() - 1);
    let mut set = |x: u16, y: u16, s: &str| {
        if let Some(cell) = buf.cell_mut((x, y)) {
            cell.set_symbol(s);
            cell.fg = color;
        }
    };
    for x in l + 1..r {
        set(x, t, "─");
        set(x, b, "─");
    }
    for y in t + 1..b {
        set(l, y, "│");
        set(r, y, "│");
    }
    set(l, t, "╭");
    set(r, t, "╮");
    set(l, b, "╰");
    set(r, b, "╯");
}

/// `area` shrunk by `dx` columns on each side and `dy` rows top and bottom.
pub fn inset(area: Rect, dx: u16, dy: u16) -> Rect {
    let dx = dx.min(area.width / 2);
    let dy = dy.min(area.height / 2);
    Rect::new(area.x + dx, area.y + dy, area.width - 2 * dx, area.height - 2 * dy)
}

/// The top `n` rows of `area` and the rest.
pub fn take_top(area: Rect, n: u16) -> (Rect, Rect) {
    let n = n.min(area.height);
    (Rect::new(area.x, area.y, area.width, n), Rect::new(area.x, area.y + n, area.width, area.height - n))
}

/// The rest of `area` and its bottom `n` rows.
pub fn take_bottom(area: Rect, n: u16) -> (Rect, Rect) {
    let n = n.min(area.height);
    (
        Rect::new(area.x, area.y, area.width, area.height - n),
        Rect::new(area.x, area.y + area.height - n, area.width, n),
    )
}

/// The left `n` columns of `area` and the rest.
pub fn take_left(area: Rect, n: u16) -> (Rect, Rect) {
    let n = n.min(area.width);
    (Rect::new(area.x, area.y, n, area.height), Rect::new(area.x + n, area.y, area.width - n, area.height))
}

/// The rest of `area` and its right `n` columns.
pub fn take_right(area: Rect, n: u16) -> (Rect, Rect) {
    let n = n.min(area.width);
    (
        Rect::new(area.x, area.y, area.width - n, area.height),
        Rect::new(area.x + area.width - n, area.y, n, area.height),
    )
}

/// The key hint row: `j/k ayah  h/l page … ? help`, keys bright, words dim.
///
/// Returns where each key landed, with the key's name, for the mouse: a
/// pair such as `j/k` gives each key its own place, and the description
/// counts as its first key.
pub fn hints(buf: &mut Buffer, area: Rect, left: &[(&str, &str)], right: Option<(&str, &str)>) -> Vec<(Rect, String)> {
    let mut spots = Vec::new();
    if area.height == 0 || area.width < 2 {
        return spots;
    }
    let mut spot = |x: u16, y: u16, key: &str, used: u16, w: u16| {
        let parts: Vec<&str> = if key.chars().count() > 1 && key.contains('/') { key.split('/').collect() } else { vec![key] };
        let mut px = x;
        for part in &parts {
            let pw = width(part) as u16;
            spots.push((Rect::new(px, y, pw, 1), part.to_string()));
            px += pw + 1;
        }
        spots.push((Rect::new(x + used, y, w - used, 1), parts[0].to_string()));
    };
    let inner = Rect::new(area.x + 1, area.y, area.width - 2, 1);
    let mut right_w = 0;
    if let Some((key, what)) = right {
        let w = (width(key) + 1 + width(what)) as u16;
        if w <= inner.width {
            let x = inner.right() - w;
            let used = put(buf, x, inner.y, w, key, fg(theme::BRIGHT));
            put(buf, x + used + 1, inner.y, w - used - 1, what, fg(theme::DIM));
            spot(x, inner.y, key, used, w);
            right_w = w + 2;
        }
    }
    let avail = inner.width.saturating_sub(right_w);
    let mut x = 0u16;
    for (key, what) in left {
        let w = (width(key) + 1 + width(what)) as u16;
        if x + w > avail {
            break;
        }
        let used = put(buf, inner.x + x, inner.y, w, key, fg(theme::BRIGHT));
        put(buf, inner.x + x + used + 1, inner.y, w - used - 1, what, fg(theme::DIM));
        spot(inner.x + x, inner.y, key, used, w);
        x += w + 2;
    }
    spots
}

/// A message in place of the hint row.
pub fn message(buf: &mut Buffer, area: Rect, text: &str, error: bool) {
    if area.height == 0 || area.width < 2 {
        return;
    }
    let style = if error { fg(theme::ERROR) } else { fg(theme::ACCENT) };
    put_fit(buf, area.x + 1, area.y, area.width - 2, text, style);
}

/// The status bar. `chip` is the mode; `pos` the position block; `info` and
/// `right` are dim and dropped first when space is short; `gfx` is the
/// renderer block at the far right.
pub struct Status<'a> {
    pub chip: &'a str,
    pub chip_bg: Color,
    pub pos: String,
    pub info: String,
    pub right: String,
    pub gfx: String,
}

pub fn status(buf: &mut Buffer, area: Rect, s: &Status) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let area = Rect::new(area.x, area.y, area.width, 1);
    clear(buf, area, Style::new().bg(theme::BG_DEEP).fg(theme::DIM));
    let block = |t: &str| format!(" {t} ");
    let chip = block(s.chip);
    let gfx = block(&s.gfx);
    let pos = block(&s.pos);
    let info = block(&s.info);
    let right = block(&s.right);
    let total = area.width as usize;
    let w = |t: &str| width(t);

    // Decide what fits, dropping the least important blocks first.
    let mut show_gfx = !s.gfx.is_empty();
    let mut show_info = !s.info.is_empty();
    let mut show_right = !s.right.is_empty();
    let need = |g: bool, i: bool, r: bool| {
        w(&chip) + w(&pos) + if g { w(&gfx) } else { 0 } + if i { w(&info) } else { 0 } + if r { w(&right) } else { 0 }
    };
    if need(show_gfx, show_info, show_right) > total {
        show_right = false;
    }
    if need(show_gfx, show_info, show_right) > total {
        show_info = false;
    }
    if need(show_gfx, show_info, show_right) > total {
        show_gfx = false;
    }

    let mut x = area.x;
    x += put(buf, x, area.y, area.width, &chip, Style::new().bg(s.chip_bg).fg(theme::BG).add_modifier(Modifier::BOLD));
    let mut right_edge = area.right();
    if show_gfx {
        let gw = w(&gfx) as u16;
        right_edge -= gw;
        put(buf, right_edge, area.y, gw, &gfx, Style::new().bg(theme::SEL_BG).fg(theme::TEAL));
    }
    if show_right {
        let rw = w(&right) as u16;
        right_edge -= rw;
        put(buf, right_edge, area.y, rw, &right, Style::new().bg(theme::BG_DEEP).fg(theme::DIM));
    }
    let avail = right_edge.saturating_sub(x);
    if !s.pos.is_empty() && avail > 0 {
        x += put_fit(buf, x, area.y, avail, &pos, Style::new().bg(theme::SEL_BG).fg(theme::BRIGHT));
    }
    if show_info {
        put(buf, x, area.y, right_edge.saturating_sub(x), &info, Style::new().bg(theme::BG_DEEP).fg(theme::DIM));
    }
}

/// Two-column facts grid: dim caps label over a value. Returns rows used.
pub fn facts(buf: &mut Buffer, area: Rect, items: &[(&str, String)]) -> u16 {
    let col_w = area.width / 2;
    let mut row = 0u16;
    for pair in items.chunks(2) {
        if row + 2 > area.height {
            break;
        }
        for (i, (label, value)) in pair.iter().enumerate() {
            let x = area.x + i as u16 * col_w;
            let w = if i == 0 { col_w.saturating_sub(1) } else { area.width - col_w };
            put_fit(buf, x, area.y + row, w, label, fg(theme::DIM));
            put_fit(buf, x, area.y + row + 1, w, value, fg(theme::TEXT));
        }
        row += 3;
    }
    row.saturating_sub(1).min(area.height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(buf: &Buffer, y: u16) -> String {
        (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_string()).collect()
    }

    #[test]
    fn put_clips_and_never_panics() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 6, 2));
        assert_eq!(put(&mut buf, 4, 0, 10, "hello", Style::new()), 2);
        assert_eq!(put(&mut buf, 6, 0, 10, "x", Style::new()), 0);
        assert_eq!(put(&mut buf, 0, 2, 10, "x", Style::new()), 0);
        assert_eq!(put(&mut buf, 0, 1, 0, "x", Style::new()), 0);
        assert_eq!(row(&buf, 0), "    he");
        put_right(&mut buf, Rect::new(0, 1, 6, 1), "abcdefghij", Style::new());
        put_center(&mut buf, Rect::new(0, 1, 0, 1), "abc", Style::new());
        hrule(&mut buf, Rect::new(0, 5, 9, 1), Color::Red);
        vrule(&mut buf, Rect::new(9, 0, 1, 9), Color::Red);
        frame(&mut buf, Rect::new(3, 0, 20, 20), Color::Red);
        clear(&mut buf, Rect::new(2, 1, 50, 50), Style::new());
    }

    #[test]
    fn status_drops_blocks_as_width_shrinks() {
        let s = Status {
            chip: "PAGE",
            chip_bg: theme::ACCENT,
            pos: "1 Al-Fātiḥah · 1:5 / 7".into(),
            info: "Juz 1 · Hizb 1 · Page 1".into(),
            right: "Madinah".into(),
            gfx: "gfx kitty ✓".into(),
        };
        let mut buf = Buffer::empty(Rect::new(0, 0, 90, 1));
        let area = buf.area;
        status(&mut buf, area, &s);
        let line = row(&buf, 0);
        assert!(line.starts_with(" PAGE  1 Al-Fātiḥah · 1:5 / 7  Juz 1 · Hizb 1 · Page 1 "), "{line:?}");
        assert!(line.ends_with(" Madinah  gfx kitty ✓ "), "{line:?}");

        let mut buf = Buffer::empty(Rect::new(0, 0, 50, 1));
        let area = buf.area;
        status(&mut buf, area, &s);
        let line = row(&buf, 0);
        assert!(line.contains("1:5 / 7") && line.contains("gfx kitty") && !line.contains("Juz"), "{line:?}");

        for w in 0..30 {
            let mut buf = Buffer::empty(Rect::new(0, 0, w, 1));
            let area = buf.area;
            status(&mut buf, area, &s);
        }
    }

    #[test]
    fn hints_keep_help_on_the_right() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 40, 1));
        let area = buf.area;
        hints(&mut buf, area, &[("j/k", "ayah"), ("h/l", "page"), ("/", "search"), (":", "jump"), ("v", "study")], Some(("?", "help")));
        let line = row(&buf, 0);
        assert!(line.starts_with(" j/k ayah  h/l page  / search"), "{line:?}");
        assert!(line.ends_with("? help "), "{line:?}");
        for w in 0..12 {
            let mut buf = Buffer::empty(Rect::new(0, 0, w, 1));
            let area = buf.area;
            hints(&mut buf, area, &[("j/k", "ayah")], Some(("?", "help")));
        }
    }

    #[test]
    fn splitting_saturates() {
        let a = Rect::new(2, 3, 4, 5);
        assert_eq!(take_top(a, 9).0.height, 5);
        assert_eq!(take_top(a, 9).1.height, 0);
        assert_eq!(take_right(a, 1).1, Rect::new(5, 3, 1, 5));
        assert_eq!(inset(a, 9, 9).width, 0);
        assert_eq!(take_bottom(a, 2).1, Rect::new(2, 6, 4, 2));
        assert_eq!(take_left(a, 3).0.width, 3);
    }
}
