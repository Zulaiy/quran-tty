//! Tests against the real `data/quran-tty.db`.
//!
//! The database is not in git: it is built by `scripts/build_db.py`. When it
//! is missing every test here prints a SKIPPED line and passes, so a fresh
//! checkout still gets a green `cargo test`. Point `QURAN_TTY_DATA_DIR` at another
//! data directory to test a different build.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use quran_tty_core::{AyahRef, LineKind, QuranStore, Revelation, SearchScope, WordKind};

use crate::fold::{fold_arabic, fold_arabic_words, fold_latin};
use crate::{Store, WordText, DB_FILE};

const PAGES: u16 = 604;
const WORDS: u32 = 83_668;
const AYAHS: usize = 6_236;

// Arabic expected values, copied from the database rather than typed: the
// data writes shadda before the vowel and alef + maddah as two code points,
// which a keyboard does not, and the strings must match byte for byte.
const FATIHA_1: &str = "بِسْمِ ٱللَّهِ ٱلرَّحْمَـٰنِ ٱلرَّحِيمِ";
const FATIHA_2: &str = "ٱلْحَمْدُ لِلَّهِ رَبِّ ٱلْعَـٰلَمِينَ";
const IKHLAS_1: &str = "قُلْ هُوَ ٱللَّهُ أَحَدٌ";
const KURSI_OPENING: &str = "ٱللَّهُ لَآ إِلَـٰهَ إِلَّا هُوَ ٱلْحَىُّ ٱلْقَيُّومُ";
const KURSI_OPENING_WITH_PAUSE: &str = "ٱللَّهُ لَآ إِلَـٰهَ إِلَّا هُوَ ٱلْحَىُّ ٱلْقَيُّومُ ۚ";
const KURSI_CLOSING: &str = "وَهُوَ ٱلْعَلِىُّ ٱلْعَظِيمُ";
const ANAM_45_CLOSING: &str = "وَٱلْحَمْدُ لِلَّهِ رَبِّ ٱلْعَـٰلَمِينَ";
const AL_KITAB: &str = "ٱلْكِتَـٰبُ";
const ALLAH_IMLAEI: &str = "اللَّهِ";
const BISMI: &str = "بِسْمِ";
const BISMI_QPC: &str = "بِسۡمِ";
const FATIHA_1_WORDS: [&str; 4] = ["بِسْمِ", "ٱللَّهِ", "ٱلرَّحْمَـٰنِ", "ٱلرَّحِيمِ"];

fn db_path() -> PathBuf {
    let dir = std::env::var_os("QURAN_TTY_DATA_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("data")
        });
    dir.join(DB_FILE)
}

fn open() -> Option<Store> {
    let path = db_path();
    if !path.is_file() {
        eprintln!(
            "SKIPPED: {} does not exist. Build it with `python3 -I scripts/build_db.py all` \
             (or set QURAN_TTY_DATA_DIR) to run the database tests.",
            path.display()
        );
        return None;
    }
    Some(Store::open(&path).unwrap_or_else(|e| panic!("opening {}: {e:#}", path.display())))
}

macro_rules! store {
    () => {
        match open() {
            Some(s) => s,
            None => return,
        }
    };
}

fn a(surah: u16, ayah: u16) -> AyahRef {
    AyahRef::new(surah, ayah)
}

/// (line number, kind, centred, first word id, last word id)
type LineShape = (u8, LineKind, bool, Option<u32>, Option<u32>);

fn shape(store: &Store, page: u16) -> Vec<LineShape> {
    store
        .page(page)
        .unwrap()
        .lines
        .iter()
        .map(|l| {
            (
                l.number,
                l.kind,
                l.centered,
                l.words.first().map(|w| w.id),
                l.words.last().map(|w| w.id),
            )
        })
        .collect()
}

#[test]
fn mushaf_description() {
    let store = store!();
    let m = store.mushaf().unwrap();
    assert_eq!(m.id, "qpc-v1");
    assert_eq!(m.name, "Madinah 1405H");
    assert_eq!(m.pages, PAGES);
    assert_eq!(m.lines_per_page, 15);
    assert_eq!(store.meta("schema_version").unwrap().as_deref(), Some("1"));
}

#[test]
fn page_1_is_exactly_as_documented() {
    let store = store!();
    use LineKind::{Ayahs, SurahName};
    assert_eq!(
        shape(&store, 1),
        vec![
            (1, SurahName { surah: 1 }, true, None, None),
            (2, Ayahs, true, Some(1), Some(5)),
            (3, Ayahs, true, Some(6), Some(10)),
            (4, Ayahs, true, Some(11), Some(17)),
            (5, Ayahs, true, Some(18), Some(23)),
            (6, Ayahs, true, Some(24), Some(29)),
            (7, Ayahs, true, Some(30), Some(33)),
            (8, Ayahs, true, Some(34), Some(36)),
        ]
    );
    let page = store.page(1).unwrap();
    assert_eq!(page.number, 1);
    let line = &page.lines[1];
    assert_eq!(line.words.len(), 5);
    let w = &line.words[0];
    assert_eq!(
        (w.id, w.at, w.page, w.position, w.kind),
        (1, a(1, 1), 1, 1, WordKind::Word)
    );
    assert_eq!(w.text, BISMI);
    assert_eq!(w.glyph.as_deref(), Some("\u{FB51}"));
    let end = &line.words[4];
    assert_eq!(
        (end.id, end.at, end.position, end.kind),
        (5, a(1, 1), 5, WordKind::AyahEnd)
    );
    assert_eq!(end.text, "١");
    assert_eq!(end.glyph.as_deref(), Some("\u{FB55}"));
    // the last word of the page closes ayah 7
    let last = page.lines[7].words.last().unwrap();
    assert_eq!(
        (last.id, last.at, last.kind),
        (36, a(1, 7), WordKind::AyahEnd)
    );
}

