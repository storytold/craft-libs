//! The stroke editor's dash fields: typing in the blank after the pattern adds an entry, clearing a later field ends
//! the pattern there, and the first field never clears. Its Caps row on a solid closed path: disabled by default,
//! enabled with `caps_on_closed`. Its labeled rows in a host's group: a label column of their own by default, the
//! host group's with `host_labels`. The tooltips of its dash and gap fields. A change of its edit target: the typed value and the invalid edit it drops.
//! Its number fields over two strokes: an empty field gives each stroke its own number back. Two of its controls that
//! report in one pass.

use craft_behavior::EditEvent;
use craft_draw::ui::stroke::{LineCap, LineStyle, StrokeEditor, StrokeField, StrokeSections, StrokeStyle, StrokeWords};
use craft_i18n::WordSet as _;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Key, Modifiers, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The panel editor over a style with `dashes`, and the style it writes through to.
fn editor(dashes: Vec<f32>) -> (Fixture, Rc<RefCell<StrokeStyle>>) {
    let style = Rc::new(RefCell::new(StrokeStyle { dashes, ..StrokeStyle::default() }));
    let shown = Rc::clone(&style);
    let mut fixture = Fixture::new(move |ui| {
        let mut style = shown.borrow_mut();
        let _ = StrokeEditor::new("Stroke", Bind::bound(&mut *style)).sections(StrokeSections::PANEL).show(ui);
    });
    fixture.settle();
    (fixture, style)
}

/// Replaces the text of the field named `label` with `text` (empty clears it) and commits it with Enter.
fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the editor shows {label}"));
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    if text.is_empty() {
        fixture.key(Key::Backspace, Modifiers::NONE);
    } else {
        fixture.type_text(text);
    }
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(3);
}

/// Two controls that report in one pass both change the style, and `event_fields` names the control of each event.
#[trial]
fn two_controls_that_report_in_the_same_pass_both_change_the_stroke() {
    let style = Rc::new(RefCell::new(StrokeStyle::default()));
    let passes = Rc::new(RefCell::new(Vec::new()));
    let (shown, log) = (Rc::clone(&style), Rc::clone(&passes));
    let mut fixture = Fixture::new(move |ui| {
        let given = shown.borrow().clone();
        let out = StrokeEditor::new("Stroke", Bind::given(given)).sections(StrokeSections::PANEL).caps_on_closed(true).show(ui);
        assert_eq!(out.events.len(), out.event_fields.len(), "each event has its field");
        assert_eq!(out.field, out.event_fields.first().copied());
        for event in out.events.iter() {
            event.apply(&mut *shown.borrow_mut());
        }
        if !out.event_fields.is_empty() {
            log.borrow_mut().push(out.event_fields);
        }
    });
    fixture.settle();
    let limit = fixture.by_label("Miter limit").expect("the Miter limit field");
    let square = fixture.by_label("Square").expect("the Square cap");
    fixture.frame(vec![access_request_on(AccessActionKind::SetValue(12.0), &limit), access_request_on(AccessActionKind::Click, &square)]);
    fixture.settle();
    assert_eq!(*style.borrow(), StrokeStyle { cap: LineCap::Square, miter_limit: 12.0, ..StrokeStyle::default() }, "both edits apply");
    let mut fields = passes.borrow().first().cloned().expect("the editor reports the edits");
    fields.dedup();
    assert_eq!(fields, [StrokeField::Cap, StrokeField::MiterLimit], "one pass reports both, in the order of the rows");
}

