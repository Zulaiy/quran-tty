//! Read access to `quran-tty.db`, the normalised Quran database.
//!
//! `quran-tty.db` is built by `scripts/build_db.py` from the QUL layout of the
//! Madinah 1405H mushaf ("QPC V1"), the quran.com word data and a
//! translation; `docs/DATA.md` describes the schema and where every column
//! comes from. This crate only reads it.
//!
//! ```no_run
//! use quran_tty_core::{AyahRef, QuranStore};
//!
//! let store = quran_tty_data::Store::open_default()?;
//! let page = store.page(store.page_of(AyahRef::new(2, 255))?)?;
//! println!("page {} has {} lines", page.number, page.lines.len());
//! println!("its font is {}", store.page_font_path(page.number).display());
//! # Ok::<(), quran_tty_core::Error>(())
//! ```

pub mod fold;
mod search;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};
use quran_tty_core::{
    Ayah, AyahRef, Line, LineKind, MushafInfo, Page, PageMeta, PageNo, QuranStore, Result,
    Revelation, SearchHit, SearchScope, Surah, Word, WordInfo, WordKind,
};

/// File name of the database inside the data directory.
pub const DB_FILE: &str = "quran-tty.db";

/// `PRAGMA application_id` of a quran-tty database ("tq01").
const APPLICATION_ID: i64 = 0x7471_3031;
/// `PRAGMA user_version` this crate understands.
const SCHEMA_VERSION: i64 = 1;

/// The directory quran-tty keeps its data in.
///
/// `$QURAN_TTY_DATA_DIR` if set, else `./data` if that directory exists, else the
/// platform data directory: `%APPDATA%\quran-tty` on Windows,
/// `~/Library/Application Support/quran-tty` on macOS, `$XDG_DATA_HOME/quran-tty` or
/// `~/.local/share/quran-tty` elsewhere.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("QURAN_TTY_DATA_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    let local = PathBuf::from("data");
    if local.is_dir() {
        return local;
    }
    platform_data_dir()
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

#[cfg(windows)]
fn platform_data_dir() -> PathBuf {
    env_path("APPDATA")
        .or_else(|| env_path("USERPROFILE").map(|p| p.join("AppData").join("Roaming")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("quran-tty")
}

#[cfg(target_os = "macos")]
fn platform_data_dir() -> PathBuf {
    env_path("HOME")
        .map(|p| p.join("Library").join("Application Support"))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("quran-tty")
}

#[cfg(not(any(windows, target_os = "macos")))]
fn platform_data_dir() -> PathBuf {
    env_path("XDG_DATA_HOME")
        .or_else(|| env_path("HOME").map(|p| p.join(".local").join("share")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("quran-tty")
}

/// Which Unicode spelling [`Word::text`] carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WordText {
    /// Uthmani text as quran.com writes it (the Tanzil encoding: sukun is
    /// U+0652, sequential tanween is tanween + U+06ED). The default.
    #[default]
    Uthmani,
    /// The King Fahd Complex "Hafs" Unicode encoding (sukun is U+06E1, open
    /// tanween is U+08F0..U+08F2, the pause mark is attached without a space).
    /// This is the encoding the KFGQPC and DigitalKhatt Unicode fonts expect.
    QpcHafs,
    /// Modern (imlaei) spelling with vowel marks.
    Imlaei,
}

impl WordText {
    fn column(self) -> &'static str {
        match self {
            WordText::Uthmani => "text",
            WordText::QpcHafs => "coalesce(text_qpc, text)",
            WordText::Imlaei => "coalesce(text_imlaei, text)",
        }
    }
}

/// One installed translation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationInfo {
    /// Stable id, e.g. `en.pickthall`.
    pub id: String,
    /// BCP 47 language tag.
    pub language: String,
    pub name: String,
    pub translator: String,
    pub year: Option<u16>,
    /// True for right-to-left languages.
    pub rtl: bool,
    pub licence: String,
    /// True for the translation the database marks as its default.
    pub is_default: bool,
}

/// One row of the `sources` table: where data came from and its licence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    pub id: String,
    pub title: String,
    pub provides: String,
    pub url: String,
    /// ISO-8601 UTC time of the (first) fetch.
    pub fetched_at: Option<String>,
    pub licence: String,
    pub licence_url: Option<String>,
    /// True when content from this source is inside `quran-tty.db` itself.
    pub bundled: bool,
    pub note: Option<String>,
}

