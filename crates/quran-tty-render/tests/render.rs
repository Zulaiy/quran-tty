//! Geometry and pixel checks on rendered pages.
//!
//! The pages come from JSON fixtures (see `fixtures/make_fixtures.py`). Tests
//! that need the downloaded fonts print `SKIPPED ...` and pass when the fonts
//! are not there, so the suite stays green on a fresh checkout.

mod common;

use std::path::PathBuf;

use quran_tty_core::{
    AyahRef, Bitmap, LineKind, Page, PageOptions, PageRenderer, Rect, Rendered, Rgba, TextOptions, Theme, Word,
    WordBox, WordKind,
};
use quran_tty_render::{page_metrics, FontConfig, Renderer};

const PAGES: [u16; 7] = [1, 2, 3, 187, 528, 597, 604];

/// A renderer over the real fonts, or `None` (after saying why) when a font
/// the test needs has not been downloaded.
fn renderer_for(test: &str, pages: &[u16]) -> Option<Renderer> {
    let config = common::font_config();
    let mut needed: Vec<PathBuf> = pages.iter().map(|p| config.page_font_path(*p)).collect();
    needed.extend(config.header_font.clone());
    if let Some(missing) = needed.iter().find(|p| !p.exists()) {
        eprintln!("SKIPPED {test}: font {} is missing", missing.display());
        return None;
    }
    Some(Renderer::new(config))
}

/// A renderer that has only the Unicode fallback font.
fn fallback_renderer(test: &str) -> Option<Renderer> {
    let fallback = common::font_config().fallback_font.expect("configured");
    if !fallback.exists() {
        eprintln!("SKIPPED {test}: fallback font {} is missing", fallback.display());
        return None;
    }
    Some(Renderer::new(FontConfig {
        page_font_dir: PathBuf::from("/nonexistent/quran-tty-page-fonts"),
        header_font: None,
        fallback_font: Some(fallback),
    }))
}

fn opts(width: u32, height: u32) -> PageOptions {
    PageOptions { width, height, theme: Theme::CREAM, highlight: None, frame: true }
}

fn pixel(bitmap: &Bitmap, x: u32, y: u32) -> Rgba {
    let i = (y as usize * bitmap.width as usize + x as usize) * 4;
    Rgba(bitmap.data[i], bitmap.data[i + 1], bitmap.data[i + 2], bitmap.data[i + 3])
}

fn right(r: Rect) -> u32 {
    r.x + r.w
}

fn bottom(r: Rect) -> u32 {
    r.y + r.h
}

/// The boxes of each `Ayahs` line, in page order, paired with the line.
fn boxes_by_line<'a>(page: &'a Page, rendered: &'a Rendered) -> Vec<(&'a quran_tty_core::Line, &'a [WordBox])> {
    let mut rest = rendered.words.as_slice();
    let mut out = Vec::new();
    for line in page.lines.iter().filter(|l| l.kind == LineKind::Ayahs) {
        let (head, tail) = rest.split_at(line.words.len());
        out.push((line, head));
        rest = tail;
    }
    assert!(rest.is_empty(), "more boxes than words");
    out
}

fn all_words(page: &Page) -> Vec<&Word> {
    page.lines.iter().flat_map(|l| l.words.iter()).collect()
}

fn lines_used(page: &Page) -> u8 {
    page.lines.iter().map(|l| l.number).max().unwrap()
}

