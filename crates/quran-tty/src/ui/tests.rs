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
    assert_has(&r, "35 matches");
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
    let mut a = reader_app(gfx());
    keys(&mut a, "~");
    out.push(("home", a));
    let mut a = reader_app(gfx());
    keys(&mut a, "~/zzzz");
    out.push(("home-none", a));
    let mut a = reader_app(gfx());
    keys(&mut a, "J");
    out.push(("journey", a));
    let mut a = reader_app(gfx());
    keys(&mut a, "Z");
    out.push(("spread", a));
    let mut a = reader_app(gfx());
    keys(&mut a, "H ");
    out.push(("hifz", a));
    let mut a = reader_app(gfx());
    keys(&mut a, "zH");
    out.push(("hifz-page-only", a));
    let mut a = reader_app(gfx());
    keys(&mut a, "w");
    out.push(("lens", a));
    let mut a = reader_app(gfx());
    keys(&mut a, "[j]");
    out.push(("loop", a));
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

// -- sixel --------------------------------------------------------------------

fn sixel_app() -> App {
    reader_app(Box::new(crate::gfx::sixel::Sixel::new(Some((10, 20)))))
}

fn draw_buf(app: &mut App, w: u16, h: u16) -> Buffer {
    let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
    draw(app, buf.area, &mut buf);
    buf
}

#[test]
fn sixel_gets_one_opaque_page_and_its_cells_are_left_alone() {
    let mut app = sixel_app();
    let buf = draw_buf(&mut app, 160, 45);
    // One picture: sixel cannot stack the paper and the ink.
    let reqs = app.image_requests().to_vec();
    assert_eq!(reqs.iter().map(|r| r.slot).collect::<Vec<_>>(), vec![slots::PAGE]);
    let page = &reqs[0];
    assert!(page.bitmap.data.chunks_exact(4).all(|p| p[3] == 255), "the page must be opaque");
    // The frame does not write where the picture is, and writes all around it.
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            assert_eq!(buf[(x, y)].skip, page.area.contains((x, y).into()), "({x},{y})");
        }
    }
    let mut out = Vec::new();
    app.flush_images(&mut out).unwrap();
    let text = String::from_utf8_lossy(&out);
    let at = format!("\x1b[{};{}H\x1bP0;1;0q\"1;1;{};{}", page.area.y + 1, page.area.x + 1, page.area.width * 10, page.area.height * 20);
    assert!(text.starts_with(&at), "{:?}", &text[..60.min(text.len())]);
    assert_eq!(status_row(&rows(&buf)).trim_end().rsplit("  ").next().unwrap().trim(), "gfx sixel ✓");
}

#[test]
fn a_sixel_picture_is_removed_by_repainting_its_cells() {
    let mut app = sixel_app();
    let mut terminal = Terminal::new(TestBackend::new(160, 45)).unwrap();
    let mut out = Vec::new();
    terminal.draw(|f| app.draw(f)).unwrap();
    app.flush_images(&mut out).unwrap();
    let page = app.image_requests()[0].area;
    let mid = (page.x + page.width / 2, page.y + page.height / 2);
    // The frame never wrote there: the picture is.
    assert_eq!(terminal.backend().buffer()[mid].bg, Color::Reset);

    // A popup withdraws the picture. Nothing is sent to remove it: the
    // frame writes its cells, which is what erases a sixel picture.
    keys(&mut app, ":");
    terminal.draw(|f| app.draw(f)).unwrap();
    let mut out = Vec::new();
    app.flush_images(&mut out).unwrap();
    assert!(out.is_empty(), "{}", String::from_utf8_lossy(&out));
    for y in page.top()..page.bottom() {
        for x in page.left()..page.right() {
            assert_ne!(terminal.backend().buffer()[(x, y)].bg, Color::Reset, "({x},{y}) still shows the picture");
        }
    }

    // Closed again: the picture comes back.
    key(&mut app, KeyCode::Esc);
    terminal.draw(|f| app.draw(f)).unwrap();
    let mut out = Vec::new();
    app.flush_images(&mut out).unwrap();
    assert!(String::from_utf8_lossy(&out).contains("\x1bP0;1;0q"));
}

