//! Listening: what plays, what happens when an ayah ends, and which word is
//! being recited. No sound is made here; the app asks for it through
//! effects and is told how playback is going.

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use quran_tty_core::{AyahRef, Result, WordKind};

use super::{App, Effect, Overlay};
use crate::listen::{self, Reciter, Segment};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PlayState {
    #[default]
    Stopped,
    /// Asked for; the file is being fetched or opened.
    Starting,
    Playing,
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Off,
    /// The same ayah again and again.
    Ayah,
}

impl Repeat {
    pub fn name(self) -> &'static str {
        match self {
            Repeat::Off => "off",
            Repeat::Ayah => "ayah",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listen {
    pub state: PlayState,
    /// The ayah being recited.
    pub at: AyahRef,
    pub segments: Vec<Segment>,
    pub pos_ms: u32,
    pub duration_s: Option<u32>,
    pub repeat: Repeat,
    /// Recitation id and reciter name.
    pub reciter: (u32, String),
    /// What is making the sound, once known.
    pub player: String,
    /// `[`: where a loop will start.
    pub loop_from: Option<AyahRef>,
    /// `]`: the ayahs played again and again, first and last.
    pub range: Option<(AyahRef, AyahRef)>,
    /// Times through the loop, counting the one playing.
    pub pass: u16,
}

impl Default for Listen {
    fn default() -> Self {
        Self {
            state: PlayState::Stopped,
            at: AyahRef::new(1, 1),
            segments: Vec::new(),
            pos_ms: 0,
            duration_s: None,
            repeat: Repeat::Off,
            reciter: (listen::DEFAULT_RECITER.0, listen::DEFAULT_RECITER.1.to_string()),
            player: String::new(),
            loop_from: None,
            range: None,
            pass: 0,
        }
    }
}

/// Playback speeds `<` and `>` step through, in hundredths.
pub const SPEEDS: [u16; 9] = [50, 60, 75, 85, 100, 115, 125, 150, 200];

impl Listen {
    pub fn active(&self) -> bool {
        self.state != PlayState::Stopped
    }
}

/// The "choose a reciter" popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reciters {
    pub sel: usize,
    pub items: Vec<Reciter>,
    /// `None` while loading; `Some(Err)` when the list could not be fetched.
    pub loaded: Option<std::result::Result<(), String>>,
}

impl App {
    /// `space`: start, pause or continue.
    pub(crate) fn toggle_play(&mut self) {
        match self.listen.state {
            PlayState::Stopped => self.start_playing(self.cur),
            PlayState::Starting => {}
            PlayState::Playing => {
                self.listen.state = PlayState::Paused;
                self.effects.push(Effect::PauseAudio);
            }
            PlayState::Paused if self.listen.at == self.cur => {
                self.listen.state = PlayState::Playing;
                self.effects.push(Effect::ResumeAudio);
            }
            PlayState::Paused => self.start_playing(self.cur),
        }
    }

    fn start_playing(&mut self, at: AyahRef) {
        // The microphone would hear the reciter instead of the reader.
        self.stop_recite();
        self.listen.state = PlayState::Starting;
        self.listen.at = at;
        self.listen.segments.clear();
        self.listen.pos_ms = 0;
        self.effects.push(Effect::PlayAyah { recitation: self.listen.reciter.0, at });
    }

    pub(crate) fn stop_playing(&mut self) {
        if self.listen.active() {
            self.listen.state = PlayState::Stopped;
            self.effects.push(Effect::StopAudio);
        }
    }

    pub(crate) fn cycle_repeat(&mut self) {
        self.listen.repeat = match self.listen.repeat {
            Repeat::Off => Repeat::Ayah,
            Repeat::Ayah => Repeat::Off,
        };
        self.say(match self.listen.repeat {
            Repeat::Off => "repeat off: recitation moves on to the next ayah",
            Repeat::Ayah => "repeat ayah: the same ayah until you move",
        });
    }

    /// After a key: if the reader moved to another ayah while listening,
    /// the recitation follows.
    pub(crate) fn follow_selection(&mut self) {
        if self.listen.at == self.cur {
            return;
        }
        match self.listen.state {
            PlayState::Playing | PlayState::Starting => self.start_playing(self.cur),
            PlayState::Paused => self.stop_playing(),
            PlayState::Stopped => {}
        }
    }

