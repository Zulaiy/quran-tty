//! Reciting: the reader recites, the page follows.
//!
//! The listening itself happens outside the app (see `crate::recite`); the
//! app asks for it through effects and is told what was heard.

use quran_tty_core::{AyahRef, WordKind};

use super::{App, Effect};
use crate::recite::{Event, Place, Verdict};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ReciteState {
    #[default]
    Off,
    /// The recogniser is loading.
    Starting,
    /// Listening, not yet sure where the reciter is.
    Listening,
    /// Following word by word.
    Following,
    /// Was following, lost the place.
    Lost,
    /// Recording stopped; the recogniser is settling what it heard.
    Finishing,
}

/// Something the recogniser heard go wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mistake {
    /// The recogniser's name for this finding; later news about it carries
    /// the same id.
    pub id: String,
    pub at: AyahRef,
    /// Position in the ayah, 1-based.
    pub word: u16,
    /// `wrong_word`, `omitted_word`, `added_word` or `skipped_passage`.
    pub class: String,
    /// False while the recogniser only suspects it.
    pub confirmed: bool,
    /// Words to mark on the page.
    pub word_ids: Vec<u32>,
}

impl Mistake {
    /// "skipped", "wrong word", …
    pub fn label(&self) -> &str {
        match self.class.as_str() {
            "wrong_word" => "wrong word",
            "omitted_word" => "missed word",
            "added_word" => "extra word",
            "skipped_passage" => "skipped",
            other => other,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Recite {
    pub state: ReciteState,
    /// The last word heard with confidence.
    pub heard: Option<(AyahRef, u16)>,
    /// Kept after stopping, until the next start.
    pub mistakes: Vec<Mistake>,
    /// While loading: what, and how far along.
    pub loading: Option<(String, f32)>,
    /// A declared passage (surah, first ayah, last ayah): a memorisation
    /// test rather than "find me".
    pub passage: Option<(u16, u16, u16)>,
    /// What records, once known.
    pub mic: String,
    /// The place has been found at least once this session.
    found: bool,
}

impl Recite {
    pub fn active(&self) -> bool {
        self.state != ReciteState::Off
    }

    pub fn confirmed(&self) -> usize {
        self.mistakes.iter().filter(|m| m.confirmed).count()
    }
}

impl App {
    /// `r`: start listening to the reader, or stop.
    pub(crate) fn toggle_recite(&mut self) {
        match self.recite.state {
            ReciteState::Off => self.start_recite(None),
            ReciteState::Finishing => {}
            _ => self.stop_recite(),
        }
    }

    /// `:recite test`: the reader declares they will recite from the
    /// selected ayah to the end of its surah, from memory.
    pub(crate) fn start_recite_test(&mut self) {
        let last = self.surah(self.cur.surah).map_or(self.cur.ayah, |s| s.ayah_count);
        if self.recite.active() {
            self.stop_recite();
            self.say("stopping; start the test again in a moment");
            return;
        }
        self.start_recite(Some((self.cur.surah, self.cur.ayah, last)));
    }

    fn start_recite(&mut self, passage: Option<(u16, u16, u16)>) {
        // One thing at a time uses the reader's ears.
        self.stop_playing();
        self.recite = Recite { state: ReciteState::Starting, passage, ..Recite::default() };
        self.effects.push(Effect::StartRecite { passage });
    }

    pub(crate) fn stop_recite(&mut self) {
        if self.recite.active() && self.recite.state != ReciteState::Finishing {
            self.recite.state = ReciteState::Finishing;
            self.effects.push(Effect::StopRecite);
        }
    }

    /// The microphone and the recogniser are running.
    pub fn recite_started(&mut self, mic: String) {
        self.recite.mic = mic;
    }

    /// Listening could not start, or broke.
    pub fn recite_failed(&mut self, error: impl std::fmt::Display) {
        self.recite.state = ReciteState::Off;
        self.recite.heard = None;
        self.fail(format!("cannot listen: {error}"));
    }

    /// News from the recogniser.
    pub fn recite_event(&mut self, event: Event) {
        if !self.recite.active() {
            return;
        }
        match event {
            Event::Progress { stage, fraction } => self.recite.loading = Some((stage, fraction)),
            Event::Ready { .. } => {
                self.recite.loading = None;
                if self.recite.state == ReciteState::Starting {
                    self.recite.state = ReciteState::Listening;
                }
            }
            Event::Position { place, at, word } => {
                self.recite_position(place, at, word);
                // Hifz uncovers what was said.
                self.hifz_follow();
            }
            Event::Check { id, verdict, class, at, word } => self.recite_check(id, verdict, class, at, word),
            Event::End { .. } => {
                let n = self.recite.confirmed();
                self.recite.state = ReciteState::Off;
                self.recite.heard = None;
                self.say(match (self.recite.found, n) {
                    (false, _) => "stopped listening: the recitation was not recognised".to_string(),
                    (true, 0) => "stopped listening: no mistakes heard".to_string(),
                    (true, 1) => "stopped listening: 1 mistake heard".to_string(),
                    (true, n) => format!("stopped listening: {n} mistakes heard"),
                });
            }
            Event::Error(msg) => self.recite_failed(msg),
            Event::Closed => {
                // Normal after `End`; anything else is the helper dying.
                if self.recite.active() {
                    self.recite_failed("the recogniser stopped unexpectedly");
                }
            }
        }
    }

    fn recite_position(&mut self, place: Place, at: AyahRef, word: u16) {
        // After recording stops the last sounds are still being judged;
        // the page stays where it is.
        if matches!(self.recite.state, ReciteState::Starting | ReciteState::Finishing) {
            return;
        }
        match place {
            Place::Locked if at.surah > 0 && word > 0 => {
                let first = !self.recite.found;
                self.recite.state = ReciteState::Following;
                self.recite.found = true;
                self.recite.heard = Some((at, word));
                if at != self.cur {
                    // Being found is a jump (ctrl-o goes back); following
                    // from ayah to ayah is not.
                    let moved = if first { self.jump(at) } else { self.goto(at) };
                    if let Err(e) = moved {
                        self.fail(e);
                        return;
                    }
                }
                self.word = word.saturating_sub(1) as usize;
            }
            Place::Lost => {
                self.recite.state = ReciteState::Lost;
                self.recite.heard = None;
            }
            Place::Acquiring if !self.recite.found => self.recite.state = ReciteState::Listening,
            // Unsure between places: wait where we are.
            _ => {}
        }
    }

    fn recite_check(&mut self, id: String, verdict: Verdict, class: String, at: AyahRef, word: u16) {
        let existing = self.recite.mistakes.iter().position(|m| m.id == id);
        match verdict {
            Verdict::Resolved | Verdict::Uncertain => {
                if let Some(i) = existing {
                    self.recite.mistakes.remove(i);
                }
            }
            Verdict::Suspected | Verdict::Confirmed => {
                let confirmed = verdict == Verdict::Confirmed;
                if let Some(i) = existing {
                    self.recite.mistakes[i].confirmed |= confirmed;
                    return;
                }
                if at.surah == 0 {
                    return;
                }
                let words = self.words_of(at).map(|w| w.as_ref().clone()).unwrap_or_default();
                let real = words.iter().filter(|w| w.word.kind == WordKind::Word);
                // A skipped passage is marked from its first word to the
                // end of that ayah; anything else is the one word.
                let word_ids = if class == "skipped_passage" {
                    real.filter(|w| w.word.position >= word.max(1)).map(|w| w.word.id).collect()
                } else {
                    real.filter(|w| w.word.position == word).map(|w| w.word.id).collect()
                };
                self.recite.mistakes.push(Mistake { id, at, word, class, confirmed, word_ids });
            }
        }
    }

    /// Id of the word the reader was last heard saying, when it is in the
    /// selected ayah.
    pub(crate) fn heard_word_id(&mut self) -> Option<u32> {
        let (at, position) = self.recite.heard?;
        if at != self.cur || self.recite.state != ReciteState::Following {
            return None;
        }
        let words = self.words_of(at).ok()?;
        words.iter().find(|w| w.word.kind == WordKind::Word && w.word.position == position).map(|w| w.word.id)
    }

    /// What the status bar says while reciting.
    pub fn recite_label(&self) -> Option<String> {
        let r = &self.recite;
        let mut s = match r.state {
            ReciteState::Off => return None,
            ReciteState::Starting => match &r.loading {
                Some((stage, f)) if stage == "model" && *f < 1.0 => {
                    format!("… fetching the model {:.0}%", f * 100.0)
                }
                _ => "… loading the recogniser".to_string(),
            },
            ReciteState::Listening => "● listening: recite, and quran-tty will find you".to_string(),
            ReciteState::Following => match r.heard {
                Some((at, word)) => format!("● following {at} · word {word}"),
                None => "● following".to_string(),
            },
            ReciteState::Lost => "● lost the place: keep reciting".to_string(),
            ReciteState::Finishing => "… finishing".to_string(),
        };
        if let Some((surah, from, to)) = r.passage {
            s.push_str(&format!(" · test {surah}:{from}–{to}"));
        }
        match r.confirmed() {
            0 => {}
            1 => s.push_str(" · 1 mistake"),
            n => s.push_str(&format!(" · {n} mistakes")),
        }
        Some(s)
    }
}
