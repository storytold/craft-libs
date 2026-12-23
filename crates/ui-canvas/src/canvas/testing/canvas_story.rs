//! The canvas the stories of canvas controls show their control on: a canvas over the [`stage`] with a document under
//! the control, drawn by [`RasterDisplay`] on the story document's ground: white with grey squares of
//! [`StoryDocument::SQUARE`] document pixels, which scale and turn with the view.

use crate::canvas::{Canvas, PixelRect, RasterDisplay, RasterSource};
use crate::contract::{Show as _, ShowContainer as _};
use crate::primitives::Revision;
use crate::runtime::env::Env;
use crate::testing::{StoryOutput, stage};
use craft_behavior::geometry::quad::Homography;
use craft_behavior::kurbo::{Affine, Line, ParamCurveNearest as _, PathEl, Point, Rect as DocRect, Shape as KurboShape, flatten};
use craft_behavior::{CanvasView, PixelSize};
use egui::{Color32, ColorImage, Rect, Ui};

/// The shared outline reader used to prepare story text without another font dependency in each story's crate.
pub use craft_font_catalog::FontOutline;

/// Converts fixed-cell text to filled glyph outlines, with flipped Y and each glyph centred in its cell.
/// Newlines start a row and absent glyphs use glyph zero through the shared font outline engine.
pub fn text_shapes(
    face: &craft_font_catalog::FontOutline<'_>,
    text: &str,
    origin: craft_behavior::kurbo::Point,
    cell: craft_behavior::kurbo::Vec2,
    size: f64,
    fill: egui::Color32,
) -> Result<Vec<StoryShape>, craft_font_catalog::OutlineError> {
    let scale = size / f64::from(face.metrics().units_per_em);
    let mut shapes = Vec::new();
    let (mut column, mut row) = (0usize, 0usize);
    for character in text.chars() {
        if character == '\n' {
            column = 0;
            row += 1;
            continue;
        }
        let path = face.outline(face.glyph_for(character).unwrap_or(0))?;
        if !path.elements().is_empty() {
            let scaled = Affine::scale_non_uniform(scale, -scale) * path;
            let centre = origin + craft_behavior::kurbo::Vec2::new((column as f64 + 0.5) * cell.x, (row as f64 + 0.5) * cell.y);
            let shift = centre - scaled.bounding_box().center();
            let positioned = Affine::translate(shift) * scaled;
            shapes.push(StoryShape::filled(&positioned, fill));
        }
        column += 1;
    }
    Ok(shapes)
}

/// A document with no picture: the ground shows over all of it. [`StoryDocument::STANDARD`] is the document of a
/// story that shows no picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoryDocument(PixelSize);

impl StoryDocument {
    /// The story document: 640 by 400 pixels.
    pub const STANDARD: StoryDocument = StoryDocument(PixelSize::new(640, 400));

    /// The side of a ground square, in document pixels.
    pub const SQUARE: f64 = 40.0;

    /// The ground's colour at the document point `p`: grey squares on white, the first square grey.
    pub fn ground(p: Point) -> Color32 {
        let (column, row) = ((p.x / Self::SQUARE).floor() as i64, (p.y / Self::SQUARE).floor() as i64);
        if (column + row).rem_euclid(2) == 0 { GROUND_DARK } else { GROUND_LIGHT }
    }

    /// A transparent document of `width` by `height` pixels.
    pub const fn new(width: u32, height: u32) -> Self {
        StoryDocument(PixelSize::new(width, height))
    }

    /// The document's rect, in document units.
    pub fn rect(&self) -> DocRect {
        DocRect::new(0.0, 0.0, f64::from(self.0.width), f64::from(self.0.height))
    }

    /// The document's middle, in document units.
    pub fn centre(&self) -> Point {
        self.rect().center()
    }

    /// The view of `room` that shows the document at `percent` centred on its middle ([`story_view`]).
    pub fn view(&self, room: Rect, pixels_per_point: f32, percent: f64) -> CanvasView {
        story_view(room, pixels_per_point, self.centre(), percent)
    }
}

