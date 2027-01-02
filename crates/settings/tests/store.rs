//! Integration tests of craft-settings: store.

use super::common;

use std::any::Any;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::store::{FIRST_RETRY_DELAY, MAX_RETRY_DELAY};
use crate::testing::MemoryFiles;
use crate::{Location, OpenOptions, ReadOnlyReason, SaveStatus, SettingsFiles, SettingsStore};
use common::{Keyed, Prefs, Theme, config_path, empty_probe, open_in, open_keyed, read_config, write_config};

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn named_pipes_are_rejected_as_settings_and_lock_files() {
    use rustix::fs::{Mode, OFlags, open};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let lock_path = dir.path().join(".config.toml.lock");
    for path in [&path, &lock_path] {
        assert!(std::process::Command::new("mkfifo").arg(path).status().unwrap().success());
    }
    let config_reader = open(&path, OFlags::RDONLY | OFlags::NONBLOCK, Mode::empty()).unwrap();
    let writer = open(&path, OFlags::WRONLY | OFlags::NONBLOCK, Mode::empty()).unwrap();
    drop(config_reader);
    let reader = open(&lock_path, OFlags::RDONLY | OFlags::NONBLOCK, Mode::empty()).unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    let read_path = path.clone();
    let read = std::thread::spawn(move || {
        let _ = send.send(crate::DiskFiles.read_bytes(&read_path));
    });
    let result = receive.recv_timeout(Duration::from_secs(60)).expect("settings read waited on the named pipe");
    read.join().unwrap();
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidInput);
    drop(writer);
    assert!(crate::DiskFiles.lock(&path).is_none());
    drop(reader);
}

#[test]
fn comments_unknown_keys_and_order_survive_a_save() {
    let tmp = tempfile::tempdir().unwrap();
    write_config(
        tmp.path(),
        "schema_version = 2\n\n# my notes\n[appearance]\nui_scale = 1.5 # big\nfuture_key = \"kept\"\n\n[general]\nlanguage = \"de\"\n\n[plugins]\nenabled = true\n",
    );
    let (mut store, report) = open_in(tmp.path());
    assert!(report.section_errors.is_empty(), "{report:?}");
    assert_eq!(store.get().general.language, "de");
    store.update(|p| p.appearance.theme = Theme::Dark);
    store.flush().unwrap();

    let text = read_config(tmp.path());
    assert!(text.contains("# my notes"), "{text}");
    assert!(text.contains("ui_scale = 1.5 # big"), "{text}");
    assert!(text.contains("future_key = \"kept\""), "{text}");
    assert!(text.contains("[plugins]\nenabled = true"), "{text}");
    assert!(text.contains("theme = \"dark\""), "{text}");
    assert!(text.find("[appearance]").unwrap() < text.find("[general]").unwrap(), "section order changed:\n{text}");
}

#[test]
fn outside_edit_with_the_same_mtime_is_still_seen() {
    // Coarse timestamps (FAT, HFS+, network shares) can leave mtime unchanged after an edit.
    let tmp = tempfile::tempdir().unwrap();
    let (mut store, _) = open_in(tmp.path());
    store.flush().unwrap();
    let mtime = std::fs::metadata(config_path(tmp.path())).unwrap().modified().unwrap();

    let edited = read_config(tmp.path()).replace("[general]", "# same second\n[general]");
    write_config(tmp.path(), &edited);
    std::fs::File::options().write(true).open(config_path(tmp.path())).unwrap().set_modified(mtime).unwrap();

    store.update(|p| p.general.language = "fr".into());
    store.flush().unwrap();
    let text = read_config(tmp.path());
    assert!(text.contains("# same second"), "{text}");
    assert!(text.contains("language = \"fr\""), "{text}");
}

#[test]
fn a_failing_save_backs_off_and_succeeds_without_another_edit() {
    let debounce = Duration::from_millis(100);
    let dir = Path::new("/memory");
    let files = Arc::new(MemoryFiles::new());
    files.fail_writes(true);
    let options = OpenOptions::new(Location::Dir(PathBuf::from(dir))).probe(empty_probe()).debounce(debounce).files(files.clone());
    let (mut store, _) = SettingsStore::<Prefs>::open_with(options);
    let start = Instant::now();
    assert!(store.update_at(start, |p| p.general.language = "fr".into()));

    // Before the debounce passes nothing is attempted.
    assert!(matches!(store.tick(start).status, SaveStatus::Pending));

    // Each failure waits twice as long as the one before, up to the cap.
    let mut now = start + debounce;
    let mut delays = Vec::new();
    for _ in 0..7 {
        let result = store.tick(now);
        assert!(matches!(result.status, SaveStatus::Failed(_)), "{:?}", result.status);
        let deadline = result.next_deadline.expect("a retry is scheduled");
        delays.push(deadline - now);
        // Asking again before the deadline does not write.
        assert!(matches!(store.tick(now).status, SaveStatus::Pending));
        now = deadline;
    }
    let expected: Vec<Duration> = [1u32, 2, 4, 8, 16, 32, 64].into_iter().map(|s| (FIRST_RETRY_DELAY * s).min(MAX_RETRY_DELAY)).collect();
    assert_eq!(delays, expected);
    assert!(files.text(&config_path(dir)).is_none());

    // Storage works again: the next tick at the deadline saves the pending change, with no new edit.
    files.fail_writes(false);
    let result = store.tick(now);
    assert!(matches!(result.status, SaveStatus::Saved), "{:?}", result.status);
    assert!(result.next_deadline.is_none());
    assert!(!store.is_dirty());
    assert!(files.text(&config_path(dir)).as_deref().is_some_and(|text| text.contains("language = \"fr\"")));

    // The retry state is cleared: a later edit saves after the debounce, not after the old backoff.
    assert!(store.update_at(now, |p| p.general.language = "de".into()));
    assert!(matches!(store.tick(now + debounce).status, SaveStatus::Saved));
}

