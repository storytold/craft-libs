//! The theme as a document: Save with the next version, Save As into the library, a save over a changed file, theme
//! files outside the library, Add to library, and Open of a file in the library folder. Over an inline watch of a temp
//! suite folder, with pickers answered from a queue.

use crate::fixtures::DiskFiles;
use craft_behavior::edit_history::Step;
use craft_host::Picked;
use craft_theme::app_icons::{self, AppIconSetDef, AppIconsEdit, Drawing};
use craft_theme::edit::{Edit, Meta};
use craft_theme::format;
use craft_theme::icon_pack::PackEdit;
use craft_theme::{AppIconSetId, AppId, BasedOn, ThemeId, builtins};
use craft_theme_editor::{
    ConflictChoice, DocumentCx, DocumentDialog, DocumentsOutput, EditRefused, Held, NameAnswer, NewTheme, Place, SessionEdit, SessionKey, Sessions,
    ThemeCommands, ThemeDocuments, ThemeLibrary, ThemeList,
};
use craft_theme_store::{Op, ShownSets, Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::contract::Tracked;
use craft_ui::dialog::CloseAnswer;
use craft_ui::patterns::form_dialogs::DialogFields;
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
    closed: Vec<SessionKey>,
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
            closed: Vec::new(),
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
        self.closed.extend(out.closed);
    }

    /// One frame: the suite is asked for the pack and app-icon set the shown draft names, the library takes the suite's
    /// snapshot and the shown session the pack and set, then the documents take their answers.
    fn pass(&mut self) {
        let draft = self.sessions.get(&self.shown).map(|session| Arc::clone(session.draft()));
        let shown =
            ShownSets::new(draft.iter().filter_map(|theme| theme.icon_pack.as_ref()), draft.iter().filter_map(|theme| theme.app_icons.as_ref()));
        self.suite.set_shown(shown);
        let held = Held::new(&mut self.list, &mut self.sessions, &mut self.wanted, &self.shown);
        let synced = self.library.sync(&mut self.suite, held);
        if let Some(show) = synced.show {
            self.shown = SessionKey::from(show.id());
        }
        if let Some(session) = self.sessions.get_mut(&self.shown) {
            session.take_library_sets(self.suite.snapshot());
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
/// shown and editable, and based on the built-in.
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
        let copied = builtins().iter().find(|theme| theme.id == builtin).expect("the suite default is built in");
        let based_on = Some(BasedOn { id: builtin.clone(), version: copied.version });
        assert_eq!(session.saved().based_on, based_on, "the copy is based on the theme it was copied from");
        assert_eq!(desk.list.base(session.saved()).map(|base| &base.id), Some(&builtin), "the base resolves to the built-in");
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
    assert!(desk.sessions.get(id("mine")).is_some(), "the library theme's session stays");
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

fn pack_file(dir: &Path, id: &str) -> craft_theme::icon_pack::IconPackDef {
    craft_theme::icon_pack::parse(&std::fs::read(dir.join("icons").join(format!("{id}.json"))).unwrap()).expect("a pack file").pack
}

/// Draws `close` in the shown document's pack draft with `svg`.
fn replace_close(desk: &mut Desk, svg: &str) {
    let session = desk.sessions.get_mut(&desk.shown).expect("the shown document is open");
    let edit = PackEdit::SetIcon { name: "close".to_owned(), svg: Arc::from(svg) };
    session.edit(SessionEdit::pack(edit, "Replace icon")).expect("the pack edit is taken");
}

/// A library theme naming library pack `rounded`, shown with its pack draft.
fn desk_with_pack(dir: &Path) -> Desk {
    store(dir).import_icon_pack(pack_json("rounded", "<svg id='lib'/>").as_bytes(), false).unwrap();
    store(dir).import(shared_json("mine", "rounded", None).as_bytes(), false).unwrap();
    let mut desk = Desk::over(dir, Some("mine"));
    desk.passes(2);
    assert!(desk.shown_session().pack().is_some(), "the session holds the pack the theme names");
    desk
}

/// Replacing an icon edits the pack draft as one undo step with the theme edits: undo and redo step both, and Revert
/// all sets both back.
#[trial]
fn replacing_an_icon_edits_the_pack_draft_and_undo_reverts_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = desk_with_pack(dir.path());
    let close = |desk: &Desk| desk.shown_session().pack().as_ref().and_then(|pack| pack.icons.get("close").map(|svg| svg.to_string()));
    desk.rename("Mine, edited");
    replace_close(&mut desk, "<svg id='new'/>");
    assert_eq!(close(&desk).as_deref(), Some("<svg id='new'/>"));
    assert!(desk.shown_session().is_pack_dirty());
    let session = desk.sessions.get_mut(&desk.shown).unwrap();
    assert!(session.step(Step::Undo));
    assert_eq!(close(&desk).as_deref(), Some("<svg id='lib'/>"), "undo takes the drawing back");
    let session = desk.sessions.get_mut(&desk.shown).unwrap();
    assert!(!session.is_pack_dirty() && session.is_dirty(), "the theme edit stays");
    assert!(session.step(Step::Redo));
    assert_eq!(close(&desk).as_deref(), Some("<svg id='new'/>"), "redo brings it again");
    let session = desk.sessions.get_mut(&desk.shown).unwrap();
    session.edit(SessionEdit::revert_all("Revert all")).unwrap();
    assert!(!session.is_dirty(), "Revert all sets the theme and the pack back");
}

/// Save writes the pack, then the theme, each with its next version; the document is clean.
#[trial]
fn save_writes_the_pack_then_the_theme_with_their_next_versions() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = desk_with_pack(dir.path());
    desk.rename("Mine, edited");
    replace_close(&mut desk, "<svg id='new'/>");
    desk.run(ThemeCommands::Save);
    desk.passes(3);
    assert!(desk.notes.is_empty(), "notes: {:?}", desk.notes);
    let pack = pack_file(dir.path(), "rounded");
    assert_eq!((pack.version, pack.icons.get("close").map(|svg| svg.to_string())), (2, Some("<svg id='new'/>".to_owned())));
    let theme = read_theme(&library_file(dir.path(), "mine"));
    assert_eq!((theme.version, theme.name.as_str()), (2, "Mine, edited"));
    let session = desk.shown_session();
    assert!(!session.is_dirty(), "saved");
    assert_eq!(session.pack_saved().as_ref().map(|pack| pack.version), Some(2));
}

