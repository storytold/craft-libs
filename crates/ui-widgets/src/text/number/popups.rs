//! The presets list and the popup slider of a number field.

use super::value::{NumberPick, NumberValue};
use super::{NumberField, OffsetPrecision, PopupSliderEscape, PopupSliderPlace, RestoreSliderFocus, SLIDER, round_to, whole_bounds, whole_step};
use crate::contract::overlay::{Anchor, Dismiss, Place, PopupHandle};
use crate::contract::{
    Bind, CollectionEvent, Cx, Edit as _, Entry, Overlay, OverlayUi, Overlays as _, Pad, Pointer as _, Props as _, Remember as _, Show as _,
    ShowCollection as _, WordSetCx as _,
};
use crate::list::{List, ListRow};
use crate::pickers::hover_preview;
use crate::runtime::env::Label;
use crate::runtime::overlay::CloseReason;
use crate::value_drag::track::Committed;
use crate::value_drag::{Slider, SliderScale};
use craft_behavior::overlay::{Align, MinWidth, Side};
use craft_behavior::{CancelReason, DisplayOrder, EditEvent, EditEvents, GesturePhase, ItemSource, Mixed, Selection};
use egui::vec2;
use std::borrow::Cow;
use std::ops::RangeInclusive;

/// Keep the track still while a drag changes the number. Reopening anchors it to the new value, or to the middle of the
/// track while the field has no finite number.
#[derive(Clone, Copy, Default)]
struct SliderOpening(Option<f64>);

/// The semantic target whose popup gesture and rollback snapshots belong to this field.
#[derive(Clone, Default)]
struct SliderTarget {
    seen: bool,
    key: Option<egui::IdSalt>,
}

/// Whether the popup slider has a gesture still running in its number field: one adopted from a keep-last slider, or
/// the one a restoring slider's proposals make.
#[derive(Clone, Default)]
struct AdoptedSliderGesture(bool);

