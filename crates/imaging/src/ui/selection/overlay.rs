//! [`SelectionOverlay`]: the selection on the canvas as a preview and marching ants.

use std::sync::Arc;

use craft_behavior::kurbo::Point;
use craft_behavior::{Input, Metrics, PixelSize};
use craft_theme::Rgba;
use craft_ui::canvas::{PixelRect, RasterDisplay, RasterSource, canvas_space};
use craft_ui::canvas_controls::{Marquee, MarqueeLook};
use craft_ui::contract::{Access, Component, Cx, MeasureCx, NoValue, Outcome, Pattern, Props, Remember as _, Role, Show as _};
use craft_ui::primitives::Revision;
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::style::{ComponentStyle, StyleCx};
use egui::{Color32, ColorImage, Rect, Response, Ui, Vec2};

use crate::selection::{PreviewMode, QuickMaskLook, over_in_linear_light};
use crate::trace::{MaskRect, MaskSource, Segment, bounded_step, outline, quantised_region, trace_step};

craft_ui::words! {
    /// The accessible name and value of the selection overlay, English by default.
    #[non_exhaustive]
    pub struct SelectionWords {
        /// The preview's name.
        preview: "selectionOverlay.preview" = "Selection preview";
        /// The value with nothing selected.
        nothing: "selectionOverlay.nothing" = "No selection";
        /// The value: the content bounds, each number with the document's unit.
        bounds: template "selectionOverlay.bounds" = "{width} × {height} at {x}, {y}";
        /// Appended to the value while a preview shows.
        with_mode: template "selectionOverlay.withMode" = "{value}, {mode}";
        /// The grayscale preview.
        grayscale: "selectionOverlay.grayscale" = "Grayscale";
        /// The black matte preview.
        black_matte: "selectionOverlay.blackMatte" = "Black Matte";
        /// The white matte preview.
        white_matte: "selectionOverlay.whiteMatte" = "White Matte";
        /// The Quick Mask preview.
        quick_mask: "selectionOverlay.quickMask" = "Quick Mask";
    }
}

/// Where the overlay's outline comes from.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub enum OutlineSource<'a> {
    /// The app's mask: the overlay traces it ([`crate::trace::outline`]) and caches the segments, and builds the
    /// preview texture from it.
    Mask(&'a dyn MaskSource),
    /// Segments the app traced itself (in a job), in document pixels of the full-size document, with the content
    /// `bounds` for the accessible value. Drawn as they are: no cache, no preview texture.
    #[non_exhaustive]
    Segments {
        /// The traced edges.
        segments: &'a [Segment],
        /// The content bounds.
        bounds: MaskRect,
    },
}

impl<'a, M: MaskSource> From<&'a M> for OutlineSource<'a> {
    fn from(mask: &'a M) -> Self {
        OutlineSource::Mask(mask)
    }
}

/// A point to point map in document pixels: where a Free Transform puts the selection, or the app's warp.
pub struct PointMap<'a> {
    map: Box<dyn Fn(Point) -> Option<Point> + 'a>,
    bends: bool,
}

impl<'a> PointMap<'a> {
    /// The map that runs `map`; it may drop a point (past a Distort's horizon). Without [`bends`](Self::bends), a segment
    /// with an unmapped end is left out.
    pub fn new(map: impl Fn(Point) -> Option<Point> + 'a) -> Self {
        PointMap { map: Box::new(map), bends: false }
    }

    /// Marks the map as bending: the ants are cut into pieces of at most 8 pt and the pieces past the horizon dropped.
    #[must_use]
    pub fn bends(mut self) -> Self {
        self.bends = true;
        self
    }

    fn apply(&self, point: Point) -> Option<Point> {
        (self.map)(point)
    }

