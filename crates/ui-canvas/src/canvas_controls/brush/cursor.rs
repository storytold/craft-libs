//! The brush cursor: the tip's outline as the user's cursor preferences ask for it, and the aliased tip's pixel cell.

use super::{BrushTip, BrushTipOutline, TipPose};
use crate::canvas::ToolContext;
use crate::canvas::canvas_space;
use crate::contract::{Access, Common, Component, Cx, PaintUi, Role};
use crate::primitives::{PaintShape, ellipse};
use crate::style::{ComponentStyle, StyleCx};
use craft_behavior::kurbo::{Point, Rect as DocRect, Vec2 as DocVec};
use craft_behavior::{CanvasView, Cursor, CursorBadge, CursorIcon, IconId, Input, Metrics, OutlineWeight, PaintedCursor, RingTone};
use egui::{CornerRadius, Pos2, Rect, Response, Vec2};

/// The side of the box a tool icon is drawn on; an icon's hotspot is in these units.
const ICON_BOX: f32 = 24.0;
/// Two mapped tip axes are equal and square within this much of their squared length.
const ISOTROPY_TOLERANCE: f32 = 0.001;
/// A soft round tip counts as [`PaintedCursor::SMALL_TIP`] across within this much of its reach, in points: the zoom's
/// rounding does not decide.
const SMALL_TIP_TOLERANCE: f32 = 0.001;
/// A plain round brush under Normal Brush Tip shows small while its diameter is under this many points on screen, as in
/// the reference application (photocraft#28576).
const SMALL_ROUND_BRUSH: f32 = 5.0;
/// No length.
const NO_LENGTH: f32 = 0.0;

/// What the Standard painting cursor shows: the Brush tool icon.
const BRUSH_ICON: IconId = IconId::new("brush");

/// Preferences › Cursors › Painting Cursors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PaintingCursor {
    /// The tool's icon.
    Standard,
    /// The crosshair.
    Precise,
    /// The outline where a dab reaches 50 %.
    #[default]
    NormalBrushTip,
    /// The outline where a dab reaches 0 %.
    FullSizeBrushTip,
}

/// The user's cursor preferences a brush cursor reads.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct BrushCursorOptions {
    /// Which cursor painting tools show.
    pub painting: PaintingCursor,
    /// Show Only Crosshair While Painting.
    pub show_only_crosshair_while_painting: bool,
    /// Caps Lock swaps the precise crosshair and the brush tip.
    pub caps_lock_precise: bool,
    /// Brush Tip Outline: how thick a circle or an outline is drawn.
    pub outline_weight: OutlineWeight,
    /// The widest tip, in screen points, that still shows its circle or outline; `None` has no limit.
    pub max_outline: Option<f32>,
}

impl BrushCursorOptions {
    /// Painting cursors `painting`, Caps Lock swapping the crosshair and the brush tip.
    pub fn new(painting: PaintingCursor) -> Self {
        BrushCursorOptions {
            painting,
            show_only_crosshair_while_painting: false,
            caps_lock_precise: true,
            outline_weight: OutlineWeight::ExtraBold,
            max_outline: None,
        }
    }

    /// How thick a circle or an outline is drawn. Default [`OutlineWeight::ExtraBold`].
    #[must_use]
    pub fn outline_weight(mut self, weight: OutlineWeight) -> Self {
        self.outline_weight = weight;
        self
    }

    /// A tip wider than `points` on screen shows the precise crosshair instead of its outline (rule 4 of
    /// [`BrushCursor`]). An app whose limit is in device pixels divides it by the pixels per point. Default no limit.
    #[must_use]
    pub fn max_outline(mut self, points: f32) -> Self {
        self.max_outline = Some(points);
        self
    }

    /// Whether a stroke in progress shows only the crosshair.
    #[must_use]
    pub fn show_only_crosshair_while_painting(mut self, on: bool) -> Self {
        self.show_only_crosshair_while_painting = on;
        self
    }