/// Asserts the layout invariants every page render must satisfy.
fn check_page_geometry(page: &Page, rendered: &Rendered, o: &PageOptions) {
    let bitmap = &rendered.bitmap;
    assert_eq!((bitmap.width, bitmap.height), (o.width, o.height), "page {}", page.number);
    assert_eq!(bitmap.data.len(), o.width as usize * o.height as usize * 4);

    // Every word has a box, in reading order.
    let words = all_words(page);
    assert_eq!(rendered.words.len(), words.len(), "page {}: one box per word", page.number);
    for (word, b) in words.iter().zip(&rendered.words) {
        assert_eq!((b.word_id, b.at), (word.id, word.at));
    }

    let m = page_metrics(o.width, o.height, o.frame, lines_used(page));
    for (line, boxes) in boxes_by_line(page, rendered) {
        let ctx = format!("page {} line {} at {}x{}", page.number, line.number, o.width, o.height);
        for b in boxes {
            assert!(b.rect.w >= 1 && b.rect.h >= 1, "{ctx}: empty box {b:?}");
            assert!(right(b.rect) <= o.width && bottom(b.rect) <= o.height, "{ctx}: box outside the image {b:?}");
        }
        // Strictly right to left, never overlapping.
        for pair in boxes.windows(2) {
            assert!(
                right(pair[1].rect) <= pair[0].rect.x,
                "{ctx}: word {} is not left of word {}: {:?} then {:?}",
                pair[1].word_id,
                pair[0].word_id,
                pair[0].rect,
                pair[1].rect
            );
        }
        // All boxes of a line share the line's slot.
        let slot_top = m.first_slot_y + f32::from(line.number - 1) * m.pitch;
        for b in boxes {
            assert!((b.rect.y as f32 - slot_top).abs() <= 1.0, "{ctx}: box top {} vs slot {slot_top}", b.rect.y);
            assert!((b.rect.h as f32 - m.pitch).abs() <= 1.5, "{ctx}: box height {} vs pitch {}", b.rect.h, m.pitch);
        }
        let (line_right, line_left) = (right(boxes[0].rect) as f32, boxes[boxes.len() - 1].rect.x as f32);
        if line.centered {
            let middle = (line_left + line_right) / 2.0;
            assert!((middle - (m.block_x + m.block_w / 2.0)).abs() <= 1.5, "{ctx}: centred line is off centre");
            assert!(line_left >= m.text_x - 1.0 && line_right <= m.text_x + m.text_w + 1.0, "{ctx}: overflows");
        } else {
            // Justified: flush with both edges of the measure.
            assert!((line_right - (m.text_x + m.text_w)).abs() <= 2.0, "{ctx}: right edge {line_right}");
            assert!((line_left - m.text_x).abs() <= 2.0, "{ctx}: left edge {line_left} vs {}", m.text_x);
        }
    }
}

#[test]
fn page_geometry_holds_for_every_fixture_at_several_sizes() {
    let Some(mut renderer) = renderer_for("page_geometry_holds_for_every_fixture_at_several_sizes", &PAGES) else {
        return;
    };
    for number in PAGES {
        let page = common::page(number);
        for (w, h) in [(940, 1520), (470, 760), (801, 1333), (1200, 900), (300, 1400)] {
            for frame in [true, false] {
                let o = PageOptions { frame, ..opts(w, h) };
                let rendered = renderer.render_page(&page, &o).unwrap();
                check_page_geometry(&page, &rendered, &o);
            }
        }
    }
}

#[test]
fn output_size_is_exact_even_when_tiny_or_odd() {
    let Some(mut renderer) = renderer_for("output_size_is_exact_even_when_tiny_or_odd", &[3]) else { return };
    let page = common::page(3);
    for (w, h) in [(1, 1), (7, 3), (64, 64), (333, 517), (1000, 1600)] {
        let rendered = renderer.render_page(&page, &opts(w, h)).unwrap();
        assert_eq!((rendered.bitmap.width, rendered.bitmap.height), (w, h));
        assert_eq!(rendered.bitmap.data.len(), (w * h * 4) as usize);
        assert_eq!(rendered.words.len(), all_words(&page).len());
    }
    assert!(renderer.render_page(&page, &opts(0, 100)).is_err(), "a zero-width image is refused");
}

#[test]
fn page_three_has_fifteen_lines_in_fifteen_slots() {
    let Some(mut renderer) = renderer_for("page_three_has_fifteen_lines_in_fifteen_slots", &[3]) else { return };
    let page = common::page(3);
    let rendered = renderer.render_page(&page, &opts(940, 1520)).unwrap();
    let mut tops: Vec<u32> = rendered.words.iter().map(|b| b.rect.y).collect();
    tops.dedup();
    assert_eq!(tops.len(), 15);
    assert!(tops.windows(2).all(|w| w[0] < w[1]), "slots go down the page");
    let steps: Vec<u32> = tops.windows(2).map(|w| w[1] - w[0]).collect();
    let (min, max) = (steps.iter().min().unwrap(), steps.iter().max().unwrap());
    assert!(max - min <= 1, "slots are equally tall: {steps:?}");
}

