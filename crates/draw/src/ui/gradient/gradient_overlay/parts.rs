//! The overlay's parts in the canvas's arena: the line, the two ends, a disc per colour stop and a diamond per midpoint.

use craft_behavior::hit::LINE_REACH;
use craft_behavior::{CursorBadge, CursorIcon, HitLevel, HitPriority, HitShape, NavShape, PaintedCursor, PartKey, PartRef, Roving, Sense};
use craft_ui::canvas::canvas_space;
use craft_ui::contract::PartsCx;
use craft_ui::primitives::{Marker, MarkerSize};
use craft_ui::style::grown;
use egui::{Pos2, Vec2, vec2};

use super::{GradientOverlay, screen_line};
use crate::ui::gradient::gradient_line::midpoint_location;
use crate::ui::gradient::{GradientStyle, LineGradient, LinePart};
use craft_color_ui::ui::gradient::{StopRef, StopRow};

/// The line between the handles.
pub(super) const LINE: PartKey = PartKey::new("line");
/// The start handle.
pub(super) const START: PartKey = PartKey::new("start");
/// The end handle.
pub(super) const END: PartKey = PartKey::new("end");
/// The painted radial circle, an additional pointer target for the end.
pub(super) const RADIUS: PartKey = PartKey::new("radius");
/// The perpendicular radius handle.
pub(super) const ASPECT_RATIO: PartKey = PartKey::new("aspect-ratio");
/// Colour stop `i`: `STOP.at(i)`.
pub(super) const STOP: PartKey = PartKey::new("stop");
/// The diamond after colour stop `i`: `MIDPOINT.at(i)`.
pub(super) const MIDPOINT: PartKey = PartKey::new("midpoint");
/// The band beside the line where a click adds a colour stop.
pub(super) const ADD: PartKey = PartKey::new("add");

/// How far a press reaches past the end handle, in screen points at any zoom.
const END_REACH: f32 = 22.0;
/// How far around a colour stop that is not at an end a press reaches, in screen points.
const STOP_REACH: f32 = 22.0;
/// How far each side of the line a press still drags it, in screen points.
const LINE_BAND: f32 = 7.0;
/// How far off the line a midpoint's diamond stands, on the side facing the top of the screen, in screen points.
const MID_OFF: f32 = 18.0;
/// Its nearer and farther tips, in screen points from the line.
const MID_NEAR: f32 = 10.0;
const MID_FAR: f32 = 30.0;
/// Half its width along the line, at its widest.
const MID_HALF: f32 = 9.0;
/// How far each side of the line a click still adds a stop, in screen points; nearer than [`LINE_BAND`] the line takes it.
const ADD_REACH: f32 = 23.0;
/// How far before the start, on the line's extension, a click still adds a stop (at the start), in screen points.
const ADD_BEFORE: f32 = 22.0;

/// How far along the line from the start the sides of the add band begin, in screen points: a press 18 px beside and
/// 5 px along from the start adds nothing, so the band leaves the start's own surroundings out.
const ADD_SKIP: f32 = 13.0;
/// How near the line the part left out beside the start begins, in screen points; the start handle and the line take
/// the presses nearer than that.
const ADD_SKIP_FROM: f32 = 8.0;

/// The add band around the line `start` to `end`: from [`ADD_BEFORE`] before the start to the end, [`ADD_REACH`] each
/// side, except beside the start up to [`ADD_SKIP`] along from it. The parts declared over it (the line, the handles,
/// the stops and midpoints) take their presses first.
fn add_band(start: Pos2, end: Pos2) -> Vec<Pos2> {
    let (dir, up) = axes(start, end);
    let before = start - dir * ADD_BEFORE;
    let skip = start + dir * ADD_SKIP.min(start.distance(end));
    vec![
        before + up * ADD_REACH,
        start + up * ADD_REACH,
        start + up * ADD_SKIP_FROM,
        skip + up * ADD_SKIP_FROM,
        skip + up * ADD_REACH,
        end + up * ADD_REACH,
        end - up * ADD_REACH,
        skip - up * ADD_REACH,
        skip - up * ADD_SKIP_FROM,
        start - up * ADD_SKIP_FROM,
        start - up * ADD_REACH,
        before - up * ADD_REACH,
    ]
}

/// Angle's add band: [`ADD_REACH`] inside and outside the circle round `start` through `end`.
fn add_ring(start: Pos2, end: Pos2) -> HitShape {
    let radius = start.distance(end);
    let outer = HitShape::circle(start, radius + ADD_REACH);
    if radius > ADD_REACH { HitShape::excluding(outer, vec![(start, radius - ADD_REACH)]) } else { outer }
}