// #6611: one value of the wrong type resets only itself, in a section and in a map, and the file is saved again
// with the default in its place, so the next launch loads cleanly.
#[test]
fn a_wrongly_typed_value_resets_only_itself_and_is_repaired_on_disk() {
    let tmp = tempfile::tempdir().unwrap();
    write_config(
        tmp.path(),
        "schema_version = 1\n[general]\nlanguage = \"de\"\nautosave_minutes = \"ten\"\n[shortcuts]\n\"edit.fill\" = \"Cmd+F\"\n\"file.open\" = 7\n[future]\nkept = true\n",
    );
    let (mut store, report) = open_keyed(tmp.path());
    let reset: Vec<&str> = report.section_errors.iter().map(|e| e.section.as_str()).collect();
    assert_eq!(reset, ["general.autosave_minutes", "shortcuts.file.open"], "{report:?}");
    assert_eq!((store.get().general.language.as_str(), store.get().general.autosave_minutes), ("de", 5));
    assert_eq!(store.get().shortcuts.get("edit.fill").map(String::as_str), Some("Cmd+F"));
    assert!(store.is_dirty(), "the repair is saved without another edit");
    store.flush().unwrap();

    let text = read_config(tmp.path());
    assert!(text.contains("autosave_minutes = 5"), "{text}");
    assert!(!text.contains("file.open"), "{text}");
    assert!(text.contains("\"edit.fill\" = \"Cmd+F\""), "{text}");
    assert!(text.contains("[future]\nkept = true"), "{text}");
    let (_, report) = open_keyed(tmp.path());
    assert!(report.section_errors.is_empty(), "{report:?}");
}

fn sections(errors: &[crate::SectionError]) -> Vec<&str> {
    errors.iter().map(|e| e.section.as_str()).collect()
}

/// Memory files where `config.toml` cannot be written while `failing` is on; its backup can.
struct ConfigWriteFails {
    memory: MemoryFiles,
    failing: AtomicBool,
}

impl SettingsFiles for ConfigWriteFails {
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        self.memory.read_bytes(path)
    }
    fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        if self.failing.load(Ordering::SeqCst) {
            return Err(io::Error::other("the config cannot be written"));
        }
        self.memory.write(path, text)
    }
    fn move_aside(&self, path: &Path) -> io::Result<PathBuf> {
        self.memory.move_aside(path)
    }
    fn write_backup(&self, path: &Path, text: &str) -> io::Result<()> {
        self.memory.write_backup(path, text)
    }
    fn check_writable(&self, dir: &Path) -> io::Result<()> {
        self.memory.check_writable(dir)
    }
}

// A value of the wrong type that is written to the file while the store is open is reset and repaired by the next save,
// as one found at startup is, and reported once by the save that wrote the file.
#[test]
fn a_wrongly_typed_value_of_an_outside_edit_is_reported_by_the_save_that_resets_it() {
    let config = config_path(Path::new("/m"));
    let backup = crate::recovery::backup_path(&config);
    let files = Arc::new(ConfigWriteFails { memory: MemoryFiles::new(), failing: AtomicBool::new(false) });
    files.memory.put_bytes(&config, "schema_version = 1\n[general]\nlanguage = \"de\"\nautosave_minutes = 9\n");
    let open = || SettingsStore::<Keyed>::open_with(OpenOptions::new(Location::Dir("/m".into())).probe(empty_probe()).files(files.clone()));
    let (mut store, report) = open();
    assert!(report.section_errors.is_empty(), "{report:?}");
    assert_eq!(store.get().general.autosave_minutes, 9);

    let edited = "schema_version = 1\n[general]\nlanguage = \"it\" # outside\nautosave_minutes = \"ten\"\n[shortcuts]\n\"edit.fill\" = \"Cmd+F\"\n\"file.open\" = 7\n[future]\nkept = true\n";
    files.memory.put_bytes(&config, edited);
    store.update(|p| p.general.recent = vec!["a.txt".into()]);

    files.failing.store(true, Ordering::SeqCst);
    assert!(store.flush().is_err());
    assert_eq!(files.memory.text(&backup).as_deref(), Some(edited), "the save got as far as the config");
    assert_eq!(files.memory.text(&config).as_deref(), Some(edited));
    assert!(store.take_reset_values().is_empty(), "a failed save resets nothing");
    assert_eq!(store.get().general.autosave_minutes, 9);
    files.failing.store(false, Ordering::SeqCst);
    store.flush().unwrap();

    assert_eq!(sections(&store.take_reset_values()), ["general.autosave_minutes", "shortcuts.file.open"]);
    assert!(store.take_reset_values().is_empty(), "the list is drained");
    assert!(store.take_merged_change());
    let general = &store.get().general;
    assert_eq!((general.language.as_str(), general.autosave_minutes, general.recent.as_slice()), ("it", 5, &["a.txt".to_owned()][..]));
    assert_eq!(store.get().shortcuts.iter().collect::<Vec<_>>(), [(&"edit.fill".to_owned(), &"Cmd+F".to_owned())]);

    let text = files.memory.text(&config).unwrap();
    assert!(text.contains("language = \"it\" # outside"), "{text}");
    assert!(text.contains("autosave_minutes = 5"), "{text}");
    assert!(!text.contains("file.open"), "{text}");
    assert!(text.contains("[future]\nkept = true"), "{text}");
    assert_eq!(files.memory.text(&backup).as_deref(), Some(edited), "the backup keeps the edit");

    store.update(|p| p.general.language = "fr".into());
    store.flush().unwrap();
    assert!(store.take_reset_values().is_empty(), "a later save does not report the values again");
    let (_, report) = open();
    assert!(report.section_errors.is_empty(), "{report:?}");
}

#[test]
fn only_values_the_save_resets_are_reported_from_an_outside_edit() {
    // The outside edit and the values reported. This store changes the minutes to 12 in each case, which replaces minutes
    // that do not fit.
    let cases: [(&str, &[&str]); 4] = [
        ("[general]\nlanguage = \"it\"\n", &[]),
        ("[general]\nautosave_minutes = \"ten\"\n", &[]),
        ("shortcuts = 5\n[general]\nautosave_minutes = 9\n", &["shortcuts"]),
        ("[general]\nlanguage = 5\nautosave_minutes = -1\n", &["general.language"]),
    ];
    for (edit, reported) in cases {
        let config = config_path(Path::new("/m"));
        let files = Arc::new(MemoryFiles::new());
        files.put_bytes(&config, "schema_version = 1\n[general]\nautosave_minutes = 9\n");
        let (mut store, _) =
            SettingsStore::<Keyed>::open_with(OpenOptions::new(Location::Dir("/m".into())).probe(empty_probe()).files(files.clone()));
        files.put_bytes(&config, format!("schema_version = 1\n{edit}"));
        store.update(|p| p.general.autosave_minutes = 12);
        store.flush().unwrap();
        assert_eq!(sections(&store.take_reset_values()), reported, "{edit}");
        assert_eq!(store.get().general.autosave_minutes, 12, "{edit}");
        let saved = files.text(&config).unwrap();
        let (_, errors) = crate::document::deserialize_sections::<Keyed>(&crate::document::parse(&saved).unwrap());
        assert!(errors.is_empty(), "{edit}: {errors:?}\n{saved}");
    }
}

