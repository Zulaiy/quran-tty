//! Bitmap helpers the app needs on top of `quran_tty_core::Bitmap`: cropping a
//! viewport out of a page and padding an image to a whole number of cells.

use quran_tty_core::{Bitmap, Rgba};

/// Horizontal placement of a bitmap inside a wider canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

/// Copy the `w` x `h` window at (`x`, `y`). Parts of the window outside the
/// source are left transparent.
pub fn crop(src: &Bitmap, x: u32, y: u32, w: u32, h: u32) -> Bitmap {
    let mut out = Bitmap::new(w, h);
    if x >= src.width || y >= src.height {
        return out;
    }
    let copy_w = w.min(src.width - x) as usize;
    let copy_h = h.min(src.height - y) as usize;
    for row in 0..copy_h {
        let s = ((y as usize + row) * src.width as usize + x as usize) * 4;
        let d = row * w as usize * 4;
        out.data[d..d + copy_w * 4].copy_from_slice(&src.data[s..s + copy_w * 4]);
    }
    out
}

/// Place `src` on a `w` x `h` canvas filled with `fill`, aligned horizontally
/// as asked and vertically centred when `vcenter` (else at the top). A source
/// larger than the canvas is cut on the far side of the alignment.
pub fn fit(src: &Bitmap, w: u32, h: u32, align: HAlign, vcenter: bool, fill: Rgba) -> Bitmap {
    let mut out = Bitmap::new(w, h);
    if fill.3 != 0 {
        for px in out.data.chunks_exact_mut(4) {
            px.copy_from_slice(&[fill.0, fill.1, fill.2, fill.3]);
        }
    }
    let copy_w = w.min(src.width);
    let copy_h = h.min(src.height);
    // Which part of the source to keep when it is too wide.
    let sx = match align {
        HAlign::Left => 0,
        HAlign::Center => (src.width - copy_w) / 2,
        HAlign::Right => src.width - copy_w,
    };
    let dx = match align {
        HAlign::Left => 0,
        HAlign::Center => (w - copy_w) / 2,
        HAlign::Right => w - copy_w,
    };
    let dy = if vcenter { (h - copy_h) / 2 } else { 0 };
    for row in 0..copy_h as usize {
        let s = (row * src.width as usize + sx as usize) * 4;
        let d = ((dy as usize + row) * w as usize + dx as usize) * 4;
        let n = copy_w as usize * 4;
        if fill.3 == 0 {
            out.data[d..d + n].copy_from_slice(&src.data[s..s + n]);
        } else {
            // Blend the source over the fill so a transparent source keeps it.
            for i in 0..copy_w as usize {
                let sp = &src.data[s + i * 4..s + i * 4 + 4];
                let a = sp[3] as u32;
                let dp = &mut out.data[d + i * 4..d + i * 4 + 4];
                for c in 0..3 {
                    dp[c] = ((sp[c] as u32 * a + dp[c] as u32 * (255 - a) + 127) / 255) as u8;
                }
                dp[3] = (a + dp[3] as u32 * (255 - a) / 255).min(255) as u8;
            }
        }
    }
    out
}

/// Number of cells needed to hold `px` pixels.
pub fn cells_for(px: u32, cell: u16) -> u16 {
    px.div_ceil(cell.max(1) as u32).min(u16::MAX as u32) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, c: Rgba) -> Bitmap {
        let mut b = Bitmap::new(w, h);
        for px in b.data.chunks_exact_mut(4) {
            px.copy_from_slice(&[c.0, c.1, c.2, c.3]);
        }
        b
    }

    fn px(b: &Bitmap, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * b.width + x) * 4) as usize;
        [b.data[i], b.data[i + 1], b.data[i + 2], b.data[i + 3]]
    }

    #[test]
    fn crop_takes_the_window() {
        let mut src = solid(4, 4, Rgba::rgb(1, 1, 1));
        let i = ((2 * 4 + 3) * 4) as usize;
        src.data[i] = 99;
        let out = crop(&src, 2, 1, 2, 2);
        assert_eq!((out.width, out.height), (2, 2));
        assert_eq!(px(&out, 1, 1)[0], 99);
        // Window hanging off the edge: outside is transparent, no panic.
        let out = crop(&src, 3, 3, 4, 4);
        assert_eq!(px(&out, 0, 0)[3], 255);
        assert_eq!(px(&out, 1, 1)[3], 0);
        assert_eq!(crop(&src, 9, 9, 2, 2).data, vec![0; 16]);
    }

    #[test]
    fn fit_aligns_right_and_pads() {
        let src = solid(2, 1, Rgba::rgb(9, 9, 9));
        let out = fit(&src, 5, 2, HAlign::Right, false, Rgba::TRANSPARENT);
        assert_eq!((out.width, out.height), (5, 2));
        assert_eq!(px(&out, 2, 0)[3], 0);
        assert_eq!(px(&out, 3, 0), [9, 9, 9, 255]);
        assert_eq!(px(&out, 4, 1)[3], 0);
        let out = fit(&src, 4, 3, HAlign::Center, true, Rgba::rgb(1, 2, 3));
        assert_eq!(px(&out, 0, 0), [1, 2, 3, 255]);
        assert_eq!(px(&out, 1, 1), [9, 9, 9, 255]);
        // Too wide a source keeps its right-hand side when right-aligned.
        let mut wide = solid(4, 1, Rgba::rgb(0, 0, 0));
        wide.data[12] = 7;
        let out = fit(&wide, 2, 1, HAlign::Right, false, Rgba::TRANSPARENT);
        assert_eq!(px(&out, 1, 0)[0], 7);
    }

    #[test]
    fn cells_round_up() {
        assert_eq!(cells_for(0, 10), 0);
        assert_eq!(cells_for(1, 10), 1);
        assert_eq!(cells_for(20, 10), 2);
        assert_eq!(cells_for(21, 10), 3);
        assert_eq!(cells_for(5, 0), 5);
    }
}

