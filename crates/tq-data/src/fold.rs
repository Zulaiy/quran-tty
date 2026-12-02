//! Text folding for search.
//!
//! The Arabic table here is the same one `scripts/build_db.py` uses to fill
//! `ayahs.fold_uthmani` and `ayahs.fold_imlaei`; a test folds every ayah with
//! this code and compares it with what the script stored. Change the two
//! together (and bump `fold_version` in the script).
//!
//! Folding an Arabic string:
//!
//! * drops tatweel, all harakat, the dagger alef, Quranic annotation marks
//!   (pause marks, small letters, ayah-end, rub-el-hizb and sajdah signs) and
//!   invisible format characters;
//! * maps every alef form (آ أ إ ٱ ...) to ا, ؤ to و, ئ to ي, ى to ي, ة to ه and
//!   keheh to kaf;
//! * collapses runs of white space to one space and trims both ends.
//!
//! Everything else is kept as it is.

/// Ranges of code points that are removed, inclusive.
const DROP: &[(u32, u32)] = &[
    (0x0610, 0x061A), // honorifics and small high signs
    (0x0640, 0x0640), // tatweel
    (0x064B, 0x065F), // harakat, maddah, hamza above/below, subscript alef
    (0x0670, 0x0670), // superscript (dagger) alef
    (0x06D6, 0x06ED), // Quranic annotation marks and signs
    (0x0898, 0x089F), // Arabic Extended-B marks
    (0x08CA, 0x08FF), // Arabic Extended-A marks (open tanween and others)
    (0x200B, 0x200F), // zero width characters, direction marks
    (0x202A, 0x202E), // bidi embedding controls
    (0x2060, 0x2069), // word joiner, bidi isolates
    (0xFEFF, 0xFEFF), // byte order mark
];

fn is_dropped(c: char) -> bool {
    let cp = c as u32;
    DROP.iter().any(|&(lo, hi)| lo <= cp && cp <= hi)
}

fn is_space(c: char) -> bool {
    matches!(c as u32, 0x09..=0x0D | 0x20 | 0xA0 | 0x2000..=0x200A | 0x202F | 0x3000)
}

fn map_letter(c: char) -> char {
    match c as u32 {
        0x0622 | 0x0623 | 0x0625 | 0x0671 | 0x0672 | 0x0673 | 0x0675 => '\u{0627}',
        0x0624 => '\u{0648}',
        0x0626 | 0x0649 | 0x06CC => '\u{064A}',
        0x0629 => '\u{0647}',
        0x06A9 => '\u{0643}',
        _ => c,
    }
}

/// A folded string that remembers where each of its characters came from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folded {
    /// The folded text.
    pub text: String,
    /// For every `char` of `text`: the byte range of the source it stands for.
    map: Vec<(u32, u32)>,
    /// Byte length of the source string.
    source_len: usize,
}

impl Folded {
    /// Byte range in the source string for a byte range of `self.text`.
    ///
    /// The end is stretched over any characters that folding dropped right
    /// after the match (the vowel marks of the last matched letter), so a
    /// highlight covers whole letters with their marks.
    pub fn source_span(&self, source: &str, start: usize, end: usize) -> Option<(usize, usize)> {
        if start >= end || end > self.text.len() || source.len() != self.source_len {
            return None;
        }
        let first = self.text[..start].chars().count();
        let last = self.text[..end].chars().count().checked_sub(1)?;
        let (s, _) = *self.map.get(first)?;
        let (_, mut e) = *self.map.get(last)?;
        for c in source[e as usize..].chars() {
            if is_dropped(c) {
                e += c.len_utf8() as u32;
            } else {
                break;
            }
        }
        Some((s as usize, e as usize))
    }
}

fn fold_with<F>(source: &str, mut each: F) -> Folded
where
    F: FnMut(char, &mut dyn FnMut(char)),
{
    let mut out = Folded {
        text: String::with_capacity(source.len()),
        map: Vec::new(),
        source_len: source.len(),
    };
    let mut pending_space: Option<(u32, u32)> = None;
    for (i, c) in source.char_indices() {
        let range = (i as u32, (i + c.len_utf8()) as u32);
        if is_space(c) {
            // Remember only the first space of a run; it is emitted when the
            // next kept character arrives, so leading and trailing runs vanish.
            pending_space.get_or_insert(range);
            continue;
        }
        let mut produced: Vec<char> = Vec::new();
        each(c, &mut |x| produced.push(x));
        if produced.is_empty() {
            continue;
        }
        if let Some(space) = pending_space.take() {
            if !out.text.is_empty() {
                out.text.push(' ');
                out.map.push(space);
            }
        }
        for x in produced {
            out.text.push(x);
            out.map.push(range);
        }
    }
    out
}

