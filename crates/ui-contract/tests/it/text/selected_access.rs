//! A `ReplaceSelectedText` request replaces the selection of an enabled text field as typing does, and reaches a
//! focused editor as typed text in its place among the frame's keys and text. A replacement through AccessKit ends a
//! field's composition. A `SetTextSelection` request selects in a field that did not have the focus.

use craft_behavior::{AccessAction, AccessData, Codec, EditorInput, MoveMods, NavMove, NotAValue, PartKey, PlainText, Sense, TextPos};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, Input, MeasureCx, PaintUi, PartsCx, Props as _, Role, Show as _,
};
use craft_ui::primitives::{EditorLine, EditorPurpose, EditorRun, EditorState, TextKey, TextOptions};
use craft_ui::runtime::focus::KeyUse;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::style::StyleCx;
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::accesskit::{self, ActionRequest, NodeId, TreeId};
use egui::{Event, Id, Rect, Response, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TEXT: PartKey = PartKey::new("text");
const EDITOR: PartKey = PartKey::new("editor");
const LINE: &str = "fn main";

#[derive(Clone, Default)]
struct FieldCodec {
    reject_bang: bool,
    numeric: bool,
    suffix: Option<&'static str>,
}

impl Codec for FieldCodec {
    type Value = String;
    const DRAFTS_ARE_VALUES: bool = true;

    fn format(&self, value: &String) -> String {
        PlainText.format(value)
    }

    fn parse(&self, text: &str, start: &String) -> Result<String, NotAValue> {
        if self.numeric && text.parse::<u32>().is_err() {
            return Err(NotAValue);
        }
        PlainText.parse(text, start)
    }

    fn filter(&self, c: char) -> bool {
        if self.suffix.is_some() { c.is_ascii_digit() } else { !self.reject_bang || c != '!' }
    }

    fn filter_draft(&self, text: &str) -> String {
        let suffix = self.suffix.filter(|&suffix| text.ends_with(suffix)).unwrap_or("");
        text[..text.len() - suffix.len()].chars().filter(|&c| self.filter(c)).chain(suffix.chars()).collect()
    }

    fn applies_as_typed(&self, text: &str) -> bool {
        PlainText.applies_as_typed(text)
    }

    fn caret_on_focus(&self, text: &str) -> craft_behavior::Caret {
        PlainText.caret_on_focus(text)
    }

    fn sample(&self, current: &String) -> std::borrow::Cow<'_, str> {
        PlainText.sample(current)
    }
}

/// One text part over a string, with `options`.
#[derive(craft_ui::contract::Component)]
struct Field<'a> {
    #[common]
    common: Common,
    value: Bind<'a, String>,
    options: TextOptions,
    codec: FieldCodec,
    debug: Option<Rc<RefCell<String>>>,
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
        cx.text(TextKey::<String>::new(TEXT), rect, &self.codec, &shown, &self.options);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(debug) = &self.debug {
            debug.borrow_mut().push_str(&format!("{:?}", cx.intents()));
        }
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
    value: Option<Rc<RefCell<String>>>,
    mask: bool,
}

impl Component for Editor {
    const ROLE: Role = Role::MULTILINE_TEXT_INPUT;
    const INPUT: Input = Input::Editor;
    const KEYS: KeyUse = KeyUse::of(Input::Editor);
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
        let purpose = if self.mask {
            EditorPurpose::Password
        } else if self.value.is_some() {
            EditorPurpose::Text
        } else {
            EditorPurpose::Code
        };
        cx.editor(EDITOR, rect, purpose);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let inputs: Vec<_> = cx.editor_input().collect();
        let edits = cx.memory::<Vec<(usize, usize, usize)>>();
        edits.clear();
        if let Some(value) = &self.value {
            for input in &inputs {
                match input {
                    EditorInput::Text(text) => {
                        value.borrow_mut().insert_str(0, text);
                        edits.push((0, 0, text.chars().count()));
                    }
                    EditorInput::Select { anchor, focus, .. } => {
                        let text = value.borrow();
                        for position in [anchor, focus] {
                            assert_eq!(position.line, 0);
                            assert!(text.get(..position.byte).is_some(), "the selection must be on a current UTF-8 boundary: {position:?}");
                        }
                    }
                    _ => {}
                }
            }
        }
        self.inputs.borrow_mut().extend(inputs);
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let value = self.value.as_ref().map(|value| value.borrow());
        let text = value.as_deref().map_or(LINE, String::as_str);
        let positions: Vec<f32> = (0..text.chars().count()).map(|at| at as f32 * 8.0).collect();
        let widths = vec![8.0; text.chars().count()];
        let runs = [EditorRun::new(0..text.len(), false, &positions, &widths)];
        let line = Rect::from_min_size(cx.content_rect.min, egui::vec2(cx.content_rect.width(), 16.0));
        let lines = [EditorLine::new(text, line, line.bottom(), &runs)];
        let caret = Rect::from_min_size(line.min, egui::vec2(0.0, 16.0));
        let edits = cx.recall::<Vec<(usize, usize, usize)>>();
        cx.editor_state(EditorState::new(caret, &lines, TextPos::new(0, 0)).text_edits(&edits));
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
    let (fixture, value, id, _) = inspected_field(options, read_only, false);
    (fixture, value, id)
}

fn inspected_field(options: TextOptions, read_only: bool, reject_bang: bool) -> (Fixture, Rc<RefCell<String>>, Id, Rc<RefCell<String>>) {
    field_with_codec(options, read_only, "Before", FieldCodec { reject_bang, ..FieldCodec::default() })
}

fn field_with_codec(
    options: TextOptions,
    read_only: bool,
    initial: &str,
    codec: FieldCodec,
) -> (Fixture, Rc<RefCell<String>>, Id, Rc<RefCell<String>>) {
    let value = Rc::new(RefCell::new(initial.to_owned()));
    let id = Rc::new(Cell::new(Id::NULL));
    let debug = Rc::new(RefCell::new(String::new()));
    let observed = debug.clone();
    let (held, seen) = (value.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut text = held.borrow_mut();
        let out = Field {
            common: Common::new(),
            value: Bind::bound(&mut *text),
            options: options.clone(),
            codec: codec.clone(),
            debug: Some(observed.clone()),
        }
        .label("Name")
        .read_only(read_only)
        .show(ui);
        seen.set(out.response.id);
    });
    fixture.settle();
    (fixture, value, id.get(), debug)
}

/// An editor, enabled or read-only, with the inputs that reach it and the id of its response.
fn editor(read_only: bool) -> (Fixture, Rc<RefCell<Vec<EditorInput>>>, Id) {
    let inputs = Rc::new(RefCell::new(Vec::new()));
    let id = Rc::new(Cell::new(Id::NULL));
    let (kept, at) = (inputs.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let response = Editor { common: Common::new(), inputs: kept.clone(), value: None, mask: false }.label("Source").read_only(read_only).show(ui);
        at.set(response.id);
    });
    fixture.settle();
    (fixture, inputs, id.get())
}

#[trial]
fn a_masked_fields_text_is_absent_from_intents_debug() {
    let mut unmasked = None;
    for masked in [false, true] {
        let (mut fixture, value, id, debug) = inspected_field(TextOptions { mask: masked, ..TextOptions::default() }, false, false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        debug.borrow_mut().clear();
        fixture.frame(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("X")));
        let replaced = value.borrow().clone();
        assert!(replaced.contains('X'), "masked {masked}: the replacement reaches the field, which holds {replaced:?}");
        match &unmasked {
            None => unmasked = Some(replaced),
            Some(expected) => assert_eq!(&replaced, expected, "the masked field takes the replacement as the unmasked one does"),
        }
        let debug = debug.borrow();
        if masked {
            assert!(!debug.contains("Before"), "masked: {debug}");
            assert!(!debug.contains("Report {"), "a masked field has no saved report: {debug}");
        } else {
            assert!(debug.contains("Report {"), "an unmasked field saves the report of a selection request: {debug}");
        }
    }
}

#[trial]
fn a_replacement_filters_rejected_characters_before_using_the_remaining_room() {
    let (mut fixture, value, id, _) = inspected_field(TextOptions { limit: Some(7), ..TextOptions::default() }, false, true);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let mut events = select(&fixture, id, 0, 0);
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("!A")));
    events.extend(select(&fixture, id, 2, 3));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("!Y")));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "ABeYore", "A uses the remaining room, and the next replacement selects the original f");
}

#[trial]
fn replace_selected_text_replaces_an_enabled_fields_selection_as_typing_does() {
    let cases = [
        ("plain", TextOptions::default(), "XY", "BXYore"),
        ("past the limit", TextOptions { limit: Some(7), ..TextOptions::default() }, "XYZW", "BXYZore"),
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
fn owner_and_run_replacements_apply_in_the_same_frame() {
    for run_first in [false, true] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, id, 1, 3);
        fixture.frame(events).settle();
        let run = first_run(&fixture, id);
        let (first, second) = if run_first { (run, id.accesskit_id()) } else { (id.accesskit_id(), run) };
        let mut events = request(first, AccessAction::ReplaceSelectedText, text("XY"));
        events.extend(request(second, AccessAction::ReplaceSelectedText, text("Z")));
        fixture.frame(events);
        assert_eq!(&*value.borrow(), "BXYZore", "both requests apply before the next frame, run first {run_first}");
    }
}

#[trial]
fn non_text_actions_do_not_capture_text_reports() {
    let (mut fixture, _, id, debug) = inspected_field(TextOptions::default(), false, false);
    debug.borrow_mut().clear();
    fixture.frame(request(id.accesskit_id(), AccessAction::ScrollIntoView, None));
    assert!(!debug.borrow().contains("Report {"), "a scroll request does not retain the text report: {:?}", debug.borrow());
}

#[trial]
fn a_replacement_limits_an_earlier_set_value_draft_before_sizing_the_insert() {
    let (mut fixture, value, id) = field(TextOptions { limit: Some(5), ..TextOptions::default() }, false);
    *value.borrow_mut() = String::from("abcde");
    fixture.settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let mut events = request(id.accesskit_id(), AccessAction::SetValue, text("abcdefghij"));
    events.extend(select(&fixture, id, 0, 1));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("X")));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "Xbcde");
}

#[trial]
fn a_replacement_filters_an_earlier_set_value_draft_before_limiting_it() {
    let (mut fixture, value, id, _) = inspected_field(TextOptions { limit: Some(3), ..TextOptions::default() }, false, true);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let mut events = request(id.accesskit_id(), AccessAction::SetValue, text("!abc"));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("!")));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "abc", "the rejected ! takes no room in the limited draft");
}

#[trial]
fn a_limited_replacement_preserves_the_suffix_and_maps_the_next_selection() {
    for (insert, expected) in [("XYZW", "BXYZoYe"), ("\u{e9}\u{e9}\u{e9}\u{e9}", "B\u{e9}\u{e9}\u{e9}oYe")] {
        let (mut fixture, value, id) = field(TextOptions { limit: Some(7), ..TextOptions::default() }, false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let mut events = select(&fixture, id, 1, 3);
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text(insert)));
        events.extend(select(&fixture, id, 4, 5));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), expected, "the second replacement selects the reported r after truncating {insert:?}");
    }
}

#[trial]
fn typed_text_before_an_access_replacement_applies_first() {
    for with_key in [false, true] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, id, 1, 3);
        fixture.frame(events).settle();
        let mut events = Vec::new();
        if with_key {
            events.push(key_press(egui::Key::Z, egui::Modifiers::NONE));
        }
        events.push(Event::Text("Z".into()));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("XY")));
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), "BZXYore", "the typed Z precedes the replacement, with key {with_key}");
    }
}

#[trial]
fn an_editor_replacement_applies_before_a_later_access_focus_request() {
    for read_only in [false, true] {
        let inputs = Rc::new(RefCell::new(Vec::new()));
        let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
        let (kept, seen) = (inputs.clone(), ids.clone());
        let mut value = String::from("Other");
        let mut fixture = Fixture::new(move |ui| {
            let out = Editor { common: Common::new(), inputs: kept.clone(), value: None, mask: false }.label("Source").read_only(read_only).show(ui);
            seen[0].set(out.id);
            let out = Field {
                common: Common::new(),
                value: Bind::bound(&mut value),
                options: TextOptions::default(),
                codec: FieldCodec::default(),
                debug: None,
            }
            .label("Name")
            .show(ui);
            seen[1].set(out.response.id);
        });
        fixture.settle();
        let (editor, field) = (ids[0].get(), ids[1].get());
        fixture.frame(request(editor.accesskit_id(), AccessAction::Focus, None)).settle();
        inputs.borrow_mut().clear();
        let mut events = request(editor.accesskit_id(), AccessAction::ReplaceSelectedText, text("XY"));
        events.extend(request(field.accesskit_id(), AccessAction::Focus, None));
        fixture.frame(events).settle();
        let typed: Vec<_> = inputs
            .borrow()
            .iter()
            .filter_map(|input| match input {
                EditorInput::Text(text) => Some(text.to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(typed, if read_only { Vec::<String>::new() } else { vec![String::from("XY")] });
        assert_eq!(fixture.tree().focused_key().raw(), field.accesskit_id().0, "the later request focuses the field");
    }
}

#[trial]
fn a_rejected_replacement_does_not_shift_a_selection_held_after_tab() {
    let values = [Rc::new(RefCell::new(String::from("1234"))), Rc::new(RefCell::new(String::from("5678")))];
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let (held, seen) = (values.clone(), ids.clone());
    let mut fixture = Fixture::new(move |ui| {
        for ((value, id), label) in held.iter().zip(&seen).zip(["First", "Second"]) {
            let mut text = value.borrow_mut();
            let out = Field {
                common: Common::new(),
                value: Bind::bound(&mut *text),
                options: TextOptions::default(),
                codec: FieldCodec { numeric: true, ..FieldCodec::default() },
                debug: None,
            }
            .label(label)
            .show(ui);
            id.set(out.response.id);
        }
    });
    fixture.settle();
    let first = ids[0].get();
    fixture.frame(request(first.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, first, 0, 4);
    fixture.frame(events).settle();
    let mut events = request(first.accesskit_id(), AccessAction::ReplaceSelectedText, text("x"));
    events.push(key_press(egui::Key::Tab, egui::Modifiers::NONE));
    events.extend(select(&fixture, first, 1, 2));
    events.extend(request(first.accesskit_id(), AccessAction::ReplaceSelectedText, text("9")));
    fixture.frame(events);
    assert_eq!(&*values[0].borrow(), "1234", "the invalid replacement restores the original value");
    fixture.settle();
    assert_eq!(&*values[0].borrow(), "1934", "the held selection replaces the original 2");
    assert_eq!(&*values[1].borrow(), "5678");
}

#[trial]
fn a_rejected_replacement_keeps_the_mapping_of_an_earlier_committed_insertion() {
    let values = [Rc::new(RefCell::new(String::from("1111"))), Rc::new(RefCell::new(String::from("5678")))];
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let (held, seen) = (values.clone(), ids.clone());
    let mut fixture = Fixture::new(move |ui| {
        for ((value, id), label) in held.iter().zip(&seen).zip(["First", "Second"]) {
            let mut text = value.borrow_mut();
            let out = Field {
                common: Common::new(),
                value: Bind::bound(&mut *text),
                options: TextOptions::default(),
                codec: FieldCodec { numeric: true, ..FieldCodec::default() },
                debug: None,
            }
            .label(label)
            .show(ui);
            id.set(out.response.id);
        }
    });
    fixture.settle();
    let first = ids[0].get();
    fixture.frame(request(first.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, first, 0, 0);
    fixture.frame(events).settle();
    let mut events = request(first.accesskit_id(), AccessAction::ReplaceSelectedText, text("1"));
    events.push(key_press(egui::Key::Tab, egui::Modifiers::NONE));
    events.extend(request(first.accesskit_id(), AccessAction::ReplaceSelectedText, text("x")));
    events.push(key_press(egui::Key::Tab, egui::Modifiers::NONE));
    events.extend(select(&fixture, first, 1, 2));
    events.extend(request(first.accesskit_id(), AccessAction::ReplaceSelectedText, text("9")));
    fixture.frame(events).settle();
    assert_eq!(&*values[0].borrow(), "11911", "the original second 1 stays after the committed insertion when the invalid edit is rolled back");
    assert_eq!(&*values[1].borrow(), "5678");
}

#[trial]
fn a_replacement_commits_before_later_invalid_keyboard_input() {
    let value = Rc::new(RefCell::new(String::from("1234")));
    let id = Rc::new(Cell::new(Id::NULL));
    let (held, seen) = (value.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = Field {
            common: Common::new(),
            value: Bind::bound(&mut *held.borrow_mut()),
            options: TextOptions::default(),
            codec: FieldCodec { numeric: true, ..FieldCodec::default() },
            debug: None,
        }
        .label("Number")
        .show(ui);
        seen.set(out.response.id);
    });
    fixture.settle();
    let id = id.get();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    fixture.frame(select(&fixture, id, 0, 4)).settle();
    let mut events = request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("99"));
    events.push(Event::Text("x".into()));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "99", "the later invalid draft leaves the preceding valid replacement committed");
}

#[trial]
fn an_editor_selection_after_an_edit_uses_the_updated_utf8_boundaries() {
    for ime in [false, true] {
        let value = Rc::new(RefCell::new(String::from("AB")));
        let inputs = Rc::new(RefCell::new(Vec::new()));
        let id = Rc::new(Cell::new(Id::NULL));
        let (held, kept, seen) = (value.clone(), inputs.clone(), id.clone());
        let mut fixture = Fixture::new(move |ui| {
            let out = Editor { common: Common::new(), inputs: kept.clone(), value: Some(held.clone()), mask: false }.label("Source").show(ui);
            seen.set(out.id);
        });
        fixture.settle();
        let id = id.get();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        inputs.borrow_mut().clear();
        let mut events = if ime {
            vec![Event::Ime(egui::ImeEvent::Commit("\u{e9}".into()))]
        } else {
            request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("\u{e9}"))
        };
        events.extend(select(&fixture, id, 1, 2));
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), "\u{e9}AB");
        let selections: Vec<_> = inputs.borrow().iter().filter(|input| matches!(input, EditorInput::Select { .. })).cloned().collect();
        assert_eq!(selections, vec![EditorInput::select(TextPos::new(0, 3), TextPos::new(0, 4))], "IME: {ime}");
    }
}

