//! The Bento container (Apple, *Bento Specification* revision 1.0d5), the storage layer of OMF
//! Interchange 2.0 files.
//!
//! A Bento container is a heap of value bytes, a table of contents (TOC) describing every value of
//! every object, and a fixed-size label at the very end of the file that locates the TOC:
//!
//! ```text
//! label (24 bytes): magic A4 'C' 'M' A5 'H' 'd' 'r' D7, u16 flags, u16 buffer size (KiB),
//!                   u16 major version, u16 minor version (0), u32 TOC offset, u32 TOC size
//! ```
//!
//! Every value belongs to an (object id, property id, type id) triple. Properties and types are
//! themselves objects carrying a global name (`"OMFI:CPNT:Length"`, `"omfi:Length32"`). The TOC
//! is a stream of one-byte operations, each followed by its operands:
//!
//! | op | operands | meaning |
//! |---|---|---|
//! | 1 NewObject | u32 object, u32 property, u32 type | starts a value of another object |
//! | 2 NewProperty | u32 property, u32 type | starts a value of another property of this object |
//! | 3 NewType | u32 type | starts another value of this property |
//! | 4 ExplicitGen | u32 | generation of the value |
//! | 5 Offset4Len4 | u32 offset, u32 length | a value segment in the file |
//! | 6 ContdOffset4Len4 | u32 offset, u32 length | a continuation segment |
//! | 7 Offset8Len4 / 8 Contd… | u64 offset, u32 length | segments beyond 4 GiB |
//! | 9 Immediate0 | — | a value of no bytes |
//! | 10–13 Immediate1–4 | 4 bytes | a value of 1–4 bytes stored in the TOC |
//! | 14 ContdImmediate4 | 4 bytes | continuation |
//! | 15 ReferenceListID | u32 id | the object holding this value's reference list |
//! | 24 EndOfBufr | — | skip to the end of the current TOC buffer |
//! | 0xFF Padding | — | ignored |
//!
//! Object references (OMF's `omfi:ObjRef`) are 4-byte keys that hold only within their value. The
//! list that resolves them is in the object named by the value's ReferenceListID, as standard
//! property 31: pairs of the key and a u32 object id.
//!
//! [`Container`] reads two layouts and tells them apart by the major version:
//!
//! - **2**: the layout above. The label and the TOC are big-endian or little-endian, and the bytes
//!   of the version tell which.
//! - **1**, big-endian: what earlier versions of this crate wrote. It differs from the specification:
//!   NewObject and NewProperty have only their first operand and a NewType always follows them,
//!   Immediate0 has 4 bytes, and an object has one reference list for all its values, as its own
//!   property 22. The key is the id of the referenced object.
//!
//! [`Writer`] writes version 2, big-endian. Its TOC buffers have 1 KiB, and each starts with a
//! NewObject and an ExplicitGen. The key of a reference is the id of the referenced object.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

/// The eight-byte magic number that opens a Bento container.
pub const MAGIC: [u8; 8] = [0xA4, b'C', b'M', 0xA5, b'H', b'd', b'r', 0xD7];
/// The size in bytes of one label in the container table.
pub const LABEL_SIZE: usize = 24;

// standard object ids
/// The object that describes the container. Other OMF programs also give it the values of the OMF header.
pub(crate) const TOC_OBJECT: u32 = 1;
const TOC_SEED: u32 = 2;
const TOC_MIN_SEED: u32 = 3;
/// The place and the length of the TOC.
const TOC_SELF: u32 = 4;
/// The whole container.
const TOC_CONTAINER: u32 = 5;
/// The amount of deleted space.
const TOC_DELETED: u32 = 6;
const TOC_TYPE: u32 = 19;
const TYPE_7BIT_ASCII: u32 = 21;
/// The property of an object's own reference list in the version 1 layout.
pub(crate) const OBJ_REFERENCES: u32 = 22;
const GLOBAL_TYPE_NAME: u32 = 23;
const GLOBAL_PROP_NAME: u32 = 24;
/// The property of the reference list in an object that a ReferenceListID names.
const VALUE_REFERENCES: u32 = 31;
const REFERENCE_DATA: u32 = 32;
/// The first id that is not reserved for standard objects.
pub(crate) const MIN_USER_ID: u32 = 0x10000;

const OP_NEW_OBJECT: u8 = 1;
const OP_NEW_PROPERTY: u8 = 2;
const OP_NEW_TYPE: u8 = 3;
const OP_EXPLICIT_GEN: u8 = 4;
const OP_OFFSET4_LEN4: u8 = 5;
const OP_CONTD_OFFSET4_LEN4: u8 = 6;
const OP_OFFSET8_LEN4: u8 = 7;
const OP_CONTD_OFFSET8_LEN4: u8 = 8;
const OP_IMMEDIATE0: u8 = 9;
const OP_IMMEDIATE4: u8 = 13;
const OP_CONTD_IMMEDIATE4: u8 = 14;
const OP_REFERENCE_LIST_ID: u8 = 15;
const OP_END_OF_BUFFER: u8 = 24;
const OP_PADDING: u8 = 0xFF;

/// The length of the TOC buffers [`Writer`] writes, in KiB: the smallest one.
const TOC_BUFFER_KIB: u16 = 1;
/// The generation of a container that was written once.
const GENERATION: u32 = 1;

/// A part of a value: bytes in the TOC, or an offset and a length in the file.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Seg {
    Imm(Vec<u8>),
    At(u64, u32),
}

/// Bento values are metadata, not essence payloads. Limit reassembled segments so repeated
/// references cannot amplify a small OMF into an enormous allocation.
pub(crate) const MAX_VALUE_BYTES: usize = 16 << 20;

/// Maximum number of bytes that one container can copy into owned metadata buffers.
const MAX_TOTAL_VALUE_BYTES: usize = 256 << 20;

/// The byte limit for an owned value buffer.
pub(crate) enum CopyBudget {
    Metadata,
    /// Global names and embedded audio have separate byte limits.
    Separate,
}

/// Bytes of reference lists one container may read beyond the length of its file. Lists that do not
/// share bytes always fit in the length; without a cap, many objects naming one large shared range
/// would each keep their own list.
const EXTRA_REFERENCE_BYTES: usize = 16 << 20;

/// Most bytes of global names (property and type names) kept for one container. Real files name a
/// few hundred short strings; without a cap, many objects naming one large shared range would each
/// retain their own copy.
const MAX_NAME_BYTES: usize = 4 << 20;

/// Builds a Bento container.
pub struct Writer {
    data: Vec<u8>,
    names: HashMap<(u32, String), u32>,
    next: u32,
    entries: Vec<Entry>,
}

/// A value that a [`Writer`] has.
#[derive(Clone)]
struct Entry {
    object: u32,
    property: u32,
    ty: u32,
    /// The object with the reference list of the value.
    list: Option<u32>,
    segments: Vec<Seg>,
}

impl Entry {
    fn new(object: u32, property: u32, ty: u32, segments: Vec<Seg>) -> Self {
        Self { object, property, ty, list: None, segments }
    }

    fn ids(&self) -> (u32, u32, u32) {
        (self.object, self.property, self.ty)
    }
}

/// The TOC of a version 2 container while it is written.
#[derive(Default)]
struct TocWriter {
    bytes: Vec<u8>,
    /// Object and property of the last value.
    last: Option<(u32, u32)>,
}

impl TocWriter {
    /// Adds a value. Its ids, its reference list and its first segment stay in one TOC buffer.
    fn value(&mut self, (obj, prop, ty): (u32, u32, u32), list: Option<u32>, segs: &[Seg]) {
        let new_object = op(OP_NEW_OBJECT, &[obj, prop, ty]);
        let start = match self.last {
            Some(last) if last == (obj, prop) => op(OP_NEW_TYPE, &[ty]),
            Some((last, _)) if last == obj => op(OP_NEW_PROPERTY, &[prop, ty]),
            _ => new_object.clone(),
        };
        self.last = Some((obj, prop));
        let list = list.map(|id| op(OP_REFERENCE_LIST_ID, &[id])).unwrap_or_default();
        let empty = Seg::Imm(Vec::new());
        let (first, rest) = segs.split_first().unwrap_or((&empty, &[]));
        let tail = [list, segment_op(first, false)].concat();
        self.add(&start, &new_object, &tail);
        for seg in rest {
            self.add(&[], &new_object, &segment_op(seg, true));
        }
    }

