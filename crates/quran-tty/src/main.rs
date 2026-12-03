//! The `quran-tty` binary: argument handling, terminal setup and the event loop.
//! Everything else lives in the library so it can be tested.

use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, Context};
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::Show;
use ratatui::crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event, MouseEventKind};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    self, disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen, SetTitle,
};
use ratatui::Terminal;
use quran_tty_core::{PageRenderer, QuranStore, Result};

use quran_tty::app::{App, AppOptions, Effect, PlayState};
use quran_tty::cli::{self, Action, Args};
use quran_tty::demo::{DemoRenderer, DemoStore};
use quran_tty::doctor::{self, Check};
use quran_tty::gfx::{self, Selection, TermEnv};
use quran_tty::probe::{self, Probe};
use quran_tty::setup::Fetch;
use quran_tty::{persist, setup, text, translations};

/// The data layer and the renderer the app runs on.
struct Backends {
    store: Box<dyn QuranStore>,
    renderer: Box<dyn PageRenderer>,
    /// These are the built-in demo backends, not real data.
    demo: bool,
    /// Shown at startup and by the doctor when the demo is used although it
    /// was not asked for.
    note: Option<String>,
    /// The database file that was looked for.
    database: Option<PathBuf>,
}

/// THE WIRING POINT. The only place that knows which store and renderer
/// the app runs on: the real database and page fonts when they are found,
/// otherwise the built-in demo, with a notice saying so.
fn open_backends(args: &Args) -> Result<Backends> {
    let demo = |note: Option<String>, database: Option<PathBuf>| Backends {
        store: Box::new(DemoStore::new()),
        renderer: Box::new(DemoRenderer::new()),
        demo: true,
        note,
        database,
    };
    if args.demo {
        return Ok(demo(None, None));
    }
    let dir = cli::data_dir();
    let database = dir.join(quran_tty_data::DB_FILE);
    if !database.is_file() {
        let note = format!(
            "demo data: no {} found (set QURAN_TTY_DATA_DIR, or run scripts/build_db.py)",
            database.display()
        );
        return Ok(demo(Some(note), Some(database)));
    }
    let store = quran_tty_data::Store::open(&database)
        .with_context(|| format!("cannot open {}", database.display()))?;
    ensure_fallback_font(&dir);
    // Without its page fonts a page is drawn with the fallback font: it
    // reads correctly but is not the mushaf's own hand or line breaks.
    let (have, total) = setup::page_fonts_present(&dir);
    let note = (have < total).then(|| format!("{have} of {total} page fonts found: run `qtty setup`"));
    let renderer = quran_tty_render::Renderer::new(quran_tty_render::FontConfig::from_data_dir(&dir));
    Ok(Backends {
        store: Box::new(store),
        renderer: Box::new(renderer),
        demo: false,
        note,
        database: Some(database),
    })
}

/// Amiri Quran (SIL OFL 1.1) travels inside the binary, so there is always a
/// font that can draw the text. It is written to the data directory once;
/// failing to write it is not an error, the page fonts may be there anyway.
fn ensure_fallback_font(dir: &std::path::Path) {
    const FONT: &[u8] = include_bytes!("../assets/AmiriQuran.ttf");
    const LICENCE: &[u8] = include_bytes!("../assets/AmiriQuran-OFL.txt");
    let open = dir.join("fonts").join("open");
    let font = open.join("AmiriQuran.ttf");
    if !font.is_file() && std::fs::create_dir_all(&open).is_ok() {
        let _ = std::fs::write(&font, FONT);
        let _ = std::fs::write(open.join("AmiriQuran-OFL.txt"), LICENCE);
    }
}

/// Cell size in device pixels, when the terminal reports its pixel size.
/// (Not implemented by crossterm on Windows; that is an `Err`, so `None`.)
///
/// In order: the `QURAN_TTY_CELL_PX=WxH` override, the window size the system
/// reports, then `probed`, the terminal's own answer at startup.
fn cell_px(probed: Option<(u16, u16)>) -> Option<(u16, u16)> {
    if let Some(px) = std::env::var("QURAN_TTY_CELL_PX").ok().and_then(|v| parse_cell_px(&v)) {
        return Some(px);
    }
    let reported = terminal::window_size().ok().and_then(|ws| {
        if ws.width == 0 || ws.height == 0 || ws.columns == 0 || ws.rows == 0 {
            return None;
        }
        Some((ws.width / ws.columns, ws.height / ws.rows)).filter(|(w, h)| *w > 0 && *h > 0)
    });
    reported.or(probed)
}

