//! PostScript glyph-name (`post`, name-keyed `CFF `) and CID (`CFF `) table readers.

use skrifa::raw::ps::{
    cff::{
        CffFontRef,
        charset::{Charset, CharsetKind, CustomCharset},
    },
    string::Sid,
};
use skrifa::raw::{TableProvider, tables::post::DEFAULT_GLYPH_NAMES, types::BigEndian, types::Tag, types::Version16Dot16};
use skrifa::{FontRef, GlyphId, GlyphId16};

/// Maximum CFF glyph-name length, matching `post` v2's 255-byte Pascal-string limit so a
/// malformed multi-megabyte CFF string cannot stall sorting or tooltips.
const MAX_GLYPH_NAME_LEN: usize = 255;

/// Parsed CFF version 1 table of `font`, if present.
fn cff1<'a>(font: &FontRef<'a>) -> Option<CffFontRef<'a>> {
    let data = font.table_data(Tag::new(b"CFF "))?;
    CffFontRef::new_cff(data.as_bytes(), 0, None).ok()
}

/// Non-empty UTF-8 CFF glyph name, capped at [`MAX_GLYPH_NAME_LEN`].
fn cff_glyph_name(bytes: &[u8]) -> Option<&str> {
    (1..=MAX_GLYPH_NAME_LEN).contains(&bytes.len()).then(|| std::str::from_utf8(bytes).ok()).flatten()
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
    let fill_ranges = |out: &mut [Option<Sid>], ranges: &mut dyn Iterator<Item = (u32, usize)>| {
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
    };
    match charset.kind() {
        CharsetKind::Custom(CustomCharset::Format1(fmt)) => {
            fill_ranges(&mut out, &mut fmt.ranges().iter().map(|r| (u32::from(r.first.get()), usize::from(r.n_left))));
        }
        CharsetKind::Custom(CustomCharset::Format2(fmt)) => {
            fill_ranges(&mut out, &mut fmt.ranges().iter().map(|r| (u32::from(r.first.get()), usize::from(r.n_left.get()))));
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

/// Whether face `index` in `bytes` is a CID-keyed CFF font (carries a `CFF ` table with ROS / FDArray).
pub fn is_cid_keyed(bytes: &[u8], index: u32) -> bool {
    let Ok(font) = FontRef::from_index(bytes, index) else { return false };
    cff1(&font).is_some_and(|cff| cff.is_cid())
}

/// Character ID (CID) of glyph `gid` in a CID-keyed CFF font; `None` for non-CID fonts or
/// unmapped glyphs.
pub fn glyph_cid(bytes: &[u8], index: u32, gid: u32) -> Option<u16> {
    let font = FontRef::from_index(bytes, index).ok()?;
    let cff = cff1(&font).filter(|c| c.is_cid())?;
    cff.charset()?.string_id(GlyphId::new(gid)).map(|s| s.to_u16())
}

/// CID of every glyph in a CID-keyed CFF font, indexed by GID, built in one linear pass over
/// the charset. `None` for non-CID or unreadable fonts.
pub fn glyph_cids(bytes: &[u8], index: u32) -> Option<Vec<Option<u16>>> {
    let font = FontRef::from_index(bytes, index).ok()?;
    let cff = cff1(&font).filter(|c| c.is_cid())?;
    let charset = cff.charset()?;
    Some(cff_charset_sids(&charset).into_iter().map(|s| s.map(|sid| sid.to_u16())).collect())
}

/// PostScript glyph name of `gid` from the `post` table or a name-keyed `CFF ` table.
/// Returns `None` when neither table supplies a non-empty name (including CID-keyed fonts,
/// whose CFF charset holds CIDs rather than string IDs).
pub fn glyph_name(bytes: &[u8], index: u32, gid: u32) -> Option<String> {
    let font = FontRef::from_index(bytes, index).ok()?;
    if let Ok(post) = font.post()
        && let Some(name) = u16::try_from(gid).ok().and_then(|id| post.glyph_name(GlyphId16::new(id))).filter(|s| !s.is_empty())
    {
        return Some(name.to_owned());
    }
    let cff = cff1(&font).filter(|c| !c.is_cid())?;
    let sid = cff.charset()?.string_id(GlyphId::new(gid))?;
    cff_glyph_name(cff.string(sid)?).map(str::to_owned)
}

/// Borrowed PostScript glyph-name table parsed in one linear pass over `post` and name-keyed
/// `CFF `. Looking up any GID is O(1) and allocates nothing.
pub fn glyph_names(bytes: &[u8], index: u32) -> GlyphNames<'_> {
    let Ok(font) = FontRef::from_index(bytes, index) else {
        return GlyphNames { post: PostNames::None, cff: None };
    };
    let post = match font.post() {
        Ok(post) if post.num_names() != 0 => match post.version() {
            Version16Dot16::VERSION_1_0 => PostNames::V1,
            Version16Dot16::VERSION_2_0 => {
                let indices = post.glyph_name_index().unwrap_or_default();
                // Only decode up to the highest custom index referenced; u16 indices bound this to <= 65_278.
                let max_custom =
                    indices.iter().filter_map(|i| usize::from(i.get()).checked_sub(DEFAULT_GLYPH_NAMES.len())).max().map_or(0, |m| m + 1);
                let custom = if max_custom == 0 {
                    Vec::new()
                } else {
                    post.string_data()
                        .map(|sd| sd.iter().take(max_custom).map(|r| r.ok().map(|s| s.as_str()).filter(|s| !s.is_empty())).collect())
                        .unwrap_or_default()
                };
                PostNames::V2 { indices, custom }
            }
            _ => PostNames::None,
        },
        _ => PostNames::None,
    };
    let cff = cff1(&font).filter(|c| !c.is_cid()).and_then(|cff| cff.charset().map(|charset| CffNames { sids: cff_charset_sids(&charset), cff }));
    GlyphNames { post, cff }
}

/// Borrowed PostScript glyph-name table parsed in one linear pass over `post` and name-keyed
/// `CFF `.
pub struct GlyphNames<'a> {
    post: PostNames<'a>,
    cff: Option<CffNames<'a>>,
}

enum PostNames<'a> {
    None,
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
        let post_name = match &self.post {
            PostNames::None => None,
            PostNames::V1 => DEFAULT_GLYPH_NAMES.get(gid).copied().filter(|s| !s.is_empty()),
            PostNames::V2 { indices, custom } => indices.get(gid).and_then(|idx| {
                let idx = usize::from(idx.get());
                if idx < DEFAULT_GLYPH_NAMES.len() {
                    DEFAULT_GLYPH_NAMES.get(idx).copied().filter(|s| !s.is_empty())
                } else {
                    custom.get(idx - DEFAULT_GLYPH_NAMES.len()).copied().flatten()
                }
            }),
        };
        post_name.or_else(|| {
            let cff = self.cff.as_ref()?;
            cff_glyph_name(cff.cff.string(cff.sids.get(gid).copied().flatten()?)?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use write_fonts::{FontBuilder, types::Tag};

    fn font_with_tables(tables: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut builder = FontBuilder::new();
        for (tag, data) in tables {
            builder.add_raw(Tag::new(tag), data.to_vec());
        }
        builder.build()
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
        let count = items.len() as u16;
        let mut out = count.to_be_bytes().to_vec();
        if count == 0 {
            return out;
        }
        out.push(4);
        let mut offset = 1u32;
        out.extend_from_slice(&offset.to_be_bytes());
        for item in items {
            offset += item.len() as u32;
            out.extend_from_slice(&offset.to_be_bytes());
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

    fn cid_cff_table(num_glyphs: u16, charset: &[u8]) -> Vec<u8> {
        let name_idx = cff_index(&[b"SyntheticCID"]);
        let str_idx = cff_index(&[b"Adobe", b"Identity"]);
        let gsubr_idx = cff_index(&[]);
        let endchar: &[u8] = &[14];
        let cs_idx = cff_index(&vec![endchar; usize::from(num_glyphs)]);
        let fd_select = [3u8, 0, 1, 0, 0, 0, (num_glyphs >> 8) as u8, num_glyphs as u8];

        let make_top = |charset_off: i32, cs_off: i32, fda_off: i32, fds_off: i32| {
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
        let top_len = cff_index(&[&make_top(0, 0, 0, 0)]).len();
        let charset_off = 4 + name_idx.len() + top_len + str_idx.len() + gsubr_idx.len();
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
        let top_idx = cff_index(&[&make_top(charset_off as i32, cs_off as i32, fda_off as i32, fds_off as i32)]);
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

    fn cid_cff_font(num_glyphs: u16, charset: &[u8]) -> Vec<u8> {
        font_with_tables(&[(b"CFF ", &cid_cff_table(num_glyphs, charset)), (b"post", &post_v3())])
    }

    fn name_cff_table(num_glyphs: u16, strings: &[&[u8]], charset: &[u8]) -> Vec<u8> {
        let name_idx = cff_index(&[b"SyntheticCFF"]);
        let str_idx = cff_index(strings);
        let gsubr_idx = cff_index(&[]);
        let endchar: &[u8] = &[14];
        let cs_idx = cff_index(&vec![endchar; usize::from(num_glyphs)]);

        let make_top = |charset_off: i32, cs_off: i32, priv_off: i32| {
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
        let top_len = cff_index(&[&make_top(0, 0, 0)]).len();
        let charset_off = 4 + name_idx.len() + top_len + str_idx.len() + gsubr_idx.len();
        let cs_off = charset_off + charset.len();
        let priv_off = cs_off + cs_idx.len();
        let top_idx = cff_index(&[&make_top(charset_off as i32, cs_off as i32, priv_off as i32)]);

        let mut cff = vec![1u8, 0, 4, 4];
        cff.extend_from_slice(&name_idx);
        cff.extend_from_slice(&top_idx);
        cff.extend_from_slice(&str_idx);
        cff.extend_from_slice(&gsubr_idx);
        cff.extend_from_slice(charset);
        cff.extend_from_slice(&cs_idx);
        cff
    }

    fn name_cff_font(num_glyphs: u16, strings: &[&[u8]], charset: &[u8]) -> Vec<u8> {
        font_with_tables(&[(b"CFF ", &name_cff_table(num_glyphs, strings, charset)), (b"post", &post_v3())])
    }

    #[test]
    fn post_v1_v2_and_v3_report_names_without_cids() {
        assert!(!is_cid_keyed(b"junk", 0));
        assert_eq!(glyph_cid(b"junk", 0, 1), None);
        assert_eq!(glyph_cids(b"junk", 0), None);
        assert_eq!(glyph_name(b"junk", 0, 1), None);
        assert_eq!(glyph_names(b"junk", 0).get(1), None);

        let v1 = font_with_tables(&[(b"post", &post_v1())]);
        assert!(!is_cid_keyed(&v1, 0));
        assert_eq!(glyph_name(&v1, 0, 36).as_deref(), Some("A"));
        assert_eq!(glyph_names(&v1, 0).get(36), Some("A"));
        assert_eq!(glyph_names(&v1, 1).get(36), None);

        let indices = [
            0,   // ".notdef" (standard)
            36,  // "A" (standard)
            258, // custom[0]: "first.custom"
            259, // custom[1]: non-ASCII -> None
            260, // custom[2]: empty -> None
            261, // custom[3]: "after.bad" (must still resolve after malformed entry)
            262, // out of bounds -> None
            258, // duplicate index sharing custom[0]
        ];
        let custom: &[&[u8]] = &[b"first.custom", b"\xffbad", b"", b"after.bad"];
        let v2 = font_with_tables(&[(b"post", &post_v2(&indices, custom))]);
        let names = glyph_names(&v2, 0);
        for gid in 0..indices.len() as u32 {
            assert_eq!(names.get(gid), glyph_name(&v2, 0, gid).as_deref(), "post v2 mismatch at GID {gid}");
        }
        assert_eq!(names.get(2), Some("first.custom"));
        assert_eq!(names.get(3), None);
        assert_eq!(names.get(4), None);
        assert_eq!(names.get(5), Some("after.bad"));
        assert_eq!(names.get(6), None);
        assert_eq!(names.get(7), Some("first.custom"));

        let v3 = font_with_tables(&[(b"post", &post_v3())]);
        assert!(!is_cid_keyed(&v3, 0));
        assert_eq!(glyph_name(&v3, 0, 1), None);
        assert_eq!(glyph_names(&v3, 0).get(1), None);
    }

    #[test]
    fn cid_keyed_cff_reports_cids_and_never_mistakes_cids_for_glyph_names() {
        // Format 0 charset: GID 1 -> CID 900, GID 2 -> CID 34 (< 391, overlaps standard SIDs), GID 3 -> CID 500.
        let mut charset = vec![0u8];
        for cid in [900u16, 34, 500] {
            charset.extend_from_slice(&cid.to_be_bytes());
        }
        let font = cid_cff_font(4, &charset);
        assert!(is_cid_keyed(&font, 0));
        assert_eq!(glyph_cid(&font, 0, 1), Some(900));
        assert_eq!(glyph_cid(&font, 0, 2), Some(34));
        assert_eq!(glyph_cid(&font, 0, 3), Some(500));
        assert_eq!(glyph_cids(&font, 0), Some(vec![Some(0), Some(900), Some(34), Some(500)]));
        assert_eq!(glyph_name(&font, 0, 2), None, "CID 34 must not be decoded as standard SID");
        let names = glyph_names(&font, 0);
        assert_eq!((names.get(1), names.get(2), names.get(3)), (None, None, None));
    }

    #[test]
    fn name_keyed_cff_reports_glyph_names_without_cids_and_caps_oversized_names() {
        let huge = vec![b'x'; 300];
        let mut charset = vec![0u8];
        for sid in [391u16, 392, 393] {
            charset.extend_from_slice(&sid.to_be_bytes());
        }
        let font = name_cff_font(4, &[b"zeta.custom", b"alpha.custom", &huge], &charset);
        assert!(!is_cid_keyed(&font, 0));
        assert_eq!(glyph_cid(&font, 0, 1), None);
        assert_eq!(glyph_cids(&font, 0), None);
        assert_eq!(glyph_name(&font, 0, 1).as_deref(), Some("zeta.custom"));
        assert_eq!(glyph_name(&font, 0, 2).as_deref(), Some("alpha.custom"));
        assert_eq!(glyph_name(&font, 0, 3), None, "oversized CFF glyph name is ignored");
        let names = glyph_names(&font, 0);
        assert_eq!(names.get(1), Some("zeta.custom"));
        assert_eq!(names.get(2), Some("alpha.custom"));
        assert_eq!(names.get(3), None);
    }

    #[test]
    fn cff_range_charset_overflow_preserves_subsequent_ranges() {
        // Format 1 ranges (first: u16 BE, nLeft: u8) and Format 2 ranges (first: u16 BE, nLeft: u16 BE):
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
            let named = name_cff_font(6, &[], charset);
            let names = glyph_names(&named, 0);
            for gid in 0..6u32 {
                assert_eq!(names.get(gid), glyph_name(&named, 0, gid).as_deref(), "name mismatch at GID {gid}");
            }
            assert_eq!(names.get(4), None, "overflowing SID in range must yield None");
            assert!(names.get(5).is_some(), "valid range after overflow must still resolve");

            let cid_font = cid_cff_font(6, charset);
            let cids = glyph_cids(&cid_font, 0).unwrap_or_default();
            assert_eq!(cids.len(), 6);
            for gid in 0..6u32 {
                assert_eq!(cids[gid as usize], glyph_cid(&cid_font, 0, gid), "CID mismatch at GID {gid}");
            }
            assert_eq!(cids[4], None);
            assert_eq!(cids[5], Some(10));
        }
    }

    #[test]
    fn post_falls_back_to_name_keyed_cff_per_glyph() {
        let huge = vec![b'x'; 300];
        let mut charset = vec![0u8];
        for sid in 391u16..=396 {
            charset.extend_from_slice(&sid.to_be_bytes());
        }
        let cff = name_cff_table(7, &[b"cff.shadowed", b"cff.from_empty", b"cff.from_bad", b"cff.from_oob", b"cff.past_post", &huge], &charset);
        // post v2 covers GIDs 0..=4; GID 1 has a valid post name, GIDs 2..=4 have empty/malformed/OOB entries,
        // and GIDs 5..=6 lie past post's glyphNameIndex table.
        let post = post_v2(&[0, 258, 259, 260, 261], &[b"post.wins", b"", b"\xffbad"]);
        let hybrid_v2 = font_with_tables(&[(b"CFF ", &cff), (b"post", &post)]);
        let names = glyph_names(&hybrid_v2, 0);
        for gid in 0..=7u32 {
            assert_eq!(names.get(gid), glyph_name(&hybrid_v2, 0, gid).as_deref(), "hybrid post v2 mismatch at GID {gid}");
        }
        assert_eq!(names.get(1), Some("post.wins"));
        assert_eq!(names.get(2), Some("cff.from_empty"));
        assert_eq!(names.get(3), Some("cff.from_bad"));
        assert_eq!(names.get(4), Some("cff.from_oob"));
        assert_eq!(names.get(5), Some("cff.past_post"));
        assert_eq!(names.get(6), None);

        // post v1 covers GIDs 0..258; GID 36 keeps post v1 ("A"), while GIDs >= 258 fall back to CFF.
        let mut fmt2 = vec![2u8];
        for (first, n_left) in [(1u16, 256u16), (391, 1)] {
            fmt2.extend_from_slice(&first.to_be_bytes());
            fmt2.extend_from_slice(&n_left.to_be_bytes());
        }
        let cff_v1 = name_cff_table(260, &[b"cff.v1_258", b"cff.v1_259"], &fmt2);
        let hybrid_v1 = font_with_tables(&[(b"CFF ", &cff_v1), (b"post", &post_v1())]);
        let v1_names = glyph_names(&hybrid_v1, 0);
        for gid in [0u32, 36, 257, 258, 259, 260] {
            assert_eq!(v1_names.get(gid), glyph_name(&hybrid_v1, 0, gid).as_deref(), "hybrid post v1 mismatch at GID {gid}");
        }
        assert_eq!(v1_names.get(36), Some("A"));
        assert_eq!(v1_names.get(258), Some("cff.v1_258"));
        assert_eq!(v1_names.get(259), Some("cff.v1_259"));

        // An empty post v2 entry must never fall back into a CID-keyed CFF table.
        let mut cid_charset = vec![0u8];
        cid_charset.extend_from_slice(&34u16.to_be_bytes());
        let cid_hybrid = font_with_tables(&[(b"CFF ", &cid_cff_table(2, &cid_charset)), (b"post", &post_v2(&[0, 258], &[b""]))]);
        assert_eq!(glyph_name(&cid_hybrid, 0, 1), None);
        assert_eq!(glyph_names(&cid_hybrid, 0).get(1), None);
    }
}
