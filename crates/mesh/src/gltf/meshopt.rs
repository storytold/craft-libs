//! `EXT_meshopt_compression`: buffer views that are stored compressed, from the Khronos extension
//! specification (<https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Vendor/EXT_meshopt_compression>).
//!
//! Three stream formats (`ATTRIBUTES`, `TRIANGLES`, `INDICES`) and the filters an attribute stream may
//! have been through (`OCTAHEDRAL`, `QUATERNION`, `EXPONENTIAL`). A stream says nothing about its own
//! length: the file declares `count` elements of `byteStride` bytes, and [`Packed::unpack`] refuses a
//! count its bytes cannot hold before it allocates anything.

use serde_json::Value;

use super::{KIND, idx};
use crate::{Error, Result, malformed};

pub(super) const EXTENSION: &str = "EXT_meshopt_compression";

/// Elements whose deltas are packed together.
const GROUP: usize = 16;

/// The extension object of a buffer or buffer view.
pub(super) fn extension(v: &Value) -> Option<&Value> {
    v.get("extensions")?.get(EXTENSION)
}

/// Whether a buffer only stands in for the unpacked views, for readers without the extension.
pub(super) fn is_fallback(buffer: &Value) -> bool {
    extension(buffer).and_then(|e| e.get("fallback")).and_then(Value::as_bool) == Some(true)
}

#[derive(Clone, Copy)]
enum Mode {
    Attributes,
    Triangles,
    Indices,
}

#[derive(Clone, Copy)]
enum Filter {
    None,
    Octahedral,
    Quaternion,
    Exponential,
}

/// A compressed buffer view, as the file declares it.
pub(super) struct Packed {
    pub(super) buffer: usize,
    pub(super) offset: usize,
    pub(super) len: usize,
    /// Bytes it unpacks to.
    pub(super) unpacked: usize,
    mode: Mode,
    filter: Filter,
    count: usize,
    /// Bytes of an element, and the stride of the view it unpacks to.
    pub(super) stride: usize,
}

impl Packed {
    pub(super) fn new(e: &Value) -> Result<Packed> {
        let need = |k: &str| idx(e, k).ok_or_else(|| malformed(KIND, format!("a compressed bufferView without a valid `{k}`")));
        let unknown = |what: &str, name: &str| Error::Unsupported(format!("glTF: {EXTENSION} {what} {}", name.chars().take(32).collect::<String>()));
        let mode = match e.get("mode").and_then(Value::as_str).unwrap_or("") {
            "ATTRIBUTES" => Mode::Attributes,
            "TRIANGLES" => Mode::Triangles,
            "INDICES" => Mode::Indices,
            m => return Err(unknown("mode", m)),
        };
        let filter = match e.get("filter").and_then(Value::as_str).unwrap_or("NONE") {
            "NONE" => Filter::None,
            "OCTAHEDRAL" => Filter::Octahedral,
            "QUATERNION" => Filter::Quaternion,
            "EXPONENTIAL" => Filter::Exponential,
            f => return Err(unknown("filter", f)),
        };
        let (count, stride) = (need("count")?, need("byteStride")?);
        let fits = match (mode, filter) {
            (Mode::Attributes, Filter::None | Filter::Exponential) => (4..=256).contains(&stride) && stride.is_multiple_of(4),
            (Mode::Attributes, Filter::Octahedral) => matches!(stride, 4 | 8),
            (Mode::Attributes, Filter::Quaternion) => stride == 8,
            (Mode::Triangles, Filter::None) => matches!(stride, 2 | 4) && count.is_multiple_of(3),
            (Mode::Indices, Filter::None) => matches!(stride, 2 | 4),
            _ => false,
        };
        let unpacked = count.checked_mul(stride).filter(|_| fits);
        Ok(Packed {
            buffer: need("buffer")?,
            offset: idx(e, "byteOffset").unwrap_or(0),
            len: need("byteLength")?,
            unpacked: unpacked.ok_or_else(|| malformed(KIND, format!("a compressed bufferView of {count} elements of {stride} bytes")))?,
            mode,
            filter,
            count,
            stride,
        })
    }

