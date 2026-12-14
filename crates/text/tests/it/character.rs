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

/// Real Character size typing: rejected drafts restore the field once without any formatting edit.
#[trial]
fn character_invalid_entry_uses_the_decimal_comma_and_preserves_size() {
    use craft_host::{AppInfo, Host};
    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};
    use std::{cell::RefCell, rc::Rc, sync::Arc};

    for (region, text, expected, invalid) in [
        ("de", "abc", None, true),
        ("de", "0.004", None, true),
        ("de", "12.345", None, true),
        ("de", "12,5", Some(12.5), false),
        ("de", "10px", Some(10.0), false),
        ("de", "1in", Some(72.0), false),
        ("de", "1cm", Some(72.0 / 2.54), false),
        ("en", "12.5", Some(12.5), false),
        ("en", "abc", None, false),
        ("en", "0", Some(0.1), false),
        ("en", "2000", Some(1296.0), false),
        ("de", "0", Some(0.1), false),
    ] {
        let edits = Rc::new(RefCell::new(Vec::new()));
        let reports = Rc::new(RefCell::new(Vec::new()));
        let (sink, alerts) = (edits.clone(), reports.clone());
        let mut fixture = Fixture::new(move |ui| {
            let values = CharacterValues { size: Some(30.0), ..Default::default() };
            let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
            sink.borrow_mut().extend(out.edits);
            alerts.borrow_mut().extend(out.size_invalid_entry);
        });
        let (i18n, problems) = craft_i18n::I18n::from_owned([], &[]);
        assert!(problems.is_empty());
        i18n.set_format(craft_i18n::Format::from_tag(region));
        let host = Host::builder(AppInfo { id: "character-invalid-entry", name: "Character", version: "0" }).i18n(Arc::new(i18n)).build();
        fixture.host(Arc::new(host)).room(vec2(420.0, 800.0)).settle();
        let size = fixture.by_label("Font size").unwrap();
        fixture.click(&size).settle();
        fixture.key(Key::A, Modifiers::COMMAND);
        for character in text.chars() {
            fixture.type_text(&character.to_string()).settle();
        }
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        let sizes: Vec<_> = edits
            .borrow()
            .iter()
            .filter_map(|edit| match edit.value() {
                Some(CharacterChange::Size(value)) => Some(*value),
                _ => None,
            })
            .collect();
        if let Some(expected) = expected {
            assert!(sizes.iter().any(|value| (f64::from(*value) - expected).abs() < 0.01), "{region} {text}: {sizes:?}");
        } else {
            assert!(sizes.is_empty(), "{region} {text}: no formatting edit: {sizes:?}");
        }
        assert_eq!(reports.borrow().len(), usize::from(invalid), "{region} {text}: one report only");
        if invalid {
            assert_eq!(reports.borrow()[0].kept, 30.0);
            assert_eq!(reports.borrow()[0].range, 0.1..=1296.0);
            assert!(fixture.texts().iter().any(|run| run.text == "30"), "restored field");
        }
    }
}

#[trial]
fn character_invalid_entry_reports_fractional_bounds_even_in_whole_display_units() {
    use craft_host::{AppInfo, Host};
    use craft_text::ui::DocUnit;
    use craft_ui::runtime::env::UnitKind;
    use egui::{Key, Modifiers};
    use std::{cell::RefCell, rc::Rc, sync::Arc};

    for kind in [UnitKind::Pixels, UnitKind::Points, UnitKind::Inches] {
        let reports = Rc::new(RefCell::new(Vec::new()));
        let alerts = reports.clone();
        let mut fixture = Fixture::new(move |ui| {
            let values = CharacterValues { size: Some(30.0), ..Default::default() };
            let out = CharacterControls::new("Character", &values, &[], &[]).unit(DocUnit::new(kind, 72.0)).show(ui);
            alerts.borrow_mut().extend(out.size_invalid_entry);
        });
        let (i18n, problems) = craft_i18n::I18n::from_owned([], &[]);
        assert!(problems.is_empty());
        i18n.set_format(craft_i18n::Format::from_tag("de"));
        let host =
            Arc::new(Host::builder(AppInfo { id: "character-fractional-alert", name: "Character", version: "0" }).i18n(Arc::new(i18n)).build());
        fixture.host(host.clone()).room(vec2(420.0, 800.0)).settle();
        let size = fixture.by_label("Font size").unwrap();
        fixture.click(&size).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("12.345").key(Key::Enter, Modifiers::NONE).settle();
        let alerts = reports.borrow();
        assert_eq!(alerts.len(), 1);
        let alert = alerts[0].clone();
        assert!(!alert.whole, "Character size accepts fractional input: {kind:?}");
        assert_eq!(alert.unit_kind, Some(kind), "the shown unit is retained");
        drop(alerts);
        let mut notice = Fixture::new(move |ui| {
            craft_ui::dialog::Alert::invalid_entry("Size", &alert, &craft_ui::runtime::env::Env::of(ui)).show(ui);
        });
        notice.host(host).room(vec2(800.0, 600.0)).settle();
        let text: String = notice.texts().iter().map(|run| run.text.as_str()).collect();
        assert!(!text.contains("integer"), "the actual notice must not request an integer: {text}");
        let low = if kind == UnitKind::Inches { "0,0014" } else { "0,1" };
        assert!(text.contains(low), "the notice retains a nonzero fractional lower bound: {kind:?}: {text}");
    }
}