#[trial]
fn typing_before_an_access_selection_applies_at_the_preceding_caret() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, id, 0, 0);
    fixture.frame(events).settle();
    let mut events = request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("X"));
    events.push(Event::Text("Z".into()));
    events.extend(select(&fixture, id, 2, 3));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "XZBeYore", "Z types after X before the original f is selected and replaced");
}

#[trial]
fn a_surrounding_delete_before_an_access_selection_maps_it_through_the_deletion() {
    for (before, after, expected) in [(1, 0, "BeoYe"), (0, 1, "BefYe"), (1, 1, "BeYe")] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, id, 3, 3);
        fixture.frame(events).settle();
        let mut events = vec![Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars: before, after_chars: after })];
        events.extend(select(&fixture, id, 4, 5));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), expected, "deleting {before} before and {after} after the caret, then replacing the original r");
    }
}

#[trial]
fn a_surrounding_delete_after_composing_text_maps_a_selection_past_that_text() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, id, 3, 3);
    fixture.frame(events).settle();
    fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "XY".into(), active_range_chars: None })]).settle();
    // The part shows "BefXYore"; the input method deletes the o after the composing text and commits that text, then a
    // request replaces the X it showed at 3.
    let mut events =
        vec![Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars: 0, after_chars: 1 }), Event::Ime(egui::ImeEvent::Commit("XY".into()))];
    events.extend(select(&fixture, id, 3, 4));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Q")));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "BefQYre");
}

#[trial]
fn a_deferred_request_to_a_removed_run_does_not_edit_a_new_target() {
    let (mut fixture, values, target, id) = rebound_field();
    let (mut control, control_values, control_target, _) = rebound_field();
    let owner = node(&fixture, id.accesskit_id()).expect("the field");
    let runs: Vec<_> =
        owner.children().iter().copied().filter(|child| node(&fixture, *child).is_some_and(|run| run.role() == accesskit::Role::TextRun)).collect();
    assert_eq!(runs.len(), 2);
    target.set(1);
    control_target.set(1);
    let mut events = vec![Event::Text("X".into())];
    events.extend(request(runs[1], AccessAction::SetValue, text("Wrong")));
    fixture.frame(events);
    control.frame(vec![Event::Text("X".into())]);
    assert!(!node(&fixture, id.accesskit_id()).expect("the new target").children().contains(&runs[1]));
    assert_eq!(*values[1].borrow(), *control_values[1].borrow());
    fixture.settle();
    control.settle();
    assert_eq!(*values[1].borrow(), *control_values[1].borrow());
    assert_eq!(&*values[0].borrow(), "A\nB");
}

type Values = [Rc<RefCell<String>>; 2];

fn rebound_field() -> (Fixture, Values, Rc<Cell<usize>>, Id) {
    let values = [Rc::new(RefCell::new(String::from("A\nB"))), Rc::new(RefCell::new(String::from("New")))];
    let target = Rc::new(Cell::new(0));
    let id = Rc::new(Cell::new(Id::NULL));
    let (held, active, seen) = (values.clone(), target.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let at = active.get();
        let mut value = held[at].borrow_mut();
        let out = Field {
            common: Common::new(),
            value: Bind::bound(&mut *value),
            options: TextOptions { lines: Some(2), edit_target: Some(egui::IdSalt::new(at)), ..TextOptions::default() },
            codec: FieldCodec::default(),
            debug: None,
        }
        .label("Name")
        .show(ui);
        seen.set(out.response.id);
    });
    fixture.settle();
    let id = id.get();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    (fixture, values, target, id)
}

#[trial]
fn pasting_a_repeated_character_preserves_the_original_first_character_selection() {
    for initial in ["aaaa", "\u{e9}\u{e9}\u{e9}\u{e9}"] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        *value.borrow_mut() = initial.to_owned();
        fixture.settle();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, id, 0, 0);
        fixture.frame(events).settle();
        let inserted: String = initial.chars().take(1).collect();
        let mut events = vec![Event::Paste(inserted.clone())];
        events.extend(select(&fixture, id, 0, 1));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("X")));
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), &format!("{inserted}X{}", initial.chars().skip(1).collect::<String>()));
    }
}

#[trial]
fn an_editor_ime_insertion_preserves_the_original_first_character_selection() {
    for initial in ["aaaa", "\u{e9}\u{e9}\u{e9}\u{e9}"] {
        let value = Rc::new(RefCell::new(initial.to_owned()));
        let inputs = Rc::new(RefCell::new(Vec::new()));
        let id = Rc::new(Cell::new(Id::NULL));
        let (held, kept, seen) = (value.clone(), inputs.clone(), id.clone());
        let mut fixture = Fixture::new(move |ui| {
            let out = Editor { common: Common::new(), inputs: kept.clone(), value: Some(held.clone()), mask: false }.label("Source").show(ui);
            seen.set(out.id);
        });
        fixture.settle();
        let id = id.get();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        inputs.borrow_mut().clear();
        let inserted: String = initial.chars().take(1).collect();
        let mut events = vec![Event::Ime(egui::ImeEvent::Commit(inserted.clone()))];
        events.extend(select(&fixture, id, 0, 1));
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), &format!("{inserted}{initial}"));
        let selections: Vec<_> = inputs.borrow().iter().filter(|input| matches!(input, EditorInput::Select { .. })).cloned().collect();
        assert_eq!(selections, vec![EditorInput::select(TextPos::new(0, inserted.len()), TextPos::new(0, inserted.len() * 2))]);
    }
}

#[derive(craft_ui::contract::Component)]
struct BoundCaretEditor {
    #[common]
    common: Common,
    value: Rc<RefCell<String>>,
    caret: Rc<Cell<usize>>,
    selections: Rc<RefCell<Vec<(TextPos, TextPos)>>>,
    replacement: Option<(String, Vec<EditRange>)>,
}

type EditRange = (usize, usize, usize);

impl Component for BoundCaretEditor {
    const ROLE: Role = Role::MULTILINE_TEXT_INPUT;
    const INPUT: Input = Input::Editor;
    const KEYS: KeyUse = KeyUse::of(Input::Editor);
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: BoundCaretEditorStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(200.0, 40.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.editor(EDITOR, rect, EditorPurpose::Text);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let inputs: Vec<_> = cx.editor_input().collect();
        let edits = cx.memory::<Vec<(usize, usize, usize)>>();
        edits.clear();
        for input in inputs {
            match input {
                EditorInput::Text(insert) => {
                    let mut value = self.value.borrow_mut();
                    if let Some((text, reported)) = &self.replacement {
                        value.clone_from(text);
                        edits.extend_from_slice(reported);
                        continue;
                    }
                    let byte = self.caret.get();
                    let start = value[..byte].chars().count();
                    value.insert_str(byte, &insert);
                    self.caret.set(byte + insert.len());
                    edits.push((start, 0, insert.chars().count()));
                }
                EditorInput::Select { anchor, focus, .. } => self.selections.borrow_mut().push((anchor, focus)),
                _ => {}
            }
        }
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let value = self.value.borrow();
        let positions: Vec<_> = (0..value.chars().count()).map(|at| at as f32 * 8.0).collect();
        let widths = vec![8.0; value.chars().count()];
        let runs = [EditorRun::new(0..value.len(), false, &positions, &widths)];
        let rect = cx.content_rect;
        let lines = [EditorLine::new(&value, rect, rect.bottom(), &runs)];
        let edits = cx.recall::<Vec<(usize, usize, usize)>>();
        cx.editor_state(EditorState::new(rect, &lines, TextPos::new(0, self.caret.get())).text_edits(&edits));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn an_editor_maps_deferred_selections_through_the_applied_edit_after_an_app_caret_move() {
    for initial in ["aaaa", "\u{e9}\u{e9}\u{e9}\u{e9}"] {
        for (before, after) in [(0, initial.len()), (initial.len(), 0)] {
            for (anchor, focus) in [(0, 1), (1, 0)] {
                let value = Rc::new(RefCell::new(initial.to_owned()));
                let caret = Rc::new(Cell::new(before));
                let selections = Rc::new(RefCell::new(Vec::new()));
                let id = Rc::new(Cell::new(Id::NULL));
                let (held, bound, selected, seen) = (value.clone(), caret.clone(), selections.clone(), id.clone());
                let mut fixture = Fixture::new(move |ui| {
                    let out = BoundCaretEditor {
                        common: Common::new(),
                        value: held.clone(),
                        caret: bound.clone(),
                        selections: selected.clone(),
                        replacement: None,
                    }
                    .label("Source")
                    .show(ui);
                    seen.set(out.id);
                });
                fixture.settle();
                let id = id.get();
                fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
                caret.set(after);
                let inserted: String = initial.chars().take(1).collect();
                let mut events = vec![Event::Text(inserted.clone())];
                events.extend(select(&fixture, id, anchor, focus));
                fixture.frame(events).settle();
                assert_eq!(&*value.borrow(), &format!("{initial}{inserted}"));
                let offset = usize::from(after == 0);
                let position = |at| TextPos::new(0, (at + offset) * inserted.len());
                assert_eq!(&*selections.borrow(), &[(position(anchor), position(focus))]);
            }
        }
    }
}

fn reported_editor_selection(initial: &str, after: &str, edits: Vec<(usize, usize, usize)>) -> Vec<(TextPos, TextPos)> {
    let value = Rc::new(RefCell::new(initial.to_owned()));
    let selections = Rc::new(RefCell::new(Vec::new()));
    let id = Rc::new(Cell::new(Id::NULL));
    let (held, selected, seen) = (value.clone(), selections.clone(), id.clone());
    let after = after.to_owned();
    let mut fixture = Fixture::new(move |ui| {
        let out = BoundCaretEditor {
            common: Common::new(),
            value: held.clone(),
            caret: Rc::new(Cell::new(0)),
            selections: selected.clone(),
            replacement: Some((after.clone(), edits.clone())),
        }
        .label("Source")
        .show(ui);
        seen.set(out.id);
    });
    fixture.settle();
    let id = id.get();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let mut events = vec![Event::Text("X".into())];
    events.extend(select(&fixture, id, 1, 2));
    fixture.frame(events).settle();
    selections.borrow().clone()
}

#[trial]
fn an_editor_preserves_reported_edits_when_its_final_text_is_unchanged() {
    for initial in ["aaaa", "\u{e9}\u{e9}\u{e9}\u{e9}"] {
        let selections = reported_editor_selection(initial, initial, vec![(0, 1, 0), (3, 0, 1)]);
        assert_eq!(selections, vec![(TextPos::new(0, 0), TextPos::new(0, initial.len() / 4))]);
    }
}

#[trial]
fn an_editor_falls_back_to_a_diff_for_invalid_reported_edit_ranges() {
    for edits in
        [vec![], vec![(5, 0, 1)], vec![(3, 2, 3)], vec![(1, usize::MAX, 0)], vec![(0, 0, usize::MAX)], vec![(0, 4, 0), (1, 0, 5)], vec![(0, 0, 2)]]
    {
        for (initial, after, width) in [("abcd", "Xabcd", 1), ("\u{e9}bcd", "X\u{e9}bcd", 2)] {
            let selections = reported_editor_selection(initial, after, edits.clone());
            assert_eq!(selections, vec![(TextPos::new(0, 1 + width), TextPos::new(0, 2 + width))], "edits: {edits:?}");
        }
    }
}

#[trial]
fn idle_editor_reports_do_not_retain_accessibility_history() {
    let value = Rc::new(RefCell::new(String::from("Document")));
    let id = Rc::new(Cell::new(Id::NULL));
    let (held, seen) = (value.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = Editor { common: Common::new(), inputs: Rc::default(), value: Some(held.clone()), mask: false }.label("Source").show(ui);
        seen.set(out.id);
    });
    fixture.settle();
    let id = id.get();
    assert_eq!(craft_ui::testing::text::editor_access_cache_entries(fixture.ctx(), id), 0);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let mut events = vec![Event::Text("X".into())];
    events.extend(select(&fixture, id, 1, 2));
    fixture.frame(events);
    assert!(craft_ui::testing::text::editor_access_cache_entries(fixture.ctx(), id) > 0);
    fixture.settle();
    for next in ["First", "Second", "Third"] {
        *value.borrow_mut() = next.to_owned();
        fixture.frame(Vec::new());
        assert_eq!(craft_ui::testing::text::editor_access_cache_entries(fixture.ctx(), id), 0);
    }
}

#[trial]
fn a_limited_replacement_uses_the_room_freed_by_its_selection() {
    for (anchor, focus, insert, expected) in [(0, 1, "", "bcde"), (1, 0, "!", "bcde"), (0, 0, "X", "abcd"), (0, 1, "X", "bcde")] {
        let (mut fixture, value, id, _) = inspected_field(TextOptions { limit: Some(4), ..TextOptions::default() }, false, true);
        *value.borrow_mut() = String::from("abcd");
        fixture.settle();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let mut events = request(id.accesskit_id(), AccessAction::SetValue, text("abcde"));
        events.extend(select(&fixture, id, anchor, focus));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text(insert)));
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), expected, "selection {anchor}..{focus}, insert {insert:?}");
    }
}

