//! Sebastiano Vigna's [PCHG.guide](https://vigna.di.unimi.it/amiga/PCHGLib14.lha)
//! (PCHGLib14.lha, Informal description and Formal specification) and the
//! [ILBM CMAP convention](https://wiki.amigaos.net/wiki/ILBM_IFF_Interleaved_Bitmap#CMAP).
//! [Compression and flag values](https://fileformats.org/image/retro/lbm/ilbm/chunks/#pchg).

use super::{CodecError, Header, bad, be16, be32, chunks, unsupported};

// The ordinary still reader tolerates some malformed tails. For PCHG, do
// not let a missing property, truncated child or second bitmap silently
// change which palette gets applied to a row.
pub(super) fn read<'a>(file: &'a [u8], h: &Header, cmap: Option<&[u8]>) -> Result<Option<Changes<'a>>, CodecError> {
    let mut end = 12;
    let mut data = None;
    for chunk in chunks(file) {
        end += 8 + chunk.data.len() + (chunk.data.len() & 1);
        if &chunk.id == b"PCHG" && data.replace(chunk.data).is_some() {
            return Err(bad("duplicate PCHG"));
        }
    }
    let Some(data) = data else {
        if file.get(end..).is_some_and(|rest| rest.starts_with(b"PCHG")) {
            return Err(bad("truncated PCHG or PCHG outside FORM"));
        }
        return Ok(None);
    };
    if end != file.len() || be32(file, 4).map(|n| n as usize) != Some(end - 8) {
        return Err(bad("inconsistent PCHG image length"));
    }
    if h.masking == 2 && h.transparent >= 1 << h.planes.min(8) {
        return Err(bad("PCHG transparent index exceeds plane depth"));
    }
    if h.chunky || h.planes > 8 {
        return Err(unsupported("PCHG requires indexed ILBM"));
    }
    let mut body = false;
    let mut bitmap = false;
    let mut palette = false;
    let mut viewport = false;
    for chunk in chunks(file) {
        let seen = match &chunk.id {
            b"BMHD" => &mut bitmap,
            b"CMAP" => &mut palette,
            b"CAMG" => {
                if chunk.data.len() != 4 || be32(chunk.data, 0).is_none_or(|m| m & 0x400 != 0) {
                    return Err(unsupported("invalid or dual-playfield PCHG viewport"));
                }
                &mut viewport
            }
            b"BODY" if !body => {
                body = true;
                continue;
            }
            b"BODY" | b"PCHG" if body => return Err(bad("duplicate BODY or late PCHG")),
            b"SHAM" | b"CTBL" | b"BEAM" | b"DYCP" | b"DEST" | b"CLUT" | b"DCOL" | b"XBMI" | b"CRNG" | b"DRNG" | b"CCRT" => {
                return Err(unsupported("PCHG with another palette, cycling or plane mapping"));
            }
            _ => continue,
        };
        if body || *seen {
            return Err(bad("duplicate or late PCHG image property"));
        }
        *seen = true;
    }
    let (entries, tail) = cmap.unwrap_or_default().as_chunks::<3>();
    if !tail.is_empty() || !(1 << h.planes..=256).contains(&entries.len()) {
        return Err(unsupported("PCHG requires a complete RGB palette of at most 256 entries"));
    }
    Changes::new(data, entries).map(Some)
}

// The cursor only moves forwards. Keep one palette and borrow the mask and
// remaining list bytes, regardless of the declared row and change counts.
pub(super) struct Changes<'a> {
    pub(super) palette: [[u8; 3]; 256],
    large: bool,
    start: i32,
    lines: usize,
    next: usize,
    mask: &'a [u8],
    lists: &'a [u8],
    min: usize,
    max: usize,
    peak: usize,
    expected: (usize, usize, usize),
}

