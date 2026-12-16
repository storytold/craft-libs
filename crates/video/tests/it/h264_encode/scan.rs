//! One-pass VBR planned from a whole-clip pre-scan ([`FrameScan`]): it moves bits towards the harder scene of a clip,
//! wherever that scene comes, and changes nothing in the modes that ignore it.

use super::common::{Yuv, synth};
use craft_video::h264::*;

const W: usize = 640;
const H: usize = 360;
const FPS: u32 = 24;

/// Two seconds of [`synth`] (busy: noise, panning texture, scrolling text) and two seconds of a calm scene, busy
/// first or calm first.
fn clip(busy_first: bool, calm: impl Fn(usize) -> Yuv) -> Vec<Yuv> {
    (0..96).map(|t| if (t < 48) == busy_first { synth(W, H, t) } else { calm(t) }).collect()
}

/// A smooth gradient drifting slowly: cheap to code, its I frames too.
fn drifting(t: usize) -> Yuv {
    let mut f = Yuv { w: W, h: H, y: vec![0; W * H], u: vec![128; W * H / 4], v: vec![128; W * H / 4] };
    let tf = t as f32;
    for (i, y) in f.y.iter_mut().enumerate() {
        let (fx, fy) = ((i % W) as f32 / W as f32, (i / W) as f32 / H as f32);
        *y = (128.0 + 90.0 * ((fx * 6.0 + tf * 0.07).sin() * (fy * 4.0 - tf * 0.05).cos())) as u8;
    }
    f
}

/// One picture of [`synth`] standing still under a little noise: its I frames take most of its bits.
fn still(t: usize) -> Yuv {
    let mut f = synth(W, H, 48);
    for (i, y) in f.y.iter_mut().enumerate() {
        let n = (i as u32).wrapping_mul(2_654_435_761) ^ (t as u32).wrapping_mul(40_503);
        *y = y.saturating_add((n >> 30) as u8);
    }
    f
}

fn config(rate: RateControl) -> EncoderConfig {
    let mut c = EncoderConfig::new(W as u32, H as u32, FPS, 1);
    c.rate = rate;
    c.keyint = 24;
    c.bframes = 2;
    c.slices = 2;
    c.threads = 2;
    c
}

fn scan_of(c: &EncoderConfig, frames: &[Yuv]) -> FrameScan {
    let mut scan = FrameScan::new(c).unwrap();
    for f in frames {
        scan.push(&f.frame()).unwrap();
    }
    scan
}

/// The packets of `frames` coded with `c` (and `scan`), in display order.
fn encode(c: EncoderConfig, frames: &[Yuv], scan: Option<&FrameScan>) -> Vec<Packet> {
    let mut enc = Encoder::new(c).unwrap();
    if let Some(s) = scan {
        enc.set_scan(s).unwrap();
    }
    let mut packets = Vec::new();
    for (t, f) in frames.iter().enumerate() {
        packets.extend(enc.encode(&f.frame(), t as i64).unwrap());
    }
    packets.extend(enc.flush());
    packets.sort_by_key(|p| p.pts);
    packets
}

/// The kilobits the stream spends on the busy half of the clip, and the stream's rate in kbit/s.
fn busy_bits(packets: &[Packet], busy_first: bool) -> (f64, f64) {
    let kbits = |r: std::ops::Range<usize>| packets[r].iter().map(|p| p.data.len()).sum::<usize>() as f64 * 8.0 / 1000.0;
    let (first, second) = (kbits(0..48), kbits(48..96));
    (if busy_first { first } else { second }, (first + second) / (96.0 / f64::from(FPS)))
}

/// Without a scan, a clip that turns busy codes its calm start too finely and lands over its target, and one that
/// turns calm codes its busy start too coarsely and lands under it. With one, the busy half takes more bits either way,
/// and the stream lands on its target.
#[test]
fn a_scan_moves_bits_to_the_busy_scene_and_keeps_the_target() {
    let rate = RateControl::Vbr { target_kbps: 1500, max_kbps: 4500 };
    for busy_first in [false, true] {
        let frames = clip(busy_first, drifting);
        let scan = scan_of(&config(rate), &frames);
        assert_eq!(scan.len(), 96);
        let (without, kbps_without) = busy_bits(&encode(config(rate), &frames, None), busy_first);
        let (with, kbps) = busy_bits(&encode(config(rate), &frames, Some(&scan)), busy_first);
        let order = if busy_first { "first" } else { "second" };
        eprintln!("busy {order}: {without:.0} kbit on the busy half and {kbps_without:.0} kbit/s without a scan, {with:.0} and {kbps:.0} with one");
        assert!(with > 1.1 * without, "busy {order}: {with:.0} kbit on the busy half with a scan, {without:.0} without");
        assert!((kbps / 1500.0 - 1.0).abs() < 0.05, "busy {order}: {kbps:.0} kbit/s against 1500");
    }
}

/// A still scene's I frames take most of its bits, and the plan gives it their share: planned by its other frames
/// alone, a clip that starts still was coded at a quarter of its target.
#[test]
fn a_still_scene_is_planned_its_i_frames() {
    let rate = RateControl::Vbr { target_kbps: 1500, max_kbps: 4500 };
    let frames = clip(false, still);
    let (_, kbps) = busy_bits(&encode(config(rate), &frames, Some(&scan_of(&config(rate), &frames))), false);
    assert!((kbps / 1500.0 - 1.0).abs() < 0.05, "{kbps:.0} kbit/s against 1500");
}

