//! State machine tests: navigation, jumps, history, marks, search.

use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use quran_tty_core::{AyahRef, SearchScope};

use super::*;
use crate::demo::{DemoRenderer, DemoStore};
use crate::gfx::HalfBlocks;

pub(crate) fn demo_app() -> App {
    App::new(
        Box::new(DemoStore::new()),
        Box::new(DemoRenderer::new()),
        Box::new(HalfBlocks::new(None)),
        AppOptions::default(),
    )
    .unwrap()
}

fn r(s: u16, a: u16) -> AyahRef {
    AyahRef::new(s, a)
}

pub(crate) fn key(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::new(code, KeyModifiers::NONE));
}

pub(crate) fn ctrl(app: &mut App, c: char) {
    app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

/// Type characters as key presses.
pub(crate) fn keys(app: &mut App, s: &str) {
    for c in s.chars() {
        key(app, KeyCode::Char(c));
    }
}

fn enter(app: &mut App) {
    key(app, KeyCode::Enter);
}

fn message(app: &App) -> &str {
    app.message.as_ref().map_or("", |m| m.text.as_str())
}

fn is_error(app: &App) -> bool {
    app.message.as_ref().is_some_and(|m| m.error)
}

// -- ayah movement ------------------------------------------------------------

#[test]
fn starts_at_the_first_ayah() {
    let app = demo_app();
    assert_eq!((app.cur, app.page, app.mode), (r(1, 1), 1, Mode::Reader));
    assert!(app.message.is_none());
}

#[test]
fn j_and_k_move_by_ayah() {
    let mut app = demo_app();
    keys(&mut app, "jj");
    assert_eq!(app.cur, r(1, 3));
    keys(&mut app, "k");
    assert_eq!(app.cur, r(1, 2));
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Up);
    assert_eq!(app.cur, r(1, 3));
}

#[test]
fn k_at_the_very_start_stays_put() {
    let mut app = demo_app();
    keys(&mut app, "k");
    assert_eq!((app.cur, app.page), (r(1, 1), 1));
    assert_eq!(message(&app), "first ayah of the mushaf");
    assert!(!is_error(&app));
}

#[test]
fn moving_past_the_last_ayah_of_a_page_turns_it() {
    let mut app = demo_app();
    keys(&mut app, "jjjjjj");
    assert_eq!((app.cur, app.page), (r(1, 7), 1));
    keys(&mut app, "j");
    assert_eq!((app.cur, app.page), (r(2, 1), 2));
    keys(&mut app, "k");
    assert_eq!((app.cur, app.page), (r(1, 7), 1));
}

#[test]
fn the_page_always_follows_the_ayah() {
    let mut app = demo_app();
    let mut last_page = app.page;
    for _ in 0..400 {
        keys(&mut app, "j");
        assert_eq!(app.page, app.store.page_of(app.cur).unwrap());
        assert!(app.page == last_page || app.page == last_page + 1, "page jumped at {}", app.cur);
        last_page = app.page;
    }
    assert!(last_page > 5);
}

#[test]
fn counts_repeat_a_motion() {
    let mut app = demo_app();
    keys(&mut app, "5j");
    assert_eq!(app.cur, r(1, 6));
    keys(&mut app, "12j");
    assert_eq!(app.cur, r(2, 11));
    keys(&mut app, "3k");
    assert_eq!(app.cur, r(2, 8));
    // A count is used once.
    keys(&mut app, "j");
    assert_eq!(app.cur, r(2, 9));
    // 0 does not start a count.
    keys(&mut app, "0j");
    assert_eq!(app.cur, r(2, 10));
}

#[test]
fn j_stops_at_the_end_of_the_mushaf() {
    let mut app = demo_app();
    app.goto(r(12, 110)).unwrap();
    keys(&mut app, "j");
    assert_eq!(app.cur, r(12, 111));
    keys(&mut app, "j");
    assert_eq!(app.cur, r(12, 111));
    assert_eq!(message(&app), "last ayah of the mushaf");
    // A count that overshoots goes as far as it can.
    app.goto(r(12, 100)).unwrap();
    keys(&mut app, "500j");
    assert_eq!(app.cur, r(12, 111));
    app.goto(r(1, 3)).unwrap();
    keys(&mut app, "99k");
    assert_eq!(app.cur, r(1, 1));
}

// -- pages --------------------------------------------------------------------

#[test]
fn h_goes_forward_and_l_goes_back() {
    let mut app = demo_app();
    keys(&mut app, "h");
    assert_eq!((app.page, app.cur), (2, r(2, 1)));
    keys(&mut app, "h");
    assert_eq!(app.page, 3);
    // The selected ayah is one that starts on the new page.
    assert_eq!(app.store.page_of(app.cur).unwrap(), 3);
    keys(&mut app, "l");
    assert_eq!(app.page, 2);
    keys(&mut app, "l");
    assert_eq!((app.page, app.cur), (1, r(1, 1)));
}

#[test]
fn arrows_turn_pages_like_h_and_l() {
    let mut app = demo_app();
    key(&mut app, KeyCode::Left);
    assert_eq!(app.page, 2);
    key(&mut app, KeyCode::Right);
    assert_eq!(app.page, 1);
    key(&mut app, KeyCode::PageDown);
    assert_eq!(app.page, 2);
    key(&mut app, KeyCode::PageUp);
    assert_eq!(app.page, 1);
}

#[test]
fn page_turns_stop_at_both_ends() {
    let mut app = demo_app();
    keys(&mut app, "l");
    assert_eq!(app.page, 1);
    assert_eq!(message(&app), "first page");
    let last = app.info.pages;
    app.goto_page(last).unwrap();
    let at = app.cur;
    keys(&mut app, "h");
    assert_eq!((app.page, app.cur), (last, at));
    assert_eq!(message(&app), "last page");
    // Overshooting with a count lands on the last page.
    app.goto_page(last - 2).unwrap();
    keys(&mut app, "9h");
    assert_eq!(app.page, last);
}

#[test]
fn set_pages_ltr_swaps_h_and_l() {
    let mut app = demo_app();
    keys(&mut app, ":set pages ltr");
    enter(&mut app);
    assert!(app.pages_ltr);
    keys(&mut app, "l");
    assert_eq!(app.page, 2);
    keys(&mut app, "h");
    assert_eq!(app.page, 1);
}

#[test]
fn every_page_can_be_opened() {
    let mut app = demo_app();
    for p in 1..=app.info.pages {
        app.goto_page(p).unwrap();
        assert_eq!(app.page, p);
        assert!(app.exists(app.cur));
    }
    assert!(app.goto_page(0).is_err());
    assert!(app.goto_page(app.info.pages + 1).is_err());
}

// -- surahs -------------------------------------------------------------------

#[test]
fn braces_move_by_surah() {
    let mut app = demo_app();
    app.goto(r(2, 5)).unwrap();
    keys(&mut app, "{");
    assert_eq!(app.cur, r(2, 1));
    keys(&mut app, "{");
    assert_eq!(app.cur, r(1, 1));
    keys(&mut app, "{");
    assert_eq!(app.cur, r(1, 1));
    assert_eq!(message(&app), "first surah");
    keys(&mut app, "}");
    assert_eq!(app.cur, r(2, 1));
    keys(&mut app, "3}");
    assert_eq!(app.cur, r(5, 1));
    assert_eq!(app.page, app.surah(5).unwrap().first_page);
}

#[test]
fn next_surah_stops_at_the_last() {
    let mut app = demo_app();
    app.goto(r(12, 50)).unwrap();
    keys(&mut app, "}");
    assert_eq!(app.cur, r(12, 50));
    assert_eq!(message(&app), "last surah");
    app.goto(r(10, 2)).unwrap();
    keys(&mut app, "9}");
    assert_eq!(app.cur, r(12, 1));
}

#[test]
fn gg_and_g_go_to_the_ends_of_the_surah() {
    let mut app = demo_app();
    app.goto(r(2, 5)).unwrap();
    keys(&mut app, "G");
    assert_eq!(app.cur, r(2, 286));
    keys(&mut app, "gg");
    assert_eq!(app.cur, r(2, 1));
    keys(&mut app, "255G");
    assert_eq!(app.cur, r(2, 255));
    keys(&mut app, "9999G");
    assert_eq!(app.cur, r(2, 286));
    keys(&mut app, "7gg");
    assert_eq!(app.cur, r(2, 7));
    key(&mut app, KeyCode::End);
    assert_eq!(app.cur, r(2, 286));
    key(&mut app, KeyCode::Home);
    assert_eq!(app.cur, r(2, 1));
}

#[test]
fn a_lone_g_is_forgotten() {
    let mut app = demo_app();
    app.goto(r(2, 5)).unwrap();
    keys(&mut app, "g");
    assert_eq!(app.pending, Pending::G);
    keys(&mut app, "j");
    assert_eq!((app.cur, app.pending), (r(2, 6), Pending::None));
    keys(&mut app, "g");
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.pending, Pending::None);
}

// -- history ------------------------------------------------------------------

#[test]
fn ctrl_o_and_ctrl_i_retrace_jumps() {
    let mut app = demo_app();
    keys(&mut app, ":2:255");
    enter(&mut app);
    assert_eq!(app.cur, r(2, 255));
    keys(&mut app, "}");
    assert_eq!(app.cur, r(3, 1));
    ctrl(&mut app, 'o');
    assert_eq!(app.cur, r(2, 255));
    ctrl(&mut app, 'o');
    assert_eq!((app.cur, app.page), (r(1, 1), 1));
    ctrl(&mut app, 'o');
    assert_eq!(app.cur, r(1, 1));
    assert_eq!(message(&app), "no earlier jump");
    ctrl(&mut app, 'i');
    assert_eq!(app.cur, r(2, 255));
    // Terminals send ctrl-i as Tab.
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.cur, r(3, 1));
    key(&mut app, KeyCode::Tab);
    assert_eq!(message(&app), "no later jump");
}

#[test]
fn plain_movement_is_not_a_jump() {
    let mut app = demo_app();
    keys(&mut app, "jjjh");
    assert!(!app.history.can_go_back());
    keys(&mut app, "G");
    assert!(app.history.can_go_back());
}

// -- palette ------------------------------------------------------------------

fn palette(app: &App) -> &Palette {
    match &app.overlay {
        Overlay::Palette(p) => p,
        other => panic!("palette not open: {other:?}"),
    }
}

