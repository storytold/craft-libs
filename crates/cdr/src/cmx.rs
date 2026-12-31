//! Reader for `.cmx` exchange files with 32-bit coordinates: the RIFF form `CMX1` (R53), its
//! header (R54), the color, pen, line type, dash, outline and arrowhead tables (R55 to R59, R106)
//! and the instructions of each page (R60): pages, layers, groups and curves (R61, R62) with uniform
//! fills and outlines (R63) and their arrowheads. Text, images, rectangles, ellipses, clipping
//! paths, other fills and lenses are left out with a warning.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use crate::arrows::{cmx_head, has_ends};
use crate::bitmap::Fault;
use crate::bytes::Rd;
use crate::geometry::path_of;
use crate::input::Cached;
use crate::layout::{self, Profile};
use crate::limits::Budget;
use crate::model::{Arrowhead, Arrowheads, Cap, Color, Drawing, Geometry, Join, Layer, LayerKind, LeftOut, Matrix, Object, Outline, Page, Pt, Shape};
use crate::records::{name, property_color};
use crate::riff::{LIST, push};
use crate::{Error, Warning};

const FORM: [u8; 4] = *b"CMX1";
/// The bytes of the RIFF header with its form type.
const HEAD: usize = 12;
/// Meters per coordinate unit when the header gives no usable value: the 0.1 µm of every sample
/// file with 32-bit coordinates (R54).
const DEFAULT_UNIT: f64 = 1e-7;
/// How far past a chunk that runs short the next chunk id is looked for (R53).
const RESYNC: usize = 64;
/// How many steps (a chunk, or a jump over stray bytes) the reader walks on from a position it
/// could resume at, to compare it with the first chunk id found (R53).
const LOOKAHEAD: usize = 16;
/// The work counted for one step of a walk ([`walk`]) against [`PROBE_FLOOR`] (R53).
const STEP_COST: usize = 64;
/// The least work one read may spend on recoveries after stray bytes (R53), counted as
/// [`STEP_COST`] for each step of a walk and as the length of each page body judged. A read may
/// spend four times the length of the RIFF form, cut at the file's length, when that is more. Past it, the reader resumes at the
/// first chunk id found.
const PROBE_FLOOR: usize = 1 << 20;
/// The chunks the reader uses (R53 to R60). The arrowheads, `rarw` (R106), are not among them: when
/// their length runs past the list, the tables and pages after them are worth more, so the reader
/// looks for the next chunk as it does after a chunk it passes over.
const READ_IDS: [[u8; 4]; 9] = [*b"LIST", *b"cont", *b"page", *b"rclr", *b"rpen", *b"rott", *b"rdot", *b"rotl", *b"rota"];
/// The most UTF-16 units read of a layer's name; [`name`] keeps 256 of them.
const MAX_NAME_UNITS: usize = 4096;

// Instruction codes (R60).
const BEGIN_PAGE: i16 = 9;
const END_PAGE: i16 = 10;
const BEGIN_LAYER: i16 = 11;
const END_LAYER: i16 = 12;
const BEGIN_GROUP: i16 = 13;
const END_GROUP: i16 = 14;
const BEGIN_TEXT: i16 = 20;
const END_TEXT: i16 = 21;
const GLYPH_RUN: i16 = 65;
const ELLIPSE: i16 = 66;
const CURVE: i16 = 67;
const RECTANGLE: i16 = 68;
const IMAGE: i16 = 69;
const ADD_CLIP: i16 = 88;
const REMOVE_CLIP: i16 = 89;
const JUMP: i16 = 111;

/// Does `bytes` start as a CMX file: a RIFF or RIFX form of type `CMX1` (R53)?
pub(crate) fn is_cmx(bytes: &[u8]) -> bool {
    matches!(bytes.get(0..4), Some(b"RIFF" | b"RIFX")) && bytes.get(8..12) == Some(FORM.as_slice())
}

/// A chunk the reader uses: its id and the range of its body in the file.
struct Chunk {
    id: [u8; 4],
    start: usize,
    stop: usize,
    /// Only a recovery after stray bytes reads the chunk ([`inner_page`]): the header or a table
    /// is taken from it only when no other chunk of its id is read, and a page is kept only when it
    /// reads with objects and without damage in its instructions.
    recovered: bool,
}

impl Chunk {
    fn body<'a>(&self, bytes: &'a Cached) -> Option<&'a [u8]> {
        bytes.get(self.start..self.stop)
    }
}

/// The first chunk of id `id` that is not recovered, or else the first recovered one.
fn first_of<'c>(chunks: &'c [Chunk], id: &[u8; 4]) -> Option<&'c Chunk> {
    chunks.iter().find(|c| c.id == *id && !c.recovered).or_else(|| chunks.iter().find(|c| c.id == *id))
}

/// The tables that page instructions refer to by 1-based index (R55 to R59, R106).
#[derive(Default)]
struct Tables<'a> {
    colors: Vec<Option<Color>>,
    /// Outline widths in points.
    pens: Vec<Option<f64>>,
    /// Flags, and the caps and join.
    line_types: Vec<Option<(u8, u8)>>,
    dashes: Vec<Vec<u16>>,
    /// Line type, screen, color, arrowheads, pen and dashes.
    outlines: Vec<Option<[u16; 6]>>,
    /// The start and end arrowheads of each pair, 1-based in `heads`, 0 for none.
    arrowheads: Vec<(u16, u16)>,
    /// The field lists of the arrowheads, up to the last one that a pair names.
    heads: Vec<&'a [u8]>,
    /// The arrowheads decoded on first use, by their number; `None` for one that draws nothing,
    /// that can't be read or that the file does not hold.
    heads_read: RefCell<HashMap<u16, Option<Arc<Arrowhead>>>>,
    /// Missing entries are not reported as damage: a page is read only to judge its instructions
    /// ([`page_reads`]).
    quiet: bool,
    /// Points stay where the file's coordinates put them, also on a page centered on the
    /// drawing's bounds.
    uncentered: bool,
}

/// The drawing in `bytes` (R53 to R63). When the chunks that only a recovery after stray bytes
/// reads make the read stop at a limit, the file is read again without the recovery, with the
/// warning for limits.
pub(crate) fn drawing(bytes: &Cached, budget: &mut Budget) -> Result<Drawing, Error> {
    let fresh = budget.clone();
    match read_drawing(bytes, budget, true, false) {
        Err(Error::Limit(_)) => {
            *budget = fresh;
            let mut d = read_drawing(bytes, budget, false, false)?;
            push(&mut d.warnings, Warning::TooDeep);
            Ok(d)
        }
        read => read,
    }
}

/// The drawing of a vector pattern (R107), as [`drawing`] reads it but with one page, the first,
/// with its points where the file's own coordinates put them, from which the fill's record measures,
/// and without the second read: a `.cdr` file may hold many patterns, and what each takes of
/// `budget` stays taken.
pub(crate) fn pattern(bytes: &[u8], budget: &mut Budget) -> Result<Drawing, Error> {
    read_drawing(&Cached::new(bytes), budget, true, true)
}

/// The drawing as the reader reads it when it resumes after stray bytes only at the first chunk
/// id found, never at a page inside that chunk (R53).
#[cfg(any(test, feature = "synth"))]
pub(crate) fn drawing_without_recovery(bytes: &Cached, budget: &mut Budget) -> Result<Drawing, Error> {
    read_drawing(bytes, budget, false, false)
}

