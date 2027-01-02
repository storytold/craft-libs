//! The stroke editor's dash fields: typing in the blank after the pattern adds an entry, clearing a later field ends
//! the pattern there, and the first field never clears. Its Caps row on a solid closed path: disabled by default,
//! enabled with `caps_on_closed`. Its labeled rows in a host's group: a label column of their own by default, the
//! host group's with `host_labels`. The tooltips of its dash and gap fields. A change of its edit target: the typed value and the invalid edit it drops.
//! The caps: a picked preset sets them, the "Dashed line" check keeps them.

use craft_draw::ui::stroke::{LineCap, StrokeEditor, StrokeSections, StrokeStyle, StrokeWords};
use craft_i18n::WordSet as _;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Key, Modifiers};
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

/// Clicks what `label` names in a popover editor over `style`, and returns the style it wrote.
fn after_click(style: StrokeStyle, label: &str) -> StrokeStyle {
    let style = Rc::new(RefCell::new(style));
    let shown = Rc::clone(&style);
    let mut fixture = Fixture::new(move |ui| {
        let mut style = shown.borrow_mut();
        let _ = StrokeEditor::new("Stroke", Bind::bound(&mut *style)).sections(StrokeSections::POPOVER).show(ui);
    });
    fixture.settle();
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("the editor shows {label}"));
    fixture.click(&target).settle();
    style.borrow().clone()
}

#[trial]
fn a_picked_preset_sets_the_caps_and_the_dashed_line_check_keeps_them() {
    let with = |dashes: &[f32], cap| StrokeStyle { dashes: dashes.to_vec(), cap, ..StrokeStyle::default() };
    let dotted = with(&StrokeStyle::DOTTED, LineCap::Round);

    let picked = after_click(dotted.clone(), "Solid");
    assert_eq!((picked.dashes.as_slice(), picked.cap), (&[][..], LineCap::Butt), "Solid after Dotted");
    let picked = after_click(with(&[], LineCap::Square), "Dashed");
    assert_eq!((picked.dashes.as_slice(), picked.cap), (&StrokeStyle::DASHED[..], LineCap::Butt), "Dashed after square caps");
    let picked = after_click(with(&[], LineCap::Butt), "Dotted");
    assert_eq!((picked.dashes.as_slice(), picked.cap), (&StrokeStyle::DOTTED[..], LineCap::Round), "Dotted after flat caps");

    let cleared = after_click(dotted, "Dashed line");
    assert_eq!((cleared.dashes.as_slice(), cleared.cap), (&[][..], LineCap::Round), "clearing the check keeps the cap");
    let set = after_click(with(&[], LineCap::Square), "Dashed line");
    assert_eq!((set.dashes.as_slice(), set.cap), (&StrokeStyle::DASHED[..], LineCap::Square), "so does setting it");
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
