//! Draws a test card at the cursor. Run it in a terminal that speaks the
//! kitty graphics protocol (kitty, WezTerm, Ghostty, Konsole):
//!
//!     cargo run -p quran-tty-kitty --example show
//!
//! You should see a 320x160 card: a red-to-blue gradient left to right, a
//! white one-pixel border, and a fully transparent square in the middle that
//! shows the terminal background.

use std::io::Write;
use quran_tty_kitty::{ImageData, Kitty, Placement};

fn main() -> std::io::Result<()> {
    let (w, h) = (320u32, 160u32);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let border = x == 0 || y == 0 || x == w - 1 || y == h - 1;
            let hole = (130..190).contains(&x) && (50..110).contains(&y);
            let t = (x * 255 / (w - 1)) as u8;
            let rgba = if border {
                [255, 255, 255, 255]
            } else if hole {
                [0, 0, 0, 0]
            } else {
                [255 - t, (y * 255 / (h - 1)) as u8 / 2, t, 255]
            };
            px.extend_from_slice(&rgba);
        }
    }
    let image = ImageData::rgba(w, h, &px)?;
    let mut out = std::io::stdout().lock();
    Kitty::default().transmit_and_place(&mut out, 1, &image, &Placement::natural())?;
    writeln!(out)?;
    out.flush()
}
