//! App state and input handling. `handle` mutates state, `ui::draw` renders
//! it; neither performs I/O, so both are unit-testable. The few things that
//! do need the outside world (clipboard, saving, switching the graphics
//! backend, quitting) are queued as [`Effect`]s for `main` to carry out.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{self, Write};
use std::rc::Rc;

use anyhow::{anyhow, bail};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use quran_tty_core::{
    Ayah, AyahRef, Bitmap, MushafInfo, Page, PageMeta, PageNo, PageRenderer, QuranStore, Result,
    SearchScope, Surah, Translation, WordInfo, WordKind,
};

use crate::cache::RenderCache;
use crate::doctor::Check;
use crate::gfx::{GfxKind, Graphics, ImageLayer, ImageRequest};
use crate::history::History;
use crate::jump::{Command, Target};
use crate::persist::Saved;
use crate::progress::Progress;
use crate::theme::PageTheme;
use crate::translations::CatalogueItem;

pub(crate) mod palette;
mod compare;
mod hifz;
mod home;
mod journey;
mod lens;
mod listen;
mod mouse;
mod recite;
mod tafsir;
mod search;
mod settings;
#[cfg(test)]
pub(crate) mod tests;

pub use compare::{Catalogue, CatalogueStatus};
pub use hifz::{Cover, Hifz, HintLevel};
pub use home::{HomeRow, HomeState, HomeTab};
pub use journey::JourneyState;
pub use lens::{LensPlaces, LENS_PLACES};
pub use listen::{speed_name, Listen, PlayState, Reciters, Repeat, SPEEDS};
pub use recite::{Mistake, Recite, ReciteState};
pub use tafsir::{Tafsir, TafsirLayout, TafsirSources, TafsirStatus};
pub use palette::{Action, Palette, PaletteRow, Section};
pub use search::SearchState;
pub use mouse::{hint_key, Hit};
pub use settings::{Control, Field, SettingClick, Settings, FIELDS};

/// Smallest and largest Arabic size step (`-` / `+`).
pub const SCALE_MIN: i8 = -3;
pub const SCALE_MAX: i8 = 6;
/// Bytes of rendered bitmaps kept in memory.
const RENDER_CACHE_BYTES: usize = 96 << 20;
/// Entries kept in each small data cache before it is emptied.
const DATA_CACHE_ENTRIES: usize = 2000;

/// The screen behind any overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The mushaf page (chip: PAGE).
    Reader,
    /// One ayah per row with word cards (chip: STUDY).
    Study,
    /// Search results (chip: SEARCH).
    Search,
    /// One ayah in every shown translation (chip: STUDY).
    Compare,
    /// One ayah and a commentary on it (chip: TAFSIR).
    Tafsir,
    /// Where qtty opens: carry on, find a place, reach the rest (chip: HOME).
    Home,
    /// Every page, shaded by how often it was read (chip: JOURNEY).
    Journey,
}

/// A popup drawn over the screen. It takes all keys while open.
#[derive(Debug)]
pub enum Overlay {
    None,
    Palette(Palette),
    Help(HelpState),
    Marks { sel: usize },
    Doctor,
    /// Translations on offer, to add one.
    Catalogue(Catalogue),
    /// Reciters to choose from.
    Reciters(Reciters),
    /// Tafsirs to choose from.
    TafsirSources(TafsirSources),
    /// Every setting in one place (`,`).
    Settings(Settings),
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HelpState {
    pub filter: String,
    /// `/` was pressed: typing edits the filter.
    pub filtering: bool,
    pub scroll: u16,
}

/// First key of a two-key sequence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pending {
    #[default]
    None,
    /// `g`, waiting for the second `g`.
    G,
    /// `m`, waiting for the mark letter.
    Mark,
}

/// Something `main` must do on the app's behalf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Put text on the system clipboard (OSC 52).
    Copy(String),
    /// Write position, marks and settings to disk.
    Save,
    /// Switch graphics backend (`:set gfx …`).
    SetGfx(GfxKind),
    /// Fetch the list of translations on offer; answer with
    /// [`App::catalogue_loaded`].
    FetchCatalogue,
    /// Fetch one translation's text; answer with
    /// [`App::translation_fetched`].
    FetchTranslation(CatalogueItem),
    /// Play an ayah from its start; answer with [`App::audio_started`] or
    /// [`App::audio_failed`], then keep the app told with
    /// [`App::audio_tick`] and [`App::audio_finished`].
    PlayAyah { recitation: u32, at: AyahRef },
    PauseAudio,
    ResumeAudio,
    StopAudio,
    /// Fetch the reciters on offer; answer with [`App::reciters_loaded`].
    FetchReciters,
    /// Listen to the reader recite; answer with [`App::recite_started`] or
    /// [`App::recite_failed`], then pass on what is heard with
    /// [`App::recite_event`]. With a passage (surah, first ayah, last
    /// ayah) the reader has said what they will recite.
    StartRecite { passage: Option<(u16, u16, u16)> },
    /// Stop recording; the recogniser then finishes and says so.
    StopRecite,
    /// Get what tafsir `source` says about `at`, from disk or the network;
    /// answer with [`App::tafsir_loaded`].
    LoadTafsir { source: u32, at: AyahRef },
    /// Fetch the tafsirs on offer; answer with
    /// [`App::tafsir_sources_loaded`].
    FetchTafsirSources,
    /// Play faster or slower, in hundredths (100 is as recorded).
    SetSpeed(u16),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub text: String,
    pub error: bool,
}

/// Where to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    Ayah(AyahRef),
    Page(PageNo),
}

#[derive(Clone, Debug, Default)]
pub struct AppOptions {
    /// From the command line; wins over the saved position.
    pub start: Option<Start>,
    pub saved: Saved,
    /// From the command line; wins over the saved theme.
    pub theme: Option<PageTheme>,
    /// Shown once at startup (for example "demo data").
    pub notice: Option<String>,
    /// Open on the home screen.
    pub home: bool,
    /// Days since 1970-01-01, for the reading goal and hifz reviews.
    pub today: u32,
}

