//! `RasterDisplay`: the document display of a canvas. It draws the document through the canvas's
//! [`CanvasSpace`](super::CanvasSpace) over a checkerboard, with the edge rule around it. The picture is either the
//! document's composite as RGBA for a region ([`RasterSource`]), which the display keeps in `TextureStore` textures and
//! re-reads only where the source reports damage, or the app's own paint ([`AppPaint`]), such as a GPU paint callback
//! over the app's compositor.
//!
//! A document larger than the device's texture limit (`texture_side`) is uploaded reduced; zoomed in, the part in
//! view is added at the screen's resolution as a detail texture ([`DetailPlan`]), so a large document shows its own
//! pixels at 100 percent and the cost follows the window, not the document. A full-resolution texture is drawn sharp
//! (nearest) at whole-number zooms and from 200 percent up, and filtered between them, as a GPU canvas samples
//! (`sharp`); a mapped display's is always sharp, and a reduced texture is always filtered. An
//! [`unfiltered`](RasterDisplay::unfiltered) display samples every texture of a source picture nearest, magnified and
//! shrunk, at any zoom; a painted or provided picture's texture keeps the sampling its app gave it.
//!
//! Past the document's edge the display shows nothing, the source's pixels out to a larger region (a crop preview of
//! layers past the canvas), or copies of the document around it (a pattern preview); see [`Extent`].
//!
//! The display takes no pointer and no keys and declares no parts: a press on it reaches the canvas's tool.

mod detail;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use detail::{DetailPlan, snap_to_texels};

use super::{AppPaint, PixelRect, RasterSource, canvas_space};
use crate::contract::{Access, Common, Component, Cx, NoValue, Outcome, PaintUi, Props as _, Role};
use crate::primitives::textures::UNTINTED;
use crate::primitives::{
    CachedTexture, Checker, CheckerArea, Draw, PaintSlot, Revision, RuleKind, TextureState, TextureStore, TextureStoreOptions, texture_factor,
    texture_side,
};
use crate::runtime::env::Label;
use crate::runtime::memory::Remember as _;
use crate::style::{ComponentStyle, RuleLook, RuleWidth, StyleCx};
use craft_behavior::geometry::quad::Homography;
use craft_behavior::kurbo::{Point as Point64, Rect as Rect64};
use craft_behavior::{CanvasView, Metrics, PixelSize};
use detail::{outside, shares_texels, texel_extent, texel_origin};
use egui::epaint::{Mesh, Vertex};
use egui::{Color32, ColorImage, Context, Id, Pos2, Response, Shape, TextureFilter, TextureOptions, TextureWrapMode, Vec2, pos2};
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::Arc;

/// The style of a raster display: it has no look of its own.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[style(closed = "the picture fills the place the view gives the document")]
#[non_exhaustive]
pub struct RasterStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    metrics: Metrics,
}

/// How far a display's picture reaches past the document's edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Extent {
    /// The document alone.
    #[default]
    Document,
    /// The document and the pixels around it out to this region (Crop's preview of layers past the canvas). A source
    /// picture reads the region from the source; a painted picture is expected to paint it. The checkerboard covers
    /// the region; the edge stays at the document's edge.
    Region(PixelRect),
    /// Copies of the document a whole document size apart, filling the canvas around it (Pattern Preview), at most
    /// 31 along each axis, centred on the view, or the whole view with [`uncapped`](RasterDisplay::uncapped) where the
    /// document can wrap (see there). A [mapped](RasterDisplay::mapped) picture repeats its area instead, a whole area
    /// apart. A source picture draws its textures again for each copy; a painted picture is
    /// called once per copy with the view shifted by the copy's offset. The checkerboard covers the copies; the edge
    /// stays at the document's edge.
    Tiled,
}

/// `outer` without `inner`: the bands above, below, left and right of it, empty ones left out.
fn ring(outer: PixelRect, inner: PixelRect) -> impl Iterator<Item = PixelRect> {
    let i = inner.intersect(&outer);
    let bands = if i.is_empty() {
        [outer, PixelRect::default(), PixelRect::default(), PixelRect::default()]
    } else {
        [
            PixelRect::new(outer.x0, outer.y0, outer.x1, i.y0),
            PixelRect::new(outer.x0, i.y1, outer.x1, outer.y1),
            PixelRect::new(outer.x0, i.y0, i.x0, i.y1),
            PixelRect::new(i.x1, i.y0, outer.x1, i.y1),
        ]
    };
    bands.into_iter().filter(|band| !band.is_empty())
}

/// Most copies a tiled display draws along each axis, the document included. A tiny document zoomed far out would
/// otherwise need thousands of copies per pass; past this the pattern stops, and the run is centred on the view.
const MOST_COPIES: i32 = 31;

/// The copies a tiled display draws, as columns and rows of whole picture areas from the picture: copy `(i, j)` is
/// the picture moved by `i` widths and `j` heights of its area. The picture itself is drawn whether or not it is in
/// the run.
#[derive(Clone, Debug, PartialEq)]
struct Tiles {
    columns: RangeInclusive<i32>,
    rows: RangeInclusive<i32>,
    /// The picture's area, in document pixels: the document, or a mapped picture's area. Copies lie a whole area apart.
    cell: Rect64,
}

impl Tiles {
    /// The picture alone.
    fn single() -> Self {
        Tiles { columns: 0..=0, rows: 0..=0, cell: Rect64::ZERO }
    }

    /// The copies of the picture covering `cell` that cover `visible`, the document area a view shows.
    fn covering(visible: Rect64, cell: Rect64) -> Self {
        let columns = tile_run(visible.x0 - cell.x0, visible.x1 - cell.x0, cell.width());
        let rows = tile_run(visible.y0 - cell.y0, visible.y1 - cell.y0, cell.height());
        match (columns, rows) {
            (Some(columns), Some(rows)) => Tiles { columns, rows, cell },
            _ => Self::single(),
        }
    }

    /// Whether only the picture itself is drawn.
    fn is_single(&self) -> bool {
        self.columns == (0..=0) && self.rows == (0..=0)
    }

    /// The offset in document pixels of each copy to draw, the picture's own first.
    fn offsets(&self) -> impl Iterator<Item = Vec2> + '_ {
        let (width, height) = (self.cell.width() as f32, self.cell.height() as f32);
        let copies = self.rows.clone().flat_map(move |j| self.columns.clone().map(move |i| (i, j))).filter(|&copy| copy != (0, 0));
        std::iter::once((0, 0)).chain(copies).map(move |(i, j)| Vec2::new(i as f32 * width, j as f32 * height))
    }

    /// The area the run of copies covers, in document pixels. A capped run may leave out the picture.
    fn run(&self) -> Rect64 {
        let (width, height) = (self.cell.width(), self.cell.height());
        Rect64::new(
            self.cell.x0 + f64::from(*self.columns.start()) * width,
            self.cell.y0 + f64::from(*self.rows.start()) * height,
            self.cell.x0 + f64::from(*self.columns.end() + 1) * width,
            self.cell.y0 + f64::from(*self.rows.end() + 1) * height,
        )
    }
}

/// The checkerboard's areas in document pixels: what the picture covers (`bounds`) and the run of copies (`run`), as one
/// rect when one holds the other and as two otherwise, so no checkerboard shows where nothing is drawn over it.
fn checker_areas(bounds: Rect64, run: Rect64) -> impl Iterator<Item = Rect64> {
    let hull = bounds.union(run);
    let areas = if hull == bounds || hull == run { [Some(hull), None] } else { [Some(run), Some(bounds)] };
    areas.into_iter().flatten()
}