fn read_drawing(bytes: &Cached, budget: &mut Budget, recover: bool, pattern: bool) -> Result<Drawing, Error> {
    let head = bytes.get(0..HEAD).ok_or(Error::NotCmx)?;
    if !is_cmx(head) {
        return Err(Error::NotCmx);
    }
    if head.starts_with(b"RIFX") {
        return Err(Error::Unsupported("big-endian CMX files"));
    }
    let mut warn = Vec::new();
    let (chunks, too_deep) = chunks(bytes, budget, &mut warn, recover, pattern)?;
    let cont = match first_of(&chunks, b"cont").and_then(|c| c.body(bytes)) {
        Some(body) => body,
        None if too_deep.header => return Err(Error::Limit("header of a pattern")),
        None => return Err(Error::Damaged("CMX header")),
    };
    match cont.get(52) {
        Some(b'4') => {}
        Some(b'2') => return Err(Error::Unsupported("CMX files with 16-bit coordinates")),
        _ => return Err(Error::Damaged("CMX header")),
    }
    let meters = Rd::at(cont, 64).f64().filter(|m| *m > 0.0 && *m <= 1.0).unwrap_or(DEFAULT_UNIT);
    let unit = meters / 0.0254 * 72.0;
    let tables = Tables { uncentered: pattern, ..Tables::read(bytes, &chunks, unit, budget, &mut warn)? };
    // The pages read without the recovery go first, so that recovered pages spend only what the
    // limits leave after them; the pages keep the order of the file. A pattern shows its first page
    // alone, and of the ones after it only the chunks count toward the limits, not what they hold.
    let mut order: Vec<&Chunk> = chunks.iter().filter(|c| c.id == *b"page").collect();
    if !pattern {
        order.sort_by_key(|c| c.recovered);
    }
    let mut pages = Vec::new();
    for c in order {
        if pattern && !pages.is_empty() {
            break;
        }
        if pattern && too_deep.page.is_some_and(|at| at < c.start) {
            // The first page lies where a limit kept the reader from it, so this one is not the first.
            break;
        }
        let Some(body) = c.body(bytes) else { continue };
        if !c.recovered {
            pages.push((c.start, PageRead::new(&tables, unit, budget, &mut warn).read(body, c.start)?));
            continue;
        }
        // A recovered page is judged however much the recoveries spent. One that a limit stops,
        // or leaves without objects, is left out with the warning that says so; one the limits
        // cut short is read as far as they allow, as the other pages are. A pattern whose first page
        // is left out at a limit is not read: a later page is not the one its tiles show. That page
        // takes from the limits what it would take without the recovery.
        let read = match judgement(body, c.start, budget) {
            Ok((true, false, _)) => PageRead::new(&tables, unit, budget, &mut warn).read(body, c.start),
            Ok((_, false, true)) if pattern => {
                PageRead::new(&tables, unit, budget, &mut warn).read(body, c.start)?;
                return Err(Error::Limit("first page of a pattern"));
            }
            Ok((_, _, true)) => {
                push(&mut warn, Warning::TooDeep);
                continue;
            }
            _ => continue,
        };
        match read {
            Ok(page) => pages.push((c.start, page)),
            Err(Error::Limit(_)) if !pattern => push(&mut warn, Warning::TooDeep),
            Err(e) => return Err(e),
        }
    }
    // The page before the one a recovery stopped at may be the letters that hold it (R53): it is
    // the first page only when it draws something.
    if pattern && too_deep.page.is_some() && pages.iter().all(|(_, (page, _))| page.layers.is_empty()) {
        // The page takes from the limits what it would take without the recovery.
        if let Some((start, stop)) = too_deep.unjudged
            && let Some(body) = bytes.get(start..stop)
        {
            PageRead::new(&tables, unit, budget, &mut warn).read(body, start)?;
        }
        return Err(Error::Limit("first page of a pattern"));
    }
    pages.sort_by_key(|(start, _)| *start);
    let mut left_out = LeftOut::default();
    for (_, (_, on_page)) in &pages {
        left_out.add(on_page);
    }
    let pages = pages.into_iter().map(|(_, (page, _))| page).collect();
    Ok(Drawing { version: 0, page_size: None, open_curves_filled: None, pages, master: Vec::new(), guides: Vec::new(), warnings: warn, left_out })
}

/// What the lists past the depth limit hold of a pattern's drawing, and the page that a recovery
/// stopped at.
#[derive(Default)]
struct TooDeep {
    /// Where the first page starts, when no page that [`read_drawing`] takes comes before it: a
    /// page after it is not the first of the file.
    page: Option<usize>,
    /// The body that takes its share of the limits, when it lies within the depth limit and a limit of
    /// the read stopped a recovery ([`Stop::Limit`]).
    unjudged: Option<(usize, usize)>,
    /// A header (R54), when none comes before it.
    header: bool,
}

impl TooDeep {
    /// Takes the page that the last recovery of `probe` stopped at. While the first page of a
    /// `pattern` is sought (`seeking`), it is that page. In a file of its own, the limit warning
    /// tells of it.
    fn take_unjudged(&mut self, probe: &mut Probe, seeking: &mut bool, pattern: bool, warn: &mut Vec<Warning>) {
        let Some(page) = probe.page.take() else { return };
        if !pattern {
            push(warn, Warning::TooDeep);
        } else if *seeking {
            *seeking = false;
            self.page = Some(page.start);
            self.unjudged = page.charged;
        }
    }
}

/// What the recoveries of one read may still spend, and where one stopped.
struct Probe {
    /// The work left ([`PROBE_FLOOR`]).
    left: usize,
    /// What stopped the walk or the judgement at hand.
    stopped: Option<Stop>,
    /// The first page that a recovery could not decide on because a limit stopped it.
    page: Option<Unjudged>,
}

/// What stops a recovery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    /// The recoveries of the read have spent what they may ([`PROBE_FLOOR`]).
    Allowance,
    /// The read of a page met a limit of the file's read. The body is the one that takes from the
    /// limits what its read takes, when the page the recovery is about does not get to be read.
    Limit(Option<(usize, usize)>),
}

/// A page that a recovery could not decide on.
struct Unjudged {
    /// Where its body starts.
    start: usize,
    /// The body of [`Stop::Limit`], within the depth limit, past which no page is read.
    charged: Option<(usize, usize)>,
}

impl Probe {
    fn new(left: usize) -> Self {
        Probe { left, stopped: None, page: None }
    }

    /// Takes `work` from what is left. `None` when that does not cover it, which stops the recovery.
    fn spend(&mut self, work: usize) -> Option<()> {
        match self.left.checked_sub(work) {
            Some(left) => self.left = left,
            None => {
                self.stopped = Some(Stop::Allowance);
                return None;
            }
        }
        Some(())
    }
}

