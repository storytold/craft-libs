//! Fixed, dynamic, and parented differencing VHD reader per Microsoft's Virtual Hard Disk Image
//! Format Specification.
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
//!
//! Standalone opens read only the original image; differencing snapshot chains read only
//! pre-opened layers and never follow parent locators.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

mod dynamic;

/// Default maximum virtual disk size accepted by [`OpenOptions::default`] (128 GiB).
pub const DEFAULT_MAX_VIRTUAL_SIZE: u64 = 128 * 1024 * 1024 * 1024;

/// Default maximum snapshot chain depth accepted by [`OpenOptions::default`].
pub const DEFAULT_MAX_CHAIN_DEPTH: usize = 64;

const FOOTER: usize = 512;

/// Limits applied when opening a VHD disk image.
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

/// Failure while validating or opening a VHD disk image.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("malformed or unsupported VHD disk")]
    Malformed,
    #[error("VHD virtual disk size ({virtual_size} bytes) exceeds limit ({max_virtual_size} bytes)")]
    TooLarge { virtual_size: u64, max_virtual_size: u64 },
    #[error("differencing VHD disks cannot be opened standalone; provide parent layers or flatten first")]
    DifferencingUnsupported,
    #[error("VHD UUID does not match the media registry")]
    UuidMismatch,
    #[error("VHD parent UUID does not match")]
    ParentUuidMismatch,
    #[error("VHD differencing disk geometry does not match its parent")]
    GeometryMismatch,
    #[error("differencing VHD disk is missing its parent")]
    ParentMissing,
    #[error("VHD snapshot child disk is not a differencing VHD")]
    ChildNotDifferencing,
    #[error("VHD snapshot chain exceeds the metadata budget")]
    BudgetExceeded,
    #[error("VHD snapshot chain exceeds maximum depth of {limit} layers")]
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

pub(crate) fn be_u32(bytes: &[u8], i: usize) -> u32 {
    u32::from_be_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]])
}

pub(crate) fn be_u64(bytes: &[u8], i: usize) -> u64 {
    u64::from_be_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3], bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]])
}

pub(crate) fn checksum(bytes: &[u8], i: usize) -> u32 {
    !bytes[..i].iter().chain(&bytes[i + 4..]).map(|&b| u32::from(b)).sum::<u32>()
}

fn uuid_from_le_bytes(b: [u8; 16]) -> [u8; 16] {
    [b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]]
}

struct FooterInfo {
    end: u64,
    footer: [u8; FOOTER],
    capacity: u64,
    offset: u64,
    kind: u32,
    unique_id: [u8; 16],
}

fn parse_footer<R: Read + Seek>(file: &mut R, length: u64, options: OpenOptions) -> Result<FooterInfo, Error> {
    let end = length.checked_sub(FOOTER as u64).ok_or(Error::Malformed)?;
    let mut footer = [0u8; FOOTER];
    file.seek(SeekFrom::Start(end))?;
    file.read_exact(&mut footer)?;
    let capacity = be_u64(&footer, 48);
    if &footer[..8] != b"conectix"
        || be_u32(&footer, 8) & !3 != 0
        || be_u32(&footer, 8) & 2 == 0
        || be_u32(&footer, 12) != 0x0001_0000
        || capacity == 0
        || !capacity.is_multiple_of(512)
        || be_u32(&footer, 64) != checksum(&footer, 64)
    {
        return Err(Error::Malformed);
    }
    if capacity > options.max_virtual_size {
        return Err(Error::TooLarge { virtual_size: capacity, max_virtual_size: options.max_virtual_size });
    }
    let mut unique_id = [0u8; 16];
    unique_id.copy_from_slice(&footer[68..84]);
    Ok(FooterInfo { end, footer, capacity, offset: be_u64(&footer, 16), kind: be_u32(&footer, 60), unique_id })
}

/// Open a standalone fixed or dynamic VHD image using [`OpenOptions::default`].
///
/// Returns `(virtual_size_bytes, reader)`.
pub fn open<'a, R: Read + Seek + Send + 'a>(file: R, length: u64) -> Result<(u64, Box<dyn Read + Send + 'a>), Error> {
    open_with_options(file, length, OpenOptions::default())
}