    /// The segment `a`–`b` through the map, as the pieces that stay mapped. A straight map keeps the segment whole and
    /// drops it when an end is unmapped. A bending map does not keep a straight line straight, so the segment is cut
    /// into pieces `piece` document units long at most (the view's 8 pt), and each piece with an unmapped end is
    /// dropped.
    fn lines(&self, a: Point, b: Point, piece: f64) -> Vec<(Point, Point)> {
        if !self.bends {
            return self.apply(a).zip(self.apply(b)).into_iter().collect();
        }
        let length = (b - a).hypot();
        let count = if length.is_finite() && piece > 0.0 { (length / piece).ceil().clamp(1.0, 256.0) as usize } else { 1 };
        let at = |i: usize| a.lerp(b, i as f64 / count as f64);
        let ends: Vec<Option<Point>> = (0..=count).map(|i| self.apply(at(i))).collect();
        ends.windows(2).filter_map(|pair| pair[0].zip(pair[1])).collect()
    }
}

/// What a selection overlay reports.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SelectionOverlayOutput {
    /// The selection's content bounds in full-size document pixels, `None` when nothing is selected.
    pub bounds: Option<MaskRect>,
    /// The trace ran this pass (the mask's revision, the step, the region or the reduction changed); `false` when the
    /// cached segments were drawn. For a performance readout and tests.
    pub retraced: bool,
}

/// The selection on the canvas, shown once per pass over the canvas rect before the tool's paint.
///
/// What it draws, bottom first:
/// - The preview ([`preview`](Self::preview)), when the mode is not `None` and the source is a mask: a raster display
///   of [`PreviewMode::pixel`] over the whole document, blended in linear light over the [`backdrop`](Self::backdrop)
///   when there is one, and rebuilt only when the mask's revision, the mode, the look, the reduction or the backdrop's
///   revision changes.
/// - The ants ([`MarqueeLook::Ants`]) along the selection's boundary, when [`visible`](Self::visible). Hidden ants keep
///   the preview.
///
/// The trace, for a mask source: step [`trace_step`] of the view's device zoom and the [`reduction`](Self::reduction);
/// region [`quantised_region`] of the view's visible bounds shifted back by the [`offset`](Self::offset), so a small
/// pan reuses the trace; bounds the mask's content bounds (the whole canvas when [`MaskSource::outside`] is above 0)
/// within the region. With a [`mapped`](Self::mapped) outline the whole selection is traced instead (a Free Transform
/// may carry parts from outside the view into it) with [`bounded_step`]. Segments are scaled up by the reduction and clamped to the canvas's document, so the ants of a reduced
/// copy whose size is not a multiple of the reduction stay off the pasteboard.
/// The trace is kept per overlay and runs again only when the mask's revision, the step, the region, the reduction or
/// the canvas's document changes.
///
/// Each segment end moves by the [`offset`](Self::offset), then through the [`mapped`](Self::mapped) map, then through
/// the canvas view, so the ants are crisp on device pixels at any zoom and rotation.
///
/// AccessKit: the ants are one graphics object named by the label and valued with the content bounds in the
/// [`unit`](Self::unit) ("120 × 80 at 40, 20") or "No selection"; a preview adds its mode's name.
#[must_use = "show the overlay with `show_at`"]
#[derive(Pattern, Props)]
pub struct SelectionOverlay<'a> {
    label: Label,
    source: OutlineSource<'a>,
    /// Whether the ants show (View > Show > Selection Edges, and not while a polygonal or magnetic lasso outline
    /// replaces the selection). Hidden ants keep the preview.
    #[prop]
    visible: bool,
    /// Draws the ants this many whole document pixels from where the selection is: a floating piece, a selection drag
    /// in progress, layers moved together with the selection.
    #[prop(quantity = "offset")]
    offset: [i32; 2],
    /// The source is reduced this many times (Select and Mask's preview proxy): its pixels are that many document
    /// pixels each way. 0 counts as 1.
    #[prop(quantity = "reduction")]
    reduction: u32,
    /// Draws the outline through `map` (a [`PointMap`], bends kept); `None` draws it where it is.
    #[prop]
    mapped: Option<PointMap<'a>>,
    /// The Selection Preview mode (Color Range's modes, or Quick Mask).
    #[prop]
    preview: PreviewMode,
    /// The Quick Mask tint, for [`PreviewMode::QuickMask`].
    #[prop]
    quick_mask: QuickMaskLook,
    /// The unit the accessible value's numbers are written in (the rulers' unit).
    #[prop]
    unit: UnitKind,
    /// Blends the preview in linear light over this picture, the one the canvas shows under the overlay (the
    /// document's composite, in the same document pixels; its size divided by the [`reduction`](Self::reduction),
    /// rounded up, is the mask's). Where the backdrop is opaque, a texel is drawn so that it shows as
    /// [`over_in_linear_light`] of the preview's pixel over it; where it is partly opaque, its opaque part shows so and
    /// the rest as the painter's blend; where it is transparent or ends before the preview, and with a backdrop of
    /// another size, the preview is drawn as without one, for the painter to blend. A clear preview pixel stays clear.
    /// The Type Mask tools set it (storytold/photocraft#12083); without it the preview keeps the painter's blend.
    #[prop]
    backdrop: Option<&'a dyn RasterSource>,
}

