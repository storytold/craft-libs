//! Property tests: write with our muxers, read back, compare sample tables and bytes.

use craft_media::isobmff::*;
use proptest::prelude::*;
use std::collections::BTreeMap;
use std::io::{Cursor, Seek, SeekFrom, Write};

#[derive(Clone, Debug)]
struct S {
    size: usize,
    duration: u32,
    cto: i32,
    sync: bool,
}

fn sample_strategy() -> impl Strategy<Value = S> {
    (0usize..300, 1u32..3000, -200i32..2000, any::<bool>()).prop_map(|(size, duration, cto, sync)| S { size, duration, cto, sync })
}

fn payload(track: usize, i: usize, n: usize) -> Vec<u8> {
    (0..n).map(|k| (track * 31 + i * 7 + k) as u8).collect()
}

fn entry(kind: u8) -> SampleEntry {
    match kind {
        0 => SampleEntry::avc(AvcConfig::new(vec![vec![0x67, 0x64, 0, 0x28, 1, 2]], vec![vec![0x68, 3]], 4), 320, 240),
        1 => SampleEntry::prores(FourCc(*b"apcn"), 1920, 1080),
        2 => SampleEntry::aac(vec![0x11, 0x90], 2, 48000),
        _ => SampleEntry::jpeg(64, 64),
    }
}

