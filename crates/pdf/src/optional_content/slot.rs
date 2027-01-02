//! Editing values that may be direct or indirect. [`Slot`] edits either in place and writes an
//! indirect one back only when it changed, unless another owner shares it ([`Shared`]).

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use crate::cos::{Dict, Document, ObjRef, Object};

use super::LayerError;
use super::owners::{RefCounts, refs_in};
use super::work::{MAX_HOPS, Reader, Work};

/// The object an entry's value lives in, following a chain of references to the last one, as far
/// as [`Reader::look`] follows it. `None` for a dangling reference; an error for a chain that goes
/// on past that, whose end an edit must not take for absent.
pub(crate) fn chase(reader: &mut Reader, head: ObjRef) -> Result<Option<(ObjRef, Arc<Object>)>, LayerError> {
    let mut at = head;
    let mut object = reader.get(at);
    for _ in 0..MAX_HOPS {
        let Object::Ref(next) = &*object else { break };
        at = *next;
        object = reader.get(at);
    }
    match &*object {
        Object::Ref(_) => Err(LayerError::Damaged("a chain of references is too long to follow".into())),
        Object::Null => Ok(None),
        _ => Ok(Some((at, object))),
    }
}

/// The objects that hold the values of more than one of the entries describing a configuration
/// (`/OCGs`, `/Order`, `/ON`, `/OFF`, `/Locked`, `/AS` and the usage applications in it), or that
/// anything else in the document names too, so a change to one of them must not show through the
/// others: an edit to such an array is written to the parent instead. Everything is shared in
/// [`Self::everything`].
pub(crate) struct Shared {
    all: bool,
    objects: HashSet<ObjRef>,
    /// Objects another part of the document (a page's membership dictionary, say) holds too.
    outside: HashSet<ObjRef>,
    /// Ownership outside the configuration could not be shown for any object.
    outside_all: bool,
    /// References that edits through this value copied into a parent entry: the array they came
    /// from still holds them, so each has one more holder than the counts say.
    copied: Rc<Cell<Vec<ObjRef>>>,
    work: Rc<Work>,
}

impl Shared {
    /// For an object edited where it is, whatever else names it. What is opened is charged to `work`.
    pub(crate) fn nothing(work: &Rc<Work>) -> Self {
        Self::with(false, work)
    }

    /// Nothing is written in place: for dictionaries that describe one layer, where an object
    /// that looks private may be another layer's too.
    pub(crate) fn everything(work: &Rc<Work>) -> Self {
        Self::with(true, work)
    }

    fn with(all: bool, work: &Rc<Work>) -> Self {
        Self { all, objects: HashSet::new(), outside: HashSet::new(), outside_all: false, copied: Rc::default(), work: work.clone() }
    }

    /// The objects named more than once by the `/OCProperties` of `catalog`. When `/Order` is too
    /// deep to read whole, or there are too many entries to read, everything counts as shared.
    /// When `/OCProperties` is an object something else names too, it and everything it holds count
    /// as held elsewhere, so closing a slot opened with this writes a copy of it into the catalog
    /// and leaves the other holder's as it was.
    pub(crate) fn of_catalog(doc: &Document, catalog: &Dict, counts: &RefCounts, work: &Rc<Work>) -> Self {
        let mut holders = Holders::new(work.reader(doc), counts);
        let entry = catalog.get(b"OCProperties");
        let ocp = holders.reader.entry(catalog, b"OCProperties");
        let held = !holders.lone(entry);
        let whole = ocp.as_dict().is_none_or(|ocp| holders.note_properties(ocp, held));
        if held && let Some(Object::Ref(head)) = entry {
            let at = holders.facts(*head).at;
            holders.outside.extend(at);
        }
        Self {
            all: !whole,
            objects: holders.shared,
            outside: holders.outside,
            outside_all: !counts.complete(),
            copied: Rc::default(),
            work: work.clone(),
        }
    }

    /// The references copied into a parent entry by edits so far, which are then taken off.
    pub(crate) fn take_copied(&self) -> Vec<ObjRef> {
        self.copied.take()
    }

    /// What the edit may still load and copy.
    pub(crate) fn work(&self) -> &Work {
        &self.work
    }

    /// Whether another entry of the configuration holds `object` too.
    pub(crate) fn holds(&self, object: ObjRef) -> bool {
        self.all || self.objects.contains(&object)
    }