#[test]
fn sixel_draws_every_screen_without_panicking() {
    for (name, mut app) in all_states(|| Box::new(crate::gfx::sixel::Sixel::new(Some((10, 20))))) {
        for (w, h) in SIZES {
            let buf = draw_buf(&mut app, w, h);
            // Images never overlap, so no cell is claimed twice, and none is
            // under a popup.
            let reqs = app.image_requests().to_vec();
            for (i, a) in reqs.iter().enumerate() {
                for b in &reqs[i + 1..] {
                    assert!(!a.area.intersects(b.area), "{name} at {w}x{h}: {a:?} overlaps {b:?}");
                }
            }
            if let Some(popup) = app.popup {
                assert!(reqs.iter().all(|r| !r.area.intersects(popup)), "{name}");
                assert!(!buf[(popup.x, popup.y)].skip, "{name}");
            }
            let mut out = Vec::new();
            app.flush_images(&mut out).unwrap();
        }
    }
}

// -- mouse --------------------------------------------------------------------

fn click(app: &mut App, x: u16, y: u16) {
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    app.handle(&Event::Mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x, row: y, modifiers: KeyModifiers::NONE }));
}

fn wheel(app: &mut App, down: bool) {
    use ratatui::crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
    let kind = if down { MouseEventKind::ScrollDown } else { MouseEventKind::ScrollUp };
    app.handle(&Event::Mouse(MouseEvent { kind, column: 0, row: 0, modifiers: KeyModifiers::NONE }));
}

#[test]
fn clicking_a_hint_presses_its_key() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    let buf = render(&mut app, 160, 45);
    let hint_y = buf.area.height - 2;
    let (x, y) = find_all(&buf, "help").into_iter().find(|&(_, y)| y == hint_y).expect("a help hint");
    click(&mut app, x, y);
    assert!(matches!(app.overlay, Overlay::Help(_)));

    // A pair such as j/k: each key where it is written.
    let mut app = study_app(Box::new(HalfBlocks::new(None)));
    let before = app.cur;
    let buf = render(&mut app, 160, 45);
    let (x, y) = find_all(&buf, "j/k").into_iter().find(|&(_, y)| y == hint_y).expect("a j/k hint");
    click(&mut app, x, y);
    assert_eq!(app.cur, AyahRef::new(before.surah, before.ayah + 1));
    render(&mut app, 160, 45);
    click(&mut app, x + 2, y);
    assert_eq!(app.cur, before);
}

#[test]
fn a_click_beside_a_popup_closes_it_and_nothing_behind_it_is_clickable() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, ":");
    render(&mut app, 160, 45);
    let popup = app.popup.expect("the palette is a popup");
    // Inside: nothing happens (the surah list and the page are behind it).
    click(&mut app, popup.x + 1, popup.y + 1);
    assert!(matches!(app.overlay, Overlay::Palette(_)));
    // Outside: closed.
    click(&mut app, 0, 0);
    assert!(matches!(app.overlay, Overlay::None));
}

#[test]
fn the_wheel_moves_by_ayah() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    wheel(&mut app, true);
    assert_eq!(app.cur, AyahRef::new(1, 6));
    wheel(&mut app, false);
    wheel(&mut app, false);
    assert_eq!(app.cur, AyahRef::new(1, 4));
}

#[test]
fn clicking_a_word_on_the_page_selects_its_ayah() {
    for gfx in [
        Box::new(HalfBlocks::new(None)) as Box<dyn Graphics>,
        Box::new(Recorder::new((10, 20)).0),
        Box::new(crate::gfx::sixel::Sixel::new(Some((10, 20)))),
    ] {
        let mut app = reader_app(gfx);
        render(&mut app, 160, 45);
        let page = app.page;
        let (area, img, top, cell) = app
            .hits
            .iter()
            .find_map(|(r, h)| match h {
                crate::app::Hit::Page { img, top, cell } => Some((*r, img.clone(), *top, *cell)),
                _ => None,
            })
            .expect("the page is clickable");
        // A word of another ayah, clicked in its middle.
        let word = img.words.iter().find(|w| w.at != app.cur && w.rect.w > 2 * cell.0 as u32).expect("another ayah");
        let x = area.x + ((word.rect.x + word.rect.w / 2) / cell.0 as u32) as u16;
        let y = area.y + ((word.rect.y + word.rect.h / 2 - top) / cell.1 as u32) as u16;
        click(&mut app, x, y);
        assert_eq!(app.cur, word.at, "{}", app.gfx().name());
        assert_eq!(app.page, page, "the page stays");
    }
}