#[trial]
fn selecting_an_atomically_replaced_range_inserts_after_its_replacement() {
    for (anchor, focus) in [(1, 3), (3, 1)] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let mut events = select(&fixture, id, anchor, focus);
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("XY")));
        events.extend(select(&fixture, id, anchor, focus));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Z")));
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), "BXYZore");
    }
}

#[trial]
fn a_reportless_field_keeps_only_its_current_access_mapping() {
    let (mut fixture, value, id) = field(TextOptions { mask: true, ..TextOptions::default() }, false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    for next in ["First", "Second", "Third", "Fourth"] {
        fixture.frame(request(id.accesskit_id(), AccessAction::SetValue, text(next))).settle();
        assert_eq!(&*value.borrow(), next);
        assert_eq!(craft_ui::testing::text::access_history_sources(fixture.ctx(), id), 1);
    }
}

#[trial]
fn a_stale_request_to_a_rebound_owner_preserves_the_focus_after_tab() {
    let values = [Rc::new(RefCell::new(String::from("Before"))), Rc::new(RefCell::new(String::from("New")))];
    let target = Rc::new(Cell::new(0));
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let (held, active, seen) = (values.clone(), target.clone(), ids.clone());
    let mut other = String::from("Other");
    let mut fixture = Fixture::new(move |ui| {
        let at = active.get();
        let mut value = held[at].borrow_mut();
        let fields = [(&mut *value, &seen[0], "Name", Some(egui::IdSalt::new(at))), (&mut other, &seen[1], "Other", None)];
        for (text, id, label, binding) in fields {
            let out = Field {
                common: Common::new(),
                value: Bind::bound(text),
                options: TextOptions { edit_target: binding, ..TextOptions::default() },
                codec: FieldCodec::default(),
                debug: None,
            }
            .label(label)
            .show(ui);
            id.set(out.response.id);
        }
    });
    fixture.settle();
    let id = ids[0].get();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let mut events = vec![Event::Text("X".into()), key_press(egui::Key::Tab, egui::Modifiers::NONE)];
    events.extend(request(id.accesskit_id(), AccessAction::SetValue, text("Wrong")));
    target.set(1);
    fixture.frame(events);
    fixture.settle();
    assert_eq!(&*values[1].borrow(), "NewX");
    assert_eq!(fixture.tree().focused_key().raw(), ids[1].get().accesskit_id().0);
}

#[trial]
fn an_app_reset_completion_clears_the_fence_in_replay_order() {
    for deferred in [false, true] {
        let inputs = Rc::new(RefCell::new(Vec::new()));
        let other_inputs = Rc::new(RefCell::new(Vec::new()));
        let id = Rc::new(Cell::new(Id::NULL));
        let ask = Rc::new(Cell::new(false));
        let reset = Rc::new(Cell::new(None));
        let answers = Rc::new(RefCell::new(Vec::new()));
        let (kept, seen, requested, own, delivered) = (inputs.clone(), id.clone(), ask.clone(), reset.clone(), answers.clone());
        let kept_other = other_inputs.clone();
        let document = Rc::new(RefCell::new(String::from("First")));
        let other = Rc::new(RefCell::new(String::from("Second")));
        let mut fixture = Fixture::new(move |ui| {
            let out = Editor { common: Common::new(), inputs: kept.clone(), value: Some(document.clone()), mask: false }.label("Source").show(ui);
            seen.set(out.id);
            Editor { common: Common::new(), inputs: kept_other.clone(), value: Some(other.clone()), mask: false }.label("Other").show(ui);
            delivered.borrow_mut().extend(
                ui.input(|input| input.events.iter().filter(|event| matches!(event, Event::ImeResetCompleted { .. })).cloned().collect::<Vec<_>>()),
            );
            if requested.replace(false) {
                own.set(ui.ctx().request_ime_reset(ui.ctx().viewport_id()));
            }
            ui.ctx().output_mut(|output| {
                output.ime = Some(egui::output::IMEOutput::new(out.id, 1, egui::IMEPurpose::Normal, out.rect, out.rect));
            });
        });
        fixture.settle();
        let id = id.get();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "old".into(), active_range_chars: None })]);
        ask.set(true);
        fixture.frame(Vec::new());
        let reset = reset.get().expect("the app's published reset");
        assert_eq!(fixture.ime().and_then(|ime| ime.reset), Some(reset));
        inputs.borrow_mut().clear();
        other_inputs.borrow_mut().clear();
        let completion = Event::ImeResetCompleted { request_id: reset };
        let mut events = vec![
            Event::Ime(egui::ImeEvent::Commit("late".into())),
            Event::Ime(egui::ImeEvent::Preedit { text: "stale".into(), active_range_chars: None }),
        ];
        if deferred {
            events.push(Event::Text("A".into()));
            events.push(key_press(egui::Key::Tab, egui::Modifiers::NONE));
        }
        events.push(completion.clone());
        events.push(Event::Ime(egui::ImeEvent::Commit("fresh".into())));
        fixture.frame(events);
        let stale = |log: &Rc<RefCell<Vec<EditorInput>>>| {
            log.borrow().iter().any(|input| {
                matches!(input, EditorInput::Text(text) if &**text == "late")
                    || matches!(input, EditorInput::Preedit { text, .. } if &**text == "stale")
            })
        };
        let fresh =
            |log: &Rc<RefCell<Vec<EditorInput>>>| log.borrow().iter().any(|input| matches!(input, EditorInput::Text(text) if &**text == "fresh"));
        for log in [&inputs, &other_inputs] {
            assert!(!stale(log), "deferred {deferred}: the input from before the reset is dropped: {:?}", log.borrow());
        }
        assert_eq!(answers.borrow().contains(&completion), !deferred, "deferred {deferred}: the completion reaches the app in the first pass");
        assert_eq!(fresh(&inputs), !deferred, "deferred {deferred}: the commit after the completion reaches Source in the first pass");
        assert!(!fresh(&other_inputs), "deferred {deferred}: no commit reaches Other in the first pass");
        fixture.settle();
        for log in [&inputs, &other_inputs] {
            assert!(!stale(log), "deferred {deferred}: the replay does not deliver the input from before the reset: {:?}", log.borrow());
        }
        assert!(answers.borrow().contains(&completion));
        // Tab moves the focus to Other before the deferred commit replays; without Tab, Source keeps it.
        assert_eq!(fresh(&other_inputs), deferred, "deferred {deferred}: Other's inputs are {:?}", other_inputs.borrow());
        assert_eq!(fresh(&inputs), !deferred, "deferred {deferred}: Source's inputs are {:?}", inputs.borrow());
    }
}

#[trial]
fn masking_an_editor_discards_its_accessibility_edit_cache() {
    let mask = Rc::new(Cell::new(false));
    let value = Rc::new(RefCell::new(String::from("Public")));
    let inputs = Rc::new(RefCell::new(Vec::new()));
    let id = Rc::new(Cell::new(Id::NULL));
    let (masked, held, seen) = (mask.clone(), value.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = Editor { common: Common::new(), inputs: inputs.clone(), value: Some(held.clone()), mask: masked.get() }.label("Source").show(ui);
        seen.set(out.id);
    });
    fixture.settle();
    let id = id.get();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let mut events = vec![Event::Text("X".into())];
    events.extend(select(&fixture, id, 1, 2));
    fixture.frame(events);
    assert!(craft_ui::testing::text::editor_access_cache_entries(fixture.ctx(), id) > 0);
    mask.set(true);
    *value.borrow_mut() = String::from("Secret");
    fixture.frame(vec![Event::Text("Y".into())]);
    assert_eq!(craft_ui::testing::text::editor_access_cache_entries(fixture.ctx(), id), 0);
    fixture.settle();
    assert_eq!(craft_ui::testing::text::editor_access_cache_entries(fixture.ctx(), id), 0);
    assert!(node(&fixture, id.accesskit_id()).expect("the masked editor").value().is_none());
}

#[trial]
fn removing_editors_evicts_their_accessibility_history() {
    let active = Rc::new(Cell::new(Some(0)));
    let id = Rc::new(Cell::new(Id::NULL));
    let value = Rc::new(RefCell::new(String::from("Document")));
    let inputs = Rc::new(RefCell::new(Vec::new()));
    let (shown, seen) = (active.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        if let Some(document) = shown.get() {
            ui.push_id(document, |ui| {
                let out = Editor { common: Common::new(), inputs: inputs.clone(), value: Some(value.clone()), mask: false }.label("Source").show(ui);
                seen.set(out.id);
            });
        }
    });
    let mut closed = Vec::new();
    for document in 0..3 {
        active.set(Some(document));
        fixture.settle();
        let owner = id.get();
        fixture.frame(request(owner.accesskit_id(), AccessAction::Focus, None)).settle();
        let mut events = vec![Event::Text("X".into())];
        events.extend(select(&fixture, owner, 1, 2));
        fixture.frame(events);
        assert!(craft_ui::testing::text::editor_access_cache_entries(fixture.ctx(), owner) > 0);
        closed.push(owner);
        active.set(None);
        fixture.advance(1.0).idle(4);
        for owner in &closed {
            assert_eq!(craft_ui::testing::text::editor_access_cache_entries(fixture.ctx(), *owner), 0);
        }
    }
}

#[trial]
fn an_old_app_reset_completion_does_not_end_a_new_focus_fence() {
    let inputs = Rc::new(RefCell::new(Vec::new()));
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let ask = Rc::new(Cell::new(false));
    let (kept, seen, requested) = (inputs.clone(), ids.clone(), ask.clone());
    let mut fixture = Fixture::new(move |ui| {
        for (id, label) in seen.iter().zip(["Source", "Other"]) {
            let out = Editor { common: Common::new(), inputs: kept.clone(), value: None, mask: false }.label(label).show(ui);
            id.set(out.id);
            if label == "Source" && requested.replace(false) {
                let _ = ui.ctx().request_ime_reset(ui.ctx().viewport_id());
                ui.ctx().output_mut(|output| {
                    output.ime = Some(egui::output::IMEOutput::new(out.id, 1, egui::IMEPurpose::Normal, out.rect, out.rect));
                });
            }
        }
    });
    fixture.settle();
    fixture.frame(request(ids[0].get().accesskit_id(), AccessAction::Focus, None)).settle();
    ask.set(true);
    fixture.frame(Vec::new());
    let old = fixture.ime().and_then(|ime| ime.reset).expect("the app's reset before composition starts");
    fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "new".into(), active_range_chars: None })]);
    assert!(inputs.borrow().iter().any(|input| matches!(input, EditorInput::Preedit { text, .. } if &**text == "new")));
    inputs.borrow_mut().clear();
    craft_ui::runtime::focus::request(fixture.ctx(), craft_ui::runtime::focus::FocusTarget::Id(ids[1].get()));
    fixture.frame(vec![Event::ImeResetCompleted { request_id: old }, Event::Ime(egui::ImeEvent::Commit("late".into()))]);
    assert!(!inputs.borrow().iter().any(|input| matches!(input, EditorInput::Text(text) if &**text == "late")));
    let reset = fixture.ime().and_then(|ime| ime.reset).expect("the new focus reset");
    assert_ne!(reset, old);
    fixture.frame(vec![Event::Ime(egui::ImeEvent::Commit("still late".into()))]);
    assert!(!inputs.borrow().iter().any(|input| matches!(input, EditorInput::Text(text) if &**text == "still late")));
    fixture.frame(vec![Event::ImeResetCompleted { request_id: reset }, Event::Ime(egui::ImeEvent::Commit("fresh".into()))]);
    assert!(inputs.borrow().iter().any(|input| matches!(input, EditorInput::Text(text) if &**text == "fresh")));
}

#[trial]
fn a_removed_run_request_is_rejected_when_the_binding_changes_before_delivery() {
    let values = [Rc::new(RefCell::new(String::from("A\nB"))), Rc::new(RefCell::new(String::from("New")))];
    let target = Rc::new(Cell::new(0));
    let id = Rc::new(Cell::new(Id::NULL));
    let (held, active, seen) = (values.clone(), target.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let at = active.get();
        let mut value = held[at].borrow_mut();
        let out = Field {
            common: Common::new(),
            value: Bind::bound(&mut *value),
            options: TextOptions { lines: Some(2), edit_target: Some(egui::IdSalt::new(at)), ..TextOptions::default() },
            codec: FieldCodec::default(),
            debug: None,
        }
        .label("Name")
        .show(ui);
        seen.set(out.response.id);
    });
    fixture.settle();
    let id = id.get();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let owner = node(&fixture, id.accesskit_id()).expect("the field");
    let runs: Vec<_> =
        owner.children().iter().copied().filter(|child| node(&fixture, *child).is_some_and(|run| run.role() == accesskit::Role::TextRun)).collect();
    assert_eq!(runs.len(), 2);
    let selection = accesskit::TextSelection {
        anchor: accesskit::TextPosition { node: runs[0], character_index: 1 },
        focus: accesskit::TextPosition { node: runs[1], character_index: 1 },
    };
    fixture.frame(request(id.accesskit_id(), AccessAction::SetTextSelection, Some(AccessData::SetTextSelection(selection)))).settle();
    let mut events = vec![Event::Text("X".into())];
    events.extend(request(runs[1], AccessAction::SetValue, text("Wrong")));
    fixture.frame(events);
    assert_eq!(&*values[0].borrow(), "AX");
    assert!(!node(&fixture, id.accesskit_id()).expect("the edited field").children().contains(&runs[1]));
    target.set(1);
    fixture.settle();
    assert_eq!(&*values[1].borrow(), "New");
    assert_eq!(&*values[0].borrow(), "AX");
}

#[trial]
fn a_masked_fields_request_is_dropped_when_its_edit_target_changes() {
    for mask in [false, true] {
        let values = [Rc::new(RefCell::new(String::from("Old"))), Rc::new(RefCell::new(String::from("New")))];
        let target = Rc::new(Cell::new(0));
        let id = Rc::new(Cell::new(Id::NULL));
        let (held, active, seen) = (values.clone(), target.clone(), id.clone());
        let mut fixture = Fixture::new(move |ui| {
            let at = active.get();
            let mut value = held[at].borrow_mut();
            let out = Field {
                common: Common::new(),
                value: Bind::bound(&mut *value),
                options: TextOptions { mask, edit_target: Some(egui::IdSalt::new(at)), ..TextOptions::default() },
                codec: FieldCodec::default(),
                debug: None,
            }
            .label("Name")
            .show(ui);
            seen.set(out.response.id);
        });
        fixture.settle();
        let id = id.get();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        target.set(1);
        fixture.frame(request(id.accesskit_id(), AccessAction::SetValue, text("Wrong"))).settle();
        assert_eq!(&*values[1].borrow(), "New", "the request for the old target does not reach the new binding (mask {mask})");
        assert_eq!(&*values[0].borrow(), "Old", "mask {mask}");
    }
}

