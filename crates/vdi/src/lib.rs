//! Standalone and parented-chain VirtualBox VDI 1.1 disk image reader.
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
//!
//! Based on the documented fields of the VDI 1.1 format. Never resolves paths, parent locators,
//! or external files on its own: differencing chains accept pre-opened handles only.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;

/// Default maximum virtual disk size accepted by [`OpenOptions::default`] (128 GiB).
pub const DEFAULT_MAX_VIRTUAL_SIZE: u64 = 128 * 1024 * 1024 * 1024;

/// Default maximum snapshot chain depth accepted by [`OpenOptions::default`].
pub const DEFAULT_MAX_CHAIN_DEPTH: usize = 64;

const HEADER: usize = 456;
const MAP_CAP: u64 = 4 * 1024 * 1024;
const FREE: u32 = u32::MAX;
const ZERO: u32 = u32::MAX - 1;
const VDI_SIGNATURE: u32 = 0xbeda_107f;
const VDI_VERSION_1_1: u32 = 0x0001_0001;

/// Limits applied when opening a VDI disk image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OpenOptions {
    /// Maximum virtual disk capacity in bytes.
    pub max_virtual_size: u64,
    /// Maximum number of layers allowed in a differencing snapshot chain.
    pub max_chain_depth: usize,
}

impl Default for OpenOptions {
    fn default() -> Self {
        Self { max_virtual_size: DEFAULT_MAX_VIRTUAL_SIZE, max_chain_depth: DEFAULT_MAX_CHAIN_DEPTH }
    }
}

impl OpenOptions {
    /// Construct options with an explicit virtual disk size cap.
    pub const fn with_max_virtual_size(max_virtual_size: u64) -> Self {
        Self { max_virtual_size, max_chain_depth: DEFAULT_MAX_CHAIN_DEPTH }
    }

    /// Set the maximum number of layers allowed in a differencing snapshot chain.
    pub const fn with_max_chain_depth(mut self, max_chain_depth: usize) -> Self {
        self.max_chain_depth = max_chain_depth;
        self
    }
}

/// Failure while validating or opening a VDI 1.1 disk image.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("malformed or unsupported VDI 1.1 disk")]
    Malformed,
    #[error("VDI virtual disk size ({virtual_size} bytes) exceeds limit ({max_virtual_size} bytes)")]
    TooLarge { virtual_size: u64, max_virtual_size: u64 },
    #[error("only standalone dynamic or fixed VDI disks without snapshots are supported")]
    UnsupportedLinkedOrSnapshot,
    #[error("VDI parent UUID or modification UUID does not match")]
    ParentMismatch,
    #[error("VDI differencing disk geometry does not match its parent")]
    GeometryMismatch,
    #[error("VDI UUID or modification UUID does not match the media registry")]
    UuidMismatch,
    #[error("VDI snapshot chain exceeds the metadata budget")]
    BudgetExceeded,
    #[error("VDI snapshot chain exceeds maximum depth of {limit} layers")]
    ChainTooDeep { limit: usize },
    #[error(transparent)]
    Io(#[from] io::Error),
}

fn read_at_offset(file: &File, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::read_at(file, buf, offset)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::FileExt::seek_read(file, buf, offset)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let mut handle = file;
        handle.seek(SeekFrom::Start(offset))?;
        handle.read(buf)
    }
}

fn read_exact_at_offset(file: &File, mut offset: u64, mut buf: &mut [u8]) -> io::Result<()> {
    while !buf.is_empty() {
        match read_at_offset(file, offset, buf) {
            Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "failed to fill whole buffer")),
            Ok(n) => {
                offset = offset.checked_add(n as u64).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "file offset overflow"))?;
                buf = &mut buf[n..];
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

struct PositionedFile<'a> {
    file: &'a File,
    pos: u64,
}

impl<'a> PositionedFile<'a> {
    fn new(file: &'a File) -> Self {
        Self { file, pos: 0 }
    }
}

impl Read for PositionedFile<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = read_at_offset(self.file, self.pos, buf)?;
        self.pos = self.pos.saturating_add(n as u64);
        Ok(n)
    }
}