/// Fold Arabic text and keep the source positions.
pub fn fold_arabic_mapped(source: &str) -> Folded {
    fold_with(source, |c, emit| {
        if !is_dropped(c) {
            emit(map_letter(c));
        }
    })
}

/// Fold Arabic text: no diacritics, letter variants unified, single spaces.
pub fn fold_arabic(source: &str) -> String {
    fold_arabic_mapped(source).text
}

/// Fold each word, leave out the ones that fold to nothing, join with a space.
/// This is how the `fold_*` columns of the `ayahs` table are built.
pub fn fold_arabic_words<'a, I>(words: I) -> String
where
    I: IntoIterator<Item = &'a str>,
{
    let mut out = String::new();
    for w in words {
        let f = fold_arabic(w);
        if f.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&f);
    }
    out
}

/// Lower-case text with single spaces, keeping the source positions.
pub fn fold_latin_mapped(source: &str) -> Folded {
    fold_with(source, |c, emit| {
        for l in c.to_lowercase() {
            emit(l);
        }
    })
}

/// Lower-case text with single spaces (the `text_folded` column of
/// `translation_texts`).
pub fn fold_latin(source: &str) -> String {
    fold_latin_mapped(source).text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_marks_and_unifies_letters() {
        // bismillah ar-rahman ar-rahim, Uthmani spelling
        let s = "بِسْمِ ٱللَّهِ ٱلرَّحْمَـٰنِ ٱلرَّحِيمِ";
        assert_eq!(fold_arabic(s), "بسم الله الرحمن الرحيم");
        // alef forms, hamza carriers, alef maqsura, ta marbuta
        assert_eq!(fold_arabic("أَإِآٱ"), "اااا");
        assert_eq!(fold_arabic("مُؤْمِن"), "مومن");
        assert_eq!(fold_arabic("شَيْئًا"), "شييا");
        assert_eq!(fold_arabic("هُدًى"), "هدي");
        assert_eq!(fold_arabic("رَحْمَةٌ"), "رحمه");
        // tatweel, pause marks, rub el hizb, sajdah, end of ayah
        assert_eq!(fold_arabic("۞ قَالَ ۚ لَا ۩ ۝"), "قال لا");
        // tanween variant marks and open tanween
        assert_eq!(fold_arabic("عَلِيمٌۭ"), "عليم");
        assert_eq!(fold_arabic("سَمِيعٌۢ"), "سميع");
        assert_eq!(fold_arabic("عَلِيمٞ"), "عليم");
    }

    #[test]
    fn white_space_is_collapsed_and_trimmed() {
        assert_eq!(fold_arabic("  قل \u{00A0}\t هو  "), "قل هو");
        assert_eq!(fold_arabic("\u{200F}قل"), "قل");
        assert_eq!(fold_arabic("ً ٌ"), "");
        assert_eq!(
            fold_latin("  The   LORD\tof\nthe Worlds "),
            "the lord of the worlds"
        );
    }

    #[test]
    fn words_that_fold_to_nothing_are_skipped() {
        assert_eq!(fold_arabic_words(["۞", "قُلْ", "ۚ", "هُوَ"]), "قل هو");
    }

    #[test]
    fn spans_map_back_to_whole_letters() {
        let s = "ٱلْحَمْدُ لِلَّهِ رَبِّ ٱلْعَـٰلَمِينَ";
        let f = fold_arabic_mapped(s);
        assert_eq!(f.text, "الحمد لله رب العلمين");
        let at = f.text.find("لله").unwrap();
        let (a, b) = f.source_span(s, at, at + "لله".len()).unwrap();
        assert_eq!(&s[a..b], "لِلَّهِ");
        // a match across a space
        let at = f.text.find("لله رب").unwrap();
        let (a, b) = f.source_span(s, at, at + "لله رب".len()).unwrap();
        assert_eq!(&s[a..b], "لِلَّهِ رَبِّ");
        // whole string
        let (a, b) = f.source_span(s, 0, f.text.len()).unwrap();
        assert_eq!((a, b), (0, s.len()));
    }

    #[test]
    fn latin_spans_survive_case_and_spacing() {
        let s = "Praise be to  Allah, Lord of the Worlds";
        let f = fold_latin_mapped(s);
        let at = f.text.find("to allah").unwrap();
        let (a, b) = f.source_span(s, at, at + "to allah".len()).unwrap();
        assert_eq!(&s[a..b], "to  Allah");
        assert!(f.source_span(s, 3, 3).is_none());
        assert!(f.source_span("other", 0, 2).is_none());
    }
}
