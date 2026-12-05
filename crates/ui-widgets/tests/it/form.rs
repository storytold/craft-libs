//! `SliderField`: Tab visits its slider and its number field in the order a reader meets them on the row. `Field`: a
//! readout row keeps an editable row's pitch.

use craft_ui::contract::{Bind, Props as _, Role, Show as _, ShowContainer as _, TooltipSpec};
use craft_ui::display::Text;
use craft_ui::form::{Field, SliderField, SliderFieldLayout};
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::Direction;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, trial};
use craft_ui::text::{NumberField, TextField};
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::rc::Rc;

/// A readout field (`Field::value`, read-only text beside its label) is as tall as a field with an editable control,
/// so a form that mixes them keeps one row pitch. Guards against readout rows at the text's own height, which packed
/// an info panel's rows and an export page's Profile and Encoder rows tighter than their neighbours.
#[trial]
fn a_readout_field_is_as_tall_as_an_editable_one() {
    let rows: Rc<RefCell<Vec<egui::Rect>>> = Rc::default();
    let seen = rows.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut rows = seen.borrow_mut();
        rows.clear();
        let mut name = String::from("Main Edit");
        rows.push(Field::new("Name").show(ui, |ui, _| TextField::new("Name", Bind::bound(&mut name)).show(ui)).output.rect);
        rows.push(Field::new("Profile").value("Main").show(ui, |ui, _| Text::new("Main").show(ui)).output.rect);
    });
    fixture.settle();
    let rows = rows.borrow();
    let (editable, readout) = (rows[0], rows[1]);
    assert!(readout.height() >= editable.height(), "the readout row is {} high, the editable row {}", readout.height(), editable.height());
}

/// A focused control: its role and its name.
type Stop = (Option<Role>, Option<String>);

/// The control keyboard focus is on.
fn focused(fixture: &Fixture) -> Stop {
    let tree = fixture.tree();
    let key = tree.focused_key();
    (tree.role_of(key), tree.name_of(key).map(str::to_owned))
}

/// A row that holds a number field, a slider field laid out as `layout` and another number field, under `direction`.
/// A disabled slider field carries a reason, so its first part stays a Tab stop.
fn row(layout: SliderFieldLayout, direction: Direction, enabled: bool) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        Row::new().show(ui, |ui, _| {
            let mut before = Some(1.0);
            let mut size = 20.0;
            let mut after = Some(2.0);
            NumberField::new("Before", Bind::bound(&mut before)).range(0.0..=10.0).show(ui);
            SliderField::new("Size", Bind::bound(&mut size), 0.0..=100.0)
                .layout(layout)
                .enabled(enabled)
                .tooltip(TooltipSpec::new("The brush size").disabled_text("Pick a brush first"))
                .show(ui);
            NumberField::new("After", Bind::bound(&mut after)).range(0.0..=10.0).show(ui);
        });
    });
    fixture.direction(direction).settle();
    fixture
}

/// The controls `count` presses of Tab reach from the start of `fixture`, then those `count - 1` presses of Shift-Tab
/// reach back from the last one.
fn tabs(fixture: &mut Fixture, count: usize) -> (Vec<Stop>, Vec<Stop>) {
    let mut forward = Vec::new();
    for _ in 0..count {
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        forward.push(focused(fixture));
    }
    let mut back = vec![focused(fixture)];
    for _ in 1..count {
        fixture.key(Key::Tab, Modifiers::SHIFT).settle();
        back.push(focused(fixture));
    }
    (forward, back)
}

/// A part of the slider field.
fn size(role: Role) -> Stop {
    (Some(role), Some("Size".to_owned()))
}

/// The number field `name` beside the slider field.
fn other(name: &str) -> Stop {
    (Some(Role::SPIN_BUTTON), Some(name.to_owned()))
}

/// In both directions, Tab goes from the field before the slider field to its slider, then its number field, then the
/// field after it; Shift-Tab goes back the same way. In the inline layout the slider comes first on the line; in the
/// stacked one the number field is on the caption line above the slider.
#[trial]
fn tab_visits_a_slider_fields_parts_in_reading_order() {
    for (layout, [first, second]) in [
        (SliderFieldLayout::Inline, [size(Role::SLIDER), size(Role::SPIN_BUTTON)]),
        (SliderFieldLayout::Stacked, [size(Role::SPIN_BUTTON), size(Role::SLIDER)]),
    ] {
        let order = vec![other("Before"), first, second, other("After")];
        let reversed: Vec<Stop> = order.iter().rev().cloned().collect();
        for direction in [Direction::Ltr, Direction::Rtl] {
            let (forward, back) = tabs(&mut row(layout, direction, true), order.len());
            assert_eq!(forward, order, "Tab order of a {layout:?} slider field under {direction:?}");
            assert_eq!(back, reversed, "Shift-Tab order of a {layout:?} slider field under {direction:?}");
        }
    }
}

