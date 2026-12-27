//! What [`crate::encode`] writes, read back by this crate's decoder.

use crate::encode::{Colour, Depth, EncodeOptions, Pixels, TILE, encode};
use crate::{Options, decode, probe, read_metadata};

const SRGB: Colour<'static> = Colour::Cicp { primaries: 1, transfer: 13 };

fn options(quality: u8, depth: Depth) -> EncodeOptions<'static> {
    EncodeOptions { quality, depth, colour: SRGB, exif: None, xmp: None }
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

/// Sizes and buffers that can't be written are errors.
#[test]
fn a_picture_that_cannot_be_written_is_an_error() {
    let options = options(80, Depth::Eight);
    assert!(encode(0, 10, Pixels::Rgb8(&[]), &options).is_err());
    assert!(encode(8, 8, Pixels::Rgb8(&[0; 8 * 8 * 3 - 1]), &options).is_err());
    assert!(encode(u32::MAX, u32::MAX, Pixels::Rgb8(&[0; 3]), &options).is_err());
}
