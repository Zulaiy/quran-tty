//! Sixel backend: for terminals that draw sixel images but not kitty
//! graphics, Windows Terminal (1.22 and later) above all.
//!
//! A sixel image is not a layer over the text, as a kitty image is: it is
//! painted into the cells it covers, and anything written to those cells
//! afterwards erases it there. So this backend works differently:
//!
//! * The cells under every image are marked `skip` in the ratatui buffer
//!   (`ui::draw` does that when [`Graphics::inline`] is true), so the
//!   frame never writes over a picture. When a picture goes away its cells
//!   are no longer skipped and ratatui repaints them, which removes it; `hide`
//!   therefore has nothing to send.
//! * Images cannot be stacked or see-through: the page comes as one picture
//!   (not paper and ink apart), and transparent pixels are mixed with the
//!   cell background before encoding.
//! * A picture that moved is drawn again; there is nothing to move.
//!
//! Windows Terminal draws every sixel image at 10 × 20 pixels a cell,
//! whatever the font, and stretches it smoothly to the real cell, which on
//! a high-resolution screen is two or three times larger. The stretch
//! softens the letters, so for Windows Terminal the picture is sharpened
//! (unsharp mask) before it is sent, to make up for it.
//!
//! Sixel has at most 256 colours per image, so the palette is chosen from
//! the image itself by median cut over its colours (to 5 bits a channel),
//! splitting the boxes that hold the most pixels first. A page is mostly
//! one paper colour and one ink, which thereby get entries of their own and
//! come out exact.

use std::io::{self, Write};

use ratatui::layout::Rect;
use quran_tty_core::Bitmap;

use super::{GfxKind, Graphics, Paint, DEFAULT_CELL_PX};

/// Colours in one image. Terminals offer at least 256 registers.
const MAX_COLOURS: usize = 256;

/// How strongly to sharpen for Windows Terminal's stretch: the edge
/// contrast added, as a share of the difference from a slight blur.
/// Stronger reads crisper but leaves dark fringes along the strokes.
pub const SHARPEN_WINDOWS_TERMINAL: f32 = 0.7;

pub struct Sixel {
    cell: (u16, u16),
    /// Unsharp-mask amount; 0 leaves pictures as they are.
    sharpen: f32,
    /// What `sharpen` is for this terminal unless changed.
    default_sharpen: f32,
}

impl Sixel {
    /// `real_cell` is the cell size in device pixels when the terminal
    /// reported one. Sixel pixels are drawn one to one, so a wrong size gives
    /// a picture that does not fill its cells, or overflows them.
    pub fn new(real_cell: Option<(u16, u16)>) -> Self {
        Self { cell: real_cell.filter(|c| c.0 > 0 && c.1 > 0).unwrap_or(DEFAULT_CELL_PX), sharpen: 0.0, default_sharpen: 0.0 }
    }

    /// Sharpen every picture by `amount` before it is sent (for a terminal
    /// that stretches sixel images).
    pub fn sharpened(mut self, amount: f32) -> Self {
        self.sharpen = amount.clamp(0.0, MAX_SHARPEN);
        self.default_sharpen = self.sharpen;
        self
    }
}

/// The most sharpening allowed.
pub const MAX_SHARPEN: f32 = 3.0;

impl Graphics for Sixel {
    fn kind(&self) -> GfxKind {
        GfxKind::Sixel
    }

    fn paint_mode(&self) -> Paint {
        Paint::Overlay
    }

    fn inline(&self) -> bool {
        true
    }

    fn cell_px(&self) -> (u16, u16) {
        self.cell
    }

    fn set_cell_px(&mut self, real: (u16, u16)) {
        self.cell = if real.0 > 0 && real.1 > 0 { real } else { DEFAULT_CELL_PX };
    }

    fn sharpness(&self) -> Option<f32> {
        Some(self.sharpen)
    }

    fn set_sharpness(&mut self, amount: Option<f32>) {
        self.sharpen = amount.map_or(self.default_sharpen, |a| a.clamp(0.0, MAX_SHARPEN));
    }

    fn show(
        &mut self,
        out: &mut dyn Write,
        _slot: u32,
        area: Rect,
        _z: i32,
        bitmap: &Bitmap,
        backdrop: (u8, u8, u8),
    ) -> io::Result<()> {
        if area.width == 0 || area.height == 0 || bitmap.width == 0 || bitmap.height == 0 {
            return Ok(());
        }
        let data = encode_sharpened(bitmap, backdrop, self.sharpen);
        // The image hangs from the cursor's cell (1-based positions).
        write!(out, "\x1b[{};{}H", area.y + 1, area.x + 1)?;
        out.write_all(&data)?;
        out.flush()
    }
}

