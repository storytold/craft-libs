//! Hand-written streams for the tools that ffmpeg decodes but does not encode: global motion,
//! uncoded VOPs and mislabelled video packets. All are 48×32 (3×2 macroblocks) at 25 ticks a second.

use craft_media::bitstream::BitWriter;
use craft_video::mpeg4::{Decoder, Encoder, EncoderConfig, Picture, RateControl, YuvFrame};

const W: usize = 48;
const H: usize = 32;
const MBS: usize = 6;

/// Closes a unit with the `next_start_code` stuffing: a zero, then ones to the byte boundary.
fn unit(code: u8, mut w: BitWriter, bits: usize) -> Vec<u8> {
    w.write_bit(false);
    for _ in 0..(8 - (bits + 1) % 8) % 8 {
        w.write_bit(true);
    }
    [&[0, 0, 1, code][..], &w.finish()].concat()
}

/// Writes `(value, bit count)` fields and closes the unit.
fn fields(code: u8, f: &[(u32, u32)]) -> Vec<u8> {
    let mut w = BitWriter::new();
    let mut bits = 0;
    for &(v, n) in f {
        w.write_bits(v, n);
        bits += n as usize;
    }
    unit(code, w, bits)
}

struct Layer {
    /// Warping accuracy of a one-point global motion layer.
    gmc: Option<u32>,
    quarter_sample: bool,
    resync: bool,
}

fn layer(l: &Layer) -> Vec<u8> {
    let mut f = vec![(0, 1), (17, 8), (1, 1), (5, 4), (1, 3), (1, 4)]; // object layer version 5, square pixels
    f.extend([(1, 1), (1, 2), (0, 1), (0, 1)]); // 4:2:0, reordering allowed, no VBV
    f.extend([(0, 2), (1, 1), (25, 16), (1, 1), (0, 1)]);
    f.extend([(1, 1), (W as u32, 13), (1, 1), (H as u32, 13), (1, 1), (0, 1), (1, 1)]);
    match l.gmc {
        None => f.push((0, 2)),
        Some(accuracy) => f.extend([(2, 2), (1, 6), (accuracy, 2), (0, 1)]),
    }
    f.extend([(0, 1), (0, 1), (u32::from(l.quarter_sample), 1), (1, 1), (u32::from(!l.resync), 1)]);
    f.extend([(0, 1), (0, 1), (0, 1), (0, 1)]);
    fields(0x20, &f)
}

/// The fields every VOP header starts with. `seconds` is `modulo_time_base`.
fn vop_start(kind: u32, seconds: u32, tick: u32, coded: bool) -> Vec<(u32, u32)> {
    let mut f = vec![(kind, 2)];
    f.extend((0..seconds).map(|_| (1, 1)));
    f.extend([(0, 1), (1, 1), (tick, 5), (1, 1), (u32::from(coded), 1)]);
    f
}

/// A sprite trajectory component (`dmv_length`, `dmv_code`, marker).
fn duv(v: i32) -> Vec<(u32, u32)> {
    let size = 32 - v.unsigned_abs().leading_zeros();
    let prefix = match size {
        0 => return vec![(0, 2)],
        1..=5 => (size + 1, 3),
        n => ((1 << (n - 2)) - 2, n - 2),
    };
    let code = if v > 0 { v } else { v + (1 << size) - 1 };
    vec![prefix, (code as u32, size), (1, 1)]
}

/// An S-VOP whose macroblocks are all skipped, so that each is the global motion prediction.
fn global_vop(tick: u32, mv: (i32, i32)) -> Vec<u8> {
    let mut f = vop_start(3, 0, tick, true);
    f.extend([(0, 1), (0, 3)]);
    f.extend(duv(mv.0));
    f.extend(duv(mv.1));
    f.extend([(4, 5), (1, 3)]);
    f.extend([(1, 1); MBS]);
    fields(0xB6, &f)
}

fn skipped_p_vop(seconds: u32, tick: u32) -> Vec<u8> {
    let mut f = vop_start(1, seconds, tick, true);
    f.extend([(0, 1), (0, 3), (4, 5), (1, 3)]);
    f.extend([(1, 1); MBS]);
    fields(0xB6, &f)
}

