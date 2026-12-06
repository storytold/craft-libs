//! The theme list and the library's open flow, over an inline watch that reads the folder when it opens and again on
//! `Op::Rescan`.

use craft_theme::{ThemeId, builtins};
use craft_theme_editor::{Held, RootTheme, Sessions, ThemeLibrary, ThemeList};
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
    shown: ThemeId,
}

impl Host {
    fn over(dir: &Path, wanted: Option<&str>) -> Host {
        Host {
            suite: SuiteClient::new(SuiteWatch::inline(store(dir), || {})),
            library: ThemeLibrary::new(),
            list: Tracked::default(),
            sessions: Sessions::default(),
            wanted: wanted.map(id),
            shown: ThemeId::suite_default(),
        }
    }

    /// One pass, applying what the library returns the way a window applies it to its root.
    fn sync(&mut self) -> Option<String> {
        let held = Held { list: &mut self.list, sessions: &mut self.sessions, wanted: &mut self.wanted, shown: &self.shown };
        let synced = self.library.sync(&mut self.suite, held);
        match synced.show {
            Some(RootTheme::Builtin(id)) => self.shown = id,
            Some(RootTheme::Library(def)) => self.shown = def.id.clone(),
            None => {}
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
    assert_eq!(host.list.select_entries().len(), builtins().len());
    assert!(host.list.select_entries().iter().all(|entry| !entry.is_heading()));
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
    assert_eq!(host.shown, id("mine"));
    assert!(host.sessions.get(&id("mine")).is_some_and(|session| !session.is_read_only()));

    owner.delete(&id("mine")).unwrap();
    host.rescan();
    assert!(host.sync().is_some());
    assert_eq!(host.shown, ThemeId::suite_default());
}
