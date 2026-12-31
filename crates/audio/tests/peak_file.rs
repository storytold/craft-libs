//! Peak files: what is written reads back, and a stale, damaged or hostile file is refused
//! without a panic or an allocation its claims ask for.

use std::cell::RefCell;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use craft_audio::peak_file::{PeakBuilder, PeakFile, PeakFileError, PeakLevels, PeakOptions, SourceIdentity, fingerprint};
use proptest::prelude::*;

const RATE: u32 = 48_000;

fn signal(frames: usize, channels: usize) -> Vec<Vec<f32>> {
    (0..channels)
        .map(|c| (0..frames).map(|i| ((i as f32 * 0.013 * (c + 1) as f32).sin() * 0.8) + if i % 991 == c { 0.15 } else { 0.0 }).collect())
        .collect()
}

fn build(chans: &[Vec<f32>], options: PeakOptions) -> PeakLevels {
    let mut b = PeakBuilder::new(chans.len() as u16, options).unwrap();
    let refs: Vec<&[f32]> = chans.iter().map(Vec::as_slice).collect();
    b.push_planar(&refs).unwrap();
    b.finish().unwrap()
}

fn identity(levels: &PeakLevels) -> SourceIdentity {
    let modified = UNIX_EPOCH + Duration::new(1_765_000_000, 123_456_789);
    SourceIdentity::new(10_000_000, Some(modified), 0x1234_5678_9abc_def0, RATE, levels.channels(), levels.frames())
}

fn file(levels: &PeakLevels, source: &SourceIdentity) -> Vec<u8> {
    let mut out = Vec::new();
    levels.write_to(source, &mut out).unwrap();
    out
}

fn small() -> (PeakLevels, SourceIdentity, Vec<u8>) {
    sized(40_000)
}

/// A two-channel file; its level 0 has more than one checksum chunk once `frames` is over 16,384.
fn sized(frames: usize) -> (PeakLevels, SourceIdentity, Vec<u8>) {
    let levels = build(&signal(frames, 2), PeakOptions::default().with_frames_per_bucket(16).with_fanout(4));
    let source = identity(&levels);
    let bytes = file(&levels, &source);
    (levels, source, bytes)
}

