//! Minimal SFNT (TrueType / OpenType / collection) header reader for font discovery: reads only
//! the table directory, `name` and `OS/2` of each face, so scanning a system font folder does not
//! load whole files.

use std::io::{Read, Seek, SeekFrom};

/// The tables skrifa reads glyph outlines from: TrueType, CFF, CFF2 and VARC. The renderer draws
/// no glyph of a face that has none of them, such as a face with bitmaps only or with its outlines
/// in Apple's `hvgl` table.
const OUTLINE_TABLES: [&[u8; 4]; 4] = [b"glyf", b"CFF ", b"CFF2", b"VARC"];

/// Names and style attributes of one face in a font file.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceNames {
    pub index: u32,
    pub family: String,
    pub style: String,
    pub full_name: String,
    pub weight: u16,
    pub italic: bool,
}

fn be16(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*b.get(o)?, *b.get(o + 1)?]))
}
fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*b.get(o)?, *b.get(o + 1)?, *b.get(o + 2)?, *b.get(o + 3)?]))
}

fn read_at<R: Read + Seek>(r: &mut R, off: u64, len: usize) -> Option<Vec<u8>> {
    if len > 4 << 20 {
        return None;
    }
    r.seek(SeekFrom::Start(off)).ok()?;
    let mut v = vec![0u8; len];
    r.read_exact(&mut v).ok()?;
    Some(v)
}

/// Read the names of every face in a font file (a single font or a collection). Faces with none
/// of the `OUTLINE_TABLES` are left out.
pub fn read_faces<R: Read + Seek>(r: &mut R) -> Vec<FaceNames> {
    let Some(head) = read_at(r, 0, 12) else { return Vec::new() };
    let offsets: Vec<u32> = if &head[0..4] == b"ttcf" {
        let n = be32(&head, 8).unwrap_or(0).min(256) as usize;
        let Some(t) = read_at(r, 12, n * 4) else { return Vec::new() };
        (0..n).filter_map(|i| be32(&t, i * 4)).collect()
    } else {
        vec![0]
    };
    offsets.iter().enumerate().filter_map(|(i, &o)| read_face(r, o as u64, i as u32)).collect()
}

/// Names from in-memory font data.
pub fn read_faces_bytes(data: &[u8]) -> Vec<FaceNames> {
    read_faces(&mut std::io::Cursor::new(data))
}

fn read_face<R: Read + Seek>(r: &mut R, off: u64, index: u32) -> Option<FaceNames> {
    let h = read_at(r, off, 12)?;
    let tag = &h[0..4];
    if tag != [0, 1, 0, 0] && tag != b"OTTO" && tag != b"true" {
        return None;
    }
    let n = be16(&h, 4)? as usize;
    let dir = read_at(r, off + 12, n * 16)?;
    if !dir.as_chunks::<16>().0.iter().any(|rec| OUTLINE_TABLES.iter().any(|t| rec.starts_with(*t))) {
        return None;
    }
    let mut name = None;
    let mut os2 = None;
    for i in 0..n {
        let rec = &dir[i * 16..i * 16 + 16];
        let (o, l) = (be32(rec, 8)? as u64, be32(rec, 12)? as usize);
        match &rec[0..4] {
            b"name" => name = Some((o, l)),
            b"OS/2" => os2 = Some((o, l)),
            _ => {}
        }
    }
    let (no, nl) = name?;
    let nb = read_at(r, no, nl)?;
    let get = |id: u16| name_string(&nb, id);
    let family = get(16).or_else(|| get(1))?;
    let style = get(17).or_else(|| get(2)).unwrap_or_else(|| "Regular".into());
    let full_name = get(4).unwrap_or_else(|| format!("{family} {style}"));
    let (mut weight, mut italic) = (400u16, false);
    if let Some((oo, ol)) = os2
        && let Some(ob) = read_at(r, oo, ol.min(78))
    {
        weight = be16(&ob, 4).unwrap_or(400);
        italic = be16(&ob, 62).is_some_and(|fs| fs & 1 != 0);
    }
    let sl = style.to_ascii_lowercase();
    italic |= sl.contains("italic") || sl.contains("oblique");
    Some(FaceNames { index, family, style, full_name, weight, italic })
}

