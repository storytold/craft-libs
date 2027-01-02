//! The value core of chapter 10: the bound every value type meets, `Mixed`, edit events and the list a pass's events
//! fold into.

use crate::doc_key::DocKey;
use smallvec::SmallVec;
use std::sync::Arc;

/// What a bound value must be: cloneable, comparable and shareable across threads.
pub trait Value: Clone + PartialEq + Send + Sync + 'static {}

impl<T: Clone + PartialEq + Send + Sync + 'static> Value for T {}

/// Whether `host`, a number an app wrote back, is the proposal `proposed` as a host that keeps it in `f32` stores it:
/// within `f32` precision of it. Such a write-back is the gesture's own value, not a change of the document under it.
/// Two NaNs are the same. Infinity is the same only as itself.
pub fn same_in_f32(proposed: f64, host: f64) -> bool {
    same_in_f32_at(proposed, host, 0.0)
}

/// [`same_in_f32`] for a number the host computes in `f32` from terms as large as `magnitude`: a corner of a box it
/// transforms lies near zero while the terms it sums do not, and holds their precision, not its own.
/// Two NaNs are the same. Infinity is the same only as itself.
pub fn same_in_f32_at(proposed: f64, host: f64, magnitude: f64) -> bool {
    // With an infinite side both the distance and the tolerance are infinite, so the distance has to be a finite one.
    let apart = (proposed - host).abs();
    proposed == host
        || (proposed.is_nan() && host.is_nan())
        || (apart.is_finite() && apart <= 4.0 * f64::from(f32::EPSILON) * magnitude.max(proposed.abs()).max(host.abs()).max(1.0))
}

/// A value that may differ across a multi-selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mixed<T> {
    /// Every selected item holds this value.
    Same(T),
    /// The selected items differ.
    Mixed,
}

impl<T> Mixed<T> {
    /// The shared value, `None` while the items differ.
    pub const fn same(&self) -> Option<&T> {
        match self {
            Mixed::Same(value) => Some(value),
            Mixed::Mixed => None,
        }
    }

    /// The shared value, or `start` while the items differ.
    pub const fn or<'a>(&'a self, start: &'a T) -> &'a T {
        match self {
            Mixed::Same(value) => value,
            Mixed::Mixed => start,
        }
    }

    /// Every part of `values` as a shared value: the per-part form of a composite value no part of which differs.
    pub fn each<const N: usize>(values: [T; N]) -> [Mixed<T>; N] {
        values.map(Mixed::Same)
    }
}

impl<T, const N: usize> Mixed<[Mixed<T>; N]> {
    /// The per-part form of a composite value: a whole `Mixed` binding means every part differs.
    pub fn parts(self) -> [Mixed<T>; N] {
        match self {
            Mixed::Same(parts) => parts,
            Mixed::Mixed => std::array::from_fn(|_| Mixed::Mixed),
        }
    }
}

impl<T> From<T> for Mixed<T> {
    fn from(value: T) -> Self {
        Mixed::Same(value)
    }
}

/// Names a gesture; ids grow in the order the gestures begin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[non_exhaustive]
pub struct GestureId(pub u64);

impl GestureId {
    /// The id numbered `n`.
    pub const fn new(n: u64) -> GestureId {
        GestureId(n)
    }

    /// The id of the gesture after this one.
    pub const fn next(self) -> GestureId {
        GestureId(self.0 + 1)
    }
}

/// Why a gesture ended without a commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CancelReason {
    /// The check refused the commit.
    Refused,
    /// The user dismissed the overlay that carried the gesture.
    Dismissed,
    /// Escape.
    Escape,
    /// Focus left the component.
    Blur,
    /// The component was removed while the gesture ran.
    Removed,
    /// The app changed the value mid-gesture, to another value or between a single value and a mixed one, or the control
    /// now edits another target, whose value may be equal.
    HostChanged,
    /// An undo or redo command ran while the gesture was open.
    UndoDuringGesture,
    /// The gesture ended with the value it began with: a click that moved within slop and came back, or deleted text in a
    /// field that always has a value.
    Unchanged,
}

impl CancelReason {
    /// The document changed under the gesture, so the gesture's own edits stay and a revert would also take back the
    /// change.
    pub const fn document_moved(self) -> bool {
        matches!(self, CancelReason::HostChanged | CancelReason::UndoDuringGesture)
    }
}

/// Why a captured press ended, as the reason the gesture it carried ends without a commit.
impl From<crate::press::PressCancel> for CancelReason {
    fn from(cancel: crate::press::PressCancel) -> Self {
        use crate::press::PressCancel;
        match cancel {
            PressCancel::Escape => CancelReason::Escape,
            PressCancel::Removed => CancelReason::Removed,
            // `cancel_press_of`: the host's own state no longer matches what the press acts on.
            PressCancel::Host => CancelReason::HostChanged,
            _ => CancelReason::Blur,
        }
    }
}

/// What applying an event did to a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Applied {
    /// The value changed.
    Changed,
    /// The value was already the event's.
    Unchanged,
    /// A cancel put the value from before the gesture back: the value differed from it.
    Restored,
}

/// When a write-through source is written: on every proposal of a gesture or only on its commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum EditPolicy {
    /// Every proposal.
    #[default]
    WriteThrough,
    /// The commit only.
    OnCommit,
}

/// What a check says about a value. `M` is the message type: craft-ui exports the alias with its own `Message`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Validity<T, M> {
    /// Accepted as it is.
    Ok,
    /// Accepted as this value instead.
    Fix(T),
    /// Accepted with a warning.
    Warn(M),
    /// Not accepted; a commit is refused.
    Refuse(M),
    /// Accepted, and shown as an error: the value stands while its owner holds it (a dialog's OK waits for a valid
    /// one), the control reads invalid and the message shows in the bad tone.
    Error(M),
}

/// Where a gesture stands in one pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GesturePhase {
    /// The gesture began in this pass and has no value yet.
    Begin,
    /// The gesture runs.
    Update,
    /// The gesture committed in this pass.
    Commit,
    /// The gesture was cancelled in this pass.
    Cancel,
}

/// One step of an edit. A pass raises several; [`EditEvents`] holds them in order.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum EditEvent<T> {
    /// A gesture began. It names the undo step.
    #[non_exhaustive]
    Begin {
        /// The gesture.
        id: GestureId,
        /// The value when it began.
        before: Mixed<T>,
        /// The resolved label of the component.
        label: Arc<str>,
        /// The component's document key.
        doc_key: Option<DocKey>,
    },
    /// A proposed value of the running gesture.
    #[non_exhaustive]
    Update {
        /// The gesture.
        id: GestureId,
        /// The proposed value.
        value: T,
    },
    /// The gesture ended with this value.
    #[non_exhaustive]
    Commit {
        /// The gesture.
        id: GestureId,
        /// The value when it began.
        before: Mixed<T>,
        /// The committed value.
        after: T,
    },
    /// The gesture ended without a commit.
    #[non_exhaustive]
    Cancel {
        /// The gesture.
        id: GestureId,
        /// Why it ended.
        reason: CancelReason,
        /// The value when it began.
        before: Option<Mixed<T>>,
    },
    /// A value that arrived as one step, or a gesture that began and committed in one pass. It names itself the way
    /// a `Begin` does. It belongs to no gesture: each `Set` is its own undo step.
    #[non_exhaustive]
    Set {
        /// The value before.
        before: Mixed<T>,
        /// The new value.
        after: T,
        /// The resolved label of the component.
        label: Arc<str>,
        /// The component's document key.
        doc_key: Option<DocKey>,
    },
}

