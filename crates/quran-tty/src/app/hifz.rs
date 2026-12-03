//! Hifz (`H`): the page hides the words the reader should know. They come
//! back one by one, as the reader says them (with `r`) or uncovers them
//! (`space` when known, `x` when missed). A finished ayah is graded and
//! comes back for review on a spaced schedule; `R` on the home screen, or
//! `:review`, goes to the first ayah due.

use quran_tty_core::{AyahRef, WordKind};

use super::{App, Effect, Mode};
use crate::progress::Memo;

/// How much of a hidden word shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HintLevel {
    /// Hifz is off: the page is whole.
    #[default]
    Off,
    /// Hidden words are covered entirely.
    Hidden,
    /// The first letter of each hidden word shows.
    FirstLetter,
}

impl HintLevel {
    pub fn name(self) -> &'static str {
        match self {
            HintLevel::Off => "off",
            HintLevel::Hidden => "hidden",
            HintLevel::FirstLetter => "first letter",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hifz {
    pub level: HintLevel,
    /// The ayah being recited from memory.
    pub at: Option<AyahRef>,
    /// Words of it uncovered so far.
    pub shown: usize,
    /// Words of it missed so far.
    pub slips: u8,
    /// Ids of the words missed on this page, to mark them.
    pub missed: Vec<u32>,
}

impl Hifz {
    pub fn on(&self) -> bool {
        self.level != HintLevel::Off
    }
}

/// How a word on the page shows while hifz is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    Whole,
    /// All but the first letter (the right-hand part of the word).
    AllButFirst,
}

impl App {
    /// `H`: hidden, then first letters, then off.
    pub(crate) fn cycle_hifz(&mut self) {
        self.hifz.level = match self.hifz.level {
            HintLevel::Off => HintLevel::Hidden,
            HintLevel::Hidden => HintLevel::FirstLetter,
            HintLevel::FirstLetter => HintLevel::Off,
        };
        if self.hifz.on() {
            if self.mode != Mode::Reader {
                self.mode = Mode::Reader;
            }
            if self.hifz.at != Some(self.cur) {
                self.hifz_restart();
            }
            self.say(format!(
                "hifz: {} · space a word you know, x one you missed, ↵ the rest · H for {}",
                self.hifz.level.name(),
                if self.hifz.level == HintLevel::Hidden { "first letters" } else { "the whole page" }
            ));
        } else {
            self.hifz.missed.clear();
            self.say("hifz off");
        }
    }

    /// `esc` in hifz: the whole page again.
    pub(crate) fn cycle_hifz_off(&mut self) {
        self.hifz.level = HintLevel::Off;
        self.hifz.missed.clear();
        self.say("hifz off");
    }

    /// Begin the selected ayah from nothing.
    fn hifz_restart(&mut self) {
        self.hifz.at = Some(self.cur);
        self.hifz.shown = 0;
        self.hifz.slips = 0;
    }

    /// After any move: a new ayah starts hidden.
    pub(crate) fn hifz_follow(&mut self) {
        if !self.hifz.on() {
            return;
        }
        // What the reader recites uncovers the words as they are said.
        if let Some((at, position)) = self.recite.heard {
            if Some(at) == self.hifz.at {
                self.hifz.shown = self.hifz.shown.max(position as usize);
            } else if self.hifz.at.is_some_and(|h| at > h) {
                self.hifz_finish();
                self.hifz.at = Some(at);
                self.hifz.shown = position as usize;
                self.hifz.slips = 0;
            }
        }
        if self.hifz.at != Some(self.cur) {
            // Marks of missed words go with their page.
            let old_page = self.hifz.at.and_then(|h| self.page_of_hifz(h));
            if old_page != Some(self.page) {
                self.hifz.missed.clear();
            }
            self.hifz_restart();
        }
    }

    fn page_of_hifz(&self, at: AyahRef) -> Option<quran_tty_core::PageNo> {
        self.store.page_of(at).ok()
    }

    /// `space` (known) or `x` (missed): uncover the next word.
    pub(crate) fn hifz_reveal(&mut self, missed: bool) {
        let at = self.cur;
        let n = self.word_count(at);
        if self.hifz.shown >= n {
            return self.hifz_next();
        }
        if missed {
            self.hifz.slips = self.hifz.slips.saturating_add(1);
            if let Some(id) = self.word_id(at, self.hifz.shown) {
                self.hifz.missed.push(id);
            }
        }
        self.hifz.shown += 1;
        if self.hifz.shown >= n {
            self.hifz_finish();
        }
    }