/// Another app changed the pack: Save asks before writing anything, the theme keeps its version, and Overwrite writes
/// the pack and then the theme.
#[trial]
fn a_pack_that_changed_on_disk_stops_the_save_before_the_theme() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = desk_with_pack(dir.path());
    desk.rename("Mine, edited");
    replace_close(&mut desk, "<svg id='new'/>");
    let mut other = store(dir.path());
    let rounded = craft_theme::IconPackId::parse_user("rounded").unwrap();
    let stamp = other.pack_stamp(&rounded).unwrap().expect("listed");
    other.save_icon_pack(&rounded, pack_json("rounded", "<svg id='other'/>").as_bytes(), stamp).expect("the other app saves");
    desk.suite.watch().request(Op::Rescan);
    desk.passes(2);
    desk.run(ThemeCommands::Save);
    assert_eq!(read_theme(&library_file(dir.path(), "mine")).version, 1, "the theme is not written");
    assert_eq!(pack_file(dir.path(), "rounded").icons.get("close").map(|svg| svg.to_string()), Some("<svg id='other'/>".to_owned()));
    desk.resolve(ConflictChoice::Overwrite);
    desk.passes(3);
    assert_eq!(pack_file(dir.path(), "rounded").icons.get("close").map(|svg| svg.to_string()), Some("<svg id='new'/>".to_owned()));
    assert_eq!(read_theme(&library_file(dir.path(), "mine")).version, 2, "the theme follows the pack");
    assert!(!desk.shown_session().is_dirty());
}

/// A theme file naming a library pack carries its edited pack inside the file; the library pack stays as it was.
#[trial]
fn a_file_save_embeds_the_edited_pack_and_leaves_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    store(dir.path()).import_icon_pack(pack_json("rounded", "<svg id='lib'/>").as_bytes(), false).unwrap();
    let path = elsewhere.path().join("shared.json");
    std::fs::write(&path, shared_json("shared", "rounded", None)).unwrap();
    let mut desk = Desk::over(dir.path(), None);
    desk.open(&path);
    desk.passes(2);
    replace_close(&mut desk, "<svg id='new'/>");
    desk.run(ThemeCommands::Save);
    desk.passes(3);
    assert!(embedded_close(&path).is_some_and(|close| close.contains("new")), "notes: {:?}", desk.notes);
    let library = pack_file(dir.path(), "rounded");
    assert_eq!((library.version, library.icons.get("close").map(|svg| svg.to_string())), (1, Some("<svg id='lib'/>".to_owned())));
    assert!(!desk.shown_session().is_dirty());
}

