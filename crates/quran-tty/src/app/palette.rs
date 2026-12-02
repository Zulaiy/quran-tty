//! The `:` jump palette: what its rows are and what its keys do.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use quran_tty_core::{AyahRef, Revelation, Surah};

use super::{App, Overlay};
use crate::jump::{self, Command, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    GoTo,
    Surahs,
    Commands,
}

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Section::GoTo => "GO TO",
            Section::Surahs => "SURAHS",
            Section::Commands => "COMMANDS",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Go(Target),
    Run(Command),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteRow {
    pub section: Section,
    pub action: Action,
    /// Surah number column.
    pub number: String,
    pub title: String,
    pub detail: String,
    /// Right-hand column ("110 ayahs · Meccan").
    pub meta: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Palette {
    pub input: String,
    pub sel: usize,
    pub rows: Vec<PaletteRow>,
    /// Why the input leads nowhere ("no ayah 2:300 …").
    pub error: Option<String>,
}

pub fn revelation_name(r: Revelation) -> &'static str {
    match r {
        Revelation::Meccan => "Meccan",
        Revelation::Medinan => "Medinan",
    }
}

fn surah_row(s: &Surah) -> PaletteRow {
    PaletteRow {
        section: Section::Surahs,
        action: Action::Go(Target::Surah(s.number)),
        number: s.number.to_string(),
        title: s.name_translit.clone(),
        detail: s.name_en.clone(),
        meta: format!("{} ayahs · {}", s.ayah_count, revelation_name(s.revelation)),
    }
}

fn command_row(name: &str, about: &str, cmd: Command) -> PaletteRow {
    PaletteRow {
        section: Section::Commands,
        action: Action::Run(cmd),
        number: String::new(),
        title: format!(":{name}"),
        detail: about.to_string(),
        meta: String::new(),
    }
}

impl App {
    pub(crate) fn open_palette(&mut self, input: &str) {
        let mut p = Palette { input: input.to_string(), ..Default::default() };
        self.fill_palette(&mut p);
        self.overlay = Overlay::Palette(p);
    }

    /// Work out the rows for the current input.
    pub(crate) fn fill_palette(&mut self, p: &mut Palette) {
        let input = p.input.trim().to_string();
        let mut rows: Vec<PaletteRow> = Vec::new();
        let mut error = None;

        match jump::parse_target(&input) {
            Some(Target::Surah(n)) => match self.surah(n) {
                Some(s) => rows.push(surah_row(s)),
                None => error = self.check(AyahRef::new(n, 1)).err().map(|e| e.to_string()),
            },
            Some(Target::Ayah(at)) => match self.check(at) {
                Ok(()) => {
                    let s = self.surah(at.surah).cloned();
                    let page = self.store.page_of(at).ok();
                    rows.push(PaletteRow {
                        section: Section::GoTo,
                        action: Action::Go(Target::Ayah(at)),
                        number: String::new(),
                        title: at.to_string(),
                        detail: s.map_or(String::new(), |s| {
                            format!("{} · ayah {} of {}", s.name_translit, at.ayah, s.ayah_count)
                        }),
                        meta: page.map_or(String::new(), |p| format!("page {p}")),
                    });
                }
                Err(e) => error = Some(e.to_string()),
            },
            Some(Target::Page(n)) => {
                if n >= 1 && n <= self.info.pages as u32 {
                    rows.push(PaletteRow {
                        section: Section::GoTo,
                        action: Action::Go(Target::Page(n)),
                        number: String::new(),
                        title: format!("page {n}"),
                        detail: format!("of {}", self.info.pages),
                        meta: String::new(),
                    });
                } else {
                    error = Some(format!("no page {n} (1–{})", self.info.pages));
                }
            }
            Some(Target::Juz(n)) => match self.juz_start(n) {
                Ok((page, at)) => rows.push(PaletteRow {
                    section: Section::GoTo,
                    action: Action::Go(Target::Juz(n)),
                    number: String::new(),
                    title: format!("juz {n}"),
                    detail: format!("starts at {at} · {}", self.surah_name(at.surah)),
                    meta: format!("page {page}"),
                }),
                Err(e) => error = Some(e.to_string()),
            },
            Some(Target::Search(q)) => rows.push(PaletteRow {
                section: Section::GoTo,
                action: Action::Go(Target::Search(q.clone())),
                number: String::new(),
                title: format!("/{q}"),
                detail: "search text".to_string(),
                meta: String::new(),
            }),
            None => {}
        }

        // A fully typed command goes above the surahs so Enter runs it.
        let had_target = !rows.is_empty() || error.is_some();
        let typed = jump::parse_command(&input);
        let exact = match &typed {
            Some(Ok(cmd)) => Some(cmd.clone()),
            _ => None,
        };
        if let Some(cmd) = &exact {
            let name = input.trim_start_matches(':').trim().to_string();
            let about = jump::COMMANDS
                .iter()
                .find(|(n, _)| jump::parse_command(n).and_then(|r| r.ok()).as_ref() == Some(cmd))
                .map_or("", |c| c.1);
            rows.push(command_row(&name, about, cmd.clone()));
        }

        if !had_target {
            let is_command_like = input.starts_with(':') || matches!(typed, Some(Err(_)));
            if !is_command_like {
                for i in jump::fuzzy_surahs(&self.surahs, &input) {
                    rows.push(surah_row(&self.surahs[i]));
                }
            }
            let needle = input.trim_start_matches(':').trim().to_lowercase();
            for (name, about) in jump::COMMANDS {
                if name.starts_with(&needle) || (needle.len() >= 2 && name.contains(&needle)) {
                    match jump::parse_command(name) {
                        Some(Ok(cmd)) if Some(&cmd) != exact.as_ref() => {
                            rows.push(command_row(name, about, cmd));
                        }
                        _ => {}
                    }
                }
            }
        }
        if rows.is_empty() && error.is_none() && !input.is_empty() {
            error = Some(match typed {
                Some(Err(usage)) => usage,
                _ => format!("nothing matches \"{input}\""),
            });
        }
        p.sel = p.sel.min(rows.len().saturating_sub(1));
        p.rows = rows;
        p.error = error;
    }

