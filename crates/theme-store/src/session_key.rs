//! The document a theme editor or a command names: a library theme by its id, a theme file outside the library by its path.

use craft_theme::ThemeId;
use std::path::Path;
use std::sync::Arc;

/// The document a session edits, which keys it among the open sessions: a built-in or library theme by its id, a theme
/// file outside the library by its path. A file may hold a library theme's id (an exported copy opened back from disk)
/// and still be a document of its own.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, craft_ui_macros::PlainData)]
pub enum SessionKey {
    /// A built-in or library theme.
    Theme(ThemeId),
    /// A theme file outside the library.
    File(Arc<Path>),
}

impl From<ThemeId> for SessionKey {
    fn from(id: ThemeId) -> Self {
        SessionKey::Theme(id)
    }
}

impl From<&ThemeId> for SessionKey {
    fn from(id: &ThemeId) -> Self {
        SessionKey::Theme(id.clone())
    }
}

impl From<&SessionKey> for SessionKey {
    fn from(key: &SessionKey) -> Self {
        key.clone()
    }
}

impl SessionKey {
    /// The parameters a command that names this document carries: `{"theme": id}` or `{"file": path}`.
    pub fn params(&self) -> serde_json::Value {
        match self {
            SessionKey::Theme(id) => serde_json::json!({ "theme": id.as_str() }),
            SessionKey::File(path) => serde_json::json!({ "file": path.to_string_lossy() }),
        }
    }

    /// The document command parameters name, as [`params`](Self::params) writes them.
    pub fn from_params(params: &serde_json::Value) -> Option<SessionKey> {
        if let Some(path) = params.get("file").and_then(serde_json::Value::as_str) {
            return Some(SessionKey::File(Arc::from(Path::new(path))));
        }
        let id = params.get("theme")?.as_str()?;
        ThemeId::parse(id).ok().map(SessionKey::Theme)
    }
}