/// New pack on a theme that names a built-in set: the theme names an empty pack whose base is that set, as one undo
/// step. Save adds the pack to the library under a free id (the library already has `shared-icons`) and the saved
/// theme names that id. An undo after the save steps that pack, never the other theme's `shared-icons`.
#[trial]
fn a_new_pack_keeps_the_theme_s_set_as_its_base_and_save_adds_it_under_a_free_id() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path()).import_icon_pack(pack_json("shared-icons", "<svg id='other'/>").as_bytes(), false).unwrap();
    store(dir.path()).import(shared_json("mine", "craft.phosphor", None).as_bytes(), false).unwrap();
    let mut desk = Desk::over(dir.path(), Some("mine"));
    let session = desk.sessions.get_mut(&desk.shown).expect("the shown document is open");
    session.edit(SessionEdit::new_pack("New pack")).expect("the theme names a built-in set");
    let pack = session.pack().as_deref().cloned().expect("the session holds the new pack");
    assert_eq!(session.draft().icon_pack.as_ref(), Some(&pack.id), "the theme names the new pack");
    assert_eq!((pack.id.as_str(), pack.base.as_ref().map(|base| base.as_str()), pack.icons.len()), ("shared-icons", Some("craft.phosphor"), 0));
    assert!(matches!(
        session.edit(SessionEdit::new_pack("New pack")),
        Err(craft_theme_editor::EditRefused::HasCompanion(craft_theme_editor::Companion::IconPack))
    ));
    assert!(session.step(Step::Undo), "one undo step");
    assert_eq!(session.draft().icon_pack.as_ref().map(|id| id.as_str()), Some("craft.phosphor"));
    assert!(session.pack().is_none() && !session.is_dirty());
    assert!(session.step(Step::Redo));
    replace_close(&mut desk, "<svg id='new'/>");
    desk.run(ThemeCommands::Save);
    desk.passes(3);
    assert!(desk.notes.is_empty(), "notes: {:?}", desk.notes);
    let added = pack_file(dir.path(), "shared-icons-2");
    assert_eq!(added.base.as_ref().map(|base| base.as_str()), Some("craft.phosphor"));
    assert_eq!(added.icons.get("close").map(|svg| svg.to_string()), Some("<svg id='new'/>".to_owned()));
    assert_eq!(read_theme(&library_file(dir.path(), "mine")).icon_pack.map(|id| id.as_str().to_owned()), Some("shared-icons-2".to_owned()));
    assert_eq!(pack_file(dir.path(), "shared-icons").icons.get("close").map(|svg| svg.to_string()), Some("<svg id='other'/>".to_owned()));
    assert!(!desk.shown_session().is_dirty(), "notes: {:?}", desk.notes);

    let session = desk.sessions.get_mut(&desk.shown).expect("the shown document is open");
    assert!(session.step(Step::Undo), "the icon edit undoes");
    assert_eq!(session.draft().icon_pack.as_ref().map(|id| id.as_str()), Some("shared-icons-2"), "the step names the saved pack");
    assert!(session.is_dirty());
    desk.passes(2);
    let pack = desk.shown_session().pack().as_deref().cloned().expect("the session holds the saved pack");
    assert_eq!((pack.id.as_str(), pack.icons.len()), ("shared-icons-2", 0), "the draft is the saved pack without the edit");
    desk.run(ThemeCommands::Save);
    desk.passes(3);
    assert!(desk.notes.is_empty(), "notes: {:?}", desk.notes);
    assert!(pack_file(dir.path(), "shared-icons-2").icons.is_empty(), "the undone edit is saved into the theme's pack");
    assert_eq!(pack_file(dir.path(), "shared-icons").icons.get("close").map(|svg| svg.to_string()), Some("<svg id='other'/>".to_owned()));
    assert_eq!(read_theme(&library_file(dir.path(), "mine")).icon_pack.map(|id| id.as_str().to_owned()), Some("shared-icons-2".to_owned()));
}

