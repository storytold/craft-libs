//! Integration and black-box `ffmpeg` oracle tests for the SMPTE ST 2042-1 (VC-2) decoder and
//! encoder.

use std::process::Command;

use craft_video::frame::{ColorFamily, Samples, Subsampling, VideoFrame};
use craft_video::vc2::{
    ChromaFormat, ColorSpec, Decoder, Encoder, EncoderConfig, Error, Frame, PARSE_INFO_PREFIX, ParseCode, Profile, QuantMatrixMode, RateControl,
    SequenceHeader, SignalRange, WaveletFilter, decode_frame, probe, split_parse_units,
};

fn synth_frame(width: u32, height: u32, chroma: ChromaFormat, bit_depth: u8, t: u32) -> Frame {
    let mut f = Frame::new(width, height, chroma, bit_depth);
    let max_val = (1u32 << bit_depth) - 1;
    let scale = 1u32 << (bit_depth - 8);
    let (w, h) = (width as usize, height as usize);
    for y in 0..h {
        for x in 0..w {
            let v = (16 + ((x as u32 * 5 + y as u32 * 3 + t * 11) % 219)) * scale;
            f.y[y * w + x] = v.min(max_val) as u16;
        }
    }
    let cw = chroma.chroma_width(width) as usize;
    let ch = chroma.chroma_height(height) as usize;
    for y in 0..ch {
        for x in 0..cw {
            let u = (16 + ((x as u32 * 7 + y as u32 * 2 + t * 5) % 224)) * scale;
            let v = (16 + (223 - ((x as u32 * 3 + y as u32 * 9 + t * 7) % 224))) * scale;
            f.cb[y * cw + x] = u.min(max_val) as u16;
            f.cr[y * cw + x] = v.min(max_val) as u16;
        }
    }
    f
}

fn psnr_u16(a: &[u16], b: &[u16], bit_depth: u8) -> f64 {
    assert_eq!(a.len(), b.len());
    let se: f64 = a.iter().zip(b).map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2)).sum();
    if se == 0.0 {
        return 99.0;
    }
    let peak = ((1u32 << bit_depth) - 1) as f64;
    10.0 * (peak * peak * (a.len() as f64) / se).log10()
}

fn unpack_raw_planar(raw: &[u8], width: u32, height: u32, chroma: ChromaFormat, bit_depth: u8) -> (Vec<u16>, Vec<u16>, Vec<u16>) {
    let ny = (width * height) as usize;
    let nc = (chroma.chroma_width(width) * chroma.chroma_height(height)) as usize;
    if bit_depth == 8 {
        assert_eq!(raw.len(), ny + 2 * nc);
        let y = raw[..ny].iter().map(|&v| u16::from(v)).collect();
        let u = raw[ny..ny + nc].iter().map(|&v| u16::from(v)).collect();
        let v = raw[ny + nc..].iter().map(|&v| u16::from(v)).collect();
        (y, u, v)
    } else {
        assert_eq!(raw.len(), 2 * (ny + 2 * nc));
        let read_u16 = |slice: &[u8]| slice.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes).collect::<Vec<u16>>();
        let y = read_u16(&raw[..2 * ny]);
        let u = read_u16(&raw[2 * ny..2 * (ny + nc)]);
        let v = read_u16(&raw[2 * (ny + nc)..]);
        (y, u, v)
    }
}

