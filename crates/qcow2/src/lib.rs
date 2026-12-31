//! Standalone QEMU QCOW2 v2/v3 reader based on the published QCOW2 image format specification
//! (<https://www.qemu.org/docs/master/interop/qcow2.html>).
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
//!
//! Reads uncompressed and raw-deflate-compressed standalone images in process without invoking
//! external tools or opening backing/external data files.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use craft_gzip::InflateError;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

/// Default maximum virtual disk size accepted by [`OpenOptions::default`] (128 GiB).
pub const DEFAULT_MAX_VIRTUAL_SIZE: u64 = 128 * 1024 * 1024 * 1024;

/// Default cumulative cap on L1 + L2 metadata bytes inspected upfront during `open` (64 MiB).
pub const DEFAULT_METADATA_BUDGET: u64 = 64 * 1024 * 1024;

const MAGIC: &[u8; 4] = b"QFI\xfb";
const MIN_V2_HEADER: usize = 72;
const MIN_V3_HEADER: usize = 104;
const MIN_CLUSTER_BITS: u32 = 9;
const MAX_CLUSTER_BITS: u32 = 21;
const L1_OFFSET_MASK: u64 = 0x00ff_ffff_ffff_fe00;
const L2_OFFSET_MASK: u64 = 0x00ff_ffff_ffff_fe00;
const OFLAG_COPIED: u64 = 1 << 63;
const OFLAG_COMPRESSED: u64 = 1 << 62;
const OFLAG_ZERO: u64 = 1;

const INCOMPAT_DIRTY: u64 = 1 << 0;
const INCOMPAT_CORRUPT: u64 = 1 << 1;
const INCOMPAT_DATA_FILE: u64 = 1 << 2;
const INCOMPAT_COMPRESSION_TYPE: u64 = 1 << 3;
const INCOMPAT_EXTENDED_L2: u64 = 1 << 4;
const KNOWN_INCOMPAT: u64 = INCOMPAT_DIRTY | INCOMPAT_CORRUPT | INCOMPAT_DATA_FILE | INCOMPAT_COMPRESSION_TYPE | INCOMPAT_EXTENDED_L2;

/// Limits applied when validating and opening a QCOW2 image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OpenOptions {
    /// Maximum virtual disk capacity in bytes.
    pub max_virtual_size: u64,
    /// Cumulative cap on L1 + L2 metadata bytes read upfront during `open`.
    pub metadata_budget: u64,
}

impl Default for OpenOptions {
    fn default() -> Self {
        Self { max_virtual_size: DEFAULT_MAX_VIRTUAL_SIZE, metadata_budget: DEFAULT_METADATA_BUDGET }
    }
}

impl OpenOptions {
    /// Construct options with an explicit virtual disk size cap and default metadata budget.
    pub const fn with_max_virtual_size(max_virtual_size: u64) -> Self {
        Self { max_virtual_size, metadata_budget: DEFAULT_METADATA_BUDGET }
    }

    /// Set the cumulative metadata budget inspected upfront during `open`.
    pub const fn with_metadata_budget(mut self, metadata_budget: u64) -> Self {
        self.metadata_budget = metadata_budget;
        self
    }
}

/// Failure while validating or opening a QCOW2 disk image.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("malformed or unsupported QCOW2 disk")]
    Malformed,
    #[error("QCOW2 virtual disk size ({virtual_size} bytes) exceeds limit ({max_virtual_size} bytes)")]
    TooLarge { virtual_size: u64, max_virtual_size: u64 },
    #[error("QCOW2 disks with a backing file are not supported; flatten the disk first")]
    Backed,
    #[error("encrypted QCOW2 disks are not supported")]
    Encrypted,
    #[error("QCOW2 disks with internal snapshots are not supported")]
    InternalSnapshots,
    #[error("QCOW2 disk is marked dirty or in use")]
    Dirty,
    #[error("QCOW2 disk is marked corrupt")]
    Corrupt,
    #[error("QCOW2 disks with an external data file are not supported")]
    ExternalDataFile,
    #[error("QCOW2 compression type is not supported")]
    UnsupportedCompression,
    #[error("QCOW2 disks with extended L2 entries are not supported")]
    ExtendedL2,
    #[error("QCOW2 metadata exceeds the validation budget")]
    BudgetExceeded,
    #[error(transparent)]
    Io(#[from] io::Error),
}

