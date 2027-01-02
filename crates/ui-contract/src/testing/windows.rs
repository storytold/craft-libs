//! The window host's fixtures: install inputs that open no OS windows, and the scripted system.

use crate::runtime::InstallSpec;
use craft_host::InlineJobs;
use craft_host::target::ShellInfo;
use std::sync::Arc;

pub use crate::runtime::egui::fixture::{FullOutput, RawInput, dragged_id, record_input_hooks};

pub use craft_window::native::NativeWindow;
pub use craft_window::system::{DesktopPointer, FakeSystem, HeldButtons, NoWindows};

/// An install spec for the running build's shell and a system with no OS services, with the stories' command sets.
/// Background work runs inline, so what a pass asks for lands in the next pass on every machine and a settled frame
/// is the same on every run.
pub fn install_spec() -> InstallSpec {
    let mut spec = InstallSpec::new(ShellInfo::default(), Arc::new(NoWindows)).stories().jobs(Arc::new(InlineJobs));
    spec.machine_shell = true;
    spec
}

/// Makes the shell of `ctx` run on `os`, for a test of the OS matrix: the key table, the chords shown, the chrome,
/// the capabilities of a native build and egui's own OS all follow it.
pub fn set_os(ctx: &egui::Context, os: craft_host::target::Os) {
    crate::runtime::windows::set_os(ctx, os);
}

/// Simulates an X11 main window whose window manager keeps its transient windows above it. As with an X server, a
/// window gets the mark only while it reports its inner rect and its scale (`ViewportInfo::native_pixels_per_point`).
pub fn own_windows_on_x11(ctx: &egui::Context) {
    crate::runtime::windows::script_x11_root(ctx);
}

/// The window actions the platform applies out of reach of egui's commands (`SetOpacity`) since the last call.
pub fn applied_actions(ctx: &egui::Context) -> Vec<(egui::ViewportId, crate::runtime::windows::WindowAction)> {
    crate::runtime::windows::take_sent(ctx)
}

/// The windows the runtime put in front of the others at their level since the last call, in order, where AppKit does it and
/// no command of egui's: on macOS.
pub fn fronted_windows(ctx: &egui::Context) -> Vec<egui::ViewportId> {
    crate::runtime::windows::take_fronted(ctx)
}

/// Whether any lifted-layer state belongs to `owner`.
pub fn has_lift_state(ctx: &egui::Context, owner: egui::ViewportId) -> bool {
    crate::runtime::windows::has_lift_state(ctx, owner)
}

/// Whether `viewport` was opened to show a lifted layer of its opener or a drop mark above the palettes.
pub fn is_lifted(ctx: &egui::Context, viewport: egui::ViewportId) -> bool {
    crate::runtime::windows::is_lifted(ctx, viewport)
}

/// Gives `viewport`'s window an OS window ([`NativeWindow::stand_in`]) that the system's window order finds it by
/// ([`FakeSystem::set_window_order`]); `None` for a window not found, as every window is before.
pub fn set_native_window(ctx: &egui::Context, viewport: egui::ViewportId, native: Option<NativeWindow>) {
    crate::runtime::windows::set_native(ctx, viewport, native);
}

/// Whether the first hit-test routing attempt happened before the viewport revealed, if routing was attempted.
pub fn first_route_while_hidden(ctx: &egui::Context, viewport: egui::ViewportId) -> Option<bool> {
    crate::runtime::windows::first_route_while_hidden(ctx, viewport)
}

/// Whether the app runs the move of `viewport`'s window from its move band (`Overlay::moved_by_app`), as the window
/// host knows it in the running pass.
pub fn moved_by_app(ctx: &egui::Context, viewport: egui::ViewportId) -> bool {
    crate::runtime::windows::app_moves(ctx, viewport)
}

