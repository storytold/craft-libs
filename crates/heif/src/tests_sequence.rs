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

/// The boxes that hold the sample tables, outermost first.
const PARENTS: [&[u8; 4]; 5] = [b"moov", b"trak", b"mdia", b"minf", b"stbl"];

/// `file` with `added` at `at`, inside `parents`, whose sizes grow with it.
fn inserted(file: &[u8], parents: &[&[u8; 4]], at: usize, added: &[u8]) -> Vec<u8> {
    let mut b = file.to_vec();
    b.splice(at..at, added.iter().copied());
    for kind in parents {
        let size = b.windows(4).position(|w| w == *kind).unwrap() - 4;
        let grown = u32::from_be_bytes(b[size..size + 4].try_into().unwrap()) + added.len() as u32;
        b[size..size + 4].copy_from_slice(&grown.to_be_bytes());
    }
    b
}

/// Whether the fifth picture opens.
fn shows_fifth(b: &[u8]) -> bool {
    decode(b, &Options::default()).is_ok_and(|d| at(&d, 3, 2) == PICTURES[4](3, 2)[0])
}

#[test]
fn tables_hold_what_they_declare_and_no_more() {
    let options = Options { max_pixels: 1 << 16, ..Default::default() };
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
    // Chunk offsets that end too early, with a `co64` that holds all of them: the file has two
    // answers, and the first is damaged.
    let offsets = fifth.windows(4).position(|w| w == b"stco").unwrap() - 4;
    let chunks = 3;
    let mut wide = [&(16 + 8 * chunks as u32).to_be_bytes()[..], b"co64\0\0\0\0", &(chunks as u32).to_be_bytes()].concat();
    for chunk in fifth[offsets + 16..][..4 * chunks].chunks(4) {
        wide.extend([&[0; 4], chunk].concat());
    }
    let mut both = inserted(&fifth, &PARENTS, offsets, &wide);
    assert!(decode(&both, &options).is_ok());
    let count = both.windows(4).position(|w| w == b"stco").unwrap() + 8;
    both[count + 3] = 2;
    assert!(matches!(decode(&both, &options), Err(Error::Malformed(_))));
    both[count - 8..count - 4].copy_from_slice(b"free");
    assert!(shows_fifth(&both), "co64 alone");
    // The second run of chunks is declared, and missing.
    let mut run = fifth.clone();
    let runs = run.windows(4).position(|w| w == b"stsc").unwrap() - 4;
    run.drain(runs + 28..runs + 40);
    for kind in PARENTS.iter().chain([&b"stsc"]) {
        let size = run.windows(4).position(|w| w == *kind).unwrap() - 4;
        let less = u32::from_be_bytes(run[size..size + 4].try_into().unwrap()) - 12;
        run[size..size + 4].copy_from_slice(&less.to_be_bytes());
    }
    assert!(matches!(decode(&run, &options), Err(Error::Malformed(_))));
    // QuickTime ends the boxes of a sample entry with four zero bytes, which are no box.
    let ended = build_sequence(&SequenceSpec { entry_boxes: [FULL, &[0; 4]].concat(), first_sync: Some(5), ..sequence() });
    assert!(shows_fifth(&ended), "a terminator");
}

#[test]
fn the_sample_entry_of_the_picture_decides() {
    let options = Options { max_pixels: 1 << 16, ..Default::default() };
    let fifth = build_sequence(&SequenceSpec { first_sync: Some(5), ..sequence() });
    // The picture's own sample entry is of another kind than the first, whatever boxes it holds.
    let first = fifth.windows(4).position(|w| w == b"hvc1").unwrap() - 4;
    let len = u32::from_be_bytes(fifth[first..first + 4].try_into().unwrap()) as usize;
    let mut second = fifth[first..first + len].to_vec();
    let described = |second: &[u8]| {
        let mut b = inserted(&fifth, &[&PARENTS[..], &[b"stsd"]].concat(), first + len, second);
        b[first - 1] = 2; // sample entries
        let runs = b.windows(4).position(|w| w == b"stsc").unwrap() + 12;
        b[runs + 12 + 11] = 2; // the second run of chunks
        b
    };
    assert!(decode(&described(&second), &options).is_ok());
    second[4..8].copy_from_slice(b"avc1");
    assert!(matches!(decode(&described(&second), &options), Err(Error::Malformed(_))));
    // The other way round, the track is still one of HEVC pictures.
    second[4..8].copy_from_slice(b"hvc1");
    let mut other_first = described(&second);
    other_first[first + 4..first + 8].copy_from_slice(b"avc1");
    assert!(shows_fifth(&other_first), "the second entry's picture");
}

#[test]
fn a_picture_in_another_file_is_refused() {
    let bytes = build_sequence(&sequence());
    // `dinf` with a `dref` of one `url ` entry, whose flag says that the data is in this file, or
    // isn't. The sample entry names that entry, or one that isn't there.
    let with = |flag: u8, index: u8| {
        let entry = [&[0, 0, 0, 12][..], b"url ", &[0, 0, 0, flag]].concat();
        let dref = [&[0, 0, 0, 28][..], b"dref", &[0, 0, 0, 0, 0, 0, 0, 1], &entry].concat();
        let dinf = [&[0, 0, 0, 36][..], b"dinf", &dref].concat();
        let tables = bytes.windows(4).position(|w| w == b"stbl").unwrap() - 4;
        let mut b = inserted(&bytes, &PARENTS[..4], tables, &dinf);
        let entry = b.windows(4).position(|w| w == b"hvc1").unwrap() + 4;
        b[entry + 7] = index;
        b
    };
    let shown = |b: &[u8]| decode(b, &Options::default());
    assert!(shown(&with(1, 1)).is_ok());
    assert!(matches!(shown(&with(0, 1)), Err(Error::Unsupported(_))));
    assert!(matches!(shown(&with(1, 2)), Err(Error::Unsupported(_))));
}
