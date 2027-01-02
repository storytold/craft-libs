//! Maker-note IFD helpers.
//!
//! Most vendors store their maker note (Exif tag 37500) as a TIFF IFD, but each uses its own header,
//! byte order and *offset base* (what stored value offsets are relative to). The header layouts here
//! follow the public descriptions in the ExifTool tag documentation (`MakerNotes` table) and the
//! vendors' own published notes; no third-party code was consulted.

use std::ops::Range;

use crate::{ByteOrder, Ifd, ParseOptions, directory_entries, entry_span, parse_ifd_at, tags};
use serde::{Deserialize, Serialize};

/// Maker-note dialects we know how to locate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MakerNoteKind {
    /// Plain IFD at the start of the note, offsets relative to the enclosing TIFF header (Canon, many others).
    Plain,
    /// `Nikon\0` + version + embedded TIFF header at +10; offsets relative to that header.
    NikonV3,
    /// `Nikon\0\x01\0`: IFD at +8, offsets relative to the enclosing TIFF header.
    NikonV1,
    /// `SONY DSC `/`SONY CAM `/`SONY MOBILE` etc.: 12-byte header, offsets relative to the TIFF header.
    Sony,
    /// `FUJIFILM` + LE u32 IFD offset; little-endian, offsets relative to the note start.
    Fujifilm,
    /// `OLYMPUS\0` + byte order + version: IFD at +12, offsets relative to the note start.
    OlympusNew,
    /// `OLYMP\0` / `EPSON\0` etc.: IFD at +8, offsets relative to the TIFF header.
    OlympusOld,
    /// `Panasonic\0\0\0`: IFD at +12, offsets relative to the TIFF header.
    Panasonic,
    /// `AOC\0` + byte order: IFD at +6, offsets relative to the TIFF header.
    PentaxAoc,
    /// `PENTAX \0` + byte order: IFD at +10, offsets relative to the note start.
    Pentax,
}

/// A parsed maker-note IFD.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MakerNote {
    pub kind: MakerNoteKind,
    pub order: ByteOrder,
    /// Absolute offset that stored value offsets are relative to.
    pub base: u64,
    pub ifd: Ifd,
}

/// Where a note's IFD may be: its dialect, the IFD's absolute offset, the offset base and the byte order.
#[derive(Clone, Copy)]
struct Layout {
    kind: MakerNoteKind,
    ifd_at: u64,
    base: u64,
    order: ByteOrder,
}

/// The bytes at the start of a note that [`layouts`] looks at: the longest header (Nikon's, with its embedded TIFF
/// header).
const HEADER_LEN: u64 = 18;

/// The limits every maker note is parsed with. A fixed value budget: a maker note is at most tens of kilobytes of
/// values in any honest file, and computing the budget from the buffer's length multiplies the file length (a
/// hostile entry in a sparse header-read buffer, where the buffer holds the file's logical size but only a few
/// kilobytes are loaded, would decode allocations no actual data backs).
fn note_options() -> ParseOptions {
    ParseOptions { max_ifds: 64, max_depth: 3, value_budget: Some(1 << 20), ..Default::default() }
}

/// The note stored at absolute `offset` (length `len`, cut to the data).
fn note_bytes(data: &[u8], offset: u64, len: u64) -> Option<&[u8]> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(usize::try_from(len).ok()?)?.min(data.len());
    data.get(start..end)
}

