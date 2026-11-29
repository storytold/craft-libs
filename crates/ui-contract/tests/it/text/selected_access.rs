//! A `ReplaceSelectedText` request replaces the selection of an enabled text field as typing does, and reaches a
//! focused editor as typed text in its place among the frame's keys and text. A replacement through AccessKit ends a
//! field's composition. A `SetTextSelection` request selects in a field that did not have the focus.

use craft_behavior::{AccessAction, AccessData, EditorInput, MoveMods, NavMove, PartKey, PlainText, Sense, TextPos};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Input, MeasureCx, PaintUi, PartsCx, Props as _, Role, Show as _,
};
use craft_ui::primitives::{EditorLine, EditorPurpose, EditorRun, EditorState, TextKey, TextOptions};
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::StyleCx;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::accesskit::{self, ActionRequest, NodeId, TreeId};
use egui::{Event, Id, Rect, Response, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TEXT: PartKey = PartKey::new("text");
const EDITOR: PartKey = PartKey::new("editor");
const LINE: &str = "fn main";

/// One text part over a string, with `options`.
#[derive(craft_ui::contract::Component)]
struct Field<'a> {
    #[common]
    common: Common,
    value: Bind<'a, String>,
    options: TextOptions,
}

impl Component for Field<'_> {
    const ROLE: Role = Role::TEXT_INPUT;
    const INPUT: Input = Input::Text;
    type Style = PlainStyle;
    type Output = EditResponse<String>;

    fn style(_: &StyleCx<'_>, _: FieldStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 24.0)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let (shown, rect) = (cx.value().cloned().unwrap_or_default(), cx.content_rect);
        cx.text(TextKey::<String>::new(TEXT), rect, &PlainText, &shown, &self.options);
    }

    fn bind(&mut self) -> Option<BindMut<'_, String>> {
        Some(self.value.reborrow())
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<String> {
        cx.edit_response()
    }
}

/// A code editor that reports one line, `LINE`, and keeps the editor inputs that reach it.
#[derive(craft_ui::contract::Component)]
struct Editor {
    #[common]
    common: Common,
    inputs: Rc<RefCell<Vec<EditorInput>>>,
}

impl Component for Editor {
    const ROLE: Role = Role::MULTILINE_TEXT_INPUT;
    const INPUT: Input = Input::Editor;
    const KEYS: KeyUse = KeyUse::CODE;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: EditorStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(200.0, 40.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.editor(EDITOR, rect, EditorPurpose::Code);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.inputs.borrow_mut().extend(cx.editor_input());
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let positions: Vec<f32> = (0..LINE.len()).map(|at| at as f32 * 8.0).collect();
        let widths = vec![8.0; LINE.len()];
        let runs = [EditorRun::new(0..LINE.len(), false, &positions, &widths)];
        let line = Rect::from_min_size(cx.content_rect.min, egui::vec2(cx.content_rect.width(), 16.0));
        let lines = [EditorLine::new(LINE, line, line.bottom(), &runs)];
        let caret = Rect::from_min_size(line.min, egui::vec2(0.0, 16.0));
        cx.editor_state(EditorState::new(caret, &lines, TextPos::new(0, 0)));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The node `id` in the fixture's latest tree, hidden nodes included.
fn node(fixture: &Fixture, id: NodeId) -> Option<accesskit::Node> {
    fixture.tree().update().nodes.iter().find(|(at, _)| *at == id).map(|(_, node)| node.clone())
}

/// The first `TextRun` node below the node of `owner`.
fn first_run(fixture: &Fixture, owner: Id) -> NodeId {
    let owner = node(fixture, owner.accesskit_id()).expect("the owner's node");
    owner
        .children()
        .iter()
        .copied()
        .find(|child| node(fixture, *child).is_some_and(|run| run.role() == accesskit::Role::TextRun))
        .expect("a text run below the owner")
}

fn request(target: NodeId, action: AccessAction, data: Option<AccessData>) -> Vec<Event> {
    vec![Event::AccessKitActionRequest(ActionRequest { action, target_tree: TreeId::ROOT, target_node: target, data })]
}

fn text(value: &str) -> Option<AccessData> {
    Some(AccessData::Value(value.into()))
}

/// A `SetTextSelection` request for the node of `id` from character `anchor` to character `focus` of its first run.
fn select(fixture: &Fixture, id: Id, anchor: usize, focus: usize) -> Vec<Event> {
    let run = first_run(fixture, id);
    let selection = accesskit::TextSelection {
        anchor: accesskit::TextPosition { node: run, character_index: anchor },
        focus: accesskit::TextPosition { node: run, character_index: focus },
    };
    request(id.accesskit_id(), AccessAction::SetTextSelection, Some(AccessData::SetTextSelection(selection)))
}

/// A text field over `"Before"` with `options`, enabled or read-only, with its value and the id of its response.
fn field(options: TextOptions, read_only: bool) -> (Fixture, Rc<RefCell<String>>, Id) {
    let value = Rc::new(RefCell::new(String::from("Before")));
    let id = Rc::new(Cell::new(Id::NULL));
    let (held, seen) = (value.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut text = held.borrow_mut();
        let out =
            Field { common: Common::new(), value: Bind::bound(&mut *text), options: options.clone() }.label("Name").read_only(read_only).show(ui);
        seen.set(out.response.id);
    });
    fixture.settle();
    (fixture, value, id.get())
}

/// An editor, enabled or read-only, with the inputs that reach it and the id of its response.
fn editor(read_only: bool) -> (Fixture, Rc<RefCell<Vec<EditorInput>>>, Id) {
    let inputs = Rc::new(RefCell::new(Vec::new()));
    let id = Rc::new(Cell::new(Id::NULL));
    let (kept, at) = (inputs.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let response = Editor { common: Common::new(), inputs: kept.clone() }.label("Source").read_only(read_only).show(ui);
        at.set(response.id);
    });
    fixture.settle();
    (fixture, inputs, id.get())
}

