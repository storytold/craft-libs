//! Parts of a component that stand on the move band of a window's title bar and move the window as the band does.

use super::{WindowAction, act, app_moves, double_click_action, hit_sink_installed, shell_of};
use crate::runtime::egui::{pass, viewports};
use crate::runtime::env::EnvValue;
use crate::runtime::pointer;
use craft_behavior::{PressPhase, PressState};
use craft_host::target::{Caps, WindowChrome, WindowState};
use egui::{Context, ViewportId};

/// Set by a title bar for its content when the bar acts on its OS window: the content stands on the band that moves
/// the window. A component that leaves room of its own empty (a tab strip's room past its tabs) declares a part there
/// that moves the window ([`follow_band`]), so that room moves the window as the rest of the bar does. False in an
/// embedded shell, whose bar acts on no window, outside a title bar, and in a layer opened from one (a popover or a
/// menu), which starts with it false.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub struct OnMoveBand(pub bool);

impl OnMoveBand {
    /// The value for content that stands on the band (`on`) or not.
    pub fn new(on: bool) -> Self {
        OnMoveBand(on)
    }
}

impl EnvValue for OnMoveBand {
    fn root() -> Self {
        OnMoveBand(false)
    }
}

/// Whether the move band of `viewport`'s window stands: the app draws the window's frame (the chrome is not
/// `Native`) and the window is not in OS full screen, where the OS moves nothing.
pub(crate) fn band_stands_in(ctx: &Context, viewport: ViewportId) -> bool {
    let window = shell_of(ctx, viewport).window;
    window.chrome != WindowChrome::Native && window.state != WindowState::Fullscreen
}

/// Whether the move band of the running viewport's window stands: the app draws the window's frame (the chrome is not
/// `Native`) and the window is not in OS full screen, where the OS moves nothing.
pub fn band_stands(ctx: &Context) -> bool {
    band_stands_in(ctx, pass::current_viewport(ctx))
}

/// Whether the OS frames the running viewport's title bar (macOS `Inset`): a part on its band keeps the arrow, as an OS
/// title bar does, since the OS's resize areas cover the bar's ends and top edge and a cursor set over them fights the
/// OS's.
pub fn band_keeps_arrow(ctx: &Context) -> bool {
    shell_of(ctx, pass::current_viewport(ctx)).window.chrome == WindowChrome::Inset
}

/// Whether the platform answers the hit test of `viewport`'s undecorated window itself, as it does for a window whose
/// hit-test sink is installed (`WindowHost::install_hit_sink`): it takes the move, edge and caption hits from the
/// window's exclusive parts, so a press on the move band or a grip never reaches the app as a move.
pub(crate) fn answered_by_platform(ctx: &Context, viewport: ViewportId) -> bool {
    let shell = shell_of(ctx, viewport);
    shell.caps.contains(Caps::OS_RESIZES_UNDECORATED) && shell.window.chrome == WindowChrome::Integrated && hit_sink_installed(ctx, viewport)
}

/// Acts for a part a component declares over room of its own on the move band of the running viewport's window, with
/// `Sense::DRAG` and `PartBuilder::exclusive(WindowHit::Move)`, as the band acts for its own presses. `press` is the
/// part's press and `hovered` whether the pointer is over the part with nothing above it.
///
/// - Where the platform answers the hit test from the exclusive parts (Windows), the OS moves the window and acts on
///   a double click, and the app sees no press there: nothing is done here.
/// - Elsewhere a drag that starts on the part moves the window (`WindowAction::StartMove`), and a double click acts as
///   the platform's setting says ([`double_click_action`]): maximizes or restores the window, or minimizes it. Both of
///   its presses go down on the part or on the rest of the band: one that a control beside it or over it takes, or one
///   whose click goes to another component, is none of them.
/// - While the pointer is over the part, the OS may move the window from there (macOS `NSWindow.movable`).
///
/// Nothing is done where the band does not stand ([`band_stands`]), nor for a window whose move the app runs
/// (`Overlay::moved_by_app`), which moves by its own band only.
pub fn follow_band(ctx: &Context, press: &PressState, hovered: bool) {
    let viewport = pass::current_viewport(ctx);
    if !band_stands_in(ctx, viewport) || answered_by_platform(ctx, viewport) || app_moves(ctx, viewport) {
        return;
    }
    // Bands of one window combine: any of them that would take the press allows the move.
    if hovered {
        viewports::write_movable(ctx, true);
    }
    if matches!(press.phase, PressPhase::DragStart { .. }) {
        act(ctx, viewport, WindowAction::StartMove);
    }
    let PressPhase::Down { start, .. } = press.phase else { return };
    // The part takes drags only. Where the click of the press goes to another root, the press is that root's.
    let under = pointer::under_at(ctx, pointer::press_viewport_origin(ctx, start), pointer::pass_pointer(ctx).press_targets).press;
    let band = under.drag.map(|(_, root)| root);
    if under.click.is_some_and(|(_, root)| band != Some(root)) {
        return;
    }
    if pointer::double_pressed_on(ctx, viewport.0, press) {
        let host = super::WindowHost::of(ctx);
        if let Some(action) = double_click_action(&host.frame(), shell_of(ctx, viewport).double_click, host.maximized_now(viewport)) {
            act(ctx, viewport, action);
        }
    }
}
