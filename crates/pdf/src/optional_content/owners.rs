// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer).
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.
//! Who else holds an object: the references to each object counted over the whole document, so an
//! array edited in place is known to be no other entry's too (a page's optional content
//! membership dictionary may name the same array).

use std::collections::HashMap;

use crate::cos::{Document, ObjRef, Object, measured};

use super::work::{BYTES_PER_VALUE, MAX_HOPS, Reader, text_len};

/// Most objects read to count references; a larger document counts as having no proven owner.
const MAX_OBJECTS: usize = 200_000;
/// Most values looked at over all objects.
const MAX_NODES: usize = 8_000_000;
/// Most reading done for them ([`measured`]), and as much more for each byte of the file: an
/// object of little value may take long to read.
const MAX_READ: usize = 1 << 30;
const MAX_READ_PER_BYTE: usize = 32;

pub(crate) struct RefCounts {
    /// Counted over the document once, an entry for each object it has.
    counts: HashMap<u32, u32>,
    /// Holders added since by edits that copied a shared array's references into a parent.
    extra: HashMap<u32, u32>,
    /// Whether every object was read; when not, nothing is proven to have one owner.
    complete: bool,
    max_nodes: usize,
}

impl RefCounts {
    pub(crate) fn of(doc: &Document) -> Self {
        let max_read = doc.bytes().len().saturating_mul(MAX_READ_PER_BYTE).saturating_add(MAX_READ);
        Self::with_limits(doc, MAX_OBJECTS, MAX_NODES, max_read)
    }

    /// No count at all, so nothing is proven to have one owner: for an edit that asks for none.
    pub(crate) fn uncounted() -> Self {
        Self { counts: HashMap::new(), extra: HashMap::new(), complete: false, max_nodes: 0 }
    }

    /// The counts, held to at most `max_objects` objects, which bounds the map, and `max_nodes`
    /// values and `max_read` bytes of reading, which bound the time. One object is in memory at a time.
    pub(super) fn with_limits(doc: &Document, max_objects: usize, max_nodes: usize, max_read: usize) -> Self {
        #[cfg(test)]
        SCANS.with(|n| n.set(n.get() + 1));
        let numbers = doc.object_numbers();
        let mut me = Self { counts: HashMap::new(), extra: HashMap::new(), complete: numbers.len() <= max_objects, max_nodes };
        if !me.complete {
            return me;
        }
        let mut counts: HashMap<u32, u32> = numbers.into_iter().map(|num| (num, 0)).collect();
        let mut nodes = 0usize;
        me.tally_all(doc.trailer().iter().map(|(_, value)| value).collect(), &mut counts, &mut nodes);
        let mut left = max_read;
        let mut objects = doc.scan_objects_checked();
        while let (Some((_, object)), read) = measured(|| objects.next()) {
            match left.checked_sub(read) {
                Some(rest) => left = rest,
                None => me.complete = false,
            }
            match object {
                Ok(object) => me.tally(&object, &mut counts, &mut nodes),
                Err(_) => me.complete = false,
            }
            if !me.complete {
                break;
            }
        }
        me.counts = counts;
        me
    }

    fn tally(&mut self, root: &Object, counts: &mut HashMap<u32, u32>, nodes: &mut usize) {
        self.tally_all(vec![root], counts, nodes);
    }

    /// Counts the references in every one of `stack`'s values and what they hold.
    fn tally_all(&mut self, mut stack: Vec<&Object>, counts: &mut HashMap<u32, u32>, nodes: &mut usize) {
        while let Some(object) = stack.pop() {
            *nodes = nodes.saturating_add(1 + text_len(object) / BYTES_PER_VALUE);
            let nested = object.as_array().map_or(0, Vec::len);
            if nodes.saturating_add(nested) > self.max_nodes {
                self.complete = false;
                return;
            }
            match object {
                Object::Ref(r) => {
                    if let Some(n) = counts.get_mut(&r.num) {
                        *n = n.saturating_add(1);
                    }
                }
                Object::Array(items) => stack.extend(items.iter()),
                Object::Dict(d) => stack.extend(d.iter().map(|(_, v)| v)),
                Object::Stream(s) => stack.extend(s.dict.iter().map(|(_, v)| v)),
                _ => {}
            }
        }
    }

    /// Notes one more holder for each of `refs`: an edit copied them into a parent entry while
    /// the array they came from still holds them.
    pub(crate) fn absorb(&mut self, refs: impl IntoIterator<Item = ObjRef>) {
        for r in refs {
            let n = self.extra.entry(r.num).or_insert(0);
            *n = n.saturating_add(1);
        }
    }

    /// How many holders the object at `at` has; one that was not there to be counted has no proof.
    fn held(&self, at: &ObjRef) -> u32 {
        let base = self.counts.get(&at.num).copied().unwrap_or(u32::MAX);
        base.saturating_add(self.extra.get(&at.num).copied().unwrap_or(0))
    }

    /// Whether every read was made, so a count of one is a proof.
    pub(crate) fn complete(&self) -> bool {
        self.complete
    }

    /// Whether the entry holding `head` is the only holder of the objects on the chain from it to
    /// its value, as far as [`Reader::look`] follows it. False when that can't be shown.
    pub(crate) fn lone(&self, reader: &mut Reader, head: ObjRef) -> bool {
        if !self.complete {
            return false;
        }
        let mut at = head;
        for _ in 0..=MAX_HOPS {
            if self.held(&at) > 1 {
                return false;
            }
            match &*reader.get(at) {
                Object::Ref(next) => at = *next,
                _ => return true,
            }
        }
        false
    }
}

