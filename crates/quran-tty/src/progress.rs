//! What the reader has done: pages read (for the journey map and the khatm),
//! pages read today against a daily goal, surahs visited lately (for the
//! home screen) and how well each ayah is memorised (for hifz review).
//!
//! Days are counted from 1970-01-01 (UTC); `main` says which day it is.

use std::collections::BTreeMap;

use quran_tty_core::{AyahRef, PageNo};

/// Pages a day, unless the reader says otherwise.
pub const DEFAULT_GOAL: u16 = 4;
/// Surahs remembered on the home screen.
pub const RECENT: usize = 6;
/// Times a page is counted, at most (the map needs only a few shades).
pub const MAX_READS: u8 = 9;

/// How one ayah is memorised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Memo {
    /// Day of the last review.
    pub day: u32,
    /// Days until the next review.
    pub interval: u16,
    /// Words missed at the last review.
    pub slips: u8,
}

/// How an ayah stands, for the hifz panel and the journey map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strength {
    New,
    Shaky,
    Solid,
}

impl Memo {
    pub fn due(&self, today: u32) -> bool {
        self.day + self.interval as u32 <= today
    }

    pub fn strength(&self) -> Strength {
        if self.slips == 0 {
            Strength::Solid
        } else {
            Strength::Shaky
        }
    }

    /// After a review with `slips` words missed: a clean review doubles the
    /// wait, a slip brings the ayah back tomorrow.
    pub fn reviewed(old: Option<Memo>, today: u32, slips: u8) -> Memo {
        let interval = match (old, slips) {
            (_, s) if s > 0 => 1,
            (None, _) => 1,
            (Some(m), _) => (m.interval.max(1) * 2).min(180),
        };
        Memo { day: today, interval, slips }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// Times each page was read, index 0 for page 1.
    pub read: Vec<u8>,
    /// The day `today_pages` counts, and the count.
    pub today: (u32, u16),
    pub goal: u16,
    /// Last ayah seen in the surahs visited lately, newest first.
    pub recent: Vec<AyahRef>,
    pub hifz: BTreeMap<AyahRef, Memo>,
}

impl Progress {
    pub fn new(pages: PageNo) -> Self {
        Self { read: vec![0; pages as usize], goal: DEFAULT_GOAL, ..Default::default() }
    }

    /// Make room for `pages` pages (a state file from a shorter mushaf).
    pub fn fit(&mut self, pages: PageNo) {
        self.read.resize(pages as usize, 0);
        if self.goal == 0 {
            self.goal = DEFAULT_GOAL;
        }
    }

    pub fn reads(&self, page: PageNo) -> u8 {
        self.read.get(page as usize - 1).copied().unwrap_or(0)
    }

    /// The reader read `page` through (turned past it).
    pub fn page_read(&mut self, page: PageNo, today: u32) {
        if let Some(n) = self.read.get_mut((page as usize).wrapping_sub(1)) {
            *n = (*n + 1).min(MAX_READS);
        }
        if self.today.0 != today {
            self.today = (today, 0);
        }
        self.today.1 += 1;
    }

    pub fn pages_today(&self, today: u32) -> u16 {
        if self.today.0 == today {
            self.today.1
        } else {
            0
        }
    }

    /// The khatm under way: every page read `round` times is behind the
    /// reader; pages read once more are this round's.
    pub fn khatm(&self) -> (usize, usize) {
        let round = self.read.iter().copied().min().unwrap_or(0);
        let done = self.read.iter().filter(|&&n| n > round).count();
        (done, self.read.len())
    }

    /// The first page not yet read in this khatm.
    pub fn first_unread(&self) -> Option<PageNo> {
        let round = self.read.iter().copied().min()?;
        self.read.iter().position(|&n| n == round).map(|i| i as PageNo + 1)
    }

    /// `at` is where the reader is now.
    pub fn visit(&mut self, at: AyahRef) {
        self.recent.retain(|r| r.surah != at.surah);
        self.recent.insert(0, at);
        self.recent.truncate(RECENT);
    }

    pub fn due(&self, today: u32) -> impl Iterator<Item = (&AyahRef, &Memo)> {
        self.hifz.iter().filter(move |(_, m)| m.due(today))
    }

    pub fn strength(&self, at: AyahRef) -> Strength {
        self.hifz.get(&at).map_or(Strength::New, |m| m.strength())
    }

    // -- the state file --------------------------------------------------------

    /// Page counts as one digit a page.
    pub fn read_to_string(&self) -> String {
        self.read.iter().map(|n| char::from(b'0' + (*n).min(MAX_READS))).collect()
    }

    pub fn read_from_str(s: &str) -> Vec<u8> {
        s.chars().filter_map(|c| c.to_digit(10)).map(|d| d as u8).collect()
    }

    /// `"day interval slips"`.
    pub fn memo_to_string(m: &Memo) -> String {
        format!("{} {} {}", m.day, m.interval, m.slips)
    }

    pub fn memo_from_str(s: &str) -> Option<Memo> {
        let mut it = s.split_whitespace().map(str::parse::<u32>);
        let day = it.next()?.ok()?;
        let interval = it.next()?.ok()?.min(u16::MAX as u32) as u16;
        let slips = it.next()?.ok()?.min(u8::MAX as u32) as u8;
        Some(Memo { day, interval, slips })
    }
}

/// Today, as days since 1970-01-01 (UTC).
pub fn today() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| (d.as_secs() / 86_400) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_count_towards_today_and_the_khatm() {
        let mut p = Progress::new(5);
        p.page_read(1, 100);
        p.page_read(2, 100);
        assert_eq!(p.pages_today(100), 2);
        assert_eq!(p.pages_today(101), 0);
        assert_eq!(p.khatm(), (2, 5));
        assert_eq!(p.first_unread(), Some(3));
        p.page_read(3, 101);
        assert_eq!(p.pages_today(101), 1);
        // Once every page is read, the next khatm starts empty.
        p.page_read(4, 101);
        p.page_read(5, 101);
        assert_eq!(p.khatm(), (0, 5));
        assert_eq!(p.first_unread(), Some(1));
    }

    #[test]
    fn reviews_space_out_and_slips_bring_an_ayah_back() {
        let first = Memo::reviewed(None, 10, 0);
        assert_eq!((first.interval, first.strength()), (1, Strength::Solid));
        let second = Memo::reviewed(Some(first), 11, 0);
        assert_eq!(second.interval, 2);
        assert!(!second.due(12) && second.due(13));
        let slipped = Memo::reviewed(Some(second), 13, 2);
        assert_eq!((slipped.interval, slipped.strength()), (1, Strength::Shaky));
    }

    #[test]
    fn recent_keeps_one_place_per_surah() {
        let mut p = Progress::new(1);
        p.visit(AyahRef::new(2, 5));
        p.visit(AyahRef::new(36, 1));
        p.visit(AyahRef::new(2, 9));
        assert_eq!(p.recent, vec![AyahRef::new(2, 9), AyahRef::new(36, 1)]);
    }

    #[test]
    fn the_state_file_forms_round_trip() {
        let p = Progress { read: vec![0, 3, 9], ..Progress::new(3) };
        assert_eq!(Progress::read_from_str(&p.read_to_string()), p.read);
        let m = Memo { day: 20425, interval: 8, slips: 1 };
        assert_eq!(Progress::memo_from_str(&Progress::memo_to_string(&m)), Some(m));
        assert_eq!(Progress::memo_from_str("x 1 2"), None);
    }
}
