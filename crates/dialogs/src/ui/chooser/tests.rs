//! Trials of the fallback chooser: the accept rules of WordCraft's built-in browser, driven through the dialog on a
//! `DialogHost`, and its place in the file service.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used, reason = "trials assert by panicking")]

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use craft_browse::places::{FakeDirectories, FolderCache, StandardFolder};
use craft_host::{Files as _, ManualJobs, PickAction, PickRequest, Picked, PickedAction, Wake};
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::testing::{Fixture, trial};
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};
use serde_json::Value;

use super::{ChooserWords, FileChooser};
use crate::Answer;
use crate::service::FileService;
use crate::ui::UnavailableWords;

/// The chooser's fields, as automation lists them; `Null` once it closed.
fn fields(host: &RefCell<DialogHost>) -> Value {
    host.borrow().open_dialogs().into_iter().find_map(|open| open.fields.filter(|fields| fields.get("listed").is_some())).unwrap_or(Value::Null)
}

/// `/d` with two folders and three files, one of them named with a leading space, and a home folder with a letter.
fn tree() -> FakeDirectories {
    FakeDirectories::new()
        .standard_folder(StandardFolder::Home, "/home/u")
        .file("/home/u/Letters/aunt.txt")
        .folder("/d/drafts")
        .folder("/d/Chapters")
        .file("/d/drafts/old.docx")
        .file("/d/ report.docx")
        .file("/d/report.docx")
}

/// A chooser on a dialog host over [`tree`], its jobs run at the start of every frame. Each click's frames run two
/// passes, and only the first has the input.
struct Chooser {
    host: Rc<RefCell<DialogHost>>,
    fake: Arc<FakeDirectories>,
    fixture: Fixture,
    twice: Rc<Cell<bool>>,
    /// Where the chooser puts a press of one of the request's actions.
    pressed: Arc<Mutex<Option<PickedAction>>>,
}

impl Chooser {
    fn open(request: PickRequest) -> Self {
        Self::open_over(tree(), request)
    }

    /// A chooser for `request` over the folders of `tree`.
    fn open_over(tree: FakeDirectories, request: PickRequest) -> Self {
        let fake = Arc::new(tree);
        let jobs = Arc::new(ManualJobs::new());
        let cache = FolderCache::new(fake.clone(), jobs.clone(), Wake::none());
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let chooser = FileChooser::new(request, None, cache);
        let pressed = chooser.pressed_slot();
        host.borrow_mut().open(chooser);
        let twice = Rc::new(Cell::new(false));
        let (shown, rerun) = (host.clone(), twice.clone());
        let mut fixture = Fixture::new(move |ui| {
            jobs.run_all();
            shown.borrow_mut().run(ui);
            if rerun.get() && ui.ctx().current_pass_index() == 0 {
                ui.ctx().request_discard("the chooser's pass runs twice");
            }
        });
        fixture.idle(10);
        let chooser = Chooser { host, fake, fixture, twice, pressed };
        assert_eq!(chooser.field("listed"), Value::Bool(true), "the folder is listed");
        chooser
    }

    fn field(&self, name: &str) -> Value {
        fields(&self.host).get(name).cloned().unwrap_or(Value::Null)
    }

    fn click(&mut self, label: &str) {
        let target = self.fixture.by_label(label).unwrap_or_else(|| panic!("`{label}` is shown"));
        self.twice.set(true);
        self.fixture.click(&target);
        self.twice.set(false);
        self.fixture.idle(6);
    }

    /// Types `text` into the (empty) name field.
    fn type_name(&mut self, text: &str) {
        self.click("File name");
        self.fixture.type_text(text);
        self.fixture.idle(2);
    }

    /// The window lost the focus and has it back: the listing is read again.
    fn refocus(&mut self) {
        self.fixture.frame(vec![egui::Event::WindowFocused(false)]);
        self.fixture.frame(vec![egui::Event::WindowFocused(true)]);
        self.fixture.idle(6);
    }

    fn answer(&self) -> Option<DialogResult<Answer>> {
        self.host.borrow_mut().take::<FileChooser>()
    }
}

/// The folder field's text for `child` in `dir`, joined with the platform's separator (a backslash on Windows).
fn shown(dir: &str, child: &str) -> String {
    Path::new(dir).join(child).display().to_string()
}