/// Constant quality, constant QP and both passes of two-pass encoding ignore a scan, and one-pass VBR an empty one:
/// each codes the same stream as without one.
#[test]
fn modes_that_ignore_a_scan_code_the_same_stream() {
    let frames = clip(false, drifting);
    let vbr = RateControl::Vbr { target_kbps: 1500, max_kbps: 2250 };
    let first = config(vbr);
    let stats = {
        let mut c = first.clone();
        c.pass = Pass::First;
        let mut enc = Encoder::new(c).unwrap();
        for (t, f) in frames.iter().enumerate() {
            enc.encode(&f.frame(), t as i64).unwrap();
        }
        enc.flush();
        enc.pass_stats().unwrap()
    };
    let scan = scan_of(&first, &frames);
    let empty = FrameScan::new(&first).unwrap();
    let mut cases: Vec<(&str, EncoderConfig, &FrameScan)> = vec![
        ("crf", config(RateControl::Crf(26.0)), &scan),
        ("qp", config(RateControl::Qp(30)), &scan),
        ("vbr with an empty scan", config(vbr), &empty),
    ];
    for (name, pass) in [("first pass", Pass::First), ("second pass", Pass::Second(stats))] {
        let mut c = config(vbr);
        c.pass = pass;
        cases.push((name, c, &scan));
    }
    for (name, c, s) in cases {
        let data = |p: Vec<Packet>| p.into_iter().map(|p| p.data).collect::<Vec<_>>();
        assert!(data(encode(c.clone(), &frames, Some(s))) == data(encode(c, &frames, None)), "{name}: the scan changed the stream");
    }
}

/// Thirteen pictures of black, then [`synth`] fading in from black over two seconds and at full brightness for a
/// second and a half, one-pass VBR at 800 kbit/s (peak 1,200) planned from a scan, with an IDR at the start and where
/// the fade begins: the plan, not the lookahead, keeps the bits the black leaves unspent from going to the fade's
/// first, dim pictures, and the stream lands on its target.
#[test]
fn a_scan_keeps_bits_for_the_brighter_pictures_of_a_fade_from_black() {
    let (black, fade) = (13usize, 48usize);
    let frames: Vec<Yuv> = (0..96usize)
        .map(|t| {
            let a = ((t + 1).saturating_sub(black) as f32 / fade as f32).min(1.0);
            let s = synth(W, H, t);
            let fade_in = |p: &[u8], c: f32| p.iter().map(|&x| (c + (f32::from(x) - c) * a).round() as u8).collect();
            Yuv { w: W, h: H, y: fade_in(&s.y, 16.0), u: fade_in(&s.u, 128.0), v: fade_in(&s.v, 128.0) }
        })
        .collect();
    let mut c = config(RateControl::Vbr { target_kbps: 800, max_kbps: 1200 });
    c.keyint = 250;
    let packets = encode(c.clone(), &frames, Some(&scan_of(&c, &frames)));
    let idrs: Vec<i64> = packets.iter().filter(|p| p.frame_type == FrameType::Idr).map(|p| p.pts).collect();
    assert_eq!(idrs, [0, black as i64]);
    let bytes: Vec<usize> = packets.iter().map(|p| p.data.len()).collect();
    let per_picture = |r: std::ops::Range<usize>| bytes[r.clone()].iter().sum::<usize>() as f64 / r.len() as f64;
    let (first, next) = (per_picture(13..25), per_picture(25..61));
    assert!(first < next, "the fade's first half second takes {:.2} times the bytes per picture of the next second and a half", first / next);
    let file = bytes.iter().sum::<usize>() as f64 / 400_000.0;
    assert!((file - 1.0).abs() < 0.05, "the file is {file:.3} times its target");
}

#[test]
fn a_scan_rejects_what_the_encoder_rejects() {
    let c = config(RateControl::Vbr { target_kbps: 1500, max_kbps: 2250 });
    let mut scan = FrameScan::new(&c).unwrap();
    let f = synth(W, H, 0);
    // a luma plane one sample short, and a stride whose size arithmetic overflows
    let short = YuvFrame { y: &f.y[..W * H - 1], ..f.frame() };
    assert!(matches!(scan.push(&short), Err(Error::BadFrame)));
    assert!(matches!(scan.push(&YuvFrame { y_stride: usize::MAX, ..f.frame() }), Err(Error::BadFrame)));
    let deep = vec![0u16; W * H];
    let deep_frame = YuvFrame16 { y: &deep, u: &deep, v: &deep, y_stride: W, uv_stride: W / 2 };
    assert!(matches!(scan.push16(&deep_frame), Err(Error::DeepInput)));
    assert!(scan.is_empty());
    assert!(matches!(FrameScan::new(&EncoderConfig::new(15, 16, 24, 1)), Err(Error::InvalidDimensions(15, 16))));
    // a scan of other pictures than the encoder's
    let mut other = FrameScan::new(&EncoderConfig::new(320, 180, 24, 1)).unwrap();
    let small = synth(320, 180, 0);
    other.push(&small.frame()).unwrap();
    let mut enc = Encoder::new(c).unwrap();
    assert!(matches!(enc.set_scan(&other), Err(Error::InvalidConfig(_))));
}
