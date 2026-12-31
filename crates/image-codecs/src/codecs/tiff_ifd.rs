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
use std::ops::ControlFlow;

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
/// ExtraSamples values listed for one file beyond its length in bytes (16 MiB of them), for pages
/// that share one array: 10,000 pages may list about 400 each.
const SHARED_EXTRA_SAMPLES: u64 = 1 << 22;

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
const TAG_X_RESOLUTION: u16 = 282;
const TAG_Y_RESOLUTION: u16 = 283;
pub(crate) const TAG_PLANAR: u16 = 284;
const TAG_RESOLUTION_UNIT: u16 = 296;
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
    /// unreadable, or past the limit [`TiffInfo::complete`] describes.
    pub extra_samples: Vec<ExtraSampleKind>,
}

impl TiffPage {
    /// Whether this is a full-resolution page of the main chain with a size, the first of which
    /// is the default page.
    fn opens_first(&self) -> bool {
        self.parent.is_none() && self.kind == TiffPageKind::Page && self.width > 0 && self.height > 0
    }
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
    /// `false` for unreadable directories or child lists, cycles, or directory/depth/count limits.
    /// The pages listed up to that point are still valid. Also `false` when the pages declare more
    /// extra samples together than are listed for one file (its length in bytes plus 4,194,304):
    /// a page whose extra samples do not fit in what the pages before it left of that limit is
    /// listed with an empty [`TiffPage::extra_samples`].
    pub complete: bool,
}

/// The page of a TIFF file that is opened by default ([`TiffInfo::default_page`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TiffDefaultPage {
    /// Its index in [`TiffInfo::pages`].
    pub index: usize,
    /// Byte offset of its directory in the file ([`TiffPage::ifd_offset`]).
    pub ifd_offset: u64,
}

impl TiffInfo {
    /// The page opened by default, like Photoshop: the first full-resolution directory of the
    /// main chain (reduced-resolution copies and masks are skipped), else the first directory.
    pub fn default_page(&self) -> Option<usize> {
        self.pages.iter().position(TiffPage::opens_first).or_else(|| (!self.pages.is_empty()).then_some(0))
    }

    /// Full-resolution pages in the main chain (what Photoshop calls the pages of the file).
    pub fn page_count(&self) -> usize {
        self.pages.iter().filter(|p| p.parent.is_none() && p.kind == TiffPageKind::Page).count()
    }
}

/// The directory as a page, without its `extra_samples`.
fn describe(f: &File<'_>, ifd: &Ifd, parent: Option<usize>) -> TiffPage {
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
        extra_samples: Vec::new(),
    }
}

/// Where a [`Walk`] ends.
#[derive(Clone, Copy)]
enum Until {
    /// At the end of the file's directories.
    End,
    /// At the first page that [`TiffPage::opens_first`].
    DefaultPage,
    /// At the page with this index.
    Page(usize),
}

struct Walk<'a, 'f> {
    f: &'f File<'a>,
    until: Until,
    seen: HashSet<u64>,
    pages: Vec<TiffPage>,
    complete: bool,
    /// Directory entries that may still be parsed. Real directory tables are disjoint, so their
    /// total size is bounded by the file; overlapping tables (a hostile file) would otherwise
    /// make every one of thousands of directories cost a full 65,535-entry parse.
    entry_budget: u64,
    /// ExtraSamples values that may still be copied; `None` leaves every page's list empty.
    extra_budget: Option<u64>,
}

impl<'a, 'f> Walk<'a, 'f> {
    /// Walks the directories of `f` up to `until`. An error when the first one cannot be read.
    fn run(f: &'f File<'a>, until: Until, extra_budget: Option<u64>) -> Result<Self, CodecError> {
        let entry_budget = (f.b.len() as u64) / 12 + 64;
        let mut w = Walk { f, until, seen: HashSet::new(), pages: Vec::new(), complete: true, entry_budget, extra_budget };
        // Whether the walk ended at `until` or ran out of directories, `pages` tells.
        let _ = w.chain(f.first_ifd, None, 0);
        if w.pages.is_empty() {
            return Err(CodecError::malformed(Format::Tiff, "the first image directory is missing or cut off"));
        }
        Ok(w)
    }

