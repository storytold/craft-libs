//! Screen mode: the shell brings its OS window to the bound mode in one pass and follows the OS out of full screen, and
//! its keys reach it with nothing focused and give way to a held key's scope. Focus shows the screen bar and a
//! drop-down slot, and the F key cycles within the shell's mode set.

use craft_host::target::{Backend, Os, ShellInfo};
use craft_ui::contract::{Bind, CommandSet, Show as _};
use craft_ui::display::Text;
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::commands::CommandScope;
use craft_ui::runtime::env::WindowKey;
use craft_ui::runtime::frame::take_output;
use craft_ui::runtime::windows::WindowHost;
use craft_ui::shell::{AppShell, PageKind, ScreenMode, ScreenModeSet, Slot};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::windows::FakeSystem;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::windows::{Out, Windows};
use egui::{Event, Key, Modifiers, Pos2, Rect, ViewportCommand, ViewportId, ViewportInfo};
use std::sync::Arc;
use std::time::Duration;

const WINDOW: Rect = Rect { min: Pos2::ZERO, max: Pos2::new(800.0, 600.0) };
const SETTLED_FRAMES: usize = 3;
/// Longer than the shell waits for a window to return to full screen.
const LATER_FRAMES: usize = 120;

fn root(fullscreen: bool, maximized: bool) -> ViewportInfo {
    ViewportInfo {
        focused: Some(true),
        inner_rect: Some(WINDOW),
        outer_rect: Some(WINDOW),
        native_pixels_per_point: Some(1.0),
        fullscreen: Some(fullscreen),
        maximized: Some(maximized),
        ..ViewportInfo::default()
    }
}

/// The root's facts where the window system tells no window position, as on Wayland.
fn unplaced(fullscreen: bool) -> ViewportInfo {
    ViewportInfo { inner_rect: None, outer_rect: None, ..root(fullscreen, false) }
}

/// One frame of a shell whose screen mode is bound to `mode`.
fn frame(windows: &Windows, mode: &mut ScreenMode) -> Out {
    windows.frame(vec![], vec![], |ui| {
        AppShell::new(WindowKey::main())
            .screen_mode(Bind::bound(mode))
            .body(|ui, _, _| {
                Text::new("Document").show(ui);
            })
            .show(ui, &mut ());
    })
}

fn settle(windows: &Windows, mode: &mut ScreenMode) {
    for _ in 0..SETTLED_FRAMES {
        frame(windows, mode);
    }
}

/// The full screen and maximize commands the frame sent to the root window, in order.
fn screen_commands(out: &Out) -> Vec<ViewportCommand> {
    out.commands
        .iter()
        .filter(|(viewport, command)| {
            *viewport == ViewportId::ROOT && matches!(command, ViewportCommand::Fullscreen(_) | ViewportCommand::Maximized(_))
        })
        .map(|(_, command)| command.clone())
        .collect()
}

#[trial]
fn an_os_exit_from_full_screen_writes_standard() {
    let windows = Windows::new();
    windows.root_info(root(false, false));
    let mut mode = ScreenMode::Standard;
    settle(&windows, &mut mode);
    mode = ScreenMode::FullScreen;
    frame(&windows, &mut mode);
    windows.root_info(root(true, false));
    settle(&windows, &mut mode);
    assert_eq!(mode, ScreenMode::FullScreen);
    windows.root_info(root(false, false));
    let mut sent = Vec::new();
    for _ in 0..SETTLED_FRAMES {
        sent.extend(screen_commands(&frame(&windows, &mut mode)));
    }
    assert_eq!(mode, ScreenMode::Standard, "the window left full screen on its own, as the macOS green button does");
    assert!(!sent.contains(&ViewportCommand::Fullscreen(true)), "the shell does not send the window back: {sent:?}");
}

/// The window system takes a window that reports no position, as on Wayland, out of full screen: the shell follows it as
/// it does a window with a position. The bound mode becomes Standard, and a presentation's hold is released without
/// writing the binding.
#[trial]
fn an_os_exit_from_full_screen_is_followed_without_a_window_position() {
    for (presenting, bound) in [(false, ScreenMode::FullScreen), (true, ScreenMode::Standard)] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Linux).backend(Backend::Wayland), Arc::new(FakeSystem::new())));
        windows.root_info(unplaced(false));
        let mut mode = ScreenMode::Standard;
        for _ in 0..SETTLED_FRAMES {
            presentation_frame(&windows, &mut mode, false, false);
        }
        mode = bound;
        // The window system answers later than the pass that asks, so the window is not in full screen yet.
        let mut sent = Vec::new();
        for _ in 0..SETTLED_FRAMES {
            sent.extend(screen_commands(&presentation_frame(&windows, &mut mode, presenting, false)));
        }
        assert_eq!(sent, [ViewportCommand::Fullscreen(true)], "full screen is asked for once, presenting {presenting}");
        assert_eq!(mode, bound, "a window that is not in full screen yet has not left it, presenting {presenting}");
        windows.root_info(unplaced(true));
        for _ in 0..SETTLED_FRAMES {
            presentation_frame(&windows, &mut mode, presenting, false);
        }
        assert_eq!(mode, bound, "the mode stays in full screen, presenting {presenting}");
        windows.root_info(unplaced(false));
        let mut sent = Vec::new();
        for _ in 0..SETTLED_FRAMES {
            sent.extend(screen_commands(&presentation_frame(&windows, &mut mode, presenting, false)));
        }
        assert_eq!(mode, ScreenMode::Standard, "the bound mode after the exit, presenting {presenting}");
        assert!(!sent.contains(&ViewportCommand::Fullscreen(true)), "the shell does not send the window back: {sent:?}");
        // The next full screen reaches the window: the shell knows that it left.
        mode = ScreenMode::FullScreen;
        let sent = screen_commands(&presentation_frame(&windows, &mut mode, false, false));
        assert_eq!(sent, [ViewportCommand::Fullscreen(true)], "full screen again after the exit, presenting {presenting}");
    }
}

