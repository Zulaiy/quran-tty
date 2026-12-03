//! The word lens (`w` / `b` on the page, or a click on a word of the
//! selected ayah): one word's transliteration and meaning, and the other
//! ayahs where the same word is found, beside the page.

use std::rc::Rc;

use quran_tty_core::{AyahRef, SearchScope, WordInfo, WordKind};

use super::App;

/// Other ayahs listed at most.
pub const LENS_PLACES: usize = 40;

/// Where else a word is found, kept for the word it was looked up for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LensPlaces {
    pub word_id: u32,
    pub places: Vec<AyahRef>,
    /// All the places, before the list was cut to [`LENS_PLACES`].
    pub total: usize,
}

impl App {
    /// `w` / `b` on the page: open the lens, or step to the next word.
    pub(crate) fn lens_step(&mut self, delta: i64) -> quran_tty_core::Result<()> {
        if !self.lens {
            self.lens = true;
            if delta < 0 {
                self.word = self.word_count(self.cur).saturating_sub(1);
            } else {
                self.word = 0;
            }
            return Ok(());
        }
        self.step_word(delta)
    }

    pub(crate) fn close_lens(&mut self) {
        self.lens = false;
    }

    /// The word in the lens.
    pub fn lens_word(&mut self) -> Option<WordInfo> {
        let words = self.words_of(self.cur).ok()?;
        words.iter().filter(|w| w.word.kind == WordKind::Word).nth(self.word).cloned()
    }

    /// Other ayahs with the same word (diacritics and letter variants
    /// folded, as the Arabic search does), the lens's ayah left out.
    pub fn lens_places(&mut self) -> Rc<LensPlaces> {
        let Some(word) = self.lens_word() else { return Rc::default() };
        if let Some(found) = &self.lens_cache {
            if found.word_id == word.word.id {
                return found.clone();
            }
        }
        let hits = self.store.search(&word.word.text, SearchScope::Arabic, 500).unwrap_or_default();
        let others: Vec<AyahRef> = hits.iter().map(|h| h.at).filter(|at| *at != self.cur).collect();
        let found = Rc::new(LensPlaces {
            word_id: word.word.id,
            total: others.len(),
            places: others.into_iter().take(LENS_PLACES).collect(),
        });
        self.lens_cache = Some(found.clone());
        found
    }

    /// The index of a word, by id, among the real words of `at`.
    pub(crate) fn word_index(&mut self, at: AyahRef, id: u32) -> Option<usize> {
        let words = self.words_of(at).ok()?;
        words.iter().filter(|w| w.word.kind == WordKind::Word).position(|w| w.word.id == id)
    }
}
