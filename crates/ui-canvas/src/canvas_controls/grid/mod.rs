//! `CanvasGrid`: major and minor grid lines over a document rect, a canvas control (20.6). It is
//! the document grid of Preferences > Guides, Grid & Slices. Display only: it senses nothing, so the host's menu item
//! carries the state. Show it before guides and frames.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::canvas::{CanvasSpace, GuideLine, canvas_space};
use crate::contract::{Access, Common, Component, Cx, MeasureCx, PaintUi, Props as _, Role};
use crate::primitives::{GridInk, GridLook, GridStroke, PaintSlot, TextureCache, grid_lines_with};
use crate::runtime::env::Label;
use crate::runtime::memory::Remember as _;
use crate::style::{ComponentStyle, DataColor, StyleColor, StyleCx};
use craft_behavior::kurbo::{Point, Rect, Vec2};
use craft_behavior::{CanvasView, Input, Metrics};
use egui::{Color32, ColorImage, Mesh, Rect as ScreenRect, Response, Shape, TextureFilter, TextureId, TextureOptions, TextureWrapMode, pos2};
use std::sync::Arc;

pub use crate::primitives::{GridAxis, GridCrowding, GridLines, MAX_LINES};

/// The major step of a new grid, in document units.
const DEFAULT_STEP: f64 = 100.0;

/// Most crossing squares the grid draws.
const MAX_CROSSINGS: usize = 200_000;

/// How the grid's lines are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GridLine {
    /// An unbroken line.
    #[default]
    Solid,
    /// Dashes of `stroke.dash` with gaps of `stroke.dash_gap`.
    Dashed,
    /// Dots `stroke.dash_gap` apart.
    Dots,
    /// A `stroke.medium` square at each crossing of two lines where either is major; no lines.
    Crossings,
    /// One physical pixel wide: solid majors and alternating-pixel minors in an upright view.
    /// Other orientations use the ordinary solid style.
    SolidWithPixelDashes,
    /// One physical pixel on, one off on both major and minor lines in an upright view.
    /// Other orientations use the ordinary dashed style.
    PixelDashes,
    /// A single physical pixel at each crossing where either line is major in an upright view.
    /// Other orientations use the ordinary crossing style.
    PixelCrossings,
}

impl From<GuideLine> for GridLine {
    fn from(line: GuideLine) -> Self {
        match line {
            GuideLine::Solid => GridLine::Solid,
            GuideLine::Dashed => GridLine::Dashed,
            GuideLine::Dots => GridLine::Dots,
        }
    }
}

/// The style of the canvas grid.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct GridStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The line colour when the host gives none.
    color: StyleColor,
    /// The side of a crossing square.
    crossing: f32,
    /// What the lines read from the tokens.
    look: GridLook,
}

/// What the shapes of a grid are built from: when none of it changed, the shapes of the last build are the shapes to
/// paint.
#[derive(Clone, PartialEq)]
struct GridKey {
    view: CanvasView,
    spacing: Vec2,
    subdivisions: u32,
    origin: Point,
    bounds: Option<Rect>,
    min_zoom: Option<f64>,
    line: GridLine,
    color: Color32,
    minor_color: Option<DataColor>,
    leading_edge_color: Option<DataColor>,
    crossing: f32,
    look: GridLook,
    pixels_per_point: f32,
    dash_texture: Option<TextureId>,
}

/// The shapes of a grid under the key they were built for, kept in the control's memory.
#[derive(Clone, Default)]
struct GridShapes {
    key: Option<GridKey>,
    shapes: Arc<Vec<Shape>>,
}