#[trial]
fn a_held_request_after_typing_is_dropped_when_its_edit_target_changes() {
    for mask in [false, true] {
        let values = [Rc::new(RefCell::new(String::from("Old"))), Rc::new(RefCell::new(String::from("New")))];
        let target = Rc::new(Cell::new(0));
        let id = Rc::new(Cell::new(Id::NULL));
        let (held, active, seen) = (values.clone(), target.clone(), id.clone());
        let mut fixture = Fixture::new(move |ui| {
            let at = active.get();
            let mut value = held[at].borrow_mut();
            let out = Field {
                common: Common::new(),
                value: Bind::bound(&mut *value),
                options: TextOptions { mask, edit_target: Some(egui::IdSalt::new(at)), ..TextOptions::default() },
                codec: FieldCodec::default(),
                debug: None,
            }
            .label("Name")
            .show(ui);
            seen.set(out.response.id);
        });
        fixture.settle();
        let id = id.get();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        target.set(1);
        let mut events = vec![Event::Text("X".into())];
        events.extend(request(id.accesskit_id(), AccessAction::SetValue, text("Wrong")));
        fixture.frame(events).settle();
        assert_ne!(&*values[1].borrow(), "Wrong", "the held request for the old target does not reach the new binding (mask {mask})");
        assert_ne!(&*values[0].borrow(), "Wrong", "mask {mask}");
    }
}

#[trial]
fn typing_after_a_replacement_that_moves_the_focus_reaches_the_new_field() {
    let values = [Rc::new(RefCell::new(String::from("Before"))), Rc::new(RefCell::new(String::new()))];
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let (held, seen) = (values.clone(), ids.clone());
    let mut fixture = Fixture::new(move |ui| {
        for ((value, id), label) in held.iter().zip(&seen).zip(["First", "Second"]) {
            let mut text = value.borrow_mut();
            let out = Field {
                common: Common::new(),
                value: Bind::bound(&mut *text),
                options: TextOptions::default(),
                codec: FieldCodec::default(),
                debug: None,
            }
            .label(label)
            .show(ui);
            id.set(out.response.id);
        }
    });
    fixture.settle();
    let (first, second) = (ids[0].get(), ids[1].get());
    fixture.frame(request(first.accesskit_id(), AccessAction::Focus, None)).settle();
    let mut events = request(second.accesskit_id(), AccessAction::ReplaceSelectedText, text("R"));
    events.push(Event::Text("x".into()));
    fixture.frame(events).settle();
    assert_eq!(&*values[0].borrow(), "Before", "the typing does not reach the field that had the focus");
    assert_eq!(&*values[1].borrow(), "Rx", "the typing after the replacement reaches the field it focused");
    assert_eq!(fixture.tree().focused_key().raw(), second.accesskit_id().0);
}

#[trial]
fn typing_after_a_replacement_that_moves_the_focus_reaches_the_new_editor() {
    let inputs = [Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new()))];
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let (kept, seen) = (inputs.clone(), ids.clone());
    let values = [Rc::new(RefCell::new(String::from("A"))), Rc::new(RefCell::new(String::from("B")))];
    let mut fixture = Fixture::new(move |ui| {
        for (((inputs, id), value), label) in kept.iter().zip(&seen).zip(&values).zip(["First", "Second"]) {
            let out = Editor { common: Common::new(), inputs: inputs.clone(), value: Some(value.clone()), mask: false }.label(label).show(ui);
            id.set(out.id);
        }
    });
    fixture.settle();
    let (first, second) = (ids[0].get(), ids[1].get());
    fixture.frame(request(first.accesskit_id(), AccessAction::Focus, None)).settle();
    inputs.iter().for_each(|inputs| inputs.borrow_mut().clear());
    let mut events = request(second.accesskit_id(), AccessAction::ReplaceSelectedText, text("R"));
    events.push(Event::Text("x".into()));
    fixture.frame(events).settle();
    let typed = |inputs: &RefCell<Vec<EditorInput>>| -> Vec<String> {
        inputs.borrow().iter().filter_map(|input| if let EditorInput::Text(text) = input { Some(text.to_string()) } else { None }).collect()
    };
    assert!(typed(&inputs[0]).is_empty(), "the typing does not reach the editor that had the focus: {:?}", typed(&inputs[0]));
    assert_eq!(typed(&inputs[1]), ["R", "x"], "the typing after the replacement reaches the editor it focused");
}

#[trial]
fn key_input_after_a_selection_that_moves_the_focus_reaches_the_new_editor() {
    let mut wrong = Vec::new();
    for (what, typed, expected) in [
        ("text", Event::Text("x".into()), EditorInput::Text("x".into())),
        ("a key", key_press(egui::Key::ArrowLeft, egui::Modifiers::NONE), EditorInput::Move(NavMove::Back, MoveMods::PLAIN)),
    ] {
        let inputs = [Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new()))];
        let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
        let (kept, seen) = (inputs.clone(), ids.clone());
        let values = [Rc::new(RefCell::new(String::from("Alpha"))), Rc::new(RefCell::new(String::from("Beta")))];
        let mut fixture = Fixture::new(move |ui| {
            for (((inputs, id), value), label) in kept.iter().zip(&seen).zip(&values).zip(["First", "Second"]) {
                let out = Editor { common: Common::new(), inputs: inputs.clone(), value: Some(value.clone()), mask: false }.label(label).show(ui);
                id.set(out.id);
            }
        });
        fixture.settle();
        let (first, second) = (ids[0].get(), ids[1].get());
        fixture.frame(request(first.accesskit_id(), AccessAction::Focus, None)).settle();
        inputs.iter().for_each(|inputs| inputs.borrow_mut().clear());
        let mut events = select(&fixture, second, 1, 3);
        events.push(typed);
        fixture.frame(events).settle();
        let keyed = |inputs: &RefCell<Vec<EditorInput>>| -> Vec<EditorInput> {
            inputs
                .borrow()
                .iter()
                .filter(|input| matches!(input, EditorInput::Text(_) | EditorInput::Move(..) | EditorInput::Select { .. }))
                .cloned()
                .collect()
        };
        let (old, new) = (keyed(&inputs[0]), keyed(&inputs[1]));
        let selected_first = matches!(
            new.first(),
            Some(EditorInput::Select { anchor, focus, .. }) if anchor.line == 0 && anchor.byte == 1 && focus.line == 0 && focus.byte == 3
        );
        if !old.is_empty() || new.len() != 2 || !selected_first || new[1] != expected {
            wrong.push(format!("{what}: the editor that had the focus took {old:?}, the selected one {new:?}, not {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "key input after a selection that moves the focus reaches the selected editor: {wrong:#?}");
}

#[trial]
fn an_editor_selection_after_a_replacement_applies_before_a_later_focus_request() {
    let value = Rc::new(RefCell::new(String::from("AB")));
    let inputs = Rc::new(RefCell::new(Vec::new()));
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let (held, kept, seen) = (value.clone(), inputs.clone(), ids.clone());
    let mut other = String::from("Other");
    let mut fixture = Fixture::new(move |ui| {
        let out = Editor { common: Common::new(), inputs: kept.clone(), value: Some(held.clone()), mask: false }.label("Source").show(ui);
        seen[0].set(out.id);
        let out = Field {
            common: Common::new(),
            value: Bind::bound(&mut other),
            options: TextOptions::default(),
            codec: FieldCodec::default(),
            debug: None,
        }
        .label("Name")
        .show(ui);
        seen[1].set(out.response.id);
    });
    fixture.settle();
    let (editor, field) = (ids[0].get(), ids[1].get());
    fixture.frame(request(editor.accesskit_id(), AccessAction::Focus, None)).settle();
    inputs.borrow_mut().clear();
    let mut events = request(editor.accesskit_id(), AccessAction::ReplaceSelectedText, text("X"));
    events.extend(select(&fixture, editor, 1, 2));
    events.extend(request(field.accesskit_id(), AccessAction::Focus, None));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "XAB");
    let selections: Vec<_> = inputs.borrow().iter().filter(|input| matches!(input, EditorInput::Select { .. })).cloned().collect();
    assert_eq!(selections, vec![EditorInput::select(TextPos::new(0, 2), TextPos::new(0, 3))]);
    assert_eq!(fixture.tree().focused_key().raw(), field.accesskit_id().0);
}

#[trial]
fn cutting_repeated_text_preserves_a_deferred_selection_range() {
    for initial in ["aaaa", "\u{e9}\u{e9}\u{e9}\u{e9}"] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        *value.borrow_mut() = initial.to_owned();
        fixture.settle();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, id, 0, 1);
        fixture.frame(events).settle();
        let mut events = vec![Event::Cut];
        events.extend(select(&fixture, id, 2, 3));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("X")));
        fixture.frame(events).settle();
        let repeated: String = initial.chars().take(1).collect();
        assert_eq!(&*value.borrow(), &format!("{repeated}X{repeated}"));
    }
}

#[trial]
fn typing_a_repeated_character_preserves_a_deferred_selection_range() {
    for initial in ["aaaa", "\u{e9}\u{e9}\u{e9}\u{e9}"] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        *value.borrow_mut() = initial.to_owned();
        fixture.settle();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, id, 0, 0);
        fixture.frame(events).settle();
        let inserted: String = initial.chars().take(1).collect();
        let mut events = vec![Event::Text(inserted.clone())];
        events.extend(select(&fixture, id, 1, 2));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("X")));
        fixture.frame(events).settle();
        let expected = format!("{inserted}{inserted}X{}", initial.chars().skip(2).collect::<String>());
        assert_eq!(&*value.borrow(), &expected);
    }
}

#[trial]
fn repeated_typing_keeps_the_mapping_for_both_queued_selections() {
    for initial in ["aaaa", "\u{e9}\u{e9}\u{e9}\u{e9}"] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        *value.borrow_mut() = initial.to_owned();
        fixture.settle();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, id, 0, 0);
        fixture.frame(events).settle();
        let inserted: String = initial.chars().take(1).collect();
        let mut events = vec![Event::Text(inserted.clone())];
        events.extend(select(&fixture, id, 0, 0));
        events.push(Event::Text(inserted.clone()));
        events.extend(select(&fixture, id, 1, 2));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("X")));
        fixture.frame(events).settle();
        let expected = format!("{inserted}{inserted}{inserted}X{}", initial.chars().skip(2).collect::<String>());
        assert_eq!(&*value.borrow(), &expected);
    }
}

#[trial]
fn a_deferred_text_request_to_a_removed_run_uses_its_live_owner() {
    for action in [AccessAction::ReplaceSelectedText, AccessAction::SetValue, AccessAction::SetTextSelection] {
        let (mut fixture, value, id) = field(TextOptions { lines: Some(2), ..TextOptions::default() }, false);
        *value.borrow_mut() = String::from("A\nB");
        fixture.settle();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let owner = node(&fixture, id.accesskit_id()).expect("the field");
        let runs: Vec<_> = owner
            .children()
            .iter()
            .copied()
            .filter(|child| node(&fixture, *child).is_some_and(|run| run.role() == accesskit::Role::TextRun))
            .collect();
        assert_eq!(runs.len(), 2);
        let selection = accesskit::TextSelection {
            anchor: accesskit::TextPosition { node: runs[0], character_index: 1 },
            focus: accesskit::TextPosition { node: runs[1], character_index: 1 },
        };
        fixture.frame(request(id.accesskit_id(), AccessAction::SetTextSelection, Some(AccessData::SetTextSelection(selection)))).settle();
        let data = if action == AccessAction::SetTextSelection {
            Some(AccessData::SetTextSelection(accesskit::TextSelection {
                anchor: accesskit::TextPosition { node: runs[0], character_index: 0 },
                focus: accesskit::TextPosition { node: runs[0], character_index: 1 },
            }))
        } else {
            text("Y")
        };
        let mut events = vec![Event::Text("X".into())];
        events.extend(request(runs[1], action, data));
        fixture.frame(events);
        assert_eq!(&*value.borrow(), "AX");
        assert!(!node(&fixture, id.accesskit_id()).expect("the live owner").children().contains(&runs[1]));
        fixture.settle();
        if action == AccessAction::SetTextSelection {
            assert_eq!(fixture.tree().text_selection(id).map(|((_, a), (_, f))| (a, f)), Some((0, 1)));
        } else {
            let expected = if action == AccessAction::SetValue { "Y" } else { "AXY" };
            assert_eq!(&*value.borrow(), expected, "{action:?}");
        }
    }
}

#[trial]
fn a_selection_on_a_removed_run_preserves_the_focus_moved_by_tab() {
    let values = [Rc::new(RefCell::new(String::from("A\nB"))), Rc::new(RefCell::new(String::from("Other")))];
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let (held, seen) = (values.clone(), ids.clone());
    let mut fixture = Fixture::new(move |ui| {
        for ((value, id), label) in held.iter().zip(&seen).zip(["First", "Second"]) {
            let mut text = value.borrow_mut();
            let out = Field {
                common: Common::new(),
                value: Bind::bound(&mut *text),
                options: TextOptions { lines: Some(2), ..TextOptions::default() },
                codec: FieldCodec::default(),
                debug: None,
            }
            .label(label)
            .show(ui);
            id.set(out.response.id);
        }
    });
    fixture.settle();
    let first = ids[0].get();
    fixture.frame(request(first.accesskit_id(), AccessAction::Focus, None)).settle();
    let owner = node(&fixture, first.accesskit_id()).expect("the first field");
    let runs: Vec<_> =
        owner.children().iter().copied().filter(|child| node(&fixture, *child).is_some_and(|run| run.role() == accesskit::Role::TextRun)).collect();
    assert_eq!(runs.len(), 2);
    let selection = accesskit::TextSelection {
        anchor: accesskit::TextPosition { node: runs[0], character_index: 1 },
        focus: accesskit::TextPosition { node: runs[1], character_index: 1 },
    };
    fixture.frame(request(first.accesskit_id(), AccessAction::SetTextSelection, Some(AccessData::SetTextSelection(selection)))).settle();
    let selection = accesskit::TextSelection {
        anchor: accesskit::TextPosition { node: runs[0], character_index: 0 },
        focus: accesskit::TextPosition { node: runs[0], character_index: 1 },
    };
    let mut events = vec![Event::Text("X".into()), key_press(egui::Key::Tab, egui::Modifiers::NONE)];
    events.extend(request(runs[1], AccessAction::SetTextSelection, Some(AccessData::SetTextSelection(selection))));
    fixture.frame(events);
    assert_eq!(&*values[0].borrow(), "AX");
    assert!(!node(&fixture, first.accesskit_id()).expect("the edited field").children().contains(&runs[1]));
    fixture.settle();
    assert_eq!(fixture.tree().focused_key().raw(), ids[1].get().accesskit_id().0);
    assert_eq!(fixture.tree().text_selection(first).map(|((_, a), (_, f))| (a, f)), Some((1, 1)));
    fixture.frame(request(runs[0], AccessAction::SetTextSelection, Some(AccessData::SetTextSelection(selection)))).settle();
    assert_eq!(fixture.tree().focused_key().raw(), ids[1].get().accesskit_id().0);
    assert_eq!(fixture.tree().text_selection(first).map(|((_, a), (_, f))| (a, f)), Some((1, 1)));
    fixture.frame(vec![Event::Text("Z".into())]).settle();
    assert_eq!(&*values[0].borrow(), "AX");
    assert_eq!(&*values[1].borrow(), "OtherZ");
}

