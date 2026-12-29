//! A bounds-checked reader for the TIFF directory structure: classic TIFF (version 42, 4-byte
//! offsets) and BigTIFF (version 43, 8-byte offsets and the LONG8 / SLONG8 / IFD8 types), in
//! either byte order.
//!
//! Every offset and count comes from the file and is untrusted: reads go through `get` with
//! checked arithmetic, directory tables must lie wholly inside the file, the IFD chain and the
//! SubIFD trees (tag 330) are walked with a seen-set, a depth limit and a cap on the number of
//! directories, and nothing is allocated in proportion to a declared count before the bytes
//! behind it are known to exist.
//!
//! This module lists the pages of a file ([`TiffInfo`]) and reads the metadata of a directory
//! without decoding pixels; `tiff.rs` decodes the pixels of one directory.

use std::collections::HashSet;

use crate::error::CodecError;
use crate::format::Format;

/// At most this many directories are listed (main chain and SubIFDs together).
pub(crate) const MAX_IFDS: usize = 10_000;
/// Entries per directory: the classic format's own limit (a `u16` count), applied to BigTIFF too.
const MAX_ENTRIES: u64 = u16::MAX as u64;
/// SubIFD nesting depth that is followed (real files use one level).
const MAX_SUB_DEPTH: usize = 4;
/// SubIFD offsets followed per directory.
const MAX_SUBIFDS: u64 = 256;

pub(crate) const TAG_NEW_SUBFILE_TYPE: u16 = 254;
pub(crate) const TAG_SUBFILE_TYPE: u16 = 255;
pub(crate) const TAG_WIDTH: u16 = 256;
pub(crate) const TAG_HEIGHT: u16 = 257;
pub(crate) const TAG_BITS: u16 = 258;
pub(crate) const TAG_COMPRESSION: u16 = 259;
pub(crate) const TAG_PHOTOMETRIC: u16 = 262;
pub(crate) const TAG_ORIENTATION: u16 = 274;
pub(crate) const TAG_SAMPLES: u16 = 277;
pub(crate) const TAG_ROWS_PER_STRIP: u16 = 278;
pub(crate) const TAG_PLANAR: u16 = 284;
pub(crate) const TAG_COLOR_MAP: u16 = 320;
pub(crate) const TAG_TILE_WIDTH: u16 = 322;
pub(crate) const TAG_TILE_LENGTH: u16 = 323;
pub(crate) const TAG_TILE_OFFSETS: u16 = 324;
pub(crate) const TAG_SUB_IFDS: u16 = 330;
pub(crate) const TAG_INK_SET: u16 = 332;
pub(crate) const TAG_EXTRA_SAMPLES: u16 = 338;
pub(crate) const TAG_SAMPLE_FORMAT: u16 = 339;

/// Tags the `tiff` crate reads to set up decoding. Their values must lie inside the file, so a
/// hostile count can neither make it allocate nor read past the end.
pub(crate) const STRUCTURAL_TAGS: &[u16] = &[256, 257, 258, 259, 262, 273, 277, 278, 279, 284, 317, 322, 323, 324, 325, 338, 339, 347, 530];

/// Bytes per value of a TIFF field type; `None` for unknown types (whose entries are skipped).
fn type_size(ty: u16) -> Option<u64> {
    Some(match ty {
        1 | 2 | 6 | 7 => 1,              // BYTE, ASCII, SBYTE, UNDEFINED
        3 | 8 => 2,                      // SHORT, SSHORT
        4 | 9 | 11 | 13 => 4,            // LONG, SLONG, FLOAT, IFD
        5 | 10 | 12 | 16 | 17 | 18 => 8, // RATIONAL, SRATIONAL, DOUBLE, LONG8, SLONG8, IFD8
        _ => return None,
    })
}

/// One directory entry, located but not read.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    pub tag: u16,
    pub ty: u16,
    pub count: u64,
    /// Position of the value: inside the entry when it fits, else the stored offset.
    pub value_at: u64,
}

