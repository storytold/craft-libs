//! What [`crate::encode`] writes, read back by this crate's decoder.

use crate::encode::{Colour, Depth, EncodeOptions, GainImage, GainMap, GainMapMeta, Pixels, TILE, encode};
use crate::{Options, decode, decode_thumbnail, probe, read_metadata};

const SRGB: Colour<'static> = Colour::Cicp { primaries: 1, transfer: 13 };

fn options(quality: u8, depth: Depth) -> EncodeOptions<'static> {
    EncodeOptions { quality, depth, colour: SRGB, exif: None, xmp: None, thumbnail: 0, gain_map: None }
}

/// Smooth colour that differs across the picture, so a misplaced or repeated tile shows.
fn picture(w: u32, h: u32) -> Vec<u16> {
    let ramp = |v: u32, n: u32| (v * 50_000 / n.max(1) + 8_000) as u16;
    (0..h).flat_map(|y| (0..w).flat_map(move |x| [ramp(x, w), ramp(y, h), ramp(w - x + h - y, w + h)])).collect()
}

/// The largest difference of any sample, 0..=1.
fn worst(w: u32, h: u32, source: &[u16], file: &[u8]) -> f64 {
    let d = decode(file, &Options::default()).unwrap();
    assert_eq!((d.width, d.height), (w, h));
    let channels = d.data.len() / (w as usize * h as usize);
    let decoded = d.data.chunks_exact(channels).flat_map(|p| p[..3].iter().copied());
    source.iter().zip(decoded).map(|(a, b)| f64::from(a.abs_diff(b)) / 65535.0).fold(0.0, f64::max)
}

/// Every pixel comes back where it was: a single picture, one a pixel past a tile, odd sizes (cropped), and one row.
#[test]
fn pictures_of_every_shape_come_back_in_place() {
    for (w, h) in [(64, 48), (33, 21), (1, 1), (TILE, TILE), (TILE + 1, 40), (TILE * 2 + 130, TILE + 77)] {
        let source = picture(w, h);
        for depth in [Depth::Eight, Depth::Ten] {
            let file = encode(w, h, Pixels::Rgb16(&source), &options(95, depth)).unwrap();
            let info = probe(&file).unwrap();
            assert_eq!((info.width, info.height, info.bit_depth), (w, h, if depth == Depth::Ten { 10 } else { 8 }));
            let worst = worst(w, h, &source, &file);
            assert!(worst < 0.06, "{w} x {h}, {depth:?}: off by {worst}");
        }
    }
}

/// 8- and 16-bit samples of the same picture say the same.
#[test]
fn eight_bit_samples_are_read_to_the_full_range() {
    let source: Vec<u8> = (0..64 * 64).flat_map(|i| if i % 64 < 32 { [255, 255, 255] } else { [0, 0, 0] }).collect();
    let wide: Vec<u16> = source.iter().map(|&v| u16::from(v) * 257).collect();
    let options = options(90, Depth::Eight);
    assert_eq!(encode(64, 64, Pixels::Rgb8(&source), &options), encode(64, 64, Pixels::Rgb16(&wide), &options));
}

/// The profile, Exif and XMP come back byte for byte.
#[test]
fn the_profile_and_the_metadata_come_back() {
    let icc: Vec<u8> = (0..600u32).map(|i| (i * 7) as u8).collect();
    let exif = b"II*\0\x08\0\0\0\0\0\0\0\0\0";
    let xmp = b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>";
    for (w, h) in [(40, 30), (TILE + 200, 64)] {
        let options = EncodeOptions { colour: Colour::Icc(&icc), exif: Some(exif), xmp: Some(xmp), ..options(80, Depth::Eight) };
        let file = encode(w, h, Pixels::Rgb16(&picture(w, h)), &options).unwrap();
        assert_eq!(decode(&file, &Options::default()).unwrap().icc.as_deref(), Some(&icc[..]));
        let (got_exif, got_xmp) = read_metadata(&file).unwrap();
        assert_eq!((got_exif.as_deref(), got_xmp.as_deref().map(str::as_bytes)), (Some(&exif[..]), Some(&xmp[..])));
    }
}