#[trial]
fn tab_after_a_deferred_selection_moves_focus_on_the_first_press() {
    for modifiers in [egui::Modifiers::NONE, egui::Modifiers::SHIFT] {
        let values = ["First", "Middle", "Last"].map(|text| Rc::new(RefCell::new(text.to_owned())));
        let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
        let (held, seen) = (values.clone(), ids.clone());
        let mut fixture = Fixture::new(move |ui| {
            for ((value, id), label) in held.iter().zip(&seen).zip(["First", "Middle", "Last"]) {
                let mut text = value.borrow_mut();
                let out = Field {
                    common: Common::new(),
                    value: Bind::bound(&mut *text),
                    options: TextOptions::default(),
                    codec: FieldCodec::default(),
                    debug: None,
                }
                .label(label)
                .show(ui);
                id.set(out.response.id);
            }
        });
        fixture.settle();
        let middle = ids[1].get();
        fixture.frame(request(middle.accesskit_id(), AccessAction::Focus, None)).settle();
        let mut events = vec![Event::Text("X".into())];
        events.extend(select(&fixture, middle, 1, 3));
        events.push(key_press(egui::Key::Tab, modifiers));
        fixture.frame(events).settle();
        let next = if modifiers.shift { 0 } else { 2 };
        assert_eq!(fixture.tree().focused_key().raw(), ids[next].get().accesskit_id().0);
        fixture.frame(vec![Event::Text("Y".into())]).settle();
        let expected = if modifiers.shift { "FirstY" } else { "LastY" };
        assert_eq!(&*values[next].borrow(), expected);
        assert_eq!(&*values[1].borrow(), "MiddleX");
    }
}

#[trial]
fn a_child_editor_defers_selection_until_after_its_ime_commit() {
    let windows = craft_ui_test_kit::windows::Windows::new();
    let child = egui::ViewportId::from_hash_of("selected_access_child");
    windows.root_info(egui::ViewportInfo { focused: Some(false), ..egui::ViewportInfo::default() });
    windows.focus(child);
    let value = Rc::new(RefCell::new(LINE.to_owned()));
    let inputs = Rc::new(RefCell::new(Vec::new()));
    let id = Cell::new(Id::NULL);
    let frame = |events| {
        windows.frame(vec![], events, |ui| {
            ui.ctx().show_viewport_immediate(child, egui::ViewportBuilder::default(), |ui, _| {
                let out = Editor { common: Common::new(), inputs: inputs.clone(), value: Some(value.clone()), mask: false }.label("Source").show(ui);
                id.set(out.id);
            });
        })
    };
    for _ in 0..3 {
        frame(vec![]);
    }
    frame(request(id.get().accesskit_id(), AccessAction::Focus, None));
    let out = frame(vec![]);
    let tree = &out.trees.iter().rev().find(|(viewport, _)| *viewport == child).expect("the child tree").1;
    let owner = tree.update().nodes.iter().find(|(node, _)| *node == id.get().accesskit_id()).expect("the editor node");
    let run = owner
        .1
        .children()
        .iter()
        .copied()
        .find(|node| tree.update().nodes.iter().any(|(at, node_data)| at == node && node_data.role() == accesskit::Role::TextRun))
        .expect("the editor text run");
    let selection = accesskit::TextSelection {
        anchor: accesskit::TextPosition { node: run, character_index: 1 },
        focus: accesskit::TextPosition { node: run, character_index: 2 },
    };
    inputs.borrow_mut().clear();
    let mut events = vec![Event::Ime(egui::ImeEvent::Commit("\u{e9}".into()))];
    events.extend(request(id.get().accesskit_id(), AccessAction::SetTextSelection, Some(AccessData::SetTextSelection(selection))));
    frame(events);
    assert_eq!(&*value.borrow(), "\u{e9}fn main");
    assert!(inputs.borrow().iter().all(|input| !matches!(input, EditorInput::Select { .. })));
    for _ in 0..3 {
        frame(vec![]);
    }
    let selections: Vec<EditorInput> = inputs.borrow().iter().filter(|input| matches!(input, EditorInput::Select { .. })).cloned().collect();
    assert_eq!(selections, vec![EditorInput::select(TextPos::new(0, 3), TextPos::new(0, 4))]);
}

#[trial]
fn an_editor_selection_held_after_tab_uses_current_character_boundaries() {
    let value = Rc::new(RefCell::new(LINE.to_owned()));
    let inputs = Rc::new(RefCell::new(Vec::new()));
    let id = Rc::new(Cell::new(Id::NULL));
    let (held, kept, seen) = (value.clone(), inputs.clone(), id.clone());
    let mut other = String::from("Other");
    let mut fixture = Fixture::new(move |ui| {
        let out = Editor { common: Common::new(), inputs: kept.clone(), value: Some(held.clone()), mask: false }.label("Source").show(ui);
        seen.set(out.id);
        Field { common: Common::new(), value: Bind::bound(&mut other), options: TextOptions::default(), codec: FieldCodec::default(), debug: None }
            .label("Name")
            .show(ui);
    });
    fixture.settle();
    let id = id.get();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    inputs.borrow_mut().clear();
    let mut events = request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("\u{e9}"));
    events.push(key_press(egui::Key::Tab, egui::Modifiers::NONE));
    events.extend(select(&fixture, id, 1, 2));
    fixture.frame(events);
    assert_eq!(&*value.borrow(), "\u{e9}fn main");
    assert!(inputs.borrow().iter().all(|input| !matches!(input, EditorInput::Select { .. })));
    fixture.settle();
    let expected = EditorInput::select(TextPos::new(0, 3), TextPos::new(0, 4));
    let selections: Vec<EditorInput> = inputs.borrow().iter().filter(|input| matches!(input, EditorInput::Select { .. })).cloned().collect();
    assert_eq!(selections, vec![expected], "the deferred selection is the one selection, at byte boundaries in the current line");
}

#[trial]
fn a_held_selection_after_a_repeated_insertion_keeps_the_original_character() {
    for initial in ["aaaa", "\u{e9}\u{e9}\u{e9}\u{e9}"] {
        let values = [Rc::new(RefCell::new(initial.to_owned())), Rc::new(RefCell::new(String::from("Other")))];
        let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
        let (held, seen) = (values.clone(), ids.clone());
        let mut fixture = Fixture::new(move |ui| {
            for ((value, id), label) in held.iter().zip(&seen).zip(["First", "Second"]) {
                let mut text = value.borrow_mut();
                let out = Field {
                    common: Common::new(),
                    value: Bind::bound(&mut *text),
                    options: TextOptions::default(),
                    codec: FieldCodec::default(),
                    debug: None,
                }
                .label(label)
                .show(ui);
                id.set(out.response.id);
            }
        });
        fixture.settle();
        let first = ids[0].get();
        fixture.frame(request(first.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, first, 0, 0);
        fixture.frame(events).settle();
        let inserted: String = initial.chars().take(1).collect();
        let mut events = request(first.accesskit_id(), AccessAction::ReplaceSelectedText, text(&inserted));
        events.push(key_press(egui::Key::Tab, egui::Modifiers::NONE));
        events.extend(select(&fixture, first, 0, 1));
        events.extend(request(first.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
        fixture.frame(events);
        assert_eq!(&*values[0].borrow(), &format!("{inserted}{initial}"), "the selection and second replacement wait for a later frame");
        fixture.settle();
        let expected = format!("{inserted}Y{}", initial.chars().skip(1).collect::<String>());
        assert_eq!(&*values[0].borrow(), &expected, "the held selection excludes the inserted character");
        assert_eq!(&*values[1].borrow(), "Other");
    }
}

#[trial]
fn a_selection_held_after_tab_uses_the_text_reported_when_it_arrived() {
    let values = [Rc::new(RefCell::new(String::from("Before"))), Rc::new(RefCell::new(String::from("Other")))];
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let (held, seen) = (values.clone(), ids.clone());
    let mut fixture = Fixture::new(move |ui| {
        for ((value, id), label) in held.iter().zip(&seen).zip(["First", "Second"]) {
            let mut text = value.borrow_mut();
            let out = Field {
                common: Common::new(),
                value: Bind::bound(&mut *text),
                options: TextOptions::default(),
                codec: FieldCodec::default(),
                debug: None,
            }
            .label(label)
            .show(ui);
            id.set(out.response.id);
        }
    });
    fixture.settle();
    let first = ids[0].get();
    fixture.frame(request(first.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, first, 1, 3);
    fixture.frame(events).settle();
    let mut events = request(first.accesskit_id(), AccessAction::ReplaceSelectedText, text("\u{e9}\u{e9}\u{e9}"));
    events.push(key_press(egui::Key::Tab, egui::Modifiers::NONE));
    events.extend(select(&fixture, first, 4, 5));
    events.extend(request(first.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
    fixture.frame(events).settle();
    assert_eq!(&*values[0].borrow(), "B\u{e9}\u{e9}\u{e9}oYe", "the held selection still selects the r of Before");
    assert_eq!(&*values[1].borrow(), "Other");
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
fn an_unchanged_ime_commit_preserves_a_selection_inside_the_preedit() {
    for marked in ["ka", "\u{e9}\u{1f600}"] {
        for (anchor, focus) in [(1, 3), (3, 1)] {
            let (mut fixture, value, id) = field(TextOptions::default(), false);
            fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
            let events = select(&fixture, id, 1, 1);
            fixture.frame(events).settle();
            fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: marked.into(), active_range_chars: None })]).settle();
            let mut events = vec![Event::Ime(egui::ImeEvent::Commit(marked.into()))];
            events.extend(select(&fixture, id, anchor, focus));
            events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
            fixture.frame(events).settle();
            assert_eq!(&*value.borrow(), "BYefore", "preedit {marked:?}, selection {anchor}..{focus}");
        }
    }
}

/// A truncated identical commit preserves selection of the prefix that is still displayed.
#[trial]
fn a_truncated_identical_ime_commit_preserves_a_selection_inside_its_retained_prefix() {
    for (limit, marked, expected) in [(2, "abc", "Yb"), (3, "😀bc", "Yb")] {
        for (anchor, focus) in [(0, 1), (1, 0)] {
            let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(limit), ..TextOptions::default() }, false);
            value.borrow_mut().clear();
            fixture.settle();
            fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
            fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: marked.into(), active_range_chars: None })]).settle();
            let mut events = vec![Event::Ime(egui::ImeEvent::Commit(marked.into()))];
            events.extend(select(&fixture, id, anchor, focus));
            events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
            fixture.frame(events).settle();
            assert_eq!(&*value.borrow(), expected, "preedit {marked:?}, selection {anchor}..{focus}");
        }
    }
}

/// A commit may equal the preedit before the budget is applied but remove all or part of it afterwards.
#[trial]
fn an_ime_commit_cut_by_the_utf16_budget_maps_the_reported_selection_past_the_preedit() {
    for (limit, marked, expected) in [(4, "😀", "aYc"), (5, "😀Z", "a😀Yc")] {
        for backwards in [false, true] {
            let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(limit), ..TextOptions::default() }, false);
            *value.borrow_mut() = "abc".into();
            fixture.settle();
            fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
            let at = select(&fixture, id, 1, 1);
            fixture.frame(at).settle();
            fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: marked.into(), active_range_chars: None })]).settle();
            let start = 1 + marked.chars().count();
            let (anchor, focus) = if backwards { (start + 1, start) } else { (start, start + 1) };
            let mut events = vec![Event::Ime(egui::ImeEvent::Commit(marked.into()))];
            events.extend(select(&fixture, id, anchor, focus));
            events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
            fixture.frame(events).settle();
            assert_eq!(&*value.borrow(), expected, "the reported b stays selected, limit {limit}, backwards {backwards}");
        }
    }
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
    let events = select(&fixture, id, 3, 1);
    fixture.frame(events).settle();
    let selected = fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
    assert_eq!(selected, Some((3, 1)), "the reversed selection retains both endpoints inside the preedit");
    let events = select(&fixture, id, 4, 5);
    fixture.frame(events).settle();
    let selected = fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
    assert_eq!(selected, Some((4, 5)), "the selection is reported in the shown text including the preedit");
    fixture.frame(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y"))).settle();
    assert_eq!(&*value.borrow(), "BeYore", "the replacement drops the composing text and replaces the shown \"f\"");
}

#[trial]
fn a_double_click_select_all_reports_the_final_composing_selection() {
    for (enabled, can_rerun) in [(false, true), (true, true), (false, false), (true, false)] {
        let (mut fixture, value, id) = field(TextOptions { double_click_selects_all: enabled, ..TextOptions::default() }, false);
        *value.borrow_mut() = "one two".to_owned();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        fixture.frame(select(&fixture, id, 0, 0)).settle();
        fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "ka ".into(), active_range_chars: None })]).settle();
        let run = node(&fixture, first_run(&fixture, id)).expect("the composing text run");
        let bounds = run.bounds().expect("text bounds");
        let x = run.character_positions().expect("character positions")[4] + run.character_widths().expect("character widths")[4] * 0.25;
        let pos = egui::pos2(bounds.x0 as f32 + x, ((bounds.y0 + bounds.y1) * 0.5) as f32);
        fixture.click_at(pos);
        fixture.frame(vec![pointer::press(pos)]);
        if !can_rerun {
            fixture.ctx().options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
        }
        let shapes = fixture.frame_shapes_with(vec![pointer::release(pos)]);
        let selected = |fixture: &Fixture| fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
        let expected = if enabled { (0, 10) } else { (3, 6) };
        assert_eq!(selected(&fixture), Some(expected), "the release pass reports the final selection with reruns {can_rerun}");
        let painted = if can_rerun || !enabled { shapes } else { fixture.frame_shapes() };
        assert_painted_selection(&painted, "ka one two", expected);
        fixture.settle();
        assert_eq!(selected(&fixture), Some(expected), "the selection survives another pass");
    }
}

#[trial]
fn a_focus_click_selects_all_the_displayed_composing_text() {
    for can_rerun in [true, false] {
        let (mut fixture, value, id) = field(TextOptions { select_on_focus: true, ..TextOptions::default() }, false);
        *value.borrow_mut() = "one two".to_owned();
        fixture.settle();
        let run = node(&fixture, first_run(&fixture, id)).expect("the text run");
        let bounds = run.bounds().expect("text bounds");
        let pos = egui::pos2((bounds.x0 + 4.0) as f32, ((bounds.y0 + bounds.y1) * 0.5) as f32);
        fixture.frame(vec![pointer::press(pos)]);
        if !can_rerun {
            fixture.ctx().options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
        }
        let preedit = Event::Ime(egui::ImeEvent::Preedit { text: "ka ".into(), active_range_chars: None });
        let shapes = fixture.frame_shapes_with(vec![preedit, pointer::release(pos)]);
        let selected = |fixture: &Fixture| fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
        assert_eq!(selected(&fixture), Some((0, 10)), "the focus click includes the composing text with reruns {can_rerun}");
        let painted = if can_rerun { shapes } else { fixture.frame_shapes() };
        let run = node(&fixture, first_run(&fixture, id)).expect("the composing text run");
        assert_painted_selection(&painted, run.value().expect("the displayed text"), (0, 10));
        fixture.settle();
        assert_eq!(selected(&fixture), Some((0, 10)), "the selection survives another pass");
    }
}