    /// Whether something outside the configuration may hold `object` too, or that can't be ruled out.
    pub(crate) fn held_elsewhere(&self, object: ObjRef) -> bool {
        self.outside_all || self.outside.contains(&object)
    }
}

/// What the document shows about a reference.
#[derive(Clone, Copy)]
struct Facts {
    /// The object its value is in; `None` when it leads to none.
    at: Option<ObjRef>,
    /// Whether the entry is proven to be the only holder of that object.
    lone: bool,
}

/// Who holds the objects that a file's configurations name, gathered entry by entry.
struct Holders<'d> {
    reader: Reader<'d>,
    counts: &'d RefCounts,
    known: HashMap<ObjRef, Facts>,
    seen: HashSet<ObjRef>,
    /// Objects that more than one of the entries noted names.
    shared: HashSet<ObjRef>,
    /// Objects something else in the document holds too.
    outside: HashSet<ObjRef>,
    /// Entries that may still be read, over all the configurations.
    left: usize,
}

impl<'d> Holders<'d> {
    fn new(reader: Reader<'d>, counts: &'d RefCounts) -> Self {
        Self { reader, counts, known: HashMap::new(), seen: HashSet::new(), shared: HashSet::new(), outside: HashSet::new(), left: MAX_ORDER_ENTRIES }
    }

    fn facts(&mut self, head: ObjRef) -> Facts {
        if let Some(known) = self.known.get(&head) {
            return *known;
        }
        let at = chase(&mut self.reader, head).ok().flatten().map(|(at, _)| at);
        let facts = Facts { at, lone: self.counts.lone(&mut self.reader, head) };
        self.known.insert(head, facts);
        facts
    }

    /// Whether nothing else is found to hold what `entry` leads to; a direct value has one holder.
    fn lone(&mut self, entry: Option<&Object>) -> bool {
        entry.and_then(Object::as_ref).is_none_or(|head| self.facts(head).lone)
    }

    /// Notes the object `entry` names. `held` is whether a holder of the value the entry sits in is
    /// not alone in holding it: what such a value names is reachable from the other holder too.
    fn note(&mut self, entry: Option<&Object>, held: bool) {
        let Some(head) = entry.and_then(Object::as_ref) else { return };
        let Facts { at: Some(at), lone } = self.facts(head) else { return };
        if !self.seen.insert(at) {
            self.shared.insert(at);
        }
        if held || !lone {
            self.outside.insert(at);
        }
    }

    /// Counts one entry read; false when no more may be.
    fn read_one(&mut self) -> bool {
        let rest = self.left.checked_sub(1);
        self.left = rest.unwrap_or(0);
        rest.is_some()
    }

    /// Notes what `ocp` (the catalog's `/OCProperties`), its default configuration `/D` and its
    /// alternate configurations in `/Configs` name, the configurations themselves included. `held`
    /// is whether another holder holds `ocp`, which then holds all it names. False when not all of
    /// it was read: `/Order` too deep, or too many entries.
    fn note_properties(&mut self, ocp: &Dict, held: bool) -> bool {
        self.note(ocp.get(b"OCGs"), held);
        self.note(ocp.get(b"D"), held);
        let mut whole = true;
        if let Some(config) = self.reader.entry(ocp, b"D").as_dict() {
            let held = held || !self.lone(ocp.get(b"D"));
            whole &= self.note_config(config, held);
        }
        // The alternate configurations name lists the default one may name too.
        let alternates = self.reader.entry(ocp, b"Configs");
        let alternates = alternates.as_array().map_or(&[][..], Vec::as_slice);
        whole &= alternates.len() <= MAX_CONFIGS;
        for alternate in alternates.iter().take(MAX_CONFIGS) {
            self.note(Some(alternate), held);
            let held = held || !self.lone(Some(alternate));
            if let Some(alternate) = self.reader.look(alternate).as_dict() {
                whole &= self.note_config(alternate, held);
            }
        }
        whole
    }