/// The layouts to try for `note` (stored at absolute `offset`), in order: the one its header names, and for a Sony
/// header a plain IFD after it. `order` is the enclosing stream's byte order.
fn layouts(note: &[u8], offset: u64, order: ByteOrder) -> [Option<Layout>; 2] {
    let order_at = |i: usize| match note.get(i..i + 2) {
        Some(b"II") => Some(ByteOrder::Little),
        Some(b"MM") => Some(ByteOrder::Big),
        _ => None,
    };
    let one = |kind: MakerNoteKind, ifd_at: u64, base: u64, order: ByteOrder| [Some(Layout { kind, ifd_at, base, order }), None];
    if note.starts_with(b"Nikon\0") {
        if note.get(6) == Some(&1) {
            return one(MakerNoteKind::NikonV1, offset + 8, 0, order);
        }
        let Some((ord, ifd_rel)) = order_at(10).and_then(|ord| Some((ord, ord.read_u32(note, 14)?))) else { return [None, None] };
        let base = offset + 10;
        return one(MakerNoteKind::NikonV3, base + u64::from(ifd_rel), base, ord);
    }
    if note.starts_with(b"FUJIFILM") || note.starts_with(b"GENERALE") {
        let Some(rel) = ByteOrder::Little.read_u32(note, 8) else { return [None, None] };
        return one(MakerNoteKind::Fujifilm, offset + u64::from(rel), offset, ByteOrder::Little);
    }
    if note.starts_with(b"OLYMPUS\0") || note.starts_with(b"OM SYSTEM\0") {
        let (ord_at, ifd_at) = if note.starts_with(b"OM SYSTEM\0") { (12, 16) } else { (8, 12) };
        let ord = order_at(ord_at).unwrap_or(order);
        return one(MakerNoteKind::OlympusNew, offset + ifd_at, offset, ord);
    }
    for p in [b"OLYMP\0", b"EPSON\0", b"MINOL\0", b"CAMER\0", b"SANYO\0"] {
        if note.starts_with(p) {
            return one(MakerNoteKind::OlympusOld, offset + 8, 0, order);
        }
    }
    if note.starts_with(b"Panasonic\0") {
        return one(MakerNoteKind::Panasonic, offset + 12, 0, order);
    }
    if note.starts_with(b"AOC\0") {
        let ord = order_at(4).unwrap_or(order);
        return one(MakerNoteKind::PentaxAoc, offset + 6, 0, ord);
    }
    if note.starts_with(b"PENTAX \0") {
        let ord = order_at(8).unwrap_or(order);
        return one(MakerNoteKind::Pentax, offset + 10, offset, ord);
    }
    let plain = Layout { kind: MakerNoteKind::Plain, ifd_at: offset, base: 0, order };
    if note.starts_with(b"SONY") || note.starts_with(b"VHAB     \0") {
        return [Some(Layout { kind: MakerNoteKind::Sony, ifd_at: offset + 12, base: 0, order }), Some(plain)];
    }
    [Some(plain), None]
}

/// Locate and parse the maker note stored at absolute `offset` (length `len`) inside `data`, the buffer whose
/// start is the enclosing TIFF header. `order` is the enclosing stream's byte order. `make` (the Exif Make) is
/// used only as a hint for header-less notes. Returns `None` for unknown or unparsable notes.
pub fn parse_makernote(data: &[u8], offset: u64, len: u64, order: ByteOrder, make: &str) -> Option<MakerNote> {
    let note = note_bytes(data, offset, len)?;
    let opts = note_options();
    let _ = make;
    layouts(note, offset, order).into_iter().flatten().find_map(|l| {
        let (ifd, _) = parse_ifd_at(data, l.ifd_at, l.order, l.base, false, &opts).ok()?;
        (!ifd.entries.is_empty()).then_some(MakerNote { kind: l.kind, order: l.order, base: l.base, ifd })
    })
}