/// Settings with a list that is merged entry by entry, whose entries the merge takes by their text alone, and a list of
/// tables.
#[derive(serde::Serialize, serde::Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
struct Listed {
    level: u32,
    themes: Vec<Theme>,
    sets: Vec<Set>,
    profiles: std::collections::BTreeMap<String, Profile>,
    rules: Option<Vec<Rule>>,
}

#[derive(serde::Serialize, serde::Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
struct Set {
    name: String,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Debug)]
struct Profile {
    name: String,
    #[serde(default)]
    themes: Vec<Theme>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Debug)]
struct Rule {
    theme: Theme,
}

impl crate::Settings for Listed {
    const APP_ID: &'static str = "listedcraft";
    const SCHEMA_VERSION: u32 = 1;

    fn merge_rule(path: &[&str]) -> crate::MergeRule {
        match path {
            ["themes"] | ["profiles", _, "themes"] => crate::MergeRule::Entries { key: |v| v.as_str().map(str::to_owned) },
            ["rules"] => crate::MergeRule::Entries { key: |v| v.as_inline_table()?.get("theme")?.as_str().map(str::to_owned) },
            _ => crate::MergeRule::ByKey,
        }
    }
}

// The repair writes only the values that do not fit: a list keeps the entries of both sides when the outside edit put one
// into it that cannot be read, and a list next to it keeps its comment and the key this build does not know.
#[test]
fn repairing_an_outside_edit_keeps_this_stores_changes_and_the_other_settings() {
    let config = config_path(Path::new("/m"));
    let files = Arc::new(MemoryFiles::new());
    files.put_bytes(&config, "schema_version = 1\nthemes = [\"light\"]\n");
    let options = OpenOptions::<Listed>::new(Location::Dir("/m".into())).probe(empty_probe()).files(files.clone());
    let (mut store, _) = SettingsStore::open_with(options);
    let edit = "schema_version = 1\nlevel = \"high\" # outside\nthemes = [\"light\", \"plaid\", \"light\"]\n\n[[sets]]\n# a note\nname = \"a\"\nfuture = 1\n";
    files.put_bytes(&config, edit);
    store.update(|p| p.themes.push(Theme::Dark));
    store.flush().unwrap();

    assert_eq!(sections(&store.take_reset_values()), ["level", "themes"]);
    assert_eq!(
        store.get(),
        &Listed { themes: vec![Theme::Light, Theme::Dark, Theme::Light], sets: vec![Set { name: "a".into() }], ..Listed::default() }
    );
    let text = files.text(&config).unwrap();
    assert!(text.contains("level = 0 # outside"), "{text}");
    assert!(text.contains("[[sets]]\n# a note\nname = \"a\"\nfuture = 1\n"), "{text}");
    let (read, errors) = crate::document::deserialize_sections::<Listed>(&crate::document::parse(&text).unwrap());
    assert!(errors.is_empty(), "{errors:?}\n{text}");
    assert_eq!(&read, store.get());
}

#[test]
fn repairing_a_list_keeps_entries_that_fit_with_required_siblings() {
    let config = config_path(Path::new("/m"));
    let files = Arc::new(MemoryFiles::new());
    files.put_bytes(&config, "schema_version = 1\n");
    let open = || SettingsStore::<Listed>::open_with(OpenOptions::new(Location::Dir("/m".into())).probe(empty_probe()).files(files.clone()));
    let (mut store, _) = open();
    files.put_bytes(&config, "schema_version = 1\n[profiles.work]\nname = \"Work\"\nthemes = [\"light\", \"plaid\", \"dark\"]\n");
    store.update(|p| p.level = 1);
    store.flush().unwrap();

    assert_eq!(sections(&store.take_reset_values()), ["profiles.work.themes"]);
    let (reopened, report) = open();
    assert!(report.section_errors.is_empty(), "{report:?}");
    assert_eq!(reopened.get(), store.get());
    assert_eq!(store.get().profiles["work"], Profile { name: "Work".into(), themes: vec![Theme::Light, Theme::Dark] });
}

#[test]
fn repairing_more_bad_list_entries_does_not_redecode_unrelated_settings() {
    use std::sync::atomic::AtomicUsize;

    static PAYLOAD_READS: AtomicUsize = AtomicUsize::new(0);

    fn read_payload<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
        let text = <String as serde::Deserialize>::deserialize(de)?;
        if !text.is_empty() {
            PAYLOAD_READS.fetch_add(1, Ordering::Relaxed);
        }
        Ok(text)
    }

    #[derive(serde::Serialize, serde::Deserialize, Default, Clone, PartialEq)]
    #[serde(default)]
    struct WithPayload {
        level: u32,
        #[serde(deserialize_with = "read_payload")]
        payload: String,
        themes: Vec<Theme>,
    }

    impl crate::Settings for WithPayload {
        const APP_ID: &'static str = "payloadcraft";
        const SCHEMA_VERSION: u32 = 1;

        fn merge_rule(path: &[&str]) -> crate::MergeRule {
            <Listed as crate::Settings>::merge_rule(path)
        }
    }

    let payload = "x".repeat(4096);
    let repair = |bad_entries: usize| {
        let config = config_path(Path::new("/m"));
        let files = Arc::new(MemoryFiles::new());
        files.put_bytes(&config, "schema_version = 1\n");
        let options = OpenOptions::<WithPayload>::new(Location::Dir("/m".into())).probe(empty_probe()).files(files.clone());
        let (mut store, _) = SettingsStore::open_with(options);
        let bad = "\"plaid\", ".repeat(bad_entries);
        files.put_bytes(&config, format!("schema_version = 1\npayload = \"{payload}\"\nthemes = [{bad}\"light\"]\n"));
        store.update(|p| p.level = 1);
        PAYLOAD_READS.store(0, Ordering::Relaxed);
        store.flush().unwrap();
        assert_eq!(sections(&store.take_reset_values()), ["themes"]);
        assert_eq!(store.get().payload, payload);
        assert_eq!(store.get().themes, [Theme::Light]);
        PAYLOAD_READS.load(Ordering::Relaxed)
    };

    let short = repair(1);
    let long = repair(128);
    assert!(long <= short, "the unchanged payload was read {short} times for one bad entry and {long} times for 128");
}

