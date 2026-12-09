//! A fragmented file cut short (a recording that stopped, a download that did not finish) opens with
//! the samples it holds; damage before its end still shows.

use craft_media::isobmff::boxes::BoxIter;
use craft_media::isobmff::*;

/// Video and audio in four fragments, audio missing from the last, and a top-level `uuid` box (a
/// header longer than 8 bytes) between the second and the third fragment.
fn fragmented_file() -> Vec<u8> {
    let mut w = FragmentedWriter::new(Vec::new(), WriterOptions::new(Brand::Mp4));
    let avc = AvcConfig::new(vec![vec![0x67, 0x64, 0, 0x1F]], vec![vec![0x68]], 4);
    let v = w.add_track(TrackConfig::new(SampleEntry::avc(avc, 64, 64), 90_000)).unwrap();
    let a = w.add_track(TrackConfig::new(SampleEntry::aac(vec![0x11, 0x90], 2, 48_000), 48_000)).unwrap();
    for fragment in 0..4u8 {
        for i in 0..5u8 {
            let data = vec![fragment * 16 + i; 20 + usize::from(i) * 7];
            w.write_sample(v, WriteSample { data: &data, duration: 3003, composition_offset: 0, is_sync: i == 0 }).unwrap();
            if fragment != 3 {
                w.write_sample(a, WriteSample { data: &data[..9 + usize::from(i)], duration: 1024, composition_offset: 0, is_sync: true }).unwrap();
            }
        }
        w.flush_fragment().unwrap();
    }
    let mut out = w.finish().unwrap();
    let third_moof = moofs(&out)[2].0;
    let mut uuid = vec![0, 0, 0, 28, b'u', b'u', b'i', b'd'];
    uuid.extend_from_slice(&[0x5A; 16]);
    uuid.extend_from_slice(b"note");
    out.splice(third_moof..third_moof, uuid);
    out
}

/// Start and end of each top-level `moof` of `file`.
fn moofs(file: &[u8]) -> Vec<(usize, usize)> {
    BoxIter::new(file).map(Result::unwrap).filter(|b| b.kind == b"moof").map(|b| (b.offset, b.end())).collect()
}

/// The samples of `whole` that `file[..len]` holds: those whose `moof` (the last one before their
/// data) and bytes both are in it.
fn held(whole: &Track, moofs: &[(usize, usize)], len: usize) -> Vec<Sample> {
    whole
        .samples
        .iter()
        .filter(|s| {
            let moof_end = moofs.iter().rev().find(|&&(start, _)| (start as u64) < s.offset).map_or(usize::MAX, |&(_, end)| end);
            moof_end <= len && s.offset + u64::from(s.size) <= len as u64
        })
        .copied()
        .collect()
}

fn duration(samples: &[Sample]) -> u64 {
    samples.iter().map(|s| u64::from(s.duration)).sum()
}

/// Sets the duration field of the `mvhd` or `mdhd` box whose type is at `at` in `file` to `value`.
fn set_duration(file: &mut [u8], at: usize, value: u64) {
    if file[at + 4] == 1 {
        file[at + 28..at + 36].copy_from_slice(&value.to_be_bytes());
    } else {
        file[at + 20..at + 24].copy_from_slice(&u32::try_from(value).unwrap().to_be_bytes());
    }
}

#[test]
fn a_fragmented_file_cut_short_lists_the_samples_it_holds() {
    let file = fragmented_file();
    let whole = open(file.as_slice()).unwrap();
    let moofs = moofs(&file);
    let moov_end = BoxIter::new(&file).map(Result::unwrap).find(|b| b.kind == b"moov").unwrap().end();
    for len in moov_end..=file.len() {
        let f = open(&file[..len]).unwrap_or_else(|e| panic!("cut at {len} of {}: {e}", file.len()));
        for (t, w) in f.tracks.iter().zip(&whole.tracks) {
            let held = held(w, &moofs, len);
            assert_eq!(t.samples, held, "track {} cut at {len} of {}", t.id, file.len());
            assert_eq!(t.duration, duration(&held), "track {} cut at {len}", t.id);
        }
    }
}