#[trial]
fn character_rejected_submit_keeps_the_dialog_open_but_valid_enter_and_escape_keep_their_roles() {
    character_submit_dialog_diagnostic(false, false);
}

/// Diagnostic control: apply actual size events back to the host values before its next frame.
#[trial]
fn character_submit_diagnostic_with_host_size_round_trip() {
    character_submit_dialog_diagnostic(true, false);
}

/// Diagnostic control: the same real dialog with valid-only input, no prior refusal.
#[trial]
fn character_submit_diagnostic_valid_only() {
    character_submit_dialog_diagnostic(false, true);
}

type CharacterSubmitSnapshots = std::rc::Rc<std::cell::RefCell<std::collections::VecDeque<(bool, f32, Option<f32>, bool, bool, Option<usize>)>>>;

fn character_submit_fixture(
    round_trip: bool,
    shown: std::rc::Rc<std::cell::Cell<bool>>,
    answers: std::rc::Rc<std::cell::RefCell<Vec<usize>>>,
    alerts: std::rc::Rc<std::cell::RefCell<Vec<craft_ui::text::RangeAlert>>>,
    changes: std::rc::Rc<std::cell::RefCell<Vec<craft_behavior::EditEvent<craft_text::ui::character::CharacterChange>>>>,
    observed: CharacterSubmitSnapshots,
) -> Fixture {
    use craft_text::ui::character::CharacterChange;
    use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
    use craft_ui::dialog::Dialog;
    use craft_ui::sections::{DialogRole, FooterButton};
    use egui::Key;
    use std::cell::Cell;
    let mut other = String::new();
    let stored_size = Cell::new(30.0);
    // Keep only the last 16 eventful frames of this fixture; assertions format these only on failure.
    Fixture::new(move |ui| {
        let mut now = shown.get();
        let enter = ui.ctx().input(|i| i.events.iter().any(|event| matches!(event, egui::Event::Key { key: Key::Enter, pressed: true, .. })));
        let host_size = stored_size.get();
        let mut size_edit = None;
        let mut invalid = false;
        let out = Dialog::new("Type settings")
            .close_on_enter(true)
            .opened(Bind::bound(&mut now))
            .buttons([FooterButton::new("Apply", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                let values = CharacterValues { size: Some(stored_size.get()), ..Default::default() };
                let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
                size_edit = out
                    .edits
                    .iter()
                    .filter_map(|event| match event.landed() {
                        Some(CharacterChange::Size(value)) => Some(*value),
                        _ => None,
                    })
                    .next_back();
                invalid = out.size_invalid_entry.is_some();
                if round_trip {
                    for event in &out.edits {
                        if let Some(CharacterChange::Size(value)) = event.landed() {
                            stored_size.set(*value);
                        }
                    }
                }
                alerts.borrow_mut().extend(out.size_invalid_entry);
                changes.borrow_mut().extend(out.edits);
                craft_ui::text::TextField::new("Another field", Bind::bound(&mut other)).show(ui);
            });
        if enter || size_edit.is_some() || invalid || now != shown.get() || out.picked.is_some() {
            let mut frames = observed.borrow_mut();
            if frames.len() == 16 {
                frames.pop_front();
            }
            // (Enter present, host size, last size edit, invalid entry, open, picked)
            frames.push_back((enter, host_size, size_edit, invalid, now, out.picked));
        }
        if let Some(pick) = out.picked {
            answers.borrow_mut().push(pick);
        }
        shown.set(now);
    })
}

fn character_submit_dialog_diagnostic(round_trip: bool, valid_only: bool) {
    use craft_host::{AppInfo, Host};
    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};
    use std::{
        cell::{Cell, RefCell},
        collections::VecDeque,
        rc::Rc,
        sync::Arc,
    };

    for (text, end) in [("12.345", "enter"), ("12,5", "enter"), ("12.345", "blur"), ("12.345", "escape")] {
        if valid_only && text != "12,5" {
            continue;
        }
        let open = Rc::new(Cell::new(true));
        let picks = Rc::new(RefCell::new(Vec::new()));
        let reports = Rc::new(RefCell::new(Vec::new()));
        let edits = Rc::new(RefCell::new(Vec::new()));
        let snapshots = Rc::new(RefCell::new(VecDeque::new()));
        let mut fixture = character_submit_fixture(round_trip, open.clone(), picks.clone(), reports.clone(), edits.clone(), snapshots.clone());
        let (i18n, problems) = craft_i18n::I18n::from_owned([], &[]);
        assert!(problems.is_empty());
        i18n.set_format(craft_i18n::Format::from_tag("de"));
        let host = Host::builder(AppInfo { id: "character-submit-dialog", name: "Character", version: "0" }).i18n(Arc::new(i18n)).build();
        fixture.host(Arc::new(host)).room(vec2(700.0, 1400.0)).settle();
        let size = fixture.by_label("Font size").unwrap();
        fixture.click(&size).settle();
        fixture.key(Key::A, Modifiers::COMMAND);
        for character in text.chars() {
            fixture.type_text(&character.to_string()).settle();
        }
        match end {
            "enter" => {
                fixture.key(Key::Enter, Modifiers::NONE).settle();
            }
            "escape" => {
                fixture.key(Key::Escape, Modifiers::NONE).settle();
            }
            _ => {
                let other = fixture.by_label("Another field").unwrap();
                fixture.click(&other).settle();
            }
        }
        let valid = text == "12,5";
        assert_eq!(open.get(), !valid && end != "escape", "{text} {end}: only the intended dialog ending closes it; frames={:?}", snapshots.borrow());
        assert_eq!(&*picks.borrow(), if valid { &[0][..] } else { &[][..] }, "{text} {end}: only valid Enter picks Apply");
        assert_eq!(reports.borrow().len(), usize::from(!valid && end == "enter"), "only the rejected Enter reports an invalid entry");
        let sizes: Vec<_> = edits
            .borrow()
            .iter()
            .filter_map(|edit| match edit.value() {
                Some(CharacterChange::Size(value)) => Some(*value),
                _ => None,
            })
            .collect();
        if valid {
            assert!(sizes.contains(&12.5), "valid Enter still applies its value");
        } else {
            assert!(sizes.is_empty(), "{end}: rejected and cancelled drafts apply no size: {sizes:?}");
        }
        if !valid && end == "enter" {
            let focused = fixture.focused_stop();
            assert!(focused.is_some(), "the rejected field retains focus");
            fixture.key(Key::A, Modifiers::COMMAND);
            for character in "12,5".chars() {
                fixture.type_text(&character.to_string()).settle();
            }
            assert_eq!(fixture.focused_stop(), focused, "the correction stays in the same field");
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert!(
                edits.borrow().iter().any(|event| matches!(event.value(), Some(CharacterChange::Size(value)) if *value == 12.5)),
                "the corrected draft really commits; frames={:?}",
                snapshots.borrow()
            );
            assert!(!open.get(), "a later valid Enter still accepts this same dialog; frames={:?}", snapshots.borrow());
            assert_eq!(&*picks.borrow(), &[0]);
            assert_eq!(reports.borrow().len(), 1, "the earlier refusal is not repeated");
        } else if end == "blur" {
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert!(!open.get(), "Enter in another field still reaches the default button");
            assert_eq!(&*picks.borrow(), &[0]);
            assert!(reports.borrow().is_empty(), "a rejected blur never becomes a refused Submit");
        }
    }
}

