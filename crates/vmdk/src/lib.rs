//! Bounded standalone and parented-chain sparse VMDK virtual disk image reader.
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
//!
//! Adapts single self-contained `streamOptimized` / `monolithicSparse` VMDKs and pre-opened
//! monolithic-sparse differencing chains to raw guest sectors. Parent file hints in descriptors
//! are never opened or resolved.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use fs_core::BlockRead;
use img_vmdk::{SparseHeader, VmdkReader};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

/// Default maximum virtual disk size accepted by [`OpenOptions::default`] (128 GiB).
pub const DEFAULT_MAX_VIRTUAL_SIZE: u64 = 128 * 1024 * 1024 * 1024;

/// Default maximum snapshot chain depth accepted by [`OpenOptions::default`].
pub const DEFAULT_MAX_CHAIN_DEPTH: usize = 64;

const SECTOR: u64 = 512;
const GT_ENTRIES: usize = 512;
const GT_BYTES: usize = GT_ENTRIES * 4;
const GT_SECTORS: u64 = (GT_BYTES as u64) / SECTOR;
const FLAG_VALID_NEWLINE: u32 = 1 << 0;
const FLAG_REDUNDANT_GT: u32 = 1 << 1;
const FLAG_ZEROED_GRAIN: u32 = 1 << 2;
const ALLOWED_CHAIN_FLAGS: u32 = FLAG_VALID_NEWLINE | FLAG_REDUNDANT_GT | FLAG_ZEROED_GRAIN;
const NO_PARENT_CID: u32 = 0xffff_ffff;

/// Limits applied when opening a VMDK disk image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OpenOptions {
    /// Maximum virtual disk or extent size in bytes.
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

/// Failure while validating or opening a VMDK disk image.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("expected a standalone sparse VMDK with bounded geometry")]
    Malformed,
    #[error("malformed or unsupported differencing VMDK disk")]
    MalformedChain,
    #[error("VMDK size ({size} bytes) exceeds limit ({max_size} bytes)")]
    TooLarge { size: u64, max_size: u64 },
    #[error("VMDK capacity ({actual} bytes) does not match declared capacity ({expected} bytes)")]
    CapacityMismatch { expected: u64, actual: u64 },
    #[error("VMDK embedded extent name must be a safe local filename")]
    UnsafeExtentName,
    #[error("VMDK UUID does not match the media registry")]
    UuidMismatch,
    #[error("differencing VMDK disk is missing its parent")]
    ParentMissing,
    #[error("VMDK differencing disk geometry does not match its parent")]
    GeometryMismatch,
    #[error("VMDK snapshot child disk is not a differencing VMDK")]
    ChildNotDifferencing,
    #[error("VMDK differencing disk does not match its parent")]
    ParentMismatch,
    #[error("VMDK disk chain metadata exceeds memory budget")]
    BudgetExceeded,
    #[error("VMDK snapshot chain exceeds maximum depth of {limit} layers")]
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

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "COM\u{00B9}"
            | "COM\u{00B2}"
            | "COM\u{00B3}"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
            | "LPT\u{00B9}"
            | "LPT\u{00B2}"
            | "LPT\u{00B3}"
    )
}

fn validate_local_filename(name: &str) -> Result<&str, Error> {
    if name.is_empty()
        || name.len() > 255
        || name.starts_with('.')
        || name.starts_with('-')
        || name.ends_with('.')
        || name.chars().next().is_some_and(char::is_whitespace)
        || name.chars().last().is_some_and(char::is_whitespace)
        || is_windows_reserved_name(name)
        || name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '%' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        Err(Error::UnsafeExtentName)
    } else {
        Ok(name)
    }
}

fn parse_uuid(text: &str) -> Option<[u8; 16]> {
    let inner = text.strip_prefix('{').and_then(|s| s.strip_suffix('}')).unwrap_or(text);
    let mut hex = [0u8; 32];
    let mut idx = 0usize;
    let hyphenated = inner.len() == 36;
    if !hyphenated && inner.len() != 32 {
        return None;
    }
    for (pos, byte) in inner.bytes().enumerate() {
        if hyphenated && matches!(pos, 8 | 13 | 18 | 23) {
            if byte != b'-' {
                return None;
            }
            continue;
        }
        if !byte.is_ascii_hexdigit() || idx >= 32 {
            return None;
        }
        hex[idx] = byte;
        idx += 1;
    }
    if idx != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (slot, pair) in out.iter_mut().zip(hex.as_chunks::<2>().0) {
        let s = std::str::from_utf8(pair).ok()?;
        *slot = u8::from_str_radix(s, 16).ok()?;
    }
    Some(out)
}

struct Region {
    file: Mutex<File>,
    offset: u64,
    size: u64,
    header: [u8; SECTOR as usize],
    footer: Option<(u64, [u8; SECTOR as usize])>,
}

impl BlockRead for Region {
    fn size_bytes(&self) -> u64 {
        self.size
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> fs_core::Result<()> {
        let end = offset
            .checked_add(buf.len() as u64)
            .filter(|end| *end <= self.size)
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "Read outside the VMDK member"))?;
        let mut file = self.file.lock().map_err(|_| io::Error::other("VMDK input lock poisoned"))?;
        file.seek(SeekFrom::Start(self.offset + offset))?;
        file.read_exact(buf)?;
        // Keep the geometry validated in preflight stable even if another process modifies
        // the original file before the upstream reader opens.
        for (start, bytes) in std::iter::once((0, &self.header)).chain(self.footer.as_ref().map(|(at, b)| (*at, b))) {
            let left = start.max(offset);
            let right = end.min(start + SECTOR);
            if left < right {
                buf[(left - offset) as usize..(right - offset) as usize].copy_from_slice(&bytes[(left - start) as usize..(right - start) as usize]);
            }
        }
        Ok(())
    }
}

fn checked_header(bytes: &[u8; SECTOR as usize], size: u64, options: OpenOptions) -> Result<SparseHeader, Error> {
    let header = SparseHeader::parse(bytes).map_err(|_| Error::Malformed)?;
    if header.capacity == 0
        || !(8..=4096).contains(&header.grain_size)
        || header.num_gtes_per_gt != 512
        || !(1..=128).contains(&header.descriptor_size)
        || header.descriptor_offset == 0
        || header.descriptor_offset.checked_add(header.descriptor_size).is_none_or(|end| end > size / SECTOR)
    {
        return Err(Error::Malformed);
    }
    if header.capacity > options.max_virtual_size / SECTOR {
        return Err(Error::TooLarge { size: header.capacity.saturating_mul(SECTOR), max_size: options.max_virtual_size });
    }
    Ok(header)
}

/// Sequential reader over a standalone `streamOptimized` or `monolithicSparse` VMDK image.
pub struct Decoder {
    reader: VmdkReader,
    position: u64,
}

impl Decoder {
    /// Open a `streamOptimized` VMDK embedded within `file` at `[offset, offset + size)`.
    pub fn open_stream_region(file: File, offset: u64, size: u64, expected_capacity: Option<u64>) -> Result<Self, Error> {
        Self::open_region(file, offset, size, expected_capacity, false, OpenOptions::default())
    }

    /// Open a standalone `streamOptimized` or `monolithicSparse` VMDK file.
    pub fn open_standalone(file: File, size: u64) -> Result<Self, Error> {
        Self::open_region(file, 0, size, None, true, OpenOptions::default())
    }

