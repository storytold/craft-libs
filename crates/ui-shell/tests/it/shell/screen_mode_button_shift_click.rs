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

/// The image drawn furthest to the end inside `room`, past a row's check mark: its texture and the part of it.
fn icon_in(fixture: &mut Fixture, room: egui::Rect) -> Option<(egui::TextureId, egui::Rect)> {
    let images = fixture.frame_shapes().into_iter().filter_map(|shape| match shape {
        egui::Shape::Rect(rect) => rect.brush.as_ref().map(|brush| (rect.rect, brush.fill_texture_id, brush.uv)),
        egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
            let uv = egui::Rect::from_points(&mesh.vertices.iter().map(|vertex| vertex.uv).collect::<Vec<_>>());
            Some((mesh.calc_bounds(), mesh.texture_id, uv))
        }
        _ => None,
    });
    let last = images.filter(|(rect, ..)| room.contains_rect(*rect)).max_by(|a, b| a.0.right().total_cmp(&b.0.right()));
    last.map(|(_, texture, uv)| (texture, uv))
}

/// storytold/photocraft#32060: the button shows and reports the mode it is in, however the mode was chosen.
#[trial]
fn the_face_and_the_value_follow_the_mode() {
    let (mut fixture, current) = rig(ScreenMode::Standard);
    let mut icons = Vec::new();
    for (mode, label) in [
        (ScreenMode::Standard, "Standard Screen Mode"),
        (ScreenMode::FullScreenWithMenuBar, "Full Screen Mode With Menu Bar"),
        (ScreenMode::FullScreen, "Full Screen Mode"),
    ] {
        assert_eq!(current.get(), mode);
        let button = fixture.by_label("Cycle Screen Mode").expect("the button keeps its name in every mode");
        assert_eq!(fixture.tree().value_of(button.node), Some(label));
        let icon = icon_in(&mut fixture, button.rect).expect("the button draws an icon");
        assert!(!icons.contains(&icon), "{mode:?} has an icon of its own");
        icons.push(icon);
        fixture.key(Key::F, Modifiers::NONE).idle(3);
    }
    // A bound mode may lie outside the modes the shell cycles through.
    let (fixture, _) = rig(ScreenMode::Focus);
    let button = fixture.by_label("Cycle Screen Mode").expect("screen mode button");
    assert_eq!(fixture.tree().value_of(button.node), Some("Focus Screen Mode"));
}

/// storytold/photocraft#32154: each row of the list has its mode's icon and the key that cycles the modes, also when
/// the user changed that key.
#[trial]
fn the_rows_show_their_icons_and_the_cycle_key() {
    let (mut fixture, _) = rig(ScreenMode::Standard);
    let mut overrides = craft_keymap::Overrides::new();
    assert!(overrides.insert(CommandRef::from(ScreenModeCommands::Cycle).id, vec!["K".to_owned()]));
    fixture.overrides(std::sync::Arc::new(overrides)).idle(2);
    let button = fixture.by_label("Cycle Screen Mode").expect("screen mode button");
    fixture.press(&button).advance(0.7).idle(3);
    let mut icons = Vec::new();
    for label in ["Standard Screen Mode", "Full Screen Mode With Menu Bar", "Full Screen Mode"] {
        let row = fixture.by_label(label).expect("a row for each mode");
        assert_eq!(fixture.tree().shortcut_of(row.node), Some("K"), "{label}");
        let icon = icon_in(&mut fixture, row.rect).expect("the row draws an icon");
        assert!(!icons.contains(&icon), "{label} has an icon of its own");
        icons.push(icon);
    }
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