fn picked(path: impl AsRef<Path>) -> Option<DialogResult<Answer>> {
    Some(DialogResult::Ok(Answer::Paths(vec![path.as_ref().to_path_buf()])))
}

/// A Save's answer of `path`, from a request that offers no file types.
fn saved(path: impl AsRef<Path>) -> Option<DialogResult<Answer>> {
    Some(DialogResult::Ok(Answer::Saved { path: path.as_ref().to_path_buf(), filter: None }))
}

// WordCraft's `save_adds_the_extension_and_asks_before_replacing`, `selecting_a_file_preserves_leading_spaces`,
// `a_selected_folder_never_replaces_the_typed_save_name` and `a_removed_selected_file_keeps_its_exact_save_path`, with
// `~` and "not found". The extension is the service's policy now, so the chooser answers the name as typed.
#[trial]
fn a_typed_folder_is_entered_and_a_new_name_is_saved_as_typed() {
    // A typed folder is entered and its name used up; a new name is answered as typed.
    let mut save = Chooser::open(PickRequest::save("document").directory("/d"));
    save.type_name("drafts");
    save.click("Save");
    assert_eq!((save.field("folder"), save.field("name")), (Value::from(shown("/d", "drafts")), Value::from("")), "the typed folder opens");
    save.type_name("chapter");
    save.click("Save");
    assert_eq!(save.answer(), saved("/d/drafts/chapter"), "a new name is saved to as typed");
}

#[trial]
fn a_listed_file_is_replaced_only_after_the_question() {
    // A listed file is replaced only after the question, asked once.
    let mut replace = Chooser::open(PickRequest::save("document").directory("/d/drafts"));
    replace.type_name("old.docx");
    replace.click("Save");
    assert_eq!(replace.answer(), None, "the chooser asks before replacing");
    replace.click("Replace");
    assert_eq!(replace.answer(), saved("/d/drafts/old.docx"));
}

#[trial]
fn a_selected_file_keeps_its_exact_name_for_open_and_for_the_save_question() {
    // A selected file keeps its exact name, leading space and all, for Open and for Save's question.
    let mut open = Chooser::open(PickRequest::open("document").directory("/d"));
    open.click(" report.docx");
    open.click("Open");
    assert_eq!(open.answer(), picked("/d/ report.docx"), "Open answers the selected file, not its trimmed sibling");
    let mut save = Chooser::open(PickRequest::save("document").file_name("Draft.docx").directory("/d"));
    save.click(" report.docx");
    assert_eq!(save.field("name"), Value::from(" report.docx"), "the selected file's name fills the field");
    save.click("Save");
    assert_eq!(save.answer(), None, "Save asks before replacing the selected file");
    save.click("Replace");
    assert_eq!(save.answer(), saved("/d/ report.docx"));
}

#[trial]
fn a_removed_selected_file_keeps_its_exact_save_path() {
    // A selected file removed meanwhile still names the exact path, and nothing is asked.
    let mut removed = Chooser::open(PickRequest::save("document").file_name("Draft.docx").directory("/d"));
    removed.click(" report.docx");
    removed.fake.remove_file("/d/ report.docx");
    removed.refocus();
    removed.click("Save");
    assert_eq!(removed.answer(), saved("/d/ report.docx"), "the removed selection keeps its path, not `report.docx`");
}

#[trial]
fn a_selected_folder_is_entered_and_never_becomes_the_save_name() {
    // A selected folder is entered and never becomes the save name; once it is gone, the typed name is saved to.
    let mut folder = Chooser::open(PickRequest::save("document").file_name("chapter.docx").directory("/d"));
    folder.click("Chapters");
    assert_eq!(folder.field("name"), Value::from("chapter.docx"), "a folder leaves the name alone");
    folder.click("Save");
    assert_eq!((folder.field("folder"), folder.field("name")), (Value::from(shown("/d", "Chapters")), Value::from("chapter.docx")));
    let mut gone = Chooser::open(PickRequest::save("document").file_name("chapter.docx").directory("/d"));
    gone.click("Chapters");
    gone.fake.remove_folder("/d/Chapters");
    gone.refocus();
    gone.click("Save");
    assert_eq!(gone.answer(), saved("/d/chapter.docx"), "the removed folder is not saved over as `Chapters.docx`");
}

