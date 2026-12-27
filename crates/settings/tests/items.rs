//! Integration tests of craft-settings: the store over browser storage items, with the in-memory items.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::presets::{PresetFolder, PresetFolderError};
use crate::testing::{MemoryFiles, MemoryItems};
use crate::{Items, LocalStorageFiles, LocalStorageSections, Location, OpenOptions, Settings, SettingsFiles, SettingsStore, SharedSettings, Source};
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

fn presets(items: &MemoryItems, kind: &str) -> PresetFolder<Web> {
    PresetFolder::in_settings(Arc::new(LocalStorageSections::over(Arc::new(items.clone()), "trial")), kind)
}

#[test]
fn a_refused_replacement_keeps_the_saved_preset_until_a_retry_succeeds() {
    let items = MemoryItems::with_quota(2048);
    let folder = presets(&items, "page");
    let a = Web::default();
    let b = Web { dark: true, note: "b".repeat(1024) };
    folder.save("Draft", &a).unwrap();
    // A second tab adds another kind after the first tab's save.
    presets(&items, "export").save("Copy", &a).unwrap();
    items.set("filler", &"x".repeat(1024)).unwrap();
    let refused = folder.save("draft", &b);
    let reopened = presets(&items, "page");
    assert_eq!(reopened.list(), ["Draft"]);
    assert_eq!(reopened.load("Draft").unwrap(), a);

    assert!(matches!(&refused, Err(PresetFolderError::Io(e)) if e.kind() == io::ErrorKind::QuotaExceeded), "{refused:?}");
    items.remove("filler").unwrap();
    reopened.save("Other", &a).unwrap();
    folder.save("draft", &b).unwrap();
    assert_eq!(reopened.list(), ["draft", "Other"]);
    assert_eq!(reopened.load("Other").unwrap(), a);
    assert_eq!(presets(&items, "page").load("Draft").unwrap(), b);
    assert_eq!(presets(&items, "export").load("Copy").unwrap(), a);
}

#[test]
fn unreadable_section_text_must_be_saved_before_replacement() {
    let items = MemoryItems::with_quota(1024);
    let folder = presets(&items, "page");
    let key = "trial:section:presets";
    // There is room to replace the damaged text, but not to copy it first.
    let damaged = format!("[{}", "a".repeat(600));
    items.set(key, &damaged).unwrap();
    let refused = folder.save("New", &Web::default());
    assert_eq!(items.get(key).unwrap(), Some(damaged));
    assert!(matches!(&refused, Err(PresetFolderError::Io(e)) if e.kind() == io::ErrorKind::QuotaExceeded), "{refused:?}");

    for text in ["[one", "[two"] {
        items.set(key, text).unwrap();
        assert!(folder.list().is_empty());
        folder.save("New", &Web::default()).unwrap();
    }
    assert_eq!(folder.list(), ["New"]);
    for text in ["[one", "[two"] {
        assert!(items.all().values().any(|value| value == text));
    }
}

#[test]
fn a_save_does_not_replace_a_kind_or_entry_of_the_wrong_type() {
    let items = MemoryItems::new();
    let folder = presets(&items, "page");
    let key = "trial:section:presets";
    for text in ["page = 3", "page.Draft = 3"] {
        items.set(key, text).unwrap();
        let result = folder.save("Draft", &Web::default());
        assert!(matches!(result, Err(PresetFolderError::Unreadable(_))), "{result:?}");
        assert_eq!(items.get(key).unwrap().as_deref(), Some(text));
    }
}

struct Interrupted {
    items: MemoryItems,
    fail_read: AtomicBool,
    fail_set: bool,
}

impl Items for Interrupted {
    fn get(&self, key: &str) -> io::Result<Option<String>> {
        if self.fail_read.swap(false, Ordering::SeqCst) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.items.get(key)
    }

    fn set(&self, key: &str, value: &str) -> io::Result<()> {
        if self.fail_set {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.items.set(key, value)
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        self.items.remove(key)
    }

    fn keys(&self, prefix: &str) -> io::Result<Vec<String>> {
        self.items.keys(prefix)
    }
}

#[test]
fn an_inaccessible_section_is_not_an_empty_one() {
    let items = MemoryItems::new();
    presets(&items, "export").save("Copy", &Web::default()).unwrap();
    let before = items.all();
    // Only the first read fails. Treating it as absence would let the write discard the other kind.
    let interrupted = Arc::new(Interrupted { items: items.clone(), fail_read: AtomicBool::new(true), fail_set: false });
    let folder = PresetFolder::in_settings(Arc::new(LocalStorageSections::over(interrupted, "trial")), "page");
    let result = folder.save("New", &Web::default());
    assert!(matches!(&result, Err(PresetFolderError::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied), "{result:?}");
    assert_eq!(items.all(), before);
}

#[test]
fn a_refused_edit_neither_renames_imports_nor_deletes_a_preset() {
    let items = MemoryItems::new();
    let page = presets(&items, "page");
    page.save("One", &Web::default()).unwrap();
    let bytes = page.export("One").unwrap();
    let blocked = Arc::new(Interrupted { items: items.clone(), fail_read: AtomicBool::new(false), fail_set: true });
    let folder = PresetFolder::<Web>::in_settings(Arc::new(LocalStorageSections::over(blocked, "trial")), "page");
    for result in [folder.rename("One", "Two"), folder.import("One.json", &bytes).map(|_| ()), folder.delete("One")] {
        assert!(matches!(&result, Err(PresetFolderError::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied), "{result:?}");
    }
    assert_eq!(page.list(), ["One"]);
    assert_eq!(page.export("One").unwrap(), bytes);

    page.rename("One", "Two").unwrap();
    let imported = page.import("Two.json", &bytes).unwrap();
    page.delete("Two").unwrap();
    assert_eq!(page.list(), [imported]);
}

#[test]
fn a_deferred_section_write_still_reports_file_errors_at_flush() {
    let files = Arc::new(MemoryFiles::new());
    let options = OpenOptions::<Web>::new(Location::Dir(PathBuf::from("/web"))).files(files.clone());
    let (store, _) = SettingsStore::open_with(options);
    let shared = Arc::new(SharedSettings::new(store));
    let folder = PresetFolder::in_settings(shared.clone(), "page");
    files.fail_writes(true);
    folder.save("New", &Web::default()).unwrap();
    assert_eq!(folder.load("New").unwrap(), Web::default());
    assert!(shared.lock().flush().is_err());
}
