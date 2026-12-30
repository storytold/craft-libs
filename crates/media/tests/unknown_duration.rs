//! A duration of all ones means "not known": such a file lasts as long as its samples.

use std::io::Cursor;

use craft_media::isobmff::*;

const SAMPLES: usize = 3;

fn track() -> TrackConfig {
    let avc = AvcConfig::new(vec![vec![0x67, 0x64, 0, 0x1F]], vec![vec![0x68]], 4);
    TrackConfig::new(SampleEntry::avc(avc, 64, 64), 90_000)
}

const SAMPLE: WriteSample<'static> = WriteSample { data: &[1; 20], duration: 3000, composition_offset: 0, is_sync: true };

fn whole(created: Option<u64>) -> Vec<u8> {
    let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
    w.set_creation_time(created);
    let v = w.add_track(track()).unwrap();
    for _ in 0..SAMPLES {
        w.write_sample(v, SAMPLE).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn fragmented(created: Option<u64>) -> Vec<u8> {
    let mut w = FragmentedWriter::new(Vec::new(), WriterOptions::new(Brand::Mp4));
    w.set_creation_time(created).unwrap();
    let v = w.add_track(track()).unwrap();
    for _ in 0..SAMPLES {
        w.write_sample(v, SAMPLE).unwrap();
    }
    w.finish().unwrap()
}

/// Sets the duration of the `kind` box in `file` to all ones, in the size its version gives it.
fn forget_duration(file: &mut [u8], kind: &[u8; 4]) {
    let version = file.windows(4).position(|w| w == kind).unwrap() + 4;
    // After the version, the flags, two times and the timescale (`tkhd`: the track ID and 4 bytes).
    let track_id = if kind == b"tkhd" { 4 } else { 0 };
    let (at, len) = if file[version] == 1 { (24, 8) } else { (16, 4) };
    file[version + at + track_id..][..len].fill(0xFF);
}

#[test]
fn a_file_of_unknown_duration_lasts_as_long_as_its_samples() {
    // A creation time past 32 bits makes the writers write 64-bit durations.
    for created in [None, Some(1 << 33)] {
        for mut file in [whole(created), fragmented(created)] {
            for kind in [b"mvhd", b"tkhd", b"mdhd"] {
                forget_duration(&mut file, kind);
            }
            let f = open(file.as_slice()).unwrap();
            let t = &f.tracks[0];
            assert_eq!(t.samples.len(), SAMPLES);
            assert_eq!(t.duration, t.samples.iter().map(|s| u64::from(s.duration)).sum::<u64>());
            assert_eq!(f.duration * u64::from(t.timescale), t.duration * u64::from(f.timescale));
            assert_eq!(t.tkhd_duration, 0, "not known");
        }
    }
}

#[test]
fn only_the_movie_header_not_knowing_takes_the_longest_track() {
    let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
    for samples in [SAMPLES, 2 * SAMPLES] {
        let v = w.add_track(track()).unwrap();
        for _ in 0..samples {
            w.write_sample(v, SAMPLE).unwrap();
        }
    }
    let mut file = w.finish().unwrap().into_inner();
    let known = open(file.as_slice()).unwrap();
    forget_duration(&mut file, b"mvhd");
    let f = open(file.as_slice()).unwrap();
    assert_eq!((f.duration, f.tracks[0].duration), (known.duration, known.tracks[0].duration));
}

/// The edit list shows less than the samples hold, and the movie header says so.
#[test]
fn a_known_movie_duration_stays_when_only_the_media_header_does_not_know() {
    let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
    let mut config = track();
    config.media_start = Some(6000);
    let v = w.add_track(config).unwrap();
    for _ in 0..SAMPLES {
        w.write_sample(v, SAMPLE).unwrap();
    }
    let mut file = w.finish().unwrap().into_inner();
    let known = open(file.as_slice()).unwrap();
    forget_duration(&mut file, b"mdhd");
    let f = open(file.as_slice()).unwrap();
    assert_eq!((f.duration, f.tracks[0].duration), (known.duration, known.tracks[0].duration));
}
