use craft_text::ui::character::{CharacterControls, CharacterRows, CharacterValues, Kerning, Leading};
use craft_theme::TextSize;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, vec2};

/// A saved feature can stay pressed while the host cannot apply it. Pointer and keyboard
/// activation must leave it alone, and adjacent editable features must still return edits.
#[trial]
fn opentype_reasons_disable_individual_buttons_without_changing_their_values() {
    use craft_behavior::Mixed;
    use craft_text::ui::character::CharacterChange;
    use craft_ui::testing::focus::AccessActionKind;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    let edits = Rc::new(RefCell::new(Vec::new()));
    let received = Rc::clone(&edits);
    let restricted = Rc::new(Cell::new(false));
    let restrict = Rc::clone(&restricted);
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { opentype: vec!["swsh"], ..Default::default() };
        let reasons = [("swsh", "Missing substitution".into()), ("dlig", "Font information pending".into())];
        let controls = CharacterControls::new("Character", &values, &[], &[]);
        let out = if restrict.get() { controls.disabled_opentype(&reasons) } else { controls }.show(ui);
        for edit in out.edits {
            if let Some(CharacterChange::OpenType { tag, on }) = edit.value() {
                received.borrow_mut().push((*tag, *on));
            }
        }
    });
    fixture.room(vec2(420.0, 800.0)).settle();
    let swash = fixture.by_label("Swash").expect("Swash starts editable");
    fixture.access(AccessActionKind::Focus, &swash);
    assert_eq!(fixture.tree().focused_key(), swash.node);
    restricted.set(true);
    fixture.idle(2).key(egui::Key::Space, egui::Modifiers::NONE);
    assert!(edits.borrow().is_empty(), "Space must not switch a feature after its font becomes unavailable");
    for (label, pressed, reason) in [("Swash", true, "Missing substitution"), ("Discretionary Ligatures", false, "Font information pending")] {
        let target = fixture.by_label(label).expect("the disabled button is present");
        assert!(fixture.tree().is_disabled_key(target.node));
        assert_eq!(fixture.tree().toggled_of(target.node), Some(Mixed::Same(pressed)));
        assert_eq!(fixture.tree().description_of(target.node), Some(reason));
        fixture.click(&target).idle(2);
        fixture.access(AccessActionKind::Click, &target).idle(2);
        assert!(edits.borrow().is_empty());
    }
    let fractions = fixture.by_label("Fractions").expect("an omitted tag is editable");
    assert!(!fixture.tree().is_disabled_key(fractions.node));
    fixture.click(&fractions).idle(2);
    assert_eq!(&*edits.borrow(), &[("frac", true)]);
    restricted.set(false);
    fixture.idle(2);
    let swash = fixture.by_label("Swash").expect("the saved feature is still present");
    assert!(!fixture.tree().is_disabled_key(swash.node));
    assert_eq!(fixture.tree().description_of(swash.node), None);
    assert_eq!(fixture.tree().toggled_of(swash.node), Some(Mixed::Same(true)));
    fixture.access(AccessActionKind::Focus, &swash).key(egui::Key::Space, egui::Modifiers::NONE).idle(2);
    assert_eq!(&*edits.borrow(), &[("frac", true), ("swsh", false)]);
}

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
        for value in ["144", "172.8", "Metrics"] {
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
