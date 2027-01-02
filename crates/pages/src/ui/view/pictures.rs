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
use craft_ui::primitives::PaintShape;
use craft_ui::primitives::textures::{
    Priority, StateLook, TextureState, TextureStoreOptions, ThumbFit, ThumbPaint, ThumbRequest, ThumbnailOptions, Thumbnails, texture_side,
};
use craft_ui::style::{ComponentStyle, DataColor, StyleCx};
use egui::{Context, CornerRadius, Id, Rect, Response, Vec2, pos2};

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
    /// The padding and the least size.
    #[style(metrics)]
    #[style(closed = "it is shown at no size: the page view reads its spacing alone")]
    metrics: Metrics,
    /// Between pages, and between rows.
    pub gap: f32,
    /// Above the first and below the last row.
    pub margin: f32,
    /// Kept clear at each side.
    pub side: f32,
    /// What Hide White Space leaves above and below a page's text area, at 100 % zoom.
    pub white_space_pad: f32,
    /// The seam Hide White Space leaves between pages.
    pub seam: f32,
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
#[style(closed = "the pictures are painted on their page frames, whatever the style says")]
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
            let bands = page_clip_bands(placed, self.pages, self.gaps, ppp, inside);
            let shown = bands.iter().copied().reduce(|a, b| a.union(b)).unwrap_or(Rect::NOTHING);
            let (target, fit) = texel_aligned(placed.rect, &placed.picture, ppp, true);
            // A picture at its own texels can stop a pixel short of the page's pixels. Paper goes under all of them,
            // so that row or column is not the canvas behind a transparent page.
            let bounds = pixel_bounds(placed.rect, ppp, [false; 4]);
            let short = fit == ThumbFit::Fill && !target.expand(0.5 / ppp).contains_rect(bounds);
            let detail = Detail::of(placed.rect, shown, side, ppp).and_then(|detail| {
                let state = details.state(&ctx, self.source, &placed.page, &detail.request, Priority::VISIBLE);
                // Only a picture of this region: another region's stand-in would sit in the wrong place.
                matches!(state, TextureState::Ready(_)).then(|| {
                    let (target, fit) = detail_target(placed, target, fit, detail.rect, &state, ppp);
                    (target, fit, state)
                })
            });
            for band in bands {
                painter.painter = base.with_clip_rect(band);
                if short {
                    painter.with_draw(|draw| draw.data_fill(&PaintShape::Rect(bounds, CornerRadius::ZERO), self.paper));
                }
                thumbs.paint(&painter, target, &placed.picture, &paint.fit(fit));
                if let Some((target, fit, state)) = &detail {
                    details.paint(&painter, *target, state, &paint.fit(*fit).exact_bounds(true).paper_overscan(false).paper_cell(false));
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

/// The disjoint clip rects a page picture paints under: its rounded band, plus outward pixel
/// growth only on the unshared subranges of its edges. Growth covers the fractional paper edge
/// around the page, while at a seam shared with a neighbouring page the clip keeps the snapped
/// seam over the shared range so this page's overscan cannot overwrite the neighbour. With
/// gutters the clip stays inside the placed rect, so no overscan crosses the border, the shadow's
/// near edge or the gutter. Each rect is pixel-aligned and they do not overlap, so painting the
/// same page target under each one neither leaves a seam nor paints any pixel twice.
pub(super) fn page_clip_bands(placed: &PlacedPage, pages: &[PlacedPage], gaps: bool, ppp: f32, inside: Rect) -> Vec<Rect> {
    let band = snapped_band(placed);
    if gaps || !(ppp.is_finite() && ppp > 0.0) || !(band.width() > 0.0 && band.height() > 0.0) {
        return vec![band.intersect(inside)];
    }
    let eps = 1.0 / ppp;
    let base = px_bounds(band, ppp, [false; 4]);
    let grown = px_bounds(band, ppp, [true; 4]);
    if !base.is_positive() {
        return vec![band.intersect(inside)];
    }
    let (outer_top, outer_bottom) = band_untrimmed(placed);
    let (mut left, mut right, mut top_edges, mut bottom_edges) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut neighbours = Vec::new();
    for other in pages {
        if other.page == placed.page {
            continue;
        }
        let other_band = snapped_band(other);
        if !(other_band.width() > 0.0 && other_band.height() > 0.0) {
            continue;
        }
        let occupied = px_bounds(other_band, ppp, [false; 4]);
        if !occupied.is_positive() {
            continue;
        }
        neighbours.push(occupied);
        let vertical = |neighbour: f32, edge: f32, side: &mut Vec<(i32, i32)>| {
            if (neighbour - edge).abs() < eps {
                let (lo, hi) = (occupied.min_y.max(base.min_y), occupied.max_y.min(base.max_y));
                if lo < hi {
                    side.push((lo, hi));
                }
            }
        };
        vertical(other.rect.max.x, placed.rect.min.x, &mut left);
        vertical(other.rect.min.x, placed.rect.max.x, &mut right);
        let horizontal = |neighbour: f32, edge: f32, side: &mut Vec<(i32, i32)>| {
            if (neighbour - edge).abs() < eps {
                let (lo, hi) = (occupied.min_x.max(base.min_x), occupied.max_x.min(base.max_x));
                if lo < hi {
                    side.push((lo, hi));
                }
            }
        };
        horizontal(other.rect.max.y, placed.rect.min.y, &mut top_edges);
        horizontal(other.rect.min.y, placed.rect.max.y, &mut bottom_edges);
    }
    for ranges in [&mut left, &mut right, &mut top_edges, &mut bottom_edges] {
        *ranges = merge_ranges(std::mem::take(ranges));
    }
    let mut regions = vec![base];
    for (y0, y1) in unshared_ranges(&left, base.min_y, base.max_y) {
        if grown.min_x < base.min_x {
            regions.push(PxRect { min_x: grown.min_x, max_x: base.min_x, min_y: y0, max_y: y1 });
        }
    }
    for (y0, y1) in unshared_ranges(&right, base.min_y, base.max_y) {
        if grown.max_x > base.max_x {
            regions.push(PxRect { min_x: base.max_x, max_x: grown.max_x, min_y: y0, max_y: y1 });
        }
    }
    if outer_top && grown.min_y < base.min_y {
        for (x0, x1) in unshared_ranges(&top_edges, base.min_x, base.max_x) {
            regions.push(PxRect { min_x: x0, max_x: x1, min_y: grown.min_y, max_y: base.min_y });
        }
    }
    if outer_bottom && grown.max_y > base.max_y {
        for (x0, x1) in unshared_ranges(&bottom_edges, base.min_x, base.max_x) {
            regions.push(PxRect { min_x: x0, max_x: x1, min_y: base.max_y, max_y: grown.max_y });
        }
    }
    // A corner grows only when both adjacent edges are unshared at that corner; an edge strip
    // stays within the rounded band's own span, so strips and corners meet without overlapping.
    let left_corner = grown.min_x < base.min_x;
    let right_corner = grown.max_x > base.max_x;
    let top_corner = outer_top && grown.min_y < base.min_y;
    let bottom_corner = outer_bottom && grown.max_y > base.max_y;
    let mut push_corner = |corner: PxRect| {
        // A page touching only at a corner has no shared edge interval, but its snapped band can
        // still occupy part of the corner growth; keep growth only in the area it leaves free.
        let mut remaining = vec![corner];
        for &occupied in &neighbours {
            remaining = remaining.into_iter().flat_map(|piece| subtract_pixel_rect(piece, occupied)).collect();
        }
        regions.extend(remaining);
    };
    if top_corner && left_corner && !shared_at(&left, base.min_y) && !shared_at(&top_edges, base.min_x) {
        push_corner(PxRect { min_x: grown.min_x, max_x: base.min_x, min_y: grown.min_y, max_y: base.min_y });
    }
    if top_corner && right_corner && !shared_at(&right, base.min_y) && !shared_at(&top_edges, base.max_x - 1) {
        push_corner(PxRect { min_x: base.max_x, max_x: grown.max_x, min_y: grown.min_y, max_y: base.min_y });
    }
    if bottom_corner && left_corner && !shared_at(&left, base.max_y - 1) && !shared_at(&bottom_edges, base.min_x) {
        push_corner(PxRect { min_x: grown.min_x, max_x: base.min_x, min_y: base.max_y, max_y: grown.max_y });
    }
    if bottom_corner && right_corner && !shared_at(&right, base.max_y - 1) && !shared_at(&bottom_edges, base.max_x - 1) {
        push_corner(PxRect { min_x: base.max_x, max_x: grown.max_x, min_y: base.max_y, max_y: grown.max_y });
    }
    regions = merge_pixel_rects(regions);
    regions
        .into_iter()
        .filter_map(|region| {
            let rect = region.to_rect(ppp).intersect(inside);
            rect.is_positive().then_some(rect)
        })
        .collect()
}

/// The bounding rect of all [`page_clip_bands`], for detail retention: a superset of the painted
/// area, so no needed part is evicted, while each painted part still uses its own disjoint clip.
pub(super) fn page_clip_band(placed: &PlacedPage, pages: &[PlacedPage], gaps: bool, ppp: f32, inside: Rect) -> Rect {
    page_clip_bands(placed, pages, gaps, ppp, inside).into_iter().reduce(Rect::union).unwrap_or(Rect::NOTHING)
}

/// Whether the placed page's top and bottom are untrimmed: its band starts at zero and reaches
/// the placed rect's full height. A Hide White Space cut stays trimmed even when it lands within
/// a device pixel of the edge, so its clip keeps the cut instead of snapping out to the rect.
fn band_untrimmed(placed: &PlacedPage) -> (bool, bool) {
    let (top, bottom) = placed.band;
    (top == 0.0, bottom == placed.rect.height())
}

/// The page's band on screen: the placed rect trimmed to its band, with untrimmed sides taking
/// the placed rect's snapped edges instead of the unsnapped band offsets. With pixel-aligned
/// gapless pages the snapped rect ends up to a device pixel past the unsnapped band height,
/// and a clip built from the offset would leave that row painted by neither neighbour. A
/// trimmed side keeps its cut, even within a device pixel of the edge. Shared by painting and by
/// detail retention, so both decide on the same rect.
pub(super) fn snapped_band(placed: &PlacedPage) -> Rect {
    let (top, bottom) = placed.band;
    let (outer_top, outer_bottom) = band_untrimmed(placed);
    let band_top = if outer_top { placed.rect.min.y } else { placed.rect.min.y + top };
    let band_bottom = if outer_bottom { placed.rect.max.y } else { placed.rect.min.y + bottom };
    Rect::from_min_max(pos2(placed.rect.min.x, band_top), pos2(placed.rect.max.x, band_bottom))
}

/// A rectangle in whole physical device pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PxRect {
    min_x: i32,
    min_y: i32,
    max_x: i32,
    max_y: i32,
}

impl PxRect {
    fn is_positive(self) -> bool {
        self.max_x > self.min_x && self.max_y > self.min_y
    }

    fn to_rect(self, ppp: f32) -> Rect {
        Rect::from_min_max(pos2(self.min_x as f32 / ppp, self.min_y as f32 / ppp), pos2(self.max_x as f32 / ppp, self.max_y as f32 / ppp))
    }

    fn union(self, other: Self) -> Self {
        Self {
            min_x: self.min_x.min(other.min_x),
            min_y: self.min_y.min(other.min_y),
            max_x: self.max_x.max(other.max_x),
            max_y: self.max_y.max(other.max_y),
        }
    }
}

/// The device pixels of `rect`: a side flagged in `grow` (`[top, bottom, left, right]`) is rounded outward and moved
/// one pixel further out, and the others are rounded to the nearest pixel. An edge beyond the `i32` range is first
/// moved to the nearer end of that range, and growth never moves it past that end.
fn px_bounds(rect: Rect, ppp: f32, grow: [bool; 4]) -> PxRect {
    let [top, bottom, left, right] = grow;
    let lo = |v: f32, grow: bool| if grow { ((v * ppp).floor() as i32).saturating_sub(1) } else { (v * ppp).round() as i32 };
    let hi = |v: f32, grow: bool| if grow { ((v * ppp).ceil() as i32).saturating_add(1) } else { (v * ppp).round() as i32 };
    PxRect { min_x: lo(rect.min.x, left), min_y: lo(rect.min.y, top), max_x: hi(rect.max.x, right), max_y: hi(rect.max.y, bottom) }
}

/// Sorts and merges overlapping or touching pixel intervals.
fn merge_ranges(mut ranges: Vec<(i32, i32)>) -> Vec<(i32, i32)> {
    ranges.sort_unstable();
    let mut merged: Vec<(i32, i32)> = Vec::new();
    for (lo, hi) in ranges {
        if lo >= hi {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && lo <= last.1
        {
            last.1 = last.1.max(hi);
        } else {
            merged.push((lo, hi));
        }
    }
    merged
}

/// The parts of `region` outside `cut`, as disjoint pixel rectangles.
fn subtract_pixel_rect(region: PxRect, cut: PxRect) -> Vec<PxRect> {
    if cut.max_x <= region.min_x || region.max_x <= cut.min_x || cut.max_y <= region.min_y || region.max_y <= cut.min_y {
        return vec![region];
    }
    let mut out = Vec::new();
    if region.min_x < cut.min_x {
        out.push(PxRect { max_x: cut.min_x, ..region });
    }
    if cut.max_x < region.max_x {
        out.push(PxRect { min_x: cut.max_x, ..region });
    }
    let (mid_min_x, mid_max_x) = (region.min_x.max(cut.min_x), region.max_x.min(cut.max_x));
    if mid_min_x < mid_max_x {
        if region.min_y < cut.min_y {
            out.push(PxRect { min_x: mid_min_x, max_x: mid_max_x, min_y: region.min_y, max_y: cut.min_y });
        }
        if cut.max_y < region.max_y {
            out.push(PxRect { min_x: mid_min_x, max_x: mid_max_x, min_y: cut.max_y, max_y: region.max_y });
        }
    }
    out.into_iter().filter(|r| r.is_positive()).collect()
}

/// The intervals of `[lo, hi)` not covered by `shared`.
fn unshared_ranges(shared: &[(i32, i32)], lo: i32, hi: i32) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    let mut at = lo;
    for &(a, b) in shared {
        if b <= at || a >= hi {
            continue;
        }
        if a > at {
            out.push((at, a.min(hi)));
        }
        at = at.max(b);
        if at >= hi {
            break;
        }
    }
    if at < hi {
        out.push((at, hi));
    }
    out
}

fn shared_at(ranges: &[(i32, i32)], at: i32) -> bool {
    ranges.iter().any(|&(lo, hi)| lo <= at && at < hi)
}

/// Coalesces touching rectangles that share a full side, so a uniform page still paints under
/// one clip and only a partly shared edge splits into several.
fn merge_pixel_rects(mut rects: Vec<PxRect>) -> Vec<PxRect> {
    loop {
        let mut found = None;
        'search: for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                let (a, b) = (rects[i], rects[j]);
                let merged = ((a.min_x == b.min_x && a.max_x == b.max_x && (a.max_y == b.min_y || b.max_y == a.min_y))
                    || (a.min_y == b.min_y && a.max_y == b.max_y && (a.max_x == b.min_x || b.max_x == a.min_x)))
                    .then(|| a.union(b));
                if let Some(merged) = merged {
                    found = Some((i, j, merged));
                    break 'search;
                }
            }
        }
        match found {
            Some((i, j, merged)) => {
                rects[i] = merged;
                rects.remove(j);
            }
            None => return rects,
        }
    }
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
    px_bounds(rect, ppp, grow).to_rect(ppp)
}

