//! The window host's fixtures: install inputs that open no OS windows, and the scripted system.

use crate::runtime::InstallSpec;
use craft_host::InlineJobs;
use craft_host::target::ShellInfo;
use std::sync::Arc;

pub use crate::runtime::egui::fixture::{FullOutput, RawInput, dragged_id, record_input_hooks};

pub use craft_window::system::{FakeSystem, HeldButtons, NoWindows};

/// An install spec for the running build's shell and a system with no OS services, with the stories' command sets.
/// Background work runs inline, so what a pass asks for lands in the next pass on every machine and a settled frame
/// is the same on every run.
pub fn install_spec() -> InstallSpec {
    InstallSpec::new(ShellInfo::default(), Arc::new(NoWindows)).stories().jobs(Arc::new(InlineJobs))
}

/// Makes the shell of `ctx` run on `os`, for a test of the OS matrix: the key table, the chords shown, the chrome,
/// the capabilities of a native build and egui's own OS all follow it.
pub fn set_os(ctx: &egui::Context, os: craft_host::target::Os) {
    crate::runtime::windows::set_os(ctx, os);
}

/// The window actions the platform applies out of reach of egui's commands (`SetOpacity`) since the last call.
pub fn applied_actions(ctx: &egui::Context) -> Vec<(egui::ViewportId, crate::runtime::windows::WindowAction)> {
    crate::runtime::windows::take_sent(ctx)
}

/// Whether the app runs the move of `viewport`'s window from its move band (`Overlay::moved_by_app`), as the window
/// host knows it in the running pass.
pub fn moved_by_app(ctx: &egui::Context, viewport: egui::ViewportId) -> bool {
    crate::runtime::windows::app_moves(ctx, viewport)
}

/// Starts the drag of the window container `source` (what the title row of a dock window does), with the pointer
/// released by the caller's events as in a real drag.
pub fn begin_window_drag(ctx: &egui::Context, source: egui::Id) {
    crate::runtime::drag::begin_window_drag(ctx, source);
}

/// Shows (or removes) the mark of a drop target in another window over the running drag.
pub fn show_drop_mark(ctx: &egui::Context, over: Option<egui::Rect>) {
    crate::runtime::drag::show_mark(ctx, over.map(crate::contract::DropMark::Into));
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn a_dialog_opens_on_its_owners_monitor() {
    use egui::{Rect, pos2, vec2};

    let monitor = Rect::from_min_size(pos2(-1600.0, 0.0), vec2(1600.0, 900.0));
    let owner = Rect::from_min_size(pos2(-1500.0, 80.0), vec2(1000.0, 700.0));
    let size = vec2(600.0, 480.0);
    let place = |saved| crate::runtime::windows::dialog_position(Some(owner), Some(monitor), Some(size), saved);
    assert_eq!(place(None), Some(pos2(-1300.0, 190.0)));
    assert_eq!(place(Some(pos2(200.0, 120.0))), place(None));
    assert_eq!(place(Some(pos2(-1500.0, 90.0))), Some(pos2(-1500.0, 90.0)));
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn tool_and_dialog_windows_carry_a_floating_x11_type() {
    use craft_host::target::WindowKind;
    use egui::X11WindowType;

    let of = crate::runtime::windows::x11_window_type;
    assert_eq!(of(WindowKind::Tool), X11WindowType::Utility);
    assert_eq!(of(WindowKind::Dialog), X11WindowType::Dialog);
    assert_eq!(of(WindowKind::Main), X11WindowType::Normal);
    assert_eq!(of(WindowKind::Document), X11WindowType::Normal);
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn a_tool_window_saved_at_a_tiles_size_reopens_within_its_limits_and_owner() {
    use craft_host::target::WindowKind;
    use egui::vec2;

    let restore = crate::runtime::windows::restored_size;
    let tile = vec2(1280.0, 1400.0);
    let owner = Some(vec2(1200.0, 900.0));
    // The container's largest size bounds the saved one.
    assert_eq!(restore(WindowKind::Tool, tile, (None, Some(vec2(400.0, 800.0))), owner), vec2(400.0, 800.0));
    // Without a largest size, a tool window is no larger than the window it belongs to.
    assert_eq!(restore(WindowKind::Tool, tile, (None, None), owner), vec2(1200.0, 900.0));
    // A main or document window keeps its saved size.
    assert_eq!(restore(WindowKind::Main, tile, (None, None), owner), tile);
    // The smallest size still holds, and a size within every bound is kept.
    assert_eq!(restore(WindowKind::Tool, vec2(100.0, 50.0), (Some(vec2(200.0, 120.0)), None), owner), vec2(200.0, 120.0));
    assert_eq!(restore(WindowKind::Tool, vec2(300.0, 500.0), (Some(vec2(200.0, 120.0)), None), owner), vec2(300.0, 500.0));
}