/// Open the file and read every level: the outcome a caller that draws all of it sees.
fn use_all(bytes: &[u8], source: &SourceIdentity) -> Result<PeakLevels, PeakFileError> {
    PeakFile::open(Cursor::new(bytes), source)?.read_all()
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// Patch a header field and fix the header checksum, as a hostile writer would.
fn patched(bytes: &[u8], at: usize, value: &[u8]) -> Vec<u8> {
    let mut b = bytes.to_vec();
    b[at..at + value.len()].copy_from_slice(value);
    let sum = fnv(&b[..88]);
    b[88..96].copy_from_slice(&sum.to_le_bytes());
    b
}

#[test]
fn a_written_file_reads_back_as_built() {
    for (frames, channels) in [(1, 1), (16, 1), (17, 3), (40_000, 2), (100_003, 1)] {
        let levels = build(&signal(frames, channels), PeakOptions::default().with_frames_per_bucket(16).with_fanout(4));
        let source = identity(&levels);
        assert_eq!(use_all(&file(&levels, &source), &source).unwrap(), levels, "{frames} frames, {channels} channels");
    }
}

#[test]
fn an_empty_source_has_no_levels_and_still_round_trips() {
    let levels = PeakBuilder::new(2, PeakOptions::default()).unwrap().finish().unwrap();
    assert!(levels.levels().is_empty());
    let source = identity(&levels);
    let mut f = PeakFile::open(Cursor::new(file(&levels, &source)), &source).unwrap();
    assert!(f.levels().is_empty() && f.read(0, 0, 0).is_err());
    assert_eq!(levels.level(0), None);
    assert_eq!(f.read_all().unwrap(), levels);
}

#[test]
fn level_zero_buckets_hold_the_extremes_and_power_of_their_frames() {
    let chans = signal(5_000, 2);
    let levels = build(&chans, PeakOptions::default().with_frames_per_bucket(64));
    let level0 = levels.level(0).unwrap();
    for (i, pair) in level0.chunks(2).enumerate() {
        for (c, b) in pair.iter().enumerate() {
            let run = &chans[c][i * 64..((i + 1) * 64).min(5_000)];
            assert!(run.iter().all(|&s| b.min <= s && s <= b.max));
            assert!(run.contains(&b.min) && run.contains(&b.max));
            let ms = run.iter().map(|&s| f64::from(s) * f64::from(s)).sum::<f64>() / run.len() as f64;
            assert!((f64::from(b.mean_square) - ms).abs() <= ms * 1e-5 + 1e-9, "bucket {i} channel {c}");
        }
    }
}

#[test]
fn each_coarser_bucket_spans_its_children() {
    let levels = build(&signal(30_001, 2), PeakOptions::default().with_frames_per_bucket(16).with_fanout(4));
    assert!(levels.levels().len() > 3);
    assert_eq!(levels.levels().last().unwrap().buckets, 1);
    for k in 1..levels.levels().len() {
        let (below, up) = (levels.level(k - 1).unwrap(), levels.level(k).unwrap());
        for (j, pair) in up.chunks(2).enumerate() {
            for (c, b) in pair.iter().enumerate() {
                let kids: Vec<_> = below.chunks(2).skip(j * 4).take(4).map(|p| p[c]).collect();
                assert!(kids.iter().all(|k| b.min <= k.min && k.max <= b.max));
                assert!(kids.iter().any(|k| k.min == b.min) && kids.iter().any(|k| k.max == b.max));
                let lo = kids.iter().map(|k| k.mean_square).fold(f32::INFINITY, f32::min);
                let hi = kids.iter().map(|k| k.mean_square).fold(0.0, f32::max);
                assert!(lo * 0.9999 <= b.mean_square && b.mean_square <= hi * 1.0001, "level {k} bucket {j}");
            }
        }
    }
}

#[test]
fn pieces_of_any_size_planar_or_interleaved_build_the_same_overview() {
    let chans = signal(9_999, 3);
    let whole = build(&chans, PeakOptions::default().with_frames_per_bucket(32));
    let mut b = PeakBuilder::new(3, PeakOptions::default().with_frames_per_bucket(32)).unwrap();
    let mut at = 0;
    for step in [1, 31, 32, 33, 1000, 7].iter().cycle() {
        let end = (at + step).min(9_999);
        let frame_samples: Vec<f32> = (at..end).flat_map(|i| chans.iter().map(move |c| c[i])).collect();
        b.push_interleaved(&frame_samples).unwrap();
        at = end;
        if at == 9_999 {
            break;
        }
    }
    assert_eq!(b.finish().unwrap(), whole);
}

#[test]
fn non_finite_samples_are_left_out_of_the_extremes() {
    let mut chans = signal(256, 1);
    chans[0][10] = f32::NAN;
    chans[0][11] = f32::INFINITY;
    chans[0][12] = f32::NEG_INFINITY;
    let levels = build(&[vec![f32::NAN; 100]], PeakOptions::default());
    assert_eq!(levels.level(0).unwrap()[0], Default::default());
    let levels = build(&chans, PeakOptions::default());
    let b = levels.level(0).unwrap()[0];
    assert!(b.min.is_finite() && b.max.is_finite() && b.mean_square.is_finite());
    let source = identity(&levels);
    assert!(use_all(&file(&levels, &source), &source).is_ok());
}

#[test]
fn a_read_returns_just_the_buckets_asked_for() {
    let (levels, source, bytes) = small();
    let mut f = PeakFile::open(Cursor::new(&bytes), &source).unwrap();
    let all = levels.level(0).unwrap();
    for (first, count) in [(0, 1), (1023, 2), (1024, 1024), (2000, 500), (2499, 1)] {
        let run = f.read(0, first, count).unwrap();
        assert_eq!((run.first(), run.len()), (first, count as usize));
        assert_eq!(run.buckets(), &all[first as usize * 2..(first + count) as usize * 2]);
        assert_eq!(run.get(0, 1), Some(all[first as usize * 2 + 1]));
        assert_eq!(run.get(0, 2), None);
    }
    let n = f.levels()[0].buckets;
    assert!(f.read(0, n, 1).is_err() && f.read(0, 1, u64::MAX).is_err() && f.read(99, 0, 1).is_err());
}

#[test]
fn level_for_picks_the_coarsest_level_not_coarser_than_a_column() {
    let (levels, _, _) = small();
    assert_eq!(levels.level_for(8.0), None);
    for fpc in [16.0, 63.9, 64.0, 1000.0, 1e12] {
        let k = levels.level_for(fpc).unwrap();
        assert!(levels.levels()[k].frames_per_bucket as f64 <= fpc);
        assert!(levels.levels().get(k + 1).is_none_or(|l| l.frames_per_bucket as f64 > fpc));
    }
}

#[test]
fn any_change_in_the_source_makes_the_file_stale() {
    let (levels, source, bytes) = small();
    let t = UNIX_EPOCH + Duration::new(1_765_000_000, 123_456_789);
    let (len, print, frames) = (source.file_len(), source.fingerprint(), source.frames());
    let others = [
        SourceIdentity::new(len + 1, Some(t), print, RATE, 2, frames),
        SourceIdentity::new(len, Some(t + Duration::from_micros(1)), print, RATE, 2, frames),
        SourceIdentity::new(len, None, print, RATE, 2, frames),
        SourceIdentity::new(len, Some(t), print ^ 1, RATE, 2, frames),
        SourceIdentity::new(len, Some(t), print, 44_100, 2, frames),
        SourceIdentity::new(len, Some(t), print, RATE, 1, frames),
        SourceIdentity::new(len, Some(t), print, RATE, 2, frames - 1),
    ];
    assert!(PeakFile::open(Cursor::new(&bytes), &source).is_ok());
    for other in others {
        assert!(matches!(PeakFile::open(Cursor::new(&bytes), &other), Err(PeakFileError::Stale)), "{other:?}");
    }
    let unknown = SourceIdentity::new(len, None, print, RATE, 2, levels.frames());
    assert!(use_all(&file(&levels, &unknown), &unknown).is_ok());
    let before_epoch = SourceIdentity::new(len, Some(UNIX_EPOCH - Duration::new(5, 1)), print, RATE, 2, levels.frames());
    assert!(use_all(&file(&levels, &before_epoch), &before_epoch).is_ok());
}

#[test]
fn writing_for_a_source_of_another_shape_is_refused() {
    let (levels, source, _) = small();
    let wrong = SourceIdentity::new(1, None, 0, RATE, 2, source.frames() + 1);
    assert!(levels.write_to(&wrong, &mut Vec::new()).is_err());
}

#[test]
fn the_fingerprint_sees_both_ends_and_the_length() {
    let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
    let print = |d: &[u8]| fingerprint(&mut Cursor::new(d)).unwrap();
    let base = print(&data);
    for at in [0, 1000, data.len() - 1] {
        let mut d = data.clone();
        d[at] ^= 1;
        assert_ne!(print(&d), base, "byte {at}");
    }
    assert_ne!(print(&data[..data.len() - 1]), base);
    assert_eq!(print(&data), base);
    assert_ne!(print(&[]), print(&[0]));
    let mut cursor = Cursor::new(&data);
    let id = SourceIdentity::of_file(&mut cursor, Some(SystemTime::now()), RATE, 1, 5).unwrap();
    assert_eq!((id.file_len(), id.fingerprint()), (data.len() as u64, base));
}

#[test]
fn every_truncation_and_extension_is_refused() {
    let (_, source, bytes) = sized(2_000);
    for n in 0..bytes.len() {
        assert!(use_all(&bytes[..n], &source).is_err(), "cut to {n} bytes");
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(use_all(&longer, &source).is_err());
    // A header that claims the padded length still disagrees with the length its layout derives.
    let claims = patched(&longer, 72, &(longer.len() as u64).to_le_bytes());
    assert!(matches!(PeakFile::open(Cursor::new(&claims), &source), Err(PeakFileError::Corrupt(_))));
    assert!(matches!(PeakFile::open(Cursor::new(&bytes[..50]), &source), Err(PeakFileError::Truncated)));
}

#[test]
fn every_flipped_byte_is_caught() {
    let (_, source, bytes) = sized(2_000);
    for at in 0..bytes.len() {
        for bit in [0x01, 0x80] {
            let mut b = bytes.clone();
            b[at] ^= bit;
            assert!(use_all(&b, &source).is_err(), "byte {at} bit {bit:#x}");
        }
    }
}

#[test]
fn foreign_files_and_other_versions_are_told_apart() {
    let (_, source, bytes) = small();
    assert!(matches!(PeakFile::open(Cursor::new(b"RIFF\0\0\0\0WAVEfmt ".as_slice()), &source), Err(PeakFileError::NotPeakFile)));
    let v2 = patched(&bytes, 8, &2u16.to_le_bytes());
    assert!(matches!(PeakFile::open(Cursor::new(&v2), &source), Err(PeakFileError::UnsupportedVersion(2))));
    let flagged = patched(&bytes, 12, &1u32.to_le_bytes());
    assert!(matches!(PeakFile::open(Cursor::new(&flagged), &source), Err(PeakFileError::Corrupt(_))));
}

/// A reader that counts the bytes asked of it, to show a claim is never read on trust, and logs
/// where each read starts and how much it asks for.
struct Counted<'a> {
    inner: Cursor<&'a [u8]>,
    asked: u64,
    log: Rc<RefCell<Vec<(u64, usize)>>>,
}

impl<'a> Counted<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Counted { inner: Cursor::new(bytes), asked: 0, log: Rc::default() }
    }
}