    /// Adds `start` and `tail`. When they do not fit in the TOC buffer or are its first bytes, the
    /// buffer starts with the full ids in `new_object` and the generation, and not with `start`.
    fn add(&mut self, start: &[u8], new_object: &[u8], tail: &[u8]) {
        let buffer = usize::from(TOC_BUFFER_KIB) * 1024;
        let used = self.bytes.len() % buffer;
        if used > 0 {
            if used + start.len() + tail.len() <= buffer {
                self.bytes.extend_from_slice(start);
                self.bytes.extend_from_slice(tail);
                return;
            }
            // a buffer that is in use but not full has room for the end mark
            self.bytes.push(OP_END_OF_BUFFER);
            self.bytes.resize(self.bytes.len().next_multiple_of(buffer), OP_PADDING);
        }
        self.bytes.extend_from_slice(new_object);
        self.bytes.extend(op(OP_EXPLICIT_GEN, &[GENERATION]));
        self.bytes.extend_from_slice(tail);
    }
}

/// One big-endian TOC operation with its operands.
fn op(code: u8, operands: &[u32]) -> Vec<u8> {
    let mut out = vec![code];
    out.extend(operands.iter().flat_map(|n| n.to_be_bytes()));
    out
}

/// The TOC operation of a value segment, the first one of its value or a later one.
fn segment_op(seg: &Seg, continued: bool) -> Vec<u8> {
    match seg {
        Seg::Imm(b) if b.is_empty() && !continued => vec![OP_IMMEDIATE0],
        Seg::Imm(b) => {
            let mut data = [0u8; 4];
            data[..b.len()].copy_from_slice(b);
            op(if continued { OP_CONTD_IMMEDIATE4 } else { OP_IMMEDIATE0 + b.len() as u8 }, &[u32::from_be_bytes(data)])
        }
        Seg::At(at, len) => match u32::try_from(*at) {
            Ok(at) => op(if continued { OP_CONTD_OFFSET4_LEN4 } else { OP_OFFSET4_LEN4 }, &[at, *len]),
            Err(_) => op(if continued { OP_CONTD_OFFSET8_LEN4 } else { OP_OFFSET8_LEN4 }, &[(at >> 32) as u32, *at as u32, *len]),
        },
    }
}

/// `n` as a 32-bit field of a container. One that is too large becomes the largest value.
fn field32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

impl Default for Writer {
    fn default() -> Self {
        Self::new()
    }
}

impl Writer {
    /// An empty writer that assigns user object ids from the first free id.
    pub fn new() -> Writer {
        Writer { data: Vec::new(), names: HashMap::new(), next: MIN_USER_ID, entries: Vec::new() }
    }

    fn named(&mut self, kind: u32, name: &str) -> u32 {
        if let Some(&id) = self.names.get(&(kind, name.to_string())) {
            return id;
        }
        let id = self.new_object();
        let mut v = name.as_bytes().to_vec();
        v.push(0);
        let seg = self.store(&v);
        self.entries.push(Entry::new(id, kind, TYPE_7BIT_ASCII, vec![seg]));
        self.names.insert((kind, name.to_string()), id);
        id
    }

    /// The id of the global property named `name`, assigned on first use.
    pub fn property(&mut self, name: &str) -> u32 {
        self.named(GLOBAL_PROP_NAME, name)
    }

    /// The id of the global type named `name`, assigned on first use.
    pub fn type_id(&mut self, name: &str) -> u32 {
        self.named(GLOBAL_TYPE_NAME, name)
    }

    /// Allocates the next free user object id.
    pub fn new_object(&mut self) -> u32 {
        let id = self.next;
        self.next += 1;
        id
    }

    fn store(&mut self, v: &[u8]) -> Seg {
        if v.len() <= 4 {
            return Seg::Imm(v.to_vec());
        }
        let at = self.data.len() as u64;
        self.data.extend_from_slice(v);
        Seg::At(at, v.len() as u32)
    }

    /// Set a value of `obj` (values of more than 4 GiB are not supported by OMF). When a property gets
    /// several values of one type, the file has the first one.
    pub fn set(&mut self, obj: u32, property: &str, ty: &str, value: &[u8]) {
        let p = self.property(property);
        let t = self.type_id(ty);
        let seg = self.store(value);
        self.entries.push(Entry::new(obj, p, t, vec![seg]));
    }

    /// Sets a value of `obj` that refers to the objects `targets`, and writes its reference list. Each
    /// reference in `value` is the big-endian id of its target.
    pub fn set_with_references(&mut self, obj: u32, property: &str, ty: &str, value: &[u8], targets: &[u32]) {
        self.set(obj, property, ty, value);
        if targets.is_empty() {
            return;
        }
        let mut ids = targets.to_vec();
        ids.sort_unstable();
        ids.dedup();
        // the key of a reference is the id of its target
        let pairs: Vec<u8> = ids.iter().flat_map(|id| [id.to_be_bytes(); 2]).flatten().collect();
        let list = self.new_object();
        let seg = self.store(&pairs);
        let entry = self.entries.len() - 1;
        self.entries[entry].list = Some(list);
        self.entries.push(Entry::new(list, VALUE_REFERENCES, REFERENCE_DATA, vec![seg]));
    }

    /// Writes one reference list for all values of `obj` whose references have no list of their own, as
    /// the version 1 layout has it. [`Container::resolve`] and [`Container::resolver`] read it.
    #[deprecated(note = "use `set_with_references`")]
    pub fn set_references(&mut self, obj: u32, targets: &[u32]) {
        let pairs: Vec<u8> = targets.iter().flat_map(|id| [id.to_be_bytes(); 2]).flatten().collect();
        let seg = self.store(&pairs);
        self.entries.push(Entry::new(obj, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![seg]));
    }

    /// Gives `obj` every value of `from`. Values of more than 4 bytes and reference lists are stored once
    /// in the file for both; shorter ones are in the TOC entry of each.
    #[cfg(test)]
    pub(crate) fn share_values(&mut self, obj: u32, from: u32) {
        let shared: Vec<_> = self.entries.iter().filter(|e| e.object == from).map(|e| Entry { object: obj, ..e.clone() }).collect();
        self.entries.extend(shared);
    }

    /// Changes the value of `property` of `obj`, which has at most 4 bytes.
    #[cfg(test)]
    pub(crate) fn replace(&mut self, obj: u32, property: &str, value: &[u8]) {
        let p = self.property(property);
        self.entries.iter_mut().find(|e| e.object == obj && e.property == p).unwrap().segments = vec![Seg::Imm(value.to_vec())];
    }

    /// Gives `obj` the value of `property` that `from` has, without its first `skip` bytes. The bytes
    /// are stored once in the file for both.
    #[cfg(test)]
    pub(crate) fn share_rest(&mut self, obj: u32, property: &str, from: u32, skip: u32) {
        let p = self.property(property);
        let entry = self.entries.iter().find(|e| e.object == from && e.property == p).unwrap();
        let [Seg::At(at, len)] = entry.segments[..] else { panic!("{property} is not one range of the file") };
        self.entries.push(Entry::new(obj, p, entry.ty, vec![Seg::At(at + u64::from(skip), len - skip)]));
    }

    /// Finishes the container and returns its bytes.
    ///
    /// # Panics
    ///
    /// When the container would have more than `u32::MAX` bytes. [`Writer::try_finish`] does not panic.
    pub fn finish(self) -> Vec<u8> {
        let file = self.try_finish();
        assert!(file.is_some(), "a Bento container cannot be larger than 4 GiB");
        file.unwrap_or_default()
    }

    /// Finishes the container and returns its bytes, or `None` when it would have more than `u32::MAX`: its fields
    /// have 32 bits.
    pub fn try_finish(self) -> Option<Vec<u8>> {
        self.finish_within(u32::MAX as usize)
    }

