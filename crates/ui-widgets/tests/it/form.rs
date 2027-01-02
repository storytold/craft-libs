//! `SliderField`: Tab visits its slider and its number field in the order a reader meets them on the row. `Field`: a
//! readout fits its text by default and can match an editable row's pitch.

use std::{cell::Cell, rc::Rc};

use craft_ui::contract::{Bind, Props as _, Role, Show as _, ShowContainer as _, TooltipSpec};
use craft_ui::display::Text;
use craft_ui::form::{AfterSlider, Field, ReadoutHeight, SliderField, SliderFieldLayout};
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::{Direction, RootEnv, UnitKind};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, trial};
use craft_ui::text::{NumberField, TextField};
use egui::{Key, Modifiers};
use std::cell::RefCell;

fn readout_fields(root: RootEnv) -> (egui::Rect, egui::Rect) {
    let rows: Rc<RefCell<Vec<egui::Rect>>> = Rc::default();
    let seen = rows.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut rows = seen.borrow_mut();
        rows.clear();
        let mut name = String::from("Main Edit");
        rows.push(Field::new("Name").show(ui, |ui, _| TextField::new("Name", Bind::bound(&mut name)).show(ui)).output.rect);
        rows.push(Field::new("Profile").value("Main").show(ui, |ui, _| Text::new("Main").show(ui)).output.rect);
    });
    fixture.root(root).settle();
    let rows = rows.borrow();
    (rows[0], rows[1])
}

/// Read-only panels keep the height of their text so successive readouts leave room for content below them.
#[trial]
fn a_readout_field_uses_its_text_height_by_default() {
    let (editable, readout) = readout_fields(RootEnv::default());
    assert!(
        readout.height() > 0.0 && readout.height() < editable.height(),
        "the default readout should fit its text below the editable field's height: {readout:?}, {editable:?}"
    );
}

