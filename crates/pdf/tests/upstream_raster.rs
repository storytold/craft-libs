//! Portable regressions adapted from PdfCraft 7437bde378f43856eada40af25b983812e615e8a and
//! a2ec27b4775f53c40cad3456936d9406611e3a8d (MIT OR Apache-2.0). Of the viewport-cull tests at the
//! end, `an_image_outside_the_clip_is_not_decoded` and
//! `a_form_in_a_pattern_cell_or_a_type3_glyph_is_drawn` are adapted from pdfcer (MIT, same
//! author as this change); the ink-sink one is written for craft-libs.
#![cfg(feature = "raster")]
use craft_pdf::{
    open_slice,
    raster::{self, Options, RenderCache},
};

struct Pixels {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}
fn render(bytes: &[u8]) -> Pixels {
    let pdf = open_slice(bytes, None).unwrap();
    let raster =
        raster::render(&pdf.pages()[0], &RenderCache::new(), &Default::default(), &Options { background: [255; 4], ..Default::default() }).unwrap();
    assert!(raster.diagnostics.is_empty(), "{:?}", raster.diagnostics);
    Pixels { width: raster.width, height: raster.height, rgba: raster.bytes().to_vec() }
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_shape_glyph_fills_and_strokes_at_one_opacity() {
    let content = "/Half gs 0 g BT /T 40 Tf 20 20 Td (a) Tj ET";
    let glyph = "1000 0 0 0 1000 1000 d1 200 w 250 250 500 500 re B";
    let pdf = |content: &str, glyph: &str| {
        format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
         2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 80 80] /Contents 4 0 R\n\
         /Resources << /Font << /T 5 0 R >> /ExtGState << /Half << /ca 0.5 /CA 0.5 >>\n\
         /Multiply << /BM /Multiply >> /Coverage << /AIS true /ca 0.5 /CA 0.5 >>\n\
         /HalfMask << /SMask << /S /Alpha /G 8 0 R >> >> >> >> >> endobj\n\
         4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n\
         5 0 obj << /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000]\n\
         /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << /a 6 0 R >>\n\
         /Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths [1000]\n\
         /Resources << /ExtGState << /Hidden << /SMask << /S /Alpha /G 7 0 R >> >> /Unmasked << /SMask /None >> >> >> >> endobj\n\
         6 0 obj << /Length {} >> stream\n{glyph}\nendstream endobj\n\
         7 0 obj << /Type /XObject /Subtype /Form /BBox [0 0 80 80]\n\
         /Group << /S /Transparency /CS /DeviceGray /I true >> /Length 3 >> stream\nq Q\nendstream endobj\n\
         8 0 obj << /Type /XObject /Subtype /Form /BBox [0 0 80 80]\n\
         /Group << /S /Transparency /CS /DeviceGray /I true >> /Resources << /ExtGState << /H << /ca 0.5 >> >> >>\n\
         /Length 20 >> stream\n/H gs 0 0 80 80 re f\nendstream endobj\n\
         trailer << /Root 1 0 R >>\n%%EOF",
            content.len(),
            glyph.len()
        )
    };
    let page = render(pdf(content, glyph).as_bytes());
    assert_eq!((page.width, page.height), (80, 80));
    for (x, part) in [(28, "stroke"), (32, "overlap"), (40, "fill")] {
        let i = ((40 * page.width + x) * 4) as usize;
        assert_rgb(page.rgba[i..i + 4].try_into().unwrap(), [128; 3], part);
    }
    let center = ((40 * page.width + 40) * 4) as usize;
    let next = render(pdf(content, &format!("{glyph} 400 400 200 200 re f")).as_bytes());
    assert_rgb(next.rgba[center..center + 4].try_into().unwrap(), [64; 3], "a later fill accumulates normally");

    let multiply = "0 0 1 rg 0 0 80 80 re f /Half gs /Multiply gs 1 0 0 rg BT /T 40 Tf 20 20 Td (a) Tj ET";
    let multiplied = render(pdf(multiply, glyph).as_bytes());
    assert_rgb(multiplied.rgba[center..center + 4].try_into().unwrap(), [0, 0, 128], "the glyph keeps Multiply over its backdrop");

    let coverage = render(pdf("/Coverage gs 0 g BT /T 40 Tf 20 20 Td (a) Tj ET", glyph).as_bytes());
    let overlap = ((40 * coverage.width + 32) * 4) as usize;
    assert_rgb(coverage.rgba[overlap..overlap + 4].try_into().unwrap(), [64; 3], "alpha-as-shape retains partial coverage");

    let local_mask = render(pdf(content, &glyph.replace("d1", "d1 /Hidden gs")).as_bytes());
    assert_rgb(local_mask.rgba[center..center + 4].try_into().unwrap(), [128; 3], "a shape glyph ignores its local soft mask");

    let masked = "/Half gs /HalfMask gs 0 g BT /T 40 Tf 20 20 Td (a) Tj ET";
    let inherited_mask = render(pdf(masked, &glyph.replace("d1", "d1 /Unmasked gs")).as_bytes());
    assert_rgb(inherited_mask.rgba[center..center + 4].try_into().unwrap(), [191; 3], "a shape glyph applies its inherited soft mask once");
}