impl<'a> SelectionOverlay<'a> {
    /// The selection of `source` (a `&impl MaskSource`, or [`OutlineSource::Segments`]), named `label`: ants shown,
    /// no offset, no reduction, no map, no preview, in pixels.
    pub fn new(label: impl Into<Label>, source: impl Into<OutlineSource<'a>>) -> Self {
        Self {
            label: label.into(),
            source: source.into(),
            visible: true,
            offset: [0, 0],
            reduction: 1,
            mapped: None,
            preview: PreviewMode::None,
            quick_mask: QuickMaskLook::default(),
            unit: UnitKind::Pixels,
            backdrop: None,
        }
    }

    /// Shows the overlay over `canvas`, the rect of the canvas it is shown in.
    pub fn show_at(self, ui: &mut Ui, canvas: Rect) -> SelectionOverlayOutput {
        let Self { label, source, visible, offset, reduction, mapped, preview, quick_mask, unit, backdrop } = self;
        let k = reduction.max(1);
        let env = Env::of(ui);
        let words = env.words::<SelectionWords>();
        let bounds = match source {
            OutlineSource::Mask(mask) => content_bounds(mask, k),
            OutlineSource::Segments { bounds, .. } => (!bounds.is_empty()).then_some(bounds),
        };
        if let OutlineSource::Mask(mask) = source
            && preview != PreviewMode::None
            && mask.size().iter().all(|&side| side > 0)
        {
            let mut source = SelectionPreviewSource { mask, mode: preview, look: quick_mask, reduction: k, backdrop: None };
            // A reduced mask's size is rounded up, so its document can end before the preview does.
            source.backdrop = backdrop.filter(|backdrop| {
                let size = backdrop.size();
                [size.width.div_ceil(k), size.height.div_ceil(k)] == mask.size()
            });
            RasterDisplay::new(words.preview.clone(), &source).show_at(ui, canvas);
        }
        let has_outline = match source {
            OutlineSource::Mask(_) => bounds.is_some(),
            OutlineSource::Segments { segments, .. } => !segments.is_empty(),
        };
        let mut retraced = false;
        if visible && has_outline {
            let traced: Arc<Vec<Segment>> = match source {
                OutlineSource::Mask(mask) => {
                    let found = OutlineTrace::new(label.clone(), mask, offset, k, mapped.is_some()).show_at(ui, canvas);
                    retraced = found.retraced;
                    found.segments
                }
                OutlineSource::Segments { segments, .. } => Arc::new(segments.to_vec()),
            };
            let [dx, dy] = offset.map(f64::from);
            let place = |p: [i32; 2]| Point::new(f64::from(p[0]) + dx, f64::from(p[1]) + dy);
            // A bending map cuts each segment into pieces of at most 8 pt of the view.
            let piece = canvas_space(&env.view()).map_or(f64::INFINITY, |space| space.view.doc_len(8.0));
            let lines: Vec<(Point, Point)> = match &mapped {
                None => traced.iter().map(|&(a, b)| (place(a), place(b))).collect(),
                Some(map) => traced.iter().flat_map(|&(a, b)| map.lines(place(a), place(b), piece)).collect(),
            };
            let value = value_of(&env, &words, bounds, preview, unit);
            Marquee::segments(label, lines).look(MarqueeLook::Ants).value(value).show_at(ui, canvas);
        }
        SelectionOverlayOutput { bounds, retraced }
    }
}

