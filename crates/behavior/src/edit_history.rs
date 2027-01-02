//! `EditHistory<T>`: the undo and redo of a dialog, a tool session or the keymap editor, fed by edit events.

use crate::value::{EditEvent, GestureId, Mixed, Value};
use std::sync::Arc;

/// Most steps a history keeps.
const LIMIT: usize = 100;

/// How a value weighs under a history's budget.
type Weigh<T> = fn(&T) -> usize;

/// Which way [`EditHistory::step`] goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Step {
    /// Back to the value before the latest step.
    Undo,
    /// Forward again after an undo.
    Redo,
}

/// One step: the value it leaves and the name the undo entry shows.
#[derive(Clone, Debug)]
struct Entry<T> {
    /// Shared with the copies of the history.
    value: Arc<T>,
    name: Arc<str>,
    /// The weight of `value` under the history's budget ([`EditHistory::with_budget`]).
    weight: usize,
}

/// The gesture under way: its name, taken from its `Begin`.
#[derive(Clone, Debug)]
struct Open {
    id: GestureId,
    name: Arc<str>,
}

/// Undo and redo stacks of a value `T`, at most 100 steps. A gesture is one step: `Begin` opens it, `Commit` closes it,
/// `Cancel` drops it, and a `Set` is one step by itself. A commit that leaves the value as it was records nothing.
/// A clone shares the values of its steps, so keeping one as a checkpoint copies no `T`.
#[derive(Clone, Debug)]
pub struct EditHistory<T> {
    undo: Vec<Entry<T>>,
    redo: Vec<Entry<T>>,
    /// The value as of the latest step.
    settled: Arc<T>,
    /// The weight of `settled`; 0 without a budget.
    settled_weight: usize,
    open: Option<Open>,
    /// The most summed weight the undo steps keep, and how a value weighs.
    budget: Option<(usize, Weigh<T>)>,
}

impl<T: Value> EditHistory<T> {
    /// A history that starts at `now`.
    pub fn new(now: &T) -> Self {
        EditHistory { undo: Vec::new(), redo: Vec::new(), settled: Arc::new(now.clone()), settled_weight: 0, open: None, budget: None }
    }

    /// The undo steps' summed weight stays at or under `max`: after each push the oldest go first, the newest always
    /// stays; each weight is measured once at push. Without a budget nothing changes.
    #[must_use]
    pub fn with_budget(mut self, max: usize, weight: fn(&T) -> usize) -> Self {
        self.settled_weight = weight(&self.settled);
        self.budget = Some((max, weight));
        self.trim();
        self
    }

    /// Drops the oldest undo steps while their summed weight passes the budget; the newest stays.
    fn trim(&mut self) {
        let Some((max, _)) = self.budget else { return };
        let mut total = self.undo.iter().fold(0usize, |sum, entry| sum.saturating_add(entry.weight));
        let mut gone = 0;
        while total > max && gone + 1 < self.undo.len() {
            total = total.saturating_sub(self.undo[gone].weight);
            gone += 1;
        }
        self.undo.drain(..gone);
    }

    /// Takes in one event. Events of a gesture other than the open one are ignored. A concrete
    /// before value captures changes made outside history since the preceding edit.
    pub fn record(&mut self, event: &EditEvent<T>) {
        match event {
            EditEvent::Begin { id, label, .. } => self.open = Some(Open { id: *id, name: label.clone() }),
            EditEvent::Update { .. } => {}
            EditEvent::Commit { id, before, after } => {
                if let Some(open) = self.open.take_if(|open| open.id == *id) {
                    self.push(before, after, open.name);
                }
            }
            EditEvent::Cancel { id, .. } => {
                if self.open.as_ref().is_some_and(|open| open.id == *id) {
                    self.open = None;
                }
            }
            EditEvent::Set { before, after, label, .. } => {
                self.open = None;
                self.push(before, after, label.clone());
            }
        }
    }