    /// Keys of the palette. Returns whether it stays open.
    pub(crate) fn palette_key(&mut self, p: &mut Palette, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let before = p.input.clone();
        match (key.code, ctrl) {
            (KeyCode::Esc, _) => return false,
            (KeyCode::Enter, _) => {
                let Some(row) = p.rows.get(p.sel).cloned() else {
                    if let Some(e) = &p.error {
                        self.fail(e.clone());
                    }
                    return !p.input.is_empty();
                };
                match &row.action {
                    Action::Go(target) => {
                        if let Err(e) = self.go_to(target) {
                            self.fail(e);
                        } else if !matches!(target, Target::Search(_)) && self.mode == super::Mode::Search {
                            // Jumping from the search screen opens the reader.
                            self.mode = super::Mode::Reader;
                        }
                    }
                    Action::Run(cmd) => self.run_command(cmd),
                }
                return false;
            }
            (KeyCode::Down | KeyCode::Tab, _) | (KeyCode::Char('n' | 'j'), true) => {
                if !p.rows.is_empty() {
                    p.sel = (p.sel + 1) % p.rows.len();
                }
            }
            (KeyCode::Up | KeyCode::BackTab, _) | (KeyCode::Char('p' | 'k'), true) => {
                if !p.rows.is_empty() {
                    p.sel = (p.sel + p.rows.len() - 1) % p.rows.len();
                }
            }
            (KeyCode::PageDown, _) => p.sel = (p.sel + 10).min(p.rows.len().saturating_sub(1)),
            (KeyCode::PageUp, _) => p.sel = p.sel.saturating_sub(10),
            (KeyCode::Backspace, _) => {
                if p.input.pop().is_none() {
                    return false;
                }
            }
            (KeyCode::Char('u'), true) => p.input.clear(),
            (KeyCode::Char('w'), true) => {
                let trimmed = p.input.trim_end();
                let cut = trimmed.rfind(char::is_whitespace).map_or(0, |i| i + 1);
                p.input.truncate(cut);
            }
            (KeyCode::Char(c), false) => p.input.push(c),
            _ => {}
        }
        if p.input != before {
            p.sel = 0;
            self.fill_palette(p);
        }
        true
    }
}
