//! Clip edges, trims and snapping.

use crate::clips::{ClipEdge, EdgeZones, SnapTargets, edge_at, edge_zone, snap_time, snap_time_except};
use crate::model::ClipId;
use crate::time::{TICKS_PER_SECOND, Tick, TimeRange, TimeView};
use craft_ui::testing::trial;

const ZONES: EdgeZones = EdgeZones { edge: 7.0, roll: 2.5 };

fn seconds(s: i64) -> Tick {
    Tick(s * TICKS_PER_SECOND)
}

fn range(from: i64, to: i64) -> TimeRange {
    TimeRange::from_bounds(seconds(from), seconds(to))
}

/// 10 points a second from zero.
fn view() -> TimeView {
    TimeView::new(Tick::ZERO, 10.0)
}

// edge_zone is the edge size, at most a third of the width, None for zero width.

// edge_at prefers the edge whose clip the pointer is inside.
#[trial]
fn the_clip_under_the_pointer_wins_a_shared_cut() {
    let clips = [(ClipId(2), range(5, 10)), (ClipId(1), range(0, 5))];
    // the cut is at x = 50
    let left_side = edge_at(&clips, &view(), 0.0, 48.0, &ZONES).expect("edge");
    assert_eq!((left_side.clip, left_side.edge, left_side.inside), (ClipId(1), ClipEdge::Out, true));
    let right_side = edge_at(&clips, &view(), 0.0, 52.0, &ZONES).expect("edge");
    assert_eq!((right_side.clip, right_side.edge, right_side.inside), (ClipId(2), ClipEdge::In, true));
    let on_the_cut = edge_at(&clips, &view(), 0.0, 50.0, &ZONES).expect("edge");
    assert_eq!((on_the_cut.clip, on_the_cut.edge), (ClipId(2), ClipEdge::In));
    assert_eq!(edge_at(&clips, &view(), 0.0, 25.0, &ZONES), None);
}

/// A clip from `x0` to `x1` points on the [`points`] view.
fn span(id: u64, x0: i64, x1: i64) -> (ClipId, TimeRange) {
    let tick = |x: i64| Tick(x * TICKS_PER_SECOND / 100);
    (ClipId(id), TimeRange::from_bounds(tick(x0), tick(x1)))
}

/// 100 points a second from zero, so a clip's bounds read as points.
fn points() -> TimeView {
    TimeView::new(Tick::ZERO, 100.0)
}

// The edges of a track: a narrow gap splits between its two sides, a free edge reaches past
// its clip, a narrow clip keeps its middle third for the body, and hostile points or zooms
// grab nothing.
#[trial]
fn edge_reach_splits_narrow_gaps_and_survives_hostile_input() {
    // A 100..300, B 300..500, C 504..700 (a 4 pt gap after B), D 800..809 (zones of 3 pt).
    let clips = [span(1, 100, 300), span(2, 300, 500), span(3, 504, 700), span(4, 800, 809)];
    let grab = |x: f32| edge_at(&clips, &points(), 0.0, x, &ZONES).map(|h| (h.clip, h.edge));

    // either side of the narrow gap grabs the nearer edge, though both zones cover the gap
    assert_eq!(grab(501.0), Some((ClipId(2), ClipEdge::Out)));
    assert_eq!(grab(503.0), Some((ClipId(3), ClipEdge::In)));

    // free edges reach into the space beside them, but no farther than their zone
    assert_eq!(grab(95.0), Some((ClipId(1), ClipEdge::In)));
    assert_eq!(grab(705.0), Some((ClipId(3), ClipEdge::Out)));
    assert_eq!(grab(100.0 - ZONES.edge - 1.0), None);
    assert_eq!(grab(200.0), None, "the middle of a wide clip is its body");

    // a narrow clip's zones shrink to a third of it: its middle is still its body
    assert_eq!(grab(802.0), Some((ClipId(4), ClipEdge::In)));
    assert_eq!(grab(807.0), Some((ClipId(4), ClipEdge::Out)));
    assert_eq!(grab(804.5), None);
    assert_eq!(grab(796.0), None, "beyond the narrow clip's shrunk zone");
    assert!(edge_zone(9.0, &ZONES).is_some_and(|z| z < ZONES.edge));

    // the order of the clips does not change the answer
    let mut reversed = clips;
    reversed.reverse();
    for x in [297.0, 300.0, 303.0, 501.0, 503.0, 95.0, 705.0, 802.0, 807.0] {
        let other = edge_at(&reversed, &points(), 0.0, x, &ZONES).map(|h| (h.clip, h.edge));
        assert_eq!(grab(x), other, "x = {x}");
    }

    // hostile input: an empty clip, non-finite points and broken zooms grab no edge
    let empty = [span(5, 1000, 1000)];
    assert_eq!(edge_at(&empty, &points(), 0.0, 1000.0, &ZONES), None);
    for x in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(grab(x), None, "x = {x}");
    }
    for pps in [0.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let broken = TimeView::new(Tick::ZERO, pps);
        assert_eq!(edge_at(&clips, &broken, 0.0, 300.0, &ZONES), None, "pps {pps}");
    }
    for width in [0.0, -5.0, f32::NAN, f32::INFINITY] {
        assert_eq!(edge_zone(width, &ZONES), None, "width {width}");
    }
}

// The snap of a drag skips the targets its own clips own, and only those.
#[trial]
fn a_drag_never_snaps_to_its_own_clips() {
    let mut targets = SnapTargets::new();
    targets.owned(ClipId(1), range(10, 20));
    targets.owned(ClipId(2), range(30, 40));
    // 10 points a second: a 5 point reach is half a second
    let near_own_start = Tick(seconds(10).0 + TICKS_PER_SECOND / 10);

    let (_, free) = snap_time(&targets, near_own_start, &view(), 5.0);
    assert_eq!(free, Some(seconds(10)), "without except, the clip's own start is a target");

    let (snapped, skipped) = snap_time_except(&targets, near_own_start, &view(), 5.0, &[ClipId(1)]);
    assert_ne!(skipped, Some(seconds(10)), "the dragged clip's own start is skipped");
    assert_ne!(snapped, seconds(10));

    // another clip's edge still snaps while clip 1 is skipped
    let near_other = Tick(seconds(30).0 - TICKS_PER_SECOND / 10);
    let (_, other) = snap_time_except(&targets, near_other, &view(), 5.0, &[ClipId(1)]);
    assert_eq!(other, Some(seconds(30)));

    // an ownerless time at the same place is never skipped
    targets.push(seconds(10));
    let (_, ownerless) = snap_time_except(&targets, near_own_start, &view(), 5.0, &[ClipId(1)]);
    assert_eq!(ownerless, Some(seconds(10)));
}
