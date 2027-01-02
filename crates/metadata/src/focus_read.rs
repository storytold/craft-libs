//! Reading a file's focus point and frame number without reading the file: [`read_header`] asks for
//! the few byte ranges [`crate::focus::read`] and [`crate::sequence::read`] look at (a TIFF raw's IFD0,
//! its Exif IFD, the maker-note IFD and the values of their tags; a JPEG's Exif segment) and decodes
//! them exactly as a whole-file read would. On the α1 and the A7S III all of it sits in the first 16 KB of a 50–120 MB ARW, so a
//! library of them can be backfilled from a slow disk by reading one small block per photo.
//!
//! The ranges are found by walking the structure as the readers do (the IFD tables and the value
//! offsets they hold), round by round: each round asks only for what the bytes loaded so far point
//! at. A TIFF is decoded from a buffer of the file's length in which only the loaded ranges hold the
//! file's bytes (the rest stays zero and its pages are never touched), so every offset and bound the
//! reader checks is the one it checks on the whole file. Rounds, bytes and the buffer are bounded:
//! a file that wants more is reported as having no focus point.
//!
//! A HEIF (a Sony or Canon `.HIF`, an iPhone `.HEIC`) keeps its Exif in an item: the `meta` box
//! says where ([`craft_heif::items::exif_ranges`]). It is read the same way, `meta` and then the
//! item, about 100 KB of an 8 MB a7 V HIF.

use std::io;

use crate::Metadata;
use crate::focus::FocusPoint;
use crate::sequence::{self, CaptureSequence};
use craft_tiff::{ByteOrder, FieldType, Tiff, tags as t};

/// Bytes read first: the α1's and A7S III's focus data ends before 16 KB, so one read covers it.
pub const HEADER_PREFIX: u64 = 32 * 1024;
/// Later reads are widened to this granularity (fewer, larger reads on a spinning disk).
const ALIGN: u64 = 4 * 1024;
/// The most rounds of reads one file gets (a real file needs one; the walk takes at most nine).
const MAX_ROUNDS: usize = 12;
/// The most bytes read from one file: past this the layout is not one the decoder knows.
pub const MAX_HEADER_BYTES: u64 = 2 << 20;
/// The largest TIFF given a buffer of its length (its untouched pages are never written, but the
/// allocation must succeed: the engine's planned preview reads use the same bound). Raws are far below it.
const MAX_SPARSE_FILE: u64 = 1 << 30;
/// JPEG segments walked before giving up.
const MAX_SEGMENTS: usize = 1024;
/// Entries read from one IFD (the TIFF reader's limit).
const MAX_ENTRIES: u64 = 8192;

/// The tags whose values [`crate::focus`], [`crate::sequence`] and [`crate::shutter`] read from a Sony maker note.
const NOTE_TAGS: [u16; 11] = [
    0x201b,
    0x201c,
    0x2021,
    0x2027,
    0x2037,
    0x9402,
    sequence::RELEASE_MODE,
    sequence::SEQUENCE_NUMBER,
    sequence::TAG_9400,
    crate::shutter::FRONT_CURTAIN,
    crate::shutter::TAG_9050,
];

/// The blocks among them that a decoder reads at one length only (the a7 V's), with that length.
const SIZED_BLOCKS: [(u16, u64); 2] =
    [(sequence::TAG_9400, sequence::A7V_9400_LEN as u64), (crate::shutter::TAG_9050, crate::shutter::A7V_9050_LEN as u64)];

/// What [`read_header`] found, and what it cost.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct HeaderRead {
    /// The focus point a whole-file read gives: [`crate::extract`]`(file).focus`, or for a HEIF, which
    /// [`crate::extract`] does not open, [`crate::read_exif`] of the Exif [`craft_heif::items::read`] returns.
    pub focus: Option<FocusPoint>,
    /// The drive mode and frame number that same whole-file read gives (its `capture_sequence`).
    pub sequence: Option<CaptureSequence>,
    /// The shutter that same whole-file read gives (its `shutter`).
    pub shutter: Option<crate::Shutter>,
    /// Bytes read from the file.
    pub bytes_read: u64,
}

