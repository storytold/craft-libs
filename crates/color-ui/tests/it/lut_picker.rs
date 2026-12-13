//! Load 3D LUT… asks the host's file service for a LUT when its row is clicked in the open list.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{CancelReason, EditEvent};
use craft_color_ui::ui::{LutChoice, LutPicker};
use craft_host::{AppInfo, Host, ScriptedFiles};
use craft_ui::contract::{Bind, Show};
use craft_ui::testing::{Fixture, trial};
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