/// The slider the popup showed last.
#[derive(Clone, Default)]
struct ShownSlider(Option<egui::Id>);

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
            // A held row that is disabled keeps its check mark but takes no lead, so the list opens on an enabled row.
            let selection =
                marked.filter(|at| rows[*at].is_enabled()).map_or_else(Selection::default, |at| Selection::new(vec![at], Some(at), Some(at)));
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
            // A field that keeps typed text as a draft ends it with the pick, also where the pick leaves the value as
            // it is: the draft would otherwise commit over the explicit pick at the next Enter. A pick that changes
            // the value ended the draft already, and a field applying typed text has no draft held back.
            if self.commit_typed {
                cx.set_draft(None);
            }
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

    /// Drops the old target's slider state when the edit target changed since the last pass. Returns whether that
    /// closed the old target's popup. An opening asked for in this pass, over a closed popup, is the new target's.
    fn retire_old_slider(&self, cx: &mut Cx<'_, Self>, popup: PopupHandle) -> bool {
        let target = cx.memory::<SliderTarget>();
        let changed = target.seen && target.key != self.options.edit_target;
        *target = SliderTarget { seen: true, key: self.options.edit_target };
        if !changed {
            return false;
        }
        // The text part retired the parent edit. Never adopt the old child or its rollback into the new binding.
        *cx.memory::<SliderStep<V>>() = SliderStep::default();
        cx.memory::<AdoptedSliderGesture>().0 = false;
        let began_open = popup.is_open(cx) != popup.changed(cx);
        if began_open {
            popup.close_and_refresh(cx);
        }
        began_open
    }

    /// Takes up what the last pass kept of the slider: its running gesture and the steps of its session. Returns whether
    /// the slider opened since then.
    fn resume_slider(&mut self, cx: &mut Cx<'_, Self>, open: bool) -> bool {
        // The slider's gesture can end in a pass in which the slider itself reports nothing. A restoring slider notes
        // its gesture again in each pass it runs on, and a gesture never outlives an open slider.
        let gesture = cx.memory::<AdoptedSliderGesture>();
        self.slid = gesture.0;
        if !open || self.popup_slider_escape == PopupSliderEscape::Restore {
            gesture.0 = false;
        }
        let arrow_held = cx.part_if_declared(SLIDER).is_some_and(|arrow| arrow.press.phase.button_down());
        // A session is one opening of the slider: a snapshot never outlives it, however the slider closed.
        let session = cx.memory::<SliderStep<V>>();
        let opening = open && !session.open;
        if opening || !open {
            *session = SliderStep { open, ..SliderStep::default() };
        }
        session.arrow_held = arrow_held;
        // Without the option nothing is saved, and a value saved while it was on is dropped, so turning it back on
        // later does not bring an older step back.
        if !self.popup_slider_escape_undoes_step {
            session.gesture_from = None;
            session.before = None;
        }
        opening
    }

    /// Closes the popup of a slider the field no longer has and commits a running drag of the slider or of its arrow,
    /// which sees no release any more. A wheel run or a typed edit of the field goes on. A slider shown again later
    /// starts closed.
    pub(super) fn end_removed_slider(&mut self, cx: &mut Cx<'_, Self>) {
        // A press on the arrow of an open slider closes the popup and still drags the value.
        let session = cx.recall::<SliderStep<V>>();
        if !session.open && !session.arrow_held {
            return;
        }
        self.slid = std::mem::take(&mut cx.memory::<AdoptedSliderGesture>().0);
        if (self.slid || session.arrow_held) && matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update)) {
            cx.commit_and_block_held_scrub();
            self.arrow_dragged = session.arrow_held;
        }
        *cx.memory::<SliderStep<V>>() = SliderStep::default();
        cx.popup("slider").close_and_refresh(cx);
    }

    pub(super) fn show_slider(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>, range: &RangeInclusive<f64>) {
        let popup = cx.popup("slider");
        if self.retire_old_slider(cx, popup) {
            return;
        }
        let open = popup.is_open(cx);
        let held = cx.value().cloned();
        let opening = self.resume_slider(cx, open);
        // A field with no finite number shows the slider without a thumb. Its first step counts from the middle
        // of the slider range, clamped to the field's range.
        let number = held.as_ref().and_then(NumberValue::number).filter(|number| number.is_finite());
        let start = number.unwrap_or_else(|| self.settle_stored(range.start().midpoint(*range.end())));
        let before: Mixed<f64> = number.map_or(Mixed::Mixed, Mixed::Same);
        let mut shown = before;
        let name = cx.label();
        let step = self.shown_step().filter(|_| self.snap_popup_slider);
        let restores = self.popup_slider_escape == PopupSliderEscape::Restore;
        let (mut rule, scale) = (self.rule(), self.scale);
        let (range, step, bounds_lost) = if self.whole_only {
            let start = self.to_shown(*range.start());
            let end = self.to_shown(*range.end());
            (rule.low, rule.high) = (start.min(end).max(rule.low), start.max(end).min(rule.high));
            let (first, last) = whole_bounds(rule.low, rule.high, scale);
            if first > last {
                if !open || opening {
                    // An outside close can dispose of the popup before this pass sees the lost bounds.
                    if restores {
                        Self::settle_slider_close(ui, cx, popup);
                    }
                    popup.close(cx);
                    return;
                }
                // Let the open overlay and its child handle Escape before closing and settling the edit.
                (range.clone(), step.map(|step| self.to_stored(step)), true)
            } else {
                let whole_step = whole_step(step.unwrap_or(1.0));
                (self.to_stored(first)..=self.to_stored(last), Some(self.to_stored(whole_step)), false)
            }
        } else {
            (range.clone(), step.map(|step| self.to_stored(step)), false)
        };
        let tooltip = self.popup_slider_tooltip.clone();
        let places = self.commit_places().filter(|_| !self.round_trip_f32 || self.whole_only);
        // With `PopupSliderEscape::Restore`, Enter closes the slider as a press outside does, keeping the value.
        let mut overlay = if restores { Overlay::popover().dismiss(Dismiss::new().focus_left(true).enter(true)) } else { Overlay::popover() };
        if self.popup_slider_close_on_enter {
            overlay.dismiss = overlay.dismiss.enter(true);
        }
        // A restoring slider's pointer lands on the commit decimals the field rounds its value to, so the value the field
        // gives back is the one the drag proposed and the drag runs on; off that grid the slider would take the rounded
        // value for the host changing it under the drag and end the drag after its first step. A step whose stops all
        // lie on that grid keeps snapping the pointer to the step instead.
        let grid = places
            .filter(|_| restores)
            .map(|places| self.to_stored(10f64.powi(-i32::try_from(places).unwrap_or(i32::MAX))))
            .filter(|grid| step.is_none_or(|step| !stops_on_grid(step, &range, *grid)));
        let slider = |ui: &mut egui::Ui, _: &mut crate::contract::BodyCx<'_>| {
            let mut slider =
                Slider::new(Bind::bound_mixed(&mut shown), range.clone()).label(name.clone()).page_keys(!self.dialog_step_keys).mixed_start(start);
            if let Some(tooltip) = &tooltip {
                slider = slider.thumb_tooltip(tooltip.clone());
            }
            let shows_decimals = self.codec.is_none()
                && self.fixed_decimals.is_none()
                && self.truncate_display.is_none()
                && self.lengths.is_none()
                && !self.round_trip_f32;
            if let Some(decimals) = self.display_max_decimals.or(self.typing_decimals).filter(|_| shows_decimals) {
                slider = slider.text_decimals(decimals.min(12));
            }
            // The typed decimals count the shown unit, not the slider's.
            if let Some(decimals) = self.typed_places().filter(|_| self.lengths.is_none() && self.scale == 1.0) {
                slider = slider.typed_decimals(decimals);
            }
            // A restoring slider's value is rounded to the commit decimals of the shown unit and held to the field's range,
            // and then rounded to the decimals the host keeps.
            if let Some(places) = places.filter(|_| restores) {
                slider = slider.committed(Committed { places, scale, low: rule.low, high: rule.high });
            }
            if let OffsetPrecision::Stored(Some(decimals)) = self.offset_precision {
                slider = slider.stored_decimals(decimals);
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
        // What an app's hook made of the slider's last proposal is the drag's own value.
        let shown_slider = cx.memory::<ShownSlider>().0;
        cx.settle_child_gesture(shown_slider, &before);
        let mut edit = if self.popup_slider_place == PopupSliderPlace::UnderThumb
            && let Anchor::Rect(arrow) = ui.anchor_part(SLIDER)
        {
            if popup.is_open(cx) && popup.changed(cx) {
                cx.memory::<SliderOpening>().0 = number;
            }
            let opened_at = cx.memory::<SliderOpening>().0;
            let position = opened_at.map_or(0.5, |value| SliderScale::Linear.position(&range, value) as f32);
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
            // The strip hangs from the arrow itself, shifted by an offset: an anchor moved off the arrow made the
            // arrow's own press a press outside the strip, which closed it at once (photocraft#19642). Placement
            // clamps the shifted strip inside the room again, so it stays on screen.
            let place = Place::anchored(Anchor::Rect(arrow), Side::Below, Align::Center).offset(vec2(shift, 0.0));
            // The popup's own body, with no padding around the slider: a strip as high as the slider.
            ui.show(popup, overlay.place(place).min_width(MinWidth::None).pad(Pad::None), slider)
        } else {
            ui.show(popup, overlay, slider)
        };
        cx.memory::<ShownSlider>().0 = edit.as_ref().map(|edit| edit.response.id);
        self.slid |= edit.as_ref().is_some_and(|edit| !edit.events.is_empty());
        let closes_on_enter = self.popup_slider_close_on_enter && ui.closing(popup) == Some(CloseReason::Enter);
        if closes_on_enter {
            // The field has already updated this pass. Return focus and select its text on the next pass.
            cx.memory::<RestoreSliderFocus>().0 = true;
            crate::runtime::frame::request_repaint(&cx.core.ctx);
        }
        if bounds_lost {
            let overlay_escape = ui.closing(popup) == Some(CloseReason::Escape);
            let cancellation = edit.iter().flat_map(|edit| edit.events.iter()).find_map(|event| match event {
                EditEvent::Cancel { reason, .. } => Some(*reason),
                _ => None,
            });
            self.finish_slider_without_bounds(cx, restores, overlay_escape, cancellation);
            popup.close_and_refresh(cx);
            return;
        }
        let whole = self.whole_only;
        if !restores {
            // A whole-only slider hands back whole shown numbers.
            let to_field = |value: f64| {
                let shown = value * scale;
                V::of_number(self.store_landing(rule.settle(if whole { shown.round() } else { shown })))
            };
            let running = match edit.as_ref().and_then(|edit| edit.events.last()) {
                Some(EditEvent::Begin { .. } | EditEvent::Update { .. }) => true,
                Some(_) => false,
                None => cx.memory::<AdoptedSliderGesture>().0,
            };
            if closes_on_enter {
                match edit.as_mut().map(|edit| &mut edit.events) {
                    Some(events) if !events.is_empty() => {
                        // Adopt a closing pass's newest proposal as the terminal event. The slider may already
                        // have emitted a Commit, Cancel or Set of its own, which should pass through unchanged.
                        if let Some(EditEvent::Update { id, value, .. }) = events.last() {
                            events.push(EditEvent::commit(*id, before, *value));
                        }
                    }
                    // The child won't see the eventual pointer release. Its last proposal was adopted earlier.
                    _ if matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update)) => cx.commit_and_block_held_scrub(),
                    _ => {}
                }
            }
            let continues = running && !closes_on_enter && popup.is_open(cx);
            cx.memory::<AdoptedSliderGesture>().0 = continues;
            let closing = ui.closing(popup);
            if let Some(mut edit) = edit {
                if self.popup_slider_escape_undoes_step {
                    note_slider_steps(cx.memory::<SliderStep<V>>(), held, &mut edit.events, closing == Some(CloseReason::Escape));
                }
                cx.adopt(&edit, &V::of_number(start), |value, mine| {
                    *mine = if whole { to_field(*value) } else { V::of_number(self.settle_stored(*value)) }
                });
            }
            // After the adopted edits, so no step of this pass lands on top of the restore.
            match closing {
                Some(CloseReason::Escape) => self.restore_before_step(cx),
                Some(_) => cx.memory::<SliderStep<V>>().before = None,
                None => {}
            }
            return;
        }
        // A restoring slider rounds to the commit decimals, as a typed value does, so the field stores what it shows.
        let to_field = |value: f64| {
            let shown = value * scale;
            let shown = if whole { shown.round() } else { shown };
            V::of_number(self.store_landing(rule.settle(places.map_or(shown, |places| round_to(shown, places)))))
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
        Self::settle_slider_close(ui, cx, popup);
        let running = matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update));
        cx.memory::<AdoptedSliderGesture>().0 = self.slid && running && popup.is_open(cx);
    }

    fn finish_slider_without_bounds(&mut self, cx: &mut Cx<'_, Self>, restores: bool, overlay_escape: bool, cancellation: Option<CancelReason>) {
        let adopted = std::mem::take(&mut cx.memory::<AdoptedSliderGesture>().0);
        if (restores || adopted) && matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update)) {
            if let Some(reason) = cancellation.or((restores && overlay_escape).then_some(CancelReason::Escape)) {
                cx.cancel(reason);
            } else {
                cx.commit_and_block_held_scrub();
            }
        }
        if overlay_escape && !restores {
            self.restore_before_step(cx);
        }
    }

    fn settle_slider_close(ui: &OverlayUi<'_>, cx: &mut Cx<'_, Self>, popup: PopupHandle) {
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
    for offset in 0..window as u32 {
        let count = first + f64::from(offset);
        near_zero = near_zero.max(off((low + count * step).clamp(low, high)));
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

    /// A disabled preset never takes the lead, so neither the keyboard nor an assistive action picks it, as a press on
    /// its dimmed row does not.
    fn enabled(&self, at: usize) -> bool {
        self.rows[at].is_enabled()
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.labels[at].as_str()))
    }
}

