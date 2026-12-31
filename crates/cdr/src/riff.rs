//! The chunk index: one flat table of every chunk, a list's children contiguous, built without
//! recursion. Payloads are not copied: an entry names a range of the RIFF stream, of the bytes
//! inflated from `LIST cmpr`, or of a package's data stream (layouts R1 to R4, R27).

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::ops::Range;

use crate::bytes::{Rd, u32_at};
use crate::input::{Bytes, Cached, Stop};
use crate::layout;
use crate::limits::Budget;
use crate::package::{Reads, Streams};
use crate::{Error, Warning};

pub(crate) const LIST: [u8; 4] = *b"LIST";
const CMPR: [u8; 4] = *b"cmpr";
const CPNG: [u8; 4] = *b"CPng";
/// What follows `CPng` before the zlib stream (R3).
const CPNG_HEAD: [u8; 4] = [1, 0, 4, 0];
/// The size of a redirect record, and the stream number of one that holds its body (R27).
const REDIRECT: usize = 16;
const INLINE: u32 = u32::MAX;

/// One chunk: 32 bytes, 28 where a `usize` has 4. `start` and `len` give the payload (after a list's
/// form type) in its source: 0 is the RIFF stream followed by the inflated bytes, which together can
/// be longer than a u32 counts; `s + 1` is data stream `s`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Chunk {
    pub(crate) id: [u8; 4],
    /// A list's form type; zeros for other chunks.
    pub(crate) form: [u8; 4],
    src: u32,
    start: usize,
    len: u32,
    first: u32,
    count: u32,
}

impl Chunk {
    pub(crate) fn is_list(&self, form: &[u8; 4]) -> bool {
        self.id == LIST && &self.form == form
    }

    /// Whether the payload is in a data stream, which is read, and charged to the limits, only
    /// when a chunk in it is first read.
    pub(crate) fn in_stream(&self) -> bool {
        self.src > 0
    }

    /// Whether the payload holds no bytes.
    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Every chunk of a file, and the bytes they point into.
pub(crate) struct Index<'a> {
    input: Cached<'a>,
    inflated: Vec<u8>,
    chunks: Vec<Chunk>,
    /// The version the form type names: hundreds, as `vrsn` stores it (0 when the `vrsn` chunk
    /// decides).
    pub(crate) form_version: u16,
    /// A version 16+ package's data streams; chunks of 16 bytes are redirect records then.
    streams: Option<Streams<'a>>,
    /// Bytes that inflating may still produce.
    left: Cell<usize>,
    /// Bytes that inflating data streams needed only by blends and live drop shadows may still produce.
    blends_left: Cell<usize>,
    /// The bytes redirected lists have taken: (package member, start) to end.
    lists: Cell<BTreeMap<(usize, usize), usize>>,
    /// The bytes other redirected chunks have taken, the same way.
    leaves: Cell<BTreeMap<(usize, usize), usize>>,
    /// Bytes that redirects to bytes another chunk already took may still read.
    shared_left: Cell<usize>,
    /// The first `vrsn` chunk among the file's own chunks, once seen, and the version it names
    /// (`None` when it can't be read) (R2).
    vrsn: Option<Option<u16>>,
    /// The lists past the depth limit that hold bytes, by source and start; their chunks were not
    /// read.
    cut: BTreeSet<(u32, usize)>,
    /// The lists that lost chunks to damage or a limit.
    lossy: BTreeSet<Owner>,
    /// The lists that lost chunks to damage or a limit, objects perhaps among them, by source and
    /// start. Those past the depth limit are in `cut` alone.
    lost_lists: BTreeSet<(u32, usize)>,
}

/// The list that counts as having lost a chunk, by source and start, and whether the chunk was one
/// of those it keeps for itself. A `lgob` or `trfl` list holds what the list around it keeps for
/// itself, so that list is the one that lost it.
type Owner = ((u32, usize), bool);

/// A list still to be split into its children.
struct Pending {
    entry: usize,
    /// What counts as having lost the chunks this list loses.
    owner: Owner,
    src: u32,
    /// Its children's bytes.
    start: usize,
    end: usize,
    /// The size pool of a compressed list's stream (`start..end` in source 0).
    pool: Option<(usize, usize)>,
    depth: usize,
}