fn assert_painted_selection(shapes: &[egui::Shape], text: &str, (start, end): (usize, usize)) {
    let galley = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Text(shape) if shape.galley.text() == text => Some(&shape.galley),
            _ => None,
        })
        .expect("the field painted its displayed text in this frame");
    let row = &galley.rows[0];
    // The highlight fills the row height. Glyphs use the font atlas, and the preedit underline is below the top edge.
    let painted = row
        .row
        .visuals
        .mesh
        .vertices
        .iter()
        .filter(|vertex| vertex.uv == egui::epaint::WHITE_UV && vertex.pos.y.abs() < 0.01)
        .fold(egui::Rangef::NOTHING, |span, vertex| span.union(egui::Rangef::point(vertex.pos.x + row.pos.x)));
    let x = |index: usize| galley.pos_from_cursor(egui::text::CCursor::new(index)).min.x;
    assert!((painted.min - x(start)).abs() < 0.01 && (painted.max - x(end)).abs() < 0.01, "painted {painted:?} for selection {start}..{end}");
}

#[trial]
fn a_preedit_update_keeps_the_selection_boundary_after_the_marked_text() {
    for (updated, shown, end) in [("ZW", "aZWbc", 3), ("Z", "aZbc", 2), ("é界語", "aé界語bc", 4)] {
        for (anchor, focus, expected) in [
            (3, 4, (end, end + 1)),
            (4, 3, (end + 1, end)),
            (3, 3, (end, end)),
            (0, 3, (0, end)),
            (3, 0, (end, 0)),
            (0, 1, (0, 1)),
            (2, 4, (1, end + 1)),
            (1, 3, (1, 1)),
            (3, 1, (1, 1)),
            (2, 2, (1, 1)),
        ] {
            let (mut fixture, value, id) = field(TextOptions::default(), false);
            *value.borrow_mut() = "abc".to_owned();
            fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
            fixture.frame(select(&fixture, id, 1, 1)).settle();
            fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "XY".into(), active_range_chars: None })]).settle();
            fixture.frame(select(&fixture, id, anchor, focus)).settle();

            let shapes = fixture.frame_shapes_with(vec![Event::Ime(egui::ImeEvent::Preedit { text: updated.into(), active_range_chars: None })]);
            let selected = |fixture: &Fixture| fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
            assert_eq!(node(&fixture, first_run(&fixture, id)).expect("the updated composing run").value(), Some(shown));
            assert_eq!(selected(&fixture), Some(expected), "update {updated:?}, selection {anchor}..{focus}");
            if expected.0 != expected.1 {
                assert_painted_selection(&shapes, shown, (expected.0.min(expected.1), expected.0.max(expected.1)));
            }
            fixture.settle();
            assert_eq!(selected(&fixture), Some(expected), "the selection survives another pass");
        }
    }
}

#[trial]
fn a_changed_composition_does_not_restore_stale_selection_after_deleting() {
    for (updates, shown, expected) in
        [(&["XY"][..], "XYbc", (0, 2)), (&["Z"][..], "Zbc", (0, 0)), (&["ZW"][..], "ZWbc", (0, 0)), (&["", "XY"][..], "XYbc", (0, 0))]
    {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        *value.borrow_mut() = "abc".to_owned();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        fixture.frame(select(&fixture, id, 1, 1)).settle();
        fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "XY".into(), active_range_chars: None })]).settle();
        fixture.frame(select(&fixture, id, 1, 3)).settle();
        let mut events: Vec<_> =
            updates.iter().map(|&text| Event::Ime(egui::ImeEvent::Preedit { text: text.into(), active_range_chars: None })).collect();
        events.push(Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars: 1, after_chars: 0 }));
        fixture.frame(events).settle();
        assert_eq!(node(&fixture, first_run(&fixture, id)).expect("the updated composing run").value(), Some(shown));
        assert_eq!(
            fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus)),
            Some(expected),
            "only unchanged composing text retains its selection after {updates:?}"
        );
    }
}

#[trial]
fn a_surrounding_delete_preserves_the_saved_composing_selection() {
    // Each deletion and endpoint shape needs a fresh field and several passes to verify both the edit and restoration.
    for (before, after, split) in [(0, 0, false), (1, 0, false), (0, 1, false), (1, 1, false), (9, 9, false), (1, 1, true)] {
        for (anchor, focus) in [(1, 3), (3, 1), (0, 5), (5, 0), (2, 2)] {
            let (mut fixture, value, id) = field(TextOptions::default(), false);
            *value.borrow_mut() = "abc".to_owned();
            fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
            fixture.frame(select(&fixture, id, 1, 1)).settle();
            fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "XY".into(), active_range_chars: None })]).settle();
            fixture.frame(select(&fixture, id, anchor, focus)).settle();
            let deletes = if split {
                vec![
                    Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars: before, after_chars: 0 }),
                    Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars: 0, after_chars: after }),
                ]
            } else {
                vec![Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars: before, after_chars: after })]
            };
            fixture.frame(deletes);
            let shift = |at: usize| {
                let at = at.saturating_sub(before.min(1));
                at.min(5 - before.min(1) - after.min(2))
            };
            let expected = Some((shift(anchor), shift(focus)));
            let selected = |fixture: &Fixture| fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
            assert_eq!(selected(&fixture), expected, "delete {before}/{after}, selection {anchor}/{focus}");
            fixture.settle();
            assert_eq!(selected(&fixture), expected, "the rebased selection survives another pass");
        }
    }
}

#[trial]
fn a_multi_click_drag_keeps_its_granularity_while_composing() {
    for (clicks, pressed, dragged) in [(2, (3, 6), (3, 10)), (3, (0, 10), (0, 10))] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        *value.borrow_mut() = "one two".to_owned();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, id, 0, 0);
        fixture.frame(events).settle();
        fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "ka ".into(), active_range_chars: None })]).settle();

        let run_id = first_run(&fixture, id);
        let run = node(&fixture, run_id).expect("the composing text run");
        assert_eq!(run.value(), Some("ka one two"));
        let bounds = run.bounds().expect("the text run has bounds");
        let positions = run.character_positions().expect("character positions");
        let widths = run.character_widths().expect("character widths");
        let inside = |index: usize| {
            let x = positions.get(index).expect("character position") + widths.get(index).expect("character width") * 0.25;
            egui::pos2(bounds.x0 as f32 + x, ((bounds.y0 + bounds.y1) * 0.5) as f32)
        };
        let (start, end) = (inside(4), inside(8));
        let selection = |fixture: &Fixture| fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));

        for _ in 1..clicks {
            fixture.click_at(start);
        }
        fixture.frame(vec![pointer::press(start)]);
        assert_eq!(selection(&fixture), Some(pressed), "the last press starts the {clicks}-click selection");
        fixture.frame(vec![pointer::moved(end)]);
        assert_eq!(selection(&fixture), Some(dragged), "dragging into the middle of the next word keeps the {clicks}-click granularity");
        fixture.release_at(end);
    }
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
    for (anchor, focus) in [(100, 101), (0, 1), (1, 0), (0, 300), (300, 0)] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        *value.borrow_mut() = "x".repeat(300);
        fixture.settle();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let mut events = select(&fixture, id, anchor, focus);
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
        let changed = "z".repeat(300);
        *value.borrow_mut() = changed.clone();
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), &format!("{changed}Y"), "the bounded fallback collapses selection {anchor} to {focus}");
    }
}

#[trial]
fn a_large_bound_value_change_with_few_edits_keeps_an_interior_selection() {
    let long = "x".repeat(150);
    for (anchor, focus) in [(151, 152), (152, 151)] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        *value.borrow_mut() = format!("A{long}f{long}B");
        fixture.settle();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let mut events = select(&fixture, id, anchor, focus);
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
        *value.borrow_mut() = format!("C{long}f{long}D");
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), &format!("C{long}Y{long}D"), "the replacement goes over the f, selection {anchor} to {focus}");
    }
}

#[trial]
fn a_fully_replaced_bound_selection_collapses_after_the_inserted_text() {
    for middle in ["x".repeat(3), "x".repeat(300)] {
        let end = middle.chars().count() + 1;
        for (anchor, focus, expected) in [
            (0, 1, format!("CY{middle}D")),
            (1, 0, format!("CY{middle}D")),
            (end, end + 1, format!("C{middle}DY")),
            (end + 1, end, format!("C{middle}DY")),
            (1, end, String::from("CYD")),
            (end, 1, String::from("CYD")),
        ] {
            let (mut fixture, value, id) = field(TextOptions::default(), false);
            *value.borrow_mut() = format!("A{middle}B");
            fixture.settle();
            fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
            let mut events = select(&fixture, id, anchor, focus);
            events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
            *value.borrow_mut() = format!("C{middle}D");
            fixture.frame(events).settle();
            assert_eq!(&*value.borrow(), &expected, "the selection follows surviving characters from {anchor} to {focus}");
        }
    }
}

#[trial]
fn a_selection_requested_while_the_edit_menu_is_open_stays_when_focus_returns() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, id, 1, 3);
    fixture.frame(events).settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::ShowContextMenu, None)).settle();
    let events = select(&fixture, id, 4, 5);
    fixture.frame(events).settle();
    fixture.frame(vec![key_press(egui::Key::Escape, egui::Modifiers::NONE)]).settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y"))).settle();
    assert_eq!(&*value.borrow(), "BefoYe", "the replacement goes over the requested r, not the selection the menu kept");
}

#[trial]
fn an_ime_commit_past_a_shortened_value_maps_a_later_selection_after_it() {
    for (shortened, committed, expected) in [("B", "x", "BxY"), ("\u{e9}", "\u{1f600}", "\u{e9}\u{1f600}Y")] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, id, 6, 6);
        fixture.frame(events).settle();
        let mut events = request(id.accesskit_id(), AccessAction::SetValue, text(shortened));
        events.push(Event::Ime(egui::ImeEvent::Commit(committed.into())));
        events.extend(select(&fixture, id, 6, 6));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), expected, "the reported end follows the committed {committed}");
    }
}

#[trial]
fn an_ime_commit_past_a_shortened_draft_keeps_its_caret_clamped_when_the_draft_grows() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, id, 6, 6);
    fixture.frame(events).settle();
    let mut events = request(id.accesskit_id(), AccessAction::SetValue, text("\u{e9}"));
    events.push(Event::Ime(egui::ImeEvent::Commit("\u{1f600}".into())));
    events.extend(request(id.accesskit_id(), AccessAction::SetValue, text("\u{e9}\u{1f600}abcd")));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "\u{e9}\u{1f600}Yabcd", "the caret stays after the committed character when the draft grows");
}

#[trial]
fn canceling_preedit_past_a_shortened_value_keeps_the_reported_end_before_later_growth() {
    for shorten_bound_value in [false, true] {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, id, 6, 6);
        fixture.frame(events).settle();
        let mut events = if shorten_bound_value { Vec::new() } else { request(id.accesskit_id(), AccessAction::SetValue, text("B")) };
        events.push(Event::Ime(egui::ImeEvent::Preedit { text: "x".into(), active_range_chars: None }));
        events.extend(request(id.accesskit_id(), AccessAction::SetValue, text("B")));
        events.extend(select(&fixture, id, 6, 6));
        events.extend(request(id.accesskit_id(), AccessAction::SetValue, text("Bcd")));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
        if shorten_bound_value {
            *value.borrow_mut() = String::from("B");
        }
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), "BYcd", "the reported end stays after B, bound value shortened: {shorten_bound_value}");
    }
}

#[trial]
fn a_replacement_removes_rejected_draft_characters_before_sizing_its_room() {
    for (limit, draft, insert, expected) in [(3, "!Be", "X", "BeX"), (3, "!B", "XY", "BXY"), (8, "!Be", "X", "BeX")] {
        let (mut fixture, value, id, _) = inspected_field(TextOptions { limit: Some(limit), ..TextOptions::default() }, false, true);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let mut events = request(id.accesskit_id(), AccessAction::SetValue, text(draft));
        events.extend(select(&fixture, id, 6, 6));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text(insert)));
        fixture.frame(events).settle();
        assert_eq!(&*value.borrow(), expected, "the rejected ! takes no room, limit: {limit}, draft: {draft}");
    }
}

#[trial]
fn a_replacement_preserves_an_accepted_draft_under_the_limit() {
    let (mut fixture, value, id) = field(TextOptions { limit: Some(8), ..TextOptions::default() }, false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let mut events = request(id.accesskit_id(), AccessAction::SetValue, text("abc"));
    events.extend(select(&fixture, id, 6, 6));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("X")));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "abcX");
}

#[trial]
fn selecting_composing_text_past_a_shortened_draft_collapses_at_its_clamped_place() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, id, 6, 6);
    fixture.frame(events).settle();
    fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "x".into(), active_range_chars: None })]).settle();
    let mut events = select(&fixture, id, 6, 7);
    events.extend(request(id.accesskit_id(), AccessAction::SetValue, text("Bcd")));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
    *value.borrow_mut() = String::from("B");
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "BYcd", "the composing x selects no draft character after its place is clamped to the shortened end");
}

#[trial]
fn a_replacement_moves_the_selection_with_the_draft_cleanup() {
    let (mut fixture, value, id, _) = inspected_field(TextOptions { limit: Some(4), ..TextOptions::default() }, false, true);
    *value.borrow_mut() = String::from("abcd");
    fixture.settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let mut events = request(id.accesskit_id(), AccessAction::SetValue, text("!abcd"));
    events.extend(select(&fixture, id, 2, 3));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("X")));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "abXd", "the replacement goes over the reported c");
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
fn an_ime_insertion_maps_a_selection_held_after_a_key() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    fixture.frame(select(&fixture, id, 1, 1)).settle();
    let mut events = vec![Event::Ime(egui::ImeEvent::Commit("e".into())), key_press(egui::Key::ArrowLeft, egui::Modifiers::NONE)];
    events.extend(select(&fixture, id, 1, 2));
    events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
    fixture.frame(events);
    assert_eq!(&*value.borrow(), "Beefore", "the selection and replacement wait for the later pass");
    fixture.settle();
    assert_eq!(&*value.borrow(), "BeYfore", "the held selection follows the original character past the inserted one");
}

