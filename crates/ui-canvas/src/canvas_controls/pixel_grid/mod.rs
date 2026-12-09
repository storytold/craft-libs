//! `PixelGrid`: View > Show > Pixel Grid, a canvas control (20.6). Shown above 500 percent, one device pixel wide,
//! lightening a dark pixel by about a quarter and darkening a light one, only over pixels that have content (never over
//! the checkerboard). The line colour fades from white to black across a band of luma instead of switching at one cut,
//! so mid-tone images get an even grid.
//!
//! The grid follows the composite of the part in view: it reads it through the same `RasterSource` as the raster
//! display and keeps the line colours of a padded region at one revision in a texture, one texel per document pixel
//! holding the colour of the lines along that pixel's left and top edges, so panning within the padding costs nothing
//! and the work is bounded by the viewport. Each line in view is one quad a device pixel wide that samples its column
//! or row of that texture, so every cell edge in view is drawn however many colours the lines change through, at one
//! quad per line.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::canvas::{PixelRect, RasterSource, canvas_space};
use crate::contract::{Access, Common, Component, Cx, MeasureCx, PaintUi, Props as _, Role};
use crate::primitives::textures::UNTINTED;
use crate::primitives::{CachedTexture, Revision, TextureStore, TextureStoreOptions};
use crate::runtime::env::Label;
use crate::runtime::memory::Remember as _;
use crate::style::{ComponentStyle, StyleCx};
use craft_behavior::kurbo::Point;
use craft_behavior::{CanvasView, Input, Metrics};
use egui::epaint::{Mesh, Vertex};
use egui::{Color32, ColorImage, Context, Id, Pos2, Response, Shape, TextureOptions};

/// The line is fully white at or below the first luma and fully black (at `LIGHT_SCALE` strength) at or above the
/// second; between them the two blend.
const FADE_LUMA: [f32; 2] = [0.35, 0.75];

/// The share of black in the line is kept to this many steps, so noisy mid-tone pixels fall into a few colours and the
/// grid over them reads even.
const FADE_STEPS: f32 = 8.0;

/// Luminance of the checker under a see-through pixel when deciding light or dark; between the default checker's two
/// greys.
const CHECKER_LUMA: f32 = 0.9;

/// The region whose line colours the control's texture holds, and the source revision they show, kept in the
/// control's memory.
#[derive(Clone, Default)]
struct GridCache {
    revision: Option<Revision>,
    region: PixelRect,
}

/// The one picture of a control's texture store: the line colours of its cached region.
#[derive(Clone, PartialEq, Eq, Hash)]
struct LineColors;

/// The style of the pixel grid: the control's lines are data-derived, so only the metrics.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PixelGridStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// The pixel grid over a raster document.
#[derive(crate::contract::Component)]
#[component(canvas_control, content_painter)]
pub struct PixelGrid<'a> {
    #[common]
    common: Common,
    source: &'a dyn RasterSource,
}

impl<'a> PixelGrid<'a> {
    /// The grid over the composite `source`, named `label`.
    pub fn new(label: impl Into<Label>, source: &'a dyn RasterSource) -> Self {
        PixelGrid { common: Common::new(), source }.label(label)
    }

    /// The grid shows above this device zoom (500 percent).
    pub const MIN_ZOOM: f64 = 5.0;
    /// How far a line moves its pixel toward white or black.
    pub const STRENGTH: f32 = 0.25;
    /// How much of [`STRENGTH`](Self::STRENGTH) a lightening line uses (white reads stronger).
    pub const LIGHT_SCALE: f32 = 0.64;
    /// The cached region snaps outward to multiples of this many pixels.
    pub const REGION_SNAP: i32 = 64;

    /// Whether the grid shows at `device_zoom` (device pixels per document pixel): strictly above
    /// [`MIN_ZOOM`](Self::MIN_ZOOM).
    pub fn shows_at(device_zoom: f64) -> bool {
        device_zoom > Self::MIN_ZOOM
    }

    /// How light the line is over a pixel of `luma`: 0 a white line, 1 a black one; smoothstep across luma 0.35..0.75,
    /// `x = clamp((luma - 0.35) / 0.4, 0, 1)`, `round(x² (3 - 2x) · 8) / 8`. A luma that is not finite reads as 0.
    pub fn light_share(luma: f32) -> f32 {
        let luma = if luma.is_finite() { luma } else { 0.0 };
        let x = ((luma - FADE_LUMA[0]) / (FADE_LUMA[1] - FADE_LUMA[0])).clamp(0.0, 1.0);
        (x * x * (3.0 - 2.0 * x) * FADE_STEPS).round() / FADE_STEPS
    }

