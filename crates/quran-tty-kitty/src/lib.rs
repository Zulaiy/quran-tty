//! The kitty terminal graphics protocol, as much of it as a pager needs.
//!
//! Written against the specification at
//! <https://sw.kovidgoyal.net/kitty/graphics-protocol/>. Section names in the
//! docs below refer to that page.
//!
//! This crate only builds escape sequences and parses replies. It never
//! touches the terminal itself: the caller owns the tty, raw mode and the
//! read loop.
//!
//! ```
//! use quran_tty_kitty::{ImageData, Kitty, Placement};
//!
//! let pixels = vec![255u8; 4 * 2 * 2]; // 2x2 opaque white, RGBA
//! let image = ImageData::rgba(2, 2, &pixels).unwrap();
//! let mut out = Vec::new();
//! let kitty = Kitty::default();
//! // Upload as image 7 and show it over 10x5 cells without moving the cursor.
//! kitty
//!     .transmit_and_place(&mut out, 7, &image, &Placement::cells(10, 5).keep_cursor())
//!     .unwrap();
//! assert!(out.starts_with(b"\x1b_G"));
//! ```

mod diacritics;
mod reply;

pub use diacritics::DIACRITICS;
pub use reply::{interpret_query, Reply, ReplyParser, Support};

use std::fmt::Write as _;
use std::io::{self, Write};

/// Largest base64 chunk allowed in one escape code ("Remote client").
pub const CHUNK: usize = 4096;

/// The placeholder character for Unicode placeholders.
pub const PLACEHOLDER: char = '\u{10EEEE}';

/// Pixel formats ("Transferring pixel data"), the `f` key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    /// `f=24`: 3 bytes per pixel, sRGB.
    Rgb,
    /// `f=32`: 4 bytes per pixel, sRGB with straight alpha.
    Rgba,
    /// `f=100`: a complete PNG file; the terminal reads the size from it.
    Png,
}

/// Pixel data to send, borrowed from the caller.
#[derive(Clone, Copy, Debug)]
pub struct ImageData<'a> {
    format: PixelFormat,
    width: u32,
    height: u32,
    bytes: &'a [u8],
}

impl<'a> ImageData<'a> {
    /// 32-bit RGBA. Fails if `bytes` is not exactly `width * height * 4` long.
    pub fn rgba(width: u32, height: u32, bytes: &'a [u8]) -> io::Result<Self> {
        Self::raw(PixelFormat::Rgba, 4, width, height, bytes)
    }

    /// 24-bit RGB. Fails if `bytes` is not exactly `width * height * 3` long.
    pub fn rgb(width: u32, height: u32, bytes: &'a [u8]) -> io::Result<Self> {
        Self::raw(PixelFormat::Rgb, 3, width, height, bytes)
    }

    /// A PNG file's bytes.
    pub fn png(bytes: &'a [u8]) -> Self {
        Self { format: PixelFormat::Png, width: 0, height: 0, bytes }
    }

    fn raw(format: PixelFormat, bpp: usize, width: u32, height: u32, bytes: &'a [u8]) -> io::Result<Self> {
        let want = width as usize * height as usize * bpp;
        if width == 0 || height == 0 || bytes.len() != want {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{width}x{height} at {bpp} bytes per pixel needs {want} bytes, got {}", bytes.len()),
            ));
        }
        Ok(Self { format, width, height, bytes })
    }

    pub fn format(&self) -> PixelFormat {
        self.format
    }
}

/// The `q` key ("Suppressing responses from the terminal").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Quiet {
    /// The terminal answers everything that carries an id.
    Verbose,
    /// `q=1`: no `OK` answers, errors still reported.
    NoOk,
    /// `q=2`: no answers at all. The default: a full-screen app that is
    /// reading key presses does not want replies mixed into its input.
    #[default]
    Silent,
}

/// Source rectangle in image pixels (`x`, `y`, `w`, `h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// How to display an image ("Controlling displayed image layout").
///
/// The image is drawn with its top-left corner at the top-left of the cell
/// the cursor is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Placement {
    /// `p`: lets this placement be replaced or deleted on its own.
    pub placement_id: Option<u32>,
    /// `c`: scale to this many columns.
    pub cols: Option<u32>,
    /// `r`: scale to this many rows.
    pub rows: Option<u32>,
    /// `X`, `Y`: pixel offset inside the first cell; must be smaller than a cell.
    pub x_offset: u32,
    pub y_offset: u32,
    pub source: Option<Source>,
    /// `z`: stacking order. Negative draws under the text.
    pub z_index: i32,
    /// `C=1`: leave the cursor where it is.
    pub keep_cursor: bool,
    /// `U=1`: a virtual placement for Unicode placeholders.
    pub unicode_placeholder: bool,
}

