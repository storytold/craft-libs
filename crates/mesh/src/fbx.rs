//! FBX 6.x and 7.x scenes, binary and ASCII.
//!
//! Written from public descriptions of the format (the binary node-record layout, the ASCII
//! syntax, and the scene objects of the Autodesk FBX SDK documentation): no importer source was
//! read.
//!
//! - **Binary**: the `Kaydara FBX Binary` header and version, node records with 32-bit (before
//!   7.5) or 64-bit offsets, every property type (`Y C I F D L S R` and the `f d l i b` arrays,
//!   zlib-compressed or not). Object names `Name\0\x01Class` become `Class::Name` as in ASCII.
//!   The compressed arrays of a top-level record are inflated together, on several threads when
//!   they are large enough (one after another in the web build).
//! - **ASCII**: `Key: value, value { children }` with `;` comments and `*N { a: … }` arrays.
//! - **Scene**: `Geometry` meshes (`Vertices`, `PolygonVertexIndex` polygons kept whole, the
//!   first `LayerElementNormal` and `LayerElementMaterial` with every mapping and reference mode,
//!   and UV layers that share one corner index), `Model` nodes with the SDK transform (translation, rotation offset and
//!   pivot, pre/post rotation, Euler rotation in its order, scaling offset and pivot, scaling)
//!   and geometric transforms (a child node named `<model> geometry`), `Material` (Lambert/Phong
//!   mapped onto metallic-roughness), `Texture` and `Video` (embedded or named image files),
//!   joined by `Connections`.
//! - **6.x**: a `Model` holds its own mesh, properties are `Properties60`, and `Connect` lines
//!   name objects by `Class::Name` instead of by id. Geometry, transforms, the hierarchy and
//!   materials are read; 6.x textures (which connect to Models, not Materials) are not.
//!
//! [`read`] gives the [`Scene`]. [`read_document`] gives the record tree itself
//! ([`Document`]), for callers that need what the scene does not carry;
//! [`write_binary`] exports static polygon meshes as binary FBX 7.4.
//! [`Document::axes_to_y_up`] and [`Document::unit_scale`] are the file's `GlobalSettings`, which
//! the scene leaves alone like every reader here: positions stay in the file's axes and units.
//!
//! A layer element is kept as a pool: each corner indexes the `Normals` and `UV` arrays as the
//! element's mapping and reference modes say, and a corner whose index is outside the array has
//! no normal or UV. UVs are flipped to v down. A `Model` is a node; Models that instance one
//! geometry with the same materials share one mesh. A material slot of a geometry is a
//! [`Part`]. A polygon of fewer than three corners, or one that names a vertex that is not
//! there, is left out and counted in a warning.
//!
//! **Images.** A `Texture` whose `Video` embeds its content gives an [`Image`] with `data`.
//! Otherwise the resolver is asked for `RelativeFilename`, then `FileName` (each with `\` as
//! `/`, as written and then by its last component), because only the file knows both names; what
//! it supplies is the image's `data`, and a texture it declines is an image with only its `uri`.
//! Textures that end at one embedded `Video` or one supplied file share one image. Every file
//! name is listed in [`Scene::external`]. The names come from the file: a resolver must not trust
//! them as paths.
//!
//! Not read: FBX 5 and older, animation stacks, skin deformers, blend shapes, lights, NURBS and patches.
//!
//! [`Limits::max_data_bytes`] is the budget the reader charges for one file: its parsed values,
//! the meshes built from them and the image bytes. A binary file is charged 8 bytes per array
//! element whatever its type in the file; its scalar, string and raw values are not counted. An
//! ASCII file is charged `size_of::<Prop>()` for every value, each array element included, plus
//! the bytes of its strings. Neither form is charged for record names or for the overhead of
//! records and their containers, so the reader keeps those even with a budget of 0.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use crate::{
    AlphaMode, Camera, Corner, IDENTITY, Image, Limits, Mat4, Material, Mesh, NONE, Node, Part, Projection, Resolver, Result, Scene, TextureRef,
    base64_decode, count_warning, malformed, mat_mul, srgb_to_linear, too_large,
};

/// Bounded ZIP packages containing an FBX and its texture files.
pub mod package;
mod write;

pub use write::write_binary;

const KIND: &str = "FBX";

/// The binary file's magic (`Kaydara FBX Binary`, two spaces, NUL, 0x1A, 0x00).
pub const BINARY_MAGIC: &[u8] = b"Kaydara FBX Binary  \0\x1a\0";
/// Deepest record nesting accepted (real files nest well under 10 levels).
pub const MAX_DEPTH: usize = 64;
/// Largest decoded array accepted, in bytes as the file stores it.
pub const MAX_ARRAY_BYTES: usize = 1 << 30;
/// Compressed bytes in the arrays of one top-level record from which they are inflated on
/// several threads, when the record has two or more compressed arrays; below it the threads cost
/// more than they save.
const PARALLEL_INFLATE_BYTES: usize = 1 << 16;

/// What is left of the memory one file may keep.
struct Budget {
    left: Cell<usize>,
    limit: usize,
}

impl Budget {
    fn new(bytes: usize) -> Budget {
        Budget { left: Cell::new(bytes), limit: bytes }
    }

    /// Take `bytes` (None: a size that overflowed) from the budget, or fail before anything that
    /// large is allocated.
    fn take(&self, bytes: Option<usize>, what: &str) -> Result<()> {
        let left = self.left.get();
        match bytes.filter(|b| *b <= left) {
            Some(b) => {
                self.left.set(left - b);
                Ok(())
            }
            None => Err(too_large(KIND, format!("{what} would take the file past its memory limit of {} bytes", self.limit))),
        }
    }
}

/// Bytes the values under `records` keep. Used for ASCII files, which hold array elements as one
/// [`Prop`] each.
#[cfg(test)]
pub(crate) fn value_bytes(records: &[Record]) -> Option<usize> {
    records.iter().try_fold(0usize, |acc, n| {
        let own = n.props.iter().try_fold(0usize, |a, p| {
            let extra = match p {
                Prop::Ints(v) => v.len().checked_mul(8)?,
                Prop::Floats(v) => v.len().checked_mul(8)?,
                Prop::Str(v) => v.len(),
                Prop::Bytes(v) => v.len(),
                Prop::Int(_) | Prop::Float(_) => 0,
            };
            a.checked_add(std::mem::size_of::<Prop>())?.checked_add(extra)
        })?;
        acc.checked_add(own)?.checked_add(value_bytes(&n.children)?)
    })
}

/// Bytes a mesh keeps.
pub(crate) fn mesh_bytes(m: &Mesh) -> Option<usize> {
    let uvs = m.uv_sets.iter().try_fold(0usize, |a, s| a.checked_add(uv_pool_bytes(s.len())?))?;
    let pools = m
        .positions
        .len()
        .checked_mul(24)?
        .checked_add(m.normals.len().checked_mul(24)?)?
        .checked_add(uvs)?
        .checked_add(m.colors.len().checked_mul(16)?)?;
    m.parts.iter().try_fold(pools, |a, p| a.checked_add(p.corners.len().checked_mul(12)?)?.checked_add(p.face_sizes.len().checked_mul(4)?))
}

fn uv_pool_bytes(entries: usize) -> Option<usize> {
    entries.checked_mul(std::mem::size_of::<[f32; 2]>())?.checked_add(std::mem::size_of::<Vec<[f32; 2]>>())
}

/// One property value of a record.
#[derive(Clone, Debug, PartialEq)]
pub enum Prop {
    Int(i64),
    Float(f64),
    Str(String),
    Bytes(Vec<u8>),
    Ints(Vec<i64>),
    Floats(Vec<f64>),
}

impl Prop {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Prop::Int(i) => Some(*i as f64),
            Prop::Float(f) => Some(*f),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Prop::Int(i) => Some(*i),
            Prop::Float(f) if f.is_finite() => Some(*f as i64),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Prop::Str(s) => Some(s),
            _ => None,
        }
    }
}

/// A record of the FBX document tree (the same for binary and ASCII files).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub name: String,
    pub props: Vec<Prop>,
    pub children: Vec<Record>,
}

impl Record {
    pub fn child(&self, name: &str) -> Option<&Record> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Record> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    fn str_at(&self, i: usize) -> Option<&str> {
        self.props.get(i).and_then(Prop::as_str)
    }

    /// The first string property: an object's `Class::Name`.
    fn first_str(&self) -> Option<&str> {
        self.props.iter().find_map(Prop::as_str)
    }

    /// The record's array as floats: a binary array property, an ASCII `a:` child, or the plain
    /// value list.
    pub fn floats(&self) -> Vec<f64> {
        if let Some(a) = self.child("a") {
            return a.floats();
        }
        let mut out = vec![];
        for p in &self.props {
            match p {
                Prop::Floats(v) => out.extend_from_slice(v),
                Prop::Ints(v) => out.extend(v.iter().map(|i| *i as f64)),
                Prop::Int(i) => out.push(*i as f64),
                Prop::Float(f) => out.push(*f),
                _ => {}
            }
        }
        out
    }

    /// [`Record::floats`], borrowed when the record holds just one float array (a binary file).
    fn floats_ref(&self) -> Cow<'_, [f64]> {
        match &self.props[..] {
            [Prop::Floats(v)] if self.children.is_empty() => Cow::Borrowed(v),
            _ => Cow::Owned(self.floats()),
        }
    }

    /// [`Record::ints`], borrowed when the record holds just one integer array (a binary file).
    fn ints_ref(&self) -> Cow<'_, [i64]> {
        match &self.props[..] {
            [Prop::Ints(v)] if self.children.is_empty() => Cow::Borrowed(v),
            _ => Cow::Owned(self.ints()),
        }
    }

    /// The record's array as integers (see [`Record::floats`]).
    pub fn ints(&self) -> Vec<i64> {
        if let Some(a) = self.child("a") {
            return a.ints();
        }
        let mut out = vec![];
        for p in &self.props {
            match p {
                Prop::Ints(v) => out.extend_from_slice(v),
                Prop::Floats(v) => out.extend(v.iter().filter(|f| f.is_finite()).map(|f| *f as i64)),
                p => out.extend(p.as_i64()),
            }
        }
        out
    }
}

