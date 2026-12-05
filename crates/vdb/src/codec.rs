//! Node value buffers: the per-node inactive-value encoding byte, the optional selection mask,
//! and the (optionally zlib-compressed, optionally half-float) value chunk.

use crate::bytes::{Cursor, Put, bit, count_on};
use crate::value::{Value, f16_to_f32, f32_to_f16, round_to_half};
use crate::{Result, VdbError};

/// Grid compression flag: value chunks are zlib streams.
pub(crate) const COMPRESS_ZIP: u32 = 0x1;
/// Grid compression flag: only active values are stored, inactive ones are rebuilt.
pub(crate) const COMPRESS_ACTIVE_MASK: u32 = 0x2;
/// Grid compression flag: value chunks are Blosc containers (not decoded by this crate).
pub(crate) const COMPRESS_BLOSC: u32 = 0x4;

/// Per-node encoding of the inactive values, the byte before every value buffer.
pub(crate) mod inactive {
    /// Inactive values are all the background (or there are none).
    pub(crate) const BACKGROUND: u8 = 0;
    /// Inactive values are all minus the background.
    pub(crate) const MINUS_BACKGROUND: u8 = 1;
    /// Inactive values all equal one stored value.
    pub(crate) const ONE_VALUE: u8 = 2;
    /// A selection mask chooses between minus background (off) and background (on).
    pub(crate) const MASK_BACKGROUNDS: u8 = 3;
    /// A selection mask chooses between one stored value (off) and the background (on).
    pub(crate) const MASK_ONE_VALUE: u8 = 4;
    /// A selection mask chooses between two stored values.
    pub(crate) const MASK_TWO_VALUES: u8 = 5;
    /// Every value, active or not, is stored.
    pub(crate) const ALL_VALUES: u8 = 6;
}

/// What one grid's value buffers share while being read.
pub(crate) struct ReadCtx<T: Value> {
    pub(crate) compression: u32,
    pub(crate) half: bool,
    pub(crate) background: T,
}

/// Running allowances for one file, shared by all its grids.
#[derive(Debug, Clone)]
pub(crate) struct Budget {
    pub(crate) decompressed_bytes: u64,
    pub(crate) voxels: u64,
    pub(crate) internal_nodes: u64,
    pub(crate) tiles: u64,
}

impl Budget {
    pub(crate) fn take(left: &mut u64, n: u64, what: &'static str) -> Result<()> {
        *left = left.checked_sub(n).ok_or(VdbError::LimitExceeded(what))?;
        Ok(())
    }
}

/// Reads one value stored as full `f32` components.
pub(crate) fn read_full_value<T: Value>(cur: &mut Cursor<'_>) -> Result<T> {
    let mut c = [0f32; 3];
    let n = T::COMPONENTS.min(3);
    for slot in c.iter_mut().take(n) {
        *slot = cur.f32()?;
    }
    T::from_components(c.get(..n).unwrap_or(&[])).ok_or(VdbError::Malformed("value component count"))
}

/// Writes one value as full `f32` components.
pub(crate) fn put_full_value<T: Value>(out: &mut Vec<u8>, v: T) {
    let mut c = Vec::with_capacity(3);
    v.push_components(&mut c);
    for x in c {
        out.put_f32(x);
    }
}

