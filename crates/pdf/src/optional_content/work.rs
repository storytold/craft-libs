//! Reading without copying ([`Look`], [`Reader`]), and the limits on what one call loads, keeps and
//! copies ([`Work`]). Each is a limit on size: a small file can list many numbers at one place of
//! an object stream, and each number is then a large object of its own.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

use crate::cos::{Dict, Document, ObjRef, Object, XrefEntry, held_bytes, measured};

use super::{LayerError, listed_layers};

/// Most references followed from one entry to its value, as [`Document::resolve`] follows them.
pub(crate) const MAX_HOPS: usize = 32;
/// Most bytes of objects a [`Store`] keeps, beside the last object larger than this.
pub(crate) const MAX_HELD_BYTES: usize = 8 << 20;
/// Bytes of objects one call may load from the file, one counted again each time it is loaded and
/// at no less than the reading it took ([`Reader::get`]): this many, [`LOADED_BYTES_PER_BYTE`] more
/// for each byte of the file, and, for a call on many layers, as many more as the layers the file
/// lists add, up to [`MAX_COUNTED_LAYERS`].
const LOADED_BYTES: usize = 512 << 20;
const LOADED_BYTES_PER_BYTE: usize = 16;
const LOADED_BYTES_PER_LAYER: usize = 16 << 10;
const MAX_COUNTED_LAYERS: usize = 65_536;
/// What a byte of copied text counts as: what parsing it does (`TEXT` in `cos/read_work.rs`).
const BYTES_PER_TEXT_BYTE: usize = 8;
/// Most names a [`Store`] remembers, and the longest: no name this module looks for is longer.
const MAX_NAMES: usize = 65_536;
const MAX_NAME_BYTES: usize = 32;
/// Values one call may open for editing (each is copied), an object again each time it is opened:
/// this many, as many more as the layers the file lists add, up to [`MAX_OPENED`], and one more
/// for each byte of the file, up to [`MAX_OPENED`] again. The bytes are those on disk, which an
/// object named many times does not add to.
const OPENED: usize = 1_048_576;
const OPENED_PER_LAYER: usize = 128;
const MAX_OPENED: usize = 8_388_608;
/// Bytes of a name, a string or a key that take the room of one more value.
pub(crate) const BYTES_PER_VALUE: usize = 32;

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

/// Objects of the file that one call has loaded, and what it may still load.
struct Store {
    held: HashMap<ObjRef, Arc<Object>>,
    /// Bytes `held` keeps.
    bytes: usize,
    /// The last object larger than [`MAX_HELD_BYTES`]. The document's own cache keeps no object
    /// that large for long either, and many entries may name one.
    large: Option<(ObjRef, Arc<Object>)>,
    /// The name each object is, `None` for one that is no name of [`MAX_NAME_BYTES`] or less: what
    /// is asked of a large object where a name belongs, without the object.
    names: HashMap<ObjRef, Option<Vec<u8>>>,
    /// Bytes that may still be loaded.
    left: usize,
    /// Whether an object was not read because of that limit.
    spent: bool,
}

impl Store {
    fn new(left: usize) -> Self {
        Self { held: HashMap::new(), bytes: 0, large: None, names: HashMap::new(), left, spent: false }
    }

    fn find(&self, at: ObjRef) -> Option<Arc<Object>> {
        let large = self.large.as_ref().filter(|(r, _)| *r == at).map(|(_, object)| object);
        self.held.get(&at).or(large).cloned()
    }

    /// Counts `bytes` as loaded; false when that is past the limit, after which nothing more is.
    fn spend(&mut self, bytes: usize) -> bool {
        let rest = self.left.checked_sub(bytes);
        self.left = rest.unwrap_or(0);
        self.spent |= rest.is_none();
        rest.is_some()
    }

    fn keep(&mut self, at: ObjRef, object: &Arc<Object>, bytes: usize) {
        if bytes > MAX_HELD_BYTES {
            self.large = Some((at, object.clone()));
            return;
        }
        if self.bytes.saturating_add(bytes) > MAX_HELD_BYTES {
            self.held.clear();
            self.bytes = 0;
        }
        self.held.insert(at, object.clone());
        self.bytes = self.bytes.saturating_add(bytes);
        #[cfg(test)]
        MOST_HELD.set(MOST_HELD.get().max(self.bytes));
    }

