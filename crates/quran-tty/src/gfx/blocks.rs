//! Half-block fallback: every cell shows two stacked "pixels" using `▀`
//! with a foreground (upper half) and background (lower half) colour.
//! Works in any true-colour terminal; coarse, best at large sizes.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use quran_tty_core::Bitmap;

use super::{GfxKind, Graphics, Paint, DEFAULT_CELL_PX};
use crate::theme;

/// Source pixels per cell column. The renderer draws at this supersampled
/// size and `paint` averages it down, which reads far better than asking a
/// font rasteriser for one pixel per cell.
const SUPERSAMPLE_W: u16 = 8;

pub struct HalfBlocks {
    cell: (u16, u16),
}

impl HalfBlocks {
    /// `real_cell` is the terminal's cell size in device pixels if known; it
    /// is only used for its aspect ratio.
    pub fn new(real_cell: Option<(u16, u16)>) -> Self {
        let mut me = Self { cell: (SUPERSAMPLE_W, SUPERSAMPLE_W * 2) };
        me.set_cell_px(real_cell.unwrap_or(DEFAULT_CELL_PX));
        me
    }
}

impl Graphics for HalfBlocks {
    fn kind(&self) -> GfxKind {
        GfxKind::Blocks
    }

    fn paint_mode(&self) -> Paint {
        Paint::Cells
    }

    fn cell_px(&self) -> (u16, u16) {
        self.cell
    }

    fn set_cell_px(&mut self, real: (u16, u16)) {
        let (w, h) = (real.0.max(1) as u32, real.1.max(1) as u32);
        // Keep the real aspect ratio, with an even height so the two halves
        // of a cell cover the same number of source rows.
        let mut ch = (SUPERSAMPLE_W as u32 * h + w / 2) / w;
        ch = ch.clamp(SUPERSAMPLE_W as u32, SUPERSAMPLE_W as u32 * 4);
        ch += ch % 2;
        self.cell = (SUPERSAMPLE_W, ch as u16);
    }

    fn paint(&self, buf: &mut Buffer, area: Rect, bitmap: &Bitmap) {
        let area = area.intersection(buf.area);
        if area.is_empty() || bitmap.width == 0 || bitmap.height == 0 {
            return;
        }
        let cols = area.width as u32;
        let rows = area.height as u32 * 2;
        for cy in 0..area.height {
            for cx in 0..area.width {
                let Some(cell) = buf.cell_mut((area.x + cx, area.y + cy)) else { continue };
                let under = match cell.bg {
                    Color::Rgb(r, g, b) => (r, g, b),
                    _ => rgb_of(theme::BG),
                };
                let top = average(bitmap, cx as u32, cy as u32 * 2, cols, rows);
                let bottom = average(bitmap, cx as u32, cy as u32 * 2 + 1, cols, rows);
                if top.3 == 0 && bottom.3 == 0 {
                    // Fully transparent: leave whatever the UI drew there.
                    continue;
                }
                cell.set_symbol("▀");
                cell.fg = over(top, under);
                cell.bg = over(bottom, under);
            }
        }
    }
}

fn rgb_of(c: Color) -> (u8, u8, u8) {
    match c {
        Color::Rgb(r, g, b) => (r, g, b),
        _ => (0, 0, 0),
    }
}

fn over(px: (u32, u32, u32, u32), under: (u8, u8, u8)) -> Color {
    let a = px.3;
    let mix = |c: u32, u: u8| ((c * a + u as u32 * (255 - a) + 127) / 255) as u8;
    Color::Rgb(mix(px.0, under.0), mix(px.1, under.1), mix(px.2, under.2))
}