/// The line's unit direction and the unit normal of the side that faces the top of the screen: up for a horizontal
/// line, left for one drawn top to bottom, upper right for a 45 degree line from the top left. A line with no length
/// on screen stands upright from its start.
fn axes(start: Pos2, end: Pos2) -> (Vec2, Vec2) {
    let d = end - start;
    let length = d.length();
    let (dir, up) = if length.is_finite() && length > 0.0 {
        let unit = d / length;
        (unit, vec2(unit.y, -unit.x))
    } else {
        (vec2(1.0, 0.0), vec2(0.0, -1.0))
    };
    let up = if up.y > 0.0 || (up.y == 0.0 && up.x > 0.0) { -up } else { up };
    (dir, up)
}

/// The corners of the midpoint diamond standing off the line `start` to `end` at the line point `at`, in the order
/// its outline is drawn.
pub(super) fn midpoint_diamond(start: Pos2, end: Pos2, at: Pos2) -> Vec<Pos2> {
    let (dir, up) = axes(start, end);
    vec![at + up * MID_NEAR, at + up * MID_OFF + dir * MID_HALF, at + up * MID_FAR, at + up * MID_OFF - dir * MID_HALF]
}

/// The part ref of `part`.
pub(super) fn part_ref(part: LinePart) -> PartRef {
    match part {
        LinePart::Line => LINE.into(),
        LinePart::Start => START.into(),
        LinePart::End => END.into(),
        LinePart::AspectRatio => ASPECT_RATIO.into(),
        LinePart::Stop(i) => STOP.at(i as u64),
        LinePart::Midpoint(i) => MIDPOINT.at(i as u64),
    }
}

/// The overlay's part a part ref stands for.
pub(super) fn line_part(part: PartRef) -> Option<LinePart> {
    let index = part.index.map(|i| i as usize);
    match (part.key, index) {
        (LINE, _) => Some(LinePart::Line),
        (START, _) => Some(LinePart::Start),
        (END, _) => Some(LinePart::End),
        (ASPECT_RATIO, _) => Some(LinePart::AspectRatio),
        (STOP, Some(i)) => Some(LinePart::Stop(i)),
        (MIDPOINT, Some(i)) => Some(LinePart::Midpoint(i)),
        _ => None,
    }
}

/// The parts of `value` in keyboard order: the line, the start, the stops and midpoints by location, the end.
pub(super) fn keyboard_order(value: &LineGradient, midpoints: bool, elliptical: bool) -> Vec<LinePart> {
    let mut order = vec![LinePart::Line, LinePart::Start];
    for i in 0..value.stops.color.len() {
        order.push(LinePart::Stop(i));
        if midpoints && midpoint_location(&value.stops, i).is_some() {
            order.push(LinePart::Midpoint(i));
        }
    }
    order.push(LinePart::End);
    if elliptical {
        order.push(LinePart::AspectRatio);
    }
    order
}