    /// The file for `at` is playing.
    pub fn audio_started(&mut self, at: AyahRef, segments: Vec<Segment>, duration_s: Option<u32>, player: String) {
        // The reader may have moved on, or stopped, while it was fetched.
        if self.listen.state != PlayState::Starting || self.listen.at != at {
            return;
        }
        self.listen.state = PlayState::Playing;
        self.listen.segments = segments;
        self.listen.duration_s = duration_s;
        self.listen.pos_ms = 0;
        self.listen.player = player;
    }

    /// Playback is `pos_ms` into the file. Returns whether anything on
    /// screen changes because of it.
    pub fn audio_tick(&mut self, pos_ms: u32) -> bool {
        if self.listen.state != PlayState::Playing {
            return false;
        }
        let second_changed = pos_ms / 1000 != self.listen.pos_ms / 1000;
        self.listen.pos_ms = pos_ms;
        let before = self.word;
        if self.listen.at == self.cur {
            if let Some(index) = self.spoken_word_index() {
                self.word = index;
            }
        }
        second_changed || before != self.word
    }

    /// The file played to its end: repeat it, move on, or stop.
    pub fn audio_finished(&mut self) {
        if self.listen.state != PlayState::Playing {
            return;
        }
        let at = self.listen.at;
        if self.listen.repeat == Repeat::Ayah {
            return self.start_playing(at);
        }
        // The end of a loop: back to its start.
        if let Some((first, last)) = self.listen.range {
            if at == last {
                self.listen.pass = self.listen.pass.saturating_add(1);
                if self.cur == at {
                    if let Err(e) = self.goto(first) {
                        self.fail(e);
                    }
                }
                return self.start_playing(first);
            }
        }
        match self.next_ayah(at) {
            Some(next) => {
                // Follow along only if the reader is still on the ayah
                // that was playing.
                if self.cur == at {
                    if let Err(e) = self.goto(next) {
                        self.fail(e);
                    }
                }
                self.start_playing(next);
            }
            None => {
                self.listen.state = PlayState::Stopped;
                self.effects.push(Effect::StopAudio);
                self.say("end of the mushaf");
            }
        }
    }

    /// Something went wrong fetching or playing.
    pub fn audio_failed(&mut self, error: impl std::fmt::Display) {
        self.listen.state = PlayState::Stopped;
        self.fail(format!("cannot play {}: {error}", self.listen.at));
    }

    /// Position in the ayah (1-based, quran-tty's numbering) of the word being
    /// recited, if the timings say.
    pub fn spoken_position(&self) -> Option<u16> {
        if !matches!(self.listen.state, PlayState::Playing | PlayState::Paused) {
            return None;
        }
        listen::word_at(&self.listen.segments, self.listen.pos_ms).map(|p| listen::local_position(self.listen.at, p))
    }

    /// The same as an index among the ayah's real words (what the study
    /// view's word cursor counts in).
    fn spoken_word_index(&self) -> Option<usize> {
        self.spoken_position().map(|p| p.saturating_sub(1) as usize)
    }

    /// Id of the word being recited (by the reciter playing, or by the
    /// reader), when it is in the selected ayah.
    pub fn spoken_word_id(&mut self) -> Option<u32> {
        if let Some(id) = self.heard_word_id() {
            return Some(id);
        }
        let position = self.spoken_position()?;
        if self.listen.at != self.cur {
            return None;
        }
        let words = self.words_of(self.listen.at).ok()?;
        words.iter().find(|w| w.word.kind == WordKind::Word && w.word.position == position).map(|w| w.word.id)
    }