/// A line style picked in the pass in which a dash, a gap or the dash offset is canceled or deleted stays as it is picked:
/// the field does not put its own number into the new pattern.
#[trial]
fn a_line_style_picked_while_a_dash_field_is_canceled_keeps_its_pattern() {
    let start = StrokeStyle { dashes: vec![4.0, 2.0], dash_offset: 1.0, ..StrokeStyle::default() };
    // The check of a dashed stroke makes it solid.
    for (pick, left) in [("Dotted", LineStyle::Dotted), ("Dashed line", LineStyle::Solid)] {
        for label in ["Dash 1", "Gap 1", "Dash offset"] {
            for end in [Key::Escape, Key::Backspace] {
                let case = format!("{pick}, {end:?} in {label}");
                let style = Rc::new(RefCell::new(start.clone()));
                let shown = Rc::clone(&style);
                let mut fixture = Fixture::new(move |ui| {
                    let mut style = shown.borrow_mut();
                    let _ = StrokeEditor::new("Stroke", Bind::bound(&mut *style)).sections(StrokeSections::PANEL | StrokeSections::PRESETS).show(ui);
                });
                fixture.room(vec2(400.0, 800.0)).settle();
                let field = fixture.by_label(label).unwrap_or_else(|| panic!("the editor shows {label}"));
                fixture.click(&field);
                fixture.key(Key::A, Modifiers::COMMAND).type_text("9").settle();
                assert_ne!(*style.borrow(), start, "{case}: the typed number applies");
                let pick = fixture.by_label(pick).unwrap_or_else(|| panic!("the editor shows {pick}"));
                fixture.frame(vec![access_request_on(AccessActionKind::Click, &pick), key_press(end, Modifiers::NONE)]).settle();
                assert_eq!(*style.borrow(), start.with_line_style(left), "{case}");
            }
        }
    }
}

/// The panel editor over a solid closed path, with `caps_on_closed` as given, and the style it writes through to.
fn closed_editor(caps_on_closed: bool) -> (Fixture, Rc<RefCell<StrokeStyle>>) {
    let style = Rc::new(RefCell::new(StrokeStyle::default()));
    let shown = Rc::clone(&style);
    let mut fixture = Fixture::new(move |ui| {
        let mut style = shown.borrow_mut();
        let _ = StrokeEditor::new("Stroke", Bind::bound(&mut *style))
            .sections(StrokeSections::PANEL)
            .closed(true)
            .caps_on_closed(caps_on_closed)
            .show(ui);
    });
    fixture.settle();
    (fixture, style)
}

#[trial]
fn caps_on_closed_keeps_the_cap_buttons_enabled_on_a_solid_closed_path() {
    let (mut fixture, style) = closed_editor(false);
    let square = fixture.by_label("Square").expect("the editor shows Square");
    assert!(fixture.tree().is_disabled_key(square.node), "by default Caps is disabled for a solid closed path");
    fixture.click(&square);
    fixture.idle(3);
    assert_ne!(style.borrow().cap, LineCap::Square, "a disabled cap button does not change the cap");

    let (mut fixture, style) = closed_editor(true);
    let square = fixture.by_label("Square").expect("the editor shows Square");
    assert!(!fixture.tree().is_disabled_key(square.node), "with caps_on_closed Caps is enabled");
    fixture.click(&square);
    fixture.idle(3);
    assert_eq!(style.borrow().cap, LineCap::Square, "the cap button sets the cap");
}

/// The label of the host group's own row: longer than every label of the editor.
const HOST_ROW: &str = "Arrowheads and profile";

/// A host group with one long-labeled row, [`HOST_ROW`], over the editor with `sections` and `host_labels` as given,
/// on a dashed path.
fn hosted_editor(sections: StrokeSections, host_labels: bool) -> Fixture {
    let style = Rc::new(RefCell::new(StrokeStyle { dashes: vec![4.0, 2.0], ..StrokeStyle::default() }));
    let mut fixture = Fixture::new(move |ui| {
        let mut style = style.borrow_mut();
        FieldGroup::new("Host").show(ui, |ui, _| {
            Field::new(HOST_ROW).show(ui, |ui, _| {
                NumberField::new(HOST_ROW, Bind::given(Some(1.0))).show(ui);
            });
            let _ = StrokeEditor::new("Stroke", Bind::bound(&mut *style)).sections(sections).host_labels(host_labels).show(ui);
        });
    });
    fixture.settle();
    fixture
}

/// The x where the control named `label` starts.
fn control_start(fixture: &Fixture, label: &str) -> f32 {
    fixture.by_label(label).unwrap_or_else(|| panic!("{label:?} names its control")).rect.min.x
}

