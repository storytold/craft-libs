//! [`EncoderConfig::vbv_buffer_bits`]: a decoder with a buffer of that size, filled at the maximum rate, has every
//! picture in time, whatever comes after a stretch that cost next to nothing.

use super::common::{Yuv, ffmpeg, ffmpeg_decode, out_dir, psnr, synth, synth10};
use craft_video::h264::*;

const W: usize = 640;
const H: usize = 360;
const FPS: u32 = 24;

fn black() -> Yuv {
    Yuv { w: W, h: H, y: vec![16; W * H], u: vec![128; W * H / 4], v: vec![128; W * H / 4] }
}

/// `t` of the way from `a` to `b`.
fn mix(a: &Yuv, b: &Yuv, t: f32) -> Yuv {
    let m = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(&a, &b)| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8).collect();
    Yuv { w: a.w, h: a.h, y: m(&a.y, &b.y), u: m(&a.u, &b.u), v: m(&a.v, &b.v) }
}

/// Grain as fine as the pixels, another in every picture: each 2x2 block has the mean 128, so that a look at the
/// picture at half its size, as the encoder takes to guess what it costs, sees a flat one.
fn grain(t: usize) -> Yuv {
    let mut y = vec![0u8; W * H];
    let mut x = 1 + t as u32;
    for by in (0..H).step_by(2) {
        for bx in (0..W).step_by(2) {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let a = (x >> 26) as u8;
            let row = by * W + bx;
            (y[row], y[row + 1], y[row + W], y[row + W + 1]) = (128 + a, 128 - a, 128 - a, 128 + a);
        }
    }
    Yuv { w: W, h: H, y, u: vec![128; W * H / 4], v: vec![128; W * H / 4] }
}

/// How the picture comes up after a second and a half that hardly costs a bit.
#[derive(Clone, Copy, Debug)]
enum Opening {
    /// From black in one picture.
    Cut,
    /// From black over half a second, which is no scene cut.
    Fade,
    /// A still picture that starts to move.
    Still,
    /// From black to [`grain`] in one picture.
    Grain,
}

/// Three seconds: the opening, then half of it with a picture that moves.
fn clip(opening: Opening) -> Vec<Yuv> {
    const HOLD: usize = 36;
    (0..72)
        .map(|t| match (opening, t < HOLD) {
            (Opening::Still, true) => synth(W, H, 0),
            (_, true) => black(),
            (Opening::Fade, false) => mix(&black(), &synth(W, H, t - HOLD), ((t - HOLD + 1) as f32 / 12.0).min(1.0)),
            (Opening::Grain, false) => grain(t),
            (_, false) => synth(W, H, t - HOLD),
        })
        .collect()
}

fn config(rate: RateControl, buffer: Option<u32>) -> EncoderConfig {
    let mut c = EncoderConfig::new(W as u32, H as u32, FPS, 1);
    c.rate = rate;
    c.keyint = 24;
    c.slices = 2;
    c.vbv_buffer_bits = buffer;
    c
}

fn encode(c: EncoderConfig, frames: &[Yuv]) -> (Vec<Packet>, Vec<ReconFrame>, Option<PassStats>) {
    let mut enc = Encoder::new(c).unwrap();
    enc.set_recon_capture(true);
    let mut packets = Vec::new();
    for (t, f) in frames.iter().enumerate() {
        packets.extend(enc.encode(&f.frame(), t as i64).unwrap());
    }
    packets.extend(enc.flush());
    let mut recon = enc.take_recon();
    recon.sort_by_key(|r| r.pts);
    assert_eq!((packets.len(), recon.len()), (frames.len(), frames.len()));
    (packets, recon, enc.pass_stats())
}

/// The bits a decoder's buffer must hold for `packets` (in decoding order) if it fills at `kbps`, is full when the
/// first picture is decoded and stops filling when it is full.
fn needed(packets: &[Packet], kbps: u32) -> f64 {
    let interval = f64::from(kbps) * 1000.0 / f64::from(FPS);
    let (mut missing, mut most) = (0.0f64, 0.0f64);
    for p in packets {
        missing = (missing - interval).max(0.0) + p.data.len() as f64 * 8.0;
        most = most.max(missing);
    }
    most
}

