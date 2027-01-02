//! The radial menu's geometry: slot angles, sectors, hits, keeping the ring and its caption on screen, and small
//! sizes.

use craft_ui::menu::{
    BUTTON_IN_CONTROLS, MAX_FOLDER_ITEMS, MAX_ITEMS, RADIUS_IN_CONTROLS, RadialRing, RingHit, caption_rect, fit_center, hit, nearest_enabled,
    slot_angle, slot_direction,
};
use craft_ui::testing::trial;
use egui::{Pos2, Rect, Vec2, pos2, vec2};

const MIDDLE: Pos2 = pos2(400.0, 300.0);
/// A standard control's height.
const CONTROL: f32 = 24.0;
const RADIUS: f32 = CONTROL * RADIUS_IN_CONTROLS;

fn ring() -> RadialRing {
    RadialRing::new(CONTROL)
}

fn slot(index: usize, count: usize) -> Pos2 {
    MIDDLE + slot_direction(index, count) * RADIUS
}

#[trial]
fn items_go_clockwise_from_the_top_evenly_spaced() {
    let up = slot_direction(0, 8);
    let right = slot_direction(2, 8);
    let down = slot_direction(4, 8);
    let left = slot_direction(6, 8);
    assert!(up.y < -0.99 && right.x > 0.99 && down.y > 0.99 && left.x < -0.99, "{up:?} {right:?} {down:?} {left:?}");
    for count in 1..=MAX_ITEMS {
        let angles: Vec<f32> = (0..count).map(|i| slot_angle(i, count)).collect();
        assert!(angles.windows(2).all(|w| w[0] < w[1]), "{count} items: {angles:?}");
        let gaps: Vec<f32> = angles.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.iter().all(|g| (g - gaps[0]).abs() < 1e-4), "{count} items, even gaps: {gaps:?}");
    }
}

#[trial]
fn a_ring_opened_near_an_edge_stays_on_screen() {
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let reach = ring().reach();
    for at in [pos2(0.0, 0.0), pos2(800.0, 0.0), pos2(0.0, 600.0), pos2(800.0, 600.0), pos2(-50.0, 300.0), pos2(400.0, 900.0)] {
        let center = fit_center(at, reach, screen);
        assert!(screen.contains_rect(Rect::from_center_size(center, Vec2::splat(2.0 * reach))), "opened at {at:?}, centered at {center:?}");
    }
    assert_eq!(fit_center(MIDDLE, reach, screen), MIDDLE, "a ring with room opens where it was asked");
    let small = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0));
    assert_eq!(fit_center(pos2(10.0, 90.0), reach, small), small.center(), "too small a screen centers the ring");
    assert_eq!(fit_center(pos2(f32::NAN, 0.0), reach, screen), screen.center());
    let exact = Rect::from_min_max(pos2(0.00002, 0.00002), pos2(1000.0, 1000.0));
    let center = fit_center(pos2(10.0, 10.0), 500.0, exact);
    assert!((center.x - 500.0).abs() < 0.01 && (center.y - 500.0).abs() < 0.01, "a ring as wide as the screen is centered: {center:?}");
}

#[trial]
fn a_long_caption_near_an_edge_stays_on_screen() {
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let size = vec2(400.0, 20.0);
    for anchor in [pos2(116.0, 300.0), pos2(684.0, 300.0), pos2(400.0, 595.0)] {
        let rect = caption_rect(anchor, size, screen);
        assert!(screen.contains_rect(rect), "under {anchor:?}: {rect:?}");
        assert_eq!(rect.size(), size);
    }
    assert_eq!(caption_rect(MIDDLE, size, screen).center(), MIDDLE, "a caption with room stays centered");
}

#[trial]
fn a_point_hits_the_item_in_its_direction() {
    let (inner, outer) = (ring().inner_radius(), ring().outer_radius());
    for count in 1..=MAX_ITEMS {
        for index in 0..count {
            assert_eq!(hit(MIDDLE, slot(index, count), count, inner, outer), RingHit::Slot(index), "item {index} of {count}");
        }
        assert_eq!(hit(MIDDLE, MIDDLE, count, inner, outer), RingHit::Center);
        assert_eq!(hit(MIDDLE, MIDDLE + vec2(outer + 1.0, 0.0), count, inner, outer), RingHit::Outside);
    }
    let between = MIDDLE + (slot_direction(0, 8) + slot_direction(1, 8)).normalized() * RADIUS;
    assert!(matches!(hit(MIDDLE, between, 8, inner, outer), RingHit::Slot(0 | 1)), "on the boundary of items 0 and 1");
    assert_eq!(hit(MIDDLE, slot(0, 4), 0, inner, outer), RingHit::Outside, "an empty ring has no sectors");
}

