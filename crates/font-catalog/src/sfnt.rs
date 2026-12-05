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

fn has_fvar_instances<R: Read + Seek>(r: &mut R, fvar: Option<(u64, usize)>) -> bool {
    let Some((fo, fl)) = fvar else { return false };
    if fl < 16 {
        return false;
    }
    let Ok(file_len) = r.seek(SeekFrom::End(0)) else { return false };
    let Some(table_end) = u64::try_from(fl).ok().and_then(|l| fo.checked_add(l)) else { return false };
    if table_end > file_len {
        return false;
    }
    let Some(fb) = read_at(r, fo, 16) else { return false };
    let (Some(major), Some(axes_off), Some(axis_count), Some(axis_size), Some(inst_count), Some(inst_size)) =
        (be16(&fb, 0), be16(&fb, 4), be16(&fb, 8), be16(&fb, 10), be16(&fb, 12), be16(&fb, 14))
    else {
        return false;
    };
    if major != 1 || axes_off < 16 || axis_count == 0 || axis_size != 20 || inst_count == 0 {
        return false;
    }
    let Some(min_inst) = usize::from(axis_count).checked_mul(4).and_then(|n| n.checked_add(4)) else { return false };
    let inst_size = usize::from(inst_size);
    if inst_size != min_inst && inst_size != min_inst + 2 {
        return false;
    }
    let Some(axes_bytes) = usize::from(axis_count).checked_mul(usize::from(axis_size)) else { return false };
    let Some(inst_bytes) = usize::from(inst_count).checked_mul(inst_size) else { return false };
    usize::from(axes_off).checked_add(axes_bytes).and_then(|n| n.checked_add(inst_bytes)).is_some_and(|end| end <= fl)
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
    let mut fvar = None;
    for i in 0..n {
        let rec = &dir[i * 16..i * 16 + 16];
        let (o, l) = (be32(rec, 8)? as u64, be32(rec, 12)? as usize);
        match &rec[0..4] {
            b"name" => name = Some((o, l)),
            b"OS/2" => os2 = Some((o, l)),
            b"fvar" => fvar = Some((o, l)),
            _ => {}
        }
    }
    let (no, nl) = name?;
    let nb = read_at(r, no, nl)?;
    let get = |id: u16| name_string(&nb, id);
    let (id16, id1, id17, id2, id4) = (get(16), get(1), get(17), get(2), get(4));
    let has_named_instances = id16.is_some() && id1.is_some() && has_fvar_instances(r, fvar);
    let use_typographic = id16.as_deref().is_some_and(|t| {
        id1.as_deref().is_none_or(|l| {
            crate::scan::typographic_family_matches(&crate::scan::NameFields {
                id16: t,
                id1: l,
                id2: id2.as_deref(),
                id17: id17.as_deref(),
                id4: id4.as_deref(),
                has_named_instances,
            })
        })
    });
    let rejected_id16 = (!use_typographic).then(|| id16.clone()).flatten();
    let family = if use_typographic { id16? } else { id1.or(id16)? };
    let style = if rejected_id16.is_some() { id2.or(id17) } else { id17.or(id2) }.unwrap_or_else(|| "Regular".into());
    let full_name = if rejected_id16.is_some() {
        non_stale_name_string(&nb, 4, |text| !crate::scan::is_stale_alias(text, rejected_id16.as_deref(), &family, &style))
    } else {
        id4
    }
    .unwrap_or_else(|| format!("{family} {style}"));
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

/// Maximum byte length accepted for a format-1 BCP 47 `langTagRecord` (32 UTF-16 code units).
const MAX_LANG_TAG_BYTES: usize = 64;

fn format1_lang_tag(b: &[u8], count: usize, storage: usize, lang: u16) -> Option<String> {
    if be16(b, 0)? != 1 || lang < 0x8000 {
        return None;
    }
    let tag_idx = usize::from(lang - 0x8000);
    let lang_tags_off = 6usize.checked_add(count.checked_mul(12)?)?;
    let lang_tag_count = usize::from(be16(b, lang_tags_off)?);
    if tag_idx >= lang_tag_count {
        return None;
    }
    let rec_off = lang_tags_off.checked_add(2)?.checked_add(tag_idx.checked_mul(4)?)?;
    let tag_len = usize::from(be16(b, rec_off)?);
    if tag_len == 0 || tag_len > MAX_LANG_TAG_BYTES {
        return None;
    }
    let tag_off = usize::from(be16(b, rec_off.checked_add(2)?)?);
    let start = storage.checked_add(tag_off)?;
    let end = start.checked_add(tag_len)?;
    decode_name_record(3, b.get(start..end)?)
}

fn english_lang_tag_rank(tag: &str) -> Option<u8> {
    if tag.eq_ignore_ascii_case("en-us") {
        Some(0)
    } else if tag.eq_ignore_ascii_case("en") || tag.as_bytes().get(..3).is_some_and(|p| p.eq_ignore_ascii_case(b"en-")) {
        Some(1)
    } else {
        None
    }
}

fn fallback_lang_rank(plat: u16, lang: u16, tag: Option<&str>) -> u8 {
    if lang >= 0x8000 {
        return match tag {
            Some(t) => english_lang_tag_rank(t).unwrap_or(3),
            None if plat == 0 => 2,
            None => 3,
        };
    }
    match (plat, lang) {
        (1, 0) => 1,
        (0, _) => 2,
        _ => 3,
    }
}

fn decode_name_record(plat: u16, raw: &[u8]) -> Option<String> {
    match plat {
        0 | 3 => {
            let units = raw.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c));
            crate::scan::clean_name(char::decode_utf16(units).map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER)))
        }
        1 => crate::scan::clean_name(raw.iter().map(|&c| if c < 128 { c as char } else { '?' })),
        _ => None,
    }
}

