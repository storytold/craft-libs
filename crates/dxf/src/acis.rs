//! The solid-modeler data of a REGION as a filled outline: each face's loops of edges, in world x
//! and y (drawing units). The data comes as text (DXF before 2013, ciphered or not) or binary
//! (DXF 2013 and later keep it in the ACDSDATA section).
//!
//! The model is a list of records pointing at each other: a body holds lumps, a lump shells, a
//! shell faces, a face loops, a loop a ring of coedges. Each coedge uses an edge (forward or
//! reversed), and each edge runs between two vertices along a line, an ellipse or a spline. A
//! curve of any other kind comes in as a straight line between its vertices.
//!
//! [`text_data`] reads a REGION's text data, [`binary_data`] the binary data of a drawing's
//! regions by handle; [`from_text`] and [`from_binary`] turn either into an [`Outline`].
//!
//! Moved from VectorCraft (`crates/cad/src/import/acis.rs`, and `region_data` and `hex_bytes` in
//! `crates/cad/src/import/reader.rs`), with its limits and tests; spline edges use the NURBS
//! conversion of [`crate::paths`] instead of a second copy.
//!
//! The REGION groups are in the DXF Reference
//! (<https://help.autodesk.com/view/OARX/2018/ENU/?guid=GUID-644BF0F0-FD79-4C5E-AD5A-0053FCC5A5A4>); which
//! DXF versions hold text and which binary data is in <https://ezdxf.mozman.at/docs/acis.html>.

use std::collections::{HashMap, HashSet};

use kurbo::{Affine, Arc, BezPath, ParamCurve, ParamCurveArclen, ParamCurveNearest, PathEl, PathSeg, Point, Shape as _, Vec2};

use crate::model::{self, Document, EntityRecord};

#[cfg(test)]
mod tests;

/// The most bytes of one region's data read.
pub const MAX_BYTES: usize = 16 << 20;
/// The most records one region's outline may visit: bodies, lumps, shells, faces, loops and
/// coedges.
const MAX_VISITS: usize = 1_000_000;
/// The first bytes of binary data: ACIS's, or ASM's (DXF 2018 writes either).
const BINARY_MAGIC: [&[u8]; 2] = [b"ACIS BinaryFile", b"ASM BinaryFile4"];
/// From this version on, every record starts with its attribute, a history number and one more
/// pointer; before it, with its attribute alone.
const LONG_HEADER_VERSION: u32 = 700;
/// Elliptical arcs are approximated to within this fraction of their major radius.
const ARC_TOLERANCE: f64 = 1e-6;
/// Pointers (and the senses after them, and a point's numbers) are looked for among a record's first
/// values only. A topology record holds them at its head, and a record is visited once for every
/// chain that reaches it, so a lookup through a long tail would be work the visit budget does not
/// count.
const RECORD_HEAD: usize = 64;

type P3 = [f64; 3];
/// A B-spline: degree, knots, control points, weights (none: all 1).
type Spline = (usize, Vec<f64>, Vec<P3>, Option<Vec<f64>>);

/// One value of a record.
#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Ptr(i64),
    Num(f64),
    Word(String),
    /// `forward` (false) or `reversed` (true).
    Sense(bool),
    Open,
    Close,
}

/// A record: its type (`body`, `plane-surface`…) and its values after the ones every record
/// starts with.
#[derive(Debug)]
struct Rec {
    kind: String,
    toks: Vec<Tok>,
    /// The pointers in the whole record, counted once when it is made, so [`Rec::link`] can tell a
    /// pointer that lies past the head from one that is not there at no cost per visit.
    ptrs: usize,
}

impl Rec {
    fn new(kind: String, toks: Vec<Tok>) -> Self {
        let ptrs = toks.iter().filter(|t| matches!(t, Tok::Ptr(_))).count();
        Rec { kind, toks, ptrs }
    }

    /// The type `base` or one derived from it (`tedge-edge` is an edge).
    fn is(&self, base: &str) -> bool {
        self.kind == base || self.kind.strip_suffix(base).is_some_and(|k| k.ends_with('-'))
    }

    /// The `n`th pointer among the record's first [`RECORD_HEAD`] values (`None`: there are fewer
    /// there). The records of the topology keep their pointers at their head, so a lookup reads no
    /// further: it costs at most that many values however long the tail is, and a pointer past the
    /// head is no pointer here.
    fn ptr_in_head(&self, n: usize) -> Option<i64> {
        self.toks.iter().take(RECORD_HEAD).filter_map(|t| if let Tok::Ptr(p) = t { Some(*p) } else { None }).nth(n)
    }

    /// [`Rec::ptr_in_head`], -1 when there is none.
    fn ptr(&self, n: usize) -> i64 {
        self.ptr_in_head(n).unwrap_or(-1)
    }

    /// The record has an `n`th pointer, but past its head: a layout this reader does not read.
    fn past_head(&self, n: usize) -> bool {
        n < self.ptrs && self.ptr_in_head(n).is_none()
    }

    /// [`Rec::ptr`] for a link the walk follows: one that lies past the head leaves out what it led
    /// to, so it sets `broken`.
    fn link(&self, n: usize, broken: &mut bool) -> i64 {
        *broken |= self.past_head(n);
        self.ptr(n)
    }

    /// The sense right after the `n`th pointer (looked for in the record's head, as [`Rec::ptr`] is): true when reversed (old files write 1).
    fn sense_after(&self, n: usize) -> Option<bool> {
        let mut ptrs = 0;
        for t in self.toks.iter().take(RECORD_HEAD + 1) {
            if ptrs > n {
                return match t {
                    Tok::Sense(r) => Some(*r),
                    Tok::Num(v) if v.is_finite() => Some(*v != 0.0),
                    _ => None,
                };
            }
            if matches!(t, Tok::Ptr(_)) {
                ptrs += 1;
            }
        }
        None
    }

    /// The record's first `n` values by position, when all are numbers: a value that is not a
    /// number in one of those places is no number to read, and a record with a long tail costs no
    /// more than `n` values.
    fn leading_nums(&self, n: usize) -> Option<Vec<f64>> {
        let v: Vec<f64> = self.toks.iter().take(n).map_while(|t| if let Tok::Num(v) = t { Some(*v) } else { None }).collect();
        (v.len() == n).then_some(v)
    }