impl RasterSource for StoryDocument {
    fn size(&self) -> PixelSize {
        self.0
    }

    fn revision(&self) -> Revision {
        Revision::new(1)
    }

    fn damage(&self, _: Revision) -> Option<PixelRect> {
        Some(PixelRect::default())
    }

    fn read(&self, _: PixelRect, _: u32, out: &mut ColorImage) {
        out.pixels.fill(Color32::TRANSPARENT);
    }
}

/// The ground's light and dark colours.
const GROUND_LIGHT: Color32 = Color32::from_rgb(255, 255, 255);
const GROUND_DARK: Color32 = Color32::from_rgb(204, 204, 204);

/// Calls `paint` with the document point at the centre of each texel of `out`, which holds `region` at one texel per
/// `factor` pixels, and the texel.
fn each_pixel(region: PixelRect, factor: u32, out: &mut ColorImage, mut paint: impl FnMut(Point, &mut Color32)) {
    let width = out.size[0];
    let step = f64::from(factor);
    for (index, pixel) in out.pixels.iter_mut().enumerate() {
        let (column, row) = ((index % width) as f64, (index / width) as f64);
        paint(Point::new(f64::from(region.x0) + (column + 0.5) * step, f64::from(region.y0) + (row + 0.5) * step), pixel);
    }
}

/// `picture` on the story document's ground: the picture's pixels over [`StoryDocument::ground`].
pub fn on_ground(picture: &dyn RasterSource) -> impl RasterSource + '_ {
    OnGround(picture)
}

struct OnGround<'a>(&'a dyn RasterSource);

impl RasterSource for OnGround<'_> {
    fn size(&self) -> PixelSize {
        self.0.size()
    }

    fn revision(&self) -> Revision {
        self.0.revision()
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        self.0.damage(since)
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        self.0.read(region, factor, out);
        each_pixel(region, factor, out, |p, pixel| *pixel = StoryDocument::ground(p).blend(*pixel));
    }
}

/// A view of `room` with the document point `centre` at its middle, at `percent` of one device pixel per document
/// unit (100: one device pixel per document pixel) for `pixels_per_point` device pixels per point.
pub fn story_view(room: Rect, pixels_per_point: f32, centre: Point, percent: f64) -> CanvasView {
    CanvasView::new(room, centre, percent / 100.0 / f64::from(pixels_per_point))
}

/// Shows `control` as the only canvas control of a canvas over the [`stage`] of `ui`, over [`StoryDocument::STANDARD`]
/// at 100 % centred on its middle ([`story_view`]), and returns the control's output. The control gets the canvas's
/// rect and the view it shows.
pub fn on_canvas<R: Into<StoryOutput>>(ui: &mut Ui, control: impl FnMut(&mut Ui, Rect, &CanvasView) -> R) -> StoryOutput {
    on_picture(ui, &StoryDocument::STANDARD, control)
}

/// The same over `picture`, at 100 % centred on its middle.
pub fn on_picture<R: Into<StoryOutput>>(
    ui: &mut Ui,
    picture: &dyn RasterSource,
    control: impl FnMut(&mut Ui, Rect, &CanvasView) -> R,
) -> StoryOutput {
    let size = picture.size();
    let centre = Point::new(f64::from(size.width) / 2.0, f64::from(size.height) / 2.0);
    on_canvas_view(ui, |room, ppp| story_view(room, ppp, centre, 100.0), Some(picture), control)
}

/// The same over the view `view` makes of the room left in `ui` and its pixels per point, and over `document`
/// ([`on_canvas_with`]).
pub fn on_canvas_view<R: Into<StoryOutput>>(
    ui: &mut Ui,
    view: impl FnOnce(Rect, f32) -> CanvasView,
    document: Option<&dyn RasterSource>,
    mut control: impl FnMut(&mut Ui, Rect, &CanvasView) -> R,
) -> StoryOutput {
    let room = stage(ui);
    let view = view(room, ui.pixels_per_point());
    on_canvas_with(ui, room, Canvas::new("Document").view(view), document, |ui, rect| control(ui, rect, &view))
}