    fn remember(&mut self, at: ObjRef, name: Option<Vec<u8>>) {
        if self.names.len() >= MAX_NAMES {
            self.names.clear();
        }
        self.names.insert(at, name);
    }
}

/// Reads one document's objects. Readers of one call share what they loaded, as the document is
/// edited between them.
pub(crate) struct Reader<'d> {
    doc: &'d Document,
    store: Rc<RefCell<Store>>,
}

impl<'d> Reader<'d> {
    /// A reader with no limit on what it loads.
    #[cfg(test)]
    pub(crate) fn unlimited(doc: &'d Document) -> Self {
        Self { doc, store: Rc::new(RefCell::new(Store::new(usize::MAX))) }
    }

    pub(crate) fn doc(&self) -> &'d Document {
        self.doc
    }

    /// Counts a copy of `bytes` bytes of text as loaded, as an object that holds them is; false when
    /// that is past the limit ([`Work::finish`]).
    pub(crate) fn spend_text(&mut self, bytes: usize) -> bool {
        self.store.try_borrow_mut().is_ok_and(|mut store| store.spend(bytes.saturating_mul(BYTES_PER_TEXT_BYTE)))
    }

    /// Whether the object at `at` is the file's own, and so the same in every state of the
    /// document in which this is true. An edited one is in memory and may change.
    fn is_from_file(&self, at: ObjRef) -> bool {
        let edited_stream = || matches!(self.doc.xref_entry(at.num), Some(XrefEntry::InStream { stream, .. }) if self.doc.is_edited(stream));
        !self.doc.is_edited(at.num) && !edited_stream()
    }

    /// The object at `at`; null once the limit on loading is passed ([`Work::finish`]). A load is
    /// charged the size of the object or the reading it took, whichever is more: an object that
    /// fails to parse after a megabyte is null, and the megabyte is read again for the next number
    /// that names the place. What the document itself still has at hand takes no reading.
    pub(crate) fn get(&mut self, at: ObjRef) -> Arc<Object> {
        let Ok(mut store) = self.store.try_borrow_mut() else { return self.doc.get(at) };
        if !self.is_from_file(at) {
            if store.spent {
                return Arc::new(Object::Null);
            }
            let (object, read) = measured(|| self.doc.get(at));
            store.spend(read);
            return object;
        }
        if let Some(object) = store.find(at) {
            return object;
        }
        if store.spent {
            return Arc::new(Object::Null);
        }
        let (object, read) = measured(|| self.doc.get(at));
        let bytes = held_bytes(&object, self.doc.bytes(), 0);
        #[cfg(test)]
        LOADED.set(LOADED.get().saturating_add(bytes.max(read)));
        if !store.spend(bytes.max(read)) {
            return Arc::new(Object::Null);
        }
        store.keep(at, &object, bytes);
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

    /// The name `entry` leads to; `None` for anything else, a name longer than any this module
    /// looks for included. Once read, it is known without loading the object again.
    pub(crate) fn name(&mut self, entry: &Object) -> Option<Vec<u8>> {
        let Object::Ref(head) = entry else { return short_name(entry) };
        let mut at = *head;
        for _ in 0..=MAX_HOPS {
            let from_file = self.is_from_file(at);
            if from_file && let Some(known) = self.store.try_borrow().ok().and_then(|s| s.names.get(&at).cloned()) {
                return known;
            }
            let object = self.get(at);
            if let Object::Ref(next) = &*object {
                at = *next;
                continue;
            }
            let name = short_name(&object);
            if from_file && let Ok(mut store) = self.store.try_borrow_mut() {
                store.remember(at, name.clone());
            }
            return name;
        }
        None
    }

    /// The name at `key` ([`Self::name`]).
    pub(crate) fn name_at(&mut self, dict: &Dict, key: &[u8]) -> Option<Vec<u8>> {
        dict.get(key).and_then(|value| self.name(value))
    }
}

fn short_name(object: &Object) -> Option<Vec<u8>> {
    object.as_name().filter(|n| n.len() <= MAX_NAME_BYTES).map(<[u8]>::to_vec)
}

