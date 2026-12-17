//! `Decoder::seek` in Vorbis in Matroska and WebM: the audio after a seek is the audio a decode from
//! the start has at the frame the seek returns, bit for bit. Matroska's timestamps are whole
//! milliseconds, as every block is at 32 kHz; at 44.1 and 48 kHz they are rounded. Streams come
//! from this crate's encoder (long blocks only) and from libvorbis through ffmpeg (short blocks at
//! the start and around clicks; skipped without ffmpeg). Ogg Vorbis is in `vorbis_stream.rs`.

use craft_audio::craft_media::matroska::{self, MkvWriter, MuxOptions, TrackKind, TrackSpec};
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
/// its audio starts, rounded down to a multiple of `unit_ms`. This crate's encoder gives this audio
/// long blocks of 2048 frames only; `block` declares another size for them, so that each packet
/// decodes to `block / 2` frames.
fn matroska_vorbis(buf: &AudioBuffer, start_ms: i64, unit_ms: i64, block: u32) -> Vec<u8> {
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
    for (i, (packet, _)) in packets.iter().enumerate() {
        // The first packet gives no audio, so the second starts where it does.
        let frame = (i as i64 - 1).max(0) * i64::from(block / 2);
        let ms = start_ms + frame * 1000 / i64::from(buf.sample_rate) / unit_ms * unit_ms;
        mkv.write_frame(0, ms * 1_000_000, true, packet, None).unwrap();
    }
    mkv.finish().unwrap().into_inner()
}

/// `file` with the packets `damaged` picks by their number no longer audio packets: the first bit says
/// so (Vorbis I §4.3.1). Their block sizes cannot be read, so a decode conceals them.
fn damage(file: &[u8], damaged: impl Fn(usize) -> bool) -> Vec<u8> {
    let mut out = file.to_vec();
    let index = matroska::open(file).unwrap();
    for (_, packet) in index.tracks[0].samples.iter().enumerate().filter(|&(i, _)| damaged(i)) {
        out[packet.offset as usize] |= 1;
    }
    out
}

/// After `seek(target)`, the next `COMPARED` frames (or the rest of the stream) are those `decode`
/// gives at `target`, for each target `targets` picks from the stream's length, in turn on one
/// decoder; then for the first one again once the stream was read to its end.
fn assert_seeks_land(name: &str, bytes: &[u8], targets: impl FnOnce(usize) -> Vec<usize>) {
    let (_, whole) = decode(bytes, None).unwrap();
    let mut d = Decoder::from_bytes(bytes, None, &DecodeOptions::default()).unwrap();
    let assert_lands = |d: &mut Decoder, target: usize| {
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
    };
    let targets = targets(whole.frames());
    for &target in &targets {
        assert_lands(&mut d, target);
    }
    assert_eq!(d.seek(whole.frames() as u64 + 1000).unwrap(), whole.frames() as u64, "{name}: seek past the end");
    while let Some(block) = d.next_block().unwrap() {
        assert_eq!(block.frames(), 0, "{name}: audio past the end");
    }
    assert_lands(&mut d, targets[0]);
}

#[test]
fn a_seek_in_matroska_vorbis_is_followed_by_the_audio_at_its_frame() {
    for rate in [32_000, 44_100, 48_000] {
        let audio = tones_and_noise(rate, 72_000);
        let targets = |n: usize| vec![0, 1, 700, 3000, 6000, 20_000, 20_517, 21_504, 45_000, n - 1500, n - 1];
        assert_seeks_land(&format!("ours at {rate} Hz"), &matroska_vorbis(&audio, 0, 1, 2048), targets);
        // A track that starts after 0, as audio that joins a video late: frames count from its start.
        assert_seeks_land(&format!("ours at {rate} Hz, starting at 5 s"), &matroska_vorbis(&audio, 5000, 1, 2048), targets);
        // The longest block Vorbis allows: the most audio lost with the first packet after a seek.
        assert_seeks_land(&format!("ours at {rate} Hz, blocks of 8192"), &matroska_vorbis(&audio, 0, 1, 8192), targets);
        // Several packets to a timestamp, so that it does not say which packet it is.
        assert_seeks_land(&format!("ours at {rate} Hz, timestamps of 100 ms"), &matroska_vorbis(&audio, 0, 100, 2048), targets);
    }
}

/// Seeks far apart, back and forth, in 20 s of audio.
#[test]
fn seeks_back_and_forth_in_matroska_vorbis_land_on_their_frames() {
    let audio = tones_and_noise(48_000, 960_000);
    let with_cues = matroska_vorbis(&audio, 0, 1, 2048);
    // The Cues and the entry that points at them under an ID no element has: a reader skips them.
    let mut without_cues = with_cues.clone();
    while let Some(at) = without_cues.windows(4).position(|id| id == [0x1C, 0x53, 0xBB, 0x6B]) {
        without_cues[at + 3] = 0x6A;
    }
    for (name, bytes) in [("with Cues", with_cues), ("without Cues", without_cues)] {
        assert_seeks_land(name, &bytes, |n| vec![400_000, 399_999, 70_001, 800_000, 1500, n - 5000, 0, 500_123]);
    }
}

/// What a decode from the start conceals has the same length after a seek, and the packet a seek
/// starts from is one that can be read.
#[test]
fn a_seek_past_damaged_packets_in_matroska_vorbis_lands_on_its_frame() {
    let file = matroska_vorbis(&tones_and_noise(48_000, 72_000), 0, 1, 2048);
    for damaged in [&[0][..], &[0, 1], &[1], &[2], &[20], &[20, 21, 22], &[70]] {
        assert_seeks_land(&format!("packets {damaged:?} damaged"), &damage(&file, |i| damaged.contains(&i)), |n| {
            (0..n).step_by(1000).chain([20_517, 21_504, n - 1]).collect()
        });
    }
}

#[test]
fn a_seek_among_the_short_blocks_of_libvorbis_is_followed_by_the_audio_at_its_frame() {
    // libvorbis: short blocks (256) at the start and around a click every half second.
    let Some(ff) = super::testkit::ffmpeg_or_skip("vorbis seek") else { return };
    for rate in [32_000, 44_100, 48_000] {
        let out = super::testkit::fixtures_dir("vorbis-seek").join(format!("clicks-{rate}.webm"));
        let made = super::testkit::fixtures::generate(&out, |tmp| {
            let source = format!("aevalsrc=0.05*sin(2*PI*440*t)+if(lt(mod(t\\,0.5)\\,0.001)\\,0.9\\,0)|0.05*sin(2*PI*660*t):s={rate}:d=2");
            Command::new(&ff)
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", &source, "-c:a", "libvorbis", "-f", "webm"])
                .arg(tmp)
                .output()
                .is_ok_and(|o| o.status.success())
        });
        let Some(path) = made.or_else(|| craft_media_testkit::skip("vorbis seek: this ffmpeg cannot write libvorbis")) else { return };
        let webm = std::fs::read(path).unwrap();
        let targets = |n: usize| {
            let click = rate as usize / 2;
            let mut targets = vec![1, 100, 700, 2000, 12_345, n - 1000, n - 1];
            // Into the short blocks around the first click, and on past them while a seek decodes
            // from before them.
            targets.extend((click - 1000..click + 7000).step_by(250));
            targets
        };
        assert_seeks_land(&format!("libvorbis at {rate} Hz"), &webm, targets);
        // Damaged packets after blocks of both sizes.
        assert_seeks_land(&format!("damaged libvorbis at {rate} Hz"), &damage(&webm, |i| i % 5 == 3), targets);
    }
}
