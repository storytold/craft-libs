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

/// Adds `by` to the big-endian `u32` at `at`.
fn add_u32(file: &mut [u8], at: usize, by: u32) {
    let v = u32::from_be_bytes(file[at..at + 4].try_into().unwrap());
    file[at..at + 4].copy_from_slice(&(v + by).to_be_bytes());
}

#[test]
fn a_cut_inside_one_of_several_pcm_chunks_keeps_every_frame_listed_at_its_time() {
    // Four chunks of 15 frames of stereo 16-bit sound, a compressed sample after each.
    let pcm = PcmConfig { bits: 16, float: false, signed: true, big_endian: false, channels: 2, sample_rate: 48_000.0 };
    let mut w = Mp4Writer::new(std::io::Cursor::new(Vec::new()), WriterOptions::new(Brand::Mov)).unwrap();
    let a = w.add_track(TrackConfig::new(SampleEntry::pcm(pcm), 48_000)).unwrap();
    let b = w.add_track(TrackConfig::new(SampleEntry::aac(vec![0x11, 0x90], 2, 48_000), 48_000)).unwrap();
    for _ in 0..4 {
        w.write_sample(a, WriteSample { data: &[1; 60], duration: 15, composition_offset: 0, is_sync: true }).unwrap();
        w.write_sample(b, WriteSample { data: &[2; 7], duration: 1024, composition_offset: 0, is_sync: true }).unwrap();
    }
    let mut file = w.finish_faststart().unwrap().into_inner();

    // The writer gives every frame the duration 1. Make that three runs in `stts`, two of which begin
    // inside a chunk, so that a frame left out or counted twice moves the later chunks.
    let runs = [(20u32, 1u32), (17, 2), (23, 3)];
    let grown = 16;
    let find = |file: &[u8], kind: &[u8; 4]| file.windows(4).position(|w| w == kind).unwrap();
    for kind in [b"moov", b"trak", b"mdia", b"minf", b"stbl", b"stts"] {
        let size = find(&file, kind) - 4;
        add_u32(&mut file, size, grown);
    }
    for stco in (0..file.len() - 4).filter(|&i| &file[i..i + 4] == b"stco").collect::<Vec<_>>() {
        for chunk in 0..4 {
            add_u32(&mut file, stco + 12 + 4 * chunk, grown);
        }
    }
    let count = find(&file, b"stts") + 8;
    let table = [(runs.len() as u32).to_be_bytes()].into_iter().chain(runs.iter().flat_map(|r| [r.0.to_be_bytes(), r.1.to_be_bytes()]));
    file.splice(count..count + 12, table.flatten());

    let durations: Vec<u32> = runs.iter().flat_map(|&(n, d)| std::iter::repeat_n(d, n as usize)).collect();
    let chunks: Vec<u64> = open(file.as_slice()).unwrap().tracks[a].samples.iter().map(|s| s.offset).collect();
    assert_eq!(chunks.len(), 4);
    for len in cuts(&file) {
        let f = open(&file[..len]).unwrap();
        let t = &f.tracks[a];
        // each chunk is one sample, or two where the cut leaves some of its frames but not all
        let mut expected = Vec::new();
        for (chunk, &offset) in chunks.iter().enumerate() {
            let first = chunk * 15;
            let in_file = usize::try_from((len as u64).saturating_sub(offset) / 4).unwrap().min(15);
            for frames in [first..first + in_file, first + in_file..first + 15] {
                if !frames.is_empty() {
                    let dts = durations[..frames.start].iter().map(|&d| i64::from(d)).sum();
                    expected.push(Sample {
                        offset: offset + (frames.start - first) as u64 * 4,
                        size: frames.len() as u32 * 4,
                        dts,
                        pts: dts,
                        duration: durations[frames].iter().sum(),
                        is_sync: true,
                        description_index: 1,
                    });
                }
            }
        }
        assert_eq!(t.samples, expected, "cut at {len} of {}", file.len());
        assert_eq!(t.held_samples(), held(t, len), "cut at {len} of {}", file.len());
    }
}