/// The tiles `len` pixels long along one axis that overlap `lo..hi`, at most [`MOST_COPIES`] of them, centred on the
/// middle of `lo..hi` when more would fit; `None` for an empty or non-finite span.
fn tile_run(lo: f64, hi: f64, len: f64) -> Option<RangeInclusive<i32>> {
    if !(len > 0.0 && len.is_finite()) || !lo.is_finite() || !hi.is_finite() || hi <= lo {
        return None;
    }
    let n = len;
    // Far past any real view; keeps the ± MOST_COPIES arithmetic inside i32.
    let index = |v: f64| v.clamp(-1e9, 1e9) as i32;
    let (first, last) = (index((lo / n).floor()), index((hi / n).ceil()) - 1);
    if last.saturating_sub(first) < MOST_COPIES {
        return Some(first..=last);
    }
    let middle = index(((lo + hi) / 2.0 / n).floor());
    let half = MOST_COPIES / 2;
    Some(middle - half..=middle + half)
}

/// `view` looking `offset` document pixels back, so the document drawn through it lands `offset` along on screen.
fn shifted(mut view: CanvasView, offset: Vec2) -> CanvasView {
    view.center -= craft_behavior::kurbo::Vec2::new(f64::from(offset.x), f64::from(offset.y));
    view
}

/// Which picture of a display a texture holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Level {
    /// What the picture covers (the document, or the region of [`Extent::Region`]) at one texel per `texture_factor`
    /// pixels. A new region is a new key, so a texture never shows one region at another's place.
    Base(PixelRect),
    /// The part in view at the screen's resolution. A new plan is a new key, so a texture is never partly of
    /// two plans.
    Detail(DetailPlan),
}

impl Level {
    /// The document pixels the texture holds.
    fn region(&self) -> PixelRect {
        match self {
            Level::Base(region) => *region,
            Level::Detail(plan) => plan.region,
        }
    }
}

/// How a display's textures are sampled. Each sampling has stores of its own, as a store's sampling is fixed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Sampling {
    /// Magnified and shrunk linearly.
    Filtered,
    /// Magnified nearest, shrunk linearly ([`sharp`]).
    Sharp,
    /// Magnified and shrunk nearest ([`RasterDisplay::unfiltered`]).
    Unfiltered,
}

impl Sampling {
    /// Every sampling.
    const ALL: [Sampling; 3] = [Sampling::Sharp, Sampling::Filtered, Sampling::Unfiltered];

    /// The sampling of a texture that [`sharp`] says is `sharp`, in a display that is `unfiltered` or not.
    fn of(sharp: bool, unfiltered: bool) -> Self {
        match (unfiltered, sharp) {
            (true, _) => Sampling::Unfiltered,
            (false, true) => Sampling::Sharp,
            (false, false) => Sampling::Filtered,
        }
    }
}

/// What a display shows.
enum Picture<'a> {
    /// The source's pixels, kept in the display's textures.
    Source(&'a dyn RasterSource),
    /// The app paints the document of `size` pixels itself, through the view it is given.
    Painted { size: PixelSize, paint: AppPaint<'a, CanvasView> },
    /// The host's frame of a document of `size` pixels, asked each layout pass with the size in points the picture is
    /// laid out at, so the host decodes at the size shown; `frame` is this pass's answer.
    Provided { size: PixelSize, provider: Box<dyn FnMut(Vec2) -> Option<egui::TextureId> + 'a>, frame: Option<egui::TextureId> },
}

impl Picture<'_> {
    fn size(&self) -> PixelSize {
        match self {
            Picture::Source(source) => source.size(),
            Picture::Painted { size, .. } | Picture::Provided { size, .. } => *size,
        }
    }
}

/// The textures of a source picture: the whole document at one texel per `factor` pixels, and the part in view at the
/// screen's resolution while zoomed in.
struct Textures {
    base: (CachedTexture, u32),
    details: Vec<(CachedTexture, DetailPlan)>,
}

/// What `update` leaves for `paint` and `finish`: the view to draw through, what the picture covers and where its
/// copies go, and, for a source picture, its textures.
struct Shown {
    view: CanvasView,
    size: PixelSize,
    /// The document, or the region of [`Extent::Region`] around it.
    bounds: PixelRect,
    tiles: Tiles,
    /// The document area an uncapped tiled display covers with its wrapping base texture: the whole view.
    wrap: Option<Rect64>,
    textures: Option<Textures>,
}

/// The revision each texture of a display shows, which is what the source is asked about: what changed since then.
/// It lives as long as the display does, so a pass the display skipped loses no damage.
#[derive(Clone, Default)]
struct Held {
    revisions: HashMap<Level, Revision>,
    /// The texels of the detail textures shown, so a new detail region reads only what they do not hold
    /// ([`RasterDisplay::detail_image`]).
    details: Vec<KeptDetail>,
    /// Counts the display's updates: a detail gives its texels only to the regions of a later update.
    update: u64,
}

/// The texels of a detail texture at the revision they show.
#[derive(Clone)]
struct KeptDetail {
    plan: DetailPlan,
    revision: Revision,
    image: Arc<ColorImage>,
    /// The update that put it.
    update: u64,
}

/// What a display did in a pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct RasterDisplayOutput {
    /// The display's response.
    pub response: Response,
    /// The pixels read from the source this pass (damage, a new detail region, the first pass).
    pub read: Option<PixelRect>,
    /// The first detail plan in use this pass, if any (a wrapping view can hold several).
    pub detail: Option<DetailPlan>,
}

