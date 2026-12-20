//! `RelinkDialog` through the fixture, with a fake `LinkFiles` and `ManualJobs`.

use std::cell::RefCell;
use std::io::Cursor;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use craft_browse::ui::relink::{RelinkCriterion, RelinkDialog, RelinkFlow, RelinkLayout, RelinkOptions, RelinkOutcome, RelinkRequest, RelinkRow};
use craft_docpath::links::{Candidate, FakeLinkFiles, Link, identity_of};
use craft_host::{Jobs, ManualJobs};
use craft_ui::dialog::{DialogResult, DialogStack, StackDialog as _};
use craft_ui::testing::{Fixture, pointer, trial};

const STAMP: u64 = 1;

/// The bytes of a file that is the same as every link was recorded with.
const SAME: &[u8] = b"abc";
/// The fixture room of `width` by `height` points.
fn room_of(width: f32, height: f32) -> egui::Vec2 {
    egui::vec2(width, height)
}

/// Bytes of another size, so the file is a different one.
const OTHER: &[u8] = b"abcdefghi";

struct App {
    dialog: RelinkDialog<u32>,
    stack: DialogStack,
    result: Option<DialogResult<RelinkOutcome<u32>>>,
}

/// A dialog under test: the fixture, the dialog's app and the jobs it runs on.
struct Rig {
    fx: Fixture,
    app: Rc<RefCell<App>>,
    jobs: Arc<ManualJobs>,
}

fn row(key: u32, owner: &str, stored: &str) -> RelinkRow<u32> {
    let identity = identity_of(&mut Cursor::new(SAME), SAME.len() as u64, Some(SystemTime::UNIX_EPOCH + Duration::from_secs(STAMP))).ok();
    RelinkRow::new(Link { key, name: owner.into(), stored: stored.into(), identity, page: None, embedded: false }, owner, "Media missing")
}

/// A file system with `files` (path, bytes), all modified at the stamp the links were recorded with.
fn files(files: &[(&str, &[u8])]) -> Arc<FakeLinkFiles> {
    Arc::new(files.iter().fold(FakeLinkFiles::new(), |fake, (path, bytes)| fake.with(*path, bytes, STAMP)))
}

fn rig(rows: Vec<RelinkRow<u32>>, files: &Arc<FakeLinkFiles>, folder: &str, relink_others: bool, with_jobs: bool) -> Rig {
    let jobs = Arc::new(ManualJobs::new());
    let mut options = RelinkOptions::default().relink_others(relink_others);
    if !folder.is_empty() {
        options = options.folder(folder);
    }
    if with_jobs {
        options = options.jobs(Arc::clone(&jobs) as Arc<dyn Jobs>);
    }
    let dialog = RelinkDialog::new(rows, files.clone(), options);
    let mut stack = DialogStack::default();
    stack.push(dialog.id(), None);
    let app = Rc::new(RefCell::new(App { dialog, stack, result: None }));
    let shown = Rc::clone(&app);
    let mut fx = Fixture::new(move |ui| {
        let mut app = shown.borrow_mut();
        let App { dialog, stack, result } = &mut *app;
        if let Some(answer) = dialog.show(ui, stack) {
            *result = Some(answer);
        }
    });
    fx.room(room_of(900.0, 900.0)).settle();
    Rig { fx, app, jobs }
}

impl Rig {
    fn click(&mut self, label: &str) {
        let target = self.fx.by_label(label).unwrap_or_else(|| panic!("no `{label}` on screen"));
        self.fx.click(&target);
        self.fx.settle();
    }

    fn present(&self, text: &str) -> bool {
        self.fx.by_label(text).is_some() || self.fx.texts().iter().any(|painted| painted.text == text)
    }

    /// Runs the search for the selected row and lets its hits arrive.
    fn search(&mut self) {
        self.click("Search");
        self.jobs.run_all();
        self.fx.settle();
    }

    fn done(&mut self) -> DialogResult<RelinkOutcome<u32>> {
        self.click("Done");
        self.app.borrow_mut().result.take().expect("Done answers")
    }
}

fn linked_keys(result: &DialogResult<RelinkOutcome<u32>>) -> (Vec<u32>, Vec<u32>) {
    let DialogResult::Ok(outcome) = result else { panic!("the dialog was cancelled") };
    (outcome.linked.iter().map(|(key, _)| *key).collect(), outcome.offline.clone())
}