/// An axial shading fills a pattern cell even when the page is rendered smaller than the cell
/// or the caller requests just a tile. The upper and lower corners show opposite gradient ends.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn shading_covers_pattern_cell_at_each_viewport_scale() {
    let content = "/Pattern cs /P scn 5 6 150 108 re f";
    let bytes = format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
         2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 160 120] /Contents 4 0 R /Resources << /Pattern << /P 5 0 R >> >> >> endobj\n\
         4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n\
         5 0 obj << /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 200 144] /XStep 200 /YStep 144\n\
         /Matrix [.75 0 0 -.75 5 114] /Resources << /Shading << /S << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 0 144]\n\
         /Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >> /Extend [true true] >> >> >> /Length 5 >>\n\
         stream\n/S sh\nendstream endobj\ntrailer << /Root 1 0 R >>\n%%EOF",
        content.len()
    );
    let pdf = open_slice(bytes.as_bytes(), None).unwrap();
    for (scale, size, offset) in [(0.5, [80, 60], [0.0, 0.0]), (1.5, [180, 150], [30.0, 15.0])] {
        let opts = Options { scale: [scale; 2], size: Some(size), offset, background: [255; 4], ..Default::default() };
        let image = raster::render(&pdf.pages()[0], &RenderCache::new(), &Default::default(), &opts).unwrap();
        for x in [size[0] / 10, size[0] * 9 / 10] {
            for (y, upper) in [(size[1] / 10, true), (size[1] * 9 / 10, false)] {
                let i = ((y * image.width + x) * 4) as usize;
                let rgb = &image.bytes()[i..i + 3];
                assert!(rgb[1] < 8 && if upper { rgb[0] > rgb[2] } else { rgb[2] > rgb[0] }, "{scale} ({x}, {y}): {rgb:?}");
            }
        }
    }
}

// These frozen RGB8 values were computed outside the renderer in f64 from the
// CIE Lab inverse, the full XYZ adaptation matrix B^-1 diag(B*D65 / B*white) B,
// and the standard sRGB matrix/transfer function. No production helper is used.
// Bradford reference: https://www.color.org/chadtag/ (ICC TN 02-2003).
// White points: D50 [0.96422, 1, 0.82521], E [1, 1, 1],
// D65 [0.95047, 1, 1.08883]. D65 adaptation is the identity.
const SAMPLES: [[f64; 3]; 4] = [[50.0, 0.0, 0.0], [40.0, 20.0, -60.0], [70.0, -50.0, 30.0], [100.0, 0.0, 0.0]];
const D50: [[u8; 3]; 4] = [[119, 119, 119], [67, 86, 194], [66, 194, 113], [255, 255, 255]];

fn patch(space: &str, operands: &str) -> [u8; 4] {
    let content = format!("/C cs {operands} sc 0 0 20 20 re f");
    let bytes = format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
         2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 20 20] /Resources << /ColorSpace << /C {space} >> >> /Contents 4 0 R >> endobj\n\
         4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n\
         trailer << /Root 1 0 R >>\n%%EOF",
        content.len()
    )
    .into_bytes();
    let page = render(&bytes);
    assert_eq!((page.width, page.height), (20, 20));
    page.rgba.get((10 * 20 + 10) * 4..(10 * 20 + 10) * 4 + 4).unwrap().try_into().unwrap()
}

fn assert_rgb(actual: [u8; 4], expected: [u8; 3], context: &str) {
    assert_eq!(actual[3], 255, "{context}: {actual:?}");
    for (got, want) in actual.into_iter().zip(expected) {
        assert!(got.abs_diff(want) <= 1, "{context}: got {actual:?}, expected {expected:?}");
    }
}

fn check_white(white: &str, expected: [[u8; 3]; 4]) {
    let space = format!("[/Lab << /WhitePoint {white} /Range [-100 100 -100 100] >>]");
    for (sample, expected) in SAMPLES.into_iter().zip(expected) {
        let operands = format!("{} {} {}", sample[0], sample[1], sample[2]);
        assert_rgb(patch(&space, &operands), expected, &format!("{white} Lab {sample:?}"));
    }
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn lab_bradford_d50_neutral_and_chromatic_oracles() {
    check_white("[0.96422 1 0.82521]", D50);
}

// Fixed zlib streams encode the two known rows in each case. These values are
// independent of the decoder and preserve packed row padding in 1/2/4-bit RGB.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn tiff_predictor_packed_rgb_rows_keep_their_byte_boundaries() {
    use craft_pdf::syntax::object::{FromBytes, Object};
    struct RowCase {
        bpc: u8,
        columns: u32,
        compressed: &'static [u8],
        expected: &'static [u8],
        masks: &'static [u8],
    }
    let cases = [
        RowCase { bpc: 1, columns: 1, compressed: &[120, 156, 107, 112, 0, 0, 1, 66, 0, 193], expected: &[128, 64], masks: &[224] },
        RowCase { bpc: 2, columns: 1, compressed: &[120, 156, 59, 96, 0, 0, 1, 178, 0, 241], expected: &[192, 48], masks: &[252] },
        RowCase {
            bpc: 4,
            columns: 1,
            compressed: &[120, 156, 251, 192, 192, 207, 0, 0, 3, 226, 1, 0],
            expected: &[240, 0, 15, 0],
            masks: &[255, 240],
        },
        RowCase {
            bpc: 1,
            columns: 3,
            compressed: &[120, 156, 155, 217, 16, 213, 0, 0, 5, 28, 1, 244],
            expected: &[136, 128, 80, 128],
            masks: &[255, 128],
        },
        RowCase {
            bpc: 8,
            columns: 1,
            compressed: &[120, 156, 251, 207, 192, 192, 240, 159, 1, 0, 7, 254, 1, 255],
            expected: &[255, 0, 0, 0, 255, 0],
            masks: &[255, 255, 255],
        },
    ];
    for RowCase { bpc, columns, compressed, expected, masks } in cases {
        let mut bytes = format!(
            "<< /Filter /FlateDecode /DecodeParms << /Predictor 2 /Colors 3 /BitsPerComponent {bpc} /Columns {columns} >> /Length {} >> stream\n",
            compressed.len()
        )
        .into_bytes();
        bytes.extend_from_slice(compressed);
        bytes.extend_from_slice(b"\nendstream");
        let Object::Stream(stream) = Object::from_bytes(&bytes).unwrap() else { panic!("stream expected") };
        let decoded = stream.decoded().unwrap();
        assert_eq!(decoded.len(), expected.len());
        for ((actual, expected), mask) in decoded.iter().zip(expected).zip(masks.iter().cycle()) {
            assert_eq!(actual & mask, *expected, "{bpc}-bit RGB, {columns} columns");
        }
    }
}

