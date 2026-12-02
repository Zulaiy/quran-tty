//! Cache of rendered bitmaps, keyed by everything that affects the pixels:
//! what is drawn, the pixel size, the theme and the highlight.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use quran_tty_core::{AyahRef, PageNo, Rendered, Result};

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum RenderKey {
    Page {
        page: PageNo,
        width: u32,
        height: u32,
        theme: [u8; 16],
        highlight: Option<AyahRef>,
        frame: bool,
    },
    /// A run of words with consecutive ids, wrapped to `width`.
    Text {
        first_word: u32,
        count: u32,
        width: u32,
        /// Font size in hundredths of a pixel (floats do not hash).
        font_cpx: u32,
        theme: [u8; 16],
        highlight_word: Option<u32>,
    },
    /// Free Arabic text (not words of the mushaf), wrapped to `width`.
    Prose {
        /// Hash of the text.
        text: u64,
        width: u32,
        font_cpx: u32,
        theme: [u8; 16],
    },
}

impl RenderKey {
    /// A number that identifies the pixels, for change detection.
    pub fn id(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.hash(&mut h);
        h.finish()
    }
}

/// Mix extra facts (a crop offset, a padded size) into a pixel identity.
pub fn mix(id: u64, extra: &[u64]) -> u64 {
    let mut h = DefaultHasher::new();
    id.hash(&mut h);
    extra.hash(&mut h);
    h.finish()
}

/// Least-recently-used cache bounded by total bitmap bytes.
pub struct RenderCache {
    map: HashMap<RenderKey, Rc<Rendered>>,
    order: VecDeque<RenderKey>,
    bytes: usize,
    budget: usize,
    pub hits: u64,
    pub misses: u64,
}

impl RenderCache {
    pub fn new(budget_bytes: usize) -> Self {
        Self { map: HashMap::new(), order: VecDeque::new(), bytes: 0, budget: budget_bytes, hits: 0, misses: 0 }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
        self.bytes = 0;
    }

    /// The cached image for `key`, rendering it with `render` on a miss.
    pub fn get_or_render(
        &mut self,
        key: RenderKey,
        render: impl FnOnce() -> Result<Rendered>,
    ) -> Result<Rc<Rendered>> {
        if let Some(hit) = self.map.get(&key) {
            let hit = hit.clone();
            self.hits += 1;
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
            self.order.push_back(key);
            return Ok(hit);
        }
        self.misses += 1;
        let rendered = Rc::new(render()?);
        self.bytes += rendered.bitmap.data.len();
        self.map.insert(key.clone(), rendered.clone());
        self.order.push_back(key);
        // Evict the oldest entries, but never the one just made.
        while self.bytes > self.budget && self.order.len() > 1 {
            if let Some(old) = self.order.pop_front() {
                if let Some(r) = self.map.remove(&old) {
                    self.bytes -= r.bitmap.data.len();
                }
            }
        }
        Ok(rendered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quran_tty_core::Bitmap;

    fn key(page: PageNo, hl: Option<AyahRef>) -> RenderKey {
        RenderKey::Page { page, width: 10, height: 10, theme: [0; 16], highlight: hl, frame: true }
    }

    fn img() -> Result<Rendered> {
        Ok(Rendered { bitmap: Bitmap::new(10, 10), words: vec![] })
    }

    #[test]
    fn renders_once_per_key() {
        let mut c = RenderCache::new(1 << 20);
        let mut calls = 0;
        for _ in 0..3 {
            c.get_or_render(key(1, None), || {
                calls += 1;
                img()
            })
            .unwrap();
        }
        assert_eq!(calls, 1);
        assert_eq!((c.hits, c.misses), (2, 1));
        // A different highlight is a different image.
        c.get_or_render(key(1, Some(AyahRef::new(1, 5))), img).unwrap();
        assert_eq!(c.misses, 2);
        assert_ne!(key(1, None).id(), key(1, Some(AyahRef::new(1, 5))).id());
        assert_eq!(key(1, None).id(), key(1, None).id());
    }

    #[test]
    fn evicts_least_recently_used() {
        // Each image is 400 bytes; room for two.
        let mut c = RenderCache::new(800);
        c.get_or_render(key(1, None), img).unwrap();
        c.get_or_render(key(2, None), img).unwrap();
        c.get_or_render(key(1, None), img).unwrap(); // touch 1
        c.get_or_render(key(3, None), img).unwrap(); // evicts 2
        assert_eq!(c.len(), 2);
        let before = c.misses;
        c.get_or_render(key(1, None), img).unwrap();
        assert_eq!(c.misses, before);
        c.get_or_render(key(2, None), img).unwrap();
        assert_eq!(c.misses, before + 1);
    }

    #[test]
    fn errors_are_not_cached() {
        let mut c = RenderCache::new(800);
        assert!(c.get_or_render(key(1, None), || Err(anyhow::anyhow!("boom"))).is_err());
        assert!(c.is_empty());
        assert!(c.get_or_render(key(1, None), img).is_ok());
    }

    #[test]
    fn mix_changes_identity() {
        assert_ne!(mix(1, &[0]), mix(1, &[1]));
        assert_eq!(mix(1, &[5, 6]), mix(1, &[5, 6]));
    }
}