impl Read for Counted<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.asked += buf.len() as u64;
        self.log.borrow_mut().push((self.inner.position(), buf.len()));
        self.inner.read(buf)
    }
}

impl Seek for Counted<'_> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(pos)
    }
}

#[test]
fn huge_length_claims_are_refused_before_anything_is_read() {
    let (_, source, bytes) = small();
    let claims: [(usize, Vec<u8>, u16, u64); 6] = [
        (48, u64::MAX.to_le_bytes().to_vec(), 2, u64::MAX),
        (48, (1u64 << 40).to_le_bytes().to_vec(), 2, 1 << 40),
        (56, 256u16.to_le_bytes().to_vec(), 256, source.frames()),
        (56, 0u16.to_le_bytes().to_vec(), 0, source.frames()),
        (56, 60_000u16.to_le_bytes().to_vec(), 60_000, source.frames()),
        (48, 0u64.to_le_bytes().to_vec(), 2, 0),
    ];
    for (at, value, channels, frames) in claims {
        let hostile = patched(&bytes, at, &value);
        let expected = SourceIdentity::new(
            source.file_len(),
            Some(UNIX_EPOCH + Duration::new(1_765_000_000, 123_456_789)),
            source.fingerprint(),
            RATE,
            channels,
            frames,
        );
        let mut r = Counted::new(&hostile);
        assert!(PeakFile::open(&mut r, &expected).and_then(|mut f| f.read_all()).is_err(), "claim at {at}: {value:?}");
        assert!(r.asked <= hostile.len() as u64 + 96, "claim at {at} asked for {} bytes", r.asked);
    }
    for (at, value) in [(60, 0u32), (60, u32::MAX), (64, 0), (64, u32::MAX), (68, 99), (72, u32::MAX)] {
        let hostile = patched(&bytes, at, &value.to_le_bytes());
        assert!(use_all(&hostile, &source).is_err(), "field at {at} = {value}");
    }
    for fanout in [0u16, 1, u16::MAX] {
        assert!(use_all(&patched(&bytes, 58, &fanout.to_le_bytes()), &source).is_err());
    }
}

