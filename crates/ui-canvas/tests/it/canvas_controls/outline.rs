//! `path_runs` and `line_run`: the screen polylines a path outline is stroked from, and how a closed one is stroked.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{BezPath, Point, Rect as DocRect, Shape as _, Size};
use craft_ui::canvas::Canvas;
use craft_ui::canvas_controls::{HoverOutline, HoverRectLine, HoverShape, Marquee, MarqueeLook, SelectionOutline, line_run, path_runs};
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::style::DataColor;
use craft_ui::testing::{Fixture, trial};
use egui::epaint::{ColorMode, Mesh, TessellationOptions, Tessellator};
use egui::{Color32, Pos2, Rect, Shape, vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

fn view() -> CanvasView {
    CanvasView::new(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0)), Point::new(200.0, 150.0), 1.0)
}

#[trial]
fn a_curve_far_larger_than_the_screen_flattens_to_a_bounded_run() {
    let far = Point::new(1e40, 0.0);
    let mut path = BezPath::new();
    path.move_to(far);
    path.curve_to(far, Point::new(20.0, 20.0), Point::new(20.0, 20.0));
    path.curve_to((60.0, 20.0), (60.0, 120.0), (40.0, 120.0));
    let runs = path_runs(&view(), &path);
    assert_eq!(runs.len(), 1);
    assert!(runs[0].0.len() < 10_000);
}

#[trial]
fn a_non_finite_segment_breaks_the_run_and_the_rest_still_draws() {
    let mut path = BezPath::new();
    path.move_to((10.0, 10.0));
    path.line_to((50.0, 10.0));
    path.line_to((f64::NAN, 10.0));
    path.line_to((50.0, 80.0));
    path.line_to((90.0, 80.0));
    let runs = path_runs(&view(), &path);
    assert_eq!(runs.len(), 2);
    assert!(runs.iter().flat_map(|(points, _)| points).all(|p| p.x.is_finite() && p.y.is_finite()));
}

/// What the outline trial's canvas shows: the host's side of the `revision` contract.
struct Shown {
    paths: Vec<BezPath>,
    revision: u64,
    centre: Point,
}

const RED: Color32 = Color32::RED;

/// A closed rectangle path of `width` by `height` document units at `at`.
fn rect_path(at: Point, width: f64, height: f64) -> BezPath {
    DocRect::new(at.x, at.y, at.x + width, at.y + height).to_path(0.1)
}

/// The vertices of every line the outline strokes in `RED` in one frame.
fn outline_lines(fixture: &mut Fixture) -> Vec<Vec<Pos2>> {
    fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Path(path) if path.stroke.color == ColorMode::Solid(RED) => Some(path.points),
            _ => None,
        })
        .collect()
}

/// `lines` moved by `by` points.
fn moved(lines: &[Vec<Pos2>], by: egui::Vec2) -> Vec<Vec<Pos2>> {
    lines.iter().map(|line| line.iter().map(|p| *p + by).collect()).collect()
}

fn assert_same(got: &[Vec<Pos2>], want: &[Vec<Pos2>], what: &str) {
    let close =
        got.len() == want.len() && got.iter().zip(want).all(|(a, b)| a.len() == b.len() && a.iter().zip(b).all(|(p, q)| (*p - *q).length() < 1e-2));
    assert!(close, "{what}: {got:?} against {want:?}");
}

/// The outline trial's zoom: no whole number of device pixels per document unit, so the canvas shows the view as it is
/// set (`pixel_aligned`) and a pan by a fraction of a pixel reaches the outline.
const ZOOM: f64 = 1.5;