/// Save As to another folder that is the library folder adds the theme as Save As into the library does: the edited
/// library pack is saved first and a new app-icon set is added, and the new theme names both; the original document
/// drops its draft.
#[trial]
fn save_as_to_the_library_folder_by_its_path_writes_the_companion_drafts_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = desk_with_pack(dir.path());
    replace_close(&mut desk, "<svg id='new'/>");
    let session = desk.sessions.get_mut(&desk.shown).expect("the shown document is open");
    session.edit(SessionEdit::new_app_icons("New app icons")).expect("the theme names no set");
    let from = desk.shown.clone();
    desk.run(ThemeCommands::SaveAs);
    desk.files.queue(Picked::Saved { path: library_file(dir.path(), "copy"), file_type: None });
    desk.name("Copy", Place::Elsewhere);
    desk.passes(3);
    assert!(desk.notes.is_empty(), "notes: {:?}", desk.notes);
    let pack = pack_file(dir.path(), "rounded");
    assert_eq!((pack.version, pack.icons.get("close").map(|svg| svg.to_string())), (2, Some("<svg id='new'/>".to_owned())));
    let copy = read_theme(&library_file(dir.path(), "copy"));
    assert_eq!(copy.icon_pack.map(|id| id.as_str().to_owned()), Some("rounded".to_owned()));
    let set = copy.app_icons.expect("the copy names the new set");
    assert_eq!(set_file(dir.path(), set.as_str()).id, set, "the set is in the library");
    assert!(!desk.sessions.get(&from).expect("the original stays open").is_dirty(), "the original drops its draft");
}

/// Save a Copy of a theme file copies its saved pack, not the edits its draft holds.
#[trial]
fn duplicate_of_a_theme_file_carries_its_saved_pack() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("shared.json");
    std::fs::write(&path, shared_json("shared", "rounded", Some("<svg id='own'/>"))).unwrap();
    let mut desk = Desk::over(dir.path(), None);
    desk.open(&path);
    replace_close(&mut desk, "<svg id='new'/>");
    desk.run(ThemeCommands::SaveCopy);
    let copy = elsewhere.path().join("copy.json");
    desk.files.queue(Picked::Saved { path: copy.clone(), file_type: None });
    let shown = desk.shown.clone();
    desk.name("Shared copy", Place::Elsewhere);
    assert_eq!(desk.notes, ["Saved a copy as Shared copy"], "a note names the copy");
    assert_eq!(desk.shown, shown, "the original stays shown");
    assert!(embedded_close(&copy).is_some_and(|close| close.contains("own") && !close.contains("new")), "{:?}", embedded_close(&copy));
    let original = desk.sessions.get(SessionKey::File(Arc::from(path.as_path()))).expect("the original stays open");
    assert!(original.is_pack_dirty(), "the original keeps its edit");
}

/// Save a Copy of a built-in, which is read-only, shows the copy; no note is needed.
#[trial]
fn save_a_copy_of_a_read_only_theme_shows_the_copy() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = Desk::over(dir.path(), None);
    let builtin = ThemeId::suite_default();
    let root = desk.library.open(&desk.suite, &builtin, &desk.list, &mut desk.sessions).expect("the built-in is listed");
    desk.shown = SessionKey::from(root.id());
    desk.run(ThemeCommands::SaveCopy);
    desk.name("My Copy", Place::Library);
    desk.passes(2);
    assert_eq!(desk.shown, SessionKey::from(id("my-copy")), "notes: {:?}", desk.notes);
    assert!(!desk.notes.iter().any(|note| note.starts_with("Saved a copy")), "notes: {:?}", desk.notes);
}

