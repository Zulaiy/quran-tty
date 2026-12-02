//! Demo backends: a small synthetic mushaf and a renderer that draws word
//! boxes. They exist so the app can be developed, tested and shown without
//! the real database and fonts. `quran-tty --demo` runs with them.
//!
//! WHAT IS REAL AND WHAT IS NOT. Surah 1 (Al-Fātiḥah) carries its real
//! Uthmani text, copied from the design mockups, on page 1 with the line
//! breaks of the Madinah mushaf. Surahs 2 to 12 have their real names and
//! ayah counts, but every word of them is a Latin placeholder ("lorem",
//! "ipsum", …) and their translations say so. Page breaks, juz and hizb
//! numbers after page 1 are invented. Nothing here is Quran text except
//! surah 1.

use std::collections::HashMap;

use anyhow::{anyhow, bail};
use quran_tty_core::{
    Ayah, AyahRef, Bitmap, Line, LineKind, MushafInfo, Page, PageMeta, PageNo, PageOptions,
    PageRenderer, QuranStore, Rect, Rendered, Result, Revelation, Rgba, SearchHit, SearchScope,
    Surah, TextOptions, Translation, Word, WordBox, WordInfo, WordKind,
};

#[path = "demo_fatiha.rs"]
mod fatiha;

const LINES_PER_PAGE: u8 = 15;
/// Invented: the demo starts a new juz every this many pages.
const PAGES_PER_JUZ: u16 = 20;

/// (number, transliterated name, Arabic name, meaning, ayahs, revelation).
const SURAHS: &[(u16, &str, &str, &str, u16, Revelation)] = &[
    (1, "Al-Fātiḥah", "الفاتحة", "The Opening", 7, Revelation::Meccan),
    (2, "Al-Baqarah", "البقرة", "The Cow", 286, Revelation::Medinan),
    (3, "Āl ʿImrān", "آل عمران", "The Family of Imran", 200, Revelation::Medinan),
    (4, "An-Nisāʾ", "النساء", "The Women", 176, Revelation::Medinan),
    (5, "Al-Māʾidah", "المائدة", "The Table Spread", 120, Revelation::Medinan),
    (6, "Al-Anʿām", "الأنعام", "The Cattle", 165, Revelation::Meccan),
    (7, "Al-Aʿrāf", "الأعراف", "The Heights", 206, Revelation::Meccan),
    (8, "Al-Anfāl", "الأنفال", "The Spoils of War", 75, Revelation::Medinan),
    (9, "At-Tawbah", "التوبة", "The Repentance", 129, Revelation::Medinan),
    (10, "Yūnus", "يونس", "Jonah", 109, Revelation::Meccan),
    (11, "Hūd", "هود", "Hud", 123, Revelation::Meccan),
    (12, "Yūsuf", "يوسف", "Joseph", 111, Revelation::Meccan),
];

/// Translation (Maulana Muhammad Ali, 1917, as in the mockups) and
/// transliteration of Al-Fātiḥah.
const FATIHA_EN: [(&str, &str); 7] = [
    ("In the name of Allah, the Beneficent, the Merciful.", "Bismi llāhi r-raḥmāni r-raḥīm"),
    ("Praise be to Allah, the Lord of the worlds,", "Al-ḥamdu lillāhi rabbi l-ʿālamīn"),
    ("The Beneficent, the Merciful,", "Ar-raḥmāni r-raḥīm"),
    ("Master of the day of requital.", "Māliki yawmi d-dīn"),
    ("Thee do we serve and Thee do we beseech for help.", "Iyyāka naʿbudu wa iyyāka nastaʿīn"),
    ("Guide us on the right path,", "Ihdinā ṣ-ṣirāṭa l-mustaqīm"),
    (
        "The path of those upon whom Thou hast bestowed favours, Not those upon whom wrath is brought down, nor those who go astray.",
        "Ṣirāṭa lladhīna anʿamta ʿalayhim ghayri l-maghḍūbi ʿalayhim wa lā ḍ-ḍāllīn",
    ),
];

/// Word-by-word transliteration and gloss of Al-Fātiḥah.
const FATIHA_WORDS: [&[(&str, &str)]; 7] = [
    &[("bismi", "In the name"), ("llāhi", "of Allah"), ("r-raḥmāni", "the Beneficent"), ("r-raḥīm", "the Merciful")],
    &[("al-ḥamdu", "All praise"), ("lillāhi", "is for Allah"), ("rabbi", "Lord"), ("l-ʿālamīn", "of the worlds")],
    &[("ar-raḥmāni", "The Beneficent"), ("r-raḥīm", "the Merciful")],
    &[("māliki", "Master"), ("yawmi", "of the day"), ("d-dīn", "of requital")],
    &[("iyyāka", "You alone"), ("naʿbudu", "we worship"), ("wa iyyāka", "and You alone"), ("nastaʿīn", "we ask for help")],
    &[("ihdinā", "Guide us"), ("ṣ-ṣirāṭa", "on the path"), ("l-mustaqīm", "the straight")],
    &[
        ("ṣirāṭa", "the path"),
        ("lladhīna", "of those"),
        ("anʿamta", "You have favoured"),
        ("ʿalayhim", "upon them"),
        ("ghayri", "not"),
        ("l-maghḍūbi", "those who earned wrath"),
        ("ʿalayhim", "upon them"),
        ("wa lā", "and not"),
        ("ḍ-ḍāllīn", "those who go astray"),
    ],
];

