//! The presets list and the popup slider of a number field.

use super::value::{NumberPick, NumberValue};
use super::{NumberField, PopupSliderEscape, PopupSliderPlace, SLIDER, round_to};
use crate::contract::overlay::{Anchor, Dismiss, Place};
use crate::contract::{
    Bind, CollectionEvent, Cx, Edit as _, Entry, Overlay, OverlayUi, Overlays as _, Props as _, Remember as _, Show as _, ShowCollection as _,
    WordSetCx as _,
};
use crate::list::{List, ListRow};
use crate::pickers::hover_preview;
use crate::popover::Popover;
use crate::runtime::env::Label;
use crate::runtime::overlay::CloseReason;
use crate::value_drag::{Slider, SliderScale};
use craft_behavior::overlay::{Align, MinWidth, Side};
use craft_behavior::{CancelReason, DisplayOrder, EditEvent, GesturePhase, ItemSource, Selection};
use egui::vec2;
use std::borrow::Cow;
use std::ops::RangeInclusive;

/// Keep the track still while a drag changes the number. Reopening anchors it to the new value.
#[derive(Clone, Copy, Default)]
struct SliderOpening {
    value: f64,
    place: PopupSliderPlace,
}

impl<'a, V: NumberValue + 'static> NumberField<'a, V> {
    pub(super) fn show_presets(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>, rows: &[Entry<NumberPick>]) {
        let popup = cx.popup("presets");
        let labels: Vec<Label> =
            rows.iter().map(|row| if row.is_separator() { Label::Empty } else { cx.env.resolve(&row.label().clone()) }).collect();
        let current = cx.value().and_then(NumberValue::number);
        let named = cx.value().and_then(NumberValue::named);
        let held = |at: usize| match rows[at].value() {
            Some(NumberPick::Number(value)) => current.is_some_and(|current| (current - value).abs() <= 1e-4 * current.abs().max(1.0)),
            Some(NumberPick::Choice(id)) => rows[at].is_checked() || named == Some(*id),
            None => false,
        };
        let marked = (0..rows.len()).find(|at| held(*at));
        let name = cx.label();
        let list = cx.id.with("presets");
        let heading = cx.env.get::<crate::pickers::PickListHeading>();
        let reports_hover = self.preview_presets && cx.resolved.enabled && !cx.resolved.read_only;
        let shown = ui.show(popup, Overlay::dropdown().list(list), |ui, _| {
            let selection = marked.map_or_else(Selection::default, |at| Selection::new(vec![at], Some(at), Some(at)));
            let source = Presets { rows, labels: &labels };
            let shown = List::<usize>::options(name.clone()).id(list).selection(Bind::given(selection)).show_items(ui, &source, &mut |at, _| {
                if rows[*at].is_separator() {
                    ListRow::separator()
                } else if rows[*at].is_heading() {
                    heading.row(labels[*at].clone())
                } else {
                    ListRow::new(labels[*at].clone()).enabled(rows[*at].is_enabled()).option().check(marked == Some(*at))
                }
            });
            let hovered = reports_hover.then(|| shown.shown.iter().find(|row| row.hovered).map(|row| row.key)).flatten();
            (shown.events, hovered)
        });
        let (events, hovered) = shown.unwrap_or_default();
        let picked = events.into_iter().find_map(|event| match event {
            CollectionEvent::Activate(at) => rows.get(at).and_then(Entry::value).copied(),
            _ => None,
        });
        let preview = hovered
            .filter(|_| picked.is_none() && ui.closing(popup).is_none() && popup.is_open(cx))
            .and_then(|at| rows.get(at))
            .filter(|row| row.is_item() && row.is_enabled())
            .and_then(Entry::value)
            .copied()
            .and_then(|pick| self.checked_preset_preview(pick));
        self.preset_preview = hover_preview::follow(cx, preview);
        if let Some(pick) = picked {
            match pick {
                NumberPick::Number(value) => cx.set(V::of_number(self.settle_stored(value))),
                NumberPick::Choice(id) => {
                    if let Some(name) = V::from_name(id) {
                        cx.set(name);
                    }
                }
            }
            self.picked = Some(pick);
        }
    }

    pub(super) fn end_preset_preview(&mut self, cx: &mut Cx<'_, Self>) {
        self.preset_preview = hover_preview::follow(cx, None::<NumberPick>);
    }

    fn checked_preset_preview(&mut self, pick: NumberPick) -> Option<NumberPick> {
        let value = match pick {
            NumberPick::Number(value) => V::of_number(self.settle_stored(value)),
            NumberPick::Choice(id) => match V::from_name(id) {
                Some(value) => value,
                None => return Some(pick),
            },
        };
        let value = hover_preview::accepted(&mut self.value, value)?;
        value.named().map(NumberPick::Choice).or_else(|| value.number().filter(|value| value.is_finite()).map(NumberPick::Number))
    }

    pub(super) fn show_slider(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>, range: &RangeInclusive<f64>) {
        let popup = cx.popup("slider");
        let start = cx.value().and_then(NumberValue::number).unwrap_or_else(|| self.settle_stored((range.start() + range.end()) / 2.0));
        let mut shown = start;
        let name = cx.label();
        let step = self.step.filter(|_| self.snap_popup_slider).map(|step| self.to_stored(step));
        let (rule, scale) = (self.rule(), self.scale);
        let tooltip = self.popup_slider_tooltip.clone();
        let places = self.commit_places().filter(|_| !self.round_trip_f32 || self.whole_only);
        let restores = self.popup_slider_escape == PopupSliderEscape::Restore;
        // With `PopupSliderEscape::Restore`, Enter closes the slider as a press outside does, keeping the value.
        let overlay = if restores { Overlay::popover().dismiss(Dismiss::new().focus_left(true).enter(true)) } else { Overlay::popover() };
        // A restoring slider's pointer lands on the commit decimals the field rounds its value to, so the value the field
        // gives back is the one the drag proposed and the drag runs on; off that grid the slider would take the rounded
        // value for the host changing it under the drag and end the drag after its first step. A step whose stops all
        // lie on that grid keeps snapping the pointer to the step instead.
        let grid = places
            .filter(|_| restores)
            .map(|places| self.to_stored(10f64.powi(-i32::try_from(places).unwrap_or(i32::MAX))))
            .filter(|grid| step.is_none_or(|step| !stops_on_grid(step, range, *grid)));
        let placement_changed = cx.memory::<SliderOpening>().place != self.popup_slider_place;
        if slider_opening_needs_refresh(popup.is_open(cx), popup.changed(cx), placement_changed) {
            cx.memory::<SliderOpening>().value = start;
        }
        cx.memory::<SliderOpening>().place = self.popup_slider_place;
        let slider = |ui: &mut egui::Ui, _: &mut crate::contract::BodyCx<'_>| {
            let mut slider = Slider::new(Bind::bound(&mut shown), range.clone()).label(name.clone());
            if let Some(tooltip) = &tooltip {
                slider = slider.thumb_tooltip(tooltip.clone());
            }
            let slider = match grid {
                Some(grid) => slider.pointer_model_step(grid),
                None => slider,
            };
            match step {
                Some(step) => slider.step(step).show(ui),
                None => slider.show(ui),
            }
        };
        let edit = if self.popup_slider_place == PopupSliderPlace::UnderThumb
            && let Anchor::Rect(arrow) = ui.anchor_part(SLIDER)
        {
            let position = slider_opening_position(range, cx.memory::<SliderOpening>().value);
            let direction = if ui.is_rtl() { -1.0 } else { 1.0 };
            let owner_scale = cx
                .core
                .ctx
                .layer_transform_to_global(cx.response.layer_id)
                .map(|transform| transform.scaling)
                .filter(|scale| scale.is_finite() && *scale > 0.0)
                .unwrap_or(1.0);
            // Convert the slider's screen-point travel to the arrow's layer before placement clamps the strip.
            let shift = (0.5 - position) * cx.style.popup_slider_travel * direction / owner_scale;
            let place = Place::anchored(Anchor::Rect(arrow.translate(vec2(shift, 0.0))), Side::Below, Align::Center);
            let layer = Popover::new(name.clone(), Bind::given(true))
                .content_surface()
                .overlay(|_| overlay.place(place).min_width(MinWidth::None).body_scroll(false));
            ui.show_container(popup, layer, slider).and_then(|shown| shown.inner)
        } else {
            ui.show(popup, overlay, slider)
        };
        if !restores {
            let to_field = |value: f64| V::of_number(rule.settle(value * scale) / scale);
            if let Some(edit) = edit {
                cx.adopt(&edit, &V::of_number(start), |value, mine| *mine = to_field(*value));
            }
            return;
        }
        // A restoring slider rounds to the commit decimals, as a typed value does, so the field stores what it shows.
        let to_field = |value: f64| {
            let shown = value * scale;
            V::of_number(rule.settle(places.map_or(shown, |places| round_to(shown, places))) / scale)
        };
        // While the slider is open its changes are proposals of one gesture: Escape cancels it, putting back the value
        // from before the slider opened, and any other close (Enter, a press outside, the focus leaving) commits it.
        let mut escaped = false;
        for event in edit.iter().flat_map(|edit| edit.events.iter()) {
            match event {
                EditEvent::Update { value, .. } => cx.propose(to_field(*value)),
                EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => cx.propose(to_field(*after)),
                // A drag on the track takes Escape before the popup sees it: the slider cancels its drag, and that
                // cancels the whole edit too.
                EditEvent::Cancel { reason: CancelReason::Escape, .. } => escaped = true,
                // Any other cancel of the slider's own drag (the window lost focus, a second finger, a disabled part,
                // a removed or moved host) puts back the value from before the popup opened, as the slider did for
                // its drag; the popup stays open.
                EditEvent::Cancel { reason, .. } => cx.cancel(*reason),
                _ => {}
            }
        }
        if escaped {
            if matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update)) {
                cx.cancel(CancelReason::Escape);
            }
            popup.close(cx);
            return;
        }
        if matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update)) {
            match ui.closing(popup) {
                Some(CloseReason::Escape) => cx.cancel(CancelReason::Escape),
                Some(_) => cx.commit(),
                // A close queued from outside (a command, a modal) shuts the popup before it is shown: no reason comes
                // back, and the gesture still ends with the proposal. A gesture that runs with the popup closed all
                // along (typing) is not the slider's.
                None if popup.changed(cx) && !popup.is_open(cx) => cx.commit(),
                None => {}
            }
        }
    }
}