/// A form that mixes readouts and editable fields can keep one row pitch.
#[trial]
fn a_readout_field_is_as_tall_as_an_editable_one() {
    let mut root = RootEnv::default();
    root.values.set(ReadoutHeight::Control);
    let (editable, readout) = readout_fields(root);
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

/// A dialog can hand the released slider to its number field without changing the default behavior in panels.
#[trial]
fn slider_pointer_focus_can_hand_off_to_the_number_field() {
    for handoff in [false, true] {
        let mut value = 20.0;
        let mut fixture = Fixture::new(move |ui| {
            let slider = SliderField::new("Size", Bind::bound(&mut value), 0.0..=100.0);
            let slider = if handoff { slider.after_slider(AfterSlider::FocusNumber) } else { slider };
            slider.step(1.0).show(ui);
        });
        fixture.settle();
        let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider track");
        fixture.click(&slider).settle();
        let role = if handoff { Role::SPIN_BUTTON } else { Role::SLIDER };
        assert_eq!(focused(&fixture), size(role));
        if handoff {
            fixture.frame(vec![egui::Event::Text("25".into())]).key(Key::Enter, Modifiers::NONE).settle();
            let tree = fixture.tree();
            let field = tree.with_role(Role::SPIN_BUTTON)[0];
            assert_eq!(tree.value_of(field), Some("25"));
        }
    }
}

#[trial]
fn tab_after_a_slider_release_cancels_the_handoff() {
    let mut value = 20.0;
    let mut other_value = Some(5.0);
    let mut fixture = Fixture::new(move |ui| {
        SliderField::new("Size", Bind::bound(&mut value), 0.0..=100.0).after_slider(AfterSlider::FocusNumber).show(ui);
        NumberField::new("Other", Bind::bound(&mut other_value)).show(ui);
    });
    fixture.settle();
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider track");
    fixture.press(&slider).release(&slider);
    assert_eq!(focused(&fixture), size(Role::SLIDER), "the slider holds focus on release");

    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(focused(&fixture), other("Other"), "the later Tab move wins");
}

#[trial]
fn a_pointer_press_after_slider_release_cancels_the_handoff() {
    use craft_ui::testing::pointer;
    let mut value = 20.0;
    let mut next = 5.0;
    let mut fixture = Fixture::new(move |ui| {
        SliderField::new("Size", Bind::bound(&mut value), 0.0..=100.0).after_slider(AfterSlider::FocusNumber).show(ui);
        SliderField::new("Other", Bind::bound(&mut next), 0.0..=100.0).show(ui);
    });
    fixture.settle();
    let sliders = fixture.by_role(Role::SLIDER);
    let (slider, next) = (&sliders[0], &sliders[1]);
    fixture.press(slider).release(slider);
    assert_eq!(focused(&fixture), size(Role::SLIDER), "the slider holds focus on release");

    fixture.frame(vec![pointer::moved(next.center()), pointer::press(next.center())]);
    fixture.release(next).settle();
    assert_eq!(focused(&fixture), (Some(Role::SLIDER), Some("Other".to_owned())), "the newer press wins");
}

#[trial]
fn an_inert_slider_discards_its_pending_number_field_focus() {
    let read_only = Rc::new(Cell::new(false));
    let shown = read_only.clone();
    let mut value = 20.0;
    let mut fixture = Fixture::new(move |ui| {
        SliderField::new("Size", Bind::bound(&mut value), 0.0..=100.0)
            .layout(SliderFieldLayout::Inline)
            .after_slider(AfterSlider::FocusNumber)
            .read_only(shown.get())
            .show(ui);
    });
    fixture.settle();
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider track");
    // The release asks for the handoff; the row turns read-only before the pass that would honour it, and the slider
    // keeps its focus.
    fixture.press(&slider).release(&slider);
    read_only.set(true);
    fixture.settle();
    read_only.set(false);
    fixture.settle();
    assert_eq!(focused(&fixture), size(Role::SLIDER), "the request made before the row went read-only is dropped");
}

/// A slider field that hands focus on and one that does not treat a read-only flip alike: the typed text survives it.
#[trial]
fn toggling_read_only_keeps_a_handoff_fields_typed_text() {
    for handoff in [false, true] {
        let read_only = Rc::new(Cell::new(false));
        let shown = read_only.clone();
        let mut value = 20.0;
        let mut fixture = Fixture::new(move |ui| {
            let field = SliderField::new("Size", Bind::bound(&mut value), 0.0..=100.0).layout(SliderFieldLayout::Stacked);
            let field = if handoff { field.after_slider(AfterSlider::FocusNumber) } else { field };
            field.read_only(shown.get()).show(ui);
        });
        fixture.settle();
        let caption = label(&fixture);
        fixture.click(&caption).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("10+").settle();
        read_only.set(true);
        fixture.settle();
        read_only.set(false);
        fixture.settle();
        assert!(fixture.texts().iter().any(|text| text.text == "10+"), "the field keeps its typed text (handoff {handoff})");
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

/// An inline slider field with no label of its own, in a `Field` that shows the row's label, gives that label to both
/// its parts: each is read on its own, so an unnamed slider or number field would be read as nothing.
#[trial]
fn an_unlabelled_inline_slider_field_names_its_parts_by_the_enclosing_field() {
    let mut fixture = Fixture::new(|ui| {
        let mut offset = 0.25;
        Field::new("Offset U").show(ui, |ui, _| SliderField::new("", Bind::bound(&mut offset), 0.0..=1.0).layout(SliderFieldLayout::Inline).show(ui));
    });
    fixture.settle();
    let tree = fixture.tree();
    for role in [Role::SLIDER, Role::SPIN_BUTTON] {
        let names: Vec<Option<&str>> = tree.with_role(role).into_iter().map(|key| tree.name_of(key)).collect();
        assert!(
            !names.is_empty() && names.iter().all(|name| name.is_some_and(|name| name.starts_with("Offset U"))),
            "the {role:?} of an inline slider field inside the \"Offset U\" field is named {names:?}"
        );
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

    for (layout, handoff) in
        [false, true].into_iter().flat_map(|handoff| [SliderFieldLayout::Inline, SliderFieldLayout::Stacked].map(|layout| (layout, handoff)))
    {
        let target = Rc::new(Cell::new(0));
        let values = Rc::new([Cell::new(20.0), Cell::new(20.0)]);
        let (shown_target, shown_values) = (target.clone(), values.clone());
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let model = &shown_values[current];
            let mut value = model.get();
            fn field(value: &mut f64, layout: SliderFieldLayout, current: usize, handoff: bool) -> SliderField<'_> {
                let field = SliderField::new("Size", Bind::bound(value), 0.0..=100.0).layout(layout).edit_target(current);
                if handoff { field.after_slider(AfterSlider::FocusNumber) } else { field }
            }
            if matches!(layout, SliderFieldLayout::Inline) {
                Field::new("Size").show(ui, |ui, _| field(&mut value, layout, current, handoff).show(ui));
            } else {
                field(&mut value, layout, current, handoff).show(ui);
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

/// A host refresh that replaces the field's bound value ends a slider field's typed Undo history, with or without the
/// handoff: Undo does not bring the typed text back over the host's value.
#[trial]
fn a_host_value_refresh_ends_a_slider_fields_undo_history() {
    for handoff in [false, true] {
        let model = Rc::new(Cell::new(20.0));
        let shown = model.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut value = shown.get();
            let field = SliderField::new("Size", Bind::bound(&mut value), 0.0..=100.0).layout(SliderFieldLayout::Stacked).edit_target(1);
            let field = if handoff { field.after_slider(AfterSlider::FocusNumber) } else { field };
            field.show(ui);
            shown.set(value);
        });
        fixture.settle();
        let caption = label(&fixture);
        fixture.click(&caption).key(Key::A, Modifiers::COMMAND).type_text("9+9").settle();
        // Advance the manual clock so the editor seals this typing group in its history.
        fixture.advance(2.0).settle();
        fixture.type_text("+1").advance(2.0).settle();
        assert!(fixture.texts().iter().any(|text| text.text == "9+9+1"), "the typed text shows (handoff {handoff})");
        // The host replaces the bound value while the draft and its history exist.
        model.set(30.0);
        fixture.settle();
        assert!(fixture.texts().iter().any(|text| text.text == "30"), "the field shows the host's value (handoff {handoff})");
        fixture.key(Key::Z, Modifiers::COMMAND).settle();
        assert!(!fixture.texts().iter().any(|text| text.text.starts_with("9+9")), "Undo does not bring the typing back (handoff {handoff})");
        assert_eq!(model.get(), 30.0, "the host's value stands (handoff {handoff})");
    }
}

/// Flipping the handoff option between passes (a host that picks it from its context) keeps the number field's draft and
/// Undo history: the edit target is keyed the same way in both modes.
#[trial]
fn flipping_the_handoff_option_keeps_a_slider_fields_draft_and_history() {
    // `released` first presses and releases the slider with the handoff on, which moves the field's revision past 0, so
    // the flip runs against an edit target that has already been through a handoff.
    for released in [false, true] {
        for (from, to) in [(false, true), (true, false)] {
            let handoff = Rc::new(Cell::new(released || from));
            let shown = handoff.clone();
            let mut value = 20.0;
            let mut fixture = Fixture::new(move |ui| {
                let after = if shown.get() { AfterSlider::FocusNumber } else { AfterSlider::Stay };
                SliderField::new("Size", Bind::bound(&mut value), 0.0..=100.0)
                    .layout(SliderFieldLayout::Stacked)
                    .edit_target(1)
                    .after_slider(after)
                    .show(ui);
            });
            fixture.settle();
            if released {
                let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider track");
                fixture.click(&slider).settle();
                assert_eq!(focused(&fixture), size(Role::SPIN_BUTTON), "the release handed focus to the number field");
                handoff.set(from);
                fixture.settle();
            }
            let caption = label(&fixture);
            fixture.click(&caption).key(Key::A, Modifiers::COMMAND).type_text("9+9").settle();
            fixture.advance(2.0).settle();
            fixture.type_text("+1").advance(2.0).settle();
            let case = format!("released {released}, {from} to {to}");
            assert!(fixture.texts().iter().any(|text| text.text == "9+9+1"), "the typed text shows ({case})");
            handoff.set(to);
            fixture.settle();
            assert!(fixture.texts().iter().any(|text| text.text == "9+9+1"), "the flip keeps the draft ({case})");
            fixture.key(Key::Z, Modifiers::COMMAND).settle();
            assert!(fixture.texts().iter().any(|text| text.text == "9+9"), "Undo still steps back through the history ({case})");
        }
    }
}

/// Whether some text on screen parses to `number`, however the field formats it.
fn shows_number(fixture: &Fixture, number: f64) -> bool {
    fixture.texts().iter().any(|text| text.text.parse::<f64>().is_ok_and(|shown| shown == number))
}

/// A spin button by its name.
fn spin(fixture: &Fixture, name: &str) -> Target {
    let tree = fixture.tree();
    let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(name) && tree.role_of(*key) == Some(Role::SPIN_BUTTON));
    key.and_then(|key| fixture.target(key)).unwrap_or_else(|| panic!("no number field named {name}"))
}

/// The slider handoff starts a fresh text session in the slider's number field: Undo there cannot step back through
/// text typed before the release. The value typed is the one the click on the track's centre produces, so the bound value
/// is the same before and after the release and a host resync cannot be what ends the history.
#[trial]
fn a_slider_handoff_starts_a_fresh_text_history_in_its_number_field() {
    let model = Rc::new(Cell::new(20.0));
    let shown = model.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut value = shown.get();
        SliderField::new("Size", Bind::bound(&mut value), 0.0..=100.0)
            .layout(SliderFieldLayout::Stacked)
            .edit_target(1)
            .after_slider(AfterSlider::FocusNumber)
            .show(ui);
        shown.set(value);
    });
    fixture.settle();
    let caption = label(&fixture);
    fixture.click(&caption).key(Key::A, Modifiers::COMMAND).type_text("25+25").settle();
    fixture.advance(2.0).settle();
    fixture.type_text("+0").advance(2.0).settle();
    assert!(fixture.texts().iter().any(|text| text.text == "25+25+0"), "the typed text shows");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let committed = model.get();
    let typed_sum = 25.0 + 25.0 + 0.0;
    assert_eq!(committed, typed_sum, "Tab committed the typed sum, so the model is no longer its starting value");
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider track");
    fixture.click(&slider).settle();
    assert_eq!(focused(&fixture), size(Role::SPIN_BUTTON), "the release handed focus to the number field");
    assert_eq!(model.get(), committed, "the release left the bound value as committed, so no resync ends the history");
    assert!(fixture.texts().iter().any(|text| text.text.parse::<f64>().is_ok_and(|shown| shown == committed)), "the field shows the committed value");
    fixture.key(Key::Z, Modifiers::COMMAND).settle();
    let texts = fixture.texts();
    assert!(!texts.iter().any(|text| text.text == "25+25" || text.text == "25+25+0"), "Undo does not step back through the old typing");
    assert_eq!(model.get(), committed, "Undo changed nothing");
}

/// A slider handoff leaves an unrelated number field's Undo history alone. Pressing the slider blurs the other field,
/// which commits its draft (14) before the handoff; a blur keeps the editor's history, so refocused after the handoff the
/// field still steps back to the text it was typed with. A handoff that re-keyed or reset every number field would drop it.
#[trial]
fn a_slider_handoff_keeps_an_unrelated_fields_history() {
    let other = Rc::new(Cell::new(Some(5.0)));
    let shown = other.clone();
    let mut value = 20.0;
    let mut fixture = Fixture::new(move |ui| {
        SliderField::new("Size", Bind::bound(&mut value), 0.0..=100.0)
            .layout(SliderFieldLayout::Stacked)
            .edit_target(1)
            .after_slider(AfterSlider::FocusNumber)
            .show(ui);
        let mut field = shown.get();
        NumberField::new("Other", Bind::bound(&mut field)).show(ui);
        shown.set(field);
    });
    fixture.settle();
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider track");
    fixture.click(&spin(&fixture, "Other")).key(Key::A, Modifiers::COMMAND).type_text("7+").settle();
    fixture.advance(2.0).settle();
    fixture.type_text("7").advance(2.0).settle();
    assert!(fixture.texts().iter().any(|text| text.text == "7+7"), "the other field's draft shows");
    fixture.press(&slider).release(&slider);
    assert_eq!(other.get(), Some(14.0), "the press committed the other field's draft before the handoff");
    fixture.settle();
    assert_eq!(focused(&fixture), size(Role::SPIN_BUTTON), "the release handed focus to the slider's number field");
    assert_eq!(other.get(), Some(14.0), "the handoff pass left the other field's value alone");
    assert!(shows_number(&fixture, 14.0), "the other field still shows its committed 14 after the handoff pass");

    // Back in the other field, Undo steps back through the typing from before the handoff.
    fixture.click(&spin(&fixture, "Other")).settle();
    assert!(shows_number(&fixture, 14.0), "the field shows its committed value");
    fixture.key(Key::Z, Modifiers::COMMAND).settle();
    let texts = fixture.texts();
    assert!(!shows_number(&fixture, 14.0), "Undo leaves the committed text for the typing before the handoff");
    assert!(texts.iter().any(|text| ["7+7", "7+"].contains(&text.text.as_str())), "and shows a state from that typing");

    // A new draft in the same field still shows and has its own Undo step.
    fixture.key(Key::A, Modifiers::COMMAND).type_text("3+3").settle();
    assert!(fixture.texts().iter().any(|text| text.text == "3+3"), "a new draft shows in the field");
    fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert!(!fixture.texts().iter().any(|text| text.text == "3+3"), "Undo steps back from the new draft");
}

/// A release whose handoff is still pending when the option goes off is spent: turning the option back on while the
/// slider is still focused does not move focus without a new release. Consuming it also leaves the number field's draft,
/// its Undo history from before the release and the bound value as they were (no new edit target), in both layouts.
#[trial]
fn a_pending_handoff_does_not_survive_the_option_going_off() {
    for layout in [SliderFieldLayout::Inline, SliderFieldLayout::Stacked] {
        let handoff = Rc::new(Cell::new(true));
        let shown = handoff.clone();
        // Held at 50 so the sum typed below and the click on the track's centre both leave the value alone: nothing but
        // the consume can end the number field's history.
        let model = Rc::new(Cell::new(50.0));
        let shown_model = model.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut value = shown_model.get();
            let after = if shown.get() { AfterSlider::FocusNumber } else { AfterSlider::Stay };
            fn field(value: &mut f64, layout: SliderFieldLayout, after: AfterSlider) -> SliderField<'_> {
                SliderField::new("Size", Bind::bound(value), 0.0..=100.0).layout(layout).edit_target(1).after_slider(after)
            }
            if matches!(layout, SliderFieldLayout::Inline) {
                Field::new("Size").show(ui, |ui, _| field(&mut value, layout, after).show(ui));
            } else {
                field(&mut value, layout, after).show(ui);
            }
            shown_model.set(value);
        });
        fixture.settle();
        let start = model.get();
        // Undoable history in the number field before the release.
        let caption = label(&fixture);
        fixture.click(&caption).key(Key::A, Modifiers::COMMAND).type_text("25+25").settle();
        fixture.advance(2.0).settle();
        fixture.type_text("+0").advance(2.0).settle();
        assert!(fixture.texts().iter().any(|text| text.text == "25+25+0"), "the typed text shows ({layout:?})");

        let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider track");
        // The release only queues the handoff: the slider still holds focus until the next painted frame takes it.
        fixture.press(&slider).release(&slider);
        assert_eq!(focused(&fixture), size(Role::SLIDER), "the slider holds focus on release ({layout:?})");
        handoff.set(false);
        fixture.settle();
        assert_eq!(focused(&fixture), size(Role::SLIDER), "Stay leaves focus on the slider ({layout:?})");
        handoff.set(true);
        fixture.settle();
        assert_eq!(focused(&fixture), size(Role::SLIDER), "the stale release does not move focus ({layout:?})");

        assert_eq!(model.get(), start, "the click on the slider and the flips left the bound value alone ({layout:?})");

        // The consume left the number field's history: refocused, Undo steps back through the earlier typing.
        let caption = label(&fixture);
        fixture.click(&caption).settle();
        fixture.key(Key::Z, Modifiers::COMMAND).settle();
        let texts = fixture.texts();
        assert!(!shows_number(&fixture, 50.0), "Undo leaves the committed text ({layout:?})");
        assert!(
            texts.iter().any(|text| text.text == "25+25+0" || text.text == "25+25"),
            "and steps back through the typing from before the release ({layout:?})"
        );

        // A draft opened after the consume survives the option flipping, and so does its Undo step.
        fixture.key(Key::A, Modifiers::COMMAND).type_text("8+8").settle();
        handoff.set(false);
        fixture.settle();
        handoff.set(true);
        fixture.settle();
        assert!(fixture.texts().iter().any(|text| text.text == "8+8"), "the flips keep the draft ({layout:?})");
        assert_eq!(model.get(), start, "the open draft is not committed by the flips ({layout:?})");
        fixture.key(Key::Z, Modifiers::COMMAND).settle();
        assert!(!fixture.texts().iter().any(|text| text.text == "8+8"), "Undo still steps back through the history ({layout:?})");

        // A new release still hands off.
        let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider track");
        fixture.click(&slider).settle();
        assert_eq!(focused(&fixture), size(Role::SPIN_BUTTON), "a new release hands off ({layout:?})");
    }
}

