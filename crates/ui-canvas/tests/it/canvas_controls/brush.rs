//! The stroke trail's coverage mask: capsule stamps, restamps over a kept base, and thin strokes on a large
//! document; and the colour its quad carries, the tone's themed one or the host's own.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Rect, Size};
use craft_ui::canvas::Canvas;
use craft_ui::canvas_controls::brush::{CoverageMask, StrokeTrail, TrailTone};
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::primitives::Serials;
use craft_ui::style::DataColor;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Shape};
use std::cell::RefCell;
use std::rc::Rc;

fn mask() -> CoverageMask {
    CoverageMask::new(&mut Serials::default(), Rect::new(0.0, 0.0, 100.0, 100.0), 100)
}

#[trial]
fn a_capsule_stamp_is_the_union_of_round_footprints() {
    let mut level = mask();
    level.stamp_capsule(Point::new(20.0, 50.0), Point::new(80.0, 50.0), 10.0);
    assert_eq!(level.coverage_at(Point::new(50.0, 50.0)), 255, "the middle");
    assert_eq!(level.coverage_at(Point::new(88.0, 50.0)), 255, "inside the end cap");
    assert_eq!(level.coverage_at(Point::new(50.0, 62.0)), 0, "beside the capsule");
    assert_eq!(level.coverage_at(Point::new(5.0, 50.0)), 0, "behind the start");
    assert_eq!(level.coverage_at(Point::new(95.0, 50.0)), 0, "past the end");
    assert_eq!(level.coverage_at(Point::new(11.0, 41.0)), 0, "no wedge at the corner of the bounding rect");

    let mut diagonal = mask();
    diagonal.stamp_capsule(Point::new(20.0, 20.0), Point::new(60.0, 60.0), 8.0);
    assert_eq!(diagonal.coverage_at(Point::new(40.0, 40.0)), 255, "along the diagonal");
    assert_eq!(diagonal.coverage_at(Point::new(64.0, 64.0)), 255, "inside the end cap");
    assert_eq!(diagonal.coverage_at(Point::new(68.0, 52.0)), 0, "no wedge past the end");
}

#[trial]
fn a_restamp_keeps_earlier_strokes_and_stays_inside_its_rect() {
    let mut mask = mask();
    mask.stamp_capsule(Point::new(10.0, 10.0), Point::new(30.0, 10.0), 3.0);
    mask.begin_stroke();
    mask.restamp(Rect::new(0.0, 0.0, 50.0, 50.0), |_| 0.5);
    assert_eq!(mask.coverage_at(Point::new(20.5, 10.5)), 255, "the earlier stroke stays above the new coverage");
    assert_eq!(mask.coverage_at(Point::new(40.5, 40.5)), 128, "the new coverage where nothing was");

    mask.restamp(Rect::new(60.0, 60.0, 70.0, 70.0), |_| 1.0);
    assert_eq!(mask.coverage_at(Point::new(65.5, 65.5)), 255, "inside the rect");
    assert_eq!(mask.coverage_at(Point::new(59.5, 65.5)), 0, "left of the rect");
    assert_eq!(mask.coverage_at(Point::new(70.5, 65.5)), 0, "right of the rect");
    assert_eq!(mask.coverage_at(Point::new(65.5, 70.5)), 0, "below the rect");
}

#[trial]
fn a_thin_stamp_on_a_large_document_still_shows() {
    let mut mask = CoverageMask::new(&mut Serials::default(), Rect::new(0.0, 0.0, 20_000.0, 20_000.0), 1000);
    assert_eq!((mask.scale(), mask.size()), (20.0, (1000, 1000)));
    // A one-unit line on a texel's edge, away from every texel centre.
    mask.restamp(Rect::new(5000.0, 5000.0, 5200.0, 5020.0), |at| if (at.y - 5000.5).abs() <= 0.5 { 1.0 } else { 0.0 });
    assert!(mask.coverage_at(Point::new(5100.0, 5005.0)) > 0, "the line shows");
    assert_eq!(mask.coverage_at(Point::new(5100.0, 5025.0)), 0, "nothing past the restamped rect");
}

