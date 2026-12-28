//! Takes an egui app's main window to OS full screen and back, the same way on every platform, with what Windows
//! needs on top: a maximized window that goes full screen hides the taskbar and comes back maximized, and neither
//! way plays the OS's minimize or restore animation over the screen.
//!
//! The app keeps one [`FullScreenWindow`] and says each pass whether it wants full screen ([`FullScreenWindow::sync`]).
//! What the app shows in full screen (which panel, which chrome) stays the app's: this only moves the window, tells
//! the app when the window is ready for the full screen layout, and tells it when the OS took the window out.
//!
//! WORKAROUND(winit#4756): winit on Windows keeps the maximized style on a window that goes full screen from
//! maximized, so the shell draws the taskbar black instead of hiding it and the window comes back over the taskbar.
//! Here a maximized window goes full screen first and is un-maximized there, on the pass it covers the monitor, by
//! putting it back on the monitor it already covers. Un-maximizing first, while the window has its title bar, would
//! play the restore animation over the full screen window and show its normal size for a frame. Leaving needs no
//! maximize: winit puts back the placement it saved on the way in, maximized or not. Known gap: the un-maximize in
//! full screen replaces the window's normal rect, so after a maximized window's round trip, un-maximizing it gives a
//! window the size of the monitor instead of its earlier normal size.
//! `craft-ui-shell`'s screen modes keep full screen and maximized apart the other way round (restore, then full
//! screen); both stay until the winit in Cargo.lock has the fix.

use egui::{Context, ViewportCommand};

/// What [`FullScreenWindow::sync`] found this pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FullScreenSync {
    /// Full screen isn't wanted: show the normal layout.
    Off,
    /// Full screen is wanted, but the window's commands haven't run yet (Windows paints a pass before they do, in the
    /// old client area under the title bar): keep showing the normal layout this pass.
    Entering,
    /// Full screen is wanted and the window follows: show the full screen layout.
    Shown,
    /// The OS took the window out of full screen (a key, the macOS green button): the app leaves its full screen
    /// mode. The window is not sent anywhere.
    LeftByOs,
}

/// What the window was when it went full screen, until it leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entered {
    /// It was full screen already, and stays so afterwards.
    was_full_screen: bool,
    /// It went full screen maximized and hasn't been un-maximized yet (Windows).
    still_maximized: bool,
    /// Its window commands haven't run yet (Windows).
    waiting: bool,
    /// It has reported being full screen: reporting otherwise now means the OS took it out.
    seen_full_screen: bool,
}

/// An app window's way to OS full screen and back, kept between passes. See the [module docs](self).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FullScreenWindow {
    /// The Windows workarounds apply.
    windows: bool,
    entered: Option<Entered>,
    /// The window's OS animations are off, until this pass (`u64::MAX`: until the window leaves full screen).
    animations_off_until: Option<u64>,
}

impl Default for FullScreenWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl FullScreenWindow {
    /// A window that isn't full screen for the app, with the workarounds of the platform it runs on.
    pub fn new() -> Self {
        Self::with_windows_workarounds(cfg!(windows))
    }

    /// A window that isn't full screen for the app, with the Windows workarounds on or off whatever the platform
    /// (tests, and a window that goes through another windowing layer).
    pub fn with_windows_workarounds(windows: bool) -> Self {
        FullScreenWindow { windows, entered: None, animations_off_until: None }
    }

    /// Whether the window is on its way to full screen or in it for the app.
    pub fn is_active(&self) -> bool {
        self.entered.is_some()
    }

    /// Whether the window is ready for the full screen layout: it is in full screen for the app and its window
    /// commands have run.
    pub fn is_shown(&self) -> bool {
        self.entered.is_some_and(|e| !e.waiting)
    }