/// A bitmap reduced to at most 256 colours: a palette and one index a pixel.
#[derive(Debug)]
pub struct Indexed {
    pub width: u32,
    pub height: u32,
    pub palette: Vec<(u8, u8, u8)>,
    pub pixels: Vec<u8>,
}

/// The bin of a colour: 5 bits a channel.
fn bin(r: u8, g: u8, b: u8) -> usize {
    ((r as usize >> 3) << 10) | ((g as usize >> 3) << 5) | (b as usize >> 3)
}

/// Mix straight-alpha RGBA over an opaque backdrop.
fn over(px: &[u8], backdrop: (u8, u8, u8)) -> (u8, u8, u8) {
    let a = px[3] as u32;
    let mix = |c: u8, d: u8| ((c as u32 * a + d as u32 * (255 - a) + 127) / 255) as u8;
    (mix(px[0], backdrop.0), mix(px[1], backdrop.1), mix(px[2], backdrop.2))
}

/// `bitmap` mixed over `backdrop`: one opaque colour a pixel.
fn flatten(bitmap: &Bitmap, backdrop: (u8, u8, u8)) -> Vec<(u8, u8, u8)> {
    let n = bitmap.width as usize * bitmap.height as usize;
    bitmap.data.chunks_exact(4).take(n).map(|px| over(px, backdrop)).collect()
}

/// Unsharp mask: push every pixel away from a slightly blurred copy of the
/// picture (binomial 5 × 5, about one pixel of blur) by `amount`.
pub fn sharpen(colours: &mut [(u8, u8, u8)], width: u32, height: u32, amount: f32) {
    let (w, h) = (width as usize, height as usize);
    if amount <= 0.0 || w == 0 || h == 0 || colours.len() < w * h {
        return;
    }
    const K: [u32; 5] = [1, 4, 6, 4, 1];
    let at = |i: isize, n: usize| i.clamp(0, n as isize - 1) as usize;
    // Rows, then columns; sums kept 16 times too large, then 256.
    let mut rows = vec![[0u32; 3]; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0u32; 3];
            for (k, wt) in K.iter().enumerate() {
                let c = colours[y * w + at(x as isize + k as isize - 2, w)];
                acc[0] += c.0 as u32 * wt;
                acc[1] += c.1 as u32 * wt;
                acc[2] += c.2 as u32 * wt;
            }
            rows[y * w + x] = acc;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0u32; 3];
            for (k, wt) in K.iter().enumerate() {
                let r = rows[at(y as isize + k as isize - 2, h) * w + x];
                acc[0] += r[0] * wt;
                acc[1] += r[1] * wt;
                acc[2] += r[2] * wt;
            }
            let c = &mut colours[y * w + x];
            let push = |v: u8, blur: u32| {
                let v = v as f32;
                (v + amount * (v - blur as f32 / 256.0)).round().clamp(0.0, 255.0) as u8
            };
            *c = (push(c.0, acc[0]), push(c.1, acc[1]), push(c.2, acc[2]));
        }
    }
}

/// Reduce `bitmap`, mixed over `backdrop`, to an indexed image.
pub fn quantize(bitmap: &Bitmap, backdrop: (u8, u8, u8)) -> Indexed {
    quantize_colours(flatten(bitmap, backdrop), bitmap.width, bitmap.height)
}