/// Last word id on each text line of page 1 (lines 2..=8), from the layout
/// database as recorded in docs/ARCHITECTURE.md.
const PAGE_1_LINE_ENDS: [u32; 7] = [5, 10, 17, 23, 29, 33, 36];

const LOREM: &[&str] = &[
    "lorem", "ipsum", "dolor", "sit", "amet", "consectetur", "adipiscing", "elit", "sed", "do",
    "eiusmod", "tempor", "incididunt", "ut", "labore", "et", "dolore", "magna", "aliqua", "enim",
    "ad", "minim", "veniam", "quis", "nostrud", "exercitation", "ullamco", "laboris", "nisi",
    "aliquip", "ex", "ea", "commodo", "consequat", "duis", "aute", "irure", "in", "reprehenderit",
    "voluptate", "velit", "esse", "cillum", "fugiat", "nulla", "pariatur", "excepteur", "sint",
    "occaecat", "cupidatat", "non", "proident", "sunt", "culpa", "qui", "officia", "deserunt",
    "mollit", "anim", "id", "est", "laborum",
];

/// Deterministic generator so the demo mushaf is the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn word(&mut self) -> &'static str {
        LOREM[self.below(LOREM.len() as u64) as usize]
    }
}

fn arabic_digits(n: u16) -> String {
    n.to_string().chars().map(|c| char::from_u32(0x0660 + c as u32 - '0' as u32).unwrap_or(c)).collect()
}

struct DemoAyah {
    ayah: Ayah,
    words: Vec<WordInfo>,
}

/// A synthetic mushaf. See the module docs for what is real.
pub struct DemoStore {
    info: MushafInfo,
    surahs: Vec<Surah>,
    ayahs: Vec<DemoAyah>,
    index: HashMap<AyahRef, usize>,
    pages: Vec<Page>,
    /// Translations beyond the first (which lives in `Ayah::translation`).
    extra: Vec<(Translation, Vec<String>)>,
    primary: String,
}

/// Id of the demo's own translation.
pub const DEMO_TRANSLATION: &str = "demo.a";
/// Id of a second demo translation, so there is something to compare.
pub const DEMO_TRANSLATION_B: &str = "demo.b";

fn demo_translation(id: &str, name: &str, builtin: bool) -> Translation {
    Translation {
        id: id.into(),
        name: name.into(),
        translator: "Demo data".into(),
        language: "english".into(),
        year: None,
        rtl: false,
        licence: "demo text, not a translation".into(),
        builtin,
    }
}

impl Default for DemoStore {
    fn default() -> Self {
        Self::new()
    }
}