fn be_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]])
}

fn be_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_be_bytes([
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

fn ranges_overlap(a_start: u64, a_len: u64, b_start: u64, b_len: u64) -> bool {
    let Some(a_end) = a_start.checked_add(a_len) else {
        return true;
    };
    let Some(b_end) = b_start.checked_add(b_len) else {
        return true;
    };
    a_start < b_end && b_start < a_end
}

fn compressed_span(entry: u64, cluster_bits: u32, cluster_size: u64, file_length: u64) -> Result<(u64, usize), Error> {
    let x = 62 - (cluster_bits - 8);
    let host_offset = entry & ((1u64 << x) - 1);
    let nb_csectors = (entry >> x) & ((1u64 << (62 - x)) - 1);
    if host_offset < cluster_size || host_offset >= file_length {
        return Err(Error::Malformed);
    }
    let raw_len = nb_csectors
        .checked_add(1)
        .and_then(|s| s.checked_mul(512))
        .and_then(|n| n.checked_sub(host_offset & 511))
        .filter(|&n| n > 0)
        .ok_or(Error::Malformed)?;
    let clamped = raw_len.min(file_length - host_offset);
    if clamped == 0 || clamped > cluster_size.saturating_add(1024) {
        return Err(Error::Malformed);
    }
    usize::try_from(clamped).map(|n| (host_offset, n)).map_err(|_| Error::Malformed)
}

fn read_u64_table<R: Read + Seek>(file: &mut R, offset: u64, entries: usize) -> Result<Vec<u64>, Error> {
    let byte_len = entries.checked_mul(8).ok_or(Error::Malformed)?;
    let mut raw = vec![0u8; byte_len];
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut raw)?;
    Ok(raw.as_chunks::<8>().0.iter().map(|chunk| u64::from_be_bytes(*chunk)).collect())
}

struct HeaderInfo {
    version: u32,
    cluster_bits: u32,
    cluster_size: u64,
    virtual_size: u64,
    l1_size: u32,
    l1_table_offset: u64,
}

fn parse_header<R: Read + Seek>(file: &mut R, length: u64, options: OpenOptions) -> Result<HeaderInfo, Error> {
    if length < MIN_V2_HEADER as u64 {
        return Err(Error::Malformed);
    }
    let mut h2 = [0u8; MIN_V2_HEADER];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut h2)?;
    if &h2[..4] != MAGIC {
        return Err(Error::Malformed);
    }
    let version = be_u32(&h2, 4);
    if !matches!(version, 2 | 3) {
        return Err(Error::Malformed);
    }
    if be_u64(&h2, 8) != 0 || be_u32(&h2, 16) != 0 {
        return Err(Error::Backed);
    }
    let cluster_bits = be_u32(&h2, 20);
    if !(MIN_CLUSTER_BITS..=MAX_CLUSTER_BITS).contains(&cluster_bits) {
        return Err(Error::Malformed);
    }
    let cluster_size = 1u64 << cluster_bits;
    let virtual_size = be_u64(&h2, 24);
    if virtual_size == 0 || !virtual_size.is_multiple_of(512) {
        return Err(Error::Malformed);
    }
    if virtual_size > options.max_virtual_size {
        return Err(Error::TooLarge { virtual_size, max_virtual_size: options.max_virtual_size });
    }
    if be_u32(&h2, 32) != 0 {
        return Err(Error::Encrypted);
    }
    let l1_size = be_u32(&h2, 36);
    let l1_table_offset = be_u64(&h2, 40);
    if be_u32(&h2, 60) != 0 || be_u64(&h2, 64) != 0 {
        return Err(Error::InternalSnapshots);
    }
    if version == 3 {
        validate_v3_header(file, length, cluster_size)?;
    } else if (MIN_V2_HEADER as u64) > cluster_size {
        return Err(Error::Malformed);
    }
    Ok(HeaderInfo { version, cluster_bits, cluster_size, virtual_size, l1_size, l1_table_offset })
}

