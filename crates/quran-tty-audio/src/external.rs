//! Playback through a helper program: one process per file.
//!
//! The program is started at the wanted offset and simply runs; position is
//! the offset plus the time since it started. Pausing ends the process and
//! resuming starts a new one at the remembered position, which keeps this
//! free of any per-program control protocol.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use crate::Player;

/// A helper program takes a moment to open the file and the audio device
/// before sound comes out. Position is held back by this much so that word
/// highlights do not run ahead of the voice.
pub const START_LATENCY: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    Mpv,
    Ffplay,
}

impl Program {
    pub fn name(self) -> &'static str {
        match self {
            Program::Mpv => "mpv",
            Program::Ffplay => "ffplay",
        }
    }

    /// Arguments for a speed other than 1, before the others.
    pub fn speed_args(self, speed: f32) -> Vec<String> {
        if (speed - 1.0).abs() < 0.005 {
            return Vec::new();
        }
        match self {
            Program::Mpv => vec![format!("--speed={speed:.2}")],
            // ffplay has no speed option; its tempo filter keeps the pitch.
            Program::Ffplay => vec!["-af".into(), format!("atempo={speed:.2}")],
        }
    }

    /// Arguments that play `file` from `start` without a window or chatter.
    pub fn args(self, file: &Path, start: Duration) -> Vec<String> {
        let at = format!("{:.3}", start.as_secs_f64());
        let file = file.to_string_lossy().into_owned();
        match self {
            Program::Mpv => vec![
                "--no-video".into(),
                "--no-terminal".into(),
                "--really-quiet".into(),
                "--no-config".into(),
                format!("--start={at}"),
                "--".into(),
                file,
            ],
            Program::Ffplay => vec![
                "-nodisp".into(),
                "-autoexit".into(),
                "-loglevel".into(),
                "quiet".into(),
                "-ss".into(),
                at,
                "-i".into(),
                file,
            ],
        }
    }
}

pub struct ExternalPlayer {
    program: Program,
    exe: PathBuf,
    child: Option<Child>,
    file: Option<PathBuf>,
    /// Offset the running process was started at.
    base: Duration,
    started: Option<Instant>,
    paused_at: Option<Duration>,
    speed: f32,
}

impl ExternalPlayer {
    pub fn new(program: Program, exe: PathBuf) -> Self {
        Self { program, exe, child: None, file: None, base: Duration::ZERO, started: None, paused_at: None, speed: 1.0 }
    }

    fn end_process(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.started = None;
    }
}

impl Player for ExternalPlayer {
    fn name(&self) -> String {
        self.program.name().to_string()
    }

    fn play(&mut self, path: &Path, start: Duration) -> Result<()> {
        self.end_process();
        let child = Command::new(&self.exe)
            .args(self.program.speed_args(self.speed))
            .args(self.program.args(path, start))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("cannot start {}", self.exe.display()))?;
        self.child = Some(child);
        self.file = Some(path.to_path_buf());
        self.base = start;
        self.started = Some(Instant::now());
        self.paused_at = None;
        Ok(())
    }

    fn pause(&mut self) {
        if self.paused_at.is_none() {
            if let Some(pos) = self.position() {
                self.end_process();
                self.paused_at = Some(pos);
            }
        }
    }

    fn resume(&mut self) -> Result<()> {
        match (self.paused_at, self.file.clone()) {
            (Some(pos), Some(file)) => self.play(&file, pos),
            _ => Ok(()),
        }
    }

    fn stop(&mut self) {
        self.end_process();
        self.file = None;
        self.paused_at = None;
    }

    fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }

    fn position(&self) -> Option<Duration> {
        self.file.as_ref()?;
        if let Some(pos) = self.paused_at {
            return Some(pos);
        }
        let run = self.started?.elapsed().saturating_sub(START_LATENCY);
        Some(self.base + run.mul_f32(self.speed))
    }

    fn finished(&mut self) -> bool {
        if self.paused_at.is_some() {
            return false;
        }
        match &mut self.child {
            // The process ended by itself: the file is over (or it failed,
            // which the caller sees as an instantly finished file).
            Some(child) => matches!(child.try_wait(), Ok(Some(_))),
            None => false,
        }
    }

    fn set_speed(&mut self, speed: f32) -> Result<()> {
        if (speed - self.speed).abs() < f32::EPSILON {
            return Ok(());
        }
        // A running process cannot be told: start it again where it was.
        let playing = self.child.is_some() && self.paused_at.is_none();
        let at = self.position();
        self.speed = speed;
        match (playing, at, self.file.clone()) {
            (true, Some(pos), Some(file)) => self.play(&file, pos),
            _ => Ok(()),
        }
    }
}

