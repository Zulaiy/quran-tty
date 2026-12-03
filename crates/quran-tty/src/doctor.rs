//! `qtty doctor`: what quran-tty can find out about the terminal and its data.
//!
//! Only checks that are really performed are reported: the kitty graphics
//! query appears with what the terminal actually answered, and the mockup's
//! transfer-mode and audio lines are absent because nothing checks them.

use std::path::Path;

use quran_tty_core::QuranStore;

use crate::gfx::{GfxKind, Selection, TermEnv};
use crate::probe::Probe;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Checked and fine.
    Ok,
    /// Checked and absent (not a problem by itself).
    No,
    /// Checked; works, but not as well as it could.
    Warn,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub mark: Mark,
    pub key: String,
    pub value: String,
}

fn check(mark: Mark, key: &str, value: impl Into<String>) -> Check {
    Check { mark, key: key.to_string(), value: value.into() }
}

/// Everything the doctor looks at, gathered by `main`.
pub struct Facts<'a> {
    pub env: &'a TermEnv,
    /// Terminal size in cells, if it could be read.
    pub size: Option<(u16, u16)>,
    /// Cell size in pixels, if the terminal reported one.
    pub cell_px: Option<(u16, u16)>,
    pub stdout_is_tty: bool,
    /// What the terminal answered when asked directly.
    pub probe: Probe,
    pub selection: &'a Selection,
    pub store: &'a dyn QuranStore,
    /// The store is the built-in demo, not real data.
    pub demo: bool,
    /// Why the demo is in use although it was not asked for, if so.
    pub data_note: Option<String>,
    /// The database file looked for, and whether it exists.
    pub database: Option<(&'a Path, bool)>,
    /// Page fonts on disk, out of how many (real data only).
    pub page_fonts: Option<(usize, usize)>,
    /// What would play recitations, in words, and whether anything can.
    pub audio: Option<(String, bool)>,
    /// Following the reader's recitation: where that stands, and whether
    /// it is ready.
    pub recite: Option<(String, bool)>,
    pub state_file: Option<&'a Path>,
}