impl<T> EditEvent<T> {
    /// A gesture began.
    pub fn begin(id: GestureId, before: Mixed<T>, label: Arc<str>, doc_key: Option<DocKey>) -> Self {
        EditEvent::Begin { id, before, label, doc_key }
    }

    /// A proposed value of the running gesture.
    pub fn update(id: GestureId, value: T) -> Self {
        EditEvent::Update { id, value }
    }

    /// The gesture committed `after`.
    pub fn commit(id: GestureId, before: Mixed<T>, after: T) -> Self {
        EditEvent::Commit { id, before, after }
    }

    /// The gesture ended without a commit.
    pub fn cancel(id: GestureId, reason: CancelReason, before: Option<Mixed<T>>) -> Self {
        EditEvent::Cancel { id, reason, before }
    }

    /// A one-step change, named the way a `Begin` names its gesture.
    pub fn set(before: Mixed<T>, after: T, label: Arc<str>, doc_key: Option<DocKey>) -> Self {
        EditEvent::Set { before, after, label, doc_key }
    }

    /// The gesture the event belongs to; a `Set` belongs to none.
    pub fn id(&self) -> Option<GestureId> {
        match self {
            EditEvent::Begin { id, .. } | EditEvent::Update { id, .. } | EditEvent::Commit { id, .. } | EditEvent::Cancel { id, .. } => Some(*id),
            EditEvent::Set { .. } => None,
        }
    }

    /// Maps the carried values and keeps the gesture.
    pub fn map<U>(self, f: impl Fn(T) -> U) -> EditEvent<U> {
        let mixed = |m: Mixed<T>| match m {
            Mixed::Same(value) => Mixed::Same(f(value)),
            Mixed::Mixed => Mixed::Mixed,
        };
        match self {
            EditEvent::Begin { id, before, label, doc_key } => EditEvent::Begin { id, before: mixed(before), label, doc_key },
            EditEvent::Update { id, value } => EditEvent::Update { id, value: f(value) },
            EditEvent::Commit { id, before, after } => EditEvent::Commit { id, before: mixed(before), after: f(after) },
            EditEvent::Cancel { id, reason, before } => EditEvent::Cancel { id, reason, before: before.map(mixed) },
            EditEvent::Set { before, after, label, doc_key } => EditEvent::Set { before: mixed(before), after: f(after), label, doc_key },
        }
    }

    /// Maps the carried values and keeps the gesture. The result is `None` when `f` has no value for one of them. A
    /// gesture whose `Commit` is dropped does not end for the receiver, so use
    /// [`filter_map_or_cancel`](Self::filter_map_or_cancel) to map an edit of a value that can be missing.
    pub fn filter_map<U>(self, f: impl Fn(T) -> Option<U>) -> Option<EditEvent<U>> {
        let mixed = |m: Mixed<T>| match m {
            Mixed::Same(value) => f(value).map(Mixed::Same),
            Mixed::Mixed => Some(Mixed::Mixed),
        };
        Some(match self {
            EditEvent::Begin { id, before, label, doc_key } => EditEvent::Begin { id, before: mixed(before)?, label, doc_key },
            EditEvent::Update { id, value } => EditEvent::Update { id, value: f(value)? },
            EditEvent::Commit { id, before, after } => EditEvent::Commit { id, before: mixed(before)?, after: f(after)? },
            EditEvent::Cancel { id, reason, before } => {
                EditEvent::Cancel { id, reason, before: before.map(mixed).map_or(Some(None), |b| b.map(Some))? }
            }
            EditEvent::Set { before, after, label, doc_key } => EditEvent::Set { before: mixed(before)?, after: f(after)?, label, doc_key },
        })
    }

    /// Maps the carried values and keeps the gesture complete. `f` gives no value for what the new type cannot hold,
    /// such as the `None` of a number field whose text was deleted. An `Update` or a `Set` without a value is `None`.
    /// A `Commit` without one ends its gesture as a cancel with [`CancelReason::Unchanged`], which restores the value
    /// from before the gesture. A `before` without one is mixed.
    pub fn filter_map_or_cancel<U>(self, f: impl Fn(T) -> Option<U>) -> Option<EditEvent<U>> {
        let mixed = |m: Mixed<T>| match m {
            Mixed::Same(value) => f(value).map_or(Mixed::Mixed, Mixed::Same),
            Mixed::Mixed => Mixed::Mixed,
        };
        Some(match self {
            EditEvent::Begin { id, before, label, doc_key } => EditEvent::Begin { id, before: mixed(before), label, doc_key },
            EditEvent::Update { id, value } => EditEvent::Update { id, value: f(value)? },
            EditEvent::Commit { id, before, after } => match f(after) {
                Some(after) => EditEvent::Commit { id, before: mixed(before), after },
                None => EditEvent::Cancel { id, reason: CancelReason::Unchanged, before: Some(mixed(before)) },
            },
            EditEvent::Cancel { id, reason, before } => EditEvent::Cancel { id, reason, before: before.map(mixed) },
            EditEvent::Set { before, after, label, doc_key } => EditEvent::Set { before: mixed(before), after: f(after)?, label, doc_key },
        })
    }

    /// The value the event carries: a proposal, a commit or a set.
    pub fn value(&self) -> Option<&T> {
        match self {
            EditEvent::Update { value, .. } => Some(value),
            EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => Some(after),
            EditEvent::Begin { .. } | EditEvent::Cancel { .. } => None,
        }
    }

    /// The value the binding holds after the event: the carried value, or the value a cancel restores.
    pub fn landed(&self) -> Option<&T> {
        match self {
            EditEvent::Cancel { before: Some(Mixed::Same(before)), .. } => Some(before),
            event => event.value(),
        }
    }

    /// Where the gesture stands after this event; a `Set` is not a gesture.
    pub fn phase(&self) -> Option<GesturePhase> {
        match self {
            EditEvent::Begin { .. } => Some(GesturePhase::Begin),
            EditEvent::Update { .. } => Some(GesturePhase::Update),
            EditEvent::Commit { .. } => Some(GesturePhase::Commit),
            EditEvent::Cancel { .. } => Some(GesturePhase::Cancel),
            EditEvent::Set { .. } => None,
        }
    }
}