#[trial]
fn small_sizes_keep_items_apart_and_inside_their_sectors() {
    for size in [ring(), ring().radius(0.0).button_size(0.0), ring().radius(0.0).button_size(60.0), ring().radius(30.0).button_size(200.0)] {
        for count in 1..=MAX_ITEMS {
            let size = size.items(count);
            let (inner, outer) = (size.inner_radius(), size.outer_radius());
            assert!(outer > inner, "{size:?}");
            // Each round button, sampled around its edge.
            let radius = size.button() / 2.0;
            let centers: Vec<Pos2> = (0..count).map(|i| size.item_center(MIDDLE, i, count, false)).collect();
            for (i, at) in centers.iter().enumerate() {
                assert!(at.distance(MIDDLE) - radius > inner, "{size:?}: item {i} of {count} over the close button");
                for step in 0..32 {
                    let edge = *at + slot_direction(step, 32) * radius * 0.999;
                    assert_eq!(hit(MIDDLE, edge, count, inner, outer), RingHit::Slot(i), "{size:?}: item {i} of {count} at {edge:?}");
                }
                for (j, other) in centers.iter().enumerate().skip(i + 1) {
                    assert!(at.distance(*other) >= 2.0 * radius - 1e-3, "{size:?}: items {i} and {j} of {count} overlap");
                }
            }
        }
    }
}

#[trial]
fn a_ring_grows_only_for_more_than_eight_items() {
    let asked = [ring(), ring().radius(0.0), ring().radius(200.0), ring().button_size(60.0), RadialRing::new(40.0)];
    let small = Rect::from_min_size(Pos2::ZERO, vec2(180.0, 180.0));
    for size in asked {
        for count in 0..=8 {
            assert_eq!(size.items(count), size, "{count} items keep the sizes of eight");
        }
        assert_eq!(size.items(MAX_ITEMS + 1), size.items(MAX_ITEMS), "no ring has more than the most items");
        for count in 9..=MAX_ITEMS {
            for (ring, rtl) in [(size.items(count), false), (size.items(count), true), (size.items(count).fitted(small), false)] {
                let centers: Vec<Pos2> = (0..count).map(|at| ring.item_center(MIDDLE, at, count, rtl)).collect();
                for at in 0..count {
                    let apart = centers[at].distance(centers[(at + 1) % count]);
                    assert!(apart >= ring.button() - 1e-3, "{ring:?}: items {at} and the next of {count} overlap, {apart} apart");
                }
                assert!(ring.ring_radius() >= ring.items(8).ring_radius());
            }
        }
    }
    // Twelve items are 30 degrees apart: on the smallest radius each touches the next.
    let twelve = ring().radius(0.0).items(12);
    let touching = twelve.button() / 2.0 / 15.0_f32.to_radians().sin();
    assert!((twelve.ring_radius() - touching).abs() < 1e-2, "the smallest radius for twelve: {twelve:?}");
    assert_eq!(ring().items(12).radius(200.0).ring_radius(), 200.0, "a radius with room for twelve is kept");
}

#[trial]
fn the_items_of_a_fan_clear_each_other_and_the_ring() {
    for size in [ring(), ring().radius(0.0).button_size(0.0), ring().radius(0.0).button_size(200.0), ring().items(12)] {
        for of in 1..=MAX_FOLDER_ITEMS {
            for rtl in [false, true] {
                let centers: Vec<Pos2> = (0..of).map(|at| size.fan_item_center(MIDDLE, (1, 8), (at, of), rtl)).collect();
                let folder = size.item_center(MIDDLE, 1, 8, rtl);
                for (at, center) in centers.iter().enumerate() {
                    assert!(center.distance(MIDDLE) - size.button() / 2.0 > size.outer_radius(), "{size:?}: item {at} of {of} is on the disc");
                    assert!(center.distance(MIDDLE) + size.button() / 2.0 < size.fan_outer_radius());
                    for other in &centers[at + 1..] {
                        assert!(center.distance(*other) >= size.button(), "{size:?}: two of {of} items overlap");
                    }
                    let (ahead, out) = (*center - MIDDLE, folder - MIDDLE);
                    assert!(ahead.dot(out) > 0.0, "{size:?}: item {at} of {of} lies on the folder's side");
                }
                let middle = centers[0].lerp(centers[of - 1], 0.5) - MIDDLE;
                let side = middle.normalized().dot((folder - MIDDLE).normalized());
                assert!(side > 0.999, "{size:?}: the fan of {of} is centered on the folder's direction: {side}");
            }
        }
    }
}

