//! A whole mushaf page: geometry, line setting and painting.
//!
//! The proportions come from the printed Madinah mushaf (1405H), measured on
//! page scans: fifteen equal line slots, a text block 8.56 slots wide, the
//! text measure 95% of that block (the title band is the only thing that uses
//! the full block width), and the baseline 67% of the way down each slot.
//!
//! A QPC V1 page font already carries the print's justification: the advance
//! widths of the words of a justified line add up to nearly the same total on
//! every line of the page (typically within 1%, at worst 4%). The total
//! differs from page to page, from 27,650 font units on page 3 to 30,950 on
//! page 189, because each page font has its own scale. So one glyph scale is
//! chosen per page, the one that makes its widest line exactly as wide as the
//! measure, and the little that is left on the other lines is spread between
//! their words. Stroke weight is therefore uniform within a page and varies
//! by a few percent between pages, as the fonts dictate.

use std::sync::Arc;

use anyhow::{anyhow, Result};
use quran_tty_core::{LineKind, Page, PageOptions, Rect, Rendered, Rgba, WordBox, WordKind};

use crate::fonts::{FontSet, Run};
use crate::raster::{Canvas, MaskCache, RoundRect};
use crate::words;

/// Line slots on a page of the Madani layout.
const SLOTS: u8 = 15;
/// The narrowest measure of any QPC V1 page font, in ems (about 27,500 units
/// of 2048; page 3). Pages without a justified line (1 and 2, all centred)
/// are scaled as if they had a line this wide, which gives their text the
/// size it has in print relative to page 3.
const NOMINAL_LINE_EM: f32 = 13.43;
/// Width of the block (and of the title band) in line slots.
const BLOCK_W_SLOTS: f32 = 8.56;
/// The text measure as a fraction of the block width.
const TEXT_MEASURE: f32 = 0.950;
/// Baseline position inside a slot, from its top.
pub(crate) const BASELINE: f32 = 0.67;
/// Padding between the block and the frame, in slots. The tallest marks of
/// line 1 rise a little above their slot, and the title band is a touch
/// taller than its slot.
const PAD_X: f32 = 0.10;
const PAD_TOP: f32 = 0.10;
const PAD_BOTTOM: f32 = 0.10;
/// When the image is taller than the page proportions, lines may spread by
/// this much before the block is simply centred.
const MAX_STRETCH: f32 = 1.10;
/// Pages that use at most this many slots (pages 1 and 2 use 8) have their
/// lines centred vertically, as in print.
const CENTRE_UP_TO: u8 = 10;
/// Height of the title band as a fraction of its slot, and how far below the
/// slot's middle its own middle sits (print: 1.04 and 0.008).
const BAND_FILL: f32 = 1.035;
const BAND_DROP: f32 = 0.008;
/// The one-glyph basmala of QCF_BSML is drawn so that 8 of its ems (16384
/// units) span this fraction of the block; that reproduces its printed size
/// (60% of the block wide).
const BASMALA_MEASURE: f32 = 0.966;
const BASMALA_EMS: f32 = 16_384.0;
/// Baseline of that basmala inside its slot, from the slot top. It hangs low,
/// close to the first line of the surah.
const BASMALA_BASELINE: f32 = 0.913;
/// Widest a surah name may be inside the band's cartouche, as a fraction of
/// the block width.
const CARTOUCHE: f32 = 0.42;
/// Largest size of the fallback font relative to the page-font em. Amiri
/// Quran is wider and much taller than the mushaf glyphs.
const FALLBACK_REL_MAX: f32 = 0.78;
/// Ideal image proportions (width / height) for a page with its frame.
pub const PAGE_ASPECT: f32 = 0.58;

enum Content {
    Words(Vec<Arc<Run>>),
    Title { band: Option<Arc<Run>>, name: Option<Arc<Run>> },
    Basmala(Option<Arc<Run>>),
}

