//! Interlaced output (`EncoderConfig::interlaced`), each picture with a picture timing SEI giving the field order or
//! saying which field it is: every frame a pair of field pictures, the first shown first, or one frame picture, an
//! MBAFF frame (each macroblock pair coded as two frame or two field macroblocks) unless the coding is
//! picture-adaptive only (`InterlacedCoding`). ffmpeg (an external oracle) decodes them with no errors, bit-identical
//! to the encoder's reconstruction, and reports the field order of the stream and of every frame; craft-video's own
//! decoder gives the same pictures, each of the structure it was coded in.

use super::common;

use common::{Yuv, ffmpeg, ffmpeg_decode, ffprobe, out_dir, psnr, synth};
use craft_media::bitstream::{BitReader, annexb_nals, unescape_rbsp};
use craft_video::h264::*;
use std::process::Command;

/// Frames whose two fields are of different moments (the top field from time `2t`, the bottom one from `2t + 1`).
fn woven(w: usize, h: usize, t: usize) -> Yuv {
    weave(synth(w, h, 2 * t), &synth(w, h, 2 * t + 1))
}

/// The frame whose top field is of the picture `top` and whose bottom field is of `bottom`.
fn weave(top: Yuv, bottom: &Yuv) -> Yuv {
    let (w, h, mut frame) = (top.w, top.h, top);
    for row in (1..h).step_by(2) {
        frame.y[row * w..(row + 1) * w].copy_from_slice(&bottom.y[row * w..(row + 1) * w]);
    }
    let cw = w / 2;
    for row in (1..h / 2).step_by(2) {
        frame.u[row * cw..(row + 1) * cw].copy_from_slice(&bottom.u[row * cw..(row + 1) * cw]);
        frame.v[row * cw..(row + 1) * cw].copy_from_slice(&bottom.v[row * cw..(row + 1) * cw]);
    }
    frame
}

/// The part of [`panned`] frame `t` is in: six frames each, the even parts slow and the odd ones fast. (The first
/// frame comes before them, so that the parts begin with the B-frames that go with a P frame.)
fn pan_part(t: usize) -> usize {
    t.saturating_sub(1) / 6
}

/// Frame `t` of a pan over one picture, its fields taken one after the other in `order`: half a sample a field in the
/// slow parts and six in the fast ones. The picture is smooth but for small squares of fine stripes, so that the slow
/// pan combs the squares only and the fast one nearly everything.
fn panned(w: usize, h: usize, t: usize, order: FieldOrder) -> Yuv {
    let field = |f: usize| {
        let at: f32 = (0..f).map(|g| if pan_part(g / 2).is_multiple_of(2) { 0.5 } else { 6.0 }).sum();
        let luma = |i: usize| {
            let (x, y) = ((i % w) as f32 + at, (i / w) as f32);
            let stripes = if x % 176.0 < 32.0 && y % 144.0 < 32.0 { 40.0 * (x * 0.8).sin() } else { 0.0 };
            (128.0 + 30.0 * (x / 11.0).sin() * (y / 9.0).cos() + 20.0 * ((x + y) / 37.0).sin() + stripes) as u8
        };
        let chroma = |k: f32| {
            let c = move |i: usize| 128.0 + 40.0 * (((i % (w / 2)) as f32 + at / 2.0) / k).sin() * ((i / (w / 2)) as f32 / 13.0).cos();
            (0..w * h / 4).map(|i| c(i) as u8).collect()
        };
        Yuv { w, h, y: (0..w * h).map(luma).collect(), u: chroma(9.0), v: chroma(15.0) }
    };
    let (first, second) = (field(2 * t), field(2 * t + 1));
    match order {
        FieldOrder::TopFirst => weave(first, &second),
        FieldOrder::BottomFirst => weave(second, &first),
    }
}

/// The frames of a progressive source, each one moment (shown as an interlaced frame).
fn progressive(w: usize, h: usize, t: usize) -> Yuv {
    synth(w, h, 2 * t)
}

fn run(name: &str, (w, h): (usize, usize), order: FieldOrder, expected_order: &str, coding: InterlacedCoding) {
    run_frames(name, (w, h), order, expected_order, (0..8).map(|t| woven(w, h, t)).collect(), |c| c.interlaced_coding = coding);
}

