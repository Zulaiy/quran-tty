//! Render tests: every screen at the three reference sizes, landmarks
//! asserted, each frame dumped as text under `out/app-snapshots/` for a
//! human (or the lead) to read; plus tiny sizes and the image pipeline.

use std::path::PathBuf;

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{Event, KeyCode};
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::Terminal;
use quran_tty_core::AyahRef;

use super::*;
use crate::app::tests::{demo_app, key, keys};
use crate::app::{App, AppOptions};
use crate::demo::{DemoRenderer, DemoStore};
use crate::gfx::testing::{Op, Recorder};
use crate::gfx::{Graphics, HalfBlocks, NoGraphics};

const SIZES: [(u16, u16); 3] = [(160, 45), (110, 32), (80, 24)];

fn app_with(gfx: Box<dyn Graphics>) -> App {
    App::new(Box::new(DemoStore::new()), Box::new(DemoRenderer::new()), gfx, AppOptions::default()).unwrap()
}

fn render(app: &mut App, w: u16, h: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    terminal.draw(|f| app.draw(f)).unwrap();
    terminal.backend().buffer().clone()
}

fn rows(buf: &Buffer) -> Vec<String> {
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect()
}

fn snapshot_dir() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../out/app-snapshots"))
}

/// Write the frame as text. Failing to write (read-only checkout) is not a
/// test failure.
fn dump(name: &str, buf: &Buffer) {
    let dir = snapshot_dir();
    let _ = std::fs::create_dir_all(&dir);
    let text: String = rows(buf).iter().map(|r| format!("{}\n", r.trim_end())).collect();
    let stem = format!("{name}-{}x{}", buf.area.width, buf.area.height);
    let _ = std::fs::write(dir.join(format!("{stem}.txt")), text);
    // The same frame with its colours, one cell per line, for
    // `tools/snap2png.py` to turn into a picture.
    let hex = |c: Color, default: &str| match c {
        Color::Rgb(r, g, b) => format!("{r:02x}{g:02x}{b:02x}"),
        _ => default.to_string(),
    };
    let mut cells = format!("{} {}\n", buf.area.width, buf.area.height);
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            let c = &buf[(x, y)];
            let bold = c.modifier.contains(ratatui::style::Modifier::BOLD) as u8;
            let italic = c.modifier.contains(ratatui::style::Modifier::ITALIC) as u8;
            cells.push_str(&format!("{x} {y} {} {} {bold}{italic} {}\n", hex(c.fg, "c9d1d9"), hex(c.bg, "0d1117"), c.symbol()));
        }
    }
    let _ = std::fs::create_dir_all(dir.join("cells"));
    let _ = std::fs::write(dir.join("cells").join(format!("{stem}.cells")), cells);
}

fn has(rows: &[String], needle: &str) -> bool {
    rows.iter().any(|r| r.contains(needle))
}

#[track_caller]
fn assert_has(rows: &[String], needle: &str) {
    assert!(has(rows, needle), "missing {needle:?} in:\n{}", rows.join("\n"));
}

/// (x, y) of the first occurrence of `needle`, in cells.
fn find(buf: &Buffer, needle: &str) -> Option<(u16, u16)> {
    for (y, row) in rows(buf).iter().enumerate() {
        if let Some(byte) = row.find(needle) {
            // Symbols are one cell each here (rows() joins one symbol per cell),
            // so count symbols, not bytes.
            let mut x = 0u16;
            let mut seen = 0usize;
            for cx in 0..buf.area.width {
                if seen >= byte {
                    x = cx;
                    break;
                }
                seen += buf[(cx, y as u16)].symbol().len();
            }
            return Some((x, y as u16));
        }
    }
    None
}

/// Every occurrence of `needle`, as (x, y) in cells.
fn find_all(buf: &Buffer, needle: &str) -> Vec<(u16, u16)> {
    let mut out = Vec::new();
    for y in 0..buf.area.height {
        // Byte offset of each cell in the row's text.
        let mut text = String::new();
        let mut offsets = Vec::new();
        for x in 0..buf.area.width {
            offsets.push(text.len());
            text.push_str(buf[(x, y)].symbol());
        }
        let mut from = 0;
        while let Some(i) = text[from..].find(needle) {
            let byte = from + i;
            if let Ok(x) = offsets.binary_search(&byte) {
                out.push((x as u16, y));
            }
            from = byte + needle.len().max(1);
        }
    }
    out
}

/// Is some occurrence of `needle` drawn with this foreground and background?
#[track_caller]
fn assert_styled(buf: &Buffer, needle: &str, fg: Color, bg: Color) {
    let found = find_all(buf, needle);
    assert!(
        found.iter().any(|&(x, y)| buf[(x, y)].fg == fg && buf[(x, y)].bg == bg),
        "{needle:?} not drawn with fg {fg:?} on bg {bg:?}; occurrences: {:?}",
        found.iter().map(|&(x, y)| (x, y, buf[(x, y)].fg, buf[(x, y)].bg)).collect::<Vec<_>>()
    );
}

fn status_row(rows: &[String]) -> &str {
    rows.last().unwrap()
}

fn hint_row(rows: &[String]) -> &str {
    &rows[rows.len() - 2]
}

// -- reader -------------------------------------------------------------------

fn reader_app(gfx: Box<dyn Graphics>) -> App {
    let mut app = app_with(gfx);
    app.goto(AyahRef::new(1, 5)).unwrap();
    app
}

#[test]
fn reader_three_panes_at_160x45() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    let buf = render(&mut app, 160, 45);
    dump("reader", &buf);
    let rows = rows(&buf);
    let status = status_row(&rows);
    assert!(status.starts_with(" PAGE  1 Al-Fātiḥah · 1:5 / 7  Juz 1 · Hizb 1 · Page 1 "), "{status:?}");
    assert!(status.ends_with(" gfx blocks ✓ "), "{status:?}");
    assert!(status.contains("Demo data"), "{status:?}");
    let hints = hint_row(&rows);
    assert!(hints.starts_with(" j/k ayah  h/l page  / search  : jump  v study  space play  r recite  m mark"), "{hints:?}");
    assert!(hints.ends_with("? help "), "{hints:?}");
    for landmark in ["SURAHS 12", "AYAH 1:5", "Thee do we serve and Thee do", "TRANSLITERATION", "Iyyāka naʿbudu wa iyyāka nastaʿīn", "REVELATION", "Meccan", "JUZ · HIZB", "1 · 1", "PAGE", "WORDS", "BOOKMARKS"] {
        assert_has(&rows, landmark);
    }
    // The current surah is the selected row of the list.
    let (x, y) = find(&buf, "Al-Fātiḥah").unwrap();
    assert!(x < 20);
    assert_eq!(buf[(x, y)].bg, theme::SEL_BG);
    assert_eq!(buf[(x, y)].fg, theme::BRIGHT);
    let (x2, y2) = find(&buf, "Al-Baqarah").unwrap();
    assert_eq!(buf[(x2, y2)].bg, theme::BG);
    // The mode chip is accent on dark.
    assert_eq!(buf[(1, 44)].bg, theme::ACCENT);
    // The page is painted with half-blocks in the middle pane.
    assert!(rows.iter().filter(|r| r.contains("▀▀▀▀▀▀▀▀")).count() > 20);
    // Cream paper somewhere in the middle.
    let mid = &buf[(80, 20)];
    assert_eq!(mid.symbol(), "▀");
    assert!(matches!(mid.fg, Color::Rgb(r, _, _) if r > 150), "{:?}", mid.fg);
}

#[test]
fn reader_page_keeps_the_mushaf_aspect() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    let buf = render(&mut app, 160, 45);
    // Measure the block of half-block cells.
    let (mut x0, mut x1, mut y0, mut y1) = (u16::MAX, 0, u16::MAX, 0);
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            if buf[(x, y)].symbol() == "▀" {
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
        }
    }
    let (cols, lines) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
    let (cw, ch) = app.gfx().cell_px();
    let aspect = (cols * cw as f32) / (lines * ch as f32);
    assert!((aspect - PAGE_ASPECT).abs() < 0.05, "aspect {aspect} from {cols}x{lines} cells");
    // It uses nearly the full height of the pane.
    assert!(lines >= 38.0, "{lines}");
}