    /// Brings the root window in line with `want`, and reports what the app shows this pass. Call it every pass,
    /// before laying out, with the app's full screen mode; on [`FullScreenSync::LeftByOs`] the app leaves its mode.
    pub fn sync(&mut self, ctx: &Context, want: bool) -> FullScreenSync {
        let (full, maximized, outer, monitor) = ctx.input(|i| {
            let v = i.viewport();
            (v.fullscreen, v.maximized.unwrap_or(false), v.outer_rect, v.monitor_size)
        });
        let is_full = full.unwrap_or(false);
        match (want, self.entered) {
            (true, None) => {
                if !is_full {
                    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(true));
                }
                if self.windows && !is_full {
                    ctx.request_repaint();
                }
                self.entered = Some(Entered {
                    was_full_screen: is_full,
                    still_maximized: self.windows && !is_full && maximized,
                    seen_full_screen: is_full,
                    waiting: self.windows && full == Some(false),
                });
            }
            (true, Some(mut entered)) => {
                if entered.seen_full_screen && full == Some(false) {
                    self.entered = None;
                    return FullScreenSync::LeftByOs;
                }
                entered.seen_full_screen |= is_full;
                entered.waiting &= !is_full;
                let covered = outer.filter(|o| is_full && monitor.is_some_and(|m| (o.size() - m).length() < 1.0));
                if let Some(screen) = covered.filter(|_| entered.still_maximized) {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
                    ctx.send_viewport_cmd(ViewportCommand::OuterPosition(screen.min));
                    ctx.send_viewport_cmd(ViewportCommand::InnerSize(screen.size()));
                    entered.still_maximized = false;
                }
                self.entered = Some(entered);
            }
            (false, Some(entered)) => {
                self.entered = None;
                // Left on the pass before the un-maximize: a window still maximized wouldn't take the saved placement.
                if entered.still_maximized {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
                }
                if !entered.was_full_screen {
                    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
                }
            }
            (false, None) => {}
        }
        match self.entered {
            Some(entered) if entered.waiting => FullScreenSync::Entering,
            Some(_) => FullScreenSync::Shown,
            None => FullScreenSync::Off,
        }
    }

    /// Whether to turn the window's OS animations off (`Some(false)`) or back on (`Some(true)`) now; apply it with
    /// [`crate::native::NativeWindow::set_animations`]. Call it after the pass is painted. They stay off while the
    /// window is in full screen for the app (Windows otherwise animates leaving it, from the bottom of the screen up
    /// to maximized) and come back on two passes after it left, so one was composited without them.
    pub fn animations(&mut self, ctx: &Context) -> Option<bool> {
        let pass = ctx.cumulative_pass_nr();
        match self.animations_off_until {
            None if self.entered.is_some() => {
                self.animations_off_until = Some(u64::MAX);
                Some(false)
            }
            None => None,
            Some(_) if self.entered.is_some() => {
                self.animations_off_until = Some(u64::MAX);
                None
            }
            Some(u64::MAX) => {
                self.animations_off_until = Some(pass.saturating_add(2));
                ctx.request_repaint();
                None
            }
            Some(until) if pass >= until => {
                self.animations_off_until = None;
                Some(true)
            }
            Some(_) => {
                ctx.request_repaint();
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Rect, ViewportId, ViewportInfo, pos2, vec2};

    const MONITOR: egui::Vec2 = egui::Vec2::new(1920.0, 1080.0);

    fn screen() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), MONITOR)
    }

    /// A maximized window's outer rect: a little past the monitor on three sides, above the taskbar.
    fn maximized() -> Rect {
        Rect::from_min_size(pos2(-8.0, -8.0), vec2(1936.0, 1056.0))
    }

    fn normal() -> Rect {
        Rect::from_min_size(pos2(200.0, 150.0), vec2(1280.0, 720.0))
    }

    /// One pass with the OS reporting `fullscreen`, `maximized` and `outer`: what `sync` said and the commands sent.
    fn pass(
        ctx: &Context,
        window: &mut FullScreenWindow,
        want: bool,
        fullscreen: bool,
        maximized: bool,
        outer: Rect,
    ) -> (FullScreenSync, Vec<ViewportCommand>) {
        let mut input = egui::RawInput::default();
        let info = ViewportInfo {
            fullscreen: Some(fullscreen),
            maximized: Some(maximized),
            outer_rect: Some(outer),
            monitor_size: Some(MONITOR),
            ..Default::default()
        };
        input.viewports.insert(ViewportId::ROOT, info);
        let mut sync = FullScreenSync::Off;
        let mut output = ctx.run_ui(input, |ui| sync = window.sync(ui.ctx(), want));
        output.textures_delta.clear();
        // Only the window's place and state: egui sends others of its own (the theme on the first pass).
        let commands = output.viewport_output.get(&ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default();
        let commands = commands
            .into_iter()
            .filter(|c| {
                matches!(
                    c,
                    ViewportCommand::Fullscreen(_)
                        | ViewportCommand::Maximized(_)
                        | ViewportCommand::InnerSize(_)
                        | ViewportCommand::OuterPosition(_)
                )
            })
            .collect();
        (sync, commands)
    }

    fn sizes(commands: &[ViewportCommand]) -> bool {
        commands.iter().any(|c| matches!(c, ViewportCommand::InnerSize(_) | ViewportCommand::OuterPosition(_)))
    }

    #[test]
    fn a_maximized_window_goes_full_screen_first_and_is_un_maximized_on_the_monitor_it_covers() {
        let ctx = Context::default();
        let mut window = FullScreenWindow::with_windows_workarounds(true);
        let (sync, commands) = pass(&ctx, &mut window, true, false, true, maximized());
        assert_eq!(sync, FullScreenSync::Entering, "the pass before the commands run keeps the normal layout");
        assert!(commands.contains(&ViewportCommand::Fullscreen(true)));
        assert!(!commands.contains(&ViewportCommand::Maximized(false)), "un-maximizing first plays the restore animation");
        // Full screen, but still the maximized rect: not yet.
        let (sync, commands) = pass(&ctx, &mut window, true, true, true, maximized());
        assert_eq!(sync, FullScreenSync::Shown);
        assert!(!commands.contains(&ViewportCommand::Maximized(false)));
        let (_, commands) = pass(&ctx, &mut window, true, true, true, screen());
        assert!(commands.contains(&ViewportCommand::Maximized(false)));
        assert!(commands.contains(&ViewportCommand::OuterPosition(screen().min)), "stays on the monitor it covers");
        assert!(commands.contains(&ViewportCommand::InnerSize(screen().size())));
        let (_, commands) = pass(&ctx, &mut window, true, true, false, screen());
        assert!(commands.is_empty(), "un-maximized once");
        // Leaving puts back winit's saved placement: no maximize, no size of our own.
        let (sync, commands) = pass(&ctx, &mut window, false, true, false, screen());
        assert_eq!(sync, FullScreenSync::Off);
        assert_eq!(commands, vec![ViewportCommand::Fullscreen(false)]);
    }

    #[test]
    fn leaving_before_the_un_maximize_still_un_maximizes_first() {
        let ctx = Context::default();
        let mut window = FullScreenWindow::with_windows_workarounds(true);
        pass(&ctx, &mut window, true, false, true, maximized());
        pass(&ctx, &mut window, true, true, true, maximized());
        let (_, commands) = pass(&ctx, &mut window, false, true, true, maximized());
        let un_max = commands.iter().position(|c| *c == ViewportCommand::Maximized(false));
        let leave = commands.iter().position(|c| *c == ViewportCommand::Fullscreen(false));
        assert!(un_max.is_some() && leave.is_some() && un_max < leave, "{commands:?}");
    }

    #[test]
    fn a_normal_window_only_goes_full_screen_and_back() {
        let ctx = Context::default();
        let mut window = FullScreenWindow::with_windows_workarounds(true);
        let (_, commands) = pass(&ctx, &mut window, true, false, false, normal());
        assert_eq!(commands, vec![ViewportCommand::Fullscreen(true)]);
        let (_, commands) = pass(&ctx, &mut window, true, true, false, screen());
        assert!(commands.is_empty());
        let (_, commands) = pass(&ctx, &mut window, false, true, false, screen());
        assert_eq!(commands, vec![ViewportCommand::Fullscreen(false)]);
        assert!(!sizes(&commands));
    }

    #[test]
    fn without_the_windows_workarounds_a_maximized_window_is_left_to_the_os() {
        let ctx = Context::default();
        let mut window = FullScreenWindow::with_windows_workarounds(false);
        let (sync, commands) = pass(&ctx, &mut window, true, false, true, maximized());
        assert_eq!(sync, FullScreenSync::Shown, "no pass waits where the commands don't lag");
        assert_eq!(commands, vec![ViewportCommand::Fullscreen(true)]);
        let (_, commands) = pass(&ctx, &mut window, true, true, true, screen());
        assert!(commands.is_empty());
    }

    #[test]
    fn the_os_taking_the_window_out_ends_full_screen_without_a_command() {
        let ctx = Context::default();
        let mut window = FullScreenWindow::with_windows_workarounds(true);
        pass(&ctx, &mut window, true, false, false, normal());
        // Not seen full screen yet: still on the way.
        let (sync, _) = pass(&ctx, &mut window, true, false, false, normal());
        assert_ne!(sync, FullScreenSync::LeftByOs);
        pass(&ctx, &mut window, true, true, false, screen());
        let (sync, commands) = pass(&ctx, &mut window, true, false, false, normal());
        assert_eq!(sync, FullScreenSync::LeftByOs);
        assert!(commands.is_empty());
        assert!(!window.is_active());
    }

    #[test]
    fn a_window_already_full_screen_stays_so_after() {
        let ctx = Context::default();
        let mut window = FullScreenWindow::with_windows_workarounds(true);
        let (sync, commands) = pass(&ctx, &mut window, true, true, false, screen());
        assert_eq!(sync, FullScreenSync::Shown);
        assert!(commands.is_empty());
        let (_, commands) = pass(&ctx, &mut window, false, true, false, screen());
        assert!(commands.is_empty());
    }

    #[test]
    fn animations_stay_off_through_full_screen_and_come_back_after_a_composited_pass() {
        let ctx = Context::default();
        let mut window = FullScreenWindow::with_windows_workarounds(true);
        let animations = |window: &mut FullScreenWindow, want: bool, full: bool| {
            let mut input = egui::RawInput::default();
            input.viewports.insert(ViewportId::ROOT, ViewportInfo { fullscreen: Some(full), ..Default::default() });
            let mut set = None;
            ctx.run_ui(input, |ui| {
                let ctx = ui.ctx();
                window.sync(ctx, want);
                set = window.animations(ctx);
            })
            .textures_delta
            .clear();
            set
        };
        assert_eq!(animations(&mut window, false, false), None, "untouched outside full screen");
        assert_eq!(animations(&mut window, true, false), Some(false), "off on the way in");
        assert_eq!(animations(&mut window, true, true), None);
        assert_eq!(animations(&mut window, false, true), None, "still off on the pass that leaves");
        let mut back = None;
        for _ in 0..6 {
            back = back.or(animations(&mut window, false, false));
        }
        assert_eq!(back, Some(true), "back on once the window left");
        assert_eq!(animations(&mut window, false, false), None, "once");
    }
}