#[test]
fn a_picture_after_black_or_a_still_fits_the_buffer_asked_for() {
    // half a second of the maximum rate: without the setting they need 1.4 to 8.8 times that (but for the still, which
    // only the second pass overruns)
    let (target_kbps, max_kbps) = (900, 1200);
    let buffer = max_kbps * 500;
    for opening in [Opening::Cut, Opening::Fade, Opening::Still, Opening::Grain] {
        let frames = clip(opening);
        for (rate, two_pass) in [
            (RateControl::Vbr { target_kbps, max_kbps }, false),
            (RateControl::Vbr { target_kbps, max_kbps }, true),
            (RateControl::Cbr { kbps: max_kbps }, false),
        ] {
            let mut c = config(rate, Some(buffer));
            if two_pass {
                let first = EncoderConfig { pass: Pass::First, ..c.clone() };
                c.pass = Pass::Second(encode(first, &frames).2.unwrap());
            }
            let need = needed(&encode(c, &frames).0, max_kbps);
            assert!(need <= f64::from(buffer), "{opening:?}, {rate:?}, two passes {two_pass}: needs {need:.0} bits of {buffer}");
        }
    }
}

#[test]
fn the_buffer_is_shared_among_the_pictures_after_black() {
    let frames = clip(Opening::Fade);
    for rate in [RateControl::Vbr { target_kbps: 900, max_kbps: 1200 }, RateControl::Cbr { kbps: 1200 }] {
        let (_, recon, _) = encode(config(rate, Some(600_000)), &frames);
        let quality: Vec<f64> = recon.iter().zip(&frames).skip(36).map(|(r, f)| psnr(&r.y, &f.y)).collect();
        let mean = quality.iter().sum::<f64>() / quality.len() as f64;
        let worst = quality.iter().copied().fold(f64::MAX, f64::min);
        // 6.7 dB if the first ones may empty the buffer and the ones after them are only made to fit
        assert!(mean - worst < 5.5, "{rate:?}: the worst picture has {worst:.2} dB, the mean is {mean:.2} dB");
    }
}

#[test]
fn every_profile_and_preset_keeps_to_the_buffer() {
    let (kbps, buffer) = (1200, 500_000);
    let frames = clip(Opening::Fade);
    for (profile, preset, bframes, intra_only) in [
        (Profile::Baseline, Preset::Speed, 0, false),
        (Profile::Main, Preset::Balanced, 3, false),
        (Profile::High, Preset::Quality, 1, false),
        (Profile::High, Preset::Speed, 0, true),
    ] {
        let c = EncoderConfig { profile, preset, bframes, intra_only, ..config(RateControl::Cbr { kbps }, Some(buffer)) };
        let need = needed(&encode(c, &frames).0, kbps);
        assert!(need <= f64::from(buffer), "{profile:?}, {preset:?}, {bframes} B-frames, intra only {intra_only}: needs {need:.0} bits of {buffer}");
    }

    let mut c = config(RateControl::Cbr { kbps }, Some(buffer));
    (c.profile, c.bit_depth, c.format) = (Profile::High10, 10, PacketFormat::LengthPrefixed);
    let mut enc = Encoder::new(c).unwrap();
    let mut packets = Vec::new();
    for t in 0..48usize {
        let mut f = synth10(W, H, t);
        if t < 24 {
            (f.y, f.u, f.v) = (vec![64; W * H], vec![512; W * H / 4], vec![512; W * H / 4]);
        }
        packets.extend(enc.encode16(&f.frame(), t as i64).unwrap());
    }
    packets.extend(enc.flush());
    let need = needed(&packets, kbps);
    assert!(need <= f64::from(buffer), "10 bits: needs {need:.0} bits of {buffer}");
}

#[test]
fn a_picture_coded_again_decodes_to_what_the_encoder_kept() {
    let Some(_) = ffmpeg() else { return };
    // the grain takes far more than planned: most of its pictures are coded again
    let frames = clip(Opening::Grain);
    let (packets, recon, _) = encode(config(RateControl::Cbr { kbps: 1200 }, Some(400_000)), &frames);
    let file = out_dir("vbv_buffer").join("grain.h264");
    std::fs::write(&file, packets.iter().flat_map(|p| p.data.iter().copied()).collect::<Vec<u8>>()).unwrap();
    let (diag, decoded) = ffmpeg_decode(&file);
    assert_eq!(diag, "");
    let kept: Vec<u8> = recon.iter().flat_map(|r| [&r.y[..], &r.u, &r.v].concat()).collect();
    assert!(decoded == kept, "the decoder shows other pictures than the encoder predicted from");
}

#[test]
fn a_buffer_with_room_to_spare_costs_no_quality() {
    let moving: Vec<Yuv> = (0..48).map(|t| synth(W, H, t)).collect();
    // what the still taught the rate model would leave the moving picture a fraction of the bits
    let still = clip(Opening::Still);
    for (frames, from, max_kbps, buffer) in [(&moving, 0, 1800, 3_600_000), (&still, 36, 1200, 1_200_000)] {
        let run = |buffer| {
            let (packets, recon, _) = encode(config(RateControl::Vbr { target_kbps: 900, max_kbps }, buffer), frames);
            let mean = recon.iter().zip(frames).skip(from).map(|(r, f)| psnr(&r.y, &f.y)).sum::<f64>() / (frames.len() - from) as f64;
            (packets.iter().map(|p| p.data.len()).sum::<usize>() as f64, mean)
        };
        let ((size, quality), (own_size, own_quality)) = (run(Some(buffer)), run(None));
        assert!(
            size < 1.05 * own_size && quality > own_quality - 0.1,
            "from {from}: {size} bytes, {quality:.2} dB; {own_size} bytes, {own_quality:.2} dB without"
        );
    }
}

