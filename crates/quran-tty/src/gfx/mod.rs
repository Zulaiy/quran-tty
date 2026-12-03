//! The graphics seam: how a bitmap gets onto the screen.
//!
//! The app never talks to a terminal graphics protocol directly. During
//! `draw` it reserves a rectangle of cells, renders a bitmap of exactly
//! `cols * cell_w` by `rows * cell_h` pixels and passes it to the current
//! [`Graphics`] backend. There are three kinds of backend, told apart by
//! [`Graphics::paint_mode`]:
//!
//! * [`Paint::Cells`] (half-blocks): the backend writes characters and
//!   colours into the ratatui buffer, in `draw`, like any widget.
//! * [`Paint::Overlay`] (kitty): the terminal draws the image *over* the
//!   cells. `draw` leaves the cells blank and records an [`ImageRequest`];
//!   after `terminal.draw` returns, [`ImageLayer::flush`] sends only the
//!   requests whose content or rectangle changed and hides the slots that
//!   were not requested this frame.
//!   Sixel uses the same path, but its pictures are painted into the cells
//!   rather than over them (see [`Graphics::inline`] and `sixel`).
//! * [`Paint::Text`]: no pixels at all; the app draws the Unicode text.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::rc::Rc;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use quran_tty_core::Bitmap;

pub mod blocks;
pub mod kitty;
pub mod sixel;
pub mod text;

pub use blocks::HalfBlocks;
pub use text::NoGraphics;

/// Cell size assumed when the terminal does not report one.
pub const DEFAULT_CELL_PX: (u16, u16) = (10, 20);

/// Which backend, as named on the command line and in `:set gfx`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GfxKind {
    Kitty,
    Sixel,
    Blocks,
    Text,
}

impl GfxKind {
    pub fn name(self) -> &'static str {
        match self {
            GfxKind::Kitty => "kitty",
            GfxKind::Sixel => "sixel",
            GfxKind::Blocks => "blocks",
            GfxKind::Text => "text",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "kitty" => Some(GfxKind::Kitty),
            "sixel" | "sixels" => Some(GfxKind::Sixel),
            "blocks" | "block" | "half-blocks" | "halfblocks" => Some(GfxKind::Blocks),
            "text" | "none" => Some(GfxKind::Text),
            _ => None,
        }
    }
}

/// How a backend puts pixels on the screen. See the module docs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    /// Draws into the ratatui buffer during `draw` ([`Graphics::paint`]).
    Cells,
    /// Draws over blank cells after `draw` ([`Graphics::show`] / [`Graphics::hide`]).
    Overlay,
    /// Cannot show bitmaps; the app falls back to plain text.
    Text,
}

/// A way to show bitmaps in the terminal.
///
/// A backend implements `paint` (for [`Paint::Cells`]) or `show` and `hide`
/// (for [`Paint::Overlay`]); the other methods keep their default no-op
/// bodies. Bitmaps passed in are always exactly `area.width * cell_px().0`
/// by `area.height * cell_px().1` pixels, so a backend may either scale the
/// image to the cell rectangle or draw it at natural size.
pub trait Graphics {
    fn kind(&self) -> GfxKind;