#[test]
fn a_fragmented_file_cut_short_lasts_as_long_as_the_samples_it_holds() {
    // `mvhd` and `mdhd` declare twice the durations of the samples, as for a recording whose
    // later fragments are missing.
    let mut file = fragmented_file();
    let whole = open(file.as_slice()).unwrap();
    let moov_end = BoxIter::new(&file).map(Result::unwrap).find(|b| b.kind == b"moov").unwrap().end();
    let headers: Vec<usize> = (0..moov_end - 4).filter(|&i| &file[i..i + 4] == b"mvhd" || &file[i..i + 4] == b"mdhd").collect();
    let rescaled = |d: u64, t: &Track| u64::try_from(u128::from(d) * u128::from(whole.timescale) / u128::from(t.timescale)).unwrap();
    let declared: Vec<u64> = whole.tracks.iter().map(|t| 2 * duration(&t.samples)).collect();
    let movie = whole.tracks.iter().zip(&declared).map(|(t, &d)| rescaled(d, t)).max().unwrap();
    assert_eq!(headers.len(), 1 + declared.len());
    set_duration(&mut file, headers[0], movie);
    for (&at, &d) in headers[1..].iter().zip(&declared) {
        set_duration(&mut file, at, d);
    }
    let f = open(file.as_slice()).unwrap();
    assert_eq!(f.duration, movie);
    assert_eq!(f.tracks.iter().map(|t| t.duration).collect::<Vec<_>>(), declared);

    // A file that ends where a top-level box other than a `moof` ends reads as a whole file. One
    // that ends inside a box, or before the media data of its last `moof`, lasts as long as the
    // samples it holds.
    let moofs = moofs(&file);
    let box_ends: Vec<usize> = BoxIter::new(&file).map(Result::unwrap).filter(|b| b.kind != b"moof").map(|b| b.end()).collect();
    for len in (moov_end + 1..file.len()).filter(|len| !box_ends.contains(len)) {
        let f = open(&file[..len]).unwrap();
        let mut longest = 0;
        for (t, w) in f.tracks.iter().zip(&whole.tracks) {
            let held = duration(&held(w, &moofs, len));
            assert_eq!(t.duration, held, "track {} cut at {len} of {}", t.id, file.len());
            longest = longest.max(rescaled(held, t));
        }
        assert_eq!(f.duration, longest, "cut at {len} of {}", file.len());
    }
}

#[test]
fn damage_before_the_end_of_a_fragmented_file_is_not_taken_for_a_cut() {
    let file = fragmented_file();
    let moofs = moofs(&file);

    // A whole `moof` whose first `traf` claims one byte more than the `moof` holds.
    let (start, end) = moofs[0];
    let mut bad = file.clone();
    let traf = start + bad[start..].windows(4).position(|w| w == b"traf").unwrap() - 4;
    bad[traf..traf + 4].copy_from_slice(&u32::try_from(end - traf + 1).unwrap().to_be_bytes());
    assert!(open(bad.as_slice()).is_err());

    // The audio track's last run, in the third of four fragments, placed past the end of the file:
    // its samples are still listed and fail to read.
    let (start, end) = moofs[2];
    let mut bad = file.clone();
    let runs: Vec<usize> = (start..end - 4).filter(|&i| &bad[i..i + 4] == b"trun").collect();
    let data_offset = runs[1] + 12;
    bad[data_offset..data_offset + 4].copy_from_slice(&0x7FFF_0000i32.to_be_bytes());
    let f = open(bad.as_slice()).unwrap();
    let whole = open(file.as_slice()).unwrap();
    let audio = &f.tracks[1].samples;
    assert_eq!(audio.len(), whole.tracks[1].samples.len());
    assert!(f.read_sample(bad.as_slice(), 1, audio.len() - 1).is_err());
}