/// A slider field over two targets, shown stacked, whose drags a trial holds open; the target is the index into the
/// values, and the slider's edit events are kept.
struct TargetDrag {
    fixture: Fixture,
    target: std::rc::Rc<std::cell::Cell<usize>>,
    values: std::rc::Rc<[std::cell::Cell<f64>; 2]>,
    events: std::rc::Rc<std::cell::RefCell<Vec<craft_behavior::EditEvent<f64>>>>,
}

impl TargetDrag {
    fn new() -> Self {
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        let target = Rc::new(Cell::new(0));
        let values = Rc::new([Cell::new(20.0), Cell::new(20.0)]);
        let events = Rc::new(RefCell::new(Vec::new()));
        let (shown_target, shown_values, shown_events) = (target.clone(), values.clone(), events.clone());
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let model = &shown_values[current];
            let mut value = model.get();
            let output =
                SliderField::new("Size", Bind::bound(&mut value), 0.0..=100.0).layout(SliderFieldLayout::Stacked).edit_target(current).show(ui);
            model.set(value);
            shown_events.borrow_mut().extend(output.edit.events);
        });
        fixture.motion(craft_behavior::MotionMode::Off).settle();
        TargetDrag { fixture, target, values, events }
    }

    /// The left quarter of the slider's track.
    fn start(&self) -> egui::Pos2 {
        let tree = self.fixture.tree();
        let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some("Size") && tree.role_of(*key) == Some(Role::SLIDER));
        let slider = key.and_then(|key| self.fixture.target(key)).unwrap_or_else(|| panic!("no slider in the slider field"));
        egui::Pos2::new(slider.rect.left() + slider.rect.width() / 4.0, slider.rect.center().y)
    }
}