/// Encode `frames` as interlaced video (29.97 frames a second unless `setup` says otherwise) and check the stream
/// with ffmpeg and ffprobe (where they are installed) and craft-video's decoder. Returns the packets.
fn run_frames(
    name: &str,
    (w, h): (usize, usize),
    order: FieldOrder,
    expected_order: &str,
    frames: Vec<Yuv>,
    setup: impl Fn(&mut EncoderConfig),
) -> Vec<Packet> {
    let mut cfg = EncoderConfig::new(w as u32, h as u32, 30_000, 1001);
    cfg.bframes = 2;
    cfg.keyint = 4;
    cfg.rate = RateControl::Vbr { target_kbps: 8_000, max_kbps: 16_000 };
    cfg.threads = 4;
    cfg.slices = 2;
    cfg.interlaced = Some(order);
    setup(&mut cfg);
    let mut enc = Encoder::new(cfg).unwrap();
    enc.set_recon_capture(true);
    let mut packets = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        packets.extend(enc.encode(&f.frame(), i as i64).unwrap());
    }
    packets.extend(enc.flush());
    let mut recon = enc.take_recon();
    recon.sort_by_key(|r| r.pts);
    assert_eq!(recon.len(), frames.len(), "{name}");
    decoded_by_ffmpeg(name, (w, h), order, expected_order, &packets, &recon);

    // Every picture's timing SEI gives the field order of a frame picture or says which field a field picture is.
    let mut frame_num_bits = 0;
    for p in &packets {
        let pics = pictures(&p.data, &mut frame_num_bits);
        let structs: Vec<u8> = pics.iter().map(|q| q.pic_struct).collect();
        let want = match (pics.len(), order) {
            (1, FieldOrder::TopFirst) => vec![3],
            (1, FieldOrder::BottomFirst) => vec![4],
            (_, FieldOrder::TopFirst) => vec![1, 2],
            (_, FieldOrder::BottomFirst) => vec![2, 1],
        };
        assert_eq!(structs, want, "{name}: pts {} pic_struct", p.pts);
    }

    // craft-video's decoder gives the same pictures.
    #[cfg(feature = "h264-decode")]
    decoded_by_craft_video(name, (w, h), &packets, &recon);
    packets
}

/// ffmpeg decodes the stream with no errors to the reconstruction, and ffprobe reads it as interlaced in the field
/// order given. Skipped, with a message, where they are not installed.
fn decoded_by_ffmpeg(name: &str, (w, h): (usize, usize), order: FieldOrder, expected_order: &str, packets: &[Packet], recon: &[ReconFrame]) {
    let (Some(_), Some(ffprobe)) = (ffmpeg(), ffprobe()) else { return };
    let stream: Vec<u8> = packets.iter().flat_map(|p| p.data.iter().copied()).collect();

    // ffmpeg: no errors, every frame as reconstructed.
    let path = out_dir("interlaced").join(format!("{name}.h264"));
    std::fs::write(&path, &stream).unwrap();
    let (err, decoded) = ffmpeg_decode(&path);
    assert!(err.trim().is_empty(), "{name}: ffmpeg reported errors: {err}");
    let size = w * h * 3 / 2;
    assert_eq!(decoded.len(), recon.len() * size, "{name}: decoded frame count");
    for (i, r) in recon.iter().enumerate() {
        let d = &decoded[i * size..(i + 1) * size];
        assert!(d[..w * h] == r.y[..], "{name}: frame {i} luma differs from the reconstruction");
        assert!(d[w * h..w * h * 5 / 4] == r.u[..] && d[w * h * 5 / 4..] == r.v[..], "{name}: frame {i} chroma");
    }

    // ffprobe reads the stream as interlaced, in the field order given.
    let probe = Command::new(&ffprobe)
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height,field_order"])
        .args(["-of", "csv=p=0"])
        .arg(&path)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&probe.stdout);
    assert_eq!(text.trim().trim_end_matches(','), format!("{w},{h},{expected_order}"), "{name}");
    // ... and every frame as interlaced, the top field first or not as configured.
    let probe = Command::new(ffprobe)
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "frame=interlaced_frame,top_field_first"])
        .args(["-of", "csv=p=0"])
        .arg(&path)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&probe.stdout);
    let flags: Vec<&str> = text.lines().map(|l| l.trim().trim_end_matches(',')).collect();
    let tff = u8::from(order == FieldOrder::TopFirst);
    assert_eq!(flags, vec![format!("1,{tff}"); recon.len()], "{name}: interlaced_frame,top_field_first of each frame");
}