impl<T: Value> EditEvent<T> {
    /// Applies the event to `v`: a proposal, commit or set writes its value, a cancel restores the value from before
    /// the gesture.
    #[inline(never)]
    pub fn apply(&self, v: &mut T) -> Applied {
        match self {
            EditEvent::Update { value: new, .. } | EditEvent::Commit { after: new, .. } | EditEvent::Set { after: new, .. } => {
                if *v == *new {
                    Applied::Unchanged
                } else {
                    *v = new.clone();
                    Applied::Changed
                }
            }
            EditEvent::Cancel { before: Some(Mixed::Same(before)), .. } if *v != *before => {
                *v = before.clone();
                Applied::Restored
            }
            EditEvent::Begin { .. } | EditEvent::Cancel { .. } => Applied::Unchanged,
        }
    }

    /// Applies the event to a value that may be mixed: the written value is a concrete one.
    #[inline(never)]
    pub fn apply_mixed(&self, v: &mut Mixed<T>) -> Applied {
        match (self, self.value()) {
            (EditEvent::Cancel { before: Some(before), .. }, _) if *v != *before => {
                *v = before.clone();
                Applied::Restored
            }
            (EditEvent::Cancel { .. }, _) => Applied::Unchanged,
            (_, Some(new)) if !matches!(v, Mixed::Same(held) if held == new) => {
                *v = Mixed::Same(new.clone());
                Applied::Changed
            }
            _ => Applied::Unchanged,
        }
    }
}

/// The edit events of one pass, in order. `push` folds what loses nothing, within one gesture: a later `Update`,
/// `Commit` or `Cancel` replaces the `Update` before it (it carries the value on), `Begin` then `Commit` is one `Set`,
/// and `Begin` then `Cancel` is nothing. Every other event follows the one before, so a pass reports at most
/// `[Begin, Update]` of one gesture.
#[derive(Clone, Debug, PartialEq)]
pub struct EditEvents<T>(SmallVec<[EditEvent<T>; 2]>);

impl<T> Default for EditEvents<T> {
    fn default() -> Self {
        EditEvents(SmallVec::new())
    }
}

impl<T> EditEvents<T> {
    /// The value of the last `Commit` or `Set` in the events; `None` if there is none.
    pub fn committed(&self) -> Option<&T> {
        self.0.iter().rev().find_map(|event| match event {
            EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => Some(after),
            _ => None,
        })
    }

    /// No events.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the next event of the pass, folding it with the one before when that loses nothing.
    pub fn push(&mut self, event: EditEvent<T>) {
        let gesture = event.id();
        let same = |last: Option<&EditEvent<T>>| gesture.is_some() && last.and_then(EditEvent::id) == gesture;
        if matches!(event, EditEvent::Update { .. } | EditEvent::Commit { .. } | EditEvent::Cancel { .. })
            && matches!(self.0.last(), Some(EditEvent::Update { .. }))
            && same(self.0.last())
        {
            self.0.pop();
        }
        if matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. })
            && matches!(self.0.last(), Some(EditEvent::Begin { .. }))
            && same(self.0.last())
        {
            let Some(EditEvent::Begin { before, label, doc_key, .. }) = self.0.pop() else { return };
            if let EditEvent::Commit { after, .. } = event {
                self.0.push(EditEvent::Set { before, after, label, doc_key });
            }
            return;
        }
        self.0.push(event);
    }

    /// No event happened.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The number of events.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// The events in order.
    pub fn iter(&self) -> std::slice::Iter<'_, EditEvent<T>> {
        self.0.iter()
    }

    /// The latest event.
    pub fn last(&self) -> Option<&EditEvent<T>> {
        self.0.last()
    }

    /// The latest value the events carry: a proposal, a commit or a set.
    pub fn value(&self) -> Option<&T> {
        self.0.iter().rev().find_map(EditEvent::value)
    }

    /// The value the binding holds after the events: the latest carried value, or the value a cancel restores. `None` when
    /// the last of these is a cancel that restores values that differ.
    pub fn landed(&self) -> Option<&T> {
        self.0.iter().rev().find(|event| event.value().is_some() || matches!(event, EditEvent::Cancel { before: Some(_), .. }))?.landed()
    }

    /// A gesture began.
    pub fn began(&self) -> bool {
        self.0.iter().any(|event| matches!(event, EditEvent::Begin { .. }))
    }

    /// The `Commit`, `Cancel` or `Set` that ended an edit in this pass; the latest one.
    pub fn ended(&self) -> Option<&EditEvent<T>> {
        self.0.iter().rev().find(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. } | EditEvent::Set { .. }))
    }

    /// Why a gesture was cancelled in this pass; the latest cancel.
    pub fn cancel_reason(&self) -> Option<CancelReason> {
        self.0.iter().rev().find_map(|event| match event {
            EditEvent::Cancel { reason, .. } => Some(*reason),
            _ => None,
        })
    }

    /// Maps the carried values of every event.
    pub fn map<U>(self, f: impl Fn(T) -> U) -> EditEvents<U> {
        EditEvents(self.0.into_iter().map(|event| event.map(&f)).collect())
    }

    /// Maps the carried values of every event, dropping the events `f` has no value for.
    pub fn filter_map<U>(self, f: impl Fn(T) -> Option<U>) -> EditEvents<U> {
        self.0.into_iter().filter_map(|event| event.filter_map(&f)).collect()
    }

    /// Maps the carried values of every event with [`EditEvent::filter_map_or_cancel`]. An `Update` or a `Set` that `f`
    /// gives no value for is dropped, and a `Commit` ends its gesture as a cancel.
    /// `filter_map_or_cancel(|number| number)` makes the edit of a number field whose text may be empty the edit of a
    /// number. A field left empty keeps its value.
    pub fn filter_map_or_cancel<U>(self, f: impl Fn(T) -> Option<U>) -> EditEvents<U> {
        self.0.into_iter().filter_map(|event| event.filter_map_or_cancel(&f)).collect()
    }
}

impl<T> EditEvents<Option<T>> {
    /// The number that the binding of a number field holds after the events, when a field left empty keeps its value:
    /// the latest number, or the number from before an edit that was canceled or that ended without a number. `None`
    /// when the events give no number, or when such an edit puts back an empty field or values that differ.
    /// [`landed`](Self::landed) gives the same after
    /// [`filter_map_or_cancel(|number| number)`](Self::filter_map_or_cancel).
    pub fn landed_number(&self) -> Option<&T> {
        self.0.iter().rev().find_map(|event| match event {
            EditEvent::Commit { before, after: None, .. } | EditEvent::Cancel { before: Some(before), .. } => {
                Some(before.same().and_then(Option::as_ref))
            }
            _ => event.value()?.as_ref().map(Some),
        })?
    }
}

/// The exact part `P` of a value that a number field edits, as it was when the field's running gesture began. A field can
/// show a number that is rounded, converted or limited, so that number does not always give the part back.
///
/// A field keeps one of these in memory between passes. [`land`](Self::land) and [`lift`](Self::lift) apply the field's
/// events to the current value. A typed number changes the value. An edit that is canceled, that ends without a number
/// or whose text is deleted puts the exact part back and leaves the rest of the value as it is.
#[derive(Clone, Debug, PartialEq)]
pub struct EditedPart<P>(Option<Running<P>>);