impl Seek for PositionedFile<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let next = match pos {
            SeekFrom::Start(offset) => offset,
            SeekFrom::Current(delta) => {
                self.pos.checked_add_signed(delta).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid seek"))?
            }
            SeekFrom::End(delta) => {
                let len = self.file.metadata()?.len();
                len.checked_add_signed(delta).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid seek"))?
            }
        };
        self.pos = next;
        Ok(next)
    }
}

fn le_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]])
}

fn le_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
        bytes[offset + 4],
        bytes[offset + 5],
        bytes[offset + 6],
        bytes[offset + 7],
    ])
}

fn copy_16(bytes: &[u8], offset: usize) -> [u8; 16] {
    let mut out = [0u8; 16];
    out.copy_from_slice(&bytes[offset..offset + 16]);
    out
}

/// Convert VDI's little-endian UUID layout into canonical RFC 4122 big-endian bytes.
fn uuid_from_le_bytes(b: [u8; 16]) -> [u8; 16] {
    [b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]]
}

struct ParentMeta {
    id: [u8; 16],
    modification: [u8; 16],
    block: u64,
    capacity: u64,
}

struct ParsedLayer {
    map: Vec<u32>,
    block: u64,
    start: u64,
    capacity: u64,
    id: [u8; 16],
    modification: [u8; 16],
}

fn validate_kind(header: &[u8; HEADER], parent: Option<&ParentMeta>) -> Result<bool, Error> {
    let fixed = match (le_u32(header, 76), parent) {
        (1, None) => false,
        (2, None) => true,
        (4, Some(parent)) => {
            if uuid_from_le_bytes(copy_16(header, 424)) != parent.id || header[440..456] != parent.modification {
                return Err(Error::ParentMismatch);
            }
            false
        }
        _ => return Err(Error::UnsupportedLinkedOrSnapshot),
    };
    if parent.is_none() && header[424..456].iter().any(|&v| v != 0) {
        return Err(Error::UnsupportedLinkedOrSnapshot);
    }
    Ok(fixed)
}

fn read_block_map(file: &mut impl Read, count: usize, allocated: usize, fixed: bool) -> Result<Vec<u32>, Error> {
    let mut map = Vec::with_capacity(count);
    let mut used = vec![false; allocated];
    let mut reader = io::BufReader::new(file);
    for _ in 0..count {
        let mut entry = [0u8; 4];
        reader.read_exact(&mut entry)?;
        let index = u32::from_le_bytes(entry);
        if fixed || !matches!(index, FREE | ZERO) {
            let seen = used.get_mut(index as usize).ok_or(Error::Malformed)?;
            if *seen {
                return Err(Error::Malformed);
            }
            *seen = true;
        }
        map.push(index);
    }
    if used.contains(&false) {
        return Err(Error::Malformed);
    }
    Ok(map)
}

fn parse_layer(
    mut file: impl Read + Seek,
    length: u64,
    parent: Option<&ParentMeta>,
    budget: Option<&mut usize>,
    options: OpenOptions,
) -> Result<ParsedLayer, Error> {
    let mut h = [0u8; HEADER];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut h)?;
    let header_size = u64::from(le_u32(&h, 72));
    if le_u32(&h, 64) != VDI_SIGNATURE || le_u32(&h, 68) != VDI_VERSION_1_1 || header_size < (HEADER - 72) as u64 {
        return Err(Error::Malformed);
    }
    let fixed = validate_kind(&h, parent)?;
    let table = u64::from(le_u32(&h, 340));
    let start = u64::from(le_u32(&h, 344));
    let block = u64::from(le_u32(&h, 376));
    let count = u64::from(le_u32(&h, 384));
    let allocated = u64::from(le_u32(&h, 388));
    let capacity = le_u64(&h, 368);
    let data_end = allocated.checked_mul(block).and_then(|bytes| start.checked_add(bytes));
    let table_end = count.checked_mul(4).and_then(|bytes| table.checked_add(bytes));
    if le_u32(&h, 80) != 0
        || le_u32(&h, 360) != 512
        || le_u32(&h, 380) != 0
        || !(512..=16 * 1024 * 1024).contains(&block)
        || !block.is_power_of_two()
        || capacity == 0
        || !capacity.is_multiple_of(512)
        || capacity.div_ceil(block) != count
        || allocated > count
        || (fixed && allocated != count)
        || table < 72 + header_size
        || table_end.is_none_or(|end| start < end)
        || data_end.is_none_or(|end| end > length)
    {
        return Err(Error::Malformed);
    }
    if capacity > options.max_virtual_size {
        return Err(Error::TooLarge { virtual_size: capacity, max_virtual_size: options.max_virtual_size });
    }
    if count * 4 > MAP_CAP {
        return Err(Error::Malformed);
    }
    if parent.is_some_and(|p| p.block != block || p.capacity != capacity) {
        return Err(Error::GeometryMismatch);
    }
    let count_usize = usize::try_from(count).map_err(|_| Error::Malformed)?;
    let allocated_usize = usize::try_from(allocated).map_err(|_| Error::Malformed)?;
    let map_bytes = count_usize.saturating_mul(4);
    if let Some(remaining) = budget {
        if map_bytes > *remaining {
            return Err(Error::BudgetExceeded);
        }
        *remaining -= map_bytes;
    }
    file.seek(SeekFrom::Start(table))?;
    let map = read_block_map(&mut file, count_usize, allocated_usize, fixed)?;
    Ok(ParsedLayer { map, block, start, capacity, id: uuid_from_le_bytes(copy_16(&h, 392)), modification: copy_16(&h, 408) })
}