/// Shows `control` as the only canvas control of `canvas`, which the caller sets up over `room` (from [`stage`]), over
/// `document` (none: the bare canvas, for a story that draws its own document), and returns the control's output.
/// The body runs once to measure and once to draw, so `control` builds the control on each call. The document shows
/// only under a canvas with a view.
pub fn on_canvas_with<R: Into<StoryOutput>>(
    ui: &mut Ui,
    room: Rect,
    canvas: Canvas<'_>,
    document: Option<&dyn RasterSource>,
    mut control: impl FnMut(&mut Ui, Rect) -> R,
) -> StoryOutput {
    let shown = canvas.show_at(ui, room, |ui, body| {
        if let Some(document) = document {
            show_document(ui, body.rect, document);
        }
        control(ui, body.rect)
    });
    shown.inner.map(Into::into).unwrap_or_default()
}

/// Shows `canvas`, which shows its own rulers ([`Canvas::with_rulers`]), over `room` and `document` as
/// [`on_canvas_with`] does, with no control in its body, and returns what the rulers reported.
pub fn on_ruled_canvas(ui: &mut Ui, room: Rect, canvas: Canvas<'_>, document: Option<&dyn RasterSource>) -> StoryOutput {
    let shown = canvas.show_at(ui, room, |ui, body| {
        if let Some(document) = document {
            show_document(ui, body.rect, document);
        }
    });
    shown.output.rulers.map(Into::into).unwrap_or_default()
}

/// Shows `document` on the story document's ground ([`on_ground`]) at the canvas rect `at`, in the body of a canvas
/// with a view, under the canvas controls shown after it.
pub fn show_document(ui: &mut Ui, at: Rect, document: &dyn RasterSource) {
    RasterDisplay::new("", &on_ground(document)).show_at(ui, at);
}

/// A story's picture: `width` by `height` pixels, each the colour `paint` gives for the document point at its centre.
/// A picture that changes takes a new [`revision`](Self::revision) with each change.
pub struct StoryPicture<F> {
    size: PixelSize,
    revision: Revision,
    paint: F,
}

impl<F: Fn(Point) -> Color32> StoryPicture<F> {
    /// A picture of `width` by `height` pixels painted by `paint`.
    pub fn new(width: u32, height: u32, paint: F) -> Self {
        StoryPicture { size: PixelSize::new(width, height), revision: Revision::new(1), paint }
    }

    /// The same picture at `revision`, which changes whenever what `paint` gives changes.
    #[must_use]
    pub fn revision(mut self, revision: u64) -> Self {
        self.revision = Revision::new(revision);
        self
    }
}

impl<F: Fn(Point) -> Color32> RasterSource for StoryPicture<F> {
    fn size(&self) -> PixelSize {
        self.size
    }

    fn revision(&self) -> Revision {
        self.revision
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        (since == self.revision).then(PixelRect::default)
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        each_pixel(region, factor, out, |p, pixel| *pixel = (self.paint)(p));
    }
}

/// The outline width of a story's objects, in document pixels.
pub const OUTLINE: f64 = 2.0;

/// The colour story objects are drawn in: the theme's accent at `strength` (0 to 1) of its opacity.
pub fn accent(ui: &Ui, strength: f32) -> Color32 {
    crate::style::rgba_color(Env::of(ui).tokens.color.accent.indicator).gamma_multiply(strength)
}

/// A shape on a story's picture ([`paint_shapes`]), in document pixels: filled, outlined, or both.
#[derive(Clone, Debug)]
pub struct StoryShape {
    /// The edges of the shape's subpaths, each closed for the fill.
    fill_edges: Vec<Line>,
    /// The edges the outline follows: an open subpath is not closed.
    outline_edges: Vec<Line>,
    fill: Color32,
    outline: Option<(f64, Color32)>,
    bounds: DocRect,
}

