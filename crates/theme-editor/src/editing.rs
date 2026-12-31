//! The refusal of an edit a session could not take, and why a session takes no edits.

use crate::session::ThemeSource;
use craft_theme::edit::Key;
use craft_theme::format::FormatErrors;
use craft_ui_macros::PlainData;

/// An edit a session refused ([`ThemeSession::refused`](crate::ThemeSession::refused)): the values it would have
/// written, and why the result is not a valid theme. A panel showing one of those values shows the first error at its
/// field.
#[derive(Clone, Debug, PartialEq, PlainData)]
#[non_exhaustive]
pub struct Refusal {
    /// The values the edit would have written.
    pub keys: Vec<Key>,
    /// What [`ThemeDef::validate`](craft_theme::ThemeDef::validate) reports for the result.
    pub errors: FormatErrors,
}

impl Refusal {
    /// The refusal of an edit that would have written `keys`, with what validation reported for the result.
    pub fn new(keys: Vec<Key>, errors: FormatErrors) -> Self {
        Refusal { keys, errors }
    }
}

/// Why a session takes no edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum ReadOnly {
    /// A built-in theme: it is saved as a copy before it is edited.
    Builtin,
    /// A library theme whose file has not arrived yet.
    Unloaded,
}

impl ReadOnly {
    /// Why a session from `source` takes no edits; `None` for an editable one.
    pub fn of(source: &ThemeSource) -> Option<ReadOnly> {
        match source {
            ThemeSource::Builtin => Some(ReadOnly::Builtin),
            ThemeSource::Unloaded => Some(ReadOnly::Unloaded),
            ThemeSource::Library { .. } | ThemeSource::File { .. } => None,
        }
    }

    /// The notice a panel shows above its read-only fields.
    pub fn notice(self) -> &'static str {
        match self {
            ReadOnly::Builtin => "Built-in themes are read-only.",
            ReadOnly::Unloaded => "Loading the theme file…",
        }
    }
}