/// A mask over the whole 100 by 100 document, covered everywhere.
fn covered() -> CoverageMask {
    let mut mask = mask();
    mask.restamp(Rect::new(0.0, 0.0, 100.0, 100.0), |_| 1.0);
    mask
}

/// One frame of a `tone` trail over the covered mask, with the host's `color` and `share` when it sets them.
fn trail_frame(tone: TrailTone, color: Option<DataColor>, share: Option<f32>) -> Vec<Shape> {
    let mask = Rc::new(RefCell::new(covered()));
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(50.0, 50.0), 1.0);
        let _ = Canvas::new("Document").document(Size::new(100.0, 100.0)).view(view).show(ui, |ui, body| {
            let mut mask = mask.borrow_mut();
            let mut trail = StrokeTrail::new("Trail", &mut mask).tone(tone);
            if let Some(color) = color {
                trail = trail.color(color);
            }
            if let Some(share) = share {
                trail = trail.share(share);
            }
            let _ = trail.show_at(ui, body.rect);
        });
    });
    fixture.settle();
    fixture.frame_shapes()
}

/// The colour the trail's quad carries.
fn trail_ink(tone: TrailTone, color: Option<DataColor>, share: Option<f32>) -> Color32 {
    let quads: Vec<Color32> = trail_frame(tone, color, share)
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Mesh(mesh) if mesh.vertices.len() == 4 => Some(mesh.vertices[0].color),
            _ => None,
        })
        .collect();
    assert_eq!(quads.len(), 1, "the trail paints exactly one quad");
    quads[0]
}

/// Whether `a` and `b` are the same colour within one level per channel.
fn same(a: Color32, b: Color32) -> bool {
    let (x, y) = (a.to_array(), b.to_array());
    x.iter().zip(y.iter()).all(|(p, q)| (i32::from(*p) - i32::from(*q)).abs() <= 1)
}

#[trial]
fn a_trail_with_no_host_tint_keeps_its_tone_and_that_tones_share() {
    // Without a share the trail shows its tone's own share of the same themed colour.
    let tone = trail_ink(TrailTone::Danger, None, None);
    let solid = trail_ink(TrailTone::Danger, None, Some(1.0));
    assert!(same(tone, solid.gamma_multiply(TrailTone::Danger.share())), "the tone keeps its own share: {tone:?} against {solid:?}");
    assert_ne!(trail_ink(TrailTone::Light, None, None), trail_ink(TrailTone::Shade, None, None), "each tone shows its own themed colour");
    assert_ne!(trail_ink(TrailTone::Shade, None, None), trail_ink(TrailTone::Danger, None, None), "…and not one shared with another tone");
}

#[trial]
fn a_host_tint_replaces_the_tone_colour_and_the_share_it_paints() {
    let chosen = Color32::from_rgb(0x20, 0x80, 0x60);
    let full = trail_ink(TrailTone::Danger, Some(DataColor::new(chosen)), Some(1.0));
    assert!(same(full, chosen), "a share of 1 shows the host's colour unchanged: {full:?}");
    let faded = trail_ink(TrailTone::Danger, Some(DataColor::new(chosen)), Some(0.5));
    assert!(same(faded, chosen.gamma_multiply(0.5)), "the share fades the host's colour: {faded:?}");
    assert_ne!(faded, full, "the same colour at another share paints differently");
    // A colour with no share falls back to the tone's own share.
    assert!(
        same(trail_ink(TrailTone::Danger, Some(DataColor::new(chosen)), None), chosen.gamma_multiply(TrailTone::Danger.share())),
        "a colour with no share keeps the tone's share"
    );
    // A share with no colour still colours the footprint with the tone's themed colour.
    assert_ne!(
        trail_ink(TrailTone::Danger, None, Some(1.0)),
        trail_ink(TrailTone::Light, None, Some(1.0)),
        "only the share set: the tone's colour still paints"
    );
}