/// An FBX file as its tree of records.
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    /// The file version (7400 is FBX 7.4, 6100 is FBX 6.1); 0 when an ASCII file does not say.
    pub version: u32,
    /// The top-level records (`FBXHeaderExtension`, `GlobalSettings`, `Objects`, `Connections`, …).
    pub records: Vec<Record>,
    /// What the records left of `Limits::max_data_bytes`.
    left: usize,
}

/// Is this a binary FBX file? Anything else is read as ASCII.
pub fn is_binary(bytes: &[u8]) -> bool {
    bytes.starts_with(BINARY_MAGIC)
}

/// Read an FBX file (binary or ASCII) into its records.
pub fn read_document(bytes: &[u8], limits: &Limits) -> Result<Document> {
    read_document_impl(bytes, limits, false, PARALLEL_INFLATE_BYTES)
}

/// Read records strictly, checking ASCII delimiters and the binary closing record.
pub fn read_document_strict(bytes: &[u8], limits: &Limits) -> Result<Document> {
    read_document_impl(bytes, limits, true, PARALLEL_INFLATE_BYTES)
}

/// `parallel_from`: the compressed bytes in one top-level record's arrays from which they are
/// inflated on several threads.
pub(crate) fn read_document_impl(bytes: &[u8], limits: &Limits, strict: bool, parallel_from: usize) -> Result<Document> {
    let budget = Budget::new(limits.max_data_bytes);
    let (version, records) = if is_binary(bytes) {
        read_binary(bytes, &budget, strict, parallel_from)?
    } else {
        let text = match std::str::from_utf8(bytes) {
            Ok(text) => std::borrow::Cow::Borrowed(text),
            Err(_) => {
                if bytes.len() > limits.max_data_bytes {
                    return Err(too_large(KIND, "invalid UTF-8 text exceeds the memory limit"));
                }
                String::from_utf8_lossy(bytes)
            }
        };
        read_ascii(&text, &budget, strict)?
    };
    Ok(Document { version, records, left: budget.left.get() })
}

/// Read an FBX file into a scene. `resolve` is asked for texture image files (see the module
/// documentation).
pub fn read(bytes: &[u8], limits: &Limits, resolve: Resolver) -> Result<Scene> {
    read_document(bytes, limits)?.scene(limits, resolve)
}

// ---------------------------------------------------------------------------------------------
// Binary

struct Bin<'a, 'j> {
    d: &'a [u8],
    /// 64-bit record offsets (version 7500 and later).
    wide: bool,
    budget: &'a Budget,
    records_budget: &'a Budget,
    deferred: &'j Deferred<'a>,
}

/// The compressed arrays of the top-level record being read. They are inflated once the record
/// is read ([`inflate_deferred`]), so that they can be inflated together on several threads.
#[derive(Default)]
struct Deferred<'a> {
    arrays: RefCell<Vec<Packed<'a>>>,
    /// Properties read so far in the record: the place of the next one.
    props: Cell<usize>,
}

/// A zlib-compressed array property, until it is inflated.
struct Packed<'a> {
    /// The property's place in the record ([`Deferred::props`]).
    at: usize,
    /// The array type (`f d l i b`).
    t: u8,
    /// Its bytes once inflated.
    want: usize,
    data: &'a [u8],
    /// What the budget had left after this array was charged.
    left: usize,
}

impl Packed<'_> {
    /// The size of the raw buffer the array is inflated into. A stream with more than `want`
    /// bytes fails (`BufError`). Deflate expands at most 1032 times, so a short stream declaring
    /// a large array does not reserve its declared size. An empty array still gets one byte of
    /// room: given no room, zlib-rs inflates into a one-byte scratch buffer and returns Ok and
    /// nothing for a stream of one byte.
    fn room(&self) -> usize {
        self.want.min(self.data.len().saturating_mul(1032)).max(1)
    }

    fn inflate(&self) -> Result<Prop> {
        let mut inflated = vec![0u8; self.room()];
        let (raw, mut status) = zlib_rs::decompress_slice(&mut inflated, self.data, zlib_rs::InflateConfig::default());
        if raw.len() > self.want {
            status = zlib_rs::ReturnCode::BufError;
        }
        if status != zlib_rs::ReturnCode::Ok {
            return Err(malformed(KIND, format!("array zlib: {status:?}")));
        }
        Ok(array(self.t, raw.get(..self.want).ok_or_else(|| malformed(KIND, "array shorter than its length"))?))
    }
}

/// The elements of an array of type `t` (`f d l i b`) from its bytes, widened to f64/i64.
fn array(t: u8, raw: &[u8]) -> Prop {
    let (c4, c8) = (raw.as_chunks::<4>().0, raw.as_chunks::<8>().0);
    match t {
        b'f' => Prop::Floats(c4.iter().map(|c| f64::from(f32::from_le_bytes(*c))).collect()),
        b'd' => Prop::Floats(c8.iter().map(|c| f64::from_le_bytes(*c)).collect()),
        b'l' => Prop::Ints(c8.iter().map(|c| i64::from_le_bytes(*c)).collect()),
        b'i' => Prop::Ints(c4.iter().map(|c| i64::from(i32::from_le_bytes(*c))).collect()),
        _ => Prop::Ints(raw.iter().map(|b| i64::from(*b != 0)).collect()),
    }
}

/// Inflate every array, on several threads when there are two or more, they are `parallel_from`
/// compressed bytes or more, and the raw buffers of all of them fit in `left` (the budget that is
/// left, because every thread holds its raw buffer while the others run); a single array is
/// inflated on this thread. The values keep the arrays' order. Inflating stops at a failing array;
/// the error is the first by order, with the array's index.
fn inflate_all(arrays: &[Packed<'_>], parallel_from: usize, left: usize) -> std::result::Result<Vec<Prop>, (usize, crate::Error)> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let raw = arrays.iter().fold(0usize, |sum, a| sum.saturating_add(a.room()));
        if arrays.len() > 1 && arrays.iter().map(|a| a.data.len()).sum::<usize>() >= parallel_from && raw <= left {
            // The lowest index that failed so far; a later array is not inflated. An array before
            // it still is, so the first failure by order is always found.
            let failed = AtomicUsize::new(usize::MAX);
            let results: Vec<Option<Result<Prop>>> = arrays
                .par_iter()
                .enumerate()
                .map(|(i, a)| {
                    if failed.load(Ordering::Relaxed) < i {
                        return None;
                    }
                    let value = a.inflate();
                    if value.is_err() {
                        failed.fetch_min(i, Ordering::Relaxed);
                    }
                    Some(value)
                })
                .collect();
            let mut values = Vec::with_capacity(arrays.len());
            for (i, value) in results.into_iter().enumerate() {
                match value {
                    Some(Ok(value)) => values.push(value),
                    Some(Err(e)) => return Err((i, e)),
                    // Skipped only after a failure at a lower index, which is found first.
                    None => break,
                }
            }
            return Ok(values);
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (parallel_from, left);
    let mut values = Vec::with_capacity(arrays.len());
    for (i, a) in arrays.iter().enumerate() {
        values.push(a.inflate().map_err(|e| (i, e))?);
    }
    Ok(values)
}

/// Inflate the compressed arrays of the top-level record just read (`read`) and put them in
/// their places. The result is what inflating each array where it was read gives: the first
/// array that fails is the error, also when reading failed later in the record, and the budget is
/// left as it was when that array was read.
fn inflate_deferred(read: Result<Option<Record>>, deferred: &Deferred<'_>, budget: &Budget, parallel_from: usize) -> Result<Option<Record>> {
    let arrays = deferred.arrays.take();
    deferred.props.set(0);
    if arrays.is_empty() {
        return read;
    }
    let mut record = match read {
        Ok(Some(record)) => record,
        Ok(None) => return Ok(None),
        Err(e) => {
            for a in &arrays {
                if let Err(first) = a.inflate() {
                    budget.left.set(a.left);
                    return Err(first);
                }
            }
            return Err(e);
        }
    };
    let values = match inflate_all(&arrays, parallel_from, budget.left.get()) {
        Ok(values) => values,
        Err((i, e)) => {
            budget.left.set(arrays[i].left);
            return Err(e);
        }
    };
    let values: Vec<(usize, Prop)> = arrays.iter().map(|a| a.at).zip(values).collect();
    put_arrays(&mut record, &mut 0, &mut values.into_iter().peekable());
    Ok(Some(record))
}

/// Put inflated arrays in their places; `at` counts the properties in the order they were read.
fn put_arrays(record: &mut Record, at: &mut usize, values: &mut std::iter::Peekable<std::vec::IntoIter<(usize, Prop)>>) {
    for p in &mut record.props {
        if let Some((_, value)) = values.next_if(|(i, _)| *i == *at) {
            *p = value;
        }
        *at += 1;
    }
    for c in &mut record.children {
        put_arrays(c, at, values);
    }
}

impl<'a> Bin<'a, '_> {
    fn take(&self, pos: &mut usize, n: usize) -> Result<&'a [u8]> {
        let end = pos.checked_add(n).ok_or_else(|| malformed(KIND, "offset overflow"))?;
        let d: &'a [u8] = self.d;
        let s = d.get(*pos..end).ok_or_else(|| malformed(KIND, format!("truncated at byte {pos}")))?;
        *pos = end;
        Ok(s)
    }

    fn arr<const N: usize>(&self, pos: &mut usize) -> Result<[u8; N]> {
        let mut a = [0u8; N];
        a.copy_from_slice(self.take(pos, N)?);
        Ok(a)
    }

    fn u32(&self, pos: &mut usize) -> Result<u32> {
        Ok(u32::from_le_bytes(self.arr(pos)?))
    }

    fn offset(&self, pos: &mut usize) -> Result<u64> {
        if self.wide { Ok(u64::from_le_bytes(self.arr(pos)?)) } else { Ok(u64::from(self.u32(pos)?)) }
    }

    fn to_usize(v: u64) -> Result<usize> {
        usize::try_from(v).map_err(|_| malformed(KIND, "offset out of range"))
    }

    /// Records until `end` or a null record.
    fn list(&self, pos: &mut usize, end: usize, depth: usize) -> Result<Vec<Record>> {
        if depth > MAX_DEPTH {
            return Err(too_large(KIND, "records nested too deeply"));
        }
        let mut out = vec![];
        while *pos < end {
            match self.record(pos, end, depth)? {
                Some(n) => out.push(n),
                None => break,
            }
        }
        Ok(out)
    }

    /// One record ending within `limit` (the enclosing record's end); `None` for the null record
    /// that closes a list.
    fn record(&self, pos: &mut usize, limit: usize, depth: usize) -> Result<Option<Record>> {
        let start = *pos;
        let end = Self::to_usize(self.offset(pos)?)?;
        let nprops = self.offset(pos)?;
        let plen = Self::to_usize(self.offset(pos)?)?;
        let nlen = usize::from(self.arr::<1>(pos)?[0]);
        if end == 0 && nprops == 0 && plen == 0 && nlen == 0 {
            return Ok(None);
        }
        // A child reaching past its parent would be parsed again once the parent's end is
        // restored.
        if end <= start || end > limit.min(self.d.len()) {
            return Err(malformed(KIND, format!("bad record end {end} at byte {start}")));
        }
        // Bound record and property-vector allocations before copying names or reserving storage.
        self.records_budget.take(std::mem::size_of::<Record>().checked_add(nlen.saturating_mul(3)), "its records")?;
        let name = String::from_utf8_lossy(self.take(pos, nlen)?).into_owned();
        let pstart = *pos;
        let pend =
            pstart.checked_add(plen).filter(|e| *e <= end).ok_or_else(|| malformed(KIND, format!("`{name}`: property list past the record")))?;
        // Every property is at least one byte, so a count above the list length is corrupt.
        if nprops > plen as u64 {
            return Err(malformed(KIND, format!("`{name}`: {nprops} properties in {plen} bytes")));
        }
        let count = usize::try_from(nprops).map_err(|_| too_large(KIND, "too many properties"))?;
        self.records_budget.take(count.checked_mul(std::mem::size_of::<Prop>()), "its properties")?;
        let mut props = Vec::with_capacity(count);
        for _ in 0..nprops {
            props.push(self.prop(pos, pend)?);
        }
        *pos = pend;
        let children = if *pos < end { self.list(pos, end, depth + 1)? } else { vec![] };
        *pos = end;
        Ok(Some(Record { name, props, children }))
    }

    fn prop(&self, pos: &mut usize, pend: usize) -> Result<Prop> {
        let sub = Bin {
            d: self.d.get(..pend).ok_or_else(|| malformed(KIND, "truncated property"))?,
            wide: self.wide,
            budget: self.budget,
            records_budget: self.records_budget,
            deferred: self.deferred,
        };
        let at = self.deferred.props.get();
        self.deferred.props.set(at + 1);
        let t = sub.arr::<1>(pos)?[0];
        Ok(match t {
            b'Y' => Prop::Int(i64::from(i16::from_le_bytes(sub.arr(pos)?))),
            b'C' => Prop::Int(i64::from(sub.arr::<1>(pos)?[0] != 0)),
            b'I' => Prop::Int(i64::from(i32::from_le_bytes(sub.arr(pos)?))),
            b'L' => Prop::Int(i64::from_le_bytes(sub.arr(pos)?)),
            b'F' => Prop::Float(f64::from(f32::from_le_bytes(sub.arr(pos)?))),
            b'D' => Prop::Float(f64::from_le_bytes(sub.arr(pos)?)),
            b'S' => {
                let n = sub.u32(pos)? as usize;
                sub.budget.take(n.checked_mul(3), "a string")?;
                Prop::Str(object_name(sub.take(pos, n)?))
            }
            b'R' => {
                let n = sub.u32(pos)? as usize;
                sub.budget.take(Some(n), "binary data")?;
                Prop::Bytes(sub.take(pos, n)?.to_vec())
            }
            b'f' | b'd' | b'l' | b'i' | b'b' => {
                let len = sub.u32(pos)? as usize;
                let enc = sub.u32(pos)?;
                let clen = sub.u32(pos)? as usize;
                let size = match t {
                    b'd' | b'l' => 8,
                    b'f' | b'i' => 4,
                    _ => 1,
                };
                let want = len.checked_mul(size).filter(|n| *n <= MAX_ARRAY_BYTES).ok_or_else(|| too_large(KIND, "array too large"))?;
                // Elements are kept as f64/i64 (booleans and 32-bit values widen), so the budget
                // is charged for what is kept, not for the bytes in the file.
                sub.budget.take(len.checked_mul(8), "an array")?;
                let data = sub.take(pos, clen)?;
                match enc {
                    0 => array(t, data.get(..want).ok_or_else(|| malformed(KIND, "array shorter than its length"))?),
                    1 => {
                        // Inflated with the record's other arrays once the record is read; the
                        // placeholder is replaced then.
                        let left = sub.budget.left.get();
                        sub.deferred.arrays.borrow_mut().push(Packed { at, t, want, data, left });
                        Prop::Ints(vec![])
                    }
                    e => return Err(malformed(KIND, format!("unknown array encoding {e}"))),
                }
            }
            t => return Err(malformed(KIND, format!("unknown property type 0x{t:02x}"))),
        })
    }
}