fn validate_v3_header<R: Read>(file: &mut R, length: u64, cluster_size: u64) -> Result<(), Error> {
    if length < MIN_V3_HEADER as u64 {
        return Err(Error::Malformed);
    }
    let mut h3 = [0u8; MIN_V3_HEADER - MIN_V2_HEADER];
    file.read_exact(&mut h3)?;
    let incompat = be_u64(&h3, 0);
    let refcount_order = be_u32(&h3, 24);
    let header_length = be_u32(&h3, 28);
    if u64::from(header_length) < MIN_V3_HEADER as u64
        || u64::from(header_length) > cluster_size
        || u64::from(header_length) > length
        || refcount_order > 6
    {
        return Err(Error::Malformed);
    }
    if incompat & INCOMPAT_DIRTY != 0 {
        return Err(Error::Dirty);
    }
    if incompat & INCOMPAT_CORRUPT != 0 {
        return Err(Error::Corrupt);
    }
    if incompat & INCOMPAT_DATA_FILE != 0 {
        return Err(Error::ExternalDataFile);
    }
    if incompat & INCOMPAT_EXTENDED_L2 != 0 {
        return Err(Error::ExtendedL2);
    }
    if incompat & !KNOWN_INCOMPAT != 0 {
        return Err(Error::Malformed);
    }
    if incompat & INCOMPAT_COMPRESSION_TYPE != 0 {
        if header_length < 105 {
            return Err(Error::Malformed);
        }
        let mut comp = [0u8; 1];
        file.read_exact(&mut comp)?;
        if comp[0] != 0 {
            return Err(Error::UnsupportedCompression);
        }
    }
    Ok(())
}

fn validate_l2_tables<R: Read + Seek>(
    file: &mut R,
    header: &HeaderInfo,
    l1: &[u64],
    l1_total_bytes: u64,
    length: u64,
    mut remaining_budget: u64,
) -> Result<(), Error> {
    let cluster_size = header.cluster_size;
    let l2_entries_usize = usize::try_from(cluster_size / 8).map_err(|_| Error::Malformed)?;
    let allowed_std_flags = if header.version == 3 { L2_OFFSET_MASK | OFLAG_COPIED | OFLAG_ZERO } else { L2_OFFSET_MASK | OFLAG_COPIED };
    let mut seen_l2 = HashSet::new();
    for &l1_entry in l1 {
        if (l1_entry & !(L1_OFFSET_MASK | OFLAG_COPIED)) != 0 {
            return Err(Error::Malformed);
        }
        let l2_offset = l1_entry & L1_OFFSET_MASK;
        if l2_offset == 0 {
            continue;
        }
        if l2_offset < cluster_size
            || !l2_offset.is_multiple_of(cluster_size)
            || l2_offset.checked_add(cluster_size).is_none_or(|end| end > length)
            || ranges_overlap(l2_offset, cluster_size, header.l1_table_offset, l1_total_bytes)
        {
            return Err(Error::Malformed);
        }
        if !seen_l2.insert(l2_offset) {
            continue;
        }
        if cluster_size > remaining_budget {
            return Err(Error::BudgetExceeded);
        }
        remaining_budget -= cluster_size;
        let l2 = read_u64_table(file, l2_offset, l2_entries_usize)?;
        for &entry in &l2 {
            if (entry & OFLAG_COMPRESSED) != 0 {
                compressed_span(entry, header.cluster_bits, cluster_size, length)?;
            } else {
                if (entry & !allowed_std_flags) != 0 {
                    return Err(Error::Malformed);
                }
                if header.version == 3 && (entry & OFLAG_ZERO) != 0 {
                    continue;
                }
                let offset = entry & L2_OFFSET_MASK;
                if offset != 0
                    && (offset < cluster_size
                        || !offset.is_multiple_of(cluster_size)
                        || offset.checked_add(cluster_size).is_none_or(|end| end > length))
                {
                    return Err(Error::Malformed);
                }
            }
        }
    }
    Ok(())
}