pub struct App {
    pub(crate) store: Box<dyn QuranStore>,
    pub(crate) renderer: Box<dyn PageRenderer>,
    pub(crate) gfx: Box<dyn Graphics>,

    pub info: MushafInfo,
    pub surahs: Vec<Surah>,

    pub mode: Mode,
    pub overlay: Overlay,
    /// The selected ayah.
    pub cur: AyahRef,
    /// The page on screen. Normally the page `cur` starts on.
    pub page: PageNo,
    /// Selected word in study view (index among the ayah's real words).
    pub word: usize,
    pub history: History,
    pub marks: BTreeMap<char, AyahRef>,
    pub theme: PageTheme,
    /// Arabic size steps (`+` / `-`).
    pub scale: i8,
    /// `:set pages ltr`: `l` (not `h`) turns the page forward.
    pub pages_ltr: bool,
    /// `z`: the reader shows the page alone, as large as the window allows.
    pub page_only: bool,
    /// `:set sharpen`, in tenths; `None` leaves the backend's default.
    pub sharpen: Option<u8>,
    pub count: Option<u32>,
    pub pending: Pending,
    pub search: SearchState,
    pub message: Option<Message>,
    pub quit: bool,
    effects: Vec<Effect>,
    /// What `:doctor` shows; `main` fills it in.
    pub doctor: Vec<Check>,

    /// Installed translations, built-in ones first.
    pub translations: Vec<Translation>,
    /// Id of the translation shown beside the page.
    pub primary: Option<String>,
    /// Installed translations left out of the compare view.
    pub hidden: BTreeSet<String>,
    /// Cursor in the compare view's list of translations.
    pub compare_sel: usize,
    /// Where `esc` returns to from the compare view.
    pub(crate) compare_from: Mode,
    /// A user translation `d` was pressed on once; a second `d` removes it.
    pub(crate) removing: Option<String>,
    /// Recitation: what is playing and how.
    pub listen: Listen,
    /// The reader's own recitation: what is heard.
    pub recite: Recite,
    /// The tafsir being read.
    pub tafsir: Tafsir,

    // Data caches (the store may hit a database on every call).
    pages: HashMap<PageNo, Rc<Page>>,
    ayahs: HashMap<AyahRef, Rc<Ayah>>,
    words: HashMap<AyahRef, Rc<Vec<WordInfo>>>,
    metas: HashMap<PageNo, PageMeta>,

    // Pixels.
    pub(crate) cache: RenderCache,
    /// Cropped or padded bitmaps, one per slot, reused while their key holds.
    pub(crate) composed: HashMap<u32, (u64, Rc<Bitmap>)>,
    /// Image requests of the frame being drawn (overlay backends).
    pub(crate) images: Vec<ImageRequest>,
    pub(crate) layer: ImageLayer,

    // The mouse.
    /// Clickable regions of the last frame, bottom to top.
    pub(crate) hits: Vec<(ratatui::layout::Rect, Hit)>,
    /// Where the open popup is, if one is.
    pub(crate) popup: Option<ratatui::layout::Rect>,
    /// The settings page, while a list opened from it covers it.
    pub(crate) settings_back: Option<Settings>,

    /// Pages read, the daily goal, recent surahs, what is memorised.
    pub progress: Progress,
    /// Days since 1970-01-01.
    pub today: u32,
    /// Open on the home screen rather than the last page.
    pub start_home: bool,
    /// The page-only view shows two facing pages.
    pub spread: bool,
    /// Playback speed, in hundredths.
    pub speed: u16,
    pub home: HomeState,
    pub journey: JourneyState,
    /// Juz number, first page and last page (built when first needed).
    pub(crate) juz_cache: Option<Rc<Vec<(u8, PageNo, PageNo)>>>,
    pub hifz: Hifz,
    /// The word lens is open on `word` of the selected ayah.
    pub lens: bool,
    pub(crate) lens_cache: Option<Rc<LensPlaces>>,
}