/// Sequential reader over a standalone fixed or dynamic VDI 1.1 image.
pub struct Decoder<R> {
    file: R,
    map: Vec<u32>,
    block: u64,
    start: u64,
    capacity: u64,
    position: u64,
}

impl<R: Read + Seek> Decoder<R> {
    /// Open a standalone fixed or dynamic VDI 1.1 image using [`OpenOptions::default`].
    pub fn open(file: R, length: u64) -> Result<Self, Error> {
        Self::open_with_options(file, length, OpenOptions::default())
    }

    /// Open a standalone fixed or dynamic VDI 1.1 image with explicit limits.
    pub fn open_with_options(mut file: R, length: u64, options: OpenOptions) -> Result<Self, Error> {
        let parsed = parse_layer(&mut file, length, None, None, options)?;
        Ok(Self { file, map: parsed.map, block: parsed.block, start: parsed.start, capacity: parsed.capacity, position: 0 })
    }

    /// Size of the in-memory block map, in bytes.
    pub fn map_bytes(&self) -> usize {
        self.map.len() * 4
    }

    /// Virtual disk capacity in bytes.
    pub fn virtual_size(&self) -> u64 {
        self.capacity
    }
}

impl<R: Read + Seek> Read for Decoder<R> {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        let offset = self.position % self.block;
        let count = (dst.len() as u64).min(self.capacity - self.position).min(self.block - offset) as usize;
        if count == 0 {
            return Ok(0);
        }
        let index = self.map[(self.position / self.block) as usize];
        if index == FREE || index == ZERO {
            dst[..count].fill(0);
        } else {
            self.file.seek(SeekFrom::Start(self.start + u64::from(index) * self.block + offset))?;
            self.file.read_exact(&mut dst[..count])?;
        }
        self.position += count as u64;
        Ok(count)
    }
}

/// One parsed VDI medium shared across every checkpoint chain that references it, keeping one
/// opened file descriptor and one parsed block map per unique VDI file.
pub struct SharedLayer {
    file: Arc<File>,
    map: Vec<u32>,
    block: u64,
    start: u64,
    capacity: u64,
    id: [u8; 16],
    modification: [u8; 16],
    depth: usize,
    parent: Option<Arc<Self>>,
}

impl SharedLayer {
    /// Open one layer in a VDI snapshot chain using [`OpenOptions::default`].
    ///
    /// `id` is the expected canonical RFC 4122 big-endian UUID of the layer.
    pub fn open_chain(
        file: Arc<File>,
        length: u64,
        id: [u8; 16],
        parent: Option<Arc<Self>>,
        remaining_budget: &mut usize,
    ) -> Result<Arc<Self>, Error> {
        Self::open_chain_with_options(file, length, id, parent, remaining_budget, OpenOptions::default())
    }

