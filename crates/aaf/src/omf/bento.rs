//! The Bento container (Apple, *Bento Specification* revision 1.0d5), the storage layer of OMF
//! Interchange 2.0 files.
//!
//! A Bento container is a heap of value bytes, a table of contents (TOC) describing every value of
//! every object, and a fixed-size label at the very end of the file that locates the TOC:
//!
//! ```text
//! label (24 bytes, big-endian): magic A4 'C' 'M' A5 'H' 'd' 'r' D7, u16 flags, u16 buffer size
//!                               (KiB), u16 major version (1), u16 minor version (0),
//!                               u32 TOC offset, u32 TOC size
//! ```
//!
//! Every value belongs to an (object id, property id, type id) triple. Properties and types are
//! themselves objects carrying a global name (`"OMFI:CPNT:Length"`, `"omfi:Length32"`). The TOC
//! is a stream of one-byte operations, each followed by its operands (big-endian):
//!
//! | op | operands | meaning |
//! |---|---|---|
//! | 1 NewObject | u32 id | following entries belong to this object |
//! | 2 NewProperty | u32 id | … to this property |
//! | 3 NewType | u32 id | starts a new value of this type |
//! | 4 ExplicitGen | u32 | generation of the value |
//! | 5 Offset4Len4 | u32 offset, u32 length | a value segment in the file |
//! | 6 ContdOffset4Len4 | u32 offset, u32 length | a continuation segment |
//! | 7 Offset8Len4 / 8 Contd… | u64 offset, u32 length | segments beyond 4 GiB |
//! | 9–13 Immediate0–4 | 4 bytes | a value of 0–4 bytes stored in the TOC |
//! | 14 ContdImmediate4 | 4 bytes | continuation |
//! | 15 ReferenceListID | u32 id | the object holding this value's reference list |
//! | 24 EndOfBufr | — | skip to the end of the current TOC buffer |
//! | 0xFF Padding | — | ignored |
//!
//! Object references (OMF's `omfi:ObjRef`) are 4-byte keys resolved through the referencing
//! object's reference list (standard property 22: pairs of u32 key, u32 object id). FilmCraft
//! uses the referenced object's id as the key.

use std::collections::{BTreeMap, HashMap};

/// The eight-byte magic number that opens a Bento container.
pub const MAGIC: [u8; 8] = [0xA4, b'C', b'M', 0xA5, b'H', b'd', b'r', 0xD7];
/// The size in bytes of one label in the container table.
pub const LABEL_SIZE: usize = 24;

// standard object ids
const TOC_OBJECT: u32 = 1;
const TOC_SEED: u32 = 2;
const TOC_MIN_SEED: u32 = 3;
const TOC_TYPE: u32 = 19;
const TYPE_7BIT_ASCII: u32 = 21;
pub(crate) const OBJ_REFERENCES: u32 = 22;
const GLOBAL_TYPE_NAME: u32 = 23;
const GLOBAL_PROP_NAME: u32 = 24;
const MIN_USER_ID: u32 = 100;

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

const TOC_BUFFER_KIB: u16 = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Seg {
    Imm(Vec<u8>),
    At(u64, u32),
}