#[cfg(feature = "h264-decode")]
fn decoded_by_craft_video(name: &str, (w, h): (usize, usize), packets: &[Packet], recon: &[ReconFrame]) {
    let mut decoder = craft_video::h264::decode::Decoder::new();
    let mut decoded = Vec::new();
    for p in packets {
        decoded.extend(decoder.decode(&p.data, p.pts).unwrap());
    }
    decoded.extend(decoder.flush());
    assert_eq!(decoded.len(), recon.len(), "{name}");
    let mut by_pts: Vec<_> = decoded.iter().collect();
    by_pts.sort_by_key(|p| p.pts);
    let mut frame_num_bits = 0;
    let mut coded: Vec<(i64, usize)> = packets.iter().map(|p| (p.pts, pictures(&p.data, &mut frame_num_bits).len())).collect();
    coded.sort_unstable();
    let cw = w / 2;
    for (i, ((p, r), (_, n))) in by_pts.iter().zip(recon).zip(coded).enumerate() {
        use craft_video::h264::decode::PictureStructure;
        assert_eq!((p.width as usize, p.height as usize), (w, h));
        let structure = if n == 2 { PictureStructure::FieldPair } else { PictureStructure::Frame };
        assert_eq!(p.structure, structure, "{name}: frame {i}");
        for row in 0..h {
            assert!(p.y[row * p.y_stride..row * p.y_stride + w] == r.y[row * w..(row + 1) * w], "{name}: frame {i} row {row}");
        }
        for row in 0..h / 2 {
            let o = row * p.uv_stride;
            assert!(
                p.u[o..o + cw] == r.u[row * cw..(row + 1) * cw] && p.v[o..o + cw] == r.v[row * cw..(row + 1) * cw],
                "{name}: frame {i} chroma row {row}"
            );
        }
    }
}

/// One coded picture as its first slice header and its picture timing SEI give it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pic {
    nal_unit_type: u8,
    /// slice_type % 5: 0 P, 1 B, 2 I.
    slice_type: u32,
    field: bool,
    bottom: bool,
    frame_num: u32,
    pic_struct: u8,
}

/// The coded pictures of a run of access units. `frame_num_bits` is the frame_num length of the last SPS seen.
fn pictures(stream: &[u8], frame_num_bits: &mut u32) -> Vec<Pic> {
    let mut out = Vec::new();
    let mut pic_struct = 0;
    for nal in annexb_nals(stream) {
        let rbsp = unescape_rbsp(&nal[1..]);
        let mut r = BitReader::new(&rbsp);
        match nal[0] & 0x1f {
            7 => {
                let profile = r.read_bits(8).unwrap();
                r.read_bits(16).unwrap(); // constraint flags, level_idc
                r.read_ue().unwrap(); // seq_parameter_set_id
                if matches!(profile, 100 | 110 | 122 | 244) {
                    r.read_ue().unwrap(); // chroma_format_idc 1 (4:2:0)
                    r.read_ue().unwrap();
                    r.read_ue().unwrap();
                    r.read_bits(2).unwrap(); // no transform bypass, no scaling matrices
                }
                *frame_num_bits = r.read_ue().unwrap() + 4;
            }
            // a picture timing SEI (payloadType 1): pic_struct is the first 4 bits of the payload
            6 if rbsp.first() == Some(&1) => pic_struct = rbsp[2] >> 4,
            t @ (1 | 5) => {
                if r.read_ue().unwrap() != 0 {
                    continue; // not the picture's first slice
                }
                let slice_type = r.read_ue().unwrap() % 5;
                r.read_ue().unwrap(); // pic_parameter_set_id
                let frame_num = r.read_bits(*frame_num_bits).unwrap();
                let field = r.read_flag().unwrap();
                let bottom = field && r.read_flag().unwrap();
                out.push(Pic { nal_unit_type: t, slice_type, field, bottom, frame_num, pic_struct });
            }
            _ => {}
        }
    }
    out
}