#[trial]
fn a_scroll_request_before_a_tab_does_not_hold_the_tab() {
    let values = [Rc::new(RefCell::new(String::from("Before"))), Rc::new(RefCell::new(String::from("Other")))];
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let (held, seen) = (values.clone(), ids.clone());
    let mut fixture = Fixture::new(move |ui| {
        for ((value, id), label) in held.iter().zip(&seen).zip(["First", "Second"]) {
            let mut text = value.borrow_mut();
            let out = Field {
                common: Common::new(),
                value: Bind::bound(&mut *text),
                options: TextOptions::default(),
                codec: FieldCodec::default(),
                debug: None,
            }
            .label(label)
            .show(ui);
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
    assert_eq!(&*values[0].borrow(), "Before", "the replayed commit does not reach the first field");
}

#[trial]
fn a_tab_after_a_replacement_in_one_frame_moves_focus_after_it() {
    let values = [Rc::new(RefCell::new(String::from("Before"))), Rc::new(RefCell::new(String::from("Other")))];
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let (held, seen) = (values.clone(), ids.clone());
    let mut fixture = Fixture::new(move |ui| {
        for ((value, id), label) in held.iter().zip(&seen).zip(["First", "Second"]) {
            let mut text = value.borrow_mut();
            let out = Field {
                common: Common::new(),
                value: Bind::bound(&mut *text),
                options: TextOptions::default(),
                codec: FieldCodec::default(),
                debug: None,
            }
            .label(label)
            .show(ui);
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
fn an_empty_commit_after_a_replacement_keeps_a_new_selection() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, id, 1, 3);
    fixture.frame(events).settle();
    fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "ka".to_owned(), active_range_chars: None })]).settle();
    let mut events = request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("XY"));
    events.extend(select(&fixture, id, 0, 1));
    events.push(Event::Ime(egui::ImeEvent::Commit(String::new())));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "BXYore", "the commit that ends the dropped composition deletes no selection");
}

#[trial]
fn a_key_after_a_dropped_empty_commit_reaches_the_field() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, id, 1, 3);
    fixture.frame(events).settle();
    fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "ka".to_owned(), active_range_chars: None })]).settle();
    let mut events = request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("XY"));
    events.extend(select(&fixture, id, 0, 1));
    events.push(Event::Ime(egui::ImeEvent::Commit(String::new())));
    fixture.frame(events);
    fixture.frame(vec![key_press(egui::Key::Backspace, egui::Modifiers::NONE)]).settle();
    assert_eq!(&*value.borrow(), "XYore", "the dropped commit guards no key of the next frame: Backspace deletes the selected B");
}

#[trial]
fn a_commit_applied_before_a_dropped_empty_commit_keeps_its_key_guard() {
    let run = |backspace| {
        let (mut fixture, value, id) = field(TextOptions::default(), false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        let events = select(&fixture, id, 1, 3);
        fixture.frame(events).settle();
        let mut events = vec![Event::Ime(egui::ImeEvent::Commit("ka".into()))];
        events.extend(select(&fixture, id, 0, 1));
        events.push(Event::Ime(egui::ImeEvent::Preedit { text: "z".into(), active_range_chars: None }));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("XY")));
        events.push(Event::Ime(egui::ImeEvent::Commit(String::new())));
        fixture.frame(events);
        let events = if backspace { vec![key_press(egui::Key::Backspace, egui::Modifiers::NONE)] } else { vec![] };
        fixture.frame(events).settle();
        value.take()
    };
    let expected = run(false);
    let actual = run(true);
    assert_eq!(actual, expected, "the commit applied before the selection request guards Backspace after the empty commit is dropped");
}

#[trial]
fn an_ime_commit_applies_before_a_replacement_moves_focus_to_another_field() {
    let values = [Rc::new(RefCell::new(String::from("Before"))), Rc::new(RefCell::new(String::new()))];
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let (held, seen) = (values.clone(), ids.clone());
    let mut fixture = Fixture::new(move |ui| {
        for ((value, id), label) in held.iter().zip(&seen).zip(["First", "Second"]) {
            let mut text = value.borrow_mut();
            let out = Field {
                common: Common::new(),
                value: Bind::bound(&mut *text),
                options: TextOptions::default(),
                codec: FieldCodec::default(),
                debug: None,
            }
            .label(label)
            .show(ui);
            id.set(out.response.id);
        }
    });
    fixture.settle();
    let (first, second) = (ids[0].get(), ids[1].get());
    fixture.frame(request(first.accesskit_id(), AccessAction::Focus, None)).settle();
    let events = select(&fixture, first, 1, 3);
    fixture.frame(events).settle();
    let mut events = vec![Event::Ime(egui::ImeEvent::Commit("ka".into()))];
    events.extend(request(second.accesskit_id(), AccessAction::ReplaceSelectedText, text("XY")));
    fixture.frame(events).settle();
    assert_eq!(&*values[0].borrow(), "Bkaore");
    assert_eq!(&*values[1].borrow(), "XY");
    assert_eq!(fixture.tree().focused_key().raw(), second.accesskit_id().0);
}

#[trial]
fn an_ime_commit_after_a_replacement_moves_with_the_focus() {
    let values = [Rc::new(RefCell::new(String::from("Before"))), Rc::new(RefCell::new(String::new()))];
    let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
    let (held, seen) = (values.clone(), ids.clone());
    let mut fixture = Fixture::new(move |ui| {
        for ((value, id), label) in held.iter().zip(&seen).zip(["First", "Second"]) {
            let out = Field {
                common: Common::new(),
                value: Bind::bound(&mut *value.borrow_mut()),
                options: TextOptions::default(),
                codec: FieldCodec::default(),
                debug: None,
            }
            .label(label)
            .show(ui);
            id.set(out.response.id);
        }
    });
    fixture.settle();
    let (first, second) = (ids[0].get(), ids[1].get());
    fixture.frame(request(first.accesskit_id(), AccessAction::Focus, None)).settle();
    let mut events = request(second.accesskit_id(), AccessAction::ReplaceSelectedText, text("XY"));
    events.push(Event::Ime(egui::ImeEvent::Commit("ka".into())));
    fixture.frame(events).settle();
    assert_eq!(fixture.tree().focused_key().raw(), second.accesskit_id().0, "the replacement focuses the second field");
    assert_eq!(&*values[0].borrow(), "Before", "the following commit leaves the first field alone");
    assert_eq!(&*values[1].borrow(), "XYka", "the following commit reaches the newly focused field");
}

#[trial]
fn a_child_field_keeps_its_ime_commit_before_a_replacement_moves_focus() {
    for action in [AccessAction::ReplaceSelectedText, AccessAction::SetValue] {
        let windows = craft_ui_test_kit::windows::Windows::new();
        let child = egui::ViewportId::from_hash_of("selected_access_child_replacement");
        windows.root_info(egui::ViewportInfo { focused: Some(false), ..egui::ViewportInfo::default() });
        windows.focus(child);
        let values = [RefCell::new(String::new()), RefCell::new(String::new())];
        let ids = [Cell::new(Id::NULL), Cell::new(Id::NULL)];
        let frame = |events| {
            windows.frame(vec![], events, |ui| {
                ui.ctx().show_viewport_immediate(child, egui::ViewportBuilder::default(), |ui, _| {
                    for ((value, id), label) in values.iter().zip(&ids).zip(["First", "Second"]) {
                        let mut text = value.borrow_mut();
                        let out = Field {
                            common: Common::new(),
                            value: Bind::bound(&mut *text),
                            options: TextOptions::default(),
                            codec: FieldCodec::default(),
                            debug: None,
                        }
                        .label(label)
                        .show(ui);
                        id.set(out.response.id);
                    }
                });
            })
        };
        for _ in 0..3 {
            frame(vec![]);
        }
        let (first, second) = (ids[0].get(), ids[1].get());
        frame(request(first.accesskit_id(), AccessAction::Focus, None));
        frame(vec![]);
        let mut events = vec![Event::Ime(egui::ImeEvent::Commit("ka".into()))];
        events.extend(request(second.accesskit_id(), action, text("XY")));
        frame(events);
        for _ in 0..3 {
            frame(vec![]);
        }
        let out = frame(vec![]);
        let tree = &out.trees.iter().rev().find(|(viewport, _)| *viewport == child).expect("the child tree").1;
        assert_eq!(&*values[0].borrow(), "ka");
        assert_eq!(&*values[1].borrow(), "XY");
        assert_eq!(tree.focused_key().raw(), second.accesskit_id().0);
    }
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
        let typed: Vec<String> =
            inputs.borrow().iter().filter_map(|input| if let EditorInput::Text(text) = input { Some(text.to_string()) } else { None }).collect();
        let expected: &[&str] = if read_only { &[] } else { &["After"] };
        assert_eq!(typed, expected, "read-only {read_only}: the editor's inputs are {:?}", inputs.borrow());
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

#[trial]
fn a_clipboard_paste_at_the_character_limit_preserves_unselected_text() {
    let options = TextOptions { limit: Some(7), ..TextOptions::default() };
    for ((anchor, focus), pasted, expected) in [((1, 3), "XYZW", "BXYZore"), ((3, 1), "éβ文Z", "Béβ文ore"), ((1, 1), "XY", "BXefore")] {
        let (mut fixture, value, id) = field(options.clone(), false);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        fixture.frame(select(&fixture, id, anchor, focus)).settle();
        fixture.frame(vec![Event::Paste(pasted.into())]).settle();
        assert_eq!(&*value.borrow(), expected, "paste over {anchor}..{focus} keeps the unselected text");
    }
}

/// Text an input method commits at the character limit is cut to the room beside the text around the selection, which
/// stays whole. A full field takes none of it.
#[trial]
fn an_ime_commit_at_the_character_limit_keeps_the_text_around_it() {
    let preedit = |composing: &str| Event::Ime(egui::ImeEvent::Preedit { text: composing.into(), active_range_chars: None });
    let commit = || Event::Ime(egui::ImeEvent::Commit("XYZW".into()));
    type Case = (&'static str, fn(Id) -> Vec<Event>);
    let cases: [Case; _] =
        [("alone", |_| Vec::new()), ("before a replacement", |id| request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Q")))];
    for (name, behind) in cases {
        for (limit, (anchor, focus), expected) in [(7, (1, 3), "BXYZore"), (7, (3, 1), "BXYZore"), (7, (1, 1), "BXefore"), (6, (1, 1), "Before")] {
            for composed in [vec![], vec![vec![preedit("XY")]], vec![vec![preedit("XYZW")]]] {
                let wanted = format!("{name}, limit {limit}, {anchor}..{focus}, composed before: {composed:?}");
                let (mut fixture, value, id) = field(TextOptions { limit: Some(limit), ..TextOptions::default() }, false);
                fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
                fixture.frame(select(&fixture, id, anchor, focus)).settle();
                for events in composed {
                    fixture.frame(events).settle();
                }
                let mut events = vec![commit()];
                events.extend(behind(id));
                fixture.frame(events).settle();
                assert_eq!(&*value.borrow(), expected, "{wanted}");
            }
        }
    }
}

/// Text typed over a composition's marked text takes only the room the character limit leaves, and the text behind the
/// caret stays.
#[trial]
fn text_typed_over_marked_text_at_the_character_limit_keeps_the_text_around_it() {
    for (limit, typed, expected) in [(4, "8", "1234"), (5, "8", "18234"), (5, "89", "18234")] {
        for same_frame in [false, true] {
            let options = TextOptions { limit: Some(limit), ..TextOptions::default() };
            let (mut fixture, value, id, _) = field_with_codec(options, false, "1234", FieldCodec::default());
            fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
            fixture.frame(select(&fixture, id, 1, 1)).settle();
            let mut events = vec![Event::Ime(egui::ImeEvent::Preedit { text: "7".into(), active_range_chars: None })];
            if !same_frame {
                fixture.frame(std::mem::take(&mut events)).settle();
            }
            events.push(Event::Text(typed.into()));
            fixture.frame(events).settle();
            assert_eq!(&*value.borrow(), expected, "limit {limit}, {typed} typed, same frame {same_frame}");
        }
    }
}

/// A composition that is still shown when the focus leaves the field is committed within the character limit.
#[trial]
fn a_composition_left_at_the_character_limit_keeps_the_text_around_it() {
    for ((anchor, focus), expected) in [((1, 3), "BXYZore"), ((1, 1), "BXefore")] {
        let values = [Rc::new(RefCell::new(String::from("Before"))), Rc::new(RefCell::new(String::new()))];
        let ids = [Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL))];
        let (held, seen) = (values.clone(), ids.clone());
        let mut fixture = Fixture::new(move |ui| {
            for ((value, id), label) in held.iter().zip(&seen).zip(["First", "Second"]) {
                let out = Field {
                    common: Common::new(),
                    value: Bind::bound(&mut *value.borrow_mut()),
                    options: TextOptions { limit: Some(7), ..TextOptions::default() },
                    codec: FieldCodec::default(),
                    debug: None,
                }
                .label(label)
                .show(ui);
                id.set(out.response.id);
            }
        });
        fixture.settle();
        let (first, second) = (ids[0].get(), ids[1].get());
        fixture.frame(request(first.accesskit_id(), AccessAction::Focus, None)).settle();
        fixture.frame(select(&fixture, first, anchor, focus)).settle();
        fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "XYZW".into(), active_range_chars: None })]).settle();
        fixture.frame(request(second.accesskit_id(), AccessAction::Focus, None)).settle();
        assert_eq!(fixture.tree().focused_key().raw(), second.accesskit_id().0, "the second field has the focus");
        assert_eq!(&*values[0].borrow(), expected, "{anchor}..{focus}");
        assert_eq!(&*values[1].borrow(), "");
    }
}

/// A character the field rejects uses none of the room for committed text, and a suffix the field keeps counts as text
/// around it.
#[trial]
fn an_ime_commit_at_the_character_limit_counts_only_what_the_field_keeps() {
    let bang = FieldCodec { reject_bang: true, ..FieldCodec::default() };
    let suffix = FieldCodec { suffix: Some(" m2"), ..FieldCodec::default() };
    for (limit, initial, codec, caret, committed, expected) in [(7, "Before", bang, 1, "!éZ", "Béefore"), (5, "1 m2", suffix, 1, "3456", "13 m2")] {
        let options = TextOptions { limit: Some(limit), ..TextOptions::default() };
        let (mut fixture, value, id, _) = field_with_codec(options, false, initial, codec);
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        fixture.frame(select(&fixture, id, caret, caret)).settle();
        fixture.frame(vec![Event::Ime(egui::ImeEvent::Commit(committed.into()))]).settle();
        assert_eq!(&*value.borrow(), expected, "{committed} in {initial}");
    }
}

/// Some hosts send composed text as typed text and as a commit in one frame. It enters once over the selection the
/// composition was shown in place of. Where the budget has no room for it, the selected text stays selected.
#[trial]
fn composed_text_that_also_arrives_as_typed_text_enters_once_or_leaves_the_selection() {
    let long = format!("abcde{}", "o".repeat(300));
    for (selected, expected) in [(5, long.clone()), (100, format!("XY{}", &long[100..]))] {
        let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(240), ..TextOptions::default() }, false);
        *value.borrow_mut() = long.clone();
        fixture.settle();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        fixture.frame(select(&fixture, id, 0, selected)).settle();
        fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "XY".into(), active_range_chars: None })]).settle();
        fixture.frame(vec![Event::Text("XY".into()), Event::Ime(egui::ImeEvent::Commit("XY".into()))]).settle();
        assert_eq!(&*value.borrow(), &expected, "{selected} characters selected");
        let selection = fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
        let wanted = if selected == 5 { (0, 5) } else { (2, 2) };
        assert_eq!(selection, Some(wanted), "{selected} characters selected");
    }
}