/// The preset rows as a collection source, keyed by position.
struct Presets<'a> {
    rows: &'a [Entry<NumberPick>],
    labels: &'a [Label],
}

/// Whether every value a slider stepping by `step` over `range` lands on passes for a multiple of `grid`: the step is
/// a usable one at least a grid wide, and the farthest such a value can lie from the grid passes for no distance at
/// all. That distance adds up the ends' distance from the grid, the step's, once for each stop of the range, and the
/// window near a stop in which the step snapping keeps a value as it is. The stops near zero count as the snapping
/// computes them from the range's start, with their own rounding: a stop far from zero has a tolerance that grows with
/// its size, so only the stops within the reach of that rounding can lie further from the grid than passes for none.
fn stops_on_grid(step: f64, range: &RangeInclusive<f64>, grid: f64) -> bool {
    // How near a stop, in steps, `craft_behavior::snap_to_step` keeps a value as it is.
    const NEAR_STOP: f64 = 1e-9;
    if !(step.is_finite() && step > 0.0 && grid.is_finite() && grid > 0.0) || (step / grid).round() < 1.0 {
        return false;
    }
    let off = |value: f64| {
        let ticks = value / grid;
        (ticks - ticks.round()).abs() * grid
    };
    let stops = ((range.end() - range.start()).abs() / step).max(1.0);
    // The stops near zero, as `snap_to_step` computes them from the range's lower end. Its rounding is a few units in
    // the last place of that end, and scatters over the stops: a stop passes for one on the grid within `same_in_f32`
    // of its own size, so every stop within the size where that tolerance, `f32`'s epsilon times the size, falls below
    // the rounding is checked, not only the two nearest zero. A window of more stops than a pass over is worth keeps
    // the grid.
    const WINDOW_STOPS: f64 = 10_000.0;
    let (low, high) = (range.start().min(*range.end()), range.start().max(*range.end()));
    if !(low.is_finite() && high.is_finite()) {
        return false;
    }
    let reach = 1.0 + 2.0 * low.abs() * (f64::EPSILON / f64::from(f32::EPSILON));
    let first = ((-reach - low) / step).floor().max(0.0);
    let last = ((reach - low) / step).ceil().min(((high - low) / step).ceil());
    // A range and step whose count of steps overflows leave a window that is no number: it keeps the grid too.
    let window = last - first + 1.0;
    if window.is_nan() || window > WINDOW_STOPS {
        return false;
    }
    let mut near_zero = 0.0f64;
    let mut count = first;
    while count <= last {
        near_zero = near_zero.max(off((low + count * step).clamp(low, high)));
        count += 1.0;
    }
    let farthest = off(*range.start()).max(off(*range.end())).max(near_zero) + off(step) * stops + NEAR_STOP * step;
    craft_behavior::same_in_f32(0.0, farthest)
}