/// What one call may still load and copy. A value is charged at its full nested size before it is
/// copied, so a call past the limit has not made the copy.
pub(crate) struct Work {
    opened: Cell<usize>,
    store: Rc<RefCell<Store>>,
}

impl Work {
    /// For an edit of `doc`.
    pub(crate) fn of(doc: &Document) -> Self {
        let work = Self::reading(doc);
        let listed = work.allow_for_layers(doc);
        let for_layers = listed.saturating_mul(OPENED_PER_LAYER).saturating_add(OPENED).min(MAX_OPENED);
        work.opened.set(for_layers.saturating_add(doc.bytes().len().min(MAX_OPENED)));
        work
    }

    /// For a call that only reads, one layer.
    pub(crate) fn reading(doc: &Document) -> Self {
        Self::with_limits(0, doc.bytes().len().saturating_mul(LOADED_BYTES_PER_BYTE).saturating_add(LOADED_BYTES))
    }

    /// For a call that only reads, every layer.
    pub(crate) fn reading_all(doc: &Document) -> Self {
        let work = Self::reading(doc);
        work.allow_for_layers(doc);
        work
    }

    /// Allows loading for each layer `doc` lists, and gives how many it lists.
    fn allow_for_layers(&self, doc: &Document) -> usize {
        let listed = listed_layers(&mut self.reader(doc)).map_or(0, |listed| listed.len());
        self.allow_loading(listed.min(MAX_COUNTED_LAYERS).saturating_mul(LOADED_BYTES_PER_LAYER));
        listed
    }

    pub(crate) fn with_limits(opened: usize, loaded: usize) -> Self {
        Self { opened: Cell::new(opened), store: Rc::new(RefCell::new(Store::new(loaded))) }
    }

    fn allow_loading(&self, bytes: usize) {
        if let Ok(mut store) = self.store.try_borrow_mut() {
            store.left = store.left.saturating_add(bytes);
        }
    }

    /// A reader of `doc`, a state of the document this work is on.
    pub(crate) fn reader<'d>(&self, doc: &'d Document) -> Reader<'d> {
        Reader { doc, store: self.store.clone() }
    }

    /// `result`, unless the limit on loading was passed on the way: it may then rest on objects
    /// that were not read.
    pub(crate) fn finish<T>(&self, result: Result<T, LayerError>) -> Result<T, LayerError> {
        if self.spent() { Err(LayerError::TooMuchWork) } else { result }
    }

    fn spent(&self) -> bool {
        self.store.try_borrow().is_ok_and(|store| store.spent)
    }

    /// Charges `value`, about to be copied, read whole, or written as made by this call.
    pub(crate) fn charge(&self, value: &Object) -> Result<(), LayerError> {
        self.finish(Ok(()))?;
        let size = values_in(value, self.opened.get()).ok_or(LayerError::TooMuchWork)?;
        #[cfg(test)]
        CHARGED.set(CHARGED.get().saturating_add(size));
        self.opened.set(self.opened.get().saturating_sub(size));
        Ok(())
    }
}

impl Work {
    /// Charges a copy of `dict`, about to be made, at what [`Work::charge`] gives `Object::Dict(dict)`,
    /// without making one.
    pub(crate) fn charge_dict(&self, dict: &Dict) -> Result<(), LayerError> {
        self.finish(Ok(()))?;
        let limit = self.opened.get();
        let mut size = 1usize;
        for (key, value) in dict.iter() {
            size = size.saturating_add(1).saturating_add(key.len().div_ceil(BYTES_PER_VALUE));
            let rest = limit.checked_sub(size).ok_or(LayerError::TooMuchWork)?;
            size = size.saturating_add(values_in(value, rest).ok_or(LayerError::TooMuchWork)?);
        }
        if size > limit {
            return Err(LayerError::TooMuchWork);
        }
        #[cfg(test)]
        CHARGED.set(CHARGED.get().saturating_add(size));
        self.opened.set(limit - size);
        Ok(())
    }
}

/// The bytes of `object`'s own text, when it is a name or a string.
pub(crate) fn text_len(object: &Object) -> usize {
    match object {
        Object::Name(n) => n.len(),
        Object::String(s) => s.bytes.len(),
        _ => 0,
    }
}

