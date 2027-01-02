//! Load 3D LUT… asks the host's file service for a LUT when its row is clicked in the open list.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{CancelReason, EditEvent};
use craft_color_ui::ui::{LutChoice, LutPicker};
use craft_host::{AppInfo, Host, InlineJobs, Picked, ScriptedFiles};
use craft_ui::contract::{Bind, Props as _, Role, Show};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, vec2};

/// A mouse click on a row reaches the picker as a set, not a commit: the click must still ask for the file, and
/// leave the choice as it was.
#[trial]
fn clicking_load_3d_lut_asks_for_the_file() {
    let files = Arc::new(ScriptedFiles::held());
    let value = Rc::new(RefCell::new(LutChoice::None));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LutPicker::new(Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    fixture.host(Arc::new(Host::builder(AppInfo { id: "test", name: "Test", version: "1.0" }).files(files.clone()).build()));
    fixture.room(vec2(400.0, 300.0)).settle();
    assert!(files.requests().is_empty(), "nothing is asked before the click");

    let select = fixture.by_label("3D LUT File").expect("the select");
    fixture.click(&select);
    let row = fixture.by_label("Load 3D LUT…").expect("the open list has the Load row");
    fixture.click(&row);
    fixture.settle().idle(2);

    let requests = files.requests();
    assert_eq!(requests.len(), 1, "one click, one request");
    assert_eq!(requests[0].purpose, "lut");
    assert_eq!(*value.borrow(), LutChoice::None, "the choice stays until the app embeds the LUT");
}

/// Escape on the open list puts the value back: the picker reports the cancel of the preview the keys showed, so the
/// app can drop it.
#[trial]
fn escape_on_the_open_list_reports_the_cancel_of_a_previewed_pick() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| {
        let out = LutPicker::new(Bind::given(LutChoice::None)).show(ui);
        recorded.borrow_mut().extend(out.edit.events.iter().cloned());
    });
    fixture.room(vec2(400.0, 300.0)).settle();

    let select = fixture.by_label("3D LUT File").expect("the select");
    fixture.click(&select);
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert!(events.borrow().iter().any(|e| matches!(e, EditEvent::Update { .. })), "the key previews a LUT");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(events.borrow().iter().any(|e| matches!(e, EditEvent::Cancel { reason: CancelReason::Escape, .. })), "Escape cancels it");
}

/// Load 3D LUT… picked after a key previewed another LUT keeps the value: the preview's gesture ends, and the file is
/// still asked for.
#[trial]
fn load_after_a_previewed_pick_ends_the_preview_and_asks_for_the_file() {
    let files = Arc::new(ScriptedFiles::held());
    let events = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| {
        let out = LutPicker::new(Bind::given(LutChoice::None)).show(ui);
        recorded.borrow_mut().extend(out.edit.events.iter().cloned());
    });
    fixture.host(Arc::new(Host::builder(AppInfo { id: "test", name: "Test", version: "1.0" }).files(files.clone()).build()));
    fixture.room(vec2(400.0, 300.0)).settle();

    let select = fixture.by_label("3D LUT File").expect("the select");
    fixture.click(&select);
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    let row = fixture.by_label("Load 3D LUT…").expect("the open list has the Load row");
    fixture.click(&row);
    fixture.settle().idle(2);

    assert_eq!(files.requests().len(), 1, "the file is asked for");
    let events = events.borrow();
    assert!(events.iter().any(|e| matches!(e, EditEvent::Begin { .. })), "the key began a preview");
    assert!(events.iter().any(|e| matches!(e, EditEvent::Cancel { .. })), "Load ends it");
}

