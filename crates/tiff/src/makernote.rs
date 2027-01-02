//! Maker-note IFD helpers.
//!
//! Most vendors store their maker note (Exif tag 37500) as a TIFF IFD, but each uses its own header,
//! byte order and *offset base* (what stored value offsets are relative to). The header layouts here
//! follow the public descriptions in the ExifTool tag documentation (`MakerNotes` table) and the
//! vendors' own published notes; no third-party code was consulted.

use crate::{ByteOrder, Ifd, ParseOptions, parse_ifd_at};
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

/// Locate and parse the maker note stored at absolute `offset` (length `len`) inside `data`, the buffer whose
/// start is the enclosing TIFF header. `order` is the enclosing stream's byte order. `make` (the Exif Make) is
/// used only as a hint for header-less notes. Returns `None` for unknown or unparsable notes.
pub fn parse_makernote(data: &[u8], offset: u64, len: u64, order: ByteOrder, make: &str) -> Option<MakerNote> {
    parse_note(data, offset, len, order, make, false)
}

/// Inspect a maker note and its optional PreviewIFD with exhaustive directory checks.
/// An unrecognized note or incomplete directory cannot establish preview coverage.
pub fn inventory_makernote(data: &[u8], offset: u64, len: u64, order: ByteOrder, make: &str) -> Option<(MakerNote, Option<Ifd>)> {
    let note = parse_note(data, offset, len, order, make, true)?;
    let nikon = matches!(note.kind, MakerNoteKind::NikonV1 | MakerNoteKind::NikonV3);
    let preview = if let Some(entry) = note.ifd.get(0x0011) {
        // Other vendors reuse this tag for settings. Only follow it outside Nikon
        // when it actually resolves to a directory, as in the RAW preview reader.
        let at = note.ifd.u64(0x0011).and_then(|off| note.base.checked_add(off));
        let opts = ParseOptions::default();
        if nikon {
            if entry.count() != 1 {
                return None;
            }
            Some(crate::reader::inventory_ifd(data, at?, note.order, note.base, &opts).ok()?)
        } else if let Some(at) = at
            && parse_ifd_at(data, at, note.order, note.base, false, &opts).is_ok()
        {
            Some(crate::reader::inventory_ifd(data, at, note.order, note.base, &opts).ok()?)
        } else {
            None
        }
    } else {
        None
    };
    Some((note, preview))
}

fn parse_note(data: &[u8], offset: u64, len: u64, order: ByteOrder, make: &str, strict: bool) -> Option<MakerNote> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(usize::try_from(len).ok()?)?;
    let end = if strict { end } else { end.min(data.len()) };
    let note = data.get(start..end)?;
    let order_at = |i: usize| match note.get(i..i + 2) {
        Some(b"II") => Some(ByteOrder::Little),
        Some(b"MM") => Some(ByteOrder::Big),
        _ => None,
    };
    // A fixed value budget: a maker note is at most tens of kilobytes of values in any honest file, and
    // computing the budget from the buffer's length multiplies the file length (a hostile entry in a
    // sparse header-read buffer, where the buffer holds the file's logical size but only a few
    // kilobytes are loaded, would decode allocations no actual data backs).
    let opts = ParseOptions { max_ifds: 64, max_depth: 3, value_budget: Some(1 << 20), ..Default::default() };
    let try_parse = |kind: MakerNoteKind, ifd_at: u64, base: u64, ord: ByteOrder| -> Option<MakerNote> {
        let ifd = if strict {
            // The directory itself belongs to the note. Its values may live
            // elsewhere in the enclosing TIFF, so keep the full buffer for them.
            let relative = usize::try_from(ifd_at).ok()?.checked_sub(start)?;
            let count = usize::from(ord.read_u16(note, relative)?);
            note.get(relative..relative.checked_add(6 + count * 12)?)?;
            crate::reader::inventory_ifd(data, ifd_at, ord, base, &opts).ok()?
        } else {
            parse_ifd_at(data, ifd_at, ord, base, false, &opts).ok()?.0
        };
        (!ifd.entries.is_empty()).then_some(MakerNote { kind, order: ord, base, ifd })
    };
    if note.starts_with(b"Nikon\0") {
        if note.get(6) == Some(&1) {
            return try_parse(MakerNoteKind::NikonV1, offset + 8, 0, order);
        }
        let ord = order_at(10)?;
        let ifd_rel = ord.read_u32(note, 14)? as u64;
        let base = offset + 10;
        return try_parse(MakerNoteKind::NikonV3, base + ifd_rel, base, ord);
    }
    if note.starts_with(b"FUJIFILM") || note.starts_with(b"GENERALE") {
        let rel = ByteOrder::Little.read_u32(note, 8)? as u64;
        return try_parse(MakerNoteKind::Fujifilm, offset + rel, offset, ByteOrder::Little);
    }
    if note.starts_with(b"OLYMPUS\0") || note.starts_with(b"OM SYSTEM\0") {
        let (ord_at, ifd_at) = if note.starts_with(b"OM SYSTEM\0") { (12, 16) } else { (8, 12) };
        let ord = order_at(ord_at).unwrap_or(order);
        return try_parse(MakerNoteKind::OlympusNew, offset + ifd_at, offset, ord);
    }
    for p in [b"OLYMP\0", b"EPSON\0", b"MINOL\0", b"CAMER\0", b"SANYO\0"] {
        if note.starts_with(p) {
            return try_parse(MakerNoteKind::OlympusOld, offset + 8, 0, order);
        }
    }
    if note.starts_with(b"Panasonic\0") {
        return try_parse(MakerNoteKind::Panasonic, offset + 12, 0, order);
    }
    if note.starts_with(b"AOC\0") {
        let ord = order_at(4).unwrap_or(order);
        return try_parse(MakerNoteKind::PentaxAoc, offset + 6, 0, ord);
    }
    if note.starts_with(b"PENTAX \0") {
        let ord = order_at(8).unwrap_or(order);
        return try_parse(MakerNoteKind::Pentax, offset + 10, offset, ord);
    }
    if note.starts_with(b"SONY") || note.starts_with(b"VHAB     \0") {
        let sony = try_parse(MakerNoteKind::Sony, offset + 12, 0, order);
        if strict || sony.is_some() {
            return sony;
        }
    }
    // Offsets count from the note's start. `MakerNoteKind` has no entry for this layout, and readers take
    // `Plain` for camera fields it does not have, so only the exhaustive walk opens it.
    if strict && note.starts_with(b"Apple iOS\0") {
        return try_parse(MakerNoteKind::Plain, offset + 14, offset, order_at(12)?);
    }
    let _ = make;
    try_parse(MakerNoteKind::Plain, offset, 0, order)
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
