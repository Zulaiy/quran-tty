//! The pixel side: a thin layer over tiny-skia that speaks `quran_tty_core` colours
//! and hands back a straight-alpha [`Bitmap`].
//!
//! Glyphs are not filled straight onto the page. Each one is rasterised once
//! into an 8-bit coverage mask (anti-aliased by tiny-skia) and the mask is
//! blended in the wanted colour. The masks are cached, so drawing the same
//! page again (the highlight moved, the theme changed) costs a few
//! milliseconds instead of a few tens.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{anyhow, Result};
use tiny_skia::{FillRule, Mask, Paint, PathBuilder, Pixmap, Transform};
use quran_tty_core::{Bitmap, Rgba};

use crate::fonts::{Glyph, Run};

/// Glyph positions are snapped to this fraction of a pixel, which is finer
/// than the eye resolves and lets a mask be reused wherever the glyph lands.
const SUBPIXEL: i64 = 4;
/// Memory the mask cache may hold before it is emptied. One page of masks at
/// a 1000-pixel width is about 2 MB.
const MASK_BUDGET: usize = 40 << 20;
/// A glyph larger than this many pixels is filled directly instead.
const MASK_MAX_PIXELS: u64 = 8 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct MaskKey {
    /// Address of the glyph; the cached entry keeps the glyph alive, so the
    /// address cannot be reused while the entry exists.
    glyph: usize,
    sx: u32,
    sy: u32,
    fx: u8,
    fy: u8,
}

struct GlyphMask {
    _glyph: Arc<Glyph>,
    /// Offset of the mask's top-left pixel from the glyph origin's pixel.
    dx: i32,
    dy: i32,
    width: u32,
    height: u32,
    coverage: Vec<u8>,
}

/// Rasterised glyphs, keyed by glyph, scale and sub-pixel phase.
#[derive(Default)]
pub(crate) struct MaskCache {
    masks: HashMap<MaskKey, Arc<GlyphMask>>,
    bytes: usize,
}

impl MaskCache {
    pub fn clear(&mut self) {
        self.masks.clear();
        self.bytes = 0;
    }

    fn get(&mut self, glyph: &Arc<Glyph>, sx: f32, sy: f32, fx: u8, fy: u8) -> Option<Arc<GlyphMask>> {
        let key = MaskKey { glyph: Arc::as_ptr(glyph) as usize, sx: sx.to_bits(), sy: sy.to_bits(), fx, fy };
        if let Some(mask) = self.masks.get(&key) {
            return Some(mask.clone());
        }
        let mask = Arc::new(rasterise(glyph, sx, sy, fx, fy)?);
        if self.bytes + mask.coverage.len() > MASK_BUDGET {
            self.clear();
        }
        self.bytes += mask.coverage.len();
        self.masks.insert(key, mask.clone());
        Some(mask)
    }
}

/// Coverage of one glyph at `sx`/`sy` pixels per font unit, with its origin
/// `fx`/`fy` sub-pixel steps into a pixel. `None` for blank glyphs and for
/// ones too large to be worth caching.
fn rasterise(glyph: &Arc<Glyph>, sx: f32, sy: f32, fx: u8, fy: u8) -> Option<GlyphMask> {
    let (path, bounds) = (glyph.path.as_ref()?, glyph.bounds?);
    let (ox, oy) = (f32::from(fx) / SUBPIXEL as f32, f32::from(fy) / SUBPIXEL as f32);
    // Font units have y up; the page has y down.
    let (x0, x1) = (bounds.x_min * sx + ox, bounds.x_max * sx + ox);
    let (y0, y1) = (oy - bounds.y_max * sy, oy - bounds.y_min * sy);
    let (dx, dy) = (x0.floor() as i32 - 1, y0.floor() as i32 - 1);
    let width = u32::try_from(x1.ceil() as i32 + 1 - dx).ok()?;
    let height = u32::try_from(y1.ceil() as i32 + 1 - dy).ok()?;
    if u64::from(width) * u64::from(height) > MASK_MAX_PIXELS {
        return None;
    }
    let mut mask = Mask::new(width, height)?;
    let transform = Transform::from_row(sx, 0.0, 0.0, -sy, ox - dx as f32, oy - dy as f32);
    mask.fill_path(path, FillRule::Winding, true, transform);
    Some(GlyphMask { _glyph: glyph.clone(), dx, dy, width, height, coverage: mask.take() })
}

/// Splits a coordinate into a whole pixel and a sub-pixel step.
fn snap(v: f32) -> (i32, u8) {
    let steps = (f64::from(v) * SUBPIXEL as f64).round() as i64;
    (steps.div_euclid(SUBPIXEL) as i32, steps.rem_euclid(SUBPIXEL) as u8)
}