    /// Whether Caps Lock swaps the crosshair and the brush tip.
    #[must_use]
    pub fn caps_lock_precise(mut self, on: bool) -> Self {
        self.caps_lock_precise = on;
        self
    }
}

/// The pointer of a brush tool: built each pass from the app's [`BrushTip`] and turned into the [`Cursor`] the tool
/// returns from `CanvasTool::cursor` at `CursorPriority::Tool`.
///
/// The rules, in order (Photoshop's Preferences › Cursors):
/// 1. Caps Lock with [`BrushCursorOptions::caps_lock_precise`]: the precise crosshair
///    ([`PaintedCursor::PreciseCrosshair`]), whatever else is set, except under Precise, where it is the Normal Brush
///    Tip by the rules below.
/// 2. Standard: the tool's [`icon`](Self::icon), hotspot at its centre. Precise: the precise crosshair.
/// 3. While [`painting`](Self::painting) with [`BrushCursorOptions::show_only_crosshair_while_painting`]: the
///    precise crosshair.
/// 4. A tip wider on screen than [`BrushCursorOptions::max_outline`]: the precise crosshair. Normal Brush Tip and a
///    [`Pixels`](BrushTipOutline::Pixels) tip read the tip's diameter, Full Size Brush Tip the width of the outline it
///    draws. The view's zoom and pixel aspect count, its rotation does not; the [`pose`](Self::pose) is not read.
/// 5. A [`Pixels`](BrushTipOutline::Pixels) tip: a cell narrower than [`PaintedCursor::SMALL_TIP`] on screen shows as a
///    small tip around the cell (the disc inside it when `round`, at least a
///    [`SMALL_TIP_DOT`](PaintedCursor::SMALL_TIP_DOT) dot), with arms clear of its farthest point from the pointer (the
///    crosshair while the pass has no pointer); a wider one the hidden pointer (the tool shows [`tip_cell`](Self::tip_cell)), or the crosshair
///    when [`centre`](Self::centre) is on.
/// 6. Otherwise Normal Brush Tip draws the 50 % outline (`normal_radius`, the `normal` rings), Full Size Brush Tip
///    the full reach (`full_radius`, the `full` rings), mapped through the [`pose`](Self::pose) and then the view
///    (zoom, rotation, flip, pixel aspect). A round tip under an upright pose and an isotropic view is a circle;
///    under a skewed pose or a pixel aspect it is an outline ellipse with the mapped axes' lengths; traced rings are
///    an outline. With [`inner_ring`](Self::inner_ring) a second ring is added. Either is drawn at
///    [`BrushCursorOptions::outline_weight`].
/// 7. A circle or an outline narrower than [`PaintedCursor::SMALL_TIP`] across (its farthest point nearer than half
///    that to the hotspot) of a tip whose diameter on screen is also under it: a [`SmallTip`](PaintedCursor::SmallTip), the outline (at least a
///    [`SMALL_TIP_DOT`](PaintedCursor::SMALL_TIP_DOT) dot) inside four crosshair arms that leave it clear, as the
///    reference application shows a tip too small to read (photocraft#13602). A soft round tip, whose full reach lies
///    beyond its diameter, is one at exactly [`PaintedCursor::SMALL_TIP`] across too (photocraft#25432). Under Normal Brush
///    Tip a tip marked [`round_brush`](Self::round_brush) is one while its diameter is under 5 points on screen, hard or
///    soft (photocraft#28576). A non-finite outline: the crosshair.
///
/// A [`badge`](Self::badge) rides on whichever pointer rules 1 to 7 give: in the Standard icon's own slot, beside the
/// crosshair or a small tip, centred on the hotspot inside a circle or an outline; the hidden pointer of a pixel tip has none. A
/// circle or an outline draws its centre mark while [`centre`](Self::centre) is on. A circle, an outline and a small tip
/// take the colours of [`tone`](Self::tone); the crosshair and the icon keep theirs. NaN, infinite, negative and zero
/// sizes never panic and never give a non-finite ring: they count as 0 and fall to rule 7 as the least dot. Only outline
/// geometry that is not finite gives the crosshair.
#[derive(Clone, Debug)]
pub struct BrushCursor<'a> {
    tip: &'a BrushTip,
    pose: TipPose,
    centre: bool,
    painting: bool,
    icon: IconId,
    inner_ring: Option<f64>,
    round_brush: bool,
    badge: Option<CursorBadge>,
    tone: RingTone,
}