    /// The bytes of the container, or `None` when it would have more than `max`.
    pub(super) fn finish_within(mut self, max: usize) -> Option<Vec<u8>> {
        let number = |n: u32| Seg::Imm(n.to_be_bytes().to_vec());
        let toc_at = self.data.len();
        for (property, value) in [
            (TOC_SEED, number(self.next)),
            (TOC_MIN_SEED, number(MIN_USER_ID)),
            (TOC_SELF, Seg::At(toc_at as u64, 0)),
            (TOC_CONTAINER, Seg::At(0, 0)),
            (TOC_DELETED, number(0)),
        ] {
            self.entries.push(Entry::new(TOC_OBJECT, property, TOC_TYPE, vec![value]));
        }
        self.entries.sort_by_key(Entry::ids);
        // a property has one value of a type: the first one, as a reader takes it
        self.entries.dedup_by_key(|e| e.ids());
        // the TOC describes itself: its length does not depend on the lengths in it
        let toc_len = self.toc().len();
        let file_len = toc_at + toc_len + LABEL_SIZE;
        if file_len > max {
            return None;
        }
        for entry in &mut self.entries {
            if let (TOC_OBJECT, TOC_SELF | TOC_CONTAINER, [Seg::At(_, len)]) = (entry.object, entry.property, entry.segments.as_mut_slice()) {
                *len = field32(if entry.property == TOC_SELF { toc_len } else { file_len });
            }
        }
        let toc = self.toc();
        let mut out = self.data;
        out.extend_from_slice(&toc);
        out.extend_from_slice(&MAGIC);
        // flags, buffer length, major and minor version
        out.extend([0, TOC_BUFFER_KIB, 2, 0].into_iter().flat_map(u16::to_be_bytes));
        out.extend([toc_at, toc_len].into_iter().flat_map(|n| field32(n).to_be_bytes()));
        Some(out)
    }

    /// The TOC of `entries`, which are sorted.
    fn toc(&self) -> Vec<u8> {
        let mut toc = TocWriter::default();
        for entry in &self.entries {
            toc.value(entry.ids(), entry.list, &entry.segments);
        }
        toc.bytes
    }

    /// The container in the version 1 layout, as earlier versions of this crate wrote it.
    #[cfg(test)]
    pub(crate) fn finish_version_1(mut self) -> Vec<u8> {
        self.entries.sort_by_key(Entry::ids);
        self.entries.dedup_by_key(|e| e.ids());
        // one list for all values of an object
        let mut lists: BTreeMap<u32, Vec<Seg>> = BTreeMap::new();
        for entry in &self.entries {
            if let Some(list) = entry.list {
                let data = self.entries.iter().find(|e| e.object == list).unwrap();
                lists.entry(entry.object).or_default().extend(data.segments.iter().cloned());
            }
        }
        self.entries.retain(|e| e.property != VALUE_REFERENCES);
        self.entries.extend(lists.into_iter().map(|(obj, segs)| Entry::new(obj, OBJ_REFERENCES, TYPE_7BIT_ASCII, segs)));
        let seed = self.next;
        self.entries.push(Entry::new(TOC_OBJECT, TOC_SEED, TOC_TYPE, vec![Seg::Imm(seed.to_be_bytes().to_vec())]));
        self.entries.push(Entry::new(TOC_OBJECT, TOC_MIN_SEED, TOC_TYPE, vec![Seg::Imm(MIN_USER_ID.to_be_bytes().to_vec())]));
        self.entries.sort_by_key(Entry::ids);
        let mut toc = Vec::new();
        let (mut cur_obj, mut cur_prop) = (u32::MAX, u32::MAX);
        for Entry { object: obj, property: prop, ty, segments, .. } in &self.entries {
            if *obj != cur_obj {
                toc.push(OP_NEW_OBJECT);
                toc.extend_from_slice(&obj.to_be_bytes());
                cur_obj = *obj;
                cur_prop = u32::MAX;
            }
            if *prop != cur_prop {
                toc.push(OP_NEW_PROPERTY);
                toc.extend_from_slice(&prop.to_be_bytes());
                cur_prop = *prop;
            }
            toc.push(OP_NEW_TYPE);
            toc.extend_from_slice(&ty.to_be_bytes());
            for (i, s) in segments.iter().enumerate() {
                match s {
                    Seg::Imm(b) => {
                        toc.push(if i > 0 { OP_CONTD_IMMEDIATE4 } else { OP_IMMEDIATE0 + b.len() as u8 });
                        let mut w = [0u8; 4];
                        w[..b.len()].copy_from_slice(b);
                        toc.extend_from_slice(&w);
                    }
                    Seg::At(off, len) if *off <= u32::MAX as u64 => {
                        toc.push(if i > 0 { OP_CONTD_OFFSET4_LEN4 } else { OP_OFFSET4_LEN4 });
                        toc.extend_from_slice(&(*off as u32).to_be_bytes());
                        toc.extend_from_slice(&len.to_be_bytes());
                    }
                    Seg::At(off, len) => {
                        toc.push(if i > 0 { OP_CONTD_OFFSET8_LEN4 } else { OP_OFFSET8_LEN4 });
                        toc.extend_from_slice(&off.to_be_bytes());
                        toc.extend_from_slice(&len.to_be_bytes());
                    }
                }
            }
        }
        let mut out = self.data;
        let toc_at = out.len() as u64;
        out.extend_from_slice(&toc);
        let mut label = MAGIC.to_vec();
        label.extend_from_slice(&0u16.to_be_bytes()); // flags
        label.extend_from_slice(&8u16.to_be_bytes());
        label.extend_from_slice(&1u16.to_be_bytes());
        label.extend_from_slice(&0u16.to_be_bytes());
        label.extend_from_slice(&(toc_at.min(u32::MAX as u64) as u32).to_be_bytes());
        label.extend_from_slice(&(toc.len() as u32).to_be_bytes());
        out.extend_from_slice(&label);
        out
    }
}

/// One value of a parsed object.
#[derive(Clone, Debug)]
pub(crate) struct Prop {
    pub prop: u32,
    #[allow(dead_code)]
    pub ty: u32,
    segs: Vec<Seg>,
    /// The object that a ReferenceListID entry names for this value.
    list: Option<u32>,
}

/// A parsed Bento container.
pub struct Container<'a> {
    data: &'a [u8],
    order: ByteOrder,
    /// The values of each object, by property id. Values of one property keep the order of the TOC.
    pub(crate) objects: BTreeMap<u32, Vec<Prop>>,
    names: HashMap<u32, String>,
    by_name: HashMap<String, u32>,
    /// Each reference list by the object and the property that hold it.
    references: HashMap<(u32, u32), ReferenceList>,
    /// `None` after a valid copy request exceeds the remaining metadata allowance.
    metadata_left: Mutex<Option<usize>>,
}

/// Reference key to object id.
type ReferenceList = HashMap<u32, u32>;

/// The byte order of a container's label, TOC and reference lists.
#[derive(Clone, Copy)]
enum ByteOrder {
    Big,
    Little,
}

impl ByteOrder {
    fn u16(self, b: [u8; 2]) -> u16 {
        match self {
            ByteOrder::Big => u16::from_be_bytes(b),
            ByteOrder::Little => u16::from_le_bytes(b),
        }
    }

    fn u32(self, b: [u8; 4]) -> u32 {
        match self {
            ByteOrder::Big => u32::from_be_bytes(b),
            ByteOrder::Little => u32::from_le_bytes(b),
        }
    }

    fn u64(self, b: [u8; 8]) -> u64 {
        match self {
            ByteOrder::Big => u64::from_be_bytes(b),
            ByteOrder::Little => u64::from_le_bytes(b),
        }
    }
}

/// The TOC bytes not read yet.
struct Toc<'t> {
    bytes: &'t [u8],
    at: usize,
    order: ByteOrder,
}

impl Toc<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let b = self.bytes.get(self.at..).and_then(|rest| rest.first_chunk::<N>()).ok_or("truncated TOC")?;
        self.at += N;
        Ok(*b)
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(self.order.u32(self.take()?))
    }
}

