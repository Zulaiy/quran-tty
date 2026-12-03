//! Reading tafsir: one ayah, and what a commentary says about it.
//!
//! The text is fetched outside the app (see `crate::tafsir`); the app asks
//! for it through effects and is told what came back.

use std::rc::Rc;

use quran_tty_core::{AyahRef, Result};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{App, Effect, Mode, Overlay};
use crate::tafsir::{Entry, Source};

/// Where the text for the ayah on screen stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TafsirStatus {
    /// Asked for, not here yet.
    Loading,
    Ready(Rc<Entry>),
    Failed(String),
}

/// How tall each block of an entry is at one width, so scrolling does not
/// measure the whole text again on every frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TafsirLayout {
    /// Everything the heights depend on.
    pub key: u64,
    /// Rows of each block, in order.
    pub rows: Vec<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tafsir {
    /// The tafsir being read: its id at the source, and its name.
    pub source: (u32, String),
    /// The ayah `status` is about.
    pub at: AyahRef,
    pub status: TafsirStatus,
    /// Rows scrolled past.
    pub scroll: u16,
    /// Set by drawing: the furthest `scroll` can go, and the rows in view.
    pub max_scroll: u16,
    pub view_rows: u16,
    pub layout: Option<TafsirLayout>,
    /// The screen to return to.
    pub(crate) from: Mode,
}

impl Default for Tafsir {
    fn default() -> Self {
        Self {
            source: (crate::tafsir::DEFAULT.0, crate::tafsir::DEFAULT.1.to_string()),
            at: AyahRef::new(1, 1),
            status: TafsirStatus::Loading,
            scroll: 0,
            max_scroll: 0,
            view_rows: 0,
            layout: None,
            from: Mode::Reader,
        }
    }
}

impl Tafsir {
    pub fn entry(&self) -> Option<&Rc<Entry>> {
        match &self.status {
            TafsirStatus::Ready(e) => Some(e),
            _ => None,
        }
    }
}

/// The "choose a tafsir" popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TafsirSources {
    pub sel: usize,
    pub items: Vec<Source>,
    /// `None` while the list is being fetched.
    pub loaded: Option<std::result::Result<(), String>>,
}

impl App {
    /// `t`: read the tafsir of the selected ayah.
    pub(crate) fn open_tafsir(&mut self) {
        if self.mode != Mode::Tafsir {
            self.tafsir.from = self.mode;
            self.mode = Mode::Tafsir;
        }
        // Coming back to the same ayah finds the text, and the place in it,
        // as it was left.
        let same = self.tafsir.at == self.cur && matches!(self.tafsir.status, TafsirStatus::Ready(_));
        if !same {
            self.load_tafsir();
        }
    }

    fn close_tafsir(&mut self) {
        self.mode = if self.tafsir.from == Mode::Tafsir { Mode::Reader } else { self.tafsir.from };
    }

    pub(super) fn load_tafsir(&mut self) {
        self.tafsir.at = self.cur;
        self.tafsir.status = TafsirStatus::Loading;
        self.tafsir.scroll = 0;
        self.tafsir.layout = None;
        self.effects.push(Effect::LoadTafsir { source: self.tafsir.source.0, at: self.cur });
    }

    /// After any key: the tafsir on screen is the selected ayah's.
    pub(crate) fn tafsir_follow(&mut self) {
        if self.mode != Mode::Tafsir || self.tafsir.at == self.cur {
            return;
        }
        // Many tafsirs treat a few ayahs together: stepping within such a
        // group keeps the text and the place in it.
        if self.tafsir.entry().is_some_and(|e| e.covers.contains(&self.cur)) {
            self.tafsir.at = self.cur;
            return;
        }
        self.load_tafsir();
    }

    /// The text for `at` in tafsir `source` arrived, or could not be had.
    pub fn tafsir_loaded(&mut self, source: u32, at: AyahRef, result: Result<Entry>) {
        // The reader may have moved on, or chosen another tafsir, meanwhile.
        if source != self.tafsir.source.0 || at != self.tafsir.at || self.tafsir.status != TafsirStatus::Loading {
            return;
        }
        self.tafsir.layout = None;
        self.tafsir.scroll = 0;
        self.tafsir.status = match result {
            Ok(entry) => TafsirStatus::Ready(Rc::new(entry)),
            Err(e) => TafsirStatus::Failed(format!("{e:#}")),
        };
    }