/// An app-icon set file text whose one entry, PhotoCraft's, has the master `master`.
fn set_json(id: &str, master: &str) -> String {
    format!(r#"{{"schema":"craft-app-icons","schema_version":1,"id":"{id}","version":1,"apps":{{"photocraft":{{"master":{{"svg":"{master}"}}}}}}}}"#)
}

fn set_file(dir: &Path, id: &str) -> AppIconSetDef {
    app_icons::parse(&std::fs::read(dir.join("app-icons").join(format!("{id}.json"))).unwrap()).expect("a set file").set
}

fn photocraft() -> AppId {
    AppId::parse("photocraft").unwrap()
}

/// PhotoCraft's master in `set`, when it is an SVG.
fn photocraft_master(set: &AppIconSetDef) -> Option<String> {
    match &set.apps.get(&photocraft())?.master {
        Drawing::Svg(svg) => Some(svg.to_string()),
        Drawing::Png(_) => None,
    }
}

/// Draws PhotoCraft's master in the shown document's set draft with `svg`.
fn replace_photocraft(desk: &mut Desk, svg: &str) {
    let session = desk.sessions.get_mut(&desk.shown).expect("the shown document is open");
    let edit = AppIconsEdit::SetMaster { app: photocraft(), drawing: Drawing::Svg(Arc::from(svg)) };
    session.edit(SessionEdit::app_icons(edit, "Replace app icon")).expect("the set edit is taken");
}

/// The theme text `theme` naming the app-icon set `set` as well.
fn naming_set(theme: &str, set: &str) -> String {
    let mut value: serde_json::Value = serde_json::from_str(theme).unwrap();
    value["app_icons"] = set.into();
    value.to_string()
}

/// A library theme naming library pack `rounded` and library app-icon set `aurora`, shown with both drafts.
fn desk_with_pack_and_set(dir: &Path) -> Desk {
    store(dir).import_icon_pack(pack_json("rounded", "<svg id='lib'/>").as_bytes(), false).unwrap();
    store(dir).import_app_icons(set_json("aurora", "<svg id='lib'/>").as_bytes(), false).unwrap();
    store(dir).import(naming_set(&shared_json("mine", "rounded", None), "aurora").as_bytes(), false).unwrap();
    let mut desk = Desk::over(dir, Some("mine"));
    desk.passes(2);
    let session = desk.shown_session();
    assert!(session.pack().is_some() && session.app_icons().is_some(), "the session holds the pack and the set the theme names");
    desk
}

/// A PNG drawing of `side` x `side` px: the signature and header, all a set reads.
fn png(side: u32) -> Drawing {
    let mut bytes = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 0, 0, 0, 13];
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&side.to_be_bytes());
    bytes.extend_from_slice(&side.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    Drawing::Png(app_icons::Png::read(Arc::from(bytes)).expect("a PNG header"))
}

/// Replacing an app icon edits the set draft as one undo step with the theme edits; a PNG master under 1024 px is
/// refused with its path; undo, redo and Revert all step the set too.
#[trial]
fn replacing_an_app_icon_edits_the_set_draft_and_undo_reverts_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = desk_with_pack_and_set(dir.path());
    let master = |desk: &Desk| desk.shown_session().app_icons().as_deref().and_then(photocraft_master);
    desk.rename("Mine, edited");
    replace_photocraft(&mut desk, "<svg id='new'/>");
    assert_eq!(master(&desk).as_deref(), Some("<svg id='new'/>"));
    let session = desk.sessions.get_mut(&desk.shown).unwrap();
    assert!(session.is_app_icons_dirty() && !session.is_pack_dirty());
    let refused = session.edit(SessionEdit::app_icons(AppIconsEdit::SetMaster { app: photocraft(), drawing: png(1023) }, "Replace app icon"));
    let path = match &refused {
        Err(EditRefused::Invalid(errors)) => errors.0.first().map(|error| error.path_string()),
        _ => None,
    };
    assert_eq!(path.as_deref(), Some("apps.photocraft.master.png"), "{refused:?}");
    assert!(session.step(Step::Undo));
    assert_eq!(master(&desk).as_deref(), Some("<svg id='lib'/>"), "undo takes the drawing back");
    let session = desk.sessions.get_mut(&desk.shown).unwrap();
    assert!(!session.is_app_icons_dirty() && session.is_dirty(), "the theme edit stays");
    assert!(session.step(Step::Redo));
    assert_eq!(master(&desk).as_deref(), Some("<svg id='new'/>"), "redo brings it again");
    let session = desk.sessions.get_mut(&desk.shown).unwrap();
    session.edit(SessionEdit::revert_all("Revert all")).unwrap();
    assert!(!session.is_dirty(), "Revert all sets the theme and the set back");
}

