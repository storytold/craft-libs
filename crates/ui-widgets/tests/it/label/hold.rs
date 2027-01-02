//! The pointer hold of a label scrub, against a fake system pointer that obeys the frames' `CursorPosition` and
//! `CursorGrab` commands as each platform does: X11 reports the put-back as a move of its own, Windows folds it into the
//! next move, and macOS and Wayland lock the pointer and report raw motion.

use super::START;
use super::kit::{Dial, Field, Seen};
use craft_host::target::{Backend, Os, ShellInfo};
use craft_ui::contract::{Props as _, Show as _, ShowContainer as _, SideLabel};
use craft_ui::runtime::InstallSpec;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::windows::NoWindows;
use craft_ui::testing::{Frames, trial};
use egui::{Context, CursorGrab, CursorIcon, Event, FullOutput, Pos2, Rect, Ui, Vec2, ViewportCommand};
use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};

/// How far the hand moves the mouse in one frame of a scrub: past the press slop, so the first move starts the drag.
const STEP: Vec2 = Vec2::new(40.0, 0.0);
/// The row the scrubbing field fills.
const ROW: Rect = Rect { min: Pos2::new(10.0, 10.0), max: Pos2::new(310.0, 40.0) };
/// The frames' own window, wider than the travel of the trials that do not run past its edge.
const WINDOW: Vec2 = Vec2::new(800.0, 600.0);
/// How far a system pointer may be from a point and still count as there: the system rounds to whole pixels.
const REACH: f32 = 1.0;
/// How far two values may differ and still count as the same.
const SAME: f64 = 0.01;

/// The platform the fake system pointer acts as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Platform {
    X11,
    Windows,
    Wayland,
    Mac,
}

impl Platform {
    fn shell(self) -> ShellInfo {
        match self {
            Platform::Mac => ShellInfo::default().os(Os::Mac),
            Platform::X11 => ShellInfo::default().os(Os::Linux).backend(Backend::X11),
            Platform::Windows => ShellInfo::default().os(Os::Windows),
            Platform::Wayland => ShellInfo::default().os(Os::Linux).backend(Backend::Wayland),
        }
    }
}

/// Keeps the viewport commands every frame sends, for the fake system to obey.
struct Sent(Arc<Mutex<Vec<ViewportCommand>>>);

impl egui::Plugin for Sent {
    fn debug_name(&self) -> &'static str {
        "trial.pointer_hold.sent"
    }

    fn output_hook(&mut self, _: &Context, output: &mut FullOutput) {
        if let Ok(mut sent) = self.0.lock() {
            sent.extend(output.viewport_output.values().flat_map(|viewport| viewport.commands.iter().cloned()));
        }
    }
}

/// Frames on `platform`, with the system pointer the frames' input comes from.
struct FakeSystem {
    platform: Platform,
    frames: Frames,
    sent: Arc<Mutex<Vec<ViewportCommand>>>,
    /// Where the system shows the pointer.
    pointer: Pos2,
    /// The pointer is locked: it stays where it is and the system reports raw motion only.
    locked: bool,
    /// A put-back X11 reports as a move in the next frame's input.
    reported: Option<Pos2>,
    /// Where the system pointer was after each move of the hand, before any put-back.
    trail: Vec<Pos2>,
    /// Every place a `CursorPosition` put the pointer.
    placed: Vec<Pos2>,
    /// Where the pointer was when its lock ended.
    let_go_at: Option<Pos2>,
    /// How far short of its target a `CursorPosition` places the pointer: a screen edge clamps it.
    clamp: Vec2,
    /// The system ignores `CursorPosition`, as a refused warp or a headless run does.
    refuses: bool,
    /// The system runs headless, as test frames do: it reports absolute moves only, with no raw motion, and ignores
    /// `CursorPosition` and `CursorGrab`.
    headless: bool,
}

impl FakeSystem {
    fn new(platform: Platform, window: Vec2) -> Self {
        let mut frames = Frames::uninstalled();
        let installed = craft_ui::install(&frames.ctx, InstallSpec::new(platform.shell(), Arc::new(NoWindows)));
        assert!(installed.is_ok(), "the context takes the runtime once");
        frames.window(window);
        let sent = Arc::new(Mutex::new(Vec::new()));
        frames.ctx.add_plugin(Sent(sent.clone()));
        FakeSystem {
            platform,
            frames,
            sent,
            pointer: Pos2::ZERO,
            locked: false,
            reported: None,
            trail: Vec::new(),
            placed: Vec::new(),
            let_go_at: None,
            clamp: Vec2::ZERO,
            refuses: false,
            headless: false,
        }
    }