/// Binary object names are `Name\0\x01Class`; ASCII writes `Class::Name`.
fn object_name(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    match s.split_once("\0\x01") {
        Some((name, class)) => format!("{class}::{name}"),
        None => s.into_owned(),
    }
}

fn read_binary(bytes: &[u8], budget: &Budget, strict: bool, parallel_from: usize) -> Result<(u32, Vec<Record>)> {
    let mut pos = BINARY_MAGIC.len();
    let records_budget = Budget::new(budget.limit);
    let deferred = Deferred::default();
    let version = Bin { d: bytes, wide: false, budget, records_budget: &records_budget, deferred: &deferred }.u32(&mut pos)?;
    let bin = Bin { d: bytes, wide: version >= 7500, budget, records_budget: &records_budget, deferred: &deferred };
    let mut records = vec![];
    let mut closed = false;
    while pos < bytes.len() {
        let read = bin.record(&mut pos, bytes.len(), 0);
        match inflate_deferred(read, &deferred, budget, parallel_from) {
            Ok(Some(n)) => records.push(n),
            Ok(None) => {
                closed = true;
                break;
            }
            // A damaged tail (footer, padding) after complete sections is ignored.
            Err(crate::Error::Malformed(_)) if !strict && records.iter().any(|n| n.name == "Objects") => break,
            Err(e) => return Err(e),
        }
    }
    if strict && !closed {
        return Err(malformed(KIND, "missing binary closing record"));
    }
    Ok((version, records))
}

// ---------------------------------------------------------------------------------------------
// ASCII

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tok<'a> {
    Key(&'a str),
    Value(&'a str, bool),
    Count,
    Comma,
    Open,
    Close,
}

/// Scan on demand so punctuation and ignored input cannot build an unbounded token vector.
struct Ascii<'a> {
    text: &'a str,
    pos: usize,
    lookahead: Option<Tok<'a>>,
    strict: bool,
    unterminated: bool,
}

impl<'a> Ascii<'a> {
    fn next_token(&mut self) -> Option<Tok<'a>> {
        loop {
            let rest = self.text.get(self.pos..)?;
            let c = rest.chars().next()?;
            if c.is_whitespace() {
                self.pos += c.len_utf8();
                continue;
            }
            if c == ';' {
                self.pos += rest.find('\n').map_or(rest.len(), |i| i + 1);
                continue;
            }
            match c {
                ',' | '{' | '}' => {
                    self.pos += 1;
                    return Some(match c {
                        ',' => Tok::Comma,
                        '{' => Tok::Open,
                        _ => Tok::Close,
                    });
                }
                '"' => {
                    let tail = rest.get(1..).unwrap_or("");
                    let end = tail.find('"').unwrap_or(tail.len());
                    self.unterminated |= end == tail.len();
                    self.pos += 1 + end + usize::from(end < tail.len());
                    return Some(Tok::Value(tail.get(..end).unwrap_or(""), true));
                }
                _ => {
                    let end = rest.find(|c: char| c.is_whitespace() || matches!(c, ',' | '{' | '}' | '"' | ';' | ':')).unwrap_or(rest.len());
                    let word = rest.get(..end).unwrap_or("");
                    self.pos += end;
                    if rest.as_bytes().get(end) == Some(&b':') {
                        self.pos += 1;
                        return Some(Tok::Key(word));
                    }
                    if word.starts_with('*') {
                        return Some(Tok::Count);
                    }
                    if !word.is_empty() {
                        return Some(Tok::Value(word, false));
                    }
                    // A stray `:` with no key.
                    self.pos += 1;
                }
            }
        }
    }

    fn peek(&mut self) -> Option<Tok<'a>> {
        if self.lookahead.is_none() {
            self.lookahead = self.next_token();
        }
        self.lookahead
    }

    fn take(&mut self) -> Option<Tok<'a>> {
        self.lookahead.take().or_else(|| self.next_token())
    }
}

fn ascii_list(scan: &mut Ascii<'_>, budget: &Budget, records_budget: &Budget, depth: usize) -> Result<Vec<Record>> {
    if depth > MAX_DEPTH {
        return Err(too_large(KIND, "records nested too deeply"));
    }
    let mut out = vec![];
    while let Some(t) = scan.take() {
        match t {
            Tok::Close if depth > 0 => return Ok(out),
            Tok::Close if scan.strict => return Err(malformed(KIND, "unbalanced closing brace")),
            Tok::Key(name) => {
                records_budget.take(std::mem::size_of::<Record>().checked_add(name.len()), "its records")?;
                let mut record = Record { name: name.to_string(), ..Record::default() };
                let mut needs_comma = false;
                loop {
                    match scan.peek() {
                        Some(Tok::Value(..) | Tok::Count) if scan.strict && needs_comma => break,
                        Some(Tok::Value(value, quoted)) => {
                            let number = if quoted {
                                None
                            } else {
                                value.parse::<i64>().ok().map(Prop::Int).or_else(|| value.parse::<f64>().ok().map(Prop::Float))
                            };
                            let size = std::mem::size_of::<Prop>().checked_add(if number.is_some() { 0 } else { value.len() });
                            // Charge before copying a string or growing the property vector.
                            budget.take(size, "its values")?;
                            record
                                .props
                                .push(number.unwrap_or_else(|| Prop::Str(if quoted { value.replace("&quot;", "\"") } else { value.to_string() })));
                        }
                        Some(Tok::Count) => {}
                        Some(Tok::Comma) => {
                            needs_comma = false;
                            scan.take();
                            continue;
                        }
                        _ => break,
                    }
                    needs_comma = true;
                    scan.take();
                }
                if scan.peek() == Some(Tok::Open) {
                    scan.take();
                    record.children = ascii_list(scan, budget, records_budget, depth + 1)?;
                }
                out.push(record);
            }
            _ if scan.strict => return Err(malformed(KIND, "expected a property name")),
            _ => {}
        }
    }
    if scan.strict && depth > 0 {
        return Err(malformed(KIND, "missing closing brace"));
    }
    Ok(out)
}