    /// Open a VMDK region with explicit options and uncompressed-layout permission.
    pub fn open_region(
        mut file: File,
        offset: u64,
        size: u64,
        expected_capacity: Option<u64>,
        allow_uncompressed: bool,
        options: OpenOptions,
    ) -> Result<Self, Error> {
        if size < 3 * SECTOR
            || !size.is_multiple_of(SECTOR)
            || offset.checked_add(size).is_none_or(|end| end > file.metadata().map_or(0, |md| md.len()))
        {
            return Err(Error::Malformed);
        }
        if size > options.max_virtual_size {
            return Err(Error::TooLarge { size, max_size: options.max_virtual_size });
        }
        let mut primary = [0u8; SECTOR as usize];
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut primary)?;
        let header = checked_header(&primary, size, options)?;
        if !header.is_stream_optimized() && (!allow_uncompressed || header.gd_offset == u64::MAX) {
            return Err(Error::Malformed);
        }
        let bytes = header.capacity * SECTOR;
        if let Some(expected) = expected_capacity
            && expected != bytes
        {
            return Err(Error::CapacityMismatch { expected, actual: bytes });
        }
        let footer = if header.gd_offset == u64::MAX {
            let at = size - 2 * SECTOR;
            let mut footer = [0u8; SECTOR as usize];
            file.seek(SeekFrom::Start(offset + at))?;
            file.read_exact(&mut footer)?;
            let parsed = checked_header(&footer, size, options)?;
            if !parsed.is_stream_optimized()
                || parsed.gd_offset == u64::MAX
                || parsed.capacity != header.capacity
                || parsed.grain_size != header.grain_size
            {
                return Err(Error::Malformed);
            }
            Some((at, footer))
        } else {
            None
        };
        let reader = VmdkReader::open_on_device(Arc::new(Region { file: Mutex::new(file), offset, size, header: primary, footer }))
            .map_err(io::Error::other)?;
        let desc = reader.descriptor();
        let [extent] = desc.extents.as_slice() else { return Err(Error::Malformed) };
        let expected_type = if header.is_stream_optimized() { "streamOptimized" } else { "monolithicSparse" };
        if desc.create_type != expected_type || reader.virtual_size() != bytes {
            return Err(Error::Malformed);
        }
        validate_local_filename(&extent.filename)?;
        Ok(Self { reader, position: 0 })
    }

    /// Virtual disk capacity in bytes.
    pub fn virtual_size(&self) -> u64 {
        self.reader.virtual_size()
    }
}

impl Read for Decoder {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let count = (buf.len() as u64).min(self.virtual_size() - self.position) as usize;
        if count != 0 {
            self.reader.read_at(self.position, &mut buf[..count]).map_err(io::Error::other)?;
            self.position += count as u64;
        }
        Ok(count)
    }
}

struct ChainDescriptor {
    cid: u32,
    parent_cid: u32,
    has_parent_hint: bool,
    image_uuid: [u8; 16],
    parent_uuid: Option<[u8; 16]>,
    sectors: u64,
}

fn parse_hex_u32(text: &str) -> Result<u32, Error> {
    if text.is_empty() || text.len() > 8 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::MalformedChain);
    }
    u32::from_str_radix(text, 16).map_err(|_| Error::MalformedChain)
}

fn parse_quoted(text: &str) -> Result<&str, Error> {
    text.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')).ok_or(Error::MalformedChain)
}

fn parse_extent_line(line: &str) -> Result<Option<u64>, Error> {
    let mut parts = line.split_whitespace();
    let Some(access) = parts.next() else { return Ok(None) };
    if !matches!(access, "RW" | "RDONLY" | "NOACCESS") {
        return Ok(None);
    }
    if access != "RW" {
        return Err(Error::MalformedChain);
    }
    let sectors: u64 = parts.next().and_then(|s| s.parse().ok()).filter(|&n| n > 0).ok_or(Error::MalformedChain)?;
    let kind = parts.next().ok_or(Error::MalformedChain)?;
    if kind != "SPARSE" {
        return Err(Error::MalformedChain);
    }
    let quote_start = line.find('"').ok_or(Error::MalformedChain)?;
    let rest = line[quote_start..].trim();
    let filename = parse_quoted(rest)?;
    if filename.contains('"') {
        return Err(Error::MalformedChain);
    }
    validate_local_filename(filename).map_err(|_| Error::MalformedChain)?;
    Ok(Some(sectors))
}

fn set_once<T>(slot: &mut Option<T>, value: T) -> Result<(), Error> {
    if slot.replace(value).is_some() { Err(Error::MalformedChain) } else { Ok(()) }
}

fn parse_chain_descriptor(raw: &[u8]) -> Result<ChainDescriptor, Error> {
    let body = match raw.iter().position(|&b| b == 0) {
        Some(end) => &raw[..end],
        None => raw,
    };
    let text = std::str::from_utf8(body).map_err(|_| Error::MalformedChain)?;
    if text.bytes().any(|b| b < 0x20 && !matches!(b, b'\r' | b'\n' | b'\t')) {
        return Err(Error::MalformedChain);
    }
    let mut version_seen = false;
    let mut cid: Option<u32> = None;
    let mut parent_cid: Option<u32> = None;
    let mut create_type: Option<&str> = None;
    let mut has_parent_hint = false;
    let mut image_uuid: Option<[u8; 16]> = None;
    let mut parent_uuid: Option<[u8; 16]> = None;
    let mut extent_sectors: Option<u64> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(sectors) = parse_extent_line(line)? {
            set_once(&mut extent_sectors, sectors)?;
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            return Err(Error::MalformedChain);
        };
        let (key, val) = (key.trim(), val.trim());
        match key {
            "version" => {
                if version_seen || val != "1" {
                    return Err(Error::MalformedChain);
                }
                version_seen = true;
            }
            "CID" => set_once(&mut cid, parse_hex_u32(val)?)?,
            "parentCID" => set_once(&mut parent_cid, parse_hex_u32(val)?)?,
            "createType" => set_once(&mut create_type, parse_quoted(val)?)?,
            "parentFileNameHint" => {
                if has_parent_hint {
                    return Err(Error::MalformedChain);
                }
                let _ = parse_quoted(val)?;
                has_parent_hint = true;
            }
            "ddb.uuid.image" => {
                let parsed = parse_uuid(parse_quoted(val)?).ok_or(Error::MalformedChain)?;
                if parsed == [0; 16] {
                    return Err(Error::MalformedChain);
                }
                set_once(&mut image_uuid, parsed)?;
            }
            "ddb.uuid.parent" => {
                let parsed = parse_uuid(parse_quoted(val)?).ok_or(Error::MalformedChain)?;
                set_once(&mut parent_uuid, parsed)?;
            }
            _ => {}
        }
    }

    if !version_seen || create_type != Some("monolithicSparse") {
        return Err(Error::MalformedChain);
    }
    let cid = cid.filter(|&c| c != NO_PARENT_CID).ok_or(Error::MalformedChain)?;
    let parent_cid = parent_cid.ok_or(Error::MalformedChain)?;
    let image_uuid = image_uuid.ok_or(Error::MalformedChain)?;
    let sectors = extent_sectors.ok_or(Error::MalformedChain)?;
    Ok(ChainDescriptor { cid, parent_cid, has_parent_hint, image_uuid, parent_uuid, sectors })
}

struct GtCache {
    gt_index: Option<usize>,
    table: [u32; GT_ENTRIES],
}

