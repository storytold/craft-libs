//! Listing an image's files: through UDF (1.02 to 2.50, with a metadata partition) or through ISO
//! 9660. Images come from anywhere, so every offset, length and count read from one is checked
//! against the image's size before it is used, every directory is read at most once, and
//! [`ReadLimits`] bounds the entries, the nesting and the directory bytes of one listing.

use crate::desc::{crc_itu, tag_checksum};
use crate::{Error, SECTOR_SIZE};
use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};

const SECTOR: u64 = SECTOR_SIZE as u64;
/// Where the anchor volume descriptor pointer is looked for first (ECMA-167 3/8.4.2.1).
const ANCHOR_SECTOR: u64 = 256;
/// The most sectors of a volume descriptor sequence read.
const MAX_VDS_SECTORS: u32 = 256;
/// The most volume descriptors the ISO 9660 reader looks through for the primary one.
const MAX_ISO_DESCRIPTORS: u64 = 64;

/// What one listing may read at most.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadLimits {
    /// The most entries (files and directories) listed.
    pub max_entries: usize,
    /// The deepest directory below the root.
    pub max_depth: usize,
    /// The most bytes, in all, of the directories read (UDF file identifiers, ISO 9660 records), of
    /// the file data embedded in UDF file entries, and of the paths listed. A UDF listing that
    /// starts again from a metadata mirror keeps what the first pass spent.
    pub max_metadata_bytes: u64,
    /// The most extents listed in all.
    pub max_extents: usize,
}

impl Default for ReadLimits {
    /// 1 000 000 entries, 255 levels, 256 MiB of directories, embedded data and paths, 4 000 000
    /// extents.
    fn default() -> Self {
        ReadLimits { max_entries: 1_000_000, max_depth: 255, max_metadata_bytes: 256 << 20, max_extents: 4_000_000 }
    }
}

/// A run of the image's sectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extent {
    /// The first sector, counted from the start of the image.
    pub sector: u64,
    /// The length in bytes. The last sector is used in part when this is not a multiple of
    /// [`SECTOR_SIZE`].
    pub length: u32,
}

/// Where an entry's bytes are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Data {
    /// In these runs of sectors, in order. They may hold more bytes than the entry's size; the
    /// entry's bytes are the first [`Entry::size`] of them.
    Extents(Vec<Extent>),
    /// Inside the entry's UDF file entry (ECMA-167 4/14.6.8: data embedded in the allocation
    /// descriptors' field), these bytes.
    Embedded(Vec<u8>),
}

/// A file or a directory of an image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The names from the root, joined by `/`. In each name `/`, `\` and NUL become `_`, and a name
    /// that is empty, `.` or `..` becomes `_`, so a path never climbs above the root.
    /// The names are the image's and can hold what a system gives a meaning of its own, such as `C:`
    /// on Windows: check them before writing files by them. Two entries can have the same path.
    pub path: String,
    /// Whether it is a directory.
    pub is_dir: bool,
    /// Its size in bytes: a file's length, a directory's identifiers' or records' length.
    pub size: u64,
    /// Where its bytes are.
    pub data: Data,
}

impl Entry {
    /// The sector of its first byte, when its data is in sectors of its own.
    pub fn first_sector(&self) -> Option<u64> {
        match &self.data {
            Data::Extents(extents) => extents.first().map(|extent| extent.sector),
            Data::Embedded(_) => None,
        }
    }
}

/// [`list_udf_with`] with the default [`ReadLimits`].
///
/// # Errors
///
/// As [`list_udf_with`].
pub fn list_udf<R: Read + Seek>(image: &mut R) -> Result<Vec<Entry>, Error> {
    list_udf_with(image, &ReadLimits::default())
}

/// Every file and directory of the UDF file system of `image`, sorted by path.
///
/// Reads UDF 1.02 to 2.50: the anchor at sector 256, the last sector or 256 before it; the main
/// volume descriptor sequence, or the reserve one when the main one is damaged or names a partition
/// it has no descriptor for, taking the prevailing descriptors (the highest sequence number,
/// ECMA-167 3/8.4.3); type 1 and metadata partition maps, through the metadata file or, when that
/// or what it holds is damaged or cannot be read, its mirror; file entries and extended file
/// entries with short, long or embedded allocation descriptors. Every descriptor's tag checksum and
/// CRC are checked, and every extent must lie in the image and cover its entry's size. Only
/// directories and regular files are listed; symbolic links, devices and the like are left out.
///
/// # Errors
///
/// [`Error::Invalid`] for an image with no UDF volume, a damaged descriptor or a reference outside
/// the image or its partition; [`Error::Unsupported`] for a virtual or sparable partition,
/// allocation descriptors continued elsewhere, unrecorded extents or extended allocation
/// descriptors; [`Error::LimitExceeded`] past `limits`; [`Error::Io`] when reading fails. When the
/// reserve sequence or the mirror fails too, the error is its read failure or exceeded limit, and
/// otherwise the main copy's.
pub fn list_udf_with<R: Read + Seek>(image: &mut R, limits: &ReadLimits) -> Result<Vec<Entry>, Error> {
    let mut img = Image::new(image)?;
    let (main, reserve) = find_anchor(&mut img)?;
    let volume = match read_vds(&mut img, main) {
        Ok(volume) => volume,
        Err(main_error) => read_vds(&mut img, reserve).map_err(|reserve_error| second_copy_error(main_error, reserve_error))?,
    };
    let mut udf = Udf { img, maps: Vec::new() };
    udf.maps = resolve_maps(&mut udf, &volume, false)?;
    let mut walk = Walk::new(limits);
    match list_volume(&mut udf, &volume, &mut walk) {
        // The metadata partition is recorded twice (UDF 2.50 2.2.10, 2.2.13): a listing that finds
        // the metadata damaged or unreadable, or holding what this reader does not read (damage can
        // look like that too), starts again from the mirror, unless it already went through it.
        Err(error @ (Error::Invalid(_) | Error::Unsupported(_) | Error::Io { .. }))
            if udf.maps.iter().any(|map| matches!(map, Map::Metadata { from_mirror: false, .. })) =>
        {
            let second = resolve_maps(&mut udf, &volume, true).and_then(|maps| {
                udf.maps = maps;
                walk.restart();
                list_volume(&mut udf, &volume, &mut walk)
            });
            second.map_err(|second_error| second_copy_error(error, second_error))
        }
        result => result,
    }
}

