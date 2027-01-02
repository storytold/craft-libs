//! DV decoding against ffmpeg as the reference (oracle; skipped when ffmpeg is absent, a failure with
//! `CRAFT_MEDIA_REQUIRE_ORACLES=1`): ffmpeg-made 25 Mb/s DV (525/60 4:1:1, 625/50 4:2:0) and DVCPRO50 (4:2:2), with
//! and without the 2-4-8 DCT, decode to ffmpeg's pictures in their own sampling. DV leaves the inverse DCT's
//! arithmetic to the decoder, so the planes are compared by PSNR. And damaged frames: errors or pictures, never a
//! panic.

use craft_media_testkit::fixtures;
use craft_video::dv::{self, Layout, Sampling, System};
use craft_video::frame::{FieldOrder, VideoFrame};
use std::path::{Path, PathBuf};
use std::process::Command;

/// A raw DV file of two seconds of moving test picture (and a stereo tone) made by ffmpeg in `pixels`. `interlaced`:
/// fields of a picture at twice the rate (moving between them), coded with the 2-4-8 DCT where the encoder finds it
/// better.
fn dv_file(ff: &Path, name: &str, size: &str, rate: &str, pixels: &str, aspect: &str, interlaced: bool) -> Option<PathBuf> {
    let out = craft_media_testkit::fixture_subdir("dv").join(name);
    fixtures::generate(&out, |tmp| {
        let (source, filter) = if interlaced {
            (format!("testsrc2=size={size}:rate={rate}*2"), "[0]tinterlace=mode=interleave_bottom,setfield=bff[v]")
        } else {
            (format!("testsrc2=size={size}:rate={rate}"), "[0]null[v]")
        };
        let mut cmd = Command::new(ff);
        cmd.args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i"]).arg(source);
        cmd.args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"]);
        cmd.args(["-filter_complex", filter, "-map", "[v]", "-map", "1:a", "-t", "2"]);
        cmd.args(["-c:v", "dvvideo", "-pix_fmt", pixels, "-aspect", aspect]);
        if interlaced {
            cmd.args(["-flags", "+ildct"]);
        }
        cmd.args(["-c:a", "pcm_s16le", "-ac", "2", "-f", "dv"]).arg(tmp);
        cmd.status().is_ok_and(|s| s.success())
    })
}

/// ffmpeg's pictures of `path`: raw planar frames in `pixels`.
fn ffmpeg_pictures(ff: &Path, path: &Path, pixels: &str) -> Vec<u8> {
    let out = Command::new(ff)
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-map", "0:v", "-f", "rawvideo", "-pix_fmt", pixels, "-"])
        .output()
        .expect("run ffmpeg");
    assert!(out.status.success(), "ffmpeg: {}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

/// How many DCT blocks of `frame` are coded 2-4-8: the mode bit after the 9-bit DC at the start of each block's
/// area in each video DIF block (BT.1618-1 Figs 29 and 30).
fn blocks_248(frame: &[u8], system: System, sampling: Sampling) -> usize {
    let (channels, areas): (usize, &[usize]) = if sampling == Sampling::C422 { (2, &[8, 232, 456, 536]) } else { (1, &[8, 120, 232, 344, 456, 536]) };
    let mut count = 0;
    for sequence in 0..system.sequences() * channels {
        for block in 0..150 {
            let start = sequence * dv::SEQUENCE + block * dv::DIF_BLOCK;
            if frame[start] >> 5 != 4 {
                continue;
            }
            for &area in areas {
                let bit = area + 9;
                if frame[start + 3 + bit / 8] >> (7 - bit % 8) & 1 == 1 {
                    count += 1;
                }
            }
        }
    }
    count
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let error = a.iter().zip(b).map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2)).sum::<f64>() / a.len() as f64;
    if error == 0.0 { 99.0 } else { 10.0 * (255.0f64.powi(2) / error).log10() }
}