#[trial]
fn a_ring_too_large_for_the_window_shrinks_to_fit() {
    let small = Rect::from_min_size(Pos2::ZERO, vec2(160.0, 160.0));
    let fitted = ring().fitted(small);
    assert!(fitted.reach() <= 80.0 + 1e-3, "the disc and its caption fit: {fitted:?}");
    assert!(fitted.button() >= 16.0);
    let roomy = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    assert_eq!(ring().fitted(roomy), ring(), "a ring with room keeps its size");
}

#[trial]
fn a_window_too_small_for_the_smallest_items_shrinks_every_size() {
    for side in [60.0, 40.0, 12.0] {
        let screen = Rect::from_min_size(pos2(5.0, 7.0), vec2(side, side * 1.5));
        let fitted = ring().fitted(screen);
        assert!(fitted.reach() <= side / 2.0 + 1e-3, "{side}: the disc and its caption's room fit: {fitted:?}");
        let center = fit_center(pos2(5.0, 7.0), fitted.reach(), screen);
        let disc = Rect::from_center_size(center, Vec2::splat(2.0 * fitted.outer_radius()));
        assert!(screen.expand(1e-3).contains_rect(disc), "{side}: the disc {disc:?} lies inside {screen:?}");
        let caption = Rect::from_min_size(
            pos2(center.x - fitted.outer_radius(), center.y + fitted.outer_radius()),
            vec2(2.0 * fitted.outer_radius(), fitted.caption_height()),
        );
        assert!(screen.expand(1e-3).contains_rect(caption), "{side}: the caption's room {caption:?} lies inside {screen:?}");
    }
}

#[trial]
fn the_ring_is_measured_in_control_heights() {
    let standard = ring();
    assert_eq!(standard.button(), CONTROL * BUTTON_IN_CONTROLS);
    assert_eq!(standard.ring_radius(), RADIUS);
    // Large text grows the control, and every size of the ring grows with it.
    let large = RadialRing::new(2.0 * CONTROL);
    assert_eq!(large.button(), 2.0 * standard.button());
    assert_eq!(large.ring_radius(), 2.0 * standard.ring_radius());
    assert_eq!(large.inner_radius(), 2.0 * standard.inner_radius());
    assert_eq!(large.outer_radius(), 2.0 * standard.outer_radius());
    assert_eq!(large.reach(), 2.0 * standard.reach());
    assert_eq!(large.caption_height(), 2.0 * standard.caption_height());
    assert_eq!(large.flick(), 2.0 * standard.flick());
    assert!(standard.caption_height() >= CONTROL, "the caption's box is at least a control high");
    // A size the app asks for in points is kept; one below two thirds of a control is raised to it.
    assert_eq!(large.radius(150.0).ring_radius(), 150.0);
    let raised = large.button_size(10.0).button();
    assert!((raised - 32.0).abs() < 1e-3, "two thirds of a 48 point control: {raised}");
    assert_eq!(RadialRing::new(f32::NAN), RadialRing::new(1.0), "a control height that is not finite is taken as 1");
}

#[trial]
fn a_right_to_left_ring_runs_counterclockwise() {
    let size = ring();
    assert_eq!(size.hit(MIDDLE, MIDDLE + vec2(RADIUS, 0.0), 8, true), RingHit::Slot(6), "item 6 is on the right");
    assert_eq!(size.hit(MIDDLE, MIDDLE + vec2(-RADIUS, 0.0), 8, true), RingHit::Slot(2), "item 2 is on the left");
    assert!(size.item_center(MIDDLE, 2, 8, true).x < MIDDLE.x);
    assert_eq!(nearest_enabled(vec2(1.0, 0.0), &[true; 8]), Some(2), "Left in a mirrored ring is the clockwise side");
}