impl GradientOverlay<'_> {
    /// The colour stop at an end handle of `value`: stop 0 at the start and the last at the end, swapped under
    /// `reverse`.
    pub(super) fn end_stop(&self, value: &LineGradient, part: LinePart) -> Option<usize> {
        let last = value.stops.color.len().checked_sub(1)?;
        match part {
            LinePart::Start | LinePart::End => Some(if (part == LinePart::Start) != self.reverse { 0 } else { last }),
            _ => None,
        }
    }

    /// The stop or midpoint a part of `value` selects: an end selects the colour stop at it.
    pub(super) fn selection_of(&self, value: &LineGradient, part: LinePart) -> Option<StopRef> {
        match part {
            LinePart::Stop(i) => Some(StopRef::Color(i)),
            LinePart::Midpoint(i) => Some(StopRef::Midpoint(StopRow::Color, i)),
            LinePart::Start | LinePart::End => self.end_stop(value, part).map(StopRef::Color),
            LinePart::Line | LinePart::AspectRatio => None,
        }
    }

    /// The parts: handles at handle priority (end, start, stop, midpoint, in that order), the line under them, all in
    /// one roving group so Page keys, Home and End pick the next part.
    pub(super) fn declare_parts(&self, cx: &mut PartsCx<'_, Self>) {
        let (Some(space), Some(value)) = (canvas_space(&cx.env), cx.value()) else { return };
        let live = !cx.resolved.read_only && cx.resolved.enabled;
        let style = cx.style;
        let (start, end) = screen_line(&space.view, value);
        let sense = if live { Sense::DRAG | Sense::CLICK | Sense::TAKE_FOCUS | Sense::CONTEXT_CLICK } else { Sense::HOVER };
        let radius = |part: LinePart| match part {
            LinePart::Start => Marker::reach(&style.marker, MarkerSize::Large),
            LinePart::End => END_REACH.max(grown(Marker::reach(&style.marker, MarkerSize::Large), style.own_reach)),
            LinePart::Stop(i) => {
                // The measured 22 px stop zone is for a stop not at an end: a stop that sits on the start or the end
                // point keeps its old theme marker reach, so the end and start zones stay the only wider thing near
                // an end.
                let at = self.marker_at(start, end, value.stops.color[i].location, false, style);
                if at == start || at == self.endpoint_at(start, end) { Marker::reach(&style.marker, MarkerSize::Regular) } else { STOP_REACH }
            }
            LinePart::AspectRatio => Marker::reach(&style.marker, MarkerSize::Regular),
            LinePart::Line | LinePart::Midpoint(_) => 0.0,
        };
        let at = |part: LinePart| -> Pos2 {
            match part {
                LinePart::Start => start,
                LinePart::End => self.endpoint_at(start, end),
                LinePart::AspectRatio => space.view.to_screen(super::ratio_handle(value)),
                LinePart::Stop(i) => self.marker_at(start, end, value.stops.color[i].location, false, style),
                LinePart::Midpoint(i) => self.marker_at(start, end, midpoint_location(&value.stops, i).unwrap_or(0.0), true, style),
                LinePart::Line => start,
            }
        };
        for part in keyboard_order(value, self.midpoints, self.has_ellipse()) {
            let (shape, level, sub, cursor) = match part {
                LinePart::Line => (HitShape::polyline_within(vec![start, end], false, LINE_BAND), HitLevel::Edge, 0, CursorIcon::Move),
                LinePart::End => (HitShape::circle(at(part), radius(part)), HitLevel::Handle, 4, CursorIcon::Move),
                LinePart::Start => (HitShape::circle(at(part), radius(part)), HitLevel::Handle, 3, CursorIcon::Move),
                LinePart::AspectRatio => (HitShape::circle(at(part), radius(part)), HitLevel::Handle, 3, CursorIcon::Grab),
                LinePart::Stop(_) => (HitShape::circle(at(part), radius(part)), HitLevel::Handle, 2, CursorIcon::Grab),
                LinePart::Midpoint(_) => (HitShape::Polygon(self.midpoint_shape(start, end, at(part), style)), HitLevel::Handle, 1, CursorIcon::Grab),
            };
            // A click on the line changes nothing and a drag moves it by the pointer's travel, so a long hold may start the
            // drag; a click on the other parts picks the stop. Where Shift draws a line, a slow Shift+click would draw one
            // the size of its drift.
            let sense = if live && part == LinePart::Line && !self.shift_draws_line { sense | Sense::HOLD_DRAGS } else { sense };
            let builder =
                cx.part(part_ref(part), shape).sense(sense).priority(HitPriority::new(level, sub)).cursor(cursor).drag_cursor(CursorIcon::Grabbing);
            if live {
                // A stop removes itself on Delete and an end asks for the gradient's removal (`keys`): they declare it,
                // so the app's routing reaches them either way.
                let builder = builder.focusable();
                if matches!(part, LinePart::Stop(_) | LinePart::Start | LinePart::End) {
                    builder.deletes();
                }
            }
        }
        if self.style == GradientStyle::Radial {
            let sense = if live { Sense::HOVER | Sense::DRAG } else { Sense::HOVER };
            let circle = cx
                .part(RADIUS, radius_hit_shape(start, end))
                .sense(sense)
                .priority(HitPriority::new(HitLevel::Edge, 0))
                .cursor(CursorIcon::Move)
                .drag_cursor(CursorIcon::Grabbing);
            if live {
                // Another pointer target for the end handle: the keyboard reaches that edit through the end.
                circle.keyboard_via(END);
            }
        }
        if live {
            // Under every other part, and no keyboard stop of its own: a click adds a stop, a drag is the canvas
            // tool's, as one that starts away from the line. The keyboard adds one through the line (Insert or
            // Cmd/Ctrl+Enter on the focused overlay, halfway after the selected stop).
            if start != end {
                let band = Sense::CLICK | Sense::PASSES_DRAG | Sense::TAKE_FOCUS;
                let shape = match self.style {
                    GradientStyle::Angle => add_ring(start, end),
                    _ => HitShape::Polygon(add_band(start, end)),
                };
                cx.part(ADD, shape)
                    .sense(band)
                    .priority(HitPriority::new(HitLevel::Body, 0))
                    // An arrow with a plus, drawn the same on every system (a system copy cursor is a plain arrow on
                    // some).
                    .cursor(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Add))
                    .keyboard_via(LINE)
                    .drag_to_root();
            }
            cx.roving(Roving::new(NavShape::Flat).page(Some(1)));
        }
    }
}

fn radius_hit_shape(center: Pos2, end: Pos2) -> HitShape {
    let radius = center.distance(end);
    let outer = HitShape::circle(center, radius + LINE_REACH);
    if radius > LINE_REACH { HitShape::excluding(outer, vec![(center, radius - LINE_REACH)]) } else { outer }
}