/// A shell on Wayland in full screen, whose window has reported it.
fn in_full_screen_on_wayland() -> (Windows, ScreenMode) {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Linux).backend(Backend::Wayland), Arc::new(FakeSystem::new())));
    windows.root_info(unplaced(true));
    let mut mode = ScreenMode::FullScreen;
    settle(&windows, &mut mode);
    (windows, mode)
}

/// Leaves full screen and chooses it again, with no report from the window between.
fn toggle(windows: &Windows, mode: &mut ScreenMode) {
    for (chosen, sent) in [(ScreenMode::Standard, false), (ScreenMode::FullScreen, true)] {
        *mode = chosen;
        assert_eq!(screen_commands(&frame(windows, mode)), [ViewportCommand::Fullscreen(sent)]);
    }
}

/// Full screen left and chosen again before the window system reports the exit, once or twice, as on Wayland: the late
/// reports are the shell's own exits and change nothing. The window system's own exit after them writes Standard.
#[trial]
fn a_late_report_of_the_shells_own_exit_keeps_full_screen() {
    for toggles in [1, 2] {
        let (windows, mut mode) = in_full_screen_on_wayland();
        for _ in 0..toggles {
            toggle(&windows, &mut mode);
        }
        for _ in 0..toggles {
            for fullscreen in [false, true] {
                windows.root_info(unplaced(fullscreen));
                assert_eq!(screen_commands(&frame(&windows, &mut mode)), [], "a late report sends nothing, after {toggles}");
                assert_eq!(mode, ScreenMode::FullScreen, "the mode chosen last stays, after {toggles}");
            }
        }
        windows.root_info(unplaced(false));
        frame(&windows, &mut mode);
        assert_eq!(mode, ScreenMode::Standard, "the window system's own exit, after {toggles}");
    }
}

/// Full screen left and chosen again at once, and the window system never reports the shell's exit. The exit it does
/// report is its own: the window does not return, so after a wait the mode becomes Standard and the window is sent out
/// of full screen, in case it still answers. The shell asks for the pass that ends the wait.
#[trial]
fn an_os_exit_after_an_unreported_exit_of_the_shell_is_followed_after_a_wait() {
    let (windows, mut mode) = in_full_screen_on_wayland();
    let settled = frame(&windows, &mut mode).root_repaint;
    toggle(&windows, &mut mode);
    settle(&windows, &mut mode);
    windows.root_info(unplaced(false));
    let waiting = frame(&windows, &mut mode);
    assert_eq!((mode, screen_commands(&waiting)), (ScreenMode::FullScreen, vec![]), "the window may be on its way back");
    assert!(waiting.root_repaint < settled, "an idle window wakes to end the wait: {:?}", waiting.root_repaint);
    let mut sent = Vec::new();
    for _ in 0..LATER_FRAMES {
        sent.extend(screen_commands(&frame(&windows, &mut mode)));
        if mode == ScreenMode::Standard {
            break;
        }
    }
    assert_eq!(mode, ScreenMode::Standard, "the window did not return");
    assert_eq!(sent, [ViewportCommand::Fullscreen(false)], "a late answer does not leave the window in full screen");
    mode = ScreenMode::FullScreen;
    assert_eq!(screen_commands(&frame(&windows, &mut mode)), [ViewportCommand::Fullscreen(true)], "full screen again");
    // The window answers late: the request before the wait ended, the exit sent then, and the last request.
    for fullscreen in [true, false, true] {
        windows.root_info(unplaced(fullscreen));
        assert_eq!(screen_commands(&frame(&windows, &mut mode)), [], "a late answer sends nothing");
        assert_eq!(mode, ScreenMode::FullScreen, "the mode chosen last stays");
    }
}

