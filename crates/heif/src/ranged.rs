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
//! 2. the `meta` box, if it runs past them, and the headers of the boxes after it: the census counts
//!    every top-level box, so a file with another `meta` is read whole;
//! 3. the descriptors of the derived images the selection reads: the primary image's grid, its
//!    alpha image's grid, and every `thmb` candidate that is a grid;
//! 4. the chosen thumbnail's coded data (its tiles, for a grid) and the primary image's EXIF and
//!    XMP items, which the decoded thumbnail carries.
//!
//! [`read_probe`] describes a file the same way, for [`crate::probe`] and [`crate::items::read`]:
//! rounds 1 and 2, then one round for the primary image's (and its alpha image's) grid
//! descriptors and every EXIF and XMP item [`crate::items::read`] may try
//! ([`crate::items::metadata_ranges`]), all planned from `meta`. No coded picture is read.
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
/// The most item extents one plan's walks visit in all, walks past the decoder's per-item limit
/// included: many references to one costly item would otherwise repeat its walk for each. A real
/// file's plan visits a few hundred.
const MAX_PLAN_VISITS: usize = 4 * MAX_ITEM_VISITS;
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
    let mut s = match head_and_meta(r)? {
        Opened::Sparse(s) => s,
        Opened::Whole(why) => return Ok(Ranged::WholeFile(why)),
        Opened::OverBudget => return Ok(over_budget()),
    };
    // Round 3: the descriptors the selection and `probe` read. A container the census caps or
    // heic-rs refuse plans nothing more: the decoder reports on it what it reports on the whole
    // file, from `meta` alone.
    let descriptors = match s.plan(|ctx| descriptors(ctx, true)) {
        Planned::Ranges(d) => d,
        Planned::OverBudget => return Ok(over_budget()),
        Planned::Refused => return Ok(decided(&s.buf, min_edge, options)),
    };
    if !s.load(r, &descriptors)? {
        return Ok(over_budget());
    }
    // Round 4: the chosen thumbnail and the metadata it carries.
    let data = match s.plan(|ctx| thumbnail_data(ctx, min_edge)) {
        Planned::Ranges(d) => d,
        Planned::OverBudget => return Ok(over_budget()),
        Planned::Refused => return Ok(decided(&s.buf, min_edge, options)),
    };
    if !s.load(r, &data)? {
        return Ok(over_budget());
    }
    Ok(decided(&s.buf, min_edge, options))
}

/// What [`read_probe`] found, and what it cost.
#[derive(Debug)]
pub struct ProbeRead {
    pub probe: Probed,
    /// Bytes read from the file.
    pub bytes_read: u64,
    /// Calls of the reader.
    pub reads: u32,
}

