//! Decoding lossless synthetic HEIF files ([`crate::testdata`]): every expected sample is known.

use crate::testdata::{Prop, Spec, build};
use crate::{Error, Options, decode, decode_thumbnail, probe, read_metadata};

/// A luma value unique enough to identify its position; chroma neutral.
fn luma(x: u32, y: u32) -> u16 {
    ((x * 7 + y * 13) % 220 + 20) as u16
}

fn grey(x: u32, y: u32) -> [u16; 3] {
    [luma(x, y), 128, 128]
}

const FULL_601: Prop = Prop::Nclx(1, 13, 6, true);

/// Decoded red channel at `(x, y)`, back in 8-bit code values.
fn at(d: &crate::Decoded, x: u32, y: u32) -> u16 {
    let ch = if d.has_alpha { 4 } else { 3 };
    d.data[((y * d.width + x) as usize) * ch] / 257
}

fn decoded(spec: &Spec) -> crate::Decoded {
    decode(&build(spec), &Options::default()).unwrap()
}

#[test]
fn a_grid_reassembles_exactly() {
    // 4 × 3 tiles of 32, cropped by the grid to 100 × 70.
    let d = decoded(&Spec { props: vec![FULL_601], ..Spec::new(100, 70, &grey) });
    assert_eq!((d.width, d.height, d.bit_depth, d.has_alpha), (100, 70, 8, false));
    for y in 0..70 {
        for x in 0..100 {
            let px = &d.data[((y * 100 + x) * 3) as usize..][..3];
            assert_eq!(px, [luma(x, y) * 257; 3], "({x}, {y})");
        }
    }
    let info = probe(&build(&Spec::new(100, 70, &grey))).unwrap();
    assert_eq!((info.width, info.height, info.coded_width, info.coded_height, info.bit_depth), (100, 70, 100, 70, 8));
}

#[test]
fn colour_follows_the_matrix_and_range() {
    // BT.601 full range, a saturated orange: within one code value of the exact conversion.
    let (y, cb, cr) = (150.0f32, 80.0, 190.0);
    let s = |_: u32, _: u32| [y as u16, cb as u16, cr as u16];
    let d = decoded(&Spec { props: vec![FULL_601], ..Spec::new(32, 32, &s) });
    let (u, v) = (cb - 128.0, cr - 128.0);
    let expected = [y + 1.402 * v, y - 0.344_136 * u - 0.714_136 * v, y + 1.772 * u].map(|c| c.clamp(0.0, 255.0));
    for (got, want) in d.data[..3].iter().zip(expected) {
        assert!((f32::from(*got) / 257.0 - want).abs() <= 1.0, "{:?} vs {expected:?}", &d.data[..3]);
    }
    assert_eq!(d.colour, crate::Colour { primaries: 1, transfer: 13, matrix: 6, full_range: true });

    // No nclx and no VUI: the H.265 defaults, limited range (16 → black, 235 → white).
    let ends = |x: u32, _: u32| [if x < 16 { 16 } else { 235 }, 128, 128];
    let d = decoded(&Spec::new(32, 32, &ends));
    assert!(!d.colour.full_range);
    assert_eq!((d.data[0], d.data[20 * 3]), (0, 65535));
}

#[test]
fn ten_bit_samples_keep_their_precision() {
    let s = |x: u32, y: u32| [(x * 31 + y) as u16 % 1024, 512, 512];
    let d = decoded(&Spec { bit_depth: 10, props: vec![FULL_601], ..Spec::new(64, 32, &s) });
    assert_eq!(d.bit_depth, 10);
    for x in [0, 1, 5, 33, 63] {
        let want = ((x * 31) % 1024) as f64 / 1023.0 * 65535.0;
        assert!((f64::from(d.data[(x * 3) as usize]) - want).abs() <= 1.0, "x {x}");
    }
}

#[test]
fn container_transforms_are_applied_like_libheif() {
    let (w, h) = (70u32, 40u32);
    let spec = |props: Vec<Prop>| Spec { props: [vec![FULL_601], props].concat(), ..Spec::new(w, h, &grey) };
    // irot: counter-clockwise quarter turns.
    let d = decoded(&spec(vec![Prop::Irot(1)]));
    assert_eq!((d.width, d.height), (h, w));
    assert_eq!(at(&d, 0, 0), luma(w - 1, 0)); // the right column becomes the top row
    assert_eq!(at(&d, h - 1, w - 1), luma(0, h - 1));
    let d = decoded(&spec(vec![Prop::Irot(2)]));
    assert_eq!(at(&d, 0, 0), luma(w - 1, h - 1));
    let d = decoded(&spec(vec![Prop::Irot(3)]));
    assert_eq!(at(&d, 0, 0), luma(0, h - 1));
    // imir: axis 0 exchanges top and bottom, axis 1 left and right (libheif's reading).
    let d = decoded(&spec(vec![Prop::Imir(0)]));
    assert_eq!((at(&d, 0, 0), at(&d, 5, 0)), (luma(0, h - 1), luma(5, h - 1)));
    let d = decoded(&spec(vec![Prop::Imir(1)]));
    assert_eq!((at(&d, 0, 0), at(&d, 0, 5)), (luma(w - 1, 0), luma(w - 1, 5)));
    // clap: centred crop moved by its offsets; a half-pixel corner goes left and down.
    let d = decoded(&spec(vec![Prop::Clap(31, 21, 3, -2)]));
    assert_eq!((d.width, d.height), (31, 21));
    // left = (70 - 31 + 6) / 2 = 22.5 → 22, top = (40 - 21 - 4) / 2 = 7.5 → 8
    assert_eq!(at(&d, 0, 0), luma(22, 8));
    // In association order: crop, then turn, then mirror.
    let d = decoded(&spec(vec![Prop::Clap(30, 20, 0, 0), Prop::Irot(1), Prop::Imir(1)]));
    assert_eq!((d.width, d.height), (20, 30));
    // The crop is (20, 10) to (49, 29); the turn brings its bottom-right corner to the top-right,
    // the left-right mirror to the top-left.
    assert_eq!(at(&d, 0, 0), luma(49, 29));
    let info = probe(&build(&spec(vec![Prop::Irot(1)]))).unwrap();
    assert_eq!((info.width, info.height, info.coded_width, info.coded_height), (h, w, w, h));
    // Transforms off: as coded.
    let d = decode(&build(&spec(vec![Prop::Irot(1)])), &Options { apply_transforms: false, ..Default::default() }).unwrap();
    assert_eq!((d.width, d.height, at(&d, 3, 2)), (w, h, luma(3, 2)));
}