struct Frame {
    /// Inside edge of the inner rule.
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    inner: i32,
    gap: i32,
    outer: i32,
}

struct Geometry {
    block_x: f32,
    block_w: f32,
    /// Top of line slot 1.
    first_slot_y: f32,
    pitch: f32,
    text_x: f32,
    text_w: f32,
    frame: Option<Frame>,
}

fn geometry(width: u32, height: u32, with_frame: bool, slots: u8, used: u8) -> Geometry {
    let (w, h) = (width as f32, height as f32);
    let short = w.min(h);
    let (outer, gap, inner) = if with_frame {
        let thick = (w / 300.0).round().max(1.0) as i32;
        (thick, thick, (w / 800.0).round().max(1.0) as i32)
    } else {
        (0, 0, 0)
    };
    let rules = (outer + gap + inner) as f32;
    let margin = if with_frame { (short * 0.012).round().max(2.0) } else { (short * 0.004).round().max(1.0) };
    let avail_w = (w - 2.0 * (margin + rules)).max(1.0);
    let avail_h = (h - 2.0 * (margin + rules)).max(1.0);

    let n = f32::from(slots);
    let by_width = avail_w / (BLOCK_W_SLOTS + 2.0 * PAD_X);
    let by_height = avail_h / (n + PAD_TOP + PAD_BOTTOM);
    // `unit` is the print's slot height for this block width; it sets every
    // horizontal measure. `pitch` is the slot height actually used.
    let (unit, pitch) =
        if by_height <= by_width { (by_height, by_height) } else { (by_width, by_height.min(by_width * MAX_STRETCH)) };

    let block_w = BLOCK_W_SLOTS * unit;
    let block_h = n * pitch;
    let block_x = (w - block_w) / 2.0;
    let block_y = (h - block_h - (PAD_TOP + PAD_BOTTOM) * unit) / 2.0 + PAD_TOP * unit;
    let text_w = block_w * TEXT_MEASURE;
    let text_x = block_x + (block_w - text_w) / 2.0;

    let frame = with_frame.then(|| Frame {
        x0: (block_x - PAD_X * unit).floor() as i32,
        y0: (block_y - PAD_TOP * unit).floor() as i32,
        x1: (block_x + block_w + PAD_X * unit).ceil() as i32,
        y1: (block_y + block_h + PAD_BOTTOM * unit).ceil() as i32,
        inner,
        gap,
        outer,
    });

    let centring = if used <= CENTRE_UP_TO { f32::from(slots - used.min(slots)) / 2.0 * pitch } else { 0.0 };
    Geometry { block_x, block_w, first_slot_y: block_y + centring, pitch, text_x, text_w, frame }
}

enum Op {
    Run { run: Arc<Run>, x: f32, baseline: f32, sx: f32, sy: f32, color: Rgba },
    /// Stand-in title band when the title font is missing: a ruled cartouche.
    RuledBand { x: f32, y: f32, w: f32, h: f32, color: Rgba },
}

/// Pixel box of everything the text ops would ink.
#[derive(Clone, Copy)]
struct Ink {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl Ink {
    const EMPTY: Ink = Ink { x0: f32::MAX, y0: f32::MAX, x1: f32::MIN, y1: f32::MIN };

