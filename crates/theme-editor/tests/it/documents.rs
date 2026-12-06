//! The theme as a document: Save with the next version, Save As into the library, a save over a changed file, theme
//! files outside the library, Add to library, and Open of a file in the library folder. Over an inline watch of a temp
//! suite folder, with pickers answered from a queue.

use crate::fixtures::DiskFiles;
use craft_host::Picked;
use craft_theme::ThemeId;
use craft_theme::edit::{Edit, Meta};
use craft_theme::format;
use craft_theme_editor::{
    ConflictChoice, DocumentCx, DocumentDialog, DocumentsOutput, Held, NameAnswer, Place, SessionEdit, SessionKey, Sessions, ThemeCommands,
    ThemeDocuments, ThemeLibrary, ThemeList,
};
use craft_theme_store::{Op, Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::contract::Tracked;
use craft_ui::testing::trial;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn theme_json(id: &str, name: &str) -> String {
    format!(
        r##"{{"schema":"craft-design-theme","schema_version":1,"id":"{id}","name":"{name}","version":1,"variants":"dark",
        "seeds":{{"accent":"#4b8bf5","neutral":"#26262a","status":{{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}}}}"##
    )
}

fn store(dir: &Path) -> Store {
    Store::open(&SuiteDir::at(dir), StoreOptions::new("test 1.0"))
}

fn id(text: &str) -> ThemeId {
    ThemeId::parse_user(text).unwrap()
}

/// A window's document state over the suite folder `dir`, as a host keeps it.
struct Desk {
    suite: SuiteClient,
    files: DiskFiles,
    library: ThemeLibrary,
    list: Tracked<ThemeList>,
    sessions: Sessions,
    wanted: Option<ThemeId>,
    shown: SessionKey,
    documents: ThemeDocuments,
    notes: Vec<String>,
    discarded: Vec<SessionKey>,
}

impl Desk {
    /// The desk over `dir`, showing the library theme `wanted` once the library is listed.
    fn over(dir: &Path, wanted: Option<&str>) -> Desk {
        let mut desk = Desk {
            suite: SuiteClient::new(SuiteWatch::inline(store(dir), || {})),
            files: DiskFiles::default(),
            library: ThemeLibrary::new(),
            list: Tracked::default(),
            sessions: Sessions::default(),
            wanted: wanted.map(id),
            shown: SessionKey::from(ThemeId::suite_default()),
            documents: ThemeDocuments::new(),
            notes: Vec::new(),
            discarded: Vec::new(),
        };
        desk.passes(3);
        desk
    }

    fn take(&mut self, out: DocumentsOutput) {
        if let Some(show) = out.show {
            self.shown = show.key;
        }
        self.notes.extend(out.notes);
        self.discarded.extend(out.discarded);
    }

    /// One frame: the library takes the suite's snapshot, then the documents take their answers.
    fn pass(&mut self) {
        let held = Held::new(&mut self.list, &mut self.sessions, &mut self.wanted, &self.shown);
        let synced = self.library.sync(&mut self.suite, held);
        if let Some(show) = synced.show {
            self.shown = SessionKey::from(show.id());
        }
        let cx = DocumentCx::new(&mut self.suite, &self.files, &mut self.library, &self.list, &mut self.sessions, &self.shown);
        let out = self.documents.poll(cx);
        self.take(out);
    }

    fn passes(&mut self, n: usize) {
        for _ in 0..n {
            self.pass();
        }
    }

    fn run(&mut self, command: ThemeCommands) {
        let cx = DocumentCx::new(&mut self.suite, &self.files, &mut self.library, &self.list, &mut self.sessions, &self.shown);
        let out = self.documents.run(command, cx);
        self.take(out);
        self.passes(3);
    }

    /// Answers the name dialog the last step asked with `name` at `place`.
    fn name(&mut self, name: &str, place: Place) {
        assert!(matches!(self.documents.take_dialogs().as_slice(), [DocumentDialog::Name(_)]), "the name is asked");
        let cx = DocumentCx::new(&mut self.suite, &self.files, &mut self.library, &self.list, &mut self.sessions, &self.shown);
        let out = self.documents.named(Some(NameAnswer::new(name, place)), cx);
        self.take(out);
        self.passes(3);
    }

    /// Answers the conflict dialog the last step asked with `choice`.
    fn resolve(&mut self, choice: ConflictChoice) {
        assert!(matches!(self.documents.take_dialogs().as_slice(), [DocumentDialog::Conflict(_)]), "the conflict is asked");
        let cx = DocumentCx::new(&mut self.suite, &self.files, &mut self.library, &self.list, &mut self.sessions, &self.shown);
        let out = self.documents.resolved(Some(choice), cx);
        self.take(out);
        self.passes(3);
    }

    /// Renames the shown document's draft: an edit the file shows.
    fn rename(&mut self, name: &str) {
        let session = self.sessions.get_mut(&self.shown).expect("the shown document is open");
        session.edit(SessionEdit::set(Edit::SetMeta(Meta::Name(name.to_owned())), "Rename")).expect("the edit is taken");
    }

    fn shown_session(&self) -> &craft_theme_editor::ThemeSession {
        self.sessions.get(&self.shown).expect("the shown document is open")
    }

    /// Opens the file at `path` through the Open picker.
    fn open(&mut self, path: &Path) {
        self.files.queue(Picked::Paths(vec![path.to_path_buf()]));
        self.run(ThemeCommands::Open);
    }
}

fn read_theme(path: &Path) -> craft_theme::ThemeDef {
    read_theme_bytes(&std::fs::read(path).unwrap())
}

fn read_theme_bytes(bytes: &[u8]) -> craft_theme::ThemeDef {
    format::parse(bytes).expect("a theme file").theme
}

fn library_file(dir: &Path, id: &str) -> PathBuf {
    dir.join("library").join(format!("{id}.json"))
}

/// Save writes the draft with the next version; the session is clean and a fresh read of the file gives the draft.
#[trial]
fn save_of_a_library_theme_writes_the_next_version() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path()).import(theme_json("mine", "Mine").as_bytes(), false).unwrap();
    let mut desk = Desk::over(dir.path(), Some("mine"));
    assert_eq!(desk.shown, SessionKey::from(id("mine")));
    assert!(!desk.shown_session().is_read_only(), "the file arrived");
    desk.rename("Mine, edited");
    desk.run(ThemeCommands::Save);
    let session = desk.shown_session();
    assert!(!session.is_dirty(), "saved");
    assert_eq!(session.saved().version, 2);
    let on_disk = read_theme(&library_file(dir.path(), "mine"));
    assert_eq!((on_disk.version, on_disk.name.as_str()), (2, "Mine, edited"));
    assert!(desk.discarded.contains(&SessionKey::from(id("mine"))), "the draft record goes");
}

