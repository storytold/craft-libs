//! PostScript glyph names and CFF Character IDs (CIDs) from a font face's `post` and `CFF ` tables.

use skrifa::GlyphId;
use skrifa::raw::TableProvider;
use skrifa::raw::ps::cff::CffFontRef;
use skrifa::raw::ps::cff::charset::{Charset, CharsetKind, CustomCharset};
use skrifa::raw::ps::string::Sid;
use skrifa::raw::tables::post::DEFAULT_GLYPH_NAMES;
use skrifa::raw::types::{BigEndian, Tag, Version16Dot16};
use skrifa::{FontRef, GlyphId16};

use crate::{NotAFont, face};

/// Whether face `index` in `data` is a CID-keyed CFF version 1 font (carries a `CFF ` table with
/// ROS / FDArray).
pub fn is_cid_keyed(data: &[u8], index: u32) -> Result<bool, NotAFont> {
    let font = face(data, index)?;
    Ok(cff1(&font).is_some_and(|cff| cff.is_cid()))
}

/// Character ID (CID) of glyph `gid` in a CID-keyed CFF font; `Ok(None)` for non-CID fonts or
/// unmapped glyphs.
pub fn glyph_cid(data: &[u8], index: u32, gid: u32) -> Result<Option<u16>, NotAFont> {
    let font = face(data, index)?;
    let Some(cff) = cff1(&font).filter(|c| c.is_cid()) else { return Ok(None) };
    Ok(cff.charset().and_then(|cs| cs.string_id(GlyphId::new(gid))).map(|s| s.to_u16()))
}

/// CID of every glyph in a CID-keyed CFF font, indexed by GID, built in one O(num_glyphs) pass
/// over the charset. `Ok(None)` for non-CID fonts.
pub fn glyph_cids(data: &[u8], index: u32) -> Result<Option<Vec<Option<u16>>>, NotAFont> {
    let font = face(data, index)?;
    let Some(cff) = cff1(&font).filter(|c| c.is_cid()) else { return Ok(None) };
    let Some(charset) = cff.charset() else { return Ok(None) };
    Ok(Some(cff_charset_sids(&charset).into_iter().map(|s| s.map(|sid| sid.to_u16())).collect()))
}

/// PostScript glyph name of `gid` from the `post` table or a name-keyed `CFF ` table.
/// Returns `Ok(None)` when neither table supplies a non-empty name (including CID-keyed fonts,
/// whose CFF charset holds CIDs rather than string IDs).
pub fn glyph_name(data: &[u8], index: u32, gid: u32) -> Result<Option<String>, NotAFont> {
    let font = face(data, index)?;
    if let Ok(post) = font.post()
        && let Ok(id) = u16::try_from(gid)
        && let Some(name) = post.glyph_name(GlyphId16::new(id)).filter(|s| !s.is_empty())
    {
        return Ok(Some(name.to_owned()));
    }
    let Some(cff) = cff1(&font).filter(|c| !c.is_cid()) else { return Ok(None) };
    let Some(sid) = cff.charset().and_then(|cs| cs.string_id(GlyphId::new(gid))) else { return Ok(None) };
    Ok(cff.string(sid).and_then(cff_glyph_name).map(str::to_owned))
}

/// Borrowed PostScript glyph-name table parsed in one O(num_glyphs) pass over `post` and
/// name-keyed `CFF `. Looking up any GID via [`GlyphNames::get`] is O(1) and allocates nothing.
pub fn glyph_names(data: &[u8], index: u32) -> Result<GlyphNames<'_>, NotAFont> {
    let font = face(data, index)?;
    let post = font.post().ok().filter(|p| p.num_names() != 0).and_then(|post| match post.version() {
        Version16Dot16::VERSION_1_0 => Some(PostNames::V1),
        Version16Dot16::VERSION_2_0 => {
            let indices = post.glyph_name_index().unwrap_or_default();
            // Only decode up to the highest custom index referenced; u16 indices bound this to <= 65_278.
            let max_custom = indices.iter().filter_map(|i| usize::from(i.get()).checked_sub(DEFAULT_GLYPH_NAMES.len())).max().map_or(0, |m| m + 1);
            let custom = if max_custom == 0 {
                Vec::new()
            } else {
                post.string_data()
                    .map(|sd| sd.iter().take(max_custom).map(|r| r.ok().map(|s| s.as_str()).filter(|s| !s.is_empty())).collect())
                    .unwrap_or_default()
            };
            Some(PostNames::V2 { indices, custom })
        }
        _ => None,
    });
    let cff = cff1(&font).filter(|c| !c.is_cid()).and_then(|cff| {
        let sids = cff_charset_sids(&cff.charset()?);
        Some(CffNames { cff, sids })
    });
    Ok(GlyphNames { post, cff })
}

