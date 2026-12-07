//! The theme list and the library's open flow, over an inline watch that reads the folder when it opens and again on
//! `Op::Rescan`.

use craft_theme::{ThemeId, builtins};
use craft_theme_editor::{Held, SessionKey, Sessions, ThemeLibrary, ThemeList};
use craft_theme_store::{Op, Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::contract::Tracked;
use craft_ui::testing::trial;
use std::path::Path;

fn theme_json(id: &str) -> String {
    format!(
        r##"{{"schema":"craft-design-theme","schema_version":1,"id":"{id}","name":"{id}","variants":"dark",
        "seeds":{{"accent":"#4b8bf5","neutral":"#26262a","status":{{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}}}}"##
    )
}

fn store(dir: &Path) -> Store {
    Store::open(&SuiteDir::at(dir), StoreOptions::new("test 1.0"))
}

fn id(text: &str) -> ThemeId {
    ThemeId::parse_user(text).unwrap()
}

/// What a window keeps for the library, with the client it owns.
struct Host {
    suite: SuiteClient,
    library: ThemeLibrary,
    list: Tracked<ThemeList>,
    sessions: Sessions,
    wanted: Option<ThemeId>,
    shown: SessionKey,
}

impl Host {
    fn over(dir: &Path, wanted: Option<&str>) -> Host {
        Host {
            suite: SuiteClient::new(SuiteWatch::inline(store(dir), || {})),
            library: ThemeLibrary::new(),
            list: Tracked::default(),
            sessions: Sessions::default(),
            wanted: wanted.map(id),
            shown: SessionKey::from(ThemeId::suite_default()),
        }
    }

    /// One pass, applying what the library returns the way a window applies it to its root.
    fn sync(&mut self) -> Option<String> {
        let held = Held::new(&mut self.list, &mut self.sessions, &mut self.wanted, &self.shown);
        let synced = self.library.sync(&mut self.suite, held);
        if let Some(show) = synced.show {
            self.shown = SessionKey::from(show.id());
        }
        synced.note
    }

    fn rescan(&self) {
        self.suite.watch().request(Op::Rescan);
    }
}

#[trial]
fn the_list_offers_the_built_ins_first_without_a_heading() {
    let tmp = tempfile::tempdir().unwrap();
    let mut host = Host::over(tmp.path(), None);
    host.sync();
    assert_eq!(host.list.select_entries(&host.sessions).len(), builtins().len());
    assert!(host.list.select_entries(&host.sessions).iter().all(|entry| !entry.is_heading()));
}

/// A theme another process imports shows in the list after the folder is read again; passes with no new snapshot
/// leave the list's revision alone.
#[trial]
fn a_theme_imported_later_is_listed_after_a_rescan() {
    let tmp = tempfile::tempdir().unwrap();
    let mut host = Host::over(tmp.path(), None);
    host.sync();
    let before = host.list.revision();
    host.sync();
    assert_eq!(host.list.revision(), before, "no snapshot, no rebuild");

    store(tmp.path()).import(theme_json("mine").as_bytes(), false).unwrap();
    host.rescan();
    host.sync();
    assert!(host.list.get(&id("mine")).is_some());
    assert_ne!(host.list.revision(), before);
}

/// The open library theme whose file is deleted gives way to the default, with a note.
#[trial]
fn a_deleted_open_theme_falls_back_to_the_default() {
    let tmp = tempfile::tempdir().unwrap();
    let mut owner = store(tmp.path());
    owner.import(theme_json("mine").as_bytes(), false).unwrap();
    let mut host = Host::over(tmp.path(), Some("mine"));
    host.sync();
    host.sync();
    assert_eq!(host.shown, SessionKey::from(id("mine")));
    assert!(host.sessions.get(&id("mine")).is_some_and(|session| !session.is_read_only()));

    owner.delete(&id("mine")).unwrap();
    host.rescan();
    assert!(host.sync().is_some());
    assert_eq!(host.shown, SessionKey::from(ThemeId::suite_default()));
}

/// A clean editable session that is not shown follows its file's changes when it is opened again.
#[trial]
fn reopening_a_clean_session_takes_the_files_newer_version() {
    let tmp = tempfile::tempdir().unwrap();
    let mut owner = store(tmp.path());
    owner.import(theme_json("alpha").as_bytes(), false).unwrap();
    owner.import(theme_json("beta").as_bytes(), false).unwrap();
    let mut host = Host::over(tmp.path(), Some("alpha"));
    host.sync();
    host.sync();
    let before = host.sessions.get(&id("alpha")).and_then(|session| session.stamp()).expect("A is editable");

    // B is shown, so A's file is not followed.
    let shown = host.library.open(&host.suite, &id("beta"), &host.list, &mut host.sessions).expect("B is listed");
    host.shown = SessionKey::from(shown.id());
    owner.delete(&id("alpha")).unwrap();
    owner.import(theme_json("alpha").replace(r#""name":"alpha""#, r#""name":"alpha, renamed""#).as_bytes(), false).unwrap();
    host.rescan();
    host.sync();
    host.sync();
    assert_eq!(host.sessions.get(&id("alpha")).and_then(|session| session.stamp()), Some(before));

    host.library.open(&host.suite, &id("alpha"), &host.list, &mut host.sessions).expect("A is listed");
    host.sync();
    host.sync();
    let after = host.sessions.get(&id("alpha")).and_then(|session| session.stamp()).expect("A is editable");
    assert_ne!(after, before, "the session took the newer file");
}

/// A theme's base is the listed theme its `based_on` names, built-in or library; a base the list lacks or the theme
/// itself is none.
#[trial]
fn the_base_resolves_to_the_listed_theme() {
    let tmp = tempfile::tempdir().unwrap();
    let mut owner = store(tmp.path());
    let based_on = |id: &str, base: &str| theme_json(id).replacen('{', &format!(r#"{{"based_on":{{"id":"{base}","version":1}},"#), 1);
    owner.import(theme_json("mine").as_bytes(), false).unwrap();
    owner.import(based_on("copy", "mine").as_bytes(), false).unwrap();
    owner.import(based_on("builtin-copy", ThemeId::suite_default().as_str()).as_bytes(), false).unwrap();
    owner.import(based_on("orphan", "gone").as_bytes(), false).unwrap();
    owner.import(based_on("itself", "itself").as_bytes(), false).unwrap();
    let mut host = Host::over(tmp.path(), None);
    host.sync();
    let base = |theme: &str| {
        let listed = host.list.get(&id(theme)).unwrap_or_else(|| panic!("`{theme}` is listed"));
        host.list.base(&listed.theme).map(|base| base.id.clone())
    };
    assert_eq!(base("copy"), Some(id("mine")), "a library base");
    assert_eq!(base("builtin-copy"), Some(ThemeId::suite_default()), "a built-in base");
    assert_eq!(base("mine"), None, "no base");
    assert_eq!(base("orphan"), None, "a base the list lacks");
    assert_eq!(base("itself"), None, "the theme itself");
}