/// Sequential reader over a standalone QCOW2 v2/v3 disk image.
pub struct Decoder<R: Read + Seek = File> {
    file: R,
    file_length: u64,
    version: u32,
    cluster_bits: u32,
    cluster_size: u64,
    l2_entries: u64,
    virtual_size: u64,
    l1: Vec<u64>,
    pos: u64,
    cached_l2_idx: Option<usize>,
    cached_l2: Vec<u64>,
    cached_cluster: Option<u64>,
    cluster_buf: Vec<u8>,
    compressed_buf: Vec<u8>,
}

impl<R: Read + Seek> Decoder<R> {
    /// Open and validate a standalone QCOW2 v2/v3 image using [`OpenOptions::default`].
    pub fn open(file: R, length: u64) -> Result<Self, Error> {
        Self::open_with_options(file, length, OpenOptions::default())
    }

    /// Open and validate a standalone QCOW2 v2/v3 image with explicit limits.
    pub fn open_with_options(mut file: R, length: u64, options: OpenOptions) -> Result<Self, Error> {
        let header = parse_header(&mut file, length, options)?;
        let l2_entries = header.cluster_size / 8;
        let total_clusters = header.virtual_size.div_ceil(header.cluster_size);
        let needed_l1 = total_clusters.div_ceil(l2_entries);
        if u64::from(header.l1_size) < needed_l1 {
            return Err(Error::Malformed);
        }
        let l1_total_bytes = u64::from(header.l1_size).checked_mul(8).ok_or(Error::Malformed)?;
        if l1_total_bytes > options.metadata_budget {
            return Err(Error::BudgetExceeded);
        }
        if header.l1_table_offset < header.cluster_size
            || !header.l1_table_offset.is_multiple_of(header.cluster_size)
            || header.l1_table_offset.checked_add(l1_total_bytes).is_none_or(|end| end > length)
        {
            return Err(Error::Malformed);
        }
        let needed_l1_usize = usize::try_from(needed_l1).map_err(|_| Error::Malformed)?;
        let l1 = read_u64_table(&mut file, header.l1_table_offset, needed_l1_usize)?;
        let remaining_budget = options.metadata_budget.saturating_sub(l1_total_bytes);
        validate_l2_tables(&mut file, &header, &l1, l1_total_bytes, length, remaining_budget)?;

        let cluster_usize = usize::try_from(header.cluster_size).map_err(|_| Error::Malformed)?;
        Ok(Self {
            file,
            file_length: length,
            version: header.version,
            cluster_bits: header.cluster_bits,
            cluster_size: header.cluster_size,
            l2_entries,
            virtual_size: header.virtual_size,
            l1,
            pos: 0,
            cached_l2_idx: None,
            cached_l2: Vec::new(),
            cached_cluster: None,
            cluster_buf: vec![0u8; cluster_usize],
            compressed_buf: Vec::new(),
        })
    }

    /// Virtual disk capacity in bytes.
    pub fn virtual_size(&self) -> u64 {
        self.virtual_size
    }

