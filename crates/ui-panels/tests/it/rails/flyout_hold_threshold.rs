//! Tool slots use their measured hold deadline; other popup holds retain the shared deadline.

use craft_behavior::{PointerKind, PointerSample};
use craft_host::target::Os;
use craft_ui::buttons::Button;
use craft_ui::contract::{Role, Show as _, ShowContainer as _, Trigger};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::rails::FlyoutButton;
use craft_ui::runtime::commands::{CommandRef, EditCommands};
use craft_ui::runtime::frame::take_output;
use craft_ui::runtime::pen::PenSource;
use craft_ui::runtime::pointer::with_pass_pointer;
use craft_ui::testing::pointer::{moved, press, release, secondary};
use craft_ui::testing::windows::set_os;
use craft_ui::testing::{Frames, install_spec, trial};
use egui::{Event, Pos2, Rect, TouchDeviceId, TouchId, TouchPhase};

use super::{REDO, UNDO, tools};

/// The tool slot's hold deadline: 300 ms on Linux, where a touchpad tap holds the button, 150 ms elsewhere.
const TOOL_HOLD: f64 = if matches!(Os::current(), Os::Linux) { 0.3 } else { 0.15 };

fn rail_frame(frames: &mut Frames, events: Vec<Event>, click: bool, selected: &mut Vec<u8>) -> Rect {
    let mut rect = Rect::NOTHING;
    frames.frame(events, |ui| {
        let tools = tools(&[UNDO, REDO]);
        let button = FlyoutButton::new(&tools, &UNDO).hold_selects(!click);
        let button = if click { button.click(EditCommands::Cut) } else { button };
        let out = button.show(ui);
        rect = out.response.rect;
        selected.extend(out.select);
    });
    rect
}

#[trial]
fn a_tool_slot_released_at_140_ms_is_a_click_without_a_flyout() {
    for click in [false, true] {
        let mut frames = Frames::new();
        frames.still_clock();
        let mut selected = Vec::new();
        let mut rect = Rect::NOTHING;
        for _ in 0..3 {
            rect = rail_frame(&mut frames, vec![], click, &mut selected);
        }
        let at = rect.center();
        rail_frame(&mut frames, vec![moved(at)], click, &mut selected);
        rail_frame(&mut frames, vec![press(at)], click, &mut selected);
        let _ = take_output(&frames.ctx);
        frames.advance(0.140);
        rail_frame(&mut frames, vec![], click, &mut selected);
        assert!(frames.tree().with_role(Role::MENU).is_empty(), "140 ms opens no flyout");
        rail_frame(&mut frames, vec![release(at)], click, &mut selected);
        rail_frame(&mut frames, vec![], click, &mut selected);
        assert!(frames.tree().with_role(Role::MENU).is_empty(), "a quick release opens nothing");
        assert_eq!(selected, if click { vec![] } else { vec![UNDO] }, "a tool slot selects its shown tool");
        assert_eq!(take_output(&frames.ctx).fired.len(), 1, "the shown tool or click command fires once");
    }
}

#[trial]
fn a_tool_slot_held_to_155_ms_opens_before_selection_and_respects_its_release_mode() {
    for click in [false, true] {
        let mut frames = Frames::new();
        frames.still_clock();
        let mut selected = Vec::new();
        let mut rect = Rect::NOTHING;
        for _ in 0..3 {
            rect = rail_frame(&mut frames, vec![], click, &mut selected);
        }
        let at = rect.center();
        rail_frame(&mut frames, vec![moved(at)], click, &mut selected);
        rail_frame(&mut frames, vec![press(at)], click, &mut selected);
        frames.advance(TOOL_HOLD + 0.005);
        rail_frame(&mut frames, vec![], click, &mut selected);
        rail_frame(&mut frames, vec![], click, &mut selected);
        assert!(!frames.tree().with_role(Role::MENU).is_empty(), "just past the slot's hold deadline reveals its flyout");
        assert!(selected.is_empty(), "opening the flyout while held selects no tool");
        assert!(take_output(&frames.ctx).fired.is_empty(), "neither the shown tool nor a deferred click command fires during the hold");
        rail_frame(&mut frames, vec![release(at)], click, &mut selected);
        rail_frame(&mut frames, vec![], click, &mut selected);
        assert_eq!(selected, if click { vec![] } else { vec![UNDO] });
        let fired: Vec<CommandRef> = take_output(&frames.ctx).fired.into_iter().map(|fired| fired.command).collect();
        let expected: Vec<CommandRef> = if click { vec![] } else { vec![EditCommands::Undo.into()] };
        assert_eq!(fired, expected, "hold_selects fires the shown tool once on release; a deferred click stays suppressed");
    }
}

