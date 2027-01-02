//! Common hardware decoders accept at most 32 slices per picture and leave the rest of a picture with
//! more slices undecoded. A tall picture must stay within that limit, with or without an explicit
//! slice count, and each slice must still start on a macroblock row.

use super::common::{annexb_nals, synth};
use craft_video::h264::*;

const HW_MAX_SLICES: usize = 32;

/// `first_mb_in_slice` (the first ue(v) after the NAL header) of every coded slice of the first picture.
fn first_mbs(c: EncoderConfig) -> Vec<u32> {
    let (w, h) = (c.width as usize, c.height as usize);
    let mut enc = Encoder::new(c).unwrap();
    let mut stream = Vec::new();
    for p in enc.encode(&synth(w, h, 0).frame(), 0).unwrap() {
        stream.extend(p.data);
    }
    for p in enc.flush() {
        stream.extend(p.data);
    }
    annexb_nals(&stream)
        .into_iter()
        .filter(|r| matches!(stream[r.start + 3] & 0x1f, 1 | 5))
        .map(|r| {
            let bit = |i: usize| (stream[r.start + 4 + i / 8] >> (7 - i % 8)) & 1;
            let zeros = (0..).take_while(|&i| bit(i) == 0).count();
            let suffix = (0..zeros).fold(0u32, |v, i| (v << 1) | u32::from(bit(zeros + 1 + i)));
            (1u32 << zeros) - 1 + suffix
        })
        .collect()
}

#[test]
fn tall_pictures_stay_within_the_hardware_slice_limit() {
    // 140 macroblock rows: more than 32 slices of 4 rows each.
    let (w, h) = (32u32, 140 * 16);
    let mbw = w / 16;
    let mut derived = EncoderConfig::new(w, h, 30, 1);
    derived.rate = RateControl::Qp(40);
    derived.threads = 64;
    let mut explicit = derived.clone();
    explicit.slices = 64;
    for (name, c) in [("derived", derived), ("explicit", explicit)] {
        let firsts = first_mbs(c);
        assert!(!firsts.is_empty(), "{name}: no slices");
        assert!(firsts.len() <= HW_MAX_SLICES, "{name}: {} slices in one picture", firsts.len());
        assert!(firsts.iter().all(|f| f % mbw == 0), "{name}: a slice starts mid-row: {firsts:?}");
    }
}