#[test]
fn reader_two_panes_at_110x32() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    let buf = render(&mut app, 110, 32);
    dump("reader", &buf);
    let rows = rows(&buf);
    assert_eq!(reader_layout(110, 32), ReaderLayout::Two);
    assert!(!has(&rows, "SURAHS"));
    assert_has(&rows, "AYAH 1:5");
    assert_has(&rows, "BOOKMARKS");
    assert!(status_row(&rows).starts_with(" PAGE  1 Al-Fātiḥah · 1:5 / 7  Juz 1 · Hizb 1 · Page 1 "));
    assert!(hint_row(&rows).ends_with("? help "));
}

#[test]
fn reader_compact_at_80x24() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    let buf = render(&mut app, 80, 24);
    dump("reader", &buf);
    let rows = rows(&buf);
    assert_eq!(reader_layout(80, 24), ReaderLayout::Compact);
    assert!(rows[0].starts_with("  1 Al-Fātiḥah · The Opening · Meccan"), "{:?}", rows[0]);
    assert!(rows[0].trim_end().ends_with("juz 1 · page 1 / 116") || rows[0].contains("juz 1 · page 1 / "), "{:?}", rows[0]);
    let status = status_row(&rows);
    assert!(status.starts_with(" PAGE  1:5 / 7  80×24 · line view "), "{status:?}");
    assert!(status.ends_with(" gfx blocks ✓ "), "{status:?}");
    assert!(hint_row(&rows).starts_with(" j/k ayah  h/l page  / search  : jump  v study"), "{:?}", hint_row(&rows));
    assert_has(&rows, "  1:5   Thee do we serve and Thee do we beseech for help.");
    // A long reference gets a wider column instead of running into the text.
    let mut far = app_with(Box::new(HalfBlocks::new(None)));
    far.goto(AyahRef::new(12, 111)).unwrap();
    let far_rows = super::tests::rows(&render(&mut far, 80, 24));
    assert_has(&far_rows, "  12:111  Demo text for 12:111, not a translation:");
    assert_has(&rows, "Iyyāka naʿbudu wa iyyāka nastaʿīn");
    assert_has(&rows, "ayah 5 / 7 ━");
    assert_has(&rows, "surahs :");
    // A band of the page, not the whole page: at least 8 rows of it.
    let band = rows.iter().filter(|r| r.contains("▀▀▀▀▀▀▀▀")).count();
    assert!((8..=16).contains(&band), "{band}");
}

#[test]
fn reader_text_fallback_shows_the_words() {
    for (w, h) in SIZES {
        let mut app = reader_app(Box::new(NoGraphics::new(None)));
        let buf = render(&mut app, w, h);
        dump("reader-text", &buf);
        let rows = rows(&buf);
        assert!(status_row(&rows).ends_with(" gfx text "), "{:?}", status_row(&rows));
        assert!(!has(&rows, "▀"));
        // The selected ayah's text is on screen, highlighted.
        let (x, y) = find(&buf, "نَعْبُدُ").unwrap_or_else(|| panic!("ayah text missing at {w}x{h}:\n{}", rows.join("\n")));
        assert_eq!(buf[(x, y)].bg, app.theme.highlight_on_paper());
        assert_has(&rows, "﴿٥﴾");
    }
    // In text mode the surah list shows the Arabic names too.
    let mut app = reader_app(Box::new(NoGraphics::new(None)));
    let rows = rows(&render(&mut app, 160, 45));
    assert_has(&rows, "البقرة");
}

#[test]
fn reader_full_page_and_night_theme() {
    let mut app = app_with(Box::new(HalfBlocks::new(None)));
    app.goto(AyahRef::new(2, 255)).unwrap();
    keys(&mut app, "ma");
    keys(&mut app, "c");
    let buf = render(&mut app, 160, 45);
    dump("reader-page-night", &buf);
    let rows = rows(&buf);
    assert_has(&rows, "AYAH 2:255");
    assert_has(&rows, "Demo text for 2:255, not a");
    assert_has(&rows, "● a  Al-Baqarah");
    assert_has(&rows, "2:255");
    // Night paper is dark.
    let mid = &buf[(80, 20)];
    assert!(matches!(mid.bg, Color::Rgb(r, _, _) if r < 120), "{:?}", mid.bg);
    // A message replaces the hints until the next key.
    assert!(hint_row(&rows).contains("night page"), "{:?}", hint_row(&rows));
}

#[test]
fn zoom_scrolls_the_page_to_the_selected_ayah() {
    let mut app = app_with(Box::new(HalfBlocks::new(None)));
    app.goto_page(3).unwrap();
    let before = rows(&render(&mut app, 160, 45));
    keys(&mut app, "+++");
    let buf = render(&mut app, 160, 45);
    dump("reader-zoomed", &buf);
    let after = rows(&buf);
    let width = |rows: &[String]| rows.iter().map(|r| r.matches('▀').count()).max().unwrap_or(0);
    assert!(width(&after) > width(&before), "{} vs {}", width(&after), width(&before));
    // Still a full-height window.
    assert!(after.iter().filter(|r| r.contains("▀▀▀▀")).count() >= 38);
}

// -- study --------------------------------------------------------------------

fn study_app(gfx: Box<dyn Graphics>) -> App {
    let mut app = reader_app(gfx);
    keys(&mut app, "vw");
    app
}

#[test]
fn study_at_all_sizes() {
    for (w, h) in SIZES {
        let mut app = study_app(Box::new(HalfBlocks::new(None)));
        let buf = render(&mut app, w, h);
        dump("study", &buf);
        let rows = rows(&buf);
        let status = status_row(&rows);
        assert!(status.starts_with(" STUDY  1 Al-Fātiḥah · 1:5 / 7 · word 2 "), "{w}x{h}: {status:?}");
        assert!(status.ends_with(" gfx blocks ✓ "), "{status:?}");
        assert_eq!(buf[(1, h - 1)].bg, theme::TEAL);
        let hints = hint_row(&rows);
        assert!(hints.starts_with(" j/k ayah  w/b word  y copy ref"), "{hints:?}");
        assert!(hints.ends_with("? help "), "{hints:?}");
        // The selected ayah, expanded.
        assert_has(&rows, "Thee do we serve and Thee do we beseech for help.");
        assert_has(&rows, "Iyyāka naʿbudu wa iyyāka nastaʿīn");
        let (x, y) = find(&buf, "1:5").unwrap();
        assert_eq!(buf[(x, y)].fg, theme::ACCENT, "{w}x{h}");
        assert_eq!(buf[(x, y)].bg, theme::POP_BG, "{w}x{h}");
        assert_eq!(buf[(0, y)].symbol(), "▌");
        // Word cards with the selected word's gloss in accent.
        for gloss in ["You alone", "we worship", "and You alone"] {
            assert_has(&rows, gloss);
        }
        if w >= 110 {
            assert_has(&rows, "we ask for help");
        } else {
            // Three cards fit across; the rest are a `w` away.
            assert_has(&rows, "words 1–3 of 4");
        }
        assert_styled(&buf, "we worship", theme::ACCENT, theme::POP_SEL);
        assert_styled(&buf, "You alone", theme::TEXT, theme::BG);
        // Right to left: the first word's card is right of the second's.
        let card_x = |needle: &str, bg: Color| {
            find_all(&buf, needle).into_iter().filter(|&(x, y)| buf[(x, y)].bg == bg).map(|p| p.0).max().unwrap()
        };
        assert!(card_x("You alone", theme::BG) > card_x("we worship", theme::POP_SEL), "{w}x{h}");
        // Context above.
        assert_has(&rows, "1:4");
        assert_has(&rows, "Master of the day of requital.");
        if w >= 100 {
            assert_has(&rows, "WORD 2 OF 4");
            assert_has(&rows, "naʿbudu");
        } else {
            assert!(!has(&rows, "WORD 2 OF 4"));
        }
        if h >= 45 {
            assert_has(&rows, "1:3");
            assert_has(&rows, "1:6");
            assert_has(&rows, "Guide us on the right path,");
        }
    }
}

