//! `Decoder::seek` in Vorbis in Matroska and WebM: the audio after a seek is the audio a decode from
//! the start has at the frame the seek returns, bit for bit. At 32 kHz every block gives a whole
//! number of milliseconds, the unit of Matroska's timestamps, so nothing is rounded. Streams come
//! from this crate's encoder (long blocks only) and from libvorbis through ffmpeg (short blocks at
//! the start and around clicks; skipped without ffmpeg). Ogg Vorbis is in `vorbis_stream.rs`.

use craft_audio::craft_media::matroska::{MkvWriter, MuxOptions, TrackKind, TrackSpec};
use craft_audio::craft_media::xiph_lace;
use craft_audio::vorbis::encoder::{Encoder, EncoderConfig};
use craft_audio::{AudioBuffer, DecodeOptions, Decoder, decode};
use std::io::Cursor;
use std::process::Command;

/// Frames compared after each seek: several blocks, so audio from another place cannot match.
const COMPARED: usize = 4096;

/// A tone in each channel with a little noise.
fn tones_and_noise(rate: u32, frames: usize) -> AudioBuffer {
    let mut seed = 0x2545_f491u32;
    let channels = (0..2)
        .map(|c| {
            (0..frames)
                .map(|i| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    let noise = (seed % 2000) as f32 / 1000.0 - 1.0;
                    let t = i as f32 / rate as f32;
                    (std::f32::consts::TAU * (220.0 + 110.0 * c as f32) * t).sin() * 0.3 + noise * 0.05
                })
                .collect()
        })
        .collect();
    AudioBuffer { sample_rate: rate, channels }
}

/// `buf` as Vorbis in Matroska on a timeline that starts `start_ms` after 0, each packet at the time
/// its audio starts. This crate's encoder gives this audio long blocks of 2048 frames only; `block`
/// declares another size for them, so that each packet decodes to `block / 2` frames.
fn matroska_vorbis(buf: &AudioBuffer, start_ms: i64, block: u32) -> Vec<u8> {
    let mut enc = Encoder::new(EncoderConfig::new(buf.sample_rate, buf.channels.len(), 3.0)).unwrap();
    let mut identification = enc.identification();
    // The exponents of the long and the short block (Vorbis I §4.2.2).
    identification[28] = (block.ilog2() as u8) << 4 | identification[28] & 15;
    // A comment header with no vendor and no comments (§5.2.1).
    let comment = [&[3u8][..], b"vorbis", &[0; 8], &[1]].concat();
    let mut track = TrackSpec::new(TrackKind::Audio, "A_VORBIS");
    track.codec_private = xiph_lace(&[identification, comment, enc.setup()]).unwrap();
    track.audio = Some((f64::from(buf.sample_rate), buf.channels.len() as u64, None));
    let mut mkv = MkvWriter::new(Cursor::new(Vec::new()), vec![track], MuxOptions::default()).unwrap();
    let planar: Vec<&[f32]> = buf.channels.iter().map(Vec::as_slice).collect();
    let mut packets = enc.encode(&planar).unwrap();
    packets.extend(enc.finish().unwrap());
    let packet_ms = i64::from(block / 2) * 1000 / i64::from(buf.sample_rate);
    for (i, (packet, _)) in packets.iter().enumerate() {
        // The first packet gives no audio, so the second starts where it does.
        let ms = start_ms + (i as i64 - 1).max(0) * packet_ms;
        mkv.write_frame(0, ms * 1_000_000, true, packet, None).unwrap();
    }
    mkv.finish().unwrap().into_inner()
}

/// After `seek(target)`, the next `COMPARED` frames (or the rest of the stream) are those `decode`
/// gives at `target`, for each target `targets` picks from the stream's length, in turn on one
/// decoder.
fn assert_seeks_land(name: &str, bytes: &[u8], targets: impl FnOnce(usize) -> Vec<usize>) {
    let (_, whole) = decode(bytes, None).unwrap();
    let mut d = Decoder::from_bytes(bytes, None, &DecodeOptions::default()).unwrap();
    for target in targets(whole.frames()) {
        assert_eq!(d.seek(target as u64).unwrap(), target as u64, "{name}: seek to {target}");
        let want = (whole.frames() - target).min(COMPARED);
        let mut got: Vec<Vec<f32>> = vec![Vec::new(); whole.channels.len()];
        while got[0].len() < want {
            let Some(block) = d.next_block().unwrap() else { break };
            for (g, c) in got.iter_mut().zip(block.channels) {
                g.extend(c);
            }
        }
        for (c, (g, w)) in got.iter().zip(&whole.channels).enumerate() {
            assert!(g.len() >= want, "{name}: {} frames after a seek to {target}, not {want}", g.len());
            assert!(g[..want] == w[target..target + want], "{name}: channel {c} after a seek to {target} is not the audio at {target}");
        }
    }
}

#[test]
fn a_seek_in_matroska_vorbis_is_followed_by_the_audio_at_its_frame() {
    let audio = tones_and_noise(32_000, 72_000);
    let targets = |n: usize| vec![0, 1, 700, 3000, 6000, 20_000, 20_517, 45_000, n - 1500, n - 1];
    assert_seeks_land("ours", &matroska_vorbis(&audio, 0, 2048), targets);
    // A track that starts after 0, as audio that joins a video late: frames count from its start.
    assert_seeks_land("ours, starting at 5 s", &matroska_vorbis(&audio, 5000, 2048), targets);
    // The longest block Vorbis allows: the most audio lost with the first packet after a seek.
    assert_seeks_land("ours, blocks of 8192", &matroska_vorbis(&audio, 0, 8192), targets);

    // libvorbis: short blocks (256) at the start and around a click every half second.
    let Some(ff) = super::testkit::ffmpeg_or_skip("vorbis seek") else { return };
    let out = super::testkit::fixtures_dir("vorbis-seek").join("clicks-32k.webm");
    let made = super::testkit::fixtures::generate(&out, |tmp| {
        let source = "aevalsrc=0.05*sin(2*PI*440*t)+if(lt(mod(t\\,0.5)\\,0.001)\\,0.9\\,0)|0.05*sin(2*PI*660*t):s=32000:d=2";
        Command::new(&ff)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", source, "-c:a", "libvorbis", "-f", "webm"])
            .arg(tmp)
            .output()
            .is_ok_and(|o| o.status.success())
    });
    let Some(path) = made.or_else(|| craft_media_testkit::skip("vorbis seek: this ffmpeg cannot write libvorbis")) else { return };
    let webm = std::fs::read(path).unwrap();
    assert_seeks_land("libvorbis", &webm, |n| {
        let click = 16_000;
        let mut targets = vec![1, 100, 700, 2000, 12_345, n - 1000, n - 1];
        // Into the short blocks around the first click, and on past them while a seek decodes
        // from before them.
        targets.extend((click - 1000..click + 7000).step_by(250));
        targets
    });
}
