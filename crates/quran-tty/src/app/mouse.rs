//! The mouse. Drawing records where things are ([`App::hits`]); a click
//! finds the topmost region under it and does what that region stands for.
//! Most regions stand for a key, so a click does exactly what typing would.

use std::rc::Rc;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use quran_tty_core::{AyahRef, PageNo, Rendered};

use super::{App, Overlay, SettingClick};

/// What a region of the screen does when clicked.
#[derive(Clone, Debug)]
pub enum Hit {
    /// The same as pressing this key.
    Key(KeyEvent),
    /// Select this ayah.
    Ayah(AyahRef),
    /// Go to this ayah, remembering where we were (as `:` does).
    Jump(AyahRef),
    /// Select the n-th word of the selected ayah (study view).
    Word(usize),
    /// A picture of a page, or a window onto one: select the ayah of the
    /// word under the pointer.
    Page {
        img: Rc<Rendered>,
        /// Pixels of the picture above the top of the region.
        top: u32,
        /// Pixels per cell in the picture.
        cell: (u16, u16),
    },
    /// A place on the settings page: the field's index and what it does.
    Setting(usize, SettingClick),
    /// The n-th row of the home list.
    HomeRow(usize),
    /// A tab of the home list.
    HomeTab(super::HomeTab),
    /// A page on the journey map.
    JourneyPage(PageNo),
}

/// The key a hint-row label such as `esc`, `↵` or `?` stands for.
pub fn hint_key(label: &str) -> Option<KeyEvent> {
    let code = match label {
        "esc" => KeyCode::Esc,
        "tab" => KeyCode::Tab,
        "↵" | "enter" => KeyCode::Enter,
        "space" | "␣" => KeyCode::Char(' '),
        "↑" => KeyCode::Up,
        "↓" => KeyCode::Down,
        s => {
            let mut chars = s.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => KeyCode::Char(c),
                _ => return None,
            }
        }
    };
    Some(KeyEvent::new(code, KeyModifiers::NONE))
}

impl Hit {
    /// The ayah and id of the page word at `(col, row)`, inside `area`.
    fn page_word(img: &Rendered, top: u32, cell: (u16, u16), area: Rect, col: u16, row: u16) -> Option<(AyahRef, u32)> {
        let (cw, ch) = (cell.0.max(1) as u32, cell.1.max(1) as u32);
        let x = (col - area.x) as u32 * cw + cw / 2;
        let y = top + (row - area.y) as u32 * ch + ch / 2;
        // A word whose box holds the point; failing that, the nearest one
        // within a cell, since a cell is coarse next to a letter.
        let dist = |r: &quran_tty_core::Rect| {
            let dx = if x < r.x { r.x - x } else { x.saturating_sub(r.x + r.w) };
            let dy = if y < r.y { r.y - y } else { y.saturating_sub(r.y + r.h) };
            dx.max(dy)
        };
        img.words
            .iter()
            .map(|b| (dist(&b.rect), (b.at, b.word_id)))
            .filter(|(d, _)| *d <= cw.max(ch))
            .min_by_key(|(d, _)| *d)
            .map(|(_, found)| found)
    }
}

impl App {
    pub(crate) fn mouse(&mut self, ev: MouseEvent) {
        let scroll = match ev.kind {
            MouseEventKind::ScrollDown => Some(KeyCode::Down),
            MouseEventKind::ScrollUp => Some(KeyCode::Up),
            _ => None,
        };
        if let Some(code) = scroll {
            // The doctor closes on any key; the wheel should not close it.
            if !matches!(self.overlay, Overlay::Doctor) {
                self.key(KeyEvent::new(code, KeyModifiers::NONE));
            }
            return;
        }
        if ev.kind != MouseEventKind::Down(MouseButton::Left) {
            return;
        }
        let at = Position::new(ev.column, ev.row);
        let before = (self.page, self.mode);
        // A click beside a popup closes it, as esc does.
        if let Some(popup) = self.popup {
            if !popup.contains(at) {
                self.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
                return;
            }
        }
        // The last region drawn is the one on top.
        let Some((area, hit)) = self.hits.iter().rev().find(|(r, _)| r.contains(at)).cloned() else { return };
        // A key does what typing it does, counting included.
        if let Hit::Key(key) = hit {
            return self.key(key);
        }
        self.click(area, hit, at);
        self.after_move(before);
    }

    fn click(&mut self, area: Rect, hit: Hit, at: Position) {
        match hit {
            Hit::Key(key) => self.key(key),
            Hit::Ayah(ayah) => self.click_ayah(ayah, false),
            Hit::Jump(ayah) => {
                self.message = None;
                if let Err(e) = self.jump(ayah) {
                    self.fail(e);
                } else if matches!(self.mode, super::Mode::Home | super::Mode::Journey) {
                    self.mode = super::Mode::Reader;
                }
                self.follow_selection();
                self.tafsir_follow();
            }
            Hit::Word(n) => {
                self.message = None;
                self.word = n.min(self.word_count(self.cur).saturating_sub(1));
            }
            Hit::Page { img, top, cell } => {
                if let Some((ayah, id)) = Hit::page_word(&img, top, cell, area, at.x, at.y) {
                    // A word of the selected ayah opens the lens on it.
                    if ayah == self.cur && !self.hifz.on() {
                        if let Some(i) = self.word_index(ayah, id) {
                            self.message = None;
                            self.lens = true;
                            self.word = i;
                        }
                    } else {
                        self.click_ayah(ayah, true);
                    }
                }
            }
            Hit::HomeTab(tab) => {
                self.home.tab = tab;
                self.home.sel = 0;
            }
            Hit::HomeRow(i) => {
                self.message = None;
                self.click_home_row(i);
            }
            Hit::JourneyPage(p) => {
                self.message = None;
                self.click_journey_page(p);
            }
            Hit::Setting(field, click) => {
                self.message = None;
                if let Overlay::Settings(mut s) = std::mem::replace(&mut self.overlay, Overlay::None) {
                    if self.settings_click(&mut s, field, click) && matches!(self.overlay, Overlay::None) {
                        self.overlay = Overlay::Settings(s);
                    }
                }
            }
        }
    }

    /// Select `ayah`. On the page in view it stays in view: an ayah that
    /// began on the page before does not turn back to it.
    fn click_ayah(&mut self, ayah: AyahRef, on_page: bool) {
        self.message = None;
        let page = self.page;
        if let Err(e) = self.goto(ayah) {
            self.fail(e);
            return;
        }
        if on_page {
            self.page = page;
        }
        self.follow_selection();
        self.tafsir_follow();
    }
}
