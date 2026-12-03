//! The settings page (`,` or `:settings`): every setting in one popup.
//! Each change takes effect at once and is saved, as the `:set` commands and
//! the single keys (`c`, `z`, `+`) do; the page is another way to reach them.

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::{App, Effect, Mode, Overlay, TafsirStatus, SCALE_MAX, SCALE_MIN};
use crate::gfx::GfxKind;
use crate::theme::PageTheme;

/// One line of the settings page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Start,
    Goal,
    Theme,
    Pages,
    Scale,
    View,
    Spread,
    Gfx,
    Sharpen,
    Reciter,
    Speed,
    Translation,
    Tafsir,
}

/// The fields in the order they are shown.
pub const FIELDS: [Field; 13] = [
    Field::Start,
    Field::Goal,
    Field::Theme,
    Field::Pages,
    Field::Scale,
    Field::View,
    Field::Spread,
    Field::Gfx,
    Field::Sharpen,
    Field::Reciter,
    Field::Speed,
    Field::Translation,
    Field::Tafsir,
];

/// Renderers, as the dropdown lists them.
const RENDERERS: [(GfxKind, &str); 4] = [
    (GfxKind::Kitty, "Kitty graphics"),
    (GfxKind::Sixel, "Sixel"),
    (GfxKind::Blocks, "Coloured blocks"),
    (GfxKind::Text, "Text only"),
];

impl Field {
    /// The heading of the group the field belongs to.
    pub fn section(self) -> &'static str {
        match self {
            Field::Start | Field::Goal => "GENERAL",
            Field::Theme | Field::Pages | Field::Scale | Field::View | Field::Spread => "PAGE",
            Field::Gfx | Field::Sharpen => "GRAPHICS",
            Field::Reciter | Field::Speed => "AUDIO",
            Field::Translation | Field::Tafsir => "TEXT",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Field::Start => "Open on",
            Field::Goal => "Daily goal",
            Field::Spread => "Pages shown",
            Field::Speed => "Speed",
            Field::Theme => "Page colour",
            Field::Pages => "Page turn",
            Field::Scale => "Arabic size",
            Field::View => "Reader",
            Field::Gfx => "Renderer",
            Field::Sharpen => "Sharpen",
            Field::Reciter => "Reciter",
            Field::Translation => "Translation",
            Field::Tafsir => "Tafsir",
        }
    }

    /// A short note: what else does the same, or what to know.
    pub fn help(self) -> &'static str {
        match self {
            Field::Start => "when qtty starts",
            Field::Goal => "pages a day",
            Field::Spread => "page-only view; also Z",
            Field::Speed => "also < and >",
            Field::Theme => "also c",
            Field::Pages => "the key that goes forward",
            Field::Scale => "also + and −",
            Field::View => "also z",
            Field::Gfx => "this session only",
            Field::Sharpen => "sixel pages",
            Field::Reciter => "for space and R",
            Field::Translation => "beside the page",
            Field::Tafsir => "for t",
        }
    }
}

/// How a field shows its value and is changed.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// A dropdown: the options and the one in use.
    Choice { options: Vec<String>, current: usize },
    /// Two or three buttons side by side.
    Toggle { options: Vec<&'static str>, current: usize },
    /// `−` and `+`: the value as shown, and how far along it is (0 to 1).
    Step { value: String, frac: f32 },
    /// A list fetched when asked for: the value in use.
    Picker(String),
    /// Nothing to change here; why not.
    Off(&'static str),
}

/// What a click on the settings page does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingClick {
    /// As `↵` on the field: open its list, or flip it.
    Open,
    /// Set the field to its n-th option.
    Pick(usize),
    /// `−` or `+`.
    Step(i8),
    /// A click on the page beside an open list closes it.
    Close,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// Index into [`FIELDS`].
    pub sel: usize,
    /// The open dropdown's highlighted option.
    pub open: Option<usize>,
    /// What the last change was, as the command that does the same.
    pub last: Option<String>,
}

impl Settings {
    pub fn field(&self) -> Field {
        FIELDS[self.sel.min(FIELDS.len() - 1)]
    }
}

impl App {
    /// `,` or `:settings`.
    pub(crate) fn open_settings(&mut self) {
        self.overlay = Overlay::Settings(Settings::default());
    }