/// The accessible value: the bounds in the unit (or "No selection"), plus the preview's name.
fn value_of(env: &Env, words: &SelectionWords, bounds: Option<MaskRect>, preview: PreviewMode, unit: UnitKind) -> String {
    let units = env.units();
    let base = match bounds {
        None => words.nothing.as_str().to_owned(),
        Some(b) => {
            let n = |v: i32| units.show(unit, f64::from(v));
            let (width, height) = (n(i32::try_from(b.width()).unwrap_or(i32::MAX)), n(i32::try_from(b.height()).unwrap_or(i32::MAX)));
            words.bounds.fill(&[("width", &width), ("height", &height), ("x", &n(b.x0)), ("y", &n(b.y0))])
        }
    };
    let mode = match preview {
        PreviewMode::None => return base,
        PreviewMode::Grayscale => &words.grayscale,
        PreviewMode::BlackMatte => &words.black_matte,
        PreviewMode::WhiteMatte => &words.white_matte,
        PreviewMode::QuickMask => &words.quick_mask,
    };
    words.with_mode.fill(&[("value", &base), ("mode", mode.as_str())])
}

/// The selection's content bounds in full-size document pixels (the whole canvas when the mask is selected outside its
/// content); `None` when nothing is selected.
fn content_bounds(mask: &dyn MaskSource, k: u32) -> Option<MaskRect> {
    let b = if mask.outside() > 0.0 { MaskRect::of_size(mask.size()) } else { mask.content_bounds() };
    let up = |v: i32| v.saturating_mul(i32::try_from(k).unwrap_or(i32::MAX));
    (!b.is_empty()).then(|| MaskRect::new(up(b.x0), up(b.y0), up(b.x1), up(b.y1)))
}

/// The preview of a mask as a document-sized picture: one texel per `PreviewMode::pixel` of the coverage under its
/// top-left document pixel, blended in linear light over the `backdrop` when there is one ([`tinted_over`]). The
/// revision changes with the mask, the mode, the look, the reduction and the backdrop.
struct SelectionPreviewSource<'a> {
    mask: &'a dyn MaskSource,
    mode: PreviewMode,
    look: QuickMaskLook,
    reduction: u32,
    backdrop: Option<&'a dyn RasterSource>,
}

impl RasterSource for SelectionPreviewSource<'_> {
    fn size(&self) -> PixelSize {
        let [width, height] = self.mask.size();
        PixelSize::new(width.saturating_mul(self.reduction), height.saturating_mul(self.reduction))
    }

    fn revision(&self) -> Revision {
        let look = &self.look;
        let tint = (look.color.r.to_bits(), look.color.g.to_bits(), look.color.b.to_bits(), look.opacity.to_bits(), look.indicates as u8);
        let backdrop = self.backdrop.map(|backdrop| backdrop.revision());
        Revision::of(&(self.mask.revision(), self.mode, self.reduction, self.mask.size(), tint, backdrop))
    }

    fn damage(&self, _: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        let [width, height] = out.size;
        // The backdrop on the same grid of texels as the preview.
        let under = self.backdrop.map(|backdrop| backdrop_texels(backdrop, region, factor, out.size));
        let (k, factor) = (i64::from(self.reduction), i64::from(factor));
        let mut row = vec![0.0_f32; width];
        for ty in 0..height {
            let y = i32::try_from((i64::from(region.y0) + ty as i64 * factor) / k).unwrap_or(i32::MAX);
            let x0 = i64::from(region.x0);
            if k == 1 {
                self.mask.read_row(y, region.x0, u32::try_from(factor).unwrap_or(1), &mut row);
            } else {
                for (tx, value) in row.iter_mut().enumerate() {
                    *value = self.mask.at(i32::try_from((x0 + tx as i64 * factor) / k).unwrap_or(i32::MAX), y);
                }
            }
            for (tx, (pixel, &coverage)) in out.pixels[ty * width..(ty + 1) * width].iter_mut().zip(&row).enumerate() {
                let tint = self.mode.pixel(coverage, &self.look);
                let below = under.as_ref().and_then(|under| under.pixels.get(ty * width + tx)).filter(|below| below.a() > 0);
                *pixel = match below {
                    Some(&below) => tinted_over(tint, below),
                    None => {
                        let [r, g, b, a] = tint.0;
                        Color32::from_rgba_unmultiplied(r, g, b, a)
                    }
                };
            }
        }
    }
}

