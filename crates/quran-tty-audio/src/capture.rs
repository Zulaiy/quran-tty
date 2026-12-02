//! Capturing the microphone as raw audio written into a pipe.
//!
//! The audio goes straight into the stdin of another process (quran-tty's
//! recitation helper) as mono 16-bit little-endian PCM. Where it comes from:
//!
//! * `QURAN_TTY_MIC_COMMAND`, a command whose stdout is such audio at `QURAN_TTY_MIC_RATE`
//!   (default 16000). For unusual setups, and for feeding a recording in
//!   place of a microphone.
//! * **Built in** (Windows and macOS): the system's default input device.
//! * **A helper program** elsewhere: `parec` (PulseAudio, which WSL provides),
//!   `arecord` (ALSA) or `ffmpeg`.

use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};

use anyhow::{Context, Result};

use crate::find_program;

/// Sample rate asked of capture programs. It is what the recogniser wants,
/// so nothing needs resampling.
pub const WANTED_RATE: u32 = 16_000;

/// A way to capture, decided but not started.
pub enum Mic {
    Command { exe: PathBuf, args: Vec<String>, rate: u32, label: String },
    #[cfg(any(windows, target_os = "macos"))]
    Builtin(builtin::Device),
}

/// A running capture. Dropping it stops the capture and closes the pipe,
/// which the reader sees as the end of the audio.
pub struct Capture {
    child: Option<Child>,
    #[cfg(any(windows, target_os = "macos"))]
    _stream: Option<builtin::Running>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn program_mic() -> Option<Mic> {
    let rate = WANTED_RATE.to_string();
    let args = |list: &[&str]| -> Vec<String> { list.iter().map(|a| a.to_string()).collect() };
    let candidates = [
        ("parec", args(&["--format=s16le", "--rate", &rate, "--channels=1", "--latency-msec=50"])),
        ("arecord", args(&["-q", "-f", "S16_LE", "-r", &rate, "-c", "1", "-t", "raw"])),
        (
            "ffmpeg",
            args(&["-loglevel", "quiet", "-f", "pulse", "-i", "default", "-ac", "1", "-ar", &rate, "-f", "s16le", "-"]),
        ),
    ];
    candidates.into_iter().find_map(|(name, args)| {
        find_program(name).map(|exe| Mic::Command { exe, args, rate: WANTED_RATE, label: name.to_string() })
    })
}

fn custom_mic() -> Option<Result<Mic>> {
    let command = std::env::var("QURAN_TTY_MIC_COMMAND").ok().filter(|c| !c.trim().is_empty())?;
    let mut parts = command.split_whitespace().map(str::to_string);
    let program = parts.next()?;
    let exe = match find_program(&program) {
        Some(exe) => exe,
        None if PathBuf::from(&program).is_file() => PathBuf::from(&program),
        None => return Some(Err(anyhow::anyhow!("QURAN_TTY_MIC_COMMAND: {program} not found"))),
    };
    let rate = std::env::var("QURAN_TTY_MIC_RATE").ok().and_then(|r| r.trim().parse().ok()).unwrap_or(WANTED_RATE);
    Some(Ok(Mic::Command { exe, args: parts.collect(), rate, label: format!("{program} (QURAN_TTY_MIC_COMMAND)") }))
}

impl Mic {
    /// Decide how to capture. Opens the input device when capture is built
    /// in, so a missing or refused microphone is reported here.
    pub fn open() -> Result<Mic> {
        if let Some(custom) = custom_mic() {
            return custom;
        }
        #[cfg(any(windows, target_os = "macos"))]
        let mic = match builtin::Device::open() {
            Ok(device) => Ok(Mic::Builtin(device)),
            // No input device: a recorder program, if there is one.
            Err(e) => program_mic().ok_or(e),
        };
        #[cfg(not(any(windows, target_os = "macos")))]
        let mic = program_mic().ok_or_else(|| {
            anyhow::anyhow!("no way to record: install parec (pulseaudio-utils), arecord (alsa-utils) or ffmpeg")
        });
        mic
    }

    /// What [`Mic::open`] would use, in words, without opening anything.
    pub fn describe_available() -> (String, bool) {
        if let Some(custom) = custom_mic() {
            return match custom {
                Ok(mic) => (mic.label(), true),
                Err(e) => (e.to_string(), false),
            };
        }
        if cfg!(any(windows, target_os = "macos")) {
            return ("built in (system input device)".to_string(), true);
        }
        match program_mic() {
            Some(mic) => (mic.label(), true),
            None => ("no recorder found; install pulseaudio-utils (parec), alsa-utils (arecord) or ffmpeg".to_string(), false),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Mic::Command { label, .. } => label.clone(),
            #[cfg(any(windows, target_os = "macos"))]
            Mic::Builtin(_) => "system input device".to_string(),
        }
    }

    /// Samples per second of what will be written.
    pub fn rate(&self) -> u32 {
        match self {
            Mic::Command { rate, .. } => *rate,
            #[cfg(any(windows, target_os = "macos"))]
            Mic::Builtin(device) => device.rate(),
        }
    }