/// `probe` and `decode` agree on every aperture. One that is empty, larger than the image or partly
/// outside it on either side crops nothing, and the transforms after it still apply.
#[test]
fn an_impossible_clean_aperture_keeps_the_whole_image() {
    let (w, h) = (70u32, 40u32);
    // In color, so that the chroma upsampling an odd crop selects would show.
    let samples = |x: u32, y: u32| [luma(x, y), (x * 3) as u16, (y * 5) as u16];
    let file = |props: Vec<Prop>| build(&Spec { props: [vec![FULL_601], props].concat(), ..Spec::new(w, h, &samples) });
    let agreed = |props: Vec<Prop>| {
        let bytes = file(props.clone());
        let (info, d) = (probe(&bytes).unwrap(), decode(&bytes, &Options::default()).unwrap());
        assert_eq!((info.width, info.height, info.coded_width, info.coded_height), (d.width, d.height, w, h), "{props:?}");
        d
    };
    let (whole, turned) = (agreed(vec![]), agreed(vec![Prop::Irot(1)]));
    assert_eq!((turned.width, turned.height), (h, w));
    // The whole image, and rectangles that touch each edge.
    assert_eq!(agreed(vec![Prop::Clap(w, h, 0, 0)]), whole);
    for (ho, vo) in [(-5, 0), (5, 0), (0, -5), (0, 5)] {
        let d = agreed(vec![Prop::Clap(60, 30, ho, vo)]);
        assert_eq!((d.width, d.height), (60, 30), "{ho} {vo}");
    }
    for clap in [
        // an empty side
        Prop::Clap(0, h, 0, 0),
        Prop::Clap(w, 0, 0, 0),
        // larger than the image
        Prop::Clap(w + 1, h, 0, 0),
        Prop::Clap(w, h + 1, 0, 0),
        // one pixel past the left, right, upper and lower edges
        Prop::Clap(60, 30, -6, 0),
        Prop::Clap(60, 30, 6, 0),
        Prop::Clap(60, 30, 0, -6),
        Prop::Clap(60, 30, 0, 6),
    ] {
        assert_eq!(agreed(vec![clap.clone()]), whole, "{clap:?}");
        assert_eq!(agreed(vec![clap.clone(), Prop::Irot(1)]), turned, "{clap:?}");
        // With the transforms off, the file opens as well.
        let as_coded = Options { apply_transforms: false, ..Default::default() };
        assert_eq!(decode(&file(vec![clap.clone()]), &as_coded).unwrap(), whole, "{clap:?}");
        // The other chroma filter, and the samples as bytes.
        let apple = Options { chroma: crate::Chroma::Apple, ..Default::default() };
        let bytes = |props| crate::decode_ne_bytes(&file(props), &apple).unwrap();
        assert_eq!(bytes(vec![clap.clone(), Prop::Irot(1)]), bytes(vec![Prop::Irot(1)]), "{clap:?}");
    }
    // The aperture is measured on the image as the transforms before it leave it.
    assert_eq!(agreed(vec![Prop::Irot(1), Prop::Clap(w, h, 0, 0)]), turned);
}

#[test]
fn an_impossible_clean_aperture_keeps_the_whole_thumbnail() {
    // Items 1 to 4 are the photo's tiles, 5 is the photo and 6 the thumbnail, which gets the photo's
    // `clap` only when `relisted` names it. The crop comes before the quarter turn.
    let thumbnail = |clap: Prop, relisted: Vec<(u16, &'static [u8; 4], usize)>| {
        let props = vec![FULL_601, clap, Prop::Irot(1)];
        let bytes = build(&Spec { props, thumbnail: Some(&grey), relisted, ..Spec::new(64, 64, &grey) });
        decode_thumbnail(&bytes, 1, &Options::default()).unwrap().unwrap()
    };
    let cropped = thumbnail(Prop::Clap(20, 10, 0, 0), vec![(6, b"clap", 1)]);
    assert_eq!((cropped.width, cropped.height), (10, 20));
    let whole = thumbnail(Prop::Clap(20, 10, 9, 0), vec![]);
    assert_eq!((whole.width, whole.height), (32, 32));
    assert_eq!(thumbnail(Prop::Clap(20, 10, 9, 0), vec![(6, b"clap", 1)]), whole);
}

/// The first tile of a grid gives the photo's depth, so it needs a configuration and a size.
#[test]
fn a_grid_whose_first_tile_lacks_a_property_is_an_error() {
    let bytes = build(&Spec::new(64, 64, &grey));
    assert!(probe(&bytes).is_ok());
    // The `ipma` entry of item 1 names two properties: 2, the `hvcC` (essential), and 1, the `ispe`.
    let entry = bytes.windows(5).position(|w| w == [0, 1, 2, 0x82, 1]).expect("the first tile's ipma entry");
    let with = |properties: [u8; 2]| {
        let mut bytes = bytes.clone();
        bytes[entry + 3..entry + 5].copy_from_slice(&properties);
        probe(&bytes)
    };
    let r = with([1, 1]);
    assert!(matches!(&r, Err(Error::Unsupported(_))), "{r:?}");
    let r = with([0x82, 0x82]);
    assert!(matches!(&r, Err(Error::Malformed(m)) if m.contains("ispe")), "{r:?}");
}

#[test]
fn a_grids_own_depth_comes_before_its_tiles() {
    // A `colr` box of type `prof`, renamed to a `pixi` box (version and flags 0) of three channels.
    let mut bytes = build(&Spec { props: vec![Prop::Icc(vec![3, 10, 10, 10])], ..Spec::new(64, 64, &grey) });
    assert_eq!(probe(&bytes).unwrap().bit_depth, 8);
    let at = bytes.windows(8).position(|w| w == b"colrprof").expect("the colr box");
    bytes[at..at + 8].copy_from_slice(b"pixi\0\0\0\0");
    assert_eq!(probe(&bytes).unwrap().bit_depth, 10);
}

/// A `clap` with a zero denominator does not state a rectangle. The file is refused, as an AVIF file
/// with such a box is.
#[test]
fn a_clean_aperture_with_a_zero_denominator_is_an_error() {
    let bytes = build(&Spec { props: vec![FULL_601, Prop::Clap(30, 20, 0, 0)], ..Spec::new(70, 40, &grey) });
    let fields = bytes.windows(4).position(|w| w == b"clap").expect("the clap box") + 4;
    for denominator in [4, 12, 20, 28] {
        let mut bytes = bytes.clone();
        bytes[fields + denominator..][..4].fill(0);
        for r in [probe(&bytes).map(|_| ()), decode(&bytes, &Options::default()).map(|_| ())] {
            assert!(matches!(&r, Err(Error::Malformed(m)) if m.contains("zero denominator")), "{denominator}: {r:?}");
        }
    }
    // Item 6 is the only thumbnail: with such a box it is not a candidate.
    let props = vec![FULL_601, Prop::Clap(20, 10, 0, 0)];
    let mut bytes = build(&Spec { props, thumbnail: Some(&grey), relisted: vec![(6, b"clap", 1)], ..Spec::new(64, 64, &grey) });
    assert!(decode_thumbnail(&bytes, 1, &Options::default()).unwrap().is_some());
    let fields = bytes.windows(4).position(|w| w == b"clap").expect("the clap box") + 4;
    bytes[fields + 4..][..4].fill(0);
    assert!(decode_thumbnail(&bytes, 1, &Options::default()).unwrap().is_none());
}

#[test]
fn metadata_aux_images_and_thumbnails() {
    let icc = b"not parsed here: carried verbatim".to_vec();
    let exif = b"MM\0\x2a\0\0\0\x08\0\0".to_vec();
    let spec = Spec {
        props: vec![Prop::Icc(icc.clone()), FULL_601],
        exif: Some(exif.clone()),
        thumbnail: Some(&|_, _| [77, 128, 128]),
        ignored_aux: vec!["urn:com:apple:photo:2020:aux:hdrgainmap", "urn:mpeg:hevc:2015:auxid:2"],
        ..Spec::new(64, 64, &grey)
    };
    let bytes = build(&spec);
    let d = decode(&bytes, &Options::default()).unwrap();
    assert_eq!((d.width, d.height, d.has_alpha), (64, 64, false));
    assert_eq!(d.icc.as_deref(), Some(icc.as_slice()));
    assert_eq!(d.exif.as_deref(), Some(exif.as_slice()));
    // the same EXIF without decoding a picture (what cataloguing a photo reads)
    assert_eq!(read_metadata(&bytes).unwrap(), (Some(exif.clone()), None));
    assert_eq!(read_metadata(&build(&Spec::new(16, 16, &grey))).unwrap(), (None, None));
    let t = decode_thumbnail(&bytes, 32, &Options::default()).unwrap().unwrap();
    assert_eq!((t.width, t.height, t.data[0]), (32, 32, 77 * 257));
    assert_eq!(t.exif.as_deref(), Some(exif.as_slice()));
    assert_eq!(t.icc.as_deref(), Some(icc.as_slice()));
    assert!(decode_thumbnail(&bytes, 33, &Options::default()).unwrap().is_none());
}