fn read_ascii(text: &str, budget: &Budget, strict: bool) -> Result<(u32, Vec<Record>)> {
    let mut scan = Ascii { text, pos: 0, lookahead: None, strict, unterminated: false };
    let records_budget = Budget::new(budget.limit);
    let records = ascii_list(&mut scan, budget, &records_budget, 0)?;
    if strict && scan.unterminated {
        return Err(malformed(KIND, "unterminated string"));
    }
    let version = records
        .iter()
        .find(|n| n.name == "FBXHeaderExtension")
        .and_then(|h| h.child("FBXVersion"))
        .and_then(|v| v.props.first())
        .and_then(Prop::as_i64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    Ok((version, records))
}

// ---------------------------------------------------------------------------------------------
// Scene

/// An object's properties by name (`Properties70`: `P: name, type, label, flags, values…`; 6.x
/// `Properties60`: `Property: name, type, flags, values…`).
struct Props<'a>(HashMap<&'a str, &'a Record>);

impl<'a> Props<'a> {
    fn of(record: &'a Record) -> Props<'a> {
        let mut m = HashMap::new();
        for (block, item) in [("Properties70", "P"), ("Properties60", "Property")] {
            for e in record.children_named(block).flat_map(|p| p.children_named(item)) {
                if let Some(name) = e.str_at(0) {
                    m.entry(name).or_insert(e);
                }
            }
        }
        Props(m)
    }

    /// The numbers after the name: the strings between (type, label, flags) are not numbers.
    fn values(&self, name: &str) -> Vec<f64> {
        self.0.get(name).map(|e| e.props.iter().skip(1).filter_map(Prop::as_f64).collect()).unwrap_or_default()
    }

    fn f(&self, name: &str) -> Option<f64> {
        self.values(name).first().copied().filter(|v| v.is_finite())
    }

    fn v3(&self, name: &str, default: [f64; 3]) -> [f64; 3] {
        match self.values(name).as_slice() {
            [x, y, z, ..] if x.is_finite() && y.is_finite() && z.is_finite() => [*x, *y, *z],
            _ => default,
        }
    }
}

fn translate(t: [f64; 3]) -> Mat4 {
    let mut m = IDENTITY;
    m[12] = t[0];
    m[13] = t[1];
    m[14] = t[2];
    m
}

fn scale(s: [f64; 3]) -> Mat4 {
    let mut m = IDENTITY;
    m[0] = s[0];
    m[5] = s[1];
    m[10] = s[2];
    m
}

/// A right-handed rotation of `deg` degrees about axis `k` (0 = X, 1 = Y, 2 = Z).
fn rotate(k: usize, deg: f64) -> Mat4 {
    let (s, c) = deg.to_radians().sin_cos();
    let (a, b) = ((k + 1) % 3, (k + 2) % 3);
    let mut m = IDENTITY;
    m[a * 4 + a] = c;
    m[b * 4 + a] = -s;
    m[a * 4 + b] = s;
    m[b * 4 + b] = c;
    m
}

fn transpose(m: &Mat4) -> Mat4 {
    let mut t = [0.0; 16];
    for (i, v) in t.iter_mut().enumerate() {
        *v = m[(i % 4) * 4 + i / 4];
    }
    t
}

/// The product of `ms`: the last applies first.
fn chain(ms: &[Mat4]) -> Mat4 {
    ms.iter().fold(IDENTITY, |a, b| mat_mul(&a, b))
}

/// An Euler rotation (degrees) in FBX rotation order (`eEulerXYZ` = 0 rotates about X first).
fn euler(d: [f64; 3], order: i64) -> Mat4 {
    let (x, y, z) = (rotate(0, d[0]), rotate(1, d[1]), rotate(2, d[2]));
    match order {
        1 => chain(&[y, z, x]),
        2 => chain(&[x, z, y]),
        3 => chain(&[z, x, y]),
        4 => chain(&[y, x, z]),
        5 => chain(&[x, y, z]),
        _ => chain(&[z, y, x]),
    }
}

/// A Model's local transform: `T · Roff · Rp · Rpre · R · Rpost⁻¹ · Rp⁻¹ · Soff · Sp · S · Sp⁻¹`.
fn model_local(p: &Props, apply_inactive_rotation: bool) -> Mat4 {
    let order = p.f("RotationOrder").map_or(0, |o| o as i64);
    let active = apply_inactive_rotation || p.f("RotationActive").is_some_and(|a| a != 0.0);
    let (pre, post) =
        if active { (euler(p.v3("PreRotation", [0.0; 3]), 0), transpose(&euler(p.v3("PostRotation", [0.0; 3]), 0))) } else { (IDENTITY, IDENTITY) };
    let rp = p.v3("RotationPivot", [0.0; 3]);
    let sp = p.v3("ScalingPivot", [0.0; 3]);
    chain(&[
        translate(p.v3("Lcl Translation", [0.0; 3])),
        translate(p.v3("RotationOffset", [0.0; 3])),
        translate(rp),
        pre,
        euler(p.v3("Lcl Rotation", [0.0; 3]), order),
        post,
        translate(rp.map(|v| -v)),
        translate(p.v3("ScalingOffset", [0.0; 3])),
        translate(sp),
        scale(p.v3("Lcl Scaling", [1.0; 3])),
        translate(sp.map(|v| -v)),
    ])
}

/// The geometric transform of a Model (applies to its geometry, not to its children).
fn geometric(p: &Props) -> Option<Mat4> {
    let t = p.v3("GeometricTranslation", [0.0; 3]);
    let r = p.v3("GeometricRotation", [0.0; 3]);
    let s = p.v3("GeometricScaling", [1.0; 3]);
    if t == [0.0; 3] && r == [0.0; 3] && s == [1.0; 3] {
        return None;
    }
    Some(chain(&[translate(t), euler(r, 0), scale(s)]))
}

/// Optional FBX scene compatibility behavior.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneOptions {
    /// Apply pre/post rotations even when `RotationActive` is missing or zero. Some importers
    /// retain these values regardless of the flag.
    pub apply_inactive_rotation: bool,
    /// Refuse malformed geometry arrays and accept an unterminated final polygon.
    pub strict_geometry: bool,
    /// If a model names several parents, use the last connection.
    pub prefer_last_parent: bool,
    /// Restrict model hierarchy, geometry and material links to object connections.
    pub only_object_connections: bool,
}

impl Document {
    /// The top-level record of this name.
    pub fn top(&self, name: &str) -> Option<&Record> {
        self.records.iter().find(|n| n.name == name)
    }

    fn settings(&self) -> Option<Props<'_>> {
        // 6.x writers put it among the objects.
        self.top("GlobalSettings").or_else(|| self.top("Objects")?.child("GlobalSettings")).map(Props::of)
    }

    /// The turn from the file's axis system (`GlobalSettings`) to +Y up, +Z front, +X right.
    /// The identity when the file does not say or what it says is not a rotation or mirror.
    pub fn axes_to_y_up(&self) -> Mat4 {
        let p = self.settings();
        let get = |name: &str, d: f64| p.as_ref().and_then(|p| p.f(name)).unwrap_or(d);
        let axis = |a: f64, s: f64| -> Option<[f64; 3]> {
            let mut v = [0.0; 3];
            *v.get_mut(usize::try_from(a as i64).ok()?)? = if s < 0.0 { -1.0 } else { 1.0 };
            Some(v)
        };
        let (Some(right), Some(up), Some(front)) = (
            axis(get("CoordAxis", 0.0), get("CoordAxisSign", 1.0)),
            axis(get("UpAxis", 1.0), get("UpAxisSign", 1.0)),
            axis(get("FrontAxis", 2.0), get("FrontAxisSign", 1.0)),
        ) else {
            return IDENTITY;
        };
        // Two axes on the same file axis: not a rotation.
        if !(0..3).all(|k| right[k] != 0.0 || up[k] != 0.0 || front[k] != 0.0) {
            return IDENTITY;
        }
        let mut m = IDENTITY;
        for (r, row) in [right, up, front].iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                m[c * 4 + r] = *v;
            }
        }
        m
    }

    /// Centimetres per file unit (`GlobalSettings` `UnitScaleFactor`), when the file says.
    pub fn unit_scale(&self) -> Option<f64> {
        self.settings()?.f("UnitScaleFactor").filter(|s| *s > 0.0)
    }

    /// The scene the records describe. `resolve` is asked for texture image files (see the
    /// module documentation).
    pub fn scene(&self, limits: &Limits, resolve: Resolver) -> Result<Scene> {
        self.scene_with_options(limits, resolve, &SceneOptions::default())
    }

    /// Build a scene with explicitly selected compatibility behavior.
    pub fn scene_with_options(&self, limits: &Limits, resolve: Resolver, options: &SceneOptions) -> Result<Scene> {
        self.scene_with_placements(limits, resolve, options).map(|(scene, _)| scene)
    }

    /// Build a scene and list its mesh nodes in FBX placement order.
    pub fn scene_with_placements(&self, limits: &Limits, resolve: Resolver, options: &SceneOptions) -> Result<(Scene, Vec<Placement>)> {
        if self.version != 0 && self.version < 6000 {
            return Err(crate::Error::Unsupported(format!(
                "FBX {}.{} (only FBX 6.x and 7.x files are read)",
                self.version / 1000,
                self.version % 1000 / 100
            )));
        }
        let objects = self.top("Objects").ok_or_else(|| malformed(KIND, "no Objects section"))?;
        let mut b = Build {
            limits,
            strict_geometry: options.strict_geometry,
            only_object_connections: options.only_object_connections,
            budget: Budget { left: Cell::new(self.left), limit: limits.max_data_bytes },
            resolve,
            by_key: objects.children.iter().filter_map(|o| Some((key(o.props.first())?, o))).collect(),
            children: HashMap::new(),
            object_children: HashMap::new(),
            scene: Scene::default(),
            textures_of_material: HashMap::new(),
            material_of: HashMap::new(),
            texture_of: HashMap::new(),
            image_of: HashMap::new(),
            uv_plans: HashMap::new(),
            triangles: 0,
            skipped: 0,
        };
        // Connections: (child, parent, property) in file order, and the same by parent, so each
        // object finds its children without scanning them all.
        let mut links: Vec<(Key, Key)> = vec![];
        for e in self.top("Connections").into_iter().flat_map(|c| c.children.iter()).filter(|e| e.name == "C" || e.name == "Connect") {
            let (Some(child), Some(parent)) = (key(e.props.get(1)), key(e.props.get(2))) else { continue };
            let object = e.str_at(0) == Some("OO");
            if !options.only_object_connections || object {
                links.push((child, parent));
            }
            b.children.entry(parent).or_default().push((child, e.str_at(3)));
            if options.only_object_connections && object {
                b.object_children.entry(parent).or_default().push((child, e.str_at(3)));
            }
        }

        let models: Vec<(Key, &Record)> =
            objects.children.iter().filter(|o| o.name == "Model").filter_map(|o| Some((key(o.props.first())?, o))).collect();
        let mut node_of: HashMap<Key, usize> = HashMap::new();
        for (id, o) in &models {
            if node_of.contains_key(id) {
                continue;
            }
            b.node_room()?;
            node_of.insert(*id, b.scene.nodes.len());
            b.scene.nodes.push(Node {
                name: short_name(o.first_str().unwrap_or("")).to_string(),
                transform: model_local(&Props::of(o), options.apply_inactive_rotation),
                ..Node::default()
            });
        }

        // Hierarchy: the first Model→Model link is the parent; anything else is a root.
        let mut parent: HashMap<usize, usize> = HashMap::new();
        for (c, p) in &links {
            if let (Some(ci), Some(pi)) = (node_of.get(c), node_of.get(p))
                && ci != pi
            {
                if options.prefer_last_parent {
                    parent.insert(*ci, *pi);
                } else {
                    parent.entry(*ci).or_insert(*pi);
                }
            }
        }
        for i in 0..b.scene.nodes.len() {
            match parent.get(&i).and_then(|p| b.scene.nodes.get_mut(*p)) {
                Some(p) => p.children.push(i),
                None => b.scene.roots.push(i),
            }
        }

        // FBX cameras look along +X; a child turns the neutral camera's -Z onto +X.
        // Keep this separate from the Model so its children retain their original transforms.
        for (id, model) in &models {
            let class_index = if matches!(model.props.first(), Some(Prop::Int(_))) { 2 } else { 1 };
            if model.str_at(class_index) != Some("Camera") {
                continue;
            }
            let name = short_name(model.first_str().unwrap_or(""));
            if name.starts_with("Producer ") {
                continue;
            }
            let Some(ni) = node_of.get(id).copied() else { continue };
            let lens = b.children_of(*id, "NodeAttribute").last().and_then(|(key, _)| b.by_key.get(key)).copied().unwrap_or(model);
            let props = Props::of(lens);
            let positive = |key| props.f(key).filter(|v| *v > 0.0);
            let projection = if props.f("CameraProjectionType") == Some(1.0) {
                let mag = positive("OrthoZoom").unwrap_or(1.0);
                Projection::Orthographic { xmag: mag, ymag: mag, znear: 0.01, zfar: 1000.0 }
            } else {
                let yfov = match positive("FocalLength") {
                    Some(focal) => 2.0 * (positive("FilmHeight").unwrap_or(0.612) * 25.4 / (2.0 * focal)).atan(),
                    None => positive("FieldOfViewY").or_else(|| positive("FieldOfView")).unwrap_or(40.0).to_radians(),
                };
                Projection::Perspective { yfov, aspect: None, znear: 0.01, zfar: None }
            };
            if b.scene.cameras.len() >= limits.max_extras {
                return Err(too_large(KIND, "too many cameras"));
            }
            b.node_room()?;
            let ci = b.scene.cameras.len();
            b.scene.cameras.push(Camera { name: name.to_string(), projection });
            let child = b.scene.nodes.len();
            b.scene.nodes.push(Node { name: format!("{name} camera"), transform: rotate(1, -90.0), camera: Some(ci), ..Node::default() });
            if let Some(node) = b.scene.nodes.get_mut(ni) {
                node.children.push(child);
            }
        }

        // One mesh per geometry and material-slot combination, shared by instances.
        let mut mesh_of: HashMap<(Key, Vec<Key>), usize> = HashMap::new();
        let mut placed = HashSet::new();
        let mut placement_nodes = HashMap::new();
        for (id, model) in &models {
            let Some(ni) = node_of.get(id).copied() else { continue };
            let geometries = b.geometries_of(*id);
            if geometries.is_empty() {
                continue;
            }
            let mats: Vec<_> = b.children_of(*id, "Material").into_iter().map(|(mid, _)| mid).collect();
            let name = b.scene.nodes.get(ni).map(|n| n.name.clone()).unwrap_or_default();
            for (gid, geom) in geometries {
                if !placed.insert((gid, Some(*id))) {
                    continue;
                }
                let mesh_index = match mesh_of.get(&(gid, mats.clone())) {
                    Some(i) => *i,
                    None => {
                        let Some(mesh) = b.mesh(&name, geom, &mats, Some(gid))? else {
                            b.uv_plans.remove(&gid);
                            continue;
                        };
                        b.budget.take(mesh_bytes(&mesh), &format!("mesh `{name}`"))?;
                        if b.scene.meshes.len() >= limits.max_meshes {
                            return Err(too_large(KIND, format!("more than {} meshes", limits.max_meshes)));
                        }
                        b.scene.meshes.push(mesh);
                        mesh_of.insert((gid, mats.clone()), b.scene.meshes.len() - 1);
                        b.scene.meshes.len() - 1
                    }
                };
                let transform = geometric(&Props::of(model));
                let occupied = b.scene.nodes.get(ni).is_some_and(|n| n.mesh.is_some());
                let placement_node = if transform.is_some() || occupied {
                    b.node_room()?;
                    let child = b.scene.nodes.len();
                    b.scene.nodes.push(Node {
                        name: format!("{name} geometry"),
                        transform: transform.unwrap_or(IDENTITY),
                        mesh: Some(mesh_index),
                        ..Node::default()
                    });
                    if let Some(node) = b.scene.nodes.get_mut(ni) {
                        node.children.push(child);
                    }
                    child
                } else {
                    if let Some(node) = b.scene.nodes.get_mut(ni) {
                        node.mesh = Some(mesh_index);
                    }
                    ni
                };
                placement_nodes.insert((gid, Some(*id)), Placement { node: placement_node, model: Some(ni) });
            }
        }
        // Geometry with no Model connection still contributes a mesh at the origin.
        let placed_ids: HashSet<Key<'_>> = placed.iter().map(|(gid, _)| *gid).collect();
        let mut unplaced = Vec::new();
        for geom in objects.children.iter().filter(|o| o.name == "Geometry" && o.child("Vertices").is_some()) {
            let Some(gid) = key(geom.props.first()) else { continue };
            if placed_ids.contains(&gid) {
                continue;
            }
            let Some(mesh) = b.mesh("", geom, &[], None)? else { continue };
            b.budget.take(mesh_bytes(&mesh), "unplaced mesh")?;
            if b.scene.meshes.len() >= limits.max_meshes {
                return Err(too_large(KIND, format!("more than {} meshes", limits.max_meshes)));
            }
            b.node_room()?;
            let mesh_index = b.scene.meshes.len();
            b.scene.meshes.push(mesh);
            let node_index = b.scene.nodes.len();
            b.scene.roots.push(node_index);
            b.scene.nodes.push(Node { mesh: Some(mesh_index), ..Node::default() });
            unplaced.push((key_text(gid), Placement { node: node_index, model: None }));
        }
        let placements = ordered_placements(&models, &links, &placement_nodes, unplaced);
        let mut scene = b.scene;
        count_warning(&mut scene.warnings, b.skipped, "polygons with fewer than three corners or a vertex that is not there were left out");
        Ok((scene, placements))
    }
}