#[trial]
fn host_labels_start_the_editor_rows_at_the_host_groups_control_edge() {
    /// How far two edges may differ and still line up, in points.
    const SLACK: f32 = 0.5;
    let selects = StrokeSections::DASHES | StrokeSections::DASH_ALIGN | StrokeSections::OPACITY;
    let fixture = hosted_editor(selects, true);
    let edge = control_start(&fixture, HOST_ROW);
    for name in ["Alignment", "Caps", "Corners", "Miter limit", "Opacity", "Dash offset", "Align dashes"] {
        let at = control_start(&fixture, name);
        assert!((at - edge).abs() <= SLACK, "{name:?} starts at the host group's control edge: {at} {edge}");
    }

    let fixture = hosted_editor(StrokeSections::PANEL, true);
    let edge = control_start(&fixture, HOST_ROW);
    for name in ["Miter limit", "Dash offset"] {
        let at = control_start(&fixture, name);
        assert!((at - edge).abs() <= SLACK, "{name:?} starts at the host group's control edge with icon rows: {at} {edge}");
    }

    let fixture = hosted_editor(selects, false);
    let edge = control_start(&fixture, HOST_ROW);
    for name in ["Alignment", "Caps", "Corners", "Miter limit", "Opacity", "Dash offset"] {
        let at = control_start(&fixture, name);
        assert!(at < edge - SLACK, "by default {name:?} keeps the editor's own label column: {at} {edge}");
    }
}

#[trial]
fn dash_fields_add_after_the_pattern_and_a_cleared_field_ends_it() {
    let (mut fixture, style) = editor(vec![4.0, 2.0]);
    type_into(&mut fixture, "Dash 2", "3");
    assert_eq!(style.borrow().dashes, [4.0, 2.0, 3.0], "the blank after the pattern adds an entry");
    type_into(&mut fixture, "Gap 1", "");
    assert_eq!(style.borrow().dashes, [4.0], "clearing the second field ends the pattern there");
    type_into(&mut fixture, "Dash 1", "");
    assert_eq!(style.borrow().dashes, [4.0], "the first field never clears");
}

/// The tooltip of the dash or gap field named `label`, read as its accessible description.
fn dash_tip(fixture: &Fixture, label: &str) -> String {
    let node = fixture.by_label(label).unwrap_or_else(|| panic!("the editor shows {label}")).node;
    fixture.tree().description_of(node).unwrap_or_else(|| panic!("{label} has a tooltip")).to_owned()
}

/// The six fields' tooltips name six places, those of the blank fields included. With an odd number of lengths each
/// one adds how the pattern repeats and which gap is blank, until that gap is set.
#[trial]
fn dash_field_tooltips_name_the_place_and_how_an_odd_pattern_repeats() {
    const FIELDS: [&str; 6] = ["Dash 1", "Gap 1", "Dash 2", "Gap 2", "Dash 3", "Gap 3"];
    let words = StrokeWords::english();
    let (fixture, _) = editor(vec![4.0, 2.0]);
    let places = FIELDS.map(|label| dash_tip(&fixture, label));
    for (at, (label, place)) in FIELDS.iter().zip(&places).enumerate() {
        assert!(!places[..at].contains(place), "{label} has a tooltip of its own: {place:?}");
    }
    assert_eq!(places[2..4], [words.dash_tip.fill(&[("n", "2")]), words.gap_tip.fill(&[("n", "2")])], "Dash 2 and Gap 2");
    let (fixture, _) = editor(vec![0.0]);
    assert_eq!(dash_tip(&fixture, "Dash 1"), places[0], "a pattern with no length does not repeat");

    let one = words.one_length_tip.as_str().to_owned();
    let odd = |gap: &str| words.odd_lengths_tip.fill(&[("n", gap)]);
    for (dashes, note) in [(vec![12.0], one), (vec![40.0, 22.0, 10.0], odd("2")), (vec![5.0, 4.0, 3.0, 2.0, 1.0], odd("3"))] {
        let (fixture, _) = editor(dashes.clone());
        for (label, place) in FIELDS.iter().zip(&places) {
            assert_eq!(dash_tip(&fixture, label), format!("{place}\n{note}"), "{label} with {dashes:?}");
        }
    }

    let (mut fixture, style) = editor(vec![40.0, 22.0, 10.0]);
    type_into(&mut fixture, "Gap 2", "22");
    assert_eq!(style.borrow().dashes, [40.0, 22.0, 10.0, 22.0]);
    for (label, place) in FIELDS.iter().zip(&places) {
        assert_eq!(&dash_tip(&fixture, label), place, "{label}: the note goes once the gap is set");
    }
}