#[trial]
fn a_share_that_is_not_a_number_fails_closed_to_the_tones_share() {
    let chosen = Color32::from_rgb(0x20, 0x80, 0x60);
    for share in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        // With the tone's colour: a non-finite share paints exactly like the tone's own share.
        assert_eq!(
            trail_ink(TrailTone::Danger, None, Some(share)),
            trail_ink(TrailTone::Danger, None, None),
            "a share of {share} fails closed to the tone default"
        );
        // With a host colour: the colour stays, only the share falls back to the tone's.
        assert_eq!(
            trail_ink(TrailTone::Danger, Some(DataColor::new(chosen)), Some(share)),
            trail_ink(TrailTone::Danger, Some(DataColor::new(chosen)), None),
            "a share of {share} keeps the host colour at the tone's share"
        );
    }
}

#[trial]
fn the_share_clamps_at_both_ends_of_its_range() {
    assert_eq!(trail_ink(TrailTone::Danger, None, Some(0.0)), Color32::TRANSPARENT, "a share of 0 shows no footprint");
    assert_eq!(trail_ink(TrailTone::Danger, None, Some(-0.25)), trail_ink(TrailTone::Danger, None, Some(0.0)), "a share below 0 acts as 0");
    assert_eq!(trail_ink(TrailTone::Danger, None, Some(1.5)), trail_ink(TrailTone::Danger, None, Some(1.0)), "a share above 1 acts as full");
}

/// A small brush tip's window image (photocraft#13602): the tip's ring at the hotspot, a fully clear gap of
/// `SMALL_TIP_GAP` points, then opaque crosshair arms on all four axes, at every display scale.
#[trial]
fn a_small_tips_image_leaves_a_clear_gap_between_the_tip_and_its_arms() {
    use craft_behavior::PaintedCursor;
    use craft_ui::primitives::painted_image;
    use craft_ui::runtime::env::Env;
    use craft_ui::testing::Fixture;
    use std::cell::RefCell;
    use std::rc::Rc;

    let env: Rc<RefCell<Option<Env>>> = Rc::default();
    let seen = env.clone();
    let mut fixture = Fixture::new(move |ui| *seen.borrow_mut() = Some(Env::of(ui)));
    fixture.settle();
    let env = env.borrow().clone().expect("the fixture ran");
    let extent = 1.0;
    let ring: Vec<egui::Pos2> = (0..16)
        .map(|i| {
            let a = i as f32 / 16.0 * std::f32::consts::TAU;
            egui::pos2(a.cos() * extent, a.sin() * extent)
        })
        .collect();
    let cursor = PaintedCursor::small_tip(vec![ring], extent);
    let (gap, arm) = (PaintedCursor::SMALL_TIP_GAP, PaintedCursor::SMALL_TIP_ARM);
    for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
        let image = painted_image(&env, &cursor, scale).expect("a small tip fits a cursor image");
        let [w, _] = image.size.map(i32::from);
        let [hx, hy] = image.hotspot.map(i32::from);
        let alpha = |x: i32, y: i32| image.rgba[((y * w + x) * 4 + 3) as usize];
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let at = |points: f32| {
                let d = (points * scale).round() as i32;
                alpha(hx + dx * d, hy + dy * d)
            };
            assert!(at(extent) > 0, "scale {scale} ({dx}, {dy}): the ring is drawn");
            // Clear of the ring's and the arm's halo by two points on each side.
            let mut p = extent + 2.0;
            while p <= extent + gap - 2.0 {
                assert_eq!(at(p), 0, "scale {scale} ({dx}, {dy}): the gap is clear at {p} points");
                p += 0.25;
            }
            let mut p = extent + gap + 1.0;
            while p <= extent + gap + arm - 1.0 {
                assert_eq!(at(p), 255, "scale {scale} ({dx}, {dy}): the arm is opaque at {p} points");
                p += 0.25;
            }
        }
    }
}

