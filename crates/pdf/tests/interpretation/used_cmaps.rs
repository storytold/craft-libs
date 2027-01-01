//! A CMap can use another one, which has the codes that it leaves out. The `/UseCMap` entry of its
//! stream dictionary names or holds that CMap, for an `/Encoding` (ISO 32000-2 §9.7.5.3) and for a
//! `/ToUnicode` (§9.10.3).

use super::vertical_forms::{TINY_GLYF, glyphs, glyphs_and_text};
use craft_pdf::interpret::InterpreterSettings;
use hayro_cmap::{BfString, CMap, MAX_NESTING_DEPTH, load_embedded};

/// A font whose /Encoding is the first CMap of the page. It is of no Adobe CJK collection, so a CID
/// is a glyph index of the substitute.
const ENCODED: &str = "/Subtype /Type0 /BaseFont /Mixed /Encoding 10 0 R /DescendantFonts [6 0 R]";

/// A page showing `codes` in a font with the entries `font`, which the PDF doesn't embed. The CMaps
/// are the streams from object 10 on, each given by entries of its dictionary and its data.
fn page<T: AsRef<str>>(font: &str, cmaps: &[(T, T)], codes: &str) -> Vec<u8> {
    let content = format!("BT /F1 40 Tf 20 60 Td <{codes}> Tj ET");
    let cmaps: String = (10..)
        .zip(cmaps)
        .map(|(number, (entries, data))| {
            let (entries, data) = (entries.as_ref(), data.as_ref());
            format!("{number} 0 obj << {entries} /Length {} >> stream\n{data}\nendstream endobj\n", data.len())
        })
        .collect();
    format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /Font {font} >> endobj
6 0 obj << /Type /Font /Subtype /CIDFontType2 /BaseFont /Mixed /CIDSystemInfo << /Registry (Test) /Ordering (Mixed) /Supplement 0 >> /DW 1000 >> endobj
{cmaps}trailer << /Root 1 0 R >>
%%EOF",
        content.len()
    )
    .into_bytes()
}

/// The used CMap gives a CID to the codes that its user leaves out, and its codespace gives a length
/// to those that it leaves out too.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_used_cmap_has_the_codes_that_its_user_leaves_out() {
    let base = ("", "1 begincodespacerange <0000> <00FF> endcodespacerange 2 begincidchar <0041> 5 <0042> 2 endcidchar");
    let between = ("/UseCMap 12 0 R", "1 begincidchar <0043> 3 endcidchar");
    for (used, others, codes, expected) in [
        ("/UseCMap 11 0 R", vec![base], "004100500042", vec![1, 0, 2]),
        ("/UseCMap 11 0 R", vec![between, base], "004100430042", vec![1, 3, 2]),
        ("/UseCMap /Identity-H", vec![], "00410007", vec![1, 7]),
        ("/UseCMap /Identity-V", vec![], "00410007", vec![1, 7]),
        // Adobe-Japan1 gives B the CID 35.
        ("/UseCMap /UniJIS-UTF16-H", vec![], "00410042", vec![1, 35]),
        // A CID is at most 65535.
        ("/UseCMap 11 0 R", vec![("", "1 begincidchar <0042> 65541 endcidchar")], "00410042", vec![1, 0]),
    ] {
        let chain = format!("{used} {others:?}");
        let cmaps = [vec![(used, "1 begincidchar <0041> 1 endcidchar")], others].concat();
        assert_eq!(glyphs(&page(ENCODED, &cmaps, codes), TINY_GLYF), expected, "{chain}");
    }
}

/// A `/CIDToGIDMap` stream has two bytes for each CID (ISO 32000-2 §9.7.4). CID 65535 is the last one,
/// so the bytes after its entry give no CID a glyph.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_glyph_map_ends_at_the_last_cid() {
    let font = "/Subtype /Type0 /BaseFont /Mixed /Encoding /Identity-H /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2
  /BaseFont /Mixed /CIDSystemInfo << /Registry (Test) /Ordering (Mixed) /Supplement 0 >> /CIDToGIDMap 10 0 R >>]";
    // CID 1 has the glyph 2, CID 65535 the glyph 3, and the CIDs between them have none.
    let map = format!("\0\0\0\x02{}\0\x03", "\0\0".repeat(65_533));
    for after in ["", "\0\x05\0\x06"] {
        let streams = [(String::new(), format!("{map}{after}"))];
        assert_eq!(glyphs(&page(font, &streams, "00000001FFFF"), TINY_GLYF), [0, 2, 3], "{} bytes after the last entry", after.len());
    }
}

