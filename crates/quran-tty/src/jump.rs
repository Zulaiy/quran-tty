//! What can be typed into the `:` palette: places to go, commands, and
//! fuzzy surah names. Pure parsing; nothing here touches the store.

use quran_tty_core::{AyahRef, Surah};

use crate::gfx::GfxKind;
use crate::text::fold_latin;
use crate::theme::PageTheme;

/// A place (or a search) named by palette input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// `2:255`, `2 255`
    Ayah(AyahRef),
    /// `18`
    Surah(u16),
    /// `p 293`
    Page(u32),
    /// `j 15`
    Juz(u32),
    /// `/mercy`
    Search(String),
}

fn number_after(s: &str, prefixes: &[&str]) -> Option<u32> {
    let lower = s.to_ascii_lowercase();
    for p in prefixes {
        if let Some(rest) = lower.strip_prefix(p) {
            let rest = rest.trim();
            if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
                return rest.parse().ok();
            }
        }
    }
    None
}

/// Parse the structured forms. `None` means "not one of these" (the input
/// may still be a surah name or a command).
pub fn parse_target(input: &str) -> Option<Target> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(q) = s.strip_prefix('/') {
        let q = q.trim();
        return (!q.is_empty()).then(|| Target::Search(q.to_string()));
    }
    // Longest prefixes first so "page 3" is not read as "p" + "age 3".
    if let Some(n) = number_after(s, &["page", "p"]) {
        return Some(Target::Page(n));
    }
    if let Some(n) = number_after(s, &["juz", "j"]) {
        return Some(Target::Juz(n));
    }
    let is_num = |t: &str| !t.is_empty() && t.len() <= 5 && t.bytes().all(|b| b.is_ascii_digit());
    if is_num(s) {
        return s.parse().ok().map(Target::Surah);
    }
    let (a, b) = s.split_once(':').or_else(|| s.split_once(char::is_whitespace))?;
    let (a, b) = (a.trim(), b.trim());
    if is_num(a) && b.is_empty() {
        return a.parse().ok().map(Target::Surah);
    }
    if is_num(a) && is_num(b) {
        return Some(Target::Ayah(AyahRef::new(a.parse().ok()?, b.parse().ok()?)));
    }
    None
}

/// What `:set sharpen` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sharpen {
    /// This much, in tenths (`:set sharpen 0.7` is 7).
    To(u8),
    /// One step crisper or softer.
    More,
    Less,
    /// Back to the default for this terminal.
    Default,
    /// Say how much it is now.
    Show,
}

/// A `:` command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Quit,
    Doctor,
    Help,
    SetGfx(GfxKind),
    SetTheme(PageTheme),
    /// `:set pages ltr` makes `l` turn the page forward instead of `h`.
    SetPages { ltr: bool },
    /// `:set sharpen …`: how much sixel pictures are sharpened.
    SetSharpen(Sharpen),
    /// `:reciter` lists the reciters to choose from.
    Reciter,
    /// `:tafsir` lists the tafsirs to choose from.
    Tafsir,
    /// `:recite` starts or stops listening to the reader; `:recite test`
    /// declares the passage from the selected ayah to the end of the surah.
    Recite { test: bool },
    /// `:translation` opens the compare view; `:translation add` also opens
    /// the list of translations on offer.
    Translation { add: bool },
    /// `:settings`, or `:set` alone: the settings page.
    Settings,
    /// `:home`: the home screen.
    Home,
    /// `:journey`: every page, and how often each was read.
    Journey,
    /// `:review`: the first ayah due for hifz review.
    Review,
}

/// The commands the palette lists, with what they do.
pub const COMMANDS: &[(&str, &str)] = &[
    ("q", "quit"),
    ("doctor", "check this terminal"),
    ("reciter", "choose a reciter"),
    ("tafsir", "choose a tafsir"),
    ("recite", "recite, and the page follows you"),
    ("recite test", "test your memory from this ayah"),
    ("translation", "compare and choose translations"),
    ("translation add", "add a translation"),
    ("settings", "every setting in one place"),
    ("home", "the home screen"),
    ("journey", "every page, and how often each was read"),
    ("review", "the ayahs due for hifz review"),
    ("set gfx kitty", "pick a renderer"),
    ("set gfx sixel", "pick a renderer"),
    ("set gfx blocks", "pick a renderer"),
    ("set gfx text", "pick a renderer"),
    ("set theme cream", "cream page"),
    ("set theme night", "night page"),
    ("set pages ltr", "l turns the page forward"),
    ("set pages rtl", "h turns the page forward"),
    ("set sharpen more", "crisper sixel pages"),
    ("set sharpen less", "softer sixel pages"),
    ("set sharpen default", "sixel sharpening as it came"),
];