    /// The numbers among the record's first [`RECORD_HEAD`] values, in order: what a record of a few
    /// numbers (a point, an ellipse) holds, read at a cost that does not depend on its tail.
    fn head_nums(&self) -> Vec<f64> {
        self.toks.iter().take(RECORD_HEAD).filter_map(|t| if let Tok::Num(v) = t { Some(*v) } else { None }).collect()
    }
}

/// The records of the whole data (every body in it), and how pointers find them.
struct Model {
    recs: Vec<Rec>,
    /// Record number by index, when the records carry their own.
    at: HashMap<i64, usize>,
}

impl Model {
    fn get(&self, p: i64) -> Option<&Rec> {
        if p < 0 {
            return None;
        }
        if self.at.is_empty() { self.recs.get(usize::try_from(p).ok()?) } else { self.recs.get(*self.at.get(&p)?) }
    }

    /// The record `p` points at when it is of type `base`.
    fn get_is(&self, p: i64, base: &str) -> Option<&Rec> {
        self.get(p).filter(|r| r.is(base))
    }

    /// The records of type `base` from `first` along their `next` pointer (pointer `next`), each
    /// once, each charged to `visits` as it is reached. Missing records, wrong types, cycles
    /// outside coedge rings and a `next` pointer past its record's head set `broken`. `None` once `visits` passes [`MAX_VISITS`].
    fn chain(&self, first: i64, base: &str, next: usize, broken: &mut bool, visits: &mut usize) -> Option<Vec<&Rec>> {
        let mut out = vec![];
        let mut seen = HashSet::new();
        let mut p = first;
        while p >= 0 {
            if !seen.insert(p) {
                *broken |= base != "coedge";
                break;
            }
            let Some(r) = self.get_is(p, base) else {
                *broken = true;
                break;
            };
            spend(visits, 1)?;
            out.push(r);
            p = r.link(next, broken);
        }
        Some(out)
    }
}

/// `n` more records visited (at least one); `None` past [`MAX_VISITS`].
fn spend(visits: &mut usize, n: usize) -> Option<()> {
    *visits = visits.saturating_add(n.max(1));
    (*visits <= MAX_VISITS).then_some(())
}

/// A region's outline: its faces' loops, closed; `approximated` when an edge that has a curve
/// came in as a straight line, because the curve is of a type this reader doesn't draw or one it
/// could not read (a degenerate ellipse, malformed spline data, a spline degree or size past
/// the converter's limits); `broken` when a topology chain breaks
/// off, a link to a lump, shell, face, loop or coedge lies past the head of its record, or a loop's
/// ring of coedges doesn't come back to its first; `ambiguous` when an edge's endpoint lies on
/// separate parts of its curve.
///
/// `faces` lists the surface of each face the reader reached, one per face of every body, in the
/// order it walked them. `path` is one path for the whole region and is not divided by face: a
/// face without a readable loop is still listed, so the number of subpaths says nothing about the
/// faces. A caller that can draw only some surfaces therefore decides for the whole outline, and
/// draws it only when every face qualifies. When `broken`, faces can be missing from the list.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Outline {
    pub path: BezPath,
    pub approximated: bool,
    pub broken: bool,
    pub ambiguous: bool,
    pub faces: Vec<Face>,
}

/// One face of an [`Outline`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Face {
    pub surface: Surface,
}

/// The surface a face lies on.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Surface {
    /// A plane. `normal` is the plane's normal as the data holds it, turned and scaled by the
    /// body's transform into drawing space, so it is not necessarily a unit vector, and its sign
    /// does not follow the face's or the surface's sense. All its values are finite and not all
    /// zero. A transform that shears the body leaves a plane that stays flat with its normal.
    Plane { normal: [f64; 3] },
    /// Any other surface, one that is missing or damaged, or a plane whose normal can't be read.
    Other,
}

/// A REGION's text data: its `AcDbModelerGeometry` groups 1 (one line each) and 3 (the rest of a
/// long line), or the whole record's when it has no such subclass. Empty when the data is binary
/// (kept in the ACDSDATA section, see [`binary_data`]); `None` past [`MAX_BYTES`].
pub fn text_data(region: &EntityRecord<'_>) -> Option<String> {
    let g = region.groups();
    let marked = model::outside_app(g.0).any(|(_, t)| t.code == 100 && t.str_ref().is_some_and(|s| s.trim() == "AcDbModelerGeometry"));
    let tags = if marked { g.subclass("AcDbModelerGeometry").0 } else { g.0 };
    let mut text = String::new();
    for (_, t) in model::outside_app(tags) {
        match t.code {
            1 => {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(t.str_ref().unwrap_or_default());
            }
            3 => text.push_str(t.str_ref().unwrap_or_default()),
            _ => {}
        }
        if text.len() > MAX_BYTES {
            return None;
        }
    }
    Some(text)
}

/// The binary data of each REGION (in the entities or a block) by its handle, from the ACDSDATA
/// section: an `ACDSRECORD` names its entity's handle (320), then holds the bytes (310 chunks)
/// after `2 ASM_Data`. Decoding stops after the first chunk that takes the cumulative byte count
/// past [`MAX_BYTES`].
///
/// The first group 94 after `ASM_Data` is read with [`crate::Tag::i64`]. If that group is absent
/// or its `i64` result cannot be converted to `usize`, the collected byte count is used. A
/// convertible count sets the effective length: the collected bytes are truncated to that length,
/// or the record is left out if the count exceeds the bytes collected. Invalid numeric text
/// yields `0` from `Tag::i64()`, which is treated as a declared length of zero.
///
/// The limit applies to the effective length. A record whose chunks exceed [`MAX_BYTES`] is kept
/// if group 94 truncates it to at most that many bytes. A record is left out if its effective
/// length exceeds the limit or if any chunk read fails hex decoding. [`crate::parse`] keeps only
/// the hex digits of a chunk it reads and pads an odd count.
pub fn binary_data(doc: &Document<'_>) -> HashMap<u64, Vec<u8>> {
    let records = doc.entities.iter().chain(doc.blocks.iter().flat_map(|b| &b.entities));
    let wanted: HashSet<u64> = records.filter(|e| e.kind == "REGION").filter_map(|e| e.record().handle()).collect();
    let mut out = HashMap::new();
    if wanted.is_empty() {
        return out;
    }
    for section in doc.other_sections.iter().filter(|s| s.name.eq_ignore_ascii_case("ACDSDATA")) {
        for r in model::records(section.tags).into_iter().filter(|r| r.kind == "ACDSRECORD") {
            let Some(handle) = r.tags.iter().find(|t| t.code == 320).and_then(|t| model::parse_handle(&t.str())) else { continue };
            if !wanted.contains(&handle) || out.contains_key(&handle) {
                continue;
            }
            let Some(at) = r.tags.iter().position(|t| t.code == 2 && t.str_ref().is_some_and(|s| s.trim() == "ASM_Data")) else { continue };
            let data = r.tags.get(at + 1..).unwrap_or_default();
            let size = data.iter().find(|t| t.code == 94).and_then(|t| usize::try_from(t.i64()).ok());
            let mut bytes = Vec::new();
            let mut whole = true;
            for t in data.iter().filter(|t| t.code == 310) {
                whole = hex_bytes(t.str_ref().unwrap_or_default().trim(), &mut bytes);
                if !whole || bytes.len() > MAX_BYTES {
                    break;
                }
            }
            if !whole {
                continue;
            }
            if let Some(bytes) = sized_region(bytes, size, MAX_BYTES) {
                out.insert(handle, bytes);
            }
        }
    }
    out
}