    /// Start capturing into `sink`.
    pub fn start(self, sink: ChildStdin) -> Result<Capture> {
        match self {
            Mic::Command { exe, args, .. } => {
                // The program writes straight into the pipe; no copying here.
                let child = Command::new(&exe)
                    .args(&args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::from(sink))
                    .stderr(Stdio::null())
                    .spawn()
                    .with_context(|| format!("cannot start {}", exe.display()))?;
                Ok(Capture {
                    child: Some(child),
                    #[cfg(any(windows, target_os = "macos"))]
                    _stream: None,
                })
            }
            #[cfg(any(windows, target_os = "macos"))]
            Mic::Builtin(device) => Ok(Capture { child: None, _stream: Some(device.start(sink)?) }),
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
mod builtin {
    use std::io::Write;
    use std::process::ChildStdin;
    use std::sync::mpsc;

    use anyhow::{Context, Result};
    use rodio::cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use rodio::cpal::{self, SampleFormat};

    pub struct Device {
        device: cpal::Device,
        config: cpal::SupportedStreamConfig,
    }

    /// Keeps the input stream alive; dropping it stops capture, which drops
    /// the sender, which ends the writer thread and closes the pipe.
    pub struct Running {
        _stream: cpal::Stream,
    }

    impl Device {
        pub fn open() -> Result<Self> {
            let device = cpal::default_host().default_input_device().context("no microphone found")?;
            let config = device.default_input_config().context("the microphone cannot be opened")?;
            Ok(Self { device, config })
        }

        pub fn rate(&self) -> u32 {
            self.config.sample_rate().0
        }

        pub fn start(self, mut sink: ChildStdin) -> Result<Running> {
            let channels = self.config.channels().max(1) as usize;
            let format = self.config.sample_format();
            let config: cpal::StreamConfig = self.config.into();
            let (tx, rx) = mpsc::channel::<Vec<u8>>();
            // Writing to a pipe can block; do it off the audio thread.
            std::thread::spawn(move || {
                for bytes in rx {
                    if sink.write_all(&bytes).is_err() {
                        break;
                    }
                }
            });
            // Mix the channels down to one and send 16-bit samples.
            fn send(tx: &mpsc::Sender<Vec<u8>>, channels: usize, frames: impl Iterator<Item = f32>) {
                let samples: Vec<f32> = frames.collect();
                let mut bytes = Vec::with_capacity(samples.len() / channels * 2);
                for frame in samples.chunks_exact(channels) {
                    let mono = frame.iter().sum::<f32>() / channels as f32;
                    bytes.extend_from_slice(&((mono.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
                }
                let _ = tx.send(bytes);
            }
            let on_error = |_e: cpal::StreamError| {};
            let stream = match format {
                SampleFormat::F32 => self.device.build_input_stream(
                    &config,
                    move |data: &[f32], _: &cpal::InputCallbackInfo| send(&tx, channels, data.iter().copied()),
                    on_error,
                    None,
                ),
                SampleFormat::I16 => self.device.build_input_stream(
                    &config,
                    move |data: &[i16], _: &cpal::InputCallbackInfo| {
                        send(&tx, channels, data.iter().map(|s| *s as f32 / 32768.0))
                    },
                    on_error,
                    None,
                ),
                SampleFormat::U16 => self.device.build_input_stream(
                    &config,
                    move |data: &[u16], _: &cpal::InputCallbackInfo| {
                        send(&tx, channels, data.iter().map(|s| (*s as f32 - 32768.0) / 32768.0))
                    },
                    on_error,
                    None,
                ),
                other => anyhow::bail!("the microphone delivers {other:?} samples, which quran-tty cannot read yet"),
            }
            .context("the microphone cannot be opened")?;
            stream.play().context("the microphone cannot be started")?;
            Ok(Running { _stream: stream })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A capture program's output arrives, unchanged, at the other end of
    /// the pipe, and stopping the capture ends it.
    #[cfg(unix)]
    #[test]
    fn a_command_writes_into_the_pipe_and_stops_when_dropped() {
        use std::io::Read;
        // `cat` stands in for the reader of the pipe: whatever arrives on
        // its stdin comes out of its stdout, where the test can see it.
        let mut reader = Command::new("cat").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let sink = reader.stdin.take().unwrap();
        let mic = Mic::Command {
            exe: find_program("printf").unwrap(),
            args: vec!["abcdef".to_string()],
            rate: 16_000,
            label: "test".to_string(),
        };
        assert_eq!(mic.rate(), 16_000);
        let capture = mic.start(sink).unwrap();
        let mut got = String::new();
        reader.stdout.take().unwrap().read_to_string(&mut got).unwrap();
        assert_eq!(got, "abcdef");
        drop(capture);
        assert!(reader.wait().unwrap().success());
    }

    #[test]
    fn a_missing_program_is_an_error() {
        let mut reader = if cfg!(windows) { Command::new("cmd") } else { Command::new("cat") }
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let sink = reader.stdin.take().unwrap();
        let mic = Mic::Command { exe: PathBuf::from("/nonexistent/recorder"), args: vec![], rate: 16_000, label: "x".into() };
        assert!(mic.start(sink).is_err());
        let _ = reader.kill();
        let _ = reader.wait();
    }
}