impl Outcome for RasterDisplayOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The document display of one canvas: the document drawn through the view of the [`Canvas`](super::Canvas) it is
/// shown in, at the canvas rect. Outside a canvas, or in one without a view, it draws nothing.
///
/// - **Picture.** [`new`](Self::new) draws a [`RasterSource`]'s pixels from textures the display keeps;
///   [`painted`](Self::painted) calls the app's paint once per pass, in the display's place between the checkerboard
///   and the edge, with the view on screen. Both pictures get the same checkerboard and edge; the shadow is the
///   [`Pasteboard`](super::Pasteboard)'s and the pixel grid the `PixelGrid` control's, shown around and over either.
/// - **Reading.** The display asks the source for pixels only when it has none for the source's `revision`. A
///   changed revision re-reads what [`RasterSource::damage`] reports since the revision the display shows (snapped
///   outward to whole texels), or everything where the source cannot tell.
/// - **Transparency.** [`checkerboard`](Self::checkerboard) draws a transparency grid under the document, holding
///   still while the document scrolls; the app's [`Checker`] sets its cells, and an empty one is the theme's.
///   Without it the document draws straight on the canvas (an opaque document, a video frame).
/// - **Extent.** [`extent`](Self::extent) lets the picture reach past the document's edge: out to a larger region,
///   or as copies around it ([`Extent`]).
/// - **Area.** The picture covers the document, 0..size, unless [`mapped`](Self::mapped) places it elsewhere in
///   document space (a size-changing preview centred off the document's origin, a plane in perspective): the
///   checkerboard and the edge then lie on the mapped area, for a source and a painted picture alike.
/// - **Edge.** [`outlined`](Self::outlined) draws the divider rule just outside the picture's area, so an image
///   reads apart from the surface around it; [`outline_color`](Self::outline_color) gives it a colour of the app's.
/// - **Turned views.** A rotated or mirrored view draws each texture as one quad on the view's mapped corners.
/// - **Sampling.** A full-resolution texture is sharp at whole-number device zooms and from 2× up, and filtered
///   between 1× and 2× off a whole number, the GPU canvas's rule, so a mirrored view an app draws here looks as its
///   unmirrored view on the GPU canvas does (`sharp`). A mapped display's full-resolution texture stays sharp at
///   any zoom. A texture whose sampling changes with the zoom is read again once, into the store of the new sampling.
///   [`unfiltered`](Self::unfiltered) samples every texture of a source picture nearest instead, at any zoom.
/// - **Memory.** The textures live in `TextureStore`s per display id and sampling and go with the store's budget; a
///   detail texture of a plan no longer in use is dropped in the pass the plan changes.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct RasterDisplay<'a> {
    #[common]
    common: Common,
    picture: Picture<'a>,
    /// The transparency grid under the document; none draws the document straight on the canvas.
    #[prop]
    checkerboard: Option<Checker>,
    /// The divider rule just outside the document's edge.
    #[prop(flag)]
    outlined: bool,
    /// The colour of the [`outlined`](Self::outlined) edge in every theme: the divider rule's when none.
    #[prop]
    outline_color: Option<Color32>,
    /// How far the picture reaches past the document's edge.
    #[prop]
    extent: Extent,
    /// What the region of [`Extent::Region`] shows past the document, under the picture: the checkerboard when none,
    /// else this colour (Crop's preview of the area a crop adds to a Background, which takes the background colour).
    #[prop]
    region_fill: Option<Color32>,
    /// The display paints in the canvas's picture slot, under every canvas control of the body, when the canvas
    /// space carries a slot; otherwise it paints in place. A display under the controls fills its canvas, so the
    /// canvas content rect, the slot's clip, is its clip. It declares no faded look of its own (`DisabledLook::States`):
    /// the canvas's own veil covers the slot.
    #[prop(flag, name = "picture")]
    under_controls: bool,
    read: PixelRect,
    shown: Option<Shown>,
    mapping: Option<Mapping>,
    /// With `uncapped` and [`Extent::Tiled`] the display tiles the whole view by texture wrap, with no limit on copies:
    /// the document's texture is drawn once over the whole view, repeating, so the cost does not grow with the copies.
    /// The texture repeats at its texel extent, so this needs a read factor of at least the one the texture side asks
    /// that divides both document sides; a document with none (one pixel wide and taller than the side, say) keeps the
    /// cap. By default the copies per axis stay capped at 31. A painted or [mapped](Self::mapped) picture keeps the cap: each
    /// of its copies is a paint or a mesh of its own.
    #[prop]
    uncapped: bool,
    /// With `unfiltered` a source picture's textures are sampled nearest when magnified and when shrunk, at any zoom:
    /// zoomed out, each screen pixel shows one pixel of a full-resolution texture instead of an average of the pixels
    /// under it, so a picture of only black and white pixels (a threshold preview) stays black and white
    /// (storytold/photocraft#9831). A reduced texture, of a document past the texture side, is sampled nearest too and
    /// shows the texels the source reads at its factor; a source that wants no averages there picks a pixel per texel.
    /// Zoomed out, nearest sampling can skip a thin line or a single pixel, which filtering would show faintly. Off by
    /// default: textures are filtered as the display's **Sampling** rule says. A painted or provided picture samples as
    /// its app does.
    #[prop]
    unfiltered: bool,
}

/// Where a mapped display's picture lies in document space; a source picture is drawn through the homography on a
/// mesh of cells instead of as a flat quad.
#[derive(Clone, Copy, Debug)]
struct Mapping {
    frame: Homography,
    cells: u32,
    /// Where the image lies in the frame's unit square.
    placed: Rect64,
}

impl Mapping {
    /// The picture's area on screen through `view`, clockwise from the top left: the frame's image of `placed`
    /// clipped to the unit square, where the checkerboard and the edge go. `None` when nothing of `placed` lies in
    /// the unit square.
    fn corners(&self, view: &CanvasView) -> Option<[Pos2; 4]> {
        Some(self.doc_corners()?.map(|corner| view.to_screen(corner)))
    }

    /// The picture's area in document space, clockwise from the top left; `None` as for [`corners`](Self::corners).
    fn doc_corners(&self) -> Option<[Point64; 4]> {
        let area = self.placed.intersect(Rect64::new(0.0, 0.0, 1.0, 1.0));
        if area.width() <= 0.0 || area.height() <= 0.0 {
            return None;
        }
        let corners = [(area.x0, area.y0), (area.x1, area.y0), (area.x1, area.y1), (area.x0, area.y1)];
        Some(corners.map(|(x, y)| self.frame.apply(Point64::new(x, y))))
    }

    /// The bounds of the picture's area in document space: the cell its Pattern Preview copies repeat.
    fn area(&self) -> Option<Rect64> {
        let corners = self.doc_corners()?;
        let area = corners[1..].iter().fold(Rect64::from_points(corners[0], corners[0]), |area, corner| area.union_pt(*corner));
        (area.width() > 0.0 && area.height() > 0.0 && area.area().is_finite()).then_some(area)
    }
}

impl<'a> RasterDisplay<'a> {
    /// A display named `label` of the document `source` gives. An empty label makes a display that only paints, with
    /// no AccessKit node: a further image over a named one.
    pub fn new(label: impl Into<Label>, source: &'a dyn RasterSource) -> Self {
        Self::of(label, Picture::Source(source))
    }

    /// A display named `label` of a document of `size` pixels that the app paints itself with `paint`, given the view
    /// on screen (its `rect` is the canvas rect). The app draws the document's pixels only: the display draws the
    /// checkerboard under them and the edge around them, as for a source. A picture that covers another area than
    /// 0..size says where with [`mapped`](Self::mapped). Its accessibility node bounds the picture clipped to the canvas.
    pub fn painted(label: impl Into<Label>, size: PixelSize, paint: AppPaint<'a, CanvasView>) -> Self {
        Self::of(label, Picture::Painted { size, paint })
    }

    /// A display named `label` of a document of `size` pixels whose frame `provider` gives each layout pass, asked
    /// with the size in points the picture is laid out at on screen (through the view and any
    /// [`mapped`](Self::mapped) frame), so a monitor decodes at the size shown; `None` shows no picture. The display
    /// draws the checkerboard and the edge as for a source.
    pub fn provided(label: impl Into<Label>, size: PixelSize, provider: impl FnMut(Vec2) -> Option<egui::TextureId> + 'a) -> Self {
        Self::of(label, Picture::Provided { size, provider: Box::new(provider), frame: None })
    }

    fn of(label: impl Into<Label>, picture: Picture<'a>) -> Self {
        RasterDisplay {
            common: Common::new(),
            picture,
            checkerboard: None,
            outlined: false,
            outline_color: None,
            extent: Extent::Document,
            region_fill: None,
            under_controls: false,
            read: PixelRect::default(),
            shown: None,
            mapping: None,
            uncapped: false,
            unfiltered: false,
        }
        .label(label)
    }

    /// Places the picture at `frame` (the unit square onto document space): the image fills the unit square unless
    /// [`placed`](Self::placed) says otherwise, and the checkerboard and the edge lie on that area, clipped to the
    /// unit square. A source picture is drawn through the frame on a `cells` by `cells` mesh, so a perspective
    /// frame shows it foreshortened; a cell whose centre lies outside the unit square is left out. A painted
    /// picture is painted through the view as the app paints it, and `cells` does not apply. A mapped display draws
    /// its whole-document texture alone: the detail texture of a flat display has no place on a mesh, and neither has
    /// the region of [`Extent::Region`]. [`Extent::Tiled`] repeats the area.
    #[must_use]
    pub fn mapped(mut self, frame: Homography, cells: u32) -> Self {
        let placed = self.mapping.map_or(Rect64::new(0.0, 0.0, 1.0, 1.0), |mapping| mapping.placed);
        self.mapping = Some(Mapping { frame, cells: cells.max(1), placed });
        self
    }

    /// Where the image lies in the mapped frame's unit square (default: all of it). A mapped display only.
    #[must_use]
    pub fn placed(mut self, placed: Rect64) -> Self {
        if let Some(mapping) = self.mapping.as_mut() {
            mapping.placed = placed;
        }
        self
    }