/// Average colour (straight alpha) of the source pixels that fall in target
/// pixel (`tx`, `ty`) of a `cols` x `rows` grid.
fn average(b: &Bitmap, tx: u32, ty: u32, cols: u32, rows: u32) -> (u32, u32, u32, u32) {
    let x0 = (tx as u64 * b.width as u64 / cols as u64) as u32;
    let x1 = (((tx + 1) as u64 * b.width as u64).div_ceil(cols as u64) as u32).clamp(x0 + 1, b.width.max(x0 + 1));
    let y0 = (ty as u64 * b.height as u64 / rows as u64) as u32;
    let y1 = (((ty + 1) as u64 * b.height as u64).div_ceil(rows as u64) as u32).clamp(y0 + 1, b.height.max(y0 + 1));
    let (mut r, mut g, mut bl, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
    for y in y0..y1.min(b.height) {
        let row = (y * b.width) as usize * 4;
        for x in x0..x1.min(b.width) {
            let p = &b.data[row + x as usize * 4..row + x as usize * 4 + 4];
            let pa = p[3] as u64;
            r += p[0] as u64 * pa;
            g += p[1] as u64 * pa;
            bl += p[2] as u64 * pa;
            a += pa;
            n += 1;
        }
    }
    if n == 0 || a == 0 {
        return (0, 0, 0, 0);
    }
    ((r / a) as u32, (g / a) as u32, (bl / a) as u32, (a / n) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quran_tty_core::Rgba;

    fn fill(b: &mut Bitmap, x0: u32, y0: u32, x1: u32, y1: u32, c: Rgba) {
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * b.width + x) * 4) as usize;
                b.data[i..i + 4].copy_from_slice(&[c.0, c.1, c.2, c.3]);
            }
        }
    }

    #[test]
    fn cell_keeps_aspect_and_even_height() {
        let g = HalfBlocks::new(Some((10, 22)));
        assert_eq!(g.cell_px(), (8, 18));
        let g = HalfBlocks::new(None);
        assert_eq!(g.cell_px(), (8, 16));
        let g = HalfBlocks::new(Some((0, 0)));
        assert_eq!(g.cell_px().1 % 2, 0);
    }

    #[test]
    fn paints_upper_and_lower_halves() {
        let g = HalfBlocks::new(None);
        let (cw, ch) = g.cell_px();
        let mut bmp = Bitmap::new(cw as u32 * 2, ch as u32);
        // Left cell: red over blue. Right cell: transparent.
        fill(&mut bmp, 0, 0, cw as u32, ch as u32 / 2, Rgba::rgb(255, 0, 0));
        fill(&mut bmp, 0, ch as u32 / 2, cw as u32, ch as u32, Rgba::rgb(0, 0, 255));
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
        g.paint(&mut buf, Rect::new(1, 1, 2, 1), &bmp);
        let c = &buf[(1, 1)];
        assert_eq!(c.symbol(), "▀");
        assert_eq!(c.fg, Color::Rgb(255, 0, 0));
        assert_eq!(c.bg, Color::Rgb(0, 0, 255));
        assert_eq!(buf[(2, 1)].symbol(), " ");
        assert_eq!(buf[(0, 0)].symbol(), " ");
    }

    #[test]
    fn blends_alpha_over_the_cell_background() {
        let g = HalfBlocks::new(None);
        let (cw, ch) = g.cell_px();
        let mut bmp = Bitmap::new(cw as u32, ch as u32);
        fill(&mut bmp, 0, 0, cw as u32, ch as u32, Rgba(255, 255, 255, 128));
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
        buf[(0, 0)].bg = Color::Rgb(0, 0, 0);
        g.paint(&mut buf, Rect::new(0, 0, 1, 1), &bmp);
        assert_eq!(buf[(0, 0)].fg, Color::Rgb(128, 128, 128));
    }

    #[test]
    fn survives_odd_sizes() {
        let g = HalfBlocks::new(None);
        let mut buf = Buffer::empty(Rect::new(0, 0, 5, 3));
        // Bitmap smaller than the cell grid, and an area partly off-screen.
        g.paint(&mut buf, Rect::new(3, 2, 10, 10), &Bitmap::new(3, 1));
        g.paint(&mut buf, Rect::new(0, 0, 5, 3), &Bitmap::new(0, 0));
        g.paint(&mut buf, Rect::new(9, 9, 2, 2), &Bitmap::new(4, 4));
    }
}
