//! Kitty graphics protocol backend, built on the `tq-kitty` crate.
//!
//! This is an overlay backend: the draw loop keeps the image cells blank,
//! re-sends an image only when its content or rectangle changed, hides slots
//! that are no longer requested, and re-sends everything after the screen was
//! cleared (see `ImageLayer`). All this module does is turn `show` and `hide`
//! into escape codes.
//!
//! Each slot owns one image id. Showing a slot again transmits new pixels
//! under the same id, which the protocol defines as replacing the old image
//! and its placement, so there is never more than one picture per slot.
//!
//! Support is judged from the environment (or taken on trust when the user
//! asks for kitty); the protocol's own support query is not run yet.

use std::io::{self, Write};

use ratatui::layout::Rect;
use tq_core::Bitmap;
use tq_kitty::{Delete, ImageData, Placement};

use super::{GfxKind, Graphics, Paint, TermEnv, DEFAULT_CELL_PX};

pub struct Kitty {
    cell: (u16, u16),
    encoder: tq_kitty::Kitty,
}

impl Kitty {
    /// Always available: `select` only asks for kitty when the user did, or
    /// when the environment names a terminal that implements the protocol.
    /// `real_cell` is the cell size in device pixels when the terminal
    /// reported one; without it the default is used and the terminal scales
    /// the picture to the cells.
    pub fn try_new(env: &TermEnv, real_cell: Option<(u16, u16)>) -> Option<Self> {
        let cell = real_cell.filter(|c| c.0 > 0 && c.1 > 0).unwrap_or(DEFAULT_CELL_PX);
        let encoder = tq_kitty::Kitty { tmux_passthrough: env.tmux, ..tq_kitty::Kitty::default() };
        Some(Self { cell, encoder })
    }

    /// Image id used for a slot. Slots are small numbers (see `ui::slots`).
    pub fn image_id(slot: u32) -> u32 {
        0x7471_0000 + slot
    }
}

impl Graphics for Kitty {
    fn kind(&self) -> GfxKind {
        GfxKind::Kitty
    }

    fn paint_mode(&self) -> Paint {
        Paint::Overlay
    }

    fn cell_px(&self) -> (u16, u16) {
        self.cell
    }

    fn set_cell_px(&mut self, real: (u16, u16)) {
        self.cell = if real.0 > 0 && real.1 > 0 { real } else { DEFAULT_CELL_PX };
    }

    fn show(&mut self, mut out: &mut dyn Write, slot: u32, area: Rect, bitmap: &Bitmap) -> io::Result<()> {
        if area.width == 0 || area.height == 0 || bitmap.width == 0 || bitmap.height == 0 {
            return self.hide(out, slot);
        }
        let image = ImageData::rgba(bitmap.width, bitmap.height, &bitmap.data)?;
        // Cursor positions are 1-based; the image hangs from the top-left of
        // the cell the cursor is in.
        write!(out, "\x1b[{};{}H", area.y + 1, area.x + 1)?;
        let placement = Placement::cells(area.width.into(), area.height.into()).keep_cursor();
        self.encoder.transmit_and_place(&mut out, Self::image_id(slot), &image, &placement)?;
        out.flush()
    }

    fn hide(&mut self, mut out: &mut dyn Write, slot: u32) -> io::Result<()> {
        // Quiet mode means a slot that shows nothing is silently ignored.
        self.encoder.delete(&mut out, Delete::Image { id: Self::image_id(slot), placement: None, free: true })?;
        out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kitty() -> Kitty {
        Kitty::try_new(&TermEnv::default(), Some((10, 20))).unwrap()
    }

    #[test]
    fn show_moves_the_cursor_then_sends_one_sized_image() {
        let bitmap = Bitmap::new(40, 60);
        let mut out = Vec::new();
        kitty().show(&mut out, 1, Rect::new(5, 2, 4, 3), &bitmap).unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(text.starts_with("\x1b[3;6H\x1b_Ga=T,i=1953562625,f=32,s=40,v=60,o=z,c=4,r=3,C=1,q=2"), "{text:?}");
        assert!(text.ends_with("\x1b\\"));
    }

    #[test]
    fn hide_deletes_the_slot_image_and_frees_it() {
        let mut out = Vec::new();
        kitty().hide(&mut out, 1).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "\x1b_Ga=d,d=I,i=1953562625,q=2\x1b\\");
    }

    #[test]
    fn tmux_gets_passthrough() {
        let env = TermEnv { tmux: true, ..TermEnv::default() };
        let mut out = Vec::new();
        Kitty::try_new(&env, None).unwrap().hide(&mut out, 1).unwrap();
        assert!(out.starts_with(b"\x1bPtmux;"));
    }
}
