//! The guide lines through a dragged point in the Curves graph of the Properties layout.

use craft_imaging::ui::adjust::{AdjustContext, CurvesPanel, ToneChannels, ToneCurves, ToneSpace};
use craft_imaging::ui::curve::Curve;
use craft_ui::contract::Bind;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Shape, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const SNAP: f32 = 1.0;

fn rig(channel: usize) -> Fixture {
    let mut value = ToneCurves::identity(&ToneChannels::of(ToneSpace::Rgb, false));
    for curve in &mut value.curves {
        *curve = Curve::smooth(vec![[0.0, 0.0], [104.0, 154.0], [255.0, 255.0]]);
    }
    let value = Rc::new(RefCell::new(value));
    let channel = Rc::new(Cell::new(channel));
    let mut fixture = Fixture::new(move |ui| {
        let mut next = value.borrow().clone();
        let mut shown = channel.get();
        CurvesPanel::new("Curves", Bind::bound(&mut next), ToneChannels::of(ToneSpace::Rgb, false))
            .channel(Bind::bound(&mut shown))
            .context(AdjustContext::properties(true))
            .show(ui);
        channel.set(shown);
        *value.borrow_mut() = next;
    });
    fixture.room(vec2(300.0, 1000.0)).settle();
    fixture
}

/// The end points mark the corners of the plot.
fn area(fixture: &Fixture) -> Rect {
    let first = fixture.by_label("Point 1 of 3").expect("first point").center();
    let last = fixture.by_label("Point 3 of 3").expect("last point").center();
    Rect::from_min_max(pos2(first.x, last.y), pos2(last.x, first.y))
}

/// Vertical and horizontal lines that cross the whole plot, inside its border.
fn rules(shapes: &[Shape], area: Rect) -> (usize, usize) {
    let near = |a: f32, b: f32| (a - b).abs() <= SNAP;
    let lines: Vec<[Pos2; 2]> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::LineSegment { points, .. } => Some(*points),
            Shape::Path(path) if path.points.len() == 2 => Some([path.points[0], path.points[1]]),
            _ => None,
        })
        .collect();
    let vertical = lines
        .iter()
        .filter(|[a, b]| {
            near(a.x, b.x)
                && a.x > area.left() + SNAP
                && a.x < area.right() - SNAP
                && near(a.y.min(b.y), area.top())
                && near(a.y.max(b.y), area.bottom())
        })
        .count();
    let horizontal = lines
        .iter()
        .filter(|[a, b]| {
            near(a.y, b.y)
                && a.y > area.top() + SNAP
                && a.y < area.bottom() - SNAP
                && near(a.x.min(b.x), area.left())
                && near(a.x.max(b.x), area.right())
        })
        .count();
    (vertical, horizontal)
}

#[trial]
fn a_point_drag_in_properties_draws_both_lines_until_the_release() {
    for channel in [0, 1] {
        let mut fixture = rig(channel);
        let plot = area(&fixture);
        let (vertical, horizontal) = rules(&fixture.frame_shapes(), plot);
        let point = fixture.by_label("Point 2 of 3").expect("middle point").center();
        fixture.frame(vec![moved(point)]).frame(vec![press(point)]);
        let dragged = point + vec2(18.0, -24.0);
        let shapes = fixture.frame_shapes_with(vec![moved(dragged)]);
        assert_eq!(rules(&shapes, plot), (vertical + 1, horizontal + 1), "channel {channel}: both lines");
        fixture.frame(vec![release(dragged)]).settle();
        assert_eq!(rules(&fixture.frame_shapes(), plot), (vertical, horizontal), "channel {channel}: the selected point has no lines");
    }
}
