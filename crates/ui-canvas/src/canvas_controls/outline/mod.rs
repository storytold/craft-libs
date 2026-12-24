//! `HoverOutline` and `SelectionOutline`: the outline of the object under the pointer and the highlight over the
//! selected shapes, canvas controls (20.6). Both are decoration over the document: no pointer, no key, no focus. They
//! share one stroking function over `kit::outline` (halo and line) and `kit::dashed`.

mod hover;
#[cfg(feature = "suite")]
pub(crate) mod stories;
#[cfg(feature = "testing")]
pub(crate) mod trials;

use crate::canvas::canvas_space;
use crate::contract::{Access, Common, Component, Cx, MeasureCx, PaintUi, Props as _, Role};
use crate::primitives::textures::{Revision, TextureStore, TextureStoreOptions, UNTINTED};
use crate::primitives::{ContentPainterCx, Dashes, DataWidth, PaintShape, dashed, outline_with};
use crate::runtime::env::Label;
use crate::runtime::memory::Remember as _;
use crate::style::{ComponentStyle, DataColor, StyleColor, StyleCx};
use craft_behavior::kurbo::{self, BezPath, PathEl, Point, Rect};
use craft_behavior::{CanvasView, Input, Metrics};
use craft_theme::variant::Tone;
use egui::epaint::Vertex;
use egui::{Color32, ColorImage, Mesh, Pos2, Response, Shape, Stroke, Vec2, pos2};
use std::sync::Arc;

pub use hover::HoverMask;

/// A mask texel's alpha per unit of coverage.
const FILL_ALPHA: f32 = 0.42;

/// A mask edge texel's alpha.
const EDGE_ALPHA: f32 = 0.95;

/// How far, in screen points, a flattened curve may leave the path.
const FLATTEN_TOLERANCE: f64 = 0.25;

/// What the host asks a [`HoverShape::Mask`] tint to look like, resolved once per pass.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MaskLook {
    /// The alpha the tint multiplies a texel's coverage by.
    fill: f32,
    /// The edge band: `None` keeps the framework's one-texel edge at [`EDGE_ALPHA`], `Some(0)` draws
    /// no band, and `Some(depth)` makes it `depth` texels deep.
    band: Option<usize>,
}

impl MaskLook {
    /// The look of `opacity` (a share 0..=1 of the tint's alpha) and `edge_width` (document units of
    /// outline along the mask's edge). A host that gives neither, or a value that is not a number,
    /// keeps the framework's own look: the tint never vanishes or turns opaque on a wild setting.
    fn of(mask: &HoverMask, opacity: Option<f32>, edge_width: Option<f32>) -> Self {
        let fill = match opacity {
            Some(v) if v.is_finite() => v.clamp(0.0, 1.0),
            _ => FILL_ALPHA,
        };
        let band = match edge_width {
            Some(w) if w.is_finite() => Some(band_depth(mask, w)),
            _ => None,
        };
        MaskLook { fill, band }
    }
}

/// The depth, in texels, of an edge `units` document units wide: at least one texel, since a width
/// under one texel still gets the only texel the grid has, and never more than the mask is deep.
/// 0 units asks for no band.
fn band_depth(mask: &HoverMask, units: f32) -> usize {
    if units <= 0.0 {
        return 0;
    }
    let step = mask.texel_step();
    let [across, down] = mask.size();
    ((f64::from(units) / step).round() as usize).clamp(1, across.max(down))
}

