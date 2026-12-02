//! `quran-tty setup`: fetch what quran-tty needs to draw the mushaf.
//!
//! The page fonts are the property of the King Fahd Glorious Quran Printing
//! Complex. quran-tty does not ship them; this fetches them once, unmodified, from
//! their public source to the user's own machine, and checks every file
//! against a SHA-256 recorded when the fonts were verified against the page
//! layout. A file that does not match is not written.
//!
//! Setup is resumable: files already present and correct are left alone.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use sha2::{Digest, Sha256};
use quran_tty_core::Result;

/// SHA-256 of `p1.ttf` .. `p604.ttf`, one hex digest per line.
const PAGE_FONT_SHA256: &str = include_str!("page_font_sha256.txt");
const PAGE_FONT_URL: &str = "https://static-cdn.tarteel.ai/qul/fonts/quran_fonts/v1/ttf/";
const QPC_FONTS: &str =
    "https://raw.githubusercontent.com/mustafa0x/qpc-fonts/8a4f39d563ea69c994416a1692827e38156c548d/";
const AMIRI: &str = "https://raw.githubusercontent.com/google/fonts/main/ofl/amiriquran/";

/// No single file is anywhere near this; a larger answer is refused.
const MAX_FILE_BYTES: u64 = 8 << 20;
const MAX_DB_BYTES: u64 = 256 << 20;

/// One file setup is responsible for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Path under the data directory, with `/` separators.
    pub path: String,
    pub url: String,
    /// Expected SHA-256 in lower-case hex. `None`: any content is accepted
    /// (licence texts).
    pub sha256: Option<String>,
}

/// Everything setup fetches, in order.
pub fn manifest() -> Vec<Item> {
    let mut items: Vec<Item> = PAGE_FONT_SHA256
        .lines()
        .filter(|l| !l.trim().is_empty())
        .enumerate()
        .map(|(i, hash)| Item {
            path: format!("fonts/qpc-v1/p{}.ttf", i + 1),
            url: format!("{PAGE_FONT_URL}p{}.ttf", i + 1),
            sha256: Some(hash.trim().to_string()),
        })
        .collect();
    items.push(Item {
        path: "fonts/qpc-v1/QCF_BSML.ttf".into(),
        url: format!("{QPC_FONTS}mushaf/QCF_BSML.TTF"),
        sha256: Some("6a6f234ee351be146e46e897f4cd47610df0b078a82888e5ca15f313f813698c".into()),
    });
    items.push(Item {
        path: "fonts/open/AmiriQuran.ttf".into(),
        url: format!("{AMIRI}AmiriQuran-Regular.ttf"),
        sha256: Some("e2a47644762d16bdfb6d33e0d8db8c6ff30beae84150ef5a705316bbd829455c".into()),
    });
    items.push(Item { path: "fonts/open/AmiriQuran-OFL.txt".into(), url: format!("{AMIRI}OFL.txt"), sha256: None });
    items
}

pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

fn local(dir: &Path, item: &Item) -> PathBuf {
    item.path.split('/').fold(dir.to_path_buf(), |p, part| p.join(part))
}

/// Is this item already in place and correct?
pub fn is_present(dir: &Path, item: &Item) -> bool {
    match (std::fs::read(local(dir, item)), &item.sha256) {
        (Ok(data), Some(want)) => sha256_hex(&data) == *want,
        (Ok(data), None) => !data.is_empty(),
        (Err(_), _) => false,
    }
}

/// How many of the 604 page fonts exist (existence only, no hashing).
pub fn page_fonts_present(dir: &Path) -> (usize, usize) {
    let total = PAGE_FONT_SHA256.lines().filter(|l| !l.trim().is_empty()).count();
    let fonts = dir.join("fonts").join("qpc-v1");
    let have = (1..=total).filter(|n| fonts.join(format!("p{n}.ttf")).is_file()).count();
    (have, total)
}

/// Where bytes come from. A trait so tests need no network.
pub trait Fetch: Sync {
    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>>;
}

/// The real thing: HTTPS with the platform's trust store, honouring the
/// usual proxy environment variables.
pub struct Http(ureq::Agent);

impl Http {
    pub fn new() -> Self {
        let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .timeout_global(Some(Duration::from_secs(60)))
            .user_agent(concat!("quran-tty/", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent();
        Self(agent)
    }
}

impl Default for Http {
    fn default() -> Self {
        Self::new()
    }
}

impl Fetch for Http {
    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>> {
        let mut last = None;
        for attempt in 0..3u32 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(400 << attempt));
            }
            match self.0.get(url).call() {
                Ok(mut response) => match response.body_mut().with_config().limit(limit).read_to_vec() {
                    Ok(data) => return Ok(data),
                    Err(e) => last = Some(e),
                },
                // A wrong address will not get better by asking again.
                Err(e @ ureq::Error::StatusCode(400..=499)) => return Err(e.into()),
                Err(e) => last = Some(e),
            }
        }
        Err(last.expect("the loop ran").into())
    }
}

/// What happened to one item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    AlreadyThere,
    Fetched(usize),
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub already_there: usize,
    pub fetched: usize,
    pub bytes: usize,
    /// Path and reason, in manifest order.
    pub failed: Vec<(String, String)>,
}