    /// Open one layer in a VDI snapshot chain with explicit limits.
    pub fn open_chain_with_options(
        file: Arc<File>,
        length: u64,
        id: [u8; 16],
        parent: Option<Arc<Self>>,
        remaining_budget: &mut usize,
        options: OpenOptions,
    ) -> Result<Arc<Self>, Error> {
        let depth = parent.as_ref().map_or(1, |p| p.depth.saturating_add(1));
        if options.max_chain_depth == 0 || depth > options.max_chain_depth {
            return Err(Error::ChainTooDeep { limit: options.max_chain_depth });
        }
        let parent_meta = parent.as_ref().map(|p| ParentMeta { id: p.id, modification: p.modification, block: p.block, capacity: p.capacity });
        let parsed = parse_layer(PositionedFile::new(&file), length, parent_meta.as_ref(), Some(remaining_budget), options)?;
        if parsed.id != id || parsed.modification == [0; 16] {
            return Err(Error::UuidMismatch);
        }
        Ok(Arc::new(Self {
            file,
            map: parsed.map,
            block: parsed.block,
            start: parsed.start,
            capacity: parsed.capacity,
            id: parsed.id,
            modification: parsed.modification,
            depth,
            parent,
        }))
    }

    /// Virtual disk capacity in bytes.
    pub fn virtual_size(&self) -> u64 {
        self.capacity
    }

    fn read_at(&self, position: u64, dst: &mut [u8]) -> io::Result<usize> {
        let mut layer = self;
        loop {
            let offset = position % layer.block;
            let count = (dst.len() as u64).min(layer.capacity - position).min(layer.block - offset) as usize;
            if count == 0 {
                return Ok(0);
            }
            let index = layer.map[(position / layer.block) as usize];
            if index == FREE {
                if let Some(parent) = &layer.parent {
                    layer = parent;
                    continue;
                }
                dst[..count].fill(0);
                return Ok(count);
            }
            if index == ZERO {
                dst[..count].fill(0);
                return Ok(count);
            }
            read_exact_at_offset(&layer.file, layer.start + u64::from(index) * layer.block + offset, &mut dst[..count])?;
            return Ok(count);
        }
    }
}

/// Sequential reader over a [`SharedLayer`] VDI snapshot chain.
pub struct ChainDecoder {
    head: Arc<SharedLayer>,
    position: u64,
}

impl ChainDecoder {
    /// Construct a reader starting at byte offset 0 of `head`.
    pub fn new(head: Arc<SharedLayer>) -> Self {
        Self { head, position: 0 }
    }

    /// Virtual disk capacity in bytes.
    pub fn virtual_size(&self) -> u64 {
        self.head.virtual_size()
    }
}

impl Read for ChainDecoder {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        let count = self.head.read_at(self.position, dst)?;
        self.position += count as u64;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::{ChainDecoder, DEFAULT_MAX_VIRTUAL_SIZE, Decoder, Error, FREE, SharedLayer, ZERO, uuid_from_le_bytes};
    use proptest::collection::vec;
    use proptest::option;
    use proptest::prelude::{Just, Strategy, any, prop_assert_eq, proptest};
    use std::io::{Cursor, Read, Write};
    use std::sync::Arc;

    fn to_bytes_le(be: [u8; 16]) -> [u8; 16] {
        uuid_from_le_bytes(be)
    }

    fn test_uuid(tag: u8) -> [u8; 16] {
        [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x47, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, tag]
    }

    fn fixture(kind: u32, map: [u32; 3], allocated: u32) -> Vec<u8> {
        let mut data = vec![0; 1024 + allocated as usize * 512];
        for (at, n) in [
            (64, 0xbeda_107f),
            (68, 0x10001),
            (72, 384),
            (76, kind),
            (340, 512),
            (344, 1024),
            (360, 512),
            (368, 1536),
            (376, 512),
            (384, 3),
            (388, allocated),
            (512, map[0]),
            (516, map[1]),
            (520, map[2]),
        ] {
            data[at..at + 4].copy_from_slice(&n.to_le_bytes());
        }
        for (i, b) in data[1024..].chunks_mut(512).enumerate() {
            b.fill((i + 1) as u8);
        }
        data
    }

