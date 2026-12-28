//! Screen modes (the F key) and the window actions that enter and leave full screen.

use crate::contract::{BindMut, BodyCx};
use crate::runtime::commands::Commands as _;
use crate::runtime::egui::pass;
use crate::runtime::frame::request_repaint_after;
use crate::runtime::windows::{WindowAction, WindowHost, os_of};
use crate::style::SurfaceKind;
use craft_behavior::{EditEvent, Mixed};
use craft_host::target::{Os, WindowState};
use egui::Context;
use std::sync::Arc;

/// The screen modes. The shell keeps the current one in its `screen_mode` binding and maps it to the body mode,
/// the document tabs and the scroll bars; its [`ScreenModeSet`] says which of them the F key cycles through. Saved as
/// `"standard"`, `"fullScreenWithMenuBar"`, `"fullScreen"`, `"focus"` and `"immersive"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum ScreenMode {
    /// Everything shows.
    #[default]
    Standard,
    /// Every bar, rail and panel stays; the document tabs and the scroll bars hide.
    FullScreenWithMenuBar,
    /// The body only.
    FullScreen,
    /// The body only, with the screen bar; the surround is black.
    Focus,
    /// The body only, with the screen bar, filling the pages' canvas.
    Immersive,
}

/// Which screen modes the F key cycles through. The shell publishes its set to its regions as an env value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui_macros::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ScreenModeSet {
    /// Standard, Full Screen With Menu Bar and Full Screen.
    #[default]
    Panels,
    /// Standard, Full Screen With Menu Bar, Focus and Immersive; F11 gives Full Screen With Menu Bar.
    Document,
}

impl ScreenModeSet {
    /// The modes the set cycles through, in order.
    pub fn modes(self) -> &'static [ScreenMode] {
        match self {
            ScreenModeSet::Panels => &[ScreenMode::Standard, ScreenMode::FullScreenWithMenuBar, ScreenMode::FullScreen],
            ScreenModeSet::Document => &[ScreenMode::Standard, ScreenMode::FullScreenWithMenuBar, ScreenMode::Focus, ScreenMode::Immersive],
        }
    }
}

impl ScreenMode {
    /// The surface around the body in this mode: `Some(Scrim)` for `Focus` only, `None` for every other mode.
    /// Immersive fills the room with the body's own canvas, so it paints nothing behind it.
    pub fn surround(self) -> Option<SurfaceKind> {
        (self == Self::Focus).then_some(SurfaceKind::Scrim)
    }

    /// Whether the shell shows the body only: Full Screen, Focus and Immersive.
    pub fn body_only(self) -> bool {
        matches!(self, Self::FullScreen | Self::Focus | Self::Immersive)
    }

    /// Whether the mode shows the screen bar: Focus and Immersive.
    pub(super) fn has_screen_bar(self) -> bool {
        matches!(self, Self::Focus | Self::Immersive)
    }

    /// Whether the document tabs show.
    pub fn tabs_visible(self) -> bool {
        self == Self::Standard
    }

    /// Whether the window is in OS full screen.
    pub fn is_full_screen(self) -> bool {
        self != Self::Standard
    }

    /// The mode the F key selects: the one after this in `set`'s order, wrapping to the first. A mode outside the set
    /// steps to Standard.
    pub fn next(self, set: ScreenModeSet) -> Self {
        self.step(set, 1)
    }

    /// The mode Shift+F selects: the one before this in `set`'s order, wrapping to the last. A mode outside the set
    /// steps to Standard.
    pub fn previous(self, set: ScreenModeSet) -> Self {
        self.step(set, set.modes().len().saturating_sub(1))
    }

    /// The mode `by` places after this one in `set`'s order, wrapping.
    fn step(self, set: ScreenModeSet, by: usize) -> Self {
        let modes = set.modes();
        match modes.iter().position(|mode| *mode == self) {
            Some(at) => modes.get((at + by) % modes.len()).copied().unwrap_or_default(),
            None => Self::Standard,
        }
    }
}

