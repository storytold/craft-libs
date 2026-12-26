//! Ogg Opus files (`EncodeFormat::Opus`): read back with this crate's decoder at the exact length,
//! and, where ffmpeg is installed, with ffmpeg's two Opus decoders, which apply the pre-skip and
//! the end trimming.

use std::io::Cursor;
use std::process::Command;

use craft_audio::craft_media::ogg;
use craft_audio::{AudioBuffer, AudioError, ChannelLayout, CodecId, Container, EncodeFormat, EncodeOptions, FileEncoder, decode, encode};

/// A different tone on each channel, so a channel can be traced from input to output.
fn tones(channels: usize, frames: usize) -> AudioBuffer {
    let channel = |c: usize| {
        let step = (220.0 + 110.0 * c as f32) * std::f32::consts::TAU / 48_000.0;
        (0..frames).map(|i| (i as f32 * step).sin() * 0.3).collect()
    };
    AudioBuffer { sample_rate: 48_000, channels: (0..channels).map(channel).collect() }
}

fn correlation(a: &[f32], b: &[f32]) -> f64 {
    let (mut ab, mut aa, mut bb) = (0f64, 0f64, 0f64);
    for (&x, &y) in a.iter().zip(b) {
        ab += f64::from(x) * f64::from(y);
        aa += f64::from(x) * f64::from(x);
        bb += f64::from(y) * f64::from(y);
    }
    ab / (aa * bb).sqrt().max(1e-20)
}

/// The file's pages: (granule position, header type flags) of each.
fn pages(file: &[u8]) -> Vec<(i64, u8)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 27 <= file.len() {
        assert_eq!(&file[at..at + 4], b"OggS", "page at {at}");
        let segments = usize::from(file[at + 26]);
        let body: usize = file[at + 27..at + 27 + segments].iter().map(|&n| usize::from(n)).sum();
        let granule = i64::from_le_bytes(file[at + 6..at + 14].try_into().unwrap());
        out.push((granule, file[at + 5]));
        at += 27 + segments + body;
    }
    assert_eq!(at, file.len());
    out
}

/// Mono and stereo decode to exactly the frames written, the encoder's delay skipped: the output
/// lines up with the input, sample for sample.
#[test]
fn opus_decodes_to_the_frames_written() {
    for channels in [1, 2] {
        for frames in [1, 959, 960, 961, 48_000, 48_077] {
            let buf = tones(channels, frames);
            let file = encode(&buf, &EncodeOptions::new(EncodeFormat::Opus)).unwrap();
            let (info, out) = decode(&file, Some("opus")).unwrap();
            assert_eq!((info.container, info.codec, info.sample_rate, info.damaged), (Container::Ogg, CodecId::Opus, 48_000, 0));
            assert_eq!((info.frames, out.frames(), out.channels.len()), (frames as u64, frames, channels), "{channels} ch, {frames} frames");
            if frames >= 48_000 {
                for (c, (want, got)) in buf.channels.iter().zip(&out.channels).enumerate() {
                    let r = correlation(&want[960..], &got[960..]);
                    assert!(r > 0.98, "{channels} ch, channel {c}: correlation {r:.4}");
                }
            }
        }
    }
}

/// The OpusHead's pre-skip, read from a file.
fn pre_skip(file: &[u8]) -> u16 {
    let parsed = ogg::open(file).unwrap();
    let head = &parsed.streams[0].headers[0];
    u16::from_le_bytes([head[10], head[11]])
}

/// The headers are `OpusHead` (mapping family 0, the encoder's pre-skip, 48 kHz input) and
/// `OpusTags` on pages of their own; the last page ends the stream with the granule position of
/// the pre-skip plus the audio, below that of the 20 ms packets it holds (RFC 7845 §4.4).
#[test]
fn the_pages_carry_the_pre_skip_and_the_exact_end() {
    // A length that leaves the last packet part padding, whatever the encoder's delay.
    let delay = usize::from(pre_skip(&encode(&tones(2, 960), &EncodeOptions::new(EncodeFormat::Opus)).unwrap()));
    let frames = 48_000 + 480 - delay % 960;
    let file = encode(&tones(2, frames), &EncodeOptions::new(EncodeFormat::Opus)).unwrap();
    let parsed = ogg::open(file.as_slice()).unwrap();
    let stream = &parsed.streams[0];
    let head = &stream.headers[0];
    assert_eq!(&head[..8], b"OpusHead");
    let pre_skip = u16::from_le_bytes([head[10], head[11]]);
    assert_eq!((head[8], head[9], u32::from_le_bytes(head[12..16].try_into().unwrap()), head[18]), (1, 2, 48_000, 0));
    assert!(pre_skip > 0);
    assert_eq!(&stream.headers[1][..8], b"OpusTags");
    let pages = pages(&file);
    assert_eq!(pages[0], (0, 0x02), "OpusHead alone on the first page");
    assert_eq!(pages[1], (0, 0x00), "OpusTags on a page of its own");
    let (last, flags) = *pages.last().unwrap();
    assert_eq!(flags & 0x04, 0x04, "end of stream");
    assert_eq!(last, i64::from(pre_skip) + frames as i64);
    let coded = (u64::from(pre_skip) + frames as u64).div_ceil(960) as i64 * 960;
    assert!(last < coded, "the last page trims the padding: {last} < {coded}");
    let granules: Vec<i64> = pages[2..].iter().map(|p| p.0).collect();
    assert!(granules.windows(2).all(|w| w[0] < w[1]), "{granules:?}");
}