#[test]
fn repairing_a_fixed_length_list_falls_back_when_the_filtered_list_does_not_fit() {
    #[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Debug)]
    #[serde(default)]
    struct Fixed {
        themes: [Theme; 2],
    }

    impl Default for Fixed {
        fn default() -> Self {
            Self { themes: [Theme::Dark, Theme::Dark] }
        }
    }

    impl crate::Settings for Fixed {
        const APP_ID: &'static str = "fixedcraft";
        const SCHEMA_VERSION: u32 = 1;

        fn merge_rule(path: &[&str]) -> crate::MergeRule {
            <Listed as crate::Settings>::merge_rule(path)
        }
    }

    let config = config_path(Path::new("/m"));
    let files = Arc::new(MemoryFiles::new());
    files.put_bytes(&config, "schema_version = 1\nthemes = [\"dark\", \"dark\"]\n");
    let open = || SettingsStore::<Fixed>::open_with(OpenOptions::new(Location::Dir("/m".into())).probe(empty_probe()).files(files.clone()));
    let (mut store, _) = open();
    // The merged list is light, plaid, plaid. A fixed-length list reads its first two entries, so one of them has to be wrong.
    files.put_bytes(&config, "schema_version = 1\nthemes = [\"plaid\", \"plaid\"]\n");
    let local = [Theme::Light, Theme::Dark];
    store.update(|p| p.themes = local);
    store.flush().unwrap();

    assert_eq!(sections(&store.take_reset_values()), ["themes"]);
    let (reopened, report) = open();
    assert!(report.section_errors.is_empty(), "{report:?}");
    assert_eq!(reopened.get(), store.get());
    assert_eq!(store.get().themes, local);
}

#[test]
fn repairing_an_array_of_tables_saves_an_explicit_empty_list() {
    let config = config_path(Path::new("/m"));
    let files = Arc::new(MemoryFiles::new());
    files.put_bytes(&config, "schema_version = 1\n");
    let open = || SettingsStore::<Listed>::open_with(OpenOptions::new(Location::Dir("/m".into())).probe(empty_probe()).files(files.clone()));
    let (mut store, _) = open();
    files.put_bytes(&config, "schema_version = 1\n[[rules]]\ntheme = \"plaid\"\n");
    store.update(|p| p.level = 1);
    store.flush().unwrap();

    assert_eq!(sections(&store.take_reset_values()), ["rules"]);
    assert_eq!(store.get().rules, Some(Vec::new()));
    let (reopened, report) = open();
    assert!(report.section_errors.is_empty(), "{report:?}");
    assert_eq!(reopened.get(), store.get());
}

// Another program can replace the file between the look at it and the save that writes the backup's values back. What that
// save resets is part of what opening the store did.
#[test]
fn values_reset_by_the_save_that_opening_makes_are_in_the_report() {
    let config = PathBuf::from("/m/config.toml");
    let text = "schema_version = 2\n[general]\nlanguage = \"fr\"\nautosave_minutes = \"ten\"\n".to_owned();
    let files = Arc::new(ReplacedBeforeSave { memory: MemoryFiles::new(), text, reads: Mutex::new(0) });
    files.memory.put_bytes(&config, "");
    files.memory.put_bytes(crate::recovery::backup_path(&config), "schema_version = 2\n[general]\nlanguage = \"it\"\n");
    let options = OpenOptions::<Prefs>::new(Location::Dir(PathBuf::from("/m"))).probe(empty_probe()).files(files);
    let (mut store, report) = SettingsStore::open_with(options);
    assert_eq!((store.get().general.language.as_str(), store.get().general.autosave_minutes), ("fr", 5));
    assert_eq!(sections(&report.section_errors), ["general.autosave_minutes"]);
    assert!(store.take_reset_values().is_empty(), "reported once");
}

// An entry the app takes out of a map leaves the file too; keys the type doesn't know stay.
#[test]
fn a_map_entry_the_app_removes_is_removed_from_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    write_config(tmp.path(), "schema_version = 1\n[shortcuts]\na = \"A\"\nb = \"B\"\n[future]\nkept = true\n");
    let (mut store, _) = open_keyed(tmp.path());
    store.update(|p| {
        p.shortcuts.remove("a");
    });
    store.flush().unwrap();
    let (mut reopened, _) = open_keyed(tmp.path());
    assert_eq!(reopened.get().shortcuts.keys().collect::<Vec<_>>(), ["b"], "{}", read_config(tmp.path()));
    assert!(read_config(tmp.path()).contains("[future]\nkept = true"));

    reopened.update(|p| p.shortcuts.clear());
    reopened.flush().unwrap();
    let (last, _) = open_keyed(tmp.path());
    assert!(last.get().shortcuts.is_empty(), "{}", read_config(tmp.path()));
}

// #3773: words read from another file (a custom dictionary) count as loaded, not as this instance's edit, so a
// later save of another change does not write back an entry a second instance removed meanwhile.
#[test]
fn a_loaded_change_is_not_saved_over_another_instances_edit() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut first, _) = open_in(tmp.path());
    first.flush().unwrap();
    let (mut second, _) = open_in(tmp.path());

    let entry = "loaded".to_owned();
    assert!(first.update_loaded(|p| p.general.recent.push(entry.clone())));
    assert!(!first.is_dirty(), "a loaded change schedules no save");
    // The second instance loads the same entry, and its user removes it; the other change makes its file differ from
    // the one the first instance last read, so the first merges on its next save.
    second.update_loaded(|p| p.general.recent.push(entry.clone()));
    second.update(|p| {
        p.general.recent.retain(|e| *e != entry);
        p.general.autosave_minutes = 10;
    });
    second.flush().unwrap();

    first.update(|p| p.general.language = "fr".into());
    first.flush().unwrap();
    let (reloaded, _) = open_in(tmp.path());
    assert!(!reloaded.get().general.recent.contains(&entry), "{}", read_config(tmp.path()));
    assert_eq!((reloaded.get().general.language.as_str(), reloaded.get().general.autosave_minutes), ("fr", 10), "both saves merged");
}

