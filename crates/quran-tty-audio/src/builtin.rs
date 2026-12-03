//! Playback on the system's audio device (Windows and macOS).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use rodio::{Decoder, OutputStream, OutputStreamBuilder, Sink};

use crate::Player;

pub struct BuiltinPlayer {
    // Dropping the stream silences everything, so it lives as long as the
    // player does.
    stream: OutputStream,
    sink: Option<Sink>,
    file: Option<PathBuf>,
    paused: bool,
    speed: f32,
}

impl BuiltinPlayer {
    pub fn open() -> Result<Self> {
        let mut stream = OutputStreamBuilder::open_default_stream().context("cannot open the audio device")?;
        // The stream prints to stderr when dropped unless told not to, which
        // would scribble on a full-screen app.
        stream.log_on_drop(false);
        Ok(Self { stream, sink: None, file: None, paused: false, speed: 1.0 })
    }
}

impl Player for BuiltinPlayer {
    fn name(&self) -> String {
        "system audio".to_string()
    }

    fn play(&mut self, path: &Path, start: Duration) -> Result<()> {
        if let Some(old) = self.sink.take() {
            old.stop();
        }
        let file = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        let source = Decoder::try_from(file).with_context(|| format!("cannot decode {}", path.display()))?;
        let sink = Sink::connect_new(self.stream.mixer());
        sink.set_speed(self.speed);
        sink.append(source);
        if !start.is_zero() {
            // A failed seek leaves playback at the beginning, which is
            // better than not playing.
            let _ = sink.try_seek(start);
        }
        sink.play();
        self.sink = Some(sink);
        self.file = Some(path.to_path_buf());
        self.paused = false;
        Ok(())
    }

    fn pause(&mut self) {
        if let Some(sink) = &self.sink {
            sink.pause();
            self.paused = true;
        }
    }

    fn resume(&mut self) -> Result<()> {
        if let Some(sink) = &self.sink {
            sink.play();
        }
        self.paused = false;
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(sink) = self.sink.take() {
            sink.stop();
        }
        self.file = None;
        self.paused = false;
    }

    fn is_paused(&self) -> bool {
        self.paused
    }

    fn position(&self) -> Option<Duration> {
        self.file.as_ref()?;
        self.sink.as_ref().map(Sink::get_pos)
    }

    fn finished(&mut self) -> bool {
        !self.paused && self.sink.as_ref().is_some_and(Sink::empty)
    }

    fn set_speed(&mut self, speed: f32) -> Result<()> {
        self.speed = speed;
        if let Some(sink) = &self.sink {
            sink.set_speed(speed);
        }
        Ok(())
    }
}