#[test]
fn the_thumbnail_budget_follows_the_selected_picture() {
    // The small thumbnail shares the primary's PQ signal. The larger grid has its own signal.
    let bytes = build(&Spec {
        props: vec![Prop::Nclx(9, 16, 9, false)],
        alpha: Some(&|_, _| 128),
        thumbnail: Some(&grey),
        thumbnail_tile_repeats: 2,
        ..Spec::new(64, 64, &grey)
    });
    let options = Options::default();
    let limit = |_: crate::Info, colour: crate::Colour| if colour.transfer == 16 { 1000 } else { 4096 };
    let small = decode_thumbnail(&bytes, 1, &options).unwrap().unwrap();
    assert_eq!(small.colour.transfer, 16);
    assert!(matches!(crate::decode_thumbnail_with_limit(&bytes, 1, &options, limit), Err(Error::Limit(_))));
    let mut seen = None;
    let grid = crate::decode_thumbnail_with_limit(&bytes, 33, &options, |info, colour| {
        seen = Some((info, colour));
        limit(info, colour)
    })
    .unwrap()
    .unwrap();
    let (info, colour) = seen.unwrap();
    assert_eq!((info.width, info.height, info.bit_depth, info.has_alpha), (grid.width, grid.height, grid.bit_depth, grid.has_alpha));
    assert_eq!(colour, grid.colour);
    let capped = Options { max_pixels: 1024, ..options };
    assert!(matches!(crate::decode_thumbnail_with_limit(&bytes, 33, &capped, limit), Err(Error::Limit(_))));
    let mut called = false;
    let missing = crate::decode_thumbnail_with_limit(&bytes, 65, &options, |_, _| {
        called = true;
        0
    });
    assert_eq!(missing, Ok(None));
    assert!(!called);
}

#[test]
fn alpha_comes_from_its_auxiliary_image() {
    let alpha = |x: u32, _: u32| (x * 4) as u16;
    let d = decoded(&Spec { props: vec![FULL_601], alpha: Some(&alpha), ..Spec::new(64, 32, &grey) });
    assert!(d.has_alpha);
    assert_eq!(d.data.len(), 64 * 32 * 4);
    assert_eq!((d.data[3], d.data[10 * 4 + 3]), (0, 40 * 257));
    assert_eq!(d.data[..3], [luma(0, 0) * 257; 3]);
}

#[test]
fn native_order_bytes_are_the_same_samples() {
    let alpha = |x: u32, _: u32| (x * 4) as u16;
    // The transforms, the crop and the alpha each write or move samples. The two bytes of a sample
    // widened from 8 bits are equal, so 10 bits are needed to see their order.
    let props = vec![FULL_601, Prop::Clap(40, 20, 0, 0), Prop::Irot(1), Prop::Imir(0)];
    let bytes = build(&Spec { bit_depth: 10, props, alpha: Some(&alpha), ..Spec::new(64, 32, &grey) });
    let samples = decode(&bytes, &Options::default()).unwrap();
    assert!(samples.data.iter().any(|v| *v != v.swap_bytes()));
    let raw = crate::decode_ne_bytes(&bytes, &Options::default()).unwrap();
    assert_eq!((raw.width, raw.height, raw.has_alpha), (20, 40, true));
    assert_eq!(raw.data, samples.data.iter().flat_map(|v| v.to_ne_bytes()).collect::<Vec<_>>());
}

#[test]
fn an_alpha_grid_decodes_and_its_tile_references_share_the_visit_budget() {
    let alpha = |x: u32, _: u32| (x * 4) as u16;
    // a 2 × 2 alpha grid naming one tile four times: a valid file
    let d = decoded(&Spec { alpha: Some(&alpha), alpha_tile_repeats: 2, ..Spec::new(64, 64, &grey) });
    assert!(d.has_alpha);
    assert_eq!((d.data[10 * 4 + 3], d.data[42 * 4 + 3]), (40 * 257, 40 * 257));
    // 70 × 70 references to that tile are over the visit budget
    let bytes = build(&Spec { alpha: Some(&alpha), alpha_tile_repeats: 70, ..Spec::new(32, 32, &grey) });
    for r in [probe(&bytes).map(|_| ()), decode(&bytes, &Options::default()).map(|_| ())] {
        assert!(matches!(&r, Err(Error::Limit(m)) if m.contains("extent reads")), "{r:?}");
    }
}

#[test]
fn a_repeated_tile_is_decoded_once() {
    use std::sync::Mutex;
    let decoded = Mutex::new(Vec::new());
    let decode_one = |id: u32| {
        decoded.lock().unwrap().push(id);
        if id == 0 { Err(Error::Malformed("tile 0".into())) } else { Ok(id * 10) }
    };
    // Every repeat gets its own tile's picture, in the order of the cells.
    assert_eq!(crate::each_once(&[7, 3, 7, 9, 3, 7], decode_one).unwrap(), [70, 30, 70, 90, 30, 70]);
    let mut calls = std::mem::take(&mut *decoded.lock().unwrap());
    calls.sort_unstable();
    assert_eq!(calls, [3, 7, 9]);
    assert_eq!(crate::each_once(&[0, 0, 0], decode_one), Err(Error::Malformed("tile 0".into())));
    assert_eq!(*decoded.lock().unwrap(), [0]);
}

/// Where the `iloc` entry of item `id` starts: 16 bytes with its ID, method, data reference, extent
/// count, offset and length.
fn iloc_entry(bytes: &[u8], id: u16) -> usize {
    // After the box's version, field sizes and item count.
    let entries = bytes.windows(4).position(|w| w == b"iloc").expect("an iloc box") + 4 + 4 + 2 + 2;
    let entry = entries + (usize::from(id) - 1) * 16;
    assert_eq!(bytes[entry..entry + 2], id.to_be_bytes());
    entry
}

/// Gives each of the `items` the file from the byte its ID counts to the end as its data.
fn hold_the_whole_file(bytes: &mut [u8], items: std::ops::RangeInclusive<u16>) {
    let len = bytes.len() as u32;
    for id in items {
        let entry = iloc_entry(bytes, id);
        bytes[entry + 8..entry + 12].copy_from_slice(&u32::from(id).to_be_bytes());
        bytes[entry + 12..entry + 16].copy_from_slice(&(len - u32::from(id)).to_be_bytes());
    }
}

/// Tiles of their own that name one tile's bytes are that tile again: they are decoded once, and
/// their bytes count once.
#[test]
fn alpha_tiles_may_share_one_stored_picture() {
    let alpha = |x: u32, _: u32| x as u16;
    let mut bytes = build(&Spec { alpha: Some(&alpha), ..Spec::new(256, 32, &grey) });
    // Items 1 to 9 are the picture's tiles and its grid, 10 to 17 the alpha's tiles.
    let share = |bytes: &mut [u8], stored: [u8; 8]| {
        for id in 10..=17 {
            let entry = iloc_entry(bytes, id);
            bytes[entry + 8..entry + 16].copy_from_slice(&stored);
        }
    };
    let entry = iloc_entry(&bytes, 10);
    let first: [u8; 8] = bytes[entry + 8..entry + 16].try_into().unwrap();
    share(&mut bytes, first);
    let d = decode(&bytes, &Options::default()).unwrap();
    let alpha_at = |x: usize| d.data[x * 4 + 3];
    assert_eq!((alpha_at(5), alpha_at(32 + 5), alpha_at(7 * 32 + 5)), (5 * 257, 5 * 257, 5 * 257));
    // The whole file, eight times.
    let len = (bytes.len() as u32).to_be_bytes();
    share(&mut bytes, [0, 0, 0, 0, len[0], len[1], len[2], len[3]]);
    let ctx = heic_rs::context::Context::open(&bytes).unwrap();
    let tiles: Vec<u32> = (10..=17).collect();
    assert!(crate::check_coded_bytes(&ctx, &tiles).is_err());
    let firsts = crate::first_with_coding(&ctx, &tiles).unwrap();
    assert_eq!(firsts, [10; 8]);
    assert!(crate::check_coded_bytes(&ctx, &firsts).is_ok());
    // The picture's tiles have locations of their own.
    assert_eq!(crate::first_with_coding(&ctx, &[2, 12, 1, 2]).unwrap(), [2, 12, 1, 2]);
}

