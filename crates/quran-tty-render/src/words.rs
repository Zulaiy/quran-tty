//! Turning a [`Word`] or a title line into a drawable [`Run`], choosing the
//! best font that is actually present.

use std::sync::Arc;

use quran_tty_core::{Word, WordKind};

use crate::fonts::{FontSet, Run};
use crate::surah_names::SURAH_NAMES_AR;

// --- QCF_BSML code points -------------------------------------------------
//
// Worked out from the font itself (cmap dump plus rendered contact sheets):
// the Arabic Presentation Forms block is reused as a private area.
//
//   U+FB51..FB53   basmala in three pieces (other pieces and variants follow)
//   U+FB8C         the word "سورة"
//   U+FB8D..FBB1   surah names 1..=37
//   U+FBD3..FC1F   surah names 38..=114 (U+FBB2..FBD2 is unmapped)
//   U+FC20         the ornamental title band, 16384 units (8 em) wide
//   U+FC21         the whole basmala as one glyph, as set above each surah
//   U+FC22, FC23   margin ornaments; U+FC30.. juz names (unused here)

/// The ornamental band behind a surah title.
pub(crate) const BAND: &str = "\u{FC20}";
/// The basmala as a single glyph.
pub(crate) const BASMALA: &str = "\u{FC21}";
/// The word "surah".
const SURAH_WORD: char = '\u{FB8C}';

/// The basmala in Unicode, for the fallback font.
const BASMALA_TEXT: &str = "بِسْمِ ٱللَّهِ ٱلرَّحْمَـٰنِ ٱلرَّحِيمِ";

/// Code point of a surah's name glyph in QCF_BSML.
pub(crate) fn surah_name_char(surah: u16) -> Option<char> {
    let code = match surah {
        1..=37 => 0xFB8D + u32::from(surah) - 1,
        38..=114 => 0xFBD3 + u32::from(surah) - 38,
        _ => return None,
    };
    char::from_u32(code)
}

fn arabic_digit(c: char) -> Option<char> {
    match c {
        '0'..='9' => char::from_u32(0x0660 + (c as u32 - '0' as u32)),
        '\u{0660}'..='\u{0669}' => Some(c),
        '\u{06F0}'..='\u{06F9}' => char::from_u32(0x0660 + (c as u32 - 0x06F0)),
        _ => None,
    }
}

/// The text handed to the fallback font for one word.
pub(crate) fn fallback_text(word: &Word) -> String {
    match word.kind {
        WordKind::AyahEnd => {
            // U+06DD ARABIC END OF AYAH encloses the digits that follow it.
            let mut digits: String = word.text.chars().filter_map(arabic_digit).collect();
            if digits.is_empty() {
                digits = word.at.ayah.to_string().chars().filter_map(arabic_digit).collect();
            }
            format!("\u{06DD}{digits}")
        }
        WordKind::Word => word.text.trim().to_owned(),
    }
}

/// A word's run: its glyph in the page font when both exist, otherwise the
/// Unicode text shaped with the fallback font. `None` when no font can draw it.
pub(crate) fn word_run(fonts: &mut FontSet, word: &Word) -> Option<Arc<Run>> {
    if let Some(code) = word.glyph.as_deref().filter(|code| !code.is_empty()) {
        if let Some(run) = fonts.page(word.page).and_then(|font| font.code_run(code)) {
            return Some(run);
        }
    }
    let text = fallback_text(word);
    fonts.fallback()?.shape(&text)
}

/// The band glyph, if the title font has it.
pub(crate) fn band_run(fonts: &mut FontSet) -> Option<Arc<Run>> {
    fonts.header()?.code_run(BAND)
}

/// "surah <name>" for a title line: the calligraphic glyphs of the title
/// font, else the name from the static table in the fallback font.
pub(crate) fn surah_name_run(fonts: &mut FontSet, surah: u16) -> Option<Arc<Run>> {
    if let Some(name) = surah_name_char(surah) {
        let code: String = [SURAH_WORD, name].iter().collect();
        if let Some(run) = fonts.header().and_then(|font| font.code_run(&code)) {
            return Some(run);
        }
    }
    let name = SURAH_NAMES_AR.get(usize::from(surah).checked_sub(1)?)?;
    fonts.fallback()?.shape(&format!("سورة {name}"))
}

/// The basmala set on its own line.
pub(crate) fn basmala_run(fonts: &mut FontSet) -> Option<Arc<Run>> {
    if let Some(run) = fonts.header().and_then(|font| font.code_run(BASMALA)) {
        return Some(run);
    }
    fonts.fallback()?.shape(BASMALA_TEXT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quran_tty_core::AyahRef;

    #[test]
    fn surah_name_code_points() {
        assert_eq!(surah_name_char(1), Some('\u{FB8D}'));
        assert_eq!(surah_name_char(37), Some('\u{FBB1}'));
        assert_eq!(surah_name_char(38), Some('\u{FBD3}'));
        assert_eq!(surah_name_char(114), Some('\u{FC1F}'));
        assert_eq!(surah_name_char(0), None);
        assert_eq!(surah_name_char(115), None);
    }

    #[test]
    fn ayah_end_text_for_the_fallback_font() {
        let mut word = Word {
            id: 5,
            at: AyahRef::new(2, 255),
            page: 42,
            position: 51,
            kind: WordKind::AyahEnd,
            text: "٢٥٥".into(),
            glyph: None,
        };
        assert_eq!(fallback_text(&word), "\u{06DD}٢٥٥");
        word.text = "255".into();
        assert_eq!(fallback_text(&word), "\u{06DD}٢٥٥");
        word.text = String::new();
        assert_eq!(fallback_text(&word), "\u{06DD}٢٥٥");
        word.kind = WordKind::Word;
        word.text = " قَالَ ".into();
        assert_eq!(fallback_text(&word), "قَالَ");
    }
}