/// A window that stayed in full screen longer than the wait does not report the shell's exit any more, so the window
/// system's own exit is followed at once. An idle window is woken when the wait ends, and rests after it. The exit may
/// still be the shell's, reported very late with a return to full screen after it, so the window is sent out of full
/// screen too.
#[trial]
fn an_unreported_exit_of_the_shell_is_forgotten_in_full_screen() {
    let wait = Duration::from_secs(1);
    let (windows, mut mode) = in_full_screen_on_wayland();
    let settled = frame(&windows, &mut mode).root_repaint;
    assert!(settled > wait, "the window is idle before: {settled:?}");
    toggle(&windows, &mut mode);
    settle(&windows, &mut mode);
    let pending = frame(&windows, &mut mode).root_repaint;
    assert!(pending > wait / 2 && pending < wait, "an idle window wakes when the wait ends: {pending:?}");
    for _ in 0..LATER_FRAMES {
        frame(&windows, &mut mode);
    }
    let after = frame(&windows, &mut mode).root_repaint;
    assert!(after > wait, "nothing is left to wait for: {after:?}");
    windows.root_info(unplaced(false));
    let sent = screen_commands(&frame(&windows, &mut mode));
    assert_eq!(mode, ScreenMode::Standard);
    assert_eq!(sent, [ViewportCommand::Fullscreen(false)], "a very late report does not leave the window in full screen");
    // The window returns, then answers the exit sent above. Full screen chosen between the two stays.
    windows.root_info(unplaced(true));
    assert_eq!(screen_commands(&frame(&windows, &mut mode)), [], "the exit is already sent");
    assert_eq!(mode, ScreenMode::Standard);
    mode = ScreenMode::FullScreen;
    assert_eq!(screen_commands(&frame(&windows, &mut mode)), [ViewportCommand::Fullscreen(true)], "full screen again");
    for fullscreen in [false, true] {
        windows.root_info(unplaced(fullscreen));
        assert_eq!(screen_commands(&frame(&windows, &mut mode)), [], "a late answer sends nothing");
        assert_eq!(mode, ScreenMode::FullScreen, "the mode chosen last stays");
    }
}

/// Full screen left and chosen again, forgotten by the shell, and left and chosen again: the window then reports both
/// exits. The second may be followed by a return to full screen, so the window is sent out of it.
#[trial]
fn a_forgotten_exit_reported_with_a_later_one_does_not_leave_the_window_in_full_screen() {
    let (windows, mut mode) = in_full_screen_on_wayland();
    toggle(&windows, &mut mode);
    for _ in 0..LATER_FRAMES {
        frame(&windows, &mut mode);
    }
    toggle(&windows, &mut mode);
    for fullscreen in [false, true] {
        windows.root_info(unplaced(fullscreen));
        assert_eq!(screen_commands(&frame(&windows, &mut mode)), [], "one exit is expected");
        assert_eq!(mode, ScreenMode::FullScreen);
    }
    windows.root_info(unplaced(false));
    let sent = screen_commands(&frame(&windows, &mut mode));
    assert_eq!((mode, sent), (ScreenMode::Standard, vec![ViewportCommand::Fullscreen(false)]));
}

/// Full screen left and chosen again twice, and both exits forgotten: each late report may be followed by a return, so
/// each one that is not expected sends the window out of full screen.
#[trial]
fn every_forgotten_exit_sends_the_window_out_of_full_screen() {
    let (windows, mut mode) = in_full_screen_on_wayland();
    for _ in 0..2 {
        toggle(&windows, &mut mode);
    }
    for _ in 0..LATER_FRAMES {
        frame(&windows, &mut mode);
    }
    windows.root_info(unplaced(false));
    assert_eq!(screen_commands(&frame(&windows, &mut mode)), [ViewportCommand::Fullscreen(false)], "the first report");
    mode = ScreenMode::FullScreen;
    assert_eq!(screen_commands(&frame(&windows, &mut mode)), [ViewportCommand::Fullscreen(true)]);
    for fullscreen in [true, false, true] {
        windows.root_info(unplaced(fullscreen));
        assert_eq!(screen_commands(&frame(&windows, &mut mode)), [], "one exit is expected");
    }
    windows.root_info(unplaced(false));
    let sent = screen_commands(&frame(&windows, &mut mode));
    assert_eq!((mode, sent), (ScreenMode::Standard, vec![ViewportCommand::Fullscreen(false)]), "the last report");
}

/// Full screen left and chosen again twice. The time to report the exits ends after the window reported the first one
/// and before it returned: the second one, reported after the return, still sends the window out of full screen.
#[trial]
fn an_exit_forgotten_while_the_window_is_on_its_way_back_is_remembered() {
    let (windows, mut mode) = in_full_screen_on_wayland();
    for _ in 0..2 {
        toggle(&windows, &mut mode);
    }
    // Half of the time passes before the first report, and three quarters after it.
    for _ in 0..LATER_FRAMES / 4 {
        frame(&windows, &mut mode);
    }
    windows.root_info(unplaced(false));
    for _ in 0..LATER_FRAMES * 3 / 8 {
        assert_eq!(screen_commands(&frame(&windows, &mut mode)), [], "the window may be on its way back");
    }
    windows.root_info(unplaced(true));
    settle(&windows, &mut mode);
    assert_eq!(mode, ScreenMode::FullScreen, "the window returned in time");
    windows.root_info(unplaced(false));
    let sent = screen_commands(&frame(&windows, &mut mode));
    assert_eq!((mode, sent), (ScreenMode::Standard, vec![ViewportCommand::Fullscreen(false)]));
}

