//! `write_raster::write_pages_with_options`: vector colors in the ICC profile of the page's image.

#![cfg(all(feature = "write-raster", feature = "raster"))]

use craft_pdf::{
    open_slice,
    raster::{self, Options, RenderCache},
    write_raster::{
        ContentFillRule, ContentOp, ContentPath, ContentStroke, DeviceColor, Image, Page, PathElement, SelectionFont, VectorColors, VectorContent,
        WriteOptions, write_pages_with_options, write_pages_with_vector_content,
    },
};

/// The one pixel of every page's image. [`rgb`] is the vector color with the same components.
const SAMPLES: [u8; 3] = [200, 60, 30];

fn rgb() -> DeviceColor {
    DeviceColor::Rgb(SAMPLES.map(|sample| f64::from(sample) / 255.0))
}

/// A linear RGB profile (ICC v2, colorants and curves) whose red and blue are the blue and red of
/// sRGB, so the reader draws a color in it unlike the same numbers in its device RGB. The device
/// model stays blank: the reader skips the transform of a profile whose model reads `sRGB`.
fn profile() -> Vec<u8> {
    // An s15Fixed16Number (ICC.1 §4.6).
    let s15f16 = |value: f64| ((value * 65536.0).round() as i32).to_be_bytes();
    let xyz = |[x, y, z]: [f64; 3]| [b"XYZ ".as_slice(), &[0; 4], &s15f16(x), &s15f16(y), &s15f16(z)].concat();
    // A `curveType` with one entry, a gamma of 1.
    let linear = [b"curv".as_slice(), &[0; 4], &1u32.to_be_bytes(), &0x0100u16.to_be_bytes()].concat();
    // sRGB's blue, green and red colorants, adapted to D50.
    let tags = [
        (*b"rXYZ", xyz([0.1431, 0.0606, 0.7141])),
        (*b"gXYZ", xyz([0.3851, 0.7169, 0.0971])),
        (*b"bXYZ", xyz([0.4361, 0.2225, 0.0139])),
        (*b"rTRC", linear.clone()),
        (*b"gTRC", linear.clone()),
        (*b"bTRC", linear),
    ];
    let start = 128 + 4 + 12 * tags.len();
    let (mut table, mut data) = (Vec::new(), Vec::new());
    for (signature, tag) in &tags {
        table.extend_from_slice(signature);
        table.extend_from_slice(&u32::try_from(start + data.len()).unwrap().to_be_bytes());
        table.extend_from_slice(&u32::try_from(tag.len()).unwrap().to_be_bytes());
        data.extend_from_slice(tag);
        data.resize(data.len().next_multiple_of(4), 0);
    }
    let mut profile = vec![0; 128];
    profile[0..4].copy_from_slice(&u32::try_from(start + data.len()).unwrap().to_be_bytes());
    profile[8..12].copy_from_slice(&[2, 0x10, 0, 0]);
    profile[12..16].copy_from_slice(b"mntr");
    profile[16..20].copy_from_slice(b"RGB ");
    profile[20..24].copy_from_slice(b"XYZ ");
    profile[36..40].copy_from_slice(b"acsp");
    for (i, value) in [0.9642, 1.0, 0.8249].into_iter().enumerate() {
        profile[68 + 4 * i..72 + 4 * i].copy_from_slice(&s15f16(value));
    }
    profile.extend_from_slice(&u32::try_from(tags.len()).unwrap().to_be_bytes());
    profile.extend(table);
    profile.extend(data);
    profile
}

/// A 60 × 20 pt page that its image fills, with `icc` as the image's profile.
fn page(icc: Option<Vec<u8>>) -> Page {
    Page {
        paper: (60.0, 20.0),
        rect: (0.0, 0.0, 60.0, 20.0),
        image: Some(Image { width: 1, height: 1, channels: 3, data: SAMPLES.to_vec(), icc }),
        ..Default::default()
    }
}

/// A fill of `color` over the left third of [`page`].
fn fill(color: DeviceColor) -> ContentOp {
    let elements = vec![
        PathElement::MoveTo([0.0, 0.0]),
        PathElement::LineTo([20.0, 0.0]),
        PathElement::LineTo([20.0, 20.0]),
        PathElement::LineTo([0.0, 20.0]),
        PathElement::Close,
    ];
    ContentOp::Path(ContentPath { elements, fill: Some((color, ContentFillRule::NonZero)), stroke: None })
}