#[trial]
fn the_home_root_and_a_typed_path_elsewhere_open() {
    // `~` is the Home root; a typed path elsewhere is listed, then opened.
    let mut home = Chooser::open(PickRequest::open("document").directory("/d"));
    home.type_name("~/Letters/aunt.txt");
    home.click("Open");
    assert_eq!(home.answer(), picked("/home/u/Letters/aunt.txt"));
}

#[trial]
fn a_missing_name_on_open_is_refused_and_said() {
    // A missing name on Open is refused and said.
    let mut missing = Chooser::open(PickRequest::open("document").directory("/d"));
    missing.type_name("missing.docx");
    missing.click("Open");
    assert_eq!(missing.answer(), None, "nothing is answered");
    let not_found = ChooserWords::default().not_found.fill(&[("name", "missing.docx")]);
    assert!(missing.fixture.by_label(&not_found).is_some(), "the chooser says what was not found");
}

// photocraft#26064: a request's own button shows beside OK and Cancel, with the request's note; a press ends the chooser
// as a Cancel and leaves which button it was, with the name and type the chooser held.
#[trial]
fn an_action_button_ends_the_chooser_with_its_name_and_type() {
    let note = "Other file types are in Save a Copy.";
    let request = PickRequest::save("document")
        .directory("/d")
        .file_name("saveas-test.psb")
        .filter("Large Document Format", &["psb"])
        .filter("Document", &["docx"])
        .action(PickAction::new("Save a Copy…"))
        .info(note);
    let mut save = Chooser::open(request);
    assert!(save.fixture.by_label(note).is_some(), "the request's note is shown");
    save.click("Save a Copy…");
    assert_eq!(save.answer(), Some(DialogResult::Cancel), "the press ends the chooser without a file");
    let pressed = save.pressed.lock().unwrap().take();
    assert_eq!(pressed, Some(PickedAction::new(0, "saveas-test.psb", Some(0))), "the press carries the held name and type");
}

#[trial]
fn ok_and_cancel_leave_no_action_press() {
    let request = PickRequest::save("document").directory("/d").file_name("letter").action(PickAction::new("Save a Copy…"));
    let mut save = Chooser::open(request);
    save.click("Save");
    assert_eq!(save.answer(), saved("/d/letter"), "OK still answers the typed name");
    assert_eq!(save.pressed.lock().unwrap().take(), None, "OK is no action press");
    let request = PickRequest::save("document").directory("/d").file_name("letter").action(PickAction::new("Save a Copy…"));
    let mut cancelled = Chooser::open(request);
    cancelled.click("Cancel");
    assert_eq!(cancelled.answer(), Some(DialogResult::Cancel), "Cancel answers no file");
    assert_eq!(cancelled.pressed.lock().unwrap().take(), None, "Cancel is no action press");
}

// A Save starts on the type its suggested name belongs to, as the system's dialogs do: started on the first type, an
// untouched Save of `art.docx` would answer the first type and the service would rename it to `art.psb`.
#[trial]
fn a_save_starts_on_the_type_of_its_suggested_name() {
    let request = PickRequest::save("document")
        .directory("/d")
        .file_name("art.docx")
        .filter("Large Document Format", &["psb"])
        .filter("Document", &["docx"])
        .info("Other file types are in Save a Copy.");
    let mut save = Chooser::open(request);
    save.click("Save");
    let answer = Some(DialogResult::Ok(Answer::Saved { path: Path::new("/d/art.docx").to_path_buf(), filter: Some(1) }));
    assert_eq!(save.answer(), answer, "the answer names the type that lists the name's extension");
}

// A file the picked type leaves out of the list is still a file: saved over without the question, a Save that names
// it would replace it unasked, which the system's dialog such a request went to before never does.
#[trial]
fn a_file_of_another_type_is_replaced_only_after_the_question() {
    let tree = FakeDirectories::new().file("/d/art.docx").file("/d/notes.txt");
    let request = PickRequest::save("document").directory("/d").filter("Document", &["docx"]).filter("Text", &["txt"]).info("Two types.");
    let mut save = Chooser::open_over(tree, request);
    assert!(save.fixture.by_label("notes.txt").is_none(), "a file of another type is left out");
    save.type_name("notes.txt");
    save.click("Save");
    assert_eq!(save.answer(), None, "the chooser asks before replacing a file it does not show");
    save.click("Replace");
    let answer = Some(DialogResult::Ok(Answer::Saved { path: Path::new("/d/notes.txt").to_path_buf(), filter: Some(0) }));
    assert_eq!(save.answer(), answer);
}

