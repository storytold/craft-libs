//! Cancel of RAW Develop asks before it drops changes to the photos (photocraft#27671).

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::ui::raw_develop::{RawDevelopEvent, RawDevelopWorkspace, RawTarget};
use craft_ui::dialog::{DialogHost, DialogResult, FullWindowWorkspace as _, HostedWorkspace};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use serde_json::{Value, json};

use super::raw_develop::{Hosted, Source, focus_canvas, open};

const QUESTION: &str = "Cancel Changes";

/// Two raws being opened, by an app that takes the events after each pass.
struct Window {
    host: Rc<RefCell<DialogHost>>,
    events: Rc<RefCell<Vec<RawDevelopEvent>>>,
    fixture: Fixture,
}

impl Window {
    fn new(target: RawTarget, ask: bool) -> Self {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let events = Rc::new(RefCell::new(Vec::new()));
        host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open(target).ask_before_cancel(ask)), Source::new()));
        let (shown, taken) = (Rc::clone(&host), Rc::clone(&events));
        let mut fixture = Fixture::new(move |ui| {
            let mut host = shown.borrow_mut();
            host.run(ui);
            taken.borrow_mut().extend(host.get_mut::<Hosted>().map(Hosted::take_events).unwrap_or_default());
        });
        fixture.room(Vec2::new(1400.0, 1000.0));
        fixture.idle(6);
        Window { host, events, fixture }
    }

    fn set(&mut self, field: &str, value: Value) {
        let ctx = self.fixture.ctx().clone();
        let mut host = self.host.borrow_mut();
        let hosted = host.get_mut::<Hosted>().expect("the workspace is open");
        let source = hosted.source().clone();
        hosted.workspace_mut().set_json_field(&ctx, &*source, field, value).expect("the field is set");
        drop(host);
        self.fixture.idle(2);
    }

    fn fields(&self) -> Value {
        let mut host = self.host.borrow_mut();
        let hosted = host.get_mut::<Hosted>().expect("the workspace is open");
        let mut fields = hosted.workspace().json_fields(&**hosted.source()).expect("fields");
        fields["pointerReadout"] = Value::Null;
        fields
    }

    fn click(&mut self, role: Role, name: &str) {
        let tree = self.fixture.tree();
        let target = self.fixture.by_role(role).into_iter().find(|target| tree.name_of(target.node) == Some(name));
        self.fixture.click(&target.unwrap_or_else(|| panic!("no {role:?} named {name}"))).idle(4);
    }

    fn asks(&self) -> bool {
        let tree = self.fixture.tree();
        tree.keys().into_iter().any(|key| tree.name_of(key) == Some(QUESTION))
    }

    fn is_open(&self) -> bool {
        self.host.borrow().get::<Hosted>().is_some()
    }

    fn cancelled(&self) -> bool {
        !self.is_open() && matches!(self.host.borrow_mut().take::<Hosted>(), Some(DialogResult::Cancel))
    }
}

#[trial]
fn cancel_and_escape_ask_when_a_photo_was_changed_and_no_keeps_everything() {
    let mut window = Window::new(RawTarget::OpenRaw, true);
    window.set("selectAll", json!(true));
    window.set("exposure", json!(1.0));
    window.set("rating", json!(4));
    let before = window.fields();
    window.click(Role::BUTTON, "Cancel");
    assert!(window.asks() && window.is_open(), "Cancel asks");
    window.click(Role::BUTTON, "No");
    assert!(!window.asks() && window.is_open(), "No returns to the window");
    assert_eq!(window.fields(), before, "with every edit, mark and the selection");

    focus_canvas(&mut window.fixture);
    window.fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert!(window.asks() && window.is_open(), "Escape asks as Cancel does");
    window.fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert!(!window.asks() && window.is_open(), "a second Escape closes the question, not the window");

    window.click(Role::BUTTON, "Cancel");
    window.click(Role::BUTTON, "Yes");
    assert!(window.cancelled(), "Yes cancels");
}

#[trial]
fn a_change_of_another_photo_or_of_the_stars_asks_and_an_undone_edit_does_not() {
    let mut rated = Window::new(RawTarget::OpenRaw, true);
    rated.set("rating", json!(2));
    rated.click(Role::BUTTON, "Cancel");
    assert!(rated.asks(), "stars given are not dropped without a question");

    let mut undone = Window::new(RawTarget::OpenRaw, true);
    undone.set("selectAll", json!(true));
    undone.set("exposure", json!(1.0));
    undone.set("undo", json!(true));
    undone.click(Role::BUTTON, "Cancel");
    assert!(undone.cancelled(), "nothing is changed any more, so nothing is asked");
}

#[trial]
fn dont_show_again_reaches_the_app_only_with_yes() {
    let mut window = Window::new(RawTarget::OpenRaw, true);
    window.set("exposure", json!(1.0));
    for (answer, stops) in [("No", false), ("Yes", true)] {
        window.events.borrow_mut().clear();
        window.click(Role::BUTTON, "Cancel");
        window.click(Role::CHECK_BOX, "Don't show again");
        window.click(Role::BUTTON, answer);
        let told = window.events.borrow().iter().filter(|event| **event == RawDevelopEvent::StopAskingBeforeCancel).count();
        assert_eq!(told, usize::from(stops), "{answer}");
    }
    assert!(window.cancelled(), "the window closes with that Yes too");
}

#[trial]
fn the_filter_and_an_app_that_does_not_ask_cancel_at_once() {
    for (target, ask) in [(RawTarget::Filter, true), (RawTarget::OpenRaw, false)] {
        let mut window = Window::new(target, ask);
        window.set("exposure", json!(1.0));
        window.click(Role::BUTTON, "Cancel");
        assert!(window.cancelled(), "{target:?}: Cancel closes at once");
    }
}