#[test]
fn palette_jumps_to_an_ayah() {
    let mut app = demo_app();
    keys(&mut app, ":");
    assert_eq!(palette(&app).rows.len(), 12 + crate::jump::COMMANDS.len());
    keys(&mut app, "2:255");
    let p = palette(&app);
    assert_eq!(p.rows.len(), 1);
    assert_eq!(p.rows[0].title, "2:255");
    assert_eq!(p.rows[0].detail, "Al-Baqarah · ayah 255 of 286");
    enter(&mut app);
    assert!(matches!(app.overlay, Overlay::None));
    assert_eq!(app.cur, r(2, 255));
    assert_eq!(app.page, app.store.page_of(r(2, 255)).unwrap());
}

#[test]
fn palette_jumps_to_a_page_and_a_juz() {
    let mut app = demo_app();
    keys(&mut app, ":p 3");
    assert_eq!(palette(&app).rows[0].title, "page 3");
    enter(&mut app);
    assert_eq!(app.page, 3);

    keys(&mut app, ":j 2");
    let row = palette(&app).rows[0].clone();
    assert_eq!(row.title, "juz 2");
    enter(&mut app);
    // The demo starts a juz every 20 pages.
    assert_eq!(app.page, 21);
    assert_eq!(app.ayah_data(app.cur).unwrap().juz, 2);
    // Both are jumps.
    ctrl(&mut app, 'o');
    assert_eq!(app.page, 3);
}

#[test]
fn palette_matches_surah_names_fuzzily() {
    let mut app = demo_app();
    keys(&mut app, ":baq");
    let p = palette(&app);
    assert_eq!(p.rows[0].title, "Al-Baqarah");
    assert_eq!(p.rows[0].number, "2");
    assert_eq!(p.rows[0].meta, "286 ayahs · Medinan");
    enter(&mut app);
    assert_eq!(app.cur, r(2, 1));

    keys(&mut app, ":imran");
    enter(&mut app);
    assert_eq!(app.cur, r(3, 1));

    // By meaning, and by number.
    keys(&mut app, ":cattle");
    enter(&mut app);
    assert_eq!(app.cur, r(6, 1));
    keys(&mut app, ":12");
    assert_eq!(palette(&app).rows[0].title, "Yūsuf");
    enter(&mut app);
    assert_eq!(app.cur, r(12, 1));
}

#[test]
fn palette_selection_moves_and_wraps() {
    let mut app = demo_app();
    keys(&mut app, ":al");
    let n = palette(&app).rows.len();
    assert!(n >= 5);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    assert_eq!(palette(&app).sel, 2);
    key(&mut app, KeyCode::Up);
    assert_eq!(palette(&app).sel, 1);
    let second = palette(&app).rows[1].number.clone();
    enter(&mut app);
    assert_eq!(app.cur.surah.to_string(), second);
    keys(&mut app, ":al");
    key(&mut app, KeyCode::Up);
    assert_eq!(palette(&app).sel, n - 1);
    // Typing resets the selection.
    keys(&mut app, "-");
    assert_eq!(palette(&app).sel, 0);
}

#[test]
fn palette_reports_bad_input_and_does_not_move() {
    for bad in ["2:300", "99", "13:1", "p 9999", "p 0", "j 99", "j 0", "zzzz", "0:1", "2:0"] {
        let mut app = demo_app();
        keys(&mut app, ":");
        keys(&mut app, bad);
        let p = palette(&app);
        assert!(p.rows.is_empty(), "{bad}: {:?}", p.rows);
        assert!(p.error.is_some(), "{bad}");
        enter(&mut app);
        assert_eq!((app.cur, app.page), (r(1, 1), 1), "{bad}");
        assert!(is_error(&app), "{bad}");
    }
    let mut app = demo_app();
    keys(&mut app, ":2:300");
    assert_eq!(palette(&app).error.as_deref(), Some("no ayah 2:300: Al-Baqarah has 286 ayahs"));
}

#[test]
fn palette_runs_commands() {
    let mut app = demo_app();
    keys(&mut app, ":q");
    assert_eq!(palette(&app).rows[0].title, ":q");
    enter(&mut app);
    assert!(app.quit);

    let mut app = demo_app();
    keys(&mut app, ":set theme night");
    enter(&mut app);
    assert_eq!(app.theme, PageTheme::Night);
    keys(&mut app, ":set theme cream");
    enter(&mut app);
    assert_eq!(app.theme, PageTheme::Cream);

    for (typed, kind) in [("kitty", GfxKind::Kitty), ("sixel", GfxKind::Sixel), ("blocks", GfxKind::Blocks), ("text", GfxKind::Text)] {
        keys(&mut app, ":set gfx ");
        keys(&mut app, typed);
        enter(&mut app);
        assert_eq!(app.take_effects(), vec![Effect::SetGfx(kind)]);
    }

    keys(&mut app, ":doctor");
    enter(&mut app);
    assert!(matches!(app.overlay, Overlay::Doctor));
    keys(&mut app, "x");
    assert!(matches!(app.overlay, Overlay::None));
    assert!(!app.quit);
}

#[test]
fn palette_offers_completions_for_commands() {
    let mut app = demo_app();
    keys(&mut app, ":set");
    let titles: Vec<String> = palette(&app).rows.iter().map(|r| r.title.clone()).collect();
    assert!(titles.contains(&":set gfx kitty".to_string()), "{titles:?}");
    assert!(titles.contains(&":set theme night".to_string()));
    assert!(palette(&app).rows.iter().all(|r| r.section == Section::Commands));
    keys(&mut app, " gfx x");
    assert!(palette(&app).rows.is_empty());
    assert!(palette(&app).error.as_deref().unwrap().contains("unknown renderer"));
    enter(&mut app);
    assert!(app.take_effects().is_empty());
}

#[test]
fn palette_closes_on_esc_and_on_backspace_when_empty() {
    let mut app = demo_app();
    keys(&mut app, ":ab");
    key(&mut app, KeyCode::Backspace);
    key(&mut app, KeyCode::Backspace);
    assert!(matches!(app.overlay, Overlay::Palette(_)));
    key(&mut app, KeyCode::Backspace);
    assert!(matches!(app.overlay, Overlay::None));
    keys(&mut app, ":2:255");
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.overlay, Overlay::None));
    assert_eq!(app.cur, r(1, 1));
    // Keys typed in the palette are not commands: q must not quit.
    keys(&mut app, ":qj");
    assert!(!app.quit);
    ctrl(&mut app, 'u');
    assert_eq!(palette(&app).input, "");
}

#[test]
fn palette_slash_starts_a_search() {
    let mut app = demo_app();
    keys(&mut app, ":/merciful");
    assert_eq!(palette(&app).rows[0].detail, "search text");
    enter(&mut app);
    assert_eq!(app.mode, Mode::Search);
    assert_eq!(app.search.query, "merciful");
    assert_eq!(app.search.hits.len(), 2);
    assert!(!app.search.editing);
}

// -- marks, clipboard, view -----------------------------------------------------

#[test]
fn marks_are_set_and_jumped_to() {
    let mut app = demo_app();
    app.goto(r(2, 255)).unwrap();
    keys(&mut app, "m");
    assert_eq!(app.pending, Pending::Mark);
    keys(&mut app, "a");
    assert_eq!(app.marks.get(&'a'), Some(&r(2, 255)));
    assert_eq!(app.take_effects(), vec![Effect::Save]);
    assert_eq!(message(&app), "marked 2:255 as a");

    app.goto(r(5, 3)).unwrap();
    keys(&mut app, "mB");
    keys(&mut app, "'");
    assert!(matches!(app.overlay, Overlay::Marks { .. }));
    keys(&mut app, "a");
    assert!(matches!(app.overlay, Overlay::None));
    assert_eq!(app.cur, r(2, 255));
    // Jumping to a mark is a jump.
    ctrl(&mut app, 'o');
    assert_eq!(app.cur, r(5, 3));
    // '' goes back as well.
    keys(&mut app, "'a");
    keys(&mut app, "''");
    assert_eq!(app.cur, r(5, 3));
}

#[test]
fn marks_edge_cases() {
    let mut app = demo_app();
    keys(&mut app, "'");
    assert!(matches!(app.overlay, Overlay::None));
    assert!(message(&app).starts_with("no marks yet"));
    // m then a non-letter cancels.
    keys(&mut app, "m1");
    assert!(app.marks.is_empty());
    assert_eq!(message(&app), "mark cancelled");
    assert_eq!(app.count, None);
    keys(&mut app, "ma");
    keys(&mut app, "'z");
    assert_eq!(message(&app), "no mark z");
    // Remove from the list.
    keys(&mut app, "'");
    key(&mut app, KeyCode::Backspace);
    assert!(app.marks.is_empty());
    assert!(matches!(app.overlay, Overlay::None));
    // Enter jumps to the selected mark.
    app.goto(r(3, 3)).unwrap();
    keys(&mut app, "mc");
    app.goto(r(1, 1)).unwrap();
    keys(&mut app, "'");
    enter(&mut app);
    assert_eq!(app.cur, r(3, 3));
}

#[test]
fn y_copies_the_reference_and_big_y_the_text() {
    let mut app = demo_app();
    app.goto(r(1, 5)).unwrap();
    keys(&mut app, "y");
    assert_eq!(app.take_effects(), vec![Effect::Copy("1:5".to_string())]);
    keys(&mut app, "Y");
    let text = app.store.ayah(r(1, 5)).unwrap().text;
    assert_eq!(app.take_effects(), vec![Effect::Copy(text)]);
}

#[test]
fn theme_and_size_keys() {
    let mut app = demo_app();
    keys(&mut app, "c");
    assert_eq!(app.theme, PageTheme::Night);
    keys(&mut app, "c");
    assert_eq!(app.theme, PageTheme::Cream);
    keys(&mut app, "++");
    assert_eq!(app.scale, 2);
    keys(&mut app, "---");
    assert_eq!(app.scale, -1);
    for _ in 0..20 {
        keys(&mut app, "+");
    }
    assert_eq!(app.scale, SCALE_MAX);
    for _ in 0..30 {
        keys(&mut app, "-");
    }
    assert_eq!(app.scale, SCALE_MIN);
    assert!(app.zoom() < 1.0);
}

#[test]
fn saved_state_round_trips_through_a_new_app() {
    let mut app = demo_app();
    app.goto(r(3, 7)).unwrap();
    keys(&mut app, "mac+");
    let saved = app.saved();
    let again = App::new(
        Box::new(DemoStore::new()),
        Box::new(DemoRenderer::new()),
        Box::new(HalfBlocks::new(None)),
        AppOptions { saved: saved.clone(), ..Default::default() },
    )
    .unwrap();
    assert_eq!(again.cur, r(3, 7));
    assert_eq!(again.theme, PageTheme::Night);
    assert_eq!(again.scale, 1);
    assert_eq!(again.marks.get(&'a'), Some(&r(3, 7)));
    assert_eq!(again.saved(), saved);
}

