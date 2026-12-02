//! Tafsir: commentary on an ayah.
//!
//! quran-tty ships no tafsir. The text for an ayah is fetched from the
//! quran.com API when the reader first asks for it and kept under
//! `<data>/tafsir/<id>/`, so what has been read once is there offline.
//! The works belong to their authors and publishers; quran-tty says where
//! each comes from.
//!
//! The API sends HTML. [`blocks`] turns it into headings and paragraphs,
//! and sorts paragraphs into ones a terminal can show as text and ones in
//! Arabic script, which quran-tty draws itself.

use std::path::{Path, PathBuf};

use quran_tty_core::{AyahRef, Result};

use crate::setup::Fetch;

pub const SOURCES_URL: &str = "https://api.quran.com/api/v4/resources/tafsirs";

/// The tafsir opened until the reader chooses another.
pub const DEFAULT: (u32, &str) = (169, "Ibn Kathir (Abridged)");

const MAX_ENTRY_BYTES: u64 = 8 << 20;

pub fn ayah_url(resource_id: u32, at: AyahRef) -> String {
    format!("https://api.quran.com/api/v4/tafsirs/{resource_id}/by_ayah/{}:{}", at.surah, at.ayah)
}

/// One tafsir on offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub resource_id: u32,
    pub name: String,
    pub author: String,
    /// Lower-case language name, e.g. "english", "arabic".
    pub language: String,
}

/// The list of tafsirs, sorted by language and then name.
pub fn parse_sources(json: &[u8]) -> Result<Vec<Source>> {
    let doc: serde_json::Value = serde_json::from_slice(json)?;
    let list = doc
        .get("tafsirs")
        .and_then(|t| t.as_array())
        .ok_or_else(|| anyhow::anyhow!("the answer has no list of tafsirs"))?;
    let text = |v: &serde_json::Value, key: &str| v.get(key).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    let mut items: Vec<Source> = list
        .iter()
        .filter_map(|t| {
            let resource_id = u32::try_from(t.get("id")?.as_u64()?).ok()?;
            let name = text(t, "name");
            if name.is_empty() {
                return None;
            }
            Some(Source {
                resource_id,
                name,
                author: text(t, "author_name"),
                language: text(t, "language_name").to_lowercase(),
            })
        })
        .collect();
    anyhow::ensure!(!items.is_empty(), "the list of tafsirs is empty");
    items.sort_by(|a, b| (a.language.as_str(), a.name.as_str()).cmp(&(b.language.as_str(), b.name.as_str())));
    Ok(items)
}

/// A piece of a tafsir entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading(String),
    /// A paragraph the terminal can show as text.
    Text(String),
    /// A paragraph in Arabic script: drawn as a picture where the terminal
    /// can show one, since terminals do not join Arabic letters reliably.
    Arabic(String),
}

impl Block {
    pub fn text(&self) -> &str {
        match self {
            Block::Heading(s) | Block::Text(s) | Block::Arabic(s) => s,
        }
    }
}

/// What a tafsir says about an ayah.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The ayahs this text covers. Many tafsirs comment on several ayahs
    /// together; the same entry then answers for each of them.
    pub covers: Vec<AyahRef>,
    /// Empty when the tafsir has nothing for this ayah.
    pub blocks: Vec<Block>,
}

impl Entry {
    /// "2:255", or "2:255–257" for a group.
    pub fn covers_label(&self) -> String {
        match (self.covers.first(), self.covers.last()) {
            (Some(a), Some(b)) if a == b => a.to_string(),
            (Some(a), Some(b)) if a.surah == b.surah => format!("{a}–{}", b.ayah),
            (Some(a), Some(b)) => format!("{a} – {b}"),
            _ => String::new(),
        }
    }
}

