//! Decoding a HEIF's thumbnail without reading the file: [`read_thumbnail`] asks for the byte
//! ranges [`crate::probe`] and [`crate::decode_thumbnail`] look at and runs both on a buffer of the
//! file's length in which only those ranges hold the file's bytes (the rest stays zero and its
//! pages are never touched). Every offset and bound the decoder checks is then the one it checks
//! on the whole file, so the result is the whole file's.
//!
//! The ranges come from the container (ISO/IEC 23008-12 on ISO/IEC 14496-12), in a fixed number
//! of rounds:
//!
//! 1. the file's first [`HEAD`] bytes, which hold the box headers up to `meta`
//!    ([`crate::items::meta_extent`]);
//! 2. the `meta` box, if it runs past them;
//! 3. the descriptors of the derived images the selection reads: the primary image's grid, its
//!    alpha image's grid, and every `thmb` candidate that is a grid;
//! 4. the chosen thumbnail's coded data (its tiles, for a grid) and the primary image's EXIF and
//!    XMP items, which the decoded thumbnail carries.
//!
//! Item extents are read from the `iloc` table heic-rs parsed, the table the decoder reads the
//! items with, so a plan can't disagree with the reads it plans: construction method 0 is a range
//! of the file, method 1 lies in `idat` (inside `meta`, already read), method 2 adds the ranges of
//! the items it is built from. The primary image's coded pictures are never read.
//!
//! Bytes, reads and the buffer are bounded ([`MAX_READ_BYTES`], [`MAX_READS`],
//! [`MAX_SPARSE_FILE`], [`MAX_META_BYTES`]); `meta` passes the census caps the whole-file paths apply
//! before heic-rs parses it, and every item walk is held to the decoder's own visit and depth limits.
//! A file that needs more is reported as [`Ranged::WholeFile`]: read it whole and call
//! [`crate::decode_thumbnail`].

use std::io;

use heic_rs::context::Context;
use heic_rs::meta::iloc::Construction;

use crate::{Decoded, Error, Info, MAX_ITEM_CHAIN, MAX_ITEM_VISITS, Options, choose_thumbnail, guarded};

/// Bytes read first. A camera or phone HEIF keeps `ftyp` and `meta` within a few kilobytes.
pub const HEAD: u64 = 32 * 1024;
/// Later reads are widened to this granularity (fewer, larger reads on a spinning disk).
const ALIGN: u64 = 4 * 1024;
/// The most bytes read from one file. A thumbnail item is tens to hundreds of kilobytes.
pub const MAX_READ_BYTES: u64 = 16 << 20;
/// The most reads (calls of the reader) one file gets. A real file needs three or four; a
/// thumbnail scattered over thousands of small extents is read whole instead.
pub const MAX_READS: u32 = 64;
/// The most item extents one plan names (the decoder's own per-item visit limit): past it the file
/// is read whole, so a hostile `iloc` costs a bounded walk.
const MAX_PLANNED: usize = MAX_ITEM_VISITS;
/// The largest `meta` box read. A real one is a few kilobytes (its `iloc` and `ipma` are capped at
/// 64 KiB each by the census); this is a sixteenth of [`MAX_READ_BYTES`].
pub const MAX_META_BYTES: u64 = MAX_READ_BYTES / 16;
/// The largest file given a buffer of its length (its untouched pages are never written, but the
/// allocation must succeed).
pub const MAX_SPARSE_FILE: u64 = 1 << 30;

/// What [`read_thumbnail`] found, and what it cost.
#[derive(Debug)]
pub struct ThumbnailRead {
    pub thumbnail: Ranged,
    /// Bytes read from the file.
    pub bytes_read: u64,
    /// Calls of the reader.
    pub reads: u32,
}