// The listing leaves out hidden files (and, where letter case does not tell names apart, lists another spelling): a
// Save that names a file on the disk the listing does not have still replaces it, so it asks first.
#[trial]
fn a_file_the_listing_leaves_out_is_replaced_only_after_the_question() {
    let dir = craft_testkit::TempDir::new("craft-dialogs-chooser-unlisted").unwrap();
    let target = dir.path().join(".notes");
    std::fs::write(&target, b"kept").unwrap();
    let tree = FakeDirectories::new().folder(dir.path());
    let request = PickRequest::save("document").directory(dir.path()).info("One note.");
    let mut save = Chooser::open_over(tree, request);
    save.type_name(".notes");
    save.click("Save");
    assert_eq!(save.answer(), None, "the chooser asks before replacing a file the listing leaves out");
    save.click("Replace");
    assert_eq!(save.answer(), Some(DialogResult::Ok(Answer::Saved { path: target, filter: None })));
}

// A type with a compound extension lists its files, and only those: matched on the part after the last dot alone,
// `backup.tar.gz` would be left out and could not be opened.
#[trial]
fn a_compound_extension_lists_and_opens_its_files() {
    let tree = FakeDirectories::new().file("/d/backup.tar.gz").file("/d/notes.gz");
    let request = PickRequest::open("import").directory("/d").filter("Archives", &["tar.gz"]).info("Archives only.");
    let mut open = Chooser::open_over(tree, request);
    assert!(open.fixture.by_label("notes.gz").is_none(), "a file of another type is left out");
    open.click("backup.tar.gz");
    open.click("Open");
    assert_eq!(open.answer(), picked("/d/backup.tar.gz"));
}

/// No window: `pump_with(.., None::<&NoWindow>)`.
struct NoWindow;

impl HasWindowHandle for NoWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}

impl HasDisplayHandle for NoWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}

const NONE: Option<&NoWindow> = None;

