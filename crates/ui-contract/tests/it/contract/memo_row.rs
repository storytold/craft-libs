//! A memoized view that is one unit of a shrinking row: the row's counting sweep calls it in another flow than its real
//! run (the content shows unbounded there), and that call leaves the replay decision of the pass to the real call and
//! reuses the measure of the last counting call.

use craft_ui::contract::{MemoProps, MemoView, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout::BodyLayout;
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Frames, MemoRun, last_frame_memo_runs, last_pass_memo_runs, trial};
use craft_ui_test_kit::contract::{Panel, Probe, Seen};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A view that shows one probe `width` wide.
#[derive(MemoProps)]
struct Widened {
    width: f32,
}

fn widened(props: &mut Widened, ui: &mut Ui) {
    let seen = RefCell::new(Seen::default());
    Probe::new(&seen).size(Vec2::new(props.width, 20.0)).id_salt("content").show(ui);
}

/// How the `Widened` views took part in `runs`.
fn of_view(runs: Vec<(&'static str, egui::Id, MemoRun)>) -> Vec<MemoRun> {
    runs.into_iter().filter(|(name, _, _)| name.contains("Widened")).map(|(_, _, run)| run).collect()
}

/// A memoized view in a row that is not short, whose new content is wider: it runs once in the real run that meets the
/// new props and once as a measuring run in the row's counting sweep, whose flow is not the real run's (the content
/// shows unbounded there). The real run of the discard pass that sweep belongs to replays, and so does
/// every call of the next frame, a counting sweep's included.
#[trial]
fn a_memoized_row_unit_replays_after_the_rows_counting_call() {
    let width = Cell::new(60.0);
    let mut frames = Frames::new();
    let frame = |frames: &mut Frames| {
        frames.frame(vec![], |ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(400.0, 40.0)), |ui| {
                Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("row").show(ui, |ui, _| {
                    let _ = MemoView::new("view", Widened { width: width.get() }, widened).show(ui);
                    let seen = RefCell::new(Seen::default());
                    Probe::new(&seen).id_salt("after").show(ui);
                });
            });
        });
    };
    for _ in 0..30 {
        frame(&mut frames);
    }
    assert_eq!(of_view(last_frame_memo_runs(&frames.ctx)), [MemoRun::Replayed], "an idle frame replays the view");
    width.set(90.0);
    frame(&mut frames);
    let calls = of_view(last_frame_memo_runs(&frames.ctx));
    assert_eq!(calls.iter().filter(|run| **run == MemoRun::Ran).count(), 2, "one real run and one measuring run: {calls:?}");
    assert_eq!(of_view(last_pass_memo_runs(&frames.ctx)), [MemoRun::Replayed], "the discard pass's real call replays: {calls:?}");
    frame(&mut frames);
    let calls = of_view(last_frame_memo_runs(&frames.ctx));
    assert!(calls.iter().all(|run| *run == MemoRun::Replayed), "the next frame replays the view in every call: {calls:?}");
}

thread_local! {
    /// The rect the fill panel of a `Filled` view took in its last run.
    static FILLED: RefCell<Seen> = RefCell::default();
}

/// A view whose content is one panel that fills the main axis of the body around it (`axis`: 0 the width, 1 the height).
#[derive(MemoProps)]
struct Filled {
    axis: u8,
}

fn filled(props: &mut Filled, ui: &mut Ui) {
    fill_panel(ui, props.axis);
}

/// The panel that fills `axis`, holding one probe.
fn fill_panel(ui: &mut Ui, axis: u8) {
    let sizing = if axis == 0 { Sizing::FillWidth } else { Sizing::FillHeight };
    FILLED.with(|seen| {
        Panel::new().seen(seen).sizing(sizing).id_salt("fill").show(ui, |ui, _| {
            let inner = RefCell::new(Seen::default());
            Probe::new(&inner).id_salt("inner").show(ui);
        });
    });
}

/// A view whose content is a `Filled` view; a new `version` runs it while the `Filled` view inside keeps its props.
#[derive(MemoProps)]
struct AroundFilled {
    axis: u8,
    version: u32,
}