    /// The field's value and how it is changed.
    pub fn setting(&self, field: Field) -> Control {
        match field {
            Field::Start => Control::Toggle { options: vec!["home", "last page"], current: usize::from(!self.start_home) },
            Field::Goal => Control::Step {
                value: self.progress.goal.to_string(),
                frac: (self.progress.goal.min(20) as f32 - 1.0) / 19.0,
            },
            Field::Spread => Control::Toggle { options: vec!["one", "two facing"], current: usize::from(self.spread) },
            Field::Speed => {
                let i = super::SPEEDS.iter().position(|&s| s == self.speed).unwrap_or(4);
                Control::Step { value: super::speed_name(self.speed), frac: i as f32 / (super::SPEEDS.len() - 1) as f32 }
            }
            Field::Theme => Control::Choice {
                options: vec!["Cream".into(), "Night".into()],
                current: usize::from(self.theme == PageTheme::Night),
            },
            Field::Pages => Control::Toggle {
                options: vec!["h forward", "l forward"],
                current: usize::from(self.pages_ltr),
            },
            Field::Scale => Control::Step {
                value: format!("{:+}", self.scale),
                frac: (self.scale - SCALE_MIN) as f32 / (SCALE_MAX - SCALE_MIN) as f32,
            },
            Field::View => Control::Toggle {
                options: vec!["with panels", "page only"],
                current: usize::from(self.page_only),
            },
            Field::Gfx => Control::Choice {
                options: RENDERERS.iter().map(|(_, l)| l.to_string()).collect(),
                current: RENDERERS.iter().position(|(k, _)| *k == self.gfx.kind()).unwrap_or(0),
            },
            Field::Sharpen => match self.gfx.sharpness() {
                Some(now) => Control::Step {
                    value: format!("{now:.1}"),
                    frac: now / crate::gfx::sixel::MAX_SHARPEN,
                },
                None => Control::Off("for sixel pages only"),
            },
            Field::Reciter => Control::Picker(self.listen.reciter.1.clone()),
            Field::Translation if self.translations.is_empty() => Control::Off("none installed · :translation add"),
            Field::Translation => Control::Choice {
                options: self.translations.iter().map(|t| t.name.clone()).collect(),
                current: self
                    .primary
                    .as_ref()
                    .and_then(|p| self.translations.iter().position(|t| &t.id == p))
                    .unwrap_or(0),
            },
            Field::Tafsir => Control::Picker(self.tafsir.source.1.clone()),
        }
    }