#[test]
fn study_text_fallback_and_long_ayahs() {
    let mut app = study_app(Box::new(NoGraphics::new(None)));
    let buf = render(&mut app, 160, 45);
    dump("study-text", &buf);
    let text_rows = rows(&buf);
    assert_has(&text_rows, "نَعْبُدُ");
    assert_has(&text_rows, "WORD 2 OF 4");
    assert!(!has(&text_rows, "▀"));

    // A long placeholder ayah: more words than fit in the card rows.
    let mut app = app_with(Box::new(HalfBlocks::new(None)));
    let long = (1..=286)
        .map(|a| AyahRef::new(2, a))
        .find(|at| app.word_count(*at) > 30)
        .expect("the demo has long ayahs");
    app.goto(long).unwrap();
    keys(&mut app, "v");
    for (w, h) in SIZES {
        let buf = render(&mut app, w, h);
        dump("study-long", &buf);
        let rows = rows(&buf);
        assert_has(&rows, "words 1–");
        assert!(status_row(&rows).contains("· word 1"));
    }
    // Walk through every word; the selected card stays on screen.
    let n = app.word_count(long);
    for i in 1..n {
        keys(&mut app, "w");
        let rows = rows(&render(&mut app, 110, 32));
        assert!(status_row(&rows).contains(&format!("· word {}", i + 1)), "{:?}", status_row(&rows));
        assert_has(&rows, &format!("word {}", i + 1));
    }
}

// -- palette ------------------------------------------------------------------

#[test]
fn palette_at_all_sizes() {
    for (w, h) in SIZES {
        let mut app = reader_app(Box::new(HalfBlocks::new(None)));
        keys(&mut app, ":al");
        key(&mut app, KeyCode::Down);
        let buf = render(&mut app, w, h);
        dump("palette", &buf);
        let rows = rows(&buf);
        assert_has(&rows, ": al");
        assert_has(&rows, "matches");
        assert_has(&rows, "SURAHS");
        for landmark in ["Al-Fātiḥah", "The Opening", "7 ayahs · Meccan", "Al-Baqarah", "286 ayahs · Medinan"] {
            assert_has(&rows, landmark);
        }
        assert_has(&rows, "2:255 ayah  p 293 page  j 15 juz  /mercy search text");
        assert_has(&rows, "↑↓ move  ↵ open  esc close");
        // Second row selected: edge marker and highlight.
        assert_styled(&buf, "The Cow", theme::DIM, theme::POP_SEL);
        assert_styled(&buf, "Al-Baqarah", theme::BRIGHT, theme::POP_SEL);
        assert_styled(&buf, "The Opening", theme::DIM, theme::POP_BG);
        let (_, y) = find(&buf, "The Cow").unwrap();
        assert!(rows[y as usize].contains('▌'));
        // The screen behind stays, dimmed; the status bar is untouched.
        assert!(status_row(&rows).starts_with(" PAGE "), "{:?}", status_row(&rows));
        assert_eq!(buf[(1, h - 1)].bg, theme::ACCENT);
    }
}

#[test]
fn palette_empty_states_and_commands() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, ":");
    let buf = render(&mut app, 160, 45);
    dump("palette-empty", &buf);
    let r = rows(&buf);
    assert_has(&r, "27 matches");
    assert_has(&r, "SURAHS");
    assert_has(&r, "Yūsuf");
    assert_has(&r, "COMMANDS");
    assert_has(&r, ":reciter");

    keys(&mut app, "2:300");
    let buf = render(&mut app, 160, 45);
    dump("palette-error", &buf);
    assert_has(&rows(&buf), "no ayah 2:300: Al-Baqarah has 286 ayahs");

    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, ":2:255");
    let buf = render(&mut app, 110, 32);
    dump("palette-ayah", &buf);
    let r = rows(&buf);
    assert_has(&r, "GO TO");
    assert_has(&r, "Al-Baqarah · ayah 255 of 286");
    assert_has(&r, "1 match");

    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, ":set");
    let buf = render(&mut app, 80, 24);
    dump("palette-commands", &buf);
    let r = rows(&buf);
    assert_has(&r, "COMMANDS");
    assert_has(&r, ":set theme night");
    assert_has(&r, "pick a renderer");
}

// -- help ---------------------------------------------------------------------

#[test]
fn help_at_all_sizes() {
    for (w, h) in SIZES {
        let mut app = reader_app(Box::new(HalfBlocks::new(None)));
        keys(&mut app, "?");
        let buf = render(&mut app, w, h);
        dump("help", &buf);
        let rows = rows(&buf);
        assert_has(&rows, "? Keys");
        assert_has(&rows, "MOVE");
        assert_has(&rows, "next / previous ayah");
        assert_has(&rows, "next / previous page");
        assert_has(&rows, "/ filter keys  esc close");
        assert_has(&rows, "h turns the page forward because a mushaf advances to the left.");
        assert_has(&rows, ":set pages ltr");
        let (x, y) = find(&buf, "j  k").unwrap();
        assert_eq!(buf[(x, y)].fg, theme::ACCENT);
        let everything = ["READ & STUDY", "LISTEN", "COMMANDS", "page view ⇄ study view", "ayahs sharing this root", "jump back / forward", "ctrl-o/i", "check this terminal", "play / pause", "next / previous match"];
        if w >= 110 {
            // Three columns at 160, two at 110: the whole map, nothing cut.
            for landmark in everything {
                assert_has(&rows, landmark);
            }
            assert!(!has(&rows, "j/k scroll"));
            assert_has(&rows, "vim-style · the same keys mean the same thing on every screen");
            assert_has(&rows, "dimmed keys are not in this build yet");
            // Keys that are not built are dimmed, the others are not.
            let (sx, sy) = find(&buf, "ayahs sharing this root").unwrap();
            assert_eq!(buf[(sx, sy)].fg, theme::DIMMER);
            let (rx, ry) = find(&buf, "mark this ayah").unwrap();
            assert_eq!(buf[(rx, ry)].fg, theme::TEXT);
        } else {
            // 80x24: two columns that scroll.
            assert_has(&rows, "READ & STUDY");
            assert_has(&rows, "page view ⇄ study view");
            assert_has(&rows, "j/k scroll");
        }
        let three_columns = rows.iter().any(|r| r.contains("MOVE") && r.contains("READ & STUDY") && r.contains("LISTEN"));
        assert_eq!(three_columns, w >= 160, "{w}x{h}");
    }
}

#[test]
fn help_filters_and_scrolls() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, "?/page");
    let buf = render(&mut app, 160, 45);
    dump("help-filter", &buf);
    let r = rows(&buf);
    assert_has(&r, "? Keys  /page");
    assert_has(&r, "next / previous page");
    assert_has(&r, "cream ⇄ night page");
    assert!(!has(&r, "next / previous ayah"));
    assert!(!has(&r, "LISTEN"));
    keys(&mut app, "zzz");
    assert_has(&rows(&render(&mut app, 160, 45)), "no key matches \"pagezzz\"");

    // On a small terminal the map scrolls.
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, "?");
    let first = rows(&render(&mut app, 80, 24));
    assert!(!has(&first, "check this terminal"));
    keys(&mut app, "jjjjjjjjjjjjjjjjjjjj");
    let buf = render(&mut app, 80, 24);
    dump("help-scrolled", &buf);
    assert_has(&rows(&buf), "check this terminal");
}

// -- search -------------------------------------------------------------------

fn search_app(gfx: Box<dyn Graphics>) -> App {
    let mut app = reader_app(gfx);
    keys(&mut app, "/the");
    key(&mut app, KeyCode::Enter);
    keys(&mut app, "jj");
    app
}

