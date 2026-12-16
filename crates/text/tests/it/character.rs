use craft_text::ui::character::{CharacterControls, CharacterRows, CharacterValues, Kerning, Leading};
use craft_theme::TextSize;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, vec2};

#[trial]
fn character_leading_accepts_its_own_display_unit() {
    use craft_text::ui::{DocUnit, character::CharacterChange};
    use craft_ui::runtime::env::UnitKind;
    use egui::{Key, Modifiers};
    use std::{cell::RefCell, rc::Rc};

    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { size: Some(18.0), leading: Some(Leading::Fixed(36.0)), ..CharacterValues::default() };
        let output = CharacterControls::new("Character", &values, &[], &[])
            .unit(DocUnit::new(UnitKind::Inches, 72.0))
            .leading_unit(DocUnit::new(UnitKind::Millimetres, 72.0))
            .show(ui);
        sink.borrow_mut().extend(output.edits.iter().filter_map(|edit| edit.value().cloned()));
    });
    fixture.room(vec2(402.0, 800.0)).settle();
    let leading = fixture.by_label("Leading").expect("the leading field");
    fixture.click(&leading).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("25.4").key(Key::Enter, Modifiers::NONE).settle();
    assert!(edits.borrow().contains(&CharacterChange::Leading(Leading::Fixed(72.0))));
}

/// The leading edits typing `text` into a Leading field shown in picas, with bare numbers read in `bare`.
fn leading_typed_in_picas(
    bare: Option<craft_ui::runtime::env::UnitKind>,
    text: &str,
    look: craft_ui::text::NumberLook,
) -> Vec<craft_text::ui::character::CharacterChange> {
    use craft_text::ui::{DocUnit, character::CharacterChange};
    use craft_ui::runtime::env::UnitKind;
    use egui::{Key, Modifiers};
    use std::{cell::RefCell, rc::Rc};

    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { size: Some(18.0), leading: Some(Leading::Fixed(36.0)), ..CharacterValues::default() };
        let picas = DocUnit::new(UnitKind::Picas, 72.0);
        let output = CharacterControls::new("Character", &values, &[], &[]).leading_unit(bare.map_or(picas, |unit| picas.bare_in(unit))).show(ui);
        sink.borrow_mut().extend(output.edits.iter().filter_map(|edit| edit.value().cloned()));
    });
    fixture.root_value(look);
    fixture.room(vec2(402.0, 800.0)).settle();
    let leading = fixture.by_label("Leading").expect("the leading field");
    fixture.click(&leading).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
    let leading: Vec<CharacterChange> = edits.borrow().iter().filter(|edit| matches!(edit, CharacterChange::Leading(_))).cloned().collect();
    leading
}