#[test]
fn page_one_reads_right_to_left_and_is_centred_vertically() {
    let Some(mut renderer) = renderer_for("page_one_reads_right_to_left_and_is_centred_vertically", &[1]) else {
        return;
    };
    let page = common::page(1);
    let o = opts(940, 1520);
    let rendered = renderer.render_page(&page, &o).unwrap();
    // Line 2 is the basmala, ayah 1:1: four words, then its marker at the left.
    let lines = boxes_by_line(&page, &rendered);
    let (line, boxes) = lines[0];
    assert_eq!(line.number, 2);
    assert_eq!(boxes.iter().map(|b| b.word_id).collect::<Vec<_>>(), [1, 2, 3, 4, 5]);
    assert_eq!(line.words[4].kind, WordKind::AyahEnd);
    let leftmost = boxes.iter().min_by_key(|b| b.rect.x).unwrap();
    assert_eq!(leftmost.word_id, 5, "the ayah marker ends the line at its left");
    let rightmost = boxes.iter().max_by_key(|b| b.rect.x).unwrap();
    assert_eq!(rightmost.word_id, 1, "the first word starts the line at its right");

    // Eight lines of fifteen: the used block sits in the middle of the page.
    let m = page_metrics(o.width, o.height, o.frame, 8);
    let middle = m.first_slot_y + 4.0 * m.pitch;
    assert!((middle - o.height as f32 / 2.0).abs() < 0.02 * o.height as f32, "block middle at {middle}");
    let full = page_metrics(o.width, o.height, o.frame, 15);
    assert!(m.first_slot_y > full.first_slot_y + 3.0 * m.pitch);
}

/// Pixels that differ between two bitmaps of the same size.
fn diff(a: &Bitmap, b: &Bitmap) -> Vec<(u32, u32)> {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let mut out = Vec::new();
    for (i, (pa, pb)) in a.data.chunks_exact(4).zip(b.data.chunks_exact(4)).enumerate() {
        if pa != pb {
            out.push((i as u32 % a.width, i as u32 / a.width));
        }
    }
    out
}

#[test]
fn highlight_changes_pixels_only_behind_that_ayah() {
    let Some(mut renderer) = renderer_for("highlight_changes_pixels_only_behind_that_ayah", &[3]) else { return };
    let page = common::page(3);
    let at = AyahRef::new(2, 9); // ends line 5... starts on line 5 and runs on to line 6
    for theme in [Theme::CREAM, Theme::NIGHT] {
        let plain = PageOptions { theme, ..opts(940, 1520) };
        let lit = PageOptions { highlight: Some(at), ..plain.clone() };
        let a = renderer.render_page(&page, &plain).unwrap();
        let b = renderer.render_page(&page, &lit).unwrap();
        assert_eq!(a.words, b.words, "a highlight does not move anything");

        let m = page_metrics(940, 1520, true, 15);
        let pad = (0.06 * m.pitch).ceil() as u32 + 2;
        let boxes: Vec<Rect> = b.words.iter().filter(|w| w.at == at).map(|w| w.rect).collect();
        let lines: std::collections::BTreeSet<u32> = boxes.iter().map(|r| r.y).collect();
        assert_eq!(lines.len(), 2, "2:9 spans two lines on page 3");

        let changed = diff(&a.bitmap, &b.bitmap);
        assert!(!changed.is_empty());
        for &(x, y) in &changed {
            let inside = boxes
                .iter()
                .any(|r| x + pad >= r.x && x < right(*r) + pad && y + 1 >= r.y && y < bottom(*r) + 1);
            assert!(inside, "pixel ({x},{y}) changed outside the highlighted ayah");
        }
        // The highlight is a fill, not an outline: most of the area changes,
        // on both lines.
        let area: u32 = boxes.iter().map(|r| r.w * r.h).sum();
        assert!(changed.len() as u32 > area / 2, "{} of {area} pixels changed", changed.len());
        for top in lines {
            assert!(changed.iter().any(|&(_, y)| y >= top && y < top + 20), "no highlight on the line at y={top}");
        }
        // It sits under the ink: a pixel that was pure ink stays pure ink.
        let ink_before = a.bitmap.data.chunks_exact(4).filter(|p| *p == [theme.ink.0, theme.ink.1, theme.ink.2, 255]).count();
        let ink_after = b.bitmap.data.chunks_exact(4).filter(|p| *p == [theme.ink.0, theme.ink.1, theme.ink.2, 255]).count();
        assert_eq!(ink_before, ink_after);
    }
    // An ayah that is not on the page changes nothing.
    let a = renderer.render_page(&page, &opts(470, 760)).unwrap();
    let b = renderer
        .render_page(&page, &PageOptions { highlight: Some(AyahRef::new(114, 1)), ..opts(470, 760) })
        .unwrap();
    assert_eq!(a.bitmap, b.bitmap);
}