/// The text in `b` up to its first NUL. A program can leave the rest of a longer text after it.
pub(crate) fn text(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// The first value of property `id` among the values of one object, which are in the order of their
/// property ids.
fn first_of(props: &[Prop], id: u32) -> Option<&Prop> {
    let at = props.partition_point(|p| {
        #[cfg(test)]
        crate::growth_tests::pass_property();
        p.prop < id
    });
    props.get(at).filter(|p| p.prop == id)
}

/// What [`Container::text_within`] finds.
#[derive(Debug, PartialEq)]
pub(crate) enum Text {
    /// The object does not have the property.
    Absent,
    Found(String),
    /// A part of the text lies outside the file. This many bytes were read before it.
    Damaged(usize),
    /// The text has more bytes than its reader has room for.
    TooLong,
}

/// Whether `b` ends with a Bento label.
pub fn sniff(b: &[u8]) -> bool {
    b.len() >= LABEL_SIZE && b[b.len() - LABEL_SIZE..b.len() - LABEL_SIZE + 8] == MAGIC
}

impl<'a> Container<'a> {
    /// Whether the container uses big-endian byte order.
    pub(crate) fn is_big_endian(&self) -> bool {
        matches!(self.order, ByteOrder::Big)
    }

    /// Object identifiers in ascending order.
    pub fn object_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.objects.keys().copied()
    }

    /// Opens `data` as a Bento container, or says why it cannot be read: it is not a container, its
    /// table of contents is damaged, or its global names or reference lists are past their limits.
    /// It also fails if a reference list cannot be allocated.
    /// The names may add up to 4 MiB, and the lists to the length of `data` plus 16 MiB.
    /// A list outside the file is skipped and does not count. Only lists that repeat file bytes,
    /// within one list or across lists, can exceed the list limit.
    pub fn open(data: &'a [u8]) -> Result<Container<'a>, String> {
        Self::open_with_metadata_limit(data, MAX_TOTAL_VALUE_BYTES)
    }

    pub(super) fn open_with_metadata_limit(data: &'a [u8], metadata_limit: usize) -> Result<Container<'a>, String> {
        if !sniff(data) {
            return Err("no Bento label at the end of the file".into());
        }
        let l = &data[data.len() - LABEL_SIZE..];
        let (order, standard) = match [l[12], l[13]] {
            [0, 2] => (ByteOrder::Big, true),
            [2, 0] => (ByteOrder::Little, true),
            [0, 1] => (ByteOrder::Big, false),
            [a, b] => return Err(format!("unsupported Bento container version (label bytes {a:02x} {b:02x})")),
        };
        let buf = usize::from(order.u16([l[10], l[11]])).max(1) * 1024;
        let toc_at = order.u32([l[16], l[17], l[18], l[19]]) as usize;
        let toc_len = order.u32([l[20], l[21], l[22], l[23]]) as usize;
        let toc = data.get(toc_at..toc_at.checked_add(toc_len).ok_or("bad TOC size")?).ok_or("the TOC lies outside the file")?;
        let mut c = Container {
            data,
            order,
            objects: BTreeMap::new(),
            names: HashMap::new(),
            by_name: HashMap::new(),
            references: HashMap::new(),
            metadata_left: Mutex::new(Some(metadata_limit.min(MAX_TOTAL_VALUE_BYTES))),
        };
        let (mut obj, mut prop) = (0u32, 0u32);
        let mut toc = Toc { bytes: toc, at: 0, order };
        while let Some(&op) = toc.bytes.get(toc.at) {
            let op_at = toc.at;
            toc.at += 1;
            match op {
                OP_NEW_OBJECT if standard => {
                    let last = (obj, prop);
                    (obj, prop) = (toc.u32()?, toc.u32()?);
                    let ty = toc.u32()?;
                    let props = c.objects.entry(obj).or_default();
                    // a TOC buffer starts with the ids of its first value, also when that value began in the buffer before
                    let continued = op_at.is_multiple_of(buf) && last == (obj, prop) && props.last().is_some_and(|p| p.ty == ty);
                    if !continued {
                        props.push(Prop { prop, ty, segs: Vec::new(), list: None });
                    }
                }
                OP_NEW_OBJECT => obj = toc.u32()?,
                OP_NEW_PROPERTY if !standard => prop = toc.u32()?,
                OP_NEW_PROPERTY | OP_NEW_TYPE => {
                    if op == OP_NEW_PROPERTY {
                        prop = toc.u32()?;
                    }
                    let ty = toc.u32()?;
                    c.objects.entry(obj).or_default().push(Prop { prop, ty, segs: Vec::new(), list: None });
                }
                OP_EXPLICIT_GEN => {
                    toc.u32()?;
                }
                OP_REFERENCE_LIST_ID => {
                    let list = toc.u32()?;
                    c.last_value(obj)?.list = Some(list);
                }
                OP_OFFSET4_LEN4 | OP_CONTD_OFFSET4_LEN4 => {
                    let seg = Seg::At(toc.u32()?.into(), toc.u32()?);
                    c.push_seg(obj, seg)?;
                }
                OP_OFFSET8_LEN4 | OP_CONTD_OFFSET8_LEN4 => {
                    let seg = Seg::At(order.u64(toc.take()?), toc.u32()?);
                    c.push_seg(obj, seg)?;
                }
                OP_IMMEDIATE0 if standard => c.push_seg(obj, Seg::Imm(Vec::new()))?,
                x @ (OP_IMMEDIATE0..=OP_IMMEDIATE4 | OP_CONTD_IMMEDIATE4) => {
                    let b: [u8; 4] = toc.take()?;
                    let n = if x == OP_CONTD_IMMEDIATE4 { 4 } else { (x - OP_IMMEDIATE0) as usize };
                    c.push_seg(obj, Seg::Imm(b[..n].to_vec()))?;
                }
                OP_END_OF_BUFFER => {
                    // the rest of this TOC buffer is unused
                    toc.at = op_at / buf * buf + buf;
                }
                OP_PADDING | 0 => {}
                other => return Err(format!("unknown TOC operation {other}")),
            }
        }
        // global names
        let ids: Vec<u32> = c.objects.keys().copied().collect();
        let mut name_bytes = 0usize;
        for id in ids {
            let name = c.objects[&id]
                .iter()
                .find(|p| p.prop == GLOBAL_PROP_NAME || p.prop == GLOBAL_TYPE_NAME)
                .and_then(|p| c.bytes(&p.segs, CopyBudget::Separate).ok());
            if let Some(n) = name {
                name_bytes = name_bytes.saturating_add(n.len());
                if name_bytes > MAX_NAME_BYTES {
                    return Err("Bento global names exceed the name budget".into());
                }
                let s = text(&n);
                c.by_name.insert(s.clone(), id);
                c.names.insert(id, s);
            }
        }
        // the sort is stable, so the first value of a property in the TOC stays the first
        for props in c.objects.values_mut() {
            props.sort_by_key(|p| p.prop);
        }
        c.references = c.read_references()?;
        Ok(c)
    }

    /// Every reference list, each read once: the lists that objects have for all their values, and
    /// those that values name. A list that lies outside the file is left out.
    fn read_references(&self) -> Result<HashMap<(u32, u32), ReferenceList>, String> {
        let mut left = self.data.len().saturating_add(EXTRA_REFERENCE_BYTES);
        let mut lists = HashMap::new();
        for (&obj, props) in &self.objects {
            for holder in [OBJ_REFERENCES, VALUE_REFERENCES] {
                let Some(p) = first_of(props, holder) else { continue };
                if let Some(list) = self.read_list(p, &mut left)? {
                    lists.insert((obj, holder), list);
                }
            }
        }
        Ok(lists)
    }

    /// The reference list in `p`, or `None` if it lies outside the file. Its length is taken off `left`.
    fn read_list(&self, p: &Prop, left: &mut usize) -> Result<Option<ReferenceList>, String> {
        let Ok(segs) = p.segs.iter().map(|s| self.segment(s)).collect::<Result<Vec<&[u8]>, String>>() else { return Ok(None) };
        let bytes = segs.iter().fold(0usize, |total, s| total.saturating_add(s.len()));
        *left = left.checked_sub(bytes).ok_or("Bento reference lists exceed the reference budget")?;
        #[cfg(test)]
        crate::growth_tests::count(bytes);
        let mut list = HashMap::new();
        // a pair may continue in the next segment
        let (mut pair, mut filled) = ([0u8; 8], 0);
        for &b in segs.into_iter().flatten() {
            pair[filled] = b;
            filled += 1;
            if filled == pair.len() {
                let [k0, k1, k2, k3, i0, i1, i2, i3] = pair;
                list.try_reserve(1).map_err(|_| "cannot allocate a Bento reference list")?;
                // the first pair of a repeated key counts
                list.entry(self.order.u32([k0, k1, k2, k3])).or_insert(self.order.u32([i0, i1, i2, i3]));
                filled = 0;
            }
        }
        Ok(Some(list))
    }

    /// The bytes of one value segment, in place.
    fn segment<'s>(&'s self, s: &'s Seg) -> Result<&'s [u8], String> {
        match s {
            Seg::Imm(b) => Ok(b),
            Seg::At(off, len) => {
                let start = usize::try_from(*off).map_err(|_| "value offset too large")?;
                let end = start.checked_add(*len as usize).ok_or("bad value length")?;
                Ok(self.data.get(start..end).ok_or("a value lies outside the file")?)
            }
        }
    }

    /// The value that the TOC entries of `obj` describe now.
    fn last_value(&mut self, obj: u32) -> Result<&mut Prop, String> {
        Ok(self.objects.get_mut(&obj).and_then(|v| v.last_mut()).ok_or("a value without a type in the TOC")?)
    }

    fn push_seg(&mut self, obj: u32, seg: Seg) -> Result<(), String> {
        // an empty segment adds nothing, and `prefix` stops after the segments that fill it; one that lies
        // outside the file stays, so its value still cannot be read
        let empty = self.segment(&seg).is_ok_and(<[u8]>::is_empty);
        let file_len = self.data.len() as u64;
        let p = self.last_value(obj)?;
        if p.segs.len() > 1 << 20 {
            return Err("too many value segments".into());
        }
        if empty {
            return Ok(());
        }
        // a range that goes on where the last one ends joins it, so equal bytes have equal parts; one that
        // lies outside the file stays apart, because `prefix` can read what is before it
        if let (Some(Seg::At(at, len)), Seg::At(next, more)) = (p.segs.last_mut(), &seg)
            && at.checked_add(u64::from(*len)) == Some(*next)
            && next.checked_add(u64::from(*more)).is_some_and(|end| end <= file_len)
            && let Some(joined) = len.checked_add(*more)
        {
            *len = joined;
            return Ok(());
        }
        p.segs.push(seg);
        Ok(())
    }

    /// The length of the value with the parts `segs`, or an error if it is past the limit of one value.
    pub(crate) fn value_len(segs: &[Seg]) -> Result<usize, String> {
        let total = segs.iter().try_fold(0usize, |total, s| {
            let len = match s {
                Seg::Imm(b) => b.len(),
                Seg::At(_, len) => *len as usize,
            };
            total.checked_add(len).ok_or_else(|| "Bento value length overflows".to_string())
        })?;
        if total > MAX_VALUE_BYTES {
            return Err("Bento value exceeds the decoded-value budget".into());
        }
        Ok(total)
    }

    /// The bytes of a value. Each successful copy uses its length from the metadata allowance.
    pub(crate) fn value(&self, p: &Prop) -> Result<Vec<u8>, String> {
        Self::value_len(&p.segs)?;
        self.copy_prefix(&p.segs, usize::MAX, CopyBudget::Metadata)
    }

    pub(super) fn exhausted(&self) -> bool {
        self.metadata_left.lock().unwrap_or_else(|e| e.into_inner()).is_none()
    }

    /// Visits only the parts needed for the prefix. `at` is the offset in the prefix.
    fn visit_prefix(&self, segs: &[Seg], max: usize, mut visit: impl FnMut(usize, &[u8])) -> Result<usize, String> {
        let mut at = 0;
        for s in segs {
            if at == max {
                break;
            }
            let bytes = self.segment(s)?;
            let part = &bytes[..bytes.len().min(max - at)];
            visit(at, part);
            at += part.len();
        }
        Ok(at)
    }

    fn copy_prefix(&self, segs: &[Seg], max: usize, budget: CopyBudget) -> Result<Vec<u8>, String> {
        // Validate the requested bytes before reserving space or spending the allowance.
        let len = self.visit_prefix(segs, max, |_, _| {})?;
        let mut out = Vec::new();
        let mut reserve = || out.try_reserve_exact(len).map_err(|_| "cannot allocate Bento value");
        match budget {
            CopyBudget::Metadata => {
                let mut room = self.metadata_left.lock().unwrap_or_else(|e| e.into_inner());
                let Some(left) = (*room).and_then(|room| room.checked_sub(len)) else {
                    *room = None;
                    return Err("Bento values exceed the total decoded-value budget".into());
                };
                reserve()?;
                *room = Some(left);
            }
            CopyBudget::Separate => reserve()?,
        }
        self.visit_prefix(segs, max, |_, bytes| out.extend_from_slice(bytes))?;
        #[cfg(test)]
        crate::growth_tests::count(len);
        Ok(out)
    }

    /// The parts of a readable whole value, without a copy or a charge. Values with equal parts have the same bytes.
    pub(crate) fn readable(&self, obj: u32, name: &str) -> Option<&[Seg]> {
        let segs = &self.first(obj, name)?.segs;
        Self::value_len(segs).ok()?;
        segs.iter().all(|s| self.segment(s).is_ok()).then_some(segs)
    }

    /// The bytes of a whole value. A single part needs no copy.
    pub(crate) fn bytes<'s>(&'s self, segs: &'s [Seg], budget: CopyBudget) -> Result<Cow<'s, [u8]>, String> {
        Self::value_len(segs)?;
        self.bytes_within(segs, usize::MAX, budget)
    }

    fn bytes_within<'s>(&'s self, segs: &'s [Seg], max: usize, budget: CopyBudget) -> Result<Cow<'s, [u8]>, String> {
        let first = match segs.first() {
            Some(s) if max != 0 => self.segment(s)?,
            _ => return Ok(Cow::Borrowed(&[])),
        };
        if segs.len() > 1 && first.len() < max {
            return self.copy_prefix(segs, max, budget).map(Cow::Owned);
        }
        let bytes = &first[..first.len().min(max)];
        #[cfg(test)]
        crate::growth_tests::count(bytes.len());
        Ok(Cow::Borrowed(bytes))
    }

    /// The id registered for `name`, if any.
    pub fn id_of(&self, name: &str) -> Option<u32> {
        self.by_name.get(name).copied()
    }

    #[allow(dead_code)]
    /// The name registered for `id`, if any.
    pub fn name_of(&self, id: u32) -> Option<&str> {
        self.names.get(&id).map(String::as_str)
    }

    fn first(&self, obj: u32, name: &str) -> Option<&Prop> {
        let pid = self.id_of(name)?;
        first_of(self.objects.get(&obj)?, pid)
    }

    /// The length of the file.
    pub(crate) fn file_len(&self) -> usize {
        self.data.len()
    }

    /// Whether `obj` has a property `name`, also when [`Container::get`] cannot read its value.
    pub(crate) fn has(&self, obj: u32, name: &str) -> bool {
        self.first(obj, name).is_some()
    }

    /// Copies the first value of property `name` of `obj`. A copy that would exceed the total metadata limit
    /// returns `None`. All later calls to `get` on this container then return `None`.
    pub fn get(&self, obj: u32, name: &str) -> Option<Vec<u8>> {
        self.value(self.first(obj, name)?).ok()
    }

    /// At most `max` bytes from the start of the value that [`Container::get`] gives. The rest of the
    /// value is not read, so it may also be damaged or longer than `get` allows.
    pub(crate) fn prefix(&self, obj: u32, name: &str, max: usize) -> Option<Cow<'_, [u8]>> {
        self.bytes_within(&self.first(obj, name)?.segs, max, CopyBudget::Metadata).ok()
    }

    /// Reads a prefix in place. A damaged prefix must not yield any reference keys.
    pub(super) fn prefix_bytes(&self, obj: u32, name: &str, max: usize) -> Option<impl Iterator<Item = u8> + '_> {
        let segs = &self.first(obj, name)?.segs;
        let len = self.visit_prefix(segs, max, |_, _| {}).ok()?;
        #[cfg(test)]
        crate::growth_tests::count(len);
        Some(segs.iter().map_while(move |s| self.segment(s).ok()).flatten().take(len).copied())
    }

    /// The text in the value that [`Container::get`] gives, up to its first NUL. As in
    /// [`Container::prefix`], the rest of the value is not read. [`Text::TooLong`] when the text has
    /// more than `max` bytes; no more than one byte past `max` is read to tell.
    pub(crate) fn text_within(&self, obj: u32, name: &str, max: usize) -> Text {
        let Some(p) = self.first(obj, name) else { return Text::Absent };
        let mut out = Vec::new();
        for s in &p.segs {
            let Ok(bytes) = self.segment(s) else { return Text::Damaged(out.len()) };
            let room = max - out.len();
            let bytes = &bytes[..bytes.len().min(room.saturating_add(1))];
            let end = bytes.iter().position(|&b| b == 0);
            let part = &bytes[..end.unwrap_or(bytes.len())];
            if part.len() > room {
                return Text::TooLong;
            }
            out.extend_from_slice(part);
            if end.is_some() {
                break;
            }
        }
        #[cfg(test)]
        crate::growth_tests::count(out.len());
        Text::Found(text(&out))
    }

    /// The first `N` bytes of the value of property `name` of `obj`, or `None` if it has fewer.
    pub(crate) fn field<const N: usize>(&self, obj: u32, name: &str) -> Option<[u8; N]> {
        let mut field = [0; N];
        let len = self.visit_prefix(&self.first(obj, name)?.segs, N, |at, bytes| field[at..at + bytes.len()].copy_from_slice(bytes)).ok()?;
        #[cfg(test)]
        crate::growth_tests::count(len);
        (len == N).then_some(field)
    }

    /// Resolves the object references in the first value of property `name` of `obj`: the returned
    /// function takes the four bytes of a reference as they are in the value and gives an object id.
    ///
    /// If the value names a reference list, only that list counts. The function gives `None` if the list
    /// cannot be read, does not have the reference, or gives an object that is not in the container.
    /// Otherwise the reference is a key in the byte order of the container, and [`Container::resolve`]
    /// gives the id.
    pub fn resolver(&self, obj: u32, name: &str) -> impl Fn([u8; 4]) -> Option<u32> {
        let named = self.first(obj, name).and_then(|p| p.list).map(|id| self.references.get(&(id, VALUE_REFERENCES)));
        move |reference| {
            let key = self.order.u32(reference);
            match named {
                Some(list) => list?.get(&key).copied().filter(|id| self.objects.contains_key(id)),
                None => Some(self.resolve(obj, key)),
            }
        }
    }

    /// Resolves an object reference key of `obj` through the reference list stored in its own
    /// property 22, where the version 1 layout has it. A key that is not in the list, or an object without a
    /// readable list, gives the key itself. Lists that a value names are read by [`Container::resolver`].
    /// The first complete pair for a repeated key counts. Bytes after the last complete pair are ignored.
    pub fn resolve(&self, obj: u32, key: u32) -> u32 {
        self.references.get(&(obj, OBJ_REFERENCES)).and_then(|list| list.get(&key)).copied().unwrap_or(key)
    }
}