fn quantize_colours(colours: Vec<(u8, u8, u8)>, width: u32, height: u32) -> Indexed {
    let n = width as usize * height as usize;

    // How often each bin occurs, and the sum of its colours for the average.
    let mut count = vec![0u32; 1 << 15];
    let mut sum = vec![[0u64; 3]; 1 << 15];
    for &(r, g, b) in &colours {
        let i = bin(r, g, b);
        count[i] += 1;
        sum[i][0] += r as u64;
        sum[i][1] += g as u64;
        sum[i][2] += b as u64;
    }
    // Every colour present: its bin, how often, and its average.
    let mut bins: Vec<(usize, u64, [u8; 3])> = (0..count.len())
        .filter(|&i| count[i] > 0)
        .map(|i| {
            let c = count[i] as u64;
            let avg = |s: u64| ((s + c / 2) / c) as u8;
            (i, c, [avg(sum[i][0]), avg(sum[i][1]), avg(sum[i][2])])
        })
        .collect();

    // Median cut: boxes are runs of `bins`. Split the box with the most
    // pixels times its widest spread, along that channel, where half its
    // pixels lie on either side.
    let spread = |run: &[(usize, u64, [u8; 3])]| -> (u32, usize) {
        let mut best = (0, 0);
        for ch in 0..3 {
            let lo = run.iter().map(|b| b.2[ch]).min().unwrap_or(0);
            let hi = run.iter().map(|b| b.2[ch]).max().unwrap_or(0);
            if (hi - lo) as u32 > best.0 {
                best = ((hi - lo) as u32, ch);
            }
        }
        best
    };
    let mut boxes: Vec<(usize, usize)> = vec![(0, bins.len())];
    while boxes.len() < MAX_COLOURS {
        let pick = boxes
            .iter()
            .enumerate()
            .filter(|(_, &(a, b))| b - a > 1)
            .map(|(k, &(a, b))| {
                let pixels: u64 = bins[a..b].iter().map(|x| x.1).sum();
                (k, pixels * spread(&bins[a..b]).0 as u64)
            })
            .filter(|&(_, score)| score > 0)
            .max_by_key(|&(k, score)| (score, std::cmp::Reverse(k)));
        let Some((k, _)) = pick else { break };
        let (a, b) = boxes[k];
        let ch = spread(&bins[a..b]).1;
        bins[a..b].sort_unstable_by_key(|x| (x.2[ch], x.0));
        let total: u64 = bins[a..b].iter().map(|x| x.1).sum();
        let mut seen = 0;
        let mut cut = a + 1;
        for (j, x) in bins[a..b - 1].iter().enumerate() {
            seen += x.1;
            cut = a + j + 1;
            if seen * 2 >= total {
                break;
            }
        }
        boxes[k] = (a, cut);
        boxes.push((cut, b));
    }
    let palette: Vec<(u8, u8, u8)> = boxes
        .iter()
        .map(|&(a, b)| {
            let c: u64 = bins[a..b].iter().map(|x| x.1).sum::<u64>().max(1);
            let avg = |ch: usize| ((bins[a..b].iter().map(|x| x.2[ch] as u64 * x.1).sum::<u64>() + c / 2) / c) as u8;
            (avg(0), avg(1), avg(2))
        })
        .collect();

    // Each bin's nearest palette entry.
    let mut nearest = vec![0u8; 1 << 15];
    for &(i, _, [r, g, b]) in &bins {
        let dist = |p: &(u8, u8, u8)| {
            let d = |x: u8, y: u8| (x as i32 - y as i32).pow(2);
            // Green counts most, blue least, roughly as the eye sees.
            3 * d(p.0, r) + 4 * d(p.1, g) + 2 * d(p.2, b)
        };
        nearest[i] = palette.iter().enumerate().min_by_key(|(_, p)| dist(p)).map_or(0, |(k, _)| k as u8);
    }
    let pixels = colours.iter().take(n).map(|&(r, g, b)| nearest[bin(r, g, b)]).collect();
    Indexed { width, height, palette, pixels }
}

/// Append `count` repetitions of the sixel character `c`.
fn run(out: &mut Vec<u8>, c: u8, count: usize) {
    match count {
        0 => {}
        1..=3 => out.extend(std::iter::repeat_n(c, count)),
        _ => {
            out.extend_from_slice(format!("!{count}").as_bytes());
            out.push(c);
        }
    }
}

/// The complete sixel escape sequence for an indexed image.
pub fn encode_indexed(img: &Indexed) -> Vec<u8> {
    let (w, h) = (img.width as usize, img.height as usize);
    let mut out = Vec::with_capacity(w * h / 4 + 4096);
    // DCS: pixel aspect from the raster attributes, unset pixels left
    // alone (P2 = 1); then 1:1 pixels, width and height.
    out.extend_from_slice(format!("\x1bP0;1;0q\"1;1;{w};{h}").as_bytes());
    let pct = |v: u8| (v as u32 * 100 + 127) / 255;
    for (i, &(r, g, b)) in img.palette.iter().enumerate() {
        out.extend_from_slice(format!("#{i};2;{};{};{}", pct(r), pct(g), pct(b)).as_bytes());
    }

    let colours = img.palette.len().max(1);
    // Per band: for every colour, the six-bit column patterns.
    let mut bits = vec![0u8; colours * w];
    let mut used = vec![false; colours];
    for band in (0..h).step_by(6) {
        let rows = (h - band).min(6);
        for (r, row) in img.pixels[band * w..(band + rows) * w].chunks_exact(w).enumerate() {
            for (x, &c) in row.iter().enumerate() {
                bits[c as usize * w + x] |= 1 << r;
                used[c as usize] = true;
            }
        }
        let mut first = true;
        for c in 0..colours {
            if !used[c] {
                continue;
            }
            if !first {
                // Back to the start of the band for the next colour.
                out.push(b'$');
            }
            first = false;
            out.extend_from_slice(format!("#{c}").as_bytes());
            let line = &mut bits[c * w..(c + 1) * w];
            // Trailing empty columns need not be sent.
            let end = line.iter().rposition(|&b| b != 0).map_or(0, |p| p + 1);
            let mut x = 0;
            while x < end {
                let v = line[x];
                let mut n = 1;
                while x + n < end && line[x + n] == v {
                    n += 1;
                }
                run(&mut out, 0x3f + v, n);
                x += n;
            }
            line.fill(0);
            used[c] = false;
        }
        if band + 6 < h {
            out.push(b'-');
        }
    }
    out.extend_from_slice(b"\x1b\\");
    out
}

