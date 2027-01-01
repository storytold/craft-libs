//! A plug-in's panel on screen.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_plugin_ui::ui::PluginPanel;
use craft_plugin_ui::{FileRequest, PanelEvent, PanelState};
use craft_ui::contract::Role;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, vec2};
use serde_json::{Value, json};

/// A panel over a state the trial changes.
struct Rig {
    fixture: Fixture,
    state: Rc<RefCell<PanelState>>,
    events: Rc<RefCell<Vec<PanelEvent>>>,
    file: Rc<RefCell<Option<FileRequest>>>,
    /// What the plug-in's commands act on.
    target: Rc<Cell<u32>>,
    /// Which installation of the plug-in the panel is for.
    install: Rc<Cell<u32>>,
    files: Rc<Cell<bool>>,
}

impl Rig {
    fn new(items: Value) -> Self {
        let mut state = PanelState::default();
        state.answer(json!({ "items": items })).unwrap();
        let state = Rc::new(RefCell::new(state));
        let (events, file) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(None)));
        let (target, install, files) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)), Rc::new(Cell::new(true)));
        let (shown, seen, asked) = (state.clone(), events.clone(), file.clone());
        let (acts_on, installed, can_pick) = (target.clone(), install.clone(), files.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut state = shown.borrow_mut();
            let panel = PluginPanel::new(("org.example.grid", installed.get()), &mut state).edit_target(acts_on.get()).files(can_pick.get());
            let out = panel.show(ui);
            seen.borrow_mut().extend(out.events);
            if out.file.is_some() {
                *asked.borrow_mut() = out.file;
            }
        });
        fixture.room(vec2(320.0, 480.0)).settle();
        Rig { fixture, state, events, file, target, install, files }
    }

    #[track_caller]
    fn find(&self, label: &str) -> Target {
        self.fixture.by_label(label).unwrap_or_else(|| panic!("nothing is named `{label}`"))
    }

    fn has(&self, label: &str) -> bool {
        self.fixture.by_label(label).is_some()
    }

    #[track_caller]
    fn click(&mut self, label: &str) {
        let target = self.find(label);
        self.fixture.click(&target).settle();
    }

    /// Types `text` into the field `label` in place of what it has, without committing it.
    #[track_caller]
    fn draft(&mut self, label: &str, text: &str) {
        self.click(label);
        self.fixture.key(Key::A, Modifiers::COMMAND).type_text(text).settle();
    }

    #[track_caller]
    fn enter(&mut self, label: &str, text: &str) {
        self.draft(label, text);
        self.fixture.key(Key::Enter, Modifiers::NONE).settle();
    }

    /// Presses the slider and moves it to its far end without letting go.
    fn hold_slider(&mut self) {
        let slider = self.fixture.by_role(Role::SLIDER).into_iter().next().expect("a slider");
        self.fixture.drag_hold_at(slider.rect.center(), vec2(slider.rect.width(), 0.0));
    }

    fn release(&mut self) {
        let slider = self.fixture.by_role(Role::SLIDER).into_iter().next().expect("a slider");
        let at = slider.rect.center() + vec2(slider.rect.width(), 0.0);
        self.fixture.release_at(at).settle();
    }

    /// The events since the last call.
    fn events(&self) -> Vec<Value> {
        self.events.borrow_mut().drain(..).map(|event| event.to_json()).collect()
    }

    fn value(&self, id: &str) -> Value {
        self.state.borrow().values().get(id).cloned().unwrap_or(Value::Null)
    }
}

fn change(target: &str, value: Value) -> Value {
    json!({ "type": "change", "target": target, "value": value })
}

#[trial]
fn controls_report_what_the_person_did() {
    let mut rig = Rig::new(json!([
        { "type": "button", "id": "go", "label": "Go" },
        { "type": "button", "id": "off", "label": "Off", "enabled": false },
        { "type": "bool", "id": "outline", "label": "Outline" },
        { "type": "string", "id": "title", "label": "Title" },
        { "type": "dial", "id": "unknown", "label": "Unknown" },
    ]));
    rig.click("Go");
    rig.click("Off");
    rig.click("Outline");
    rig.draft("Title", "Poster");
    assert_eq!(rig.events(), [json!({ "type": "click", "target": "go" }), change("outline", json!(true))], "a text waits for its commit");
    rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(rig.events(), [change("title", json!("Poster"))]);
    assert_eq!((rig.value("outline"), rig.value("title")), (json!(true), json!("Poster")));
    assert!(!rig.has("Unknown"), "an item of a type the panel does not have is left out");
    rig.fixture.idle(2);
    assert_eq!(rig.events(), [] as [Value; 0], "drawing again reports nothing");
}

