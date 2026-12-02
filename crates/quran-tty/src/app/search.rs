//! Search: state and keys. The store does the matching.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use quran_tty_core::{Result, SearchHit, SearchScope};

use super::{App, HelpState, Mode, Overlay, Pending};

/// Most hits asked of the store.
pub const SEARCH_LIMIT: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchState {
    pub query: String,
    pub scope: SearchScope,
    pub hits: Vec<SearchHit>,
    pub sel: usize,
    /// The query line has the keyboard (typing edits it).
    pub editing: bool,
    /// Query and scope that produced `hits`.
    pub ran: Option<(String, SearchScope)>,
    pub error: Option<String>,
    /// Where `esc` returns to.
    pub back_to: Mode,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            query: String::new(),
            scope: SearchScope::Translation,
            hits: Vec::new(),
            sel: 0,
            editing: false,
            ran: None,
            error: None,
            back_to: Mode::Reader,
        }
    }
}

impl SearchState {
    /// The searched text changed (another primary translation): forget the
    /// results so the next search runs afresh.
    pub fn invalidate(&mut self) {
        self.hits.clear();
        self.sel = 0;
        self.ran = None;
        self.error = None;
    }

    /// The store returned as many hits as were asked for; there may be more.
    pub fn capped(&self) -> bool {
        self.hits.len() >= SEARCH_LIMIT
    }
}

impl App {
    pub(crate) fn open_search(&mut self) {
        if self.mode != Mode::Search {
            self.search.back_to = self.mode;
            self.search.query.clear();
        }
        self.mode = Mode::Search;
        self.search.editing = true;
        self.pending = Pending::None;
        self.count = None;
    }

    fn close_search(&mut self) {
        self.mode = self.search.back_to;
        self.search.editing = false;
    }

    /// Ask the store, unless these results are already on screen.
    pub(crate) fn run_search(&mut self) {
        let query = self.search.query.trim().to_string();
        let wanted = (query.clone(), self.search.scope);
        if self.search.ran.as_ref() == Some(&wanted) {
            return;
        }
        if query.is_empty() {
            self.search.hits.clear();
            self.search.sel = 0;
            self.search.ran = None;
            self.search.error = None;
            return;
        }
        match self.store.search(&query, self.search.scope, SEARCH_LIMIT) {
            Ok(hits) => {
                self.search.hits = hits;
                self.search.error = None;
            }
            Err(e) => {
                self.search.hits.clear();
                self.search.error = Some(e.to_string());
            }
        }
        self.search.sel = 0;
        self.search.ran = Some(wanted);
    }

    fn toggle_scope(&mut self) {
        self.search.scope = match self.search.scope {
            SearchScope::Translation => SearchScope::Arabic,
            SearchScope::Arabic => SearchScope::Translation,
        };
        self.run_search();
    }

    fn move_hit(&mut self, delta: i64) {
        let n = self.search.hits.len();
        if n == 0 {
            return;
        }
        let to = (self.search.sel as i64 + delta).clamp(0, n as i64 - 1);
        self.search.sel = to as usize;
    }

    /// `n` / `N` outside the search screen: go to the next / previous hit.
    pub(crate) fn next_hit(&mut self, delta: i64) -> Result<()> {
        let n = self.search.hits.len() as i64;
        if n == 0 {
            self.say("nothing searched yet: / starts a search");
            return Ok(());
        }
        // From a position that is not a hit, `n` goes to the first hit after it.
        let here = self.search.hits.get(self.search.sel).map(|h| h.at);
        let to = if here == Some(self.cur) {
            (self.search.sel as i64 + delta).rem_euclid(n)
        } else if delta > 0 {
            self.search.hits.iter().position(|h| h.at > self.cur).unwrap_or(0) as i64
        } else {
            self.search.hits.iter().rposition(|h| h.at < self.cur).unwrap_or(n as usize - 1) as i64
        };
        self.search.sel = to as usize;
        let at = self.search.hits[to as usize].at;
        self.jump(at)?;
        self.say(format!("match {} of {}", to + 1, n));
        Ok(())
    }

