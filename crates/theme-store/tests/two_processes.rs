//! Processes sharing the suite folder. Three write at once, two updating different fields of the suite
//! selection and one saving over a library theme: every write lands, neither update overwrites
//! the other's field, and another process reads the last save. One imports an icon pack that another lists. The
//! test binary runs itself as the children.
#![cfg(not(target_arch = "wasm32"))]

use craft_ui::testing::trial;
use std::{path::Path, process::Command};

use craft_theme::{ModeChoice, SuiteChoice, ThemeId, ThemePair};
use craft_theme_store::{Accepted, Op, Scope, SelectionChange, Store, StoreError, StoreOptions, SuiteDir, SuiteWatch};

const ROLE: &str = "CRAFT_THEME_STORE_TEST_ROLE";
const DIR: &str = "CRAFT_THEME_STORE_TEST_DIR";
const UPDATES: u64 = 200;
const THEMES: [&str; 2] = ["craft.graphite", "craft.studio"];
const MODES: [ModeChoice; 2] = [ModeChoice::Light, ModeChoice::Dark];
const SAVED: &str = "saved";

fn both(theme: &str) -> SelectionChange {
    SelectionChange::themes(ThemePair::same(ThemeId::parse(theme).unwrap()))
}

/// The library theme the save child writes, at `version`.
fn saved_file(version: u64) -> String {
    format!(
        r##"{{"schema":"craft-design-theme","schema_version":1,"id":"{SAVED}","name":"Saved","version":{version},"variants":"dark",
        "seeds":{{"accent":"#4b8bf5","neutral":"#26262a","status":{{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}}}}"##
    )
}

#[trial]
fn two_processes_keep_every_update() {
    if let (Ok(role), Ok(dir)) = (std::env::var(ROLE), std::env::var(DIR)) {
        child(&role, Path::new(&dir));
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    // Both children start from an existing selection, so neither takes the no-base path.
    let mut store = Store::open(&SuiteDir::at(tmp.path()), StoreOptions::new("parent"));
    store.update(&Accepted::default(), Scope::Suite, both("craft.artcraft").then(SelectionChange::mode(ModeChoice::System))).unwrap();
    store.import(saved_file(1).as_bytes(), false).unwrap();

    let exe = std::env::current_exe().unwrap();
    let children: Vec<_> = ["theme", "mode", "save"]
        .into_iter()
        .map(|role| {
            Command::new(&exe)
                .args(["--exact", "two_processes::two_processes_keep_every_update", "--test-threads=1", "--nocapture"])
                .env(ROLE, role)
                .env(DIR, tmp.path())
                .spawn()
                .unwrap()
        })
        .collect();
    // Released together, so their updates interleave.
    std::fs::write(tmp.path().join("go"), "").unwrap();
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }

    store.load_selection().unwrap();
    let last = (UPDATES - 1) as usize % 2;
    let accepted = store.accepted();
    assert_eq!((accepted.revision, accepted.library_revision), (2 + 3 * UPDATES, 1 + UPDATES));
    let theme = Some(ThemeId::parse(THEMES[last]).unwrap());
    assert_eq!(accepted.suite, SuiteChoice { theme_light: theme.clone(), theme_dark: theme, mode: Some(MODES[last]), ..SuiteChoice::default() });
    let saved = store.load_theme(&ThemeId::parse(SAVED).unwrap()).unwrap();
    assert_eq!(&*saved.bytes, saved_file(1 + UPDATES).as_bytes());
}

/// Each update changes one field relative to this child's own last write, which is stale for
/// the other child's field: the merge has to keep the disk value there. Each save goes from the
/// stamp of the child's own last save.
fn child(role: &str, dir: &Path) {
    let mut store = Store::open(&SuiteDir::at(dir), StoreOptions::new(format!("child {role}")));
    store.load_selection().unwrap();
    let saved = ThemeId::parse(SAVED).unwrap();
    let mut stamp = store.theme_stamp(&saved).unwrap().unwrap();
    while !dir.join("go").exists() {
        std::thread::yield_now();
    }
    for i in 0..UPDATES as usize {
        let base = store.accepted().clone();
        loop {
            let written = match role {
                "theme" => store.update(&base, Scope::Suite, both(THEMES[i % 2])).map(drop),
                "mode" => store.update(&base, Scope::Suite, SelectionChange::mode(MODES[i % 2])).map(drop),
                _ => store.save_theme(&saved, saved_file(i as u64 + 2).as_bytes(), stamp).map(|s| stamp = s.stamp),
            };
            match written {
                Ok(()) => break,
                Err(StoreError::Busy) => continue,
                Err(e) => panic!("{role} write {i}: {e}"),
            }
        }
    }
}

/// A pack another process imports is listed by this process's watch after a rescan.
#[trial]
fn a_pack_another_process_imports_is_listed() {
    const PACK: &str = r#"{"schema":"craft-icon-pack","schema_version":1,"id":"rounded","icons":{"close":"<svg/>"}}"#;
    if let (Ok(_), Ok(dir)) = (std::env::var(ROLE), std::env::var(DIR)) {
        Store::open(&SuiteDir::at(Path::new(&dir)), StoreOptions::new("child")).import_icon_pack(PACK.as_bytes(), false).unwrap();
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let watch = SuiteWatch::inline(Store::open(&SuiteDir::at(tmp.path()), StoreOptions::new("parent")), || {});
    assert!(watch.snapshot().packs.is_empty());
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "two_processes::a_pack_another_process_imports_is_listed", "--test-threads=1"])
        .env(ROLE, "import")
        .env(DIR, tmp.path())
        .status()
        .unwrap();
    assert!(status.success());
    watch.request(Op::Rescan);
    let listed: Vec<_> = watch.snapshot().packs.iter().map(|e| e.id.as_str().to_owned()).collect();
    assert_eq!(listed, ["rounded"]);
}