#[trial]
fn replace_selected_text_replaces_an_enabled_fields_selection_as_typing_does() {
    let cases = [
        ("plain", TextOptions::default(), "XY", "BXYore"),
        ("past the limit", TextOptions { limit: Some(7), ..TextOptions::default() }, "XYZW", "BXYZWor"),
        ("a line break in one line", TextOptions::default(), "X\nY", "BX Yore"),
    ];
    let mut wrong = Vec::new();
    for (what, options, insert, expected) in cases {
        let (mut fixture, value, id) = field(options, false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, id, 1, 3);
        fixture.frame(events).settle();
        let selected = fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
        assert_eq!(selected, Some((1, 3)), "{what}: the focused field took the selection");
        fixture.frame(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text(insert))).settle();
        if *value.borrow() != expected {
            wrong.push(format!("{what}: {insert:?} over characters 1 to 3 left {:?}, not {expected:?}", value.borrow()));
        }
    }
    // Requests of one frame apply in their order: each replacement goes over the selection the request before it set.
    // A selection's characters are those of the text AccessKit last read, so an earlier replacement shifts them.
    for (first, expected) in [("X", "BXoYe"), ("XYZ", "BXYZoYe"), ("\u{c9}\u{c9}", "B\u{c9}\u{c9}oYe")] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let mut events = select(&fixture, id, 1, 3);
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text(first)));
        events.extend(select(&fixture, id, 4, 5));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
        fixture.frame(events).settle();
        if *value.borrow() != expected {
            wrong.push(format!("{first:?} then \"Y\" over the reported \"r\" in one frame left {:?}, not {expected:?}", value.borrow()));
        }
    }
    assert!(wrong.is_empty(), "ReplaceSelectedText replaces the field's selection: {wrong:#?}");
}

#[trial]
fn an_ime_commit_before_a_selection_request_applies_at_the_earlier_selection() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, id, 1, 3);
    fixture.frame(events).settle();
    let mut events = vec![Event::Ime(egui::ImeEvent::Commit("ka".into()))];
    events.extend(select(&fixture, id, 4, 5));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("XY")));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "BkaoXYe", "the commit replaces the selection it was typed over, and the replacement the next one");
}