/// The Fujifilm X-T20 writes the size of one channel in `stsz`, but counts interleaved
/// frames in `stsc` and `stts`. Reading half of each chunk leaves a gap before the next.
#[test]
fn quicktime_pcm_returns_whole_frames_when_stsz_counts_bytes_per_channel() {
    for big_endian in [false, true] {
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mov)).unwrap();
        let pcm = PcmConfig { bits: 16, channels: 2, sample_rate: 48_000.0, signed: true, big_endian, float: false };
        let audio = w.add_track(TrackConfig::new(SampleEntry::pcm(pcm), 48_000)).unwrap();
        let video = w.add_track(TrackConfig::new(SampleEntry::jpeg(64, 64), 25)).unwrap();
        let chunks = [payload(audio, 0, 12), payload(audio, 1, 20)];
        for data in &chunks {
            w.write_sample(audio, WriteSample { data, duration: 0, composition_offset: 0, is_sync: true }).unwrap();
            w.write_sample(video, WriteSample { data: &[7; 8], duration: 1, composition_offset: 0, is_sync: true }).unwrap();
        }
        let mut movie = w.finish().unwrap().into_inner();
        // First track: replace the writer's four bytes per frame with two bytes per channel.
        let size = movie.windows(4).position(|w| w == b"stsz").unwrap() + 8;
        movie[size..size + 4].copy_from_slice(&2u32.to_be_bytes());
        let file = open(movie.as_slice()).unwrap();
        for (i, data) in chunks.iter().enumerate() {
            assert_eq!(file.read_sample(movie.as_slice(), audio, i).unwrap(), *data);
            assert_eq!(file.tracks[audio].samples[i].duration as usize, data.len() / 4);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn progressive_roundtrip(
        tracks in prop::collection::vec((0u8..4, prop::collection::vec(sample_strategy(), 0..40)), 1..4),
        order in prop::collection::vec(0usize..4, 0..200),
        mov in any::<bool>(),
        fast in any::<bool>(),
        with_pcm in any::<bool>(),
        start in prop::option::of(0i64..500),
    ) {
        let brand = if mov { Brand::Mov } else { Brand::Mp4 };
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(brand)).unwrap();
        for (k, (kind, _)) in tracks.iter().enumerate() {
            let mut cfg = TrackConfig::new(entry(*kind), 1000 + k as u32 * 11);
            cfg.media_start = start;
            w.add_track(cfg).unwrap();
        }
        let pcm_track = if with_pcm {
            let p = PcmConfig { bits: 24, float: false, big_endian: false, signed: true, channels: 2, sample_rate: 48000.0 };
            Some(w.add_track(TrackConfig::new(SampleEntry::pcm(p), 48000)).unwrap())
        } else { None };
        // Interleave: follow `order`, then flush the rest.
        let mut next = vec![0usize; tracks.len()];
        let mut pcm_chunks = Vec::new();
        let emit = |w: &mut Mp4Writer<Cursor<Vec<u8>>>, t: usize, next: &mut Vec<usize>| {
            let i = next[t];
            let s = &tracks[t].1[i];
            let d = payload(t, i, s.size);
            w.write_sample(t, WriteSample { data: &d, duration: s.duration, composition_offset: s.cto, is_sync: s.sync }).unwrap();
            next[t] += 1;
        };
        for (step, &o) in order.iter().enumerate() {
            if let Some(p) = pcm_track && step % 5 == 0 {
                let d = payload(9, step, 6 * (1 + step % 7));
                w.write_sample(p, WriteSample { data: &d, duration: 0, composition_offset: 0, is_sync: true }).unwrap();
                pcm_chunks.push(d);
            }
            let t = o % tracks.len();
            if next[t] < tracks[t].1.len() {
                emit(&mut w, t, &mut next);
            }
        }
        for t in 0..tracks.len() {
            while next[t] < tracks[t].1.len() {
                emit(&mut w, t, &mut next);
            }
        }
        let out = if fast { w.finish_faststart() } else { w.finish() }.unwrap().into_inner();
        let f = open(out.as_slice()).unwrap();
        prop_assert_eq!(f.is_quicktime, mov);
        prop_assert_eq!(f.tracks.len(), tracks.len() + pcm_track.is_some() as usize);
        for (k, (kind, samples)) in tracks.iter().enumerate() {
            let t = &f.tracks[k];
            prop_assert_eq!(t.codec(), Some(&entry(*kind).codec));
            prop_assert_eq!(t.samples.len(), samples.len());
            let mut dts = 0i64;
            for (i, (s, r)) in samples.iter().zip(&t.samples).enumerate() {
                prop_assert_eq!(r.size as usize, s.size);
                prop_assert_eq!(r.duration, s.duration);
                prop_assert_eq!(r.dts, dts);
                prop_assert_eq!(r.pts, dts + s.cto as i64);
                prop_assert_eq!(r.is_sync, s.sync);
                prop_assert_eq!(f.read_sample(out.as_slice(), k, i).unwrap(), payload(k, i, s.size));
                dts += s.duration as i64;
            }
            prop_assert_eq!(t.duration, dts as u64);
            match start {
                Some(st) if !samples.is_empty() || st == 0 => prop_assert_eq!(t.edit_offset, -st),
                _ => {}
            }
        }
        if let Some(p) = pcm_track {
            let t = &f.tracks[p];
            let got: Vec<u8> = (0..t.samples.len()).flat_map(|i| f.read_sample(out.as_slice(), p, i).unwrap()).collect();
            prop_assert_eq!(got, pcm_chunks.concat());
            let frames: u64 = t.samples.iter().map(|s| s.duration as u64).sum();
            prop_assert_eq!(frames, pcm_chunks.iter().map(|c| c.len() as u64 / 6).sum::<u64>());
        }
    }

    #[test]
    fn fragmented_roundtrip(
        samples in prop::collection::vec(sample_strategy(), 1..60),
        cuts in prop::collection::vec(any::<bool>(), 60),
    ) {
        let mut w = FragmentedWriter::new(Vec::new(), WriterOptions::new(Brand::Mp4));
        let v = w.add_track(TrackConfig::new(entry(0), 90000)).unwrap();
        let a = w.add_track(TrackConfig::new(entry(2), 48000)).unwrap();
        for (i, s) in samples.iter().enumerate() {
            w.write_sample(v, WriteSample { data: &payload(0, i, s.size), duration: s.duration, composition_offset: s.cto, is_sync: s.sync }).unwrap();
            w.write_sample(a, WriteSample { data: &payload(1, i, s.size / 2), duration: 1024, composition_offset: 0, is_sync: true }).unwrap();
            if cuts[i] { w.flush_fragment().unwrap(); }
        }
        let out = w.finish().unwrap();
        let f = open(out.as_slice()).unwrap();
        prop_assert!(f.fragmented);
        let mut dts = 0i64;
        for (i, s) in samples.iter().enumerate() {
            let r = f.tracks[0].samples[i];
            prop_assert_eq!((r.size as usize, r.dts, r.pts, r.is_sync), (s.size, dts, dts + s.cto as i64, s.sync));
            prop_assert_eq!(f.read_sample(out.as_slice(), 0, i).unwrap(), payload(0, i, s.size));
            prop_assert_eq!(f.read_sample(out.as_slice(), 1, i).unwrap(), payload(1, i, s.size / 2));
            prop_assert_eq!(f.tracks[1].samples[i].dts, 1024 * i as i64);
            dts += s.duration as i64;
        }
    }
}

/// An output that keeps only writes under 1 MiB and reads everything else as zeros, so tests can
/// write files past 4 GiB from a reused zero buffer.
#[derive(Default)]
struct Sparse {
    pos: u64,
    len: u64,
    kept: BTreeMap<u64, Vec<u8>>,
}

