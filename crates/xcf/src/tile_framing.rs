//! Frame the encoded tiles of the first level. Derived independently from the
//! published [XCF format specification](https://developer.gimp.org/core/standards/xcf/),
//! using "XCF file", "Basic data types", "Pixel data: Tiles", "The hierarchy
//! structure", and "Levels". The tests use original synthetic byte sequences.
//!
//! The first level stores one big-endian, file-relative pointer per tile and
//! a zero terminator. Its tile data is contiguous and in tile order. Structures
//! can appear on either side of that data, so the first tile selects the span
//! between the known structures. Each following pointer ends the preceding
//! tile. For the final tile, the span limit gives the decoder an upper bound.
//! The hierarchy range supplied by the caller covers its fixed fields through
//! the first level pointer. Optional dummy levels play no part in framing.

use std::ops::Range;

use crate::{Error, Result, invalid};

pub(super) struct TileFrames(Vec<Range<usize>>);

impl TileFrames {
    pub(super) fn ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.0.iter().cloned()
    }
}

pub(super) fn read(
    file: &[u8],
    hierarchy_header: Range<usize>,
    level_start: usize,
    pointer_bytes: usize,
    tile_count: usize,
    keep_going: &dyn Fn() -> bool,
) -> Result<TileFrames> {
    if !keep_going() {
        return Err(Error::Cancelled);
    }
    if !matches!(pointer_bytes, 4 | 8) {
        return Err(invalid("invalid XCF pointer width"));
    }
    if hierarchy_header.is_empty() || hierarchy_header.end > file.len() || level_start == 0 {
        return Err(invalid("invalid XCF hierarchy or level position"));
    }

    // After the width and height, the level holds all tile pointers and one terminator.
    let table_start = level_start.checked_add(8).ok_or_else(|| invalid("XCF tile table offset overflows"))?;
    let level_end = tile_count
        .checked_add(1)
        .and_then(|entries| entries.checked_mul(pointer_bytes))
        .and_then(|table_bytes| table_start.checked_add(table_bytes))
        .ok_or_else(|| invalid("XCF tile table size overflows"))?;
    let table = file.get(table_start..level_end).ok_or_else(|| invalid("truncated XCF tile table"))?;
    if level_start < hierarchy_header.end && hierarchy_header.start < level_end {
        return Err(invalid("XCF level overlaps the hierarchy header"));
    }

    let mut pointers = table.chunks_exact(pointer_bytes);
    let terminator = pointers.next_back().ok_or_else(|| invalid("missing XCF tile table terminator"))?;
    if terminator.iter().any(|&byte| byte != 0) {
        return Err(invalid("missing XCF tile table terminator"));
    }

    let first_pointer = pointers.next().ok_or_else(|| invalid("empty XCF tile table"))?;
    let mut start = tile_offset(first_pointer, file.len())?;
    let mut limit = file.len();
    for structure in [hierarchy_header, level_start..level_end] {
        if structure.contains(&start) {
            return Err(invalid("XCF tile starts inside hierarchy or level metadata"));
        }
        if start < structure.start {
            limit = limit.min(structure.start);
        }
    }

    let mut ranges = Vec::new();
    ranges.try_reserve_exact(tile_count).map_err(|_| invalid("XCF tile range allocation failed"))?;
    for pointer in pointers {
        if !keep_going() {
            return Err(Error::Cancelled);
        }
        let end = tile_offset(pointer, limit)?;
        if end <= start {
            return Err(invalid("XCF tile pointers are out of order or duplicated"));
        }
        ranges.push(start..end);
        start = end;
    }
    ranges.push(start..limit);
    Ok(TileFrames(ranges))
}

fn tile_offset(bytes: &[u8], limit: usize) -> Result<usize> {
    // The caller splits the pointer table using its validated 4- or 8-byte width.
    let offset = bytes.iter().fold(0u64, |value, &byte| (value << 8) | u64::from(byte));
    let offset = usize::try_from(offset).map_err(|_| invalid("XCF tile offset is not addressable"))?;
    if (1..limit).contains(&offset) { Ok(offset) } else { Err(invalid("XCF tile offset is outside the data span")) }
}

#[cfg(test)]
mod tests;