/// The 240-code-unit boundary accepts a whole-character prefix through the actual paste route.
#[trial]
fn a_240_unit_paste_preserves_complete_characters_and_the_caret() {
    for (input, expected) in [
        ("A".repeat(600), "A".repeat(240)),
        ("ä".repeat(300), "ä".repeat(240)),
        ("字".repeat(300), "字".repeat(240)),
        (format!("{}{}", "😀".repeat(150), "Z".repeat(10)), "😀".repeat(120)),
    ] {
        let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(240), ..TextOptions::default() }, false);
        value.borrow_mut().clear();
        fixture.settle();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        fixture.frame(vec![Event::Paste(input)]).settle();
        assert_eq!(&*value.borrow(), &expected);
        fixture.frame(vec![Event::Text("Q".into())]).settle();
        assert_eq!(&*value.borrow(), &expected, "later input cannot displace the accepted prefix");
        fixture.frame(vec![key_press(egui::Key::Backspace, egui::Modifiers::NONE)]).settle();
        let mut shorter = expected;
        shorter.pop();
        assert_eq!(&*value.borrow(), &shorter, "the caret follows the accepted whole characters");
    }
}

#[trial]
fn a_limited_clipboard_paste_keeps_valid_text_after_a_rejected_character() {
    let options = TextOptions { limit: Some(7), ..TextOptions::default() };
    let (mut fixture, value, id, _) = inspected_field(options, false, true);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    fixture.frame(select(&fixture, id, 6, 6)).settle();
    fixture.frame(vec![Event::Paste("!é".into())]).settle();
    assert_eq!(&*value.borrow(), "Beforeé", "the rejected character uses none of the room for the paste");
}

#[trial]
fn a_limited_clipboard_paste_uses_room_freed_by_rejected_draft_text() {
    let options = TextOptions { limit: Some(3), ..TextOptions::default() };
    let (mut fixture, value, id, _) = inspected_field(options, false, true);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    fixture.frame(select(&fixture, id, 6, 6)).settle();
    let mut events = request(id.accesskit_id(), AccessAction::SetValue, text("!Be"));
    events.push(Event::Paste("X".into()));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "BeX", "the rejected draft character uses none of the room for the paste");
}

#[trial]
fn a_limited_clipboard_paste_keeps_a_suffix_retained_by_the_draft_filter() {
    let options = TextOptions { limit: Some(5), ..TextOptions::default() };
    let codec = FieldCodec { suffix: Some(" m2"), ..FieldCodec::default() };
    let (mut fixture, value, id, _) = field_with_codec(options, false, "1 m2", codec);
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    fixture.frame(select(&fixture, id, 1, 1)).settle();
    fixture.frame(vec![Event::Paste("3456".into())]).settle();
    assert_eq!(&*value.borrow(), "13 m2");
    let selection = fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
    assert_eq!(selection, Some((2, 2)), "the caret stays between the inserted digit and the suffix");
}

#[trial]
fn a_utf16_budget_preserves_existing_text_and_refuses_a_partial_pair_prefix() {
    let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(240), ..TextOptions::default() }, false);
    *value.borrow_mut() = "A".repeat(200);
    fixture.settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    fixture.frame(select(&fixture, id, 200, 200)).settle();
    fixture.frame(vec![Event::Paste("B".repeat(200))]).settle();
    let expected = format!("{}{}", "A".repeat(200), "B".repeat(40));
    assert_eq!(&*value.borrow(), &expected);
    fixture.frame(vec![Event::Text("C".repeat(200))]).settle();
    assert_eq!(&*value.borrow(), &expected);

    *value.borrow_mut() = "A".repeat(239);
    fixture.settle();
    fixture.frame(select(&fixture, id, 0, 0)).settle();
    fixture.frame(vec![Event::Paste("😀Z".into())]).settle();
    assert_eq!(&*value.borrow(), &"A".repeat(239), "an unfitting first character does not admit a later one");
}

/// A value can be longer than the budget from before. Text entered over a selection in it is refused as long as the rest
/// fills the budget, and the selected text is not lost.
#[trial]
fn a_utf16_budget_keeps_the_selected_text_it_takes_no_replacement_for() {
    let long = format!("abcde{}", "o".repeat(300));
    let entered: [fn(&Fixture, Id) -> Vec<Event>; 3] = [
        |_, _| vec![Event::Text("XY".into())],
        |_, _| vec![Event::Paste("XY".into())],
        |_, id| request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("XY")),
    ];
    for enter in entered {
        for (selected, expected) in [(5, long.clone()), (100, format!("XY{}", &long[100..]))] {
            let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(240), ..TextOptions::default() }, false);
            *value.borrow_mut() = long.clone();
            fixture.settle();
            fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
            fixture.frame(select(&fixture, id, 0, selected)).settle();
            fixture.frame(enter(&fixture, id)).settle();
            assert_eq!(&*value.borrow(), &expected, "{selected} characters selected");
        }
    }
}

/// A composition over a selection that a `ReplaceSelectedText` request ends does not delete the characters it was shown
/// in place of when the request's text is refused: they stay selected. Text that fits replaces them.
#[trial]
fn a_refused_replacement_during_a_composition_keeps_the_text_it_started_over() {
    let long = format!("abcde{}", "o".repeat(300));
    let composed = Event::Ime(egui::ImeEvent::Preedit { text: "ka".into(), active_range_chars: None });
    for same_frame in [false, true] {
        for (selected, expected) in [(5, long.clone()), (100, format!("XY{}", &long[100..]))] {
            for (anchor, focus) in [(0, selected), (selected, 0)] {
                let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(240), ..TextOptions::default() }, false);
                *value.borrow_mut() = long.clone();
                fixture.settle();
                fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
                fixture.frame(select(&fixture, id, anchor, focus)).settle();
                let mut events = vec![composed.clone()];
                if !same_frame {
                    fixture.frame(std::mem::take(&mut events)).settle();
                }
                events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("XY")));
                fixture.frame(events).settle();
                let wanted = format!("{selected} characters, {anchor}..{focus}, same frame {same_frame}");
                assert_eq!(&*value.borrow(), &expected, "{wanted}");
                if selected == 5 {
                    let selection = fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
                    assert_eq!(selection, Some((anchor, focus)), "the refused text leaves the selection: {wanted}");
                }
            }
        }
    }
}

/// Ctrl+Y is egui's own redo: it puts back a value longer than the budget whole (photocraft#28441).
#[trial]
fn redo_with_ctrl_y_does_not_cut_a_value_past_a_utf16_budget() {
    let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(4), ..TextOptions::default() }, false);
    fixture.os(craft_host::target::Os::Linux);
    *value.borrow_mut() = "abcdefgh".into();
    fixture.settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    fixture.frame(select(&fixture, id, 8, 8)).settle();
    fixture.key(egui::Key::Backspace, egui::Modifiers::NONE).settle();
    fixture.key(egui::Key::Z, egui::Modifiers::COMMAND).settle();
    assert_eq!(&*value.borrow(), "abcdefgh", "undone");
    fixture.key(egui::Key::Y, egui::Modifiers::COMMAND).settle();
    assert_eq!(&*value.borrow(), "abcdefg", "redone");
}

/// Text that is refused leaves the selection too, so shorter text entered next still replaces it.
#[trial]
fn text_a_utf16_budget_refuses_leaves_the_selection() {
    let entered: [fn(Id) -> Vec<Event>; 5] = [
        |_| vec![Event::Text("\u{1F600}".into())],
        // The second text of the pass goes to the caret egui left after the selection, and is refused there.
        |_| vec![Event::Text("\u{1F600}".into()), Event::Text("Y".into())],
        |_| vec![Event::Paste("\u{1F600}".into())],
        |_| vec![Event::Ime(egui::ImeEvent::Commit("\u{1F600}".into()))],
        |id| request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("\u{1F600}")),
    ];
    for (way, enter) in entered.into_iter().enumerate() {
        for (anchor, focus) in [(0, 2), (2, 0)] {
            let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(2), ..TextOptions::default() }, false);
            *value.borrow_mut() = "abc".into();
            fixture.settle();
            fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
            fixture.frame(select(&fixture, id, anchor, focus)).settle();
            fixture.frame(enter(id)).settle();
            assert_eq!(&*value.borrow(), "abc", "way {way}, {anchor}..{focus}");
            let selection = fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
            assert_eq!(selection, Some((anchor, focus)), "way {way}");
            fixture.frame(vec![Event::Text("Y".into())]).settle();
            assert_eq!(&*value.borrow(), "Yc", "way {way}, {anchor}..{focus}");
        }
    }
}

/// A value set through assistive technology none of which fits the budget changes nothing; an empty one still clears.
#[trial]
fn a_value_a_utf16_budget_takes_nothing_of_changes_nothing() {
    let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(1), ..TextOptions::default() }, false);
    *value.borrow_mut() = "abc".into();
    fixture.settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::SetValue, text("\u{1F600}"))).settle();
    assert_eq!(&*value.borrow(), "abc");
    fixture.frame(request(id.accesskit_id(), AccessAction::SetValue, text(""))).settle();
    assert_eq!(&*value.borrow(), "");
}

/// Refused text from assistive technology does not end the edit either: the typed draft stays open, and Escape drops it.
#[trial]
fn a_replacement_a_utf16_budget_refuses_commits_no_draft() {
    let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(2), ..TextOptions::default() }, false);
    *value.borrow_mut() = "a".into();
    fixture.settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    fixture.frame(select(&fixture, id, 1, 1)).settle();
    fixture.frame(vec![Event::Text("b".into())]).settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("c"))).settle();
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert_eq!(&*value.borrow(), "a");
}

/// A composition over a selection that is refused when it is committed gives the selection back with its direction, and
/// a selection request in the same frame selects what was reported.
#[trial]
fn a_composition_a_utf16_budget_refuses_gives_the_selection_back() {
    let composed = |composing: &str| Event::Ime(egui::ImeEvent::Preedit { text: composing.into(), active_range_chars: None });
    for (requested, updates) in [(false, 1), (true, 1), (true, 2)] {
        for (anchor, focus) in [(0, 2), (2, 0)] {
            let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(2), ..TextOptions::default() }, false);
            *value.borrow_mut() = "abc".into();
            fixture.settle();
            fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
            fixture.frame(select(&fixture, id, anchor, focus)).settle();
            let mut events: Vec<Event> = ["\u{1F600}\u{1F600}", "\u{1F600}"][2 - updates..].iter().map(|text| composed(text)).collect();
            events.push(Event::Ime(egui::ImeEvent::Commit("\u{1F600}".into())));
            if requested {
                events.extend(select(&fixture, id, anchor, focus));
            }
            fixture.frame(events).settle();
            assert_eq!(&*value.borrow(), "abc", "{anchor}..{focus}, requested {requested}, {updates} updates");
            let selection = fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
            assert_eq!(selection, Some((anchor, focus)), "requested {requested}, {updates} updates");
        }
    }
}

/// Some platforms clear the composing text right before they commit it. A commit refused then gives the selected text back.
#[trial]
fn a_refused_commit_after_a_cleared_composition_keeps_the_selected_text() {
    let composed = |composing: &str| Event::Ime(egui::ImeEvent::Preedit { text: composing.into(), active_range_chars: None });
    let commit = || Event::Ime(egui::ImeEvent::Commit("\u{1F600}".into()));
    let frames = [vec![vec![composed("\u{1F600}"), composed(""), commit()]], vec![vec![composed("\u{1F600}")], vec![composed(""), commit()]]];
    for frames in frames {
        let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(2), ..TextOptions::default() }, false);
        *value.borrow_mut() = "abc".into();
        fixture.settle();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        fixture.frame(select(&fixture, id, 2, 0)).settle();
        for events in frames {
            fixture.frame(events).settle();
        }
        assert_eq!(&*value.borrow(), "abc");
        let selection = fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
        assert_eq!(selection, Some((2, 0)));
    }
}

/// A replacement that is refused ends the composition it came in, and the commit the input method still sends for that
/// composition does not touch the selected text.
#[trial]
fn a_late_commit_of_a_composition_a_refused_replacement_ended_changes_nothing() {
    let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(2), ..TextOptions::default() }, false);
    *value.borrow_mut() = "abc".into();
    fixture.settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    fixture.frame(select(&fixture, id, 0, 2)).settle();
    fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "Y".into(), active_range_chars: None })]).settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("\u{1F600}"))).settle();
    fixture.frame(vec![Event::Ime(egui::ImeEvent::Commit("Y".into()))]).settle();
    assert_eq!(&*value.borrow(), "abc", "the composition had ended");
}

/// A selection request between a composition and its refused commit already recorded the composing text, which the
/// refusal then adds to and does not take away.
#[trial]
fn a_refused_commit_after_a_selection_request_keeps_the_changes_the_request_recorded() {
    let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(2), ..TextOptions::default() }, false);
    *value.borrow_mut() = "abc".into();
    fixture.settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    fixture.frame(select(&fixture, id, 0, 2)).settle();
    let mut events = vec![Event::Ime(egui::ImeEvent::Preedit { text: "\u{1F600}".into(), active_range_chars: None })];
    events.extend(select(&fixture, id, 0, 2));
    events.push(Event::Ime(egui::ImeEvent::Commit("\u{1F600}".into())));
    events.extend(select(&fixture, id, 3, 3));
    fixture.frame(events).settle();
    assert_eq!(&*value.borrow(), "abc");
    let selection = fixture.tree().text_selection(id).map(|((_, anchor), (_, focus))| (anchor, focus));
    assert_eq!(selection, Some((3, 3)), "the last request is served");
}

#[trial]
fn a_field_without_a_utf16_budget_keeps_the_existing_character_semantics() {
    let (mut fixture, value, id) = field(TextOptions::default(), false);
    value.borrow_mut().clear();
    fixture.settle();
    fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
    let input = "😀".repeat(240);
    fixture.frame(vec![Event::Paste(input.clone())]).settle();
    assert_eq!(&*value.borrow(), &input);
    assert_eq!(value.borrow().encode_utf16().count(), 480);
}

#[trial]
fn a_deferred_selection_survives_a_truncated_ime_commit_across_a_same_field_press() {
    for backwards in [false, true] {
        let (mut fixture, value, id) = field(TextOptions { max_utf16_units: Some(3), ..TextOptions::default() }, false);
        *value.borrow_mut() = "bc".into();
        fixture.settle();
        fixture.frame(request(id.accesskit_id(), AccessAction::Focus, None)).settle();
        fixture.frame(select(&fixture, id, 0, 0)).settle();
        fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "ab".into(), active_range_chars: None })]).settle();
        let bounds = node(&fixture, id.accesskit_id()).expect("the field").bounds().expect("the field bounds");
        let at = egui::pos2(((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32);
        let (anchor, focus) = if backwards { (3, 2) } else { (2, 3) };
        let mut events = vec![
            // A press defers later events: commit first, leaving only the access requests to replay.
            Event::Ime(egui::ImeEvent::Commit("ab".into())),
            Event::PointerMoved(at),
            Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ];
        events.extend(select(&fixture, id, anchor, focus));
        events.extend(request(id.accesskit_id(), AccessAction::ReplaceSelectedText, text("Y")));
        fixture.frame(events);
        assert_eq!(&*value.borrow(), "abc", "the commit runs before the deferred requests");
        fixture.settle();
        assert_eq!(&*value.borrow(), "aYc", "the original b remains selected, backwards {backwards}");
    }
}