    /// Short name for the status bar: "kitty", "sixel", "blocks", "text".
    fn name(&self) -> &'static str {
        self.kind().name()
    }

    fn paint_mode(&self) -> Paint;

    /// [`Paint::Overlay`]: whether pictures are painted *into* their cells
    /// (sixel) rather than floating above them (kitty). Then text written to
    /// those cells erases the picture, so the frame leaves them alone; and
    /// pictures cannot be stacked or see-through.
    fn inline(&self) -> bool {
        false
    }

    /// Size of one cell in the pixels this backend wants bitmaps in. For a
    /// real graphics protocol that is device pixels; half-blocks ask for a
    /// supersampled size and average it down.
    fn cell_px(&self) -> (u16, u16);

    /// The terminal's real cell size changed (startup, resize, font change).
    fn set_cell_px(&mut self, _real: (u16, u16)) {}

    /// How much pictures are sharpened before they are sent, for a backend
    /// that can (sixel); `None` for one that cannot.
    fn sharpness(&self) -> Option<f32> {
        None
    }

    /// Change [`Graphics::sharpness`]; `None` goes back to the backend's
    /// default for this terminal. Pictures already shown keep theirs until
    /// they are sent again.
    fn set_sharpness(&mut self, _amount: Option<f32>) {}

    /// [`Paint::Cells`]: draw `bitmap` into the cells of `area`.
    fn paint(&self, _buf: &mut Buffer, _area: Rect, _bitmap: &Bitmap) {}

    /// [`Paint::Overlay`]: show `bitmap` over `area` (cells), replacing
    /// whatever `slot` showed before. The cursor may be left anywhere.
    /// `z` is the stacking order: where images overlap, higher is on top.
    /// `backdrop` is the background of the cells, for a backend that cannot
    /// show transparent pixels.
    fn show(
        &mut self,
        _out: &mut dyn Write,
        _slot: u32,
        _area: Rect,
        _z: i32,
        _bitmap: &Bitmap,
        _backdrop: (u8, u8, u8),
    ) -> io::Result<()> {
        Ok(())
    }

    /// [`Paint::Overlay`]: move the picture `slot` already shows to `area`,
    /// which has the same size in cells, without sending its pixels again.
    /// Returns `false` when the backend cannot, and `show` is needed.
    fn move_to(&mut self, _out: &mut dyn Write, _slot: u32, _area: Rect, _z: i32) -> io::Result<bool> {
        Ok(false)
    }

    /// [`Paint::Overlay`]: remove a slot's image. Hiding a slot that shows
    /// nothing must be harmless.
    fn hide(&mut self, _out: &mut dyn Write, _slot: u32) -> io::Result<()> {
        Ok(())
    }
}

/// "Show this bitmap in this rectangle", recorded during `draw`.
#[derive(Clone, Debug)]
pub struct ImageRequest {
    /// Stable identity of the place on screen (page = 1, study rows = 100.., …).
    pub slot: u32,
    pub area: Rect,
    /// Identifies the pixels: equal keys mean an identical bitmap.
    pub key: u64,
    /// Stacking order where images overlap; higher is on top.
    pub z: i32,
    pub bitmap: Rc<Bitmap>,
    /// Background colour of the cells under the image.
    pub backdrop: (u8, u8, u8),
}

/// What a flush has to do, worked out without any I/O.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlushPlan {
    /// Slots to remove.
    pub hide: Vec<u32>,
    /// Indices into the request list to (re)send.
    pub show: Vec<usize>,
}

/// Remembers what each slot shows so only changes are sent to the terminal.
#[derive(Debug, Default)]
pub struct ImageLayer {
    shown: BTreeMap<u32, (u64, Rect)>,
    /// Number of images moved without being sent again.
    pub moved: u64,
    /// Slots that were on screen before the last `invalidate`. The terminal
    /// may or may not still show them, so they are hidden or re-sent.
    stale: BTreeSet<u32>,
    /// Number of images sent since start (for tests and the doctor).
    pub sent: u64,
}

impl ImageLayer {
    pub fn new() -> Self {
        Self::default()
    }

    /// The screen was cleared (resize, backend switch, `terminal.clear()`):
    /// forget what is shown so the next flush sends everything again.
    pub fn invalidate(&mut self) {
        let slots: Vec<u32> = self.shown.keys().copied().collect();
        self.stale.extend(slots);
        self.shown.clear();
    }

    pub fn is_shown(&self, slot: u32) -> bool {
        self.shown.contains_key(&slot)
    }

    pub fn plan(&self, requests: &[ImageRequest]) -> FlushPlan {
        let wanted: BTreeSet<u32> = requests.iter().map(|r| r.slot).collect();
        let hide = self
            .shown
            .keys()
            .chain(self.stale.iter())
            .copied()
            .filter(|s| !wanted.contains(s))
            .collect::<BTreeSet<u32>>()
            .into_iter()
            .collect();
        let show = requests
            .iter()
            .enumerate()
            .filter(|(_, r)| self.shown.get(&r.slot) != Some(&(r.key, r.area)))
            .map(|(i, _)| i)
            .collect();
        FlushPlan { hide, show }
    }

