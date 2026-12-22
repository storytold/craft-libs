//! `.tx` textures: the tiled, MIP-mapped TIFF renderers page in. The files are read back with the
//! TIFF decoder (pixels) and with craft-tiff's directory reader (structure).

use craft_image_codecs::*;
use craft_tiff::{Ifd, Tiff, Value};

/// A `w`×`h` image whose samples all differ from their neighbours; float samples go above 1.
fn pattern(w: u32, h: u32, layout: ChannelLayout, sample: SampleType) -> Image {
    let n = w as usize * h as usize * layout.channels();
    let v = |i: usize| i.wrapping_mul(2_654_435_761) >> 7;
    let data: Vec<u8> = match sample {
        SampleType::U8 => (0..n).map(|i| v(i) as u8).collect(),
        SampleType::U16 => (0..n).flat_map(|i| (v(i) as u16).to_ne_bytes()).collect(),
        SampleType::F16 => (0..n).flat_map(|i| f16::from_f32((v(i) % 4096) as f32 / 512.0).to_ne_bytes()).collect(),
        SampleType::F32 => (0..n).flat_map(|i| ((v(i) % 65_536) as f32 / 8192.0).to_ne_bytes()).collect(),
    };
    Image::from_raw(w, h, layout, sample, data).unwrap()
}

fn chain(w: u32, h: u32, layout: ChannelLayout, sample: SampleType) -> Vec<Image> {
    tx_level_sizes(w, h).into_iter().map(|(w, h)| pattern(w, h, layout, sample)).collect()
}

/// `bytes` with associated alpha marked unassociated, so the decoder hands back the stored,
/// premultiplied samples instead of dividing them by alpha.
fn stored_samples(bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for ifd in Tiff::parse(bytes).unwrap().ifds {
        if let Some(e) = ifd.get(338) {
            out[e.offset as usize] = 2;
        }
    }
    out
}

fn assert_reads_back(levels: &[Image], opts: &TxEncodeOptions) {
    let what = format!("{:?} {:?} tile {} deflate {}", levels[0].layout(), levels[0].sample_type(), opts.tile, opts.deflate);
    let bytes = stored_samples(&encode_tx(levels, opts).unwrap());
    assert_eq!(tiff_info(&bytes).unwrap().pages.len(), levels.len(), "{what}");
    for (i, want) in levels.iter().enumerate() {
        let got = decode_tiff_page(&bytes, i, &DecodeOptions::default()).unwrap();
        assert_eq!((got.dimensions(), got.layout(), got.sample_type()), (want.dimensions(), want.layout(), want.sample_type()), "{what} level {i}");
        assert!(got.data() == want.data(), "{what} level {i}: samples differ");
    }
}

fn description(ifd: &Ifd) -> String {
    ifd.value(270).and_then(Value::as_str).unwrap()
}

#[test]
fn every_level_keeps_its_samples() {
    for layout in [ChannelLayout::Gray, ChannelLayout::GrayA, ChannelLayout::Rgb, ChannelLayout::Rgba] {
        for sample in SampleType::ALL {
            for deflate in [true, false] {
                assert_reads_back(&chain(150, 70, layout, sample), &TxEncodeOptions { deflate, ..Default::default() });
            }
        }
    }
}

/// Tiles are encoded in batches of 16: a row of more tiles than that keeps its order.
#[test]
fn a_wide_level_keeps_its_tiles_in_order() {
    assert_reads_back(&chain(16 * 19 + 5, 40, ChannelLayout::Rgba, SampleType::U16), &TxEncodeOptions { tile: 16, ..Default::default() });
}

/// What a renderer looks for to page the file in by tile and level.
#[test]
fn every_directory_is_a_tiled_texture_level() {
    let opts = TxEncodeOptions { wrap: (TxWrap::Periodic, TxWrap::Clamp), ..Default::default() };
    for (sample, predictor) in [(SampleType::U8, 2), (SampleType::F16, 3)] {
        let bytes = encode_tx(&chain(100, 60, ChannelLayout::Rgba, sample), &opts).unwrap();
        let ifds = Tiff::parse(&bytes).unwrap().ifds;
        let sizes: Vec<_> = ifds.iter().map(|i| (i.u32(256).unwrap(), i.u32(257).unwrap())).collect();
        assert_eq!(sizes, [(100, 60), (50, 30), (25, 15), (12, 7), (6, 3), (3, 1), (1, 1)]);
        for ifd in &ifds {
            assert!(!ifd.contains(254), "a level is a plain page, not a reduced-resolution copy");
            assert_eq!((ifd.u32(322), ifd.u32(323)), (Some(64), Some(64)));
            assert_eq!((ifd.u16(259), ifd.u16(317)), (Some(8), Some(predictor)), "Deflate with a predictor");
            assert_eq!(ifd.u16(338), Some(1), "associated alpha");
            assert_eq!(ifd.value(33302).and_then(Value::as_str).as_deref(), Some("Plain Texture"));
            assert_eq!(ifd.value(33303).and_then(Value::as_str).as_deref(), Some("periodic,clamp"));
            assert_eq!(description(ifd), description(&ifds[0]));
        }
        assert!(description(&ifds[0]).strip_prefix("SHA-1=").is_some_and(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit())));
    }
}