#[test]
fn search_at_all_sizes() {
    for (w, h) in SIZES {
        let mut app = search_app(Box::new(HalfBlocks::new(None)));
        assert!(app.search.hits.len() >= 7);
        let buf = render(&mut app, w, h);
        dump("search", &buf);
        let rows = rows(&buf);
        let status = status_row(&rows);
        assert!(status.starts_with(" SEARCH  \"the\" · result 3 "), "{w}x{h}: {status:?}");
        assert!(status.ends_with(" gfx blocks ✓ "));
        assert_eq!(buf[(1, h - 1)].bg, theme::CHIP_SEARCH);
        let hints = hint_row(&rows);
        assert!(hints.starts_with(" j/k result  tab scope  n/N next/prev match  ↵ open  esc back"), "{hints:?}");
        assert!(rows[0].starts_with("  / the"), "{:?}", rows[0]);
        assert!(rows[0].contains(" translation   arabic "), "{:?}", rows[0]);
        // The active scope chip.
        let (cx, cy) = find(&buf, "translation").unwrap();
        assert_eq!(buf[(cx, cy)].bg, theme::ACCENT);
        // The selected result: 1:3, with the match highlighted.
        let (x, y) = find(&buf, "▌ 1:3").unwrap();
        assert_eq!(x, 0);
        assert_eq!(buf[(2, y)].fg, theme::ACCENT, "{w}x{h}");
        assert_eq!(buf[(2, y)].bg, theme::POP_BG, "{w}x{h}");
        assert_has(&rows, "The Beneficent, the Merciful,");
        // "The" is the match in the selected row: dark on accent.
        assert_styled(&buf, "The Beneficent", theme::BG, theme::ACCENT);
        assert_styled(&buf, " Beneficent, the Merciful,", theme::TEXT, theme::POP_BG);
        // Context above the selection.
        assert_has(&rows, "1:1");
        assert_has(&rows, "Al-Fātiḥah");
        if w >= 110 {
            assert_has(&rows, "PREVIEW · 1:3");
            assert_has(&rows, "SURAH");
            assert_has(&rows, "1 Al-Fātiḥah");
            assert_has(&rows, "↵ open on its mushaf page");
            assert_has(&rows, "m mark · y copy reference");
        } else {
            assert!(!has(&rows, "PREVIEW"));
        }
        // All seven results fit on the big screen; the others say there is more.
        assert_eq!(has(&rows, "↓ more results · sorted by mushaf order"), h < 45, "{w}x{h}");
        assert_eq!(has(&rows, "1:7"), h >= 45, "{w}x{h}");
    }
}

#[test]
fn search_editing_empty_and_arabic_scope() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, "/");
    let buf = render(&mut app, 110, 32);
    dump("search-empty", &buf);
    let r = rows(&buf);
    assert_has(&r, "type to search · tab switches scope");
    assert!(status_row(&r).starts_with(" SEARCH  \"\" "));
    // The block cursor follows the query.
    assert_eq!(buf[(4, 0)].bg, theme::BRIGHT);

    keys(&mut app, "qqqq");
    let r = rows(&render(&mut app, 110, 32));
    assert_has(&r, "no match for \"qqqq\" in the translation");

    // Arabic scope, text renderer: the match is highlighted in the Arabic.
    let mut app = reader_app(Box::new(NoGraphics::new(None)));
    keys(&mut app, "/");
    key(&mut app, KeyCode::Tab);
    for c in "الرحمن".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    assert_eq!(app.search.hits.len(), 2);
    key(&mut app, KeyCode::Enter);
    let buf = render(&mut app, 160, 45);
    dump("search-arabic-text", &buf);
    let r = rows(&buf);
    assert!(r[0].contains(" translation   arabic "));
    let (ax, ay) = find(&buf, "arabic").unwrap();
    assert_eq!(buf[(ax, ay)].bg, theme::ACCENT);
    assert_has(&r, "2 results");
    assert_styled(&buf, "ٱلرَّحْمَٰنِ", theme::BG, theme::ACCENT);

    // Arabic scope with pictures draws without trouble too.
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, "/lorem");
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Enter);
    let buf = render(&mut app, 160, 45);
    dump("search-arabic", &buf);
    assert!(status_row(&rows(&buf)).contains("arabic · "));
}

// -- other overlays ---------------------------------------------------------------

#[test]
fn marks_and_doctor_overlays() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, "ma");
    app.goto(AyahRef::new(2, 255)).unwrap();
    keys(&mut app, "mk'");
    for (w, h) in SIZES {
        let buf = render(&mut app, w, h);
        dump("marks", &buf);
        let r = rows(&buf);
        assert_has(&r, "' Marks");
        assert_has(&r, "1:5");
        assert_has(&r, "2:255");
        assert_has(&r, "Al-Baqarah");
        assert_has(&r, "↵ jump");
    }

    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    let env = crate::gfx::TermEnv { term: Some("xterm-kitty".into()), ..Default::default() };
    let (_, selection) = crate::gfx::select(None, &env, Some((10, 22)));
    app.doctor = crate::doctor::run(&crate::doctor::Facts {
        env: &env,
        size: Some((160, 45)),
        cell_px: Some((10, 22)),
        probe: Default::default(),
        page_fonts: None,
        audio: None,
        recite: None,
        stdout_is_tty: true,
        selection: &selection,
        store: &DemoStore::new(),
        demo: true,
        data_note: None,
        database: None,
        state_file: None,
    });
    keys(&mut app, ":doctor");
    key(&mut app, KeyCode::Enter);
    for (w, h) in SIZES {
        let buf = render(&mut app, w, h);
        dump("doctor", &buf);
        let r = rows(&buf);
        assert_has(&r, "qtty doctor");
        assert_has(&r, "kitty (TERM=xterm-kitty)");
        assert_has(&r, "10 × 22 px");
        assert_has(&r, "renderer → blocks");
        assert_has(&r, "press any key to go back to the reader");
    }
}

// -- robustness ---------------------------------------------------------------

/// Every screen and overlay, driven to an interesting state.
fn all_states(gfx: fn() -> Box<dyn Graphics>) -> Vec<(&'static str, App)> {
    let mut out: Vec<(&'static str, App)> = Vec::new();
    out.push(("reader", reader_app(gfx())));
    let mut a = app_with(gfx());
    a.goto(AyahRef::new(2, 255)).unwrap();
    keys(&mut a, "+++");
    out.push(("reader-zoom", a));
    out.push(("study", study_app(gfx())));
    out.push(("search", search_app(gfx())));
    let mut a = reader_app(gfx());
    keys(&mut a, "/");
    out.push(("search-empty", a));
    let mut a = reader_app(gfx());
    keys(&mut a, ":al");
    out.push(("palette", a));
    let mut a = reader_app(gfx());
    keys(&mut a, ":zzzz");
    out.push(("palette-none", a));
    let mut a = study_app(gfx());
    keys(&mut a, "?");
    out.push(("help", a));
    let mut a = reader_app(gfx());
    keys(&mut a, "?/zz");
    out.push(("help-filter", a));
    let mut a = reader_app(gfx());
    keys(&mut a, "mamb'");
    out.push(("marks", a));
    let mut a = search_app(gfx());
    keys(&mut a, ":doctor");
    key(&mut a, KeyCode::Enter);
    out.push(("doctor", a));
    let mut a = reader_app(gfx());
    keys(&mut a, "12g");
    out.push(("pending", a));
    out
}

#[test]
fn nothing_panics_at_tiny_or_odd_sizes() {
    let backends: [fn() -> Box<dyn Graphics>; 3] = [
        || Box::new(HalfBlocks::new(None)),
        || Box::new(NoGraphics::new(None)),
        || Box::new(Recorder::new((10, 20)).0),
    ];
    let sizes: Vec<(u16, u16)> = vec![
        (20, 5), (20, 6), (21, 7), (24, 8), (30, 5), (30, 10), (40, 12), (60, 8), (60, 20),
        (80, 10), (99, 29), (100, 30), (119, 30), (120, 30), (200, 12), (300, 100), (12, 40),
        (1, 1), (2, 2), (5, 3), (10, 4), (19, 4),
    ];
    for make in backends {
        for (name, mut app) in all_states(make) {
            for &(w, h) in &sizes {
                let buf = render(&mut app, w, h);
                if (w, h) == (20, 5) {
                    dump(&format!("tiny-{name}-{}", app.gfx().name()), &buf);
                }
                // Image requests never leave the screen and always match
                // their rectangle in pixels.
                let (cw, ch) = app.gfx().cell_px();
                for r in app.image_requests() {
                    assert_eq!(r.area.intersection(Rect::new(0, 0, w, h)), r.area, "{name} {w}x{h}");
                    assert_eq!(r.bitmap.width, r.area.width as u32 * cw as u32, "{name} {w}x{h} slot {}", r.slot);
                    assert_eq!(r.bitmap.height, r.area.height as u32 * ch as u32, "{name} {w}x{h} slot {}", r.slot);
                }
            }
        }
    }
}

#[test]
fn tiny_reader_still_has_a_status_bar() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    let buf = render(&mut app, 20, 5);
    let r = rows(&buf);
    assert!(status_row(&r).starts_with(" PAGE  1:5 / 7 "), "{:?}", status_row(&r));
    assert!(hint_row(&r).contains("? help"), "{:?}", hint_row(&r));
}