/// `None`: not a command. `Some(Err(..))`: a command with a bad argument.
pub fn parse_command(input: &str) -> Option<Result<Command, String>> {
    let s = input.trim().trim_start_matches(':').trim();
    let mut words = s.split_whitespace();
    let head = words.next()?.to_ascii_lowercase();
    let rest: Vec<&str> = words.collect();
    match head.as_str() {
        "q" | "quit" | "q!" if rest.is_empty() => Some(Ok(Command::Quit)),
        "doctor" if rest.is_empty() => Some(Ok(Command::Doctor)),
        "help" if rest.is_empty() => Some(Ok(Command::Help)),
        "settings" | "preferences" | "prefs" if rest.is_empty() => Some(Ok(Command::Settings)),
        "home" if rest.is_empty() => Some(Ok(Command::Home)),
        "journey" | "progress" if rest.is_empty() => Some(Ok(Command::Journey)),
        "review" | "hifz" if rest.is_empty() => Some(Ok(Command::Review)),
        "reciter" | "reciters" if rest.is_empty() => Some(Ok(Command::Reciter)),
        "tafsir" | "tafsirs" if rest.is_empty() => Some(Ok(Command::Tafsir)),
        "recite" => Some(match rest.as_slice() {
            [] => Ok(Command::Recite { test: false }),
            ["test"] => Ok(Command::Recite { test: true }),
            _ => Err("try :recite or :recite test".to_string()),
        }),
        "translation" | "translations" => Some(match rest.as_slice() {
            [] => Ok(Command::Translation { add: false }),
            ["add"] => Ok(Command::Translation { add: true }),
            _ => Err("try :translation or :translation add".to_string()),
        }),
        "set" => Some(match rest.as_slice() {
            [] => Ok(Command::Settings),
            ["gfx", v] => GfxKind::parse(v)
                .map(Command::SetGfx)
                .ok_or_else(|| format!("unknown renderer \"{v}\": kitty, sixel, blocks or text")),
            ["theme", v] => PageTheme::parse(v)
                .map(Command::SetTheme)
                .ok_or_else(|| format!("unknown theme \"{v}\": cream or night")),
            ["pages", v] => match v.to_ascii_lowercase().as_str() {
                "ltr" => Ok(Command::SetPages { ltr: true }),
                "rtl" => Ok(Command::SetPages { ltr: false }),
                _ => Err(format!("unknown page direction \"{v}\": ltr or rtl")),
            },
            ["sharpen"] => Ok(Command::SetSharpen(Sharpen::Show)),
            ["sharpen", v] => match v.to_ascii_lowercase().as_str() {
                "more" | "+" => Ok(Command::SetSharpen(Sharpen::More)),
                "less" | "-" => Ok(Command::SetSharpen(Sharpen::Less)),
                "default" | "auto" => Ok(Command::SetSharpen(Sharpen::Default)),
                "off" => Ok(Command::SetSharpen(Sharpen::To(0))),
                n => n
                    .parse::<f32>()
                    .ok()
                    .filter(|a| (0.0..=crate::gfx::sixel::MAX_SHARPEN).contains(a))
                    .map(|a| Command::SetSharpen(Sharpen::To((a * 10.0).round() as u8)))
                    .ok_or_else(|| format!("sharpen is 0 to {}, more, less or default", crate::gfx::sixel::MAX_SHARPEN)),
            },
            ["gfx"] => Err("set gfx kitty|sixel|blocks|text".to_string()),
            ["theme"] => Err("set theme cream|night".to_string()),
            ["pages"] => Err("set pages ltr|rtl".to_string()),
            _ => Err("set gfx … · set theme … · set pages … · set sharpen …".to_string()),
        }),
        _ => None,
    }
}

fn is_subsequence(needle: &str, hay: &str) -> bool {
    let mut it = hay.chars();
    needle.chars().all(|c| it.any(|h| h == c))
}

