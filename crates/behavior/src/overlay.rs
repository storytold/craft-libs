//! `place`: where an overlay of a given content size goes around its anchor.
//!
//! The function is pure. The overlay host resolves the anchor to a screen-space rect and reads the content size
//! from layout memory before it calls.

use emath::{Pos2, Rect, Vec2};

/// The side of the anchor an overlay prefers. `Start` and `End` follow the reading direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Side {
    /// Under the anchor.
    Below,
    /// Over the anchor.
    Above,
    /// Before the anchor in reading order: left under LTR, right under RTL.
    Start,
    /// After the anchor in reading order.
    End,
}

impl Side {
    const fn flipped(self) -> Side {
        match self {
            Side::Below => Side::Above,
            Side::Above => Side::Below,
            Side::Start => Side::End,
            Side::End => Side::Start,
        }
    }

    const fn vertical(self) -> bool {
        matches!(self, Side::Below | Side::Above)
    }
}

/// How the overlay lines up with the anchor along the edge it hangs from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Align {
    /// Reading start (top for a side placement).
    Start,
    /// Centred on the anchor.
    Center,
    /// Reading end (bottom for a side placement).
    End,
}

/// The narrowest an overlay may be.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[non_exhaustive]
pub enum MinWidth {
    /// The content decides.
    #[default]
    None,
    /// At least as wide as the anchor, when it hangs below or above it.
    Anchor,
    /// At least this many points.
    Points(f32),
}

impl MinWidth {
    /// The width in points, given the anchor's width and the side the overlay takes: beside its anchor (`Start`,
    /// `End`) an overlay shares no horizontal edge with it, so `Anchor` asks for nothing there.
    pub fn points(self, anchor_width: f32, side: Side) -> f32 {
        match self {
            MinWidth::None => 0.0,
            MinWidth::Anchor if side.vertical() => anchor_width,
            MinWidth::Anchor => 0.0,
            MinWidth::Points(points) => finite(points).max(0.0),
        }
    }
}

/// What `place` reads.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PlaceRequest {
    /// The anchor in screen space.
    pub anchor: Rect,
    /// The content size.
    pub size: Vec2,
    /// The preferred side.
    pub side: Side,
    /// The alignment along the anchor's edge.
    pub align: Align,
    /// The reading direction.
    pub rtl: bool,
    /// The space between anchor and overlay.
    pub gap: f32,
    /// The narrowest the overlay may be.
    pub min_width: MinWidth,
    /// The room the overlay must stay inside: the viewport's safe rect.
    pub bounds: Rect,
    /// The side the overlay had when it opened; it keeps that side while open instead of flipping.
    pub kept: Option<Side>,
    /// Beside the anchor, the overlay lines up with the anchor's other end when it runs past the bounds from the
    /// aligned end and fits from the other, instead of sliding: a submenu of a low row opens upward.
    pub flips_across: bool,
    /// Below or above the anchor, an overlay that fits on neither side but fits the bounds keeps its height and slides
    /// over the anchor from the preferred side; only one taller than the bounds is capped. For a context menu, whose
    /// anchor is a point or a row.
    pub covers_anchor: bool,
    /// After side, alignment and the bounds clamp, the overlay shifts by this and clamps again.
    pub offset: Vec2,
    /// When the shifted overlay would cover this rect, the unshifted one wins.
    pub clear: Option<Rect>,
    /// A rect at the anchor the overlay stands off, as if the anchor reached to the rect's end on the axis the overlay
    /// hangs along: the mouse pointer over a control, for a tooltip. An overlay that would not cover the rect stays where
    /// it is, and so does one that would lose size by standing off it.
    pub avoid: Option<Rect>,
}

impl PlaceRequest {
    /// A request for `size` around `anchor` inside `bounds`: below, aligned to the start, no gap, free width.
    pub const fn new(anchor: Rect, size: Vec2, bounds: Rect) -> Self {
        PlaceRequest {
            anchor,
            size,
            side: Side::Below,
            align: Align::Start,
            rtl: false,
            gap: 0.0,
            min_width: MinWidth::None,
            bounds,
            kept: None,
            flips_across: false,
            covers_anchor: false,
            offset: Vec2::ZERO,
            clear: None,
            avoid: None,
        }
    }