/// A slider field whose edit target changes during a drag on its slider cancels the drag with `HostChanged`, even when
/// the new target holds the value the drag reached: the rest of the press changes neither target.
#[trial]
fn changing_a_slider_fields_edit_target_cancels_a_slider_drag_with_equal_values() {
    use craft_behavior::{CancelReason, EditEvent};

    let mut rig = TargetDrag::new();
    let from = rig.start();
    rig.fixture.drag_hold_at(from, egui::Vec2::new(40.0, 0.0));
    let dragged = rig.values[0].get();
    assert_ne!(dragged, 20.0, "the drag moves the first target");

    rig.values[1].set(dragged);
    rig.target.set(1);
    rig.fixture.frame(vec![craft_ui::testing::pointer::moved(from + egui::Vec2::new(80.0, 0.0))]);
    rig.fixture.release_at(from + egui::Vec2::new(80.0, 0.0));
    assert_eq!((rig.values[0].get(), rig.values[1].get()), (dragged, dragged), "the rest of the press changes nothing");
    let events = rig.events.borrow();
    assert!(
        events.iter().any(|event| matches!(event, EditEvent::Cancel { reason: CancelReason::HostChanged, .. })),
        "the drag ends with HostChanged: {events:?}"
    );
    assert!(!events.iter().any(|event| matches!(event, EditEvent::Commit { .. })), "nothing commits: {events:?}");
}