/// Compare the ordinary numeric default route with Character's unchanged decimal-point route.
#[trial]
fn ordinary_number_field_valid_enter_reaches_the_same_dialog_default() {
    character_dialog_default_parity(false);
}

#[trial]
fn decimal_point_character_valid_enter_reaches_the_same_dialog_default() {
    character_dialog_default_parity(true);
}

fn character_dialog_default_parity(character: bool) {
    use craft_host::{AppInfo, Host};
    use craft_text::ui::character::CharacterChange;
    use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
    use craft_ui::dialog::Dialog;
    use craft_ui::runtime::env::RootEnv;
    use craft_ui::sections::{DialogRole, FooterButton};
    use craft_ui::text::{NumberEnter, NumberField};
    use egui::{Key, Modifiers};
    use std::{cell::Cell, rc::Rc, sync::Arc};

    let open = Rc::new(Cell::new(true));
    let value = Rc::new(Cell::new(30.0_f32));
    let picked = Rc::new(Cell::new(None));
    let (shown, held, answer) = (open.clone(), value.clone(), picked.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = shown.get();
        let out = Dialog::new("Type settings")
            .close_on_enter(true)
            .opened(Bind::bound(&mut now))
            .buttons([FooterButton::new("Apply", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                if character {
                    let values = CharacterValues { size: Some(held.get()), ..Default::default() };
                    let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
                    for event in out.edits {
                        if let Some(CharacterChange::Size(size)) = event.landed() {
                            held.set(*size);
                        }
                    }
                } else {
                    let out = NumberField::new("Font size", Bind::given(Some(f64::from(held.get())))).show(ui);
                    if let Some(size) = out.value().copied().flatten() {
                        held.set(size as f32);
                    }
                }
            });
        if out.picked.is_some() {
            answer.set(out.picked);
        }
        shown.set(now);
    });
    let mut root = RootEnv::new();
    root.values.set(NumberEnter::DefaultAction);
    let (i18n, problems) = craft_i18n::I18n::from_owned([], &[]);
    assert!(problems.is_empty());
    i18n.set_format(craft_i18n::Format::from_tag("en"));
    let host = Host::builder(AppInfo { id: "character-submit-parity", name: "Character", version: "0" }).i18n(Arc::new(i18n)).build();
    fixture.host(Arc::new(host)).root(root).room(vec2(700.0, 1400.0)).settle();
    let field = fixture.by_label("Font size").unwrap();
    fixture.click(&field).settle();
    let focus = fixture.focused_stop();
    assert!(focus.is_some(), "the clicked numeric field owns focus");
    fixture.key(Key::A, Modifiers::COMMAND);
    for ch in "12.5".chars() {
        fixture.type_text(&ch.to_string()).settle();
    }
    assert_eq!(fixture.focused_stop(), focus, "typing stays in the clicked numeric field");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), 12.5, "character={character}: actual valid size commits");
    assert_eq!((open.get(), picked.get()), (false, Some(0)), "character={character}: default numeric Enter commits and activates Apply");
}