/// Which covered texels of `mask` sit within `depth` texels of a texel that is not covered, or of the
/// mask's own border. The distance is counted over the eight neighbours (Chebyshev), which costs two
/// passes over the grid: the mask is a preview at `HoverMask::MAX_TEXELS` at most, and an exact
/// Euclidean band would need a second grid and a square root per texel for a difference no preview
/// shows.
fn band_texels(mask: &HoverMask, depth: usize) -> Vec<bool> {
    let [across, down] = mask.size();
    let depth = depth.min(across.max(down));
    let covered: Vec<bool> = (0..down).flat_map(|y| (0..across).map(move |x| mask.coverage(x, y) >= 0.5)).collect();
    let far = (depth + 1) as u32;
    let mut dist: Vec<u32> = covered.iter().map(|&on| if on { far } else { 0 }).collect();
    // A covered texel on the grid's border is beside an uncovered one (outside the mask).
    for y in 0..down {
        for x in 0..across {
            if covered[y * across + x] && (x == 0 || y == 0 || x + 1 == across || y + 1 == down) {
                dist[y * across + x] = dist[y * across + x].min(1);
            }
        }
    }
    let near = |dist: &mut Vec<u32>, here: usize, from: usize| {
        let through = dist[from].saturating_add(1);
        if through < dist[here] {
            dist[here] = through;
        }
    };
    for y in 0..down {
        for x in 0..across {
            let here = y * across + x;
            if y > 0 {
                near(&mut dist, here, (y - 1) * across + x);
                if x > 0 {
                    near(&mut dist, here, (y - 1) * across + x - 1);
                }
                if x + 1 < across {
                    near(&mut dist, here, (y - 1) * across + x + 1);
                }
            }
            if x > 0 {
                near(&mut dist, here, y * across + x - 1);
            }
        }
    }
    for y in (0..down).rev() {
        for x in (0..across).rev() {
            let here = y * across + x;
            if y + 1 < down {
                near(&mut dist, here, (y + 1) * across + x);
                if x > 0 {
                    near(&mut dist, here, (y + 1) * across + x - 1);
                }
                if x + 1 < across {
                    near(&mut dist, here, (y + 1) * across + x + 1);
                }
            }
            if x + 1 < across {
                near(&mut dist, here, y * across + x + 1);
            }
        }
    }
    (0..dist.len()).map(|i| covered[i] && dist[i] <= depth as u32).collect()
}

fn tint(mask: &HoverMask, color: Color32, look: &MaskLook) -> ColorImage {
    let [width, height] = mask.size();
    // The edge, worked out once for the whole mask: no host width keeps the framework's own
    // one-texel edge, width 0 asks for no band, and any other depth is the band's texels.
    let band: Option<Vec<bool>> = match look.band {
        None => None,
        Some(0) => Some(Vec::new()),
        Some(depth) => Some(band_texels(mask, depth)),
    };
    let on_edge = |x: usize, y: usize| match &band {
        None => mask.is_edge(x, y),
        Some(band) => band.get(y * width + x).is_some_and(|on| *on),
    };
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let covered = mask.coverage(x, y);
            let alpha = if covered <= 0.0 {
                0.0
            } else if on_edge(x, y) {
                EDGE_ALPHA
            } else {
                look.fill * covered
            };
            pixels.push(Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), (alpha.clamp(0.0, 1.0) * 255.0).round() as u8));
        }
    }
    ColorImage::new([width, height], pixels)
}

/// About how many points one flattened segment may have (the tolerance stays at `FLATTEN_TOLERANCE` for segments
/// up to about 250k screen points across).
const MAX_SEGMENT_POINTS: f64 = 1000.0;

/// What a click under the pointer would pick, in document units.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum HoverShape {
    /// A layer's or group's bounds: by default the line sits just outside the rectangle, so it never covers the
    /// layer's edge pixels; [`HoverRectLine::EdgePixels`] puts it on them instead.
    Rect(Rect),
    /// An object's outline: the line along the path.
    Path(BezPath),
    /// An outline the host keeps while the pointer remains over the same object. Reusing the allocation with a
    /// data colour lets the control keep the stroked mesh while the view and style also hold.
    SharedPath(Arc<BezPath>),
    /// An object's coverage: a tint of the outline colour at the fill alpha times the coverage, with a one-texel edge
    /// at the edge alpha.
    Mask(HoverMask),
}

/// Where a [`HoverOutline`] draws the line of a [`HoverShape::Rect`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HoverRectLine {
    /// The framework's hover line (halo and line, or a line in the host colour at the hover width), just outside the
    /// rectangle: grown by half its width, so it never covers the shape's edge pixels.
    #[default]
    Outside,
    /// One device pixel wide, with no halo, on the rectangle's own outermost pixel rows and columns: the rectangle
    /// shrunk by half a device pixel, so the ink stops on the shape's edge. At 100% zoom a layer 200 by 150 at
    /// (400, 300) is drawn on its pixel columns 400 and 599 and rows 300 and 449.
    EdgePixels,
}