/// A slider field laid out as `layout` under `direction`: inline in a `Field` row that labels it, stacked under its own
/// caption.
fn labelled(layout: SliderFieldLayout, direction: Direction) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let mut size = 20.0;
        if matches!(layout, SliderFieldLayout::Inline) {
            Field::new("Size").show(ui, |ui, _| SliderField::new("Size", Bind::bound(&mut size), 0.0..=100.0).layout(layout).show(ui));
        } else {
            SliderField::new("Size", Bind::bound(&mut size), 0.0..=100.0).layout(layout).show(ui);
        }
    });
    fixture.direction(direction).settle();
    fixture
}

/// The label that names the slider field: the "Size" label node.
fn label(fixture: &Fixture) -> Target {
    let tree = fixture.tree();
    let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some("Size") && tree.role_of(*key) == Some(Role::LABEL));
    key.and_then(|key| fixture.target(key)).unwrap_or_else(|| panic!("no label names the slider field"))
}

/// A click on the label of a slider field focuses its number field, the part that takes typing, whichever part Tab
/// reaches first: inline, where the slider is the first stop, and stacked, under its own caption, in both directions.
/// A pointer click and an accessibility click both go there.
#[trial]
fn a_click_on_a_slider_fields_label_focuses_its_number_field() {
    for layout in [SliderFieldLayout::Inline, SliderFieldLayout::Stacked] {
        for direction in [Direction::Ltr, Direction::Rtl] {
            let mut fixture = labelled(layout, direction);
            let caption = label(&fixture);
            fixture.click(&caption).settle();
            assert_eq!(focused(&fixture), size(Role::SPIN_BUTTON), "a click on a {layout:?} slider field's label under {direction:?}");

            let mut fixture = labelled(layout, direction);
            let caption = label(&fixture);
            fixture.access(AccessActionKind::Click, &caption).settle();
            assert_eq!(focused(&fixture), size(Role::SPIN_BUTTON), "an access click on a {layout:?} slider field's label under {direction:?}");
        }
    }
}

/// An enabled inline slider field's tooltip describes both its parts: the slider Tab reaches first and the number field
/// a click on the row's label focuses.
#[trial]
fn an_inline_slider_fields_tooltip_describes_both_its_parts() {
    let fixture = row(SliderFieldLayout::Inline, Direction::Ltr, true);
    let tree = fixture.tree();
    for role in [Role::SLIDER, Role::SPIN_BUTTON] {
        let part = tree.with_role(role).into_iter().find(|key| tree.name_of(*key) == Some("Size"));
        let description = part.and_then(|key| tree.description_of(key));
        assert_eq!(description, Some("The brush size"), "the {role:?} of an inline slider field");
    }
}

/// A disabled slider field's reason is carried by the part read first, which stays the one Tab stop of the field: the
/// slider on the inline line, the number field when stacked.
#[trial]
fn a_disabled_slider_fields_reason_is_on_the_part_read_first() {
    for (layout, first) in [(SliderFieldLayout::Inline, size(Role::SLIDER)), (SliderFieldLayout::Stacked, size(Role::SPIN_BUTTON))] {
        let order = vec![other("Before"), first, other("After")];
        let (forward, _) = tabs(&mut row(layout, Direction::Ltr, false), order.len());
        assert_eq!(forward, order, "Tab order of a disabled {layout:?} slider field");
    }
}

/// A keyed slider field gives its key to its slider, the node that holds the value, and the slider's track composes
/// from it; the number field takes the key's `field` part.
#[trial]
fn a_slider_fields_key_names_its_slider_and_its_parts_compose_from_it() {
    for layout in [SliderFieldLayout::Inline, SliderFieldLayout::Stacked] {
        let mut fixture = Fixture::new(move |ui| {
            let mut size = 20.0;
            SliderField::new("Size", Bind::bound(&mut size), 0.0..=100.0).layout(layout).automation_key("fx.size").show(ui);
        });
        fixture.settle();
        let one = |fixture: &Fixture, key: &str| {
            let keyed = fixture.tree().find_key(key);
            let [node] = keyed.as_slice() else { panic!("{key} names one node in a {layout:?} slider field, not {}", keyed.len()) };
            *node
        };
        let slider = one(&fixture, "fx.size");
        assert_eq!(fixture.tree().role_of(slider), Some(Role::SLIDER), "the key names the slider of a {layout:?} field");
        assert!(fixture.tree().numeric_of(slider).is_some_and(|numeric| numeric.value.is_some()), "the keyed node has the value");
        let track = fixture.target(one(&fixture, "fx.size.track")).expect("the track is on screen");
        let whole = fixture.target(slider).expect("the slider is on screen");
        assert!(whole.rect.expand(1.0).contains_rect(track.rect), "the track is the keyed slider's");
        let field = one(&fixture, "fx.size.field");
        assert_eq!(fixture.tree().role_of(field), Some(Role::SPIN_BUTTON), "the number field is the key's field part");
    }
}