    fn info(self) -> TiffInfo {
        TiffInfo { big_tiff: self.f.big, little_endian: self.f.le, pages: self.pages, complete: self.complete }
    }

    /// Follows a chain of directories starting at `at`, listing each with `parent` and then
    /// its SubIFDs. Breaks once the page `until` names is listed.
    fn chain(&mut self, mut at: u64, parent: Option<usize>, depth: usize) -> ControlFlow<()> {
        while at != 0 {
            if self.pages.len() >= MAX_IFDS || !self.seen.insert(at) {
                self.complete = false;
                return ControlFlow::Continue(());
            }
            let Some(n) = self.f.entry_count(at) else {
                self.complete = false;
                return ControlFlow::Continue(());
            };
            if n > self.entry_budget {
                self.complete = false;
                return ControlFlow::Continue(());
            }
            self.entry_budget -= n;
            let Some(ifd) = self.f.ifd(at) else {
                self.complete = false;
                return ControlFlow::Continue(());
            };
            let index = self.pages.len();
            let mut page = describe(self.f, &ifd, parent);
            page.extra_samples = self.extra_samples(&ifd, page.samples_per_pixel);
            let last = match self.until {
                Until::End => false,
                Until::DefaultPage => page.opens_first(),
                Until::Page(wanted) => index == wanted,
            };
            self.pages.push(page);
            if last {
                return ControlFlow::Break(());
            }
            let (children, complete) = self.f.sub_ifds(&ifd);
            self.complete &= complete;
            if depth < MAX_SUB_DEPTH {
                for sub in children {
                    self.chain(sub, Some(index), depth + 1)?;
                }
            } else if !children.is_empty() {
                self.complete = false;
            }
            at = ifd.next;
        }
        ControlFlow::Continue(())
    }

    /// The directory's ExtraSamples, at most `samples` of them: a file cannot have more extra
    /// samples than samples. Empty, with the walk marked incomplete, when they pass the budget.
    fn extra_samples(&mut self, ifd: &Ifd, samples: u16) -> Vec<ExtraSampleKind> {
        let Some(budget) = self.extra_budget else { return Vec::new() };
        let Some(e) = ifd.get(TAG_EXTRA_SAMPLES) else { return Vec::new() };
        let e = Entry { count: e.count.min(u64::from(samples)), ..*e };
        // Neither read nor counted: values that run past the end of the file, or are not unsigned
        // integers.
        if self.f.data(&e).is_none() || self.f.uint(&e, 0).is_none() {
            return Vec::new();
        }
        let Some(left) = budget.checked_sub(e.count) else {
            self.complete = false;
            return Vec::new();
        };
        self.extra_budget = Some(left);
        (0..e.count)
            .map(|i| self.f.uint(&e, i).map(|v| ExtraSampleKind::from_tag(u16::try_from(v).unwrap_or(u16::MAX))))
            .collect::<Option<_>>()
            .unwrap_or_default()
    }
}

/// Lists the directories of a (Big)TIFF file. An error only when the bytes are not a TIFF or
/// the first directory cannot be read; a damaged chain after it ends the list early
/// (`complete == false`).
pub fn tiff_info(bytes: &[u8]) -> Result<TiffInfo, CodecError> {
    let f = parse(bytes)?;
    // Arrays that do not overlap hold no more values than the file has bytes.
    let extra_budget = (f.b.len() as u64).saturating_add(SHARED_EXTRA_SAMPLES);
    Ok(Walk::run(&f, Until::End, Some(extra_budget))?.info())
}

/// The directories [`tiff_info`] lists, with every `extra_samples` left empty and not counted in
/// `complete`.
pub(crate) fn directories(f: &File<'_>) -> Result<TiffInfo, CodecError> {
    Ok(Walk::run(f, Until::End, None)?.info())
}

/// Page `page` of [`tiff_info`]'s list (`None`: [`TiffInfo::default_page`]) with its index, its
/// `extra_samples` left empty. Reads no directory after that page. An error when the page does not
/// exist or the first directory cannot be read.
pub(crate) fn find_page(f: &File<'_>, page: Option<usize>) -> Result<(usize, TiffPage), CodecError> {
    let info = Walk::run(f, page.map_or(Until::DefaultPage, Until::Page), None)?.info();
    let index = page.or_else(|| info.default_page()).unwrap_or(0);
    let page = info.pages.into_iter().nth(index).ok_or_else(|| CodecError::InvalidImage(format!("TIFF page {index} does not exist")))?;
    Ok((index, page))
}