/// The document rect a [`HoverRectLine::EdgePixels`] line is stroked along, and its width in screen points (one
/// device pixel at `pixels_per_point`): `bounds` shrunk by half that width on every side.
fn edge_pixel_line(view: &CanvasView, bounds: Rect, pixels_per_point: f32) -> (Rect, f32) {
    let width = 1.0 / pixels_per_point.max(f32::MIN_POSITIVE);
    let (half_y, half_x) = (view.doc_len(width / 2.0), f64::from(width / 2.0) / view.zoom_x());
    let bounds = bounds.abs();
    // A rectangle thinner than one device pixel keeps its centre line rather than turning inside out.
    let (half_x, half_y) = (half_x.min(bounds.width() / 2.0), half_y.min(bounds.height() / 2.0));
    (Rect::new(bounds.x0 + half_x, bounds.y0 + half_y, bounds.x1 - half_x, bounds.y1 - half_y), width)
}

/// How a [`SelectionOutline`] strokes its shapes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SelectionOutlineLook {
    /// A thin line: the selected paths of a vector or design app.
    #[default]
    Solid,
    /// A medium line in dashes: a CAD app's selection effect.
    Dashed,
    /// A thin line at the grid colour, with no halo: every editable object's outline in an edit mode.
    Faint,
}

/// The colour of a selection outline: a data colour, or a tone whose ink the style resolves.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum OutlineColor {
    /// A data colour, such as a layer's colour.
    Data(DataColor),
    /// A tone: the outline strokes in the tone's ink.
    Tone(Tone),
}

impl From<DataColor> for OutlineColor {
    fn from(color: DataColor) -> Self {
        OutlineColor::Data(color)
    }
}

impl From<Tone> for OutlineColor {
    fn from(tone: Tone) -> Self {
        OutlineColor::Tone(tone)
    }
}

/// The style of the hover and selection outlines.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct OutlineStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "it is shown over the whole canvas and draws where the view puts the document")]
    metrics: Metrics,
    /// The line colour of a shape the host gives no colour: the accent as a bare line.
    pub line: StyleColor,
    /// The colour of the halo under that line.
    pub halo: StyleColor,
    /// The width of the halo under a medium line; the key object's halo reaches as far past its line.
    pub thick: f32,
    /// The width of a hover line, of a dashed selection line and of a line over a halo.
    pub medium: f32,
    /// The width of a solid selection line in a colour or tone, and of a faint one.
    pub thin: f32,
    /// The width of the key object's line.
    pub heavy: f32,
    /// The length of a dash of a dashed line: `stroke.dash`.
    pub dash: f32,
    /// The gap between a dashed line's dashes: `stroke.dash_gap`.
    pub gap: f32,
    /// The line colour of a selection outline given a tone: the tone's ink.
    pub tone: Option<StyleColor>,
    /// Where the hover line of a rectangle lies. `None` keeps the outline's own ([`HoverOutline::rect_line`]).
    pub rect_line: Option<HoverRectLine>,
}

fn outline_style(cx: &StyleCx<'_>, tone: Option<Tone>) -> OutlineStyle {
    let stroke = &cx.tokens.stroke;
    OutlineStyle {
        metrics: Metrics::new(),
        line: cx.color(cx.tokens.color.overlay.line),
        halo: cx.color(cx.tokens.color.overlay.halo),
        thick: stroke.thick,
        medium: stroke.medium,
        thin: stroke.thin,
        heavy: stroke.heavy,
        dash: stroke.dash,
        gap: stroke.dash_gap,
        tone: tone.map(|t| cx.tone(t)),
        rect_line: None,
    }
}