    /// A gesture is open: a caller that restores a draft waits for it to end.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    fn push(&mut self, before: &Mixed<T>, after: &T, name: Arc<str>) {
        let weight = match before.same() {
            Some(value) => self.budget.map_or(0, |(_, weigh)| weigh(value)),
            None => self.settled_weight,
        };
        let before = before.same().map_or_else(|| Arc::clone(&self.settled), |value| Arc::new(value.clone()));
        self.settled = Arc::new(after.clone());
        self.settled_weight = self.budget.map_or(0, |(_, weigh)| weigh(after));
        if *after == *before {
            return;
        }
        if self.undo.len() >= LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(Entry { value: before, name, weight });
        self.redo.clear();
        self.trim();
    }

    /// Steps `now` back or forward. False when there is nowhere to go. An open gesture is abandoned.
    pub fn step(&mut self, now: &mut T, step: Step) -> bool {
        self.open = None;
        let (from, to) = match step {
            Step::Undo => (&mut self.undo, &mut self.redo),
            Step::Redo => (&mut self.redo, &mut self.undo),
        };
        let Some(entry) = from.pop() else { return false };
        let weight = std::mem::replace(&mut self.settled_weight, entry.weight);
        let left = std::mem::replace(now, T::clone(&entry.value));
        to.push(Entry { value: Arc::new(left), name: entry.name, weight });
        self.settled = entry.value;
        true
    }

    /// Takes back the newest undo step without a redo entry, for an edit that was refused: `settled` returns to the
    /// value before the step, which is returned for the caller to apply, and the redo steps stay as they were. `None`
    /// when there is no step.
    pub fn take_back(&mut self) -> Option<T> {
        self.open = None;
        let entry = self.undo.pop()?;
        self.settled_weight = entry.weight;
        self.settled = entry.value;
        Some(T::clone(&self.settled))
    }

    /// Changes every value the history holds, from the oldest undo step to the last redo step, for a change made outside it that
    /// undo and redo must not take back.
    pub fn rebase(&mut self, mut change: impl FnMut(&mut T)) {
        let weigh = self.budget.map(|(_, weigh)| weigh);
        let mut rebase = |value: &mut Arc<T>, weight: &mut usize| {
            change(Arc::make_mut(value));
            *weight = weigh.map_or(0, |weigh| weigh(value));
        };
        for entry in &mut self.undo {
            rebase(&mut entry.value, &mut entry.weight);
        }
        rebase(&mut self.settled, &mut self.settled_weight);
        for entry in self.redo.iter_mut().rev() {
            rebase(&mut entry.value, &mut entry.weight);
        }
        self.trim();
    }

    /// An undo would change something.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// The value an undo would restore: the value before the latest step.
    pub fn undo_value(&self) -> Option<&T> {
        self.undo.last().map(|entry| &*entry.value)
    }

    /// A redo would change something.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// How many steps a redo can go forward.
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Mixed;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn set(before: i32, after: i32) -> EditEvent<i32> {
        EditEvent::set(Mixed::Same(before), after, "Fill".into(), None)
    }

    #[test]
    fn a_rebase_changes_the_values_of_every_step() {
        let set = |before: (i32, i32), after: (i32, i32)| EditEvent::set(Mixed::Same(before), after, Arc::from("Edit"), None);
        let mut history = EditHistory::new(&(0, 0));
        history.record(&set((0, 0), (1, 0)));
        history.record(&set((1, 0), (2, 0)));
        let mut now = (2, 0);
        assert!(history.step(&mut now, Step::Undo));
        history.rebase(|value| value.1 = 5);
        now.1 = 5;
        assert!(history.step(&mut now, Step::Undo));
        assert_eq!(now, (0, 5));
        assert!(history.step(&mut now, Step::Redo) && history.step(&mut now, Step::Redo));
        assert_eq!(now, (2, 5));
    }

    #[test]
    fn undo_restores_selection_changed_between_edits() {
        let mut history = EditHistory::new(&(0, 0));
        history.record(&EditEvent::set(Mixed::Same((0, 1)), (1, 0), "Remove".into(), None));
        let mut now = (1, 0);
        assert!(history.step(&mut now, Step::Undo));
        assert_eq!(now, (0, 1));
        assert!(history.step(&mut now, Step::Redo));
        assert_eq!(now, (1, 0));
    }

    #[test]
    fn a_take_back_returns_the_earlier_value_keeps_redo_and_settles() {
        let mut history = EditHistory::new(&0);
        history.record(&set(0, 1));
        history.record(&set(1, 2));
        history.record(&set(2, 5));
        let mut now = 5;
        assert!(history.step(&mut now, Step::Undo));
        assert_eq!(now, 2);
        assert!(history.can_redo());

        assert_eq!(history.take_back(), Some(1), "the value before the newest step");
        assert!(history.can_redo(), "redo is as it was");
        let mut now = 1;
        assert!(history.step(&mut now, Step::Undo));
        assert_eq!(now, 0, "the undo takes the step before the one taken back");
    }

    /// A value that counts how often it is cloned, over all its copies.
    #[derive(Debug)]
    struct Counted {
        value: i32,
        clones: Arc<AtomicUsize>,
    }

    impl Clone for Counted {
        fn clone(&self) -> Self {
            self.clones.fetch_add(1, Ordering::Relaxed);
            Counted { value: self.value, clones: Arc::clone(&self.clones) }
        }
    }

    impl PartialEq for Counted {
        fn eq(&self, other: &Self) -> bool {
            self.value == other.value
        }
    }

    #[test]
    fn a_checkpoint_of_a_history_copies_none_of_its_values_and_keeps_its_steps() {
        let clones = Arc::new(AtomicUsize::new(0));
        let counted = |value| Counted { value, clones: Arc::clone(&clones) };
        let mut history = EditHistory::new(&counted(0));
        for n in 0..5 {
            history.record(&EditEvent::set(Mixed::Same(counted(n)), counted(n + 1), "Fill".into(), None));
        }
        let mut now = counted(5);
        assert!(history.step(&mut now, Step::Undo));

        let made = clones.load(Ordering::Relaxed);
        let mut checkpoint = history.clone();
        assert_eq!(clones.load(Ordering::Relaxed), made, "the checkpoint shares the undo, redo and settled values");

        assert!(history.step(&mut now, Step::Undo));
        history.record(&EditEvent::set(Mixed::Same(counted(3)), counted(9), "Fill".into(), None));
        assert!(!history.can_redo(), "the edit after the checkpoint dropped redo");
        let mut now = counted(4);
        assert!(checkpoint.step(&mut now, Step::Redo), "the checkpoint still has its redo step");
        assert_eq!(now.value, 5);
        assert!(checkpoint.step(&mut now, Step::Undo));
        assert!(checkpoint.step(&mut now, Step::Undo));
        assert_eq!(now.value, 3, "and the undo steps it was taken with");
    }

    fn weigh(value: &i32) -> usize {
        usize::try_from(*value).unwrap_or(0)
    }

    fn undo_weight(history: &EditHistory<i32>) -> usize {
        history.undo.iter().map(|entry| entry.weight).sum()
    }

    #[test]
    fn a_weight_budget_drops_the_oldest_steps_and_keeps_the_newest() {
        let mut history = EditHistory::new(&0).with_budget(10, weigh);
        for (before, after) in [(0, 4), (4, 5), (5, 6)] {
            history.record(&set(before, after));
        }
        assert_eq!(history.undo.len(), 3, "weights 0, 4 and 5 fit");
        history.record(&set(6, 7));
        assert_eq!(history.undo.len(), 1, "the oldest went until the sum fit, the newest stayed");

        let mut now = 7;
        assert!(history.step(&mut now, Step::Undo));
        assert_eq!(now, 6);
        assert!(!history.can_undo());
        assert!(history.step(&mut now, Step::Redo));
        assert_eq!((now, undo_weight(&history)), (7, 6), "the redo gave the step back with its own weight");

        history.record(&set(7, 9));
        assert_eq!((history.undo.len(), undo_weight(&history)), (1, 7), "6 + 7 passes 10, the oldest went");

        assert!(history.step(&mut now, Step::Undo));
        history.record(&set(7, 8));
        assert_eq!(history.redo_len(), 0, "a new step after an undo clears redo");
        assert_eq!(undo_weight(&history), 7);

        let mut long = EditHistory::new(&0).with_budget(usize::MAX, |_| 1);
        for n in 0..120 {
            long.record(&set(n, n + 1));
        }
        assert_eq!(long.undo.len(), LIMIT, "the step limit still applies");

        let mut free = EditHistory::new(&0);
        for n in 0..3 {
            free.record(&set(n, n + 1));
        }
        assert_eq!((free.undo.len(), undo_weight(&free)), (3, 0), "without a budget nothing is trimmed or weighed");
    }

    #[test]
    fn redo_len_counts_the_undone_steps_until_a_new_step() {
        let mut history = EditHistory::new(&0);
        history.record(&set(0, 1));
        history.record(&set(1, 2));
        let mut now = 2;
        assert!(history.step(&mut now, Step::Undo));
        assert!(history.step(&mut now, Step::Undo));
        assert_eq!(history.redo_len(), 2);
        assert!(history.step(&mut now, Step::Redo));
        assert_eq!(history.redo_len(), 1);
        history.record(&set(1, 7));
        assert_eq!(history.redo_len(), 0, "a new step drops the redo steps");
    }
}
