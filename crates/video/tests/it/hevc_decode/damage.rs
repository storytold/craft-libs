//! A picture that cannot be decoded.

use craft_video::hevc::decode::Decoder;
use craft_video::hevc::{Encoder, EncoderConfig, Frame};

const SIZE: usize = 128;
/// A key picture at every 15th: each other picture is predicted from the one before.
const KEYINT: u32 = 15;

fn stream() -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut cfg = EncoderConfig::new(SIZE as u32, SIZE as u32, 25, 1);
    cfg.keyint = KEYINT;
    let mut encoder = Encoder::new(cfg).expect("encoder");
    let grey = vec![128u16; SIZE * SIZE / 4];
    let packets = (0..30usize).map(|i| {
        let y: Vec<u16> = (0..SIZE * SIZE).map(|p| ((((p % SIZE + 3 * i) / 5 * 37) ^ ((p / SIZE + i) / 7 * 91)) & 0xff) as u16).collect();
        encoder.encode(&Frame { y: &y, u: &grey, v: &grey, y_stride: SIZE, uv_stride: SIZE / 2 }).expect("encode").data
    });
    let packets = packets.collect();
    (encoder.hvcc(), packets)
}

/// The pictures handed out and the ones left out, by their number, and how many calls failed.
fn decode(hvcc: &[u8], packets: &[Vec<u8>], threads: usize, leave_out: bool) -> (Vec<i64>, Vec<i64>, usize) {
    let mut decoder = Decoder::with_threads(threads);
    decoder.configure_hvcc(hvcc).expect("hvcC");
    if leave_out {
        decoder.leave_failed_pictures_out();
    }
    let (mut out, mut errors) = (Vec::new(), 0);
    for (i, p) in packets.iter().enumerate() {
        match decoder.decode(p, i as i64) {
            Ok(pictures) => out.extend(pictures.iter().map(|p| p.pts)),
            Err(_) => errors += 1,
        }
    }
    out.extend(decoder.flush().iter().map(|p| p.pts));
    let mut failed = decoder.take_failed();
    out.sort_unstable();
    failed.sort_unstable();
    (out, failed, errors)
}

#[test]
fn only_the_picture_that_fails_is_not_handed_out() {
    let (hvcc, mut packets) = stream();
    assert_eq!(decode(&hvcc, &packets, 4, false), ((0..30).collect(), Vec::new(), 0));
    // the slice data of one predicted picture, its header left as it is
    let from = packets[5].len() / 2;
    packets[5][from..].fill(0xff);
    let others: Vec<i64> = (0..30).filter(|i| *i != 5).collect();
    for threads in [1, 2, 3, 4] {
        let (out, failed, _) = decode(&hvcc, &packets, threads, false);
        assert_eq!(failed, [5], "{threads} threads");
        // every other picture comes out, also those predicted from the broken one; a late error may cost its call's
        assert!(out.iter().all(|i| others.contains(i)), "{threads} threads: {out:?}");
        // a caller that reads the failed pictures gets them all, and no late error
        let (out, failed, errors) = decode(&hvcc, &packets, threads, true);
        assert_eq!((&out, failed.as_slice(), errors), (&others, &[5][..], 0), "{threads} threads");
    }
}