#[trial]
fn a_selection_after_an_insertion_of_a_repeated_character_keeps_its_characters() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let mut events = select(&fixture, id, 1, 1);
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("e")));
    events.extend(select(&fixture, id, 1, 2));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "BeYfore", "the second replacement goes over the reported \"e\", not the inserted one");
}

#[trial]
fn a_selection_over_shown_composing_text_keeps_its_characters_after_the_commit() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, id, 1, 1);
    fixture.frame(events).settle();
    fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "ka".into(), active_range_chars: None })]).settle();
    let mut events = vec![Event::Ime(egui::ImeEvent::Commit("ka".into()))];
    events.extend(select(&fixture, id, 6, 7));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "BkaefoYe", "the replacement goes over the \"r\" of the shown \"Bkaefore\"");
}

#[trial]
fn a_selection_keeps_out_text_inserted_at_its_end() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let mut events = select(&fixture, id, 3, 3);
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("X")));
    events.extend(select(&fixture, id, 2, 3));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "BeYXore", "the second replacement goes over the reported \"f\" only");
}

#[trial]
fn a_selection_after_composing_text_in_one_frame_keeps_its_characters() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, id, 1, 1);
    fixture.frame(events).settle();
    let mut events = vec![Event::Ime(egui::ImeEvent::Preedit { text: "ka".into(), active_range_chars: None })];
    events.extend(select(&fixture, id, 4, 5));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "BefoYe", "the replacement goes over the reported \"r\" and drops the composing text");
}

#[trial]
fn a_selection_of_shown_text_while_composing_selects_the_same_characters() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, id, 1, 1);
    fixture.frame(events).settle();
    fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "ka".into(), active_range_chars: None })]).settle();
    let events = select(&fixture, id, 4, 5);
    fixture.frame(events).settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y"))).settle();
    assert_eq!(&*value.borrow(), "BeYore", "the replacement drops the composing text and replaces the shown \"f\"");
}

#[trial]
fn set_value_maps_later_selections_only_through_its_changed_range() {
    for (sent, expected) in [("Before", "BeYore"), ("Xefore", "XeYore"), ("B\u{e9}fore", "B\u{e9}Yore"), ("AeforZ", "AeYorZ")] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let mut events = request(id.accesskit_id(), AccessAction::SetValue, text(sent));
        events.extend(select(&fixture, id, 2, 3));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), expected, "SetValue({sent:?}) preserves the reported f");
    }
}

#[trial]
fn disjoint_bound_value_edits_preserve_selected_interior_characters() {
    for (sent, anchor, focus, expected) in
        [("AeforZ", 2, 3, "AeYorZ"), ("AeforZ", 3, 2, "AeYorZ"), ("\u{e9}\u{e9}eforZ", 2, 3, "\u{e9}\u{e9}eYorZ"), ("efor", 2, 3, "eYor")]
    {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let mut events = select(&fixture, id, anchor, focus);
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
        *value.borrow_mut() = sent.into();
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), expected, "the selection follows f between disjoint edits to {sent:?}");
    }
}

#[trial]
fn a_large_bound_value_change_resets_an_interior_selection_safely() {
    for (anchor, focus) in [(100, 101), (0, 1), (1, 0), (0, 302), (302, 0)] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        *value.borrow_mut() = format!("A{}B", "x".repeat(300));
        fixture.settle();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let mut events = select(&fixture, id, anchor, focus);
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
        let changed = format!("C{}D", "x".repeat(300));
        *value.borrow_mut() = changed.clone();
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), &format!("{changed}Y"), "the bounded fallback collapses selection {anchor} to {focus}");
    }
}

#[trial]
fn a_fully_deleted_selection_stays_collapsed_after_an_insertion() {
    for (anchor, focus) in [(1, 3), (3, 1)] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let mut events = select(&fixture, id, anchor, focus);
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("")));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("X")));
        events.extend(select(&fixture, id, anchor, focus));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), "BXYore", "the deleted range stays collapsed after X in either direction");
    }
}