/// The exit sent after a forgotten one is not reported by a window that is already out. The shell stops expecting it
/// while the window is out, so the next full screen starts clean and an exit from it is followed with nothing sent.
#[trial]
fn an_exit_sent_to_a_window_that_is_out_is_not_expected_later() {
    let (windows, mut mode) = in_full_screen_on_wayland();
    toggle(&windows, &mut mode);
    for _ in 0..LATER_FRAMES {
        frame(&windows, &mut mode);
    }
    windows.root_info(unplaced(false));
    assert_eq!(screen_commands(&frame(&windows, &mut mode)), [ViewportCommand::Fullscreen(false)]);
    for _ in 0..LATER_FRAMES {
        frame(&windows, &mut mode);
    }
    mode = ScreenMode::FullScreen;
    frame(&windows, &mut mode);
    windows.root_info(unplaced(true));
    settle(&windows, &mut mode);
    windows.root_info(unplaced(false));
    let sent = screen_commands(&frame(&windows, &mut mode));
    assert_eq!((mode, sent), (ScreenMode::Standard, vec![]));
}

/// A mode chosen or a presentation opened while the shell waits for the window to return is sent to the window, and the
/// end of the wait does not cancel it.
#[trial]
fn full_screen_chosen_during_the_wait_reaches_the_window() {
    for (chosen, presenting) in [(ScreenMode::FullScreenWithMenuBar, false), (ScreenMode::FullScreen, true)] {
        let (windows, mut mode) = in_full_screen_on_wayland();
        toggle(&windows, &mut mode);
        windows.root_info(unplaced(false));
        assert_eq!(screen_commands(&presentation_frame(&windows, &mut mode, false, false)), [], "the shell waits");
        mode = chosen;
        let sent = screen_commands(&presentation_frame(&windows, &mut mode, presenting, false));
        assert_eq!(sent, [ViewportCommand::Fullscreen(true)], "{chosen:?}, presenting {presenting}");
        for _ in 0..LATER_FRAMES {
            assert_eq!(screen_commands(&presentation_frame(&windows, &mut mode, presenting, false)), [], "the choice stays");
        }
        assert_eq!(mode, chosen, "presenting {presenting}");
    }
}

/// The app writes Standard in the pass that first sees the OS exit. The window has no exit left to report, so the next
/// OS exit is followed at once.
#[trial]
fn standard_written_with_an_os_exit_leaves_no_exit_to_wait_for() {
    let (windows, _) = in_full_screen_on_wayland();
    windows.root_info(unplaced(false));
    let mut mode = ScreenMode::Standard;
    settle(&windows, &mut mode);
    mode = ScreenMode::FullScreen;
    frame(&windows, &mut mode);
    windows.root_info(unplaced(true));
    settle(&windows, &mut mode);
    windows.root_info(unplaced(false));
    frame(&windows, &mut mode);
    assert_eq!(mode, ScreenMode::Standard);
}

#[trial]
fn on_windows_a_maximized_window_leaves_maximized_before_full_screen_and_returns_to_it() {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows), Arc::new(FakeSystem::new())));
    windows.root_info(root(false, true));
    let mut mode = ScreenMode::Standard;
    settle(&windows, &mut mode);
    mode = ScreenMode::FullScreen;
    assert_eq!(
        screen_commands(&frame(&windows, &mut mode)),
        [ViewportCommand::Maximized(false), ViewportCommand::Fullscreen(true)],
        "full screen and maximized never overlap, and both go out in one pass"
    );
    windows.root_info(root(true, false));
    settle(&windows, &mut mode);
    mode = ScreenMode::Standard;
    assert_eq!(screen_commands(&frame(&windows, &mut mode)), [ViewportCommand::Fullscreen(false), ViewportCommand::Maximized(true)]);
}

/// The app writes Standard in the pass that first reports the window out of full screen.
#[trial]
fn on_windows_standard_written_as_the_os_leaves_full_screen_still_maximizes_the_window() {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows), Arc::new(FakeSystem::new())));
    windows.root_info(root(false, true));
    let mut mode = ScreenMode::Standard;
    settle(&windows, &mut mode);
    mode = ScreenMode::FullScreen;
    frame(&windows, &mut mode);
    windows.root_info(root(true, false));
    settle(&windows, &mut mode);
    windows.root_info(root(false, false));
    mode = ScreenMode::Standard;
    let sent = screen_commands(&frame(&windows, &mut mode));
    assert!(sent.contains(&ViewportCommand::Maximized(true)), "it was maximized before full screen: {sent:?}");
}

/// A root window over the desktop goes to no full screen, and a mode chosen meanwhile reaches it once it is a window
/// again. Focus blackens what is behind the body of a window, never the desktop.
#[trial]
fn a_root_over_the_desktop_goes_to_full_screen_once_it_is_a_window_again() {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Mac), Arc::new(FakeSystem::new())));
    windows.root_info(root(false, false));
    let fills_window = |out: &Out| {
        let shapes = out.shapes.iter().filter(|(viewport, _)| *viewport == ViewportId::ROOT).flat_map(|(_, shapes)| shapes);
        let filled =
            |shape: &egui::Shape| matches!(shape, egui::Shape::Rect(part) if part.fill.a() > 0 && part.rect.expand(1.0).contains_rect(WINDOW));
        shapes.into_iter().any(filled)
    };
    let mut mode = ScreenMode::Standard;
    settle(&windows, &mut mode);
    WindowHost::of(&windows.ctx).set_root_over_desktop(true);
    mode = ScreenMode::Focus;
    for _ in 0..SETTLED_FRAMES {
        let out = frame(&windows, &mut mode);
        assert_eq!(screen_commands(&out), [], "a window over the desktop stays where the app put it");
        assert!(!fills_window(&out), "nothing covers the desktop");
    }
    WindowHost::of(&windows.ctx).set_root_over_desktop(false);
    let out = frame(&windows, &mut mode);
    assert_eq!(screen_commands(&out), [ViewportCommand::Fullscreen(true)]);
    assert!(fills_window(&out), "a window's Focus mode covers what is behind it");
    windows.root_info(root(true, false));
    assert_eq!(screen_commands(&frame(&windows, &mut mode)), [], "it is sent once");
    // The app takes the window out of full screen itself, writes Standard and goes over the desktop again.
    windows.root_info(root(false, false));
    mode = ScreenMode::Standard;
    WindowHost::of(&windows.ctx).set_root_over_desktop(true);
    settle(&windows, &mut mode);
    mode = ScreenMode::Focus;
    settle(&windows, &mut mode);
    WindowHost::of(&windows.ctx).set_root_over_desktop(false);
    assert_eq!(screen_commands(&frame(&windows, &mut mode)), [ViewportCommand::Fullscreen(true)], "the window had left full screen");
}

