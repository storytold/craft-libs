//! What the commands run against: the headless library ([`Headless`](crate::Headless)) or a window that hosts them.

use std::path::{Path, PathBuf};

use craft_theme::format::ThemeFile;
use craft_theme::{ThemeDef, ThemeId};
use craft_theme_store::{Accepted, FileStamp, Scope, SelectionChange};

use crate::error::CommandError;
use crate::plan::Planned;

/// Where commands run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// In a window that hosts the commands: edits are undo steps in its draft.
    Window,
    /// On the library files, without the app.
    Headless,
}

impl Route {
    /// `window` or `headless`.
    pub fn as_str(self) -> &'static str {
        match self {
            Route::Window => "window",
            Route::Headless => "headless",
        }
    }
}

/// What `session.info` reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    /// Where commands run.
    pub route: Route,
    /// Why this route: `window: ...`, or `headless: no window`, `headless: window refuses agents`, `headless: --headless`.
    pub reason: String,
    /// Whether the theme library was granted.
    pub library: bool,
    /// Whether paths are taken as given (the CLI's `run`); otherwise they must be inside the roots.
    pub trusted_paths: bool,
    /// The folders files may be read from.
    pub read_roots: Vec<PathBuf>,
    /// The folders files may be written to.
    pub write_roots: Vec<PathBuf>,
}

/// Where a listed theme comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Shipped with the apps; read-only.
    Builtin,
    /// A file in the theme library.
    Library,
}

impl Origin {
    /// `builtin` or `library`.
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Builtin => "builtin",
            Origin::Library => "library",
        }
    }
}

/// One theme `library.list` lists.
#[derive(Clone, Debug)]
pub struct Listed {
    /// The theme.
    pub theme: ThemeDef,
    /// Built-in or library.
    pub origin: Origin,
}

/// A theme loaded to read or change.
#[derive(Clone, Debug)]
pub struct Loaded {
    /// The theme file as stored: what a save writes over, unknown keys included.
    pub file: ThemeFile,
    /// The file's stamp, which a save must still find; `None` for a theme that takes no edits (a built-in).
    pub stamp: Option<FileStamp>,
    /// The theme it was copied from (`based_on`), when that theme is still there.
    pub base: Option<ThemeDef>,
}

impl Loaded {
    /// The theme.
    pub fn theme(&self) -> &ThemeDef {
        &self.file.theme
    }
}

/// What a commit wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Committed {
    /// The theme's version after the commit.
    pub version: u32,
    /// Whether the change changed anything; nothing is saved when it didn't.
    pub changed: bool,
}

/// The library, the theme files and the suite choice a command reads and changes. The headless host works on the
/// library folder; the window host commits each change as one undo step in the open draft and saves it, so an agent's
/// change and a panel's are the same step.
pub trait Host {
    /// Route, grant and roots.
    fn info(&self) -> SessionInfo;

    /// The theme the window shows; `None` headless, where reads name their theme.
    fn shown(&self) -> Option<ThemeId>;

    /// The built-ins, then the library themes.
    fn list(&mut self) -> Result<Vec<Listed>, CommandError>;

    /// The theme `id`, built-in or from the library.
    fn load(&mut self, id: &ThemeId) -> Result<Loaded, CommandError>;

    /// Applies `planned` to `loaded` and saves it as the next version over the file `loaded` was read from: refused
    /// with `conflict` when that file changed since.
    fn commit(&mut self, loaded: &Loaded, planned: &Planned) -> Result<Committed, CommandError>;

    /// Adds `theme`, a new theme, to the library as New Theme does; returns the id it got.
    fn create(&mut self, theme: ThemeDef) -> Result<ThemeId, CommandError>;

    /// Adds the theme file at `path` to the library; `as_copy` gives it a free id when its own is taken.
    fn import(&mut self, path: &Path, as_copy: bool) -> Result<ThemeId, CommandError>;

    /// Writes the theme `id` as a file at `path`; refused with `exists` when a file is there, unless `replace`.
    /// Returns the path written.
    fn export(&mut self, id: &ThemeId, path: &Path, replace: bool) -> Result<PathBuf, CommandError>;

    /// The suite selection: the suite's choice, each app's own and the themes shown in apps.
    fn selection(&mut self) -> Result<Accepted, CommandError>;

    /// Writes `change` (theme slots) to `scope`'s choice: the suite's, which every open Craft app follows and which
    /// replaces the same slots of every app's own choice, or one app's own.
    fn use_theme(&mut self, scope: Scope, change: SelectionChange) -> Result<(), CommandError>;

    /// Shows the library theme `id` in the apps' theme menus and pages, or hides it.
    fn show_in_apps(&mut self, id: &ThemeId, shown: bool) -> Result<(), CommandError>;

    /// Deletes the library theme `id`. False when the person declined it (the window asks them first).
    fn delete(&mut self, id: &ThemeId) -> Result<bool, CommandError>;
}