/// Options for a `Prefs` store in `dir`, importing `legacy.txt` (its text is the language) when there is no
/// `config.toml`.
fn read_options(dir: &Path) -> OpenOptions<Prefs> {
    fn parse(files: &[crate::migrate::LegacyInput<'_>]) -> Result<(Prefs, Vec<crate::SectionError>), String> {
        let [Ok(Some(bytes)), Ok(None)] = files else { return Err("expected a language file and an absent sibling".into()) };
        let mut prefs = Prefs::default();
        prefs.general.language = String::from_utf8(bytes.to_vec()).map_err(|e| e.to_string())?;
        Ok((prefs, Vec::new()))
    }
    let legacy = crate::LegacyFile { paths: vec![dir.join("legacy.txt"), dir.join("legacy-missing.txt")], parse };
    OpenOptions::new(Location::Dir(dir.to_path_buf())).probe(empty_probe()).legacy(vec![legacy])
}

#[test]
fn a_read_sees_what_a_store_wrote_and_touches_nothing_on_disk() {
    let tmp = tempfile::tempdir().unwrap();

    // A folder that does not exist reads as defaults and is not created.
    let missing = tmp.path().join("missing");
    let (prefs, _) = SettingsStore::<Prefs>::read(&read_options(&missing));
    assert_eq!(prefs, Prefs::default());
    assert!(!missing.exists(), "a read creates no folder");

    // With no config.toml the legacy file is imported in memory only.
    std::fs::write(tmp.path().join("legacy.txt"), "nl").unwrap();
    let (prefs, report) = SettingsStore::<Prefs>::read(&read_options(tmp.path()));
    assert_eq!(prefs.general.language, "nl");
    assert_eq!(report.source, crate::Source::Legacy(tmp.path().join("legacy.txt")));
    assert!(report.section_errors.is_empty());
    assert_eq!(std::fs::read_to_string(tmp.path().join("legacy.txt")).unwrap(), "nl", "the legacy source stays readable for rollback");
    assert!(!config_path(tmp.path()).exists(), "a read writes no config.toml");

    // What an opened store saved is what a read sees, ahead of the legacy file.
    let (mut store, _) = SettingsStore::open_with(read_options(tmp.path()));
    store.update(|p| p.general.language = "de".into());
    store.flush().unwrap();
    let (prefs, _) = SettingsStore::<Prefs>::read(&read_options(tmp.path()));
    assert_eq!(prefs.general.language, "de");

    // A damaged config.toml without a backup reads as defaults and stays where it is, unchanged.
    let broken = "schema_version = 2\n[general\nlanguage = \"fr\"\n";
    write_config(tmp.path(), broken);
    let (prefs, report) = SettingsStore::<Prefs>::read(&read_options(tmp.path()));
    assert_eq!(prefs.general.language, Prefs::default().general.language);
    assert!(report.broken_moved_to.is_none());
    assert_eq!(report.damaged.as_deref(), Some(config_path(tmp.path()).as_path()), "a damaged file is named, not read as absent");
    assert!(report.has_problems());
    assert_eq!(read_config(tmp.path()), broken, "a read never moves or rewrites the file");
    let moved = std::fs::read_dir(tmp.path()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("config.broken-"));
    assert!(!moved, "nothing is moved aside");

    // With a good backup its values are read, and both files stay as they are.
    let backup = crate::recovery::backup_path(&config_path(tmp.path()));
    let good = "schema_version = 2\n[general]\nlanguage = \"it\"\n";
    std::fs::write(&backup, good).unwrap();
    for text in [broken, ""] {
        write_config(tmp.path(), text);
        let (prefs, report) = SettingsStore::<Prefs>::read(&read_options(tmp.path()));
        assert_eq!(prefs.general.language, "it");
        assert_eq!(report.restored_from.as_deref(), Some(backup.as_path()));
        assert_eq!(read_config(tmp.path()), text);
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), good);
    }
}

#[test]
fn restored_values_that_cannot_be_written_yet_are_saved_by_a_later_tick() {
    let files = Arc::new(MemoryFiles::new());
    let config = PathBuf::from("/m/config.toml");
    files.put_bytes(&config, "");
    files.put_bytes(crate::recovery::backup_path(&config), "schema_version = 2\n[general]\nlanguage = \"it\"\n");
    files.fail_writes(true);
    let options = OpenOptions::<Prefs>::new(Location::Dir(PathBuf::from("/m"))).probe(empty_probe()).files(files.clone());
    let (mut store, report) = SettingsStore::open_with(options);
    assert_eq!(store.get().general.language, "it");
    assert!(report.restored_from.is_some() && !store.is_read_only(), "{report:?}");
    assert_eq!(files.text(&config).as_deref(), Some(""));

    files.fail_writes(false);
    assert!(matches!(store.tick(Instant::now()).status, SaveStatus::Saved));
    assert!(files.text(&config).unwrap().contains("language = \"it\""));
}

#[test]
fn a_store_in_a_folder_it_cannot_write_shows_the_values_of_the_backup() {
    let files = Arc::new(MemoryFiles::new());
    let config = PathBuf::from("/m/config.toml");
    files.put_bytes(&config, "[general");
    files.put_bytes(crate::recovery::backup_path(&config), "schema_version = 2\n[general]\nlanguage = \"it\"\n");
    let options = OpenOptions::<Prefs>::new(Location::Dir(PathBuf::from("/m"))).probe(empty_probe()).files(Arc::new(NotWritable(files.clone())));
    let (store, report) = SettingsStore::open_with(options);
    assert!(store.is_read_only());
    assert_eq!(store.get().general.language, "it");
    assert!(report.restored_from.is_some(), "{report:?}");
    assert_eq!(files.text(&config).as_deref(), Some("[general"));
}

/// Memory files where another process replaces `config.toml` just before this one gets the lock.
struct ReplacedBeforeLock {
    memory: MemoryFiles,
    text: &'static str,
}

impl SettingsFiles for ReplacedBeforeLock {
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        self.memory.read_bytes(path)
    }
    fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        self.memory.write(path, text)
    }
    fn move_aside(&self, path: &Path) -> io::Result<PathBuf> {
        self.memory.move_aside(path)
    }
    fn write_backup(&self, path: &Path, text: &str) -> io::Result<()> {
        self.memory.write_backup(path, text)
    }
    fn check_writable(&self, dir: &Path) -> io::Result<()> {
        self.memory.check_writable(dir)
    }
    fn lock(&self, path: &Path) -> Option<Box<dyn Any + Send>> {
        self.memory.put_bytes(path, self.text);
        None
    }
}

#[test]
fn a_good_file_another_process_writes_during_the_recovery_is_kept() {
    let config = PathBuf::from("/m/config.toml");
    let backup_path = crate::recovery::backup_path(&config);
    for backup in [None, Some("schema_version = 2\n[general]\nlanguage = \"it\"\n")] {
        let text = "schema_version = 2\n[general]\nlanguage = \"it\"\nautosave_minutes = 9\n";
        let files = Arc::new(ReplacedBeforeLock { memory: MemoryFiles::new(), text });
        files.memory.put_bytes(&config, "[general");
        if let Some(backup) = backup {
            files.memory.put_bytes(&backup_path, backup);
        }
        let options = OpenOptions::<Prefs>::new(Location::Dir(PathBuf::from("/m"))).probe(empty_probe()).files(files.clone());
        let (store, report) = SettingsStore::open_with(options);
        assert!(report.broken_moved_to.is_none(), "{report:?}");
        assert_eq!((store.get().general.language.as_str(), store.get().general.autosave_minutes), ("it", 9));
        assert_eq!(files.memory.text(&config).as_deref(), Some(text));
        assert_eq!(files.memory.text(&backup_path).as_deref(), backup);
    }
}