/// One directory: its entries in file order and the next-IFD offset (0 at the end of a chain).
#[derive(Clone, Debug)]
pub(crate) struct Ifd {
    pub at: u64,
    pub entries: Vec<Entry>,
    pub next: u64,
    /// Position of the next-IFD pointer field.
    pub next_at: u64,
}

impl Ifd {
    /// The first entry with this tag.
    pub fn get(&self, tag: u16) -> Option<&Entry> {
        self.entries.iter().find(|e| e.tag == tag)
    }
}

/// A TIFF or BigTIFF file's header and bytes.
#[derive(Clone, Copy)]
pub(crate) struct File<'a> {
    pub b: &'a [u8],
    pub le: bool,
    pub big: bool,
    pub first_ifd: u64,
}

impl<'a> File<'a> {
    /// The header, or `None` when this is not a (Big)TIFF.
    pub fn parse(b: &'a [u8]) -> Option<Self> {
        let le = match b.get(0..2)? {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        let mut f = File { b, le, big: false, first_ifd: 0 };
        match f.u16_at(2)? {
            42 => f.first_ifd = u64::from(f.u32_at(4)?),
            43 => {
                // Bytesize of offsets (always 8) and a reserved zero.
                if f.u16_at(4)? != 8 || f.u16_at(6)? != 0 {
                    return None;
                }
                f.big = true;
                f.first_ifd = f.u64_at(8)?;
            }
            _ => return None,
        }
        Some(f)
    }

    /// [`parse`](Self::parse), also taking a Panasonic RW2 raw, whose classic little-endian TIFF
    /// header has 0x55 (`IIU\0`) in place of 42.
    pub fn parse_raw(b: &'a [u8]) -> Option<Self> {
        if let Some(f) = Self::parse(b) {
            return Some(f);
        }
        let mut f = File { b, le: true, big: false, first_ifd: 0 };
        if b.get(0..2)? != b"II" || f.u16_at(2)? != 0x55 {
            return None;
        }
        f.first_ifd = u64::from(f.u32_at(4)?);
        Some(f)
    }

    /// Length of the header; no directory can start inside it.
    pub fn header_len(&self) -> u64 {
        if self.big { 16 } else { 8 }
    }

    fn slice(&self, at: u64, len: u64) -> Option<&'a [u8]> {
        let at = usize::try_from(at).ok()?;
        let len = usize::try_from(len).ok()?;
        self.b.get(at..at.checked_add(len)?)
    }

    pub fn u16_at(&self, at: u64) -> Option<u16> {
        let s: [u8; 2] = self.slice(at, 2)?.try_into().ok()?;
        Some(if self.le { u16::from_le_bytes(s) } else { u16::from_be_bytes(s) })
    }

    pub fn u32_at(&self, at: u64) -> Option<u32> {
        let s: [u8; 4] = self.slice(at, 4)?.try_into().ok()?;
        Some(if self.le { u32::from_le_bytes(s) } else { u32::from_be_bytes(s) })
    }

    pub fn u64_at(&self, at: u64) -> Option<u64> {
        let s: [u8; 8] = self.slice(at, 8)?.try_into().ok()?;
        Some(if self.le { u64::from_le_bytes(s) } else { u64::from_be_bytes(s) })
    }

    /// The declared entry count of the directory at `at`, before its table is parsed.
    pub fn entry_count(&self, at: u64) -> Option<u64> {
        if at < self.header_len() {
            return None;
        }
        if self.big { self.u64_at(at) } else { self.u16_at(at).map(u64::from) }
    }

