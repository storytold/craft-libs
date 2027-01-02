//! The canvas view's mapping between document and screen.

use craft_behavior::CanvasView;
use craft_behavior::canvas::{ZoomFloor, ZoomScheme, zoom};
use emath::{Rect as ScreenRect, pos2, vec2};
use kurbo::{Point, Rect, Size};

fn view() -> CanvasView {
    CanvasView::new(ScreenRect::from_min_max(pos2(40.0, 30.0), pos2(840.0, 630.0)), Point::new(500.0, 400.0), 0.75)
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn a_document_point_survives_the_trip_to_the_screen_and_back() {
    let views = [
        view(),
        view().rotation(33.0),
        view().rotation(-120.0).flip_x(true),
        view().aspect(2.0).flip_x(true),
        view().rotation(90.0).aspect(0.5),
        view().rotation(217.5).flip_x(true).aspect(1.5),
    ];
    for view in views {
        for p in [Point::new(0.0, 0.0), Point::new(512.0, 300.0), Point::new(-40.0, 1200.0)] {
            let back = view.to_doc(view.to_screen(p));
            assert!(near(back.x, p.x) && near(back.y, p.y), "{p:?} came back as {back:?} through {view:?}");
        }
    }
}

#[test]
fn quarter_turns_map_a_rect_to_an_axis_aligned_quad() {
    let doc = Rect::new(10.0, 20.0, 310.0, 220.0);
    for turns in 0..8 {
        for flip in [false, true] {
            let quad = view().rotation(90.0 * f64::from(turns)).flip_x(flip).aspect(1.25).quad(doc);
            for i in 0..4 {
                let (a, b) = (quad[i], quad[(i + 1) % 4]);
                assert!(a.x == b.x || a.y == b.y, "edge {i} of turn {turns} (flip {flip}) is slanted: {a:?} to {b:?}");
            }
        }
    }
    let turned = view().rotation(30.0).quad(doc);
    assert!(turned[0].x != turned[1].x && turned[0].y != turned[1].y, "a 30 degree turn slants the edges");
}

#[test]
fn fit_and_fill_measure_the_stretched_document() {
    let size = Size::new(1000.0, 500.0);
    let rect = |w: f32, h: f32| ScreenRect::from_min_size(pos2(0.0, 0.0), vec2(w, h));
    let stage = |aspect: f64, rect: ScreenRect| CanvasView::new(rect, Point::new(0.0, 0.0), 1.0).aspect(aspect);

    // Fit keeps 20 points of margin per side: 1000 points across for a 1000 px wide document, 2000 shown at aspect 2.
    let (mut square, mut wide) = (stage(1.0, rect(1040.0, 800.0)), stage(2.0, rect(1040.0, 800.0)));
    zoom::fit(&mut square, size, 1.0, 20.0, &ZoomScheme::PHOTOSHOP);
    zoom::fit(&mut wide, size, 1.0, 20.0, &ZoomScheme::PHOTOSHOP);
    assert!(near(square.zoom, 1.0), "{}", square.zoom);
    assert!(near(wide.zoom, 0.5), "{}", wide.zoom);
    assert!(near(wide.center.x, 500.0) && near(wide.center.y, 250.0), "{:?}", wide.center);

    // On a square rect the height limits fill at both aspects; the 1000 by 400 rect below is where the stretched width decides.
    let (mut square, mut wide) = (stage(1.0, rect(1000.0, 1000.0)), stage(2.0, rect(1000.0, 1000.0)));
    zoom::fill(&mut square, size, 1.0, &ZoomScheme::PHOTOSHOP);
    zoom::fill(&mut wide, size, 1.0, &ZoomScheme::PHOTOSHOP);
    assert!(near(square.zoom, 2.0) && near(wide.zoom, 2.0), "{} {}", square.zoom, wide.zoom);
    // A wide rect: the unstretched document is limited by its width, the stretched one by its height.
    let (mut square, mut wide) = (stage(1.0, rect(1000.0, 400.0)), stage(2.0, rect(1000.0, 400.0)));
    zoom::fill(&mut square, size, 1.0, &ZoomScheme::PHOTOSHOP);
    zoom::fill(&mut wide, size, 1.0, &ZoomScheme::PHOTOSHOP);
    assert!(near(square.zoom, 1.0), "{}", square.zoom);
    assert!(near(wide.zoom, 0.8), "{}", wide.zoom);
    assert!(near(wide.center.x, 500.0) && near(wide.center.y, 250.0), "{:?}", wide.center);
}

#[test]
fn a_scheme_steps_and_clamps_in_its_own_units_about_its_hundred() {
    let (small, big) = (Size::new(100.0, 100.0), Size::new(10_000.0, 10_000.0));

    let illustrator = ZoomScheme::ILLUSTRATOR;
    let up = illustrator.step(1.0, 1, big);
    assert!(near(up, 1.5), "{up}");
    assert!(near(illustrator.step(up, -1, big), 1.0), "a step in then out returns to the rung");
    assert!(near(illustrator.min(small), 0.0313) && near(illustrator.min(big), 0.0313), "a fixed floor ignores the document");

    let photoshop = ZoomScheme::PHOTOSHOP;
    assert!(near(photoshop.min(small), 0.02), "{}", photoshop.min(small));
    assert!(photoshop.min(big) < photoshop.min(small), "the floor follows the shorter side");

    let doubled = photoshop.with_hundred(2.0);
    for device in [0.5, 3.0, 40.0] {
        assert!(near(doubled.device(doubled.percent(device)), device), "{device}");
    }
    assert!(near(doubled.step(2.0, 1, small), 4.0), "the rung after the scheme's 100 % is the next rung times it");
    assert!(near(photoshop.clamp(f64::NAN, small), 1.0) && near(doubled.clamp(f64::NAN, small), 2.0), "a non-finite zoom is 100 %");
}

#[test]
fn the_least_zoom_stays_between_its_limits_and_a_document_opens_on_a_rung_below_its_fit() {
    let photoshop = ZoomScheme::PHOTOSHOP;
    let least = |w: f64, h: f64| photoshop.min(Size::new(w, h));
    let (tiny, small) = (least(1.0, 1.0), least(10.0, 10.0));
    assert!(tiny < 1.0 && near(tiny, least(2.0, 2.0)) && near(tiny, least(1.0, 100.0)), "a tiny document still zooms out below 100 %: {tiny}");
    assert!(small > least(20.0, 20.0) && small < tiny, "between the limits the shorter side decides");
    let (long, longer) = (least(30_000.0, 2_500.0), least(40_000.0, 8_000.0));
    assert!(long > 0.0 && (long - longer).abs() <= 1e-9, "documents with shorter sides above 2000 px stop at one least zoom: {long} {longer}");
    let one = Size::new(1.0, 1.0);
    assert!(near(photoshop.step(photoshop.step(1.0, -1, one), -1, one), tiny), "zoom out reaches the cap");

    let big = Size::new(3000.0, 2000.0);
    for fit in [0.4505, 0.30033, 0.0901, 0.9864] {
        let open = photoshop.rung_at_or_below(fit, big);
        assert!(open <= fit && photoshop.step(open, 1, big) > fit, "{fit} opens on the greatest rung not above it: {open}");
    }
    assert!(near(photoshop.rung_at_or_below(0.99999, big), 1.0), "a fit a hair below a rung counts as on it");
    let sparse = ZoomScheme::new(&[0.5, 1.0], ZoomFloor::Fixed(0.1), 1.0);
    assert!(near(sparse.rung_at_or_below(0.3, big), sparse.min(big)), "a fit below every rung opens at the least zoom");
    let raised = Size::new(300_000.0, 10.0);
    assert!(near(photoshop.rung_at_or_below(photoshop.min(raised), raised), photoshop.min(raised)), "a fit at the least zoom opens there");
}

#[test]
fn size_adapters_keep_signed_fill_dimensions() {
    let scheme = ZoomScheme::PHOTOSHOP;
    for size in [Size::new(100.0, 200.0), Size::new(-100.0, 200.0), Size::new(100.0, -200.0), Size::new(-100.0, -200.0), Size::ZERO] {
        let mut shown = view();
        zoom::fill(&mut shown, size, 1.0, &scheme);
        assert_eq!(shown.center, Point::new(size.width / 2.0, size.height / 2.0), "{size:?}");
        let expected = scheme.clamp((800.0 / size.width).max(600.0 / size.height), size);
        assert!(near(shown.zoom, expected), "{size:?}: {shown:?}, expected {expected}");
    }
}

#[test]
fn size_adapters_keep_invalid_wheel_dimensions_unclamped() {
    let view = view();
    let pointer = view.to_screen(Point::new(-50.0, 250.0));
    for size in [Size::new(-100.0, 200.0), Size::new(100.0, -200.0), Size::ZERO, Size::new(f64::INFINITY, 200.0), Size::new(f64::NAN, 200.0)] {
        assert_eq!(zoom::wheel_anchor(&view, pointer, size), pointer, "{size:?}");
    }
    let nearest = zoom::wheel_anchor(&view, pointer, Size::new(100.0, 200.0));
    assert!(nearest.distance(view.to_screen(Point::new(0.0, 200.0))) < 0.01);
    assert_ne!(nearest, pointer);
}

#[test]
fn a_widened_scheme_steps_down_from_the_callers_range_as_the_scheme_it_was_made_from() {
    let own = ZoomScheme::new(&[0.5, 1.0], ZoomFloor::Fixed(0.1), 1.0);
    let wide = own.widened(4.0, 16.0);
    let size = Size::new(100.0, 100.0);
    let range = 0.1..=16.0;
    for from in [1.5, 2.0, 3.0, 4.0] {
        assert_eq!(wide.step_in_range(from, -1, range.clone()), own.step_in_range(from, -1, range.clone()), "down from {from}");
    }
    assert!(near(wide.step_in_range(2.0, -1, range), 1.0));
    // The scheme's own range still ends at the greatest zoom it had: a step down from above it lands on the rung below it.
    assert!(near(wide.step(2.0, -1, size), 0.5));
    assert!(near(wide.step(1.0, -1, size), 0.5));
}