/// The one leading value `edits` set, whatever number of edit events carried it.
fn only_leading(edits: &[craft_text::ui::character::CharacterChange]) -> Option<Leading> {
    use craft_text::ui::character::CharacterChange;
    let mut values = edits.iter().filter_map(|edit| match edit {
        CharacterChange::Leading(leading) => Some(*leading),
        _ => None,
    });
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

#[trial]
fn character_leading_reads_a_bare_number_in_its_bare_unit() {
    use craft_ui::runtime::env::UnitKind;

    for look in [craft_ui::text::NumberLook::Centred, craft_ui::text::NumberLook::Inline, craft_ui::text::NumberLook::Plain] {
        let points = leading_typed_in_picas(Some(UnitKind::Points), "12", look);
        assert_eq!(only_leading(&points), Some(Leading::Fixed(12.0)), "a bare 12 is 12 pt when bare numbers are points: {points:?}");
        let picas = leading_typed_in_picas(None, "12", look);
        assert_eq!(only_leading(&picas), Some(Leading::Fixed(144.0)), "a bare 12 is 12 pc without a bare unit: {picas:?}");
        let typed = leading_typed_in_picas(Some(UnitKind::Points), "1 in", look);
        assert_eq!(only_leading(&typed), Some(Leading::Fixed(72.0)), "a typed unit still converts when bare numbers are points: {typed:?}");
        let shown = leading_typed_in_picas(Some(UnitKind::Points), "1 pica", look);
        assert_eq!(only_leading(&shown), Some(Leading::Fixed(12.0)), "the shown unit typed out is still picas: {shown:?}");
        let invalid = leading_typed_in_picas(Some(UnitKind::Points), "1 bogus pica", look);
        assert!(invalid.is_empty(), "an invalid length emits no leading edit: {invalid:?}");
    }
}

#[trial]
fn character_size_reads_a_bare_number_in_the_units_bare_unit() {
    use craft_text::ui::{DocUnit, character::CharacterChange};
    use craft_ui::runtime::env::UnitKind;
    use egui::{Key, Modifiers};
    use std::{cell::RefCell, rc::Rc};

    for look in [craft_ui::text::NumberLook::Centred, craft_ui::text::NumberLook::Inline, craft_ui::text::NumberLook::Plain] {
        for (text, expected) in [("12", Some(12.0)), ("1 pica", Some(12.0)), ("1 in", Some(72.0)), ("1 bogus pica", None)] {
            let edits = Rc::new(RefCell::new(Vec::new()));
            let sink = edits.clone();
            let mut fixture = Fixture::new(move |ui| {
                let values = CharacterValues { size: Some(18.0), ..CharacterValues::default() };
                let output = CharacterControls::new("Character", &values, &[], &[])
                    .unit(DocUnit::new(UnitKind::Picas, 72.0).bare_in(UnitKind::Points))
                    .show(ui);
                sink.borrow_mut().extend(output.edits.iter().filter_map(|edit| edit.value().cloned()));
            });
            fixture.root_value(look);
            fixture.room(vec2(402.0, 800.0)).settle();
            let size = fixture.by_label("Font size").expect("the font-size field");
            fixture.click(&size).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
            let sizes: Vec<f32> =
                edits.borrow().iter().filter_map(|edit| if let CharacterChange::Size(points) = edit { Some(*points) } else { None }).collect();
            if let Some(expected) = expected {
                assert!(!sizes.is_empty() && sizes.iter().all(|&points| points == expected), "{look:?}, {text}: {sizes:?}");
            } else {
                assert!(sizes.is_empty(), "an invalid length emits no size edit: {sizes:?}");
            }
        }
    }
}

#[trial]
fn character_fields_are_readable_when_the_panel_is_narrowed() {
    let mut fixture = Fixture::new(|ui| {
        let values =
            CharacterValues { size: Some(144.0), leading: Some(Leading::Auto), kerning: Some(Kerning::Metrics), ..CharacterValues::default() };
        CharacterControls::new("Character", &values, &[], &[]).show(ui);
    });

    for (step, width) in [402.0, 222.0, 402.0].into_iter().enumerate() {
        fixture.room(vec2(width, 500.0)).settle();
        let size = fixture.by_label("Font size").expect("the font-size field is shown").rect;
        let leading = fixture.by_label("Leading").expect("the leading field is shown").rect;
        for value in ["144", "(Auto)", "Metrics"] {
            let text = fixture
                .texts()
                .iter()
                .find(|run| run.text == value)
                .unwrap_or_else(|| panic!("{value} is painted at {width} pt (resize step {step})"));
            assert!(!text.elided && text.clip.expand(0.5).contains_rect(text.rect), "{value} fits inside its field at {width} pt: {text:?}");
        }
        if width == 222.0 {
            assert!(size.bottom() <= leading.top(), "the two fields stack at {width} pt");
        } else {
            assert!(size.right() <= leading.left(), "the two fields sit side by side at {width} pt");
        }
    }
}

#[trial]
fn character_hover_previews_size_in_points_and_style_without_editing() {
    use craft_behavior::{EditEvent, Preview};
    use craft_text::ui::{DocUnit, character::CharacterChange};
    use craft_ui::runtime::env::UnitKind;
    use egui::{Event, Key, Modifiers};
    use std::{cell::RefCell, rc::Rc};

    let changes = Rc::new(RefCell::new(Vec::new()));
    let sizes = Rc::new(RefCell::new(Vec::new()));
    let styles = Rc::new(RefCell::new(Vec::new()));
    let ids = Rc::new(RefCell::new((None, None)));
    let (edits, shown_size, shown_style, owners) = (changes.clone(), sizes.clone(), styles.clone(), ids.clone());
    let mut fixture = Fixture::new(move |ui| {
        let available = ["Regular".to_owned(), "Bold".to_owned(), "Italic".to_owned()];
        let values = CharacterValues { size: Some(20.0), style: Some(available[0].clone()), ..CharacterValues::default() };
        let out = CharacterControls::new("Character", &values, &[], &available)
            .rows(CharacterRows::PROPERTIES)
            .unit(DocUnit::new(UnitKind::Pixels, 144.0))
            .preview_font_choices(true)
            .show(ui);
        if out.preview_size != Preview::Unchanged {
            shown_size.borrow_mut().push(out.preview_size);
        }
        if out.preview_face_style != Preview::Unchanged {
            shown_style.borrow_mut().push(out.preview_face_style);
        }
        *owners.borrow_mut() = (out.size_picker, out.style_picker);
        edits.borrow_mut().extend(out.edits);
    });
    fixture.room(vec2(402.0, 800.0)).settle();
    let (size_owner, style_owner) = *ids.borrow();
    assert!(size_owner.is_some() && style_owner.is_some() && size_owner != style_owner);

    let size = fixture.by_label("Font size").expect("the font-size field");
    fixture.click(&size).key(Key::ArrowDown, Modifiers::ALT).settle();
    let preset = fixture.by_label("24 px").expect("the preset at twice the document-point size");
    fixture.frame(vec![Event::PointerMoved(preset.center())]).settle();
    let expected_points = 12.0;
    assert_eq!(sizes.borrow().as_slice(), &[Preview::Shows(expected_points)]);
    assert!(changes.borrow().is_empty(), "hover does not edit size");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(sizes.borrow().last(), Some(&Preview::Ended));
    assert!(changes.borrow().is_empty(), "Escape restores the committed size without an edit");

    let style = fixture.by_label("Style").expect("the style dropdown");
    fixture.click(&style).settle();
    let bold = fixture.by_label("Bold").expect("the Bold option");
    fixture.frame(vec![Event::PointerMoved(bold.center())]).settle();
    assert_eq!(styles.borrow().as_slice(), &[Preview::Shows("Bold".to_owned())]);
    assert!(changes.borrow().is_empty(), "hover does not edit style");
    fixture.key(Key::End, Modifiers::NONE).settle();
    assert!(changes.borrow().is_empty(), "moving to another style by keyboard keeps the document unchanged");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(styles.borrow().last(), Some(&Preview::Ended));
    assert!(
        matches!(
            changes.borrow().as_slice(),
            [EditEvent::Set { after: CharacterChange::Style(style), .. }] if style == "Italic"
        ),
        "only the activated style is committed"
    );
}

#[trial]
fn the_properties_rows_leave_out_baseline_shift_and_the_style_toggles() {
    for (rows, shown) in [(CharacterRows::default(), true), (CharacterRows::PROPERTIES, false)] {
        let mut fixture = Fixture::new(move |ui| {
            let values = CharacterValues { size: Some(12.0), ..CharacterValues::default() };
            CharacterControls::new("Character", &values, &[], &[]).rows(rows).show(ui);
        });
        fixture.room(vec2(402.0, 800.0)).settle();
        assert!(fixture.by_label("Font size").is_some(), "the size field is shown with {rows:?}");
        for label in ["Baseline shift", "All Caps"] {
            assert_eq!(fixture.by_label(label).is_some(), shown, "{label} shown with {rows:?}");
        }
    }
}

/// A value typed into a number field and not yet committed belongs to the edit target it was typed for: when the
/// target changes, the controls drop it, though the new target has the same values, and Enter commits nothing.
#[trial]
fn changing_the_edit_target_drops_an_unfinished_value_in_every_number_field() {
    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    let rows =
        CharacterRows::default().with(CharacterRows::ROTATION, true).with(CharacterRows::EAST_ASIAN, true).with(CharacterRows::MIDDLE_EASTERN, true);
    let values = CharacterValues {
        size: Some(12.0),
        leading: Some(Leading::Fixed(20.0)),
        kerning: Some(Kerning::Manual(10.0)),
        tracking: Some(10.0),
        vertical_scale: Some(100.0),
        horizontal_scale: Some(100.0),
        baseline_shift: Some(2.0),
        rotation: Some(5.0),
        aki_left: Some(10.0),
        aki_right: Some(10.0),
        tsume: Some(10.0),
        diacritic_x: Some(10.0),
        diacritic_y: Some(10.0),
        ..CharacterValues::default()
    };
    let labels = [
        "Font size",
        "Leading",
        "Kerning",
        "Tracking",
        "Vertical scale",
        "Horizontal scale",
        "Baseline shift",
        "Rotation",
        "Insert Aki Left",
        "Insert Aki Right",
        "Tsume",
        "Horizontal Diacritic Position",
        "Vertical Diacritic Position",
    ];
    for label in labels {
        let target = Rc::new(Cell::new(0_u32));
        let edits: Rc<RefCell<Vec<(u32, CharacterChange)>>> = Rc::new(RefCell::new(Vec::new()));
        let (shown_target, sink, shown_values) = (target.clone(), edits.clone(), values.clone());
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let out = CharacterControls::new("Character", &shown_values, &[], &[]).rows(rows).edit_target(current).show(ui);
            sink.borrow_mut().extend(out.edits.iter().filter_map(|event| event.value().cloned()).map(|change| (current, change)));
        });
        fixture.room(vec2(402.0, 1200.0)).settle();
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("3+").settle();
        assert!(fixture.texts().iter().any(|text| text.text == "3+"), "{label}: the typed value is shown");

        target.set(1);
        fixture.settle();
        assert!(!fixture.texts().iter().any(|text| text.text == "3+"), "{label}: the new target drops the typed value");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*edits.borrow(), [], "{label}: Enter commits nothing to the new target");

        fixture.key(Key::A, Modifiers::COMMAND).type_text("3+1").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(edits.borrow().iter().map(|(at, _)| *at).collect::<Vec<_>>(), [1], "{label}: a value typed for the new target commits to it");
    }
}

