//! The straight-line preview: the Shift-click line and the smoothing string over a halo, and the brush leash in the
//! app's colour with no halo.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_ui::canvas::Canvas;
use craft_ui::canvas_controls::StraightLinePreview;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::style::DataColor;
use craft_ui::testing::{Frames, layout, trial};
use egui::{Color32, Pos2, Vec2};

const ROOM: Vec2 = Vec2::new(400.0, 300.0);
const LEASH: Color32 = Color32::from_rgb(255, 74, 255);

/// The stroke colours of the lines one frame paints with the preview from (40, 40) to (300, 200).
fn line_colours(color: Option<DataColor>) -> Vec<Color32> {
    let mut frames = Frames::new();
    let room = egui::Rect::from_min_size(Pos2::ZERO, ROOM);
    let show = |ui: &mut egui::Ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(200.0, 150.0), 1.0);
        let _ = Canvas::new("Document").view(view).show(ui, |ui, body| {
            let mut line = StraightLinePreview::new("Leash", Point::new(40.0, 40.0), Point::new(300.0, 200.0));
            if let Some(color) = color {
                line = line.color(color);
            }
            line.show_at(ui, body.rect);
        });
    };
    for _ in 0..3 {
        frames.frame(Vec::new(), |ui| layout::in_region(ui, room, |ui| show(ui)));
    }
    frames
        .frame_shapes(|ui| layout::in_region(ui, room, |ui| show(ui)))
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Path(path) if !path.closed && path.points.len() == 2 => match path.stroke.color {
                egui::epaint::ColorMode::Solid(colour) => Some(colour),
                _ => None,
            },
            egui::Shape::LineSegment { stroke, .. } => Some(stroke.color),
            _ => None,
        })
        .filter(|colour| colour.a() > 0)
        .collect()
}

#[trial]
fn a_coloured_line_is_one_stroke_in_that_colour_without_the_halo() {
    let themed = line_colours(None);
    assert!(themed.len() >= 2, "the themed line paints a halo under the line: {themed:?}");
    assert!(!themed.contains(&LEASH));
    let leash = line_colours(Some(DataColor::new(LEASH)));
    assert_eq!(leash, vec![LEASH], "the leash is only its own colour, with no halo");
}

/// The rings one frame paints with a leash from (40, 40) to `to`, ringed `ring` document units, at zoom 2 and
/// `aspect`: each closed outline in the leash colour as its centre and its half width and half height on screen.
fn rings(to: Point, ring: Option<f64>, aspect: f64) -> Vec<(Pos2, Vec2)> {
    let mut frames = Frames::new();
    let room = egui::Rect::from_min_size(Pos2::ZERO, ROOM);
    let show = |ui: &mut egui::Ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(100.0, 75.0), 2.0).aspect(aspect);
        let _ = Canvas::new("Document").view(view).show(ui, |ui, body| {
            let mut line = StraightLinePreview::new("Leash", Point::new(40.0, 40.0), to).color(DataColor::new(LEASH));
            if let Some(ring) = ring {
                line = line.ring(ring);
            }
            line.show_at(ui, body.rect);
        });
    };
    for _ in 0..3 {
        frames.frame(Vec::new(), |ui| layout::in_region(ui, room, |ui| show(ui)));
    }
    frames
        .frame_shapes(|ui| layout::in_region(ui, room, |ui| show(ui)))
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Path(path) if path.closed && path.stroke.color == egui::epaint::ColorMode::Solid(LEASH) => {
                let bounds = egui::Rect::from_points(&path.points);
                Some((bounds.center(), bounds.size() / 2.0))
            }
            egui::Shape::Circle(circle) if circle.stroke.color == LEASH => Some((circle.center, Vec2::splat(circle.radius))),
            _ => None,
        })
        .collect()
}

#[trial]
fn a_ring_circles_the_brush_end_at_its_reach_on_screen_even_before_the_string_is_taut() {
    assert!(rings(Point::new(60.0, 40.0), None, 1.0).is_empty(), "no ring unless asked for");
    // The pointer still at the brush end: no line, but the ring shows.
    let still = rings(Point::new(40.0, 40.0), Some(30.0), 1.0);
    assert_eq!(still.len(), 1, "{still:?}");
    let pulled = rings(Point::new(60.0, 40.0), Some(30.0), 1.0);
    assert_eq!(pulled.len(), 1, "{pulled:?}");
    let (centre, half) = pulled[0];
    assert!(centre.distance(still[0].0) < 0.5, "centred on the brush end, not the pointer");
    // 30 document units at zoom 2 reach farther on screen than the 20 units to the pointer.
    let pointer_on_screen = 20.0 * 2.0;
    assert!(half.x > pointer_on_screen && half.y > pointer_on_screen, "the ring reaches past the slack pointer: {half:?}");
    assert!(rings(Point::new(60.0, 40.0), Some(f64::NAN), 1.0).is_empty(), "a radius that is not finite draws nothing");
}

#[trial]
fn under_a_pixel_aspect_the_ring_is_the_document_circle_as_the_view_shows_it() {
    let square = rings(Point::new(40.0, 40.0), Some(30.0), 1.0);
    let wide = rings(Point::new(40.0, 40.0), Some(30.0), 2.0);
    assert_eq!((square.len(), wide.len()), (1, 1), "{square:?} {wide:?}");
    let (square, wide) = (square[0].1, wide[0].1);
    assert!((square.x - square.y).abs() < 1.0, "a round ring on square pixels: {square:?}");
    assert!(wide.x > wide.y * 1.5, "wide pixels stretch the ring across: {wide:?}");
}
