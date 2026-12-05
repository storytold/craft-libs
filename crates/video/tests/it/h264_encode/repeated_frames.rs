//! VBR on a picture sequence shown at twice its rate (every picture given twice in a row, as a 29.97 source shown at
//! 59.94): the repeats cost next to nothing, and the unique pictures get the bits they leave, so the stream still comes
//! out near its target.

use super::common::synth;
use craft_video::h264::*;

const W: usize = 640;
const H: usize = 360;

fn config(pass: Pass) -> EncoderConfig {
    let mut c = EncoderConfig::new(W as u32, H as u32, 48, 1);
    c.rate = RateControl::Vbr { target_kbps: 4000, max_kbps: 4800 };
    c.keyint = 48;
    c.bframes = 2;
    c.slices = 2;
    c.threads = 2;
    c.pass = pass;
    c
}

/// Encode four seconds: 96 pictures each shown twice; the bit rate and the first-pass statistics.
fn encode(c: EncoderConfig) -> (f64, Option<PassStats>) {
    let fps = f64::from(c.fps_num) / f64::from(c.fps_den);
    let mut enc = Encoder::new(c).unwrap();
    let mut bytes = 0usize;
    for t in 0..192 {
        let f = synth(W, H, t / 2);
        bytes += enc.encode(&f.frame(), t as i64).unwrap().iter().map(|p| p.data.len()).sum::<usize>();
    }
    bytes += enc.flush().iter().map(|p| p.data.len()).sum::<usize>();
    (bytes as f64 * 8.0 / (192.0 / fps) / 1000.0, enc.pass_stats())
}

#[test]
fn vbr_lands_near_its_target_when_every_picture_is_shown_twice() {
    let (one, _) = encode(config(Pass::Single));
    let (_, stats) = encode(config(Pass::First));
    let (two, _) = encode(config(Pass::Second(stats.unwrap())));
    eprintln!("one pass {one:.0} kbit/s, two passes {two:.0} kbit/s against 4000");
    assert!((one / 4000.0 - 1.0).abs() < 0.06, "one pass: {one:.0} kbit/s against 4000");
    assert!((two / 4000.0 - 1.0).abs() < 0.06, "two passes: {two:.0} kbit/s against 4000");
}
