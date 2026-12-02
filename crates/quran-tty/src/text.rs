//! Small text helpers: display width, truncation, word wrap, folding of
//! transliteration diacritics, base64.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Display width in terminal cells.
pub fn width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

/// Cut `s` to at most `max` cells, ending in `…` when something was cut.
pub fn truncate(s: &str, max: usize) -> String {
    if width(s) <= max {
        return s.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > max - 1 {
            break;
        }
        out.push(c);
        used += w;
    }
    out.push('…');
    out
}

/// Greedy word wrap to `max` cells. Words longer than a line are split.
/// Always returns at least one line for non-empty input.
pub fn wrap(s: &str, max: usize) -> Vec<String> {
    let max = max.max(1);
    let mut lines = Vec::new();
    for para in s.split('\n') {
        let mut line = String::new();
        let mut used = 0;
        for word in para.split_whitespace() {
            let w = width(word);
            if used > 0 && used + 1 + w <= max {
                line.push(' ');
                line.push_str(word);
                used += 1 + w;
                continue;
            }
            if used > 0 {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            if w <= max {
                line.push_str(word);
                used = w;
            } else {
                // Hard split of an over-long word.
                for c in word.chars() {
                    let cw = c.width().unwrap_or(0);
                    if used + cw > max {
                        lines.push(std::mem::take(&mut line));
                        used = 0;
                    }
                    line.push(c);
                    used += cw;
                }
            }
        }
        if used > 0 || para.is_empty() {
            lines.push(line);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Lower-case ASCII skeleton of a transliterated name, for fuzzy matching:
/// "Āl ʿImrān" becomes "al imran", "Al-Fātiḥah" becomes "al fatihah".
pub fn fold_latin(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let mapped = match c {
            'ā' | 'á' | 'à' | 'â' | 'Ā' | 'Á' => 'a',
            'ī' | 'í' | 'î' | 'Ī' => 'i',
            'ū' | 'ú' | 'û' | 'Ū' => 'u',
            'ē' | 'é' | 'Ē' => 'e',
            'ō' | 'ó' | 'Ō' => 'o',
            'ḥ' | 'Ḥ' | 'ẖ' => 'h',
            'ṣ' | 'Ṣ' | 'š' | 'Š' => 's',
            'ḍ' | 'Ḍ' | 'ḏ' => 'd',
            'ṭ' | 'Ṭ' | 'ṯ' => 't',
            'ẓ' | 'Ẓ' | 'ż' => 'z',
            'ġ' | 'ğ' => 'g',
            'ñ' => 'n',
            // ʿayn, hamza and apostrophes carry no weight when typing a name.
            'ʿ' | 'ʾ' | '\'' | '’' | '‘' | '`' | 'ʻ' | 'ʼ' => continue,
            '-' | '_' | '–' => ' ',
            c if c.is_ascii() => c.to_ascii_lowercase(),
            c => {
                for l in c.to_lowercase() {
                    out.push(l);
                }
                continue;
            }
        };
        out.push(mapped);
    }
    out
}

/// Standard base64 with padding (for OSC 52).
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// The OSC 52 sequence that puts `text` on the system clipboard.
pub fn osc52(text: &str) -> String {
    format!("\x1b]52;c;{}\x07", base64(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_by_cells() {
        assert_eq!(truncate("hello", 10), "hello");
        assert_eq!(truncate("hello world", 6), "hello…");
        assert_eq!(truncate("hello", 0), "");
        assert_eq!(truncate("hello", 1), "…");
        assert!(width(&truncate("Al-Fātiḥah", 6)) <= 6);
    }

    #[test]
    fn wraps_words() {
        assert_eq!(wrap("the quick brown fox", 9), vec!["the quick", "brown fox"]);
        assert_eq!(wrap("", 9), vec![""]);
        assert_eq!(wrap("abcdefghij", 4), vec!["abcd", "efgh", "ij"]);
        for line in wrap("Thee do we serve and Thee do we beseech for help.", 20) {
            assert!(width(&line) <= 20);
        }
        // Never loops or panics on a zero width.
        assert!(!wrap("a b c", 0).is_empty());
    }

    #[test]
    fn folds_transliteration() {
        assert_eq!(fold_latin("Al-Fātiḥah"), "al fatihah");
        assert_eq!(fold_latin("Āl ʿImrān"), "al imran");
        assert_eq!(fold_latin("An-Nisāʾ"), "an nisa");
        assert_eq!(fold_latin("Ṭā Hā"), "ta ha");
    }

    #[test]
    fn base64_matches_known_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(osc52("2:255"), "\x1b]52;c;MjoyNTU=\x07");
    }
}