#[test]
fn start_options_and_stale_saved_positions() {
    let open = |opts: AppOptions| {
        App::new(Box::new(DemoStore::new()), Box::new(DemoRenderer::new()), Box::new(HalfBlocks::new(None)), opts).unwrap()
    };
    let app = open(AppOptions { start: Some(Start::Ayah(r(2, 255))), ..Default::default() });
    assert_eq!(app.cur, r(2, 255));
    let app = open(AppOptions { start: Some(Start::Page(4)), ..Default::default() });
    assert_eq!(app.page, 4);
    // A bad start is reported and the app still opens.
    let app = open(AppOptions { start: Some(Start::Ayah(r(99, 1))), ..Default::default() });
    assert_eq!(app.cur, r(1, 1));
    assert!(is_error(&app));
    let app = open(AppOptions { start: Some(Start::Page(9999)), ..Default::default() });
    assert_eq!(app.page, 1);
    assert!(is_error(&app));
    // A saved position that no longer exists is dropped quietly.
    let saved = Saved { last: Some(r(114, 6)), ..Default::default() };
    let app = open(AppOptions { saved, ..Default::default() });
    assert_eq!(app.cur, r(1, 1));
    assert!(app.message.is_none());
    // The command line wins over the saved position.
    let saved = Saved { last: Some(r(3, 3)), ..Default::default() };
    let app = open(AppOptions { saved, start: Some(Start::Ayah(r(2, 2))), ..Default::default() });
    assert_eq!(app.cur, r(2, 2));
}

// -- study --------------------------------------------------------------------

#[test]
fn v_toggles_study_and_w_b_move_by_word() {
    let mut app = demo_app();
    app.goto(r(1, 5)).unwrap();
    keys(&mut app, "w");
    assert_eq!(app.word, 0, "w does nothing in the page view");
    keys(&mut app, "v");
    assert_eq!(app.mode, Mode::Study);
    keys(&mut app, "ww");
    assert_eq!(app.word, 2);
    keys(&mut app, "b");
    assert_eq!(app.word, 1);
    // Past the last word: on to the next ayah.
    keys(&mut app, "www");
    assert_eq!((app.cur, app.word), (r(1, 6), 0));
    // Before the first word: the last word of the previous ayah.
    keys(&mut app, "b");
    assert_eq!((app.cur, app.word), (r(1, 5), 3));
    // Moving by ayah resets the word.
    keys(&mut app, "j");
    assert_eq!((app.cur, app.word), (r(1, 6), 0));
    keys(&mut app, "v");
    assert_eq!(app.mode, Mode::Reader);
}

#[test]
fn word_motion_stops_at_the_ends() {
    let mut app = demo_app();
    keys(&mut app, "vb");
    assert_eq!((app.cur, app.word), (r(1, 1), 0));
    app.goto(r(12, 111)).unwrap();
    keys(&mut app, "999w");
    assert_eq!(app.cur, r(12, 111));
    let last = app.word_count(r(12, 111)) - 1;
    assert_eq!(app.word, last);
}

// -- search -------------------------------------------------------------------

#[test]
fn search_finds_and_opens_results() {
    let mut app = demo_app();
    app.goto(r(2, 10)).unwrap();
    keys(&mut app, "/");
    assert_eq!(app.mode, Mode::Search);
    assert!(app.search.editing);
    keys(&mut app, "beneficent");
    // Results arrive as the query is typed.
    assert_eq!(app.search.hits.iter().map(|h| h.at).collect::<Vec<_>>(), vec![r(1, 1), r(1, 3)]);
    enter(&mut app);
    assert!(!app.search.editing);
    keys(&mut app, "j");
    assert_eq!(app.search.sel, 1);
    keys(&mut app, "j");
    assert_eq!(app.search.sel, 1, "clamped at the last result");
    assert_eq!(app.target_ayah(), r(1, 3));
    enter(&mut app);
    assert_eq!((app.mode, app.cur), (Mode::Reader, r(1, 3)));
    // Opening a result is a jump.
    ctrl(&mut app, 'o');
    assert_eq!(app.cur, r(2, 10));
}

#[test]
fn n_and_big_n_walk_the_matches() {
    let mut app = demo_app();
    keys(&mut app, "n");
    assert!(message(&app).starts_with("nothing searched yet"));
    keys(&mut app, "/beneficent");
    enter(&mut app);
    enter(&mut app);
    assert_eq!(app.cur, r(1, 1));
    keys(&mut app, "n");
    assert_eq!(app.cur, r(1, 3));
    assert_eq!(message(&app), "match 2 of 2");
    keys(&mut app, "n");
    assert_eq!(app.cur, r(1, 1), "wraps around");
    keys(&mut app, "N");
    assert_eq!(app.cur, r(1, 3));
    // From somewhere else, n finds the next match after the cursor.
    app.goto(r(1, 2)).unwrap();
    keys(&mut app, "n");
    assert_eq!(app.cur, r(1, 3));
    app.goto(r(1, 2)).unwrap();
    keys(&mut app, "N");
    assert_eq!(app.cur, r(1, 1));
}

#[test]
fn tab_switches_scope_and_esc_goes_back() {
    let mut app = demo_app();
    keys(&mut app, "v/");
    keys(&mut app, "lorem");
    assert!(app.search.hits.len() > 10);
    assert_eq!(app.search.scope, SearchScope::Translation);
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.search.scope, SearchScope::Arabic);
    assert!(!app.search.hits.is_empty());
    assert_eq!(app.search.ran, Some(("lorem".to_string(), SearchScope::Arabic)));
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.mode, Mode::Study, "esc returns to the screen search was opened from");
}

#[test]
fn search_with_no_match_says_so() {
    let mut app = demo_app();
    keys(&mut app, "/qqqqq");
    enter(&mut app);
    assert!(app.search.editing);
    assert_eq!(message(&app), "no match for \"qqqqq\"");
    // Empty query + Enter leaves the search.
    ctrl(&mut app, 'u');
    enter(&mut app);
    assert_eq!(app.mode, Mode::Reader);
}

#[test]
fn search_results_can_be_marked_copied_and_opened_in_study() {
    let mut app = demo_app();
    keys(&mut app, "/beneficent");
    enter(&mut app);
    keys(&mut app, "jy");
    assert_eq!(app.take_effects(), vec![Effect::Copy("1:3".to_string())]);
    keys(&mut app, "ms");
    assert_eq!(app.marks.get(&'s'), Some(&r(1, 3)));
    keys(&mut app, "v");
    assert_eq!((app.mode, app.cur), (Mode::Study, r(1, 3)));
    // q in the result list leaves the search, not the app.
    keys(&mut app, "/beneficent");
    enter(&mut app);
    keys(&mut app, "q");
    assert!(!app.quit);
    assert_eq!(app.mode, Mode::Study);
}

// -- overlays and misc -----------------------------------------------------------

#[test]
fn help_opens_filters_and_closes() {
    let mut app = demo_app();
    keys(&mut app, "?");
    assert!(matches!(app.overlay, Overlay::Help(_)));
    keys(&mut app, "/page");
    match &app.overlay {
        Overlay::Help(h) => assert_eq!((h.filter.as_str(), h.filtering), ("page", true)),
        other => panic!("{other:?}"),
    }
    // q while filtering is text, not quit.
    keys(&mut app, "q");
    assert!(!app.quit);
    key(&mut app, KeyCode::Esc);
    match &app.overlay {
        Overlay::Help(h) => assert_eq!((h.filter.as_str(), h.filtering), ("", false)),
        other => panic!("{other:?}"),
    }
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.overlay, Overlay::None));
    assert_eq!(app.cur, r(1, 1));
}

#[test]
fn q_and_ctrl_c_quit() {
    let mut app = demo_app();
    keys(&mut app, "q");
    assert!(app.quit);
    let mut app = demo_app();
    keys(&mut app, ":");
    ctrl(&mut app, 'c');
    assert!(app.quit);
}

#[test]
fn key_releases_are_ignored() {
    let mut app = demo_app();
    let release = KeyEvent {
        code: KeyCode::Char('j'),
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Release,
        state: KeyEventState::NONE,
    };
    app.handle(&Event::Key(release));
    assert_eq!(app.cur, r(1, 1));
    app.handle(&Event::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE)));
    assert_eq!(app.cur, r(1, 2));
    app.handle(&Event::FocusGained);
    assert_eq!(app.cur, r(1, 2));
}

#[test]
fn keys_for_features_not_built_say_so() {
    let mut app = demo_app();
    {
        let k = '*';
        keys(&mut app, &k.to_string());
        assert!(message(&app).contains("not part of this build"), "{k:?}: {}", message(&app));
        assert_eq!(app.cur, r(1, 1));
    }
}

#[test]
fn titles_follow_the_screen() {
    let mut app = demo_app();
    assert_eq!(app.title(), "quran-tty — Al-Fātiḥah · page 1");
    keys(&mut app, "v");
    assert_eq!(app.title(), "quran-tty — Al-Fātiḥah · study");
    keys(&mut app, ":");
    assert_eq!(app.title(), "quran-tty — jump");
}

// -- comparing translations ---------------------------------------------------

use crate::demo::{DEMO_TRANSLATION, DEMO_TRANSLATION_B};
use crate::translations::CatalogueItem;

fn catalogue_item(id: u32, name: &str, language: &str) -> CatalogueItem {
    CatalogueItem { resource_id: id, name: name.into(), author: format!("{name} author"), language: language.into() }
}

/// One line per ayah of the demo mushaf.
fn demo_texts(app: &App, tag: &str) -> Vec<String> {
    let count: usize = app.surahs.iter().map(|s| s.ayah_count as usize).sum();
    (1..=count).map(|n| format!("{tag} line {n}")).collect()
}

#[test]
fn t_opens_compare_and_esc_returns_to_where_it_came_from() {
    let mut app = demo_app();
    assert_eq!(app.translations.len(), 2);
    assert_eq!(app.primary.as_deref(), Some(DEMO_TRANSLATION));
    keys(&mut app, "T");
    assert_eq!(app.mode, Mode::Compare);
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.mode, Mode::Reader);
    // From the study view it goes back to the study view.
    keys(&mut app, "vT");
    assert_eq!(app.mode, Mode::Compare);
    keys(&mut app, "T");
    assert_eq!(app.mode, Mode::Study);
}