// The brush cursor's rules for a tip too small to read (photocraft#13602): under 3 points across the tip shows inside
// four crosshair arms that leave it clear; 3 points or more keep the outline.
pub(crate) mod small_tip_rules {
    use craft_behavior::kurbo::{Point, Rect as DocRect, Vec2 as DocVec2};
    use craft_behavior::{CanvasView, Cursor, CursorBadge, OutlineWeight, PaintedCursor, PointerButton, RingTone};
    use craft_ui::canvas::{ToolContext, ToolPointer};
    use craft_ui::canvas_controls::brush::{BrushCursor, BrushCursorOptions, BrushTip, BrushTipOutline, PaintingCursor, TipPose, TipRings};
    use craft_ui::testing::trial;
    use egui::{Pos2, Rect, Vec2};

    /// The pointer `cursor` gives through `BrushCursor::cursor`, with Caps Lock `caps_lock` and the pass's pointer at `at`.
    fn paint(cursor: BrushCursor<'_>, options: &BrushCursorOptions, view: &CanvasView, caps_lock: bool, at: Option<Pos2>) -> PaintedCursor {
        let pointer = at.map(|at| ToolPointer::new(at, PointerButton::Primary, 0.0));
        let cx = ToolContext::new(view.rect, None).pointer(pointer).caps_lock(caps_lock);
        match cursor.cursor(&cx, options, view) {
            Cursor::Painted(painted) => painted,
            other => panic!("a painted cursor, not {other:?}"),
        }
    }

