//! The home screen (`~`, and where qtty opens): carry on reading, find a
//! surah, juz or page, and reach the other screens.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use quran_tty_core::{AyahRef, PageNo, Result};

use super::{App, HelpState, Mode, Overlay};
use crate::jump::{fuzzy_surahs, parse_target, Target};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HomeTab {
    #[default]
    Surahs,
    Juz,
    Pages,
}

impl HomeTab {
    pub const ALL: [HomeTab; 3] = [HomeTab::Surahs, HomeTab::Juz, HomeTab::Pages];

    pub fn label(self) -> &'static str {
        match self {
            HomeTab::Surahs => "Surahs",
            HomeTab::Juz => "Juz",
            HomeTab::Pages => "Pages",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HomeState {
    pub tab: HomeTab,
    pub query: String,
    /// `/` was pressed: typing goes to the find box.
    pub editing: bool,
    /// Row selected in the list.
    pub sel: usize,
}

/// A row of the home list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeRow {
    pub number: u32,
    pub name: String,
    pub detail: String,
    pub info: String,
    /// Arabic name (surahs only).
    pub arabic: String,
    pub go: Target,
}

impl App {
    /// `~`: the home screen, with the current surah selected.
    pub(crate) fn open_home(&mut self) {
        self.mode = Mode::Home;
        self.home.editing = false;
        self.home.query.clear();
        self.home.tab = HomeTab::Surahs;
        self.home.sel = self.surahs.iter().position(|s| s.number == self.cur.surah).unwrap_or(0);
    }

    /// The rows of the list, as the tab and the find box choose them.
    pub fn home_rows(&mut self) -> Vec<HomeRow> {
        let q = self.home.query.trim().to_string();
        match self.home.tab {
            HomeTab::Surahs => {
                // A number names the surah; anything else is a fuzzy name.
                let picked: Vec<usize> = match q.parse::<u16>() {
                    Ok(n) => self.surahs.iter().position(|s| s.number == n).into_iter().collect(),
                    Err(_) => fuzzy_surahs(&self.surahs, &q),
                };
                picked
                    .into_iter()
                    .map(|i| {
                        let s = &self.surahs[i];
                        HomeRow {
                            number: s.number as u32,
                            name: s.name_translit.clone(),
                            detail: s.name_en.clone(),
                            info: format!("{} ayahs", s.ayah_count),
                            arabic: s.name_ar.clone(),
                            go: Target::Surah(s.number),
                        }
                    })
                    .collect()
            }
            HomeTab::Juz => {
                let table = self.juz_table();
                table
                    .iter()
                    .filter(|(j, _, _)| q.is_empty() || j.to_string() == q)
                    .map(|&(j, from, to)| {
                        let first = self.meta(from).map(|m| m.first_ayah).unwrap_or(AyahRef::new(1, 1));
                        HomeRow {
                            number: j as u32,
                            name: format!("Juz {j}"),
                            detail: format!("from {} {first}", self.surah_name(first.surah)),
                            info: format!("pages {from}–{to}"),
                            arabic: String::new(),
                            go: Target::Juz(j as u32),
                        }
                    })
                    .collect()
            }
            HomeTab::Pages => {
                let pages: Vec<PageNo> = match q.parse::<PageNo>() {
                    Ok(n) if n >= 1 && n <= self.info.pages => vec![n],
                    Ok(_) => Vec::new(),
                    Err(_) if q.is_empty() => (1..=self.info.pages).collect(),
                    Err(_) => Vec::new(),
                };
                pages
                    .into_iter()
                    .map(|p| {
                        let (first, last) =
                            self.meta(p).map(|m| (m.first_ayah, m.last_ayah)).unwrap_or((AyahRef::new(1, 1), AyahRef::new(1, 1)));
                        HomeRow {
                            number: p as u32,
                            name: format!("Page {p}"),
                            detail: self.surah_name(first.surah).to_string(),
                            info: format!("{first}–{last}"),
                            arabic: String::new(),
                            go: Target::Page(p as u32),
                        }
                    })
                    .collect()
            }
        }
    }

    /// Juz number, first page and last page, for every juz.
    pub fn juz_table(&mut self) -> std::rc::Rc<Vec<(u8, PageNo, PageNo)>> {
        if let Some(t) = &self.juz_cache {
            return t.clone();
        }
        let mut table: Vec<(u8, PageNo, PageNo)> = Vec::new();
        for p in 1..=self.info.pages {
            let Ok(meta) = self.meta(p) else { continue };
            match table.last_mut() {
                Some(last) if last.0 == meta.juz => last.2 = p,
                _ => table.push((meta.juz, p, p)),
            }
        }
        let table = std::rc::Rc::new(table);
        self.juz_cache = Some(table.clone());
        table
    }

