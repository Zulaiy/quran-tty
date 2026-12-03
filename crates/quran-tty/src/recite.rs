//! Following the reader's own recitation.
//!
//! The recognition is Tilawa's (<https://github.com/yazinsai/tilawa>,
//! `@tilawa/core`), run as a small Node.js helper on this machine: quran-tty pipes
//! microphone audio into it and reads back, line by line, where the reciter
//! is and which mistakes it hears. Nothing is sent anywhere.
//!
//! `qtty setup recite` installs the helper and its model under
//! `<data>/recite/`. This module is the I/O half; `app/recite.rs` decides
//! what the app does with what is heard.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};

use quran_tty_audio::{find_program, Capture, Mic};
use quran_tty_core::{AyahRef, Result};

const HELPER: &str = include_str!("../assets/recite/helper.mjs");
const PACKAGE: &str = include_str!("../assets/recite/package.json");

/// Smallest Node.js the recogniser supports.
const MIN_NODE: (u32, u32) = (20, 12);
/// The smaller model: 25 MB, and fast enough to follow speech on a laptop.
const TIER: &str = "lite";

/// Where the helper, its packages and its model live.
pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("recite")
}

fn models_dir(data_dir: &Path) -> PathBuf {
    dir(data_dir).join("models")
}

/// How sure the recogniser is of the place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Still finding where in the Quran this is.
    Acquiring,
    /// Following with confidence.
    Locked,
    /// Two or more places fit what was heard.
    Ambiguous,
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Heard something off; not yet sure.
    Suspected,
    Confirmed,
    /// The reciter corrected themselves.
    Resolved,
    /// Too unclear to judge.
    Uncertain,
}

/// One line from the helper.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Loading: `stage` is "model", "reference" or "warmup".
    Progress { stage: String, fraction: f32 },
    Ready { model: String },
    Position { place: Place, at: AyahRef, word: u16 },
    Check { id: String, verdict: Verdict, class: String, at: AyahRef, word: u16 },
    /// The audio ended and every open question was settled.
    End { mistakes: u32 },
    Error(String),
    /// The helper's output closed.
    Closed,
}

/// Tilawa counts the words of 37:130 as four where quran-tty, following the
/// mushaf, has three (its last two are one word on the page).
pub fn local_word(at: AyahRef, word: u16) -> u16 {
    if (at.surah, at.ayah) == (37, 130) && word > 3 {
        word - 1
    } else {
        word
    }
}

pub fn parse_event(line: &str) -> Option<Event> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let num = |k: &str| v.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    let at = || AyahRef::new(num("surah") as u16, num("ayah") as u16);
    Some(match v.get("t")?.as_str()? {
        "progress" => Event::Progress {
            stage: text("stage"),
            fraction: v.get("fraction").and_then(|f| f.as_f64()).unwrap_or(0.0) as f32,
        },
        "ready" => Event::Ready { model: text("model") },
        "pos" => {
            let place = match text("state").as_str() {
                "locked" => Place::Locked,
                "ambiguous" => Place::Ambiguous,
                "lost" => Place::Lost,
                _ => Place::Acquiring,
            };
            let at = at();
            Event::Position { place, at, word: local_word(at, num("word") as u16) }
        }
        "chk" => {
            let verdict = match text("state").as_str() {
                "confirmed" => Verdict::Confirmed,
                "resolved" => Verdict::Resolved,
                "uncertain" => Verdict::Uncertain,
                _ => Verdict::Suspected,
            };
            let at = at();
            Event::Check { id: text("id"), verdict, class: text("cls"), at, word: local_word(at, num("word") as u16) }
        }
        "end" => Event::End { mistakes: num("mistakes") as u32 },
        "err" => Event::Error(text("msg")),
        _ => return None,
    })
}

/// "20.12.1" from `v20.12.1`.
fn node_version(node: &Path) -> Option<(u32, u32)> {
    let out = Command::new(node).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut parts = text.trim().trim_start_matches('v').split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// What is in place for reciting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub node: Option<PathBuf>,
    pub node_version: Option<(u32, u32)>,
    /// The helper's packages are installed.
    pub installed: bool,
    /// A model has been downloaded.
    pub model: bool,
}