/// The error of a read that failed on the main copy of a structure (the main volume descriptor
/// sequence, the metadata file) and then on its second copy (the reserve sequence, the mirror):
/// the second copy's when it could not be read or ran past the limits, as that is why no copy
/// gave an answer; otherwise the main copy's, the one a volume treats as primary (UDF 2.50 2.2.13).
fn second_copy_error(main: Error, second: Error) -> Error {
    match second {
        Error::Io { .. } | Error::LimitExceeded(_) => second,
        _ => main,
    }
}

/// The listing of the volume through the partition maps resolved in `udf`.
fn list_volume<R: Read + Seek>(udf: &mut Udf<'_, R>, volume: &Volume, walk: &mut Walk) -> Result<Vec<Entry>, Error> {
    let fsd_sector = udf.resolve(volume.fsd.0, volume.fsd.1)?;
    let fsd = udf.img.sector(fsd_sector)?;
    check_tag(&fsd, 0, 256)?;
    let root = (u16_at(&fsd, 408)?, u32_at(&fsd, 404)?);
    walk_udf(udf, root, walk)?;
    let mut entries = std::mem::take(&mut walk.entries);
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(entries)
}

/// [`list_iso9660_with`] with the default [`ReadLimits`].
///
/// # Errors
///
/// As [`list_iso9660_with`].
pub fn list_iso9660<R: Read + Seek>(image: &mut R) -> Result<Vec<Entry>, Error> {
    list_iso9660_with(image, &ReadLimits::default())
}

/// Every file and directory of the ISO 9660 file system of `image` (its primary volume
/// descriptor's hierarchy), sorted by path. File names lose their version (`;1`) and a trailing
/// full stop; a file recorded in several extents (ECMA-119 9.1.6, multi-extent) is one entry; an
/// extent's data starts after its extended attribute record (ECMA-119 6.4.4.1).
///
/// # Errors
///
/// [`Error::Invalid`] for an image with no primary volume descriptor, a record outside the image
/// or a multi-extent file whose next record names another file; [`Error::Unsupported`] for a
/// logical block size other than 2048 bytes, a file recorded in interleaved mode, or an extent on
/// another volume of a volume set; [`Error::LimitExceeded`] past `limits`; [`Error::Io`] when
/// reading fails.
pub fn list_iso9660_with<R: Read + Seek>(image: &mut R, limits: &ReadLimits) -> Result<Vec<Entry>, Error> {
    let mut img = Image::new(image)?;
    let pvd = find_iso_pvd(&mut img)?;
    if u16_at(&pvd, 128)? != SECTOR_SIZE as u16 {
        return Err(unsupported("an ISO 9660 logical block size other than 2048 bytes"));
    }
    let root = (data_start(slice_at(&pvd, 156, 34)?)?, u32_at(&pvd, 166)?);
    // A record naming another volume of a set matters only when the set has more than one.
    let volume = (u16_at(&pvd, 120)? > 1).then_some(u16_at(&pvd, 124)?);
    let mut walk = Walk::new(limits);
    walk_iso(&mut img, root, volume, &mut walk)?;
    walk.entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(walk.entries)
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.to_string())
}

fn unsupported(message: &str) -> Error {
    Error::Unsupported(message.to_string())
}

/// The image, read a sector or a run at a time.
struct Image<'a, R> {
    reader: &'a mut R,
    /// Whole sectors in the image.
    sectors: u64,
}

impl<'a, R: Read + Seek> Image<'a, R> {
    fn new(reader: &'a mut R) -> Result<Self, Error> {
        let len = reader.seek(SeekFrom::End(0)).map_err(|error| Error::io("image", error))?;
        Ok(Image { reader, sectors: len / SECTOR })
    }

    fn sector(&mut self, sector: u64) -> Result<[u8; SECTOR_SIZE], Error> {
        if sector >= self.sectors {
            return Err(invalid("a sector past the end of the image"));
        }
        let mut buf = [0u8; SECTOR_SIZE];
        self.reader.seek(SeekFrom::Start(sector * SECTOR)).map_err(|error| Error::io("image", error))?;
        self.reader.read_exact(&mut buf).map_err(|error| Error::io("image", error))?;
        Ok(buf)
    }