/// Major and minor grid lines over a document, counted from `origin`. A major step under six screen points draws
/// nothing on its axis; minor lines draw only where their step is at least that wide.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct CanvasGrid {
    #[common]
    common: Common,
    /// The major step per axis in document units; a step that is not a positive number draws nothing on its axis.
    #[prop(quantity = "document units per major line")]
    spacing: Vec2,
    /// Minor lines per major step: 1 (or 0) is none.
    #[prop(quantity = "minor lines per major step")]
    subdivisions: u32,
    /// The document point the lines count from.
    #[prop]
    origin: Point,
    /// Where the lines run, in document units; the view's visible rect by default.
    #[prop]
    bounds: Option<Rect>,
    /// The host's colour, in place of the overlay grid colour.
    #[prop]
    color: Option<DataColor>,
    /// The host's minor line colour, in place of the faded major colour.
    #[prop]
    minor_color: Option<DataColor>,
    /// The colour of an existing major at the top or left of `bounds`, in the upright solid-with-pixel-dashes style.
    /// Scrolling or moving the grid origin does not turn an interior line into an edge.
    #[prop]
    leading_edge_color: Option<DataColor>,
    /// How the lines are drawn.
    #[prop]
    line: GridLine,
    /// Draws nothing while the view's device zoom (1 is 100 percent) is below this (VectorCraft's pixel grid: 6).
    #[prop(quantity = "device zoom")]
    min_zoom: Option<f64>,
    /// The grid's shapes go into the canvas picture slot in show order, so shown before the picture the grid lies
    /// under the art; outside a slot it paints in place.
    #[prop(flag, name = "picture")]
    under_pictures: bool,
    /// What the grid does when its lines come closer than the minimum step: `Thin` keeps it visible zoomed out.
    #[prop]
    crowding: GridCrowding,
}

impl CanvasGrid {
    /// A grid named `label` with a major line every 100 document units on both axes and no minor lines.
    pub fn new(label: impl Into<Label>) -> Self {
        CanvasGrid {
            common: Common::new(),
            spacing: (DEFAULT_STEP, DEFAULT_STEP).into(),
            subdivisions: 1,
            origin: Point::ZERO,
            bounds: None,
            color: None,
            minor_color: None,
            leading_edge_color: None,
            line: GridLine::Solid,
            min_zoom: None,
            under_pictures: false,
            crowding: GridCrowding::default(),
        }
        .label(label)
    }

    /// The lines to draw in `space`: positions only, no painting.
    pub fn lines(&self, space: &CanvasSpace) -> GridLines {
        let view = &space.view;
        if self.min_zoom.is_some_and(|min| space.zoom_device() < min || space.zoom_device().is_nan()) {
            return GridLines::default();
        }
        let visible = view.visible();
        let extent = match self.bounds {
            None => visible,
            Some(bounds) => {
                let bounds = bounds.abs();
                // Disjoint rects give nothing; `Rect::intersect` would clamp them to a point.
                if !(bounds.x0 < visible.x1 && visible.x0 < bounds.x1 && bounds.y0 < visible.y1 && visible.y0 < bounds.y1) {
                    return GridLines::default();
                }
                bounds.intersect(visible)
            }
        };
        if !(extent.x0.is_finite() && extent.y0.is_finite() && extent.x1.is_finite() && extent.y1.is_finite()) {
            return GridLines::default();
        }
        GridLines::document(view, extent, self.spacing, self.origin, self.subdivisions, self.crowding)
    }
}

impl CanvasGrid {
    /// The shapes of the lines in `space` as `key` draws them.
    fn shapes(&self, space: &CanvasSpace, key: &GridKey) -> Vec<Shape> {
        let lines = self.lines(space);
        if lines.extent.is_none() {
            return Vec::new();
        }
        let mut ink = GridInk::new().major(DataColor::new(key.color));
        ink.minor = key.minor_color;
        if let Some(texture) = key.dash_texture {
            let (major, minor) = ink.colors(&key.look);
            let dash_major = self.line == GridLine::PixelDashes;
            let leading = if dash_major { None } else { key.bounds.zip(key.leading_edge_color).map(|(page, color)| (page.abs().origin(), color.0)) };
            return mesh_shapes(pixel_lines(&lines, major, minor, dash_major, key.pixels_per_point, texture, leading));
        }
        let stroke = match self.line {
            GridLine::Solid | GridLine::SolidWithPixelDashes => GridStroke::Solid,
            GridLine::Dashed | GridLine::PixelDashes => GridStroke::Dashed,
            GridLine::Dots => GridStroke::Dots,
            GridLine::Crossings | GridLine::PixelCrossings => {
                if !lines.crossings {
                    return Vec::new();
                }
                if self.line == GridLine::PixelCrossings && device_aligned(&space.view, key.pixels_per_point) {
                    return mesh_shapes(pixel_crossings(&lines, key.color, key.pixels_per_point));
                }
                return crossings(space, &lines, key.color, key.crossing);
            }
        };
        // P3(viewport-w1): vp.C4
        grid_lines_with(&key.look, &lines, &ink.stroke(stroke), key.pixels_per_point, space.view.rect)
    }
}

