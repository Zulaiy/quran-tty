use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// Serves canned bytes and counts requests.
struct Canned {
    files: HashMap<String, Vec<u8>>,
    calls: AtomicUsize,
}

impl Canned {
    fn new(files: &[(&str, &[u8])]) -> Self {
        Self { files: files.iter().map(|(u, d)| (u.to_string(), d.to_vec())).collect(), calls: AtomicUsize::new(0) }
    }
}

impl Fetch for Canned {
    fn get(&self, url: &str, _limit: u64) -> Result<Vec<u8>> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.files.get(url).cloned().ok_or_else(|| anyhow::anyhow!("404 for {url}"))
    }
}

fn item(path: &str, url: &str, content: Option<&[u8]>) -> Item {
    Item { path: path.into(), url: url.into(), sha256: content.map(sha256_hex) }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("quran-tty-setup-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn manifest_lists_every_page_font_with_a_checksum() {
    let items = manifest();
    let pages: Vec<&Item> = items.iter().filter(|i| i.path.starts_with("fonts/qpc-v1/p")).collect();
    assert_eq!(pages.len(), 604);
    assert_eq!(pages[0].path, "fonts/qpc-v1/p1.ttf");
    assert!(pages[0].url.ends_with("/v1/ttf/p1.ttf"));
    assert_eq!(pages[603].path, "fonts/qpc-v1/p604.ttf");
    for p in &pages {
        let hash = p.sha256.as_ref().expect("page fonts are pinned");
        assert!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()), "{hash}");
    }
    // Every digest is different: no page font is a copy of another.
    let unique: std::collections::BTreeSet<_> = pages.iter().map(|p| p.sha256.clone()).collect();
    assert_eq!(unique.len(), 604);
    assert!(items.iter().any(|i| i.path == "fonts/qpc-v1/QCF_BSML.ttf" && i.sha256.is_some()));
    assert!(items.iter().any(|i| i.path == "fonts/open/AmiriQuran.ttf" && i.sha256.is_some()));
    assert!(items.iter().all(|i| i.url.starts_with("https://")));
}

#[test]
fn sha256_matches_a_known_vector() {
    assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
}

#[test]
fn fetches_what_is_missing_and_leaves_what_is_right() {
    let dir = temp_dir("resume");
    let items = vec![
        item("fonts/a.ttf", "https://x/a", Some(b"AAAA")),
        item("fonts/b.ttf", "https://x/b", Some(b"BBBB")),
        item("fonts/licence.txt", "https://x/l", None),
    ];
    // b is already there and correct.
    std::fs::create_dir_all(dir.join("fonts")).unwrap();
    std::fs::write(dir.join("fonts/b.ttf"), b"BBBB").unwrap();
    let net = Canned::new(&[("https://x/a", b"AAAA"), ("https://x/b", b"BBBB"), ("https://x/l", b"licence")]);

    let mut seen = Vec::new();
    let s = fetch_all(&dir, &items, &net, 3, |done, total| seen.push((done, total)));
    assert_eq!((s.already_there, s.fetched, s.bytes, s.failed.len()), (1, 2, 11, 0));
    assert_eq!(net.calls.load(Ordering::Relaxed), 2, "b must not be downloaded again");
    assert_eq!(seen.last(), Some(&(3, 3)));
    assert_eq!(std::fs::read(dir.join("fonts/a.ttf")).unwrap(), b"AAAA");

    // A second run has nothing to do.
    let s = fetch_all(&dir, &items, &net, 3, |_, _| {});
    assert_eq!((s.already_there, s.fetched), (3, 0));
    assert_eq!(net.calls.load(Ordering::Relaxed), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_with_the_wrong_content_is_never_written() {
    let dir = temp_dir("mismatch");
    let items = vec![item("fonts/a.ttf", "https://x/a", Some(b"the real font"))];
    let net = Canned::new(&[("https://x/a", b"something else")]);
    let s = fetch_all(&dir, &items, &net, 1, |_, _| {});
    assert_eq!(s.fetched, 0);
    assert_eq!(s.failed.len(), 1);
    assert!(s.failed[0].1.contains("checksum mismatch"), "{:?}", s.failed);
    assert!(!dir.join("fonts/a.ttf").exists());
    assert!(!dir.join("fonts/a.part").exists(), "no leftovers either");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_local_file_is_replaced() {
    let dir = temp_dir("damaged");
    let items = vec![item("fonts/a.ttf", "https://x/a", Some(b"good"))];
    std::fs::create_dir_all(dir.join("fonts")).unwrap();
    std::fs::write(dir.join("fonts/a.ttf"), b"truncat").unwrap();
    assert!(!is_present(&dir, &items[0]));
    let net = Canned::new(&[("https://x/a", b"good")]);
    let s = fetch_all(&dir, &items, &net, 1, |_, _| {});
    assert_eq!(s.fetched, 1);
    assert_eq!(std::fs::read(dir.join("fonts/a.ttf")).unwrap(), b"good");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn failures_are_reported_and_the_rest_still_arrives() {
    let dir = temp_dir("partial");
    let items = vec![item("fonts/a.ttf", "https://x/a", Some(b"A")), item("fonts/b.ttf", "https://x/b", Some(b"B"))];
    let net = Canned::new(&[("https://x/b", b"B")]);
    let s = fetch_all(&dir, &items, &net, 2, |_, _| {});
    assert_eq!(s.fetched, 1);
    assert_eq!(s.failed, vec![("fonts/a.ttf".to_string(), "download failed: 404 for https://x/a".to_string())]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn page_font_count_looks_only_at_page_fonts() {
    let dir = temp_dir("count");
    assert_eq!(page_fonts_present(&dir), (0, 604));
    std::fs::create_dir_all(dir.join("fonts/qpc-v1")).unwrap();
    for name in ["p1.ttf", "p604.ttf", "p605.ttf", "QCF_BSML.ttf"] {
        std::fs::write(dir.join("fonts/qpc-v1").join(name), b"x").unwrap();
    }
    assert_eq!(page_fonts_present(&dir), (2, 604));
    let _ = std::fs::remove_dir_all(&dir);
}