/// The focus point and frame number of a file of `len` bytes, reading only what it needs through
/// `read_at(offset, buf)`, which fills `buf` with the file's bytes at `offset` (an error — a file
/// that shrank or went away — is returned). A malformed or unknown file is `Ok` with neither.
pub fn read_header(len: u64, read_at: &mut dyn FnMut(u64, &mut [u8]) -> io::Result<()>) -> io::Result<HeaderRead> {
    let mut reader = Reader { len, read_at, bytes: 0 };
    let head = reader.fetch(0, HEADER_PREFIX.min(len))?;
    let found = if head.starts_with(&[0xff, 0xd8]) {
        jpeg(&mut reader, &head)?
    } else if matches!(Tiff::sniff(&head), Some((_, false))) {
        tiff(&mut reader, head)?
    } else if craft_heif::items::is_heif(&head) {
        heif(&mut reader, head)?
    } else {
        None
    };
    let (focus, sequence, shutter) = found.map(|m| (m.focus, m.capture_sequence, m.shutter)).unwrap_or_default();
    Ok(HeaderRead { focus, sequence, shutter, bytes_read: reader.bytes })
}

struct Reader<'a> {
    len: u64,
    read_at: &'a mut dyn FnMut(u64, &mut [u8]) -> io::Result<()>,
    bytes: u64,
}

impl Reader<'_> {
    /// `[start, end)` of the file (clipped to it), counted against [`MAX_HEADER_BYTES`].
    fn fetch(&mut self, start: u64, end: u64) -> io::Result<Vec<u8>> {
        let end = end.min(self.len);
        let n = end.saturating_sub(start);
        if self.bytes.saturating_add(n) > MAX_HEADER_BYTES {
            return Err(io::Error::other(OverBudget));
        }
        let mut buf = vec![0u8; usize::try_from(n).map_err(|_| io::Error::other("range too large"))?];
        if n > 0 {
            (self.read_at)(start, &mut buf)?;
        }
        self.bytes = self.bytes.saturating_add(n);
        Ok(buf)
    }
}

/// A file whose focus data would take more than [`MAX_HEADER_BYTES`] to read.
#[derive(Debug)]
struct OverBudget;

impl std::fmt::Display for OverBudget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("focus data larger than a header")
    }
}

impl std::error::Error for OverBudget {}

fn over_budget(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|i| i.is::<OverBudget>())
}

/// An over-budget read is "no focus point here", not a failure to report.
fn budget_is_none<T>(r: io::Result<Option<T>>) -> io::Result<Option<T>> {
    match r {
        Err(e) if over_budget(&e) => Ok(None),
        r => r,
    }
}

/// A JPEG's first `Exif` APP1 segment, found as [`crate::jpeg_segments`] finds it.
fn jpeg(r: &mut Reader, head: &[u8]) -> io::Result<Option<Metadata>> {
    budget_is_none(jpeg_inner(r, head))
}

fn jpeg_inner(r: &mut Reader, head: &[u8]) -> io::Result<Option<Metadata>> {
    let len = r.len;
    let at = |r: &mut Reader, start: u64, n: u64| -> io::Result<Vec<u8>> {
        let local = usize::try_from(start).ok().zip(usize::try_from(start.saturating_add(n)).ok()).and_then(|(a, b)| head.get(a..b));
        match local {
            Some(s) => Ok(s.to_vec()),
            None => r.fetch(start, start.saturating_add(n)),
        }
    };
    let mut i = 2u64;
    for _ in 0..MAX_SEGMENTS {
        if i.saturating_add(4) > len {
            break;
        }
        let h = at(r, i, 4)?;
        let (Some(&ff), Some(&marker), Some(&a), Some(&b)) = (h.first(), h.get(1), h.get(2), h.get(3)) else { break };
        if ff != 0xff {
            break;
        }
        if marker == 0xff {
            i += 1;
            continue;
        }
        if marker == 0xd8 || (0xd0..=0xd7).contains(&marker) || marker == 0x01 {
            i += 2;
            continue;
        }
        if marker == 0xd9 || marker == 0xda {
            break;
        }
        let seg = u64::from(u16::from_be_bytes([a, b]));
        if seg < 2 {
            break;
        }
        let end = i.saturating_add(2).saturating_add(seg).min(len);
        if marker == 0xe1 {
            let payload = at(r, i + 4, end.saturating_sub(i + 4))?;
            if payload.starts_with(b"Exif\0") {
                return Ok(Some(crate::read_exif(payload.get(6..).unwrap_or(&[]))));
            }
        }
        i = end;
    }
    Ok(None)
}