/// Borrowed PostScript glyph-name table parsed in one linear pass over `post` and name-keyed `CFF `.
#[derive(Default)]
pub struct GlyphNames<'a> {
    post: Option<PostNames<'a>>,
    cff: Option<CffNames<'a>>,
}

enum PostNames<'a> {
    V1,
    V2 { indices: &'a [BigEndian<u16>], custom: Vec<Option<&'a str>> },
}

struct CffNames<'a> {
    cff: CffFontRef<'a>,
    sids: Vec<Option<Sid>>,
}

impl<'a> GlyphNames<'a> {
    /// PostScript glyph name of `gid`, or `None` when neither `post` nor name-keyed `CFF `
    /// supplies a non-empty name for it.
    pub fn get(&self, gid: u32) -> Option<&'a str> {
        let gid = usize::from(u16::try_from(gid).ok()?);
        self.post.as_ref().and_then(|p| p.get(gid)).or_else(|| self.cff.as_ref().and_then(|c| c.get(gid)))
    }
}

impl<'a> PostNames<'a> {
    fn get(&self, gid: usize) -> Option<&'a str> {
        match self {
            Self::V1 => DEFAULT_GLYPH_NAMES.get(gid).copied().filter(|s| !s.is_empty()),
            Self::V2 { indices, custom } => {
                let idx = usize::from(indices.get(gid)?.get());
                if idx < DEFAULT_GLYPH_NAMES.len() {
                    DEFAULT_GLYPH_NAMES.get(idx).copied().filter(|s| !s.is_empty())
                } else {
                    custom.get(idx - DEFAULT_GLYPH_NAMES.len()).copied().flatten()
                }
            }
        }
    }
}

impl<'a> CffNames<'a> {
    fn get(&self, gid: usize) -> Option<&'a str> {
        cff_glyph_name(self.cff.string(self.sids.get(gid).copied().flatten()?)?)
    }
}

fn cff1<'a>(font: &FontRef<'a>) -> Option<CffFontRef<'a>> {
    let data = font.table_data(Tag::new(b"CFF "))?;
    CffFontRef::new_cff(data.as_bytes(), 0, None).ok()
}

/// Expand a CFF1 charset into a GID-indexed table in one O(num_glyphs) pass.
/// Walks Format 1/2 ranges directly so an overflowing range does not truncate later valid ranges
/// (matching `Charset::string_id` without quadratic per-GID scans).
fn cff_charset_sids(charset: &Charset<'_>) -> Vec<Option<Sid>> {
    // CFF1 INDEX counts fit in u16; cap defensively against malformed tables.
    let n = charset.num_glyphs().min(65_536) as usize;
    let mut out = vec![None; n];
    if n == 0 {
        return out;
    }
    match charset.kind() {
        CharsetKind::Custom(CustomCharset::Format1(fmt)) => {
            fill_range_sids(&mut out, fmt.ranges().iter().map(|r| (u32::from(r.first.get()), usize::from(r.n_left))));
        }
        CharsetKind::Custom(CustomCharset::Format2(fmt)) => {
            fill_range_sids(&mut out, fmt.ranges().iter().map(|r| (u32::from(r.first.get()), usize::from(r.n_left.get()))));
        }
        _ => {
            for (gid, sid) in charset.iter() {
                if let Some(slot) = out.get_mut(gid.to_u32() as usize) {
                    *slot = Some(sid);
                }
            }
        }
    }
    out
}

fn fill_range_sids(out: &mut [Option<Sid>], ranges: impl Iterator<Item = (u32, usize)>) {
    if let Some(first_slot) = out.first_mut() {
        *first_slot = Some(Sid::new(0));
    }
    let mut gid = 1usize;
    for (first, n_left) in ranges {
        let count = out.len().saturating_sub(gid).min(n_left.saturating_add(1));
        if let Some(slice) = out.get_mut(gid..gid + count) {
            for (offset, slot) in slice.iter_mut().enumerate() {
                *slot = first.checked_add(offset as u32).and_then(|v| u16::try_from(v).ok()).map(Sid::new);
            }
        }
        gid += count;
        if gid >= out.len() {
            break;
        }
    }
}