fn pixel(page: &Pixels, x: u32, y: u32) -> &[u8] {
    let i = ((y * page.width + x) * 4) as usize;
    &page.rgba[i..i + 4]
}

/// A one-page PDF: `page` holds the page dictionary's entries besides its tree links and
/// contents (the media box, resources, annotations), and `objects` the objects from 5 on.
fn one_page(page: &str, content: &[u8], objects: &[u8]) -> Vec<u8> {
    let mut pdf = format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
         2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R {page} /Contents 4 0 R >> endobj\n\
         4 0 obj << /Length {} >> stream\n",
        content.len()
    )
    .into_bytes();
    pdf.extend_from_slice(content);
    pdf.extend_from_slice(b"\nendstream endobj\n");
    pdf.extend_from_slice(objects);
    pdf.extend_from_slice(b"\ntrailer << /Root 1 0 R >>\n%%EOF\n");
    pdf
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn packed_gray_image_draws_like_the_same_eight_bit_image() {
    let page = |bits: u8, decode: &str, data: &[u8]| {
        let mut image = format!(
            "5 0 obj << /Type /XObject /Subtype /Image /Width 4 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent {bits} {decode} /Length {} >> stream\n",
            data.len()
        )
        .into_bytes();
        image.extend_from_slice(data);
        image.extend_from_slice(b"\nendstream endobj");
        one_page("/MediaBox [0 0 4 2] /Resources << /XObject << /Im0 5 0 R >> >>", b"q 4 0 0 2 0 0 cm /Im0 Do Q", &image)
    };
    let packed = [0xAF, 0x51];
    let levels = [255, 0, 255, 0, 0, 255, 0, 255];
    for decode in ["", "/Decode [1 0]"] {
        let packed_pdf = page(1, decode, &packed);
        let one_bit = render(&packed_pdf);
        let eight_bit = render(&page(8, decode, &levels));
        assert_eq!((one_bit.width, one_bit.height), (4, 2));
        assert_eq!(one_bit.rgba, eight_bit.rgba, "{decode}");

        let pdf = open_slice(&packed_pdf, None).unwrap();
        let opts = Options { scale: [0.5; 2], background: [255; 4], ..Default::default() };
        let small = raster::render(&pdf.pages()[0], &RenderCache::new(), &Default::default(), &opts).unwrap();
        assert_eq!((small.width, small.height), (2, 1));
        for px in small.bytes().as_chunks::<4>().0 {
            assert!(px[0] > 0 && px[0] < 255 && px[0] == px[1] && px[1] == px[2] && px[3] == 255, "{px:?}");
        }
        println!("Minified packed gray pixels {decode}: {:?}", small.bytes());
    }
}

fn type4_mesh_page(data: &[u8]) -> Pixels {
    let mut objects = format!(
        "5 0 obj << /ShadingType 4 /ColorSpace /DeviceRGB /BitsPerCoordinate 8 /BitsPerComponent 8 /BitsPerFlag 8 \
         /Decode [0 255 0 255 0 1 0 1 0 1] /Length {} >> stream\n",
        data.len()
    )
    .into_bytes();
    objects.extend_from_slice(data);
    objects.extend_from_slice(b"\nendstream endobj");
    let page = render(&one_page("/MediaBox [0 0 50 50] /Resources << /Shading << /Sh0 5 0 R >> >>", b"/Sh0 sh", &objects));
    assert_eq!((page.width, page.height), (50, 50));
    page
}