/// The main image's tiles may share one stored picture too, also one that is most of the file.
#[test]
fn main_image_tiles_may_share_one_stored_picture() {
    let mut bytes = build(&Spec { props: vec![FULL_601], ..Spec::new(256, 32, &grey) });
    // Offset and length of a tile's data. The eight of them follow each other.
    let stored = |bytes: &[u8], id| {
        let entry = iloc_entry(bytes, id);
        let field = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        (field(entry + 8), field(entry + 12))
    };
    let ((start, picture), (last, len)) = (stored(&bytes, 1), stored(&bytes, 8));
    // Every tile becomes the first one's picture, with the other seven after it as the contents of a
    // NAL unit that isn't decoded.
    const PREFIX_SEI: u8 = 39;
    let (next, end) = (start + picture, last + len);
    bytes[next..next + 4].copy_from_slice(&((end - next - 4) as u32).to_be_bytes());
    bytes[next + 4..next + 6].copy_from_slice(&[PREFIX_SEI << 1, 1]);
    assert!(end - start > bytes.len() / 2);
    for id in 1..=8 {
        let entry = iloc_entry(&bytes, id);
        bytes[entry + 8..entry + 12].copy_from_slice(&(start as u32).to_be_bytes());
        bytes[entry + 12..entry + 16].copy_from_slice(&((end - start) as u32).to_be_bytes());
    }
    assert_eq!(probe(&bytes).map(|i| i.width), Ok(256));
    let d = decode(&bytes, &Options::default()).unwrap();
    let mut firsts = (0..8).map(|tile| at(&d, tile * 32 + 5, 3));
    assert!(firsts.all(|v| v == luma(5, 3)));
}

/// A configuration with too many parameter sets is refused before it is kept or compared, and one
/// that several tiles share is compared once.
#[test]
fn equal_configurations_get_one_number() {
    let bytes = [0x40, 1, 2, 0x40, 1, 2, 0x40, 1, 3];
    let mut configs = crate::Configurations::default();
    let mut number = |size, at: usize| configs.number(size, vec![&bytes[at..at + 3]]);
    assert_eq!((number(4, 0), number(4, 0)), (Ok(0), Ok(0)));
    assert_eq!(number(4, 3), Ok(0), "the same sets stored again");
    assert_eq!((number(4, 6), number(2, 0)), (Ok(1), Ok(2)));
    assert_eq!((configs.of_place.len(), configs.of_content.len()), (4, 3));
    let r = configs.number(4, vec![&bytes[..0]; crate::MAX_PARAMETER_SETS + 1]);
    assert!(matches!(&r, Err(Error::Limit(m)) if m.contains("parameter sets")), "{r:?}");
    assert_eq!((configs.of_place.len(), configs.of_content.len()), (4, 3));
}

/// The parameter sets and the length of every NAL unit count. The contents of an SEI, which the
/// decoder never reads, don't.
#[test]
fn a_configuration_counts_for_what_is_read_of_it() {
    use heic_rs::props::hvcc::{NAL_VPS, NalArray};
    let bytes = build(&Spec::new(32, 32, &grey));
    let ctx = heic_rs::context::Context::open(&bytes).unwrap();
    let blob = vec![0; 60_000];
    let counted = |nal_type, nals: Vec<&[u8]>| {
        let mut p = ctx.props(ctx.meta.primary).unwrap();
        let budget = crate::ReadBudget { limit: usize::MAX, ..Default::default() };
        let mut configs = crate::Configurations { budget, ..Default::default() };
        configs.of_item(&p).unwrap();
        assert_eq!(configs.budget.bytes, 0, "a real configuration is within the allowance");
        p.hvcc.as_mut().unwrap().arrays.insert(0, NalArray { completeness: false, nal_type, nals });
        // A refused configuration has been counted too.
        let _ = configs.of_item(&p);
        configs.budget.bytes
    };
    const PREFIX_SEI: u8 = 39;
    assert_eq!(counted(PREFIX_SEI, vec![&blob]), 0);
    assert!(counted(NAL_VPS, vec![&blob]) > 50_000);
    assert!(counted(PREFIX_SEI, vec![&[]; 60_000]) > 100_000);
}

/// Each image has the whole limit, and all of them together have a multiple of it.
#[test]
fn images_have_a_read_limit_of_their_own_and_one_together() {
    let mut budget = crate::ReadBudget { limit: 100, ..Default::default() };
    for _ in 0..crate::MAX_THUMBNAIL_READS {
        assert!(budget.next_image());
        assert_eq!(budget.bytes, 0);
        assert!(budget.count(crate::ITEM_ALLOWANCE + 100));
    }
    assert!(budget.next_image(), "exactly the limit of them all");
    assert!(budget.count(crate::ITEM_ALLOWANCE), "what an item may hold without counting");
    assert!(budget.count(crate::ITEM_ALLOWANCE + 1));
    assert!(!budget.count(crate::ITEM_ALLOWANCE + 100), "one over the image's own limit");
    assert!(!budget.next_image());
}

fn is_property_limit<T: std::fmt::Debug>(r: &Result<T, Error>) -> bool {
    matches!(r, Err(Error::Limit(m)) if m.contains("properties that the image's items list"))
}

/// heic-rs parses every `hvcC` an item lists and keeps the last one: the others may hold no more than
/// the file. Those of an item that isn't read don't count.
#[test]
fn configurations_that_another_replaces_are_held_to_the_files_size() {
    // Two pictures, each with a configuration of its own. Item 1 is the primary one.
    let with = |item, times| build(&Spec { stereo: true, hvcc_padding: 60_000, relisted: vec![(item, b"hvcC", times)], ..Spec::new(32, 32, &grey) });
    for (item, times) in [(1, 0), (1, 1), (2, 3)] {
        let bytes = with(item, times);
        assert!(probe(&bytes).is_ok(), "item {item} lists {times} more");
        assert!(decode(&bytes, &Options::default()).is_ok(), "item {item} lists {times} more");
    }
    let bytes = with(1, 3);
    let (probed, decoded) = (probe(&bytes), decode(&bytes, &Options::default()));
    assert!(is_property_limit(&probed), "{probed:?}");
    assert!(is_property_limit(&decoded), "{:?}", decoded.err());
    assert_eq!(decode_thumbnail(&bytes, 1, &Options::default()), Ok(None), "the primary picture isn't read");
}