    fn l2_entry(&mut self, cluster_idx: u64) -> io::Result<u64> {
        let l1_idx = usize::try_from(cluster_idx / self.l2_entries).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "L1 index overflow"))?;
        let l2_idx = usize::try_from(cluster_idx % self.l2_entries).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "L2 index overflow"))?;
        let l2_offset = self.l1[l1_idx] & L1_OFFSET_MASK;
        if l2_offset == 0 {
            return Ok(0);
        }
        if self.cached_l2_idx != Some(l1_idx) {
            let entries = usize::try_from(self.l2_entries).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "L2 table size overflow"))?;
            self.cached_l2 = read_u64_table(&mut self.file, l2_offset, entries).map_err(|e| match e {
                Error::Io(err) => err,
                other => io::Error::new(io::ErrorKind::InvalidData, other.to_string()),
            })?;
            self.cached_l2_idx = Some(l1_idx);
        }
        Ok(self.cached_l2[l2_idx])
    }

    fn load_cluster(&mut self, cluster_idx: u64, entry: u64) -> io::Result<()> {
        if self.cached_cluster == Some(cluster_idx) {
            return Ok(());
        }
        if (entry & OFLAG_COMPRESSED) != 0 {
            let (host_offset, read_len) = compressed_span(entry, self.cluster_bits, self.cluster_size, self.file_length)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
            self.compressed_buf.resize(read_len, 0);
            self.file.seek(SeekFrom::Start(host_offset))?;
            self.file.read_exact(&mut self.compressed_buf)?;
            craft_gzip::inflate_raw_exact(&self.compressed_buf, &mut self.cluster_buf).map_err(|err| match err {
                InflateError::LimitExceeded { .. } => io::Error::new(io::ErrorKind::InvalidData, "compressed QCOW2 cluster exceeds cluster size"),
                InflateError::Truncated { .. } => io::Error::new(io::ErrorKind::UnexpectedEof, "compressed QCOW2 cluster ended early"),
                InflateError::Io(io_err) => io_err,
                other => io::Error::new(io::ErrorKind::InvalidData, other.to_string()),
            })?;
        } else {
            let offset = entry & L2_OFFSET_MASK;
            self.file.seek(SeekFrom::Start(offset))?;
            self.file.read_exact(&mut self.cluster_buf)?;
        }
        self.cached_cluster = Some(cluster_idx);
        Ok(())
    }
}

impl<R: Read + Seek> Read for Decoder<R> {
    fn read(&mut self, mut out: &mut [u8]) -> io::Result<usize> {
        let mut total = 0usize;
        while self.pos < self.virtual_size && !out.is_empty() {
            let cluster_idx = self.pos / self.cluster_size;
            let in_cluster = (self.pos % self.cluster_size) as usize;
            let avail = ((self.cluster_size - in_cluster as u64).min(self.virtual_size - self.pos)) as usize;
            let take = avail.min(out.len());
            let entry = match self.l2_entry(cluster_idx) {
                Ok(entry) => entry,
                Err(_) if total > 0 => return Ok(total),
                Err(err) => return Err(err),
            };
            let is_zero = (entry & OFLAG_COMPRESSED) == 0 && ((self.version == 3 && (entry & OFLAG_ZERO) != 0) || (entry & L2_OFFSET_MASK) == 0);
            if is_zero {
                out[..take].fill(0);
            } else {
                if let Err(err) = self.load_cluster(cluster_idx, entry) {
                    if total > 0 {
                        return Ok(total);
                    }
                    return Err(err);
                }
                out[..take].copy_from_slice(&self.cluster_buf[in_cluster..in_cluster + take]);
            }
            self.pos += take as u64;
            total += take;
            out = &mut out[take..];
        }
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_MAX_VIRTUAL_SIZE, Decoder, Error, INCOMPAT_COMPRESSION_TYPE, INCOMPAT_CORRUPT, INCOMPAT_DATA_FILE, INCOMPAT_DIRTY,
        INCOMPAT_EXTENDED_L2, MAGIC, MIN_V3_HEADER, OFLAG_COMPRESSED, OFLAG_COPIED, OFLAG_ZERO, be_u64,
    };
    use craft_gzip::Level;
    use std::io::{Cursor, Read};

    #[derive(Clone)]
    enum ClusterKind {
        Unallocated,
        ZeroFlag,
        Raw(Vec<u8>),
        Compressed(Vec<u8>),
    }

