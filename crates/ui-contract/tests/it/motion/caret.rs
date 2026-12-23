//! `Animate::blink`: a caret blinks as the system's setting says, and stays shown where the setting or the motion mode
//! asks for that.

use craft_behavior::{MotionMode, Sense};
use craft_ui::contract::{Animate as _, Common, Component, Cx, LiveRoom, MemoProps, MemoView, Role, Show as _};
use craft_ui::runtime::env::{CaretBlink, RootEnv};
use craft_ui::runtime::measure::{MemoRun, last_frame_memo_runs};
use craft_ui::style::StyleCx;
use craft_ui::testing::style::report_os_caret_blink;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Response, Ui};
use std::cell::Cell;
use std::time::Duration;

/// Tells whether a caret that last moved at `restart` shows now.
#[derive(Component)]
struct Caret<'a> {
    #[common]
    common: Common,
    restart: f64,
    shown: &'a Cell<bool>,
}

impl Component for Caret<'_> {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: CaretStyleKey) -> PlainStyle {
        PlainStyle::min(egui::vec2(40.0, 20.0))
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.shown.set(cx.blink(self.restart));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

fn caret_at(restart: f64, ui: &mut Ui) -> bool {
    let shown = Cell::new(false);
    Caret { common: Common::new(), restart, shown: &shown }.show(ui);
    shown.get()
}

/// Frames whose clock only `advance` moves, settled, and the time they stand at.
fn still_frames(blink: Option<CaretBlink>) -> (Frames, f64) {
    let mut frames = Frames::new();
    frames.still_clock();
    report_os_caret_blink(&frames.ctx, blink);
    frames.idle(3, |_| {});
    let now = frames.ctx.input(|input| input.time);
    (frames, now)
}

/// Whether the caret shows, and how long the frame then waits for the next one.
fn sample(frames: &mut Frames, restart: f64) -> (bool, Option<Duration>) {
    let mut shown = None;
    frames.frame(Vec::new(), |ui| shown = Some(caret_at(restart, ui)));
    (shown.expect("the frame showed the caret"), frames.repaint_delay())
}

/// The caret's state in the middle of each of `count` tenths of a second after it last moved.
fn tenths(frames: &mut Frames, restart: f64, count: usize) -> Vec<bool> {
    frames.advance(0.05);
    let mut seen = Vec::new();
    for _ in 0..count {
        seen.push(sample(frames, restart).0);
        frames.advance(0.1);
    }
    seen
}

/// The caret shows and hides for the two times the system gives, turn after turn, and each frame asks for the next one
/// when the caret changes.
#[trial]
fn a_caret_blinks_for_the_times_the_system_gives() {
    let blink = CaretBlink::from_millis(700, 300);
    let (mut frames, restart) = still_frames(blink);
    let turn = [true, true, true, true, true, true, true, false, false, false];
    assert_eq!(tenths(&mut frames, restart, 20), [turn, turn].concat());

    let (mut frames, restart) = still_frames(blink);
    let (shown, wait) = sample(&mut frames, restart);
    let wait = wait.expect("a blinking caret asks for the frame that hides it");
    assert!(shown);
    frames.advance(wait.as_secs_f64());
    let (shown, wait) = sample(&mut frames, restart);
    let wait = wait.expect("a hidden caret asks for the frame that shows it");
    assert!(!shown, "the caret hides when the wait it asked for ends");
    frames.advance(wait.as_secs_f64());
    assert!(sample(&mut frames, restart).0, "and shows when the next one ends");
}

#[trial]
fn a_caret_shows_at_the_start_of_a_new_blink_cycle() {
    let (mut frames, _) = still_frames(CaretBlink::from_millis(100, 100));
    frames.advance(1.2);
    assert!(sample(&mut frames, 1.0).0, "the caret shows at the cycle boundary");
}

/// Where the system gives no setting the caret still blinks, as `CaretBlink::DEFAULT` does, also after a system that
/// gave one stops.
#[trial]
fn a_caret_blinks_at_the_default_rate_without_a_system_setting() {
    let (mut frames, restart) = still_frames(Some(CaretBlink::DEFAULT));
    let default = tenths(&mut frames, restart, 30);
    assert!(default.contains(&true) && default.contains(&false), "the default blinks: {default:?}");

    let (mut frames, restart) = still_frames(None);
    assert_eq!(tenths(&mut frames, restart, 30), default);

    let (mut frames, _) = still_frames(Some(CaretBlink::STEADY));
    report_os_caret_blink(&frames.ctx, None);
    let restart = frames.ctx.input(|input| input.time);
    assert_eq!(tenths(&mut frames, restart, 30), default);
}