fn around_filled(props: &mut AroundFilled, ui: &mut Ui) {
    let _ = MemoView::new("inner view", Filled { axis: props.axis }, filled).show(ui);
}

/// What `shared_body` saw.
struct Shared {
    /// The rects of the probe before the fill panel, the panel and the probe after it.
    rects: [Rect; 3],
    /// How the views took part in the calls of the last frame.
    runs: Vec<MemoRun>,
    /// How each view took part in the calls of the frame that gave the outer of two views a new version.
    rerun: Vec<(&'static str, MemoRun)>,
    /// How the views took part in the calls of the idle frame after it.
    idle: Vec<MemoRun>,
    /// The rect of the probe after the fill panel as the frame that made the probe before it longer left it.
    grown: Rect,
    /// How many fill counts the passes left open after the last frame.
    open_counts: usize,
}

/// The fill panel and the probes before and after it in a body along `axis` (0 a row, 1 a stack) given its room, the
/// panel shown through `views` memoized views nested in each other (0 to 2), after the frames settle and one more frame.
/// With `grow`, the outer of two views first takes a new version for one frame, an idle frame follows, and the next makes the probe
/// before the panel longer along `axis`, so the share of the panel shrinks; the frames settle again before that last
/// frame.
fn shared_body(axis: u8, views: u8, grow: bool) -> Shared {
    let (before, after) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let (version, large) = (Cell::new(0), Cell::new(false));
    let mut frames = Frames::new();
    let (layout, room) = if axis == 0 { (BodyLayout::row(), Vec2::new(400.0, 40.0)) } else { (BodyLayout::stack(), Vec2::new(200.0, 300.0)) };
    let frame = |frames: &mut Frames| {
        frames.frame(vec![], |ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), room), |ui| {
                Panel::new().layout(layout.clone()).sizing(Sizing::Fill).id_salt("body").show(ui, |ui, _| {
                    let probe = Probe::new(&before).id_salt("before");
                    let probe = match (large.get(), axis) {
                        (false, _) => probe,
                        (true, 0) => probe.size(Vec2::new(90.0, 20.0)),
                        (true, _) => probe.size(Vec2::new(40.0, 60.0)),
                    };
                    probe.show(ui);
                    match views {
                        0 => fill_panel(ui, axis),
                        1 => {
                            let _ = MemoView::new("view", Filled { axis }, filled).show(ui);
                        }
                        _ => {
                            let _ = MemoView::new("view", AroundFilled { axis, version: version.get() }, around_filled).show(ui);
                        }
                    }
                    Probe::new(&after).id_salt("after").show(ui);
                });
            });
        });
    };
    let of_views = |frames: &Frames| last_frame_memo_runs(&frames.ctx).into_iter().filter(|(name, _, _)| name.contains("Filled"));
    let rects = || [before.borrow().rect, FILLED.with(|seen| seen.borrow().rect), after.borrow().rect];
    for _ in 0..30 {
        frame(&mut frames);
    }
    let (mut rerun, mut idle, mut grown) = (Vec::new(), Vec::new(), Rect::NOTHING);
    if grow {
        version.set(1);
        frame(&mut frames);
        rerun = of_views(&frames).map(|(name, _, run)| (name, run)).collect();
        frame(&mut frames);
        idle = of_views(&frames).map(|(_, _, run)| run).collect();
        large.set(true);
        frame(&mut frames);
        grown = after.borrow().rect;
        for _ in 0..30 {
            frame(&mut frames);
        }
    }
    frame(&mut frames);
    let runs = of_views(&frames).map(|(_, _, run)| run).collect();
    let open_counts = craft_ui::testing::layout::open_fill_counts(&frames.ctx);
    Shared { rects: rects(), runs, rerun, idle, grown, open_counts }
}