#[trial]
fn on_linux_a_tool_slot_held_200_ms_opens_no_flyout_and_350_ms_does() {
    let mut frames = Frames::new();
    set_os(&frames.ctx, Os::Linux);
    frames.still_clock();
    let mut selected = Vec::new();
    let mut rect = Rect::NOTHING;
    for _ in 0..3 {
        rect = rail_frame(&mut frames, vec![], false, &mut selected);
    }
    let at = rect.center();
    rail_frame(&mut frames, vec![moved(at)], false, &mut selected);
    rail_frame(&mut frames, vec![press(at)], false, &mut selected);
    frames.advance(0.2);
    rail_frame(&mut frames, vec![], false, &mut selected);
    rail_frame(&mut frames, vec![], false, &mut selected);
    assert!(frames.tree().with_role(Role::MENU).is_empty(), "a touchpad tap held 200 ms is still a click");
    frames.advance(0.15);
    rail_frame(&mut frames, vec![], false, &mut selected);
    rail_frame(&mut frames, vec![], false, &mut selected);
    assert!(!frames.tree().with_role(Role::MENU).is_empty(), "a press held 350 ms opens the flyout");
}

/// The deadline follows the system egui reports, which in a browser is not the one the build targets.
#[trial]
fn on_a_mac_a_tool_slot_held_200_ms_opens_the_flyout() {
    let mut frames = Frames::new();
    set_os(&frames.ctx, Os::Mac);
    frames.still_clock();
    let mut selected = Vec::new();
    let mut rect = Rect::NOTHING;
    for _ in 0..3 {
        rect = rail_frame(&mut frames, vec![], false, &mut selected);
    }
    let at = rect.center();
    rail_frame(&mut frames, vec![moved(at)], false, &mut selected);
    rail_frame(&mut frames, vec![press(at)], false, &mut selected);
    frames.advance(0.2);
    rail_frame(&mut frames, vec![], false, &mut selected);
    rail_frame(&mut frames, vec![], false, &mut selected);
    assert!(!frames.tree().with_role(Role::MENU).is_empty(), "a press held 200 ms opens the flyout");
}

#[trial]
fn a_secondary_press_keeps_the_shared_hold_and_a_right_click_still_opens_the_flyout() {
    let mut frames = Frames::new();
    frames.still_clock();
    let mut selected = Vec::new();
    let mut rect = Rect::NOTHING;
    for _ in 0..3 {
        rect = rail_frame(&mut frames, vec![], false, &mut selected);
    }
    let at = rect.center();
    rail_frame(&mut frames, vec![moved(at)], false, &mut selected);
    rail_frame(&mut frames, vec![secondary(at, true)], false, &mut selected);
    frames.advance(0.3);
    rail_frame(&mut frames, vec![], false, &mut selected);
    rail_frame(&mut frames, vec![], false, &mut selected);
    assert!(frames.tree().with_role(Role::MENU).is_empty(), "the slot's short hold is for a primary press only");
    frames.advance(0.205);
    rail_frame(&mut frames, vec![], false, &mut selected);
    rail_frame(&mut frames, vec![], false, &mut selected);
    let tree = frames.tree();
    assert!(!tree.with_role(Role::MENU).is_empty(), "a secondary press still opens the flyout after the shared hold");
    assert!(selected.is_empty(), "a secondary hold selects no tool");
    let row = tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some("Redo")).find_map(|key| tree.bounds_of(key));
    let row = row.expect("the flyout lists Redo").center();
    rail_frame(&mut frames, vec![moved(row)], false, &mut selected);
    rail_frame(&mut frames, vec![], false, &mut selected);
    rail_frame(&mut frames, vec![secondary(row, false)], false, &mut selected);
    rail_frame(&mut frames, vec![], false, &mut selected);
    rail_frame(&mut frames, vec![], false, &mut selected);
    assert!(!frames.tree().with_role(Role::MENU).is_empty(), "releasing the secondary hold inside the flyout leaves it open");
    assert!(selected.is_empty(), "and selects no tool");
    assert!(take_output(&frames.ctx).fired.is_empty(), "and fires nothing");

    let mut frames = Frames::new();
    frames.still_clock();
    for _ in 0..3 {
        rail_frame(&mut frames, vec![], false, &mut selected);
    }
    rail_frame(&mut frames, vec![moved(at)], false, &mut selected);
    rail_frame(&mut frames, vec![secondary(at, true)], false, &mut selected);
    rail_frame(&mut frames, vec![secondary(at, false)], false, &mut selected);
    rail_frame(&mut frames, vec![], false, &mut selected);
    assert!(!frames.tree().with_role(Role::MENU).is_empty(), "the right click still opens the flyout");
    assert!(selected.is_empty(), "a right click selects no tool");
}