#[test]
fn transparent_paper_leaves_the_background_at_zero_alpha() {
    let Some(mut renderer) = renderer_for("transparent_paper_leaves_the_background_at_zero_alpha", &[604]) else {
        return;
    };
    let page = common::page(604);
    let theme = Theme { paper: Rgba::TRANSPARENT, ..Theme::CREAM };
    let o = PageOptions { theme, frame: false, ..opts(700, 1130) };
    let bitmap = renderer.render_page(&page, &o).unwrap().bitmap;

    let alphas: Vec<u8> = bitmap.data.chunks_exact(4).map(|p| p[3]).collect();
    let clear = alphas.iter().filter(|a| **a == 0).count();
    let solid = alphas.iter().filter(|a| **a == 255).count();
    assert!(clear > alphas.len() / 2, "most of the page is background: {clear} of {}", alphas.len());
    assert!(solid > 1000, "there is fully opaque ink: {solid}");
    for (x, y) in [(0, 0), (699, 0), (0, 1129), (699, 1129)] {
        assert_eq!(pixel(&bitmap, x, y), Rgba(0, 0, 0, 0));
    }
    // Straight alpha: wherever there is ink, the colour is the ink (or marker)
    // colour itself, not that colour darkened by its coverage.
    let near = |p: &[u8], c: Rgba| {
        let tolerance = if p[3] >= 128 { 3 } else { 255 };
        (i32::from(p[0]) - i32::from(c.0)).abs() <= tolerance
            && (i32::from(p[1]) - i32::from(c.1)).abs() <= tolerance
            && (i32::from(p[2]) - i32::from(c.2)).abs() <= tolerance
    };
    for p in bitmap.data.chunks_exact(4).filter(|p| p[3] != 0) {
        assert!(near(p, theme.ink) || near(p, theme.marker), "unexpected colour {p:?}");
    }
}

#[test]
fn opaque_paper_gives_a_fully_opaque_page_with_clean_edges() {
    let Some(mut renderer) = renderer_for("opaque_paper_gives_a_fully_opaque_page_with_clean_edges", &PAGES) else {
        return;
    };
    for number in PAGES {
        let page = common::page(number);
        for (w, h, frame) in [(940, 1520, true), (470, 760, true), (940, 1520, false), (470, 760, false)] {
            let o = PageOptions { frame, ..opts(w, h) };
            let bitmap = renderer.render_page(&page, &o).unwrap().bitmap;
            assert!(bitmap.data.chunks_exact(4).all(|p| p[3] == 255));
            // Nothing is clipped: the outermost ring of pixels is bare paper.
            let paper = Theme::CREAM.paper;
            for x in 0..w {
                assert_eq!(pixel(&bitmap, x, 0), paper, "page {number} {w}x{h}: ink on the top edge at x={x}");
                assert_eq!(pixel(&bitmap, x, h - 1), paper, "page {number} {w}x{h}: ink on the bottom edge at x={x}");
            }
            for y in 0..h {
                assert_eq!(pixel(&bitmap, 0, y), paper, "page {number} {w}x{h}: ink on the left edge at y={y}");
                assert_eq!(pixel(&bitmap, w - 1, y), paper, "page {number} {w}x{h}: ink on the right edge at y={y}");
            }
        }
    }
}

#[test]
fn ayah_markers_take_the_marker_colour_and_words_the_ink_colour() {
    let Some(mut renderer) = renderer_for("ayah_markers_take_the_marker_colour_and_words_the_ink_colour", &[3]) else {
        return;
    };
    let page = common::page(3);
    let o = PageOptions { frame: false, ..opts(940, 1520) };
    let rendered = renderer.render_page(&page, &o).unwrap();
    let count = |r: Rect, c: Rgba| {
        let mut n = 0;
        // The middle of the box, away from the neighbours' overhanging ink.
        for y in r.y..bottom(r) {
            for x in (r.x + r.w / 4)..(right(r) - r.w / 4) {
                n += usize::from(pixel(&rendered.bitmap, x, y) == c);
            }
        }
        n
    };
    for (word, b) in all_words(&page).iter().zip(&rendered.words) {
        let (ink, marker) = (count(b.rect, Theme::CREAM.ink), count(b.rect, Theme::CREAM.marker));
        match word.kind {
            WordKind::AyahEnd => assert!(marker > 20 && ink == 0, "marker {}: {marker} marker px, {ink} ink px", word.id),
            WordKind::Word => assert!(ink > 20 && marker == 0, "word {}: {ink} ink px, {marker} marker px", word.id),
        }
    }
}

