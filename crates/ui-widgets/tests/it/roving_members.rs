//! The value controls a row makes one Tab stop (`ContainerProps::roving`, a channel rack's row) are members of it.

use craft_behavior::{NavShape, Roving};
use craft_ui::buttons::Button;
use craft_ui::choice::Switch;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::layout_components::Row;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use craft_ui::value_drag::AngleDial;
use egui::{Key, Modifiers};
use std::cell::Cell;
use std::rc::Rc;

/// Regression (L-208, journey 6): a switch, an angle dial and a number field kept a Tab stop each inside a row that is
/// one roving stop, so Tab never got past a rack row to the steps. Tab enters the row once and the next Tab leaves it.
#[trial]
fn a_switch_a_dial_and_a_number_field_are_members_of_a_roving_row() {
    let after = Rc::new(Cell::new(None));
    let seen = after.clone();
    let mut fixture = Fixture::new(move |ui| {
        Button::new("Before").show(ui);
        Row::new().roving(Roving::new(NavShape::Flat)).show(ui, |ui, _| {
            Switch::new(Bind::given(true)).label("Audible").show(ui);
            AngleDial::new(Bind::given(0.0)).label("Panning").range(-1.0..=1.0).show(ui);
            NumberField::new("Volume", Bind::given(Some(0.5))).show(ui);
        });
        seen.set(Some(Button::new("After").show(ui).id));
    });
    fixture.settle();
    let before = fixture.by_label("Before").expect("the Before button");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &before).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    let entered = fixture.focused_stop();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    assert!(entered.is_some() && entered.map(|(id, _)| id) != after.get(), "Tab enters the row");
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), after.get(), "the next Tab leaves the row for the button after it");
}

/// Regression (journey 6): Right stopped on a number field in a roving row, which kept Left and Right for its caret
/// outside an edit too. Outside an edit the arrows move along the row; in one (a typed draft) they stay the caret's.
#[trial]
fn right_moves_past_a_number_field_in_a_roving_row_unless_it_is_in_an_edit() {
    let mut fixture = Fixture::new(move |ui| {
        Row::new().roving(Roving::new(NavShape::Flat)).show(ui, |ui, _| {
            Switch::new(Bind::given(true)).label("Audible").show(ui);
            NumberField::new("Insert", Bind::given(Some(3.0))).show(ui);
            Button::new("Last").show(ui);
        });
    });
    fixture.settle();
    let field = fixture.by_label("Insert").expect("the number field");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &field).settle();
    let on_field = fixture.focused_stop();
    fixture.key(Key::ArrowRight, Modifiers::NONE);
    fixture.settle();
    let moved = fixture.focused_stop();
    assert!(on_field.is_some() && moved != on_field, "Right leaves the field for the next member: {on_field:?} then {moved:?}");

    fixture.key(Key::ArrowLeft, Modifiers::NONE);
    fixture.settle();
    assert_eq!(fixture.focused_stop(), on_field, "Left comes back to the field");
    fixture.type_text("4");
    fixture.settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE);
    fixture.settle();
    assert_eq!(fixture.focused_stop(), on_field, "in an edit Right moves the caret and the focus stays");
}

/// Regression (journey 6): a readout number field (a rack's dial readout, scrubbed upward) in a roving row kept a text
/// part's keys though it holds no text, so Right stopped on it and Cmd+Z never reached the app. Right and Left move
/// along the row past it, and Cmd+Z on it runs the app's Undo.
#[trial]
fn right_moves_past_a_readout_in_a_roving_row_and_cmd_z_on_it_runs_the_app_undo() {
    use craft_behavior::Axis;
    use craft_ui::bars::{BarItem, BarItems};
    use craft_ui::runtime::commands::{CommandRef, CommandState, EditCommands};
    use craft_ui::runtime::frame;
    use craft_ui::text::NumberFace;
    let mut fixture = Fixture::new(move |ui| {
        Row::new().roving(Roving::new(NavShape::Flat)).show(ui, |ui, _| {
            Switch::new(Bind::given(true)).label("Audible").show(ui);
            NumberField::new("Swing", Bind::given(Some(3.0))).face(NumberFace::Readout).scrub_axis(Axis::Y).show(ui);
            Button::new("Last").show(ui);
        });
        BarItems::new(vec![BarItem::new(EditCommands::Undo)]).show(ui);
    });
    fixture.command_state(EditCommands::Undo, CommandState::new().enabled(true));
    fixture.settle();
    let field = fixture.by_label("Swing").expect("the readout");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &field).settle();
    let on_field = fixture.focused_stop();
    assert!(on_field.is_some(), "the readout takes the focus");

    let undo = CommandRef::from(EditCommands::Undo).id;
    frame::take_output(fixture.ctx());
    fixture.key(Key::Z, Modifiers::COMMAND).settle();
    let fired: Vec<String> = frame::take_output(fixture.ctx()).fired.into_iter().map(|f| f.command.id).filter(|id| *id == undo).collect();
    assert_eq!(fired, vec![undo.clone()], "Cmd+Z on the readout runs the app's Undo");
    assert_eq!(fixture.focused_stop(), on_field, "Cmd+Z keeps the focus on the readout");

    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let moved = fixture.focused_stop();
    assert!(moved != on_field, "Right leaves the readout for the next member: {on_field:?} then {moved:?}");
    fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert_eq!(fixture.focused_stop(), on_field, "Left comes back to the readout");
}

/// L-245 (journey 6): an Escape nothing took left a button in a roving row holding the keyboard, so Space kept pressing
/// the button and never reached the app's transport. Escape lets the keyboard go (a second Escape where the first went
/// back to the row), and Space then reaches the app reading the keys nothing took.
#[trial]
fn escape_on_a_button_in_a_roving_row_lets_the_keyboard_go_and_space_reaches_the_app() {
    use craft_ui::runtime::keys::leftover_events;
    let (clicks, spaces) = (Rc::new(Cell::new(0_u32)), Rc::new(Cell::new(0_usize)));
    let (clicked, seen) = (clicks.clone(), spaces.clone());
    let mut fixture = Fixture::new(move |ui| {
        Row::new().roving(Roving::new(NavShape::Flat)).show(ui, |ui, _| {
            if Button::new("Play").show(ui).clicked() {
                clicked.set(clicked.get() + 1);
            }
            Button::new("Stop").show(ui);
        });
        let space = leftover_events(ui.ctx()).iter().filter(|event| matches!(event, egui::Event::Key { key: Key::Space, pressed: true, .. })).count();
        seen.set(seen.get() + space);
    });
    fixture.settle();
    let play = fixture.by_label("Play").expect("the Play button");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &play).settle();
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert!(clicks.get() > 0 && spaces.get() == 0, "Space on the focused button presses it, not the app");
    let pressed = clicks.get();

    fixture.key(Key::Escape, Modifiers::NONE).settle();
    if fixture.focused_stop().is_some() {
        fixture.key(Key::Escape, Modifiers::NONE).settle();
    }
    assert_eq!(fixture.focused_stop(), None, "Escape leaves nothing focused");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(clicks.get(), pressed, "Space no longer presses the button");
    assert!(spaces.get() > 0, "Space reaches the app");
}