/// A refused deferred draft must not undo the successful wheel edit that immediately preceded it.
#[trial]
fn character_rejected_typing_preserves_the_preceding_wheel_edit() {
    use craft_behavior::{EditEvent, GESTURE_GAP};
    use craft_host::{AppInfo, Host};
    use craft_text::ui::character::CharacterChange;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use egui::{Key, Modifiers};
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
        sync::Arc,
    };

    for end in [Key::Enter, Key::Escape] {
        let size = Rc::new(Cell::new(30.0));
        let edits = Rc::new(RefCell::new(Vec::new()));
        let reports = Rc::new(Cell::new(0));
        let (held, changes, alerts) = (size.clone(), edits.clone(), reports.clone());
        let mut fixture = Fixture::new(move |ui| {
            let values = CharacterValues { size: Some(held.get()), ..Default::default() };
            let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
            for event in &out.edits {
                if let Some(CharacterChange::Size(value)) = event.landed() {
                    held.set(*value);
                }
            }
            changes.borrow_mut().extend(out.edits);
            alerts.set(alerts.get() + usize::from(out.size_invalid_entry.is_some()));
        });
        let (i18n, problems) = craft_i18n::I18n::from_owned([], &[]);
        assert!(problems.is_empty());
        i18n.set_format(craft_i18n::Format::from_tag("de"));
        let host = Host::builder(AppInfo { id: "character-wheel-draft", name: "Character", version: "0" }).i18n(Arc::new(i18n)).build();
        fixture.host(Arc::new(host)).room(vec2(700.0, 1400.0)).settle();
        let field = fixture.by_label("Font size").unwrap();
        fixture.click(&field).settle();
        fixture.frame(vec![moved(field.center())]);
        edits.borrow_mut().clear();
        let started = fixture.ctx().input(|input| input.time);
        fixture.frame(vec![wheel_lines(1.0)]);
        assert_eq!(size.get(), 31.0, "the actual wheel notch applies before typing");
        assert!(!edits.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the wheel has not timed out");
        fixture.key(Key::A, Modifiers::COMMAND).type_text("abc").key(end, Modifiers::NONE);
        assert!(fixture.ctx().input(|input| input.time) - started < GESTURE_GAP, "typing ends before the wheel timeout");
        assert_eq!(size.get(), 31.0, "{end:?}: refusing the text preserves the successful notch");
        assert_eq!(
            edits.borrow().iter().filter(|event| matches!(event, EditEvent::Commit { .. })).count(),
            1,
            "the wheel commits once before the separate typing run"
        );
        assert_eq!(reports.get(), usize::from(end == Key::Enter));
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(size.get(), 31.0, "the later wheel end never restores its old start");
        assert_eq!(edits.borrow().iter().filter(|event| matches!(event, EditEvent::Commit { .. })).count(), 1);
    }
}