/// The screen-mode commands of a window. The modes are radio rows of View > Screen Mode; the cycle commands are
/// the F key and Shift+F. The window's shell takes them and writes its `screen_mode` binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::CommandSet)]
#[command(prefix = "screenMode", scope = "window")]
#[non_exhaustive]
pub enum ScreenModeCommands {
    /// Everything shows.
    #[command(label = "Standard Screen Mode", kind = "radio", group = "screen_mode")]
    Standard,
    /// Every bar, rail and panel stays; the document tabs and the scroll bars hide.
    #[command(label = "Full Screen Mode With Menu Bar", kind = "radio", group = "screen_mode", alias = "screenMode.fullScreenWithMenuBar")]
    FullScreenWithMenuBar,
    /// The body only.
    #[command(label = "Full Screen Mode", kind = "radio", group = "screen_mode", alias = "screenMode.fullScreen")]
    FullScreen,
    /// The body only, with the screen bar; the surround is black.
    #[command(label = "Focus Screen Mode", kind = "radio", group = "screen_mode")]
    Focus,
    /// The body only, with the screen bar, filling the pages' canvas.
    #[command(label = "Immersive Screen Mode", kind = "radio", group = "screen_mode")]
    Immersive,
    /// The next mode.
    #[command(label = "Cycle Screen Mode", default = "F", icon = "app_window")]
    Cycle,
    /// The previous mode.
    #[command(label = "Cycle Screen Mode Backwards", default = "Shift+F")]
    CycleBack,
}

impl ScreenModeCommands {
    /// The command that selects `mode`.
    pub const fn of(mode: ScreenMode) -> Self {
        match mode {
            ScreenMode::Standard => ScreenModeCommands::Standard,
            ScreenMode::FullScreenWithMenuBar => ScreenModeCommands::FullScreenWithMenuBar,
            ScreenMode::FullScreen => ScreenModeCommands::FullScreen,
            ScreenMode::Focus => ScreenModeCommands::Focus,
            ScreenMode::Immersive => ScreenModeCommands::Immersive,
        }
    }

    /// The mode the command leaves a window in that is in `current`.
    pub fn apply(self, current: ScreenMode, set: ScreenModeSet) -> ScreenMode {
        match self {
            ScreenModeCommands::Standard => ScreenMode::Standard,
            ScreenModeCommands::FullScreenWithMenuBar => ScreenMode::FullScreenWithMenuBar,
            ScreenModeCommands::FullScreen => ScreenMode::FullScreen,
            ScreenModeCommands::Focus => ScreenMode::Focus,
            ScreenModeCommands::Immersive => ScreenMode::Immersive,
            ScreenModeCommands::Cycle => current.next(set),
            ScreenModeCommands::CycleBack => current.previous(set),
        }
    }
}

/// What a pass of [`ScreenModeFollow::follow`] goes by besides the binding.
#[derive(Clone, Copy, Debug)]
pub(super) struct FollowBy {
    /// Whether the shell brings its window to the mode (not an embedded shell).
    pub(super) os: bool,
    /// The modes the cycle commands step through.
    pub(super) set: ScreenModeSet,
    /// The mode a page holds the window in while it shows, without writing the binding.
    pub(super) held: Option<ScreenMode>,
}

/// How long a window that reports an exit the shell asked for has to return to the full screen chosen since. A window
/// system may leave the shell's exit out of its reports, and then the one it does report is its own.
const RETURN_SECONDS: f64 = 1.0;