impl DemoStore {
    pub fn new() -> Self {
        let mut rng = Rng(0x7471_2026_0D11_17AB);
        let mut ayahs: Vec<DemoAyah> = Vec::new();
        let mut next_id = 1u32;

        // 1. Words of every ayah (pages are assigned in step 2).
        for &(surah, ..) in SURAHS {
            let count = SURAHS[surah as usize - 1].4;
            for a in 1..=count {
                let at = AyahRef::new(surah, a);
                let mut texts: Vec<(String, Option<String>, Option<String>)> = Vec::new();
                let (translation, transliteration);
                if surah == 1 {
                    let i = a as usize - 1;
                    for (w, (tr, gloss)) in fatiha::FATIHA[i].iter().zip(FATIHA_WORDS[i]) {
                        texts.push((w.to_string(), Some(tr.to_string()), Some(gloss.to_string())));
                    }
                    translation = FATIHA_EN[i].0.to_string();
                    transliteration = Some(FATIHA_EN[i].1.to_string());
                } else {
                    // Mostly short ayahs, now and then a long one.
                    let n = if rng.below(12) == 0 { 24 + rng.below(30) } else { 3 + rng.below(12) };
                    for k in 0..n {
                        let w = rng.word();
                        texts.push((w.to_string(), Some(w.to_string()), Some(format!("word {}", k + 1))));
                    }
                    let mut t = format!("Demo text for {at}, not a translation:");
                    for _ in 0..(5 + rng.below(10)) {
                        t.push(' ');
                        t.push_str(rng.word());
                    }
                    t.push('.');
                    translation = t;
                    transliteration = None;
                }
                let mut words = Vec::new();
                for (pos, (text, tr, gloss)) in texts.iter().enumerate() {
                    words.push(WordInfo {
                        word: Word {
                            id: next_id,
                            at,
                            page: 0,
                            position: pos as u16 + 1,
                            kind: WordKind::Word,
                            text: text.clone(),
                            glyph: None,
                        },
                        transliteration: tr.clone(),
                        gloss: gloss.clone(),
                    });
                    next_id += 1;
                }
                words.push(WordInfo {
                    word: Word {
                        id: next_id,
                        at,
                        page: 0,
                        position: texts.len() as u16 + 1,
                        kind: WordKind::AyahEnd,
                        text: arabic_digits(a),
                        glyph: None,
                    },
                    transliteration: None,
                    gloss: None,
                });
                next_id += 1;
                let text = texts.iter().map(|t| t.0.as_str()).collect::<Vec<_>>().join(" ");
                ayahs.push(DemoAyah {
                    ayah: Ayah {
                        at,
                        text,
                        page: 0,
                        juz: 0,
                        hizb: 0,
                        translation: Some(translation),
                        transliteration,
                    },
                    words,
                });
            }
        }

        // 2. Lay the words out on pages.
        let mut pages: Vec<Page> = Vec::new();
        let mut lines: Vec<Line> = Vec::new();
        let flush_page = |pages: &mut Vec<Page>, lines: &mut Vec<Line>| {
            if !lines.is_empty() {
                let number = pages.len() as PageNo + 1;
                let mut taken = std::mem::take(lines);
                for l in &mut taken {
                    for w in &mut l.words {
                        w.page = number;
                    }
                }
                pages.push(Page { number, lines: taken });
            }
        };

        // Page 1: Al-Fātiḥah exactly as the Madinah mushaf breaks it.
        lines.push(Line { number: 1, kind: LineKind::SurahName { surah: 1 }, centered: true, words: vec![] });
        let fatiha_words: Vec<Word> =
            ayahs.iter().take(7).flat_map(|a| a.words.iter().map(|w| w.word.clone())).collect();
        let mut start = 0usize;
        for (i, &end) in PAGE_1_LINE_ENDS.iter().enumerate() {
            let end = end as usize;
            lines.push(Line {
                number: i as u8 + 2,
                kind: LineKind::Ayahs,
                centered: true,
                words: fatiha_words[start..end].to_vec(),
            });
            start = end;
        }
        flush_page(&mut pages, &mut lines);

        // Later pages: fill 15 lines with roughly equal amounts of text.
        const LINE_BUDGET: usize = 46;
        let mut line_words: Vec<Word> = Vec::new();
        let mut line_len = 0usize;
        let end_line = |lines: &mut Vec<Line>, words: &mut Vec<Word>, len: &mut usize, centered: bool| {
            if !words.is_empty() {
                lines.push(Line {
                    number: lines.len() as u8 + 1,
                    kind: LineKind::Ayahs,
                    centered,
                    words: std::mem::take(words),
                });
                *len = 0;
            }
        };
        for a in ayahs.iter().skip(7) {
            if a.ayah.at.ayah == 1 {
                // A surah starts: finish the line, then title and basmala.
                end_line(&mut lines, &mut line_words, &mut line_len, true);
                if lines.len() + 3 > LINES_PER_PAGE as usize {
                    flush_page(&mut pages, &mut lines);
                }
                lines.push(Line {
                    number: lines.len() as u8 + 1,
                    kind: LineKind::SurahName { surah: a.ayah.at.surah },
                    centered: true,
                    words: vec![],
                });
                // Surah 9 has no basmala.
                if a.ayah.at.surah != 9 {
                    lines.push(Line {
                        number: lines.len() as u8 + 1,
                        kind: LineKind::Basmala,
                        centered: true,
                        words: vec![],
                    });
                }
            }
            for w in &a.words {
                let len = w.word.text.chars().count() + 1;
                if line_len + len > LINE_BUDGET && !line_words.is_empty() {
                    end_line(&mut lines, &mut line_words, &mut line_len, false);
                    if lines.len() == LINES_PER_PAGE as usize {
                        flush_page(&mut pages, &mut lines);
                    }
                }
                line_words.push(w.word.clone());
                line_len += len;
            }
        }
        end_line(&mut lines, &mut line_words, &mut line_len, true);
        flush_page(&mut pages, &mut lines);

        // 3. Now that pages exist, fill in page, juz and hizb everywhere.
        let mut page_of_word: HashMap<u32, PageNo> = HashMap::new();
        for p in &pages {
            for l in &p.lines {
                for w in &l.words {
                    page_of_word.insert(w.id, p.number);
                }
            }
        }
        for a in &mut ayahs {
            for w in &mut a.words {
                w.word.page = page_of_word[&w.word.id];
            }
            let page = a.words[0].word.page;
            a.ayah.page = page;
            a.ayah.juz = Self::juz_of(page);
            a.ayah.hizb = Self::hizb_of(page);
        }

        let index = ayahs.iter().enumerate().map(|(i, a)| (a.ayah.at, i)).collect();
        let surahs = SURAHS
            .iter()
            .map(|&(number, translit, ar, en, ayah_count, revelation)| Surah {
                number,
                name_ar: ar.to_string(),
                name_translit: translit.to_string(),
                name_en: en.to_string(),
                ayah_count,
                revelation,
                first_page: 0,
            })
            .collect::<Vec<_>>();
        let mut me = Self {
            info: MushafInfo {
                id: "demo".to_string(),
                name: "Demo data · placeholder text".to_string(),
                pages: pages.len() as PageNo,
                lines_per_page: LINES_PER_PAGE,
            },
            surahs,
            ayahs,
            index,
            pages,
            extra: Vec::new(),
            primary: DEMO_TRANSLATION.to_string(),
        };
        // A second wording for every ayah, so translations can be compared.
        let second: Vec<String> =
            me.ayahs.iter().map(|a| format!("Demo B, a second wording for {}.", a.ayah.at)).collect();
        me.extra.push((demo_translation(DEMO_TRANSLATION_B, "Demo B", true), second));
        for i in 0..me.surahs.len() {
            let at = AyahRef::new(me.surahs[i].number, 1);
            me.surahs[i].first_page = me.ayahs[me.index[&at]].ayah.page;
        }
        me
    }