#[test]
fn clicking_in_study_view_selects_ayahs_and_words() {
    let mut app = study_app(Box::new(HalfBlocks::new(None)));
    let at = app.cur;
    render(&mut app, 160, 45);
    let words: Vec<(Rect, usize)> =
        app.hits.iter().filter_map(|(r, h)| if let crate::app::Hit::Word(i) = h { Some((*r, *i)) } else { None }).collect();
    let &(card, n) = words.iter().find(|(_, i)| *i > 0).expect("word cards");
    click(&mut app, card.x + 1, card.y + 1);
    assert_eq!((app.cur, app.word), (at, n));
    // Another ayah's row.
    let (row, other) = app
        .hits
        .iter()
        .find_map(|(r, h)| match h {
            crate::app::Hit::Ayah(a) if *a != at => Some((*r, *a)),
            _ => None,
        })
        .expect("other rows");
    click(&mut app, row.x + 1, row.y);
    assert_eq!(app.cur, other);
}

#[test]
fn clicking_a_surah_goes_there_and_can_be_undone() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    let buf = render(&mut app, 160, 45);
    let name = &app.surahs[1].name_translit.clone();
    let (x, y) = find(&buf, name).expect("the surah list");
    click(&mut app, x, y);
    assert_eq!(app.cur, AyahRef::new(app.surahs[1].number, 1));
    // As a jump, ctrl-o comes back.
    crate::app::tests::ctrl(&mut app, 'o');
    assert_eq!(app.cur, AyahRef::new(1, 5));
}

#[test]
fn page_only_gives_the_page_the_whole_window() {
    let (mut app, _) = recorder_app();
    render(&mut app, 146, 41);
    let with_panels = app.image_requests()[0].area;
    keys(&mut app, "z");
    assert!(app.page_only);
    let buf = render(&mut app, 146, 41);
    let text = rows(&buf);
    assert!(!has(&text, "SURAHS") && !has(&text, "TRANSLITERATION"), "{}", text.join("\n"));
    let alone = app.image_requests()[0].area;
    assert!(alone.height > with_panels.height, "{alone:?} vs {with_panels:?}");
    assert!(hint_row(&text).contains("z brings the panels back"), "{:?}", hint_row(&text));
    app.message = None;
    let text = rows(&render(&mut app, 146, 41));
    assert!(hint_row(&text).contains("z panels"), "{:?}", hint_row(&text));
    // Zoomed, the page can now use the whole width.
    for _ in 0..6 {
        keys(&mut app, "+");
    }
    render(&mut app, 146, 41);
    let zoomed = app.image_requests()[0].area;
    assert!(zoomed.width > 100, "{zoomed:?}");
    // It is remembered, and z again brings the panels back.
    assert_eq!(app.saved().page_only, Some(true));
    keys(&mut app, "z");
    assert_has(&rows(&render(&mut app, 146, 41)), "SURAHS");
    // Also in a small window, where the reader is otherwise the line view.
    keys(&mut app, "z");
    let text = rows(&render(&mut app, 80, 24));
    assert!(!has(&text, "Thee do we serve"), "{}", text.join("\n"));
}

#[test]
fn sixel_is_sharpened_only_for_windows_terminal() {
    use crate::gfx::{select, GfxKind, TermEnv};
    let plain = TermEnv { term: Some("xterm-256color".into()), sixel_query: true, ..Default::default() };
    let wt = TermEnv { windows_terminal: true, ..plain.clone() };
    let mut out_plain = Vec::new();
    let mut out_wt = Vec::new();
    let bitmap = quran_tty_core::Bitmap { width: 20, height: 20, data: (0..400).flat_map(|i| if i % 7 < 3 { [30, 30, 30, 255] } else { [240, 230, 210, 255] }).collect() };
    for (env, out) in [(&plain, &mut out_plain), (&wt, &mut out_wt)] {
        let (mut g, sel) = select(None, env, Some((10, 20)));
        assert_eq!(sel.chosen, GfxKind::Sixel);
        g.show(out, 1, Rect::new(0, 0, 2, 1), 1, &bitmap, (0, 0, 0)).unwrap();
    }
    assert_ne!(out_plain, out_wt, "Windows Terminal gets a sharpened picture");
    // QURAN_TTY_SHARPEN=0 turns it off.
    let mut out_off = Vec::new();
    let (mut g, _) = select(None, &TermEnv { sharpen: Some(0.0), ..wt.clone() }, Some((10, 20)));
    g.show(&mut out_off, 1, Rect::new(0, 0, 2, 1), 1, &bitmap, (0, 0, 0)).unwrap();
    assert_eq!(out_off, out_plain);
}