/// Every packet holds one frame as two field pictures that share its frame_num, the first shown first; an IDR frame
/// is an IDR I field and a P field predicted from it, and IDR frames come every `keyint` frames.
fn check_field_pairs(order: FieldOrder) {
    let (w, h) = (320, 256);
    let mut cfg = EncoderConfig::new(w as u32, h as u32, 30_000, 1001);
    cfg.bframes = 2;
    cfg.keyint = 5;
    cfg.scenecut = false;
    cfg.rate = RateControl::Qp(30);
    cfg.slices = 2;
    cfg.interlaced = Some(order);
    cfg.interlaced_coding = InterlacedCoding::PictureAdaptive;
    let mut enc = Encoder::new(cfg).unwrap();
    let mut packets = Vec::new();
    for t in 0..12 {
        packets.extend(enc.encode(&woven(w, h, t).frame(), t as i64).unwrap());
    }
    packets.extend(enc.flush());
    assert_eq!(packets.len(), 12);
    let first_bottom = order == FieldOrder::BottomFirst;
    let mut frame_num_bits = 0;
    for p in &packets {
        let pics = pictures(&p.data, &mut frame_num_bits);
        assert_eq!(pics.len(), 2, "pts {}: two pictures per packet", p.pts);
        let [(t1, s1, f1, b1, n1), (t2, s2, f2, b2, n2)] =
            [pics[0], pics[1]].map(|q| (q.nal_unit_type, q.slice_type, q.field, q.bottom, q.frame_num));
        assert!(f1 && f2, "pts {}: field pictures", p.pts);
        assert_eq!((b1, b2), (first_bottom, !first_bottom), "pts {}: the first shown field first", p.pts);
        assert_eq!(n1, n2, "pts {}: both fields share the frame_num", p.pts);
        assert_eq!(p.keyframe, p.pts % 5 == 0, "pts {}: an IDR frame every keyint frames", p.pts);
        if p.keyframe {
            // I = 2, P = 0
            assert_eq!([(t1, s1), (t2, s2)], [(5, 2), (1, 0)], "pts {}: an IDR field and a P field", p.pts);
        } else {
            assert_eq!((t1, t2, s1), (1, 1, s2), "pts {}: both fields of the frame's type", p.pts);
        }
    }
}

#[test]
fn top_first_frames_are_two_field_pictures_top_first() {
    check_field_pairs(FieldOrder::TopFirst);
}

#[test]
fn bottom_first_frames_are_two_field_pictures_bottom_first() {
    check_field_pairs(FieldOrder::BottomFirst);
}

/// Frames whose two fields show different moments cost fewer bits coded as field pairs, or as MBAFF frames, than as
/// progressive frames, at the same quantiser and no worse quality.
#[test]
fn moving_interlaced_frames_cost_fewer_bits_as_field_pairs_or_mbaff_frames() {
    let (w, h) = (352, 288);
    let frames: Vec<Yuv> = (0..8).map(|t| woven(w, h, t)).collect();
    let encode = |interlaced: Option<(FieldOrder, InterlacedCoding)>| {
        let mut cfg = EncoderConfig::new(w as u32, h as u32, 30_000, 1001);
        cfg.rate = RateControl::Qp(28);
        cfg.keyint = 8;
        cfg.scenecut = false;
        cfg.interlaced = interlaced.map(|i| i.0);
        if let Some((_, coding)) = interlaced {
            cfg.interlaced_coding = coding;
        }
        let mut enc = Encoder::new(cfg).unwrap();
        enc.set_recon_capture(true);
        let mut bytes = 0;
        for (t, f) in frames.iter().enumerate() {
            bytes += enc.encode(&f.frame(), t as i64).unwrap().iter().map(|p| p.data.len()).sum::<usize>();
        }
        bytes += enc.flush().iter().map(|p| p.data.len()).sum::<usize>();
        let mut recon = enc.take_recon();
        recon.sort_by_key(|r| r.pts);
        let y: Vec<u8> = recon.iter().flat_map(|r| r.y.iter().copied()).collect();
        let src: Vec<u8> = frames.iter().flat_map(|f| f.y.iter().copied()).collect();
        (bytes, psnr(&y, &src))
    };
    let (frame_bytes, frame_psnr) = encode(None);
    for (coding, what) in [(InterlacedCoding::PictureAdaptive, "field pairs"), (InterlacedCoding::MacroblockAdaptive, "MBAFF frames")] {
        let (bytes, psnr) = encode(Some((FieldOrder::TopFirst, coding)));
        assert!(bytes * 10 < frame_bytes * 9, "{what} {bytes} bytes, frames {frame_bytes} bytes");
        assert!(psnr > frame_psnr - 0.2, "{what} {psnr:.2} dB, frames {frame_psnr:.2} dB");
    }
}

