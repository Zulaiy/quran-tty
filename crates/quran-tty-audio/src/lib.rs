//! Playing a sound file and knowing how far into it we are.
//!
//! Two ways to make sound:
//!
//! * **Built in** (Windows and macOS): the system's audio device, through
//!   `rodio`. Nothing to install.
//! * **A helper program** (`mpv` or `ffplay`): used on Linux, where the audio
//!   libraries need system headers to build, and anywhere as a fallback.
//!
//! [`open`] picks one. `QURAN_TTY_AUDIO_PLAYER` forces a choice: `builtin`, `mpv`,
//! `ffplay`, or the path of a program that accepts mpv's arguments.

use std::path::{Path, PathBuf};
use std::time::Duration;

pub use anyhow::Result;

mod external;
#[cfg(any(windows, target_os = "macos"))]
mod builtin;
pub mod capture;

pub use capture::{Capture, Mic};
pub use external::{ExternalPlayer, Program};

/// One sound file at a time.
pub trait Player {
    /// What is making the sound, for the status line and the doctor.
    fn name(&self) -> String;

    /// Play `path` from `start`, replacing whatever was playing.
    fn play(&mut self, path: &Path, start: Duration) -> Result<()>;

    fn pause(&mut self);

    /// Continue after [`Player::pause`].
    fn resume(&mut self) -> Result<()>;

    /// Stop and forget the file.
    fn stop(&mut self);

    fn is_paused(&self) -> bool;

    /// How far into the file playback is. `None` when no file is loaded.
    fn position(&self) -> Option<Duration>;

    /// The file played to its end (and was not stopped or paused).
    fn finished(&mut self) -> bool;
}

/// What [`open`] would use, without opening it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Available {
    Builtin,
    Program { program: Program, path: PathBuf },
    Nothing,
}

impl Available {
    pub fn describe(&self) -> String {
        match self {
            Available::Builtin => "built in (system audio device)".to_string(),
            Available::Program { program, path } => format!("{} ({})", program.name(), path.display()),
            Available::Nothing if cfg!(any(windows, target_os = "macos")) => {
                "no audio device, and neither mpv nor ffplay found".to_string()
            }
            Available::Nothing => "neither mpv nor ffplay found; install one to listen".to_string(),
        }
    }
}

/// The file names `name` may have in a directory, in the order to try.
///
/// On Windows the names with an extension come first: tools such as npm are
/// `.cmd` wrappers that sit beside a shell script of the bare name, which
/// Windows cannot start.
fn program_file_names(name: &str, windows: bool) -> Vec<String> {
    let with_extensions = [format!("{name}.exe"), format!("{name}.cmd"), format!("{name}.bat")];
    if windows {
        with_extensions.into_iter().chain([name.to_string()]).collect()
    } else {
        vec![name.to_string()]
    }
}

/// Find `name` on `PATH`.
pub fn find_program(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for file in program_file_names(name, cfg!(windows)) {
            let candidate = dir.join(file);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn find_helper() -> Option<(Program, PathBuf)> {
    [Program::Mpv, Program::Ffplay].into_iter().find_map(|p| find_program(p.name()).map(|path| (p, path)))
}

/// What would be used, honouring `QURAN_TTY_AUDIO_PLAYER`.
pub fn available() -> Available {
    let builtin = cfg!(any(windows, target_os = "macos"));
    match std::env::var("QURAN_TTY_AUDIO_PLAYER").ok().filter(|v| !v.is_empty()).as_deref() {
        Some("builtin") if builtin => Available::Builtin,
        Some("mpv") => find_program("mpv")
            .map_or(Available::Nothing, |path| Available::Program { program: Program::Mpv, path }),
        Some("ffplay") => find_program("ffplay")
            .map_or(Available::Nothing, |path| Available::Program { program: Program::Ffplay, path }),
        Some(other) if other != "builtin" => {
            let path = PathBuf::from(other);
            if path.is_file() {
                Available::Program { program: Program::Mpv, path }
            } else {
                Available::Nothing
            }
        }
        _ if builtin => Available::Builtin,
        _ => find_helper().map_or(Available::Nothing, |(program, path)| Available::Program { program, path }),
    }
}

/// Open the best player there is.
pub fn open() -> Result<Box<dyn Player>> {
    match available() {
        Available::Builtin => open_builtin().or_else(|e| match find_helper() {
            // The device would not open: a helper program may still work.
            Some((program, path)) => Ok(Box::new(ExternalPlayer::new(program, path)) as Box<dyn Player>),
            None => Err(e),
        }),
        Available::Program { program, path } => Ok(Box::new(ExternalPlayer::new(program, path))),
        Available::Nothing => anyhow::bail!("{}", Available::Nothing.describe()),
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn open_builtin() -> Result<Box<dyn Player>> {
    Ok(Box::new(builtin::BuiltinPlayer::open()?))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn open_builtin() -> Result<Box<dyn Player>> {
    anyhow::bail!("built-in audio is not part of this build")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_tries_the_names_it_can_start_first() {
        assert_eq!(program_file_names("npm", true), ["npm.exe", "npm.cmd", "npm.bat", "npm"]);
        assert_eq!(program_file_names("npm", false), ["npm"]);
    }

    #[test]
    fn windows_tries_the_names_it_can_start_first() {
        assert_eq!(program_file_names("npm", true), ["npm.exe", "npm.cmd", "npm.bat", "npm"]);
        assert_eq!(program_file_names("npm", false), ["npm"]);
    }
}