impl ItemSource<usize> for Presets<'_> {}

impl<V: NumberValue + 'static> NumberField<'_, V> {
    /// Escape's one restore of the value from before the slider's last step, and only with
    /// `popup_slider_escape_undoes_step`. A finite number is kept inside the field's current range, as when adopting a
    /// step. A blank, a name, or a non-finite number comes back as it was. The saved value is used up either way.
    fn restore_before_step(&self, cx: &mut Cx<'_, Self>) {
        let saved = cx.memory::<SliderStep<V>>().before.take();
        let Some(Some(before)) = saved.filter(|_| self.popup_slider_escape_undoes_step) else { return };
        let before = match before.number().filter(|number| number.is_finite()) {
            Some(number) => V::of_number(self.settle_stored(number)),
            None => before,
        };
        cx.set(before);
    }
}

/// Saves, for `popup_slider_escape_undoes_step`, the value from before the slider's last finished step in this pass's
/// events. With `escaped`, the pass's own last step is dropped instead: the field never takes it, since a restore set
/// here would land before the adopted step, and a finished drag ends as cancelled, back at its start.
fn note_slider_steps<V: NumberValue>(session: &mut SliderStep<V>, held: Option<V>, events: &mut EditEvents<f64>, escaped: bool) {
    // The events in order, with the field's value as each one finds it: the pass-start value until the first step
    // lands, then that step's number. Only the first step in a pass can start without a finite number.
    let mut current = held;
    let mut last_step = None;
    for (at, event) in events.iter().enumerate() {
        match event {
            // A drag reads the field when it begins; it may finish passes later, after the field took its values.
            EditEvent::Begin { .. } => session.gesture_from = Some(current.clone()),
            EditEvent::Commit { before, after, .. } | EditEvent::Set { before, after, .. } => {
                let from = match event {
                    EditEvent::Commit { .. } => session.gesture_from.take().unwrap_or_else(|| current.clone()),
                    _ => current.clone(),
                };
                // A blank, a name, or a non-finite number comes back as it was. A finite number is saved as the
                // slider read it and settled under the field's range when restored.
                let no_finite_number = from.as_ref().is_some_and(|value| value.number().is_none_or(|number| !number.is_finite()));
                // A step from a mixed value saves nothing: no edit makes the value mixed again, so Escape keeps the step.
                session.before = match before {
                    _ if no_finite_number => Some(from),
                    Mixed::Same(before) => Some(Some(V::of_number(*before))),
                    Mixed::Mixed => None,
                };
                current = Some(V::of_number(*after));
                last_step = Some(at);
            }
            _ => {}
        }
    }
    if let Some(at) = last_step.filter(|_| escaped) {
        session.before = None;
        let mut kept = EditEvents::new();
        for (index, event) in events.iter().enumerate() {
            match (index == at, event) {
                (false, _) => kept.push(event.clone()),
                (true, EditEvent::Commit { id, before, .. }) => {
                    kept.push(EditEvent::cancel(*id, CancelReason::Escape, Some(*before)));
                }
                (true, _) => {}
            }
        }
        *events = kept;
    }
}

/// The value the popup slider held before its last finished drag or arrow step, while it is open: Escape puts it back
/// (`NumberField::popup_slider_escape_undoes_step`).
#[derive(Clone)]
struct SliderStep<V> {
    /// Whether the slider was open in the last pass, so a fresh opening starts with no snapshot.
    open: bool,
    /// Whether the slider's arrow was held in the last pass: its drag is the field's own scrub.
    arrow_held: bool,
    /// The field's value when the running drag began, until it finishes.
    gesture_from: Option<Option<V>>,
    /// `Some` once a step finished in this session, unless the last one started from a mixed value; inside, the field's value before it, a number as the slider read
    /// it (`None` when the field had no value to read). Only kept while `popup_slider_escape_undoes_step` is on.
    before: Option<Option<V>>,
}

impl<V> Default for SliderStep<V> {
    fn default() -> Self {
        SliderStep { open: false, arrow_held: false, gesture_from: None, before: None }
    }
}