#[test]
fn builder_limits_are_errors() {
    assert!(PeakBuilder::new(0, PeakOptions::default()).is_err());
    assert!(PeakBuilder::new(257, PeakOptions::default()).is_err());
    assert!(PeakBuilder::new(1, PeakOptions::default().with_frames_per_bucket(1)).is_err());
    assert!(PeakBuilder::new(1, PeakOptions::default().with_fanout(1)).is_err());
    let mut b = PeakBuilder::new(2, PeakOptions::default()).unwrap();
    assert!(b.push_interleaved(&[0.0; 3]).is_err());
    assert!(b.push_planar(&[&[0.0; 3], &[0.0; 2]]).is_err());
    assert!(b.push_planar(&[&[0.0; 3]]).is_err());
}

/// What bucket `j` of `level` should hold for `channel`, from the samples themselves: min and max
/// of the finite samples it covers (0 when there are none), mean square over all its frames with
/// non-finite samples as 0.
fn oracle(chans: &[Vec<f32>], fpb: usize, fanout: usize, level: u32, j: usize, channel: usize) -> (f32, f32, f64) {
    let per = fpb * fanout.pow(level);
    let run = &chans[channel][j * per..((j + 1) * per).min(chans[channel].len())];
    let finite: Vec<f32> = run.iter().copied().filter(|s| s.is_finite()).collect();
    let min = finite.iter().copied().fold(f32::INFINITY, f32::min);
    let max = finite.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    // A mean square past the largest f32 is stored as the largest f32.
    let ms = (finite.iter().map(|&s| f64::from(s) * f64::from(s)).sum::<f64>() / run.len() as f64).min(f64::from(f32::MAX));
    if finite.is_empty() { (0.0, 0.0, ms) } else { (min, max, ms) }
}