/// A HEIF: its `meta` box, then the Exif item it places, decoded from a buffer of the file's length
/// holding only those ranges (as [`tiff`] does), so the item is the one a whole-file read picks.
fn heif(r: &mut Reader, head: Vec<u8>) -> io::Result<Option<Metadata>> {
    budget_is_none(heif_inner(r, head))
}

fn heif_inner(r: &mut Reader, head: Vec<u8>) -> io::Result<Option<Metadata>> {
    if r.len > MAX_SPARSE_FILE {
        return Ok(None);
    }
    let Ok(len) = usize::try_from(r.len) else { return Ok(None) };
    let Some((meta_start, meta_end)) = craft_heif::items::meta_extent(&head) else { return Ok(None) };
    let mut buf = vec![0u8; len];
    let Some(dst) = buf.get_mut(..head.len()) else { return Ok(None) };
    dst.copy_from_slice(&head);
    let mut loaded = Loaded::default();
    loaded.insert(0, head.len() as u64);
    let load = |r: &mut Reader, buf: &mut [u8], loaded: &mut Loaded, a: u64, b: u64| -> io::Result<bool> {
        for (s, e) in loaded.gaps(a, b.min(r.len)) {
            let bytes = r.fetch(s, e)?;
            let (Ok(su), Ok(eu)) = (usize::try_from(s), usize::try_from(e)) else { return Ok(false) };
            let Some(dst) = buf.get_mut(su..eu) else { return Ok(false) };
            dst.copy_from_slice(&bytes);
            loaded.insert(s, e);
        }
        Ok(true)
    };
    // a `meta` of unknown size (to the end of the file) is not one a header read can take
    if meta_end == u64::MAX || !load(r, &mut buf, &mut loaded, meta_start, meta_end)? {
        return Ok(None);
    }
    // No range is not no Exif: an item kept in the `meta` box's own `idat` is in `buf` already.
    // More extents than a header read takes is: the whole-file read is the one to find that item.
    let Some(ranges) = craft_heif::items::exif_ranges(&buf) else { return Ok(None) };
    // (at most `MAX_EXIF_RANGES`, widened to the read granularity as the TIFF walk's are)
    for (a, b) in ranges {
        let (wa, wb) = ((a / ALIGN) * ALIGN, b.div_ceil(ALIGN).saturating_mul(ALIGN));
        if !load(r, &mut buf, &mut loaded, wa, wb)? {
            return Ok(None);
        }
    }
    let exif = craft_heif::items::read(&buf).ok().and_then(|(exif, _)| exif);
    Ok(exif.and_then(|tiff| crate::try_read_exif_with(&tiff, &item_options(&tiff, r.bytes)).ok()))
}

/// The decoder's options for a HEIF's Exif item of which `fetched` bytes of the file were read. An item
/// can be put together from the same bytes of the file many times over, so its length is not what
/// reading it cost: the value budget follows the smaller of the two, in the shape the TIFF reader
/// uses (8 × / + 1 MiB). For an item that uses each of its bytes once that is the item's length, and
/// the budget is the one a whole-file read decodes it with.
fn item_options(item: &[u8], fetched: u64) -> craft_tiff::ParseOptions {
    let data = (crate::strip_exif_header(item).len() as u64).min(fetched);
    craft_tiff::ParseOptions { value_budget: Some(data.saturating_mul(8).saturating_add(1 << 20)), ..Default::default() }
}