fn name_string_pass(b: &[u8], id: u16, mut rank_of: impl FnMut(u16, u16, u16) -> Option<u8>, keep: &impl Fn(&str) -> bool) -> Option<String> {
    let count = be16(b, 2)? as usize;
    let storage = be16(b, 4)? as usize;
    let mut best: Option<(u8, String)> = None;
    let mut decoded = 0usize;
    for i in 0..count {
        let r = 6 + i * 12;
        let (plat, enc, lang, nid, len, off) =
            (be16(b, r)?, be16(b, r + 2)?, be16(b, r + 4)?, be16(b, r + 6)?, be16(b, r + 8)? as usize, be16(b, r + 10)? as usize);
        if nid != id {
            continue;
        }
        let Some(rank) = rank_of(plat, enc, lang) else { continue };
        if best.as_ref().is_some_and(|(current, _)| *current <= rank) {
            continue;
        }
        if decoded >= crate::scan::MAX_NAME_RECORD_DECODES {
            break;
        }
        decoded += 1;
        // Only decode a record that can improve the selected name. A hostile name table may
        // point thousands of records at the same huge string.
        let Some(raw) = storage.checked_add(off).and_then(|start| start.checked_add(len).and_then(|end| b.get(start..end))) else {
            continue;
        };
        let Some(s) = decode_name_record(plat, raw) else { continue };
        if !keep(&s) {
            continue;
        }
        best = Some((rank, s));
        if rank == 0 {
            break;
        }
    }
    best.map(|(_, s)| s)
}

fn fallback_pass(b: &[u8], id: u16, unicode_only: bool, keep: &impl Fn(&str) -> bool) -> Option<String> {
    let count = be16(b, 2)? as usize;
    let storage = be16(b, 4)? as usize;
    let mut tag_checks = 0usize;
    name_string_pass(
        b,
        id,
        |plat, enc, lang| {
            if unicode_only && !matches!(plat, 0 | 3) {
                return None;
            }
            if !matches!((plat, enc), (3, 1 | 10) | (0, _) | (1, 0)) {
                return None;
            }
            if crate::scan::win_english_rank(plat, enc, lang).is_some() {
                return None;
            }
            let tag = if lang >= 0x8000 && tag_checks < crate::scan::MAX_NAME_RECORD_DECODES {
                tag_checks += 1;
                format1_lang_tag(b, count, storage, lang)
            } else {
                None
            };
            Some(fallback_lang_rank(plat, lang, tag.as_deref()))
        },
        keep,
    )
}

/// Best English name for `id`, matching `scan::name_for_id`: Windows Unicode English first (with
/// its own decode budget), then bounded fallback language ranking across all supported platforms.
fn name_string(b: &[u8], id: u16) -> Option<String> {
    let keep = |_: &str| true;
    name_string_pass(b, id, crate::scan::win_english_rank, &keep).or_else(|| fallback_pass(b, id, false, &keep))
}

/// Best non-stale name for `id`, matching `scan::non_stale_name_for_id`: Windows Unicode English
/// first, then Unicode platforms (0 and 3), then all supported platforms.
fn non_stale_name_string(b: &[u8], id: u16, keep: impl Fn(&str) -> bool) -> Option<String> {
    name_string_pass(b, id, crate::scan::win_english_rank, &keep)
        .or_else(|| fallback_pass(b, id, true, &keep))
        .or_else(|| fallback_pass(b, id, false, &keep))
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
}