/// A region's `bytes` cut to its declared `size`, or `None` when the record declares more bytes
/// than it holds (the data was cut short or damaged) or the data is longer than `limit`.
fn sized_region(mut bytes: Vec<u8>, size: Option<usize>, limit: usize) -> Option<Vec<u8>> {
    match size {
        Some(n) if n <= bytes.len() => bytes.truncate(n),
        Some(_) => return None,
        None => {}
    }
    (bytes.len() <= limit).then_some(bytes)
}

/// Hex digits' bytes, two digits each, onto `out`. False when `hex` has a character that is not
/// a hex digit or an odd number of digits.
fn hex_bytes(hex: &str, out: &mut Vec<u8>) -> bool {
    let digit = |c: u8| (c as char).to_digit(16).and_then(|d| u8::try_from(d).ok());
    let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return false;
    }
    for pair in pairs {
        let (Some(hi), Some(lo)) = (digit(pair[0]), digit(pair[1])) else { return false };
        out.push(hi << 4 | lo);
    }
    true
}

/// Text data, ciphered as DXF writes it or not, as an outline of at most `max_elements` path
/// elements. `None` when the data can't be read, holds no outline, or is larger than
/// [`MAX_BYTES`] or `max_elements`.
pub fn from_text(text: &str, max_elements: usize) -> Option<Outline> {
    if text.len() > MAX_BYTES {
        return None;
    }
    let plain;
    let text = if text.trim_start().starts_with(|c: char| c.is_ascii_digit()) {
        text
    } else {
        plain = decipher(text);
        &plain
    };
    outline(&sat_model(text)?, max_elements)
}

/// Binary data (see [`binary_data`]), as [`from_text`] reads text data.
pub fn from_binary(bytes: &[u8], max_elements: usize) -> Option<Outline> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    outline(&sab_model(bytes)?, max_elements)
}

/// DXF's cipher of text data undone: each printable character is mapped back, and the space
/// written after a mapped `A` (a caret, which DXF reads as a control code) is dropped.
fn decipher(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(match c {
            ' ' | '\n' | '\r' | '\t' => c,
            '@'..='_' => char::from(159 - c as u8),
            c if c.is_ascii() && !c.is_ascii_control() => char::from(c as u8 ^ 0x5F),
            c => c,
        });
        if c == '^' && chars.peek() == Some(&' ') {
            chars.next();
        }
    }
    out
}

/// How many values every record starts with in data of `version`.
fn header_len(version: u32) -> usize {
    if version >= LONG_HEADER_VERSION { 3 } else { 1 }
}

/// A text value as a value.
fn sat_tok(w: &str) -> Tok {
    match w {
        "{" => Tok::Open,
        "}" => Tok::Close,
        "forward" | "forward_v" => Tok::Sense(false),
        "reversed" | "reversed_v" => Tok::Sense(true),
        _ => {
            if let Some(p) = w.strip_prefix('$').and_then(|p| p.parse::<i64>().ok()) {
                return Tok::Ptr(p);
            }
            // A number that overflows stays a number (as binary data's can be), so the values
            // after it keep their places; the readers leave out a record it spoils.
            match w.parse::<f64>() {
                Ok(v) => Tok::Num(v),
                Err(_) => Tok::Word(w.to_string()),
            }
        }
    }
}

/// Does this line start a record (`[-<index>] <type> $<attribute> …`)?
fn starts_record(line: &str) -> bool {
    let mut words = line.split_whitespace();
    let first = words.next().unwrap_or_default();
    let (kind, next) = if first.starts_with('-') && first[1..].parse::<u64>().is_ok() {
        (words.next().unwrap_or_default(), words.next().unwrap_or_default())
    } else {
        (first, words.next().unwrap_or_default())
    };
    kind.starts_with(|c: char| c.is_ascii_alphabetic()) && next.starts_with('$')
}

/// Text data's records: a version line, product and tolerance lines, then records ending in `#`.
fn sat_model(text: &str) -> Option<Model> {
    let version = text.split_whitespace().next()?.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)? as u32;
    let skip = header_len(version);
    let mut offset = text.find('\n')? + 1;
    let start = loop {
        let rest = text.get(offset..)?;
        let line = rest.split('\n').next().unwrap_or_default();
        if starts_record(line) {
            break offset;
        }
        offset += line.len() + 1;
    };
    let body = text.get(start..)?;
    let (mut recs, mut at) = (Vec::new(), HashMap::new());
    let mut cur: Vec<Tok> = vec![];
    let (mut kind, mut index): (Option<String>, Option<i64>) = (None, None);
    let mut i = 0;
    let b = body.as_bytes();
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let end = b[i..].iter().position(u8::is_ascii_whitespace).map_or(b.len(), |n| i + n);
        let word = body.get(i..end)?;
        i = end;
        // A counted string: `@<n>`, a space, then n bytes.
        if let Some(n) = word.strip_prefix('@').and_then(|n| n.parse::<usize>().ok()) {
            let from = (i + 1).min(b.len());
            let to = from.checked_add(n)?.min(b.len());
            cur.push(Tok::Word(body.get(from..to)?.to_string()));
            i = to;
            continue;
        }
        let (word, ends) = match word.strip_suffix('#') {
            Some(w) => (w, true),
            None => (word, false),
        };
        if !word.is_empty() {
            match &kind {
                None if index.is_none() && word.starts_with('-') && word[1..].parse::<i64>().is_ok() => {
                    index = word[1..].parse().ok();
                }
                None => {
                    if word.starts_with("End-of-") || word.starts_with("Begin-of-") {
                        break;
                    }
                    kind = Some(word.to_string());
                }
                Some(_) => cur.push(sat_tok(word)),
            }
        }
        if ends {
            let toks = cur.split_off(skip.min(cur.len()));
            cur.clear();
            if let Some(n) = index.take() {
                at.insert(n, recs.len());
            }
            recs.push(Rec::new(kind.take().unwrap_or_default(), toks));
        }
    }
    Some(Model { recs, at })
}