    /// The directory at `at`: its whole table, up to and including the next-IFD pointer, must
    /// be inside the file and after the header.
    pub fn ifd(&self, at: u64) -> Option<Ifd> {
        if at < self.header_len() {
            return None;
        }
        let (n, first, entry, inline) =
            if self.big { (self.u64_at(at)?, at.checked_add(8)?, 20u64, 8u64) } else { (u64::from(self.u16_at(at)?), at.checked_add(2)?, 12, 4) };
        if n > MAX_ENTRIES {
            return None;
        }
        let next_at = first.checked_add(n.checked_mul(entry)?)?;
        let next = if self.big { self.u64_at(next_at)? } else { u64::from(self.u32_at(next_at)?) };
        let mut entries = Vec::with_capacity(usize::try_from(n).ok()?);
        for i in 0..n {
            let e = first.checked_add(i.checked_mul(entry)?)?;
            let tag = self.u16_at(e)?;
            let ty = self.u16_at(e.checked_add(2)?)?;
            let count = if self.big { self.u64_at(e.checked_add(4)?)? } else { u64::from(self.u32_at(e.checked_add(4)?)?) };
            let field = e.checked_add(if self.big { 12 } else { 8 })?;
            // Unknown types are skipped, as the specification says.
            let Some(size) = type_size(ty) else {
                // Keep an unreadable child declaration visible to the completeness check.
                if tag == TAG_SUB_IFDS {
                    entries.push(Entry { tag, ty, count, value_at: field });
                }
                continue;
            };
            let fits = count.checked_mul(size).is_some_and(|len| len <= inline);
            let value_at = if fits {
                field
            } else if self.big {
                self.u64_at(field)?
            } else {
                u64::from(self.u32_at(field)?)
            };
            entries.push(Entry { tag, ty, count, value_at });
        }
        Some(Ifd { at, entries, next, next_at })
    }

    /// The value bytes of an entry, when they are all inside the file.
    pub fn data(&self, e: &Entry) -> Option<&'a [u8]> {
        self.slice(e.value_at, e.count.checked_mul(type_size(e.ty)?)?)
    }

    /// Value `i` of an unsigned integer entry (BYTE, SHORT, LONG, LONG8, IFD, IFD8).
    pub fn uint(&self, e: &Entry, i: u64) -> Option<u64> {
        if i >= e.count {
            return None;
        }
        let size = type_size(e.ty)?;
        let at = e.value_at.checked_add(i.checked_mul(size)?)?;
        match e.ty {
            1 => self.slice(at, 1)?.first().map(|&v| u64::from(v)),
            3 => self.u16_at(at).map(u64::from),
            4 | 13 => self.u32_at(at).map(u64::from),
            16 | 18 => self.u64_at(at),
            _ => None,
        }
    }

    /// The first value of an unsigned integer tag.
    pub fn tag_uint(&self, ifd: &Ifd, tag: u16) -> Option<u64> {
        self.uint(ifd.get(tag)?, 0)
    }

    /// Up to `max` values of an unsigned integer tag (`None` if any of them is unreadable).
    pub fn tag_uints(&self, ifd: &Ifd, tag: u16, max: u64) -> Option<Vec<u64>> {
        let e = ifd.get(tag)?;
        (0..e.count.min(max)).map(|i| self.uint(e, i)).collect()
    }

    /// The first value of a numeric tag as a float: RATIONAL, FLOAT, DOUBLE or an integer.
    pub fn tag_f64(&self, ifd: &Ifd, tag: u16) -> Option<f64> {
        self.float(ifd.get(tag)?, 0)
    }

    /// The values of a numeric tag as floats, when it holds exactly `n` (`None` for any other
    /// count or an unreadable value).
    pub fn tag_f64s(&self, ifd: &Ifd, tag: u16, n: u64) -> Option<Vec<f64>> {
        let e = ifd.get(tag)?;
        if e.count != n {
            return None;
        }
        (0..n).map(|i| self.float(e, i)).collect()
    }

    /// Value `i` of a numeric entry as a float: RATIONAL, FLOAT, DOUBLE or an integer.
    fn float(&self, e: &Entry, i: u64) -> Option<f64> {
        if i >= e.count {
            return None;
        }
        let at = e.value_at.checked_add(i.checked_mul(type_size(e.ty)?)?)?;
        match e.ty {
            5 => {
                let (n, d) = (self.u32_at(at)?, self.u32_at(at.checked_add(4)?)?);
                (d != 0).then(|| f64::from(n) / f64::from(d))
            }
            11 => Some(f64::from(f32::from_bits(self.u32_at(at)?))),
            12 => Some(f64::from_bits(self.u64_at(at)?)),
            _ => self.uint(e, i).map(|v| v as f64),
        }
    }

    /// The bytes of a one-byte-per-value tag (BYTE, ASCII, SBYTE or UNDEFINED).
    pub fn tag_bytes(&self, ifd: &Ifd, tag: u16) -> Option<&'a [u8]> {
        let e = ifd.get(tag)?;
        matches!(e.ty, 1 | 2 | 6 | 7).then(|| self.data(e)).flatten()
    }

    /// SubIFD offsets of a directory (tag 330 as LONG, IFD, LONG8 or IFD8).
    fn sub_ifds(&self, ifd: &Ifd) -> (Vec<u64>, bool) {
        let mut entries = ifd.entries.iter().filter(|e| e.tag == TAG_SUB_IFDS);
        let Some(e) = entries.next() else { return (Vec::new(), true) };
        let mut complete = entries.next().is_none() && e.count <= MAX_SUBIFDS;
        if e.count == 0 {
            return (Vec::new(), complete);
        }
        if !matches!(e.ty, 4 | 13 | 16 | 18) {
            return (Vec::new(), false);
        }
        let mut children = Vec::new();
        for i in 0..e.count.min(MAX_SUBIFDS) {
            let Some(at) = self.uint(e, i) else {
                complete = false;
                break;
            };
            if at != 0 {
                children.push(at);
            }
        }
        (children, complete)
    }
}