pub fn run(f: &Facts) -> Vec<Check> {
    let mut out = Vec::new();

    out.push(check(
        if f.env.term.is_some() || cfg!(windows) { Mark::Ok } else { Mark::Warn },
        "terminal",
        f.env.terminal_name(),
    ));
    out.push(match (f.stdout_is_tty, f.size) {
        (true, Some((w, h))) => {
            let layout = match crate::ui::reader_layout(w, h) {
                crate::ui::ReaderLayout::Three => "three panes",
                crate::ui::ReaderLayout::Two => "two panes",
                crate::ui::ReaderLayout::Compact => "line view",
            };
            check(Mark::Ok, "size", format!("{w} × {h} cells ({layout})"))
        }
        (false, _) => check(Mark::No, "size", "stdout is not a terminal"),
        (true, None) => check(Mark::Warn, "size", "could not be read"),
    });
    out.push(match f.cell_px {
        Some((w, h)) => check(Mark::Ok, "cell size", format!("{w} × {h} px (reported by the terminal)")),
        None => {
            let (w, h) = crate::gfx::DEFAULT_CELL_PX;
            check(Mark::No, "cell size", format!("not reported, assuming {w} × {h} px"))
        }
    });
    out.push(if f.env.truecolor() {
        check(Mark::Ok, "colour", "24-bit (from the environment)")
    } else if f.env.colour() {
        check(Mark::Warn, "colour", "no 24-bit colour advertised (COLORTERM unset)")
    } else {
        check(Mark::Warn, "colour", "none advertised")
    });
    out.push(if f.env.tmux {
        check(Mark::Warn, "tmux", "running (images need passthrough)")
    } else {
        check(Mark::No, "tmux", "not running")
    });

    out.push(match (f.probe.kitty, f.probe.answered) {
        (Some(true), _) if f.probe.placeholders => {
            check(Mark::Ok, "graphics query", "kitty protocol answered (a=q), with Unicode placeholders")
        }
        (Some(true), _) => check(Mark::Ok, "graphics query", "kitty protocol answered (a=q)"),
        (Some(false), _) => check(Mark::No, "graphics query", "the terminal answered, but not for kitty graphics"),
        (None, true) => check(Mark::Warn, "graphics query", "no graphics answer through tmux (is allow-passthrough on?)"),
        (None, false) => check(Mark::No, "graphics query", "no answer; going by the environment"),
    });
    // Sixel is known only from the terminal's answer, so it is reported only
    // when there was one.
    if f.probe.answered {
        out.push(if f.probe.sixel {
            check(Mark::Ok, "sixel", "offered by the terminal (device attributes)")
        } else {
            check(Mark::No, "sixel", "not offered by the terminal")
        });
    }

    let s = f.selection;
    let mark = match (s.wanted, s.chosen) {
        (a, b) if a == b && b != GfxKind::Text => Mark::Ok,
        _ => Mark::Warn,
    };
    out.push(check(mark, "graphics", format!("{} ({})", s.chosen.name(), s.note)));

    out.push(match (f.store.mushaf(), f.store.surahs()) {
        (Ok(info), Ok(surahs)) => {
            let ayahs: u32 = surahs.iter().map(|s| s.ayah_count as u32).sum();
            let text = format!("{} · {} pages · {} surahs · {} ayahs", info.name, info.pages, surahs.len(), ayahs);
            check(if f.demo { Mark::Warn } else { Mark::Ok }, "mushaf data", text)
        }
        (Err(e), _) | (_, Err(e)) => check(Mark::Warn, "mushaf data", format!("unreadable: {e}")),
    });
    if let Some(note) = &f.data_note {
        out.push(check(Mark::Warn, "data source", note.clone()));
    }
    match f.page_fonts {
        Some((have, total)) if have == total => {
            out.push(check(Mark::Ok, "page fonts", format!("{have} of {total}")));
        }
        Some((have, total)) => out.push(check(
            Mark::Warn,
            "page fonts",
            format!("{have} of {total}; run `qtty setup` (missing pages use the fallback font)"),
        )),
        None => {}
    }
    if let Some((what, works)) = &f.audio {
        out.push(check(if *works { Mark::Ok } else { Mark::No }, "audio", what.clone()));
    }
    if let Some((what, ready)) = &f.recite {
        // Optional: not having it is no fault.
        out.push(check(if *ready { Mark::Ok } else { Mark::Warn }, "recite", what.clone()));
    }
    if let Some((path, exists)) = f.database {
        out.push(if exists {
            check(Mark::Ok, "database", format!("{} (found)", path.display()))
        } else {
            check(Mark::No, "database", format!("{} (not found)", path.display()))
        });
    }
    if let Some(path) = f.state_file {
        out.push(if path.exists() {
            check(Mark::Ok, "saved state", path.display().to_string())
        } else {
            check(Mark::No, "saved state", format!("{} (not written yet)", path.display()))
        });
    }
    out
}