/// What a list lost while it was split into its children.
#[derive(Default)]
struct Lost {
    /// How many chunks the table held at the first loss that may have taken a `lgob` or `trfl`
    /// list of its own.
    list_at: Option<usize>,
    /// Whether its `bbox` was lost, no later than that.
    bbox: bool,
    /// Whether a `loda` (or `lobj`) among its own chunks was lost.
    loda: bool,
}

/// What reading one chunk header gives.
enum Read {
    Chunk(Chunk),
    /// A redirect record whose body can't be found: the chunk is left out, its list read on.
    Lost,
    /// A redirect record into a data stream past a limit: the chunk is left out without the
    /// damage warning.
    PastLimit,
    /// A redirect record to bytes another chunk took, past the shared-bytes limit: the chunk is
    /// left out with the limit warning.
    SharedPastLimit,
}

/// The version the RIFF form type names (R1): `CDR5`..`CDR9`, `CDRA` (10) to `CDRH` (17) with `I`
/// unused, then `J` (18) on; `CDR ` is version 3. Some files use a lower-case `cdr`, which names
/// the same versions except that `cdr8` is the 8.01 variant. Templates of version 21 have the form
/// type `CDTQ`; for `CDT` the `vrsn` chunk names the version, so this gives 0 (R28).
pub(crate) fn form_version(form: [u8; 4]) -> Option<u16> {
    let [a, b, c, v] = form;
    match (&[a, b, c], v) {
        (b"cdr", b'8') => Some(801),
        (b"CDR" | b"cdr", b' ') => Some(300),
        (b"CDR" | b"cdr", b'1'..=b'9') => Some(100 * u16::from(v - b'0')),
        (b"CDR" | b"cdr", b'A'..=b'H') => Some(100 * u16::from(v - b'A' + 10)),
        (b"CDR" | b"cdr", b'J'..=b'W') => Some(100 * u16::from(v - b'J' + 18)),
        (b"CDT", b'A'..=b'Z') => Some(0),
        _ => None,
    }
}

/// The bytes of the RIFF header with its form type, which [`is_cdr_riff`] tells a drawing from.
pub(crate) const HEAD: usize = 12;

/// Does `bytes` start like a RIFF `.cdr` drawing (not the `CDRX` exchange variant)?
pub(crate) fn is_cdr_riff(bytes: &[u8]) -> bool {
    bytes.get(..4) == Some(b"RIFF") && bytes.get(8..12).and_then(|f| f.try_into().ok()).and_then(form_version).is_some()
}

impl<'a> Index<'a> {
    pub(crate) fn build(
        input: impl Into<Bytes<'a>>,
        streams: Option<Streams<'a>>,
        budget: &mut Budget,
        warn: &mut Vec<Warning>,
    ) -> Result<Self, Error> {
        let input = Cached::new(input);
        let mut r = Rd::new(input.get(0..HEAD).ok_or(Error::NotCdr)?);
        if r.fourcc() != Some(*b"RIFF") {
            return Err(Error::NotCdr);
        }
        let declared = r.u32().ok_or(Error::NotCdr)? as usize;
        let form = r.fourcc().ok_or(Error::NotCdr)?;
        let version = form_version(form).ok_or(Error::NotCdr)?;
        // A file cut short keeps what it holds: its last chunk is truncated with a warning. A
        // length that ends inside the form type is damage too, and the chunks after it are read.
        let end = match declared.checked_add(8) {
            Some(e) if (12..=input.len()).contains(&e) => e,
            _ => {
                push(warn, Warning::Damaged);
                input.len()
            }
        };
        let left = Cell::new(budget.inflate_left());
        let mut ix = Index {
            input,
            inflated: Vec::new(),
            chunks: Vec::new(),
            form_version: version,
            streams,
            left,
            blends_left: Cell::new(budget.limits.blend_bytes.min(budget.limits.inflated)),
            lists: Cell::default(),
            leaves: Cell::default(),
            shared_left: Cell::new(budget.limits.shared_bytes),
            vrsn: None,
            cut: BTreeSet::new(),
            lossy: BTreeSet::new(),
            lost_lists: BTreeSet::new(),
        };
        ix.chunks.push(Chunk { id: *b"RIFF", form, src: 0, start: 12, len: 0, first: 0, count: 0 });
        let mut queue = vec![Pending { entry: 0, owner: ((0, 12), false), src: 0, start: 12, end, pool: None, depth: 0 }];
        while let Some(p) = queue.pop() {
            ix.check_source()?;
            ix.split(p, &mut queue, budget, warn)?;
        }
        ix.check_source()?;
        Ok(ix)
    }

