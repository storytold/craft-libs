//! Reading without copying ([`Look`], [`Reader`]), and the limit on what one call copies
//! ([`Work`]).

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Deref;
use std::sync::Arc;

use crate::cos::{Dict, Document, ObjRef, Object};

use super::LayerError;

/// Most references followed from one entry to its value, as [`Document::resolve`] follows them.
pub(crate) const MAX_HOPS: usize = 32;
/// Most objects a [`Reader`] keeps at hand.
const MAX_HELD: usize = 4096;
/// Most values one call copies from objects it opens again in the same pass. An object named once
/// is never charged here, so only a file whose usage applications (or layers) share large objects
/// can reach it. Readers read at most 65,536 groups over all the applications.
const MAX_REPEATED: usize = 1_048_576;
/// Most values one call opens for editing in all, counting a direct value again for each level it
/// is opened at.
const MAX_OPENED: usize = 8_388_608;
/// Bytes of a name or a string that count as one more value.
const BYTES_PER_VALUE: usize = 32;

static NULL: Object = Object::Null;

/// An entry's value: the direct one where it stands, or the object a reference leads to.
pub(crate) enum Look<'a> {
    Here(&'a Object),
    There(Arc<Object>),
}

impl Deref for Look<'_> {
    type Target = Object;

    fn deref(&self) -> &Object {
        match self {
            Self::Here(o) => o,
            Self::There(o) => o,
        }
    }
}

/// Reads one document's objects and keeps them at hand: an object too large for the document's
/// own cache would otherwise be parsed again for every entry that names it.
pub(crate) struct Reader<'d> {
    doc: &'d Document,
    held: HashMap<ObjRef, Arc<Object>>,
}

impl<'d> Reader<'d> {
    pub(crate) fn of(doc: &'d Document) -> Self {
        Self { doc, held: HashMap::new() }
    }

    pub(crate) fn doc(&self) -> &'d Document {
        self.doc
    }

    pub(crate) fn get(&mut self, at: ObjRef) -> Arc<Object> {
        if let Some(object) = self.held.get(&at) {
            return object.clone();
        }
        let object = self.doc.get(at);
        if self.held.len() >= MAX_HELD {
            self.held.clear();
        }
        self.held.insert(at, object.clone());
        object
    }

    /// The value of `entry` as [`Document::resolve`] finds it, a direct one not copied.
    pub(crate) fn look<'a>(&mut self, entry: &'a Object) -> Look<'a> {
        let Object::Ref(head) = entry else { return Look::Here(entry) };
        let mut held = self.get(*head);
        for _ in 0..MAX_HOPS {
            let Object::Ref(next) = &*held else { break };
            held = self.get(*next);
        }
        Look::There(held)
    }

    /// The value at `key`, null when there is none.
    pub(crate) fn entry<'a>(&mut self, dict: &'a Dict, key: &[u8]) -> Look<'a> {
        dict.get(key).map_or(Look::Here(&NULL), |value| self.look(value))
    }
}

/// What one call may still copy. It is charged with the full nested size of a value before the
/// value is copied, so a call past the limit has not made the copy.
pub(crate) struct Work {
    repeated: Cell<usize>,
    opened: Cell<usize>,
    /// Objects opened in this pass.
    seen: Cell<HashSet<u32>>,
}

impl Work {
    pub(crate) fn new() -> Self {
        Self::with_limits(MAX_REPEATED, MAX_OPENED)
    }

    fn with_limits(repeated: usize, opened: usize) -> Self {
        Self { repeated: Cell::new(repeated), opened: Cell::new(opened), seen: Cell::default() }
    }

    /// Starts a pass over the file: each object may be opened once in it without counting as
    /// repeated. What is left of the limits carries over.
    pub(crate) fn next_pass(&self) {
        self.seen.set(HashSet::new());
    }

    /// Charges `value`, about to be copied or read whole; `at` is the object it is, if it is one.
    pub(crate) fn charge(&self, at: Option<ObjRef>, value: &Object) -> Result<(), LayerError> {
        let again = at.is_some_and(|at| {
            let mut seen = self.seen.take();
            let again = !seen.insert(at.num);
            self.seen.set(seen);
            again
        });
        let limit = if again { self.repeated.get().min(self.opened.get()) } else { self.opened.get() };
        let size = values_in(value, limit).ok_or(LayerError::TooMuchWork)?;
        #[cfg(test)]
        CHARGED.with(|n| n.set(n.get().saturating_add(size)));
        self.opened.set(self.opened.get().saturating_sub(size));
        if again {
            self.repeated.set(self.repeated.get().saturating_sub(size));
        }
        Ok(())
    }
}