/// `backdrop` on the preview's grid of `size` texels over `region`, transparent where the region reaches past it. The
/// preview starts at the document's origin, so only its right and bottom can.
fn backdrop_texels(backdrop: &dyn RasterSource, region: PixelRect, factor: u32, size: [usize; 2]) -> ColorImage {
    let mut under = ColorImage::filled(size, Color32::TRANSPARENT);
    let end = PixelRect::of_size(backdrop.size());
    let inside = PixelRect::new(region.x0, region.y0, region.x1.min(end.x1), region.y1.min(end.y1));
    if inside == region {
        backdrop.read(region, factor, &mut under);
    } else if !inside.is_empty() {
        let texels = |pixels: u32| pixels.div_ceil(factor.max(1)) as usize;
        let part_size = [texels(inside.size().width), texels(inside.size().height)];
        let mut part = ColorImage::filled(part_size, Color32::TRANSPARENT);
        backdrop.read(inside, factor, &mut part);
        for (to, from) in under.pixels.chunks_exact_mut(size[0].max(1)).zip(part.pixels.chunks_exact(part_size[0].max(1))) {
            for (to, from) in to.iter_mut().zip(from) {
                *to = *from;
            }
        }
    }
    under
}

/// The texel of the preview's pixel `tint` over the backdrop's texel `below`, for the painter to draw over it. With
/// `b` the alpha of `below`, `C` its straight colour, `t` and `a` the tint and its alpha and `L` the linear-light
/// result over `C`, it is `b·L + (1 − b)·t·a − (1 − a)·b·C` premultiplied, with alpha `a`: drawn over `below`, the
/// opaque part shows `L` and the rest the painter's blend of the tint.
fn tinted_over(tint: Rgba, below: Color32) -> Color32 {
    let alpha = tint.0[3];
    if alpha == 0 {
        return Color32::TRANSPARENT;
    }
    let [r, g, b, _] = below.to_srgba_unmultiplied();
    let light = over_in_linear_light(tint, [r, g, b]).0;
    let (a, b) = (f32::from(alpha) / 255.0, f32::from(below.a()) / 255.0);
    let channel = |light: u8, tint: u8, below: u8| {
        let value = b * f32::from(light) + (1.0 - b) * f32::from(tint) * a - (1.0 - a) * f32::from(below);
        (value.clamp(0.0, 255.0) + 0.5) as u8
    };
    Color32::from_rgba_premultiplied(
        channel(light[0], tint.0[0], below.r()),
        channel(light[1], tint.0[1], below.g()),
        channel(light[2], tint.0[2], below.b()),
        alpha,
    )
}

/// The key a trace is cached under: the mask's revision, the step, the region, the reduction and the clamp to the
/// canvas (so a canvas resize traces again).
type TraceKey = (u64, u32, MaskRect, u32, Option<MaskRect>);

/// The last trace of one overlay.
#[derive(Clone, Default)]
struct TraceCache {
    key: Option<TraceKey>,
    segments: Arc<Vec<Segment>>,
}

/// The segments a trace found and whether it ran this pass.
#[derive(Clone, Default)]
struct Traced {
    segments: Arc<Vec<Segment>>,
    retraced: bool,
}

/// What the trace leaf reports.
pub(super) struct TraceOutput {
    response: Response,
    segments: Arc<Vec<Segment>>,
    retraced: bool,
}