/// Bento values are metadata, not essence payloads. Limit reassembled segments so repeated
/// references cannot amplify a small OMF into an enormous allocation.
const MAX_VALUE_BYTES: usize = 16 << 20;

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
    /// (object, property, type, segments)
    entries: Vec<(u32, u32, u32, Vec<Seg>)>,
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
        self.entries.push((id, kind, TYPE_7BIT_ASCII, vec![seg]));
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

    /// Set a value of `obj` (values of more than 4 GiB are not supported by OMF).
    pub fn set(&mut self, obj: u32, property: &str, ty: &str, value: &[u8]) {
        let p = self.property(property);
        let t = self.type_id(ty);
        let seg = self.store(value);
        self.entries.push((obj, p, t, vec![seg]));
    }

    /// The reference list of `obj` (keys are object ids).
    pub fn set_references(&mut self, obj: u32, targets: &[u32]) {
        let mut v = Vec::with_capacity(targets.len() * 8);
        for t in targets {
            v.extend_from_slice(&t.to_be_bytes());
            v.extend_from_slice(&t.to_be_bytes());
        }
        let seg = self.store(&v);
        self.entries.push((obj, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![seg]));
    }

    /// Gives `obj` every value of `from`. Values of more than 4 bytes are stored once in the file for
    /// both; shorter ones are in the TOC entry of each.
    #[cfg(test)]
    pub(crate) fn share_values(&mut self, obj: u32, from: u32) {
        let shared: Vec<_> = self.entries.iter().filter(|e| e.0 == from).map(|(_, p, t, segs)| (obj, *p, *t, segs.clone())).collect();
        self.entries.extend(shared);
    }

    /// Finishes the container and returns its bytes.
    pub fn finish(mut self) -> Vec<u8> {
        let seed = self.next;
        self.entries.push((TOC_OBJECT, TOC_SEED, TOC_TYPE, vec![Seg::Imm(seed.to_be_bytes().to_vec())]));
        self.entries.push((TOC_OBJECT, TOC_MIN_SEED, TOC_TYPE, vec![Seg::Imm(MIN_USER_ID.to_be_bytes().to_vec())]));
        self.entries.sort_by_key(|e| (e.0, e.1, e.2));
        let mut toc = Vec::new();
        let (mut cur_obj, mut cur_prop) = (u32::MAX, u32::MAX);
        for (obj, prop, ty, segs) in &self.entries {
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
            for (i, s) in segs.iter().enumerate() {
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
        label.extend_from_slice(&TOC_BUFFER_KIB.to_be_bytes());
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
}

/// A parsed Bento container.
pub struct Container<'a> {
    data: &'a [u8],
    pub(crate) objects: BTreeMap<u32, Vec<Prop>>,
    names: HashMap<u32, String>,
    by_name: HashMap<String, u32>,
    /// The reference list of each object that has one: reference key to object id.
    references: HashMap<u32, HashMap<u32, u32>>,
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

/// Whether `b` ends with a Bento label.
pub fn sniff(b: &[u8]) -> bool {
    b.len() >= LABEL_SIZE && b[b.len() - LABEL_SIZE..b.len() - LABEL_SIZE + 8] == MAGIC
}

impl<'a> Container<'a> {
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
        if !sniff(data) {
            return Err("no Bento label at the end of the file".into());
        }
        let l = &data[data.len() - LABEL_SIZE..];
        let buf = (u16::from_be_bytes([l[10], l[11]]) as usize).max(1) * 1024;
        let toc_at = be32(l, 16).unwrap_or(0) as usize;
        let toc_len = be32(l, 20).unwrap_or(0) as usize;
        let toc = data.get(toc_at..toc_at.checked_add(toc_len).ok_or("bad TOC size")?).ok_or("the TOC lies outside the file")?;
        let mut c = Container { data, objects: BTreeMap::new(), names: HashMap::new(), by_name: HashMap::new(), references: HashMap::new() };
        let (mut obj, mut prop) = (0u32, 0u32);
        let mut i = 0;
        while i < toc.len() {
            let op = toc[i];
            i += 1;
            let need = |n: usize| -> Result<&[u8], String> { toc.get(i..i + n).ok_or_else(|| "truncated TOC".to_string()) };
            match op {
                OP_NEW_OBJECT => {
                    obj = be32(need(4)?, 0).unwrap_or(0);
                    i += 4;
                }
                OP_NEW_PROPERTY => {
                    prop = be32(need(4)?, 0).unwrap_or(0);
                    i += 4;
                }
                OP_NEW_TYPE => {
                    let ty = be32(need(4)?, 0).unwrap_or(0);
                    i += 4;
                    c.objects.entry(obj).or_default().push(Prop { prop, ty, segs: Vec::new() });
                }
                OP_EXPLICIT_GEN | OP_REFERENCE_LIST_ID => {
                    need(4)?;
                    i += 4;
                }
                OP_OFFSET4_LEN4 | OP_CONTD_OFFSET4_LEN4 => {
                    let b = need(8)?;
                    let seg = Seg::At(be32(b, 0).unwrap_or(0) as u64, be32(b, 4).unwrap_or(0));
                    i += 8;
                    c.push_seg(obj, seg)?;
                }
                OP_OFFSET8_LEN4 | OP_CONTD_OFFSET8_LEN4 => {
                    let b = need(12)?;
                    let off = u64::from_be_bytes(b[..8].try_into().map_err(|_| "truncated TOC")?);
                    let seg = Seg::At(off, be32(b, 8).unwrap_or(0));
                    i += 12;
                    c.push_seg(obj, seg)?;
                }
                x @ (OP_IMMEDIATE0..=OP_IMMEDIATE4 | OP_CONTD_IMMEDIATE4) => {
                    let b = need(4)?;
                    let n = if x == OP_CONTD_IMMEDIATE4 { 4 } else { (x - OP_IMMEDIATE0) as usize };
                    let seg = Seg::Imm(b[..n].to_vec());
                    i += 4;
                    c.push_seg(obj, seg)?;
                }
                OP_END_OF_BUFFER => {
                    // the rest of this TOC buffer is unused
                    i = (i - 1) / buf * buf + buf;
                }
                OP_PADDING | 0 => {}
                other => return Err(format!("unknown TOC operation {other}")),
            }
        }
        // global names
        let ids: Vec<u32> = c.objects.keys().copied().collect();
        let mut name_bytes = 0usize;
        for id in ids {
            let name = c.objects[&id].iter().find(|p| p.prop == GLOBAL_PROP_NAME || p.prop == GLOBAL_TYPE_NAME).and_then(|p| c.value(p).ok());
            if let Some(n) = name {
                name_bytes = name_bytes.saturating_add(n.len());
                if name_bytes > MAX_NAME_BYTES {
                    return Err("Bento global names exceed the name budget".into());
                }
                let s = String::from_utf8_lossy(&n).trim_end_matches('\0').to_string();
                c.by_name.insert(s.clone(), id);
                c.names.insert(id, s);
            }
        }
        c.references = c.read_references()?;
        Ok(c)
    }

    /// The reference list of every object, each read once. A list that lies outside the file is left
    /// out, so its keys resolve to themselves.
    fn read_references(&self) -> Result<HashMap<u32, HashMap<u32, u32>>, String> {
        let mut left = self.data.len().saturating_add(EXTRA_REFERENCE_BYTES);
        let mut lists = HashMap::new();
        for (&obj, props) in &self.objects {
            let Some(p) = props.iter().find(|p| p.prop == OBJ_REFERENCES) else { continue };
            let Ok(segs) = p.segs.iter().map(|s| self.segment(s)).collect::<Result<Vec<&[u8]>, String>>() else { continue };
            let bytes = segs.iter().fold(0usize, |total, s| total.saturating_add(s.len()));
            left = left.checked_sub(bytes).ok_or("Bento reference lists exceed the reference budget")?;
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
                    list.entry(u32::from_be_bytes([k0, k1, k2, k3])).or_insert(u32::from_be_bytes([i0, i1, i2, i3]));
                    filled = 0;
                }
            }
            lists.insert(obj, list);
        }
        Ok(lists)
    }

    /// The bytes of one value segment, in place.
    fn segment<'s>(&'s self, s: &'s Seg) -> Result<&'s [u8], String> {
        let bytes: &[u8] = match s {
            Seg::Imm(b) => b,
            Seg::At(off, len) => {
                let start = usize::try_from(*off).map_err(|_| "value offset too large")?;
                let end = start.checked_add(*len as usize).ok_or("bad value length")?;
                self.data.get(start..end).ok_or("a value lies outside the file")?
            }
        };
        #[cfg(test)]
        crate::growth_tests::count(bytes.len());
        Ok(bytes)
    }

    fn push_seg(&mut self, obj: u32, seg: Seg) -> Result<(), String> {
        let p = self.objects.get_mut(&obj).and_then(|v| v.last_mut()).ok_or("a value without a type in the TOC")?;
        if p.segs.len() > 1 << 20 {
            return Err("too many value segments".into());
        }
        p.segs.push(seg);
        Ok(())
    }

    /// The bytes of a value.
    pub(crate) fn value(&self, p: &Prop) -> Result<Vec<u8>, String> {
        let total = p.segs.iter().try_fold(0usize, |total, s| {
            let len = match s {
                Seg::Imm(b) => b.len(),
                Seg::At(_, len) => *len as usize,
            };
            total.checked_add(len).ok_or_else(|| "Bento value length overflows".to_string())
        })?;
        if total > MAX_VALUE_BYTES {
            return Err("Bento value exceeds the decoded-value budget".into());
        }
        let mut out = Vec::new();
        out.try_reserve_exact(total).map_err(|_| "cannot allocate Bento value")?;
        for s in &p.segs {
            out.extend_from_slice(self.segment(s)?);
        }
        Ok(out)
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

    /// The first value of property `name` of `obj`.
    pub fn get(&self, obj: u32, name: &str) -> Option<Vec<u8>> {
        let pid = self.id_of(name)?;
        let p = self.objects.get(&obj)?.iter().find(|p| p.prop == pid)?;
        self.value(p).ok()
    }

    /// Resolve an object reference key of `obj` through the reference list stored in its own
    /// property 22. A key that is not in the list, or an object without a readable list, gives the
    /// key itself. Lists that a value names by a ReferenceListID entry are not read.
    /// The first complete pair for a repeated key counts. Bytes after the last complete pair are ignored.
    pub fn resolve(&self, obj: u32, key: u32) -> u32 {
        self.references.get(&obj).and_then(|list| list.get(&key)).copied().unwrap_or(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_objects_cannot_name_themselves_with_one_shared_range() {
        let mut w = Writer::new();
        w.data = vec![b'a'; 1 << 20];
        let ids: Vec<u32> = (0..8).map(|_| w.new_object()).collect();
        for id in ids {
            w.entries.push((id, GLOBAL_PROP_NAME, TYPE_7BIT_ASCII, vec![Seg::At(0, 1 << 20)]));
        }
        let file = w.finish();
        assert!(Container::open(&file).err().is_some_and(|e| e.contains("name budget")));
    }

    #[test]
    fn repeated_segments_cannot_expand_a_value_past_its_budget() {
        let p = Prop { prop: 1, ty: 1, segs: vec![Seg::At(0, MAX_VALUE_BYTES as u32), Seg::Imm(vec![0])] };
        let c = Container { data: &[], objects: BTreeMap::new(), names: HashMap::new(), by_name: HashMap::new(), references: HashMap::new() };
        assert!(c.value(&p).unwrap_err().contains("budget"));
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
        w.entries.push((first, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![Seg::At(0, 1 << 20); 2]));
        let mut ids = vec![first];
        for len in [1 << 20; 15].into_iter().chain([last]) {
            let id = w.new_object();
            w.entries.push((id, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![Seg::At(0, len)]));
            ids.push(id);
        }
        let id = w.new_object();
        w.entries.push((id, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![Seg::At(1 << 30, 1 << 30)]));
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
        w.entries.push((id, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![Seg::At(0, n * 8)]));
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
        w.entries.push((id, OBJ_REFERENCES, TYPE_7BIT_ASCII, segs));
        w.entries.push((outside, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![Seg::At(0, 8), Seg::At(1 << 30, 8)]));
        w.entries.push((overflowing, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![Seg::At(u64::MAX, 8)]));
        w.set(without, "Test:Value", "test:Bytes", &[1]);
        let file = w.finish();
        let c = Container::open(&file).unwrap();
        assert_eq!([9, 3, 5].map(|key| c.resolve(id, key)), [500, 600, 5]);
        // lists outside the file, an object without a list and an unknown object give the key itself
        assert_eq!([outside, overflowing, without, 9999].map(|obj| c.resolve(obj, 9)), [9; 4]);
    }
}