/// A directory's Orientation (1–8), with the rules of [`crate::exif_orientation`]: the first
/// Orientation entry wins, it must be exactly one SHORT or LONG, and anything else reads as 1.
pub(crate) fn orientation_of(f: &File<'_>, ifd: &Ifd) -> u16 {
    ifd.get(TAG_ORIENTATION)
        .filter(|e| e.count == 1 && matches!(e.ty, 3 | 4))
        .and_then(|e| f.uint(e, 0))
        .and_then(|v| u16::try_from(v).ok())
        .filter(|v| (1..=8).contains(v))
        .unwrap_or(1)
}

/// What a TIFF directory holds, from `NewSubfileType` (254) or the older `SubfileType` (255).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TiffPageKind {
    /// A full-resolution image: a page of the document.
    Page,
    /// A reduced-resolution copy of another image (a thumbnail or a pyramid level).
    ReducedResolution,
    /// A transparency mask for another image.
    Mask,
}

/// One image directory of a TIFF file, described without decoding its pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiffPage {
    /// Byte offset of the directory in the file.
    pub ifd_offset: u64,
    /// For a SubIFD (tag 330): the index (in [`TiffInfo::pages`]) of the directory listing it.
    /// `None` for the directories of the main IFD chain.
    pub parent: Option<usize>,
    pub kind: TiffPageKind,
    /// 0 when the directory has no readable dimensions.
    pub width: u32,
    pub height: u32,
    pub samples_per_pixel: u16,
    pub bits_per_sample: u16,
    /// TIFF `SampleFormat`: 1 unsigned integer, 2 signed integer, 3 IEEE float.
    pub sample_format: u16,
    /// TIFF `PhotometricInterpretation`, when present.
    pub photometric: Option<u16>,
    /// TIFF `Compression` (1 = none).
    pub compression: u16,
    /// Tiles rather than strips.
    pub tiled: bool,
    /// `PlanarConfiguration` 2: each sample in its own plane.
    pub planar: bool,
    /// TIFF `InkSet` (tag 332), when present. Only meaningful for photometric 5 (Separated).
    pub ink_set: Option<InkSet>,
    /// TIFF `ExtraSamples` (tag 338), one per extra sample. Empty when the tag is absent or
    /// unreadable, or when the pages before this one listed as many as the file has room for
    /// ([`TiffInfo::complete`] is then `false`).
    pub extra_samples: Vec<ExtraSampleKind>,
}

