//! Single-pass VBR spreads its bits over the GOP: the opening pictures and the pictures after an IDR
//! get about the share the rest of the stream gets, not the leftovers.

use super::common::synth;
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