impl<'a> BrushCursor<'a> {
    /// The cursor of `tip`, upright, no centre mark, not painting, the Brush icon for Standard.
    pub fn new(tip: &'a BrushTip) -> Self {
        BrushCursor {
            tip,
            pose: TipPose::upright(),
            centre: false,
            painting: false,
            icon: BRUSH_ICON,
            inner_ring: None,
            round_brush: false,
            badge: None,
            tone: RingTone::Themed,
        }
    }

    /// The pen's pose this pass ([`TipPose::pen`]); default upright.
    #[must_use]
    pub fn pose(mut self, pose: TipPose) -> Self {
        self.pose = pose;
        self
    }

    /// Whether the circle or outline draws its centre mark and an aliased tip shows the crosshair rather than hiding
    /// the pointer: the app's rule (Show Crosshair in Brush Tip; Clone Stamp only while Alt is held; the Background
    /// Eraser always). Default off.
    #[must_use]
    pub fn centre(mut self, on: bool) -> Self {
        self.centre = on;
        self
    }

    /// Whether a stroke is being painted (for Show Only Crosshair While Painting). Default off.
    #[must_use]
    pub fn painting(mut self, on: bool) -> Self {
        self.painting = on;
        self
    }

    /// The tool's icon for the Standard painting cursor. Default the Brush icon.
    #[must_use]
    pub fn icon(mut self, icon: IconId) -> Self {
        self.icon = icon;
        self
    }

    /// A second ring at `radius` document units inside the outline, mapped like it (LightCraft's feather core).
    #[must_use]
    pub fn inner_ring(mut self, radius: f64) -> Self {
        self.inner_ring = Some(radius);
        self
    }

    /// Whether the tip is a plain round brush, not a [`Round`](BrushTipOutline::Round) outline standing in for a shaped
    /// tip: Normal Brush Tip then shows it inside the small tip's arms while its diameter is under 5 points on screen.
    /// Default off, which keeps the limit at [`PaintedCursor::SMALL_TIP`].
    #[must_use]
    pub fn round_brush(mut self, on: bool) -> Self {
        self.round_brush = on;
        self
    }

    /// A mark on the pointer: the + or - of the selection mode. Default none.
    #[must_use]
    pub fn badge(mut self, badge: Option<CursorBadge>) -> Self {
        self.badge = badge;
        self
    }

    /// The colours of the circle, the outline or the small tip: black or white by what lies under the pointer, as the
    /// app samples it. Default the theme's.
    #[must_use]
    pub fn tone(mut self, tone: RingTone) -> Self {
        self.tone = tone;
        self
    }

    /// The pointer for this pass, by the rules above. Caps Lock is the pass's toggle state, and the pass's pointer places
    /// a small pixel cell.
    pub fn cursor(&self, cx: &ToolContext<'_>, options: &BrushCursorOptions, view: &CanvasView) -> Cursor {
        Cursor::Painted(self.painted(options, view, cx.caps_lock, cx.pointer.as_ref().map(|pointer| pointer.pos)))
    }

    /// The crosshair that stands in for an outline too small to read (rules 5 and 7).
    fn crosshair(&self) -> PaintedCursor {
        match self.badge {
            Some(badge) => PaintedCursor::badged(CursorIcon::Crosshair, badge),
            None => PaintedCursor::Crosshair,
        }
    }

    /// The precise crosshair of rules 1 to 4; a badged pointer keeps the badged crosshair, which has the badge's slot.
    fn precise(&self) -> PaintedCursor {
        match self.badge {
            Some(_) => self.crosshair(),
            None => PaintedCursor::PreciseCrosshair,
        }
    }

