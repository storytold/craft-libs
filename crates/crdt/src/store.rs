//! A [`craft_live::Texts`] store over [`CrdtText`].

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use craft_live::{DocumentId, RgaEngine, TextEngine, TextError, TextId, TextOp, TextState, Texts};

use crate::engine::CrdtText;

struct Entry {
    engine: CrdtText,
    state: TextState,
}

/// Texts for any number of documents and text ids. The shared contract's state
/// is opaque to an app, so the store keeps the reference engine's token in step
/// with its own merge; the app reads text and never the representation.
pub struct CrdtTexts {
    texts: Mutex<HashMap<(DocumentId, TextId), Entry>>,
    token: RgaEngine,
}

impl Default for CrdtTexts {
    fn default() -> Self {
        Self { texts: Mutex::new(HashMap::new()), token: RgaEngine }
    }
}

impl CrdtTexts {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<(DocumentId, TextId), Entry>> {
        self.texts.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Texts for CrdtTexts {
    fn create(&self, document: &DocumentId, text: &TextId) -> Result<TextState, TextError> {
        let mut texts = self.lock();
        let key = (document.clone(), text.clone());
        if let Some(entry) = texts.get(&key) {
            return Ok(entry.state.clone());
        }
        let state = self.token.empty();
        texts.insert(key, Entry { engine: CrdtText::new(), state: state.clone() });
        Ok(state)
    }

    fn apply(&self, document: &DocumentId, text: &TextId, op: &TextOp) -> Result<TextState, TextError> {
        let mut texts = self.lock();
        let entry = texts.get_mut(&(document.clone(), text.clone())).ok_or(TextError::Unknown)?;
        entry.engine.apply(op)?;
        let next = self.token.apply(&entry.state, op);
        entry.state = next;
        Ok(entry.state.clone())
    }

    fn state(&self, document: &DocumentId, text: &TextId) -> Result<TextState, TextError> {
        self.lock().get(&(document.clone(), text.clone())).map(|entry| entry.state.clone()).ok_or(TextError::Unknown)
    }

    fn text(&self, document: &DocumentId, text: &TextId) -> Result<String, TextError> {
        self.lock().get(&(document.clone(), text.clone())).map(|entry| entry.engine.text()).ok_or(TextError::Unknown)
    }
}