/// The outcome of a ranged thumbnail read.
#[derive(Debug)]
pub enum Ranged {
    /// What [`crate::probe`] and [`crate::decode_thumbnail`] return on the whole file.
    Read {
        /// The primary image, as [`crate::probe`] reports it.
        info: Result<Info, Error>,
        thumbnail: Result<Option<Decoded>, Error>,
    },
    /// The file can't be read in ranges within the budgets (it is not HEIF, its `meta` box is not
    /// near its start, or its thumbnail needs too many bytes or reads): read it whole instead.
    WholeFile(&'static str),
}

/// The primary image's [`Info`] and the thumbnail [`crate::decode_thumbnail`] gives for
/// `min_edge` and `options`, for a file of `len` bytes, reading only what they need through
/// `read_at(offset, buf)`, which fills `buf` with the file's bytes at `offset`. A reader error (a
/// file that shrank or went away) is returned as is.
pub fn read_thumbnail(
    len: u64,
    min_edge: u32,
    options: &Options,
    read_at: &mut dyn FnMut(u64, &mut [u8]) -> io::Result<()>,
) -> io::Result<ThumbnailRead> {
    let mut r = Reader { len, read_at, bytes: 0, reads: 0 };
    let thumbnail = read(&mut r, min_edge, options)?;
    Ok(ThumbnailRead { thumbnail, bytes_read: r.bytes, reads: r.reads })
}

fn read(r: &mut Reader<'_>, min_edge: u32, options: &Options) -> io::Result<Ranged> {
    if r.len > MAX_SPARSE_FILE {
        return Ok(Ranged::WholeFile("the file is too large for a sparse buffer"));
    }
    let Ok(len) = usize::try_from(r.len) else { return Ok(Ranged::WholeFile("the file is too large for a sparse buffer")) };
    let Some(head) = r.fetch(0, HEAD.min(r.len))? else { return Ok(over_budget()) };
    let Some((meta_start, meta_end)) = crate::items::meta_extent(&head) else {
        return Ok(Ranged::WholeFile("no HEIF `meta` box among the file's first boxes"));
    };
    // a `meta` box of unknown size runs to the end of the file
    if meta_end == u64::MAX {
        return Ok(Ranged::WholeFile("the `meta` box runs to the end of the file"));
    }
    if meta_end.saturating_sub(meta_start) > MAX_META_BYTES {
        return Ok(Ranged::WholeFile("the `meta` box is larger than a ranged read takes"));
    }
    let mut s = Sparse { buf: vec![0u8; len], loaded: Loaded::default() };
    s.put(0, &head);
    if !s.load(r, &[(meta_start, meta_end)])? {
        return Ok(over_budget());
    }
    // Round 3: the descriptors the selection and `probe` read. A container the census caps or
    // heic-rs refuse plans nothing more: the decoder reports on it what it reports on the whole
    // file, from `meta` alone.
    let descriptors = match guarded(|| open(&s.buf).map(|ctx| descriptors(&ctx))) {
        Ok(Some(d)) => d,
        Ok(None) => return Ok(over_budget()),
        Err(_) => return Ok(decided(&s.buf, min_edge, options)),
    };
    if !s.load(r, &descriptors)? {
        return Ok(over_budget());
    }
    // Round 4: the chosen thumbnail and the metadata it carries.
    let data = match guarded(|| open(&s.buf).map(|ctx| thumbnail_data(&ctx, min_edge))) {
        Ok(Some(d)) => d,
        Ok(None) => return Ok(over_budget()),
        Err(_) => return Ok(decided(&s.buf, min_edge, options)),
    };
    if !s.load(r, &data)? {
        return Ok(over_budget());
    }
    Ok(decided(&s.buf, min_edge, options))
}

/// What [`crate::probe`] and [`crate::decode_thumbnail`] give on `buf`. Both apply the census caps
/// before heic-rs parses anything.
fn decided(buf: &[u8], min_edge: u32, options: &Options) -> Ranged {
    Ranged::Read { info: crate::probe(buf), thumbnail: crate::decode_thumbnail(buf, min_edge, options) }
}

/// The container of `buf`, parsed by heic-rs only once it passes the census caps the whole-file
/// paths apply first ([`crate::census::cap`]): a `meta` box past them is never parsed. Checked at
/// every open, since each round adds bytes.
fn open(buf: &[u8]) -> Result<Context<'_>, Error> {
    crate::census::cap(buf)?;
    context_opened();
    Context::open(buf).map_err(crate::err)
}