/// The chunks of the file in order, those inside `LIST` chunks in place (R53). With `recover`, the
/// reader may resume after stray bytes at a page inside the first chunk id found ([`inner_page`]).
/// For a `pattern`, also what lies past the depth limit: until the first page and a header are
/// found, the lists there are walked by the same rules, and their chunks count toward the limits.
/// A recovery that a limit stops gives the limit warning, or, for a `pattern`, the page it stopped at.
fn chunks(b: &Cached, budget: &mut Budget, warn: &mut Vec<Warning>, recover: bool, pattern: bool) -> Result<(Vec<Chunk>, TooDeep), Error> {
    let declared = b.u32_at(4).and_then(|n| (n as usize).checked_add(8)).unwrap_or(b.len());
    if declared > b.len() {
        // The file was cut short of the size its header gives.
        push(warn, Warning::Damaged);
    }
    let end = declared.min(b.len());
    let mut out = Vec::new();
    let mut too_deep = TooDeep::default();
    // Whether lists past the depth limit are walked for the first page, and for a header.
    let mut seeking = pattern;
    let mut seeking_header = pattern;
    // Where the chunks start that only a recovery reads ([`rejoins`]).
    let mut extra = BTreeSet::new();
    let mut probe = Probe::new(end.saturating_mul(4).max(PROBE_FLOOR));
    // (position, end, depth, recovered) of the lists still to walk; a list's children go before
    // the rest of the list that holds it.
    let mut stack = vec![(12usize, end, 0usize, false)];
    while let Some((mut pos, end, depth, in_recovered)) = stack.pop() {
        while pos.saturating_add(8) <= end {
            let Some(id) = b.four(pos) else { break };
            if !is_id(&id) {
                let resumed = resync(b, pos, end, depth, recover.then_some(&*budget), &mut probe);
                too_deep.take_unjudged(&mut probe, &mut seeking, pattern, warn);
                match resumed {
                    Some((next, damaged, found)) => {
                        if damaged {
                            push(warn, Warning::Damaged);
                        }
                        extra.extend(found);
                        pos = next;
                        continue;
                    }
                    None => {
                        push(warn, Warning::Damaged);
                        break;
                    }
                }
            }
            budget.take_chunk()?;
            let size = b.u32_at(pos + 4).map_or(0, |s| s as usize);
            let start = pos + 8;
            let stop = start.saturating_add(size);
            if stop > end {
                // Stray bytes that happen to start with four letters give a length past the list:
                // look for the next chunk id after them, and report the damage. A chunk the reader
                // uses is kept, cut at the end of the list, unless it is a page that holds a page
                // the reader resumes at.
                push(warn, Warning::Damaged);
                let resume = if !READ_IDS.contains(&id) {
                    resync(b, pos, end, depth, recover.then_some(&*budget), &mut probe).map(|(next, _, found)| (next, found))
                } else if recover && id == *b"page" {
                    inner_page(b, pos, end, depth, budget, &mut probe)
                } else {
                    None
                };
                too_deep.take_unjudged(&mut probe, &mut seeking, pattern, warn);
                if let Some((next, found)) = resume {
                    extra.extend(found);
                    pos = next;
                    continue;
                }
            }
            let stop = stop.min(end);
            let next = stop.saturating_add(size & 1);
            let recovered = in_recovered || extra.contains(&pos);
            if id == LIST {
                if depth >= budget.limits.depth {
                    push(warn, Warning::TooDeep);
                    if !seeking && !seeking_header {
                        pos = next;
                        continue;
                    }
                }
                stack.push((next, end, depth, in_recovered));
                stack.push((start + 4, stop, depth + 1, recovered));
                break;
            }
            let page = id == *b"page";
            let header = id == *b"cont";
            if depth > budget.limits.depth {
                // Nothing here is read; only whether a page or a header lies here matters.
                if page && seeking {
                    seeking = false;
                    too_deep.page = Some(start);
                }
                if header && seeking_header {
                    seeking_header = false;
                    too_deep.header = true;
                }
                if !seeking && !seeking_header {
                    break;
                }
                pos = next;
                continue;
            }
            if READ_IDS.contains(&id) || id == *b"rarw" {
                let chunk = Chunk { id, start, stop, recovered };
                // A recovered page that would be passed over is not the first one ([`read_drawing`]).
                if page && seeking {
                    seeking = recovered
                        && !chunk.body(b).is_some_and(|body| matches!(judgement(body, start, budget), Ok((true, false, _) | (_, false, true))));
                }
                seeking_header &= !header;
                out.push(chunk);
            }
            pos = next;
        }
    }
    Ok((out, too_deep))
}

/// Is `t` a chunk id: an ASCII letter, then three ASCII letters, digits or spaces (R53)?
fn is_id(t: &[u8]) -> bool {
    matches!(t, [first, rest @ ..] if t.len() == 4 && first.is_ascii_alphabetic() && rest.iter().all(|c| c.is_ascii_alphanumeric() || *c == b' '))
}

/// The chunk id at `p`, when the four bytes there read as one.
fn id_at(b: &Cached, p: usize) -> Option<[u8; 4]> {
    b.four(p).filter(|id| is_id(id))
}

/// Where the body of the chunk at `p` ends by its length, before its pad byte.
fn chunk_stop(b: &Cached, p: usize) -> Option<usize> {
    b.u32_at(p + 4).and_then(|s| (p + 8).checked_add(s as usize))
}

/// The first chunk id after `pos`, at an even distance of 2 to [`RESYNC`] bytes, that names a
/// chunk the reader uses or another chunk whose length keeps it inside the list that ends at `end`
/// (R53).
fn first_chunk(b: &Cached, pos: usize, end: usize) -> Option<usize> {
    let fits = |p: usize| chunk_stop(b, p).is_some_and(|stop| stop <= end);
    let chunk_at = |p: usize| id_at(b, p).is_some_and(|id| READ_IDS.contains(&id) || fits(p));
    (pos + 2..=pos.saturating_add(RESYNC).min(end.saturating_sub(8))).step_by(2).find(|&p| chunk_at(p))
}

/// Where the next chunk after stray bytes at `pos` lies, whether the bytes passed over are
/// reported as damage, and where the chunks start that only the recovery reads (R53). It is
/// [`first_chunk`], or, with `judge` (the read's budget), a page inside that chunk ([`inner_page`]),
/// found with the work that `probe` has left ([`PROBE_FLOOR`]). The flag is set when the reader resumes at an
/// inner page, or at a chunk it passes over that is not followed by another chunk id or by the end
/// of the list. `depth` is how many lists hold the one that ends at `end`.
fn resync(b: &Cached, pos: usize, end: usize, depth: usize, judge: Option<&Budget>, probe: &mut Probe) -> Option<(usize, bool, Vec<usize>)> {
    let p = first_chunk(b, pos, end)?;
    if let Some((k, found)) = judge.and_then(|budget| inner_page(b, p, end, depth, budget, probe)) {
        return Some((k, true, found));
    }
    let known = id_at(b, p).is_some_and(|id| READ_IDS.contains(&id));
    let followed = chunk_stop(b, p).filter(|stop| *stop <= end).is_some_and(|stop| {
        let n = stop.saturating_add((stop - p - 8) & 1);
        n >= end || (n.saturating_add(8) <= end && id_at(b, n).is_some())
    });
    Some((p, !known && !followed, Vec::new()))
}

/// A page the reader resumes at instead of the chunk at `p`, the first chunk id after stray bytes
/// or letters spelling `page` whose length runs past the list (R53). It is a page id at an even
/// distance of 8 to [`RESYNC`] bytes after `p`, inside the body of that chunk, whose length is not
/// 0, keeps it inside the list and, when the chunk at `p` ends inside the list, reaches the end of
/// that chunk. A `LIST`, the header and the tables at `p` are always kept. Walking on from `p` and
/// from the page by the reader's rule without this recovery must meet ([`rejoins`]). The first page
/// that meets is taken, with the chunks only the walk from it reads. The walks and the pages judged
/// spend what `probe` has left ([`PROBE_FLOOR`]); when it runs out, no page is taken. The first page
/// that it does not cover, or whose check stops at a limit of the read, is noted in [`Probe::page`].
/// `depth` is how many lists hold the one that ends at `end`.
fn inner_page(b: &Cached, p: usize, end: usize, depth: usize, budget: &Budget, probe: &mut Probe) -> Option<(usize, Vec<usize>)> {
    let id = id_at(b, p)?;
    if READ_IDS.contains(&id) && id != *b"page" {
        return None;
    }
    let stop = chunk_stop(b, p).filter(|stop| *stop <= end);
    let body_end = stop.unwrap_or(end);
    // The chunk at `k` ends, with its pad byte, at or past the end of the chunk at `p`.
    let reaches =
        |k: usize| chunk_stop(b, k).is_some_and(|s| s > k + 8 && s <= end && stop.is_none_or(|stop| s.saturating_add((s - k - 8) & 1) >= stop));
    let mut found = (p + 8..=p.saturating_add(RESYNC).min(end.saturating_sub(8)))
        .step_by(2)
        .filter(|&k| k < body_end && id_at(b, k) == Some(*b"page") && reaches(k))
        .peekable();
    let nearest = *found.peek()?;
    let lists = budget.limits.depth.saturating_sub(depth);
    let note = |probe: &mut Probe, k: usize| {
        if let Some(by) = probe.stopped.take() {
            let charged = match by {
                Stop::Limit(body) if depth <= budget.limits.depth => body,
                _ => None,
            };
            probe.page.get_or_insert(Unjudged { start: k + 8, charged });
        }
    };
    let Some(first) = walk(b, p, end, lists, probe) else {
        note(probe, nearest);
        return None;
    };
    found.find_map(|k| {
        let extra = walk(b, k, end, lists, probe).and_then(|alt| rejoins(b, &first, &alt, budget, probe));
        if extra.is_none() {
            note(probe, k);
        }
        extra.map(|extra| (k, extra))
    })
}