    fn juz_of(page: PageNo) -> u8 {
        ((page - 1) / PAGES_PER_JUZ + 1) as u8
    }

    fn hizb_of(page: PageNo) -> u8 {
        ((page - 1) / (PAGES_PER_JUZ / 2) + 1) as u8
    }

    fn get(&self, at: AyahRef) -> Result<&DemoAyah> {
        self.index
            .get(&at)
            .map(|&i| &self.ayahs[i])
            .ok_or_else(|| anyhow!("no ayah {at} in the demo data"))
    }

    fn get_page(&self, number: PageNo) -> Result<&Page> {
        if number == 0 || number as usize > self.pages.len() {
            bail!("no page {number} in the demo data (1..={})", self.pages.len());
        }
        Ok(&self.pages[number as usize - 1])
    }
}

/// Fold Arabic for matching: drop diacritics and Quranic marks, unify alef
/// forms. Returns the folded characters with the byte offset each came from.
fn fold_arabic(s: &str) -> Vec<(char, usize)> {
    let mut out = Vec::new();
    for (i, c) in s.char_indices() {
        let c = match c {
            '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{06D6}'..='\u{06ED}' | '\u{0640}' => continue,
            'ٱ' | 'أ' | 'إ' | 'آ' => 'ا',
            'ى' => 'ي',
            'ة' => 'ه',
            c => c.to_lowercase().next().unwrap_or(c),
        };
        out.push((c, i));
    }
    out
}

/// Folds text for matching: each folded character with the byte offset it
/// came from.
type Fold = fn(&str) -> Vec<(char, usize)>;

/// First match of `needle` in `hay` after folding both with `fold`, as a
/// byte range of `hay`.
fn find_folded(hay: &str, needle: &[char], fold: Fold) -> Option<(usize, usize)> {
    if needle.is_empty() {
        return None;
    }
    let folded = fold(hay);
    if folded.len() < needle.len() {
        return None;
    }
    for start in 0..=folded.len() - needle.len() {
        if folded[start..start + needle.len()].iter().map(|p| p.0).eq(needle.iter().copied()) {
            let from = folded[start].1;
            let last = folded[start + needle.len() - 1].1;
            let to = last + hay[last..].chars().next().map_or(0, char::len_utf8);
            return Some((from, to));
        }
    }
    None
}

fn fold_plain(s: &str) -> Vec<(char, usize)> {
    s.char_indices().map(|(i, c)| (c.to_lowercase().next().unwrap_or(c), i)).collect()
}

impl DemoStore {
    /// `Ayah::translation` follows the primary translation.
    fn with_primary(&self, mut ayah: Ayah) -> Ayah {
        if self.primary != DEMO_TRANSLATION {
            ayah.translation = self.text_of(&self.primary, ayah.at);
        }
        ayah
    }

    fn text_of(&self, id: &str, at: AyahRef) -> Option<String> {
        let i = *self.index.get(&at)?;
        if id == DEMO_TRANSLATION {
            return self.ayahs[i].ayah.translation.clone();
        }
        self.extra.iter().find(|(t, _)| t.id == id).and_then(|(_, texts)| texts.get(i).cloned())
    }
}

impl QuranStore for DemoStore {
    fn translations(&self) -> Result<Vec<Translation>> {
        let mut all = vec![demo_translation(DEMO_TRANSLATION, "Demo A", true)];
        all.extend(self.extra.iter().map(|(t, _)| t.clone()));
        Ok(all)
    }

    fn primary_translation(&self) -> Option<String> {
        Some(self.primary.clone())
    }

    fn set_primary_translation(&mut self, id: &str) -> Result<()> {
        if !self.translations()?.iter().any(|t| t.id == id) {
            bail!("translation {id:?} is not installed");
        }
        self.primary = id.to_string();
        Ok(())
    }

    fn translation_text(&self, id: &str, at: AyahRef) -> Result<Option<String>> {
        Ok(self.text_of(id, at))
    }

    fn install_translation(&mut self, translation: &Translation, texts: &[String]) -> Result<()> {
        if texts.len() != self.ayahs.len() {
            bail!("a translation needs {} ayahs, this one has {}", self.ayahs.len(), texts.len());
        }
        if translation.id == DEMO_TRANSLATION || translation.id == DEMO_TRANSLATION_B {
            bail!("{:?} is built in", translation.id);
        }
        self.extra.retain(|(t, _)| t.id != translation.id);
        self.extra.push((Translation { builtin: false, ..translation.clone() }, texts.to_vec()));
        Ok(())
    }

    fn remove_translation(&mut self, id: &str) -> Result<()> {
        match self.extra.iter().position(|(t, _)| t.id == id && !t.builtin) {
            Some(i) => {
                self.extra.remove(i);
                if self.primary == id {
                    self.primary = DEMO_TRANSLATION.to_string();
                }
                Ok(())
            }
            None => bail!("translation {id:?} cannot be removed"),
        }
    }