/// Non-empty UTF-8 CFF glyph name, capped at `post` v2's 255-byte Pascal-string limit so a
/// malformed multi-megabyte CFF string cannot stall callers.
fn cff_glyph_name(bytes: &[u8]) -> Option<&str> {
    (1..=255).contains(&bytes.len()).then(|| std::str::from_utf8(bytes).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use write_fonts::FontBuilder;
    use write_fonts::types::Tag;

    use super::{glyph_cid, glyph_cids, glyph_name, glyph_names, is_cid_keyed};

    fn font_with_tables(tables: &[([u8; 4], &[u8])]) -> Vec<u8> {
        let mut b = FontBuilder::new();
        for &(tag, data) in tables {
            b.add_raw(Tag::new(&tag), data.to_vec());
        }
        b.build()
    }

    fn post_v1() -> Vec<u8> {
        let mut post = vec![0u8; 32];
        post[1] = 1;
        post
    }

    fn post_v2(indices: &[u16], custom: &[&[u8]]) -> Vec<u8> {
        let mut post = vec![0u8; 32];
        post[1] = 2;
        post.extend_from_slice(&(indices.len() as u16).to_be_bytes());
        for &idx in indices {
            post.extend_from_slice(&idx.to_be_bytes());
        }
        for s in custom {
            post.push(s.len() as u8);
            post.extend_from_slice(s);
        }
        post
    }

    fn post_v3() -> Vec<u8> {
        let mut post = vec![0u8; 32];
        post[1] = 3;
        post
    }

    fn cff_index(items: &[&[u8]]) -> Vec<u8> {
        if items.is_empty() {
            return vec![0, 0];
        }
        let mut out = Vec::new();
        out.extend_from_slice(&(items.len() as u16).to_be_bytes());
        out.push(4);
        let mut off = 1u32;
        out.extend_from_slice(&off.to_be_bytes());
        for item in items {
            off += item.len() as u32;
            out.extend_from_slice(&off.to_be_bytes());
        }
        for item in items {
            out.extend_from_slice(item);
        }
        out
    }

    fn cff_i32(out: &mut Vec<u8>, v: i32) {
        out.push(29);
        out.extend_from_slice(&v.to_be_bytes());
    }

    fn cid_cff(num_glyphs: u16, charset: &[u8]) -> Vec<u8> {
        let name_idx = cff_index(&[b"SyntheticCID"]);
        let str_idx = cff_index(&[b"Adobe", b"Identity"]);
        let gsubr_idx = cff_index(&[]);
        let endchar: &[u8] = &[14];
        let cs_idx = cff_index(&vec![endchar; usize::from(num_glyphs)]);
        let fd_select = [3u8, 0, 1, 0, 0, 0, (num_glyphs >> 8) as u8, num_glyphs as u8];
        let make_top_dict = |charset_off: i32, cs_off: i32, fda_off: i32, fds_off: i32| {
            let mut d = Vec::with_capacity(43);
            cff_i32(&mut d, 391);
            cff_i32(&mut d, 392);
            cff_i32(&mut d, 0);
            d.extend_from_slice(&[12, 30]);
            cff_i32(&mut d, charset_off);
            d.push(15);
            cff_i32(&mut d, cs_off);
            d.push(17);
            cff_i32(&mut d, fda_off);
            d.extend_from_slice(&[12, 36]);
            cff_i32(&mut d, fds_off);
            d.extend_from_slice(&[12, 37]);
            d
        };
        let top_idx_len = cff_index(&[&make_top_dict(0, 0, 0, 0)]).len();
        let charset_off = 4 + name_idx.len() + top_idx_len + str_idx.len() + gsubr_idx.len();
        let cs_off = charset_off + charset.len();
        let fda_off = cs_off + cs_idx.len();
        let make_fd = |priv_off: i32| {
            let mut d = Vec::with_capacity(11);
            cff_i32(&mut d, 0);
            cff_i32(&mut d, priv_off);
            d.push(18);
            d
        };
        let fda_len = cff_index(&[&make_fd(0)]).len();
        let fds_off = fda_off + fda_len;
        let priv_off = fds_off + fd_select.len();
        let top_idx = cff_index(&[&make_top_dict(charset_off as i32, cs_off as i32, fda_off as i32, fds_off as i32)]);
        let fda_idx = cff_index(&[&make_fd(priv_off as i32)]);

        let mut cff = vec![1u8, 0, 4, 4];
        cff.extend_from_slice(&name_idx);
        cff.extend_from_slice(&top_idx);
        cff.extend_from_slice(&str_idx);
        cff.extend_from_slice(&gsubr_idx);
        cff.extend_from_slice(charset);
        cff.extend_from_slice(&cs_idx);
        cff.extend_from_slice(&fda_idx);
        cff.extend_from_slice(&fd_select);
        cff
    }

    fn name_cff(num_glyphs: u16, strings: &[&[u8]], charset: &[u8]) -> Vec<u8> {
        let name_idx = cff_index(&[b"SyntheticCFF"]);
        let str_idx = cff_index(strings);
        let gsubr_idx = cff_index(&[]);
        let endchar: &[u8] = &[14];
        let cs_idx = cff_index(&vec![endchar; usize::from(num_glyphs)]);
        let make_top_dict = |charset_off: i32, cs_off: i32, priv_off: i32| {
            let mut d = Vec::with_capacity(23);
            cff_i32(&mut d, charset_off);
            d.push(15);
            cff_i32(&mut d, cs_off);
            d.push(17);
            cff_i32(&mut d, 0);
            cff_i32(&mut d, priv_off);
            d.push(18);
            d
        };
        let top_idx_len = cff_index(&[&make_top_dict(0, 0, 0)]).len();
        let charset_off = 4 + name_idx.len() + top_idx_len + str_idx.len() + gsubr_idx.len();
        let cs_off = charset_off + charset.len();
        let priv_off = cs_off + cs_idx.len();
        let top_idx = cff_index(&[&make_top_dict(charset_off as i32, cs_off as i32, priv_off as i32)]);

        let mut cff = vec![1u8, 0, 4, 4];
        cff.extend_from_slice(&name_idx);
        cff.extend_from_slice(&top_idx);
        cff.extend_from_slice(&str_idx);
        cff.extend_from_slice(&gsubr_idx);
        cff.extend_from_slice(charset);
        cff.extend_from_slice(&cs_idx);
        cff
    }

    #[test]
    fn post_v1_v2_and_v3_agree_between_single_and_bulk_lookups() {
        let v1 = font_with_tables(&[(*b"post", &post_v1())]);
        assert!(!is_cid_keyed(&v1, 0).unwrap());
        assert_eq!(glyph_cid(&v1, 0, 36).unwrap(), None);
        assert_eq!(glyph_cids(&v1, 0).unwrap(), None);
        let v1_names = glyph_names(&v1, 0).unwrap();
        for gid in [0u32, 36, 257, 258] {
            assert_eq!(v1_names.get(gid), glyph_name(&v1, 0, gid).unwrap().as_deref(), "post v1 mismatch at GID {gid}");
        }
        assert_eq!(v1_names.get(36), Some("A"));
        assert_eq!(v1_names.get(258), None);

        // Mix standard (< 258), valid custom, malformed non-ASCII, empty, valid custom after
        // malformed, out-of-range index, and duplicate custom index.
        let indices = [0, 36, 258, 259, 260, 261, 262, 258];
        let custom: &[&[u8]] = &[b"first.custom", b"\xffbad", b"", b"after.bad"];
        let v2 = font_with_tables(&[(*b"post", &post_v2(&indices, custom))]);
        let v2_names = glyph_names(&v2, 0).unwrap();
        for gid in 0..indices.len() as u32 {
            assert_eq!(v2_names.get(gid), glyph_name(&v2, 0, gid).unwrap().as_deref(), "post v2 mismatch at GID {gid}");
        }
        assert_eq!(v2_names.get(2), Some("first.custom"));
        assert_eq!(v2_names.get(3), None);
        assert_eq!(v2_names.get(4), None);
        assert_eq!(v2_names.get(5), Some("after.bad"));
        assert_eq!(v2_names.get(6), None);
        assert_eq!(v2_names.get(7), Some("first.custom"));

        let v3 = font_with_tables(&[(*b"post", &post_v3())]);
        assert_eq!(glyph_name(&v3, 0, 36).unwrap(), None);
        assert_eq!(glyph_names(&v3, 0).unwrap().get(36), None);
    }

    #[test]
    fn cid_keyed_cff_reports_cids_and_never_decodes_cids_as_glyph_names() {
        // Format 0 charset: GID 1 -> CID 900, GID 2 -> CID 34 (< 391, overlaps CFF standard SIDs), GID 3 -> CID 500.
        let mut charset = vec![0u8];
        for cid in [900u16, 34, 500] {
            charset.extend_from_slice(&cid.to_be_bytes());
        }
        let font = font_with_tables(&[(*b"CFF ", &cid_cff(4, &charset)), (*b"post", &post_v3())]);
        assert!(is_cid_keyed(&font, 0).unwrap());
        assert_eq!(glyph_cid(&font, 0, 1).unwrap(), Some(900));
        assert_eq!(glyph_cid(&font, 0, 2).unwrap(), Some(34));
        assert_eq!(glyph_cid(&font, 0, 3).unwrap(), Some(500));
        let map = glyph_cids(&font, 0).unwrap().expect("CID map present");
        assert_eq!(map, vec![Some(0), Some(900), Some(34), Some(500)]);
        assert_eq!(glyph_name(&font, 0, 2).unwrap(), None, "CID 34 must not decode as standard SID");
        let names = glyph_names(&font, 0).unwrap();
        assert_eq!((names.get(1), names.get(2), names.get(3)), (None, None, None));
    }

    #[test]
    fn name_keyed_cff_reports_names_and_caps_oversized_or_non_utf8_strings() {
        let huge = "x".repeat(300);
        let strings: &[&[u8]] = &[b"zeta.custom", b"alpha.custom", huge.as_bytes(), b"\xffinvalid"];
        let mut charset = vec![0u8];
        for sid in [391u16, 392, 393, 394] {
            charset.extend_from_slice(&sid.to_be_bytes());
        }
        let font = font_with_tables(&[(*b"CFF ", &name_cff(5, strings, &charset)), (*b"post", &post_v3())]);
        assert!(!is_cid_keyed(&font, 0).unwrap());
        assert_eq!(glyph_cid(&font, 0, 1).unwrap(), None);
        assert_eq!(glyph_cids(&font, 0).unwrap(), None);
        let names = glyph_names(&font, 0).unwrap();
        for gid in 0..5u32 {
            assert_eq!(names.get(gid), glyph_name(&font, 0, gid).unwrap().as_deref(), "name mismatch at GID {gid}");
        }
        assert_eq!(names.get(1), Some("zeta.custom"));
        assert_eq!(names.get(2), Some("alpha.custom"));
        assert_eq!(names.get(3), None, "oversized CFF string is ignored");
        assert_eq!(names.get(4), None, "non-UTF-8 CFF string is ignored");
    }

    #[test]
    fn cff_range_charset_overflow_preserves_subsequent_ranges() {
        // Format 1 (first: u16 BE, nLeft: u8) and Format 2 (first: u16 BE, nLeft: u16 BE):
        // (1, 1) -> GID 1=1, GID 2=2; (65535, 1) -> GID 3=65535, GID 4=overflow(None); (10, 1) -> GID 5=10.
        let mut fmt1 = vec![1u8];
        for (first, n_left) in [(1u16, 1u8), (65_535, 1), (10, 1)] {
            fmt1.extend_from_slice(&first.to_be_bytes());
            fmt1.push(n_left);
        }
        let mut fmt2 = vec![2u8];
        for (first, n_left) in [(1u16, 1u16), (65_535, 1), (10, 1)] {
            fmt2.extend_from_slice(&first.to_be_bytes());
            fmt2.extend_from_slice(&n_left.to_be_bytes());
        }

        for charset in [&fmt1[..], &fmt2[..]] {
            let named = font_with_tables(&[(*b"CFF ", &name_cff(6, &[], charset)), (*b"post", &post_v3())]);
            let names = glyph_names(&named, 0).unwrap();
            for gid in 0..6u32 {
                assert_eq!(names.get(gid), glyph_name(&named, 0, gid).unwrap().as_deref(), "name mismatch at GID {gid}");
            }
            assert_eq!(names.get(4), None, "overflowing SID in range must yield None");
            assert!(names.get(5).is_some(), "valid range after overflow must still resolve");

            let cid_font = font_with_tables(&[(*b"CFF ", &cid_cff(6, charset)), (*b"post", &post_v3())]);
            let cids = glyph_cids(&cid_font, 0).unwrap().expect("CID table present");
            for gid in 0..6u32 {
                assert_eq!(cids[gid as usize], glyph_cid(&cid_font, 0, gid).unwrap(), "CID mismatch at GID {gid}");
            }
            assert_eq!(cids[4], None);
            assert_eq!(cids[5], Some(10));
        }
    }

    #[test]
    fn post_holes_fall_back_to_name_keyed_cff_and_preserve_post_precedence() {
        // post v2 covers GIDs 0..5 with:
        //   0: .notdef, 1: valid custom ("post.one"), 2: malformed non-ASCII, 3: empty, 4: out-of-range index.
        // GID 5 is beyond post's numGlyphs.
        let post = post_v2(&[0, 258, 259, 260, 261], &[b"post.one", b"\xffbad", b""]);
        let strings: &[&[u8]] = &[b"cff.one", b"cff.two", b"cff.three", b"cff.four", b"cff.five"];
        let mut charset = vec![0u8];
        for sid in 391u16..=395 {
            charset.extend_from_slice(&sid.to_be_bytes());
        }
        let hybrid = font_with_tables(&[(*b"post", &post), (*b"CFF ", &name_cff(6, strings, &charset))]);
        let names = glyph_names(&hybrid, 0).unwrap();
        for gid in 0..=6u32 {
            assert_eq!(names.get(gid), glyph_name(&hybrid, 0, gid).unwrap().as_deref(), "hybrid mismatch at GID {gid}");
        }
        assert_eq!(names.get(0), Some(".notdef"));
        assert_eq!(names.get(1), Some("post.one"), "valid post name keeps precedence over CFF");
        assert_eq!(names.get(2), Some("cff.two"), "malformed post entry falls back to CFF");
        assert_eq!(names.get(3), Some("cff.three"), "empty post entry falls back to CFF");
        assert_eq!(names.get(4), Some("cff.four"), "out-of-range post index falls back to CFF");
        assert_eq!(names.get(5), Some("cff.five"), "GID past post.numGlyphs falls back to CFF");
        assert_eq!(names.get(6), None);

        // Holes in post must never fall back to a CID-keyed CFF charset.
        let mut cid_charset = vec![0u8];
        for cid in [34u16, 35, 36, 37, 38] {
            cid_charset.extend_from_slice(&cid.to_be_bytes());
        }
        let cid_hybrid = font_with_tables(&[(*b"post", &post), (*b"CFF ", &cid_cff(6, &cid_charset))]);
        let cid_names = glyph_names(&cid_hybrid, 0).unwrap();
        for gid in 0..6u32 {
            assert_eq!(cid_names.get(gid), glyph_name(&cid_hybrid, 0, gid).unwrap().as_deref(), "cid hybrid mismatch at GID {gid}");
        }
        assert_eq!(cid_names.get(1), Some("post.one"));
        assert_eq!((cid_names.get(2), cid_names.get(3), cid_names.get(4), cid_names.get(5)), (None, None, None, None));

        // post v1 covers only GIDs 0..258; GID 258 falls back to name-keyed CFF.
        // Format 2 charset: (1, 256) covers GIDs 1..=257, (391, 0) maps GID 258 -> "cff.beyond_v1".
        let mut v1_charset = vec![2u8];
        for (first, n_left) in [(1u16, 256u16), (391, 0)] {
            v1_charset.extend_from_slice(&first.to_be_bytes());
            v1_charset.extend_from_slice(&n_left.to_be_bytes());
        }
        let v1_hybrid = font_with_tables(&[(*b"post", &post_v1()), (*b"CFF ", &name_cff(259, &[b"cff.beyond_v1"], &v1_charset))]);
        let v1_names = glyph_names(&v1_hybrid, 0).unwrap();
        for gid in [36u32, 258, 259] {
            assert_eq!(v1_names.get(gid), glyph_name(&v1_hybrid, 0, gid).unwrap().as_deref(), "post v1 hybrid mismatch at GID {gid}");
        }
        assert_eq!(v1_names.get(36), Some("A"));
        assert_eq!(v1_names.get(258), Some("cff.beyond_v1"));
        assert_eq!(v1_names.get(259), None);
    }

    #[test]
    fn invalid_font_and_truncated_cff_do_not_panic() {
        assert!(is_cid_keyed(b"not a font", 0).is_err());
        assert!(glyph_cid(b"not a font", 0, 1).is_err());
        assert!(glyph_cids(b"not a font", 0).is_err());
        assert!(glyph_name(b"not a font", 0, 1).is_err());
        assert!(glyph_names(b"not a font", 0).is_err());

        let broken_cff = font_with_tables(&[(*b"CFF ", &[1, 0, 4]), (*b"post", &post_v3())]);
        assert!(!is_cid_keyed(&broken_cff, 0).unwrap());
        assert_eq!(glyph_cid(&broken_cff, 0, 1).unwrap(), None);
        assert_eq!(glyph_cids(&broken_cff, 0).unwrap(), None);
        assert_eq!(glyph_name(&broken_cff, 0, 1).unwrap(), None);
        assert_eq!(glyph_names(&broken_cff, 0).unwrap().get(1), None);
    }
}