/// Nine lengths fill three rows and end with a dash: the gap after it shows in a fourth row and takes a length.
#[trial]
fn a_pattern_that_ends_a_row_with_a_dash_shows_the_blank_gap_after_it() {
    let (mut fixture, style) = editor(vec![2.0; 9]);
    type_into(&mut fixture, "Gap 5", "3");
    let dashes = style.borrow().dashes.clone();
    assert_eq!((dashes.len(), dashes.last()), (10, Some(&3.0)));
}

#[trial]
fn round_cap_and_round_join_names_lead_to_their_own_actions() {
    use craft_draw::ui::stroke::{LineCap, LineJoin};
    use craft_ui::testing::{access::focused_key, focus::AccessActionKind};

    let (mut fixture, style) = editor(vec![4.0, 2.0]);
    let cap = fixture.by_label("Round Cap").expect("the cap has its own accessible name");
    let join = fixture.by_label("Round Join").expect("the join has its own accessible name");
    assert_ne!(cap.node, join.node, "the names find independent choices");
    fixture.click(&cap).settle();
    assert_eq!(style.borrow().cap, LineCap::Round);
    assert_eq!(style.borrow().join, LineJoin::Miter);
    fixture.access(AccessActionKind::Focus, &join).settle();
    assert_eq!(focused_key(fixture.tree()), join.node);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(style.borrow().join, LineJoin::Round);
    assert_eq!(style.borrow().cap, LineCap::Round);
}

/// The two styles of [`targeted_editor`], each its own edit target.
type Styles = Rc<RefCell<[StrokeStyle; 2]>>;

/// The panel editor over two styles, each its own edit target, showing the one `target` holds, and the styles it
/// writes through to.
fn targeted_editor(styles: [StrokeStyle; 2]) -> (Fixture, Rc<Cell<usize>>, Styles) {
    let target = Rc::new(Cell::new(0));
    let styles = Rc::new(RefCell::new(styles));
    let (shown_target, shown) = (Rc::clone(&target), Rc::clone(&styles));
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let mut styles = shown.borrow_mut();
        let _ = StrokeEditor::new("Stroke", Bind::bound(&mut styles[current])).sections(StrokeSections::PANEL).edit_target(current).show(ui);
    });
    fixture.settle();
    (fixture, target, styles)
}

/// A number field whose edit target changes drops the value typed for the old target, even when the new target has
/// the same value, and keeps the focus: the next value typed goes to the new target.
#[trial]
fn changing_the_edit_target_drops_a_number_fields_typed_value() {
    type Read = fn(&StrokeStyle) -> f32;
    let fields: [(&str, Read); 4] =
        [("Miter limit", |s| s.miter_limit), ("Dash 1", |s| s.dashes[0]), ("Gap 1", |s| s.dashes[1]), ("Dash offset", |s| s.dash_offset)];
    for (label, read) in fields {
        let style = StrokeStyle { dashes: vec![12.0, 12.0], ..StrokeStyle::default() };
        let (mut fixture, target, styles) = targeted_editor([style.clone(), style]);
        let before = read(&styles.borrow()[0]);
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("the editor shows {label}"));
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("3+").settle();
        assert!(fixture.texts().iter().any(|text| text.text.starts_with("3+")), "{label} shows the typed value");
        let focus = fixture.focused();

        target.set(1);
        fixture.settle();
        assert_eq!(fixture.focused(), focus, "{label} keeps the focus");
        assert!(!fixture.texts().iter().any(|text| text.text.starts_with("3+")), "{label} drops the typed value");
        fixture.key(Key::A, Modifiers::COMMAND).type_text("5").key(Key::Enter, Modifiers::NONE).settle();
        let styles = styles.borrow();
        assert_eq!((read(&styles[0]), read(&styles[1])), (before, 5.0), "{label}: the new target takes 5, not 3+5");
    }
}