/// A presentation page uses the shell's real hold path; rerunning the frame must not repeat its window actions.
fn presentation_frame(windows: &Windows, mode: &mut ScreenMode, shown: bool, rerun: bool) -> Out {
    windows.frame(vec![], vec![], |ui| {
        AppShell::new(WindowKey::main())
            .screen_mode(Bind::bound(&mut *mode))
            .body(|ui, _, _| {
                Text::new("Document").show(ui);
            })
            .page(
                shown,
                CommandScope::APP,
                |_| None,
                |ui, _, _| {
                    Text::new("Slides").show(ui);
                },
            )
            .page_kind(PageKind::Presentation)
            .show(ui, &mut ());
        if rerun && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial reruns the presentation pass");
        }
    })
}

/// The app takes a window in full screen out of it and puts it over the desktop. A mode chosen in the pass that first
/// sees the exit reaches the window once it is a window again; the mode that was on before the exit ends with it.
#[trial]
fn a_mode_chosen_as_the_root_leaves_full_screen_for_the_desktop_waits_for_the_window() {
    for (chosen, kept) in [(ScreenMode::Focus, ScreenMode::Focus), (ScreenMode::FullScreen, ScreenMode::Standard)] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Mac), Arc::new(FakeSystem::new())));
        let host = WindowHost::of(&windows.ctx);
        windows.root_info(root(true, false));
        let mut mode = ScreenMode::FullScreen;
        settle(&windows, &mut mode);
        windows.root_info(root(false, false));
        host.set_root_over_desktop(true);
        mode = chosen;
        for _ in 0..SETTLED_FRAMES {
            assert_eq!(screen_commands(&frame(&windows, &mut mode)), [], "nothing is sent over the desktop");
            assert_eq!(mode, kept, "the bound mode after {chosen:?}");
        }
        host.set_root_over_desktop(false);
        let sent = screen_commands(&frame(&windows, &mut mode));
        let enters = sent.contains(&ViewportCommand::Fullscreen(true));
        assert_eq!(enters, kept.is_full_screen(), "a window again after {chosen:?}: {sent:?}");
    }
}

/// A presentation that opens in the pass that first sees the root out of full screen, over the desktop, was not the one
/// in full screen: it holds full screen once the root is a window again. One that was already open is released, and one
/// that closes in that pass leaves the bound mode as it is.
#[trial]
fn a_presentation_opened_as_the_root_leaves_full_screen_for_the_desktop_keeps_its_hold() {
    for (before, after, full) in [(false, true, true), (true, true, false), (true, false, true)] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Mac), Arc::new(FakeSystem::new())));
        let host = WindowHost::of(&windows.ctx);
        windows.root_info(root(true, false));
        let mut mode = ScreenMode::FullScreen;
        for _ in 0..SETTLED_FRAMES {
            presentation_frame(&windows, &mut mode, before, false);
        }
        windows.root_info(root(false, false));
        host.set_root_over_desktop(true);
        for _ in 0..SETTLED_FRAMES {
            let sent = screen_commands(&presentation_frame(&windows, &mut mode, after, true));
            assert_eq!(sent, [], "nothing is sent over the desktop");
        }
        host.set_root_over_desktop(false);
        let sent = screen_commands(&presentation_frame(&windows, &mut mode, after, true));
        let enters = sent.contains(&ViewportCommand::Fullscreen(true));
        assert_eq!(enters, full, "a window again, with the presentation open {before} and then {after}: {sent:?}");
        assert_eq!(mode, ScreenMode::FullScreen, "a hold does not write the bound mode");
    }
}