/// The controls' edit target reaches the number fields of the variable-font axes, shown as sliders or behind their
/// button: a value typed into one and not yet committed is dropped when the target changes, and Enter commits nothing.
#[cfg(feature = "font-picker")]
#[trial]
fn changing_the_edit_target_drops_an_unfinished_axis_value() {
    use craft_font_manager::axes::FontAxis;
    use craft_text::ui::character::{AxesLayout, CharacterChange, FaceAxes};
    use craft_ui::contract::Role;
    use egui::{Key, Modifiers};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    for layout in [AxesLayout::Sliders, AxesLayout::Button] {
        let target = Rc::new(Cell::new(0_u32));
        let edits: Rc<RefCell<Vec<(u32, CharacterChange)>>> = Rc::new(RefCell::new(Vec::new()));
        let (shown_target, sink) = (target.clone(), edits.clone());
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let values = CharacterValues { axes: Some(vec![(*b"wght", 400.0)]), ..CharacterValues::default() };
            let axes = [FontAxis::new(*b"wght", "Weight", 100.0, 400.0, 900.0)];
            let out = CharacterControls::new("Character", &values, &[], &[])
                .axes(FaceAxes::new(&axes, &[]))
                .axes_layout(layout)
                .edit_target(current)
                .show(ui);
            sink.borrow_mut().extend(out.edits.iter().filter_map(|event| event.value().cloned()).map(|change| (current, change)));
        });
        fixture.room(vec2(402.0, 1200.0)).settle();
        if matches!(layout, AxesLayout::Button) {
            let button = fixture.by_label("Variable Font").unwrap_or_else(|| panic!("the axes button is shown"));
            fixture.click(&button).settle();
        }
        let weight = {
            let tree = fixture.tree();
            let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some("Weight") && tree.role_of(*key) == Some(Role::SPIN_BUTTON));
            key.and_then(|key| fixture.target(key)).unwrap_or_else(|| panic!("{layout:?}: the Weight field is shown"))
        };
        fixture.click(&weight).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("500+").settle();
        assert!(fixture.texts().iter().any(|text| text.text == "500+"), "{layout:?}: the typed value is shown");

        target.set(1);
        fixture.settle();
        assert!(!fixture.texts().iter().any(|text| text.text == "500+"), "{layout:?}: the new target drops the typed value");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*edits.borrow(), [], "{layout:?}: Enter commits nothing to the new target");

        fixture.key(Key::A, Modifiers::COMMAND).type_text("500+10").key(Key::Enter, Modifiers::NONE).settle();
        let committed: Vec<(u32, CharacterChange)> = edits.borrow().clone();
        assert_eq!(committed, [(1, CharacterChange::Axes(vec![(*b"wght", 510.0)]))], "{layout:?}: a value typed for the new target commits to it");
    }
}

/// Edges closer than this are the same edge.
const EDGE: f32 = 0.5;