impl DisplayOrder<usize> for Presets<'_> {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.rows.len()).then_some(*key)
    }

    fn is_section(&self, at: usize) -> bool {
        !self.rows[at].is_item()
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.labels[at].as_str()))
    }
}

impl ItemSource<usize> for Presets<'_> {}

fn slider_opening_position(range: &RangeInclusive<f64>, opening: f64) -> f32 {
    if !opening.is_finite() {
        return 0.5;
    }
    let position = SliderScale::Linear.position(range, opening) as f32;
    if position.is_finite() { position } else { 0.5 }
}

fn slider_opening_needs_refresh(is_open: bool, popup_changed: bool, placement_changed: bool) -> bool {
    is_open && (popup_changed || placement_changed)
}

#[cfg(test)]
mod tests {
    use super::{slider_opening_needs_refresh, slider_opening_position};

    #[test]
    fn non_finite_popup_opening_values_use_the_finite_midpoint() {
        let range = 0.0..=100.0;
        assert_eq!(slider_opening_position(&range, 75.0), 0.75);
        assert_eq!(slider_opening_position(&range, f64::NAN), 0.5);
        assert_eq!(slider_opening_position(&range, f64::INFINITY), 0.5);
    }

    #[test]
    fn changing_popup_slider_placement_refreshes_its_opening_value() {
        assert!(slider_opening_needs_refresh(true, false, true));
        assert!(!slider_opening_needs_refresh(false, false, true));
        assert!(!slider_opening_needs_refresh(true, false, false));
    }
}