#[test]
fn rendering_twice_gives_the_same_pixels() {
    let Some(mut renderer) = renderer_for("rendering_twice_gives_the_same_pixels", &[528, 597]) else { return };
    let (a, b) = (common::page(528), common::page(597));
    let o = opts(470, 760);
    let first = renderer.render_page(&a, &o).unwrap();
    renderer.render_page(&b, &o).unwrap();
    let again = renderer.render_page(&a, &o).unwrap();
    assert_eq!(first.bitmap, again.bitmap, "the caches do not change the output");
    renderer.clear_cache();
    let fresh = renderer.render_page(&a, &o).unwrap();
    assert_eq!(first.bitmap, fresh.bitmap);
}

#[test]
fn a_missing_page_font_falls_back_to_the_unicode_font() {
    let Some(mut renderer) = fallback_renderer("a_missing_page_font_falls_back_to_the_unicode_font") else { return };
    let status = renderer.font_status(3);
    assert!(!status.page_font && !status.header_font && status.fallback_font);
    for number in [3, 604] {
        let page = common::page(number);
        for (w, h) in [(940, 1520), (470, 760)] {
            let o = opts(w, h);
            let rendered = renderer.render_page(&page, &o).unwrap();
            // Same line-for-line layout, same guarantees.
            check_page_geometry(&page, &rendered, &o);
            let ink = Theme::CREAM.ink;
            let inked = rendered.bitmap.data.chunks_exact(4).filter(|p| *p == [ink.0, ink.1, ink.2, 255]).count();
            assert!(inked > 2000, "page {number} at {w}x{h}: the text was drawn ({inked} ink pixels)");
        }
    }
}

#[test]
fn a_word_without_a_glyph_code_falls_back_alone() {
    let Some(mut renderer) = renderer_for("a_word_without_a_glyph_code_falls_back_alone", &[3]) else { return };
    if !common::font_config().fallback_font.is_some_and(|p| p.exists()) {
        eprintln!("SKIPPED a_word_without_a_glyph_code_falls_back_alone: the fallback font is missing");
        return;
    }
    let mut page = common::page(3);
    let o = opts(940, 1520);
    let before = renderer.render_page(&page, &o).unwrap();
    // Strip the glyph code from one word in the middle of line 3; give
    // another a code the page font does not have.
    page.lines[2].words[3].glyph = None;
    page.lines[6].words[1].glyph = Some("\u{4E2D}".into());
    let after = renderer.render_page(&page, &o).unwrap();
    check_page_geometry(&page, &after, &o);
    assert_ne!(before.bitmap, after.bitmap);
    // Untouched lines are set exactly as before.
    let line1 = page.lines[0].words.len();
    assert_eq!(before.words[..line1], after.words[..line1]);
}

#[test]
fn no_usable_font_is_an_error_not_a_panic() {
    let mut renderer = Renderer::new(FontConfig {
        page_font_dir: PathBuf::from("/nonexistent/quran-tty-page-fonts"),
        header_font: None,
        fallback_font: Some(PathBuf::from("/nonexistent/fallback.ttf")),
    });
    let page = common::page(3);
    let err = renderer.render_page(&page, &opts(400, 650)).unwrap_err().to_string();
    assert!(err.contains("no font can draw page 3"), "{err}");
    assert!(err.contains("p3.ttf") && err.contains("fallback.ttf"), "the message names the files: {err}");
    let words: Vec<Word> = page.lines[0].words.clone();
    let text_opts = TextOptions { width: 400, font_px: 30.0, theme: Theme::CREAM, highlight_word: None };
    assert!(renderer.render_text(&words, &text_opts).is_err());
    // Nothing to draw needs no font.
    let empty = renderer.render_text(&[], &text_opts).unwrap();
    assert_eq!(empty.bitmap.width, 400);
    assert!(empty.words.is_empty());
}

#[test]
fn titles_survive_a_missing_title_font() {
    let Some(_) = renderer_for("titles_survive_a_missing_title_font", &[604]) else { return };
    let mut config = common::font_config();
    config.header_font = None;
    let mut renderer = Renderer::new(config);
    let page = common::page(604);
    let o = opts(940, 1520);
    let rendered = renderer.render_page(&page, &o).unwrap();
    check_page_geometry(&page, &rendered, &o);
    // Line 1 is a title: its slot holds a ruled band in the marker colour.
    let m = page_metrics(940, 1520, true, 15);
    let marker = Theme::CREAM.marker;
    let mut rule_pixels = 0;
    for y in (m.first_slot_y as u32)..((m.first_slot_y + m.pitch) as u32) {
        for x in (m.block_x as u32)..((m.block_x + m.block_w) as u32) {
            rule_pixels += usize::from(pixel(&rendered.bitmap, x, y) == marker);
        }
    }
    assert!(rule_pixels > 500, "the stand-in band was drawn ({rule_pixels} px)");
}