/// Save writes the pack, the set and then the theme, each with its next version; the document is clean.
#[trial]
fn save_writes_the_pack_and_the_set_then_the_theme_with_their_next_versions() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = desk_with_pack_and_set(dir.path());
    desk.rename("Mine, edited");
    replace_close(&mut desk, "<svg id='new'/>");
    replace_photocraft(&mut desk, "<svg id='new'/>");
    desk.run(ThemeCommands::Save);
    desk.passes(3);
    assert!(desk.notes.is_empty(), "notes: {:?}", desk.notes);
    assert_eq!(pack_file(dir.path(), "rounded").version, 2);
    let set = set_file(dir.path(), "aurora");
    assert_eq!((set.version, photocraft_master(&set)), (2, Some("<svg id='new'/>".to_owned())));
    let theme = read_theme(&library_file(dir.path(), "mine"));
    assert_eq!((theme.version, theme.name.as_str()), (2, "Mine, edited"));
    let session = desk.shown_session();
    assert!(!session.is_dirty(), "saved");
    assert_eq!(session.app_icons_saved().as_ref().map(|set| set.version), Some(2));
}

/// Another app changed the set: Save writes the pack, then stops at the set before the theme. The pack stays saved
/// and clean; Overwrite writes the set and then the theme.
#[trial]
fn a_set_that_changed_on_disk_stops_the_theme_and_keeps_the_saved_pack_clean() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = desk_with_pack_and_set(dir.path());
    desk.rename("Mine, edited");
    replace_close(&mut desk, "<svg id='new'/>");
    replace_photocraft(&mut desk, "<svg id='new'/>");
    let mut other = store(dir.path());
    let aurora = AppIconSetId::parse_user("aurora").unwrap();
    let stamp = other.app_icons_stamp(&aurora).unwrap().expect("listed");
    other.save_app_icons(&aurora, set_json("aurora", "<svg id='other'/>").as_bytes(), stamp).expect("the other app saves");
    desk.suite.watch().request(Op::Rescan);
    desk.passes(2);
    desk.run(ThemeCommands::Save);
    assert_eq!(pack_file(dir.path(), "rounded").version, 2, "the pack is written first");
    assert!(!desk.shown_session().is_pack_dirty(), "the written pack is clean");
    assert_eq!(read_theme(&library_file(dir.path(), "mine")).version, 1, "the theme is not written");
    assert_eq!(photocraft_master(&set_file(dir.path(), "aurora")).as_deref(), Some("<svg id='other'/>"));
    desk.resolve(ConflictChoice::Overwrite);
    desk.passes(3);
    assert_eq!(photocraft_master(&set_file(dir.path(), "aurora")).as_deref(), Some("<svg id='new'/>"));
    assert_eq!(read_theme(&library_file(dir.path(), "mine")).version, 2, "the theme follows the set");
    assert!(!desk.shown_session().is_dirty(), "notes: {:?}", desk.notes);
}

/// A theme file naming a library set carries its edited set inside the file; the library set stays as it was.
#[trial]
fn a_file_save_embeds_the_edited_app_icon_set() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    store(dir.path()).import_icon_pack(pack_json("rounded", "<svg id='lib'/>").as_bytes(), false).unwrap();
    store(dir.path()).import_app_icons(set_json("aurora", "<svg id='lib'/>").as_bytes(), false).unwrap();
    let path = elsewhere.path().join("shared.json");
    std::fs::write(&path, naming_set(&shared_json("shared", "rounded", None), "aurora")).unwrap();
    let mut desk = Desk::over(dir.path(), None);
    desk.open(&path);
    desk.passes(2);
    replace_photocraft(&mut desk, "<svg id='new'/>");
    desk.run(ThemeCommands::Save);
    desk.passes(3);
    let file = format::parse_shared(&std::fs::read(&path).unwrap()).expect("a theme file");
    let embedded = file.embedded.app_icons.map(|set| set.set);
    assert_eq!(embedded.as_ref().and_then(photocraft_master).as_deref(), Some("<svg id='new'/>"), "notes: {:?}", desk.notes);
    assert!(file.embedded.icon_pack.is_some(), "the pack travels with it");
    let library = set_file(dir.path(), "aurora");
    assert_eq!((library.version, photocraft_master(&library)), (1, Some("<svg id='lib'/>".to_owned())));
    assert!(!desk.shown_session().is_dirty());
}

