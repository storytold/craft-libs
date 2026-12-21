//! The overlay's pointer: the press on a part, the drag of an end, the line, a stop or a midpoint, the click beside the
//! line that adds a stop, double-clicks and secondary clicks.

use craft_behavior::geometry::turn_to_45;
use craft_behavior::kurbo::Point;
use craft_behavior::{Axis, CancelReason, CanvasView, GesturePhase, PartRef, PointerButton, PressPhase};
use craft_keymap::Mods;
use craft_ui::canvas::{CanvasSpace, Snap, context_click};
use craft_ui::contract::{Cx, Edit as _, Focus as _, Pointer as _, Remember as _};
use egui::Pos2;

use super::parts::{ADD, RADIUS, keyboard_order, part_ref};
use super::{ANGLE_END_OFFSET, GradientLineDraw, GradientOverlay};
use crate::ui::gradient::gradient_line::{MIN_MIDPOINT_GAP, midpoint_location, project};
use crate::ui::gradient::{GradientLine, GradientStyle, LineGradient, LinePart};
use craft_color_ui::ui::gradient::stops::{self, round_location};
use craft_color_ui::ui::gradient::{GradientStops, Sampler, StopRef, StopRow, default_sampler};

/// The press a drag edits from: the part it took and the gradient at the press. Kept for the length of the press.
#[derive(Clone, Default)]
pub(super) struct Held {
    part: LinePart,
    base: LineGradient,
    /// The incoming press hit the painted radius circle, an alias for the end handle's length, not its angle.
    on_radius: bool,
    /// An Alt-drag of a stop: the drag moves a copy of it.
    copy: bool,
    /// The selection before the press, restored when the press is cancelled.
    before: Option<StopRef>,
    /// The press asked for a stop's color (a double click): moving the pointer before its release moves nothing.
    requested: bool,
    /// Shift chose a fresh line instead of an edit of `base`; kept until this press ends.
    draw_line: bool,
    /// The press in document space, frozen before any pan or zoom during this gesture.
    origin: Point,
    /// A request has crossed slop and emitted Begin; armed clicks have no terminal report.
    line_begun: bool,
    /// The last unwrapped angular midpoint position, so a drag can pass the ray without jumping.
    midpoint_t: Option<f32>,
}

/// What a pointer position makes of the held press.
struct Dragged {
    value: LineGradient,
    /// The selection the drag makes: a dragged stop is selected at its new index, a stop torn off clears it.
    selected: Option<Option<StopRef>>,
    /// The dragged stop is torn off the line.
    torn: bool,
}

/// Scale the current axis by the change in distance to the painted circle's centre. Starting slightly inside the
/// circle or on its opposite side keeps the handle on the original axis and does not jump at the start of the drag.
fn radial_endpoint(line: GradientLine, center: Pos2, end: Pos2, origin: Pos2, pointer: Pos2) -> Point {
    let radius = center.distance(end);
    if radius == 0.0 {
        return line.end;
    }
    let change = center.distance(pointer) - center.distance(origin);
    line.start + (line.end - line.start) * f64::from((radius + change).max(0.0) / radius)
}

/// Keeps the turn a drag of Angle's midpoint has reached in the press, for the next pass.
fn keep_midpoint_turn(cx: &mut Cx<'_, GradientOverlay<'_>>, held: &Held) {
    if let Some(current) = cx.press_slot::<Held>().as_mut() {
        current.midpoint_t = held.midpoint_t;
    }
}

/// `p` moved to what the canvas snaps it to.
fn snapped(snap: Option<&Snap>, p: Point, mods: Mods) -> Point {
    match snap {
        Some(snap) => Point::new(snap.apply(Axis::Y, p.x, mods), snap.apply(Axis::X, p.y, mods)),
        None => p,
    }
}

