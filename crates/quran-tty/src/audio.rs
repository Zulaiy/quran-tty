//! Fetching recitation files and playing them. The I/O half of listening;
//! `listen.rs` holds the data shapes and `app/listen.rs` the decisions.
//!
//! Files are fetched when first needed and kept under `<data>/audio/<reciter>/`
//! so a surah heard once plays offline afterwards. While an ayah plays, the
//! next few are fetched in the background so playback does not stall.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use quran_tty_audio::Player;
use quran_tty_core::{AyahRef, Result};

use crate::listen::{self, AyahAudio, Reciter, Segment};
use crate::setup::{Fetch, Http};

/// Ayahs fetched ahead of the one playing.
const AHEAD: usize = 3;
const MAX_AUDIO_BYTES: u64 = 64 << 20;

/// What the app needs to follow a file that has just started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Started {
    pub segments: Vec<Segment>,
    pub duration_s: Option<u32>,
    pub player: String,
}

pub struct Session {
    dir: PathBuf,
    http: Http,
    player: Option<Box<dyn Player>>,
    timings: HashMap<(u32, u16), Rc<Vec<AyahAudio>>>,
    speed: f32,
}

fn looks_like_mp3(data: &[u8]) -> bool {
    data.len() > 256 && (data.starts_with(b"ID3") || (data[0] == 0xFF && data[1] & 0xE0 == 0xE0))
}

fn write_atomically(dest: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = dest.with_extension("part");
    std::fs::write(&part, data)?;
    std::fs::rename(&part, dest)
}

fn fetch_audio(http: &dyn Fetch, audio: &AyahAudio, dest: &Path) -> Result<()> {
    if dest.is_file() {
        return Ok(());
    }
    let data = http.get(&listen::audio_url(&audio.path), MAX_AUDIO_BYTES)?;
    anyhow::ensure!(looks_like_mp3(&data), "the file for {} is not an MP3", audio.at);
    write_atomically(dest, &data)?;
    Ok(())
}

impl Session {
    pub fn new(data_dir: &Path) -> Self {
        Self { dir: data_dir.join("audio"), http: Http::new(), player: None, timings: HashMap::new(), speed: 1.0 }
    }

    fn reciter_dir(&self, recitation: u32) -> PathBuf {
        self.dir.join(recitation.to_string())
    }

    fn file_for(&self, recitation: u32, at: AyahRef) -> PathBuf {
        self.reciter_dir(recitation).join(format!("{:03}{:03}.mp3", at.surah, at.ayah))
    }

    /// Files and word timings of every ayah of a surah, from the cache or
    /// the network.
    fn surah_timings(&mut self, recitation: u32, surah: u16) -> Result<Rc<Vec<AyahAudio>>> {
        if let Some(t) = self.timings.get(&(recitation, surah)) {
            return Ok(t.clone());
        }
        let cache = self.reciter_dir(recitation).join(format!("timings-{surah:03}.json"));
        let parsed = match std::fs::read(&cache).ok().and_then(|json| listen::parse_timings(&json).ok()) {
            Some(t) if !t.is_empty() => t,
            _ => {
                let json = self.http.get(&listen::timings_url(recitation, surah), 8 << 20)?;
                let t = listen::parse_timings(&json)?;
                anyhow::ensure!(!t.is_empty(), "this reciter has no recording of surah {surah}");
                // Keeping the answer is a convenience; failing to is not fatal.
                let _ = write_atomically(&cache, &json);
                t
            }
        };
        let t = Rc::new(parsed);
        self.timings.insert((recitation, surah), t.clone());
        Ok(t)
    }

    /// Start playing an ayah from its beginning.
    pub fn play(&mut self, recitation: u32, at: AyahRef) -> Result<Started> {
        let timings = self.surah_timings(recitation, at.surah)?;
        let index = timings
            .iter()
            .position(|a| a.at == at)
            .ok_or_else(|| anyhow::anyhow!("this reciter has no recording of {at}"))?;
        let audio = &timings[index];
        let file = self.file_for(recitation, at);
        fetch_audio(&self.http, audio, &file)?;
        // What comes next, fetched while this one plays.
        let ahead: Vec<(AyahAudio, PathBuf)> = timings
            .iter()
            .skip(index + 1)
            .take(AHEAD)
            .map(|a| (a.clone(), self.file_for(recitation, a.at)))
            .filter(|(_, path)| !path.is_file())
            .collect();

        if self.player.is_none() {
            let mut player = quran_tty_audio::open()?;
            player.set_speed(self.speed)?;
            self.player = Some(player);
        }
        let player = self.player.as_mut().expect("just opened");
        player.play(&file, Duration::ZERO)?;
        let name = player.name();

        if !ahead.is_empty() {
            std::thread::spawn(move || {
                let http = Http::new();
                for (audio, path) in ahead {
                    // A failure here is retried in the foreground when the
                    // ayah is actually played.
                    let _ = fetch_audio(&http, &audio, &path);
                }
            });
        }
        Ok(Started { segments: audio.segments.clone(), duration_s: audio.duration_s, player: name })
    }

    /// Faster or slower, from now on.
    pub fn set_speed(&mut self, speed: f32) -> Result<()> {
        self.speed = speed;
        match &mut self.player {
            Some(p) => p.set_speed(speed),
            None => Ok(()),
        }
    }

    pub fn pause(&mut self) {
        if let Some(p) = &mut self.player {
            p.pause();
        }
    }

    pub fn resume(&mut self) -> Result<()> {
        match &mut self.player {
            Some(p) => p.resume(),
            None => Ok(()),
        }
    }

    pub fn stop(&mut self) {
        if let Some(p) = &mut self.player {
            p.stop();
        }
    }

    /// Milliseconds into the current file.
    pub fn position_ms(&self) -> Option<u32> {
        self.player.as_ref()?.position().map(|d| d.as_millis().min(u32::MAX as u128) as u32)
    }

    pub fn finished(&mut self) -> bool {
        self.player.as_mut().is_some_and(|p| p.finished())
    }

    /// The reciters on offer.
    pub fn reciters(&self) -> Result<Vec<Reciter>> {
        let json = self.http.get(listen::RECITERS_URL, 1 << 20)?;
        listen::parse_reciters(&json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_mp3_data_is_accepted() {
        let mut id3 = b"ID3".to_vec();
        id3.resize(1000, 0);
        assert!(looks_like_mp3(&id3));
        let mut frame = vec![0xFF, 0xFB];
        frame.resize(1000, 0);
        assert!(looks_like_mp3(&frame));
        let mut html = b"<html>blocked</html>".to_vec();
        html.resize(1000, b' ');
        assert!(!looks_like_mp3(&html));
        assert!(!looks_like_mp3(b"ID3"), "too short to be a recording");
    }
}