#[test]
fn compare_moves_between_translations_and_ayahs() {
    let mut app = demo_app();
    keys(&mut app, "T");
    assert_eq!(app.compare_sel, 0);
    keys(&mut app, "j");
    assert_eq!(app.compare_sel, 1);
    keys(&mut app, "jjj");
    assert_eq!(app.compare_sel, 1, "stops at the last translation");
    keys(&mut app, "k");
    assert_eq!(app.compare_sel, 0);
    // J and K move the ayah, not the list.
    keys(&mut app, "JJ");
    assert_eq!(app.cur, r(1, 3));
    keys(&mut app, "K");
    assert_eq!((app.cur, app.compare_sel), (r(1, 2), 0));
    // Keys shared with the other views still work from here.
    keys(&mut app, ":");
    assert!(matches!(app.overlay, Overlay::Palette(_)));
}

#[test]
fn x_hides_and_shows_and_p_changes_the_primary() {
    let mut app = demo_app();
    keys(&mut app, "Tj");
    keys(&mut app, "x");
    assert!(app.hidden.contains(DEMO_TRANSLATION_B));
    assert_eq!(app.shown_translations().len(), 1);
    assert!(app.take_effects().contains(&Effect::Save));

    // Making it primary shows it again and changes the reader's text.
    let before = app.ayah_data(r(1, 5)).unwrap().translation.clone();
    keys(&mut app, "P");
    assert_eq!(app.primary.as_deref(), Some(DEMO_TRANSLATION_B));
    assert!(!app.hidden.contains(DEMO_TRANSLATION_B));
    let after = app.ayah_data(r(1, 5)).unwrap().translation.clone();
    assert_ne!(before, after);
    assert_eq!(after.as_deref(), Some("Demo B, a second wording for 1:5."));
    assert!(message(&app).contains("Demo B"));
    // It is saved and restored.
    let saved = app.saved();
    assert_eq!(saved.translation.as_deref(), Some(DEMO_TRANSLATION_B));
    let again = App::new(
        Box::new(DemoStore::new()),
        Box::new(DemoRenderer::new()),
        Box::new(HalfBlocks::new(None)),
        AppOptions { saved, ..Default::default() },
    )
    .unwrap();
    assert_eq!(again.primary.as_deref(), Some(DEMO_TRANSLATION_B));
}

#[test]
fn a_saved_translation_that_is_gone_falls_back_quietly() {
    let saved = crate::persist::Saved { translation: Some("qc.999".into()), hidden: vec!["qc.999".into()], ..Default::default() };
    let app = App::new(
        Box::new(DemoStore::new()),
        Box::new(DemoRenderer::new()),
        Box::new(HalfBlocks::new(None)),
        AppOptions { saved, ..Default::default() },
    )
    .unwrap();
    assert_eq!(app.primary.as_deref(), Some(DEMO_TRANSLATION));
    assert!(app.hidden.is_empty(), "ids of translations that are gone are dropped");
}

#[test]
fn adding_a_translation_goes_through_the_catalogue() {
    let mut app = demo_app();
    keys(&mut app, "Ta");
    assert!(matches!(&app.overlay, Overlay::Catalogue(c) if c.status == CatalogueStatus::Loading));
    assert_eq!(app.take_effects(), vec![Effect::FetchCatalogue]);

    // The list arrives; typing filters it.
    let items = vec![
        catalogue_item(20, "Saheeh International", "english"),
        catalogue_item(32, "Abubakar Gumi", "hausa"),
        catalogue_item(125, "Mikael Aykyuni", "yoruba"),
    ];
    app.catalogue_loaded(Ok(items.clone()));
    keys(&mut app, "hau");
    let Overlay::Catalogue(c) = &app.overlay else { panic!("catalogue closed") };
    assert_eq!(c.visible().iter().map(|i| i.resource_id).collect::<Vec<_>>(), vec![32]);

    // Enter asks for the text.
    enter(&mut app);
    assert!(matches!(&app.overlay, Overlay::Catalogue(c) if matches!(c.status, CatalogueStatus::Installing(_))));
    assert_eq!(app.take_effects(), vec![Effect::FetchTranslation(items[1].clone())]);

    // The text arrives: installed, selected, popup closed.
    let texts = demo_texts(&app, "Hausa");
    app.translation_fetched(&items[1], Ok(texts));
    assert!(matches!(app.overlay, Overlay::None));
    assert_eq!(app.translations.len(), 3);
    assert_eq!(app.translations[app.compare_sel].id, "qc.32");
    assert_eq!(app.store().translation_text("qc.32", r(1, 1)).unwrap().as_deref(), Some("Hausa line 1"));
    assert!(message(&app).contains("added Abubakar Gumi"));

    // Adding it again is refused politely.
    keys(&mut app, "a");
    app.take_effects();
    app.catalogue_loaded(Ok(items.clone()));
    keys(&mut app, "hau");
    enter(&mut app);
    assert!(message(&app).contains("already installed"));
    assert!(app.take_effects().is_empty());
}

#[test]
fn failures_while_adding_are_reported_and_leave_things_as_they_were() {
    let mut app = demo_app();
    keys(&mut app, "Ta");
    app.catalogue_loaded(Err(anyhow::anyhow!("no network")));
    assert!(matches!(&app.overlay, Overlay::Catalogue(c) if matches!(&c.status, CatalogueStatus::Failed(e) if e.contains("no network"))));
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.overlay, Overlay::None));

    // A translation with the wrong number of ayahs is not stored.
    keys(&mut app, "a");
    let item = catalogue_item(7, "Short", "english");
    app.catalogue_loaded(Ok(vec![item.clone()]));
    enter(&mut app);
    app.translation_fetched(&item, Ok(vec!["only one".to_string()]));
    assert!(is_error(&app), "{}", message(&app));
    assert!(message(&app).contains("could not add Short"));
    assert_eq!(app.translations.len(), 2);
    assert!(matches!(&app.overlay, Overlay::Catalogue(c) if c.status == CatalogueStatus::Ready));
}

#[test]
fn removing_needs_d_twice_and_spares_built_ins() {
    let mut app = demo_app();
    keys(&mut app, "T");
    keys(&mut app, "d");
    assert!(message(&app).contains("built in"));
    assert_eq!(app.translations.len(), 2);

    let item = catalogue_item(20, "Saheeh", "english");
    let texts = demo_texts(&app, "S");
    app.translation_fetched(&item, Ok(texts));
    keys(&mut app, "P");
    assert_eq!(app.primary.as_deref(), Some("qc.20"));
    keys(&mut app, "d");
    assert!(message(&app).contains("press d again"));
    assert_eq!(app.translations.len(), 3);
    // Any other key cancels.
    keys(&mut app, "k");
    keys(&mut app, "j");
    keys(&mut app, "d");
    assert!(message(&app).contains("press d again"));
    keys(&mut app, "d");
    assert_eq!(app.translations.len(), 2);
    assert_eq!(app.primary.as_deref(), Some(DEMO_TRANSLATION), "the primary falls back when it is removed");
}

#[test]
fn the_translation_command_opens_compare_and_the_catalogue() {
    let mut app = demo_app();
    keys(&mut app, ":translation");
    enter(&mut app);
    assert_eq!(app.mode, Mode::Compare);
    assert!(matches!(app.overlay, Overlay::None));
    key(&mut app, KeyCode::Esc);
    keys(&mut app, ":translation add");
    enter(&mut app);
    assert_eq!(app.mode, Mode::Compare);
    assert!(matches!(app.overlay, Overlay::Catalogue(_)));
    assert_eq!(app.take_effects(), vec![Effect::FetchCatalogue]);
}

// -- listening ----------------------------------------------------------------

use crate::listen::Segment;

fn seg(word: u16, start_ms: u32, end_ms: u32) -> Segment {
    Segment { word, last: word, start_ms, end_ms }
}

/// Segments for the four words of 1:5.
fn four_words() -> Vec<Segment> {
    vec![seg(1, 30, 970), seg(2, 980, 1710), seg(3, 1720, 2870), seg(4, 2880, 6290)]
}

/// Press space on `at` and answer the play request as `main` would.
fn start(app: &mut App, at: AyahRef) {
    app.goto(at).unwrap();
    app.take_effects();
    keys(app, " ");
    assert_eq!(app.listen.state, PlayState::Starting);
    assert_eq!(app.take_effects(), vec![Effect::PlayAyah { recitation: 7, at }]);
    app.audio_started(at, four_words(), Some(6), "test".into());
    assert_eq!(app.listen.state, PlayState::Playing);
}

#[test]
fn space_plays_pauses_and_resumes() {
    let mut app = demo_app();
    start(&mut app, r(1, 5));
    keys(&mut app, " ");
    assert_eq!(app.listen.state, PlayState::Paused);
    assert_eq!(app.take_effects(), vec![Effect::PauseAudio]);
    keys(&mut app, " ");
    assert_eq!(app.listen.state, PlayState::Playing);
    assert_eq!(app.take_effects(), vec![Effect::ResumeAudio]);
    // A second space while the file is still being fetched does nothing.
    let mut app = demo_app();
    keys(&mut app, "  ");
    assert_eq!(app.take_effects().len(), 1);
}

#[test]
fn the_word_cursor_follows_the_recitation() {
    let mut app = demo_app();
    start(&mut app, r(1, 5));
    assert!(!app.audio_tick(10), "before the first word nothing changes");
    assert_eq!(app.spoken_position(), None);
    assert!(app.audio_tick(1000), "a new word is a change worth drawing");
    assert_eq!((app.spoken_position(), app.word), (Some(2), 1));
    assert!(!app.audio_tick(1100), "the same word and second: nothing to draw");
    assert!(app.audio_tick(3000));
    assert_eq!(app.word, 3);
    // The word's id is that of the fourth word of 1:5.
    let id = app.spoken_word_id().unwrap();
    let words = app.words_of(r(1, 5)).unwrap();
    assert_eq!(words.iter().find(|w| w.word.id == id).unwrap().word.position, 4);
    // The status bar says what plays.
    let label = app.listen_label().unwrap();
    assert!(label.starts_with("▶ 1:5 · 0:03 / 0:06 · Mishari"), "{label}");
}