/// `texels` device pixels from the corner of the whole-pixel `bounds`, when the two differ by at most a pixel a side: a
/// picture of that size painted there is texel for texel on whole texels, with nothing resampled to soften text
/// (storytold/pdfcraft#8820). Renderers that round a side up or down differently from the screen are that far off.
fn on_texels(bounds: Rect, texels: Vec2, ppp: f32) -> Option<Rect> {
    if !(ppp.is_finite() && ppp > 0.0 && texels.x > 0.0 && texels.y > 0.0 && bounds.width() > 0.0 && bounds.height() > 0.0) {
        return None;
    }
    let off = bounds.size() * ppp - texels;
    (off.x.abs() < 1.5 && off.y.abs() < 1.5).then(|| Rect::from_min_size(bounds.min, texels / ppp))
}

/// Where a `picture` of `rect` shows. One within a pixel of `rect`'s round-to-nearest pixel bounds is painted at its
/// own size from their corner ([`on_texels`], [`ThumbFit::Fill`]); what it misses or overshoots is left to the
/// paint-time overscan, the paper and the caller's clip. Another size of the same page (its aspect matches `rect`'s
/// within [`ASPECT_TOLERANCE`]: a stand-in from another zoom, or a page past the texture side) covers those bounds.
/// A picture of another aspect is contained instead: into the grown bounds when `grow` is on (a stand-in from a
/// differently-shaped layout, so the paper-filled cell still covers the whole rect at fractional edges), or into
/// `rect` itself when it is off (a detail region, whose rect is exactly the requested region).
fn texel_aligned(rect: Rect, picture: &TextureState, ppp: f32, grow: bool) -> (Rect, ThumbFit) {
    let texture = match picture {
        TextureState::Ready(texture) => texture,
        TextureState::Loading { stand_in: Some(texture), .. } => texture,
        _ => return (rect, ThumbFit::Contain),
    };
    let texels = texture.size_vec2();
    let bounds = pixel_bounds(rect, ppp, [false; 4]);
    if let Some(own) = on_texels(bounds, texels, ppp) {
        return (own, ThumbFit::Fill);
    }
    let placed = rect.size() * ppp;
    let matches = ppp.is_finite()
        && ppp > 0.0
        && texels.x > 0.0
        && texels.y > 0.0
        && placed.x > 0.0
        && placed.y > 0.0
        && (texels.x * placed.y - placed.x * texels.y).abs() <= ASPECT_TOLERANCE * (texels.x * placed.y).max(placed.x * texels.y);
    if matches {
        (bounds, ThumbFit::Cover)
    } else if grow {
        (pixel_bounds(rect, ppp, [true; 4]), ThumbFit::Contain)
    } else {
        (rect, ThumbFit::Contain)
    }
}