/// Positions a walk through a list passes and the chunks it reads, for at most [`LOOKAHEAD`]
/// steps.
struct Walk {
    /// Where the walk starts, and its place after each step: the position, and for each `LIST`
    /// chunk it is inside, where that list's body ends and where the reader goes on after it.
    at: Vec<(usize, Vec<(usize, usize)>)>,
    /// Where each chunk the walk read starts, and where its body ends, cut at the end of the list
    /// that holds it; a `LIST` chunk it enters counts by the chunks inside.
    read: Vec<(usize, usize)>,
    /// The walk left the list it started in: at its end, or at stray bytes with no chunk id after
    /// them, where [`chunks`] stops reading that list too.
    ended: bool,
}

/// Walk the list that ends at `end` from `from` as [`chunks`] does without recovery, entering at
/// most `lists` nested `LIST` chunks as it does, and spending [`STEP_COST`] of `probe` for each step;
/// `None` when that runs out first.
fn walk(b: &Cached, from: usize, end: usize, lists: usize, probe: &mut Probe) -> Option<Walk> {
    let mut w = Walk { at: vec![(from, Vec::new())], read: Vec::new(), ended: false };
    let mut pos = from;
    let mut inside: Vec<(usize, usize)> = Vec::new();
    for _ in 0..LOOKAHEAD {
        probe.spend(STEP_COST)?;
        let list_end = inside.last().map_or(end, |&(stop, _)| stop);
        match step(b, pos, list_end) {
            Some((next, Some(chunk))) if id_at(b, chunk) == Some(LIST) && inside.len() < lists => {
                // [`chunks`] reads the list's children before the rest of the list that holds it.
                let stop = chunk_stop(b, chunk).map_or(list_end, |stop| stop.min(list_end));
                inside.push((stop, next));
                pos = chunk + 12;
            }
            Some((next, chunk)) => {
                w.read.extend(chunk.map(|c| (c, chunk_stop(b, c).map_or(list_end, |stop| stop.min(list_end)))));
                pos = next;
            }
            None => match inside.pop() {
                Some((_, after)) => pos = after,
                None => {
                    w.ended = true;
                    break;
                }
            },
        }
        w.at.push((pos, inside.clone()));
    }
    Some(w)
}

/// One step of [`chunks`] without recovery at `pos`: the position after it, and where the chunk
/// it read starts when it read one; `None` when the walk ends there.
fn step(b: &Cached, pos: usize, end: usize) -> Option<(usize, Option<usize>)> {
    if pos.saturating_add(8) > end {
        return None;
    }
    let id = b.four(pos)?;
    if !is_id(&id) {
        return first_chunk(b, pos, end).map(|next| (next, None));
    }
    let size = b.u32_at(pos + 4).map_or(0, |s| s as usize);
    let stop = (pos + 8).saturating_add(size);
    if stop > end
        && !READ_IDS.contains(&id)
        && let Some(next) = first_chunk(b, pos, end)
    {
        return Some((next, None));
    }
    Some((stop.min(end).saturating_add(size & 1), Some(pos)))
}

/// Where the chunks start that the walk from an inner page `alt` reads and the walk from the first
/// chunk id `first` does not read with the same body, when the two walks meet at a place both pass (a position inside the
/// same lists) or both end, and `alt` reads at least what `first` reads until then (R53). The page
/// `alt` starts at reads with objects and without damage in its instructions. Each chunk the reader
/// uses that `first` reads before that point, `alt` reads too, with the same body, unless it is a
/// page that reads without objects. The pages judged spend `probe`; when it runs out, or when the
/// read of a page judged stops, the walks do not meet. A limit that leaves it open whether `alt` may
/// be taken stops the recovery ([`Probe::stopped`]).
fn rejoins(b: &Cached, first: &Walk, alt: &Walk, budget: &Budget, probe: &mut Probe) -> Option<Vec<usize>> {
    let meet = first.at.iter().find(|q| alt.at.contains(q)).map(|(q, _)| *q).or((first.ended && alt.ended).then_some(usize::MAX))?;
    let uses = |q: usize| q < meet && id_at(b, q).is_some_and(|id| READ_IDS.contains(&id));
    let used = |w: &Walk| -> Vec<(usize, usize)> { w.read.iter().copied().filter(|&(q, _)| uses(q)).collect() };
    let (kept, taken) = (used(first), used(alt));
    // Checked before a page is judged: a limit that stops the judgement says nothing about a page
    // that would not be taken.
    if kept.iter().any(|q| !taken.contains(q) && id_at(b, q.0) != Some(*b"page")) {
        return None;
    }
    let (start, stop) = *alt.read.first()?;
    match page_reads(b, start, stop, budget, probe)? {
        (true, false, _) => {}
        (false, false, true) => {
            probe.stopped = Some(Stop::Limit(Some((start + 8, stop))));
            return None;
        }
        // Damage decides against the page, whatever a limit left out of it.
        _ => return None,
    }
    for &(q, stop) in kept.iter().filter(|q| !taken.contains(q)) {
        // A page that reads without objects is the only chunk that the walk from `alt` may leave out,
        // or read with a body cut shorter by a list.
        match page_reads(b, q, stop, budget, probe)? {
            (true, ..) => return None,
            (false, _, true) => {
                // The objects may be what the limit left out. Without the recovery the reader goes on
                // from `first`, and its first page takes from the limits. One before the page of `alt`
                // is read anyway.
                let page = kept.iter().find(|&&(p, _)| id_at(b, p) == Some(*b"page")).filter(|&&(p, _)| p > start);
                probe.stopped = Some(Stop::Limit(page.map(|&(p, stop)| (p + 8, stop))));
                return None;
            }
            (false, _, false) => {}
        }
    }
    Some(taken.into_iter().filter(|q| !kept.contains(q)).map(|(q, _)| q).collect())
}

/// What [`judgement`] says of the page chunk at `at`; `None` when `probe` does not cover its body or
/// the read fails.
fn page_reads(b: &Cached, at: usize, end: usize, budget: &Budget, probe: &mut Probe) -> Option<(bool, bool, bool)> {
    let start = at + 8;
    let stop = chunk_stop(b, at).map_or(end, |stop| stop.min(end));
    probe.spend(stop.saturating_sub(start))?;
    let Some(body) = b.get(start..stop) else { return Some((false, true, false)) };
    judgement(body, start, budget).ok()
}

/// Whether the page has objects, damaged instructions or omissions due to limits. Use empty
/// tables without warnings for missing entries, and a copy of the budget. A page whose read a limit
/// stops counts as one without objects, with the damage met before the limit.
fn judgement(body: &[u8], start: usize, budget: &Budget) -> Result<(bool, bool, bool), Error> {
    let tables = Tables { quiet: true, ..Tables::default() };
    let mut scratch = budget.clone();
    let mut warn = Vec::new();
    let (objects, stopped) = match PageRead::new(&tables, 1.0, &mut scratch, &mut warn).read(body, start) {
        Ok((page, _)) => (!page.layers.is_empty(), false),
        Err(Error::Limit(_)) => (false, true),
        Err(e) => return Err(e),
    };
    Ok((objects, warn.contains(&Warning::Damaged), stopped || warn.contains(&Warning::TooDeep)))
}