/// Reads binary data's little-endian values.
struct Bytes<'b> {
    b: &'b [u8],
    i: usize,
}

impl Bytes<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.b.get(self.i..self.i.checked_add(n)?)?;
        self.i += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }
    fn i16(&mut self) -> Option<f64> {
        self.take(2).map(|s| f64::from(i16::from_le_bytes([s[0], s[1]])))
    }
    fn u16(&mut self) -> Option<usize> {
        self.take(2).map(|s| usize::from(u16::from_le_bytes([s[0], s[1]])))
    }
    fn i32(&mut self) -> Option<i32> {
        self.take(4).map(|s| i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn f64(&mut self) -> Option<f64> {
        let s = self.take(8)?;
        Some(f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
    }
    fn text(&mut self, n: usize) -> Option<String> {
        self.take(n).map(|s| String::from_utf8_lossy(s).into_owned())
    }
}

/// Binary data's records: the magic, four numbers (version first), product and tolerance values,
/// then records of tagged values, each type name made of its parts.
fn sab_model(b: &[u8]) -> Option<Model> {
    let mut r = Bytes { b: BINARY_MAGIC.iter().find_map(|m| b.strip_prefix(*m))?, i: 0 };
    let version = r.u32()?;
    r.take(12)?;
    let skip = header_len(version);
    let mut recs = vec![];
    let (mut parts, mut kind, mut cur): (Vec<String>, Option<String>, Vec<Tok>) = (vec![], None, vec![]);
    while r.i < r.b.len() {
        let tag = r.u8()?;
        let tok = match tag {
            0x02 => Tok::Num(f64::from(i8::from_le_bytes([r.u8()?]))),
            0x03 => Tok::Num(r.i16()?),
            0x04 | 0x15 => Tok::Num(f64::from(r.i32()?)),
            0x05 => Tok::Num(f64::from(f32::from_le_bytes(r.take(4)?.try_into().ok()?))),
            0x06 | 0x17 => Tok::Num(r.f64()?),
            0x07 => {
                let n = usize::from(r.u8()?);
                Tok::Word(r.text(n)?)
            }
            0x08 => {
                let n = r.u16()?;
                Tok::Word(r.text(n)?)
            }
            0x09 | 0x12 => {
                let n = usize::try_from(r.u32()?).ok()?;
                Tok::Word(r.text(n)?)
            }
            0x0A => Tok::Sense(true),
            0x0B => Tok::Sense(false),
            0x0C => Tok::Ptr(i64::from(r.i32()?)),
            0x0D | 0x0E => {
                let n = usize::from(r.u8()?);
                let name = r.text(n)?;
                if kind.is_some() {
                    Tok::Word(name)
                } else {
                    parts.push(name);
                    if tag == 0x0D {
                        let k = parts.join("-");
                        parts.clear();
                        if k.starts_with("End-of-") || k.starts_with("Begin-of-") {
                            break;
                        }
                        kind = Some(k);
                    }
                    continue;
                }
            }
            0x0F => Tok::Open,
            0x10 => Tok::Close,
            0x11 => {
                if let Some(k) = kind.take() {
                    let toks = cur.split_off(skip.min(cur.len()));
                    recs.push(Rec::new(k, toks));
                }
                cur.clear();
                continue;
            }
            0x13 | 0x14 | 0x16 => {
                for _ in 0..(if tag == 0x16 { 2 } else { 3 }) {
                    let v = r.f64()?;
                    // Values before the first record are the header's.
                    if kind.is_some() {
                        cur.push(Tok::Num(v));
                    }
                }
                continue;
            }
            _ => return None,
        };
        // Values before the first record are the header's.
        if kind.is_some() {
            cur.push(tok);
        }
    }
    Some(Model { recs, at: HashMap::new() })
}

/// A body's placement: `p · m · scale + t`.
#[derive(Clone, Copy)]
struct Xf {
    m: [P3; 3],
    scale: f64,
    t: P3,
}

impl Xf {
    const IDENTITY: Xf = Xf { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], scale: 1.0, t: [0.0; 3] };

    /// A `transform` record's: nine matrix numbers row by row, the translation, the scale.
    fn read(r: &Rec) -> Option<Xf> {
        // The first numbers of the run only: a body's transform is read for every body that names it.
        let n: Vec<f64> = r.toks.iter().take(RECORD_HEAD).map_while(|t| if let Tok::Num(v) = t { Some(*v) } else { None }).collect();
        if n.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let v = |i: usize| n.get(i).copied();
        let row = |i: usize| Some([v(i)?, v(i + 1)?, v(i + 2)?]);
        let scale = v(12)?;
        Some(Xf { m: [row(0)?, row(3)?, row(6)?], t: row(9)?, scale })
    }

    fn vector(&self, p: P3) -> P3 {
        let [a, b, c] = self.m;
        std::array::from_fn(|i| (p[0] * a[i] + p[1] * b[i] + p[2] * c[i]) * self.scale)
    }

    /// The normal `n` of a plane, placed: through the matrix's cofactors (a normal turns with the
    /// matrix but does not shear with it, so a plane that stays flat keeps its normal) and scaled.
    fn normal(&self, n: P3) -> P3 {
        let [a, b, c] = self.m;
        let (bc, ca, ab) = (cross(b, c), cross(c, a), cross(a, b));
        std::array::from_fn(|i| (n[0] * bc[i] + n[1] * ca[i] + n[2] * ab[i]) * self.scale)
    }

    fn point(&self, p: P3) -> P3 {
        let v = self.vector(p);
        std::array::from_fn(|i| v[i] + self.t[i])
    }
}

/// Seen from above: x and y.
fn flat(p: P3) -> Point {
    Point::new(p[0], p[1])
}

fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: P3, b: P3) -> P3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn p3(n: &[f64], i: usize) -> Option<P3> {
    Some([*n.get(i)?, *n.get(i + 1)?, *n.get(i + 2)?])
}