/// A wheel run over the slider is for the edit target it began on. When the target changes, the slider shows the new
/// target's value in that pass, the notches left in the wheel gesture change nothing, and the next gesture steps the new
/// target.
#[trial]
fn a_wheel_run_on_a_slider_fields_slider_ends_when_the_edit_target_changes() {
    use craft_behavior::GESTURE_GAP;
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::testing::pointer::{moved, wheel_lines};

    // The second target's value, as the slider shows it, and one step above it.
    for (second, second_shown, stepped) in [(60.0, "60.0", 61.0), (20.0, "20.0", 21.0)] {
        let (target, values) = (Rc::new(Cell::new(0_usize)), Rc::new(Cell::new([20.0_f64, second])));
        let (shown_target, shown_values) = (target.clone(), values.clone());
        let mut fixture = Fixture::new(move |ui| {
            let (current, mut values) = (shown_target.get(), shown_values.get());
            with_env(
                ui,
                |set| set.wheel = Some(WheelScope::Free),
                |ui| {
                    let field = SliderField::new("Size", Bind::given(values[current]), 0.0..=100.0).layout(SliderFieldLayout::Stacked);
                    if let Some(value) = field.edit_target(current).show(ui).edit.events.committed() {
                        values[current] = *value;
                    }
                },
            );
            shown_values.set(values);
        });
        fixture.motion(craft_behavior::MotionMode::Off).settle();
        let slider = |fixture: &Fixture| fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider");
        let shown = |fixture: &Fixture| fixture.tree().value_of(slider(fixture).node).map(str::to_owned);
        let at = slider(&fixture).rect.center();
        assert_eq!(shown(&fixture).as_deref(), Some("20.0"));
        fixture.frame(vec![moved(at)]);
        fixture.frame(vec![wheel_lines(1.0)]);
        assert_eq!(shown(&fixture).as_deref(), Some("21.0"), "the notch previews the next value, second target at {second}");
        target.set(1);
        fixture.frame(vec![]);
        assert_eq!(shown(&fixture).as_deref(), Some(second_shown), "the slider shows the new target's value at once");
        fixture.frame(vec![wheel_lines(1.0)]);
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(values.get(), [20.0, second], "the rest of the gesture steps nothing");
        fixture.frame(vec![wheel_lines(1.0)]);
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(values.get(), [20.0, stepped], "the next gesture steps the new target");
    }
}

