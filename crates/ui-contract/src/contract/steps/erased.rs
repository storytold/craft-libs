//! The value steps' view of a component: what steps 9, 11 and 15 call of its value, its binding and its scrub.
//! `StepsOf` is written once per value type, and the step bodies that take `&mut dyn ValueSteps` compile once rather
//! than once per component type.

use super::apply::ValueEdit;
use crate::contract::cx::{CxCore, ValueCx, gesture_key};
use crate::contract::{BindMut, Component, Cx, Scrub, Validity, ValueOf};
use craft_behavior::{CancelReason, Gesture, GesturePhase, Mixed, PartRef, PressState, Value, ValueDrag};

/// What a component lends the value steps of its value type: its binding and its scrub.
pub(crate) trait Bound<V> {
    /// `Component::bind`.
    fn bind_of(&mut self) -> Option<BindMut<'_, V>>;
    /// `Component::scrub`.
    fn scrub_of(&self) -> Option<Scrub<V>>;
}

impl<C: Component> Bound<ValueOf<C>> for C {
    #[inline(never)]
    fn bind_of(&mut self) -> Option<BindMut<'_, ValueOf<C>>> {
        self.bind()
    }

    #[inline(never)]
    fn scrub_of(&self) -> Option<Scrub<ValueOf<C>>> {
        self.scrub()
    }
}

/// A scrub's sources, borrowed from the scrub apart from its value type.
pub(crate) struct ScrubSources<'s> {
    pub(crate) drag: &'s ValueDrag,
    pub(crate) by_label: bool,
    pub(crate) on_field: bool,
    pub(crate) parts: &'s [(PartRef, ValueDrag)],
}

impl<'s> ScrubSources<'s> {
    pub(crate) fn of<V>(scrub: &'s Scrub<V>) -> Self {
        ScrubSources { drag: &scrub.drag, by_label: scrub.by_label, on_field: scrub.on_field, parts: &scrub.parts }
    }
}

/// What the value steps call of a component's value, its binding and its scrub.
pub(crate) trait ValueSteps<'a> {
    fn core(&mut self) -> &mut CxCore<'a>;
    fn core_ref(&self) -> &CxCore<'a>;
    /// `Edit::gesture`.
    fn gesture(&self) -> Option<GesturePhase>;
    /// Whether the gesture stays canceled until its press is released.
    fn gesture_dead(&mut self) -> bool;
    /// `Edit::begin` for a scrub's drag. A wheel run still running (a notch in the frame of the press) is committed
    /// first, as a press ends one, so the drag's edit is its own and the wheel's end does not commit it.
    fn begin(&mut self);
    /// `Edit::commit`.
    fn commit(&mut self);
    /// `Edit::cancel`.
    fn cancel(&mut self, reason: CancelReason);
    /// Sets the binding's reset value, unless the value is already that.
    fn reset(&mut self);
    /// A gesture canceled under its press is live again once `held` is false: no press from an earlier pass is down. A
    /// gesture canceled in the pass its press was `released` in is live again from the next pass on, so the release changes
    /// nothing.
    fn revive_gesture(&mut self, held: bool, released: bool);
    /// Reads the component's scrub and keeps it for `kept_scrub`, `scrub_start` and `scrub_to`. False without one.
    fn read_scrub(&mut self) -> bool;
    /// The sources of the scrub `read_scrub` kept, with the pass core beside them. `None` before a scrub was kept.
    fn kept_scrub(&mut self) -> Option<(ScrubSources<'_>, &mut CxCore<'a>)>;
    /// Reads the component's scrub again and returns the press that carries it with the drag it scrubs by
    /// (`label::press_of`). The kept scrub stays as it is.
    fn scrub_press(&mut self) -> Option<(PressState, ValueDrag)>;
    /// The number the kept scrub reads off the shown value. 0 without a kept scrub or a shown value.
    fn scrub_start(&self) -> f64;
    /// Whether the shown value is one value, not mixed.
    fn is_single(&self) -> bool;
    /// Proposes the value the kept scrub makes of `at`, for a scrub that started from `start`. A `stepped` drag that is
    /// at its start proposes the very value the gesture began with, and nothing while it proposed nothing else.
    fn scrub_to(&mut self, start: f64, at: f64, stepped: bool);
    /// The child edits adopted with `Edit::adopt` join the pass's events.
    fn adopt_children(&mut self);
    /// Steps 11 and 15: the events not yet applied are written to the binding.
    fn apply_values(&mut self) -> ValueEdit;
}

/// The value steps' view of a component whose value is a `V`.
pub(crate) struct StepsOf<'r, 'a, V> {
    pub(crate) vals: ValueCx<'r, 'a, V>,
    pub(crate) applied: &'r mut usize,
    pub(crate) validity: &'r mut Validity<V>,
    pub(crate) refused_set: &'r mut Option<Mixed<V>>,
    pub(crate) settled: &'r mut Option<Mixed<V>>,
    pub(crate) comp: &'r mut dyn Bound<V>,
    scrub: Option<Scrub<V>>,
}

