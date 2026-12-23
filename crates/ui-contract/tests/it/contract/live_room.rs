//! A live room: the content a memoized view leaves room for reads the facts of the pass it runs in, and lays out in the
//! room the view has now.

use craft_host::target::WindowState;
use craft_ui::InstallSpec;
use craft_ui::contract::{LiveRoom, MemoView, Show as _, ShowContainer as _};
use craft_ui::runtime::env::{Env, EnvValue, with_env};
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Frames, MemoRun, is_measuring, last_frame_memo_runs, trial};
use craft_ui_test_kit::contract::Panel;
use craft_window::system::NoWindows;
use egui::{Context, Pos2, RawInput, Rect, Ui, Vec2, ViewportId, vec2};
use std::cell::Cell;
use std::sync::Arc;

/// The room of the shell trial.
fn shell_room() -> LiveRoom {
    LiveRoom::new("shell trial room")
}

/// A memoized view that leaves the shell trial's room and reads neither the shell nor the keyboard layout.
fn leave_shell_room(_: &mut (), ui: &mut Ui) {
    let _ = shell_room().reserve(ui, read_shell);
}

/// The shell trial's content: whether the window is maximized, and whether the keyboard layout is Latin, as bits.
fn read_shell(ui: &mut Ui) -> u8 {
    let env = Env::of(ui);
    let view = env.view();
    Block::new(vec2(32.0, 20.0)).show(ui);
    u8::from(view.shell().window.state == WindowState::Maximized) | (u8::from(view.keyboard_layout().is_latin()) << 1)
}

/// The content of a live room reads the shell and the keyboard layout of the pass it runs in, while the memoized view
/// that left the room replays because it read neither.
#[trial]
fn a_live_room_reads_the_shell_and_keyboard_layout_of_its_pass() {
    let ctx = Context::default();
    craft_ui::install(&ctx, InstallSpec::new(Default::default(), Arc::new(NoWindows))).expect("SDK installs into a fresh context");
    let frame = |maximized: bool, latin: bool| {
        let mut input = RawInput { keyboard_layout_is_latin: Some(latin), ..RawInput::default() };
        input.viewports.entry(ViewportId::ROOT).or_default().maximized = Some(maximized);
        let mut seen = None;
        ctx.run_ui(input, |ui| {
            MemoView::new("shell trial", (), leave_shell_room).show(ui);
            seen = shell_room().show(ui, read_shell);
        })
        .drop_without_applying_deltas();
        let runs = last_frame_memo_runs(&ctx).into_iter().map(|(_, _, run)| run).collect::<Vec<_>>();
        (seen, runs)
    };
    for _ in 0..8 {
        frame(false, true);
    }
    assert_eq!(frame(false, true).0, Some(2), "the room shows its content");
    let (seen, runs) = frame(true, true);
    assert!(!runs.contains(&MemoRun::Ran), "the view replays while only the shell changes: {runs:?}");
    assert_eq!(seen, Some(3), "the content reads the shell of its pass");
    let (seen, runs) = frame(true, false);
    assert!(!runs.contains(&MemoRun::Ran), "the view replays while only the keyboard layout changes: {runs:?}");
    assert_eq!(seen, Some(1), "the content reads the keyboard layout of its pass");
}

/// An app value a memoized view keys on only where it read it.
#[derive(Clone, Debug, PartialEq, craft_ui::contract::MemoProps)]
struct Marker(u32);

impl EnvValue for Marker {
    const KEYED_WHEN_READ: bool = true;

    fn root() -> Self {
        Marker(0)
    }
}

/// The room of the app value trial.
fn marker_room() -> LiveRoom {
    LiveRoom::new("app value trial room")
}

/// A memoized view that leaves the app value trial's room and reads no app value itself.
fn leave_marker_room(_: &mut (), ui: &mut Ui) {
    let _ = marker_room().reserve(ui, read_marker);
}

/// The app value trial's content: the marker its scope has.
fn read_marker(ui: &mut Ui) -> u32 {
    Block::new(vec2(32.0, 20.0)).show(ui);
    Env::of(ui).view().get::<Marker>().0
}

