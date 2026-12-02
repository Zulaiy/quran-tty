//! Comparing translations, choosing the primary one, and adding more.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tq_core::{Result, Translation};

use super::{App, Effect, Mode, Overlay};
use crate::translations::CatalogueItem;

/// Where the catalogue of translations on offer stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogueStatus {
    /// Asked for, not here yet.
    Loading,
    Ready,
    /// Fetching the text of this entry.
    Installing(String),
    Failed(String),
}

/// The "add a translation" popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalogue {
    pub filter: String,
    pub sel: usize,
    pub items: Vec<CatalogueItem>,
    pub status: CatalogueStatus,
}

impl Catalogue {
    /// Entries that match the filter, in catalogue order.
    pub fn visible(&self) -> Vec<&CatalogueItem> {
        self.items.iter().filter(|i| i.matches(&self.filter)).collect()
    }
}

impl App {
    /// Re-read the list of installed translations and the primary one.
    pub fn refresh_translations(&mut self) {
        self.translations = self.store.translations().unwrap_or_default();
        self.primary = self.store.primary_translation();
        self.hidden.retain(|id| self.translations.iter().any(|t| &t.id == id));
        self.compare_sel = self.compare_sel.min(self.translations.len().saturating_sub(1));
    }

    /// The translation shown beside the page.
    pub fn primary_info(&self) -> Option<&Translation> {
        let id = self.primary.as_ref()?;
        self.translations.iter().find(|t| &t.id == id)
    }

    /// Installed translations that the compare view shows.
    pub fn shown_translations(&self) -> Vec<&Translation> {
        self.translations.iter().filter(|t| !self.hidden.contains(&t.id)).collect()
    }

    pub(crate) fn open_compare(&mut self) {
        if self.translations.is_empty() {
            self.say("no translation installed: press a to add one");
        }
        if self.mode != Mode::Compare {
            self.compare_from = self.mode;
        }
        self.mode = Mode::Compare;
        // Start on the primary translation.
        if let Some(i) = self.primary.as_ref().and_then(|p| self.translations.iter().position(|t| &t.id == p)) {
            self.compare_sel = i;
        }
    }

    fn close_compare(&mut self) {
        self.mode = if self.compare_from == Mode::Compare { Mode::Reader } else { self.compare_from };
        self.removing = None;
    }

    fn make_primary(&mut self, id: &str) -> Result<()> {
        self.store.set_primary_translation(id)?;
        // Cached ayahs carry the old translation.
        self.ayahs.clear();
        self.search.invalidate();
        self.refresh_translations();
        self.hidden.remove(id);
        self.effects.push(Effect::Save);
        Ok(())
    }