/// PdfCraft ledger hayro-interpret (36) (#3035): two triangles of a mesh that share an edge cover it
/// together. Testing only each pixel's corner, strictly inside a triangle, left the shared
/// diagonal white, and a pixel row or column along the mesh's own sides.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn mesh_triangles_sharing_an_edge_leave_no_seam() {
    // A red square from 10 to 40 on a 50 × 50 page, cut along its diagonal; in device space
    // the diagonal runs through pixel centers and corners alike.
    let vertex = |flag: u8, x: u8, y: u8| [flag, x, y, 255, 0, 0];
    let (lo, hi) = (10, 40);
    let mut triangles = Vec::new();
    for [a, b, c] in [[(lo, lo), (hi, lo), (hi, hi)], [(lo, lo), (hi, hi), (lo, hi)]] {
        for (x, y) in [a, b, c] {
            triangles.extend(vertex(0, x, y));
        }
    }
    // Each triangle as its own three vertices, and the second one as a strip (flag 1).
    let mut strip = Vec::new();
    for (flag, (x, y)) in [(0, (lo, lo)), (0, (hi, lo)), (0, (hi, hi)), (2, (lo, hi))] {
        strip.extend(vertex(flag, x, y));
    }
    for (label, data) in [("separate triangles", triangles), ("a strip", strip)] {
        let page = type4_mesh_page(&data);
        let (mut white_inside, mut red_outside) = (Vec::new(), Vec::new());
        for y in 0..50 {
            for x in 0..50 {
                let p = pixel(&page, x, y);
                let inside = (10..40).contains(&x) && (10..40).contains(&y);
                if inside && p != [255, 0, 0, 255] {
                    white_inside.push((x, y));
                } else if !inside && p != [255, 255, 255, 255] {
                    red_outside.push((x, y));
                }
            }
        }
        assert!(white_inside.is_empty(), "{label}: unshaded pixels inside the square: {white_inside:?}");
        assert!(red_outside.is_empty(), "{label}: shaded pixels outside the square: {red_outside:?}");
    }

    // One triangle alone, the square's upper left half: a pixel whose corner lies on its
    // diagonal is taken by its center, so one wholly across the diagonal (x + y ≥ 50 in
    // device space) is not shaded, and one wholly inside is.
    let mut data = Vec::new();
    for (x, y) in [(lo, lo), (hi, hi), (lo, hi)] {
        data.extend(vertex(0, x, y));
    }
    let page = type4_mesh_page(&data);
    let (mut spilled, mut missing) = (Vec::new(), Vec::new());
    for y in 10..40 {
        for x in 10..40 {
            let p = pixel(&page, x, y);
            if x + y >= 50 && p == [255, 0, 0, 255] {
                spilled.push((x, y));
            } else if x + y + 2 <= 50 && p != [255, 0, 0, 255] {
                missing.push((x, y));
            }
        }
    }
    assert!(spilled.is_empty(), "shaded pixels wholly across the diagonal: {spilled:?}");
    assert!(missing.is_empty(), "unshaded pixels wholly inside the triangle: {missing:?}");
}

/// Synthetic ICC profiles and colour sampling for the ICC profile cache trial.
mod default_color_spaces {
    use super::{Pixels, render};

    const WIDTH: usize = 130;
    pub(super) const RED: [u8; 3] = [255, 0, 0];
    pub(super) const BLUE: [u8; 3] = [0, 0, 255];

    /// An s15Fixed16Number (ICC.1 §4.6).
    fn s15f16(value: f64) -> [u8; 4] {
        ((value * 65536.0).round() as i32).to_be_bytes()
    }

    /// An ICC v2 profile of device class `class` for the color space `space`, with `tags`
    /// (signature, data) in that order. The device model stays blank: hayro skips the transform
    /// of a profile whose model reads `sRGB`.
    fn icc(class: &[u8; 4], space: &[u8; 4], pcs: &[u8; 4], tags: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
        let start = 128 + 4 + 12 * tags.len();
        let (mut table, mut data) = (Vec::new(), Vec::new());
        for (signature, tag) in tags {
            table.extend_from_slice(signature);
            table.extend_from_slice(&u32::try_from(start + data.len()).unwrap().to_be_bytes());
            table.extend_from_slice(&u32::try_from(tag.len()).unwrap().to_be_bytes());
            data.extend_from_slice(tag);
            data.resize(data.len().next_multiple_of(4), 0);
        }
        let mut profile = vec![0; 128];
        profile[0..4].copy_from_slice(&u32::try_from(start + data.len()).unwrap().to_be_bytes());
        profile[8..12].copy_from_slice(&[2, 0x10, 0, 0]);
        profile[12..16].copy_from_slice(class);
        profile[16..20].copy_from_slice(space);
        profile[20..24].copy_from_slice(pcs);
        profile[36..40].copy_from_slice(b"acsp");
        for (i, value) in [0.9642, 1.0, 0.8249].into_iter().enumerate() {
            profile[68 + 4 * i..72 + 4 * i].copy_from_slice(&s15f16(value));
        }
        profile.extend_from_slice(&u32::try_from(tags.len()).unwrap().to_be_bytes());
        profile.extend(table);
        profile.extend(data);
        profile
    }

    fn xyz([x, y, z]: [f64; 3]) -> Vec<u8> {
        [b"XYZ ".as_slice(), &[0; 4], &s15f16(x), &s15f16(y), &s15f16(z)].concat()
    }

    /// A `curveType` tag: one entry is a gamma (u8Fixed8), more are points spread evenly over 0..1.
    fn curve(points: &[u16]) -> Vec<u8> {
        let mut tag = [b"curv".as_slice(), &[0; 4], &u32::try_from(points.len()).unwrap().to_be_bytes()].concat();
        for point in points {
            tag.extend_from_slice(&point.to_be_bytes());
        }
        tag
    }

    /// sRGB's red, green and blue colorants, adapted to D50.
    const SRGB_COLORANTS: [[f64; 3]; 3] = [[0.4361, 0.2225, 0.0139], [0.3851, 0.7169, 0.0971], [0.1431, 0.0606, 0.7141]];