/// Reads a chunk of `byte_len` decoded bytes.
fn read_chunk(cur: &mut Cursor<'_>, byte_len: usize, compression: u32, budget: &mut Budget) -> Result<Vec<u8>> {
    if compression & (COMPRESS_BLOSC | COMPRESS_ZIP) == 0 {
        return Ok(cur.bytes(byte_len)?.to_vec());
    }
    let stored = cur.i64()?;
    if stored <= 0 {
        // A non-positive size marks a chunk the writer kept uncompressed.
        let raw_len = usize::try_from(stored.unsigned_abs()).map_err(|_| VdbError::Malformed("chunk size"))?;
        if raw_len != byte_len {
            return Err(VdbError::Malformed("uncompressed chunk size does not match its node"));
        }
        return Ok(cur.bytes(raw_len)?.to_vec());
    }
    if compression & COMPRESS_BLOSC != 0 {
        return Err(VdbError::Unsupported("Blosc-compressed values (save the file with zip or no compression)".into()));
    }
    let packed_len = usize::try_from(stored).map_err(|_| VdbError::Malformed("chunk size"))?;
    if packed_len > cur.remaining() {
        return Err(VdbError::Truncated { offset: cur.pos() });
    }
    Budget::take(&mut budget.decompressed_bytes, byte_len as u64, "decompressed bytes")?;
    let packed = cur.bytes(packed_len)?;
    let out =
        miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(packed, byte_len).map_err(|e| VdbError::Decompress(format!("{:?}", e.status)))?;
    if out.len() != byte_len {
        return Err(VdbError::Decompress(format!("expected {byte_len} bytes, inflated {}", out.len())));
    }
    Ok(out)
}

/// Decodes `count` values from chunk bytes.
fn decode_values<T: Value>(raw: &[u8], half: bool) -> Result<Vec<T>> {
    let width = if half { 2 } else { 4 };
    let value_bytes = width * T::COMPONENTS;
    let mut out = Vec::with_capacity(raw.len() / value_bytes.max(1));
    let mut comps = Vec::with_capacity(T::COMPONENTS);
    for chunk in raw.chunks_exact(value_bytes) {
        comps.clear();
        for c in chunk.chunks_exact(width) {
            comps.push(match c {
                [a, b] => f16_to_f32(u16::from_le_bytes([*a, *b])),
                [a, b, d, e] => f32::from_le_bytes([*a, *b, *d, *e]),
                _ => return Err(VdbError::Malformed("value width")),
            });
        }
        out.push(T::from_components(&comps).ok_or(VdbError::Malformed("value component count"))?);
    }
    Ok(out)
}

/// Reads the value buffer of a node with `count` values (512 for a leaf, 4096 or 32768 for an
/// internal node), whose active bits are `value_mask`.
pub(crate) fn read_values<T: Value>(cur: &mut Cursor<'_>, count: usize, value_mask: &[u64], ctx: &ReadCtx<T>, budget: &mut Budget) -> Result<Vec<T>> {
    let encoding = cur.u8()?;
    if encoding > inactive::ALL_VALUES {
        return Err(VdbError::Malformed("unknown inactive-value encoding"));
    }
    let bg = ctx.background;
    let mut on_selected = bg;
    let mut off_selected = if encoding == inactive::BACKGROUND { bg } else { bg.negated() };
    if matches!(encoding, inactive::ONE_VALUE | inactive::MASK_ONE_VALUE | inactive::MASK_TWO_VALUES) {
        off_selected = read_full_value(cur)?;
        if encoding == inactive::MASK_TWO_VALUES {
            on_selected = read_full_value(cur)?;
        }
    }
    let selection = if matches!(encoding, inactive::MASK_BACKGROUNDS | inactive::MASK_ONE_VALUE | inactive::MASK_TWO_VALUES) {
        Some(cur.mask(count / 64)?)
    } else {
        None
    };
    let mask_compressed = ctx.compression & COMPRESS_ACTIVE_MASK != 0 && encoding != inactive::ALL_VALUES;
    let stored = if mask_compressed { count_on(value_mask).min(count) } else { count };
    let width = if ctx.half { 2 } else { 4 };
    let byte_len = stored.checked_mul(width * T::COMPONENTS).ok_or(VdbError::LimitExceeded("value buffer size"))?;
    // A half-float buffer with no values has no chunk at all, not even a chunk header.
    let raw = if ctx.half && byte_len == 0 { Vec::new() } else { read_chunk(cur, byte_len, ctx.compression, budget)? };
    let values = decode_values::<T>(&raw, ctx.half)?;
    if values.len() != stored {
        return Err(VdbError::Malformed("value buffer length"));
    }
    if stored == count {
        return Ok(values);
    }
    let mut stored_iter = values.into_iter();
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let v = if bit(value_mask, i) {
            stored_iter.next().ok_or(VdbError::Malformed("too few active values"))?
        } else if selection.as_deref().is_some_and(|m| bit(m, i)) {
            on_selected
        } else {
            off_selected
        };
        out.push(v);
    }
    Ok(out)
}