/// `a * b / 255`, rounded.
fn mul255(a: u32, b: u32) -> u32 {
    (a * b + 127) / 255
}

/// Largest side accepted, in pixels. Far beyond any terminal; it only keeps a
/// nonsense request from allocating gigabytes.
const MAX_SIDE: u32 = 16_384;

pub(crate) struct Canvas {
    pixmap: Pixmap,
    /// True while every pixel is known to be fully opaque, in which case the
    /// premultiplied buffer already is straight alpha.
    opaque: bool,
}

fn paint(color: Rgba) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color.0, color.1, color.2, color.3);
    paint.anti_alias = true;
    paint
}

impl Canvas {
    pub fn new(width: u32, height: u32, paper: Rgba) -> Result<Self> {
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
            return Err(anyhow!("cannot render a {width}x{height} image"));
        }
        let mut pixmap =
            Pixmap::new(width, height).ok_or_else(|| anyhow!("cannot allocate a {width}x{height} image"))?;
        if paper.3 != 0 {
            pixmap.fill(tiny_skia::Color::from_rgba8(paper.0, paper.1, paper.2, paper.3));
        }
        Ok(Canvas { pixmap, opaque: paper.3 == 255 })
    }

    /// Fills `path` (already in pixel space, or mapped there by `transform`).
    pub fn fill_path(&mut self, path: &tiny_skia::Path, transform: Transform, color: Rgba) {
        if color.3 == 0 {
            return;
        }
        self.pixmap.fill_path(path, &paint(color), FillRule::Winding, transform, None);
    }

    /// Draws a run with its left end at `x` and its baseline at `baseline`.
    /// `sx`/`sy` are pixels per font unit; they differ only for the title
    /// band, which is fitted to its slot.
    pub fn draw_run(&mut self, masks: &mut MaskCache, run: &Run, at: (f32, f32), scale: (f32, f32), color: Rgba) {
        let ((x, baseline), (sx, sy)) = (at, scale);
        if color.3 == 0 {
            return;
        }
        for placed in &run.glyphs {
            let Some(path) = &placed.glyph.path else { continue };
            let (px, fx) = snap(x + placed.x * sx);
            let (py, fy) = snap(baseline - placed.y * sy);
            match masks.get(&placed.glyph, sx, sy, fx, fy) {
                Some(mask) => self.blend_mask(&mask, px + mask.dx, py + mask.dy, color),
                None => {
                    let transform = Transform::from_row(sx, 0.0, 0.0, -sy, x + placed.x * sx, baseline - placed.y * sy);
                    self.fill_path(path, transform, color);
                }
            }
        }
    }

    /// Source-over of `color` through a coverage mask whose top-left pixel
    /// lands on (`left`, `top`).
    fn blend_mask(&mut self, mask: &GlyphMask, left: i32, top: i32, color: Rgba) {
        let (width, height) = (self.pixmap.width() as i32, self.pixmap.height() as i32);
        let (x0, x1) = (left.max(0), (left + mask.width as i32).min(width));
        let (y0, y1) = (top.max(0), (top + mask.height as i32).min(height));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let (r, g, b, a) = (u32::from(color.0), u32::from(color.1), u32::from(color.2), u32::from(color.3));
        let stride = width as usize * 4;
        let data = self.pixmap.data_mut();
        for y in y0..y1 {
            let row = (y - top) as usize * mask.width as usize;
            let coverage = &mask.coverage[row + (x0 - left) as usize..row + (x1 - left) as usize];
            let start = y as usize * stride + x0 as usize * 4;
            let pixels = &mut data[start..start + coverage.len() * 4];
            for (px, &c) in pixels.chunks_exact_mut(4).zip(coverage) {
                if c == 0 {
                    continue;
                }
                // The buffer is premultiplied; so is the source once scaled
                // by its effective alpha.
                let alpha = mul255(a, u32::from(c));
                if alpha == 255 {
                    px.copy_from_slice(&[color.0, color.1, color.2, 255]);
                } else {
                    let keep = 255 - alpha;
                    px[0] = (mul255(r, alpha) + mul255(u32::from(px[0]), keep)).min(255) as u8;
                    px[1] = (mul255(g, alpha) + mul255(u32::from(px[1]), keep)).min(255) as u8;
                    px[2] = (mul255(b, alpha) + mul255(u32::from(px[2]), keep)).min(255) as u8;
                    px[3] = (alpha + mul255(u32::from(px[3]), keep)).min(255) as u8;
                }
            }
        }
    }

    /// A pixel-aligned rectangle with hard edges (rules of the frame).
    pub fn fill_rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: Rgba) {
        if x1 <= x0 || y1 <= y0 || color.3 == 0 {
            return;
        }
        if let Some(rect) = tiny_skia::Rect::from_ltrb(x0 as f32, y0 as f32, x1 as f32, y1 as f32) {
            let mut paint = paint(color);
            paint.anti_alias = false;
            self.pixmap.fill_rect(rect, &paint, Transform::identity(), None);
        }
    }

    /// A rectangle outline of the given thickness, drawn inside `x0..x1`.
    pub fn stroke_rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, thickness: i32, color: Rgba) {
        let t = thickness.max(1);
        self.fill_rect(x0, y0, x1, y0 + t, color);
        self.fill_rect(x0, y1 - t, x1, y1, color);
        self.fill_rect(x0, y0 + t, x0 + t, y1 - t, color);
        self.fill_rect(x1 - t, y0 + t, x1, y1 - t, color);
    }

    pub fn fill_round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Rgba) {
        self.fill_round_rects(&[RoundRect { x, y, w, h, radii: [radius; 4] }], color);
    }

    /// Fills the union of several rounded boxes in one go, so that boxes
    /// which touch or overlap blend as a single shape (a translucent colour
    /// is not applied twice where they meet).
    pub fn fill_round_rects(&mut self, rects: &[RoundRect], color: Rgba) {
        let mut pb = PathBuilder::new();
        for r in rects.iter().filter(|r| r.w > 0.0 && r.h > 0.0) {
            push_round_rect(&mut pb, r.x, r.y, r.w, r.h, r.radii);
        }
        if let Some(path) = pb.finish() {
            self.fill_path(&path, Transform::identity(), color);
        }
    }

    /// A rounded outline: the ring between the box and the box inset by `t`.
    pub fn stroke_round_rect(&mut self, outer: RoundRect, t: f32, color: Rgba) {
        let RoundRect { x, y, w, h, radii } = outer;
        if color.3 == 0 || w <= 2.0 * t || h <= 2.0 * t {
            return;
        }
        let mut pb = PathBuilder::new();
        push_round_rect(&mut pb, x, y, w, h, radii);
        push_round_rect(&mut pb, x + t, y + t, w - 2.0 * t, h - 2.0 * t, radii.map(|r| (r - t).max(0.0)));
        if let Some(path) = pb.finish() {
            self.pixmap.fill_path(&path, &paint(color), FillRule::EvenOdd, Transform::identity(), None);
        }
    }

    pub fn into_bitmap(self) -> Bitmap {
        let (width, height) = (self.pixmap.width(), self.pixmap.height());
        let mut data = self.pixmap.take();
        if !self.opaque {
            demultiply(&mut data);
        }
        Bitmap { width, height, data }
    }
}