/// An invalid edit the editor keeps showing for one target is dropped when the target changes, even when the new
/// target has the same style, and does not come back with the first target: each next edit is built from its target's
/// style.
#[trial]
fn changing_the_edit_target_drops_an_invalid_edit() {
    let style = StrokeStyle { dashes: vec![1.0], ..StrokeStyle::default() };
    let (mut fixture, target, styles) = targeted_editor([style.clone(), style]);
    // Arrow Down takes the only dash to 0, a pattern with no length: the editor shows it and reports nothing.
    let dash = fixture.by_label("Dash 1").expect("the editor shows Dash 1");
    fixture.click(&dash).key(Key::ArrowDown, Modifiers::NONE).settle();
    let invalid = |fixture: &Fixture| fixture.texts().iter().any(|text| text.text.starts_with("Use finite lengths"));
    assert!(invalid(&fixture), "the editor names the invalid edit");
    assert_eq!(styles.borrow()[0].dashes, [1.0], "the invalid edit is not reported");

    target.set(1);
    fixture.settle();
    assert!(!invalid(&fixture), "the new target shows no invalid edit");
    target.set(0);
    fixture.settle();
    assert!(!invalid(&fixture), "the first target does not get the dropped edit back");
    type_into(&mut fixture, "Gap 1", "3");
    target.set(1);
    fixture.settle();
    type_into(&mut fixture, "Gap 1", "2");
    let styles = styles.borrow();
    assert_eq!((styles[0].dashes.clone(), styles[1].dashes.clone()), (vec![1.0, 3.0], vec![1.0, 2.0]), "each target keeps its dash");
}

/// Two strokes that the editor shows as the first one.
struct Pair {
    styles: [StrokeStyle; 2],
    /// The styles that the strokes had when the running edit began.
    starts: [StrokeStyle; 2],
    /// The field that the editor named as empty in the last pass.
    empty: Option<StrokeField>,
}

/// The number that `field` shows for `style`; `None` for a blank dash or gap field.
fn number(field: StrokeField, style: &StrokeStyle) -> Option<f32> {
    match field {
        StrokeField::MiterLimit => Some(style.miter_limit),
        StrokeField::Opacity => Some(style.opacity * 100.0),
        StrokeField::Dash(at) => style.dashes.get(at).copied(),
        StrokeField::DashOffset => Some(style.dash_offset),
        other => panic!("{other:?} is not a number field"),
    }
}

/// Gives `to` what `field` edits in `from`. A dash or gap field edits the whole pattern.
fn write(field: StrokeField, from: &StrokeStyle, to: &mut StrokeStyle) {
    match field {
        StrokeField::MiterLimit => to.miter_limit = from.miter_limit,
        StrokeField::Opacity => to.opacity = from.opacity,
        StrokeField::Dash(_) => to.dashes.clone_from(&from.dashes),
        StrokeField::DashOffset => to.dash_offset = from.dash_offset,
        other => panic!("{other:?} is not a number field"),
    }
}

/// The panel editor over two strokes. The host writes the edited field to both strokes. It gives each stroke its own
/// style back when the edit is canceled and while the edited field is empty.
fn pair_editor(styles: [StrokeStyle; 2]) -> (Fixture, Rc<RefCell<Pair>>) {
    let pair = Rc::new(RefCell::new(Pair { starts: styles.clone(), styles, empty: None }));
    let shown = Rc::clone(&pair);
    let mut fixture = Fixture::new(move |ui| {
        let mut pair = shown.borrow_mut();
        let Pair { styles, starts, empty } = &mut *pair;
        let sections = StrokeSections::PANEL | StrokeSections::OPACITY;
        let out = StrokeEditor::new("Stroke", Bind::given(styles[0].clone())).sections(sections).show(ui);
        *empty = out.empty_draft;
        for event in &out.events {
            match event {
                EditEvent::Begin { .. } => starts.clone_from(styles),
                EditEvent::Cancel { .. } => styles.clone_from(starts),
                EditEvent::Update { .. } if out.empty_draft == out.field => styles.clone_from(starts),
                event => {
                    let (Some(field), Some(style)) = (out.field, event.value()) else { continue };
                    styles.iter_mut().for_each(|each| write(field, style, each));
                }
            }
        }
    });
    fixture.room(vec2(400.0, 600.0)).settle();
    (fixture, pair)
}

