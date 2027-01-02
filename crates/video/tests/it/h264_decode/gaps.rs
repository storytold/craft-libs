//! A reference picture that is missing.

use craft_video::h264::decode::GapWatch;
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

#[test]
fn a_missing_picture_is_seen_up_to_the_next_key_picture() {
    let (avcc, packets) = stream();
    let seen = |left_out: Option<usize>| {
        let mut watch = GapWatch::new(&avcc).expect("avcC");
        let fed = packets.iter().enumerate().filter(|(i, _)| Some(*i) != left_out);
        fed.filter_map(|(i, p)| watch.sample(p).then_some(i)).collect::<Vec<_>>()
    };
    assert_eq!(seen(None), Vec::<usize>::new());
    assert_eq!(seen(Some(5)), (6..KEYINT as usize).collect::<Vec<_>>());
    // a run that starts in the middle has lost nothing
    let mut watch = GapWatch::new(&avcc).expect("avcC");
    assert!(!packets.iter().skip(7).any(|p| watch.sample(p)));
}