/// Save As of a built-in into the library makes `<slug>`; a second one under the same name makes `<slug>-2`. Each is
/// shown and editable.
#[trial]
fn save_as_into_the_library_takes_the_slug_then_a_free_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = Desk::over(dir.path(), None);
    let builtin = ThemeId::suite_default();
    for expected in ["my-theme", "my-theme-2"] {
        let root = desk.library.open(&desk.suite, &builtin, &desk.list, &mut desk.sessions).expect("the built-in is listed");
        desk.shown = SessionKey::from(root.id());
        desk.run(ThemeCommands::SaveAs);
        desk.name("My Theme", Place::Library);
        desk.passes(2);
        assert_eq!(desk.shown, SessionKey::from(id(expected)), "notes: {:?}", desk.notes);
        let session = desk.shown_session();
        assert!(!session.is_read_only());
        assert_eq!((session.saved().name.as_str(), session.saved().version), ("My Theme", 1));
        assert!(library_file(dir.path(), expected).exists());
    }
}

/// In a browser, Save As to another place hands the theme file to the browser through `Files::save` and leaves the
/// document as it was: no file to name, no path written, the draft kept.
#[trial]
fn save_as_in_a_browser_downloads_the_file_and_keeps_the_document() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = Desk::over(dir.path(), None);
    desk.files = DiskFiles::default().in_browser();
    let builtin = ThemeId::suite_default();
    let root = desk.library.open(&desk.suite, &builtin, &desk.list, &mut desk.sessions).expect("the built-in is listed");
    desk.shown = SessionKey::from(root.id());
    let before = desk.shown.clone();
    desk.run(ThemeCommands::SaveAs);
    desk.files.queue(craft_host::Picked::Downloaded("my-theme.json".into()));
    desk.name("My Theme", Place::Elsewhere);
    desk.passes(2);
    let saved = desk.files.saved();
    assert_eq!(saved.len(), 1, "the browser took one save; notes: {:?}", desk.notes);
    assert_eq!(read_theme_bytes(&saved[0]).name, "My Theme");
    assert_eq!(desk.shown, before, "the document stays as it was");
    assert!(desk.notes.iter().any(|note| note.contains("downloaded")), "notes: {:?}", desk.notes);
    assert!(!library_file(dir.path(), "my-theme").exists());
}