    /// Sets the content size.
    pub const fn size(mut self, size: Vec2) -> Self {
        self.size = size;
        self
    }

    /// Sets the preferred side.
    pub const fn side(mut self, side: Side) -> Self {
        self.side = side;
        self
    }

    /// Sets the alignment.
    pub const fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    /// Sets the reading direction.
    pub const fn rtl(mut self, rtl: bool) -> Self {
        self.rtl = rtl;
        self
    }

    /// Sets the gap.
    pub const fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    /// Sets the narrowest width.
    pub const fn min_width(mut self, min_width: MinWidth) -> Self {
        self.min_width = min_width;
        self
    }

    /// Keeps `side` instead of flipping.
    pub const fn kept(mut self, side: Option<Side>) -> Self {
        self.kept = side;
        self
    }

    /// Shifts the overlay by `by` after it is placed and clamped.
    pub const fn offset(mut self, by: Vec2) -> Self {
        self.offset = by;
        self
    }

    /// Keeps the unshifted place when the shifted overlay would cover `rect`.
    pub const fn clear(mut self, rect: Option<Rect>) -> Self {
        self.clear = rect;
        self
    }

    /// Stands off `rect` where the overlay would cover it, without losing size.
    pub const fn avoid(mut self, rect: Option<Rect>) -> Self {
        self.avoid = rect;
        self
    }

    /// Lines up with the anchor's other end, beside it, when that fits and the aligned end does not.
    pub const fn flips_across(mut self, on: bool) -> Self {
        self.flips_across = on;
        self
    }

    /// Below or above the anchor, slides over the anchor when the overlay fits neither side but fits the bounds.
    pub const fn covers_anchor(mut self, on: bool) -> Self {
        self.covers_anchor = on;
        self
    }

    /// The request for an overlay of `size` that has no width beside its anchor: below it, or above it. Vertical
    /// placement keeps the opening row out of the submenu's click targets.
    const fn below_or_above(self, size: Vec2) -> Self {
        let offset = Vec2::new(self.offset.x, 0.0);
        self.side(Side::Below).kept(None).size(size).min_width(MinWidth::None).covers_anchor(false).offset(offset)
    }
}

/// Where `place` put the overlay.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Placement {
    /// The physical rect, left-top first.
    pub rect: Rect,
    /// The side of the anchor where the overlay was placed.
    pub side: Side,
    /// The size the overlay was given. `rect` can measure slightly off it, as its corners round where they are.
    pub size: Vec2,
    /// The rect the overlay hangs from: the request's anchor, reaching out to `avoid` when the overlay stands off it.
    pub anchor: Rect,
}