/// Finds the page a decoder opens by default; see [`crate::tiff_default_page`].
pub(crate) fn default_page(bytes: &[u8]) -> Result<TiffDefaultPage, CodecError> {
    let (index, page) = find_page(&parse(bytes)?, None)?;
    Ok(TiffDefaultPage { index, ifd_offset: page.ifd_offset })
}

/// [`File::parse`] with an error for bytes that are not a (Big)TIFF.
pub(crate) fn parse(bytes: &[u8]) -> Result<File<'_>, CodecError> {
    File::parse(bytes).ok_or_else(|| CodecError::malformed(Format::Tiff, "not a TIFF or BigTIFF header"))
}

/// A directory's resolution in pixels per inch along the stored axes.
/// A missing or unreadable YResolution uses XResolution. A missing or unreadable unit means inches.
/// Both axes must be positive and finite as `f32` values, and the unit must be inches or centimeters.
pub(crate) fn resolution_of(f: &File<'_>, ifd: &Ifd) -> Option<(f64, f64)> {
    let per_inch = match f.tag_uint(ifd, TAG_RESOLUTION_UNIT).unwrap_or(2) {
        2 => 1.0,
        3 => 2.54,
        _ => return None,
    };
    // `Metadata::dpi` holds them as `f32`, which has a smaller range.
    let usable = |v: &f64| *v as f32 > 0.0 && (*v as f32).is_finite();
    let axis = |tag| f.tag_f64(ifd, tag).map(|v| v * per_inch);
    let x = axis(TAG_X_RESOLUTION)?;
    let y = axis(TAG_Y_RESOLUTION).unwrap_or(x);
    (usable(&x) && usable(&y)).then_some((x, y))
}