/// Blend `color` over a rectangle of `bmp`, corners rounded by `radius`
/// pixels. Parts of the rectangle outside the bitmap are ignored.
pub fn tint_rect(bmp: &mut Bitmap, x: u32, y: u32, w: u32, h: u32, radius: u32, color: Rgba) {
    let Rgba(r, g, b, a) = color;
    if a == 0 || w == 0 || h == 0 {
        return;
    }
    let (x1, y1) = ((x + w).min(bmp.width), (y + h).min(bmp.height));
    let radius = radius.min(w / 2).min(h / 2) as i64;
    let src = [r as u32, g as u32, b as u32];
    let a = a as u32;
    for py in y.min(y1)..y1 {
        for px in x.min(x1)..x1 {
            // Distance into the corner squares decides what the rounding cuts.
            let dx = (radius - (px - x) as i64).max((px - x) as i64 - (w as i64 - 1 - radius)).max(0);
            let dy = (radius - (py - y) as i64).max((py - y) as i64 - (h as i64 - 1 - radius)).max(0);
            if dx * dx + dy * dy > radius * radius {
                continue;
            }
            let i = (py as usize * bmp.width as usize + px as usize) * 4;
            let p = &mut bmp.data[i..i + 4];
            let da = p[3] as u32;
            // Straight-alpha "over".
            let out_a = a + da * (255 - a) / 255;
            if out_a == 0 {
                continue;
            }
            for c in 0..3 {
                let num = src[c] * a * 255 + p[c] as u32 * da * (255 - a);
                p[c] = (num / (out_a * 255)).min(255) as u8;
            }
            p[3] = out_a.min(255) as u8;
        }
    }
}

#[cfg(test)]
mod tint_tests {
    use super::*;

    #[test]
    fn tint_blends_over_opaque_and_transparent_pixels() {
        let mut bmp = Bitmap::new(8, 8);
        for p in bmp.data.chunks_exact_mut(4).take(32) {
            p.copy_from_slice(&[200, 200, 200, 255]); // top half opaque grey
        }
        tint_rect(&mut bmp, 2, 2, 4, 4, 0, Rgba(0, 0, 0, 128));
        let at = |x: usize, y: usize| bmp.data[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4].to_vec();
        // Opaque grey darkened by half black.
        let p = at(3, 3);
        assert!((98..=101).contains(&p[0]) && p[3] == 255, "{p:?}");
        // Transparent pixels take the tint's own colour and alpha.
        assert_eq!(at(3, 5), vec![0, 0, 0, 128]);
        // Outside the rectangle nothing changes.
        assert_eq!(at(0, 0), vec![200, 200, 200, 255]);
        assert_eq!(at(7, 7), vec![0, 0, 0, 0]);
        // Reaching past the edge is harmless.
        tint_rect(&mut bmp, 6, 6, 50, 50, 3, Rgba(255, 0, 0, 255));
    }

    #[test]
    fn rounded_corners_are_cut() {
        let mut bmp = Bitmap::new(20, 20);
        tint_rect(&mut bmp, 0, 0, 20, 20, 6, Rgba(9, 9, 9, 255));
        let alpha = |x: usize, y: usize| bmp.data[(y * 20 + x) * 4 + 3];
        assert_eq!(alpha(0, 0), 0, "the very corner is outside the rounding");
        assert_eq!(alpha(10, 10), 255);
        assert_eq!(alpha(10, 0), 255, "edges between the corners are filled");
    }
}
