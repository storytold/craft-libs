//! Standalone dynamic and parented differencing VHD block tables.
use super::{Error, FOOTER, be_u32, be_u64, checksum};
use std::io::{self, Read, Seek, SeekFrom};

pub(super) const FREE: u32 = u32::MAX;
const MAX_TABLE: u64 = 4 * 1024 * 1024;
pub(super) const SECTOR: u64 = 512;

pub(super) struct ParsedDynamic {
    pub(super) offsets: Vec<u32>,
    pub(super) bitmap_bytes: usize,
    pub(super) block: usize,
}

fn validate_dynamic_header(h: &[u8; 1024], header_end: u64, size: u64, parent_unique_id: Option<[u8; 16]>) -> Result<(u64, u64, u64), Error> {
    let table = be_u64(h, 16);
    let count = u64::from(be_u32(h, 28));
    let block = u64::from(be_u32(h, 32));
    if &h[..8] != b"cxsparse"
        || be_u64(h, 8) != u64::MAX
        || be_u32(h, 24) != 0x0001_0000
        || be_u32(h, 36) != checksum(h, 36)
        || !(SECTOR..=16 * 1024 * 1024).contains(&block)
        || !block.is_power_of_two()
        || count != size.div_ceil(block)
        || count * 4 > MAX_TABLE
        || table < header_end
        || !table.is_multiple_of(SECTOR)
    {
        return Err(Error::Malformed);
    }
    match parent_unique_id {
        None => {
            if h[40..].iter().any(|&b| b != 0) {
                return Err(Error::Malformed);
            }
        }
        Some(expected) => {
            // Verify only the 16-byte parent unique ID. Parent Unicode Name and Parent Locator
            // entries are intentionally never parsed or resolved against the filesystem.
            if h[40..56] != expected {
                return Err(Error::ParentUuidMismatch);
            }
        }
    }
    Ok((table, count, block))
}

fn read_bat(file: &mut (impl Read + Seek), table: u64, table_end: u64, end: u64, count: usize, extent: u64) -> Result<Vec<u32>, Error> {
    let mut offsets = Vec::with_capacity(count);
    let mut allocated = Vec::with_capacity(count);
    file.seek(SeekFrom::Start(table))?;
    let mut table_reader = io::BufReader::new(file);
    for _ in 0..count {
        let mut entry = [0u8; 4];
        table_reader.read_exact(&mut entry)?;
        let entry = u32::from_be_bytes(entry);
        if entry != FREE {
            let start = u64::from(entry) * SECTOR;
            if start < table_end || start.checked_add(extent).is_none_or(|block_end| block_end > end) {
                return Err(Error::Malformed);
            }
            allocated.push(start);
        }
        offsets.push(entry);
    }
    allocated.sort_unstable();
    if allocated.windows(2).any(|pair| pair[0] + extent > pair[1]) {
        return Err(Error::Malformed);
    }
    Ok(offsets)
}

pub(super) fn parse_dynamic<R: Read + Seek>(
    file: &mut R,
    footer: &[u8; FOOTER],
    end: u64,
    header: u64,
    size: u64,
    parent_unique_id: Option<[u8; 16]>,
    budget: Option<&mut usize>,
) -> Result<ParsedDynamic, Error> {
    let header_end = header.checked_add(1024).ok_or(Error::Malformed)?;
    if header < SECTOR || !header.is_multiple_of(SECTOR) || header_end > end {
        return Err(Error::Malformed);
    }
    let mut leading = [0u8; FOOTER];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut leading)?;
    if leading != *footer {
        return Err(Error::Malformed);
    }
    let mut h = [0u8; 1024];
    file.seek(SeekFrom::Start(header))?;
    file.read_exact(&mut h)?;
    let (table, count, block) = validate_dynamic_header(&h, header_end, size, parent_unique_id)?;
    let table_end = table.checked_add((count * 4).next_multiple_of(SECTOR)).ok_or(Error::Malformed)?;
    if table_end > end {
        return Err(Error::Malformed);
    }
    let count_usize = usize::try_from(count).map_err(|_| Error::Malformed)?;
    let map_bytes = count_usize.checked_mul(4).ok_or(Error::Malformed)?;
    let bitmap_bytes = block.div_ceil(SECTOR * 8).next_multiple_of(SECTOR);
    let bitmap_usize = usize::try_from(bitmap_bytes).map_err(|_| Error::Malformed)?;
    if let Some(remaining) = budget {
        let needed = map_bytes.checked_add(bitmap_usize).ok_or(Error::BudgetExceeded)?;
        if needed > *remaining {
            return Err(Error::BudgetExceeded);
        }
        *remaining -= needed;
    }
    let extent = bitmap_bytes + block;
    let offsets = read_bat(file, table, table_end, end, count_usize, extent)?;
    Ok(ParsedDynamic { offsets, bitmap_bytes: bitmap_usize, block: block as usize })
}

pub(super) struct Dynamic<R> {
    file: R,
    offsets: Vec<u32>,
    data: Vec<u8>,
    bitmap_bytes: usize,
    block: usize,
    cached: Option<usize>,
    position: u64,
    size: u64,
}

impl<R: Read + Seek> Dynamic<R> {
    pub(super) fn open(mut file: R, footer: &[u8; FOOTER], end: u64, header: u64, size: u64) -> Result<Self, Error> {
        let parsed = parse_dynamic(&mut file, footer, end, header, size, None, None)?;
        Ok(Self {
            file,
            offsets: parsed.offsets,
            data: vec![0; parsed.bitmap_bytes + parsed.block],
            bitmap_bytes: parsed.bitmap_bytes,
            block: parsed.block,
            cached: None,
            position: 0,
            size,
        })
    }
}

impl<R: Read + Seek> Read for Dynamic<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.position == self.size {
            return Ok(0);
        }
        let index = (self.position / self.block as u64) as usize;
        let offset = (self.position % self.block as u64) as usize;
        let count = (out.len().min(self.block - offset) as u64).min(self.size - self.position) as usize;
        let entry = self.offsets[index];
        if entry == FREE {
            out[..count].fill(0);
        } else {
            if self.cached != Some(index) {
                self.cached = None;
                self.file.seek(SeekFrom::Start(u64::from(entry) * SECTOR))?;
                self.file.read_exact(&mut self.data)?;
                let (bitmap, data) = self.data.split_at_mut(self.bitmap_bytes);
                for (sector, bytes) in data.as_chunks_mut::<{ SECTOR as usize }>().0.iter_mut().enumerate() {
                    if bitmap[sector / 8] & (0x80 >> (sector % 8)) == 0 {
                        bytes.fill(0);
                    }
                }
                self.cached = Some(index);
            }
            let start = self.bitmap_bytes + offset;
            out[..count].copy_from_slice(&self.data[start..start + count]);
        }
        self.position += count as u64;
        Ok(count)
    }
}