fn parse_cell_px(v: &str) -> Option<(u16, u16)> {
    let (w, h) = v.trim().split_once(['x', 'X'])?;
    let px = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    Some(px).filter(|(w, h)| (2..=200).contains(w) && (2..=400).contains(h))
}

fn state_path(demo: bool) -> Option<PathBuf> {
    // The demo keeps its own file so it never overwrites a real position.
    persist::config_dir().map(|d| d.join(if demo { "demo-state.toml" } else { "state.toml" }))
}

#[allow(clippy::too_many_arguments)]
fn doctor_report(
    env: &TermEnv,
    probe: Probe,
    selection: &Selection,
    store: &dyn QuranStore,
    demo: bool,
    note: Option<&str>,
    database: Option<&PathBuf>,
    state: Option<&PathBuf>,
) -> Vec<Check> {
    let tty = io::stdout().is_terminal();
    doctor::run(&doctor::Facts {
        env,
        size: if tty { terminal::size().ok() } else { None },
        cell_px: if tty { cell_px(probe.cell_px) } else { None },
        stdout_is_tty: tty,
        probe,
        page_fonts: database.filter(|p| p.is_file() && !demo).and_then(|p| p.parent()).map(setup::page_fonts_present),
        audio: {
            let found = quran_tty_audio::available();
            Some((found.describe(), found != quran_tty_audio::Available::Nothing))
        },
        recite: {
            let status = quran_tty::recite::status(&cli::data_dir());
            let (mic, mic_ok) = quran_tty_audio::Mic::describe_available();
            let ready = status.ready() && mic_ok;
            Some((if status.ready() { format!("{} · microphone: {mic}", status.describe()) } else { status.describe() }, ready))
        },
        selection,
        store,
        demo,
        data_note: note.map(str::to_string),
        database: database.map(|p| (p.as_path(), p.is_file())),
        state_file: state.map(|p| p.as_path()),
    })
}

/// May escape sequences that crossterm has no command for (title stack,
/// OSC 52) be written raw? Everywhere except a Windows console without
/// virtual terminal support, where they would show up as text.
#[cfg(windows)]
fn raw_escapes_ok() -> bool {
    ratatui::crossterm::ansi_support::supports_ansi()
}

#[cfg(not(windows))]
fn raw_escapes_ok() -> bool {
    true
}

/// Undo everything `run` did to the terminal. Safe to call twice.
fn restore_terminal() {
    let _ = disable_raw_mode();
    let mut out = io::stdout();
    // Leave the alternate screen (which also drops any images on it), show
    // the cursor, and pop the window title pushed at startup.
    let _ = execute!(out, DisableMouseCapture, LeaveAlternateScreen, Show);
    if raw_escapes_ok() {
        let _ = out.write_all(b"\x1b[23;0t");
    }
    let _ = out.flush();
}