/// Every reference held by `root` or by the values nested directly in it.
pub(crate) fn refs_in(root: &Object) -> Vec<ObjRef> {
    let mut found = Vec::new();
    let mut stack = vec![root];
    while let Some(object) = stack.pop() {
        match object {
            Object::Ref(r) => found.push(*r),
            Object::Array(items) => stack.extend(items.iter()),
            Object::Dict(d) => stack.extend(d.iter().map(|(_, v)| v)),
            Object::Stream(s) => stack.extend(s.dict.iter().map(|(_, v)| v)),
            _ => {}
        }
    }
    found
}

#[cfg(test)]
thread_local! {
    /// Documents scanned on this thread, for tests of how often a run scans.
    pub(crate) static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cos::Dict;

    fn doc_with_shared_array() -> (Document, ObjRef, ObjRef) {
        let mut doc = Document::new_empty();
        let array = doc.add(Object::Array(vec![]));
        let once = doc.add(Object::Array(vec![]));
        let mut d = Dict::new();
        d.set("A", Object::Ref(array));
        d.set("B", Object::Ref(array));
        d.set("C", Object::Ref(once));
        doc.add(Object::Dict(d));
        (doc, array, once)
    }

    #[test]
    fn an_array_named_twice_is_not_lone_and_one_named_once_is() {
        let (doc, array, once) = doc_with_shared_array();
        let counts = RefCounts::of(&doc);
        assert!(counts.complete());
        assert!(!counts.lone(&mut Reader::unlimited(&doc), array));
        assert!(counts.lone(&mut Reader::unlimited(&doc), once));
    }

    #[test]
    fn past_the_object_limit_nothing_is_proven_lone() {
        let (doc, _, once) = doc_with_shared_array();
        let counts = RefCounts::with_limits(&doc, 1, MAX_NODES, MAX_READ);
        assert!(!counts.complete());
        assert!(!counts.lone(&mut Reader::unlimited(&doc), once));
    }

    #[test]
    fn past_the_value_limit_nothing_is_proven_lone() {
        let (doc, _, once) = doc_with_shared_array();
        let counts = RefCounts::with_limits(&doc, MAX_OBJECTS, 2, MAX_READ);
        assert!(!counts.complete());
        assert!(!counts.lone(&mut Reader::unlimited(&doc), once));
    }

    #[test]
    fn references_to_objects_the_file_lacks_take_no_room_in_the_counts() {
        let (mut doc, _, once) = doc_with_shared_array();
        let absent = (1000..3000).map(|n| Object::Ref(ObjRef::new(n, 0))).collect();
        doc.add(Object::Array(absent));
        let counts = RefCounts::of(&doc);
        assert_eq!(counts.counts.len(), doc.object_numbers().len());
        assert!(counts.lone(&mut Reader::unlimited(&doc), once));
        assert!(!counts.lone(&mut Reader::unlimited(&doc), ObjRef::new(1000, 0)));
    }

    #[test]
    fn references_that_differ_only_in_generation_count_as_one_object() {
        let mut doc = Document::new_empty();
        let array = doc.add(Object::Array(vec![]));
        let mut d = Dict::new();
        d.set("A", Object::Ref(array));
        d.set("B", Object::Ref(ObjRef::new(array.num, array.generation.wrapping_add(1))));
        doc.add(Object::Dict(d));
        assert!(!RefCounts::of(&doc).lone(&mut Reader::unlimited(&doc), array));
    }

    #[test]
    fn a_batch_of_layers_reads_the_references_once() {
        let mut doc = Document::new_empty();
        let layers: Vec<ObjRef> = (0..5)
            .map(|i| {
                let mut g = Dict::new();
                g.set("Type", Object::name("OCG"));
                g.set("Name", Object::String(crate::cos::PdfString::text(&format!("L{i}"))));
                doc.add(Object::Dict(g))
            })
            .collect();
        let mut ocp = Dict::new();
        ocp.set("OCGs", Object::Array(layers.iter().map(|r| Object::Ref(*r)).collect()));
        ocp.set("D", Object::Dict(Dict::new()));
        let mut catalog = Dict::new();
        catalog.set("Type", Object::name("Catalog"));
        catalog.set("OCProperties", Object::Dict(ocp));
        let root = doc.add(Object::Dict(catalog));
        doc.trailer_mut().set("Root", Object::Ref(root));
        let edit = crate::optional_content::LayerEdit {
            visible: Some(false),
            print: Some(crate::optional_content::OutputState::Never),
            ..crate::optional_content::LayerEdit::default()
        };
        SCANS.with(|n| n.set(0));
        crate::optional_content::set_properties_all(&mut doc, &layers, &edit).unwrap();
        assert_eq!(SCANS.with(std::cell::Cell::get), 1, "one scan for five layers");
        assert!(layers.iter().all(|l| !crate::optional_content::properties(&doc, *l).unwrap().visible));

        // A name is in the layer's own object: with nothing else to write, no reference is counted.
        for (locked, scans) in [(None, 0), (Some(true), 1)] {
            let name = format!("Renamed {scans}");
            let rename = crate::optional_content::LayerEdit { name: Some(name.clone()), locked, ..crate::optional_content::LayerEdit::default() };
            SCANS.with(|n| n.set(0));
            crate::optional_content::set_properties_all(&mut doc, &layers, &rename).unwrap();
            assert_eq!(SCANS.with(std::cell::Cell::get), scans, "{rename:?}");
            let names: Vec<String> = layers.iter().map(|l| crate::optional_content::properties(&doc, *l).unwrap().name).collect();
            assert_eq!(names, vec![name; 5]);
        }
    }
}