#[test]
fn page_2_opens_al_baqarah_on_eight_centred_lines() {
    let store = store!();
    use LineKind::{Ayahs, Basmala, SurahName};
    assert_eq!(
        shape(&store, 2),
        vec![
            (1, SurahName { surah: 2 }, true, None, None),
            (2, Basmala, true, None, None),
            (3, Ayahs, true, Some(37), Some(44)),
            (4, Ayahs, true, Some(45), Some(51)),
            (5, Ayahs, true, Some(52), Some(59)),
            (6, Ayahs, true, Some(60), Some(68)),
            (7, Ayahs, true, Some(69), Some(74)),
            (8, Ayahs, true, Some(75), Some(77)),
        ]
    );
}

#[test]
fn page_604_holds_the_last_three_surahs() {
    let store = store!();
    use LineKind::{Ayahs, Basmala, SurahName};
    assert_eq!(
        shape(&store, 604),
        vec![
            (1, SurahName { surah: 112 }, true, None, None),
            (2, Basmala, true, None, None),
            (3, Ayahs, false, Some(83596), Some(83605)),
            (4, Ayahs, false, Some(83606), Some(83614)),
            (5, SurahName { surah: 113 }, true, None, None),
            (6, Basmala, true, None, None),
            (7, Ayahs, false, Some(83615), Some(83625)),
            (8, Ayahs, false, Some(83626), Some(83634)),
            (9, Ayahs, true, Some(83635), Some(83642)),
            (10, SurahName { surah: 114 }, true, None, None),
            (11, Basmala, true, None, None),
            (12, Ayahs, false, Some(83643), Some(83651)),
            (13, Ayahs, false, Some(83652), Some(83659)),
            (14, Ayahs, true, Some(83660), Some(83664)),
            (15, Ayahs, true, Some(83665), Some(83668)),
        ]
    );
    let page = store.page(604).unwrap();
    let surahs: BTreeSet<u16> = page
        .lines
        .iter()
        .flat_map(|l| &l.words)
        .map(|w| w.at.surah)
        .collect();
    assert_eq!(surahs.into_iter().collect::<Vec<_>>(), vec![112, 113, 114]);
    let first = &page.lines[2].words[0];
    assert_eq!((first.at, first.text.as_str()), (a(112, 1), "قُلْ"));
    let last = page.lines[14].words.last().unwrap();
    assert_eq!(
        (last.id, last.at, last.kind),
        (WORDS, a(114, 6), WordKind::AyahEnd)
    );
}

#[test]
fn known_anchors() {
    let store = store!();
    assert_eq!(store.page_of(a(2, 255)).unwrap(), 42);
    assert_eq!(store.page_of(a(18, 1)).unwrap(), 293);
    assert_eq!(store.surah(18).unwrap().first_page, 293);
    assert_eq!(store.page_of(a(1, 1)).unwrap(), 1);
    assert_eq!(store.page_of(a(114, 6)).unwrap(), 604);

    let m = store.page_meta(604).unwrap();
    assert_eq!(
        (m.number, m.juz, m.hizb, m.first_ayah, m.last_ayah),
        (604, 30, 60, a(112, 1), a(114, 6))
    );
    let m = store.page_meta(1).unwrap();
    assert_eq!(
        (m.juz, m.hizb, m.first_ayah, m.last_ayah),
        (1, 1, a(1, 1), a(1, 7))
    );
    let m = store.page_meta(42).unwrap();
    assert_eq!(m.juz, 3);
    assert!(m.first_ayah <= a(2, 255) && a(2, 255) <= m.last_ayah);

    assert_eq!(store.juz_start(1).unwrap(), (a(1, 1), 1));
    assert_eq!(store.juz_start(30).unwrap(), (a(78, 1), 582));
    assert_eq!(store.hizb_start(60).unwrap(), (a(87, 1), 591));
    assert!(store.juz_start(31).is_err());

    // Surah 86: the title band closes page 590, ayah 1 opens page 591.
    assert_eq!(store.surah(86).unwrap().first_page, 591);
    assert_eq!(store.surah_title_page(86).unwrap(), 590);
    assert_eq!(store.surah_title_page(18).unwrap(), 293);
}