/// The TIFF `InkSet` tag (332) of a separated image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InkSet {
    /// 1: the samples are cyan, magenta, yellow and black.
    Cmyk,
    /// 2: the samples are the inks listed in the `InkNames` tag.
    InkNames,
    /// Any other value; TIFF 6.0 defines only 1 and 2.
    Invalid(u16),
}

impl InkSet {
    fn from_tag(value: u16) -> Self {
        match value {
            1 => Self::Cmyk,
            2 => Self::InkNames,
            v => Self::Invalid(v),
        }
    }
}

/// What one extra sample of a TIFF holds, from the `ExtraSamples` tag (338).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtraSampleKind {
    /// 0: unspecified data.
    Unspecified,
    /// 1: associated (premultiplied) alpha.
    AssociatedAlpha,
    /// 2: unassociated (straight) alpha.
    UnassociatedAlpha,
    /// Any other value; TIFF 6.0 defines only 0, 1 and 2.
    Invalid(u16),
}

impl ExtraSampleKind {
    fn from_tag(value: u16) -> Self {
        match value {
            0 => Self::Unspecified,
            1 => Self::AssociatedAlpha,
            2 => Self::UnassociatedAlpha,
            v => Self::Invalid(v),
        }
    }
}

/// The directory structure of a TIFF file: its byte order, BigTIFF or not, and every image
/// directory of the main chain and its SubIFDs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiffInfo {
    pub big_tiff: bool,
    pub little_endian: bool,
    /// Main-chain directories in file order, each followed by its SubIFDs (depth first).
    pub pages: Vec<TiffPage>,
    /// `false` for unreadable directories or child lists, cycles, or directory/depth/count limits,
    /// or when some page's `extra_samples` were left out. The pages listed up to that point are still valid.
    pub complete: bool,
}

impl TiffInfo {
    /// The page opened by default, like Photoshop: the first full-resolution directory of the
    /// main chain (reduced-resolution copies and masks are skipped), else the first directory.
    pub fn default_page(&self) -> Option<usize> {
        self.pages
            .iter()
            .position(|p| p.parent.is_none() && p.kind == TiffPageKind::Page && p.width > 0 && p.height > 0)
            .or_else(|| (!self.pages.is_empty()).then_some(0))
    }

    /// Full-resolution pages in the main chain (what Photoshop calls the pages of the file).
    pub fn page_count(&self) -> usize {
        self.pages.iter().filter(|p| p.parent.is_none() && p.kind == TiffPageKind::Page).count()
    }
}

/// How many extra samples `ifd` lists: those declared, up to the sample count, as a file cannot have
/// more extra samples than samples.
fn extra_sample_count(f: &File<'_>, ifd: &Ifd) -> u64 {
    let samples = f.tag_uint(ifd, TAG_SAMPLES).and_then(|v| u16::try_from(v).ok()).unwrap_or(1);
    ifd.get(TAG_EXTRA_SAMPLES).map_or(0, |e| e.count.min(u64::from(samples)))
}