/// An open `quran-tty.db`.
///
/// Opening is cheap (a few milliseconds): nothing is loaded up front except
/// the one-row mushaf description. All reads go through cached prepared
/// statements. A `Store` is `Send` but not `Sync`; open one per thread.
pub struct Store {
    conn: Connection,
    data_dir: PathBuf,
    mushaf: MushafInfo,
    font_pattern: String,
    translation: Option<String>,
    word_text: WordText,
    /// `user.db` beside the main database: translations the user added.
    /// The verified database itself is never written to.
    user: Option<Connection>,
    /// The primary translation lives in `user.db`.
    user_primary: bool,
}

/// File name of the user's own additions, beside [`DB_FILE`].
pub const USER_DB_FILE: &str = "user.db";

const USER_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS translations (
    id         TEXT PRIMARY KEY,
    language   TEXT NOT NULL,
    name       TEXT NOT NULL,
    translator TEXT NOT NULL,
    year       INTEGER,
    direction  TEXT NOT NULL DEFAULT 'ltr',
    licence    TEXT NOT NULL,
    added_at   TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS translation_texts (
    translation_id TEXT NOT NULL REFERENCES translations(id),
    surah          INTEGER NOT NULL,
    ayah           INTEGER NOT NULL,
    text           TEXT NOT NULL,
    text_folded    TEXT NOT NULL,
    PRIMARY KEY (translation_id, surah, ayah)
) WITHOUT ROWID;
";

fn open_user_db(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
    conn.execute_batch(USER_SCHEMA).with_context(|| format!("preparing {}", path.display()))?;
    conn.set_prepared_statement_cache_capacity(16);
    Ok(conn)
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("data_dir", &self.data_dir)
            .field("mushaf", &self.mushaf.id)
            .field("translation", &self.translation)
            .field("word_text", &self.word_text)
            .finish()
    }
}