    /// The bytes the view holds uncompressed.
    pub(super) fn unpack(&self, data: &[u8]) -> Result<Vec<u8>> {
        let unpacked = match self.mode {
            Mode::Attributes => attributes(data, self.count, self.stride),
            Mode::Triangles => triangles(data, self.count, self.stride),
            Mode::Indices => indices(data, self.count, self.stride),
        };
        let mut out = unpacked.ok_or_else(|| malformed(KIND, "a compressed bufferView does not unpack to what it declares"))?;
        match self.filter {
            Filter::None => {}
            Filter::Octahedral if self.stride == 4 => out.as_chunks_mut::<4>().0.iter_mut().for_each(octahedral_bytes),
            Filter::Octahedral => out.as_chunks_mut::<8>().0.iter_mut().for_each(octahedral_words),
            Filter::Quaternion => out.as_chunks_mut::<8>().0.iter_mut().for_each(quaternion),
            Filter::Exponential => out.as_chunks_mut::<4>().0.iter_mut().for_each(exponential),
        }
        Ok(out)
    }
}

/// The first `n` bytes of `data`, which moves on past them.
fn take<'a>(data: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, rest) = data.split_at_checked(n)?;
    *data = rest;
    Some(head)
}

/// The stream between its header byte, which must be `header`, and its last `tail` bytes; and those.
fn frame(data: &[u8], header: u8, tail: usize) -> Option<(&[u8], &[u8])> {
    let (first, rest) = data.split_first()?;
    if *first != header {
        return None;
    }
    rest.split_at_checked(rest.len().checked_sub(tail)?)
}

fn unzigzag(v: u32) -> u32 {
    (v >> 1) ^ (v & 1).wrapping_neg()
}

/// Bytes that hold two bits for every group of `elements`.
fn mode_bytes(elements: usize) -> usize {
    elements.div_ceil(GROUP).div_ceil(4)
}

/// Mode 0. Elements come in blocks; in a block each byte of the element has a stream of its own, of
/// differences to the same byte of the element before.
fn attributes(data: &[u8], count: usize, stride: usize) -> Option<Vec<u8>> {
    let (mut body, tail) = frame(data, 0xA0, stride.max(32))?;
    let per_block = ((8192 / stride) & !(GROUP - 1)).min(256);
    // The element before the first one is at the end of the padded tail.
    let mut before = tail.get(tail.len() - stride..)?.to_vec();
    let least = (count / per_block).checked_mul(mode_bytes(per_block))?.checked_add(mode_bytes(count % per_block))?.checked_mul(stride)?;
    if least > body.len() {
        return None;
    }
    let mut out = vec![0; count * stride];
    for block in out.chunks_mut(per_block * stride) {
        let elements = block.len() / stride;
        for (k, value) in before.iter_mut().enumerate() {
            let modes = take(&mut body, mode_bytes(elements))?;
            let mut slots = block.iter_mut().skip(k).step_by(stride);
            for g in 0..elements.div_ceil(GROUP) {
                let mode = modes.get(g / 4)? >> (g % 4 * 2) & 3;
                // A last group that is not full still stores all its deltas.
                for (delta, slot) in deltas(&mut body, mode)?.into_iter().zip(&mut slots) {
                    *value = value.wrapping_add(unzigzag(u32::from(delta)) as u8);
                    *slot = *value;
                }
            }
        }
    }
    body.is_empty().then_some(out)
}

/// The deltas of one group: none stored, two or four bits each with the ones that do not fit as bytes
/// after them, or a byte each.
fn deltas(data: &mut &[u8], mode: u8) -> Option<[u8; GROUP]> {
    let bits = match mode {
        0 => return Some([0; GROUP]),
        1 => 2,
        2 => 4,
        _ => return take(data, GROUP)?.try_into().ok(),
    };
    let packed = take(data, GROUP * bits / 8)?;
    let escape = (1u8 << bits) - 1;
    let mut out = [0; GROUP];
    for (i, slot) in out.iter_mut().enumerate() {
        // From the highest bits of a byte to the lowest.
        let value = packed.get(i * bits / 8)? >> (8 - bits - i * bits % 8) & escape;
        *slot = if value == escape { *take(data, 1)?.first()? } else { value };
    }
    Some(out)
}