/// The runs of `path` on the screen under `view`, curves flattened: the vertices and whether the run closes. Runs
/// of one point are dropped. The outline widgets and a tool that paints its own path share this flattening.
pub fn path_runs(view: &CanvasView, path: &BezPath) -> Vec<(Vec<Pos2>, bool)> {
    let affine = view.affine();
    let mut out = Vec::new();
    let mut points = Vec::new();
    let end = |out: &mut Vec<_>, points: &mut Vec<Pos2>, closed: bool| {
        let run = std::mem::take(points);
        if run.len() > 1 {
            out.push((run, closed));
        }
    };
    let (mut start, mut current) = (kurbo::Point::ZERO, kurbo::Point::ZERO);
    for element in path.elements().iter().map(|&element| affine * element) {
        match element {
            PathEl::MoveTo(p) => {
                end(&mut out, &mut points, false);
                points.push(pos2(p.x as f32, p.y as f32));
                (start, current) = (p, p);
            }
            PathEl::ClosePath => {
                end(&mut out, &mut points, true);
                current = start;
            }
            segment => {
                let Some(to) = segment.end_point() else { continue };
                let hull = segment_hull(current, segment);
                current = to;
                if !hull.iter().all(|p| p.is_finite()) {
                    // A segment with a non-finite point has no drawable shape; the run breaks there and the next
                    // one starts at its end.
                    end(&mut out, &mut points, false);
                    if to.is_finite() {
                        points.push(pos2(to.x as f32, to.y as f32));
                    }
                    continue;
                }
                if matches!(segment, PathEl::LineTo(_)) {
                    points.push(pos2(to.x as f32, to.y as f32));
                    continue;
                }
                let extent = hull.iter().fold(Rect::from_points(hull[0], hull[0]), |r, p| r.union_pt(*p));
                // The point count of a flattened curve grows with the square root of its size over the tolerance;
                // a segment far larger than any screen keeps a bounded count at a coarser tolerance.
                let tolerance = FLATTEN_TOLERANCE.max(extent.width().max(extent.height()) / MAX_SEGMENT_POINTS.powi(2));
                kurbo::flatten([PathEl::MoveTo(hull[0]), segment], tolerance, |flat| {
                    if let PathEl::LineTo(p) = flat {
                        points.push(pos2(p.x as f32, p.y as f32));
                    }
                });
            }
        }
    }
    end(&mut out, &mut points, false);
    out
}

/// The longest miter a closed run is stroked with, as a multiple of the line width: SVG's default `stroke-miterlimit`.
const MITER_LIMIT: f32 = 4.0;

/// The points of a run of [`path_runs`] (or any closed outline of document geometry) to stroke, and whether to stroke
/// them as a closed line (`Shape::closed_line`) or an open one (`Shape::line`). A closed run with a corner whose miter
/// would pass 4 line widths (SVG's default `stroke-miterlimit`) comes back open: egui joins every corner of a closed line with a miter of unbounded
/// length, so a corner that turns back nearly on itself draws a spike far outside the run, and an open line cuts such
/// corners off. The open line starts and ends at the middle of the closing edge (or of the first edge after it with
/// any length), so every corner keeps its join and the two ends meet square on a straight edge. Other runs come back
/// as they are.
pub fn line_run(points: Vec<Pos2>, closed: bool) -> (Vec<Pos2>, bool) {
    if !closed || !exceeds_miter_limit(&points) {
        return (points, closed);
    }
    let n = points.len();
    let Some(edge) = std::iter::once(n - 1).chain(0..n - 1).find(|&i| points[i] != points[(i + 1) % n]) else {
        return (points, closed);
    };
    let seam = points[edge] + (points[(edge + 1) % n] - points[edge]) * 0.5;
    let mut open = Vec::with_capacity(n + 2);
    open.push(seam);
    open.extend((1..=n).map(|k| points[(edge + k) % n]));
    open.push(seam);
    (open, false)
}

/// Whether a corner of the closed polygon `points` has a miter longer than [`MITER_LIMIT`] line widths. The miter of a
/// corner that turns by `t` is `1 / cos(t / 2)` line widths long, so the limit holds while `cos t` is at least
/// `2 / MITER_LIMIT² - 1`. Repeated points are skipped, as egui skips them.
fn exceeds_miter_limit(points: &[Pos2]) -> bool {
    let closed_pairs = points.iter().zip(points.iter().cycle().skip(1));
    let mut edges = closed_pairs.map(|(from, to)| *to - *from).filter(|edge| *edge != Vec2::ZERO).map(Vec2::normalized);
    let Some(first) = edges.next() else { return false };
    let min_cos = 2.0 / (MITER_LIMIT * MITER_LIMIT) - 1.0;
    let mut previous = first;
    for next in edges {
        if previous.dot(next) < min_cos {
            return true;
        }
        previous = next;
    }
    previous.dot(first) < min_cos
}

