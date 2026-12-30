//! Sun / NeXT audio files (`.au`, `.snd`).

use craft_audio::{AudioError, CodecId, Container, DecodeOptions, Decoder, decode, probe};

/// A file with these samples: encoding, rate, channels, a four-byte text and the length of the data.
pub fn file(encoding: u32, rate: u32, channels: u32, data: &[u8]) -> Vec<u8> {
    let mut out = b".snd".to_vec();
    for field in [28, data.len() as u32, encoding, rate, channels] {
        out.extend(field.to_be_bytes());
    }
    out.extend([0; 4]);
    out.extend(data);
    out
}

/// Frames of a left channel at 1/2 and a right one at -1/4, in every linear encoding.
#[test]
fn every_linear_encoding_gives_the_same_samples() {
    let linear: [(u32, Vec<u8>); 6] = [
        (2, vec![0x40, 0xE0]),
        (3, vec![0x40, 0, 0xE0, 0]),
        (4, vec![0x40, 0, 0, 0xE0, 0, 0]),
        (5, vec![0x40, 0, 0, 0, 0xE0, 0, 0, 0]),
        (6, [0.5f32.to_be_bytes(), (-0.25f32).to_be_bytes()].concat()),
        (7, [0.5f64.to_be_bytes(), (-0.25f64).to_be_bytes()].concat()),
    ];
    for (encoding, frame) in linear {
        let bytes = file(encoding, 11_025, 2, &frame.repeat(3));
        let (info, audio) = decode(&bytes, None).unwrap();
        assert_eq!((info.container, info.codec, info.sample_rate, info.frames), (Container::Au, CodecId::Pcm, 11_025, 3), "{encoding}");
        assert_eq!(audio.channels, [[0.5; 3], [-0.25; 3]], "{encoding}");
    }
}

/// G.711: silence, the loudest sample of each sign, and a seek, which counts bytes and not samples.
#[test]
fn mu_law_and_a_law_are_expanded() {
    for (encoding, codec, silence, plus, minus) in [(1, CodecId::MuLaw, 0xFF, 0x80, 0x00), (27, CodecId::ALaw, 0xD5, 0xAA, 0x2A)] {
        let bytes = file(encoding, 8000, 1, &[silence, plus, minus, silence]);
        let (info, audio) = decode(&bytes, None).unwrap();
        assert_eq!((info.codec, info.frames), (codec, 4));
        let s = &audio.channels[0];
        assert!(s[0].abs() < 0.001 && s[3].abs() < 0.001 && s[1] > 0.97 && s[2] == -s[1], "{codec:?}: {s:?}");
        let mut decoder = Decoder::from_bytes(&bytes, None, &DecodeOptions::default()).unwrap();
        decoder.seek(2).unwrap();
        assert_eq!(decoder.next_block().unwrap().unwrap().channels[0], s[2..]);
    }
}

/// A file written to a pipe does not know its length; a cut one has less than it says.
#[test]
fn an_unknown_or_too_long_length_reads_to_the_end() {
    let whole = file(3, 8000, 1, &[0x40, 0, 0x20, 0, 0x10, 0]);
    let samples = decode(&whole, None).unwrap().1;
    for length in [u32::MAX, 1000] {
        let mut bytes = whole.clone();
        bytes[8..12].copy_from_slice(&length.to_be_bytes());
        assert_eq!(probe(&bytes, None).unwrap().frames, 3);
        assert_eq!(decode(&bytes, None).unwrap().1, samples);
    }
}

/// What cannot be read is an error: samples were once searched for MPEG audio, and gave noise.
#[test]
fn a_file_that_cannot_be_read_is_an_error() {
    let mpeg = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/tone.mp2")).unwrap();
    assert!(matches!(decode(&file(23, 8000, 1, &mpeg), Some("au")), Err(AudioError::Unsupported(_))));
    let good = file(3, 8000, 1, &mpeg);
    for (field, value) in [(1, 0u32), (4, 0), (4, u32::MAX), (5, 0), (5, u32::MAX)] {
        let mut bytes = good.clone();
        bytes[field * 4..field * 4 + 4].copy_from_slice(&value.to_be_bytes());
        assert!(matches!(decode(&bytes, Some("au")), Err(AudioError::Malformed(_))), "field {field} = {value}");
    }
    for cut in 0..4 {
        assert!(decode(&good[..cut], Some("au")).map_or(0, |(_, audio)| audio.frames()) == 0, "cut at {cut}");
    }
    // Cut in the header, or before the samples it says there are.
    for cut in 4..28 {
        assert!(matches!(decode(&good[..cut], Some("au")), Err(AudioError::Malformed(_))), "cut at {cut}");
    }
}