#[trial]
fn load_prompt_is_the_empty_face_and_a_selected_lut_can_be_cleared() {
    let value = Rc::new(RefCell::new(LutChoice::None));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LutPicker::new(Bind::bound(&mut *held.borrow_mut())).load_prompt().show(ui);
    });
    fixture.room(vec2(500.0, 650.0)).settle();
    assert!(fixture.texts().iter().any(|run| run.text == "Load 3D LUT…"), "the empty face prompts to load");

    let select = fixture.by_label("3D LUT File").expect("the select");
    fixture.click(&select).settle();
    let load = fixture.by_label("Load 3D LUT…").expect("the open list has the Load row");
    let warm = fixture.by_label("Warm Filter").expect("the open list has the first preset");
    assert!(load.center().y < warm.center().y);
    fixture.click(&warm).settle();
    assert_eq!(*value.borrow(), LutChoice::Builtin("warm"));
    assert!(fixture.texts().iter().any(|run| run.text == "Warm Filter"), "the face shows the chosen LUT");

    let select = fixture.by_label("3D LUT File").expect("the select");
    fixture.click(&select).settle();
    let list = fixture.by_role(Role::LIST_BOX).first().expect("the reopened list").center();
    fixture.frame(vec![pointer::moved(list)]);
    for _ in 0..3 {
        fixture.frame(vec![pointer::wheel(-120.0)]);
    }
    fixture.settle();
    assert_eq!(*value.borrow(), LutChoice::Builtin("warm"), "scrolling the open list keeps the selected LUT");
    let clear = fixture.by_label("None").expect("the open list can clear the choice");
    fixture.click(&clear).settle();
    assert_eq!(*value.borrow(), LutChoice::None);
    assert!(fixture.texts().iter().any(|run| run.text == "Load 3D LUT…"), "clearing restores the load prompt");
}

#[trial]
fn keyboard_clear_stays_available_until_the_pick_is_confirmed_or_cancelled() {
    let value = Rc::new(RefCell::new(LutChoice::Builtin("warm")));
    let held = Rc::clone(&value);
    let edits = Rc::new(RefCell::new(Vec::new()));
    let reported = Rc::clone(&edits);
    let mut fixture = Fixture::new(move |ui| {
        let out = LutPicker::new(Bind::bound(&mut *held.borrow_mut())).load_prompt().show(ui);
        reported.borrow_mut().extend(out.edit.events.iter().cloned());
    });
    fixture.room(vec2(500.0, 650.0)).settle();

    let open = |fixture: &mut Fixture| {
        let select = fixture.by_label("3D LUT File").expect("the select");
        fixture.click(&select).settle();
    };
    let preview_clear = |fixture: &mut Fixture| {
        edits.borrow_mut().clear();
        let proposed = |event: &EditEvent<LutChoice>| matches!(event, EditEvent::Update { value: LutChoice::None, .. });
        for _ in 0..craft_cms::lutfile::BUILTIN.len() + 2 {
            fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
            if edits.borrow().iter().any(proposed) {
                break;
            }
        }
        fixture.idle(3);
        let edits = edits.borrow();
        assert!(edits.iter().any(proposed), "keyboard navigation proposed None: {edits:?}");
        assert!(!edits.iter().any(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Set { .. })));
        assert!(!fixture.by_role(Role::LIST_BOX).is_empty(), "the list is still open before activation");
    };

    open(&mut fixture);
    preview_clear(&mut fixture);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(
        edits.borrow().iter().any(|event| matches!(event, EditEvent::Cancel { reason: CancelReason::Escape | CancelReason::Dismissed, .. })),
        "Escape cancels the preview: {:?}",
        edits.borrow()
    );
    assert_eq!(*value.borrow(), LutChoice::Builtin("warm"), "Escape restores the original preset");

    open(&mut fixture);
    preview_clear(&mut fixture);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(edits.borrow().iter().any(|event| matches!(event, EditEvent::Commit { after: LutChoice::None, .. })));
    assert_eq!(*value.borrow(), LutChoice::None, "Enter commits the keyboard clear");
    assert!(fixture.texts().iter().any(|run| run.text == "Load 3D LUT…"), "the empty face prompts to load");
    open(&mut fixture);
    assert!(fixture.by_label("None").is_none(), "an empty picker has no clear row");
}