    fn open(data: &[u8]) -> Result<Decoder<Cursor<&[u8]>>, Error> {
        Decoder::open(Cursor::new(data), data.len() as u64)
    }

    #[test]
    fn reads_ordered_logical_blocks_for_dynamic_and_fixed_vdi() {
        for (kind, map, allocated, expected) in [(1, [FREE, 0, ZERO], 1, [0, 1, 0]), (2, [2, 1, 0], 3, [3, 2, 1])] {
            let data = fixture(kind, map, allocated);
            let mut decoder = open(&data).unwrap();
            assert_eq!(decoder.virtual_size(), 1536);
            let mut decoded = Vec::new();
            decoder.read_to_end(&mut decoded).unwrap();
            assert_eq!(decoded, expected.into_iter().flat_map(|x| [x; 512]).collect::<Vec<_>>());
        }
    }

    #[derive(Debug)]
    struct DynamicCase {
        block: usize,
        capacity: usize,
        blocks: Vec<Option<Option<u8>>>,
        order: Vec<usize>,
        reads: Vec<usize>,
    }

    fn pattern(seed: u8, i: usize) -> u8 {
        seed.wrapping_add(i as u8).wrapping_add(((i >> 8) as u8).wrapping_mul(97))
    }

    fn dynamic_case() -> impl Strategy<Value = DynamicCase> {
        (0_u32..4, 1_usize..=6).prop_flat_map(|(shift, count)| {
            let block = 512 << shift;
            (
                1..=block / 512,
                vec(option::of(option::of(any::<u8>())), count),
                Just((0..count).collect::<Vec<_>>()).prop_shuffle(),
                vec(1_usize..=1500, 1..24),
            )
                .prop_map(move |(last, blocks, order, reads)| DynamicCase {
                    block,
                    capacity: (count - 1) * block + last * 512,
                    blocks,
                    order,
                    reads,
                })
        })
    }

    fn build_dynamic(case: &DynamicCase) -> (Vec<u8>, Vec<u8>) {
        let (block, count) = (case.block, case.blocks.len());
        let stored: Vec<_> = case.order.iter().filter(|&&i| matches!(case.blocks[i], Some(Some(_)))).collect();
        let mut data = vec![0; 1024];
        for (at, n) in [
            (64, 0xbeda_107f),
            (68, 0x10001),
            (72, 384),
            (76, 1),
            (340, 512),
            (344, 1024),
            (360, 512),
            (376, block as u32),
            (384, count as u32),
            (388, stored.len() as u32),
        ] {
            data[at..at + 4].copy_from_slice(&n.to_le_bytes());
        }
        data[368..376].copy_from_slice(&(case.capacity as u64).to_le_bytes());
        let mut expected = vec![0; count * block];
        for (index, entry) in case.blocks.iter().enumerate() {
            let value = match entry {
                None => FREE,
                Some(None) => ZERO,
                Some(Some(_)) => stored.iter().position(|&&i| i == index).unwrap() as u32,
            };
            data[512 + index * 4..516 + index * 4].copy_from_slice(&value.to_le_bytes());
        }
        for &&index in &stored {
            let Some(Some(seed)) = case.blocks[index] else {
                panic!("stored block missing seed");
            };
            for i in 0..block {
                data.push(pattern(seed, i));
                expected[index * block + i] = pattern(seed, i);
            }
        }
        expected.truncate(case.capacity);
        (data, expected)
    }

    proptest! {
        #![proptest_config(craft_testkit::prop::config(256))]

        #[test]
        fn dynamic_reads_back_as_its_block_map_says(case in dynamic_case()) {
            let (data, expected) = build_dynamic(&case);
            let mut decoder = open(&data).unwrap();
            prop_assert_eq!(decoder.virtual_size(), case.capacity as u64);
            let mut contents = Vec::new();
            for &size in case.reads.iter().cycle() {
                let mut chunk = vec![0; size];
                let n = decoder.read(&mut chunk).unwrap();
                if n == 0 {
                    break;
                }
                contents.extend_from_slice(&chunk[..n]);
            }
            prop_assert_eq!(contents, expected);
        }
    }