/// The last sixteen things pushed, the newest one at 0.
struct Recent<T> {
    items: [T; 16],
    next: usize,
}

impl<T: Copy + Default> Recent<T> {
    fn new() -> Recent<T> {
        Recent { items: [T::default(); 16], next: 0 }
    }

    fn push(&mut self, item: T) {
        self.items[self.next % 16] = item;
        self.next = (self.next + 1) % 16;
    }

    fn get(&self, back: u8) -> T {
        self.items[(self.next + 15 - usize::from(back % 16)) % 16]
    }
}

/// An unsigned LEB128 number of up to 32 bits.
fn varint(data: &mut &[u8]) -> Option<u32> {
    let mut v = 0;
    for shift in (0..35).step_by(7) {
        let byte = *take(data, 1)?.first()?;
        v |= u32::from(byte & 0x7F) << shift;
        if byte < 0x80 {
            return Some(v);
        }
    }
    None
}

/// Write `index` into a slot of two or four bytes.
fn put(slot: &mut [u8], index: u32) -> Option<()> {
    if slot.len() == 2 {
        slot.copy_from_slice(&u16::try_from(index).ok()?.to_le_bytes())
    } else {
        slot.copy_from_slice(&index.to_le_bytes())
    }
    Some(())
}

/// What decoding a triangle list keeps from one triangle to the next.
struct Triangles<'a> {
    extra: &'a [u8],
    table: &'a [u8],
    edges: Recent<(u32, u32)>,
    vertices: Recent<u32>,
    /// The lowest index that no triangle has used yet.
    next: u32,
    /// The last index that was stored as a difference.
    last: u32,
}

impl Triangles<'_> {
    fn fresh(&mut self) -> u32 {
        let v = self.next;
        self.next = v.wrapping_add(1);
        v
    }

    fn stored(&mut self) -> Option<u32> {
        self.last = self.last.wrapping_add(unzigzag(varint(&mut self.extra)?));
        Some(self.last)
    }

    /// A corner by its four bits: the next fresh vertex, a recent one, or one stored in full where
    /// that is allowed; and whether it is new to the list of recent ones.
    fn corner(&mut self, bits: u8, may_store: bool) -> Option<(u32, bool)> {
        Some(match bits {
            0 => (self.fresh(), true),
            15 if may_store => (self.stored()?, true),
            back => (self.vertices.get(back - 1), false),
        })
    }

    fn triangle(&mut self, code: u8) -> Option<[u32; 3]> {
        let (high, low) = (code >> 4, code & 15);
        if high < 15 {
            return self.on_an_edge(high, low);
        }
        let stored = low >= 14;
        let corners = if stored { *take(&mut self.extra, 1)?.first()? } else { *self.table.get(usize::from(low))? };
        if stored && corners == 0 {
            self.next = 0;
        }
        let a = if low == 15 { self.stored()? } else { self.fresh() };
        let (b, new_b) = self.corner(corners >> 4, stored)?;
        let (c, new_c) = self.corner(corners & 15, stored)?;
        self.edges.push((b, a));
        self.edges.push((c, b));
        self.edges.push((a, c));
        self.vertices.push(a);
        if new_b {
            self.vertices.push(b);
        }
        if new_c {
            self.vertices.push(c);
        }
        Some([a, b, c])
    }

    /// A triangle that continues a recent edge with one more corner.
    fn on_an_edge(&mut self, edge: u8, corner: u8) -> Option<[u32; 3]> {
        let (a, b) = self.edges.get(edge);
        let (c, new) = match corner {
            0 => (self.fresh(), true),
            13 | 14 => {
                self.last = if corner == 13 { self.last.wrapping_sub(1) } else { self.last.wrapping_add(1) };
                (self.last, true)
            }
            15 => (self.stored()?, true),
            back => (self.vertices.get(back), false),
        };
        self.edges.push((c, b));
        self.edges.push((a, c));
        if new {
            self.vertices.push(c);
        }
        Some([a, b, c])
    }
}