impl<'a, C: Component> Cx<'a, C> {
    /// The value steps' view of this `Cx` and `comp`.
    pub(crate) fn steps<'r>(&'r mut self, comp: &'r mut C) -> StepsOf<'r, 'a, ValueOf<C>> {
        StepsOf {
            vals: ValueCx {
                core: &mut *self.core,
                shown: &mut self.shown,
                mixed: &mut self.mixed,
                events: &mut self.events,
                shown_before_edits: &mut self.shown_before_edits,
            },
            applied: &mut self.applied,
            validity: &mut self.validity,
            refused_set: &mut self.refused_set,
            settled: &mut self.settled,
            comp,
            scrub: None,
        }
    }
}

impl<'a, V: Value> ValueSteps<'a> for StepsOf<'_, 'a, V> {
    fn core(&mut self) -> &mut CxCore<'a> {
        self.vals.core
    }

    fn core_ref(&self) -> &CxCore<'a> {
        self.vals.core
    }

    #[inline(never)]
    fn gesture(&self) -> Option<GesturePhase> {
        self.vals.gesture()
    }

    #[inline(never)]
    fn gesture_dead(&mut self) -> bool {
        let slot = gesture_key(self.vals.core.id);
        self.vals.core.memory.shown::<Gesture<V>>(slot).dead
    }

    #[inline(never)]
    fn begin(&mut self) {
        let slot = gesture_key(self.vals.core.id);
        if self.vals.core.memory.shown::<Gesture<V>>(slot).wheel {
            self.vals.commit();
        }
        self.vals.begin();
    }

    #[inline(never)]
    fn commit(&mut self) {
        self.vals.commit();
    }

    #[inline(never)]
    fn cancel(&mut self, reason: CancelReason) {
        self.vals.cancel(reason);
    }

    #[inline(never)]
    fn reset(&mut self) {
        if let Some(reset) = self.comp.bind_of().and_then(|bind| bind.reset_value().cloned())
            && self.vals.value() != Some(&reset)
        {
            self.vals.set(reset);
        }
    }

    #[inline(never)]
    fn revive_gesture(&mut self, held: bool, released: bool) {
        let slot = gesture_key(self.vals.core.id);
        let ending = released && self.vals.gesture() == Some(GesturePhase::Cancel);
        let gesture = self.vals.core.memory.shown::<Gesture<V>>(slot);
        if gesture.dead && !held && !ending {
            gesture.dead = false;
        }
    }

    #[inline(never)]
    fn read_scrub(&mut self) -> bool {
        self.scrub = self.comp.scrub_of();
        self.scrub.is_some()
    }

    #[inline(never)]
    fn kept_scrub(&mut self) -> Option<(ScrubSources<'_>, &mut CxCore<'a>)> {
        let scrub = self.scrub.as_ref()?;
        Some((ScrubSources::of(scrub), &mut *self.vals.core))
    }

    #[inline(never)]
    fn scrub_press(&mut self) -> Option<(PressState, ValueDrag)> {
        let scrub = self.comp.scrub_of()?;
        super::label::press_of(&ScrubSources::of(&scrub), self.vals.core)
    }

    #[inline(never)]
    fn scrub_start(&self) -> f64 {
        let Some(scrub) = &self.scrub else { return 0.0 };
        self.vals.value().map_or(0.0, |value| (scrub.read)(value))
    }

    #[inline(never)]
    fn is_single(&self) -> bool {
        self.vals.value().is_some()
    }

    #[inline(never)]
    fn scrub_to(&mut self, start: f64, at: f64, stepped: bool) {
        let Some(scrub) = &self.scrub else { return };
        if stepped && at == start {
            let slot = gesture_key(self.vals.core.id);
            let Gesture { before, proposal, .. } = self.vals.core.memory.recall::<Gesture<V>>(slot);
            // A wheel notch during the drag can have moved its start.
            if let Some(Mixed::Same(before)) = before.filter(|before| before.same().is_some_and(|before| (scrub.read)(before) == start)) {
                if proposal.is_some() {
                    self.vals.take_proposal(before);
                }
                return;
            }
        }
        let next = if stepped {
            scrub.stepped_write.as_ref().map_or_else(|| (scrub.write)(start, at), |write| write(at))
        } else {
            let write = scrub.part_write.as_ref().filter(|_| super::label::part_pressed(&scrub.parts, self.vals.core)).unwrap_or(&scrub.write);
            write(start, at)
        };
        self.vals.take_proposal(next);
    }

    #[inline(never)]
    fn adopt_children(&mut self) {
        let adopted = std::mem::take(&mut self.vals.core.paint.borrow_mut().adopted);
        for event in adopted.into_iter().filter_map(|adopted| adopted.take::<V>()) {
            if let Some(event) = self.vals.absorb(event) {
                self.vals.queue(event);
            }
        }
    }

    #[inline(never)]
    fn apply_values(&mut self) -> ValueEdit {
        super::apply::apply_of(self)
    }
}