/// Where a detail region's picture shows. One within a pixel of its region's pixels sits on them at its own texels
/// ([`texel_aligned`]), as the page's picture does. A scaled one is mapped through the base picture's own transform,
/// its pixel bounds and centre crop, and painted with [`ThumbFit::Fill`], so content does not move when it arrives.
/// A base picture that is not a cover has no such transform, and a detail picture that does not cover its region
/// keeps [`texel_aligned`]'s placement.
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
pub(crate) mod tests {
    use super::*;
    use craft_ui::primitives::textures::CachedTexture;
    use craft_ui::testing::trial;
    use egui::TextureId;

    fn texture(width: u32, height: u32) -> CachedTexture {
        CachedTexture::unpacked(TextureId::default(), PixelSize::new(width, height))
    }

    /// A picture within a pixel of the placed rect's round-to-nearest pixel bounds sits at its own
    /// size from their corner; another size of the same page covers them; a picture of another aspect is
    /// contained into the grown bounds (or into the rect itself without growth), and none keeps
    /// the contain fit into the rect. Guards the cover against regressing to the texel-sized
    /// contain that left paper strips at the edges, and against growing the bounds by
    /// stretching the interior mapping (which shifted content against detail regions).
    #[trial]
    fn aspect_matching_picture_covers_the_pixel_bounds() {
        let rect = Rect::from_min_max(pos2(10.3, 20.7), pos2(110.3, 70.7));
        let ppp = 1.1;
        let ready = TextureState::Ready(texture(110, 55));
        let (target, fit) = texel_aligned(rect, &ready, ppp, true);
        assert_eq!(fit, ThumbFit::Fill);
        // Whole device pixels on every edge (within f32 round-trip error, not exactly), and
        // round-to-nearest: every edge within half a device pixel of the rect's own edge, so
        // the interior mapping is the page's own and nothing is stretched by the growth
        // (the covering pixel past these bounds is the paint-time overscan's job).
        let whole = |v: f32| (v * ppp - (v * ppp).round()).abs() < 0.01;
        let near = |a: f32, b: f32| (a * ppp - b * ppp).abs() <= 0.51;
        assert!(whole(target.min.x) && whole(target.min.y) && whole(target.max.x) && whole(target.max.y));
        assert!(near(target.min.x, rect.min.x) && near(target.min.y, rect.min.y) && near(target.max.x, rect.max.x) && near(target.max.y, rect.max.y));
        // A detail region (grow off) lands on exactly the base picture's mapping.
        assert_eq!(texel_aligned(rect, &ready, ppp, false), (target, ThumbFit::Fill));
        // A pixel off the 110 x 55 bounds is still painted at its own size; two are not.
        let (own, fit) = texel_aligned(rect, &TextureState::Ready(texture(111, 54)), ppp, true);
        assert_eq!(fit, ThumbFit::Fill);
        assert!((own.min - target.min).length() < 0.001 && (own.size() * ppp - Vec2::new(111.0, 54.0)).length() < 0.01);
        assert_eq!(texel_aligned(rect, &TextureState::Ready(texture(112, 56)), ppp, true).1, ThumbFit::Cover);
        let stand_in = TextureState::loading(Some(texture(220, 110)));
        let (covered, fit) = texel_aligned(rect, &stand_in, ppp, true);
        assert_eq!(fit, ThumbFit::Cover);
        assert!((covered.min - target.min).length() < 0.001 && (covered.max - target.max).length() < 0.001);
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

    /// A scaled detail subregion derives its placement from the base picture's transform (rounded
    /// bounds and cover crop included), so a feature does not move when the detail render
    /// completes; one at its region's own size sits on the region's pixels instead. The geometry is the review example that exposed the shift: at ppp 1 the
    /// rounded base bounds are 4096x2049 against a 2048x1024 texture, so the base cover crops
    /// horizontally, while the 1024x768 detail region needs no crop of its own.
    #[trial]
    fn detail_region_lands_on_the_base_pictures_mapping() {
        let placed_rect = Rect::from_min_max(pos2(-300.2, 0.4), pos2(3796.2, 2048.6));
        let base = TextureState::Ready(texture(2048, 1024));
        let (base_target, base_fit) = texel_aligned(placed_rect, &base, 1.0, true);
        let placed = PlacedPage::new(0, placed_rect, 1.0, (0.0, placed_rect.height())).showing(base);
        let region =
            Rect::from_min_max(pos2(placed_rect.min.x + 512.0, placed_rect.min.y), pos2(placed_rect.min.x + 1536.0, placed_rect.min.y + 768.0));
        let own = detail_target(&placed, base_target, base_fit, region, &TextureState::Ready(texture(1024, 768)), 1.0);
        assert_eq!(own, (Rect::from_min_size(pos2(212.0, 0.0), Vec2::new(1024.0, 768.0)), ThumbFit::Fill));
        // Half the region's size, so scaled: it follows the base picture.
        let detail = TextureState::Ready(texture(512, 384));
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

    fn placed(page: usize, rect: Rect) -> PlacedPage {
        PlacedPage::new(page, rect, 1.0, (0.0, rect.height()))
    }

    fn covers(bands: &[Rect], x: f32, y: f32) -> bool {
        bands.iter().any(|band| band.contains(pos2(x, y)))
    }

    fn assert_disjoint_and_pixel_aligned(bands: &[Rect], ppp: f32) {
        let as_px = |r: Rect| PxRect {
            min_x: (r.min.x * ppp).round() as i32,
            min_y: (r.min.y * ppp).round() as i32,
            max_x: (r.max.x * ppp).round() as i32,
            max_y: (r.max.y * ppp).round() as i32,
        };
        for (i, a) in bands.iter().enumerate() {
            assert!((a.min.x * ppp - (a.min.x * ppp).round()).abs() < 0.01);
            assert!((a.min.y * ppp - (a.min.y * ppp).round()).abs() < 0.01);
            assert!((a.max.x * ppp - (a.max.x * ppp).round()).abs() < 0.01);
            assert!((a.max.y * ppp - (a.max.y * ppp).round()).abs() < 0.01);
            let a = as_px(*a);
            for b in &bands[i + 1..] {
                let b = as_px(*b);
                let overlap = a.min_x < b.max_x && b.min_x < a.max_x && a.min_y < b.max_y && b.min_y < a.max_y;
                assert!(!overlap, "clip rects overlap: {a:?} and {b:?}");
            }
        }
    }

    /// A page whose neighbour shares only part of an edge grows into the fractional paper
    /// fringe beside the unshared part, but keeps the snapped seam beside the shared part.
    /// The same applies at corners: a corner grows only when both adjacent edges are unshared
    /// there, and strips stay within the rounded band's own span.
    #[trial]
    fn partly_shared_gapless_edges_grow_only_where_unshared() {
        let main = placed(0, Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0)));
        // The neighbour on the left shares only the top half of the vertical edge.
        let left = placed(1, Rect::from_min_max(pos2(-100.0, 0.0), pos2(0.0, 50.0)));
        let inside = Rect::from_min_max(pos2(-1000.0, -1000.0), pos2(1000.0, 1000.0));
        let contexts = [vec![main.clone(), left.clone()]];
        let bands = page_clip_bands(&main, &contexts[0], false, 1.0, inside);
        assert_disjoint_and_pixel_aligned(&bands, 1.0);
        assert!(!covers(&bands, -0.5, 24.5), "the shared half of the edge stays on the snapped seam");
        assert!(covers(&bands, -0.5, 75.5), "the unshared half of the edge grows left");
        assert!(covers(&bands, -0.5, 100.5), "the outer bottom-left corner grows");
        assert!(covers(&bands, 50.0, -0.5), "the unshared top edge grows up");

        // Adding a neighbour below shares the whole bottom edge, so the bottom-left corner no
        // longer grows even though the lower left edge is still unshared.
        let below = placed(2, Rect::from_min_max(pos2(0.0, 100.0), pos2(100.0, 200.0)));
        let pages = vec![main.clone(), left, below];
        let bands = page_clip_bands(&main, &pages, false, 1.0, inside);
        assert_disjoint_and_pixel_aligned(&bands, 1.0);
        assert!(covers(&bands, -0.5, 75.0), "the unshared lower left edge still grows");
        assert!(!covers(&bands, -0.5, 100.5), "a shared bottom edge stops the corner growth");
        assert!(!covers(&bands, 50.0, 100.5), "the shared bottom edge stays on the snapped seam");
    }