/// A page holds full screen without changing the user's mode, restores maximization when hidden, and respects an
/// OS exit until the page is hidden and shown again.
#[trial]
fn a_presentation_page_holds_full_screen_and_hiding_it_restores_the_window() {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows), Arc::new(FakeSystem::new())));
    windows.root_info(root(false, true));
    let mut mode = ScreenMode::Standard;
    for _ in 0..SETTLED_FRAMES {
        presentation_frame(&windows, &mut mode, false, false);
    }
    assert_eq!(
        screen_commands(&presentation_frame(&windows, &mut mode, true, true)),
        [ViewportCommand::Maximized(false), ViewportCommand::Fullscreen(true)],
        "the hold enters full screen once, restoring the maximized window first"
    );
    assert_eq!(mode, ScreenMode::Standard, "the page's hold does not write the bound mode");
    windows.root_info(root(true, false));
    for _ in 0..SETTLED_FRAMES {
        assert!(screen_commands(&presentation_frame(&windows, &mut mode, true, false)).is_empty());
    }
    assert_eq!(
        screen_commands(&presentation_frame(&windows, &mut mode, false, true)),
        [ViewportCommand::Fullscreen(false), ViewportCommand::Maximized(true)],
        "hiding the page leaves full screen before restoring maximization, once across both passes"
    );
    assert_eq!(mode, ScreenMode::Standard);

    windows.root_info(root(false, true));
    for _ in 0..SETTLED_FRAMES {
        presentation_frame(&windows, &mut mode, false, false);
    }
    presentation_frame(&windows, &mut mode, true, false);
    windows.root_info(root(true, false));
    for _ in 0..SETTLED_FRAMES {
        presentation_frame(&windows, &mut mode, true, false);
    }
    windows.root_info(root(false, false));
    for _ in 0..SETTLED_FRAMES {
        let sent = screen_commands(&presentation_frame(&windows, &mut mode, true, true));
        assert!(!sent.contains(&ViewportCommand::Fullscreen(true)), "an OS exit releases the shown page's hold: {sent:?}");
        assert_eq!(mode, ScreenMode::Standard, "an OS exit during the hold keeps the binding");
    }
    presentation_frame(&windows, &mut mode, false, false);
    assert_eq!(
        screen_commands(&presentation_frame(&windows, &mut mode, true, true)),
        [ViewportCommand::Fullscreen(true)],
        "hiding the page ends the release, so showing it can hold full screen again"
    );
    assert_eq!(mode, ScreenMode::Standard);

    mode = ScreenMode::FullScreen;
    windows.root_info(root(true, false));
    for _ in 0..SETTLED_FRAMES {
        presentation_frame(&windows, &mut mode, true, false);
    }
    windows.root_info(root(false, false));
    for _ in 0..SETTLED_FRAMES {
        let sent = screen_commands(&presentation_frame(&windows, &mut mode, true, true));
        assert!(!sent.contains(&ViewportCommand::Fullscreen(true)), "a full-screen binding cannot override the released hold: {sent:?}");
        assert_eq!(mode, ScreenMode::FullScreen, "releasing the hold preserves the full-screen binding");
    }
    assert_eq!(
        screen_commands(&presentation_frame(&windows, &mut mode, false, true)),
        [ViewportCommand::Fullscreen(true)],
        "ending the released hold restores the bound full-screen mode"
    );
    assert_eq!(mode, ScreenMode::FullScreen);
}

/// An application command on F, and a momentary command whose held F12 makes the `trialHeld` scope's keys work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "trialKeys")]
enum TrialKeys {
    #[command(label = "App F", default = "F")]
    AppF,
    #[command(label = "Hold", kind = "momentary", default = "F12", holds = "trialHeld")]
    Hold,
}

/// The command F runs while F12 is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "trialHeld", scope = "trialHeld")]
enum HeldKeys {
    #[command(label = "Next", default = "F")]
    Next,
}

/// One frame of a shell over a plain body, with nothing focused, its mode bound to `mode`; the ids of the commands
/// that reached the application since the last frame.
fn keyed(frames: &mut Frames, mode: &mut ScreenMode, events: Vec<Event>) -> Vec<String> {
    frames.frame(events, |ui| {
        AppShell::new(WindowKey::main())
            .screen_mode(Bind::bound(&mut *mode))
            .body(|ui, _, _| {
                Text::new("Document").show(ui);
            })
            .show(ui, &mut ());
    });
    take_output(&frames.ctx).fired.into_iter().map(|fired| fired.command.id).collect()
}

fn key(key: Key, pressed: bool) -> Event {
    Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }
}

/// Presses and releases `pressed`, then settles; the commands that reached the application.
fn tap(frames: &mut Frames, mode: &mut ScreenMode, pressed: Key) -> Vec<String> {
    let mut fired = keyed(frames, mode, vec![key(pressed, true)]);
    fired.extend(keyed(frames, mode, vec![key(pressed, false)]));
    for _ in 0..SETTLED_FRAMES {
        fired.extend(keyed(frames, mode, vec![]));
    }
    fired
}

/// With nothing focused, a key both the window and the application bind runs the window's command: the shell's root
/// takes the keys.
#[trial]
fn a_window_command_takes_its_key_with_nothing_focused() {
    let mut frames = Frames::new();
    let mut mode = ScreenMode::Standard;
    for _ in 0..SETTLED_FRAMES {
        keyed(&mut frames, &mut mode, vec![]);
    }
    let fired = tap(&mut frames, &mut mode, Key::F);
    assert_eq!(mode, ScreenMode::FullScreenWithMenuBar, "F cycles the screen mode");
    assert!(!fired.iter().any(|id| id == TrialKeys::AppF.id()), "the application's F does not run: {fired:?}");
}