fn finite(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

fn clean(rect: Rect) -> Rect {
    let (min, max) = (Pos2::new(finite(rect.min.x), finite(rect.min.y)), Pos2::new(finite(rect.max.x), finite(rect.max.y)));
    Rect::from_min_max(min, max.max(min))
}

/// The room on `side` of `anchor` inside `bounds`, after the gap.
fn room(anchor: Rect, bounds: Rect, side: Side, rtl: bool, gap: f32) -> f32 {
    let left = match (side, rtl) {
        (Side::Start, false) | (Side::End, true) => Some(true),
        (Side::Start, true) | (Side::End, false) => Some(false),
        _ => None,
    };
    match (side, left) {
        (Side::Below, _) => bounds.bottom() - anchor.bottom() - gap,
        (Side::Above, _) => anchor.top() - bounds.top() - gap,
        (_, Some(true)) => anchor.left() - bounds.left() - gap,
        (_, _) => bounds.right() - anchor.right() - gap,
    }
}

/// Places an overlay: the preferred side unless the other has more room and the content does not fit, shifted to
/// stay inside the bounds, its height (or width, beside the anchor) capped to the room. Below or above the anchor, a
/// request that covers its anchor and fits neither side keeps the preferred side and its height up to the bounds' and
/// slides over the anchor. Beside the anchor, a request that flips across lines up with the anchor's other end when it
/// runs past the bounds from the aligned end and fits from the other. The rect is then shifted by the request's
/// `offset` and clamped again, unless the shifted rect would cover `clear`, in which case the unshifted one stays. A rect
/// that would cover `avoid` is placed again off it, on the other side of the anchor when only that side is whole and
/// clear of `avoid`; a request that keeps its side does not change it. The rect is always finite and inside the bounds.
pub fn place(request: &PlaceRequest) -> Placement {
    place_with_horizontal_fallback(request, false)
}

/// An overlap no deeper than this is two edges that meet, rounded.
const TOUCHING: f32 = 0.01;

/// Places an overlay with an optional fallback when neither horizontal side fits its content width.
/// A side-mounted overlay can then use the viewport width by opening below or above the anchor.
pub fn place_with_horizontal_fallback(request: &PlaceRequest, allow_fallback: bool) -> Placement {
    let placed = place_at_anchor(request, allow_fallback);
    let covers = |avoid: Rect, rect: Rect| avoid.intersect(rect).size().min_elem() > TOUCHING;
    let Some(avoid) = request.avoid.map(clean).filter(|avoid| covers(*avoid, placed.rect)) else { return placed };
    // The anchor grows along the axis the overlay hangs on only, so the overlay keeps its alignment to the anchor.
    let anchor = clean(request.anchor);
    let grown = |side: Side| {
        let reach = anchor.union(avoid);
        if side.vertical() {
            Rect::from_x_y_ranges(anchor.x_range(), reach.y_range())
        } else {
            Rect::from_x_y_ranges(reach.x_range(), anchor.y_range())
        }
    };
    let clears = |off: &Placement| off.size.x >= placed.size.x && off.size.y >= placed.size.y && !covers(avoid, off.rect);
    // A kept side the overlay has without the rect is not given up for it.
    let allow_fallback = allow_fallback && request.kept.is_none_or(|kept| kept != placed.side);
    let mut request = PlaceRequest { anchor: grown(placed.side), ..*request };
    let mut off = place_at_anchor(&request, allow_fallback);
    // Past the rect neither side of the anchor had the width, so the overlay hangs below or above both, lined up with
    // the anchor alone.
    if off.side.vertical() && !placed.side.vertical() {
        request = PlaceRequest { anchor: grown(off.side), ..request.below_or_above(placed.size) };
        off = place_at_anchor(&request, false);
    }
    if clears(&off) {
        return off;
    }
    // An offset toward the anchor carries the overlay back over the rect on one side and away from it on the other.
    if request.kept.is_none() {
        let across = place_at_anchor(&request.kept(Some(off.side.flipped())), false);
        if clears(&across) {
            return across;
        }
    }
    placed
}

/// [`place_with_horizontal_fallback`] by the anchor alone, whatever the request avoids.
fn place_at_anchor(request: &PlaceRequest, allow_fallback: bool) -> Placement {
    let anchor = clean(request.anchor);
    let bounds = clean(request.bounds);
    let gap = finite(request.gap).max(0.0);
    let min_width = request.min_width.points(anchor.width(), request.kept.unwrap_or(request.side));
    let wanted = Vec2::new(finite(request.size.x).max(min_width).max(0.0), finite(request.size.y).max(0.0));
    let rtl = request.rtl;
    let vertical = request.side.vertical();
    let need = if vertical { wanted.y } else { wanted.x };
    let preferred = room(anchor, bounds, request.side, rtl, gap);
    let other = room(anchor, bounds, request.side.flipped(), rtl, gap);
    let covers_vertically = request.covers_anchor && vertical;
    let side = match request.kept {
        Some(kept) => kept,
        None if preferred >= need || preferred >= other => request.side,
        None if covers_vertically && other < need => request.side,
        None => request.side.flipped(),
    };
    let available_on_side = room(anchor, bounds, side, rtl, gap).max(0.0);
    if allow_fallback && !side.vertical() {
        let across = room(anchor, bounds, side.flipped(), rtl, gap);
        if available_on_side.max(across) < wanted.x.min(bounds.width()) {
            return place_at_anchor(&request.below_or_above(wanted), false);
        }
    }
    let available = if covers_vertically && side.vertical() { bounds.height() } else { available_on_side };
    let size = if side.vertical() {
        Vec2::new(wanted.x.min(bounds.width()), wanted.y.min(available).min(bounds.height()))
    } else {
        Vec2::new(wanted.x.min(available).min(bounds.width()), wanted.y.min(bounds.height()))
    };
    let aligned_x = |align: Align| match (align, rtl) {
        (Align::Start, false) | (Align::End, true) => anchor.left(),
        (Align::Start, true) | (Align::End, false) => anchor.right() - size.x,
        (Align::Center, _) => anchor.center().x - size.x / 2.0,
    };
    // Below or above the anchor, an overlay that runs past the bounds from the end it aligns to lines up with the
    // anchor's other end when it fits there, rather than sliding back over the anchor: a context menu at the pointer
    // near the window's right edge opens to the pointer's left, so the pointer rests on none of its rows.
    let inside = |x: f32| x >= bounds.left() && x + size.x <= bounds.right();
    let across_x = |align: Align| {
        let x = aligned_x(align);
        let other = match align {
            Align::Start => Align::End,
            Align::End => Align::Start,
            Align::Center => return x,
        };
        if inside(x) || !inside(aligned_x(other)) { x } else { aligned_x(other) }
    };
    // Beside the anchor, an overlay that flips across and runs past the bounds from the edge it aligns to opens the
    // other way when it fits there: a tall submenu of a low row opens upward, its bottom level with the row's.
    let fits = |end: bool| !request.flips_across || end;
    let (down, up) = (fits(anchor.top() + size.y <= bounds.bottom()), fits(anchor.bottom() - size.y >= bounds.top()));
    let across_y = match request.align {
        Align::Start if down || !up => anchor.top(),
        Align::Center => anchor.center().y - size.y / 2.0,
        Align::End if up || !down => anchor.bottom() - size.y,
        Align::Start => anchor.bottom() - size.y,
        Align::End => anchor.top(),
    };
    let min = match (side, rtl) {
        (Side::Below, _) => Pos2::new(across_x(request.align), anchor.bottom() + gap),
        (Side::Above, _) => Pos2::new(across_x(request.align), anchor.top() - gap - size.y),
        (Side::Start, false) | (Side::End, true) => Pos2::new(anchor.left() - gap - size.x, across_y),
        (Side::Start, true) | (Side::End, false) => Pos2::new(anchor.right() + gap, across_y),
    };
    let max_min = Pos2::new((bounds.right() - size.x).max(bounds.left()), (bounds.bottom() - size.y).max(bounds.top()));
    let keep = |min: Pos2| Pos2::new(min.x.clamp(bounds.left(), max_min.x), min.y.clamp(bounds.top(), max_min.y));
    let min = keep(min);
    let shifted = keep(min + Vec2::new(finite(request.offset.x), finite(request.offset.y)));
    let hides_clear = request.clear.map(clean).is_some_and(|clear| clear.intersects(Rect::from_min_size(shifted, size)));
    let min = if hides_clear { min } else { shifted };
    Placement { rect: Rect::from_min_size(min, size), side, size, anchor }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
    }

    const BOUNDS: Rect = Rect { min: Pos2::new(0.0, 0.0), max: Pos2::new(800.0, 600.0) };

    #[test]
    fn beside_a_low_anchor_a_tall_overlay_that_flips_across_opens_upward_and_one_taller_than_both_ways_slides() {
        let row = rect(100.0, 500.0, 200.0, 24.0);
        let request = PlaceRequest::new(row, Vec2::new(150.0, 300.0), BOUNDS).side(Side::End).flips_across(true);
        let placed = place(&request).rect;
        assert_eq!(placed.bottom(), row.bottom(), "opens upward from the row's bottom: {placed:?}");
        assert_eq!(place(&request.flips_across(false)).rect.bottom(), BOUNDS.bottom(), "one that does not flip slides up");
        let fits_down = place(&PlaceRequest { anchor: rect(100.0, 100.0, 200.0, 24.0), ..request }).rect;
        assert_eq!(fits_down.top(), 100.0, "hangs down from the row while it fits");
        let mid = rect(100.0, 250.0, 200.0, 24.0);
        let neither = place(&PlaceRequest { anchor: mid, ..request }.size(Vec2::new(150.0, 400.0))).rect;
        assert_eq!(neither.bottom(), BOUNDS.bottom(), "fits neither way: slides up to stay inside");
    }

    /// A menu at a point near the right edge opens to the point's left, its end at the point, so the pointer rests on
    /// none of its rows; one that fits neither way still slides inside.
    #[test]
    fn below_a_point_near_the_end_edge_an_overlay_opens_back_from_the_point() {
        let point = rect(750.0, 100.0, 0.0, 0.0);
        let placed = place(&PlaceRequest::new(point, Vec2::new(200.0, 80.0), BOUNDS).side(Side::Below)).rect;
        assert!(placed.right() <= point.left(), "ends at the point, not past it: {placed:?}");
        let far = place(&PlaceRequest::new(point, Vec2::new(200.0, 80.0), BOUNDS).side(Side::Below).rtl(true)).rect;
        assert!(far.right() <= point.right(), "right to left it opens back from the point as it starts: {far:?}");
        let wide = place(&PlaceRequest::new(rect(100.0, 100.0, 0.0, 0.0), Vec2::new(760.0, 80.0), BOUNDS).side(Side::Below)).rect;
        assert!(BOUNDS.contains_rect(wide), "fits neither way: slides inside: {wide:?}");
        let room = place(&PlaceRequest::new(rect(100.0, 100.0, 0.0, 0.0), Vec2::new(200.0, 80.0), BOUNDS).side(Side::Below)).rect;
        assert_eq!(room.left(), 100.0, "with room it starts at the point: {room:?}");
    }

    #[test]
    fn an_overlay_with_no_room_on_its_side_opens_on_the_other() {
        let size = Vec2::new(200.0, 80.0);
        let low = rect(300.0, 540.0, 100.0, 30.0);
        let placed = place(&PlaceRequest::new(low, size, BOUNDS).side(Side::Below).gap(4.0));
        assert_eq!(placed.side, Side::Above, "no room below the anchor: {placed:?}");
        assert!(placed.rect.bottom() <= low.top(), "above the anchor: {placed:?}");
        assert!(BOUNDS.contains_rect(placed.rect), "{placed:?}");
        let high = rect(300.0, 100.0, 100.0, 30.0);
        let placed = place(&PlaceRequest::new(high, size, BOUNDS).side(Side::Below).gap(4.0));
        assert_eq!(placed.side, Side::Below, "room below: {placed:?}");
        assert!(placed.rect.top() >= high.bottom(), "below the anchor: {placed:?}");
    }

    #[test]
    fn a_menu_that_covers_its_anchor_and_fits_neither_side_keeps_its_height_and_slides_over_the_anchor() {
        let point = rect(300.0, 400.0, 0.0, 0.0);
        let request = PlaceRequest::new(point, Vec2::new(200.0, 450.0), BOUNDS).covers_anchor(true);
        let placed = place(&request).rect;
        assert_eq!(placed.height(), 450.0, "fits the bounds: its whole height");
        assert!(BOUNDS.contains_rect(placed) && placed.top() < point.top(), "slides up over the point: {placed:?}");
        assert_eq!(place(&request.size(Vec2::new(200.0, 700.0))).rect.height(), BOUNDS.height(), "taller than the bounds: capped");
        let above = place(&request.size(Vec2::new(200.0, 350.0)));
        assert!(above.side == Side::Above && above.rect.bottom() == point.top(), "fits above: opens above the point: {above:?}");
        let without = place(&request.covers_anchor(false));
        assert!(without.side == Side::Above && without.rect.height() < 450.0, "without it: capped to the larger side: {without:?}");
    }

    #[test]
    fn a_submenu_with_no_horizontal_room_opens_clear_of_its_anchor() {
        let anchor = rect(0.0, 100.0, BOUNDS.width(), 24.0);
        let size = Vec2::new(200.0, 100.0);
        let beside = PlaceRequest::new(anchor, size, BOUNDS).side(Side::End);

        assert_eq!(place(&beside.covers_anchor(true)).rect.width(), 0.0, "vertical overlap does not change side placement");
        for rtl in [false, true] {
            let placed = place_with_horizontal_fallback(&beside.rtl(rtl), true).rect;
            assert_eq!(placed.size(), size, "the submenu keeps its content size: {placed:?}");
            assert!(BOUNDS.contains_rect(placed), "the submenu stays within the viewport: {placed:?}");
            assert!(placed.top() >= anchor.bottom(), "the submenu must leave its opener clear: {placed:?}");
        }
    }

    #[test]
    fn a_kept_horizontal_side_can_fall_back_from_a_vertical_preference() {
        let anchor = rect(0.0, 500.0, BOUNDS.width(), 24.0);
        let size = Vec2::new(200.0, 100.0);
        let request = PlaceRequest::new(anchor, size, BOUNDS).min_width(MinWidth::Anchor).kept(Some(Side::Start));

        assert_eq!(place(&request).rect.width(), 0.0);
        let placed = place_with_horizontal_fallback(&request, true);
        assert_eq!(placed.rect.size(), size);
        assert_eq!(placed.side, Side::Above);
        assert!(placed.rect.bottom() <= anchor.top());
    }

    #[test]
    fn a_submenu_uses_the_window_width_when_the_room_beside_it_is_too_narrow() {
        let anchor = rect(10.0, 100.0, 770.0, 24.0);
        let size = Vec2::new(200.0, 100.0);
        let request = PlaceRequest::new(anchor, size, BOUNDS).side(Side::End);
        assert_eq!(place(&request).rect.width(), 20.0);
        assert_eq!(place_with_horizontal_fallback(&request, true).rect.size(), size);

        let fits_beside = request.size(Vec2::new(20.0, size.y));
        assert_eq!(place_with_horizontal_fallback(&fits_beside, true), place(&fits_beside));
    }

    #[test]
    fn a_kept_side_sizes_the_overlay_on_its_own_axis() {
        let anchor = rect(100.0, 100.0, 200.0, 24.0);
        let request = PlaceRequest::new(anchor, Vec2::new(250.0, 300.0), BOUNDS).side(Side::Below).kept(Some(Side::Start));
        let placed = place(&request);
        assert_eq!(placed.side, Side::Start);
        assert_eq!(placed.rect.width(), anchor.left() - BOUNDS.left());
        assert_eq!(placed.rect.height(), request.size.y);
    }

    #[test]
    fn an_overlay_at_least_as_wide_as_its_anchor_takes_that_width_below_it_but_not_beside_it() {
        let field = rect(100.0, 100.0, 300.0, 24.0);
        let request = PlaceRequest::new(field, Vec2::new(120.0, 200.0), BOUNDS).min_width(MinWidth::Anchor);
        assert_eq!(place(&request).rect.width(), 300.0, "below the field: the field's width");
        assert_eq!(place(&request.side(Side::End)).rect.width(), 120.0, "beside it: its own width");
    }

    #[test]
    fn an_offset_overlay_moves_unless_it_would_cover_its_clear_rect() {
        let request = PlaceRequest::new(rect(100.0, 100.0, 200.0, 24.0), Vec2::new(100.0, 40.0), BOUNDS);
        let home = place(&request).rect;
        assert_eq!(home.min, Pos2::new(100.0, 124.0), "below the anchor, aligned to its start");
        let by = Vec2::new(50.0, 30.0);
        let moved = request.offset(by);
        assert_eq!(place(&moved).rect.min, home.min + by, "shifted by the offset");
        let point = Rect::from_min_max(Pos2::new(160.0, 170.0), Pos2::new(160.0, 170.0));
        assert_eq!(place(&moved.clear(Some(point))).rect, home, "the shifted rect would cover the point: the unshifted one stays");
        let aside = rect(600.0, 500.0, 10.0, 10.0);
        assert_eq!(place(&moved.clear(Some(aside))).rect.min, home.min + by, "a clear rect off to the side changes nothing");
        let far = place(&request.offset(Vec2::new(10_000.0, 0.0))).rect;
        assert_eq!(far.right(), BOUNDS.right(), "the shifted rect is clamped inside the bounds");
    }

    #[test]
    fn an_overlay_stands_off_the_rect_it_avoids_on_the_axis_it_hangs_along() {
        let size = Vec2::new(200.0, 40.0);
        let icon = rect(300.0, 100.0, 24.0, 24.0);
        let pointer = rect(310.0, 118.0, 16.0, 22.0);
        let request = PlaceRequest::new(icon, size, BOUNDS);
        let home = place(&request).rect;
        assert!(home.intersects(pointer), "the fixture's pointer reaches over the overlay: {home:?}");
        let off = place(&request.avoid(Some(pointer))).rect;
        assert!(off.top() >= pointer.bottom() && off.left() == home.left(), "under the pointer, still at the anchor's start: {off:?}");

        let beside = request.side(Side::End);
        let edge = rect(316.0, 105.0, 16.0, 22.0);
        assert!(place(&beside).rect.intersects(edge), "beside the anchor the pointer reaches over it too");
        let off = place(&beside.avoid(Some(edge))).rect;
        assert!(off.left() >= edge.right() && off.top() == icon.top(), "past the pointer, still level with the anchor: {off:?}");

        let aside = rect(700.0, 118.0, 16.0, 22.0);
        assert_eq!(place(&request.avoid(Some(aside))).rect, home, "a rect the overlay does not reach moves nothing");
    }

    #[test]
    fn an_overlay_that_cannot_stand_off_a_rect_below_opens_above_and_loses_no_size() {
        let low = rect(300.0, 520.0, 24.0, 24.0);
        let pointer = rect(310.0, 540.0, 16.0, 22.0);
        let request = PlaceRequest::new(low, Vec2::new(200.0, 50.0), BOUNDS).avoid(Some(pointer));
        assert_eq!(place(&request.avoid(None)).side, Side::Below, "it fits below while nothing is in the way");
        let above = place(&request);
        assert!(above.side == Side::Above && above.rect.bottom() <= low.top(), "{above:?}");

        let tall = request.size(Vec2::new(200.0, 545.0));
        let row = PlaceRequest { anchor: rect(300.0, 20.0, 24.0, 24.0), avoid: Some(rect(310.0, 40.0, 16.0, 22.0)), ..tall };
        assert_eq!(place(&row), place(&row.avoid(None)), "whole on neither side off the rect: it stays where it is whole");
    }

    /// The same size measures shorter or taller from its corners at another place, which is no loss of size, and an edge
    /// that meets the rect within that rounding does not cover it.
    #[test]
    fn an_overlay_stands_off_a_rect_wherever_its_rounded_corners_lie() {
        let size = Vec2::new(120.4, 18.4);
        let pointer = |anchor: Rect, side: Side| match side {
            Side::Below => rect(anchor.left(), anchor.center().y, 16.0, 22.0),
            _ => rect(anchor.left(), anchor.center().y - 22.0, 16.0, 22.0),
        };
        let mut shorter = 0;
        // Bounds that start above the origin round an edge near it most: a window beside the main monitor's corner.
        for (step, start) in (0..400_u16).flat_map(|step| [(step, 0.0), (step, -200.0)]) {
            let bounds = BOUNDS.translate(Vec2::new(0.0, start));
            let anchor = rect(300.0, start + 75.0 + 0.35 * f32::from(step), 24.0, 20.0);
            for side in [Side::Below, Side::Above] {
                let request = PlaceRequest::new(anchor, size, bounds).side(side);
                let home = place(&request).rect;
                let avoid = pointer(anchor, side);
                let off = place(&request.avoid(Some(avoid)));
                let gap = if side == Side::Below { off.rect.top() - avoid.bottom() } else { avoid.top() - off.rect.bottom() };
                assert!(off.side == side && gap.abs() < 0.01, "{side:?} at {anchor:?}: {off:?} against {avoid:?}");
                assert_eq!(off.size, size, "{side:?} at {anchor:?}");
                shorter += usize::from(off.rect.height() < home.height());
            }
        }
        assert!(shorter > 0, "the fixture holds places where the moved overlay measures shorter");
    }

    #[test]
    fn an_overlay_whose_offset_carries_it_back_over_the_rect_opens_on_the_other_side() {
        let icon = rect(300.0, 100.0, 24.0, 24.0);
        let pointer = rect(310.0, 118.0, 16.0, 22.0);
        let request = PlaceRequest::new(icon, Vec2::new(200.0, 40.0), BOUNDS).offset(Vec2::new(0.0, -5.0)).avoid(Some(pointer));
        let above = place(&request);
        assert_eq!(above.side, Side::Above, "the room above is clear of the rect: {above:?}");
        assert!(!above.rect.intersects(pointer) && above.size == request.size, "{above:?}");
        let kept = request.kept(Some(Side::Below));
        assert_eq!(place(&kept), place(&kept.avoid(None)), "a request that keeps its side stays there");

        let edge = rect(316.0, 105.0, 16.0, 22.0);
        let beside = place(&request.side(Side::End).offset(Vec2::new(-5.0, 0.0)).avoid(Some(edge)));
        assert!(beside.side == Side::Start && !beside.rect.intersects(edge), "beside the anchor as well: {beside:?}");
    }

    /// Past the rect a menu has no width beside its opener and hangs below or above, where the rect reaches past the
    /// opener's top and bottom as well.
    #[test]
    fn a_menu_the_rect_leaves_no_width_beside_its_anchor_hangs_past_the_rect_below_or_above() {
        let row = rect(300.0, 300.0, 100.0, 24.0);
        let tall = rect(390.0, 280.0, 60.0, 80.0);
        let request = PlaceRequest::new(row, Vec2::new(380.0, 40.0), BOUNDS).side(Side::End);
        let beside = place_with_horizontal_fallback(&request, true);
        assert!(beside.side == Side::End && beside.rect.intersects(tall), "beside its opener under the rect: {beside:?}");
        let below = place_with_horizontal_fallback(&request.avoid(Some(tall)), true);
        assert_eq!((below.side, below.rect.top(), below.size), (Side::Below, tall.bottom(), request.size), "{below:?}");
        assert_eq!(below.rect.left(), row.left(), "still at its opener's start: {below:?}");
        let kept = request.kept(Some(Side::End)).avoid(Some(tall));
        assert_eq!(place_with_horizontal_fallback(&kept, true), beside, "one that keeps its side stays there");

        let level = rect(390.0, 305.0, 60.0, 15.0);
        let end = request.align(Align::End);
        assert!(place_with_horizontal_fallback(&end, true).rect.intersects(level), "beside its opener it is under this rect too");
        let below = place_with_horizontal_fallback(&end.avoid(Some(level)), true);
        assert_eq!((below.side, below.rect.top(), below.rect.right()), (Side::Below, row.bottom(), row.right()), "at its opener's end: {below:?}");
    }

    /// The anchor a placement reports is the one it hangs from, so a host can ask what room the overlay has there.
    #[test]
    fn a_placement_names_the_anchor_it_hangs_from() {
        let low = rect(300.0, 500.0, 24.0, 24.0);
        let pointer = rect(310.0, 520.0, 16.0, 22.0);
        let request = PlaceRequest::new(low, Vec2::new(200.0, 30.0), BOUNDS);
        assert_eq!(place(&request).anchor, low);
        let off = place(&request.avoid(Some(pointer)));
        assert_eq!((off.side, off.anchor.bottom()), (Side::Below, pointer.bottom()), "{off:?}");
        assert_eq!((off.anchor.left(), off.anchor.right()), (low.left(), low.right()), "{off:?}");
    }

    #[test]
    fn rect_is_finite_and_inside_the_bounds_for_any_request() {
        let sides = [Side::Below, Side::Above, Side::Start, Side::End];
        let aligns = [Align::Start, Align::Center, Align::End];
        let values = [-50.0, 0.0, 10.0, 399.0, 790.0, 900.0, f32::NAN, f32::INFINITY];
        for &x in &values {
            for &y in &values {
                for &w in &values {
                    for &h in &values {
                        for (i, &side) in sides.iter().enumerate() {
                            for &align in &aligns {
                                let request = PlaceRequest::new(rect(x, y, w.abs(), h.abs()), Vec2::new(w, h), BOUNDS)
                                    .side(side)
                                    .align(align)
                                    .rtl(i % 2 == 0)
                                    .gap(if i == 1 { 4.0 } else { 0.0 })
                                    .covers_anchor(align != Align::Start)
                                    .offset(Vec2::new(w, y))
                                    .clear(Some(rect(h, x, w.abs(), y.abs())))
                                    .avoid(Some(rect(x, y, h, w)));
                                let placed = place(&request).rect;
                                assert!(placed.min.is_finite() && placed.max.is_finite(), "{request:?}");
                                assert!(BOUNDS.contains_rect(placed), "{request:?} gave {placed:?}");
                            }
                        }
                    }
                }
            }
        }
    }
}