/// The shell's record of how its window follows the screen mode, kept between passes.
///
/// A hold brings the window to its target without writing the bound mode, so hiding a presentation restores the
/// user's window mode. An OS exit releases the hold and keeps the window in Standard until the hold ends, without
/// writing the binding. Without a hold, an OS exit writes Standard. The actions of [`sequence`] bring the window to its target
/// in one pass, whoever wrote the binding (the F key, a menu command, an app writing Standard on Escape).
///
/// Over the desktop, an exit ends only what brought the window to full screen. A mode chosen or a hold begun in the
/// pass that first sees the exit stays, and so does the bound mode when a hold ends in that pass. It reaches the window
/// once it is a window again.
///
/// A window system may answer later than the pass that asks (Wayland). When full screen is left and chosen again before
/// the exit is reported, the report is not an OS exit if the window is back in full screen within [`RETURN_SECONDS`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct ScreenModeFollow {
    /// The mode last sent to the window.
    applied: ScreenMode,
    /// The bound mode after the last pass.
    bound: ScreenMode,
    /// The hold of the last pass.
    held: Option<ScreenMode>,
    /// The window was last brought to full screen. A window over the desktop ([`WindowHost::set_root_over_desktop`]) is
    /// not brought anywhere, so it goes to the target's state once it is a window again.
    window_full: bool,
    /// An OS exit releases a held mode until the hold ends.
    released: bool,
    /// The window was in OS full screen in the last pass.
    os_full: bool,
    /// The exits from full screen the shell sent that the window has not reported.
    asked_out: u32,
    /// The time of the pass that sent the last of them.
    asked_out_at: f64,
    /// The exits the window did not report in time, which `asked_out` no longer counts. A later exit may still be one of
    /// them.
    forgot_out: u32,
    /// The window reported an exit the shell asked for, and full screen was chosen again since: the time by which it is
    /// back in full screen, or the exit was the OS's.
    returns_by: Option<f64>,
    /// The window was maximized when it went to full screen, and returns to it on Windows.
    was_maximized: bool,
}

impl ScreenModeFollow {
    /// Reads `bind` and drains only the commands delivered to this pass; a second pass does not replay them.
    /// With `by.os`, brings the window to `by.held` or the bound mode; an embedded shell only changes its own region.
    /// A hold never writes the binding; an OS exit keeps its target at Standard until `held` is None. Writes a changed bound mode
    /// under `name`. Returns that bound mode and whether the window target differs from the last applied target.
    pub(super) fn follow(
        &mut self,
        ctx: &Context,
        cx: &mut BodyCx<'_>,
        mut bind: BindMut<'_, ScreenMode>,
        name: Arc<str>,
        by: FollowBy,
    ) -> (ScreenMode, bool) {
        let FollowBy { os, set, held } = by;
        let before = match bind.read(cx) {
            Some(Mixed::Same(held)) => held,
            _ => ScreenMode::default(),
        };
        let last = self.applied;
        let mut mode = before;
        while let Some((command, _)) = cx.take_command::<ScreenModeCommands>() {
            mode = command.apply(mode, set);
        }
        if held.is_none() {
            self.released = false;
        }
        let mut target = if self.released { ScreenMode::Standard } else { held.unwrap_or(mode) };
        if os {
            let new = held != self.held || held.is_none() && mode != self.bound;
            target = self.follow_window(ctx, target, held.is_some(), new);
            if held.is_none() {
                mode = target;
            }
        }
        self.applied = target;
        self.bound = mode;
        self.held = held;
        if mode != before {
            let event = EditEvent::set(Mixed::Same(before), mode, name, None);
            let _ = bind.write(cx, &event);
        }
        (mode, target != last)
    }