impl<'a> Changes<'a> {
    fn new(data: &'a [u8], colors: &[[u8; 3]]) -> Result<Self, CodecError> {
        let word = |i| be16(data, i).ok_or_else(|| bad("truncated PCHG header"));
        if word(0)? != 0 {
            return Err(unsupported("compressed PCHG"));
        }
        let large = match word(2)? {
            1 => false,
            2 => true,
            _ => return Err(unsupported("unknown PCHG flags or undefined alpha")),
        };
        let start = i32::from(word(4)? as i16);
        let lines = usize::from(word(6)?);
        let changed = usize::from(word(8)?);
        let min = usize::from(word(10)?);
        let max = usize::from(word(12)?);
        let peak = usize::from(word(14)?);
        let total = u64::from(be32(data, 16).ok_or_else(|| bad("truncated PCHG header"))?);
        if changed == 0 || min > max || max >= colors.len() {
            return Err(bad("empty PCHG or register range outside CMAP"));
        }
        let (mask, lists) = data[20..].split_at_checked(lines.div_ceil(32) * 4).ok_or_else(|| bad("short PCHG line mask"))?;
        if mask.iter().map(|b| b.count_ones() as usize).sum::<usize>() != changed
            || (lines..mask.len() * 8).any(|n| mask[n / 8] & (0x80 >> (n % 8)) != 0)
        {
            return Err(bad("inconsistent PCHG line mask"));
        }
        // Two count bytes per changed line and exactly one item per write.
        if lists.len() as u64 != 2 * changed as u64 + total * if large { 6 } else { 2 } {
            return Err(bad("incorrect PCHG total or list length"));
        }
        let mut palette = [[0; 3]; 256];
        palette[..colors.len()].copy_from_slice(colors);
        Ok(Self { palette, large, start, lines, next: 0, mask, lists, min: usize::MAX, max: 0, peak: 0, expected: (min, max, peak) })
    }

    // Changes before row zero seed the first visible palette. Unchanged
    // rows, including rows beyond the mask, retain the last register values.
    pub(super) fn through(&mut self, y: i32) -> Result<(), CodecError> {
        while self.next < self.lines && self.start + self.next as i32 <= y {
            let n = self.next;
            self.next += 1;
            if self.mask[n / 8] & (0x80 >> (n % 8)) == 0 {
                continue;
            }
            let (counts, rest) = self.lists.split_first_chunk::<2>().ok_or_else(|| bad("missing PCHG line count"))?;
            let low = usize::from(counts[0]);
            let count = if self.large { usize::from(u16::from_be_bytes(*counts)) } else { low + usize::from(counts[1]) };
            if count == 0 {
                return Err(bad("empty PCHG change list"));
            }
            self.peak = self.peak.max(count);
            let size = if self.large { 6 } else { 2 };
            let (items, rest) = rest.split_at_checked(count * size).ok_or_else(|| bad("short PCHG change list"))?;
            self.lists = rest;
            for (i, item) in items.chunks_exact(size).enumerate() {
                let (register, rgb) = if self.large {
                    // The reserved alpha byte must be zero. Blue precedes green.
                    if item[2] != 0 {
                        return Err(unsupported("nonzero PCHG alpha"));
                    }
                    (usize::from(u16::from_be_bytes([item[0], item[1]])), [item[3], item[5], item[4]])
                } else {
                    let bank = if i < low { 0 } else { 16 };
                    (bank + usize::from(item[0] >> 4), [item[0] & 15, item[1] >> 4, item[1] & 15].map(|v| v * 17))
                };
                self.min = self.min.min(register);
                self.max = self.max.max(register);
                *self.palette.get_mut(register).ok_or_else(|| bad("PCHG register exceeds 255"))? = rgb;
            }
        }
        Ok(())
    }

    pub(super) fn finish(mut self) -> Result<(), CodecError> {
        // Also validate changes below the last visible scanline.
        self.through(i32::MAX)?;
        if !self.lists.is_empty() || (self.min, self.max, self.peak) != self.expected {
            return Err(bad("inconsistent PCHG register or line statistics"));
        }
        Ok(())
    }
}
