//! Multimedia files this crate has no demuxer for.

use craft_audio::{AudioError, decode, probe, tracks};

/// The start of an AVI, FLV, ASF, program stream, transport stream and M2TS file.
fn starts() -> Vec<(&'static str, Vec<u8>)> {
    let packets = |size: usize, at: usize| (0..size * 6).map(|i| if i % size == at { 0x47 } else { 0 }).collect();
    vec![
        ("avi", b"RIFF\0\0\x10\0AVI LIST".to_vec()),
        ("flv", b"FLV\x01\x05\0\0\0\x09\0\0\0\0".to_vec()),
        ("wma", vec![0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0, 0xAA, 0, 0x62, 0xCE, 0x6C]),
        ("mpg", vec![0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 0, 0, 3, 0xF8]),
        ("ts", packets(188, 0)),
        ("m2ts", packets(192, 4)),
    ]
}

/// The readers found the MPEG audio frames inside such a file and decoded them with the video and
/// the packet headers between them, as noise.
#[test]
fn mpeg_audio_inside_another_container_is_unsupported_not_noise() {
    let mp2 = include_bytes!("../fixtures/tone.mp2");
    assert!(decode(mp2, Some("mp2")).is_ok());
    for (ext, mut file) in starts() {
        file.extend_from_slice(mp2);
        // The extension does not matter: the bytes say what the file is.
        for hint in [Some(ext), Some("mp3"), None] {
            assert!(matches!(decode(&file, hint), Err(AudioError::Unsupported(_))), "decode {ext} as {hint:?}");
            assert!(matches!(probe(&file, hint), Err(AudioError::Unsupported(_))), "probe {ext} as {hint:?}");
            assert!(matches!(tracks(&file, hint), Err(AudioError::Unsupported(_))), "tracks {ext} as {hint:?}");
        }
    }
}
