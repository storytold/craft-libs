//! Integration tests of craft-settings: browser storage items and settings sections.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::common::{config_path, empty_probe, read_config, write_config};
use crate::presets::{MAX_NAME_CHARS, PRESETS_SECTION, PresetFolder, PresetFolderError};
use crate::testing::{MemoryFiles, MemoryItems};
use crate::{
    Items, LocalStorageFiles, LocalStorageSections, Location, OpenOptions, Settings, SettingsError, SettingsFiles, SettingsStore, SharedSettings,
    Source, recovery,
};
use craft_host::{MemorySections, SectionStore};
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

// A store with only read and write. Let another writer finish just after the first read,
// without depending on how the threads are scheduled.
struct Interleaved {
    sections: Arc<MemorySections>,
    pending: AtomicBool,
}

impl SectionStore for Interleaved {
    fn read(&self, key: &str) -> Option<toml::Table> {
        let snapshot = self.sections.read(key);
        if self.pending.swap(false, Ordering::SeqCst) {
            PresetFolder::in_settings(self.sections.clone(), "export").save("Copy", &Web::default()).unwrap();
        }
        snapshot
    }

    fn write(&self, key: &str, table: toml::Table) {
        self.sections.write(key, table);
    }
}

#[test]
fn a_save_does_not_erase_another_kind_saved_after_its_read() {
    let sections = Arc::new(MemorySections::default());
    let export = PresetFolder::<Web>::in_settings(sections.clone(), "export");
    let page = PresetFolder::in_settings(Arc::new(Interleaved { sections, pending: AtomicBool::new(true) }), "page");
    let result = page.save("Draft", &Web::default());
    assert_eq!(export.list(), ["Copy"]);
    assert!(matches!(&result, Err(PresetFolderError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock), "{result:?}");
    assert!(page.list().is_empty());

    page.save("Draft", &Web::default()).unwrap();
    assert_eq!(page.list(), ["Draft"]);
    assert_eq!(export.list(), ["Copy"]);
}

#[test]
fn a_delete_refuses_an_intervening_save_and_keeps_it_on_retry() {
    let sections = Arc::new(MemorySections::default());
    PresetFolder::in_settings(sections.clone(), "page").save("Draft", &Web::default()).unwrap();
    let export = PresetFolder::<Web>::in_settings(sections.clone(), "export");
    let page = PresetFolder::<Web>::in_settings(Arc::new(Interleaved { sections, pending: AtomicBool::new(true) }), "page");
    let result = page.delete("Draft");
    assert!(matches!(&result, Err(PresetFolderError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock), "{result:?}");
    assert_eq!(page.load("Draft").unwrap(), Web::default());
    assert_eq!(export.load("Copy").unwrap(), Web::default());

    page.delete("Draft").unwrap();
    assert!(page.list().is_empty());
    assert_eq!(export.load("Copy").unwrap(), Web::default());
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

#[test]
fn import_reserves_non_text_keys_without_treating_them_as_presets() {
    let items = MemoryItems::new();
    let key = "trial:section:presets";
    items.set(key, "page.Draft = 3").unwrap();
    let folder = presets(&items, "page");
    let bytes = folder.to_bytes(&Web::default()).unwrap();

    assert_eq!(folder.import("Draft.json", &bytes).unwrap(), "Draft 2");
    assert_eq!(folder.import("draft.json", &bytes).unwrap(), "draft 3");
    assert_eq!(folder.export("Draft 2").unwrap(), bytes);
    assert!(matches!(folder.delete("Draft"), Err(PresetFolderError::NotFound)));
    let section: toml::Table = toml::from_str(&items.get(key).unwrap().unwrap()).unwrap();
    assert_eq!(section["page"]["Draft"].as_integer(), Some(3));
}

#[test]
fn an_unchanged_nan_in_the_section_does_not_block_a_preset_edit() {
    let items = MemoryItems::new();
    let key = "trial:section:presets";
    for scale in ["nan", "-nan"] {
        items.set(key, &format!("page.Scale = [{scale}]")).unwrap();
        let page = presets(&items, "page");
        page.save("Draft", &Web::default()).unwrap();
        assert_eq!(page.list(), ["Draft"]);
        let section: toml::Table = toml::from_str(&items.get(key).unwrap().unwrap()).unwrap();
        assert!(section["page"]["Scale"][0].as_float().unwrap().is_nan());
    }
}

#[test]
fn a_browser_edit_keeps_the_other_kinds_and_their_comments() {
    let items = MemoryItems::new();
    let key = "trial:section:presets";
    let text = r#"[export]
Copy = '{"format":"export","version":1}' # keep
"#;
    items.set(key, text).unwrap();
    presets(&items, "page").save("Draft", &Web::default()).unwrap();
    let saved = items.get(key).unwrap().unwrap();
    assert!(saved.contains("# keep"), "{saved}");
    assert_eq!(presets(&items, "export").load("Copy").unwrap(), Web::default());
    assert_eq!(presets(&items, "page").load("Draft").unwrap(), Web::default());
}

#[test]
fn a_direct_browser_write_accepts_a_signed_nan() {
    let store = LocalStorageSections::over(Arc::new(MemoryItems::new()), "trial");
    store.try_write("view", toml::from_str("scale = -nan").unwrap()).unwrap();
    assert!(store.try_read("view").unwrap().unwrap()["scale"].as_float().unwrap().is_nan());
}

#[test]
fn import_numbers_a_long_case_variant_of_a_non_text_key() {
    let items = MemoryItems::new();
    let key = "trial:section:presets";
    let occupied = "é".repeat(MAX_NAME_CHARS - 1);
    items.set(key, &format!("page.\"{occupied}\" = 3")).unwrap();
    let folder = presets(&items, "page");
    let bytes = folder.to_bytes(&Web::default()).unwrap();

    // The whole stem and a number are one character too long together.
    let start = "É".repeat(MAX_NAME_CHARS - 2);
    for n in [2, 3] {
        let name = folder.import(&format!("{start}É.json"), &bytes).unwrap();
        assert_eq!(name, format!("{start} {n}"));
        assert_eq!(folder.export(&name).unwrap(), bytes);
    }
    let section: toml::Table = toml::from_str(&items.get(key).unwrap().unwrap()).unwrap();
    assert_eq!(section["page"][&occupied].as_integer(), Some(3));
}

struct Interrupted {
    items: MemoryItems,
    first_read: Mutex<Option<io::Result<String>>>,
    fail_set: bool,
}

impl Items for Interrupted {
    fn get(&self, key: &str) -> io::Result<Option<String>> {
        if let Some(result) = self.first_read.lock().unwrap().take() {
            return result.map(Some);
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
fn an_import_refuses_a_changed_item_and_rechecks_the_name_on_retry() {
    let items = MemoryItems::new();
    let page = presets(&items, "page");
    page.save("Original", &Web::default()).unwrap();
    let old = items.get("trial:section:presets").unwrap().unwrap();
    page.save("Draft", &Web { dark: true, ..Web::default() }).unwrap();
    let before = items.all();

    // The first read predates Draft. The item read just before replacement already has it.
    let interrupted = Arc::new(Interrupted { items: items.clone(), first_read: Mutex::new(Some(Ok(old))), fail_set: false });
    let folder = PresetFolder::in_settings(Arc::new(LocalStorageSections::over(interrupted, "trial")), "page");
    let bytes = folder.to_bytes(&Web::default()).unwrap();
    let result = folder.import("Draft.json", &bytes);
    assert!(matches!(&result, Err(PresetFolderError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock), "{result:?}");
    assert_eq!(items.all(), before);

    let imported = folder.import("Draft.json", &bytes).unwrap();
    assert_eq!(page.list(), ["Draft", "Draft 2", "Original"]);
    assert_eq!(imported, "Draft 2");
    assert_eq!(page.load("Original").unwrap(), Web::default());
    assert!(page.load("Draft").unwrap().dark);
    assert_eq!(page.export(&imported).unwrap(), bytes);
}

#[test]
fn a_table_that_decodes_as_a_datetime_cannot_be_overwritten_as_one() {
    let items = MemoryItems::new();
    let text = r#"[page]
"$__toml_private_datetime" = "1979-05-27"
Copy = '{"format":"page","version":1}'
"#;
    items.set("trial:section:presets", text).unwrap();
    let before = items.all();
    let first_read = Mutex::new(Some(Ok("page = 1979-05-27".into())));
    let interrupted = Arc::new(Interrupted { items: items.clone(), first_read, fail_set: false });
    let store = Arc::new(LocalStorageSections::over(interrupted, "trial"));
    let result = PresetFolder::in_settings(store.clone(), "export").save("Draft", &Web::default());
    assert_eq!(items.all(), before, "{result:?}");
    assert!(matches!(&result, Err(PresetFolderError::Io(e)) if e.kind() == io::ErrorKind::InvalidData), "{result:?}");
    assert_eq!(store.try_read(PRESETS_SECTION).unwrap_err().kind(), io::ErrorKind::InvalidData);
}

#[test]
fn a_changed_sign_of_zero_blocks_a_stale_preset_edit() {
    let items = MemoryItems::new();
    items.set("trial:section:presets", "page.Scale = [-0.0]").unwrap();
    let before = items.all();
    let first_read = Mutex::new(Some(Ok("page.Scale = [0.0]".into())));
    let interrupted = Arc::new(Interrupted { items: items.clone(), first_read, fail_set: false });
    let page = PresetFolder::in_settings(Arc::new(LocalStorageSections::over(interrupted, "trial")), "page");
    let result = page.save("Draft", &Web::default());
    assert!(matches!(&result, Err(PresetFolderError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock), "{result:?}");
    assert_eq!(items.all(), before);
}

#[test]
fn an_inaccessible_section_is_not_an_empty_one() {
    let items = MemoryItems::new();
    presets(&items, "export").save("Copy", &Web::default()).unwrap();
    let before = items.all();
    // Only the first read fails. Treating it as absence would let the write discard the other kind.
    let first_read = Mutex::new(Some(Err(io::ErrorKind::PermissionDenied.into())));
    let interrupted = Arc::new(Interrupted { items: items.clone(), first_read, fail_set: false });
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
    let blocked = Arc::new(Interrupted { items: items.clone(), first_read: Mutex::new(None), fail_set: true });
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
fn a_locked_store_detects_a_change_inside_a_preset_kind() {
    let (store, _) = SettingsStore::<Web>::open(Location::Memory);
    let stores: [Arc<dyn SectionStore>; 2] = [Arc::new(MemorySections::default()), Arc::new(SharedSettings::new(store))];
    for sections in stores {
        let page = PresetFolder::in_settings(sections.clone(), "page");
        page.save("One", &Web::default()).unwrap();
        let before = sections.read(PRESETS_SECTION);
        page.save("Two", &Web::default()).unwrap();

        let replaced = sections.try_write_if_unchanged(PRESETS_SECTION, before.as_ref(), toml::Table::new()).unwrap();
        assert!(!replaced);
        assert_eq!(page.list(), ["One", "Two"]);
    }
}

fn shared_settings(files: &Arc<MemoryFiles>) -> Arc<SharedSettings<Web>> {
    let options = OpenOptions::<Web>::new(Location::Dir(PathBuf::from("web"))).files(files.clone());
    Arc::new(SharedSettings::new(SettingsStore::open_with(options).0))
}

#[test]
fn an_inline_section_adopted_at_flush_blocks_a_stale_write() {
    let files = Arc::new(MemoryFiles::new());
    let shared = shared_settings(&files);
    let before = shared.try_read(PRESETS_SECTION).unwrap();
    assert!(before.is_none());
    let next = toml::from_str(r#"page.Draft = '{"format":"page","version":1}'"#).unwrap();

    // Flushing a change outside presets picks up another writer's inline section.
    let external = r#"presets = { export = { Copy = '{"format":"export","version":1}' } }"#;
    files.write(shared.lock().path().unwrap(), external).unwrap();
    shared.lock().update(|w| w.dark = true);
    shared.lock().flush().unwrap();
    assert!(!shared.try_write_if_unchanged(PRESETS_SECTION, before.as_ref(), next).unwrap());
    assert!(!shared.lock().is_dirty());

    PresetFolder::in_settings(shared.clone(), "page").save("Draft", &Web::default()).unwrap();
    shared.lock().flush().unwrap();
    let reopened = shared_settings(&files);
    assert_eq!(PresetFolder::<Web>::in_settings(reopened.clone(), "export").load("Copy").unwrap(), Web::default());
    assert_eq!(PresetFolder::<Web>::in_settings(reopened, "page").load("Draft").unwrap(), Web::default());
}

#[test]
fn a_conditional_write_can_clear_an_implicit_section() {
    for text in ["[views.page]\nx = 1\n", "views.page.x = 1\n"] {
        let files = Arc::new(MemoryFiles::new());
        files.write(&PathBuf::from("web").join("config.toml"), text).unwrap();
        let shared = shared_settings(&files);
        let before = shared.try_read("views").unwrap();
        let replaced = shared.try_write_if_unchanged("views", before.as_ref(), toml::Table::new()).unwrap();
        assert!(replaced, "{text}");
        shared.lock().flush().unwrap();
        assert_eq!(shared_settings(&files).try_read("views").unwrap(), Some(toml::Table::new()), "{text}");
    }
}

fn on_disk(dir: &Path) -> Arc<SharedSettings<Web>> {
    let options = OpenOptions::new(Location::Dir(dir.to_owned())).probe(empty_probe());
    Arc::new(SharedSettings::new(SettingsStore::open_with(options).0))
}

#[test]
fn a_shared_section_write_reports_a_refusal_but_accepts_an_unchanged_table() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let shared = on_disk(dir);
    let views: toml::Table = toml::from_str("zoom = 125").unwrap();
    shared.try_write("views", views.clone()).unwrap();
    assert!(shared.lock().is_dirty());
    assert!(!config_path(dir).exists());
    shared.lock().flush().unwrap();
    assert_eq!(on_disk(dir).try_read("views").unwrap().as_ref(), Some(&views));

    shared.try_write("views", views).unwrap();
    assert!(!shared.lock().is_dirty());

    let refused = shared.try_write("schema_version", toml::Table::new());
    assert!(shared.read("schema_version").is_none());
    assert!(!shared.lock().is_dirty());
    assert!(matches!(&refused, Err(e) if e.kind() == io::ErrorKind::InvalidInput), "no table stored, but got {refused:?}");
}

fn replace_page(initial: &str, other: Option<&str>, expected: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    write_config(dir, initial);
    let shared = on_disk(dir);
    let before = shared.try_read("views").unwrap().unwrap();
    assert_eq!(before["page"].as_integer(), Some(3));
    let next = toml::from_str("page = {}").unwrap();
    assert!(shared.try_write_if_unchanged("views", Some(&before), next).unwrap());
    if let Some(other) = other {
        write_config(dir, other);
    }
    shared.lock().flush().unwrap();
    let saved = read_config(dir);
    let parsed: toml::Table = toml::from_str(&saved).unwrap();
    let expected: toml::Table = toml::from_str(expected).unwrap();
    assert_eq!(parsed["views"].as_table(), Some(&expected), "{saved}");
    assert_eq!(shared.try_read("views").unwrap().as_ref(), Some(&expected));
    assert_eq!(on_disk(dir).try_read("views").unwrap(), Some(expected));
}

#[test]
fn an_inline_scalar_can_become_an_empty_table() {
    replace_page("views = { page = 3 }", None, "page = {}");
}

#[test]
fn an_inline_scalar_before_a_trailing_comma_can_become_an_empty_table() {
    replace_page("views = { page = 3, }", None, "page = {}");
}

#[test]
fn a_merge_keeps_the_empty_table_when_the_other_writer_switches_to_inline() {
    replace_page("[views]\npage = 3", Some("views = { page = 3 }"), "page = {}");
    replace_page("[views]\npage = 3", Some("views = { page = 3, zoom = 125, }"), "page = {}\nzoom = 125");
}

#[test]
fn an_invalid_section_is_not_a_missing_section() {
    for text in [
        "presets = 3",
        r#"presets.page."$__toml_private_datetime" = 'not a date'"#,
        r#"presets.page = { "$__toml_private_datetime" = '1979-05-27', Copy = 'other' }"#,
        r#"presets.page.Scale = [{ "$__toml_private_datetime" = '1979-05-27' }]"#,
    ] {
        let files = Arc::new(MemoryFiles::new());
        files.write(&PathBuf::from("web").join("config.toml"), text).unwrap();
        let shared = shared_settings(&files);
        let result = shared.try_write_if_unchanged(PRESETS_SECTION, None, toml::Table::new());
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(shared.try_read(PRESETS_SECTION).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}

fn check_unreadable_replacement(sections: Arc<dyn SectionStore>) {
    let export = PresetFolder::in_settings(sections.clone(), "export");
    let page = PresetFolder::in_settings(sections, "page");
    export.save("Copy", &Web::default()).unwrap();
    // The TOML reader can mistake a table whose first key is this legal name for a datetime.
    let result = page.save("$__toml_private_datetime", &Web::default());
    assert!(matches!(&result, Err(PresetFolderError::Io(e)) if e.kind() == io::ErrorKind::InvalidData), "{result:?}");
    assert_eq!(export.load("Copy").unwrap(), Web::default());
    page.save("Draft", &Web::default()).unwrap();
    assert_eq!(export.load("Copy").unwrap(), Web::default());
}

#[test]
fn an_unreadable_replacement_keeps_the_saved_browser_item() {
    let items = MemoryItems::new();
    check_unreadable_replacement(Arc::new(LocalStorageSections::over(Arc::new(items.clone()), "trial")));
    assert_eq!(items.all().len(), 1);
}

#[test]
fn an_unreadable_replacement_keeps_the_saved_settings_section() {
    let files = Arc::new(MemoryFiles::new());
    let shared = shared_settings(&files);
    check_unreadable_replacement(shared.clone());
    shared.lock().flush().unwrap();
    let reopened = shared_settings(&files);
    assert_eq!(PresetFolder::<Web>::in_settings(reopened, "export").load("Copy").unwrap(), Web::default());
}

#[test]
fn a_preset_edit_keeps_a_readable_inline_sibling_in_place() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let text = r#"presets.page."!" = { x = 1 }
presets.page."$__toml_private_datetime" = '{"format":"page","version":1}'
presets.export.Copy = '{"format":"export","version":1}'
"#;
    write_config(dir, text);
    let shared = on_disk(dir);
    let before = shared.try_read(PRESETS_SECTION).unwrap().unwrap();
    PresetFolder::in_settings(shared.clone(), "export").save("New", &Web::default()).unwrap();
    shared.lock().flush().unwrap();
    let saved = read_config(dir);
    let doc = crate::document::parse(&saved).unwrap();
    assert!(doc[PRESETS_SECTION]["page"]["!"].is_inline_table(), "{saved}");
    let reopened = on_disk(dir);
    let after = reopened.try_read(PRESETS_SECTION).unwrap().unwrap();
    assert_eq!(after["page"], before["page"]);
    assert_eq!(PresetFolder::<Web>::in_settings(reopened, "export").list(), ["Copy", "New"]);
}

#[test]
fn only_a_replacement_needs_to_read_back_in_its_new_layout() {
    let files = Arc::new(MemoryFiles::new());
    let path = PathBuf::from("web").join("config.toml");
    let text = r#"views.page."!" = { x = 1 }
views.page."$__toml_private_datetime" = 'note'
"#;
    files.write(&path, text).unwrap();
    let shared = shared_settings(&files);
    let current = shared.try_read("views").unwrap().unwrap();
    // The inline table stays first in views, but becomes a subtable in a new section.
    assert!(shared.try_write_if_unchanged("views", Some(&current), current.clone()).unwrap());
    assert!(!shared.try_write_if_unchanged("views", None, current.clone()).unwrap());
    let refused = shared.try_write_if_unchanged("other", None, current);
    assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert!(!shared.lock().is_dirty());
    assert!(shared.try_read("other").unwrap().is_none());
}

#[test]
fn a_preset_must_still_be_readable_when_values_print_before_subtables() {
    let files = Arc::new(MemoryFiles::new());
    let path = PathBuf::from("web").join("config.toml");
    let text = r#"presets.export.Copy = '{"format":"export","version":1}'
[presets.page."!"]
x = 1
"#;
    files.write(&path, text).unwrap();
    let shared = shared_settings(&files);
    assert_eq!(PresetFolder::<Web>::in_settings(shared.clone(), "export").load("Copy").unwrap(), Web::default());
    let page = PresetFolder::in_settings(shared.clone(), "page");
    let result = page.save("$__toml_private_datetime", &Web::default());
    let dirty = shared.lock().is_dirty();
    shared.lock().flush().unwrap();
    let saved = files.text(&path).unwrap();
    let copy = PresetFolder::<Web>::in_settings(shared_settings(&files), "export").load("Copy");
    assert!(matches!(&result, Err(PresetFolderError::Io(e)) if e.kind() == io::ErrorKind::InvalidData), "{result:?}, {copy:?}\n{saved}");
    assert!(!dirty);
    assert_eq!(saved, text);
    assert_eq!(copy.unwrap(), Web::default());
}

#[test]
fn a_preset_edit_keeps_a_signed_nan_in_the_settings_file() {
    let files = Arc::new(MemoryFiles::new());
    let path = PathBuf::from("web").join("config.toml");
    files.write(&path, "presets.page.Scale = [-nan]").unwrap();
    let shared = shared_settings(&files);
    PresetFolder::in_settings(shared.clone(), "page").save("Draft", &Web::default()).unwrap();
    shared.lock().flush().unwrap();
    let reopened = shared_settings(&files);
    let section = reopened.try_read(PRESETS_SECTION).unwrap().unwrap();
    let scale = section["page"]["Scale"][0].as_float().unwrap();
    assert!(scale.is_nan() && scale.is_sign_negative());
    assert_eq!(PresetFolder::<Web>::in_settings(reopened, "page").load("Draft").unwrap(), Web::default());
}

#[test]
fn a_preset_edit_does_not_write_an_unchanged_nan_over_a_later_disk_edit() {
    let files = Arc::new(MemoryFiles::new());
    let path = PathBuf::from("web").join("config.toml");
    files.write(&path, "[presets.page]\nScale = [nan]").unwrap();
    let shared = shared_settings(&files);
    PresetFolder::in_settings(shared.clone(), "page").save("Draft", &Web::default()).unwrap();
    files.write(&path, "[presets.page]\nScale = [2.0] # units").unwrap();
    shared.lock().flush().unwrap();
    let reopened = shared_settings(&files);
    let section = reopened.try_read(PRESETS_SECTION).unwrap().unwrap();
    assert_eq!(section["page"]["Scale"][0].as_float(), Some(2.0));
    assert_eq!(PresetFolder::<Web>::in_settings(reopened, "page").load("Draft").unwrap(), Web::default());
}

#[test]
fn a_preset_edit_waiting_for_its_flush_cannot_make_the_section_unreadable() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    // The name is the TOML reader's datetime marker, but `!` sorts first, so the edit passes the checks.
    write_config(
        dir,
        r#"presets.page."!" = '{"format":"page","version":1}'
presets.export.Copy = '{"format":"export","version":1}'
"#,
    );
    let a = on_disk(dir);
    let b = on_disk(dir);
    PresetFolder::<Web>::in_settings(a.clone(), "page").save("$__toml_private_datetime", &Web::default()).unwrap();
    PresetFolder::<Web>::in_settings(b.clone(), "page").delete("!").unwrap();
    b.lock().flush().unwrap();
    let b_file = read_config(dir);
    let backup_path = recovery::backup_path(&config_path(dir));
    let backup = std::fs::read(&backup_path).unwrap();

    // The file merge keeps B's removal and puts the marker first.
    let failed = a.lock().flush();
    assert!(matches!(&failed, Err(SettingsError::Io(e)) if e.kind() == io::ErrorKind::InvalidData), "{failed:?}");
    assert_eq!(read_config(dir), b_file, "B's file stays as B wrote it");
    assert_eq!(std::fs::read(&backup_path).unwrap(), backup, "no backup before the check");
    assert!(a.lock().is_dirty(), "the edit still waits");
    assert_eq!(PresetFolder::<Web>::in_settings(a.clone(), "page").list(), ["!", "$__toml_private_datetime"]);

    let reopened = on_disk(dir);
    assert_eq!(PresetFolder::<Web>::in_settings(reopened.clone(), "export").load("Copy").unwrap(), Web::default());
    assert!(PresetFolder::<Web>::in_settings(reopened, "page").list().is_empty());
    // Taking the edit back lets the store save again.
    PresetFolder::<Web>::in_settings(a.clone(), "page").delete("$__toml_private_datetime").unwrap();
    a.lock().flush().unwrap();
    let section = on_disk(dir).try_read(PRESETS_SECTION).unwrap().unwrap();
    assert!(section["page"].as_table().unwrap().is_empty());
}

#[test]
fn a_flush_cannot_adopt_an_unreadable_merge_even_if_the_text_decodes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let original = r#"[presets.page]
"!" = '{"format":"page","version":1}'
"#;
    write_config(dir, original);
    let shared = on_disk(dir);
    let page = PresetFolder::<Web>::in_settings(shared.clone(), "page");
    page.rename("!", "Draft").unwrap();
    // Removing `!` leaves the marker first in memory, though Draft prints before the subtable.
    let other = format!("{original}[presets.page.\"$__toml_private_datetime\"]\nx = 1\n");
    write_config(dir, &other);
    let result = shared.lock().flush();
    assert_eq!(page.list(), ["Draft"], "{result:?}: {}", read_config(dir));
    assert!(matches!(result, Err(SettingsError::Io(e)) if e.kind() == io::ErrorKind::InvalidData));
    assert!(shared.lock().is_dirty());
    assert_eq!(read_config(dir), other);
    assert_eq!(PresetFolder::<Web>::in_settings(on_disk(dir), "page").list(), ["!"]);
}

#[test]
fn a_preset_edit_taken_back_does_not_block_a_save_that_drops_the_unchanged_section() {
    let files = Arc::new(MemoryFiles::new());
    let path = PathBuf::from("web").join("config.toml");
    files.write(&path, "schema_version = 1\n[presets.page]\nDraft = 'old'\n").unwrap();
    let shared = shared_settings(&files);
    let page = PresetFolder::in_settings(shared.clone(), "page");
    page.save("One", &Web::default()).unwrap();
    // The delete takes the save back; the section is still noted as edited.
    page.delete("One").unwrap();
    shared.lock().update(|w| w.dark = true);
    // Another writer replaces the file without the presets section.
    files.write(&path, "schema_version = 1\n").unwrap();
    shared.lock().flush().unwrap();
    let reopened = shared_settings(&files);
    assert!(reopened.lock().get().dark);
    assert_eq!(reopened.try_read(PRESETS_SECTION).unwrap(), None);
}

#[test]
fn a_flush_distinguishes_a_pending_preset_from_an_undo_after_migration() {
    #[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
    #[serde(default)]
    struct Upgraded {
        dark: bool,
    }

    impl Settings for Upgraded {
        const APP_ID: &'static str = "webcraft";
        const SCHEMA_VERSION: u32 = 2;

        fn migrate(_from: u32, doc: &mut crate::DocumentMut) -> Result<(), crate::MigrateError> {
            if let Some(old) = doc.remove("old_presets") {
                doc[PRESETS_SECTION] = old;
            }
            Ok(())
        }
    }

    for undo in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let initial = r#"schema_version = 1
[old_presets.page]
Draft = '{"format":"page","version":1}'
"#;
        write_config(dir, initial);
        let open = || {
            let options = OpenOptions::<Upgraded>::new(Location::Dir(dir.to_owned())).probe(empty_probe());
            Arc::new(SharedSettings::new(SettingsStore::open_with(options).0))
        };
        let shared = open();
        let page = PresetFolder::in_settings(shared.clone(), "page");
        assert_eq!(page.load("Draft").unwrap(), Web::default());
        let one = Web { dark: true, ..Web::default() };
        page.save("One", &one).unwrap();
        if undo {
            page.delete("One").unwrap();
        }
        shared.lock().update(|w| w.dark = true);

        // Another writer has already upgraded the file and removed the whole section.
        write_config(dir, "schema_version = 2\n");
        let result = shared.lock().flush();
        let saved: toml::Table = toml::from_str(&read_config(dir)).unwrap();
        let reopened = open();
        let dark = reopened.lock().get().dark;
        assert!(result.is_ok(), "undo={undo}, {result:?}, file: {saved:?}, reopened dark={dark}");
        assert_eq!(saved["dark"].as_bool(), Some(true));
        assert!(dark);
        if undo {
            assert!(!saved.contains_key(PRESETS_SECTION));
            assert_eq!(reopened.try_read(PRESETS_SECTION).unwrap(), None);
        } else {
            assert_eq!(saved[PRESETS_SECTION]["page"]["One"].as_str().unwrap().as_bytes(), page.to_bytes(&one).unwrap());
            assert_eq!(PresetFolder::<Web>::in_settings(reopened, "page").load("One").unwrap(), one);
        }
    }
}

#[test]
fn deleting_the_last_preset_keeps_an_empty_kind_on_reopen() {
    for text in ["presets = { page = { Draft = 'old' } }", "presets.page.Draft = 'old'", "presets = { page.Draft = 'old' }"] {
        // Another writer changes only `dark` before the flush, so the empty kind comes out of the file merge.
        for (disk, dark) in [("", false), ("dark = true\n", true)] {
            let files = Arc::new(MemoryFiles::new());
            let path = PathBuf::from("web").join("config.toml");
            files.write(&path, text).unwrap();
            let shared = shared_settings(&files);
            PresetFolder::<Web>::in_settings(shared.clone(), "page").delete("Draft").unwrap();
            if dark {
                files.write(&path, &format!("{disk}{text}")).unwrap();
            }
            shared.lock().flush().unwrap();
            let reopened = shared_settings(&files);
            assert_eq!(reopened.lock().get().dark, dark, "{text}");
            let section = reopened.try_read(PRESETS_SECTION).unwrap().unwrap();
            assert!(section["page"].as_table().is_some_and(|page| page.is_empty()), "{text}: {section:?}");
        }
    }
}

#[test]
fn deleting_the_last_preset_keeps_the_empty_kind_over_a_scalar_on_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    write_config(dir, "[presets.page]\nDraft = 'old'");
    let shared = on_disk(dir);
    PresetFolder::<Web>::in_settings(shared.clone(), "page").delete("Draft").unwrap();
    write_config(dir, "presets = { page = 3 }");
    shared.lock().flush().unwrap();
    let saved = read_config(dir);
    let parsed: toml::Table = toml::from_str(&saved).unwrap();
    let expected = toml::from_str::<toml::Table>("page = {}").unwrap();
    assert_eq!(parsed[PRESETS_SECTION].as_table(), Some(&expected), "{saved}");
    assert_eq!(on_disk(dir).try_read(PRESETS_SECTION).unwrap(), Some(expected));
}

#[test]
fn editing_one_preset_keeps_sibling_comments_and_removes_only_the_old_name() {
    let files = Arc::new(MemoryFiles::new());
    let path = PathBuf::from("web").join("config.toml");
    let text = r#"[presets.export]
Copy = '{"format":"export","version":1}' # keep
[presets.page]
Scale = 3 # units
"#;
    files.write(&path, text).unwrap();
    let shared = shared_settings(&files);
    let page = PresetFolder::in_settings(shared.clone(), "page");
    page.save("Draft", &Web::default()).unwrap();
    page.rename("Draft", "New").unwrap();
    shared.lock().flush().unwrap();
    let saved = files.text(&path).unwrap();
    assert!(saved.contains("# keep") && saved.contains("# units"), "{saved}");
    let reopened = shared_settings(&files);
    assert_eq!(PresetFolder::<Web>::in_settings(reopened.clone(), "page").list(), ["New"]);
    assert_eq!(PresetFolder::<Web>::in_settings(reopened, "export").load("Copy").unwrap(), Web::default());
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
