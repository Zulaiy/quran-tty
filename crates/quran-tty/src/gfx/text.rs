//! Last resort: no pixels. The app draws the Unicode text of the page and
//! leaves shaping and right-to-left order to the terminal, which may get
//! joins and order wrong.

use super::{GfxKind, Graphics, Paint, DEFAULT_CELL_PX};

pub struct NoGraphics {
    cell: (u16, u16),
}

impl NoGraphics {
    pub fn new(real_cell: Option<(u16, u16)>) -> Self {
        Self { cell: real_cell.unwrap_or(DEFAULT_CELL_PX) }
    }
}

impl Graphics for NoGraphics {
    fn kind(&self) -> GfxKind {
        GfxKind::Text
    }

    fn paint_mode(&self) -> Paint {
        Paint::Text
    }

    /// Only used for layout proportions; nothing is rendered.
    fn cell_px(&self) -> (u16, u16) {
        self.cell
    }

    fn set_cell_px(&mut self, real: (u16, u16)) {
        if real.0 > 0 && real.1 > 0 {
            self.cell = real;
        }
    }
}