impl StoryShape {
    /// `shape` filled with `fill`.
    pub fn filled(shape: &impl KurboShape, fill: Color32) -> Self {
        let (mut fill_edges, mut outline_edges) = (Vec::new(), Vec::new());
        let (mut first, mut last) = (None, Point::ZERO);
        let close = |first: &mut Option<Point>, last: Point, fill_edges: &mut Vec<Line>| {
            if let Some(start) = first.take()
                && start != last
            {
                fill_edges.push(Line::new(last, start));
            }
        };
        flatten(shape.path_elements(TOLERANCE), TOLERANCE, |element| match element {
            PathEl::MoveTo(p) => {
                close(&mut first, last, &mut fill_edges);
                (first, last) = (Some(p), p);
            }
            PathEl::LineTo(p) => {
                let edge = Line::new(last, p);
                fill_edges.push(edge);
                outline_edges.push(edge);
                last = p;
            }
            PathEl::ClosePath => {
                if let Some(start) = first
                    && start != last
                {
                    outline_edges.push(Line::new(last, start));
                }
                close(&mut first, last, &mut fill_edges);
            }
            PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
        });
        close(&mut first, last, &mut fill_edges);
        StoryShape { fill_edges, outline_edges, fill, outline: None, bounds: shape.bounding_box() }
    }

    /// `shape`'s outline alone: `width` document pixels of `color`.
    pub fn line(shape: &impl KurboShape, width: f64, color: Color32) -> Self {
        StoryShape::filled(shape, Color32::TRANSPARENT).outlined(width, color)
    }

    /// The same shape with an outline of `width` document pixels of `color`, centred on its edge.
    #[must_use]
    pub fn outlined(mut self, width: f64, color: Color32) -> Self {
        self.outline = Some((width, color));
        self
    }

    /// The shape's colour at `p` over `under`, its edges smoothed over one document pixel.
    fn over(&self, under: Color32, p: Point) -> Color32 {
        let reach = self.outline.map_or(0.0, |(width, _)| width / 2.0) + 1.0;
        if !self.bounds.inflate(reach, reach).contains(p) {
            return under;
        }
        let distance = |edges: &[Line]| edges.iter().map(|edge| edge.nearest(p, 0.0).distance_sq).fold(f64::INFINITY, f64::min).sqrt();
        let mut color = under;
        if self.fill.a() > 0 {
            let crossings = self.fill_edges.iter().filter(|edge| crosses(edge, p)).count();
            let edge = distance(&self.fill_edges);
            let signed = if crossings % 2 == 1 { edge } else { -edge };
            color = color.blend(self.fill.gamma_multiply((0.5 + signed).clamp(0.0, 1.0) as f32));
        }
        if let Some((width, line)) = self.outline {
            let covered = (width / 2.0 + 0.5 - distance(&self.outline_edges)).clamp(0.0, 1.0);
            color = color.blend(line.gamma_multiply(covered as f32));
        }
        color
    }
}

/// How closely a story shape's curves are followed, in document pixels.
const TOLERANCE: f64 = 0.25;

/// Whether a ray from `p` towards +x crosses `edge`.
fn crosses(edge: &Line, p: Point) -> bool {
    let (a, b) = (edge.p0, edge.p1);
    (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x)
}

/// `shapes` over `under` at the document point `p`, each later shape over the earlier ones.
pub fn paint_shapes(shapes: &[StoryShape], under: Color32, p: Point) -> Color32 {
    shapes.iter().fold(under, |color, shape| shape.over(color, p))
}

/// Shows `picture`, named `label`, filling the document quad `quad` (its corners clockwise from the top left) at the
/// canvas rect `at`, over the document and under the canvas controls shown after it. A quad with no area shows nothing.
pub fn show_quad(ui: &mut Ui, at: Rect, label: &'static str, quad: [Point; 4], picture: &dyn RasterSource) {
    if let Some(frame) = Homography::unit_to_quad(quad) {
        RasterDisplay::new(label, picture).mapped(frame, 1).show_at(ui, at);
    }
}