    /// A linear RGB profile whose red, green and blue take the sRGB colorants `primaries` names:
    /// with `[1, 2, 0]` red is drawn as sRGB green.
    pub(super) fn rgb_profile(primaries: [usize; 3]) -> Vec<u8> {
        let mut tags = Vec::new();
        for (signature, primary) in [*b"rXYZ", *b"gXYZ", *b"bXYZ"].into_iter().zip(primaries) {
            tags.push((signature, xyz(SRGB_COLORANTS[primary])));
        }
        for signature in [*b"rTRC", *b"gTRC", *b"bTRC"] {
            tags.push((signature, curve(&[0x0100])));
        }
        icc(b"mntr", b"RGB ", b"XYZ ", &tags)
    }

    pub(super) fn profile_stream(n: u8, profile: Vec<u8>) -> (String, Vec<u8>) {
        (format!("<< /N {n} /Length {} >>", profile.len()), profile)
    }

    /// A 130 × 70 pt page that draws `content` with `resources`, whose objects 5, 6, … are the
    /// streams `objects`.
    pub(super) fn page_pdf(content: &str, resources: &str, objects: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut pdf = format!(
            "%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
             2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
             3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 130 70] /Contents 4 0 R /Resources {resources} >> endobj\n\
             4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n",
            content.len()
        )
        .into_bytes();
        for (i, (dict, data)) in objects.iter().enumerate() {
            pdf.extend(format!("{} 0 obj {dict} stream\n", i + 5).bytes());
            pdf.extend_from_slice(data);
            pdf.extend_from_slice(b"\nendstream endobj\n");
        }
        pdf.extend_from_slice(b"trailer << /Root 1 0 R >>\n%%EOF");
        pdf
    }

    /// Draw `content` with `resources` on a 130 × 70 pt page whose objects 5, 6, … are the
    /// streams `objects`, and give the color at each of `points` (from the top left).
    pub(super) fn colors(content: &str, resources: &str, objects: &[(String, Vec<u8>)], points: &[(usize, usize)]) -> Vec<[u8; 3]> {
        let Pixels { width, height, rgba } = render(&page_pdf(content, resources, objects));
        assert_eq!((width as usize, height), (WIDTH, 70));
        points.iter().map(|&(x, y)| rgba[(y * WIDTH + x) * 4..][..3].try_into().unwrap()).collect()
    }

    #[track_caller]
    pub(super) fn assert_near(got: [u8; 3], want: [u8; 3], what: &str) {
        assert!(got.iter().zip(want).all(|(got, want)| got.abs_diff(want) <= 6), "{what}: got {got:?}, expected about {want:?}");
    }
}

/// PdfCraft ledger hayro-interpret (48) and the ICC profile cache key (#3020): two `/ICCBased`
/// profiles whose stream dictionaries are byte for byte the same (`/N 3` and one `/Length`)
/// each draw through their own profile. hayro cached the color space it read from a profile
/// stream by the dictionary's bytes alone, so the second profile drew through whichever was
/// read first. The profiles are linear sRGB and the same profile with red and blue swapped,
/// which draws red as blue; they have the same length.
mod icc_profile_cache {
    use super::default_color_spaces::{BLUE, RED, assert_near, colors, profile_stream, rgb_profile};

    /// An `/ICCBased` space whose profile stream is written directly in the space's array, not
    /// as an object of its own: the profile as ASCIIHex digits, each a token of its own, in
    /// upper case (a lone `f` reads as a broken `false`). Its dictionary reports the object
    /// holding the array, which is the page for every one of them.
    fn direct_space(profile: &[u8]) -> String {
        let hex: String = profile.iter().flat_map(|b| [b >> 4, b & 0xf]).map(|d| format!("{d:X} ")).collect();
        format!("[/ICCBased << /N 3 /Filter /ASCIIHexDecode /Length {} >> stream\n{hex}\nendstream]", hex.len())
    }

    /// Six 20 pt squares, side by side, filled with `1 0 0 sc` (red) in `/A` (object 5, linear
    /// sRGB), `/B` (object 6, red and blue swapped), `/A2` (object 5 again, through an array of
    /// other bytes), `/A3` (object 7, a copy of object 5), `/C` and `/D` (the two profiles
    /// again, each written directly in its array). Objects 5, 6 and 7 have the same dictionary,
    /// and so do the two direct streams.
    fn page() -> (String, String, Vec<(String, Vec<u8>)>) {
        let (srgb, swapped) = (rgb_profile([0, 1, 2]), rgb_profile([2, 1, 0]));
        assert_eq!(srgb.len(), swapped.len(), "the profiles have the same length, so the same dictionary");
        assert_ne!(srgb, swapped);
        let resources = format!(
            "<< /ColorSpace << /A [/ICCBased 5 0 R] /B [/ICCBased 6 0 R] /A2 [ /ICCBased 5 0 R ] /A3 [/ICCBased 7 0 R] /C {} /D {} >> >>",
            direct_space(&srgb),
            direct_space(&swapped)
        );
        let content = ["A", "B", "A2", "A3", "C", "D"]
            .iter()
            .enumerate()
            .map(|(i, name)| format!("/{name} cs 1 0 0 sc {} 20 20 30 re f", 2 + 21 * i))
            .collect::<Vec<_>>()
            .join("\n");
        (content, resources, vec![profile_stream(3, srgb.clone()), profile_stream(3, swapped), profile_stream(3, srgb)])
    }