/// What a cancel puts back after something else may have changed a value while an edit of it ran: `now`, the current
/// value, when it differs from `left`, the value that the edit left, else `start`, the value from before the edit. For a
/// state of several values, call it for each value that can change alone. It is the `merged` function of
/// [`EditedPart::take_in`] for a part that only changes as a whole.
pub fn newer_or_start<T: Clone + PartialEq>(start: &T, left: &T, now: &T) -> T {
    if now == left { start.clone() } else { now.clone() }
}

/// The running gesture of an [`EditedPart`]: the part that a cancel puts back, the part as it was seen last, and the part as
/// the latest event left it.
#[derive(Clone, Debug, PartialEq)]
struct Running<P> {
    id: GestureId,
    start: P,
    left: P,
    applied: P,
}

impl<P> Default for EditedPart<P> {
    fn default() -> Self {
        EditedPart(None)
    }
}

impl<P: Clone + PartialEq> EditedPart<P> {
    /// Takes in a change that another control made to the part while the field's gesture runs, so that a later cancel keeps
    /// it. `now` is the current part. When it differs from the part that the gesture's latest event or the latest call left,
    /// `merged(start, left, now)` gives the part that a cancel puts back from then on. Call it in every pass before
    /// [`land`](Self::land), also in a pass without an event: a control can change the part and later set it back to what
    /// the field had left.
    pub fn take_in(&mut self, now: &P, merged: impl FnOnce(&P, &P, &P) -> P) {
        if let Some(running) = self.0.as_mut().filter(|running| running.left != *now) {
            running.start = merged(&running.start, &running.left, now);
            running.left = now.clone();
        }
    }

    /// Notes that the app holds the part that the latest event left as `now`, for an app that rounds or limits what it
    /// stores. The next [`take_in`](Self::take_in) then finds no change of the app in it.
    pub fn stored_as(&mut self, now: &P) {
        if let Some(running) = &mut self.0 {
            running.left = now.clone();
        }
    }

    /// Applies the `events` of a number field as [`land`](Self::land) does, to a part of several values that other controls
    /// change too. `merged` has the meaning that it has in [`take_in`](Self::take_in). When such a change ends the gesture
    /// ([`CancelReason::HostChanged`]), the part becomes the merged one: the change stays, and the values that only the
    /// field changed are the ones from before the edit.
    pub fn land_merged<T: Copy>(
        &mut self,
        events: &EditEvents<Option<T>>,
        empty: bool,
        part: &mut P,
        merged: impl FnOnce(&P, &P, &P) -> P,
        set: impl Fn(&mut P, T),
    ) -> bool {
        let changed = self.0.as_ref().filter(|running| running.left != *part).map(|running| running.id);
        self.take_in(part, merged);
        let ends = |event: &EditEvent<Option<T>>| match event {
            EditEvent::Cancel { id, reason, before } => Some(*id) == changed && *reason == CancelReason::HostChanged && before.is_none(),
            _ => false,
        };
        let ended = self.0.as_ref().filter(|_| events.iter().any(ends)).map(|running| running.start.clone());
        let is_merged = ended.is_some();
        if let Some(start) = ended {
            *part = start;
        }
        self.land(events, empty, part, set) || is_merged
    }

    /// Applies the `events` of a number field as [`land`](Self::land) does, to a part that the app can also change while
    /// the gesture runs and that only changes as a whole. A cancel keeps the part that the app set, also when the field
    /// shows the same number for it.
    pub fn land_whole<T: Copy>(&mut self, events: &EditEvents<Option<T>>, empty: bool, part: &mut P, set: impl Fn(&mut P, T)) -> bool {
        self.take_in(part, newer_or_start);
        self.land(events, empty, part, set)
    }

    /// Applies the `events` of a list whose entries each set several values of `part`: `set` writes an entry. When the app
    /// changed the part since the last call, a cancel puts back what `merged(start, left, now)` gives, as
    /// [`take_in`](Self::take_in) describes. Call it in every pass. Returns true when an event wrote the part.
    pub fn land_entry<T: Copy>(
        &mut self,
        events: &EditEvents<T>,
        part: &mut P,
        merged: impl FnOnce(&P, &P, &P) -> P,
        set: impl Fn(&mut P, T),
    ) -> bool {
        self.take_in(part, merged);
        if events.is_empty() {
            return false;
        }
        self.land(&events.clone().map(Some), false, part, set)
    }

    /// The entry to show in a list whose edits go through [`land_entry`](Self::land_entry). `now` is the entry of the
    /// current part, `of` gives the entry of a part, and `is_custom` says whether an entry stands for values that match no
    /// other entry. A change of one value by the app can turn the current entry into such a one. While the list's gesture
    /// runs, the list then shows the entry that it applied last, so the gesture goes on and a cancel still puts the other
    /// values back.
    pub fn entry<E>(&self, now: E, of: impl FnOnce(&P) -> E, is_custom: impl FnOnce(&E) -> bool) -> E {
        match &self.0 {
            Some(running) if is_custom(&now) => of(&running.applied),
            _ => now,
        }
    }
}

impl<P: Clone> EditedPart<P> {
    /// Applies the `events` of a number field to `part`, in order.
    /// Returns true when an event wrote the part. A new number is written with `set`. The flag `empty` is true while the
    /// field's text is deleted and no number is typed in its place: the last `Update` then puts the exact part back.
    ///
    /// A cancel that has no value from before its gesture, as after a change of the document, leaves the part as it is.
    pub fn land<T: Copy>(&mut self, events: &EditEvents<Option<T>>, empty: bool, part: &mut P, set: impl Fn(&mut P, T)) -> bool {
        self.lift(events, empty, part, |part| part, set).landed().is_some()
    }

