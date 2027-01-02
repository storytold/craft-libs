//! The overlay's keys while its group has focus: the picked part moved, removed, added after or asked for its colour.

use craft_behavior::kurbo::Vec2;
use craft_behavior::{Granularity, Intent};
use craft_ui::canvas::{NUDGE, NUDGE_FAR};
use craft_ui::contract::{Cx, Edit as _, Focus as _};

use super::parts::line_part;
use super::parts::part_ref;
use super::{CMD_ENTER, ENTER, GradientOverlay, INSERT, SPACE};
use crate::ui::gradient::{GradientLine, LineGradient, LinePart};
use craft_color_ui::ui::gradient::stops::{self, STOP_STEP, STOP_STEP_FAR, round_location};
use craft_color_ui::ui::gradient::{Sampler, StopRef, StopRow, default_sampler};

/// Degrees an arrow turns the line under `arrows_turn`.
const TURN: f64 = 1.0;
/// Degrees Shift and an arrow turn the line under `arrows_turn`.
const TURN_FAR: f64 = 15.0;

impl GradientOverlay<'_> {
    /// Selection follows the focus. While focused: the keys of the picked part (the line when none is picked).
    /// `flip_x` is the view's mirror, so a turn under `arrows_turn` goes the way the arrow points on screen.
    pub(super) fn run_keys(&mut self, cx: &mut Cx<'_, Self>, shown: &LineGradient, flip_x: bool) {
        let active = cx.active_part();
        let picked = active.and_then(line_part);
        // Focus arriving at a part selects it, unless a press holds the part (the press selects by its own rule).
        if let Some(part) = cx.focus_arrived_by_key()
            && let Some(selected) = line_part(part).and_then(|part| self.selection_of(shown, part))
        {
            self.select(cx, Some(selected));
        }
        if !cx.is_focused() {
            return;
        }
        let mut part = picked.unwrap_or(LinePart::Line);
        let mut value = shown.clone();
        let default = default_sampler(self.rules.rows);
        let sampler: &Sampler = self.sampler.unwrap_or(&default);

        let add = cx.take_claimed(INSERT) | cx.take_claimed(CMD_ENTER);
        if add {
            let after = match part {
                LinePart::Stop(i) | LinePart::Midpoint(i) => Some(i),
                _ => None,
            };
            let at = stops::halfway(&value.stops, StopRow::Color, after);
            if let Some((added, i)) = stops::add(&value.stops, StopRow::Color, at, sampler, &self.rules) {
                value.stops = added;
                part = LinePart::Stop(i);
            }
        }
        // Enter and Space are claimed only where they ask for a colour; elsewhere they are the host's.
        let request = self.color_request(shown, part);
        if request.is_some() {
            cx.claim(ENTER);
            cx.claim(SPACE);
        }
        if cx.take_claimed(ENTER) | cx.take_claimed(SPACE) {
            self.report.color_requested = request;
        }
        let delete =
            cx.intents().take_exact(&Intent::delete(true, Granularity::Unit)) | cx.intents().take_exact(&Intent::delete(false, Granularity::Unit));
        let mut nudges: Vec<_> = std::iter::from_fn(|| cx.intents().take_nudge()).collect();
        // Under `arrows_turn` Left and Right turn the line and Up and Down are spent doing nothing; a midpoint keeps its arrows.
        let mut turn = None;
        if self.arrows_turn && !matches!(part, LinePart::Midpoint(_) | LinePart::AspectRatio) {
            for (direction, mods) in nudges.drain(..).filter(|(direction, _)| direction.x != 0.0) {
                let degrees = if mods.shift { TURN_FAR } else { TURN };
                let clockwise = (direction.x > 0.0) != flip_x;
                *turn.get_or_insert(0.0) += if clockwise { degrees } else { -degrees };
            }
        }
        let selected = self.selection(cx);
        match part {
            LinePart::Stop(i) if delete && i < value.stops.color.len() => {
                if let Some((removed, j)) = stops::remove(&value.stops, StopRow::Color, i, &self.rules) {
                    value.stops = removed;
                    part = LinePart::Stop(j);
                }
            }
            LinePart::Start | LinePart::End if delete && self.end_stop(&value, part).is_some_and(|i| selected == Some(StopRef::Color(i))) => {
                // The stop at an end stays: the host removes the whole gradient. With no stops there is none to select.
                self.report.delete_requested = true;
            }
            _ => {
                for (direction, mods) in nudges {
                    part = self.nudge(&mut value, part, direction, mods);
                }
            }
        }
        // Turns that cancel each other out leave the line as it is.
        let turn = turn.filter(|degrees| *degrees != 0.0);
        if let Some(degrees) = turn {
            value.line = turned(value.line, degrees);
        }
        // An untouched host NaN keeps its bits when cloned but is not equal to itself. Compare
        // this optional geometry field stably so focus/idle passes cannot manufacture a Set.
        let ratio_changed = value.aspect_ratio != shown.aspect_ratio && value.aspect_ratio.to_bits() != shown.aspect_ratio.to_bits();
        if value.line != shown.line || value.stops != shown.stops || ratio_changed {
            // A read-only or disabled overlay refuses the Set, so no turn reaches the host.
            self.report.turned = turn.is_some() && !cx.resolved.read_only && cx.resolved.enabled;
            let selected = self.selection_of(&value, part);
            cx.set(value);
            if part == LinePart::AspectRatio {
                self.select(cx, None);
            }
            if let Some(selected) = selected {
                self.select(cx, Some(selected));
            }
            if part != picked.unwrap_or(LinePart::Line) {
                cx.focus_part(part_ref(part));
            }
        }
    }

    /// Moves `part` of `value` by one arrow press and returns the part, whose index changes when a stop passes another.
    fn nudge(&self, value: &mut LineGradient, part: LinePart, direction: egui::Vec2, mods: craft_keymap::Mods) -> LinePart {
        match part {
            LinePart::AspectRatio if direction.x != 0.0 => {
                let by = direction.x.signum() * if mods.shift { 1.0 } else { 0.1 };
                value.aspect_ratio = super::valid_ratio(super::valid_ratio(value.aspect_ratio) + by);
            }
            LinePart::Stop(i) | LinePart::Midpoint(i) if direction.x != 0.0 && i < value.stops.color.len() => {
                let by = direction.x.signum() * if mods.shift { STOP_STEP_FAR } else { STOP_STEP };
                let moved = match part {
                    LinePart::Midpoint(_) => stops::nudge_midpoint(&value.stops, StopRow::Color, i, by, &self.rules).map(|(s, _)| (s, part)),
                    _ => {
                        let at = round_location(value.stops.color[i].location + by);
                        stops::move_to(&value.stops, StopRow::Color, i, at, &self.rules).map(|(s, j)| (s, LinePart::Stop(j)))
                    }
                };
                if let Some((stops, moved)) = moved {
                    value.stops = stops;
                    return moved;
                }
            }
            LinePart::Line | LinePart::Start | LinePart::End => {
                let step = if mods.shift { NUDGE_FAR } else { NUDGE };
                let by = Vec2::new(f64::from(direction.x), f64::from(direction.y)) * step;
                let GradientLine { start, end } = value.line;
                value.line = match part {
                    LinePart::Start => GradientLine { start: start + by, end },
                    LinePart::End => GradientLine { start, end: end + by },
                    _ => GradientLine { start: start + by, end: end + by },
                };
            }
            _ => {}
        }
        part
    }
}

/// `line` turned `degrees` about its start, clockwise on an upright screen (the document's y runs down).
fn turned(line: GradientLine, degrees: f64) -> GradientLine {
    let GradientLine { start, end } = line;
    let (sin, cos) = degrees.to_radians().sin_cos();
    let d = end - start;
    GradientLine { start, end: start + Vec2::new(d.x * cos - d.y * sin, d.x * sin + d.y * cos) }
}