impl App {
    pub fn new(
        store: Box<dyn QuranStore>,
        renderer: Box<dyn PageRenderer>,
        gfx: Box<dyn Graphics>,
        opts: AppOptions,
    ) -> Result<Self> {
        let info = store.mushaf()?;
        let surahs = store.surahs()?;
        let first = surahs.first().ok_or_else(|| anyhow!("the mushaf data has no surahs"))?;
        let cur = AyahRef::new(first.number, 1);
        let mut app = Self {
            store,
            renderer,
            gfx,
            info,
            mode: Mode::Reader,
            overlay: Overlay::None,
            cur,
            page: 1,
            word: 0,
            history: History::new(),
            marks: opts.saved.marks.clone(),
            theme: opts.theme.or(opts.saved.theme).unwrap_or_default(),
            scale: opts.saved.scale.unwrap_or(0).clamp(SCALE_MIN, SCALE_MAX),
            pages_ltr: opts.saved.pages_ltr.unwrap_or(false),
            page_only: opts.saved.page_only.unwrap_or(false),
            sharpen: opts.saved.sharpen,
            count: None,
            pending: Pending::None,
            search: SearchState::default(),
            message: None,
            quit: false,
            effects: Vec::new(),
            doctor: Vec::new(),
            translations: Vec::new(),
            primary: None,
            hidden: opts.saved.hidden.iter().cloned().collect(),
            compare_sel: 0,
            compare_from: Mode::Reader,
            removing: None,
            listen: Listen {
                reciter: opts.saved.reciter.clone().unwrap_or_else(|| Listen::default().reciter),
                ..Listen::default()
            },
            recite: Recite::default(),
            tafsir: Tafsir {
                source: opts.saved.tafsir.clone().unwrap_or_else(|| Tafsir::default().source),
                ..Tafsir::default()
            },
            pages: HashMap::new(),
            ayahs: HashMap::new(),
            words: HashMap::new(),
            metas: HashMap::new(),
            cache: RenderCache::new(RENDER_CACHE_BYTES),
            composed: HashMap::new(),
            images: Vec::new(),
            layer: ImageLayer::new(),
            hits: Vec::new(),
            popup: None,
            settings_back: None,
            progress: Progress {
                read: opts.saved.read.clone(),
                today: opts.saved.today.unwrap_or((0, 0)),
                goal: opts.saved.goal.unwrap_or(crate::progress::DEFAULT_GOAL),
                recent: opts.saved.recent.clone(),
                hifz: opts.saved.hifz.clone(),
            },
            today: opts.today,
            start_home: opts.saved.start_home.unwrap_or(true),
            spread: opts.saved.spread.unwrap_or(false),
            speed: opts.saved.speed.filter(|s| SPEEDS.contains(s)).unwrap_or(100),
            home: HomeState::default(),
            journey: JourneyState::default(),
            juz_cache: None,
            hifz: Hifz::default(),
            lens: false,
            lens_cache: None,
            surahs,
        };
        app.gfx.set_sharpness(app.sharpen.map(|t| t as f32 / 10.0));
        app.progress.fit(app.info.pages);
        if app.speed != 100 {
            app.effects.push(Effect::SetSpeed(app.speed));
        }
        // The saved primary translation, if it is still installed.
        if let Some(id) = &opts.saved.translation {
            let _ = app.store.set_primary_translation(id);
        }
        app.refresh_translations();
        app.set_pos(cur)?;
        if let Some(text) = opts.notice {
            app.message = Some(Message { text, error: false });
        }
        let home = opts.home && opts.start.is_none();
        match opts.start {
            Some(Start::Ayah(at)) => {
                if let Err(e) = app.goto(at) {
                    app.fail(e);
                }
            }
            Some(Start::Page(p)) => {
                if let Err(e) = app.goto_page(p) {
                    app.fail(e);
                }
            }
            None => {
                // A saved position that no longer exists is silently dropped.
                if let Some(at) = opts.saved.last {
                    let _ = app.goto(at);
                }
            }
        }
        if home {
            app.open_home();
        }
        Ok(app)
    }