/// heic-rs reads an auxiliary image's properties for every `auxl` reference to the primary image, up
/// to the first alpha image.
#[test]
fn repeated_references_from_an_auxiliary_image_are_held_to_the_files_size() {
    use heic_rs::meta::iref::RefKind;
    const ALPHA: &str = "urn:mpeg:hevc:2015:auxid:1";
    const DEPTH: &str = "urn:mpeg:hevc:2015:auxid:2";
    let with = |urn, hvcc_padding, listed: usize, more: usize| {
        let bytes = build(&Spec { ignored_aux: vec![urn], hvcc_padding, ..Spec::new(32, 32, &grey) });
        let mut ctx = heic_rs::context::Context::open(&bytes).unwrap();
        let auxl = ctx.meta.refs.iter().find(|r| r.kind == RefKind::Auxl).unwrap().clone();
        // The `auxC` is the image's last property; `listed` more of it.
        let list = &mut ctx.meta.props.assoc.iter_mut().find(|(id, _)| *id == auxl.from).unwrap().1;
        let auxc = *list.last().unwrap();
        list.extend(vec![auxc; listed]);
        ctx.meta.refs.extend(vec![auxl; more]);
        crate::PropertyReads::within(&ctx).alpha_search(ctx.meta.primary)
    };
    assert_eq!(with(DEPTH, 60_000, 0, 0), Ok(()));
    assert_eq!(with(DEPTH, 0, 0, 1000), Ok(()), "properties within the allowance");
    for r in [with(DEPTH, 60_000, 0, 3), with(DEPTH, 0, 300, 3)] {
        assert!(is_property_limit(&r), "{r:?}");
    }
    assert_eq!(with(ALPHA, 60_000, 0, 3), Ok(()), "the first reference ends the search");
}

/// A URN that is most of the file it is in.
fn long_urn() -> &'static str {
    "x".repeat(20_000).leak()
}

/// heic-rs goes over the string of an `auxC` for every item that lists it: an image's items together
/// may go over no more than the file. Those of an item that isn't read don't count.
#[test]
fn strings_that_items_share_are_held_to_the_files_size() {
    let alpha = |x: u32, _: u32| (x * 4) as u16;
    // Items 1 to 4 are the picture's tiles and 5 its grid, 6 to 10 the same of the alpha and 11 to 15
    // of an image that is ignored, whose `auxC` is the long one. 16 is the thumbnail.
    let with = |items: &[u16], times| {
        let relisted = items.iter().map(|&id| (id, b"auxC", times)).collect();
        build(&Spec { alpha: Some(&alpha), ignored_aux: vec![long_urn()], thumbnail: Some(&grey), relisted, ..Spec::new(64, 64, &grey) })
    };
    let thumbnail = |bytes: &[u8]| decode_thumbnail(bytes, 1, &Options::default()).map(|t| t.map(|t| t.width));
    for (items, times) in [(&[1][..], 1), (&[6], 1), (&[11, 12, 13, 14, 15], 5), (&[16], 5)] {
        let bytes = with(items, times);
        assert!(probe(&bytes).is_ok_and(|i| i.has_alpha), "items {items:?}");
        assert!(decode(&bytes, &Options::default()).is_ok_and(|d| d.has_alpha), "items {items:?}");
    }
    for (items, times) in [(&[1, 2, 3, 4][..], 1), (&[5], 5), (&[6, 7, 8, 9], 1), (&[10], 5)] {
        let bytes = with(items, times);
        let (probed, decoded) = (probe(&bytes), decode(&bytes, &Options::default()));
        assert!(is_property_limit(&probed), "items {items:?}: {probed:?}");
        assert!(is_property_limit(&decoded), "items {items:?}: {:?}", decoded.err());
        assert_eq!(thumbnail(&bytes), Ok(Some(32)), "items {items:?}");
    }
    assert_eq!(thumbnail(&with(&[16], 1)), Ok(Some(32)));
    assert_eq!(thumbnail(&with(&[16], 5)), Ok(None));
}

/// A thumbnail whose own properties or whose tiles' are over the limit gives way to the one after it,
/// and the primary image's profile is left out when reading it takes too much.
#[test]
fn a_thumbnail_over_the_property_limit_is_not_a_candidate() {
    // Items 1 to 8 are the picture's tiles and 9 its grid, 10 to 18 the same of the ignored image, 19
    // and 20 the first thumbnail's tiles and 21 its grid, 22 and 23 the second one's tile and grid.
    let with = |relisted| {
        build(&Spec {
            props: vec![Prop::Icc(vec![7; 100])],
            ignored_aux: vec![long_urn()],
            thumbnail: Some(&grey),
            thumbnail_tile_repeats: 3,
            relisted,
            ..Spec::new(128, 64, &grey)
        })
    };
    let thumbnail = |relisted| decode_thumbnail(&with(relisted), 1, &Options::default()).map(|t| t.map(|t| (t.width, t.icc.is_some())));
    assert_eq!(thumbnail(vec![]), Ok(Some((64, true))));
    // However far it is over the limit: it isn't read, so it takes nothing from the next one.
    for times in [5, 250] {
        assert_eq!(thumbnail(vec![(21, b"auxC", times)]), Ok(Some((96, true))), "{times} more");
    }
    assert_eq!(thumbnail(vec![(19, b"auxC", 2), (20, b"auxC", 2)]), Ok(Some((96, true))));
    assert_eq!(thumbnail(vec![(21, b"auxC", 5), (22, b"auxC", 5)]), Ok(None));
    // The second thumbnail has no profile of its own.
    assert_eq!(thumbnail(vec![(21, b"auxC", 5), (9, b"auxC", 5)]), Ok(Some((96, false))));
}

/// Of the properties an item lists, only what heic-rs goes over counts, and the header of each.
#[test]
fn a_property_counts_for_what_is_read_of_it() {
    let bytes = build(&Spec::new(32, 32, &grey));
    let counted = |boxtype: &[u8; 4], payload: &[u8]| {
        let mut ctx = heic_rs::context::Context::open(&bytes).unwrap();
        let primary = ctx.meta.primary;
        ctx.meta.props.boxes.push(heic_rs::boxes::BoxHeader { boxtype: *boxtype, payload, uuid: None, offset: 0 });
        let listed = heic_rs::meta::iprp::Association { index: ctx.meta.props.boxes.len() as u16, essential: false };
        ctx.meta.props.assoc.iter_mut().find(|(id, _)| *id == primary).unwrap().1.extend([listed; 1000]);
        let mut reads = crate::PropertyReads::within(&ctx);
        reads.budget.limit = usize::MAX;
        reads.item(primary).unwrap();
        reads.budget.bytes
    };
    let blob = [b'x'; 5000];
    let headers = counted(b"free", &blob);
    assert!(headers > 0, "a thousand of them are over the allowance");
    assert_eq!(counted(b"colr", &blob), headers);
    assert_eq!(counted(b"auxC", &[&[0, 0, 0, 0, 0][..], &blob].concat()), headers, "nothing after the string is read");
    assert_eq!(counted(b"auxC", &[0; 3]), headers, "cut short");
    assert_eq!(counted(b"auxC", &[&[0; 4][..], &blob].concat()), headers + 1000 * blob.len(), "a string without its end");
    let pixi = counted(b"pixi", &blob);
    assert!(pixi > headers + 1000 * 255 && pixi < headers + 1000 * 300, "{pixi}: a byte tells how many depths follow");
}