    #[test]
    fn differencing_layers_distinguish_parent_blocks_and_explicit_zero() {
        let root = test_uuid(1);
        let child = test_uuid(2);
        let revision = test_uuid(3);
        let child_rev = test_uuid(4);
        let mut base = fixture(1, [0, 1, 2], 3);
        base[392..408].copy_from_slice(&to_bytes_le(root));
        base[408..424].copy_from_slice(&to_bytes_le(revision));
        let mut difference = fixture(4, [FREE, ZERO, 0], 1);
        difference[392..408].copy_from_slice(&to_bytes_le(child));
        difference[408..424].copy_from_slice(&to_bytes_le(child_rev));
        difference[424..440].copy_from_slice(&to_bytes_le(root));
        difference[440..456].copy_from_slice(&to_bytes_le(revision));
        let write_temp = |bytes: &[u8]| {
            let mut f = tempfile::tempfile().unwrap();
            f.write_all(bytes).unwrap();
            Arc::new(f)
        };
        let mut budget = 1024usize;
        let parent = SharedLayer::open_chain(write_temp(&base), base.len() as u64, root, None, &mut budget).unwrap();
        let child_layer =
            SharedLayer::open_chain(write_temp(&difference), difference.len() as u64, child, Some(Arc::clone(&parent)), &mut budget).unwrap();
        let mut decoder = ChainDecoder::new(child_layer);
        let mut out = Vec::new();
        decoder.read_to_end(&mut out).unwrap();
        assert_eq!(out, [1, 0, 1].into_iter().flat_map(|v| [v; 512]).collect::<Vec<_>>());
        difference[440] ^= 1;
        assert!(matches!(
            SharedLayer::open_chain(write_temp(&difference), difference.len() as u64, child, Some(parent), &mut budget),
            Err(Error::ParentMismatch)
        ));
        assert!(matches!(Decoder::open(Cursor::new(&difference), difference.len() as u64), Err(Error::UnsupportedLinkedOrSnapshot)));
    }

    struct Image {
        block: u32,
        capacity: u64,
        header: u32,
        table: u32,
        start: u32,
        allocated: u32,
        map: Vec<u32>,
        words: Vec<(usize, u32)>,
    }

    impl Default for Image {
        fn default() -> Self {
            let map = vec![FREE, 0, ZERO];
            Image { block: 512, capacity: 1536, header: 384, table: 512, start: 1024, allocated: 1, map, words: vec![] }
        }
    }

    impl Image {
        fn bytes(&self) -> Vec<u8> {
            let map_end = self.table as usize + self.map.len() * 4;
            let mut data = vec![0; map_end.max(self.start as usize + self.allocated as usize * self.block as usize)];
            for (i, entry) in self.map.iter().enumerate() {
                data[self.table as usize + i * 4..][..4].copy_from_slice(&entry.to_le_bytes());
            }
            let fields = [
                (64, 0xbeda_107f),
                (68, 0x10001),
                (72, self.header),
                (76, 1),
                (340, self.table),
                (344, self.start),
                (360, 512),
                (376, self.block),
                (384, self.map.len() as u32),
                (388, self.allocated),
            ];
            for (at, n) in fields.into_iter().chain(self.words.iter().copied()) {
                data[at..at + 4].copy_from_slice(&n.to_le_bytes());
            }
            data[368..376].copy_from_slice(&self.capacity.to_le_bytes());
            data
        }
    }

    const LARGEST_BLOCK: u32 = 16_777_216;
    const LARGEST_DISK: u64 = DEFAULT_MAX_VIRTUAL_SIZE;
    const MOST_ENTRIES: u32 = 1_048_576;

