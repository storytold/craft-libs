#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! The Craft suite's theme files, its machine-local library of themes, icon packs and app-icon sets, and the
//! shared suite selection, in the folder `ArtCraft/themes`:
//!
//! ```text
//! selection.json                     suite and per-app choices, themes shown in apps, revisions
//! selection.lock                     lock file, never deleted
//! library/<id>.json                  one user theme per file
//! icons/<id>.json                    one icon pack per file
//! app-icons/<id>.json                one app-icon set per file
//! selection.broken-<unix-ts>.json    a damaged selection, moved aside on the next write
//! ```
//!
//! Writes follow a lock/revision protocol so that several apps can change the selection and the
//! library at once without losing a change: see [`Store`]. Web builds keep the same files in the page's
//! localStorage, one item per file under `ArtCraft/themes/`. Without either (tests, isolated runs) the same store
//! keeps everything in memory. No egui; the theme contract is `craft-theme`.
//!
//! ```
//! use craft_theme::{AppDefaults, AppId, ComponentSet, ModeChoice, Size, ThemeId, ThemePair};
//! use craft_theme_store::{Scope, SelectionChange, Store, StoreOptions, SuiteDir};
//!
//! let mut store = Store::open(&SuiteDir::memory(), StoreOptions::new("doc 1.0"));
//! store.load_selection().unwrap();
//! assert!(store.accepted().suite.is_empty()); // no app has chosen anything yet
//!
//! // The user picks Graphite for all apps, which has both variants: both theme slots are written; the mode
//! // stays each app's own default.
//! let base = store.accepted().clone();
//! let graphite = store.theme(&ThemeId::parse("craft.graphite").unwrap()).unwrap();
//! let accepted = store.update(&base, Scope::Suite, SelectionChange::pick_theme(&graphite)).unwrap();
//! assert_eq!((accepted.suite.theme_dark.as_ref(), accepted.suite.mode, accepted.revision), (Some(&graphite.id), None, 1));
//!
//! let artcraft = ThemeId::parse("craft.artcraft").unwrap();
//! let defaults =
//!     AppDefaults { theme: ThemePair::same(artcraft), mode: ModeChoice::Dark, size: Size::Compact, sizes: Default::default(), set: ComponentSet::Productivity };
//! let selection = accepted.suite.with_defaults(&defaults);
//! assert_eq!((selection.theme.light, selection.mode), (graphite.id.clone(), ModeChoice::Dark));
//!
//! // In PhotoCraft's own Appearance menu the user picks light mode: only PhotoCraft changes.
//! let photocraft = Scope::App(AppId::parse("photocraft").unwrap());
//! let accepted = store.update(&accepted, photocraft.clone(), SelectionChange::mode(ModeChoice::Light)).unwrap();
//! assert_eq!(accepted.choice(&photocraft).with_defaults(&defaults).mode, ModeChoice::Light);
//! assert_eq!(accepted.choice(&Scope::App(AppId::parse("wordcraft").unwrap())).mode, None);
//! ```
#![warn(missing_docs)]

#[cfg(any(feature = "ui", test))]
extern crate craft_ui_widgets as craft_ui;

mod appearance;
mod backend;
#[cfg(any(target_arch = "wasm32", test))]
mod browser;
pub(crate) mod client;
mod copy;
mod dir;
#[cfg(not(target_arch = "wasm32"))]
mod disk;
pub mod embed;
pub(crate) mod selection;
mod session_key;
mod store;
pub mod testing;
#[cfg(feature = "ui")]
pub mod ui;
pub(crate) mod watch;

pub use appearance::{AppearanceAction, AppearanceDraft, Target};
pub use backend::{FileKind, FileStamp, LibraryFile};
pub use client::{PendingOp, SuiteClient, SuiteView};
/// App-icon set files: [`app_icons::parse`] and [`app_icons::write`].
pub use craft_theme::app_icons;
/// Theme files: [`format::parse`], [`format::write`] and their errors, which
/// [`StoreError::Format`] carries.
pub use craft_theme::format;
pub use craft_theme::format::{FormatError, FormatErrors, MAX_THEME_BYTES};
/// Icon pack files: [`icon_pack::parse`] and [`icon_pack::write`].
pub use craft_theme::icon_pack;
pub use dir::{BROWSER_BUDGET, DirSource, SUITE_DIR_ENV, SuiteDir};
pub use selection::{Accepted, MAX_SELECTION_BYTES, SELECTION_SCHEMA_VERSION, Scope, SelectionChange, SelectionError, ShownBefore};
pub use session_key::SessionKey;
pub use store::{
    AppIconsEntry, AppIconsLibrary, AppIconsRecord, FileId, Imported, ImportedAppIcons, ImportedPack, LOCK_TIMEOUT, Library, PackEntry, PackLibrary,
    PackRecord, ParseCounts, Problem, Saved, Store, StoreError, StoreOptions, ThemeEntry, ThemeRecord,
};
pub use watch::{Op, OpOutput, RESULTS_KEPT, STAT_INTERVAL, ShownSets, Snapshot, SuiteWatch, VERIFY_INTERVAL};

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
extern crate self as craft_theme_store;
#[cfg(all(test, feature = "screen-testing"))]
#[path = "../tests/it/main.rs"]
pub(crate) mod integration;
#[cfg(test)]
#[path = "../tests/two_processes.rs"]
pub(crate) mod two_processes;

#[cfg(test)]
fn main() {
    craft_ui::registry!();
    craft_ui::testing::run(module_path!(), env!("CARGO_PKG_NAME"), &craft_ui::testing::Registry::of(&[register]));
}
