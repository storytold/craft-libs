//! Two-pass VBR: the second pass spends the bits where the first pass measured they buy the most, so it codes a clip
//! better than one pass does with more bits, and still lands near its target.

use super::common::{Yuv, synth};
use craft_video::h264::*;

const W: usize = 640;
const H: usize = 360;
const FPS: u32 = 24;

/// Two seconds of [`synth`] (busy: noise, panning texture, scrolling text) and then two seconds of one of its pictures
/// standing still with a little noise: two scenes of very different cost.
fn clip() -> Vec<Yuv> {
    let still = synth(W, H, 48);
    (0..96)
        .map(|t| {
            if t < 48 {
                return synth(W, H, t);
            }
            let mut f = Yuv { w: W, h: H, y: still.y.clone(), u: still.u.clone(), v: still.v.clone() };
            for (i, y) in f.y.iter_mut().enumerate() {
                let n = (i as u32).wrapping_mul(2_654_435_761) ^ (t as u32).wrapping_mul(40_503);
                *y = y.saturating_add((n >> 30) as u8);
            }
            f
        })
        .collect()
}

fn config(pass: Pass) -> EncoderConfig {
    let mut c = EncoderConfig::new(W as u32, H as u32, FPS, 1);
    c.rate = RateControl::Vbr { target_kbps: 1500, max_kbps: 2250 };
    c.keyint = 24;
    c.bframes = 2;
    c.slices = 2;
    c.threads = 2;
    c.pass = pass;
    c
}

/// Encode `frames` with `c`: the packets (decoding order), the reconstruction in display order, and the first-pass
/// statistics.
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
    (packets, recon, enc.pass_stats())
}

fn kbps(packets: &[Packet]) -> f64 {
    let bytes: usize = packets.iter().map(|p| p.data.len()).sum();
    bytes as f64 * 8.0 / (packets.len() as f64 / f64::from(FPS)) / 1000.0
}

/// Luma PSNR of the whole clip (from its mean squared error, as video metrics report it).
fn clip_psnr(recon: &[ReconFrame], frames: &[Yuv]) -> f64 {
    let (mut se, mut n) = (0f64, 0usize);
    for (r, f) in recon.iter().zip(frames) {
        se += r.y.iter().zip(&f.y).map(|(&a, &b)| (f64::from(a) - f64::from(b)).powi(2)).sum::<f64>();
        n += f.y.len();
    }
    10.0 * (255.0 * 255.0 * n as f64 / se.max(1.0)).log10()
}

#[test]
fn second_pass_beats_one_pass_given_more_bits() {
    let frames = clip();
    let (_, _, stats) = encode(config(Pass::First), &frames);
    let (two, two_recon, _) = encode(config(Pass::Second(stats.unwrap())), &frames);
    // One pass at the same target ends up with at least as many bits. (It undershot such a clip by a seventh, and was
    // aimed a third higher, until it spent ahead of the still pictures in its lookahead what they leave unspent.)
    let (one, one_recon, _) = encode(config(Pass::Single), &frames);
    let (one_kbps, two_kbps) = (kbps(&one), kbps(&two));
    let (one_psnr, two_psnr) = (clip_psnr(&one_recon, &frames), clip_psnr(&two_recon, &frames));
    eprintln!("one pass {one_psnr:.2} dB at {one_kbps:.0} kbit/s, two passes {two_psnr:.2} dB at {two_kbps:.0} kbit/s");
    assert!((two_kbps / 1500.0 - 1.0).abs() < 0.05, "two passes: {two_kbps:.0} kbit/s against 1500");
    assert!(one_kbps >= two_kbps, "one pass {one_kbps:.0} kbit/s, two passes {two_kbps:.0}");
    assert!(two_psnr > one_psnr + 0.5, "two passes {two_psnr:.2} dB, one pass {one_psnr:.2} dB");
    // The B-frames are coded coarser than the P frames they are predicted from.
    let mean_qp = |t: FrameType| {
        let q: Vec<f64> = two.iter().filter(|p| p.frame_type == t).map(|p| f64::from(p.qp)).collect();
        q.iter().sum::<f64>() / q.len() as f64
    };
    assert!(mean_qp(FrameType::B) > mean_qp(FrameType::P), "B {:.1}, P {:.1}", mean_qp(FrameType::B), mean_qp(FrameType::P));
}

/// After a second of black, the first pass finds the quantiser of the picture as it does at the start of a clip, so that
/// it measures what the picture costs near the quantiser the second pass codes it at.
#[test]
fn first_pass_finds_the_quantiser_of_a_picture_after_black() {
    let black = || Yuv { w: W, h: H, y: vec![16; W * H], u: vec![128; W * H / 4], v: vec![128; W * H / 4] };
    let frames: Vec<Yuv> = (0..96).map(|t| if t < 24 { black() } else { synth(W, H, t - 24) }).collect();
    let (first, _, stats) = encode(config(Pass::First), &frames);
    let (two, _, _) = encode(config(Pass::Second(stats.unwrap())), &frames);
    let mean_qp = |packets: &[Packet]| packets.iter().filter(|p| p.pts >= 48).map(|p| f64::from(p.qp)).sum::<f64>() / 48.0;
    let (qp1, qp2) = (mean_qp(&first), mean_qp(&two));
    assert!((qp1 - qp2).abs() < 6.0, "from a second after the black: QP {qp1:.1} in the first pass, {qp2:.1} in the second");
    let two = kbps(&two);
    assert!((two / 1500.0 - 1.0).abs() < 0.05, "two passes: {two:.0} kbit/s against 1500");
}

/// The first pass codes the P frames of a GOP (after its first second) at one quantiser, so that its statistics measure
/// what each frame's content costs rather than how its quantiser moved against its reference's.
#[test]
fn first_pass_holds_the_quantiser_within_a_gop() {
    let frames = clip();
    let (packets, _, stats) = encode(config(Pass::First), &frames);
    assert_eq!(stats.map(|s| s.frames.len()), Some(frames.len()));
    let mut by_pts = packets.clone();
    by_pts.sort_by_key(|p| p.pts);
    for gop in by_pts.chunks(24).skip(1) {
        let qps: Vec<u8> = gop.iter().filter(|p| p.frame_type == FrameType::P).map(|p| p.qp).collect();
        assert!(qps.windows(2).all(|w| w[0] == w[1]), "P-frame QPs within a GOP: {qps:?}");
    }
}