/// A name-table string by id, preferring Windows Unicode English, then any Unicode, then Mac Roman.
fn name_string(b: &[u8], id: u16) -> Option<String> {
    let count = be16(b, 2)? as usize;
    let storage = be16(b, 4)? as usize;
    let mut best: Option<(u8, String)> = None;
    // Byte ranges already found blank, keyed by (UTF-16, offset parity, range start)
    // and valued by range end, with overlapping ranges merged into one entry. A blank
    // record does not advance best, so without this thousands of records
    // pointing at overlapping ranges of one huge whitespace string would each decode it
    // again. Only the parts of a range not already known blank are scanned, so the total
    // blank scanning in one call is bounded by the table size, however the ranges shift
    // or grow. Parity is part of the key: UTF-16 units starting at an odd offset are
    // different characters from the units at the even offset before it.
    let mut blank: std::collections::BTreeMap<(bool, usize, usize), usize> = std::collections::BTreeMap::new();
    for i in 0..count {
        let r = 6 + i * 12;
        // A truncated record header ends the records; names already found are kept.
        let (Some(plat), Some(enc), Some(lang), Some(nid), Some(len), Some(off)) =
            (be16(b, r), be16(b, r + 2), be16(b, r + 4), be16(b, r + 6), be16(b, r + 8), be16(b, r + 10))
        else {
            break;
        };
        let (len, off) = (len as usize, off as usize);
        if nid != id {
            continue;
        }
        let rank = match plat {
            3 if enc == 1 || enc == 10 => {
                if best.as_ref().is_some_and(|(current, _)| *current <= if lang == 0x409 { 0 } else { 1 }) {
                    continue;
                }
                if lang == 0x409 { 0 } else { 1 }
            }
            0 => {
                if best.as_ref().is_some_and(|(current, _)| *current <= 2) {
                    continue;
                }
                2
            }
            1 if enc == 0 => {
                if best.as_ref().is_some_and(|(current, _)| *current <= 3) {
                    continue;
                }
                3
            }
            _ => continue,
        };
        // Only decode a record that can improve the selected name. A hostile name table may
        // point thousands of records at the same huge string.
        // A record whose string runs outside the table is damaged: skip it, keeping any
        // valid name already found.
        let Some(raw) = b.get(storage + off..storage + off + len) else { continue };
        // An empty record is no name: it must not replace or block a valid one. A trailing
        // odd byte of a UTF-16 string is not a unit and is ignored, as in the decode below.
        let utf16 = plat != 1;
        let end = off + if utf16 { len - len % 2 } else { len };
        if blank_range(b, storage, &mut blank, utf16, off, end) {
            continue;
        }
        let s = match plat {
            3 => {
                let u: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&u)
            }
            0 => {
                let u: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&u)
            }
            1 => raw.iter().map(|&c| if c < 128 { c as char } else { '?' }).collect(),
            _ => return None,
        };
        best = Some((rank, s));
    }
    best.map(|(_, s)| s).filter(|s| !s.trim().is_empty())
}

/// Whether the string bytes at `start..end` (offsets into the storage area) decode to
/// nothing but whitespace, remembering blank ranges in `blank` (keyed by decoding mode,
/// offset parity and range start, valued by range end) so overlapping ranges are not
/// scanned again. Only the parts not already known blank are scanned. A range that turns
/// out not blank is not remembered: it becomes the best name, and the rank check then
/// keeps later records of the same or worse rank from being scanned at all, so at most
/// one non-blank range per rank is ever scanned.
fn blank_range(
    b: &[u8],
    storage: usize,
    blank: &mut std::collections::BTreeMap<(bool, usize, usize), usize>,
    utf16: bool,
    start: usize,
    end: usize,
) -> bool {
    if start >= end {
        return true;
    }
    let parity = if utf16 { start % 2 } else { 0 };
    // The known ranges that can overlap this one are the last starting at or before it
    // and those starting inside it; known ranges never overlap each other.
    let mut pos = start;
    let mut merged_start = start;
    let mut merged_end = end;
    let mut covered: Vec<(bool, usize, usize)> = Vec::new();
    if let Some((&(known_utf16, known_parity, known_start), &known_end)) = blank.range(..=(utf16, parity, start)).next_back()
        && known_utf16 == utf16
        && known_parity == parity
        && known_end >= start
    {
        pos = pos.max(known_end);
        merged_start = known_start;
        merged_end = merged_end.max(known_end);
        covered.push((known_utf16, known_parity, known_start));
    }
    for (&(known_utf16, known_parity, known_start), &known_end) in blank.range((utf16, parity, start + 1)..) {
        if known_utf16 != utf16 || known_parity != parity || known_start > merged_end {
            break;
        }
        if known_start < end {
            if known_start > pos && !blank_bytes(b, storage + pos, storage + known_start, utf16) {
                return false;
            }
            pos = pos.max(known_end);
        }
        merged_end = merged_end.max(known_end);
        covered.push((known_utf16, known_parity, known_start));
    }
    if pos < end && !blank_bytes(b, storage + pos, storage + end, utf16) {
        return false;
    }
    for key in covered {
        blank.remove(&key);
    }
    blank.insert((utf16, parity, merged_start), merged_end);
    true
}

