//! `SliderField`: Tab visits its slider and its number field in the order a reader meets them on the row. `Field`: a
//! readout fits its text by default and can match an editable row's pitch.

use std::{cell::Cell, rc::Rc};

use craft_ui::contract::{Bind, Props as _, Role, Show as _, ShowContainer as _, TooltipSpec};
use craft_ui::display::Text;
use craft_ui::form::{AfterSlider, Field, FieldGroup, ReadoutHeight, SliderField, SliderFieldLayout, SliderValueRoom};
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::{Direction, RootEnv};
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

/// Where the label "Stroke opacity", the slider and the value's text of an inline slider field stand in a narrow room
fn narrow_row(look: craft_ui::text::NumberLook) -> (egui::Rect, egui::Rect, egui::Rect, egui::Rect) {
    const NARROW: egui::Vec2 = egui::vec2(210.0, 120.0);
    let mut fixture = Fixture::new(|ui| {
        let mut value = 60.0;
        Field::new("Stroke opacity")
            .show(ui, |ui, _| SliderField::new("", Bind::bound(&mut value), 0.0..=100.0).layout(SliderFieldLayout::Inline).show(ui));
    });
    fixture.root_value(look).room(NARROW).settle();
    let text = |start: &str| fixture.texts().iter().find(|run| run.text.starts_with(start)).map(|run| run.rect).expect("the text is painted");
    let part = |role| fixture.by_role(role).first().expect("the part is shown").rect;
    (text("Stroke"), part(Role::SLIDER), text("60"), part(Role::SPIN_BUTTON))
}

/// In a room where the default look drops the slider under its label, a flush value keeps the row on one line, and its
/// last figure stands nearer the row's end
#[trial]
fn a_flush_value_keeps_its_slider_beside_the_label_in_a_narrow_row() {
    use craft_ui::text::NumberLook;
    let beside = |label: egui::Rect, slider: egui::Rect| slider.y_range().contains(label.center().y);
    let (label, slider, text, field) = narrow_row(NumberLook::Plain);
    assert!(!beside(label, slider), "the room is narrow enough to stack the default row: {label:?} {slider:?}");
    let padded = field.right() - text.right();

    for look in [NumberLook::PlainFlush, NumberLook::PlainStrong] {
        let (label, slider, text, field) = narrow_row(look);
        assert!(beside(label, slider), "{look:?} keeps the slider {slider:?} beside its label {label:?}");
        assert!(slider.width() > 0.0 && slider.right() <= field.left(), "{look:?}: the slider {slider:?} ends before the value {field:?}");
        assert!(field.right() - text.right() < padded, "{look:?}: the value ends at the row's end");
    }
}

/// In a scope that sets the room of its values, a short and a long value leave their sliders one end
#[trial]
fn a_value_room_ends_every_slider_of_a_panel_at_one_place() {
    let ends = |room: Option<SliderValueRoom>| -> Vec<f32> {
        let mut fixture = Fixture::new(|ui| {
            for (label, most) in [("Flow", 9.0), ("Size", 10_000.0)] {
                Field::new(label).show(ui, |ui, _| SliderField::new("", Bind::given(5.0), 0.0..=most).layout(SliderFieldLayout::Inline).show(ui));
            }
        });
        fixture.root_value(craft_ui::text::NumberLook::PlainStrong);
        if let Some(room) = room {
            fixture.root_value(room);
        }
        fixture.room(egui::vec2(300.0, 160.0)).settle();
        fixture.by_role(Role::SLIDER).iter().map(|slider| slider.rect.right()).collect()
    };
    let (own, shared) = (ends(None), ends(Some(SliderValueRoom::points(80.0))));
    assert!((own[0] - own[1]).abs() > 0.5, "each value's own width ends its slider: {own:?}");
    assert!((shared[0] - shared[1]).abs() < 0.5, "the room ends both sliders together: {shared:?}");
}

/// In a field group the sliders beside flush values end at one place, whatever the widths of their own values
#[trial]
fn the_sliders_of_a_group_end_together_beside_flush_values() {
    let mut fixture = Fixture::new(|ui| {
        FieldGroup::new("Size").show(ui, |ui, _| {
            for (label, most) in [("Spacing", 9.0), ("Size", 10_000.0)] {
                Field::new(label).show(ui, |ui, _| SliderField::new("", Bind::given(5.0), 0.0..=most).layout(SliderFieldLayout::Inline).show(ui));
            }
        });
    });
    fixture.root_value(craft_ui::text::NumberLook::PlainStrong).room(egui::vec2(300.0, 160.0)).settle();

    let ends: Vec<f32> = fixture.by_role(Role::SLIDER).iter().map(|slider| slider.rect.right()).collect();
    assert_eq!(ends.len(), 2, "both sliders are shown");
    assert!((ends[0] - ends[1]).abs() < 0.5, "the sliders end together: {ends:?}");
}