fn pack_raw_planar(f: &Frame) -> Vec<u8> {
    if f.bit_depth == 8 {
        let mut out = Vec::with_capacity(f.y.len() + f.cb.len() + f.cr.len());
        out.extend(f.y.iter().map(|&v| v as u8));
        out.extend(f.cb.iter().map(|&v| v as u8));
        out.extend(f.cr.iter().map(|&v| v as u8));
        out
    } else {
        let mut out = Vec::with_capacity(2 * (f.y.len() + f.cb.len() + f.cr.len()));
        for plane in [&f.y, &f.cb, &f.cr] {
            for &v in plane {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out
    }
}

#[test]
fn lossless_roundtrip_all_reversible_wavelets_and_profiles() {
    for profile in [Profile::HighQuality, Profile::LowDelay] {
        for wavelet in [
            WaveletFilter::DeslauriersDubuc9_7,
            WaveletFilter::LeGall5_3,
            WaveletFilter::DeslauriersDubuc13_7,
            WaveletFilter::HaarNoShift,
            WaveletFilter::HaarWithShift,
        ] {
            let mut cfg = EncoderConfig::new(64, 32, ChromaFormat::Yuv422, 10);
            cfg.profile = profile;
            cfg.wavelet = wavelet;
            cfg.depth = 3;
            cfg.slices_x = 2;
            cfg.slices_y = 2;
            cfg.quant_matrix = QuantMatrixMode::Flat;
            cfg.rate = RateControl::QuantIndex(0);

            let mut enc = Encoder::new(cfg).expect("encoder");
            let src = synth_frame(64, 32, ChromaFormat::Yuv422, 10, 0);
            let mut bs = enc.encode(&src).expect("encode");
            bs.extend_from_slice(&enc.finish());

            let seq = probe(&bs).expect("probe");
            assert_eq!(seq.width, 64);
            assert_eq!(seq.height, 32);
            assert_eq!(seq.profile, profile);

            let dec = decode_frame(&bs).expect("decode");
            assert_eq!(dec.y, src.y, "Y mismatch for {profile:?} {wavelet:?}");
            assert_eq!(dec.cb, src.cb, "Cb mismatch for {profile:?} {wavelet:?}");
            assert_eq!(dec.cr, src.cr, "Cr mismatch for {profile:?} {wavelet:?}");
        }
    }
}

#[test]
fn the_dcinema_preset_carries_dcinema_primaries_and_a_reversible_matrix() {
    // Preset 4 of ST 2042-1 Table 11.6 is D-Cinema primaries, the reversible matrix and the D-Cinema transfer, and
    // the same primaries with the identity matrix is not that preset, so it is spelled out and read back as it was.
    let dcinema = ColorSpec { primaries: 10, transfer: 17, matrix: 8, full_range: false };
    let rgb_look_alike = ColorSpec { primaries: 1, transfer: 17, matrix: 0, full_range: false };
    for color in [dcinema, rgb_look_alike] {
        let mut cfg = EncoderConfig::new(64, 32, ChromaFormat::Yuv422, 10);
        cfg.color = color;
        let mut enc = Encoder::new(cfg).expect("encoder");
        let packet = enc.encode(&synth_frame(64, 32, ChromaFormat::Yuv422, 10, 0)).expect("encode");
        assert_eq!(probe(&packet).expect("probe").color, color);
    }
}

#[test]
fn encoder_preserves_custom_colour_specification() {
    let custom_color = ColorSpec { primaries: 9, transfer: 16, matrix: 8, full_range: false };
    for profile in [Profile::HighQuality, Profile::LowDelay] {
        let mut cfg = EncoderConfig::new(64, 32, ChromaFormat::Yuv422, 10);
        cfg.profile = profile;
        cfg.color = custom_color;
        let mut enc = Encoder::new(cfg).expect("encoder");
        let src = synth_frame(64, 32, ChromaFormat::Yuv422, 10, 0);
        let packet = enc.encode(&src).expect("encode");
        let seq = probe(&packet).expect("probe");
        assert_eq!(seq.version_major, 3);
        assert_eq!(seq.color, custom_color);
        let dec = decode_frame(&packet).expect("decode v3 stream");
        assert_eq!((dec.width, dec.height), (64, 32));
    }

    let default_cfg = EncoderConfig::new(64, 32, ChromaFormat::Yuv422, 10);
    let mut default_enc = Encoder::new(default_cfg).expect("default encoder");
    let default_pkt = default_enc.encode(&synth_frame(64, 32, ChromaFormat::Yuv422, 10, 0)).expect("encode");
    assert_eq!(probe(&default_pkt).expect("probe default").version_major, 2);

    let mut invalid_cfg = EncoderConfig::new(64, 32, ChromaFormat::Yuv422, 10);
    invalid_cfg.color = ColorSpec { primaries: 6, transfer: 2, matrix: 5, full_range: false };
    assert!(Encoder::new(invalid_cfg).is_err());
}

#[test]
fn roundtrip_all_chroma_formats_bit_depths_and_filters() {
    for (chroma, bit_depth, wavelet) in [
        (ChromaFormat::Yuv420, 8, WaveletFilter::DeslauriersDubuc9_7),
        (ChromaFormat::Yuv422, 10, WaveletFilter::LeGall5_3),
        (ChromaFormat::Yuv444, 12, WaveletFilter::DeslauriersDubuc13_7),
        (ChromaFormat::Yuv422, 8, WaveletFilter::HaarWithShift),
        (ChromaFormat::Yuv444, 10, WaveletFilter::Fidelity),
        (ChromaFormat::Yuv420, 12, WaveletFilter::Daubechies9_7),
    ] {
        let mut cfg = EncoderConfig::new(64, 32, chroma, bit_depth);
        cfg.wavelet = wavelet;
        cfg.depth = 2;
        cfg.rate = RateControl::QuantIndex(4);
        let mut enc = Encoder::new(cfg).expect("encoder");
        let src = synth_frame(64, 32, chroma, bit_depth, 1);
        let pkt = enc.encode(&src).expect("encode");
        let dec = decode_frame(&pkt).expect("decode");
        assert!(psnr_u16(&src.y, &dec.y, bit_depth) >= 36.0);
        assert!(psnr_u16(&src.cb, &dec.cb, bit_depth) >= 36.0);
        assert!(psnr_u16(&src.cr, &dec.cr, bit_depth) >= 36.0);

        let vf = VideoFrame::try_from(dec).expect("VideoFrame");
        assert_eq!(vf.width(), 64);
        assert_eq!(vf.height(), 32);
        assert_eq!(vf.family(), ColorFamily::YCbCr);
        let want_sub = match chroma {
            ChromaFormat::Yuv420 => Subsampling::S420,
            ChromaFormat::Yuv422 => Subsampling::S422,
            ChromaFormat::Yuv444 => Subsampling::S444,
        };
        assert_eq!(vf.subsampling(), want_sub);
        assert_eq!(vf.planes()[0].bit_depth(), bit_depth);
        assert!(matches!(vf.planes()[0].samples(), Samples::U16(_)));
    }
}

#[test]
fn target_frame_bytes_rate_control_and_multi_frame_sequence() {
    let mut cfg = EncoderConfig::new(128, 64, ChromaFormat::Yuv422, 8);
    cfg.rate = RateControl::TargetFrameBytes(3200);
    cfg.quant_matrix = QuantMatrixMode::Color;
    let mut enc = Encoder::new(cfg).expect("encoder");
    let mut stream = Vec::new();
    let mut srcs = Vec::new();
    for t in 0..3 {
        let f = synth_frame(128, 64, ChromaFormat::Yuv422, 8, t);
        let pkt = enc.encode(&f).expect("encode");
        assert!(pkt.len() <= 3600, "packet size {} respected target budget", pkt.len());
        stream.extend_from_slice(&pkt);
        srcs.push(f);
    }
    stream.extend_from_slice(&enc.finish());

    let units = split_parse_units(&stream).expect("split_parse_units");
    assert_eq!(units.last().map(|u| u.code), Some(ParseCode::EndOfSequence));

    let mut dec = Decoder::new();
    let frames = dec.decode(&stream).expect("decode sequence");
    assert_eq!(frames.len(), 3);
    for (i, (got, want)) in frames.iter().zip(&srcs).enumerate() {
        assert_eq!(got.picture_number, i as u32);
        assert!(psnr_u16(&want.y, &got.y, 8) >= 28.0);
    }
}

#[test]
fn decoder_matches_ffmpeg_bit_exactly_on_ffmpeg_vc2_streams() {
    let Some(ff) = craft_media_testkit::ffmpeg_or_skip("vc2 decoder oracle") else { return };
    for (pix_fmt, chroma, bit_depth, wtype, qm) in [
        ("yuv420p", ChromaFormat::Yuv420, 8, "9_7", "default"),
        ("yuv422p", ChromaFormat::Yuv422, 8, "5_3", "color"),
        ("yuv444p", ChromaFormat::Yuv444, 8, "haar", "flat"),
        ("yuv422p10le", ChromaFormat::Yuv422, 10, "9_7", "default"),
        ("yuv444p12le", ChromaFormat::Yuv444, 12, "haar_noshift", "default"),
    ] {
        let src = synth_frame(64, 32, chroma, bit_depth, 2);
        let raw_in = pack_raw_planar(&src);

        // Encode with ffmpeg's vc2 encoder:
        let mut child = Command::new(&ff)
            .args([
                "-hide_banner",
                "-nostdin",
                "-v",
                "error",
                "-f",
                "rawvideo",
                "-pix_fmt",
                pix_fmt,
                "-s",
                "64x32",
                "-r",
                "25",
                "-i",
                "-",
                "-c:v",
                "vc2",
                "-b:v",
                "4M",
                "-wavelet_type",
                wtype,
                "-wavelet_depth",
                "2",
                "-qm",
                qm,
                "-slice_width",
                "32",
                "-slice_height",
                "16",
                "-f",
                "dirac",
                "-",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn ffmpeg vc2 encode");
        use std::io::Write;
        child.stdin.take().expect("stdin").write_all(&raw_in).expect("write raw_in");
        let enc_out = child.wait_with_output().expect("wait ffmpeg vc2 encode");
        assert!(enc_out.status.success(), "ffmpeg vc2 encode failed: {}", String::from_utf8_lossy(&enc_out.stderr));
        let vc2_stream = enc_out.stdout;

        // Decode the same stream with ffmpeg's dirac decoder as the reference oracle:
        let mut dec_child = Command::new(&ff)
            .args(["-hide_banner", "-nostdin", "-v", "error", "-f", "dirac", "-i", "-", "-f", "rawvideo", "-pix_fmt", pix_fmt, "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn ffmpeg dirac decode");
        dec_child.stdin.take().expect("stdin").write_all(&vc2_stream).expect("write vc2_stream");
        let ref_out = dec_child.wait_with_output().expect("wait ffmpeg dirac decode");
        assert!(ref_out.status.success(), "ffmpeg dirac decode failed: {}", String::from_utf8_lossy(&ref_out.stderr));
        let (want_y, want_u, want_v) = unpack_raw_planar(&ref_out.stdout, 64, 32, chroma, bit_depth);

        // Decode with our clean-room VC-2 decoder and assert 100% bit-exact agreement!
        let got = decode_frame(&vc2_stream).expect("craft vc2 decode");
        assert_eq!(got.width, 64);
        assert_eq!(got.height, 32);
        assert_eq!(got.chroma, chroma);
        assert_eq!(got.bit_depth, bit_depth);
        assert_eq!(got.y, want_y, "Y bit-exact match for {pix_fmt} {wtype} {qm}");
        assert_eq!(got.cb, want_u, "Cb bit-exact match for {pix_fmt} {wtype} {qm}");
        assert_eq!(got.cr, want_v, "Cr bit-exact match for {pix_fmt} {wtype} {qm}");
    }
}

#[test]
fn ffmpeg_decodes_our_vc2_encoder_bit_exactly() {
    let Some(ff) = craft_media_testkit::ffmpeg_or_skip("vc2 encoder oracle") else { return };
    for (pix_fmt, chroma, bit_depth, profile, wavelet, rate) in [
        ("yuv420p", ChromaFormat::Yuv420, 8, Profile::HighQuality, WaveletFilter::DeslauriersDubuc9_7, RateControl::QuantIndex(4)),
        ("yuv422p", ChromaFormat::Yuv422, 8, Profile::HighQuality, WaveletFilter::LeGall5_3, RateControl::QuantIndex(4)),
        ("yuv444p", ChromaFormat::Yuv444, 8, Profile::HighQuality, WaveletFilter::DeslauriersDubuc13_7, RateControl::QuantIndex(4)),
        ("yuv444p", ChromaFormat::Yuv444, 8, Profile::HighQuality, WaveletFilter::HaarNoShift, RateControl::QuantIndex(4)),
        ("yuv422p10le", ChromaFormat::Yuv422, 10, Profile::HighQuality, WaveletFilter::HaarWithShift, RateControl::QuantIndex(4)),
        ("yuv444p12le", ChromaFormat::Yuv444, 12, Profile::HighQuality, WaveletFilter::DeslauriersDubuc9_7, RateControl::QuantIndex(4)),
        ("yuv422p10le", ChromaFormat::Yuv422, 10, Profile::LowDelay, WaveletFilter::LeGall5_3, RateControl::QuantIndex(4)),
        ("yuv422p", ChromaFormat::Yuv422, 8, Profile::LowDelay, WaveletFilter::Fidelity, RateControl::QuantIndex(4)),
        ("yuv422p", ChromaFormat::Yuv422, 8, Profile::LowDelay, WaveletFilter::DeslauriersDubuc9_7, RateControl::TargetFrameBytes(1200)),
    ] {
        let mut cfg = EncoderConfig::new(64, 32, chroma, bit_depth);
        cfg.profile = profile;
        cfg.wavelet = wavelet;
        cfg.depth = 2;
        cfg.slices_x = 2;
        cfg.slices_y = 2;
        cfg.rate = rate;

        let mut enc = Encoder::new(cfg).expect("encoder");
        let src = synth_frame(64, 32, chroma, bit_depth, 3);
        let mut bs = enc.encode(&src).expect("encode");
        bs.extend_from_slice(&enc.finish());

        // Decode with our decoder:
        let our_dec = decode_frame(&bs).expect("our decode");

        // Decode with ffmpeg's dirac decoder:
        let mut child = Command::new(&ff)
            .args(["-hide_banner", "-nostdin", "-v", "warning", "-f", "dirac", "-i", "-", "-f", "rawvideo", "-pix_fmt", pix_fmt, "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn ffmpeg");
        use std::io::Write;
        child.stdin.take().expect("stdin").write_all(&bs).expect("write bs");
        let out = child.wait_with_output().expect("wait ffmpeg");
        let diag = String::from_utf8_lossy(&out.stderr);
        // Low Delay streams have major version 1 (§11.2.2), which ffmpeg decodes with this notice.
        let notice = |l: &str| profile == Profile::LowDelay && l.contains("Stream is old and may not work");
        let clean = diag.lines().all(|l| l.trim().is_empty() || notice(l));
        assert!(out.status.success() && clean, "{pix_fmt} {profile:?} {wavelet:?}: {diag}");
        let (ff_y, ff_u, ff_v) = unpack_raw_planar(&out.stdout, 64, 32, chroma, bit_depth);

        assert_eq!(our_dec.y, ff_y, "encoder/decoder Y matches ffmpeg bit-exactly for {pix_fmt} {profile:?} {wavelet:?} {rate:?}");
        assert_eq!(our_dec.cb, ff_u, "encoder/decoder Cb matches ffmpeg bit-exactly for {pix_fmt} {profile:?} {wavelet:?} {rate:?}");
        assert_eq!(our_dec.cr, ff_v, "encoder/decoder Cr matches ffmpeg bit-exactly for {pix_fmt} {profile:?} {wavelet:?} {rate:?}");
    }

    // `ffmpeg`'s `daub97` IDWT truncates `>> 1` instead of rounding `(v + 1) >> 1` per
    // SMPTE ST 2042-1 §15.4.4 across 2 decomposition levels, which amplifies through the
    // `6497/4096` Daubechies lifting gain by up to 3-4 LSBs.
    let mut cfg = EncoderConfig::new(64, 32, ChromaFormat::Yuv444, 8);
    cfg.profile = Profile::HighQuality;
    cfg.wavelet = WaveletFilter::Daubechies9_7;
    cfg.depth = 2;
    cfg.slices_x = 2;
    cfg.slices_y = 2;
    cfg.rate = RateControl::QuantIndex(4);

    let mut enc = Encoder::new(cfg).expect("encoder");
    let src = synth_frame(64, 32, ChromaFormat::Yuv444, 8, 3);
    let mut bs = enc.encode(&src).expect("encode");
    bs.extend_from_slice(&enc.finish());
    let our_dec = decode_frame(&bs).expect("our decode");

    let mut child = Command::new(&ff)
        .args(["-hide_banner", "-nostdin", "-v", "warning", "-f", "dirac", "-i", "-", "-f", "rawvideo", "-pix_fmt", "yuv444p", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn ffmpeg");
    use std::io::Write;
    child.stdin.take().expect("stdin").write_all(&bs).expect("write bs");
    let out = child.wait_with_output().expect("wait ffmpeg");
    let diag = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && diag.trim().is_empty(), "yuv444p HighQuality Daubechies9_7: {diag}");
    let (ff_y, ff_u, ff_v) = unpack_raw_planar(&out.stdout, 64, 32, ChromaFormat::Yuv444, 8);
    for (plane_name, ours, theirs) in [("Y", &our_dec.y, &ff_y), ("Cb", &our_dec.cb, &ff_u), ("Cr", &our_dec.cr, &ff_v)] {
        let max_diff = ours.iter().zip(theirs).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(max_diff <= 4, "Daubechies9_7 {plane_name} max_diff={max_diff} exceeds 4 LSBs");
    }
}

/// High-frequency samples, so that no component quantises to all zeros.
fn noise_frame(width: u32, height: u32) -> Frame {
    let mut f = synth_frame(width, height, ChromaFormat::Yuv444, 8, 0);
    let mut state = 0x2545_f491u32;
    for v in f.y.iter_mut().chain(f.cb.iter_mut()).chain(f.cr.iter_mut()) {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *v = (state >> 24) as u16;
    }
    f
}

#[test]
fn oversized_slices_are_refused_and_never_truncated() {
    // Low Delay reaches the limit with a matrix that cancels the quantiser at every index.
    for (profile, rate, matrix) in [
        (Profile::HighQuality, RateControl::QuantIndex(0), QuantMatrixMode::Flat),
        (Profile::LowDelay, RateControl::TargetFrameBytes(1024), QuantMatrixMode::Custom(vec![127; 7])),
    ] {
        let mut cfg = EncoderConfig::new(512, 512, ChromaFormat::Yuv444, 8);
        cfg.profile = profile;
        cfg.wavelet = WaveletFilter::LeGall5_3;
        cfg.depth = 2;
        cfg.quant_matrix = matrix;
        cfg.rate = rate;
        (cfg.slices_x, cfg.slices_y) = (1, 1);
        let src = noise_frame(512, 512);
        let mut enc = Encoder::new(cfg.clone()).unwrap();
        assert!(matches!(enc.encode(&src), Err(Error::Input(_))), "{profile:?} must refuse a slice it cannot hold");

        // The same picture is exact once the slices are small enough.
        (cfg.slices_x, cfg.slices_y) = (4, 4);
        cfg.rate = RateControl::QuantIndex(0);
        cfg.quant_matrix = QuantMatrixMode::Flat;
        let dec = decode_frame(&Encoder::new(cfg).unwrap().encode(&src).unwrap()).unwrap();
        assert!(dec.y == src.y && dec.cb == src.cb && dec.cr == src.cr, "{profile:?} is lossless");
    }
}

#[test]
fn hostile_and_invalid_inputs_return_errors_without_panicking() {
    assert_eq!(decode_frame(&[]), Err(Error::Truncated));
    assert_eq!(decode_frame(b"BBCD\x00\x00\x00\x00"), Err(Error::Truncated));
    assert!(matches!(decode_frame(b"XXXX\x00\x00\x00\x00\x0d\x00\x00\x00\x00"), Err(Error::Invalid(_))));

    // Picture unit without preceding sequence header:
    let mut pic_only = Vec::new();
    pic_only.extend_from_slice(&PARSE_INFO_PREFIX);
    pic_only.push(0xE8);
    pic_only.extend_from_slice(&20u32.to_be_bytes());
    pic_only.extend_from_slice(&0u32.to_be_bytes());
    pic_only.extend_from_slice(&[0u8; 7]);
    assert!(matches!(decode_frame(&pic_only), Err(Error::Invalid(_))));

    // Truncated next_parse_offset:
    let mut trunc = Vec::new();
    trunc.extend_from_slice(&PARSE_INFO_PREFIX);
    trunc.push(0x00);
    trunc.extend_from_slice(&100u32.to_be_bytes());
    trunc.extend_from_slice(&0u32.to_be_bytes());
    trunc.extend_from_slice(&[0u8; 4]);
    assert_eq!(decode_frame(&trunc), Err(Error::Truncated));

    // Invalid encoder configs:
    assert!(Encoder::new(EncoderConfig::new(0, 32, ChromaFormat::Yuv422, 8)).is_err());
    assert!(Encoder::new(EncoderConfig::new(31, 32, ChromaFormat::Yuv422, 8)).is_err());
    assert!(Encoder::new(EncoderConfig::new(32, 31, ChromaFormat::Yuv420, 8)).is_err());
    assert!(Encoder::new(EncoderConfig::new(32, 32, ChromaFormat::Yuv422, 9)).is_err());
    let mut cfg = EncoderConfig::new(32, 32, ChromaFormat::Yuv422, 8);
    cfg.depth = 0;
    assert!(Encoder::new(cfg.clone()).is_err());
    cfg.depth = 6;
    assert!(Encoder::new(cfg).is_err());
}

/// `fields` coded as the pictures of one field-coded stream, each in a sequence of its own.
fn field_stream(fields: &[Frame]) -> Vec<u8> {
    let mut enc = Encoder::new(EncoderConfig::new(64, 32, ChromaFormat::Yuv422, 8)).expect("encoder");
    let mut out = Vec::new();
    for f in fields {
        let packet = enc.encode(f).expect("encode field");
        let mut seq = probe(&packet).expect("sequence header");
        seq.height *= 2;
        seq.interlaced = true;
        seq.top_field_first = true;
        seq.picture_coding_mode = 1;
        for u in split_parse_units(&packet).expect("units") {
            let payload = if u.code == ParseCode::SequenceHeader { seq.write().expect("header") } else { u.payload.to_vec() };
            push_unit(&mut out, u.code, &payload);
        }
        push_unit(&mut out, ParseCode::EndOfSequence, &[]);
    }
    out
}

fn push_unit(out: &mut Vec<u8>, code: ParseCode, payload: &[u8]) {
    out.extend_from_slice(&PARSE_INFO_PREFIX);
    out.push(code.byte());
    out.extend_from_slice(&(13 + payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(payload);
}

#[test]
fn fields_in_sequences_of_their_own_still_make_a_frame() {
    let fields = [synth_frame(64, 32, ChromaFormat::Yuv422, 8, 0), synth_frame(64, 32, ChromaFormat::Yuv422, 8, 3)];
    let alone: Vec<Frame> = fields
        .iter()
        .map(|f| {
            let mut enc = Encoder::new(EncoderConfig::new(64, 32, ChromaFormat::Yuv422, 8)).expect("encoder");
            decode_frame(&enc.encode(f).expect("encode")).expect("decode")
        })
        .collect();
    let frames = Decoder::new().decode(&field_stream(&fields)).expect("decode fields");
    assert_eq!(frames.len(), 1);
    for (y, row) in frames[0].y.chunks(64).enumerate() {
        assert_eq!(row, &alone[y % 2].y[y / 2 * 64..(y / 2 + 1) * 64], "row {y}");
    }
}

#[test]
fn a_field_is_never_paired_across_a_changed_header() {
    let field = synth_frame(64, 32, ChromaFormat::Yuv422, 8, 0);
    let mut stream = field_stream(std::slice::from_ref(&field));
    let mut seq = probe(&stream).expect("sequence header");
    seq.width *= 2;
    push_unit(&mut stream, ParseCode::SequenceHeader, &seq.write().expect("header"));
    assert!(matches!(Decoder::new().decode(&stream), Err(Error::Invalid(_))));
}

/// `bits` (spaces ignored) as bytes, filled up with `fill`.
fn bytes_of(bits: &str, fill: char) -> Vec<u8> {
    let mut b: Vec<char> = bits.chars().filter(|c| !c.is_whitespace()).collect();
    while !b.len().is_multiple_of(8) {
        b.push(fill);
    }
    b.chunks(8).map(|c| c.iter().fold(0, |v, &x| (v << 1) | u8::from(x == '1'))).collect()
}

/// `value` as an interleaved Exp-Golomb code.
fn uint(value: u32) -> String {
    let digits = format!("{:b}", u64::from(value) + 1);
    digits[1..].chars().map(|c| format!("0{c}")).collect::<String>() + "1"
}

/// An 8x8 Haar picture of depth 1 in one slice, with the given luma bytes and header variations.
fn small_picture(version: u8, extended: &str, scaler: u32, luma: &[u8]) -> Vec<u8> {
    let mut enc = Encoder::new(EncoderConfig::new(64, 32, ChromaFormat::Yuv444, 8)).expect("encoder");
    let mut seq = probe(&enc.encode(&synth_frame(64, 32, ChromaFormat::Yuv444, 8, 0)).expect("encode")).expect("sequence header");
    (seq.width, seq.height, seq.version_major) = (8, 8, version);
    let mut out = Vec::new();
    push_unit(&mut out, ParseCode::SequenceHeader, &seq.write().expect("header"));
    let header = [uint(3), uint(1), extended.into(), uint(1), uint(1), uint(0), uint(scaler), "0".into()].concat();
    let mut picture = vec![0; 4];
    picture.extend(bytes_of(&header, '0'));
    picture.extend([0, u8::try_from(luma.len() / scaler as usize).expect("length")]);
    picture.extend(luma);
    picture.extend([0, 0]);
    push_unit(&mut out, ParseCode::HighQualityPicture, &picture);
    out
}

#[test]
fn slice_size_scaler_may_exceed_one_byte() {
    let mut luma = bytes_of(&format!("{}0", uint(40)), '1');
    let small = decode_frame(&small_picture(2, "", 1, &luma)).expect("scaler 1");
    luma.resize(256, 0xFF);
    let large = decode_frame(&small_picture(2, "", 256, &luma)).expect("scaler 256");
    assert_eq!(small.y, large.y);
    assert_ne!(small.y[0], small.y[63], "the coefficient reaches the picture");
}

#[test]
fn a_different_horizontal_wavelet_is_refused_not_ignored() {
    let same = format!("1{}0", uint(3));
    let other = format!("1{}0", uint(1));
    assert!(decode_frame(&small_picture(3, &same, 1, &[])).is_ok());
    assert!(matches!(decode_frame(&small_picture(3, &other, 1, &[])), Err(Error::Unsupported(_))));
}

#[test]
fn extreme_coefficients_and_signal_ranges_do_not_overflow() {
    // The longest codes: every data bit 0, then every data bit 1, both signs.
    for pair in ["00", "01"] {
        for sign in ["0", "1"] {
            let luma = bytes_of(&format!("{}1{sign}", pair.repeat(31)), '1');
            let _ = decode_frame(&small_picture(2, "", 1, &luma));
        }
    }
    let stream = small_picture(2, "", 1, &[]);
    let mut seq = probe(&stream).expect("sequence header");
    seq.signal_range.luma_offset = i32::MAX;
    seq.signal_range.luma_excursion = i32::MAX;
    let mut hostile = Vec::new();
    push_unit(&mut hostile, ParseCode::SequenceHeader, &seq.write().expect("header"));
    assert!(matches!(probe(&hostile), Err(Error::Unsupported(_))));
}

/// One unit per field: header, picture and end of sequence.
fn field_sequences(count: u32) -> Vec<Vec<u8>> {
    let fields: Vec<Frame> = (0..count).map(|t| synth_frame(64, 32, ChromaFormat::Yuv422, 8, t)).collect();
    let stream = field_stream(&fields);
    let mut out = vec![Vec::new()];
    for u in split_parse_units(&stream).expect("units") {
        push_unit(out.last_mut().expect("sequence"), u.code, u.payload);
        if u.code == ParseCode::EndOfSequence {
            out.push(Vec::new());
        }
    }
    out.pop();
    out
}

#[test]
fn fields_of_unrelated_sequences_with_the_same_header_are_not_paired() {
    let f = field_sequences(4);
    let frame = |dec: &mut Decoder, parts: &[usize]| dec.decode(&parts.iter().flat_map(|&i| f[i].clone()).collect::<Vec<_>>());
    let whole = frame(&mut Decoder::new(), &[2, 3]).expect("fields 2 and 3").remove(0);

    // A first field followed by the first field of another frame, a repeat of itself, or the second
    // field of another frame.
    for next in [0, 2, 3] {
        let mut dec = Decoder::new();
        assert!(frame(&mut dec, &[0]).expect("first field").is_empty());
        assert!(matches!(frame(&mut dec, &[next]), Err(Error::Invalid(_))), "field {next} after field 0");
        if next == 2 {
            assert_eq!(frame(&mut dec, &[3]).expect("the rest of the new frame"), std::slice::from_ref(&whole));
        }
    }
    // A stream cut in the middle of a frame.
    let mut dec = Decoder::new();
    assert!(matches!(frame(&mut dec, &[1]), Err(Error::Invalid(_))));
    assert_eq!(frame(&mut dec, &[2, 3]).expect("next frame"), [whole]);
    // A splice between whole frames is no error, whatever the numbers.
    assert_eq!(frame(&mut Decoder::new(), &[2, 3, 0, 1]).expect("splice").len(), 2);
}

#[test]
fn a_held_field_does_not_outlive_a_known_discontinuity() {
    let f = field_sequences(4);
    let mut damaged = f[1].clone();
    damaged.truncate(damaged.len() / 2);

    // Without a reset, field 1 completes the frame field 0 began.
    let mut dec = Decoder::new();
    assert!(dec.decode(&f[0]).expect("first field").is_empty());
    let mut after_reset = dec.clone();
    let mut after_damage = dec.clone();
    assert_eq!(dec.decode(&f[1]).expect("second field").len(), 1);

    // The caller reports the discontinuity, or the decoder meets it as an error.
    after_reset.reset();
    assert!(after_damage.decode(&damaged).is_err());
    for mut dec in [after_reset, after_damage] {
        assert!(matches!(dec.clone().decode(&f[1]), Err(Error::Invalid(_))), "field 1 completes nothing");
        assert_eq!(dec.decode(&[&f[2][..], &f[3]].concat()).expect("next frame").len(), 1);
    }

    // Field 2 is unpaired and field 3 is lost with the rest of the call: 2 must not wait for another 3.
    let mut dec = Decoder::new();
    assert!(dec.decode(&[&f[0][..], &f[2], &f[3]].concat()).is_err());
    assert!(matches!(dec.decode(&f[3]), Err(Error::Invalid(_))));
}

#[test]
fn a_reset_decoder_still_decodes_pictures_without_a_header() {
    let stream = small_picture(2, "", 1, &[]);
    let mut dec = Decoder::new();
    let known = dec.decode(&stream).expect("with header");
    let mut picture = Vec::new();
    for u in split_parse_units(&stream).expect("units").iter().filter(|u| u.code == ParseCode::HighQualityPicture) {
        push_unit(&mut picture, u.code, u.payload);
    }
    dec.reset();
    assert_eq!(dec.decode(&picture).expect("without header"), known);
}

#[test]
fn a_header_keeps_its_field_order_and_clean_area() {
    let mut cfg = EncoderConfig::new(720, 480, ChromaFormat::Yuv422, 8);
    cfg.interlaced = true;
    for top_field_first in [true, false] {
        cfg.top_field_first = top_field_first;
        let mut seq = Encoder::new(cfg.clone()).expect("encoder").sequence_header().clone();
        (seq.clean_width, seq.left_offset) = (704, 8);
        assert_eq!(SequenceHeader::parse(&seq.write().expect("header")).expect("parse"), seq);
    }
}

/// An 8x8 4:4:4 Haar picture of depth 1 in one Low Delay slice of `slice_bytes`, whose luma length
/// field has `length_bits`.
fn low_delay_picture(slice_bytes: u32, length_bits: usize) -> Vec<u8> {
    let stream = small_picture(2, "", 1, &[]);
    let units = split_parse_units(&stream).expect("units");
    let mut out = Vec::new();
    push_unit(&mut out, ParseCode::SequenceHeader, units[0].payload);
    let header = [uint(3), uint(1), uint(1), uint(1), uint(slice_bytes), uint(1), "0".into()].concat();
    let luma = format!("{}0", uint(40));
    let slice = format!("0000000{:0length_bits$b}{luma}{}1", luma.len(), uint(20));
    let mut picture = vec![0; 4];
    picture.extend(bytes_of(&header, '0'));
    let end = picture.len() + slice_bytes as usize;
    picture.extend(bytes_of(&slice, '1'));
    picture.resize(end, 0xFF);
    push_unit(&mut out, ParseCode::LowDelayPicture, &picture);
    out
}

#[test]
fn low_delay_length_field_is_as_wide_as_the_slice_needs() {
    // intlog2(8 * bytes - 7): 8 bits for 32 bytes, 9 for 33.
    let a = decode_frame(&low_delay_picture(32, 8)).expect("32 bytes");
    let b = decode_frame(&low_delay_picture(33, 9)).expect("33 bytes");
    assert_ne!(a.y[0], a.cr[0], "the luma coefficient reaches the picture");
    assert_ne!(a.cb[0], a.cr[0], "the colour difference coefficient reaches the picture");
    assert_eq!((a.y, a.cb, a.cr), (b.y, b.cb, b.cr));
}

#[test]
fn custom_signal_ranges_take_their_depth_from_the_excursion() {
    let mut seq = probe(&small_picture(2, "", 1, &[])).expect("sequence header");
    seq.signal_range =
        SignalRange { luma_offset: 40, luma_excursion: 255, chroma_offset: 128, chroma_excursion: 200, bit_depth: 8, full_range: false };
    assert_eq!(SequenceHeader::parse(&seq.write().expect("header")).expect("parse").signal_range, seq.signal_range);
    seq.signal_range.chroma_excursion = 511;
    assert!(matches!(SequenceHeader::parse(&seq.write().expect("header")), Err(Error::Unsupported(_))));
}

#[test]
fn units_that_cannot_be_decoded_are_reported() {
    for code in [0xCC, 0xEC, 0x08] {
        let mut stream = small_picture(2, "", 1, &[]);
        push_unit(&mut stream, ParseCode::from_byte(code), &[0; 8]);
        assert!(matches!(Decoder::new().decode(&stream), Err(Error::Unsupported(_))), "parse code {code:#x}");
    }
}

#[test]
fn a_picture_of_unknown_length_does_not_swallow_the_next() {
    let mut enc = Encoder::new(EncoderConfig::new(64, 32, ChromaFormat::Yuv422, 8)).expect("encoder");
    let mut stream = Vec::new();
    for t in 0..3 {
        stream.extend(enc.encode(&synth_frame(64, 32, ChromaFormat::Yuv422, 8, t)).expect("encode"));
    }
    stream.extend(enc.finish());
    let known = Decoder::new().decode(&stream).expect("known lengths");
    let starts: Vec<usize> = stream.windows(5).enumerate().filter(|(_, w)| w == b"BBCD\xE8").map(|(i, _)| i).collect();
    for i in starts {
        stream[i + 5..i + 9].fill(0);
    }
    assert_eq!(known.len(), 3);
    assert_eq!(Decoder::new().decode(&stream).expect("unknown lengths"), known);
}

#[test]
fn depth_five_always_carries_its_quantisation_matrix() {
    let mut cfg = EncoderConfig::new(64, 64, ChromaFormat::Yuv444, 8);
    cfg.depth = 5;
    (cfg.slices_x, cfg.slices_y) = (1, 1);
    cfg.rate = RateControl::QuantIndex(0);
    let src = synth_frame(64, 64, ChromaFormat::Yuv444, 8, 1);
    let got = decode_frame(&Encoder::new(cfg).expect("encoder").encode(&src).expect("encode")).expect("decode");
    assert_eq!(got.y, src.y);
}