/// The CMap that the data of a stream names counts when the dictionary CMap is missing, cannot be
/// read, or has no entries.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_dictionary_comes_before_the_operator() {
    const OPERATOR: &str = "/Identity-H usecmap";
    // The binary form with one segment, which names the CMap `Used`. The PDF has no such CMap.
    const BINARY: &str = "bcmap\x01\0\0\0\x13\x09\0\0\0\x09Used";
    let others = [
        ("", "1 begincidchar <0007> 2 endcidchar"),
        ("/UseCMap 11 0 R", ""),
        ("", "1 begincodespacerange <0000> <00FF> endcodespacerange"),
        // The next three CMaps are empty, fail to parse, or fail to decode.
        ("", ""),
        ("", "/Unknown usecmap"),
        ("/Filter /ASCIIHexDecode", "?"),
        ("", "1 beginnotdefrange <0000> <00FF> 3 endnotdefrange"),
    ];
    for (entry, data, glyph) in [
        ("/UseCMap 11 0 R", OPERATOR, 2),
        ("/UseCMap 11 0 R", "/Unknown usecmap", 2),
        ("/UseCMap 11 0 R", BINARY, 2),
        ("/UseCMap 11 0 R", "", 2),
        ("/UseCMap 11 0 R", "1 begincidchar <0009>", 2),
        ("/UseCMap 12 0 R", OPERATOR, 2),
        ("/UseCMap 13 0 R", OPERATOR, 0),
        ("/UseCMap 14 0 R", OPERATOR, 7),
        ("/UseCMap 15 0 R", OPERATOR, 7),
        ("/UseCMap 16 0 R", OPERATOR, 7),
        ("/UseCMap 17 0 R", OPERATOR, 3),
        ("/UseCMap 10 0 R", OPERATOR, 7),
        ("/UseCMap 99 0 R", OPERATOR, 7),
        ("/UseCMap /Unknown", OPERATOR, 7),
        ("/UseCMap 7", OPERATOR, 7),
        ("/UseCMap << /A 1 >>", OPERATOR, 7),
        ("", OPERATOR, 7),
    ] {
        let mut cmaps = vec![(entry, data)];
        cmaps.extend(others);
        assert_eq!(glyphs(&page(ENCODED, &cmaps, "0007"), TINY_GLYF), [glyph], "{entry} {data:?}");
    }
}

/// CMaps that use each other in a circle are read once each. A longer chain than the limit is read
/// up to it.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn circles_and_long_chains_of_cmaps_end() {
    // CMap n has the CID n for the code n and uses the next one. The last one uses the CMap `last`.
    let drawn = |count: u32, last: u32| {
        let cmaps: Vec<_> = (1..=count)
            .map(|n| {
                let next = if n == count { last } else { n + 1 };
                let codespace = "1 begincodespacerange <0000> <00FF> endcodespacerange";
                (format!("/UseCMap {} 0 R", 9 + next), format!("{codespace} 1 begincidchar <{n:04X}> {n} endcidchar"))
            })
            .collect();
        let codes: String = (1..=count).map(|n| format!("{n:04X}")).collect();
        glyphs(&page(ENCODED, &cmaps, &codes), TINY_GLYF)
    };
    for (count, last) in [(1, 1), (2, 1), (3, 2)] {
        assert_eq!(drawn(count, last), (1..=count).collect::<Vec<_>>(), "CMap {count} uses CMap {last}");
    }
    let limit = MAX_NESTING_DEPTH;
    let no_cmap = limit + 10;
    assert_eq!(drawn(limit, no_cmap), (1..=limit).collect::<Vec<_>>(), "as long as the limit");
    assert_eq!(drawn(limit + 1, no_cmap), (1..=limit).chain([0]).collect::<Vec<_>>(), "one longer");

    // The CMaps that a parsed one uses count too.
    let user_of = |used| CMap::parse_with_base(b"", Some(used), 0, |_| None);
    let longest = (1..limit).fold(CMap::identity_h(), |used, _| user_of(used).unwrap());
    assert_eq!(longest.lookup_cid_code(7, 2), Some(7));
    assert!(user_of(longest).is_none());

    let data = b"/Identity-H usecmap 1 begincidchar <0041> 1 endcidchar";
    for (depth, inherited) in [(limit - 2, Some(7)), (limit - 1, None)] {
        let cmap = CMap::parse_with_base(data, None, depth, load_embedded).unwrap();
        assert_eq!(cmap.lookup_cid_code(0x41, 2), Some(1));
        assert_eq!(cmap.lookup_cid_code(7, 2), inherited, "depth {depth}");
    }
}