impl Placement {
    /// Natural size, at the cursor.
    pub fn natural() -> Self {
        Self::default()
    }

    /// Scaled into `cols` x `rows` cells. With both set the terminal keeps
    /// the aspect ratio and letterboxes, so size the image to the cell
    /// rectangle exactly if you want it filled.
    pub fn cells(cols: u32, rows: u32) -> Self {
        Self { cols: Some(cols), rows: Some(rows), ..Self::default() }
    }

    pub fn keep_cursor(mut self) -> Self {
        self.keep_cursor = true;
        self
    }

    pub fn z_index(mut self, z: i32) -> Self {
        self.z_index = z;
        self
    }

    pub fn id(mut self, placement_id: u32) -> Self {
        self.placement_id = Some(placement_id);
        self
    }

    pub fn offset(mut self, x: u32, y: u32) -> Self {
        self.x_offset = x;
        self.y_offset = y;
        self
    }

    pub fn source(mut self, source: Source) -> Self {
        self.source = Some(source);
        self
    }

    /// A virtual placement, shown wherever placeholder cells are printed.
    pub fn unicode_placeholder(mut self) -> Self {
        self.unicode_placeholder = true;
        self
    }

    fn write_keys(&self, k: &mut String) {
        if let Some(p) = self.placement_id {
            let _ = write!(k, ",p={p}");
        }
        if let Some(c) = self.cols {
            let _ = write!(k, ",c={c}");
        }
        if let Some(r) = self.rows {
            let _ = write!(k, ",r={r}");
        }
        if self.x_offset != 0 {
            let _ = write!(k, ",X={}", self.x_offset);
        }
        if self.y_offset != 0 {
            let _ = write!(k, ",Y={}", self.y_offset);
        }
        if let Some(s) = self.source {
            let _ = write!(k, ",x={},y={},w={},h={}", s.x, s.y, s.w, s.h);
        }
        if self.z_index != 0 {
            let _ = write!(k, ",z={}", self.z_index);
        }
        if self.keep_cursor {
            k.push_str(",C=1");
        }
        if self.unicode_placeholder {
            k.push_str(",U=1");
        }
    }
}

/// What to delete ("Deleting images"). `free` selects the upper-case form,
/// which also releases the image data when nothing else refers to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delete {
    /// `d=a`: every placement visible on screen.
    AllVisible { free: bool },
    /// `d=i`: one image, or one placement of it when `placement` is set.
    Image { id: u32, placement: Option<u32>, free: bool },
    /// `d=c`: placements under the cursor.
    AtCursor { free: bool },
    /// `d=p`: placements touching a cell; 1-based like cursor positions.
    AtCell { col: u32, row: u32, free: bool },
    /// `d=r`: every image whose id is in `first..=last`.
    IdRange { first: u32, last: u32, free: bool },
    /// `d=z`: placements with this z-index.
    ZIndex { z: i32, free: bool },
}

/// Encoder settings shared by every command.
#[derive(Clone, Copy, Debug)]
pub struct Kitty {
    pub quiet: Quiet,
    /// Compress RGB/RGBA payloads with zlib (`o=z`). PNG is never recompressed.
    pub compress: bool,
    /// Wrap every escape code in tmux's passthrough sequence. tmux must have
    /// `allow-passthrough` on; real placements still do not follow tmux panes,
    /// so prefer Unicode placeholders there.
    pub tmux_passthrough: bool,
}

impl Default for Kitty {
    fn default() -> Self {
        Self { quiet: Quiet::Silent, compress: true, tmux_passthrough: false }
    }
}

impl Kitty {
    /// Store an image under `id` without showing it (`a=t`).
    ///
    /// Sending new data for an id that exists deletes the old image and all
    /// its placements; nothing shows until a placement is made ("Display
    /// images on screen", note).
    pub fn transmit(&self, w: &mut impl Write, id: u32, image: &ImageData) -> io::Result<()> {
        self.send_image(w, "a=t", id, image, None)
    }

    /// Store an image under `id` and show it at the cursor (`a=T`).
    pub fn transmit_and_place(
        &self,
        w: &mut impl Write,
        id: u32,
        image: &ImageData,
        placement: &Placement,
    ) -> io::Result<()> {
        self.send_image(w, "a=T", id, image, Some(placement))
    }

