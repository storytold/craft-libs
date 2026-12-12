//! `Decoder::seek` in Ogg Opus gives the samples of a decode from the start, from the first frame
//! after the seek. The file is written here: this crate's Opus encoder (20 ms CELT frames) and
//! craft-media's Ogg page writer, so the test needs no ffmpeg.

use craft_audio::craft_media::ogg::{PageWriter, opus_tags};
use craft_audio::opus::Encoder;
use craft_audio::{DecodeOptions, Decoder};

use super::common::snr_db;

/// `frames` frames of stereo white noise of amplitude 0.3, interleaved (a fixed xorshift, so every
/// run writes the same file).
fn noise(frames: usize) -> Vec<f32> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    (0..frames * 2)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.6
        })
        .collect()
}

/// An Ogg Opus file of `pcm` (interleaved stereo) as RFC 7845 §4 lays it out: each packet's
/// granule position counts the samples decoded so far, the pre-skip included, and the last page
/// trims the padding.
fn ogg_opus(pcm: &[f32]) -> Vec<u8> {
    let mut enc = Encoder::new(2, 128_000).unwrap();
    let pre_skip = usize::from(enc.pre_skip());
    let frames = pcm.len() / 2;
    let mut input = pcm.to_vec();
    input.resize((frames + pre_skip).div_ceil(Encoder::FRAME_SIZE) * Encoder::FRAME_SIZE * 2, 0.0);
    let mut pages = PageWriter::new(1);
    let mut out = pages.header(&enc.opus_head());
    out.extend(pages.header(&opus_tags("seek test", &[])));
    for (i, frame) in input.as_chunks::<{ Encoder::FRAME_SIZE * 2 }>().0.iter().enumerate() {
        let packet = enc.encode_float(frame).unwrap();
        out.extend(pages.packet(&packet, ((i + 1) * Encoder::FRAME_SIZE) as i64));
    }
    out.extend(pages.finish(Some((pre_skip + frames) as i64)));
    out
}

/// Interleaved samples of the next `frames` frames of `dec`, or of all the rest with `None`.
fn read(dec: &mut Decoder<'_>, frames: Option<usize>) -> Vec<f32> {
    let mut out = Vec::new();
    while frames.is_none_or(|n| out.len() < n * 2) {
        let Some(block) = dec.next_block().unwrap() else { break };
        out.extend((0..block.frames()).flat_map(|i| [block.channels[0][i], block.channels[1][i]]));
    }
    if let Some(n) = frames {
        out.truncate(n * 2);
    }
    out
}

/// CELT predicts each band's log energy from the frame before (RFC 6716 §4.3.2.1), so after a
/// seek the energies the decoder reset linger: their difference in log energy from a decode from
/// the start halves with every 20 ms frame decoded before the target, and once it is small the
/// output error falls by about 6 dB a frame. Measured on this noise, not a bound for every stream:
/// with the 80 ms pre-roll RFC 7845 §4.6 asks for at least, the first 20 ms after a seek are only
/// about 20 dB from a decode from the start (libopus too); with 320 ms they are about 90 dB from
/// it. 60 dB sits between with margin both ways: 200 ms of pre-roll reaches about 58 dB and fails.
#[test]
fn a_seek_in_ogg_opus_gives_the_samples_of_a_decode_from_the_start() {
    let file = ogg_opus(&noise(48_000));
    let whole = read(&mut Decoder::from_bytes(&file, None, &DecodeOptions::default()).unwrap(), None);
    assert_eq!(whole.len(), 48_000 * 2);
    for target in [20_000, 31_234, 40_000] {
        let mut dec = Decoder::from_bytes(&file, None, &DecodeOptions::default()).unwrap();
        assert_eq!(dec.seek(target as u64).unwrap(), target as u64);
        let after = read(&mut dec, Some(960));
        let from_start = &whole[target * 2..(target + 960) * 2];
        // `snr_db` compares the common length: a short read must not pass on what it lacks.
        assert_eq!(after.len(), from_start.len(), "frames after a seek to {target}");
        let snr = snr_db(from_start, &after);
        assert!(snr >= 60.0, "the first 20 ms after a seek to {target} are {snr:.1} dB from a decode from the start");
    }
}
