//! The leaves of the page view: `PageMetrics`, which carries the view's spacing from the style, and `PagePictures`,
//! which paints the page pictures and their detail regions over the page frames.

use super::{PageSource, PlacedPage};
use crate::layout::PageSpacing;
use crate::ui::access::{AccessDescriber, describe};
use craft_behavior::{Input, Metrics, PixelSize, Sense};
use craft_theme::ComponentSet;
use craft_ui::canvas::DetailPlan;
use craft_ui::canvas::PixelRect;
use craft_ui::contract::{Access, Common, Component, Cx, DisabledLook, MeasureCx, NoValue, Outcome, PaintUi, Role};
use craft_ui::primitives::textures::{
    Priority, StateLook, TextureState, TextureStoreOptions, ThumbFit, ThumbPaint, ThumbRequest, ThumbnailOptions, Thumbnails, texture_side,
};
use craft_ui::style::{ComponentStyle, DataColor, StyleCx};
use egui::{Context, Id, Rect, Response, Vec2, pos2};

/// The options of the page view's picture stores: textures up to the context's side, kept as pages are.
pub(super) fn picture_options(ctx: &Context) -> ThumbnailOptions {
    ThumbnailOptions::new().max_side(texture_side(ctx)).store(TextureStoreOptions::pages())
}

/// The page view's two picture stores, the one place their keys are made: the page store, of each page's own
/// picture, and the detail store, of the part in view of a page larger than the texture side (a store of its own, so
/// a page's two regions never share a key). `owner` is the page view's body; the pass asks the page store for the
/// pages' states and `PagePictures` paints from both.
pub(super) fn page_stores(ctx: &Context, owner: Id, options: ThumbnailOptions) -> (Thumbnails<usize>, Thumbnails<usize>) {
    (Thumbnails::in_context(ctx, owner.with("pictures"), options.clone()), Thumbnails::in_context(ctx, owner.with("detail"), options))
}

/// Productivity inter-page gap as a multiple of `space.gap.section`: 18 pt in Compact (Word's gap) and 24 pt in
/// Comfortable.
const PRODUCTIVITY_GAP_RATIO: f32 = 1.5;

/// The style of the page view's spacing: the gap between pages, the margin, the side column, Hide White Space's pad
/// and its seam, from the tokens and the scope's [`ComponentSet`].
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PageMetricsStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// Between pages, and between rows.
    gap: f32,
    /// Above the first and below the last row.
    margin: f32,
    /// Kept clear at each side.
    side: f32,
    /// What Hide White Space leaves above and below a page's text area, at 100 % zoom.
    white_space_pad: f32,
    /// The seam Hide White Space draws between pages.
    seam: f32,
}

/// What the metrics report: the spacing the layout uses.
#[derive(Debug)]
pub(super) struct PageMetricsOutput {
    response: Response,
    pub(super) spacing: PageSpacing,
}

impl Outcome for PageMetricsOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A leaf of no size that gives the page view its spacing from the resolved style, so the layout never reads tokens.
#[derive(craft_ui::contract::Component)]
pub(super) struct PageMetrics {
    #[common]
    common: Common,
}

impl PageMetrics {
    pub(super) fn new() -> Self {
        PageMetrics { common: Common::new() }
    }
}

impl Component for PageMetrics {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const INPUT: Input = Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = PageMetricsStyle;
    type Output = PageMetricsOutput;