// WordCraft's `no_system_dialog_falls_back_to_the_built_in_browser`: the service opens the chooser over the real
// folders, and its answer settles like a panel's.
#[trial]
fn an_unavailable_or_forced_pick_opens_the_chooser_and_settles_its_answer() {
    let dir = std::env::temp_dir().join(format!("craft-dialogs-chooser-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("report.docx"), b"x").unwrap();

    // The service lists the real folder on its own threads and wakes the app when each listing is in.
    let (woke, wakes) = std::sync::mpsc::channel();
    let wake = Wake::new(move || {
        let _ = woke.send(());
    });
    let (service, panels) = FileService::scripted(wake, [Answer::Unavailable("no portal".to_owned())]);
    let panels = Rc::new(RefCell::new(panels));
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let (pumped, shown) = (panels.clone(), host.clone());
    let mut fixture = Fixture::new(move |ui| {
        pumped.borrow_mut().pump_with(&mut shown.borrow_mut(), NONE);
        shown.borrow_mut().run(ui);
    });
    // A pass takes in the listings that are in; until the chooser is listed, the next pass waits for the next wake.
    let listed = |fixture: &mut Fixture| loop {
        fixture.idle(1);
        if fields(&host).get("listed") == Some(&Value::Bool(true)) {
            // The chooser lays out its listing in the next passes: a click reads where the controls rest.
            fixture.settle();
            return;
        }
        wakes.recv_timeout(Duration::from_secs(10)).expect("a finished listing wakes the app");
    };
    let click = |fixture: &mut Fixture, label: &str| {
        let target = fixture.by_label(label).unwrap_or_else(|| panic!("`{label}` is shown"));
        fixture.click(&target);
        fixture.idle(6);
    };

    // The panel answers Unavailable: the chooser opens with the cause, and a new name gets the suggested extension.
    let id = service.pick(PickRequest::save("document").directory(&dir).suggested_extension("docx"));
    listed(&mut fixture);
    assert!(host.borrow().is_open::<FileChooser>(), "the chooser stands in for the panel");
    assert!(fixture.by_label(&UnavailableWords::default().sentence("no portal")).is_some(), "it says why");
    click(&mut fixture, "File name");
    fixture.type_text("novel");
    click(&mut fixture, "Save");
    assert_eq!(service.take_answer(id), Some(Picked::Saved { path: dir.join("novel.docx"), file_type: None }), "the policy adds the extension");

    // A forced chooser: `report` is no listed file, so the chooser asks nothing; the policy's `report.docx` is,
    // so the service asks once.
    let id = service.pick(PickRequest::save("document").directory(&dir).suggested_extension("docx").fallback(true));
    listed(&mut fixture);
    click(&mut fixture, "File name");
    fixture.type_text("report");
    click(&mut fixture, "Save");
    assert_eq!(service.take_answer(id), None, "the Replace question waits");
    click(&mut fixture, "Replace");
    assert_eq!(service.take_answer(id), Some(Picked::Saved { path: dir.join("report.docx"), file_type: None }));

    // Cancel settles as Cancelled.
    let id = service.pick(PickRequest::open("document").directory(&dir).fallback(true));
    listed(&mut fixture);
    click(&mut fixture, "Cancel");
    assert_eq!(service.take_answer(id), Some(Picked::Cancelled));
    assert!(!host.borrow().is_open::<FileChooser>(), "the chooser closed");
    let _ = std::fs::remove_dir_all(&dir);
}

// photocraft#26064: a request with its own buttons is shown in the chooser even when the native panels could show, since
// they cannot show the buttons; a press answers Cancelled and `take_action` tells which button, once.
#[trial]
fn a_request_with_actions_opens_the_chooser_and_reports_the_press() {
    let (service, panels) = FileService::scripted(Wake::none(), []);
    let panels = Rc::new(RefCell::new(panels));
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let (pumped, shown) = (panels.clone(), host.clone());
    let mut fixture = Fixture::new(move |ui| {
        pumped.borrow_mut().pump_with(&mut shown.borrow_mut(), NONE);
        shown.borrow_mut().run(ui);
    });
    let request = PickRequest::save("document").file_name("saveas-test.psb").action(PickAction::new("Save a Copy…"));
    let id = service.pick(request);
    fixture.idle(4);
    assert!(host.borrow().is_open::<FileChooser>(), "the chooser shows the request, not a native panel");
    assert_eq!(service.take_answer(id), None, "nothing is answered yet");
    let button = fixture.by_label("Save a Copy…").expect("the request's button is shown");
    fixture.click(&button);
    fixture.idle(6);
    assert_eq!(service.take_answer(id), Some(Picked::Cancelled), "the press ends the pick without a file");
    let pressed = service.take_action(id).expect("the press is reported");
    assert_eq!((pressed.index, pressed.file_name.as_str()), (0, "saveas-test.psb"));
    assert_eq!(service.take_action(id), None, "the press is reported once");
    assert!(!host.borrow().is_open::<FileChooser>(), "the chooser closed");
}

#[trial]
fn an_empty_folder_says_there_are_no_items() {
    let fake = Arc::new(FakeDirectories::new().folder("/d/empty").folder("/d/full").file("/d/full/chapter.docx"));
    let jobs = Arc::new(ManualJobs::new());
    let folders = || FolderCache::new(fake.clone(), jobs.clone(), Wake::none());
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(FileChooser::new(PickRequest::open("document").directory("/d/empty").fallback(true), None, folders()));
    let shown = host.clone();
    let run_jobs = jobs.clone();
    let mut fixture = Fixture::new(move |ui| {
        run_jobs.run_all();
        shown.borrow_mut().run(ui);
    });
    fixture.idle(10);
    assert!(fixture.by_label("No items to show.").is_some(), "empty-state hint shown");

    // Opening another chooser replaces this one.
    host.borrow_mut().open(FileChooser::new(PickRequest::open("document").directory("/d/full").fallback(true), None, folders()));
    fixture.idle(10);
    assert!(fixture.by_label("chapter.docx").is_some(), "the file is listed");
    assert!(fixture.by_label("No items to show.").is_none(), "the hint is gone");
}
