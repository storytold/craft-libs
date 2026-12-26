//! The theme editor's model: the editing sessions of themes and the document commands over them. The host holds one
//! [`Sessions`] and opens a [`ThemeSession`] per document it shows (a built-in or library theme, or a theme file,
//! [`SessionKey`]), sends the edits of its controls to the session, and runs the document commands ([`ThemeCommands`])
//! through [`ThemeDocuments`], which asks its questions as data ([`DocumentDialog`]) for the host to show. The
//! `drafts` feature keeps unsaved drafts across runs.

#![warn(missing_docs)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod document;
#[cfg(feature = "drafts")]
pub mod drafts;
mod editing;
mod info;
mod listing;
mod new_theme;
mod session;
mod stroke;

pub use document::{
    ConflictChoice, ConflictDialog, DocumentCx, DocumentDialog, DocumentsOutput, InfoDialog, NameAnswer, NameDialog, NewThemeDialog, Place,
    SavesInFlight, StrokeDialog, THEME_EXTENSION, THEME_EXTENSIONS, ThemeCommands, ThemeDocuments, UnsavedDialog,
};
#[cfg(feature = "drafts")]
pub use drafts::Drafts;
pub use editing::{ReadOnly, Refusal};
pub use info::InfoAnswer;
pub use listing::{Held, ListedTheme, Synced, ThemeLibrary, ThemeList, ThemeOrigin};
pub use new_theme::NewTheme;
pub use session::{
    Companion, CompanionEdit, CompanionFile, CompanionSource, Compound, EditRefused, SessionEdit, SessionKey, SessionStatus, Sessions, ThemeSession,
    ThemeSource,
};
pub use stroke::{DEFAULT_STROKE_WIDTH, StrokeAnswer};