impl GradientOverlay<'_> {
    /// The presses on the parts of `value`: select, drag, click, double click and the context request.
    pub(super) fn run_pointer(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, snap: Option<&Snap>, value: &LineGradient) {
        let order = keyboard_order(value, self.midpoints, self.has_ellipse());
        let hovered = |cx: &Cx<'_, Self>, part: &LinePart| cx.part_if_declared(part_ref(*part)).is_some_and(|result| result.hovered);
        // The part a press would take: the end, the start, the nearest stop, the nearest midpoint, then the line.
        let by_priority = |kind: fn(&LinePart) -> bool| order.iter().rev().filter(move |part| kind(part)).copied().collect::<Vec<_>>();
        let ranked = [
            vec![LinePart::End, LinePart::Start],
            by_priority(|p| matches!(p, LinePart::AspectRatio)),
            by_priority(|p| matches!(p, LinePart::Stop(_))),
            by_priority(|p| matches!(p, LinePart::Midpoint(_))),
            vec![LinePart::Line],
        ];
        let radius: PartRef = RADIUS.into();
        let radius_hovered = cx.part_if_declared(radius).is_some_and(|result| result.hovered);
        self.report.hovered = ranked.iter().flatten().copied().find(|part| hovered(cx, part)).or(radius_hovered.then_some(LinePart::End));
        for (key, part) in order.into_iter().map(|part| (part_ref(part), part)).chain([(radius, LinePart::End)]) {
            let Some(result) = cx.part_if_declared(key) else { continue };
            let on_radius = key == radius;
            let press = result.press;
            let (mods, view) = (press.mods, &space.view);
            match press.phase {
                PressPhase::Down { start, .. } if start.button == PointerButton::Primary && !mods.cmd => {
                    *cx.press_slot::<Held>() = Some(self.held(cx, part, value, mods, view.to_doc(start.origin), on_radius));
                    if cx.press_slot::<Held>().as_ref().is_some_and(|held| held.draw_line) {
                        continue;
                    }
                    if let Some(selected) = self.selection_of(value, part) {
                        self.select(cx, Some(selected));
                    } else if part == LinePart::AspectRatio {
                        self.select(cx, None);
                    }
                    if !on_radius && press.double_pressed() {
                        self.report.color_requested = self.color_request(value, part);
                        if let Some(held) = cx.press_slot::<Held>().as_mut() {
                            held.requested = self.report.color_requested.is_some();
                        }
                    }
                }
                PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. }
                    if start.button == PointerButton::Primary && !mods.cmd =>
                {
                    if cx.press_slot::<Held>().is_none() {
                        *cx.press_slot::<Held>() = Some(self.held(cx, part, value, mods, view.to_doc(start.origin), on_radius));
                    }
                    if cx.press_slot::<Held>().as_ref().is_some_and(|held| held.requested) {
                        continue;
                    }
                    let Some(mut held) = cx.press_slot::<Held>().clone() else { continue };
                    let fresh = !held.draw_line && self.draws_line(held.part, mods);
                    if fresh {
                        held.draw_line = true;
                        cx.cancel(CancelReason::Dismissed);
                        self.select(cx, held.before);
                    }
                    if held.draw_line {
                        let phase = if held.line_begun { GesturePhase::Update } else { GesturePhase::Begin };
                        held.line_begun = true;
                        *cx.press_slot::<Held>() = Some(held.clone());
                        self.report.line_draw = Some(GradientLineDraw { line: GradientLine::new(held.origin, view.to_doc(pos)), phase });
                        continue;
                    }
                    if matches!(press.phase, PressPhase::DragStart { .. }) {
                        cx.begin();
                    }
                    let dragged = self.drag_to(view, snap, &mut held, start.origin, pos, mods, cx.style.tear_off);
                    keep_midpoint_turn(cx, &held);
                    self.report.torn = dragged.torn;
                    cx.propose(if dragged.torn { held.base.clone() } else { dragged.value });
                    self.follow(cx, dragged.selected);
                }
                PressPhase::Release { start, pos, click, .. } if start.button == PointerButton::Primary => {
                    let Some(mut held) = cx.press_slot::<Held>().clone() else { continue };
                    // An owned request must end even if Cmd arrives with the button-up event. Shift first seen
                    // at release cannot take over an ordinary edit: there was no line Begin for the host.
                    if held.draw_line {
                        if held.line_begun {
                            cx.cancel(CancelReason::Dismissed);
                            self.select(cx, held.before);
                            self.report.line_draw = Some(GradientLineDraw {
                                line: GradientLine::new(held.origin, view.to_doc(pos)),
                                phase: if click { GesturePhase::Cancel } else { GesturePhase::Commit },
                            });
                        }
                        continue;
                    }
                    if mods.cmd {
                        continue;
                    }
                    // A click on a part only selects it (the line: nothing); the band beside the line adds stops.
                    if !click && !held.requested {
                        let dragged = self.drag_to(view, snap, &mut held, start.origin, pos, mods, cx.style.tear_off);
                        cx.propose(dragged.value);
                        cx.commit();
                        self.follow(cx, dragged.selected);
                    }
                }
                PressPhase::Cancel { start, .. } if start.button == PointerButton::Primary => {
                    if let Some(held) = cx.press_slot::<Held>().take() {
                        self.select(cx, held.before);
                        if held.line_begun {
                            self.report.line_draw =
                                Some(GradientLineDraw { line: GradientLine::new(held.origin, held.origin), phase: GesturePhase::Cancel });
                        }
                    }
                }
                _ => {}
            }
            if !on_radius && context_click(&press).is_some() {
                self.report.context = Some(part);
                if let Some(selected) = self.selection_of(value, part) {
                    self.select(cx, Some(selected));
                }
            }
        }
        // A click in the band beside the line adds a stop at its projection onto the line.
        if let Some(result) = cx.part_if_declared(ADD)
            && let PressPhase::Release { start, pos, click: true, .. } = result.press.phase
            && start.button == PointerButton::Primary
            && !result.press.mods.cmd
        {
            self.add_at(cx, &space.view, value, pos);
        }
    }

    /// The press on `part` of `value`, taken now: the gradient and the selection it starts from.
    fn held(&mut self, cx: &mut Cx<'_, Self>, part: LinePart, value: &LineGradient, mods: Mods, origin: Point, on_radius: bool) -> Held {
        Held {
            part,
            base: value.clone(),
            on_radius,
            copy: mods.alt && self.alt_copies && matches!(part, LinePart::Stop(_)),
            before: self.selection(cx),
            requested: false,
            draw_line: self.draws_line(part, mods),
            origin,
            line_begun: false,
            midpoint_t: None,
        }
    }

    fn draws_line(&self, part: LinePart, mods: Mods) -> bool {
        self.shift_draws_line && mods.shift && matches!(part, LinePart::Start | LinePart::End | LinePart::Line | LinePart::Stop(_))
    }

    /// The selection a drag makes, and the focus following the stop it moves.
    fn follow(&mut self, cx: &mut Cx<'_, Self>, selected: Option<Option<StopRef>>) {
        let Some(selected) = selected else { return };
        self.select(cx, selected);
        if let Some(StopRef::Color(i)) = selected {
            let target = part_ref(LinePart::Stop(i));
            if cx.active_part() != Some(target) {
                cx.focus_part(target);
            }
        }
    }

    /// A click at screen point `at` beside the line of `base`: a colour stop at its projection onto the line, in the
    /// added colour or else the sampler's, selected.
    fn add_at(&mut self, cx: &mut Cx<'_, Self>, view: &CanvasView, base: &LineGradient, at: Pos2) {
        let (t, _) = self.located(view, &base.line, at);
        let default = default_sampler(self.rules.rows);
        let fixed = self.added_color.map(|color| move |_: &GradientStops, _: f32| color);
        let sampler: &Sampler = match &fixed {
            Some(fixed) => fixed,
            None => self.sampler.unwrap_or(&default),
        };
        if let Some((added, i)) = stops::add(&base.stops, StopRow::Color, round_location(t), sampler, &self.rules) {
            cx.set(LineGradient { stops: added, ..base.clone() });
            self.follow(cx, Some(Some(StopRef::Color(i))));
        }
    }

    /// The held press's gradient with its part at screen point `pointer`: the whole edit of the gradient at the press.
    #[allow(clippy::too_many_arguments)]
    fn drag_to(&self, view: &CanvasView, snap: Option<&Snap>, held: &mut Held, origin: Pos2, pointer: Pos2, mods: Mods, tear_off: f32) -> Dragged {
        let base = &held.base;
        let mut out = Dragged { value: base.clone(), selected: None, torn: false };
        if held.on_radius {
            let end = radial_endpoint(base.line, view.to_screen(base.line.start), view.to_screen(base.line.end), origin, pointer);
            out.value.line.end = match snap {
                // The snapped end goes back onto the axis, so snapping changes the radius and never the angle.
                Some(_) => {
                    let (axis, to) = (base.line.end - base.line.start, snapped(snap, end, mods) - base.line.start);
                    let length = axis.hypot2();
                    if length == 0.0 { end } else { base.line.start + axis * (to.dot(axis) / length).max(0.0) }
                }
                None => end,
            };
            return out;
        }
        let part = if self.style == GradientStyle::Radial && held.part == LinePart::Start { LinePart::Line } else { held.part };
        match part {
            LinePart::AspectRatio => {
                out.value.aspect_ratio = super::ratio_at(&base.line, view.to_doc(pointer));
                out.selected = Some(None);
            }
            LinePart::Start | LinePart::End => {
                let (fixed, moved) = match held.part {
                    LinePart::Start => (base.line.end, &mut out.value.line.start),
                    _ => (base.line.start, &mut out.value.line.end),
                };
                let pointer = if self.style == GradientStyle::Angle && held.part == LinePart::End {
                    let center = view.to_screen(base.line.start);
                    let ray = pointer - center;
                    center + ray.normalized() * (ray.length() - ANGLE_END_OFFSET).max(0.0)
                } else {
                    pointer
                };
                let to = view.to_doc(pointer);
                let to = if mods.shift { turn_to_45(fixed, to) } else { to };
                *moved = snapped(snap, to, mods);
            }
            LinePart::Line => {
                let by = view.to_doc(pointer) - view.to_doc(origin);
                let by = snapped(snap, base.line.start + by, mods) - base.line.start;
                out.value.line = GradientLine { start: base.line.start + by, end: base.line.end + by };
            }
            LinePart::Stop(i) => {
                let (mut t, mut off) = self.located(view, &base.line, pointer);
                if self.style == GradientStyle::Angle {
                    let endpoint = self.endpoint_at(view.to_screen(base.line.start), view.to_screen(base.line.end));
                    let distance = pointer.distance(endpoint);
                    // The final angular stop is drawn outside the ring. Following that handle must not tear it off
                    // or wrap its exact seam to the first stop; beyond the handle the same tear-off limit applies.
                    if distance < off {
                        t = if self.reverse { 0.0 } else { 1.0 };
                        off = distance;
                    }
                }
                let at = round_location(t);
                // At the row's minimum a stop dragged off the line stays and moves. An override that is not a finite
                // positive distance falls back to the style's distance and its strict boundary; it never disables
                // tear-off.
                let outside = self
                    .tear_off_distance
                    .filter(|distance| distance.is_finite() && *distance > 0.0)
                    .map_or(off > tear_off, |distance| off >= distance);
                let torn = (!held.copy && outside).then(|| stops::remove(&base.stops, StopRow::Color, i, &self.rules)).flatten();
                if let Some((stops, _)) = torn {
                    out.value.stops = stops;
                    out.selected = Some(None);
                    out.torn = true;
                } else {
                    let edited = match held.copy {
                        true => stops::copy(&base.stops, StopRow::Color, i, at, &self.rules),
                        false => stops::move_to(&base.stops, StopRow::Color, i, at, &self.rules),
                    };
                    let (stops, j) = edited.unwrap_or_else(|| (base.stops.clone(), i));
                    out.value.stops = stops;
                    out.selected = Some(Some(StopRef::Color(j)));
                }
            }
            LinePart::Midpoint(i) => {
                let (mut t, _) = self.located(view, &base.line, pointer);
                if self.style == GradientStyle::Angle
                    && let Some(reference) = held.midpoint_t.or_else(|| midpoint_location(&base.stops, i))
                {
                    // `located` is periodic. Keep the nearest turn to the previous pointer pass
                    // (the base midpoint on the first pass), then let the existing segment rules clamp it.
                    t += (reference - t).round();
                    held.midpoint_t = Some(t);
                }
                if let (Some(a), Some(b)) = (base.stops.color.get(i), base.stops.color.get(i + 1))
                    && b.location - a.location > MIN_MIDPOINT_GAP
                    && let Some((stops, _)) =
                        stops::set_midpoint(&base.stops, StopRow::Color, i, (t - a.location) / (b.location - a.location), &self.rules)
                {
                    out.value.stops = stops;
                }
            }
        }
        out
    }

    /// The location on `line` nearest screen point `p`, and the screen distance from it. Measured on the screen, so a
    /// stretched view tears off at the distance it shows.
    fn located(&self, view: &CanvasView, line: &GradientLine, p: Pos2) -> (f32, f32) {
        if self.style == GradientStyle::Angle {
            let start = view.to_screen(line.start);
            let ray = view.to_screen(line.end) - start;
            let at = p - start;
            let t = (at.angle() - ray.angle()).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
            return (if self.reverse { 1.0 - t } else { t }, (at.length() - ray.length()).abs());
        }
        let point = |p: Pos2| Point::new(p.x.into(), p.y.into());
        let screen = GradientLine { start: point(view.to_screen(line.start)), end: point(view.to_screen(line.end)) };
        let (t, distance) = project(&screen, point(p), self.reverse);
        (t, distance as f32)
    }
}