    fn style(cx: &StyleCx<'_>, _: PageMetricsStyleKey) -> PageMetricsStyle {
        let tokens = cx.tokens;
        match cx.set() {
            // With `PageInsets::Theme` (PdfCraft's page view) the creative set's spacing is the theme's page insets.
            ComponentSet::Creative if cx.env::<super::PageInsets>() == super::PageInsets::Theme => {
                let inset = tokens.space.inset;
                PageMetricsStyle {
                    metrics: Metrics::new(),
                    gap: inset.page_gap,
                    margin: inset.page_margin,
                    side: inset.page_side,
                    white_space_pad: tokens.space.gap.inline,
                    seam: tokens.stroke.thin,
                }
            }
            ComponentSet::Creative => PageMetricsStyle {
                metrics: Metrics::new(),
                gap: tokens.space.gap.section,
                margin: tokens.space.pad.roomy,
                side: tokens.size.rail.width,
                white_space_pad: tokens.space.gap.inline,
                seam: tokens.stroke.thin,
            },
            ComponentSet::Productivity => {
                let gap = tokens.space.gap.section * PRODUCTIVITY_GAP_RATIO;
                PageMetricsStyle {
                    metrics: Metrics::new(),
                    gap,
                    margin: gap,
                    side: gap,
                    white_space_pad: tokens.space.gap.stack,
                    seam: tokens.stroke.thin,
                }
            }
        }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> PageMetricsOutput {
        let style = &cx.style;
        let spacing = PageSpacing {
            gap: f64::from(style.gap),
            margin: f64::from(style.margin),
            side: f64::from(style.side),
            white_space_pad: f64::from(style.white_space_pad),
            seam: f64::from(style.seam),
        };
        PageMetricsOutput { response: cx.response.clone(), spacing }
    }
}

/// The style of the page pictures: they paint the pictures the source renders and nothing of their own.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PagePicturesStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// The pictures of the pages on screen, over their frames: each page's own picture, in the state the pass found it
/// (`PlacedPage::picture`, captioned while it renders or when it failed), and, for a page larger than the texture
/// side, a second picture of the part in view. Paint only; the describer adds the text under the pages to the
/// accessibility tree.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(canvas_control, content_painter)]
pub(super) struct PagePictures<'a> {
    #[common]
    common: Common,
    source: &'a dyn PageSource,
    pages: &'a [PlacedPage],
    /// The page view's body, whose picture stores these are (`page_stores`).
    owner: Id,
    /// The document's paper under each picture.
    paper: DataColor,
    /// Sharp renders of the part in view wait: the view zooms or pans.
    // The page store's hold is set where its requests are, in the view's pass, so only the detail hold is a prop.
    #[prop]
    hold_detail: bool,
    /// Pages sit in gutters: clip and picture stay inside the placed rect (no overscan into the
    /// gutter, border or shadow), unlike gapless pages whose shared edges need the cover.
    #[prop]
    gaps: bool,
    /// The description of the text under the pages.
    #[prop]
    describer: Option<&'a dyn AccessDescriber>,
}

impl<'a> PagePictures<'a> {
    pub(super) fn new(source: &'a dyn PageSource, pages: &'a [PlacedPage], owner: Id, paper: DataColor) -> Self {
        PagePictures { common: Common::new(), source, pages, owner, paper, hold_detail: false, gaps: false, describer: None }
    }
}