    /// An error once the source of a file that is read in ranges gave one. The read then ends with
    /// the source's own error.
    pub(crate) fn check_source(&self) -> Result<(), Error> {
        if self.input.uncached().has_failed() { Err(Error::Limit("memory")) } else { Ok(()) }
    }

    /// Whether a picture of `bytes` bytes may be decoded: the source of a file that is read in ranges
    /// decides ([`ReadAt::check_memory`](crate::ReadAt::check_memory)).
    pub(crate) fn has_room(&self, bytes: usize) -> bool {
        self.input.uncached().has_room(bytes)
    }

    /// The bytes `start..end` of source `src`, or `None` when the range crosses its end. A data
    /// stream is read on first use.
    fn span(&self, src: u32, start: usize, end: usize) -> Option<&[u8]> {
        self.span_for(Reads::Drawing, src, start, end)
    }

    /// [`Index::span`], with what `reads` may inflate for a data stream.
    fn span_for(&self, reads: Reads, src: u32, start: usize, end: usize) -> Option<&[u8]> {
        // The read ends with the error of the source, so nothing more is made of the bytes it has.
        if self.input.uncached().has_failed() {
            return None;
        }
        if src > 0 {
            let s = self.streams.as_ref()?;
            let left = match reads {
                Reads::Drawing => &self.left,
                Reads::Blends => &self.blends_left,
            };
            return s.get(src as usize - 1, reads, left)?.get(start..end);
        }
        let n = self.input.len();
        if end <= n {
            self.input.get(start..end)
        } else if start >= n {
            self.inflated.get(start - n..end - n)
        } else {
            None
        }
    }

    /// The payload of `c`, empty when it can't be read.
    pub(crate) fn data(&self, c: &Chunk) -> &[u8] {
        self.data_for(Reads::Drawing, c)
    }

    /// The ID at the start of a record.
    pub(crate) fn record_id(&self, c: &Chunk) -> Option<u32> {
        self.prefix(Reads::Drawing, c).map(u32::from_le_bytes)
    }

    /// The first `N` bytes of a chunk. Package data streams are read and charged on first use.
    pub(crate) fn prefix<const N: usize>(&self, reads: Reads, c: &Chunk) -> Option<[u8; N]> {
        if c.in_stream() {
            return self.data_for(reads, c).get(..N)?.try_into().ok();
        }
        if (c.len as usize) < N {
            return None;
        }
        let start = c.start;
        let end = start.checked_add(N)?;
        if end <= self.input.len() { self.input.array(start) } else { self.span(0, start, end)?.try_into().ok() }
    }

    /// [`Index::data`], with what `reads` may inflate for a data stream.
    pub(crate) fn data_for(&self, reads: Reads, c: &Chunk) -> &[u8] {
        match self.span_for(reads, c.src, c.start, c.start + c.len as usize) {
            Some(b) => b,
            None => {
                if let Some(s) = &self.streams
                    && !self.past_limit(c.src, reads)
                {
                    s.note_damage();
                }
                &[]
            }
        }
    }

    /// Was source `src` a data stream left out for `reads` because it is past a limit? Its chunks
    /// are then left out with that warning alone.
    fn past_limit(&self, src: u32, reads: Reads) -> bool {
        src > 0 && self.streams.as_ref().is_some_and(|s| s.past_limit(src as usize - 1, reads))
    }