/// Every tile that a grid names is looked up in the whole list of references.
#[test]
fn references_that_take_too_long_to_look_up_are_refused() {
    use heic_rs::meta::iref::RefKind;
    let bytes = build(&Spec::new(64, 64, &grey));
    let with = |cells: usize, others: usize| {
        let mut ctx = heic_rs::context::Context::open(&bytes).unwrap();
        let grid = ctx.meta.refs.iter_mut().find(|r| r.kind == RefKind::Dimg).unwrap();
        grid.to = vec![1; cells];
        let other = heic_rs::meta::iref::ItemReference { kind: RefKind::Thmb, from: 1, to: vec![2] };
        ctx.meta.refs.extend(vec![other; others]);
        crate::check_lookups(&ctx)
    };
    assert_eq!(with(60_000, 0), Ok(()), "a large grid");
    assert_eq!(with(4, 10_000), Ok(()), "many references");
    let r = with(60_000, 10_000);
    assert!(matches!(&r, Err(Error::Limit(m)) if m.contains("to look them up")), "{r:?}");
    // As many items with properties or with a location take as long.
    let mut ctx = heic_rs::context::Context::open(&bytes).unwrap();
    ctx.meta.refs.iter_mut().find(|r| r.kind == RefKind::Dimg).unwrap().to = vec![1; 60_000];
    let mut located = ctx.clone();
    let location = located.meta.locations[0].clone();
    located.meta.locations.extend(vec![location; 10_000]);
    ctx.meta.props.assoc.extend((100..10_100).map(|id| (id, Vec::new())));
    for ctx in [&located, &ctx] {
        let r = crate::check_lookups(ctx);
        assert!(matches!(&r, Err(Error::Limit(m)) if m.contains("to look them up")), "{r:?}");
    }
    // The same in a file: the box of references gets more of its own.
    let mut bytes = build(&Spec::new(64, 64, &grey));
    let at = bytes.windows(4).position(|w| w == b"iref").unwrap() - 4;
    let more = [0, 0, 0, 14, b't', b'h', b'm', b'b', 0, 1, 0, 1, 0, 2].repeat(20_000);
    for name in [b"meta", b"iref"] {
        let at = bytes.windows(4).position(|w| w == name).unwrap() - 4;
        let size = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) + more.len() as u32;
        bytes[at..at + 4].copy_from_slice(&size.to_be_bytes());
    }
    bytes.splice(at + 12..at + 12, more);
    for r in [
        probe(&bytes).map(|_| ()),
        decode(&bytes, &Options::default()).map(|_| ()),
        decode_thumbnail(&bytes, 1, &Options::default()).map(|_| ()),
        crate::read_metadata(&bytes).map(|_| ()),
    ] {
        assert!(matches!(&r, Err(Error::Limit(m)) if m.contains("to look them up")), "{r:?}");
    }
}

/// An alpha image without `ispe` takes its size from its parameter sets, which are checked first.
#[test]
fn an_alpha_images_parameter_sets_are_checked_before_its_size_is_read() {
    let alpha = |x: u32, _: u32| (x * 4) as u16;
    let bytes = build(&Spec { alpha: Some(&alpha), ..Spec::new(32, 32, &grey) });
    let mut ctx = heic_rs::context::Context::open(&bytes).unwrap();
    let (primary, id) = (ctx.meta.primary, ctx.alpha_item(ctx.meta.primary).unwrap().unwrap());
    // One more array: more PPSs than an `hvcC` may hold, none of them readable.
    let count = crate::MAX_PARAMETER_SETS + 1;
    let props = &mut ctx.meta.props;
    let at = props.boxes.iter().rposition(|b| b.is(b"hvcC")).unwrap();
    let mut hvcc = props.boxes[at].payload.to_vec();
    hvcc[22] += 1;
    hvcc.extend([0xa2, 0, count as u8]);
    hvcc.resize(hvcc.len() + 2 * count, 0);
    props.boxes[at].payload = &hvcc;
    let (boxes, assoc) = (&props.boxes, &mut props.assoc);
    let list = &mut assoc.iter_mut().find(|(item, _)| *item == id).unwrap().1;
    list.retain(|a| !boxes[usize::from(a.index) - 1].is(b"ispe"));
    let r = crate::decode_item::<u16>(&ctx, primary, &Options::default(), true).map(|_| ());
    assert!(matches!(&r, Err(Error::Limit(m)) if m.contains("parameter sets")), "{r:?}");
}

/// The parameter sets are read again for every tile: large ones that several tiles share count for
/// each of them.
#[test]
fn configurations_read_for_every_tile_are_held_to_the_files_size() {
    let decode = |width, hvcc_padding| decode(&build(&Spec { hvcc_padding, ..Spec::new(width, 32, &grey) }), &Options::default());
    assert!(decode(256, 4000).is_ok(), "eight tiles within the allowance");
    assert!(decode(32, 60_000).is_ok(), "one picture");
    let r = decode(256, 60_000).map(|_| ());
    assert!(matches!(&r, Err(Error::Limit(m)) if m.contains("configurations hold")), "{r:?}");
    // A thumbnail of four such tiles is not a candidate.
    let thumbnail = |hvcc_padding, thumbnail_tile_repeats| {
        let bytes = build(&Spec { thumbnail: Some(&grey), thumbnail_tile_repeats, hvcc_padding, ..Spec::new(256, 64, &grey) });
        decode_thumbnail(&bytes, 1, &Options::default()).map(|t| t.map(|t| t.width))
    };
    assert_eq!((thumbnail(0, 0), thumbnail(60_000, 0)), (Ok(Some(128)), Ok(None)));
    // It doesn't hide the one listed after it, which has a single tile.
    assert_eq!(thumbnail(60_000, 2), Ok(Some(64)));
}

/// An alpha image derived without data of its own (as `iden` is) is unsupported, not malformed.
#[test]
fn an_alpha_item_without_data_or_a_configuration_is_unsupported() {
    let alpha = |x: u32, _: u32| (x * 4) as u16;
    let mut bytes = build(&Spec { alpha: Some(&alpha), ..Spec::new(32, 32, &grey) });
    assert!(decode(&bytes, &Options::default()).is_ok());
    // Item 2 is the alpha: its location moves to an unused ID, and its `ipma` entry (properties 4,
    // 3 and 5: `hvcC`, `ispe` and `auxC`) lists the `ispe` twice.
    let entry = iloc_entry(&bytes, 2);
    bytes[entry + 1] = 99;
    let ipma = bytes.windows(6).position(|w| w == [0, 2, 3, 0x84, 3, 0x85]).expect("the alpha's ipma entry");
    bytes[ipma + 3] = 0x83;
    let r = decode(&bytes, &Options::default());
    assert!(matches!(&r, Err(Error::Unsupported(_))), "{r:?}");
}

/// Distinct tiles may name the same bytes: an alpha grid whose tiles each hold the whole file is
/// refused before any of them is decoded.
#[test]
fn alpha_tiles_together_hold_no_more_bytes_than_the_file() {
    let alpha = |x: u32, _: u32| (x * 4) as u16;
    let mut bytes = build(&Spec { alpha: Some(&alpha), ..Spec::new(64, 64, &grey) });
    assert!(decode(&bytes, &Options::default()).is_ok());
    // Items 1 to 5 are the picture's tiles and its grid, 6 to 9 the alpha's tiles.
    hold_the_whole_file(&mut bytes, 6..=9);
    let r = decode(&bytes, &Options::default());
    assert!(matches!(&r, Err(Error::Limit(m)) if m.contains("bytes of the file itself")), "{r:?}");
}

/// A thumbnail grid whose tiles hold more bytes than the file is passed over for a larger one.
#[test]
fn a_thumbnail_grid_over_the_files_bytes_is_not_a_candidate() {
    let spec = Spec { thumbnail: Some(&grey), thumbnail_tile_repeats: 3, ..Spec::new(128, 128, &grey) };
    let mut bytes = build(&spec);
    let edge = |bytes: &[u8]| decode_thumbnail(bytes, 1, &Options::default()).map(|t| t.map(|t| t.width));
    assert_eq!(edge(&bytes), Ok(Some(64)));
    // Items 1 to 17 are the picture's tiles and its grid, 18 to 21 the 64 × 64 thumbnail's tiles.
    hold_the_whole_file(&mut bytes, 18..=21);
    assert_eq!(edge(&bytes), Ok(Some(96)));
    // With no other thumbnail it is an error, not a file without thumbnails.
    let mut bytes = build(&Spec { thumbnail_tile_repeats: 0, ..spec });
    hold_the_whole_file(&mut bytes, 18..=21);
    assert!(matches!(edge(&bytes), Err(Error::Limit(_))));
}