    #[test]
    fn a_header_with_one_field_out_of_range_is_malformed() {
        let word = |at, n| Image { words: vec![(at, n)], ..Image::default() };
        let free = |block, count: u32, capacity| Image {
            block,
            capacity,
            allocated: 0,
            map: vec![FREE; count as usize],
            start: 512 + count * 4,
            ..Image::default()
        };
        for (what, image) in [
            ("signature", word(64, 0xbeda_107e)),
            ("version", word(68, 0x10002)),
            ("header size", Image { header: 383, ..Image::default() }),
            ("image flags", word(80, 1)),
            ("sector size", word(360, 1024)),
            ("extra data in each block", word(380, 1)),
            ("block smaller than a sector", free(256, 6, 1536)),
            ("block too large", free(2 * LARGEST_BLOCK, 1, 512)),
            ("block not a power of two", free(1536, 1, 1536)),
            ("empty disk", free(512, 0, 0)),
            ("part of a sector", Image { capacity: 1535, ..Image::default() }),
            ("more blocks than the disk has", Image { map: vec![FREE, 0, ZERO, FREE], ..Image::default() }),
            ("fewer blocks than the disk has", Image { map: vec![FREE, 0], ..Image::default() }),
            ("block map too large", free(512, MOST_ENTRIES + 1, (u64::from(MOST_ENTRIES) + 1) * 512)),
            ("block map inside the header", Image { table: 452, map: vec![0, FREE, ZERO], ..Image::default() }),
            ("data inside the block map", Image { start: 520, ..Image::default() }),
        ] {
            let data = image.bytes();
            assert!(matches!(open(&data), Err(Error::Malformed)), "{what}");
        }
        let oversized = free(LARGEST_BLOCK, (LARGEST_DISK / u64::from(LARGEST_BLOCK)) as u32 + 1, LARGEST_DISK + 512).bytes();
        assert!(matches!(open(&oversized), Err(Error::TooLarge { .. })));
        let data = Image::default().bytes();
        assert!(matches!(open(&data[..data.len() - 1]), Err(Error::Malformed)));
    }

    #[test]
    fn a_header_at_each_limit_is_read() {
        let free = |block, count: u32, capacity| Image {
            block,
            capacity,
            allocated: 0,
            map: vec![FREE; count as usize],
            start: 512 + count * 4,
            ..Image::default()
        };
        for (what, image) in [
            ("the default", Image::default()),
            ("block map right after the header", Image { table: 456, ..Image::default() }),
            ("data right after the block map", Image { start: 524, ..Image::default() }),
            ("largest block and disk", free(LARGEST_BLOCK, (LARGEST_DISK / u64::from(LARGEST_BLOCK)) as u32, LARGEST_DISK)),
            ("largest block map", free(512, MOST_ENTRIES, u64::from(MOST_ENTRIES) * 512)),
            ("last block partly used", Image { capacity: 512, block: 1024, map: vec![0], ..Image::default() }),
        ] {
            let data = image.bytes();
            let decoder = open(&data).unwrap();
            assert_eq!((decoder.virtual_size(), decoder.map_bytes()), (image.capacity, image.map.len() * 4), "{what}");
        }
    }

    #[test]
    fn a_block_map_names_each_stored_block_once() {
        let dynamic = |allocated, map: [u32; 3]| Image { allocated, map: map.to_vec(), ..Image::default() };
        let fixed = |allocated, map: [u32; 3]| Image { words: vec![(76, 2)], ..dynamic(allocated, map) };
        for (what, image) in [
            ("a block past the stored ones", dynamic(1, [FREE, 1, ZERO])),
            ("one block named twice", dynamic(2, [0, 1, 1])),
            ("a stored block never named", dynamic(2, [FREE, 0, ZERO])),
            ("more stored blocks than the disk has", dynamic(4, [0, 1, 2])),
            ("a fixed disk with a free block", fixed(3, [0, FREE, 1])),
            ("a fixed disk with a zero block", fixed(3, [0, 1, ZERO])),
            ("a fixed disk with blocks left out", fixed(2, [0, 1, 1])),
        ] {
            let data = image.bytes();
            assert!(matches!(open(&data), Err(Error::Malformed)), "{what}");
        }
        assert!(open(&fixed(3, [2, 0, 1]).bytes()).is_ok());
    }

    #[test]
    fn a_disk_that_needs_another_is_not_standalone() {
        for kind in [0, 3, 4, 5] {
            let data = Image { words: vec![(76, kind)], ..Image::default() }.bytes();
            assert!(matches!(open(&data), Err(Error::UnsupportedLinkedOrSnapshot)), "type {kind}");
        }
        for at in 424..456 {
            let mut data = Image::default().bytes();
            data[at] = 1;
            assert!(matches!(open(&data), Err(Error::UnsupportedLinkedOrSnapshot)), "byte {at}");
        }
    }

