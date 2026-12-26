//! The peer document windows' bookkeeping (`DocumentWindows`) and the window-cycle key read once per frame
//! (`window_cycle_pressed`), craft-libs#5013.

use craft_ui::shell::{DocumentWindows, reopen, take_reopened, wake_root, window_cycle_pressed};
use craft_ui::testing::trial;
use egui::Context;

#[trial]
fn a_closed_window_hands_its_place_to_no_other_document() {
    let mut windows = DocumentWindows::new();
    assert!(windows.sync(&[1, 2, 3]).is_empty());
    assert_eq!(windows.keys(), [1, 2, 3]);
    assert_eq!(windows.active(), Some(&3), "the newest window is active");
    let one = windows.window_of(&1).expect("a window");
    assert!(windows.bring_forward(&1));
    assert!(windows.take_raise(one) && !windows.take_raise(one), "raised once");
    assert_eq!(windows.sync(&[2, 3]), [1]);
    assert_eq!(windows.keys(), [2, 3], "no document moves into the closed window");
    assert!(windows.window_of(&2).is_some());
    assert_eq!(windows.active(), Some(&3), "the most recent window before it is active");
    assert!(windows.sync(&[]).len() == 2 && windows.is_empty());
}

#[trial]
fn next_and_previous_wrap_in_opening_order() {
    let mut windows = DocumentWindows::new();
    windows.sync(&["a", "b", "c"]);
    windows.bring_forward(&"a");
    assert_eq!(windows.cycle(true), Some("b"));
    assert_eq!(windows.cycle(true), Some("c"));
    assert_eq!(windows.cycle(true), Some("a"), "after the last comes the first");
    assert_eq!(windows.cycle(false), Some("c"), "before the first comes the last");
    windows.sync(&["c"]);
    assert_eq!(windows.cycle(true), None, "one window has no neighbour");
}

#[trial]
fn a_dock_reopen_survives_a_root_wake_and_is_reported_once_in_its_own_context() {
    let ctx = Context::default();
    let other = Context::default();
    wake_root(&ctx);
    assert!(!take_reopened(&ctx));
    reopen(&ctx);
    reopen(&ctx);
    DocumentWindows::<u32>::new().keep_root_running(&ctx);
    assert!(!take_reopened(&other));
    assert!(take_reopened(&ctx));
    assert!(!take_reopened(&ctx));
}

#[trial]
fn a_cycle_key_moves_one_window_per_frame() {
    let ctx = Context::default();
    let key = |shift| egui::Event::Key {
        key: if cfg!(target_os = "macos") { egui::Key::Backtick } else { egui::Key::F6 },
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: if cfg!(target_os = "macos") { egui::Modifiers::COMMAND } else { egui::Modifiers::CTRL }
            | if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE },
    };
    let mut seen = Vec::new();
    for shift in [false, true] {
        let input = egui::RawInput { events: vec![key(shift)], ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            // Two windows drawn in one frame read the same press.
            seen.push(window_cycle_pressed(ui.ctx()));
            seen.push(window_cycle_pressed(ui.ctx()));
        });
        out.textures_delta.clear();
    }
    assert_eq!(seen, [Some(true), None, Some(false), None]);
}