    /// Show a stored image at the cursor (`a=p`). Reusing an image id and
    /// placement id pair moves or resizes that placement without flicker.
    pub fn place(&self, w: &mut impl Write, id: u32, placement: &Placement) -> io::Result<()> {
        let mut k = format!("a=p,i={id}");
        placement.write_keys(&mut k);
        self.push_quiet(&mut k);
        self.emit(w, &k, b"")
    }

    /// Delete placements and optionally image data (`a=d`).
    pub fn delete(&self, w: &mut impl Write, what: Delete) -> io::Result<()> {
        let case = |c: char, free: bool| if free { c.to_ascii_uppercase() } else { c };
        let mut k = String::from("a=d");
        match what {
            Delete::AllVisible { free } => {
                let _ = write!(k, ",d={}", case('a', free));
            }
            Delete::Image { id, placement, free } => {
                let _ = write!(k, ",d={},i={id}", case('i', free));
                if let Some(p) = placement {
                    let _ = write!(k, ",p={p}");
                }
            }
            Delete::AtCursor { free } => {
                let _ = write!(k, ",d={}", case('c', free));
            }
            Delete::AtCell { col, row, free } => {
                let _ = write!(k, ",d={},x={col},y={row}", case('p', free));
            }
            Delete::IdRange { first, last, free } => {
                let _ = write!(k, ",d={},x={first},y={last}", case('r', free));
            }
            Delete::ZIndex { z, free } => {
                let _ = write!(k, ",d={},z={z}", case('z', free));
            }
        }
        self.push_quiet(&mut k);
        self.emit(w, &k, b"")
    }

    /// Ask whether the terminal speaks the protocol ("Querying support").
    ///
    /// Writes a query action with id `id`, a feature query for Unicode
    /// placeholders with id `id + 1`, then a primary device attributes
    /// request. Every terminal answers the last one, so the caller reads
    /// until that answer and passes what it collected to
    /// [`interpret_query`]. Replies are requested regardless of `quiet`.
    pub fn query(&self, w: &mut impl Write, id: u32) -> io::Result<()> {
        self.emit(w, &format!("i={id},s=1,v=1,a=q,t=d,f=24"), b"AAAA")?;
        self.emit(w, &format!("a=q,i={},e=T,U=1", id.wrapping_add(1).max(1)), b"")?;
        w.write_all(b"\x1b[c")
    }

    fn send_image(
        &self,
        w: &mut impl Write,
        action: &str,
        id: u32,
        image: &ImageData,
        placement: Option<&Placement>,
    ) -> io::Result<()> {
        if id == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "image id must not be zero"));
        }
        let mut k = format!("{action},i={id}");
        let compressed;
        let mut data = image.bytes;
        match image.format {
            PixelFormat::Png => k.push_str(",f=100"),
            PixelFormat::Rgb | PixelFormat::Rgba => {
                let f = if image.format == PixelFormat::Rgb { 24 } else { 32 };
                let _ = write!(k, ",f={f},s={},v={}", image.width, image.height);
                if self.compress {
                    compressed = miniz_oxide::deflate::compress_to_vec_zlib(image.bytes, 4);
                    data = &compressed;
                    k.push_str(",o=z");
                }
            }
        }
        if let Some(p) = placement {
            p.write_keys(&mut k);
        }
        self.push_quiet(&mut k);

        // "Remote client": base64 first, then chunks of at most 4096 bytes,
        // every chunk but the last a multiple of 4. Only the first chunk has
        // the full keys; the rest carry `m` and optionally `q`.
        let encoded = base64(data);
        let mut chunks = encoded.as_bytes().chunks(CHUNK).peekable();
        let mut first = true;
        while let Some(chunk) = chunks.next() {
            let more = chunks.peek().is_some();
            let mut control = String::new();
            if first {
                control.push_str(&k);
                if more {
                    control.push_str(",m=1");
                }
            } else {
                let _ = write!(control, "m={}", more as u8);
                self.push_quiet(&mut control);
            }
            self.emit(w, &control, chunk)?;
            first = false;
        }
        Ok(())
    }

    fn push_quiet(&self, k: &mut String) {
        match self.quiet {
            Quiet::Verbose => {}
            Quiet::NoOk => k.push_str(",q=1"),
            Quiet::Silent => k.push_str(",q=2"),
        }
    }

    /// One APC: `ESC _ G <control> ; <payload> ESC \`.
    fn emit(&self, w: &mut impl Write, control: &str, payload: &[u8]) -> io::Result<()> {
        let mut seq = Vec::with_capacity(control.len() + payload.len() + 8);
        seq.extend_from_slice(b"\x1b_G");
        seq.extend_from_slice(control.as_bytes());
        if !payload.is_empty() {
            seq.push(b';');
            seq.extend_from_slice(payload);
        }
        seq.extend_from_slice(b"\x1b\\");
        if self.tmux_passthrough {
            w.write_all(&tmux_wrap(&seq))
        } else {
            w.write_all(&seq)
        }
    }
}

