//! The key map shown by the help overlay (`?`). The Help mockup is the
//! authority for which key does what. Entries whose feature is not in this
//! build are kept so the map stays whole, flagged `ready: false`, and drawn
//! dimmed.

pub struct KeyHelp {
    pub keys: &'static str,
    pub does: &'static str,
    pub ready: bool,
}

pub struct KeyGroup {
    pub title: &'static str,
    pub keys: &'static [KeyHelp],
}

const fn k(keys: &'static str, does: &'static str) -> KeyHelp {
    KeyHelp { keys, does, ready: true }
}

const fn soon(keys: &'static str, does: &'static str) -> KeyHelp {
    KeyHelp { keys, does, ready: false }
}

pub const MOVE: KeyGroup = KeyGroup {
    title: "MOVE",
    keys: &[
        k("j  k", "next / previous ayah"),
        k("h  l", "next / previous page"),
        k("{  }", "previous / next surah"),
        k("gg  G", "first / last ayah"),
        k("ctrl-o/i", "jump back / forward"),
        k(":", "jump anywhere"),
        k("/", "search"),
        k("n  N", "next / previous match"),
        k("z  Z", "page only / two facing"),
        k("~  J", "home / journey map"),
    ],
};

pub const READ: KeyGroup = KeyGroup {
    title: "READ & STUDY",
    keys: &[
        k("v", "page view ⇄ study view"),
        k("w  b", "word lens / next word"),
        k("T", "compare translations"),
        k("t", "tafsir (s: choose which)"),
        soon("*", "ayahs sharing this root"),
        k("m", "mark this ayah"),
        k("'", "jump to a mark"),
        k("y  Y", "copy ref / ayah text"),
        k("+  −", "Arabic size"),
        k("c", "cream ⇄ night page"),
    ],
};

pub const LISTEN: KeyGroup = KeyGroup {
    title: "LISTEN",
    keys: &[
        k("space", "play / pause"),
        k("R", "repeat this ayah"),
        k("r", "recite yourself"),
        k("[  ]", "loop from / to here"),
        k("<  >", "slower / faster"),
        k("H", "hifz: hide the words"),
    ],
};

pub const COMMANDS: KeyGroup = KeyGroup {
    title: "COMMANDS",
    keys: &[
        k(":reciter", "choose a reciter"),
        k(":recite test", "test your memory"),
        k(":translation", "switch or add one"),
        k(",", "settings"),
        k(":doctor", "check this terminal"),
        k(":q", "quit"),
    ],
};

/// Groups per column, for three, two and one column layouts.
pub const COLUMNS_3: &[&[&KeyGroup]] = &[&[&MOVE], &[&READ], &[&LISTEN, &COMMANDS]];
pub const COLUMNS_2: &[&[&KeyGroup]] = &[&[&MOVE, &LISTEN], &[&READ, &COMMANDS]];
pub const COLUMNS_1: &[&[&KeyGroup]] = &[&[&MOVE, &READ, &LISTEN, &COMMANDS]];

/// Does this entry survive the help filter?
pub fn matches(entry: &KeyHelp, filter: &str) -> bool {
    let f = filter.trim().to_lowercase();
    f.is_empty() || entry.keys.to_lowercase().contains(&f) || entry.does.to_lowercase().contains(&f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_matches_keys_and_descriptions() {
        let page = &MOVE.keys[1];
        assert!(matches(page, ""));
        assert!(matches(page, "page"));
        assert!(matches(page, "PAGE"));
        assert!(matches(page, "h"));
        assert!(!matches(page, "surah"));
    }

    #[test]
    fn every_layout_shows_every_group() {
        for cols in [COLUMNS_3, COLUMNS_2, COLUMNS_1] {
            let n: usize = cols.iter().map(|c| c.len()).sum();
            assert_eq!(n, 4);
        }
    }
}