/// The number of frames of `packets` coded as frame pictures and as field pairs.
fn structures(packets: &[Packet]) -> (usize, usize) {
    let mut frame_num_bits = 0;
    let counts: Vec<usize> = packets.iter().map(|p| pictures(&p.data, &mut frame_num_bits).len()).collect();
    (counts.iter().filter(|&&n| n == 1).count(), counts.iter().filter(|&&n| n == 2).count())
}

/// Progressive footage in an interlaced stream (film or slides on a 1080i disc): the fields of a frame show one
/// moment, so every frame is one frame picture, picture-adaptive or MBAFF.
fn check_progressive(order: FieldOrder, expected_order: &str) {
    let (w, h) = (352, 288);
    for (coding, what) in [
        (InterlacedCoding::PictureAdaptive, "paff"),
        (InterlacedCoding::MacroblockAdaptive, "mbaff"),
        (InterlacedCoding::PictureAndMacroblockAdaptive, "paff_mbaff"),
    ] {
        let frames = (0..9).map(|t| progressive(w, h, t)).collect();
        let packets =
            run_frames(&format!("progressive_{what}_{expected_order}"), (w, h), order, expected_order, frames, |c| c.interlaced_coding = coding);
        assert_eq!(structures(&packets), (9, 0), "{what}: frame pictures, field pairs");
    }
}

#[test]
fn progressive_frames_in_a_top_first_stream_are_frame_pictures() {
    check_progressive(FieldOrder::TopFirst, "tt");
}

#[test]
fn progressive_frames_in_a_bottom_first_stream_are_frame_pictures() {
    check_progressive(FieldOrder::BottomFirst, "bb");
}

/// A stream that switches between progressive and moving interlaced footage mixes frame pictures (MBAFF frames by
/// default) and field pairs, each referring to pictures of the other kind, and decodes bit-identically in ffmpeg and
/// craft-video's decoder.
#[test]
fn a_stream_switching_between_progressive_and_interlaced_footage_mixes_frames_and_field_pairs() {
    let (w, h) = (352, 288);
    for (order, expected_order) in [(FieldOrder::TopFirst, "tt"), (FieldOrder::BottomFirst, "bb")] {
        for (coding, what) in [(InterlacedCoding::PictureAdaptive, "paff"), (InterlacedCoding::PictureAndMacroblockAdaptive, "paff_mbaff")] {
            let frames = (0..24).map(|t| if (t / 6) % 2 == 0 { progressive(w, h, t) } else { woven(w, h, t) }).collect();
            let packets = run_frames(&format!("mixed_{what}_{expected_order}"), (w, h), order, expected_order, frames, |c| {
                c.interlaced_coding = coding;
            });
            let (frame_pictures, field_pairs) = structures(&packets);
            assert!(frame_pictures >= 6 && field_pairs >= 6, "{what}: {frame_pictures} frame pictures, {field_pairs} field pairs");
        }
    }
}

/// A pan that is slow and fast in turn, with either field first, changes between MBAFF frames (the slow parts) and
/// field pairs (the fast ones) within one GOP, so that the pictures after a change are predicted from pictures of the
/// other kind, and decodes bit-identically to the reconstruction in ffmpeg and craft-video's decoder: the trial of a
/// macroblock pair that is not kept leaves nothing behind.
#[test]
fn a_pan_slow_and_fast_in_turn_changes_between_mbaff_frames_and_field_pairs() {
    let (w, h) = (352, 288);
    for (order, expected_order) in [(FieldOrder::TopFirst, "tt"), (FieldOrder::BottomFirst, "bb")] {
        let frames = (0..25).map(|t| panned(w, h, t, order)).collect();
        let packets = run_frames(&format!("pan_{expected_order}"), (w, h), order, expected_order, frames, |c| {
            (c.keyint, c.scenecut) = (25, false);
            c.rate = RateControl::Crf(24.0);
        });
        assert_eq!(packets.iter().filter(|p| p.keyframe).count(), 1, "{expected_order}: one GOP");
        // field pairs in each part of six frames
        let (mut field_pairs, mut frame_num_bits) = ([0; 4], 0);
        for p in &packets {
            if pictures(&p.data, &mut frame_num_bits).len() == 2 {
                field_pairs[pan_part(p.pts as usize)] += 1;
            }
        }
        let [slow1, fast1, slow2, fast2] = field_pairs;
        assert!(slow1 <= 2 && fast1 >= 4 && slow2 <= 2 && fast2 >= 4, "{expected_order}: {field_pairs:?} field pairs in the parts");
    }
}