    pub(crate) fn compare_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return self.normal_key(key);
        }
        let selected = self.translations.get(self.compare_sel).cloned();
        let removing = self.removing.take();
        match key.code {
            KeyCode::Esc | KeyCode::Char('T') => self.close_compare(),
            KeyCode::Char('j') | KeyCode::Down => {
                if self.compare_sel + 1 < self.translations.len() {
                    self.compare_sel += 1;
                }
            }
            KeyCode::Char('k') | KeyCode::Up => self.compare_sel = self.compare_sel.saturating_sub(1),
            KeyCode::Char('J') | KeyCode::PageDown => {
                if let Err(e) = self.step_ayah(1) {
                    self.fail(e);
                }
            }
            KeyCode::Char('K') | KeyCode::PageUp => {
                if let Err(e) = self.step_ayah(-1) {
                    self.fail(e);
                }
            }
            KeyCode::Char('x') | KeyCode::Char(' ') => {
                if let Some(t) = selected {
                    if !self.hidden.remove(&t.id) {
                        self.hidden.insert(t.id);
                    }
                    self.effects.push(Effect::Save);
                }
            }
            KeyCode::Char('P') => {
                if let Some(t) = selected {
                    match self.make_primary(&t.id) {
                        Ok(()) => self.say(format!("{} is now shown beside the page", t.name)),
                        Err(e) => self.fail(e),
                    }
                }
            }
            KeyCode::Char('a') => self.open_catalogue(),
            KeyCode::Char('d') => match selected {
                Some(t) if t.builtin => self.say(format!("{} is built in and stays", t.name)),
                Some(t) if removing.as_deref() == Some(t.id.as_str()) => {
                    match self.store.remove_translation(&t.id) {
                        Ok(()) => {
                            self.ayahs.clear();
                            self.search.invalidate();
                            self.refresh_translations();
                            self.effects.push(Effect::Save);
                            self.say(format!("removed {}", t.name));
                        }
                        Err(e) => self.fail(e),
                    }
                }
                Some(t) => {
                    self.say(format!("press d again to remove {}", t.name));
                    self.removing = Some(t.id);
                }
                None => {}
            },
            // Everything else behaves as in the other views (jump, help,
            // theme, size, copy, quit, back to the page).
            _ => self.normal_key(key),
        }
    }

    pub(crate) fn open_catalogue(&mut self) {
        self.overlay = Overlay::Catalogue(Catalogue {
            filter: String::new(),
            sel: 0,
            items: Vec::new(),
            status: CatalogueStatus::Loading,
        });
        self.effects.push(Effect::FetchCatalogue);
    }

    /// Returns whether the popup stays open.
    pub(crate) fn catalogue_key(&mut self, c: &mut Catalogue, key: KeyEvent) -> bool {
        let count = c.visible().len();
        match key.code {
            KeyCode::Esc => return false,
            KeyCode::Down => c.sel = (c.sel + 1).min(count.saturating_sub(1)),
            KeyCode::Up => c.sel = c.sel.saturating_sub(1),
            KeyCode::PageDown => c.sel = (c.sel + 10).min(count.saturating_sub(1)),
            KeyCode::PageUp => c.sel = c.sel.saturating_sub(10),
            KeyCode::Backspace => {
                c.filter.pop();
                c.sel = 0;
            }
            KeyCode::Enter => {
                if matches!(c.status, CatalogueStatus::Ready) {
                    if let Some(item) = c.visible().get(c.sel).map(|i| (*i).clone()) {
                        if self.translations.iter().any(|t| t.id == item.id()) {
                            self.say(format!("{} is already installed", item.name));
                        } else {
                            c.status = CatalogueStatus::Installing(item.name.clone());
                            self.effects.push(Effect::FetchTranslation(item));
                        }
                    }
                }
            }
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                c.filter.push(ch);
                c.sel = 0;
            }
            _ => {}
        }
        true
    }

    /// The catalogue arrived (or did not).
    pub fn catalogue_loaded(&mut self, result: Result<Vec<CatalogueItem>>) {
        if let Overlay::Catalogue(c) = &mut self.overlay {
            match result {
                Ok(items) => {
                    c.items = items;
                    c.sel = 0;
                    c.status = CatalogueStatus::Ready;
                }
                Err(e) => c.status = CatalogueStatus::Failed(format!("{e:#}")),
            }
        }
    }

    /// The text of a catalogue entry arrived (or did not): store it.
    pub fn translation_fetched(&mut self, item: &CatalogueItem, result: Result<Vec<String>>) {
        let stored = result.and_then(|texts| self.store.install_translation(&item.to_translation(), &texts));
        match stored {
            Ok(()) => {
                self.refresh_translations();
                if let Some(i) = self.translations.iter().position(|t| t.id == item.id()) {
                    self.compare_sel = i;
                }
                self.overlay = Overlay::None;
                if self.mode != Mode::Compare {
                    self.open_compare();
                    if let Some(i) = self.translations.iter().position(|t| t.id == item.id()) {
                        self.compare_sel = i;
                    }
                }
                self.say(format!("added {} ({}); P shows it beside the page", item.name, item.language));
            }
            Err(e) => {
                if let Overlay::Catalogue(c) = &mut self.overlay {
                    c.status = CatalogueStatus::Ready;
                }
                self.fail(format!("could not add {}: {e:#}", item.name));
            }
        }
    }
}