/// A memoized view whose content fills the width of the row around it is one of the children that fill the row, as the
/// content shown without the view is: it takes the row's free width and the probe after it keeps its place at the row's
/// end. With nothing changed every call of a frame replays the view.
#[trial]
fn a_memoized_view_whose_content_fills_the_row_takes_its_free_width() {
    let direct = shared_body(0, 0, false).rects;
    let Shared { rects: memo, runs, .. } = shared_body(0, 1, false);
    let [before, fill, after] = memo;
    assert!(fill.left() >= before.right() && after.left() >= fill.right(), "the view lies between the probes: {memo:?}");
    for (shown, alone) in memo.iter().zip(direct) {
        assert!(shown.min.distance(alone.min) < 0.5 && shown.max.distance(alone.max) < 0.5, "as without the view: {memo:?} and {direct:?}");
    }
    assert!(!runs.is_empty() && runs.iter().all(|run| *run == MemoRun::Replayed), "an idle frame replays the view in every call: {runs:?}");
}

/// A memoized view whose content fills the height of the stack around it takes its share of the stack's height, as the
/// content shown without the view does: the probe after it stays inside the stack. With nothing changed every call of a
/// frame replays the view.
#[trial]
fn a_memoized_view_whose_content_fills_the_stack_takes_its_share_of_the_height() {
    let direct = shared_body(1, 0, false).rects;
    let Shared { rects: memo, runs, .. } = shared_body(1, 1, false);
    let [before, fill, after] = memo;
    assert!(fill.top() >= before.bottom() && after.top() >= fill.bottom(), "the view lies between the probes: {memo:?}");
    for (shown, alone) in memo.iter().zip(direct) {
        assert!(shown.min.distance(alone.min) < 0.5 && shown.max.distance(alone.max) < 0.5, "as without the view: {memo:?} and {direct:?}");
    }
    assert!(!runs.is_empty() && runs.iter().all(|run| *run == MemoRun::Replayed), "an idle frame replays the view in every call: {runs:?}");
}

/// A memoized view whose content is another memoized view, with content that fills the main axis of the body around
/// them, is one of the children that fill that body, as the content shown without the views is: in a row it takes the
/// free width and in a stack its share of the height, and the probe after it stays inside the body. When the outer view
/// runs again while the inner one replays, it is still such a child: an idle frame after it replays both, and a frame
/// whose longer first probe shrinks the share places the probe after them as without the views. With nothing changed
/// every call of a frame replays the views.
#[trial]
fn a_memoized_view_nested_in_another_takes_the_share_of_the_body_around_them() {
    for axis in [0, 1] {
        let Shared { rects: direct, grown: direct_grown, .. } = shared_body(axis, 0, true);
        let Shared { rects: nested, runs, rerun, idle, grown, .. } = shared_body(axis, 2, true);
        let ran = |inner: bool| rerun.iter().any(|(name, run)| name.ends_with("::Filled") == inner && *run == MemoRun::Ran);
        let replayed = rerun.iter().any(|(name, run)| name.ends_with("::Filled") && *run == MemoRun::Replayed);
        assert!(ran(false) && replayed && !ran(true), "axis {axis}: the new version runs the outer view and replays the inner one: {rerun:?}");
        assert!(
            !idle.is_empty() && idle.iter().all(|run| *run == MemoRun::Replayed),
            "axis {axis}: the idle frame after it replays the views in every call: {idle:?}"
        );
        assert!(
            grown.min.distance(direct_grown.min) < 0.5 && grown.max.distance(direct_grown.max) < 0.5,
            "axis {axis}: the frame that shrinks the share places the probe after the views {grown:?} as without them {direct_grown:?}"
        );
        let [before, fill, after] = nested;
        let between = if axis == 0 {
            fill.left() >= before.right() && after.left() >= fill.right()
        } else {
            fill.top() >= before.bottom() && after.top() >= fill.bottom()
        };
        assert!(between, "axis {axis}: the views lie between the probes: {nested:?}");
        for (shown, alone) in nested.iter().zip(direct) {
            assert!(
                shown.min.distance(alone.min) < 0.5 && shown.max.distance(alone.max) < 0.5,
                "axis {axis}: as without the views: {nested:?} and {direct:?}"
            );
        }
        assert!(
            !runs.is_empty() && runs.iter().all(|run| *run == MemoRun::Replayed),
            "axis {axis}: an idle frame replays the views in every call: {runs:?}"
        );
    }
}

