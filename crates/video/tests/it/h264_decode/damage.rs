//! A picture that cannot be decoded.

use craft_video::h264::decode::Decoder;
use craft_video::h264::{Encoder, EncoderConfig, PacketFormat, YuvFrame};

const SIZE: usize = 128;
/// A key picture at every 15th, no B pictures: each picture is predicted from the one before.
const KEYINT: u32 = 15;

fn stream() -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut cfg = EncoderConfig::new(SIZE as u32, SIZE as u32, 25, 1);
    cfg.keyint = KEYINT;
    cfg.bframes = 0;
    // one slice a picture, so the same bytes are broken on every machine
    cfg.slices = 1;
    cfg.scenecut = false;
    cfg.format = PacketFormat::LengthPrefixed;
    let mut encoder = Encoder::new(cfg).expect("encoder");
    let avcc = encoder.avcc();
    let mut packets = Vec::new();
    let grey = vec![128; SIZE * SIZE / 4];
    for i in 0..30usize {
        let y: Vec<u8> = (0..SIZE * SIZE).map(|p| (((p % SIZE + 3 * i) / 5 * 37) ^ ((p / SIZE + i) / 7 * 91)) as u8).collect();
        let frame = YuvFrame { y: &y, u: &grey, v: &grey, y_stride: SIZE, uv_stride: SIZE / 2 };
        packets.extend(encoder.encode(&frame, i as i64).expect("encode"));
    }
    packets.extend(encoder.flush());
    (avcc, packets.into_iter().map(|p| p.data).collect())
}

/// The pictures handed out and the ones left out, by their number.
fn decode(avcc: &[u8], packets: &[Vec<u8>], threads: usize) -> (Vec<i64>, Vec<i64>) {
    let mut decoder = Decoder::with_threads(threads);
    decoder.configure_avcc(avcc).expect("avcC");
    let mut out = Vec::new();
    for (i, p) in packets.iter().enumerate() {
        // the failure is told once, by whichever call comes after the picture's job
        if let Ok(pictures) = decoder.decode(p, i as i64) {
            out.extend(pictures.iter().map(|p| p.pts));
        }
    }
    out.extend(decoder.flush().iter().map(|p| p.pts));
    let mut failed = decoder.take_failed();
    out.sort_unstable();
    failed.sort_unstable();
    (out, failed)
}

#[test]
fn only_the_picture_that_fails_is_not_handed_out() {
    let (avcc, mut packets) = stream();
    let whole = decode(&avcc, &packets, 4);
    assert_eq!(whole, ((0..30).collect(), Vec::new()));
    // the slice data of one P picture, its header left as it is
    let from = packets[5].len() / 2;
    packets[5][from..].fill(0x00);
    for threads in [1, 2, 4] {
        let (out, failed) = decode(&avcc, &packets, threads);
        assert_eq!(failed, [5], "{threads} threads");
        assert_eq!(out, (0..30).filter(|i| *i != 5).collect::<Vec<_>>(), "{threads} threads");
    }
}

#[test]
fn a_unit_that_is_no_slice_leaves_the_picture_whole() {
    let (avcc, mut packets) = stream();
    // a unit of one byte with its forbidden bit set, behind the slice of picture 7
    packets[7].extend_from_slice(&[0, 0, 0, 1, 0x80]);
    assert_eq!(decode(&avcc, &packets, 1), ((0..30).collect(), Vec::new()));
}

#[test]
fn a_caller_that_reads_the_failed_pictures_gets_no_late_error() {
    let (avcc, mut packets) = stream();
    let from = packets[5].len() / 2;
    packets[5][from..].fill(0x00);
    let mut decoder = Decoder::with_threads(4);
    decoder.configure_avcc(&avcc).expect("avcC");
    decoder.leave_failed_pictures_out();
    let mut out = Vec::new();
    for (i, p) in packets.iter().enumerate() {
        out.extend(decoder.decode(p, i as i64).unwrap_or_else(|e| panic!("call {i}: {e}")).iter().map(|p| p.pts));
    }
    out.extend(decoder.flush().iter().map(|p| p.pts));
    out.sort_unstable();
    assert_eq!(out, (0..30).filter(|i| *i != 5).collect::<Vec<_>>());
    assert_eq!(decoder.take_failed(), [5]);
}

#[test]
fn a_picture_whose_first_slice_is_refused_is_not_handed_out() {
    let (avcc, packets) = stream();
    // a predicted picture with nothing to predict from
    let (out, failed) = decode(&avcc, &packets[1..2], 1);
    assert_eq!((out, failed), (Vec::new(), vec![0]));
}

#[test]
fn a_reset_forgets_the_failed_pictures() {
    let (avcc, mut packets) = stream();
    let from = packets[5].len() / 2;
    packets[5][from..].fill(0x00);
    let mut decoder = Decoder::with_threads(1);
    decoder.configure_avcc(&avcc).expect("avcC");
    decoder.leave_failed_pictures_out();
    for (i, p) in packets.iter().enumerate() {
        decoder.decode(p, i as i64).expect("decode");
    }
    decoder.reset();
    assert_eq!(decoder.take_failed(), Vec::<i64>::new());
}
