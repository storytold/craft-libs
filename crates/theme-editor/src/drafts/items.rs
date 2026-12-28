//! The draft records in browser storage, one item per document.
//!
//! The web has no synchronous lock across tabs, and a browser shows a tab another tab's writes a moment later, so a tab
//! that rewrites an item can write over a change it has not seen. With an item per document, a write or a removal
//! touches the item of its own document only, and the drafts of the other documents stay as the other tabs wrote them.
//! Two tabs that edit one document share its item: it holds the latest write of either, and a removal reads it once more
//! just before, so only a write that lands at the same moment, or one with the same text, goes with it. The text is all
//! that tells two writes of one item apart.

use super::backend::lock;
use craft_settings::Items;
use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex};

/// A record as this tab read or wrote it: its item's key and text.
#[derive(Clone)]
pub(super) struct HeldItem {
    key: String,
    text: String,
}

/// The records as storage items under one prefix: a library theme's under the theme's id, and a theme file's under
/// `:<path>`, without the id, which a file can change while it is open.
pub(super) struct ItemsBox {
    items: Arc<dyn Items>,
    prefix: String,
    /// The most bytes the keys and texts of all records may take. Each write checks it against the items it sees, so
    /// two tabs that write at the same moment can pass it together.
    limit: usize,
    /// The record each document of this run wrote or adopted.
    held: Mutex<HashMap<u64, HeldItem>>,
}

impl ItemsBox {
    /// The records of `items` whose keys start with `prefix`; an error when the items cannot be listed.
    pub(super) fn open(prefix: String, items: Arc<dyn Items>, limit: usize) -> io::Result<ItemsBox> {
        items.keys(&prefix)?;
        Ok(ItemsBox { items, prefix, limit, held: Mutex::default() })
    }

    /// Writes document `doc`'s record, over any record of the document. `key` is the record's [`super::key_of`].
    pub(super) fn write(&self, doc: u64, key: &str, bytes: &[u8]) -> Result<(), String> {
        let text = std::str::from_utf8(bytes).map_err(|error| error.to_string())?.to_owned();
        let prefix = &self.prefix;
        let key = key.split_once(':').map_or_else(|| format!("{prefix}{key}"), |(_, path)| format!("{prefix}:{path}"));
        let written = HeldItem { key, text };
        // Held from the check to the write, so two write jobs of this tab cannot pass the limit together.
        let mut held = lock(&self.held);
        self.check_room(&written).map_err(|error| error.to_string())?;
        self.items.set(&written.key, &written.text).map_err(|error| error.to_string())?;
        held.insert(doc, written);
        Ok(())
    }

    /// Removes the record document `doc` wrote or adopted. A record another tab has written there since stays: it holds
    /// that tab's newer draft. When the removal fails, the document keeps its record, so a later discard removes it.
    pub(super) fn discard(&self, doc: u64) -> Result<(), String> {
        let Some(held) = lock(&self.held).get(&doc).cloned() else { return Ok(()) };
        self.take(&held).map_err(|error| error.to_string())?;
        lock(&self.held).remove(&doc);
        Ok(())
    }

    /// The records in storage now, by key, and each one's bytes, or why they could not be read. An error when the items
    /// cannot be listed.
    pub(super) fn leftovers(&self) -> io::Result<Vec<(HeldItem, io::Result<Vec<u8>>)>> {
        let mut keys = self.items.keys(&self.prefix)?;
        keys.sort();
        let read = |key: String| match self.items.get(&key) {
            Ok(Some(text)) => Some((HeldItem { key, text: text.clone() }, Ok(text.into_bytes()))),
            // Another tab removed it since the listing.
            Ok(None) => None,
            Err(error) => Some((HeldItem { key, text: String::new() }, Err(error))),
        };
        Ok(keys.into_iter().filter_map(read).collect())
    }

    /// Adopts the record `left` for document `doc`, so the document's discard removes it. False when another tab has
    /// changed or removed the record since this one read it. An error when the item cannot be read now: `left` may be an
    /// older record then, so it is not adopted.
    pub(super) fn adopt(&self, doc: u64, left: &HeldItem) -> io::Result<bool> {
        let there = self.items.get(&left.key)?.as_ref() == Some(&left.text);
        if there {
            lock(&self.held).insert(doc, left.clone());
        }
        Ok(there)
    }

    /// Removes the record `left`, unless another tab wrote one there since or a document of this run has its key. False
    /// when a record is still there.
    pub(super) fn remove(&self, left: &HeldItem) -> bool {
        let adopted = lock(&self.held).values().any(|held| held.key == left.key);
        !adopted && self.take(left).is_ok_and(|gone| gone)
    }

    /// Removes `held` when its item still has the text this tab read or wrote. Returns whether its key is free now.
    fn take(&self, held: &HeldItem) -> io::Result<bool> {
        match self.items.get(&held.key)? {
            None => Ok(true),
            Some(now) if now == held.text => self.items.remove(&held.key).map(|()| true),
            Some(_) => Ok(false),
        }
    }

    /// An error when the records, with `written` in place, would take more than the limit.
    fn check_room(&self, written: &HeldItem) -> io::Result<()> {
        let mut total = written.key.len() + written.text.len();
        for key in self.items.keys(&self.prefix)? {
            if key != written.key {
                total += key.len() + self.items.get(&key)?.map_or(0, |text| text.len());
            }
        }
        if total > self.limit {
            let message = format!("{total} bytes is over the {} byte limit for theme drafts in the browser", self.limit);
            return Err(io::Error::new(io::ErrorKind::QuotaExceeded, message));
        }
        Ok(())
    }
}