#[test]
fn sharpening_is_set_inside_the_app_and_shows_at_once() {
    let wt = crate::gfx::TermEnv { windows_terminal: true, sixel_query: true, ..Default::default() };
    let (gfx, _) = crate::gfx::select(None, &wt, Some((10, 20)));
    let mut app = reader_app(gfx);
    let mut first = Vec::new();
    draw_buf(&mut app, 160, 45);
    app.flush_images(&mut first).unwrap();
    assert_eq!(app.gfx().sharpness(), Some(crate::gfx::sixel::SHARPEN_WINDOWS_TERMINAL));

    let command = |app: &mut App, c: &str| {
        keys(app, ":");
        keys(app, c);
        key(app, KeyCode::Enter);
    };
    command(&mut app, "set sharpen 1.5");
    assert_eq!(app.message.as_ref().map(|m| m.text.as_str()), Some("sharpen 1.5"));
    // The page goes out again, sharpened differently, with nothing else changed.
    let mut again = Vec::new();
    draw_buf(&mut app, 160, 45);
    app.flush_images(&mut again).unwrap();
    assert!(!again.is_empty() && again != first);
    // Kept for next time, and applied to a new app (and a new backend).
    assert_eq!(app.saved().sharpen, Some(15));
    let saved = app.saved();
    let (gfx, _) = crate::gfx::select(None, &wt, Some((10, 20)));
    let next = App::new(Box::new(DemoStore::new()), Box::new(DemoRenderer::new()), gfx, AppOptions { saved, ..Default::default() }).unwrap();
    assert_eq!(next.gfx().sharpness(), Some(1.5));

    command(&mut app, "set sharpen less");
    assert_eq!(app.gfx().sharpness(), Some(1.3));
    command(&mut app, "set sharpen default");
    assert_eq!((app.gfx().sharpness(), app.sharpen), (Some(crate::gfx::sixel::SHARPEN_WINDOWS_TERMINAL), None));

    // Other renderers say it does not apply.
    let mut blocks = reader_app(Box::new(HalfBlocks::new(None)));
    command(&mut blocks, "set sharpen more");
    assert!(blocks.message.as_ref().unwrap().text.contains("sixel"), "{:?}", blocks.message);
}

// -- settings page --------------------------------------------------------------

#[test]
fn the_settings_page_fits_every_size() {
    for (w, h) in SIZES {
        let mut app = reader_app(Box::new(HalfBlocks::new(None)));
        keys(&mut app, ",");
        let buf = render(&mut app, w, h);
        dump("settings", &buf);
        assert!(find(&buf, "Settings").is_some(), "{w}x{h}");
        assert!(find(&buf, "Page colour").is_some(), "{w}x{h}");
        // The last field scrolls into view when selected.
        for _ in 0..12 {
            keys(&mut app, "j");
        }
        let buf = render(&mut app, w, h);
        assert!(find(&buf, "Tafsir").is_some(), "{w}x{h}");
        // An open list stays inside the page.
        keys(&mut app, "k");
        key(&mut app, KeyCode::Enter);
        let buf = render(&mut app, w, h);
        dump("settings-list", &buf);
        // It opens upwards rather than cover the footer.
        assert!(find(&buf, "j/k move").is_some() && find(&buf, "esc back").is_some(), "{w}x{h}");
        assert!(find(&buf, "Demo B").is_some(), "{w}x{h}");
    }
}

#[test]
fn the_settings_page_is_clickable() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, ",");
    let buf = render(&mut app, 160, 45);
    // A button of a pair.
    let (x, y) = find(&buf, "page only").unwrap();
    click(&mut app, x, y);
    assert!(app.page_only);
    // A dropdown: open it, then pick from it.
    let buf = render(&mut app, 160, 45);
    let (x, y) = find(&buf, "Cream").unwrap();
    click(&mut app, x, y);
    assert_eq!(settings_of(&app).open, Some(0));
    let buf = render(&mut app, 160, 45);
    let (x, y) = find(&buf, "Night").unwrap();
    click(&mut app, x, y);
    assert_eq!(app.theme, crate::theme::PageTheme::Night);
    assert_eq!(settings_of(&app).open, None);
    // − and +.
    let buf = render(&mut app, 160, 45);
    let (_, y) = find(&buf, "Arabic size").unwrap();
    let (x, _) = find_all(&buf, " + ").into_iter().find(|&(_, py)| py == y).unwrap();
    click(&mut app, x + 1, y);
    assert_eq!(app.scale, 1);
    // A click on the page beside an open list closes only the list.
    keys(&mut app, "k");
    let buf = render(&mut app, 160, 45);
    let (x, y) = find(&buf, "Night").unwrap();
    click(&mut app, x, y);
    render(&mut app, 160, 45);
    let popup = app.popup.unwrap();
    click(&mut app, popup.x + 2, popup.bottom() - 2);
    assert!(matches!(app.overlay, Overlay::Settings(_)));
    assert_eq!(settings_of(&app).open, None);
    // Beside the page: closed.
    click(&mut app, 0, 0);
    assert!(matches!(app.overlay, Overlay::None));
}