/// An edit target that changes in the frame of the release leaves both targets as they were: the release does not
/// commit the drag's position to the new target.
#[trial]
fn an_edit_target_changed_at_the_release_does_not_commit_the_drag_to_the_new_target() {
    let mut rig = TargetDrag::new();
    let from = rig.start();
    rig.fixture.drag_hold_at(from, egui::Vec2::new(40.0, 0.0));
    let dragged = rig.values[0].get();
    rig.values[1].set(dragged);
    rig.target.set(1);
    rig.fixture.release_at(from + egui::Vec2::new(80.0, 0.0));
    assert_eq!((rig.values[0].get(), rig.values[1].get()), (dragged, dragged), "the release changes neither target");
}

/// A press on the track that has not yet become a drag when the edit target changes neither drags nor sets the new
/// target, whether it ends as a click or moves on into a drag.
#[trial]
fn an_edit_target_changed_under_a_held_track_press_ends_that_press() {
    for by in [egui::Vec2::ZERO, egui::Vec2::new(80.0, 0.0)] {
        let mut rig = TargetDrag::new();
        let at = rig.start() + egui::Vec2::new(40.0, 0.0);
        rig.fixture.frame(vec![craft_ui::testing::pointer::moved(at)]);
        rig.fixture.frame(vec![craft_ui::testing::pointer::press(at)]);
        rig.target.set(1);
        rig.fixture.frame(Vec::new());
        for step in 1..=4 {
            rig.fixture.frame(vec![craft_ui::testing::pointer::moved(at + by * (step as f32 / 4.0))]);
        }
        rig.fixture.release_at(at + by);
        assert_eq!((rig.values[0].get(), rig.values[1].get()), (20.0, 20.0), "the press changes neither target (by {by:?})");

        // The next press on the new target works as usual.
        rig.fixture.drag_at(at, egui::Vec2::new(40.0, 0.0));
        assert_ne!(rig.values[1].get(), 20.0, "a new press drags the new target (by {by:?})");
    }
}

/// A press that starts in the frame right after the release of a press the target change ended drags the new target.
#[trial]
fn a_press_right_after_a_canceled_one_drags_the_new_target() {
    use craft_ui::testing::pointer::{moved, press, release};

    let mut rig = TargetDrag::new();
    let from = rig.start();
    rig.fixture.drag_hold_at(from, egui::Vec2::new(40.0, 0.0));
    let dragged = rig.values[0].get();
    rig.values[1].set(dragged);
    rig.target.set(1);
    rig.fixture.frame(Vec::new());
    let at = from + egui::Vec2::new(40.0, 0.0);
    rig.fixture.frame(vec![release(at)]);
    rig.fixture.frame(vec![press(at)]);
    for step in 1..=4 {
        rig.fixture.frame(vec![moved(at + egui::Vec2::new(10.0 * step as f32, 0.0))]);
    }
    rig.fixture.release_at(at + egui::Vec2::new(40.0, 0.0));
    assert_eq!(rig.values[0].get(), dragged, "the first target keeps the value of the canceled drag");
    assert!(rig.values[1].get() > dragged, "the new press drags the new target past {dragged}");
}

/// A press whose button goes down in the frame the edit target changes drags the new target.
#[trial]
fn a_press_that_starts_with_the_target_change_drags_the_new_target() {
    use craft_ui::testing::pointer::{moved, press};

    let mut rig = TargetDrag::new();
    let at = rig.start();
    rig.fixture.frame(vec![moved(at)]);
    rig.target.set(1);
    rig.fixture.frame(vec![press(at)]);
    for step in 1..=4 {
        rig.fixture.frame(vec![moved(at + egui::Vec2::new(10.0 * step as f32, 0.0))]);
    }
    rig.fixture.release_at(at + egui::Vec2::new(40.0, 0.0));
    assert_eq!(rig.values[0].get(), 20.0, "the first target stays");
    assert_ne!(rig.values[1].get(), 20.0, "the press drags the new target");
}

/// A drag on a slider field's slider whose edit target stays the same runs to its release and commits once.
#[trial]
fn a_slider_drag_with_an_unchanged_edit_target_continues() {
    use craft_behavior::EditEvent;

    let mut rig = TargetDrag::new();
    let from = rig.start();
    rig.fixture.drag_hold_at(from, egui::Vec2::new(40.0, 0.0));
    let held = rig.values[0].get();
    rig.fixture.frame(vec![craft_ui::testing::pointer::moved(from + egui::Vec2::new(80.0, 0.0))]);
    rig.fixture.release_at(from + egui::Vec2::new(80.0, 0.0));
    assert!(rig.values[0].get() > held, "the drag goes on past {held}");
    assert_eq!(rig.values[1].get(), 20.0, "the other target stays");
    let events = rig.events.borrow();
    assert!(!events.iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "nothing cancels: {events:?}");
    assert_eq!(events.iter().filter(|event| matches!(event, EditEvent::Commit { .. })).count(), 1, "one commit: {events:?}");
}

/// The least width of a stacked slider field counts its caption icon and the gap after it, so the icon takes no room from
/// the caption or the number field.
#[trial]
fn a_stacked_slider_fields_least_width_counts_its_caption_icon() {
    use craft_behavior::{IconId, Proposal};
    let widths = Rc::new(Cell::new((0.0_f32, 0.0_f32)));
    let seen = Rc::clone(&widths);
    let mut fixture = Fixture::new(move |ui| {
        // The caption, not the slider under it, sets the least width.
        let field = || SliderField::new("Opacity of the shadow under the selected objects", Bind::given(40.0), 0.0..=100.0);
        let plain = field().measure_in(ui, Proposal::Min).x;
        let marked = field().caption_icon(IconId::new("settings")).measure_in(ui, Proposal::Min).x;
        seen.set((plain, marked));
    });
    fixture.settle();
    let lead = craft_ui::style::StyleCx::with_root(fixture.ctx(), |cx| cx.control().icon + cx.tokens.space.gap.inline);
    let (plain, marked) = widths.get();
    assert!((marked - plain - lead).abs() < 1.0, "the icon and its gap add {lead}: {plain} without, {marked} with");
}