    // -- effects and messages ------------------------------------------------

    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// Show a message in the hint row until the next key.
    pub fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.message = Some(Message { text: text.into(), error });
    }

    /// The data the app reads (the doctor inspects it).
    pub fn store(&self) -> &dyn QuranStore {
        self.store.as_ref()
    }

    pub(crate) fn say(&mut self, text: impl Into<String>) {
        self.message = Some(Message { text: text.into(), error: false });
    }

    pub(crate) fn fail(&mut self, e: impl std::fmt::Display) {
        self.message = Some(Message { text: e.to_string(), error: true });
    }

    /// What to write back to the state file.
    pub fn saved(&self) -> Saved {
        Saved {
            last: Some(self.cur),
            theme: Some(self.theme),
            scale: Some(self.scale),
            pages_ltr: Some(self.pages_ltr),
            page_only: Some(self.page_only),
            sharpen: self.sharpen,
            translation: self.primary.clone(),
            hidden: self.hidden.iter().cloned().collect(),
            reciter: Some(self.listen.reciter.clone()),
            tafsir: Some(self.tafsir.source.clone()),
            marks: self.marks.clone(),
            start_home: Some(self.start_home),
            spread: Some(self.spread),
            speed: Some(self.speed),
            read: self.progress.read.clone(),
            today: Some(self.progress.today).filter(|t| t.0 > 0),
            goal: Some(self.progress.goal),
            recent: {
                let mut p = self.progress.clone();
                p.visit(self.cur);
                p.recent
            },
            hifz: self.progress.hifz.clone(),
        }
    }

    /// Terminal window title.
    pub fn title(&self) -> String {
        match (&self.overlay, self.mode) {
            (Overlay::Palette(_), _) => "quran-tty — jump".to_string(),
            (Overlay::Help(_), _) => "quran-tty — help".to_string(),
            (Overlay::Doctor, _) => "qtty doctor".to_string(),
            (Overlay::Catalogue(_), _) => "quran-tty — add a translation".to_string(),
            (Overlay::Reciters(_), _) => "quran-tty — reciters".to_string(),
            (Overlay::TafsirSources(_), _) => "quran-tty — choose a tafsir".to_string(),
            (Overlay::Settings(_), _) => "quran-tty — settings".to_string(),
            (_, Mode::Home) => "quran-tty".to_string(),
            (_, Mode::Journey) => "quran-tty — journey".to_string(),
            (_, Mode::Tafsir) => format!("quran-tty — {} {} · tafsir", self.surah_name(self.cur.surah), self.cur),
            (_, Mode::Search) => "quran-tty — search".to_string(),
            (_, Mode::Compare) => format!("quran-tty — {} {} · compare", self.surah_name(self.cur.surah), self.cur),
            (_, Mode::Study) => format!("quran-tty — {} · study", self.surah_name(self.cur.surah)),
            (_, Mode::Reader) => {
                format!("quran-tty — {} · page {}", self.surah_name(self.cur.surah), self.page)
            }
        }
    }

    // -- graphics --------------------------------------------------------------

    /// `:set sharpen`: change how much sixel pictures are sharpened, and
    /// send them again so the change shows at once.
    fn set_sharpen(&mut self, how: crate::jump::Sharpen) {
        use crate::jump::Sharpen;
        let Some(now) = self.gfx.sharpness() else {
            self.say(format!("sharpening is for sixel pages; the renderer is {}", self.gfx.name()));
            return;
        };
        let tenths = (now * 10.0).round() as i32;
        let max = (crate::gfx::sixel::MAX_SHARPEN * 10.0) as i32;
        self.sharpen = match how {
            Sharpen::Show => {
                self.say(format!("sharpen {:.1} · :set sharpen more, less, default or a number", now));
                return;
            }
            Sharpen::To(t) => Some(t),
            Sharpen::More => Some((tenths + 2).clamp(0, max) as u8),
            Sharpen::Less => Some((tenths - 2).clamp(0, max) as u8),
            Sharpen::Default => None,
        };
        self.gfx.set_sharpness(self.sharpen.map(|t| t as f32 / 10.0));
        self.layer.invalidate();
        let after = self.gfx.sharpness().unwrap_or(0.0);
        let note = if self.sharpen.is_none() { " (the default)" } else { "" };
        self.say(format!("sharpen {after:.1}{note}"));
    }

    pub fn gfx(&self) -> &dyn Graphics {
        self.gfx.as_ref()
    }

    /// Replace the backend. The caller hides the old images first
    /// ([`App::hide_images`]) and clears the terminal afterwards.
    pub fn set_gfx(&mut self, gfx: Box<dyn Graphics>) {
        self.gfx = gfx;
        self.gfx.set_sharpness(self.sharpen.map(|t| t as f32 / 10.0));
        self.cache.clear();
        self.composed.clear();
        self.layer.invalidate();
    }

    /// The terminal reported a (new) cell size.
    pub fn set_cell_px(&mut self, real: (u16, u16)) {
        let before = self.gfx.cell_px();
        self.gfx.set_cell_px(real);
        if self.gfx.cell_px() != before {
            self.cache.clear();
            self.composed.clear();
        }
    }

    /// The screen was cleared behind our back (resize): images must be sent
    /// again on the next flush.
    pub fn invalidate_images(&mut self) {
        self.layer.invalidate();
    }

    /// Send the image changes of the last drawn frame. Call right after
    /// `terminal.draw`. Does nothing for backends that paint cells.
    pub fn flush_images(&mut self, out: &mut dyn Write) -> io::Result<()> {
        self.layer.flush(out, self.gfx.as_mut(), &self.images).map(|_| ())
    }

    /// Remove every image from the terminal (before exit or a backend switch).
    pub fn hide_images(&mut self, out: &mut dyn Write) -> io::Result<()> {
        self.layer.hide_all(out, self.gfx.as_mut())
    }

    /// Image requests of the last drawn frame.
    pub fn image_requests(&self) -> &[ImageRequest] {
        &self.images
    }

    // -- data ------------------------------------------------------------------

    pub fn surah(&self, number: u16) -> Option<&Surah> {
        self.surahs.iter().find(|s| s.number == number)
    }

    fn surah_index(&self, number: u16) -> Option<usize> {
        self.surahs.iter().position(|s| s.number == number)
    }

    pub fn surah_name(&self, number: u16) -> &str {
        self.surah(number).map_or("?", |s| s.name_translit.as_str())
    }

    pub(crate) fn page_data(&mut self, number: PageNo) -> Result<Rc<Page>> {
        if let Some(p) = self.pages.get(&number) {
            return Ok(p.clone());
        }
        let p = Rc::new(self.store.page(number)?);
        if self.pages.len() >= 64 {
            self.pages.clear();
        }
        self.pages.insert(number, p.clone());
        Ok(p)
    }

    pub(crate) fn ayah_data(&mut self, at: AyahRef) -> Result<Rc<Ayah>> {
        if let Some(a) = self.ayahs.get(&at) {
            return Ok(a.clone());
        }
        let a = Rc::new(self.store.ayah(at)?);
        if self.ayahs.len() >= DATA_CACHE_ENTRIES {
            self.ayahs.clear();
        }
        self.ayahs.insert(at, a.clone());
        Ok(a)
    }

    /// All words of an ayah, the end marker included.
    pub(crate) fn words_of(&mut self, at: AyahRef) -> Result<Rc<Vec<WordInfo>>> {
        if let Some(w) = self.words.get(&at) {
            return Ok(w.clone());
        }
        let w = Rc::new(self.store.ayah_words(at)?);
        if self.words.len() >= DATA_CACHE_ENTRIES {
            self.words.clear();
        }
        self.words.insert(at, w.clone());
        Ok(w)
    }

    pub(crate) fn meta(&mut self, page: PageNo) -> Result<PageMeta> {
        if let Some(m) = self.metas.get(&page) {
            return Ok(m.clone());
        }
        let m = self.store.page_meta(page)?;
        self.metas.insert(page, m.clone());
        Ok(m)
    }

    /// Number of real words (no end marker) in an ayah.
    pub(crate) fn word_count(&mut self, at: AyahRef) -> usize {
        self.words_of(at).map_or(0, |w| w.iter().filter(|w| w.word.kind == WordKind::Word).count())
    }

    // -- movement --------------------------------------------------------------

    pub fn exists(&self, at: AyahRef) -> bool {
        self.surah(at.surah).is_some_and(|s| at.ayah >= 1 && at.ayah <= s.ayah_count)
    }

    pub fn next_ayah(&self, at: AyahRef) -> Option<AyahRef> {
        let i = self.surah_index(at.surah)?;
        if at.ayah < self.surahs[i].ayah_count {
            return Some(AyahRef::new(at.surah, at.ayah + 1));
        }
        self.surahs.get(i + 1).map(|s| AyahRef::new(s.number, 1))
    }

    pub fn prev_ayah(&self, at: AyahRef) -> Option<AyahRef> {
        let i = self.surah_index(at.surah)?;
        if at.ayah > 1 {
            return Some(AyahRef::new(at.surah, at.ayah - 1));
        }
        let prev = self.surahs.get(i.checked_sub(1)?)?;
        Some(AyahRef::new(prev.number, prev.ayah_count))
    }

    fn set_pos(&mut self, at: AyahRef) -> Result<()> {
        let page = self.store.page_of(at)?;
        self.cur = at;
        self.page = page;
        self.word = 0;
        Ok(())
    }

    fn check(&self, at: AyahRef) -> Result<()> {
        match self.surah(at.surah) {
            None => {
                let (a, b) = (self.surahs[0].number, self.surahs[self.surahs.len() - 1].number);
                bail!("no surah {} ({a}–{b})", at.surah)
            }
            Some(s) if at.ayah < 1 || at.ayah > s.ayah_count => {
                bail!("no ayah {at}: {} has {} ayahs", s.name_translit, s.ayah_count)
            }
            Some(_) => Ok(()),
        }
    }

    /// Move to an ayah without touching the jump history.
    pub fn goto(&mut self, at: AyahRef) -> Result<()> {
        self.check(at)?;
        self.set_pos(at)
    }

    /// Move to an ayah, remembering where we were for `ctrl-o`.
    pub fn jump(&mut self, at: AyahRef) -> Result<()> {
        self.check(at)?;
        let from = self.cur;
        self.set_pos(at)?;
        if from != at {
            self.history.push(from);
        }
        Ok(())
    }

    /// The first ayah that starts on `page` (falling back to the first ayah
    /// with any word on it).
    fn first_ayah_on(&mut self, page: PageNo) -> Result<AyahRef> {
        let data = self.page_data(page)?;
        let mut words = data.lines.iter().flat_map(|l| l.words.iter());
        if let Some(w) = words.find(|w| w.position == 1) {
            return Ok(w.at);
        }
        Ok(self.meta(page)?.first_ayah)
    }

    /// Show `page` with its first ayah selected (no history).
    pub fn goto_page(&mut self, page: PageNo) -> Result<()> {
        if page < 1 || page > self.info.pages {
            bail!("no page {page} (1–{})", self.info.pages);
        }
        let at = self.first_ayah_on(page)?;
        self.cur = at;
        self.page = page;
        self.word = 0;
        Ok(())
    }

    fn jump_page(&mut self, page: PageNo) -> Result<()> {
        let from = self.cur;
        self.goto_page(page)?;
        if from != self.cur {
            self.history.push(from);
        }
        Ok(())
    }

    /// `j` / `k`: move by ayah, turning the page when the ayah is on another.
    pub fn step_ayah(&mut self, delta: i64) -> Result<()> {
        let mut at = self.cur;
        for _ in 0..delta.unsigned_abs() {
            let next = if delta > 0 { self.next_ayah(at) } else { self.prev_ayah(at) };
            match next {
                Some(n) => at = n,
                None => break,
            }
        }
        if at == self.cur {
            self.say(if delta > 0 { "last ayah of the mushaf" } else { "first ayah of the mushaf" });
            return Ok(());
        }
        self.set_pos(at)
    }

    /// Turn pages: positive is forward in mushaf order.
    pub fn turn_page(&mut self, delta: i64) -> Result<()> {
        let target = (self.page as i64 + delta).clamp(1, self.info.pages as i64) as PageNo;
        if target == self.page {
            self.say(if delta > 0 { "last page" } else { "first page" });
            return Ok(());
        }
        self.goto_page(target)
    }

    /// `{` / `}`: to the start of this surah, then the previous / the next.
    pub fn step_surah(&mut self, delta: i64) -> Result<()> {
        let Some(mut i) = self.surah_index(self.cur.surah) else { return Ok(()) };
        let mut at = self.cur;
        for _ in 0..delta.unsigned_abs() {
            if delta < 0 {
                if at.ayah > 1 {
                    at.ayah = 1;
                } else if i > 0 {
                    i -= 1;
                    at = AyahRef::new(self.surahs[i].number, 1);
                }
            } else if i + 1 < self.surahs.len() {
                i += 1;
                at = AyahRef::new(self.surahs[i].number, 1);
            }
        }
        if at == self.cur {
            self.say(if delta > 0 { "last surah" } else { "first surah" });
            return Ok(());
        }
        self.jump(at)
    }

    /// `gg` / `G`: first / last ayah of the surah; with a count, that ayah.
    fn go_in_surah(&mut self, count: Option<u32>, last: bool) -> Result<()> {
        let Some(s) = self.surah(self.cur.surah) else { return Ok(()) };
        let n = match count {
            Some(n) => (n.clamp(1, s.ayah_count as u32)) as u16,
            None if last => s.ayah_count,
            None => 1,
        };
        self.jump(AyahRef::new(s.number, n))
    }

    fn go_back(&mut self) -> Result<()> {
        match self.history.back(self.cur) {
            Some(at) => self.set_pos(at),
            None => {
                self.say("no earlier jump");
                Ok(())
            }
        }
    }

    fn go_forward(&mut self) -> Result<()> {
        match self.history.forward(self.cur) {
            Some(at) => self.set_pos(at),
            None => {
                self.say("no later jump");
                Ok(())
            }
        }
    }

    /// `w` / `b` in study view. Runs over into the next or previous ayah.
    fn step_word(&mut self, delta: i64) -> Result<()> {
        for _ in 0..delta.unsigned_abs() {
            let n = self.word_count(self.cur);
            if delta > 0 {
                if self.word + 1 < n {
                    self.word += 1;
                } else if let Some(next) = self.next_ayah(self.cur) {
                    self.set_pos(next)?;
                } else {
                    break;
                }
            } else if self.word > 0 {
                self.word -= 1;
            } else if let Some(prev) = self.prev_ayah(self.cur) {
                self.set_pos(prev)?;
                self.word = self.word_count(prev).saturating_sub(1);
            } else {
                break;
            }
        }
        Ok(())
    }

    /// First page of a juz and the first ayah of the juz on it. The store has
    /// no juz index, so this searches the page metadata.
    pub(crate) fn juz_start(&mut self, juz: u32) -> Result<(PageNo, AyahRef)> {
        let (mut lo, mut hi) = (1u32, self.info.pages as u32);
        // First page whose juz is >= the one asked for.
        while lo < hi {
            let mid = (lo + hi) / 2;
            if (self.meta(mid as PageNo)?.juz as u32) < juz {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let page = lo as PageNo;
        let last_juz = self.meta(self.info.pages)?.juz;
        if juz < 1 || self.meta(page)?.juz as u32 != juz {
            bail!("no juz {juz} (1–{last_juz})");
        }
        // The juz may begin part-way down its first page.
        let data = self.page_data(page)?;
        let mut seen: Vec<AyahRef> = Vec::new();
        for w in data.lines.iter().flat_map(|l| l.words.iter()) {
            if seen.last() != Some(&w.at) {
                seen.push(w.at);
            }
        }
        for at in seen {
            if self.ayah_data(at)?.juz as u32 == juz {
                return Ok((page, at));
            }
        }
        Ok((page, self.first_ayah_on(page)?))
    }

    /// Carry out what a palette row or a typed target names.
    pub(crate) fn go_to(&mut self, target: &Target) -> Result<()> {
        match target {
            Target::Ayah(at) => self.jump(*at),
            Target::Surah(n) => self.jump(AyahRef::new(*n, 1)),
            Target::Page(p) => {
                if *p < 1 || *p > self.info.pages as u32 {
                    bail!("no page {p} (1–{})", self.info.pages);
                }
                self.jump_page(*p as PageNo)
            }
            Target::Juz(j) => {
                let (page, at) = self.juz_start(*j)?;
                let from = self.cur;
                self.check(at)?;
                self.cur = at;
                self.page = page;
                self.word = 0;
                if from != at {
                    self.history.push(from);
                }
                Ok(())
            }
            Target::Search(q) => {
                self.open_search();
                self.search.query = q.clone();
                self.run_search();
                self.search.editing = self.search.hits.is_empty();
                Ok(())
            }
        }
    }

    pub(crate) fn run_command(&mut self, cmd: &Command) {
        match cmd {
            Command::Quit => self.quit = true,
            Command::Doctor => self.overlay = Overlay::Doctor,
            Command::Reciter => self.open_reciters(),
            Command::Tafsir => self.open_tafsir_sources(),
            Command::Recite { test: false } => self.toggle_recite(),
            Command::Recite { test: true } => self.start_recite_test(),
            Command::Translation { add } => {
                self.open_compare();
                if *add {
                    self.open_catalogue();
                }
            }
            Command::Help => self.overlay = Overlay::Help(HelpState::default()),
            Command::Settings => self.open_settings(),
            Command::Home => self.open_home(),
            Command::Journey => self.open_journey(),
            Command::Review => self.start_review(),
            Command::SetGfx(kind) => self.effects.push(Effect::SetGfx(*kind)),
            Command::SetTheme(t) => {
                self.theme = *t;
                self.say(format!("{} page", t.name()));
            }
            Command::SetPages { ltr } => {
                self.pages_ltr = *ltr;
                self.say(if *ltr { "l turns the page forward" } else { "h turns the page forward" });
            }
            Command::SetSharpen(how) => self.set_sharpen(*how),
        }
    }

    // -- marks, clipboard, view settings -----------------------------------------

    /// The ayah that `m`, `y` and `Y` act on: the selected search result in
    /// search view, else the selected ayah.
    pub fn target_ayah(&self) -> AyahRef {
        if self.mode == Mode::Search {
            if let Some(hit) = self.search.hits.get(self.search.sel) {
                return hit.at;
            }
        }
        self.cur
    }

    fn set_mark(&mut self, letter: char) {
        let at = self.target_ayah();
        self.marks.insert(letter, at);
        self.effects.push(Effect::Save);
        self.say(format!("marked {at} as {letter}"));
    }

    fn copy_ref(&mut self) {
        let at = self.target_ayah();
        self.effects.push(Effect::Copy(at.to_string()));
        self.say(format!("copied {at}"));
    }

    fn copy_text(&mut self) -> Result<()> {
        let at = self.target_ayah();
        let text = self.ayah_data(at)?.text.clone();
        self.effects.push(Effect::Copy(text));
        self.say(format!("copied the text of {at}"));
        Ok(())
    }

    fn resize_arabic(&mut self, delta: i8) {
        let next = (self.scale + delta).clamp(SCALE_MIN, SCALE_MAX);
        if next == self.scale {
            self.say(if delta > 0 { "largest Arabic size" } else { "smallest Arabic size" });
        } else {
            self.scale = next;
            self.say(format!("Arabic size {next:+}"));
        }
    }

    /// Multiplier for Arabic font sizes and page zoom.
    pub fn zoom(&self) -> f32 {
        1.15f32.powi(self.scale as i32)
    }

    // -- input -----------------------------------------------------------------

    pub fn handle(&mut self, event: &Event) {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.key(*key),
            Event::Mouse(m) => self.mouse(*m),
            Event::Resize(..) => self.invalidate_images(),
            _ => {}
        }
    }

    pub fn key(&mut self, key: KeyEvent) {
        let before = (self.page, self.mode);
        self.key_inner(key);
        self.after_move(before);
        // Recitation follows the reader to another ayah.
        self.follow_selection();
        // So does the tafsir on screen.
        self.tafsir_follow();
    }

    /// After a key or a click: count pages read through, remember the
    /// surah, and start a new ayah hidden in hifz.
    pub(crate) fn after_move(&mut self, (page, mode): (PageNo, Mode)) {
        let reading = matches!(self.mode, Mode::Reader | Mode::Study) && matches!(mode, Mode::Reader | Mode::Study);
        // Turning to the next page (or spread) reads the one before.
        let ahead = self.page as i64 - page as i64;
        if reading && (ahead == 1 || (ahead == 2 && self.spread_on())) {
            for p in page..self.page {
                self.progress.page_read(p, self.today);
            }
            let today = self.progress.pages_today(self.today);
            if today == self.progress.goal {
                self.say(format!("{today} pages today: the daily goal is met"));
            }
        }
        if matches!(self.mode, Mode::Reader | Mode::Study) {
            self.progress.visit(self.cur);
        }
        self.hifz_follow();
    }

    /// Two facing pages are on screen.
    pub fn spread_on(&self) -> bool {
        self.spread && self.page_only && self.mode == Mode::Reader
    }

    fn key_inner(&mut self, key: KeyEvent) {
        self.message = None;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        let overlay = std::mem::replace(&mut self.overlay, Overlay::None);
        match overlay {
            Overlay::None => match self.mode {
                Mode::Home => self.home_key(key),
                Mode::Journey => self.journey_key(key),
                Mode::Search => self.search_key(key),
                Mode::Compare => self.compare_key(key),
                Mode::Tafsir => self.tafsir_key(key),
                Mode::Reader | Mode::Study => self.normal_key(key),
            },
            Overlay::Palette(mut p) => {
                if self.palette_key(&mut p, key) {
                    self.overlay = Overlay::Palette(p);
                }
            }
            Overlay::Help(mut h) => {
                if help_key(&mut h, key) {
                    self.overlay = Overlay::Help(h);
                }
            }
            Overlay::Marks { sel } => self.marks_key(sel, key),
            // Any key closes the doctor.
            Overlay::Doctor => {}
            Overlay::Catalogue(mut c) => {
                if self.catalogue_key(&mut c, key) {
                    self.overlay = Overlay::Catalogue(c);
                }
            }
            Overlay::Reciters(mut r) => {
                if self.reciters_key(&mut r, key) {
                    self.overlay = Overlay::Reciters(r);
                }
            }
            Overlay::TafsirSources(mut s) => {
                if self.tafsir_sources_key(&mut s, key) {
                    self.overlay = Overlay::TafsirSources(s);
                }
            }
            Overlay::Settings(mut s) => {
                if self.settings_key(&mut s, key) && matches!(self.overlay, Overlay::None) {
                    self.overlay = Overlay::Settings(s);
                }
            }
        }
        self.settings_return();
    }

    /// `Z`: two facing pages, or one.
    pub(crate) fn toggle_spread(&mut self) {
        self.spread = !self.spread || !self.page_only;
        self.page_only = true;
        self.mode = Mode::Reader;
        self.effects.push(Effect::Save);
        self.say(if self.spread { "two facing pages · Z for one, z for the panels" } else { "one page" });
    }

    fn unavailable(&mut self, what: &str) {
        self.say(format!("{what} not part of this build yet"));
    }

    fn normal_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match std::mem::take(&mut self.pending) {
            Pending::Mark => {
                self.count = None;
                match key.code {
                    KeyCode::Char(c) if c.is_ascii_alphabetic() && !ctrl => self.set_mark(c),
                    _ => self.say("mark cancelled"),
                }
                return;
            }
            Pending::G => {
                if key.code == KeyCode::Char('g') && !ctrl {
                    let count = self.count.take();
                    if let Err(e) = self.go_in_surah(count, false) {
                        self.fail(e);
                    }
                    return;
                }
                // Anything else: forget the `g` and treat the key normally.
            }
            Pending::None => {}
        }
        if let (KeyCode::Char(c @ '0'..='9'), false) = (key.code, ctrl) {
            if c != '0' || self.count.is_some() {
                let digit = c as u32 - '0' as u32;
                self.count = Some((self.count.unwrap_or(0) * 10 + digit).min(99_999));
                return;
            }
        }
        let count = self.count.take();
        let n = count.unwrap_or(1) as i64;
        let forward = if self.pages_ltr { -1 } else { 1 };
        // Two facing pages turn together.
        let turn = if self.spread_on() { 2 } else { 1 };
        let hifz = self.hifz.on() && self.mode == Mode::Reader;
        let result: Result<()> = match (key.code, ctrl) {
            (KeyCode::Char('o'), true) => self.go_back(),
            (KeyCode::Char('i'), true) | (KeyCode::Tab, _) => self.go_forward(),
            (_, true) => Ok(()),
            (KeyCode::Char('j') | KeyCode::Down, _) => self.step_ayah(n),
            (KeyCode::Char('k') | KeyCode::Up, _) => self.step_ayah(-n),
            (KeyCode::Char('h') | KeyCode::Left, _) => self.turn_page(forward * n * turn),
            (KeyCode::Char('l') | KeyCode::Right, _) => self.turn_page(-forward * n * turn),
            (KeyCode::PageDown, _) => self.turn_page(n * turn),
            (KeyCode::PageUp, _) => self.turn_page(-n * turn),
            (KeyCode::Char(' '), _) if hifz => {
                self.hifz_reveal(false);
                Ok(())
            }
            (KeyCode::Char('x'), _) if hifz => {
                self.hifz_reveal(true);
                Ok(())
            }
            (KeyCode::Enter, _) if hifz => {
                self.hifz_reveal_rest();
                Ok(())
            }
            (KeyCode::Esc, _) if self.lens => {
                self.close_lens();
                Ok(())
            }
            (KeyCode::Esc, _) if hifz => {
                self.cycle_hifz_off();
                Ok(())
            }
            (KeyCode::Char('~'), _) => {
                self.open_home();
                Ok(())
            }
            (KeyCode::Char('J'), _) => {
                self.open_journey();
                Ok(())
            }
            (KeyCode::Char('Z'), _) => {
                self.toggle_spread();
                Ok(())
            }
            (KeyCode::Char('<'), _) => {
                self.step_speed(-1);
                Ok(())
            }
            (KeyCode::Char('>'), _) => {
                self.step_speed(1);
                Ok(())
            }
            (KeyCode::Char('{'), _) => self.step_surah(-n),
            (KeyCode::Char('}'), _) => self.step_surah(n),
            (KeyCode::Char('g'), _) => {
                self.pending = Pending::G;
                self.count = count;
                Ok(())
            }
            (KeyCode::Char('G') | KeyCode::End, _) => self.go_in_surah(count, true),
            (KeyCode::Home, _) => self.go_in_surah(None, false),
            (KeyCode::Char(':'), _) => {
                self.open_palette("");
                Ok(())
            }
            (KeyCode::Char('/'), _) => {
                self.open_search();
                Ok(())
            }
            (KeyCode::Char('?'), _) => {
                self.overlay = Overlay::Help(HelpState::default());
                Ok(())
            }
            (KeyCode::Char('v'), _) => {
                self.mode = if self.mode == Mode::Reader { Mode::Study } else { Mode::Reader };
                Ok(())
            }
            (KeyCode::Char('w'), _) if self.mode == Mode::Study => self.step_word(n),
            (KeyCode::Char('b'), _) if self.mode == Mode::Study => self.step_word(-n),
            (KeyCode::Char('w'), _) => self.lens_step(n),
            (KeyCode::Char('b'), _) => self.lens_step(-n),
            (KeyCode::Char('m'), _) => {
                self.pending = Pending::Mark;
                self.say(format!("mark {}: type a letter", self.cur));
                Ok(())
            }
            (KeyCode::Char('\''), _) => {
                if self.marks.is_empty() {
                    self.say("no marks yet: m then a letter sets one");
                } else {
                    self.overlay = Overlay::Marks { sel: 0 };
                }
                Ok(())
            }
            (KeyCode::Char('y'), _) => {
                self.copy_ref();
                Ok(())
            }
            (KeyCode::Char('Y'), _) => self.copy_text(),
            (KeyCode::Char('c'), _) => {
                self.theme = self.theme.toggled();
                self.say(format!("{} page", self.theme.name()));
                Ok(())
            }
            (KeyCode::Char('+' | '='), _) => {
                self.resize_arabic(1);
                Ok(())
            }
            (KeyCode::Char('-' | '_' | '−'), _) => {
                self.resize_arabic(-1);
                Ok(())
            }
            (KeyCode::Char('n'), _) => self.next_hit(n),
            (KeyCode::Char('N'), _) => self.next_hit(-n),
            (KeyCode::Char('q'), _) => {
                self.quit = true;
                Ok(())
            }
            (KeyCode::Char(' '), _) => {
                self.toggle_play();
                Ok(())
            }
            (KeyCode::Char('R'), _) => {
                self.cycle_repeat();
                Ok(())
            }
            (KeyCode::Char('['), _) => {
                self.loop_start();
                Ok(())
            }
            (KeyCode::Char(']'), _) => {
                self.loop_end();
                Ok(())
            }
            (KeyCode::Char('H'), _) => {
                self.cycle_hifz();
                Ok(())
            }
            (KeyCode::Char('t'), _) => {
                self.open_tafsir();
                Ok(())
            }
            (KeyCode::Char('r'), _) => {
                self.toggle_recite();
                Ok(())
            }
            (KeyCode::Char('*'), _) => {
                self.unavailable("root data is");
                Ok(())
            }
            (KeyCode::Char('T'), _) => {
                self.open_compare();
                Ok(())
            }
            (KeyCode::Char(','), _) => {
                self.open_settings();
                Ok(())
            }
            (KeyCode::Char('z'), _) => {
                self.page_only = !self.page_only;
                self.mode = Mode::Reader;
                self.say(if self.page_only { "page only: z brings the panels back" } else { "page and panels" });
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(e) = result {
            self.fail(e);
        }
    }

    fn marks_key(&mut self, sel: usize, key: KeyEvent) {
        let keys: Vec<char> = self.marks.keys().copied().collect();
        let sel = sel.min(keys.len().saturating_sub(1));
        let go = |app: &mut App, letter: char| match app.marks.get(&letter).copied() {
            Some(at) => {
                if let Err(e) = app.jump(at) {
                    app.fail(e);
                } else if app.mode == Mode::Search {
                    app.mode = Mode::Reader;
                }
            }
            None => app.say(format!("no mark {letter}")),
        };
        match key.code {
            KeyCode::Esc => {}
            KeyCode::Char('\'') => {
                if let Err(e) = self.go_back() {
                    self.fail(e);
                }
            }
            KeyCode::Char(c) if c.is_ascii_alphabetic() => go(self, c),
            KeyCode::Enter => {
                if let Some(&c) = keys.get(sel) {
                    go(self, c);
                }
            }
            KeyCode::Down => self.overlay = Overlay::Marks { sel: (sel + 1).min(keys.len().saturating_sub(1)) },
            KeyCode::Up => self.overlay = Overlay::Marks { sel: sel.saturating_sub(1) },
            KeyCode::Delete | KeyCode::Backspace => {
                if let Some(c) = keys.get(sel) {
                    self.marks.remove(c);
                    self.effects.push(Effect::Save);
                    self.say(format!("removed mark {c}"));
                    if !self.marks.is_empty() {
                        self.overlay = Overlay::Marks { sel: sel.min(self.marks.len() - 1) };
                    }
                }
            }
            _ => self.overlay = Overlay::Marks { sel },
        }
    }
}

/// Keys of the help overlay. Returns whether it stays open.
fn help_key(h: &mut HelpState, key: KeyEvent) -> bool {
    if h.filtering {
        match key.code {
            KeyCode::Esc => {
                h.filtering = false;
                h.filter.clear();
            }
            KeyCode::Enter => h.filtering = false,
            KeyCode::Backspace => {
                if h.filter.pop().is_none() {
                    h.filtering = false;
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => h.filter.push(c),
            _ => {}
        }
        h.scroll = 0;
        return true;
    }
    match key.code {
        KeyCode::Char('/') => {
            h.filtering = true;
            true
        }
        KeyCode::Esc if !h.filter.is_empty() => {
            h.filter.clear();
            h.scroll = 0;
            true
        }
        KeyCode::Char('j') | KeyCode::Down => {
            h.scroll = h.scroll.saturating_add(1);
            true
        }
        KeyCode::Char('k') | KeyCode::Up => {
            h.scroll = h.scroll.saturating_sub(1);
            true
        }
        KeyCode::Esc | KeyCode::Char('q' | '?') | KeyCode::Enter => false,
        _ => true,
    }
}

/// Scope names as shown on the search chips.
pub fn scope_name(scope: SearchScope) -> &'static str {
    match scope {
        SearchScope::Translation => "translation",
        SearchScope::Arabic => "arabic",
    }
}