impl Component for PagePictures<'_> {
    const ROLE: Role = Role::GROUP;
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const PARTS: bool = false;
    const STOPS: bool = false;
    const INPUT: Input = Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = PagePicturesStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PagePicturesStyleKey) -> PagePicturesStyle {
        PagePicturesStyle { metrics: Metrics::new() }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let mut painter = ui.content_painter(cx);
        let ctx = painter.painter.ctx().clone();
        let base = painter.painter.clone();
        let inside = base.clip_rect();
        let side = texture_side(&ctx);
        let (thumbs, details) = page_stores(&ctx, self.owner, picture_options(&ctx));
        details.hold(self.hold_detail);
        let ppp = painter.pixels_per_point();
        let paint = ThumbPaint::default().paper(self.paper).paper_cell(true).paper_overscan(true).states(StateLook::Captioned);
        for placed in self.pages {
            let band = page_clip_band(placed, self.pages, self.gaps, ppp, inside);
            painter.painter = base.with_clip_rect(band);
            let (target, fit) = texel_aligned(placed.rect, &placed.picture, ppp, true);
            thumbs.paint(&painter, target, &placed.picture, &paint.fit(fit));
            if let Some(detail) = Detail::of(placed.rect, band, side, ppp) {
                let state = details.state(&ctx, self.source, &placed.page, &detail.request, Priority::VISIBLE);
                // Only a picture of this region: another region's stand-in would sit in the wrong place.
                if matches!(state, TextureState::Ready(_)) {
                    let (target, fit) = detail_target(placed, target, fit, detail.rect, &state, ppp);
                    details.paint(&painter, target, &state, &paint.fit(fit).exact_bounds(true).paper_overscan(false).paper_cell(false));
                }
            }
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        // The text nodes hang under this component's node; without a describer it stands for none.
        match self.describer {
            Some(describer) => describe(access, self.pages, describer),
            None => {
                access.role(Role::None);
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// How far a picture's aspect may differ from its place's before covering the place would crop
/// it visibly: a page picture and its place are the same page, so their aspects differ only by
/// the renderer's rounding.
const ASPECT_TOLERANCE: f32 = 0.01;

/// The clip rect a page picture paints under: its snapped band, grown to whole pixels past
/// the band on outer edges only (see [`pixel_bounds`]), then intersected with `inside` so the
/// growth cannot paint outside it. At a seam shared with a neighbouring page (a trimmed band,
/// or a page sharing the edge) the clip keeps the seam, so this page's overscan cannot
/// overwrite the neighbour. With gutters the clip stays inside the placed rect, so no overscan
/// crosses the border, the shadow's near edge or the gutter. Shared by painting and by detail
/// retention, so both decide on the same rect.
pub(super) fn page_clip_band(placed: &PlacedPage, pages: &[PlacedPage], gaps: bool, ppp: f32, inside: Rect) -> Rect {
    let band = snapped_band(placed, ppp);
    if gaps {
        return band.intersect(inside);
    }
    let eps = if ppp.is_finite() && ppp > 0.0 { 1.0 / ppp } else { 0.0 };
    let (top, bottom) = placed.band;
    let shares_vertical_edge = |edge: f32, neighbour: fn(&PlacedPage) -> f32| {
        pages.iter().any(|other| {
            other.page != placed.page
                && (neighbour(other) - edge).abs() < eps
                && other.rect.max.y > placed.rect.min.y
                && other.rect.min.y < placed.rect.max.y
        })
    };
    let shares_horizontal_edge = |edge: f32, neighbour: fn(&PlacedPage) -> f32| {
        pages.iter().any(|other| {
            other.page != placed.page
                && (neighbour(other) - edge).abs() < eps
                && other.rect.max.x > placed.rect.min.x
                && other.rect.min.x < placed.rect.max.x
        })
    };
    let grow = [
        top == 0.0 && !shares_horizontal_edge(placed.rect.min.y, |other| other.rect.max.y),
        bottom >= placed.rect.height() - eps && !shares_horizontal_edge(placed.rect.max.y, |other| other.rect.min.y),
        !shares_vertical_edge(placed.rect.min.x, |other| other.rect.max.x),
        !shares_vertical_edge(placed.rect.max.x, |other| other.rect.min.x),
    ];
    pixel_bounds(band, ppp, grow).intersect(inside)
}

/// The page's band on screen: the placed rect trimmed to its band, with untrimmed sides taking
/// the placed rect's snapped edges instead of the unsnapped band offsets. With pixel-aligned
/// gapless pages the snapped rect ends up to a device pixel past the unsnapped band height,
/// and a clip built from the offset would leave that row painted by neither neighbour. Shared
/// by painting and by detail retention, so both decide on the same rect.
pub(super) fn snapped_band(placed: &PlacedPage, ppp: f32) -> Rect {
    let (top, bottom) = placed.band;
    let eps = if ppp.is_finite() && ppp > 0.0 { 1.0 / ppp } else { 0.0 };
    let band_top = if top == 0.0 { placed.rect.min.y } else { placed.rect.min.y + top };
    let band_bottom = if bottom >= placed.rect.height() - eps { placed.rect.max.y } else { placed.rect.min.y + bottom };
    Rect::from_min_max(pos2(placed.rect.min.x, band_top), pos2(placed.rect.max.x, band_bottom))
}

/// `rect` bounded by whole device pixels, grown one pixel on each flagged side (`[top, bottom,
/// left, right]`): the smallest pixel-aligned rect containing it and, on the flagged sides, the
/// fractional paper edge around it. The placed rect's corner is snapped to the nearest pixel
/// while the page frame behind the picture stays fractional, so the frame can extend up to half
/// a pixel beyond the placed rect on the near edges (and the far edges by rounding); the extra
/// pixel puts the picture over the frame's antialiased edge there. Unflagged sides round to the
/// nearest pixel — the same rule placed rects snap with — so both neighbours at a shared seam
/// clip on the one snapped coordinate and neither overshoots it. A rect with no area stays as it
/// is.
fn pixel_bounds(rect: Rect, ppp: f32, grow: [bool; 4]) -> Rect {
    if !(ppp.is_finite() && ppp > 0.0) || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return rect;
    }
    let [top, bottom, left, right] = grow;
    let lo = |v: f32, grow: bool| if grow { (v * ppp).floor() - 1.0 } else { (v * ppp).round() };
    let hi = |v: f32, grow: bool| if grow { (v * ppp).ceil() + 1.0 } else { (v * ppp).round() };
    Rect::from_min_max(pos2(lo(rect.min.x, left) / ppp, lo(rect.min.y, top) / ppp), pos2(hi(rect.max.x, right) / ppp, hi(rect.max.y, bottom) / ppp))
}

/// Where a `picture` of `rect` shows: covering the whole pixels of `rect`, when the picture is
/// the same page at another size (its aspect matches `rect`'s within [`ASPECT_TOLERANCE`]) —
/// a ready picture at this zoom, or a stand-in from another zoom while this one renders.
/// The target is `rect`'s round-to-nearest pixel bounds whether or not `grow` is set, so the
/// interior mapping stays the page's own: stretching the quad to bounds grown a pixel a side
/// would scale content by that growth (up to a device pixel at the edges), shifting it against
/// a detail region painted at the ungrown mapping when the detail render completes. The
/// covering pixel past the target is added at paint time instead (`paper_overscan` grows quad
/// and UV together), and the caller's clip keeps it inside the page.
/// Showing the picture at its own pixel size from `rect`'s rounded corner instead leaves the
/// paper behind it showing at the edges the rounding missed (by up to a pixel a side, moving
/// with the page as it zooms), and a fractional cover edge antialiases over the paper the same
/// way. A picture of another aspect is contained instead: into the grown bounds when `grow`
/// is on (a stand-in from a differently-shaped layout, so the paper-filled cell still covers
/// the whole rect at fractional edges), or into `rect` itself when it is off (a detail region,
/// whose rect is exactly the requested region).
fn texel_aligned(rect: Rect, picture: &TextureState, ppp: f32, grow: bool) -> (Rect, ThumbFit) {
    let texture = match picture {
        TextureState::Ready(texture) => texture,
        TextureState::Loading { stand_in: Some(texture), .. } => texture,
        _ => return (rect, ThumbFit::Contain),
    };
    let texels = texture.size_vec2();
    let placed = rect.size() * ppp;
    let matches = ppp.is_finite()
        && ppp > 0.0
        && texels.x > 0.0
        && texels.y > 0.0
        && placed.x > 0.0
        && placed.y > 0.0
        && (texels.x * placed.y - placed.x * texels.y).abs() <= ASPECT_TOLERANCE * (texels.x * placed.y).max(placed.x * texels.y);
    if matches {
        (pixel_bounds(rect, ppp, [false; 4]), ThumbFit::Cover)
    } else if grow {
        (pixel_bounds(rect, ppp, [true; 4]), ThumbFit::Contain)
    } else {
        (rect, ThumbFit::Contain)
    }
}

/// Where a detail region's picture shows so content does not move when the detail render completes:
/// the region's rect mapped through the base picture's own transform — its pixel bounds and, for
/// [`ThumbFit::Cover`], its centre crop — painted with [`ThumbFit::Fill`]. Deriving the region
/// independently (its own rounded bounds, its own cover crop) shifts content by up to a device pixel
/// against the base whenever the two roundings disagree. A base picture that is not a cover (a
/// contained stand-in, or none) has no such transform to inherit, and a detail picture that does not
/// cover its region keeps [`texel_aligned`]'s placement; both fall back to it.
fn detail_target(placed: &PlacedPage, base_target: Rect, base_fit: ThumbFit, region: Rect, picture: &TextureState, ppp: f32) -> (Rect, ThumbFit) {
    let (target, fit) = texel_aligned(region, picture, ppp, false);
    if fit != ThumbFit::Cover || base_fit != ThumbFit::Cover {
        return (target, fit);
    }
    let base_size = match &placed.picture {
        TextureState::Ready(texture) => texture.size_vec2(),
        TextureState::Loading { stand_in: Some(texture), .. } => texture.size_vec2(),
        _ => return (target, fit),
    };
    let rect = placed.rect;
    if !(rect.width() > 0.0
        && rect.height() > 0.0
        && base_size.x > 0.0
        && base_size.y > 0.0
        && base_target.width() > 0.0
        && base_target.height() > 0.0)
    {
        return (target, fit);
    }
    // The base cover's crop, as paint_picture computes it (`cover_uv`): the shown fraction of the
    // texture, centred. A page point at fraction `f` of the placed rect sits at that fraction of
    // the base texture, hence at the screen point below.
    let scale = (base_target.width() / base_size.x).max(base_target.height() / base_size.y);
    let shown = Vec2::new(base_target.width() / (base_size.x * scale), base_target.height() / (base_size.y * scale));
    if !(scale.is_finite() && shown.x > 0.0 && shown.y > 0.0) {
        return (target, fit);
    }
    let uv0 = pos2((1.0 - shown.x) / 2.0, (1.0 - shown.y) / 2.0);
    let map = |p: egui::Pos2| {
        let f = Vec2::new((p.x - rect.min.x) / rect.width(), (p.y - rect.min.y) / rect.height());
        pos2(base_target.min.x + (f.x - uv0.x) / shown.x * base_target.width(), base_target.min.y + (f.y - uv0.y) / shown.y * base_target.height())
    };
    (Rect::from_min_max(map(region.min), map(region.max)), ThumbFit::Fill)
}

/// Whether `page` at `shown` needs a detail texture on a device with `side` max texture side.
pub(super) fn detail_needed(page: Rect, shown: Rect, side: u32, ppp: f32) -> bool {
    Detail::of(page, shown, side, ppp).is_some()
}

/// The picture of the part of a page in view, for a page larger than the texture side.
struct Detail {
    request: ThumbRequest,
    /// Where the part goes on screen.
    rect: Rect,
}

impl Detail {
    /// The detail for `page` (its screen rectangle) of which `shown` is in view, with textures of at most `side`
    /// pixels: [`DetailPlan`] over the page's size in device pixels, `None` when the page's own picture is as fine as
    /// the screen.
    fn of(page: Rect, shown: Rect, side: u32, ppp: f32) -> Option<Detail> {
        let seen = page.intersect(shown);
        if !(seen.width() > 0.0 && seen.height() > 0.0 && ppp > 0.0) {
            return None;
        }
        let size = PixelSize::new((page.width() * ppp).round() as u32, (page.height() * ppp).round() as u32);
        let px = |v: f32, from: f32, up: bool| {
            let n = (v - from) * ppp;
            (if up { n.ceil() } else { n.floor() }) as i32
        };
        let visible = PixelRect::new(
            px(seen.min.x, page.min.x, false),
            px(seen.min.y, page.min.y, false),
            px(seen.max.x, page.min.x, true),
            px(seen.max.y, page.min.y, true),
        );
        // One page pixel is one device pixel, so the plan's zoom is 1.
        let plan = DetailPlan::of(PixelRect::of_size(size), side, 1.0, visible)?;
        let r = plan.region;
        let (w, h) = (size.width as f32, size.height as f32);
        let part = Rect::from_min_max(pos2(r.x0 as f32 / w, r.y0 as f32 / h), pos2(r.x1 as f32 / w, r.y1 as f32 / h));
        let longest = r.width().max(r.height()).unsigned_abs().div_ceil(plan.factor);
        let request = ThumbRequest::exact(longest as f32 / ppp, ppp).region(part);
        let at = |f: egui::Pos2| pos2(page.min.x + f.x * page.width(), page.min.y + f.y * page.height());
        Some(Detail { request, rect: Rect::from_min_max(at(part.min), at(part.max)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_ui::primitives::textures::CachedTexture;
    use egui::TextureId;

    fn texture(width: u32, height: u32) -> CachedTexture {
        CachedTexture::unpacked(TextureId::default(), PixelSize::new(width, height))
    }

    /// An aspect-matching picture (ready, or a stand-in from another zoom) covers the placed
    /// rect's round-to-nearest pixel bounds at the page's own mapping (the paint-time overscan
    /// adds the covering pixel past them), grown or not; a picture of another aspect is
    /// contained into the grown bounds (or into the rect itself without growth), and none keeps
    /// the contain fit into the rect. Guards the cover against regressing to the texel-sized
    /// contain that left paper strips at the edges, and against growing the bounds by
    /// stretching the interior mapping (which shifted content against detail regions).
    #[test]
    fn aspect_matching_picture_covers_the_pixel_bounds() {
        let rect = Rect::from_min_max(pos2(10.3, 20.7), pos2(110.3, 70.7));
        let ppp = 1.1;
        let ready = TextureState::Ready(texture(110, 55));
        let (target, fit) = texel_aligned(rect, &ready, ppp, true);
        assert_eq!(fit, ThumbFit::Cover);
        // Whole device pixels on every edge (within f32 round-trip error, not exactly), and
        // round-to-nearest: every edge within half a device pixel of the rect's own edge, so
        // the interior mapping is the page's own and nothing is stretched by the growth
        // (the covering pixel past these bounds is the paint-time overscan's job).
        let whole = |v: f32| (v * ppp - (v * ppp).round()).abs() < 0.01;
        let near = |a: f32, b: f32| (a * ppp - b * ppp).abs() <= 0.51;
        assert!(whole(target.min.x) && whole(target.min.y) && whole(target.max.x) && whole(target.max.y));
        assert!(near(target.min.x, rect.min.x) && near(target.min.y, rect.min.y) && near(target.max.x, rect.max.x) && near(target.max.y, rect.max.y));
        // A detail region (grow off) lands on exactly the base picture's mapping.
        assert_eq!(texel_aligned(rect, &ready, ppp, false), (target, ThumbFit::Cover));
        let stand_in = TextureState::Loading { stand_in: Some(texture(220, 110)), waited: None };
        assert_eq!(texel_aligned(rect, &stand_in, ppp, true), (target, ThumbFit::Cover));
        let other = TextureState::Ready(texture(110, 110));
        let (contained, fit) = texel_aligned(rect, &other, ppp, true);
        assert_eq!(fit, ThumbFit::Contain);
        // Contained into the same grown bounds as its cell, so the cell (paper-filled by the
        // caller) still covers the whole rect, even though the picture itself letterboxes.
        assert!(whole(contained.min.x) && whole(contained.min.y) && whole(contained.max.x) && whole(contained.max.y));
        assert!(contained.min.x <= rect.min.x && contained.min.y <= rect.min.y && contained.max.x >= rect.max.x && contained.max.y >= rect.max.y);
        assert_eq!(texel_aligned(rect, &other, ppp, false), (rect, ThumbFit::Contain));
        assert_eq!(texel_aligned(rect, &TextureState::Missing, ppp, true), (rect, ThumbFit::Contain));
    }

    /// A detail subregion derives its placement from the base picture's transform (rounded
    /// bounds and cover crop included), so a feature does not move when the detail render
    /// completes. The geometry is the review example that exposed the shift: at ppp 1 the
    /// rounded base bounds are 4096x2049 against a 2048x1024 texture, so the base cover crops
    /// horizontally, while the 1024x768 detail region needs no crop of its own.
    #[test]
    fn detail_region_lands_on_the_base_pictures_mapping() {
        let placed_rect = Rect::from_min_max(pos2(-300.2, 0.4), pos2(3796.2, 2048.6));
        let base = TextureState::Ready(texture(2048, 1024));
        let (base_target, base_fit) = texel_aligned(placed_rect, &base, 1.0, true);
        let placed = PlacedPage::new(0, placed_rect, 1.0, (0.0, placed_rect.height())).showing(base);
        let region =
            Rect::from_min_max(pos2(placed_rect.min.x + 512.0, placed_rect.min.y), pos2(placed_rect.min.x + 1536.0, placed_rect.min.y + 768.0));
        let detail = TextureState::Ready(texture(1024, 768));
        let (target, fit) = detail_target(&placed, base_target, base_fit, region, &detail, 1.0);
        assert_eq!(fit, ThumbFit::Fill);
        // The feature 768 page pixels from the page's left edge: where the base cover puts it
        // (its crop re-derived here), and where the detail lands it (a quarter across the
        // region's texture). Equal -- completing the detail render does not move it. The
        // independently rounded region would put it at 468, over half a pixel away.
        let scale = (base_target.width() / 2048.0).max(base_target.height() / 1024.0);
        let shown_w = base_target.width() / (2048.0 * scale);
        let base_feature = base_target.min.x + ((768.0 / placed_rect.width()) - (1.0 - shown_w) / 2.0) / shown_w * base_target.width();
        let detail_feature = target.min.x + 0.25 * target.width();
        assert!((detail_feature - base_feature).abs() < 0.01, "detail lands the feature at {detail_feature}, base at {base_feature}");
        assert!((468.0 - detail_feature).abs() > 0.1, "detail should not land on the independently rounded {detail_feature}");
    }
}