/// The end of the field list at `pos` of `b`: after its 0xff, or the end of `b` when a field runs
/// past it (R55).
fn list_end(b: &[u8], mut pos: usize) -> usize {
    while let Some(&tag) = b.get(pos) {
        if tag == 0xff {
            return pos + 1;
        }
        match Rd::at(b, pos + 1).u16().map(usize::from).filter(|n| *n >= 3) {
            Some(n) if pos + n <= b.len() => pos += n,
            _ => break,
        }
    }
    b.len()
}

/// The data of field `tag` in the field list `b` (R55).
fn field(b: &[u8], tag: u8) -> Option<&[u8]> {
    let mut pos = 0;
    while let Some(&t) = b.get(pos) {
        if t == 0xff {
            return None;
        }
        let n = usize::from(Rd::at(b, pos + 1).u16()?);
        let data = b.get(pos + 3..pos.checked_add(n)?).filter(|_| n >= 3)?;
        if t == tag {
            return Some(data);
        }
        pos += n;
    }
    None
}

/// The field lists of a table: a u16 count, then that many lists (R55). Each entry counts toward
/// the chunk limit.
fn entries<'a>(d: &'a [u8], budget: &mut Budget) -> Result<Vec<&'a [u8]>, Error> {
    let count = Rd::new(d).u16().map_or(0, usize::from);
    let mut out = Vec::new();
    let mut pos = 2;
    for _ in 0..count {
        if pos >= d.len() {
            break;
        }
        budget.take_chunk()?;
        let end = list_end(d, pos);
        out.push(d.get(pos..end).unwrap_or_default());
        pos = end;
    }
    Ok(out)
}

/// The first `most` arrowheads of the `rarw` chunk `d`, which are field lists one after the other
/// without a count (R106). Each counts toward the chunk limit.
fn head_entries<'a>(mut d: &'a [u8], most: usize, budget: &mut Budget) -> Result<Vec<&'a [u8]>, Error> {
    let mut out = Vec::new();
    while out.len() < most && !d.is_empty() {
        budget.take_chunk()?;
        let (entry, rest) = d.split_at(list_end(d, 0));
        out.push(entry);
        d = rest;
    }
    Ok(out)
}

impl<'a> Tables<'a> {
    /// The first chunk of each table; a table that is missing is empty.
    fn read(bytes: &'a Cached, chunks: &[Chunk], unit: f64, budget: &mut Budget, warn: &mut Vec<Warning>) -> Result<Tables<'a>, Error> {
        let first = |id: &[u8; 4]| first_of(chunks, id).and_then(|c| c.body(bytes)).unwrap_or_default();
        // A color record of field 10 holds a property list as a `.cdr` fill does (R56).
        let record = layout::for_version(1300);
        let mut t = Tables::default();
        for e in entries(first(b"rclr"), budget)? {
            t.colors.push(color(e, record.as_ref(), warn));
        }
        for e in entries(first(b"rpen"), budget)? {
            t.pens.push(field(e, 1).and_then(|f| Rd::new(f).u32()).map(|w| f64::from(w) * unit));
        }
        for e in entries(first(b"rott"), budget)? {
            t.line_types.push(field(e, 1).and_then(|f| Some((*f.first()?, f.get(1).copied().unwrap_or(0)))));
        }
        for e in entries(first(b"rdot"), budget)? {
            let mut r = Rd::new(field(e, 1).unwrap_or_default());
            let n = r.u16().map_or(0, usize::from);
            let mut pattern: Vec<u16> = (0..n).map_while(|_| r.u16()).collect();
            // A pattern of zero lengths draws as a solid line, as in a `.cdr` outline (R48).
            if pattern.iter().all(|x| *x == 0) {
                pattern.clear();
            }
            t.dashes.push(pattern);
        }
        for e in entries(first(b"rotl"), budget)? {
            t.outlines.push(field(e, 1).and_then(|f| {
                let mut r = Rd::new(f);
                Some([r.u16()?, r.u16()?, r.u16()?, r.u16()?, r.u16()?, r.u16()?])
            }));
        }
        // Arrowhead pairs are plain u16 pairs after the count, not field lists (R59).
        let mut r = Rd::new(first(b"rota"));
        let n = r.u16().map_or(0, usize::from);
        for _ in 0..n {
            let Some(pair) = r.u16().zip(r.u16()) else { break };
            budget.take_chunk()?;
            t.arrowheads.push(pair);
        }
        let named = t.arrowheads.iter().map(|(start, end)| usize::from(*start.max(end))).max().unwrap_or(0);
        if named > 0 {
            t.heads = head_entries(first(b"rarw"), named, budget)?;
        }
        Ok(t)
    }

    /// The arrowheads of `rota` entry `index`; 0 is none (R59).
    fn pair(&self, index: u16, budget: &mut Budget, warn: &mut Vec<Warning>) -> Arrowheads {
        let Some(at) = usize::from(index).checked_sub(1) else { return Arrowheads::default() };
        let Some(&(start, end)) = self.arrowheads.get(at) else {
            push(warn, Warning::Damaged);
            return Arrowheads::default();
        };
        Arrowheads { start: self.head(start, budget, warn), end: self.head(end, budget, warn) }
    }

    /// Arrowhead `number` (1-based; 0 is none), decoded once however many shapes show it. One that
    /// the file does not hold or that can't be read is left out, with a warning.
    fn head(&self, number: u16, budget: &mut Budget, warn: &mut Vec<Warning>) -> Option<Arc<Arrowhead>> {
        let at = usize::from(number).checked_sub(1)?;
        let known = self.heads_read.borrow().get(&number).cloned();
        if let Some(read) = known {
            return read;
        }
        let entry = self.heads.get(at).map(|e| field(e, 1).ok_or(Fault::Damaged).and_then(|f| cmx_head(f, budget)));
        let read = match entry {
            Some(Ok(head)) => head.map(Arc::new),
            Some(Err(Fault::Limit)) => {
                push(warn, Warning::TooDeep);
                None
            }
            Some(Err(_)) => {
                push(warn, Warning::Damaged);
                None
            }
            None => {
                push(warn, Warning::Arrowheads);
                None
            }
        };
        self.heads_read.borrow_mut().insert(number, read.clone());
        read
    }

    /// Entry `index` (1-based) of `list`, or `None` with a warning when there is none.
    fn get<T: Clone>(&self, list: &[Option<T>], index: u16, warn: &mut Vec<Warning>) -> Option<T> {
        let found = usize::from(index).checked_sub(1).and_then(|i| list.get(i)).cloned().flatten();
        if found.is_none() && !self.quiet {
            push(warn, Warning::Damaged);
        }
        found
    }

    fn color(&self, index: u16, warn: &mut Vec<Warning>) -> Color {
        self.get(&self.colors, index, warn).unwrap_or(Color::Rgb([0.0; 3]))
    }

    /// The outline of `rotl` entry `index` and the arrowhead pair it names, or `None` when its line
    /// type draws none (R57, R58).
    fn outline(&self, index: u16, budget: &mut Budget, warn: &mut Vec<Warning>) -> Option<(Outline, u16)> {
        let [line, _screen, color, arrows, pen, dash] = self.get(&self.outlines, index, warn)?;
        let (flags, caps_join) = self.get(&self.line_types, line, warn).unwrap_or((2, 0));
        if flags & 1 != 0 {
            return None;
        }
        let width = self.get(&self.pens, pen, warn).unwrap_or(0.0);
        let mut dashes = Vec::new();
        if flags & 4 != 0 {
            let stored = usize::from(dash).checked_sub(1).and_then(|i| self.dashes.get(i));
            match stored {
                Some(d) if d.is_empty() => {}
                Some(d) if budget.take_dashes(d.len()) => dashes = d.iter().map(|x| f64::from(*x)).collect(),
                Some(_) => push(warn, Warning::TooDeep),
                None => push(warn, Warning::Damaged),
            }
        }
        let outline = Outline {
            width,
            color: self.color(color, warn),
            cap: match caps_join & 0x0f {
                1 => Cap::Round,
                2 => Cap::Square,
                _ => Cap::Butt,
            },
            join: match caps_join >> 4 {
                1 => Join::Round,
                2 => Join::Bevel,
                _ => Join::Miter,
            },
            dashes,
            behind_fill: flags & 8 != 0,
            scale_with: flags & 16 != 0,
        };
        Some((outline, arrows))
    }
}

/// A color entry (R56): the property list of field 10 when there is one, else the model and
/// palette bytes of field 1 and the values of field 2. Colors in other models read as black with a
/// warning.
fn color(e: &[u8], record: Option<&Profile>, warn: &mut Vec<Warning>) -> Option<Color> {
    if let (Some(f), Some(p)) = (field(e, 10), record) {
        let mut r = Rd::new(f);
        let len = r.u32()? as usize;
        return property_color(r.bytes(len.min(r.left()))?, p, warn);
    }
    let model = *field(e, 1)?.first()?;
    let v = field(e, 2)?;
    let byte = |i: usize| v.get(i).map(|b| f32::from(*b));
    let pct = |i: usize| byte(i).map(|x| (x / 100.0).clamp(0.0, 1.0));
    let full = |i: usize| byte(i).map(|x| x / 255.0);
    Some(match model {
        2 => Color::Cmyk([pct(0)?, pct(1)?, pct(2)?, pct(3)?]),
        3 => Color::Cmyk([full(0)?, full(1)?, full(2)?, full(3)?]),
        4 => Color::Cmyk([full(0)?, full(1)?, full(2)?, 0.0]),
        5 => Color::Rgb([full(0)?, full(1)?, full(2)?]),
        9 => Color::Gray(1.0 - full(0)?),
        _ => {
            push(warn, Warning::UnknownColors);
            Color::Rgb([0.0; 3])
        }
    })
}

/// The objects of one layer while it is read: the layer's own list, then one list for each group
/// left open.
struct LayerRead {
    name: String,
    lists: Vec<Vec<Object>>,
}

impl LayerRead {
    /// The layer, its open groups closed. Lists are drawn back to front (R60), and the model holds
    /// them front to back.
    fn finish(mut self) -> Layer {
        while self.lists.len() > 1 {
            close_group(&mut self.lists);
        }
        let mut objects = self.lists.pop().unwrap_or_default();
        objects.reverse();
        Layer { name: self.name, kind: LayerKind::Drawing, flags: Default::default(), objects, guides: Vec::new() }
    }
}

/// Close the innermost open group of `lists` into the one that holds it.
fn close_group(lists: &mut Vec<Vec<Object>>) {
    if lists.len() < 2 {
        return;
    }
    let mut objects = lists.pop().unwrap_or_default();
    objects.reverse();
    if let Some(top) = lists.last_mut() {
        top.push(Object::Group { objects, flags: Default::default() });
    }
}

/// The reading of one page chunk.
struct PageRead<'t, 'b> {
    tables: &'t Tables<'t>,
    unit: f64,
    budget: &'b mut Budget,
    warn: &'b mut Vec<Warning>,
    size: Option<(f64, f64)>,
    /// The page's center in the file's coordinates when the page takes its size from the
    /// drawing's bounds; points are moved by it so the art lies on the page.
    center: (f64, f64),
    layers: Vec<Layer>,
    open: Option<LayerRead>,
    /// Groups nested past the depth limit that are still open; their content is left out.
    skipped: usize,
    /// The objects of the page left out, counted.
    left_out: LeftOut,
}

impl<'t, 'b> PageRead<'t, 'b> {
    fn new(tables: &'t Tables<'t>, unit: f64, budget: &'b mut Budget, warn: &'b mut Vec<Warning>) -> Self {
        PageRead {
            tables,
            unit,
            budget,
            warn,
            size: None,
            center: (0.0, 0.0),
            layers: Vec::new(),
            open: None,
            skipped: 0,
            left_out: LeftOut::default(),
        }
    }