fn describe(f: &File<'_>, ifd: &Ifd, parent: Option<usize>, extras: u64) -> TiffPage {
    let new_kind = f.tag_uint(ifd, TAG_NEW_SUBFILE_TYPE).unwrap_or(0);
    let old_kind = f.tag_uint(ifd, TAG_SUBFILE_TYPE).unwrap_or(1);
    let kind = if new_kind & 4 != 0 {
        TiffPageKind::Mask
    } else if new_kind & 1 != 0 || old_kind == 2 {
        TiffPageKind::ReducedResolution
    } else {
        TiffPageKind::Page
    };
    let u32_of = |tag| f.tag_uint(ifd, tag).and_then(|v| u32::try_from(v).ok()).unwrap_or(0);
    let u16_of = |tag, default| f.tag_uint(ifd, tag).and_then(|v| u16::try_from(v).ok()).unwrap_or(default);
    TiffPage {
        ifd_offset: ifd.at,
        parent,
        kind,
        width: u32_of(TAG_WIDTH),
        height: u32_of(TAG_HEIGHT),
        samples_per_pixel: u16_of(TAG_SAMPLES, 1),
        bits_per_sample: u16_of(TAG_BITS, 1),
        sample_format: u16_of(TAG_SAMPLE_FORMAT, 1),
        photometric: f.tag_uint(ifd, TAG_PHOTOMETRIC).and_then(|v| u16::try_from(v).ok()),
        compression: u16_of(TAG_COMPRESSION, 1),
        tiled: ifd.get(TAG_TILE_OFFSETS).is_some(),
        planar: f.tag_uint(ifd, TAG_PLANAR) == Some(2),
        ink_set: f.tag_uint(ifd, TAG_INK_SET).map(|v| InkSet::from_tag(u16::try_from(v).unwrap_or(u16::MAX))),
        extra_samples: f
            .tag_uints(ifd, TAG_EXTRA_SAMPLES, extras)
            .unwrap_or_default()
            .into_iter()
            .map(|v| ExtraSampleKind::from_tag(u16::try_from(v).unwrap_or(u16::MAX)))
            .collect(),
    }
}

struct Walk<'a, 'f> {
    f: &'f File<'a>,
    seen: HashSet<u64>,
    pages: Vec<TiffPage>,
    complete: bool,
    /// Directory entries that may still be parsed. Real directory tables are disjoint, so their
    /// total size is bounded by the file; overlapping tables (a hostile file) would otherwise
    /// make every one of thousands of directories cost a full 65,535-entry parse.
    entry_budget: u64,
    /// Extra samples that may still be listed, bounded by the file's size for the same reason: thousands of
    /// directories may point at one array of 65,535 values.
    extra_budget: u64,
    /// Every page's extra samples fitted `extra_budget`.
    extras_listed: bool,
}

impl Walk<'_, '_> {
    /// Follows a chain of directories starting at `at`, listing each with `parent` and then
    /// its SubIFDs.
    fn chain(&mut self, mut at: u64, parent: Option<usize>, depth: usize) {
        while at != 0 {
            if self.pages.len() >= MAX_IFDS || !self.seen.insert(at) {
                self.complete = false;
                return;
            }
            let Some(n) = self.f.entry_count(at) else {
                self.complete = false;
                return;
            };
            if n > self.entry_budget {
                self.complete = false;
                return;
            }
            self.entry_budget -= n;
            let Some(ifd) = self.f.ifd(at) else {
                self.complete = false;
                return;
            };
            let mut extras = extra_sample_count(self.f, &ifd);
            if extras > self.extra_budget {
                self.extras_listed = false;
                extras = 0;
            }
            self.extra_budget -= extras;
            let index = self.pages.len();
            self.pages.push(describe(self.f, &ifd, parent, extras));
            let (children, complete) = self.f.sub_ifds(&ifd);
            self.complete &= complete;
            if depth < MAX_SUB_DEPTH {
                for sub in children {
                    self.chain(sub, Some(index), depth + 1);
                }
            } else if !children.is_empty() {
                self.complete = false;
            }
            at = ifd.next;
        }
    }
}

/// Lists the directories of a (Big)TIFF file. An error only when the bytes are not a TIFF or
/// the first directory cannot be read; a damaged chain after it ends the list early
/// (`complete == false`).
pub fn tiff_info(bytes: &[u8]) -> Result<TiffInfo, CodecError> {
    let f = File::parse(bytes).ok_or_else(|| CodecError::malformed(Format::Tiff, "not a TIFF or BigTIFF header"))?;
    let (mut info, extras_listed) = walk(&f)?;
    info.complete &= extras_listed;
    Ok(info)
}

/// [`tiff_info`] for callers that need every directory but not its `extra_samples`: `complete` says only whether all
/// directories are listed.
pub(crate) fn info_of(f: &File<'_>) -> Result<TiffInfo, CodecError> {
    walk(f).map(|(info, _)| info)
}

