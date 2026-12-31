//! The root's follow-the-system choices: the interface scale follows the OS's text scale (`RootEnv::system_scale`)
//! beside contrast's and motion's `System`, and counts the text size once where an X11 window's scale carries it.

use craft_behavior::MotionMode;
use craft_host::target::{Backend, Caps, Os, Runtime, ShellInfo};
use craft_theme::{Contrast, ContrastChoice, MotionChoice};
use craft_ui::runtime::env::{RootEnv, Scale};
use craft_ui::testing::input::key_press;
use craft_ui::testing::style::{report_os_contrast, report_os_reduced_motion, report_os_text_in_window, report_os_text_scale};
use craft_ui::testing::{Frames, install_spec, trial};
use egui::{Key, Modifiers};

/// The shell of a native X11 window on Linux, on whatever platform the trials run.
fn linux_x11() -> ShellInfo {
    ShellInfo::default().os(Os::Linux).runtime(Runtime::Native).backend(Backend::X11).caps(Caps::native(Os::Linux))
}

/// Frames whose root window is on `shell`.
fn frames_on(shell: ShellInfo) -> Frames {
    let frames = Frames::uninstalled();
    let mut spec = install_spec();
    spec.shell_info = shell;
    craft_ui::install(&frames.ctx, spec).expect("the runtime installs once");
    frames
}

/// A root that leaves contrast, motion and scale to the system.
fn following() -> RootEnv {
    let mut env = RootEnv::new().contrast(ContrastChoice::System).system_scale();
    env.motion = MotionChoice::System;
    env
}

/// Production LoopCraft's `scale_contrast_and_motion_follow_the_system_unless_set_in_settings` (c4e01b3): what the
/// system says applies, a scale set in settings wins and following again hands it back, a text scale outside what the
/// interface follows is held at its edge, and a reader with nothing to say leaves 100%.
#[trial]
fn scale_contrast_and_motion_follow_the_system_unless_set() {
    let mut frames = Frames::new();
    frames.root(following());
    frames.idle(1, |_| {});
    assert_eq!(frames.ctx.zoom_factor(), 1.0, "no text scale from the system is 100%");

    report_os_text_scale(&frames.ctx, Some(1.25));
    report_os_contrast(&frames.ctx, Contrast::High);
    report_os_reduced_motion(&frames.ctx, true);
    frames.idle(1, |_| {});
    assert_eq!(frames.ctx.zoom_factor(), 1.25, "the interface follows the system's text scale");
    let resolved = following().resolved(&frames.ctx);
    assert_eq!((resolved.contrast, resolved.motion), (Contrast::High, MotionMode::Reduced));

    frames.root(following().scale(Scale::new(1.0)));
    frames.idle(1, |_| {});
    assert_eq!(frames.ctx.zoom_factor(), 1.0, "a scale set in settings wins");
    frames.root(following());
    frames.idle(1, |_| {});
    assert_eq!(frames.ctx.zoom_factor(), 1.25, "following again takes the system's back");

    report_os_text_scale(&frames.ctx, Some(4.0));
    frames.idle(1, |_| {});
    let held = frames.ctx.zoom_factor();
    assert!(held > 1.25 && held < 4.0, "a text scale past the largest followed is held at it: {held}");
    report_os_text_scale(&frames.ctx, Some(0.1));
    frames.idle(1, |_| {});
    let held = frames.ctx.zoom_factor();
    assert!(held > 0.1 && held < 1.0, "a text scale under the smallest followed is held at it: {held}");

    report_os_text_scale(&frames.ctx, None);
    frames.idle(1, |_| {});
    assert_eq!(frames.ctx.zoom_factor(), 1.0, "the system saying nothing is 100%");
}

/// Production's `where_the_window_carries_the_text_size_it_counts_once_and_a_set_scale_holds_through_a_change` and
/// `the_settle_wait_starts_again_for_each_new_candidate_base`: on X11 under GNOME or Cinnamon the window's own scale
/// already carries the text size. Following counts it once; a set 100% is the display's own scale, and holds while the
/// window hears of a new text size before the reader does; a window scale that disagrees with the reader for ten
/// seconds is a new display scale, and each new candidate starts that wait again.
#[trial]
fn where_an_x11_window_carries_the_text_size_it_counts_once_and_a_set_scale_holds_through_a_change() {
    let mut frames = frames_on(linux_x11());
    report_os_text_in_window(&frames.ctx, true);
    report_os_text_scale(&frames.ctx, Some(2.0));
    // A display at its own scale, the window's scale carrying the 200% text size.
    frames.pixels_per_point(2.0);
    frames.root(following());
    frames.idle(2, |_| {});
    assert_eq!(frames.ctx.pixels_per_point(), 2.0, "the text size shows once, not squared");

    frames.root(RootEnv::new().scale(Scale::new(1.0)));
    frames.idle(1, |_| {});
    assert_eq!(frames.ctx.pixels_per_point(), 1.0, "a set 100% is the display's own scale");

    // The text size doubles: the window hears of it first.
    frames.pixels_per_point(4.0);
    frames.idle(1, |_| {});
    assert_eq!(frames.ctx.pixels_per_point(), 1.0, "a set 100% holds while the reader has not heard yet");
    report_os_text_scale(&frames.ctx, Some(4.0));
    frames.idle(1, |_| {});
    assert_eq!(frames.ctx.pixels_per_point(), 1.0, "and once it has");

    // The display's scale doubles, the text size as it was: until the settle it is taken for a text size.
    frames.pixels_per_point(8.0);
    frames.idle(1, |_| {});
    assert_eq!(frames.ctx.pixels_per_point(), 1.0, "a disagreement is a text size the reader has not heard of yet");
    assert!(frames.repaint_delay().is_some(), "the settle ends without waiting for input");
    frames.advance(9.0);
    // Another candidate restarts the wait.
    frames.pixels_per_point(12.0);
    frames.idle(1, |_| {});
    frames.advance(9.0);
    frames.idle(1, |_| {});
    assert_eq!(frames.ctx.pixels_per_point(), 1.0, "the wait started again with the new candidate");
    frames.advance(2.0);
    frames.idle(1, |_| {});
    assert!(frames.ctx.pixels_per_point() > 1.0, "settled, the window's new scale is the display's: {}", frames.ctx.pixels_per_point());

    // Following goes up to the largest scale followed.
    frames.pixels_per_point(3.0 * 2.5);
    report_os_text_scale(&frames.ctx, Some(2.5));
    frames.root(following());
    frames.idle(2, |_| {});
    assert_eq!(frames.ctx.zoom_factor(), 1.0, "a 250% text size the window carries shows once");
}