    /// The line colour over a pixel of straight-alpha `rgba` (0..=1), or `None` where alpha is NaN or at most 0, or the
    /// result rounds to alpha 0. `a = min(alpha, 1)`, `luma = 0.299 r + 0.587 g + 0.114 b`,
    /// `shown = luma·a + 0.9·(1 - a)` (the checker's luma), `t = light_share(shown)`, `white = STRENGTH·a·(1 - t)`,
    /// `black = STRENGTH·a·LIGHT_SCALE·t`; the colour is grey `round(white / (white + black) · 255)` at alpha
    /// `round((white + black) · 255)`, unmultiplied.
    pub fn cell_color(rgba: [f32; 4]) -> Option<Color32> {
        let alpha = rgba[3];
        if alpha.is_nan() || alpha <= 0.0 {
            return None;
        }
        let alpha = alpha.min(1.0);
        let luma = 0.299 * rgba[0] + 0.587 * rgba[1] + 0.114 * rgba[2];
        let shown = luma * alpha + CHECKER_LUMA * (1.0 - alpha);
        let share = Self::light_share(shown);
        // A white layer and a black layer over the pixel, as one grey with the combined alpha.
        let (white, black) = (Self::STRENGTH * alpha * (1.0 - share), Self::STRENGTH * alpha * Self::LIGHT_SCALE * share);
        let total = white + black;
        let coverage = (total * 255.0).round() as u8;
        if coverage == 0 {
            return None;
        }
        let grey = (white / total * 255.0).round() as u8;
        Some(Color32::from_rgba_unmultiplied(grey, grey, grey, coverage))
    }

    /// The line colours of `rect`, whose pixels `px` are straight-alpha floats row by row: one texel per pixel, the
    /// [`cell_color`](Self::cell_color) of the lines along its left and top edges, transparent where it has none. Each
    /// pixel owns its left and top edge, so the region's right and bottom edges carry no line.
    pub fn line_colors(px: &[[f32; 4]], rect: PixelRect) -> ColorImage {
        let size = [rect.width().unsigned_abs() as usize, rect.height().unsigned_abs() as usize];
        let texels = size[0] * size[1];
        let pixels = (0..texels).map(|at| px.get(at).and_then(|p| Self::cell_color(*p)).unwrap_or(Color32::TRANSPARENT)).collect();
        ColorImage::new(size, pixels)
    }

    /// The region to cache for a view showing `visible`: inside `bounds`, grown outward to
    /// [`REGION_SNAP`](Self::REGION_SNAP).
    pub fn cache_region(visible: PixelRect, bounds: PixelRect) -> PixelRect {
        let seen = visible.intersect(&bounds);
        if seen.is_empty() {
            return PixelRect::default();
        }
        let down = |n: i32| n.div_euclid(Self::REGION_SNAP) * Self::REGION_SNAP;
        let up = |n: i32| down(n.saturating_add(Self::REGION_SNAP - 1));
        PixelRect::new(down(seen.x0), down(seen.y0), up(seen.x1), up(seen.y1)).intersect(&bounds)
    }

    /// The line colours of `region` of the composite.
    fn read_line_colors(&self, region: PixelRect) -> ColorImage {
        let mut image = ColorImage::filled([region.width() as usize, region.height() as usize], Color32::TRANSPARENT);
        self.source.read(region, 1, &mut image);
        let px: Vec<[f32; 4]> = image.pixels.iter().map(|c| c.to_srgba_unmultiplied().map(|v| f32::from(v) / 255.0)).collect();
        Self::line_colors(&px, region)
    }

    /// The store of the control `id`'s line colours, sampled nearest so each line takes its cells' colours exactly.
    fn store(ctx: &Context, id: Id) -> TextureStore<LineColors> {
        TextureStore::in_context(ctx, (id, "craft-ui-pixel-grid"), TextureStoreOptions::pages().filter(TextureOptions::NEAREST))
    }

    /// The document pixels `view` shows.
    fn visible(view: &CanvasView) -> PixelRect {
        let shown = view.visible();
        let pixel = |n: f64, round: fn(f64) -> f64| round(n).clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
        PixelRect::new(pixel(shown.x0, f64::floor), pixel(shown.y0, f64::floor), pixel(shown.x1, f64::ceil), pixel(shown.y1, f64::ceil))
    }
}

/// `v` (points) on the centre of the device pixel that holds it, as a one-device-pixel rule sits.
fn snap(v: f32, pixels_per_point: f32) -> f32 {
    ((v * pixels_per_point).floor() + 0.5) / pixels_per_point
}

/// One line from `from` to `to` on screen, a device pixel wide, snapped across its run onto device pixel centres, with
/// the texture coordinates `uv_from` and `uv_to` at its ends.
fn add_line(mesh: &mut Mesh, (from, to): (Pos2, Pos2), (uv_from, uv_to): (Pos2, Pos2), pixels_per_point: f32) {
    let half = 0.5 / pixels_per_point;
    let level = (to.y - from.y).abs() <= (to.x - from.x).abs();
    let corners = if level {
        let (from, to) = (Pos2::new(from.x, snap(from.y, pixels_per_point)), Pos2::new(to.x, snap(to.y, pixels_per_point)));
        [Pos2::new(from.x, from.y - half), Pos2::new(to.x, to.y - half), Pos2::new(to.x, to.y + half), Pos2::new(from.x, from.y + half)]
    } else {
        let (from, to) = (Pos2::new(snap(from.x, pixels_per_point), from.y), Pos2::new(snap(to.x, pixels_per_point), to.y));
        [Pos2::new(from.x - half, from.y), Pos2::new(to.x - half, to.y), Pos2::new(to.x + half, to.y), Pos2::new(from.x + half, from.y)]
    };
    let first = u32::try_from(mesh.vertices.len()).unwrap_or(u32::MAX);
    let uvs = [uv_from, uv_to, uv_to, uv_from];
    mesh.vertices.extend(corners.into_iter().zip(uvs).map(|(pos, uv)| Vertex { pos, uv, color: UNTINTED }));
    mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|at| first.saturating_add(at)));
}