#[test]
fn every_page_and_every_ayah_of_a_surah_draws() {
    let mut app = app_with(Box::new(HalfBlocks::new(None)));
    for p in 1..=app.info.pages {
        app.goto_page(p).unwrap();
        let (w, h) = SIZES[(p % 3) as usize];
        let r = rows(&render(&mut app, w, h));
        assert!(!has(&r, "cannot draw"), "page {p}");
    }
    keys(&mut app, "v");
    app.goto(AyahRef::new(3, 1)).unwrap();
    for _ in 0..60 {
        keys(&mut app, "j");
        render(&mut app, 110, 32);
    }
}

// -- the image pipeline (overlay backends such as kitty) ----------------------------

fn recorder_app() -> (App, std::rc::Rc<std::cell::RefCell<Vec<Op>>>) {
    let (rec, ops) = Recorder::new((10, 20));
    (reader_app(Box::new(rec)), ops)
}

#[test]
fn overlay_backend_keeps_cells_blank_and_requests_the_page() {
    let (mut app, _) = recorder_app();
    let buf = render(&mut app, 160, 45);
    dump("reader-overlay", &buf);
    // Two stacked images: paper with the highlight, then the ink on top.
    let reqs = app.image_requests().to_vec();
    assert_eq!(reqs.iter().map(|r| r.slot).collect::<Vec<_>>(), vec![slots::PAGE, slots::PAGE_INK]);
    assert_eq!(reqs[0].area, reqs[1].area);
    assert_eq!((reqs[0].bitmap.width, reqs[0].bitmap.height), (reqs[1].bitmap.width, reqs[1].bitmap.height));
    assert!(reqs[0].z < reqs[1].z, "the ink must be on top");
    let page = &reqs[0];
    assert_eq!((page.bitmap.width, page.bitmap.height), (page.area.width as u32 * 10, page.area.height as u32 * 20));
    // Aspect ratio of the picture.
    let aspect = page.bitmap.width as f32 / page.bitmap.height as f32;
    assert!((aspect - PAGE_ASPECT).abs() < 0.02, "{aspect}");
    // The cells under the image are left blank for the terminal to draw on.
    for y in page.area.top()..page.area.bottom() {
        for x in page.area.left()..page.area.right() {
            assert_eq!(buf[(x, y)].symbol(), " ", "({x},{y})");
        }
    }
    assert_eq!(status_row(&rows(&buf)).trim_end().rsplit("  ").next().unwrap().trim(), "gfx kitty ✓");
}

#[test]
fn images_are_sent_only_when_they_change() {
    let (mut app, ops) = recorder_app();
    let mut out = Vec::new();
    let shows = |ops: &std::cell::RefCell<Vec<Op>>| ops.borrow().iter().filter(|o| matches!(o, Op::Show { .. })).count();
    let hides = |ops: &std::cell::RefCell<Vec<Op>>| ops.borrow().iter().filter(|o| matches!(o, Op::Hide { .. })).count();

    // First frame: the paper layer and the ink layer.
    render(&mut app, 160, 45);
    app.flush_images(&mut out).unwrap();
    assert_eq!((shows(&ops), hides(&ops)), (2, 0));

    // Same frame again: nothing to send.
    render(&mut app, 160, 45);
    app.flush_images(&mut out).unwrap();
    assert_eq!(shows(&ops), 2);

    // A key that does not change the picture (a message): still nothing.
    keys(&mut app, "y");
    render(&mut app, 160, 45);
    app.flush_images(&mut out).unwrap();
    assert_eq!(shows(&ops), 2);

    // The highlight moves: only the paper layer is replaced; the ink, which
    // is the expensive one, stays where it is.
    keys(&mut app, "j");
    render(&mut app, 160, 45);
    app.flush_images(&mut out).unwrap();
    assert_eq!((shows(&ops), hides(&ops)), (3, 0));
    assert!(matches!(ops.borrow().last(), Some(Op::Show { slot: slots::PAGE, .. })));

    // Back to an image seen before: re-sent (the terminal holds one per
    // slot) but not re-rendered.
    let misses = app.cache.misses;
    keys(&mut app, "k");
    render(&mut app, 160, 45);
    app.flush_images(&mut out).unwrap();
    assert_eq!(shows(&ops), 4);
    assert_eq!(app.cache.misses, misses, "served from the render cache");

    // A popup over the page withdraws both layers; closing it brings them back.
    keys(&mut app, ":");
    render(&mut app, 160, 45);
    app.flush_images(&mut out).unwrap();
    assert_eq!((shows(&ops), hides(&ops)), (4, 2));
    key(&mut app, KeyCode::Esc);
    render(&mut app, 160, 45);
    app.flush_images(&mut out).unwrap();
    assert_eq!((shows(&ops), hides(&ops)), (6, 2));

    // After a resize the screen was cleared, so everything is sent again.
    app.handle(&Event::Resize(160, 45));
    render(&mut app, 160, 45);
    app.flush_images(&mut out).unwrap();
    assert_eq!(shows(&ops), 8);

    // Leaving: every image is removed.
    app.hide_images(&mut out).unwrap();
    assert_eq!(hides(&ops), 4);
}

#[test]
fn study_and_search_use_their_own_slots() {
    let (mut app, ops) = recorder_app();
    let mut out = Vec::new();
    render(&mut app, 160, 45);
    app.flush_images(&mut out).unwrap();
    keys(&mut app, "v");
    let buf = render(&mut app, 160, 45);
    dump("study-overlay", &buf);
    app.flush_images(&mut out).unwrap();
    let slots_now: Vec<u32> = app.image_requests().iter().map(|r| r.slot).collect();
    assert!(slots_now.contains(&slots::STUDY_ROW), "{slots_now:?}");
    assert!(slots_now.contains(&slots::WORD_CARD), "{slots_now:?}");
    assert!(slots_now.contains(&(slots::WORD_CARD + 3)), "{slots_now:?}");
    assert!(slots_now.contains(&slots::WORD_BIG), "{slots_now:?}");
    assert!(!slots_now.contains(&slots::PAGE));
    // The page image was taken down when the screen changed.
    assert!(ops.borrow().contains(&Op::Hide { slot: slots::PAGE }));
    // No two requests overlap.
    let reqs = app.image_requests();
    for (i, a) in reqs.iter().enumerate() {
        for b in &reqs[i + 1..] {
            assert!(!a.area.intersects(b.area), "slots {} and {} overlap", a.slot, b.slot);
        }
    }

    keys(&mut app, "/the");
    key(&mut app, KeyCode::Enter);
    let buf = render(&mut app, 160, 45);
    dump("search-overlay", &buf);
    let slots_now: Vec<u32> = app.image_requests().iter().map(|r| r.slot).collect();
    assert!(slots_now.contains(&slots::SEARCH_ROW), "{slots_now:?}");
    assert!(slots_now.contains(&slots::PREVIEW), "{slots_now:?}");
    assert!(slots_now.iter().all(|s| *s >= slots::SEARCH_ROW), "{slots_now:?}");
}