/// Another app saves over the open library theme; Save then asks, and Overwrite writes the draft.
#[trial]
fn a_save_over_a_changed_library_file_asks_and_overwrite_writes() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path()).import(theme_json("mine", "Mine").as_bytes(), false).unwrap();
    let mut desk = Desk::over(dir.path(), Some("mine"));
    desk.rename("Mine, here");
    let mut other = store(dir.path());
    let stamp = other.theme_stamp(&id("mine")).unwrap().expect("listed");
    other.save_theme(&id("mine"), theme_json("mine", "Mine, by another app").as_bytes(), stamp).expect("the other app saves");
    desk.suite.watch().request(Op::Rescan);
    desk.passes(2);
    desk.run(ThemeCommands::Save);
    assert_eq!(read_theme(&library_file(dir.path(), "mine")).name, "Mine, by another app", "nothing written yet");
    desk.resolve(ConflictChoice::Overwrite);
    assert_eq!(read_theme(&library_file(dir.path(), "mine")).name, "Mine, here");
    assert!(!desk.shown_session().is_dirty());
}

/// A theme file outside the library opens as a document of its own, beside the library theme of the same id. Save
/// writes that file; after another app rewrites it, Save asks, and Reload takes the file as it is.
#[trial]
fn an_outside_file_is_its_own_document_and_reload_takes_the_disk_version() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    store(dir.path()).import(theme_json("mine", "Mine").as_bytes(), false).unwrap();
    let path = elsewhere.path().join("mine.json");
    std::fs::write(&path, theme_json("mine", "Exported copy")).unwrap();
    let mut desk = Desk::over(dir.path(), Some("mine"));
    desk.open(&path);
    let opened = desk.files.requests().first().and_then(|request| request.default_directory.clone());
    assert_eq!(opened.as_deref(), desk.suite.library_folder(), "Open starts in the library folder");
    assert_eq!(desk.shown, SessionKey::File(Arc::from(path.as_path())));
    assert!(desk.sessions.get(&id("mine")).is_some(), "the library theme's session stays");
    desk.rename("Exported copy, edited");
    desk.run(ThemeCommands::Save);
    let on_disk = read_theme(&path);
    assert_eq!((on_disk.version, on_disk.name.as_str()), (2, "Exported copy, edited"));
    assert_eq!(read_theme(&library_file(dir.path(), "mine")).name, "Mine", "the library file is another document");

    std::fs::write(&path, theme_json("mine", "Rewritten by another app")).unwrap();
    desk.rename("Mine again");
    desk.run(ThemeCommands::Save);
    desk.resolve(ConflictChoice::Reload);
    let session = desk.shown_session();
    assert_eq!(session.draft().name, "Rewritten by another app");
    assert!(!session.is_dirty());
}

/// Add to library imports the theme file's draft; the file stays the shown document.
#[trial]
fn add_to_library_lists_the_file_s_theme() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("outside.json");
    std::fs::write(&path, theme_json("outside", "Outside")).unwrap();
    let mut desk = Desk::over(dir.path(), None);
    desk.open(&path);
    desk.run(ThemeCommands::AddToLibrary);
    desk.passes(2);
    assert!(desk.list.get(&id("outside")).is_some(), "listed; notes: {:?}", desk.notes);
    assert!(library_file(dir.path(), "outside").exists());
    assert_eq!(desk.shown, SessionKey::File(Arc::from(path.as_path())));
}

/// A file picked in the library folder opens as the library theme.
#[trial]
fn open_of_a_file_in_the_library_folder_opens_the_library_theme() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path()).import(theme_json("mine", "Mine").as_bytes(), false).unwrap();
    let mut desk = Desk::over(dir.path(), None);
    assert_eq!(desk.shown, SessionKey::from(ThemeId::suite_default()));
    desk.open(&library_file(dir.path(), "mine"));
    assert_eq!(desk.shown, SessionKey::from(id("mine")));
    assert!(!desk.shown_session().is_read_only(), "the library theme's file arrived");
    assert!(desk.sessions.get(SessionKey::File(Arc::from(library_file(dir.path(), "mine").as_path()))).is_none(), "no file document");
}