/// The start and control points of a drawing segment, repeating its end to fill the array.
fn segment_hull(from: kurbo::Point, segment: PathEl) -> [kurbo::Point; 4] {
    match segment {
        PathEl::LineTo(p) => [from, p, p, p],
        PathEl::QuadTo(a, p) => [from, a, p, p],
        PathEl::CurveTo(a, b, p) => [from, a, b, p],
        PathEl::MoveTo(_) | PathEl::ClosePath => [from; 4],
    }
}

/// The shapes of one run: the kit's halo-and-line outline in the overlay colours, or a line of the host's `color`
/// alone.
fn run_shapes(style: &OutlineStyle, run: Vec<Pos2>, closed: bool, color: Option<DataColor>, width: f32) -> Vec<Shape> {
    match color {
        None => outline_with(
            Stroke::new(style.thick, style.halo.egui()),
            Stroke::new(style.medium, style.line.egui()),
            &[if closed { PaintShape::Polygon(run) } else { PaintShape::Path(run) }],
        ),
        Some(color) => {
            let stroke = Stroke::new(width, color.0);
            vec![if closed { Shape::closed_line(run, stroke) } else { Shape::line(run, stroke) }]
        }
    }
}

/// Strokes one run; see [`run_shapes`].
fn stroke_run(painter: &ContentPainterCx<'_>, style: &OutlineStyle, run: Vec<Pos2>, closed: bool, color: Option<DataColor>, width: f32) {
    painter.painter.extend(run_shapes(style, run, closed, color, width));
}

/// The shapes of one run of the key object's outline: a heavy line in `color`, or with no color a heavy overlay line
/// over a halo that extends past it as far as the halo of a medium line does.
fn key_shapes(style: &OutlineStyle, run: Vec<Pos2>, closed: bool, color: Option<DataColor>) -> Vec<Shape> {
    match color {
        None => outline_with(
            Stroke::new(style.heavy + (style.thick - style.medium), style.halo.egui()),
            Stroke::new(style.heavy, style.line.egui()),
            &[if closed { PaintShape::Polygon(run) } else { PaintShape::Path(run) }],
        ),
        Some(_) => run_shapes(style, run, closed, color, style.heavy),
    }
}

fn paint_mask(painter: &ContentPainterCx<'_>, id: egui::Id, view: &CanvasView, mask: &HoverMask, color: Color32, look: &MaskLook) {
    let ctx = painter.painter.ctx();
    let store = TextureStore::<(egui::Id, u64)>::in_context(ctx, "canvas_controls.hover_mask", TextureStoreOptions::frames());
    // The look is part of the key: the same mask tinted at another opacity or with another edge is a
    // different image, and `get_or_put` would otherwise keep the first one.
    let key = (color.to_array(), look.fill.to_bits(), look.band);
    let texture = store.get_or_put(ctx, (id, mask.generation()), Revision::of(&key), || tint(mask, color, look));
    let uvs = [pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)];
    let mut mesh = Mesh::with_texture(texture.sized().id);
    for (pos, uv) in view.quad(mask.bounds()).into_iter().zip(uvs) {
        mesh.vertices.push(Vertex { pos, uv, color: UNTINTED });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.painter.add(Shape::mesh(mesh));
}