/// A P-VOP that moves the whole picture: the first macroblock codes the vector (2, 2), and the
/// others code no difference from their neighbours.
fn moving_p_vop(seconds: u32, tick: u32) -> Vec<u8> {
    let mut f = vop_start(1, seconds, tick, true);
    f.extend([(0, 1), (0, 3), (4, 5), (1, 3)]);
    for mb in 0..MBS {
        f.extend([(0, 1), (1, 1), (0b11, 2)]); // coded, inter without coefficients
        f.extend(if mb == 0 { [(0b0010, 4), (0b0010, 4)] } else { [(1, 1), (1, 1)] });
    }
    fields(0xB6, &f)
}

/// A B-VOP in which every macroblock is direct with no vector difference and no coefficients.
fn direct_b_vop(seconds: u32, tick: u32) -> Vec<u8> {
    let mut f = vop_start(2, seconds, tick, true);
    f.extend([(0, 3), (4, 5), (1, 3), (1, 3)]);
    f.extend([(1, 1); MBS]);
    fields(0xB6, &f)
}

/// A textured I-VOP, without the headers of its own layer.
fn intra_vop() -> Vec<u8> {
    let mut cfg = EncoderConfig::new(W as u32, H as u32, 25, 1);
    cfg.rate = RateControl::Quant(2);
    cfg.headers_in_band = false;
    let y: Vec<u8> = (0..W * H).map(|i| (40 + (i % W * 37 + i / W * 59 + (i % W) * (i / W) * 3) % 170) as u8).collect();
    let u: Vec<u8> = (0..W * H / 4).map(|i| (60 + (i * 29) % 130) as u8).collect();
    let v: Vec<u8> = (0..W * H / 4).map(|i| (50 + (i * 43) % 150) as u8).collect();
    let frame = YuvFrame { y: &y, u: &u, v: &v, y_stride: W, uv_stride: W / 2 };
    Encoder::new(cfg).expect("encoder").encode(&frame).expect("I-VOP").data
}

fn decode_all(units: &[Vec<u8>]) -> Vec<Picture> {
    let mut dec = Decoder::new();
    let mut out = Vec::new();
    let mut packet = Vec::new();
    for (i, u) in units.iter().enumerate() {
        packet.extend_from_slice(u);
        if u[3] == 0xB6 {
            out.extend(dec.decode(&packet, i as i64).expect("decode"));
            packet.clear();
        }
    }
    out.extend(dec.flush());
    out
}

#[test]
fn global_motion_is_in_half_samples_at_every_accuracy() {
    let i = intra_vop();
    for quarter_sample in [false, true] {
        for accuracy in 0..4 {
            let l = layer(&Layer { gmc: Some(accuracy), quarter_sample, resync: false });
            let at = format!("accuracy {accuracy}, quarter_sample {quarter_sample}");

            // (8, -4) half samples: 4 right, 2 up in luma; 2 and 1 in chroma.
            let pics = decode_all(&[l.clone(), i.clone(), global_vop(1, (8, -4))]);
            let (src, got) = (&pics[0], &pics[1]);
            let shifted = |p: &[u8], w: usize, h: usize, dx: usize, dy: usize| -> Vec<u8> {
                (0..w * h).map(|k| p[(k / w).saturating_sub(dy) * w + (k % w + dx).min(w - 1)]).collect()
            };
            assert_eq!(got.y, shifted(&src.y, W, H, 4, 2), "luma, {at}");
            assert_eq!(got.u, shifted(&src.u, W / 2, H / 2, 2, 1), "chroma, {at}");

            // One half sample right: the bilinear average, not the quarter-sample filter.
            let pics = decode_all(&[l, i.clone(), global_vop(1, (1, 0))]);
            let src = &pics[0].y;
            let half: Vec<u8> =
                (0..W * H).map(|k| (u16::from(src[k]) + u16::from(src[k / W * W + (k % W + 1).min(W - 1)])).div_ceil(2) as u8).collect();
            assert_eq!(pics[1].y, half, "half sample, {at}");
        }
    }
}