    /// The instructions of a page chunk: a u16 size counting the whole instruction and an i16 code,
    /// or 0xFFFF, a u32 size and the code; then the code's field lists (R60). The page comes with
    /// the objects it left out.
    fn read(mut self, d: &[u8], start: usize) -> Result<(Page, LeftOut), Error> {
        let mut pos = 0usize;
        while pos.saturating_add(4) <= d.len() {
            self.budget.take_chunk()?;
            let mut r = Rd::at(d, pos);
            let (size, code, head) = match r.u16() {
                Some(0xFFFF) => match (r.u32(), r.i16()) {
                    (Some(size), Some(code)) => (size as usize, code, 8),
                    _ => break,
                },
                Some(size) => match r.i16() {
                    Some(code) => (usize::from(size), code, 4),
                    None => break,
                },
                None => break,
            };
            if size < head {
                push(self.warn, Warning::Damaged);
                break;
            }
            let end = pos.saturating_add(size);
            if end > d.len() {
                push(self.warn, Warning::Damaged);
            }
            let body = d.get(pos + head..end.min(d.len())).unwrap_or_default();
            if code == JUMP {
                // Field 1 is the file offset the instructions go on from; the bytes passed over
                // hold the page's images (R60).
                let target = field(body, 1).and_then(|f| Rd::new(f).u32()).and_then(|t| (t as usize).checked_sub(start));
                pos = target.filter(|t| *t >= end && *t <= d.len()).unwrap_or(end);
                if pos > end {
                    push(self.warn, Warning::UnsupportedObjects);
                }
                continue;
            }
            self.instruction(code, body);
            pos = end;
        }
        if pos < d.len() {
            // An instruction whose head runs past the page was not read.
            push(self.warn, Warning::Damaged);
        }
        self.close_layer();
        // A layer that holds nothing (the special layers every sample file lists empty) is left
        // out. The file lists layers back to front.
        let mut layers = self.layers;
        layers.retain(|l| !l.objects.is_empty());
        layers.reverse();
        Ok((Page { size: self.size, layers }, self.left_out))
    }

    fn instruction(&mut self, code: i16, body: &[u8]) {
        match code {
            BEGIN_PAGE => {
                // Field 4: the page's width and height (R61).
                let mut r = Rd::new(field(body, 4).unwrap_or_default());
                if let (Some(w), Some(h)) = (r.u32(), r.u32()) {
                    let (w, h) = (f64::from(w) * self.unit, f64::from(h) * self.unit);
                    self.size = (w > 0.0 && h > 0.0).then_some((w, h));
                }
                if self.size.is_none() {
                    self.size_from_bounds(field(body, 1).unwrap_or_default());
                }
            }
            BEGIN_LAYER => {
                self.close_layer();
                // A layer without a name is left unnamed, as in a `.cdr` drawing.
                let name = self.layer_name(body).unwrap_or_default();
                self.open = Some(LayerRead { name, lists: vec![Vec::new()] });
            }
            END_LAYER => self.close_layer(),
            BEGIN_GROUP => {
                let open = self.layer().lists.len();
                if self.skipped > 0 || open > self.budget.limits.depth {
                    self.skipped += 1;
                    push(self.warn, Warning::TooDeep);
                } else if self.budget.take_object() {
                    self.layer().lists.push(Vec::new());
                } else {
                    // Past the object limit the group's content joins the group that holds it.
                    self.skipped += 1;
                    push(self.warn, Warning::TooDeep);
                }
            }
            END_GROUP => {
                if self.skipped > 0 {
                    self.skipped -= 1;
                } else {
                    close_group(&mut self.layer().lists);
                }
            }
            CURVE if self.skipped == 0 => {
                if let Some(shape) = self.curve(body) {
                    if self.budget.take_object() {
                        if let Some(list) = self.layer().lists.last_mut() {
                            list.push(Object::Shape(Box::new(shape)));
                        }
                    } else {
                        push(self.warn, Warning::TooDeep);
                    }
                }
            }
            BEGIN_TEXT | GLYPH_RUN | ELLIPSE | RECTANGLE | IMAGE | ADD_CLIP => {
                push(self.warn, Warning::UnsupportedObjects);
                // A text object counts once, at its start; its drawn characters and clipping
                // paths are not objects. Objects in groups past the limits are not counted.
                if self.skipped == 0 {
                    match code {
                        BEGIN_TEXT => self.left_out.text += 1,
                        IMAGE => self.left_out.bitmaps += 1,
                        ELLIPSE | RECTANGLE => self.left_out.other += 1,
                        _ => {}
                    }
                }
            }
            // These and the other codes (text styles and characters, color contexts) draw nothing
            // on their own.
            END_PAGE | END_TEXT | REMOVE_CLIP => {}
            _ => {}
        }
    }