impl Component for CanvasGrid {
    const ROLE: Role = Role::GRAPHICS_OBJECT;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = GridStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: CanvasGridStyleKey) -> GridStyle {
        let stroke = &cx.tokens.stroke;
        GridStyle { metrics: Metrics::new(), color: cx.color(cx.tokens.color.overlay.grid), crossing: stroke.medium, look: GridLook::of(cx.tokens) }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> egui::Vec2 {
        egui::Vec2::ZERO
    }

    /// Builds the shapes when the view, the grid's settings, the colour, the tokens or the device scale differ from
    /// those of the shapes in memory.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let style = cx.style;
        let color = self.color.map_or(style.color.egui(), |color| color.0);
        let pixels_per_point = cx.ctx.pixels_per_point();
        // Request the tile even when the geometry is cached. Its identity changes after eviction.
        let dash_texture = (matches!(self.line, GridLine::SolidWithPixelDashes | GridLine::PixelDashes)
            && device_aligned(&space.view, pixels_per_point))
        .then(|| dash_texture(&cx.ctx));
        let key = GridKey {
            view: space.view,
            spacing: self.spacing,
            subdivisions: self.subdivisions,
            origin: self.origin,
            bounds: self.bounds,
            min_zoom: self.min_zoom,
            line: self.line,
            color,
            minor_color: self.minor_color,
            leading_edge_color: self.leading_edge_color,
            crossing: style.crossing,
            look: style.look,
            pixels_per_point,
            dash_texture,
        };
        if cx.memory::<GridShapes>().key.as_ref() == Some(&key) {
            return;
        }
        let shapes = Arc::new(self.shapes(&space, &key));
        *cx.memory::<GridShapes>() = GridShapes { key: Some(key), shapes };
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let shapes = cx.recall::<GridShapes>().shapes;
        let painter = ui.content_painter(cx);
        let first = (self.under_pictures && space.picture_slot().is_some()).then(|| PaintSlot::reserve(&painter.painter));
        painter.painter.extend(shapes.iter().cloned());
        if let Some(first) = first {
            let ctx = painter.painter.ctx().clone();
            space.paint_picture(&ctx, first.take_after(&ctx));
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.role(Role::None);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

fn device_aligned(view: &CanvasView, scale: f32) -> bool {
    view.rotation.rem_euclid(360.0) == 0.0 && !view.flip_x && scale.is_finite() && scale > 0.0
}

fn dash_texture(ctx: &egui::Context) -> TextureId {
    let options = TextureOptions {
        magnification: TextureFilter::Nearest,
        minification: TextureFilter::Nearest,
        wrap_mode: TextureWrapMode::Repeat,
        mipmap_mode: None,
    };
    TextureCache::texture_with(ctx, "craft-ui-grid-pixel-dash", options, || ColorImage::new([2, 1], vec![Color32::WHITE, Color32::TRANSPARENT]))
}

fn mesh_shapes(mesh: Option<Mesh>) -> Vec<Shape> {
    mesh.filter(|mesh| !mesh.is_empty()).map(Shape::mesh).into_iter().collect()
}

/// The leading edge of the device pixel that contains a document position.
fn device_cell(origin: f64, at: f64, step: f64) -> f32 {
    (origin + (at * step).floor()) as f32
}

/// The half-open bounds of the visible pixel cells, snapped document origin, and device pixels per document unit.
fn device_geometry(extent: Rect, view: &CanvasView, scale: f32) -> Option<(ScreenRect, Point, Vec2)> {
    // Snap the origin and lines together. A fractional pan must not discard the first row or column.
    let scale = f64::from(scale);
    let origin = view.affine() * Point::ZERO;
    let origin = Point::new((origin.x * scale).round(), (origin.y * scale).round());
    let step = Vec2::new(view.zoom_x() * scale, view.zoom * scale);
    // The leading clip edge and a grid anchor use the same cell. The cell at a fractional
    // trailing clip edge is partially visible; an anchor on the trailing document edge is excluded.
    let min = pos2(device_cell(origin.x, extent.x0, step.x), device_cell(origin.y, extent.y0, step.y));
    let max = pos2((origin.x + (extent.x1 * step.x).ceil()) as f32, (origin.y + (extent.y1 * step.y).ceil()) as f32);
    (min.is_finite() && max.is_finite() && min.x < max.x && min.y < max.y).then(|| (ScreenRect::from_min_max(min, max), origin, step))
}

/// One textured quad per line, even when a line contains thousands of dashes.
fn pixel_lines(
    lines: &GridLines,
    major: Color32,
    minor: Color32,
    dash_major: bool,
    scale: f32,
    texture: TextureId,
    leading: Option<(Point, Color32)>,
) -> Option<Mesh> {
    let view = lines.view.as_ref()?;
    let extent = lines.extent?;
    let (bounds, origin, step) = device_geometry(extent, view, scale)?;
    let mut mesh = Mesh::with_texture(texture);
    let mut edge_rects = [None; 2];
    for (color, dashed, xs, ys) in [(minor, true, &lines.x.minor, &lines.y.minor), (major, dash_major, &lines.x.major, &lines.y.major)] {
        for (vertical, positions) in [(true, xs), (false, ys)] {
            let point = |along, across| if vertical { pos2(across, along) } else { pos2(along, across) };
            let (lo, hi, far) = if vertical { (bounds.min.y, bounds.max.y, bounds.max.x) } else { (bounds.min.x, bounds.max.x, bounds.max.y) };
            // Anchor opaque dashes to even screen pixels so clipping does not shift the pattern.
            let phase = lo.rem_euclid(2.0) * 0.5;
            let (u0, u1) = if dashed { (phase, phase + (hi - lo) * 0.5) } else { (0.25, 0.25) };
            let uv = ScreenRect::from_min_max(pos2(u0, 0.5), pos2(u1, 0.5));
            let (zero, pitch) = if vertical { (origin.x, step.x) } else { (origin.y, step.y) };
            let visible = if vertical { extent.x0..extent.x1 } else { extent.y0..extent.y1 };
            let boundary = leading.filter(|_| !dashed).map(|(page, _)| if vertical { page.x } else { page.y });
            for &at in positions {
                let start = device_cell(zero, at, pitch);
                if !visible.contains(&at) || start >= far {
                    continue;
                }
                let rect = ScreenRect::from_min_max(point(lo, start) / scale, point(hi, start + 1.0) / scale);
                if boundary == Some(at) {
                    edge_rects[usize::from(vertical)] = Some(rect);
                    continue;
                }
                let first = mesh.vertices.len();
                mesh.add_rect_with_uv(rect, uv, color);
                if vertical {
                    // The mesh helper varies u along x. Turn the pattern to follow this line's y axis.
                    for vertex in &mut mesh.vertices[first..] {
                        vertex.uv.x = if vertex.pos.y == rect.min.y { u0 } else { u1 };
                    }
                }
            }
        }
    }
    if let Some((_, color)) = leading {
        // Draw the edges after the interior so a crossing stroke cannot cover a darker edge pixel.
        let uv = ScreenRect::from_min_max(pos2(0.25, 0.5), pos2(0.25, 0.5));
        let [mut top, left] = edge_rects;
        if let (Some(top), Some(left)) = (&mut top, left) {
            top.min.x = left.max.x;
        }
        for rect in [top, left].into_iter().flatten().filter(|rect| rect.width() > 0.0) {
            mesh.add_rect_with_uv(rect, uv, color);
        }
    }
    Some(mesh)
}

/// A crossing needs at least one major line. Traverse only as many positions as we can paint.
fn crossing_positions(lines: &GridLines) -> impl Iterator<Item = Point> + '_ {
    lines
        .x
        .major
        .iter()
        .flat_map(|&x| lines.y.major.iter().chain(&lines.y.minor).map(move |&y| Point::new(x, y)))
        .chain(lines.x.minor.iter().flat_map(|&x| lines.y.major.iter().map(move |&y| Point::new(x, y))))
        .take(MAX_CROSSINGS)
}

fn pixel_crossings(lines: &GridLines, color: Color32, scale: f32) -> Option<Mesh> {
    let view = lines.view.as_ref()?;
    let extent = lines.extent?;
    let (bounds, origin, step) = device_geometry(extent, view, scale)?;
    let mut mesh = Mesh::default();
    for point in crossing_positions(lines) {
        if !(extent.x0..extent.x1).contains(&point.x) || !(extent.y0..extent.y1).contains(&point.y) {
            continue;
        }
        let x = device_cell(origin.x, point.x, step.x);
        let y = device_cell(origin.y, point.y, step.y);
        if x < bounds.max.x && y < bounds.max.y {
            let min = pos2(x, y);
            let max = min + egui::Vec2::splat(1.0);
            mesh.add_colored_rect(ScreenRect::from_min_max(min / scale, max / scale), color);
        }
    }
    Some(mesh)
}

/// A themed square at each crossing where either line is major.
fn crossings(space: &CanvasSpace, lines: &GridLines, color: Color32, side: f32) -> Vec<Shape> {
    crossing_positions(lines)
        .map(|point| Shape::rect_filled(ScreenRect::from_center_size(space.view.to_screen(point), egui::Vec2::splat(side)), 0.0, color))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::Vertex;

    #[test]
    fn pixel_dash_tile_uploads_nearest_repeat_and_reuses_its_texture() {
        let ctx = egui::Context::default();
        let mut id = TextureId::default();
        let first = ctx.run_ui(egui::RawInput::default(), |_| id = dash_texture(&ctx));
        let tile = first.textures_delta.set.get(&id).and_then(|deltas| deltas.last()).expect("a dash tile upload");
        let egui::ImageData::Color(image) = &tile.image;
        assert_eq!(image.size, [2, 1]);
        assert_eq!(image.pixels, [Color32::WHITE, Color32::TRANSPARENT]);
        assert_eq!(tile.options.magnification, TextureFilter::Nearest);
        assert_eq!(tile.options.minification, TextureFilter::Nearest);
        assert_eq!(tile.options.wrap_mode, TextureWrapMode::Repeat);
        assert_eq!(tile.options.mipmap_mode, None);
        first.drop_without_applying_deltas();

        let second = ctx.run_ui(egui::RawInput::default(), |_| assert_eq!(dash_texture(&ctx), id));
        assert!(!second.textures_delta.set.contains_key(&id), "requesting the same tile does not upload it again");
        second.drop_without_applying_deltas();
    }

    fn view(scale: f32) -> CanvasView {
        let rect = ScreenRect::from_min_max(pos2(0.6, 0.6) / scale, pos2(64.6, 64.6) / scale);
        CanvasView::new(rect, Point::new(32.0, 32.0), 1.0 / f64::from(scale))
    }

    fn lines(view: &CanvasView, extent: Rect) -> GridLines {
        GridLines::document(view, extent, Vec2::new(16.0, 16.0), Point::ZERO, 2, GridCrowding::Hide)
    }

    fn edge(quad: &[Vertex], scale: f32, vertical: bool, far: bool) -> f32 {
        quad.iter()
            .map(|vertex| if vertical { vertex.pos.y } else { vertex.pos.x })
            .reduce(|a, b| if far { a.max(b) } else { a.min(b) })
            .expect("a quad has vertices")
            * scale
    }

    fn opaque(quad: &[Vertex], scale: f32, vertical: bool, pixel: f32) -> bool {
        let (lo, hi) = (edge(quad, scale, vertical, false), edge(quad, scale, vertical, true));
        let u0 = quad.iter().map(|vertex| vertex.uv.x).reduce(f32::min).expect("texture start");
        let u1 = quad.iter().map(|vertex| vertex.uv.x).reduce(f32::max).expect("texture end");
        let u = u0 + (u1 - u0) * ((pixel + 0.5 - lo) / (hi - lo));
        u.rem_euclid(1.0) < 0.5
    }

    #[test]
    fn device_pixel_dashes_keep_their_phase_when_clipped_at_fractional_scale() {
        for scale in [1.0, 1.25] {
            let view = view(scale);
            let extent = Rect::new(0.0, 0.0, 32.0, 32.0);
            let clipped = Rect::new(0.0, 3.0, 32.0, 24.0);
            let texture = TextureId::Managed(1);
            for (extent, first, last) in [(extent, 1.0, 33.0), (clipped, 4.0, 25.0)] {
                let grid = lines(&view, extent);
                let mesh = pixel_lines(&grid, Color32::BLACK, Color32::GRAY, false, scale, texture, None).expect("visible grid");
                // Subdivisions precede majors, with one quad per line.
                let minor = &mesh.vertices[..4];
                assert_eq!(mesh.vertices.len() / 4 * 6, mesh.indices.len());
                assert!((edge(minor, scale, false, false) - 9.0).abs() < 1e-5);
                assert!((edge(minor, scale, false, true) - 10.0).abs() < 1e-5);
                assert!((edge(minor, scale, true, false) - first).abs() < 1e-5);
                assert!((edge(minor, scale, true, true) - last).abs() < 1e-5);
                assert!(!opaque(minor, scale, true, 5.0));
                assert!(opaque(minor, scale, true, 6.0));
                assert!(mesh.vertices.iter().filter(|vertex| vertex.color == Color32::BLACK).all(|vertex| vertex.uv.x == 0.25));

                let dashed = pixel_lines(&grid, Color32::BLACK, Color32::GRAY, true, scale, texture, None).expect("visible grid");
                let major = dashed.vertices.as_chunks::<4>().0.iter().find(|quad| quad[0].color == Color32::BLACK).expect("a major line");
                assert!((edge(major, scale, false, false) - 1.0).abs() < 1e-5, "document column zero survived the fractional pan");
                assert!(!opaque(major, scale, true, 5.0));
                assert!(opaque(major, scale, true, 6.0));
            }
            assert!(!device_aligned(&view.rotation(30.0), scale));
            assert!(!device_aligned(&view.flip_x(true), scale));
        }
    }

    #[test]
    fn one_pixel_crossings_omit_minor_pairs_and_stop_at_the_far_edges() {
        let scale = 1.25;
        let grid = lines(&view(scale), Rect::new(0.0, 0.0, 32.0, 32.0));
        let mesh = pixel_crossings(&grid, Color32::BLACK, scale).expect("visible grid");
        let mut points = Vec::new();
        for quad in mesh.vertices.as_chunks::<4>().0 {
            let (x, y) = (edge(quad, scale, false, false), edge(quad, scale, true, false));
            assert!((edge(quad, scale, false, true) - x - 1.0).abs() < 1e-5);
            assert!((edge(quad, scale, true, true) - y - 1.0).abs() < 1e-5);
            points.push((x.round() as i32, y.round() as i32));
        }
        assert!(points.contains(&(1, 1)));
        assert!(points.contains(&(17, 9)));
        assert!(points.contains(&(9, 17)));
        assert!(!points.contains(&(9, 9)));
        assert!(points.iter().all(|&(x, y)| x < 33 && y < 33));
    }

    #[test]
    fn clipping_at_fractional_grid_positions_keeps_their_device_cells() {
        let view = CanvasView::new(ScreenRect::from_min_max(pos2(0.0, 0.0), pos2(48.0, 48.0)), Point::new(32.0, 32.0), 0.75);
        let texture = TextureId::Managed(1);
        for near in [0.0, 1.0] {
            let extent = Rect::new(near, near, 17.0, 17.0);
            let grid = GridLines::document(&view, extent, Vec2::new(16.0, 16.0), Point::new(1.0, 1.0), 2, GridCrowding::Hide);
            let mesh = pixel_lines(&grid, Color32::BLACK, Color32::GRAY, true, 1.0, texture, None).expect("visible grid");
            assert_eq!(mesh.texture_id, texture);
            let majors: Vec<_> = mesh.vertices.as_chunks::<4>().0.iter().filter(|quad| quad[0].color == Color32::BLACK).collect();
            assert_eq!(majors.len(), 2, "the trailing-edge majors are outside the extent");
            for major in majors {
                assert_eq!((edge(major, 1.0, false, false), edge(major, 1.0, true, false)), (0.0, 0.0));
                let vertical = edge(major, 1.0, false, true) == 1.0;
                assert!(opaque(major, 1.0, vertical, 6.0));
                assert!(!opaque(major, 1.0, vertical, 7.0));
            }

            let dots = pixel_crossings(&grid, Color32::BLACK, 1.0).expect("visible grid");
            let positions: Vec<_> =
                dots.vertices.as_chunks::<4>().0.iter().map(|quad| (edge(quad, 1.0, false, false), edge(quad, 1.0, true, false))).collect();
            assert_eq!(positions, [(0.0, 0.0), (0.0, 6.0), (6.0, 0.0)]);
        }
    }

    #[test]
    fn leading_ink_only_recolors_existing_page_edge_majors() {
        let scale = 1.25;
        let view = view(scale);
        let texture = TextureId::Managed(1);
        let ink = Color32::from_gray(86);
        let page = Rect::new(0.0, 0.0, 32.0, 32.0);
        let cases = [
            (page, Point::ZERO, 2),
            (Rect::new(8.0, 0.0, 32.0, 32.0), Point::ZERO, 1),
            (Rect::new(16.0, 16.0, 32.0, 32.0), Point::ZERO, 0),
            (page, Point::new(8.0, 8.0), 0),
        ];
        for (extent, origin, expected) in cases {
            let grid = GridLines::document(&view, extent, Vec2::new(16.0, 16.0), origin, 2, GridCrowding::Hide);
            let base = pixel_lines(&grid, Color32::BLACK, Color32::GRAY, false, scale, texture, None).expect("visible grid");
            let tinted = pixel_lines(&grid, Color32::BLACK, Color32::GRAY, false, scale, texture, Some((page.origin(), ink))).expect("visible grid");
            assert_eq!(tinted.indices.len(), base.indices.len(), "the ink must not add grid lines");
            let (quads, _) = tinted.vertices.as_chunks::<4>();
            let first_edge = quads.len() - expected;
            assert!(quads[..first_edge].iter().all(|quad| quad[0].color != ink));
            for quad in &quads[first_edge..] {
                assert!(quad.iter().all(|vertex| vertex.color == ink && vertex.uv.x == 0.25));
                let x = edge(quad, scale, false, false);
                let y = edge(quad, scale, true, false);
                let vertical = (edge(quad, scale, false, true) - x - 1.0).abs() < 1e-5;
                let start = if vertical { x } else { y };
                assert!((start - 1.0).abs() < 1e-5, "ink is anchored to the page, not the visible extent");
            }
            if expected == 2 {
                let [top, left]: &[_; 2] = (&quads[first_edge..]).try_into().expect("the two leading page edges");
                assert!((edge(top, scale, false, false) - edge(left, scale, false, true)).abs() < 1e-5, "the corner is painted once");
            }
        }
    }
}