/// The report as plain lines for `qtty doctor` in a shell.
pub fn render_plain(checks: &[Check], selection: &Selection) -> String {
    let mut s = format!("quran-tty {} · checking your terminal…\n", env!("CARGO_PKG_VERSION"));
    for c in checks {
        let mark = match c.mark {
            Mark::Ok => "✓",
            Mark::No => "–",
            Mark::Warn => "!",
        };
        s.push_str(&format!("{mark} {:<14} {}\n", c.key, c.value));
    }
    s.push_str(&format!("\nrenderer → {}\n", selection.chosen.name()));
    s.push_str("Override: qtty --gfx kitty|sixel|blocks|text\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::DemoStore;
    use crate::gfx;

    #[test]
    fn reports_only_what_was_given() {
        let env = TermEnv { term: Some("xterm-256color".into()), colorterm: Some("truecolor".into()), ..Default::default() };
        let (_, selection) = gfx::select(None, &env, None);
        let store = DemoStore::new();
        let facts = Facts {
            env: &env,
            size: Some((160, 45)),
            cell_px: None,
            probe: Probe::default(),
            page_fonts: None,
            audio: None,
            recite: None,
            stdout_is_tty: true,
            selection: &selection,
            store: &store,
            demo: true,
            data_note: None,
            database: None,
            state_file: None,
        };
        let checks = run(&facts);
        let keys: Vec<&str> = checks.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, vec!["terminal", "size", "cell size", "colour", "tmux", "graphics query", "graphics", "mushaf data"]);
        let by = |k: &str| checks.iter().find(|c| c.key == k).unwrap();
        assert_eq!(by("size").value, "160 × 45 cells (three panes)");
        assert_eq!(by("cell size").mark, Mark::No);
        assert_eq!(by("graphics").mark, Mark::Ok);
        assert!(by("graphics").value.starts_with("blocks"));
        assert!(by("mushaf data").value.contains("12 surahs"));
        assert_eq!(by("mushaf data").mark, Mark::Warn);

        let text = render_plain(&checks, &selection);
        assert!(text.contains("renderer → blocks"));
        assert!(text.contains("Override: qtty --gfx kitty|sixel|blocks|text"));
        // Nothing from the mockup that quran-tty did not check.
        for absent in ["a=q", "placeholders", "audio", "mpv", "shared memory"] {
            assert!(!text.contains(absent), "{absent}");
        }
    }

    #[test]
    fn windows_terminal_gets_sixel() {
        let env = TermEnv {
            term: Some("xterm-256color".into()),
            windows_terminal: true,
            kitty_query: Some(false),
            sixel_query: true,
            ..Default::default()
        };
        let (_, selection) = gfx::select(None, &env, Some((10, 20)));
        let store = DemoStore::new();
        let probe = Probe { answered: true, kitty: Some(false), sixel: true, cell_px: Some((10, 20)), ..Probe::default() };
        let facts = Facts {
            env: &env,
            size: Some((146, 41)),
            cell_px: Some((10, 20)),
            probe,
            page_fonts: None,
            audio: None,
            recite: None,
            stdout_is_tty: true,
            selection: &selection,
            store: &store,
            demo: false,
            data_note: None,
            database: None,
            state_file: None,
        };
        let checks = run(&facts);
        let by = |k: &str| checks.iter().find(|c| c.key == k).unwrap();
        assert_eq!(by("sixel").mark, Mark::Ok);
        assert_eq!(by("graphics").mark, Mark::Ok);
        assert_eq!(by("graphics").value, "sixel (the terminal offers sixel graphics, not kitty)");
        assert!(render_plain(&checks, &selection).contains("renderer → sixel"));
    }

    #[test]
    fn says_when_kitty_was_wanted_but_not_used() {
        let env = TermEnv { term: Some("xterm-kitty".into()), ..Default::default() };
        let (_, selection) = gfx::select(Some(GfxKind::Kitty), &env, Some((10, 22)));
        let store = DemoStore::new();
        let facts = Facts {
            env: &env,
            size: None,
            cell_px: Some((10, 22)),
            probe: Probe::default(),
            page_fonts: None,
            audio: None,
            recite: None,
            stdout_is_tty: false,
            selection: &selection,
            store: &store,
            demo: false,
            data_note: Some("demo".into()),
            database: Some((Path::new("/nonexistent/quran-tty.db"), false)),
            state_file: Some(Path::new("/nonexistent/state.toml")),
        };
        let checks = run(&facts);
        let by = |k: &str| checks.iter().find(|c| c.key == k).unwrap();
        assert_eq!(by("size").value, "stdout is not a terminal");
        assert_eq!(by("cell size").value, "10 × 22 px (reported by the terminal)");
        assert_eq!(by("database").mark, Mark::No);
        assert_eq!(by("saved state").mark, Mark::No);
        if selection.chosen != GfxKind::Kitty {
            assert_eq!(by("graphics").mark, Mark::Warn);
            assert!(by("graphics").value.contains("not wired in"));
        }
    }
}
