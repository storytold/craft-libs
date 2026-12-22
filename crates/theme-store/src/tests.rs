#![cfg(not(target_arch = "wasm32"))]

use craft_ui::testing::trial;
use std::{fs, path::Path, time::Duration};

use craft_theme::{AppIconSetId, ComponentSet, ContrastChoice, IconPackId, ModeChoice, MotionChoice, Selection, Size, TextSize, ThemeId, ThemePair};

use crate::{
    Accepted, FileId, FileStamp, Op, Problem, Scope, SelectionChange, SelectionError, ShownSets, Store, StoreError, StoreOptions, SuiteClient,
    SuiteDir, SuiteWatch,
    testing::{FailAt, FailingFs, SAMPLE_THEME_JSON},
};

fn options() -> StoreOptions {
    StoreOptions::new("test 1.0").lock_timeout(Duration::from_millis(100))
}

fn open(dir: &Path) -> Store {
    Store::open(&SuiteDir::at(dir), options())
}

fn id(s: &str) -> ThemeId {
    ThemeId::parse(s).unwrap()
}

/// `theme` in both slots, with the defaults for every field but the mode.
fn sel(theme: &str, mode: ModeChoice) -> Selection {
    Selection {
        theme: ThemePair::same(id(theme)),
        mode,
        contrast: ContrastChoice::System,
        motion: MotionChoice::System,
        size: Size::Compact,
        text_size: TextSize::Small,
        set: ComponentSet::Creative,
    }
}

fn whole(theme: &str, mode: ModeChoice) -> SelectionChange {
    SelectionChange::whole(sel(theme, mode))
}

fn theme(s: &str) -> SelectionChange {
    SelectionChange::themes(ThemePair::same(id(s)))
}

/// A dark-only theme file with `extra` members after the id.
fn theme_json(id: &str, extra: &str) -> String {
    format!(
        r##"{{"schema":"craft-design-theme","schema_version":1,"id":"{id}","name":"{id}"{extra},"variants":"dark",
        "seeds":{{"accent":"#4b8bf5","neutral":"#26262a","status":{{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}}}}"##
    )
}

#[trial]
fn a_newer_selection_is_never_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("selection.json");
    let last = Accepted::from_selection(sel("craft.graphite", ModeChoice::Light));
    let mut store = Store::open(&SuiteDir::at(tmp.path()), options().last_accepted(last.clone()));
    let future = r#"{"schema_version":3,"suite":{"theme":"craft.graphite","mode":"sepia"}}"#;
    fs::write(&path, future).unwrap();
    assert!(matches!(store.load_selection(), Err(Problem::Selection(SelectionError::TooNew { schema_version: 3 }))));
    assert!(store.is_read_only());
    assert_eq!(store.accepted(), &last);
    let refused = store.update(&last, Scope::Suite, whole("craft.graphite", ModeChoice::Dark));
    assert!(matches!(refused, Err(StoreError::Selection(SelectionError::TooNew { .. }))));
    assert!(store.import(SAMPLE_THEME_JSON.as_bytes(), false).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), future);
    assert!(!tmp.path().join("library").exists());
}