#[cfg(test)]
mod tests {
    use super::super::testbento::Standard;
    use super::*;

    #[test]
    fn many_objects_cannot_name_themselves_with_one_shared_range() {
        let mut w = Writer::new();
        w.data = vec![b'a'; 1 << 20];
        let ids: Vec<u32> = (0..8).map(|_| w.new_object()).collect();
        for id in ids {
            w.entries.push(Entry::new(id, GLOBAL_PROP_NAME, TYPE_7BIT_ASCII, vec![Seg::At(0, 1 << 20)]));
        }
        let file = w.finish();
        assert!(Container::open(&file).err().is_some_and(|e| e.contains("name budget")));
    }

    #[test]
    fn a_container_past_its_size_limit_is_not_written() {
        let writer = || {
            let mut w = Writer::new();
            let id = w.new_object();
            w.set(id, "test:Value", "test:Bytes", b"a value that is not in the table of contents");
            w
        };
        let file = writer().finish();
        assert_eq!(writer().try_finish(), Some(file.clone()));
        assert_eq!(writer().finish_within(file.len()), Some(file.clone()));
        assert_eq!(writer().finish_within(file.len() - 1), None);
    }

    #[test]
    fn repeated_segments_cannot_expand_a_value_past_its_budget() {
        let p = Prop { prop: 1, ty: 1, segs: vec![Seg::At(0, MAX_VALUE_BYTES as u32), Seg::Imm(vec![0])], list: None };
        let c = Container {
            data: &[],
            order: ByteOrder::Big,
            objects: BTreeMap::new(),
            names: HashMap::new(),
            by_name: HashMap::new(),
            references: HashMap::new(),
            metadata_left: Mutex::new(Some(MAX_TOTAL_VALUE_BYTES)),
        };
        assert!(c.value(&p).unwrap_err().contains("budget"));
    }