/// A folder path is absolute only with a drive on Windows.
const DRIVE: &str = if cfg!(windows) { "D:" } else { "" };

#[trial]
fn relink_others_offers_the_rows_the_remap_fits() {
    let files =
        files(&[(&format!("{DRIVE}/T7/shoot/a.mov"), SAME), (&format!("{DRIVE}/T7/shoot/b.mov"), SAME), (&format!("{DRIVE}/T7/shoot/c.mov"), OTHER)]);
    let rows = vec![row(1, "Clip A", "C:\\shoot\\a.mov"), row(2, "Clip B", "C:\\shoot\\b.mov"), row(3, "Clip C", "C:\\shoot\\c.mov")];
    let mut rig = rig(rows, &files, &format!("{DRIVE}/T7/shoot"), true, true);
    rig.search();
    rig.click("Link");
    rig.jobs.run_all();
    rig.fx.settle();
    assert!(!rig.present("Clip B"), "the row the remap fits is linked");
    assert!(rig.present("Clip C"), "the row that fails its check stays missing");
    assert_eq!(linked_keys(&rig.done()), (vec![1, 2], vec![]));
}

/// The host's text for a tick box shows once the pointer rests on it, for the library's own boxes and for the app's.
#[trial]
fn a_tick_box_explains_itself_while_the_pointer_rests_on_it() {
    const NAME: &str = "Only files with the old name.";
    const APP: &str = "Keeps the same timecode.";
    let files = files(&[]);
    let dialog = RelinkDialog::new(
        vec![row(1, "Clip A", "C:\\shoot\\a.mov")],
        files,
        RelinkOptions::default().app_option(RelinkCriterion::new("align", "Align", false)).hint("exactName", NAME).hint("align", APP),
    );
    let mut stack = DialogStack::default();
    stack.push(dialog.id(), None);
    let app = Rc::new(RefCell::new(App { dialog, stack, result: None }));
    let shown = Rc::clone(&app);
    let mut fx = Fixture::new(move |ui| {
        let mut app = shown.borrow_mut();
        let App { dialog, stack, result } = &mut *app;
        if let Some(answer) = dialog.show(ui, stack) {
            *result = Some(answer);
        }
    });
    fx.room(room_of(900.0, 900.0)).settle();
    for (label, text) in [("Exact name matches only", NAME), ("Align", APP)] {
        let at = fx.by_label(label).unwrap_or_else(|| panic!("no `{label}` on screen")).center();
        assert!(!fx.texts().iter().any(|run| run.text == text), "no tip before the pointer rests");
        fx.frame(vec![pointer::moved(at)]);
        fx.advance(craft_ui::contract::tooltip::DELAY);
        fx.settle();
        assert!(fx.texts().iter().any(|run| run.text == text), "`{label}` shows its text");
        fx.frame(vec![pointer::moved(egui::pos2(1.0, 1.0))]);
        fx.settle();
    }
}

/// A dialog over two rows, Clip B first, started with `layout`: the fixture and the app it shows.
fn layout_rig(layout: RelinkLayout) -> (Fixture, Rc<RefCell<App>>) {
    let files = files(&[]);
    let rows = vec![row(1, "Clip B", "C:\\shoot\\b.mov"), row(2, "Clip A", "C:\\shoot\\a.mov")];
    let dialog = RelinkDialog::new(rows, files, RelinkOptions::default().layout(layout));
    let mut stack = DialogStack::default();
    stack.push(dialog.id(), None);
    let app = Rc::new(RefCell::new(App { dialog, stack, result: None }));
    let shown = Rc::clone(&app);
    let mut fx = Fixture::new(move |ui| {
        let mut app = shown.borrow_mut();
        let App { dialog, stack, result } = &mut *app;
        if let Some(answer) = dialog.show(ui, stack) {
            *result = Some(answer);
        }
    });
    fx.room(room_of(900.0, 900.0)).settle();
    (fx, app)
}

