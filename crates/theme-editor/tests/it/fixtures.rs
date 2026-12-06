//! Themes the crate's trials edit: a library theme file with a key the format does not know, and its stamp from an
//! in-memory library.

use craft_theme::format::{self, ThemeFile};
use craft_theme_editor::ThemeSession;
use craft_theme_store::{FileStamp, Store, StoreOptions, SuiteDir};

/// A dark-only library theme with a member the format does not know.
pub(crate) const THEME: &str = r##"{"schema":"craft-design-theme","schema_version":1,"id":"trial-theme","name":"Trial","comment":"kept by every write","variants":"dark",
"seeds":{"accent":"#4b8bf5","neutral":"#26262a","status":{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}"##;

/// `THEME` parsed, with the stamp an in-memory library gives its file.
pub(crate) fn stamped() -> (ThemeFile, FileStamp) {
    let mut store = Store::open(&SuiteDir::memory(), StoreOptions::new("trial"));
    let imported = store.import(THEME.as_bytes(), false).expect("the trial theme imports");
    let stamp = store.theme_stamp(&imported.record.theme.id).expect("the memory library reads").expect("the file is listed");
    (format::parse(THEME.as_bytes()).expect("the trial theme parses"), stamp)
}

/// An editable session of `THEME`.
pub(crate) fn library_session() -> ThemeSession {
    let (file, stamp) = stamped();
    ThemeSession::library(file, stamp)
}
