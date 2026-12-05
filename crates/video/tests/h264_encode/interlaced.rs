//! Interlaced output (`EncoderConfig::interlaced`): every frame coded as a pair of field pictures, the first shown
//! first, each with a picture timing SEI saying which field it is. ffmpeg (an external oracle) decodes them with no
//! errors, bit-identical to the encoder's reconstruction, and reports the field order of the stream and of every
//! frame; craft-video's own decoder gives the same pictures, each a field pair.

use crate::common;

use common::{Yuv, ffmpeg, ffmpeg_decode, ffprobe, out_dir, psnr, synth};
use craft_media::bitstream::{BitReader, annexb_nals, unescape_rbsp};
use craft_video::h264::*;
use std::process::Command;

/// Frames whose two fields are of different moments (the top field from time `2t`, the bottom one from `2t + 1`).
fn woven(w: usize, h: usize, t: usize) -> Yuv {
    let (top, bottom) = (synth(w, h, 2 * t), synth(w, h, 2 * t + 1));
    let mut frame = top;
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

fn run(name: &str, (w, h): (usize, usize), order: FieldOrder, expected_order: &str) {
    let (Some(_), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        eprintln!("ffmpeg / ffprobe not found; skipping");
        return;
    };
    let frames: Vec<Yuv> = (0..8).map(|t| woven(w, h, t)).collect();
    let mut cfg = EncoderConfig::new(w as u32, h as u32, 30_000, 1001);
    cfg.bframes = 2;
    cfg.keyint = 4;
    cfg.rate = RateControl::Vbr { target_kbps: 8_000, max_kbps: 16_000 };
    cfg.threads = 4;
    cfg.slices = 2;
    cfg.interlaced = Some(order);
    let mut enc = Encoder::new(cfg).unwrap();
    enc.set_recon_capture(true);
    let mut packets = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        packets.extend(enc.encode(&f.frame(), i as i64).unwrap());
    }
    packets.extend(enc.flush());
    let mut recon = enc.take_recon();
    recon.sort_by_key(|r| r.pts);
    let stream: Vec<u8> = packets.iter().flat_map(|p| p.data.iter().copied()).collect();

    // ffmpeg: no errors, every frame as reconstructed.
    let path = out_dir("interlaced").join(format!("{name}.h264"));
    std::fs::write(&path, &stream).unwrap();
    let (err, decoded) = ffmpeg_decode(&path);
    assert!(err.trim().is_empty(), "{name}: ffmpeg reported errors: {err}");
    let size = w * h * 3 / 2;
    assert_eq!(decoded.len(), frames.len() * size, "{name}: decoded frame count");
    assert_eq!(recon.len(), frames.len());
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
    assert_eq!(flags, vec![format!("1,{tff}"); frames.len()], "{name}: interlaced_frame,top_field_first of each frame");

    // craft-video's decoder gives the same pictures.
    #[cfg(feature = "h264-decode")]
    decoded_by_craft_video(name, (w, h), &packets, &recon);
}

#[cfg(feature = "h264-decode")]
fn decoded_by_craft_video(name: &str, (w, h): (usize, usize), packets: &[Packet], recon: &[ReconFrame]) {
    let mut decoder = craft_video::h264::decode::Decoder::new();
    let mut pictures = Vec::new();
    for p in packets {
        pictures.extend(decoder.decode(&p.data, p.pts).unwrap());
    }
    pictures.extend(decoder.flush());
    assert_eq!(pictures.len(), recon.len(), "{name}");
    let mut by_pts: Vec<_> = pictures.iter().collect();
    by_pts.sort_by_key(|p| p.pts);
    let cw = w / 2;
    for (i, (p, r)) in by_pts.iter().zip(recon).enumerate() {
        assert_eq!((p.width as usize, p.height as usize), (w, h));
        assert_eq!(p.structure, craft_video::h264::decode::PictureStructure::FieldPair, "{name}: frame {i}");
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

/// The coded pictures of a run of access units: for every picture's first slice, (nal_unit_type, slice_type % 5,
/// field_pic_flag, bottom_field_flag, frame_num). `frame_num_bits` is the frame_num length of the last SPS seen.
fn pictures(stream: &[u8], frame_num_bits: &mut u32) -> Vec<(u8, u32, bool, bool, u32)> {
    let mut out = Vec::new();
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
            t @ (1 | 5) => {
                if r.read_ue().unwrap() != 0 {
                    continue; // not the picture's first slice
                }
                let slice_type = r.read_ue().unwrap() % 5;
                r.read_ue().unwrap(); // pic_parameter_set_id
                let frame_num = r.read_bits(*frame_num_bits).unwrap();
                let field = r.read_flag().unwrap();
                let bottom = field && r.read_flag().unwrap();
                out.push((t, slice_type, field, bottom, frame_num));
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
        let [(t1, s1, f1, b1, n1), (t2, s2, f2, b2, n2)] = [pics[0], pics[1]];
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

/// Frames whose two fields show different moments cost fewer bits coded as field pairs than as progressive frames,
/// at the same quantiser and no worse quality.
#[test]
fn moving_interlaced_frames_cost_fewer_bits_as_field_pairs() {
    let (w, h) = (352, 288);
    let frames: Vec<Yuv> = (0..8).map(|t| woven(w, h, t)).collect();
    let encode = |interlaced: Option<FieldOrder>| {
        let mut cfg = EncoderConfig::new(w as u32, h as u32, 30_000, 1001);
        cfg.rate = RateControl::Qp(28);
        cfg.keyint = 8;
        cfg.scenecut = false;
        cfg.interlaced = interlaced;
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
    let (field_bytes, field_psnr) = encode(Some(FieldOrder::TopFirst));
    let (frame_bytes, frame_psnr) = encode(None);
    assert!(field_bytes * 10 < frame_bytes * 9, "field pairs {field_bytes} bytes, frames {frame_bytes} bytes");
    assert!(field_psnr > frame_psnr - 0.2, "field pairs {field_psnr:.2} dB, frames {frame_psnr:.2} dB");
}

/// 576i, the top field first (PAL DV and broadcast).
#[test]
fn interlaced_576_top_field_first() {
    run("576i_tff", (720, 576), FieldOrder::TopFirst, "tt");
}

/// 1080i, the bottom field first: 1088 coded lines cropped to 1080 in units of 4 lines.
#[test]
fn interlaced_1080_bottom_field_first() {
    run("1080i_bff", (1920, 1080), FieldOrder::BottomFirst, "bb");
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