    /// `len` bytes from the start of `sector`, which must lie in the image. The caller bounds `len`.
    fn bytes(&mut self, sector: u64, len: u64, out: &mut Vec<u8>) -> Result<(), Error> {
        let end = sector.checked_mul(SECTOR).and_then(|start| start.checked_add(len)).ok_or_else(|| invalid("a run past the end of the image"))?;
        if end > self.sectors * SECTOR {
            return Err(invalid("a run past the end of the image"));
        }
        let at = out.len();
        out.resize(at + usize::try_from(len).map_err(|_| invalid("a run too large"))?, 0);
        self.reader.seek(SeekFrom::Start(sector * SECTOR)).map_err(|error| Error::io("image", error))?;
        self.reader.read_exact(out.get_mut(at..).unwrap_or_default()).map_err(|error| Error::io("image", error))
    }
}

/// The `N` bytes at `at`.
fn array_at<const N: usize>(buf: &[u8], at: usize) -> Result<[u8; N], Error> {
    at.checked_add(N).and_then(|end| buf.get(at..end)).and_then(|bytes| bytes.try_into().ok()).ok_or_else(|| invalid("a descriptor is cut short"))
}

fn u16_at(buf: &[u8], at: usize) -> Result<u16, Error> {
    array_at(buf, at).map(u16::from_le_bytes)
}

fn u32_at(buf: &[u8], at: usize) -> Result<u32, Error> {
    array_at(buf, at).map(u32::from_le_bytes)
}

fn u64_at(buf: &[u8], at: usize) -> Result<u64, Error> {
    array_at(buf, at).map(u64::from_le_bytes)
}

/// `len` bytes at `at`.
fn slice_at(buf: &[u8], at: usize, len: usize) -> Result<&[u8], Error> {
    at.checked_add(len).and_then(|end| buf.get(at..end)).ok_or_else(|| invalid("a descriptor is cut short"))
}

fn u8_at(buf: &[u8], at: usize) -> Result<u8, Error> {
    buf.get(at).copied().ok_or_else(|| invalid("a descriptor is cut short"))
}

/// The identifier of the descriptor tag at `at`, after checking its checksum and the CRC of the
/// bytes it covers (ECMA-167 3/7.2).
fn tag_at(buf: &[u8], at: usize) -> Result<u16, Error> {
    let tag = slice_at(buf, at, 16)?;
    if tag_checksum(tag) != u8_at(tag, 4)? {
        return Err(invalid("a descriptor tag's checksum is wrong"));
    }
    let crc_len = usize::from(u16_at(tag, 10)?);
    let body = slice_at(buf, at.saturating_add(16), crc_len).map_err(|_| invalid("a descriptor's CRC covers bytes it does not have"))?;
    if crc_itu(body) != u16_at(tag, 8)? {
        return Err(invalid("a descriptor's CRC is wrong"));
    }
    u16_at(tag, 0)
}

/// Checks that the descriptor at `at` is a sound one with identifier `id`.
fn check_tag(buf: &[u8], at: usize, id: u16) -> Result<(), Error> {
    if tag_at(buf, at)? == id { Ok(()) } else { Err(invalid("a descriptor is not the one expected")) }
}

/// A volume descriptor sequence: first sector and number of sectors.
type Sequence = (u64, u32);