#[test]
fn a_cut_inside_a_chunk_of_pcm_too_large_for_one_sample_leaves_the_other_tracks_what_the_whole_chunk_does() {
    // Stereo 16-bit sound in one chunk 20 MiB into a 30 MiB file, which lists the 30 MiB of it the
    // file could hold: a 16 MiB piece and the rest. The file ends inside the first piece. The
    // pieces of a chunk that large take from what the file's length allows for samples no table
    // backs; a cut must take no more of it than the whole chunk does, or the 8 samples of 1 MiB of
    // the next track no longer fit.
    let pcm = PcmConfig { bits: 16, float: false, signed: true, big_endian: false, channels: 2, sample_rate: 48_000.0 };
    let mut w = Mp4Writer::new(std::io::Cursor::new(Vec::new()), WriterOptions::new(Brand::Mov)).unwrap();
    let a = w.add_track(TrackConfig::new(SampleEntry::pcm(pcm), 48_000)).unwrap();
    let b = w.add_track(TrackConfig::new(SampleEntry::aac(vec![0x11, 0x90], 2, 48_000), 48_000)).unwrap();
    w.write_sample(a, WriteSample { data: &[1; 240], duration: 60, composition_offset: 0, is_sync: true }).unwrap();
    for _ in 0..8 {
        w.write_sample(b, WriteSample { data: &[2; 7], duration: 1024, composition_offset: 0, is_sync: true }).unwrap();
    }
    let mut file = w.finish_faststart().unwrap().into_inner();
    let (piece, padding, len) = (16usize << 20, 20usize << 20, 30usize << 20);
    let all = |file: &[u8], kind: &[u8; 4]| (0..file.len() - 4).filter(|&i| &file[i..i + 4] == kind).collect::<Vec<_>>();
    let set_u32 = |file: &mut [u8], at: usize, v: u32| file[at..at + 4].copy_from_slice(&v.to_be_bytes());
    // track a: one chunk of more frames than the file holds; track b: samples of 1 MiB
    let frames = (32u32 << 20) / 4;
    let (stts, stsz, stsc) = (all(&file, b"stts")[0], all(&file, b"stsz"), all(&file, b"stsc")[0]);
    set_u32(&mut file, stts + 12, frames);
    set_u32(&mut file, stsz[0] + 12, frames);
    set_u32(&mut file, stsc + 16, frames);
    set_u32(&mut file, stsz[1] + 8, 1 << 20);
    // the chunks move `padding` bytes on, and the media data runs to the end of the file
    for stco in all(&file, b"stco") {
        let n = u32::from_be_bytes(file[stco + 8..stco + 12].try_into().unwrap()) as usize;
        for chunk in 0..n {
            add_u32(&mut file, stco + 12 + 4 * chunk, padding as u32);
        }
    }
    let mdat = all(&file, b"mdat")[0] - 4;
    file.splice(mdat + 8..mdat + 8, std::iter::repeat_n(0, padding));
    file.resize(len, 1);
    set_u32(&mut file, mdat, (len - mdat) as u32);
    let f = open(file.as_slice()).unwrap();
    assert_eq!(f.tracks[b].samples.len(), 8, "the next track keeps every sample it lists");
    let t = &f.tracks[a];
    let start = mdat + 8 + padding;
    // the whole frames in the file
    assert_eq!(t.held_samples().iter().map(|s| u64::from(s.size)).sum::<u64>(), ((len - start) / 4 * 4) as u64);
    assert!(t.samples.iter().all(|s| s.size as usize <= piece), "{:?}", t.samples.iter().map(|s| s.size).collect::<Vec<_>>());
    assert!(t.samples.windows(2).all(|w| w[1].offset == w[0].offset + u64::from(w[0].size)));
}

