//! Kitty graphics protocol backend, built on the `quran-tty-kitty` crate.
//!
//! This is an overlay backend: the draw loop keeps the image cells blank,
//! re-sends an image only when its content or rectangle changed, hides slots
//! that are no longer requested, and re-sends everything after the screen was
//! cleared (see `ImageLayer`). All this module does is turn `show` and `hide`
//! into escape codes.
//!
//! Each slot owns two image ids and alternates between them. A new picture
//! is uploaded under the idle id, placed, and only then is the old one
//! deleted, so the slot never blinks empty while a large image arrives.
//!
//! Whether the terminal supports the protocol is decided before this module
//! is reached (`probe` asks the terminal; `select` falls back to the
//! environment when it cannot ask).

use std::collections::BTreeSet;
use std::io::{self, Write};

use ratatui::layout::Rect;
use quran_tty_core::Bitmap;
use quran_tty_kitty::{Delete, ImageData, Placement};

use super::{GfxKind, Graphics, Paint, TermEnv, DEFAULT_CELL_PX};

pub struct Kitty {
    cell: (u16, u16),
    encoder: quran_tty_kitty::Kitty,
    /// Slots currently showing their second id.
    flipped: BTreeSet<u32>,
}

impl Kitty {
    /// Always available: `select` only asks for kitty when the user did, or
    /// when the terminal said or seems to say it implements the protocol.
    /// `real_cell` is the cell size in device pixels when the terminal
    /// reported one; without it the default is used and the terminal scales
    /// the picture to the cells.
    pub fn try_new(env: &TermEnv, real_cell: Option<(u16, u16)>) -> Option<Self> {
        let cell = real_cell.filter(|c| c.0 > 0 && c.1 > 0).unwrap_or(DEFAULT_CELL_PX);
        let encoder = quran_tty_kitty::Kitty { tmux_passthrough: env.tmux, ..quran_tty_kitty::Kitty::default() };
        Some(Self { cell, encoder, flipped: BTreeSet::new() })
    }