    fn add_run(&mut self, run: &Run, x: f32, baseline: f32, sx: f32, sy: f32) {
        if let Some(b) = run.ink() {
            self.x0 = self.x0.min(x + b.x_min * sx);
            self.x1 = self.x1.max(x + b.x_max * sx);
            self.y0 = self.y0.min(baseline - b.y_max * sy);
            self.y1 = self.y1.max(baseline - b.y_min * sy);
        }
    }
}

struct Placement {
    ops: Vec<Op>,
    boxes: Vec<WordBox>,
    /// One entry per line the highlighted ayah touches.
    highlights: Vec<Lit>,
    /// Ink of the words and titles (the parts that scale with the em).
    ink: Ink,
}

/// The stretch of one line covered by the highlighted ayah.
#[derive(Clone, Copy)]
struct Lit {
    line: u8,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

fn px_rect(x0: f32, y0: f32, x1: f32, y1: f32, width: u32, height: u32) -> Rect {
    let clamp = |v: f32, max: u32| (v.round().max(0.0) as u32).min(max);
    let (x0, x1) = (clamp(x0, width), clamp(x1, width));
    let (y0, y1) = (clamp(y0, height), clamp(y1, height));
    Rect { x: x0, y: y0, w: x1.saturating_sub(x0), h: y1.saturating_sub(y0) }
}

struct Sizes {
    /// Pixels per em of the page fonts.
    em_px: f32,
    /// Fallback-font em as a fraction of the page-font em.
    fallback_rel: f32,
    /// Smallest gap between two words when either is in the fallback font,
    /// in fallback ems (the page fonts carry their spacing in the advances).
    fallback_space_em: f32,
}

impl Sizes {
    /// Pixels per font unit for a word run.
    fn scale(&self, run: &Run) -> f32 {
        let rel = if run.fallback { self.fallback_rel } else { 1.0 };
        self.em_px * rel / run.units_per_em
    }