#[test]
fn a_file_another_process_blanks_before_the_lock_opens_with_defaults() {
    let config = PathBuf::from("/m/config.toml");
    let files = Arc::new(ReplacedBeforeLock { memory: MemoryFiles::new(), text: "" });
    files.memory.put_bytes(&config, "[general");
    let options = OpenOptions::<Prefs>::new(Location::Dir(PathBuf::from("/m"))).probe(empty_probe()).files(files.clone());
    let (store, report) = SettingsStore::open_with(options);
    assert!(report.broken_moved_to.is_none(), "{report:?}");
    assert_eq!(store.get(), &Prefs::default());
    assert!(!store.is_read_only());
    assert_eq!(files.memory.text(&config).as_deref(), Some(""));
}

#[test]
fn a_good_file_written_during_recovery_wins_over_repaired_backup_values() {
    let config = PathBuf::from("/m/config.toml");
    let text = "schema_version = 2\n[general]\nlanguage = \"fr\"\nfuture_key = \"kept\"\n";
    let files = Arc::new(ReplacedBeforeLock { memory: MemoryFiles::new(), text });
    files.memory.put_bytes(&config, "[general");
    files.memory.put_bytes(crate::recovery::backup_path(&config), "schema_version = 2\n[general]\nlanguage = 5\nold_key = true\n");
    let options = OpenOptions::<Prefs>::new(Location::Dir(PathBuf::from("/m"))).probe(empty_probe()).files(files.clone());
    let (store, report) = SettingsStore::open_with(options);
    assert!(report.restored_from.is_none(), "{report:?}");
    assert_eq!(store.get().general.language, "fr");
    assert_eq!(files.memory.text(&config).as_deref(), Some(text));
}

#[test]
fn a_newer_file_another_process_writes_during_the_recovery_opens_read_only() {
    let config = PathBuf::from("/m/config.toml");
    let text = "schema_version = 9\n[general]\nlanguage = \"fr\"\n";
    let files = Arc::new(ReplacedBeforeLock { memory: MemoryFiles::new(), text });
    files.memory.put_bytes(&config, "");
    files.memory.put_bytes(crate::recovery::backup_path(&config), "schema_version = 2\n[general]\nlanguage = \"it\"\n");
    let options = OpenOptions::<Prefs>::new(Location::Dir(PathBuf::from("/m"))).probe(empty_probe()).files(files.clone());
    let (store, report) = SettingsStore::open_with(options);
    assert!(report.read_only.is_some() && report.restored_from.is_none(), "{report:?}");
    assert_eq!(store.get().general.language, "fr");
    assert_eq!(files.memory.text(&config).as_deref(), Some(text));
}

/// Memory files where a program that takes no lock replaces `config.toml` just before its third read: the one of the save
/// that writes the values of the backup back.
struct ReplacedBeforeSave {
    memory: MemoryFiles,
    text: String,
    reads: Mutex<usize>,
}

impl SettingsFiles for ReplacedBeforeSave {
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        if path.ends_with("config.toml") {
            let mut reads = self.reads.lock().unwrap();
            *reads += 1;
            if *reads == 3 {
                self.memory.put_bytes(path, self.text.as_str());
            }
        }
        self.memory.read_bytes(path)
    }
    fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        self.memory.write(path, text)
    }
    fn move_aside(&self, path: &Path) -> io::Result<PathBuf> {
        self.memory.move_aside(path)
    }
    fn write_backup(&self, path: &Path, text: &str) -> io::Result<()> {
        self.memory.write_backup(path, text)
    }
    fn check_writable(&self, dir: &Path) -> io::Result<()> {
        self.memory.check_writable(dir)
    }
}

#[test]
fn a_file_the_recovery_must_not_overwrite_is_named_in_the_report() {
    let config = PathBuf::from("/m/config.toml");
    let newer = "schema_version = 9\n[general]\nlanguage = \"fr\"\n".to_owned();
    let oversized = "#".repeat(usize::try_from(crate::store::MAX_CONFIG_BYTES).unwrap() + 1);
    let is_newer = |reason: &ReadOnlyReason| matches!(reason, ReadOnlyReason::NewerSchema { file: 9, app: 2 });
    let is_oversized = |reason: &ReadOnlyReason| matches!(reason, ReadOnlyReason::Unreadable(e) if e.kind() == io::ErrorKind::FileTooLarge);
    let expectations: [&dyn Fn(&ReadOnlyReason) -> bool; 2] = [&is_newer, &is_oversized];
    let files = [(newer, "fr".to_owned()), (oversized, Prefs::default().general.language)];
    for ((text, language), expected) in files.into_iter().zip(expectations) {
        let files = Arc::new(ReplacedBeforeSave { memory: MemoryFiles::new(), text: text.clone(), reads: Mutex::new(0) });
        files.memory.put_bytes(&config, "");
        files.memory.put_bytes(crate::recovery::backup_path(&config), "schema_version = 2\n[general]\nlanguage = \"it\"\n");
        let options = OpenOptions::<Prefs>::new(Location::Dir(PathBuf::from("/m"))).probe(empty_probe()).files(files.clone());
        let (store, report) = SettingsStore::open_with(options);
        assert!(store.is_read_only());
        assert!(report.read_only.as_ref().is_some_and(expected), "the report gives the reason: {:?}", report.read_only);
        assert_eq!(report.restored_from, None, "the values are not those of the backup");
        assert_eq!(store.get().general.language, language);
        assert!(files.memory.text(&config).as_deref() == Some(text.as_str()), "the file stays as the other program wrote it");
    }
}

// With no file at all the next start would use the defaults.
#[test]
fn a_damaged_file_stays_in_place_when_the_restored_one_cannot_be_written() {
    let config = Path::new("/m").join("config.toml");
    let backup = crate::recovery::backup_path(&config);
    let (damaged, good) = ("[general", "schema_version = 2\n[general]\nlanguage = \"it\"\n");
    let key = |path: &Path| path.to_string_lossy().into_owned();
    let used = key(&config).len() + damaged.len() + key(&backup).len() + good.len();
    let copy = key(&config.with_file_name("config.aside-1.toml")).len() + damaged.len();
    // The first quota leaves no room for a copy. The second fits only the copy.
    for quota in [used, used + copy] {
        let items = crate::testing::MemoryItems::with_quota(quota);
        crate::Items::set(&items, &key(&config), damaged).unwrap();
        crate::Items::set(&items, &key(&backup), good).unwrap();
        let before = items.all();
        let files = Arc::new(crate::LocalStorageFiles::over(Arc::new(items.clone()), 1 << 20));
        let options = OpenOptions::<Prefs>::new(Location::Dir(PathBuf::from("/m"))).probe(empty_probe()).files(files);
        let (store, report) = SettingsStore::open_with(options);
        assert_eq!(store.get().general.language, "it");
        assert!(store.is_dirty() && report.broken_moved_to.is_none(), "{report:?}");
        assert_eq!(items.all(), before);
    }
}