/// Open a standalone fixed or dynamic VHD image with explicit limits.
pub fn open_with_options<'a, R: Read + Seek + Send + 'a>(
    mut file: R,
    length: u64,
    options: OpenOptions,
) -> Result<(u64, Box<dyn Read + Send + 'a>), Error> {
    let info = parse_footer(&mut file, length, options)?;
    let reader: Box<dyn Read + Send + 'a> = match info.kind {
        2 if info.offset == u64::MAX && info.capacity == info.end => {
            file.seek(SeekFrom::Start(0))?;
            Box::new(file.take(info.capacity))
        }
        3 => Box::new(dynamic::Dynamic::open(file, &info.footer, info.end, info.offset, info.capacity)?),
        4 => return Err(Error::DifferencingUnsupported),
        _ => return Err(Error::Malformed),
    };
    Ok((info.capacity, reader))
}

struct BitmapCache {
    block_index: Option<usize>,
    bitmap: Vec<u8>,
}

enum LayerData {
    Fixed,
    Sparse { offsets: Vec<u32>, bitmap_bytes: usize, block: u64 },
}

fn sector_present(bitmap: &[u8], sector: usize) -> bool {
    bitmap[sector / 8] & (0x80 >> (sector % 8)) != 0
}

fn uuid_matches(raw: [u8; 16], id: [u8; 16]) -> bool {
    raw != [0; 16] && (raw == id || uuid_from_le_bytes(raw) == id)
}

/// One parsed VHD medium shared across every checkpoint chain that references it, keeping one
/// opened file descriptor and one parsed block table per unique VHD file.
pub struct SharedLayer {
    file: Arc<File>,
    io: Mutex<BitmapCache>,
    capacity: u64,
    unique_id: [u8; 16],
    data: LayerData,
    depth: usize,
    parent: Option<Arc<Self>>,
}

impl SharedLayer {
    /// Open one layer in a VHD snapshot chain using [`OpenOptions::default`].
    ///
    /// `id` is the expected canonical RFC 4122 big-endian UUID of the layer; both big-endian
    /// and VirtualBox mixed-endian VHD footer UUIDs are accepted.
    pub fn open_chain(
        file: Arc<File>,
        length: u64,
        id: [u8; 16],
        parent: Option<Arc<Self>>,
        remaining_budget: &mut usize,
    ) -> Result<Arc<Self>, Error> {
        Self::open_chain_with_options(file, length, id, parent, remaining_budget, OpenOptions::default())
    }