#[test]
fn a_thumbnail_is_chosen_from_a_few_reads() {
    use std::cell::RefCell;
    let read = RefCell::new(Vec::new());
    let choose = |candidates: &[(u32, u32)], good: &[u32]| {
        read.borrow_mut().clear();
        crate::smallest_readable(candidates.to_vec(), |id| {
            read.borrow_mut().push(id);
            good.contains(&id)
        })
    };
    assert_eq!(choose(&[(300, 1), (200, 2), (100, 3), (200, 4)], &[1, 2, 4]), Some(2));
    assert_eq!(*read.borrow(), [3, 2], "the smallest first, and no more than needed");
    // Item 100 has edge 1, and so on: only the last is readable, and it is never reached.
    let many: Vec<(u32, u32)> = (1..=100).map(|edge| (edge, 99 + edge)).rev().collect();
    assert_eq!(choose(&many, &[199]), Some(100));
    assert_eq!(read.borrow().len(), crate::MAX_THUMBNAIL_READS);
    assert_eq!(choose(&[], &[]), None);
}

/// A thumbnail grid naming one tile thousands of times is not a candidate. The candidates share one
/// visit budget, so a valid thumbnail listed before it still wins; a small repeat count is fine.
#[test]
fn a_thumbnail_grid_charges_every_tile_reference() {
    let ok = Spec { thumbnail_tile_repeats: 2, ..Spec::new(64, 64, &grey) };
    let t = decode_thumbnail(&build(&ok), 1, &Options::default()).unwrap();
    assert!(t.is_some(), "a 2 x 2 repeated-tile thumbnail is valid");
    let hostile = Spec { thumbnail_tile_repeats: 70, ..Spec::new(64, 64, &grey) };
    assert!(decode_thumbnail(&build(&hostile), 1, &Options::default()).unwrap().is_none());
    let both = Spec { thumbnail_tile_repeats: 70, thumbnail: Some(&grey), ..Spec::new(64, 64, &grey) };
    let t = decode_thumbnail(&build(&both), 1, &Options::default()).unwrap().expect("the plain thumbnail is the candidate");
    assert_eq!((t.width, t.height), (32, 32));
}

/// #1518: a grid's tiles together are held to the pixel budget before any is decoded. A
/// 33 × 33 canvas fits 1089 pixels, but its four 32 × 32 tiles hold 4096: over twice the limit.
#[test]
fn grid_tiles_are_held_to_the_pixel_budget_together() {
    let bytes = build(&Spec::new(33, 33, &grey));
    let r = decode(&bytes, &Options { max_pixels: 33 * 33, ..Default::default() });
    assert!(matches!(r, Err(Error::Limit(_))), "{r:?}");
    let d = decode(&bytes, &Options { max_pixels: 2 * 32 * 32, ..Default::default() }).unwrap();
    assert_eq!((d.width, d.height), (33, 33));
}

#[test]
fn truncated_and_corrupted_files_are_errors_not_panics() {
    let bytes = build(&Spec { props: vec![FULL_601, Prop::Irot(1)], thumbnail: Some(&grey), ..Spec::new(64, 64, &grey) });
    let full = decode(&bytes, &Options::default()).unwrap();
    // The gate runs a divisor's fraction of the cuts and flips; nightly runs all.
    let divisor = craft_testkit::hostile::divisor();
    for cut in (0..bytes.len()).step_by(7 * divisor) {
        let b = &bytes[..cut];
        // Cut inside the photo: an error. Cut in the trailing thumbnail: the whole photo.
        if let (Ok(_), Ok(d)) = (probe(b), decode(b, &Options::default())) {
            assert_eq!(d.data, full.data, "cut at {cut} of {}", bytes.len());
        }
        let _ = decode_thumbnail(b, 1, &Options::default());
        let _ = read_metadata(b);
    }
    // Flip bits all over the file: any outcome but a panic.
    let mut state = 0x2545_f491_u32;
    for _ in 0..400 / divisor {
        let mut b = bytes.clone();
        for _ in 0..3 {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let i = state as usize % b.len();
            b[i] ^= 1 << (state % 8);
        }
        let _ = probe(&b);
        let _ = decode(&b, &Options::default());
        let _ = decode_thumbnail(&b, 1, &Options::default());
        let _ = read_metadata(&b);
    }
}

/// CodeRabbit #44: heic-rs keeps every associated transform and each one re-allocates the
/// whole picture, so 13 of them are over the [`crate::MAX_TRANSFORMS`] cap and refused.
#[test]
fn too_many_transform_properties_are_refused() {
    let bytes = build(&Spec { props: std::iter::repeat_n(Prop::Irot(0), 13).collect(), ..Spec::new(32, 32, &grey) });
    let r = decode(&bytes, &Options::default());
    assert!(matches!(r, Err(Error::Limit(ref m)) if m.contains("transform")), "{r:?}");
    // At the cap they're not: 12 identity rotations decode normally.
    let bytes = build(&Spec { props: std::iter::repeat_n(Prop::Irot(0), 12).collect(), ..Spec::new(32, 32, &grey) });
    let d = decode(&bytes, &Options::default()).unwrap();
    assert_eq!((d.width, d.height), (32, 32));
}

/// A coded picture holds whole coding blocks, so a camera may code more rows than it shows and
/// leave the real size to `ispe`: Sony writes 1920 × 1080 as 1920 × 1088 and no SPS conformance
/// window says so. The padding must not reach the caller, and `decode` must agree with `probe`.
#[test]
fn a_picture_coded_larger_than_its_ispe_is_cropped() {
    let mut bytes = build(&Spec { props: vec![FULL_601], ..Spec::new(32, 32, &grey) });
    // The single picture's `ispe` declares 32 × 32; make it 32 × 24, leaving the coded picture
    // (and every other box) alone, exactly as a camera's bottom padding looks.
    let want: Vec<u8> = b"ispe".iter().copied().chain([0, 0, 0, 0]).chain(32u32.to_be_bytes()).chain(32u32.to_be_bytes()).collect();
    let at = bytes.windows(want.len()).position(|w| w == want).expect("the 32 x 32 ispe");
    let height = at + b"ispe".len() + 4 + 4;
    bytes[height..height + 4].copy_from_slice(&24u32.to_be_bytes());

    let info = probe(&bytes).unwrap();
    assert_eq!((info.width, info.height), (32, 24));
    let d = decode(&bytes, &Options::default()).unwrap();
    assert_eq!((d.width, d.height), (32, 24), "decode must agree with probe");
    // What survives is the top-left corner, sample for sample.
    for y in 0..24 {
        for x in 0..32 {
            let px = &d.data[((y * 32 + x) * 3) as usize..][..3];
            assert_eq!(px, [luma(x, y) * 257; 3], "({x}, {y})");
        }
    }
}

