//! A run of words wrapped right to left: the Arabic of the verse-by-verse view.

use std::sync::Arc;

use anyhow::{anyhow, Result};
use quran_tty_core::{Rect, Rendered, TextOptions, Word, WordBox, WordKind};

use crate::fonts::{FontSet, Run};
use crate::page::{no_font, BASELINE};
use crate::raster::{Canvas, MaskCache};
use crate::words;

/// Line pitch in ems. The mushaf page uses 1.64; a study view reads better
/// with a little more air.
const PITCH_EM: f32 = 1.72;
/// Side padding in ems: glyph ink overhangs its advance box a little.
const PAD_EM: f32 = 0.22;
/// Padding above the highest and below the lowest ink, in ems.
const PAD_Y_EM: f32 = 0.08;
/// Size of the fallback font relative to `font_px`, chosen so that its
/// letters are about as tall as the mushaf glyphs at the same `font_px`.
const FALLBACK_REL: f32 = 0.70;

struct Item {
    run: Arc<Run>,
    /// Pixels per font unit.
    scale: f32,
    width: f32,
}

pub(crate) fn render_text(
    fonts: &mut FontSet,
    masks: &mut MaskCache,
    words_in: &[Word],
    opts: &TextOptions,
) -> Result<Rendered> {
    fonts.begin();
    if opts.width == 0 {
        return Err(anyhow!("cannot wrap text to a width of 0"));
    }
    if !opts.font_px.is_finite() || opts.font_px <= 0.0 {
        return Err(anyhow!("font size must be positive, got {}", opts.font_px));
    }
    let em = opts.font_px;
    let width = opts.width as f32;
    let pad = (em * PAD_EM).ceil().min(width / 4.0);
    let measure = (width - 2.0 * pad).max(1.0);
    let pitch = (em * PITCH_EM).round().max(1.0);

    if words_in.is_empty() {
        let canvas = Canvas::new(opts.width, 1, opts.theme.paper)?;
        return Ok(Rendered { bitmap: canvas.into_bitmap(), words: Vec::new() });
    }

    let fallback_space = fonts.fallback().map_or(0.25, |font| font.space_advance() / font.units_per_em);
    let mut items = Vec::with_capacity(words_in.len());
    for word in words_in {
        let run = words::word_run(fonts, word).ok_or_else(|| no_font(fonts, word.page))?;
        let rel = if run.fallback { FALLBACK_REL } else { 1.0 };
        let mut scale = em * rel / run.units_per_em;
        // A single word wider than the whole measure is shrunk to fit.
        if run.advance * scale > measure {
            scale = measure / run.advance;
        }
        items.push(Item { width: run.advance * scale, run, scale });
    }
    let gap_after = |i: usize| -> f32 {
        match (items.get(i), items.get(i + 1)) {
            (Some(a), Some(b)) if a.run.fallback || b.run.fallback => fallback_space * FALLBACK_REL * em,
            _ => 0.0,
        }
    };

    // Greedy wrap: (first, end) index ranges, one per line.
    let mut lines: Vec<(usize, usize)> = Vec::new();
    let mut start = 0;
    let mut used = 0.0f32;
    for (i, item) in items.iter().enumerate() {
        let add = if i == start { item.width } else { gap_after(i - 1) + item.width };
        if i > start && used + add > measure + 0.01 {
            lines.push((start, i));
            start = i;
            used = item.width;
        } else {
            used += add;
        }
    }
    lines.push((start, items.len()));

    // Position everything with the first slot at y = 0, then grow the image
    // at the top and bottom by whatever the ink needs.
    struct Placed {
        index: usize,
        left: f32,
        right: f32,
        baseline: f32,
        slot_top: f32,
    }
    let mut placed = Vec::with_capacity(items.len());
    let (mut ink_top, mut ink_bottom) = (0.0f32, lines.len() as f32 * pitch);
    for (row, &(first, end)) in lines.iter().enumerate() {
        let slot_top = row as f32 * pitch;
        let baseline = (slot_top + BASELINE * pitch).round();
        let mut right = width - pad;
        for (i, item) in items.iter().enumerate().take(end).skip(first) {
            let left = right - item.width;
            if let Some(ink) = item.run.ink() {
                ink_top = ink_top.min(baseline - ink.y_max * item.scale);
                ink_bottom = ink_bottom.max(baseline - ink.y_min * item.scale);
            }
            placed.push(Placed { index: i, left, right, baseline, slot_top });
            right = left - gap_after(i);
        }
    }
    // A sliver of padding keeps the tallest marks off the very edge.
    let pad_y = (em * PAD_Y_EM).ceil();
    let shift = (-ink_top).max(0.0).ceil() + pad_y;
    let height = ((ink_bottom + shift).ceil() + pad_y).max(1.0) as u32;

    let mut canvas = Canvas::new(opts.width, height, opts.theme.paper)?;
    let mut boxes = Vec::with_capacity(placed.len());
    for p in &placed {
        let word = &words_in[p.index];
        let top = p.slot_top + shift;
        let clamp = |v: f32, max: u32| (v.round().max(0.0) as u32).min(max);
        let (x0, x1) = (clamp(p.left, opts.width), clamp(p.right, opts.width));
        let (y0, y1) = (clamp(top, height), clamp(top + pitch, height));
        boxes.push(WordBox {
            word_id: word.id,
            at: word.at,
            rect: Rect { x: x0, y: y0, w: x1.saturating_sub(x0), h: y1.saturating_sub(y0) },
        });
        if opts.highlight_word == Some(word.id) {
            let pad_x = (0.06 * pitch).min(pad);
            canvas.fill_round_rect(
                p.left - pad_x,
                top + 0.04 * pitch,
                p.right - p.left + 2.0 * pad_x,
                0.92 * pitch,
                0.2 * pitch,
                opts.theme.highlight,
            );
        }
    }
    for p in &placed {
        let (word, item) = (&words_in[p.index], &items[p.index]);
        let color = if word.kind == WordKind::AyahEnd { opts.theme.marker } else { opts.theme.ink };
        canvas.draw_run(masks, &item.run, (p.left, p.baseline + shift), (item.scale, item.scale), color);
    }
    Ok(Rendered { bitmap: canvas.into_bitmap(), words: boxes })
}
