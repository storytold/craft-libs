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
            assert_eq!(t.held_samples(), held, "track {} cut at {len} of {}", t.id, file.len());
            assert_eq!(t.duration, duration(&held), "track {} cut at {len}", t.id);
        }
    }
}

#[test]
fn a_fragmented_file_cut_short_lasts_as_long_as_the_samples_it_holds() {
    cuts_last_as_long_as_their_samples(fragmented_file());
}

/// `d` in the media timescale of `t`, in the movie timescale of `movie`.
fn rescaled(d: u64, t: &Track, movie: &Mp4File) -> u64 {
    u64::try_from(u128::from(d) * u128::from(movie.timescale) / u128::from(t.timescale)).unwrap()
}

/// Sets `mvhd` and `mdhd` of `file` to declare twice the durations of its samples, as for a
/// recording whose later fragments are missing, and returns the declared movie and track durations.
fn declare_twice_the_durations(file: &mut [u8]) -> (u64, Vec<u64>) {
    let whole = open(&*file).unwrap();
    let moov_end = BoxIter::new(file).map(Result::unwrap).find(|b| b.kind == b"moov").unwrap().end();
    let headers: Vec<usize> = (0..moov_end - 4).filter(|&i| &file[i..i + 4] == b"mvhd" || &file[i..i + 4] == b"mdhd").collect();
    let declared: Vec<u64> = whole.tracks.iter().map(|t| 2 * duration(&t.samples)).collect();
    let movie = whole.tracks.iter().zip(&declared).map(|(t, &d)| rescaled(d, t, &whole)).max().unwrap();
    assert_eq!(headers.len(), 1 + declared.len());
    set_duration(file, headers[0], movie);
    for (&at, &d) in headers[1..].iter().zip(&declared) {
        set_duration(file, at, d);
    }
    (movie, declared)
}