/// A TIFF raw, decoded from a buffer of its length holding only the ranges [`plan`] asked for.
fn tiff(r: &mut Reader, head: Vec<u8>) -> io::Result<Option<Metadata>> {
    if r.len > MAX_SPARSE_FILE {
        return Ok(None);
    }
    let Ok(len) = usize::try_from(r.len) else { return Ok(None) };
    let mut buf = vec![0u8; len];
    let Some(dst) = buf.get_mut(..head.len()) else { return Ok(None) };
    dst.copy_from_slice(&head);
    let mut loaded = Loaded::default();
    loaded.insert(0, head.len() as u64);
    for _ in 0..MAX_ROUNDS {
        match plan(&buf, &loaded) {
            Step::Ready => {
                // The decoder's allocation budget follows the bytes actually fetched, not the logical
                // file length: only the loaded ranges are data, and an unrelated entry that claims a
                // huge value must be cut by what leaving it cost, not by what the buffer claims to hold.
                // The same 8 × / + 1 MiB shape the general TIFF reader uses, over `reader.bytes` instead.
                let opts = craft_tiff::ParseOptions { value_budget: Some(r.bytes.saturating_mul(8).saturating_add(1 << 20)), ..Default::default() };
                return Ok(crate::try_read_exif_with(&buf, &opts).ok());
            }
            Step::Nothing => return Ok(None),
            Step::Need(ranges) => {
                for (a, b) in ranges {
                    // widen to the read granularity, but never re-read what is loaded
                    let (wa, wb) = ((a / ALIGN) * ALIGN, b.div_ceil(ALIGN).saturating_mul(ALIGN).min(r.len));
                    for (s, e) in loaded.gaps(wa, wb) {
                        let bytes = match r.fetch(s, e) {
                            Err(e) if over_budget(&e) => return Ok(None),
                            other => other?,
                        };
                        let (Ok(su), Ok(eu)) = (usize::try_from(s), usize::try_from(e)) else { return Ok(None) };
                        let Some(dst) = buf.get_mut(su..eu) else { return Ok(None) };
                        dst.copy_from_slice(&bytes);
                        loaded.insert(s, e);
                    }
                }
            }
        }
    }
    Ok(None)
}

/// Sorted, disjoint, non-touching byte ranges.
#[derive(Default)]
struct Loaded(Vec<(u64, u64)>);

impl Loaded {
    fn insert(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }
        let (mut s, mut e) = (start, end);
        let mut out = Vec::with_capacity(self.0.len() + 1);
        for &(a, b) in &self.0 {
            if b < s || a > e {
                out.push((a, b));
            } else {
                s = s.min(a);
                e = e.max(b);
            }
        }
        out.push((s, e));
        out.sort_unstable();
        self.0 = out;
    }

    fn contains(&self, start: u64, end: u64) -> bool {
        start >= end || self.0.iter().any(|&(a, b)| a <= start && end <= b)
    }

    /// The parts of `[start, end)` not loaded.
    fn gaps(&self, start: u64, end: u64) -> Vec<(u64, u64)> {
        let mut out = Vec::new();
        let mut at = start;
        for &(a, b) in &self.0 {
            if b <= at || a >= end {
                continue;
            }
            if a > at {
                out.push((at, a.min(end)));
            }
            at = at.max(b);
            if at >= end {
                break;
            }
        }
        if at < end {
            out.push((at, end));
        }
        out
    }
}

enum Step {
    /// Load these and ask again.
    Need(Vec<(u64, u64)>),
    /// Everything the decoder reads is loaded.
    Ready,
    /// The file has nothing the decoder could read (no Exif, no maker note, a structure it rejects).
    Nothing,
}

/// One IFD entry as the TIFF reader sees it: where its value is (absolute), if it fits the file.
struct RawEntry {
    tag: u16,
    typ: FieldType,
    start: u64,
    end: u64,
}