fn fetch_one(dir: &Path, item: &Item, fetch: &dyn Fetch) -> Outcome {
    if is_present(dir, item) {
        return Outcome::AlreadyThere;
    }
    let data = match fetch.get(&item.url, MAX_FILE_BYTES) {
        Ok(d) => d,
        Err(e) => return Outcome::Failed(format!("download failed: {e}")),
    };
    if let Some(want) = &item.sha256 {
        let got = sha256_hex(&data);
        if got != *want {
            return Outcome::Failed(format!("checksum mismatch (got {}…), not written", &got[..12]));
        }
    } else if data.is_empty() {
        return Outcome::Failed("empty file".into());
    }
    let dest = local(dir, item);
    let write = || -> std::io::Result<()> {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Write beside the destination and rename, so a half-written file
        // is never mistaken for a font.
        let part = dest.with_extension("part");
        std::fs::write(&part, &data)?;
        std::fs::rename(&part, &dest)
    };
    match write() {
        Ok(()) => Outcome::Fetched(data.len()),
        Err(e) => Outcome::Failed(format!("cannot write {}: {e}", dest.display())),
    }
}

/// Bring `dir` in line with `items`, `workers` downloads at a time.
/// `progress(done, total)` is called from this thread after each item.
pub fn fetch_all(
    dir: &Path,
    items: &[Item],
    fetch: &dyn Fetch,
    workers: usize,
    mut progress: impl FnMut(usize, usize),
) -> Summary {
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<(usize, Outcome)>();
    let mut outcomes: BTreeMap<usize, Outcome> = BTreeMap::new();
    std::thread::scope(|scope| {
        for _ in 0..workers.clamp(1, 8) {
            let tx = tx.clone();
            let next = &next;
            scope.spawn(move || loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(i) else { break };
                if tx.send((i, fetch_one(dir, item, fetch))).is_err() {
                    break;
                }
            });
        }
        drop(tx);
        for (i, outcome) in rx {
            outcomes.insert(i, outcome);
            progress(outcomes.len(), items.len());
        }
    });
    let mut summary = Summary::default();
    for (i, outcome) in outcomes {
        match outcome {
            Outcome::AlreadyThere => summary.already_there += 1,
            Outcome::Fetched(n) => {
                summary.fetched += 1;
                summary.bytes += n;
            }
            Outcome::Failed(why) => summary.failed.push((items[i].path.clone(), why)),
        }
    }
    summary
}

/// The database: found, or fetched from `QURAN_TTY_DB_URL` when that is set.
fn ensure_database(dir: &Path, fetch: &dyn Fetch, out: &mut dyn Write) -> Result<bool> {
    let db = dir.join(quran_tty_data::DB_FILE);
    if db.is_file() {
        writeln!(out, "  database   {} (found)", db.display())?;
        return Ok(true);
    }
    let Some(url) = std::env::var("QURAN_TTY_DB_URL").ok().filter(|u| !u.is_empty()) else {
        writeln!(out, "  database   {} is missing", db.display())?;
        writeln!(out, "             Build it with:  python3 -I scripts/fetch_extras.py")?;
        writeln!(out, "                             python3 -I scripts/build_db.py build")?;
        writeln!(out, "             or set QURAN_TTY_DB_URL to a copy of quran-tty.db and run setup again.")?;
        return Ok(false);
    };
    writeln!(out, "  database   fetching {url}")?;
    let data = fetch.get(&url, MAX_DB_BYTES)?;
    if let Some(want) = std::env::var("QURAN_TTY_DB_SHA256").ok().filter(|h| !h.is_empty()) {
        anyhow::ensure!(sha256_hex(&data) == want.to_ascii_lowercase(), "the database does not match QURAN_TTY_DB_SHA256");
    }
    anyhow::ensure!(data.starts_with(b"SQLite format 3\0"), "{url} is not an SQLite database");
    std::fs::create_dir_all(dir)?;
    let part = db.with_extension("part");
    std::fs::write(&part, &data)?;
    std::fs::rename(&part, &db)?;
    writeln!(out, "  database   {} ({} bytes)", db.display(), data.len())?;
    Ok(true)
}

/// The `quran-tty setup` command. Returns whether everything is now in place.
pub fn run(dir: &Path, fetch: &dyn Fetch, out: &mut dyn Write, live: bool) -> Result<bool> {
    writeln!(out, "quran-tty setup — data directory: {}", dir.display())?;
    writeln!(out)?;
    writeln!(out, "  The page fonts are the property of the King Fahd Glorious Quran")?;
    writeln!(out, "  Printing Complex. quran-tty fetches them unmodified, for use on this machine.")?;
    writeln!(out)?;
    let database = ensure_database(dir, fetch, out)?;

    let items = manifest();
    let mut last = 0usize;
    let summary = fetch_all(dir, &items, fetch, 4, |done, total| {
        // A live bar on a terminal; otherwise a line every hundred files.
        if live {
            let filled = done * 30 / total.max(1);
            let _ = write!(out, "\r  fonts      [{}{}] {done} / {total}", "#".repeat(filled), ".".repeat(30 - filled));
            let _ = out.flush();
        } else if done == total || done >= last + 100 {
            last = done;
            let _ = writeln!(out, "  fonts      {done} / {total}");
        }
    });
    if live {
        writeln!(out)?;
    }
    writeln!(
        out,
        "  fonts      {} already there, {} fetched ({:.1} MB), {} failed",
        summary.already_there,
        summary.fetched,
        summary.bytes as f64 / 1_048_576.0,
        summary.failed.len()
    )?;
    for (path, why) in summary.failed.iter().take(10) {
        writeln!(out, "             {path}: {why}")?;
    }
    if summary.failed.len() > 10 {
        writeln!(out, "             … and {} more", summary.failed.len() - 10)?;
    }
    writeln!(out)?;
    let ok = database && summary.failed.is_empty();
    if ok {
        writeln!(out, "Ready. Run `quran-tty` to start reading.")?;
    } else if !summary.failed.is_empty() {
        writeln!(out, "Not finished. Run `quran-tty setup` again to fetch what is missing.")?;
    } else {
        writeln!(out, "Fonts are in place; the database is still missing (see above).")?;
    }
    Ok(ok)
}

#[cfg(test)]
mod tests;