    /// Uniform pages still emit one merged clip: all edges unshared gives exactly the grown
    /// pixel bounds, and all edges shared gives exactly the rounded band. A trimmed band does
    /// not grow above or below its cut, preserving the old clip behaviour.
    #[trial]
    fn uniform_and_trimmed_page_clips_keep_their_bounds() {
        let inside = Rect::from_min_max(pos2(-1000.0, -1000.0), pos2(1000.0, 1000.0));
        let rect = Rect::from_min_max(pos2(10.3, 20.7), pos2(110.3, 70.7));
        for ppp in [1.0, 1.25, 2.0] {
            let main = placed(0, rect);
            let band = snapped_band(&main);
            let alone = page_clip_bands(&main, std::slice::from_ref(&main), false, ppp, inside);
            assert_eq!(alone, vec![pixel_bounds(band, ppp, [true; 4])], "an outer page paints under its grown clip");
            assert_disjoint_and_pixel_aligned(&alone, ppp);

            let (w, h) = (rect.width(), rect.height());
            let pages = vec![
                main.clone(),
                placed(1, Rect::from_min_max(pos2(rect.min.x - w, rect.min.y), pos2(rect.min.x, rect.max.y))),
                placed(2, Rect::from_min_max(pos2(rect.max.x, rect.min.y), pos2(rect.max.x + w, rect.max.y))),
                placed(3, Rect::from_min_max(pos2(rect.min.x, rect.min.y - h), pos2(rect.max.x, rect.min.y))),
                placed(4, Rect::from_min_max(pos2(rect.min.x, rect.max.y), pos2(rect.max.x, rect.max.y + h))),
            ];
            let shared = page_clip_bands(&main, &pages, false, ppp, inside);
            assert_eq!(shared.len(), 1, "four fully shared edges collapse to one clip");
            assert_eq!(shared, vec![pixel_bounds(band, ppp, [false; 4])]);

            let trimmed = PlacedPage::new(0, rect, 1.0, (10.0, h - 10.0));
            let bands = page_clip_bands(&trimmed, std::slice::from_ref(&trimmed), false, ppp, inside);
            let base = pixel_bounds(snapped_band(&trimmed), ppp, [false; 4]);
            let grown = pixel_bounds(snapped_band(&trimmed), ppp, [false, false, true, true]);
            assert_eq!(bands, vec![base.union(grown)]);
            assert_disjoint_and_pixel_aligned(&bands, ppp);
        }
    }