/// A host-run dialog over `rows`: the fixture and the app it shows.
fn host_rig(rows: Vec<RelinkRow<u32>>) -> (Fixture, Rc<RefCell<App>>) {
    let options = RelinkOptions::default().flow(RelinkFlow::Host).folder("/new");
    let dialog = RelinkDialog::new(rows, files(&[]), options);
    let mut stack = DialogStack::default();
    stack.push(dialog.id(), None);
    let app = Rc::new(RefCell::new(App { dialog, stack, result: None }));
    let shown = Rc::clone(&app);
    let mut fx = Fixture::new(move |ui| {
        let mut app = shown.borrow_mut();
        let App { dialog, stack, result } = &mut *app;
        if let Some(answer) = dialog.show(ui, stack) {
            *result = Some(answer);
        }
    });
    fx.room(room_of(900.0, 900.0)).settle();
    (fx, app)
}

/// In the host's flow the dialog searches, links and finishes nothing itself: each button files its action for the
/// selected row, and the rows the host gives back move the selection off a row it resolved.
#[trial]
fn a_host_run_dialog_files_each_action_and_follows_the_rows_it_is_given() {
    let (mut fx, app) = host_rig(vec![row(1, "Clip A", "/old/a.mov"), row(2, "Clip B", "/old/b.mov")]);
    assert!(fx.by_label("Done").is_none(), "there is no Done: each action applies at once");
    let search = fx.by_label("Search").expect("Search is shown");
    fx.click(&search).settle();
    let request = app.borrow_mut().dialog.take_request();
    assert!(
        matches!(&request, Some(RelinkRequest::Search { key: 1, folder, exact_names: false, .. }) if folder == "/new"),
        "Search files a search of the selected row: {request:?}"
    );

    let found = Candidate { path: "/new/a.mov".into(), ok: true, same_file: Some(true), problems: Vec::new(), identity: None, score: 0 };
    app.borrow_mut().dialog.set_candidates(vec![found], Some(0));
    fx.settle();
    let link = fx.by_label("Link").expect("Link is shown");
    fx.click(&link).settle();
    let request = app.borrow_mut().dialog.take_request();
    assert!(
        matches!(&request, Some(RelinkRequest::Link { key: 1, path, .. }) if path.as_path() == std::path::Path::new("/new/a.mov")),
        "Link files the selected candidate: {request:?}"
    );
    assert!(app.borrow().result.is_none(), "the dialog stays open after Link");

    app.borrow_mut().dialog.set_rows(vec![row(2, "Clip B", "/old/b.mov")]);
    fx.settle();
    let dialog = &app.borrow().dialog;
    assert_eq!(dialog.selected_row().map(|at| dialog.rows()[at].link.key), Some(2), "the selection moves to a row still missing");
    assert!(dialog.candidates().is_empty(), "the resolved row's candidates go with it");
}

/// The sort chosen in one dialog is in its layout after Cancel, and a dialog opened with that layout sorts by it.
#[trial]
fn the_table_layout_outlives_a_cancel_and_starts_the_next_dialog() {
    let (mut fx, app) = layout_rig(RelinkLayout::default());
    let header = fx.by_label("Clip Name").expect("the Clip Name header is shown");
    fx.click(&header).settle();
    let cancel = fx.by_label("Cancel").expect("the dialog has Cancel");
    fx.click(&cancel).settle();
    assert!(matches!(app.borrow().result, Some(DialogResult::Cancel)), "Cancel answers");
    let layout = app.borrow().dialog.layout().clone();
    assert!(layout.sort.is_some(), "the sort is kept: {layout:?}");

    let (fx, _) = layout_rig(layout);
    let top = |name: &str| fx.by_label(name).unwrap_or_else(|| panic!("{name} is shown")).rect.top();
    assert!(top("Clip A") < top("Clip B"), "the second dialog sorts by the kept layout");
}