/// An opacity that has no exact percent is the same again when the number typed over it is deleted, and after Enter.
#[trial]
fn an_empty_opacity_field_gives_the_exact_opacity_back() {
    let start = 1.0_f32 / 3.0;
    let style = Rc::new(RefCell::new(StrokeStyle { opacity: start, ..StrokeStyle::default() }));
    let shown = Rc::clone(&style);
    let mut fixture = Fixture::new(move |ui| {
        let mut style = shown.borrow_mut();
        let _ = StrokeEditor::new("Stroke", Bind::bound(&mut *style)).sections(StrokeSections::PANEL | StrokeSections::OPACITY).show(ui);
    });
    fixture.room(vec2(400.0, 600.0)).settle();
    let field = fixture.by_label("Opacity").expect("the Opacity field");
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND).type_text("25").settle();
    assert_eq!(style.borrow().opacity, 0.25, "the typed number applies");
    fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
    assert_eq!(style.borrow().opacity, start, "the opacity from before the typing is back while the field is empty");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(style.borrow().opacity, start, "and after the edit");
}

/// A number typed over two strokes goes to both. While the field is empty each stroke has its own number, and a field
/// left empty by Enter or Escape changes neither stroke. Enter in an empty gap field that had a length ends the pattern
/// of both.
#[trial]
fn an_empty_number_field_gives_each_stroke_its_own_number_back() {
    let starts = [
        StrokeStyle { miter_limit: 4.0, opacity: 0.5, dashes: vec![4.0, 2.0], dash_offset: 1.0, ..StrokeStyle::default() },
        StrokeStyle { miter_limit: 10.0, opacity: 0.75, dashes: vec![6.0, 3.0], dash_offset: 2.0, ..StrokeStyle::default() },
    ];
    let fields = [
        ("Miter limit", StrokeField::MiterLimit),
        ("Opacity", StrokeField::Opacity),
        ("Dash 1", StrokeField::Dash(0)),
        ("Gap 1", StrokeField::Dash(1)),
        ("Dash 2", StrokeField::Dash(2)),
        ("Dash offset", StrokeField::DashOffset),
    ];
    for (label, field) in fields {
        for end in [Key::Enter, Key::Escape] {
            let (mut fixture, pair) = pair_editor(starts.clone());
            let target = fixture.by_label(label).unwrap_or_else(|| panic!("the editor shows {label}"));
            fixture.click(&target);
            for round in 1..=2 {
                fixture.key(Key::A, Modifiers::COMMAND).type_text("25").settle();
                let numbers = pair.borrow().styles.each_ref().map(|style| number(field, style));
                assert_eq!(numbers, [Some(25.0); 2], "{label}, round {round}: both strokes take the typed number");
                assert_eq!(pair.borrow().empty, None, "{label}, round {round}: the field has a number");
                fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
                assert_eq!(pair.borrow().styles, starts, "{label}, round {round}: each stroke has its own number while the field is empty");
                assert_eq!(pair.borrow().empty, Some(field), "{label}, round {round}: the field is empty");
            }
            fixture.key(end, Modifiers::NONE).settle();
            let mut ended = starts.clone();
            if (field, end) == (StrokeField::Dash(1), Key::Enter) {
                ended.iter_mut().for_each(|style| style.dashes = vec![4.0]);
            }
            assert_eq!(pair.borrow().styles, ended, "{label}: {end:?} in the empty field");
            assert_eq!(pair.borrow().empty, None, "{label}: {end:?} ends the edit");
        }
    }
}