/// The outline of the object under the pointer: decoration over the canvas, drawn after the document and before the
/// tool's own marks. No shape draws nothing; the host passes `None` while a button is down, another tool is up, the
/// pointer is off the canvas or the option is off. Nothing mirrors in a right-to-left interface: the shape is the
/// document's.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct HoverOutline {
    #[common]
    common: Common,
    shape: Option<HoverShape>,
    /// The line and tint colour (a layer's colour); the overlay line colour by default.
    #[prop]
    color: Option<DataColor>,
    /// Where the line of a `Rect` shape lies: outside the rectangle by default, or one device pixel wide on its edge
    /// pixels. The `Path` and `Mask` shapes do not read it.
    #[prop]
    rect_line: HoverRectLine,
    /// The share of the tint's alpha a mask's coverage is multiplied by (0..=1, clamped); the
    /// framework's own fill alpha (0.42) by default.
    #[prop(quantity = "opacity share")]
    tint_opacity: Option<f32>,
    /// How far, in document units, the near-opaque band along a mask's edge reaches; the
    /// framework's one-texel edge by default, `Some(0.0)` for no band at all.
    #[prop(quantity = "document units")]
    edge_width: Option<f32>,
}

#[derive(Clone)]
struct HoverPathMeshKey {
    path: Arc<BezPath>,
    view: CanvasView,
    color: DataColor,
    width: f32,
}

impl PartialEq for HoverPathMeshKey {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.path, &other.path) && self.view == other.view && self.color == other.color && self.width == other.width
    }
}

impl HoverOutline {
    /// The outline of `shape`, named `label`.
    pub fn new(label: impl Into<Label>, shape: Option<HoverShape>) -> Self {
        HoverOutline { common: Common::new(), shape, color: None, rect_line: HoverRectLine::Outside, tint_opacity: None, edge_width: None }
            .label(label)
    }

    fn paint_path(&self, painter: &ContentPainterCx<'_>, style: &OutlineStyle, view: &CanvasView, path: &BezPath) {
        for (points, closed) in path_runs(view, path) {
            let (points, closed) = line_run(points, closed);
            stroke_run(painter, style, points, closed, self.color, style.medium);
        }
    }
}