/// A finger and a pen double-tap a slot as a mouse does: the second press opens the flyout, its quick release is one
/// more activation, and its release past the hold deadline is none.
#[trial]
fn a_finger_and_a_pen_double_tap_activates_on_a_quick_release_and_not_after_a_hold() {
    for kind in [PointerKind::Touch, PointerKind::Pen] {
        for held in [false, true] {
            let pen = PenSource::default();
            let mut frames = Frames::uninstalled();
            frames.still_clock();
            craft_ui::install(&frames.ctx, install_spec().pen(pen.clone())).expect("the runtime installs once");
            let (mut rect, mut activated, mut seen) = (Rect::NOTHING, 0, None);
            let mut step = |frames: &mut Frames, events: Vec<Event>| {
                // The tablet sends a reading with each of the pen's events.
                if kind == PointerKind::Pen && !events.is_empty() {
                    pen.set(Some(PointerSample::new(0.5)));
                }
                frames.frame(events, |ui| {
                    seen = with_pass_pointer(ui.ctx(), |pass| pass.frame.as_ref().map(|frame| frame.kind));
                    let tools = tools(&[UNDO, REDO]);
                    let out = FlyoutButton::new(&tools, &UNDO).hold_selects(false).double_click_opens(true).show(ui);
                    rect = out.response.rect;
                    activated += u32::from(out.activated);
                });
                (rect.center(), activated, seen)
            };
            // The events of the contact landing at or leaving `at`.
            let contact = |at: Pos2, down: bool| {
                let phase = if down { TouchPhase::Start } else { TouchPhase::End };
                let touch = Event::Touch { device_id: TouchDeviceId(0), id: TouchId(0), phase, pos: at, force: None };
                let mut events = if kind == PointerKind::Touch { vec![touch] } else { vec![] };
                events.extend(if down { [moved(at), press(at)] } else { [moved(at), release(at)] });
                events
            };
            for _ in 0..3 {
                step(&mut frames, vec![]);
            }
            let (at, ..) = step(&mut frames, vec![]);

            assert_eq!(step(&mut frames, contact(at, true)).2, Some(kind), "the press is the contact's own");
            step(&mut frames, contact(at, false));
            let (_, once, _) = step(&mut frames, vec![]);
            assert_eq!(once, 1, "{kind:?}: a tap activates the button");
            assert!(frames.tree().with_role(Role::MENU).is_empty(), "{kind:?}: a tap opens no flyout");

            step(&mut frames, contact(at, true));
            step(&mut frames, vec![]);
            assert!(!frames.tree().with_role(Role::MENU).is_empty(), "{kind:?}: the second press opens the flyout");
            if held {
                frames.advance(TOOL_HOLD + 0.005);
                step(&mut frames, vec![]);
            }
            step(&mut frames, contact(at, false));
            let (_, twice, _) = step(&mut frames, vec![]);
            assert_eq!(twice, if held { 1 } else { 2 }, "{kind:?}, held {held}: the activations after the second release");
        }
    }
}

#[trial]
fn another_popup_hold_stays_closed_at_155_and_490_ms_and_opens_at_505_ms() {
    let mut frames = Frames::new();
    frames.still_clock();
    let mut rect = Rect::NOTHING;
    {
        let mut show = |ui: &mut egui::Ui| {
            let opener = Button::new("Other popup").show(ui);
            rect = opener.response.rect;
            Menu::new("Other menu").opened_by(&opener.response, Trigger::Hold).show(ui, |ui, _| {
                MenuItem::new("Other action").show(ui);
            });
        };
        frames.idle(3, &mut show);
    }
    let at = rect.center();
    let mut show = |ui: &mut egui::Ui| {
        let opener = Button::new("Other popup").show(ui);
        Menu::new("Other menu").opened_by(&opener.response, Trigger::Hold).show(ui, |ui, _| {
            MenuItem::new("Other action").show(ui);
        });
    };
    frames.frame(vec![moved(at)], &mut show);
    frames.frame(vec![press(at)], &mut show);
    for elapsed in [0.155, 0.335] {
        frames.advance(elapsed);
        frames.idle(2, &mut show);
        assert!(frames.tree().with_role(Role::MENU).is_empty(), "other holds still wait for 500 ms");
    }
    frames.advance(0.015);
    frames.idle(2, &mut show);
    assert!(!frames.tree().with_role(Role::MENU).is_empty(), "the other popup opens after 500 ms");
}
