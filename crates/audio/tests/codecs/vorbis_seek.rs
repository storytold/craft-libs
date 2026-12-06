//! `Decoder::seek` in Ogg Vorbis: the audio after a seek is the audio a decode from the start has
//! at the frame the seek returns, bit for bit. Streams come from this crate's encoder (long blocks
//! only; one on a timeline that starts after 0) and from libvorbis through ffmpeg (short blocks at
//! the start and around clicks; skipped without ffmpeg).

use craft_audio::craft_media::ogg::PageWriter;
use craft_audio::vorbis::encoder::{Encoder, EncoderConfig};
use craft_audio::{AudioBuffer, DecodeOptions, Decoder, OggVorbisOptions, decode, encode_ogg_vorbis};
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

/// `buf` as Ogg Vorbis on a timeline that starts `start` frames after 0: every granule position is
/// `start` higher, as in a recording joined partway through a stream (Vorbis I §A.2).
fn ogg_vorbis_starting_at(buf: &AudioBuffer, start: i64) -> Vec<u8> {
    let mut enc = Encoder::new(EncoderConfig::new(buf.sample_rate, buf.channels.len(), 3.0)).unwrap();
    let mut pages = PageWriter::new(1);
    // A comment header with no vendor and no comments (§5.2.1).
    let comment = [&[3u8][..], b"vorbis", &[0; 8], &[1]].concat();
    let mut out = pages.header(&enc.identification());
    out.extend(pages.header(&comment));
    out.extend(pages.header(&enc.setup()));
    let planar: Vec<&[f32]> = buf.channels.iter().map(Vec::as_slice).collect();
    let mut packets = enc.encode(&planar).unwrap();
    packets.extend(enc.finish().unwrap());
    for (i, (packet, granule)) in packets.iter().enumerate() {
        out.extend(pages.packet(packet, granule + start));
        // The first packet, which gives no audio, on a page of its own, as `encode_ogg_vorbis` writes it.
        if i == 0 {
            out.extend(pages.flush());
        }
    }
    out.extend(pages.finish(None));
    out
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
fn a_seek_in_ogg_vorbis_is_followed_by_the_audio_at_its_frame() {
    // This crate's encoder: long blocks (2048) only.
    let audio = tones_and_noise(48_000, 72_000);
    let ogg = encode_ogg_vorbis(&audio, &OggVorbisOptions::new(3.0)).unwrap();
    assert_seeks_land("ours", &ogg, |n| vec![1, 700, 3000, 20_000, 20_517, 45_000, n - 1500, n - 1]);
    // The same on a timeline that starts after 0: frames count from the first one decoded.
    let late = ogg_vorbis_starting_at(&audio, 5000);
    assert_seeks_land("ours, starting at 5000", &late, |n| vec![0, 1, 700, 3000, 6000, 20_000, n - 1]);

    // libvorbis: short blocks (256) at the start and around a click every half second.
    let Some(ff) = super::testkit::ffmpeg_or_skip("vorbis seek") else { return };
    let out = super::testkit::fixtures_dir("vorbis-seek").join("clicks.ogg");
    let made = super::testkit::fixtures::generate(&out, |tmp| {
        let source = "aevalsrc=0.05*sin(2*PI*440*t)+if(lt(mod(t\\,0.5)\\,0.001)\\,0.9\\,0)|0.05*sin(2*PI*660*t):s=48000:d=2";
        Command::new(&ff)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", source, "-c:a", "libvorbis", "-f", "ogg"])
            .arg(tmp)
            .output()
            .is_ok_and(|o| o.status.success())
    });
    let Some(path) = made.or_else(|| craft_media_testkit::skip("vorbis seek: this ffmpeg cannot write libvorbis")) else { return };
    let ogg = std::fs::read(path).unwrap();
    assert_seeks_land("libvorbis", &ogg, |n| {
        let click = 24_000;
        let mut targets = vec![1, 100, 700, 2000, 12_345, n - 1000, n - 1];
        // Into the short blocks around the first click, and on past them while a seek decodes
        // from before them.
        targets.extend((click - 1000..click + 7000).step_by(250));
        targets
    });
}
