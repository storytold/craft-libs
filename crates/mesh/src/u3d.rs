//! Universal 3D, from ECMA-363, fourth edition (June 2007), clauses 9–10.
//!
//! <https://ecma-international.org/wp-content/uploads/ECMA-363_4th_edition_june_2007.pdf>
//! The reader reconstructs geometry before converting it to the shared scene. It never opens
//! external resources or executes metadata actions. Input, retained storage and decoding work
//! are bounded across the whole file, not separately for every block or mesh.
mod bits;
mod mesh;
mod metadata;
mod progressive;
mod resources;
mod scene;

use crate::{Error, Limits, Result, Scene};
use bits::Reader;
use scene::State;

/// Default deterministic work allowance (symbols, adjacency visits and prediction steps).
pub const DEFAULT_WORK_LIMIT: usize = 100_000_000;
/// Hard stack-safety ceiling; a caller may lower it through [`Limits::max_depth`].
pub const MAX_MODIFIER_DEPTH: usize = 64;

fn malformed(message: impl std::fmt::Display) -> Error {
    crate::malformed("U3D", message)
}
fn large(message: impl std::fmt::Display) -> Error {
    crate::too_large("U3D", message)
}
fn unsupported(message: impl std::fmt::Display) -> Error {
    Error::Unsupported(format!("U3D: {message}"))
}

struct Budget {
    remaining_bytes: usize,
    remaining_work: usize,
    blocks: usize,
    pools: [usize; 6],
    declared_parts: usize,
    output: [usize; 5],
}
impl Budget {
    fn bytes(&mut self, n: usize) -> Result<()> {
        self.remaining_bytes = self.remaining_bytes.checked_sub(n).ok_or_else(|| large("decoded storage allowance exhausted"))?;
        Ok(())
    }
    fn work(&mut self, n: usize) -> Result<()> {
        self.remaining_work = self.remaining_work.checked_sub(n).ok_or_else(|| large("decoding work allowance exhausted"))?;
        Ok(())
    }
    fn parts(&mut self, n: usize, limits: &Limits) -> Result<()> {
        self.declared_parts = self.declared_parts.checked_add(n).filter(|v| *v <= limits.max_parts).ok_or_else(|| large("total shading count"))?;
        Ok(())
    }
    /// Output pools can grow when independent corner colours or per-instance materials split a mesh.
    fn output(&mut self, counts: [usize; 5], limits: &Limits) -> Result<()> {
        let ceilings = [limits.max_vertices, limits.max_vertices, limits.max_vertices, limits.max_parts, limits.max_triangles];
        for ((total, count), ceiling) in self.output.iter_mut().zip(counts).zip(ceilings) {
            *total = total.checked_add(count).filter(|v| *v <= ceiling).ok_or_else(|| large("expanded scene exceeds its geometry limits"))?;
        }
        Ok(())
    }
    fn pools(&mut self, counts: [usize; 6], limits: &Limits) -> Result<()> {
        for (i, (total, n)) in self.pools.iter_mut().zip(counts).enumerate() {
            let limit = if i == 0 { limits.max_triangles } else { limits.max_vertices };
            *total = total.checked_add(n).filter(|v| *v <= limit).ok_or_else(|| large("total geometry count exceeds the limit"))?;
        }
        Ok(())
    }
}

fn reserve<T>(out: &mut Vec<T>, additional: usize, budget: &mut Budget) -> Result<()> {
    let needed = out.len().checked_add(additional).ok_or_else(|| large("array length overflow"))?;
    if needed > out.capacity() {
        let capacity = needed.max(out.capacity().saturating_mul(2)).max(4);
        budget.bytes((capacity - out.capacity()).checked_mul(std::mem::size_of::<T>()).ok_or_else(|| large("array size overflow"))?)?;
        out.try_reserve_exact(capacity - out.len()).map_err(|_| large("array allocation refused"))?;
    }
    Ok(())
}
fn push<T>(out: &mut Vec<T>, value: T, budget: &mut Budget) -> Result<()> {
    reserve(out, 1, budget)?;
    out.push(value);
    Ok(())
}

struct Block<'a> {
    kind: u32,
    data: &'a [u8],
    end: usize,
}
fn block<'a>(bytes: &'a [u8], at: usize, budget: &mut Budget) -> Result<Block<'a>> {
    budget.work(1)?;
    budget.blocks = budget.blocks.checked_add(1).filter(|n| *n <= 100_000).ok_or_else(|| large("too many blocks"))?;
    let header_end = at.checked_add(12).ok_or_else(|| malformed("block extent overflow"))?;
    let header = bytes.get(at..header_end).ok_or_else(|| malformed("truncated block header"))?;
    let mut words = header.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b));
    let kind = words.next().ok_or_else(|| malformed("missing block type"))?;
    let data_size = words.next().ok_or_else(|| malformed("missing data size"))? as usize;
    let meta_size = words.next().ok_or_else(|| malformed("missing metadata size"))? as usize;
    let data_end = header_end.checked_add(data_size).ok_or_else(|| malformed("block extent overflow"))?;
    let meta_start = data_end.checked_add((4 - data_size % 4) % 4).ok_or_else(|| malformed("block extent overflow"))?;
    let meta_end = meta_start.checked_add(meta_size).ok_or_else(|| malformed("block extent overflow"))?;
    let end = meta_end.checked_add((4 - meta_size % 4) % 4).ok_or_else(|| malformed("block extent overflow"))?;
    let data = bytes.get(header_end..data_end).ok_or_else(|| malformed("truncated block data"))?;
    for range in [data_end..meta_start, meta_end..end] {
        let padding = bytes.get(range).ok_or_else(|| malformed("truncated block padding"))?;
        if padding.iter().any(|v| *v != 0) {
            return Err(malformed("nonzero block padding"));
        }
    }
    let meta = bytes.get(meta_start..meta_end).ok_or_else(|| malformed("truncated metadata"))?;
    metadata::validate(meta, budget)?;
    Ok(Block { kind, data, end })
}

