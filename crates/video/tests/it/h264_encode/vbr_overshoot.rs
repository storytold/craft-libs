//! Single-pass VBR must land near its target bitrate even on a short, high-motion clip.

use super::common::{self, Yuv};
use craft_video::h264::*;
use std::io::Read;
use std::process::{Command, Stdio};

/// Encode two seconds of a zooming fractal at 1080p, streaming the frames from ffmpeg into the encoder, and return
/// the resulting bitrate; `None` when there is no ffmpeg.
fn encode_clip(fps: usize) -> Option<f64> {
    let (w, h) = (1920usize, 1080usize);
    let ffmpeg = common::ffmpeg()?;
    let mut child = Command::new(ffmpeg)
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg(format!("mandelbrot=size={w}x{h}:rate={fps}"))
        .args(["-frames:v", &(2 * fps).to_string(), "-f", "rawvideo", "-pix_fmt", "yuv420p", "-"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("start ffmpeg");
    let mut stdout = child.stdout.take().expect("ffmpeg stdout");
    // the export defaults: High, Balanced, VBR 20 Mbit/s with a 30 Mbit/s peak, two B-frames, a slice per four MB rows
    let mut c = EncoderConfig::new(w as u32, h as u32, fps as u32, 1);
    c.profile = Profile::High;
    c.preset = Preset::Balanced;
    c.bframes = 2;
    c.slices = 17;
    c.rate = RateControl::Vbr { target_kbps: 20_000, max_kbps: 30_000 };
    let mut enc = Encoder::new(c).unwrap();
    let mut buf = vec![0u8; w * h * 3 / 2];
    let (mut bytes, mut n) = (0usize, 0usize);
    while stdout.read_exact(&mut buf).is_ok() {
        let f = Yuv { w, h, y: buf[..w * h].to_vec(), u: buf[w * h..w * h * 5 / 4].to_vec(), v: buf[w * h * 5 / 4..].to_vec() };
        bytes += enc.encode(&f.frame(), n as i64).unwrap().iter().map(|p| p.data.len()).sum::<usize>();
        n += 1;
    }
    let status = child.wait().expect("wait for ffmpeg");
    assert!(status.success(), "ffmpeg exited with {status}");
    assert_eq!(n, 2 * fps, "ffmpeg produced {n} frames");
    bytes += enc.flush().iter().map(|p| p.data.len()).sum::<usize>();
    Some(bytes as f64 * 8.0 / (n as f64 / fps as f64) / 1000.0)
}

#[test]
fn default_vbr_lands_near_its_target_on_a_short_high_motion_clip() {
    for fps in [30usize, 60] {
        let Some(kbps) = encode_clip(fps) else { return };
        // +9.8% (30 fps) and +13.5% (60 fps) before the rate controller's correction horizon was shortened
        assert!((kbps / 20_000.0 - 1.0).abs() <= 0.06, "{fps} fps: {kbps:.0} kbit/s against a 20000 kbit/s target");
    }
}

/// Noisy blocks whose detail changes from frame to frame, so each frame costs a different number of bits.
fn busy_frame(w: usize, h: usize, i: usize) -> Yuv {
    let detail = 1 + (i * 7) % 5;
    let px = |x: usize, y: usize| ((x * 31 + y * 17 + i * 13) ^ (x * y / detail)) as u8;
    let y: Vec<u8> = (0..w * h).map(|k| px(k % w, k / w)).collect();
    Yuv { w, h, y, u: vec![128; w * h / 4], v: vec![128; w * h / 4] }
}

#[test]
fn one_fps_vbr_does_not_swing_the_qp_from_frame_to_frame() {
    let (w, h) = (320usize, 240usize);
    let mut c = EncoderConfig::new(w as u32, h as u32, 1, 1);
    c.bframes = 0;
    c.rate = RateControl::Vbr { target_kbps: 400, max_kbps: 600 };
    let mut enc = Encoder::new(c).unwrap();
    let mut qps = Vec::new();
    for i in 0..24 {
        let f = busy_frame(w, h, i);
        qps.extend(enc.encode(&f.frame(), i as i64).unwrap().iter().map(|p| i32::from(p.qp)));
    }
    qps.extend(enc.flush().iter().map(|p| i32::from(p.qp)));
    assert_eq!(qps.len(), 24);
    let swing = qps.windows(2).skip(1).map(|p| (p[1] - p[0]).abs()).max().unwrap_or(0);
    assert!(swing <= 4, "QP swings by {swing} between frames: {qps:?}");
}

/// Encode `black` frames of empty picture and `busy` of busy picture, and check that the busy part keeps to the
/// maximum rate and the `buffer_kbits` buffer.
fn keeps_to_its_maximum_after_empty_picture(rate: RateControl, max_kbps: u32, buffer_kbits: u32) {
    let (w, h, fps) = (320usize, 240usize, 24usize);
    let (black, busy) = (20 * fps, 10 * fps);
    let mut c = EncoderConfig::new(w as u32, h as u32, fps as u32, 1);
    c.rate = rate;
    let mut enc = Encoder::new(c).unwrap();
    let mut packets = Vec::new();
    for i in 0..black + busy {
        let f = if i < black { Yuv { w, h, y: vec![16; w * h], u: vec![128; w * h / 4], v: vec![128; w * h / 4] } } else { busy_frame(w, h, i) };
        packets.extend(enc.encode(&f.frame(), i as i64).unwrap());
    }
    packets.extend(enc.flush());
    assert_eq!(packets.len(), black + busy);
    // The buffer fills and empties in decoding order, the order the packets come in, so the busy part is counted from
    // the first packet that shows a busy picture, whatever is displayed before the packets after it.
    let first_busy = packets.iter().position(|p| p.pts >= black as i64).expect("a busy picture was coded");
    let busy_packets = packets.iter().filter(|p| p.pts >= black as i64).count();
    assert_eq!(busy_packets, busy, "{busy_packets} packets show a busy picture");
    // A decoder buffer starts full, so up to any frame the busy part may have spent the buffer plus the maximum rate
    // for the time passed, and no more.
    let max_bits_per_frame = f64::from(max_kbps) * 1000.0 / fps as f64;
    let buffer = f64::from(buffer_kbits) * 1000.0;
    let mut spent = 0.0;
    for (n, p) in packets[first_busy..].iter().enumerate() {
        spent += p.data.len() as f64 * 8.0;
        let allowed = buffer + max_bits_per_frame * (n + 1) as f64;
        assert!(spent <= allowed, "{:.0} kbit in the first {} busy packets, {:.0} kbit allowed", spent / 1000.0, n + 1, allowed / 1000.0);
    }
    // The first busy keyframe is coded at the lowest QP of the busy part, and the P and B frames of the quarter second
    // after it share what is left of the buffer at a higher one, not at the same QP that leaves the buffer to
    // the frames after them.
    let key = packets[first_busy..].iter().position(|p| p.keyframe).expect("a busy keyframe") + first_busy;
    let key_qp = packets[key].qp;
    for p in packets[key + 1..].iter().take(fps / 4) {
        assert!(p.qp > key_qp, "a {:?} frame at QP {} after the busy keyframe at QP {key_qp}", p.frame_type, p.qp);
    }
}

#[test]
fn vbr_keeps_to_its_maximum_after_a_stretch_of_empty_picture() {
    // Twenty seconds of black leave the average far under the target. The busy picture after it wants more bits than
    // the maximum allows at any QP the average would pick, so only the VBV limit holds the rate. The encoder sizes
    // its VBV to two seconds at the maximum rate.
    keeps_to_its_maximum_after_empty_picture(RateControl::Vbr { target_kbps: 2400, max_kbps: 3000 }, 3000, 6000);
}

#[test]
fn cbr_keeps_to_its_rate_after_a_stretch_of_empty_picture() {
    // The same, for CBR: its maximum is its rate and its VBV holds one second.
    keeps_to_its_maximum_after_empty_picture(RateControl::Cbr { kbps: 2400 }, 2400, 2400);
}