/// Decodes every frame of `path` and compares it with ffmpeg's in the frame's own sampling; returns how many
/// blocks were coded 2-4-8.
fn compare(ff: &Path, path: &Path, system: System, sampling: Sampling, wide: bool) -> usize {
    let bytes = std::fs::read(path).expect("read the DV file");
    let channels = if sampling == Sampling::C422 { 2 } else { 1 };
    let frame_bytes = system.frame_bytes() * channels;
    assert_eq!(bytes.len() % frame_bytes, 0, "whole frames");
    let (pixels, layout) = match sampling {
        Sampling::C411 => ("yuv411p", Layout::Yuv411),
        Sampling::C420 => ("yuv420p", Layout::Yuv420),
        Sampling::C422 => ("yuv422p", Layout::Yuv422),
    };
    let theirs = ffmpeg_pictures(ff, path, pixels);
    let frames = bytes.len() / frame_bytes;
    let mut lowest = f64::MAX;
    let mut field_blocks = 0;
    for (index, frame) in bytes.chunks_exact(frame_bytes).enumerate() {
        assert!(dv::sniff(frame));
        let header = dv::header(frame).expect("header");
        assert_eq!((header.system, header.sampling, header.wide), (system, sampling, wide));
        field_blocks += blocks_248(frame, system, sampling);
        let picture = dv::decode(frame).expect("decode");
        assert_eq!(picture.layout, layout);
        let (cw, ch) = picture.chroma_size();
        let size = picture.width * picture.height + 2 * cw * ch;
        assert_eq!(theirs.len(), frames * size, "ffmpeg's pictures are as large as ours");
        let theirs = &theirs[index * size..(index + 1) * size];
        let (y, rest) = theirs.split_at(picture.width * picture.height);
        let (cb, cr) = rest.split_at(cw * ch);
        let (py, pb, pr) = (psnr(&picture.y, y), psnr(&picture.cb, cb), psnr(&picture.cr, cr));
        assert!(py > 45.0 && pb > 45.0 && pr > 45.0, "frame {index}: Y {py:.1} Cb {pb:.1} Cr {pr:.1} dB");
        lowest = lowest.min(py).min(pb).min(pr);
        // The picture is a codec-agnostic frame of the same planes.
        let (width, chroma) = (picture.width, cw);
        let video = VideoFrame::try_from(picture).expect("a video frame");
        assert_eq!(video.planes()[0].width() as usize, width);
        assert_eq!(video.planes()[1].width() as usize, chroma);
    }
    eprintln!("{}: {frames} frames, {field_blocks} blocks 2-4-8, lowest PSNR {lowest:.1} dB", path.display());
    field_blocks
}

#[test]
fn twenty_five_megabit_525_line_dv_decodes_as_ffmpeg_decodes_it() {
    let Some(ff) = craft_media_testkit::ffmpeg() else { return };
    let Some(path) = dv_file(&ff, "ntsc.dv", "720x480", "30000/1001", "yuv411p", "4:3", false) else { return };
    compare(&ff, &path, System::Lines525, Sampling::C411, false);
    // Interlaced, so the 2-4-8 DCT is used.
    let Some(path) = dv_file(&ff, "ntsc_fields.dv", "720x480", "30000/1001", "yuv411p", "4:3", true) else { return };
    let field_blocks = compare(&ff, &path, System::Lines525, Sampling::C411, false);
    assert!(field_blocks > 1_000, "{field_blocks} blocks coded 2-4-8");
}

#[test]
fn twenty_five_megabit_625_line_dv_decodes_as_ffmpeg_decodes_it() {
    let Some(ff) = craft_media_testkit::ffmpeg() else { return };
    let Some(path) = dv_file(&ff, "pal_wide.dv", "720x576", "25", "yuv420p", "16:9", true) else { return };
    let field_blocks = compare(&ff, &path, System::Lines625, Sampling::C420, true);
    assert!(field_blocks > 1_000, "{field_blocks} blocks coded 2-4-8");
}

/// DVCPRO50: two channels of DIF sequences, the second coding the odd super block rows, and an additional AC area
/// after each Y block.
#[test]
fn fifty_megabit_dv_decodes_as_ffmpeg_decodes_it() {
    let Some(ff) = craft_media_testkit::ffmpeg() else { return };
    let Some(path) = dv_file(&ff, "dv50_ntsc.dv", "720x480", "30000/1001", "yuv422p", "4:3", true) else { return };
    let field_blocks = compare(&ff, &path, System::Lines525, Sampling::C422, false);
    assert!(field_blocks > 1_000, "{field_blocks} blocks coded 2-4-8");
    let Some(path) = dv_file(&ff, "dv50_pal_wide.dv", "720x576", "25", "yuv422p", "16:9", false) else { return };
    compare(&ff, &path, System::Lines625, Sampling::C422, true);
}

/// Every truncation and seeded damage of a real frame: a picture or an error, never a panic; a frame cut short of
/// its DIF sequences is an error.
#[test]
fn damaged_frames_are_errors_or_pictures() {
    let Some(ff) = craft_media_testkit::ffmpeg() else { return };
    let Some(path) = dv_file(&ff, "ntsc.dv", "720x480", "30000/1001", "yuv411p", "4:3", false) else { return };
    let bytes = std::fs::read(path).expect("read the DV file");
    let frame = bytes[..System::Lines525.frame_bytes()].to_vec();
    for cut in [0, 7, dv::DIF_BLOCK, 1_000, frame.len() - 1] {
        assert!(dv::decode(&frame[..cut]).is_err(), "a frame cut to {cut} bytes");
    }
    for value in [0x00u8, 0xFF, 0x55] {
        // The header block is kept, so the frame is still taken for DV.
        let mut flat = frame.clone();
        flat[dv::DIF_BLOCK..].fill(value);
        let _ = dv::decode(&flat);
    }
    craft_media_testkit::hostile::hammer("dv", &frame, 64, |data| {
        let _ = dv::decode(data);
    });
}

/// A 525/60 frame of zeros but for its header DIF block (APT 001) and `packs` in its first VAUX DIF block.
fn frame_with_packs(packs: &[[u8; 5]]) -> Vec<u8> {
    let mut frame = vec![0u8; System::Lines525.frame_bytes()];
    frame[..5].copy_from_slice(&[0x1F, 0x07, 0x00, 0x3F, 0x01]);
    let vaux = 3 * dv::DIF_BLOCK;
    frame[vaux] = 0x5F;
    for (n, pack) in packs.iter().enumerate() {
        let at = vaux + 3 + 5 * n;
        frame[at..at + 5].copy_from_slice(pack);
    }
    frame
}