impl Write for Sparse {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let end = self.pos + b.len() as u64;
        self.kept.retain(|&at, _| at < self.pos || at >= end);
        if b.len() < 1 << 20 {
            self.kept.insert(self.pos, b.to_vec());
        }
        self.pos += b.len() as u64;
        self.len = self.len.max(self.pos);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Seek for Sparse {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.pos = match to {
            SeekFrom::Start(p) => p,
            SeekFrom::End(d) => self.len.checked_add_signed(d).unwrap(),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d).unwrap(),
        };
        Ok(self.pos)
    }
}

impl ByteSource for Sparse {
    fn len(&self) -> u64 {
        self.len
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        buf.fill(0);
        let end = offset + buf.len() as u64;
        for (&at, data) in &self.kept {
            let (lo, hi) = (at.max(offset), (at + data.len() as u64).min(end));
            if lo < hi {
                buf[(lo - offset) as usize..(hi - offset) as usize].copy_from_slice(&data[(lo - at) as usize..(hi - at) as usize]);
            }
        }
        Ok(())
    }
}

const MIB: usize = 1 << 20;

#[test]
fn writer_uses_co64_and_largesize_mdat_past_4_gib() {
    let zeros = vec![0u8; MIB];
    let mut w = Mp4Writer::new(Sparse::default(), WriterOptions::new(Brand::Mp4)).unwrap();
    let t = w.add_track(TrackConfig::new(entry(3), 30)).unwrap();
    let n = 4 * 1024 + 1;
    for _ in 0..n {
        w.write_sample(t, WriteSample { data: &zeros, duration: 1, composition_offset: 0, is_sync: true }).unwrap();
    }
    w.write_sample(t, WriteSample { data: b"abc", duration: 1, composition_offset: 0, is_sync: true }).unwrap();
    let out = w.finish().unwrap();
    let f = open(&out).unwrap();
    let s = &f.tracks[0].samples;
    assert_eq!(s.len(), n + 1);
    assert!(s[n].offset > u64::from(u32::MAX));
    assert_eq!(f.read_sample(&out, 0, n).unwrap(), b"abc");
}

/// A one-track file written with options spelled out field by field, as code outside the crate may:
/// a new public field in [`WriterOptions`] stops this from compiling.
fn small_file() -> Vec<u8> {
    let opts = WriterOptions { brand: Brand::Mp4, movie_timescale: 1000, metadata: Vec::new(), chapters: Vec::new(), compatible_brands: Vec::new() };
    let mut w = Mp4Writer::new(Cursor::new(Vec::new()), opts).unwrap();
    let t = w.add_track(TrackConfig::new(entry(0), 12800)).unwrap();
    w.write_sample(t, WriteSample { data: &[1; 8], duration: 512, composition_offset: 0, is_sync: true }).unwrap();
    w.finish().unwrap().into_inner()
}

/// Like [`WriterOptions`], an [`Mp4File`] can be built field by field outside the crate.
#[test]
fn a_demuxed_file_can_be_built_field_by_field() {
    let f = open(small_file()).unwrap();
    let built = Mp4File {
        major_brand: f.major_brand,
        minor_version: f.minor_version,
        compatible_brands: f.compatible_brands.clone(),
        is_quicktime: f.is_quicktime,
        timescale: f.timescale,
        duration: f.duration,
        tracks: f.tracks.clone(),
        metadata: f.metadata.clone(),
        fragmented: f.fragmented,
        moov_offset: f.moov_offset,
        fragment_count: f.fragment_count,
        chpl_chapters: f.chpl_chapters.clone(),
    };
    assert_eq!(built, f);
}