    /// The width rule 4 reads, in screen points: the tip's diameter, or with `full` the outline's own footprint. Traced
    /// rings are drawn about the pointer without recentring, so theirs is the larger side of the points' bounds, not
    /// twice the farthest point. Every arm reads the view's zoom, flip and pixel aspect (the longer of the two document
    /// axes as drawn) and none its rotation. 0 for one that is not finite, which rule 7 handles.
    fn screen_width(&self, full: bool, view: &CanvasView) -> f32 {
        let diameter = sanitize(self.tip.diameter);
        // A length along each document axis, the longer as drawn: a pixel aspect stretches only one of them.
        let across = |length: f64| view.map_vec(DocVec::new(length, 0.0)).length().max(view.map_vec(DocVec::new(0.0, length)).length());
        let width = match &self.tip.outline {
            BrushTipOutline::Round { full_radius, .. } if full => across(2.0 * sanitize(*full_radius)),
            BrushTipOutline::Traced { full: widest, .. } if full => {
                // Measured level, so turning the canvas does not change the width.
                let level = view.level(Point::ZERO);
                let [x, y] = [DocVec::new(1.0, 0.0), DocVec::new(0.0, 1.0)].map(|axis| level.map_vec(axis * (diameter / 2.0)));
                let mut bounds = Rect::NOTHING;
                for p in widest.rings().iter().flatten() {
                    bounds.extend_with((x * p[0] + y * p[1]).to_pos2());
                }
                bounds.width().max(bounds.height())
            }
            _ => across(diameter),
        };
        if width.is_finite() { width } else { NO_LENGTH }
    }