/// A view whose content is two panels that fill the main axis of the body around it (`axis`: 0 the width, 1 the height).
#[derive(MemoProps)]
struct TwoFilled {
    axis: u8,
}

fn two_filled(props: &mut TwoFilled, ui: &mut Ui) {
    two_fill_panels(ui, props.axis);
}

thread_local! {
    /// The rects the two panels of `two_fill_panels` took in their last run.
    static TWO_FILLS: [RefCell<Seen>; 2] = Default::default();
}

/// Two panels that fill `axis`, each holding one probe.
fn two_fill_panels(ui: &mut Ui, axis: u8) {
    let sizing = if axis == 0 { Sizing::FillWidth } else { Sizing::FillHeight };
    TWO_FILLS.with(|seen| {
        for (salt, seen) in ["first fill", "second fill"].into_iter().zip(seen) {
            Panel::new().seen(seen).sizing(sizing).id_salt(salt).show(ui, |ui, _| {
                let inner = RefCell::new(Seen::default());
                Probe::new(&inner).id_salt("inner").show(ui);
            });
        }
    });
}

/// The rects of the two filling panels the last `body_with_two_fills` run placed.
fn two_fill_rects() -> [Rect; 2] {
    TWO_FILLS.with(|seen| [seen[0].borrow().rect, seen[1].borrow().rect])
}

/// The rect of the panel after two filling panels in a body along `axis` (0 a row, 1 a stack) given its room, with the
/// two panels shown directly or through one memoized view, after the frames settle.
fn body_with_two_fills(axis: u8, memo: bool) -> Rect {
    let (third, after) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let mut frames = Frames::new();
    let (layout, room) = if axis == 0 { (BodyLayout::row(), Vec2::new(400.0, 40.0)) } else { (BodyLayout::stack(), Vec2::new(200.0, 300.0)) };
    let sizing = if axis == 0 { Sizing::FillWidth } else { Sizing::FillHeight };
    for _ in 0..30 {
        frames.frame(vec![], |ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), room), |ui| {
                Panel::new().layout(layout.clone()).sizing(Sizing::Fill).id_salt("body").show(ui, |ui, _| {
                    if memo {
                        let _ = MemoView::new("view", TwoFilled { axis }, two_filled).show(ui);
                    } else {
                        two_fill_panels(ui, axis);
                    }
                    Panel::new().seen(&third).sizing(sizing).id_salt("third fill").show(ui, |ui, _| {
                        let inner = RefCell::new(Seen::default());
                        Probe::new(&inner).id_salt("inner").show(ui);
                    });
                    Probe::new(&after).id_salt("after").show(ui);
                });
            });
        });
    }
    third.into_inner().rect
}

/// A memoized view whose content holds two children that fill the main axis of the body around it counts as both of
/// them: the filling panel after the view takes one third of the free room, as it does without the view. The body
/// counts the item spacing inside the view as fixed room, as it counts the spacing between children shown directly.
#[trial]
fn a_memoized_view_with_two_filling_children_counts_both_weights() {
    for axis in [0, 1] {
        let along = |rect: Rect| if axis == 0 { rect.width() } else { rect.height() };
        let direct = along(body_with_two_fills(axis, false));
        let memo = along(body_with_two_fills(axis, true));
        assert!((memo - direct).abs() < 0.5, "axis {axis}: the panel after the view is {memo} long, {direct} without the view");
    }
}