/// The main and reserve volume descriptor sequences.
fn find_anchor<R: Read + Seek>(img: &mut Image<'_, R>) -> Result<(Sequence, Sequence), Error> {
    let mut last_error = invalid("no anchor volume descriptor pointer");
    // Sector 256, the last sector N and N - 256 (ECMA-167 3/8.4.2.1).
    let last = img.sectors.saturating_sub(1);
    for sector in [ANCHOR_SECTOR, last, last.saturating_sub(256)] {
        if sector >= img.sectors || sector < ANCHOR_SECTOR {
            continue;
        }
        let buf = img.sector(sector)?;
        match check_tag(&buf, 0, 2) {
            Ok(()) => {
                let extent = |at: usize| -> Result<Sequence, Error> {
                    let len = u32_at(&buf, at)?;
                    Ok((u64::from(u32_at(&buf, at + 4)?), (len / SECTOR_SIZE as u32).min(MAX_VDS_SECTORS)))
                };
                return Ok((extent(16)?, extent(24)?));
            }
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

/// A partition descriptor's partition.
#[derive(Clone, Copy)]
struct Partition {
    number: u16,
    start: u32,
    length: u32,
}

/// A partition map of the logical volume descriptor (ECMA-167 3/10.7, UDF 2.2.10).
#[derive(Clone, Copy)]
enum MapKind {
    /// Type 1: the partition numbered so.
    Physical { number: u16 },
    /// The metadata partition on the partition numbered so, with its metadata file and mirror.
    Metadata { number: u16, file: u32, mirror: u32 },
}

struct Volume {
    partitions: Vec<Partition>,
    maps: Vec<MapKind>,
    /// The file set descriptor: partition reference and block.
    fsd: (u16, u32),
}

/// The volume a descriptor sequence describes, from its prevailing descriptors: of those that
/// describe the same partition, or the logical volume, the one with the highest volume descriptor
/// sequence number (ECMA-167 3/8.4.3). A sequence whose partition maps name a partition it has no
/// descriptor for is refused, so that the reserve sequence is tried.
fn read_vds<R: Read + Seek>(img: &mut Image<'_, R>, (start, count): Sequence) -> Result<Volume, Error> {
    // (volume descriptor sequence number, partition).
    let mut partitions: Vec<(u32, Partition)> = Vec::new();
    let mut lvd: Option<(u32, [u8; SECTOR_SIZE])> = None;
    for offset in 0..u64::from(count) {
        let buf = img.sector(start.checked_add(offset).ok_or_else(|| invalid("a volume descriptor past the end"))?)?;
        if u16_at(&buf, 0)? == 0 {
            continue;
        }
        let sequence_number = u32_at(&buf, 16)?;
        match tag_at(&buf, 0)? {
            5 => {
                let partition = Partition { number: u16_at(&buf, 22)?, start: u32_at(&buf, 188)?, length: u32_at(&buf, 192)? };
                match partitions.iter_mut().find(|(_, p)| p.number == partition.number) {
                    Some(slot) if sequence_number > slot.0 => *slot = (sequence_number, partition),
                    Some(_) => {}
                    None => partitions.push((sequence_number, partition)),
                }
            }
            6 if lvd.as_ref().is_none_or(|(prevailing, _)| sequence_number > *prevailing) => lvd = Some((sequence_number, buf)),
            8 => break,
            _ => {}
        }
    }
    let partitions: Vec<Partition> = partitions.into_iter().map(|(_, p)| p).collect();
    let (_, lvd) = lvd.ok_or_else(|| invalid("no logical volume descriptor"))?;
    if u32_at(&lvd, 212)? != SECTOR_SIZE as u32 {
        return Err(unsupported("a logical block size other than 2048 bytes"));
    }
    let fsd = (u16_at(&lvd, 256)?, u32_at(&lvd, 252)?);
    let table_len = usize::try_from(u32_at(&lvd, 264)?).unwrap_or(usize::MAX);
    let count = u32_at(&lvd, 268)?;
    let table = lvd.get(440..440usize.saturating_add(table_len).min(SECTOR_SIZE)).unwrap_or_default();
    let mut maps = Vec::new();
    let mut at = 0usize;
    for _ in 0..count {
        let kind = u8_at(table, at)?;
        let len = usize::from(u8_at(table, at + 1)?);
        if len == 0 {
            return Err(invalid("a partition map of no length"));
        }
        let map = slice_at(table, at, len).map_err(|_| invalid("a partition map is cut short"))?;
        maps.push(match (kind, len) {
            (1, 6) => MapKind::Physical { number: u16_at(map, 4)? },
            (2, 64) if map.get(5..28).is_some_and(|id| id.starts_with(b"*UDF Metadata Partition")) => {
                MapKind::Metadata { number: u16_at(map, 38)?, file: u32_at(map, 40)?, mirror: u32_at(map, 44)? }
            }
            (2, _) => return Err(unsupported("a virtual or sparable partition")),
            _ => return Err(invalid("a partition map of an unknown type")),
        });
        at += len;
    }
    for map in &maps {
        let (MapKind::Physical { number } | MapKind::Metadata { number, .. }) = *map;
        if !partitions.iter().any(|p| p.number == number) {
            return Err(invalid("a partition map names a partition no descriptor has"));
        }
    }
    Ok(Volume { partitions, maps, fsd })
}

/// A partition map, resolved.
enum Map {
    Physical {
        start: u32,
        length: u32,
    },
    /// Runs of the metadata file, or of its mirror when `from_mirror`: (first metadata block, first
    /// physical block, blocks).
    Metadata {
        start: u32,
        length: u32,
        runs: Vec<(u32, u32, u32)>,
        from_mirror: bool,
    },
}

struct Udf<'a, R> {
    img: Image<'a, R>,
    maps: Vec<Map>,
}

fn partition(volume: &Volume, number: u16) -> Result<Partition, Error> {
    volume.partitions.iter().copied().find(|p| p.number == number).ok_or_else(|| invalid("a partition map names a partition no descriptor has"))
}

/// The partition maps, a metadata partition through its metadata file (or, when its entry is
/// damaged or cannot be read, its mirror), or through its mirror only when `mirror_only` is set.
fn resolve_maps<R: Read + Seek>(udf: &mut Udf<'_, R>, volume: &Volume, mirror_only: bool) -> Result<Vec<Map>, Error> {
    let mut maps = Vec::with_capacity(volume.maps.len());
    for kind in &volume.maps {
        maps.push(match *kind {
            MapKind::Physical { number } => {
                let p = partition(volume, number)?;
                Map::Physical { start: p.start, length: p.length }
            }
            MapKind::Metadata { number, file, mirror } => {
                let p = partition(volume, number)?;
                let (runs, from_mirror) = match metadata_runs(udf, p, if mirror_only { mirror } else { file }) {
                    Ok(runs) => (runs, mirror_only),
                    Err(error) if !mirror_only => (metadata_runs(udf, p, mirror).map_err(|second| second_copy_error(error, second))?, true),
                    Err(error) => return Err(error),
                };
                Map::Metadata { start: p.start, length: p.length, runs, from_mirror }
            }
        });
    }
    Ok(maps)
}

/// The runs of the metadata (or mirror) file whose entry is at block `lbn` of partition `p`.
fn metadata_runs<R: Read + Seek>(udf: &mut Udf<'_, R>, p: Partition, lbn: u32) -> Result<Vec<(u32, u32, u32)>, Error> {
    if lbn >= p.length {
        return Err(invalid("the metadata file is outside its partition"));
    }
    let buf = udf.img.sector(u64::from(p.start) + u64::from(lbn))?;
    let entry = parse_entry(&buf)?;
    let mut runs = Vec::new();
    let mut meta_block = 0u32;
    for ad in entry.ads()? {
        if ad.partition.is_some() {
            return Err(unsupported("a metadata file in another partition"));
        }
        let blocks = ad.length.div_ceil(SECTOR_SIZE as u32);
        // An unrecorded range of the metadata file has no blocks to map: a reference into it finds
        // no run and fails.
        if ad.recorded {
            if u64::from(ad.lbn) + u64::from(blocks) > u64::from(p.length) {
                return Err(invalid("the metadata file is outside its partition"));
            }
            runs.push((meta_block, ad.lbn, blocks));
        }
        meta_block = meta_block.checked_add(blocks).ok_or_else(|| invalid("the metadata file is too large"))?;
    }
    Ok(runs)
}

impl<R: Read + Seek> Udf<'_, R> {
    /// Refuses a run of `blocks` sectors from `sector` that does not end inside the image.
    fn check_in_image(&self, sector: u64, blocks: u64) -> Result<(), Error> {
        if sector.saturating_add(blocks) > self.img.sectors { Err(invalid("an extent past the end of the image")) } else { Ok(()) }
    }

    /// The image sector of block `lbn` of partition reference `part`.
    fn resolve(&self, part: u16, lbn: u32) -> Result<u64, Error> {
        let extents = self.map_range(part, lbn, SECTOR_SIZE as u32)?;
        extents.first().map(|extent| extent.sector).ok_or_else(|| invalid("a block outside its partition"))
    }

    /// The image runs of `length` bytes from block `lbn` of partition reference `part`.
    fn map_range(&self, part: u16, lbn: u32, length: u32) -> Result<Vec<Extent>, Error> {
        let map = self.maps.get(usize::from(part)).ok_or_else(|| invalid("a reference to a partition the volume does not have"))?;
        let blocks = length.div_ceil(SECTOR_SIZE as u32).max(1);
        let end = u64::from(lbn) + u64::from(blocks);
        match map {
            Map::Physical { start, length: part_len } => {
                if end > u64::from(*part_len) {
                    return Err(invalid("an extent outside its partition"));
                }
                let sector = u64::from(*start) + u64::from(lbn);
                self.check_in_image(sector, u64::from(blocks))?;
                Ok(vec![Extent { sector, length }])
            }
            Map::Metadata { start, length: part_len, runs, .. } => {
                let mut out: Vec<Extent> = Vec::new();
                let mut left = u64::from(length);
                let mut block = u64::from(lbn);
                while block < end {
                    // The runs are in metadata block order: the last one starting at or before `block`.
                    let (meta, phys, count) = runs
                        .partition_point(|(meta, _, _)| u64::from(*meta) <= block)
                        .checked_sub(1)
                        .and_then(|at| runs.get(at))
                        .filter(|(meta, _, count)| block < u64::from(*meta) + u64::from(*count))
                        .ok_or_else(|| invalid("a block outside the metadata file"))?;
                    let skip = block - u64::from(*meta);
                    let take = (u64::from(*count) - skip).min(end - block);
                    let phys_block = u64::from(*phys) + skip;
                    if phys_block + take > u64::from(*part_len) {
                        return Err(invalid("the metadata file is outside its partition"));
                    }
                    let bytes = (take * SECTOR).min(left);
                    let sector = u64::from(*start) + phys_block;
                    self.check_in_image(sector, take)?;
                    match out.last_mut() {
                        Some(last) if last.sector + u64::from(last.length) / SECTOR == sector && last.length % SECTOR_SIZE as u32 == 0 => {
                            last.length = last.length.saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX));
                        }
                        _ => out.push(Extent { sector, length: u32::try_from(bytes).unwrap_or(u32::MAX) }),
                    }
                    left -= bytes;
                    block += take;
                }
                Ok(out)
            }
        }
    }
}