fn ayah_words(page: &Page, ayahs: &[AyahRef]) -> Vec<Word> {
    all_words(page).into_iter().filter(|w| ayahs.contains(&w.at)).cloned().collect()
}

#[test]
fn text_wraps_right_to_left_and_is_right_aligned() {
    let Some(mut renderer) = renderer_for("text_wraps_right_to_left_and_is_right_aligned", &[3]) else { return };
    let page = common::page(3);
    let words = ayah_words(&page, &[AyahRef::new(2, 9), AyahRef::new(2, 10)]);
    let o = TextOptions { width: 520, font_px: 40.0, theme: Theme::CREAM, highlight_word: None };
    let rendered = renderer.render_text(&words, &o).unwrap();
    let bitmap = &rendered.bitmap;
    assert_eq!(bitmap.width, 520);
    assert_eq!(bitmap.data.len(), (bitmap.width * bitmap.height * 4) as usize);
    assert_eq!(rendered.words.len(), words.len());
    for (word, b) in words.iter().zip(&rendered.words) {
        assert_eq!(b.word_id, word.id);
        assert!(b.rect.w >= 1 && right(b.rect) <= bitmap.width && bottom(b.rect) <= bitmap.height, "{b:?}");
    }

    // Rows: reading order goes right to left, then down.
    let mut rows: Vec<Vec<&WordBox>> = Vec::new();
    for b in &rendered.words {
        match rows.last_mut() {
            Some(row) if row[0].rect.y == b.rect.y => row.push(b),
            _ => rows.push(vec![b]),
        }
    }
    assert!(rows.len() >= 3, "24 words at 40px wrap in 520px: {} rows", rows.len());
    let right_edge = right(rows[0][0].rect);
    assert!(right_edge > 520 - 20 && right_edge < 520, "text starts near the right edge: {right_edge}");
    for pair in rows.windows(2) {
        assert!(pair[0][0].rect.y < pair[1][0].rect.y);
    }
    for row in &rows {
        assert_eq!(right(row[0].rect), right_edge, "every row is right-aligned");
        for pair in row.windows(2) {
            assert!(right(pair[1].rect) <= pair[0].rect.x, "{:?} then {:?}", pair[0].rect, pair[1].rect);
        }
        assert!(row.last().unwrap().rect.x >= 1, "no row overflows on the left");
    }
    // The image is as tall as the text needs, no more than a line of slack.
    let pitch = rows[1][0].rect.y - rows[0][0].rect.y;
    assert!(bitmap.height >= rows.len() as u32 * pitch && bitmap.height < (rows.len() as u32 + 1) * pitch);
    // Nothing is cut off at the top or the bottom.
    for x in 0..bitmap.width {
        assert_eq!(pixel(bitmap, x, 0), Theme::CREAM.paper);
        assert_eq!(pixel(bitmap, x, bitmap.height - 1), Theme::CREAM.paper);
    }

    // Narrower means more rows and a taller image; bigger type too.
    let narrow = renderer.render_text(&words, &TextOptions { width: 300, ..o.clone() }).unwrap();
    assert!(narrow.bitmap.height > bitmap.height);
    let big = renderer.render_text(&words, &TextOptions { font_px: 64.0, ..o.clone() }).unwrap();
    assert!(big.bitmap.height > bitmap.height);
    // A width smaller than a single word still works: the word is shrunk.
    let tiny = renderer.render_text(&words, &TextOptions { width: 40, ..o.clone() }).unwrap();
    assert_eq!(tiny.bitmap.width, 40);
    assert!(tiny.words.iter().all(|b| right(b.rect) <= 40));
}

#[test]
fn text_highlight_stays_behind_its_word_and_paper_can_be_transparent() {
    let Some(mut renderer) =
        renderer_for("text_highlight_stays_behind_its_word_and_paper_can_be_transparent", &[3])
    else {
        return;
    };
    let page = common::page(3);
    let words = ayah_words(&page, &[AyahRef::new(2, 9)]);
    let target = words[4].id;
    let o = TextOptions { width: 700, font_px: 56.0, theme: Theme::NIGHT, highlight_word: None };
    let plain = renderer.render_text(&words, &o).unwrap();
    let lit = renderer.render_text(&words, &TextOptions { highlight_word: Some(target), ..o.clone() }).unwrap();
    assert_eq!(plain.words, lit.words);
    let r = lit.words.iter().find(|b| b.word_id == target).unwrap().rect;
    let changed = diff(&plain.bitmap, &lit.bitmap);
    assert!(changed.len() as u32 > r.w * r.h / 2);
    let pad = 8;
    for (x, y) in changed {
        assert!(x + pad >= r.x && x < right(r) + pad && y + 1 >= r.y && y <= bottom(r), "({x},{y}) outside {r:?}");
    }

    let clear = TextOptions { theme: Theme { paper: Rgba::TRANSPARENT, ..Theme::NIGHT }, ..o };
    let bitmap = renderer.render_text(&words, &clear).unwrap().bitmap;
    assert_eq!(pixel(&bitmap, 0, 0).3, 0);
    assert!(bitmap.data.chunks_exact(4).filter(|p| p[3] == 0).count() > bitmap.data.len() / 8);
    assert!(bitmap.data.chunks_exact(4).any(|p| p[3] == 255));
}

