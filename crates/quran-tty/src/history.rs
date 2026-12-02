//! Jump history for `ctrl-o` / `ctrl-i`, like a browser's back and forward.

use quran_tty_core::AyahRef;

const LIMIT: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    back: Vec<AyahRef>,
    forward: Vec<AyahRef>,
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record that the reader is about to jump away from `from`.
    pub fn push(&mut self, from: AyahRef) {
        if self.back.last() != Some(&from) {
            self.back.push(from);
            if self.back.len() > LIMIT {
                self.back.remove(0);
            }
        }
        self.forward.clear();
    }

    /// Where `ctrl-o` goes from `current`, if anywhere.
    pub fn back(&mut self, current: AyahRef) -> Option<AyahRef> {
        let to = self.back.pop()?;
        self.forward.push(current);
        Some(to)
    }

    /// Where `ctrl-i` goes from `current`, if anywhere.
    pub fn forward(&mut self, current: AyahRef) -> Option<AyahRef> {
        let to = self.forward.pop()?;
        self.back.push(current);
        Some(to)
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(s: u16, a: u16) -> AyahRef {
        AyahRef::new(s, a)
    }

    #[test]
    fn back_and_forward_retrace_jumps() {
        let mut h = History::new();
        assert_eq!(h.back(r(1, 1)), None);
        // 1:1 → 2:255 → 18:10
        h.push(r(1, 1));
        h.push(r(2, 255));
        assert_eq!(h.back(r(18, 10)), Some(r(2, 255)));
        assert_eq!(h.back(r(2, 255)), Some(r(1, 1)));
        assert_eq!(h.back(r(1, 1)), None);
        assert_eq!(h.forward(r(1, 1)), Some(r(2, 255)));
        assert_eq!(h.forward(r(2, 255)), Some(r(18, 10)));
        assert_eq!(h.forward(r(18, 10)), None);
    }

    #[test]
    fn a_new_jump_drops_the_forward_list() {
        let mut h = History::new();
        h.push(r(1, 1));
        assert_eq!(h.back(r(2, 1)), Some(r(1, 1)));
        h.push(r(1, 1)); // jump somewhere new from 1:1
        assert_eq!(h.forward(r(3, 1)), None);
        assert_eq!(h.back(r(3, 1)), Some(r(1, 1)));
    }

    #[test]
    fn is_bounded_and_skips_repeats() {
        let mut h = History::new();
        h.push(r(1, 1));
        h.push(r(1, 1));
        assert_eq!(h.back(r(2, 1)), Some(r(1, 1)));
        assert_eq!(h.back(r(1, 1)), None);
        for i in 0..500 {
            h.push(r(2, i));
        }
        let mut n = 0;
        while h.back(r(1, 1)).is_some() {
            n += 1;
        }
        assert_eq!(n, LIMIT);
    }
}
