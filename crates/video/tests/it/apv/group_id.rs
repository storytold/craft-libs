//! The frame's group number in the unit header. RFC 9924 reserves 0 (for frame units) and 0xFFFF,
//! but cameras number their frames 0, 1, 2, ... and let the 16 bits wrap, so both turn up in real
//! recordings. The decoder takes them like any other number.

use craft_video::apv::*;

const W: u32 = 64;
const H: u32 = 32;

fn encode(seed: usize) -> Vec<u8> {
    let profile = Profile::P422_10;
    let mut f = Frame::new(W, H, profile.default_chroma(), profile.default_bit_depth(), false);
    for (i, s) in f.y.iter_mut().enumerate() {
        *s = (64 + (i * seed) % 800) as u16;
    }
    let mut cfg = EncoderConfig::new(profile, W, H);
    cfg.qp = Some(16);
    Encoder::with_config(cfg).unwrap().encode(&f).unwrap()
}

/// `au` with the group number of its first unit replaced: after the signature (4 bytes) and the
/// unit's size (4) come its type (1) and the group number (2).
fn numbered(au: &[u8], group: u16) -> Vec<u8> {
    let mut au = au.to_vec();
    au[9..11].copy_from_slice(&group.to_be_bytes());
    au
}

#[test]
fn a_camera_counting_frames_through_0_and_0xffff_decodes_every_picture() {
    for (seed, group) in [(11, 65534), (23, 65535), (37, 0), (53, 1)] {
        let au = encode(seed);
        let expected = decode_frame(&au).unwrap().y;
        let got = decode_frame(&numbered(&au, group)).unwrap_or_else(|e| panic!("group {group}: {e}"));
        assert_eq!(got.y, expected, "group {group}");
    }
}