/// Every bucket of every level against [`oracle`].
fn check_against_samples(chans: &[Vec<f32>], fpb: usize, fanout: usize) {
    let levels = build(chans, PeakOptions::default().with_frames_per_bucket(fpb as u32).with_fanout(fanout as u16));
    let ch = chans.len();
    for (k, info) in levels.levels().iter().enumerate() {
        let buckets = levels.level(k).unwrap();
        assert_eq!(buckets.len() as u64, info.buckets * ch as u64);
        for j in 0..info.buckets as usize {
            for c in 0..ch {
                let b = buckets[j * ch + c];
                let (min, max, ms) = oracle(chans, fpb, fanout, k as u32, j, c);
                assert_eq!((b.min, b.max), (min, max), "level {k} bucket {j} channel {c}");
                assert!((f64::from(b.mean_square) - ms).abs() <= ms * 1e-5 + 1e-12, "level {k} bucket {j} channel {c}: {} vs {ms}", b.mean_square);
            }
        }
    }
}

#[test]
fn buckets_with_no_finite_sample_give_no_extremes_to_coarser_levels() {
    let mut up = vec![f32::NAN; 16];
    up.extend([0.5; 16]);
    let levels = build(&[up], PeakOptions::default().with_frames_per_bucket(16).with_fanout(2));
    let b = levels.level(1).unwrap()[0];
    assert_eq!((b.min, b.max), (0.5, 0.5));
    let mut down = vec![f32::INFINITY; 16];
    down.extend([-0.5; 16]);
    let levels = build(&[down], PeakOptions::default().with_frames_per_bucket(16).with_fanout(2));
    let b = levels.level(1).unwrap()[0];
    assert_eq!((b.min, b.max), (-0.5, -0.5));
    // Real silence still counts.
    let mut silence = vec![0.0; 16];
    silence.extend([0.5; 16]);
    let levels = build(&[silence], PeakOptions::default().with_frames_per_bucket(16).with_fanout(2));
    let b = levels.level(1).unwrap()[0];
    assert_eq!((b.min, b.max), (0.0, 0.5));
    // Above level 1 too: a level-1 bucket of no finite sample gives level 2 no extremes.
    let mut late = vec![f32::NAN; 32];
    late.extend([0.5; 32]);
    let levels = build(&[late], PeakOptions::default().with_frames_per_bucket(16).with_fanout(2));
    let b = levels.level(2).unwrap()[0];
    assert_eq!((b.min, b.max), (0.5, 0.5));
}