    fn tafsir_scroll(&mut self, delta: i32) {
        let to = (self.tafsir.scroll as i32 + delta).clamp(0, self.tafsir.max_scroll as i32);
        self.tafsir.scroll = to as u16;
    }

    pub(crate) fn tafsir_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // Most of a screen, keeping a couple of lines for continuity.
        let page = self.tafsir.view_rows.saturating_sub(2).max(1) as i32;
        match key.code {
            KeyCode::Char('d') if ctrl => self.tafsir_scroll(page / 2),
            KeyCode::Char('u') if ctrl => self.tafsir_scroll(-(page / 2)),
            _ if ctrl => self.normal_key(key),
            KeyCode::Esc | KeyCode::Char('t') => self.close_tafsir(),
            KeyCode::Char('j') | KeyCode::Down => self.tafsir_scroll(1),
            KeyCode::Char('k') | KeyCode::Up => self.tafsir_scroll(-1),
            KeyCode::PageDown | KeyCode::Char('f') => self.tafsir_scroll(page),
            KeyCode::PageUp | KeyCode::Char('b') => self.tafsir_scroll(-page),
            KeyCode::Char('g') | KeyCode::Home => self.tafsir.scroll = 0,
            KeyCode::Char('G') | KeyCode::End => self.tafsir.scroll = self.tafsir.max_scroll,
            KeyCode::Char('J') | KeyCode::Char('n') => {
                if let Err(e) = self.step_ayah(1) {
                    self.fail(e);
                }
            }
            KeyCode::Char('K') | KeyCode::Char('p') => {
                if let Err(e) = self.step_ayah(-1) {
                    self.fail(e);
                }
            }
            KeyCode::Char('s') => self.open_tafsir_sources(),
            KeyCode::Char('R') if matches!(self.tafsir.status, TafsirStatus::Failed(_)) => self.load_tafsir(),
            // Everything else behaves as in the other views (jump, help,
            // theme, size, copy, play, quit).
            _ => self.normal_key(key),
        }
    }

    // -- choosing a tafsir ----------------------------------------------------

    pub(crate) fn open_tafsir_sources(&mut self) {
        self.overlay = Overlay::TafsirSources(TafsirSources { sel: 0, items: Vec::new(), loaded: None });
        self.effects.push(Effect::FetchTafsirSources);
    }

    pub fn tafsir_sources_loaded(&mut self, result: Result<Vec<Source>>) {
        if let Overlay::TafsirSources(s) = &mut self.overlay {
            match result {
                Ok(items) => {
                    s.sel = items.iter().position(|i| i.resource_id == self.tafsir.source.0).unwrap_or(0);
                    s.items = items;
                    s.loaded = Some(Ok(()));
                }
                Err(e) => s.loaded = Some(Err(format!("{e:#}"))),
            }
        }
    }

    /// Returns whether the popup stays open.
    pub(crate) fn tafsir_sources_key(&mut self, s: &mut TafsirSources, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return false,
            KeyCode::Down | KeyCode::Char('j') => s.sel = (s.sel + 1).min(s.items.len().saturating_sub(1)),
            KeyCode::Up | KeyCode::Char('k') => s.sel = s.sel.saturating_sub(1),
            KeyCode::Enter => {
                if let Some(chosen) = s.items.get(s.sel) {
                    self.tafsir.source = (chosen.resource_id, chosen.name.clone());
                    self.effects.push(Effect::Save);
                    self.say(format!("tafsir: {}", chosen.name));
                    // Chosen on the settings page: stay there.
                    if self.settings_back.is_some() {
                        self.tafsir_changed_from_settings();
                        return false;
                    }
                    // Open it on the selected ayah, wherever this was asked.
                    if self.mode != Mode::Tafsir {
                        self.tafsir.from = self.mode;
                        self.mode = Mode::Tafsir;
                    }
                    self.load_tafsir();
                    return false;
                }
            }
            _ => {}
        }
        true
    }
}