#[trial]
fn a_selection_outline_keeps_its_shapes_while_its_revision_holds_and_follows_a_whole_pixel_pan() {
    let first = vec![rect_path(Point::new(1980.0, 1980.0), 40.0, 30.0)];
    let second = vec![rect_path(Point::new(1950.0, 1950.0), 10.0, 20.0)];
    let state = Rc::new(RefCell::new(Shown { paths: first.clone(), revision: 1, centre: Point::new(2000.0, 2000.0) }));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let state = shown.borrow();
        let view = CanvasView::new(ui.available_rect_before_wrap(), state.centre, ZOOM);
        let _ = Canvas::new("Document").document(Size::new(4000.0, 4000.0)).view(view).show(ui, |ui, body| {
            let _ = SelectionOutline::solid("Selected", &state.paths).color(DataColor::new(RED)).revision(state.revision).show_at(ui, body.rect);
        });
    });
    fixture.settle();
    let built = outline_lines(&mut fixture);
    assert!(!built.is_empty(), "the outline strokes its path");

    state.borrow_mut().paths = second;
    assert_same(&outline_lines(&mut fixture), &built, "the revision holds, so the first paths' shapes stay");

    state.borrow_mut().revision = 2;
    let rebuilt = outline_lines(&mut fixture);
    assert_ne!(rebuilt, built, "a new revision builds the new paths");

    // The first paths come back but the revision stays: only a translation of the kept shapes gives the second
    // paths' lines moved left by the pan.
    {
        let mut state = state.borrow_mut();
        state.paths = first;
        state.centre.x += 8.0;
    }
    assert_same(&outline_lines(&mut fixture), &moved(&rebuilt, vec2(-8.0 * ZOOM as f32, 0.0)), "a pan by whole pixels moves the kept shapes");

    // A pan that is not whole device pixels builds again: the first paths, at the panned view.
    state.borrow_mut().centre.x += 0.3;
    assert_same(&outline_lines(&mut fixture), &moved(&built, vec2(-8.3 * ZOOM as f32, 0.0)), "a pan by a fraction rebuilds");
}

/// The corners of a closed outline whose corner at (300, 151) turns back nearly on itself.
const SPIKED: [(f64, f64); 3] = [(100.0, 150.0), (300.0, 151.0), (100.0, 152.0)];

fn spiked_path() -> BezPath {
    let mut path = BezPath::new();
    path.move_to(SPIKED[0]);
    path.line_to(SPIKED[1]);
    path.line_to(SPIKED[2]);
    path.close_path();
    path
}

#[trial]
fn a_shared_hover_path_reuses_its_mesh_until_the_path_view_or_colour_changes() {
    let centre = Point::new(2000.0, 2000.0);
    let path = craft_behavior::kurbo::Affine::translate((1800.0, 1850.0)) * spiked_path();
    let state = Rc::new(RefCell::new((Arc::new(path), centre, RED)));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let (path, centre, color) = &*shown.borrow();
        let view = CanvasView::new(ui.available_rect_before_wrap(), *centre, ZOOM);
        let _ = Canvas::new("Document").document(Size::new(4000.0, 4000.0)).view(view).show(ui, |ui, body| {
            let _ = HoverOutline::new("Object", Some(HoverShape::SharedPath(Arc::clone(path)))).color(DataColor::new(*color)).show_at(ui, body.rect);
        });
    });
    let mesh = |fixture: &mut Fixture, color| {
        fixture
            .frame_shapes()
            .into_iter()
            .find_map(|shape| match shape {
                Shape::Mesh(mesh) if mesh.vertices.iter().any(|vertex| vertex.color == color) => Some(mesh),
                _ => None,
            })
            .expect("the hover path paints its layer colour")
    };
    fixture.settle();
    let first = mesh(&mut fixture, RED);
    assert!(Arc::ptr_eq(&first, &mesh(&mut fixture, RED)), "the same hover and view share the mesh");

    state.borrow_mut().0 = Arc::new(rect_path(Point::new(1980.0, 1990.0), 30.0, 20.0));
    let reshaped = mesh(&mut fixture, RED);
    assert_ne!(first.calc_bounds(), reshaped.calc_bounds(), "a new path moves the painted outline");

    state.borrow_mut().1.x += 12.0;
    let panned = mesh(&mut fixture, RED);
    assert!(panned.calc_bounds().left() < reshaped.calc_bounds().left(), "panning moves the reused geometry to the new view");

    state.borrow_mut().2 = Color32::BLUE;
    let recolored = mesh(&mut fixture, Color32::BLUE);
    assert_eq!(panned.calc_bounds(), recolored.calc_bounds(), "changing the layer colour keeps the outline geometry");
}

/// The shapes of one frame of `paint` on a canvas that shows the document unscaled.
fn canvas_shapes(paint: impl Fn(&mut egui::Ui, Rect) + 'static) -> Vec<Shape> {
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(200.0, 150.0), 1.0);
        let _ = Canvas::new("Document").document(Size::new(400.0, 300.0)).view(view).show(ui, |ui, body| paint(ui, body.rect));
    });
    fixture.settle();
    fixture.frame_shapes()
}