impl RawEntry {
    /// Whether a decoder looks at this entry's value. One of [`SIZED_BLOCKS`] is read as bytes, and
    /// only when there are as many as the decoder knows: at another length it is never looked at,
    /// and fetching it could only use up the bytes the other tags need. (Text is kept: what it
    /// decodes to is not as long as the entry says.)
    fn is_read(&self) -> bool {
        let Some(&(_, len)) = SIZED_BLOCKS.iter().find(|&&(tag, _)| tag == self.tag) else { return true };
        match self.typ {
            FieldType::Byte | FieldType::Undefined => self.end.saturating_sub(self.start) == len,
            FieldType::Ascii => true,
            _ => false,
        }
    }
}

struct Want<'a> {
    buf: &'a [u8],
    order: ByteOrder,
    loaded: &'a Loaded,
    need: Vec<(u64, u64)>,
}

impl Want<'_> {
    fn len(&self) -> u64 {
        self.buf.len() as u64
    }

    /// Whether `[start, end)` (clipped to the file) is loaded; asks for it if not.
    fn want(&mut self, start: u64, end: u64) -> bool {
        let end = end.min(self.len());
        if self.loaded.contains(start, end) {
            return true;
        }
        self.need.push((start, end));
        false
    }

    /// The entries of the IFD at `off` (values relative to 0), once its table is loaded; `Some(empty)`
    /// for one the reader would reject.
    fn table(&mut self, off: u64) -> Option<Vec<RawEntry>> {
        let len = self.len();
        if off == 0 || off >= len {
            return Some(Vec::new());
        }
        if !self.want(off, off.saturating_add(2)) {
            return None;
        }
        let pos = usize::try_from(off).ok()?;
        let n = u64::from(self.order.read_u16(self.buf, pos)?);
        let table = off + 2;
        let n_read = n.min(len.saturating_sub(table) / 12).min(MAX_ENTRIES);
        let end = table + n_read * 12 + if n_read == n { 4 } else { 0 };
        if !self.want(off, end) {
            return None;
        }
        let mut out = Vec::new();
        for i in 0..n_read {
            let Ok(p) = usize::try_from(table + i * 12) else { continue };
            let (Some(tag), Some(typ), Some(count)) = (
                self.order.read_u16(self.buf, p),
                self.order.read_u16(self.buf, p + 2).and_then(FieldType::from_u16),
                self.order.read_u32(self.buf, p + 4),
            ) else {
                continue;
            };
            let Some(total) = u64::from(count).checked_mul(typ.size() as u64) else { continue };
            let field = p as u64 + 8;
            let start = if total <= 4 {
                field
            } else {
                match self.order.read_u32(self.buf, p + 8) {
                    Some(v) => u64::from(v),
                    None => continue,
                }
            };
            let Some(end) = start.checked_add(total).filter(|&e| e <= len) else { continue };
            out.push(RawEntry { tag, typ, start, end });
        }
        Some(out)
    }

    /// The first unsigned value of an entry (loaded).
    fn first_value(&self, e: &RawEntry) -> Option<u64> {
        let pos = usize::try_from(e.start).ok()?;
        match e.typ.size() {
            1 => self.buf.get(pos).map(|&b| u64::from(b)),
            2 => self.order.read_u16(self.buf, pos).map(u64::from),
            4 => self.order.read_u32(self.buf, pos).map(u64::from),
            _ => self.order.read_u64(self.buf, pos),
        }
    }

    fn step(self) -> Step {
        if self.need.is_empty() { Step::Ready } else { Step::Need(self.need) }
    }
}

