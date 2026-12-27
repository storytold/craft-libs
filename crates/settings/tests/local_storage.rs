//! Integration tests of craft-settings: the store over the browser's localStorage.

#![cfg(target_arch = "wasm32")]

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft_settings::presets::{PresetFolder, PresetFolderError};
use craft_settings::{Items, LocalStorage, LocalStorageSections};
use craft_settings::{LegacyFile, LocalStorageFiles, Location, OpenOptions, SectionError, Settings, SettingsFiles, SettingsStore, Source};
use serde::{Deserialize, Serialize};
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_browser);

/// The byte cap the trial's storage enforces: room for a small file, not for [`Web::note`] at [`CAP`] bytes.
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

fn options(dir: &str) -> OpenOptions<Web> {
    OpenOptions::new(Location::Dir(PathBuf::from(dir))).files(Arc::new(LocalStorageFiles::new(CAP)))
}

/// The old item's text is the theme name.
fn parse_legacy(files: &[craft_settings::migrate::LegacyInput<'_>]) -> Result<(Web, Vec<SectionError>), String> {
    let [Ok(Some(bytes))] = files else { return Err("missing or unreadable legacy item".into()) };
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    Ok((Web { dark: text == "dark", note: String::new() }, Vec::new()))
}

// Settings on the web live in localStorage: a reload must see the last save, an oversized save must not destroy the
// saved settings, and the old hand-written item must carry over once.
#[wasm_bindgen_test]
fn a_store_over_local_storage_round_trips_refuses_over_the_cap_and_imports_the_legacy_item() {
    let storage = web_sys::window().unwrap().local_storage().unwrap().unwrap();
    for key in ["/web/config.toml", "/web/config.toml.bak", "/fresh/config.toml", "wordcraft.ui"] {
        storage.remove_item(key).unwrap();
    }

    // A change saved by `flush` is what the next page load reads.
    let (mut store, _) = SettingsStore::<Web>::open_with(options("/web"));
    assert!(store.update(|w| w.dark = true));
    store.flush().unwrap();
    let (mut reloaded, report) = SettingsStore::<Web>::open_with(options("/web"));
    assert!(reloaded.get().dark, "{report:?}");
    assert!(matches!(report.source, Source::File), "{report:?}");

    // A value over the cap fails the save and leaves the saved item as it was.
    assert!(reloaded.update(|w| w.note = "x".repeat(CAP)));
    assert!(reloaded.flush().is_err());
    let stored = LocalStorageFiles::new(CAP).read(Path::new("/web/config.toml")).unwrap().unwrap();
    assert!(stored.contains("dark = true") && !stored.contains("xxxx"), "{stored}");
    let (again, _) = SettingsStore::<Web>::open_with(options("/web"));
    assert!(again.get().dark && again.get().note.is_empty());

    // With no settings item yet, the legacy item imports into a fresh store.
    LocalStorageFiles::new(CAP).write(Path::new("wordcraft.ui"), "dark").unwrap();
    let legacy = LegacyFile { paths: vec![PathBuf::from("wordcraft.ui")], parse: parse_legacy };
    let (mut fresh, report) = SettingsStore::<Web>::open_with(options("/fresh").legacy(vec![legacy]));
    assert!(fresh.get().dark, "{report:?}");
    assert!(matches!(report.source, Source::Legacy(_)), "{report:?}");
    fresh.flush().unwrap();
}

#[wasm_bindgen_test]
fn a_browser_quota_refusal_reaches_the_preset_caller() {
    // Only on the test runner's disposable origin. Do not clear the site or reuse existing keys.
    const PREFIX: &str = "craft-settings-test:sections";
    const FILL: &str = "craft-settings-test:sections:fill:";
    assert!(LocalStorage.keys(PREFIX).unwrap().is_empty());
    let open = || PresetFolder::in_settings(Arc::new(LocalStorageSections::new(PREFIX)), "page");
    let a = Web::default();
    open().save("Draft", &a).unwrap();

    // Leave less than one block free. Bound the trial at 16 MiB even on a browser without a quota.
    let block = "x".repeat(128 * 1024);
    let full = (0..128).find_map(|n| LocalStorage.set(&format!("{FILL}{n}"), &block).err());
    let b = Web { dark: true, note: block.repeat(2) };
    let refused = open().save("Draft", &b);
    let after_refusal = open().load("Draft");
    for key in LocalStorage.keys(FILL).unwrap() {
        LocalStorage.remove(&key).unwrap();
    }
    let retry = open().save("Draft", &b);
    let after_retry = open().load("Draft");
    for key in LocalStorage.keys(PREFIX).unwrap() {
        LocalStorage.remove(&key).unwrap();
    }
    assert_eq!(full.map(|e| e.kind()), Some(ErrorKind::QuotaExceeded));
    assert_eq!(after_refusal.unwrap(), a);
    retry.unwrap();
    assert_eq!(after_retry.unwrap(), b);
    assert!(matches!(&refused, Err(PresetFolderError::Io(e)) if e.kind() == ErrorKind::QuotaExceeded), "{refused:?}");
}