/// The ranges of `data` that [`parse_makernote`] reads for the note at `offset` and `loaded` says are missing, for
/// a buffer of the file's length that holds only part of its bytes. The steps are the note's header, then for each
/// layout the parser tries the IFD's entry count, its entries, and the out-of-line values of the entries it keeps
/// (chosen by the parser's own rules: [`directory_entries`], [`entry_span`] and its value budget). Each step is
/// placed by the bytes of the one before, so only the first missing step is named. Empty once every step is
/// loaded: the parser then gives what it gives for the whole file, whatever fills the rest of the buffer.
///
/// `None` when the note's IFD holds a child-IFD pointer (`SubIFDs`, Exif, GPS or Interop), which the parser
/// follows and this does not.
pub fn makernote_reads(data: &[u8], offset: u64, len: u64, order: ByteOrder, loaded: impl Fn(Range<u64>) -> bool) -> Option<Vec<Range<u64>>> {
    let end = |start: u64, len: u64| start.saturating_add(len).min(data.len() as u64);
    let missing = |r: Range<u64>| (r.start < r.end && !loaded(r.clone())).then_some(vec![r]);
    if let Some(head) = missing(offset..end(offset, len.min(HEADER_LEN))) {
        return Some(head);
    }
    let Some(note) = note_bytes(data, offset, len) else { return Some(Vec::new()) };
    let opts = note_options();
    for l in layouts(note, offset, order).into_iter().flatten() {
        if let Some(count) = missing(l.ifd_at..end(l.ifd_at, 2)) {
            return Some(count);
        }
        let Ok(dir) = directory_entries(data, l.ifd_at, l.order, false, opts.max_entries) else { continue };
        // (the next-IFD pointer after the entries is not part of the note the parser returns)
        let table = l.ifd_at.saturating_add(2);
        if let Some(entries) = missing(table..end(table, dir.read() as u64 * 12)) {
            return Some(entries);
        }
        let mut budget = opts.budget_for(data.len());
        let mut kept = Vec::new();
        for p in dir.positions() {
            let Some(span) = entry_span(data, p, l.order, false, l.base) else { continue };
            if span.len > budget {
                continue;
            }
            budget -= span.len;
            kept.push(span);
        }
        if kept.is_empty() {
            continue;
        }
        if kept.iter().any(|span| matches!(span.tag, tags::SUB_IFDS | tags::EXIF_IFD | tags::GPS_IFD | tags::INTEROP_IFD)) {
            return None;
        }
        // (a value that fits its entry was loaded with the entries)
        return Some(kept.iter().filter(|span| span.len > 4).filter_map(|span| missing(span.start..span.start + span.len)).flatten().collect());
    }
    Some(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IfdBuilder, TiffWriter, Value, tags};

    /// Build a TIFF whose Exif IFD carries `note` as the maker note, return (bytes, note offset, len).
    fn with_note(order: ByteOrder, note: Vec<u8>) -> (Vec<u8>, u64, u64) {
        let mut exif = IfdBuilder::new();
        exif.set(tags::MAKER_NOTE, Value::Undefined(note));
        let mut ifd0 = IfdBuilder::new();
        ifd0.set(tags::MAKE, Value::Ascii("Test".into()));
        ifd0.set_child(tags::EXIF_IFD, exif);
        let bytes = TiffWriter { order, bigtiff: false }.write(&[ifd0]).unwrap();
        let t = crate::Tiff::parse(&bytes).unwrap();
        let e = t.exif().unwrap().get(tags::MAKER_NOTE).unwrap();
        let (off, len) = (e.offset, e.count() as u64);
        (bytes, off, len)
    }

    /// An IFD with one SHORT entry (tag 1, value 7) and one out-of-line LONG[2] entry at `rel` (relative to base).
    fn tiny_ifd(order: ByteOrder, rel_values: u32) -> Vec<u8> {
        let mut v = Vec::new();
        order.put_u16(&mut v, 2);
        order.put_u16(&mut v, 1);
        order.put_u16(&mut v, 3);
        order.put_u32(&mut v, 1);
        order.put_u16(&mut v, 7);
        order.put_u16(&mut v, 0);
        order.put_u16(&mut v, 2);
        order.put_u16(&mut v, 4);
        order.put_u32(&mut v, 2);
        order.put_u32(&mut v, rel_values);
        order.put_u32(&mut v, 0);
        v
    }

    #[test]
    fn nikon_v3_uses_embedded_header_base() {
        for order in [ByteOrder::Little, ByteOrder::Big] {
            let mut note = b"Nikon\0\x02\x10\0\0".to_vec();
            let hdr_at = note.len();
            note.extend_from_slice(if order == ByteOrder::Little { b"II" } else { b"MM" });
            order.put_u16(&mut note, 42);
            order.put_u32(&mut note, 8);
            // IFD at +8 (relative to embedded header), values after IFD: 8 + 2 + 24 + 4 = 38
            note.extend(tiny_ifd(order, 38));
            order.put_u32(&mut note, 111);
            order.put_u32(&mut note, 222);
            let (bytes, off, len) = with_note(order, note);
            let m = parse_makernote(&bytes, off, len, order, "NIKON CORPORATION").unwrap();
            assert_eq!(m.kind, MakerNoteKind::NikonV3);
            assert_eq!(m.base, off + hdr_at as u64);
            assert_eq!(m.ifd.u32(1), Some(7));
            assert_eq!(m.ifd.u64s(2).unwrap(), vec![111, 222]);
        }
    }

    #[test]
    fn fujifilm_offsets_relative_to_note() {
        let mut note = b"FUJIFILM".to_vec();
        ByteOrder::Little.put_u32(&mut note, 12);
        // IFD at 12 (relative to note), values at 12 + 30 = 42
        note.extend(tiny_ifd(ByteOrder::Little, 42));
        ByteOrder::Little.put_u32(&mut note, 5);
        ByteOrder::Little.put_u32(&mut note, 6);
        // enclosing file is big-endian: Fuji notes are always little-endian
        let (bytes, off, len) = with_note(ByteOrder::Big, note);
        let m = parse_makernote(&bytes, off, len, ByteOrder::Big, "FUJIFILM").unwrap();
        assert_eq!(m.kind, MakerNoteKind::Fujifilm);
        assert_eq!(m.order, ByteOrder::Little);
        assert_eq!(m.ifd.u64s(2).unwrap(), vec![5, 6]);
    }

    /// Load into a buffer of `fill` bytes what [`makernote_reads`] names for the note at `offset`, round by round,
    /// until it names nothing. Returns the buffer and the number of bytes loaded.
    fn load_reads(file: &[u8], offset: u64, len: u64, order: ByteOrder, fill: u8) -> (Vec<u8>, usize) {
        let mut buf = vec![fill; file.len()];
        let mut have = vec![false; file.len()];
        for _ in 0..8 {
            let reads = makernote_reads(&buf, offset, len, order, |r| have[r.start as usize..r.end as usize].iter().all(|&h| h)).unwrap();
            if reads.is_empty() {
                return (buf, have.iter().filter(|&&h| h).count());
            }
            for r in reads {
                let r = r.start as usize..r.end as usize;
                buf[r.clone()].copy_from_slice(&file[r.clone()]);
                have[r].fill(true);
            }
        }
        panic!("the reads did not end");
    }

    /// A buffer holding only the ranges [`makernote_reads`] names parses to the note the whole file gives, whatever
    /// fills the rest: a Sony note whose IFD is after its header and one that is only a header (its IFD and values
    /// beyond the note's own bytes), a Sony header without a readable IFD (read as a plain one), a Nikon and a
    /// Fujifilm note with their own offset bases, and a value stored far from its note.
    #[test]
    fn a_note_parses_the_same_from_the_ranges_its_reads_name() {
        let le = ByteOrder::Little;
        let values = |order: ByteOrder| {
            let mut v = Vec::new();
            order.put_u32(&mut v, 111);
            order.put_u32(&mut v, 222);
            v
        };
        /// A file, its note's offset and length and the stream's byte order; `small` when the note is a small
        /// part of the file.
        struct Case {
            name: &'static str,
            file: Vec<u8>,
            off: u64,
            len: u64,
            order: ByteOrder,
            small: bool,
        }
        let mut cases = Vec::new();
        let mut case = |name, file, off, len, order, small| cases.push(Case { name, file, off, len, order, small });
        // "SONY DSC " + IFD + values, all inside the note (the values' file offset is not known until it is placed)
        let sony = |at: u32| [b"SONY DSC \0\0\0".to_vec(), tiny_ifd(le, at + 12 + 30), values(le)].concat();
        let (mut file, off, len) = with_note(le, sony(0));
        file[off as usize..(off + len) as usize].copy_from_slice(&sony(off as u32));
        file.resize(file.len() + 4096, 0x55);
        case("sony", file.clone(), off, len, le, true);
        // the same bytes declared as a 12-byte note: the IFD and its values lie outside it
        case("sony, header only", file.clone(), off, 12, le, true);
        // the value 2000 bytes on, in the padding
        let far = file.len() - 2096;
        file[off as usize..(off + len) as usize].copy_from_slice(&[b"SONY DSC \0\0\0".to_vec(), tiny_ifd(le, far as u32), values(le)].concat());
        file[far..far + 8].copy_from_slice(&[7, 0, 0, 0, 9, 0, 0, 0]);
        case("sony, far value", file, off, len, le, true);
        // no header: a plain IFD at the note's start, its values at a file offset 10 bytes past it
        let plain = |at: u32| [tiny_ifd(le, at + 40), vec![0; 10], values(le)].concat();
        let (mut file, off, len) = with_note(le, plain(0));
        file[off as usize..(off + len) as usize].copy_from_slice(&plain(off as u32));
        file.resize(file.len() + 4096, 0x55);
        case("plain", file, off, len, le, true);
        // a Sony header with an empty IFD after it: the parser then reads the note as a plain IFD at its start, whose
        // entry count is the header's "SO", so it reads on to the end of the file
        let entry = [7, 0, 1, 0, 1, 0, 0, 0, 9, 0, 0, 0]; // tag 7: one BYTE, at the third entry of the plain IFD
        let (file, off, len) = with_note(le, [b"SONY DSC \0\0\0".to_vec(), vec![0; 14], entry.to_vec()].concat());
        case("sony header, plain IFD", file, off, len, le, false);
        for order in [ByteOrder::Little, ByteOrder::Big] {
            let mut note = b"Nikon\0\x02\x10\0\0".to_vec();
            note.extend_from_slice(if order == ByteOrder::Little { b"II" } else { b"MM" });
            order.put_u16(&mut note, 42);
            order.put_u32(&mut note, 8);
            note.extend(tiny_ifd(order, 38));
            note.extend(values(order));
            let (mut file, off, len) = with_note(order, note);
            file.resize(file.len() + 4096, 0x55);
            case("nikon", file, off, len, order, true);
        }
        let mut note = b"FUJIFILM".to_vec();
        le.put_u32(&mut note, 12);
        note.extend(tiny_ifd(le, 42));
        note.extend(values(le));
        let (mut file, off, len) = with_note(ByteOrder::Big, note);
        file.resize(file.len() + 4096, 0x55);
        case("fujifilm", file, off, len, ByteOrder::Big, true);
        for Case { name, file, off, len, order, small } in cases {
            let whole = parse_makernote(&file, off, len, order, "");
            assert!(whole.is_some(), "{name}: the fixture's note parses");
            for fill in [0, 0xff] {
                let (buf, loaded) = load_reads(&file, off, len, order, fill);
                assert_eq!(parse_makernote(&buf, off, len, order, ""), whole, "{name}, other bytes {fill}");
                assert!(!small || loaded < file.len() / 2, "{name}: {loaded} of {} bytes loaded", file.len());
            }
        }
    }

    /// The parser follows a child-IFD pointer in a note's IFD to wherever it points; the reads do not say where,
    /// so there are none to rely on.
    #[test]
    fn a_note_with_a_child_ifd_pointer_has_no_known_reads() {
        let order = ByteOrder::Little;
        let mut note = b"SONY DSC \0\0\0".to_vec();
        order.put_u16(&mut note, 1);
        order.put_u16(&mut note, tags::EXIF_IFD);
        order.put_u16(&mut note, 4);
        order.put_u32(&mut note, 1);
        order.put_u32(&mut note, 8);
        order.put_u32(&mut note, 0);
        let (file, off, len) = with_note(order, note);
        assert!(parse_makernote(&file, off, len, order, "SONY").is_some());
        assert_eq!(makernote_reads(&file, off, len, order, |_| true), None);
    }

    /// A maker note's value budget is fixed, not computed from the length of the buffer it sits in:
    /// an entry claiming more than the note budget (here 2 MB) is dropped, a fitting one is read. In a
    /// sparse header read the buffer holds the file's logical size while only kilobytes were loaded,
    /// so a length-scaled budget would let an unrelated entry decode megabytes of zeros (see the focus
    /// reader, try_read_exif_with).
    #[test]
    fn a_note_entry_past_the_fixed_value_budget_is_dropped() {
        let order = ByteOrder::Little;
        let mut note = b"SONY DSC \0\0\0".to_vec();
        // the Sony IFD directly after the 12-byte header, one fitting BYTE entry and a decoy
        // BYTE[2 MB] entry pointing into the file's own (zero-filled) body
        order.put_u16(&mut note, 2);
        order.put_u16(&mut note, 0x201b);
        order.put_u16(&mut note, 1);
        order.put_u32(&mut note, 1);
        note.extend([3, 0, 0, 0]);
        order.put_u16(&mut note, 0x9900);
        order.put_u16(&mut note, 1);
        order.put_u32(&mut note, 2 << 20);
        order.put_u32(&mut note, 200);
        order.put_u32(&mut note, 0);
        let mut bytes = note.clone();
        bytes.resize(200 + (2 << 20), 0); // the decoy's value range is inside the real bytes
        let m = parse_makernote(&bytes, 0, note.len() as u64, order, "SONY").unwrap();
        assert_eq!(m.kind, MakerNoteKind::Sony);
        assert!(m.ifd.get(0x201b).is_some(), "the fitting entry is read");
        assert!(m.ifd.get(0x9900).is_none(), "the decoy is dropped by the value budget");
    }
}
