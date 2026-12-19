//! The length `probe` reports for an MP3 with a LAME tag is the length `decode` produces.

use craft_audio::{decode, probe};

/// A silent MPEG-1 Layer III frame: 128 kbps, 44.1 kHz, stereo, zero side info.
fn frame() -> Vec<u8> {
    let mut frame = vec![0u8; 417];
    frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
    frame
}

/// An Info frame (no optional fields) with a LAME tag giving `delay` and `padding`, then
/// `frames` audio frames.
fn tagged_mp3(frames: usize, delay: u16, padding: u16) -> Vec<u8> {
    let mut info = frame();
    // after the header and the 32 bytes of stereo side info: the tag id and its flags
    info[36..40].copy_from_slice(b"Info");
    info[44..48].copy_from_slice(b"LAME");
    // delay and padding, 12 bits each, 21 bytes into the LAME tag
    info[65..68].copy_from_slice(&[(delay >> 4) as u8, ((delay & 15) << 4) as u8 | (padding >> 8) as u8, padding as u8]);
    [info, frame().repeat(frames)].concat()
}

#[test]
fn mp3_probe_length_matches_the_decoded_length() {
    // End padding 0 is what a stream copy cut leaves: less than the decoder's own delay, so the
    // decoded audio ends before the frames' samples less the delay and the padding.
    for padding in [0, 1296] {
        let file = tagged_mp3(8, 576, padding);
        let (_, buf) = decode(&file, Some("mp3")).unwrap();
        // the frames' samples less the encoder's delay and the larger of padding and decoder delay
        assert_eq!(buf.frames() as u64, 8 * 1152 - 576 - u64::from(padding.max(529)), "decoded frames, end padding {padding}");
        assert_eq!(probe(&file, Some("mp3")).unwrap().frames, buf.frames() as u64, "probed frames, end padding {padding}");
    }
}