impl Outcome for TraceOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The style of the trace leaf: it paints nothing.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[style(closed = "it paints nothing and is shown at the canvas's rect")]
pub(super) struct OutlineTraceStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// A canvas control that traces a mask's outline for the visible region of the canvas it is shown in and keeps the
/// trace until the mask, the step, the region or the reduction changes.
#[derive(craft_ui::contract::Component, Props)]
#[component(canvas_control)]
pub(super) struct OutlineTrace<'a> {
    #[common]
    common: craft_ui::contract::Common,
    mask: &'a dyn MaskSource,
    offset: [i32; 2],
    reduction: u32,
    whole: bool,
    found: Traced,
}

impl<'a> OutlineTrace<'a> {
    /// A trace of `mask` named `label`, drawn `offset` from where it lies, reduced by `reduction`; `whole` traces the
    /// mask outside the visible region too.
    pub(super) fn new(label: impl Into<Label>, mask: &'a dyn MaskSource, offset: [i32; 2], reduction: u32, whole: bool) -> Self {
        OutlineTrace { common: craft_ui::contract::Common::new(), mask, offset, reduction, whole, found: Traced::default() }.label(label)
    }
}

impl Component for OutlineTrace<'_> {
    const ROLE: Role = Role::GRAPHICS_OBJECT;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = OutlineTraceStyle;
    type Output = TraceOutput;

    fn style(_: &StyleCx<'_>, _: OutlineTraceStyleKey) -> OutlineTraceStyle {
        OutlineTraceStyle { metrics: Metrics::new() }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let (mask, k) = (self.mask, self.reduction);
        let device_zoom = space.zoom_device();
        let mut step = trace_step(device_zoom, k);
        let region = if self.whole {
            let far = 1 << 30;
            MaskRect::new(-far, -far, far, far)
        } else {
            // The mask lies `offset` from where it is drawn, so the part of it in view is the visible area shifted back.
            let v = space.view.visible();
            let [dx, dy] = self.offset.map(f64::from);
            quantised_region([v.x0 - dx, v.y0 - dy, v.x1 - dx, v.y1 - dy], step, k)
        };
        let content = if mask.outside() > 0.0 { MaskRect::of_size(mask.size()) } else { mask.content_bounds() };
        let bounds = content.intersect(&region);
        if self.whole {
            step = bounded_step(bounds, step);
        }
        // A reduced mask's size scaled up can pass the canvas (3301 px at k = 3: 1101 × 3 = 3303), so its scaled segments
        // are clamped to the document the canvas reports, in the mask's own coordinates (before the offset). Without a
        // document size, no clamp.
        let limit = space.document_bounds().filter(|_| k > 1).map(|document| {
            let [dx, dy] = self.offset.map(f64::from);
            let round = |v: f64, up: bool| (if up { v.ceil() } else { v.floor() }).clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
            MaskRect::new(
                round(document.x0 - dx, false),
                round(document.y0 - dy, false),
                round(document.x1 - dx, true),
                round(document.y1 - dy, true),
            )
        });
        let key = (mask.revision(), step, region, k, limit);
        let cache = cx.memory::<TraceCache>();
        if cache.key == Some(key) {
            self.found = Traced { segments: cache.segments.clone(), retraced: false };
            return;
        }
        let mut segments = outline(mask, bounds, step);
        if k > 1 {
            let scale = i32::try_from(k).unwrap_or(i32::MAX);
            let up = |p: [i32; 2]| {
                let at = [p[0].saturating_mul(scale), p[1].saturating_mul(scale)];
                limit.map_or(at, |l| [at[0].clamp(l.x0, l.x1.max(l.x0)), at[1].clamp(l.y0, l.y1.max(l.y0))])
            };
            segments.iter_mut().for_each(|(a, b)| (*a, *b) = (up(*a), up(*b)));
        }
        let segments = Arc::new(segments);
        *cache = TraceCache { key: Some(key), segments: segments.clone() };
        self.found = Traced { segments, retraced: true };
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.role(Role::None);
    }

    fn finish(self, cx: Cx<'_, Self>) -> TraceOutput {
        TraceOutput { response: cx.response.clone(), segments: self.found.segments, retraced: self.found.retraced }
    }
}