#[trial]
fn a_dropdown_reports_the_option_picked() {
    let mut rig = Rig::new(json!([{ "type": "choice", "id": "shape", "label": "Shape", "options": ["Square", "Circle"] }]));
    let texts = rig.fixture.texts();
    assert!(!texts.iter().any(|text| ["Mixed", "Square"].contains(&text.text.as_str())), "nothing is picked: {texts:?}");
    rig.click("Shape");
    rig.click("Circle");
    assert_eq!(rig.events(), [change("shape", json!("Circle"))]);
    rig.click("Shape");
    rig.click("Circle");
    assert_eq!(rig.events(), [] as [Value; 0], "the option it has already is no change");
}

/// The option the keys reached in an open dropdown is for the target it was reached for. Tab or Enter after a change of
/// the target, or in the pass that brings it, picks nothing, and the dropdown keeps the focus.
#[trial]
fn a_dropdown_drops_the_option_the_keys_reached_when_the_target_changes() {
    for key in [Key::Tab, Key::Enter] {
        for (changes, idle) in [(false, 1), (true, 0), (true, 1)] {
            let options = json!(["Square", "Circle", "Star"]);
            // Tab leaves the dropdown for the button.
            let mut rig = Rig::new(json!([
                { "type": "choice", "id": "shape", "label": "Shape", "options": options, "value": "Square" },
                { "type": "button", "id": "go", "label": "Go" },
            ]));
            rig.click("Shape");
            rig.fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
            assert_eq!(rig.events(), [] as [Value; 0], "an option the keys reached is not reported");
            let focus = rig.fixture.focused_stop();
            assert!(focus.is_some());
            if changes {
                rig.target.set(1);
            }
            rig.fixture.idle(idle);
            assert_eq!(rig.fixture.focused_stop(), focus);
            rig.fixture.key(key, Modifiers::NONE).settle();
            let picked = if changes { vec![] } else { vec![change("shape", json!("Circle"))] };
            assert_eq!(rig.events(), picked, "{key:?}, target changed: {changes}, passes between: {idle}");
            assert_eq!(rig.value("shape"), json!(if changes { "Square" } else { "Circle" }));
        }
    }
}