    /// The pointer by the rules above; `at` is the pointer on screen, which places a small pixel cell around it.
    fn painted(&self, options: &BrushCursorOptions, view: &CanvasView, caps_lock: bool, at: Option<Pos2>) -> PaintedCursor {
        // Rules 1 and 2.
        let swap = caps_lock && options.caps_lock_precise;
        let painting = match options.painting {
            PaintingCursor::Precise if swap => PaintingCursor::NormalBrushTip,
            _ if swap => return self.precise(),
            painting => painting,
        };
        match painting {
            PaintingCursor::Precise => return self.precise(),
            PaintingCursor::Standard => return PaintedCursor::tool(self.icon.clone(), (Vec2::X + Vec2::Y) * (ICON_BOX / 2.0), self.badge),
            PaintingCursor::NormalBrushTip | PaintingCursor::FullSizeBrushTip => {}
        }
        // Rule 3.
        if self.painting && options.show_only_crosshair_while_painting {
            return self.precise();
        }
        let full = painting == PaintingCursor::FullSizeBrushTip;
        // Rule 4.
        if options.max_outline.is_some_and(|widest| self.screen_width(full, view) > widest) {
            return self.precise();
        }
        // Rule 6.
        let unit = sanitize(self.tip.diameter) / 2.0;
        let axes_for = |radius: f64| [self.pose.x_axis, self.pose.y_axis].map(|axis| view.map_vec(axis * radius));
        let unit_axes = axes_for(unit);
        let (rings, round) = match &self.tip.outline {
            BrushTipOutline::Round { normal_radius, full_radius } => {
                let axes = axes_for(sanitize(if full { *full_radius } else { *normal_radius }));
                (vec![ellipse(Pos2::ZERO, axes)], Some(axes))
            }
            BrushTipOutline::Traced { normal, full: widest } => {
                let rings = if full { widest } else { normal };
                let mapped: Vec<Vec<Pos2>> =
                    rings.rings().iter().map(|ring| ring.iter().map(|p| (unit_axes[0] * p[0] + unit_axes[1] * p[1]).to_pos2()).collect()).collect();
                (mapped, None)
            }
            // Rule 5. A cell that is not finite shows the crosshair.
            BrushTipOutline::Pixels { cell, round } => {
                let corners = view.quad(*cell);
                if !corners.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
                    return self.crosshair();
                }
                let (min, max) = corners.iter().fold((corners[0], corners[0]), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
                let side = (max.x - min.x).min(max.y - min.y);
                if side < PaintedCursor::SMALL_TIP {
                    // The cell is snapped to the pixel grid and can sit off the pointer: the arms clear its farthest
                    // corner.
                    // A round cell is the disc inside its corners, as the tool draws it.
                    let Some(at) = at.filter(|at| at.x.is_finite() && at.y.is_finite()) else { return self.crosshair() };
                    let ring: Vec<Pos2> = if *round {
                        let centre = Pos2::ZERO + (corners[0] + (corners[2] - corners[0]) / 2.0 - at);
                        ellipse(centre, [(corners[1] - corners[0]) / 2.0, (corners[3] - corners[0]) / 2.0])
                    } else {
                        corners.iter().map(|p| Pos2::ZERO + (*p - at)).collect()
                    };
                    let extent = ring.iter().fold(NO_LENGTH, |farthest, p| farthest.max(p.to_vec2().length()));
                    return small_tip(vec![ring], extent).weighted(options.outline_weight).marked(false, self.badge).toned(self.tone);
                }
                return if self.centre { self.crosshair() } else { PaintedCursor::Hidden };
            }
        };
        // Rule 7, also for a non-finite outline.
        let extent = match round {
            Some(axes) => semi_major(axes),
            None => rings.iter().flatten().fold(NO_LENGTH, |farthest, p| farthest.max(p.to_vec2().length())),
        };
        let finite = rings.iter().flatten().all(|p| p.x.is_finite() && p.y.is_finite());
        if !finite || !extent.is_finite() {
            return self.crosshair();
        }
        // An outline with nothing to draw (no ring of two points or more) still shows the least dot.
        if !rings.iter().any(|ring| ring.len() >= 2) {
            return small_tip(Vec::new(), NO_LENGTH).weighted(options.outline_weight).marked(false, self.badge).toned(self.tone);
        }
        // The tip's own size decides, not only the ring: a soft tip's Normal ring lies well inside a tip that is
        // readable on screen.
        let nominal = semi_major(unit_axes);
        let reach = extent.max(nominal);
        let limit = PaintedCursor::SMALL_TIP / 2.0;
        // The reference application shows a soft tip exactly at the limit small as well; a hard tip there under Full Size
        // Brush Tip and shaped tips were not measured and keep their outline.
        let soft = matches!(&self.tip.outline, BrushTipOutline::Round { full_radius, .. } if sanitize(*full_radius) > unit);
        let small_round = self.round_brush && !full && round.is_some() && nominal < SMALL_ROUND_BRUSH / 2.0 - SMALL_TIP_TOLERANCE;
        let small = small_round || reach < limit || (soft && reach <= limit + SMALL_TIP_TOLERANCE);
        if small || extent <= NO_LENGTH {
            return small_tip(rings, extent).weighted(options.outline_weight).marked(false, self.badge).toned(self.tone);
        }
        let mut rings = rings;
        if let Some(radius) = self.inner_ring {
            let inner = ellipse(Pos2::ZERO, axes_for(sanitize(radius)));
            if inner.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
                if let Some(axes) = round {
                    rings = vec![ellipse(Pos2::ZERO, axes), inner];
                } else {
                    rings.push(inner);
                }
            }
        } else if let Some([x, y]) = round {
            // A round tip stays a plain circle while the mapped axes are equal and square.
            let anisotropic = (x.length_sq() - y.length_sq()).abs() > ISOTROPY_TOLERANCE || x.dot(y).abs() > ISOTROPY_TOLERANCE;
            if !anisotropic {
                return PaintedCursor::circle(x.length()).weighted(options.outline_weight).marked(self.centre, self.badge).toned(self.tone);
            }
        }
        PaintedCursor::outline(rings).weighted(options.outline_weight).marked(self.centre, self.badge).toned(self.tone)
    }

    /// The aliased tip's cell as a canvas control, for the tool to show beside the hidden pointer; `None` for another
    /// outline.
    pub fn tip_cell(&self) -> Option<TipCell> {
        match &self.tip.outline {
            BrushTipOutline::Pixels { cell, round } => Some(TipCell::new(*cell, *round)),
            _ => None,
        }
    }
}