fn ordered_placements<'a>(
    models: &[(Key<'a>, &Record)],
    links: &[(Key<'a>, Key<'a>)],
    placement_nodes: &HashMap<(Key<'a>, Option<Key<'a>>), Placement>,
    mut unplaced: Vec<(String, Placement)>,
) -> Vec<Placement> {
    let mut placements = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |key| {
        if let Some(placement) = placement_nodes.get(&key).copied()
            && seen.insert(placement.node)
        {
            placements.push(placement);
        }
    };
    // FBX 6 stores geometry in its model; connected FBX 7 geometry follows connection order.
    for (id, model) in models {
        if model.child("Vertices").is_some() {
            add((*id, Some(*id)));
        }
    }
    for (child, parent) in links {
        add((*child, Some(*parent)));
    }
    unplaced.sort_by(|a, b| a.0.cmp(&b.0));
    placements.extend(unplaced.into_iter().map(|(_, index)| index));
    placements
}

/// One placed FBX mesh, with its scene node and source model node (if any).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    /// The scene node holding the mesh.
    pub node: usize,
    /// The node of the model the mesh is placed by; `None` for geometry no model is connected to.
    pub model: Option<usize>,
}

/// Diffuse material values as stored in FBX, before color-space conversion.
#[derive(Clone, Debug, PartialEq)]
pub struct DiffuseMaterial {
    pub name: String,
    pub factor: [f32; 4],
    /// Encoded embedded or resolved image bytes, when available.
    pub image: Option<Vec<u8>>,
}

