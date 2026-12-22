//! A-law and µ-law in CAF, as `afconvert` and ffmpeg write them.

use craft_audio::{CodecId, Container, decode};

/// A mono CAF file of 1-byte packets.
fn caf(format: &[u8; 4], bits: u32, data: &[u8]) -> Vec<u8> {
    let mut b = b"caff\0\x01\0\0desc".to_vec();
    b.extend(32u64.to_be_bytes());
    b.extend(8000f64.to_be_bytes());
    b.extend(format);
    // Flags, bytes and frames per packet, channels, bits per channel.
    for v in [0, 1, 1, 1, bits] {
        b.extend(u32::to_be_bytes(v));
    }
    b.extend(b"data");
    b.extend((data.len() as u64 + 4).to_be_bytes());
    b.extend([0; 4]);
    b.extend(data);
    b
}

/// The decoder refused the 8 bits per sample that the file states, as malformed audio.
#[test]
fn a_law_and_mu_law_in_caf_decode() {
    // The loudest negative code, the loudest positive one and the quietest.
    for (format, codec, codes) in [(b"ulaw", CodecId::MuLaw, [0x00, 0x80, 0xFF]), (b"alaw", CodecId::ALaw, [0x2A, 0xAA, 0xD5])] {
        for bits in [8, 0] {
            let (info, buf) = decode(&caf(format, bits, &codes), Some("caf")).unwrap_or_else(|e| panic!("{codec:?}, {bits} bits: {e}"));
            assert_eq!((info.container, info.codec, info.sample_rate), (Container::Caf, codec, 8000));
            let [low, high, quiet] = buf.channels[0][..] else { panic!("{} frames", buf.frames()) };
            assert!(low < -0.9 && high > 0.9 && quiet.abs() < 0.001, "{codec:?}: {low} {high} {quiet}");
        }
    }
}