fn validate_chain_header(handle: &mut PositionedFile<'_>, length: u64, options: OpenOptions) -> Result<(SparseHeader, u64), Error> {
    if length < 3 * SECTOR || !length.is_multiple_of(SECTOR) {
        return Err(Error::MalformedChain);
    }
    if length > options.max_virtual_size {
        return Err(Error::TooLarge { size: length, max_size: options.max_virtual_size });
    }
    let file_sectors = length / SECTOR;
    let mut primary = [0u8; SECTOR as usize];
    handle.seek(SeekFrom::Start(0))?;
    handle.read_exact(&mut primary)?;
    let header = match checked_header(&primary, length, options) {
        Ok(header) => header,
        Err(err @ Error::TooLarge { .. }) => return Err(err),
        Err(_) => return Err(Error::MalformedChain),
    };
    if !matches!(header.version, 1 | 2)
        || header.is_stream_optimized()
        || header.compress_algorithm != 0
        || header.flags & !ALLOWED_CHAIN_FLAGS != 0
        || header.unclean_shutdown != 0
        || !header.grain_size.is_power_of_two()
        || header.gd_offset == 0
        || header.gd_offset == u64::MAX
        || header.over_head == 0
        || header.over_head > file_sectors
    {
        return Err(Error::MalformedChain);
    }
    Ok((header, file_sectors))
}

fn validate_chain_parent(desc: &ChainDescriptor, capacity: u64, id: [u8; 16], parent: Option<&Arc<SharedLayer>>) -> Result<(), Error> {
    if desc.image_uuid != id {
        return Err(Error::UuidMismatch);
    }
    match parent {
        None => {
            if desc.parent_cid != NO_PARENT_CID || desc.has_parent_hint || desc.parent_uuid.is_some_and(|p| p != [0; 16]) {
                return Err(Error::ParentMissing);
            }
        }
        Some(parent) => {
            if capacity != parent.capacity {
                return Err(Error::GeometryMismatch);
            }
            if desc.parent_cid == NO_PARENT_CID {
                return Err(Error::ChildNotDifferencing);
            }
            if desc.parent_cid != parent.cid || desc.parent_uuid != Some(parent.id) {
                return Err(Error::ParentMismatch);
            }
        }
    }
    Ok(())
}

struct GrainDirectory {
    gd: Vec<u32>,
    meta_intervals: Vec<(u64, u64)>,
    num_grains: u64,
}

fn read_and_validate_grain_directory(
    handle: &mut PositionedFile<'_>,
    header: &SparseHeader,
    file_sectors: u64,
    remaining_budget: &mut usize,
) -> Result<GrainDirectory, Error> {
    let num_grains = header.capacity.div_ceil(header.grain_size);
    let gd_entries = usize::try_from(num_grains.div_ceil(GT_ENTRIES as u64)).map_err(|_| Error::MalformedChain)?;
    let gd_bytes = gd_entries.checked_mul(4).ok_or(Error::MalformedChain)?;
    let retained = gd_bytes.checked_add(GT_BYTES).ok_or(Error::BudgetExceeded)?;
    if retained > *remaining_budget {
        return Err(Error::BudgetExceeded);
    }
    *remaining_budget -= retained;
    let gd_sectors = (gd_bytes as u64).div_ceil(SECTOR);
    let gd_end = header.gd_offset.checked_add(gd_sectors).filter(|&end| end <= file_sectors).ok_or(Error::MalformedChain)?;

    let mut gd_raw = vec![0u8; gd_bytes];
    handle.seek(SeekFrom::Start(header.gd_offset * SECTOR))?;
    handle.read_exact(&mut gd_raw)?;
    let gd: Vec<u32> = gd_raw.as_chunks::<4>().0.iter().map(|&c| u32::from_le_bytes(c)).collect();

    let mut meta_intervals: Vec<(u64, u64)> =
        vec![(0, 1), (header.descriptor_offset, header.descriptor_offset + header.descriptor_size), (header.gd_offset, gd_end)];
    for &gt_sector in &gd {
        if gt_sector == 0 {
            continue;
        }
        let gt_start = u64::from(gt_sector);
        let gt_end = gt_start.checked_add(GT_SECTORS).filter(|&end| end <= file_sectors).ok_or(Error::MalformedChain)?;
        meta_intervals.push((gt_start, gt_end));
    }
    if (header.flags & FLAG_REDUNDANT_GT) != 0 && header.rgd_offset != 0 {
        if header.rgd_offset == u64::MAX {
            return Err(Error::MalformedChain);
        }
        let rgd_end = header.rgd_offset.checked_add(gd_sectors).filter(|&end| end <= file_sectors).ok_or(Error::MalformedChain)?;
        meta_intervals.push((header.rgd_offset, rgd_end));
        handle.seek(SeekFrom::Start(header.rgd_offset * SECTOR))?;
        handle.read_exact(&mut gd_raw)?;
        for &chunk in gd_raw.as_chunks::<4>().0 {
            let rgt_sector = u32::from_le_bytes(chunk);
            if rgt_sector == 0 {
                continue;
            }
            let rgt_start = u64::from(rgt_sector);
            let rgt_end = rgt_start.checked_add(GT_SECTORS).filter(|&end| end <= file_sectors).ok_or(Error::MalformedChain)?;
            meta_intervals.push((rgt_start, rgt_end));
        }
    }
    meta_intervals.sort_unstable();
    if meta_intervals.windows(2).any(|w| w[0].1 > w[1].0) {
        return Err(Error::MalformedChain);
    }
    Ok(GrainDirectory { gd, meta_intervals, num_grains })
}

fn validate_grain_tables(
    handle: &mut PositionedFile<'_>,
    header: &SparseHeader,
    gd: &[u32],
    meta_intervals: &[(u64, u64)],
    num_grains: u64,
    file_sectors: u64,
    remaining_budget: usize,
) -> Result<(), Error> {
    let grain_size = header.grain_size;
    let zeroed_grain = (header.flags & FLAG_ZEROED_GRAIN) != 0;
    let mut gt_buf = [0u8; GT_BYTES];
    let mut allocated: Vec<u32> = Vec::new();
    for (gt_idx, &gt_sector) in gd.iter().enumerate() {
        if gt_sector == 0 {
            continue;
        }
        handle.seek(SeekFrom::Start(u64::from(gt_sector) * SECTOR))?;
        handle.read_exact(&mut gt_buf)?;
        for (i, &chunk) in gt_buf.as_chunks::<4>().0.iter().enumerate() {
            let gte = u32::from_le_bytes(chunk);
            let grain_index = (gt_idx as u64) * (GT_ENTRIES as u64) + (i as u64);
            if grain_index >= num_grains {
                if gte != 0 {
                    return Err(Error::MalformedChain);
                }
                continue;
            }
            match gte {
                0 => {}
                1 if zeroed_grain => {}
                1 => return Err(Error::MalformedChain),
                sector => {
                    let start = u64::from(sector);
                    if start < header.over_head || start.checked_add(grain_size).is_none_or(|end| end > file_sectors) {
                        return Err(Error::MalformedChain);
                    }
                    if (allocated.len() + 1).saturating_mul(4) > remaining_budget {
                        return Err(Error::BudgetExceeded);
                    }
                    allocated.push(sector);
                }
            }
        }
    }
    allocated.sort_unstable();
    if allocated.windows(2).any(|w| u64::from(w[0]) + grain_size > u64::from(w[1])) {
        return Err(Error::MalformedChain);
    }
    let mut meta_idx = 0;
    for &sector in &allocated {
        let start = u64::from(sector);
        let end = start + grain_size;
        while meta_idx < meta_intervals.len() && meta_intervals[meta_idx].1 <= start {
            meta_idx += 1;
        }
        if meta_idx < meta_intervals.len() && meta_intervals[meta_idx].0 < end {
            return Err(Error::MalformedChain);
        }
    }
    Ok(())
}