/// A stroke of `color` over the middle third of [`page`].
fn stroke(color: DeviceColor) -> ContentOp {
    let stroke = ContentStroke { color, width: 20.0, cap: 0, join: 0, miter_limit: 10.0, dashes: Vec::new(), dash_offset: 0.0 };
    ContentOp::Path(ContentPath {
        elements: vec![PathElement::MoveTo([20.0, 10.0]), PathElement::LineTo([40.0, 10.0])],
        fill: None,
        stroke: Some(stroke),
    })
}

fn in_image_profile() -> WriteOptions {
    WriteOptions::new().vector_colors(VectorColors::ImageProfile)
}

/// The colors the reader draws on page `index` of `pdf` in the middle of the fill, of the stroke
/// and of the image's bare third.
fn fill_stroke_image(pdf: &[u8], index: usize) -> [[u8; 3]; 3] {
    let document = open_slice(pdf, None).unwrap();
    let options = Options { background: [255; 4], ..Default::default() };
    let drawn = raster::render(&document.pages()[index], &RenderCache::new(), &Default::default(), &options).unwrap();
    assert!(drawn.diagnostics.is_empty(), "{:?}", drawn.diagnostics);
    assert_eq!((drawn.width, drawn.height), (60, 20));
    [10, 30, 50].map(|x| [0, 1, 2].map(|channel| drawn.bytes()[(10 * 60 + x) * 4 + channel]))
}

/// Whether the reader drew two colors alike. The image's samples and a vector color can take
/// different paths through the profile, so the last digit may differ.
fn alike(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2)
}

/// A fill and a stroke with the components of the image's samples are the image's color on a page
/// whose image has the profile, and on a page of the same file whose image has none.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_vector_color_in_the_image_profile_is_drawn_as_the_image_of_its_page() {
    let vectors = VectorContent { operations: vec![fill(rgb()), stroke(rgb())] };
    let pdf = write_pages_with_options(
        &[page(Some(profile())), page(None)],
        &[vectors.clone(), vectors],
        &SelectionFont::default(),
        None,
        &in_image_profile(),
    )
    .unwrap();

    let [filled, stroked, tagged] = fill_stroke_image(&pdf, 0);
    assert!(alike(filled, tagged) && alike(stroked, tagged), "with the profile: fill {filled:?}, stroke {stroked:?}, image {tagged:?}");
    let [filled, stroked, untagged] = fill_stroke_image(&pdf, 1);
    assert!(alike(filled, untagged) && alike(stroked, untagged), "without a profile: fill {filled:?}, stroke {stroked:?}, image {untagged:?}");
    // Were the two images alike, device colors would match them both.
    assert!(!alike(tagged, untagged), "the profile changes what the reader draws: {tagged:?} and {untagged:?}");
}

/// A gray has no place in an RGB profile. It stays a device color, and the page names no color
/// space for it.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_color_with_other_components_than_the_profile_is_written_as_before() {
    let pages = [page(Some(profile()))];
    let vectors = [VectorContent { operations: vec![fill(DeviceColor::Gray(0.5)), stroke(DeviceColor::Gray(0.5))] }];
    let before = write_pages_with_vector_content(&pages, &vectors, &SelectionFont::default(), None).unwrap();
    let written = write_pages_with_options(&pages, &vectors, &SelectionFont::default(), None, &in_image_profile()).unwrap();
    assert!(written == before, "the file changed:\n{}", String::from_utf8_lossy(&written));
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn the_default_options_write_the_file_of_the_function_without_options() {
    let pages = [page(Some(profile()))];
    let vectors = [VectorContent { operations: vec![fill(rgb()), stroke(rgb())] }];
    let before = write_pages_with_vector_content(&pages, &vectors, &SelectionFont::default(), None).unwrap();
    let written = write_pages_with_options(&pages, &vectors, &SelectionFont::default(), None, &WriteOptions::new()).unwrap();
    assert!(written == before, "the file changed:\n{}", String::from_utf8_lossy(&written));
}