    /// `↵`: uncover the rest of the ayah, counted as missed.
    pub(crate) fn hifz_reveal_rest(&mut self) {
        let n = self.word_count(self.cur);
        if self.hifz.shown >= n {
            return self.hifz_next();
        }
        while self.hifz.shown < n {
            self.hifz_reveal(true);
        }
    }

    /// The whole ayah is uncovered: grade it and say when it comes back.
    fn hifz_finish(&mut self) {
        let Some(at) = self.hifz.at else { return };
        let heard = self.recite.mistakes.iter().filter(|m| m.at == at && m.confirmed).count() as u8;
        let slips = self.hifz.slips.saturating_add(heard);
        let memo = Memo::reviewed(self.progress.hifz.get(&at).copied(), self.today, slips);
        self.progress.hifz.insert(at, memo);
        self.effects.push(Effect::Save);
        self.say(match (slips, memo.interval) {
            (0, 1) => format!("{at} solid · again tomorrow · space for the next ayah"),
            (0, d) => format!("{at} solid · again in {d} days · space for the next ayah"),
            (1, _) => format!("{at}: 1 slip · again tomorrow · space for the next ayah"),
            (s, _) => format!("{at}: {s} slips · again tomorrow · space for the next ayah"),
        });
    }

    /// On to the next ayah, hidden.
    fn hifz_next(&mut self) {
        match self.next_ayah(self.cur) {
            Some(next) => {
                if let Err(e) = self.goto(next) {
                    self.fail(e);
                }
                self.hifz_follow();
            }
            None => self.say("end of the mushaf"),
        }
    }

    /// The id of the n-th real word of an ayah.
    fn word_id(&mut self, at: AyahRef, n: usize) -> Option<u32> {
        let words = self.words_of(at).ok()?;
        words.iter().filter(|w| w.word.kind == WordKind::Word).nth(n).map(|w| w.word.id)
    }

    /// How each hidden word on the page in view is covered.
    pub fn hifz_covers(&mut self, page: quran_tty_core::PageNo) -> Vec<(u32, Cover)> {
        let Some(at) = self.hifz.at.filter(|_| self.hifz.on()) else { return Vec::new() };
        let cover = if self.hifz.level == HintLevel::FirstLetter { Cover::AllButFirst } else { Cover::Whole };
        let Ok(page) = self.page_data(page) else { return Vec::new() };
        page.lines
            .iter()
            .flat_map(|l| l.words.iter())
            .filter(|w| w.kind == WordKind::Word)
            .filter(|w| w.at > at || (w.at == at && (w.position as usize) > self.hifz.shown))
            .map(|w| (w.id, cover))
            .collect()
    }

    /// `R` on the home screen, `:review`: the first ayah due for review.
    pub(crate) fn start_review(&mut self) {
        let due = self.progress.due(self.today).map(|(at, _)| *at).next();
        match due {
            Some(at) => {
                if let Err(e) = self.jump(at) {
                    return self.fail(e);
                }
                self.mode = Mode::Reader;
                if !self.hifz.on() {
                    self.hifz.level = HintLevel::Hidden;
                }
                self.hifz_restart();
                let n = self.progress.due(self.today).count();
                self.say(format!("review: {n} ayah{} due · space a word you know, x one you missed", if n == 1 { "" } else { "s" }));
            }
            None => self.say("nothing due for review · H on any page starts hifz"),
        }
    }

    /// What the status bar says while hifz is on.
    pub fn hifz_label(&mut self) -> Option<String> {
        if !self.hifz.on() {
            return None;
        }
        let n = self.word_count(self.cur);
        let mut s = format!("{} · {} of {n} words", self.cur, self.hifz.shown.min(n));
        match self.hifz.slips {
            0 => {}
            1 => s.push_str(" · 1 slip"),
            k => s.push_str(&format!(" · {k} slips")),
        }
        let due = self.progress.due(self.today).count();
        if due > 0 {
            s.push_str(&format!(" · {due} due"));
        }
        Some(s)
    }
}