    pub(crate) fn children(&self, c: &Chunk) -> &[Chunk] {
        let first = c.first as usize;
        self.chunks.get(first..first + c.count as usize).unwrap_or_default()
    }

    /// Whether list `c` is past the depth limit, so that the chunks it holds were not read.
    pub(crate) fn is_cut(&self, c: &Chunk) -> bool {
        !self.cut.is_empty() && self.cut.contains(&(c.src, c.start))
    }

    /// Whether list `c`, or a `lgob` or `trfl` list in it, lost chunks to damage or a limit, those
    /// that a list in it with too large a size takes for its own included. What the other lists it
    /// holds lost does not count.
    pub(crate) fn is_lossy(&self, c: &Chunk) -> bool {
        self.lossy.contains(&((c.src, c.start), false)) || self.lost_own(c)
    }

    /// Whether list `c` lost chunks of its `lgob` or `trfl` list, which hold what it keeps for
    /// itself, a `trfd` of its own, or what may have been one of those lists.
    pub(crate) fn lost_own(&self, c: &Chunk) -> bool {
        self.lossy.contains(&((c.src, c.start), true))
    }

    /// Whether list `c` lost chunks that may have been objects: a list in it, or the chunks from an
    /// unreadable one to its end. A lost chunk that is not a list, such as its flags, is no object,
    /// and what its `lgob` or `trfl` list lost is none either.
    pub(crate) fn lost_objects(&self, c: &Chunk) -> bool {
        self.lost_lists.contains(&(c.src, c.start))
    }

    pub(crate) fn root(&self) -> Option<&Chunk> {
        self.chunks.first()
    }

    /// The version: the `vrsn` chunk's when it names one from 3 to 27, else the form type's (R1,
    /// R2). A template's form type names no version, so its `vrsn` chunk decides whatever it names
    /// (R28). Letters count differently from the version 24 update on (R1), so when both name a
    /// version after 27 the `vrsn` chunk's is the one refused. The `cdr8` form type alone makes a
    /// file the 8.01 variant, whatever its `vrsn` chunk names (R1).
    pub(crate) fn version(&self) -> u16 {
        match self.vrsn.flatten() {
            _ if self.form_version == 801 => 801,
            Some(v) if (layout::OLDEST_RIFF..=layout::NEWEST).contains(&v) => v,
            Some(v) if self.form_version == 0 => v,
            Some(v) if v > layout::NEWEST && self.form_version > layout::NEWEST => v,
            _ => self.form_version,
        }
    }

    /// The warnings for data streams that were left out.
    pub(crate) fn stream_warnings(&self, warn: &mut Vec<Warning>) {
        if let Some(s) = &self.streams {
            s.warnings(warn);
        }
    }

    /// Records that list `p` lost the chunk at `at`, and the chunks after it when `rest`. A `trfd`
    /// is one the list keeps for itself. `held` is how many chunks the table held before that loss.
    fn lose(&mut self, p: &Pending, at: usize, rest: bool, held: usize, lost: &mut Lost) {
        let id: [u8; 4] = self.span(p.src, at, at.saturating_add(4).min(p.end)).and_then(|b| b.try_into().ok()).unwrap_or_default();
        self.lossy.insert((p.owner.0, p.owner.1 || id == *b"trfd"));
        lost.loda |= id == *b"loda" || id == *b"lobj";
        lost.bbox |= lost.list_at.is_none() && id == *b"bbox";
        if rest || id == LIST {
            lost.list_at.get_or_insert(held);
            self.lose_objects(p.owner);
        }
    }

    /// Records that the list `owner` names lost chunks that may have been objects, unless they were
    /// among those it keeps for itself.
    fn lose_objects(&mut self, (list, own): Owner) {
        if !own {
            self.lost_lists.insert(list);
        }
    }