    /// The store that holds this display's textures of one `sampling` ([`Sampling`]). A `wrap` texture repeats past its
    /// edges, for an uncapped tiled display; the others clamp, so the document's edge never blends with its opposite
    /// edge.
    fn store(ctx: &Context, id: Id, sampling: Sampling, wrap: bool) -> TextureStore<Level> {
        let (magnification, minification) = match sampling {
            Sampling::Filtered => (TextureFilter::Linear, TextureFilter::Linear),
            Sampling::Sharp => (TextureFilter::Nearest, TextureFilter::Linear),
            Sampling::Unfiltered => (TextureFilter::Nearest, TextureFilter::Nearest),
        };
        let wrap_mode = if wrap { TextureWrapMode::Repeat } else { TextureOptions::LINEAR.wrap_mode };
        let filter = TextureOptions { magnification, minification, wrap_mode, ..TextureOptions::LINEAR };
        TextureStore::in_context(ctx, (id, sampling, wrap), TextureStoreOptions::pages().filter(filter))
    }

    /// Every sampling a display's textures can have: each [`Sampling`], wrapping or not.
    fn samplings() -> impl Iterator<Item = (Sampling, bool)> {
        [false, true].into_iter().flat_map(|wrap| Sampling::ALL.into_iter().map(move |sampling| (sampling, wrap)))
    }

    fn read_region(source: &dyn RasterSource, region: PixelRect, factor: u32) -> ColorImage {
        let mut image = ColorImage::filled(texel_extent(region, factor), Color32::TRANSPARENT);
        source.read(region, factor, &mut image);
        image
    }

    /// The texture of `level`, which holds the level's region of the document at one texel per `factor` pixels in the
    /// store of `sampling` (and `wrap`), brought up to the source's revision, and the pixels read to do it.
    /// - A texture with the revision is kept.
    /// - A texture of an older revision is updated with what the source reports damaged since then: that part is
    ///   read again alone, and damage elsewhere moves the texture to the revision without a read.
    /// - Anything else (no texture, another size, damage the source cannot tell) is read whole.
    ///
    /// `wrap` keeps it in the store whose textures repeat ([`store`](Self::store)).
    fn bring_up_to_date(
        source: &dyn RasterSource,
        ctx: &Context,
        id: Id,
        held: &mut Held,
        level: Level,
        (factor, sampling, wrap): (u32, Sampling, bool),
    ) -> (CachedTexture, PixelRect) {
        let region = level.region();
        // A key never lives in two samplings: another store's copy is from before the factor, the zoom, the wrap or
        // the display's filtering changed.
        for (other_sampling, other_wrap) in Self::samplings().filter(|&other| other != (sampling, wrap)) {
            Self::store(ctx, id, other_sampling, other_wrap).forget(ctx, &level);
        }
        let store = Self::store(ctx, id, sampling, wrap);
        let revision = source.revision();
        let origin = [region.x0, region.y0];
        let expected = texel_extent(region, factor);
        let state = store.state(ctx, &level, revision);
        let current = state.shown().filter(|texture| [texture.size.width as usize, texture.size.height as usize] == expected);
        if let Some(texture) = current {
            if matches!(state, TextureState::Ready(_)) {
                held.revisions.insert(level, revision);
                return (texture, PixelRect::default());
            }
            if let Some((since, damage)) = held.revisions.get(&level).and_then(|since| Some((*since, source.damage(*since)?))) {
                let dirty = snap_to_texels(damage.intersect(&region), origin, factor).intersect(&region);
                let at = texel_origin(dirty, origin, factor);
                let image = (!dirty.is_empty()).then(|| Self::read_region(source, dirty, factor));
                let updated = match &image {
                    // The pixels changed elsewhere: no texel of this texture is new, and the entry takes the revision.
                    None => store.put_region(ctx, &level, revision, [0, 0], ColorImage::new([0, 0], Vec::new())),
                    Some(image) => store.put_region(ctx, &level, revision, at, image.clone()),
                };
                if let Some(texture) = updated {
                    held.revisions.insert(level, revision);
                    if let Level::Detail(plan) = level
                        && let Some(kept) = held.details.iter_mut().find(|kept| kept.plan == plan && kept.revision == since)
                    {
                        if let Some(image) = &image {
                            let size = [image.width(), image.height()];
                            blit(Arc::make_mut(&mut kept.image), [at[0] as usize, at[1] as usize], image, [0, 0], size);
                        }
                        kept.revision = revision;
                    }
                    return (texture, dirty);
                }
            }
        }
        held.revisions.insert(level, revision);
        let (image, read) = match level {
            Level::Detail(plan) => Self::detail_image(source, held, plan, revision),
            Level::Base(_) => (Self::read_region(source, region, factor), region),
        };
        (store.put(ctx, level, revision, image), read)
    }

    /// The texels of detail `plan` at the source's `revision`, and the part of its region read for them. A detail kept
    /// from an earlier update, of the same revision and factor, that overlaps it on the same texel grid gives the texels
    /// the two share, and only the rest is read: a pan that moves the region by a step reads that step's strip, not the
    /// whole view again (photocraft#21699). The details of one update (a wrapping display's copies) read on their own.
    /// The texels are kept for the next region.
    fn detail_image(source: &dyn RasterSource, held: &mut Held, plan: DetailPlan, revision: Revision) -> (ColorImage, PixelRect) {
        let (region, factor) = (plan.region, plan.factor);
        let origin = [region.x0, region.y0];
        let shared = held
            .details
            .iter()
            .filter(|kept| kept.update < held.update && kept.revision == revision && kept.plan.factor == factor)
            .find_map(|kept| shares_texels(kept.plan.region, region, factor).map(|shared| (Arc::clone(&kept.image), kept.plan.region, shared)));
        let (image, read) = match shared {
            None => (Self::read_region(source, region, factor), region),
            Some((kept, from, shared)) => {
                let mut image = ColorImage::filled(texel_extent(region, factor), Color32::TRANSPARENT);
                let [x, y] = texel_origin(shared, origin, factor);
                let [kx, ky] = texel_origin(shared, [from.x0, from.y0], factor);
                blit(&mut image, [x as usize, y as usize], &kept, [kx as usize, ky as usize], texel_extent(shared, factor));
                let mut read = PixelRect::default();
                for strip in outside(region, shared) {
                    let part = Self::read_region(source, strip, factor);
                    let [x, y] = texel_origin(strip, origin, factor);
                    let size = [part.width(), part.height()];
                    blit(&mut image, [x as usize, y as usize], &part, [0, 0], size);
                    read = read.union(&strip);
                }
                (image, read)
            }
        };
        held.details.retain(|kept| kept.plan != plan);
        held.details.push(KeptDetail { plan, revision, image: Arc::new(image.clone()), update: held.update });
        (image, read)
    }

    /// Discard a display's source textures and retained detail pixels after its document closes, even when the
    /// display is hidden. Pass the context and the `response.id` from its last [`RasterDisplayOutput`].
    /// Call this outside the display's show pass, before its id is reused. Showing it again reads the source anew, and
    /// a `MemoView` that showed it runs again instead of replaying it.
    pub fn release_cached(ctx: &Context, id: Id) {
        Self::release(ctx, id);
        crate::runtime::memory::with_session(ctx, id, |held: &mut Held| *held = Held::default());
        crate::runtime::invalidate_owner(ctx, id);
    }

    /// Drops every texture of this display.
    fn release(ctx: &Context, id: Id) {
        for (sampling, wrap) in Self::samplings() {
            Self::store(ctx, id, sampling, wrap).clear(ctx);
        }
    }