/// Whether every character the bytes at `start..end` decode to is whitespace, matching
/// `str::trim` on the decoded string without allocating it. No supplementary-plane
/// character is whitespace, so a surrogate unit is never blank; a Mac Roman byte of 128
/// or more decodes to `?` above and is never blank either.
fn blank_bytes(b: &[u8], start: usize, end: usize, utf16: bool) -> bool {
    let raw = &b[start..end];
    if utf16 {
        raw.as_chunks::<2>().0.iter().all(|c| char::from_u32(u16::from_be_bytes(*c) as u32).is_some_and(|c| c.is_whitespace()))
    } else {
        raw.iter().all(|&c| c < 128 && (c as char).is_whitespace())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_non_improving_name_records_are_not_decoded() {
        // The first record is the preferred Windows-English value. The second names an invalid
        // range: it must be ignored instead of making the whole name lookup fail.
        let mut table = vec![0; 30];
        table[2..4].copy_from_slice(&2u16.to_be_bytes());
        table[4..6].copy_from_slice(&30u16.to_be_bytes());
        let first = 6usize;
        table[first..first + 2].copy_from_slice(&3u16.to_be_bytes());
        table[first + 2..first + 4].copy_from_slice(&1u16.to_be_bytes());
        table[first + 4..first + 6].copy_from_slice(&0x409u16.to_be_bytes());
        table[first + 6..first + 8].copy_from_slice(&1u16.to_be_bytes());
        table[first + 8..first + 10].copy_from_slice(&4u16.to_be_bytes());
        let second = first + 12;
        table[second..second + 2].copy_from_slice(&3u16.to_be_bytes());
        table[second + 2..second + 4].copy_from_slice(&1u16.to_be_bytes());
        table[second + 4..second + 6].copy_from_slice(&0x409u16.to_be_bytes());
        table[second + 6..second + 8].copy_from_slice(&1u16.to_be_bytes());
        table[second + 8..second + 10].copy_from_slice(&u16::MAX.to_be_bytes());
        table.extend_from_slice(&[0, b'A', 0, b'B']);
        assert_eq!(name_string(&table, 1).as_deref(), Some("AB"));
    }

    #[test]
    fn a_damaged_better_ranked_name_record_keeps_the_valid_name() {
        // A valid Mac Roman record first, then a preferred Windows-English record whose
        // string range runs outside the table: the valid name is kept.
        let mut table = vec![0; 30];
        table[2..4].copy_from_slice(&2u16.to_be_bytes());
        table[4..6].copy_from_slice(&30u16.to_be_bytes());
        let first = 6usize;
        table[first..first + 2].copy_from_slice(&1u16.to_be_bytes());
        table[first + 6..first + 8].copy_from_slice(&1u16.to_be_bytes());
        table[first + 8..first + 10].copy_from_slice(&2u16.to_be_bytes());
        let second = first + 12;
        table[second..second + 2].copy_from_slice(&3u16.to_be_bytes());
        table[second + 2..second + 4].copy_from_slice(&1u16.to_be_bytes());
        table[second + 4..second + 6].copy_from_slice(&0x409u16.to_be_bytes());
        table[second + 6..second + 8].copy_from_slice(&1u16.to_be_bytes());
        table[second + 8..second + 10].copy_from_slice(&u16::MAX.to_be_bytes());
        table.extend_from_slice(b"AB");
        assert_eq!(name_string(&table, 1).as_deref(), Some("AB"));
        // A truncated trailing record header likewise keeps the valid name. Here the
        // string storage sits inside the cut-off header, so the name itself survives.
        let mut table = vec![0; second + 5];
        table[2..4].copy_from_slice(&2u16.to_be_bytes());
        table[4..6].copy_from_slice(&18u16.to_be_bytes());
        table[first..first + 2].copy_from_slice(&1u16.to_be_bytes());
        table[first + 6..first + 8].copy_from_slice(&1u16.to_be_bytes());
        table[first + 8..first + 10].copy_from_slice(&2u16.to_be_bytes());
        table[18..20].copy_from_slice(b"AB");
        assert_eq!(name_string(&table, 1).as_deref(), Some("AB"));
    }

    #[test]
    fn an_empty_better_ranked_name_record_keeps_the_valid_name() {
        // (platform, encoding, language, length, offset) records, then the string storage.
        let table = |records: &[(u16, u16, u16, u16, u16)], storage: &[u8]| {
            let mut table = vec![0; 6 + records.len() * 12];
            table[2..4].copy_from_slice(&(records.len() as u16).to_be_bytes());
            let storage_at = table.len() as u16;
            table[4..6].copy_from_slice(&storage_at.to_be_bytes());
            for (i, &(plat, enc, lang, len, off)) in records.iter().enumerate() {
                let r = 6 + i * 12;
                for (j, value) in [plat, enc, lang, 1, len, off].iter().enumerate() {
                    table[r + j * 2..r + j * 2 + 2].copy_from_slice(&value.to_be_bytes());
                }
            }
            table.extend_from_slice(storage);
            table
        };
        let mac_ab = (1, 0, 0, 2, 0);
        // A preferred Windows-English record with no string does not discard the valid name.
        let empty_windows = (3, 1, 0x409, 0, 2);
        assert_eq!(name_string(&table(&[mac_ab, empty_windows], b"AB"), 1).as_deref(), Some("AB"));
        // A whitespace-only preferred record first does not block the valid name after it.
        let blank_windows = (3, 1, 0x409, 2, 0);
        let mac_ab_after = (1, 0, 0, 2, 2);
        assert_eq!(name_string(&table(&[blank_windows, mac_ab_after], &[0, b' ', b'A', b'B']), 1).as_deref(), Some("AB"));
        // With no non-empty name at all there is still no name.
        let blank_mac = (1, 0, 0, 2, 2);
        assert_eq!(name_string(&table(&[blank_windows, blank_mac], &[0, b' ', b' ', b' ']), 1), None);
        // Repeated blank records for one string do not block a valid record of the same rank.
        let valid_windows = (3, 1, 0x409, 4, 2);
        let records = [blank_windows, blank_windows, blank_windows, valid_windows];
        assert_eq!(name_string(&table(&records, &[0, b' ', 0, b'A', 0, b'B']), 1).as_deref(), Some("AB"));
        // The same bytes can be blank in one encoding and a name in another: two spaces are
        // blank Mac Roman but a dagger in UTF-16.
        let blank_mac_first = (1, 0, 0, 2, 0);
        let dagger_windows = (3, 1, 0x409, 2, 0);
        assert_eq!(name_string(&table(&[blank_mac_first, dagger_windows], b"  "), 1).as_deref(), Some("\u{2020}"));
        // Blank ranges that shift or grow over the same whitespace do not block a valid
        // record after them, and a wider range reaching a valid tail is not blank.
        let spaces_ab = [0, b' ', 0, b' ', 0, b' ', 0, b'A', 0, b'B'];
        let shifted = [(3, 1, 0x409, 6, 0), (3, 1, 0x409, 4, 2), (3, 1, 0x409, 2, 4), (3, 1, 0x409, 4, 6)];
        assert_eq!(name_string(&table(&shifted, &spaces_ab), 1).as_deref(), Some("AB"));
        let extending = [(3, 1, 0x409, 2, 0), (3, 1, 0x409, 4, 0), (3, 1, 0x409, 6, 0), (3, 1, 0x409, 4, 6)];
        assert_eq!(name_string(&table(&extending, &spaces_ab), 1).as_deref(), Some("AB"));
        // A blank range starting where a valid range ends does not cover the valid range.
        let ab_spaces = [0, b'A', 0, b'B', 0, b' ', 0, b' ', 0, b' '];
        let blank_after = [(3, 1, 0x409, 6, 4), (3, 1, 0x409, 4, 0)];
        assert_eq!(name_string(&table(&blank_after, &ab_spaces), 1).as_deref(), Some("AB"));
        let wider = [(3, 1, 0x409, 6, 0), (3, 1, 0x409, 10, 0)];
        assert_eq!(name_string(&table(&wider, &spaces_ab), 1).as_deref(), Some("   AB"));
        // A blank range at an odd offset does not make the overlapping even-offset range
        // blank: its units are different characters.
        let odd_blank = (3, 1, 0x409, 2, 1);
        let even_valid = (3, 1, 0x409, 4, 0);
        assert_eq!(name_string(&table(&[odd_blank, even_valid], &[b'A', 0, b' ', 0]), 1).as_deref(), Some("\u{4100}\u{2000}"));
        // Growing Mac Roman blank ranges likewise leave the valid name eligible.
        let mac_extending = [(1, 0, 0, 2, 0), (1, 0, 0, 3, 0), (1, 0, 0, 2, 3)];
        assert_eq!(name_string(&table(&mac_extending, b"   AB"), 1).as_deref(), Some("AB"));
    }
}
