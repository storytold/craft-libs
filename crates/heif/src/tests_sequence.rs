//! Image sequences, from lossless synthetic files ([`crate::testdata`]): every sample is known.

use crate::testdata::{Sampler, SequenceSpec, TILE, build_sequence};
use crate::{Decoded, Error, Options, decode, decode_thumbnail, probe, read_metadata};

/// Five pictures, each of another brightness, told apart by their top left pixel.
const PICTURES: [Sampler<'static>; 5] = [
    &|x, y| [(10 + x + y) as u16, 128, 128],
    &|x, y| [(50 + x + y) as u16, 128, 128],
    &|x, y| [(90 + x + y) as u16, 128, 128],
    &|x, y| [(130 + x + y) as u16, 128, 128],
    &|x, y| [(170 + x + y) as u16, 128, 128],
];
/// `colr` `nclx`: BT.601 full range, so that a decoded value is the luma.
const FULL: &[u8] = b"\0\0\0\x13colrnclx\0\x01\0\x0d\0\x06\x80";

fn sequence() -> SequenceSpec<'static> {
    SequenceSpec { pictures: PICTURES.to_vec(), per_chunk: 2, first_sync: None, matrix: [1, 0, 0, 1], entry_boxes: FULL.to_vec() }
}

fn at(d: &Decoded, x: u32, y: u32) -> u16 {
    d.data[(y * d.width + x) as usize * 3] / 257
}

#[test]
fn the_first_picture_that_stands_alone_opens() {
    for (first_sync, per_chunk) in [(None, 2), (Some(1), 5), (Some(2), 2), (Some(3), 2), (Some(5), 2), (Some(4), 3), (Some(5), 1)] {
        let bytes = build_sequence(&SequenceSpec { first_sync, per_chunk, ..sequence() });
        let d = decode(&bytes, &Options::default()).unwrap();
        let info = probe(&bytes).unwrap();
        assert_eq!((d.width, d.height, info.width, info.height), (TILE, TILE, TILE, TILE));
        let want = PICTURES[first_sync.unwrap_or(1) as usize - 1];
        assert!((0..TILE * TILE).all(|i| at(&d, i % TILE, i / TILE) == want(i % TILE, i / TILE)[0]), "sync {first_sync:?}, {per_chunk} in a chunk");
    }
    let bytes = build_sequence(&sequence());
    assert_eq!(read_metadata(&bytes), Ok((None, None)));
    #[cfg(feature = "metadata")]
    assert_eq!(crate::items::read(&bytes), Ok((None, None)));
    assert_eq!(decode_thumbnail(&bytes, 1, &Options::default()), Ok(None));
}

#[test]
fn the_tracks_turn_and_the_sample_entrys_properties_apply() {
    let last = TILE - 1;
    // Where the pixel at the top left of the turned picture was: a turn to the right brings the
    // bottom left there.
    for (matrix, from) in [([0, 1, -1, 0], (0, last)), ([-1, 0, 0, -1], (last, last)), ([0, -1, 1, 0], (last, 0))] {
        let spec = SequenceSpec { matrix, pictures: vec![&|x, y| [(x + 5 * y) as u16, 128, 128]], ..sequence() };
        let d = decode(&build_sequence(&spec), &Options::default()).unwrap();
        assert_eq!(at(&d, 0, 0), (from.0 + 5 * from.1) as u16, "{matrix:?}");
    }
    let icc = [FULL, b"\0\0\0\x13colrprofprofile"].concat();
    let d = decode(&build_sequence(&SequenceSpec { entry_boxes: icc, ..sequence() }), &Options::default()).unwrap();
    assert_eq!((d.icc.as_deref(), d.colour.full_range), (Some(b"profile".as_slice()), true));
}

#[test]
fn a_damaged_sequence_is_an_error_not_a_panic() {
    let bytes = build_sequence(&SequenceSpec { first_sync: Some(4), ..sequence() });
    let options = Options { max_pixels: 1 << 16, ..Default::default() };
    let ours = |b: &[u8], what: &str| {
        if let Err(Error::Malformed(m)) = decode(b, &options) {
            assert!(!m.contains("decoder failed"), "{what}: a panic was caught");
        }
    };
    let movie = bytes.windows(4).position(|w| w == b"moov").unwrap();
    for i in movie..bytes.len() {
        for v in [0, 1, 0x7f, 0xff] {
            let mut b = bytes.clone();
            b[i] = v;
            ours(&b, &format!("byte {i} = {v}"));
        }
    }
    for len in movie..bytes.len() {
        ours(&bytes[..len], &format!("cut to {len}"));
    }
    // A first sync sample that isn't there, and a broken `meta` box after the movie: neither is
    // taken for a file that says nothing of them.
    let sync = bytes.windows(4).position(|w| w == b"stss").unwrap();
    let mut none = bytes.clone();
    none[sync + 8..sync + 12].fill(0);
    assert!(matches!(decode(&none, &options), Err(Error::Malformed(_))));
    let mut hidden = bytes.clone();
    hidden[sync - 1] = 4; // shorter than a box's header
    assert!(matches!(decode(&hidden, &options), Err(Error::Malformed(_))));
    let oversized = [&bytes[..], b"\x40\0\0\x01meta"].concat();
    assert!(decode(&oversized, &options).is_err());
    // A movie without a track is no image, for the reader without a decoder too.
    let empty = [&bytes[..24], b"\0\0\0\x08moov"].concat();
    assert!(matches!(read_metadata(&empty), Err(Error::Unsupported(_))));
    #[cfg(feature = "metadata")]
    assert_eq!(crate::items::read(&empty), read_metadata(&empty));
    // An entry past the number a table declares is none of the track's: the third chunk, the first
    // run of chunks, the first sample entry.
    let fifth = build_sequence(&SequenceSpec { first_sync: Some(5), ..sequence() });
    assert!(decode(&fifth, &options).is_ok());
    for (table, declared) in [(b"stco", 2), (b"stsc", 0), (b"stsd", 0)] {
        let mut fewer = fifth.clone();
        let count = fewer.windows(4).position(|w| w == table).unwrap() + 8;
        fewer[count..count + 4].copy_from_slice(&u32::to_be_bytes(declared));
        assert!(decode(&fewer, &options).is_err(), "{}", String::from_utf8_lossy(table));
        assert!(probe(&fewer).is_err(), "{}", String::from_utf8_lossy(table));
    }
    // Tables that claim far more samples than they hold, all of one size.
    let at = bytes.windows(4).position(|w| w == b"stsz").unwrap() + 8;
    let runs = bytes.windows(4).position(|w| w == b"stsc").unwrap() + 16;
    let sync = sync + 12;
    // A run that starts at the last chunk a file can number (an overflow where `usize` has 32 bits).
    let mut last = bytes.clone();
    last[runs - 4..runs + 4].copy_from_slice(&[0xff, 0xff, 0xff, 0xff, 0, 0, 0, 1]);
    assert!(matches!(decode(&last, &options), Err(Error::Malformed(_))));
    let mut b = bytes;
    b[at..at + 8].copy_from_slice(&[0, 0, 0, 1, 0xff, 0xff, 0xff, 0xff]);
    b[runs..runs + 4].copy_from_slice(&[0xff; 4]);
    b[sync..sync + 4].copy_from_slice(&[0xff; 4]);
    assert!(matches!(decode(&b, &options), Err(Error::Malformed(_))));
}