    /// Bring the terminal in line with `requests`. Call after `terminal.draw`.
    pub fn flush(
        &mut self,
        out: &mut dyn Write,
        gfx: &mut dyn Graphics,
        requests: &[ImageRequest],
    ) -> io::Result<FlushPlan> {
        let plan = self.plan(requests);
        if gfx.paint_mode() != Paint::Overlay {
            self.shown.clear();
            self.stale.clear();
            return Ok(FlushPlan::default());
        }
        for &slot in &plan.hide {
            gfx.hide(out, slot)?;
            self.shown.remove(&slot);
        }
        self.stale.clear();
        for &i in &plan.show {
            let r = &requests[i];
            // The same pixels somewhere else (a scroll): move, do not re-send.
            let same_pixels = self
                .shown
                .get(&r.slot)
                .is_some_and(|(key, at)| *key == r.key && (at.width, at.height) == (r.area.width, r.area.height));
            if same_pixels && gfx.move_to(out, r.slot, r.area, r.z)? {
                self.shown.insert(r.slot, (r.key, r.area));
                self.moved += 1;
                continue;
            }
            gfx.show(out, r.slot, r.area, r.z, &r.bitmap, r.backdrop)?;
            self.shown.insert(r.slot, (r.key, r.area));
            self.sent += 1;
        }
        if !plan.hide.is_empty() || !plan.show.is_empty() {
            out.flush()?;
        }
        Ok(plan)
    }

    /// Remove every image (before leaving the screen or switching backend).
    pub fn hide_all(&mut self, out: &mut dyn Write, gfx: &mut dyn Graphics) -> io::Result<()> {
        if gfx.paint_mode() == Paint::Overlay {
            let slots: BTreeSet<u32> =
                self.shown.keys().chain(self.stale.iter()).copied().collect();
            for slot in slots {
                gfx.hide(out, slot)?;
            }
            out.flush()?;
        }
        self.shown.clear();
        self.stale.clear();
        Ok(())
    }
}

/// What the environment says about the terminal. Collected once in `main`
/// (and built by hand in tests) so nothing below reads the environment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TermEnv {
    pub term: Option<String>,
    pub term_program: Option<String>,
    pub colorterm: Option<String>,
    pub kitty_window_id: bool,
    pub ghostty: bool,
    pub wezterm: bool,
    pub konsole: bool,
    pub windows_terminal: bool,
    pub tmux: bool,
    /// What the terminal itself said when asked whether it implements the
    /// kitty graphics protocol. `None`: not asked, or no usable answer.
    pub kitty_query: Option<bool>,
    /// The terminal's device attributes list sixel graphics.
    pub sixel_query: bool,
    /// `QURAN_TTY_SHARPEN`: how much to sharpen sixel pictures, in place of
    /// the default (some for Windows Terminal, none elsewhere).
    pub sharpen: Option<f32>,
}

impl TermEnv {
    pub fn from_env() -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let has = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
        Self {
            term: var("TERM"),
            term_program: var("TERM_PROGRAM"),
            colorterm: var("COLORTERM"),
            kitty_window_id: has("KITTY_WINDOW_ID"),
            ghostty: has("GHOSTTY_RESOURCES_DIR"),
            wezterm: has("WEZTERM_EXECUTABLE") || has("WEZTERM_PANE"),
            konsole: has("KONSOLE_VERSION"),
            windows_terminal: has("WT_SESSION"),
            tmux: has("TMUX"),
            kitty_query: None,
            sixel_query: false,
            sharpen: var("QURAN_TTY_SHARPEN").and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()),
        }
    }

    fn term_is(&self, needle: &str) -> bool {
        self.term.as_deref().is_some_and(|t| t.contains(needle))
    }

    fn program_is(&self, name: &str) -> bool {
        self.term_program.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(name))
    }

    /// Best guess at the terminal's name, with the evidence.
    pub fn terminal_name(&self) -> String {
        let name = if self.kitty_window_id || self.term_is("kitty") {
            "kitty"
        } else if self.ghostty || self.term_is("ghostty") || self.program_is("ghostty") {
            "Ghostty"
        } else if self.wezterm || self.program_is("WezTerm") {
            "WezTerm"
        } else if self.konsole {
            "Konsole"
        } else if self.windows_terminal {
            "Windows Terminal"
        } else if let Some(p) = &self.term_program {
            p.as_str()
        } else {
            "unknown"
        };
        match &self.term {
            Some(t) => format!("{name} (TERM={t})"),
            None => format!("{name} (TERM not set)"),
        }
    }

    /// Whether the terminal implements the kitty graphics protocol: its own
    /// answer when it was asked, otherwise a guess from the environment.
    pub fn speaks_kitty(&self) -> bool {
        self.kitty_query.unwrap_or_else(|| self.named_kitty_capable())
    }

    /// The environment names a terminal known to implement the kitty
    /// graphics protocol. This is a guess from variables, not a query.
    pub fn named_kitty_capable(&self) -> bool {
        self.kitty_window_id
            || self.term_is("kitty")
            || self.ghostty
            || self.term_is("ghostty")
            || self.program_is("ghostty")
            || self.wezterm
            || self.program_is("WezTerm")
            || self.konsole
    }

    pub fn truecolor(&self) -> bool {
        self.colorterm.as_deref().is_some_and(|c| c == "truecolor" || c == "24bit")
            || self.speaks_kitty()
            || self.windows_terminal
            || self.term_is("direct")
    }

    /// Any colour at all (half-blocks need it).
    pub fn colour(&self) -> bool {
        self.truecolor() || self.term_is("256color") || self.term_is("color") || cfg!(windows)
    }
}