    /// Open one layer in a VHD snapshot chain with explicit limits.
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
        let mut handle = PositionedFile::new(&file);
        let info = parse_footer(&mut handle, length, options)?;
        if !uuid_matches(info.unique_id, id) {
            return Err(Error::UuidMismatch);
        }
        let (data, bitmap_len) = match (info.kind, &parent) {
            (2, None) if info.offset == u64::MAX && info.capacity == info.end => (LayerData::Fixed, 0),
            (3, None) => {
                let parsed = dynamic::parse_dynamic(&mut handle, &info.footer, info.end, info.offset, info.capacity, None, Some(remaining_budget))?;
                let len = parsed.bitmap_bytes;
                (LayerData::Sparse { offsets: parsed.offsets, bitmap_bytes: parsed.bitmap_bytes, block: parsed.block as u64 }, len)
            }
            (4, Some(parent)) => {
                if info.capacity != parent.capacity {
                    return Err(Error::GeometryMismatch);
                }
                let parsed = dynamic::parse_dynamic(
                    &mut handle,
                    &info.footer,
                    info.end,
                    info.offset,
                    info.capacity,
                    Some(parent.unique_id),
                    Some(remaining_budget),
                )?;
                let len = parsed.bitmap_bytes;
                (LayerData::Sparse { offsets: parsed.offsets, bitmap_bytes: parsed.bitmap_bytes, block: parsed.block as u64 }, len)
            }
            (4, None) => return Err(Error::ParentMissing),
            (2 | 3, Some(_)) => return Err(Error::ChildNotDifferencing),
            _ => return Err(Error::Malformed),
        };
        Ok(Arc::new(Self {
            file,
            io: Mutex::new(BitmapCache { block_index: None, bitmap: vec![0; bitmap_len] }),
            capacity: info.capacity,
            unique_id: info.unique_id,
            data,
            depth,
            parent,
        }))
    }

    /// Virtual disk capacity in bytes.
    pub fn virtual_size(&self) -> u64 {
        self.capacity
    }

    fn read_at(&self, position: u64, mut dst: &mut [u8]) -> io::Result<usize> {
        let mut layer = self;
        loop {
            if dst.is_empty() || position >= layer.capacity {
                return Ok(0);
            }
            match &layer.data {
                LayerData::Fixed => {
                    let count = (dst.len() as u64).min(layer.capacity - position) as usize;
                    read_exact_at_offset(&layer.file, position, &mut dst[..count])?;
                    return Ok(count);
                }
                LayerData::Sparse { offsets, bitmap_bytes, block } => {
                    let block = *block;
                    let bitmap_bytes = *bitmap_bytes;
                    let block_idx = (position / block) as usize;
                    let in_block = position % block;
                    let max_count = (dst.len() as u64).min(layer.capacity - position).min(block - in_block) as usize;
                    let entry = offsets[block_idx];
                    if entry == dynamic::FREE {
                        if let Some(parent) = &layer.parent {
                            dst = &mut dst[..max_count];
                            layer = parent;
                            continue;
                        }
                        dst[..max_count].fill(0);
                        return Ok(max_count);
                    }
                    let (present, run) = {
                        let mut cache = layer.io.lock().unwrap_or_else(|e| e.into_inner());
                        if cache.block_index != Some(block_idx) {
                            cache.block_index = None;
                            read_exact_at_offset(&layer.file, u64::from(entry) * dynamic::SECTOR, &mut cache.bitmap)?;
                            cache.block_index = Some(block_idx);
                        }
                        let first_sector = (in_block / dynamic::SECTOR) as usize;
                        let present = sector_present(&cache.bitmap, first_sector);
                        let first_rem = (dynamic::SECTOR - (in_block % dynamic::SECTOR)) as usize;
                        let mut run = first_rem.min(max_count);
                        let mut sector = first_sector + 1;
                        while run < max_count && sector_present(&cache.bitmap, sector) == present {
                            run = (run + dynamic::SECTOR as usize).min(max_count);
                            sector += 1;
                        }
                        (present, run)
                    };
                    if present {
                        read_exact_at_offset(&layer.file, u64::from(entry) * dynamic::SECTOR + (bitmap_bytes as u64) + in_block, &mut dst[..run])?;
                        return Ok(run);
                    }
                    if let Some(parent) = &layer.parent {
                        dst = &mut dst[..run];
                        layer = parent;
                        continue;
                    }
                    dst[..run].fill(0);
                    return Ok(run);
                }
            }
        }
    }
}