#[test]
fn one_finite_sample_among_non_finite_ones_sets_the_bucket() {
    let mut x = vec![f32::NAN; 15];
    x.push(0.8);
    let levels = build(&[x], PeakOptions::default().with_frames_per_bucket(16));
    let b = levels.level(0).unwrap()[0];
    assert_eq!((b.min, b.max), (0.8, 0.8));
    assert!((b.mean_square - 0.04).abs() < 1e-7 && (b.rms() - 0.2).abs() < 1e-6, "{b:?}");
}

#[test]
fn coarser_mean_squares_weigh_each_bucket_by_its_frames() {
    let mut x = vec![0.0; 16];
    x.push(1.0);
    let levels = build(&[x], PeakOptions::default().with_frames_per_bucket(16).with_fanout(2));
    let b = levels.level(1).unwrap()[0];
    assert!((f64::from(b.mean_square) - 1.0 / 17.0).abs() < 1e-7, "{b:?}");
}

#[test]
fn every_level_agrees_with_the_samples_it_covers() {
    check_against_samples(&signal(30_001, 2), 16, 4);
    check_against_samples(&signal(17, 1), 16, 2);
    // Finite and non-finite runs, a whole bucket of each, across several levels.
    let mixed: Vec<f32> = (0..4_000)
        .map(|i| match (i / 16) % 7 {
            0 | 3 => f32::NAN,
            5 => {
                if i % 2 == 0 {
                    f32::INFINITY
                } else {
                    f32::NEG_INFINITY
                }
            }
            1 => -0.25 - (i % 5) as f32 * 0.1,
            _ => ((i as f32) * 0.07).sin() * 0.6 + 0.3,
        })
        .collect();
    let negative: Vec<f32> = (0..4_000).map(|i| if (i / 16) % 3 == 0 { f32::NAN } else { -0.2 - (i % 9) as f32 * 0.05 }).collect();
    check_against_samples(&[mixed, negative], 16, 2);
    check_against_samples(&[vec![f32::NAN; 1_000]], 16, 3);
    // Mean squares past the largest f32: coarser levels saturate too, rather than averaging the
    // saturated value with quieter buckets.
    let mut loud = vec![1e20; 16];
    loud.extend([0.0; 48]);
    loud.extend([1e19; 64]);
    check_against_samples(&[loud], 16, 2);
    // A saturated bucket whose parent does not saturate: 2e19² = 4e38 is past the largest f32, but
    // averaged with a silent bucket it is 2e38.
    let mut half = vec![2e19; 16];
    half.extend([0.0; 16]);
    check_against_samples(&[half], 16, 2);
}

#[test]
fn a_builder_stays_failed_even_when_the_cause_goes_away() {
    // Stands in for a reservation that fails once and would succeed on a retry.
    let mut b = PeakBuilder::new(1, PeakOptions::default().with_frames_per_bucket(16)).unwrap().with_max_bytes(0);
    assert!(b.push_interleaved(&[0.5; 16]).is_err());
    let mut b = b.with_max_bytes(1 << 20);
    assert!(b.push_interleaved(&[0.5]).is_err(), "a push after a failed flush must fail");
    assert!(b.finish().is_err(), "finish after a failed flush must fail");
}