/// The outcome of a ranged probe.
#[derive(Debug)]
pub enum Probed {
    /// What the whole file gives.
    Read {
        /// The primary image, as [`crate::probe`] reports it.
        info: Result<Info, Error>,
        /// The photo's EXIF and XMP, as [`crate::items::read`] reads them.
        metadata: Result<(Option<Vec<u8>>, Option<String>), Error>,
    },
    /// The file can't be described from ranges within the budgets (it is not HEIF, its `meta`
    /// box is not near its start or too large, or an EXIF or XMP item is split into too many
    /// pieces): read it whole instead.
    WholeFile(&'static str),
}

/// What [`crate::probe`] and [`crate::items::read`] return for a file of `len` bytes, reading
/// only what they look at through `read_at(offset, buf)`, which fills `buf` with the file's bytes
/// at `offset`: `ftyp` and `meta`, the primary image's grid descriptors (and its alpha image's)
/// and the EXIF and XMP items, never a coded picture. A reader error is returned as is.
///
/// The reads are rounds 1 and 2 of [`read_thumbnail`] and then one more, planned from `meta`
/// alone; the same budgets apply.
pub fn read_probe(len: u64, read_at: &mut dyn FnMut(u64, &mut [u8]) -> io::Result<()>) -> io::Result<ProbeRead> {
    let mut r = Reader { len, read_at, bytes: 0, reads: 0 };
    let probe = probe_ranges(&mut r)?;
    Ok(ProbeRead { probe, bytes_read: r.bytes, reads: r.reads })
}

fn probe_ranges(r: &mut Reader<'_>) -> io::Result<Probed> {
    const OVER_BUDGET: &str = "the file's header needs more bytes or reads than a ranged read allows";
    let mut s = match head_and_meta(r)? {
        Opened::Sparse(s) => s,
        Opened::Whole(why) => return Ok(Probed::WholeFile(why)),
        Opened::OverBudget => return Ok(Probed::WholeFile(OVER_BUDGET)),
    };
    // Round 3: the metadata items, found without heic-rs, and the descriptors `probe` reads. Both
    // come from `meta`, so they take one round. A container the census caps or heic-rs refuse
    // needs no descriptor: `probe` reports on it from `meta` alone.
    let Some(mut ranges) = crate::items::metadata_ranges(&s.buf) else {
        return Ok(Probed::WholeFile("an EXIF or XMP item is split into more pieces than a ranged read takes"));
    };
    match s.plan(|ctx| descriptors(ctx, false)) {
        Planned::Ranges(d) => ranges.extend(d),
        Planned::OverBudget => return Ok(Probed::WholeFile(OVER_BUDGET)),
        Planned::Refused => {}
    }
    if !s.load(r, &ranges)? {
        return Ok(Probed::WholeFile(OVER_BUDGET));
    }
    Ok(Probed::Read { info: crate::probe(&s.buf), metadata: crate::items::read(&s.buf) })
}

/// Rounds 1 and 2, shared by [`read_thumbnail`] and [`read_probe`]: the file's first [`HEAD`]
/// bytes, its `meta` box and the headers of its other top-level boxes, in a buffer of the file's
/// length. A file with item metadata outside that `meta` is to be read whole.
fn head_and_meta(r: &mut Reader<'_>) -> io::Result<Opened> {
    const TOO_LARGE: &str = "the file is too large for a sparse buffer";
    if r.len > MAX_SPARSE_FILE {
        return Ok(Opened::Whole(TOO_LARGE));
    }
    let Ok(len) = usize::try_from(r.len) else { return Ok(Opened::Whole(TOO_LARGE)) };
    let Some(head) = r.fetch(0, HEAD.min(r.len))? else { return Ok(Opened::OverBudget) };
    let Some((meta_start, meta_end)) = crate::items::meta_extent(&head) else {
        return Ok(Opened::Whole("no HEIF `meta` box among the file's first boxes"));
    };
    // a `meta` box of unknown size runs to the end of the file
    if meta_end == u64::MAX {
        return Ok(Opened::Whole("the `meta` box runs to the end of the file"));
    }
    if meta_end.saturating_sub(meta_start) > MAX_META_BYTES {
        return Ok(Opened::Whole("the `meta` box is larger than a ranged read takes"));
    }
    let mut s = Sparse { buf: vec![0u8; len], loaded: Loaded::default() };
    s.put(0, &head);
    if !s.load(r, &[(meta_start, meta_end)])? {
        return Ok(Opened::OverBudget);
    }
    if let Some(why) = other_metadata(r, &mut s, meta_start)? {
        return Ok(Opened::Whole(why));
    }
    Ok(Opened::Sparse(s))
}

/// What [`head_and_meta`] gives.
enum Opened {
    Sparse(Sparse),
    /// Read the whole file instead (why).
    Whole(&'static str),
    /// The first reads pass the budgets.
    OverBudget,
}

/// The ranges a round reads, planned from the container in the buffer so far.
enum Planned {
    Ranges(Vec<(u64, u64)>),
    /// More extents than a plan names ([`MAX_PLANNED`]).
    OverBudget,
    /// The census caps or heic-rs refuse the container: nothing is planned.
    Refused,
}

/// Reads the headers of the file's top-level boxes, as the census walks them, and says why the file
/// must be read whole: a box besides the `meta` at `meta_start` whose contents the census counts, or
/// more boxes than the budgets let this read. Boxes past a header that is no box are not reached on
/// the whole file either.
fn other_metadata(r: &mut Reader<'_>, s: &mut Sparse, meta_start: u64) -> io::Result<Option<&'static str>> {
    let mut at = 0u64;
    while at < r.len {
        // (a 64-bit size and a `uuid` box's extended type make the longest header, 32 bytes)
        if !s.load(r, &[(at, at.saturating_add(32).min(r.len))])? {
            return Ok(Some("the file has more top-level boxes than a ranged read takes"));
        }
        let Some(rest) = usize::try_from(at).ok().and_then(|a| s.buf.get(a..)) else { return Ok(None) };
        let (Some(size), Some(kind)) = (rest.first_chunk::<4>(), rest.get(4..8)) else { return Ok(None) };
        if at != meta_start && [b"meta", b"iprp", b"ipma", b"iloc"].iter().any(|k| k.as_slice() == kind) {
            return Ok(Some("the file has item metadata outside its first `meta` box"));
        }
        let len = match u32::from_be_bytes(*size) {
            // the last box, to the end of the file
            0 => return Ok(None),
            1 => match rest.get(8..).and_then(|b| b.first_chunk::<8>()) {
                Some(large) => u64::from_be_bytes(*large),
                None => return Ok(None),
            },
            n => u64::from(n),
        };
        match at.checked_add(len) {
            Some(next) if len >= 8 => at = next,
            _ => return Ok(None),
        }
    }
    Ok(None)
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

/// The ranges of the derived images whose descriptors [`crate::probe`] reads, the primary image and
/// its alpha image, when they are grids; with `thumbnails`, also those of the `thmb` candidates
/// [`choose_thumbnail`] reads. `None` past the limits of [`Plan::item`].
fn descriptors(ctx: &Context<'_>, thumbnails: bool) -> Option<Vec<(u64, u64)>> {
    let primary = ctx.meta.primary;
    let alpha = ctx.alpha_item(primary).ok().flatten();
    let mut candidates: Vec<u32> = ctx
        .meta
        .refs
        .iter()
        .filter(|r| thumbnails && r.kind == heic_rs::meta::iref::RefKind::Thmb && r.to.contains(&primary))
        .map(|r| r.from)
        .collect();
    // each is read once, however many references name it
    candidates.sort_unstable();
    candidates.dedup();
    let mut plan = Plan::default();
    for id in [primary].into_iter().chain(alpha).chain(candidates) {
        if ctx.meta.item(id).is_some_and(|i| i.is_grid()) {
            plan.item(ctx, id)?;
        }
    }
    Some(plan.ranges)
}

/// The ranges of the thumbnail [`choose_thumbnail`] picks (its tiles, for a grid) and of the
/// primary image's EXIF and XMP items. Nothing when there is no thumbnail: then
/// [`crate::decode_thumbnail`] reads nothing more. `None` past the limits of [`Plan::item`].
fn thumbnail_data(ctx: &Context<'_>, min_edge: u32) -> Option<Vec<(u64, u64)>> {
    let Some(id) = choose_thumbnail(ctx, min_edge) else { return Some(Vec::new()) };
    let mut plan = Plan::default();
    plan.item(ctx, id)?;
    if let Ok(Some((_, mut tiles))) = ctx.grid(id) {
        // a grid may name one tile many times; it is read once
        tiles.sort_unstable();
        tiles.dedup();
        for tile in tiles {
            plan.item(ctx, tile)?;
        }
    }
    let primary = ctx.meta.primary;
    for item in [ctx.exif_item(primary), ctx.xmp_item(primary)].into_iter().flatten() {
        plan.item(ctx, item)?;
    }
    Some(plan.ranges)
}

/// The file ranges a round reads, and the item extents visited to find them.
#[derive(Default)]
struct Plan {
    ranges: Vec<(u64, u64)>,
    visits: usize,
}

impl Plan {
    /// Adds the file ranges `id`'s bytes are read from. An item whose reconstruction passes the
    /// decoder's visit or depth limit adds nothing: the decoder refuses or skips it without reading
    /// it. `None` once the plan holds more than [`MAX_PLANNED`] ranges or its walks have visited
    /// more than [`MAX_PLAN_VISITS`] extents.
    fn item(&mut self, ctx: &Context<'_>, id: u32) -> Option<()> {
        let (mut mine, mut visits) = (Vec::new(), 0);
        if collect(ctx, id, 0, &mut visits, &mut mine).is_some() {
            self.ranges.extend(mine);
        }
        self.visits = self.visits.saturating_add(visits);
        (self.ranges.len() <= MAX_PLANNED && self.visits <= MAX_PLAN_VISITS).then_some(())
    }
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

    /// The ranges `plan` names on the container parsed from the buffer so far ([`open`]).
    fn plan(&self, plan: impl FnOnce(&Context<'_>) -> Option<Vec<(u64, u64)>>) -> Planned {
        match guarded(|| open(&self.buf).map(|ctx| plan(&ctx))) {
            Ok(Some(ranges)) => Planned::Ranges(ranges),
            Ok(None) => Planned::OverBudget,
            Err(_) => Planned::Refused,
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdata::{Spec, build};

    /// One plan's walks share a budget: a file can name costly items over and over.
    #[test]
    fn a_plan_bounds_the_visits_of_all_its_walks() {
        let file = build(&Spec { thumbnail: Some(&|_, _| [90; 3]), ..Spec::new(64, 64, &|_, _| [90; 3]) });
        let ctx = Context::open(&file).unwrap();
        let mut plan = Plan::default();
        let mut walks = 0;
        // (the ranges are dropped, as those of a walk past the per-item limit are)
        while plan.item(&ctx, ctx.meta.primary).is_some() {
            plan.ranges.clear();
            walks += 1;
            assert!(walks <= MAX_PLAN_VISITS, "the walks are not bounded");
        }
        assert!(walks > 100, "a real plan fits: {walks} walks");
    }
}