    /// The two image ids of a slot. Slots are small numbers (see `ui::slots`).
    pub fn image_ids(slot: u32) -> (u32, u32) {
        let first = 0x7471_0000 + slot * 2;
        (first, first + 1)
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

    fn show(
        &mut self,
        mut out: &mut dyn Write,
        slot: u32,
        area: Rect,
        z: i32,
        bitmap: &Bitmap,
        _backdrop: (u8, u8, u8),
    ) -> io::Result<()> {
        if area.width == 0 || area.height == 0 || bitmap.width == 0 || bitmap.height == 0 {
            return self.hide(out, slot);
        }
        let image = ImageData::rgba(bitmap.width, bitmap.height, &bitmap.data)?;
        let (a, b) = Self::image_ids(slot);
        let (old, new) = if self.flipped.contains(&slot) { (b, a) } else { (a, b) };
        // Upload under the idle id; nothing changes on screen yet.
        self.encoder.transmit(&mut out, new, &image)?;
        // Cursor positions are 1-based; the image hangs from the top-left of
        // the cell the cursor is in.
        write!(out, "\x1b[{};{}H", area.y + 1, area.x + 1)?;
        let placement = Placement::cells(area.width.into(), area.height.into()).keep_cursor().z_index(z);
        self.encoder.place(&mut out, new, &placement)?;
        // The new picture is up; drop the old one.
        self.encoder.delete(&mut out, Delete::Image { id: old, placement: None, free: true })?;
        if !self.flipped.remove(&slot) {
            self.flipped.insert(slot);
        }
        out.flush()
    }

    fn move_to(&mut self, mut out: &mut dyn Write, slot: u32, area: Rect, z: i32) -> io::Result<bool> {
        if area.width == 0 || area.height == 0 {
            return Ok(false);
        }
        // The id that holds the slot's current picture.
        let (a, b) = Self::image_ids(slot);
        let id = if self.flipped.contains(&slot) { b } else { a };
        // Take the picture off the screen but keep its data, then put it
        // down again in the new place. Both arrive in one write, so the
        // terminal draws only the result.
        self.encoder.delete(&mut out, Delete::Image { id, placement: None, free: false })?;
        write!(out, "\x1b[{};{}H", area.y + 1, area.x + 1)?;
        let placement = Placement::cells(area.width.into(), area.height.into()).keep_cursor().z_index(z);
        self.encoder.place(&mut out, id, &placement)?;
        out.flush()?;
        Ok(true)
    }

    fn hide(&mut self, mut out: &mut dyn Write, slot: u32) -> io::Result<()> {
        // Quiet mode means an id that shows nothing is silently ignored.
        let (a, b) = Self::image_ids(slot);
        for id in [a, b] {
            self.encoder.delete(&mut out, Delete::Image { id, placement: None, free: true })?;
        }
        self.flipped.remove(&slot);
        out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kitty() -> Kitty {
        Kitty::try_new(&TermEnv::default(), Some((10, 20))).unwrap()
    }

    /// The control part of every graphics escape code written, in order.
    fn controls(out: &[u8]) -> Vec<String> {
        String::from_utf8_lossy(out)
            .split("\x1b_G")
            .skip(1)
            .map(|c| c.split([';', '\x1b']).next().unwrap().to_string())
            .collect()
    }

    #[test]
    fn show_uploads_places_then_deletes_the_old_image() {
        let bitmap = Bitmap::new(40, 60);
        let mut k = kitty();
        let mut out = Vec::new();
        k.show(&mut out, 1, Rect::new(5, 2, 4, 3), 2, &bitmap, (0, 0, 0)).unwrap();
        let (a, b) = Kitty::image_ids(1);
        assert_eq!(
            controls(&out),
            vec![
                format!("a=t,i={b},f=32,s=40,v=60,o=z,q=2"),
                format!("a=p,i={b},c=4,r=3,z=2,C=1,q=2"),
                format!("a=d,d=I,i={a},q=2"),
            ]
        );
        // The cursor is moved to the area's top-left cell before placing.
        let text = String::from_utf8_lossy(&out);
        assert!(text.find("\x1b[3;6H").unwrap() < text.find("a=p").unwrap());

        // The next picture for the slot goes to the other id.
        let mut out = Vec::new();
        k.show(&mut out, 1, Rect::new(5, 2, 4, 3), 2, &bitmap, (0, 0, 0)).unwrap();
        let c = controls(&out);
        assert!(c[0].starts_with(&format!("a=t,i={a},")), "{c:?}");
        assert_eq!(c[2], format!("a=d,d=I,i={b},q=2"));
    }

    #[test]
    fn moving_replaces_the_placement_and_keeps_the_data() {
        let bitmap = Bitmap::new(40, 60);
        let mut k = kitty();
        let mut out = Vec::new();
        k.show(&mut out, 3, Rect::new(5, 2, 4, 3), 1, &bitmap, (0, 0, 0)).unwrap();
        let (a, b) = Kitty::image_ids(3);
        // The first picture of a slot lives under its second id.
        let mut out = Vec::new();
        assert!(k.move_to(&mut out, 3, Rect::new(5, 1, 4, 3), 1).unwrap());
        assert_eq!(controls(&out), vec![format!("a=d,d=i,i={b},q=2"), format!("a=p,i={b},c=4,r=3,z=1,C=1,q=2")]);
        let text = String::from_utf8_lossy(&out);
        assert!(text.find("a=d").unwrap() < text.find("\x1b[2;6H").unwrap());
        assert!(text.find("\x1b[2;6H").unwrap() < text.find("a=p").unwrap());
        // No pixels travel.
        assert!(out.len() < 100, "{} bytes", out.len());

        // After another picture the slot's data is under the first id.
        k.show(&mut Vec::new(), 3, Rect::new(5, 1, 4, 3), 1, &bitmap, (0, 0, 0)).unwrap();
        let mut out = Vec::new();
        k.move_to(&mut out, 3, Rect::new(5, 0, 4, 3), 1).unwrap();
        assert_eq!(controls(&out)[1], format!("a=p,i={a},c=4,r=3,z=1,C=1,q=2"));
    }

    #[test]
    fn hide_deletes_both_ids_and_frees_them() {
        let mut out = Vec::new();
        kitty().hide(&mut out, 1).unwrap();
        let (a, b) = Kitty::image_ids(1);
        assert_eq!(controls(&out), vec![format!("a=d,d=I,i={a},q=2"), format!("a=d,d=I,i={b},q=2")]);
    }

    #[test]
    fn tmux_gets_passthrough() {
        let env = TermEnv { tmux: true, ..TermEnv::default() };
        let mut out = Vec::new();
        Kitty::try_new(&env, None).unwrap().hide(&mut out, 1).unwrap();
        assert!(out.starts_with(b"\x1bPtmux;"));
    }
}