impl Store {
    /// Open the database file at `path` read-only. Fonts are looked for in
    /// `fonts/` beside it.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if !path.is_file() {
            bail!(
                "Quran database not found at {}; build it with `python3 -I scripts/build_db.py all` \
                 or point QURAN_TTY_DATA_DIR at a directory that holds {DB_FILE}",
                path.display()
            );
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags)
            .with_context(|| format!("opening {}", path.display()))?;
        conn.set_prepared_statement_cache_capacity(64);

        let app_id: i64 = conn
            .query_row("PRAGMA application_id", [], |r| r.get(0))
            .with_context(|| format!("{} is not a readable SQLite database", path.display()))?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if app_id != APPLICATION_ID {
            bail!(
                "{} is not a quran-tty database (application id {app_id:#x})",
                path.display()
            );
        }
        if version != SCHEMA_VERSION {
            bail!(
                "{} has schema version {version}, this build of quran-tty reads version {SCHEMA_VERSION}; \
                 rebuild the database",
                path.display()
            );
        }

        let (mushaf, font_pattern) = conn
            .query_row(
                "SELECT id, name, pages, lines_per_page, font_pattern FROM mushaf LIMIT 1",
                [],
                |r| {
                    Ok((
                        MushafInfo {
                            id: r.get(0)?,
                            name: r.get(1)?,
                            pages: r.get(2)?,
                            lines_per_page: r.get(3)?,
                        },
                        r.get::<_, String>(4)?,
                    ))
                },
            )
            .context("reading the mushaf description")?;
        let translation: Option<String> = conn
            .query_row(
                "SELECT id FROM translations ORDER BY is_default DESC, id LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;

        let data_dir = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
        // Additions from earlier sessions, if any. A damaged file is
        // ignored rather than stopping the reader from opening.
        let user_path = data_dir.join(USER_DB_FILE);
        let user = if user_path.is_file() { open_user_db(&user_path).ok() } else { None };
        Ok(Self {
            conn,
            data_dir,
            mushaf,
            font_pattern,
            translation,
            word_text: WordText::default(),
            user,
            user_primary: false,
        })
    }

    /// Open `quran-tty.db` in [`data_dir()`].
    pub fn open_default() -> Result<Self> {
        Self::open(data_dir().join(DB_FILE))
    }

    /// The directory the database was opened from.
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// `<data dir>/fonts`.
    pub fn fonts_dir(&self) -> PathBuf {
        self.data_dir.join("fonts")
    }

    /// The font file that draws the glyph codes of one page, e.g.
    /// `<data dir>/fonts/qpc-v1/p42.ttf`. The file may not exist if the fonts
    /// were not downloaded; check before loading.
    pub fn page_font_path(&self, page: PageNo) -> PathBuf {
        let rel = self.font_pattern.replace("{page}", &page.to_string());
        let mut path = self.fonts_dir();
        path.extend(rel.split('/'));
        path
    }

    /// Choose the spelling [`Word::text`] carries from now on.
    pub fn set_word_text(&mut self, variant: WordText) {
        self.word_text = variant;
    }

    /// Builder form of [`Store::set_word_text`].
    pub fn with_word_text(mut self, variant: WordText) -> Self {
        self.word_text = variant;
        self
    }

    pub fn word_text(&self) -> WordText {
        self.word_text
    }

    /// Every translation in the database, the default one first.
    pub fn translations(&self) -> Result<Vec<TranslationInfo>> {
        let mut st = self.conn.prepare_cached(
            "SELECT id, language, name, translator, year, direction, licence, is_default \
             FROM translations ORDER BY is_default DESC, id",
        )?;
        let rows = st.query_map([], |r| {
            Ok(TranslationInfo {
                id: r.get(0)?,
                language: r.get(1)?,
                name: r.get(2)?,
                translator: r.get(3)?,
                year: r.get(4)?,
                rtl: r.get::<_, String>(5)? == "rtl",
                licence: r.get(6)?,
                is_default: r.get::<_, i64>(7)? != 0,
            })
        })?;
        let mut all: Vec<TranslationInfo> = rows.collect::<rusqlite::Result<_>>()?;
        all.extend(self.user_translations()?);
        Ok(all)
    }

    /// Translations the user added (stored in `user.db`), oldest first.
    pub fn user_translations(&self) -> Result<Vec<TranslationInfo>> {
        let Some(user) = &self.user else { return Ok(Vec::new()) };
        let mut st = user.prepare_cached(
            "SELECT id, language, name, translator, year, direction, licence \
             FROM translations ORDER BY added_at, id",
        )?;
        let rows = st.query_map([], |r| {
            Ok(TranslationInfo {
                id: r.get(0)?,
                language: r.get(1)?,
                name: r.get(2)?,
                translator: r.get(3)?,
                year: r.get(4)?,
                rtl: r.get::<_, String>(5)? == "rtl",
                licence: r.get(6)?,
                is_default: false,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn is_builtin_translation(&self, id: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM translations WHERE id = ?1", [id], |_| Ok(()))
            .optional()?
            .is_some())
    }

    fn is_user_translation(&self, id: &str) -> Result<bool> {
        let Some(user) = &self.user else { return Ok(false) };
        Ok(user.query_row("SELECT 1 FROM translations WHERE id = ?1", [id], |_| Ok(())).optional()?.is_some())
    }

    /// The connection that holds the primary translation's text.
    pub(crate) fn translation_conn(&self) -> &Connection {
        match (&self.user, self.user_primary) {
            (Some(user), true) => user,
            _ => &self.conn,
        }
    }

    /// Add (or replace) a user translation. `texts` holds one entry per
    /// ayah, in mushaf order.
    pub fn add_translation(&mut self, info: &TranslationInfo, texts: &[String]) -> Result<()> {
        if info.id.trim().is_empty() {
            bail!("a translation needs an id");
        }
        if self.is_builtin_translation(&info.id)? {
            bail!("{:?} is a built-in translation and cannot be replaced", info.id);
        }
        let refs: Vec<(u16, u16)> = {
            let mut st = self.conn.prepare_cached("SELECT surah, ayah FROM ayahs ORDER BY id")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        if texts.len() != refs.len() {
            bail!("a translation needs {} ayahs, this one has {}", refs.len(), texts.len());
        }
        if self.user.is_none() {
            self.user = Some(open_user_db(&self.data_dir.join(USER_DB_FILE))?);
        }
        let user = self.user.as_mut().expect("just opened");
        let tx = user.transaction()?;
        tx.execute("DELETE FROM translation_texts WHERE translation_id = ?1", [&info.id])?;
        tx.execute("DELETE FROM translations WHERE id = ?1", [&info.id])?;
        tx.execute(
            "INSERT INTO translations (id, language, name, translator, year, direction, licence, added_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
            params![
                info.id,
                info.language,
                info.name,
                info.translator,
                info.year,
                if info.rtl { "rtl" } else { "ltr" },
                info.licence
            ],
        )?;
        {
            let mut st = tx.prepare(
                "INSERT INTO translation_texts (translation_id, surah, ayah, text, text_folded) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for ((surah, ayah), text) in refs.iter().zip(texts) {
                st.execute(params![info.id, surah, ayah, text, fold::fold_latin(text)])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Remove a translation the user added.
    pub fn delete_translation(&mut self, id: &str) -> Result<()> {
        if self.is_builtin_translation(id)? {
            bail!("{id:?} is built in and cannot be removed");
        }
        if !self.is_user_translation(id)? {
            bail!("translation {id:?} is not installed");
        }
        let user = self.user.as_mut().expect("checked above");
        let tx = user.transaction()?;
        tx.execute("DELETE FROM translation_texts WHERE translation_id = ?1", [id])?;
        tx.execute("DELETE FROM translations WHERE id = ?1", [id])?;
        tx.commit()?;
        // Fall back to the database's default if the primary was removed.
        if self.translation.as_deref() == Some(id) {
            self.user_primary = false;
            self.translation = self
                .conn
                .query_row("SELECT id FROM translations ORDER BY is_default DESC, id LIMIT 1", [], |r| r.get(0))
                .optional()?;
        }
        Ok(())
    }

    /// Attach the primary translation when it lives in `user.db` (the main
    /// query can only join the built-in ones).
    fn with_user_translation(&self, mut ayah: Ayah) -> Result<Ayah> {
        if let (true, Some(user), Some(id)) = (self.user_primary, &self.user, &self.translation) {
            let mut st = user.prepare_cached(
                "SELECT text FROM translation_texts WHERE translation_id = ?1 AND surah = ?2 AND ayah = ?3",
            )?;
            ayah.translation = st.query_row(params![id, ayah.at.surah, ayah.at.ayah], |r| r.get(0)).optional()?;
        }
        Ok(ayah)
    }

    fn with_user_translations(&self, ayahs: Vec<Ayah>) -> Result<Vec<Ayah>> {
        if !self.user_primary {
            return Ok(ayahs);
        }
        ayahs.into_iter().map(|a| self.with_user_translation(a)).collect()
    }

    /// Id of the translation that [`Ayah::translation`] and translation
    /// search use, if any translation is installed.
    pub fn translation_id(&self) -> Option<&str> {
        self.translation.as_deref()
    }

    /// Use another installed translation for [`Ayah::translation`] and search.
    pub fn set_translation(&mut self, id: &str) -> Result<()> {
        if self.is_builtin_translation(id)? {
            self.translation = Some(id.to_owned());
            self.user_primary = false;
            Ok(())
        } else if self.is_user_translation(id)? {
            self.translation = Some(id.to_owned());
            self.user_primary = true;
            Ok(())
        } else {
            bail!("translation {id:?} is not installed")
        }
    }

    /// Text of one ayah in a named translation.
    pub fn translation_text(&self, id: &str, at: AyahRef) -> Result<Option<String>> {
        let mut st = self.conn.prepare_cached(
            "SELECT text FROM translation_texts WHERE translation_id = ?1 AND surah = ?2 AND ayah = ?3",
        )?;
        let builtin: Option<String> = st.query_row(params![id, at.surah, at.ayah], |r| r.get(0)).optional()?;
        if builtin.is_some() {
            return Ok(builtin);
        }
        let Some(user) = &self.user else { return Ok(None) };
        let mut st = user.prepare_cached(
            "SELECT text FROM translation_texts WHERE translation_id = ?1 AND surah = ?2 AND ayah = ?3",
        )?;
        Ok(st.query_row(params![id, at.surah, at.ayah], |r| r.get(0)).optional()?)
    }

    /// Where the data came from and under which licences.
    pub fn sources(&self) -> Result<Vec<SourceInfo>> {
        let mut st = self.conn.prepare_cached(
            "SELECT id, title, provides, url, fetched_at, licence, licence_url, bundled, note \
             FROM sources ORDER BY bundled DESC, id",
        )?;
        let rows = st.query_map([], |r| {
            Ok(SourceInfo {
                id: r.get(0)?,
                title: r.get(1)?,
                provides: r.get(2)?,
                url: r.get(3)?,
                fetched_at: r.get(4)?,
                licence: r.get(5)?,
                licence_url: r.get(6)?,
                bundled: r.get::<_, i64>(7)? != 0,
                note: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A value of the `meta` table (`built_at`, `schema_version`, `repairs`, ...).
    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    /// One surah's metadata.
    pub fn surah(&self, number: u16) -> Result<Surah> {
        let mut st = self
            .conn
            .prepare_cached(&format!("{SURAH_SELECT} WHERE number = ?1"))?;
        st.query_row([number], surah_from_row)
            .optional()?
            .ok_or_else(|| anyhow!("there is no surah {number}"))
    }

    /// The page that carries a surah's title band. For 21 surahs this is the
    /// page before [`Surah::first_page`], because the band is the last line of
    /// that page and ayah 1 starts overleaf.
    pub fn surah_title_page(&self, number: u16) -> Result<PageNo> {
        self.conn
            .query_row(
                "SELECT title_page FROM surahs WHERE number = ?1",
                [number],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| anyhow!("there is no surah {number}"))
    }

    /// First ayah of a juz (1..=30) and the page it is on.
    pub fn juz_start(&self, juz: u8) -> Result<(AyahRef, PageNo)> {
        let mut st = self.conn.prepare_cached(
            "SELECT surah, ayah, page FROM ayahs WHERE juz = ?1 ORDER BY id LIMIT 1",
        )?;
        st.query_row([juz], |r| {
            Ok((AyahRef::new(r.get(0)?, r.get(1)?), r.get(2)?))
        })
        .optional()?
        .ok_or_else(|| anyhow!("there is no juz {juz}"))
    }

    /// First ayah of a hizb (1..=60) and the page it is on.
    pub fn hizb_start(&self, hizb: u8) -> Result<(AyahRef, PageNo)> {
        let mut st = self.conn.prepare_cached(
            "SELECT surah, ayah, page FROM ayahs WHERE hizb = ?1 ORDER BY id LIMIT 1",
        )?;
        st.query_row([hizb], |r| {
            Ok((AyahRef::new(r.get(0)?, r.get(1)?), r.get(2)?))
        })
        .optional()?
        .ok_or_else(|| anyhow!("there is no hizb {hizb}"))
    }

    /// The ayah before or after `at` in mushaf order, crossing surah
    /// boundaries; `None` at either end of the Quran.
    pub fn neighbour(&self, at: AyahRef, forward: bool) -> Result<Option<AyahRef>> {
        let sql = if forward {
            "SELECT b.surah, b.ayah FROM ayahs a JOIN ayahs b ON b.id = a.id + 1 WHERE a.surah = ?1 AND a.ayah = ?2"
        } else {
            "SELECT b.surah, b.ayah FROM ayahs a JOIN ayahs b ON b.id = a.id - 1 WHERE a.surah = ?1 AND a.ayah = ?2"
        };
        let mut st = self.conn.prepare_cached(sql)?;
        Ok(st
            .query_row(params![at.surah, at.ayah], |r| {
                Ok(AyahRef::new(r.get(0)?, r.get(1)?))
            })
            .optional()?)
    }

    /// Every ayah that has at least one word on `page`, in order.
    pub fn page_ayahs(&self, page: PageNo) -> Result<Vec<Ayah>> {
        self.check_page(page)?;
        let mut st = self.conn.prepare_cached(&format!(
            "{AYAH_SELECT} WHERE a.id BETWEEN \
               (SELECT x.id FROM ayahs x JOIN pages p ON x.surah = p.first_surah AND x.ayah = p.first_ayah WHERE p.page = ?2) AND \
               (SELECT x.id FROM ayahs x JOIN pages p ON x.surah = p.last_surah AND x.ayah = p.last_ayah WHERE p.page = ?2) \
             ORDER BY a.id"
        ))?;
        let rows = st.query_map(params![self.translation, page], ayah_from_row)?;
        self.with_user_translations(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn check_page(&self, page: PageNo) -> Result<()> {
        if page == 0 || page > self.mushaf.pages {
            bail!("page {page} is out of range 1..={}", self.mushaf.pages);
        }
        Ok(())
    }

    fn word_select(&self) -> String {
        format!(
            "SELECT id, surah, ayah, position, kind, {}, glyph, page, translit, gloss FROM words",
            self.word_text.column()
        )
    }

    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }
}

const SURAH_SELECT: &str =
    "SELECT number, name_ar, name_translit, name_en, ayah_count, revelation, first_page FROM surahs";

/// `?1` is the translation id (may be NULL).
const AYAH_SELECT: &str =
    "SELECT a.surah, a.ayah, a.text, a.page, a.juz, a.hizb, a.transliteration, t.text \
     FROM ayahs a LEFT JOIN translation_texts t \
       ON t.translation_id = ?1 AND t.surah = a.surah AND t.ayah = a.ayah";

fn surah_from_row(r: &Row<'_>) -> rusqlite::Result<Surah> {
    let revelation: String = r.get(5)?;
    Ok(Surah {
        number: r.get(0)?,
        name_ar: r.get(1)?,
        name_translit: r.get(2)?,
        name_en: r.get(3)?,
        ayah_count: r.get(4)?,
        revelation: if revelation == "medinan" {
            Revelation::Medinan
        } else {
            Revelation::Meccan
        },
        first_page: r.get(6)?,
    })
}

fn ayah_from_row(r: &Row<'_>) -> rusqlite::Result<Ayah> {
    Ok(Ayah {
        at: AyahRef::new(r.get(0)?, r.get(1)?),
        text: r.get(2)?,
        page: r.get(3)?,
        juz: r.get(4)?,
        hizb: r.get(5)?,
        transliteration: r.get(6)?,
        translation: r.get(7)?,
    })
}

/// Columns as in [`Store::word_select`].
fn word_from_row(r: &Row<'_>) -> rusqlite::Result<WordInfo> {
    let kind: String = r.get(4)?;
    Ok(WordInfo {
        word: Word {
            id: r.get(0)?,
            at: AyahRef::new(r.get(1)?, r.get(2)?),
            position: r.get(3)?,
            kind: if kind == "end" {
                WordKind::AyahEnd
            } else {
                WordKind::Word
            },
            text: r.get(5)?,
            glyph: r.get(6)?,
            page: r.get(7)?,
        },
        transliteration: r.get(8)?,
        gloss: r.get(9)?,
    })
}

impl QuranStore for Store {
    fn mushaf(&self) -> Result<MushafInfo> {
        Ok(self.mushaf.clone())
    }

    fn surahs(&self) -> Result<Vec<Surah>> {
        let mut st = self
            .conn
            .prepare_cached(&format!("{SURAH_SELECT} ORDER BY number"))?;
        let rows = st.query_map([], surah_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn page(&self, number: PageNo) -> Result<Page> {
        self.check_page(number)?;

        struct Slot {
            number: u8,
            kind: String,
            centered: bool,
            first: Option<u32>,
            last: Option<u32>,
            surah: Option<u16>,
        }
        let mut st = self.conn.prepare_cached(
            "SELECT line, type, centered, first_word_id, last_word_id, surah FROM lines WHERE page = ?1 ORDER BY line",
        )?;
        let slots = st
            .query_map([number], |r| {
                Ok(Slot {
                    number: r.get(0)?,
                    kind: r.get(1)?,
                    centered: r.get::<_, i64>(2)? != 0,
                    first: r.get(3)?,
                    last: r.get(4)?,
                    surah: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if slots.is_empty() {
            bail!("page {number} has no lines in the database");
        }

        // All words of the page in one primary-key range scan.
        let lo = slots.iter().filter_map(|s| s.first).min();
        let hi = slots.iter().filter_map(|s| s.last).max();
        let mut words: Vec<Word> = Vec::new();
        if let (Some(lo), Some(hi)) = (lo, hi) {
            words.reserve((hi - lo + 1) as usize);
            let mut st = self.conn.prepare_cached(&format!(
                "{} WHERE id BETWEEN ?1 AND ?2 ORDER BY id",
                self.word_select()
            ))?;
            for w in st.query_map([lo, hi], word_from_row)? {
                words.push(w?.word);
            }
            if words.len() != (hi - lo + 1) as usize {
                bail!(
                    "page {number}: expected words {lo}..={hi}, found {}",
                    words.len()
                );
            }
        }

        let mut lines = Vec::with_capacity(slots.len());
        let mut rest = words.into_iter();
        let mut next = lo.unwrap_or(0);
        for s in slots {
            let (kind, line_words) = match s.kind.as_str() {
                "surah_name" => {
                    let surah = s.surah.ok_or_else(|| {
                        anyhow!(
                            "page {number} line {}: surah name line without a surah",
                            s.number
                        )
                    })?;
                    (LineKind::SurahName { surah }, Vec::new())
                }
                "basmala" => (LineKind::Basmala, Vec::new()),
                "ayah" => {
                    let (first, last) = match (s.first, s.last) {
                        (Some(a), Some(b)) if a <= b => (a, b),
                        _ => bail!(
                            "page {number} line {}: text line without a word range",
                            s.number
                        ),
                    };
                    if first != next {
                        bail!(
                            "page {number} line {}: starts at word {first}, expected {next}",
                            s.number
                        );
                    }
                    next = last + 1;
                    (
                        LineKind::Ayahs,
                        rest.by_ref().take((last - first + 1) as usize).collect(),
                    )
                }
                other => bail!(
                    "page {number} line {}: unknown line type {other:?}",
                    s.number
                ),
            };
            lines.push(Line {
                number: s.number,
                kind,
                centered: s.centered,
                words: line_words,
            });
        }
        Ok(Page { number, lines })
    }

    fn page_meta(&self, number: PageNo) -> Result<PageMeta> {
        self.check_page(number)?;
        let mut st = self.conn.prepare_cached(
            "SELECT juz, hizb, first_surah, first_ayah, last_surah, last_ayah FROM pages WHERE page = ?1",
        )?;
        st.query_row([number], |r| {
            Ok(PageMeta {
                number,
                juz: r.get(0)?,
                hizb: r.get(1)?,
                first_ayah: AyahRef::new(r.get(2)?, r.get(3)?),
                last_ayah: AyahRef::new(r.get(4)?, r.get(5)?),
            })
        })
        .optional()?
        .ok_or_else(|| anyhow!("page {number} is missing from the database"))
    }

    fn page_of(&self, at: AyahRef) -> Result<PageNo> {
        let mut st = self
            .conn
            .prepare_cached("SELECT page FROM ayahs WHERE surah = ?1 AND ayah = ?2")?;
        st.query_row(params![at.surah, at.ayah], |r| r.get(0))
            .optional()?
            .ok_or_else(|| anyhow!("there is no ayah {at}"))
    }

    fn ayah(&self, at: AyahRef) -> Result<Ayah> {
        let mut st = self
            .conn
            .prepare_cached(&format!("{AYAH_SELECT} WHERE a.surah = ?2 AND a.ayah = ?3"))?;
        let ayah = st
            .query_row(params![self.translation, at.surah, at.ayah], ayah_from_row)
            .optional()?
            .ok_or_else(|| anyhow!("there is no ayah {at}"))?;
        self.with_user_translation(ayah)
    }

    fn surah_ayahs(&self, surah: u16) -> Result<Vec<Ayah>> {
        let mut st = self
            .conn
            .prepare_cached(&format!("{AYAH_SELECT} WHERE a.surah = ?2 ORDER BY a.ayah"))?;
        let ayahs = st
            .query_map(params![self.translation, surah], ayah_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if ayahs.is_empty() {
            bail!("there is no surah {surah}");
        }
        self.with_user_translations(ayahs)
    }

    fn ayah_words(&self, at: AyahRef) -> Result<Vec<WordInfo>> {
        let mut st = self.conn.prepare_cached(&format!(
            "{} WHERE surah = ?1 AND ayah = ?2 ORDER BY position",
            self.word_select()
        ))?;
        let words = st
            .query_map(params![at.surah, at.ayah], word_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if words.is_empty() {
            bail!("there is no ayah {at}");
        }
        Ok(words)
    }

    fn search(&self, query: &str, scope: SearchScope, limit: usize) -> Result<Vec<SearchHit>> {
        match scope {
            SearchScope::Translation => search::translation(self, query, limit),
            SearchScope::Arabic => search::arabic(self, query, limit),
        }
    }

    fn translations(&self) -> Result<Vec<quran_tty_core::Translation>> {
        let builtin = self.translations()?.len() - self.user_translations()?.len();
        Ok(Store::translations(self)?
            .into_iter()
            .enumerate()
            .map(|(i, t)| quran_tty_core::Translation {
                id: t.id,
                name: t.name,
                translator: t.translator,
                language: t.language,
                year: t.year,
                rtl: t.rtl,
                licence: t.licence,
                builtin: i < builtin,
            })
            .collect())
    }

    fn primary_translation(&self) -> Option<String> {
        self.translation.clone()
    }

    fn set_primary_translation(&mut self, id: &str) -> Result<()> {
        self.set_translation(id)
    }

    fn translation_text(&self, id: &str, at: AyahRef) -> Result<Option<String>> {
        Store::translation_text(self, id, at)
    }

    fn install_translation(&mut self, t: &quran_tty_core::Translation, texts: &[String]) -> Result<()> {
        let info = TranslationInfo {
            id: t.id.clone(),
            language: t.language.clone(),
            name: t.name.clone(),
            translator: t.translator.clone(),
            year: t.year,
            rtl: t.rtl,
            licence: t.licence.clone(),
            is_default: false,
        };
        self.add_translation(&info, texts)
    }

    fn remove_translation(&mut self, id: &str) -> Result<()> {
        self.delete_translation(id)
    }
}