    /// Applies the `events` of a number field to one part of `whole`, and returns them as the events of the whole value.
    /// The function `part` gives the part that the field edits. A new number is written with `set`, and `empty` has the
    /// meaning that it has in [`land`](Self::land).
    ///
    /// Each event has the whole value that the events before it left, so a change of another part stays.
    /// A `Commit` without a number is a cancel with [`CancelReason::Unchanged`], and a `Set` without one is dropped.
    pub fn lift<W: Clone, T: Copy>(
        &mut self,
        events: &EditEvents<Option<T>>,
        empty: bool,
        whole: &mut W,
        part: impl Fn(&mut W) -> &mut P,
        set: impl Fn(&mut W, T),
    ) -> EditEvents<W> {
        let mut lifted = EditEvents::new();
        for (at, event) in events.iter().enumerate() {
            match event {
                EditEvent::Begin { id, label, doc_key, .. } => {
                    let start = part(whole).clone();
                    self.0 = Some(Running { id: *id, left: start.clone(), applied: start.clone(), start });
                    lifted.push(EditEvent::begin(*id, Mixed::Same(whole.clone()), label.clone(), *doc_key));
                }
                EditEvent::Update { id, value } => {
                    let start = self.start_of(*id, part(whole));
                    let emptied = empty && at + 1 == events.len();
                    match value {
                        Some(number) if !emptied => set(whole, *number),
                        _ => *part(whole) = start.clone(),
                    }
                    let left = part(whole).clone();
                    self.0 = Some(Running { id: *id, start, applied: left.clone(), left });
                    lifted.push(EditEvent::update(*id, whole.clone()));
                }
                EditEvent::Commit { id, after, .. } => {
                    let start = self.start_of(*id, part(whole));
                    self.end(*id);
                    let mut before = whole.clone();
                    *part(&mut before) = start;
                    if let Some(number) = after {
                        set(whole, *number);
                        lifted.push(EditEvent::commit(*id, Mixed::Same(before), whole.clone()));
                    } else {
                        *whole = before.clone();
                        lifted.push(EditEvent::cancel(*id, CancelReason::Unchanged, Some(Mixed::Same(before))));
                    }
                }
                EditEvent::Cancel { id, reason, before } => {
                    let start = self.start_of(*id, part(whole));
                    self.end(*id);
                    if before.is_some() {
                        *part(whole) = start;
                    }
                    lifted.push(EditEvent::cancel(*id, *reason, before.is_some().then(|| Mixed::Same(whole.clone()))));
                }
                EditEvent::Set { after: Some(number), label, doc_key, .. } => {
                    let before = Mixed::Same(whole.clone());
                    set(whole, *number);
                    lifted.push(EditEvent::set(before, whole.clone(), label.clone(), *doc_key));
                }
                EditEvent::Set { after: None, .. } => {}
            }
        }
        lifted
    }

    /// Forgets the gesture `id`. A gesture that another control began since goes on.
    fn end(&mut self, id: GestureId) {
        if self.0.as_ref().is_some_and(|running| running.id == id) {
            self.0 = None;
        }
    }

    /// The part from the start of the gesture `id`: `now` when the gesture's `Begin` was not seen.
    fn start_of(&self, id: GestureId, now: &P) -> P {
        self.0.as_ref().filter(|running| running.id == id).map_or_else(|| now.clone(), |running| running.start.clone())
    }
}

impl<T> From<EditEvent<T>> for EditEvents<T> {
    fn from(event: EditEvent<T>) -> Self {
        EditEvents(smallvec::smallvec![event])
    }
}

impl<T> From<Option<EditEvent<T>>> for EditEvents<T> {
    fn from(event: Option<EditEvent<T>>) -> Self {
        event.into_iter().collect()
    }
}

impl<T> Extend<EditEvent<T>> for EditEvents<T> {
    fn extend<I: IntoIterator<Item = EditEvent<T>>>(&mut self, events: I) {
        for event in events {
            self.push(event);
        }
    }
}

impl<T> FromIterator<EditEvent<T>> for EditEvents<T> {
    fn from_iter<I: IntoIterator<Item = EditEvent<T>>>(events: I) -> Self {
        let mut list = EditEvents::new();
        list.extend(events);
        list
    }
}

impl<T> IntoIterator for EditEvents<T> {
    type Item = EditEvent<T>;
    type IntoIter = smallvec::IntoIter<[EditEvent<T>; 2]>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a, T> IntoIterator for &'a EditEvents<T> {
    type Item = &'a EditEvent<T>;
    type IntoIter = std::slice::Iter<'a, EditEvent<T>>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// What one pass did to a live preview a component shows beside its value (the family under the pointer in a font
/// list): only the pass that starts, moves or ends the preview reports it, so a second control that previews nothing
/// never ends the preview of another. A preview is not an edit: the component's value stays.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Preview<V> {
    /// The preview did not change this pass.
    #[default]
    Unchanged,
    /// The preview starts, or moves to this value.
    Shows(V),
    /// The preview ended; the host shows the committed value again.
    Ended,
}

impl<V> Preview<V> {
    /// The same change over the value `f` makes of the shown one.
    pub fn map<W>(self, f: impl FnOnce(V) -> W) -> Preview<W> {
        match self {
            Preview::Unchanged => Preview::Unchanged,
            Preview::Shows(value) => Preview::Shows(f(value)),
            Preview::Ended => Preview::Ended,
        }
    }
}

/// The running gesture of a value component, kept in shown memory under the component. Plain data; the pipeline
/// reads and writes it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Gesture<V> {
    /// The running or last gesture.
    pub id: GestureId,
    /// The value when it began; `Some` while a gesture runs.
    pub before: Option<Mixed<V>>,
    /// The latest proposed value.
    pub proposal: Option<V>,
    /// Last pass's given value, single or mixed, read while the gesture runs for the host-change comparison.
    #[doc(hidden)]
    pub last_given: Option<Mixed<V>>,
    /// The last value the pipeline applied or emitted: `Begin`'s start value, single or mixed, and then each `Update`
    /// that an apply step (11, or 15 for adopted edits) wrote to a write-through source or emitted for a given one.
    #[doc(hidden)]
    pub emitted: Option<Mixed<V>>,
    /// The value of the last `Update` the gesture reported; a proposal equal to it reports nothing.
    #[doc(hidden)]
    pub reported: Option<V>,
    /// A gesture was cancelled under the press that carried it: nothing is proposed until the release.
    #[doc(hidden)]
    pub dead: bool,
    /// The last `cancel_all` serial this gesture has seen.
    #[doc(hidden)]
    pub cancel_seen: u64,
    /// The runtime's removal watch holds this gesture's id.
    #[doc(hidden)]
    pub watched: bool,
    /// The running gesture is a wheel run (`Cx::wheel_run`); cleared when the gesture ends.
    #[doc(hidden)]
    pub wheel: bool,
    /// The child gesture a composite adopted and the id its own gesture took for it, until the child ends its gesture. A
    /// child gesture that outlives the composite's changes nothing, also while the composite runs another gesture.
    #[doc(hidden)]
    pub adopted: Option<(GestureId, GestureId)>,
    /// What the component says its running gesture is doing, beside the value (`Cx::propose_with`); cleared when the
    /// gesture ends.
    pub note: Option<GestureNote>,
}

/// A typed note a component sets on its running gesture for readers outside its pass, such as the guide a guides
/// drag moves. Notes compare by identity: two notes are equal only when they are the same note.
#[derive(Clone)]
pub struct GestureNote(Arc<dyn std::any::Any + Send + Sync>);

impl GestureNote {
    /// A note holding `note`.
    pub fn new<N: Send + Sync + 'static>(note: N) -> Self {
        GestureNote(Arc::new(note))
    }

    /// The note, when it is an `N`.
    pub fn get<N: 'static>(&self) -> Option<&N> {
        self.0.downcast_ref()
    }
}

impl std::fmt::Debug for GestureNote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GestureNote(..)")
    }
}