#[test]
fn text_can_span_pages_and_fall_back() {
    let Some(mut renderer) = renderer_for("text_can_span_pages_and_fall_back", &[2, 3]) else { return };
    // The last ayah of page 2 followed by the first of page 3: two page fonts
    // in one run of words.
    let (p2, p3) = (common::page(2), common::page(3));
    let mut words = ayah_words(&p2, &[AyahRef::new(2, 5)]);
    words.extend(ayah_words(&p3, &[AyahRef::new(2, 6)]));
    assert!(words.iter().any(|w| w.page == 2) && words.iter().any(|w| w.page == 3));
    let o = TextOptions { width: 600, font_px: 44.0, theme: Theme::CREAM, highlight_word: None };
    let rendered = renderer.render_text(&words, &o).unwrap();
    assert_eq!(rendered.words.len(), words.len());
    assert!(rendered.words.iter().all(|b| b.rect.w > 4), "every word, from either page, has a real width");

    if let Some(mut fallback) = fallback_renderer("text_can_span_pages_and_fall_back (fallback half)") {
        let rendered = fallback.render_text(&words, &o).unwrap();
        assert_eq!(rendered.words.len(), words.len());
        assert_eq!(rendered.bitmap.width, 600);
        let ink = Theme::CREAM.ink;
        assert!(rendered.bitmap.data.chunks_exact(4).any(|p| p == [ink.0, ink.1, ink.2, 255]));
    }
}

#[test]
fn metrics_keep_the_block_inside_any_image() {
    for (w, h) in [(940, 1520), (470, 760), (1920, 1080), (200, 2000), (64, 64), (1, 1)] {
        for frame in [true, false] {
            let m = page_metrics(w, h, frame, 15);
            assert!(m.block_x >= 0.0 && m.block_x + m.block_w <= w as f32 + 0.01, "{w}x{h}: {m:?}");
            assert!(m.first_slot_y >= 0.0 && m.first_slot_y + 15.0 * m.pitch <= h as f32 + 0.01, "{w}x{h}: {m:?}");
            assert!(m.text_x >= m.block_x && m.text_w <= m.block_w);
        }
    }
    // At the ideal aspect the block nearly fills the image both ways.
    let (w, h) = (1000u32, (1000.0 / quran_tty_render::PAGE_ASPECT) as u32);
    let m = page_metrics(w, h, true, 15);
    assert!(m.block_w > 0.9 * w as f32 && 15.0 * m.pitch > 0.94 * h as f32, "{m:?}");
}

#[test]
fn the_widest_line_sets_the_scale_so_it_needs_no_extra_spacing() {
    let test = "the_widest_line_sets_the_scale_so_it_needs_no_extra_spacing";
    let Some(mut renderer) = renderer_for(test, &PAGES) else { return };
    for number in PAGES {
        let page = common::page(number);
        for (w, h, frame) in [(940, 1520, true), (470, 760, true), (940, 1520, false), (1200, 900, true)] {
            let o = PageOptions { frame, ..opts(w, h) };
            let rendered = renderer.render_page(&page, &o).unwrap();
            let m = page_metrics(w, h, frame, lines_used(&page));
            // Word boxes are advance boxes, so on the widest line they tile
            // the measure. Were the glyph scale taken down (the anti-clipping
            // guard), no line would come near it.
            let widest = boxes_by_line(&page, &rendered)
                .iter()
                .map(|(_, boxes)| boxes.iter().map(|b| b.rect.w).sum::<u32>())
                .max()
                .unwrap() as f32;
            if page.lines.iter().any(|l| l.kind == LineKind::Ayahs && !l.centered) {
                assert!((widest - m.text_w).abs() <= 2.5, "page {number} {w}x{h}: widest line {widest} of {}", m.text_w);
            } else {
                // Pages 1 and 2 have only centred lines: same type size as
                // elsewhere, so their widest line is well inside the measure.
                assert!(widest < 0.8 * m.text_w && widest > 0.5 * m.text_w, "page {number}: {widest} of {}", m.text_w);
            }
        }
    }
}