#[test]
fn b_vop_omits_macroblocks_skipped_in_a_p_vop_of_a_global_motion_layer() {
    let l = layer(&Layer { gmc: Some(0), quarter_sample: false, resync: false });
    // The B-VOP carries no macroblock data at all: each one is implied by the skipped P-VOP.
    let mut b = vop_start(2, 0, 1, true);
    b.extend([(0, 3), (4, 5), (1, 3), (1, 3)]);
    let pics = decode_all(&[l, intra_vop(), skipped_p_vop(0, 2), fields(0xB6, &b)]);
    assert_eq!(pics.len(), 3);
    assert_eq!(pics[1].y, pics[0].y);
}

#[test]
fn an_uncoded_vop_moves_the_time_base() {
    let l = || layer(&Layer { gmc: None, quarter_sample: false, resync: false });
    let uncoded = fields(0xB6, &vop_start(1, 1, 0, false));
    // The same P- and B-VOP times, reached directly and through an uncoded VOP in between.
    let plain = decode_all(&[l(), intra_vop(), moving_p_vop(1, 10), direct_b_vop(1, 5)]);
    let through = decode_all(&[l(), intra_vop(), uncoded, moving_p_vop(0, 10), direct_b_vop(0, 5)]);
    assert_ne!(plain[1].y, plain[0].y, "the B-VOP moves");
    assert_eq!((plain.len(), through.len()), (3, 4));
    assert_eq!(through[2].y, plain[1].y);
}

#[test]
fn a_video_packet_at_the_wrong_macroblock_is_an_error() {
    let packet = |macroblock: u32| {
        let mut f = vop_start(1, 0, 1, true);
        f.extend([(0, 1), (0, 3), (4, 5), (1, 3), (1, 1), (1, 1)]);
        let bits: u32 = f.iter().map(|&(_, n)| n).sum();
        let stuffing = 8 - bits % 8;
        f.push(((1 << (stuffing - 1)) - 1, stuffing));
        f.extend([(1, 17), (macroblock, 3), (4, 5), (0, 1)]);
        f.extend([(1, 1); MBS - 2]);
        fields(0xB6, &f)
    };
    let mut dec = Decoder::new();
    let start = [layer(&Layer { gmc: None, quarter_sample: false, resync: true }), intra_vop()].concat();
    dec.decode(&start, 0).expect("I-VOP");
    dec.decode(&packet(2), 1).expect("packet in place");
    let err = dec.decode(&packet(4), 2).expect_err("macroblocks 2 and 3 are missing");
    assert!(err.to_string().contains("macroblock 4"), "{err}");
}

#[test]
fn a_p_vop_without_a_reference_is_an_error() {
    let mut dec = Decoder::new();
    let packet = [layer(&Layer { gmc: None, quarter_sample: false, resync: false }), skipped_p_vop(0, 1)].concat();
    assert!(dec.decode(&packet, 0).is_err());
}

#[test]
fn an_uncoded_vop_without_a_reference_shows_no_picture() {
    let l = || layer(&Layer { gmc: None, quarter_sample: false, resync: false });
    let coded = [intra_vop(), moving_p_vop(0, 10), direct_b_vop(0, 5)];
    let plain = decode_all(&[&[l()], &coded[..]].concat());
    for kind in [0, 1, 2] {
        let uncoded = fields(0xB6, &vop_start(kind, 1, 0, false));
        let mut dec = Decoder::new();
        assert!(dec.decode(&[l(), uncoded.clone()].concat(), 0).expect("start of stream").is_empty(), "coding type {kind}");
        assert!(dec.flush().is_empty());

        // The pictures after it are those of a stream that starts with them.
        let late = decode_all(&[&[l(), uncoded.clone()], &coded[..]].concat());
        let samples = |p: &[Picture]| p.iter().map(|p| (p.y.clone(), p.u.clone(), p.v.clone())).collect::<Vec<_>>();
        assert!(samples(&late) == samples(&plain), "coding type {kind}");

        // With a picture to repeat it is shown; after a reset there is none again.
        dec.decode(&intra_vop(), 1).expect("I-VOP");
        assert!(!dec.decode(&uncoded, 2).expect("repeat").is_empty());
        dec.reset();
        assert!(dec.decode(&uncoded, 3).expect("after reset").is_empty(), "coding type {kind}");
    }
}