/// A file entry or extended file entry (ECMA-167 4/14.9, 4/14.17).
struct FileEntry<'a> {
    file_type: u8,
    /// ICB tag flags bits 0 to 2: the allocation descriptors' type.
    ad_type: u16,
    info_len: u64,
    ads: &'a [u8],
}

fn parse_entry(buf: &[u8; SECTOR_SIZE]) -> Result<FileEntry<'_>, Error> {
    let (l_ea_at, base): (usize, usize) = match tag_at(buf, 0)? {
        261 => (168, 176),
        266 => (208, 216),
        _ => return Err(invalid("a file entry is not one")),
    };
    let l_ea = usize::try_from(u32_at(buf, l_ea_at)?).unwrap_or(usize::MAX);
    let l_ad = usize::try_from(u32_at(buf, l_ea_at + 4)?).unwrap_or(usize::MAX);
    let start = base.checked_add(l_ea).ok_or_else(|| invalid("a file entry's fields overflow"))?;
    let end = start.checked_add(l_ad).ok_or_else(|| invalid("a file entry's fields overflow"))?;
    let ads = buf.get(start..end).ok_or_else(|| invalid("a file entry's descriptors are outside its block"))?;
    Ok(FileEntry { file_type: u8_at(buf, 27)?, ad_type: u16_at(buf, 34)? & 7, info_len: u64_at(buf, 56)?, ads })
}