    #[test]
    fn a_layer_matches_the_registry_and_its_parent_in_every_field() {
        let [root, child, revision, change] = [test_uuid(1), test_uuid(2), test_uuid(3), test_uuid(4)];
        let layer = |image: &Image, own: [[u8; 16]; 2], parent: Option<[[u8; 16]; 2]>| {
            let mut data = image.bytes();
            for (at, id) in [392, 408, 424, 440].into_iter().zip(own.into_iter().chain(parent.into_iter().flatten())) {
                data[at..at + 16].copy_from_slice(&to_bytes_le(id));
            }
            data
        };
        let difference = || Image { words: vec![(76, 4)], ..Image::default() };
        let base = layer(&Image::default(), [root, revision], None);
        let write_temp = |bytes: &[u8]| {
            let mut f = tempfile::tempfile().unwrap();
            f.write_all(bytes).unwrap();
            Arc::new(f)
        };
        let chain = |data: &[u8], id, parent, budget: &mut usize| SharedLayer::open_chain(write_temp(data), data.len() as u64, id, parent, budget);
        let mut budget = 1024usize;
        let parent = chain(&base, root, None, &mut budget).unwrap();
        assert_eq!(budget, 1024 - 12);
        let good = layer(&difference(), [child, change], Some([root, revision]));
        let child_layer = chain(&good, child, Some(Arc::clone(&parent)), &mut budget).unwrap();
        assert_eq!(budget, 1024 - 24);

        let mut tiny = 8usize;
        assert!(matches!(chain(&base, root, None, &mut tiny), Err(Error::BudgetExceeded)));
        assert_eq!(tiny, 8);

        let mut base_bytes = Vec::new();
        ChainDecoder::new(Arc::clone(&parent)).read_to_end(&mut base_bytes).unwrap();
        let mut child_bytes = Vec::new();
        ChainDecoder::new(child_layer).read_to_end(&mut child_bytes).unwrap();
        assert_eq!(base_bytes.len(), 1536);
        assert_eq!(child_bytes.len(), 1536);

        assert!(matches!(chain(&base, child, None, &mut budget), Err(Error::UuidMismatch)));
        let mut unset = base.clone();
        unset[408..424].fill(0);
        assert!(matches!(chain(&unset, root, None, &mut budget), Err(Error::UuidMismatch)));

        for named in [[child, revision], [root, change]] {
            let data = layer(&difference(), [child, change], Some(named));
            assert!(matches!(chain(&data, child, Some(Arc::clone(&parent)), &mut budget), Err(Error::ParentMismatch)));
        }

        for image in [Image { block: 1024, map: vec![FREE, 0], ..difference() }, Image { capacity: 1024, map: vec![FREE, 0], ..difference() }] {
            let data = layer(&image, [child, change], Some([root, revision]));
            assert!(matches!(chain(&data, child, Some(Arc::clone(&parent)), &mut budget), Err(Error::GeometryMismatch)));
        }
        assert!(matches!(chain(&base, root, Some(Arc::clone(&parent)), &mut budget), Err(Error::UnsupportedLinkedOrSnapshot)));

        // Chain depth cap rejects deeper chains before parsing.
        assert!(matches!(
            SharedLayer::open_chain_with_options(
                write_temp(&good),
                good.len() as u64,
                child,
                Some(Arc::clone(&parent)),
                &mut budget,
                super::OpenOptions::default().with_max_chain_depth(1),
            ),
            Err(Error::ChainTooDeep { limit: 1 })
        ));
        // Two independent SharedLayers opening the same Arc<File> do not race on a shared cursor.
        let shared = write_temp(&base);
        let first = SharedLayer::open_chain(Arc::clone(&shared), base.len() as u64, root, None, &mut budget).unwrap();
        let second = SharedLayer::open_chain(shared, base.len() as u64, root, None, &mut budget).unwrap();
        let mut a = Vec::new();
        let mut b = Vec::new();
        ChainDecoder::new(first).read_to_end(&mut a).unwrap();
        ChainDecoder::new(second).read_to_end(&mut b).unwrap();
        assert_eq!(a, b);
    }
}