    /// Growth adds its pixel up to the last edge an `i32` holds and stops at the ends of the range.
    #[trial]
    fn grown_pixel_bounds_stop_at_the_ends_of_the_range() {
        // 2^31, the first whole number past `i32::MAX`, and the largest `f32` below it.
        let (end, below) = (2_147_483_648.0, 2_147_483_520.0);
        let (min, max) = (i32::MIN, i32::MAX);
        for (edge, ppp, grow, near, far) in [
            (below, 1.0, true, -2_147_483_521, 2_147_483_521),
            (end, 1.0, false, min, max),
            (end, 1.0, true, min, max),
            (end / 2.0, 2.0, true, min, max),
            (1.0e12, 1.5, true, min, max),
        ] {
            let rect = Rect::from_min_max(pos2(-edge, -edge), pos2(edge, edge));
            let expected = PxRect { min_x: near, min_y: near, max_x: far, max_y: far };
            assert_eq!(px_bounds(rect, ppp, [grow; 4]), expected, "edges at {edge}, {ppp}x, grow={grow}");
        }
    }

    /// At a zoom that puts page edges beyond the `i32` range of device pixels, a gapless page still paints
    /// everything of it in view: its near edges grow by their pixel and a shared seam stays where it is.
    #[trial]
    fn gapless_clips_of_a_page_past_the_pixel_range_cover_the_view() {
        const FAR: f32 = 3.0e9;
        let inside = Rect::from_min_max(pos2(-1000.0, -1000.0), pos2(1000.0, 1000.0));
        let rect = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(pos2(x0, y0), pos2(x1, y1));
        for (page, neighbour, ppp, expected) in [
            (rect(-FAR, -FAR, FAR, FAR), None, 1.0, inside),
            (rect(10.3, 20.7, FAR, FAR), None, 1.0, rect(9.0, 19.0, 1000.0, 1000.0)),
            (rect(10.3, 20.7, FAR, FAR), None, 2.0, rect(9.5, 20.0, 1000.0, 1000.0)),
            (rect(-FAR, -FAR, 110.3, 70.7), None, 1.0, rect(-1000.0, -1000.0, 112.0, 72.0)),
            (rect(-FAR, -FAR, 100.0, FAR), Some(rect(100.0, -FAR, FAR, FAR)), 1.0, rect(-1000.0, -1000.0, 100.0, 1000.0)),
            (rect(100.0, -FAR, FAR, FAR), Some(rect(-FAR, -FAR, 100.0, FAR)), 1.0, rect(100.0, -1000.0, 1000.0, 1000.0)),
        ] {
            let main = placed(0, page);
            let mut pages = vec![main.clone()];
            pages.extend(neighbour.map(|other| placed(1, other)));
            assert_eq!(page_clip_bands(&main, &pages, false, ppp, inside), vec![expected], "{page:?} beside {neighbour:?} at {ppp}x");
        }

        let away = placed(0, rect(FAR, FAR, 2.0 * FAR, 2.0 * FAR));
        let bands = page_clip_bands(&away, std::slice::from_ref(&away), false, 1.0, inside);
        assert!(bands.iter().all(|band| !band.is_positive()), "a page wholly past the range paints nothing in view: {bands:?}");
    }