/// While a momentary command's key is held, its scope's keys come before the window's; once it is up, the window's
/// key runs again.
#[trial]
fn a_held_keys_scope_takes_its_keys_before_the_window() {
    let mut frames = Frames::new();
    let mut mode = ScreenMode::Standard;
    for _ in 0..SETTLED_FRAMES {
        keyed(&mut frames, &mut mode, vec![]);
    }
    keyed(&mut frames, &mut mode, vec![key(Key::F12, true)]);
    let fired = tap(&mut frames, &mut mode, Key::F);
    assert_eq!(mode, ScreenMode::Standard, "F with F12 held leaves the screen mode");
    assert_eq!(fired.iter().filter(|id| *id == HeldKeys::Next.id()).count(), 1, "and runs the held scope's command: {fired:?}");
    keyed(&mut frames, &mut mode, vec![key(Key::F12, false)]);
    let fired = tap(&mut frames, &mut mode, Key::F);
    assert_eq!(mode, ScreenMode::FullScreenWithMenuBar, "F with F12 up cycles the screen mode");
    assert!(!fired.iter().any(|id| id == HeldKeys::Next.id()), "{fired:?}");
}

/// What one frame of the Focus trial's shell laid out: the body, the screen bar and the drop-down slot when shown.
#[derive(Clone, Copy, Debug)]
struct Laid {
    body: Rect,
    screen: Option<Rect>,
    drops: Option<Rect>,
    revealed: bool,
    dropped: bool,
}

impl Default for Laid {
    fn default() -> Self {
        Self { body: Rect::NOTHING, screen: None, drops: None, revealed: false, dropped: false }
    }
}

/// One frame with `events` of a document shell with a screen bar and a drop-down slot, its mode bound to `mode` and
/// its drop-down flag to `dropped`; with `rerun` the frame runs a second pass. Returns the last pass's layout and the
/// number of passes.
fn focus_frame(frames: &mut Frames, mode: &mut ScreenMode, dropped: &mut bool, events: Vec<Event>, rerun: bool) -> (Laid, usize) {
    let mut laid = Laid::default();
    let passes = frames.frame(events, |ui| {
        let out = AppShell::new(WindowKey::main())
            .mode_set(ScreenModeSet::Document)
            .screen_mode(Bind::bound(&mut *mode))
            .dropped(Bind::bound(&mut *dropped))
            .top(
                Slot::new("screen").screen_bar(),
                |_| None,
                |ui, _, _: &mut ()| {
                    Text::new("Screen").show(ui);
                },
            )
            .top(
                Slot::new("ribbon").drops(),
                |_| None,
                |ui, _, _: &mut ()| {
                    Text::new("Ribbon").show(ui);
                },
            )
            .body(|ui, _, _| {
                Text::new("Document").show(ui);
            })
            .show(ui, &mut ());
        let rect_of = |key: &str| out.regions.slots.iter().find(|(shown, _)| *shown == key).map(|(_, rect)| *rect);
        laid = Laid { body: out.regions.body, screen: rect_of("screen"), drops: rect_of("ribbon"), revealed: out.revealed, dropped: out.dropped };
        if rerun && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial reruns the pass");
        }
    });
    (laid, passes)
}

fn focus_settle(frames: &mut Frames, mode: &mut ScreenMode, dropped: &mut bool) -> Laid {
    let mut laid = Laid::default();
    for _ in 0..SETTLED_FRAMES {
        laid = focus_frame(frames, mode, dropped, vec![], false).0;
    }
    laid
}

/// A press at `at` whose press frame runs two passes, then the release and a settle; the layout after it.
fn press_at(frames: &mut Frames, mode: &mut ScreenMode, dropped: &mut bool, at: Pos2) -> Laid {
    focus_frame(frames, mode, dropped, vec![moved(at)], false);
    let (_, passes) = focus_frame(frames, mode, dropped, vec![press(at)], true);
    assert_eq!(passes, 2, "the press frame ran a second pass");
    focus_frame(frames, mode, dropped, vec![release(at)], false);
    focus_settle(frames, mode, dropped)
}