/// The directories, with `complete` covering them alone, and whether every page's extra samples are listed.
fn walk(f: &File<'_>) -> Result<(TiffInfo, bool), CodecError> {
    let len = f.b.len() as u64;
    // Room for the most one directory can list, so the first page is always described in full.
    let extra_budget = len + u64::from(u16::MAX);
    let mut w = Walk { f, seen: HashSet::new(), pages: Vec::new(), complete: true, entry_budget: len / 12 + 64, extra_budget, extras_listed: true };
    w.chain(f.first_ifd, None, 0);
    if w.pages.is_empty() {
        return Err(CodecError::malformed(Format::Tiff, "the first image directory is missing or cut off"));
    }
    Ok((TiffInfo { big_tiff: f.big, little_endian: f.le, pages: w.pages, complete: w.complete }, w.extras_listed))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10,000 directories 4 bytes apart, each declaring 65,535 overlapping entries: the walk must
    /// stop after the file-size entry budget instead of parsing ~6.5e8 entries.
    #[test]
    fn overlapping_directory_tables_exhaust_the_entry_budget() {
        let first = 8usize;
        let table = 2 + 65_535 * 12 + 4;
        let mut b = vec![0u8; first + table + 4 * 10_000];
        b[..8].copy_from_slice(&[b'I', b'I', 42, 0, first as u8, 0, 0, 0]);
        for i in 0..10_000usize {
            let at = first + 4 * i;
            b[at..at + 2].copy_from_slice(&u16::MAX.to_le_bytes());
            let next_cell = at + 2 + 65_535 * 12;
            let next = (first + 4 * (i + 1)) as u32;
            if let Some(cell) = b.get_mut(next_cell..next_cell + 4) {
                cell.copy_from_slice(&next.to_le_bytes());
            }
        }
        let info = tiff_info(&b).expect("the first directory is readable");
        assert!(!info.complete);
        assert!(info.pages.len() < 200, "{} directories parsed", info.pages.len());
    }
    /// A classic little-endian TIFF of `pages` chained directories of `samples` samples each, whose ExtraSamples tags all
    /// point at one array of `samples` values.
    fn pages_sharing_extra_samples(pages: u32, samples: u16) -> Vec<u8> {
        const DIRECTORY: u32 = 2 + 2 * 12 + 4;
        let first = 8 + 2 * u32::from(samples);
        let mut b = [b"II\x2a\0".as_slice(), &first.to_le_bytes()].concat();
        b.resize(first as usize, 0);
        for page in 1..=pages {
            b.extend(2u16.to_le_bytes());
            for (tag, count, value) in [(TAG_SAMPLES, 1, u32::from(samples)), (TAG_EXTRA_SAMPLES, u32::from(samples), 8)] {
                b.extend([tag, 3].iter().flat_map(|v| v.to_le_bytes()));
                b.extend([count, value].iter().flat_map(|v| v.to_le_bytes()));
            }
            b.extend(if page < pages { first + page * DIRECTORY } else { 0 }.to_le_bytes());
        }
        b
    }

    #[test]
    fn directories_sharing_one_extra_samples_array_list_no_more_of_it_than_the_file_could_hold() {
        let listed =
            |b: &[u8]| tiff_info(b).map(|i| (i.complete, i.pages.len(), i.pages.iter().map(|p| p.extra_samples.len()).sum::<usize>())).unwrap();
        let hostile = pages_sharing_extra_samples(200, u16::MAX);
        let (complete, pages, extras) = listed(&hostile);
        assert!(!complete);
        assert_eq!(pages, 200, "the directories themselves are all listed");
        assert!(extras <= hostile.len() + usize::from(u16::MAX), "{extras} extra samples from {} bytes", hostile.len());
        // A writer may store one array for all its pages.
        assert_eq!(listed(&pages_sharing_extra_samples(200, 8)), (true, 200, 1600));
    }

    #[test]
    fn a_large_shared_extra_samples_array_does_not_hide_later_images() {
        let bytes = pages_sharing_extra_samples(200, u16::MAX);
        assert!(crate::has_unretained_source_data(&bytes).unwrap());
    }
}