/// Inside a memoized view, two children that fill the main axis of the body around it split the view's share between
/// them, with the item spacing between them, and take the rects they take shown without the view: neither takes the
/// whole share, and the second ends before the panel after the view starts.
#[trial]
fn the_filling_children_of_a_memoized_view_split_its_share() {
    for axis in [0, 1] {
        let _ = body_with_two_fills(axis, false);
        let direct = two_fill_rects();
        let third = body_with_two_fills(axis, true);
        let memo = two_fill_rects();
        for (index, (memo, direct)) in memo.iter().zip(&direct).enumerate() {
            let close = (memo.min - direct.min).length() < 0.5 && (memo.max - direct.max).length() < 0.5;
            assert!(close, "axis {axis}: filling child {index} is {memo:?} in the view, {direct:?} without it");
        }
        let (end, start) = if axis == 0 { (memo[1].max.x, third.min.x) } else { (memo[1].max.y, third.min.y) };
        assert!(end <= start + 0.5, "axis {axis}: the view's content ends at {end}, past the panel after it at {start}");
    }
}

/// The rect of the probe after the fill panel in a body along `axis` (0 a row, 1 a stack), the panel shown through
/// `views` memoized views nested in each other (0 to 2): the body first fills only the cross axis of its room, so it
/// shares nothing along `axis`, and after the frames settle it fills both and the frames settle again.
fn body_that_starts_sharing(axis: u8, views: u8) -> Rect {
    let after = RefCell::new(Seen::default());
    let shares = Cell::new(false);
    let mut frames = Frames::new();
    let (layout, room) = if axis == 0 { (BodyLayout::row(), Vec2::new(400.0, 40.0)) } else { (BodyLayout::stack(), Vec2::new(200.0, 300.0)) };
    let frame = |frames: &mut Frames| {
        frames.frame(vec![], |ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), room), |ui| {
                let sizing = match (shares.get(), axis) {
                    (true, _) => Sizing::Fill,
                    (false, 0) => Sizing::FillHeight,
                    (false, _) => Sizing::FillWidth,
                };
                Panel::new().layout(layout.clone()).sizing(sizing).id_salt("body").show(ui, |ui, _| {
                    let before = RefCell::new(Seen::default());
                    Probe::new(&before).id_salt("before").show(ui);
                    match views {
                        0 => fill_panel(ui, axis),
                        1 => {
                            let _ = MemoView::new("view", Filled { axis }, filled).show(ui);
                        }
                        _ => {
                            let _ = MemoView::new("view", AroundFilled { axis, version: 0 }, around_filled).show(ui);
                        }
                    }
                    Probe::new(&after).id_salt("after").show(ui);
                });
            });
        });
    };
    for _ in 0..30 {
        frame(&mut frames);
    }
    shares.set(true);
    for _ in 0..30 {
        frame(&mut frames);
    }
    after.borrow().rect
}

/// A body that starts sharing its main axis makes a memoized view nested in another, whose content fills that axis, one
/// of the children that fill it: the probe after the views ends where it ends without them, at the body's end.
#[trial]
fn a_nested_memoized_view_fills_a_body_that_starts_sharing() {
    for axis in [0, 1] {
        let direct = body_that_starts_sharing(axis, 0);
        let nested = body_that_starts_sharing(axis, 2);
        assert!(
            nested.min.distance(direct.min) < 0.5 && nested.max.distance(direct.max) < 0.5,
            "axis {axis}: the probe after the views {nested:?} as without them {direct:?}"
        );
    }
}

/// The content of a memoized view, one view or two nested, that fills the body around it leaves no fill count open:
/// only the body counts the children that fill it, the view among them.
#[trial]
fn a_memoized_view_that_fills_leaves_no_fill_count_open() {
    for axis in [0, 1] {
        for views in [1, 2] {
            let Shared { open_counts, .. } = shared_body(axis, views, false);
            assert_eq!(open_counts, 0, "axis {axis}, {views} views: fill counts left open");
        }
    }
}

/// A view whose content is one probe that fills nothing.
#[derive(MemoProps)]
struct Plain {
    version: u32,
}

fn plain(_: &mut Plain, ui: &mut Ui) {
    let seen = RefCell::new(Seen::default());
    Probe::new(&seen).id_salt("plain").show(ui);
}