/// Read self-contained U3D bytes; preserves the file's coordinate system and unit scale.
/// Unsupported geometry is an error, not a successful empty or incomplete mesh.
pub fn read(bytes: &[u8], limits: &Limits) -> Result<Scene> {
    read_with_work_limit(bytes, limits, DEFAULT_WORK_LIMIT)
}

/// [`read`] with a deterministic work allowance, including compressed symbols and graph work.
/// Storage is conservatively charged cumulatively, including temporary conversion storage.
pub(crate) fn read_with_work_limit(bytes: &[u8], limits: &Limits, work_limit: usize) -> Result<Scene> {
    if bytes.len() > limits.max_data_bytes {
        return Err(large("input exceeds data limit"));
    }
    let mut budget =
        Budget { remaining_bytes: limits.max_data_bytes, remaining_work: work_limit, blocks: 0, pools: [0; 6], declared_parts: 0, output: [0; 5] };
    let first = block(bytes, 0, &mut budget)?;
    if first.kind != 0x0044_3355 {
        return Err(malformed("missing file header"));
    }
    let mut h = Reader::new(first.data, true, &mut budget)?;
    let major = h.u16()? as i16;
    let _minor = h.u16()?;
    if major > 0 {
        return Err(unsupported("file format version"));
    }
    let profile = h.u32()?;
    if profile & !0x0e != 0 {
        return Err(unsupported("profile flags"));
    }
    let declared = h.u32()? as usize;
    // Bytes after the declared File Size (padding from a container, say) are reported and not
    // read; a stream shorter than its File Size is cut and remains an error.
    let size = usize::try_from(h.u64()?)
        .ok()
        .filter(|size| *size >= first.end && *size <= bytes.len() && declared >= first.end && declared <= *size)
        .ok_or_else(|| malformed("file or declaration size does not match the stream"))?;
    let trailing = bytes.len() - size;
    let bytes = bytes.get(..size).ok_or_else(|| malformed("file size"))?;
    if h.u32()? != 106 {
        return Err(unsupported("string encoding other than UTF-8"));
    }
    let units = if profile & 8 != 0 {
        let units = h.f64()?;
        if units <= 0.0 {
            return Err(malformed("unit scale must be positive"));
        }
        Some(units)
    } else {
        None
    };
    h.finish()?;
    let no_compression = profile & 4 != 0;
    let mut state = State::default();
    let mut at = first.end;
    while at < bytes.len() {
        let b = block(bytes, at, &mut budget)?;
        if at < declared && b.end > declared {
            return Err(malformed("declaration boundary cuts a block"));
        }
        at = b.end;
        consume(&b, &mut state, no_compression, limits, &mut budget, None, 0)?;
    }
    let mut scene = state.finish(limits, &mut budget, units)?;
    if trailing > 0 {
        let message = format!("U3D: {trailing} bytes after the declared file size were not read");
        budget.bytes(message.len())?;
        push(&mut scene.warnings, message, &mut budget)?;
    }
    Ok(scene)
}

fn consume(
    b: &Block<'_>,
    state: &mut State,
    plain: bool,
    limits: &Limits,
    budget: &mut Budget,
    chain: Option<(&str, u32)>,
    depth: usize,
) -> Result<()> {
    if depth > limits.max_depth.min(MAX_MODIFIER_DEPTH) {
        return Err(large("modifier chains too deeply nested"));
    }
    if b.kind == 0xffff_ff14 {
        let mut r = Reader::new(b.data, plain, budget)?;
        let name = r.string()?;
        let palette = r.u32()?;
        if palette > 2 {
            return Err(malformed("invalid modifier chain type"));
        }
        let flags = r.u32()?;
        if flags & !3 != 0 {
            return Err(unsupported("modifier chain flags"));
        }
        if flags & 1 != 0 {
            r.vector::<4>()?;
        }
        if flags & 2 != 0 {
            r.vector::<6>()?;
        }
        while r.byte_position()? % 4 != 0 {
            if r.u8()? != 0 {
                return Err(malformed("nonzero chain padding"));
            }
        }
        let count = r.u32()? as usize;
        let mut at = r.byte_position()?;
        if count > b.data.len().saturating_sub(at) / 12 {
            return Err(malformed("modifier count exceeds the block"));
        }
        for _ in 0..count {
            let nested = block(b.data, at, budget)?;
            at = nested.end;
            consume(&nested, state, plain, limits, budget, Some((&name, palette)), depth + 1)?;
        }
        if at != b.data.len() {
            return Err(malformed("trailing modifier chain data"));
        }
        return Ok(());
    }
    let mut r = Reader::new(b.data, plain, budget)?;
    if b.kind == 0xffff_ff15 {
        // §9.4.4 priorities order a progressive download and do not change the scene. Files from
        // an independent encoder begin with a priority of 0, which §9.4.4.1 does not allow, so the
        // value is read and never checked.
        r.u32()?;
    } else {
        state.consume(b.kind, &mut r, limits, chain)?;
    }
    r.finish()
}