impl Status {
    pub fn node_ok(&self) -> bool {
        self.node_version.is_some_and(|v| v >= MIN_NODE)
    }

    pub fn ready(&self) -> bool {
        self.node_ok() && self.installed && self.model
    }

    /// One line for the doctor.
    pub fn describe(&self) -> String {
        match (&self.node, self.node_version) {
            (None, _) => format!("needs Node.js {}.{} or newer (not found)", MIN_NODE.0, MIN_NODE.1),
            (Some(_), Some(v)) if v < MIN_NODE => {
                format!("needs Node.js {}.{} or newer (found {}.{})", MIN_NODE.0, MIN_NODE.1, v.0, v.1)
            }
            _ if !self.installed || !self.model => "not set up: run `qtty setup recite`".to_string(),
            (_, Some(v)) => format!("ready (Tilawa, Node.js {}.{})", v.0, v.1),
            (_, None) => "Node.js found but it would not report its version".to_string(),
        }
    }
}

/// A Node.js of quran-tty's own: the installer puts one here when the
/// system has none new enough.
fn own_node(data_dir: &Path) -> PathBuf {
    data_dir.join("node").join("bin").join(if cfg!(windows) { "node.exe" } else { "node" })
}

/// Which Node.js to use, given each candidate and the version it reports:
/// the first that is new enough, else the first there is (so the reader is
/// told what was found).
fn choose_node(candidates: Vec<(PathBuf, Option<(u32, u32)>)>) -> Option<(PathBuf, Option<(u32, u32)>)> {
    let good = candidates.iter().position(|(_, v)| v.is_some_and(|v| v >= MIN_NODE));
    let mut candidates = candidates;
    match good {
        Some(i) => Some(candidates.swap_remove(i)),
        None if candidates.is_empty() => None,
        None => Some(candidates.swap_remove(0)),
    }
}

/// The system's Node.js first, then quran-tty's own.
fn find_node(data_dir: &Path) -> Option<(PathBuf, Option<(u32, u32)>)> {
    let own = Some(own_node(data_dir)).filter(|p| p.is_file());
    let found = find_program("node").into_iter().chain(own).map(|p| {
        let version = node_version(&p);
        (p, version)
    });
    choose_node(found.collect())
}

/// npm beside the chosen Node.js when there is one, else on `PATH`.
fn find_npm(node: &Path) -> Option<PathBuf> {
    let beside = node.parent().map(|dir| dir.join(if cfg!(windows) { "npm.cmd" } else { "npm" }));
    beside.filter(|p| p.is_file()).or_else(|| find_program("npm"))
}

/// `PATH` with the chosen Node.js's folder first, so that npm (a script
/// that starts "node") and the packages' install steps run that same one.
fn path_with(node: &Path) -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = node.parent().map(Path::to_path_buf).into_iter().collect();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

pub fn status(data_dir: &Path) -> Status {
    let (node, node_version) = match find_node(data_dir) {
        Some((node, version)) => (Some(node), version),
        None => (None, None),
    };
    let installed = dir(data_dir).join("node_modules").join("@tilawa").join("core").join("package.json").is_file();
    let model = std::fs::read_dir(models_dir(data_dir)).is_ok_and(|mut d| d.next().is_some());
    Status { node, node_version, installed, model }
}

fn write_helper_files(data_dir: &Path) -> Result<PathBuf> {
    let dir = dir(data_dir);
    std::fs::create_dir_all(&dir)?;
    // Always from the copy inside this build, so helper and app agree.
    std::fs::write(dir.join("helper.mjs"), HELPER)?;
    std::fs::write(dir.join("package.json"), PACKAGE)?;
    Ok(dir)
}

/// A recitation being listened to.
pub struct Session {
    helper: Child,
    capture: Option<Capture>,
    rx: Receiver<Event>,
    /// What records the microphone, for the status line.
    pub mic: String,
}