fn is_arabic_script(c: char) -> bool {
    matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Whether a paragraph is written in Arabic script: its letters decide,
/// so an English sentence quoting one Arabic word stays text.
fn mostly_arabic(s: &str) -> bool {
    let (mut arabic, mut other) = (0usize, 0usize);
    for c in s.chars().filter(|c| c.is_alphabetic()) {
        if is_arabic_script(c) {
            arabic += 1;
        } else {
            other += 1;
        }
    }
    arabic > other
}

fn decode_entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "hellip" => '…',
        _ => {
            let code = name.strip_prefix('#')?;
            let n = match code.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => code.parse().ok()?,
            };
            char::from_u32(n).filter(|c| !c.is_control())?
        }
    })
}

/// Headings and paragraphs from the API's HTML. Tags other than block
/// boundaries are dropped, keeping their text; nothing is interpreted as
/// markup beyond that.
pub fn blocks(html: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut heading = false;
    let mut flush = |text: &mut String, heading: bool| {
        let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
        text.clear();
        if clean.is_empty() {
            return;
        }
        out.push(if heading {
            Block::Heading(clean)
        } else if mostly_arabic(&clean) {
            Block::Arabic(clean)
        } else {
            Block::Text(clean)
        });
    };
    let mut rest = html;
    while let Some(c) = rest.chars().next() {
        if c == '<' {
            // A tag starts with a letter, '/' or '!' and runs to the next
            // '>'; any other '<' is text.
            let opens_tag = rest[1..].chars().next().is_some_and(|n| n.is_ascii_alphabetic() || n == '/' || n == '!');
            let Some(end) = rest.find('>').filter(|_| opens_tag) else {
                text.push('<');
                rest = &rest[1..];
                continue;
            };
            let tag = rest[1..end].trim();
            let closing = tag.starts_with('/');
            let name: String =
                tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
            let is_heading = matches!(name.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
            if is_heading || matches!(name.as_str(), "p" | "div" | "br" | "li" | "ul" | "ol" | "blockquote" | "tr" | "hr") {
                flush(&mut text, heading);
                heading = is_heading && !closing;
            }
            rest = &rest[end + 1..];
        } else if c == '&' {
            let decoded = rest[1..]
                .find(';')
                .filter(|len| *len <= 8)
                .and_then(|len| decode_entity(&rest[1..1 + len]).map(|ch| (ch, len + 2)));
            match decoded {
                Some((ch, used)) => {
                    text.push(ch);
                    rest = &rest[used..];
                }
                None => {
                    text.push('&');
                    rest = &rest[1..];
                }
            }
        } else {
            // Control characters (an escape sequence, say) never reach the
            // terminal.
            text.push(if c.is_control() { ' ' } else { c });
            rest = &rest[c.len_utf8()..];
        }
    }
    flush(&mut text, heading);
    out
}

/// Read one answer of the by-ayah endpoint.
pub fn parse_entry(json: &[u8], asked: AyahRef) -> Result<Entry> {
    let doc: serde_json::Value = serde_json::from_slice(json)?;
    let t = doc.get("tafsir").ok_or_else(|| anyhow::anyhow!("the answer has no tafsir in it"))?;
    let mut covers: Vec<AyahRef> = t
        .get("verses")
        .and_then(|v| v.as_object())
        .map(|verses| {
            verses
                .keys()
                .filter_map(|key| {
                    let (s, a) = key.split_once(':')?;
                    Some(AyahRef::new(s.parse().ok()?, a.parse().ok()?))
                })
                .collect()
        })
        .unwrap_or_default();
    covers.sort_by_key(|at| (at.surah, at.ayah));
    if covers.is_empty() {
        covers.push(asked);
    }
    let html = t.get("text").and_then(|x| x.as_str()).unwrap_or("");
    Ok(Entry { covers, blocks: blocks(html) })
}

/// Entries kept on disk, one file per ayah and tafsir.
pub struct Shelf {
    dir: PathBuf,
}

impl Shelf {
    pub fn new(data_dir: &Path) -> Self {
        Self { dir: data_dir.join("tafsir") }
    }

    fn path(&self, resource_id: u32, at: AyahRef) -> PathBuf {
        self.dir.join(resource_id.to_string()).join(format!("{:03}{:03}.json", at.surah, at.ayah))
    }

    /// The entry read before, if any. A file that no longer parses is
    /// treated as absent, so it is fetched again.
    pub fn cached(&self, resource_id: u32, at: AyahRef) -> Option<Entry> {
        let json = std::fs::read(self.path(resource_id, at)).ok()?;
        parse_entry(&json, at).ok()
    }

    /// Fetch the entry and keep it, under every ayah it covers.
    pub fn fetch(&self, http: &dyn Fetch, resource_id: u32, at: AyahRef) -> Result<Entry> {
        let json = http.get(&ayah_url(resource_id, at), MAX_ENTRY_BYTES)?;
        let entry = parse_entry(&json, at)?;
        // Keeping it is a convenience; failing to must not hide the text.
        let mut keep = entry.covers.clone();
        if !keep.contains(&at) {
            keep.push(at);
        }
        for verse in keep {
            let path = self.path(resource_id, verse);
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let part = path.with_extension("part");
            if std::fs::write(&part, &json).is_ok() {
                let _ = std::fs::rename(&part, &path);
            }
        }
        Ok(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn html_becomes_headings_and_paragraphs() {
        let html = "<h2>The  Meaning</h2><p>First <span class=\"blue\">quoted</span> words.</p>\n<p>\n</p><p>Second &amp; last.</p>";
        assert_eq!(
            blocks(html),
            vec![
                Block::Heading("The Meaning".into()),
                Block::Text("First quoted words.".into()),
                Block::Text("Second & last.".into()),
            ]
        );
        // Text with no tags at all is one paragraph.
        assert_eq!(blocks("just words"), vec![Block::Text("just words".into())]);
        assert_eq!(blocks(""), vec![]);
        assert_eq!(blocks("<p> </p>"), vec![]);
        // Line breaks and list items start new paragraphs.
        assert_eq!(
            blocks("one<br>two<br/>three<ul><li>four</li><li>five</li></ul>"),
            ["one", "two", "three", "four", "five"].map(|s| Block::Text(s.into())).to_vec()
        );
    }

    #[test]
    fn arabic_paragraphs_are_told_apart() {
        let html = "<p>He said,</p><p>يُؤْمِنُونَ بِالْغَيْبِ</p><p>(They believe) means faith, or إيمان in Arabic.</p>";
        assert_eq!(
            blocks(html),
            vec![
                Block::Text("He said,".into()),
                Block::Arabic("يُؤْمِنُونَ بِالْغَيْبِ".into()),
                Block::Text("(They believe) means faith, or إيمان in Arabic.".into()),
            ]
        );
        // An Arabic tafsir: spans inside a paragraph do not split it.
        let html = "<p lang=\"ar\" class=\"ar \">وقوله : <span class=\"arabic qpc-hafs\">( الله الصمد )</span> قال</p>";
        assert_eq!(blocks(html), vec![Block::Arabic("وقوله : ( الله الصمد ) قال".into())]);
        // Digits and punctuation alone are not Arabic.
        assert_eq!(blocks("<p>12:3 —</p>"), vec![Block::Text("12:3 —".into())]);
    }

    #[test]
    fn entities_and_stray_markup_are_harmless() {
        assert_eq!(blocks("a &lt;b&gt; &quot;c&quot; &#39;d&#x27; e&nbsp;f"), vec![Block::Text("a <b> \"c\" 'd' e f".into())]);
        // Not an entity: kept as written.
        assert_eq!(blocks("R&D; & more &unknown; &#0; &"), vec![Block::Text("R&D; & more &unknown; &#0; &".into())]);
        // A lone '<' is text, not a reason to lose the rest.
        assert_eq!(blocks("x < y and more"), vec![Block::Text("x < y and more".into())]);
        assert_eq!(blocks("if a < b then c > d"), vec![Block::Text("if a < b then c > d".into())]);
        // Escape sequences do not survive.
        assert_eq!(blocks("a\u{1b}[31mb\u{7}c"), vec![Block::Text("a [31mb c".into())]);
        // Scripts and attributes carry nothing over but their text.
        assert_eq!(blocks("<p onclick=\"x()\">safe</p>"), vec![Block::Text("safe".into())]);
    }

    #[test]
    fn an_entry_knows_which_ayahs_it_covers() {
        let json = br#"{"tafsir":{"verses":{"2:257":{"id":264},"2:255":{"id":262},"2:256":{"id":263}},"resource_id":817,"text":"<p lang=\"en\">One note for three ayahs.</p>"}}"#;
        let entry = parse_entry(json, AyahRef::new(2, 256)).unwrap();
        assert_eq!(entry.covers, vec![AyahRef::new(2, 255), AyahRef::new(2, 256), AyahRef::new(2, 257)]);
        assert_eq!(entry.covers_label(), "2:255–257");
        assert_eq!(entry.blocks, vec![Block::Text("One note for three ayahs.".into())]);

        let single = parse_entry(br#"{"tafsir":{"verses":{"1:2":{"id":2}},"text":""}}"#, AyahRef::new(1, 2)).unwrap();
        assert_eq!(single.covers_label(), "1:2");
        assert!(single.blocks.is_empty());
        // No verse list: the ayah asked for.
        let bare = parse_entry(br#"{"tafsir":{"text":"x"}}"#, AyahRef::new(3, 4)).unwrap();
        assert_eq!(bare.covers, vec![AyahRef::new(3, 4)]);

        assert!(parse_entry(br#"{"error":"not found"}"#, AyahRef::new(1, 1)).is_err());
        assert!(parse_entry(b"<html>", AyahRef::new(1, 1)).is_err());
    }

    #[test]
    fn sources_are_listed_by_language() {
        let json = br#"{"tafsirs":[
            {"id":169,"name":"Ibn Kathir (Abridged)","author_name":"Hafiz Ibn Kathir","language_name":"english"},
            {"id":16,"name":"Tafsir Muyassar","author_name":"x","language_name":"arabic"},
            {"id":168,"name":"Ma'arif al-Qur'an","author_name":"Mufti Muhammad Shafi","language_name":"English"},
            {"id":5,"name":"","language_name":"english"},
            {"name":"no id"}
        ]}"#;
        let sources = parse_sources(json).unwrap();
        assert_eq!(sources.iter().map(|s| s.resource_id).collect::<Vec<_>>(), vec![16, 169, 168]);
        assert_eq!(sources[2].language, "english");
        assert_eq!(sources[1].author, "Hafiz Ibn Kathir");
        assert!(parse_sources(br#"{"tafsirs":[]}"#).is_err());
        assert!(parse_sources(br#"{}"#).is_err());
    }

    struct Canned {
        body: &'static [u8],
        asked: Mutex<Vec<String>>,
    }

    impl Fetch for Canned {
        fn get(&self, url: &str, _max: u64) -> Result<Vec<u8>> {
            self.asked.lock().unwrap().push(url.to_string());
            Ok(self.body.to_vec())
        }
    }

    #[test]
    fn a_fetched_entry_is_kept_for_every_ayah_it_covers() {
        let dir = std::env::temp_dir().join(format!("quran-tty-tafsir-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let shelf = Shelf::new(&dir);
        let at = AyahRef::new(2, 256);
        assert_eq!(shelf.cached(817, at), None);
        let http = Canned {
            body: br#"{"tafsir":{"verses":{"2:255":{},"2:256":{},"2:257":{}},"text":"<p>Shared.</p>"}}"#,
            asked: Mutex::new(Vec::new()),
        };
        let entry = shelf.fetch(&http, 817, at).unwrap();
        assert_eq!(http.asked.lock().unwrap().as_slice(), ["https://api.quran.com/api/v4/tafsirs/817/by_ayah/2:256"]);
        // All three are now on disk; another tafsir is not.
        for ayah in 255..=257 {
            assert_eq!(shelf.cached(817, AyahRef::new(2, ayah)), Some(entry.clone()));
        }
        assert_eq!(shelf.cached(817, AyahRef::new(2, 258)), None);
        assert_eq!(shelf.cached(169, at), None);
        // A damaged file counts as absent.
        std::fs::write(shelf.path(817, at), b"{").unwrap();
        assert_eq!(shelf.cached(817, at), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