    /// Split list `p` into its children, appended to the table together; their lists are queued.
    fn split(&mut self, p: Pending, queue: &mut Vec<Pending>, budget: &mut Budget, warn: &mut Vec<Warning>) -> Result<(), Error> {
        let owner = |c: &Chunk| if c.is_list(b"lgob") || c.is_list(b"trfl") { (p.owner.0, true) } else { ((c.src, c.start), false) };
        let first = self.chunks.len();
        let mut at = p.start;
        let mut lists = Vec::new();
        let mut lost = Lost::default();
        while at < p.end {
            let from = at;
            let Some((read, next, cut)) = self.read_chunk(p.src, at, p.end, p.pool) else {
                push(warn, Warning::Damaged);
                self.lose(&p, from, true, self.chunks.len(), &mut lost);
                break;
            };
            if cut {
                push(warn, Warning::Damaged);
            }
            at = next;
            // A redirect record whose body can't be found counts as well, so that lists redirected
            // to again and again can't repeat such records past the limit.
            budget.take_chunk()?;
            let chunk = match read {
                Read::Chunk(chunk) => chunk,
                Read::Lost | Read::PastLimit | Read::SharedPastLimit => {
                    match read {
                        Read::Lost => push(warn, Warning::Damaged),
                        Read::SharedPastLimit => push(warn, Warning::TooDeep),
                        _ => {}
                    }
                    self.lose(&p, from, cut, self.chunks.len(), &mut lost);
                    continue;
                }
            };
            if cut {
                // What came after it in this list reads as its own.
                self.lose(&p, from, true, self.chunks.len() + 1, &mut lost);
                self.lossy.insert(owner(&chunk));
                self.lose_objects(owner(&chunk));
            }
            if p.entry == 0 && chunk.id == *b"vrsn" && self.vrsn.is_none() {
                let at = chunk.start;
                self.vrsn = Some(self.span(chunk.src, at, at + chunk.len as usize).and_then(|b| Rd::new(b).u16()));
            }
            if chunk.id == LIST {
                lists.push(self.chunks.len());
            }
            self.chunks.push(chunk);
        }
        if let Some(lost_at) = lost.list_at {
            // It keeps its `loda` and its `trfl` list in one place, among its own chunks or in a
            // `lgob` list (R22), before its box and its objects (R95), which may be in a `gobj`
            // list. A `loda` or a box that was lost itself shows as much as one that was read.
            let own = self.chunks.get(first..).unwrap_or_default();
            let before = self.chunks.get(first..lost_at).unwrap_or_default();
            let comes_after = |c: &Chunk| c.id == *b"bbox" || [b"obj ", b"grp ", b"lnkg", b"gobj"].into_iter().any(|form| c.is_list(form));
            let matrix = lost.bbox || own.iter().any(|c| c.is_list(b"trfl") || c.id == *b"trfd") || before.iter().any(comes_after);
            let loda = lost.loda || own.iter().any(|c| c.id == *b"loda" || c.id == *b"lobj");
            if !(matrix && loda || own.iter().any(|c| c.is_list(b"lgob"))) {
                self.lossy.insert((p.owner.0, true));
            }
        }
        let (start, count) = (chunk_place(first)?, chunk_place(self.chunks.len() - first)?);
        if let Some(parent) = self.chunks.get_mut(p.entry) {
            parent.first = start;
            parent.count = count;
        }
        for i in lists {
            let Some(c) = self.chunks.get(i).copied() else { continue };
            // From version 7 a `LIST stlt` holds the style tables, not chunks (R4); its body is read
            // whole (R45). Before version 7 it holds chunks. The file's own chunks, its `vrsn`
            // among them, are all read before this.
            if c.form == *b"stlt" && self.version() >= 700 {
                continue;
            }
            if p.depth + 1 > budget.limits.depth {
                push(warn, Warning::TooDeep);
                if c.len > 0 {
                    self.cut.insert((c.src, c.start));
                    self.lossy.insert(owner(&c));
                }
                continue;
            }
            let (start, end) = (c.start, c.start + c.len as usize);
            if c.form == CMPR && p.pool.is_none() {
                match self.inflate_cmpr(c.src, start, end) {
                    Ok((s, e, pool)) => {
                        queue.push(Pending { entry: i, owner: owner(&c), src: 0, start: s, end: e, pool: Some(pool), depth: p.depth + 1 });
                    }
                    Err(Error::Limit(what)) => return Err(Error::Limit(what)),
                    Err(_) => {
                        push(warn, Warning::Damaged);
                        self.lossy.insert(owner(&c));
                        self.lose_objects(owner(&c));
                    }
                }
            } else {
                queue.push(Pending { entry: i, owner: owner(&c), src: c.src, start, end, pool: p.pool, depth: p.depth + 1 });
            }
        }
        Ok(())
    }