/// The lines `view` shows of the grid of `region`, whose line colours `texture` holds: one quad per vertical line and
/// one per horizontal line in view, each sampling the texels of the cells it borders along its length.
fn lines_mesh(view: &CanvasView, region: PixelRect, texture: CachedTexture, pixels_per_point: f32) -> Option<Mesh> {
    let shown = PixelGrid::visible(view).intersect(&region);
    if shown.is_empty() {
        return None;
    }
    let uv = texture.uv();
    let (width, height) = (region.width() as f32, region.height() as f32);
    let texel = |x: f32, y: f32| Pos2::new(uv.min.x + x / width * uv.width(), uv.min.y + y / height * uv.height());
    let screen = |x: i32, y: i32| view.to_screen(Point::new(f64::from(x), f64::from(y)));
    let (top, bottom) = ((shown.y0 - region.y0) as f32, (shown.y1 - region.y0) as f32);
    let (left, right) = ((shown.x0 - region.x0) as f32, (shown.x1 - region.x0) as f32);
    let mut mesh = Mesh::with_texture(texture.id);
    for x in shown.x0..shown.x1 {
        let column = (x - region.x0) as f32 + 0.5;
        add_line(&mut mesh, (screen(x, shown.y0), screen(x, shown.y1)), (texel(column, top), texel(column, bottom)), pixels_per_point);
    }
    for y in shown.y0..shown.y1 {
        let row = (y - region.y0) as f32 + 0.5;
        add_line(&mut mesh, (screen(shown.x0, y), screen(shown.x1, y)), (texel(left, row), texel(right, row)), pixels_per_point);
    }
    Some(mesh)
}

impl Component for PixelGrid<'_> {
    const ROLE: Role = Role::GRAPHICS_OBJECT;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = PixelGridStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PixelGridStyleKey) -> PixelGridStyle {
        PixelGridStyle { metrics: Metrics::new() }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> egui::Vec2 {
        egui::Vec2::ZERO
    }

    /// Reads the composite when the view left the cached region (all of the new region), or the revision changed (the
    /// part the source reports damaged since the cached one, or all of the region where it cannot tell), into the line
    /// colours of the control's texture.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env).filter(|space| Self::shows_at(space.zoom_device())) else { return };
        let bounds = PixelRect::of_size(self.source.size());
        let visible = Self::visible(&space.view);
        let need = visible.intersect(&bounds);
        if need.is_empty() {
            return;
        }
        let (ctx, store) = (cx.ctx.clone(), Self::store(&cx.ctx, cx.id));
        let revision = self.source.revision();
        let cache = cx.memory::<GridCache>().clone();
        let covers = cache.region.intersect(&need) == need;
        let held = cache.revision.filter(|since| covers && store.state(&ctx, &LineColors, *since).shown().is_some());
        if held == Some(revision) {
            return;
        }
        // The texture still shows the view: only what the source reports changed since its revision is read.
        if let Some(damage) = held.and_then(|since| self.source.damage(since)) {
            let dirty = damage.intersect(&cache.region);
            let (origin, image) = if dirty.is_empty() {
                ([0, 0], ColorImage::new([0, 0], Vec::new()))
            } else {
                ([(dirty.x0 - cache.region.x0).unsigned_abs(), (dirty.y0 - cache.region.y0).unsigned_abs()], self.read_line_colors(dirty))
            };
            if store.put_region(&ctx, &LineColors, revision, origin, image).is_some() {
                cx.memory::<GridCache>().revision = Some(revision);
                return;
            }
        }
        let region = Self::cache_region(visible, bounds);
        store.put(&ctx, LineColors, revision, self.read_line_colors(region));
        *cx.memory::<GridCache>() = GridCache { revision: Some(revision), region };
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env).filter(|space| Self::shows_at(space.zoom_device())) else { return };
        let cache = cx.recall::<GridCache>();
        let Some(revision) = cache.revision else { return };
        let texture = Self::store(&cx.ctx, cx.id).state(&cx.ctx, &LineColors, revision).shown();
        // A texture reduced past the device's limit no longer has a texel per pixel.
        let whole = [cache.region.width().unsigned_abs(), cache.region.height().unsigned_abs()];
        let Some(texture) = texture.filter(|texture| [texture.size.width, texture.size.height] == whole) else { return };
        let painter = ui.content_painter(cx);
        if let Some(mesh) = lines_mesh(&space.view, cache.region, texture, painter.pixels_per_point()) {
            painter.painter.add(Shape::mesh(mesh));
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.role(Role::None);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