#[cfg(test)]
thread_local! {
    /// heic-rs container parses [`read_thumbnail`] made on this thread, for the tests.
    pub(crate) static CONTEXT_OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn context_opened() {
    #[cfg(test)]
    CONTEXT_OPENS.with(|n| n.set(n.get().saturating_add(1)));
}

fn over_budget() -> Ranged {
    Ranged::WholeFile("the thumbnail needs more bytes or reads than a ranged read allows")
}

/// The ranges of the derived images whose descriptors [`choose_thumbnail`] and [`crate::probe`]
/// read: the primary image, its alpha image, and the `thmb` candidates that are grids.
/// `None` past [`MAX_PLANNED`] extents.
fn descriptors(ctx: &Context<'_>) -> Option<Vec<(u64, u64)>> {
    let primary = ctx.meta.primary;
    let alpha = ctx.alpha_item(primary).ok().flatten();
    let candidates = ctx.meta.refs.iter().filter(|r| r.kind == heic_rs::meta::iref::RefKind::Thmb && r.to.contains(&primary)).map(|r| r.from);
    let mut out = Vec::new();
    for id in [primary].into_iter().chain(alpha).chain(candidates) {
        if ctx.meta.item(id).is_some_and(|i| i.is_grid()) {
            item_ranges(ctx, id, &mut out)?;
        }
    }
    Some(out)
}

/// The ranges of the thumbnail [`choose_thumbnail`] picks (its tiles, for a grid) and of the
/// primary image's EXIF and XMP items. Nothing when there is no thumbnail: then
/// [`crate::decode_thumbnail`] reads nothing more. `None` past [`MAX_PLANNED`] extents.
fn thumbnail_data(ctx: &Context<'_>, min_edge: u32) -> Option<Vec<(u64, u64)>> {
    let Some(id) = choose_thumbnail(ctx, min_edge) else { return Some(Vec::new()) };
    let mut out = Vec::new();
    item_ranges(ctx, id, &mut out)?;
    if let Ok(Some((_, mut tiles))) = ctx.grid(id) {
        // a grid may name one tile many times; it is read once
        tiles.sort_unstable();
        tiles.dedup();
        for tile in tiles {
            item_ranges(ctx, tile, &mut out)?;
        }
    }
    let primary = ctx.meta.primary;
    for item in [ctx.exif_item(primary), ctx.xmp_item(primary)].into_iter().flatten() {
        item_ranges(ctx, item, &mut out)?;
    }
    Some(out)
}

/// Adds the file ranges `id`'s bytes are read from. An item whose reconstruction passes the
/// decoder's visit or depth limit adds nothing: the decoder refuses or skips it without reading it.
/// `None` once the plan holds more than [`MAX_PLANNED`] ranges.
fn item_ranges(ctx: &Context<'_>, id: u32, out: &mut Vec<(u64, u64)>) -> Option<()> {
    let mut mine = Vec::new();
    if collect(ctx, id, 0, &mut 0, &mut mine).is_some() {
        out.extend(mine);
    }
    (out.len() <= MAX_PLANNED).then_some(())
}

/// The walk of [`crate::item_visits`], collecting each extent's range. `None` past its limits.
fn collect(ctx: &Context<'_>, id: u32, depth: u32, visits: &mut usize, out: &mut Vec<(u64, u64)>) -> Option<()> {
    if depth > MAX_ITEM_CHAIN {
        return None;
    }
    let Some(loc) = ctx.meta.location(id) else { return Some(()) };
    *visits = visits.saturating_add(loc.extents.len().max(1));
    if *visits > MAX_ITEM_VISITS {
        return None;
    }
    let file_len = ctx.file.len() as u64;
    for e in &loc.extents {
        match loc.construction {
            Construction::File => {
                // an extent past the file, or overflowing, fails in the decoder without a read
                let Some(start) = loc.base_offset.checked_add(e.offset).filter(|&s| s < file_len) else { continue };
                // a length of 0 runs to the end of the file
                let end = if e.length == 0 { file_len } else { start.saturating_add(e.length).min(file_len) };
                out.push((start, end));
            }
            // `idat` is inside `meta`, which is read
            Construction::Idat => {}
            Construction::Item => {
                if let Ok(source) = u32::try_from(e.index)
                    && source != id
                {
                    collect(ctx, source, depth + 1, visits, out)?;
                }
            }
        }
    }
    Some(())
}

/// The reader, with the bytes and reads it has given.
struct Reader<'a> {
    len: u64,
    read_at: &'a mut dyn FnMut(u64, &mut [u8]) -> io::Result<()>,
    bytes: u64,
    reads: u32,
}