/// A scale set over the window's own (`RootEnv::scale_over_window`) multiplies it with the text size it carries, so an
/// X11 window under GNOME or Cinnamon keeps the size it has without a reader. It holds through a change of the text size
/// and of the display's scale, and wakes for no settle. The window's scale is followed meanwhile: a set scale taken up
/// later is over the display's scale of that time.
#[trial]
fn a_scale_over_the_window_keeps_the_text_size_an_x11_window_carries() {
    let mut frames = frames_on(linux_x11());
    report_os_text_in_window(&frames.ctx, true);
    report_os_text_scale(&frames.ctx, Some(1.25));
    // A display at its own scale, the window's scale carrying the 125% text size.
    frames.pixels_per_point(1.25);
    frames.root(RootEnv::new().scale_over_window(Scale::new(1.0)));
    frames.idle(2, |_| {});
    assert_eq!(frames.ctx.zoom_factor(), 1.0, "100% of the window's own scale");

    frames.root(RootEnv::new().scale_over_window(Scale::new(1.5)));
    frames.idle(1, |_| {});
    assert_eq!(frames.ctx.zoom_factor(), 1.5, "150% of the window's own scale");

    // The text size grows: the window hears of it first.
    frames.pixels_per_point(1.5);
    frames.idle(1, |_| {});
    assert_eq!(frames.ctx.zoom_factor(), 1.5, "the interface grows with the window");
    report_os_text_scale(&frames.ctx, Some(1.5));
    frames.idle(1, |_| {});
    assert_eq!(frames.ctx.zoom_factor(), 1.5, "and does not change again once the reader has heard");

    // The display's scale doubles.
    frames.pixels_per_point(3.0);
    frames.idle(2, |_| {});
    assert_eq!(frames.ctx.zoom_factor(), 1.5, "a new display scale changes nothing either");
    assert_eq!(frames.repaint_delay(), None, "nothing shown waits for the settle");
    frames.advance(11.0);
    frames.root(RootEnv::new().scale(Scale::new(1.0)));
    frames.idle(2, |_| {});
    assert_eq!(frames.ctx.pixels_per_point(), 2.0, "a set 100% is the display's new scale, already settled");
}

/// A window's scale carries the text size only on native X11 on Linux, and there only where the reader says so:
/// everywhere else the interface follows the text size over the window's own scale.
#[trial]
fn where_a_window_does_not_carry_the_text_size_it_applies_over_the_windows_scale() {
    for (name, shell, reported) in [
        ("X11, not reported", linux_x11(), false),
        ("Wayland", linux_x11().backend(Backend::Wayland), true),
        ("macOS", linux_x11().os(Os::Mac).caps(Caps::native(Os::Mac)), true),
        ("Windows", linux_x11().os(Os::Windows).caps(Caps::native(Os::Windows)), true),
        ("web", linux_x11().runtime(Runtime::Web).caps(Caps::web()), true),
    ] {
        let mut frames = frames_on(shell);
        report_os_text_in_window(&frames.ctx, reported);
        report_os_text_scale(&frames.ctx, Some(2.0));
        frames.pixels_per_point(2.0);
        frames.root(following());
        frames.idle(2, |_| {});
        assert_eq!(frames.ctx.zoom_factor(), 2.0, "{name}: the text size applies over the window's own scale");
        for set in [RootEnv::new().scale(Scale::new(1.5)), RootEnv::new().scale_over_window(Scale::new(1.5))] {
            let choice = set.scale_choice;
            frames.root(set);
            frames.idle(1, |_| {});
            assert_eq!(frames.ctx.zoom_factor(), 1.5, "{name}, {choice:?}: a scale that is set is over the window's own");
        }
    }
}

/// Production's `a_frame_is_drawn_from_one_answer_of_the_system_and_the_zoom_keys_are_left_alone`, the keys' half:
/// the interface scale is the root's, so egui's own zoom chords change nothing.
#[trial]
fn egui_zoom_keys_leave_the_interface_scale_alone() {
    let mut frames = Frames::new();
    report_os_text_scale(&frames.ctx, Some(1.25));
    frames.root(following());
    frames.idle(1, |_| {});
    let zoom = frames.ctx.zoom_factor();
    for key in [Key::Plus, Key::Equals, Key::Minus, Key::Num0] {
        frames.frame(vec![key_press(key, Modifiers::COMMAND)], |_| {});
        frames.idle(1, |_| {});
        assert_eq!(frames.ctx.zoom_factor(), zoom, "{key:?}");
    }
}