    /// One frame with `events` after what the system reports of its own; then the system obeys the frame's commands.
    /// Returns the frame's passes.
    fn frame(&mut self, mut events: Vec<Event>, ui: impl FnMut(&mut Ui)) -> usize {
        if let Some(at) = self.reported.take() {
            events.insert(0, moved(at));
        }
        let passes = self.frames.frame(events, ui);
        let sent = self.sent.lock().map(|mut sent| std::mem::take(&mut *sent)).unwrap_or_default();
        for command in sent {
            match command {
                ViewportCommand::CursorPosition(_) | ViewportCommand::CursorGrab(_) if self.headless => {}
                ViewportCommand::CursorPosition(_) if self.refuses => {}
                ViewportCommand::CursorPosition(to) => {
                    // Wayland moves a locked pointer only by such a hint, which is why the hold sends it before the
                    // lock ends.
                    let to = to + self.clamp;
                    self.pointer = to;
                    self.placed.push(to);
                    if self.platform == Platform::X11 {
                        self.reported = Some(to);
                    }
                }
                ViewportCommand::CursorGrab(grab) => {
                    self.locked = grab == CursorGrab::Locked;
                    if !self.locked {
                        self.let_go_at = Some(self.pointer);
                    }
                }
                _ => {}
            }
        }
        passes
    }

    /// The hand moves the mouse by `by`: raw motion always, and the pointer with it unless it is locked. A headless
    /// system moves the pointer alone.
    fn move_by(&mut self, by: Vec2, ui: impl FnMut(&mut Ui)) -> usize {
        if self.headless {
            self.pointer += by;
            self.trail.push(self.pointer);
            return self.frame(vec![moved(self.pointer)], ui);
        }
        let mut events = vec![Event::MouseMoved(by)];
        if !self.locked {
            self.pointer += by;
            events.push(moved(self.pointer));
        }
        self.trail.push(self.pointer);
        self.frame(events, ui)
    }
}

/// What one scrub showed.
struct Scrubbed {
    /// Where the press began.
    from: Pos2,
    /// The value after each move.
    values: Vec<f64>,
    /// Whether the pointer was hidden after each move.
    hidden: Vec<bool>,
    /// Whether the pointer was locked after each move.
    locked: Vec<bool>,
    /// The passes of each move's frame.
    passes: Vec<usize>,
    /// The value the release left.
    released: f64,
    /// The pointer shows again in the frame after the release.
    shown_after: bool,
    /// Where the system pointer ended, and whether it is still locked.
    end: Pos2,
    still_locked: bool,
    trail: Vec<Pos2>,
    placed: Vec<Pos2>,
    let_go_at: Option<Pos2>,
}

impl Scrubbed {
    /// The furthest the system pointer got from the press point.
    fn farthest(&self) -> f32 {
        self.trail.iter().map(|at| at.distance(self.from)).fold(0.0, f32::max)
    }
}

/// A scrub of a holding dial's label on `platform` in a window of `window`: hover, press, `steps` moves of `STEP`,
/// release, and one frame after it. With `rerun`, every move after the second runs a second pass in its frame.
fn scrub(platform: Platform, window: Vec2, steps: u16, rerun: bool) -> Scrubbed {
    scrub_clamped(platform, window, steps, rerun, Vec2::ZERO)
}

/// [`scrub`] on a system whose put-backs land `clamp` off their target.
fn scrub_clamped(platform: Platform, window: Vec2, steps: u16, rerun: bool, clamp: Vec2) -> Scrubbed {
    let mut system = FakeSystem::new(platform, window);
    system.clamp = clamp;
    scrub_on(system, &vec![STEP; usize::from(steps)], rerun)
}