fn settings_of(app: &App) -> &crate::app::Settings {
    match &app.overlay {
        Overlay::Settings(s) => s,
        _ => panic!("not on the settings page"),
    }
}


// -- home, journey, spread, hifz, lens, listening ------------------------------

#[test]
fn the_home_screen_fits_every_size() {
    for (w, h) in SIZES {
        let mut app = reader_app(Box::new(HalfBlocks::new(None)));
        keys(&mut app, "~");
        let buf = render(&mut app, w, h);
        dump("home", &buf);
        let r = rows(&buf);
        assert!(status_row(&r).starts_with(" HOME "), "{w}x{h}: {:?}", status_row(&r));
        assert_has(&r, "FIND");
        assert_has(&r, "Al-Baqarah");
        assert_has(&r, "Surahs");
        assert!(hint_row(&r).contains("continue"), "{w}x{h}");
        if w >= 110 {
            assert_has(&r, "CONTINUE · c");
            assert_has(&r, "Hifz review");
        } else {
            assert_has(&r, "c continue");
        }
        if w >= 160 {
            assert_has(&r, "MARKS");
            assert_has(&r, "THIS SETUP");
        }
    }
}

#[test]
fn the_home_screen_is_clickable() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, "~");
    let buf = render(&mut app, 160, 45);
    // A tab.
    let (x, y) = find(&buf, "Juz").unwrap();
    click(&mut app, x, y);
    assert_eq!(app.home.tab, crate::app::HomeTab::Juz);
    let buf = render(&mut app, 160, 45);
    let (x, y) = find(&buf, "Surahs").unwrap();
    click(&mut app, x, y);
    // A row: the first click selects, the second opens.
    let buf = render(&mut app, 160, 45);
    let (x, y) = find(&buf, "Al-Baqarah").unwrap();
    click(&mut app, x, y);
    assert_eq!(app.mode, crate::app::Mode::Home);
    render(&mut app, 160, 45);
    click(&mut app, x, y);
    assert_eq!((app.mode, app.cur), (crate::app::Mode::Reader, AyahRef::new(2, 1)));
    // An action on the left.
    keys(&mut app, "~");
    let buf = render(&mut app, 160, 45);
    let (x, y) = find(&buf, "Journey").unwrap();
    click(&mut app, x, y);
    assert_eq!(app.mode, crate::app::Mode::Journey);
}

#[test]
fn the_journey_map_fits_every_size() {
    for (w, h) in SIZES {
        let mut app = reader_app(Box::new(HalfBlocks::new(None)));
        app.progress.page_read(1, 1);
        app.progress.page_read(1, 1);
        keys(&mut app, "J");
        let buf = render(&mut app, w, h);
        dump("journey", &buf);
        let r = rows(&buf);
        assert!(status_row(&r).starts_with(" JOURNEY "), "{w}x{h}: {:?}", status_row(&r));
        assert_has(&r, "EVERY PAGE");
        // The selected page stands out.
        let (x, y) = find(&buf, "◆").expect("the selected page");
        assert_eq!(buf[(x, y)].fg, theme::BRIGHT);
        if w >= 160 {
            assert_has(&r, "PAGE 1");
            assert_has(&r, "read twice".replace("twice", "2 times").as_str());
            assert_has(&r, "THIS KHATM");
        }
    }
}

#[test]
fn a_click_on_the_journey_map_selects_then_opens_a_page() {
    let mut app = reader_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, "J");
    render(&mut app, 160, 45);
    let (area, _) = app.hits.iter().find(|(_, h)| matches!(h, crate::app::Hit::JourneyPage(3))).cloned().unwrap();
    click(&mut app, area.x, area.y);
    assert_eq!(app.journey.sel, 3);
    render(&mut app, 160, 45);
    click(&mut app, area.x, area.y);
    assert_eq!((app.mode, app.page), (crate::app::Mode::Reader, 3));
}