/// With `mvhd` and `mdhd` declaring twice the durations of the samples of `file`, the whole file
/// keeps the declared durations, and `file` cut at every length after its `moov`, except where a
/// top-level box other than a `moof` ends, lasts as long as the samples it holds. (They are shown
/// in decode order.)
fn cuts_last_as_long_as_their_samples(mut file: Vec<u8>) {
    let whole = open(file.as_slice()).unwrap();
    let moov_end = BoxIter::new(&file).map(Result::unwrap).find(|b| b.kind == b"moov").unwrap().end();
    let rescaled = |d: u64, t: &Track| rescaled(d, t, &whole);
    let (movie, declared) = declare_twice_the_durations(&mut file);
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
fn four_zero_bytes_after_a_whole_fragmented_file_are_not_a_cut() {
    // The QuickTime terminator: a whole file that ends with it keeps the durations `mvhd` and
    // `mdhd` declare, as it does without it.
    let mut file = fragmented_file();
    let whole = open(file.as_slice()).unwrap();
    let (movie, declared) = declare_twice_the_durations(&mut file);
    file.extend_from_slice(&[0; 4]);
    let f = open(file.as_slice()).unwrap();
    assert_eq!(f.duration, movie);
    assert_eq!(f.tracks.iter().map(|t| t.duration).collect::<Vec<_>>(), declared);
    for (t, w) in f.tracks.iter().zip(&whole.tracks) {
        assert_eq!(t.samples, w.samples, "track {}", t.id);
    }
}

#[test]
fn any_other_trailer_shorter_than_a_box_header_is_a_cut() {
    // The start of a box header the file ends inside: one to three of its leading zero bytes, its
    // size (not zero), or more of it, up to one byte short of a whole header. Also five to seven
    // zero bytes.
    let mut file = fragmented_file();
    let whole = open(file.as_slice()).unwrap();
    declare_twice_the_durations(&mut file);
    let header = [0, 0, 0, 0x10, b'm', b'd', b'a', b't'];
    let zeros = [0; 7];
    let trailers = (1..8).map(|n| &header[..n]).chain((5..8).map(|n| &zeros[..n]));
    for trailer in trailers {
        let f = open([file.as_slice(), trailer].concat().as_slice()).unwrap();
        let mut longest = 0;
        for (t, w) in f.tracks.iter().zip(&whole.tracks) {
            assert_eq!(t.samples, w.samples, "track {} after {trailer:?}", t.id);
            assert_eq!(t.duration, duration(&t.samples), "track {} after {trailer:?}", t.id);
            longest = longest.max(rescaled(t.duration, t, &whole));
        }
        assert_eq!(f.duration, longest, "after {trailer:?}");
    }
}

/// Video with B-frames and audio in three fragments. Each fragment's video is seven pictures in the
/// decode order I P B B P B B, shown in the order I B B P B B P and two pictures late, as x264 and
/// ffmpeg write them.
fn b_frame_file() -> Vec<u8> {
    let mut w = FragmentedWriter::new(Vec::new(), WriterOptions::new(Brand::Mp4));
    let avc = AvcConfig::new(vec![vec![0x67, 0x64, 0, 0x1F]], vec![vec![0x68]], 4);
    let v = w.add_track(TrackConfig::new(SampleEntry::avc(avc, 64, 64), 90_000)).unwrap();
    let a = w.add_track(TrackConfig::new(SampleEntry::aac(vec![0x11, 0x90], 2, 48_000), 48_000)).unwrap();
    // Where each picture, in decode order, is shown in its fragment.
    let shown = [0i32, 3, 1, 2, 6, 4, 5];
    for fragment in 0..3u8 {
        for (i, &place) in (0u8..).zip(&shown) {
            let data = vec![fragment * 16 + i; 20 + usize::from(i) * 7];
            let composition_offset = (place - i32::from(i) + 2) * 3003;
            w.write_sample(v, WriteSample { data: &data, duration: 3003, composition_offset, is_sync: i == 0 }).unwrap();
            w.write_sample(a, WriteSample { data: &data[..9 + usize::from(i)], duration: 1024, composition_offset: 0, is_sync: true }).unwrap();
        }
        w.flush_fragment().unwrap();
    }
    w.finish().unwrap()
}

#[test]
fn a_fragmented_file_cut_short_lasts_until_its_last_held_picture_stops_being_shown() {
    let file = b_frame_file();
    let whole = open(file.as_slice()).unwrap();
    for t in &whole.tracks {
        assert_eq!(t.duration, duration(&t.samples), "the whole file keeps the durations of its samples");
    }
    let rescaled = |d: u64, t: &Track| u64::try_from(u128::from(d) * u128::from(whole.timescale) / u128::from(t.timescale)).unwrap();
    // A cut loses the B-frames after the last picture it holds in decode order, but that picture
    // may be shown after them: the track lasts, from the decode time of its first sample, until
    // the last picture it holds stops being shown.
    let moofs = moofs(&file);
    let moov_end = BoxIter::new(&file).map(Result::unwrap).find(|b| b.kind == b"moov").unwrap().end();
    let box_ends: Vec<usize> = BoxIter::new(&file).map(Result::unwrap).filter(|b| b.kind != b"moof").map(|b| b.end()).collect();
    let mut lost_b_frames = 0;
    for len in (moov_end + 1..file.len()).filter(|len| !box_ends.contains(len)) {
        let f = open(&file[..len]).unwrap();
        let mut longest = 0;
        for (t, w) in f.tracks.iter().zip(&whole.tracks) {
            let held = held(w, &moofs, len);
            let shown_until = held.iter().map(|s| s.pts + i64::from(s.duration)).max().map_or(0, |end| u64::try_from(end - held[0].dts).unwrap());
            assert_eq!(t.duration, shown_until, "track {} cut at {len} of {}", t.id, file.len());
            // (more than the two pictures' delay past the samples' durations)
            lost_b_frames += usize::from(shown_until > duration(&held) + 2 * 3003);
            longest = longest.max(rescaled(shown_until, t));
        }
        assert_eq!(f.duration, longest, "cut at {len} of {}", file.len());
    }
    assert!(lost_b_frames > 0);
}

/// A box of type `kind` around `body`.
fn mp4_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut b = u32::try_from(8 + body.len()).unwrap().to_be_bytes().to_vec();
    b.extend_from_slice(kind);
    b.extend_from_slice(body);
    b
}