/// How the backend in use was arrived at (shown by the doctor).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    /// What `--gfx` or `:set gfx` asked for, if anything.
    pub requested: Option<GfxKind>,
    /// What quran-tty would use if every backend were available.
    pub wanted: GfxKind,
    /// What is actually in use.
    pub chosen: GfxKind,
    /// Why `chosen` differs from `wanted`, or how `wanted` was picked.
    pub note: String,
}

/// Pick a backend: the requested one if given, else the best the terminal
/// seems to support, falling back kitty → sixel → half-blocks → text.
///
/// Sixel is chosen only on the terminal's own word (its device attributes),
/// never from the environment: a terminal that does not draw sixel shows
/// the escape codes as garbage.
pub fn select(
    requested: Option<GfxKind>,
    env: &TermEnv,
    real_cell: Option<(u16, u16)>,
) -> (Box<dyn Graphics>, Selection) {
    let (wanted, mut note) = match requested {
        Some(k) => (k, format!("{} was asked for", k.name())),
        None if env.speaks_kitty() => {
            let why = match env.kitty_query {
                Some(_) => "the terminal answered the kitty graphics query",
                None => "the terminal looks kitty-capable",
            };
            (GfxKind::Kitty, why.to_string())
        }
        None if env.sixel_query => (GfxKind::Sixel, "the terminal offers sixel graphics, not kitty".to_string()),
        None if env.colour() => {
            let why = match env.kitty_query {
                Some(_) => "the terminal did not answer the kitty graphics query, colour available",
                None => "no kitty graphics detected, colour available",
            };
            (GfxKind::Blocks, why.to_string())
        }
        None => (GfxKind::Text, "no colour support detected".to_string()),
    };
    let gfx: Box<dyn Graphics> = match wanted {
        GfxKind::Kitty => match kitty::Kitty::try_new(env, real_cell) {
            Some(k) => Box::new(k),
            None => {
                note.push_str("; kitty graphics unavailable, using half-blocks");
                Box::new(HalfBlocks::new(real_cell))
            }
        },
        // Windows Terminal stretches sixel pictures to its real cells, which
        // softens them; sharpening first makes up for it.
        GfxKind::Sixel => {
            let default = if env.windows_terminal { sixel::SHARPEN_WINDOWS_TERMINAL } else { 0.0 };
            let amount = env.sharpen.unwrap_or(default);
            Box::new(sixel::Sixel::new(real_cell).sharpened(amount))
        }
        GfxKind::Blocks => Box::new(HalfBlocks::new(real_cell)),
        GfxKind::Text => Box::new(NoGraphics::new(real_cell)),
    };
    let chosen = gfx.kind();
    (gfx, Selection { requested, wanted, chosen, note })
}

#[cfg(test)]
pub mod testing {
    //! An overlay backend that records what it is asked to do.
    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Op {
        Show { slot: u32, area: Rect, w: u32, h: u32 },
        Move { slot: u32, area: Rect },
        Hide { slot: u32 },
    }

    pub struct Recorder {
        pub cell: (u16, u16),
        pub ops: Rc<std::cell::RefCell<Vec<Op>>>,
        /// Whether this backend can move a picture without its pixels.
        pub moves: bool,
    }

    impl Recorder {
        pub fn new(cell: (u16, u16)) -> (Self, Rc<std::cell::RefCell<Vec<Op>>>) {
            let ops = Rc::new(std::cell::RefCell::new(Vec::new()));
            (Self { cell, ops: ops.clone(), moves: false }, ops)
        }
    }

