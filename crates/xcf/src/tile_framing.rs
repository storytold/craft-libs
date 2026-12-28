use std::ops::Range;

use crate::{Error, Result, invalid};

pub(super) struct TileFrames {
    ranges: Vec<Range<usize>>,
}

impl TileFrames {
    pub(super) fn ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.ranges.iter().cloned()
    }

    /// The primary tile stream must occupy a single gap between owner records.
    /// Its last frame has only an upper bound, so trim that bound at the next record.
    pub(super) fn exclude_owner(&mut self, owner: &Range<usize>) -> Result<()> {
        let first = self.ranges.first().ok_or_else(|| invalid("missing first tile"))?.start;
        let last = self.ranges.last_mut().ok_or_else(|| invalid("missing last tile"))?;
        if first < owner.end && owner.start <= last.start {
            return Err(invalid("tile stream overlaps a source record"));
        }
        if last.start < owner.start {
            last.end = last.end.min(owner.start);
        }
        Ok(())
    }

    /// Only a corroborated unused level can shorten an input. An exact raw
    /// span between consecutive primary pointers already accounts for every
    /// byte, so an unused pointer inside such a span cannot displace its pixels.
    pub(super) fn bound_dummy(&mut self, dummy: Range<usize>, raw_size: impl FnOnce(usize) -> Option<usize>) {
        let index = self.ranges.partition_point(|frame| frame.end <= dummy.start);
        let has_next = index + 1 < self.ranges.len();
        let Some(frame) = self.ranges.get(index) else { return };
        if frame.start < dummy.start && has_next && raw_size(index) == Some(frame.len()) {
            return;
        }
        for frame in self.ranges.iter_mut().skip(index).take_while(|frame| frame.start < dummy.end) {
            frame.end = dummy.start.max(frame.start);
        }
    }
}

pub(super) fn level_end(level_start: usize, pointer_bytes: usize, tile_count: usize) -> Result<usize> {
    let table_start = level_start.checked_add(8).ok_or_else(|| invalid("XCF tile table offset overflows"))?;
    tile_count
        .checked_add(1)
        .and_then(|entries| entries.checked_mul(pointer_bytes))
        .and_then(|table_bytes| table_start.checked_add(table_bytes))
        .ok_or_else(|| invalid("XCF tile table size overflows"))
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
    if !matches!(pointer_bytes, 4 | 8) || tile_count == 0 {
        return Err(invalid("invalid XCF level pointer width or tile count"));
    }

    if hierarchy_header.start == 0 || hierarchy_header.is_empty() || hierarchy_header.end > file.len() || level_start == 0 {
        return Err(invalid("invalid XCF hierarchy or level offset"));
    }

    let table_start = level_start.checked_add(8).ok_or_else(|| invalid("XCF level offset overflow"))?;
    let table_size =
        tile_count.checked_add(1).and_then(|count| count.checked_mul(pointer_bytes)).ok_or_else(|| invalid("XCF tile table size overflow"))?;
    let level_end = table_start.checked_add(table_size).ok_or_else(|| invalid("XCF tile table end overflow"))?;
    let level_header = level_start..level_end;
    if hierarchy_header.start < level_header.end && level_header.start < hierarchy_header.end {
        return Err(invalid("XCF hierarchy and level headers overlap"));
    }

    let mut entries = file.get(table_start..level_end).ok_or_else(|| invalid("truncated XCF tile table"))?.chunks_exact(pointer_bytes);
    let terminator = entries.next_back().ok_or_else(|| invalid("missing XCF tile table terminator"))?;
    if terminator.iter().any(|&byte| byte != 0) {
        return Err(invalid("invalid XCF tile table terminator"));
    }

    let first = entries.next().ok_or_else(|| invalid("missing first XCF tile pointer")).and_then(read_pointer)?;
    if first == 0 || first >= file.len() {
        return Err(invalid("first XCF tile offset is outside the file"));
    }

    // A drawable's tile data must be contiguous. It can only occupy
    // the gap containing the first tile, bounded by headers or EOF.
    let mut limit = file.len();
    for header in [hierarchy_header, level_header] {
        if header.contains(&first) {
            return Err(invalid("first XCF tile starts inside a header"));
        }
        if first < header.start {
            limit = limit.min(header.start);
        }
    }

    let mut ranges = Vec::new();
    let mut start = first;
    for entry in entries {
        if !keep_going() {
            return Err(Error::Cancelled);
        }
        let next = read_pointer(entry)?;
        if next <= start || next >= limit {
            return Err(invalid("XCF tile offsets are not ascending within one data region"));
        }
        push_range(&mut ranges, start..next)?;
        start = next;
    }
    if !keep_going() {
        return Err(Error::Cancelled);
    }
    push_range(&mut ranges, start..limit)?;
    Ok(TileFrames { ranges })
}

fn read_pointer(bytes: &[u8]) -> Result<usize> {
    let raw = match *bytes {
        [a, b, c, d] => u64::from(u32::from_be_bytes([a, b, c, d])),
        [a, b, c, d, e, f, g, h] => u64::from_be_bytes([a, b, c, d, e, f, g, h]),
        _ => return Err(invalid("invalid XCF pointer width")),
    };
    usize::try_from(raw).map_err(|_| invalid("XCF tile offset cannot be represented"))
}

fn push_range(ranges: &mut Vec<Range<usize>>, range: Range<usize>) -> Result<()> {
    // Grow only as valid pointers are consumed, up to the file-backed table size.
    ranges.try_reserve(1).map_err(|_| invalid("cannot allocate XCF tile ranges"))?;
    ranges.push(range);
    Ok(())
}

#[cfg(test)]
mod tests;