impl Desk {
    /// Takes a dialog's answer with `step` and what it gave.
    fn answer(&mut self, step: impl FnOnce(&mut ThemeDocuments, DocumentCx<'_>) -> DocumentsOutput) {
        let cx = DocumentCx::new(&mut self.suite, &self.files, &mut self.library, &self.list, &mut self.sessions, &self.shown);
        let out = step(&mut self.documents, cx);
        self.take(out);
    }

    fn enabled(&self, command: ThemeCommands) -> bool {
        self.documents.is_enabled(command, &self.sessions, &self.shown, &self.files)
    }
}

/// Save, Revert to Saved and the set exports follow the document: off on a clean library theme, Save and Revert on
/// after an edit, Revert to Saved takes the draft back as one step Undo takes back, and a built-in never saves.
#[trial]
fn document_commands_follow_the_document() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path()).import(theme_json("mine", "Mine").as_bytes(), false).unwrap();
    let mut desk = Desk::over(dir.path(), Some("mine"));
    let off = |desk: &Desk| [ThemeCommands::Save, ThemeCommands::RevertToSaved, ThemeCommands::ExportIconSet].map(|command| desk.enabled(command));
    assert_eq!(off(&desk), [false; 3], "a clean theme");
    assert!(desk.enabled(ThemeCommands::Close) && desk.enabled(ThemeCommands::ExportTheme) && desk.enabled(ThemeCommands::ThemeInfo));
    desk.rename("Mine, edited");
    assert_eq!(off(&desk), [true, true, false], "an edited theme without a library pack");
    desk.run(ThemeCommands::RevertToSaved);
    assert_eq!(desk.shown_session().draft().name, "Mine");
    assert_eq!(off(&desk), [false; 3], "reverted");
    desk.sessions.get_mut(desk.shown.clone()).unwrap().step(Step::Undo);
    assert_eq!(desk.shown_session().draft().name, "Mine, edited", "one undo brings the edit back");

    let builtin = ThemeId::suite_default();
    let root = desk.library.open(&desk.suite, &builtin, &desk.list, &mut desk.sessions).expect("the built-in is listed");
    desk.shown = SessionKey::from(root.id());
    assert!(!desk.enabled(ThemeCommands::Save) && desk.enabled(ThemeCommands::SaveAs), "a built-in saves only as a new theme");
}

/// New Theme opens on the shown theme; its answer makes a library theme that copies the picked theme under the new
/// name, based on it, and shows it.
#[trial]
fn new_theme_copies_the_picked_theme_as_its_base() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = Desk::over(dir.path(), None);
    desk.run(ThemeCommands::New);
    assert!(matches!(desk.documents.take_dialogs().as_slice(), [DocumentDialog::NewTheme(_)]), "New Theme is asked");
    let base = builtins().iter().find(|theme| theme.id.as_str() == "craft.artcraft").expect("ArtCraft is built in");
    desk.answer(|documents, cx| documents.created(Some(NewTheme::new("Studio Ember", &base.id)), cx));
    desk.passes(3);
    assert_eq!(desk.shown, SessionKey::from(id("studio-ember")), "notes: {:?}", desk.notes);
    let made = desk.shown_session().saved();
    assert_eq!((made.name.as_str(), made.version), ("Studio Ember", 1));
    assert_eq!(made.based_on, Some(BasedOn { id: base.id.clone(), version: base.version }));
    assert_eq!((made.seeds, made.shape, made.variants), (base.seeds, base.shape, base.variants), "a copy of the base");
}

/// Export writes the draft as shown to where the user picks, and the document stays as it was: same key, draft and
/// changes kept.
#[trial]
fn export_writes_the_draft_and_keeps_the_document() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path()).import(theme_json("mine", "Mine").as_bytes(), false).unwrap();
    let mut desk = Desk::over(dir.path(), Some("mine"));
    desk.rename("Mine, edited");
    desk.files.queue(Picked::Saved { path: dir.path().join("shared.json"), file_type: None });
    desk.run(ThemeCommands::ExportTheme);
    let saved = desk.files.saved();
    assert_eq!(saved.len(), 1, "one file written, notes: {:?}", desk.notes);
    let exported = format::parse_shared(&saved[0]).expect("a theme file").theme;
    assert_eq!((exported.id.as_str(), exported.name.as_str()), ("mine", "Mine, edited"), "the draft, under its own id");
    assert_eq!(desk.shown, SessionKey::from(id("mine")));
    assert!(desk.shown_session().is_dirty(), "the draft stays");
}