    /// `c` on the home screen: back to where the reader was.
    pub(crate) fn continue_reading(&mut self) {
        self.mode = Mode::Reader;
    }

    /// Open a row of the list.
    fn open_home_row(&mut self, row: &HomeRow) -> Result<()> {
        match &row.go {
            // The surah being read carries on where it was left.
            Target::Surah(n) if *n == self.cur.surah => {}
            target => self.go_to(target)?,
        }
        if self.mode == Mode::Home {
            self.mode = Mode::Reader;
        }
        Ok(())
    }

    pub(crate) fn home_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let n = self.home_rows().len();
        if self.home.editing {
            match key.code {
                KeyCode::Esc => self.home.editing = false,
                KeyCode::Enter => self.home_enter(),
                KeyCode::Backspace => {
                    if self.home.query.pop().is_none() {
                        self.home.editing = false;
                    }
                    self.home.sel = 0;
                }
                KeyCode::Down => self.home.sel = (self.home.sel + 1).min(n.saturating_sub(1)),
                KeyCode::Up => self.home.sel = self.home.sel.saturating_sub(1),
                KeyCode::Tab => self.next_home_tab(1),
                KeyCode::Char(c) if !ctrl => {
                    self.home.query.push(c);
                    self.home.sel = 0;
                }
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.home.sel = (self.home.sel + 1).min(n.saturating_sub(1)),
            KeyCode::Char('k') | KeyCode::Up => self.home.sel = self.home.sel.saturating_sub(1),
            KeyCode::PageDown => self.home.sel = (self.home.sel + 10).min(n.saturating_sub(1)),
            KeyCode::PageUp => self.home.sel = self.home.sel.saturating_sub(10),
            KeyCode::Char('g') | KeyCode::Home => self.home.sel = 0,
            KeyCode::Char('G') | KeyCode::End => self.home.sel = n.saturating_sub(1),
            KeyCode::Tab => self.next_home_tab(1),
            KeyCode::BackTab => self.next_home_tab(-1),
            KeyCode::Char('/') => self.home.editing = true,
            KeyCode::Esc if !self.home.query.is_empty() => {
                self.home.query.clear();
                self.home.sel = 0;
            }
            KeyCode::Enter => self.home_enter(),
            KeyCode::Char('c') | KeyCode::Esc => self.continue_reading(),
            KeyCode::Char('J') => self.open_journey(),
            KeyCode::Char('R') => self.start_review(),
            KeyCode::Char('s') => self.open_search(),
            KeyCode::Char(',') => self.open_settings(),
            KeyCode::Char(':') => self.open_palette(""),
            KeyCode::Char('?') => self.overlay = Overlay::Help(HelpState::default()),
            KeyCode::Char('q') => self.quit = true,
            _ => {}
        }
    }

    fn next_home_tab(&mut self, d: i32) {
        let i = HomeTab::ALL.iter().position(|t| *t == self.home.tab).unwrap_or(0) as i32;
        self.home.tab = HomeTab::ALL[(i + d).rem_euclid(HomeTab::ALL.len() as i32) as usize];
        self.home.sel = 0;
    }

    fn home_enter(&mut self) {
        self.home.editing = false;
        // A place typed in full (2:255, p 42, j 30) goes there.
        if let Some(target @ (Target::Ayah(_) | Target::Page(_) | Target::Juz(_))) = parse_target(&self.home.query) {
            match self.go_to(&target) {
                Ok(()) => self.mode = Mode::Reader,
                Err(e) => self.fail(e),
            }
            return;
        }
        let rows = self.home_rows();
        let result = match rows.get(self.home.sel) {
            Some(row) => self.open_home_row(&row.clone()),
            // Nothing in the list: perhaps a place, such as 2:255 or p 42.
            None => match parse_target(&self.home.query) {
                Some(target) => self.go_to(&target).map(|_| {
                    if self.mode == Mode::Home {
                        self.mode = Mode::Reader;
                    }
                }),
                None if self.home.query.is_empty() => Ok(()),
                None => {
                    self.say(format!("nothing called \"{}\"", self.home.query));
                    Ok(())
                }
            },
        };
        if let Err(e) = result {
            self.fail(e);
        }
    }

    /// A click on a row of the home list: select it, or open it when it
    /// already is.
    pub(crate) fn click_home_row(&mut self, i: usize) {
        if self.home.sel == i {
            self.home_enter();
        } else {
            self.home.sel = i;
        }
    }
}