    fn build_qcow2(version: u32, cluster_bits: u32, virtual_size: u64, clusters: &[ClusterKind]) -> Vec<u8> {
        let cs = 1usize << cluster_bits;
        let l2_entries = cs / 8;
        let total_clusters = virtual_size.div_ceil(cs as u64) as usize;
        let l1_size = total_clusters.div_ceil(l2_entries);
        let l1_clusters = (l1_size * 8).div_ceil(cs);
        let l1_offset = cs as u64;
        let l2_base_cluster = 1 + l1_clusters;
        let data_base_cluster = l2_base_cluster + l1_size;

        let mut img = vec![0u8; data_base_cluster * cs];
        img[0..4].copy_from_slice(MAGIC);
        img[4..8].copy_from_slice(&version.to_be_bytes());
        img[20..24].copy_from_slice(&cluster_bits.to_be_bytes());
        img[24..32].copy_from_slice(&virtual_size.to_be_bytes());
        img[36..40].copy_from_slice(&(l1_size as u32).to_be_bytes());
        img[40..48].copy_from_slice(&l1_offset.to_be_bytes());
        if version == 3 {
            img[96..100].copy_from_slice(&4u32.to_be_bytes());
            img[100..104].copy_from_slice(&(MIN_V3_HEADER as u32).to_be_bytes());
        }

        for l1_i in 0..l1_size {
            let l2_off = ((l2_base_cluster + l1_i) * cs) as u64;
            let entry = l2_off | OFLAG_COPIED;
            let pos = (l1_offset as usize) + l1_i * 8;
            img[pos..pos + 8].copy_from_slice(&entry.to_be_bytes());
        }

        let x = 62 - (cluster_bits - 8);
        for (idx, kind) in clusters.iter().enumerate() {
            let l1_i = idx / l2_entries;
            let l2_i = idx % l2_entries;
            let l2_pos = (l2_base_cluster + l1_i) * cs + l2_i * 8;
            match kind {
                ClusterKind::Unallocated => {}
                ClusterKind::ZeroFlag => img[l2_pos..l2_pos + 8].copy_from_slice(&OFLAG_ZERO.to_be_bytes()),
                ClusterKind::Raw(data) => {
                    assert_eq!(data.len(), cs);
                    let rem = img.len() % cs;
                    if rem != 0 {
                        img.resize(img.len() + (cs - rem), 0);
                    }
                    let off = img.len() as u64;
                    img.extend_from_slice(data);
                    let entry = off | OFLAG_COPIED;
                    img[l2_pos..l2_pos + 8].copy_from_slice(&entry.to_be_bytes());
                }
                ClusterKind::Compressed(data) => {
                    assert_eq!(data.len(), cs);
                    let deflated = craft_gzip::deflate_raw(data, Level::Default).unwrap();
                    let off = img.len() as u64;
                    img.extend_from_slice(&deflated);
                    let end = off + deflated.len() as u64;
                    let first_sector = off / 512;
                    let last_sector = (end - 1) / 512;
                    let nb_csectors = last_sector - first_sector;
                    let entry = OFLAG_COMPRESSED | (nb_csectors << x) | off;
                    img[l2_pos..l2_pos + 8].copy_from_slice(&entry.to_be_bytes());
                }
            }
        }
        img
    }