/// The bounds of the node named `name` in `role`.
fn bounds_named(fixture: &Fixture, name: &str, role: Role) -> egui::Rect {
    let tree = fixture.tree();
    let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(name) && tree.role_of(*key) == Some(role));
    key.and_then(|key| tree.bounds_of(key)).unwrap_or_else(|| panic!("no {role:?} named {name}"))
}

/// A field's lead control stands before its label, and the labels of its group keep one column whether or not their
/// field has a lead; a group with no lead reserves no slot, so its label starts where the lead does: an inspector's
/// keyframe toggle column, in both directions.
#[trial]
fn a_fields_lead_stands_before_its_label_and_the_groups_labels_line_up() {
    use craft_behavior::IconId;
    use craft_ui::buttons::IconButton;
    use craft_ui::contract::LabelScheme;
    use craft_ui::form::FieldGroup;
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut fixture = Fixture::new(move |ui| {
            let (mut scale, mut tracking, mut opacity) = (Some(1.0), Some(2.0), Some(3.0));
            FieldGroup::new("Transform").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                Field::new("Scale")
                    .leading(|ui, _| {
                        IconButton::new(IconId::new("list")).label("Animate").show(ui);
                    })
                    .show(ui, |ui, _| NumberField::new("Scale", Bind::bound(&mut scale)).show(ui));
                Field::new("Tracking").show(ui, |ui, _| NumberField::new("Tracking", Bind::bound(&mut tracking)).show(ui));
            });
            FieldGroup::new("Layout").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                Field::new("Opacity").show(ui, |ui, _| NumberField::new("Opacity", Bind::bound(&mut opacity)).show(ui));
            });
        });
        fixture.direction(direction).settle();
        let lead = bounds_named(&fixture, "Animate", Role::BUTTON);
        let label = |name: &str| bounds_named(&fixture, name, Role::LABEL);
        let (scale, tracking, opacity) = (label("Scale"), label("Tracking"), label("Opacity"));
        let rtl = matches!(direction, Direction::Rtl);
        // Positions along the reading direction: the start edge and the end edge of a rect.
        let start = |rect: egui::Rect| if rtl { -rect.max.x } else { rect.min.x };
        let end = |rect: egui::Rect| if rtl { -rect.min.x } else { rect.max.x };
        assert!(end(lead) <= start(scale), "the lead stands before its label under {direction:?}: {lead:?} {scale:?}");
        assert!((start(scale) - start(tracking)).abs() < 0.5, "the labels start at one edge under {direction:?}: {scale:?} {tracking:?}");
        assert!(
            (start(opacity) - start(lead)).abs() < 0.5 && start(opacity) < start(tracking),
            "a group with no lead keeps its labels at the row's start under {direction:?}: {opacity:?} {lead:?} {tracking:?}"
        );
    }
}

/// A slider field whose edit target changes drops the value typed into its number field, even when the new target has
/// the same value, and keeps the focus: a later Enter commits nothing, and the next value typed goes to the new target.
#[trial]
fn changing_a_slider_fields_edit_target_clears_the_old_draft_with_equal_values() {
    use std::cell::Cell;

    for layout in [SliderFieldLayout::Inline, SliderFieldLayout::Stacked] {
        let target = Rc::new(Cell::new(0));
        let values = Rc::new([Cell::new(20.0), Cell::new(20.0)]);
        let (shown_target, shown_values) = (target.clone(), values.clone());
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let model = &shown_values[current];
            let mut value = model.get();
            fn field(value: &mut f64, layout: SliderFieldLayout, current: usize) -> SliderField<'_> {
                SliderField::new("Size", Bind::bound(value), 0.0..=100.0).layout(layout).edit_target(current)
            }
            if matches!(layout, SliderFieldLayout::Inline) {
                Field::new("Size").show(ui, |ui, _| field(&mut value, layout, current).show(ui));
            } else {
                field(&mut value, layout, current).show(ui);
            }
            model.set(value);
        });
        fixture.settle();
        let caption = label(&fixture);
        fixture.click(&caption).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("10+").settle();
        assert!(fixture.texts().iter().any(|text| text.text == "10+"), "the {layout:?} field shows the typed value");

        target.set(1);
        fixture.settle();
        assert_eq!(focused(&fixture), size(Role::SPIN_BUTTON), "the {layout:?} number field keeps the focus");
        assert!(!fixture.texts().iter().any(|text| text.text == "10+"), "the {layout:?} field drops the typed value");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((values[0].get(), values[1].get()), (20.0, 20.0), "Enter after the change commits nothing ({layout:?})");

        fixture.key(Key::A, Modifiers::COMMAND).type_text("5+8").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((values[0].get(), values[1].get()), (20.0, 13.0), "the next value goes to the new target ({layout:?})");
    }
}