    /// Notes the objects one configuration's entries, the arrays nested in its `/Order`, its radio
    /// button groups and its usage applications' groups and categories name. Whether all of it was
    /// read. `held` is whether another holder holds the configuration, which then holds all it names.
    fn note_config(&mut self, config: &Dict, held: bool) -> bool {
        for key in [&b"Order"[..], b"ON", b"OFF", b"Locked", b"AS", b"RBGroups"] {
            self.note(config.get(key), held);
        }
        // An indirect array nested anywhere in `/Order` is a list too: `/ON` or `/OFF` may name it.
        let mut nested = Vec::new();
        let whole = config.get(b"Order").is_none_or(|order| self.order_arrays(order, &mut nested));
        let order_held = held || !self.lone(config.get(b"Order")) || nested.iter().any(|n| !self.facts(*n).lone);
        for nested in nested {
            self.note(Some(&Object::Ref(nested)), order_held);
        }
        for key in [&b"RBGroups"[..], b"AS"] {
            let entries = self.reader.entry(config, key);
            let list_held = held || !self.lone(config.get(key));
            for entry in entries.as_array().into_iter().flatten() {
                if !self.read_one() {
                    return false;
                }
                self.note(Some(entry), list_held);
                if key == b"AS"
                    && let Some(application) = self.reader.look(entry).as_dict()
                {
                    let held = list_held || !self.lone(Some(entry));
                    self.note(application.get(b"OCGs"), held);
                    self.note(application.get(b"Category"), held);
                }
            }
        }
        whole
    }

    /// Adds to `found` the references to arrays that `order` (the `/Order` entry) holds at any
    /// depth. Whether all of it was read. Objects are read one after another and not one inside
    /// the other, so one list is in memory at a time.
    fn order_arrays(&mut self, order: &Object, found: &mut Vec<ObjRef>) -> bool {
        let mut named = Vec::new();
        let list = self.reader.look(order);
        if !self.order_list(&list, 0, &mut named) {
            return false;
        }
        drop(list);
        while let Some((head, depth)) = named.pop() {
            let entry = Object::Ref(head);
            let list = self.reader.look(&entry);
            if list.as_array().is_none() {
                continue;
            }
            found.push(head);
            if depth > MAX_ORDER_DEPTH || !self.order_list(&list, depth, &mut named) {
                return false;
            }
        }
        true
    }

    /// Reads `list`, nested `depth` deep in `/Order`, and the direct arrays in it. What they name
    /// is added to `named` with its depth. False when not all of it was read.
    fn order_list(&mut self, list: &Object, depth: usize, named: &mut Vec<(ObjRef, usize)>) -> bool {
        let mut direct = vec![(list, depth)];
        while let Some((list, depth)) = direct.pop() {
            for item in list.as_array().into_iter().flatten() {
                if !self.read_one() {
                    return false;
                }
                match item {
                    Object::Ref(head) => named.push((*head, depth.saturating_add(1))),
                    Object::Array(_) if depth >= MAX_ORDER_DEPTH => return false,
                    Object::Array(_) => direct.push((item, depth.saturating_add(1))),
                    _ => {}
                }
            }
        }
        true
    }
}

/// Most entries read from `/Order`, `/RBGroups` and `/AS`, and how deep `/Order` nests.
const MAX_ORDER_ENTRIES: usize = 65_536;
const MAX_ORDER_DEPTH: usize = 32;
/// Most alternate configurations looked at.
const MAX_CONFIGS: usize = 1024;

/// Where an indirect entry's value lives: `head` is the reference the entry holds, `at` the
/// object at the end of its chain, `before` what that object held.
struct Target {
    head: ObjRef,
    at: ObjRef,
    before: Arc<Object>,
    shared: bool,
    copied: Rc<Cell<Vec<ObjRef>>>,
}

impl Target {
    /// Whether `value` goes into the parent directly instead of into the object: it is not the
    /// kind of thing the object holds (the object is left alone), or the object is shared and
    /// the value differs from it.
    fn detaches(&self, value: &Object) -> bool {
        std::mem::discriminant(&*self.before) != std::mem::discriminant(value) || (self.shared && *self.before != *value)
    }
}

/// A value taken out of a dictionary entry for editing.
pub(crate) struct Slot {
    target: Option<Target>,
    pub(crate) value: Object,
}