/// Guards a child row losing its inset: in an inspector group a level-1 field's label starts past its parent's
/// while both controls keep the group's one column, and a level-1 check box row moves its box in past its parent's.
#[trial]
fn a_child_field_steps_in_and_keeps_the_control_column() {
    use craft_ui::choice::Checkbox;
    use craft_ui::contract::{FieldLayout, LabelScheme};
    use craft_ui::form::FieldGroup;
    let mut fixture = Fixture::new(|ui| {
        let (mut parent, mut child, mut on, mut sub) = (Some(1.0), Some(2.0), true, false);
        FieldGroup::new("Culling").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            Field::new("Parent").show(ui, |ui, _| NumberField::new("Parent", Bind::bound(&mut parent)).show(ui));
            Field::new("Child").level(1).show(ui, |ui, _| NumberField::new("Child", Bind::bound(&mut child)).show(ui));
            Field::new("Parent box").layout(FieldLayout::After).show(ui, |ui, _| Checkbox::new(Bind::bound(&mut on)).show(ui));
            Field::new("Child box").layout(FieldLayout::After).level(1).show(ui, |ui, _| Checkbox::new(Bind::bound(&mut sub)).show(ui));
        });
    });
    fixture.room(egui::vec2(400.0, 300.0)).settle();
    let text = |name: &str| fixture.texts().iter().find(|run| run.text == name).map(|run| run.rect).unwrap_or_else(|| panic!("{name}"));
    assert!(text("Child").left() > text("Parent").left() + 0.5, "the child's label steps in");
    let fields: Vec<_> = fixture.by_role(Role::SPIN_BUTTON).into_iter().map(|field| field.rect.left()).collect();
    assert_eq!(fields.len(), 2, "both number fields");
    assert!((fields[0] - fields[1]).abs() < 0.5, "both controls start in one column: {fields:?}");
    let boxes: Vec<_> = fixture.by_role(Role::CHECK_BOX).into_iter().map(|check| check.rect.left()).collect();
    assert_eq!(boxes.len(), 2, "both check boxes");
    assert!(boxes[1] > boxes[0] + 0.5, "the child's check box steps in with its label: {boxes:?}");
}

/// A whole-only slider row that stores offsets at the stored precision (`stored_offsets`) still scrubs its number
/// field's body by whole numbers, on a fine drag too; without `whole_only` the same drag stores fractions.
#[trial]
fn a_whole_only_slider_field_with_stored_offsets_scrubs_its_number_by_whole_numbers() {
    use craft_ui::testing::pointer::moved;

    for whole_only in [true, false] {
        let model = Rc::new(Cell::new(50.0));
        let host = model.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut now = host.get();
            let slider = SliderField::new("Size", Bind::bound(&mut now), 0.0..=100.0).step(1.0).typed_decimals(1).commit_typed(true);
            let slider = slider.stored_offsets(None);
            let slider = if whole_only { slider.whole_only() } else { slider };
            slider.show(ui);
            host.set(now);
        });
        fixture.settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the number field").center();
        fixture.hold(Modifiers::ALT).drag_hold_at(field, egui::Vec2::new(10.0, 0.0)).settle();
        let mut fractional = model.get().fract() != 0.0;
        for shift in [13.0, 17.0, 24.0, 31.0, 43.0, 58.0, 71.0, 97.0] {
            fixture.frame(vec![moved(field + egui::Vec2::new(shift, 0.0))]);
            fractional |= model.get().fract() != 0.0;
        }
        assert!(model.get() > 50.0, "the drag moved the value: {}", model.get());
        assert_eq!(fractional, !whole_only, "only a row that is not whole-only stores a fraction from a fine drag");
        fixture.release_at(field + egui::Vec2::new(97.0, 0.0)).settle();
    }

    // A scrub to a fractional range end still holds that end: the range wins over the rounding.
    let model = Rc::new(Cell::new(98.0));
    let host = model.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = host.get();
        let slider = SliderField::new("Size", Bind::bound(&mut now), 0.0..=100.4).step(1.0).typed_decimals(1).commit_typed(true);
        slider.stored_offsets(None).whole_only().show(ui);
        host.set(now);
    });
    fixture.settle();
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the number field").center();
    fixture.drag_at(field, egui::Vec2::new(400.0, 0.0)).settle();
    assert_eq!(model.get(), 100.4, "a scrub past the fractional end holds the end");
}