#[test]
fn drawing_twice_renders_once() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    render(&mut app, 160, 45);
    let misses = app.cache.misses;
    assert!(misses >= 1);
    render(&mut app, 160, 45);
    render(&mut app, 160, 45);
    assert_eq!(app.cache.misses, misses);
    // A different size is a different picture.
    render(&mut app, 110, 32);
    assert!(app.cache.misses > misses);
    // So is a different theme.
    let misses = app.cache.misses;
    keys(&mut app, "c");
    render(&mut app, 110, 32);
    assert!(app.cache.misses > misses);
}

#[test]
fn demo_app_helper_draws() {
    let mut app = demo_app();
    let r = rows(&render(&mut app, 160, 45));
    assert!(status_row(&r).starts_with(" PAGE  1 Al-Fātiḥah · 1:1 / 7 "));
}

// -- compare ------------------------------------------------------------------

fn compare_app(gfx: Box<dyn Graphics>) -> App {
    let mut app = reader_app(gfx);
    keys(&mut app, "T");
    app
}

#[test]
fn compare_at_all_sizes() {
    for (w, h) in SIZES {
        let mut app = compare_app(Box::new(HalfBlocks::new(None)));
        let buf = render(&mut app, w, h);
        dump("compare", &buf);
        let r = rows(&buf);
        assert_has(&r, "Translations");
        assert_has(&r, "2 shown · 2 installed");
        // Both demo translations, with their text for 1:5.
        assert_has(&r, "Demo A");
        assert_has(&r, "Thee do we serve and Thee do we beseech");
        assert_has(&r, "Demo B");
        assert_has(&r, "Demo B, a second wording for 1:5.");
        assert_has(&r, "primary");
        assert!(status_row(&r).starts_with(" STUDY "), "{:?}", status_row(&r));
        assert!(status_row(&r).contains("1:5 / 7 · compare"));
        assert!(hint_row(&r).contains("translation"));
        if w >= 100 {
            assert_has(&r, "SOURCES");
            assert_has(&r, "[x] Demo A");
            assert_has(&r, "PRIMARY");
            assert_has(&r, "add another…");
        }
    }
}

#[test]
fn compare_shows_hidden_rows_dimmed_and_follows_the_ayah() {
    let mut app = compare_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, "jx");
    let buf = render(&mut app, 160, 45);
    dump("compare-hidden", &buf);
    let r = rows(&buf);
    assert_has(&r, "1 shown · 2 installed");
    assert_has(&r, "hidden · x shows it");
    assert_has(&r, "[ ] Demo B");
    assert!(!has(&r, "Demo B, a second wording"));
    // The other ayah's text after J.
    keys(&mut app, "xJ");
    let r = rows(&render(&mut app, 160, 45));
    assert_has(&r, "Demo B, a second wording for 1:6.");
    assert!(status_row(&r).contains("1:6 / 7"));
}

#[test]
fn compare_requests_the_ayah_image_from_an_overlay_backend() {
    let (rec, _) = Recorder::new((10, 20));
    let mut app = compare_app(Box::new(rec));
    render(&mut app, 160, 45);
    let reqs = app.image_requests().to_vec();
    assert_eq!(reqs.iter().map(|r| r.slot).collect::<Vec<_>>(), vec![slots::COMPARE_AYAH]);
    assert_eq!(
        (reqs[0].bitmap.width, reqs[0].bitmap.height),
        (reqs[0].area.width as u32 * 10, reqs[0].area.height as u32 * 20)
    );
}

#[test]
fn catalogue_popup_in_every_state() {
    use crate::translations::CatalogueItem;
    let item = |id, name: &str, language: &str| CatalogueItem {
        resource_id: id,
        name: name.into(),
        author: format!("{name} (author)"),
        language: language.into(),
    };
    for (w, h) in SIZES {
        let mut app = compare_app(Box::new(HalfBlocks::new(None)));
        keys(&mut app, "a");
        let r = rows(&render(&mut app, w, h));
        assert_has(&r, "add a translation");
        assert_has(&r, "Fetching the list of translations…");

        app.catalogue_loaded(Ok(vec![
            item(20, "Saheeh International", "english"),
            item(32, "Abubakar Gumi", "hausa"),
            item(125, "Mikael Aykyuni", "yoruba"),
        ]));
        let buf = render(&mut app, w, h);
        dump("catalogue", &buf);
        let r = rows(&buf);
        assert_has(&r, "3 of 3");
        assert_has(&r, "Saheeh International");
        assert_has(&r, "hausa");
        assert_has(&r, "each translation has its own terms.");

        keys(&mut app, "yor");
        let r = rows(&render(&mut app, w, h));
        assert_has(&r, "1 of 3");
        assert_has(&r, "Mikael Aykyuni");
        assert!(!has(&r, "Saheeh International"));

        keys(&mut app, "zzz");
        let r = rows(&render(&mut app, w, h));
        assert_has(&r, "Nothing matches.");
    }
    let mut app = compare_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, "a");
    app.catalogue_loaded(Err(anyhow::anyhow!("the network is unreachable")));
    let r = rows(&render(&mut app, 160, 45));
    assert_has(&r, "Could not fetch the list: the network is unreachable");
}

#[test]
fn reader_credits_the_translation() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    let r = rows(&render(&mut app, 160, 45));
    assert_has(&r, "— Demo A");
}

#[test]
fn compare_and_catalogue_survive_tiny_windows() {
    for (w, h) in [(1, 1), (20, 5), (34, 8), (60, 12), (99, 20)] {
        let mut app = compare_app(Box::new(HalfBlocks::new(None)));
        render(&mut app, w, h);
        keys(&mut app, "a");
        render(&mut app, w, h);
        app.catalogue_loaded(Ok(Vec::new()));
        render(&mut app, w, h);
    }
}

// -- listening ----------------------------------------------------------------

use crate::listen::Segment;

fn playing_app(gfx: Box<dyn Graphics>) -> App {
    let mut app = reader_app(gfx);
    keys(&mut app, " ");
    app.take_effects();
    let seg = |word, start_ms, end_ms| Segment { word, last: word, start_ms, end_ms };
    app.audio_started(
        AyahRef::new(1, 5),
        vec![seg(1, 30, 970), seg(2, 980, 1710), seg(3, 1720, 2870), seg(4, 2880, 6290)],
        Some(6),
        "test".into(),
    );
    app
}

#[test]
fn the_status_bar_shows_what_is_playing() {
    for (w, h) in SIZES {
        let mut app = playing_app(Box::new(HalfBlocks::new(None)));
        app.audio_tick(3000);
        let buf = render(&mut app, w, h);
        dump("listening", &buf);
        let r = rows(&buf);
        let status = status_row(&r);
        assert!(status.starts_with(" LISTEN "), "{status:?}");
        assert!(status.contains("▶ 1:5 · 0:03 / 0:06"), "{status:?}");
        assert_eq!(buf[(1, h - 1)].bg, theme::CHIP_LISTEN);
    }
    // Paused, and in the study view too.
    let mut app = playing_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, " v");
    let r = rows(&render(&mut app, 160, 45));
    assert!(status_row(&r).contains("❚❚ 1:5"), "{:?}", status_row(&r));
}