/// Mode 1. One byte for each triangle, then what did not fit into it, then a table of common cases.
fn triangles(data: &[u8], count: usize, stride: usize) -> Option<Vec<u8>> {
    let (body, table) = frame(data, 0xE1, 16)?;
    let (codes, extra) = body.split_at_checked(count / 3)?;
    let mut state = Triangles { extra, table, edges: Recent::new(), vertices: Recent::new(), next: 0, last: 0 };
    let mut out = vec![0; count * stride];
    for (code, slots) in codes.iter().zip(out.chunks_exact_mut(3 * stride)) {
        for (index, slot) in state.triangle(*code)?.into_iter().zip(slots.chunks_exact_mut(stride)) {
            put(slot, index)?;
        }
    }
    state.extra.is_empty().then_some(out)
}

/// Mode 2. Each index is a difference to one of two that came before.
fn indices(data: &[u8], count: usize, stride: usize) -> Option<Vec<u8>> {
    let (mut body, _) = frame(data, 0xD1, 4)?;
    if count > body.len() {
        return None;
    }
    let mut last = [0u32; 2];
    let mut out = vec![0; count * stride];
    for slot in out.chunks_exact_mut(stride) {
        let v = varint(&mut body)?;
        let base = &mut last[(v & 1) as usize];
        *base = base.wrapping_add(unzigzag(v >> 1));
        put(slot, *base)?;
    }
    body.is_empty().then_some(out)
}

/// A unit vector from two octahedral coordinates and the number that stands for 1 in them, each
/// component times `max`.
fn unit_vector(x: f32, y: f32, one: f32, max: f32) -> [f32; 3] {
    // Dividing all three by `one` changes only the length, which is made 1 below.
    let z = one - x.abs() - y.abs();
    let fold = z.min(0.0);
    let (x, y) = (x - fold.copysign(x), y - fold.copysign(y));
    let scale = max / (x * x + y * y + z * z).sqrt();
    [x, y, z].map(|v| (v * scale).round())
}

fn octahedral_bytes(v: &mut [u8; 4]) {
    let [x, y, one, _] = v.map(|b| f32::from(b as i8));
    for (slot, value) in v.iter_mut().zip(unit_vector(x, y, one, 127.0)) {
        *slot = value as i8 as u8;
    }
}

fn words(v: &[u8; 8]) -> [i16; 4] {
    let mut out = [0; 4];
    for (slot, pair) in out.iter_mut().zip(v.as_chunks::<2>().0) {
        *slot = i16::from_le_bytes(*pair);
    }
    out
}

fn octahedral_words(v: &mut [u8; 8]) {
    let [x, y, one, _] = words(v).map(f32::from);
    for (slot, value) in v.as_chunks_mut::<2>().0.iter_mut().zip(unit_vector(x, y, one, 32_767.0)) {
        *slot = (value as i16).to_le_bytes();
    }
}

/// A unit quaternion from its three smaller components. The fourth value holds the number that stands
/// for 1 in them, and in its two lowest bits which component was left out.
fn quaternion(v: &mut [u8; 8]) {
    let [x, y, z, last] = words(v);
    let scale = std::f32::consts::FRAC_1_SQRT_2 / f32::from(last | 3);
    let [x, y, z] = [x, y, z].map(|c| f32::from(c) * scale);
    let largest = (1.0 - x * x - y * y - z * z).max(0.0).sqrt();
    let left_out = usize::from((last & 3) as u8);
    let out = v.as_chunks_mut::<2>().0;
    for (i, value) in [largest, x, y, z].into_iter().enumerate() {
        out[(left_out + i) % 4] = ((value * 32_767.0).round() as i16).to_le_bytes();
    }
}

/// A float from a signed exponent of 8 bits and a signed mantissa of 24.
fn exponential(v: &mut [u8; 4]) {
    let packed = i32::from_le_bytes(*v);
    let (exponent, mantissa) = (packed >> 24, packed << 8 >> 8);
    *v = ((f64::from(mantissa) * 2f64.powi(exponent)) as f32).to_le_bytes();
}

#[cfg(test)]
mod tests;