/// The rounding error a coordinate of `p`'s magnitude can carry.
fn rounding(p: Point) -> f64 {
    64.0 * f64::EPSILON * p.x.abs().max(p.y.abs())
}

/// The larger of a path's width and height: the size of the geometry, the same wherever it is placed.
fn extent(bp: &BezPath) -> f64 {
    let r = bp.bounding_box();
    r.width().max(r.height())
}

/// Endpoints farther apart than a millionth of `size` (the extent of the geometry they belong
/// to) plus an absolute 1e-6 (which dominates for small geometry) plus the rounding at their
/// coordinates allows.
fn endpoints_apart(a: Point, b: Point, size: f64) -> bool {
    a.distance(b) > 1e-6 * (1.0 + size) + rounding(a).max(rounding(b))
}

/// `seg` continuing `bp`: joined by a line when it starts elsewhere.
fn append(bp: &mut BezPath, seg: &BezPath) {
    for el in seg.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                let here = bp.elements().last().and_then(|e| e.end_point());
                match here {
                    None => bp.move_to(p),
                    Some(q) if q.distance(p) > 1e-9 + rounding(q).max(rounding(p)) => bp.line_to(p),
                    Some(_) => {}
                }
            }
            PathEl::ClosePath => {}
            other => bp.push(other),
        }
    }
}

/// Every face's loops of every body, as one path (filled even-odd).
fn outline(m: &Model, max_elements: usize) -> Option<Outline> {
    let mut o = Outline { path: BezPath::new(), approximated: false, broken: false, ambiguous: false, faces: vec![] };
    // Records visited at every level together: chains shared between records are walked again
    // each time.
    let mut visits = 0usize;
    for body in m.recs.iter().filter(|r| r.is("body")) {
        spend(&mut visits, 1)?;
        // A placement that is there but not read would draw the body somewhere else: left out, as a
        // transform that can't be read is.
        if body.past_head(2) {
            return None;
        }
        let xf_at = body.ptr(2);
        let xf = if xf_at == -1 { Xf::IDENTITY } else { Xf::read(m.get_is(xf_at, "transform")?)? };
        let mut placed = Placed { xf, curves: HashMap::new() };
        for lump in m.chain(body.link(0, &mut o.broken), "lump", 0, &mut o.broken, &mut visits)? {
            for shell in m.chain(lump.link(1, &mut o.broken), "shell", 0, &mut o.broken, &mut visits)? {
                for face in m.chain(shell.link(2, &mut o.broken), "face", 0, &mut o.broken, &mut visits)? {
                    o.faces.push(Face { surface: surface(m, face, &placed.xf) });
                    for lp in m.chain(face.link(1, &mut o.broken), "loop", 0, &mut o.broken, &mut visits)? {
                        let ring = m.chain(lp.ptr(1), "coedge", 0, &mut o.broken, &mut visits)?;
                        let complete = ring.last().is_some_and(|c| c.ptr(0) == lp.ptr(1));
                        o.broken |= !complete;
                        let bp = ring_path(m, &ring, complete, &mut placed, &mut o, &mut visits, max_elements)?;
                        if o.path.elements().len().saturating_add(bp.elements().len()) > max_elements {
                            return None;
                        }
                        o.path.extend(bp);
                    }
                }
            }
        }
    }
    let ok = !o.path.elements().is_empty() && o.path.is_finite();
    ok.then_some(o)
}

/// The surface a face lies on, its plane's normal placed by `xf`. A plane whose normal has no
/// direction (all zeros, or placed by a transform that flattens it to nothing) is [`Surface::Other`].
/// Only the plane record's first six values are read, by position (root point, then normal): a
/// value there that is not a number makes the surface [`Surface::Other`], and faces that share a
/// plane record with a long tail cost no more than faces on a short one. The face's own surface
/// pointer is read from the head of its record (see [`RECORD_HEAD`]).
fn surface(m: &Model, face: &Rec, xf: &Xf) -> Surface {
    let normal = m.get_is(face.ptr(4), "plane-surface").and_then(|r| p3(&r.leading_nums(6)?, 3)).map(|n| xf.normal(n));
    match normal {
        Some(n) if n.iter().all(|c| c.is_finite()) && n.iter().any(|c| *c != 0.0) => Surface::Plane { normal: n },
        _ => Surface::Other,
    }
}

/// A body's placement, and the spline curves of its edges converted so far by record: a curve
/// shared by many coedges is converted once.
struct Placed {
    xf: Xf,
    curves: HashMap<i64, Option<Converted>>,
}

/// One loop's ring of coedges as a closed subpath (empty when the ring has no edges). `None`
/// when an edge can't be read, the path would pass `max_elements` with the outline so far, or
/// the spline work passes [`MAX_VISITS`].
fn ring_path(
    m: &Model,
    ring: &[&Rec],
    complete: bool,
    placed: &mut Placed,
    o: &mut Outline,
    visits: &mut usize,
    max_elements: usize,
) -> Option<BezPath> {
    let mut bp = BezPath::new();
    // Each join is checked at the size of the two edges that meet there, so the result does not
    // depend on which edge the ring starts at.
    let (mut first_size, mut last_size) = (0.0f64, 0.0f64);
    for (k, c) in ring.iter().enumerate() {
        let edge = m.get_is(c.ptr(3), "edge")?;
        let (seg, ambiguous) = edge_path(m, edge, c.sense_after(3)?, placed, &mut o.approximated, visits)?;
        o.ambiguous |= ambiguous;
        let size = extent(&seg);
        if let (Some(end), Some(start)) = (bp.elements().last().and_then(|e| e.end_point()), seg.elements().first().and_then(|e| e.end_point())) {
            o.broken |= endpoints_apart(end, start, size.max(last_size));
        }
        if k == 0 {
            first_size = size;
        }
        last_size = size;
        append(&mut bp, &seg);
        if o.path.elements().len().saturating_add(bp.elements().len()) > max_elements {
            return None;
        }
    }
    if bp.elements().is_empty() {
        return Some(bp);
    }
    if complete
        && let (Some(end), Some(start)) = (bp.elements().last().and_then(|e| e.end_point()), bp.elements().first().and_then(|e| e.end_point()))
    {
        o.broken |= endpoints_apart(end, start, first_size.max(last_size));
    }
    // A loop of one curve ending where it starts is split in two: as one segment, its start and
    // end would become one anchor.
    if let [seg] = bp.segments().collect::<Vec<_>>()[..]
        && !matches!(seg, PathSeg::Line(_))
    {
        let (a, b) = seg.subdivide();
        bp = BezPath::from_path_segments([a, b].into_iter());
    }
    bp.close_path();
    Some(bp)
}