impl Drop for ExternalPlayer {
    fn drop(&mut self) {
        self.end_process();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_start_at_the_offset_and_stay_quiet() {
        let file = Path::new("/tmp/a b.mp3");
        let mpv = Program::Mpv.args(file, Duration::from_millis(2500));
        assert!(mpv.contains(&"--start=2.500".to_string()));
        assert!(mpv.contains(&"--no-video".to_string()));
        assert_eq!(mpv.last().unwrap(), "/tmp/a b.mp3");
        // "--" before the file, so a name starting with a dash is not an option.
        assert_eq!(mpv[mpv.len() - 2], "--");
        assert!(Program::Mpv.speed_args(1.0).is_empty());
        assert_eq!(Program::Mpv.speed_args(0.85), vec!["--speed=0.85"]);
        assert_eq!(Program::Ffplay.speed_args(1.5), vec!["-af", "atempo=1.50"]);
        let ff = Program::Ffplay.args(file, Duration::ZERO);
        assert_eq!(ff, vec!["-nodisp", "-autoexit", "-loglevel", "quiet", "-ss", "0.000", "-i", "/tmp/a b.mp3"]);
    }

    /// A stand-in "player": a shell script that sleeps, so the process
    /// handling can be tested without any sound.
    #[cfg(unix)]
    fn fake_player(seconds: &str) -> (ExternalPlayer, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("quran-tty-audio-test-{}-{seconds}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("player.sh");
        std::fs::write(&exe, format!("#!/bin/sh\nsleep {seconds}\n")).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        (ExternalPlayer::new(Program::Mpv, exe), dir)
    }

    #[cfg(unix)]
    #[test]
    fn position_advances_pauses_and_resumes() {
        let (mut p, dir) = fake_player("5");
        assert_eq!(p.position(), None);
        assert!(!p.finished());
        p.play(Path::new("x.mp3"), Duration::from_secs(10)).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let pos = p.position().unwrap();
        // Started at 10 s; about 0.3 s later, less the start latency.
        assert!(pos >= Duration::from_millis(10_100) && pos < Duration::from_millis(10_400), "{pos:?}");
        assert!(!p.finished());

        p.pause();
        assert!(p.is_paused());
        let held = p.position().unwrap();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(p.position().unwrap(), held, "position stands still while paused");
        assert!(!p.finished(), "a paused file is not a finished one");

        p.resume().unwrap();
        assert!(!p.is_paused());
        std::thread::sleep(Duration::from_millis(200));
        assert!(p.position().unwrap() > held);

        p.stop();
        assert_eq!(p.position(), None);
        assert!(!p.finished());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_ends_is_finished() {
        let (mut p, dir) = fake_player("0.1");
        p.play(Path::new("x.mp3"), Duration::ZERO).unwrap();
        assert!(!p.finished() || p.position().is_some());
        std::thread::sleep(Duration::from_millis(400));
        assert!(p.finished());
        // Playing again starts afresh.
        p.play(Path::new("y.mp3"), Duration::ZERO).unwrap();
        assert!(!p.finished());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_program_is_an_error_not_a_panic() {
        let mut p = ExternalPlayer::new(Program::Mpv, PathBuf::from("/nonexistent/quran-tty-player"));
        assert!(p.play(Path::new("x.mp3"), Duration::ZERO).is_err());
        assert_eq!(p.position(), None);
    }
}