#[cfg(all(test, feature = "screen-testing"))]
pub(crate) mod tests {
    use super::*;
    use craft_color_ui::ui::gradient::{ColorStop, GradientStops};
    use craft_theme::Srgba;
    use craft_ui::canvas::Canvas;
    use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
    use craft_ui::testing::{Fixture, trial};
    use egui::{Vec2, vec2};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    fn drag(style: GradientStyle, from: impl FnOnce(Pos2, f32) -> Pos2, by: Vec2) -> (GradientLine, GradientLine, usize) {
        let original = GradientLine::new(Point::new(240.0, 200.0), Point::new(340.0, 200.0));
        let black = Srgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
        let stops = GradientStops::new(vec![ColorStop::new(0.0, black), ColorStop::new(1.0, black)]);
        let value = Rc::new(RefCell::new(LineGradient::new(original, stops)));
        let commits = Rc::new(Cell::new(0));
        let screen = Rc::new(Cell::new((Pos2::ZERO, 0.0)));
        let (held, count, geometry) = (Rc::clone(&value), Rc::clone(&commits), Rc::clone(&screen));
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
            let center = view.to_screen(original.start);
            geometry.set((center, center.distance(view.to_screen(original.end))));
            Canvas::new("Document").view(view).show(ui, |ui, body| {
                let mut value = held.borrow_mut();
                let out = GradientOverlay::new("Gradient", Bind::bound(&mut *value)).style(style).show_at(ui, body.rect);
                count.set(count.get() + usize::from(out.edit.events.committed().is_some()));
            });
        });
        fixture.settle();
        let (center, radius) = screen.get();
        fixture.drag_at(from(center, radius), by).settle();
        (original, value.borrow().line, commits.get())
    }

    #[trial]
    fn radial_center_translates_both_ends_once() {
        let by = vec2(30.0, 20.0);
        let (before, after, commits) = drag(GradientStyle::Radial, |center, _| center, by);
        let delta = Point::new(f64::from(by.x), f64::from(by.y)) - Point::ORIGIN;
        assert_eq!(after, GradientLine::new(before.start + delta, before.end + delta));
        assert_eq!(commits, 1);

        let (before, after, commits) = drag(GradientStyle::Linear, |center, _| center, by);
        assert_eq!(after, GradientLine::new(before.start + delta, before.end));
        assert_eq!(commits, 1);
    }

    #[trial]
    fn radial_circle_changes_radius_without_turning() {
        for outward in [vec2(-1.0, 0.0), vec2(0.0, 1.0)] {
            let (before, after, commits) = drag(GradientStyle::Radial, |center, radius| center + outward * (radius - 2.0), outward * 50.0);
            assert_eq!(after.start, before.start);
            assert_eq!(after.end, before.end + craft_behavior::kurbo::Vec2::new(50.0, 0.0));
            assert_eq!(commits, 1);
        }

        let (before, after, commits) = drag(GradientStyle::Radial, |center, radius| center + vec2(0.0, radius / 2.0), vec2(0.0, 50.0));
        assert_eq!(after, before);
        assert_eq!(commits, 0);

        let (before, after, commits) = drag(GradientStyle::Angle, |center, radius| center + vec2(-radius, 0.0), vec2(-50.0, 0.0));
        assert_eq!(after, before);
        assert_eq!(commits, 0);
    }
}