#[test]
fn the_recited_word_is_marked_on_the_page() {
    // Overlay backend: only the bottom layer changes as the voice moves on.
    let (rec, ops) = Recorder::new((10, 20));
    let mut app = playing_app(Box::new(rec));
    let mut out = Vec::new();
    render(&mut app, 160, 45);
    app.flush_images(&mut out).unwrap();
    let base = |app: &App| app.image_requests().iter().find(|r| r.slot == slots::PAGE).unwrap().clone();
    let ink = |app: &App| app.image_requests().iter().find(|r| r.slot == slots::PAGE_INK).unwrap().key;
    let (before, ink_before) = (base(&app), ink(&app));

    app.audio_tick(1000);
    render(&mut app, 160, 45);
    let second = base(&app);
    assert_ne!(second.key, before.key, "a new word gives the bottom layer new pixels");
    assert_ne!(second.bitmap.data, before.bitmap.data);
    assert_eq!(ink(&app), ink_before, "the ink layer is untouched");
    let sent = ops.borrow().len();
    app.flush_images(&mut out).unwrap();
    assert_eq!(ops.borrow().len(), sent + 1, "exactly one image is re-sent per word");
    assert!(matches!(ops.borrow().last(), Some(Op::Show { slot: slots::PAGE, .. })));

    // Same word again: nothing to send.
    app.audio_tick(1200);
    render(&mut app, 160, 45);
    app.flush_images(&mut out).unwrap();
    assert_eq!(ops.borrow().len(), sent + 1);

    app.audio_tick(3000);
    render(&mut app, 160, 45);
    assert_ne!(base(&app).key, second.key);

    // Stopped: the mark goes and the plain page is back.
    keys(&mut app, " j");
    keys(&mut app, "k");
    render(&mut app, 160, 45);
    assert_eq!(base(&app).key, before.key);
}

#[test]
fn reciters_popup_in_every_state() {
    use crate::listen::Reciter;
    for (w, h) in SIZES {
        let mut app = reader_app(Box::new(HalfBlocks::new(None)));
        keys(&mut app, ":reciter");
        key(&mut app, KeyCode::Enter);
        let r = rows(&render(&mut app, w, h));
        assert_has(&r, "Fetching the list of reciters…");
        app.reciters_loaded(Ok(vec![
            Reciter { id: 2, name: "AbdulBaset AbdulSamad".into(), style: Some("Murattal".into()) },
            Reciter { id: 7, name: "Mishari Rashid al-`Afasy".into(), style: None },
        ]));
        let buf = render(&mut app, w, h);
        dump("reciters", &buf);
        let r = rows(&buf);
        assert_has(&r, "AbdulBaset AbdulSamad · Murattal");
        assert_has(&r, "Mishari Rashid al-`Afasy");
        assert_has(&r, "in use");
    }
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, ":reciter");
    key(&mut app, KeyCode::Enter);
    app.reciters_loaded(Err(anyhow::anyhow!("offline")));
    assert_has(&rows(&render(&mut app, 160, 45)), "Could not fetch the list: offline");
    for (w, h) in [(1, 1), (20, 5), (30, 9)] {
        render(&mut app, w, h);
    }
}

// -- reciting -----------------------------------------------------------------

use crate::recite::{Event as Heard, Place, Verdict};

fn reciting_app(gfx: Box<dyn Graphics>) -> App {
    let mut app = reader_app(gfx);
    keys(&mut app, "r");
    app.take_effects();
    app.recite_started("test mic".into());
    app.recite_event(Heard::Ready { model: "m".into() });
    app
}

#[test]
fn the_status_bar_and_panel_show_the_recitation() {
    for (w, h) in SIZES {
        let mut app = reciting_app(Box::new(HalfBlocks::new(None)));
        let buf = render(&mut app, w, h);
        let r = rows(&buf);
        let status = status_row(&r);
        assert!(status.starts_with(" RECITE "), "{status:?}");
        assert_eq!(buf[(1, h - 1)].bg, theme::CHIP_RECITE);

        app.recite_event(Heard::Position { place: Place::Locked, at: AyahRef::new(1, 6), word: 2 });
        app.recite_event(Heard::Check {
            id: "a".into(),
            verdict: Verdict::Confirmed,
            class: "skipped_passage".into(),
            at: AyahRef::new(1, 5),
            word: 1,
        });
        app.recite_event(Heard::Check {
            id: "b".into(),
            verdict: Verdict::Suspected,
            class: "wrong_word".into(),
            at: AyahRef::new(1, 6),
            word: 1,
        });
        let buf = render(&mut app, w, h);
        dump("reciting", &buf);
        let r = rows(&buf);
        assert!(status_row(&r).contains("● following 1:6"), "{:?}", status_row(&r));
    }
    let mut app = reciting_app(Box::new(HalfBlocks::new(None)));
    app.recite_event(Heard::Position { place: Place::Locked, at: AyahRef::new(1, 6), word: 2 });
    app.recite_event(Heard::Check {
        id: "a".into(),
        verdict: Verdict::Confirmed,
        class: "skipped_passage".into(),
        at: AyahRef::new(1, 5),
        word: 1,
    });
    app.recite_event(Heard::Check {
        id: "b".into(),
        verdict: Verdict::Suspected,
        class: "wrong_word".into(),
        at: AyahRef::new(1, 6),
        word: 1,
    });
    let buf = render(&mut app, 160, 45);
    let r = rows(&buf);
    assert!(status_row(&r).contains("● following 1:6 · word 2 · 1 mistake"), "{:?}", status_row(&r));
    for landmark in ["YOUR RECITATION", "following you", "1:5:1  skipped", "1:6:1  wrong word ?", "BOOKMARKS"] {
        assert_has(&r, landmark);
    }
    assert_styled(&buf, "1:5:1  skipped", theme::ERROR, theme::BG);

    // Stopped: the list stays, with how to listen again.
    keys(&mut app, "r");
    app.recite_event(Heard::End { mistakes: 1 });
    let r = rows(&render(&mut app, 160, 45));
    assert!(status_row(&r).starts_with(" PAGE "));
    assert_has(&r, "stopped listening: 1 mistake heard");
    assert_has(&r, "1:5:1  skipped");
    assert_has(&r, "r listens again");
}

#[test]
fn mistakes_are_marked_on_the_page() {
    let (rec, _ops) = Recorder::new((10, 20));
    let mut app = reciting_app(Box::new(rec));
    render(&mut app, 160, 45);
    let base = |app: &App| app.image_requests().iter().find(|r| r.slot == slots::PAGE).unwrap().clone();
    let ink = |app: &App| app.image_requests().iter().find(|r| r.slot == slots::PAGE_INK).unwrap().key;
    let (plain, ink_before) = (base(&app), ink(&app));

    // A suspected mistake in another ayah of the page tints the bottom layer.
    app.recite_event(Heard::Check {
        id: "a".into(),
        verdict: Verdict::Suspected,
        class: "wrong_word".into(),
        at: AyahRef::new(1, 6),
        word: 1,
    });
    render(&mut app, 160, 45);
    let suspected = base(&app);
    assert_ne!(suspected.key, plain.key);
    assert_ne!(suspected.bitmap.data, plain.bitmap.data);
    assert_eq!(ink(&app), ink_before, "the ink layer is untouched");

    // Confirmed: a stronger mark, so different pixels again.
    app.recite_event(Heard::Check {
        id: "a".into(),
        verdict: Verdict::Confirmed,
        class: "wrong_word".into(),
        at: AyahRef::new(1, 6),
        word: 1,
    });
    render(&mut app, 160, 45);
    let confirmed = base(&app);
    assert_ne!(confirmed.key, suspected.key);
    assert_ne!(confirmed.bitmap.data, suspected.bitmap.data);

    // Withdrawn: the plain page is back.
    app.recite_event(Heard::Check {
        id: "a".into(),
        verdict: Verdict::Resolved,
        class: "wrong_word".into(),
        at: AyahRef::new(1, 6),
        word: 1,
    });
    render(&mut app, 160, 45);
    assert_eq!(base(&app).key, plain.key);
}

// -- tafsir ---------------------------------------------------------------------

use crate::app::TafsirStatus;
use crate::tafsir::{Block, Entry, Source};

fn tafsir_entry() -> Entry {
    let mut blocks = vec![
        Block::Heading("The first heading".into()),
        Block::Text("An opening paragraph that says what the ayah is about, long enough to wrap on a narrow screen.".into()),
        Block::Arabic("بِسْمِ اللَّهِ الرَّحْمَٰنِ الرَّحِيمِ".into()),
        Block::Text("(In the Name of Allah) is how it begins.".into()),
        Block::Heading("A later heading".into()),
    ];
    blocks.extend((0..60).map(|i| Block::Text(format!("Numbered paragraph {i}."))));
    blocks.push(Block::Text("The very last paragraph.".into()));
    Entry { covers: vec![AyahRef::new(1, 5), AyahRef::new(1, 6)], blocks }
}