    /// Drops the textures of other regions than `bounds` and of other plans than `plan`.
    fn retain(ctx: &Context, id: Id, held: &mut Held, bounds: PixelRect, plans: &[DetailPlan]) {
        let kept = |level: &Level| match level {
            Level::Base(kept) => *kept == bounds,
            Level::Detail(kept) => plans.contains(kept),
        };
        for (sampling, wrap) in Self::samplings() {
            Self::store(ctx, id, sampling, wrap).retain(ctx, kept);
        }
        held.revisions.retain(|level, _| kept(level));
        held.details.retain(|detail| plans.contains(&detail.plan));
    }
}

/// Copies the `size` texels of `src` at `from` into `dst` at `at`, cut to both images.
fn blit(dst: &mut ColorImage, at: [usize; 2], src: &ColorImage, from: [usize; 2], size: [usize; 2]) {
    let width = size[0].min(src.width().saturating_sub(from[0])).min(dst.width().saturating_sub(at[0]));
    let height = size[1].min(src.height().saturating_sub(from[1])).min(dst.height().saturating_sub(at[1]));
    let (dst_width, src_width) = (dst.width(), src.width());
    for row in 0..height {
        let d = (at[1] + row) * dst_width + at[0];
        let s = (from[1] + row) * src_width + from[0];
        dst.pixels[d..d + width].copy_from_slice(&src.pixels[s..s + width]);
    }
}