/// Wrap a sequence for tmux passthrough: `ESC P tmux ; <seq with every ESC
/// doubled> ESC \`.
pub fn tmux_wrap(seq: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(seq.len() + 16);
    out.extend_from_slice(b"\x1bPtmux;");
    for &b in seq {
        if b == 0x1b {
            out.push(0x1b);
        }
        out.push(b);
    }
    out.extend_from_slice(b"\x1b\\");
    out
}

/// Request the text area size in pixels; answered as [`Reply::TextAreaPixels`].
pub const REQUEST_TEXT_AREA_PIXELS: &str = "\x1b[14t";
/// Request the size of one cell in pixels; answered as [`Reply::CellPixels`].
/// Supported by fewer terminals than [`REQUEST_TEXT_AREA_PIXELS`].
pub const REQUEST_CELL_PIXELS: &str = "\x1b[16t";

/// Cell size from the text area size ("Getting the window size").
pub fn cell_size(area_width_px: u32, area_height_px: u32, cols: u32, rows: u32) -> Option<(u32, u32)> {
    if cols == 0 || rows == 0 || area_width_px == 0 || area_height_px == 0 {
        return None;
    }
    Some((area_width_px / cols, area_height_px / rows))
}

/// The text of one placeholder cell ("Unicode placeholders"): the placeholder
/// character with its row and column diacritics, and a third diacritic for
/// the top byte of the image id when that byte is not zero.
///
/// Returns `None` when `row` or `col` is beyond what the diacritics can encode.
pub fn placeholder_cell(image_id: u32, row: u32, col: u32) -> Option<String> {
    let d = |n: u32| DIACRITICS.get(n as usize).and_then(|&c| char::from_u32(c));
    let mut s = String::with_capacity(16);
    s.push(PLACEHOLDER);
    s.push(d(row)?);
    s.push(d(col)?);
    let top = image_id >> 24;
    if top != 0 {
        s.push(d(top)?);
    }
    Some(s)
}

/// The foreground colour that carries the low 24 bits of the image id for
/// placeholder cells, as `(r, g, b)` for a true-colour SGR (`38;2;r;g;b`).
pub fn placeholder_color(image_id: u32) -> (u8, u8, u8) {
    ((image_id >> 16) as u8, (image_id >> 8) as u8, image_id as u8)
}

/// One full row of placeholder cells with the colour set and reset, ready to
/// print at the row's first cell.
pub fn placeholder_row(image_id: u32, row: u32, cols: u32) -> Option<String> {
    let (r, g, b) = placeholder_color(image_id);
    let mut s = format!("\x1b[38;2;{r};{g};{b}m");
    for col in 0..cols {
        s.push_str(&placeholder_cell(image_id, row, col)?);
    }
    s.push_str("\x1b[39m");
    Some(s)
}

/// What the environment suggests about the terminal. A hint for choosing a
/// default before, or without, running [`Kitty::query`]; the query is the
/// authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnvHint {
    /// A terminal known to implement the protocol.
    pub likely_supported: bool,
    /// Running inside tmux: needs passthrough.
    pub tmux: bool,
}

/// Inspect environment variables through `var` (pass `|k| std::env::var(k).ok()`).
pub fn env_hint(var: impl Fn(&str) -> Option<String>) -> EnvHint {
    let has = |k: &str| var(k).is_some_and(|v| !v.is_empty());
    let term = var("TERM").unwrap_or_default().to_ascii_lowercase();
    let program = var("TERM_PROGRAM").unwrap_or_default().to_ascii_lowercase();
    let likely_supported = has("KITTY_WINDOW_ID")
        || term.contains("kitty")
        || term.contains("ghostty")
        || has("GHOSTTY_RESOURCES_DIR")
        || has("WEZTERM_EXECUTABLE")
        || has("KONSOLE_VERSION")
        || matches!(program.as_str(), "wezterm" | "ghostty" | "kitty");
    EnvHint { likely_supported, tmux: has("TMUX") }
}

/// Standard base64 with padding (RFC 4648).
fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests;