/// `bitmap`, mixed over `backdrop`, as a sixel escape sequence.
pub fn encode(bitmap: &Bitmap, backdrop: (u8, u8, u8)) -> Vec<u8> {
    encode_sharpened(bitmap, backdrop, 0.0)
}

/// Like [`encode`], sharpened by `amount` first (see [`sharpen`]).
pub fn encode_sharpened(bitmap: &Bitmap, backdrop: (u8, u8, u8), amount: f32) -> Vec<u8> {
    let mut colours = flatten(bitmap, backdrop);
    sharpen(&mut colours, bitmap.width, bitmap.height, amount);
    encode_indexed(&quantize_colours(colours, bitmap.width, bitmap.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Width, height and pixels; an unset pixel is `None`.
    type Decoded = (usize, usize, Vec<Option<(u8, u8, u8)>>);

    /// A minimal sixel decoder: the picture as RGB, unset pixels `None`.
    fn decode(data: &[u8]) -> Decoded {
        let s = std::str::from_utf8(data).unwrap();
        let body = s.strip_prefix("\x1bP0;1;0q\"1;1;").unwrap().strip_suffix("\x1b\\").unwrap();
        let mut it = body.chars().peekable();
        let num = |it: &mut std::iter::Peekable<std::str::Chars>| {
            let mut v = 0usize;
            while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                v = v * 10 + c.to_digit(10).unwrap() as usize;
                it.next();
            }
            v
        };
        let w = num(&mut it);
        assert_eq!(it.next(), Some(';'));
        let h = num(&mut it);
        let mut px = vec![None; w * h];
        let mut regs = vec![(0u8, 0u8, 0u8); 256];
        let (mut x, mut y, mut cur) = (0usize, 0usize, 0usize);
        let from_pct = |p: usize| ((p * 255 + 50) / 100) as u8;
        while let Some(c) = it.next() {
            match c {
                '#' => {
                    cur = num(&mut it);
                    if it.peek() == Some(&';') {
                        it.next();
                        assert_eq!(num(&mut it), 2);
                        it.next();
                        let r = num(&mut it);
                        it.next();
                        let g = num(&mut it);
                        it.next();
                        let b = num(&mut it);
                        regs[cur] = (from_pct(r), from_pct(g), from_pct(b));
                    }
                }
                '$' => x = 0,
                '-' => {
                    x = 0;
                    y += 6;
                }
                '!' => {
                    let n = num(&mut it);
                    let v = it.next().unwrap() as u8 - 0x3f;
                    for _ in 0..n {
                        for r in 0..6 {
                            if v & (1 << r) != 0 && y + r < h {
                                px[(y + r) * w + x] = Some(regs[cur]);
                            }
                        }
                        x += 1;
                    }
                }
                c => {
                    let v = c as u8 - 0x3f;
                    for r in 0..6 {
                        if v & (1 << r) != 0 && y + r < h {
                            px[(y + r) * w + x] = Some(regs[cur]);
                        }
                    }
                    x += 1;
                }
            }
        }
        (w, h, px)
    }

    fn bitmap(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Bitmap {
        let mut b = Bitmap::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize * 4;
                b.data[i..i + 4].copy_from_slice(&f(x, y));
            }
        }
        b
    }

    fn close(a: (u8, u8, u8), b: (u8, u8, u8), tol: i32) -> bool {
        (a.0 as i32 - b.0 as i32).abs() <= tol && (a.1 as i32 - b.1 as i32).abs() <= tol && (a.2 as i32 - b.2 as i32).abs() <= tol
    }

    #[test]
    fn a_few_colours_come_back_as_they_were() {
        // Paper, ink and a highlight; 13 rows, so the last band is partial.
        let paper = [0xF4, 0xEC, 0xD8, 255];
        let ink = [0x2A, 0x22, 0x18, 255];
        let mark = [0xE0, 0x96, 0x2A, 255];
        let img = bitmap(37, 13, |x, y| if (x + y) % 5 == 0 { ink } else if y == 7 { mark } else { paper });
        let (w, h, px) = decode(&encode(&img, (0, 0, 0)));
        assert_eq!((w, h), (37, 13));
        for y in 0..13u32 {
            for x in 0..37u32 {
                let i = (y * 37 + x) as usize;
                let want = &img.data[i * 4..i * 4 + 3];
                let got = px[i].unwrap_or_else(|| panic!("pixel {x},{y} unset"));
                // Percentages lose a little.
                assert!(close(got, (want[0], want[1], want[2]), 2), "{x},{y}: {got:?} vs {want:?}");
            }
        }
    }

    #[test]
    fn transparent_pixels_take_the_backdrop() {
        let img = bitmap(4, 6, |x, _| if x < 2 { [0, 0, 0, 0] } else { [255, 255, 255, 128] });
        let q = quantize(&img, (200, 100, 0));
        let at = |x: usize| q.palette[q.pixels[x] as usize];
        assert_eq!(at(0), (200, 100, 0));
        assert!(close(at(3), (228, 178, 128), 1), "{:?}", at(3));
    }

    #[test]
    fn many_colours_are_cut_to_256_and_stay_close() {
        // A smooth gradient with far more than 256 colours.
        let img = bitmap(300, 30, |x, y| [(x * 255 / 299) as u8, (y * 255 / 29) as u8, 128, 255]);
        let q = quantize(&img, (0, 0, 0));
        assert!(q.palette.len() <= 256);
        let (_, _, px) = decode(&encode_indexed(&q));
        let mut worst = 0;
        for (i, p) in px.iter().enumerate() {
            let got = p.unwrap();
            let want = &img.data[i * 4..i * 4 + 3];
            let d = [got.0 as i32 - want[0] as i32, got.1 as i32 - want[1] as i32, got.2 as i32 - want[2] as i32];
            worst = worst.max(d.iter().map(|v| v.abs()).max().unwrap());
        }
        assert!(worst <= 24, "worst channel error {worst}");
    }

    #[test]
    fn sharpening_steepens_edges_and_leaves_flat_areas() {
        // A soft edge from paper to ink, as antialiasing leaves it.
        let ramp = [240u8, 240, 240, 200, 120, 40, 40, 40];
        let w = ramp.len() as u32;
        let img = bitmap(w, 5, |x, _| {
            let v = ramp[x as usize];
            [v, v, v, 255]
        });
        let mut c = flatten(&img, (0, 0, 0));
        sharpen(&mut c, w, 5, SHARPEN_WINDOWS_TERMINAL);
        let row: Vec<u8> = c[2 * w as usize..3 * w as usize].iter().map(|p| p.0).collect();
        // Far from the edge nothing changes; next to it, light gets lighter
        // and dark gets darker.
        assert_eq!((row[0], row[7]), (240, 40), "{row:?}");
        assert!(row[3] > 200 && row[5] < 40, "{row:?}");
        // Amount 0 is a no-op.
        let mut same = flatten(&img, (0, 0, 0));
        sharpen(&mut same, w, 5, 0.0);
        assert_eq!(same, flatten(&img, (0, 0, 0)));
    }

    #[test]
    fn runs_are_compressed() {
        let img = bitmap(500, 6, |_, _| [10, 20, 30, 255]);
        let data = encode(&img, (0, 0, 0));
        assert!(data.len() < 80, "{} bytes: {}", data.len(), String::from_utf8_lossy(&data));
        assert!(String::from_utf8_lossy(&data).contains("!500~"));
    }

    #[test]
    fn show_moves_to_the_area_first() {
        let mut s = Sixel::new(Some((10, 20)));
        let mut out = Vec::new();
        s.show(&mut out, 1, Rect::new(4, 2, 1, 1), 1, &bitmap(10, 20, |_, _| [1, 2, 3, 255]), (0, 0, 0)).unwrap();
        assert!(out.starts_with(b"\x1b[3;5H\x1bP"), "{:?}", String::from_utf8_lossy(&out[..12]));
        assert!(out.ends_with(b"\x1b\\"));
        // Hiding sends nothing: the frame repaints those cells.
        let mut out = Vec::new();
        s.hide(&mut out, 1).unwrap();
        assert!(out.is_empty());
    }
}