impl Component for RasterDisplay<'_> {
    const ROLE: Role = Role::IMAGE;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const OVERLAYS: bool = false;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = RasterStyle;
    type Output = RasterDisplayOutput;

    fn style(_: &StyleCx<'_>, _: RasterDisplayStyleKey) -> RasterStyle {
        RasterStyle::default()
    }

    /// A display without a label only paints: it has no node, so a further image over the document adds none.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if cx.resolved.label.is_empty() {
            access.role(Role::None);
        }
        if let Some(space) = canvas_space(&cx.env) {
            let size = self.picture.size();
            let corners = match self.mapping {
                Some(mapping) => mapping.corners(&space.view),
                None => Some(space.view.quad(Rect64::new(0.0, 0.0, f64::from(size.width), f64::from(size.height)))),
            };
            if let Some(corners) = corners {
                let bounds = corners.into_iter().fold(egui::Rect::NOTHING, |mut rect, point| {
                    rect.extend_with(point);
                    rect
                });
                access.bounds(bounds.intersect(space.view.rect));
            }
        }
    }

    /// Reads what changed from a source and uploads it.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.read = PixelRect::default();
        self.shown = None;
        let Some(space) = canvas_space(&cx.env) else { return };
        let (ctx, id) = (cx.ctx.clone(), cx.id);
        let size = self.picture.size();
        if let Picture::Provided { provider, frame, .. } = &mut self.picture {
            // The picture's laid-out size: the lengths of its top and left edges on screen.
            let corners = match self.mapping {
                Some(mapping) => mapping.corners(&space.view),
                None => Some(space.view.quad(Rect64::new(0.0, 0.0, f64::from(size.width), f64::from(size.height)))),
            };
            let laid_out = corners.map_or(Vec2::ZERO, |corners| Vec2::new(corners[0].distance(corners[1]), corners[0].distance(corners[3])));
            *frame = provider(laid_out);
        }
        let document = PixelRect::of_size(size);
        let whole = Rect64::new(0.0, 0.0, f64::from(size.width), f64::from(size.height));
        let (bounds, tiles) = match (self.mapping, self.extent) {
            (Some(mapping), Extent::Tiled) => {
                (document, mapping.area().map_or_else(Tiles::single, |area| Tiles::covering(space.view.visible(), area)))
            }
            (Some(_), _) | (None, Extent::Document) => (document, Tiles::single()),
            (None, Extent::Region(region)) => (region.union(&document), Tiles::single()),
            (None, Extent::Tiled) => (document, Tiles::covering(space.view.visible(), whole)),
        };
        let mut held = std::mem::take(cx.keep::<Held>());
        held.update = held.update.wrapping_add(1);
        let source = match &self.picture {
            Picture::Source(source) if !document.is_empty() => *source,
            // An empty document, or a picture the app paints: the display holds no textures.
            _ => {
                Self::release(&ctx, id);
                if !document.is_empty() {
                    self.shown = Some(Shown { view: space.view, size, bounds, tiles, wrap: None, textures: None });
                }
                return;
            }
        };
        let side = texture_side(&ctx);
        let mut factor = texture_factor(bounds.size(), side);
        let ppp = space.pixels_per_point;
        // An uncapped tiled source covers the whole view with one wrapping quad of its base texture. The texture repeats
        // at its texel extent, so it must read at a factor that divides the document; a document with none that fits
        // the side keeps the capped copies.
        let wrap = (self.uncapped && self.extent == Extent::Tiled && self.mapping.is_none() && bounds.size() == size)
            .then(|| wrap_factor(size.width, size.height, factor))
            .flatten()
            .map(|divisor| {
                factor = divisor;
                space.view.visible()
            });
        // A mapped mesh scales the document by its frame before the view does, so the view's zoom alone does not say
        // how a texel lands on screen: a mapped full-resolution texture keeps the sampling it had, sharp.
        let unfiltered = self.unfiltered;
        let base_sharp = if self.mapping.is_some() { factor == 1 } else { sharp(factor, &space.view, ppp) };
        let base_sampling = Sampling::of(base_sharp, unfiltered);
        let (base, base_read) = Self::bring_up_to_date(source, &ctx, id, &mut held, Level::Base(bounds), (factor, base_sampling, wrap.is_some()));
        // Gated on the factor the base reads at: a wrap divisor can make it much coarser than the side needs.
        let plans = if self.mapping.is_some() {
            Vec::new()
        } else if wrap.is_some() {
            DetailPlan::periodic(&space.view, bounds, factor, side, ppp)
        } else {
            DetailPlan::in_view_over(&space.view, bounds, factor, side, ppp).into_iter().collect()
        };
        let details = plans
            .iter()
            .map(|&plan| {
                // A full-period stripe may be sampled repeatedly at far zoom. Keep its
                // sampling store stable when the view crosses the repeat threshold.
                let repeats = wrap.is_some() && (plan.region.width() == bounds.width() || plan.region.height() == bounds.height());
                let detail_sampling = Sampling::of(sharp(plan.factor, &space.view, ppp), unfiltered);
                let (texture, read) =
                    Self::bring_up_to_date(source, &ctx, id, &mut held, Level::Detail(plan), (plan.factor, detail_sampling, repeats));
                self.read = self.read.union(&read);
                (texture, plan)
            })
            .collect();
        Self::retain(&ctx, id, &mut held, bounds, &plans);
        *cx.keep::<Held>() = held;
        self.read = self.read.union(&base_read);
        self.shown = Some(Shown { view: space.view, size, bounds, tiles, wrap, textures: Some(Textures { base: (base, factor), details }) });
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let space = canvas_space(&cx.env);
        let Some(shown) = &self.shown else {
            // With nothing to show it has no outline either, as a picture painted without one.
            if let Some(canvas) = space.and_then(|space| space.canvas()) {
                super::drawn_surround::keep_outline(&cx.response.ctx, canvas, None, false);
            }
            return;
        };
        let painter = ui.content_painter(cx);
        // A display that paints under the controls marks where its shapes start; they move into the canvas's picture
        // slot at the end, in show order with every other picture. Outside a canvas, or in a space with no slot, it
        // paints in place.
        let first = (self.under_controls && space.and_then(|space| space.picture_slot()).is_some()).then(|| PaintSlot::reserve(&painter.painter));
        // The picture's area on screen: the document, or the mapped area. A mapped area with nothing of the unit
        // square in it has no checkerboard and no edge.
        let corners = match &self.mapping {
            Some(mapping) => mapping.corners(&shown.view),
            None => Some(shown.view.quad(Rect64::new(0.0, 0.0, f64::from(shown.size.width), f64::from(shown.size.height)))),
        };
        if let Some(checker) = &self.checkerboard {
            let bounds = shown.bounds;
            let bounds = Rect64::new(f64::from(bounds.x0), f64::from(bounds.y0), f64::from(bounds.x1), f64::from(bounds.y1));
            // A mapped picture's copies are laid out from its area's bounds.
            let tiled = self.mapping.and_then(|mapping| mapping.area()).filter(|_| !shown.tiles.is_single());
            let areas = match (self.mapping, tiled) {
                (Some(_), None) => [corners, None],
                // The wrapping copies cover the whole view.
                _ if shown.wrap.is_some() => [shown.wrap.map(|area| shown.view.quad(area)), None],
                (_, area) => {
                    let mut areas = checker_areas(area.unwrap_or(bounds), shown.tiles.run()).map(|area| shown.view.quad(area));
                    [areas.next(), areas.next()]
                }
            };
            // A light cell sits at the picture's top-left corner on screen, wherever the view puts the picture.
            let origin = corners.map_or(shown.view.rect.min, |corners| corners[0]);
            for area in areas.into_iter().flatten() {
                painter.painter.add(checker.shape(painter.painter.ctx(), &ui.env.tokens, CheckerArea::Quad(area), origin));
            }
        }
        // The region's colour past the document, over the checkerboard and under the picture. Only a region reaches
        // past the document: a mapped or tiled picture's bounds are the document.
        if let Some(fill) = self.region_fill {
            for band in ring(shown.bounds, PixelRect::of_size(shown.size)) {
                let band = Rect64::new(f64::from(band.x0), f64::from(band.y0), f64::from(band.x1), f64::from(band.y1));
                painter.painter.add(Shape::convex_polygon(shown.view.quad(band).to_vec(), fill, egui::Stroke::NONE));
            }
        }
        match (&mut self.picture, &shown.textures, &self.mapping, shown.wrap) {
            (Picture::Source(_), Some(textures), Some(mapping), _) => {
                let (texture, factor) = textures.base;
                for offset in shown.tiles.offsets() {
                    painter.painter.extend(mapped_mesh(&shifted(shown.view, offset), texture, factor, shown.size, mapping));
                }
            }
            (Picture::Provided { frame: Some(texture), .. }, _, Some(mapping), _) => {
                for offset in shown.tiles.offsets() {
                    painter.painter.extend(mapped_mesh_uv(&shifted(shown.view, offset), *texture, 1.0, 1.0, mapping));
                }
            }
            (Picture::Source(_), Some(textures), None, Some(area)) => {
                // The base shows only where no detail does, and each detail only where no later, finer one does, so a
                // translucent pixel is blended once.
                let (texture, _) = textures.base;
                let details: Vec<(CachedTexture, Vec<Footprint>)> =
                    textures.details.iter().map(|&(texture, plan)| (texture, wrapped_detail_footprints(texture, plan, shown.size, area))).collect();
                // Every detail's footprints in paint order; the ones from `starts[at]` on are those of detail `at` and later.
                let cuts: Vec<Rect64> = details.iter().flat_map(|(_, feet)| feet.iter().map(|foot| foot.rect)).collect();
                let starts: Vec<usize> = details.iter().scan(0, |start, (_, feet)| Some(std::mem::replace(start, *start + feet.len()))).collect();
                let base = wrapped_footprint(shown.size, area);
                let grid = Grid::of(cuts.iter().copied().chain([base.rect]));
                painter.painter.extend(footprints_mesh(&shown.view, texture, &[base], &cuts, &grid));
                for (at, (texture, feet)) in details.iter().enumerate() {
                    let later = starts.get(at + 1).map_or(&[][..], |&start| &cuts[start..]);
                    painter.painter.extend(footprints_mesh(&shown.view, *texture, feet, later, &grid));
                }
            }
            (picture, textures, _, _) => {
                let single = textures.as_ref().filter(|textures| textures.details.is_empty()).map(|textures| {
                    let (texture, factor) = textures.base;
                    let base = textured_footprint(texture, factor, shown.bounds);
                    (texture, base.part(base.rect))
                });
                let parts = textures.as_ref().filter(|textures| !textures.details.is_empty()).map(|textures| {
                    let regions: Vec<Rect64> = textures.details.iter().map(|(_, plan)| document_rect(plan.region)).collect();
                    let grid = Grid::of(regions.iter().copied().chain([document_rect(shown.bounds)]));
                    let (texture, factor) = textures.base;
                    let base = textured_footprint(texture, factor, shown.bounds);
                    let mut parts = vec![(texture, footprint_parts(&[base], &regions, &grid).collect::<Vec<_>>())];
                    for (at, &(texture, plan)) in textures.details.iter().enumerate() {
                        let foot = textured_footprint(texture, plan.factor, plan.region);
                        parts.push((texture, footprint_parts(&[foot], &regions[at + 1..], &grid).collect()));
                    }
                    parts
                });
                for offset in shown.tiles.offsets() {
                    let view = shifted(shown.view, offset);
                    match (&mut *picture, textures) {
                        (Picture::Painted { paint, .. }, _) => paint.paint(&painter, view),
                        (Picture::Provided { frame, .. }, _) => {
                            if let Some(texture) = frame {
                                let corners = view.quad(Rect64::new(0.0, 0.0, f64::from(shown.size.width), f64::from(shown.size.height)));
                                let uv = [pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)];
                                let mut mesh = Mesh::with_texture(*texture);
                                mesh.vertices.extend(corners.iter().zip(uv).map(|(pos, uv)| Vertex { pos: *pos, uv, color: UNTINTED }));
                                mesh.indices.extend([0, 1, 2, 0, 2, 3]);
                                painter.painter.add(Shape::mesh(mesh));
                            }
                        }
                        (Picture::Source(_), Some(_)) => {
                            if let Some(parts) = &parts {
                                for (texture, parts) in parts {
                                    painter.painter.extend(parts_mesh(&view, *texture, parts.iter().copied()));
                                }
                            } else if let Some((texture, part)) = single {
                                painter.painter.extend(parts_mesh(&view, texture, [part]));
                            }
                        }
                        (Picture::Source(_), None) => {}
                    }
                }
            }
        }
        let mark = self.outlined.then(|| PaintSlot::reserve(&painter.painter));
        if self.outlined
            && let Some(corners) = corners
        {
            painter.with_draw(|draw| edge(draw, corners, self.outline_color));
        }
        if let Some(canvas) = space.and_then(|space| space.canvas()) {
            super::drawn_surround::keep_outline(painter.painter.ctx(), canvas, mark, first.is_some());
        }
        if let (Some(first), Some(space)) = (first, space) {
            let ctx = painter.painter.ctx().clone();
            let shapes = first.take_after(&ctx);
            space.paint_picture(&ctx, shapes);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> RasterDisplayOutput {
        let detail = self.shown.as_ref().and_then(|shown| shown.textures.as_ref()?.details.first().map(|(_, plan)| *plan));
        RasterDisplayOutput { response: cx.response.clone(), read: (!self.read.is_empty()).then_some(self.read), detail }
    }
}

/// How far from a whole number a device zoom may be and still count as one: the GPU canvas's tolerance.
const WHOLE_ZOOM: f64 = 1e-3;

