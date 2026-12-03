//! Last position, marks and view settings, kept in the config directory as
//! a small TOML file (written and read by hand; the subset is `key = "value"`
//! lines and one `[marks]` table).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use quran_tty_core::AyahRef;

use crate::progress::{Memo, Progress};
use crate::theme::PageTheme;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    pub last: Option<AyahRef>,
    pub theme: Option<PageTheme>,
    /// Arabic size steps relative to the default.
    pub scale: Option<i8>,
    /// `:set pages ltr` was chosen.
    pub pages_ltr: Option<bool>,
    /// `z`: the reader shows the page alone, without its side panels.
    pub page_only: Option<bool>,
    /// `:set sharpen`, in tenths; absent means the terminal's default.
    pub sharpen: Option<u8>,
    /// Id of the primary translation.
    pub translation: Option<String>,
    /// Ids of installed translations hidden from the compare view.
    pub hidden: Vec<String>,
    /// Recitation id and reciter name.
    pub reciter: Option<(u32, String)>,
    /// Id of the tafsir at its source, and its name.
    pub tafsir: Option<(u32, String)>,
    pub marks: BTreeMap<char, AyahRef>,
    /// Open on the home screen (`true`) or straight on the last page.
    pub start_home: Option<bool>,
    /// The page-only view shows two facing pages.
    pub spread: Option<bool>,
    /// Playback speed, in hundredths (100 is as recorded).
    pub speed: Option<u16>,
    /// Times each page was read, one digit a page.
    pub read: Vec<u8>,
    /// The day counted, and pages read that day.
    pub today: Option<(u32, u16)>,
    pub goal: Option<u16>,
    pub recent: Vec<AyahRef>,
    pub hifz: BTreeMap<AyahRef, Memo>,
}

impl Saved {
    pub fn to_toml(&self) -> String {
        let mut s = String::from("# quran-tty state. Written by quran-tty on exit; edit while quran-tty is not running.\n");
        if let Some(at) = self.last {
            s.push_str(&format!("last = \"{at}\"\n"));
        }
        if let Some(t) = self.theme {
            s.push_str(&format!("theme = \"{}\"\n", t.name()));
        }
        if let Some(n) = self.scale {
            s.push_str(&format!("scale = {n}\n"));
        }
        if let Some(ltr) = self.pages_ltr {
            s.push_str(&format!("pages = \"{}\"\n", if ltr { "ltr" } else { "rtl" }));
        }
        if let Some(t) = self.sharpen {
            s.push_str(&format!("sharpen = {}.{}\n", t / 10, t % 10));
        }
        if let Some(alone) = self.page_only {
            s.push_str(&format!("view = \"{}\"\n", if alone { "page" } else { "panels" }));
        }
        if let Some(id) = &self.translation {
            s.push_str(&format!("translation = \"{id}\"\n"));
        }
        if !self.hidden.is_empty() {
            s.push_str(&format!("hidden = \"{}\"\n", self.hidden.join(",")));
        }
        if let Some((id, name)) = &self.reciter {
            s.push_str(&format!("reciter = \"{id} {}\"\n", name.replace('"', "'")));
        }
        if let Some((id, name)) = &self.tafsir {
            s.push_str(&format!("tafsir = \"{id} {}\"\n", name.replace('"', "'")));
        }
        if let Some(home) = self.start_home {
            s.push_str(&format!("start = \"{}\"\n", if home { "home" } else { "last" }));
        }
        if let Some(on) = self.spread {
            s.push_str(&format!("spread = {on}\n"));
        }
        if let Some(n) = self.speed {
            s.push_str(&format!("speed = {}.{:02}\n", n / 100, n % 100));
        }
        if let Some(n) = self.goal {
            s.push_str(&format!("goal = {n}\n"));
        }
        if let Some((day, n)) = self.today {
            s.push_str(&format!("today = \"{day} {n}\"\n"));
        }
        if !self.recent.is_empty() {
            let list: Vec<String> = self.recent.iter().map(|a| a.to_string()).collect();
            s.push_str(&format!("recent = \"{}\"\n", list.join(",")));
        }
        if self.read.iter().any(|&n| n > 0) {
            let p = Progress { read: self.read.clone(), ..Default::default() };
            s.push_str(&format!("read = \"{}\"\n", p.read_to_string()));
        }
        if !self.marks.is_empty() {
            s.push_str("\n[marks]\n");
            for (k, at) in &self.marks {
                s.push_str(&format!("{k} = \"{at}\"\n"));
            }
        }
        if !self.hifz.is_empty() {
            s.push_str("\n[hifz]\n");
            for (at, m) in &self.hifz {
                s.push_str(&format!("\"{at}\" = \"{}\"\n", Progress::memo_to_string(m)));
            }
        }
        s
    }

