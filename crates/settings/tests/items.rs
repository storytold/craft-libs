//! Integration tests of craft-settings: the store over browser storage items, with the in-memory items.

use std::path::PathBuf;
use std::sync::Arc;

use crate::testing::MemoryItems;
use crate::{LocalStorageFiles, Location, OpenOptions, Settings, SettingsFiles, SettingsStore, Source};
use serde::{Deserialize, Serialize};

/// Room for a small file, not for [`Web::note`] at `CAP` bytes.
const CAP: usize = 256;

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
struct Web {
    dark: bool,
    note: String,
}

impl Settings for Web {
    const APP_ID: &'static str = "webcraft";
    const SCHEMA_VERSION: u32 = 1;
}

// A reload must see the last save, and an oversized save must not destroy the saved settings.
#[test]
fn settings_in_browser_items_survive_a_reload_and_an_oversized_save() {
    let items = MemoryItems::new();
    let files = LocalStorageFiles::over(Arc::new(items.clone()), CAP);
    // Items are keyed by the path's text, which has the platform's separators.
    let path = PathBuf::from("/web").join("config.toml");
    let key = path.to_string_lossy().into_owned();
    let options = || OpenOptions::<Web>::new(Location::Dir(PathBuf::from("/web"))).files(Arc::new(files.clone()));

    let (mut store, _) = SettingsStore::<Web>::open_with(options());
    assert!(store.update(|w| w.dark = true));
    store.flush().unwrap();
    let (mut reloaded, report) = SettingsStore::<Web>::open_with(options());
    assert!(reloaded.get().dark, "{report:?}");
    assert!(matches!(report.source, Source::File), "{report:?}");
    assert!(items.all().contains_key(&key), "{:?}", items.all().keys());

    assert!(reloaded.update(|w| w.note = "x".repeat(CAP)));
    assert!(reloaded.flush().is_err());
    let stored = files.read(&path).unwrap().unwrap();
    assert!(stored.contains("dark = true") && !stored.contains("xxxx"), "{stored}");
}
