//! A progressive file cut short (a recording that stopped, a download that did not finish) says which
//! of the samples its `moov` lists it still holds.

use craft_media::isobmff::boxes::BoxIter;
use craft_media::isobmff::*;

/// Video with B-frames and audio, the `moov` in front and the samples interleaved: two groups of
/// seven pictures in the decode order I P B B P B B, shown in the order I B B P B B P.
fn faststart_file() -> Vec<u8> {
    let mut w = Mp4Writer::new(std::io::Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
    let avc = AvcConfig::new(vec![vec![0x67, 0x64, 0, 0x1F]], vec![vec![0x68]], 4);
    let v = w.add_track(TrackConfig::new(SampleEntry::avc(avc, 64, 64), 90_000)).unwrap();
    let a = w.add_track(TrackConfig::new(SampleEntry::aac(vec![0x11, 0x90], 2, 48_000), 48_000)).unwrap();
    for group in 0..2u8 {
        for (i, place) in (0u8..).zip([0i32, 3, 1, 2, 6, 4, 5]) {
            let data = vec![group * 16 + i; 20 + usize::from(i) * 7];
            let composition_offset = (place - i32::from(i) + 2) * 3003;
            w.write_sample(v, WriteSample { data: &data, duration: 3003, composition_offset, is_sync: i == 0 }).unwrap();
            w.write_sample(a, WriteSample { data: &data[..9 + usize::from(i)], duration: 1024, composition_offset: 0, is_sync: true }).unwrap();
        }
    }
    w.finish_faststart().unwrap().into_inner()
}

/// Every length `file` can be cut to after its `moov`, its whole length included.
fn cuts(file: &[u8]) -> std::ops::RangeInclusive<usize> {
    BoxIter::new(file).map(Result::unwrap).find(|b| b.kind == b"moov").unwrap().end()..=file.len()
}

/// The samples of `whole` whose bytes are in the first `len` bytes of the file.
fn held(whole: &Track, len: usize) -> Vec<Sample> {
    whole.samples.iter().filter(|s| s.offset + u64::from(s.size) <= len as u64).copied().collect()
}

#[test]
fn a_file_cut_short_holds_the_listed_samples_whose_bytes_are_in_it() {
    let file = faststart_file();
    let whole = open(file.as_slice()).unwrap();
    for len in cuts(&file) {
        let cut = &file[..len];
        let f = open(cut).unwrap();
        // the tables and durations stay as the file declares them
        assert_eq!(f.duration, whole.duration);
        for (i, (t, w)) in f.tracks.iter().zip(&whole.tracks).enumerate() {
            assert_eq!((&t.samples, t.duration), (&w.samples, w.duration), "track {i} cut at {len} of {}", file.len());
            let held = held(w, len);
            assert_eq!(t.held_samples(), held, "track {i} cut at {len} of {}", file.len());
            assert!((0..t.samples.len()).all(|s| f.read_sample(cut, i, s).is_ok() == (s < held.len())), "track {i} cut at {len}");
        }
    }
}

#[test]
fn a_time_lookup_in_a_file_cut_short_finds_a_sample_it_holds() {
    let file = faststart_file();
    let whole = open(file.as_slice()).unwrap();
    for len in cuts(&file) {
        let f = open(&file[..len]).unwrap();
        for (t, w) in f.tracks.iter().zip(&whole.tracks) {
            // a file that is only its headers is looked up by all the samples they list
            let held = held(w, len);
            let shown = if held.is_empty() { &w.samples } else { &held };
            for pts in w.samples.iter().flat_map(|s| [s.pts - 1, s.pts]) {
                let before = (0..shown.len()).filter(|&i| shown[i].pts <= pts).max_by_key(|&i| shown[i].pts);
                let expected = before.or_else(|| (0..shown.len()).min_by_key(|&i| shown[i].pts));
                assert_eq!(t.sample_at_pts(pts), expected, "track {} at {pts}, cut at {len} of {}", t.id, file.len());
            }
        }
    }
}

#[test]
fn a_sample_past_the_end_of_the_file_before_one_inside_it_is_not_a_cut() {
    // Chunk offsets of one sample each: the fourth picture's points past the end of the file.
    let mut file = faststart_file();
    let whole = open(file.as_slice()).unwrap();
    let lost = 3;
    let stco = file.windows(4).position(|w| w == b"stco").unwrap() + 4;
    let entry = stco + 8 + 4 * lost;
    file[entry..entry + 4].copy_from_slice(&0x7FFF_0000u32.to_be_bytes());
    let f = open(file.as_slice()).unwrap();
    let (t, w) = (&f.tracks[0], &whole.tracks[0]);
    assert_ne!(t.samples[lost].offset, w.samples[lost].offset);
    assert_eq!(t.held_samples(), t.samples);
    assert_eq!(t.sample_at_pts(t.samples[lost].pts), Some(lost));
    assert!((0..t.samples.len()).all(|i| f.read_sample(file.as_slice(), 0, i).is_ok() == (i != lost)));
}

#[test]
fn a_chunk_of_pcm_the_file_ends_inside_is_held_up_to_its_last_whole_frame() {
    // Stereo 16-bit sound, 60 frames of 4 bytes in one chunk, which reads as one sample.
    let pcm = PcmConfig { bits: 16, float: false, signed: true, big_endian: false, channels: 2, sample_rate: 48_000.0 };
    let data: Vec<u8> = (0..240u8).collect();
    let mut w = Mp4Writer::new(std::io::Cursor::new(Vec::new()), WriterOptions::new(Brand::Mov)).unwrap();
    let a = w.add_track(TrackConfig::new(SampleEntry::pcm(pcm), 48_000)).unwrap();
    w.write_sample(a, WriteSample { data: &data, duration: 60, composition_offset: 0, is_sync: true }).unwrap();
    let file = w.finish_faststart().unwrap().into_inner();
    let whole = open(file.as_slice()).unwrap();
    let start = usize::try_from(whole.tracks[0].samples[0].offset).unwrap();
    assert_eq!(whole.tracks[0].samples.len(), 1);
    for len in cuts(&file) {
        let cut = &file[..len];
        let f = open(cut).unwrap();
        let t = &f.tracks[0];
        let held = (0..t.held_samples().len()).flat_map(|i| f.read_sample(cut, 0, i).unwrap()).collect::<Vec<_>>();
        let frames = len.saturating_sub(start) / 4;
        assert_eq!(held, data[..frames * 4], "cut at {len} of {}", file.len());
        assert_eq!(t.held_samples().iter().map(|s| s.duration as usize).sum::<usize>(), frames);
        // what the cut lost of the chunk follows it
        assert!(t.samples.windows(2).all(|w| w[1].dts == w[0].dts + i64::from(w[0].duration) && w[1].offset == w[0].offset + u64::from(w[0].size)));
    }
}