#[trial]
fn character_fields_line_up_in_their_columns_at_every_width_and_text_size() {
    let families = vec!["Inter".to_owned()];
    let styles = vec!["Regular".to_owned()];
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues {
            family: Some("Inter".to_owned()),
            style: Some("Regular".to_owned()),
            size: Some(12.0),
            leading: Some(Leading::Auto),
            kerning: Some(Kerning::Metrics),
            ..CharacterValues::default()
        };
        CharacterControls::new("Character", &values, &families, &styles).show(ui);
    });
    let left = ["Font size", "Kerning", "Vertical scale", "Baseline shift"];
    let right = ["Leading", "Tracking", "Horizontal scale"];
    let across = ["Font family", "Style"];

    for text_size in [TextSize::Small, TextSize::Large] {
        fixture.text_size(text_size);
        for width in [222.0, 300.0, 340.0, 402.0, 520.0] {
            fixture.room(vec2(width, 900.0)).settle();
            let at = format!("at {width} pt, {text_size:?} text");
            let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown {at}")).rect;
            let same = |a: f32, b: f32| (a - b).abs() <= EDGE;
            let size = rect("Font size");
            let leading = rect("Leading");
            let lined_up = |labels: &[&str], column: Rect| {
                for label in labels {
                    let field = rect(label);
                    assert!(
                        same(field.left(), column.left()) && same(field.right(), column.right()),
                        "{label} {field:?} spans its column {column:?} {at}"
                    );
                }
            };
            let full = Rect::from_x_y_ranges(size.left()..=leading.right(), size.y_range());
            if size.bottom() <= leading.top() {
                // One column: every field spans it.
                lined_up(&left, size);
                lined_up(&right, size);
                lined_up(&across, size);
                assert!(same(rect("Text color").right(), size.right()), "the colour well ends at the column's end {at}");
            } else {
                assert!(size.right() <= leading.left(), "the columns do not overlap {at}");
                lined_up(&left, size);
                lined_up(&right, leading);
                lined_up(&across, full);
                assert!(same(rect("Text color").right(), leading.right()), "the colour well ends at the right column's end {at}");
            }
            assert!(full.right() <= size.left() + width + EDGE, "no field runs past the panel {at}");
            for value in ["12", "Metrics"] {
                let text = fixture.texts().iter().find(|run| run.text == value).unwrap_or_else(|| panic!("{value} is painted {at}")).clone();
                assert!(!text.elided && text.clip.expand(EDGE).contains_rect(text.rect), "{value} fits inside its field {at}: {text:?}");
            }
        }
    }
}

/// A container measured around the controls and then shown at the measured width, as a pop-out shows its body: the
/// controls' group spans the room, so the fields that fill it are inside the group and not cut at its edge.
#[trial]
fn character_fields_stay_inside_the_controls_in_a_measured_container() {
    use craft_behavior::Proposal;
    use craft_ui::contract::{Props as _, ShowContainer as _};
    use craft_ui::layout_components::Stack;

    const WIDTH: f32 = 290.0;
    let families = vec!["Inter".to_owned()];
    let styles = vec!["Regular".to_owned()];
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues {
            family: Some("Inter".to_owned()),
            style: Some("Regular".to_owned()),
            size: Some(12.0),
            leading: Some(Leading::Auto),
            kerning: Some(Kerning::Metrics),
            ..CharacterValues::default()
        };
        let controls = |ui: &mut egui::Ui| {
            CharacterControls::new("Character", &values, &families, &styles).show(ui);
        };
        let _ = Stack::new().id_salt("measured").measure_in(ui, Proposal::Width(WIDTH), |ui, _| controls(ui));
        let room = Rect::from_min_size(ui.max_rect().min, vec2(WIDTH, 2000.0));
        Stack::new().id_salt("measured").fill_width().show_at(ui, room, |ui, _| controls(ui));
    });
    fixture.room(vec2(800.0, 2000.0)).settle();
    let group = fixture.by_label("Character").expect("the controls' group is shown").rect;
    assert!(group.width() >= WIDTH - EDGE, "the controls span the {WIDTH} pt room: {group:?}");
    for label in ["Font family", "Style", "Font size", "Leading", "Kerning", "Tracking", "Horizontal scale"] {
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect;
        assert!(group.expand(EDGE).contains_rect(field), "{label} {field:?} is inside the controls {group:?}");
    }
}

/// The text runs painted inside the field named `label`, and the field's accessible value.
fn shown_in_field(fixture: &Fixture, label: &str) -> (Vec<String>, Option<String>) {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field is shown"));
    let texts = fixture.texts().iter().filter(|run| field.rect.contains_rect(run.rect) && !run.text.is_empty()).map(|run| run.text.clone()).collect();
    (texts, fixture.tree().value_of(field.node).map(str::to_owned))
}

/// A layer at 48 pt with auto leading reads "(Auto)" in the leading field, not the worked-out 57.6 pt; a fixed
/// leading still reads its number.
#[trial]
fn auto_leading_reads_auto_in_the_leading_field() {
    let shown = |leading: Leading| {
        let values = CharacterValues { size: Some(48.0), leading: Some(leading), kerning: Some(Kerning::Metrics), ..CharacterValues::default() };
        let mut fixture = Fixture::new(move |ui| {
            CharacterControls::new("Character", &values, &[], &[]).show(ui);
        });
        fixture.room(vec2(402.0, 600.0)).settle();
        shown_in_field(&fixture, "Leading")
    };

    let (texts, value) = shown(Leading::Auto);
    assert!(texts.iter().any(|text| text == "(Auto)"), "auto leading reads (Auto): {texts:?}");
    assert!(!texts.iter().any(|text| text.contains("57")), "auto leading does not show the worked-out number: {texts:?}");
    assert_eq!(value.as_deref(), Some("(Auto)"), "a screen reader reads (Auto) too");

    let (texts, _) = shown(Leading::Fixed(60.0));
    assert!(texts.iter().any(|text| text == "60"), "a fixed leading shows its number: {texts:?}");
    assert!(!texts.iter().any(|text| text.contains("Auto")), "a fixed leading does not read Auto: {texts:?}");
}