    fn mushaf(&self) -> Result<MushafInfo> {
        Ok(self.info.clone())
    }

    fn surahs(&self) -> Result<Vec<Surah>> {
        Ok(self.surahs.clone())
    }

    fn page(&self, number: PageNo) -> Result<Page> {
        self.get_page(number).cloned()
    }

    fn page_meta(&self, number: PageNo) -> Result<PageMeta> {
        let page = self.get_page(number)?;
        let mut words = page.lines.iter().flat_map(|l| l.words.iter());
        let first = words.next().ok_or_else(|| anyhow!("page {number} has no words"))?;
        let last = words.last().unwrap_or(first);
        Ok(PageMeta {
            number,
            juz: Self::juz_of(number),
            hizb: Self::hizb_of(number),
            first_ayah: first.at,
            last_ayah: last.at,
        })
    }

    fn page_of(&self, at: AyahRef) -> Result<PageNo> {
        Ok(self.get(at)?.ayah.page)
    }

    fn ayah(&self, at: AyahRef) -> Result<Ayah> {
        Ok(self.with_primary(self.get(at)?.ayah.clone()))
    }

    fn surah_ayahs(&self, surah: u16) -> Result<Vec<Ayah>> {
        let found: Vec<Ayah> = self
            .ayahs
            .iter()
            .filter(|a| a.ayah.at.surah == surah)
            .map(|a| self.with_primary(a.ayah.clone()))
            .collect();
        if found.is_empty() {
            bail!("no surah {surah} in the demo data");
        }
        Ok(found)
    }

    fn ayah_words(&self, at: AyahRef) -> Result<Vec<WordInfo>> {
        Ok(self.get(at)?.words.clone())
    }

    fn search(&self, query: &str, scope: SearchScope, limit: usize) -> Result<Vec<SearchHit>> {
        let query = query.trim();
        let mut hits = Vec::new();
        if query.is_empty() {
            return Ok(hits);
        }
        let (needle, fold): (Vec<char>, Fold) = match scope {
            SearchScope::Translation => (fold_plain(query).into_iter().map(|p| p.0).collect(), fold_plain),
            SearchScope::Arabic => (fold_arabic(query).into_iter().map(|p| p.0).collect(), fold_arabic),
        };
        for a in &self.ayahs {
            if hits.len() >= limit {
                break;
            }
            let hay = match scope {
                SearchScope::Translation => a.ayah.translation.as_deref().unwrap_or(""),
                SearchScope::Arabic => a.ayah.text.as_str(),
            };
            if let Some(span) = find_folded(hay, &needle, fold) {
                hits.push(SearchHit { at: a.ayah.at, span: Some(span) });
            }
        }
        Ok(hits)
    }
}

// ---------------------------------------------------------------------------
// Renderer
// ---------------------------------------------------------------------------

/// Draws every word as a box so the layout is visible without fonts:
/// ink-coloured boxes for words, rings for ayah-end markers, a band for the
/// surah title, a faint rule under each line.
#[derive(Default)]
pub struct DemoRenderer {
    /// Number of images rendered (tests use it to check caching).
    pub renders: u64,
}

impl DemoRenderer {
    pub fn new() -> Self {
        Self::default()
    }
}

struct Canvas {
    bmp: Bitmap,
}

impl Canvas {
    fn new(w: u32, h: u32, paper: Rgba) -> Self {
        let mut bmp = Bitmap::new(w, h);
        if paper.3 != 0 {
            for px in bmp.data.chunks_exact_mut(4) {
                px.copy_from_slice(&[paper.0, paper.1, paper.2, paper.3]);
            }
        }
        Self { bmp }
    }

    fn blend(&mut self, x: u32, y: u32, c: Rgba) {
        if x >= self.bmp.width || y >= self.bmp.height || c.3 == 0 {
            return;
        }
        let i = (y as usize * self.bmp.width as usize + x as usize) * 4;
        let d = &mut self.bmp.data[i..i + 4];
        let a = c.3 as u32;
        let da = d[3] as u32;
        if da == 0 {
            d.copy_from_slice(&[c.0, c.1, c.2, c.3]);
            return;
        }
        for (k, s) in [c.0, c.1, c.2].into_iter().enumerate() {
            d[k] = ((s as u32 * a + d[k] as u32 * (255 - a) + 127) / 255) as u8;
        }
        d[3] = (a + da * (255 - a) / 255).min(255) as u8;
    }

    fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, c: Rgba) {
        let x0 = x.max(0.0).round() as u32;
        let y0 = y.max(0.0).round() as u32;
        let x1 = ((x + w).max(0.0).round() as u32).min(self.bmp.width);
        let y1 = ((y + h).max(0.0).round() as u32).min(self.bmp.height);
        for py in y0..y1 {
            for px in x0..x1 {
                self.blend(px, py, c);
            }
        }
    }

    fn outline(&mut self, x: f32, y: f32, w: f32, h: f32, t: f32, c: Rgba) {
        let t = t.max(1.0);
        self.fill(x, y, w, t, c);
        self.fill(x, y + h - t, w, t, c);
        self.fill(x, y + t, t, h - 2.0 * t, c);
        self.fill(x + w - t, y + t, t, h - 2.0 * t, c);
    }

    fn ring(&mut self, cx: f32, cy: f32, r: f32, t: f32, c: Rgba) {
        let r = r.max(1.0);
        let inner = (r - t.max(1.0)).max(0.0);
        let x0 = (cx - r).floor().max(0.0) as u32;
        let y0 = (cy - r).floor().max(0.0) as u32;
        for py in y0..=(cy + r).ceil().max(0.0) as u32 {
            for px in x0..=(cx + r).ceil().max(0.0) as u32 {
                let d = ((px as f32 + 0.5 - cx).powi(2) + (py as f32 + 0.5 - cy).powi(2)).sqrt();
                if d <= r && d >= inner {
                    self.blend(px, py, c);
                }
            }
        }
    }
}

fn with_alpha(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, ((c.3 as u32 * a as u32) / 255) as u8)
}

/// Width of a word in "letters": characters that take up room.
fn letters(w: &Word) -> f32 {
    crate::text::width(&w.text).max(1) as f32
}

fn pixel_rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x: x.max(0.0).round() as u32,
        y: y.max(0.0).round() as u32,
        w: w.max(1.0).round() as u32,
        h: h.max(1.0).round() as u32,
    }
}

/// Draw one line of words right to left inside `x0..x0+width`, the line box
/// starting at `y` with height `line_h`. Returns the word boxes.
#[allow(clippy::too_many_arguments)]
fn draw_words(
    cv: &mut Canvas,
    words: &[Word],
    x0: f32,
    width: f32,
    y: f32,
    line_h: f32,
    unit: f32,
    justify: bool,
    theme: &quran_tty_core::Theme,
    highlight: &dyn Fn(&Word) -> bool,
    boxes: &mut Vec<WordBox>,
) {
    if words.is_empty() || width <= 0.0 {
        return;
    }
    let natural = |w: &Word| match w.kind {
        WordKind::Word => letters(w) * unit,
        WordKind::AyahEnd => line_h * 0.55,
    };
    let mut widths: Vec<f32> = words.iter().map(natural).collect();
    let mut gap = unit * 1.3;
    let total: f32 = widths.iter().sum();
    let n = words.len() as f32;
    let needed = total + gap * (n - 1.0);
    if needed > width {
        // Too much text for the line: shrink everything.
        let k = width / needed;
        widths.iter_mut().for_each(|w| *w *= k);
        gap *= k;
    } else if justify && words.len() > 1 {
        gap = (width - total) / (n - 1.0);
    }
    let used: f32 = widths.iter().sum::<f32>() + gap * (n - 1.0);
    // Right edge of the first word.
    let mut right = if justify || needed > width { x0 + width } else { x0 + (width + used) / 2.0 };
    let box_h = line_h * 0.46;
    let box_y = y + (line_h - box_h) / 2.0;
    for (w, &ww) in words.iter().zip(&widths) {
        let x = right - ww;
        if highlight(w) {
            cv.fill(x - gap / 2.0, y + line_h * 0.08, ww + gap, line_h * 0.84, theme.highlight);
        }
        match w.kind {
            WordKind::Word => cv.fill(x, box_y, ww, box_h, with_alpha(theme.ink, 215)),
            WordKind::AyahEnd => {
                let r = (ww.min(line_h * 0.6)) / 2.0;
                cv.ring(x + ww / 2.0, y + line_h / 2.0, r, (r * 0.3).max(1.0), theme.marker);
            }
        }
        boxes.push(WordBox { word_id: w.id, at: w.at, rect: pixel_rect(x, box_y, ww, box_h) });
        right = x - gap;
    }
}

impl PageRenderer for DemoRenderer {
    fn render_page(&mut self, page: &Page, opts: &PageOptions) -> Result<Rendered> {
        self.renders += 1;
        let (w, h) = (opts.width.max(1), opts.height.max(1));
        let mut cv = Canvas::new(w, h, opts.theme.paper);
        let (wf, hf) = (w as f32, h as f32);
        let mut margin = wf * 0.045;
        if opts.frame {
            let t = (wf / 300.0).max(1.0);
            cv.outline(margin, margin, wf - 2.0 * margin, hf - 2.0 * margin, t, opts.theme.marker);
            let inner = margin + t * 3.0;
            cv.outline(inner, inner, wf - 2.0 * inner, hf - 2.0 * inner, t, opts.theme.marker);
            margin = inner + wf * 0.035;
        }
        let content_w = wf - 2.0 * margin;
        let content_h = hf - 2.0 * margin;
        let slots = page.lines.iter().map(|l| l.number).max().unwrap_or(1).max(LINES_PER_PAGE) as f32;
        let line_h = content_h / slots;
        // Short pages (page 1) sit in the middle of the page.
        let used = page.lines.iter().map(|l| l.number).max().unwrap_or(1) as f32;
        let top = margin + (slots - used) * line_h / 2.0;
        let unit = content_w / 50.0;
        let mut boxes = Vec::new();
        for line in &page.lines {
            let y = top + (line.number.max(1) - 1) as f32 * line_h;
            match line.kind {
                LineKind::SurahName { .. } => {
                    let t = (wf / 300.0).max(1.0);
                    cv.outline(margin, y + line_h * 0.12, content_w, line_h * 0.76, t, opts.theme.marker);
                    let bw = content_w * 0.3;
                    cv.fill(margin + (content_w - bw) / 2.0, y + line_h * 0.34, bw, line_h * 0.32, with_alpha(opts.theme.ink, 215));
                }
                LineKind::Basmala => {
                    let bw = content_w * 0.11;
                    let gap = unit * 1.3;
                    let total = bw * 4.0 + gap * 3.0;
                    for i in 0..4 {
                        let x = margin + (content_w - total) / 2.0 + i as f32 * (bw + gap);
                        cv.fill(x, y + line_h * 0.3, bw, line_h * 0.4, with_alpha(opts.theme.ink, 215));
                    }
                }
                LineKind::Ayahs => {
                    cv.fill(margin, y + line_h * 0.9, content_w, (hf / 900.0).max(1.0), with_alpha(opts.theme.marker, 60));
                    let hl = opts.highlight;
                    draw_words(
                        &mut cv,
                        &line.words,
                        margin,
                        content_w,
                        y,
                        line_h,
                        unit,
                        !line.centered,
                        &opts.theme,
                        &|w: &Word| Some(w.at) == hl,
                        &mut boxes,
                    );
                }
            }
        }
        Ok(Rendered { bitmap: cv.bmp, words: boxes })
    }