#[test]
fn a_builder_over_its_size_limit_stays_failed() {
    let mut b = PeakBuilder::new(1, PeakOptions::default().with_frames_per_bucket(16)).unwrap().with_max_bytes(24);
    b.push_interleaved(&[0.5; 32]).unwrap();
    assert!(matches!(b.push_interleaved(&[0.5; 16]), Err(PeakFileError::TooLarge(_))));
    assert!(matches!(b.push_interleaved(&[0.5]), Err(PeakFileError::TooLarge(_))), "a push after the limit must fail too");
    assert!(matches!(b.finish(), Err(PeakFileError::TooLarge(_))));
}

#[test]
fn reads_touch_only_what_they_need() {
    let (levels, source, bytes) = small();
    let chunk = u32::from_le_bytes(bytes[64..68].try_into().unwrap()) as u64;
    let chunks: u64 = levels.levels().iter().map(|l| l.buckets.div_ceil(chunk)).sum();
    let data = 96 + chunks * 8;
    let chunk_bytes = chunk * 24;
    assert!(levels.levels()[0].buckets > 2 * chunk);

    let r = Counted::new(&bytes);
    let log = Rc::clone(&r.log);
    let mut f = PeakFile::open(r, &source).unwrap();
    let opened: Vec<_> = log.borrow_mut().drain(..).collect();
    assert!(opened.iter().all(|&(at, n)| at + n as u64 <= data), "open read past the chunk table: {opened:?}");
    assert_eq!(opened.iter().map(|&(_, n)| n as u64).sum::<u64>(), data);

    let touched = |f: &mut PeakFile<Counted<'_>>, first: u64, count: u64| {
        f.read(0, first, count).unwrap();
        log.borrow_mut().drain(..).collect::<Vec<_>>()
    };
    assert_eq!(touched(&mut f, chunk + 5, 1), [(data + chunk_bytes, chunk_bytes as usize)]);
    assert_eq!(touched(&mut f, chunk - 1, 2), [(data, chunk_bytes as usize), (data + chunk_bytes, chunk_bytes as usize)]);

    let mut damaged = bytes.clone();
    damaged[data as usize + 3] ^= 0x40;
    let mut f = PeakFile::open(Cursor::new(&damaged), &source).unwrap();
    assert_eq!(f.read(0, chunk + 5, 1).unwrap().get(0, 0), levels.level(0).unwrap().get(((chunk + 5) * 2) as usize).copied());
    assert!(matches!(f.read(0, 0, 1), Err(PeakFileError::Corrupt(_))));
}

proptest! {
    #[test]
    fn random_bytes_never_panic(data in proptest::collection::vec(any::<u8>(), 0..400)) {
        let (_, source, _) = small();
        let _ = use_all(&data, &source);
    }

    #[test]
    fn random_damage_never_panics_or_passes(edits in proptest::collection::vec((any::<usize>(), 1u8..=255), 1..8)) {
        let (_, source, bytes) = small();
        let mut b = bytes.clone();
        for (at, x) in edits {
            let i = at % b.len();
            b[i] ^= x;
        }
        if b != bytes {
            prop_assert!(use_all(&b, &source).is_err());
        }
    }

    #[test]
    fn hostile_headers_with_good_checksums_never_panic(fields in proptest::collection::vec((16usize..88, any::<u64>()), 1..6)) {
        let (_, source, bytes) = small();
        let mut b = bytes.clone();
        for (at, v) in fields {
            let at = at.min(80);
            b[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }
        let b = patched(&b, 0, &b[..8]);
        let _ = use_all(&b, &source);
    }
}