    /// The chunk at `at` (before `end`) of source `src`, and where the next one starts. In a
    /// compressed stream the size field is an index into the size pool (R3); in a version 16+
    /// package a chunk of 16 bytes outside one is a redirect record (R27). The flag is set for a
    /// list cut short at `end`.
    fn read_chunk(&self, src: u32, at: usize, end: usize, pool: Option<(usize, usize)>) -> Option<(Read, usize, bool)> {
        let head = self.span(src, at, at.checked_add(8)?.min(end))?;
        let id: [u8; 4] = head.get(..4)?.try_into().ok()?;
        let raw = u32_at(head, 4)? as usize;
        let size = match pool {
            None => raw,
            Some((ps, pe)) => {
                let off = raw.checked_mul(4)?.checked_add(ps)?;
                (off.checked_add(4)? <= pe).then_some(())?;
                u32_at(self.span(0, off, off + 4)?, 0)? as usize
            }
        };
        let body = at + 8;
        // A list cut short by the end of its parent keeps the bytes it has, so the children
        // before the cut are read; the caller warns that it is damaged. Other chunks are lost.
        let (size, cut) = match body.checked_add(size) {
            Some(e) if e <= end => (size, false),
            _ if id == LIST => (end.checked_sub(body)?, true),
            _ => return None,
        };
        let next = (body + size + (size & 1)).min(end);
        if cut {
            return Some((self.chunk(id, src, body, size).map_or(Read::Lost, Read::Chunk), next, true));
        }
        if self.streams.is_some() && pool.is_none() && size == REDIRECT {
            let read = match self.redirect(id, src, body) {
                Some(read) => read,
                None if self.redirect_past_limit(src, body) => Read::PastLimit,
                None => Read::Lost,
            };
            return Some((read, next, false));
        }
        // A list too short for its form type is lost alone, since its size gives the place of the next.
        Some((self.chunk(id, src, body, size).map_or(Read::Lost, Read::Chunk), next, false))
    }

    /// Chunk `id` whose body is `len` bytes at `body` of source `src`; a list's body starts with
    /// its form type.
    fn chunk(&self, id: [u8; 4], src: u32, body: usize, len: usize) -> Option<Chunk> {
        let (form, start) = if id == LIST {
            let f: [u8; 4] = self.span(src, body, body.checked_add(4).filter(|_| len >= 4)?)?.try_into().ok()?;
            (f, body + 4)
        } else {
            ([0; 4], body)
        };
        let len = len - (start - body);
        Some(Chunk { id, form, src, start, len: u32::try_from(len).ok()?, first: 0, count: 0 })
    }

    /// The chunk the redirect record at `body` of `src` stands for (R27): stream, length, offset
    /// and a reserved u32. Stream `0xFFFFFFFF` holds at most 8 bytes in the record itself, after
    /// the length. The body is not read again as a redirect record. `None` when the body can't
    /// be found.
    ///
    /// A redirected list whose bytes overlap those of an earlier redirected list, in any stream of
    /// the same package member, is left out, so that no list is split twice. Other chunks may
    /// share bytes. A chunk that overlaps an earlier chunk that took its bytes without sharing
    /// them takes its full length from the shared-bytes limit.
    fn redirect(&self, id: [u8; 4], src: u32, body: usize) -> Option<Read> {
        let mut r = Rd::new(self.span(src, body, body + REDIRECT)?);
        let stream = r.u32()?;
        let len = r.u32()? as usize;
        if stream == INLINE {
            return (len <= 8).then(|| self.chunk(id, src, body + 8, len).map(Read::Chunk))?;
        }
        let off = r.u32()? as usize;
        let streams = self.streams.as_ref()?;
        let size = streams.size(stream as usize)?;
        let end = off.checked_add(len).filter(|&e| e <= size)?;
        let member = streams.member_of(stream as usize)?;
        if id == LIST {
            if !claim(&self.lists, member, off, end) {
                return None;
            }
        } else if !claim(&self.leaves, member, off, end) {
            let left = self.shared_left.get();
            if len > left {
                return Some(Read::SharedPastLimit);
            }
            self.shared_left.set(left - len);
        }
        // Only a list's form type is read now; other bodies are read when the mapping asks.
        self.chunk(id, stream.checked_add(1)?, off, len).map(Read::Chunk)
    }