impl Session {
    /// Start the helper and the microphone. `passage` (surah, first ayah,
    /// last ayah) tells the recogniser what is being recited; without it the
    /// reciter may start anywhere.
    pub fn start(data_dir: &Path, passage: Option<(u16, u16, u16)>) -> Result<Session> {
        let status = status(data_dir);
        anyhow::ensure!(status.ready(), "reciting is {}", status.describe());
        let node = status.node.expect("ready implies node");
        let dir = write_helper_files(data_dir)?;
        // The microphone first: if it cannot be opened there is no point
        // loading a model.
        let mic = Mic::open()?;
        let label = mic.label();
        let mut command = Command::new(node);
        command
            .current_dir(&dir)
            .arg("helper.mjs")
            .args(["--tier", TIER, "--rate", &mic.rate().to_string()])
            .arg("--cache")
            .arg(models_dir(data_dir));
        if let Some((surah, from, to)) = passage {
            command.arg("--passage").arg(format!("{surah}:{from}-{to}"));
        }
        let mut helper = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| anyhow::anyhow!("cannot start Node.js: {e}"))?;
        let stdin = helper.stdin.take().expect("piped");
        let stdout = helper.stdout.take().expect("piped");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if let Some(event) = parse_event(&line) {
                    if tx.send(event).is_err() {
                        return;
                    }
                }
            }
            let _ = tx.send(Event::Closed);
        });
        let capture = match mic.start(stdin) {
            Ok(c) => c,
            Err(e) => {
                let _ = helper.kill();
                let _ = helper.wait();
                return Err(e);
            }
        };
        Ok(Session { helper, capture: Some(capture), rx, mic: label })
    }

    /// Everything the helper has said since the last call.
    pub fn poll(&mut self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }

    /// Stop recording. The helper then settles what it heard and says
    /// [`Event::End`]; keep polling until [`Event::Closed`].
    pub fn stop(&mut self) {
        self.capture = None;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.capture = None;
        let _ = self.helper.kill();
        let _ = self.helper.wait();
    }
}

/// Remove the runtime's binaries for other operating systems: the package
/// ships all of them, several hundred megabytes that this machine never
/// loads.
fn prune_other_platforms(dir: &Path) -> u64 {
    let keep = match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        other => other,
    };
    let bin = dir.join("node_modules").join("onnxruntime-node").join("bin");
    let mut freed = 0;
    let Ok(versions) = std::fs::read_dir(&bin) else { return 0 };
    for version in versions.flatten() {
        let Ok(platforms) = std::fs::read_dir(version.path()) else { continue };
        for platform in platforms.flatten() {
            let name = platform.file_name();
            if platform.path().is_dir() && matches!(name.to_str(), Some("win32" | "darwin" | "linux")) && name != keep {
                freed += dir_size(&platform.path());
                let _ = std::fs::remove_dir_all(platform.path());
            }
        }
    }
    freed
}

fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// `qtty setup recite`: install the helper's packages and download the model.
/// Returns whether reciting is ready afterwards.
pub fn setup(data_dir: &Path, out: &mut dyn Write) -> Result<bool> {
    writeln!(out, "qtty setup recite — follow your own recitation")?;
    writeln!(out)?;
    writeln!(out, "  Recognition is Tilawa (github.com/yazinsai/tilawa), which runs on this")?;
    writeln!(out, "  machine under Node.js. Your voice is not sent anywhere.")?;
    writeln!(out)?;
    let before = status(data_dir);
    match (&before.node, before.node_version) {
        (Some(node), Some(v)) if before.node_ok() => writeln!(out, "  node       {} (v{}.{})", node.display(), v.0, v.1)?,
        _ => {
            writeln!(out, "  node       {}", before.describe())?;
            writeln!(out, "             Install Node.js from nodejs.org, then run this again.")?;
            return Ok(false);
        }
    }
    let node = before.node.clone().expect("checked above");
    let Some(npm) = find_npm(&node) else {
        writeln!(out, "  npm        not found (it normally comes with Node.js)")?;
        return Ok(false);
    };
    let dir = write_helper_files(data_dir)?;
    writeln!(out, "  packages   installing into {} …", dir.display())?;
    out.flush()?;
    let installed = Command::new(&npm)
        .current_dir(&dir)
        .args(["install", "--omit=dev", "--no-audit", "--no-fund", "--loglevel=error"])
        .env("PATH", path_with(&node))
        // The runtime would otherwise fetch GPU libraries quran-tty does not use.
        .env("ONNXRUNTIME_NODE_INSTALL_CUDA", "skip")
        .stdin(Stdio::null())
        .status()
        .map_err(|e| anyhow::anyhow!("cannot run npm: {e}"))?;
    if !installed.success() {
        writeln!(out, "  packages   npm install failed (see above)")?;
        return Ok(false);
    }
    let freed = prune_other_platforms(&dir);
    writeln!(
        out,
        "  packages   installed, {:.0} MB (removed {:.0} MB of other systems' binaries)",
        dir_size(&dir.join("node_modules")) as f64 / 1_048_576.0,
        freed as f64 / 1_048_576.0
    )?;

    writeln!(out, "  model      downloading and loading ({TIER}) …")?;
    out.flush()?;
    let node = before.node.expect("checked above");
    let mut helper = Command::new(node)
        .current_dir(&dir)
        .arg("helper.mjs")
        .args(["--warm", "--tier", TIER, "--cache"])
        .arg(models_dir(data_dir))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| anyhow::anyhow!("cannot start Node.js: {e}"))?;
    let mut ready = false;
    let mut error = None;
    for line in BufReader::new(helper.stdout.take().expect("piped")).lines() {
        match parse_event(&line?) {
            Some(Event::Ready { .. }) => ready = true,
            Some(Event::Error(e)) => error = Some(e),
            _ => {}
        }
    }
    let _ = helper.wait();
    if let Some(e) = error {
        writeln!(out, "  model      failed: {e}")?;
        return Ok(false);
    }
    let after = status(data_dir);
    writeln!(out, "  model      {:.0} MB in place", dir_size(&models_dir(data_dir)) as f64 / 1_048_576.0)?;
    let (mic, mic_ok) = Mic::describe_available();
    writeln!(out, "  microphone {mic}")?;
    writeln!(out)?;
    let ok = ready && after.ready();
    if ok && mic_ok {
        writeln!(out, "Ready. In qtty, press r and start reciting.")?;
    } else if ok {
        writeln!(out, "The recogniser is ready, but there is no way to record yet (see above).")?;
    } else {
        writeln!(out, "Not finished. Run `qtty setup recite` again.")?;
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_lines_parse() {
        assert_eq!(
            parse_event(r#"{"t":"pos","state":"locked","surah":18,"ayah":10,"word":3,"ms":1900,"conf":0.9}"#),
            Some(Event::Position { place: Place::Locked, at: AyahRef::new(18, 10), word: 3 })
        );
        assert_eq!(
            parse_event(r#"{"t":"pos","state":"acquiring","surah":0,"ayah":0,"word":0,"ms":0,"conf":0}"#),
            Some(Event::Position { place: Place::Acquiring, at: AyahRef::new(0, 0), word: 0 })
        );
        assert_eq!(
            parse_event(r#"{"t":"chk","id":"18:11:1#1","state":"confirmed","cls":"skipped_passage","surah":18,"ayah":11,"word":1,"ms":33240}"#),
            Some(Event::Check {
                id: "18:11:1#1".into(),
                verdict: Verdict::Confirmed,
                class: "skipped_passage".into(),
                at: AyahRef::new(18, 11),
                word: 1
            })
        );
        assert_eq!(
            parse_event(r#"{"t":"progress","stage":"model","fraction":0.25}"#),
            Some(Event::Progress { stage: "model".into(), fraction: 0.25 })
        );
        assert_eq!(parse_event(r#"{"t":"ready","model":"tilawa-v2-lite","tier":"lite"}"#), Some(Event::Ready { model: "tilawa-v2-lite".into() }));
        assert_eq!(parse_event(r#"{"t":"end","mistakes":2}"#), Some(Event::End { mistakes: 2 }));
        assert_eq!(parse_event(r#"{"t":"err","msg":"no model"}"#), Some(Event::Error("no model".into())));
        // Anything else is ignored rather than trusted.
        assert_eq!(parse_event("warning: something"), None);
        assert_eq!(parse_event(r#"{"t":"mystery"}"#), None);
        assert_eq!(parse_event(""), None);
    }

    #[test]
    fn word_numbers_match_the_mushaf() {
        assert_eq!(local_word(AyahRef::new(37, 130), 3), 3);
        assert_eq!(local_word(AyahRef::new(37, 130), 4), 3);
        assert_eq!(local_word(AyahRef::new(37, 129), 4), 4);
    }

    #[test]
    fn a_new_enough_node_is_preferred_wherever_it_is() {
        let p = |s: &str| PathBuf::from(s);
        // The system's is fine: use it.
        assert_eq!(
            choose_node(vec![(p("/usr/bin/node"), Some((22, 3))), (p("/data/node/bin/node"), Some((22, 9)))]),
            Some((p("/usr/bin/node"), Some((22, 3))))
        );
        // The system's is too old: quran-tty's own.
        assert_eq!(
            choose_node(vec![(p("/usr/bin/node"), Some((18, 19))), (p("/data/node/bin/node"), Some((22, 9)))]),
            Some((p("/data/node/bin/node"), Some((22, 9))))
        );
        // Neither will do: report the first, so its version can be shown.
        assert_eq!(
            choose_node(vec![(p("/usr/bin/node"), Some((18, 19))), (p("/data/node/bin/node"), None)]),
            Some((p("/usr/bin/node"), Some((18, 19))))
        );
        assert_eq!(choose_node(vec![]), None);
        assert_eq!(MIN_NODE, (20, 12));
        assert_eq!(choose_node(vec![(p("a"), Some((20, 11))), (p("b"), Some((20, 12)))]).unwrap().0, p("b"));
    }

    #[test]
    fn npm_runs_with_its_own_node_first_on_the_path() {
        let node = Path::new("/data/node/bin/node");
        let path = path_with(node);
        let first = std::env::split_paths(&path).next().unwrap();
        assert_eq!(first, Path::new("/data/node/bin"));
        // No npm beside a node that does not exist: fall back to PATH (or none).
        assert_eq!(find_npm(Path::new("/nonexistent/bin/node")), find_program("npm"));
    }

    #[test]
    fn status_says_what_is_missing() {
        let none = Status { node: None, node_version: None, installed: false, model: false };
        assert!(!none.ready());
        assert!(none.describe().contains("needs Node.js 20.12"));
        let old = Status { node: Some("node".into()), node_version: Some((18, 19)), installed: true, model: true };
        assert!(!old.ready());
        assert!(old.describe().contains("found 18.19"));
        let bare = Status { node: Some("node".into()), node_version: Some((22, 3)), installed: false, model: false };
        assert_eq!(bare.describe(), "not set up: run `qtty setup recite`");
        let ready = Status { node: Some("node".into()), node_version: Some((22, 3)), installed: true, model: true };
        assert!(ready.ready());
        assert_eq!(ready.describe(), "ready (Tilawa, Node.js 22.3)");
    }

    #[test]
    fn the_helper_and_its_package_file_are_embedded() {
        assert!(HELPER.contains("@tilawa/core/node"));
        let package: serde_json::Value = serde_json::from_str(PACKAGE).unwrap();
        // Exact versions: a different recogniser could number words differently.
        assert_eq!(package["dependencies"]["@tilawa/core"], "2.0.1");
        assert!(package["dependencies"]["onnxruntime-node"].as_str().unwrap().chars().next().unwrap().is_ascii_digit());
    }
}