/// How many values a copy of `root` makes at every depth. The text of a name, a string or a key
/// is an allocation of its own, so any of it counts as one more, and long text as several. `None`
/// once that passes `limit`, where the walk stops.
fn values_in(root: &Object, limit: usize) -> Option<usize> {
    let mut count = 0usize;
    let mut stack = vec![root];
    while let Some(object) = stack.pop() {
        let mut size = text_len(object).div_ceil(BYTES_PER_VALUE).saturating_add(1);
        let dict = match object {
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
                size = size.saturating_add(1).saturating_add(key.len().div_ceil(BYTES_PER_VALUE));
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
    /// Bytes of objects readers loaded on this thread, and the most any store kept of them, the
    /// large one left out.
    pub(crate) static LOADED: Cell<usize> = const { Cell::new(0) };
    pub(crate) static MOST_HELD: Cell<usize> = const { Cell::new(0) };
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
        assert_eq!(values_in(&Object::Dict(d), 100), Some(36), "a dictionary, its key, the key's text and what the key holds");
        let text = Object::String(PdfString { bytes: vec![b'a'; 3200], hex: false });
        assert_eq!(values_in(&text, 1000), Some(101));
        assert_eq!(values_in(&Object::name("A"), 100), Some(2), "a short name is an allocation too");
        assert_eq!(values_in(&Object::name(""), 100), Some(1));
    }

    #[test]
    fn a_dictionary_is_charged_as_the_value_that_holds_it_without_being_copied() {
        let mut dict = Dict::new();
        dict.set("Key", Object::Array(vec![nulls(10), Object::String(PdfString { bytes: vec![b'a'; 3200], hex: false })]));
        dict.set("Other", Object::name("A"));
        let (by_dict, by_value) = (Work::with_limits(1000, 0), Work::with_limits(1000, 0));
        assert_eq!(by_dict.charge_dict(&dict), Ok(()));
        assert_eq!(by_value.charge(&Object::Dict(dict.clone())), Ok(()));
        assert_eq!(by_dict.opened.get(), by_value.opened.get());
        assert!(by_dict.opened.get() < 1000 - 100, "the text of the string is charged");
        assert_eq!(Work::with_limits(50, 0).charge_dict(&dict), Err(LayerError::TooMuchWork));
    }

    #[test]
    fn every_copy_of_the_trailer_an_edit_keeps_is_charged_and_none_is_made_for_a_plain_edit_twice() {
        let trailer = |doc: &Document| {
            let work = Work::with_limits(usize::MAX, 0);
            work.charge_dict(doc.trailer()).unwrap();
            usize::MAX - work.opened.get()
        };
        let mut doc = Document::new_empty();
        doc.trailer_mut().set("Big", Object::String(PdfString { bytes: vec![b'a'; 32_000], hex: false }));
        let weight = trailer(&doc);
        assert!(weight > 1000);
        let mut group = Dict::new();
        group.set("Type", Object::name("OCG"));
        let layer = doc.add(Object::Dict(group));
        let list = Object::Array(vec![Object::Ref(layer)]);
        let mut ocp = Dict::new();
        ocp.set("OCGs", list);
        let mut catalog = Dict::new();
        catalog.set("OCProperties", Object::Dict(ocp));
        let root = doc.add(Object::Dict(catalog));
        doc.trailer_mut().set("Root", Object::Ref(root));
        let weight = trailer(&doc);
        let charged_by = |edit: &LayerEdit| {
            CHARGED.set(0);
            set_properties_all(&mut doc.clone(), &[layer], edit).unwrap();
            CHARGED.get()
        };
        let plain = charged_by(&LayerEdit { locked: Some(true), ..LayerEdit::default() });
        let outputs = charged_by(&LayerEdit { print: Some(OutputState::Never), ..LayerEdit::default() });
        assert!((weight..2 * weight).contains(&plain), "one copy: {plain} values, the trailer is {weight}");
        assert!(outputs >= 2 * weight, "two copies: {outputs} values, the trailer is {weight}");
    }

    /// A trailer that fits one charged copy but not two: a plain edit copies it once, the edit of
    /// an output state twice and is refused whole, and neither the edit nor the count of holders
    /// that precedes it copies it where no charge sees.
    #[test]
    fn a_trailer_that_fits_one_charged_copy_but_not_two_is_copied_once_by_a_plain_edit() {
        let mut doc = Document::new_empty();
        let mut group = Dict::new();
        group.set("Type", Object::name("OCG"));
        let layer = doc.add(Object::Dict(group));
        let mut ocp = Dict::new();
        ocp.set("OCGs", Object::Array(vec![Object::Ref(layer)]));
        let mut catalog = Dict::new();
        catalog.set("OCProperties", Object::Dict(ocp));
        let root = doc.add(Object::Dict(catalog));
        doc.trailer_mut().set("Root", Object::Ref(root));
        let allowed = Work::of(&doc).opened.get();
        doc.trailer_mut().set("Big", nulls(allowed - 1000));
        let weight = {
            let work = Work::with_limits(usize::MAX, 0);
            work.charge_dict(doc.trailer()).unwrap();
            usize::MAX - work.opened.get()
        };
        assert!(weight < allowed && weight > allowed / 2 + 1000, "one copy fits, two do not: {weight} of {allowed}");
        assert!(doc.object_reader().document.shares_trailer_with(&doc), "the scan of the holders copies no trailer");
        let before = doc.read_state();
        let plain = LayerEdit { locked: Some(true), ..LayerEdit::default() };
        assert_eq!(set_properties_all(&mut doc, &[layer], &plain), Ok(()));
        assert!(!before.matches(&doc));
        let outputs = LayerEdit { print: Some(OutputState::Never), ..LayerEdit::default() };
        let before = doc.read_state();
        assert_eq!(set_properties_all(&mut doc, &[layer], &outputs), Err(LayerError::TooMuchWork));
        assert!(before.matches(&doc), "a refused edit leaves the document as it was");
    }

    #[test]
    fn a_measure_stops_at_its_limit() {
        assert_eq!(values_in(&nulls(10), 11), Some(11));
        assert_eq!(values_in(&nulls(10), 10), None);
        assert_eq!(values_in(&nulls(1_000_000), 10), None);
    }

    #[test]
    fn everything_opened_is_held_to_one_total() {
        let work = Work::with_limits(25, 0);
        assert_eq!(work.charge(&nulls(10)), Ok(()));
        assert_eq!(work.charge(&nulls(10)), Ok(()));
        assert_eq!(work.charge(&nulls(10)), Err(LayerError::TooMuchWork));
    }

    #[test]
    fn an_edit_may_copy_and_load_more_for_each_layer_of_the_file_up_to_a_total() {
        let allowed = |layers: u32| {
            let list = (0..layers).map(|n| Object::Ref(ObjRef::new(10 + n, 0))).collect();
            let mut ocp = Dict::new();
            ocp.set("OCGs", Object::Array(list));
            let mut catalog = Dict::new();
            catalog.set("OCProperties", Object::Dict(ocp));
            let mut doc = Document::new_empty();
            let root = doc.add(Object::Dict(catalog));
            doc.trailer_mut().set("Root", Object::Ref(root));
            let work = Work::of(&doc);
            let left = work.store.borrow().left;
            let size = doc.bytes().len();
            (work.opened.get() - size, left - size * LOADED_BYTES_PER_BYTE)
        };
        assert_eq!(allowed(0), (OPENED, LOADED_BYTES));
        assert_eq!(allowed(1000), (OPENED + 128_000, LOADED_BYTES + (16_000 << 10)));
        assert_eq!(allowed(100_000), (MAX_OPENED, LOADED_BYTES + (1 << 30)));
    }

    #[test]
    fn a_call_may_load_and_copy_more_for_each_byte_of_the_file() {
        let file = |padding: usize| {
            let text = format!("%PDF-1.5\n%{}\n1 0 obj<</Type/Catalog>>endobj\ntrailer<</Root 1 0 R>>\n", "x".repeat(padding));
            Document::open(text.into_bytes().into()).unwrap()
        };
        let allowed = |work: Work| (work.opened.get(), work.store.borrow().left);
        let (short, long) = (file(0), file(100_000));
        let (opened, loaded) = allowed(Work::of(&short));
        assert_eq!(allowed(Work::of(&long)), (opened + 100_000, loaded + 1_600_000));
        let (_, loaded) = allowed(Work::reading(&short));
        assert_eq!(allowed(Work::reading(&long)), (0, loaded + 1_600_000));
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