    /// Each square is drawn through its own profile, whether the profile is an object or
    /// written in its array, and object 5 looked up again and its copy still draw red.
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    fn icc_profiles_with_identical_dictionaries_draw_their_own_colors() {
        let (content, resources, objects) = page();
        let points: Vec<_> = (0..6).map(|i| (12 + 21 * i, 35)).collect();
        let got = colors(&content, &resources, &objects, &points);
        let expected = [
            ("/A, object 5, linear sRGB", RED),
            ("/B, object 6, red and blue swapped", BLUE),
            ("/A2, object 5 again", RED),
            ("/A3, object 7, a copy of object 5", RED),
            ("/C, linear sRGB written in its array", RED),
            ("/D, red and blue swapped written in its array", BLUE),
        ];
        for (got, (what, want)) in got.into_iter().zip(expected) {
            assert_near(got, want, what);
        }
    }
}

/// Whether rendering a page that draws `/Big` by `content` with `settings` reports its decode failure.
fn decoded_with(content: &str, settings: &craft_pdf::interpret::InterpreterSettings) -> bool {
    let page = "/MediaBox [0 0 100 100] /Resources << /XObject << /Big 5 0 R >> >>";
    let big = b"5 0 obj << /Type /XObject /Subtype /Image /Width 20000 /Height 20000 /ColorSpace /DeviceRGB \
                /BitsPerComponent 8 /Length 3 >> stream\n\0\0\x01\nendstream endobj\n";
    let pdf = open_slice(&one_page(page, content.as_bytes(), big), None).unwrap();
    raster::render(&pdf.pages()[0], &RenderCache::new(), settings, &Options::default()).unwrap().diagnostics.image_decode_failed
}

/// Raster diagnostics describe what was drawn, so a culled image reports nothing; while inks are
/// reported nothing is culled, and that render reports every image's decode failure.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_render_that_reports_inks_decodes_an_image_outside_the_clip() {
    let settings = craft_pdf::interpret::InterpreterSettings { ink_sink: Some(std::sync::Arc::new(|_, _| {})), ..Default::default() };
    assert!(decoded_with("0 0 40 40 re W n q 30 0 0 30 60 60 cm /Big Do Q", &settings));
}

/// Craft patch (viewport cull), adapted from pdfcer (MIT, same author): an image the page shows none
/// of, here outside the clip in force, is skipped before it is decoded. `/Big`, a 20000 × 20000
/// image, fails to decode whenever it is reached, which the raster's diagnostics report.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn an_image_outside_the_clip_is_not_decoded() {
    let decoded = |content: &str| decoded_with(content, &Default::default());
    assert!(!decoded("0 0 40 40 re W n q 30 0 0 30 60 60 cm /Big Do Q"), "on the page, outside the clip");
    assert!(decoded("0 0 40 40 re W n q 30 0 0 30 30 30 cm /Big Do Q"), "overlapping the clip");
    assert!(decoded("q 0 0 40 40 re W n Q q 30 0 0 30 60 60 cm /Big Do Q"), "after the clip is restored");
}