/// How well `query` (already folded, without spaces) matches a folded name.
/// Lower is better; `None` is no match.
fn name_rank(folded_name: &str, q: &str) -> Option<u8> {
    let compact: String = folded_name.chars().filter(|c| !c.is_whitespace()).collect();
    if compact == q {
        return Some(0);
    }
    // Word starts, as offsets into the compact form.
    let mut starts = Vec::new();
    let mut off = 0;
    for w in folded_name.split_whitespace() {
        starts.push(off);
        off += w.len();
    }
    if starts.iter().any(|&s| compact[s..].starts_with(q)) {
        return Some(1);
    }
    if compact.contains(q) {
        return Some(2);
    }
    None
}

/// Indices into `surahs` that match `query`, best first. An empty query
/// matches everything in order.
pub fn fuzzy_surahs(surahs: &[Surah], query: &str) -> Vec<usize> {
    let raw = query.trim();
    if raw.is_empty() {
        return (0..surahs.len()).collect();
    }
    let q: String = fold_latin(raw).chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Vec::new();
    }
    let mut ranked: Vec<(u8, usize)> = Vec::new();
    for (i, s) in surahs.iter().enumerate() {
        let name = fold_latin(&s.name_translit);
        let english = fold_latin(&s.name_en);
        let rank = if !raw.is_ascii() && s.name_ar.contains(raw) {
            Some(1)
        } else if let Some(r) = name_rank(&name, &q) {
            Some(r)
        } else if let Some(r) = name_rank(&english, &q) {
            Some(r + 3)
        } else if q.chars().count() >= 2
            && is_subsequence(&q, &name.chars().filter(|c| !c.is_whitespace()).collect::<String>())
        {
            Some(6)
        } else {
            None
        };
        if let Some(r) = rank {
            ranked.push((r, i));
        }
    }
    ranked.sort();
    ranked.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use quran_tty_core::Revelation;

    fn surah(number: u16, translit: &str, en: &str) -> Surah {
        Surah {
            number,
            name_ar: String::new(),
            name_translit: translit.to_string(),
            name_en: en.to_string(),
            ayah_count: 7,
            revelation: Revelation::Meccan,
            first_page: 1,
        }
    }

    fn list() -> Vec<Surah> {
        vec![
            surah(1, "Al-Fātiḥah", "The Opening"),
            surah(2, "Al-Baqarah", "The Cow"),
            surah(3, "Āl ʿImrān", "The Family of Imran"),
            surah(18, "Al-Kahf", "The Cave"),
            surah(81, "At-Takwīr", "The Folding Up"),
            surah(102, "At-Takāthur", "Rivalry in Increase"),
            surah(108, "Al-Kawthar", "Abundance"),
            surah(109, "Al-Kāfirūn", "The Disbelievers"),
        ]
    }

    fn numbers(q: &str) -> Vec<u16> {
        let l = list();
        fuzzy_surahs(&l, q).into_iter().map(|i| l[i].number).collect()
    }

    #[test]
    fn parses_ayah_refs() {
        assert_eq!(parse_target("2:255"), Some(Target::Ayah(AyahRef::new(2, 255))));
        assert_eq!(parse_target(" 2 : 255 "), Some(Target::Ayah(AyahRef::new(2, 255))));
        assert_eq!(parse_target("2 255"), Some(Target::Ayah(AyahRef::new(2, 255))));
        assert_eq!(parse_target("18"), Some(Target::Surah(18)));
        assert_eq!(parse_target("18:"), Some(Target::Surah(18)));
    }

    #[test]
    fn parses_page_and_juz() {
        assert_eq!(parse_target("p 293"), Some(Target::Page(293)));
        assert_eq!(parse_target("p293"), Some(Target::Page(293)));
        assert_eq!(parse_target("P 1"), Some(Target::Page(1)));
        assert_eq!(parse_target("page 42"), Some(Target::Page(42)));
        assert_eq!(parse_target("j 15"), Some(Target::Juz(15)));
        assert_eq!(parse_target("juz 30"), Some(Target::Juz(30)));
        assert_eq!(parse_target("j15"), Some(Target::Juz(15)));
    }

    #[test]
    fn parses_search() {
        assert_eq!(parse_target("/mercy"), Some(Target::Search("mercy".into())));
        assert_eq!(parse_target("/ two words "), Some(Target::Search("two words".into())));
        assert_eq!(parse_target("/"), None);
    }

    #[test]
    fn rejects_bad_input() {
        for bad in ["", "   ", "abc", "2:x", "x:2", "2:255:1", "p", "p x", "j", "juz", "-1", "2:-5", "999999:1", "p 1 2", "kahf"] {
            assert_eq!(parse_target(bad), None, "{bad:?}");
        }
        // Too big for a reference: not a target, and no panic.
        assert_eq!(parse_target("70000:1"), None);
        assert_eq!(parse_target("1:70000"), None);
    }

    #[test]
    fn parses_commands() {
        assert_eq!(parse_command("q"), Some(Ok(Command::Quit)));
        assert_eq!(parse_command(":q"), Some(Ok(Command::Quit)));
        assert_eq!(parse_command("quit"), Some(Ok(Command::Quit)));
        assert_eq!(parse_command("doctor"), Some(Ok(Command::Doctor)));
        assert_eq!(parse_command("set gfx kitty"), Some(Ok(Command::SetGfx(GfxKind::Kitty))));
        assert_eq!(parse_command("set gfx blocks"), Some(Ok(Command::SetGfx(GfxKind::Blocks))));
        assert_eq!(parse_command("set  gfx  text"), Some(Ok(Command::SetGfx(GfxKind::Text))));
        assert_eq!(parse_command("set theme night"), Some(Ok(Command::SetTheme(PageTheme::Night))));
        assert_eq!(parse_command("set theme cream"), Some(Ok(Command::SetTheme(PageTheme::Cream))));
        assert_eq!(parse_command("set pages ltr"), Some(Ok(Command::SetPages { ltr: true })));
        assert_eq!(parse_command("set gfx sixel"), Some(Ok(Command::SetGfx(GfxKind::Sixel))));
        assert!(matches!(parse_command("set gfx iterm"), Some(Err(_))));
        assert_eq!(parse_command("set sharpen 0.7"), Some(Ok(Command::SetSharpen(Sharpen::To(7)))));
        assert_eq!(parse_command("set sharpen 1"), Some(Ok(Command::SetSharpen(Sharpen::To(10)))));
        assert_eq!(parse_command("set sharpen off"), Some(Ok(Command::SetSharpen(Sharpen::To(0)))));
        assert_eq!(parse_command("set sharpen more"), Some(Ok(Command::SetSharpen(Sharpen::More))));
        assert_eq!(parse_command("set sharpen"), Some(Ok(Command::SetSharpen(Sharpen::Show))));
        assert!(matches!(parse_command("set sharpen 9"), Some(Err(_))));
        assert!(matches!(parse_command("set sharpen lots"), Some(Err(_))));
        assert_eq!(parse_command("set"), Some(Ok(Command::Settings)));
        assert_eq!(parse_command("settings"), Some(Ok(Command::Settings)));
        assert!(matches!(parse_command("set theme"), Some(Err(_))));
        assert_eq!(parse_command("qaf"), None);
        assert_eq!(parse_command("kahf"), None);
        assert_eq!(parse_command(""), None);
        // Every listed command parses.
        for (name, _) in COMMANDS {
            assert!(matches!(parse_command(name), Some(Ok(_))), "{name}");
        }
    }

    #[test]
    fn fuzzy_orders_word_starts_before_substrings() {
        // Word starts (Al-Kahf, Al-Kawthar, Al-Kāfirūn) come before a match
        // inside a word (At-Takāthur), as in the palette mockup.
        assert_eq!(numbers("ka"), vec![18, 108, 109, 102]);
    }

    #[test]
    fn fuzzy_ignores_diacritics_case_and_hyphens() {
        assert_eq!(numbers("fatiha"), vec![1]);
        assert_eq!(numbers("FATIHAH"), vec![1]);
        assert_eq!(numbers("al-kahf"), vec![18]);
        assert_eq!(numbers("alkahf"), vec![18]);
        assert_eq!(numbers("al kahf"), vec![18]);
        assert_eq!(numbers("imran"), vec![3]);
        assert_eq!(numbers("Āl ʿImrān"), vec![3]);
    }

    #[test]
    fn fuzzy_falls_back_to_meaning_then_subsequence() {
        assert_eq!(numbers("cave"), vec![18]);
        assert_eq!(numbers("cow"), vec![2]);
        assert_eq!(numbers("bqr"), vec![2]);
        assert_eq!(numbers("zzz"), Vec::<u16>::new());
        assert_eq!(numbers("").len(), 8);
        assert_eq!(numbers("ʿ"), Vec::<u16>::new());
    }
}