/// Focus on the "(Auto)" field starts the edit from the worked-out number, as before, and a typed number sets a
/// fixed leading.
#[trial]
fn a_number_typed_over_auto_leading_sets_a_fixed_leading() {
    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};
    use std::{cell::RefCell, rc::Rc};

    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { size: Some(48.0), leading: Some(Leading::Auto), ..CharacterValues::default() };
        let output = CharacterControls::new("Character", &values, &[], &[]).show(ui);
        sink.borrow_mut().extend(output.edits.iter().filter_map(|edit| edit.value().cloned()));
    });
    fixture.room(vec2(402.0, 600.0)).settle();
    let leading = fixture.by_label("Leading").expect("the leading field");
    fixture.click(&leading).settle();
    let (_, value) = shown_in_field(&fixture, "Leading");
    // The decimal separator is the locale's ("57,6" in German).
    assert_eq!(value.map(|value| value.replace(',', ".")).as_deref(), Some("57.6"), "focus edits from the worked-out number");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("30").key(Key::Enter, Modifiers::NONE).settle();
    assert!(edits.borrow().contains(&CharacterChange::Leading(Leading::Fixed(30.0))), "a typed number sets a fixed leading: {:?}", edits.borrow());
}

/// The Digits select shows only for an app that passes its digit styles, and a pick reports the app's tag.
#[trial]
fn the_digits_select_reports_the_picked_tag() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use craft_text::ui::character::CharacterChange;

    let values = CharacterValues { digits: Some("western".to_owned()), ..CharacterValues::default() };
    let plain = values.clone();
    let shown = Fixture::new(move |ui| {
        CharacterControls::new("Character", &plain, &[], &[]).show(ui);
    });
    assert!(shown.by_label("Digits").is_none(), "no Digits row without the app's styles");

    let digits: Vec<(String, String)> = [("western", "Western"), ("devanagari", "Devanagari")].map(|(t, n)| (t.to_owned(), n.to_owned())).to_vec();
    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let picking = values;
    let mut fixture = Fixture::new(move |ui| {
        let out = CharacterControls::new("Character", &picking, &[], &[]).digits(&digits).show(ui);
        sink.borrow_mut().extend(out.edits);
    });
    fixture.idle(10);
    let select = fixture.by_label("Digits").expect("the Digits row is shown");
    fixture.click(&select).idle(10);
    let entry = fixture.by_label("Devanagari").expect("the app's styles are offered");
    fixture.click(&entry).idle(10);
    let picked: Vec<CharacterChange> = edits.borrow().iter().filter_map(|e| e.value().cloned()).collect();
    assert_eq!(picked, vec![CharacterChange::Digits("devanagari".to_owned())]);
}

/// Several layers with auto leading and different sizes: the leading is Auto, not mixed, so the leading field reads
/// "(Auto)" while the size field reads Mixed, as it does over one size.
#[trial]
fn auto_leading_over_a_mixed_size_reads_auto() {
    let shown_in = |size: Option<f32>| {
        let values = CharacterValues { size, leading: Some(Leading::Auto), kerning: Some(Kerning::Metrics), ..CharacterValues::default() };
        let mut fixture = Fixture::new(move |ui| {
            CharacterControls::new("Character", &values, &[], &[]).show(ui);
        });
        fixture.room(vec2(402.0, 600.0)).settle();
        let in_field = |label: &str| {
            let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field is shown")).rect;
            let texts = fixture.texts();
            texts.iter().filter(|run| field.contains_rect(run.rect) && !run.text.is_empty()).map(|run| run.text.clone()).collect::<Vec<_>>()
        };
        (in_field("Font size"), in_field("Leading"))
    };
    let (size, leading) = shown_in(None);
    assert!(size.iter().any(|text| text == "Mixed"), "the size reads Mixed: {size:?}");
    assert!(leading.iter().any(|text| text == "(Auto)"), "the leading reads (Auto): {leading:?}");
    assert!(!leading.iter().any(|text| text == "Mixed" || text == "pt"), "the leading reads no Mixed and no unit: {leading:?}");
    let (size, leading) = shown_in(Some(36.0));
    assert!(!size.iter().any(|text| text == "Mixed"), "one size does not read Mixed: {size:?}");
    assert!(leading.iter().any(|text| text == "(Auto)"), "one size reads (Auto) too: {leading:?}");
}

/// A number typed into the "(Auto)" leading field over a mixed size sets a fixed leading.
#[trial]
fn a_number_typed_over_auto_leading_at_a_mixed_size_sets_a_fixed_leading() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};

    let values = CharacterValues { size: None, leading: Some(Leading::Auto), ..CharacterValues::default() };
    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
        sink.borrow_mut().extend(out.edits);
    });
    fixture.room(vec2(402.0, 600.0)).settle();
    let leading = fixture.by_label("Leading").expect("the leading field is shown");
    fixture.click(&leading).settle();
    fixture.type_text("30").key(Key::Enter, Modifiers::NONE).settle();
    let changes: Vec<CharacterChange> = edits.borrow().iter().filter_map(|e| e.value().cloned()).collect();
    assert!(changes.contains(&CharacterChange::Leading(Leading::Fixed(30.0))), "typing 30 sets a fixed leading: {changes:?}");
}

/// The Auto leading over a mixed size is the edit's before: a number typed over it, and an edit cancelled over it,
/// report Auto, not a fixed 0 pt.
#[trial]
fn an_edit_over_auto_leading_reports_auto_as_its_before() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use craft_behavior::{EditEvent, Mixed};
    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};

    let befores = |finish: Key| {
        let values = CharacterValues { size: None, leading: Some(Leading::Auto), ..CharacterValues::default() };
        let edits = Rc::new(RefCell::new(Vec::new()));
        let sink = edits.clone();
        let mut fixture = Fixture::new(move |ui| {
            let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
            sink.borrow_mut().extend(out.edits);
        });
        fixture.room(vec2(402.0, 600.0)).settle();
        let leading = fixture.by_label("Leading").expect("the leading field is shown");
        fixture.click(&leading).settle();
        fixture.type_text("30").key(finish, Modifiers::NONE).settle();
        let befores: Vec<Mixed<CharacterChange>> = edits
            .borrow()
            .iter()
            .filter_map(|event| match event {
                EditEvent::Begin { before, .. } | EditEvent::Commit { before, .. } | EditEvent::Set { before, .. } => Some(before.clone()),
                EditEvent::Cancel { before, .. } => before.clone(),
                _ => None,
            })
            .filter(|before| matches!(before, Mixed::Same(CharacterChange::Leading(_))))
            .collect();
        befores
    };
    for finish in [Key::Enter, Key::Escape] {
        let befores = befores(finish);
        assert!(!befores.is_empty(), "{finish:?}: the edit reports its before");
        assert!(
            befores.iter().all(|before| *before == Mixed::Same(CharacterChange::Leading(Leading::Auto))),
            "{finish:?}: the before is Auto: {befores:?}"
        );
    }
}