/// A scrub on `system` whose hand makes `moves`, one a frame.
fn scrub_on(mut system: FakeSystem, moves: &[Vec2], rerun: bool) -> Scrubbed {
    let side = SideLabel::new().scrub(true);
    let seen = RefCell::new(Seen::default());
    let again = Cell::new(false);
    let mut value = START;
    let show = |ui: &mut Ui, value: &mut f64| {
        Field::new("Opacity", side.clone()).id_salt("hold").show_at(ui, ROW, |ui, _| {
            Dial::new(value, &seen).holding().show(ui);
        });
        if again.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs a second pass in the frame");
        }
    };
    for _ in 0..3 {
        system.frame(Vec::new(), |ui| show(ui, &mut value));
    }
    let label = seen.borrow().label.clone().map(|label| label.rect.center());
    let from = label.unwrap_or_else(|| panic!("the dial ran inside a label scope"));
    system.pointer = from;
    system.frame(vec![moved(from)], |ui| show(ui, &mut value));
    system.frame(vec![press(from)], |ui| show(ui, &mut value));
    let (mut values, mut hidden, mut locked, mut passes) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (step, by) in moves.iter().enumerate() {
        again.set(rerun && step >= 2);
        passes.push(system.move_by(*by, |ui| show(ui, &mut value)));
        values.push(value);
        hidden.push(system.frames.cursor_icon() == CursorIcon::None);
        locked.push(system.locked);
    }
    again.set(false);
    let at = system.pointer;
    system.frame(vec![release(at)], |ui| show(ui, &mut value));
    let released = value;
    system.frame(Vec::new(), |ui| show(ui, &mut value));
    Scrubbed {
        from,
        values,
        hidden,
        locked,
        passes,
        released,
        shown_after: system.frames.cursor_icon() != CursorIcon::None,
        end: system.pointer,
        still_locked: system.locked,
        trail: system.trail,
        placed: system.placed,
        let_go_at: system.let_go_at,
    }
}

/// The value a scrub of `steps` moves reaches when every move counts once.
fn carried(steps: u16) -> f64 {
    START + f64::from(STEP.x) * f64::from(steps)
}

/// X11 puts the pointer back after each frame and reports that move among the hand's: it is no motion, the pointer
/// never gets more than one move from the press point, and it ends there. A second pass of a frame adds no motion.
#[trial]
fn a_put_back_pointer_never_reaches_the_edge_and_comes_back_where_the_press_began() {
    let steps = 8;
    let run = scrub(Platform::X11, WINDOW, steps, true);
    assert!(run.passes[2..].iter().all(|&passes| passes > 1), "the trial's later moves run a second pass: {:?}", run.passes);
    assert!(run.hidden.iter().all(|&hidden| hidden), "the pointer is hidden while the scrub runs: {:?}", run.hidden);
    assert!(run.farthest() <= STEP.length() + REACH, "the system pointer stays within one move of the press point: {:?}", run.trail);
    assert!(!run.placed.is_empty(), "the hold puts the pointer back");
    assert!(run.placed.iter().all(|at| at.distance(run.from) <= REACH), "every put-back goes to the press point: {:?} vs {:?}", run.placed, run.from);
    assert!(run.end.distance(run.from) <= REACH, "the pointer ends where the press began: {:?} vs {:?}", run.end, run.from);
    assert!((run.released - carried(steps)).abs() < SAME, "every move counts once, the put-backs and second passes none: {}", run.released);
    assert!(run.shown_after, "the pointer shows again after the release");
}

/// Windows folds the put-back into the next move it reports, read from where it put the pointer: every move counts from
/// the press, none twice and none lost.
#[trial]
fn a_folded_put_back_counts_every_move_from_the_press() {
    let steps = 6;
    let run = scrub(Platform::Windows, WINDOW, steps, false);
    assert!(!run.placed.is_empty(), "the hold puts the pointer back");
    assert!(run.farthest() <= STEP.length() + REACH, "the system pointer stays within one move of the press point: {:?}", run.trail);
    assert!((run.released - carried(steps)).abs() < SAME, "the scrub's travel is the hand's: {} after {steps} moves", run.released);
    assert!(run.end.distance(run.from) <= REACH, "the pointer ends where the press began: {:?} vs {:?}", run.end, run.from);
}

/// Wayland locks the pointer and reports raw motion: the scrub's travel sums it, and the lock ends with the pointer at
/// the press point.
#[trial]
fn a_locked_pointer_reads_raw_motion_and_is_let_go_where_the_press_began() {
    let steps = 6;
    let run = scrub(Platform::Wayland, WINDOW, steps, false);
    assert!(run.locked.iter().all(|&locked| locked), "the pointer is locked while the scrub runs: {:?}", run.locked);
    assert!(run.hidden.iter().all(|&hidden| hidden), "the locked pointer is hidden: {:?}", run.hidden);
    assert!((run.released - carried(steps)).abs() < SAME, "the scrub's travel sums the raw motion: {} after {steps} moves", run.released);
    assert!(!run.still_locked, "the release ends the lock");
    let let_go = run.let_go_at.unwrap_or_else(|| panic!("the release lets the lock go"));
    assert!(let_go.distance(run.from) <= REACH, "the lock ends with the pointer at the press point: {let_go:?} vs {:?}", run.from);
    assert!(run.shown_after, "the pointer shows again after the release");
}

