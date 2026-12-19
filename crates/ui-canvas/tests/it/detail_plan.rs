//! Detail planning at the device's texture limit.

use craft_ui::canvas::{DetailPlan, PixelRect};
use craft_ui::testing::trial;

/// A fallback must cover the visible pixels without exceeding the
/// texture limit, even when snapping needs the last available texel.
#[trial]
fn detail_fallback_aligns_without_exceeding_texture_limit() {
    let bounds = PixelRect::new(0, 0, 8192, 8192);
    let seen = PixelRect::new(9, 17, 513, 100);
    let side = 64;

    let plan = DetailPlan::of(bounds, side, 0.125, seen).expect("the visible region fits at the desired resolution");

    assert_eq!(plan.factor, 8);
    assert_eq!(plan.region.x0.rem_euclid(8), 0);
    assert_eq!(plan.region.y0.rem_euclid(8), 0);
    assert_eq!(plan.region.x1.rem_euclid(8), 0);
    assert_eq!(plan.region.y1.rem_euclid(8), 0);
    assert_eq!(plan.region.intersect(&seen), seen);
    assert_eq!(plan.region.intersect(&bounds), plan.region);

    for n in [plan.region.width(), plan.region.height()] {
        assert!(n.unsigned_abs().div_ceil(plan.factor) <= side);
    }
}

/// A small pan within the same factor-grid cells should reuse the plan.
#[trial]
fn detail_fallback_reuses_the_plan_during_small_pans() {
    let bounds = PixelRect::new(0, 0, 8192, 8192);

    let first = DetailPlan::of(bounds, 64, 0.125, PixelRect::new(9, 17, 513, 100)).expect("first detail plan");

    let second = DetailPlan::of(bounds, 64, 0.125, PixelRect::new(10, 18, 514, 101)).expect("panned detail plan");

    assert_eq!(first, second);
}

/// Extents can reach outside the document, and clipping must not
/// request pixels beyond those bounds.
#[trial]
fn detail_fallback_respects_clipped_negative_bounds() {
    let bounds = PixelRect::new(-3, -5, 8192, 8192);
    let seen = PixelRect::new(-2, -3, 501, 71);

    let plan = DetailPlan::of(bounds, 64, 0.125, seen).expect("detail within an extended region");

    assert_eq!(plan.factor, 8);
    assert_eq!(plan.region.intersect(&bounds), plan.region);
    assert_eq!(plan.region.intersect(&seen), seen);
    assert_eq!(plan.region.x0, bounds.x0);
    assert_eq!(plan.region.y0, bounds.y0);
    assert_eq!(plan.region.x1.rem_euclid(8), 0);
    assert_eq!(plan.region.y1.rem_euclid(8), 0);
}

/// A view that cannot fit at the preferred factor must still use
/// a coarser factor rather than exceeding the device limit.
#[trial]
fn detail_fallback_coarsens_when_the_view_is_too_large() {
    let bounds = PixelRect::new(0, 0, 8192, 8192);
    let seen = PixelRect::new(9, 17, 529, 100);

    let plan = DetailPlan::of(bounds, 64, 0.125, seen).expect("a coarser detail plan");

    assert!(plan.factor > 8);
    assert_eq!(plan.region.intersect(&seen), seen);

    for n in [plan.region.width(), plan.region.height()] {
        assert!(n.unsigned_abs().div_ceil(plan.factor) <= 64);
    }
}