/// A higher quality is a larger file closer to the picture.
#[test]
fn quality_trades_size_for_precision() {
    let (w, h) = (256, 192);
    let mut seed = 1u32;
    let source: Vec<u16> = picture(w, h)
        .into_iter()
        .map(|v| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            v.saturating_add((seed >> 20) as u16 * 2)
        })
        .collect();
    let error = |file: &[u8]| {
        let d = decode(file, &Options::default()).unwrap();
        let channels = d.data.len() / (w as usize * h as usize);
        source
            .iter()
            .zip(d.data.chunks_exact(channels).flat_map(|p| p[..3].iter().copied()))
            .map(|(a, b)| f64::from(a.abs_diff(b)).powi(2))
            .sum::<f64>()
    };
    let files: Vec<Vec<u8>> = [20, 50, 80, 100].iter().map(|&q| encode(w, h, Pixels::Rgb16(&source), &options(q, Depth::Ten)).unwrap()).collect();
    for pair in files.windows(2) {
        assert!(pair[0].len() < pair[1].len() && error(&pair[0]) > error(&pair[1]));
    }
}

/// Colour stays where it was: chroma is sited as HEVC's default says, so the decoder that reads it there (`Chroma::Apple`)
/// puts a colour ramp back without a shift to either side, inside a tile and across the edge of one. The decoder that
/// gives a chroma sample to both of its columns (`Chroma::Libheif`) is off by the half pixel that takes, and no more.
#[test]
fn colour_is_not_shifted_sideways() {
    for (w, start) in [(128u32, 0), (TILE * 2, TILE - 16)] {
        let h = 32u32;
        // red against cyan of the same luma, in a triangle wave: a shift shows as an error of one sign on each slope
        let ramp = |x: u32| f64::from(if x % 64 < 32 { x % 32 } else { 31 - x % 32 }) / 31.0;
        let row: Vec<u16> = (0..w)
            .flat_map(|x| {
                let t = ramp(x + 16 * u32::from(start > 0));
                let cyan = 0.7 - 0.6 * t * 0.299 / 0.701;
                [0.2 + 0.6 * t, cyan, cyan].map(|v| (v * 65535.0) as u16)
            })
            .collect();
        let source = row.repeat(h as usize);
        let file = encode(w, h, Pixels::Rgb16(&source), &options(100, Depth::Ten)).unwrap();
        // half a pixel is 0.0097 in the middle of a slope
        for (chroma, most) in [(crate::Chroma::Apple, 0.003), (crate::Chroma::Libheif, 0.0107)] {
            let d = decode(&file, &Options { chroma, ..Options::default() }).unwrap();
            let red = |x: u32| {
                let i = ((16 * w + x) * 3) as usize;
                (f64::from(d.data[i]) - f64::from(source[i])) / 65535.0
            };
            // the middle of a rising and of a falling slope
            let slope = |from: u32| (from + 8..from + 24).map(red).sum::<f64>() / 16.0;
            let shift = (slope(start) - slope(start + 32)).abs() / 2.0;
            assert!(shift < most, "{chroma:?}, {w} wide, from {start}: off by {shift}");
            // and no jump where a tile begins
            if start > 0 && chroma == crate::Chroma::Apple {
                let seam = (red(TILE - 1) - red(TILE)).abs();
                assert!(seam < 0.01, "the tiles' edge jumps by {seam}");
            }
        }
    }
}

/// Sizes and buffers that can't be written are errors.
#[test]
fn a_picture_that_cannot_be_written_is_an_error() {
    let options = options(80, Depth::Eight);
    assert!(encode(0, 10, Pixels::Rgb8(&[]), &options).is_err());
    assert!(encode(8, 8, Pixels::Rgb8(&[0; 8 * 8 * 3 - 1]), &options).is_err());
    // within a grid's 256 tiles a side, but more items than 16-bit ids name
    assert!(encode(TILE * 256, TILE * 256, Pixels::Rgb8(&[0; 3]), &options).unwrap_err().to_string().contains("tiles"));
    assert!(encode(u32::MAX, u32::MAX, Pixels::Rgb8(&[0; 3]), &options).is_err());
    // a profile that leaves no room for the 32-bit sizes of the boxes around it (untouched zero pages: nothing is read)
    let profile = vec![0u8; (1 << 29) + 1];
    let options = EncodeOptions { colour: Colour::Icc(&profile), ..options };
    assert!(encode(8, 8, Pixels::Rgb8(&[0; 8 * 8 * 3]), &options).unwrap_err().to_string().contains("profile"));
}

