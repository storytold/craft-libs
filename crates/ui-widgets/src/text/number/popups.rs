//! The presets list and the popup slider of a number field.

use super::value::{NumberPick, NumberValue};
use super::{NumberField, PopupSliderEscape, round_to};
use crate::contract::overlay::Dismiss;
use crate::contract::{
    Bind, CollectionEvent, Cx, Edit as _, Entry, Overlay, OverlayUi, Overlays as _, Props as _, Show as _, ShowCollection as _, WordSetCx as _,
};
use crate::list::{List, ListRow};
use crate::runtime::env::Label;
use crate::runtime::overlay::CloseReason;
use crate::value_drag::Slider;
use craft_behavior::{CancelReason, DisplayOrder, EditEvent, GesturePhase, ItemSource, Selection};
use std::borrow::Cow;
use std::ops::RangeInclusive;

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
        let events = ui.show(popup, Overlay::dropdown().list(list), |ui, _| {
            let selection = marked.map_or_else(Selection::default, |at| Selection::new(vec![at], Some(at), Some(at)));
            let source = Presets { rows, labels: &labels };
            List::<usize>::options(name.clone())
                .id(list)
                .selection(Bind::given(selection))
                .show_items(ui, &source, &mut |at, _| {
                    if rows[*at].is_separator() {
                        ListRow::separator()
                    } else if rows[*at].is_heading() {
                        heading.row(labels[*at].clone())
                    } else {
                        ListRow::new(labels[*at].clone()).enabled(rows[*at].is_enabled()).option().check(marked == Some(*at))
                    }
                })
                .events
        });
        let picked = events.into_iter().flatten().find_map(|event| match event {
            CollectionEvent::Activate(at) => rows[at].value().copied(),
            _ => None,
        });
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

    pub(super) fn show_slider(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>, range: &RangeInclusive<f64>) {
        let popup = cx.popup("slider");
        let start = cx.value().and_then(NumberValue::number).unwrap_or_else(|| self.settle_stored((range.start() + range.end()) / 2.0));
        let mut shown = start;
        let name = cx.label();
        let step = self.step.filter(|_| self.snap_popup_slider).map(|step| self.to_stored(step));
        let (rule, scale) = (self.rule(), self.scale);
        let places = self.commit_places().filter(|_| !self.round_trip_f32 || self.whole_only);
        let restores = self.popup_slider_escape == PopupSliderEscape::Restore;
        // With `PopupSliderEscape::Restore`, Enter closes the slider as a press outside does, keeping the value.
        let overlay = if restores { Overlay::popover().dismiss(Dismiss::new().focus_left(true).enter(true)) } else { Overlay::popover() };
        // A restoring slider's pointer lands on the commit decimals the field rounds its value to, so the value the field
        // gives back is the one the drag proposed and the drag runs on; off that grid the slider would take the rounded
        // value for the host changing it under the drag and end the drag after its first step. A slider that snaps to
        // the field's step keeps its stops when every stop (the range's ends and the multiples of the step from its
        // start) is already on those decimals: the grid would take the place of the step's. Stops off them (a step of
        // 2.5 in whole numbers) would round away under the drag, so that slider keeps the grid.
        let on_places = |stored: f64| {
            let shown = stored * scale;
            places.is_none_or(|places| (round_to(shown, places) - shown).abs() <= 1e-9 * shown.abs().max(1.0))
        };
        // The slider drops a step that is not finite and positive, and a step that rounds to nothing has no stops the
        // field keeps; both keep the grid.
        let snaps = |step: f64| step.is_finite() && step > 0.0 && places.is_none_or(|places| round_to(step * scale, places).abs() > 0.0);
        // A step's distance from the decimals adds up over its stops, and the slider computes each stop from the range's
        // start, which costs a few units in the last place of the range's largest end: the farthest stop has to stay on
        // the decimals too. The slider takes the field's rounded value for its own while the two agree as `same_in_f32`
        // says, in the stored unit the slider runs in; a stop may lie near zero, where that tolerance is smallest, so
        // every stop has to keep within it, and within half a decimal grid step (which the field would round to another
        // number). That tolerance grows with the stop's own size, and so does the stop's rounding error (the range's
        // start plus the stop's size), so a stop is checked against the tolerance of its own size: the range's start,
        // its end, and the point nearest zero, where the tolerance is smallest.
        let drift_kept = |step: f64| {
            places.is_none_or(|places| {
                let grid = 10f64.powi(-i32::try_from(places).unwrap_or(i32::MAX)) / scale.abs();
                let (start, end) = (*range.start(), *range.end());
                let drift = (round_to(step * scale, places) - step * scale).abs() / scale.abs();
                let kept = |at: f64| {
                    let stops = ((at - start).abs() / step).ceil();
                    let rounding = 4.0 * f64::EPSILON * start.abs().max(at.abs());
                    let tolerance = (4.0 * f64::from(f32::EPSILON) * at.abs().max(1.0)).min(grid / 2.0);
                    drift * stops + rounding <= tolerance
                };
                let nearest_zero = 0.0f64.clamp(start.min(end), start.max(end));
                kept(start) && kept(end) && kept(nearest_zero)
            })
        };
        let stops_kept =
            step.is_some_and(|step| snaps(step) && on_places(step) && drift_kept(step) && on_places(*range.start()) && on_places(*range.end()));
        let grid = places.filter(|_| restores && !stops_kept).map(|places| self.to_stored(10f64.powi(-i32::try_from(places).unwrap_or(i32::MAX))));
        let edit = ui.show(popup, overlay, |ui, _| {
            let slider = Slider::new(Bind::bound(&mut shown), range.clone()).label(name.clone());
            let slider = match grid {
                Some(grid) => slider.pointer_model_step(grid),
                None => slider,
            };
            match step {
                Some(step) => slider.step(step).show(ui),
                None => slider.show(ui),
            }
        });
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