fn tafsir_app(gfx: Box<dyn Graphics>) -> App {
    let mut app = reader_app(gfx);
    keys(&mut app, "t");
    app.take_effects();
    app
}

#[test]
fn tafsir_says_what_it_is_waiting_for_or_missing() {
    for (w, h) in SIZES {
        let mut app = tafsir_app(Box::new(HalfBlocks::new(None)));
        let buf = render(&mut app, w, h);
        dump("tafsir-loading", &buf);
        let r = rows(&buf);
        assert!(status_row(&r).starts_with(" TAFSIR "), "{:?}", status_row(&r));
        assert_eq!(buf[(1, h - 1)].bg, theme::CHIP_TAFSIR);
        assert_has(&r, "Ibn Kathir (Abridged)");
        assert_has(&r, "Fetching Ibn Kathir (Abridged) for 1:5…");

        app.tafsir_loaded(169, AyahRef::new(1, 5), Err(anyhow::anyhow!("no route to host")));
        let r = rows(&render(&mut app, w, h));
        assert_has(&r, "no route to host");
        assert_has(&r, "R tries again");

        keys(&mut app, "R");
        app.take_effects();
        app.tafsir_loaded(169, AyahRef::new(1, 5), Ok(Entry { covers: vec![AyahRef::new(1, 5)], blocks: vec![] }));
        let r = rows(&render(&mut app, w, h));
        assert_has(&r, "Ibn Kathir (Abridged) has nothing for 1:5.");
    }
}

#[test]
fn tafsir_text_scrolls_from_top_to_end() {
    for (w, h) in SIZES {
        let mut app = tafsir_app(Box::new(HalfBlocks::new(None)));
        app.tafsir_loaded(169, AyahRef::new(1, 5), Ok(tafsir_entry()));
        let buf = render(&mut app, w, h);
        dump("tafsir", &buf);
        let r = rows(&buf);
        assert_has(&r, "The first heading");
        assert_styled(&buf, "The first heading", theme::ACCENT, theme::BG);
        assert_has(&r, "An opening paragraph");
        assert!(!has(&r, "The very last paragraph."));
        // The narrow status bar has no room for the place in the text.
        let wide = w >= 110;
        assert!(!wide || status_row(&r).contains("Ibn Kathir (Abridged) · top"), "{:?}", status_row(&r));
        assert!(app.tafsir.max_scroll > 0 && app.tafsir.view_rows > 0);
        if wide {
            // The side panel: which ayahs the text covers, and the meaning.
            assert_has(&r, "1:5–6 together");
            assert_has(&r, "TRANSLATION");
        }

        keys(&mut app, "f");
        let r = rows(&render(&mut app, w, h));
        assert!(!has(&r, "The first heading"), "a page down moves past the start");
        assert!(!wide || status_row(&r).contains('%'), "{:?}", status_row(&r));

        keys(&mut app, "G");
        let buf = render(&mut app, w, h);
        let r = rows(&buf);
        assert_has(&r, "The very last paragraph.");
        assert!(!wide || status_row(&r).contains("· end"), "{:?}", status_row(&r));
        // The last line sits on the last row of the text area: no overscroll.
        let (_, y) = find(&buf, "The very last paragraph.").unwrap();
        let body_bottom = h - 1 - u16::from(h >= 4) - u16::from(h >= 8);
        assert_eq!(y, body_bottom - 1);

        // Drawing clamps a scroll left over from a taller text.
        app.tafsir.scroll = u16::MAX;
        render(&mut app, w, h);
        assert_eq!(app.tafsir.scroll, app.tafsir.max_scroll);
    }
}

#[test]
fn arabic_paragraphs_are_pictures_that_move_with_the_text() {
    let (rec, _ops) = Recorder::new((10, 20));
    let mut app = tafsir_app(Box::new(rec));
    app.tafsir_loaded(169, AyahRef::new(1, 5), Ok(tafsir_entry()));
    let buf = render(&mut app, 160, 45);
    let block = |app: &App| app.image_requests().iter().find(|r| r.slot == slots::TAFSIR_BLOCK + 2).cloned();
    let first = block(&app).expect("the Arabic paragraph is an image");
    assert!(app.image_requests().iter().any(|r| r.slot == slots::TAFSIR_AYAH), "so is the ayah");
    // As wide as the text column, a whole number of rows tall.
    assert_eq!(first.bitmap.width, first.area.width as u32 * 10);
    assert_eq!(first.bitmap.height, first.area.height as u32 * 20);
    // Its rows are left blank for the picture, between the paragraphs.
    let r = rows(&buf);
    let (_, above) = find(&buf, "An opening paragraph").unwrap();
    let (_, below) = find(&buf, "(In the Name of Allah)").unwrap();
    assert!(above < first.area.y && first.area.bottom() <= below, "{above} {:?} {below}", first.area);
    assert!(r[first.area.y as usize].trim_matches(|c: char| c == ' ' || c == '│').chars().all(|c| !c.is_alphabetic() || c == 'T'), "{}", r[first.area.y as usize]);

    // One row down: the same pixels, one row higher.
    keys(&mut app, "j");
    render(&mut app, 160, 45);
    let moved = block(&app).unwrap();
    assert_eq!((moved.key, moved.area.y, moved.area.height), (first.key, first.area.y - 1, first.area.height));

    // Scrolled until it is cut by the top edge: fewer rows, other pixels.
    let cut_at = first.area.y - app.image_requests().iter().find(|r| r.slot == slots::TAFSIR_AYAH).unwrap().area.bottom();
    for _ in 0..cut_at {
        keys(&mut app, "j");
    }
    render(&mut app, 160, 45);
    if let Some(cut) = block(&app) {
        assert!(cut.area.height < first.area.height);
        assert_ne!(cut.key, first.key);
        assert_eq!(cut.bitmap.height, cut.area.height as u32 * 20);
    }
    // Far below, it is gone.
    keys(&mut app, "G");
    render(&mut app, 160, 45);
    assert!(block(&app).is_none());
}

#[test]
fn text_mode_leaves_arabic_paragraphs_to_the_terminal() {
    let mut app = tafsir_app(Box::new(NoGraphics::new(None)));
    app.tafsir_loaded(169, AyahRef::new(1, 5), Ok(tafsir_entry()));
    let buf = render(&mut app, 110, 32);
    let r = rows(&buf);
    assert!(app.image_requests().is_empty());
    assert_has(&r, "الرَّحِيمِ");
    assert_has(&r, "(In the Name of Allah)");
}

#[test]
fn the_tafsir_chooser_lists_languages() {
    let mut app = tafsir_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, "s");
    let r = rows(&render(&mut app, 110, 32));
    assert_has(&r, "Fetching the list of tafsirs…");
    let source = |id, name: &str, language: &str| Source {
        resource_id: id,
        name: name.into(),
        author: String::new(),
        language: language.into(),
    };
    app.tafsir_sources_loaded(Ok(vec![
        source(16, "Tafsir Muyassar", "arabic"),
        source(169, "Ibn Kathir (Abridged)", "english"),
    ]));
    let buf = render(&mut app, 110, 32);
    let r = rows(&buf);
    for landmark in ["Tafsir", "Tafsir Muyassar", "arabic", "Ibn Kathir (Abridged)", "in use", "↵ choose"] {
        assert_has(&r, landmark);
    }
    // Too small for the list: one line says so.
    let r = rows(&render(&mut app, 20, 5));
    assert!(r.iter().any(|l| l.contains("tafsirs: the window")), "{r:?}");
    // The reciters popup still reads as before.
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, ":reciter");
    key(&mut app, KeyCode::Enter);
    let r = rows(&render(&mut app, 110, 32));
    assert_has(&r, "Fetching the list of reciters…");
    assert_eq!(app.tafsir.status, TafsirStatus::Loading);
}