#[test]
fn the_end_of_an_ayah_moves_on_to_the_next() {
    let mut app = demo_app();
    start(&mut app, r(1, 5));
    app.audio_finished();
    assert_eq!(app.cur, r(1, 6), "the reader follows the recitation");
    assert_eq!(app.listen.state, PlayState::Starting);
    assert_eq!(app.take_effects(), vec![Effect::PlayAyah { recitation: 7, at: r(1, 6) }]);
    // Across a surah boundary too.
    app.audio_started(r(1, 6), vec![], None, "test".into());
    app.audio_finished();
    app.audio_started(r(1, 7), vec![], None, "test".into());
    app.audio_finished();
    assert_eq!(app.cur, r(2, 1));
    assert_eq!(app.listen.at, r(2, 1));
}

#[test]
fn repeat_plays_the_same_ayah_again() {
    let mut app = demo_app();
    start(&mut app, r(1, 5));
    keys(&mut app, "R");
    assert_eq!(app.listen.repeat, Repeat::Ayah);
    assert!(app.listen_label().unwrap().ends_with("repeat ayah"));
    app.audio_finished();
    assert_eq!(app.cur, r(1, 5));
    assert_eq!(app.take_effects(), vec![Effect::PlayAyah { recitation: 7, at: r(1, 5) }]);
    keys(&mut app, "R");
    assert_eq!(app.listen.repeat, Repeat::Off);
}

#[test]
fn moving_while_playing_takes_the_recitation_along() {
    let mut app = demo_app();
    start(&mut app, r(1, 2));
    keys(&mut app, "j");
    assert_eq!(app.cur, r(1, 3));
    assert_eq!(app.listen.at, r(1, 3));
    assert_eq!(app.take_effects(), vec![Effect::PlayAyah { recitation: 7, at: r(1, 3) }]);
    // A late answer for the ayah left behind is ignored.
    app.audio_started(r(1, 2), four_words(), Some(6), "test".into());
    assert_eq!(app.listen.state, PlayState::Starting);
    app.audio_started(r(1, 3), four_words(), Some(6), "test".into());
    assert_eq!(app.listen.state, PlayState::Playing);

    // Moving while paused stops; space then starts at the new place.
    keys(&mut app, " ");
    app.take_effects();
    keys(&mut app, "j");
    assert_eq!(app.listen.state, PlayState::Stopped);
    assert_eq!(app.take_effects(), vec![Effect::StopAudio]);
    assert_eq!(app.listen_label(), None);
}

#[test]
fn the_last_ayah_ends_the_recitation() {
    let mut app = demo_app();
    let last = app.surahs.last().map(|s| r(s.number, s.ayah_count)).unwrap();
    start(&mut app, last);
    app.audio_finished();
    assert_eq!(app.listen.state, PlayState::Stopped);
    assert_eq!(app.take_effects(), vec![Effect::StopAudio]);
    assert!(message(&app).contains("end of the mushaf"));
}

#[test]
fn a_playback_failure_stops_and_says_why() {
    let mut app = demo_app();
    keys(&mut app, " ");
    app.audio_failed("neither mpv nor ffplay found");
    assert_eq!(app.listen.state, PlayState::Stopped);
    assert!(is_error(&app));
    assert!(message(&app).contains("cannot play 1:1: neither mpv nor ffplay found"));
    // Ticks and endings that arrive afterwards change nothing.
    assert!(!app.audio_tick(500));
    app.audio_finished();
    assert_eq!(app.cur, r(1, 1));
}

#[test]
fn choosing_a_reciter_is_remembered_and_restarts_what_plays() {
    use crate::listen::Reciter;
    let mut app = demo_app();
    start(&mut app, r(1, 5));
    keys(&mut app, ":reciter");
    enter(&mut app);
    assert!(matches!(&app.overlay, Overlay::Reciters(r) if r.loaded.is_none()));
    assert_eq!(app.take_effects(), vec![Effect::FetchReciters]);
    app.reciters_loaded(Ok(vec![
        Reciter { id: 2, name: "AbdulBaset AbdulSamad".into(), style: Some("Murattal".into()) },
        Reciter { id: 7, name: "Mishari Rashid al-`Afasy".into(), style: None },
    ]));
    // The cursor starts on the reciter in use.
    assert!(matches!(&app.overlay, Overlay::Reciters(r) if r.sel == 1));
    key(&mut app, KeyCode::Up);
    enter(&mut app);
    assert!(matches!(app.overlay, Overlay::None));
    assert_eq!(app.listen.reciter, (2, "AbdulBaset AbdulSamad · Murattal".to_string()));
    let effects = app.take_effects();
    assert!(effects.contains(&Effect::Save));
    assert!(effects.contains(&Effect::PlayAyah { recitation: 2, at: r(1, 5) }), "{effects:?}");
    // Saved and restored.
    let saved = app.saved();
    assert_eq!(saved.reciter, Some((2, "AbdulBaset AbdulSamad · Murattal".to_string())));
    let again = App::new(
        Box::new(DemoStore::new()),
        Box::new(DemoRenderer::new()),
        Box::new(HalfBlocks::new(None)),
        AppOptions { saved, ..Default::default() },
    )
    .unwrap();
    assert_eq!(again.listen.reciter.0, 2);

    // A list that cannot be fetched says so.
    let mut app = demo_app();
    keys(&mut app, ":reciter");
    enter(&mut app);
    app.reciters_loaded(Err(anyhow::anyhow!("offline")));
    assert!(matches!(&app.overlay, Overlay::Reciters(r) if matches!(&r.loaded, Some(Err(e)) if e.contains("offline"))));
}

// -- reciting -----------------------------------------------------------------

use crate::recite::{Event as Heard, Place, Verdict};

fn heard_at(place: Place, s: u16, a: u16, word: u16) -> Heard {
    Heard::Position { place, at: r(s, a), word }
}

fn check(id: &str, verdict: Verdict, class: &str, s: u16, a: u16, word: u16) -> Heard {
    Heard::Check { id: id.into(), verdict, class: class.into(), at: r(s, a), word }
}

/// `r` pressed and the recogniser loaded.
fn reciting_app() -> App {
    let mut app = demo_app();
    keys(&mut app, "r");
    assert_eq!(app.take_effects(), vec![Effect::StartRecite { passage: None }]);
    app.recite_started("test mic".into());
    app.recite_event(Heard::Ready { model: "m".into() });
    app
}

#[test]
fn r_starts_listening_and_shows_how_loading_goes() {
    let mut app = demo_app();
    keys(&mut app, "r");
    assert_eq!(app.recite.state, ReciteState::Starting);
    assert_eq!(app.take_effects(), vec![Effect::StartRecite { passage: None }]);
    assert_eq!(app.recite_label().unwrap(), "… loading the recogniser");
    app.recite_event(Heard::Progress { stage: "model".into(), fraction: 0.4 });
    assert_eq!(app.recite_label().unwrap(), "… fetching the model 40%");
    app.recite_event(Heard::Progress { stage: "warmup".into(), fraction: 0.5 });
    assert_eq!(app.recite_label().unwrap(), "… loading the recogniser");
    // A position before the recogniser says it is ready is not acted on.
    app.recite_event(heard_at(Place::Locked, 2, 3, 1));
    assert_eq!(app.cur, r(1, 1));
    app.recite_event(Heard::Ready { model: "m".into() });
    assert_eq!(app.recite.state, ReciteState::Listening);
    assert!(app.recite_label().unwrap().starts_with("● listening"));
}

#[test]
fn being_found_jumps_and_then_the_page_follows() {
    let mut app = reciting_app();
    app.recite_event(heard_at(Place::Acquiring, 0, 0, 0));
    assert_eq!((app.cur, app.recite.state), (r(1, 1), ReciteState::Listening));

    // Found: a jump, so ctrl-o goes back to where the reader was.
    app.recite_event(heard_at(Place::Locked, 2, 3, 2));
    assert_eq!((app.cur, app.recite.state), (r(2, 3), ReciteState::Following));
    assert_eq!(app.word, 1, "the word cursor is on the word heard");
    assert_eq!(app.recite_label().unwrap(), "● following 2:3 · word 2");
    let page = app.page;
    assert_eq!(page, app.ayah_data(r(2, 3)).unwrap().page);
    assert!(app.spoken_word_id().is_some(), "the word is marked on the page");

    // On to the next ayah: followed, but not another history entry.
    app.recite_event(heard_at(Place::Locked, 2, 4, 1));
    assert_eq!(app.cur, r(2, 4));
    ctrl(&mut app, 'o');
    assert_eq!(app.cur, r(1, 1), "one jump back returns to the start");
}

#[test]
fn unsure_or_lost_does_not_move_the_page() {
    let mut app = reciting_app();
    app.recite_event(heard_at(Place::Locked, 2, 3, 2));
    app.recite_event(heard_at(Place::Ambiguous, 3, 1, 1));
    assert_eq!((app.cur, app.recite.state), (r(2, 3), ReciteState::Following));
    app.recite_event(heard_at(Place::Acquiring, 0, 0, 0));
    assert_eq!(app.recite.state, ReciteState::Following, "found once, a pause is not starting over");
    app.recite_event(heard_at(Place::Lost, 0, 0, 0));
    assert_eq!((app.cur, app.recite.state), (r(2, 3), ReciteState::Lost));
    assert_eq!(app.spoken_word_id(), None, "no word is marked while lost");
    assert!(app.recite_label().unwrap().contains("lost the place"));
    // An ayah the mushaf does not have is reported, not followed.
    app.recite_event(heard_at(Place::Locked, 200, 1, 1));
    assert!(is_error(&app));
    assert_eq!(app.cur, r(2, 3));
}

#[test]
fn mistakes_are_suspected_confirmed_and_withdrawn() {
    let mut app = reciting_app();
    app.recite_event(heard_at(Place::Locked, 1, 2, 1));
    app.recite_event(check("a", Verdict::Suspected, "wrong_word", 1, 2, 2));
    assert_eq!(app.recite.mistakes.len(), 1);
    assert!(!app.recite.mistakes[0].confirmed);
    assert_eq!(app.recite.mistakes[0].word_ids.len(), 1);
    assert_eq!(app.recite.confirmed(), 0);
    assert!(!app.recite_label().unwrap().contains("mistake"));

    app.recite_event(check("a", Verdict::Confirmed, "wrong_word", 1, 2, 2));
    assert_eq!(app.recite.mistakes.len(), 1, "the same finding, now confirmed");
    assert!(app.recite.mistakes[0].confirmed);
    assert!(app.recite_label().unwrap().ends_with("· 1 mistake"));
    assert_eq!(app.recite.mistakes[0].label(), "wrong word");

    // The reciter went back and said it right.
    app.recite_event(check("b", Verdict::Suspected, "omitted_word", 1, 2, 3));
    app.recite_event(check("b", Verdict::Resolved, "omitted_word", 1, 2, 3));
    assert_eq!(app.recite.mistakes.len(), 1);

    // A skipped passage marks the rest of that ayah.
    app.recite_event(check("c", Verdict::Confirmed, "skipped_passage", 1, 3, 1));
    let words = app.word_count(r(1, 3));
    assert!(words > 1);
    assert_eq!(app.recite.mistakes[1].word_ids.len(), words);
    assert_eq!(app.recite.mistakes[1].label(), "skipped");
    assert!(app.recite_label().unwrap().ends_with("· 2 mistakes"));
}