/// An allocation descriptor: length in bytes, block, the partition reference of a long_ad, and
/// whether its extent is recorded (type 0) or only allocated or not even that (types 1 and 2).
struct Ad {
    length: u32,
    lbn: u32,
    partition: Option<u16>,
    recorded: bool,
}

impl FileEntry<'_> {
    /// The allocation descriptors, up to the first of length 0 (ECMA-167 4/12.1). An entry whose
    /// data is embedded has none; the caller asks [`FileEntry::embedded`] first.
    fn ads(&self) -> Result<Vec<Ad>, Error> {
        let size = match self.ad_type {
            0 => 8,
            1 => 16,
            3 => return Err(unsupported("embedded data where an extent was expected")),
            _ => return Err(unsupported("extended allocation descriptors")),
        };
        let mut out = Vec::new();
        for ad in self.ads.chunks(size) {
            if ad.len() < size {
                return Err(invalid("an allocation descriptor is cut short"));
            }
            let raw = u32_at(ad, 0)?;
            let length = raw & 0x3FFF_FFFF;
            if length == 0 {
                break;
            }
            if raw >> 30 == 3 {
                return Err(unsupported("allocation descriptors continued in another extent"));
            }
            let partition = if size == 16 { Some(u16_at(ad, 8)?) } else { None };
            out.push(Ad { length, lbn: u32_at(ad, 4)?, partition, recorded: raw >> 30 == 0 });
        }
        Ok(out)
    }

    /// The embedded bytes, when the data is embedded.
    fn embedded(&self) -> Option<Vec<u8>> {
        (self.ad_type == 3)
            .then(|| self.ads.get(..usize::try_from(self.info_len).unwrap_or(usize::MAX).min(self.ads.len())).unwrap_or_default().to_vec())
    }
}

/// The state of one listing.
struct Walk {
    limits: ReadLimits,
    entries: Vec<Entry>,
    metadata_bytes: u64,
    extents: usize,
}

impl Walk {
    fn new(limits: &ReadLimits) -> Self {
        Walk { limits: *limits, entries: Vec::new(), metadata_bytes: 0, extents: 0 }
    }

    /// Starts the listing again, from a second copy: what was listed goes, what was spent stays.
    fn restart(&mut self) {
        self.entries.clear();
        self.extents = 0;
    }

    /// Lists `entry`, its path counted with the directories and embedded data.
    fn push(&mut self, entry: Entry) -> Result<(), Error> {
        if self.entries.len() >= self.limits.max_entries {
            return Err(Error::LimitExceeded(format!("more than {} entries", self.limits.max_entries)));
        }
        self.spend(entry.path.len() as u64)?;
        self.entries.push(entry);
        Ok(())
    }

    /// Takes `bytes` from the budget of directories, embedded data and paths.
    fn spend(&mut self, bytes: u64) -> Result<(), Error> {
        self.metadata_bytes = self.metadata_bytes.saturating_add(bytes);
        if self.metadata_bytes > self.limits.max_metadata_bytes {
            return Err(Error::LimitExceeded(format!("more than {} bytes of directories, embedded data and paths", self.limits.max_metadata_bytes)));
        }
        Ok(())
    }

    /// Counts `count` more extents.
    fn count_extents(&mut self, count: usize) -> Result<(), Error> {
        self.extents = self.extents.saturating_add(count);
        if self.extents > self.limits.max_extents {
            return Err(Error::LimitExceeded(format!("more than {} extents", self.limits.max_extents)));
        }
        Ok(())
    }

    fn check_depth(&self, depth: usize) -> Result<(), Error> {
        if depth > self.limits.max_depth {
            return Err(Error::LimitExceeded(format!("directories more than {} deep", self.limits.max_depth)));
        }
        Ok(())
    }
}

/// An entry's data: the image runs of its allocation descriptors, or its embedded bytes, counted
/// against the limits. The data must cover the entry's size; it may hold more.
fn entry_data<R: Read + Seek>(udf: &Udf<'_, R>, entry: &FileEntry<'_>, icb_part: u16, walk: &mut Walk) -> Result<Data, Error> {
    let short = || invalid("an entry's data is shorter than its size");
    if let Some(bytes) = entry.embedded() {
        if (bytes.len() as u64) < entry.info_len {
            return Err(short());
        }
        walk.spend(bytes.len() as u64)?;
        return Ok(Data::Embedded(bytes));
    }
    let mut extents = Vec::new();
    let mut covered = 0u64;
    for ad in entry.ads()? {
        if !ad.recorded {
            return Err(unsupported("unrecorded extents"));
        }
        let runs = udf.map_range(ad.partition.unwrap_or(icb_part), ad.lbn, ad.length)?;
        walk.count_extents(runs.len())?;
        extents.extend(runs);
        covered += u64::from(ad.length);
    }
    if covered < entry.info_len {
        return Err(short());
    }
    Ok(Data::Extents(extents))
}