/// One parsed monolithic-sparse VMDK layer shared across every checkpoint chain that references it,
/// keeping one opened file descriptor and one parsed grain directory per unique VMDK file.
/// Parent file hints in descriptors are never opened or resolved.
pub struct SharedLayer {
    file: Arc<File>,
    io: Mutex<GtCache>,
    id: [u8; 16],
    cid: u32,
    capacity: u64,
    grain_bytes: u64,
    gd: Vec<u32>,
    depth: usize,
    parent: Option<Arc<Self>>,
}

impl SharedLayer {
    /// Open one layer in a monolithic-sparse VMDK snapshot chain using [`OpenOptions::default`].
    pub fn open_chain(
        file: Arc<File>,
        length: u64,
        id: [u8; 16],
        parent: Option<Arc<Self>>,
        remaining_budget: &mut usize,
    ) -> Result<Arc<Self>, Error> {
        Self::open_chain_with_options(file, length, id, parent, remaining_budget, OpenOptions::default())
    }

    /// Open one layer in a monolithic-sparse VMDK snapshot chain with explicit limits.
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
        let (header, file_sectors) = validate_chain_header(&mut handle, length, options)?;
        let desc_bytes = (header.descriptor_size * SECTOR) as usize;
        let mut desc_raw = vec![0u8; desc_bytes];
        handle.seek(SeekFrom::Start(header.descriptor_offset * SECTOR))?;
        handle.read_exact(&mut desc_raw)?;
        let desc = parse_chain_descriptor(&desc_raw)?;
        if desc.sectors != header.capacity {
            return Err(Error::MalformedChain);
        }
        let capacity = header.capacity * SECTOR;
        validate_chain_parent(&desc, capacity, id, parent.as_ref())?;
        let GrainDirectory { gd, meta_intervals, num_grains } =
            read_and_validate_grain_directory(&mut handle, &header, file_sectors, remaining_budget)?;
        validate_grain_tables(&mut handle, &header, &gd, &meta_intervals, num_grains, file_sectors, *remaining_budget)?;