/// A stacked slider field keeps room for the unit beside its number field as the unit is shown, in the installed
/// language: a translation longer than the English word still stands after the field, on the field's line.
#[trial]
fn a_unit_beside_a_slider_field_has_the_room_of_its_translation() {
    use craft_ui::runtime::env::{Word, WordRows, WordsOverride, with_env};

    const UNIT: Word = Word::plain("%");
    const TRANSLATED: &str = "hundredths of the whole";
    let mut value = 20.0;
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |scope| scope.words = Some(WordsOverride::Overlay(WordRows::new().row(UNIT, TRANSLATED))),
            |ui| {
                Row::new().show(ui, |ui, _| {
                    SliderField::new("Size", Bind::bound(&mut value), 0.0..=100.0).layout(SliderFieldLayout::Stacked).unit_beside(UNIT).show(ui);
                    Text::new("after").show(ui);
                });
            },
        );
    });
    fixture.settle();
    let field = spin(&fixture, "Size");
    let texts = fixture.texts();
    let unit = texts.iter().find(|run| run.text == TRANSLATED).expect("the unit is written");
    assert!(!unit.elided, "the unit is written whole where the line has room for it");
    let after = texts.iter().find(|run| run.text == "after").expect("the text after the slider field");
    assert!(unit.rect.min.x >= field.rect.max.x, "the unit stands after the field: {:?} after {:?}", unit.rect, field.rect);
    assert!(unit.rect.center().y > field.rect.min.y && unit.rect.center().y < field.rect.max.y, "the unit is on the field's line");
    assert!(unit.rect.max.x <= after.rect.min.x, "the unit ends inside the slider field: {:?} before {:?}", unit.rect, after.rect);
}

/// A unit longer than the room of its column stays on the field's line: it is cut there, and ends inside the column.
#[trial]
fn a_unit_beside_a_slider_field_too_long_for_its_column_is_cut_on_one_line() {
    const UNIT: &str = "hundredths of the whole amount that the slider stands for in this document";
    const COLUMN: f32 = 240.0;
    let edges: Rc<Cell<f32>> = Rc::default();
    let seen = edges.clone();
    let mut value = 20.0;
    let mut fixture = Fixture::new(move |ui| {
        ui.set_max_width(COLUMN);
        seen.set(ui.max_rect().left() + COLUMN);
        SliderField::new("Size", Bind::bound(&mut value), 0.0..=100.0).layout(SliderFieldLayout::Stacked).unit_beside(UNIT).show(ui);
        Text::new("Below").show(ui);
    });
    fixture.settle();
    let field = spin(&fixture, "Size");
    let texts = fixture.texts();
    let unit = texts.iter().find(|run| run.text == UNIT).expect("the unit is written");
    let below = texts.iter().find(|run| run.text == "Below").expect("the text below the slider field");
    assert!(unit.elided, "the unit is cut");
    assert!(unit.rect.height() < below.rect.height() * 1.5, "the unit is on one line: {:?} beside {:?}", unit.rect, below.rect);
    assert!(unit.rect.min.x >= field.rect.max.x, "the unit stands after the field: {:?} after {:?}", unit.rect, field.rect);
    assert!(unit.rect.max.x <= edges.get() + 0.5, "the unit ends inside the column: {:?} before {}", unit.rect, edges.get());
}

/// The unit beside a slider field is still the number field's unit: the field reports it with its value as it does a
/// unit drawn inside it, in the inline look too, and a blank row, which shows no number, writes none.
#[trial]
fn a_unit_beside_a_slider_field_is_reported_with_the_value_and_leaves_with_the_number() {
    use craft_ui::text::FieldLook;

    const UNIT: &str = "per cent";
    let rig = |beside: bool, enabled: bool, look: FieldLook| {
        let mut value = 20.0;
        let mut fixture = Fixture::new(move |ui| {
            let slider = SliderField::new("Size", Bind::bound(&mut value), 0.0..=100.0)
                .layout(SliderFieldLayout::Stacked)
                .unit_kind(UnitKind::Percent)
                .field_look(look)
                .blank_when_disabled()
                .enabled(enabled);
            let slider = if beside { slider.unit_beside(UNIT) } else { slider };
            slider.show(ui);
        });
        fixture.settle();
        fixture
    };
    let (inside, beside, blank) = (rig(false, true, FieldLook::Normal), rig(true, true, FieldLook::Normal), rig(true, false, FieldLook::Normal));
    let read = |fixture: &Fixture| fixture.tree().value_of(spin(fixture, "Size").node).map(str::to_owned);
    assert_eq!(read(&beside), read(&inside), "the field reports its unit wherever the unit is drawn");
    assert!(beside.texts().iter().any(|run| run.text == UNIT), "the unit is written beside a number");
    assert!(!blank.texts().iter().any(|run| run.text == UNIT), "a blank row writes no unit");
    let inline = rig(true, true, FieldLook::Inline);
    assert!(inline.texts().iter().any(|run| run.text == UNIT), "the inline look writes the unit beside the number too");
    assert_eq!(read(&inline), read(&beside), "the field reports the unit beside it in the inline look as in its own");
}

/// A slider field whose only unit is the one written beside it reports that unit with its value, as it does a unit
/// of its own, and without the unit beside it reports the bare number.
#[trial]
fn a_slider_field_with_only_a_unit_beside_it_reports_that_unit_with_the_value() {
    const UNIT: &str = "per cent";
    let rig = |beside: bool| {
        let mut value = 20.0;
        let mut fixture = Fixture::new(move |ui| {
            let slider = SliderField::new("Size", Bind::bound(&mut value), 0.0..=100.0).layout(SliderFieldLayout::Stacked);
            let slider = if beside { slider.unit_beside(UNIT) } else { slider.unit(UNIT) };
            slider.show(ui);
        });
        fixture.settle();
        fixture.tree().value_of(spin(&fixture, "Size").node).map(str::to_owned)
    };
    assert_eq!(rig(true), rig(false), "the unit beside the field is reported as the field's own unit is");
}