/// The Character panel over Auto leading at `size`, with a caller that applies every leading event it reports (a live
/// update, a commit, a set, and a cancel's before) and shows the leading it then holds. `drive` edits the leading
/// field; the result is the events and the leading the caller holds after them.
fn applied_leading_edit(
    size: Option<f32>,
    drive: impl FnOnce(&mut Fixture),
) -> (Vec<craft_behavior::EditEvent<craft_text::ui::character::CharacterChange>>, Leading) {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use craft_behavior::{EditEvent, Mixed};
    use craft_text::ui::character::CharacterChange;

    let held = Rc::new(Cell::new(Leading::Auto));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let (holds, sink) = (held.clone(), edits.clone());
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { size, leading: Some(holds.get()), ..CharacterValues::default() };
        let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
        for event in out.edits {
            let landed = match &event {
                EditEvent::Cancel { before: Some(Mixed::Same(CharacterChange::Leading(before))), .. } => Some(*before),
                event => match event.value() {
                    Some(CharacterChange::Leading(leading)) => Some(*leading),
                    _ => None,
                },
            };
            if let Some(landed) = landed {
                holds.set(landed);
            }
            sink.borrow_mut().push(event);
        }
    });
    fixture.room(vec2(402.0, 600.0)).settle();
    let leading = fixture.by_label("Leading").expect("the leading field is shown");
    fixture.click(&leading).settle();
    drive(&mut fixture);
    let events = edits.borrow().clone();
    (events, held.get())
}

/// Typing a number over Auto leading and clearing it again proposes nothing for the blank: Enter on it commits no
/// leading (the blank is no value, so the edit stays open to correct). The emptied field puts back the leading it showed
/// before the typing, taking back the fixed leading the caller applied on the way, and Escape then ends the gesture at
/// Auto.
/// With a mixed size and with one size (both read "(Auto)"; at one 36 pt size the edit starts from 36 × 120 % = 43.2).
#[trial]
fn a_cleared_edit_over_auto_leading_ends_back_at_auto() {
    use craft_behavior::EditEvent;
    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};

    for size in [None, Some(36.0)] {
        let (events, held) = applied_leading_edit(size, |fixture| {
            fixture.type_text("30").settle();
            fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
            fixture.key(Key::Enter, Modifiers::NONE).settle();
        });
        assert!(
            events.iter().all(|event| !matches!(event, EditEvent::Commit { .. } | EditEvent::Set { .. })),
            "{size:?}: the blank commits nothing: {events:?}"
        );
        assert!(matches!(events.last(), Some(EditEvent::Update { .. })), "{size:?}: the edit stays open on the blank: {events:?}");
        let fixed =
            |event: &EditEvent<CharacterChange>| matches!(event, EditEvent::Update { value: CharacterChange::Leading(Leading::Fixed(30.0)), .. });
        assert!(events.iter().any(fixed), "{size:?}: the live update applied before the blank: {events:?}");
        // The emptied field puts back the value it held before the typing: Auto over a mixed size, the 43.2 pt it edits from for
        // Auto at one 36 pt size (the same line spacing); the edit's before stays Auto, so Escape below ends at Auto.
        let shown = if size.is_some() { Leading::Fixed(43.2) } else { Leading::Auto };
        assert_eq!(held, shown, "{size:?}: the emptied field puts back the leading shown before the typing: {events:?}");

        let (events, held_after_escape) = applied_leading_edit(size, |fixture| {
            fixture.type_text("30").settle();
            fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            fixture.key(Key::Escape, Modifiers::NONE).settle();
        });
        assert!(matches!(events.last(), Some(EditEvent::Cancel { .. })), "{size:?}: Escape ends the gesture: {events:?}");
        assert_eq!(held_after_escape, Leading::Auto, "{size:?}: the leading is Auto again: {events:?}");
    }
}

/// Once a caller has applied a live update (Auto, then a fixed 30 pt), the gesture still ends with Auto as its before:
/// Escape takes the leading back to Auto, and Enter commits 30 pt over Auto, not over the fixed 43.2 pt the field edits from
/// for Auto at one size.
#[trial]
fn an_edit_after_a_live_update_keeps_auto_as_its_before() {
    use craft_behavior::{EditEvent, Mixed};
    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};

    let auto = Mixed::Same(CharacterChange::Leading(Leading::Auto));
    for size in [None, Some(36.0)] {
        for (finish, ends_at) in [(Key::Escape, Leading::Auto), (Key::Enter, Leading::Fixed(30.0))] {
            let (events, held) = applied_leading_edit(size, |fixture| {
                fixture.key(Key::A, Modifiers::COMMAND).type_text("30").settle();
                fixture.key(finish, Modifiers::NONE).settle();
            });
            assert!(
                events.iter().any(|event| matches!(event, EditEvent::Update { .. })),
                "{size:?} {finish:?}: the caller applied a live update: {events:?}"
            );
            let terminal = events.iter().rev().find(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. }));
            let before = match terminal {
                Some(EditEvent::Commit { before, .. }) => Some(before.clone()),
                Some(EditEvent::Cancel { before, .. }) => before.clone(),
                _ => None,
            };
            assert_eq!(before, Some(auto.clone()), "{size:?} {finish:?}: the gesture ends with Auto as its before: {events:?}");
            assert_eq!(held, ends_at, "{size:?} {finish:?}: {events:?}");
        }
    }
}

