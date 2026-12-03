//! Command line: `qtty`, `qtty 2:255`, `qtty --page 42`, `qtty --gfx kitty|sixel|blocks|text`,
//! `qtty --demo`, `qtty doctor`.

use std::path::{Path, PathBuf};

use quran_tty_core::AyahRef;

use crate::app::Start;
use crate::gfx::GfxKind;
use crate::theme::PageTheme;

pub const USAGE: &str = "\
quran-tty — a Quran reader for the terminal

USAGE
    qtty                 open where you left off
    qtty 2:255           open at an ayah
    qtty --page 42       open at a mushaf page
    qtty setup           fetch the mushaf page fonts (once)
    qtty setup recite    install what follows your own recitation (needs Node.js)
    qtty doctor          check this terminal and the data

OPTIONS
    --gfx kitty|sixel|blocks|text
                              how Arabic is drawn (default: best available)
    --theme cream|night       page colours
    --demo                    use the built-in demo data and renderer
    -h, --help                this text
    -V, --version             version

Inside qtty, press ? for the keys and : to jump anywhere.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Action {
    #[default]
    Read,
    Doctor,
    Setup,
    /// `qtty setup recite`
    SetupRecite,
    Help,
    Version,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Args {
    pub action: Action,
    pub start: Option<Start>,
    pub gfx: Option<GfxKind>,
    pub theme: Option<PageTheme>,
    pub demo: bool,
}

/// Parse the arguments after the program name.
pub fn parse<I, S>(args: I) -> Result<Args, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out = Args::default();
    let mut it = args.into_iter();
    // `--name value` or `--name=value`.
    fn value<I: Iterator<Item = S>, S: AsRef<str>>(
        name: &str,
        inline: Option<&str>,
        it: &mut I,
    ) -> Result<String, String> {
        match inline {
            Some(v) => Ok(v.to_string()),
            None => it.next().map(|v| v.as_ref().to_string()).ok_or_else(|| format!("{name} needs a value")),
        }
    }
    while let Some(arg) = it.next() {
        let arg = arg.as_ref();
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (arg, None),
        };
        match name {
            "-h" | "--help" | "help" => out.action = Action::Help,
            "-V" | "--version" => out.action = Action::Version,
            "doctor" => out.action = Action::Doctor,
            "setup" => out.action = Action::Setup,
            "--demo" => out.demo = true,
            "--page" | "-p" => {
                let v = value(name, inline, &mut it)?;
                let n: u16 = v.parse().map_err(|_| format!("--page needs a page number, got \"{v}\""))?;
                out.start = Some(Start::Page(n));
            }
            "--gfx" => {
                let v = value(name, inline, &mut it)?;
                out.gfx = Some(GfxKind::parse(&v).ok_or_else(|| format!("--gfx is kitty, sixel, blocks or text, got \"{v}\""))?);
            }
            "--theme" => {
                let v = value(name, inline, &mut it)?;
                out.theme = Some(PageTheme::parse(&v).ok_or_else(|| format!("--theme is cream or night, got \"{v}\""))?);
            }
            "recite" if out.action == Action::Setup => out.action = Action::SetupRecite,
            other if other.starts_with('-') => return Err(format!("unknown option {other}")),
            other => {
                let at: AyahRef =
                    other.parse().map_err(|_| format!("\"{other}\" is not an ayah reference like 2:255"))?;
                out.start = Some(Start::Ayah(at));
            }
        }
    }
    Ok(out)
}

/// Where the data lives: `$QURAN_TTY_DATA_DIR`, else `./data`, else the platform
/// data directory (`~/.local/share/quran-tty`, `%APPDATA%\quran-tty`). The first candidate
/// that holds `quran-tty.db` wins. With none: `$QURAN_TTY_DATA_DIR` if set, else `./data`
/// if that directory exists, else the platform directory, which is where
/// `qtty setup` then puts things.
pub fn data_dir() -> PathBuf {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = var("QURAN_TTY_DATA_DIR") {
        candidates.push(dir);
    }
    candidates.push(PathBuf::from("data"));
    if cfg!(windows) {
        if let Some(dir) = var("APPDATA") {
            candidates.push(dir.join("quran-tty"));
        }
    } else if let Some(dir) = var("XDG_DATA_HOME") {
        candidates.push(dir.join("quran-tty"));
    } else if let Some(home) = var("HOME") {
        candidates.push(home.join(".local").join("share").join("quran-tty"));
    }
    candidates
        .iter()
        .find(|d| d.join("quran-tty.db").is_file())
        .cloned()
        .unwrap_or_else(|| {
            let explicit = var("QURAN_TTY_DATA_DIR").is_some();
            let fallback = candidates.iter().position(|d| explicit || d.is_dir() || d != Path::new("data"));
            candidates.swap_remove(fallback.unwrap_or(0))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Args, String> {
        parse(args.iter().copied())
    }

    #[test]
    fn parses_the_documented_forms() {
        assert_eq!(p(&[]).unwrap(), Args::default());
        assert_eq!(p(&["2:255"]).unwrap().start, Some(Start::Ayah(AyahRef::new(2, 255))));
        assert_eq!(p(&["--page", "42"]).unwrap().start, Some(Start::Page(42)));
        assert_eq!(p(&["--page=42"]).unwrap().start, Some(Start::Page(42)));
        assert_eq!(p(&["--gfx", "kitty"]).unwrap().gfx, Some(GfxKind::Kitty));
        assert_eq!(p(&["--gfx=blocks"]).unwrap().gfx, Some(GfxKind::Blocks));
        assert_eq!(p(&["--gfx", "text"]).unwrap().gfx, Some(GfxKind::Text));
        assert!(p(&["--demo"]).unwrap().demo);
        assert_eq!(p(&["doctor"]).unwrap().action, Action::Doctor);
        assert_eq!(p(&["setup"]).unwrap().action, Action::Setup);
        assert_eq!(p(&["--theme", "night"]).unwrap().theme, Some(PageTheme::Night));
        let all = p(&["--demo", "--gfx", "text", "1:5", "doctor"]).unwrap();
        assert_eq!(all, Args { action: Action::Doctor, start: Some(Start::Ayah(AyahRef::new(1, 5))), gfx: Some(GfxKind::Text), theme: None, demo: true });
        assert_eq!(p(&["--help"]).unwrap().action, Action::Help);
        assert_eq!(p(&["-V"]).unwrap().action, Action::Version);
    }

    #[test]
    fn rejects_bad_arguments() {
        assert!(p(&["--page"]).is_err());
        assert!(p(&["--page", "x"]).is_err());
        assert_eq!(p(&["--gfx", "sixel"]).unwrap().gfx, Some(GfxKind::Sixel));
        assert!(p(&["--gfx", "iterm"]).is_err());
        assert!(p(&["--bogus"]).is_err());
        assert!(p(&["nonsense"]).is_err());
        assert!(p(&["2:x"]).is_err());
    }
}