/// What of a classic TIFF the maker-note decoders still need, given what is `loaded`: IFD0 (Make, Model,
/// the Exif pointer), the Exif IFD (the maker-note entry), the maker note's header and IFD as
/// `craft_tiff::makernote` locates it, and the values of the focus and sequence tags.
fn plan(buf: &[u8], loaded: &Loaded) -> Step {
    let Some((order, false)) = Tiff::sniff(buf) else { return Step::Nothing };
    let mut w = Want { buf, order, loaded, need: Vec::new() };
    let Some(ifd0) = order.read_u32(buf, 4).map(u64::from) else { return Step::Nothing };
    let Some(e0) = w.table(ifd0) else { return w.step() };
    let mut exif = None;
    for e in &e0 {
        if matches!(e.tag, t::MAKE | t::MODEL | t::UNIQUE_CAMERA_MODEL | t::ORIENTATION) {
            w.want(e.start, e.end);
        }
        if e.tag == t::EXIF_IFD && exif.is_none() && w.want(e.start, e.end) {
            exif = w.first_value(e);
        }
    }
    if !w.need.is_empty() {
        return w.step();
    }
    let Some(exif) = exif.filter(|&o| o != 0) else { return Step::Nothing };
    let Some(ee) = w.table(exif) else { return w.step() };
    let Some(note) = ee.iter().find(|e| e.tag == t::MAKER_NOTE) else { return Step::Nothing };
    let head_end = note.start.saturating_add(12).min(note.end);
    if !w.want(note.start, head_end) {
        return w.step();
    }
    let head = usize::try_from(note.start).ok().zip(usize::try_from(head_end).ok()).and_then(|(a, b)| buf.get(a..b)).unwrap_or(&[]);
    let sony = head.starts_with(b"SONY") || head.starts_with(b"VHAB     \0");
    // another maker's header: `focus::read` and `sequence::read` only decode Sony and header-less notes
    let foreign: [&[u8]; 13] = [
        b"Nikon\0",
        b"FUJIFILM",
        b"GENERALE",
        b"OLYMPUS\0",
        b"OM SYSTEM\0",
        b"OLYMP\0",
        b"EPSON\0",
        b"MINOL\0",
        b"CAMER\0",
        b"SANYO\0",
        b"Panasonic\0",
        b"AOC\0",
        b"PENTAX \0",
    ];
    if !sony && foreign.iter().any(|p| head.starts_with(p)) {
        return Step::Nothing;
    }
    let mut entries = None;
    if sony {
        match w.table(note.start.saturating_add(12)) {
            None => return w.step(),
            Some(e) if !e.is_empty() => entries = Some(e),
            Some(_) => {}
        }
    }
    let entries = match entries {
        Some(e) => e,
        None => match w.table(note.start) {
            Some(e) => e,
            None => return w.step(),
        },
    };
    for e in entries.iter().filter(|e| NOTE_TAGS.contains(&e.tag) && e.is_read()) {
        w.want(e.start, e.end);
    }
    w.step()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reader over `file` that counts what it is asked for.
    fn read(file: &[u8]) -> (io::Result<HeaderRead>, u64) {
        let mut asked = 0u64;
        let r = read_header(file.len() as u64, &mut |off, buf: &mut [u8]| {
            asked += buf.len() as u64;
            let start = usize::try_from(off).map_err(io::Error::other)?;
            let src = file.get(start..start + buf.len()).ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
            buf.copy_from_slice(src);
            Ok(())
        });
        (r, asked)
    }

    #[test]
    fn loaded_ranges() {
        let mut l = Loaded::default();
        l.insert(10, 20);
        l.insert(30, 40);
        assert_eq!(l.gaps(0, 50), vec![(0, 10), (20, 30), (40, 50)]);
        l.insert(20, 30);
        assert_eq!(l.0, vec![(10, 40)]);
        assert!(l.contains(12, 38) && !l.contains(5, 12));
        assert!(l.gaps(15, 35).is_empty());
    }

    #[test]
    fn garbage_and_empty_files_are_no_point() {
        for file in [vec![], vec![0xff, 0xd8], b"II*\0\x08\0\0\0".to_vec(), b"MM\0*\xff\xff\xff\xff".to_vec(), vec![0x42; 100_000]] {
            let (r, _) = read(&file);
            assert_eq!(r.unwrap().focus, None);
        }
        // a JPEG of nothing but fill bytes and tiny segments stops at its bounds
        let mut j = vec![0xff, 0xd8];
        for _ in 0..5000 {
            j.extend_from_slice(&[0xff, 0xe2, 0, 2]);
        }
        assert_eq!(read(&j).0.unwrap().focus, None);
    }

    /// A HEIF whose Exif item lies past the first read: the header read finds the focus point a
    /// whole-file read finds, from the `meta` box and the item alone, not the picture data.
    #[test]
    fn a_heif_focus_point_is_read_from_its_exif_item_alone() {
        // the synthetic α1 maker note, without sensor data, as the HEIF's Exif
        let exif = crate::focus::synthetic_arw(3, 0);
        // noise, so the coded picture (written before the Exif item) is far larger than one read
        let noise = |x: u32, y: u32| {
            let h = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)).wrapping_mul(2_246_822_519) >> 24;
            [h as u16, (h >> 1) as u16, (h >> 2) as u16]
        };
        let spec = craft_heif::testdata::Spec { exif: Some(exif.clone()), ..craft_heif::testdata::Spec::new(512, 512, &noise) };
        let file = craft_heif::testdata::build(&spec);
        let ranges = craft_heif::items::exif_ranges(&file).unwrap();
        assert!(ranges.iter().all(|&(a, _)| a > HEADER_PREFIX), "the Exif item lies past the first read: {ranges:?}");
        let (r, asked) = read(&file);
        let r = r.unwrap();
        let whole = crate::read_exif(&exif).focus;
        assert!(whole.is_some());
        assert_eq!(r.focus, whole);
        assert!(asked < file.len() as u64 / 2, "read {asked} of {} bytes", file.len());
    }

    /// A HEIF whose Exif item is kept in the `meta` box's own `idat`: no range of the file holds it,
    /// and the header read still finds the focus point a whole-file read finds, from `meta` alone.
    #[test]
    fn a_heif_focus_point_is_read_from_an_exif_item_in_idat() {
        let exif = crate::focus::synthetic_arw(3, 0);
        let bx = |kind: &[u8; 4], payload: &[u8]| [&u32::try_from(payload.len() + 8).unwrap().to_be_bytes()[..], kind, payload].concat();
        let full = |kind: &[u8; 4], version: u8, payload: &[u8]| bx(kind, &[&[version, 0, 0, 0][..], payload].concat());
        // the item: HEIF's 4-byte offset to the TIFF stream (0), then the stream
        let item = [&[0u8; 4][..], &exif].concat();
        let infe = |id: u16, kind: &[u8; 4]| full(b"infe", 2, &[&id.to_be_bytes()[..], &[0, 0], kind, &[0]].concat());
        let iinf = [&2u16.to_be_bytes()[..], &infe(1, b"hvc1"), &infe(2, b"Exif")].concat();
        // item 2 describes item 1, the primary picture
        let iref = bx(b"cdsc", &[2u16.to_be_bytes(), 1u16.to_be_bytes(), 1u16.to_be_bytes()].concat());
        // `iloc` version 1, 4-byte offsets and lengths: item 2, construction method 1 (`idat`), one extent
        let mut iloc = vec![0x44, 0x00, 0, 1];
        iloc.extend_from_slice(&[0, 2, 0, 1, 0, 0, 0, 1]);
        iloc.extend_from_slice(&0u32.to_be_bytes());
        iloc.extend_from_slice(&u32::try_from(item.len()).unwrap().to_be_bytes());
        let boxes = [
            full(b"hdlr", 0, &[&[0u8; 4][..], b"pict", &[0; 13]].concat()),
            full(b"pitm", 0, &1u16.to_be_bytes()),
            full(b"iinf", 0, &iinf),
            full(b"iref", 0, &iref),
            full(b"iloc", 1, &iloc),
            bx(b"idat", &item),
        ];
        // (the picture data after it is far more than the first read)
        let file =
            [bx(b"ftyp", b"heic\0\0\0\0mif1heic"), full(b"meta", 0, &boxes.concat()), bx(b"mdat", &vec![0x5a; 4 * HEADER_PREFIX as usize])].concat();
        assert_eq!(craft_heif::items::exif_ranges(&file), Some(Vec::new()), "no file range holds the item");
        let whole = crate::read_exif(&exif).focus;
        assert!(whole.is_some());
        assert_eq!(craft_heif::items::read(&file).unwrap().0.map(|tiff| crate::read_exif(&tiff).focus), Some(whole.clone()));
        let (r, asked) = read(&file);
        assert_eq!(r.unwrap().focus, whole);
        assert!(asked < file.len() as u64 / 2, "read {asked} of {} bytes", file.len());
    }

    /// A HEIF whose Exif item is put together from the same megabyte of the file sixteen times over: the
    /// item is far larger than what was read, and the decoder's value budget follows what was read, as it
    /// does for a TIFF. Its 12 MB maker note is within a whole-file read's budget and past a header read's.
    #[test]
    fn a_heif_item_larger_than_what_was_read_is_decoded_within_what_was_read() {
        const CHUNK: usize = 1 << 20;
        const EXTENTS: usize = 16;
        let mut exif = crate::focus::synthetic_arw(3, 0);
        // the maker-note entry of the Exif IFD (type 7, 156 bytes): say it runs 12 MB, over the repeats
        let entry = [&t::MAKER_NOTE.to_le_bytes()[..], &7u16.to_le_bytes(), &156u32.to_le_bytes()].concat();
        let at = exif.windows(entry.len()).position(|w| w == entry.as_slice()).unwrap() + 4;
        exif[at..at + 4].copy_from_slice(&(12u32 << 20).to_le_bytes());
        // one extent's bytes: HEIF's 4-byte offset to the TIFF stream (0), the stream, zeros
        let mut chunk = [&[0u8; 4][..], &exif].concat();
        chunk.resize(CHUNK, 0);
        let bx = |kind: &[u8; 4], payload: &[u8]| [&u32::try_from(payload.len() + 8).unwrap().to_be_bytes()[..], kind, payload].concat();
        let full = |kind: &[u8; 4], version: u8, payload: &[u8]| bx(kind, &[&[version, 0, 0, 0][..], payload].concat());
        let infe = |id: u16, kind: &[u8; 4]| full(b"infe", 2, &[&id.to_be_bytes()[..], &[0, 0], kind, &[0]].concat());
        let iinf = [&2u16.to_be_bytes()[..], &infe(1, b"hvc1"), &infe(2, b"Exif")].concat();
        let iref = bx(b"cdsc", &[2u16.to_be_bytes(), 1u16.to_be_bytes(), 1u16.to_be_bytes()].concat());
        // (the file up to the `mdat` payload has one length whatever offset the extents name)
        let head = |chunk_at: u32| {
            // `iloc` version 1, 4-byte offsets and lengths: item 2, in the file, sixteen extents over one range
            let mut iloc = vec![0x44, 0x00, 0, 1, 0, 2, 0, 0, 0, 0, 0, EXTENTS as u8];
            for _ in 0..EXTENTS {
                iloc.extend_from_slice(&chunk_at.to_be_bytes());
                iloc.extend_from_slice(&(CHUNK as u32).to_be_bytes());
            }
            let boxes = [
                full(b"hdlr", 0, &[&[0u8; 4][..], b"pict", &[0; 13]].concat()),
                full(b"pitm", 0, &1u16.to_be_bytes()),
                full(b"iinf", 0, &iinf),
                full(b"iref", 0, &iref),
                full(b"iloc", 1, &iloc),
            ];
            [bx(b"ftyp", b"heic\0\0\0\0mif1heic"), full(b"meta", 0, &boxes.concat()), (CHUNK as u32 + 8).to_be_bytes().to_vec(), b"mdat".to_vec()]
                .concat()
        };
        let file = [head(u32::try_from(head(0).len()).unwrap()), chunk].concat();
        let item = craft_heif::items::read(&file).unwrap().0.unwrap();
        assert!(item.len() > 8 * file.len(), "the item is many times the file");
        assert!(crate::read_exif(&item).focus.is_some(), "a whole-file read has the budget for the maker note");
        let (r, asked) = read(&file);
        assert!(asked <= file.len() as u64);
        assert_eq!(r.unwrap().focus, None, "the header read's budget is what it read");
    }

    #[test]
    fn a_file_that_shrinks_mid_read_is_an_error() {
        // the reader is told the file is longer than it is (replaced between the stat and the read)
        let r = read_header(1 << 20, &mut |_, _| Err(io::Error::from(io::ErrorKind::UnexpectedEof)));
        assert!(r.is_err());
    }
}