/// Focus shows the screen bar above the body and takes its room; the drop-down slot shows while `dropped` is set and
/// covers the body, leaving its rect as it is. A press in the slot keeps it; one press in the body clears the flag,
/// whose frame's second pass, with no press of its own, leaves it cleared. A mode change clears it too. Neither slot
/// counts as a reveal.
#[trial]
fn focus_shows_the_screen_bar_and_a_dropped_slot_covers_the_body_until_a_press_in_it() {
    let mut frames = Frames::new();
    let (mut mode, mut dropped) = (ScreenMode::Standard, false);
    let standard = focus_settle(&mut frames, &mut mode, &mut dropped);
    assert_eq!((standard.screen, standard.drops), (None, None), "Standard shows neither slot");

    mode = ScreenMode::Focus;
    let focus = focus_settle(&mut frames, &mut mode, &mut dropped);
    let screen = focus.screen.expect("Focus shows the screen bar");
    assert_eq!(screen.top(), standard.body.top(), "the screen bar lies at the window's top");
    assert_eq!(focus.body.top(), screen.bottom(), "the body is laid out below the screen bar");
    assert_eq!((focus.drops, focus.revealed, focus.dropped), (None, false, false), "the drop-down slot waits for its flag");

    dropped = true;
    let shown = focus_settle(&mut frames, &mut mode, &mut dropped);
    let drops = shown.drops.expect("the drop-down slot shows while its flag is set");
    assert_eq!(shown.body, focus.body, "the drop-down slot covers the body and leaves its rect");
    assert!(drops.intersects(shown.body) && drops.top() >= screen.bottom(), "it lies over the body, below the bar: {drops:?}");
    assert!(shown.dropped && !shown.revealed, "the shell reports the slot, and it is no reveal");

    let kept = press_at(&mut frames, &mut mode, &mut dropped, drops.center());
    assert!(dropped && kept.drops.is_some(), "a press in the drop-down slot is the slot's own");

    let below = Pos2::new(shown.body.center().x, shown.body.bottom() - 10.0);
    assert!(!drops.contains(below), "the trial presses in the body, clear of the slot");
    let cleared = press_at(&mut frames, &mut mode, &mut dropped, below);
    assert!(!dropped, "a press in the body clears the flag");
    assert_eq!((cleared.drops, cleared.dropped), (None, false), "and the slot folds away");
    assert_eq!(cleared.body, focus.body, "the body keeps its rect");

    dropped = true;
    assert!(focus_settle(&mut frames, &mut mode, &mut dropped).drops.is_some(), "the slot shows again");
    mode = ScreenMode::Immersive;
    let immersive = focus_settle(&mut frames, &mut mode, &mut dropped);
    assert!(!dropped, "a mode change clears the flag");
    assert!(immersive.screen.is_some() && immersive.drops.is_none(), "Immersive keeps the screen bar: {immersive:?}");
}

/// One frame with `events` of a shell whose screen mode is bound to `mode` and cycles within `set`; with `rerun` the
/// frame runs a second pass.
fn cycled(windows: &Windows, mode: &mut ScreenMode, set: ScreenModeSet, events: Vec<Event>, rerun: bool) -> Out {
    windows.frame(events, vec![], |ui| {
        AppShell::new(WindowKey::main())
            .mode_set(set)
            .screen_mode(Bind::bound(&mut *mode))
            .body(|ui, _, _| {
                Text::new("Document").show(ui);
            })
            .show(ui, &mut ());
        if rerun && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial reruns the pass");
        }
    })
}

/// Presses and releases F with nothing focused, the press frame running two passes, then settles; the full screen
/// and maximize commands those frames sent.
fn press_f(windows: &Windows, mode: &mut ScreenMode, set: ScreenModeSet) -> Vec<ViewportCommand> {
    let mut sent = screen_commands(&cycled(windows, mode, set, vec![key(Key::F, true)], true));
    sent.extend(screen_commands(&cycled(windows, mode, set, vec![key(Key::F, false)], false)));
    for _ in 0..SETTLED_FRAMES {
        sent.extend(screen_commands(&cycled(windows, mode, set, vec![], false)));
    }
    sent
}

/// F steps once per press through the shell's mode set and wraps: `Document` cycles Standard, Full Screen With Menu
/// Bar, Focus, Immersive and back, `Panels` reaches Full Screen, and a mode outside the set steps to Standard. Entering
/// Focus from Standard sends one full screen command; Focus to Immersive sends none.
#[trial]
fn the_cycle_follows_the_window_mode_set() {
    let windows = Windows::new();
    windows.root_info(root(false, false));
    let mut mode = ScreenMode::Standard;
    for _ in 0..SETTLED_FRAMES {
        cycled(&windows, &mut mode, ScreenModeSet::Document, vec![], false);
    }
    let mut seen = Vec::new();
    for _ in 0..4 {
        press_f(&windows, &mut mode, ScreenModeSet::Document);
        seen.push(mode);
    }
    assert_eq!(
        seen,
        [ScreenMode::FullScreenWithMenuBar, ScreenMode::Focus, ScreenMode::Immersive, ScreenMode::Standard],
        "F steps once per press through the Document set and wraps"
    );

    press_f(&windows, &mut mode, ScreenModeSet::Panels);
    press_f(&windows, &mut mode, ScreenModeSet::Panels);
    assert_eq!(mode, ScreenMode::FullScreen, "the Panels set reaches Full Screen");
    press_f(&windows, &mut mode, ScreenModeSet::Document);
    assert_eq!(mode, ScreenMode::Standard, "a mode outside the Document set steps to Standard");

    for _ in 0..SETTLED_FRAMES {
        cycled(&windows, &mut mode, ScreenModeSet::Document, vec![], false);
    }
    mode = ScreenMode::Focus;
    assert_eq!(
        screen_commands(&cycled(&windows, &mut mode, ScreenModeSet::Document, vec![], false)),
        [ViewportCommand::Fullscreen(true)],
        "Standard to Focus sends one full screen command"
    );
    windows.root_info(root(true, false));
    for _ in 0..SETTLED_FRAMES {
        cycled(&windows, &mut mode, ScreenModeSet::Document, vec![], false);
    }
    let sent = press_f(&windows, &mut mode, ScreenModeSet::Document);
    assert_eq!(mode, ScreenMode::Immersive, "F in Focus gives Immersive");
    assert!(sent.is_empty(), "Focus to Immersive stays in full screen and sends nothing: {sent:?}");
}