/// Memory files in a folder that accepts no new file.
struct NotWritable(Arc<MemoryFiles>);

impl SettingsFiles for NotWritable {
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        self.0.read_bytes(path)
    }
    fn write(&self, _: &Path, _: &str) -> io::Result<()> {
        Err(io::ErrorKind::PermissionDenied.into())
    }
    fn move_aside(&self, _: &Path) -> io::Result<PathBuf> {
        Err(io::ErrorKind::PermissionDenied.into())
    }
    fn write_backup(&self, _: &Path, _: &str) -> io::Result<()> {
        Err(io::ErrorKind::PermissionDenied.into())
    }
    fn check_writable(&self, _: &Path) -> io::Result<()> {
        Err(io::ErrorKind::PermissionDenied.into())
    }
}

#[test]
fn a_failed_or_rejected_legacy_read_keeps_its_slot_and_reports_without_an_import() {
    let tmp = tempfile::tempdir().unwrap();

    // Ordered slots preserve a valid sibling even when the first section is absent or damaged.
    fn sections(inputs: &[crate::migrate::LegacyInput<'_>]) -> Result<(Prefs, Vec<crate::SectionError>), String> {
        let mut prefs = Prefs::default();
        let mut errors = Vec::new();
        for (index, input) in inputs.iter().enumerate() {
            let result = match input {
                Ok(Some(bytes)) => std::str::from_utf8(bytes).map(Some).map_err(|e| e.to_string()),
                Ok(None) => Ok(None),
                Err(e) => Err(e.to_string()),
            };
            match result {
                Ok(Some(text)) if index == 1 => prefs.general.language = text.to_owned(),
                Ok(_) => {}
                Err(message) => errors.push(crate::SectionError { section: format!("section{index}"), message }),
            }
        }
        Ok((prefs, errors))
    }
    let sibling = tmp.path().join("preferences.raw");
    std::fs::write(&sibling, "fr").unwrap();
    for first in [tmp.path().join("absent.raw"), tmp.path().join("invalid.raw"), tmp.path().to_path_buf()] {
        if first.ends_with("invalid.raw") {
            std::fs::write(&first, [0xff]).unwrap();
        }
        for open in [false, true] {
            let legacy = crate::LegacyFile { paths: vec![first.clone(), sibling.clone()], parse: sections };
            let options = OpenOptions::new(Location::Dir(tmp.path().to_path_buf())).probe(empty_probe()).legacy(vec![legacy]);
            let (prefs, report) = if open {
                let (store, report) = SettingsStore::<Prefs>::open_with(options);
                (store.get().clone(), report)
            } else {
                SettingsStore::<Prefs>::read(&options)
            };
            assert_eq!(prefs.general.language, "fr", "a bad sibling cannot discard the readable section");
            assert_eq!(report.section_errors.is_empty(), first.ends_with("absent.raw"));
            let source = if first.ends_with("invalid.raw") { first.clone() } else { sibling.clone() };
            assert_eq!(report.source, crate::Source::Legacy(source), "the first raw read names the import");
        }
    }

    let memory = Arc::new(MemoryFiles::new());
    memory.put_bytes("invalid.raw", [0xff]);
    memory.put_bytes("preferences.raw", b"es".to_vec());
    let options = OpenOptions::new(Location::Dir(PathBuf::from("/raw")))
        .probe(empty_probe())
        .files(memory.clone())
        .legacy(vec![crate::LegacyFile { paths: vec!["invalid.raw".into(), "preferences.raw".into()], parse: sections }]);
    let (prefs, report) = SettingsStore::<Prefs>::read(&options);
    assert_eq!(prefs.general.language, "es");
    assert!(!report.section_errors.is_empty(), "invalid UTF-8 reaches the section parser");
    assert!(memory.read(Path::new("invalid.raw")).is_err(), "ordinary text reads still reject invalid UTF-8");

    fn reject(_inputs: &[crate::migrate::LegacyInput<'_>]) -> Result<(Prefs, Vec<crate::SectionError>), String> {
        Err("legacy format is unusable".into())
    }
    for open in [false, true] {
        let options = OpenOptions::new(Location::Dir(PathBuf::from("/raw"))).probe(empty_probe()).files(memory.clone()).legacy(vec![
            crate::LegacyFile { paths: vec!["invalid.raw".into()], parse: reject },
            crate::LegacyFile { paths: vec!["absent.raw".into(), "preferences.raw".into()], parse: sections },
        ]);
        let (prefs, report) = if open {
            let (store, report) = SettingsStore::<Prefs>::open_with(options);
            (store.get().clone(), report)
        } else {
            SettingsStore::<Prefs>::read(&options)
        };
        assert_eq!(prefs.general.language, "es", "a rejected entry cannot stop later imports");
        assert_eq!(report.source, crate::Source::Legacy(PathBuf::from("preferences.raw")));
        assert!(!report.section_errors.is_empty(), "both loading paths retain diagnostics from rejected entries");
    }

    for open in [false, true] {
        for parse in [sections as crate::migrate::ParseLegacy<Prefs>, reject] {
            let options = OpenOptions::new(Location::Dir(tmp.path().to_path_buf()))
                .probe(empty_probe())
                .legacy(vec![crate::LegacyFile { paths: vec![tmp.path().to_path_buf()], parse }]);
            let (prefs, report) = if open {
                let (store, report) = SettingsStore::<Prefs>::open_with(options);
                (store.get().clone(), report)
            } else {
                SettingsStore::<Prefs>::read(&options)
            };
            assert_eq!(prefs, Prefs::default());
            assert!(matches!(report.source, crate::Source::Defaults));
            assert!(!report.section_errors.is_empty(), "a failed read is reported even when nothing imports");
        }

        let options = OpenOptions::new(Location::Dir(PathBuf::from("/raw")))
            .probe(empty_probe())
            .files(memory.clone())
            .legacy(vec![crate::LegacyFile { paths: vec!["invalid.raw".into()], parse: reject }]);
        let (prefs, report) = if open {
            let (store, report) = SettingsStore::<Prefs>::open_with(options);
            (store.get().clone(), report)
        } else {
            SettingsStore::<Prefs>::read(&options)
        };
        assert_eq!(prefs, Prefs::default());
        assert!(matches!(report.source, crate::Source::Defaults));
        assert!(
            report.section_errors.iter().any(|error| error.message == "legacy format is unusable"),
            "a rejected readable import is reported even when nothing imports"
        );
    }
}

/// A portable folder that is not writable: `read` loads the platform folder, as `open_with` does.
#[cfg(unix)]
#[test]
fn a_read_falls_back_to_the_platform_folder_like_an_open() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let exe = tmp.path().join("exe");
    let portable = exe.join("config");
    let platform = tmp.path().join("platform");
    std::fs::create_dir_all(&portable).unwrap();
    std::fs::create_dir_all(platform.join("testcraft")).unwrap();
    std::fs::write(exe.join("portable"), "").unwrap();
    write_config(&portable, "schema_version = 2\n[general]\nlanguage = \"portable\"\n");
    write_config(&platform.join("testcraft"), "schema_version = 2\n[general]\nlanguage = \"platform\"\n");
    let options = || {
        let probe = crate::Probe { env: Box::new(|_| None), exe_dir: Some(exe.clone()), platform_config_dir: Some(platform.clone()) };
        OpenOptions::<Prefs>::new(Location::Auto).probe(probe)
    };
    let (prefs, _) = SettingsStore::<Prefs>::read(&options());
    assert_eq!(prefs.general.language, "portable");

    std::fs::set_permissions(&portable, std::fs::Permissions::from_mode(0o555)).unwrap();
    let (prefs, report) = SettingsStore::<Prefs>::read(&options());
    let (store, _) = SettingsStore::open_with(options());
    std::fs::set_permissions(&portable, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(prefs.general.language, "platform");
    assert!(report.warning.is_some());
    assert_eq!(store.get().general.language, "platform", "an open takes the same folder");
}

/// A call the store made on its files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Call {
    Lock,
    Read,
    Backup,
    Write,
    /// The lock's guard was dropped.
    Unlock,
}

type Calls = Arc<Mutex<Vec<Call>>>;

/// [`MemoryFiles`] that records the order of the store's calls, with a lock whose release is recorded too.
#[derive(Default)]
struct Recording {
    inner: MemoryFiles,
    calls: Calls,
}

impl Recording {
    fn record(&self, call: Call) {
        self.calls.lock().unwrap().push(call);
    }

    /// The calls since the last take.
    fn take(&self) -> Vec<Call> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

struct Guard(Calls);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.lock().unwrap().push(Call::Unlock);
    }
}