#[test]
fn every_page_loads_and_every_word_id_appears_exactly_once() {
    let store = store!();
    let mut next_id = 1u32;
    let (mut text_lines, mut basmalas, mut ends) = (0usize, 0usize, 0usize);
    let mut titles: Vec<u16> = Vec::new();
    for number in 1..=PAGES {
        let page = store
            .page(number)
            .unwrap_or_else(|e| panic!("page {number}: {e:#}"));
        assert_eq!(page.number, number);
        assert!(!page.lines.is_empty(), "page {number} is empty");
        let mut previous_line = 0u8;
        let mut first_word = None;
        let mut last_word = None;
        for line in &page.lines {
            assert!(
                line.number > previous_line && line.number <= 15,
                "page {number} line order"
            );
            previous_line = line.number;
            match line.kind {
                LineKind::SurahName { surah } => {
                    assert!(line.words.is_empty());
                    titles.push(surah);
                }
                LineKind::Basmala => {
                    assert!(line.words.is_empty());
                    basmalas += 1;
                }
                LineKind::Ayahs => {
                    assert!(
                        !line.words.is_empty(),
                        "page {number} line {} has no words",
                        line.number
                    );
                    text_lines += 1;
                }
            }
            for w in &line.words {
                assert_eq!(
                    w.id, next_id,
                    "page {number} line {}: word ids must be sequential",
                    line.number
                );
                next_id += 1;
                assert_eq!(w.page, number);
                assert!(!w.text.is_empty(), "word {} has no text", w.id);
                assert!(
                    w.glyph.as_deref().is_some_and(|g| !g.trim().is_empty()),
                    "word {} has no glyph",
                    w.id
                );
                assert!(w.position >= 1);
                if w.kind == WordKind::AyahEnd {
                    ends += 1;
                }
                first_word.get_or_insert(w.at);
                last_word = Some(w.at);
            }
        }
        if number > 2 {
            assert_eq!(
                page.lines.len(),
                15,
                "page {number} should fill all 15 lines"
            );
        }
        let meta = store.page_meta(number).unwrap();
        assert_eq!(
            Some(meta.first_ayah),
            first_word,
            "page {number} first ayah"
        );
        assert_eq!(Some(meta.last_ayah), last_word, "page {number} last ayah");
        assert!((1..=30).contains(&meta.juz) && (1..=60).contains(&meta.hizb));
    }
    assert_eq!(
        next_id - 1,
        WORDS,
        "every word id from 1 to 83668 exactly once"
    );
    assert_eq!((text_lines, basmalas, titles.len()), (8820, 112, 114));
    assert_eq!(
        titles,
        (1..=114).collect::<Vec<u16>>(),
        "surah title bands in order"
    );
    assert_eq!(ends, AYAHS, "one end marker per ayah");
}

#[test]
fn surahs_and_ayahs() {
    let store = store!();
    let surahs = store.surahs().unwrap();
    assert_eq!(surahs.len(), 114);
    assert_eq!(
        surahs.iter().map(|s| s.ayah_count as usize).sum::<usize>(),
        AYAHS
    );
    let s = &surahs[0];
    assert_eq!(
        (s.number, s.name_ar.as_str(), s.name_translit.as_str()),
        (1, "الفاتحة", "Al-Fātiḥah")
    );
    assert_eq!(
        (s.name_en.as_str(), s.ayah_count, s.revelation, s.first_page),
        ("The Opener", 7, Revelation::Meccan, 1)
    );
    let s = &surahs[1];
    assert_eq!(
        (s.name_ar.as_str(), s.ayah_count, s.revelation, s.first_page),
        ("البقرة", 286, Revelation::Medinan, 2)
    );
    assert_eq!(surahs[113].first_page, 604);
    assert!(surahs
        .windows(2)
        .all(|w| w[0].first_page <= w[1].first_page));
    assert_eq!(store.surah(2).unwrap(), surahs[1]);
    assert!(store.surah(115).is_err());

    let mut total = 0;
    for s in &surahs {
        let ayahs = store.surah_ayahs(s.number).unwrap();
        assert_eq!(ayahs.len(), s.ayah_count as usize, "surah {}", s.number);
        for (i, ayah) in ayahs.iter().enumerate() {
            assert_eq!(ayah.at, a(s.number, i as u16 + 1));
            assert!(!ayah.text.is_empty() && ayah.text.trim() == ayah.text);
            assert!(
                ayah.translation.as_deref().is_some_and(|t| !t.is_empty()),
                "{} has no translation",
                ayah.at
            );
            assert!(ayah.transliteration.is_some());
        }
        assert_eq!(ayahs[0].page, s.first_page);
        total += ayahs.len();
    }
    assert_eq!(total, AYAHS);

    let fatiha = store.ayah(a(1, 1)).unwrap();
    assert_eq!(fatiha.text, FATIHA_1);
    assert_eq!(
        fatiha.translation.as_deref(),
        Some("In the name of Allah, the Beneficent, the Merciful.")
    );
    assert_eq!((fatiha.page, fatiha.juz, fatiha.hizb), (1, 1, 1));
    assert_eq!(
        fatiha.transliteration.as_deref(),
        Some("bis'mi l-lahi l-raḥmāni l-raḥīmi")
    );

    let kursi = store.ayah(a(2, 255)).unwrap();
    assert!(kursi.text.starts_with(KURSI_OPENING_WITH_PAUSE));
    assert!(kursi.text.ends_with(KURSI_CLOSING));
    assert_eq!((kursi.page, kursi.juz, kursi.hizb), (42, 3, 5));
    assert!(kursi.translation.unwrap().starts_with("Allah! There is no"));

    assert_eq!(store.ayah(a(112, 1)).unwrap().text, IKHLAS_1);
    assert_eq!(store.ayah(a(112, 4)).unwrap().page, 604);
}

#[test]
fn out_of_range_requests_are_errors() {
    let store = store!();
    assert!(store.page(0).is_err());
    assert!(store.page(605).is_err());
    assert!(store.page_meta(0).is_err());
    assert!(store.page_meta(605).is_err());
    assert!(store.page_of(a(1, 8)).is_err());
    assert!(store.ayah(a(115, 1)).is_err());
    assert!(store.ayah(a(0, 0)).is_err());
    assert!(store.surah_ayahs(0).is_err());
    assert!(store.surah_ayahs(115).is_err());
    assert!(store.ayah_words(a(2, 287)).is_err());
    assert!(Store::open(db_path().with_file_name("no-such-file.db")).is_err());
}

