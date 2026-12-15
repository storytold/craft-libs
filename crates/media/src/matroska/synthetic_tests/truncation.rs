//! Truncated (unfinalized) Matroska recovery: a file cut anywhere — inside the EBML header, the
//! tracks, a Cluster or a SimpleBlock — must open cleanly once its header and tracks are whole,
//! and yield exactly the blocks that fit entirely before the cut, byte-identical to the full
//! file's. No Cues and no `Info/Duration` are written, and the Segment and both Clusters carry
//! unknown sizes, as a live capture that was never finalized does.

use super::*;
use crate::matroska::TrackKind;
use crate::matroska::mux::{LacingMode, MkvWriter, MuxOptions, TrackSpec};
use std::io::Cursor;

/// The hand-built file's blocks, in file order: (track number, payload seed). The first
/// cluster holds the first three blocks, the second the rest.
const BLOCKS: [(u8, u8); 5] = [(1, 0xC1), (2, 0xC2), (1, 0xC3), (1, 0xC4), (2, 0xC5)];

struct HandBuilt {
    bytes: Vec<u8>,
    /// Offset just past the EBML header element.
    ebml_end: usize,
    /// Offset just past the Tracks element.
    tracks_end: usize,
    /// Offset just past each block element, in file order.
    block_ends: Vec<usize>,
}

fn payload(seed: u8, n: usize) -> Vec<u8> {
    (0..n).map(|i| seed.wrapping_add(i as u8)).collect()
}

/// Unknown-size Segment and Clusters, no Duration, no Cues: the shape of a recording that was
/// cut off before it could be finalized.
fn hand_built() -> HandBuilt {
    let mut f = Vec::new();
    let mut h = Vec::new();
    el_str(&mut h, DOC_TYPE, "matroska");
    el_uint(&mut h, DOC_TYPE_VERSION, 4);
    el_uint(&mut h, DOC_TYPE_READ_VERSION, 2);
    el(&mut f, EBML, &h);
    let ebml_end = f.len();
    write_id(&mut f, SEGMENT);
    write_unknown_size(&mut f, 8);
    let mut info = Vec::new();
    el_uint(&mut info, TIMESTAMP_SCALE, 1_000_000);
    el(&mut f, INFO, &info);
    let mut tr = Vec::new();
    for (number, kind, codec) in [(1u64, 1u64, "V_VP9"), (2, 2, "A_OPUS")] {
        let mut v = Vec::new();
        el_uint(&mut v, TRACK_NUMBER, number);
        el_uint(&mut v, TRACK_UID, number);
        el_uint(&mut v, TRACK_TYPE, kind);
        el_str(&mut v, CODEC_ID, codec);
        el(&mut tr, TRACK_ENTRY, &v);
    }
    el(&mut f, TRACKS, &tr);
    let tracks_end = f.len();
    let mut block_ends = Vec::new();
    for (cluster, ts) in [(0, 1000u64), (1, 2000)] {
        write_id(&mut f, CLUSTER);
        write_unknown_size(&mut f, 8);
        el_uint(&mut f, TIMESTAMP, ts);
        let blocks: &[(u8, u8)] = if cluster == 0 { &BLOCKS[..3] } else { &BLOCKS[3..] };
        for &(track, seed) in blocks {
            let rel = if seed == 0xC1 {
                0
            } else if seed == 0xC3 {
                40
            } else {
                0
            };
            let flags = if track == 1 { 0x80 } else { 0 };
            el(&mut f, SIMPLE_BLOCK, &block(track, rel, flags, &payload(seed, 17)));
            block_ends.push(f.len());
        }
    }
    HandBuilt { bytes: f, ebml_end, tracks_end, block_ends }
}

fn full_payloads() -> Vec<Vec<u8>> {
    BLOCKS.iter().map(|&(_, seed)| payload(seed, 17)).collect()
}

/// Every readable packet of `demuxer`, stopping at the first error; also whether iteration
/// ended cleanly (`None`) rather than with an error.
fn packets_of(demuxer: &mut Demuxer<&[u8]>) -> Vec<Packet> {
    let mut got = Vec::new();
    loop {
        match demuxer.next_packet() {
            Ok(Some(p)) => got.push(p),
            Ok(None) | Err(_) => return got,
        }
    }
}