#[test]
fn r_again_stops_and_the_summary_stays() {
    let mut app = reciting_app();
    app.recite_event(heard_at(Place::Locked, 1, 2, 1));
    app.recite_event(check("a", Verdict::Confirmed, "wrong_word", 1, 2, 2));
    keys(&mut app, "r");
    assert_eq!(app.recite.state, ReciteState::Finishing);
    assert_eq!(app.take_effects(), vec![Effect::StopRecite]);
    // Pressing again while it finishes does nothing.
    keys(&mut app, "r");
    assert!(app.take_effects().is_empty());
    // The last sounds can still be judged, but the page stays put.
    app.recite_event(heard_at(Place::Locked, 2, 1, 1));
    assert_eq!(app.cur, r(1, 2));
    app.recite_event(check("z", Verdict::Confirmed, "omitted_word", 1, 2, 3));
    app.recite_event(Heard::End { mistakes: 2 });
    assert_eq!(app.recite.state, ReciteState::Off);
    assert_eq!(message(&app), "stopped listening: 2 mistakes heard");
    assert_eq!(app.recite.mistakes.len(), 2, "what was heard stays to be read");
    assert_eq!(app.recite_label(), None);
    // The pipe closing afterwards is expected.
    app.recite_event(Heard::Closed);
    assert!(!is_error(&app));
    // A new start clears the list.
    keys(&mut app, "r");
    assert!(app.recite.mistakes.is_empty());
}

#[test]
fn stopping_before_anything_was_recognised_says_so() {
    let mut app = reciting_app();
    keys(&mut app, "r");
    app.recite_event(Heard::End { mistakes: 0 });
    assert_eq!(message(&app), "stopped listening: the recitation was not recognised");
    let mut app = reciting_app();
    app.recite_event(heard_at(Place::Locked, 1, 2, 1));
    keys(&mut app, "r");
    app.recite_event(Heard::End { mistakes: 0 });
    assert_eq!(message(&app), "stopped listening: no mistakes heard");
}

#[test]
fn failures_end_the_session_with_a_message() {
    let mut app = demo_app();
    keys(&mut app, "r");
    app.recite_failed("reciting is not set up: run `qtty setup recite`");
    assert_eq!(app.recite.state, ReciteState::Off);
    assert!(is_error(&app));
    assert_eq!(message(&app), "cannot listen: reciting is not set up: run `qtty setup recite`");

    let mut app = reciting_app();
    app.recite_event(Heard::Error("model file is damaged".into()));
    assert_eq!(message(&app), "cannot listen: model file is damaged");
    assert_eq!(app.recite.state, ReciteState::Off);

    // The helper dying without a word.
    let mut app = reciting_app();
    app.recite_event(Heard::Closed);
    assert!(is_error(&app));
    assert!(message(&app).contains("stopped unexpectedly"));
    // Events after the end are ignored.
    app.recite_event(heard_at(Place::Locked, 2, 3, 1));
    assert_eq!(app.cur, r(1, 1));
}

#[test]
fn listening_and_playing_take_turns() {
    // Playing stops the microphone.
    let mut app = reciting_app();
    keys(&mut app, " ");
    assert_eq!(app.recite.state, ReciteState::Finishing);
    let effects = app.take_effects();
    assert!(effects.contains(&Effect::StopRecite), "{effects:?}");
    assert!(effects.iter().any(|e| matches!(e, Effect::PlayAyah { .. })), "{effects:?}");

    // Reciting stops the player.
    let mut app = demo_app();
    keys(&mut app, " ");
    app.take_effects();
    app.audio_started(r(1, 1), vec![], None, "test".into());
    keys(&mut app, "r");
    assert_eq!(app.listen.state, PlayState::Stopped);
    assert_eq!(app.take_effects(), vec![Effect::StopAudio, Effect::StartRecite { passage: None }]);
}

#[test]
fn recite_commands_start_stop_and_test() {
    let mut app = demo_app();
    keys(&mut app, ":recite");
    enter(&mut app);
    assert_eq!(app.take_effects(), vec![Effect::StartRecite { passage: None }]);
    keys(&mut app, ":recite");
    enter(&mut app);
    assert_eq!(app.take_effects(), vec![Effect::StopRecite]);

    // A test covers the selected ayah to the end of its surah.
    let mut app = demo_app();
    keys(&mut app, "jj:recite test");
    enter(&mut app);
    let last = app.surah(1).unwrap().ayah_count;
    assert_eq!(app.take_effects(), vec![Effect::StartRecite { passage: Some((1, 3, last)) }]);
    app.recite_event(Heard::Ready { model: "m".into() });
    assert!(app.recite_label().unwrap().contains(&format!("test 1:3–{last}")));

    keys(&mut app, ":recite now");
    enter(&mut app);
    assert!(is_error(&app));
    assert_eq!(message(&app), "try :recite or :recite test");
}

// -- tafsir ---------------------------------------------------------------------

use crate::persist::Saved;
use crate::tafsir::{Block, Entry, Source};

fn entry(covers: &[(u16, u16)], paragraphs: usize) -> Entry {
    Entry {
        covers: covers.iter().map(|&(s, a)| r(s, a)).collect(),
        blocks: (0..paragraphs).map(|i| Block::Text(format!("paragraph {i}"))).collect(),
    }
}

/// `t` pressed on 1:1 and the default tafsir's text delivered.
fn tafsir_app(paragraphs: usize) -> App {
    let mut app = demo_app();
    keys(&mut app, "t");
    assert_eq!(app.take_effects(), vec![Effect::LoadTafsir { source: 169, at: r(1, 1) }]);
    app.tafsir_loaded(169, r(1, 1), Ok(entry(&[(1, 1)], paragraphs)));
    // What drawing would have measured.
    app.tafsir.view_rows = 10;
    app.tafsir.max_scroll = 40;
    app
}

#[test]
fn t_opens_the_tafsir_of_the_selected_ayah() {
    let mut app = demo_app();
    keys(&mut app, "jjt");
    assert_eq!(app.mode, Mode::Tafsir);
    assert_eq!(app.tafsir.status, TafsirStatus::Loading);
    assert_eq!(app.take_effects(), vec![Effect::LoadTafsir { source: 169, at: r(1, 3) }]);
    assert_eq!(app.tafsir.source, (169, "Ibn Kathir (Abridged)".to_string()));
    app.tafsir_loaded(169, r(1, 3), Ok(entry(&[(1, 3)], 2)));
    assert_eq!(app.tafsir.entry().unwrap().blocks.len(), 2);
    assert_eq!(app.title(), "quran-tty — Al-Fātiḥah 1:3 · tafsir");

    // esc and t both go back to where the reader was.
    keys(&mut app, "t");
    assert_eq!(app.mode, Mode::Reader);
    keys(&mut app, "vt");
    assert_eq!(app.mode, Mode::Tafsir);
    // The same ayah again: the text is still there, nothing is fetched.
    assert!(app.take_effects().is_empty());
    assert!(app.tafsir.entry().is_some());
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.mode, Mode::Study);
}

#[test]
fn an_answer_for_another_ayah_or_tafsir_is_ignored() {
    let mut app = demo_app();
    keys(&mut app, "t");
    app.tafsir_loaded(169, r(1, 2), Ok(entry(&[(1, 2)], 1)));
    assert_eq!(app.tafsir.status, TafsirStatus::Loading);
    app.tafsir_loaded(16, r(1, 1), Ok(entry(&[(1, 1)], 1)));
    assert_eq!(app.tafsir.status, TafsirStatus::Loading);
    app.tafsir_loaded(169, r(1, 1), Err(anyhow::anyhow!("no network")));
    assert_eq!(app.tafsir.status, TafsirStatus::Failed("no network".into()));
    // A late second answer does not replace the first.
    app.tafsir_loaded(169, r(1, 1), Ok(entry(&[(1, 1)], 1)));
    assert!(matches!(app.tafsir.status, TafsirStatus::Failed(_)));
    // R asks again.
    app.take_effects();
    keys(&mut app, "R");
    assert_eq!(app.tafsir.status, TafsirStatus::Loading);
    assert_eq!(app.take_effects(), vec![Effect::LoadTafsir { source: 169, at: r(1, 1) }]);
}

#[test]
fn tafsir_scrolls_within_its_text() {
    let mut app = tafsir_app(30);
    keys(&mut app, "jjj");
    assert_eq!(app.tafsir.scroll, 3);
    keys(&mut app, "k");
    assert_eq!(app.tafsir.scroll, 2);
    // A page is the rows in view less two, for continuity.
    keys(&mut app, "f");
    assert_eq!(app.tafsir.scroll, 10);
    keys(&mut app, "b");
    assert_eq!(app.tafsir.scroll, 2);
    ctrl(&mut app, 'd');
    assert_eq!(app.tafsir.scroll, 6);
    ctrl(&mut app, 'u');
    assert_eq!(app.tafsir.scroll, 2);
    keys(&mut app, "G");
    assert_eq!(app.tafsir.scroll, 40);
    keys(&mut app, "jf");
    assert_eq!(app.tafsir.scroll, 40, "never past the end");
    keys(&mut app, "g");
    assert_eq!(app.tafsir.scroll, 0);
    keys(&mut app, "kb");
    assert_eq!(app.tafsir.scroll, 0, "never before the start");
    // The ayah did not move through any of this.
    assert_eq!(app.cur, r(1, 1));
    assert!(app.take_effects().is_empty());
}

