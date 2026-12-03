//! The journey map (`J`): every page of the mushaf, one row per juz, shaded
//! by how often it was read; pages whose ayahs are all memorised stand out.

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use quran_tty_core::PageNo;

use super::{App, Mode};
use crate::progress::Strength;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JourneyState {
    /// The page under the cursor.
    pub sel: PageNo,
    /// Where `esc` goes back to.
    pub from: Mode,
}

impl Default for JourneyState {
    fn default() -> Self {
        Self { sel: 1, from: Mode::Reader }
    }
}

impl App {
    /// `J`: the journey map, on the page being read.
    pub(crate) fn open_journey(&mut self) {
        if self.mode != Mode::Journey {
            self.journey.from = self.mode;
        }
        self.journey.sel = self.page;
        self.mode = Mode::Journey;
    }

    fn close_journey(&mut self) {
        self.mode = match self.journey.from {
            Mode::Journey => Mode::Reader,
            m => m,
        };
    }

    /// Every ayah on `page` is memorised and none is shaky.
    pub fn page_memorised(&mut self, page: PageNo) -> bool {
        if self.progress.hifz.is_empty() {
            return false;
        }
        let Ok(meta) = self.meta(page) else { return false };
        let mut at = meta.first_ayah;
        loop {
            if self.progress.strength(at) != Strength::Solid {
                return false;
            }
            if at == meta.last_ayah {
                return true;
            }
            match self.next_ayah(at) {
                Some(n) => at = n,
                None => return true,
            }
        }
    }

    /// The row (juz) and column of a page on the map.
    pub fn journey_cell(&mut self, page: PageNo) -> (usize, usize) {
        let table = self.juz_table();
        let row = table.iter().position(|&(_, from, to)| page >= from && page <= to).unwrap_or(0);
        let col = table.get(row).map_or(0, |&(_, from, _)| (page - from) as usize);
        (row, col)
    }

    pub(crate) fn journey_key(&mut self, key: KeyEvent) {
        let pages = self.info.pages;
        let sel = self.journey.sel;
        // Columns run as the pages turn: right to left unless `:set pages ltr`.
        let h = if self.pages_ltr { -1 } else { 1 };
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | 'J') => self.close_journey(),
            KeyCode::Char('h') | KeyCode::Left => self.journey.sel = step(sel, h, pages),
            KeyCode::Char('l') | KeyCode::Right => self.journey.sel = step(sel, -h, pages),
            KeyCode::Char('j') | KeyCode::Down => self.journey.sel = self.journey_row_step(1),
            KeyCode::Char('k') | KeyCode::Up => self.journey.sel = self.journey_row_step(-1),
            KeyCode::Char('g') => match self.progress.first_unread() {
                Some(p) => self.journey.sel = p.min(pages),
                None => self.say("every page is read"),
            },
            KeyCode::Enter => self.open_journey_page(sel),
            KeyCode::Char('~') => self.open_home(),
            KeyCode::Char(':') => self.open_palette(""),
            KeyCode::Char(',') => self.open_settings(),
            KeyCode::Char('?') => self.overlay = super::Overlay::Help(super::HelpState::default()),
            _ => {}
        }
    }

    /// The same column in the next or previous juz.
    fn journey_row_step(&mut self, d: i32) -> PageNo {
        let table = self.juz_table();
        let (row, col) = self.journey_cell(self.journey.sel);
        let next = (row as i32 + d).clamp(0, table.len() as i32 - 1) as usize;
        let (_, from, to) = table[next];
        (from + col as PageNo).min(to)
    }

    fn open_journey_page(&mut self, page: PageNo) {
        let from = self.cur;
        match self.goto_page(page) {
            Ok(()) => {
                if from != self.cur {
                    self.history.push(from);
                }
                self.mode = Mode::Reader;
            }
            Err(e) => self.fail(e),
        }
    }

    /// A click on a page of the map: select it, or open it when it already is.
    pub(crate) fn click_journey_page(&mut self, page: PageNo) {
        if self.journey.sel == page {
            self.open_journey_page(page);
        } else {
            self.journey.sel = page;
        }
    }
}

fn step(page: PageNo, d: i32, pages: PageNo) -> PageNo {
    (page as i32 + d).clamp(1, pages as i32) as PageNo
}