/// How a memoized view whose content fills nothing took part in the calls of the frame that made the probe after it
/// wider, in a row whose fill panel follows that probe, so the share of the panel shrinks; with the panel's width before
/// and after that frame.
fn plain_view_when_the_share_changes() -> (Vec<MemoRun>, [f32; 2]) {
    let wide = Cell::new(false);
    let mut frames = Frames::new();
    let frame = |frames: &mut Frames| {
        frames.frame(vec![], |ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(400.0, 40.0)), |ui| {
                Panel::new().layout(BodyLayout::row()).sizing(Sizing::Fill).id_salt("body").show(ui, |ui, _| {
                    let _ = MemoView::new("view", Plain { version: 0 }, plain).show(ui);
                    let seen = RefCell::new(Seen::default());
                    let width = if wide.get() { 90.0 } else { 40.0 };
                    Probe::new(&seen).size(Vec2::new(width, 20.0)).id_salt("between").show(ui);
                    fill_panel(ui, 0);
                });
            });
        });
    };
    for _ in 0..30 {
        frame(&mut frames);
    }
    let before = FILLED.with(|seen| seen.borrow().rect.width());
    wide.set(true);
    frame(&mut frames);
    let after = FILLED.with(|seen| seen.borrow().rect.width());
    let runs = last_frame_memo_runs(&frames.ctx).into_iter().filter(|(name, _, _)| name.ends_with("::Plain")).map(|(_, _, run)| run).collect();
    (runs, [before, after])
}

/// A memoized view whose content fills nothing does not read the share of the body around it, so a new share replays
/// it in every call of the frame. Here the share changes because a fixed sibling grows wider (the weight case is in
/// `layout::fill`): the fill panel's width shrinks by the 50 the probe grew.
#[trial]
fn a_memoized_view_that_fills_nothing_replays_when_a_fixed_sibling_grows() {
    let (runs, [before, after]) = plain_view_when_the_share_changes();
    assert!((before - after - 50.0).abs() < 0.5, "the panel's share shrinks by 50: {before} then {after}");
    assert!(!runs.is_empty() && runs.iter().all(|run| *run == MemoRun::Replayed), "the view replays in every call: {runs:?}");
}

/// A view whose value changes in every frame while its layout stays: a row of `VALUED_LEAVES` blocks of one size.
#[derive(MemoProps)]
struct Valued {
    value: u32,
}

const VALUED_LEAVES: usize = 3;

fn valued(props: &mut Valued, ui: &mut Ui) {
    let _ = props.value;
    VALUED_MEASURES.with(|measures| {
        Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("row").show(ui, |ui, _| {
            for _ in 0..VALUED_LEAVES {
                Block::new(Vec2::new(60.0, 20.0)).counted(measures).show(ui);
            }
        });
    });
}

thread_local! {
    /// The measures of the `Valued` view's blocks.
    static VALUED_MEASURES: Arc<AtomicUsize> = Arc::default();
}

/// How many times the blocks of a settled `Valued` view measure in the frame that brings it a new value, with and
/// without a layout version that holds.
fn valued_measures(layout: Option<u64>) -> usize {
    let mut frames = Frames::new();
    let frame = |frames: &mut Frames, value: u32| {
        frames.frame(vec![], |ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(400.0, 40.0)), |ui| {
                let view = MemoView::new("view", Valued { value }, valued);
                let view = match layout {
                    Some(layout) => view.layout_version(layout),
                    None => view,
                };
                let _ = view.show(ui);
            });
        });
    };
    for _ in 0..10 {
        frame(&mut frames, 0);
    }
    VALUED_MEASURES.with(|measures| measures.store(0, Ordering::Relaxed));
    frame(&mut frames, 1);
    VALUED_MEASURES.with(|measures| measures.load(Ordering::Relaxed))
}

/// A view given a layout version that holds takes the measures of its last run when its value changes, where the
/// view's key alone measures the body again first: its blocks measure fewer times in that frame.
#[trial]
fn a_layout_version_that_holds_keeps_the_measures_when_the_value_changes() {
    let keyed = valued_measures(None);
    let held = valued_measures(Some(7));
    assert!(held >= VALUED_LEAVES, "the real run measures every block: {held}");
    assert!(held < keyed, "the held layout version skips the measuring run: {held} measures against {keyed} under the key alone");
}