/// A `/ToUnicode` uses another CMap in the same way, in composite and in simple fonts.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_to_unicode_uses_another_cmap() {
    let composite = "/Subtype /Type0 /BaseFont /Mixed /Encoding /Identity-H /DescendantFonts [6 0 R]";
    let base = ("", "2 beginbfchar <0022> <0059> <0023> <005A> endbfchar");
    for (font, used, codes, expected) in [
        (composite, "/UseCMap 11 0 R", "00220023", ['X', 'Z']),
        // CID 35 of Adobe-Japan1 is B.
        (composite, "/UseCMap /Adobe-Japan1-UCS2", "00220023", ['X', 'B']),
        ("/Subtype /TrueType /BaseFont /Arial", "/UseCMap 11 0 R", "2223", ['X', 'Z']),
        ("/Subtype /Type1 /BaseFont /Arial", "/UseCMap 11 0 R", "2223", ['X', 'Z']),
    ] {
        let cmaps = [(used, "1 beginbfchar <0022> <0058> endbfchar"), base];
        let pdf = page(&format!("{font} /ToUnicode 10 0 R"), &cmaps, codes);
        let text: Vec<_> = glyphs_and_text(&pdf, TINY_GLYF, InterpreterSettings::default()).into_iter().map(|(_, text)| text).collect();
        assert_eq!(text, expected.map(|c| Some(BfString::Char(c))), "{font} {used}");
    }
}

/// A `.notdef` range is for the codes that no CMap of the chain maps (ISO 32000-2 §9.7.6.3). The
/// codespace of a used CMap counts for a user that has none, and its writing mode never counts.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_user_of_a_cmap_keeps_what_is_its_own() {
    let user = ("/UseCMap 11 0 R", "1 beginnotdefrange <0040> <0050> 3 endnotdefrange");
    // A bf entry, which only an encoding that is not valid has, gives <0043> a CID. The one for <0044>
    // does not count beside the .notdef range.
    let used = (
        "",
        "1 begincidchar <0041> 1 endcidchar 2 beginbfchar <0043> <0005> <0044> <0006> endbfchar \
         2 beginnotdefrange <0042> <0042> 4 <0044> <0060> 4 endnotdefrange",
    );
    assert_eq!(glyphs(&page(ENCODED, &[user, used], "00410042004300440060"), TINY_GLYF), [1, 3, 5, 3, 4]);

    let parse = |data: &str, base| CMap::parse_with_base(data.as_bytes(), base, 0, |_| None);
    let cmap = parse(user.1, parse(used.1, None)).unwrap();
    assert_eq!([0x41, 0x42, 0x43, 0x60].map(|code| cmap.lookup_cid_code_in_ranges(code, 2)), [Some(1), Some(3), Some(3), Some(4)]);

    // The CID that the range of the user gives its last code is too large.
    let too_large = parse("1 begincidrange <00000000> <FFFFFFFF> 2147483647 endcidrange", parse("1 begincidchar <FFFFFFFF> 1 endcidchar", None));
    assert_eq!(too_large.unwrap().lookup_cid_code(u32::MAX, 4), Some(1));

    let horizontal = parse("", Some(CMap::identity_v())).unwrap();
    assert_eq!(horizontal.lookup_cid_code(7, 2), Some(7));
    assert_eq!([1, 2].map(|len| horizontal.in_codespace(7, len)), [false, true]);
    assert_eq!(horizontal.metadata().writing_mode, None);
    let with_a_codespace = parse("1 begincodespacerange <00> <7F> endcodespacerange", Some(CMap::identity_h())).unwrap();
    assert_eq!([1, 2].map(|len| with_a_codespace.in_codespace(7, len)), [true, false]);
}