/// Blocks of any sizes give the bytes `encode` gives, and a file with no audio still has its
/// headers and decodes to nothing.
#[test]
fn opus_streams_the_bytes_of_encode() {
    let buf = tones(2, 30_000);
    let opts = EncodeOptions::new(EncodeFormat::Opus).with_bitrate(96_000);
    let whole = encode(&buf, &opts).unwrap();
    let mut enc = FileEncoder::new(Cursor::new(Vec::new()), &opts, 48_000, 2).unwrap();
    assert_eq!(enc.bitrate(), Some(96_000));
    let mut at = 0;
    for n in [1, 959, 4097, 0, 9000, 15_943] {
        let block: Vec<&[f32]> = buf.channels.iter().map(|c| &c[at..]).collect();
        enc.write(&block, n).unwrap();
        at += n;
    }
    assert_eq!(at, buf.frames());
    assert!(enc.finish().unwrap().into_inner() == whole);

    let empty = encode(&AudioBuffer::new(48_000, 1, 0), &EncodeOptions::new(EncodeFormat::Opus)).unwrap();
    let (info, out) = decode(&empty, Some("opus")).unwrap();
    assert_eq!((info.frames, out.frames()), (0, 0));
    // The audio page all of whose packet is trimmed: an Ogg Opus stream needs one.
    let pages = pages(&empty);
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[2].0, i64::from(pre_skip(&empty)));
}

/// What Ogg Opus cannot hold here is refused before anything is written: rates other than 48 kHz
/// (there is no resampler), more than two channels (mapping family 1 needs a multistream encoder),
/// and a constant quality (the encoder is constant bit rate).
#[test]
fn opus_refuses_what_it_cannot_hold() {
    let opts = EncodeOptions::new(EncodeFormat::Opus);
    assert!(matches!(opts.check(44_100, 2), Err(AudioError::Unsupported(_))));
    assert!(opts.check(48_000, 3).is_err());
    assert!(opts.check(48_000, 1).is_ok() && opts.check(48_000, 2).is_ok());
    assert!(opts.with_layout(ChannelLayout::from_mask(0x600)).check(48_000, 2).is_err());
    assert!(EncodeOptions::new(EncodeFormat::Opus).with_quality(0.5).check(48_000, 2).is_err());
    assert!(encode(&tones(3, 960), &EncodeOptions::new(EncodeFormat::Opus)).is_err());
}

/// ffmpeg's decoder `decoder` of `file`, as planar `f32`.
fn ffmpeg_decode(ff: &std::path::Path, decoder: &str, file: &[u8], name: &str, channels: usize) -> Vec<Vec<f32>> {
    let path = crate::integration::codecs::testkit::fixtures_dir("opus_file").join(name);
    std::fs::write(&path, file).unwrap();
    let out = Command::new(ff)
        .args(["-v", "error", "-xerror", "-c:a", decoder, "-i"])
        .arg(&path)
        .args(["-f", "f32le", "-c:a", "pcm_f32le", "-"])
        .output()
        .unwrap();
    assert!(out.status.success() && out.stderr.is_empty(), "{name} {decoder}: {}", String::from_utf8_lossy(&out.stderr));
    let pcm: Vec<f32> = out.stdout.as_chunks::<4>().0.iter().map(|&b| f32::from_le_bytes(b)).collect();
    (0..channels).map(|c| pcm.iter().skip(c).step_by(channels).copied().collect()).collect()
}

/// ffmpeg's own Opus decoder and libopus (when this ffmpeg has it) skip the pre-skip and trim the
/// end: the file decodes to exactly the frames written, each channel in place, a file with no
/// audio included.
#[test]
fn ffmpeg_applies_the_pre_skip_and_the_end_trim() {
    let ff = require_ffmpeg!();
    let list = Command::new(&ff).args(["-hide_banner", "-decoders"]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap();
    let mut decoders = vec!["opus"];
    if list.lines().any(|l| l.split_whitespace().nth(1) == Some("libopus")) {
        decoders.push("libopus");
    }
    for channels in [1, 2] {
        for frames in [0, 1, 960, 48_077] {
            let buf = tones(channels, frames);
            let file = encode(&buf, &EncodeOptions::new(EncodeFormat::Opus)).unwrap();
            for decoder in &decoders {
                let out = ffmpeg_decode(&ff, decoder, &file, &format!("tones{channels}_{frames}.opus"), channels);
                for (c, got) in out.iter().enumerate() {
                    assert_eq!(got.len(), frames, "{decoder}, {channels} ch, {frames} frames: channel {c} length");
                    if frames > 960 {
                        let r = correlation(&buf.channels[c][960..], &got[960..]);
                        assert!(r > 0.98, "{decoder}, {channels} ch: channel {c} correlation {r:.4}");
                    }
                }
            }
        }
    }
}