/// How many values a copy of `root` makes at every depth, long names and strings counting as
/// several; `None` once that passes `limit`, where the walk stops.
fn values_in(root: &Object, limit: usize) -> Option<usize> {
    let mut count = 0usize;
    let mut stack = vec![root];
    while let Some(object) = stack.pop() {
        let mut size = 1usize;
        let dict = match object {
            Object::Name(n) => {
                size = size.saturating_add(n.len() / BYTES_PER_VALUE);
                None
            }
            Object::String(s) => {
                size = size.saturating_add(s.bytes.len() / BYTES_PER_VALUE);
                None
            }
            Object::Dict(d) => Some(d),
            Object::Stream(s) => Some(&s.dict),
            Object::Array(items) => {
                // Checked before the stack takes them, so the walk itself stays within `limit`.
                if count.saturating_add(items.len()) > limit {
                    return None;
                }
                stack.extend(items);
                None
            }
            _ => None,
        };
        if let Some(d) = dict {
            if count.saturating_add(d.len()) > limit {
                return None;
            }
            for (key, value) in d.iter() {
                size = size.saturating_add(1).saturating_add(key.len() / BYTES_PER_VALUE);
                stack.push(value);
            }
        }
        count = count.saturating_add(size);
        if count > limit {
            return None;
        }
    }
    Some(count)
}

#[cfg(test)]
thread_local! {
    /// Values charged on this thread, for tests of how the work of a call grows.
    pub(crate) static CHARGED: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::super::{LayerEdit, OutputState, set_properties_all};
    use super::*;
    use crate::cos::PdfString;

    fn nulls(n: usize) -> Object {
        Object::Array(vec![Object::Null; n])
    }

    #[test]
    fn a_value_is_measured_at_every_depth_and_by_the_length_of_its_text() {
        let nested = Object::Array(vec![nulls(10), nulls(20)]);
        assert_eq!(values_in(&nested, 100), Some(33));
        let mut d = Dict::new();
        d.set("Key", nested);
        assert_eq!(values_in(&Object::Dict(d), 100), Some(35), "a dictionary, its key and what the key holds");
        let text = Object::String(PdfString { bytes: vec![b'a'; 3200], hex: false });
        assert_eq!(values_in(&text, 1000), Some(101));
    }

    #[test]
    fn a_measure_stops_at_its_limit() {
        assert_eq!(values_in(&nulls(10), 11), Some(11));
        assert_eq!(values_in(&nulls(10), 10), None);
        assert_eq!(values_in(&nulls(1_000_000), 10), None);
    }

    #[test]
    fn only_an_object_opened_again_in_one_pass_counts_as_repeated() {
        let work = Work::with_limits(15, 1000);
        let (a, b) = (ObjRef::new(1, 0), ObjRef::new(2, 0));
        assert!(work.charge(Some(a), &nulls(10)).is_ok());
        assert!(work.charge(Some(b), &nulls(10)).is_ok(), "another object");
        assert!(work.charge(None, &nulls(10)).is_ok(), "a direct value");
        work.next_pass();
        assert!(work.charge(Some(a), &nulls(10)).is_ok(), "the next pass");
        assert!(work.charge(Some(a), &nulls(10)).is_ok(), "within the limit");
        assert_eq!(work.charge(Some(a), &nulls(10)), Err(LayerError::TooMuchWork));
    }

    #[test]
    fn everything_opened_is_held_to_one_total() {
        let work = Work::with_limits(1000, 25);
        assert!(work.charge(Some(ObjRef::new(1, 0)), &nulls(10)).is_ok());
        assert!(work.charge(None, &nulls(10)).is_ok());
        assert_eq!(work.charge(Some(ObjRef::new(2, 0)), &nulls(10)), Err(LayerError::TooMuchWork));
    }

    /// What two equal edits charge in a file of `layers` layers whose `/AS` names one View
    /// application `views` times, when they set `state` as every layer's print and export state.
    fn charged(layers: usize, views: usize, state: OutputState) -> usize {
        let mut doc = Document::new_empty();
        let mut group = Dict::new();
        group.set("Type", Object::name("OCG"));
        let groups: Vec<ObjRef> = (0..layers).map(|_| doc.add(Object::Dict(group.clone()))).collect();
        let list = Object::Array(groups.iter().copied().map(Object::Ref).collect());
        let mut app = Dict::new();
        app.set("Event", Object::name("View"));
        app.set("Other", nulls(views));
        let app = doc.add(Object::Dict(app));
        let mut config = Dict::new();
        config.set("Order", list.clone());
        config.set("AS", Object::Array(vec![Object::Ref(app); views]));
        let mut ocp = Dict::new();
        ocp.set("OCGs", list);
        ocp.set("D", Object::Dict(config));
        let mut catalog = Dict::new();
        catalog.set("OCProperties", Object::Dict(ocp));
        let root = doc.add(Object::Dict(catalog));
        doc.trailer_mut().set("Root", Object::Ref(root));
        let edit = LayerEdit { print: Some(state), export: Some(state), ..LayerEdit::default() };
        CHARGED.set(0);
        for _ in 0..2 {
            set_properties_all(&mut doc, &groups, &edit).unwrap();
        }
        CHARGED.get()
    }

    #[test]
    fn the_work_of_an_edit_grows_with_the_layers_and_not_with_their_square() {
        let charged = charged(2000, 0, OutputState::Never);
        assert!(charged < 2000 * 100, "{charged} values for 2,000 layers");
    }

    #[test]
    fn applications_for_another_event_are_not_charged_for_each_entry_naming_them() {
        let charged = charged(2, 4000, OutputState::WhenVisible);
        assert!(charged < 4000 * 20, "{charged} values for 4,000 entries");
    }
}