impl Component for HoverOutline {
    const ROLE: Role = Role::GRAPHICS_OBJECT;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = OutlineStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: HoverOutlineStyleKey) -> OutlineStyle {
        outline_style(cx, None)
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> egui::Vec2 {
        egui::Vec2::ZERO
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (Some(shape), Some(space)) = (&self.shape, canvas_space(&cx.env)) else { return };
        let view = space.view;
        let painter = ui.content_painter(cx);
        let style = &cx.style;
        match (shape, self.color, cx.resolved.enabled) {
            (HoverShape::Rect(rect), _, _) if style.rect_line.unwrap_or(self.rect_line) == HoverRectLine::EdgePixels => {
                let (line, width) = edge_pixel_line(&view, *rect, cx.ctx.pixels_per_point());
                let color = self.color.map_or(style.line.egui(), |color| color.0);
                painter.painter.add(Shape::closed_line(view.quad(line).to_vec(), Stroke::new(width, color)));
            }
            (HoverShape::Rect(rect), _, _) => {
                // The line sits outside the rectangle: grown by half its width.
                let (half_y, half_x) = (view.doc_len(style.medium / 2.0), f64::from(style.medium / 2.0) / view.zoom_x());
                let rect = rect.abs();
                let grown = Rect::new(rect.x0 - half_x, rect.y0 - half_y, rect.x1 + half_x, rect.y1 + half_y);
                stroke_run(&painter, style, view.quad(grown).to_vec(), true, self.color, style.medium);
            }
            (HoverShape::SharedPath(path), Some(color), true) => {
                let key = HoverPathMeshKey { path: Arc::clone(path), view, color, width: style.medium };
                painter.with_draw(|draw| {
                    draw.kept_mesh(cx.id, &key, |mesh| {
                        for (points, closed) in path_runs(&view, path) {
                            if !points.iter().all(|point| point.is_finite()) {
                                continue;
                            }
                            let (points, closed) = line_run(points, closed);
                            let shape = if closed { PaintShape::Polygon(points) } else { PaintShape::Path(points) };
                            mesh.stroke(&shape, DataWidth::points(style.medium), color);
                        }
                    });
                });
            }
            (HoverShape::Path(path), _, _) => self.paint_path(&painter, style, &view, path),
            (HoverShape::SharedPath(path), _, _) => self.paint_path(&painter, style, &view, path),
            (HoverShape::Mask(mask), _, _) => {
                let look = MaskLook::of(mask, self.tint_opacity, self.edge_width);
                paint_mask(&painter, cx.id, &view, mask, self.color.map_or(style.line.egui(), |color| color.0), &look);
            }
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.role(Role::None);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// Highlights over the selected shapes, in the host's colour (a layer's colour), else the overlay line colour.
/// Decoration: no pointer, key or accessibility node; the selection's own frame or list carries those. Dashes start
/// afresh on each subpath, in screen points, so they do not crawl as the view zooms.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct SelectionOutline<'a> {
    #[common]
    common: Common,
    paths: &'a [BezPath],
    look: SelectionOutlineLook,
    /// The line colour (a layer's colour); the overlay line colour by default. Set by [`color`](Self::color).
    color: Option<DataColor>,
    /// The tone whose ink strokes the outline, resolved in the style function. Set by [`color`](Self::color).
    #[style_key]
    tone: Option<Tone>,
    /// The key outline, stroked after the paths at `stroke.heavy` in the outline colour.
    #[prop]
    key: Option<&'a BezPath>,
    /// The revision of the paths and the key: while it holds, the view, the colour and the look, the stroked shapes
    /// are kept in control memory and reused, and a pan by whole device pixels moves them instead of flattening the
    /// paths again (a dashed outline, while the view stays inside the area it was dashed for). The host changes it
    /// whenever a path changes. Without it the shapes are built every pass.
    #[prop]
    revision: Option<u64>,
}

/// What the shapes of a [`SelectionOutline`] are built from besides the view's centre: when none of it changed, the
/// kept shapes are the shapes to paint. The paths themselves are covered by `revision`.
#[derive(Clone, PartialEq)]
struct OutlineKey {
    revision: u64,
    /// The view with its centre zeroed: a pan keeps the key.
    view: CanvasView,
    color: Color32,
    look: SelectionOutlineLook,
    has_key: bool,
    style: OutlineStyle,
    pixels_per_point: f32,
}

/// The shapes of a selection outline under the key they were built for, and the view centre they were built at.
#[derive(Clone, Default)]
struct OutlineShapes {
    key: Option<OutlineKey>,
    centre: Point,
    /// The screen area the dashes were cut to, moved along with the shapes; `None` before the first build.
    clip: Option<egui::Rect>,
    shapes: Arc<Vec<Shape>>,
}

impl<'a> SelectionOutline<'a> {
    /// A solid outline of `paths` (document units), named `label`.
    pub fn solid(label: impl Into<Label>, paths: &'a [BezPath]) -> Self {
        SelectionOutline { common: Common::new(), paths, look: SelectionOutlineLook::Solid, color: None, tone: None, key: None, revision: None }
            .label(label)
    }

    /// A thin outline of `paths` (document units) with no halo, for every editable object in an edit mode, named
    /// `label`.
    pub fn faint(label: impl Into<Label>, paths: &'a [BezPath]) -> Self {
        SelectionOutline { common: Common::new(), paths, look: SelectionOutlineLook::Faint, color: None, tone: None, key: None, revision: None }
            .label(label)
    }

    /// A dashed outline of `paths` (document units), named `label`.
    pub fn dashed(label: impl Into<Label>, paths: &'a [BezPath]) -> Self {
        SelectionOutline { common: Common::new(), paths, look: SelectionOutlineLook::Dashed, color: None, tone: None, key: None, revision: None }
            .label(label)
    }
}

impl SelectionOutline<'_> {
    /// Strokes the outline in `color`: a data colour (a layer's colour), or a tone, whose ink the style function
    /// resolves. Replaces the colour or tone given before.
    #[must_use]
    pub fn color(mut self, color: impl Into<OutlineColor>) -> Self {
        match color.into() {
            OutlineColor::Data(color) => {
                self.color = Some(color);
                self.tone = None;
            }
            OutlineColor::Tone(tone) => {
                self.tone = Some(tone);
                self.color = None;
            }
        }
        self
    }

    fn line_color(&self, style: &OutlineStyle) -> Option<DataColor> {
        self.color.or(style.tone.map(|color| DataColor::new(color.egui())))
    }

    /// The shapes of the paths, then of the key path, under `view`; dashes are cut to `clip`.
    fn build(&self, view: &CanvasView, style: &OutlineStyle, clip: egui::Rect) -> Vec<Shape> {
        let mut shapes = Vec::new();
        for path in self.paths {
            for (mut points, closed) in path_runs(view, path) {
                match self.look {
                    SelectionOutlineLook::Solid => {
                        let (points, closed) = line_run(points, closed);
                        shapes.extend(run_shapes(style, points, closed, self.line_color(style), style.thin));
                    }
                    SelectionOutlineLook::Faint => {
                        let color = self.line_color(style).map_or(style.line.egui(), |color| color.0);
                        let stroke = egui::Stroke::new(style.thin, color);
                        let (points, closed) = line_run(points, closed);
                        shapes.push(if closed { Shape::closed_line(points, stroke) } else { Shape::line(points, stroke) });
                    }
                    SelectionOutlineLook::Dashed => {
                        if closed {
                            points.extend(points.first().copied());
                        }
                        let color = self.line_color(style).map_or(style.line.egui(), |color| color.0);
                        shapes.extend(dashed(&points, Dashes::new(style.dash, style.gap), style.medium, color, clip));
                    }
                }
            }
        }
        if let Some(key) = self.key {
            for (points, closed) in path_runs(view, key) {
                let (points, closed) = line_run(points, closed);
                shapes.extend(key_shapes(style, points, closed, self.line_color(style)));
            }
        }
        shapes
    }
}

impl Component for SelectionOutline<'_> {
    const ROLE: Role = Role::GRAPHICS_OBJECT;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = OutlineStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: SelectionOutlineStyleKey) -> OutlineStyle {
        outline_style(cx, key.tone)
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> egui::Vec2 {
        egui::Vec2::ZERO
    }

    /// Keeps the shapes in memory when the host gives a revision; without one `paint` builds them.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let (Some(revision), Some(space)) = (self.revision, canvas_space(&cx.env)) else { return };
        let style = cx.style.clone();
        let pixels_per_point = cx.ctx.pixels_per_point();
        let mut view = space.view;
        view.center = Point::ZERO;
        let key = OutlineKey {
            revision,
            view,
            color: self.line_color(&style).map_or(style.line.egui(), |color| color.0),
            look: self.look,
            has_key: self.key.is_some(),
            style,
            pixels_per_point,
        };
        let centre = space.view.center;
        let kept = cx.memory::<OutlineShapes>();
        if kept.key.as_ref() == Some(&key) {
            // A pan moves every point of the picture by the same screen vector; it is exact only on whole device
            // pixels, where the strokes' pixel alignment is the one a rebuild gives.
            let shift = space.view.map_vec(kept.centre - centre);
            let whole = |v: f32| (v * pixels_per_point - (v * pixels_per_point).round()).abs() < 1e-3;
            if shift == Vec2::ZERO {
                return;
            }
            // Dashes exist only inside the area they were cut to (`kit::dashed`): once a pan brings path from outside
            // it into view, the dashed look rebuilds.
            let clip = kept.clip.map(|clip| clip.translate(shift));
            let covered = !matches!(self.look, SelectionOutlineLook::Dashed) || clip.is_some_and(|clip| clip.contains_rect(space.view.rect));
            if whole(shift.x) && whole(shift.y) && covered {
                Arc::make_mut(&mut kept.shapes).iter_mut().for_each(|shape| shape.translate(shift));
                kept.centre = centre;
                kept.clip = clip;
                return;
            }
        }
        // A view's size of margin on each side, so a pan moves the kept dashes for that far before a rebuild.
        let clip = space.view.rect.expand2(space.view.rect.size());
        let shapes = Arc::new(self.build(&space.view, &key.style, clip));
        *cx.memory::<OutlineShapes>() = OutlineShapes { key: Some(key), centre, clip: Some(clip), shapes };
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let painter = ui.content_painter(cx);
        if self.revision.is_some() {
            painter.painter.extend(cx.recall::<OutlineShapes>().shapes.iter().cloned());
        } else {
            painter.painter.extend(self.build(&space.view, cx.style, space.view.rect));
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.role(Role::None);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