#[trial]
fn a_selection_after_a_committed_repeated_character_keeps_its_characters() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, id, 1, 1);
    fixture.frame(events).settle();
    let mut events = vec![Event::Ime(egui::ImeEvent::Commit("e".into()))];
    events.extend(select(&fixture, id, 1, 2));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "BeYfore", "the replacement goes over the reported \"e\", not the committed one");
}

#[trial]
fn a_scroll_request_before_a_tab_does_not_hold_the_tab() {
    let values = [Rc::new(RefCell::new(String::from("Before"))), Rc::new(RefCell::new(String::from("Other")))];
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let (held, seen) = (values.clone(), ids.clone());
    let mut fixture = Fixture::new(move |ui| {
        for ((value, id), label) in held.iter().zip(&seen).zip(["First", "Second"]) {
            let mut text = value.borrow_mut();
            let out = Field { common: Common::new(), value: Bind::bound(&mut *text), options: TextOptions::default() }.label(label).show(ui);
            id.set(out.response.id);
        }
    });
    fixture.settle();
    let (first, second) = (ids[0].get(), ids[1].get());
    fixture.frame(request(first.accesskit_id(), AccessAction::Focus, None)).settle();
    let mut events = request(first.accesskit_id(), AccessAction::ScrollIntoView, None);
    events.push(key_press(egui::Key::Tab, egui::Modifiers::NONE));
    events.push(Event::Ime(egui::ImeEvent::Commit("ka".into())));
    fixture.frame(events);
    assert_eq!(&*values[0].borrow(), "Before", "the commit after the Tab does not reach the first field");
    assert_eq!(fixture.tree().focused_key().raw(), second.accesskit_id().0, "the Tab moves the focus on");
    fixture.settle();
}

#[trial]
fn a_tab_after_a_replacement_in_one_frame_moves_focus_after_it() {
    let values = [Rc::new(RefCell::new(String::from("Before"))), Rc::new(RefCell::new(String::from("Other")))];
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let (held, seen) = (values.clone(), ids.clone());
    let mut fixture = Fixture::new(move |ui| {
        for ((value, id), label) in held.iter().zip(&seen).zip(["First", "Second"]) {
            let mut text = value.borrow_mut();
            let out = Field { common: Common::new(), value: Bind::bound(&mut *text), options: TextOptions::default() }.label(label).show(ui);
            id.set(out.response.id);
        }
    });
    fixture.settle();
    let (first, second) = (ids[0].get(), ids[1].get());
    fixture.frame(request(first.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, first, 1, 3);
    fixture.frame(events).settle();
    let mut events = request(first.accesskit_id(), AccessAction::ReplaceSelectedText, text("X"));
    events.push(key_press(egui::Key::Tab, egui::Modifiers::NONE));
    events.push(Event::Ime(egui::ImeEvent::Commit("ka".into())));
    fixture.frame(events).settle();
    assert_eq!(&*values[0].borrow(), "BXore", "the replacement applies to the first field");
    assert_eq!(fixture.tree().focused_key().raw(), second.accesskit_id().0, "Tab after the replacement moves the focus on");
    assert_eq!(&*values[1].borrow(), "Otherka", "the commit after Tab reaches the second field");
}

#[trial]
fn a_replacement_through_access_drops_the_fields_composition() {
    let preedit = Event::Ime(egui::ImeEvent::Preedit { text: "ka".to_owned(), active_range_chars: None });
    let sends = [("ReplaceSelectedText", AccessAction::ReplaceSelectedText, "XY", "BXYore"), ("SetValue", AccessAction::SetValue, "After", "After")];
    let mut wrong = Vec::new();
    for ((what, action, sent, expected), same_frame) in sends.into_iter().flat_map(|send| [false, true].map(|same_frame| (send, same_frame))) {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, id, 1, 3);
        fixture.frame(events).settle();
        let mut events = vec![preedit.clone()];
        if !same_frame {
            fixture.frame(std::mem::take(&mut events)).settle();
        }
        events.extend(request(id.accesskit_id(), action, text(sent)));
        fixture.frame(events).settle();
        let shown = node(&fixture, id.accesskit_id()).and_then(|node| node.value().map(str::to_owned));
        if *value.borrow() != expected || shown.as_deref() != Some(expected) {
            wrong.push(format!("{what}, same frame {same_frame}: the value is {:?} and the field shows {shown:?}, not {expected:?}", value.borrow()));
        }
    }
    assert!(wrong.is_empty(), "a replacement through access drops the composition: {wrong:#?}");
}