/// The width crop is the one that moves samples: `to_declared` compacts each kept row to the left,
/// where a height-only crop just drops the tail. A portrait file takes this path after `irot`.
#[test]
fn a_width_crop_realigns_every_row() {
    let mut bytes = build(&Spec { props: vec![FULL_601], ..Spec::new(32, 32, &grey) });
    let want: Vec<u8> = b"ispe".iter().copied().chain([0, 0, 0, 0]).chain(32u32.to_be_bytes()).chain(32u32.to_be_bytes()).collect();
    let at = bytes.windows(want.len()).position(|w| w == want).expect("the 32 x 32 ispe");
    let width = at + b"ispe".len() + 4;
    bytes[width..width + 4].copy_from_slice(&24u32.to_be_bytes());

    let info = probe(&bytes).unwrap();
    assert_eq!((info.width, info.height), (24, 32));
    let d = decode(&bytes, &Options::default()).unwrap();
    assert_eq!((d.width, d.height), (24, 32), "decode must agree with probe");
    // Every row must have kept its own left-hand samples, not slid along from the next row.
    for y in 0..32 {
        for x in 0..24 {
            let px = &d.data[((y * 24 + x) * 3) as usize..][..3];
            assert_eq!(px, [luma(x, y) * 257; 3], "({x}, {y})");
        }
    }
}

/// Both edges at once, so the row compaction and the row drop run together.
#[test]
fn a_crop_on_both_edges_keeps_the_corner() {
    let mut bytes = build(&Spec { props: vec![FULL_601], ..Spec::new(32, 32, &grey) });
    let want: Vec<u8> = b"ispe".iter().copied().chain([0, 0, 0, 0]).chain(32u32.to_be_bytes()).chain(32u32.to_be_bytes()).collect();
    let at = bytes.windows(want.len()).position(|w| w == want).expect("the 32 x 32 ispe");
    let width = at + b"ispe".len() + 4;
    bytes[width..width + 4].copy_from_slice(&20u32.to_be_bytes());
    bytes[width + 4..width + 8].copy_from_slice(&12u32.to_be_bytes());

    let d = decode(&bytes, &Options::default()).unwrap();
    assert_eq!((d.width, d.height), (20, 12));
    for y in 0..12 {
        for x in 0..20 {
            let px = &d.data[((y * 20 + x) * 3) as usize..][..3];
            assert_eq!(px, [luma(x, y) * 257; 3], "({x}, {y})");
        }
    }
}

/// Every `ispe` in a built file, in the order they were written: the primary image's first, then
/// each auxiliary image's. Each is (offset of its width field, width, height).
fn ispe_fields(bytes: &[u8]) -> Vec<(usize, u32, u32)> {
    let mut out = Vec::new();
    for i in 0..bytes.len().saturating_sub(16) {
        if &bytes[i..i + 4] == b"ispe" && bytes[i + 4..i + 8] == [0, 0, 0, 0] {
            let g = |o: usize| u32::from_be_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
            out.push((i + 8, g(i + 8), g(i + 12)));
        }
    }
    out
}

fn set_ispe(bytes: &mut [u8], at: usize, w: u32, h: u32) {
    bytes[at..at + 4].copy_from_slice(&w.to_be_bytes());
    bytes[at + 4..at + 8].copy_from_slice(&h.to_be_bytes());
}

/// An alpha image is its own coded item, so it may pad its declared size differently from the
/// picture's. What has to agree is what the two declare; the padding comes off both.
#[test]
fn an_alpha_padded_on_its_own_still_lines_up() {
    let alpha = |x: u32, _: u32| (x * 4) as u16;
    let mut bytes = build(&Spec { props: vec![FULL_601], alpha: Some(&alpha), ..Spec::new(32, 32, &grey) });
    // Both items code 32 x 32; declare 32 x 24 for each, as a camera's bottom padding looks.
    let f = ispe_fields(&bytes);
    assert_eq!(f.len(), 2, "one ispe for the picture and one for the alpha: {f:?}");
    for (at, _, _) in f {
        set_ispe(&mut bytes, at, 32, 24);
    }
    let d = decode(&bytes, &Options::default()).unwrap();
    assert_eq!((d.width, d.height), (32, 24));
    assert!(d.has_alpha);
    assert_eq!(d.data.len(), 32 * 24 * 4);
    // the alpha ramp still sits under the right columns, on the last kept row as on the first
    for y in [0u32, 23] {
        for x in [0u32, 10, 31] {
            let i = ((y * 32 + x) * 4) as usize;
            assert_eq!(d.data[i + 3], alpha(x, y) * 257, "alpha at ({x}, {y})");
            assert_eq!(d.data[i..i + 3], [luma(x, y) * 257; 3], "colour at ({x}, {y})");
        }
    }
}

/// Two different declared sizes are two different images, which would need resampling.
#[test]
fn an_alpha_declaring_another_size_is_unsupported() {
    let alpha = |x: u32, _: u32| (x * 4) as u16;
    let mut bytes = build(&Spec { props: vec![FULL_601], alpha: Some(&alpha), ..Spec::new(32, 32, &grey) });
    let f = ispe_fields(&bytes);
    set_ispe(&mut bytes, f[0].0, 32, 24);
    set_ispe(&mut bytes, f[1].0, 32, 20);
    let r = decode(&bytes, &Options::default());
    assert!(matches!(r, Err(Error::Unsupported(m)) if m.contains("alpha")), "{r:?}");
}

/// The other way round -- a declared size larger than the coded picture -- is a broken file, not
/// something to pad out.
#[test]
fn an_ispe_larger_than_the_coded_picture_is_malformed() {
    let mut bytes = build(&Spec { props: vec![FULL_601], ..Spec::new(32, 32, &grey) });
    let want: Vec<u8> = b"ispe".iter().copied().chain([0, 0, 0, 0]).chain(32u32.to_be_bytes()).chain(32u32.to_be_bytes()).collect();
    let at = bytes.windows(want.len()).position(|w| w == want).expect("the 32 x 32 ispe");
    let height = at + b"ispe".len() + 4 + 4;
    bytes[height..height + 4].copy_from_slice(&64u32.to_be_bytes());
    let r = decode(&bytes, &Options::default());
    assert!(matches!(r, Err(Error::Malformed(ref m)) if m.contains("declares")), "{r:?}");
}

/// The crop happens before the container's transforms, which are defined on the declared size:
/// a quarter turn of a picture coded 32 × 32 but declared 32 × 24 is 24 × 32, not 32 × 32.
#[test]
fn the_ispe_crop_precedes_the_transforms() {
    let mut bytes = build(&Spec { props: vec![FULL_601, Prop::Irot(1)], ..Spec::new(32, 32, &grey) });
    let want: Vec<u8> = b"ispe".iter().copied().chain([0, 0, 0, 0]).chain(32u32.to_be_bytes()).chain(32u32.to_be_bytes()).collect();
    let at = bytes.windows(want.len()).position(|w| w == want).expect("the 32 x 32 ispe");
    let height = at + b"ispe".len() + 4 + 4;
    bytes[height..height + 4].copy_from_slice(&24u32.to_be_bytes());
    let d = decode(&bytes, &Options::default()).unwrap();
    assert_eq!((d.width, d.height), (24, 32));
    // Counter-clockwise: the right column of the cropped picture becomes the top row.
    for x in 0..24u32 {
        let px = &d.data[(x as usize) * 3..][..3];
        assert_eq!(px, [luma(31, x) * 257; 3], "({x}, 0)");
    }
}

#[test]
fn a_stereo_pair_decodes_its_primary_image() {
    // A spatial photo: a second image and a `grpl`/`ster` entity group. The decoder ignores the
    // group and still decodes `pitm`; the file is what a stereo detector's tests are built from.
    let plain = build(&Spec::new(32, 32, &grey));
    let stereo = build(&Spec { stereo: true, ..Spec::new(32, 32, &grey) });
    assert!(stereo.windows(4).any(|w| w == b"grpl") && stereo.windows(4).any(|w| w == b"ster"));
    assert!(!plain.windows(4).any(|w| w == b"grpl"));
    let (a, b) = (decode(&plain, &Options::default()).unwrap(), decode(&stereo, &Options::default()).unwrap());
    assert_eq!((a.width, a.height, &a.data), (b.width, b.height, &b.data));
}