    #[test]
    fn decodes_synthetic_v2_and_v3_sparse_zero_raw_and_compressed_clusters() {
        let cs = 4096usize;
        let c0 = vec![0xAA; cs];
        let mut c3 = vec![0u8; cs];
        for (i, b) in c3.iter_mut().enumerate() {
            *b = (i as u8).wrapping_mul(37);
        }
        let virtual_size = (3 * cs + 1536) as u64;
        let v3 = build_qcow2(
            3,
            12,
            virtual_size,
            &[ClusterKind::Raw(c0.clone()), ClusterKind::Unallocated, ClusterKind::ZeroFlag, ClusterKind::Compressed(c3.clone())],
        );
        let mut dec = Decoder::open(Cursor::new(&v3), v3.len() as u64).unwrap();
        assert_eq!(dec.virtual_size(), virtual_size);
        let mut out = Vec::new();
        let mut buf = [0u8; 317];
        loop {
            let n = dec.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
        let mut expected = Vec::new();
        expected.extend_from_slice(&c0);
        expected.extend_from_slice(&vec![0u8; cs]);
        expected.extend_from_slice(&vec![0u8; cs]);
        expected.extend_from_slice(&c3[..1536]);
        assert_eq!(out, expected);

        let v2 = build_qcow2(2, 12, (2 * cs) as u64, &[ClusterKind::Compressed(c3.clone()), ClusterKind::Raw(c0.clone())]);
        let mut dec2 = Decoder::open(Cursor::new(&v2), v2.len() as u64).unwrap();
        let mut out2 = Vec::new();
        dec2.read_to_end(&mut out2).unwrap();
        let mut exp2 = c3;
        exp2.extend_from_slice(&c0);
        assert_eq!(out2, exp2);
    }

    #[test]
    fn rejects_backed_encrypted_snapshot_dirty_corrupt_external_and_malformed_headers() {
        let base = build_qcow2(3, 12, 4096, &[ClusterKind::Unallocated]);
        assert!(Decoder::open(Cursor::new(&base), base.len() as u64).is_ok());

        let check = |mutate: &dyn Fn(&mut Vec<u8>)| {
            let mut bad = base.clone();
            mutate(&mut bad);
            Decoder::open(Cursor::new(&bad), bad.len() as u64).err().unwrap()
        };

        assert!(matches!(check(&|b| b[8..16].copy_from_slice(&104u64.to_be_bytes())), Error::Backed));
        assert!(matches!(check(&|b| b[32..36].copy_from_slice(&2u32.to_be_bytes())), Error::Encrypted));
        assert!(matches!(check(&|b| b[60..64].copy_from_slice(&1u32.to_be_bytes())), Error::InternalSnapshots));
        assert!(matches!(check(&|b| b[72..80].copy_from_slice(&INCOMPAT_DIRTY.to_be_bytes())), Error::Dirty));
        assert!(matches!(check(&|b| b[72..80].copy_from_slice(&INCOMPAT_CORRUPT.to_be_bytes())), Error::Corrupt));
        assert!(matches!(check(&|b| b[72..80].copy_from_slice(&INCOMPAT_DATA_FILE.to_be_bytes())), Error::ExternalDataFile));
        assert!(matches!(check(&|b| b[72..80].copy_from_slice(&INCOMPAT_EXTENDED_L2.to_be_bytes())), Error::ExtendedL2));
        assert!(matches!(check(&|b| b[72..80].copy_from_slice(&(1u64 << 20).to_be_bytes())), Error::Malformed));
        assert!(matches!(
            check(&|b| {
                b[72..80].copy_from_slice(&INCOMPAT_COMPRESSION_TYPE.to_be_bytes());
                b[100..104].copy_from_slice(&105u32.to_be_bytes());
                b[104] = 1;
            }),
            Error::UnsupportedCompression
        ));

        let mut deflate_flag = base.clone();
        deflate_flag[72..80].copy_from_slice(&INCOMPAT_COMPRESSION_TYPE.to_be_bytes());
        deflate_flag[100..104].copy_from_slice(&105u32.to_be_bytes());
        deflate_flag[104] = 0;
        assert!(Decoder::open(Cursor::new(&deflate_flag), deflate_flag.len() as u64).is_ok());
    }

    #[test]
    fn rejects_malformed_qcow2_headers_tables_and_v2_zero_flag() {
        let base = build_qcow2(3, 12, 4096, &[ClusterKind::Unallocated]);
        let check = |mutate: &dyn Fn(&mut Vec<u8>)| {
            let mut bad = base.clone();
            mutate(&mut bad);
            Decoder::open(Cursor::new(&bad), bad.len() as u64).err().unwrap()
        };

        assert!(matches!(check(&|b| b[0] = b'X'), Error::Malformed));
        assert!(matches!(check(&|b| b[4..8].copy_from_slice(&4u32.to_be_bytes())), Error::Malformed));
        assert!(matches!(check(&|b| b[24..32].copy_from_slice(&1000u64.to_be_bytes())), Error::Malformed));
        assert!(matches!(
            check(&|b| {
                let off = 4096;
                let entry = be_u64(b, off) | 2;
                b[off..off + 8].copy_from_slice(&entry.to_be_bytes());
            }),
            Error::Malformed
        ));
        assert!(matches!(
            check(&|b| {
                let l2_off = 2 * 4096;
                let bad_entry = 4096u64 * 100;
                b[l2_off..l2_off + 8].copy_from_slice(&bad_entry.to_be_bytes());
            }),
            Error::Malformed
        ));

        let mut v2_zero = build_qcow2(2, 12, 4096, &[ClusterKind::ZeroFlag]);
        assert!(Decoder::open(Cursor::new(&v2_zero), v2_zero.len() as u64).is_err());
        v2_zero.truncate(32);
        assert!(Decoder::open(Cursor::new(&v2_zero), v2_zero.len() as u64).is_err());
    }

    #[test]
    fn oversized_qcow2_reports_too_large() {
        let mut oversized = build_qcow2(3, 16, 65536, &[]);
        oversized[24..32].copy_from_slice(&(DEFAULT_MAX_VIRTUAL_SIZE + 1024 * 1024 * 1024).to_be_bytes());
        assert!(matches!(Decoder::open(Cursor::new(&oversized), oversized.len() as u64), Err(Error::TooLarge { .. })));
    }

    proptest::proptest! {
        #![proptest_config(craft_testkit::prop::config(64))]

        #[test]
        fn proptest_random_qcow2_cluster_layouts_decode_exactly(
            cluster_bits in 9u32..=12,
            kinds in proptest::collection::vec(0u8..=3, 1..=16),
            seed in proptest::prelude::any::<u8>(),
            use_v3 in proptest::prelude::any::<bool>(),
        ) {
            let cs = 1usize << cluster_bits;
            let version = if use_v3 { 3 } else { 2 };
            let mut expected = Vec::with_capacity(kinds.len() * cs);
            let mut specs = Vec::with_capacity(kinds.len());
            for (idx, k) in kinds.into_iter().enumerate() {
                let effective = if version == 2 && k == 1 { 0 } else { k };
                match effective {
                    0 => {
                        specs.push(ClusterKind::Unallocated);
                        expected.extend(std::iter::repeat_n(0u8, cs));
                    }
                    1 => {
                        specs.push(ClusterKind::ZeroFlag);
                        expected.extend(std::iter::repeat_n(0u8, cs));
                    }
                    2 => {
                        let data: Vec<u8> = (0..cs).map(|i| seed.wrapping_add((idx as u8).wrapping_mul(13)).wrapping_add(i as u8)).collect();
                        expected.extend_from_slice(&data);
                        specs.push(ClusterKind::Raw(data));
                    }
                    _ => {
                        let data: Vec<u8> = (0..cs).map(|i| seed ^ ((i / 16) as u8) ^ (idx as u8)).collect();
                        expected.extend_from_slice(&data);
                        specs.push(ClusterKind::Compressed(data));
                    }
                }
            }
            let img = build_qcow2(version, cluster_bits, expected.len() as u64, &specs);
            let mut dec = Decoder::open(Cursor::new(&img), img.len() as u64).unwrap();
            let mut actual = Vec::new();
            dec.read_to_end(&mut actual).unwrap();
            proptest::prop_assert_eq!(actual, expected);
        }

        #[test]
        fn proptest_arbitrary_bytes_never_panic_qcow2_decoder(
            bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..=4096),
        ) {
            let _ = Decoder::open(Cursor::new(&bytes), bytes.len() as u64);
        }
    }
}
