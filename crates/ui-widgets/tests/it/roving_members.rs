//! The value controls a row makes one Tab stop (`ContainerProps::roving`, a channel rack's row) are members of it.

use craft_behavior::{NavShape, Roving};
use craft_ui::buttons::Button;
use craft_ui::choice::{Radio, RadioGroup, Switch};
use craft_ui::contract::{Bind, Props as _, Scroll, Show as _, ShowContainer as _};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::testing::layout::Block;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use craft_ui::value_drag::AngleDial;
use egui::{Id, Key, Modifiers, Rect, vec2};
use std::cell::Cell;
use std::rc::Rc;

/// A partly clipped group still keeps its visible focused member in view on resize.
#[trial]
fn a_shorter_view_keeps_the_focused_radio_in_view() {
    let first = Id::unique("focused radio");
    let group = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&group);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
            Block::new(vec2(100.0, 220.0)).show(ui);
            let shown = RadioGroup::new("Units", Bind::given(0_u8)).show(ui, |ui, _| {
                Radio::new(0_u8).id(first).label("Pixels").show(ui);
                Block::new(vec2(100.0, 250.0)).show(ui);
                Radio::new(1_u8).label("Points").show(ui);
            });
            seen.set(shown.output.response.rect);
        });
    });
    let tall = 350.0;
    fixture.room(vec2(400.0, tall)).settle();
    request(fixture.ctx(), FocusTarget::Id(first));
    fixture.settle();
    assert_eq!(fixture.focused_stop(), Some((first, None)));
    let radio = fixture.by_label("Pixels").expect("the focused radio").rect;
    assert!(radio.top() >= 0.0 && radio.bottom() <= tall && group.get().bottom() > tall);

    let short = radio.top() - 40.0;
    fixture.room(vec2(400.0, short)).settle();
    let radio = fixture.by_label("Pixels").expect("the revealed radio").rect;
    assert!(radio.top() >= -0.5 && radio.bottom() <= short + 0.5, "the shorter view shows the focused radio: {radio:?}");
    assert_eq!(fixture.focused_stop(), Some((first, None)));
}

/// Regression (L-208, journey 6): a switch, an angle dial and a readout number field kept a Tab stop each inside a row
/// that is one roving stop, so Tab never got past a rack row to the steps. Tab enters the row once and the next Tab
/// leaves it.
#[trial]
fn a_switch_a_dial_and_a_readout_are_members_of_a_roving_row() {
    use craft_ui::text::NumberFace;
    let after = Rc::new(Cell::new(None));
    let seen = after.clone();
    let mut fixture = Fixture::new(move |ui| {
        Button::new("Before").show(ui);
        Row::new().roving(Roving::new(NavShape::Flat)).show(ui, |ui, _| {
            Switch::new(Bind::given(true)).label("Audible").show(ui);
            AngleDial::new(Bind::given(0.0)).label("Panning").range(-1.0..=1.0).show(ui);
            NumberField::new("Volume", Bind::given(Some(0.5))).face(NumberFace::Readout).show(ui);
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

/// Regression (fw-r16a, craft-draw's paint bar and craft-color-ui's picker): a number field that takes typed text
/// joined the roving group around it (a tool bar, a radio group's body), so Tab passed over it and the group took the
/// Up it steps by. It is a text field: Tab reaches it from the group, Up steps it and keeps the focus on it.
#[trial]
fn a_typed_number_field_in_a_roving_row_keeps_its_tab_stop_and_its_steps() {
    let value = Rc::new(Cell::new(Some(3.0)));
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        Row::new().roving(Roving::new(NavShape::Flat)).show(ui, |ui, _| {
            Switch::new(Bind::given(true)).label("Audible").show(ui);
            let mut now = shown.get();
            NumberField::new("Amount", Bind::bound(&mut now)).range(0.0..=10.0).show(ui);
            shown.set(now);
            Button::new("Last").show(ui);
        });
    });
    fixture.settle();
    let audible = fixture.by_label("Audible").expect("the switch");
    let field = fixture.by_label("Amount").expect("the number field");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &audible).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().focused_key(), field.node, "Tab goes from the row's member to the field");
    let before = value.get();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert!(value.get() > before, "Up steps the field: {before:?} then {:?}", value.get());
    assert_eq!(fixture.tree().focused_key(), field.node, "Up keeps the focus on the field");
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

/// The items of a command strip in a bar are members of the bar: the arrows go through them to the button after the strip,
/// and back to the button before it.
#[trial]
fn the_arrows_go_through_a_command_strip_in_a_bar() {
    use craft_behavior::IconId;
    use craft_ui::bars::{Bar, BarItem, BarItems, BarKind};
    use craft_ui::buttons::IconButton;
    use craft_ui::runtime::commands::{CommandState, EditCommands};
    for kind in [BarKind::Tool, BarKind::Options] {
        let ids = Rc::new(Cell::new(None));
        let seen = Rc::clone(&ids);
        let mut fixture = Fixture::new(move |ui| {
            Bar::new("Tools", kind).show(ui, |ui, _| {
                let first = IconButton::new(IconId::new("settings")).label("First").show(ui).id;
                let strip = BarItems::new(vec![BarItem::new(EditCommands::Undo), BarItem::new(EditCommands::Redo)]).show(ui).response.id;
                let last = IconButton::new(IconId::new("close")).label("Last").show(ui).id;
                seen.set(Some((first, strip, last)));
            });
        });
        for command in [EditCommands::Undo, EditCommands::Redo] {
            fixture.command_state(command, CommandState::new().enabled(true));
        }
        fixture.room(vec2(600.0, 80.0)).settle();
        let (first, strip, last) = ids.get().expect("the bar ran");
        let at = |fixture: &Fixture| fixture.focused_stop().map(|(id, part)| (id, part.and_then(|part| part.index)));
        let members = [(first, None), (strip, Some(0)), (strip, Some(1)), (last, None)];
        request(fixture.ctx(), FocusTarget::Id(first));
        fixture.settle();
        assert_eq!(at(&fixture), Some(members[0]), "{kind:?}: the first button has the focus");
        for member in &members[1..] {
            fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
            assert_eq!(at(&fixture), Some(*member), "{kind:?}: Right goes to the next member");
        }
        for member in members[..3].iter().rev() {
            fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
            assert_eq!(at(&fixture), Some(*member), "{kind:?}: Left goes to the member before");
        }
    }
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