/// A vertex's position.
fn vertex(m: &Model, p: i64) -> Option<P3> {
    let v = m.get_is(p, "vertex")?;
    let n = m.get_is(v.ptr(1), "point")?.head_nums();
    p3(&n, 0).filter(|p| p.iter().all(|c| c.is_finite()))
}

/// The edge as a coedge runs it (`reversed`: from its end vertex to its start), from the first
/// point. A spline's conversion is charged to `visits` once, and its span count at each use,
/// for the search along its segments that each use makes.
fn edge_path(m: &Model, edge: &Rec, reversed: bool, placed: &mut Placed, approximated: &mut bool, visits: &mut usize) -> Option<(BezPath, bool)> {
    let xf = &placed.xf;
    let (sv, ev) = (vertex(m, edge.ptr(0))?, vertex(m, edge.ptr(1))?);
    let closed = edge.ptr(0) == edge.ptr(1);
    let (from, to) = if reversed { (ev, sv) } else { (sv, ev) };
    // Against the curve's own direction?
    let back = edge.sense_after(3)? != reversed;
    let drawn = match m.get(edge.ptr(3)) {
        // Only -1 means the edge has no curve.
        None => {
            *approximated |= edge.ptr(3) != -1;
            None
        }
        Some(c) if c.is("straight-curve") => None,
        Some(c) => {
            let bp = if c.is("ellipse-curve") {
                ellipse(c, from, to, closed, back, xf).map(|bp| (bp, false))
            } else if c.is("intcurve-curve") {
                let key = edge.ptr(3);
                if !placed.curves.contains_key(&key) {
                    let conv = convert(c, &placed.xf, visits)?;
                    placed.curves.insert(key, conv);
                }
                match placed.curves.get(&key) {
                    Some(Some(cv)) => {
                        spend(visits, cv.segs.len())?;
                        spline(cv, from, to, closed, back, &placed.xf)
                    }
                    _ => None,
                }
            } else {
                None
            };
            *approximated |= bp.is_none();
            bp
        }
    };
    if let Some(bp) = drawn {
        return Some(bp);
    }
    let mut bp = BezPath::new();
    bp.move_to(flat(xf.point(from)));
    bp.line_to(flat(xf.point(to)));
    Some((bp, false))
}

/// An `ellipse-curve` (center, normal, major axis, ratio) from `from` to `to`; the whole curve
/// when the edge starts and ends at one vertex. It runs counter-clockwise about its normal,
/// clockwise when `back`.
fn ellipse(c: &Rec, from: P3, to: P3, closed: bool, back: bool, xf: &Xf) -> Option<BezPath> {
    // The first ten numbers are all it uses; read at the record's head, since a curve shared by many
    // coedges is read at each of them.
    let n = c.head_nums();
    let (center, normal, major, ratio) = (p3(&n, 0)?, p3(&n, 3)?, p3(&n, 6)?, *n.get(9)?);
    if n.iter().take(10).any(|v| !v.is_finite()) {
        return None;
    }
    let len = dot(normal, normal).sqrt();
    if !(len > 1e-12 && ratio > 0.0 && ratio.is_finite() && dot(major, major) > 1e-24) {
        return None;
    }
    let minor = cross(normal, major).map(|v| v / len * ratio);
    let angle = |p: P3| {
        let d = sub(p, center);
        (dot(d, minor) / dot(minor, minor)).atan2(dot(d, major) / dot(major, major))
    };
    let (a, b) = (angle(from), angle(to));
    let tau = std::f64::consts::TAU;
    let sweep = match (closed, back) {
        (true, false) => tau,
        (true, true) => -tau,
        (false, false) => (b - a).rem_euclid(tau),
        (false, true) => -(a - b).rem_euclid(tau),
    };
    let (o, u, v) = (flat(xf.point(center)), flat(xf.vector(major)), flat(xf.vector(minor)));
    elliptical_arc(Affine::new([u.x, u.y, v.x, v.y, o.x, o.y]), a, sweep)
}

/// The unit circle's arc from `start` through `sweep` radians mapped by `frame` (its columns are
/// the major and minor semi-axes, its translation the center); a whole turn closes.
fn elliptical_arc(frame: Affine, start: f64, sweep: f64) -> Option<BezPath> {
    let [a, b, c, d, _, _] = frame.as_coeffs();
    let size = a.hypot(b).max(c.hypot(d));
    if !(size > 1e-12 && size.is_finite()) {
        return None;
    }
    let full = sweep.abs() >= std::f64::consts::TAU - 1e-9;
    let sweep = sweep.clamp(-std::f64::consts::TAU, std::f64::consts::TAU);
    let unit = Arc::new(Point::ZERO, (1.0, 1.0), start, sweep, 0.0);
    let mut bp = BezPath::new();
    bp.move_to(Point::ZERO + Vec2::from_angle(start));
    for el in unit.append_iter(ARC_TOLERANCE) {
        bp.push(el);
    }
    if full {
        bp.close_path();
    }
    bp.apply_affine(frame);
    Some(bp)
}