/// One file identifier descriptor (ECMA-167 4/14.4).
struct FidRecord {
    characteristics: u8,
    name: String,
    icb: (u16, u32),
}

fn parse_fids(bytes: &[u8]) -> Result<Vec<FidRecord>, Error> {
    let mut out = Vec::new();
    let mut off = 0usize;
    while off + 38 <= bytes.len() {
        if u16_at(bytes, off)? == 0 {
            break;
        }
        if tag_at(bytes, off)? != 257 {
            return Err(invalid("a directory holds something other than file identifiers"));
        }
        let l_fi = usize::from(u8_at(bytes, off + 19)?);
        let l_iu = usize::from(u16_at(bytes, off + 36)?);
        let ident_at = off + 38 + l_iu;
        let ident = slice_at(bytes, ident_at, l_fi).map_err(|_| invalid("a file identifier is cut short"))?;
        out.push(FidRecord {
            characteristics: u8_at(bytes, off + 18)?,
            name: decode_cs0(ident),
            icb: (u16_at(bytes, off + 28)?, u32_at(bytes, off + 24)?),
        });
        off = (ident_at + l_fi).next_multiple_of(4);
    }
    Ok(out)
}

/// An OSTA CS0 identifier (UDF 2.1.1): after the compression identifier, one byte a character (8)
/// or two bytes a UTF-16 unit, high byte first (16).
fn decode_cs0(ident: &[u8]) -> String {
    match ident.split_first() {
        Some((16, body)) => String::from_utf16_lossy(&body.as_chunks::<2>().0.iter().map(|pair| u16::from_be_bytes(*pair)).collect::<Vec<_>>()),
        Some((_, body)) => body.iter().map(|byte| char::from(*byte)).collect(),
        None => String::new(),
    }
}

/// `name` made safe as one component of a path.
fn safe_name(name: &str) -> String {
    if name.is_empty() || name == "." || name == ".." {
        return String::from("_");
    }
    name.chars().map(|ch| if matches!(ch, '/' | '\\' | '\0') { '_' } else { ch }).collect()
}

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() { name.to_string() } else { format!("{prefix}/{name}") }
}