    /// Does the redirect record at `body` of `src` point into a data stream past a limit?
    fn redirect_past_limit(&self, src: u32, body: usize) -> bool {
        let stream = self.span(src, body, body + 4).and_then(|b| u32_at(b, 0));
        stream.is_some_and(|s| s != INLINE && self.past_limit(s.saturating_add(1), Reads::Drawing))
    }

    /// Inflate the two blocks of a `LIST cmpr` body at `start..end` of `src` (R3) → the chunk
    /// stream and the size pool, as ranges of source 0.
    fn inflate_cmpr(&mut self, src: u32, start: usize, end: usize) -> Result<(usize, usize, (usize, usize)), Error> {
        let base = self.input.len();
        let [first, second] = self.packed_blocks(src, start, end)?;
        let stream = self.inflate(src, first)?;
        let pool = self.inflate(src, second)?;
        Ok((base + stream.0, base + stream.1, (base + pool.0, base + pool.1)))
    }

    /// Where the zlib streams of the two blocks are in the `LIST cmpr` body at `start..end` of `src`
    /// (R3).
    fn packed_blocks(&self, src: u32, start: usize, end: usize) -> Result<[Range<usize>; 2], Error> {
        let list = || Error::Damaged("compressed list");
        let head_end = start.checked_add(12).filter(|&at| at <= end).ok_or_else(list)?;
        let mut r = Rd::new(self.span(src, start, head_end).ok_or_else(list)?);
        let c1 = r.u32().ok_or_else(list)? as usize;
        r.skip(4).ok_or_else(list)?;
        let c2 = r.u32().ok_or_else(list)? as usize;
        let block = |at: usize, len: usize| -> Result<Range<usize>, Error> {
            let stop = at.checked_add(len).filter(|&stop| stop <= end).ok_or_else(list)?;
            let magic = at.checked_add(8).filter(|&from| from <= stop).and_then(|from| self.span(src, at, from));
            if magic.is_none_or(|b| b != [CPNG, CPNG_HEAD].concat()) {
                return Err(Error::Damaged("compressed block"));
            }
            Ok(at + 8..stop)
        };
        let first = block(start.checked_add(16).ok_or_else(list)?, c1)?;
        let second = block(first.end, c2)?;
        Ok([first, second])
    }

    /// Inflate the bytes at `at` of `src`. Bytes in the input are read as the decoder needs them.
    fn inflate(&mut self, src: u32, at: Range<usize>) -> Result<(usize, usize), Error> {
        let damaged = Error::Damaged("compressed list");
        if src == 0 && at.end <= self.input.len() {
            return self.inflate_from(self.input.uncached().part(at).ok_or(damaged)?);
        }
        let data = self.span(src, at.start, at.end).ok_or(damaged)?;
        if !self.has_room(data.len()) {
            return Err(Error::Limit("memory"));
        }
        let data = data.to_vec();
        self.inflate_from(data.as_slice())
    }