/// When the host changes the leading under a running edit, the framework cancels the edit without a before (there is
/// nothing to restore). The leading field passes that on: it does not put the before it stored at the start (Auto) back
/// over the leading the host set.
#[trial]
fn a_host_change_during_a_leading_edit_cancels_without_a_before() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use craft_behavior::{CancelReason, EditEvent, Mixed};
    use craft_text::ui::character::CharacterChange;

    for size in [None, Some(36.0)] {
        let held = Rc::new(Cell::new(Leading::Auto));
        let edits = Rc::new(RefCell::new(Vec::new()));
        let (holds, sink) = (held.clone(), edits.clone());
        let mut fixture = Fixture::new(move |ui| {
            let values = CharacterValues { size, leading: Some(holds.get()), ..CharacterValues::default() };
            let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
            for event in out.edits {
                let landed = match &event {
                    EditEvent::Cancel { before: Some(Mixed::Same(CharacterChange::Leading(before))), .. } => Some(*before),
                    event => match event.value() {
                        Some(CharacterChange::Leading(leading)) => Some(*leading),
                        _ => None,
                    },
                };
                if let Some(landed) = landed {
                    holds.set(landed);
                }
                sink.borrow_mut().push(event);
            }
        });
        fixture.room(vec2(402.0, 600.0)).settle();
        let leading = fixture.by_label("Leading").expect("the leading field is shown");
        fixture.click(&leading).settle();
        fixture.type_text("30").settle();
        held.set(Leading::Fixed(12.0));
        fixture.settle();
        let events = edits.borrow().clone();
        let cancel = events.iter().rev().find_map(|event| match event {
            EditEvent::Cancel { reason, before, .. } => Some((*reason, before.clone())),
            _ => None,
        });
        assert_eq!(cancel, Some((CancelReason::HostChanged, None)), "{size:?}: the host's change cancels the edit with no before: {events:?}");
        assert_eq!(held.get(), Leading::Fixed(12.0), "{size:?}: the host's leading stands: {events:?}");
    }
}

#[trial]
fn character_scale_menus_apply_the_selected_percentage() {
    use craft_text::ui::character::CharacterChange;
    use std::{cell::RefCell, rc::Rc};

    for (label, expected) in
        [("Vertical scale", CharacterChange::VerticalScale(125.0)), ("Horizontal scale", CharacterChange::HorizontalScale(125.0))]
    {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let sink = picked.clone();
        let mut fixture = Fixture::new(move |ui| {
            let values = CharacterValues { vertical_scale: Some(121.0), horizontal_scale: Some(100.0), ..CharacterValues::default() };
            let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
            sink.borrow_mut().extend(out.edits.iter().filter_map(|event| event.value().cloned()));
        });
        fixture.room(vec2(402.0, 800.0)).settle();
        let field = fixture.by_label(label).expect("scale field").rect;
        fixture.click_at(egui::pos2(field.right() - 8.0, field.center().y)).settle();
        let row = fixture.texts().iter().find(|run| run.text == "125").expect("125 percent preset").rect;
        fixture.click_at(row.center()).settle();
        assert!(picked.borrow().contains(&expected), "{label} applies the selected percentage");
    }
}

/// The Language select of text that mixes languages shows the app's word for it, read as its value, and the other
/// selects keep their own.
#[trial]
fn the_language_select_shows_the_apps_word_for_mixed_languages() {
    use craft_ui::contract::Role;

    let values = CharacterValues { language: None, digits: None, ..CharacterValues::default() };
    let pairs = |list: [(&str, &str); 2]| list.map(|(t, n)| (t.to_owned(), n.to_owned())).to_vec();
    let languages = pairs([("en-US", "English: USA"), ("de-DE", "German")]);
    let digits = pairs([("western", "Western"), ("devanagari", "Devanagari")]);
    let mut fixture = Fixture::new(move |ui| {
        CharacterControls::new("Character", &values, &[], &[]).digits(&digits).languages(&languages).language_mixed_label("Several").show(ui);
    });
    fixture.idle(10);
    let value = |fixture: &Fixture, label: &str| {
        let node = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} select is shown")).node;
        assert!(fixture.tree().role_of(node) == Some(Role::COMBO_BOX), "{label} is a select");
        fixture.tree().value_of(node).map(str::to_owned)
    };
    assert_eq!(value(&fixture, "Language").as_deref(), Some("Several"), "the Language select reads the app's word");
    let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    assert!(texts.iter().any(|text| text == "Several"), "and shows it: {texts:?}");
    let digits = value(&fixture, "Digits");
    assert!(digits.is_some_and(|digits| !digits.is_empty() && digits != "Several"), "the Digits select keeps its own word");
}

/// #12081: the Character panel's colour well of a host whose target has no colour to change (a Type Mask edit in
/// PhotoCraft). With the glyph named, the well reports no colour and its click still files a request that carries no
/// colour; with none named, it keeps the colour it always showed.
#[trial]
fn a_well_named_a_glyph_shows_no_colour_and_still_files_its_request() {
    use craft_behavior::IconId;
    use craft_theme::Rgba;
    use craft_ui::runtime::requests::ColorRequest;
    use std::cell::RefCell;
    use std::rc::Rc;

    for glyph in [None, Some(IconId::new("question_mark"))] {
        let asked: Rc<RefCell<Vec<ColorRequest>>> = Rc::default();
        let sink = asked.clone();
        let placeholder = glyph.clone();
        let mut fixture = Fixture::new(move |ui| {
            let values = CharacterValues { color: Some(Rgba([51, 102, 153, 255])), ..CharacterValues::default() };
            let controls = CharacterControls::new("Character", &values, &[], &[]);
            let controls = match placeholder.clone() {
                Some(icon) => controls.color_placeholder(icon),
                None => controls,
            };
            if let Some(request) = controls.show(ui).requests.take_color() {
                sink.borrow_mut().push(request);
            }
        });
        fixture.room(vec2(402.0, 900.0)).settle();
        let well = fixture.by_label("Text color").expect("the colour well is shown");
        let value = fixture.tree().value_of(well.node).map(str::to_owned);
        assert_eq!(value.is_some(), glyph.is_none(), "only a well with no glyph names a colour: {glyph:?} {value:?}");
        fixture.click(&well).idle(4);
        let asked = asked.borrow();
        assert_eq!(asked.len(), 1, "the click files one request either way: {glyph:?}");
        assert_eq!(asked[0].color.is_some(), glyph.is_none(), "a placeholder well's request carries no colour: {glyph:?}");
    }
}

