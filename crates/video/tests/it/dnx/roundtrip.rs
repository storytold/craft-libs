//! Encoder → decoder round trips (no ffmpeg needed).

use craft_video::dnx::{ChromaFormat, ColorVolume, DecodeOptions, Encoder, EncoderConfig, Frame, Profile, decode_frame, decode_frame_with, probe};
use craft_video::frame::VideoFrame;

/// A synthetic picture: gradients, a ring pattern and some hashed texture.
fn picture(w: u32, h: u32, chroma: ChromaFormat, depth: u8, seed: u32) -> Frame {
    let mut f = Frame::new(w, h, chroma, depth, false);
    let max = (1u32 << depth) - 1;
    let s = depth as u32 - 8;
    let hash = |x: u32, y: u32| (x.wrapping_mul(73856093) ^ y.wrapping_mul(19349663) ^ seed.wrapping_mul(83492791)) % 17;
    for y in 0..h {
        for x in 0..w {
            let r = (((x as f32 - w as f32 / 2.0).powi(2) + (y as f32 - h as f32 / 2.0).powi(2)).sqrt() / 6.0).sin();
            let v = (16 << s) as f32 + (219 << s) as f32 * (0.5 + 0.3 * r + 0.2 * (x as f32 / w as f32 - 0.5)) + (hash(x, y) << s) as f32;
            f.y[(y * w + x) as usize] = (v as u32).min(max) as u16;
        }
    }
    let cw = f.chroma_width();
    for y in 0..f.chroma_height() {
        for x in 0..cw {
            let i = (y * cw + x) as usize;
            f.cb[i] = (((128 + (x * 90 / cw) as i32 - 45) as u32) << s) as u16;
            f.cr[i] = (((128 + (y * 80 / f.chroma_height()) as i32 - 40) as u32) << s) as u16;
        }
    }
    f
}

fn psnr(a: &[u16], b: &[u16], peak: f64) -> f64 {
    let mse: f64 = a.iter().zip(b).map(|(&x, &y)| (x as f64 - y as f64).powi(2)).sum::<f64>() / a.len() as f64;
    if mse == 0.0 { 99.0 } else { 10.0 * (peak * peak / mse).log10() }
}

#[test]
fn roundtrip_all_profiles() {
    for (profile, depth, w, h) in [
        (Profile::Lb, 8, 640, 360),
        (Profile::Sq, 8, 1280, 720),
        (Profile::Hq, 8, 720, 486),
        (Profile::Hqx, 10, 1000, 562),
        (Profile::Hqx, 12, 512, 288),
        (Profile::R444, 10, 400, 300),
        (Profile::R444, 12, 64, 48),
    ] {
        let mut cfg = EncoderConfig::new(profile, w, h);
        cfg.bit_depth = depth;
        let chroma = cfg.chroma();
        let mut enc = Encoder::with_config(cfg).unwrap();
        for seed in 0..2 {
            let src = picture(w, h, chroma, depth, seed);
            let data = enc.encode(&src).unwrap();
            assert_eq!(data.len() as u32, enc.frame_size());
            assert_eq!(&data[data.len() - 4..], &[0x60, 0x0D, 0xC0, 0xDE]);
            let hdr = probe(&data).unwrap();
            assert_eq!((hdr.cid, hdr.width, hdr.lines, hdr.bit_depth), (profile.cid(), w, h, depth));
            let dec = decode_frame(&data).unwrap();
            let single = decode_frame_with(&data, &DecodeOptions { threads: false, ..Default::default() }).unwrap();
            assert_eq!(dec, single, "threaded and single-threaded decodes differ");
            assert_eq!((dec.width, dec.height, dec.chroma, dec.bit_depth, dec.rgb), (w, h, chroma, depth, false));
            let peak = ((1u32 << depth) - 1) as f64;
            let p = psnr(&src.y, &dec.y, peak);
            let pc = psnr(&src.cb, &dec.cb, peak);
            let min = if profile == Profile::Lb { 30.0 } else { 38.0 };
            assert!(p > min && pc > min, "{profile:?} {depth}-bit {w}x{h}: PSNR {p:.1}/{pc:.1}");
        }
    }
}