    /// A page without a size of its own is sized to the drawing's bounds in field 1 (R61): a u16
    /// page number, a u32 of flags, then the left, top, right and bottom edges as i32 in
    /// coordinate units. The page is centered on those bounds.
    fn size_from_bounds(&mut self, f: &[u8]) {
        let mut r = Rd::new(f);
        if r.u16().is_none() || r.u32().is_none() {
            return;
        }
        let (Some(l), Some(t), Some(rt), Some(b)) = (r.i32(), r.i32(), r.i32(), r.i32()) else {
            return;
        };
        let (l, t, rt, b) = (f64::from(l) * self.unit, f64::from(t) * self.unit, f64::from(rt) * self.unit, f64::from(b) * self.unit);
        let (w, h) = ((rt - l).abs(), (t - b).abs());
        if w > 0.0 && h > 0.0 {
            self.size = Some((w, h));
            if !self.tables.uncentered {
                self.center = ((l + rt) / 2.0, (t + b) / 2.0);
            }
        }
    }

    /// The open layer, or a new unnamed one when objects come before any layer begins.
    fn layer(&mut self) -> &mut LayerRead {
        self.open.get_or_insert_with(|| LayerRead { name: String::new(), lists: vec![Vec::new()] })
    }

    fn close_layer(&mut self) {
        self.skipped = 0;
        if let Some(l) = self.open.take() {
            self.layers.push(l.finish());
        }
    }

    /// A layer's name: field 4 as a u32 count and UTF-16 units, else field 1 from byte 12 as a
    /// u16 count and 8-bit characters (R62).
    fn layer_name(&mut self, body: &[u8]) -> Option<String> {
        // A field 4 that can't be read leaves the name to field 1.
        let wide = field(body, 4).and_then(|f| {
            let mut r = Rd::new(f);
            let n = (r.u32()? as usize).min(MAX_NAME_UNITS).min(r.left() / 2);
            Some((r.bytes(n * 2)?, layout::for_version(1200)?))
        });
        if let Some((units, l)) = wide {
            let s = name(units, &l, self.warn);
            if !s.trim().is_empty() {
                return Some(s);
            }
        }
        let mut r = Rd::at(field(body, 1)?, 12);
        let n = usize::from(r.u16()?).min(r.left());
        let s = name(r.bytes(n)?, &layout::for_version(1100)?, self.warn);
        (!s.trim().is_empty()).then_some(s)
    }

    /// A curve (R62): field 1 its rendering attributes, field 2 a u16 point count, the points (i32
    /// x and y) and one type byte for each. Points are from the page's center, y up.
    fn curve(&mut self, body: &[u8]) -> Option<Shape> {
        let mut r = Rd::new(field(body, 2).unwrap_or_default());
        let Some(count) = r.u16().map(usize::from) else {
            // A curve without its points is lost.
            push(self.warn, Warning::Damaged);
            return None;
        };
        // `stored` points are read, so the type bytes are found after all of them, and the first
        // `n`, those that have a type byte, are kept. When the field holds every point, a short
        // field has lost type bytes. When it holds whole points and their types for fewer points,
        // the count is too large. Otherwise the field lost points, and its type bytes can't be
        // found: the curve is lost.
        let left = r.left();
        let (stored, n) = match count.checked_mul(8).filter(|c| *c <= left) {
            Some(c) => (count, count.min(left - c)),
            None if left.is_multiple_of(9) => (left / 9, left / 9),
            None => {
                push(self.warn, Warning::Damaged);
                return None;
            }
        };
        if n < count {
            push(self.warn, Warning::Damaged);
        }
        if !self.budget.take_coordinates(stored) {
            push(self.warn, Warning::TooDeep);
            return None;
        }
        let mut points = Vec::with_capacity(stored);
        for _ in 0..stored {
            let (x, y) = (f64::from(r.i32()?) * self.unit, f64::from(r.i32()?) * self.unit);
            points.push(Pt { x: x - self.center.0, y: y - self.center.1 });
        }
        points.truncate(n);
        let path = path_of(&points, r.bytes(n)?);
        if path.subpaths.is_empty() {
            return None;
        }
        let (fill, outline) = self.attributes(field(body, 1).unwrap_or_default());
        let geometry = Geometry::Path(path);
        let arrowheads = match &outline {
            Some((_, pair)) if has_ends(&geometry) => self.tables.pair(*pair, self.budget, self.warn),
            _ => Arrowheads::default(),
        };
        Some(Shape { arrowheads, ..Shape::new(geometry, Matrix::IDENTITY, fill, outline.map(|(o, _)| o)) })
    }