/// Animation on twos, and film telecined by whole pictures: every other picture is the one before it again.
#[test]
fn pictures_shown_twice_cost_no_quality() {
    let frames: Vec<Yuv> = (0..96).map(|t| synth(W, H, t / 2 * 2)).collect();
    let vbr = RateControl::Vbr { target_kbps: 900, max_kbps: 1200 };
    for (rate, keyint, two_pass, buffer) in [(RateControl::Cbr { kbps: 2000 }, 250, false, 2_000_000), (vbr, 24, true, 1_200_000)] {
        let run = |buffer| {
            let mut c = EncoderConfig { keyint, ..config(rate, buffer) };
            if two_pass {
                let first = EncoderConfig { pass: Pass::First, ..c.clone() };
                c.pass = Pass::Second(encode(first, &frames).2.unwrap());
            }
            let (packets, recon, _) = encode(c, &frames);
            let mean = recon.iter().zip(&frames).map(|(r, f)| psnr(&r.y, &f.y)).sum::<f64>() / frames.len() as f64;
            (packets, mean)
        };
        let ((packets, quality), (_, own_quality)) = (run(Some(buffer)), run(None));
        let max_kbps = if two_pass { 1200 } else { 2000 };
        let need = needed(&packets, max_kbps);
        let (kbps, target) = (packets.iter().map(|p| p.data.len()).sum::<usize>() as f64 * 8.0 / 4000.0, if two_pass { 900.0 } else { 2000.0 });
        assert!(kbps < 1.1 * target, "{rate:?}: {kbps:.0} kbit/s over the four seconds");
        assert!(need <= f64::from(buffer), "{rate:?}: needs {need:.0} bits of {buffer}");
        assert!(quality > own_quality - 0.5, "{rate:?}: {quality:.2} dB, {own_quality:.2} dB without");
        // a repeat finer than what it repeats would be coded as a picture of its own
        let mut anchor = 0;
        for p in &packets {
            if p.frame_type == FrameType::B {
                assert!(p.qp >= anchor, "{rate:?}: the B-frame at {} has QP {} after a P frame at {anchor}", p.pts, p.qp);
            } else {
                anchor = p.qp;
            }
        }
    }
}

#[test]
fn a_picture_too_large_at_the_coarsest_quantiser_is_written_at_it() {
    // noise at 12 kbit/s: a picture interval brings 62 bytes
    let mut x = 1u32;
    let mut noise = || {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (x >> 24) as u8
    };
    let frames: Vec<Yuv> =
        (0..6).map(|_| Yuv { w: W, h: H, y: (0..W * H).map(|_| noise()).collect(), u: vec![128; W * H / 4], v: vec![128; W * H / 4] }).collect();
    let (packets, ..) = encode(config(RateControl::Cbr { kbps: 12 }, Some(12_000)), &frames);
    assert!(needed(&packets, 12) > 12_000.0);
    assert!(packets.iter().all(|p| p.qp == 51), "{:?}", packets.iter().map(|p| p.qp).collect::<Vec<_>>());
}

#[test]
fn a_buffer_needs_a_bitrate_and_a_picture_interval() {
    let refused = |rate, bits| match Encoder::new(config(rate, Some(bits))) {
        Err(Error::InvalidConfig(why)) => why,
        Err(e) => panic!("{e}"),
        Ok(_) => String::new(),
    };
    assert!(refused(RateControl::Crf(20.0), 1_000_000).contains("Cbr or Vbr"));
    assert!(refused(RateControl::Qp(20), 1_000_000).contains("Cbr or Vbr"));
    // 2400 kbit/s at 24 pictures a second: 100,000 bits a picture
    let rate = RateControl::Vbr { target_kbps: 1200, max_kbps: 2400 };
    assert!(refused(rate, 99_999).contains("100000 bits"));
    assert_eq!(refused(rate, 100_000), "");
    // 33,366 2/3 bits a picture
    let ntsc = |bits| Encoder::new(EncoderConfig { fps_num: 30000, fps_den: 1001, ..config(RateControl::Cbr { kbps: 1000 }, Some(bits)) });
    assert!(ntsc(33_366).is_err());
    assert!(ntsc(33_367).is_ok());
    // a first pass has the same settings as the second
    assert!(Encoder::new(EncoderConfig { pass: Pass::First, ..config(rate, Some(100_000)) }).is_ok());
}