/// filmcraft #4101: scan-line offsets that repeat or do not increase let one coded row stand in
/// for every row, so a small payload could fill a whole raster.
#[test]
fn repeated_or_decreasing_scan_line_offsets_are_refused() {
    let mut enc = Encoder::new(Profile::Hq, 256, 128).unwrap();
    let good = enc.encode(&picture(256, 128, ChromaFormat::Yuv422, 8, 2)).unwrap();
    assert!(decode_frame(&good).is_ok());
    let rows = probe(&good).unwrap().mb_rows as usize;
    assert!(rows > 2);
    let at = |s: usize| craft_video::dnx::header::SCAN_INDEX_OFFSET + 4 * s;
    let get = |d: &[u8], s: usize| <[u8; 4]>::try_from(&d[at(s)..at(s) + 4]).unwrap();
    // every row pointing at the first row's data
    let mut repeated = good.clone();
    for s in 1..rows {
        let first = get(&good, 0);
        repeated[at(s)..at(s) + 4].copy_from_slice(&first);
    }
    assert!(decode_frame(&repeated).is_err());
    // two rows swapped
    let mut swapped = good.clone();
    let (a, b) = (get(&good, 1), get(&good, 2));
    swapped[at(1)..at(1) + 4].copy_from_slice(&b);
    swapped[at(2)..at(2) + 4].copy_from_slice(&a);
    assert!(decode_frame(&swapped).is_err());
}

/// The colour volume (`CLV`) is the decoded frame's matrix. 0 is also what headers without the
/// field carry, so it states none, as out-of-band colour does; RGB is the identity matrix.
#[test]
fn the_colour_volume_tags_the_matrix_and_0_states_none() {
    let (w, h) = (64, 48);
    for (profile, rgb) in [(Profile::Hqx, false), (Profile::R444, false), (Profile::R444, true)] {
        for (volume, matrix) in [(ColorVolume::Bt709, 2), (ColorVolume::Bt2020Ncl, 9), (ColorVolume::Bt2020Cl, 10), (ColorVolume::OutOfBand, 2)] {
            let mut cfg = EncoderConfig::new(profile, w, h);
            cfg.color_volume = volume;
            let mut src = picture(w, h, cfg.chroma(), cfg.bit_depth, 0);
            src.rgb = rgb;
            let data = Encoder::with_config(cfg).unwrap().encode(&src).unwrap();
            assert_eq!(probe(&data).unwrap().color_volume, volume);
            let f = VideoFrame::try_from(decode_frame(&data).unwrap()).unwrap();
            let want = if rgb { 0 } else { matrix };
            assert_eq!(f.color.matrix, want, "{profile:?}, {volume:?}, RGB {rgb}");
        }
    }
}

/// A decoded frame whose colour volume was 0 is written with colour volume 0 again and decodes to
/// the same tags: the round trip neither tags it BT.709 nor sends its colour out of band.
#[test]
fn a_decoded_colour_volume_0_frame_is_written_with_colour_volume_0() {
    let (w, h) = (64, 48);
    let cfg = EncoderConfig::new(Profile::Hqx, w, h);
    let src = picture(w, h, cfg.chroma(), cfg.bit_depth, 1);
    let data = Encoder::with_config(cfg).unwrap().encode(&src).unwrap();
    assert_eq!(probe(&data).unwrap().color_volume, ColorVolume::Bt709);
    let decoded = VideoFrame::try_from(decode_frame(&data).unwrap()).unwrap();
    assert_eq!(decoded.color.matrix, 2);
    let native = Frame::try_from(&decoded).unwrap();
    // The encoder writes its configuration's colour volume, so a transcode takes the frame's.
    let mut cfg = EncoderConfig::new(Profile::Hqx, w, h);
    cfg.color_volume = native.color_volume;
    let again = Encoder::with_config(cfg).unwrap().encode(&native).unwrap();
    assert_eq!(probe(&again).unwrap().color_volume, ColorVolume::Bt709);
    assert_eq!(VideoFrame::try_from(decode_frame(&again).unwrap()).unwrap().color, decoded.color);
}