impl Document {
    /// Read all FBX diffuse materials, including unconnected materials. The resolver receives
    /// the relative path followed by the absolute path's leaf, in preference order.
    pub fn diffuse_materials(&self, limits: &Limits, resolve: &mut dyn FnMut(&[&str]) -> Option<Vec<u8>>) -> Result<Vec<DiffuseMaterial>> {
        let objects = self.top("Objects").ok_or_else(|| malformed(KIND, "no Objects section"))?;
        let mut materials = HashMap::new();
        let mut textures = HashMap::new();
        let mut videos = HashMap::new();
        for record in &objects.children {
            let Some(id) = key(record.props.first()) else { continue };
            match record.name.as_str() {
                "Material" => {
                    materials.insert(id, record);
                }
                "Texture" => {
                    textures.insert(id, record);
                }
                "Video" => {
                    videos.insert(id, record);
                }
                _ => {}
            }
        }
        if materials.len() > limits.max_materials {
            return Err(too_large(KIND, "too many materials"));
        }
        let mut video_of = HashMap::new();
        let mut diffuse = HashMap::new();
        for link in self.top("Connections").into_iter().flat_map(|c| c.children.iter()).filter(|c| c.name == "C" || c.name == "Connect") {
            let (Some(child), Some(parent)) = (key(link.props.get(1)), key(link.props.get(2))) else { continue };
            if videos.contains_key(&child) && textures.contains_key(&parent) {
                video_of.insert(parent, child);
            } else if textures.contains_key(&child) && materials.contains_key(&parent) {
                match (link.str_at(0), link.str_at(3)) {
                    (Some("OP"), Some("DiffuseColor" | "Maya|baseColor")) => {
                        diffuse.insert(parent, child);
                    }
                    (Some("OO"), _) => {
                        diffuse.entry(parent).or_insert(child);
                    }
                    _ => {}
                }
            }
        }
        let budget = Budget { left: Cell::new(self.left.min(limits.max_data_bytes)), limit: limits.max_data_bytes };
        let mut out = Vec::new();
        for (id, material) in materials {
            let tex = diffuse.get(&id).and_then(|t| textures.get(t)).copied();
            let video = diffuse.get(&id).and_then(|t| video_of.get(t)).and_then(|v| videos.get(v)).copied();
            let mut image = None;
            if let Some(content) = video.or(tex).and_then(|n| n.child("Content")) {
                match content.props.first() {
                    Some(Prop::Bytes(bytes)) if !bytes.is_empty() => {
                        budget.take(Some(bytes.len()), "an embedded image")?;
                        image = Some(bytes.clone());
                    }
                    Some(Prop::Str(_)) => {
                        let size = content.props.iter().filter_map(Prop::as_str).try_fold(0usize, |n, s| n.checked_add(s.len()));
                        // Reserve a conservative bound before concatenating and decoding.
                        budget.take(size, "an embedded image")?;
                        let text: String = content.props.iter().filter_map(Prop::as_str).collect();
                        image = base64_decode(text.trim()).filter(|b| !b.is_empty());
                    }
                    _ => {}
                }
            }
            if image.is_none() {
                for record in [tex, video].into_iter().flatten() {
                    let relative = record.child("RelativeFilename").and_then(|n| n.str_at(0)).unwrap_or("");
                    let absolute = ["FileName", "Filename"]
                        .into_iter()
                        .find_map(|n| record.child(n).and_then(|v| v.str_at(0)).filter(|s| !s.is_empty()))
                        .unwrap_or("");
                    let leaf = absolute.rsplit(['/', '\\']).next().unwrap_or("");
                    let mut paths = Vec::new();
                    for path in [relative, leaf] {
                        if !path.is_empty() && !paths.contains(&path) {
                            paths.push(path);
                        }
                    }
                    if !paths.is_empty()
                        && let Some(bytes) = resolve(&paths)
                    {
                        budget.take(Some(bytes.len()), "a resolved image")?;
                        image = Some(bytes);
                        break;
                    }
                }
            }
            let props = Props::of(material);
            let values = props.values("DiffuseColor");
            let factor = match values.as_slice() {
                [r, g, b, ..] => {
                    let f = props.f("DiffuseFactor").unwrap_or(1.0);
                    [(*r * f) as f32, (*g * f) as f32, (*b * f) as f32, 1.0]
                }
                _ => [1.0; 4],
            };
            if factor.iter().any(|v| !v.is_finite()) || (image.is_none() && values.len() < 3) {
                continue;
            }
            let raw_name = short_name(material.first_str().unwrap_or(""));
            let name = if raw_name.is_empty() {
                match id {
                    Key::Id(i) => format!("Material_{i}"),
                    Key::Name(s) => format!("Material_{s}"),
                }
            } else {
                raw_name.to_string()
            };
            out.push(DiffuseMaterial { name, factor, image });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }
}

/// What connections name an object by: its id, or its `Class::Name`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key<'a> {
    Id(i64),
    Name(&'a str),
}

fn key_text(key: Key<'_>) -> String {
    match key {
        Key::Id(i) => i.to_string(),
        Key::Name(s) => s.to_string(),
    }
}

fn key(p: Option<&Prop>) -> Option<Key<'_>> {
    match p? {
        Prop::Int(i) => Some(Key::Id(*i)),
        Prop::Str(s) => Some(Key::Name(s)),
        _ => None,
    }
}

fn short_name(full: &str) -> &str {
    full.split_once("::").map_or(full, |(_, n)| n)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mapping {
    PolygonVertex,
    Vertex,
    Polygon,
    AllSame,
}

/// How a geometry layer element (normals, UVs) is indexed.
struct Layer<'a> {
    mapping: Mapping,
    index: Option<Cow<'a, [i64]>>,
    /// Entries in the element's array.
    len: usize,
}

impl<'a> Layer<'a> {
    /// The layer and its flat array of `width` numbers per entry.
    fn of(geom: &'a Record, element: &str, data: &str, index: &[&str], width: usize) -> Option<(Layer<'a>, Cow<'a, [f64]>)> {
        let e = geom.children.iter().filter(|c| c.name == element).min_by_key(|e| e.props.first().and_then(Prop::as_i64) != Some(0))?;
        Self::from_element(e, data, index, width)
    }

    fn from_element(e: &'a Record, data: &str, index: &[&str], width: usize) -> Option<(Layer<'a>, Cow<'a, [f64]>)> {
        let mapping = match e.child("MappingInformationType").and_then(|m| m.str_at(0)).unwrap_or("ByPolygonVertex") {
            "ByPolygonVertex" => Mapping::PolygonVertex,
            "ByVertex" | "ByVertice" | "ByControlPoint" => Mapping::Vertex,
            "ByPolygon" => Mapping::Polygon,
            "AllSame" => Mapping::AllSame,
            _ => return None,
        };
        let reference = e.child("ReferenceInformationType").and_then(|m| m.str_at(0)).unwrap_or("Direct");
        let index = if matches!(reference, "IndexToDirect" | "Index") { Some(index.iter().find_map(|n| e.child(n))?.ints_ref()) } else { None };
        let data = e.child(data)?.floats_ref();
        Some((Layer { mapping, index, len: data.len() / width }, data))
    }

    /// The entry for corner `pv` of the geometry, at vertex `v` of polygon `poly`; [`NONE`] when
    /// the file has none there.
    fn at(layer: Option<&Layer<'_>>, pv: usize, v: usize, poly: usize) -> u32 {
        let entry = |l: &Layer| {
            let i = match l.mapping {
                Mapping::PolygonVertex => pv,
                Mapping::Vertex => v,
                Mapping::Polygon => poly,
                Mapping::AllSame => 0,
            };
            let j = match &l.index {
                Some(ix) => usize::try_from(*ix.get(i)?).ok()?,
                None => i,
            };
            u32::try_from(j).ok().filter(|_| j < l.len)
        };
        layer.and_then(entry).unwrap_or(NONE)
    }
}

type NamedUvSet<'a> = (&'a str, Vec<[f32; 2]>);

/// References into one placed geometry's immutable records. Only compatible secondaries are kept.
#[derive(Default)]
struct UvPlan<'a> {
    primary: Option<&'a Record>,
    secondary: Box<[&'a Record]>,
    omitted: bool,
}

#[derive(Default)]
struct MeshUvs<'a> {
    primary: Option<Layer<'a>>,
    sets: Vec<NamedUvSet<'a>>,
    omitted: bool,
}

/// The neutral model shares one UV index between sets. Keep other sets whose pools and
/// corner mappings have the same layout as the primary set. FBX's v axis points up the image.
fn uv_sets<'a>(geom: &'a Record, cache: Option<&mut Option<UvPlan<'a>>>, budget: &Budget, limits: &Limits) -> Result<MeshUvs<'a>> {
    let plan = cache.as_ref().and_then(|slot| slot.as_ref());
    let layers = || geom.children_named("LayerElementUV");
    let is_zero = |e: &Record| e.props.first().and_then(Prop::as_i64) == Some(0);
    let first = plan.map_or_else(|| layers().min_by_key(|e| !is_zero(e)), |plan| plan.primary);
    let Some((first, (primary, data))) = first.and_then(|e| Layer::from_element(e, "UV", &["UVIndex"], 2).map(|layer| (e, layer))) else {
        if let Some(slot) = cache {
            *slot = Some(UvPlan::default());
        }
        return Ok(MeshUvs::default());
    };
    if primary.len > limits.max_vertices {
        return Err(too_large(KIND, format!("more than {} UVs", limits.max_vertices)));
    }
    // Preflight the cumulative UV output as it grows. The file budget is charged with the finished mesh.
    let uv_budget = Budget { left: Cell::new(budget.left.get()), limit: budget.limit };
    let convert = |data: &[f64]| -> Result<Vec<[f32; 2]>> {
        let pairs = data.as_chunks::<2>().0;
        uv_budget.take(uv_pool_bytes(pairs.len()), "the mesh UV layers")?;
        Ok(pairs.iter().map(|c| [finite(c[0]) as f32, (1.0 - finite(c[1])) as f32]).collect())
    };
    fn name(element: &Record) -> &str {
        element.child("Name").and_then(|r| r.str_at(0)).unwrap_or_default()
    }
    let mut sets = vec![(name(first), convert(&data)?)];
    if let Some(plan) = plan {
        for &element in plan.secondary.iter() {
            if let Some(values) = element.child("UV") {
                sets.push((name(element), convert(&values.floats_ref())?));
            }
        }
        return Ok(MeshUvs { primary: Some(primary), sets, omitted: plan.omitted });
    }
    let mut secondary = Vec::new();
    let mut omitted = false;
    let elements = layers().filter(|e| is_zero(e)).chain(layers().filter(|e| !is_zero(e))).filter(|e| !std::ptr::eq(*e, first));
    for element in elements {
        if let Some((layer, data)) = Layer::from_element(element, "UV", &["UVIndex"], 2)
            && layer.len == primary.len
            && layer.mapping == primary.mapping
            && layer.index == primary.index
        {
            sets.push((name(element), convert(&data)?));
            if cache.is_some() {
                secondary.push(element);
            }
        } else {
            omitted = true;
        }
    }
    if let Some(slot) = cache {
        *slot = Some(UvPlan { primary: Some(first), secondary: secondary.into_boxed_slice(), omitted });
    }
    Ok(MeshUvs { primary: Some(primary), sets, omitted })
}

