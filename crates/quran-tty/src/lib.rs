//! quran-tty, a Quran reader for the terminal: the app.
//!
//! Ordinary UI is ratatui widgets. Arabic is a picture: the app reserves a
//! rectangle of cells, asks a [`quran_tty_core::PageRenderer`] for a bitmap of that
//! size in pixels and hands it to a [`gfx::Graphics`] backend.
//!
//! The app is written against the traits in `quran-tty-core` only. The real data
//! and renderer are plugged in at one place, `open_backends` in `main.rs`.
//!
//! Where things are:
//!
//! * [`app`]: state and input (`App::handle`), no I/O; `app::palette` and
//!   `app::search` hold the `:` palette and `/` search logic.
//! * [`ui`]: drawing (`App::draw`), no I/O; one module per screen plus
//!   `ui::image`, which turns "this ayah in this rectangle" into pixels.
//! * [`gfx`]: the `Graphics` trait, the half-block and text backends, the
//!   kitty stub, and `ImageLayer`, which sends only changed images.
//! * [`cache`]: rendered bitmaps keyed by page, size, theme and highlight.
//! * [`jump`]: parsing of `2:255`, `p 293`, `j 15`, commands, fuzzy names.
//! * [`history`], [`persist`], [`keymap`], [`doctor`], [`cli`]: jump list,
//!   saved state, the key map shown by `?`, `qtty doctor`, arguments.
//! * [`listen`], [`audio`]: recitation timings and playback; [`recite`]:
//!   following the reader's own recitation through the Tilawa helper.
//! * [`demo`]: a synthetic mushaf and a box-drawing renderer for
//!   development and tests (`qtty --demo`).

pub mod cache;
pub mod cli;
pub mod demo;
pub mod gfx;
pub mod audio;
pub mod history;
pub mod jump;
pub mod keymap;
pub mod listen;
pub mod persist;
pub mod pixels;
pub mod probe;
pub mod progress;
pub mod recite;
pub mod setup;
pub mod tafsir;
pub mod text;
pub mod theme;
pub mod translations;
pub mod app;
pub mod doctor;
pub mod ui;