/// Video and audio in four fragments. The last `moof` gives each track one run of five samples
/// with no per-sample fields: video samples of 4096 bytes, more than the rest of the file, then
/// audio samples of 100 bytes right after them. The `tfhd`s give the default size and duration,
/// and only the video `trun` a data offset.
fn default_size_last_fragment() -> Vec<u8> {
    let mut w = FragmentedWriter::new(Vec::new(), WriterOptions::new(Brand::Mp4));
    let avc = AvcConfig::new(vec![vec![0x67, 0x64, 0, 0x1F]], vec![vec![0x68]], 4);
    let v = w.add_track(TrackConfig::new(SampleEntry::avc(avc, 64, 64), 90_000)).unwrap();
    let a = w.add_track(TrackConfig::new(SampleEntry::aac(vec![0x11, 0x90], 2, 48_000), 48_000)).unwrap();
    for fragment in 0..4u8 {
        for i in 0..5u8 {
            let (video, audio) = if fragment == 3 { (4096, 100) } else { (20 + usize::from(i) * 7, 9 + usize::from(i)) };
            let data = vec![fragment * 16 + i; video];
            w.write_sample(v, WriteSample { data: &data, duration: 3003, composition_offset: 0, is_sync: true }).unwrap();
            w.write_sample(a, WriteSample { data: &data[..audio], duration: 1024, composition_offset: 0, is_sync: true }).unwrap();
        }
        w.flush_fragment().unwrap();
    }
    let mut out = w.finish().unwrap();
    let ids: Vec<u32> = open(out.as_slice()).unwrap().tracks.iter().map(|t| t.id).collect();
    let (start, end) = *moofs(&out).last().unwrap();
    let mdat_header = BoxIter::new(&out).map(Result::unwrap).find(|b| b.offset == end).unwrap().header_len;
    let traf = |id: u32, tfhd_flags: u32, duration: u32, size: u32, data_offset: Option<i32>| {
        let mut tfhd = tfhd_flags.to_be_bytes().to_vec();
        for field in [id, duration, size] {
            tfhd.extend_from_slice(&field.to_be_bytes());
        }
        let mut trun = u32::from(data_offset.is_some()).to_be_bytes().to_vec();
        trun.extend_from_slice(&5u32.to_be_bytes());
        trun.extend(data_offset.map(i32::to_be_bytes).into_iter().flatten());
        mp4_box(b"traf", &[mp4_box(b"tfhd", &tfhd), mp4_box(b"trun", &trun)].concat())
    };
    // The video run's data starts after the `moof` (0x20000); the audio run's after the video run.
    let moof = |data_offset: i32| {
        let mfhd = mp4_box(b"mfhd", &[0, 0, 0, 0, 0, 0, 0, 4]);
        mp4_box(b"moof", &[mfhd, traf(ids[0], 0x2_0018, 3003, 4096, Some(data_offset)), traf(ids[1], 0x18, 1024, 100, None)].concat())
    };
    let data_offset = i32::try_from(moof(0).len() + mdat_header).unwrap();
    out.splice(start..end, moof(data_offset));
    out
}

#[test]
fn a_cut_last_fragment_of_default_size_samples_lists_the_samples_it_holds() {
    let file = default_size_last_fragment();
    let whole = open(file.as_slice()).unwrap();
    for (track, size) in [(0, 4096), (1, 100)] {
        let samples = &whole.tracks[track].samples;
        assert_eq!(samples.len(), 20);
        for (i, s) in samples.iter().enumerate().skip(15) {
            assert_eq!(whole.read_sample(file.as_slice(), track, i).unwrap(), vec![48 + i as u8 - 15; size]);
            assert_eq!(s.size as usize, size);
        }
    }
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
fn a_cut_last_fragment_of_default_size_samples_lasts_as_long_as_the_samples_it_holds() {
    // Also when the file ends right after the last `moof`, which leaves out all its samples.
    cuts_last_as_long_as_their_samples(default_size_last_fragment());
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