#[test]
fn truncated_unknown_size_file_recovers_every_complete_block() {
    let built = hand_built();
    let bytes = &built.bytes;
    let payloads = full_payloads();
    let full = open_with(&bytes[..], &OpenOptions::default()).unwrap();
    assert!(full.warnings.is_empty(), "{:?}", full.warnings);
    assert_eq!(full.tracks.len(), 2);
    assert!(full.cues.is_empty() && full.info.duration.is_none(), "the fixture has neither Cues nor Duration");

    let mut prev: Vec<usize> = vec![0, 0];
    for cut in 0..=bytes.len() {
        let slice = &bytes[..cut];
        let whole = built.block_ends.iter().filter(|&&end| end <= cut).count();
        if cut <= built.ebml_end {
            // no complete EBML header plus Segment yet: a clean error, never a partial open
            assert!(open_with(slice, &OpenOptions::default()).is_err(), "cut {cut} inside the EBML header");
            continue;
        }
        let Ok(file) = open_with(slice, &OpenOptions::default()) else {
            // cut inside Info/Tracks: a clean error is fine, but a file that opens must hold no samples yet
            assert!(cut < built.tracks_end, "cut {cut} past the tracks fails to open");
            continue;
        };
        if cut < built.tracks_end {
            assert!(file.tracks.iter().all(|t| t.samples.is_empty()), "cut {cut} inside the tracks indexed samples");
            continue;
        }
        assert_eq!(file.tracks.len(), 2, "cut {cut}");
        // exactly the blocks that fit entirely before the cut, per track
        for (ti, t) in file.tracks.iter().enumerate() {
            let want: Vec<&Vec<u8>> = BLOCKS
                .iter()
                .enumerate()
                .filter(|&(i, &(track, _))| track as usize == ti + 1 && built.block_ends[i] <= cut)
                .map(|(i, _)| &payloads[i])
                .collect();
            assert_eq!(t.samples.len(), want.len(), "cut {cut} track {ti}");
            assert!(t.samples.len() >= prev[ti], "cut {cut} track {ti} went backwards");
            prev[ti] = t.samples.len();
            for (si, (s, want)) in t.samples.iter().zip(want).enumerate() {
                assert!(s.offset + u64::from(s.size) <= cut as u64, "cut {cut} track {ti} sample {si} reaches past the cut");
                let data = file.read_sample(slice, ti, si).unwrap();
                assert_eq!(&data, want, "cut {cut} track {ti} sample {si}");
            }
        }
        // the streaming demuxer, indexed and not, yields the same whole blocks in file order
        let want: Vec<&Vec<u8>> = payloads[..whole].iter().collect();
        let mut indexed = Demuxer::from_slice(slice).unwrap();
        let got: Vec<Vec<u8>> = packets_of(&mut indexed).iter().map(|p| p.data.clone()).collect();
        assert_eq!(got.len(), want.len(), "indexed demuxer at cut {cut}");
        for (g, w) in got.iter().zip(&want) {
            assert_eq!(g, *w, "indexed demuxer at cut {cut}");
        }
        let mut streaming = Demuxer::with_options(slice, OpenOptions { index: false, verify_crc: false, index_limit: None }).unwrap();
        let got: Vec<Vec<u8>> = packets_of(&mut streaming).iter().map(|p| p.data.clone()).collect();
        assert_eq!(got.len(), want.len(), "streaming demuxer at cut {cut}");
        for (g, w) in got.iter().zip(&want) {
            assert_eq!(g, *w, "streaming demuxer at cut {cut}");
        }
    }
}