/// The movie, each track and its media have a creation time. A track, found by its ID, reports its
/// media's (`mdhd`), and its own (`tkhd`) when the media's is 0 or there is no `mdhd`, in 32-bit and
/// 64-bit headers.
#[test]
fn a_track_reports_its_media_creation_time_else_its_own() {
    let find = |file: &[u8], kind: &[u8; 4], nth: usize| {
        let mut found = file.windows(4).enumerate().filter(|(_, w)| w == kind).map(|(at, _)| at);
        found.nth(nth).unwrap()
    };
    for (version, high) in [(0, 0), (1, u64::from(u32::MAX) + 1)] {
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
        w.set_creation_time(Some(high + 1));
        for kind in [0, 3] {
            let t = w.add_track(TrackConfig::new(entry(kind), 12800)).unwrap();
            w.write_sample(t, WriteSample { data: &[1; 8], duration: 512, composition_offset: 0, is_sync: true }).unwrap();
        }
        let written = w.finish().unwrap().into_inner();
        for (tkhd, mdhd, expected) in [(200, 300, 300), (300, 200, 200), (200, 0, 200), (0, 300, 300), (0, 0, 0)] {
            // the file leaves 0 for unknown
            let stored = |time: u64| if time == 0 { 0 } else { high + time };
            let mut file = written.clone();
            for (kind, nth, time) in [(b"mvhd", 0, 100), (b"tkhd", 0, 400), (b"mdhd", 0, 500), (b"tkhd", 1, tkhd), (b"mdhd", 1, mdhd)] {
                let at = find(&file, kind, nth) + 4;
                assert_eq!(file[at], version);
                // the creation and the modification time follow the version and flags
                let time: &[u8] = if version == 1 { &stored(time).to_be_bytes() } else { &(stored(time) as u32).to_be_bytes() };
                file[at + 4..][..2 * time.len()].copy_from_slice(&time.repeat(2));
            }
            let f = open(file.as_slice()).unwrap();
            let [first, second] = f.tracks.as_slice() else { panic!("two tracks") };
            assert_eq!((second.timescale, second.duration), (12800, 512));
            let read = |id: u32| f.read_track_creation_time(&file, id).unwrap();
            assert_eq!(f.read_creation_time(&file).unwrap(), Some(high + 100));
            assert_eq!(read(first.id), Some(high + 500));
            let expected = Some(stored(expected)).filter(|&time| time != 0);
            assert_eq!(read(second.id), expected, "version {version}, tkhd {tkhd}, mdhd {mdhd}");
            assert_eq!(read(first.id + second.id), None, "no track has this ID");

            let at = find(&file, b"mdhd", 1);
            file[at..at + 4].copy_from_slice(b"free");
            let f = open(file.as_slice()).unwrap();
            let own = Some(stored(tkhd)).filter(|&time| time != 0);
            assert_eq!(f.read_track_creation_time(&file, f.tracks[1].id).unwrap(), own, "version {version}, tkhd {tkhd}, no mdhd");
        }
    }
}

/// A track title (`trak/udta/name`, as ffmpeg/OBS write stream titles) round-trips
/// alongside — not instead of — the `hdlr` handler name, which stays the stock default.
#[test]
fn track_title_round_trips_beside_the_handler_name() {
    let pcm = |name: Option<&str>| {
        let mut cfg = TrackConfig::new(
            SampleEntry::pcm(PcmConfig { bits: 16, float: false, big_endian: false, signed: true, channels: 1, sample_rate: 48000.0 }),
            48000,
        );
        cfg.name = name.map(str::to_string);
        cfg
    };
    for brand in [Brand::Mp4, Brand::Mov] {
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(brand)).unwrap();
        let a = w.add_track(pcm(Some("Game"))).unwrap();
        let b = w.add_track(pcm(None)).unwrap();
        for t in [a, b] {
            w.write_sample(t, WriteSample { data: &[0u8; 96], duration: 0, composition_offset: 0, is_sync: true }).unwrap();
        }
        let out = w.finish().unwrap().into_inner();
        let f = open(out.as_slice()).unwrap();
        assert_eq!(f.tracks[a].name.as_deref(), Some("Game"), "{brand:?}");
        assert_eq!(f.tracks[a].handler_name, "SoundHandler", "{brand:?}");
        assert_eq!(f.tracks[b].name, None, "{brand:?}");
        assert_eq!(f.tracks[b].handler_name, "SoundHandler", "{brand:?}");
    }
}

/// A title far past the length at which its first two bytes could be mistaken for a
/// length prefix reads back as its (char-boundary) truncation, never as a slice of itself.
#[test]
fn a_long_track_title_round_trips_truncated_not_misread() {
    let pcm = |name: &str| {
        let mut cfg = TrackConfig::new(
            SampleEntry::pcm(PcmConfig { bits: 16, float: false, big_endian: false, signed: true, channels: 1, sample_rate: 48000.0 }),
            48000,
        );
        cfg.name = Some(name.to_string());
        cfg
    };
    for (name, expected) in [
        ("AA".repeat(9000), "A".repeat(255)),
        ("é".repeat(200), "é".repeat(127)),
        (format!("{}{}", "\0\n".repeat(100), "é".repeat(200)), "é".repeat(127)),
    ] {
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
        let a = w.add_track(pcm(&name)).unwrap();
        w.write_sample(a, WriteSample { data: &[0u8; 96], duration: 0, composition_offset: 0, is_sync: true }).unwrap();
        let out = w.finish().unwrap().into_inner();
        let f = open(out.as_slice()).unwrap();
        assert_eq!(f.tracks[a].name.as_deref(), Some(expected.as_str()));
    }
}