impl SettingsFiles for Recording {
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        self.record(Call::Read);
        self.inner.read_bytes(path)
    }

    fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        self.record(Call::Write);
        self.inner.write(path, text)
    }

    fn move_aside(&self, path: &Path) -> io::Result<PathBuf> {
        self.inner.move_aside(path)
    }

    fn write_backup(&self, path: &Path, text: &str) -> io::Result<()> {
        self.record(Call::Backup);
        self.inner.write_backup(path, text)
    }

    fn check_writable(&self, dir: &Path) -> io::Result<()> {
        self.inner.check_writable(dir)
    }

    fn lock(&self, path: &Path) -> Option<Box<dyn Any + Send>> {
        let _ = path;
        self.record(Call::Lock);
        Some(Box::new(Guard(self.calls.clone())))
    }
}

// SG-41: two processes saving at once must take turns from the disk check to the write, or the later one writes over
// what the earlier one just merged in.
#[test]
fn a_save_holds_the_files_lock_from_the_disk_check_to_the_write() {
    let dir = Path::new("/memory");
    let files = Arc::new(Recording::default());
    let options = OpenOptions::new(Location::Dir(PathBuf::from(dir))).probe(empty_probe()).files(files.clone());
    let (mut store, _) = SettingsStore::<Prefs>::open_with(options);
    files.take();

    // The first save: no file yet, so no backup.
    store.update(|p| p.general.language = "fr".into());
    store.flush().unwrap();
    assert_eq!(files.take(), [Call::Lock, Call::Read, Call::Write, Call::Unlock]);

    // A save over an existing file keeps its backup inside the lock too.
    store.update(|p| p.general.language = "de".into());
    store.flush().unwrap();
    assert_eq!(files.take(), [Call::Lock, Call::Read, Call::Backup, Call::Write, Call::Unlock]);

    // A save that fails partway releases the lock.
    files.inner.fail_writes(true);
    store.update(|p| p.general.language = "nl".into());
    assert!(store.flush().is_err());
    let calls = files.take();
    assert_eq!(calls.first(), Some(&Call::Lock), "{calls:?}");
    assert_eq!(calls.last(), Some(&Call::Unlock), "{calls:?}");
    assert!(!calls.contains(&Call::Write), "{calls:?}");
    files.inner.fail_writes(false);

    // A store with no file takes no lock.
    let options = OpenOptions::new(Location::Memory).probe(empty_probe()).files(files.clone());
    let (mut memory, _) = SettingsStore::<Prefs>::open_with(options);
    memory.update(|p| p.general.language = "fr".into());
    memory.flush().unwrap();
    assert!(!files.take().contains(&Call::Lock));

    // Nor does a read-only one: this file comes from a newer build.
    let newer = Path::new("/newer");
    files.inner.write(&config_path(newer), "schema_version = 99\n").unwrap();
    let options = OpenOptions::new(Location::Dir(PathBuf::from(newer))).probe(empty_probe()).files(files.clone());
    let (mut read_only, _) = SettingsStore::<Prefs>::open_with(options);
    assert!(read_only.is_read_only());
    files.take();
    read_only.update(|p| p.general.language = "fr".into());
    assert!(read_only.flush().is_err());
    assert!(!files.take().contains(&Call::Lock));
}

#[test]
fn text_over_the_limit_from_other_files_opens_read_only() {
    let dir = Path::new("/memory");
    let files = Arc::new(MemoryFiles::default());
    let oversized = format!("schema_version = 2\n# {}\n", "x".repeat(craft_settings::store::MAX_CONFIG_BYTES as usize));
    files.write(&config_path(dir), &oversized).unwrap();
    let options = OpenOptions::new(Location::Dir(PathBuf::from(dir))).probe(empty_probe()).files(files.clone());
    let (mut store, report) = SettingsStore::<Prefs>::open_with(options);
    assert!(
        matches!(&report.read_only, Some(craft_settings::ReadOnlyReason::Unreadable(e)) if e.kind() == io::ErrorKind::FileTooLarge),
        "{report:?}"
    );
    store.update(|p| p.general.language = "fr".into());
    assert!(store.flush().is_err());
    assert_eq!(files.read(&config_path(dir)).unwrap().as_deref(), Some(oversized.as_str()), "the text is untouched");
}