/// A finalized file (known sizes, Cues, Duration, lacing) cut anywhere: after the first cut
/// that opens, every later cut opens too and yields a prefix of the full file's frames —
/// exactly the frames of the SimpleBlocks lying wholly before the cut (a laced block's
/// frames count together, only once the block is complete), in the index and both demux
/// modes, so under-recovery cannot hide behind a merely non-decreasing count.
#[test]
fn truncated_muxed_file_recovers_a_prefix_of_its_frames() {
    let mut v = TrackSpec::new(TrackKind::Video, "V_VP9");
    v.video_size = Some((16, 16));
    v.default_duration_ns = Some(40_000_000);
    let mut a = TrackSpec::new(TrackKind::Audio, "A_OPUS");
    a.audio = Some((48000.0, 2, None));
    a.default_duration_ns = Some(20_000_000);
    let opts = MuxOptions { lacing: LacingMode::Xiph, cluster_duration_ns: 100_000_000, ..Default::default() };
    let mut m = MkvWriter::new(Cursor::new(Vec::new()), vec![v, a], opts).unwrap();
    for i in 0..10i64 {
        m.write_frame(0, i * 40_000_000, i % 3 == 0, &vec![0xA0 + i as u8; 40 + 3 * i as usize], None).unwrap();
        for k in 0..2 {
            m.write_frame(1, (i * 40 + k * 20) * 1_000_000, true, &[0xB0 + (2 * i + k) as u8; 30], None).unwrap();
        }
    }
    let bytes = m.finish().unwrap().into_inner();
    let full = open_with(&bytes[..], &OpenOptions::default()).unwrap();
    assert!(full.warnings.is_empty(), "{:?}", full.warnings);
    let full_samples: Vec<Vec<Vec<u8>>> = full
        .tracks
        .iter()
        .enumerate()
        .map(|(ti, t)| (0..t.samples.len()).map(|si| full.read_sample(&bytes[..], ti, si).unwrap()).collect())
        .collect();
    let full_packets: Vec<Packet> = Demuxer::from_slice(&bytes).unwrap().map(|p| p.unwrap()).collect();
    assert!(!full_packets.is_empty());

    // Complete-block checkpoints derived from the full file's samples: the frames of one
    // (possibly laced) SimpleBlock lie back to back, so a new block starts wherever a
    // sample does not begin where its predecessor ended. A block's frames count only once
    // the cut reaches the block's end — the end of its last frame — so each checkpoint is
    // (block end, cumulative frame count through that block) for its track.
    let checkpoints: Vec<Vec<(u64, usize)>> = full
        .tracks
        .iter()
        .map(|t| {
            let mut ends: Vec<(u64, usize)> = Vec::new();
            let (mut total, mut in_block, mut block_end, mut prev_end) = (0usize, 0usize, 0u64, None::<u64>);
            for s in &t.samples {
                let end = s.offset + u64::from(s.size);
                if prev_end.is_some_and(|pe| pe != s.offset) {
                    total += in_block;
                    ends.push((block_end, total));
                    in_block = 0;
                }
                in_block += 1;
                block_end = end;
                prev_end = Some(end);
            }
            if in_block > 0 {
                total += in_block;
                ends.push((block_end, total));
            }
            ends
        })
        .collect();
    let expected_at = |cut: usize| -> Vec<usize> {
        checkpoints.iter().map(|ends| ends.iter().take_while(|&&(end, _)| end <= cut as u64).last().map_or(0, |&(_, n)| n)).collect()
    };
    assert_eq!(expected_at(bytes.len()), full.tracks.iter().map(|t| t.samples.len()).collect::<Vec<_>>());
    assert_eq!(full_packets.len(), full.tracks.iter().map(|t| t.samples.len()).sum::<usize>());

    let mut opened = false;
    let (mut prev_samples, mut prev_packets, mut prev_stream) = (0usize, 0usize, 0usize);
    for cut in 0..=bytes.len() {
        let slice = &bytes[..cut];
        match open_with(slice, &OpenOptions::default()) {
            Ok(file) => {
                opened = true;
                // a cut inside Tracks may open with the entries read so far (and no samples)
                assert!(file.tracks.len() <= 2, "cut {cut}");
                let n: usize = file.tracks.iter().map(|t| t.samples.len()).sum();
                assert!(n >= prev_samples, "sample count went backwards at cut {cut}");
                prev_samples = n;
                for (ti, t) in file.tracks.iter().enumerate() {
                    assert_eq!(t.samples.len(), expected_at(cut)[ti], "indexed samples at cut {cut} track {ti}");
                    for si in 0..t.samples.len() {
                        let s = &t.samples[si];
                        assert!(s.offset as usize + s.size as usize <= cut, "cut {cut} sample reaches past the cut");
                        assert_eq!(file.read_sample(slice, ti, si).unwrap(), full_samples[ti][si], "cut {cut} track {ti} sample {si}");
                    }
                }
            }
            Err(_) => assert!(!opened, "cut {cut} fails to open after an earlier cut opened"),
        }
        for (prev, indexed) in [(&mut prev_packets, true), (&mut prev_stream, false)] {
            let opened = if indexed {
                Demuxer::from_slice(slice)
            } else {
                Demuxer::with_options(slice, OpenOptions { index: false, verify_crc: false, index_limit: None })
            };
            let Ok(mut demuxer) = opened else { continue };
            let got = packets_of(&mut demuxer);
            assert_eq!(got.len(), expected_at(cut).iter().sum::<usize>(), "packets at cut {cut} (indexed={indexed})");
            assert!(got.len() >= *prev, "packet count went backwards at cut {cut}");
            *prev = got.len();
            for (i, p) in got.iter().enumerate() {
                let fp = &full_packets[i];
                assert_eq!((p.track, p.pts, &p.data), (fp.track, fp.pts, &fp.data), "packet {i} at cut {cut}");
            }
        }
    }
    assert!(opened);
}

/// Deterministic mutations of a truncated-shape file: opening, indexing and reading whatever
/// survived must never panic, and every indexed sample must lie inside the bytes that remain.
#[test]
fn mutated_hand_built_file_never_panics_and_keeps_samples_in_bounds() {
    let base = hand_built().bytes;
    let mut x = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for _ in 0..300 {
        let mut d = base.clone();
        for _ in 0..1 + next() % 6 {
            let at = (next() as usize) % d.len();
            d[at] = next() as u8;
        }
        let cut = (next() as usize) % (d.len() + 1);
        let slice = &d[..cut];
        if let Ok(file) = open_with(slice, &OpenOptions::default()) {
            for (ti, t) in file.tracks.iter().enumerate() {
                for (si, s) in t.samples.iter().enumerate() {
                    assert!(s.offset + u64::from(s.size) <= cut as u64, "sample past the slice");
                    let _ = file.read_sample(slice, ti, si);
                }
            }
        }
        if let Ok(mut demuxer) = Demuxer::with_options(slice, OpenOptions { index: false, verify_crc: false, index_limit: None }) {
            // bounded: at most whole-file blocks plus slack
            for _ in 0..64 {
                match demuxer.next_packet() {
                    Ok(Some(_)) => {}
                    _ => break,
                }
            }
        }
    }
}