/// Inspect the actual atom layout. Our reader accepts both direct and wave-wrapped esds.
fn aac_description(brand: Brand, asc: &[u8], channels: u32, rate: u32) -> Vec<u8> {
    aac_entry_bytes(brand, SampleEntry::aac(asc.to_vec(), channels, rate), rate, asc)
}

fn aac_entry_bytes(brand: Brand, entry: SampleEntry, rate: u32, asc: &[u8]) -> Vec<u8> {
    let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(brand)).unwrap();
    let id = w.add_track(TrackConfig::new(entry, rate)).unwrap();
    for data in [&[1, 2, 3][..], &[4, 5]] {
        w.write_sample(id, WriteSample { data, duration: 1024, composition_offset: 0, is_sync: true }).unwrap();
    }
    let bytes = w.finish().unwrap().into_inner();
    let file = open(bytes.as_slice()).unwrap();
    let track = &file.tracks[0];
    assert_eq!(track.samples[1].dts, 1024);
    assert_eq!(file.read_sample(bytes.as_slice(), 0, 1).unwrap(), [4, 5]);
    let CodecConfig::Aac(config) = &track.entries[0].codec else { panic!("missing AAC") };
    assert_eq!(config.asc, asc);
    let start = bytes.windows(4).position(|b| b == b"stsd").unwrap() + 12;
    let size = u32::from_be_bytes(bytes[start..start + 4].try_into().unwrap()) as usize;
    bytes[start..start + size].to_vec()
}

#[test]
fn quicktime_aac_wraps_the_mp4_descriptor_in_wave() {
    let mp4 = aac_description(Brand::Mp4, &[0x11, 0x90], 2, 48000);
    assert_eq!(&mp4[4..8], b"mp4a");
    assert_eq!(&mp4[16..24], &[0; 8]);
    assert_eq!(&mp4[24..36], &[0, 2, 0, 16, 0, 0, 0, 0, 0xbb, 0x80, 0, 0]);
    assert_eq!(&mp4[40..44], b"esds");
    let mov = aac_description(Brand::Mov, &[0x11, 0x90], 2, 48000);
    assert_eq!(&mov[16..18], &1u16.to_be_bytes());
    assert_eq!(&mov[24..36], &[0, 2, 0, 16, 0xff, 0xfe, 0, 0, 0xbb, 0x80, 0, 0]);
    assert_eq!(&mov[36..52], &[0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2]);
    assert_eq!(&mov[52..56], &((mov.len() - 52) as u32).to_be_bytes());
    assert_eq!(&mov[56..84], b"wave\0\0\0\x0cfrmamp4a\0\0\0\x0cmp4a\0\0\0\0");
    assert_eq!(&mov[84..mov.len() - 8], &mp4[36..]);
    assert_eq!(&mov[mov.len() - 8..], &[0, 0, 0, 8, 0, 0, 0, 0]);
}

#[test]
fn quicktime_aac_high_rate_and_surround_use_extended_sound_fields() {
    for (asc, channels, rate) in [([0x10, 0x10], 2u32, 96000), ([0x11, 0xb0], 6, 48000)] {
        let mov = aac_description(Brand::Mov, &asc, channels, rate);
        assert_eq!(&mov[16..18], &2u16.to_be_bytes());
        assert_eq!(&mov[28..30], &(-2i16).to_be_bytes());
        assert_eq!(&mov[40..48], &f64::from(rate).to_be_bytes());
        assert_eq!(&mov[48..52], &channels.to_be_bytes());
        assert_eq!(&mov[56..68], &[0; 12]);
        assert_eq!(&mov[68..72], &1024u32.to_be_bytes());
        assert_eq!(&mov[76..80], b"wave");
    }
}

#[test]
fn quicktime_aac_keeps_short_frames_and_recovers_high_rates_from_iso_entries() {
    let short = aac_description(Brand::Mov, &[0x11, 0x94], 2, 48000);
    assert_eq!(&short[36..40], &960u32.to_be_bytes());
    let asc = [0x10, 0x30]; // AAC-LC, 96 kHz, six channels
    let entry = SampleEntry::aac(asc.to_vec(), 2, 0);
    let mov = aac_entry_bytes(Brand::Mov, entry, 96000, &asc);
    assert_eq!(&mov[40..48], &96000f64.to_be_bytes());
    assert_eq!(&mov[48..52], &6u32.to_be_bytes());
}