#[test]
fn word_by_word_data() {
    let store = store!();
    let words = store.ayah_words(a(1, 1)).unwrap();
    assert_eq!(words.len(), 5);
    let got: Vec<_> = words
        .iter()
        .map(|w| {
            (
                w.word.text.as_str(),
                w.gloss.as_deref(),
                w.transliteration.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            (FATIHA_1_WORDS[0], Some("In (the) name"), Some("bis'mi")),
            (FATIHA_1_WORDS[1], Some("(of) Allah"), Some("l-lahi")),
            (
                FATIHA_1_WORDS[2],
                Some("the Most Gracious"),
                Some("l-raḥmāni")
            ),
            (
                FATIHA_1_WORDS[3],
                Some("the Most Merciful"),
                Some("l-raḥīmi")
            ),
            ("١", None, None),
        ]
    );
    assert_eq!(
        words.iter().map(|w| w.word.id).collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5]
    );
    assert_eq!(words[4].word.kind, WordKind::AyahEnd);

    // The same words arrive through page() and through ayah_words().
    let page = store.page(1).unwrap();
    let from_page: Vec<_> = page
        .lines
        .iter()
        .flat_map(|l| l.words.clone())
        .filter(|w| w.at == a(1, 1))
        .collect();
    assert_eq!(
        from_page,
        words.iter().map(|w| w.word.clone()).collect::<Vec<_>>()
    );
}

#[test]
fn the_three_split_words_follow_the_mushaf() {
    // quran.com has one word "بَعْدَ مَا" here; the mushaf and its layout have two.
    let store = store!();
    for (at, position, count) in [(a(2, 181), 3, 15), (a(8, 6), 4, 13), (a(13, 37), 8, 21)] {
        let words = store.ayah_words(at).unwrap();
        assert_eq!(words.len(), count, "{at}");
        let (first, second) = (&words[position - 1], &words[position]);
        assert_eq!(
            (first.word.text.as_str(), second.word.text.as_str()),
            ("بَعْدَ", "مَا"),
            "{at}"
        );
        assert_eq!(second.word.id, first.word.id + 1);
        assert_eq!(
            first.word.glyph.as_deref().map(|g| g.chars().count()),
            Some(1)
        );
        assert_eq!(
            second.word.glyph.as_deref().map(|g| g.chars().count()),
            Some(1)
        );
        assert_ne!(first.word.glyph, second.word.glyph);
        assert_eq!(
            (first.gloss.as_deref(), second.gloss.as_deref()),
            (Some("after"), Some("what"))
        );
        let positions: Vec<u16> = words.iter().map(|w| w.word.position).collect();
        assert_eq!(positions, (1..=count as u16).collect::<Vec<_>>());
    }
}