#[trial]
fn a_damaged_selection_keeps_the_last_state_and_moves_aside_only_when_written() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("selection.json");
    let mut store = open(tmp.path());
    store.import(theme_json("one", "").as_bytes(), false).unwrap();
    let base = store.accepted().clone();
    let base = store.update(&base, Scope::Suite, whole("one", ModeChoice::Light)).unwrap();
    // Still JSON, so its counters are salvaged.
    let damaged = r#"{"schema_version":2,"revision":40,"library_revision":7,"suite":{"theme":5}}"#;
    fs::write(&path, damaged).unwrap();
    assert!(matches!(store.load_selection(), Err(Problem::Selection(SelectionError::Corrupt(_)))));
    assert_eq!(store.accepted(), &base);

    // Paths that write nothing leave it where it is: a change that matches, InUse, IdExists, a
    // failed write.
    store.update(&base, Scope::Suite, SelectionChange::mode(ModeChoice::Light)).unwrap();
    assert!(matches!(store.delete(&id("one")), Err(StoreError::InUse(_))));
    assert!(matches!(store.import(theme_json("one", r#","icon_pack":"rounded""#).as_bytes(), false), Err(StoreError::IdExists(_))));
    // Moved aside, then the write fails creating its temporary file: put back.
    let mut failing = Store::open(&SuiteDir::at(tmp.path()), options().file_system(Box::new(FailingFs(FailAt::Create))));
    assert!(failing.update(&base, Scope::Suite, SelectionChange::mode(ModeChoice::Dark)).is_err());
    assert!(failing.take_moved_aside().is_empty());
    assert_eq!(fs::read_to_string(&path).unwrap(), damaged);
    assert!(store.take_moved_aside().is_empty());

    let next = store.update(&base, Scope::Suite, SelectionChange::mode(ModeChoice::Dark)).unwrap();
    assert_eq!((next.revision, next.library_revision), (41, 7));
    assert_eq!(next.suite, sel("one", ModeChoice::Dark).into());
    let moved = store.take_moved_aside();
    assert_eq!(moved.len(), 1);
    assert_eq!(fs::read_to_string(&moved[0]).unwrap(), damaged);
    assert!(moved[0].file_name().unwrap().to_str().unwrap().starts_with("selection.broken-"));
}

#[trial]
fn ids_users_cant_create_never_reach_the_file_system() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    fs::create_dir_all(&library).unwrap();
    // On Windows this name opens the console device; elsewhere it is a plain file to ignore.
    fs::write(library.join("con.json"), theme_json("con", "")).unwrap();
    let mut store = open(tmp.path());
    let con = id("con");
    assert!(matches!(store.load_theme(&con), Err(StoreError::NotFound(_))));
    assert_eq!(store.theme_stamp(&con).unwrap(), None);
    assert!(matches!(store.export(&con), Err(StoreError::NotFound(_))));
    assert!(matches!(store.delete(&con), Err(StoreError::NotFound(_))));
    assert!(store.theme(&con).is_none());
    let listed = store.library_files().unwrap()[0].stamp;
    assert!(matches!(store.save_theme(&con, theme_json("con", "").as_bytes(), listed), Err(StoreError::NotFound(_))));
    let graphite = id("craft.graphite");
    assert!(matches!(store.save_theme(&graphite, theme_json("con", "").as_bytes(), listed), Err(StoreError::BuiltIn(_))));
    // A library theme that doesn't exist is never written as the suite's, in either slot.
    assert!(matches!(store.update(&Accepted::default(), Scope::Suite, theme("con")), Err(StoreError::NotFound(_))));
    assert!(matches!(store.update(&Accepted::default(), Scope::Suite, SelectionChange::theme_dark(id("gone"))), Err(StoreError::NotFound(_))));
    assert!(library.join("con.json").exists());
    assert!(!tmp.path().join("selection.json").exists());
}

#[trial]
fn a_save_replaces_the_library_file_and_moves_the_library_revision() {
    let tmp = tempfile::tempdir().unwrap();
    for dir in [SuiteDir::at(tmp.path()), SuiteDir::memory()] {
        let mut store = Store::open(&dir, options());
        let imported = store.import(theme_json("one", "").as_bytes(), false).unwrap().accepted;
        let loaded = store.theme_stamp(&id("one")).unwrap().unwrap();
        let second = theme_json("one", r#","version":2"#);
        let saved = store.save_theme(&id("one"), second.as_bytes(), loaded).unwrap();
        assert_eq!(&*store.load_theme(&id("one")).unwrap().bytes, second.as_bytes());
        assert_eq!(store.theme_stamp(&id("one")).unwrap(), Some(saved.stamp));
        assert_ne!(saved.stamp, loaded);
        let moved = (saved.accepted.revision, saved.accepted.library_revision);
        assert_eq!(moved, (imported.revision + 1, imported.library_revision + 1));
        // The next save goes from the stamp the last one returned.
        store.save_theme(&id("one"), theme_json("one", r#","version":3"#).as_bytes(), saved.stamp).unwrap();
        assert_eq!(store.load_theme(&id("one")).unwrap().theme.version, 3);
    }
}

#[trial]
fn a_save_over_a_changed_file_is_refused_and_leaves_it() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("library").join("one.json");
    let mut mine = open(tmp.path());
    let mut other = open(tmp.path());
    mine.import(theme_json("one", "").as_bytes(), false).unwrap();
    let loaded = mine.theme_stamp(&id("one")).unwrap().unwrap();
    let save = |store: &mut Store, stamp: FileStamp, version: u32| {
        store.save_theme(&id("one"), theme_json("one", &format!(r#","version":{version}"#)).as_bytes(), stamp)
    };
    assert!(matches!(mine.save_theme(&id("one"), theme_json("two", "").as_bytes(), loaded), Err(StoreError::FileName { .. })));

    // Another app saved over it.
    other.save_theme(&id("one"), theme_json("one", r#","version":2"#).as_bytes(), loaded).unwrap();
    let theirs = fs::read_to_string(&path).unwrap();
    mine.load_selection().unwrap();
    let before = mine.accepted().clone();
    assert!(matches!(save(&mut mine, loaded, 3), Err(StoreError::Changed(_))));
    assert_eq!(fs::read_to_string(&path).unwrap(), theirs);
    mine.load_selection().unwrap();
    assert_eq!(mine.accepted(), &before);

    // Edited by hand (another length, so the stamp moves however coarse the clock).
    let now = mine.theme_stamp(&id("one")).unwrap().unwrap();
    let hand = theme_json("one", r#","version":40"#);
    fs::write(&path, &hand).unwrap();
    assert!(matches!(save(&mut mine, now, 5), Err(StoreError::Changed(_))));
    assert_eq!(fs::read_to_string(&path).unwrap(), hand);

    // Deleted.
    let now = mine.theme_stamp(&id("one")).unwrap().unwrap();
    mine.delete(&id("one")).unwrap();
    assert!(matches!(save(&mut mine, now, 6), Err(StoreError::NotFound(_))));
    assert!(!path.exists());
}

fn pack_id(s: &str) -> IconPackId {
    IconPackId::parse(s).unwrap()
}

/// An icon pack file with one drawing, at `version`.
fn pack_json(id: &str, version: u32) -> String {
    format!(r#"{{"schema":"craft-icon-pack","schema_version":1,"id":"{id}","version":{version},"icons":{{"close":"<svg/>"}}}}"#)
}

#[trial]
fn imported_packs_are_listed_and_a_copy_gets_a_free_id() {
    let tmp = tempfile::tempdir().unwrap();
    for dir in [SuiteDir::at(tmp.path()), SuiteDir::memory()] {
        let mut store = Store::open(&dir, options());
        let first = store.import_icon_pack(pack_json("rounded", 1).as_bytes(), false).unwrap();
        assert!(first.accepted.library_revision > 0);
        assert!(matches!(store.import_icon_pack(pack_json("rounded", 1).as_bytes(), false), Err(StoreError::IdExists(_))));
        let copy = store.import_icon_pack(pack_json("rounded", 1).as_bytes(), true).unwrap();
        assert_eq!(copy.record.pack.id, pack_id("rounded-2"));
        let listed: Vec<_> = store.icon_packs().entries.into_iter().map(|e| (e.id, e.icons)).collect();
        assert_eq!(listed, [(pack_id("rounded"), 1), (pack_id("rounded-2"), 1)]);
        // Packs and themes keep separate folders.
        assert!(store.library().entries.is_empty());
    }
    assert!(tmp.path().join("icons").join("rounded-2.json").exists());
}

#[trial]
fn a_pack_a_suite_theme_names_is_not_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = open(tmp.path());
    store.import_icon_pack(pack_json("rounded", 1).as_bytes(), false).unwrap();
    store.import(theme_json("one", r#","icon_pack":"rounded""#).as_bytes(), false).unwrap();
    let base = store.accepted().clone();
    let base = store.update(&base, Scope::Suite, SelectionChange::theme_dark(id("one"))).unwrap();
    assert!(matches!(store.delete_icon_pack(&pack_id("rounded")), Err(StoreError::InUse(_))));
    assert!(tmp.path().join("icons").join("rounded.json").exists());
    assert!(matches!(store.delete_icon_pack(&pack_id("craft.lucide")), Err(StoreError::BuiltIn(_))));

    store.update(&base, Scope::Suite, SelectionChange::theme_dark(id("craft.graphite"))).unwrap();
    store.delete_icon_pack(&pack_id("rounded")).unwrap();
    assert!(!tmp.path().join("icons").join("rounded.json").exists());
    assert!(matches!(store.export_icon_pack(&pack_id("rounded")), Err(StoreError::NotFound(_))));
}

#[trial]
fn a_theme_naming_a_missing_pack_imports_with_a_note() {
    let mut store = Store::open(&SuiteDir::memory(), options());
    let imported = store.import(theme_json("one", r#","icon_pack":"rounded""#).as_bytes(), false).unwrap();
    assert_eq!(imported.missing_pack, Some(pack_id("rounded")));
    store.import_icon_pack(pack_json("rounded", 1).as_bytes(), false).unwrap();
    let again = store.import(theme_json("two", r#","icon_pack":"rounded""#).as_bytes(), false).unwrap();
    assert_eq!(again.missing_pack, None);
    let builtin = store.import(theme_json("three", r#","icon_pack":"craft.tabler""#).as_bytes(), false).unwrap();
    assert_eq!(builtin.missing_pack, None);
}

#[trial]
fn a_pack_save_over_a_changed_file_is_refused_and_leaves_it() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("icons").join("rounded.json");
    let mut mine = open(tmp.path());
    let mut other = open(tmp.path());
    mine.import_icon_pack(pack_json("rounded", 1).as_bytes(), false).unwrap();
    let loaded = mine.pack_stamp(&pack_id("rounded")).unwrap().unwrap();
    let saved = other.save_icon_pack(&pack_id("rounded"), pack_json("rounded", 2).as_bytes(), loaded).unwrap();
    assert_eq!(saved.record.pack.version, 2);
    let theirs = fs::read_to_string(&path).unwrap();
    assert!(matches!(mine.save_icon_pack(&pack_id("rounded"), pack_json("rounded", 3).as_bytes(), loaded), Err(StoreError::Changed(_))));
    assert_eq!(fs::read_to_string(&path).unwrap(), theirs);
    // From the stamp the other save returned, the save lands.
    mine.save_icon_pack(&pack_id("rounded"), pack_json("rounded", 3).as_bytes(), saved.stamp).unwrap();
    assert_eq!(mine.load_icon_pack(&pack_id("rounded")).unwrap().pack.version, 3);
}

#[trial]
fn the_watch_follows_the_packs_the_suite_theme_names() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = open(tmp.path());
    store.import_icon_pack(pack_json("rounded", 1).as_bytes(), false).unwrap();
    store.import(theme_json("one", r#","icon_pack":"rounded""#).as_bytes(), false).unwrap();
    let base = store.accepted().clone();
    store.update(&base, Scope::Suite, SelectionChange::theme_dark(id("one"))).unwrap();

    let watch = SuiteWatch::inline(open(tmp.path()), || {});
    let versions = |watch: &SuiteWatch| watch.snapshot().active_packs.iter().map(|r| (r.pack.id.clone(), r.pack.version)).collect::<Vec<_>>();
    assert_eq!(versions(&watch), [(pack_id("rounded"), 1)]);
    assert_eq!(watch.snapshot().packs.len(), 1);

    // Replaced by another app; the stamp check picks it up without a library change.
    let stamp = store.pack_stamp(&pack_id("rounded")).unwrap().unwrap();
    store.save_icon_pack(&pack_id("rounded"), pack_json("rounded", 2).as_bytes(), stamp).unwrap();
    watch.poll_once(false);
    assert_eq!(versions(&watch), [(pack_id("rounded"), 2)]);

    // Removed by hand: gone, so the theme draws the default icons.
    fs::remove_file(tmp.path().join("icons").join("rounded.json")).unwrap();
    watch.poll_once(false);
    assert!(versions(&watch).is_empty());
    watch.request(Op::Rescan);
    assert!(watch.snapshot().packs.is_empty());
}

/// A pack the app shows besides its themes' own (an open draft's) is followed as the active ones are, until it is no
/// longer named.
#[trial]
fn shown_sets_are_followed_until_they_are_no_longer_named() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = open(tmp.path());
    store.import_icon_pack(pack_json("rounded", 1).as_bytes(), false).unwrap();
    let mut client = SuiteClient::new(SuiteWatch::inline(open(tmp.path()), || {}));
    let versions = |client: &SuiteClient| client.snapshot().active_packs.iter().map(|r| (r.pack.id.clone(), r.pack.version)).collect::<Vec<_>>();
    client.sync();
    assert!(versions(&client).is_empty(), "no theme names the pack");

    let craft = IconPackId::parse("craft.tabler").unwrap();
    client.set_shown(ShownSets::new([&pack_id("rounded"), &craft], []));
    assert!(client.sync());
    assert_eq!(versions(&client), [(pack_id("rounded"), 1)], "the shown pack is loaded; a built-in one is no file");
    let generation = client.watch().generation();
    client.set_shown(ShownSets::new([&pack_id("rounded")], []));
    assert!(!client.sync() && client.watch().generation() == generation, "the same ids change nothing");

    let stamp = store.pack_stamp(&pack_id("rounded")).unwrap().unwrap();
    store.save_icon_pack(&pack_id("rounded"), pack_json("rounded", 2).as_bytes(), stamp).unwrap();
    client.watch().poll_once(false);
    client.sync();
    assert_eq!(versions(&client), [(pack_id("rounded"), 2)], "a file replaced on disk is read again");

    store.import_app_icons(set_json("aurora", 1).as_bytes(), false).unwrap();
    client.set_shown(ShownSets::new([&pack_id("rounded")], [&set_id("aurora")]));
    client.sync();
    let sets = |client: &SuiteClient| client.snapshot().active_app_icons.iter().map(|r| r.set.id.clone()).collect::<Vec<_>>();
    assert_eq!(sets(&client), [set_id("aurora")], "a shown app-icon set is loaded");

    client.set_shown(ShownSets::default());
    client.sync();
    assert!(versions(&client).is_empty() && sets(&client).is_empty(), "sets no longer shown are dropped");
}

fn set_id(s: &str) -> AppIconSetId {
    AppIconSetId::parse(s).unwrap()
}

/// An app-icon set file with one app, at `version`.
fn set_json(id: &str, version: u32) -> String {
    format!(
        r#"{{"schema":"craft-app-icons","schema_version":1,"id":"{id}","version":{version},"apps":{{"photocraft":{{"master":{{"svg":"<svg/>"}}}}}}}}"#
    )
}

/// App-icon sets go through the same library operations as packs, in their own folder.
#[trial]
fn app_icon_sets_are_library_files_of_their_own() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = open(tmp.path());
    store.import_app_icons(set_json("aurora", 1).as_bytes(), false).unwrap();
    assert!(matches!(store.import_app_icons(set_json("aurora", 1).as_bytes(), false), Err(StoreError::IdExists(_))));
    assert_eq!(store.import_app_icons(set_json("aurora", 1).as_bytes(), true).unwrap().record.set.id, set_id("aurora-2"));
    let listed: Vec<_> = store.app_icon_sets().entries.into_iter().map(|e| (e.id, e.apps)).collect();
    assert_eq!(listed, [(set_id("aurora"), 1), (set_id("aurora-2"), 1)]);
    assert!(tmp.path().join("app-icons").join("aurora.json").exists());
    assert!(store.icon_packs().entries.is_empty());

    let missing = store.import(theme_json("lost", r#","app_icons":"nowhere""#).as_bytes(), false).unwrap();
    assert_eq!(missing.missing_app_icons, Some(set_id("nowhere")));
    store.import(theme_json("one", r#","app_icons":"aurora""#).as_bytes(), false).unwrap();
    let base = store.accepted().clone();
    store.update(&base, Scope::Suite, SelectionChange::theme_dark(id("one"))).unwrap();
    assert!(matches!(store.delete_app_icons(&set_id("aurora")), Err(StoreError::InUse(_))));
    store.delete_app_icons(&set_id("aurora-2")).unwrap();

    let stamp = store.app_icons_stamp(&set_id("aurora")).unwrap().unwrap();
    let mut other = open(tmp.path());
    let saved = other.save_app_icons(&set_id("aurora"), set_json("aurora", 2).as_bytes(), stamp).unwrap();
    assert!(matches!(store.save_app_icons(&set_id("aurora"), set_json("aurora", 3).as_bytes(), stamp), Err(StoreError::Changed(_))));
    assert_eq!(store.load_app_icons(&set_id("aurora")).unwrap().set.version, 2);

    let watch = SuiteWatch::inline(open(tmp.path()), || {});
    let versions = |watch: &SuiteWatch| watch.snapshot().active_app_icons.iter().map(|r| (r.set.id.clone(), r.set.version)).collect::<Vec<_>>();
    assert_eq!(versions(&watch), [(set_id("aurora"), 2)]);
    store.save_app_icons(&set_id("aurora"), set_json("aurora", 3).as_bytes(), saved.stamp).unwrap();
    watch.poll_once(false);
    assert_eq!(versions(&watch), [(set_id("aurora"), 3)]);
    fs::remove_file(tmp.path().join("app-icons").join("aurora.json")).unwrap();
    watch.poll_once(false);
    assert!(versions(&watch).is_empty());
}

/// A theme file from outside the library with `embedded` holding `pack` and `set` (file JSON), naming them.
fn shared_theme_json(id: &str, pack: &str, set: &str) -> String {
    let pack_id = serde_json::from_str::<serde_json::Value>(pack).unwrap()["id"].as_str().unwrap().to_owned();
    let set_id = serde_json::from_str::<serde_json::Value>(set).unwrap()["id"].as_str().unwrap().to_owned();
    theme_json(id, &format!(r#","icon_pack":"{pack_id}","app_icons":"{set_id}","x_kept":[1, 2],"embedded":{{"icon_pack":{pack},"app_icons":{set}}}"#))
}

/// A shared theme file whose `embedded` holds no set (an empty object, or null) imports as a plain theme, stored
/// without the key and otherwise byte for byte.
#[trial]
fn a_shared_theme_with_nothing_embedded_imports() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = open(tmp.path());
    for (stem, embedded) in [("empty", "{}"), ("null", "null")] {
        let file = theme_json(stem, &format!(r#","x_kept":[1, 2],"embedded":{embedded}"#));
        let imported = store.import(file.as_bytes(), false).unwrap_or_else(|error| panic!("{stem}: {error}"));
        assert!(imported.installed.is_empty());
        let stored = fs::read_to_string(tmp.path().join("library").join(format!("{stem}.json"))).unwrap();
        assert!(!stored.contains("embedded") && stored.contains(r#""x_kept":[1, 2]"#), "{stored}");
    }
}

/// Adding a theme file that carries its sets installs them, reuses sets the library already holds with the same
/// content, copies a set whose id is taken by other content, and stores the theme naming what it got, without
/// `embedded`.
#[trial]
fn adding_a_shared_theme_installs_its_sets() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = open(tmp.path());
    let file = shared_theme_json("shared", &pack_json("rounded", 1), &set_json("aurora", 1));

    let first = store.import(file.as_bytes(), false).unwrap();
    assert_eq!(first.installed, [FileId::from(pack_id("rounded")), FileId::from(set_id("aurora"))]);
    assert_eq!((first.missing_pack.as_ref(), first.missing_app_icons.as_ref()), (None, None));
    let stored = fs::read_to_string(tmp.path().join("library").join("shared.json")).unwrap();
    assert!(!stored.contains("embedded") && stored.contains(r#""x_kept":[1, 2]"#), "{stored}");
    assert_eq!(store.load_theme(&id("shared")).unwrap().theme.icon_pack, Some(pack_id("rounded")));

    // Again, as a copy of the theme: the same sets are used, none is copied.
    let again = store.import(file.as_bytes(), true).unwrap();
    assert_eq!((again.record.theme.id.as_str(), again.installed.len()), ("shared-2", 0));
    assert_eq!(store.icon_packs().entries.len(), 1);

    // Other content under the pack's id: the pack is added as a copy and the theme names it.
    let other = shared_theme_json("other", &pack_json("rounded", 2), &set_json("aurora", 1));
    let copied = store.import(other.as_bytes(), false).unwrap();
    assert_eq!(copied.installed, [FileId::from(pack_id("rounded-2"))]);
    assert_eq!(copied.record.theme.icon_pack, Some(pack_id("rounded-2")));
    assert_eq!(copied.record.theme.app_icons, Some(set_id("aurora")));
    assert_eq!(store.load_icon_pack(&pack_id("rounded-2")).unwrap().pack.version, 2);
    // The same file again finds its copy.
    let mut store = open(tmp.path());
    let reused = store.import(other.as_bytes(), true).unwrap();
    assert_eq!((reused.record.theme.icon_pack, reused.installed.len()), (Some(pack_id("rounded-2")), 0));

    // A theme id that is taken fails the whole import: no set is left behind.
    let fresh = shared_theme_json("shared", &pack_json("fresh", 1), &set_json("aurora", 1));
    assert!(matches!(store.import(fresh.as_bytes(), false), Err(StoreError::IdExists(_))));
    assert!(!tmp.path().join("icons").join("fresh.json").exists());
}

/// Two apps on one suite folder: one app's own choice reaches neither the other app nor the suite, and a field of it
/// conflicts only with another write of the same app's same field.
#[trial]
fn an_app_write_leaves_the_suite_and_the_other_apps() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut a, mut b) = (open(tmp.path()), open(tmp.path()));
    let (photocraft, wordcraft) = (Scope::App(app("photocraft")), Scope::App(app("wordcraft")));
    let base = a.accepted().clone();
    let suite = a.update(&base, Scope::Suite, theme("craft.graphite")).unwrap();
    let mine =
        a.update(&suite, photocraft.clone(), SelectionChange::theme_dark(id("craft.studio")).then(SelectionChange::mode(ModeChoice::Dark))).unwrap();
    assert_eq!(mine.suite, suite.suite, "the suite is unchanged");
    assert_eq!(mine.choice(&wordcraft), suite.suite, "the other app still follows the suite");
    assert_eq!(mine.choice(&photocraft).theme_light, Some(id("craft.graphite")), "a field the app leaves unset follows the suite");
    // B wrote nothing since `suite`: its change of the same field of another app merges; of the same app conflicts.
    b.load_selection().unwrap();
    let theirs = b.update(&suite, wordcraft.clone(), SelectionChange::mode(ModeChoice::Light)).unwrap();
    assert_eq!(theirs.choice(&photocraft).mode, Some(ModeChoice::Dark));
    let refused = b.update(&suite, photocraft, SelectionChange::mode(ModeChoice::Light));
    assert!(matches!(refused, Err(StoreError::Conflict { scope, .. }) if scope == Scope::App(app("photocraft"))));
}

/// Using a library theme anywhere shows it in the apps; a theme in use can't be hidden or deleted; deleting a shown
/// theme drops it from the list.
#[trial]
fn use_shows_a_theme_and_a_theme_in_use_cant_be_hidden_or_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = open(tmp.path());
    store.import(theme_json("one", "").as_bytes(), false).unwrap();
    store.import(theme_json("two", "").as_bytes(), false).unwrap();
    assert!(store.accepted().shown.is_empty(), "new library themes start hidden");
    let base = store.accepted().clone();
    let used = store.update(&base, Scope::App(app("photocraft")), SelectionChange::theme_dark(id("one"))).unwrap();
    assert!(used.shown.contains(&id("one")));
    assert!(matches!(store.show_in_apps(&id("one"), false), Err(StoreError::InUse(_))));
    assert!(matches!(store.delete(&id("one")), Err(StoreError::InUse(_))), "an app's own choice keeps its theme");
    assert!(matches!(store.show_in_apps(&id("craft.graphite"), false), Err(StoreError::BuiltIn(_))));
    assert!(store.show_in_apps(&id("two"), true).unwrap().shown.contains(&id("two")));
    let deleted = store.delete(&id("two")).unwrap();
    assert!(!deleted.shown.contains(&id("two")));
}

pub(super) fn app(s: &str) -> craft_theme::AppId {
    craft_theme::AppId::parse(s).unwrap()
}

/// Importing with `show_in_apps` shows the theme in the same library change; the same file again writes nothing; other
/// content under the id still fails.
#[trial]
fn importing_shows_the_theme_and_the_same_file_again_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = open(tmp.path());
    let file = theme_json("one", "");
    let first = store.import_with(file.as_bytes(), false, true).unwrap();
    assert!(!first.already && first.accepted.shown.contains(&id("one")));
    assert_eq!((first.accepted.revision, first.accepted.library_revision), (1, 1), "one write");

    let again = store.import_with(file.as_bytes(), false, true).unwrap();
    assert!(again.already);
    assert_eq!(again.accepted, first.accepted, "nothing written");

    // Hidden, then imported again to show it: only the shown list changes.
    store.show_in_apps(&id("one"), false).unwrap();
    let revision = store.accepted().revision;
    let shown = store.import_with(file.as_bytes(), false, true).unwrap();
    assert!(shown.already && shown.accepted.shown.contains(&id("one")));
    assert_eq!((shown.accepted.revision, shown.accepted.library_revision), (revision + 1, 1));

    let other = theme_json("one", r#","icon_pack":"rounded""#);
    assert!(matches!(store.import_with(other.as_bytes(), false, true), Err(StoreError::IdExists(_))));
    assert!(store.import(file.as_bytes(), true).unwrap().record.theme.id.as_str() == "one-2", "Keep Both still copies");
}

/// Favourites are suite-wide, written at schema 2 beside the keys an older build knows, read back from a file
/// without them, and dropped with the theme.
#[trial]
fn favorites_round_trip_at_schema_2_and_leave_with_the_theme() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("selection.json");
    let mut store = open(tmp.path());
    store.import(theme_json("one", "").as_bytes(), false).unwrap();
    assert!(matches!(store.favorite(&id("gone"), true), Err(StoreError::NotFound(_))));
    store.favorite(&id("one"), true).unwrap();
    let revision = store.favorite(&id("craft.graphite"), true).unwrap().revision;
    assert_eq!(store.favorite(&id("craft.graphite"), true).unwrap().revision, revision, "no change, no write");

    let text = fs::read_to_string(&path).unwrap();
    let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(raw["schema_version"], 2);
    assert_eq!(raw["favorites"], serde_json::json!(["craft.graphite", "one"]));

    let mut other = open(tmp.path());
    other.load_selection().unwrap();
    assert_eq!(other.accepted().favorites, store.accepted().favorites);

    // A file an older build wrote has no favourites key, and keeps its unknown keys through the next write.
    fs::write(&path, r#"{"schema_version":2,"revision":3,"x_other":[1],"suite":{"theme":{"dark":"craft.graphite"}}}"#).unwrap();
    let mut older = open(tmp.path());
    older.load_selection().unwrap();
    assert!(older.accepted().favorites.is_empty());
    older.favorite(&id("craft.pro"), true).unwrap();
    let raw: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!((raw["x_other"].clone(), raw["favorites"].clone()), (serde_json::json!([1]), serde_json::json!(["craft.pro"])));

    // Deleting a library theme drops it from the favourites.
    let mut store = open(tmp.path());
    store.import(theme_json("two", "").as_bytes(), false).unwrap();
    store.favorite(&id("two"), true).unwrap();
    assert!(!store.delete(&id("two")).unwrap().favorites.contains(&id("two")));
}