    #[test]
    fn owned_reads_share_one_metadata_allowance() {
        let mut w = Writer::new();
        let id = w.new_object();
        w.set(id, "test:Value", "test:Bytes", b"note");
        let target = w.new_object();
        w.set(target, "test:Empty", "test:Bytes", b"");
        w.set_with_references(id, "test:Link", "omfi:ObjRef", &target.to_be_bytes(), &[target]);
        let file = w.finish();
        let c = Container::open_with_metadata_limit(&file, 8).unwrap();
        let p = c.first(id, "test:Value").unwrap();
        let short_file = Prop { segs: vec![Seg::Imm(vec![1]), Seg::At(file.len() as u64, 1)], ..p.clone() };
        assert_eq!(c.value(&short_file).unwrap_err(), "a value lies outside the file");
        assert_eq!(c.get(id, "test:Value").as_deref(), Some(&b"note"[..]));
        assert_eq!(c.value(p).unwrap().as_slice(), b"note");
        assert_eq!(c.get(target, "test:Empty").as_deref(), Some(&[][..]));
        assert_eq!(c.resolver(id, "test:Link")(c.field(id, "test:Link").unwrap()), Some(target));
        assert_eq!(c.text_within(id, "test:Value", 4), Text::Found("note".into()));
        assert_eq!(c.value(&short_file).unwrap_err(), "a value lies outside the file");
        assert!(!c.exhausted());
        assert_eq!(c.value(p).unwrap_err(), "Bento values exceed the total decoded-value budget");
        assert!(c.exhausted());
        assert_eq!(c.get(target, "test:Empty"), None);
        assert_eq!(Container::open(&file).unwrap().get(id, "test:Value").as_deref(), Some(&b"note"[..]));
    }

    #[test]
    fn a_split_prefix_spends_only_the_bytes_it_copies() {
        let mut w = Writer::new();
        let id = w.new_object();
        w.set(id, "test:Value", "test:Bytes", b"abcd");
        w.entries.last_mut().unwrap().segments.push(Seg::Imm(b"efgh".to_vec()));
        let file = w.finish();
        let c = Container::open_with_metadata_limit(&file, 5).unwrap();
        assert_eq!(c.field(id, "test:Value"), Some(*b"abcdef"));
        assert!(matches!(c.prefix(id, "test:Value", 3), Some(Cow::Borrowed(bytes)) if bytes == b"abc"));
        assert!(c.prefix_bytes(id, "test:Value", 6).unwrap().eq(b"abcdef".iter().copied()));
        assert!(matches!(c.prefix(id, "test:Value", 5), Some(Cow::Owned(bytes)) if bytes.as_slice() == b"abcde"));
        assert_eq!(*c.metadata_left.lock().unwrap(), Some(0));
    }

    #[test]
    fn a_prefix_joins_segments_and_does_not_read_the_rest() {
        let mut w = Writer::new();
        w.data = b"abcdef".to_vec();
        let (id, property) = (w.new_object(), w.property("test:Value"));
        let segs = vec![Seg::At(0, 3), Seg::At(0, 0), Seg::Imm(b"wxyz".to_vec()), Seg::At(1 << 30, 5)];
        w.entries.push(Entry::new(id, property, TYPE_7BIT_ASCII, segs));
        let file = w.finish();
        let c = Container::open(&file).unwrap();
        for (max, expected) in [(0, &b""[..]), (2, b"ab"), (3, b"abc"), (5, b"abcwx"), (7, b"abcwxyz")] {
            assert_eq!(c.prefix(id, "test:Value", max).as_deref(), Some(expected));
        }
        assert_eq!(c.field(id, "test:Value"), Some(*b"abcw"));
        // the last segment lies outside the file
        assert_eq!(c.prefix(id, "test:Value", 8), None);
        assert_eq!(c.get(id, "test:Value"), None);
        // the empty segment is not kept
        assert_eq!(c.first(id, "test:Value").unwrap().segs.len(), 3);
    }

    /// A value whose segments fill several TOC buffers is one value.
    #[test]
    fn a_value_goes_on_in_the_next_toc_buffer() {
        let mut w = Writer::new();
        w.data = (0..=255).collect();
        let [id, target] = [(); 2].map(|()| w.new_object());
        w.set_with_references(id, "test:Value", "test:Bytes", &target.to_be_bytes(), &[target]);
        w.set(target, "test:Value", "test:Bytes", &[]);
        let property = w.property("test:Value");
        // every other byte, so no range goes on where the last one ends
        let ranges: Vec<Seg> = (0..500).map(|n| Seg::At(n * 2 % 256, 1)).collect();
        w.entries.iter_mut().find(|e| e.object == id && e.property == property).unwrap().segments.extend(ranges);
        let file = w.finish();
        let c = Container::open(&file).unwrap();
        let mut expected = target.to_be_bytes().to_vec();
        expected.extend((0..500).map(|n| (n * 2 % 256) as u8));
        assert_eq!(c.get(id, "test:Value"), Some(expected));
        assert_eq!(c.objects[&id].len(), 1);
        assert_eq!(c.resolver(id, "test:Value")(target.to_be_bytes()), Some(target));
    }