impl Reader<'_> {
    /// `[start, end)` of the file (clipped to it); `None` past [`MAX_READ_BYTES`] or [`MAX_READS`].
    fn fetch(&mut self, start: u64, end: u64) -> io::Result<Option<Vec<u8>>> {
        let n = end.min(self.len).saturating_sub(start);
        if self.bytes.saturating_add(n) > MAX_READ_BYTES || self.reads >= MAX_READS {
            return Ok(None);
        }
        let Ok(size) = usize::try_from(n) else { return Ok(None) };
        let mut buf = vec![0u8; size];
        if n > 0 {
            (self.read_at)(start, &mut buf)?;
            self.reads = self.reads.saturating_add(1);
        }
        self.bytes = self.bytes.saturating_add(n);
        Ok(Some(buf))
    }
}

/// A buffer of the file's length and the ranges of it that hold the file's bytes.
struct Sparse {
    buf: Vec<u8>,
    loaded: Loaded,
}

impl Sparse {
    fn put(&mut self, start: u64, bytes: &[u8]) -> bool {
        let Ok(s) = usize::try_from(start) else { return false };
        let Some(dst) = s.checked_add(bytes.len()).and_then(|e| self.buf.get_mut(s..e)) else { return false };
        dst.copy_from_slice(bytes);
        self.loaded.insert(start, start.saturating_add(bytes.len() as u64));
        true
    }

    /// Reads what `ranges` cover and is not loaded yet, widened to [`ALIGN`] and merged, so
    /// neighbouring ranges take one read. False when that passes the budgets.
    fn load(&mut self, r: &mut Reader<'_>, ranges: &[(u64, u64)]) -> io::Result<bool> {
        let mut want: Vec<(u64, u64)> =
            ranges.iter().map(|&(a, b)| ((a / ALIGN) * ALIGN, b.div_ceil(ALIGN).saturating_mul(ALIGN).min(r.len))).filter(|(a, b)| a < b).collect();
        want.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::with_capacity(want.len());
        for (a, b) in want {
            match merged.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        let gaps: Vec<(u64, u64)> = merged.iter().flat_map(|&(a, b)| self.loaded.gaps(a, b)).collect();
        // refused before anything is read, so a hostile plan costs no I/O
        let total = gaps.iter().fold(0u64, |n, &(a, b)| n.saturating_add(b - a));
        if gaps.len() > (MAX_READS.saturating_sub(r.reads)) as usize || r.bytes.saturating_add(total) > MAX_READ_BYTES {
            return Ok(false);
        }
        for (a, b) in gaps {
            let Some(bytes) = r.fetch(a, b)? else { return Ok(false) };
            if !self.put(a, &bytes) {
                return Ok(false);
            }
        }
        Ok(true)
    }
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