#[test]
fn moving_to_another_ayah_loads_its_tafsir() {
    let mut app = tafsir_app(30);
    keys(&mut app, "jjJ");
    assert_eq!(app.cur, r(1, 2));
    assert_eq!(app.take_effects(), vec![Effect::LoadTafsir { source: 169, at: r(1, 2) }]);
    assert_eq!((app.tafsir.status.clone(), app.tafsir.scroll), (TafsirStatus::Loading, 0));
    // An entry that covers several ayahs.
    app.tafsir_loaded(169, r(1, 2), Ok(entry(&[(1, 2), (1, 3), (1, 4)], 30)));
    app.tafsir.max_scroll = 40;
    keys(&mut app, "jjjjJ");
    // Inside the group: the same text, at the same place, nothing fetched.
    assert_eq!((app.cur, app.tafsir.at, app.tafsir.scroll), (r(1, 3), r(1, 3), 4));
    assert!(app.take_effects().is_empty());
    keys(&mut app, "K");
    assert_eq!((app.cur, app.tafsir.scroll), (r(1, 2), 4));
    assert!(app.take_effects().is_empty());
    // Out of the group: a new entry.
    keys(&mut app, "K");
    assert_eq!(app.take_effects(), vec![Effect::LoadTafsir { source: 169, at: r(1, 1) }]);
    // A jump from the palette is followed too.
    app.tafsir_loaded(169, r(1, 1), Ok(entry(&[(1, 1)], 1)));
    keys(&mut app, ":2:3");
    enter(&mut app);
    assert_eq!(app.mode, Mode::Tafsir);
    assert_eq!(app.take_effects(), vec![Effect::LoadTafsir { source: 169, at: r(2, 3) }]);
}

#[test]
fn choosing_another_tafsir_reloads_and_is_saved() {
    let mut app = tafsir_app(3);
    keys(&mut app, "s");
    assert!(matches!(app.overlay, Overlay::TafsirSources(_)));
    assert_eq!(app.take_effects(), vec![Effect::FetchTafsirSources]);
    let source = |id, name: &str, language: &str| Source {
        resource_id: id,
        name: name.into(),
        author: String::new(),
        language: language.into(),
    };
    app.tafsir_sources_loaded(Ok(vec![
        source(16, "Tafsir Muyassar", "arabic"),
        source(169, "Ibn Kathir (Abridged)", "english"),
        source(168, "Ma'arif al-Qur'an", "english"),
    ]));
    // The one in use is selected.
    let Overlay::TafsirSources(s) = &app.overlay else { panic!() };
    assert_eq!(s.sel, 1);
    keys(&mut app, "jjjj");
    enter(&mut app);
    assert!(matches!(app.overlay, Overlay::None));
    assert_eq!(app.tafsir.source, (168, "Ma'arif al-Qur'an".to_string()));
    assert_eq!(app.take_effects(), vec![Effect::Save, Effect::LoadTafsir { source: 168, at: r(1, 1) }]);
    assert_eq!(message(&app), "tafsir: Ma'arif al-Qur'an");
    assert_eq!(app.saved().tafsir, Some((168, "Ma'arif al-Qur'an".to_string())));
    // An answer from the tafsir left behind is not shown.
    app.tafsir_loaded(169, r(1, 1), Ok(entry(&[(1, 1)], 9)));
    assert_eq!(app.tafsir.status, TafsirStatus::Loading);

    // From the reader, `:tafsir` chooses and then opens it.
    let mut app = demo_app();
    keys(&mut app, ":tafsir");
    enter(&mut app);
    assert_eq!(app.take_effects(), vec![Effect::FetchTafsirSources]);
    app.tafsir_sources_loaded(Ok(vec![source(16, "Tafsir Muyassar", "arabic")]));
    enter(&mut app);
    assert_eq!(app.mode, Mode::Tafsir);
    assert_eq!(app.take_effects(), vec![Effect::Save, Effect::LoadTafsir { source: 16, at: r(1, 1) }]);
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.mode, Mode::Reader);

    // The list failing leaves the choice as it was; esc closes.
    keys(&mut app, ":tafsir");
    enter(&mut app);
    app.tafsir_sources_loaded(Err(anyhow::anyhow!("offline")));
    enter(&mut app);
    assert!(matches!(app.overlay, Overlay::TafsirSources(_)));
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.overlay, Overlay::None));
    assert_eq!(app.tafsir.source.0, 16);
}

#[test]
fn the_saved_tafsir_is_restored() {
    let saved = Saved { tafsir: Some((16, "Tafsir Muyassar".to_string())), ..Saved::default() };
    let mut app = App::new(
        Box::new(DemoStore::new()),
        Box::new(DemoRenderer::new()),
        Box::new(HalfBlocks::new(None)),
        AppOptions { saved, ..Default::default() },
    )
    .unwrap();
    keys(&mut app, "t");
    assert_eq!(app.take_effects(), vec![Effect::LoadTafsir { source: 16, at: r(1, 1) }]);
}

#[test]
fn other_keys_still_work_while_reading_tafsir() {
    let mut app = tafsir_app(3);
    keys(&mut app, "?");
    assert!(matches!(app.overlay, Overlay::Help(_)));
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.mode, Mode::Tafsir);
    // Playing the ayah, and copying it.
    keys(&mut app, " ");
    assert!(app.take_effects().iter().any(|e| matches!(e, Effect::PlayAyah { .. })));
    // Other views can be reached, and tafsir remembers where to return.
    keys(&mut app, "T");
    assert_eq!(app.mode, Mode::Compare);
}

// -- settings page --------------------------------------------------------------

fn settings(app: &App) -> &Settings {
    match &app.overlay {
        Overlay::Settings(s) => s,
        other => panic!("not on the settings page: {other:?}"),
    }
}

/// Select a field on the open settings page.
fn to_field(app: &mut App, field: Field) {
    while settings(app).field() != field {
        keys(app, "j");
    }
}

#[test]
fn settings_open_with_a_comma_or_set_alone_and_close_with_esc() {
    let mut app = demo_app();
    keys(&mut app, ",");
    assert_eq!(settings(&app).field(), Field::Start);
    assert_eq!(app.title(), "quran-tty — settings");
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.overlay, Overlay::None));
    keys(&mut app, ":set");
    enter(&mut app);
    assert!(matches!(app.overlay, Overlay::Settings(_)));
    keys(&mut app, ",");
    assert!(matches!(app.overlay, Overlay::None));
}

#[test]
fn settings_change_at_once_and_are_saved() {
    let mut app = demo_app();
    keys(&mut app, ",");
    to_field(&mut app, Field::Theme);
    app.take_effects();
    // h / l step through a field's values.
    keys(&mut app, "l");
    assert_eq!(app.theme, PageTheme::Night);
    assert_eq!(app.take_effects(), vec![Effect::Save]);
    assert_eq!(settings(&app).last.as_deref(), Some(":set theme night"));
    keys(&mut app, "jl");
    assert!(app.pages_ltr);
    keys(&mut app, "jll");
    assert_eq!(app.scale, 2);
    keys(&mut app, "h");
    assert_eq!(app.scale, 1);
    // ↵ flips a pair of buttons.
    keys(&mut app, "j");
    enter(&mut app);
    assert!(app.page_only);
    assert!(app.saved().page_only.unwrap());
    // ↵ on a dropdown opens it on the value in use; ↵ again picks.
    to_field(&mut app, Field::Theme);
    enter(&mut app);
    assert_eq!(settings(&app).open, Some(1));
    keys(&mut app, "k");
    enter(&mut app);
    assert_eq!(app.theme, PageTheme::Cream);
    assert_eq!(settings(&app).open, None);
    // esc closes a list without changing anything, and leaves the page open.
    enter(&mut app);
    keys(&mut app, "j");
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.theme, PageTheme::Cream);
    assert!(matches!(app.overlay, Overlay::Settings(_)));
}

#[test]
fn the_renderer_is_picked_from_a_list() {
    let mut app = demo_app();
    keys(&mut app, ",");
    to_field(&mut app, Field::Gfx);
    app.take_effects();
    enter(&mut app);
    // The demo draws with blocks; the next one down is text.
    keys(&mut app, "j");
    enter(&mut app);
    assert_eq!(app.take_effects(), vec![Effect::SetGfx(GfxKind::Text), Effect::Save]);
    // Picking the one in use does nothing.
    enter(&mut app);
    enter(&mut app);
    assert_eq!(app.take_effects(), vec![]);
    // Sharpening is for sixel pictures, and says so.
    to_field(&mut app, Field::Sharpen);
    keys(&mut app, "l");
    assert_eq!(message(&app), "for sixel pages only");
    assert_eq!(app.sharpen, None);
}

#[test]
fn a_list_opened_from_settings_comes_back_to_settings() {
    let mut app = demo_app();
    keys(&mut app, ",");
    to_field(&mut app, Field::Reciter);
    app.take_effects();
    enter(&mut app);
    assert!(matches!(app.overlay, Overlay::Reciters(_)));
    assert_eq!(app.take_effects(), vec![Effect::FetchReciters]);
    key(&mut app, KeyCode::Esc);
    assert_eq!(settings(&app).field(), Field::Reciter);

    // A tafsir chosen here is saved, and does not open the tafsir view.
    to_field(&mut app, Field::Tafsir);
    enter(&mut app);
    app.take_effects();
    app.tafsir_sources_loaded(Ok(vec![
        Source { resource_id: 16, name: "Tafsir Muyassar".into(), author: String::new(), language: "arabic".into() },
        Source { resource_id: 169, name: "Ibn Kathir (Abridged)".into(), author: String::new(), language: "english".into() },
    ]));
    keys(&mut app, "k");
    enter(&mut app);
    assert_eq!(app.tafsir.source.0, 16);
    assert_eq!(app.mode, Mode::Reader);
    assert_eq!(settings(&app).field(), Field::Tafsir);
    assert_eq!(app.take_effects(), vec![Effect::Save]);
    // Opened later, it fetches the new one.
    key(&mut app, KeyCode::Esc);
    keys(&mut app, "t");
    assert!(app.take_effects().contains(&Effect::LoadTafsir { source: 16, at: app.cur }));
}

#[test]
fn the_translation_beside_the_page_is_picked_from_the_installed_ones() {
    let mut app = demo_app();
    assert!(app.translations.len() >= 2, "the demo installs two translations");
    keys(&mut app, ",");
    to_field(&mut app, Field::Translation);
    let Control::Choice { options, current } = app.setting(Field::Translation) else { panic!() };
    assert_eq!(options.len(), app.translations.len());
    let other = (current + 1) % options.len();
    enter(&mut app);
    keys(&mut app, if other > current { "j" } else { "k" });
    enter(&mut app);
    assert_eq!(app.primary.as_deref(), Some(app.translations[other].id.as_str()));
    assert_eq!(app.saved().translation, app.primary);
}

// -- home ----------------------------------------------------------------------

fn home_app() -> App {
    App::new(
        Box::new(DemoStore::new()),
        Box::new(DemoRenderer::new()),
        Box::new(HalfBlocks::new(None)),
        AppOptions { home: true, ..AppOptions::default() },
    )
    .unwrap()
}