impl Slot {
    /// Takes the value at `key` out of `parent`, a dictionary opened for editing. A direct value
    /// is moved, leaving a null in its place for [`Self::close`]'s result or [`Self::put_back`]:
    /// it was charged and copied with the parent. A reference stays, and its object is copied.
    pub(crate) fn take(doc: &Document, parent: &mut Dict, key: &[u8], shared: &Shared) -> Result<Self, LayerError> {
        let entry = match parent.get_mut(key) {
            Some(Object::Ref(head)) => Object::Ref(*head),
            Some(direct) => std::mem::replace(direct, Object::Null),
            None => Object::Null,
        };
        Self::of(doc, entry, shared)
    }

    /// Opens `entry`, a value of something opened for editing already. A dangling reference counts
    /// as absent, so the edit puts a direct value in its place.
    pub(crate) fn of(doc: &Document, entry: Object, shared: &Shared) -> Result<Self, LayerError> {
        let direct = |value| Self { target: None, value };
        Ok(match entry {
            Object::Ref(head) => match chase(&mut shared.work.reader(doc), head)? {
                Some((at, before)) => {
                    shared.work.charge(&before)?;
                    let target = Target {
                        head,
                        at,
                        shared: shared.holds(at) || shared.held_elsewhere(at),
                        before: before.clone(),
                        copied: shared.copied.clone(),
                    };
                    Self { value: Object::clone(&before), target: Some(target) }
                }
                None => {
                    shared.work.finish(Ok(()))?;
                    direct(Object::Null)
                }
            },
            value => direct(value),
        })
    }

    /// Leaves `parent`, which this was taken out of at `key`, as it was.
    pub(crate) fn put_back(self, parent: &mut Dict, key: &[u8]) {
        if let Some(entry) = parent.get_mut(key)
            && !matches!(entry, Object::Ref(_))
        {
            *entry = self.value;
        }
    }

    /// The value as a dictionary to edit; a null or other non-dictionary value is replaced by an
    /// empty one. A stream is refused: writing it back as a dictionary would drop its data.
    pub(crate) fn into_dict(self) -> Result<DictSlot, LayerError> {
        let dict = match self.value {
            Object::Dict(d) => d,
            Object::Stream(_) => return Err(LayerError::Damaged("a stream is where a dictionary would be edited".into())),
            _ => Dict::new(),
        };
        Ok(DictSlot { target: self.target, dict })
    }

    /// What the parent entry should hold afterwards: the reference it held (its object written
    /// back if the value changed), or the edited direct value.
    pub(crate) fn close(self, doc: &mut Document) -> Result<Object, LayerError> {
        let Some(target) = self.target else { return Ok(self.value) };
        if target.detaches(&self.value) {
            let mut copied = target.copied.take();
            copied.extend(refs_in(&self.value));
            target.copied.set(copied);
            return Ok(self.value);
        }
        if *target.before != self.value {
            doc.set_existing(target.at, self.value).map_err(|e| LayerError::Damaged(e.to_string()))?;
        }
        Ok(Object::Ref(target.head))
    }

    /// Whether the value differs from the object it was copied from. True for a direct value, of
    /// which no copy is kept.
    pub(crate) fn changed(&self) -> bool {
        self.target.as_ref().is_none_or(|t| *t.before != self.value)
    }

    /// Whether the entry is a reference to an object of the kind it holds.
    pub(crate) fn is_indirect(&self) -> bool {
        self.target.as_ref().is_some_and(|t| !t.detaches(&self.value))
    }
}

/// A [`Slot`] known to hold a dictionary.
pub(crate) struct DictSlot {
    target: Option<Target>,
    pub(crate) dict: Dict,
}

impl DictSlot {
    pub(crate) fn take(doc: &Document, parent: &mut Dict, key: &[u8], shared: &Shared) -> Result<Self, LayerError> {
        Slot::take(doc, parent, key, shared)?.into_dict()
    }

    pub(crate) fn indirect(doc: &Document, r: ObjRef, work: &Rc<Work>) -> Result<Self, LayerError> {
        Slot::of(doc, Object::Ref(r), &Shared::nothing(work))?.into_dict()
    }

    pub(crate) fn close(self, doc: &mut Document) -> Result<Object, LayerError> {
        Slot { target: self.target, value: Object::Dict(self.dict) }.close(doc)
    }

    /// Whether this is a dictionary that ends up direct and empty, which its parent can drop.
    pub(crate) fn empty_direct(&self) -> bool {
        self.dict.is_empty() && self.target.as_ref().is_none_or(|t| t.detaches(&Object::Dict(Dict::new())))
    }
}