/// An `intcurve-curve`'s B-spline (`nubs`, or `nurbs` with weights): degree, form, the knots
/// with their multiplicities (without the end knots, or with them), the control points.
fn bspline(toks: &[Tok]) -> Option<Spline> {
    let at = toks.iter().position(|t| matches!(t, Tok::Word(w) if matches!(w.as_str(), "nubs" | "nurbs" | "nullbs")))?;
    let rational = match &toks[at] {
        Tok::Word(w) if w == "nurbs" => true,
        Tok::Word(w) if w == "nubs" => false,
        _ => return None,
    };
    let num = |i: usize| if let Some(Tok::Num(v)) = toks.get(i) { Some(*v) } else { None };
    // Degrees the converter doesn't take would only come in straight.
    let degree = num(at + 1).filter(|d| (1.0..=crate::paths::MAX_SPLINE_DEGREE as f64).contains(d))? as usize;
    let count = num(at + 3).filter(|n| *n >= 1.0 && *n <= toks.len() as f64)? as usize;
    let mut distinct = vec![];
    let mut i = at + 4;
    for _ in 0..count {
        let (k, mult) = (num(i)?, num(i + 1)?);
        if !(mult >= 1.0 && mult <= (degree + 1) as f64) {
            return None;
        }
        distinct.push((k, mult as usize));
        i += 2;
    }
    let stride = if rational { 4 } else { 3 };
    let values: Vec<f64> = toks[i.min(toks.len())..].iter().map_while(|t| if let Tok::Num(v) = t { Some(*v) } else { None }).collect();
    let available = values.len() / stride;
    // The knots are expanded only when the control points present could go with them (a spline
    // has `degree + 1` knots more than points, and the data may leave out the first and last).
    let total: usize = distinct.iter().map(|(_, mult)| mult).sum();
    if total > available + degree + 1 {
        return None;
    }
    let mut knots: Vec<f64> = distinct.iter().flat_map(|(k, mult)| std::iter::repeat_n(*k, *mult)).collect();
    // The data leaves out the first and last knots; data that keeps them has two points fewer.
    let short = (knots.len() + 1).checked_sub(degree)?;
    let n = if available >= short {
        let (first, last) = (*knots.first()?, *knots.last()?);
        knots.insert(0, first);
        knots.push(last);
        short
    } else {
        knots.len().checked_sub(degree + 1)?
    };
    if n == 0 || n > available {
        return None;
    }
    let pts = values.chunks(stride).take(n).map(|c| [c[0], c[1], c[2]]).collect();
    let weights = rational.then(|| values.chunks(stride).take(n).map(|c| c[3]).collect());
    Some((degree, knots, pts, weights))
}

/// The distinct parameters of a cubic's self-intersection, when both lie on the curve.
fn cubic_crossing(cubic: kurbo::CubicBez) -> Option<(f64, f64)> {
    let b = (cubic.p1 - cubic.p0) * 3.0;
    let c = (cubic.p2 - cubic.p1) * 3.0 - b;
    let d = (cubic.p3 - cubic.p0) - b - c;
    let det = c.cross(d);
    if det == 0.0 {
        return None;
    }
    // Dividing P(s) - P(t) by s - t gives b + c*u + d*(u*u - v) = 0,
    // where u = s + t and v = s*t.
    let u = -b.cross(d) / det;
    let v = u * u - b.cross(c) / det;
    let discriminant = u * u - 4.0 * v;
    if !discriminant.is_finite() || discriminant <= 0.0 {
        return None;
    }
    let root = discriminant.sqrt();
    let (s, t) = ((u - root) * 0.5, (u + root) * 0.5);
    (0.0 <= s && s < t && t <= 1.0).then_some((s, t))
}

/// An `intcurve-curve`'s spline as segments, with what finding places on it needs.
struct Converted {
    /// The whole curve.
    full: BezPath,
    segs: Vec<PathSeg>,
    /// How far each segment can stray from the curve.
    fit: Vec<f64>,
    /// The curve's length up to each segment, and in all.
    lengths: Vec<f64>,
    total: f64,
    size: f64,
    /// The curve ends where it starts.
    ring: bool,
    /// The curve runs against its own sense record.
    curve_back: bool,
}

/// The spline of an `intcurve-curve` converted, charging its control points to `visits`: `None`
/// past [`MAX_VISITS`], `Some(None)` for a curve that can't be read.
fn convert(c: &Rec, xf: &Xf, visits: &mut usize) -> Option<Option<Converted>> {
    // The curve's own sense comes before its data.
    let Some(open) = c.toks.iter().position(|t| *t == Tok::Open) else { return Some(None) };
    let curve_back = c.toks[..open].contains(&Tok::Sense(true));
    let Some((degree, knots, pts, weights)) = bspline(&c.toks[open..]) else { return Some(None) };
    spend(visits, pts.len())?;
    let ctrl: Vec<P3> = pts.into_iter().map(|p| xf.point(p)).map(|p| [p[0], p[1], 0.0]).collect();
    Some(converted(degree, &knots, &ctrl, weights.as_deref(), curve_back))
}

fn converted(degree: usize, knots: &[f64], ctrl: &[P3], weights: Option<&[f64]>, curve_back: bool) -> Option<Converted> {
    let (full, fit) = crate::paths::nurbs_pieces(degree, knots, ctrl, weights, &mut false)?;
    let segs: Vec<PathSeg> = full.segments().collect();
    if fit.len() != segs.len() {
        return None;
    }
    let size = extent(&full);
    let (first, last) = (segs.first()?.start(), segs.last()?.end());
    let ring = first.distance(last) <= 1e-9 * (1.0 + size) + rounding(first).max(rounding(last));
    let mut lengths = vec![0.0];
    for s in &segs {
        lengths.push(lengths.last()? + s.arclen(1e-9));
    }
    let total = *lengths.last()?;
    Some(Converted { full, segs, fit, lengths, total, size, ring, curve_back })
}