/// 576i, the top field first (PAL DV and broadcast).
#[test]
fn interlaced_576_top_field_first() {
    run("576i_tff", (720, 576), FieldOrder::TopFirst, "tt", InterlacedCoding::PictureAdaptive);
    run("576i_tff_mbaff", (720, 576), FieldOrder::TopFirst, "tt", InterlacedCoding::MacroblockAdaptive);
}

/// 1080i, the bottom field first: 1088 coded lines cropped to 1080 in units of 4 lines.
#[test]
fn interlaced_1080_bottom_field_first() {
    run("1080i_bff", (1920, 1080), FieldOrder::BottomFirst, "bb", InterlacedCoding::PictureAdaptive);
    run("1080i_bff_mbaff", (1920, 1080), FieldOrder::BottomFirst, "bb", InterlacedCoding::MacroblockAdaptive);
}

/// 1080i at 25 frames a second, the top field first, and 1440 x 1080 (anamorphic HDV) at 29.97, the bottom field
/// first, with the default coding (field pairs for the moving frames, MBAFF frames for the progressive ones), one
/// slice and four, B references and all.
#[test]
fn mbaff_1080_25_and_1440_29_97() {
    let frames = |w, h| (0..10).map(|t| if t < 5 { woven(w, h, t) } else { progressive(w, h, t) }).collect::<Vec<_>>();
    run_frames("1080i25_tff_mbaff", (1920, 1080), FieldOrder::TopFirst, "tt", frames(1920, 1080), |c| {
        (c.fps_num, c.fps_den, c.slices) = (25, 1, 1);
    });
    run_frames("1440i_bff_mbaff", (1440, 1080), FieldOrder::BottomFirst, "bb", frames(1440, 1080), |c| c.slices = 4);
}

/// Intra-only MBAFF frames (each frame an IDR frame picture of frame and field macroblock pairs).
#[test]
fn intra_only_mbaff_frames() {
    let (w, h) = (352, 288);
    let frames = (0..4).map(|t| if t % 2 == 0 { woven(w, h, t) } else { progressive(w, h, t) }).collect();
    let packets = run_frames("intra_mbaff_tt", (w, h), FieldOrder::TopFirst, "tt", frames, |c| {
        c.intra_only = true;
        c.bframes = 0;
    });
    assert!(packets.iter().all(|p| p.keyframe));
    assert_eq!(structures(&packets), (4, 0), "frame pictures, field pairs");
}

/// The sequence parameter set of an interlaced stream: `frame_mbs_only_flag` 0, and `mb_adaptive_frame_field_flag`
/// 1 with MBAFF (by default), 0 for picture-adaptive coding.
#[test]
fn mbaff_is_signalled_in_the_sequence_parameter_set() {
    let (w, h) = (352, 288);
    for (profile, coding, want) in [
        (Profile::High, None, true),
        (Profile::Main, None, true),
        (Profile::High, Some(InterlacedCoding::MacroblockAdaptive), true),
        (Profile::High, Some(InterlacedCoding::PictureAdaptive), false),
    ] {
        let mut cfg = EncoderConfig::new(w as u32, h as u32, 25, 1);
        cfg.profile = profile;
        cfg.bframes = 0;
        cfg.interlaced = Some(FieldOrder::TopFirst);
        if let Some(coding) = coding {
            cfg.interlaced_coding = coding;
        }
        let mut enc = Encoder::new(cfg).unwrap();
        let mut packets = enc.encode(&synth(w, h, 0).frame(), 0).unwrap();
        packets.extend(enc.flush());
        assert_eq!(
            sps_frame_field_flags(&packets[0].data),
            (false, want),
            "{profile:?} {coding:?}: frame_mbs_only_flag, mb_adaptive_frame_field_flag"
        );
    }
}