    impl Graphics for Recorder {
        fn kind(&self) -> GfxKind {
            GfxKind::Kitty
        }
        fn paint_mode(&self) -> Paint {
            Paint::Overlay
        }
        fn cell_px(&self) -> (u16, u16) {
            self.cell
        }
        fn show(
            &mut self,
            _out: &mut dyn Write,
            slot: u32,
            area: Rect,
            _z: i32,
            bitmap: &Bitmap,
            _backdrop: (u8, u8, u8),
        ) -> io::Result<()> {
            self.ops.borrow_mut().push(Op::Show { slot, area, w: bitmap.width, h: bitmap.height });
            Ok(())
        }
        fn move_to(&mut self, _out: &mut dyn Write, slot: u32, area: Rect, _z: i32) -> io::Result<bool> {
            if self.moves {
                self.ops.borrow_mut().push(Op::Move { slot, area });
            }
            Ok(self.moves)
        }
        fn hide(&mut self, _out: &mut dyn Write, slot: u32) -> io::Result<()> {
            self.ops.borrow_mut().push(Op::Hide { slot });
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{Op, Recorder};
    use super::*;

    fn req(slot: u32, key: u64, area: Rect) -> ImageRequest {
        ImageRequest { slot, area, key, z: 1, bitmap: Rc::new(Bitmap::new(1, 1)), backdrop: (0, 0, 0) }
    }

    #[test]
    fn kinds_parse() {
        for k in [GfxKind::Kitty, GfxKind::Sixel, GfxKind::Blocks, GfxKind::Text] {
            assert_eq!(GfxKind::parse(k.name()), Some(k));
        }
        assert_eq!(GfxKind::parse("iterm"), None);
    }

    #[test]
    fn layer_sends_only_changes() {
        let (mut gfx, ops) = Recorder::new((10, 20));
        let mut layer = ImageLayer::new();
        let mut out = Vec::new();
        let a = Rect::new(2, 1, 10, 5);

        layer.flush(&mut out, &mut gfx, &[req(1, 7, a)]).unwrap();
        assert_eq!(ops.borrow().len(), 1);

        // Same content, same place: nothing is sent.
        layer.flush(&mut out, &mut gfx, &[req(1, 7, a)]).unwrap();
        assert_eq!(ops.borrow().len(), 1);

        // New content under the same slot is re-sent.
        layer.flush(&mut out, &mut gfx, &[req(1, 8, a)]).unwrap();
        assert_eq!(ops.borrow().len(), 2);

        // Same content, moved: re-sent.
        let b = Rect::new(3, 1, 10, 5);
        layer.flush(&mut out, &mut gfx, &[req(1, 8, b)]).unwrap();
        assert_eq!(ops.borrow().len(), 3);

        // Not requested any more: hidden once.
        layer.flush(&mut out, &mut gfx, &[]).unwrap();
        assert_eq!(ops.borrow().last(), Some(&Op::Hide { slot: 1 }));
        layer.flush(&mut out, &mut gfx, &[]).unwrap();
        assert_eq!(ops.borrow().len(), 4);
    }

    #[test]
    fn a_picture_that_only_moved_is_not_sent_again() {
        let (mut rec, ops) = Recorder::new((10, 20));
        rec.moves = true;
        let mut layer = ImageLayer::new();
        let mut out = Vec::new();
        let at = |y| Rect::new(2, y, 30, 4);
        layer.flush(&mut out, &mut rec, &[req(7, 1, at(10))]).unwrap();
        // Scrolled up one row: same pixels, same size.
        layer.flush(&mut out, &mut rec, &[req(7, 1, at(9))]).unwrap();
        // Other pixels in the same place, then another size: both are sent.
        layer.flush(&mut out, &mut rec, &[req(7, 2, at(9))]).unwrap();
        layer.flush(&mut out, &mut rec, &[req(7, 2, Rect::new(2, 9, 30, 3))]).unwrap();
        assert_eq!(
            *ops.borrow(),
            vec![
                Op::Show { slot: 7, area: at(10), w: 1, h: 1 },
                Op::Move { slot: 7, area: at(9) },
                Op::Show { slot: 7, area: at(9), w: 1, h: 1 },
                Op::Show { slot: 7, area: Rect::new(2, 9, 30, 3), w: 1, h: 1 },
            ]
        );
        assert_eq!((layer.sent, layer.moved), (3, 1));

        // A backend that cannot move gets the picture again.
        let (mut plain, ops) = Recorder::new((10, 20));
        let mut layer = ImageLayer::new();
        layer.flush(&mut out, &mut plain, &[req(7, 1, at(10))]).unwrap();
        layer.flush(&mut out, &mut plain, &[req(7, 1, at(9))]).unwrap();
        assert_eq!(ops.borrow().len(), 2);
        assert!(ops.borrow().iter().all(|op| matches!(op, Op::Show { .. })));
        // After the screen was cleared nothing is there to move.
        let (mut rec, ops) = Recorder::new((10, 20));
        rec.moves = true;
        let mut layer = ImageLayer::new();
        layer.flush(&mut out, &mut rec, &[req(7, 1, at(10))]).unwrap();
        layer.invalidate();
        layer.flush(&mut out, &mut rec, &[req(7, 1, at(9))]).unwrap();
        assert!(matches!(ops.borrow().last(), Some(Op::Show { .. })));
    }

    #[test]
    fn invalidate_resends_and_hides_leftovers() {
        let (mut gfx, ops) = Recorder::new((10, 20));
        let mut layer = ImageLayer::new();
        let mut out = Vec::new();
        let a = Rect::new(0, 0, 4, 4);
        layer.flush(&mut out, &mut gfx, &[req(1, 1, a), req(2, 2, a)]).unwrap();
        ops.borrow_mut().clear();

        layer.invalidate();
        layer.flush(&mut out, &mut gfx, &[req(1, 1, a)]).unwrap();
        let got = ops.borrow().clone();
        assert!(got.contains(&Op::Hide { slot: 2 }), "{got:?}");
        assert!(got.iter().any(|o| matches!(o, Op::Show { slot: 1, .. })), "{got:?}");
        assert!(layer.is_shown(1) && !layer.is_shown(2));
    }

    #[test]
    fn non_overlay_backends_get_no_escape_codes() {
        let mut gfx = HalfBlocks::new(None);
        let mut layer = ImageLayer::new();
        let mut out = Vec::new();
        layer.flush(&mut out, &mut gfx, &[req(1, 1, Rect::new(0, 0, 4, 4))]).unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn selection_falls_back() {
        let kitty = TermEnv { term: Some("xterm-kitty".into()), ..Default::default() };
        let (g, sel) = select(None, &kitty, None);
        assert_eq!(sel.wanted, GfxKind::Kitty);
        // TODO(lead): once the kitty backend is wired in this becomes Kitty.
        assert_eq!(sel.chosen, g.kind());

        let plain = TermEnv {
            term: Some("xterm-256color".into()),
            colorterm: Some("truecolor".into()),
            ..Default::default()
        };
        let (g, sel) = select(None, &plain, None);
        assert_eq!((g.kind(), sel.chosen), (GfxKind::Blocks, GfxKind::Blocks));

        // Sixel only when the terminal says so, and kitty still comes first.
        let wt = TermEnv { windows_terminal: true, sixel_query: true, ..plain.clone() };
        let (g, sel) = select(None, &wt, Some((10, 20)));
        assert_eq!((g.kind(), sel.chosen), (GfxKind::Sixel, GfxKind::Sixel));
        assert!(g.inline() && g.paint_mode() == Paint::Overlay);
        assert_eq!(g.cell_px(), (10, 20));
        let (g, _) = select(None, &TermEnv { windows_terminal: true, ..plain.clone() }, None);
        assert_eq!(g.kind(), GfxKind::Blocks);
        let (g, _) = select(None, &TermEnv { sixel_query: true, ..kitty.clone() }, None);
        assert_eq!(g.kind(), GfxKind::Kitty);

        let (g, _) = select(Some(GfxKind::Text), &kitty, None);
        assert_eq!(g.kind(), GfxKind::Text);
        assert_eq!(g.paint_mode(), Paint::Text);

        let dumb = TermEnv { term: Some("dumb".into()), ..Default::default() };
        let (g, _) = select(None, &dumb, None);
        if !cfg!(windows) {
            assert_eq!(g.kind(), GfxKind::Text);
        }
    }

    #[test]
    fn terminal_names() {
        let e = TermEnv { term: Some("xterm-kitty".into()), ..Default::default() };
        assert_eq!(e.terminal_name(), "kitty (TERM=xterm-kitty)");
        let e = TermEnv::default();
        assert_eq!(e.terminal_name(), "unknown (TERM not set)");
    }
}
