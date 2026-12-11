//! PhotoCraft #16845: only a primary Shift click reverses the screen-mode command.

use craft_ui::contract::{Bind, Role};
use craft_ui::runtime::commands::CommandRef;
use craft_ui::runtime::env::WindowKey;
use craft_ui::runtime::frame::take_output;
use craft_ui::shell::{AppShell, ScreenMode, ScreenModeButton, ScreenModeCommands};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Key, Modifiers, PointerButton};
use std::{cell::Cell, rc::Rc};

fn rig(mode: ScreenMode) -> (Fixture, Rc<Cell<ScreenMode>>) {
    let current = Rc::new(Cell::new(mode));
    let shown = current.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut mode = shown.get();
        let face = mode;
        AppShell::new(WindowKey::main())
            .screen_mode(Bind::bound(&mut mode))
            .body(|ui, _, _| {
                ScreenModeButton::new(face).show(ui);
            })
            .show(ui, &mut ());
        shown.set(mode);
    });
    fixture.settle();
    take_output(fixture.ctx());
    (fixture, current)
}

fn commands(fixture: &Fixture) -> Vec<CommandRef> {
    let out = take_output(fixture.ctx());
    out.fired.into_iter().chain(out.delivered).map(|fired| fired.command).collect()
}

#[trial]
fn shift_click_fires_reverse_for_each_panels_mode() {
    for (mode, expected) in [
        (ScreenMode::Standard, ScreenMode::FullScreen),
        (ScreenMode::FullScreenWithMenuBar, ScreenMode::Standard),
        (ScreenMode::FullScreen, ScreenMode::FullScreenWithMenuBar),
    ] {
        let (mut fixture, current) = rig(mode);
        let button = fixture.by_label("Cycle Screen Mode").expect("screen mode button");
        fixture.hold(Modifiers::SHIFT).click(&button).idle(3);
        assert_eq!(commands(&fixture), [CommandRef::from(ScreenModeCommands::CycleBack)]);
        assert_eq!(current.get(), expected, "the shell applies the reverse transition");
        assert!(fixture.by_role(Role::MENU).is_empty(), "a Shift click opens no flyout");
    }
}

#[trial]
fn plain_click_and_shift_enter_keep_forward_cycle() {
    let (mut fixture, _) = rig(ScreenMode::Standard);
    let button = fixture.by_label("Cycle Screen Mode").expect("screen mode button");
    fixture.click(&button).idle(3);
    assert_eq!(commands(&fixture), [CommandRef::from(ScreenModeCommands::Cycle)]);
    {
        let key = Key::Enter;
        let (mut fixture, _) = rig(ScreenMode::Standard);
        let button = fixture.by_label("Cycle Screen Mode").expect("screen mode button");
        fixture.access(AccessActionKind::Focus, &button).idle(2);
        fixture.key(key, Modifiers::SHIFT).idle(3);
        assert_eq!(commands(&fixture), [CommandRef::from(ScreenModeCommands::Cycle)], "{key:?} keeps the keyboard path");
    }
}

#[trial]
fn shift_context_and_hold_open_the_flyout_without_cycling() {
    for hold in [false, true] {
        let (mut fixture, _) = rig(ScreenMode::Standard);
        let button = fixture.by_label("Cycle Screen Mode").expect("screen mode button");
        fixture.hold(Modifiers::SHIFT);
        if hold {
            fixture.press(&button).advance(0.7).idle(3);
        } else {
            fixture.frame(vec![Event::PointerMoved(button.center())]);
            for pressed in [true, false] {
                fixture.frame(vec![Event::PointerButton {
                    pos: button.center(),
                    button: PointerButton::Secondary,
                    pressed,
                    modifiers: Modifiers::SHIFT,
                }]);
            }
            fixture.idle(3);
        }
        assert!(!fixture.by_role(Role::MENU).is_empty(), "hold/context still opens the mode list");
        assert!(commands(&fixture).is_empty(), "opening the list cycles neither direction");
    }
}

#[trial]
fn shift_accessibility_click_keeps_forward_cycle() {
    let (mut fixture, _) = rig(ScreenMode::Standard);
    let button = fixture.by_label("Cycle Screen Mode").expect("screen mode button");
    fixture.hold(Modifiers::SHIFT).access(AccessActionKind::Click, &button).idle(3);
    assert_eq!(commands(&fixture), [CommandRef::from(ScreenModeCommands::Cycle)]);
}

#[trial]
fn other_flyout_buttons_keep_their_click_command_with_shift() {
    use craft_ui::contract::Show as _;
    use craft_ui::rails::{FlyoutButton, RailTool};
    use craft_ui::runtime::commands::EditCommands;
    let mut fixture = Fixture::new(|ui| {
        let tools = [RailTool::new(0_u8, EditCommands::Cut)];
        FlyoutButton::new(&tools, &0).click(EditCommands::Undo).show(ui);
    });
    fixture.settle();
    take_output(fixture.ctx());
    let button = fixture.by_label("Undo").expect("flyout button");
    fixture.hold(Modifiers::SHIFT).click(&button).idle(3);
    assert_eq!(commands(&fixture), [CommandRef::from(EditCommands::Undo)]);
}