/// `frame_mbs_only_flag` and `mb_adaptive_frame_field_flag` of the first sequence parameter set of `stream`.
fn sps_frame_field_flags(stream: &[u8]) -> (bool, bool) {
    let nal = annexb_nals(stream).into_iter().find(|n| n[0] & 0x1f == 7).unwrap();
    let rbsp = unescape_rbsp(&nal[1..]);
    let mut r = BitReader::new(&rbsp);
    let profile = r.read_bits(8).unwrap();
    r.read_bits(16).unwrap(); // constraint flags, level_idc
    r.read_ue().unwrap(); // seq_parameter_set_id
    if matches!(profile, 100 | 110 | 122 | 244) {
        r.read_ue().unwrap(); // chroma_format_idc 1 (4:2:0)
        r.read_ue().unwrap();
        r.read_ue().unwrap();
        r.read_bits(2).unwrap(); // no transform bypass, no scaling matrices
    }
    r.read_ue().unwrap(); // log2_max_frame_num_minus4
    assert_eq!(r.read_ue().unwrap(), 0, "pic_order_cnt_type");
    r.read_ue().unwrap(); // log2_max_pic_order_cnt_lsb_minus4
    r.read_ue().unwrap(); // max_num_ref_frames
    r.read_flag().unwrap(); // gaps_in_frame_num_value_allowed_flag
    r.read_ue().unwrap(); // pic_width_in_mbs_minus1
    r.read_ue().unwrap(); // pic_height_in_map_units_minus1
    let frame_mbs_only = r.read_flag().unwrap();
    let mbaff = !frame_mbs_only && r.read_flag().unwrap();
    (frame_mbs_only, mbaff)
}

/// An interlaced picture must be whole macroblock pairs high.
#[test]
fn an_interlaced_picture_of_an_odd_number_of_macroblock_rows_is_refused() {
    let mut cfg = EncoderConfig::new(720, 480 + 16, 30_000, 1001);
    cfg.interlaced = Some(FieldOrder::TopFirst);
    assert!(Encoder::new(cfg).is_err());
    let mut cfg = EncoderConfig::new(720, 480, 30_000, 1001);
    cfg.interlaced = Some(FieldOrder::TopFirst);
    assert!(Encoder::new(cfg).is_ok());
}

/// The Baseline profile has no interlaced coding (A.2.1: `frame_mbs_only_flag` is 1): either field order is refused
/// with it, while progressive Baseline and interlaced Main are coded.
#[test]
fn interlaced_video_is_refused_with_the_baseline_profile_only() {
    let check = |profile, interlaced| {
        let mut cfg = EncoderConfig::new(720, 480, 30_000, 1001);
        cfg.profile = profile;
        cfg.interlaced = interlaced;
        Encoder::new(cfg).err()
    };
    assert!(check(Profile::Baseline, None).is_none(), "progressive Baseline");
    for order in [FieldOrder::TopFirst, FieldOrder::BottomFirst] {
        assert!(check(Profile::Main, Some(order)).is_none(), "Main, {order:?}");
        let refused = check(Profile::Baseline, Some(order));
        assert!(matches!(refused, Some(Error::InvalidConfig(_))), "Baseline, {order:?}: {refused:?}");
    }
}

/// Interlaced coding is allowed at levels 2.1 to 4.1 only (Table A-4): a small picture is said to be level 2.1, and
/// a picture that needs a level above 4.1 (1080 lines at 60 frames a second) is refused.
#[test]
fn an_interlaced_stream_keeps_to_levels_2_1_to_4_1() {
    let (w, h) = (352, 288);
    let mut cfg = EncoderConfig::new(w as u32, h as u32, 30_000, 1001);
    cfg.interlaced = Some(FieldOrder::TopFirst);
    let mut enc = Encoder::new(cfg).unwrap();
    let mut packets = enc.encode(&synth(w, h, 0).frame(), 0).unwrap();
    packets.extend(enc.flush());
    let data = &packets[0].data;
    // The sequence parameter set's NAL unit: profile_idc, the constraint flags, then level_idc.
    let sps = data.windows(4).position(|b| b[..3] == [0, 0, 1] && b[3] & 0x1f == 7).unwrap() + 4;
    assert_eq!(data[sps + 2], 21);
    let mut cfg = EncoderConfig::new(1920, 1080, 60, 1);
    cfg.interlaced = Some(FieldOrder::TopFirst);
    assert!(Encoder::new(cfg).is_err());
}