    /// An OS exit selects Standard as the window target, releasing an active hold without writing its binding.
    /// Over the desktop, a `new` target stays instead: its hold began or ended in this pass, or its mode was chosen in it.
    /// Sends the actions that bring the window to the target, keeping its maximized state through a full-screen hold.
    fn follow_window(&mut self, ctx: &Context, mut target: ScreenMode, held: bool, new: bool) -> ScreenMode {
        let host = WindowHost::of(ctx);
        let viewport = pass::current_viewport(ctx);
        // Not from `WindowHost::facts`, which has none for a window that reports no position (Wayland).
        let state = host.shell().window.state;
        let in_full_screen = state == WindowState::Fullscreen;
        let left = self.os_full && !in_full_screen;
        self.os_full = in_full_screen;
        let over_desktop = host.over_desktop();
        // An exit the shell asked for: the window is on its way back to full screen when the target is full screen again.
        let asked = left && self.asked_out > 0;
        if asked {
            self.asked_out -= 1;
        }
        let now = ctx.input(|input| input.time);
        // A window still in full screen this long after the last exit was sent does not report it any more. An idle window
        // is woken for it: the next pass may be the one that first sees the window system's own exit. A window that is out
        // by then, and was not sent back to full screen, has none to report.
        if self.asked_out > 0 {
            let wait = self.asked_out_at + RETURN_SECONDS - now;
            if wait <= 0.0 {
                if in_full_screen || self.window_full {
                    self.forgot_out += self.asked_out;
                }
                self.asked_out = 0;
            } else if in_full_screen {
                request_repaint_after(ctx, wait);
            }
        }
        // This exit may be a forgotten one, reported very late.
        let forgotten = left && !asked && self.forgot_out > 0;
        if forgotten {
            self.forgot_out -= 1;
        }
        if in_full_screen || !target.is_full_screen() || !self.applied.is_full_screen() {
            self.returns_by = None;
        } else if asked {
            self.returns_by = Some(now + RETURN_SECONDS);
        }
        if new && !over_desktop && self.returns_by.take().is_some() {
            // A mode chosen or a hold begun while the window is out is sent to it, and does not wait with the last one.
            self.window_full = false;
        }
        let overdue = self.returns_by.is_some_and(|by| over_desktop || now >= by);
        if overdue {
            self.returns_by = None;
        } else if let Some(by) = self.returns_by {
            request_repaint_after(ctx, by - now);
        }
        // The app took a window over the desktop out of full screen, whatever the binding says.
        self.window_full &= !((left || overdue) && over_desktop);
        let os_exit = left && !asked || overdue;
        let stays = new && over_desktop;
        if os_exit && !stays && target.is_full_screen() && self.applied.is_full_screen() {
            if held && !self.released {
                self.released = true;
                target = ScreenMode::Standard;
            } else if !held {
                target = ScreenMode::Standard;
            }
            self.applied = ScreenMode::Standard;
            // The window may still answer the last request for full screen: it is sent out of it below.
            self.window_full &= overdue || forgotten;
        }
        if target.is_full_screen() != self.window_full && !over_desktop {
            self.window_full = target.is_full_screen();
            // A window that has just left by itself has no exit to report.
            if !self.window_full && (!left || asked || forgotten) {
                self.asked_out += 1;
                self.asked_out_at = now;
            }
            let keep_apart = os_of(ctx) == Os::Windows;
            let (actions, was_maximized) = sequence(keep_apart, state, self.was_maximized, target.is_full_screen());
            self.was_maximized = was_maximized;
            for action in actions {
                host.act(viewport, action);
            }
        }
        target
    }
}

/// The window actions that bring a window in `state` to full screen (`enter`) or back, in the order they are sent in
/// one pass, and whether the window is to be maximized again when it leaves full screen.
///
/// With `keep_apart` (Windows), full screen and maximized never overlap: a maximized window is restored before it goes
/// full screen and maximized again after it leaves.
///
/// WORKAROUND(winit#4756): winit on Windows keeps the maximized style on a window that goes full screen from
/// maximized, and the shell then draws the taskbar black instead of hiding it; on the way out the window stays
/// maximized at the monitor's full size, over the taskbar. Remove `keep_apart` once the winit in Cargo.lock has the
/// fix; check first with the reproduction gist of that issue (`--max`, no `--fix`: full screen must have no
/// WS_MAXIMIZE and hide the taskbar).
fn sequence(keep_apart: bool, state: WindowState, was_maximized: bool, enter: bool) -> (Vec<WindowAction>, bool) {
    if enter {
        if keep_apart && state == WindowState::Maximized {
            (vec![WindowAction::SetMaximized(false), WindowAction::SetFullscreen(true)], true)
        } else {
            (vec![WindowAction::SetFullscreen(true)], was_maximized)
        }
    } else if keep_apart && was_maximized {
        (vec![WindowAction::SetFullscreen(false), WindowAction::SetMaximized(true)], false)
    } else {
        (vec![WindowAction::SetFullscreen(false)], false)
    }
}
