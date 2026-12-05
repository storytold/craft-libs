//! The presets list and the popup slider of a number field.

use super::NumberField;
use super::value::{NumberPick, NumberValue};
use crate::contract::{
    Bind, CollectionEvent, Cx, Edit as _, Entry, Overlay, OverlayUi, Overlays as _, Props as _, Remember as _, Show as _, ShowCollection as _,
    WordSetCx as _,
};
use crate::list::{List, ListRow};
use crate::runtime::env::Label;
use crate::runtime::overlay::CloseReason;
use crate::value_drag::Slider;
use craft_behavior::{CancelReason, DisplayOrder, EditEvent, EditEvents, ItemSource, Mixed, Selection};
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
                        ListRow::new(labels[*at].clone()).heading()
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
        // A session is one opening of the slider: a snapshot never outlives it, however the slider closed.
        let open = popup.is_open(cx);
        let held = cx.value().cloned();
        let session = cx.memory::<SliderStep<V>>();
        if open && !session.open {
            *session = SliderStep { open: true, gesture_from: None, before: None };
        } else if !open {
            *session = SliderStep::default();
        }
        let start = cx.value().and_then(NumberValue::number).unwrap_or_else(|| self.settle_stored((range.start() + range.end()) / 2.0));
        let mut shown = start;
        let name = cx.label();
        let step = self.step.filter(|_| self.snap_popup_slider).map(|step| self.to_stored(step));
        let (rule, scale) = (self.rule(), self.scale);
        let edit = ui.show(popup, Overlay::popover(), |ui, _| {
            let slider = Slider::new(Bind::bound(&mut shown), range.clone()).label(name.clone());
            match step {
                Some(step) => slider.step(step).show(ui),
                None => slider.show(ui),
            }
        });
        // The field's own number for a slider number, as adopting a step writes it.
        let settle = |number: f64| rule.settle(number * scale) / scale;
        let closing = ui.closing(popup);
        let escaped = matches!(closing, Some(CloseReason::Escape));
        if let Some(mut edit) = edit {
            if self.popup_slider_escape_undoes_step {
                let session = cx.memory::<SliderStep<V>>();
                // The events in order, with the field's value as each one finds it: the pass-start value until the first
                // step lands, then that step's number. So of several steps in one pass only the first can start from a
                // value with no number (a blank, a name); the later ones start from the number before them.
                let mut current = held.clone();
                let mut last_step = None;
                for (at, event) in edit.events.iter().enumerate() {
                    match event {
                        // A drag reads the field when it begins; it may finish passes later, after the field took its values.
                        EditEvent::Begin { .. } => session.gesture_from = Some(current.clone()),
                        EditEvent::Commit { before, after, .. } | EditEvent::Set { before, after, .. } => {
                            let from = match event {
                                EditEvent::Commit { .. } => session.gesture_from.take().unwrap_or_else(|| current.clone()),
                                _ => current.clone(),
                            };
                            // A value with no number comes back as it was, not as the slider's stand-in number.
                            let no_number = from.as_ref().is_some_and(|value| value.number().is_none());
                            if no_number {
                                session.before = Some(from);
                            } else if let Mixed::Same(before) = before {
                                session.before = Some(Some(V::of_number(settle(*before))));
                            }
                            current = Some(V::of_number(settle(*after)));
                            last_step = Some(at);
                        }
                        _ => {}
                    }
                }
                // Escape in the pass of the step it undoes: the field never takes the step, since a restore set here
                // would land before the adopted step. A finished drag ends as cancelled, back at its start.
                if let Some(at) = last_step.filter(|_| escaped) {
                    session.before = None;
                    let mut kept = EditEvents::new();
                    for (index, event) in edit.events.iter().enumerate() {
                        match (index == at, event) {
                            (false, _) => kept.push(event.clone()),
                            (true, EditEvent::Commit { id, before, .. }) => {
                                kept.push(EditEvent::cancel(*id, CancelReason::Escape, Some(*before)));
                            }
                            (true, _) => {}
                        }
                    }
                    edit.events = kept;
                }
            }
            cx.adopt(&edit, &V::of_number(start), |value, mine| *mine = V::of_number(settle(*value)));
        }
        match closing {
            Some(CloseReason::Escape) => {
                if let Some(Some(before)) = cx.memory::<SliderStep<V>>().before.take() {
                    cx.set(before);
                }
            }
            Some(_) => cx.memory::<SliderStep<V>>().before = None,
            None => {}
        }
    }
}

/// The value the popup slider held before its last finished drag or arrow step, while it is open: Escape puts it back
/// (`NumberField::popup_slider_escape_undoes_step`).
#[derive(Clone)]
struct SliderStep<V> {
    /// Whether the slider was open in the last pass, so a fresh opening starts with no snapshot.
    open: bool,
    /// The field's value when the running drag began, until it finishes.
    gesture_from: Option<Option<V>>,
    /// `Some` once a step finished in this session; inside, the field's value before it (`None` when the field had
    /// no value to read).
    before: Option<Option<V>>,
}

impl<V> Default for SliderStep<V> {
    fn default() -> Self {
        SliderStep { open: false, gesture_from: None, before: None }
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