    /// Corner growth stays out of a neighbouring page's snapped band, including a page that
    /// touches only at the corner: its edge intervals do not overlap, yet its pixels occupy the
    /// corner region. Growth in the unoccupied outer area remains.
    #[trial]
    fn diagonal_corner_growth_avoids_neighbour_interiors() {
        let inside = Rect::from_min_max(pos2(-1000.0, -1000.0), pos2(1000.0, 1000.0));
        let a = placed(0, Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0)));
        let b = placed(1, Rect::from_min_max(pos2(100.0, 0.0), pos2(200.0, 50.0)));
        let c = placed(2, Rect::from_min_max(pos2(25.0, 100.0), pos2(75.0, 200.0)));
        let d = placed(3, Rect::from_min_max(pos2(100.0, 100.0), pos2(200.0, 200.0)));
        let pages = vec![a, b, c, d.clone()];
        let bands = page_clip_bands(&d, &pages, false, 1.0, inside);
        assert_disjoint_and_pixel_aligned(&bands, 1.0);
        assert!(!covers(&bands, 99.5, 99.5), "top-left corner growth must not paint into the diagonal page's pixel");
        assert!(covers(&bands, 150.5, 99.5), "the unshared top edge still grows");
        assert!(covers(&bands, 99.5, 150.5), "the unshared left edge still grows");
        assert!(covers(&bands, 200.5, 200.5), "the free outer bottom-right corner still grows");

        // Fractionally placed pages: the diagonal neighbour covers only part of the two-pixel
        // corner region, so the remaining outer pixels still grow.
        let a = placed(0, Rect::from_min_max(pos2(0.0, 0.0), pos2(100.2, 100.2)));
        let d = placed(1, Rect::from_min_max(pos2(100.7, 100.7), pos2(200.7, 200.7)));
        let pages = vec![a, d.clone()];
        let bands = page_clip_bands(&d, &pages, false, 1.0, inside);
        assert_disjoint_and_pixel_aligned(&bands, 1.0);
        assert!(!covers(&bands, 99.5, 99.5), "the part inside the diagonal neighbour's snapped band is excluded");
        assert!(covers(&bands, 100.5, 99.5), "the free part of the corner beside the neighbour still grows");
        assert!(covers(&bands, 99.5, 100.5), "the free part of the corner below the neighbour still grows");
        assert!(covers(&bands, 150.5, 99.5), "the rest of the top edge still grows");
        assert!(covers(&bands, 99.5, 150.5), "the rest of the left edge still grows");
    }

    /// A Hide White Space cut within a device pixel of the page's bottom stays a cut: it does not
    /// get rounded out to the full placed rect, in either gapless clips or gapped ones.
    #[trial]
    fn near_bottom_trimmed_band_keeps_its_cut() {
        let inside = Rect::from_min_max(pos2(-1000.0, -1000.0), pos2(1000.0, 1000.0));
        let rect = Rect::from_min_max(pos2(10.0, 20.0), pos2(110.0, 120.0));
        let height = rect.height();
        for ppp in [1.0, 2.0] {
            let cut = height - 1.0 / ppp;
            let trimmed = PlacedPage::new(0, rect, 1.0, (0.0, cut));
            let band = snapped_band(&trimmed);
            assert_eq!(band.max.y, rect.min.y + cut, "at {ppp}x the cut is not snapped out to the rect bottom");
            let hidden_y = rect.min.y + cut + 0.5 / ppp;
            let visible_y = rect.min.y + cut - 0.5 / ppp;
            for gaps in [false, true] {
                let bands = page_clip_bands(&trimmed, std::slice::from_ref(&trimmed), gaps, ppp, inside);
                assert_disjoint_and_pixel_aligned(&bands, ppp);
                assert!(!covers(&bands, rect.center().x, hidden_y), "at {ppp}x gaps={gaps} the hidden row stays clipped");
                assert!(covers(&bands, rect.center().x, visible_y), "at {ppp}x gaps={gaps} the visible part still paints");
            }
        }
    }
}