#[test]
fn the_renderer_can_move_to_another_thread() {
    fn assert_send<T: Send>() {}
    assert_send::<Renderer>();
}

/// Extra checks that every page must pass, beyond `check_page_geometry`:
/// nothing reaches the image edge or the frame, and the glyph scale was not
/// taken down by the anti-clipping guard.
fn check_page_ink(page: &Page, rendered: &Rendered, o: &PageOptions) {
    let (bitmap, paper) = (&rendered.bitmap, o.theme.paper);
    let ctx = format!("page {} at {}x{}", page.number, o.width, o.height);
    let m = page_metrics(o.width, o.height, o.frame, lines_used(page));
    // A ring of bare paper: the image edge, and just inside the frame.
    let mut rings = vec![Rect { x: 0, y: 0, w: o.width, h: o.height }];
    rings.extend(m.inside_frame);
    for ring in rings {
        for x in ring.x..right(ring) {
            assert_eq!(pixel(bitmap, x, ring.y), paper, "{ctx}: ink at the top of {ring:?}, x={x}");
            assert_eq!(pixel(bitmap, x, bottom(ring) - 1), paper, "{ctx}: ink at the bottom of {ring:?}, x={x}");
        }
        for y in ring.y..bottom(ring) {
            assert_eq!(pixel(bitmap, ring.x, y), paper, "{ctx}: ink at the left of {ring:?}, y={y}");
            assert_eq!(pixel(bitmap, right(ring) - 1, y), paper, "{ctx}: ink at the right of {ring:?}, y={y}");
        }
    }
    if page.lines.iter().any(|l| l.kind == LineKind::Ayahs && !l.centered) {
        let widest = boxes_by_line(page, rendered)
            .iter()
            .map(|(_, boxes)| boxes.iter().map(|b| b.rect.w).sum::<u32>())
            .max()
            .unwrap() as f32;
        assert!((widest - m.text_w).abs() <= 2.5, "{ctx}: widest line {widest} of {}", m.text_w);
    }
}

/// Pages whose fonts carry a stray fleck far outside a word (see
/// `without_specks`): 1200 and 1460 units left of the line's end.
const SPECK_PAGES: [u16; 2] = [158, 556];

#[test]
fn ink_stays_inside_the_frame_on_every_fixture() {
    let pages: Vec<u16> = PAGES.iter().chain(&SPECK_PAGES).copied().collect();
    let Some(mut renderer) = renderer_for("ink_stays_inside_the_frame_on_every_fixture", &pages) else { return };
    for number in pages {
        let page = common::page(number);
        for (w, h) in [(940, 1520), (470, 760), (1200, 900)] {
            let o = opts(w, h);
            check_page_ink(&page, &renderer.render_page(&page, &o).unwrap(), &o);
        }
    }
}

/// The whole mushaf, when fixtures for it are at hand. Not part of the
/// normal run: point `QURAN_TTY_RENDER_FIXTURES_DIR` at a directory of
/// `pageNNN.json` files (same format as `tests/fixtures`) and run
/// `cargo test -p quran-tty-render --test render -- --ignored every_page`.
#[test]
#[ignore = "needs QURAN_TTY_RENDER_FIXTURES_DIR with fixtures for all 604 pages"]
fn every_page_of_the_mushaf_sets_cleanly() {
    let Some(dir) = std::env::var_os("QURAN_TTY_RENDER_FIXTURES_DIR") else {
        eprintln!("SKIPPED every_page_of_the_mushaf_sets_cleanly: QURAN_TTY_RENDER_FIXTURES_DIR is not set");
        return;
    };
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("fixtures directory")
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no fixtures in {}", PathBuf::from(&dir).display());
    let mut renderer = Renderer::new(common::font_config());
    let mut done = 0;
    for file in &files {
        let page = common::load_page(file);
        if !renderer.font_status(page.number).page_font {
            eprintln!("SKIPPED page {}: its font is missing", page.number);
            continue;
        }
        for (w, h) in [(940, 1520), (470, 760)] {
            let o = opts(w, h);
            let rendered = renderer.render_page(&page, &o).unwrap();
            check_page_geometry(&page, &rendered, &o);
            check_page_ink(&page, &rendered, &o);
        }
        done += 1;
    }
    eprintln!("checked {done} pages");
    assert!(done > 0);
}