/// Premultiplied RGBA to straight RGBA, in place. Most pixels of a page are
/// fully transparent or fully opaque and need no work.
fn demultiply(data: &mut [u8]) {
    for px in data.chunks_exact_mut(4) {
        let alpha = u32::from(px[3]);
        if alpha != 0 && alpha != 255 {
            for channel in &mut px[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
}

/// A box with a radius per corner: top-left, top-right, bottom-right,
/// bottom-left.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RoundRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radii: [f32; 4],
}

fn push_round_rect(pb: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32, radii: [f32; 4]) {
    let limit = (w / 2.0).min(h / 2.0);
    let [tl, tr, br, bl] = radii.map(|r| r.max(0.0).min(limit));
    // Distance of a cubic's control points that makes a quarter circle.
    const K: f32 = 0.552_284_8;
    let (l, t, r, b) = (x, y, x + w, y + h);
    pb.move_to(l + tl, t);
    pb.line_to(r - tr, t);
    if tr > 0.0 {
        pb.cubic_to(r - tr + K * tr, t, r, t + tr - K * tr, r, t + tr);
    }
    pb.line_to(r, b - br);
    if br > 0.0 {
        pb.cubic_to(r, b - br + K * br, r - br + K * br, b, r - br, b);
    }
    pb.line_to(l + bl, b);
    if bl > 0.0 {
        pb.cubic_to(l + bl - K * bl, b, l, b - bl + K * bl, l, b - bl);
    }
    pb.line_to(l, t + tl);
    if tl > 0.0 {
        pb.cubic_to(l, t + tl - K * tl, l + tl - K * tl, t, l + tl, t);
    }
    pb.close();
}