/// Theme Info's OK writes every changed value in one step, which one undo takes back.
#[trial]
fn theme_info_changes_are_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path()).import(theme_json("mine", "Mine").as_bytes(), false).unwrap();
    let mut desk = Desk::over(dir.path(), Some("mine"));
    desk.run(ThemeCommands::ThemeInfo);
    assert!(matches!(desk.documents.take_dialogs().as_slice(), [DocumentDialog::Info(_)]), "Theme Info is asked");
    let fields = DialogFields::from_pairs([("name", "Ember"), ("author", "Mira"), ("variants", "both")]);
    desk.answer(|documents, cx| documents.info_answered(Some(fields), cx));
    let draft = Arc::clone(desk.shown_session().draft());
    assert_eq!((draft.name.as_str(), draft.author.as_deref(), draft.variants), ("Ember", Some("Mira"), craft_theme::Variants::Both));
    desk.sessions.get_mut(desk.shown.clone()).unwrap().step(Step::Undo);
    let draft = Arc::clone(desk.shown_session().draft());
    assert_eq!((draft.name.as_str(), draft.author.as_deref(), draft.variants), ("Mine", None, craft_theme::Variants::DarkOnly));
}

/// Close of a theme with changes asks first; Don't Save closes it, drops its draft record and reports it closed, for the
/// host to show another document.
#[trial]
fn close_with_changes_asks_and_dont_save_drops_them() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path()).import(theme_json("mine", "Mine").as_bytes(), false).unwrap();
    let mut desk = Desk::over(dir.path(), Some("mine"));
    desk.rename("Mine, edited");
    desk.run(ThemeCommands::Close);
    assert!(matches!(desk.documents.take_dialogs().as_slice(), [DocumentDialog::Unsaved(_)]), "the changes are asked about");
    assert_eq!(desk.shown, SessionKey::from(id("mine")), "nothing closes before the answer");
    desk.answer(|documents, cx| documents.close_answered(Some(CloseAnswer::DontSave), cx));
    assert_eq!(desk.closed, [SessionKey::from(id("mine"))], "the host is told it closed");
    assert!(desk.sessions.get(SessionKey::from(id("mine"))).is_none(), "the session is closed");
    assert!(desk.discarded.contains(&SessionKey::from(id("mine"))), "its draft record goes");
}

/// Close of a given document closes that one and leaves the shown document open.
#[trial]
fn close_of_a_given_document_leaves_the_shown_one() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path()).import(theme_json("mine", "Mine").as_bytes(), false).unwrap();
    let mut desk = Desk::over(dir.path(), Some("mine"));
    let builtin = builtins().iter().find(|theme| theme.id != id("mine")).expect("a built-in");
    desk.sessions.open(craft_theme_editor::ThemeSession::builtin(Arc::new(builtin.clone())));
    let other = SessionKey::from(&builtin.id);
    desk.answer(|documents, cx| documents.close(other.clone(), cx));
    assert_eq!(desk.closed, std::slice::from_ref(&other));
    assert!(desk.sessions.get(&other).is_none(), "the given document closes");
    assert_eq!(desk.shown, SessionKey::from(id("mine")));
    assert!(desk.sessions.get(&desk.shown).is_some(), "the shown one stays open");
}

/// Stroke Width's OK writes the pack's width as one step, which one undo takes back; the command needs a pack.
#[trial]
fn stroke_width_is_one_undo_step_and_needs_a_pack() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path()).import(theme_json("mine", "Mine").as_bytes(), false).unwrap();
    let mut desk = Desk::over(dir.path(), Some("mine"));
    assert!(!desk.enabled(ThemeCommands::StrokeWidth), "a theme on a built-in set has no pack");
    let key = desk.shown.clone();
    desk.sessions.get_mut(&key).unwrap().edit(craft_theme_editor::SessionEdit::new_pack("New pack")).unwrap();
    assert!(desk.enabled(ThemeCommands::StrokeWidth));
    desk.run(ThemeCommands::StrokeWidth);
    assert!(matches!(desk.documents.take_dialogs().as_slice(), [DocumentDialog::Stroke(_)]), "Stroke Width is asked");
    let mut fields = DialogFields::new();
    fields.set("rescale", true);
    fields.set("width", 3.0);
    desk.answer(|documents, cx| documents.stroke_answered(Some(fields), cx));
    let width = |desk: &Desk| (**desk.shown_session().pack()).as_ref().and_then(|pack| pack.stroke_width);
    assert_eq!(width(&desk), Some(3.0));
    desk.sessions.get_mut(&key).unwrap().step(Step::Undo);
    assert_eq!(width(&desk), None, "one undo takes the width back");
}