    /// What the status bar says while listening.
    pub fn listen_label(&self) -> Option<String> {
        let sign = match self.listen.state {
            PlayState::Stopped => return None,
            PlayState::Starting => "…",
            PlayState::Playing => "▶",
            PlayState::Paused => "❚❚",
        };
        let mut s = format!("{sign} {} · {}", self.listen.at, listen::clock(self.listen.pos_ms));
        if let Some(d) = self.listen.duration_s {
            s.push_str(&format!(" / {}", listen::clock(d * 1000)));
        }
        s.push_str(&format!(" · {}", self.listen.reciter.1));
        if self.listen.repeat != Repeat::Off {
            s.push_str(&format!(" · repeat {}", self.listen.repeat.name()));
        }
        if let Some((a, b)) = self.listen.range {
            s.push_str(&format!(" · loop {a}–{b} ×{}", self.listen.pass.max(1)));
        }
        if self.speed != 100 {
            s.push_str(&format!(" · {}", speed_name(self.speed)));
        }
        Some(s)
    }

    // -- loops and speed ---------------------------------------------------------

    /// `[`: a loop starts at the selected ayah; with a loop set, no loop.
    pub(crate) fn loop_start(&mut self) {
        if self.listen.range.take().is_some() {
            self.listen.loop_from = None;
            self.say("loop off");
            return;
        }
        self.listen.loop_from = Some(self.cur);
        self.say(format!("loop from {} · ] on the ayah it ends at", self.cur));
    }

    /// `]`: the loop ends at the selected ayah, and plays.
    pub(crate) fn loop_end(&mut self) {
        let from = self.listen.loop_from.take().unwrap_or(self.cur);
        let (first, last) = if from <= self.cur { (from, self.cur) } else { (self.cur, from) };
        self.listen.range = Some((first, last));
        self.listen.pass = 1;
        self.say(format!("loop {first}–{last} · [ ends it"));
        if !matches!(self.listen.state, PlayState::Playing | PlayState::Starting) {
            if let Err(e) = self.goto(first) {
                return self.fail(e);
            }
            self.start_playing(first);
        }
    }

    /// `<` / `>`: slower or faster.
    pub(crate) fn step_speed(&mut self, d: i32) {
        let i = SPEEDS.iter().position(|&s| s >= self.speed).unwrap_or(SPEEDS.len() - 1) as i32;
        let next = SPEEDS[(i + d).clamp(0, SPEEDS.len() as i32 - 1) as usize];
        if next == self.speed {
            self.say(if d > 0 { "fastest" } else { "slowest" });
            return;
        }
        self.speed = next;
        self.effects.push(Effect::SetSpeed(next));
        self.effects.push(Effect::Save);
        self.say(format!("speed {}", speed_name(next)));
    }

    // -- choosing a reciter ---------------------------------------------------

    pub(crate) fn open_reciters(&mut self) {
        self.overlay = Overlay::Reciters(Reciters { sel: 0, items: Vec::new(), loaded: None });
        self.effects.push(Effect::FetchReciters);
    }

    pub fn reciters_loaded(&mut self, result: Result<Vec<Reciter>>) {
        if let Overlay::Reciters(r) = &mut self.overlay {
            match result {
                Ok(items) => {
                    r.sel = items.iter().position(|i| i.id == self.listen.reciter.0).unwrap_or(0);
                    r.items = items;
                    r.loaded = Some(Ok(()));
                }
                Err(e) => r.loaded = Some(Err(format!("{e:#}"))),
            }
        }
    }

    /// Returns whether the popup stays open.
    pub(crate) fn reciters_key(&mut self, r: &mut Reciters, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return false,
            KeyCode::Down | KeyCode::Char('j') => r.sel = (r.sel + 1).min(r.items.len().saturating_sub(1)),
            KeyCode::Up | KeyCode::Char('k') => r.sel = r.sel.saturating_sub(1),
            KeyCode::Enter => {
                if let Some(chosen) = r.items.get(r.sel) {
                    let was_playing = matches!(self.listen.state, PlayState::Playing | PlayState::Starting);
                    self.listen.reciter = (chosen.id, chosen.label());
                    self.effects.push(Effect::Save);
                    self.say(format!("reciter: {}", chosen.label()));
                    if was_playing {
                        // The same ayah again, in the new voice.
                        self.start_playing(self.listen.at);
                    } else {
                        self.stop_playing();
                    }
                    return false;
                }
            }
            _ => {}
        }
        true
    }
}

/// "0.85×"
pub fn speed_name(hundredths: u16) -> String {
    format!("{}.{:02}×", hundredths / 100, hundredths % 100)
}