/// A converted `intcurve-curve` from `from` to `to` (the part of its spline between them), the
/// whole ring when the edge starts and ends at one vertex; also whether trimming is ambiguous.
fn spline(cv: &Converted, from: P3, to: P3, closed: bool, back: bool, xf: &Xf) -> Option<(BezPath, bool)> {
    let Converted { full, segs, fit, lengths, total, size, ring, curve_back } = cv;
    let (total, size, ring) = (*total, *size, *ring);
    let back = back != *curve_back;
    // Two vertex records at one point of a ring curve are one vertex: the edge is the whole ring.
    let one_vertex = closed;
    let closed = closed || (ring && !endpoints_apart(flat(xf.point(from)), flat(xf.point(to)), size));
    let at = |p: P3| {
        let p = flat(xf.point(p));
        let near: Vec<_> = segs.iter().enumerate().map(|(i, s)| (s.nearest(p, 1e-9), i)).collect();
        let (n, i_near) = near.iter().min_by(|a, b| a.0.distance_sq.total_cmp(&b.0.distance_sq))?;
        let along = |i: usize, t: f64| lengths[i] + segs[i].subsegment(0.0..t).arclen(1e-9);
        let tolerance = 1e-6 * (1.0 + size) + rounding(p);
        // A match is measured at the size of its own segment plus that segment's error of
        // fitting the spline with cubics, so a long part of the curve elsewhere does not widen it.
        // A match also lies about as near as the nearest one, so a part of the curve that only
        // passes close by does not count beside parts that reach the point. "About as near" is
        // the endpoint tolerance at the smaller of the two segments' sizes, so a return that
        // misses the point by less than the file's endpoint tolerance is still a visit. The
        // nearest segment's size is the smallest among the segments equally near the point, so
        // the result does not depend on which of them comes first.
        let best = n.distance_sq.sqrt();
        let seg_size = |i: usize| {
            let r = segs[i].bounding_box();
            r.width().max(r.height())
        };
        let near_size = near
            .iter()
            .filter(|(m, _)| m.distance_sq.sqrt() <= best + 4.0 * (1e-9 + rounding(p)))
            .map(|(_, i)| seg_size(*i))
            .fold(seg_size(*i_near), f64::min);
        let matches = |q: Point, i: usize| {
            let d = p.distance(q);
            let slack = 1e-6 * (1.0 + seg_size(i).min(near_size)) + rounding(p);
            (!endpoints_apart(p, q, seg_size(i)) || d <= 2.0 * fit[i]) && d <= best + 2.0 * fit[i] + slack
        };
        let mut locations: Vec<_> =
            near.iter().filter(|(n, i)| matches(segs[*i].eval(n.t), *i)).map(|(n, i)| (*i as f64 + n.t, along(*i, n.t), *i)).collect();
        for (i, s) in segs.iter().enumerate() {
            if let PathSeg::Cubic(cubic) = s
                && let Some((a, b)) = cubic_crossing(*cubic)
                && matches(cubic.eval(a), i)
            {
                locations.extend([a, b].map(|t| (i as f64 + t, along(i, t), i)));
            }
        }
        // Nearby ends at a segment joint, or at a closed curve's seam, are one location. Matches
        // with a whole segment between them are separate visits, unless the curve between them
        // is no longer than rounding.
        // A run of matches on neighboring segments (several short spans leaving the point) is
        // one location.
        locations.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut kept: Vec<(f64, f64, usize)> = vec![];
        let mut previous: Option<(f64, f64, usize)> = None;
        for l in locations {
            // On neighboring segments, or at one place on the same segment.
            let joint = |b: (f64, f64, usize)| l.2.abs_diff(b.2) == 1 || (l.2 == b.2 && (l.0 - b.0).abs() <= 1e-6);
            let same = kept.last().is_some_and(|k| {
                let gap = (l.1 - k.1).abs();
                gap <= 4.0 * (1e-9 + rounding(p)) || (previous.is_some_and(joint) && gap <= 4.0 * tolerance)
            });
            if !same {
                kept.push(l);
            }
            previous = Some(l);
        }
        let mut locations = kept;
        if ring && locations.len() > 1 && (total - (locations.last()?.1 - locations.first()?.1)).abs() <= 4.0 * tolerance {
            locations.pop();
        }
        Some((*i_near as f64 + n.t, locations))
    };
    let mut ambiguous = false;
    let bounds = if closed && ring {
        let (_, locations) = at(from)?;
        // Two vertex records at a point off the curve do not close it: the edge can't be drawn.
        if !one_vertex && (locations.is_empty() || (from != to && at(to)?.1.is_empty())) {
            return None;
        }
        ambiguous = locations.len() > 1;
        None
    } else if closed {
        let (_, locations) = at(from)?;
        if let [a, b] = locations.as_slice() {
            Some((a.0, b.0))
        } else {
            ambiguous = locations.len() > 2;
            None
        }
    } else {
        let ((ga, a), (gb, b)) = (at(from)?, at(to)?);
        ambiguous = a.len() > 1 || b.len() > 1;
        if ring {
            Some((ga, gb))
        } else {
            // On an open curve the edge runs from `from` to `to` in its sense: pick matches of
            // its ends that lie in that order: the nearest match of each when they do, else the
            // match of `to` closest to `from`. None in that order: the edge comes in straight.
            let follows = |s: f64, e: f64| if back { e <= s } else { e >= s };
            let end = |s: f64| {
                if follows(s, gb) {
                    return Some(gb);
                }
                b.iter().map(|l| l.0).filter(|e| follows(s, *e)).min_by(|x, y| (x - s).abs().total_cmp(&(y - s).abs()))
            };
            let pair = std::iter::once(ga).chain(a.iter().map(|l| l.0)).find_map(|s| end(s).map(|e| (s, e)))?;
            Some(pair)
        }
    };
    let Some((ga, gb)) = bounds else {
        return Some((if back { full.reverse_subpaths() } else { full.clone() }, ambiguous));
    };
    let (lo, hi) = if back { (gb, ga) } else { (ga, gb) };
    let pieces =
        if lo <= hi || !ring { piece(segs, lo.min(hi), hi.max(lo)) } else { [piece(segs, lo, segs.len() as f64), piece(segs, 0.0, hi)].concat() };
    let pieces: Vec<PathSeg> = if back { pieces.iter().rev().map(PathSeg::reverse).collect() } else { pieces };
    // One subpath: each piece goes on from where the last ended, across a seam whose two ends
    // differ by rounding.
    let mut part = BezPath::new();
    part.move_to(pieces.first()?.start());
    for s in &pieces {
        part.push(s.as_path_el());
    }
    Some((part, ambiguous))
}

/// The parts of `segs` from `lo` to `hi`, counted in segments (2.5: halfway along the third).
fn piece(segs: &[PathSeg], lo: f64, hi: f64) -> Vec<PathSeg> {
    let mut out = vec![];
    for (i, s) in segs.iter().enumerate() {
        let (t0, t1) = ((lo - i as f64).max(0.0), (hi - i as f64).min(1.0));
        if t1 > t0 {
            out.push(s.subsegment(t0..t1));
        }
    }
    out
}