/// Why the host greys its Proportional Metrics button in the trials below.
const PALT_REASON: &str = "Proportional Metrics is always on for this text";

/// The East Asian OpenType buttons a host adds after the eight (storytold/photocraft#21404): Proportional Metrics shown
/// on and greyed, Kana and Roman Italics pressed by the values' tags.
fn east_asian_opentype_rows() -> Vec<craft_text::ui::character::OpenTypeRow> {
    use craft_text::ui::character::OpenTypeRow;
    vec![
        OpenTypeRow::new("palt", "Proportional Metrics", "text").on(Some(true)).disabled(PALT_REASON),
        OpenTypeRow::new("hkna", "Kana", "text"),
        OpenTypeRow::new("ital", "Roman Italics", "text_italic"),
    ]
}

/// The changes a fixture's controls reported, in order.
type Changes = std::rc::Rc<std::cell::RefCell<Vec<craft_text::ui::character::CharacterChange>>>;

/// Character controls with the host's East Asian OpenType buttons over text with Standard Ligatures and Kana on; the
/// edits the controls report land in the returned list.
fn character_with_host_opentype() -> (Fixture, Changes) {
    use std::{cell::RefCell, rc::Rc};

    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let rows = east_asian_opentype_rows();
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { opentype: vec!["liga", "hkna"], ..CharacterValues::default() };
        let output = CharacterControls::new("Character", &values, &[], &[]).opentype_rows(&rows).show(ui);
        sink.borrow_mut().extend(output.edits.iter().filter_map(|edit| edit.value().cloned()));
    });
    fixture.room(vec2(402.0, 1000.0)).settle();
    (fixture, edits)
}

/// The pressed state the accessibility tree reports for the control named `label`.
fn toggled_state(fixture: &Fixture, label: &str) -> Option<craft_behavior::Mixed<bool>> {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
    fixture.tree().toggled_of(target.node)
}

/// Whether `first` comes before `second` in reading order: on an earlier line of a wrapped row, or to its left on the
/// same line.
fn reads_before(first: Rect, second: Rect) -> bool {
    let same_line = (first.center().y - second.center().y).abs() < first.height().min(second.height()) / 2.0;
    if same_line { first.center().x < second.center().x } else { first.center().y < second.center().y }
}

#[trial]
fn a_host_adds_opentype_buttons_after_the_eight_and_they_report_their_tag() {
    use craft_behavior::Mixed;
    use craft_text::ui::character::CharacterChange;

    let (mut fixture, edits) = character_with_host_opentype();

    let order = ["Standard Ligatures", "Fractions", "Proportional Metrics", "Kana", "Roman Italics"];
    let rects: Vec<Rect> = order.iter().map(|label| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect).collect();
    for (pair, labels) in rects.windows(2).zip(order.windows(2)) {
        assert!(reads_before(pair[0], pair[1]), "{} comes before {}: {pair:?}", labels[0], labels[1]);
    }

    // A host button is pressed by its tag in the values, like the eight.
    assert!(matches!(toggled_state(&fixture, "Standard Ligatures"), Some(Mixed::Same(true))), "liga is on in the values");
    assert!(matches!(toggled_state(&fixture, "Fractions"), Some(Mixed::Same(false))), "frac is off in the values");
    assert!(matches!(toggled_state(&fixture, "Kana"), Some(Mixed::Same(true))), "hkna is on in the values");
    assert!(matches!(toggled_state(&fixture, "Roman Italics"), Some(Mixed::Same(false))), "ital is off in the values");

    for label in ["Kana", "Roman Italics"] {
        let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        assert!(!fixture.tree().is_disabled_key(target.node), "{label} takes input");
        fixture.click(&target).settle();
    }
    let changes = edits.borrow().clone();
    assert!(changes.contains(&CharacterChange::OpenType { tag: "hkna", on: false }), "a press turns the pressed Kana off: {changes:?}");
    assert!(changes.contains(&CharacterChange::OpenType { tag: "ital", on: true }), "a press turns Roman Italics on: {changes:?}");
}

#[trial]
fn a_disabled_host_opentype_button_keeps_its_state_takes_no_input_and_says_why() {
    use craft_behavior::Mixed;
    use craft_text::ui::character::CharacterChange;
    use craft_ui::contract::tooltip::DELAY;
    use craft_ui::testing::pointer::moved;

    let (mut fixture, edits) = character_with_host_opentype();

    let proportional = fixture.by_label("Proportional Metrics").expect("Proportional Metrics is shown");
    assert!(fixture.tree().is_disabled_key(proportional.node), "the host greyed Proportional Metrics");
    assert!(matches!(toggled_state(&fixture, "Proportional Metrics"), Some(Mixed::Same(true))), "it shows the host's state, not the values'");

    fixture.click(&proportional).settle();
    let refused = edits.borrow().clone();
    assert!(
        !refused.iter().any(|change| matches!(change, CharacterChange::OpenType { tag: "palt", .. })),
        "a greyed button takes no click: {refused:?}"
    );

    // The same click reaches an enabled host button: the click above was refused, not lost.
    let italics = fixture.by_label("Roman Italics").expect("Roman Italics is shown");
    fixture.click(&italics).settle();
    let changes = edits.borrow().clone();
    assert!(changes.contains(&CharacterChange::OpenType { tag: "ital", on: true }), "an enabled host button reports its click: {changes:?}");

    fixture.frame(vec![moved(proportional.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    assert!(texts.iter().any(|text| text.contains(PALT_REASON)), "the greyed button's tooltip says why: {texts:?}");
}