/// macOS locks the pointer and reports raw motion, as Wayland does.
#[trial]
fn a_mac_scrub_locks_the_pointer_and_reads_raw_motion() {
    let steps = 6;
    let run = scrub(Platform::Mac, WINDOW, steps, false);
    assert!(run.locked.iter().all(|&locked| locked), "the pointer is locked while the scrub runs: {:?}", run.locked);
    assert!((run.released - carried(steps)).abs() < SAME, "the scrub's travel sums the raw motion: {} after {steps} moves", run.released);
    assert!(!run.still_locked, "the release ends the lock");
}

/// A headless system reports absolute moves and no raw motion, and neither locks nor moves its pointer: on every
/// platform the scrub counts each of those moves once, the ones back to the press point included. Raw motion from
/// before the scrub's moves does not make it hold the pointer.
#[trial]
fn a_headless_scrub_counts_each_absolute_move_once_on_every_platform() {
    let steps = 6;
    let mut moves = vec![STEP; steps];
    moves.extend(vec![-STEP; steps]);
    for platform in [Platform::Mac, Platform::Windows, Platform::Wayland, Platform::X11] {
        let mut system = FakeSystem::new(platform, WINDOW);
        system.headless = true;
        system.frame(vec![Event::MouseMoved(STEP)], |_| {});
        let run = scrub_on(system, &moves, false);
        let (out, back) = run.values.split_at(steps);
        assert!(out.windows(2).all(|pair| pair[1] > pair[0]), "every move out raises the value on {platform:?}: {:?}", run.values);
        assert!(back.windows(2).all(|pair| pair[1] < pair[0]), "every move back lowers it on {platform:?}: {:?}", run.values);
        assert!((run.released - START).abs() < SAME, "every move counts once on {platform:?}: {}", run.released);
    }
}

/// A scrub carried past twice the window's width keeps changing its value with every move: the held pointer has no
/// edge, and it ends where the press began.
#[trial]
fn a_held_scrub_runs_past_the_window_edge() {
    let window = Vec2::new(400.0, 300.0);
    let steps = 21;
    assert!(STEP.x * f32::from(steps) > 2.0 * window.x, "the trial's travel runs past twice the window's width");
    let run = scrub(Platform::X11, window, steps, false);
    assert!(run.values.windows(2).all(|pair| pair[1] > pair[0]), "every move changes the value, past the window's edge too: {:?}", run.values);
    assert!((run.released - carried(steps)).abs() < SAME, "the value follows the whole travel: {}", run.released);
    assert!(run.hidden.iter().all(|&hidden| hidden), "the pointer is hidden while the scrub runs: {:?}", run.hidden);
    assert!(run.end.distance(run.from) <= REACH, "the pointer ends where the press began: {:?} vs {:?}", run.end, run.from);
}

/// Guards the end of a put-back that lands short of the press point (a screen edge clamps it): the hold keeps putting
/// the pointer back for the whole press, so it never runs off, and the short landing is no motion.
#[trial]
fn a_put_back_that_lands_short_still_lets_the_next_ones_go() {
    let steps = 8;
    let clamp = Vec2::new(4.0, 0.0);
    let run = scrub_clamped(Platform::X11, WINDOW, steps, false, clamp);
    assert!(run.placed.len() >= usize::from(steps) - 1, "the pointer is put back after every move: {:?}", run.placed);
    assert!(run.farthest() <= STEP.length() + clamp.length() + REACH, "the system pointer stays within one move of the press point: {:?}", run.trail);
    assert!(run.values.windows(2).all(|pair| pair[1] > pair[0]), "every move changes the value: {:?}", run.values);
    assert!((run.released - carried(steps)).abs() < SAME, "the short landings add no motion: {}", run.released);
}

/// Guards a put-back the system never makes (a refused warp, a headless run): the hand's next move counts in full, one
/// that crosses the press point too, where it was taken for the put-back arriving and lost.
#[trial]
fn a_put_back_the_system_never_makes_loses_no_motion() {
    let mut system = FakeSystem::new(Platform::X11, WINDOW);
    system.refuses = true;
    let run = scrub_on(system, &[STEP, Vec2::new(-3.5 * STEP.x, 0.0)], false);
    assert!(run.values[0] > START, "the first move raises the value: {:?}", run.values);
    assert!(run.released < START, "the move back past the press point lowers it below the start: {}", run.released);
}