/// The content of a live room has the app values of the scope around the view that left the room, also one that the
/// scope sets after the view's last run and that only views that read it key on.
#[trial]
fn a_live_room_has_an_app_value_its_scope_sets_later() {
    let mut frames = Frames::new();
    for marker in [None, None, None, Some(1), Some(1), Some(2), None] {
        let mut seen = None;
        frames.frame(vec![], |ui| {
            with_env(
                ui,
                |scope| {
                    if let Some(marker) = marker {
                        scope.values.set(Marker(marker));
                    }
                },
                |ui| MemoView::new("app value trial", (), leave_marker_room).show(ui),
            );
            seen = marker_room().show(ui, read_marker);
        });
        assert_eq!(seen, Some(marker.unwrap_or(0)), "the scope sets {marker:?}");
    }
}

/// The room of the narrowing trial.
fn narrowing_room() -> LiveRoom {
    LiveRoom::new("narrowing trial room")
}

/// A memoized view that leaves the narrowing trial's room.
fn leave_narrowing_room(_: &mut (), ui: &mut Ui) {
    let _ = narrowing_room().reserve(ui, take_width);
}

/// The narrowing trial's content: a block as wide as the room it has. Returns that width.
fn take_width(ui: &mut Ui) -> f32 {
    let width = ui.available_width();
    Block::new(vec2(width, 10.0)).show(ui);
    width
}

/// Content that takes the width of the room it has, as a rule does, in a live room that a view `width` wide leaves.
/// Returns the width the content had.
fn narrowing_frame(frames: &mut Frames, width: f32) -> Option<f32> {
    let mut took = None;
    frames.frame(vec![], |ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(width, 200.0)), |ui| {
            MemoView::new("narrowing trial", (), leave_narrowing_room).show(ui);
        });
        took = narrowing_room().show(ui, take_width);
    });
    took
}

/// The room of the early-reader trial.
fn read_room() -> LiveRoom {
    LiveRoom::new("early reader trial room")
}

/// The early-reader trial's content: a block of one size.
fn fixed_block(ui: &mut Ui) {
    Block::new(vec2(40.0, 12.0)).show(ui);
}

/// A memoized view that leaves the early-reader trial's room.
fn leave_read_room(_: &mut (), ui: &mut Ui) {
    let _ = read_room().reserve(ui, fixed_block);
}

thread_local! {
    /// The size the reader of the early-reader trial saw in its last run.
    static SEEN: Cell<Vec2> = const { Cell::new(Vec2::ZERO) };
}

/// A memoized view that reads the size of the early-reader trial's room.
fn read_room_size(_: &mut (), ui: &mut Ui) {
    SEEN.set(read_room().size(ui.ctx()));
}

/// A memoized view that read a room's size before the content ran follows the size `reserve` measures: it runs again in
/// the frame that shows the room first, and settles with it.
#[trial]
fn a_view_that_read_the_size_first_follows_the_first_measure() {
    let mut frames = Frames::new();
    let mut frame = |shown: bool| {
        frames.frame(vec![], |ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(200.0, 200.0)), |ui| {
                MemoView::new("early reader", (), read_room_size).show(ui);
                if shown {
                    MemoView::new("early reader trial", (), leave_read_room).show(ui);
                }
            });
            if shown {
                read_room().show(ui, fixed_block);
            }
        });
        SEEN.get()
    };
    for _ in 0..6 {
        assert_eq!(frame(false), Vec2::ZERO, "no content ran yet");
    }
    assert_eq!(frame(true), vec2(40.0, 12.0), "the reader runs in the frame that measures the room");
    assert_eq!(frame(true), vec2(40.0, 12.0), "and keeps the size");
}

/// The room of the one-pass trial.
fn growing_room() -> LiveRoom {
    LiveRoom::new("one-pass trial room")
}

thread_local! {
    /// The width of the one-pass trial's content.
    static WIDTH: Cell<f32> = const { Cell::new(40.0) };
    /// The room the view of the one-pass trial took in its last run.
    static TOOK: Cell<Vec2> = const { Cell::new(Vec2::ZERO) };
    /// The size the reader of the one-pass trial saw in its last run.
    static READ: Cell<Vec2> = const { Cell::new(Vec2::ZERO) };
}

/// The one-pass trial's content: a block of the trial's width.
fn growing_block(ui: &mut Ui) {
    Block::new(vec2(WIDTH.get(), 12.0)).show(ui);
}

/// A memoized view that leaves the one-pass trial's room.
fn leave_growing_room(_: &mut (), ui: &mut Ui) {
    TOOK.set(growing_room().reserve(ui, growing_block).size());
}

/// A memoized view that reads the size of the one-pass trial's room.
fn read_growing_size(_: &mut (), ui: &mut Ui) {
    READ.set(growing_room().size(ui.ctx()));
}