/// Whether a texture of one texel per `factor` document pixels is drawn sharp (nearest) through `view` at
/// `pixels_per_point`, rather than filtered. A reduced texture holds averages and is always filtered. A full-resolution
/// one is sharp unless nearest sampling would draw some document rows or columns twice and others once, which steps
/// every diagonal edge (photocraft#13505): between 1× and 2× device pixels per document pixel, off a whole number,
/// along either axis. It stays sharp at whole numbers and from 2× up, where pixel art keeps its hard texel edges, and
/// below 1×, where it is only shrunk (linearly in either store). That is the GPU canvas's rule, so a view an app draws
/// here instead (a mirrored one) samples as its other views do.
fn sharp(factor: u32, view: &CanvasView, pixels_per_point: f32) -> bool {
    let ppp = f64::from(pixels_per_point);
    let steps = |zoom: f64| {
        let device = zoom * ppp;
        device > 1.0 && device < 2.0 && (device - device.round()).abs() >= WHOLE_ZOOM
    };
    factor == 1 && !steps(view.zoom) && !steps(view.zoom_x())
}

/// The divider rule just outside `corners`, a convex quad on screen: each side moved out by half the rule's width and
/// run on by half a width at each end, so the corners close. `color` takes the place of the rule's own.
fn edge(draw: &Draw<'_>, corners: [Pos2; 4], color: Option<Color32>) {
    if !corners.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
        return;
    }
    let width = draw.rule_width(RuleKind::Divider);
    let half = width / 2.0;
    let centre = (corners.iter().fold(Vec2::ZERO, |sum, p| sum + p.to_vec2()) / 4.0).to_pos2();
    for (at, &from) in corners.iter().enumerate() {
        let to = corners[(at + 1) % corners.len()];
        let along = (to - from).normalized();
        if along == Vec2::ZERO {
            continue;
        }
        let normal = along.rot90();
        let out = if normal.dot(from.lerp(to, 0.5) - centre) < 0.0 { -normal } else { normal };
        let (from, to) = (from + (out - along) * half, to + (out + along) * half);
        match color {
            Some(color) => draw.rule_with(&RuleLook { color, width: RuleWidth::Points(width) }, from, to),
            None => draw.rule(RuleKind::Divider, from, to),
        }
    }
}

/// Where a texture lies on the document: the document area `rect`, and the texture coordinates at its top-left and
/// bottom-right corners (`uv`, u along x and v along y), mapped linearly in between.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Footprint {
    rect: Rect64,
    uv: Rect64,
}

impl Footprint {
    /// The texture coordinates at the document point `(x, y)`, on this footprint's linear map.
    fn uv_at(&self, x: f64, y: f64) -> Pos2 {
        let along = |at: f64, lo: f64, hi: f64, from: f64, to: f64| if hi > lo { from + (at - lo) / (hi - lo) * (to - from) } else { from };
        let (rect, uv) = (self.rect, self.uv);
        pos2(along(x, rect.x0, rect.x1, uv.x0, uv.x1) as f32, along(y, rect.y0, rect.y1, uv.y0, uv.y1) as f32)
    }

    /// `rect`, a rect inside this footprint, with the texture coordinates of its corners.
    fn part(&self, rect: Rect64) -> Part {
        let uv = [self.uv_at(rect.x0, rect.y0), self.uv_at(rect.x1, rect.y0), self.uv_at(rect.x1, rect.y1), self.uv_at(rect.x0, rect.y1)];
        Part { rect, uv }
    }
}

/// One rect a texture is drawn on, in document coordinates, with the texture coordinates of its corners in the order
/// [`CanvasView::quad`] gives them.
#[derive(Clone, Copy)]
struct Part {
    rect: Rect64,
    uv: [Pos2; 4],
}

/// `region` in document coordinates.
fn document_rect(region: PixelRect) -> Rect64 {
    Rect64::new(f64::from(region.x0), f64::from(region.y0), f64::from(region.x1), f64::from(region.y1))
}

/// `texture`, which holds `region` of the document from its top left at one texel per `factor` pixels, on `region`.
fn textured_footprint(texture: CachedTexture, factor: u32, region: PixelRect) -> Footprint {
    let (texels_x, texels_y) = (f64::from(texture.size.width) * f64::from(factor), f64::from(texture.size.height) * f64::from(factor));
    let (u, v) = (f64::from(region.width()) / texels_x, f64::from(region.height()) / texels_y);
    Footprint { rect: document_rect(region), uv: Rect64::new(0.0, 0.0, u, v) }
}

/// The edges of every rect one frame of a display draws, across and down. Every picture is cut along all of them, so
/// wherever two pictures meet, both have a corner at each point where either has one: on screen the pictures share
/// their corners and leave no sliver drawn twice or not at all, however the view turns.
struct Grid {
    xs: Vec<f64>,
    ys: Vec<f64>,
}

impl Grid {
    fn of(rects: impl Iterator<Item = Rect64> + Clone) -> Grid {
        let lines = |ends: fn(Rect64) -> [f64; 2]| {
            let mut lines: Vec<f64> = rects.clone().flat_map(ends).filter(|line| line.is_finite()).collect();
            lines.sort_by(f64::total_cmp);
            lines.dedup();
            lines
        };
        Grid { xs: lines(|rect| [rect.x0, rect.x1]), ys: lines(|rect| [rect.y0, rect.y1]) }
    }
}

/// The parts of `rect` outside every rect of `cuts`: the cells that `rect`'s edges and the grid's lines inside it draw,
/// less the cells a cut covers.
fn uncovered(rect: Rect64, cuts: &[Rect64], grid: &Grid) -> Vec<Rect64> {
    let hits: Vec<Rect64> = cuts.iter().map(|cut| rect.intersect(*cut)).filter(|hit| hit.width() > 0.0 && hit.height() > 0.0).collect();
    if hits.contains(&rect) {
        return Vec::new();
    }
    let lines = |lo: f64, hi: f64, grid: &[f64], ends: fn(&Rect64) -> [f64; 2]| {
        let inside = grid.iter().copied().filter(|line| *line > lo && *line < hi);
        let mut lines: Vec<f64> = [lo, hi].into_iter().chain(inside).chain(hits.iter().flat_map(ends)).collect();
        lines.sort_by(f64::total_cmp);
        lines.dedup();
        lines
    };
    let xs = lines(rect.x0, rect.x1, &grid.xs, |hit| [hit.x0, hit.x1]);
    let ys = lines(rect.y0, rect.y1, &grid.ys, |hit| [hit.y0, hit.y1]);
    let columns = xs.len() - 1;
    let mut covered = vec![false; columns * (ys.len() - 1)];
    let span = |lines: &[f64], lo: f64, hi: f64| lines.partition_point(|line| *line < lo)..lines.partition_point(|line| *line < hi);
    for hit in &hits {
        for row in span(&ys, hit.y0, hit.y1) {
            for column in span(&xs, hit.x0, hit.x1) {
                covered[row * columns + column] = true;
            }
        }
    }
    let cells = ys.windows(2).enumerate().flat_map(|(row, y)| xs.windows(2).enumerate().map(move |(column, x)| (row * columns + column, x, y)));
    cells.filter(|(at, ..)| !covered[*at]).map(|(_, x, y)| Rect64::new(x[0], y[0], x[1], y[1])).collect()
}

/// `texture` drawn on `feet` except where `cuts` cover them, in cells of `grid`, as one mesh, or nothing when no part is
/// left. Each part keeps its footprint's texture coordinates, so a part shows the texels it showed in the whole
/// footprint.
fn footprints_mesh(view: &CanvasView, texture: CachedTexture, feet: &[Footprint], cuts: &[Rect64], grid: &Grid) -> Option<Shape> {
    parts_mesh(view, texture, footprint_parts(feet, cuts, grid))
}

/// The parts of `feet` that `cuts` leave, in cells of `grid`.
fn footprint_parts<'a>(feet: &'a [Footprint], cuts: &'a [Rect64], grid: &'a Grid) -> impl Iterator<Item = Part> + 'a {
    feet.iter().flat_map(move |foot| uncovered(foot.rect, cuts, grid).into_iter().map(move |rect| foot.part(rect)))
}