    /// Keys of the settings page. Returns whether it stays open.
    pub(crate) fn settings_key(&mut self, s: &mut Settings, key: KeyEvent) -> bool {
        let field = s.field();
        if let Some(i) = s.open {
            let n = match self.setting(field) {
                Control::Choice { options, .. } => options.len(),
                _ => 0,
            };
            match key.code {
                KeyCode::Down | KeyCode::Char('j') => s.open = Some((i + 1).min(n.saturating_sub(1))),
                KeyCode::Up | KeyCode::Char('k') => s.open = Some(i.saturating_sub(1)),
                KeyCode::Enter | KeyCode::Char(' ') => {
                    s.open = None;
                    self.pick_setting(s, field, i);
                }
                KeyCode::Esc | KeyCode::Char('q') => s.open = None,
                _ => {}
            }
            return true;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | ',') => return false,
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => s.sel = (s.sel + 1) % FIELDS.len(),
            KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => s.sel = (s.sel + FIELDS.len() - 1) % FIELDS.len(),
            KeyCode::Left | KeyCode::Char('h' | '-') => self.nudge_setting(s, field, -1),
            KeyCode::Right | KeyCode::Char('l' | '+' | '=') => self.nudge_setting(s, field, 1),
            KeyCode::Enter | KeyCode::Char(' ') => return self.open_setting(s, field),
            _ => {}
        }
        true
    }

    /// A click on the settings page. Returns whether it stays open.
    pub(crate) fn settings_click(&mut self, s: &mut Settings, sel: usize, click: SettingClick) -> bool {
        let opened = s.open.take();
        if click == SettingClick::Close {
            return true;
        }
        s.sel = sel.min(FIELDS.len() - 1);
        let field = s.field();
        match click {
            SettingClick::Open if opened.is_some() => true,
            SettingClick::Open => self.open_setting(s, field),
            SettingClick::Pick(i) => {
                self.pick_setting(s, field, i);
                true
            }
            SettingClick::Step(d) => {
                self.nudge_setting(s, field, d);
                true
            }
            SettingClick::Close => true,
        }
    }

    /// `↵` on a field. Returns whether the page stays open (a picker covers
    /// it, and brings it back when done).
    fn open_setting(&mut self, s: &mut Settings, field: Field) -> bool {
        match self.setting(field) {
            Control::Choice { current, .. } => s.open = Some(current),
            Control::Toggle { options, current } => self.pick_setting(s, field, (current + 1) % options.len()),
            Control::Step { .. } => self.nudge_setting(s, field, 1),
            Control::Picker(_) => {
                self.settings_back = Some(s.clone());
                match field {
                    Field::Reciter => self.open_reciters(),
                    _ => self.open_tafsir_sources(),
                }
                return false;
            }
            Control::Off(why) => self.say(why),
        }
        true
    }

    /// `h` / `l`: the option before or after, or a step down or up.
    fn nudge_setting(&mut self, s: &mut Settings, field: Field, d: i8) {
        match self.setting(field) {
            Control::Choice { options, current } => {
                let next = (current as i32 + d as i32).clamp(0, options.len() as i32 - 1) as usize;
                if next != current {
                    self.pick_setting(s, field, next);
                }
            }
            Control::Toggle { options, current } => {
                let next = (current as i32 + d as i32).clamp(0, options.len() as i32 - 1) as usize;
                if next != current {
                    self.pick_setting(s, field, next);
                }
            }
            Control::Step { .. } => match field {
                Field::Goal => {
                    self.progress.goal = (self.progress.goal as i32 + d as i32).clamp(1, 60) as u16;
                    self.say(format!("{} pages a day", self.progress.goal));
                    s.last = None;
                    self.effects.push(Effect::Save);
                }
                Field::Speed => {
                    self.step_speed(d as i32);
                    s.last = Some(if d > 0 { ">" } else { "<" }.to_string());
                }
                Field::Scale => {
                    self.resize_arabic(d);
                    s.last = Some(if d > 0 { "+" } else { "−" }.to_string());
                    self.effects.push(Effect::Save);
                }
                _ => {
                    let how = if d > 0 { crate::jump::Sharpen::More } else { crate::jump::Sharpen::Less };
                    self.set_sharpen(how);
                    s.last = self.sharpen.map(|t| format!(":set sharpen {}.{}", t / 10, t % 10));
                    self.effects.push(Effect::Save);
                }
            },
            Control::Picker(_) => {}
            Control::Off(why) => self.say(why),
        }
    }

    /// Set a field to its n-th option.
    fn pick_setting(&mut self, s: &mut Settings, field: Field, i: usize) {
        let cmd = match field {
            Field::Theme => {
                self.theme = if i == 1 { PageTheme::Night } else { PageTheme::Cream };
                self.say(format!("{} page", self.theme.name()));
                format!(":set theme {}", self.theme.name())
            }
            Field::Pages => {
                self.pages_ltr = i == 1;
                self.say(if self.pages_ltr { "l turns the page forward" } else { "h turns the page forward" });
                format!(":set pages {}", if self.pages_ltr { "ltr" } else { "rtl" })
            }
            Field::View => {
                self.page_only = i == 1;
                self.mode = Mode::Reader;
                self.say(if self.page_only { "page only" } else { "page and panels" });
                "z".to_string()
            }
            Field::Start => {
                self.start_home = i == 0;
                self.say(if self.start_home { "qtty opens on the home screen" } else { "qtty opens on the last page" });
                "~".to_string()
            }
            Field::Spread => {
                self.spread = i == 1;
                self.say(if self.spread { "two facing pages in the page-only view" } else { "one page" });
                "Z".to_string()
            }
            Field::Gfx => {
                let Some(&(kind, _)) = RENDERERS.get(i) else { return };
                if kind == self.gfx.kind() {
                    return;
                }
                self.effects.push(Effect::SetGfx(kind));
                format!(":set gfx {}", kind.name())
            }
            Field::Translation => {
                let Some(t) = self.translations.get(i).cloned() else { return };
                if self.primary.as_deref() == Some(t.id.as_str()) {
                    return;
                }
                if let Err(e) = self.make_primary(&t.id) {
                    self.fail(e);
                    return;
                }
                self.say(format!("translation: {}", t.name));
                ":translation".to_string()
            }
            Field::Scale | Field::Sharpen | Field::Reciter | Field::Tafsir | Field::Goal | Field::Speed => return,
        };
        s.last = Some(cmd);
        self.effects.push(Effect::Save);
    }

    /// A picker opened from the settings page has closed: back to the page.
    pub(crate) fn settings_return(&mut self) {
        if matches!(self.overlay, Overlay::None) {
            if let Some(s) = self.settings_back.take() {
                self.overlay = Overlay::Settings(s);
            }
        }
    }

    /// A tafsir was chosen on the settings page: what was loaded for the old
    /// one must not be shown as the new one's.
    pub(crate) fn tafsir_changed_from_settings(&mut self) {
        if self.mode == Mode::Tafsir {
            self.load_tafsir();
        } else {
            // Not ready: `t` fetches it again.
            self.tafsir.status = TafsirStatus::Loading;
        }
    }
}