/// How a grid's value buffers are written.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WriteCtx<T: Value> {
    pub(crate) zip: bool,
    pub(crate) half: bool,
    pub(crate) background: T,
}

fn put_chunk(out: &mut Vec<u8>, raw: &[u8], zip: bool) -> Result<()> {
    if !zip {
        out.extend_from_slice(raw);
        return Ok(());
    }
    let len = i64::try_from(raw.len()).map_err(|_| VdbError::Encode("value chunk too large".into()))?;
    let packed = if raw.is_empty() { Vec::new() } else { miniz_oxide::deflate::compress_to_vec_zlib(raw, 6) };
    if !packed.is_empty() && packed.len() < raw.len() {
        let packed_len = i64::try_from(packed.len()).map_err(|_| VdbError::Encode("value chunk too large".into()))?;
        out.put_i64(packed_len);
        out.extend_from_slice(&packed);
    } else {
        // Not worth compressing: a negative size says the bytes follow as they are.
        out.put_i64(-len);
        out.extend_from_slice(raw);
    }
    Ok(())
}

fn encode_values<T: Value>(values: &[T], half: bool) -> Vec<u8> {
    let mut comps = Vec::with_capacity(values.len() * T::COMPONENTS);
    for v in values {
        v.push_components(&mut comps);
    }
    let mut out = Vec::with_capacity(comps.len() * if half { 2 } else { 4 });
    for c in comps {
        if half {
            out.extend_from_slice(&f32_to_f16(c).to_le_bytes());
        } else {
            out.extend_from_slice(&c.to_le_bytes());
        }
    }
    out
}

/// Writes the value buffer of a node. `skip` marks slots whose value is irrelevant (internal
/// node slots that hold a child); they are not considered when choosing the inactive encoding.
/// Always uses active-mask compression: only active values are stored unless the inactive
/// values differ among themselves, in which case all values are.
pub(crate) fn write_values<T: Value>(out: &mut Vec<u8>, values: &[T], value_mask: &[u64], skip: Option<&[u64]>, ctx: &WriteCtx<T>) -> Result<()> {
    let bg = ctx.background;
    let mut inactive_value: Option<T> = None;
    let mut mixed = false;
    for (i, v) in values.iter().enumerate() {
        if bit(value_mask, i) || skip.is_some_and(|m| bit(m, i)) {
            continue;
        }
        match inactive_value {
            None => inactive_value = Some(*v),
            Some(first) if first.same_bits(*v) => {}
            Some(_) => {
                mixed = true;
                break;
            }
        }
    }
    let encoding = match (mixed, inactive_value) {
        (true, _) => inactive::ALL_VALUES,
        (false, None) => inactive::BACKGROUND,
        (false, Some(v)) if v.same_bits(bg) => inactive::BACKGROUND,
        (false, Some(v)) if v.same_bits(bg.negated()) => inactive::MINUS_BACKGROUND,
        (false, Some(_)) => inactive::ONE_VALUE,
    };
    out.put_u8(encoding);
    if let (inactive::ONE_VALUE, Some(v)) = (encoding, inactive_value) {
        put_full_value(out, if ctx.half { round_to_half(v) } else { v });
    }
    let raw = if encoding == inactive::ALL_VALUES {
        // Child slots hold zero, as the format expects.
        let all: Vec<T> = values.iter().enumerate().map(|(i, v)| if skip.is_some_and(|m| bit(m, i)) { T::zero() } else { *v }).collect();
        encode_values(&all, ctx.half)
    } else {
        let active: Vec<T> = values.iter().enumerate().filter(|(i, _)| bit(value_mask, *i)).map(|(_, v)| *v).collect();
        encode_values(&active, ctx.half)
    };
    if ctx.half && raw.is_empty() {
        // An empty half-float buffer is written as nothing, not as an empty chunk.
        return Ok(());
    }
    put_chunk(out, &raw, ctx.zip)
}