fn finite(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

/// Lambert/Phong surface properties onto metallic-roughness.
fn material(name: &str, record: &Record) -> Material {
    let p = Props::of(record);
    let phong = record.child("ShadingModel").and_then(|s| s.str_at(0)).is_some_and(|s| s.eq_ignore_ascii_case("phong"));
    let factor = p.f("DiffuseFactor").unwrap_or(1.0);
    let d = p.v3("DiffuseColor", p.v3("Diffuse", [0.8; 3]));
    let alpha = match p.f("Opacity") {
        Some(o) => o,
        None => {
            let tc = p.v3("TransparentColor", [0.0; 3]);
            1.0 - (tc[0] + tc[1] + tc[2]) / 3.0 * p.f("TransparencyFactor").unwrap_or(0.0)
        }
    }
    .clamp(0.0, 1.0);
    let lin = |c: f64| srgb_to_linear((c * factor).clamp(0.0, 1.0) as f32);
    let e = p.v3("EmissiveColor", [0.0; 3]);
    let ef = p.f("EmissiveFactor").unwrap_or(1.0);
    let roughness = if phong {
        let ns = p.f("ShininessExponent").or_else(|| p.f("Shininess")).unwrap_or(20.0).max(0.0);
        (2.0 / (ns + 2.0)).sqrt() as f32
    } else {
        1.0
    };
    Material {
        name: name.to_string(),
        base_color: [lin(d[0]), lin(d[1]), lin(d[2]), alpha as f32],
        metallic: 0.0,
        roughness,
        emissive: e.map(|c| srgb_to_linear((c * ef).clamp(0.0, 1.0) as f32)),
        alpha_mode: if alpha < 0.999 { AlphaMode::Blend } else { AlphaMode::Opaque },
        ..Material::default()
    }
}

/// A material's selected texture before its UV set is resolved against a mesh.
#[derive(Clone, Copy)]
struct MaterialTexture<'a> {
    image: usize,
    uv_name: Option<&'a str>,
}

