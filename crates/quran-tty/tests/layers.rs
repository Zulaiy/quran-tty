//! The page is sent to kitty-style terminals as two stacked images. This
//! checks, with the real renderer and real data, that stacking them gives the
//! same picture as drawing the page in one go.
//!
//! Skips (and says so) when the data or fonts are not present.

use quran_tty::ui::PageLayer;
use quran_tty_core::{AyahRef, Bitmap, PageOptions, PageRenderer, QuranStore, Theme};

fn backends() -> Option<(quran_tty_data::Store, quran_tty_render::Renderer)> {
    let dir = std::env::var_os("QURAN_TTY_DATA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data"));
    let db = dir.join(quran_tty_data::DB_FILE);
    if !db.is_file() || !dir.join("fonts/qpc-v1/p3.ttf").is_file() {
        eprintln!("SKIPPED: no data at {}", dir.display());
        return None;
    }
    let store = quran_tty_data::Store::open(&db).ok()?;
    Some((store, quran_tty_render::Renderer::new(quran_tty_render::FontConfig::from_data_dir(&dir))))
}

/// `top` (straight alpha) over an opaque `bottom`.
fn stack(bottom: &Bitmap, top: &Bitmap) -> Bitmap {
    assert_eq!((bottom.width, bottom.height), (top.width, top.height));
    let mut out = bottom.clone();
    for (o, t) in out.data.chunks_exact_mut(4).zip(top.data.chunks_exact(4)) {
        let a = t[3] as u32;
        for c in 0..3 {
            o[c] = ((t[c] as u32 * a + o[c] as u32 * (255 - a) + 127) / 255) as u8;
        }
    }
    out
}

#[test]
fn stacked_layers_equal_the_whole_page() {
    let Some((store, mut renderer)) = backends() else { return };
    // (page, highlighted ayah): an ordinary page, a title page, a short one.
    for (number, at) in [(3u16, AyahRef::new(2, 9)), (604, AyahRef::new(113, 2)), (1, AyahRef::new(1, 5))] {
        let page = store.page(number).unwrap();
        for theme in [Theme::CREAM, Theme::NIGHT] {
            for frame in [true, false] {
                let opts = |theme: Theme, highlight| PageOptions { width: 470, height: 810, theme, highlight, frame };
                let whole = renderer.render_page(&page, &opts(theme, Some(at))).unwrap();
                let base = renderer.render_page(&page, &opts(PageLayer::Base.theme(theme), Some(at))).unwrap();
                let ink = renderer.render_page(&page, &opts(PageLayer::Ink.theme(theme), None)).unwrap();

                // The paper layer is opaque and carries no ink: it differs
                // from bare paper only where the highlight is.
                assert!(base.bitmap.data.chunks_exact(4).all(|p| p[3] == 255), "paper layer must be opaque");
                // The ink layer has a transparent background.
                let clear = ink.bitmap.data.chunks_exact(4).filter(|p| p[3] == 0).count();
                assert!(clear * 2 > (470 * 810), "ink layer should be mostly transparent, {clear} clear pixels");
                // Same layout in all three.
                assert_eq!(whole.words, base.words);
                assert_eq!(whole.words, ink.words);

                let stacked = stack(&base.bitmap, &ink.bitmap);
                let worst = stacked
                    .data
                    .iter()
                    .zip(&whole.bitmap.data)
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap();
                assert!(worst <= 3, "page {number} frame={frame}: stacked layers differ from the whole page by {worst}");
            }
        }
    }
}