#[test]
fn qtty_opens_on_the_home_screen_and_c_carries_on() {
    let mut app = home_app();
    assert_eq!(app.mode, Mode::Home);
    assert_eq!(app.title(), "quran-tty");
    keys(&mut app, "c");
    assert_eq!(app.mode, Mode::Reader);
    keys(&mut app, "~");
    assert_eq!(app.mode, Mode::Home);
    // A place to start on the command line wins over the home screen.
    let app = App::new(
        Box::new(DemoStore::new()),
        Box::new(DemoRenderer::new()),
        Box::new(HalfBlocks::new(None)),
        AppOptions { home: true, start: Some(Start::Ayah(r(2, 3))), ..AppOptions::default() },
    )
    .unwrap();
    assert_eq!((app.mode, app.cur), (Mode::Reader, r(2, 3)));
}

#[test]
fn the_home_list_finds_surahs_juz_and_pages() {
    let mut app = home_app();
    assert_eq!(app.home_rows().len(), app.surahs.len());
    // Typing filters; enter opens.
    keys(&mut app, "/baqara");
    assert_eq!(app.home_rows()[0].number, 2);
    enter(&mut app);
    assert_eq!((app.mode, app.cur), (Mode::Reader, r(2, 1)));
    // A place typed in full goes there.
    keys(&mut app, "~");
    keys(&mut app, "/2:5");
    enter(&mut app);
    assert_eq!(app.cur, r(2, 5));
    // Tab moves to juz, then pages.
    keys(&mut app, "~");
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.home.tab, HomeTab::Juz);
    assert_eq!(app.home_rows()[0].number, 1);
    keys(&mut app, "j");
    enter(&mut app);
    let second = app.juz_table()[1].1;
    assert_eq!(app.page, second);
    keys(&mut app, "~");
    assert_eq!(app.home.tab, HomeTab::Surahs, "home opens on the surahs");
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.home.tab, HomeTab::Pages);
    assert_eq!(app.home_rows().len(), app.info.pages as usize);
}

// -- journey and pages read ---------------------------------------------------

#[test]
fn turning_past_a_page_counts_it_as_read() {
    let mut app = demo_app();
    app.today = 20_000;
    assert_eq!(app.progress.reads(1), 0);
    keys(&mut app, "h");
    assert_eq!(app.page, 2);
    assert_eq!(app.progress.reads(1), 1);
    assert_eq!(app.progress.pages_today(20_000), 1);
    // Going back does not count, nor does jumping far ahead.
    keys(&mut app, "l");
    assert_eq!(app.progress.reads(2), 0);
    app.goto_page(10).unwrap();
    assert_eq!(app.progress.reads(9), 0);
    // It is saved.
    let saved = app.saved();
    assert_eq!(saved.read[0], 1);
    assert_eq!(saved.today, Some((20_000, 1)));
}

#[test]
fn the_journey_map_moves_by_page_and_juz_and_opens_a_page() {
    let mut app = demo_app();
    keys(&mut app, "J");
    assert_eq!((app.mode, app.journey.sel), (Mode::Journey, 1));
    assert_eq!(app.title(), "quran-tty — journey");
    // h goes forward, as on the page.
    keys(&mut app, "hh");
    assert_eq!(app.journey.sel, 3);
    keys(&mut app, "l");
    assert_eq!(app.journey.sel, 2);
    // j: the same column a juz on.
    keys(&mut app, "j");
    let table = app.juz_table();
    assert_eq!(app.journey.sel, table[1].1 + 1);
    enter(&mut app);
    assert_eq!((app.mode, app.page), (Mode::Reader, table[1].1 + 1));
    // esc goes back where it came from.
    keys(&mut app, "J");
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.mode, Mode::Reader);
    // g finds the first page not read.
    app.progress.page_read(1, 1);
    keys(&mut app, "Jg");
    assert_eq!(app.journey.sel, 2);
}

// -- spread --------------------------------------------------------------------

#[test]
fn two_facing_pages_turn_together() {
    let mut app = demo_app();
    keys(&mut app, "Z");
    assert!(app.spread && app.page_only && app.spread_on());
    keys(&mut app, "h");
    assert_eq!(app.page, 3);
    // Both pages of the spread were read.
    assert_eq!((app.progress.reads(1), app.progress.reads(2)), (1, 1));
    keys(&mut app, "Z");
    assert!(!app.spread);
    keys(&mut app, "h");
    assert_eq!(app.page, 4);
}

// -- word lens -----------------------------------------------------------------

#[test]
fn w_opens_the_lens_and_steps_through_the_words() {
    let mut app = demo_app();
    app.goto(r(1, 2)).unwrap();
    keys(&mut app, "w");
    assert!(app.lens);
    assert_eq!(app.word, 0);
    let first = app.lens_word().unwrap();
    assert_eq!(first.word.at, r(1, 2));
    keys(&mut app, "w");
    assert_eq!(app.word, 1);
    // Past the last word, on into the next ayah.
    let n = app.word_count(r(1, 2));
    for _ in 1..n {
        keys(&mut app, "w");
    }
    assert_eq!((app.cur, app.word), (r(1, 3), 0));
    // The places list leaves out the ayah itself.
    let places = app.lens_places();
    assert!(!places.places.contains(&r(1, 3)));
    key(&mut app, KeyCode::Esc);
    assert!(!app.lens);
    assert_eq!(app.cur, r(1, 3));
    // b opens it on the last word.
    keys(&mut app, "b");
    let n = app.word_count(r(1, 3));
    assert_eq!(app.word, n - 1);
}

// -- hifz ----------------------------------------------------------------------

#[test]
fn hifz_hides_the_words_and_grades_the_ayah() {
    let mut app = demo_app();
    app.today = 20_000;
    let page = app.page;
    let all = app.hifz_covers(page).len();
    assert_eq!(all, 0, "hifz is off");
    keys(&mut app, "H");
    assert_eq!(app.hifz.level, HintLevel::Hidden);
    let hidden = app.hifz_covers(page).len();
    assert!(hidden > 0);
    assert!(app.hifz_covers(page).iter().all(|(_, c)| *c == Cover::Whole));
    // Each space uncovers a word.
    keys(&mut app, " ");
    assert_eq!(app.hifz.shown, 1);
    assert_eq!(app.hifz_covers(page).len(), hidden - 1);
    // x uncovers one missed, and marks it.
    keys(&mut app, "x");
    assert_eq!((app.hifz.shown, app.hifz.slips, app.hifz.missed.len()), (2, 1, 1));
    // The rest of 1:1, and it is graded: a slip brings it back tomorrow.
    let n = app.word_count(r(1, 1));
    for _ in 2..n {
        keys(&mut app, " ");
    }
    let memo = app.progress.hifz[&r(1, 1)];
    assert_eq!((memo.day, memo.interval, memo.slips), (20_000, 1, 1));
    assert!(app.take_effects().contains(&Effect::Save));
    // Space again goes on to the next ayah, all hidden.
    keys(&mut app, " ");
    assert_eq!((app.cur, app.hifz.shown, app.hifz.slips), (r(1, 2), 0, 0));
    // First letters: words are covered all but their first letter.
    keys(&mut app, "H");
    assert!(app.hifz_covers(page).iter().all(|(_, c)| *c == Cover::AllButFirst));
    keys(&mut app, "H");
    assert!(!app.hifz.on());
    assert!(app.hifz.missed.is_empty());
}

#[test]
fn a_clean_ayah_comes_back_later_and_review_finds_what_is_due() {
    let mut app = demo_app();
    app.today = 20_000;
    keys(&mut app, "H");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.progress.hifz[&r(1, 1)].interval, 1);
    keys(&mut app, ":review");
    enter(&mut app);
    assert!(message(&app).contains("nothing due"), "{}", message(&app));
    // The next day it is due, and review starts on it.
    app.today = 20_001;
    app.goto(r(1, 5)).unwrap();
    keys(&mut app, ":review");
    enter(&mut app);
    assert_eq!(app.cur, r(1, 1));
    assert!(app.hifz.on());
    // Recited clean: twice as long before it is due again.
    let n = app.word_count(r(1, 1));
    for _ in 0..n {
        keys(&mut app, " ");
    }
    let memo = app.progress.hifz[&r(1, 1)];
    assert_eq!((memo.day, memo.interval, memo.slips), (20_001, 2, 0));
    // And it is saved.
    assert_eq!(app.saved().hifz[&r(1, 1)], memo);
}

// -- loops and speed -----------------------------------------------------------

#[test]
fn a_loop_plays_its_ayahs_again_and_again() {
    let mut app = demo_app();
    app.goto(r(1, 2)).unwrap();
    keys(&mut app, "[jj");
    keys(&mut app, "]");
    assert_eq!(app.listen.range, Some((r(1, 2), r(1, 4))));
    // Not playing: it starts at the loop's first ayah.
    assert_eq!(app.cur, r(1, 2));
    assert_eq!(app.take_effects(), vec![Effect::PlayAyah { recitation: 7, at: r(1, 2) }]);
    for at in [r(1, 2), r(1, 3)] {
        app.audio_started(at, vec![], None, "test".into());
        app.audio_finished();
    }
    app.audio_started(r(1, 4), vec![], None, "test".into());
    app.audio_finished();
    assert_eq!((app.cur, app.listen.at, app.listen.pass), (r(1, 2), r(1, 2), 2));
    assert!(app.listen_label().unwrap().contains("loop 1:2–1:4 ×2"));
    // [ again ends the loop.
    keys(&mut app, "[");
    assert_eq!(app.listen.range, None);
}

#[test]
fn angle_brackets_change_the_speed() {
    let mut app = demo_app();
    app.take_effects();
    keys(&mut app, ">");
    assert_eq!(app.speed, 115);
    assert_eq!(app.take_effects(), vec![Effect::SetSpeed(115), Effect::Save]);
    keys(&mut app, "<<<");
    assert_eq!(app.speed, 75);
    assert_eq!(app.saved().speed, Some(75));
    // A saved speed is set when qtty starts.
    let app = App::new(
        Box::new(DemoStore::new()),
        Box::new(DemoRenderer::new()),
        Box::new(HalfBlocks::new(None)),
        AppOptions { saved: Saved { speed: Some(85), ..Saved::default() }, ..AppOptions::default() },
    )
    .unwrap();
    assert_eq!(app.speed, 85);
    assert!(app.effects.contains(&Effect::SetSpeed(85)));
}