/// The number of lines stroked in `RED` among `shapes`, and the farthest any of them reaches past the box of its own
/// points once tessellated, in line widths.
fn red_reach(shapes: Vec<Shape>) -> (usize, f32) {
    let options = TessellationOptions { feathering: false, coarse_tessellation_culling: false, ..Default::default() };
    let mut tessellator = Tessellator::new(1.0, options, [1, 1], Vec::new());
    let (mut lines, mut farthest) = (0, 0.0_f32);
    for shape in shapes {
        let Shape::Path(path) = &shape else { continue };
        if path.stroke.color != ColorMode::Solid(RED) {
            continue;
        }
        let (bounds, width) = (Rect::from_points(&path.points), path.stroke.width);
        let mut mesh = Mesh::default();
        tessellator.tessellate_shape(shape.clone(), &mut mesh);
        let reach = mesh.vertices.iter().map(|vertex| (bounds.min - vertex.pos).max(vertex.pos - bounds.max).max(egui::Vec2::ZERO).length());
        lines += 1;
        farthest = farthest.max(reach.fold(0.0, f32::max) / width);
    }
    (lines, farthest)
}

/// SVG's default miter limit of 4 widths puts a corner's outer point at most 2 widths from the corner.
const MITER_REACH: f32 = 2.0;

#[trial]
fn outlines_of_a_corner_that_turns_back_on_itself_stay_near_the_shape() {
    let red = DataColor::new(RED);
    type Paint = Box<dyn Fn(&mut egui::Ui, Rect)>;
    let cases: [(&str, Paint); 5] = [
        (
            "solid selection",
            Box::new(move |ui, at| {
                let _ = SelectionOutline::solid("Selected", &[spiked_path()]).color(red).show_at(ui, at);
            }),
        ),
        (
            "faint selection",
            Box::new(move |ui, at| {
                let _ = SelectionOutline::faint("Editable", &[spiked_path()]).color(red).show_at(ui, at);
            }),
        ),
        (
            "key outline",
            Box::new(move |ui, at| {
                let _ = SelectionOutline::solid("Selected", &[]).key(&spiked_path()).color(red).show_at(ui, at);
            }),
        ),
        (
            "hover outline",
            Box::new(move |ui, at| {
                let _ = HoverOutline::new("Object", Some(HoverShape::Path(spiked_path()))).color(red).show_at(ui, at);
            }),
        ),
        (
            "lasso",
            Box::new(move |ui, at| {
                let _ = Marquee::polygon("Lasso", SPIKED.map(Point::from)).look(MarqueeLook::Contrast(red)).show_at(ui, at);
            }),
        ),
    ];
    let mut faults = Vec::new();
    for (name, paint) in cases {
        let (lines, farthest) = red_reach(canvas_shapes(paint));
        if lines == 0 {
            faults.push(format!("the {name} strokes nothing"));
        } else if farthest > MITER_REACH + 1e-3 {
            faults.push(format!("the {name} reaches {farthest} line widths past the shape"));
        }
    }
    assert!(faults.is_empty(), "{faults:?}");
}

/// The widths of the lines among `shapes`, split into those left and right of the middle of all of them.
fn widths_by_side(shapes: Vec<Shape>) -> (Vec<f32>, Vec<f32>) {
    let lines: Vec<(Rect, f32)> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Path(path) => Some((Rect::from_points(&path.points), path.stroke.width)),
            Shape::LineSegment { points, stroke } => Some((Rect::from_points(points), stroke.width)),
            _ => None,
        })
        .collect();
    let all = lines.iter().fold(Rect::NOTHING, |all, (bounds, _)| all.union(*bounds));
    let (left, right): (Vec<_>, Vec<_>) = lines.into_iter().partition(|(bounds, _)| bounds.center().x < all.center().x);
    (left.into_iter().map(|(_, width)| width).collect(), right.into_iter().map(|(_, width)| width).collect())
}

fn narrowest(widths: &[f32]) -> f32 {
    widths.iter().copied().fold(f32::INFINITY, f32::min)
}