/// Craft patch (viewport cull), adapted from pdfcer (MIT, same author): a form drawn by a tiling
/// pattern's cell or by a Type 3 glyph shows. Only the glyph cases are guarded: a glyph's
/// `/FontBBox` need not bound what it draws, and here it is deliberately misplaced, so a cull
/// there leaves the glyph blank, as does one in a soft mask the glyph sets. The pattern-cell
/// cases (a clipped fill, a cell box off the origin, a mask set in the cell) pass without the
/// pattern opt-out, and the cell's mask without the soft-mask one, because a cell's context
/// area is its own `/BBox` in its CTM's space; they keep the cell drawn if that stops being
/// true, and the pattern opt-out is a precaution.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_form_in_a_pattern_cell_or_a_type3_glyph_is_drawn() {
    let dark = |content: &str, objects: String| {
        let page = "/MediaBox [0 0 100 100] /Resources << /Pattern << /P 5 0 R >> /Font << /T3 7 0 R >> >>";
        let pdf = open_slice(&one_page(page, content.as_bytes(), objects.as_bytes()), None).unwrap();
        let options = Options { background: [255; 4], ..Default::default() };
        let raster = raster::render(&pdf.pages()[0], &RenderCache::new(), &Default::default(), &options).unwrap();
        raster.bytes().chunks(4).filter(|px| px.first().is_some_and(|&r| r < 128)).count()
    };
    let form = "0 g -100 -100 300 300 re f";
    let pattern = |bbox: &str| {
        format!(
            "5 0 obj << /PatternType 1 /PaintType 1 /TilingType 1 /BBox [{bbox}] /XStep 20 /YStep 20 \
             /Resources << /XObject << /F 6 0 R >> >> /Length 5 >> stream\n/F Do\nendstream endobj\n\
             6 0 obj << /Type /XObject /Subtype /Form /BBox [{bbox}] /Length {} >> stream\n{form}\nendstream endobj\n",
            form.len()
        )
    };
    let fill = "/Pattern cs /P scn 0 0 100 100 re f";
    assert!(dark(&format!("60 60 30 30 re W n {fill}"), pattern("0 0 20 20")) > 0, "a pattern fill under a clip");
    assert!(dark(fill, pattern("-100 -100 -80 -80")) > 0, "a pattern cell off the origin");

    let type3 = |glyph: &str| {
        format!(
            "6 0 obj << /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Length {} >> stream\n{form}\nendstream endobj\n\
         7 0 obj << /Type /Font /Subtype /Type3 /FontBBox [50 50 60 60] /FontMatrix [0.1 0 0 0.1 0 0] \
         /CharProcs << /a 8 0 R >> /Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar 97 /LastChar 97 \
         /Widths [10] /Resources << /XObject << /F 6 0 R >> /Font << /Inner 12 0 R >> >> >> endobj\n\
         8 0 obj << /Length {} >> stream\n{glyph}\nendstream endobj\n\
         12 0 obj << /Type /Font /Subtype /Type3 /FontBBox [50 50 60 60] /FontMatrix [0.1 0 0 0.1 0 0] \
         /CharProcs << /b 13 0 R >> /Encoding << /Type /Encoding /Differences [98 /b] >> /FirstChar 98 /LastChar 98 \
         /Widths [10] >> endobj\n\
         13 0 obj << /Length 7 >> stream\n10 0 d0\nendstream endobj\n",
            form.len(),
            glyph.len()
        )
    };
    let show = "BT /T3 20 Tf 40 40 Td (a) Tj ET";
    assert!(dark(show, type3("10 0 d0 /F Do")) > 0, "a glyph its /FontBBox misses");
    assert!(dark(show, type3("10 0 d0 BT /Inner 10 Tf (b) Tj ET /F Do")) > 0, "a form after a glyph the glyph shows");

    // The same, with the form in a soft mask that the cell or glyph sets: white where it shows.
    let mask = |bbox: &str| {
        format!(
            "9 0 obj << /Type /ExtGState /SMask << /Type /Mask /S /Luminosity /G 10 0 R >> >> endobj
             10 0 obj << /Type /XObject /Subtype /Form /BBox [{bbox}] /Group << /S /Transparency /CS /DeviceGray >>              /Resources << /XObject << /W 11 0 R >> >> /Length 5 >> stream
/W Do
endstream endobj
             11 0 obj << /Type /XObject /Subtype /Form /BBox [{bbox}] /Length 26 >> stream
1 g -100 -100 300 300 re f
endstream endobj
"
        )
    };
    let masked = "/G gs 0 g -100 -100 300 300 re f";
    let cell = format!(
        "5 0 obj << /PatternType 1 /PaintType 1 /TilingType 1 /BBox [-100 -100 -80 -80] /XStep 20 /YStep 20          /Resources << /ExtGState << /G 9 0 R >> >> /Length {} >> stream
{masked}
endstream endobj
{}",
        masked.len(),
        mask("-100 -100 -80 -80")
    );
    assert!(dark(fill, cell) > 0, "a soft mask set in a pattern cell off the origin");
    let glyph = "10 0 d0 /G gs 0 g 0 0 10 10 re f";
    let font = format!(
        "7 0 obj << /Type /Font /Subtype /Type3 /FontBBox [50 50 60 60] /FontMatrix [0.1 0 0 0.1 0 0]          /CharProcs << /a 8 0 R >> /Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar 97 /LastChar 97          /Widths [10] /Resources << /ExtGState << /G 9 0 R >> >> >> endobj
         8 0 obj << /Length {} >> stream
{glyph}
endstream endobj
{}",
        glyph.len(),
        mask("0 0 10 10")
    );
    assert!(dark("BT /T3 20 Tf 40 40 Td (a) Tj ET", font) > 0, "a soft mask set in a glyph its /FontBBox misses");
}

/// PdfCraft #7027 (storytold/pdfcraft#6990), hayro-interpret: a `/FontFile3` that says
/// `/Subtype /Type1C` but holds a Type 1 program. Adapted from
/// `raster::tests::a_type1c_font_file_holding_a_type1_program_draws_with_it` in pdfcraft-render
/// at c97e0a867 (MIT OR Apache-2.0).
mod type1c_font_files {
    use craft_pdf::{
        open_slice,
        raster::{self, Options, RenderCache},
    };

    /// A Type 1 font program drawing `H` as a 400 by 700 box, as cleartext and an eexec
    /// section, with its two lengths (ISO 32000-2 §9.9 `/Length1`, `/Length2`; Adobe Type 1 Font
    /// Format §7). With `glyphs` false its `/CharStrings` is empty. Contributor-original.
    fn box_type1_program(glyphs: bool) -> (Vec<u8>, usize, usize) {
        /// Encrypts `plain` with the Type 1 cipher from `key` (Adobe Type 1 Font Format §7.1).
        fn encrypt(plain: &[u8], key: u16) -> Vec<u8> {
            let mut r = key;
            plain
                .iter()
                .map(|&p| {
                    let c = p ^ (r >> 8) as u8;
                    r = (u16::from(c).wrapping_add(r)).wrapping_mul(52845).wrapping_add(22719);
                    c
                })
                .collect()
        }
        // Charstrings, after lenIV (4) zero bytes: `0 500 hsbw endchar` and `0 600 hsbw 100 0
        // rmoveto 400 0 rlineto 0 700 rlineto -400 0 rlineto closepath endchar`.
        let notdef = encrypt(&[0, 0, 0, 0, 139, 248, 136, 13, 14], 4330);
        let h = encrypt(&[0, 0, 0, 0, 139, 248, 228, 13, 239, 139, 21, 248, 36, 139, 5, 139, 249, 80, 5, 252, 36, 139, 5, 9, 14], 4330);
        let mut private = b"dup /Private 8 dict dup begin\n/RD{string currentfile exch readstring pop}executeonly def\n\
/ND{noaccess def}executeonly def\n/NP{noaccess put}executeonly def\n/lenIV 4 def\n/password 5839 def\n\
/BlueValues [] def\n/MinFeature {16 16} def\n"
            .to_vec();
        let charstrings = if glyphs { vec![("/.notdef", notdef), ("/H", h)] } else { Vec::new() };
        private.extend_from_slice(format!("2 index /CharStrings {} dict dup begin\n", charstrings.len()).as_bytes());
        for (name, program) in charstrings {
            private.extend_from_slice(format!("{name} {} RD ", program.len()).as_bytes());
            private.extend_from_slice(&program);
            private.extend_from_slice(b" ND\n");
        }
        private.extend_from_slice(b"end\nend\nreadonly put\nnoaccess put\ndup /FontName get exch definefont pop\nmark currentfile closefile\n");
        let clear = b"%!PS-AdobeFont-1.0: CFN0Test 001\n11 dict begin\n/FontName /CFN0Test def\n/PaintType 0 def\n/FontType 1 def\n\
/FontMatrix [0.001 0 0 0.001 0 0] readonly def\n/FontBBox {0 0 600 700} readonly def\n/Encoding StandardEncoding def\n\
currentdict end\ncurrentfile eexec\n";
        let binary = encrypt(&[&[0u8; 4][..], &private].concat(), 55665);
        ([&clear[..], &binary].concat(), clear.len(), binary.len())
    }