#[trial]
fn a_field_replacement_keeps_ime_commits_in_event_order_and_discards_queued_preedit() {
    for (action, sent, expected) in [(AccessAction::ReplaceSelectedText, "XY", "BkaXYore"), (AccessAction::SetValue, "After", "After")] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, id, 1, 3);
        fixture.frame(events).settle();
        let mut events = vec![Event::Ime(egui::ImeEvent::Commit("ka".into()))];
        events.extend(request(id.accesskit_id(), action, text(sent)));
        events.push(Event::Ime(egui::ImeEvent::Preedit { text: "next".into(), active_range_chars: None }));
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), expected, "the committed text precedes the replacement");
        let shown = node(&fixture, id.accesskit_id()).and_then(|node| node.value().map(str::to_owned));
        assert_eq!(shown.as_deref(), Some(expected), "queued preedit does not survive the replacement");
    }
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, id, 1, 3);
    fixture.frame(events).settle();
    let mut events = request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("XY"));
    events.push(Event::Ime(egui::ImeEvent::Commit("ka".into())));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "BXYkaore", "a later committed edit stays after the replacement");
}

#[trial]
fn a_selection_request_selects_in_a_field_without_the_focus() {
    let mut wrong = Vec::new();
    for read_only in [false, true] {
        let (mut fixture, value, id) = field(TextOptions::default(), read_only);
        assert_ne!(fixture.tree().focused_key().raw(), id.accesskit_id().0, "the field starts without the focus");
        let events = select(&fixture, id, 1, 3);
        fixture.frame(events).settle();
        let selected = fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
        if selected != Some((1, 3)) {
            wrong.push(format!("read-only {read_only}: SetTextSelection left the selection at {selected:?}"));
        }
        if fixture.tree().focused_key().raw() != id.accesskit_id().0 {
            wrong.push(format!("read-only {read_only}: the field does not have the focus"));
        }
        if *value.borrow() != "Before" {
            wrong.push(format!("read-only {read_only}: the value changed to {:?}", value.borrow()));
        }
    }
    assert!(wrong.is_empty(), "SetTextSelection selects in a field that lacked the focus: {wrong:#?}");
}

#[trial]
fn replace_selected_text_reaches_a_focused_editor_as_typed_text() {
    for read_only in [false, true] {
        let (mut fixture, inputs, id) = editor(read_only);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        assert_eq!(fixture.tree().focused_key().raw(), id.accesskit_id().0, "the editor has the focus");
        inputs.borrow_mut().clear();
        fixture.frame(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("After"))).settle();
        let typed = inputs.borrow().iter().any(|input| matches!(input, EditorInput::Text(typed) if &**typed == "After"));
        assert_eq!(typed, !read_only, "read-only {read_only}: the editor's inputs are {:?}", inputs.borrow());
    }
}

#[trial]
fn editor_access_requests_keep_their_places_among_keys_and_text() {
    let (mut fixture, inputs, id) = editor(false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    inputs.borrow_mut().clear();
    let mut events = vec![key_press(egui::Key::ArrowLeft, egui::Modifiers::NONE)];
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("XY")));
    events.push(key_press(egui::Key::ArrowRight, egui::Modifiers::NONE));
    events.extend(select(&fixture, id, 2, 4));
    events.push(Event::Text("Z".into()));
    fixture.frame(events).settle();
    assert_eq!(
        &*inputs.borrow(),
        &[
            EditorInput::Move(NavMove::Back, MoveMods::PLAIN),
            EditorInput::Text("XY".into()),
            EditorInput::Move(NavMove::Forward, MoveMods::PLAIN),
            EditorInput::select(TextPos::new(0, 2), TextPos::new(0, 4)),
            EditorInput::Text("Z".into()),
        ],
        "each access request follows the keys and text that precede it"
    );
}