#[trial]
fn the_key_outline_is_at_least_twice_as_heavy_as_the_selection_line_in_every_look() {
    #[derive(Clone, Copy)]
    enum Look {
        Solid,
        Dashed,
        Faint,
    }
    let red = Some(DataColor::new(RED));
    let looks = [
        ("solid, overlay color", Look::Solid, None),
        ("solid, layer color", Look::Solid, red),
        ("dashed, layer color", Look::Dashed, red),
        ("faint, layer color", Look::Faint, red),
    ];
    let mut faults = Vec::new();
    for (name, look, color) in looks {
        let (left, right) = widths_by_side(canvas_shapes(move |ui, at| {
            let paths = [rect_path(Point::new(40.0, 40.0), 100.0, 80.0)];
            let key = rect_path(Point::new(260.0, 40.0), 100.0, 80.0);
            let outline = match look {
                Look::Solid => SelectionOutline::solid("Selected", &paths),
                Look::Dashed => SelectionOutline::dashed("Selected", &paths),
                Look::Faint => SelectionOutline::faint("Selected", &paths),
            }
            .key(&key);
            let _ = match color {
                Some(color) => outline.color(color),
                None => outline,
            }
            .show_at(ui, at);
        }));
        let (line, key) = (narrowest(&left), narrowest(&right));
        if left.is_empty() || right.is_empty() {
            faults.push(format!("{name}: the selection or the key strokes nothing"));
        } else if key < 2.0 * line {
            faults.push(format!("{name}: the key line is {key} wide over a selection line {line} wide"));
        } else if color.is_none() && right.iter().all(|&width| width <= key) {
            faults.push(format!("{name}: the key line has no halo past it"));
        }
    }
    assert!(faults.is_empty(), "{faults:?}");
}

#[trial]
fn a_closed_run_stays_closed_unless_a_corner_turns_back_past_the_miter_limit() {
    let square = vec![Pos2::new(0.0, 0.0), Pos2::new(10.0, 0.0), Pos2::new(10.0, 10.0), Pos2::new(0.0, 10.0)];
    assert_eq!(line_run(square.clone(), true), (square.clone(), true), "right-angle corners keep the closed join");
    assert_eq!(line_run(square.clone(), false), (square, false), "an open run is left as it is");

    let spiked: Vec<Pos2> = SPIKED.iter().map(|&(x, y)| Pos2::new(x as f32, y as f32)).collect();
    let (points, closed) = line_run(spiked.clone(), true);
    assert!(!closed, "a corner that turns back is stroked as an open line");
    assert_eq!(&points[1..points.len() - 1], &spiked[..], "every corner stays, in order, inside the open line");
    assert_seam_on_straight_edge(&points);

    // The closing edge has no length here, so the seam moves to the next edge.
    let mut ends_at_start = spiked.clone();
    ends_at_start.push(spiked[0]);
    let (points, closed) = line_run(ends_at_start, true);
    assert!(!closed);
    assert_seam_on_straight_edge(&points);
}

/// The open line `points` starts and ends at one point, inside an edge: the two ends leave it in one direction, so
/// they meet square and no corner loses its join.
fn assert_seam_on_straight_edge(points: &[Pos2]) {
    let n = points.len();
    assert!(n >= 4 && points[0] == points[n - 1], "the open line ends where it starts: {points:?}");
    let (into, out) = ((points[0] - points[n - 2]).normalized(), (points[1] - points[0]).normalized());
    assert!(into.dot(out) > 0.999, "the seam lies on a straight edge: {points:?}");
}

/// The layer of the edge-pixel trials: 200 by 150 document pixels at (400, 300), the case the reference measured.
const LAYER: DocRect = DocRect::new(400.0, 300.0, 600.0, 450.0);

/// The shapes of one frame of `paint` on a 1000 by 800 document centred on [`LAYER`] at `zoom`.
fn layer_canvas_shapes(zoom: f64, paint: impl Fn(&mut egui::Ui, Rect) + 'static) -> Vec<Shape> {
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(500.0, 375.0), zoom);
        let _ = Canvas::new("Document").document(Size::new(1000.0, 800.0)).view(view).show(ui, |ui, body| paint(ui, body.rect));
    });
    fixture.settle();
    fixture.frame_shapes()
}

/// The one line stroked in `RED` among `shapes`: the box its points trace, the box its tessellated ink covers, its
/// width, and how many red lines there were.
fn red_line(shapes: Vec<Shape>) -> (Rect, Rect, f32, usize) {
    let lines: Vec<_> = shapes
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Path(path) if path.stroke.color == ColorMode::Solid(RED) => Some(path),
            _ => None,
        })
        .collect();
    let line = lines.first().expect("the frame strokes a red line").clone();
    let options = TessellationOptions { feathering: false, coarse_tessellation_culling: false, ..Default::default() };
    let mut tessellator = Tessellator::new(1.0, options, [1, 1], Vec::new());
    let mut mesh = Mesh::default();
    tessellator.tessellate_shape(Shape::Path(line.clone()), &mut mesh);
    let ink = Rect::from_points(&mesh.vertices.iter().map(|vertex| vertex.pos).collect::<Vec<_>>());
    (Rect::from_points(&line.points), ink, line.stroke.width, lines.len())
}