    fn min_gap(&self, a: &Run, b: &Run) -> f32 {
        if a.fallback || b.fallback {
            self.fallback_space_em * self.fallback_rel * self.em_px
        } else {
            0.0
        }
    }
}

fn place(page: &Page, contents: &[Content], geo: &Geometry, sizes: &Sizes, opts: &PageOptions) -> Placement {
    let theme = &opts.theme;
    let mut out = Placement { ops: Vec::new(), boxes: Vec::new(), highlights: Vec::new(), ink: Ink::EMPTY };
    let centre = geo.block_x + geo.block_w / 2.0;

    for (line, content) in page.lines.iter().zip(contents) {
        let slot_top = geo.first_slot_y + f32::from(line.number.max(1) - 1) * geo.pitch;
        let slot_bottom = slot_top + geo.pitch;
        let slot_mid = slot_top + geo.pitch / 2.0;
        let baseline = (slot_top + BASELINE * geo.pitch).round();

        match content {
            Content::Words(runs) => {
                let n = runs.len();
                let widths: Vec<f32> = runs.iter().map(|r| r.advance * sizes.scale(r)).collect();
                let gaps: Vec<f32> = runs.windows(2).map(|w| sizes.min_gap(&w[0], &w[1])).collect();
                let natural: f32 = widths.iter().sum::<f32>() + gaps.iter().sum::<f32>();
                let (mut right, extra) = if line.centered || n < 2 {
                    let right = if line.centered { centre + natural / 2.0 } else { geo.text_x + geo.text_w };
                    (right, 0.0)
                } else {
                    (geo.text_x + geo.text_w, ((geo.text_w - natural) / (n - 1) as f32).max(0.0))
                };

                // Consecutive words of the highlighted ayah share one box.
                let mut lit: Option<(f32, f32)> = None;
                for (i, (word, run)) in line.words.iter().zip(runs).enumerate() {
                    let left = right - widths[i];
                    let scale = sizes.scale(run);
                    let color = if word.kind == WordKind::AyahEnd { theme.marker } else { theme.ink };
                    out.ink.add_run(run, left, baseline, scale, scale);
                    out.ops.push(Op::Run { run: run.clone(), x: left, baseline, sx: scale, sy: scale, color });
                    out.boxes.push(WordBox {
                        word_id: word.id,
                        at: word.at,
                        rect: px_rect(left, slot_top, right, slot_bottom, opts.width, opts.height),
                    });
                    if opts.highlight == Some(word.at) {
                        lit = Some(lit.map_or((left, right), |(_, r)| (left, r)));
                    } else if let Some((left, right)) = lit.take() {
                        out.highlights.push(Lit { line: line.number, left, right, top: slot_top, bottom: slot_bottom });
                    }
                    right = left - gaps.get(i).copied().unwrap_or(0.0) - extra;
                }
                if let Some((left, right)) = lit {
                    out.highlights.push(Lit { line: line.number, left, right, top: slot_top, bottom: slot_bottom });
                }
            }
            Content::Title { band, name } => {
                let band_h = BAND_FILL * geo.pitch;
                match band.as_ref().and_then(|run| run.ink().map(|ink| (run, ink))) {
                    Some((run, ink)) if ink.width() > 0.0 && ink.height() > 0.0 => {
                        // Full block width; squeezed a few percent vertically
                        // to fill exactly one slot, as the print does.
                        let sx = geo.block_w / ink.width();
                        let sy = sx.min(band_h / ink.height());
                        out.ops.push(Op::Run {
                            run: run.clone(),
                            x: geo.block_x - ink.x_min * sx,
                            baseline: slot_mid + BAND_DROP * geo.pitch + (ink.y_min + ink.y_max) / 2.0 * sy,
                            sx,
                            sy,
                            color: theme.marker,
                        });
                    }
                    _ => out.ops.push(Op::RuledBand {
                        x: geo.block_x,
                        y: slot_mid - band_h / 2.0,
                        w: geo.block_w,
                        h: band_h,
                        color: theme.marker,
                    }),
                }
                if let Some((run, ink)) = name.as_ref().and_then(|run| run.ink().map(|ink| (run, ink))) {
                    let mut scale = sizes.scale(run);
                    let limit = CARTOUCHE * geo.block_w;
                    if ink.width() * scale > limit {
                        scale = limit / ink.width();
                    }
                    if ink.height() * scale > 0.8 * band_h {
                        scale = 0.8 * band_h / ink.height();
                    }
                    let x = centre - (ink.x_min + ink.x_max) / 2.0 * scale;
                    let base = (slot_mid + (ink.y_min + ink.y_max) / 2.0 * scale).round();
                    out.ink.add_run(run, x, base, scale, scale);
                    out.ops.push(Op::Run { run: run.clone(), x, baseline: base, sx: scale, sy: scale, color: theme.ink });
                }
            }
            Content::Basmala(run) => {
                if let Some((run, ink)) = run.as_ref().and_then(|run| run.ink().map(|ink| (run, ink))) {
                    let mut scale = if run.fallback {
                        sizes.scale(run) * 1.1
                    } else {
                        geo.block_w * BASMALA_MEASURE / BASMALA_EMS
                    };
                    if ink.width() * scale > geo.text_w {
                        scale = geo.text_w / ink.width();
                    }
                    let x = centre - (ink.x_min + ink.x_max) / 2.0 * scale;
                    let base = if run.fallback {
                        baseline
                    } else {
                        (slot_top + BASMALA_BASELINE * geo.pitch).round()
                    };
                    out.ops.push(Op::Run { run: run.clone(), x, baseline: base, sx: scale, sy: scale, color: theme.ink });
                }
            }
        }
    }
    out
}

pub(crate) fn render_page(
    fonts: &mut FontSet,
    masks: &mut MaskCache,
    page: &Page,
    opts: &PageOptions,
) -> Result<Rendered> {
    fonts.begin();

    // 1. A run for every word and title piece.
    let mut contents = Vec::with_capacity(page.lines.len());
    for line in &page.lines {
        contents.push(match line.kind {
            LineKind::Ayahs => {
                let mut runs = Vec::with_capacity(line.words.len());
                for word in &line.words {
                    runs.push(words::word_run(fonts, word).ok_or_else(|| no_font(fonts, word.page))?);
                }
                Content::Words(runs)
            }
            LineKind::SurahName { surah } => {
                Content::Title { band: words::band_run(fonts), name: words::surah_name_run(fonts, surah) }
            }
            LineKind::Basmala => Content::Basmala(words::basmala_run(fonts)),
        });
    }

    // 2. One scale for the page. The measure, in ems, is the widest line of
    //    page-font words, and never less than the nominal line.
    let mut measure_em = NOMINAL_LINE_EM;
    for content in &contents {
        if let Content::Words(runs) = content {
            let line_em: f32 = runs.iter().filter(|r| !r.fallback).map(|r| r.advance_em()).sum();
            measure_em = measure_em.max(line_em);
        }
    }
    // The fallback font gets its own size, again one for the whole page: as
    // large as the widest line it appears on allows.
    let fallback_space_em = fonts.fallback().map_or(0.25, |font| font.space_advance() / font.units_per_em);
    let mut fallback_rel = FALLBACK_REL_MAX;
    for content in &contents {
        if let Content::Words(runs) = content {
            let fixed: f32 = runs.iter().filter(|r| !r.fallback).map(|r| r.advance_em()).sum();
            let gaps = runs.windows(2).filter(|w| w[0].fallback || w[1].fallback).count() as f32;
            let flexible: f32 =
                runs.iter().filter(|r| r.fallback).map(|r| r.advance_em()).sum::<f32>() + gaps * fallback_space_em;
            if flexible > 0.0 {
                fallback_rel = fallback_rel.min((measure_em - fixed).max(0.0) / flexible);
            }
        }
    }

    let slots = page.lines.iter().map(|l| l.number).max().unwrap_or(0).max(SLOTS);
    let used = page.lines.iter().map(|l| l.number).max().unwrap_or(slots);
    let geo = geometry(opts.width, opts.height, opts.frame, slots, used);
    let mut sizes = Sizes { em_px: geo.text_w / measure_em, fallback_rel, fallback_space_em };

    // 3. Place everything; if any ink would be cut off by the edge of the
    //    image, take the glyph size down a little and set the page again.
    //    With the QPC fonts this never triggers on any of the 604 pages (the
    //    paddings keep all ink inside the frame); it is the guarantee that an
    //    unusual font is shrunk rather than clipped.
    let (x0, y0, x1, y1) = (1.0, 1.0, opts.width as f32 - 1.0, opts.height as f32 - 1.0);
    let mut placement = place(page, &contents, &geo, &sizes, opts);
    for _ in 0..8 {
        let ink = placement.ink;
        if ink.x0 > ink.x1 || (ink.x0 >= x0 && ink.y0 >= y0 && ink.x1 <= x1 && ink.y1 <= y1) {
            break;
        }
        sizes.em_px *= 0.96;
        placement = place(page, &contents, &geo, &sizes, opts);
    }

    // 4. Paint: paper, frame, highlight, ink.
    let mut canvas = Canvas::new(opts.width, opts.height, opts.theme.paper)?;
    if let Some(f) = &geo.frame {
        let rule = opts.theme.marker;
        canvas.stroke_rect(f.x0 - f.inner, f.y0 - f.inner, f.x1 + f.inner, f.y1 + f.inner, f.inner, rule);
        let o = f.inner + f.gap + f.outer;
        canvas.stroke_rect(f.x0 - o, f.y0 - o, f.x1 + o, f.y1 + o, f.outer, rule);
    }
    canvas.fill_round_rects(&highlight_shape(&placement.highlights, &geo), opts.theme.highlight);
    for op in &placement.ops {
        match op {
            Op::Run { run, x, baseline, sx, sy, color } => {
                canvas.draw_run(masks, run, (*x, *baseline), (*sx, *sy), *color);
            }
            Op::RuledBand { x, y, w, h, color } => {
                // Thick outer rule, thin inner rule, like the frame.
                let t = (geo.pitch / 40.0).max(1.0);
                let outer = RoundRect { x: *x, y: *y, w: *w, h: *h, radii: [0.12 * h; 4] };
                let inner = RoundRect {
                    x: x + 3.6 * t,
                    y: y + 3.6 * t,
                    w: w - 7.2 * t,
                    h: h - 7.2 * t,
                    radii: [0.1 * h; 4],
                };
                canvas.stroke_round_rect(outer, 1.6 * t, *color);
                canvas.stroke_round_rect(inner, t, *color);
            }
        }
    }

    Ok(Rendered { bitmap: canvas.into_bitmap(), words: placement.boxes })
}

/// The highlight behind an ayah: one box per line it touches, joined into a
/// single shape. Where the ayah runs on to the next line the two boxes meet
/// on the slot boundary, and only the corners that stick out are rounded.
fn highlight_shape(lits: &[Lit], geo: &Geometry) -> Vec<RoundRect> {
    let pad_x = (0.06 * geo.pitch).min((geo.block_w - geo.text_w) / 2.0);
    let inset = 0.04 * geo.pitch;
    let radius = 0.2 * geo.pitch;
    let covers = |other: Option<&Lit>, x: f32| other.is_some_and(|o| o.left - 0.5 <= x && x <= o.right + 0.5);
    lits.iter()
        .map(|lit| {
            let above = lits.iter().find(|o| o.line + 1 == lit.line);
            let below = lits.iter().find(|o| o.line == lit.line + 1);
            let top = if above.is_some() { lit.top.round() } else { lit.top + inset };
            let bottom = if below.is_some() { lit.bottom.round() } else { lit.bottom - inset };
            let corner = |neighbour: Option<&Lit>, x: f32| if covers(neighbour, x) { 0.0 } else { radius };
            RoundRect {
                x: lit.left - pad_x,
                y: top,
                w: lit.right - lit.left + 2.0 * pad_x,
                h: bottom - top,
                radii: [
                    corner(above, lit.left),
                    corner(above, lit.right),
                    corner(below, lit.right),
                    corner(below, lit.left),
                ],
            }
        })
        .collect()
}

pub(crate) fn no_font(fonts: &FontSet, page: quran_tty_core::PageNo) -> anyhow::Error {
    let config = fonts.config();
    let fallback = config
        .fallback_font
        .as_ref()
        .map_or_else(|| "none configured".to_owned(), |p| p.display().to_string());
    anyhow!(
        "no font can draw page {page}: page font {} is missing or unusable, and so is the fallback font ({fallback})",
        config.page_font_path(page).display()
    )
}

/// Geometry facts the tests and the calibration example need.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageMetrics {
    /// Left edge and width of the block (the title band spans it).
    pub block_x: f32,
    pub block_w: f32,
    /// Left edge and width of the text measure justified lines fill.
    pub text_x: f32,
    pub text_w: f32,
    /// Top of line slot 1 and the height of a slot.
    pub first_slot_y: f32,
    pub pitch: f32,
    /// The area enclosed by the frame's inner rule, when a frame is drawn.
    /// All text stays inside it.
    pub inside_frame: Option<Rect>,
}

/// Where the block, the measure and the line slots fall for a given image
/// size. `lines_used` is the highest line number on the page (8 on pages 1
/// and 2, where the lines are centred vertically; 15 elsewhere).
pub fn page_metrics(width: u32, height: u32, frame: bool, lines_used: u8) -> PageMetrics {
    let g = geometry(width, height, frame, SLOTS.max(lines_used), lines_used);
    PageMetrics {
        block_x: g.block_x,
        block_w: g.block_w,
        text_x: g.text_x,
        text_w: g.text_w,
        first_slot_y: g.first_slot_y,
        pitch: g.pitch,
        inside_frame: g.frame.as_ref().map(|f| Rect {
            x: f.x0.max(0) as u32,
            y: f.y0.max(0) as u32,
            w: (f.x1 - f.x0).max(0) as u32,
            h: (f.y1 - f.y0).max(0) as u32,
        }),
    }
}