#[trial]
fn loading_a_lut_ends_the_keyboard_preview_without_changing_the_choice() {
    let files = Arc::new(ScriptedFiles::held());
    let value = Rc::new(RefCell::new(LutChoice::Builtin("warm")));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LutPicker::new(Bind::bound(&mut *held.borrow_mut())).load_prompt().show(ui);
    });
    fixture.host(Arc::new(Host::builder(AppInfo { id: "test", name: "Test", version: "1.0" }).files(files.clone()).build()));
    fixture.room(vec2(500.0, 650.0)).settle();
    let select = fixture.by_label("3D LUT File").expect("the select");
    fixture.click(&select).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), LutChoice::Builtin("cool"), "the keyboard preview reached the next preset");
    assert!(files.requests().is_empty());

    let load = fixture.by_label("Load 3D LUT…").expect("the open list has the Load row");
    fixture.click(&load).settle().idle(2);
    assert_eq!(*value.borrow(), LutChoice::Builtin("warm"), "Load restores the choice that opened the list");
    let requests = files.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].purpose, "lut");
}

/// A 2³ identity `.cube` whose input range line the parse folds into the domain.
const WIDE: &str = "TITLE \"Wide\"\nLUT_3D_SIZE 2\nLUT_3D_INPUT_RANGE 0 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";

/// What a load reports: whether the parse succeeded, and the bytes.
type Reported = (Option<bool>, Option<Vec<u8>>);

/// What one Load 3D LUT… through `files` reports.
fn load(files: ScriptedFiles) -> Reported {
    let files = Arc::new(files);
    let seen: Rc<RefCell<Reported>> = Rc::default();
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let shown = LutPicker::new(Bind::given(LutChoice::None)).label("3D LUT File").show(ui);
        if let Some(loaded) = &shown.loaded {
            *out.borrow_mut() = (Some(loaded.is_ok()), shown.loaded_bytes.as_deref().cloned());
        }
    });
    let host = Host::builder(AppInfo { id: "test", name: "Test", version: "1.0" }).files(files.clone()).jobs(Arc::new(InlineJobs)).build();
    fixture.host(Arc::new(host));
    fixture.settle();
    // Open the field and go up from None to Load 3D LUT…, as the keyboard does.
    let field = *fixture.by_role(Role::COMBO_BOX).first().expect("the picker's field");
    fixture.click(&field);
    fixture.key(Key::ArrowUp, Modifiers::NONE);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(10);
    assert_eq!(files.requests().len(), 1, "Load 3D LUT… asked for one file");
    seen.take()
}

/// The app gets the file as it was read, from a browser's contents and from a path, so it can hand its own
/// reader the input range line instead of a re-written domain. A file the parse refuses still comes back as read (the
/// app's reader may take it); a file that cannot be read has no bytes.
#[trial]
fn a_loaded_lut_comes_back_with_the_bytes_it_was_read_from() {
    let contents = ScriptedFiles::answering([Picked::Contents(vec![("wide.cube".into(), WIDE.as_bytes().to_vec())])]);
    assert_eq!(load(contents), (Some(true), Some(WIDE.as_bytes().to_vec())), "a browser's contents");
    let path = PathBuf::from("/luts/wide.cube");
    let on_disk = ScriptedFiles::answering([Picked::Paths(vec![path.clone()])]).with_file(&path, WIDE.as_bytes().to_vec());
    assert_eq!(load(on_disk), (Some(true), Some(WIDE.as_bytes().to_vec())), "a file on disk");
    let broken = b"LUT_3D_SIZE 2\n0 0 0\n".to_vec();
    let unparsed = ScriptedFiles::answering([Picked::Contents(vec![("broken.cube".into(), broken.clone())])]);
    assert_eq!(load(unparsed), (Some(false), Some(broken)), "a file that reads but does not parse still comes back as read");
    let missing = ScriptedFiles::answering([Picked::Paths(vec![PathBuf::from("/luts/gone.cube")])]);
    assert_eq!(load(missing), (Some(false), None), "an unreadable file: an error and no bytes");
    let failed = ScriptedFiles::answering([Picked::Failed("gone.cube could not be read".into())]);
    assert_eq!(load(failed), (Some(false), None), "a file the browser could not read: an error and no bytes");
    assert_eq!(load(ScriptedFiles::answering([Picked::Cancelled])), (None, None), "a cancelled picker reports nothing");
}
