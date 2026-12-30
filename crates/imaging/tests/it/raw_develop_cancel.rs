//! Cancel of RAW Develop asks before it drops changes to the photos (photocraft#27671).

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::ui::raw_develop::{RawDevelopEvent, RawDevelopWorkspace, RawTarget};
use craft_ui::contract::Bind;
use craft_ui::dialog::{DialogHost, DialogResult, FullWindowWorkspace as _, HostedWorkspace, WorkspaceCx};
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
        Self::over(HostedWorkspace::new(RawDevelopWorkspace::new(open(target).ask_before_cancel(ask)), Source::new()))
    }

    fn over(hosted: Hosted) -> Self {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let events = Rc::new(RefCell::new(Vec::new()));
        host.borrow_mut().open(hosted);
        let (shown, taken) = (Rc::clone(&host), Rc::clone(&events));
        let mut fixture = Fixture::new(move |ui| {
            let mut host = shown.borrow_mut();
            host.run(ui);
            let Some(hosted) = host.get_mut::<Hosted>() else { return };
            let events = hosted.take_events();
            // The app accepts an OK it still holds just as it hears that the changes are cancelled.
            if events.contains(&RawDevelopEvent::StopAskingBeforeCancel) {
                hosted.answer_ok(Ok(()));
            }
            taken.borrow_mut().extend(events);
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

    /// The app shows photo `index`, developed with `settings`.
    fn show_photo(&mut self, index: usize, settings: &RawDevelopSettings) {
        let mut host = self.host.borrow_mut();
        let workspace = host.get_mut::<Hosted>().expect("the workspace is open").workspace_mut();
        workspace.show_item(index, settings.clone(), RawDevelopSettings::default(), Some(Demosaic::Ahd));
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

    let mut other = Window::new(RawTarget::OpenRaw, true);
    other.show_photo(1, &RawDevelopSettings::default());
    other.set("exposure", json!(1.0));
    other.show_photo(0, &RawDevelopSettings::default());
    other.click(Role::BUTTON, "Cancel");
    assert!(other.asks(), "the photo shown before was edited");
}

#[trial]
fn looking_at_another_photo_is_no_change_and_an_edit_of_it_is() {
    // The app knows a photo's settings and demosaic only once it shows it.
    let saved = RawDevelopSettings { contrast: 20.0, ..Default::default() };
    let mut looked = Window::new(RawTarget::OpenRaw, true);
    looked.show_photo(1, &saved);
    looked.show_photo(0, &RawDevelopSettings::default());
    looked.click(Role::BUTTON, "Cancel");
    assert!(looked.cancelled(), "nothing was edited");

    // Edited before it was ever shown; the shown photo goes back to what it was.
    let mut edited = Window::new(RawTarget::OpenRaw, true);
    edited.set("selectAll", json!(true));
    edited.set("exposure", json!(1.0));
    edited.show_photo(1, &RawDevelopSettings { exposure: 1.0, ..Default::default() });
    edited.show_photo(0, &RawDevelopSettings::default());
    edited.click(Role::BUTTON, "Cancel");
    assert!(edited.asks(), "an edit made before the photo was shown stays a change");
}

#[trial]
fn an_edit_of_a_photo_not_yet_shown_counts_alone_and_no_more_once_it_is_undone() {
    // The app has the edit made beside the first photo, and what the photo came with.
    let loaded = RawDevelopSettings { exposure: 1.0, contrast: 20.0, ..Default::default() };
    for (exposure, asks) in [(0.0, false), (1.0, true), (2.0, true)] {
        let mut window = Window::new(RawTarget::OpenRaw, true);
        window.set("selectAll", json!(true));
        window.set("exposure", json!(1.0));
        window.show_photo(1, &loaded);
        window.set("exposure", json!(exposure));
        window.show_photo(0, &RawDevelopSettings::default());
        window.click(Role::BUTTON, "Cancel");
        assert_eq!(window.asks(), asks, "exposure {exposure}: what was loaded is no change");
    }

    // A field the photo came with, changed only after it was shown.
    let mut later = Window::new(RawTarget::OpenRaw, true);
    later.set("selectAll", json!(true));
    later.set("exposure", json!(1.0));
    later.show_photo(1, &loaded);
    later.set("exposure", json!(0.0));
    later.set("contrast", json!(0.0));
    later.show_photo(0, &RawDevelopSettings::default());
    later.click(Role::BUTTON, "Cancel");
    assert!(later.asks(), "the loaded contrast was changed");
}

#[trial]
fn yes_cancels_whatever_the_app_answers_to_a_done_it_still_holds() {
    let workspace = RawDevelopWorkspace::new(open(RawTarget::OpenRaw).ask_before_cancel(true));
    let mut window = Window::over(HostedWorkspace::new(workspace, Source::new()).held_ok());
    window.set("exposure", json!(1.0));
    window.click(Role::BUTTON, "Done");
    assert!(window.is_open(), "Done waits for the app");
    window.click(Role::BUTTON, "Cancel");
    window.click(Role::CHECK_BOX, "Don't show again");
    window.click(Role::BUTTON, "Yes");
    assert!(window.cancelled(), "the user cancelled before the app's answer came");
}

#[trial]
fn a_window_that_keeps_its_own_open_state_asks_too() {
    let workspace = RefCell::new(RawDevelopWorkspace::new(open(RawTarget::OpenRaw).ask_before_cancel(true)));
    let workspace = Rc::new(workspace);
    let answer = Rc::new(RefCell::new(None));
    let (shown, given, source) = (Rc::clone(&workspace), Rc::clone(&answer), Source::new());
    let mut fixture = Fixture::new(move |ui| {
        let pass = shown.borrow_mut().show(ui, WorkspaceCx::new(&*source, Bind::kept()));
        if let Some(result) = pass.result {
            *given.borrow_mut() = Some(result);
        }
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(6);
    let source = Source::new();
    workspace.borrow_mut().set_json_field(fixture.ctx(), &*source, "exposure", json!(1.0)).expect("the field is set");
    fixture.idle(2);
    focus_canvas(&mut fixture);
    let button = |fixture: &Fixture, name: &str| {
        let tree = fixture.tree();
        fixture.by_role(Role::BUTTON).into_iter().find(|target| tree.name_of(target.node) == Some(name))
    };
    // Long enough for the fade of a window that closes.
    fixture.key(Key::Escape, Modifiers::NONE).idle(40);
    let yes = button(&fixture, "Yes").expect("Escape asks");
    assert!(answer.borrow().is_none());
    fixture.click(&yes).idle(40);
    assert!(matches!(*answer.borrow(), Some(DialogResult::Cancel)), "Yes cancels");
    assert!(button(&fixture, "Cancel").is_none(), "and the window is closed");
}

#[trial]
fn a_window_shown_on_after_yes_reports_its_cancel_once() {
    for skip in [false, true] {
        let workspace = Rc::new(RefCell::new(RawDevelopWorkspace::new(open(RawTarget::OpenRaw).ask_before_cancel(true))));
        let cancels = Rc::new(RefCell::new(0));
        let (shown, counted, source) = (Rc::clone(&workspace), Rc::clone(&cancels), Source::new());
        let mut fixture = Fixture::new(move |ui| {
            let pass = shown.borrow_mut().show(ui, WorkspaceCx::new(&*source, Bind::kept()));
            *counted.borrow_mut() += usize::from(matches!(pass.result, Some(DialogResult::Cancel)));
        });
        fixture.room(Vec2::new(1400.0, 1000.0));
        fixture.idle(6);
        let source = Source::new();
        workspace.borrow_mut().set_json_field(fixture.ctx(), &*source, "exposure", json!(1.0)).expect("the field is set");
        fixture.idle(2);
        focus_canvas(&mut fixture);
        fixture.key(Key::Escape, Modifiers::NONE).idle(40);
        for (role, name) in [(Role::CHECK_BOX, "Don't show again"), (Role::BUTTON, "Yes")] {
            if role == Role::CHECK_BOX && !skip {
                continue;
            }
            let tree = fixture.tree();
            let target = fixture.by_role(role).into_iter().find(|target| tree.name_of(target.node) == Some(name)).expect(name);
            fixture.click(&target).idle(4);
        }
        fixture.idle(40);
        assert_eq!(*cancels.borrow(), 1, "don't show again: {skip}");
    }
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