/// Sequential reader over a [`SharedLayer`] VHD snapshot chain.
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
    use super::{ChainDecoder, DEFAULT_MAX_VIRTUAL_SIZE, Error, FOOTER, OpenOptions, SharedLayer, checksum, open, parse_footer, uuid_from_le_bytes};
    use proptest::collection::vec;
    use proptest::option;
    use proptest::prelude::{Just, Strategy, any, prop_assert_eq, proptest};
    use std::fs::File;
    use std::io::{Cursor, Read};
    use std::sync::Arc;

    fn to_bytes_le(be: [u8; 16]) -> [u8; 16] {
        uuid_from_le_bytes(be)
    }

    fn test_uuid(prefix: u8, tag: u8) -> [u8; 16] {
        [prefix, 0x22, 0x33, 0x44, 0x55, 0x66, 0x47, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, tag]
    }

    fn image(kind: u32, size: u64) -> Vec<u8> {
        let mut image = vec![93; 1024];
        let mut footer = [0; FOOTER];
        footer[..8].copy_from_slice(b"conectix");
        footer[8..12].copy_from_slice(&2_u32.to_be_bytes());
        footer[12..16].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
        footer[16..24].copy_from_slice(&u64::MAX.to_be_bytes());
        footer[40..48].copy_from_slice(&size.to_be_bytes());
        footer[48..56].copy_from_slice(&size.to_be_bytes());
        footer[60..64].copy_from_slice(&kind.to_be_bytes());
        let sum = !footer.iter().map(|&b| u32::from(b)).sum::<u32>();
        footer[64..68].copy_from_slice(&sum.to_be_bytes());
        image.extend(footer);
        image
    }

    fn parse(image: &[u8]) -> Result<(u64, impl Read + '_), Error> {
        open(Cursor::new(image), image.len() as u64)
    }

    #[test]
    fn streams_payload_without_footer() {
        let image = image(2, 1024);
        let (capacity, mut disk) = parse(&image).unwrap();
        let mut contents = Vec::new();
        disk.read_to_end(&mut contents).unwrap();
        assert_eq!(capacity, 1024);
        assert_eq!(contents, vec![93; 1024]);
    }

    #[test]
    fn refuses_bad_dynamic_linked_truncated_and_corrupt_images() {
        assert!(parse(&image(3, 1024)).is_err());
        assert!(matches!(parse(&image(4, 1024)), Err(Error::DifferencingUnsupported)));
        assert!(parse(&image(2, 1536)).is_err());
        assert!(parse(&image(2, 1024)[..1535]).is_err());
        let mut broken = image(2, 1024);
        broken[1535] = 1;
        assert!(parse(&broken).is_err());
    }

    fn image_fixture_footer() -> [u8; FOOTER] {
        image(3, 2048)[1024..].try_into().unwrap()
    }

    fn dynamic_image() -> Vec<u8> {
        let mut image = vec![0; 10 * 512];
        let mut footer = image_fixture_footer();
        footer[16..24].copy_from_slice(&512_u64.to_be_bytes());
        let sum = checksum(&footer, 64);
        footer[64..68].copy_from_slice(&sum.to_be_bytes());
        image[..512].copy_from_slice(&footer);
        let h = &mut image[512..1536];
        h[..8].copy_from_slice(b"cxsparse");
        h[8..16].copy_from_slice(&u64::MAX.to_be_bytes());
        h[16..24].copy_from_slice(&1536_u64.to_be_bytes());
        h[24..28].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
        h[28..32].copy_from_slice(&2_u32.to_be_bytes());
        h[32..36].copy_from_slice(&1024_u32.to_be_bytes());
        let sum = checksum(h, 36);
        h[36..40].copy_from_slice(&sum.to_be_bytes());
        image[1536..1540].copy_from_slice(&4_u32.to_be_bytes());
        image[1540..1544].copy_from_slice(&u32::MAX.to_be_bytes());
        image[2048] = 0x80;
        image[2560..3072].fill(17);
        image[3072..3584].fill(99);
        image.extend(footer);
        image
    }

    #[test]
    fn dynamic_honors_absent_sector_and_unallocated_block() {
        let image = dynamic_image();
        let (capacity, mut disk) = parse(&image).unwrap();
        assert_eq!(capacity, 2048);
        let mut contents = vec![0; capacity as usize];
        for chunk in contents.chunks_mut(73) {
            disk.read_exact(chunk).unwrap();
        }
        assert_eq!(disk.read(&mut [0]).unwrap(), 0);
        assert_eq!(&contents[..512], vec![17; 512]);
        assert_eq!(&contents[512..], vec![0; 1536]);
    }

    #[derive(Debug)]
    struct DynamicCase {
        block: usize,
        capacity: usize,
        blocks: Vec<Option<(u8, Vec<bool>)>>,
        order: Vec<usize>,
        reads: Vec<usize>,
    }

    fn pattern(seed: u8, i: usize) -> u8 {
        seed.wrapping_add(i as u8).wrapping_add(((i >> 8) as u8).wrapping_mul(97))
    }

    fn dynamic_case() -> impl Strategy<Value = DynamicCase> {
        (0_u32..4, 1_usize..=6).prop_flat_map(|(shift, count)| {
            let block = 512 << shift;
            let sectors = block / 512;
            (
                1..=sectors,
                vec(option::of((any::<u8>(), vec(any::<bool>(), sectors))), count),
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
        let extent = 512 + block;
        let mut footer = image_fixture_footer();
        footer[40..48].copy_from_slice(&(case.capacity as u64).to_be_bytes());
        footer[48..56].copy_from_slice(&(case.capacity as u64).to_be_bytes());
        footer[16..24].copy_from_slice(&512_u64.to_be_bytes());
        let sum = checksum(&footer, 64);
        footer[64..68].copy_from_slice(&sum.to_be_bytes());
        let mut image = vec![0; 2048];
        image[..512].copy_from_slice(&footer);
        let h = &mut image[512..1536];
        h[..8].copy_from_slice(b"cxsparse");
        h[8..16].copy_from_slice(&u64::MAX.to_be_bytes());
        h[16..24].copy_from_slice(&1536_u64.to_be_bytes());
        h[24..28].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
        h[28..32].copy_from_slice(&(count as u32).to_be_bytes());
        h[32..36].copy_from_slice(&(block as u32).to_be_bytes());
        let sum = checksum(h, 36);
        h[36..40].copy_from_slice(&sum.to_be_bytes());
        let mut table = vec![u32::MAX; count];
        let mut expected = vec![0; count * block];
        for &index in &case.order {
            let Some((seed, bitmap)) = &case.blocks[index] else { continue };
            table[index] = (image.len() / 512) as u32;
            let mut stored = vec![0; extent];
            for (sector, &present) in bitmap.iter().enumerate() {
                if present {
                    stored[sector / 8] |= 0x80 >> (sector % 8);
                }
                for i in sector * 512..(sector + 1) * 512 {
                    stored[512 + i] = pattern(*seed, i);
                    if present {
                        expected[index * block + i] = pattern(*seed, i);
                    }
                }
            }
            image.extend(stored);
        }
        for (index, entry) in table.iter().enumerate() {
            image[1536 + index * 4..1540 + index * 4].copy_from_slice(&entry.to_be_bytes());
        }
        image.extend(footer);
        expected.truncate(case.capacity);
        (image, expected)
    }

    proptest! {
        #![proptest_config(craft_testkit::prop::config(256))]

        #[test]
        fn dynamic_reads_back_as_its_block_table_and_bitmaps_say(case in dynamic_case()) {
            let (image, expected) = build_dynamic(&case);
            let (capacity, mut disk) = parse(&image).unwrap();
            prop_assert_eq!(capacity, case.capacity as u64);
            let mut contents = Vec::new();
            for &size in case.reads.iter().cycle() {
                let mut chunk = vec![0; size];
                let n = disk.read(&mut chunk).unwrap();
                if n == 0 {
                    break;
                }
                contents.extend_from_slice(&chunk[..n]);
            }
            prop_assert_eq!(contents, expected);
        }
    }

    #[test]
    fn dynamic_refuses_aliased_metadata_overlapping_and_parented_storage() {
        let image = dynamic_image();
        for (index, value) in [(1536, 3_u32), (1540, 4), (1540, 5), (1536, 10)] {
            let mut invalid = image.clone();
            invalid[index..index + 4].copy_from_slice(&value.to_be_bytes());
            assert!(parse(&invalid).is_err());
        }
        let mut bad = image;
        let h = &mut bad[512..1536];
        h[64] = 1;
        let sum = checksum(h, 36);
        h[36..40].copy_from_slice(&sum.to_be_bytes());
        assert!(parse(&bad).is_err());
    }

    fn footer_with_id(kind: u32, size: u64, data_offset: u64, unique_id: [u8; 16]) -> [u8; FOOTER] {
        let mut footer = [0; FOOTER];
        footer[..8].copy_from_slice(b"conectix");
        footer[8..12].copy_from_slice(&2_u32.to_be_bytes());
        footer[12..16].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
        footer[16..24].copy_from_slice(&data_offset.to_be_bytes());
        footer[40..48].copy_from_slice(&size.to_be_bytes());
        footer[48..56].copy_from_slice(&size.to_be_bytes());
        footer[60..64].copy_from_slice(&kind.to_be_bytes());
        footer[68..84].copy_from_slice(&unique_id);
        let sum = checksum(&footer, 64);
        footer[64..68].copy_from_slice(&sum.to_be_bytes());
        footer
    }

    fn build_fixed_vhd(sectors: &[u8], unique_id: [u8; 16]) -> Vec<u8> {
        let size = (sectors.len() * 512) as u64;
        let mut image: Vec<u8> = sectors.iter().flat_map(|&b| [b; 512]).collect();
        image.extend_from_slice(&footer_with_id(2, size, u64::MAX, unique_id));
        image
    }

    fn build_sparse_vhd(size: u64, block: usize, unique_id: [u8; 16], parent_uid: Option<[u8; 16]>, blocks: &[Option<Vec<Option<u8>>>]) -> Vec<u8> {
        let kind = if parent_uid.is_some() { 4 } else { 3 };
        let footer = footer_with_id(kind, size, 512, unique_id);
        let count = blocks.len();
        let bat_bytes = (count * 4).next_multiple_of(512);
        let mut image = vec![0; 512 + 1024 + bat_bytes];
        image[..512].copy_from_slice(&footer);
        let h = &mut image[512..1536];
        h[..8].copy_from_slice(b"cxsparse");
        h[8..16].copy_from_slice(&u64::MAX.to_be_bytes());
        h[16..24].copy_from_slice(&1536_u64.to_be_bytes());
        h[24..28].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
        h[28..32].copy_from_slice(&(count as u32).to_be_bytes());
        h[32..36].copy_from_slice(&(block as u32).to_be_bytes());
        if let Some(parent) = parent_uid {
            h[40..56].copy_from_slice(&parent);
            h[64..70].copy_from_slice(&[0, b'.', 0, b'.', 0, b'/']);
            h[576..580].copy_from_slice(b"W2ru");
            h[580..584].copy_from_slice(&512_u32.to_be_bytes());
            h[584..588].copy_from_slice(&16_u32.to_be_bytes());
            h[592..600].copy_from_slice(&1536_u64.to_be_bytes());
        }
        let sum = checksum(h, 36);
        h[36..40].copy_from_slice(&sum.to_be_bytes());
        let bitmap_bytes = (block / 512).div_ceil(8).next_multiple_of(512);
        let mut table = vec![u32::MAX; count];
        for (idx, entry) in blocks.iter().enumerate() {
            let Some(sectors) = entry else { continue };
            table[idx] = (image.len() / 512) as u32;
            let mut stored = vec![0; bitmap_bytes + block];
            let (bitmap, payload) = stored.split_at_mut(bitmap_bytes);
            for (s, val) in sectors.iter().enumerate() {
                let dst = &mut payload[s * 512..(s + 1) * 512];
                match val {
                    Some(byte) => {
                        bitmap[s / 8] |= 0x80 >> (s % 8);
                        dst.fill(*byte);
                    }
                    None => dst.fill(0xee),
                }
            }
            image.extend_from_slice(&stored);
        }
        for (idx, entry) in table.iter().enumerate() {
            image[1536 + idx * 4..1540 + idx * 4].copy_from_slice(&entry.to_be_bytes());
        }
        image.extend_from_slice(&footer);
        image
    }

    fn write_temp_file(dir: &std::path::Path, name: &str, bytes: &[u8]) -> (Arc<File>, u64) {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        (Arc::new(File::open(&path).unwrap()), bytes.len() as u64)
    }

    fn read_chunked(mut reader: impl Read, chunk_size: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut buf = vec![0; chunk_size];
        loop {
            let n = reader.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
        out
    }

    #[test]
    fn shared_chain_merges_fixed_and_dynamic_bases_with_sector_granular_differencing() {
        let tmp = tempfile::tempdir().unwrap();
        let id_base = test_uuid(0x11, 1);
        let id_child_a = test_uuid(0x11, 2);
        let id_child_b = test_uuid(0x11, 3);
        let id_grandchild = test_uuid(0x11, 4);

        let base_bytes = build_fixed_vhd(&[1, 2, 3, 4], id_base);
        let child_a_bytes = build_sparse_vhd(2048, 1024, to_bytes_le(id_child_a), Some(id_base), &[Some(vec![None, Some(0)]), None]);
        let child_b_bytes = build_sparse_vhd(2048, 512, id_child_b, Some(id_base), &[None, None, Some(vec![Some(9)]), None]);
        let grandchild_bytes = build_sparse_vhd(2048, 2048, id_grandchild, Some(to_bytes_le(id_child_a)), &[Some(vec![None, None, None, Some(7)])]);

        let (f_base, l_base) = write_temp_file(tmp.path(), "base.vhd", &base_bytes);
        let (f_a, l_a) = write_temp_file(tmp.path(), "a.vhd", &child_a_bytes);
        let (f_b, l_b) = write_temp_file(tmp.path(), "b.vhd", &child_b_bytes);
        let (f_g, l_g) = write_temp_file(tmp.path(), "g.vhd", &grandchild_bytes);

        let mut budget = 64 * 1024;
        let base = SharedLayer::open_chain(f_base, l_base, id_base, None, &mut budget).unwrap();
        let a = SharedLayer::open_chain(f_a, l_a, id_child_a, Some(Arc::clone(&base)), &mut budget).unwrap();
        let b = SharedLayer::open_chain(f_b, l_b, id_child_b, Some(Arc::clone(&base)), &mut budget).unwrap();
        let g = SharedLayer::open_chain(f_g, l_g, id_grandchild, Some(Arc::clone(&a)), &mut budget).unwrap();

        let expect = |sectors: [u8; 4]| -> Vec<u8> { sectors.into_iter().flat_map(|b| [b; 512]).collect() };
        assert_eq!(ChainDecoder::new(Arc::clone(&base)).virtual_size(), 2048);
        assert_eq!(read_chunked(ChainDecoder::new(Arc::clone(&base)), 73), expect([1, 2, 3, 4]));
        assert_eq!(read_chunked(ChainDecoder::new(Arc::clone(&a)), 73), expect([1, 0, 3, 4]));
        assert_eq!(read_chunked(ChainDecoder::new(Arc::clone(&b)), 127), expect([1, 2, 9, 4]));
        assert_eq!(read_chunked(ChainDecoder::new(Arc::clone(&g)), 513), expect([1, 0, 3, 7]));

        let id_dyn_base = test_uuid(0x22, 1);
        let id_dyn_child = test_uuid(0x22, 2);
        let dyn_base_bytes = build_sparse_vhd(2048, 1024, to_bytes_le(id_dyn_base), None, &[Some(vec![None, Some(5)]), None]);
        let dyn_child_bytes =
            build_sparse_vhd(2048, 1024, to_bytes_le(id_dyn_child), Some(to_bytes_le(id_dyn_base)), &[None, Some(vec![Some(8), None])]);
        let (f_db, l_db) = write_temp_file(tmp.path(), "dyn-base.vhd", &dyn_base_bytes);
        let (f_dc, l_dc) = write_temp_file(tmp.path(), "dyn-child.vhd", &dyn_child_bytes);
        let db = SharedLayer::open_chain(f_db, l_db, id_dyn_base, None, &mut budget).unwrap();
        let dc = SharedLayer::open_chain(f_dc, l_dc, id_dyn_child, Some(Arc::clone(&db)), &mut budget).unwrap();
        assert_eq!(read_chunked(ChainDecoder::new(db), 97), expect([0, 5, 0, 0]));
        assert_eq!(read_chunked(ChainDecoder::new(dc), 97), expect([0, 5, 8, 0]));
    }

    #[test]
    fn shared_chain_rejects_mismatched_uuids_geometry_kinds_and_budget() {
        let tmp = tempfile::tempdir().unwrap();
        let id_base = test_uuid(0x33, 1);
        let id_child = test_uuid(0x33, 2);
        let id_other = test_uuid(0x33, 9);

        let base_bytes = build_fixed_vhd(&[1, 2], id_base);
        let (f_base, l_base) = write_temp_file(tmp.path(), "base.vhd", &base_bytes);
        let mut budget = 64 * 1024;
        assert!(matches!(SharedLayer::open_chain(Arc::clone(&f_base), l_base, id_other, None, &mut budget), Err(Error::UuidMismatch)));
        let zero_bytes = build_fixed_vhd(&[1, 2], [0; 16]);
        let (f_zero, l_zero) = write_temp_file(tmp.path(), "zero.vhd", &zero_bytes);
        assert!(matches!(SharedLayer::open_chain(f_zero, l_zero, [0; 16], None, &mut budget), Err(Error::UuidMismatch)));

        let base = SharedLayer::open_chain(Arc::clone(&f_base), l_base, id_base, None, &mut budget).unwrap();
        let fixed_child = build_fixed_vhd(&[3, 4], id_child);
        let (f_fc, l_fc) = write_temp_file(tmp.path(), "fixed-child.vhd", &fixed_child);
        assert!(matches!(SharedLayer::open_chain(f_fc, l_fc, id_child, Some(Arc::clone(&base)), &mut budget), Err(Error::ChildNotDifferencing)));
        let diff_ok = build_sparse_vhd(1024, 512, id_child, Some(id_base), &[None, None]);
        let (f_diff, l_diff) = write_temp_file(tmp.path(), "diff.vhd", &diff_ok);
        assert!(matches!(SharedLayer::open_chain(Arc::clone(&f_diff), l_diff, id_child, None, &mut budget), Err(Error::ParentMissing)));
        assert!(matches!(parse(&diff_ok), Err(Error::DifferencingUnsupported)));
        let wrong_parent = build_sparse_vhd(1024, 512, id_child, Some(id_other), &[None, None]);
        let (f_wp, l_wp) = write_temp_file(tmp.path(), "wrong-parent.vhd", &wrong_parent);
        assert!(matches!(SharedLayer::open_chain(f_wp, l_wp, id_child, Some(Arc::clone(&base)), &mut budget), Err(Error::ParentUuidMismatch)));
        let wrong_size = build_sparse_vhd(2048, 512, id_child, Some(id_base), &[None, None, None, None]);
        let (f_ws, l_ws) = write_temp_file(tmp.path(), "wrong-size.vhd", &wrong_size);
        assert!(matches!(SharedLayer::open_chain(f_ws, l_ws, id_child, Some(Arc::clone(&base)), &mut budget), Err(Error::GeometryMismatch)));
        let mut tiny_budget = 8; // BAT (8 B) alone fits, but retained 512 B bitmap must also be charged.
        assert!(matches!(
            SharedLayer::open_chain(Arc::clone(&f_diff), l_diff, id_child, Some(Arc::clone(&base)), &mut tiny_budget),
            Err(Error::BudgetExceeded)
        ));
        assert_eq!(tiny_budget, 8);
        // Chain depth cap rejects deeper chains before parsing.
        assert!(matches!(
            SharedLayer::open_chain_with_options(
                f_diff,
                l_diff,
                id_child,
                Some(Arc::clone(&base)),
                &mut budget,
                OpenOptions::default().with_max_chain_depth(1),
            ),
            Err(Error::ChainTooDeep { limit: 1 })
        ));
        // Two independent SharedLayers opening the same Arc<File> do not race on a shared cursor.
        let second_base = SharedLayer::open_chain(f_base, l_base, id_base, None, &mut budget).unwrap();
        let mut d1 = ChainDecoder::new(base);
        let mut d2 = ChainDecoder::new(second_base);
        let mut b1 = [0u8; 512];
        let mut b2 = [0u8; 512];
        d1.read_exact(&mut b1).unwrap();
        d2.read_exact(&mut b2).unwrap();
        assert_eq!(b1, [1u8; 512]);
        assert_eq!(b2, [1u8; 512]);
        d1.read_exact(&mut b1).unwrap();
        assert_eq!(b1, [2u8; 512]);
    }

    #[test]
    fn oversized_vhd_reports_too_large_while_corrupt_footers_stay_malformed() {
        let mut footer = [0u8; FOOTER];
        footer[..8].copy_from_slice(b"conectix");
        footer[8..12].copy_from_slice(&2u32.to_be_bytes());
        footer[12..16].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        footer[16..24].copy_from_slice(&u64::MAX.to_be_bytes());
        footer[48..56].copy_from_slice(&(DEFAULT_MAX_VIRTUAL_SIZE + (1u64 << 30)).to_be_bytes());
        footer[60..64].copy_from_slice(&3u32.to_be_bytes());
        let sum = checksum(&footer, 64);
        footer[64..68].copy_from_slice(&sum.to_be_bytes());
        assert!(matches!(parse_footer(&mut Cursor::new(&footer), FOOTER as u64, OpenOptions::default()), Err(Error::TooLarge { .. })));

        footer[64] ^= 0xff;
        assert!(matches!(parse_footer(&mut Cursor::new(&footer), FOOTER as u64, OpenOptions::default()), Err(Error::Malformed)));
    }
}