/// A typed number is brought within the bounds. The field of an `int` whose bounds hold no whole number is disabled.
#[trial]
fn a_number_field_reports_a_value_it_takes() {
    let mut rig = Rig::new(json!([
        { "type": "int", "id": "count", "label": "Count", "min": 1.2, "max": 9.8, "step": 0.25 },
        { "type": "number", "id": "size", "label": "Size", "step": 1 },
        { "type": "int", "id": "none", "label": "None", "min": 1.2, "max": 1.8 },
        { "type": "number", "id": "disabled_number", "label": "Disabled Number", "enabled": false },
        { "type": "int", "id": "disabled_int", "label": "Disabled Integer", "enabled": false },
    ]));
    rig.enter("Count", "100");
    rig.enter("Size", "3.125");
    assert_eq!(rig.events(), [change("count", json!(9)), change("size", json!(3.125))]);
    rig.click("Count");
    rig.fixture.key(Key::ArrowDown, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(rig.events(), [change("count", json!(8))], "a step below 1 still moves a whole number");
    let disabled = |label: &str| {
        let field = rig.find(label);
        rig.fixture.tree().is_disabled_key(field.node)
    };
    assert!(disabled("None") && !disabled("Size"));
    assert!(disabled("Disabled Number") && disabled("Disabled Integer"));
}

/// A typed slider value waits for Enter and keeps its precision.
#[trial]
fn a_slider_number_field_commits_the_typed_value() {
    let mut rig = Rig::new(json!([
        { "type": "number", "id": "amount", "label": "Amount", "widget": "slider", "min": 0, "max": 8, "step": 0.5, "value": 2 }
    ]));
    let field = rig.fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the number field");
    rig.fixture.click(&field).settle();
    rig.fixture.key(Key::A, Modifiers::COMMAND).type_text("1.2345").settle();
    assert!(rig.events().is_empty());
    rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(rig.events(), [change("amount", json!(1.2345))]);
}

#[trial]
fn a_slider_reports_one_value_when_it_is_released() {
    for (kind, last) in [("number", json!(7.25)), ("int", json!(7))] {
        let mut rig =
            Rig::new(json!([{ "type": kind, "id": "amount", "label": "Amount", "widget": "slider", "min": 0.25, "max": 7.25, "value": 2 }]));
        rig.hold_slider();
        assert_eq!(rig.events(), [] as [Value; 0], "{kind}: a held value is not reported");
        rig.release();
        assert_eq!(rig.events(), [change("amount", last)], "{kind}");
    }
}

/// The plug-in's commands act on the document's selection, so a held value does not outlive a change of it.
#[trial]
fn a_held_slider_value_is_dropped_when_the_target_changes() {
    let mut rig = Rig::new(json!([{ "type": "number", "id": "amount", "label": "Amount", "widget": "slider", "min": 0, "max": 8, "value": 2 }]));
    rig.hold_slider();
    rig.target.set(1);
    rig.fixture.idle(1);
    rig.release();
    assert_eq!(rig.events(), [] as [Value; 0]);
    assert_eq!(rig.value("amount"), json!(2));
}

/// A text or number that is typed and not committed is for the target and the installation it was typed for.
#[trial]
fn a_draft_is_dropped_when_the_target_or_the_plug_in_changes() {
    for (label, typed) in [("Name", "Draft"), ("Size", "3")] {
        for replaced in [false, true] {
            let mut rig = Rig::new(json!([{ "type": "string", "id": "name", "label": "Name" }, { "type": "number", "id": "size", "label": "Size" }]));
            rig.draft(label, typed);
            if replaced { &rig.install } else { &rig.target }.set(1);
            rig.fixture.idle(2);
            rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(rig.events(), [] as [Value; 0], "{label}, installed anew: {replaced}");
        }
    }
}

/// Two groups of one label fold apart, also when a folded one holds a group of that label.
#[trial]
fn groups_of_one_label_fold_apart() {
    let group = |open: bool, items: Value| json!({ "type": "group", "label": "More", "open": open, "items": items });
    let field = |id: &str| json!({ "type": "bool", "id": id, "label": id });
    let items = json!([group(false, json!([group(true, json!([field("inner")]))])), group(true, json!([field("last")]))]);
    let mut rig = Rig::new(items.clone());
    assert!(!rig.has("inner") && rig.has("last"));
    rig.click("More");
    rig.fixture.advance(1.0).settle();
    rig.state.borrow_mut().answer(json!({ "items": items })).unwrap();
    rig.fixture.idle(1).settle();
    assert!(rig.has("inner") && rig.has("last"), "the first is open now, and the others are as they were");
}

/// A fold is kept over an answer that still has the group, and forgotten with the group.
#[trial]
fn a_folded_group_stays_folded_while_the_answers_have_it() {
    let group = json!([{ "type": "group", "label": "More", "items": [{ "type": "bool", "id": "extra", "label": "Extra" }] }]);
    let mut rig = Rig::new(group.clone());
    assert!(rig.has("Extra"));
    rig.click("More");
    rig.fixture.advance(1.0).settle();
    assert!(!rig.has("Extra"), "the heading folds its items");
    for (answer, shows) in [(group.clone(), false), (json!([]), false), (group, true)] {
        rig.state.borrow_mut().answer(json!({ "items": answer })).unwrap();
        rig.fixture.idle(1).settle();
        assert_eq!(rig.has("Extra"), shows);
    }
}

/// The fields of a row share a line while they fit it, and those of a group inside it are on lines of their own.
#[trial]
fn the_fields_of_a_row_stand_side_by_side() {
    let number = |label: &str| json!({ "type": "int", "id": label, "label": label });
    let rig = Rig::new(json!([{ "type": "row", "items": [
        number("A"),
        number("B"),
        { "type": "group", "label": "Inner", "items": [number("C"), number("D")] },
    ] }]));
    let rect = |label: &str| rig.find(label).rect;
    assert!(rect("A").right() < rect("B").left() && rect("A").y_range().contains(rect("B").center().y));
    assert!(rect("C").bottom() <= rect("D").top());
}

/// Items after a folded group are the same ones whether it is folded or open: those the state has values of.
#[trial]
fn the_items_of_a_folded_group_count_as_taken() {
    let lines: Vec<Value> = (0..498).map(|_| json!({ "type": "text", "text": "Line" })).collect();
    let mut rig = Rig::new(json!([
        { "type": "group", "label": "Folded", "open": false, "items": lines },
        { "type": "button", "id": "last", "label": "Last" },
        { "type": "button", "id": "past", "label": "Past" },
    ]));
    rig.fixture.settle();
    assert!(rig.has("Last") && !rig.has("Past"));
}

#[trial]
fn a_file_item_asks_for_the_extensions_it_lists() {
    let mut rig = Rig::new(json!([{ "type": "file", "id": "data", "label": "Data…", "extensions": ["csv", "TSV", "a.b", "", "json"] }]));
    rig.files.set(false);
    rig.fixture.idle(1).settle();
    rig.click("Data…");
    assert_eq!(rig.file.borrow().as_ref(), None, "off where the app has no file dialog");
    rig.files.set(true);
    rig.fixture.idle(1).settle();
    rig.click("Data…");
    let asked = rig.file.borrow().clone().expect("a request");
    assert_eq!((asked.target.as_str(), asked.extensions), ("data", vec!["csv".to_owned(), "json".to_owned()]));
}

/// The error stands under the items, which stay.
#[trial]
fn a_failed_event_says_why_under_the_items() {
    let mut rig = Rig::new(json!([{ "type": "button", "id": "go", "label": "Go" }]));
    rig.state.borrow_mut().fail("Select a path first.");
    rig.fixture.idle(1).settle();
    assert!(rig.find("Select a path first.").rect.top() > rig.find("Go").rect.bottom());
    assert!(!rig.fixture.by_role(Role::ALERT).is_empty(), "it is announced");
}