#[test]
fn a_spread_shows_two_pages_side_by_side() {
    let (mut app, _) = recorder_app();
    keys(&mut app, "Z");
    render(&mut app, 160, 45);
    let reqs = app.image_requests().to_vec();
    let right = reqs.iter().find(|r| r.slot == slots::PAGE).expect("the odd page");
    let left = reqs.iter().find(|r| r.slot == slots::PAGE2).expect("its facing page");
    // Page 1 on the right, page 2 on its left, meeting in the middle.
    assert_eq!(left.area.right(), right.area.x);
    assert_eq!(left.area.width, right.area.width);
    assert!(reqs.iter().any(|r| r.slot == slots::PAGE2_INK));
    // The text backend shows one page.
    let mut app = reader_app(Box::new(NoGraphics::new(None)));
    keys(&mut app, "Z");
    let r = rows(&render(&mut app, 160, 45));
    assert!(!has(&r, "cannot draw"));
}

#[test]
fn hifz_covers_the_words_on_the_top_layer() {
    let (mut app, _) = recorder_app();
    render(&mut app, 160, 45);
    let ink = |app: &App| app.image_requests().iter().find(|r| r.slot == slots::PAGE_INK).unwrap().key;
    let base = |app: &App| app.image_requests().iter().find(|r| r.slot == slots::PAGE).unwrap().key;
    let (ink0, base0) = (ink(&app), base(&app));
    keys(&mut app, "H");
    let buf = render(&mut app, 160, 45);
    let (ink1, base1) = (ink(&app), base(&app));
    assert_ne!(ink0, ink1, "the covers are on the ink");
    assert_eq!(base0, base1, "the paper is the same");
    // Uncovering a word changes the covers again.
    keys(&mut app, " ");
    render(&mut app, 160, 45);
    assert_ne!(ink(&app), ink1);
    // The status bar and the panel say so.
    let r = rows(&buf);
    assert!(status_row(&r).starts_with(" HIFZ "), "{:?}", status_row(&r));
    assert_has(&r, "HIFZ · hidden");
    assert_has(&r, "DUE FOR REVIEW");
    // Once the message has been read, the hints.
    keys(&mut app, " ");
    let r = rows(&render(&mut app, 160, 45));
    assert!(hint_row(&r).contains("knew it"), "{:?}", hint_row(&r));
}

#[test]
fn the_lens_shows_the_word_and_where_else_it_is() {
    for (w, h) in SIZES {
        let mut app = reader_app(Box::new(HalfBlocks::new(None)));
        keys(&mut app, "w");
        let buf = render(&mut app, w, h);
        dump("lens", &buf);
        let r = rows(&buf);
        assert!(hint_row(&r).contains("w/b"), "{w}x{h}");
        if w >= 110 {
            assert_has(&r, "WORD 1 OF 4 · 1:5");
            assert!(has(&r, "OTHER AYAH") || has(&r, "NOWHERE ELSE"), "{w}x{h}");
        }
    }
}

#[test]
fn a_click_on_a_word_of_the_selected_ayah_opens_the_lens() {
    let (mut app, _) = recorder_app();
    render(&mut app, 160, 45);
    let (area, img) = app
        .hits
        .iter()
        .find_map(|(r, h)| match h {
            crate::app::Hit::Page { img, .. } => Some((*r, img.clone())),
            _ => None,
        })
        .unwrap();
    // The centre of the second word of 1:5, in cells.
    let words: Vec<_> = img.words.iter().filter(|b| b.at == AyahRef::new(1, 5)).collect();
    let b = words[1];
    let (x, y) = (area.x + ((b.rect.x + b.rect.w / 2) / 10) as u16, area.y + ((b.rect.y + b.rect.h / 2) / 20) as u16);
    click(&mut app, x, y);
    assert!(app.lens);
    let id = app.lens_word().unwrap().word.id;
    assert_eq!(id, b.word_id);
}

#[test]
fn listening_shows_the_surah_line_the_loop_and_the_speed() {
    let mut app = playing_app(Box::new(HalfBlocks::new(None)));
    keys(&mut app, "k[jj]>");
    let buf = render(&mut app, 160, 45);
    let r = rows(&buf);
    assert_has(&r, "LISTENING");
    assert_has(&r, "loop 1:4–1:6");
    assert_has(&r, "speed 1.15×");
    // The surah line is clickable: its last cell is the last ayah.
    let last = app.hits.iter().rev().find_map(|(_, h)| match h {
        crate::app::Hit::Jump(at) if at.surah == 1 => Some(*at),
        _ => None,
    });
    assert_eq!(last, Some(AyahRef::new(1, 7)));
}