    /// The first value of a type stays, with its own reference list, wherever a TOC buffer ends.
    #[test]
    fn a_property_has_one_value_and_one_reference_list_for_each_type() {
        let mut w = Writer::new();
        let targets = [(); 100].map(|()| w.new_object());
        let id = w.new_object();
        for target in targets {
            w.set(target, "test:Value", "test:Bytes", &[]);
        }
        for ty in ["test:First", "test:Second"] {
            for target in &targets[if ty == "test:First" { 0..50 } else { 50..100 }] {
                w.set_with_references(id, "test:Value", ty, &target.to_be_bytes(), &[*target]);
            }
        }
        w.set(id, "test:Value", "test:Third", b"first");
        w.set_with_references(id, "test:Value", "test:Third", &targets[0].to_be_bytes(), &[targets[0]]);
        let file = w.finish();
        let c = Container::open(&file).unwrap();
        let values: Vec<_> = c.objects[&id].iter().map(|p| (c.value(p).unwrap(), p.list.is_some())).collect();
        assert_eq!(values, [(targets[0].to_be_bytes().to_vec(), true), (targets[50].to_be_bytes().to_vec(), true), (b"first".to_vec(), false)]);
        assert_eq!(c.resolver(id, "test:Value")(targets[0].to_be_bytes()), Some(targets[0]));
    }

    /// Ranges that follow each other are one part, except a range that lies outside the file.
    #[test]
    fn ranges_that_follow_each_other_are_one_part() {
        let mut w = Writer::new();
        w.data = b"abcdef".to_vec();
        let property = w.property("test:Value");
        let ids = [
            vec![Seg::At(0, 2), Seg::At(2, 1), Seg::At(3, 3)],
            vec![Seg::At(0, 6)],
            vec![Seg::At(0, 3), Seg::At(4, 2)],
            vec![Seg::At(0, 3), Seg::At(3, 1 << 30)],
        ]
        .map(|segs| {
            let id = w.new_object();
            w.entries.push(Entry::new(id, property, TYPE_7BIT_ASCII, segs));
            id
        });
        let file = w.finish();
        let c = Container::open(&file).unwrap();
        let [split, whole, gap, outside] = ids.map(|id| c.first(id, "test:Value").unwrap().segs.as_slice());
        assert_eq!((split, whole), (&[Seg::At(0, 6)][..], &[Seg::At(0, 6)][..]));
        assert_eq!((gap.len(), outside.len()), (2, 2));
        assert_eq!(ids.map(|id| c.get(id, "test:Value")), [Some(b"abcdef".to_vec()), Some(b"abcdef".to_vec()), Some(b"abcef".to_vec()), None]);
        assert_eq!(c.prefix(ids[3], "test:Value", 3).as_deref(), Some(&b"abc"[..]));
    }

    #[test]
    fn an_empty_segment_outside_the_file_makes_its_value_unreadable() {
        let mut w = Writer::new();
        let (id, property) = (w.new_object(), w.property("test:Value"));
        w.entries.push(Entry::new(id, property, TYPE_7BIT_ASCII, vec![Seg::At(1 << 30, 0)]));
        let file = w.finish();
        let c = Container::open(&file).unwrap();
        assert!(c.has(id, "test:Value"));
        assert_eq!(c.get(id, "test:Value"), None);
        assert_eq!(c.prefix(id, "test:Value", 4), None);
    }

    #[test]
    fn a_text_joins_segments_up_to_its_first_nul() {
        let mut w = Writer::new();
        w.data = b"abcdef".to_vec();
        let [id, whole, damaged] = [(); 3].map(|()| w.new_object());
        let property = w.property("test:Value");
        // the last segment, after the NUL, lies outside the file
        let segs = vec![Seg::At(0, 3), Seg::Imm(b"xy\0z".to_vec()), Seg::At(1 << 30, 5)];
        w.entries.push(Entry::new(id, property, TYPE_7BIT_ASCII, segs));
        w.entries.push(Entry::new(whole, property, TYPE_7BIT_ASCII, vec![Seg::At(0, 6)]));
        w.entries.push(Entry::new(damaged, property, TYPE_7BIT_ASCII, vec![Seg::At(0, 3), Seg::At(1 << 30, 5)]));
        let file = w.finish();
        let c = Container::open(&file).unwrap();
        let read = |obj, max| c.text_within(obj, "test:Value", max);
        assert_eq!([read(id, 5), read(whole, 6)], ["abcxy", "abcdef"].map(|text| Text::Found(text.into())));
        for (obj, max) in [(id, 4), (id, 3), (whole, 5), (whole, 0)] {
            assert_eq!(read(obj, max), Text::TooLong, "{obj} within {max}");
        }
        assert_eq!([read(damaged, 9), read(9999, 9)], [Text::Damaged(3), Text::Absent]);
    }

    fn pairs(list: &[(u32, u32)]) -> Vec<u8> {
        list.iter().flat_map(|&(key, id)| [key.to_be_bytes(), id.to_be_bytes()].concat()).collect()
    }

    /// The first list names the same 1 MiB range twice. The next 15 lists name it once each.
    /// One more list has length `last`, and one is outside the file.
    fn shared_list(last: u32) -> (Vec<u8>, Vec<u32>) {
        let mut w = Writer::new();
        w.data = pairs(&(0..1 << 17).map(|k| (k, k + 7)).collect::<Vec<_>>());
        let first = w.new_object();
        w.entries.push(Entry::new(first, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![Seg::At(0, 1 << 20); 2]));
        let mut ids = vec![first];
        for len in [1 << 20; 15].into_iter().chain([last]) {
            let id = w.new_object();
            w.entries.push(Entry::new(id, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![Seg::At(0, len)]));
            ids.push(id);
        }
        let id = w.new_object();
        w.entries.push(Entry::new(id, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![Seg::At(1 << 30, 1 << 30)]));
        (w.finish(), ids)
    }

    #[test]
    fn reference_lists_past_their_budget_refuse_the_file() {
        // The TOC length stays the same when the list length changes.
        let (file, _) = shared_list(0);
        let last = (file.len() + EXTRA_REFERENCE_BYTES - (17 << 20)) as u32;
        let (file, ids) = shared_list(last);
        let c = Container::open(&file).unwrap();
        assert!(ids.iter().all(|&id| c.resolve(id, 40) == 47));
        let (file, _) = shared_list(last + 1);
        assert!(Container::open(&file).err().is_some_and(|e| e.contains("reference budget")));
        let read = crate::omf::read(&file, &mut crate::Report::default());
        assert!(matches!(read, Err(crate::Error::Parse { format: "OMF", message }) if message.contains("reference budget")));
    }

    #[test]
    fn a_reference_list_larger_than_one_value_resolves() {
        let mut w = Writer::new();
        let n = (MAX_VALUE_BYTES / 8) as u32 + 1;
        w.data = pairs(&(0..n).map(|k| (k, n - k)).collect::<Vec<_>>());
        let id = w.new_object();
        w.entries.push(Entry::new(id, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![Seg::At(0, n * 8)]));
        let file = w.finish();
        let c = Container::open(&file).unwrap();
        assert_eq!([c.resolve(id, 0), c.resolve(id, n - 1)], [n, 1]);
    }

    #[test]
    fn references_resolve_across_segments_and_to_the_first_of_a_repeated_key() {
        let mut w = Writer::new();
        let [id, outside, overflowing, without] = [(); 4].map(|()| w.new_object());
        // three pairs split inside a key and inside an id, then half a pair
        let mut bytes = pairs(&[(9, 500), (3, 600), (9, 700)]);
        bytes.extend_from_slice(&5u32.to_be_bytes());
        w.data = bytes.clone();
        let segs = vec![Seg::At(0, 10), Seg::Imm(bytes[10..14].to_vec()), Seg::At(14, 14)];
        w.entries.push(Entry::new(id, OBJ_REFERENCES, TYPE_7BIT_ASCII, segs));
        w.entries.push(Entry::new(outside, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![Seg::At(0, 8), Seg::At(1 << 30, 8)]));
        w.entries.push(Entry::new(overflowing, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![Seg::At(u64::MAX, 8)]));
        w.set(without, "Test:Value", "test:Bytes", &[1]);
        let file = w.finish();
        let c = Container::open(&file).unwrap();
        assert_eq!([9, 3, 5].map(|key| c.resolve(id, key)), [500, 600, 5]);
        // lists outside the file, an object without a list and an unknown object give the key itself
        assert_eq!([outside, overflowing, without, 9999].map(|obj| c.resolve(obj, 9)), [9; 4]);
    }