#[test]
fn ayah_text_is_its_words() {
    // Ayah text == the ayah's words joined by a space, once the two marks the
    // word-level text adds for tanween variants (U+06ED, U+06E2) are deleted.
    let store = store!();
    fn plain(s: &str) -> String {
        s.chars()
            .filter(|c| !matches!(c, '\u{06ED}' | '\u{06E2}'))
            .collect()
    }
    for surah in 1..=114u16 {
        for ayah in store.surah_ayahs(surah).unwrap() {
            let words = store.ayah_words(ayah.at).unwrap();
            let (end, body) = words.split_last().unwrap();
            assert_eq!(end.word.kind, WordKind::AyahEnd, "{}", ayah.at);
            assert!(
                body.iter().all(|w| w.word.kind == WordKind::Word),
                "{}",
                ayah.at
            );
            let joined = body
                .iter()
                .map(|w| w.word.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            assert_eq!(plain(&joined), plain(&ayah.text), "{}", ayah.at);
            assert_eq!(words[0].word.page, ayah.page, "{}", ayah.at);
        }
    }
}

#[test]
fn folded_columns_match_the_rust_folding() {
    // The search columns were written by the Python build script. Searching
    // folds the query in Rust, so the two implementations must agree exactly.
    let store = store!();
    let conn = store.conn();
    let mut st = conn
        .prepare("SELECT surah, ayah, text, fold_uthmani, fold_imlaei FROM ayahs ORDER BY id")
        .unwrap();
    let rows = st
        .query_map([], |r| {
            Ok((
                a(r.get(0)?, r.get(1)?),
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .unwrap();
    let mut words = conn
        .prepare("SELECT text, coalesce(text_imlaei, '') FROM words WHERE surah = ?1 AND ayah = ?2 AND kind = 'word' ORDER BY position")
        .unwrap();
    let mut n = 0;
    for row in rows {
        let (at, text, fold_uthmani, fold_imlaei) = row.unwrap();
        assert_eq!(
            fold_arabic(&text),
            fold_uthmani,
            "{at}: folding the ayah text"
        );
        let ws: Vec<(String, String)> = words
            .query_map([at.surah, at.ayah], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            fold_arabic_words(ws.iter().map(|w| w.0.as_str())),
            fold_uthmani,
            "{at}: Uthmani words"
        );
        assert_eq!(
            fold_arabic_words(ws.iter().map(|w| w.1.as_str())),
            fold_imlaei,
            "{at}: imlaei words"
        );
        assert!(!fold_imlaei.is_empty(), "{at}");
        n += 1;
    }
    assert_eq!(n, AYAHS);

    let mut st = conn
        .prepare("SELECT surah, ayah, text, text_folded FROM translation_texts")
        .unwrap();
    let rows = st
        .query_map([], |r| {
            Ok((
                a(r.get(0)?, r.get(1)?),
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .unwrap();
    let mut n = 0;
    for row in rows {
        let (at, text, folded) = row.unwrap();
        assert_eq!(fold_latin(&text), folded, "{at}");
        n += 1;
    }
    assert_eq!(n, AYAHS);
}

#[test]
fn translation_search() {
    let store = store!();
    let hits = store
        .search("lord of the worlds", SearchScope::Translation, 1000)
        .unwrap();
    assert_eq!(hits.len(), 41);
    assert_eq!(hits[0].at, a(1, 2));
    assert!(
        hits.windows(2).all(|w| w[0].at < w[1].at),
        "hits are in mushaf order"
    );
    let text = store.ayah(a(1, 2)).unwrap().translation.unwrap();
    assert_eq!(text, "Praise be to Allah, Lord of the Worlds,");
    let (s, e) = hits[0].span.unwrap();
    assert_eq!(&text[s..e], "Lord of the Worlds");
    for hit in &hits {
        let text = store.ayah(hit.at).unwrap().translation.unwrap();
        let (s, e) = hit.span.unwrap_or_else(|| panic!("{} has no span", hit.at));
        assert_eq!(
            text[s..e].to_lowercase(),
            "lord of the worlds",
            "{}",
            hit.at
        );
    }

    // case and spacing do not matter
    assert_eq!(
        store
            .search("  LORD   of THE worlds ", SearchScope::Translation, 1000)
            .unwrap(),
        hits
    );
    // the limit cuts the same list short
    assert_eq!(
        store
            .search("lord of the worlds", SearchScope::Translation, 3)
            .unwrap(),
        hits[..3].to_vec()
    );
    assert!(store
        .search("lord of the worlds", SearchScope::Translation, 0)
        .unwrap()
        .is_empty());

    // several terms that never occur as one phrase: every term must occur; the span marks the first term
    let hits = store
        .search("worlds praise", SearchScope::Translation, 1000)
        .unwrap();
    assert!(hits.iter().any(|h| h.at == a(1, 2)));
    for hit in &hits {
        let text = store
            .ayah(hit.at)
            .unwrap()
            .translation
            .unwrap()
            .to_lowercase();
        assert!(
            text.contains("worlds") && text.contains("praise"),
            "{}",
            hit.at
        );
        let (s, e) = hit.span.unwrap();
        assert_eq!(&text[s..e], "worlds");
    }

    assert!(store
        .search("", SearchScope::Translation, 10)
        .unwrap()
        .is_empty());
    assert!(store
        .search("   ", SearchScope::Translation, 10)
        .unwrap()
        .is_empty());
    assert!(store
        .search("zzyzxqq", SearchScope::Translation, 10)
        .unwrap()
        .is_empty());
    // SQL wildcards are ordinary characters
    assert!(store
        .search("%", SearchScope::Translation, 10)
        .unwrap()
        .is_empty());
    // an Arabic query finds nothing in the English text
    assert!(store
        .search("الله", SearchScope::Translation, 10)
        .unwrap()
        .is_empty());
}

#[test]
fn arabic_search_without_tashkeel() {
    let store = store!();
    let span_text = |at: AyahRef, span: Option<(usize, usize)>| -> String {
        let text = store.ayah(at).unwrap().text;
        let (s, e) = span.unwrap_or_else(|| panic!("{at} has no span"));
        text[s..e].to_owned()
    };

    // Typed plainly, as on a phone keyboard.
    let hits = store
        .search("الله لا اله الا هو الحي القيوم", SearchScope::Arabic, 50)
        .unwrap();
    assert_eq!(
        hits.iter().map(|h| h.at).collect::<Vec<_>>(),
        vec![a(2, 255), a(3, 2)]
    );
    assert_eq!(span_text(a(2, 255), hits[0].span), KURSI_OPENING);

    let hits = store
        .search("بسم الله الرحمن الرحيم", SearchScope::Arabic, 50)
        .unwrap();
    assert_eq!(
        hits.iter().map(|h| h.at).collect::<Vec<_>>(),
        vec![a(1, 1), a(27, 30)]
    );
    assert_eq!(span_text(a(1, 1), hits[0].span), FATIHA_1);
    assert_eq!(span_text(a(27, 30), hits[1].span), FATIHA_1);

    let hits = store
        .search("قل هو الله احد", SearchScope::Arabic, 50)
        .unwrap();
    assert_eq!(
        hits.iter().map(|h| h.at).collect::<Vec<_>>(),
        vec![a(112, 1)]
    );
    assert_eq!(span_text(a(112, 1), hits[0].span), IKHLAS_1);

    // The mushaf writes ٱلْعَـٰلَمِينَ with a dagger alef; the modern spelling
    // العالمين must still find it. The match is widened to whole words.
    let hits = store
        .search("الحمد لله رب العالمين", SearchScope::Arabic, 50)
        .unwrap();
    assert_eq!(
        hits.iter().map(|h| h.at).collect::<Vec<_>>(),
        vec![
            a(1, 2),
            a(6, 45),
            a(10, 10),
            a(37, 182),
            a(39, 75),
            a(40, 65)
        ]
    );
    assert_eq!(span_text(a(1, 2), hits[0].span), FATIHA_2);
    // 6:45 ends with the phrase, after other words
    assert_eq!(span_text(a(6, 45), hits[1].span), ANAM_45_CLOSING);
    // ...and so does the Uthmani skeleton typed without the alef
    let skeleton = store
        .search("الحمد لله رب العلمين", SearchScope::Arabic, 50)
        .unwrap();
    assert_eq!(
        skeleton.iter().map(|h| h.at).collect::<Vec<_>>(),
        hits.iter().map(|h| h.at).collect::<Vec<_>>()
    );
    // letter-exact this time: the same phrase without the leading "wa"
    assert_eq!(span_text(a(6, 45), skeleton[1].span), FATIHA_2);

    // Words that are in an ayah but not next to each other: no ayah holds the
    // phrase, so the query falls back to "every term occurs".
    let hits = store
        .search("القيوم كرسيه", SearchScope::Arabic, 50)
        .unwrap();
    assert_eq!(
        hits.iter().map(|h| h.at).collect::<Vec<_>>(),
        vec![a(2, 255)]
    );
    assert_eq!(fold_arabic(&span_text(a(2, 255), hits[0].span)), "القيوم");

    let hits = store.search("الكتاب", SearchScope::Arabic, 1000).unwrap();
    assert_eq!(hits.len(), 162);
    assert!(hits
        .windows(2)
        .all(|w| (w[0].at.surah, w[0].at.ayah) < (w[1].at.surah, w[1].at.ayah)));
    assert_eq!(hits[0].at, a(2, 2));
    assert!(hits.iter().all(|h| h.span.is_some()));
    assert_eq!(span_text(a(2, 2), hits[0].span), AL_KITAB);
}

#[test]
fn arabic_search_folds_diacritics_and_letter_variants() {
    let store = store!();
    let ids = |q: &str| -> Vec<AyahRef> {
        store
            .search(q, SearchScope::Arabic, 10_000)
            .unwrap()
            .into_iter()
            .map(|h| h.at)
            .collect()
    };
    // fully vocalised Uthmani text, copied from a mushaf
    let vocalised = ids("ٱلرَّحْمَـٰنِ ٱلرَّحِيمِ");
    assert!(vocalised.contains(&a(1, 1)) && vocalised.contains(&a(1, 3)));
    assert_eq!(vocalised, ids("الرحمن الرحيم"));
    // alef and hamza forms
    assert_eq!(ids("أحد"), ids("احد"));
    assert_eq!(ids("إله"), ids("اله"));
    assert_eq!(ids("آمنوا"), ids("امنوا"));
    assert!(ids("آمنوا").len() > 200);
    // alef maqsura / ya, ta marbuta / ha
    assert_eq!(ids("هدى"), ids("هدي"));
    assert_eq!(ids("موسى"), ids("موسي"));
    assert!(ids("موسى").len() > 100);
    assert_eq!(ids("رحمة"), ids("رحمه"));
    assert_eq!(ids("الصلاة"), ids("الصلاه"));
    assert!(!ids("الصلاة").is_empty());
    // tatweel and Quranic marks in the query are ignored
    assert_eq!(ids("الـــرحمن"), ids("الرحمن"));
    assert_eq!(ids("۞ الرحمن ۚ"), ids("الرحمن"));
    // a query that folds to nothing, or has no match
    assert!(ids("ًٌٍ").is_empty());
    assert!(ids("").is_empty());
    assert!(ids("lord").is_empty());
    assert!(ids("ضضضضض").is_empty());
    // limit
    assert_eq!(
        store.search("الله", SearchScope::Arabic, 7).unwrap().len(),
        7
    );
    assert!(store
        .search("الله", SearchScope::Arabic, 0)
        .unwrap()
        .is_empty());
}

#[test]
fn every_arabic_hit_span_is_a_valid_slice() {
    let store = store!();
    for q in [
        "الله",
        "ربنا",
        "يا ايها الذين امنوا",
        "السماوات والارض",
        "ابراهيم",
        "شيء",
        "من",
    ] {
        let hits = store.search(q, SearchScope::Arabic, 10_000).unwrap();
        assert!(!hits.is_empty(), "{q}");
        let needle = fold_arabic(q);
        let first = needle.split(' ').next().unwrap();
        for hit in hits {
            let text = store.ayah(hit.at).unwrap().text;
            let (s, e) = hit
                .span
                .unwrap_or_else(|| panic!("{q}: {} has no span", hit.at));
            assert!(
                s < e && e <= text.len() && text.is_char_boundary(s) && text.is_char_boundary(e),
                "{q} {}",
                hit.at
            );
            // A span is either the exact letters (Uthmani match) or whole
            // words (imlaei match); whole words start and end at a space.
            let slice = fold_arabic(&text[s..e]);
            let exact = slice == needle || slice == first;
            let whole_words = (s == 0 || text.as_bytes()[s - 1] == b' ')
                && (e == text.len() || text.as_bytes()[e] == b' ');
            assert!(
                exact || whole_words,
                "{q}: {} span {:?}",
                hit.at,
                &text[s..e]
            );
        }
    }
}

#[test]
fn translations_sources_and_settings() {
    let mut store = store!();
    let translations = store.translations().unwrap();
    assert!(!translations.is_empty());
    let t = &translations[0];
    assert_eq!(
        (t.id.as_str(), t.language.as_str(), t.is_default, t.rtl),
        ("en.pickthall", "en", true, false)
    );
    assert_eq!(t.year, Some(1930));
    assert_eq!(store.translation_id(), Some("en.pickthall"));
    assert!(store.set_translation("xx.nobody").is_err());
    assert_eq!(store.translation_id(), Some("en.pickthall"));
    store.set_translation("en.pickthall").unwrap();
    assert_eq!(
        store
            .translation_text("en.pickthall", a(114, 6))
            .unwrap()
            .as_deref(),
        Some("Of the jinn and of mankind.")
    );
    assert_eq!(store.translation_text("xx.nobody", a(1, 1)).unwrap(), None);
    // the three slips of the Tanzil file are corrected in the database
    assert!(store
        .translation_text("en.pickthall", a(31, 14))
        .unwrap()
        .unwrap()
        .contains("concerning his parents"));

    let sources = store.sources().unwrap();
    assert!(sources.len() >= 3);
    assert!(sources
        .iter()
        .all(|s| !s.licence.is_empty() && !s.url.is_empty()));
    for id in ["qul-layout-qpc-v1", "quran-com-api", "tanzil-en-pickthall"] {
        assert!(
            sources.iter().any(|s| s.id == id && s.bundled),
            "source {id}"
        );
    }
    assert!(store.meta("built_at").unwrap().is_some());
    assert!(store.meta("no-such-key").unwrap().is_none());
}

#[test]
fn word_text_variants() {
    let store = store!();
    let uthmani = store.page(1).unwrap();
    let store = store.with_word_text(WordText::QpcHafs);
    assert_eq!(store.word_text(), WordText::QpcHafs);
    let qpc = store.page(1).unwrap();
    let store = store.with_word_text(WordText::Imlaei);
    let imlaei = store.page(1).unwrap();
    let first = |p: &quran_tty_core::Page| p.lines[1].words[0].clone();
    assert_eq!(first(&uthmani).text, BISMI); // sukun U+0652
    assert_eq!(first(&qpc).text, BISMI_QPC); // sukun U+06E1
    assert_eq!(imlaei.lines[1].words[1].text, ALLAH_IMLAEI); // plain alef
                                                             // only the text differs
    for (x, y) in uthmani.lines.iter().zip(&qpc.lines) {
        assert_eq!(
            (x.number, x.kind, x.centered, x.words.len()),
            (y.number, y.kind, y.centered, y.words.len())
        );
        for (v, w) in x.words.iter().zip(&y.words) {
            assert_eq!(
                (v.id, v.at, v.position, v.kind, &v.glyph),
                (w.id, w.at, w.position, w.kind, &w.glyph)
            );
        }
    }
}

#[test]
fn neighbours_and_page_ayahs() {
    let store = store!();
    assert_eq!(store.neighbour(a(1, 7), true).unwrap(), Some(a(2, 1)));
    assert_eq!(store.neighbour(a(2, 1), false).unwrap(), Some(a(1, 7)));
    assert_eq!(store.neighbour(a(2, 255), true).unwrap(), Some(a(2, 256)));
    assert_eq!(store.neighbour(a(114, 6), true).unwrap(), None);
    assert_eq!(store.neighbour(a(1, 1), false).unwrap(), None);
    assert_eq!(store.neighbour(a(115, 1), true).unwrap(), None);

    let ayahs = store.page_ayahs(1).unwrap();
    assert_eq!(
        ayahs.iter().map(|x| x.at).collect::<Vec<_>>(),
        (1..=7).map(|n| a(1, n)).collect::<Vec<_>>()
    );
    assert_eq!(store.page_ayahs(604).unwrap().len(), 15);
    // 2:282 fills page 48 alone
    assert_eq!(
        store
            .page_ayahs(48)
            .unwrap()
            .iter()
            .map(|x| x.at)
            .collect::<Vec<_>>(),
        vec![a(2, 282)]
    );
    assert!(store.page_ayahs(605).is_err());
    // an ayah that runs over a page break belongs to both pages
    let m3 = store.page_meta(3).unwrap();
    let m4 = store.page_meta(4).unwrap();
    assert_eq!(
        store.page_ayahs(3).unwrap().last().unwrap().at,
        m3.last_ayah
    );
    assert_eq!(
        store.page_ayahs(4).unwrap().first().unwrap().at,
        m4.first_ayah
    );
}

#[test]
fn font_paths() {
    let store = store!();
    let fonts = store.fonts_dir();
    assert_eq!(fonts, store.data_dir().join("fonts"));
    let p42 = store.page_font_path(42);
    assert_eq!(p42, fonts.join("qpc-v1").join("p42.ttf"));
    if !fonts.join("qpc-v1").is_dir() {
        eprintln!(
            "SKIPPED: page fonts are not downloaded ({} missing)",
            fonts.join("qpc-v1").display()
        );
        return;
    }
    let missing: Vec<u16> = (1..=PAGES)
        .filter(|&p| !store.page_font_path(p).is_file())
        .collect();
    assert!(
        missing.is_empty(),
        "page fonts missing for pages {missing:?}"
    );
}

#[test]
fn opening_and_paging_are_fast() {
    if open().is_none() {
        return;
    }
    let path = db_path();
    // Best of a few runs: the machine may be busy building other crates.
    let open_time = (0..7)
        .map(|_| {
            let t = Instant::now();
            let s = Store::open(&path).unwrap();
            let d = t.elapsed();
            drop(s);
            d
        })
        .min()
        .unwrap();

    let store = Store::open(&path).unwrap();
    // Best of three per page, so that a pause of the whole process (the
    // other tests run in parallel threads) is not billed to one page.
    let mut times: Vec<Duration> = (1..=PAGES)
        .map(|p| {
            (0..3)
                .map(|_| {
                    let t = Instant::now();
                    let page = store.page(p).unwrap();
                    let d = t.elapsed();
                    assert!(!page.lines.is_empty());
                    d
                })
                .min()
                .unwrap()
        })
        .collect();
    times.sort();
    let median = times[times.len() / 2];
    let p99 = times[times.len() * 99 / 100];
    let search = {
        let t = Instant::now();
        let n = store
            .search("الله", SearchScope::Arabic, 10_000)
            .unwrap()
            .len();
        assert!(n > 1500);
        t.elapsed()
    };
    eprintln!(
        "timing: open {open_time:?} (best of 7), page() median {median:?}, 99th percentile {p99:?}, \
         slowest {:?}, search for a very common word {search:?}",
        times[times.len() - 1]
    );
    assert!(
        open_time < Duration::from_millis(20),
        "opening took {open_time:?}"
    );
    assert!(
        median < Duration::from_millis(5),
        "median page() took {median:?}"
    );
    assert!(
        p99 < Duration::from_millis(5),
        "99th percentile page() took {p99:?}"
    );
}

#[test]
fn data_dir_honours_the_environment_variable() {
    // Only reads the variable (changing the environment would race with the
    // other tests in this process).
    match std::env::var_os("QURAN_TTY_DATA_DIR").filter(|v| !v.is_empty()) {
        Some(dir) => assert_eq!(crate::data_dir(), PathBuf::from(dir)),
        None => {
            let dir = crate::data_dir();
            assert!(
                dir.ends_with("data") || dir.ends_with("quran-tty"),
                "{}",
                dir.display()
            );
        }
    }
}

// -- translations added by the user (user.db) --------------------------------

/// A private copy of the database, so the test can write `user.db` beside it
/// without touching the real data directory.
fn scratch_store(name: &str) -> Option<(Store, PathBuf)> {
    let src = db_path();
    if !src.is_file() {
        eprintln!("SKIPPED: {} not found", src.display());
        return None;
    }
    let dir = std::env::temp_dir().join(format!("quran-tty-data-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(&src, dir.join(DB_FILE)).unwrap();
    Some((Store::open(dir.join(DB_FILE)).unwrap(), dir))
}

fn sample_translation(id: &str) -> quran_tty_core::Translation {
    quran_tty_core::Translation {
        id: id.into(),
        name: "Sample".into(),
        translator: "Nobody".into(),
        language: "english".into(),
        year: None,
        rtl: false,
        licence: "test data".into(),
        builtin: false,
    }
}

/// One distinct line per ayah, in mushaf order.
fn sample_texts() -> Vec<String> {
    (1..=AYAHS).map(|n| format!("Sample line {n} Zebrafish")).collect()
}

#[test]
fn a_user_translation_can_be_added_used_and_removed() {
    let Some((mut store, dir)) = scratch_store("add") else { return };
    let before = QuranStore::translations(&store).unwrap();
    assert!(before.iter().all(|t| t.builtin));
    let default = store.primary_translation().unwrap();

    store.install_translation(&sample_translation("x.sample"), &sample_texts()).unwrap();
    assert!(dir.join(crate::USER_DB_FILE).is_file());
    let after = QuranStore::translations(&store).unwrap();
    assert_eq!(after.len(), before.len() + 1);
    let added = after.last().unwrap();
    assert_eq!((added.id.as_str(), added.builtin), ("x.sample", false));

    // Readable by id without being primary; the primary is unchanged.
    let kursi = AyahRef::new(2, 255);
    assert_eq!(QuranStore::translation_text(&store, "x.sample", kursi).unwrap().unwrap(), "Sample line 262 Zebrafish");
    assert_ne!(store.ayah(kursi).unwrap().translation.unwrap(), "Sample line 262 Zebrafish");

    // As primary it feeds Ayah::translation everywhere and the search.
    store.set_primary_translation("x.sample").unwrap();
    assert_eq!(store.ayah(kursi).unwrap().translation.unwrap(), "Sample line 262 Zebrafish");
    assert_eq!(store.surah_ayahs(1).unwrap()[6].translation.as_deref(), Some("Sample line 7 Zebrafish"));
    assert!(store.page_ayahs(604).unwrap().iter().all(|a| a.translation.as_deref().unwrap().starts_with("Sample line")));
    let hits = store.search("zebrafish", SearchScope::Translation, 5).unwrap();
    assert_eq!(hits.len(), 5);
    assert_eq!(hits[0].at, AyahRef::new(1, 1));
    assert_eq!(store.search("line 6236 zebrafish", SearchScope::Translation, 5).unwrap()[0].at, AyahRef::new(114, 6));

    // It survives closing and reopening.
    drop(store);
    let mut store = Store::open(dir.join(DB_FILE)).unwrap();
    assert_eq!(QuranStore::translations(&store).unwrap().len(), before.len() + 1);
    store.set_primary_translation("x.sample").unwrap();

    // Removing it falls back to the built-in default.
    store.remove_translation("x.sample").unwrap();
    assert_eq!(store.primary_translation().unwrap(), default);
    assert_eq!(QuranStore::translations(&store).unwrap(), before);
    assert!(QuranStore::translation_text(&store, "x.sample", kursi).unwrap().is_none());
    assert_ne!(store.ayah(kursi).unwrap().translation.unwrap(), "Sample line 262 Zebrafish");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bad_translations_are_refused_and_built_ins_are_protected() {
    let Some((mut store, dir)) = scratch_store("refuse") else { return };
    let default = store.primary_translation().unwrap();
    let mut short = sample_texts();
    short.pop();
    let err = store.install_translation(&sample_translation("x.short"), &short).unwrap_err().to_string();
    assert!(err.contains("6236") && err.contains("6235"), "{err}");
    assert!(store.install_translation(&sample_translation(&default), &sample_texts()).is_err());
    assert!(store.install_translation(&sample_translation("  "), &sample_texts()).is_err());
    assert!(store.remove_translation(&default).is_err());
    assert!(store.remove_translation("x.nothing").is_err());
    assert!(store.set_primary_translation("x.nothing").is_err());
    // Nothing was written for any of that.
    assert!(QuranStore::translations(&store).unwrap().iter().all(|t| t.builtin));
    let _ = std::fs::remove_dir_all(&dir);
}