/// A system caret that doesn't blink never hides and asks for no frame, and nor does any caret under reduced or no
/// motion, however fast the system blinks it.
#[trial]
fn a_steady_system_caret_and_reduced_motion_keep_the_caret_shown_and_ask_for_no_frame() {
    let fast = CaretBlink::from_millis(200, 200);
    let cases = [(Some(CaretBlink::STEADY), MotionMode::Full), (fast, MotionMode::Reduced), (fast, MotionMode::Off)];
    for (blink, mode) in cases {
        let (mut frames, restart) = still_frames(blink);
        frames.root(RootEnv::default().motion(mode));
        for _ in 0..10 {
            assert_eq!(sample(&mut frames, restart), (true, None), "{blink:?} {mode:?}");
            frames.advance(0.1);
        }
    }
}

#[derive(MemoProps)]
struct Watched {
    restart: f64,
}

#[derive(MemoProps)]
struct Other;

/// A memoized view that showed a steady caret runs again when the system starts to blink it, and a view without a
/// caret does not.
#[trial]
fn a_changed_system_blink_runs_the_views_that_show_a_caret_and_no_others() {
    let (mut frames, restart) = still_frames(Some(CaretBlink::STEADY));
    let show = |frames: &mut Frames| {
        let mut shown = None;
        frames.frame(Vec::new(), |ui| {
            shown = MemoView::new("caret", Watched { restart }, |watched: &mut Watched, ui: &mut Ui| caret_at(watched.restart, ui)).show(ui);
            MemoView::new("other", Other, |_: &mut Other, ui: &mut Ui| {
                let _ = ui.allocate_space(egui::vec2(12.0, 10.0));
            })
            .show(ui);
        });
        let runs = last_frame_memo_runs(&frames.ctx);
        let replayed = |view: &str| {
            let calls: Vec<_> = runs.iter().filter(|(name, ..)| name.ends_with(view)).map(|(_, _, run)| run).collect();
            assert!(!calls.is_empty(), "{view} was shown");
            calls.into_iter().all(|run| *run == MemoRun::Replayed)
        };
        (shown, replayed("::Watched"), replayed("::Other"))
    };
    for _ in 0..4 {
        show(&mut frames);
    }
    assert_eq!(show(&mut frames), (Some(true), true, true), "both views replay while nothing changes");

    report_os_caret_blink(&frames.ctx, CaretBlink::from_millis(500, 500));
    frames.advance(0.75);
    assert_eq!(show(&mut frames), (Some(false), false, true));
}

/// The room of the live room trial.
fn caret_room() -> LiveRoom {
    LiveRoom::new("caret trial room")
}

/// The caret of a live room blinks at the system's rate in the pass it runs in, while the memoized view that left the
/// room replays because it showed no caret itself.
#[trial]
fn a_live_rooms_caret_follows_a_changed_system_blink_while_its_view_replays() {
    let (mut frames, restart) = still_frames(Some(CaretBlink::STEADY));
    let show = |frames: &mut Frames| {
        let mut shown = None;
        frames.frame(Vec::new(), |ui| {
            MemoView::new("caret room", Watched { restart }, |watched: &mut Watched, ui: &mut Ui| {
                let _ = caret_room().reserve(ui, |ui| caret_at(watched.restart, ui));
            })
            .show(ui);
            shown = caret_room().show(ui, |ui| caret_at(restart, ui));
        });
        let runs: Vec<_> = last_frame_memo_runs(&frames.ctx).into_iter().map(|(_, _, run)| run).collect();
        assert!(!runs.is_empty(), "the view was shown");
        (shown, runs.into_iter().all(|run| run == MemoRun::Replayed))
    };
    for _ in 0..8 {
        show(&mut frames);
    }
    assert_eq!(show(&mut frames), (Some(true), true), "the view replays while nothing changes");

    report_os_caret_blink(&frames.ctx, CaretBlink::from_millis(500, 500));
    frames.advance(0.75);
    assert_eq!(show(&mut frames), (Some(false), true), "the room's caret hides in the new blink's second half");
}