impl PartialEq for GestureNote {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<V> Default for Gesture<V> {
    fn default() -> Self {
        Gesture {
            id: GestureId(0),
            before: None,
            proposal: None,
            last_given: None,
            emitted: None,
            reported: None,
            dead: false,
            cancel_seen: 0,
            watched: false,
            wheel: false,
            adopted: None,
            note: None,
        }
    }
}

impl<V> Gesture<V> {
    /// The gesture after it ended: no value, its id and the record of the adopted child gesture kept, and `dead` while the
    /// press that carried it is held.
    pub fn ended(&self, dead: bool) -> Gesture<V> {
        Gesture { id: self.id, cancel_seen: self.cancel_seen, watched: self.watched, adopted: self.adopted, dead, ..Gesture::default() }
    }

    /// A gesture is running.
    pub fn is_running(&self) -> bool {
        self.before.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: GestureId = GestureId(1);

    fn begin() -> EditEvent<i32> {
        EditEvent::Begin { id: ID, before: Mixed::Same(0), label: "Gain".into(), doc_key: None }
    }

    fn fold(events: Vec<EditEvent<i32>>) -> Vec<EditEvent<i32>> {
        events.into_iter().collect::<EditEvents<_>>().into_iter().collect()
    }

    #[test]
    fn f32_comparison_accepts_rounding_and_matching_non_finite_values() {
        assert!(same_in_f32(0.1, f64::from(0.1_f32)));
        assert!(!same_in_f32(0.1, 0.2));
        for infinity in [f64::INFINITY, f64::NEG_INFINITY] {
            assert!(same_in_f32(infinity, infinity));
            for other in [40.0, -infinity, f64::NAN] {
                assert!(!same_in_f32(infinity, other) && !same_in_f32(other, infinity), "{infinity} and {other}");
            }
        }
        assert!(same_in_f32(f64::NAN, f64::NAN));
        assert!(!same_in_f32(f64::NAN, 40.0));
        assert!(!same_in_f32(40.0, f64::NAN));
    }

    #[test]
    fn a_pass_keeps_every_event_and_folds_what_loses_nothing() {
        let update = |value| EditEvent::Update { id: ID, value };
        let commit = EditEvent::Commit { id: ID, before: Mixed::Same(0), after: 5 };
        let cancel = EditEvent::Cancel { id: ID, reason: CancelReason::Escape, before: Some(Mixed::Same(0)) };
        let set = fold(vec![begin(), update(3), commit.clone()]);
        assert!(matches!(&set[..], [EditEvent::Set { after: 5, label, .. }] if &**label == "Gain"), "Begin..Commit is one Set: {set:?}");
        assert_eq!(fold(vec![begin(), update(3), cancel.clone()]), vec![], "Begin..Cancel is nothing");
        assert_eq!(fold(vec![begin(), update(3), update(4)]), vec![begin(), update(4)], "Begin then the last Update");
        assert_eq!(fold(vec![update(3), commit.clone()]), vec![commit.clone()], "Update..Commit is Commit");
        assert_eq!(fold(vec![update(3), cancel.clone()]), vec![cancel], "Update..Cancel is Cancel");
        let next = EditEvent::Begin { id: GestureId(2), before: Mixed::Same(5), label: "Gain".into(), doc_key: None };
        assert_eq!(fold(vec![update(3), commit.clone(), next.clone()]), vec![commit, next], "a new gesture follows the ended one");
        let other = EditEvent::Update { id: GestureId(2), value: 7 };
        assert_eq!(fold(vec![update(3), other.clone()]), vec![update(3), other], "updates of two gestures stay apart");
    }

    /// One pass of a field whose text may be empty, as the edit of a number.
    fn numbers(events: Vec<EditEvent<Option<i32>>>) -> Vec<EditEvent<i32>> {
        events.into_iter().collect::<EditEvents<_>>().filter_map_or_cancel(|number| number).into_iter().collect()
    }

    #[test]
    fn filter_map_or_cancel_ends_the_gesture_of_an_emptied_field_as_a_cancel() {
        let held = Mixed::Same(Some(4));
        let typed = EditEvent::update(ID, Some(7));
        let emptied = EditEvent::commit(ID, held, None);
        let cancelled = EditEvent::cancel(ID, CancelReason::Unchanged, Some(Mixed::Same(4)));
        assert_eq!(numbers(vec![typed.clone()]), vec![EditEvent::update(ID, 7)], "a typed number is an update");
        assert_eq!(numbers(vec![EditEvent::commit(ID, held, Some(7))]), vec![EditEvent::commit(ID, Mixed::Same(4), 7)], "and a commit");
        assert_eq!(numbers(vec![typed.clone(), emptied.clone()]), vec![cancelled.clone()], "the commit of empty text is a cancel");
        let mapped: Vec<_> = [typed, emptied.clone()].into_iter().filter_map(|event| event.filter_map(|number| number)).collect();
        assert_eq!(mapped, vec![EditEvent::update(ID, 7)], "filter_map drops the commit of empty text");

        let mut shown = 7;
        for event in numbers(vec![emptied.clone()]) {
            event.apply(&mut shown);
        }
        assert_eq!(shown, 4, "the cancel restores the number from before the typing");

        let begin = |id, before| EditEvent::begin(id, before, "Gain".into(), None);
        assert_eq!(numbers(vec![begin(ID, held), emptied.clone()]), vec![], "an edit of one pass that leaves the field empty is nothing");
        let next = GestureId(2);
        assert_eq!(
            numbers(vec![emptied, begin(next, held), EditEvent::update(next, Some(9))]),
            vec![cancelled, EditEvent::begin(next, Mixed::Same(4), "Gain".into(), None), EditEvent::update(next, 9)],
            "the gesture after it is a new one"
        );
    }

    #[test]
    fn filter_map_or_cancel_gives_a_number_typed_into_an_empty_field_a_mixed_start() {
        let empty = Mixed::Same(None);
        let begun = numbers(vec![EditEvent::begin(ID, empty, "Gain".into(), None), EditEvent::update(ID, Some(7))]);
        assert_eq!(begun, vec![EditEvent::begin(ID, Mixed::Mixed, "Gain".into(), None), EditEvent::update(ID, 7)], "the gesture begins");
        assert_eq!(numbers(vec![EditEvent::update(ID, None)]), vec![], "an update to empty text has no number");
        assert_eq!(numbers(vec![EditEvent::commit(ID, empty, Some(7))]), vec![EditEvent::commit(ID, Mixed::Mixed, 7)], "the number commits");
        let escaped = EditEvent::cancel(ID, CancelReason::Escape, Some(empty));
        assert_eq!(numbers(vec![escaped]), vec![EditEvent::cancel(ID, CancelReason::Escape, Some(Mixed::Mixed))], "and a cancel ends it");
    }

    #[test]
    fn landed_number_is_the_number_that_an_emptied_field_keeps() {
        let held = Mixed::Same(Some(4));
        let set = EditEvent::set(held, Some(6), "Gain".into(), None);
        let typed = EditEvent::update(ID, Some(7));
        let emptied = EditEvent::commit(ID, held, None);
        let next = |before| EditEvent::begin(GestureId(2), before, "Gain".into(), None);
        for (events, number, why) in [
            (vec![typed.clone()], Some(7), "a typed number"),
            (vec![typed.clone(), EditEvent::update(ID, Some(4))], Some(4), "a typed number that is deleted"),
            (vec![typed.clone(), emptied.clone()], Some(4), "empty text that ends the edit"),
            (vec![typed, EditEvent::cancel(ID, CancelReason::Escape, Some(held))], Some(4), "an edit that Escape ends"),
            (vec![emptied.clone(), next(held)], Some(4), "an edit after it that has no number yet"),
            (vec![emptied, next(held), EditEvent::update(GestureId(2), Some(9))], Some(9), "a number typed after it"),
            (vec![EditEvent::set(held, None, "Gain".into(), None)], None, "empty text with no number typed before"),
            (vec![EditEvent::commit(ID, Mixed::Mixed, None)], None, "empty text over values that differ"),
            (vec![EditEvent::cancel(ID, CancelReason::HostChanged, None)], None, "a cancel that restores nothing"),
            (vec![set.clone(), EditEvent::cancel(ID, CancelReason::HostChanged, None)], Some(6), "the same after a number that was set"),
            (vec![set.clone(), EditEvent::cancel(ID, CancelReason::Escape, Some(Mixed::Mixed))], None, "values that differ, put back"),
            (vec![set.clone(), EditEvent::cancel(ID, CancelReason::Escape, Some(Mixed::Same(None)))], None, "an empty field, put back"),
            (vec![set, EditEvent::commit(ID, Mixed::Mixed, None)], None, "empty text over values that differ, after a set number"),
            (vec![], None, "no event"),
        ] {
            let events: EditEvents<Option<i32>> = events.into_iter().collect();
            assert_eq!(events.landed_number().copied(), number, "{why}");
            assert_eq!(events.filter_map_or_cancel(|number| number).landed().copied(), number, "{why}, as the edit of a number");
        }
    }

    /// The events of a number field in one pass, and its `empty` flag.
    type Pass = (Vec<EditEvent<Option<i32>>>, bool);

    /// Runs the `passes` of a field over the first number of `whole`, which shows it in whole tens.
    fn tens(whole: &mut [i32; 2], passes: Vec<Pass>) -> Vec<EditEvent<[i32; 2]>> {
        let mut edited = EditedPart::default();
        let mut lifted = Vec::new();
        for (events, empty) in passes {
            let events: EditEvents<_> = events.into_iter().collect();
            lifted.extend(edited.lift(&events, empty, whole, |whole| &mut whole[0], |whole, tens| whole[0] = tens * 10));
        }
        lifted
    }

    #[test]
    fn an_edited_part_comes_back_exactly_and_leaves_the_other_parts_alone() {
        let held = Mixed::Same(Some(4));
        let begin = |id| EditEvent::begin(id, held, "Gain".into(), None);
        let started = (vec![begin(ID), EditEvent::update(ID, Some(7))], false);
        let escape = EditEvent::cancel(ID, CancelReason::Escape, Some(held));
        for (events, empty, left, why) in [
            (vec![EditEvent::update(ID, Some(4))], true, 43, "deleted text"),
            (vec![EditEvent::update(ID, Some(4))], false, 40, "a typed number that equals the shown one"),
            (vec![EditEvent::commit(ID, held, None)], false, 43, "empty text that ends the edit"),
            (vec![escape.clone()], false, 43, "Escape"),
            (vec![EditEvent::commit(ID, held, Some(9))], false, 90, "a number that ends the edit"),
            (vec![EditEvent::cancel(ID, CancelReason::HostChanged, None)], false, 70, "a changed document"),
            (vec![escape.clone(), EditEvent::set(held, Some(5), "Gain".into(), None)], false, 50, "a number after Escape"),
        ] {
            let mut whole = [43, 1];
            tens(&mut whole, vec![started.clone(), (events, empty)]);
            assert_eq!(whole, [left, 1], "{why}");
        }

        // A second control begins to edit the same number before the first edit ends.
        let (second, mut number, mut edited) = (ID.next(), 4, EditedPart::default());
        for (event, left) in [
            (begin(ID), 4),
            (EditEvent::update(ID, Some(7)), 7),
            (begin(second), 7),
            (EditEvent::update(second, Some(9)), 9),
            (EditEvent::cancel(ID, CancelReason::HostChanged, None), 9),
            (EditEvent::cancel(second, CancelReason::Escape, Some(held)), 7),
        ] {
            edited.land(&event.into(), false, &mut number, |number, typed: i32| *number = typed);
            assert_eq!(number, left, "a cancel gives the number from before its own edit");
        }

        // The other number changes between the two passes of the edit.
        let mut edited = EditedPart::default();
        let mut whole = [43, 1];
        let first = |whole: &mut [i32; 2], tens: i32| whole[0] = tens * 10;
        edited.lift(&started.0.into_iter().collect(), false, &mut whole, |whole| &mut whole[0], first);
        whole[1] = 2;
        let lifted = edited.lift(&escape.into(), false, &mut whole, |whole| &mut whole[0], first);
        assert_eq!(whole, [43, 2], "the cancel keeps the other number");
        let cancelled = EditEvent::cancel(ID, CancelReason::Escape, Some(Mixed::Same([43, 2])));
        assert_eq!(lifted, EditEvents::from(cancelled), "and so does its event");
    }

    #[test]
    fn an_edited_part_reports_each_event_over_the_value_that_the_last_one_left() {
        let held = Mixed::Same(Some(4));
        let next = GestureId(2);
        let begin = |id, before| EditEvent::begin(id, before, "Gain".into(), None);
        let mut whole = [43, 1];
        let passes = vec![
            (vec![begin(ID, held), EditEvent::update(ID, Some(7))], false),
            (vec![EditEvent::commit(ID, held, Some(8)), begin(next, Mixed::Same(Some(8))), EditEvent::update(next, Some(9))], false),
            (vec![EditEvent::commit(next, Mixed::Same(Some(8)), None)], false),
        ];
        let expected = vec![
            EditEvent::begin(ID, Mixed::Same([43, 1]), "Gain".into(), None),
            EditEvent::update(ID, [70, 1]),
            EditEvent::commit(ID, Mixed::Same([43, 1]), [80, 1]),
            EditEvent::begin(next, Mixed::Same([80, 1]), "Gain".into(), None),
            EditEvent::update(next, [90, 1]),
            EditEvent::cancel(next, CancelReason::Unchanged, Some(Mixed::Same([80, 1]))),
        ];
        assert_eq!(tens(&mut whole, passes), expected, "each event starts from the value before it");
        assert_eq!(whole, [80, 1], "the second edit leaves the number of the first");

        // Another field changes the second of two numbers that one part holds.
        let mut edited = EditedPart::default();
        let mut pair = [43, 1];
        let first = |pair: &mut [i32; 2], tens: i32| *pair = [tens * 10, 0];
        edited.land(&EditEvent::update(ID, Some(7)).into(), false, &mut pair, first);
        assert_eq!(pair, [70, 0], "the number changes both");
        let keep = |start: &[i32; 2], left: &[i32; 2], now: &[i32; 2]| [0, 1].map(|at| if now[at] == left[at] { start[at] } else { now[at] });
        edited.take_in(&pair, keep);
        pair[1] = 5;
        edited.take_in(&pair, keep);
        edited.land(&EditEvent::cancel(ID, CancelReason::Escape, Some(held)).into(), false, &mut pair, first);
        assert_eq!(pair, [43, 5], "the cancel keeps what the other field changed");

        let mut part = 43;
        let nothing: EditEvents<Option<i32>> = EditEvents::new();
        let set = |part: &mut i32, tens: i32| *part = tens * 10;
        assert!(!EditedPart::default().land(&nothing, true, &mut part, set), "no event writes nothing");
        assert!(EditedPart::default().land(&EditEvent::update(ID, Some(5)).into(), false, &mut part, set), "a number is written");
        assert_eq!(part, 50, "as the field's own conversion gives it");
    }

    #[test]
    fn a_cancel_keeps_a_whole_part_that_the_app_set_to_a_number_that_the_field_shows_alike() {
        let held = Mixed::Same(Some(4));
        let set = |part: &mut i32, tens: i32| *part = tens * 10;
        let none: EditEvents<Option<i32>> = EditEvents::new();
        // The field shows whole tens, so 73 is 7 in it, as the typed 70 is.
        for (app, left) in [(None, 43), (Some(73), 73)] {
            let (mut edited, mut part) = (EditedPart::default(), 43);
            let typed = [EditEvent::begin(ID, held, "Gain".into(), None), EditEvent::update(ID, Some(7))];
            assert!(edited.land_whole(&typed.into_iter().collect(), false, &mut part, set));
            part = app.unwrap_or(part);
            assert!(!edited.land_whole(&none, false, &mut part, set), "a pass without an event writes nothing");
            edited.land_whole(&EditEvent::cancel(ID, CancelReason::Escape, Some(held)).into(), false, &mut part, set);
            assert_eq!(part, left, "the app set {app:?}");
        }
    }

    /// A list over two numbers and the entry that gives both. Entry 0 stands for numbers of no other entry.
    #[test]
    fn a_list_shows_its_last_entry_until_the_cancel_when_the_app_changes_one_value() {
        type Part = [i32; 3];
        let merged = |start: &Part, left: &Part, now: &Part| [0, 1, 2].map(|at| newer_or_start(&start[at], &left[at], &now[at]));
        let set = |part: &mut Part, entry: i32| *part = [entry, entry * 10, entry * 10];
        let shown = |edited: &EditedPart<Part>, part: &Part| edited.entry(part[0], |left| left[0], |entry| *entry == 0);
        let held = Mixed::Same(1);
        let escape = || EditEvents::from(EditEvent::cancel(ID, CancelReason::Escape, Some(held)));
        let (mut edited, mut part) = (EditedPart::default(), [1, 10, 10]);
        let opened = || [EditEvent::begin(ID, held, "Preset".into(), None), EditEvent::update(ID, 2)];
        assert!(edited.land_entry(&opened().into_iter().collect(), &mut part, merged, set));
        assert_eq!(part, [2, 20, 20]);

        part = [0, 20, 5];
        assert!(!edited.land_entry(&EditEvents::new(), &mut part, merged, set), "a pass without an event writes nothing");
        assert_eq!(shown(&edited, &part), 2, "the list shows the entry that it applied");
        assert_eq!(edited.entry(3, |left| left[0], |entry| *entry == 0), 3, "another entry that the app picks shows");
        assert!(edited.land_entry(&escape(), &mut part, merged, set));
        assert_eq!(part, [0, 10, 5], "the value of the app stays and the other one is back");
        assert_eq!(shown(&edited, &part), 0, "without a gesture the list shows the current entry");

        // The app changes the third number and sets it back to the one of the entry.
        let (mut edited, mut part) = (EditedPart::default(), [1, 10, 10]);
        edited.land_entry(&opened().into_iter().collect(), &mut part, merged, set);
        for third in [5, 20] {
            part[2] = third;
            assert!(!edited.land_entry(&EditEvents::new(), &mut part, merged, set));
        }
        assert!(edited.land_entry(&escape(), &mut part, merged, set));
        assert_eq!(part, [1, 10, 20], "the last value of the app stays");
    }

    /// Another control changes one value of a part while a field edits another. When the field's own number changes with it,
    /// the edit ends without a value from before, and the part is the merged one. An Undo, or a cancel without such a
    /// change, leaves the part as it is.
    #[test]
    fn a_change_that_ends_an_edit_gives_back_what_only_the_edit_changed() {
        type Pair = [i32; 2];
        // A turn swaps the two numbers, so the number from before the edit comes back in the other place.
        let merged = |start: &Pair, _: &Pair, _: &Pair| [start[1], start[0]];
        let set = |pair: &mut Pair, number: i32| pair[0] = number;
        let held = Mixed::Same(Some(4));
        for (reason, before, turns, left) in [
            (CancelReason::HostChanged, None, true, [8, 4]),
            (CancelReason::HostChanged, None, false, [7, 8]),
            (CancelReason::UndoDuringGesture, None, true, [8, 7]),
            (CancelReason::Escape, Some(held), true, [8, 4]),
            (CancelReason::Escape, Some(held), false, [4, 8]),
        ] {
            let (mut edited, mut pair) = (EditedPart::default(), [4, 8]);
            let typed = [EditEvent::begin(ID, held, "Width".into(), None), EditEvent::update(ID, Some(7))];
            assert!(edited.land_merged(&typed.into_iter().collect(), false, &mut pair, merged, set));
            assert_eq!(pair, [7, 8]);
            if turns {
                pair.swap(0, 1);
            }
            let wrote = edited.land_merged(&EditEvent::cancel(ID, reason, before).into(), false, &mut pair, merged, set);
            assert_eq!((pair, wrote), (left, left != [7, 8] && left != [8, 7]), "{reason:?}, turned: {turns}");
        }
    }

    /// The app rounds a typed number to fives. That is no change of the app, so a cancel gives the number from before.
    #[test]
    fn a_part_that_the_app_stores_rounded_is_no_change_of_the_app() {
        let held = Mixed::Same(Some(4));
        let set = |part: &mut i32, number: i32| *part = number;
        for (app, left) in [(None, 4), (Some(9), 9)] {
            let (mut edited, mut part) = (EditedPart::default(), 4);
            let typed = [EditEvent::begin(ID, held, "Gain".into(), None), EditEvent::update(ID, Some(7))];
            edited.land_whole(&typed.into_iter().collect(), false, &mut part, set);
            part = 5;
            edited.stored_as(&part);
            part = app.unwrap_or(part);
            edited.land_whole(&EditEvent::cancel(ID, CancelReason::Escape, Some(held)).into(), false, &mut part, set);
            assert_eq!(part, left, "the app sets {app:?}");
        }
    }
}