#[test]
fn a_cut_file_opens_with_the_frames_it_holds_of_a_pcm_chunk_too_large_for_one_sample() {
    // Stereo 16-bit sound in one chunk that a 10 MiB file ends inside. Its `stsz` lists samples of
    // one byte, so the chunk can list more frames than the file holds: 20 MiB of them (a 16 MiB
    // piece the file ends inside, then 4 MiB) or 40 MiB (that piece, a second one wholly past the
    // end, then 8 MiB). Each piece takes of what the file's length allows only the bytes of the
    // file it covers, so the file opens with the frames it holds.
    let pcm = PcmConfig { bits: 16, float: false, signed: true, big_endian: false, channels: 2, sample_rate: 48_000.0 };
    let all = |file: &[u8], kind: &[u8; 4]| (0..file.len() - 4).filter(|&i| &file[i..i + 4] == kind).collect::<Vec<_>>();
    let set_u32 = |file: &mut [u8], at: usize, v: u32| file[at..at + 4].copy_from_slice(&v.to_be_bytes());
    let (piece, len) = (16usize << 20, 10usize << 20);
    for mib in [20u32, 40] {
        let mut w = Mp4Writer::new(std::io::Cursor::new(Vec::new()), WriterOptions::new(Brand::Mov)).unwrap();
        let a = w.add_track(TrackConfig::new(SampleEntry::pcm(pcm), 48_000)).unwrap();
        w.write_sample(a, WriteSample { data: &[1; 240], duration: 60, composition_offset: 0, is_sync: true }).unwrap();
        let mut file = w.finish_faststart().unwrap().into_inner();
        let frames = (mib << 20) / 4;
        let (stts, stsz, stsc, stco) = (all(&file, b"stts")[0], all(&file, b"stsz")[0], all(&file, b"stsc")[0], all(&file, b"stco")[0]);
        set_u32(&mut file, stts + 12, frames);
        set_u32(&mut file, stts + 16, 1);
        set_u32(&mut file, stsz + 8, 1);
        set_u32(&mut file, stsz + 12, frames);
        set_u32(&mut file, stsc + 16, frames);
        let start = u32::from_be_bytes(file[stco + 12..stco + 16].try_into().unwrap()) as usize;
        let mdat = all(&file, b"mdat")[0] - 4;
        file.resize(len, 1);
        set_u32(&mut file, mdat, (len - mdat) as u32);
        let f = open(file.as_slice()).unwrap_or_else(|e| panic!("a chunk of {mib} MiB: {e}"));
        let t = &f.tracks[a];
        let sizes = t.samples.iter().map(|s| s.size).collect::<Vec<_>>();
        // the whole frames in the file are held, and every frame the chunk lists is there at its time
        assert_eq!(t.held_samples().iter().map(|s| u64::from(s.size)).sum::<u64>(), ((len - start) / 4 * 4) as u64, "{mib} MiB: {sizes:?}");
        assert_eq!(t.samples.iter().map(|s| u64::from(s.duration)).sum::<u64>(), u64::from(frames), "{mib} MiB: {sizes:?}");
        assert!(t.samples.iter().all(|s| s.size as usize <= piece), "{mib} MiB: {sizes:?}");
        assert!(t.samples.windows(2).all(|w| w[1].offset == w[0].offset + u64::from(w[0].size)), "{mib} MiB: {sizes:?}");
    }
}

#[test]
fn a_chunk_of_pcm_frames_of_no_bytes_stays_one_sample_wherever_the_file_ends() {
    // 8-bit mono sound whose `pcmC` says 0 bits: no frame of it can lie past a cut.
    let pcm = PcmConfig { bits: 8, float: false, signed: true, big_endian: false, channels: 1, sample_rate: 48_000.0 };
    let mut w = Mp4Writer::new(std::io::Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
    let a = w.add_track(TrackConfig::new(SampleEntry::pcm(pcm), 48_000)).unwrap();
    w.write_sample(a, WriteSample { data: &[1; 60], duration: 60, composition_offset: 0, is_sync: true }).unwrap();
    let mut file = w.finish_faststart().unwrap().into_inner();
    let bits = file.windows(4).position(|w| w == b"pcmC").unwrap() + 9;
    assert_eq!(std::mem::take(&mut file[bits]), 8);
    let whole = open(file.as_slice()).unwrap();
    assert_eq!(whole.tracks[a].samples.iter().map(|s| (s.size, s.duration)).collect::<Vec<_>>(), [(0, 60)]);
    for len in cuts(&file) {
        assert_eq!(open(&file[..len]).unwrap().tracks[a].samples, whole.tracks[a].samples, "cut at {len} of {}", file.len());
    }
}