/// Filling a room every pass leaves the surrounding body settled until the live content actually grows.
#[trial]
fn a_live_room_keeps_the_enclosing_measure_while_its_size_holds() {
    let original = WIDTH.get();
    let mut frames = Frames::new();
    let mut frame = |width: f32| {
        WIDTH.set(width);
        let mut measured = false;
        let mut shown = false;
        frames.frame(vec![], |ui| {
            Panel::new().show(ui, |ui, _| {
                measured |= is_measuring(ui.ctx());
                MemoView::new("reserved", (), leave_growing_room).show(ui);
                shown |= growing_room().show(ui, growing_block).is_some();
            });
        });
        assert!(shown, "the live content ran");
        (measured, TOOK.get().x)
    };
    for _ in 0..6 {
        frame(40.0);
    }
    let (measured, before) = frame(40.0);
    assert!(!measured, "the real run of the live content must not invalidate the panel's measurement");
    let (_, after) = frame(70.0);
    WIDTH.set(original);
    assert!(after > before, "the reserving view takes the wider content in the discard pass");
}

/// In a window whose frames have no discard pass, a size the content took after the views ran reaches them in the next
/// frame: the reader that ran before the first measure and the view that keeps the room each run again then.
#[trial]
fn a_window_without_discard_passes_follows_the_content_in_the_next_frame() {
    let mut frames = Frames::new();
    frames.ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
    let mut frame = |shown: bool| {
        frames.frame(vec![], |ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(200.0, 200.0)), |ui| {
                MemoView::new("one-pass reader", (), read_growing_size).show(ui);
                if shown {
                    MemoView::new("one-pass trial", (), leave_growing_room).show(ui);
                }
            });
            if shown {
                growing_room().show(ui, growing_block);
            }
        });
    };
    for _ in 0..6 {
        frame(false);
    }
    assert_eq!(READ.get(), Vec2::ZERO, "no content ran yet");
    frame(true);
    frame(true);
    assert_eq!(READ.get(), vec2(40.0, 12.0), "the reader follows the first measure");
    for _ in 0..6 {
        frame(true);
    }
    WIDTH.set(70.0);
    frame(true);
    frame(true);
    assert_eq!((TOOK.get(), READ.get()), (vec2(70.0, 12.0), vec2(70.0, 12.0)), "the view and the reader follow the wider content");
}

/// A memoized view that reads the early-reader trial's room and catches a panic of another room's content.
fn catch_content_panic(_: &mut (), ui: &mut Ui) {
    SEEN.set(read_room().size(ui.ctx()));
    let reserved = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        LiveRoom::new("panicking trial room").reserve(ui, |_| -> () { panic!("the content panics") })
    }));
    assert!(reserved.is_err(), "the content's panic reaches the view");
}

/// A view that catches a panic of its room's content keeps its own record: it still runs when a value it read changes.
#[trial]
fn a_caught_content_panic_leaves_the_views_record_whole() {
    let mut frames = Frames::new();
    let mut frame = |shown: bool| {
        frames.frame(vec![], |ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(200.0, 200.0)), |ui| {
                MemoView::new("panicking trial", (), catch_content_panic).show(ui);
                if shown {
                    MemoView::new("early reader trial", (), leave_read_room).show(ui);
                }
            });
            if shown {
                read_room().show(ui, fixed_block);
            }
        });
        SEEN.get()
    };
    for _ in 0..6 {
        assert_eq!(frame(false), Vec2::ZERO, "no content ran yet");
    }
    assert_eq!(frame(true), vec2(40.0, 12.0), "the view runs when the size it read changes");
}

/// Content that takes the width of its room follows the room as the view around it narrows: it does not keep the width
/// it took in the wider room.
#[trial]
fn a_live_room_narrows_with_its_view() {
    let mut frames = Frames::new();
    for _ in 0..6 {
        narrowing_frame(&mut frames, 600.0);
    }
    let wide = narrowing_frame(&mut frames, 600.0).expect("the room shows in the wide view");
    assert!((wide - 600.0).abs() < 0.5, "the content takes the wide view's width: {wide}");
    for _ in 0..6 {
        narrowing_frame(&mut frames, 300.0);
    }
    let narrow = narrowing_frame(&mut frames, 300.0).expect("the room shows in the narrow view");
    assert!((narrow - 300.0).abs() < 0.5, "the content takes the narrowed view's width: {narrow}");
    assert!((narrowing_room().size(&frames.ctx).x - 300.0).abs() < 0.5, "the room takes the content's new width");
}