fn walk_udf<R: Read + Seek>(udf: &mut Udf<'_, R>, root: (u16, u32), walk: &mut Walk) -> Result<(), Error> {
    let mut visited: HashSet<(u16, u32)> = HashSet::new();
    let mut stack = vec![(String::new(), root, 0usize)];
    visited.insert(root);
    while let Some((prefix, icb, depth)) = stack.pop() {
        let buf = udf.img.sector(udf.resolve(icb.0, icb.1)?)?;
        let entry = parse_entry(&buf)?;
        if entry.file_type != 4 {
            return Err(invalid("a directory's file entry is not a directory's"));
        }
        let bytes = match entry_data(udf, &entry, icb.0, walk)? {
            Data::Embedded(bytes) => bytes,
            Data::Extents(extents) => {
                let total = extents.iter().map(|e| u64::from(e.length)).sum::<u64>().min(entry.info_len);
                walk.spend(total)?;
                let mut bytes = Vec::new();
                let mut left = total;
                for extent in extents {
                    let take = left.min(u64::from(extent.length));
                    udf.img.bytes(extent.sector, take, &mut bytes)?;
                    left -= take;
                }
                bytes
            }
        };
        for fid in parse_fids(&bytes)? {
            // Deleted (bit 2) and parent (bit 3) identifiers name nothing new (ECMA-167 4/14.4.3).
            if fid.characteristics & 0x0C != 0 {
                continue;
            }
            let path = join(&prefix, &safe_name(&fid.name));
            let child_buf = udf.img.sector(udf.resolve(fid.icb.0, fid.icb.1)?)?;
            let child = parse_entry(&child_buf)?;
            match child.file_type {
                4 => {
                    walk.check_depth(depth + 1)?;
                    let data = entry_data(udf, &child, fid.icb.0, walk)?;
                    walk.push(Entry { path: path.clone(), is_dir: true, size: child.info_len, data })?;
                    if visited.insert(fid.icb) {
                        stack.push((path, fid.icb, depth + 1));
                    }
                }
                0 | 5 => {
                    let data = entry_data(udf, &child, fid.icb.0, walk)?;
                    walk.push(Entry { path, is_dir: false, size: child.info_len, data })?;
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// The primary volume descriptor (ECMA-119 8.4): the first of type 1 from sector 16, before the set
/// terminator.
fn find_iso_pvd<R: Read + Seek>(img: &mut Image<'_, R>) -> Result<[u8; SECTOR_SIZE], Error> {
    for sector in 16..16 + MAX_ISO_DESCRIPTORS {
        if sector >= img.sectors {
            break;
        }
        let buf = img.sector(sector)?;
        if buf.get(1..6) != Some(b"CD001".as_slice()) {
            break;
        }
        match u8_at(&buf, 0)? {
            1 => return Ok(buf),
            255 => break,
            _ => {}
        }
    }
    Err(invalid("no ISO 9660 primary volume descriptor"))
}

/// The name of a directory record: without its version, and for a file without a trailing full
/// stop (ECMA-119 7.5.1).
fn iso_name(raw: &[u8], is_dir: bool) -> String {
    let mut name = String::from_utf8_lossy(raw).into_owned();
    if !is_dir {
        if let Some(at) = name.find(';') {
            name.truncate(at);
        }
        if name.ends_with('.') {
            name.pop();
        }
    }
    name
}

/// Where a directory record's data starts: its extent's first block, after the extended attribute
/// record's blocks (ECMA-119 6.4.4.1, 9.1.2).
fn data_start(record: &[u8]) -> Result<u32, Error> {
    u32_at(record, 2)?.checked_add(u32::from(u8_at(record, 1)?)).ok_or_else(|| invalid("an extent past the end of the image"))
}

/// Refuses a record whose data this reader would place wrongly: recorded in interleaved mode
/// (ECMA-119 9.1.7, 9.1.8), or on another volume of the set `volume` belongs to (9.1.9).
fn check_iso_record(record: &[u8], volume: Option<u16>) -> Result<(), Error> {
    if u8_at(record, 26)? != 0 || u8_at(record, 27)? != 0 {
        return Err(unsupported("a file recorded in interleaved mode"));
    }
    if volume.is_some_and(|volume| u16_at(record, 28).is_ok_and(|on| on != volume)) {
        return Err(unsupported("an extent on another volume of the volume set"));
    }
    Ok(())
}

/// The ISO 9660 hierarchy from the root directory (data start, length). `volume` is the volume's
/// sequence number when it belongs to a set of more than one.
fn walk_iso<R: Read + Seek>(img: &mut Image<'_, R>, root: (u32, u32), volume: Option<u16>, walk: &mut Walk) -> Result<(), Error> {
    let mut visited: HashSet<u32> = HashSet::new();
    let mut stack = vec![(String::new(), root, 0usize)];
    visited.insert(root.0);
    while let Some((prefix, (extent, size), depth)) = stack.pop() {
        walk.spend(u64::from(size))?;
        let mut data = Vec::new();
        img.bytes(u64::from(extent), u64::from(size), &mut data)?;
        let mut off = 0usize;
        // A file recorded in several extents: its entry and its recorded identifier, kept open while
        // its records say more follow. The next record must name the same file (ECMA-119 9.1.6).
        let mut open_multi: Option<(usize, &[u8])> = None;
        while off < data.len() {
            let len = usize::from(u8_at(&data, off)?);
            if len == 0 {
                // No record crosses a sector: the rest of this one is padding.
                off = (off / SECTOR_SIZE + 1) * SECTOR_SIZE;
                continue;
            }
            let record = slice_at(&data, off, len).map_err(|_| invalid("a directory record is cut short"))?;
            off += len;
            let name_len = usize::from(u8_at(record, 32)?);
            let raw = slice_at(record, 33, name_len).map_err(|_| invalid("a directory record's name is cut short"))?;
            if raw == [0] || raw == [1] {
                continue;
            }
            check_iso_record(record, volume)?;
            let flags = u8_at(record, 25)?;
            let is_dir = flags & 0x02 != 0;
            let (child_extent, child_size) = (data_start(record)?, u32_at(record, 10)?);
            let open = open_multi.take();
            if open.is_some_and(|(_, open_raw)| open_raw != raw || is_dir) {
                return Err(invalid("a multi-extent file's next record names another file"));
            }
            let path = join(&prefix, &safe_name(&iso_name(raw, is_dir)));
            // Before a directory is listed or passed over as one already walked. An empty file lists no
            // extent, but an empty continuation does.
            if is_dir || child_size > 0 || open.is_some() {
                if u64::from(child_extent) + u64::from(child_size).div_ceil(SECTOR) > img.sectors {
                    return Err(invalid("a record's extent is outside the image"));
                }
                walk.count_extents(1)?;
            }
            if is_dir {
                walk.check_depth(depth + 1)?;
                let data = Data::Extents(vec![Extent { sector: u64::from(child_extent), length: child_size }]);
                walk.push(Entry { path: path.clone(), is_dir: true, size: u64::from(child_size), data })?;
                if visited.insert(child_extent) {
                    stack.push((path, (child_extent, child_size), depth + 1));
                }
                continue;
            }
            let extent = Extent { sector: u64::from(child_extent), length: child_size };
            match open.and_then(|(index, _)| walk.entries.get_mut(index)) {
                Some(entry) => {
                    entry.size = entry.size.saturating_add(u64::from(child_size));
                    if let Data::Extents(extents) = &mut entry.data {
                        extents.push(extent);
                    }
                }
                None => {
                    let extents = if child_size > 0 { vec![extent] } else { Vec::new() };
                    walk.push(Entry { path, is_dir: false, size: u64::from(child_size), data: Data::Extents(extents) })?;
                }
            }
            open_multi = (flags & 0x80 != 0).then(|| (walk.entries.len().saturating_sub(1), raw));
        }
        if open_multi.is_some() {
            return Err(invalid("a multi-extent file's last record is missing"));
        }
    }
    Ok(())
}