/// `texture` drawn on `parts` through `view`, as one mesh, or nothing when there are no parts.
fn parts_mesh(view: &CanvasView, texture: CachedTexture, parts: impl IntoIterator<Item = Part>) -> Option<Shape> {
    let mut mesh = Mesh::with_texture(texture.id);
    for part in parts {
        let corners = view.quad(part.rect);
        let first = u32::try_from(mesh.vertices.len()).unwrap_or(u32::MAX);
        mesh.vertices.extend(corners.iter().zip(part.uv).map(|(pos, uv)| Vertex { pos: *pos, uv, color: UNTINTED }));
        mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|at| first.saturating_add(at)));
    }
    (!mesh.indices.is_empty()).then(|| Shape::mesh(mesh))
}

/// The smallest factor of at least `at_least` that divides both `width` and `height`, when one does: a divisor of their
/// gcd, found in pairs `(d, gcd / d)` up to its square root, so a huge prime side costs a square root of checks.
fn wrap_factor(width: u32, height: u32, at_least: u32) -> Option<u32> {
    let (mut gcd, mut rest) = (width, height);
    while rest != 0 {
        (gcd, rest) = (rest, gcd % rest);
    }
    (1..=gcd)
        .take_while(|d| u64::from(*d) * u64::from(*d) <= u64::from(gcd))
        .filter(|d| gcd.is_multiple_of(*d))
        .flat_map(|d| [d, gcd / d])
        .filter(|d| *d >= at_least)
        .min()
}

/// The whole document of `size` pixels, in a store whose textures repeat, on the document area `area`: one repeat of
/// the texture per document size, so the copies lie a whole document apart. The texture is read at a factor that
/// divides the document, so its texel extent is the document.
fn wrapped_footprint(size: PixelSize, area: Rect64) -> Footprint {
    let (width, height) = (f64::from(size.width.max(1)), f64::from(size.height.max(1)));
    // Counted from the copy at the area's top left, so the coordinates stay small however far the view is panned.
    let (first_x, first_y) = ((area.x0 / width).floor(), (area.y0 / height).floor());
    let uv = Rect64::new(area.x0 / width - first_x, area.y0 / height - first_y, area.x1 / width - first_x, area.y1 / height - first_y);
    Footprint { rect: area, uv }
}

/// Once the view crosses more copies than the regular tile budget, a full-period detail stripe
/// can itself wrap in that direction. Normalized UVs keep every period at the document size.
fn repeat_detail_axis(span: f64, period: u32) -> bool {
    span / f64::from(period.max(1)) > f64::from(MOST_COPIES - 1)
}

/// Detail footprints for a periodic source region. Normal zooms map exact source texels to each
/// visible copy; far zooms repeat full-period stripes instead of allocating unbounded quads.
fn wrapped_detail_footprints(texture: CachedTexture, plan: DetailPlan, size: PixelSize, area: Rect64) -> Vec<Footprint> {
    let axis = |lo: f64, hi: f64, start: i32, end: i32, period: u32, texels: u32, clamp: bool| {
        let period64 = f64::from(period);
        if repeat_detail_axis(hi - lo, period) {
            debug_assert!(start == 0 && end == period as i32);
            let first = (lo / period64).floor();
            return vec![(lo, hi, lo / period64 - first, hi / period64 - first)];
        }
        if !lo.is_finite() || !hi.is_finite() || hi <= lo || period == 0 {
            return Vec::new();
        }
        let factor = f64::from(plan.factor);
        let texels = f64::from(texels);
        let uv = f64::from(end - start) / (texels * factor);
        let first = (lo / period64).floor();
        let count = ((hi / period64).ceil() - first).clamp(0.0, f64::from(MOST_COPIES)) as u32;
        let mut spans = Vec::new();
        for at in 0..count {
            let offset = (first + f64::from(at)) * period64;
            let (a, b) = (f64::from(start) + offset, f64::from(end) + offset);
            if a >= hi || b <= lo {
                continue;
            }
            if clamp {
                // The sampler repeats both axes. Hold the edge texel's centre over its outer half so
                // the cropped edge cannot sample the opposite edge, while the interior keeps its scale.
                let half_texel = 0.5 / texels;
                let first_center = (a + 0.5 * factor).min(b);
                let last_center = (a + (texels - 0.5) * factor).min(b);
                let last_uv = uv.clamp(half_texel, 1.0 - half_texel);
                spans.extend(
                    [(a, first_center, half_texel, half_texel), (first_center, last_center, half_texel, last_uv), (last_center, b, last_uv, last_uv)]
                        .into_iter()
                        .filter(|(start, end, ..)| start < end),
                );
            } else {
                spans.push((a, b, 0.0, uv));
            }
        }
        spans
    };
    let bounds = PixelRect::of_size(size);
    let (full_x, full_y) = (plan.region.width() == bounds.width(), plan.region.height() == bounds.height());
    let x = axis(area.x0, area.x1, plan.region.x0, plan.region.x1, size.width, texture.size.width, full_y && !full_x);
    let y = axis(area.y0, area.y1, plan.region.y0, plan.region.y1, size.height, texture.size.height, full_x && !full_y);
    let foot = |(x0, x1, u0, u1): (f64, f64, f64, f64), (y0, y1, v0, v1): (f64, f64, f64, f64)| Footprint {
        rect: Rect64::new(x0, y0, x1, y1),
        uv: Rect64::new(u0, v0, u1, v1),
    };
    x.into_iter().flat_map(|x| y.iter().map(move |&y| foot(x, y))).collect()
}

/// `texture`, which holds the whole document at one texel per `factor` pixels, as a mesh of `mapping.cells` squared
/// cells through the mapping's frame. A cell whose centre lies outside the frame's unit square is left out; with every
/// cell out (a placed picture dragged off its frame) there is no mesh, since the renderer refuses one without triangles.
fn mapped_mesh(view: &CanvasView, texture: CachedTexture, factor: u32, size: PixelSize, mapping: &Mapping) -> Option<Shape> {
    let (texels_x, texels_y) = (texture.size.width as f32 * factor as f32, texture.size.height as f32 * factor as f32);
    let (u, v) = (size.width as f32 / texels_x, size.height as f32 / texels_y);
    mapped_mesh_uv(view, texture.id, u, v, mapping)
}

/// [`mapped_mesh`] of a texture whose document part spans `u` by `v` of its texture coordinates.
fn mapped_mesh_uv(view: &CanvasView, texture: egui::TextureId, u: f32, v: f32, mapping: &Mapping) -> Option<Shape> {
    let n = mapping.cells;
    let placed = mapping.placed;
    let at = |s: f64, t: f64| {
        let p = mapping.frame.apply(Point64::new(placed.x0 + s * placed.width(), placed.y0 + t * placed.height()));
        view.to_screen(p)
    };
    let mut mesh = Mesh::with_texture(texture);
    for j in 0..=n {
        for i in 0..=n {
            let (s, t) = (f64::from(i) / f64::from(n), f64::from(j) / f64::from(n));
            let uv = pos2(s as f32 * u, t as f32 * v);
            mesh.vertices.push(Vertex { pos: at(s, t), uv, color: UNTINTED });
        }
    }
    let row = n + 1;
    for j in 0..n {
        for i in 0..n {
            let x = placed.x0 + (f64::from(i) + 0.5) / f64::from(n) * placed.width();
            let y = placed.y0 + (f64::from(j) + 0.5) / f64::from(n) * placed.height();
            if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
                continue;
            }
            let a = j * row + i;
            mesh.add_triangle(a, a + 1, a + row + 1);
            mesh.add_triangle(a, a + row + 1, a + row);
        }
    }
    (!mesh.indices.is_empty()).then(|| Shape::mesh(mesh))
}