/// A scene under construction.
struct Build<'a, 'r> {
    limits: &'a Limits,
    strict_geometry: bool,
    only_object_connections: bool,
    budget: Budget,
    resolve: Resolver<'r>,
    by_key: HashMap<Key<'a>, &'a Record>,
    children: HashMap<Key<'a>, Vec<(Key<'a>, Option<&'a str>)>>,
    object_children: HashMap<Key<'a>, Vec<(Key<'a>, Option<&'a str>)>>,
    scene: Scene,
    textures_of_material: HashMap<Key<'a>, [Option<MaterialTexture<'a>>; 3]>,
    material_of: HashMap<(Key<'a>, [u32; 3]), usize>,
    texture_of: HashMap<Key<'a>, Option<usize>>,
    /// Images by the source used (the embedded Video, else the file name the resolver took, else
    /// the first name): Texture objects aliasing one image share it instead of each keeping a
    /// copy.
    image_of: HashMap<(Option<Key<'a>>, String), usize>,
    // One descriptor per geometry that produced a mesh and one pointer per accepted secondary
    // layer. These references reuse the parser's bounded immutable source records.
    uv_plans: HashMap<Key<'a>, Option<UvPlan<'a>>>,
    triangles: usize,
    skipped: usize,
}

impl<'a> Build<'a, '_> {
    /// The objects of `kind` connected under `id`, with the property each connects to.
    fn children_of(&self, id: Key<'a>, kind: &str) -> Vec<(Key<'a>, Option<&'a str>)> {
        let source = if self.only_object_connections && matches!(kind, "Geometry" | "Material" | "NodeAttribute") {
            &self.object_children
        } else {
            &self.children
        };
        let all = source.get(&id).map(Vec::as_slice).unwrap_or_default();
        all.iter().filter(|l| self.by_key.get(&l.0).is_some_and(|o| o.name == kind)).copied().collect()
    }

    fn node_room(&self) -> Result<()> {
        if self.scene.nodes.len() >= self.limits.max_nodes {
            return Err(too_large(KIND, format!("more than {} nodes", self.limits.max_nodes)));
        }
        Ok(())
    }

    /// The geometries connected to a Model, including its own FBX 6 mesh.
    fn geometries_of(&self, id: Key<'a>) -> Vec<(Key<'a>, &'a Record)> {
        let mut geometries = Vec::new();
        if let Some(model) = self.by_key.get(&id).copied().filter(|o| o.child("Vertices").is_some()) {
            geometries.push((id, model));
        }
        for (gid, _) in self.children_of(id, "Geometry") {
            if let Some(geometry) = self.by_key.get(&gid).copied().filter(|o| o.child("Vertices").is_some()) {
                geometries.push((gid, geometry));
            }
        }
        geometries
    }

    /// The image of Texture `tid`.
    fn texture(&mut self, tid: Key<'a>) -> Result<Option<usize>> {
        if let Some(t) = self.texture_of.get(&tid) {
            return Ok(*t);
        }
        let image = self.image(tid)?;
        self.texture_of.insert(tid, image);
        Ok(image)
    }

    fn image(&mut self, tid: Key<'a>) -> Result<Option<usize>> {
        let Some(tex) = self.by_key.get(&tid).copied() else { return Ok(None) };
        let files: Vec<String> = ["RelativeFilename", "FileName"].iter().filter_map(|k| Some(tex.child(k)?.str_at(0)?.replace('\\', "/"))).collect();
        for f in &files {
            if !f.is_empty() && !self.scene.external.contains(f) {
                self.scene.external.push(f.clone());
            }
        }
        let embedded = self.children_of(tid, "Video").into_iter().find_map(|(v, _)| {
            let content = self.by_key.get(&v)?.child("Content")?;
            let bytes = match content.props.first()? {
                Prop::Bytes(b) if !b.is_empty() => Some(b.clone()),
                Prop::Str(_) => {
                    let s: String = content.props.iter().filter_map(Prop::as_str).collect();
                    base64_decode(&s).filter(|b| !b.is_empty())
                }
                _ => None,
            }?;
            Some(((Some(v), String::new()), bytes))
        });
        let supplied = |resolve: &mut Resolver| {
            files.iter().find_map(|f| {
                let (name, bytes) = resolve(f).map(|b| (f.clone(), b)).or_else(|| {
                    let base = f.rsplit('/').next()?;
                    Some((base.to_string(), resolve(base)?))
                })?;
                Some(((None, name), bytes))
            })
        };
        let (source, data) = match embedded.or_else(|| supplied(&mut self.resolve)) {
            Some((source, bytes)) => (source, Some(bytes)),
            None => match files.first() {
                Some(f) => ((None, f.clone()), None),
                None => return Ok(None),
            },
        };
        if let Some(i) = self.image_of.get(&source) {
            return Ok(Some(*i));
        }
        self.budget.take(Some(data.as_ref().map_or(0, Vec::len)), "an image")?;
        if self.scene.images.len() >= self.limits.max_materials {
            return Err(too_large(KIND, format!("more than {} images", self.limits.max_materials)));
        }
        let uri = if source.0.is_some() { files.first().cloned() } else { Some(source.1.clone()) };
        self.scene.images.push(Image { name: short_name(tex.first_str().unwrap_or("")).to_string(), uri, mime_type: None, data });
        self.image_of.insert(source, self.scene.images.len() - 1);
        Ok(Some(self.scene.images.len() - 1))
    }

    /// Select the first texture with an image for each slot, in connection order.
    fn material_textures(&mut self, mid: Key<'a>) -> Result<[Option<MaterialTexture<'a>>; 3]> {
        if let Some(slots) = self.textures_of_material.get(&mid) {
            return Ok(*slots);
        }
        let mut slots = [None; 3];
        for (tid, prop) in self.children_of(mid, "Texture") {
            let slot = match prop {
                Some("DiffuseColor") => &mut slots[0],
                Some("NormalMap") => &mut slots[1],
                Some("EmissiveColor") => &mut slots[2],
                _ => continue,
            };
            if slot.is_none()
                && let Some(image) = self.texture(tid)?
            {
                let uv_name = self.by_key.get(&tid).and_then(|texture| Props::of(texture).0.get("UVSet").copied()?.props.last()?.as_str());
                *slot = Some(MaterialTexture { image, uv_name });
            }
        }
        self.textures_of_material.insert(mid, slots);
        Ok(slots)
    }

    /// The scene's material for `mid` and the mesh-local UV set of each texture.
    fn material(&mut self, mid: Key<'a>, uv_sets: &[NamedUvSet<'_>]) -> Result<Option<usize>> {
        let Some(record) = self.by_key.get(&mid).copied() else { return Ok(None) };
        let slots = self.material_textures(mid)?.map(|slot| {
            slot.map(|MaterialTexture { image, uv_name }| {
                let uv_set =
                    uv_name.and_then(|name| uv_sets.iter().position(|(set, _)| *set == name)).and_then(|i| u32::try_from(i).ok()).unwrap_or(0);
                TextureRef { image, uv_set, ..TextureRef::default() }
            })
        });
        let key = (mid, slots.map(|slot| slot.map_or(0, |t| t.uv_set)));
        if let Some(m) = self.material_of.get(&key) {
            return Ok(Some(*m));
        }
        let name = short_name(record.first_str().unwrap_or(""));
        let fallback;
        let name = if name.is_empty() {
            fallback = match mid {
                Key::Id(i) => format!("Material_{i}"),
                Key::Name(s) => format!("Material_{s}"),
            };
            &fallback
        } else {
            name
        };
        let mut m = material(name, record);
        [m.base_color_texture, m.normal_texture, m.emissive_texture] = slots;
        if m.emissive_texture.is_some() && !Props::of(record).0.contains_key("EmissiveColor") {
            m.emissive = [1.0; 3];
        }
        if self.scene.materials.len() >= self.limits.max_materials {
            return Err(too_large(KIND, format!("more than {} materials", self.limits.max_materials)));
        }
        self.scene.materials.push(m);
        self.material_of.insert(key, self.scene.materials.len() - 1);
        Ok(Some(self.scene.materials.len() - 1))
    }

    /// A Mesh geometry; `materials[k]` is the scene's material for the geometry's slot `k`.
    /// `None` when it has no polygon.
    fn mesh(&mut self, name: &str, geom: &'a Record, material_ids: &[Key<'a>], placed_key: Option<Key<'a>>) -> Result<Option<Mesh>> {
        let limits = self.limits;
        let (Some(vertices), Some(pvi)) = (geom.child("Vertices"), geom.child("PolygonVertexIndex")) else { return Ok(None) };
        let uv_plan = placed_key.map(|id| self.uv_plans.entry(id).or_default());
        if self.strict_geometry {
            let valid = |record: &Record, integers: bool| {
                let values = record.child("a").unwrap_or(record);
                values.props.iter().all(|p| match p {
                    Prop::Int(_) | Prop::Ints(_) => true,
                    Prop::Float(f) => f.is_finite() && (!integers || f.fract() == 0.0),
                    Prop::Floats(a) => a.iter().all(|f| f.is_finite() && (!integers || f.fract() == 0.0)),
                    _ => false,
                })
            };
            if !valid(vertices, false) || !valid(pvi, true) {
                return Err(malformed(KIND, "mesh array contains a non-numeric, non-finite or fractional index value"));
            }
            for (element, names) in [
                ("LayerElementNormal", &["Normals", "NormalsIndex", "NormalIndex"][..]),
                ("LayerElementUV", &["UV", "UVIndex"][..]),
                ("LayerElementMaterial", &["Materials"][..]),
                ("LayerElementColor", &["Colors", "ColorIndex", "ColorsIndex"][..]),
            ] {
                if element == "LayerElementUV" && uv_plan.as_ref().is_some_and(|plan| plan.is_some()) {
                    continue;
                }
                // Index arrays and material ids are integers. The data arrays are floats.
                let invalid = |layer: &Record| {
                    names
                        .iter()
                        .filter_map(|n| layer.child(n).map(|r| (r, n.ends_with("Index") || *n == "Materials")))
                        .any(|(r, integers)| !valid(r, integers))
                };
                let mut layers = geom.children_named(element);
                let invalid = if element == "LayerElementUV" {
                    layers.any(invalid)
                } else {
                    layers.min_by_key(|e| e.props.first().and_then(Prop::as_i64) != Some(0)).is_some_and(invalid)
                };
                if invalid {
                    return Err(malformed(KIND, "mesh array contains a non-numeric or non-finite value"));
                }
            }
        }
        let pool = |what: &str, n: usize| {
            if n > limits.max_vertices { Err(too_large(KIND, format!("more than {} {what}", limits.max_vertices))) } else { Ok(()) }
        };
        let mut positions: Vec<[f64; 3]> = vertices.floats_ref().as_chunks::<3>().0.iter().map(|c| c.map(finite)).collect();
        pool("vertices", positions.len())?;
        let original_positions = positions.len();
        let normals = Layer::of(geom, "LayerElementNormal", "Normals", &["NormalsIndex", "NormalIndex"], 3);
        let MeshUvs { primary: uv_layer, sets: uv_sets, omitted: omitted_uvs } = uv_sets(geom, uv_plan, &self.budget, limits)?;
        let mut materials = Vec::new();
        for &mid in material_ids {
            materials.extend(self.material(mid, &uv_sets)?);
        }
        let colors = Layer::of(geom, "LayerElementColor", "Colors", &["ColorIndex", "ColorsIndex"], 4);
        if colors.is_some() && positions.len().checked_mul(16).is_none_or(|n| n > self.budget.left.get()) {
            return Err(too_large(KIND, "vertex colors exceed the memory limit"));
        }
        let mut vertex_colors = colors.as_ref().map(|_| vec![[1.0; 4]; positions.len()]).unwrap_or_default();
        let mut color_indices = HashMap::<(u32, u32), u32>::new();
        let mut first_color = HashMap::<u32, u32>::new();
        let mut colors_complete = colors.is_some();
        let slots = geom.children_named("LayerElementMaterial").min_by_key(|e| e.props.first().and_then(Prop::as_i64) != Some(0)).and_then(|e| {
            let mapping = e.child("MappingInformationType").and_then(|m| m.str_at(0)).unwrap_or("AllSame");
            // a polygon goes to one part, so per-corner and per-vertex IDs use its first corner
            let by = match mapping {
                "ByPolygon" => Mapping::Polygon,
                "ByPolygonVertex" => Mapping::PolygonVertex,
                "ByVertex" | "ByVertice" | "ByControlPoint" => Mapping::Vertex,
                "AllSame" => Mapping::AllSame,
                _ => return None,
            };
            Some((by, e.child("Materials")?.ints_ref()))
        });
        let (normal_layer, uv_layer) = (normals.as_ref().map(|l| &l.0), uv_layer.as_ref());

        let mut parts: Vec<Part> = vec![];
        let mut part_of: HashMap<Option<usize>, usize> = HashMap::new();
        let mut face: Vec<Corner> = vec![];
        let (mut broken, mut poly) = (false, 0usize);
        let polygon_indices = pvi.ints_ref();
        let index_count = polygon_indices.len();
        let mut poly_start = 0usize;
        for (pv, raw) in polygon_indices.iter().copied().enumerate() {
            // The last corner of a polygon is stored as `-index - 1`.
            let (v, last) = if raw < 0 { (!raw, true) } else { (raw, self.strict_geometry && pv + 1 == index_count) };
            match u32::try_from(v).ok().filter(|v| (*v as usize) < original_positions) {
                Some(p) => {
                    let normal = Layer::at(normal_layer, pv, p as usize, poly);
                    let uv = Layer::at(uv_layer, pv, p as usize, poly);
                    let mut position = p;
                    if let Some((layer, values)) = &colors {
                        let color = Layer::at(Some(layer), pv, p as usize, poly);
                        let rgba = usize::try_from(color)
                            .ok()
                            .and_then(|i| i.checked_mul(4))
                            .and_then(|i| i.checked_add(4).and_then(|end| values.get(i..end)));
                        if let Some(rgba) = rgba {
                            if let Some(existing) = color_indices.get(&(p, color)) {
                                position = *existing;
                            } else {
                                // Color seams need two maps as well as the output pools; do not
                                // grow them past the remaining file budget on hostile corner lists.
                                let staging = color_indices
                                    .len()
                                    .checked_add(1)
                                    .and_then(|n| n.checked_mul(64))
                                    .and_then(|n| positions.len().checked_mul(40).and_then(|pool| n.checked_add(pool)));
                                if staging.is_none_or(|n| n > self.budget.left.get()) {
                                    return Err(too_large(KIND, "color seams exceed the memory limit"));
                                }
                                if first_color.insert(p, color).is_some() {
                                    pool("vertices", positions.len().saturating_add(1))?;
                                    if positions.len().saturating_add(1).checked_mul(40).is_none_or(|n| n > self.budget.left.get()) {
                                        return Err(too_large(KIND, "colored vertices exceed the memory limit"));
                                    }
                                    position = u32::try_from(positions.len()).map_err(|_| too_large(KIND, "too many vertices"))?;
                                    let Some(original) = positions.get(p as usize).copied() else { continue };
                                    positions.push(original);
                                    vertex_colors.push([1.0; 4]);
                                }
                                if let Some(dst) = vertex_colors.get_mut(position as usize)
                                    && let [r, g, b, a] = rgba
                                {
                                    *dst = [finite(*r) as f32, finite(*g) as f32, finite(*b) as f32, finite(*a) as f32];
                                }
                                color_indices.insert((p, color), position);
                            }
                        } else {
                            colors_complete = false;
                        }
                    }
                    face.push(Corner { position, normal, uv });
                }
                None if self.strict_geometry => return Err(malformed(KIND, format!("polygon vertex index {raw} out of range"))),
                None => broken = true,
            }
            if face.len() > limits.max_face_corners {
                return Err(too_large(KIND, format!("a polygon of more than {} corners", limits.max_face_corners)));
            }
            if !last {
                continue;
            }
            // `face` is emptied for the next polygon on every path below; it keeps its allocation.
            let (corners, p_index, was_broken) = (&mut face, poly, std::mem::take(&mut broken));
            let first_pv = std::mem::replace(&mut poly_start, pv + 1);
            poly += 1;
            if was_broken || corners.len() < 3 {
                corners.clear();
                self.skipped += 1;
                continue;
            }
            self.triangles = self.triangles.saturating_add(corners.len() - 2);
            if self.triangles > limits.max_triangles {
                return Err(too_large(KIND, format!("more than {} triangles", limits.max_triangles)));
            }
            let slot = match &slots {
                Some((by, ids)) => {
                    let k = match by {
                        Mapping::Polygon => ids.get(p_index),
                        Mapping::PolygonVertex => ids.get(first_pv),
                        Mapping::Vertex => polygon_indices
                            .get(first_pv)
                            .map(|&r| if r < 0 { !r } else { r })
                            .and_then(|v| usize::try_from(v).ok())
                            .and_then(|v| ids.get(v)),
                        Mapping::AllSame => ids.first(),
                    };
                    k.and_then(|k| usize::try_from(*k).ok()).and_then(|k| materials.get(k)).copied()
                }
                None => materials.first().copied(),
            };
            let existing = if self.strict_geometry {
                parts.last().filter(|part| part.material == slot).map(|_| parts.len() - 1)
            } else {
                part_of.get(&slot).copied()
            };
            let at = match existing {
                Some(at) => at,
                None => {
                    if parts.len() >= limits.max_parts {
                        return Err(too_large(KIND, format!("more than {} material slots in a mesh", limits.max_parts)));
                    }
                    parts.push(Part { material: slot, ..Part::default() });
                    part_of.insert(slot, parts.len() - 1);
                    parts.len() - 1
                }
            };
            let Some(part) = parts.get_mut(at) else {
                corners.clear();
                continue;
            };
            part.face_sizes.push(corners.len() as u32);
            part.corners.append(corners);
        }
        if parts.is_empty() {
            return Ok(None);
        }
        for p in &mut parts {
            if p.face_sizes.iter().all(|n| *n == 3) {
                p.face_sizes = vec![];
            }
        }
        let normals: Vec<[f64; 3]> = normals.map(|(_, d)| d.as_chunks::<3>().0.iter().map(|c| c.map(finite)).collect()).unwrap_or_default();
        pool("normals", normals.len())?;
        if omitted_uvs {
            self.scene.warnings.push("FBX: UV layers with a different corner indexing layout were omitted".into());
        }
        if !colors_complete {
            vertex_colors.clear();
            if colors.is_some() {
                self.scene.warnings.push("FBX: incomplete vertex color layer was omitted".into());
            }
        }
        Ok(Some(Mesh {
            name: name.to_string(),
            positions,
            normals,
            uv_sets: uv_sets.into_iter().map(|(_, values)| values).collect(),
            colors: vertex_colors,
            parts,
            ..Mesh::default()
        }))
    }
}