    fn open_hit(&mut self, mode: Mode) {
        let Some(hit) = self.search.hits.get(self.search.sel) else { return };
        let at = hit.at;
        match self.jump(at) {
            Ok(()) => {
                self.mode = mode;
                self.search.editing = false;
            }
            Err(e) => self.fail(e),
        }
    }

    pub(crate) fn search_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.search.editing {
            match (key.code, ctrl) {
                (KeyCode::Esc, _) => self.close_search(),
                (KeyCode::Enter, _) => {
                    self.run_search();
                    if self.search.hits.is_empty() {
                        if self.search.query.trim().is_empty() {
                            self.close_search();
                        } else if self.search.error.is_none() {
                            self.say(format!("no match for \"{}\"", self.search.query.trim()));
                        }
                    } else {
                        self.search.editing = false;
                    }
                }
                (KeyCode::Tab, _) => self.toggle_scope(),
                (KeyCode::Down, _) | (KeyCode::Char('n'), true) => self.move_hit(1),
                (KeyCode::Up, _) | (KeyCode::Char('p'), true) => self.move_hit(-1),
                (KeyCode::Backspace, _) => {
                    if self.search.query.pop().is_none() {
                        self.close_search();
                    } else {
                        self.live_search();
                    }
                }
                (KeyCode::Char('u'), true) => {
                    self.search.query.clear();
                }
                (KeyCode::Char('w'), true) => {
                    let trimmed = self.search.query.trim_end();
                    let cut = trimmed.rfind(char::is_whitespace).map_or(0, |i| i + 1);
                    self.search.query.truncate(cut);
                    self.live_search();
                }
                (KeyCode::Char(c), false) => {
                    self.search.query.push(c);
                    self.live_search();
                }
                _ => {}
            }
            return;
        }

        // The result list has the keyboard.
        if std::mem::take(&mut self.pending) == Pending::Mark {
            match key.code {
                KeyCode::Char(c) if c.is_ascii_alphabetic() && !ctrl => self.set_mark(c),
                _ => self.say("mark cancelled"),
            }
            return;
        }
        match (key.code, ctrl) {
            (KeyCode::Esc | KeyCode::Char('q'), false) => self.close_search(),
            (KeyCode::Char('j' | 'n') | KeyCode::Down, false) => self.move_hit(1),
            (KeyCode::Char('k' | 'N') | KeyCode::Up, false) => self.move_hit(-1),
            (KeyCode::PageDown, _) | (KeyCode::Char('d'), true) => self.move_hit(5),
            (KeyCode::PageUp, _) | (KeyCode::Char('u'), true) => self.move_hit(-5),
            (KeyCode::Char('g') | KeyCode::Home, false) => self.search.sel = 0,
            (KeyCode::Char('G') | KeyCode::End, false) => {
                self.search.sel = self.search.hits.len().saturating_sub(1)
            }
            (KeyCode::Enter, _) => self.open_hit(Mode::Reader),
            (KeyCode::Char('v'), false) => self.open_hit(Mode::Study),
            (KeyCode::Tab, _) => self.toggle_scope(),
            (KeyCode::Char('/' | 'i'), false) => self.search.editing = true,
            (KeyCode::Char(':'), false) => self.open_palette(""),
            (KeyCode::Char('?'), false) => self.overlay = Overlay::Help(HelpState::default()),
            (KeyCode::Char('m'), false) => {
                if self.search.hits.is_empty() {
                    self.say("no result to mark");
                } else {
                    self.pending = Pending::Mark;
                    self.say(format!("mark {}: type a letter", self.target_ayah()));
                }
            }
            (KeyCode::Char('y'), false) => self.copy_ref(),
            (KeyCode::Char('Y'), false) => {
                if let Err(e) = self.copy_text() {
                    self.fail(e);
                }
            }
            (KeyCode::Char('c'), false) => self.theme = self.theme.toggled(),
            (KeyCode::Char('+' | '='), false) => self.resize_arabic(1),
            (KeyCode::Char('-' | '_' | '−'), false) => self.resize_arabic(-1),
            _ => {}
        }
    }

    /// Search as the query is typed, once it is long enough to mean something.
    fn live_search(&mut self) {
        if self.search.query.trim().chars().count() >= 2 {
            self.run_search();
        }
    }
}