/// Whether the user can move `viewport`'s window, as its spec tells (`WindowSpec::movable`): false for a window fixed
/// in place, true for any other, one no mount opened included.
pub fn user_movable(ctx: &egui::Context, viewport: egui::ViewportId) -> bool {
    crate::runtime::windows::user_movable(ctx, viewport)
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
    let place = |saved: Option<egui::Pos2>| {
        let saved = saved.map(|at| Rect::from_min_size(at, size));
        crate::runtime::windows::dialog_position(Some(owner), Some(monitor), Some(size), egui::Vec2::ZERO, saved)
    };
    assert_eq!(place(None), Some(pos2(-1300.0, 190.0)));
    assert_eq!(place(Some(pos2(200.0, 120.0))), place(None));
    assert_eq!(place(Some(pos2(-1500.0, 90.0))), Some(pos2(-1500.0, 90.0)));
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn a_saved_dialog_that_reopens_past_its_display_edge_moves_back_onto_it() {
    use egui::{Rect, pos2, vec2};

    let monitor = Rect::from_min_size(pos2(-1600.0, 0.0), vec2(1600.0, 900.0));
    let owner = Rect::from_min_size(pos2(-1500.0, 80.0), vec2(1000.0, 700.0));
    let place = |size, saved| {
        let saved = Rect::from_min_size(saved, size);
        crate::runtime::windows::dialog_position(Some(owner), Some(monitor), Some(size), egui::Vec2::ZERO, Some(saved))
    };
    // Saved near the bottom-right corner, the dialog now runs 80 points past the bottom edge: it moves up by that much.
    assert_eq!(place(vec2(600.0, 480.0), pos2(-700.0, 500.0)), Some(pos2(-700.0, 420.0)));
    // With its middle below the display, it still keeps its horizontal place.
    assert_eq!(place(vec2(600.0, 480.0), pos2(-700.0, 700.0)), Some(pos2(-700.0, 420.0)));
    // A dialog larger than the display keeps its top-left corner on the display.
    assert_eq!(place(vec2(1800.0, 1000.0), pos2(-1000.0, 100.0)), Some(pos2(-1600.0, 0.0)));
    // A dialog that only touches the display's edge opens over its owner.
    assert_eq!(place(vec2(600.0, 480.0), pos2(0.0, 120.0)), Some(pos2(-1300.0, 190.0)));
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
fn a_windows_tool_style_change_invalidates_the_native_window() {
    use craft_host::target::Os;

    let recreated = crate::runtime::windows::tool_window_recreated;
    for os in [Os::Windows, Os::Mac, Os::Linux] {
        assert!(!recreated(os, None, true));
        assert!(!recreated(os, None, false));
        for before in [false, true] {
            assert!(!recreated(os, Some(before), before));
            assert_eq!(recreated(os, Some(before), !before), os == Os::Windows);
        }
    }
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn a_recreated_window_keeps_its_maximized_and_fullscreen_state() {
    use crate::runtime::egui::viewports::Facts;

    let state = crate::runtime::windows::recreated_window_state;
    for (maximized, fullscreen) in [(false, false), (true, false), (false, true), (true, true)] {
        let facts = Facts { maximized, fullscreen, ..Facts::default() };
        assert_eq!(state(true, Some(facts)), Some((maximized, fullscreen)));
        assert_eq!(state(false, Some(facts)), None);
    }
    assert_eq!(state(true, None), None);
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn tool_window_focus_cycles_in_both_directions_and_returns_to_the_owner() {
    use egui::ViewportId;

    let owner = ViewportId::ROOT;
    let first = ViewportId::from_hash_of("first tool");
    let second = ViewportId::from_hash_of("second tool");
    let next = crate::runtime::windows::next_tool_window;
    let tools = [first, second];
    assert_eq!(next(owner, owner, &tools, true), Some(first));
    assert_eq!(next(owner, first, &tools, true), Some(second));
    assert_eq!(next(owner, second, &tools, true), Some(owner));
    assert_eq!(next(owner, owner, &tools, false), Some(second));
    assert_eq!(next(owner, second, &tools, false), Some(first));
    assert_eq!(next(owner, first, &tools, false), Some(owner));
    for forward in [false, true] {
        assert_eq!(next(owner, owner, &[], forward), None);
        assert_eq!(next(owner, owner, &[first], forward), Some(first));
        assert_eq!(next(owner, first, &[first], forward), Some(owner));
    }
    assert_eq!(next(owner, owner, &[second], true), Some(second));
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn tool_window_focus_leaves_an_owner_that_a_tool_windows_modal_blocks() {
    use egui::ViewportId;

    let owner = ViewportId::ROOT;
    let first = ViewportId::from_hash_of("first tool");
    use crate::runtime::windows::tool_window_focus_target as target;
    // The tool window holding the modal is not a target, and its modal blocks the owner: focus stays where it is.
    let blocked = |viewport| viewport == owner;
    assert_eq!(target(owner, first, &[first], true, blocked), None);
    assert_eq!(target(owner, first, &[first], false, blocked), None);
    // A target that is not blocked still takes focus.
    assert_eq!(target(owner, owner, &[first], true, blocked), Some(first));
    assert_eq!(target(owner, first, &[first], true, |_| false), Some(owner));
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn nested_tool_windows_cycle_with_their_owning_document() {
    use egui::ViewportId;

    let document = ViewportId::from_hash_of("document");
    let first = ViewportId::from_hash_of("first tool");
    let nested = ViewportId::from_hash_of("nested tool");
    let other = ViewportId::from_hash_of("other tool");
    let windows = [(document, first), (first, nested), (ViewportId::ROOT, other)];
    let owner = crate::runtime::windows::tool_window_owner;
    assert_eq!(owner(first, &windows), document);
    assert_eq!(owner(nested, &windows), document);
    assert_eq!(owner(other, &windows), ViewportId::ROOT);
    assert_eq!(owner(document, &windows), document);
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn a_hidden_tool_window_still_links_its_nested_tool_window_to_the_document() {
    use egui::ViewportId;

    let document = ViewportId::from_hash_of("document");
    let palette = ViewportId::from_hash_of("hidden palette");
    let nested = ViewportId::from_hash_of("shown tool");
    let ctx = egui::Context::default();
    let windows = crate::runtime::windows::tool_window_links(&ctx, &[(document, palette, true), (palette, nested, false)]);
    assert_eq!(windows, [(document, palette), (palette, nested)]);
    use crate::runtime::windows::tool_window_targets as targets;
    let hidden = |tool| tool == palette;
    // The palette is hidden: the shown tool window still belongs to the document, and only it is a target.
    assert_eq!(targets(document, &windows, hidden), (document, vec![nested]));
    assert_eq!(targets(nested, &windows, hidden), (document, vec![nested]));
    // With both shown, both are targets of the document.
    assert_eq!(targets(document, &windows, |_| false), (document, vec![palette, nested]));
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

/// The stacking order of the app's windows once the window system told that of `told`, some of them, all from the back to
/// the front: the order a drag that crosses windows goes by. `owners` gives the windows that one is kept above.
pub fn corrected_window_order(
    order: &[egui::ViewportId],
    told: &[egui::ViewportId],
    owners: impl Fn(egui::ViewportId) -> Vec<egui::ViewportId>,
) -> Vec<egui::ViewportId> {
    crate::runtime::windows::corrected_order(order, told, owners)
}