/// Renderers load two textures with one fingerprint once, so any difference has to change it.
#[test]
fn the_fingerprint_covers_lower_levels_and_the_extra() {
    let print = |low: u8, extra: Option<&str>| {
        let level = |w, data| Image::from_raw(w, 1, ChannelLayout::Gray, SampleType::U8, data).unwrap();
        let opts = TxEncodeOptions { hash_extra: extra.map(Into::into), ..Default::default() };
        let bytes = encode_tx(&[level(2, vec![0, 1]), level(1, vec![low])], &opts).unwrap();
        description(&Tiff::parse(&bytes).unwrap().ifds[0])
    };
    assert_eq!(print(1, None), print(1, None));
    assert_ne!(print(1, None), print(0, None), "only the 1×1 level differs");
    assert_ne!(print(1, None), print(1, Some("filter=box")));
}

#[test]
fn levels_that_are_no_mip_chain_are_refused() {
    let rgb = |w, h| pattern(w, h, ChannelLayout::Rgb, SampleType::U8);
    let refused = |levels: &[Image]| encode_tx(levels, &TxEncodeOptions::default()).is_err();
    assert!(refused(&[]));
    assert!(refused(&[pattern(8, 8, ChannelLayout::Cmyk, SampleType::U8)]));
    assert!(refused(&[rgb(16, 16), rgb(9, 8)]));
    assert!(refused(&[rgb(16, 16), pattern(8, 8, ChannelLayout::Rgb, SampleType::U16)]));
    assert!(refused(&[rgb(16, 16), pattern(8, 8, ChannelLayout::Rgba, SampleType::U8)]));
    assert!(refused(&[rgb(1, 1), rgb(1, 1)]), "nothing follows 1×1");
    assert!(!refused(&[rgb(16, 16)]), "one level is a texture without a MIP map");
}

#[test]
fn options_no_reader_takes_are_refused() {
    let img = [pattern(16, 16, ChannelLayout::Gray, SampleType::U8)];
    for tile in [0, 60, 2048] {
        assert!(encode_tx(&img, &TxEncodeOptions { tile, ..Default::default() }).is_err(), "tile {tile}");
    }
    let dated = |d: &str| encode_tx(&img, &TxEncodeOptions { date_time: Some(d.into()), ..Default::default() });
    assert!(dated("2026:01:02 03:04:05").is_ok());
    assert!(dated("2026-01-02T03:04:05").is_err());
    assert!(dated("2026:01:02").is_err());
}

/// A reader divides by the resolution: an axis that would be stored as 0 leaves the pair out.
#[test]
fn a_resolution_is_never_zero() {
    let img = [pattern(16, 16, ChannelLayout::Gray, SampleType::U8)];
    let stored = |x: f64, y: f64| {
        let bytes = encode_tx(&img, &TxEncodeOptions { dpi: Some((x, y)), ..Default::default() }).unwrap();
        let ifd = Tiff::parse(&bytes).unwrap().ifds.remove(0);
        [282, 283, 296].map(|t| ifd.value(t).and_then(|v| v.get_f64(0)))
    };
    assert_eq!(stored(300.0, 72.5), [Some(300.0), Some(72.5), Some(2.0)], "x, y and the unit, inches");
    for (x, y) in [(0.004, 72.0), (72.0, 0.004), (0.0, 72.0), (f64::NAN, 72.0), (72.0, f64::INFINITY)] {
        assert_eq!(stored(x, y), [None; 3], "{x} × {y}");
    }
}

/// Uncompressed samples start the file's data; they must not pass for a raw file's signature.
#[test]
fn the_first_pixel_never_reads_as_a_camera_raw_signature() {
    let img = Image::from_raw(1, 1, ChannelLayout::Rgb, SampleType::U8, b"CR\x02".to_vec()).unwrap();
    let bytes = encode_tx(std::slice::from_ref(&img), &TxEncodeOptions { deflate: false, ..Default::default() }).unwrap();
    assert_eq!(decode(&bytes).unwrap().data(), img.data());
    assert!(!legacy_tiff_raw_hint(&bytes));
}

/// The fingerprint asks once per (small) level before any tile is written; a yes after that stops
/// the encode at once, and the tiles of a level are written in more than one step.
#[test]
fn a_cancel_stops_the_encode_between_tiles() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let levels = chain(200, 130, ChannelLayout::Rgb, SampleType::U8);
    let asked = AtomicUsize::new(0);
    let cancel_at = |n: usize| {
        asked.store(0, Ordering::Relaxed);
        encode_tx_with(&levels, &TxEncodeOptions::default(), &|| asked.fetch_add(1, Ordering::Relaxed) == n)
    };
    cancel_at(usize::MAX).unwrap();
    assert!(asked.load(Ordering::Relaxed) > 2 * levels.len(), "asked more than once per level while writing");
    assert!(cancel_at(levels.len() + 1).is_err());
    assert_eq!(asked.load(Ordering::Relaxed), levels.len() + 2, "nothing is encoded after the yes");
}