    // two properties, a type, and the first object id for a test to use
    const P: u32 = 0x10000;
    const Q: u32 = 0x10001;
    const T: u32 = 0x10002;
    const FREE: u32 = 0x10010;

    fn standard(little: bool) -> Standard {
        let mut b = Standard::new(little);
        for (id, kind, name) in [(P, GLOBAL_PROP_NAME, "Test:P"), (Q, GLOBAL_PROP_NAME, "Test:Q"), (T, GLOBAL_TYPE_NAME, "test:T")] {
            b.name(id, kind, name);
        }
        b
    }

    #[test]
    fn a_reference_list_id_requires_a_complete_operand_and_a_value() {
        let mut truncated = standard(false);
        truncated.op(OP_NEW_OBJECT, &[FREE, P, T]);
        truncated.op(OP_REFERENCE_LIST_ID, &[]);
        truncated.toc.extend_from_slice(&[0, 1, 2]);
        assert!(Container::open(&truncated.finish()).err().is_some_and(|error| error.contains("truncated TOC")));

        let mut before_value = Standard::new(false);
        before_value.op(OP_REFERENCE_LIST_ID, &[FREE]);
        assert!(Container::open(&before_value.finish()).err().is_some_and(|error| error.contains("without a type")));
    }

    #[test]
    fn a_little_endian_value_reads_a_nonzero_64_bit_offset() {
        let mut b = standard(true);
        let offset = b.data.len() as u32;
        b.data.extend_from_slice(b"value");
        b.op(OP_NEW_OBJECT, &[FREE, P, T]);
        b.op(OP_OFFSET8_LEN4, &[offset, 0, 5]);
        let file = b.finish();
        let c = Container::open(&file).unwrap();
        assert_eq!(c.get(FREE, "Test:P").as_deref(), Some(&b"value"[..]));
    }

    #[test]
    fn the_first_value_of_a_property_counts_in_any_order_of_properties() {
        let mut b = standard(false);
        b.op(OP_NEW_OBJECT, &[FREE, Q, T]);
        b.segment(OP_OFFSET4_LEN4, b"first Q");
        for (property, value) in [(P, b"first P"), (Q, b"later Q"), (P, b"later P")] {
            b.op(OP_NEW_PROPERTY, &[property, T]);
            b.segment(OP_OFFSET4_LEN4, value);
        }
        let file = b.finish();
        let c = Container::open(&file).unwrap();
        assert_eq!(["Test:P", "Test:Q"].map(|name| c.get(FREE, name)), [Some(b"first P".to_vec()), Some(b"first Q".to_vec())]);
    }

    #[test]
    fn a_global_property_name_ends_at_its_first_nul() {
        let mut b = Standard::new(false);
        b.name(P, GLOBAL_PROP_NAME, "Test:P\0leftover");
        b.op(OP_NEW_OBJECT, &[FREE, P, T]);
        b.segment(OP_OFFSET4_LEN4, b"value");
        let file = b.finish();
        let c = Container::open(&file).unwrap();
        assert_eq!(c.get(FREE, "Test:P").as_deref(), Some(&b"value"[..]));
    }

    #[test]
    fn each_value_resolves_references_through_the_list_it_names() {
        for little in [false, true] {
            let mut b = standard(little);
            let [first, second, missing] = [FREE + 1, FREE + 2, FREE + 3];
            b.op(OP_NEW_OBJECT, &[FREE, P, T]);
            b.op(OP_REFERENCE_LIST_ID, &[first]);
            b.op(OP_IMMEDIATE4, &[7]);
            b.op(OP_NEW_PROPERTY, &[Q, T]);
            // the generation may stand before the list
            b.op(OP_EXPLICIT_GEN, &[1]);
            b.op(OP_REFERENCE_LIST_ID, &[second]);
            b.op(OP_IMMEDIATE4, &[7]);
            b.op(OP_NEW_OBJECT, &[missing, P, T]);
            b.op(OP_REFERENCE_LIST_ID, &[0x9999]);
            b.op(OP_IMMEDIATE4, &[7]);
            b.op(OP_NEW_PROPERTY, &[Q, T]);
            b.op(OP_IMMEDIATE4, &[7]);
            let [first_target, other_target, second_target, absent] = [FREE + 4, FREE + 5, FREE + 6, FREE + 7];
            for id in [first_target, other_target, second_target] {
                b.op(OP_NEW_OBJECT, &[id, P, T]);
                b.op(OP_IMMEDIATE0, &[]);
            }
            b.list(first, &[(7, first_target), (8, other_target), (9, absent)]);
            b.list(second, &[(7, second_target)]);
            let file = b.finish();
            let c = Container::open(&file).unwrap();
            let resolve = |obj, name| c.resolver(obj, name)(c.get(obj, name).unwrap().try_into().unwrap());
            assert_eq!([resolve(FREE, "Test:P"), resolve(FREE, "Test:Q")], [Some(first_target), Some(second_target)]);
            // the value names a list that is not there, or it names none and the key is the id
            assert_eq!([resolve(missing, "Test:P"), resolve(missing, "Test:Q")], [None, Some(7)]);
            // a key that only the list of the other value has
            let reference = |key: u32| if little { key.to_le_bytes() } else { key.to_be_bytes() };
            assert_eq!([c.resolver(FREE, "Test:P")(reference(8)), c.resolver(FREE, "Test:Q")(reference(8))], [Some(other_target), None]);
            assert_eq!(c.resolver(FREE, "Test:P")(reference(9)), None);
        }
    }

    #[test]
    fn lists_that_values_name_count_against_the_reference_budget() {
        let file = |lists: u32| {
            let mut b = standard(true);
            b.data = vec![0; 1 << 20];
            for id in FREE..FREE + lists {
                b.op(OP_NEW_OBJECT, &[id, VALUE_REFERENCES, T]);
                b.op(OP_OFFSET4_LEN4, &[0, 1 << 20]);
            }
            b.finish()
        };
        assert!(Container::open(&file(17)).is_ok());
        assert!(Container::open(&file(18)).err().is_some_and(|e| e.contains("reference budget")));
    }

    #[test]
    fn a_value_continues_in_the_next_toc_buffer() {
        let mut b = standard(false);
        b.buffer = 1;
        b.op(OP_NEW_OBJECT, &[FREE, P, T]);
        b.segment(OP_OFFSET4_LEN4, b"before ");
        b.op(OP_END_OF_BUFFER, &[]);
        b.toc.resize(1024, 0xEE);
        b.op(OP_NEW_OBJECT, &[FREE, P, T]);
        b.segment(OP_CONTD_OFFSET4_LEN4, b"after");
        // an empty value has no operand, so the next operation follows at once
        b.op(OP_NEW_PROPERTY, &[Q, T]);
        b.op(OP_IMMEDIATE0, &[]);
        b.op(OP_NEW_OBJECT, &[FREE + 1, P, T]);
        b.op(OP_OFFSET8_LEN4, &[0, 0, 6]);
        let file = b.finish();
        let c = Container::open(&file).unwrap();
        assert_eq!(c.get(FREE, "Test:P").as_deref(), Some(&b"before after"[..]));
        assert_eq!(c.get(FREE, "Test:Q").as_deref(), Some(&[][..]));
        assert_eq!(c.get(FREE + 1, "Test:P").as_deref(), Some(&b"Test:P"[..]));
    }

    #[test]
    fn a_container_of_another_version_is_refused() {
        let mut file = standard(true).finish();
        let version = file.len() - LABEL_SIZE + 12;
        assert!(Container::open(&file).is_ok());
        for bytes in [[1, 0], [3, 0], [0, 3], [2, 2]] {
            file[version..version + 2].copy_from_slice(&bytes);
            assert!(Container::open(&file).err().is_some_and(|e| e.contains("container version")));
        }
    }
}