    /// Rendering attributes (R63): a mask (1 fill, 2 outline, 4 lens), then a field list for the
    /// fill and one for the outline when the mask names them. The outline comes with the arrowhead
    /// pair it names.
    fn attributes(&mut self, a: &[u8]) -> (Option<Color>, Option<(Outline, u16)>) {
        let Some(&mask) = a.first() else { return (None, None) };
        let mut pos = 1;
        let mut fill = None;
        if mask & 1 != 0 {
            let end = list_end(a, pos);
            let list = a.get(pos..end).unwrap_or_default();
            pos = end;
            // Field 1: the fill type (u16), then its own field list; type 1, uniform, names its
            // color in field 1.
            let v = field(list, 1).unwrap_or_default();
            match Rd::new(v).u16() {
                Some(0) | None => {}
                Some(1) => {
                    let index = field(v.get(2..).unwrap_or_default(), 1).and_then(|c| Rd::new(c).u16());
                    fill = Some(match index {
                        Some(i) => self.tables.color(i, self.warn),
                        None => {
                            push(self.warn, Warning::Damaged);
                            Color::Rgb([0.0; 3])
                        }
                    });
                }
                Some(_) => push(self.warn, Warning::UnsupportedFills),
            }
        }
        let mut outline = None;
        if mask & 2 != 0 {
            let list = a.get(pos..list_end(a, pos)).unwrap_or_default();
            match field(list, 1).and_then(|f| Rd::new(f).u16()) {
                Some(i) => outline = self.tables.outline(i, self.budget, self.warn),
                None => push(self.warn, Warning::Damaged),
            }
        }
        if mask & 4 != 0 {
            push(self.warn, Warning::Lenses);
        }
        // A canvas (8) or a container (16) is not read.
        if mask & (8 | 16) != 0 {
            push(self.warn, Warning::UnsupportedObjects);
        }
        (fill, outline)
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;
    use crate::input::File;
    use crate::{Limits, ReadAt};

    /// A page chunk of `body` zero bytes, of which a file gives only the first 1000 or fails.
    struct Page {
        body: u32,
    }

    impl ReadAt for Page {
        fn len(&self) -> u64 {
            u64::from(self.body) + 8
        }

        fn read_at(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
            out.fill(0);
            let [a, b, c, d] = self.body.to_le_bytes();
            for (at, byte) in (0..).zip([b'p', b'a', b'g', b'e', a, b, c, d]) {
                if let Some(out) = usize::try_from(at - offset as i64).ok().and_then(|at| out.get_mut(at)) {
                    *out = byte;
                }
            }
            if out.len() > 1 << 14 { Err(io::ErrorKind::UnexpectedEof.into()) } else { Ok(()) }
        }
    }

    #[test]
    fn a_page_the_recovery_allowance_does_not_cover_is_not_read() {
        let page = Page { body: 100_000 };
        let len = page.len() as usize;
        let budget = Budget::new(Limits::default());
        let judged = |left: usize| {
            let file = File::new(&page, len);
            let mut probe = Probe::new(left);
            let judged = page_reads(&Cached::new(crate::input::Bytes::File(&file)), 0, len, &budget, &mut probe);
            (judged, probe.stopped, file.into_error().map(|e| e.kind()))
        };
        assert_eq!(judged(99_999), (None, Some(Stop::Allowance), None));
        assert_eq!(judged(100_000), (Some((false, true, false)), None, Some(io::ErrorKind::UnexpectedEof)));
    }

    /// A page inside letters after stray bytes, met with little of the allowance left or few chunks:
    /// only the second one is read again to take its share of the limits. A page that a limit leaves
    /// without objects is unjudged, unless its instructions are damaged, which decides against it.
    #[test]
    fn a_recovery_tells_what_stopped_it() {
        use crate::synth_cmx::{attrs, begin_group, begin_layer, begin_page, chunk, end_group, end_layer, instr, page, square};
        let red = || square(&attrs(Some(1), None, false), 0, 0, 1000);
        let plain = vec![begin_page(None), begin_layer("L", None), red(), end_layer()];
        let grouped = vec![begin_page(None), begin_layer("L", None), begin_group(), begin_group(), red(), end_group(), end_group(), end_layer()];
        let damaged = [grouped.clone(), vec![vec![1, 0]]].concat();
        // A curve without its points, then more chunks than a low limit has room for.
        let long_damaged = [vec![begin_page(None), instr(CURVE, &[])], vec![red(); 30]].concat();
        let noted = |instructions: &[Vec<u8>], left: usize, limits: Limits| recovery(&chunk(b"junk", &page(instructions)), left, limits);
        let whole = Limits::default();
        assert_eq!(noted(&plain, PROBE_FLOOR, whole), (Some(8), None));
        assert_eq!(noted(&plain, STEP_COST - 1, whole), (None, Some((16, None))));
        assert_eq!(noted(&plain, PROBE_FLOOR, Limits { chunks: 2, ..whole }), (None, Some((16, Some(16)))));
        let flat = Limits { depth: 0, ..whole };
        assert_eq!(noted(&grouped, PROBE_FLOOR, whole), (Some(8), None));
        assert_eq!(noted(&grouped, PROBE_FLOOR, flat), (None, Some((16, Some(16)))));
        assert_eq!(noted(&damaged, PROBE_FLOOR, flat), (None, None));
        assert_eq!(noted(&long_damaged, PROBE_FLOOR, Limits { chunks: 10, ..whole }), (None, None));
    }

    /// The page that [`inner_page`] finds after the chunk `bytes` starts with, and the one it could
    /// not decide on: where its body starts, and where the body starts that is read again.
    fn recovery(bytes: &[u8], left: usize, limits: Limits) -> (Option<usize>, Option<(usize, Option<usize>)>) {
        let mut probe = Probe::new(left);
        let found = inner_page(&Cached::new(bytes), 0, bytes.len(), 0, &Budget::new(limits), &mut probe);
        assert_eq!(probe.stopped, None);
        (found.map(|(at, _)| at), probe.page.map(|page| (page.start, page.charged.map(|(start, _)| start))))
    }

    /// Letters whose body holds the start of a page of one square, whose last instruction carries the
    /// page that follows the letters. The page inside may take the place of the one after the letters
    /// only when that one has no objects, and a limit can leave that open. Then the page after the
    /// letters takes its share of the limits, as it does without the recovery.
    #[test]
    fn a_recovery_does_not_leave_out_a_page_that_a_limit_keeps_it_from_judging() {
        use crate::synth_cmx::{attrs, begin_group, begin_layer, begin_page, end_group, end_layer, long_instr, page, square};
        let red = || square(&attrs(Some(1), None, false), 0, 0, 1000);
        let judged = |instructions: &[Vec<u8>], limits: Limits| {
            let after = page(instructions);
            let carried = long_instr(-1, &after);
            let head = &carried[..carried.len() - after.len()];
            let start = |name: &str| [begin_page(None), begin_layer(name, None), red(), end_layer(), head.to_vec()].concat();
            let inner = ["Q", "Qa"].map(start).into_iter().find(|body| body.len() % 2 == 0).unwrap();
            let length = |n: usize| u32::try_from(n).unwrap().to_le_bytes();
            let letters = [&b"junk"[..], &length(inner.len() + 8), b"page", &length(inner.len() + after.len()), &inner].concat();
            let (found, stopped_at) = recovery(&[&letters[..], &after].concat(), PROBE_FLOOR, limits);
            (found, stopped_at.map(|(start, read)| (start, read == Some(letters.len() + 8))))
        };
        let open = (None, Some((16, true)));
        let whole = Limits::default();
        assert_eq!(judged(&[begin_page(None)], whole), (Some(8), None));
        let long = [vec![begin_page(None), begin_layer("L", None)], vec![red(); 30], vec![end_layer()]].concat();
        assert_eq!(judged(&long, whole), (None, None));
        assert_eq!(judged(&long, Limits { chunks: 10, ..whole }), open);
        let flat = Limits { depth: 0, ..whole };
        let grouped = vec![begin_page(None), begin_layer("L", None), begin_group(), begin_group(), red(), end_group(), end_group(), end_layer()];
        assert_eq!(judged(&grouped, whole), (None, None));
        assert_eq!(judged(&grouped, flat), open);
        // Damage does not tell that the page has no objects.
        assert_eq!(judged(&[grouped, vec![vec![1, 0]]].concat(), flat), open);
    }

    /// Two pages inside letters: the first one goes on past the letters and carries a page without
    /// objects, the second one ends with the letters. At a limit that leaves it open whether the first
    /// may be taken, a pattern does not show the second one in its place.
    #[test]
    fn a_later_page_inside_letters_does_not_stand_for_one_a_limit_leaves_open() {
        use crate::synth_cmx::{attrs, begin_layer, begin_page, cont, end_layer, end_page, long_instr, page, riff, square, tables};
        let named = |name: &str| vec![begin_layer(name, None), square(&attrs(Some(1), None, false), 0, 0, 1000), end_layer()];
        let second = ["B", "Bb"].map(|n| page(&[vec![begin_page(None)], named(n)].concat())).into_iter().find(|p| p.len() % 2 == 0).unwrap();
        let empty = page(&[vec![begin_page(None)], vec![end_page(); 30]].concat());
        let start = [begin_page(None), long_instr(-1, &[&second[..], &empty].concat())].concat();
        let first = ["A", "Aa"].map(|n| [start.clone(), named(n).concat()].concat()).into_iter().find(|p| p.len() % 2 == 0).unwrap();
        // The letters end where the second page does.
        let letters = 8 + (start.len() - empty.len());
        let length = |n: usize| u32::try_from(n).unwrap().to_le_bytes();
        let bytes = [&[0u8, 0][..], b"junk", &length(letters), b"page", &length(first.len()), &first].concat();
        let file = riff(&[vec![cont(b'4', 1e-7)], tables(), vec![bytes]].concat());
        let shown = |chunks: usize| {
            let d = pattern(&file, &mut Budget::new(Limits { chunks, ..Limits::default() })).ok()?;
            let layer = d.pages.first().and_then(|p| p.layers.first()).map(|l| l.name.clone());
            Some(layer.map(|name| name.to_lowercase().starts_with('a')))
        };
        assert_eq!(shown(1000), Some(Some(true)));
        let at_limits: Vec<_> = (1..200).filter_map(shown).collect();
        assert!(at_limits.len() < 199 && !at_limits.is_empty(), "{}", at_limits.len());
        assert_eq!(at_limits, vec![Some(true); at_limits.len()]);
    }
}