/// The small tip of `rings`, whose farthest point lies `extent` points from the pointer: rings smaller than the least dot
/// grow to it about the pointer, and none (a zero tip) are the dot.
fn small_tip(rings: Vec<Vec<Pos2>>, extent: f32) -> PaintedCursor {
    let dot = PaintedCursor::SMALL_TIP_DOT;
    if extent <= NO_LENGTH {
        return PaintedCursor::small_tip(vec![ellipse(Pos2::ZERO, [Vec2::X * dot, Vec2::Y * dot])], dot);
    }
    if extent >= dot {
        return PaintedCursor::small_tip(rings, extent);
    }
    let grow = dot / extent;
    let rings = rings.into_iter().map(|ring| ring.into_iter().map(|p| Pos2::ZERO + p.to_vec2() * grow).collect()).collect();
    PaintedCursor::small_tip(rings, dot)
}

/// `v` if it is a finite size, else 0; negative sizes count as 0.
fn sanitize(v: f64) -> f64 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

/// The farthest distance from the centre of the ellipse with semi-axis vectors `axes`.
fn semi_major([x, y]: [Vec2; 2]) -> f32 {
    let (a, b, d) = (x.length_sq(), y.length_sq(), x.dot(y));
    ((a + b) / 2.0 + (((a - b) / 2.0).powi(2) + d * d).sqrt()).sqrt()
}

/// The screen rect of `cell` through `view` on the pixel grid of `pixels_per_point`; `None` for a cell that is not
/// finite. A `pixels_per_point` that is not finite and positive counts as 1.
fn snapped_cell(view: &CanvasView, cell: DocRect, pixels_per_point: f32) -> Option<Rect> {
    if ![cell.x0, cell.y0, cell.x1, cell.y1].iter().all(|v| v.is_finite()) {
        return None;
    }
    let ppp = if pixels_per_point.is_finite() && pixels_per_point > 0.0 { pixels_per_point } else { 1.0 };
    let snap = |v: f32| (v * ppp).round() / ppp;
    let corners = view.quad(cell);
    let bounds = corners.iter().skip(1).fold(Rect::from_min_max(corners[0], corners[0]), |r, p| r.union(Rect::from_min_max(*p, *p)));
    Some(Rect::from_min_max(Pos2::new(snap(bounds.min.x), snap(bounds.min.y)), Pos2::new(snap(bounds.max.x), snap(bounds.max.y))))
}

/// The style of the pixel cell.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[style(closed = "the cell is a pixel of the document, outlined where the view puts it")]
#[non_exhaustive]
pub struct TipCellStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    metrics: Metrics,
}

/// An aliased tip's whole-pixel cell on the pixel grid, outlined as a square or a disc: what a pencil shows under the
/// hidden pointer. Shown at the canvas rect, in a canvas given a view.
#[derive(crate::contract::Component)]
#[component(canvas_control, content_painter)]
pub struct TipCell {
    #[common]
    common: Common,
    cell: DocRect,
    round: bool,
}

impl TipCell {
    /// The cell `cell` in document units, a disc when `round`.
    pub fn new(cell: DocRect, round: bool) -> Self {
        TipCell { common: Common::new(), cell, round }
    }
}

impl Component for TipCell {
    const ROLE: Role = Role::GROUP;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    const SHOWS_LABEL: bool = false;
    type Style = TipCellStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: TipCellStyleKey) -> TipCellStyle {
        TipCellStyle::default()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let Some(rect) = snapped_cell(&space.view, self.cell, space.pixels_per_point) else { return };
        let painter = ui.content_painter(cx);
        let shape = if self.round { PaintShape::Circle(rect.center(), rect.width() / 2.0) } else { PaintShape::Rect(rect, CornerRadius::ZERO) };
        painter.outline(&shape);
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.role(Role::None);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