/// The screen box of [`LAYER`]'s own edge at `zoom`: the `Path` arm strokes the path it is given centred, so the box of
/// its points is the layer's edge on the screen.
fn layer_edge(zoom: f64) -> Rect {
    let red = DataColor::new(RED);
    red_line(layer_canvas_shapes(zoom, move |ui, at| {
        let _ = HoverOutline::new("Edge", Some(HoverShape::Path(LAYER.to_path(0.1)))).color(red).show_at(ui, at);
    }))
    .0
}

/// The `Rect` arm's red line for [`LAYER`] at `zoom`, drawn with `line`.
fn layer_rect_line(zoom: f64, line: HoverRectLine) -> (Rect, Rect, f32, usize) {
    let red = DataColor::new(RED);
    red_line(layer_canvas_shapes(zoom, move |ui, at| {
        let _ = HoverOutline::new("Rollover", Some(HoverShape::Rect(LAYER))).color(red).rect_line(line).show_at(ui, at);
    }))
}

/// `screen`, a point on the canvas whose layer edge box is `edge`, in document pixels at `zoom`.
fn doc_at(edge: Rect, zoom: f64, screen: Pos2) -> (f64, f64) {
    (LAYER.x0 + f64::from(screen.x - edge.min.x) / zoom, LAYER.y0 + f64::from(screen.y - edge.min.y) / zoom)
}

fn assert_near(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1e-3, "{what}: {got} against {want}");
}

#[trial]
fn an_edge_pixel_rect_line_covers_the_layers_first_and_last_pixel_row_and_column() {
    let edge = layer_edge(1.0);
    let (traced, ink, width, lines) = layer_rect_line(1.0, HoverRectLine::EdgePixels);
    assert_eq!(lines, 1, "one line and no halo");
    assert_eq!(width, 1.0, "one pixel wide on a screen of one pixel per point");
    let (min, max) = (doc_at(edge, 1.0, ink.min), doc_at(edge, 1.0, ink.max));
    let (inner_min, inner_max) = (doc_at(edge, 1.0, traced.min + vec2(0.5, 0.5)), doc_at(edge, 1.0, traced.max - vec2(0.5, 0.5)));
    // The left and right ink runs over pixel columns 400 and 599 alone, the top and bottom over rows 300 and 449.
    assert_near(min.0, 400.0, "the left ink starts on column 400");
    assert_near(inner_min.0, 401.0, "and ends where column 401 begins");
    assert_near(max.0, 600.0, "the right ink ends after column 599");
    assert_near(inner_max.0, 599.0, "and starts where column 599 begins");
    assert_near(min.1, 300.0, "the top ink starts on row 300");
    assert_near(inner_min.1, 301.0, "and ends where row 301 begins");
    assert_near(max.1, 450.0, "the bottom ink ends after row 449");
    assert_near(inner_max.1, 449.0, "and starts where row 449 begins");
}

#[trial]
fn an_edge_pixel_rect_line_stays_one_pixel_wide_and_inside_the_edge_pixels_at_any_zoom() {
    for zoom in [0.5, 2.0, 4.0] {
        let edge = layer_edge(zoom);
        let (traced, ink, width, _) = layer_rect_line(zoom, HoverRectLine::EdgePixels);
        assert_eq!(width, 1.0, "at zoom {zoom} the line is still one screen pixel wide");
        let gaps = [ink.min.x - edge.min.x, edge.max.x - ink.max.x, ink.min.y - edge.min.y, edge.max.y - ink.max.y];
        assert!(gaps.iter().all(|gap| gap.abs() < 1e-3), "at zoom {zoom} the ink stops on the layer's edge: {gaps:?}");
        if zoom >= 1.0 {
            // A document pixel is at least a screen pixel wide here, so the whole line lies on the edge pixels.
            let inner = [traced.min.x + 0.5 - edge.min.x, edge.max.x - (traced.max.x - 0.5), traced.min.y + 0.5 - edge.min.y];
            assert!(inner.iter().all(|reach| f64::from(*reach) <= zoom + 1e-3), "at zoom {zoom} the ink stays on the edge pixels: {inner:?}");
        }
    }
}

#[trial]
fn the_default_rect_line_still_sits_outside_the_layer() {
    let edge = layer_edge(1.0);
    let (_, ink, _, _) = layer_rect_line(1.0, HoverRectLine::default());
    let gaps = [ink.min.x - edge.min.x, edge.max.x - ink.max.x, ink.min.y - edge.min.y, edge.max.y - ink.max.y];
    assert!(gaps.iter().all(|gap| *gap < -1e-2), "the framework line's ink stays outside the layer: {gaps:?}");
}