/// A VAUX source pack's signal type other than the 25 and 50 Mb/s structures (10100, as ffmpeg writes it for
/// 1080-line DVCPRO HD) is refused rather than read as 25 Mb/s; a frame without the pack is 25 Mb/s.
#[test]
fn other_signal_types_are_refused() {
    let hd = frame_with_packs(&[[0x60, 0xFF, 0xFF, 0xC0 | 0b10100, 0xFF]]);
    assert!(matches!(dv::header(&hd), Err(dv::Error::Unsupported(_))));
    assert_eq!(dv::header(&frame_with_packs(&[])).expect("a header").sampling, Sampling::C411);
}

/// The VAUX source control pack's flags (BT.1618-1 Table 14): a noninterlaced frame is a progressive VideoFrame; an
/// interlaced one is bottom field first when field 1 (the lower line of each pair) comes first, top field first when
/// field 2 does; one without the pack is bottom field first.
#[test]
fn the_interlace_and_field_flags_set_the_field_order() {
    let order = |packs: &[[u8; 5]]| {
        let picture = dv::decode(&frame_with_packs(packs)).expect("a picture");
        VideoFrame::try_from(picture).expect("a video frame").field_order
    };
    assert_eq!(order(&[[0x61, 0x3F, 0xC8, 0xEC, 0xFF]]), FieldOrder::Progressive);
    assert_eq!(order(&[[0x61, 0x3F, 0xC8, 0xFC, 0xFF]]), FieldOrder::BottomFieldFirst);
    assert_eq!(order(&[[0x61, 0x3F, 0xC8, 0xBC, 0xFF]]), FieldOrder::TopFieldFirst);
    assert_eq!(order(&[]), FieldOrder::BottomFieldFirst);
}

/// Display select mode 111 is 16:9 in a camcorder's frame (IEC 61834, APT 000), and reserved in SMPTE ST 314's
/// (APT 001).
#[test]
fn a_camcorders_other_widescreen_mode_is_wide() {
    let mut frame = frame_with_packs(&[[0x61, 0x3F, 0xCF, 0xFC, 0xFF]]);
    assert!(!dv::header(&frame).expect("a header").wide);
    frame[4] &= !0x07;
    assert!(dv::header(&frame).expect("a header").wide);
}

/// The packs of a DIF sequence whose header DIF block marks its VAUX and video data invalid (TF2, BT.1618-1 §1.3.2)
/// are not read.
#[test]
fn the_packs_of_a_sequence_marked_invalid_are_not_read() {
    let mut frame = frame_with_packs(&[[0x61, 0x3F, 0xCA, 0xEC, 0xFF]]);
    let header = dv::header(&frame).expect("a header");
    assert_eq!((header.wide, header.field_order), (true, FieldOrder::Progressive));
    frame[6] |= 0x80;
    let header = dv::header(&frame).expect("a header");
    assert_eq!((header.wide, header.field_order), (false, FieldOrder::BottomFieldFirst));
}

/// A 525/60 DVCPRO50 frame whose first channel's DIF sequences all mark their VAUX and video data invalid (TF2) is
/// still read as 50 Mb/s from the VAUX source pack of its second channel (FSC = 1 in the IDs, BT.1618-1 Table 1);
/// bytes after the first channel whose IDs say first channel are another frame's, and their packs are not taken.
#[test]
fn the_second_channel_shows_the_structure_when_the_first_is_marked_invalid() {
    let frame = |second_channel: bool| {
        let mut frame = vec![0u8; 2 * System::Lines525.frame_bytes()];
        for sequence in 0..20 {
            let at = sequence * dv::SEQUENCE;
            let id1 = ((sequence % 10) << 4) as u8 | if sequence >= 10 && second_channel { 0x08 } else { 0 } | 0x07;
            // The header DIF block (DSF 0, APT 001; TF2 set in the first channel), and a VAUX source pack of the
            // 50 Mb/s structure in the first VAUX DIF block.
            let tf2 = if sequence < 10 { 0x80 } else { 0 };
            frame[at..at + 8].copy_from_slice(&[0x1F, id1, 0x00, 0x3F, 0x01, 0x00, tf2, 0x00]);
            let vaux = at + 3 * dv::DIF_BLOCK;
            frame[vaux..vaux + 2].copy_from_slice(&[0x5F, id1]);
            frame[vaux + 3..vaux + 8].copy_from_slice(&[0x60, 0xFF, 0xFF, 0xC0 | 0b00100, 0xFF]);
        }
        frame
    };
    let header = dv::header(&frame(true)).expect("a header");
    assert_eq!((header.sampling, header.frame_bytes()), (Sampling::C422, 2 * System::Lines525.frame_bytes()));
    assert_eq!(dv::decode(&frame(true)).expect("a picture").layout, Layout::Yuv422);
    assert_eq!(dv::header(&frame(false)).expect("a header").sampling, Sampling::C411);
}
