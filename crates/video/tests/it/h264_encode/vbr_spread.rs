//! Single-pass VBR spreads its bits over the GOP: the opening pictures and the pictures after an IDR
//! get about the share the rest of the stream gets, not the leftovers.

use super::common::{Yuv, synth};
use craft_video::h264::*;

/// One coded picture in display order: its type, its size in bytes and its luma PSNR.
struct Pic {
    frame_type: FrameType,
    bytes: usize,
    psnr: f64,
}

fn luma_psnr(a: &[u8], b: &[u8]) -> f64 {
    let se: u64 = a.iter().zip(b).map(|(&x, &y)| u64::from(x.abs_diff(y)).pow(2)).sum();
    let mse = se as f64 / a.len() as f64;
    if mse == 0.0 { 99.0 } else { 10.0 * (255.0 * 255.0 / mse).log10() }
}

/// Three seconds of [`synth`] at 640x360 and 24 fps, one-pass VBR with an IDR every second and two B-frames.
fn encode() -> Vec<Pic> {
    let (w, h, n) = (640usize, 360usize, 72usize);
    let mut c = EncoderConfig::new(w as u32, h as u32, 24, 1);
    c.rate = RateControl::Vbr { target_kbps: 1200, max_kbps: 1800 };
    c.keyint = 24;
    c.bframes = 2;
    c.slices = 1;
    let mut enc = Encoder::new(c).unwrap();
    enc.set_recon_capture(true);
    let frames: Vec<_> = (0..n).map(|t| synth(w, h, t)).collect();
    let mut packets = Vec::new();
    for (t, f) in frames.iter().enumerate() {
        packets.extend(enc.encode(&f.frame(), t as i64).unwrap());
    }
    packets.extend(enc.flush());
    let recon = enc.take_recon();
    assert_eq!((packets.len(), recon.len()), (n, n));
    (0..n)
        .map(|t| {
            let p = packets.iter().find(|p| p.pts == t as i64).unwrap();
            let r = recon.iter().find(|r| r.pts == t as i64).unwrap();
            Pic { frame_type: p.frame_type, bytes: p.data.len(), psnr: luma_psnr(&r.y, &frames[t].y) }
        })
        .collect()
}

fn mean_psnr(pics: &[Pic]) -> f64 {
    pics.iter().map(|p| p.psnr).sum::<f64>() / pics.len() as f64
}

#[test]
fn one_pass_vbr_does_not_starve_the_opening_or_the_pictures_after_an_idr() {
    let pics = encode();
    let idrs: Vec<usize> = (0..pics.len()).filter(|&i| pics[i].frame_type == FrameType::Idr).collect();
    assert_eq!(idrs, [0, 24, 48]);
    let steady = mean_psnr(&pics[24..]);

    // The first IDR is not coded at a fraction of the later ones' size (under a third of it before the fix),
    // and the opening quarter second comes close to the rest of the stream (4.3 dB below it before).
    let later_idr = (pics[24].bytes + pics[48].bytes) as f64 / 2.0;
    assert!(pics[0].bytes as f64 > 0.45 * later_idr, "first IDR {} bytes, later ones {later_idr:.0}", pics[0].bytes);
    let opening = mean_psnr(&pics[..6]);
    assert!(opening > steady - 3.0, "opening {opening:.2} dB, steady {steady:.2} dB");

    // The quarter second after each later IDR is not coded coarser than the one before it to pay for the IDR
    // (2.2 and 2.1 dB lower before the fix).
    for &i in &idrs[1..] {
        let drop = mean_psnr(&pics[i - 6..i]) - mean_psnr(&pics[i + 1..i + 7]);
        assert!(drop < 1.25, "the pictures after the IDR at {i} are {drop:.2} dB below those before it");
    }
}

/// A second of black, then three of [`synth`], at 640x360 and 24 fps with two B-frames, and an IDR only at the
/// start and at the cut: the size of each coded picture in bytes, in display order.
fn encode_after_black(rate: RateControl) -> Vec<usize> {
    let (w, h, black, n) = (640usize, 360usize, 24usize, 96usize);
    let mut c = EncoderConfig::new(w as u32, h as u32, 24, 1);
    c.rate = rate;
    c.keyint = 250;
    c.bframes = 2;
    c.slices = 1;
    let mut enc = Encoder::new(c).unwrap();
    let mut packets = Vec::new();
    for t in 0..n {
        let f = if t < black { Yuv { w, h, y: vec![16; w * h], u: vec![128; w * h / 4], v: vec![128; w * h / 4] } } else { synth(w, h, t - black) };
        packets.extend(enc.encode(&f.frame(), t as i64).unwrap());
    }
    packets.extend(enc.flush());
    packets.sort_by_key(|p| p.pts);
    assert_eq!(packets.len(), n);
    let idrs: Vec<i64> = packets.iter().filter(|p| p.frame_type == FrameType::Idr).map(|p| p.pts).collect();
    assert_eq!(idrs, [0, black as i64]);
    packets.iter().map(|p| p.data.len()).collect()
}

#[test]
fn one_pass_vbr_does_not_spend_seconds_of_bits_on_the_first_picture_after_black() {
    const KBPS: u32 = 200;
    let second = f64::from(KBPS) * 1000.0 / 8.0;
    for rate in [RateControl::Vbr { target_kbps: KBPS, max_kbps: KBPS * 3 / 2 }, RateControl::Cbr { kbps: KBPS }] {
        let bytes = encode_after_black(rate);
        // The black taught the rate model that a picture costs next to nothing: the second after it took 4.8 times
        // its bits before the fix, and the file ended 55 % over its target.
        let opening = bytes[24..48].iter().sum::<usize>() as f64 / second;
        assert!(opening < 2.0, "{rate:?}: the first second after the black takes {opening:.2} seconds' bits");
        let file = bytes.iter().sum::<usize>() as f64 / (4.0 * second);
        assert!(file < 1.1, "{rate:?}: the file is {file:.2} times its target");
    }
}