/// A theme file text naming the icon pack `pack`, with `embedded` as the pack it carries when given.
fn shared_json(id: &str, pack: &str, embedded: Option<&str>) -> String {
    let mut value: serde_json::Value = serde_json::from_str(&theme_json(id, "Shared")).unwrap();
    value["icon_pack"] = pack.into();
    if let Some(close) = embedded {
        value["embedded"] = serde_json::json!({ "icon_pack": serde_json::from_str::<serde_json::Value>(&pack_json(pack, close)).unwrap() });
    }
    value.to_string()
}

fn pack_json(id: &str, close: &str) -> String {
    format!(r#"{{"schema":"craft-icon-pack","schema_version":1,"id":"{id}","version":1,"icons":{{"close":"{close}"}}}}"#)
}

fn embedded_close(path: &Path) -> Option<String> {
    let file = format::parse_shared(&std::fs::read(path).unwrap()).expect("a theme file");
    file.embedded.icon_pack.map(|pack| format!("{:?}", pack.pack.icons))
}

/// Save of a theme file that names a library pack writes the pack into the file; the file opens again with the same
/// pack and no note.
#[trial]
fn save_of_a_theme_file_embeds_the_library_pack_it_names() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    store(dir.path()).import_icon_pack(pack_json("rounded", "<svg id='lib'/>").as_bytes(), false).unwrap();
    let path = elsewhere.path().join("shared.json");
    std::fs::write(&path, shared_json("shared", "rounded", None)).unwrap();
    let mut desk = Desk::over(dir.path(), None);
    desk.open(&path);
    desk.rename("Shared, edited");
    desk.run(ThemeCommands::Save);
    desk.passes(3);
    assert!(desk.notes.is_empty(), "no note: {:?}", desk.notes);
    let file = format::parse_shared(&std::fs::read(&path).unwrap()).expect("the saved file reads");
    assert_eq!(file.theme.name, "Shared, edited");
    assert_eq!(file.embedded.icon_pack.map(|pack| pack.pack.id.as_str().to_owned()), Some("rounded".to_owned()));
    assert!(!desk.shown_session().is_dirty());

    let mut again = Desk::over(dir.path(), None);
    again.open(&path);
    assert!(again.notes.is_empty(), "the file opens without a note: {:?}", again.notes);
    assert_eq!(again.shown, SessionKey::File(Arc::from(path.as_path())));
}

/// A file that already embeds pack x keeps its own copy when the library holds another x.
#[trial]
fn save_of_a_theme_file_keeps_the_pack_it_embeds() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    store(dir.path()).import_icon_pack(pack_json("rounded", "<svg id='lib'/>").as_bytes(), false).unwrap();
    let path = elsewhere.path().join("shared.json");
    std::fs::write(&path, shared_json("shared", "rounded", Some("<svg id='own'/>"))).unwrap();
    let before = embedded_close(&path);
    let mut desk = Desk::over(dir.path(), None);
    desk.open(&path);
    desk.rename("Shared, edited");
    desk.run(ThemeCommands::Save);
    assert_eq!(embedded_close(&path), before, "the file's own copy stays; notes: {:?}", desk.notes);
    assert!(before.is_some_and(|close| close.contains("own")));
}

/// A theme naming a pack the library lacks is saved without it, with a note naming it.
#[trial]
fn save_of_a_theme_naming_a_missing_pack_leaves_it_out_with_a_note() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("shared.json");
    std::fs::write(&path, shared_json("shared", "ghost", None)).unwrap();
    let mut desk = Desk::over(dir.path(), None);
    desk.open(&path);
    desk.rename("Shared, edited");
    desk.run(ThemeCommands::Save);
    desk.passes(3);
    assert!(desk.notes.iter().any(|note| note.contains("ghost")), "a note names the pack: {:?}", desk.notes);
    assert_eq!(embedded_close(&path), None);
    assert_eq!(read_theme(&path).name, "Shared, edited", "the theme itself is saved");
}

/// Add to library of a theme file with an embedded pack installs the pack.
#[trial]
fn add_to_library_installs_the_sets_the_file_embeds() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("shared.json");
    std::fs::write(&path, shared_json("shared", "rounded", Some("<svg/>"))).unwrap();
    let mut desk = Desk::over(dir.path(), None);
    desk.open(&path);
    desk.run(ThemeCommands::AddToLibrary);
    desk.passes(2);
    assert!(desk.list.get(&id("shared")).is_some(), "listed; notes: {:?}", desk.notes);
    let packs = store(dir.path()).icon_packs().entries;
    assert_eq!(packs.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>(), ["rounded"]);
    let stored = std::fs::read_to_string(library_file(dir.path(), "shared")).unwrap();
    assert!(!stored.contains("embedded"), "the library theme does not embed");
}