/// A thumbnail of the asked size and the picture's shape, in the picture's colours; none when the picture is as small.
#[test]
fn a_thumbnail_is_the_picture_scaled_down() {
    for (w, h) in [(TILE * 2, TILE + 100), (101, 301)] {
        let source = picture(w, h);
        let options = EncodeOptions { thumbnail: 64, ..options(95, Depth::Ten) };
        let file = encode(w, h, Pixels::Rgb16(&source), &options).unwrap();
        assert!(worst(w, h, &source, &file) < 0.06);
        let t = decode_thumbnail(&file, 1, &Options::default()).unwrap().unwrap();
        assert_eq!(t.width.max(t.height), 64);
        assert!((f64::from(t.width) / f64::from(t.height) - f64::from(w) / f64::from(h)).abs() < 0.05);
        let channels = t.data.len() / (t.width as usize * t.height as usize);
        for y in 0..t.height {
            for x in 0..t.width {
                let at = (((y * h + h / 2) / t.height) * w + (x * w + w / 2) / t.width) as usize * 3;
                let got = &t.data[(y * t.width + x) as usize * channels..][..3];
                let off = got.iter().zip(&source[at..at + 3]).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(off < 5000, "{w} x {h} at {x},{y}: off by {off}");
            }
        }
    }
    let options = EncodeOptions { thumbnail: 64, ..options(80, Depth::Eight) };
    let file = encode(64, 40, Pixels::Rgb16(&picture(64, 40)), &options).unwrap();
    assert!(decode_thumbnail(&file, 1, &Default::default()).unwrap().is_none());
}

/// A thumbnail pixel is the mean of all the pixels it covers, however many: white stays white past the 2^24 samples an
/// `f32` can count.
#[test]
fn a_thumbnail_pixel_averages_any_number_of_pixels() {
    let width = (1u32 << 24) + 1000;
    let white = vec![u8::MAX; width as usize * 3];
    assert_eq!(crate::encode::shrink(&Pixels::Rgb8(&white), (width, 1), (1, 1)), [[1.0; 3]]);
}

/// A gain map leaves the picture and its metadata as they were, and its codes and ISO 21496-1 parameters are in the
/// file as the tone map item says.
#[test]
fn a_gain_map_is_written_beside_the_picture() {
    let (w, h) = (TILE + 88, 300);
    let source = picture(w, h);
    let exif = b"II*\0\x08\0\0\0\0\0\0\0\0\0";
    for channels in [1, 3] {
        let (gw, gh) = (w as usize / 2 + 1, h as usize / 2 + 1);
        let data: Vec<u8> = (0..gw * gh * channels).map(|i| (i / channels % gw * 200 / gw + i % channels * 20) as u8).collect();
        let image = GainImage { width: gw, height: gh, channels, data };
        let meta = GainMapMeta { multichannel: channels == 3, alternate_headroom: 2.0, max: [2.0; 3], ..Default::default() };
        let options = EncodeOptions { exif: Some(exif), gain_map: Some(GainMap::new(&image, &meta)), ..options(95, Depth::Eight) };
        let file = encode(w, h, Pixels::Rgb16(&source), &options).unwrap();
        assert!(worst(w, h, &source, &file) < 0.06);
        assert_eq!(read_metadata(&file).unwrap().0.as_deref(), Some(&exif[..]));
        #[cfg(feature = "metadata")]
        assert_eq!(crate::items::read(&file).unwrap().0.as_deref(), Some(&exif[..]));

        // what a reader finds the HDR rendition by: a `tmap` item derived from the picture and then the gain map, which
        // the `altr` group puts before the picture
        let ctx = heic_rs::context::Context::open(&file).unwrap();
        let primary = ctx.meta.primary;
        let tmap = ctx.meta.items.iter().find(|item| &item.item_type == b"tmap").unwrap().id;
        let tone_map = ctx.meta.refs.iter().find(|r| r.from == tmap && r.kind == heic_rs::meta::iref::RefKind::Dimg).unwrap();
        assert_eq!((tone_map.to.len(), tone_map.to[0]), (2, primary));
        assert_ne!(tone_map.to[1], primary);
        assert_eq!(alternatives(&file), [tmap, primary]);
        let metadata = ctx.item_data(tone_map.from).unwrap();
        assert_eq!(metadata[0], 0);
        assert_eq!(GainMapMeta::from_iso(&metadata[1..]), Some(meta));
        // the gain map item, read as a picture of its own
        let gain = tone_map.to[1];
        let at = item_as_primary(&file, gain);
        let d = decode(&at, &Options::default()).unwrap();
        assert_eq!((d.width as usize, d.height as usize), (gw, gh));
        let off =
            d.data.as_chunks::<3>().0.iter().flat_map(|p| &p[..channels]).zip(&image.data).map(|(a, &b)| (a / 257).abs_diff(u16::from(b))).max();
        assert!(off.unwrap() < 8, "{channels} channels: off by {off:?}");
    }
}