/// In the host's flow the search ends when the host answers it: the candidates it gives (none here) replace the
/// "No candidates yet" hint with the end of the search, which is announced.
#[trial]
fn a_host_run_search_ends_when_the_host_answers_it() {
    let (mut fx, app) = host_rig(vec![row(1, "Clip A", "/old/a.mov")]);
    let hint = "No candidates yet. Search a folder or locate the file.";
    assert!(fx.by_label(hint).is_some(), "before a search the hint shows");
    let search = fx.by_label("Search").expect("Search is shown");
    fx.click(&search).settle();
    assert!(app.borrow_mut().dialog.take_request().is_some(), "Search files a search");
    app.borrow_mut().dialog.set_candidates(Vec::new(), None);
    fx.frame(Vec::new());
    let tree = fx.tree();
    let said =
        tree.with_role(craft_ui::contract::Role::STATUS).into_iter().filter_map(|node| tree.name_of(node).map(str::to_owned)).collect::<Vec<_>>();
    assert!(said.iter().any(|text| text.starts_with("No candidates found")), "the end of the search is announced: {said:?}");
    fx.settle();
    assert!(fx.by_label(hint).is_none(), "the answered search leaves the hint behind");
    assert!(fx.by_label("No candidates found").is_some(), "the empty answer says nothing was found");
}

/// In the host's flow the library's match checks are not shown, so with no checks of the app's the Match heading,
/// which would head nothing, is not shown either.
#[trial]
fn a_host_run_dialog_without_checks_shows_no_match_heading() {
    let (fx, _) = host_rig(vec![row(1, "Clip A", "/old/a.mov")]);
    assert!(fx.by_label("Match file properties").is_none(), "no heading without checks");
    let rig = rig(vec![row(1, "Clip A", "/old/a.mov")], &files(&[]), "", false, false);
    assert!(rig.fx.by_label("Match file properties").is_some(), "the dialog's own flow heads its checks");
}

/// Under a footer at the start edge (`DialogFooterLook::Start`, FilmCraft's) the host's buttons keep the dialog's own
/// order on one line, Offline All, Offline, Cancel, Locate…, Link, as production FilmCraft's Link Media stood them.
#[trial]
fn a_start_edge_footer_keeps_the_host_dialogs_order_on_one_line() {
    let options = RelinkOptions::default().flow(RelinkFlow::Host).folder("/new");
    let dialog = RelinkDialog::new(vec![row(1, "Clip A", "/old/a.mov")], files(&[]), options);
    let mut stack = DialogStack::default();
    stack.push(dialog.id(), None);
    let app = Rc::new(RefCell::new(App { dialog, stack, result: None }));
    let shown = Rc::clone(&app);
    let mut fx = Fixture::new(move |ui| {
        let mut app = shown.borrow_mut();
        let App { dialog, stack, result } = &mut *app;
        if let Some(answer) = dialog.show(ui, stack) {
            *result = Some(answer);
        }
    });
    fx.root_value(craft_ui::sections::DialogFooterLook::Start).room(room_of(900.0, 900.0)).settle();
    let rects: Vec<egui::Rect> = ["Leave All Offline", "Leave Offline", "Cancel", "Locate…", "Link"]
        .iter()
        .map(|name| fx.by_label(name).unwrap_or_else(|| panic!("{name} is shown")).rect)
        .collect();
    for pair in rects.windows(2) {
        assert!(pair[0].right() <= pair[1].left(), "the buttons stand in order from the start edge: {rects:?}");
        assert!((pair[0].center().y - pair[1].center().y).abs() < 1.0, "the buttons stand on one line: {rects:?}");
    }
}

/// A preview given its size (`RelinkOptions::preview_size`) stands exactly that size beside the candidates, not as
/// tall as the plot floor, as production FilmCraft's 192 by 108 box.
#[trial]
fn a_sized_preview_stands_its_own_size() {
    let options = RelinkOptions::default().flow(RelinkFlow::Host).folder("/new").preview_size(192, 108);
    let dialog = RelinkDialog::new(vec![row(1, "Clip A", "/old/a.mov")], files(&[]), options);
    let mut stack = DialogStack::default();
    stack.push(dialog.id(), None);
    let app = Rc::new(RefCell::new(App { dialog, stack, result: None }));
    let shown = Rc::clone(&app);
    let mut fx = Fixture::new(move |ui| {
        let mut app = shown.borrow_mut();
        let App { dialog, stack, result } = &mut *app;
        if let Some(answer) = dialog.show(ui, stack) {
            *result = Some(answer);
        }
    });
    fx.room(room_of(900.0, 900.0)).settle();
    let preview = fx.by_label("Preview").expect("the preview is shown").rect;
    assert!((preview.width() - 192.0).abs() < 1.0 && (preview.height() - 108.0).abs() < 1.0, "a 192 by 108 preview: {preview:?}");
}