        Ok(Arc::new(Self {
            file,
            io: Mutex::new(GtCache { gt_index: None, table: [0; GT_ENTRIES] }),
            id,
            cid: desc.cid,
            capacity,
            grain_bytes: header.grain_size * SECTOR,
            gd,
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
            let grain_idx = position / layer.grain_bytes;
            let in_grain = position % layer.grain_bytes;
            let count = (dst.len() as u64).min(layer.capacity - position).min(layer.grain_bytes - in_grain) as usize;
            let gt_idx = (grain_idx / GT_ENTRIES as u64) as usize;
            let gte_idx = (grain_idx % GT_ENTRIES as u64) as usize;
            let gt_sector = layer.gd[gt_idx];
            if gt_sector == 0 {
                if let Some(parent) = &layer.parent {
                    dst = &mut dst[..count];
                    layer = parent;
                    continue;
                }
                dst[..count].fill(0);
                return Ok(count);
            }
            let gte = {
                let mut cache = layer.io.lock().unwrap_or_else(|e| e.into_inner());
                if cache.gt_index != Some(gt_idx) {
                    cache.gt_index = None;
                    let mut buf = [0u8; GT_BYTES];
                    read_exact_at_offset(&layer.file, u64::from(gt_sector) * SECTOR, &mut buf)?;
                    for (slot, &chunk) in cache.table.iter_mut().zip(buf.as_chunks::<4>().0) {
                        *slot = u32::from_le_bytes(chunk);
                    }
                    cache.gt_index = Some(gt_idx);
                }
                cache.table[gte_idx]
            };
            match gte {
                0 => {
                    if let Some(parent) = &layer.parent {
                        dst = &mut dst[..count];
                        layer = parent;
                        continue;
                    }
                    dst[..count].fill(0);
                    return Ok(count);
                }
                1 => {
                    dst[..count].fill(0);
                    return Ok(count);
                }
                sector => {
                    read_exact_at_offset(&layer.file, u64::from(sector) * SECTOR + in_grain, &mut dst[..count])?;
                    return Ok(count);
                }
            }
        }
    }
}

/// Sequential reader over a [`SharedLayer`] VMDK snapshot chain.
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
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let count = self.head.read_at(self.position, buf)?;
        self.position += count as u64;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ChainDecoder, DEFAULT_MAX_VIRTUAL_SIZE, Decoder, Error, FLAG_REDUNDANT_GT, FLAG_VALID_NEWLINE, FLAG_ZEROED_GRAIN, GT_BYTES, GT_ENTRIES,
        GT_SECTORS, NO_PARENT_CID, OpenOptions, SECTOR, SharedLayer, checked_header, parse_uuid,
    };
    use img_vmdk::header::offsets;
    use std::io::{Read, Write};
    use std::sync::Arc;

    fn fmt_uuid(b: [u8; 16]) -> String {
        format!(
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
        )
    }

    fn stream_fixture(extents: &str, parent: &str, oversized: bool) -> Vec<u8> {
        const GRAIN: usize = 64 * 1024;
        let compressed = {
            let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
            encoder.write_all(&vec![0x5a; GRAIN]).unwrap();
            encoder.finish().unwrap()
        };
        let desc = format!("# Disk DescriptorFile\nversion=1\nCID=12345678\n{parent}\ncreateType=\"streamOptimized\"\n{extents}\n");
        let grain_sectors = (12 + compressed.len()).div_ceil(SECTOR as usize);
        let mut data = vec![0; (7 + grain_sectors) * SECTOR as usize];
        let h = &mut data[..SECTOR as usize];
        h[..4].copy_from_slice(b"KDMV");
        h[offsets::VERSION..][..4].copy_from_slice(&3_u32.to_le_bytes());
        h[offsets::FLAGS..][..4].copy_from_slice(&0x30001_u32.to_le_bytes());
        h[offsets::CAPACITY..][..8].copy_from_slice(&256_u64.to_le_bytes());
        h[offsets::GRAIN_SIZE..][..8].copy_from_slice(&(if oversized { 8192_u64 } else { 128 }).to_le_bytes());
        h[offsets::DESCRIPTOR_OFFSET..][..8].copy_from_slice(&1_u64.to_le_bytes());
        h[offsets::DESCRIPTOR_SIZE..][..8].copy_from_slice(&1_u64.to_le_bytes());
        h[offsets::NUM_GTES_PER_GT..][..4].copy_from_slice(&512_u32.to_le_bytes());
        h[offsets::GD_OFFSET..][..8].copy_from_slice(&2_u64.to_le_bytes());
        h[offsets::OVER_HEAD..][..8].copy_from_slice(&7_u64.to_le_bytes());
        h[73..77].copy_from_slice(b"\n \r\n");
        h[offsets::COMPRESS_ALGORITHM..][..2].copy_from_slice(&1_u16.to_le_bytes());
        data[512..][..desc.len()].copy_from_slice(desc.as_bytes());
        data[1024..][..4].copy_from_slice(&3_u32.to_le_bytes());
        data[1536..][..4].copy_from_slice(&7_u32.to_le_bytes());
        data[7 * 512 + 8..][..4].copy_from_slice(&(compressed.len() as u32).to_le_bytes());
        data[7 * 512 + 12..][..compressed.len()].copy_from_slice(&compressed);
        data
    }

    fn open(encoded: &[u8], size: usize, capacity: Option<u64>) -> Result<Decoder, Error> {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&[0x42; 512]).unwrap();
        file.write_all(encoded).unwrap();
        file.write_all(&[0x43; 512]).unwrap();
        Decoder::open_stream_region(file, 512, size as u64, capacity)
    }

    #[test]
    fn staged_reader_decodes_compressed_and_sparse_grains_in_a_bounded_region() {
        let encoded = stream_fixture("RW 256 SPARSE \"Test disk.vmdk\"", "parentCID=ffffffff", false);
        let mut reader = open(&encoded, encoded.len(), Some(128 * 1024)).unwrap();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes.len(), 128 * 1024);
        assert!(bytes[..64 * 1024].iter().all(|&b| b == 0x5a));
        assert!(bytes[64 * 1024..].iter().all(|&b| b == 0));
        assert!(matches!(open(&encoded, encoded.len(), Some(64 * 1024)), Err(Error::CapacityMismatch { .. })));
        let mut truncated = open(&encoded, encoded.len() - 512, None).unwrap();
        assert!(truncated.read_to_end(&mut Vec::new()).is_err());
    }

    #[test]
    fn follows_a_valid_footer_directory_but_rejects_inconsistent_geometry() {
        let mut encoded = stream_fixture("RW 256 SPARSE \"disk.vmdk\"", "parentCID=ffffffff", false);
        let footer = encoded[..512].to_vec();
        let footer_at = encoded.len();
        encoded.extend_from_slice(&footer);
        encoded.extend_from_slice(&[0; 512]);
        encoded[offsets::GD_OFFSET..][..8].copy_from_slice(&u64::MAX.to_le_bytes());
        let mut reader = open(&encoded, encoded.len(), None).unwrap();
        let mut data = [0; 512];
        reader.read_exact(&mut data).unwrap();
        assert_eq!(data, [0x5a; 512]);
        encoded[footer_at + offsets::CAPACITY..][..8].copy_from_slice(&128_u64.to_le_bytes());
        assert!(open(&encoded, encoded.len(), None).is_err());
    }

    #[test]
    fn standalone_reads_monolithic_sparse_but_ovf_requires_stream_layout() {
        let encoded = stream_fixture("RW 256 SPARSE \"disk.vmdk\"", "parentCID=ffffffff", false);
        let mut plain = Vec::from(&encoded[..7 * 512]);
        plain.extend([0x23; 64 * 1024]);
        plain[offsets::VERSION..][..4].copy_from_slice(&1_u32.to_le_bytes());
        plain[offsets::FLAGS..][..4].copy_from_slice(&1_u32.to_le_bytes());
        plain[offsets::COMPRESS_ALGORITHM..][..2].fill(0);
        let start = plain.windows(b"streamOptimized".len()).position(|w| w == b"streamOptimized").unwrap();
        plain[start..start + b"monolithicSparse".len()].copy_from_slice(b"monolithicSparse");
        let end = start + b"monolithicSparse".len();
        let line = b"\"\nRW 256 SPARSE \"disk.vmdk\"\n";
        plain[end..512 * 2].fill(0);
        plain[end..end + line.len()].copy_from_slice(line);
        assert!(open(&plain, plain.len(), None).is_err());
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&plain).unwrap();
        let mut loader = Decoder::open_standalone(file, plain.len() as u64).unwrap();
        let mut bytes = Vec::new();
        loader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes.len(), 128 * 1024);
        assert!(bytes[..64 * 1024].iter().all(|&b| b == 0x23));
        assert!(bytes[64 * 1024..].iter().all(|&b| b == 0));
    }

    #[test]
    fn refuses_parents_split_extents_nonlocal_names_and_large_geometry() {
        for (extents, parent, oversized) in [
            ("RW 256 SPARSE \"disk.vmdk\"", "parentCID=aa7766ff", false),
            ("RW 128 SPARSE \"disk.vmdk\"\nRW 128 SPARSE \"extra.vmdk\"", "parentCID=ffffffff", false),
            ("RW 256 SPARSE \"../disk.vmdk\"", "parentCID=ffffffff", false),
            ("RW 256 SPARSE \"disk.vmdk\"", "parentCID=ffffffff", true),
        ] {
            let encoded = stream_fixture(extents, parent, oversized);
            assert!(open(&encoded, encoded.len(), None).is_err(), "{extents}");
        }
    }

    #[derive(Clone, Copy)]
    enum GrainSpec {
        Unallocated,
        Zeroed,
        Data(u8),
    }

    struct VmdkLayerSpec<'a> {
        version: u32,
        flags: u32,
        capacity_sectors: u64,
        grain_sectors: u64,
        cid: u32,
        parent_cid: u32,
        image_uuid: [u8; 16],
        parent_uuid: Option<[u8; 16]>,
        parent_hint: Option<&'a str>,
        create_type: &'a str,
        grains: &'a [GrainSpec],
    }

    fn monolithic_vmdk(spec: &VmdkLayerSpec<'_>) -> Vec<u8> {
        let num_grains = spec.capacity_sectors.div_ceil(spec.grain_sectors) as usize;
        assert_eq!(spec.grains.len(), num_grains);
        let gd_entries = num_grains.div_ceil(GT_ENTRIES);
        let gd_sectors = (gd_entries * 4).div_ceil(SECTOR as usize) as u64;
        let desc_offset = 1u64;
        let desc_sectors = 2u64;
        let gd_offset = desc_offset + desc_sectors;
        let mut next_sector = gd_offset + gd_sectors;

        let mut gt_sectors = vec![0u32; gd_entries];
        for (gt_idx, slot) in gt_sectors.iter_mut().enumerate() {
            let start = gt_idx * GT_ENTRIES;
            let end = (start + GT_ENTRIES).min(num_grains);
            if spec.grains[start..end].iter().any(|g| !matches!(g, GrainSpec::Unallocated)) {
                *slot = next_sector as u32;
                next_sector += GT_SECTORS;
            }
        }
        let over_head = next_sector;

        let mut desc = format!(
            "# Disk DescriptorFile\nversion=1\nCID={:08x}\nparentCID={:08x}\ncreateType=\"{}\"\n",
            spec.cid, spec.parent_cid, spec.create_type
        );
        if let Some(hint) = spec.parent_hint {
            desc.push_str(&format!("parentFileNameHint=\"{hint}\"\n"));
        }
        desc.push_str(&format!("RW {} SPARSE \"disk.vmdk\"\n", spec.capacity_sectors));
        desc.push_str(&format!("ddb.uuid.image = \"{}\"\n", fmt_uuid(spec.image_uuid)));
        if let Some(p) = spec.parent_uuid {
            desc.push_str(&format!("ddb.uuid.parent = \"{}\"\n", fmt_uuid(p)));
        }

        let mut data = vec![0u8; (over_head * SECTOR) as usize];
        let h = &mut data[..SECTOR as usize];
        h[..4].copy_from_slice(b"KDMV");
        h[offsets::VERSION..][..4].copy_from_slice(&spec.version.to_le_bytes());
        h[offsets::FLAGS..][..4].copy_from_slice(&spec.flags.to_le_bytes());
        h[offsets::CAPACITY..][..8].copy_from_slice(&spec.capacity_sectors.to_le_bytes());
        h[offsets::GRAIN_SIZE..][..8].copy_from_slice(&spec.grain_sectors.to_le_bytes());
        h[offsets::DESCRIPTOR_OFFSET..][..8].copy_from_slice(&desc_offset.to_le_bytes());
        h[offsets::DESCRIPTOR_SIZE..][..8].copy_from_slice(&desc_sectors.to_le_bytes());
        h[offsets::NUM_GTES_PER_GT..][..4].copy_from_slice(&(GT_ENTRIES as u32).to_le_bytes());
        h[offsets::GD_OFFSET..][..8].copy_from_slice(&gd_offset.to_le_bytes());
        h[offsets::OVER_HEAD..][..8].copy_from_slice(&over_head.to_le_bytes());
        h[73..77].copy_from_slice(b"\n \r\n");

        assert!(desc.len() <= (desc_sectors * SECTOR) as usize);
        data[(desc_offset * SECTOR) as usize..][..desc.len()].copy_from_slice(desc.as_bytes());
        for (i, &gt_sector) in gt_sectors.iter().enumerate() {
            data[(gd_offset * SECTOR) as usize + i * 4..][..4].copy_from_slice(&gt_sector.to_le_bytes());
        }

        let grain_bytes = (spec.grain_sectors * SECTOR) as usize;
        for (gt_idx, &gt_sector) in gt_sectors.iter().enumerate() {
            if gt_sector == 0 {
                continue;
            }
            let gt_byte_off = (u64::from(gt_sector) * SECTOR) as usize;
            let start = gt_idx * GT_ENTRIES;
            let end = (start + GT_ENTRIES).min(num_grains);
            for (local, g) in spec.grains[start..end].iter().enumerate() {
                let gte: u32 = match *g {
                    GrainSpec::Unallocated => 0,
                    GrainSpec::Zeroed => 1,
                    GrainSpec::Data(fill) => {
                        let sector = (data.len() as u64 / SECTOR) as u32;
                        data.extend(std::iter::repeat_n(fill, grain_bytes));
                        sector
                    }
                };
                data[gt_byte_off + local * 4..][..4].copy_from_slice(&gte.to_le_bytes());
            }
        }
        data
    }

    fn open_mem_layer(bytes: &[u8], id: [u8; 16], parent: Option<Arc<SharedLayer>>, budget: &mut usize) -> Result<Arc<SharedLayer>, Error> {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(bytes).unwrap();
        SharedLayer::open_chain(Arc::new(file), bytes.len() as u64, id, parent, budget)
    }

    #[test]
    fn shared_chain_merges_parent_child_and_zeroed_grains_across_grain_sizes() {
        let root_id = parse_uuid("10000000-0000-0000-0000-000000000501").unwrap();
        let child_id = parse_uuid("10000000-0000-0000-0000-000000000502").unwrap();
        let leaf_id = parse_uuid("10000000-0000-0000-0000-000000000503").unwrap();

        let root_bytes = monolithic_vmdk(&VmdkLayerSpec {
            version: 1,
            flags: FLAG_VALID_NEWLINE,
            capacity_sectors: 32,
            grain_sectors: 8,
            cid: 0x1111_1111,
            parent_cid: NO_PARENT_CID,
            image_uuid: root_id,
            parent_uuid: Some([0; 16]),
            parent_hint: None,
            create_type: "monolithicSparse",
            grains: &[GrainSpec::Data(0x11), GrainSpec::Unallocated, GrainSpec::Data(0x33), GrainSpec::Data(0x44)],
        });
        let child_bytes = monolithic_vmdk(&VmdkLayerSpec {
            version: 1,
            flags: FLAG_VALID_NEWLINE,
            capacity_sectors: 32,
            grain_sectors: 16,
            cid: 0x2222_2222,
            parent_cid: 0x1111_1111,
            image_uuid: child_id,
            parent_uuid: Some(root_id),
            parent_hint: Some("../outside-must-never-be-opened.vmdk"),
            create_type: "monolithicSparse",
            grains: &[GrainSpec::Unallocated, GrainSpec::Data(0xaa)],
        });
        let leaf_bytes = monolithic_vmdk(&VmdkLayerSpec {
            version: 2,
            flags: FLAG_VALID_NEWLINE | FLAG_ZEROED_GRAIN,
            capacity_sectors: 32,
            grain_sectors: 8,
            cid: 0x3333_3333,
            parent_cid: 0x2222_2222,
            image_uuid: leaf_id,
            parent_uuid: Some(child_id),
            parent_hint: Some("/etc/passwd"),
            create_type: "monolithicSparse",
            grains: &[GrainSpec::Zeroed, GrainSpec::Data(0x22), GrainSpec::Unallocated, GrainSpec::Zeroed],
        });

        let mut budget = 64 * 1024 * 1024;
        let root = open_mem_layer(&root_bytes, root_id, None, &mut budget).unwrap();
        let child = open_mem_layer(&child_bytes, child_id, Some(Arc::clone(&root)), &mut budget).unwrap();
        let leaf = open_mem_layer(&leaf_bytes, leaf_id, Some(Arc::clone(&child)), &mut budget).unwrap();

        let read_all = |layer: Arc<SharedLayer>| {
            let mut dec = ChainDecoder::new(layer);
            assert_eq!(dec.virtual_size(), 32 * SECTOR);
            let mut out = Vec::new();
            let mut chunk = [0u8; 777];
            loop {
                let n = dec.read(&mut chunk).unwrap();
                if n == 0 {
                    break;
                }
                out.extend_from_slice(&chunk[..n]);
            }
            out
        };

        let r = read_all(root);
        let c = read_all(child);
        let l = read_all(leaf);
        let blk = |fill| vec![fill; (8 * SECTOR) as usize];
        assert_eq!(r, [blk(0x11), blk(0x00), blk(0x33), blk(0x44)].concat());
        assert_eq!(c, [blk(0x11), blk(0x00), blk(0xaa), blk(0xaa)].concat());
        assert_eq!(l, [blk(0x00), blk(0x22), blk(0xaa), blk(0x00)].concat());
    }

    #[test]
    fn shared_chain_rejects_mismatched_uuids_cids_geometry_flags_overlaps_and_budget() {
        let root_id = parse_uuid("10000000-0000-0000-0000-000000000601").unwrap();
        let child_id = parse_uuid("10000000-0000-0000-0000-000000000602").unwrap();
        let other_id = parse_uuid("10000000-0000-0000-0000-000000000603").unwrap();

        let valid_root = monolithic_vmdk(&VmdkLayerSpec {
            version: 1,
            flags: FLAG_VALID_NEWLINE,
            capacity_sectors: 16,
            grain_sectors: 8,
            cid: 0x1234_5678,
            parent_cid: NO_PARENT_CID,
            image_uuid: root_id,
            parent_uuid: None,
            parent_hint: None,
            create_type: "monolithicSparse",
            grains: &[GrainSpec::Data(0x55), GrainSpec::Unallocated],
        });
        let mut budget = 64 * 1024;
        let root = open_mem_layer(&valid_root, root_id, None, &mut budget).unwrap();
        assert!(matches!(open_mem_layer(&valid_root, other_id, None, &mut budget), Err(Error::UuidMismatch)));

        let hinted_root = monolithic_vmdk(&VmdkLayerSpec {
            version: 1,
            flags: FLAG_VALID_NEWLINE,
            capacity_sectors: 16,
            grain_sectors: 8,
            cid: 0x1234_5678,
            parent_cid: NO_PARENT_CID,
            image_uuid: root_id,
            parent_uuid: None,
            parent_hint: Some("base.vmdk"),
            create_type: "monolithicSparse",
            grains: &[GrainSpec::Unallocated, GrainSpec::Unallocated],
        });
        assert!(matches!(open_mem_layer(&hinted_root, root_id, None, &mut budget), Err(Error::ParentMissing)));

        for bad_child in [
            monolithic_vmdk(&VmdkLayerSpec {
                version: 1,
                flags: FLAG_VALID_NEWLINE,
                capacity_sectors: 16,
                grain_sectors: 8,
                cid: 0x2222_2222,
                parent_cid: 0x9999_9999,
                image_uuid: child_id,
                parent_uuid: Some(root_id),
                parent_hint: None,
                create_type: "monolithicSparse",
                grains: &[GrainSpec::Unallocated, GrainSpec::Unallocated],
            }),
            monolithic_vmdk(&VmdkLayerSpec {
                version: 1,
                flags: FLAG_VALID_NEWLINE,
                capacity_sectors: 16,
                grain_sectors: 8,
                cid: 0x2222_2222,
                parent_cid: 0x1234_5678,
                image_uuid: child_id,
                parent_uuid: Some(other_id),
                parent_hint: None,
                create_type: "monolithicSparse",
                grains: &[GrainSpec::Unallocated, GrainSpec::Unallocated],
            }),
            monolithic_vmdk(&VmdkLayerSpec {
                version: 1,
                flags: FLAG_VALID_NEWLINE,
                capacity_sectors: 16,
                grain_sectors: 8,
                cid: 0x2222_2222,
                parent_cid: NO_PARENT_CID,
                image_uuid: child_id,
                parent_uuid: Some(root_id),
                parent_hint: None,
                create_type: "monolithicSparse",
                grains: &[GrainSpec::Unallocated, GrainSpec::Unallocated],
            }),
            monolithic_vmdk(&VmdkLayerSpec {
                version: 1,
                flags: FLAG_VALID_NEWLINE,
                capacity_sectors: 24,
                grain_sectors: 8,
                cid: 0x2222_2222,
                parent_cid: 0x1234_5678,
                image_uuid: child_id,
                parent_uuid: Some(root_id),
                parent_hint: None,
                create_type: "monolithicSparse",
                grains: &[GrainSpec::Unallocated, GrainSpec::Unallocated, GrainSpec::Unallocated],
            }),
            monolithic_vmdk(&VmdkLayerSpec {
                version: 1,
                flags: FLAG_VALID_NEWLINE,
                capacity_sectors: 16,
                grain_sectors: 8,
                cid: 0x2222_2222,
                parent_cid: 0x1234_5678,
                image_uuid: child_id,
                parent_uuid: Some(root_id),
                parent_hint: None,
                create_type: "streamOptimized",
                grains: &[GrainSpec::Unallocated, GrainSpec::Unallocated],
            }),
            monolithic_vmdk(&VmdkLayerSpec {
                version: 1,
                flags: FLAG_VALID_NEWLINE,
                capacity_sectors: 16,
                grain_sectors: 8,
                cid: 0x2222_2222,
                parent_cid: 0x1234_5678,
                image_uuid: child_id,
                parent_uuid: Some(root_id),
                parent_hint: None,
                create_type: "monolithicSparse",
                grains: &[GrainSpec::Zeroed, GrainSpec::Unallocated],
            }),
        ] {
            assert!(open_mem_layer(&bad_child, child_id, Some(Arc::clone(&root)), &mut budget).is_err());
        }

        let mut unclean = valid_root.clone();
        unclean[offsets::UNCLEAN_SHUTDOWN] = 1;
        assert!(open_mem_layer(&unclean, root_id, None, &mut budget).is_err());

        let mut bad_flags = valid_root.clone();
        bad_flags[offsets::FLAGS..][..4].copy_from_slice(&0x10001_u32.to_le_bytes());
        assert!(open_mem_layer(&bad_flags, root_id, None, &mut budget).is_err());

        let mut aliased = valid_root.clone();
        let gt_sector = u32::from_le_bytes(aliased[3 * 512..3 * 512 + 4].try_into().unwrap()) as usize;
        let first_gte = u32::from_le_bytes(aliased[gt_sector * 512..gt_sector * 512 + 4].try_into().unwrap());
        aliased[gt_sector * 512 + 4..gt_sector * 512 + 8].copy_from_slice(&first_gte.to_le_bytes());
        assert!(open_mem_layer(&aliased, root_id, None, &mut budget).is_err());

        let mut trailing = valid_root.clone();
        trailing[gt_sector * 512 + 8..gt_sector * 512 + 12].copy_from_slice(&first_gte.to_le_bytes());
        assert!(open_mem_layer(&trailing, root_id, None, &mut budget).is_err());

        let mut zero_budget = 0usize;
        assert!(matches!(open_mem_layer(&valid_root, root_id, None, &mut zero_budget), Err(Error::BudgetExceeded)));
        // Budget must also cover the retained grain-table cache (GT_BYTES = 2048).
        let mut tiny_budget = 64usize;
        assert!(matches!(open_mem_layer(&valid_root, root_id, None, &mut tiny_budget), Err(Error::BudgetExceeded)));
        // Chain depth cap rejects deeper chains before parsing.
        let mut shared_file = tempfile::tempfile().unwrap();
        shared_file.write_all(&valid_root).unwrap();
        let shared = Arc::new(shared_file);
        let mut depth_budget = 64 * 1024;
        assert!(matches!(
            SharedLayer::open_chain_with_options(
                Arc::clone(&shared),
                valid_root.len() as u64,
                root_id,
                Some(Arc::clone(&root)),
                &mut depth_budget,
                OpenOptions::default().with_max_chain_depth(1),
            ),
            Err(Error::ChainTooDeep { limit: 1 })
        ));
        // Two independent SharedLayers opening the same Arc<File> do not race on a shared cursor.
        let l1 = SharedLayer::open_chain(Arc::clone(&shared), valid_root.len() as u64, root_id, None, &mut depth_budget).unwrap();
        let l2 = SharedLayer::open_chain(shared, valid_root.len() as u64, root_id, None, &mut depth_budget).unwrap();
        let mut d1 = ChainDecoder::new(l1);
        let mut d2 = ChainDecoder::new(l2);
        let mut out1 = Vec::new();
        let mut out2 = Vec::new();
        d1.read_to_end(&mut out1).unwrap();
        d2.read_to_end(&mut out2).unwrap();
        assert_eq!(out1, out2);
    }

    #[test]
    fn shared_chain_validates_redundant_grain_directory_metadata_and_reads_primary() {
        let root_id = parse_uuid("10000000-0000-0000-0000-000000000651").unwrap();
        let base = monolithic_vmdk(&VmdkLayerSpec {
            version: 1,
            flags: FLAG_VALID_NEWLINE | FLAG_REDUNDANT_GT,
            capacity_sectors: 16,
            grain_sectors: 8,
            cid: 0x1234_5678,
            parent_cid: NO_PARENT_CID,
            image_uuid: root_id,
            parent_uuid: None,
            parent_hint: None,
            create_type: "monolithicSparse",
            grains: &[GrainSpec::Data(0x7a), GrainSpec::Unallocated],
        });
        let rgd_sector = (base.len() as u64) / SECTOR;
        let rgt_sector = rgd_sector + 1;
        let mut with_rgd = base;
        with_rgd[offsets::RGD_OFFSET..][..8].copy_from_slice(&rgd_sector.to_le_bytes());
        let mut rgd_block = vec![0u8; SECTOR as usize];
        rgd_block[..4].copy_from_slice(&(rgt_sector as u32).to_le_bytes());
        with_rgd.extend_from_slice(&rgd_block);
        with_rgd.extend(std::iter::repeat_n(0u8, GT_BYTES));

        let mut budget = 64 * 1024;
        let layer = open_mem_layer(&with_rgd, root_id, None, &mut budget).unwrap();
        let mut dec = ChainDecoder::new(layer);
        let mut out = Vec::new();
        dec.read_to_end(&mut out).unwrap();
        let expected = [vec![0x7a; (8 * SECTOR) as usize], vec![0x00; (8 * SECTOR) as usize]].concat();
        assert_eq!(out, expected);

        let mut overlaps_rgd = with_rgd.clone();
        let primary_gt = u32::from_le_bytes(overlaps_rgd[3 * 512..3 * 512 + 4].try_into().unwrap()) as usize;
        overlaps_rgd.extend(std::iter::repeat_n(0u8, (8 * SECTOR) as usize));
        overlaps_rgd[primary_gt * 512 + 4..primary_gt * 512 + 8].copy_from_slice(&(rgd_sector as u32).to_le_bytes());
        assert!(open_mem_layer(&overlaps_rgd, root_id, None, &mut budget).is_err());

        let mut oob_rgd = with_rgd.clone();
        oob_rgd[offsets::RGD_OFFSET..][..8].copy_from_slice(&999_999_u64.to_le_bytes());
        assert!(open_mem_layer(&oob_rgd, root_id, None, &mut budget).is_err());

        let mut aliased_rgd = with_rgd;
        let gd_offset = u64::from_le_bytes(aliased_rgd[offsets::GD_OFFSET..][..8].try_into().unwrap());
        aliased_rgd[offsets::RGD_OFFSET..][..8].copy_from_slice(&gd_offset.to_le_bytes());
        assert!(open_mem_layer(&aliased_rgd, root_id, None, &mut budget).is_err());
    }

    proptest::proptest! {
        #[test]
        fn differencing_chain_matches_sector_overlay_across_grain_sizes(
            root_gs_pow in 3u32..=5,
            child_gs_pow in 3u32..=5,
            root_pattern in proptest::collection::vec(0u8..=4, 8),
            child_pattern in proptest::collection::vec(0u8..=5, 8),
        ) {
            let root_gs = 1u64 << root_gs_pow;
            let child_gs = 1u64 << child_gs_pow;
            let capacity_sectors = 64u64;
            let to_specs = |pat: &[u8], count: usize, allow_zero: bool| -> Vec<GrainSpec> {
                (0..count).map(|i| {
                    let v = pat[i % pat.len()];
                    match v {
                        0 => GrainSpec::Unallocated,
                        1 if allow_zero => GrainSpec::Zeroed,
                        other => GrainSpec::Data(other.wrapping_mul(37).max(1)),
                    }
                }).collect()
            };
            let root_grains = to_specs(&root_pattern, (capacity_sectors / root_gs) as usize, false);
            let child_grains = to_specs(&child_pattern, (capacity_sectors / child_gs) as usize, true);

            let root_id = parse_uuid("10000000-0000-0000-0000-000000000701").unwrap();
            let child_id = parse_uuid("10000000-0000-0000-0000-000000000702").unwrap();
            let root_bytes = monolithic_vmdk(&VmdkLayerSpec {
                version: 1,
                flags: FLAG_VALID_NEWLINE,
                capacity_sectors,
                grain_sectors: root_gs,
                cid: 0x0a0b_0c0d,
                parent_cid: NO_PARENT_CID,
                image_uuid: root_id,
                parent_uuid: None,
                parent_hint: None,
                create_type: "monolithicSparse",
                grains: &root_grains,
            });
            let child_bytes = monolithic_vmdk(&VmdkLayerSpec {
                version: 2,
                flags: FLAG_VALID_NEWLINE | FLAG_ZEROED_GRAIN,
                capacity_sectors,
                grain_sectors: child_gs,
                cid: 0x0e0f_1011,
                parent_cid: 0x0a0b_0c0d,
                image_uuid: child_id,
                parent_uuid: Some(root_id),
                parent_hint: Some("base.vmdk"),
                create_type: "monolithicSparse",
                grains: &child_grains,
            });

            let mut expected = vec![0u8; (capacity_sectors * SECTOR) as usize];
            for (i, spec) in root_grains.iter().enumerate() {
                if let GrainSpec::Data(fill) = *spec {
                    let start = i * (root_gs * SECTOR) as usize;
                    expected[start..start + (root_gs * SECTOR) as usize].fill(fill);
                }
            }
            for (i, spec) in child_grains.iter().enumerate() {
                let start = i * (child_gs * SECTOR) as usize;
                let end = start + (child_gs * SECTOR) as usize;
                match *spec {
                    GrainSpec::Unallocated => {}
                    GrainSpec::Zeroed => expected[start..end].fill(0),
                    GrainSpec::Data(fill) => expected[start..end].fill(fill),
                }
            }

            let mut budget = 64 * 1024 * 1024;
            let root = open_mem_layer(&root_bytes, root_id, None, &mut budget).unwrap();
            let child = open_mem_layer(&child_bytes, child_id, Some(root), &mut budget).unwrap();
            let mut dec = ChainDecoder::new(child);
            let mut actual = Vec::new();
            dec.read_to_end(&mut actual).unwrap();
            proptest::prop_assert_eq!(actual, expected);
        }
    }

    #[test]
    fn oversized_vmdk_reports_too_large_while_corrupt_headers_stay_malformed() {
        let mut header = [0u8; SECTOR as usize];
        header[0..4].copy_from_slice(b"KDMV");
        header[4..8].copy_from_slice(&1u32.to_le_bytes());
        header[8..12].copy_from_slice(&1u32.to_le_bytes());
        let over_sectors = (DEFAULT_MAX_VIRTUAL_SIZE + (1u64 << 30)) / SECTOR;
        header[12..20].copy_from_slice(&over_sectors.to_le_bytes());
        header[20..28].copy_from_slice(&128u64.to_le_bytes());
        header[28..36].copy_from_slice(&1u64.to_le_bytes());
        header[36..44].copy_from_slice(&1u64.to_le_bytes());
        header[44..48].copy_from_slice(&512u32.to_le_bytes());
        header[73] = b'\n';
        header[74] = b' ';
        header[75] = b'\r';
        header[76] = b'\n';
        assert!(matches!(checked_header(&header, 4 * SECTOR, OpenOptions::default()), Err(Error::TooLarge { .. })));

        header[12..20].copy_from_slice(&0u64.to_le_bytes());
        assert!(matches!(checked_header(&header, 4 * SECTOR, OpenOptions::default()), Err(Error::Malformed)));
    }
}