/// `file` with `id` named as its primary item.
fn item_as_primary(file: &[u8], id: u32) -> Vec<u8> {
    let at = file.windows(4).position(|w| w == b"pitm").unwrap() + 8;
    let mut out = file.to_vec();
    out[at..at + 2].copy_from_slice(&(id as u16).to_be_bytes());
    out
}

/// The items of the file's `altr` group, the preferred one first.
fn alternatives(file: &[u8]) -> Vec<u32> {
    let at = file.windows(4).position(|w| w == b"altr").unwrap() + 8;
    let word = |i: usize| u32::from_be_bytes(file[at + i * 4..][..4].try_into().unwrap());
    (0..word(1) as usize).map(|i| word(2 + i)).collect()
}

/// A gain map that does not fit its metadata or its size is an error.
#[test]
fn a_gain_map_that_cannot_be_written_is_an_error() {
    let image = GainImage { width: 4, height: 4, channels: 1, data: vec![0; 15] };
    let meta = GainMapMeta::default();
    let write = |image: &GainImage, meta: &GainMapMeta| {
        let options = EncodeOptions { gain_map: Some(GainMap::new(image, meta)), ..options(80, Depth::Eight) };
        encode(8, 8, Pixels::Rgb8(&[0; 8 * 8 * 3]), &options)
    };
    assert!(write(&image, &meta).is_err());
    let image = GainImage { data: vec![0; 16], ..image };
    write(&image, &meta).unwrap();
    assert!(write(&image, &GainMapMeta { multichannel: true, ..meta }).is_err());
    // finite, but 0 in the file's millionths: no reader takes a gamma of 0
    assert!(write(&image, &GainMapMeta { gamma: [1e-7; 3], ..meta }).is_err());
    // the file's headrooms have no sign and its values end at 2^31 millionths: these would be read back as others
    assert!(write(&image, &GainMapMeta { base_headroom: -1.0, ..meta }).is_err());
    assert!(write(&image, &GainMapMeta { max: [5000.0; 3], ..meta }).is_err());
}

/// The tiles of a grid say the picture's colours too, and the tone map shares them: the profile is in the file once.
#[test]
fn the_tiles_carry_the_profile_and_the_file_holds_it_once() {
    let icc: Vec<u8> = (0..600u32).map(|i| (i * i / 7) as u8).collect();
    let image = GainImage { width: 4, height: 4, channels: 1, data: vec![0; 16] };
    let meta = GainMapMeta::default();
    let (w, h) = (TILE + 200, 64);
    let options = EncodeOptions { colour: Colour::Icc(&icc), gain_map: Some(GainMap::new(&image, &meta)), ..options(80, Depth::Eight) };
    let file = encode(w, h, Pixels::Rgb16(&picture(w, h)), &options).unwrap();
    let ctx = heic_rs::context::Context::open(&file).unwrap();
    let tiles = &ctx.meta.refs.iter().find(|r| r.from == ctx.meta.primary).unwrap().to;
    assert_eq!(tiles.len(), 2);
    for &tile in tiles {
        assert_eq!(ctx.props(tile).unwrap().icc, Some(&icc[..]));
    }
    assert_eq!(file.windows(icc.len()).filter(|part| *part == icc).count(), 1);
}

/// An empty Exif or XMP block is left out: in `iloc`, a length of 0 means up to the end, not empty.
#[test]
fn an_empty_block_is_not_written() {
    let plain = options(80, Depth::Eight);
    let write = |options: &EncodeOptions<'_>| encode(8, 8, Pixels::Rgb8(&[0; 8 * 8 * 3]), options).unwrap();
    assert_eq!(write(&EncodeOptions { exif: Some(&[]), xmp: Some(&[]), ..plain }), write(&plain));
}