fn run(args: Args) -> Result<()> {
    if args.action == Action::Setup {
        let mut out = io::stdout();
        let live = out.is_terminal();
        let ok = setup::run(&cli::data_dir(), &setup::Http::new(), &mut out, live)?;
        if !ok {
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.action == Action::SetupRecite {
        let mut out = io::stdout();
        if !quran_tty::recite::setup(&cli::data_dir(), &mut out)? {
            std::process::exit(1);
        }
        return Ok(());
    }
    let backends = open_backends(&args)?;
    let mut env = TermEnv::from_env();
    // Ask the terminal itself; its answer outranks the environment.
    let probe = probe::run(env.tmux, Duration::from_millis(400));
    env.kitty_query = probe.kitty;
    env.sixel_query = probe.sixel;
    let cell = if io::stdout().is_terminal() { cell_px(probe.cell_px) } else { None };
    let (graphics, mut selection) = gfx::select(args.gfx, &env, cell);
    let state = state_path(backends.demo);

    if args.action == Action::Doctor {
        let checks = doctor_report(
            &env,
            probe,
            &selection,
            backends.store.as_ref(),
            backends.demo,
            backends.note.as_deref(),
            backends.database.as_ref(),
            state.as_ref(),
        );
        print!("{}", doctor::render_plain(&checks, &selection));
        return Ok(());
    }

    if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        bail!("quran-tty is an interactive program and needs a terminal (try `qtty doctor`, or `qtty --help`)");
    }

    let saved = state.as_ref().map(|p| persist::load(p)).unwrap_or_default();
    let Backends { store, renderer, demo, note, database } = backends;
    let mut app = App::new(
        store,
        renderer,
        graphics,
        AppOptions {
            start: args.start,
            home: saved.start_home != Some(false),
            saved,
            theme: args.theme,
            notice: note.clone(),
            today: quran_tty::progress::today(),
        },
    )?;
    app.doctor =
        doctor_report(&env, probe, &selection, app.store(), demo, note.as_deref(), database.as_ref(), state.as_ref());

    // Put the terminal back even if something panics.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        hook(info);
    }));

    enable_raw_mode().context("cannot switch the terminal to raw mode")?;
    let mut out = io::stdout();
    // The alternate screen, then push the window title (popped on exit).
    // Clicks and the wheel. While the program has the mouse, selecting
    // text takes shift (most terminals) or option (macOS) held down.
    execute!(out, EnterAlternateScreen, EnableMouseCapture)?;
    if raw_escapes_ok() {
        out.write_all(b"\x1b[22;0t")?;
    }
    let mut terminal = Terminal::new(CrosstermBackend::new(out))?;

    let mut audio = quran_tty::audio::Session::new(&cli::data_dir());
    let shelf = quran_tty::tafsir::Shelf::new(&cli::data_dir());
    // The reader's own recitation being listened to, if any.
    let mut reciting: Option<quran_tty::recite::Session> = None;
    let result = (|| -> Result<()> {
        let mut title = String::new();
        // Whether anything changed since the last frame was drawn.
        let mut dirty = true;
        loop {
            if dirty {
                terminal.draw(|frame| app.draw(frame))?;
                // Images go out after the cells, and only the ones that changed.
                app.flush_images(terminal.backend_mut())?;
                dirty = false;
            }
            let wanted = app.title();
            if wanted != title {
                execute!(terminal.backend_mut(), SetTitle(&wanted))?;
                title = wanted;
            }

            // Wait for input, then take everything already queued so a held
            // key does not cost one frame per repeat.
            // While a recitation plays, wake up regularly to follow it.
            let listening = matches!(app.listen.state, PlayState::Playing);
            let mut next = if !(listening || reciting.is_some()) || event::poll(Duration::from_millis(40))? {
                Some(event::read()?)
            } else {
                None
            };
            if listening {
                if let Some(pos) = audio.position_ms() {
                    dirty |= app.audio_tick(pos);
                }
                if audio.finished() {
                    app.audio_finished();
                    dirty = true;
                }
            }
            if let Some(session) = &mut reciting {
                let mut closed = false;
                for heard in session.poll() {
                    closed |= heard == quran_tty::recite::Event::Closed;
                    app.recite_event(heard);
                    dirty = true;
                }
                if closed {
                    reciting = None;
                }
            }
            while let Some(ev) = next.take() {
                // The pointer moving, dragging or letting go changes nothing;
                // it must not cost a frame.
                let idle = matches!(&ev, Event::Mouse(m) if matches!(m.kind, MouseEventKind::Moved | MouseEventKind::Drag(_) | MouseEventKind::Up(_)));
                dirty |= !idle;
                if let Event::Resize(..) = ev {
                    if let Some(px) = cell_px(probe.cell_px) {
                        app.set_cell_px(px);
                    }
                }
                app.handle(&ev);
                if !app.quit && event::poll(Duration::ZERO)? {
                    next = Some(event::read()?);
                }
            }

            for effect in app.take_effects() {
                dirty = true;
                match effect {
                    Effect::Copy(s) => {
                        if raw_escapes_ok() {
                            let backend = terminal.backend_mut();
                            backend.write_all(text::osc52(&s).as_bytes())?;
                            io::Write::flush(backend)?;
                        } else {
                            app.notify("this console cannot copy (no OSC 52)", true);
                        }
                    }
                    Effect::Save => {
                        if let Some(path) = &state {
                            if let Err(e) = persist::save(path, &app.saved()) {
                                app.notify(format!("could not save to {}: {e}", path.display()), true);
                            }
                        }
                    }
                    Effect::FetchCatalogue => {
                        // The popup already says it is fetching; show that
                        // before the network call blocks.
                        terminal.draw(|frame| app.draw(frame))?;
                        app.flush_images(terminal.backend_mut())?;
                        let result = setup::Http::new()
                            .get(translations::CATALOGUE_URL, 4 << 20)
                            .and_then(|json| translations::parse_catalogue(&json));
                        app.catalogue_loaded(result);
                    }
                    Effect::FetchTranslation(item) => {
                        terminal.draw(|frame| app.draw(frame))?;
                        app.flush_images(terminal.backend_mut())?;
                        let result = setup::Http::new()
                            .get(&translations::texts_url(item.resource_id), 32 << 20)
                            .and_then(|json| translations::parse_texts(&json));
                        app.translation_fetched(&item, result);
                    }
                    Effect::PlayAyah { recitation, at } => {
                        // Show "…" before a fetch that may take a moment.
                        terminal.draw(|frame| app.draw(frame))?;
                        app.flush_images(terminal.backend_mut())?;
                        match audio.play(recitation, at) {
                            Ok(started) => app.audio_started(at, started.segments, started.duration_s, started.player),
                            Err(e) => app.audio_failed(format!("{e:#}")),
                        }
                    }
                    Effect::PauseAudio => audio.pause(),
                    Effect::ResumeAudio => {
                        if let Err(e) = audio.resume() {
                            app.audio_failed(format!("{e:#}"));
                        }
                    }
                    Effect::StopAudio => audio.stop(),
                    Effect::SetSpeed(hundredths) => {
                        if let Err(e) = audio.set_speed(hundredths as f32 / 100.0) {
                            app.notify(format!("speed: {e:#}"), true);
                        }
                    }
                    Effect::FetchReciters => {
                        terminal.draw(|frame| app.draw(frame))?;
                        app.flush_images(terminal.backend_mut())?;
                        let result = audio.reciters();
                        app.reciters_loaded(result);
                    }
                    Effect::StartRecite { passage } => {
                        // Show "loading" before Node.js is looked for.
                        terminal.draw(|frame| app.draw(frame))?;
                        app.flush_images(terminal.backend_mut())?;
                        match quran_tty::recite::Session::start(&cli::data_dir(), passage) {
                            Ok(session) => {
                                app.recite_started(session.mic.clone());
                                reciting = Some(session);
                            }
                            Err(e) => app.recite_failed(format!("{e:#}")),
                        }
                    }
                    Effect::StopRecite => match &mut reciting {
                        Some(session) => session.stop(),
                        // Nothing is running: say so, so the app is not left waiting.
                        None => app.recite_event(quran_tty::recite::Event::End { mistakes: 0 }),
                    },
                    Effect::LoadTafsir { source, at } => {
                        let result = match shelf.cached(source, at) {
                            Some(entry) => Ok(entry),
                            None => {
                                // Show "fetching" before the network call blocks.
                                terminal.draw(|frame| app.draw(frame))?;
                                app.flush_images(terminal.backend_mut())?;
                                shelf.fetch(&setup::Http::new(), source, at)
                            }
                        };
                        app.tafsir_loaded(source, at, result);
                    }
                    Effect::FetchTafsirSources => {
                        terminal.draw(|frame| app.draw(frame))?;
                        app.flush_images(terminal.backend_mut())?;
                        let result = setup::Http::new()
                            .get(quran_tty::tafsir::SOURCES_URL, 4 << 20)
                            .and_then(|json| quran_tty::tafsir::parse_sources(&json));
                        app.tafsir_sources_loaded(result);
                    }
                    Effect::SetGfx(kind) => {
                        app.hide_images(terminal.backend_mut())?;
                        let (graphics, sel) = gfx::select(Some(kind), &env, cell_px(probe.cell_px));
                        selection = sel;
                        app.set_gfx(graphics);
                        terminal.clear()?;
                        app.doctor = doctor_report(
                            &env,
                            probe,
                            &selection,
                            app.store(),
                            demo,
                            note.as_deref(),
                            database.as_ref(),
                            state.as_ref(),
                        );
                        if selection.chosen == kind {
                            app.notify(format!("renderer: {}", kind.name()), false);
                        } else {
                            app.notify(format!("renderer: {} ({})", selection.chosen.name(), selection.note), false);
                        }
                    }
                }
            }
            if app.quit {
                break;
            }
        }
        app.hide_images(terminal.backend_mut())?;
        Ok(())
    })();

    restore_terminal();
    if let Some(path) = &state {
        if let Err(e) = persist::save(path, &app.saved()) {
            eprintln!("qtty: could not save to {}: {e}", path.display());
        }
    }
    result
}

fn main() {
    let args = match cli::parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("qtty: {e}\n\n{}", cli::USAGE);
            std::process::exit(2);
        }
    };
    match args.action {
        Action::Help => println!("{}", cli::USAGE),
        Action::Version => println!("quran-tty {}", env!("CARGO_PKG_VERSION")),
        Action::Read | Action::Doctor | Action::Setup | Action::SetupRecite => {
            if let Err(e) = run(args) {
                eprintln!("qtty: {e:#}");
                std::process::exit(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_cell_px;

    #[test]
    fn cell_px_override_parses() {
        assert_eq!(parse_cell_px("10x22"), Some((10, 22)));
        assert_eq!(parse_cell_px(" 20X40 "), Some((20, 40)));
        assert_eq!(parse_cell_px("0x20"), None);
        assert_eq!(parse_cell_px("10"), None);
        assert_eq!(parse_cell_px("wide"), None);
    }
}