    /// `HHH` in font `CFN0Test` on a 160 by 60 pt page at scale 2, its descriptor pointing at
    /// `file`: the font file entry, the stream's other entries and the program. `None` leaves the
    /// font unembedded, so the standard substitute draws it.
    fn render(file: Option<(&str, String, &[u8])>) -> Vec<u8> {
        let content = b"BT /F1 30 Tf 6 24 Td (HHH) Tj ET";
        let widths = vec!["560"; 95].join(" ");
        let entry = file.as_ref().map_or(String::new(), |(key, _, _)| format!(" /{key} 7 0 R"));
        let mut objects: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 160 60] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_vec(),
            [format!("<< /Length {} >>\nstream\n", content.len()).into_bytes(), content.to_vec(), b"\nendstream".to_vec()].concat(),
            format!("<< /Type /Font /Subtype /Type1 /BaseFont /CFN0Test /FirstChar 32 /LastChar 126 /Widths [{widths}] /FontDescriptor 6 0 R /Encoding /WinAnsiEncoding >>").into_bytes(),
            format!("<< /Type /FontDescriptor /FontName /CFN0Test /Flags 32 /FontBBox [-200 -250 1100 950] /ItalicAngle 0 /Ascent 700 /Descent -220 /CapHeight 660 /StemV 80{entry} >>").into_bytes(),
        ];
        if let Some((_, extra, program)) = file {
            objects
                .push([format!("<< /Length {}{extra} >>\nstream\n", program.len()).into_bytes(), program.to_vec(), b"\nendstream".to_vec()].concat());
        }
        let mut pdf = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            pdf.extend_from_slice(o);
            pdf.extend_from_slice(b"\nendobj\n");
        }
        let xref = pdf.len();
        pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for o in offsets {
            pdf.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
        let pdf = open_slice(&pdf, None).unwrap();
        let options = Options { scale: [2.0, 2.0], background: [255; 4], ..Default::default() };
        let raster = raster::render(&pdf.pages()[0], &RenderCache::new(), &Default::default(), &options).unwrap();
        raster.bytes().to_vec()
    }

    /// A simple font whose `/FontFile3` says `/Subtype /Type1C` (bare CFF) but holds a Type 1
    /// program, as Calamus SL writes every font, is drawn with that program, exactly as the same
    /// program under `/FontFile`, as cleartext and an eexec section or in PFB segments. It was
    /// drawn with the standard substitute. A program without glyphs still gets the substitute.
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    fn a_type1c_font_file_holding_a_type1_program_draws_with_it() {
        let (program, clear, binary) = box_type1_program(true);
        // The same program in PFB segments: text, binary, end of file.
        let segment = |kind: u8, data: &[u8]| [&[0x80, kind][..], &(data.len() as u32).to_le_bytes(), data].concat();
        let pfb = [segment(1, &program[..clear]), segment(2, &program[clear..]), vec![0x80, 3]].concat();
        let embedded = render(Some(("FontFile", format!(" /Length1 {clear} /Length2 {binary} /Length3 0"), &program)));
        // The page is 160 by 60 pt at scale 2. Each `H` is a box from 3 pt right of its origin,
        // 12 pt wide and 21 pt tall on the baseline at y 24; the origins are 16.8 pt apart.
        let dark = |x: usize, y: usize| embedded[(y * 320 + x) * 4] < 128;
        for left in [9.0, 25.8, 42.6] {
            assert!(dark(((left + 6.0) * 2.0) as usize, 51), "the box of the H at {left} pt is drawn");
        }
        assert!(!dark(46, 51) && !dark(30, 20) && !dark(30, 100), "nothing is drawn beside, above or below the boxes");
        assert_ne!(embedded, render(None), "the program draws other glyphs than the substitute");
        let type1c = " /Subtype /Type1C".to_string();
        assert_eq!(render(Some(("FontFile3", type1c.clone(), &program))), embedded, "cleartext and eexec under /Type1C");
        assert_eq!(render(Some(("FontFile3", type1c.clone(), &pfb))), embedded, "PFB segments under /Type1C");
        // A program without glyphs, which the Type 1 reader accepts with a `.notdef` of its own,
        // would draw nothing: the substitute draws instead, as before.
        let (empty, _, _) = box_type1_program(false);
        assert_eq!(render(Some(("FontFile3", type1c, &empty))), render(None), "a Type 1 program without glyphs under /Type1C");
    }
}