    /// Lenient: unknown keys and malformed lines are skipped.
    pub fn from_toml(text: &str) -> Self {
        let mut out = Saved::default();
        let mut section = String::new();
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.trim().to_string();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let key = key.trim().trim_matches('"');
            let value = value.trim().trim_matches('"');
            match (section.as_str(), key) {
                ("", "last") => out.last = value.parse().ok(),
                ("", "theme") => out.theme = PageTheme::parse(value),
                ("", "scale") => out.scale = value.parse().ok(),
                ("", "pages") => {
                    out.pages_ltr = match value {
                        "ltr" => Some(true),
                        "rtl" => Some(false),
                        _ => None,
                    }
                }
                ("", "sharpen") => {
                    out.sharpen = value.parse::<f32>().ok().filter(|a| (0.0..=3.0).contains(a)).map(|a| (a * 10.0).round() as u8);
                }
                ("", "view") => {
                    out.page_only = match value {
                        "page" => Some(true),
                        "panels" => Some(false),
                        _ => None,
                    }
                }
                ("", "translation") if !value.is_empty() => out.translation = Some(value.to_string()),
                ("", "hidden") => {
                    out.hidden = value.split(',').map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).collect();
                }
                ("", "reciter") => {
                    out.reciter = value.split_once(' ').and_then(|(id, name)| {
                        let name = name.trim();
                        let id = id.parse().ok()?;
                        (!name.is_empty()).then(|| (id, name.to_string()))
                    });
                }
                ("", "tafsir") => {
                    out.tafsir = value.split_once(' ').and_then(|(id, name)| {
                        let name = name.trim();
                        let id = id.parse().ok()?;
                        (!name.is_empty()).then(|| (id, name.to_string()))
                    });
                }
                ("", "start") => {
                    out.start_home = match value {
                        "home" => Some(true),
                        "last" => Some(false),
                        _ => None,
                    }
                }
                ("", "spread") => out.spread = value.parse().ok(),
                ("", "speed") => {
                    out.speed = value.parse::<f32>().ok().filter(|v| (0.5..=2.0).contains(v)).map(|v| (v * 100.0).round() as u16);
                }
                ("", "goal") => out.goal = value.parse().ok().filter(|n| (1..=604).contains(n)),
                ("", "today") => {
                    out.today = value.split_once(' ').and_then(|(d, n)| Some((d.parse().ok()?, n.trim().parse().ok()?)));
                }
                ("", "recent") => out.recent = value.split(',').filter_map(|v| v.trim().parse().ok()).collect(),
                ("", "read") => out.read = Progress::read_from_str(value),
                ("hifz", k) => {
                    if let (Ok(at), Some(m)) = (k.parse(), Progress::memo_from_str(value)) {
                        out.hifz.insert(at, m);
                    }
                }
                ("marks", k) => {
                    let mut chars = k.chars();
                    if let (Some(c), None, Ok(at)) = (chars.next(), chars.next(), value.parse()) {
                        if c.is_ascii_alphabetic() {
                            out.marks.insert(c, at);
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// Where quran-tty keeps its state: `$QURAN_TTY_CONFIG_DIR`, else `$XDG_CONFIG_HOME/quran-tty`,
/// else `%APPDATA%\quran-tty` on Windows, else `~/.config/quran-tty`.
pub fn config_dir() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = var("QURAN_TTY_CONFIG_DIR") {
        return Some(dir);
    }
    if let Some(dir) = var("XDG_CONFIG_HOME") {
        return Some(dir.join("quran-tty"));
    }
    if cfg!(windows) {
        if let Some(dir) = var("APPDATA") {
            return Some(dir.join("quran-tty"));
        }
    }
    var("HOME").or_else(|| var("USERPROFILE")).map(|home| home.join(".config").join("quran-tty"))
}

/// Missing or unreadable files give the defaults.
pub fn load(path: &Path) -> Saved {
    std::fs::read_to_string(path).map(|t| Saved::from_toml(&t)).unwrap_or_default()
}

pub fn save(path: &Path, saved: &Saved) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Write beside the target, then rename, so a crash never truncates it.
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, saved.to_toml())?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let mut s = Saved {
            last: Some(AyahRef::new(2, 255)),
            theme: Some(PageTheme::Night),
            scale: Some(-2),
            pages_ltr: Some(true),
            page_only: Some(true),
            sharpen: Some(12),
            translation: Some("qc.20".to_string()),
            hidden: vec!["en.pickthall".to_string(), "qc.32".to_string()],
            reciter: Some((12, "Mahmoud Khalil Al-Husary · Muallim".to_string())),
            tafsir: Some((168, "Ma'arif al-Quran".to_string())),
            marks: BTreeMap::new(),
            start_home: Some(false),
            spread: Some(true),
            speed: Some(85),
            read: vec![0, 1, 9, 0],
            today: Some((20425, 3)),
            goal: Some(6),
            recent: vec![AyahRef::new(2, 5), AyahRef::new(36, 1)],
            hifz: BTreeMap::new(),
        };
        s.hifz.insert(AyahRef::new(113, 3), Memo { day: 20420, interval: 4, slips: 1 });
        s.marks.insert('a', AyahRef::new(18, 10));
        s.marks.insert('M', AyahRef::new(67, 1));
        assert_eq!(Saved::from_toml(&s.to_toml()), s);
        assert_eq!(Saved::from_toml(&Saved::default().to_toml()), Saved::default());
    }

    #[test]
    fn tolerates_rubbish() {
        let s = Saved::from_toml("last = nonsense\n[marks]\nzz = \"1:1\"\na = \"x\"\nb = \"3:4\" # ok\n???\n[other]\nlast = \"9:9\"\n");
        assert_eq!(s.last, None);
        assert_eq!(s.marks.len(), 1);
        assert_eq!(s.marks[&'b'], AyahRef::new(3, 4));
    }

    #[test]
    fn saves_and_loads_a_file() {
        let dir = std::env::temp_dir().join(format!("quran-tty-persist-test-{}", std::process::id()));
        let path = dir.join("nested").join("state.toml");
        let s = Saved { last: Some(AyahRef::new(1, 5)), ..Default::default() };
        save(&path, &s).unwrap();
        assert_eq!(load(&path), s);
        assert_eq!(load(&dir.join("missing.toml")), Saved::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
