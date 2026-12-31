//! Library sections: tables beside `T`'s keys in the same document.

use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use web_time::Instant;

use toml_edit::{DocumentMut, Item};

use super::SettingsStore;
use crate::Settings;
use crate::document::{self, SCHEMA_VERSION_KEY, expand_inline_tables};

/// A store behind the lock the app and its [`craft_host::Host`] share: the app keeps one and passes
/// `Arc::new(settings.clone())` to the Host, so both use the same lock.
///
/// A local type, because the orphan rule forbids implementing a `craft-host` trait for
/// `Arc<Mutex<SettingsStore<T>>>`.
pub struct SharedSettings<T: Settings>(Arc<Mutex<SettingsStore<T>>>);

impl<T: Settings> Clone for SharedSettings<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: Settings> SharedSettings<T> {
    /// Shares `store`.
    pub fn new(store: SettingsStore<T>) -> Self {
        Self(Arc::new(Mutex::new(store)))
    }

    /// Locks the store. A lock poisoned by a panic elsewhere is taken over: the store holds plain data.
    pub fn lock(&self) -> MutexGuard<'_, SettingsStore<T>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn section_table(key: &str, table: &toml::Table) -> io::Result<toml_edit::Table> {
    if key == SCHEMA_VERSION_KEY {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the schema version is not a settings section"));
    }
    let mut fresh = toml_edit::ser::to_document(table).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    expand_inline_tables(fresh.as_table_mut());
    Ok(fresh.into_table())
}

fn section(doc: &DocumentMut, key: &str) -> io::Result<Option<toml::Table>> {
    let Some(item) = doc.get(key) else { return Ok(None) };
    // A flush can bring in an inline table. Only an absent key matches a missing section.
    let table = item.clone().into_table().map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "the settings section is not a table"))?;
    let decoded = toml_edit::de::from_document(DocumentMut::from(table)).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if let Some(table) = item.as_table_like() {
        document::check_section(table, &decoded)?;
    }
    Ok(Some(decoded))
}

fn disappeared() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "the settings section would disappear on save")
}

/// Check both the document the store will keep and the text that a new store will read. Values
/// print before subtables, so the first key (and how the reader interprets it) can differ.
pub(super) fn check_saved(candidate: &DocumentMut, text: &str, keys: &[&str]) -> io::Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    let parsed = document::parse(text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    for &key in keys {
        let original = candidate.get(key).and_then(Item::as_table_like).ok_or_else(disappeared)?;
        section(candidate, key)?;
        let saved = section(&parsed, key)?.ok_or_else(disappeared)?;
        document::check_section(original, &saved)?;
    }
    Ok(())
}

/// Sections are top-level tables of the document, so `T` keeps ignoring them on load and
/// [`merge_into`](crate::document::merge_into) keeps them on save; a write is saved with the next save.
impl<T: Settings + Send + 'static> craft_host::SectionStore for SharedSettings<T> {
    fn read(&self, key: &str) -> Option<toml::Table> {
        self.try_read(key).ok().flatten()
    }

    fn try_read(&self, key: &str) -> io::Result<Option<toml::Table>> {
        section(&self.lock().doc, key)
    }

    fn write(&self, key: &str, table: toml::Table) {
        let _ = self.try_write(key, table);
    }

    fn try_write(&self, key: &str, table: toml::Table) -> io::Result<()> {
        let fresh = section_table(key, &table)?;
        let mut store = self.lock();
        // The table keeps the comments and layout of the section it replaces when nothing changed.
        let unchanged = store.doc.get(key).and_then(Item::as_table).is_some_and(|old| old.to_string() == fresh.to_string());
        if !unchanged {
            store.doc[key] = Item::Table(fresh);
            store.mark_changed(Instant::now());
        }
        Ok(())
    }

    fn try_write_if_unchanged(&self, key: &str, expected: Option<&toml::Table>, table: toml::Table) -> io::Result<bool> {
        let mut store = self.lock();
        if !craft_host::same_section(section(&store.doc, key)?.as_ref(), expected) {
            return Ok(false);
        }
        if craft_host::same_section(expected, Some(&table)) {
            return Ok(true);
        }
        let fresh = section_table(key, &table)?;
        let mut doc = store.doc.clone();
        if let Some(item) = doc.get_mut(key) {
            let old = item.as_table_like_mut().ok_or_else(disappeared)?;
            document::edit_section(old, &fresh, &table);
            document::keep_empty(item);
        } else {
            doc[key] = Item::Table(fresh);
        }
        // The expanded table is only a source of new values. Check the layout we actually keep.
        let edited = doc.get(key).and_then(Item::as_table_like).ok_or_else(disappeared)?;
        document::check_section(edited, &table)?;
        check_saved(&doc, &document::render(&doc), &[key])?;
        store.doc = doc;
        store.section_changed(key, Instant::now());
        Ok(true)
    }
}