    /// A view at `zoom` points per document unit, with document (100, 100) at screen (100, 100).
    fn view(zoom: f64) -> CanvasView {
        CanvasView::new(Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0)), Point::new(100.0, 100.0), zoom)
    }

    fn normal() -> BrushCursorOptions {
        BrushCursorOptions::new(PaintingCursor::NormalBrushTip)
    }

    /// The cursor of a hard round tip `diameter` units across (both outlines at its edge), at `zoom`.
    fn round(diameter: f64, zoom: f64) -> PaintedCursor {
        paint(BrushCursor::new(&BrushTip::round(diameter, diameter / 2.0)), &normal(), &view(zoom), false, None)
    }

    /// The farthest point of `rings` from the pointer.
    fn reach_of(rings: &[Vec<Pos2>]) -> f32 {
        rings.iter().flatten().fold(0.0, |far, p| far.max(p.to_vec2().length()))
    }

    #[track_caller]
    fn assert_visible_dot(rings: &[Vec<Pos2>]) {
        let (min_x, max_x, min_y, max_y) = rings
            .iter()
            .flatten()
            .fold((f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY), |(min_x, max_x, min_y, max_y), point| {
                (min_x.min(point.x), max_x.max(point.x), min_y.min(point.y), max_y.max(point.y))
            });
        let dot = PaintedCursor::SMALL_TIP_DOT;
        assert!(max_x > min_x && max_y > min_y, "the fallback is a visible dot, not a coincident off-centre point");
        assert!(
            (min_x + dot).abs() <= 0.01 && (max_x - dot).abs() <= 0.01 && (min_y + dot).abs() <= 0.01 && (max_y - dot).abs() <= 0.01,
            "the fallback is centred on the hotspot and reaches the minimum dot on both axes: [{min_x}, {max_x}] x [{min_y}, {max_y}]"
        );
    }

    #[track_caller]
    fn small_tip(cursor: &PaintedCursor) -> (f32, f32) {
        match cursor {
            PaintedCursor::SmallTip { rings, extent, .. } => {
                assert!(rings.iter().flatten().all(|p| p.x.is_finite() && p.y.is_finite()), "finite rings");
                (*extent, reach_of(rings))
            }
            other => panic!("a small tip, not {other:?}"),
        }
    }

    #[trial]
    fn a_round_tip_under_three_points_across_shows_inside_arms_that_leave_it_clear() {
        for (diameter, zoom, extent) in [(2.0, 1.0, 1.0), (1.0, 1.0, 0.5), (1.0, 2.0, 1.0), (4.0, 0.5, 1.0)] {
            let (at, ring) = small_tip(&round(diameter, zoom));
            assert!((at - extent).abs() < 0.01 && (ring - extent).abs() < 0.01, "{diameter} at {zoom}: the tip's own ring, {at} {ring}");
        }
        // Smaller tips, a zero one and sizes that are no number show the least dot.
        for diameter in [0.4, 0.0, -3.0, f64::NAN, f64::INFINITY] {
            let (at, ring) = small_tip(&round(diameter, 1.0));
            assert!(
                (at - PaintedCursor::SMALL_TIP_DOT).abs() < 0.01 && (ring - PaintedCursor::SMALL_TIP_DOT).abs() < 0.01,
                "{diameter}: {at} {ring}"
            );
        }
    }

    #[trial]
    fn a_tip_three_points_across_or_more_keeps_its_outline() {
        for (diameter, zoom, radius) in [(3.0, 1.0, 1.5), (6.0, 1.0, 3.0), (2.0, 2.0, 2.0), (12.0, 1.0, 6.0)] {
            match round(diameter, zoom) {
                PaintedCursor::Circle { radius: r, .. } => assert!((r - radius).abs() < 0.01, "{diameter} at {zoom}: {r}"),
                other => panic!("{diameter} at {zoom}: the circle, not {other:?}"),
            }
        }
    }

    #[trial]
    fn a_soft_tip_is_small_by_its_diameter_not_by_its_normal_ring() {
        // A soft tip's Normal ring at 0.34 of the diameter: 1 unit at zoom 4 is 4 points across, so its ring stays an
        // outline though the ring alone is under 3 points; at zoom 2 the tip is 2 points and shows inside the arms.
        let (normal_radius, zoom) = (0.34, 4.0);
        let soft = BrushTip::round(1.0, normal_radius);
        match paint(BrushCursor::new(&soft), &normal(), &view(zoom), false, None) {
            PaintedCursor::Circle { radius, .. } => {
                assert!(radius < PaintedCursor::SMALL_TIP / 2.0, "the ring alone is under the limit: {radius}");
                assert!((f64::from(radius) - normal_radius * zoom).abs() < 0.01, "the Normal ring as drawn, not resized: {radius}");
            }
            other => panic!("a 4-point soft tip keeps its circle, not {other:?}"),
        }
        small_tip(&paint(BrushCursor::new(&soft), &normal(), &view(2.0), false, None));
    }

    #[trial]
    fn a_small_shaped_tip_shows_inside_the_arms_and_a_large_one_keeps_its_outline() {
        let square = TipRings::new(vec![vec![[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]]);
        let tip = |diameter: f64| BrushTip::new(diameter, BrushTipOutline::traced(square.clone(), square.clone()));
        let (extent, ring) = small_tip(&paint(BrushCursor::new(&tip(2.0)), &normal(), &view(1.0), false, None));
        assert!((extent - 2f32.sqrt()).abs() < 0.01 && (ring - extent).abs() < 0.01, "{extent} {ring}");
        assert!(matches!(paint(BrushCursor::new(&tip(8.0)), &normal(), &view(1.0), false, None), PaintedCursor::Outline { .. }));
        // A traced tip with no ring to draw (none, or a single point) shows the least dot, however wide the tip.
        for rings in [vec![], vec![vec![[0.25, 0.0]]]] {
            let blank = BrushTip::new(4.0, BrushTipOutline::traced(TipRings::new(rings.clone()), TipRings::new(rings.clone())));
            let (extent, ring) = small_tip(&paint(BrushCursor::new(&blank), &normal(), &view(1.0), false, None));
            assert!((extent - PaintedCursor::SMALL_TIP_DOT).abs() < 0.01 && (ring - extent).abs() < 0.01, "{rings:?}: the dot, {extent} {ring}");
        }
    }

    #[trial]
    fn outline_only_small_tips_keep_a_minimum_visible_outline_without_changing_defaults() {
        let options = normal().small_tip_crosshair_arms(false);
        let round_tip = BrushTip::round(2.0, 1.0);
        assert!(matches!(round(2.0, 1.0), PaintedCursor::SmallTip { .. }), "the default still has external arms");
        let small_cell = BrushTip::new(2.0, BrushTipOutline::pixels(DocRect::new(100.0, 100.0, 102.0, 102.0), false));
        let pointer = Some(Pos2::new(101.0, 101.0));
        let default_cell = paint(BrushCursor::new(&small_cell).centre(true), &normal(), &view(1.0), false, pointer);
        assert!(matches!(&default_cell, PaintedCursor::SmallTip { .. }), "a small aliased pixel cell keeps its arms");
        assert_eq!(
            paint(BrushCursor::new(&small_cell).centre(true), &options, &view(1.0), false, pointer),
            default_cell,
            "the sampled-outline option does not change a small aliased pixel cell"
        );
        assert_eq!(
            paint(BrushCursor::new(&small_cell), &normal(), &view(1.0), false, None),
            paint(BrushCursor::new(&small_cell), &options, &view(1.0), false, None),
            "no-pointer crosshair behavior is unchanged"
        );
        let regular_cell = BrushTip::new(4.0, BrushTipOutline::pixels(DocRect::new(100.0, 100.0, 104.0, 104.0), false));
        assert_eq!(
            paint(BrushCursor::new(&regular_cell), &normal(), &view(1.0), false, pointer),
            paint(BrushCursor::new(&regular_cell), &options, &view(1.0), false, pointer),
            "the regular-size aliased pixel cell is unchanged"
        );
        let tilted = BrushCursor::new(&round_tip).pose(TipPose::new(DocVec2::new(1.0, 0.0), DocVec2::new(0.35, 0.8)));
        let legacy = paint(tilted.clone(), &normal(), &view(1.0), false, None);
        match (legacy, paint(tilted.centre(true).tone(RingTone::Dark), &options, &view(1.0), false, None)) {
            (PaintedCursor::SmallTip { rings: legacy, .. }, PaintedCursor::Outline { rings, centre: true, tone: RingTone::Dark, .. }) => {
                assert!(reach_of(&rings) >= PaintedCursor::SMALL_TIP_DOT - 0.01, "a readable outline minimum");
                assert_eq!(rings, legacy, "outline-only keeps the exact projected ellipse geometry");
            }
            other => panic!("a small tilted round tip stays a geometry-matched outline, not {other:?}"),
        }
        match paint(BrushCursor::new(&round_tip), &options, &view(1.0), false, None) {
            PaintedCursor::Outline { rings, .. } => assert!(reach_of(&rings) >= PaintedCursor::SMALL_TIP_DOT - 0.01),
            other => panic!("a small round tip keeps a visible outline, not {other:?}"),
        }
        match paint(BrushCursor::new(&BrushTip::round(3.0, 1.5)), &options, &view(1.0), false, None) {
            PaintedCursor::Circle { radius, .. } => assert!((radius - 1.5).abs() < 0.01, "the readable side stays a circle"),
            other => panic!("an outline-only option does not change the readable side, not {other:?}"),
        }
        assert!(
            matches!(round(3.0, 1.0), PaintedCursor::Circle { radius, .. } if (radius - 1.5).abs() < 0.01),
            "the default stays unchanged at the threshold"
        );

        let diamond = TipRings::new(vec![vec![[-0.5, 0.0], [0.0, -0.5], [0.5, 0.0], [0.0, 0.5]]]);
        let traced = |diameter| BrushTip::new(diameter, BrushTipOutline::traced(diamond.clone(), diamond.clone()));
        let small = paint(BrushCursor::new(&traced(2.0)).centre(true), &options, &view(1.0), false, None);
        match small {
            PaintedCursor::Outline { rings, centre: true, .. } => {
                assert!(reach_of(&rings) >= PaintedCursor::SMALL_TIP_DOT - 0.01, "a traced outline is grown only to the visible minimum");
                assert!(rings.iter().flatten().all(|point| point.x.is_finite() && point.y.is_finite()));
            }
            other => panic!("a small traced tip is an outline without arms, not {other:?}"),
        }
        assert!(matches!(paint(BrushCursor::new(&traced(4.0)), &options, &view(1.0), false, None), PaintedCursor::Outline { .. }));

        assert_eq!(
            paint(BrushCursor::new(&round_tip), &options, &view(1.0), true, None),
            PaintedCursor::PreciseCrosshair,
            "Caps Lock still takes precedence"
        );
        assert_eq!(
            paint(BrushCursor::new(&round_tip).painting(true), &options.show_only_crosshair_while_painting(true), &view(1.0), false, None),
            PaintedCursor::PreciseCrosshair,
            "the painting override still takes precedence"
        );
    }

    #[trial]
    fn outline_only_small_tips_with_no_drawable_ring_keep_a_visible_dot() {
        let options = normal().small_tip_crosshair_arms(false);
        let empty = BrushTip::new(4.0, BrushTipOutline::traced(TipRings::new(vec![]), TipRings::new(vec![])));
        match paint(BrushCursor::new(&empty), &options, &view(1.0), false, None) {
            PaintedCursor::Outline { rings, .. } => {
                assert!(reach_of(&rings) >= PaintedCursor::SMALL_TIP_DOT - 0.01, "an empty traced ring keeps the minimum dot")
            }
            other => panic!("an empty traced outline keeps a visible mark, not {other:?}"),
        }

        let collapsed = TipRings::new(vec![vec![[0.25, 0.0], [0.25, 0.0]]]);
        let collapsed_tip = BrushTip::new(2.0, BrushTipOutline::traced(collapsed.clone(), collapsed));
        match paint(BrushCursor::new(&collapsed_tip), &options, &view(1.0), false, None) {
            PaintedCursor::Outline { rings, .. } => {
                assert!(reach_of(&rings) >= PaintedCursor::SMALL_TIP_DOT - 0.01, "an off-centre zero-length ring becomes the visible minimum dot");
                assert!(rings.iter().flatten().all(|point| point.x.is_finite() && point.y.is_finite()));
                assert_visible_dot(&rings);
            }
            other => panic!("an off-centre zero-length outline keeps a visible dot, not {other:?}"),
        }
    }

    #[trial]
    fn an_outline_only_small_tip_puts_its_badge_beside_the_pointer_and_a_readable_one_centres_it() {
        let options = normal().small_tip_crosshair_arms(false);
        for badge in [CursorBadge::Add, CursorBadge::Subtract] {
            for diameter in [1.0, 2.0] {
                let small = paint(BrushCursor::new(&BrushTip::round(diameter, diameter / 2.0)).badge(Some(badge)), &options, &view(1.0), false, None);
                match small {
                    PaintedCursor::Outline { badge: b, badge_beside: true, .. } => assert_eq!(b, Some(badge)),
                    other => panic!("a small outline keeps its badge beside the pointer, not {other:?}"),
                }
            }
            let readable = paint(BrushCursor::new(&BrushTip::round(8.0, 4.0)).badge(Some(badge)), &options, &view(1.0), false, None);
            assert!(matches!(readable, PaintedCursor::Circle { badge: Some(_), .. }), "a readable tip centres its badge: {readable:?}");
        }
    }

    #[trial]
    fn a_small_pixel_cell_shows_inside_arms_clear_of_its_farthest_corner() {
        let cell = |side: f64| BrushTip::new(side, BrushTipOutline::pixels(DocRect::new(100.0, 100.0, 100.0 + side, 100.0 + side), false));
        let pointer = Some(Pos2::new(100.3, 100.3));
        let one = cell(1.0);
        let (extent, ring) = small_tip(&paint(BrushCursor::new(&one), &normal(), &view(1.0), false, pointer));
        let farthest = Vec2::splat(0.7).length();
        assert!((extent - farthest).abs() < 0.01 && (ring - farthest).abs() < 0.01, "the arms clear the far corner: {extent} {ring}");
        assert_eq!(paint(BrushCursor::new(&one), &normal(), &view(1.0), false, None), PaintedCursor::Crosshair, "no pointer this pass");
        let eight = cell(8.0);
        assert_eq!(
            paint(BrushCursor::new(&eight), &normal(), &view(1.0), false, pointer),
            PaintedCursor::Hidden,
            "a readable cell hides the pointer"
        );
        assert_eq!(paint(BrushCursor::new(&eight).centre(true), &normal(), &view(1.0), false, pointer), PaintedCursor::Crosshair);
        assert!(matches!(paint(BrushCursor::new(&cell(2.0)), &normal(), &view(2.0), false, pointer), PaintedCursor::Hidden), "4 points on screen");
    }

    #[trial]
    fn a_small_round_pixel_cell_is_a_disc_and_a_tiny_cell_is_at_least_the_dot() {
        let cell =
            |side: f64, round: bool| BrushTip::new(side, BrushTipOutline::pixels(DocRect::new(100.0, 100.0, 100.0 + side, 100.0 + side), round));
        // Pointer at the cell's centre: the disc reaches its radius, the square its corners.
        let centre = Some(Pos2::new(101.0, 101.0));
        let (disc, ring) = small_tip(&paint(BrushCursor::new(&cell(2.0, true)), &normal(), &view(1.0), false, centre));
        assert!((disc - 1.0).abs() < 0.01 && (ring - disc).abs() < 0.01, "a round cell is the disc inside it: {disc} {ring}");
        let (square, _) = small_tip(&paint(BrushCursor::new(&cell(2.0, false)), &normal(), &view(1.0), false, centre));
        assert!(square > disc + 0.1, "a square cell reaches its corners: {square} against {disc}");
        // A one-unit cell at zoom 0.1 is 0.1 points across: it shows as the least dot.
        for round in [false, true] {
            let (extent, ring) =
                small_tip(&paint(BrushCursor::new(&cell(1.0, round)), &normal(), &view(0.1), false, Some(Pos2::new(100.05, 100.05))));
            assert!(extent >= PaintedCursor::SMALL_TIP_DOT - 0.01 && (ring - extent).abs() < 0.01, "round {round}: {extent} {ring}");
        }
    }

    #[trial]
    fn the_precise_cursor_and_caps_lock_keep_the_precise_crosshair_and_a_badge_rides_on_a_small_tip() {
        let tip = BrushTip::round(1.0, 0.5);
        assert_eq!(paint(BrushCursor::new(&tip), &normal(), &view(1.0), true, None), PaintedCursor::PreciseCrosshair);
        assert_eq!(
            paint(BrushCursor::new(&tip), &BrushCursorOptions::new(PaintingCursor::Precise), &view(1.0), false, None),
            PaintedCursor::PreciseCrosshair
        );
        let badged = paint(BrushCursor::new(&tip).badge(Some(CursorBadge::Add)), &normal(), &view(1.0), false, None);
        assert!(matches!(badged, PaintedCursor::SmallTip { badge: Some(CursorBadge::Add), .. }), "{badged:?}");
    }

    #[trial]
    fn a_small_tip_takes_the_outline_weight_and_the_ring_tone() {
        let tip = BrushTip::round(2.0, 1.0);
        let options = normal().outline_weight(OutlineWeight::Thin);
        let small = paint(BrushCursor::new(&tip).tone(RingTone::Dark), &options, &view(1.0), false, None);
        assert!(matches!(small, PaintedCursor::SmallTip { weight: OutlineWeight::Thin, tone: RingTone::Dark, .. }), "{small:?}");
    }
}