/// Returns the default page's resolution along the stored axes and its orientation.
pub(crate) fn default_page_resolution(bytes: &[u8]) -> Option<((f64, f64), u16)> {
    let f = File::parse(bytes)?;
    let (_, page) = find_page(&f, None).ok()?;
    let ifd = f.ifd(page.ifd_offset)?;
    Some((resolution_of(&f, &ifd)?, orientation_of(&f, &ifd)))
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

    /// Offset of directory `k` in a [`file`] with `data` bytes before the directories.
    fn directory_at(data: usize, k: usize) -> u32 {
        (8 + data + k * (2 + 4 * 12 + 4)) as u32
    }

    /// A classic little-endian TIFF of `data` followed by directories of four entries, each a tag,
    /// a count and a value or offset. The first `chained` form the main chain.
    fn file(data: &[u8], directories: &[[(u16, u32, u32); 4]], chained: usize) -> Vec<u8> {
        let mut b = [b"II\x2a\0".as_slice(), &directory_at(data.len(), 0).to_le_bytes(), data].concat();
        for (k, entries) in directories.iter().enumerate() {
            b.extend(4u16.to_le_bytes());
            for &(tag, count, value) in entries {
                let ty: u16 = if tag == TAG_EXTRA_SAMPLES { 3 } else { 4 };
                b.extend([tag, ty].iter().flat_map(|v| v.to_le_bytes()));
                b.extend([count, value].iter().flat_map(|v| v.to_le_bytes()));
            }
            let next = if k + 1 < chained { directory_at(data.len(), k + 1) } else { 0 };
            b.extend(next.to_le_bytes());
        }
        b
    }

    /// `pages` pages of `samples` samples whose ExtraSamples values are at `at`, then one page of
    /// eight. An array of `samples` values at offset 8 comes before them.
    fn sharing_extra_samples(pages: usize, samples: u16, at: u32) -> Vec<u8> {
        let page = |n, at| [(TAG_WIDTH, 1, 1), (TAG_HEIGHT, 1, 1), (TAG_SAMPLES, 1, n), (TAG_EXTRA_SAMPLES, n, at)];
        let mut directories = vec![page(u32::from(samples), at); pages];
        directories.push(page(8, 8));
        file(&vec![0; 2 * usize::from(samples)], &directories, pages + 1)
    }

    #[test]
    fn pages_sharing_an_extra_samples_array_copy_a_bounded_number_of_values() {
        let copied = |info: &TiffInfo| info.pages.iter().map(|p| p.extra_samples.len()).sum::<usize>();
        let b = sharing_extra_samples(200, u16::MAX, 8);
        let info = tiff_info(&b).unwrap();
        assert_eq!((info.pages.len(), info.page_count(), info.complete), (201, 201, false));
        assert_eq!(info.pages[0].extra_samples.len(), usize::from(u16::MAX));
        assert!(copied(&info) as u64 <= b.len() as u64 + SHARED_EXTRA_SAMPLES, "{} values from {} bytes", copied(&info), b.len());
        assert_eq!((info.pages[199].extra_samples.len(), info.pages[200].extra_samples.len()), (0, 8), "a page that still fits is listed whole");
        // Decoding copies none of them, so the list of directories stays complete.
        let info = directories(&parse(&b).unwrap()).unwrap();
        assert_eq!((info.pages.len(), copied(&info), info.complete), (201, 0, true));
        if cfg!(feature = "tiff") {
            assert!(crate::has_unretained_source_data(&b).unwrap(), "every page is inspected");
        }
        // A writer may store one array for all its pages.
        let info = tiff_info(&sharing_extra_samples(50, 2000, 8)).unwrap();
        assert_eq!((copied(&info), info.complete), (50 * 2000 + 8, true));
    }

    /// ExtraSamples that cannot be read leave the limit to the pages that have some.
    #[test]
    fn unreadable_extra_samples_do_not_count_toward_the_limit() {
        let data = 2 * usize::from(u16::MAX);
        let mut signed = sharing_extra_samples(200, u16::MAX, 8);
        for k in 0..200 {
            // The type of the fourth entry: SSHORT.
            signed[directory_at(data, k) as usize + 2 + 3 * 12 + 2] = 8;
        }
        // The first values are inside the file and the last ones past its end.
        let cut_off = sharing_extra_samples(200, u16::MAX, directory_at(data, 0));
        for b in [signed, cut_off] {
            let info = tiff_info(&b).unwrap();
            assert_eq!((info.pages.len(), info.complete), (201, true));
            assert!(info.pages[..200].iter().all(|p| p.extra_samples.is_empty()));
            assert_eq!(info.pages[200].extra_samples.len(), 8);
        }
    }

    #[test]
    fn a_page_is_found_without_reading_the_directories_after_it() {
        let page = |kind, sub| [(TAG_NEW_SUBFILE_TYPE, 1, kind), (TAG_WIDTH, 1, 9), (TAG_HEIGHT, 1, 7), (TAG_SUB_IFDS, 1, sub)];
        // A reduced copy with a full-size SubIFD, which is not the default page, and three pages.
        let b = file(&[], &[page(1, directory_at(0, 4)), page(0, 0), page(0, 0), page(0, 0), page(0, 0)], 4);
        let f = parse(&b).unwrap();
        let info = tiff_info(&b).unwrap();
        assert_eq!((info.pages.len(), info.default_page()), (5, Some(2)));
        assert_eq!(default_page(&b).unwrap(), TiffDefaultPage { index: 2, ifd_offset: info.pages[2].ifd_offset });
        assert_eq!(Walk::run(&f, Until::DefaultPage, None).unwrap().pages.len(), 3);
        for (i, listed) in info.pages.iter().enumerate() {
            assert_eq!(find_page(&f, Some(i)).unwrap(), (i, listed.clone()));
            assert_eq!(Walk::run(&f, Until::Page(i), None).unwrap().pages.len(), i + 1);
        }
        assert!(find_page(&f, Some(5)).is_err());
        // Without a full-resolution page the first directory is the default.
        let b = file(&[], &[page(1, 0), page(4, 0)], 2);
        assert_eq!(default_page(&b).unwrap(), TiffDefaultPage { index: 0, ifd_offset: 8 });
        assert!(default_page(&b[..12]).is_err());
    }
}