    /// Inflate zlib `data` onto the end of the inflated bytes, within what is left → its range
    /// there.
    fn inflate_from(&mut self, data: impl io::Read) -> Result<(usize, usize), Error> {
        let at = self.inflated.len();
        let left = self.left.get();
        let reader = flate2::read::ZlibDecoder::new(data);
        // One byte past what is left tells a stream that is too long from one that just fits.
        let got = match self.input.uncached().unpack(reader, &mut self.inflated, left.saturating_add(1)) {
            Ok(n) => n,
            Err(Stop::Memory) => return Err(Error::Limit("memory")),
            Err(Stop::Damaged) => {
                // What a stream inflated before it failed counts toward the limit too, so that
                // streams that fail late can't inflate past it again and again.
                let produced = self.inflated.len().saturating_sub(at);
                self.left.set(left.saturating_sub(produced));
                self.inflated.truncate(at);
                return Err(Error::Damaged("compressed block"));
            }
        };
        if got > left {
            self.inflated.truncate(at);
            return Err(Error::Limit("inflated size"));
        }
        self.left.set(left - got);
        Ok((at, at + got))
    }
}

/// Places in the chunk table must fit in a `u32`.
fn chunk_place(n: usize) -> Result<u32, Error> {
    u32::try_from(n).map_err(|_| Error::Limit("chunk count"))
}

/// Take bytes `start..end` of package member `member` in `claimed`, or `false` when an earlier
/// redirect there took any of them. Empty ranges take nothing.
fn claim(claimed: &Cell<BTreeMap<(usize, usize), usize>>, member: usize, start: usize, end: usize) -> bool {
    if start == end {
        return true;
    }
    let mut taken = claimed.take();
    let before = taken.range(..=(member, start)).next_back().is_some_and(|(&(m, _), &e)| m == member && e > start);
    let after = taken.range((member, start)..).next().is_some_and(|(&(m, s), _)| m == member && s < end);
    let free = !before && !after;
    if free {
        taken.insert((member, start), end);
    }
    claimed.set(taken);
    free
}

/// Add `w` to the warnings once.
pub(crate) fn push(warn: &mut Vec<Warning>, w: Warning) {
    if !warn.contains(&w) {
        warn.push(w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::File;
    use crate::limits::Limits;
    use crate::{ReadAt, synth};

    /// A source without memory for more than `BLOCK` bytes at a time.
    struct Small<'a>(&'a [u8]);

    const BLOCK: usize = 16 << 10;

    impl ReadAt for Small<'_> {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }

        fn read_at(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
            let at = usize::try_from(offset).unwrap();
            out.copy_from_slice(&self.0[at..at + out.len()]);
            Ok(())
        }

        fn check_memory(&self, bytes: usize) -> io::Result<()> {
            if bytes > BLOCK { Err(io::ErrorKind::OutOfMemory.into()) } else { Ok(()) }
        }
    }

    #[test]
    fn splitting_lists_fails_when_the_source_refuses_an_allocation() {
        // The header fits in the cache block. Reading the full version chunk needs more room.
        let stream = synth::riff(1500, &[synth::chunk(b"vrsn", vec![0; BLOCK + 1])]);
        let source = Small(&stream);
        let file = File::new(&source, stream.len());
        assert!(matches!(Index::build(Bytes::File(&file), None, &mut Budget::new(Limits::default()), &mut Vec::new()), Err(Error::Limit("memory"))));
        assert_eq!(file.into_error().unwrap().kind(), io::ErrorKind::OutOfMemory);
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn chunk_places_must_fit_in_u32() {
        let last = u32::MAX as usize;
        assert_eq!(chunk_place(last), Ok(u32::MAX));
        assert_eq!(chunk_place(last + 1), Err(Error::Limit("chunk count")));
    }

    #[test]
    fn chunks_of_an_unpacked_stream_read_as_empty_after_a_refused_allocation() {
        let stream = synth::riff(1500, &[synth::chunk(b"vrsn", 1500u16.to_le_bytes().to_vec())]);
        let file = File::new(&Small(&[]), 0);
        let mut warn = Vec::new();
        let ix = Index::build(Bytes::Unpacked(&stream, &file), None, &mut Budget::new(Limits::default()), &mut warn).unwrap();
        let [vrsn] = ix.children(ix.root().unwrap()) else { panic!("one chunk") };
        assert!(ix.has_room(BLOCK));
        assert_eq!(ix.data(vrsn), 1500u16.to_le_bytes());
        assert!(!ix.has_room(BLOCK + 1));
        assert!(!ix.has_room(1));
        assert!(ix.data(vrsn).is_empty());
    }
}