    fn render_text(&mut self, words: &[Word], opts: &TextOptions) -> Result<Rendered> {
        self.renders += 1;
        let font = opts.font_px.max(2.0);
        let width = opts.width.max(1);
        let line_h = (font * 1.9).round().max(2.0);
        let unit = font * 0.5;
        let gap = unit * 1.3;
        let wf = width as f32;
        let natural = |w: &Word| match w.kind {
            WordKind::Word => letters(w) * unit,
            WordKind::AyahEnd => line_h * 0.55,
        };
        // Greedy wrap.
        let mut rows: Vec<Vec<Word>> = vec![Vec::new()];
        let mut used = 0.0f32;
        for w in words {
            let ww = natural(w);
            let row = rows.last_mut().expect("at least one row");
            if !row.is_empty() && used + gap + ww > wf {
                rows.push(vec![w.clone()]);
                used = ww;
            } else {
                used += if row.is_empty() { ww } else { gap + ww };
                row.push(w.clone());
            }
        }
        let height = (rows.len() as f32 * line_h) as u32;
        let mut cv = Canvas::new(width, height.max(1), opts.theme.paper);
        let mut boxes = Vec::new();
        let hl = opts.highlight_word;
        for (i, row) in rows.iter().enumerate() {
            let y = i as f32 * line_h;
            // Natural spacing, flush right, as Arabic text sets.
            let total: f32 = row.iter().map(natural).sum::<f32>() + gap * (row.len().max(1) - 1) as f32;
            let x0 = (wf - total).max(0.0);
            draw_words(
                &mut cv,
                row,
                x0,
                wf - x0,
                y,
                line_h,
                unit,
                true,
                &opts.theme,
                &|w: &Word| Some(w.id) == hl,
                &mut boxes,
            );
        }
        Ok(Rendered { bitmap: cv.bmp, words: boxes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quran_tty_core::Theme;

    #[test]
    fn page_one_is_the_fatiha_as_the_mushaf_breaks_it() {
        let s = DemoStore::new();
        let p = s.page(1).unwrap();
        assert_eq!(p.lines.len(), 8);
        assert_eq!(p.lines[0].kind, LineKind::SurahName { surah: 1 });
        let ranges: Vec<(u32, u32)> =
            p.lines[1..].iter().map(|l| (l.words[0].id, l.words.last().unwrap().id)).collect();
        assert_eq!(ranges, vec![(1, 5), (6, 10), (11, 17), (18, 23), (24, 29), (30, 33), (34, 36)]);
        assert!(p.lines.iter().all(|l| l.centered));
        let meta = s.page_meta(1).unwrap();
        assert_eq!((meta.first_ayah, meta.last_ayah), (AyahRef::new(1, 1), AyahRef::new(1, 7)));
        let a = s.ayah(AyahRef::new(1, 5)).unwrap();
        assert_eq!(a.translation.as_deref(), Some("Thee do we serve and Thee do we beseech for help."));
        assert_eq!(a.text.split(' ').count(), 4);
        let words = s.ayah_words(AyahRef::new(1, 5)).unwrap();
        assert_eq!(words.len(), 5);
        assert_eq!(words[4].word.kind, WordKind::AyahEnd);
        assert_eq!(words[4].word.text, "٥");
        assert_eq!(words[1].gloss.as_deref(), Some("we worship"));
    }

    #[test]
    fn structure_is_consistent() {
        let s = DemoStore::new();
        let info = s.mushaf().unwrap();
        assert!(info.pages > 20);
        let surahs = s.surahs().unwrap();
        assert_eq!(surahs.len(), 12);
        assert_eq!(surahs[1].ayah_count, 286);
        // Word ids are sequential across pages and lines.
        let mut next = 1u32;
        let mut names = 0;
        let mut basmalas = 0;
        for n in 1..=info.pages {
            let p = s.page(n).unwrap();
            assert!(p.lines.len() <= 15, "page {n}");
            for (i, l) in p.lines.iter().enumerate() {
                assert_eq!(l.number as usize, i + 1);
                match l.kind {
                    LineKind::SurahName { .. } => names += 1,
                    LineKind::Basmala => basmalas += 1,
                    LineKind::Ayahs => assert!(!l.words.is_empty()),
                }
                for w in &l.words {
                    assert_eq!(w.id, next);
                    assert_eq!(w.page, n);
                    next += 1;
                }
            }
            let meta = s.page_meta(n).unwrap();
            assert!(meta.first_ayah <= meta.last_ayah);
        }
        assert_eq!(names, 12);
        // No basmala line for surah 1 (it is ayah 1) nor surah 9.
        assert_eq!(basmalas, 10);
        // Every ayah is on the page the store says, and pages never go back.
        let mut last_page = 0;
        for su in &surahs {
            assert_eq!(su.first_page, s.page_of(AyahRef::new(su.number, 1)).unwrap());
            for a in s.surah_ayahs(su.number).unwrap() {
                assert!(a.page >= last_page);
                last_page = a.page;
                assert_eq!(s.page_of(a.at).unwrap(), a.page);
            }
        }
        assert!(s.ayah(AyahRef::new(2, 287)).is_err());
        assert!(s.ayah(AyahRef::new(13, 1)).is_err());
        assert!(s.page(0).is_err());
        assert!(s.page(info.pages + 1).is_err());
    }

    #[test]
    fn search_finds_spans() {
        let s = DemoStore::new();
        let hits = s.search("beneficent", SearchScope::Translation, 50).unwrap();
        assert_eq!(hits.iter().map(|h| h.at).collect::<Vec<_>>(), vec![AyahRef::new(1, 1), AyahRef::new(1, 3)]);
        let t = s.ayah(hits[0].at).unwrap().translation.unwrap();
        let (a, b) = hits[0].span.unwrap();
        assert_eq!(&t[a..b], "Beneficent");

        // Arabic: typed without diacritics, found in the pointed text.
        let hits = s.search("الرحمن", SearchScope::Arabic, 50).unwrap();
        assert_eq!(hits.iter().map(|h| h.at).collect::<Vec<_>>(), vec![AyahRef::new(1, 1), AyahRef::new(1, 3)]);
        let text = s.ayah(hits[1].at).unwrap().text;
        let (a, b) = hits[1].span.unwrap();
        assert!(text.is_char_boundary(a) && text.is_char_boundary(b));
        assert!(text[a..b].starts_with('ٱ'));

        assert!(s.search("", SearchScope::Translation, 50).unwrap().is_empty());
        assert_eq!(s.search("dolor", SearchScope::Translation, 5).unwrap().len(), 5);
        assert!(s.search("zzzz", SearchScope::Arabic, 5).unwrap().is_empty());
    }

    #[test]
    fn renderer_gives_exact_size_and_boxes() {
        let s = DemoStore::new();
        let mut r = DemoRenderer::new();
        let page = s.page(1).unwrap();
        let opts = PageOptions {
            width: 320,
            height: 500,
            theme: Theme::CREAM,
            highlight: Some(AyahRef::new(1, 5)),
            frame: true,
        };
        let out = r.render_page(&page, &opts).unwrap();
        assert_eq!((out.bitmap.width, out.bitmap.height), (320, 500));
        assert_eq!(out.bitmap.data.len(), 320 * 500 * 4);
        assert_eq!(out.words.len(), 36);
        for b in &out.words {
            assert!(b.rect.x + b.rect.w <= 320 && b.rect.y + b.rect.h <= 500, "{b:?}");
        }
        // Right to left: the first word of a line is to the right of the second.
        assert!(out.words[0].rect.x > out.words[1].rect.x);
        // The highlight changes pixels.
        let plain = r.render_page(&page, &PageOptions { highlight: None, ..opts.clone() }).unwrap();
        assert_ne!(plain.bitmap.data, out.bitmap.data);
        // Degenerate sizes do not panic.
        r.render_page(&page, &PageOptions { width: 1, height: 1, ..opts.clone() }).unwrap();
        r.render_page(&s.page(2).unwrap(), &PageOptions { width: 7, height: 3, ..opts }).unwrap();
    }

    #[test]
    fn text_wraps_to_width() {
        let s = DemoStore::new();
        let mut r = DemoRenderer::new();
        let words: Vec<Word> =
            s.ayah_words(AyahRef::new(1, 7)).unwrap().into_iter().map(|w| w.word).collect();
        let opts = TextOptions { width: 600, font_px: 24.0, theme: Theme::NIGHT, highlight_word: None };
        let wide = r.render_text(&words, &opts).unwrap();
        let narrow = r.render_text(&words, &TextOptions { width: 150, ..opts.clone() }).unwrap();
        assert_eq!(wide.bitmap.width, 600);
        assert!(narrow.bitmap.height > wide.bitmap.height);
        assert_eq!(narrow.words.len(), words.len());
        r.render_text(&[], &opts).unwrap();
        r.render_text(&words, &TextOptions { width: 1, font_px: 0.0, ..opts }).unwrap();
    }
}
