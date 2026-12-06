//! Document-scoped user attachments. Hosts keep their own picker, file type and
//! decoding policy; the shared slot never exposes bytes from a different document.
use std::{fs::File, io::Read, path::Path};

pub struct Slot<K, T> {
    current: Option<(K, T)>,
    revision: u64,
}

impl<K, T> Default for Slot<K, T> {
    fn default() -> Self {
        Self { current: None, revision: 0 }
    }
}

impl<K: PartialEq, T> Slot<K, T> {
    /// Include in a pending operation's target so replacement or removal invalidates it.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn get(&self, document: K) -> Option<&T> {
        self.current.as_ref().filter(|(id, _)| *id == document).map(|(_, item)| item)
    }

    pub fn replace(&mut self, document: K, item: T) {
        self.current = Some((document, item));
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn remove(&mut self) {
        if self.current.take().is_some() {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Release stale bytes. The changed document identity already invalidates
    /// the old target; this is not a user edit to the new document's attachment.
    pub fn follow(&mut self, document: K) {
        if self.current.as_ref().is_some_and(|(id, _)| *id != document) {
            self.current = None;
        }
    }
}

/// Read from a host-approved picker, never from model-supplied paths. Check the
/// opened handle and cap the actual read too: a file can grow after the stat.
pub fn read_selected(path: &Path, max_bytes: u64, not_regular: &str, too_large: &str) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err(not_regular.into());
    }
    if meta.len() > max_bytes {
        return Err(too_large.into());
    }
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1)).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > max_bytes {
        return Err(too_large.into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_switch_hides_bytes_even_before_the_next_paint() {
        let mut slot = Slot::default();
        slot.replace(1, "original");
        let target = slot.revision();
        assert!(slot.get(2).is_none());
        slot.follow(2);
        assert!(slot.get(1).is_none());
        slot.replace(2, "replacement");
        assert_ne!(slot.revision(), target);
        let target = slot.revision();
        slot.remove();
        assert_ne!(slot.revision(), target);
        assert!(slot.get(2).is_none());
    }
}
