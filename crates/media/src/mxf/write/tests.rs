//! Writer tests: files read back with our own demuxer; truncation and mutation never panic.

use std::io::Cursor;

use super::*;
use crate::mxf::{Codec, OperationalPattern, PartitionKind, TrackKind, Wrapping, open};

fn prores_like(i: usize) -> Vec<u8> {
    let mut v = vec![0, 0, 0, 40];
    v.extend_from_slice(b"icpf");
    v.extend(std::iter::repeat_n(i as u8, 32 + i * 3));
    v
}

fn vc3_like(i: usize) -> Vec<u8> {
    let mut v = vec![0x00, 0x00, 0x02, 0x80, 0x01];
    v.extend(std::iter::repeat_n(i as u8 ^ 0x5A, 500 + 7 * i));
    v
}

/// 16-bit stereo PCM: frame k = (k, -k).
fn pcm16(start: usize, n: usize) -> Vec<u8> {
    let mut v = Vec::new();
    for k in start..start + n {
        let s = (k % 30000) as i16;
        v.extend_from_slice(&s.to_le_bytes());
        v.extend_from_slice(&(-s).to_le_bytes());
    }
    v
}

/// 24-bit mono PCM: frame k = 1000 * k (wrapping inside the 24-bit range).
fn pcm24(start: usize, n: usize) -> Vec<u8> {
    let mut v = Vec::new();
    for k in start..start + n {
        let s = ((k as i64 * 1000) % 8_000_000) as i32 - 4_000_000;
        v.extend_from_slice(&s.to_le_bytes()[..3]);
    }
    v
}

fn op1a_config(rate: Rational, coding: PictureCoding) -> WriterConfig {
    let mut cfg = WriterConfig::new(Pattern::Op1a, rate, PackageIds::from_seed("test", "Test Clip"));
    cfg.picture = Some(PictureDesc::new(coding, 64, 36));
    cfg.sound = vec![SoundDesc { sample_rate: 48_000, channels: 2, bits: 16 }, SoundDesc { sample_rate: 48_000, channels: 1, bits: 24 }];
    cfg.timecode = Some(StartTimecode { frames: 90_000, rate, drop_frame: false });
    cfg
}

#[test]
fn op1a_rejects_an_unbounded_pcm_edit_unit_before_padding() {
    let mut cfg = WriterConfig::new(Pattern::Op1a, Rational::new(1, 36_000), PackageIds::from_seed("low-rate", "Low Rate"));
    cfg.picture = Some(PictureDesc::new(PictureCoding::ProRes { profile: 3 }, 64, 36));
    cfg.sound = vec![SoundDesc { sample_rate: 48_000, channels: 2, bits: 16 }];
    let err = MxfWriter::new(Cursor::new(Vec::new()), cfg).err().unwrap();
    assert!(err.to_string().contains("PCM edit unit"));
}

/// 10 ProRes-like pictures at 25 fps with stereo 16-bit and mono 24-bit sound pushed in uneven chunks.
fn build_op1a() -> Vec<u8> {
    let cfg = op1a_config(Rational::new(25, 1), PictureCoding::ProRes { profile: 3 });
    let mut w = MxfWriter::new(Cursor::new(Vec::new()), cfg).unwrap();
    let total = 10 * 1920;
    let (mut a, mut b) = (0, 0);
    for i in 0..10 {
        // sound before and after the picture, in chunks unrelated to the edit units
        let n = 1500.min(total - a);
        w.push_sound(0, &pcm16(a, n)).unwrap();
        a += n;
        w.push_picture(&prores_like(i), FrameInfo::intra()).unwrap();
        let m = 2500.min(total - b);
        w.push_sound(1, &pcm24(b, m)).unwrap();
        b += m;
    }
    w.push_sound(0, &pcm16(a, total - a)).unwrap();
    assert_eq!(w.edit_units(), 10);
    w.finish().unwrap().into_inner()
}

/// The OP1a file's partitions, names, timecode and operational pattern.
fn assert_op1a_metadata(m: &crate::mxf::MxfFile) {
    assert!(m.warnings.is_empty(), "{:?}", m.warnings);
    assert_eq!(m.operational_pattern, OperationalPattern::Generalized { item: 1, package: 1 });
    assert_eq!(m.material_package_name.as_deref(), Some("Test Clip"));
    assert_eq!((m.product_name.as_deref(), m.company_name.as_deref()), (Some("craft-media"), Some("craft-media")));
    let tc = m.timecode.unwrap();
    assert_eq!(tc.format(), "01:00:00:00");
    // header rewritten closed and complete; body and footer partitions; footer metadata used
    let kinds: Vec<(PartitionKind, u8)> = m.partitions.iter().map(|p| (p.kind, p.status)).collect();
    assert_eq!(kinds, vec![(PartitionKind::Header, 4), (PartitionKind::Body, 4), (PartitionKind::Footer, 4)]);
    assert!(m.partitions.iter().all(|p| p.footer_partition == m.partitions[2].offset));
}

/// The picture track's parameters and every frame's bytes.
fn assert_op1a_picture(m: &crate::mxf::MxfFile, f: &[u8]) {
    let v = m.track_of_kind(TrackKind::Picture).unwrap();
    let t = &m.tracks[v];
    assert_eq!(t.codec, Codec::ProRes { profile: Some(3) });
    assert_eq!(t.duration, Some(10));
    assert_eq!(t.edit_rate, Rational::new(25, 1));
    assert_eq!(t.wrapping, Wrapping::Frame);
    assert!(t.indexed || t.codec.intra_only());
    let p = t.picture.as_ref().unwrap();
    assert_eq!((p.frame_width(), p.frame_height(), p.component_depth), (64, 36, 10));
    assert_eq!(p.aspect_ratio, Rational::new(16, 9));
    for i in 0..10 {
        assert_eq!(m.read_sample(&f, v, i).unwrap(), prores_like(i));
    }
}

/// Both sound tracks' layout and samples.
fn assert_op1a_sound(m: &crate::mxf::MxfFile, f: &[u8]) {
    let sounds: Vec<usize> = (0..m.tracks.len()).filter(|&i| m.tracks[i].kind == TrackKind::Sound).collect();
    assert_eq!(sounds.len(), 2);
    let s0 = &m.tracks[sounds[0]];
    assert_eq!(s0.codec, Codec::Pcm);
    assert_eq!(s0.stored_sample_frames(), 10 * 1920);
    assert_eq!(s0.chunks.len(), 10);
    let pcm = m.read_pcm(&f, sounds[0], 1900, 100).unwrap();
    for k in 0..100 {
        assert_eq!(pcm[0][k], (1900 + k) as f32 / 32768.0);
        assert_eq!(pcm[1][k], -((1900 + k) as f32) / 32768.0);
    }
    let s1 = &m.tracks[sounds[1]];
    assert_eq!(s1.sound.as_ref().unwrap().bits, 24);
    let pcm = m.read_pcm(&f, sounds[1], 0, 10 * 1920).unwrap();
    for k in (0..10 * 1920).step_by(97) {
        let want = ((k as i64 * 1000) % 8_000_000) as i32 - 4_000_000;
        assert_eq!(pcm[0][k], want as f32 / 8_388_608.0, "sample {k}");
    }
}

/// The index has one entry per content package with two sound slices.
fn assert_op1a_index(m: &crate::mxf::MxfFile) {
    // index: one entry per content package, two sound slices
    let entries: usize = m.index_segments.iter().map(|s| s.entries.len()).sum();
    assert_eq!(entries, 10);
    assert_eq!(m.index_segments[0].slice_count, 2);
    assert_eq!(m.index_segments[0].delta_entries.len(), 3);
}

#[test]
fn op1a_reads_back() {
    let f = build_op1a();
    let m = open(&f).unwrap();
    assert_op1a_metadata(&m);
    assert_eq!(m.tracks.len(), 3);
    assert_op1a_picture(&m, &f);
    assert_op1a_sound(&m, &f);
    assert_op1a_index(&m);
}

#[test]
fn ntsc_sound_follows_the_edit_unit_pattern() {
    let rate = Rational::new(30000, 1001);
    let mut cfg = op1a_config(rate, PictureCoding::Vc3 { cid: 1274 });
    cfg.sound.truncate(1);
    cfg.timecode = Some(StartTimecode { frames: 107_892, rate, drop_frame: true });
    let mut w = MxfWriter::new(Cursor::new(Vec::new()), cfg).unwrap();
    let n = 12;
    let total = (n as u64 * 48_000 * 1001 / 30_000) as usize;
    w.push_sound(0, &pcm16(0, total)).unwrap();
    for i in 0..n {
        w.push_picture(&vc3_like(i), FrameInfo::intra()).unwrap();
    }
    let f = w.finish().unwrap().into_inner();
    let m = open(&f).unwrap();
    assert_eq!(m.timecode.unwrap().format(), "01:00:00;00");
    let a = m.track_of_kind(TrackKind::Sound).unwrap();
    let sizes: Vec<u64> = m.tracks[a].chunks.iter().map(|c| c.samples).collect();
    assert_eq!(sizes[..5], [1601, 1602, 1601, 1602, 1602]);
    assert_eq!(m.tracks[a].stored_sample_frames(), total as u64);
    let pcm = m.read_pcm(&f, a, 0, total).unwrap();
    assert!((0..total).all(|k| pcm[0][k] == (k % 30000) as f32 / 32768.0));
    let v = m.track_of_kind(TrackKind::Picture).unwrap();
    assert_eq!(m.tracks[v].codec, Codec::Vc3);
}

#[test]
fn long_gop_index_gives_presentation_order_and_key_frames() {
    let rate = Rational::new(25, 1);
    let mut cfg = op1a_config(rate, PictureCoding::Avc { profile_idc: 100, intra: false });
    cfg.sound.clear();
    let mut w = MxfWriter::new(Cursor::new(Vec::new()), cfg).unwrap();
    // stored I0 P3 B1 B2 P6 B4 B5 I7(IDR)
    let order =
        [(0, CodedKind::Intra, true), (3, CodedKind::Predicted, false), (1, CodedKind::Bidirectional, false), (2, CodedKind::Bidirectional, false)];
    let more =
        [(6, CodedKind::Predicted, false), (4, CodedKind::Bidirectional, false), (5, CodedKind::Bidirectional, false), (7, CodedKind::Intra, true)];
    for (i, (d, kind, key)) in order.iter().chain(more.iter()).enumerate() {
        let au = vec![0, 0, 0, 1, if *key { 0x65 } else { 0x41 }, i as u8];
        w.push_picture(&au, FrameInfo { key: *key, kind: *kind, display: Some(*d) }).unwrap();
    }
    let f = w.finish().unwrap().into_inner();
    let m = open(&f).unwrap();
    let t = &m.tracks[0];
    assert_eq!(t.codec, Codec::Avc { intra: false });
    assert!(t.temporal_offsets && t.indexed);
    let pts: Vec<i64> = t.samples.iter().map(|s| s.pts).collect();
    assert_eq!(pts, vec![0, 3, 1, 2, 6, 4, 5, 7]);
    let keys: Vec<bool> = t.samples.iter().map(|s| s.key).collect();
    assert_eq!(keys, vec![true, false, false, false, false, false, false, true]);
    let b: Vec<bool> = t.samples.iter().map(|s| s.b_picture).collect();
    assert_eq!(b, vec![false, false, true, true, false, true, true, false]);
    assert_eq!(t.sample_at(4), Some(5));
}

#[test]
fn op_atom_picture_is_clip_wrapped() {
    let mut cfg = WriterConfig::new(Pattern::OpAtom, Rational::new(24, 1), PackageIds::from_seed("atom-v", "Atom V"));
    cfg.picture = Some(PictureDesc::new(PictureCoding::Vc3 { cid: 1272 }, 64, 36));
    cfg.timecode = Some(StartTimecode { frames: 86_400, rate: Rational::new(24, 1), drop_frame: false });
    let mut w = MxfWriter::new(Cursor::new(Vec::new()), cfg).unwrap();
    for i in 0..9 {
        w.push_picture(&vc3_like(i), FrameInfo::intra()).unwrap();
    }
    assert!(w.push_sound(0, &[0, 0]).is_err());
    let f = w.finish().unwrap().into_inner();
    let m = open(&f).unwrap();
    assert!(m.warnings.is_empty(), "{:?}", m.warnings);
    assert_eq!(m.operational_pattern, OperationalPattern::Atom);
    assert_eq!(m.timecode.unwrap().format(), "01:00:00:00");
    let t = &m.tracks[0];
    assert_eq!(t.wrapping, Wrapping::Clip);
    assert_eq!(t.codec, Codec::Vc3);
    assert_eq!(t.samples.len(), 9);
    for i in 0..9 {
        assert_eq!(m.read_sample(&f, 0, i).unwrap(), vc3_like(i));
    }
}

#[test]
fn op_atom_pcm_helper() {
    let ids = PackageIds::from_seed("atom-a", "Atom A1");
    let samples: Vec<i32> = (0..4801).map(|k| (k * 7 % 65536) - 32768).collect();
    for rate in [None, Some(Rational::new(25, 1))] {
        let opts = OpAtomPcm { sample_rate: 48_000, bits: 16, channels: 1, edit_rate: rate, ids: ids.clone(), timecode: None };
        let f = write_opatom_pcm(&opts, &samples).unwrap();
        let m = open(&f).unwrap();
        assert_eq!(m.operational_pattern, OperationalPattern::Atom);
        let t = &m.tracks[0];
        assert_eq!(t.kind, TrackKind::Sound);
        assert_eq!(t.stored_sample_frames(), 4801);
        assert_eq!(t.duration, Some(if rate.is_some() { 3 } else { 4801 }));
        let pcm = m.read_pcm(&f, 0, 0, 4801).unwrap();
        assert!(samples.iter().zip(&pcm[0]).all(|(s, p)| *s as f32 / 32768.0 == *p));
    }
    // 24-bit stereo
    let opts = OpAtomPcm { sample_rate: 48_000, bits: 24, channels: 2, edit_rate: None, ids, timecode: None };
    let f = write_opatom_pcm(&opts, &[8_388_607, -8_388_608, 1, -1]).unwrap();
    let m = open(&f).unwrap();
    let pcm = m.read_pcm(&f, 0, 0, 2).unwrap();
    assert_eq!(pcm[0], vec![8_388_607.0 / 8_388_608.0, 1.0 / 8_388_608.0]);
    assert_eq!(pcm[1], vec![-1.0, -1.0 / 8_388_608.0]);
}

#[test]
fn package_ids_are_written() {
    let f = build_op1a();
    let ids = PackageIds::from_seed("test", "Test Clip");
    assert!(f.windows(32).any(|w| w == ids.material.0));
    assert!(f.windows(32).any(|w| w == ids.file.0));
    assert_ne!(ids.material, ids.file);
    assert_eq!(Umid::from_seed(b"x"), Umid::from_seed(b"x"));
    assert_ne!(Umid::from_seed(b"x"), Umid::from_seed(b"y"));
}

#[test]
fn long_files_split_the_index_into_segments() {
    let mut cfg = op1a_config(Rational::new(25, 1), PictureCoding::ProRes { profile: 4 });
    cfg.sound.clear();
    let mut w = MxfWriter::new(Cursor::new(Vec::new()), cfg).unwrap();
    for i in 0..12_000 {
        w.push_picture(&[0, 0, 0, 9, b'i', b'c', b'p', b'f', i as u8], FrameInfo::intra()).unwrap();
    }
    let f = w.finish().unwrap().into_inner();
    let m = open(&f).unwrap();
    assert!(m.index_segments.len() >= 2);
    assert_eq!(m.index_segments.iter().map(|s| s.entries.len()).sum::<usize>(), 12_000);
    assert_eq!(m.tracks[0].samples.len(), 12_000);
    assert_eq!(m.read_sample(&f, 0, 11_999).unwrap()[8], (11_999 % 256) as u8);
}

#[test]
fn an_edit_rate_above_the_sample_rate_is_rejected_for_every_pattern() {
    for pattern in [Pattern::Op1a, Pattern::OpAtom] {
        let mut cfg = WriterConfig::new(pattern, Rational::new(48_001, 1), PackageIds::from_seed("fast", "Fast"));
        cfg.sound = vec![SoundDesc { sample_rate: 48_000, channels: 1, bits: 16 }];
        let err = MxfWriter::new(Cursor::new(Vec::new()), cfg).err().unwrap();
        assert!(err.to_string().contains("above the sound sample rate"), "{err}");
    }
    // one sample per edit unit is the finest rate that stays valid
    let mut cfg = WriterConfig::new(Pattern::OpAtom, Rational::new(48_000, 1), PackageIds::from_seed("fine", "Fine"));
    cfg.sound = vec![SoundDesc { sample_rate: 48_000, channels: 1, bits: 16 }];
    assert!(MxfWriter::new(Cursor::new(Vec::new()), cfg).is_ok());
}

#[test]
fn rejects_bad_configs() {
    let ids = PackageIds::from_seed("x", "x");
    let cfg = WriterConfig::new(Pattern::Op1a, Rational::new(25, 1), ids.clone());
    assert!(MxfWriter::new(Cursor::new(Vec::new()), cfg).is_err());
    let mut cfg = WriterConfig::new(Pattern::OpAtom, Rational::new(25, 1), ids);
    cfg.sound = vec![SoundDesc { sample_rate: 48_000, channels: 1, bits: 16 }; 2];
    assert!(MxfWriter::new(Cursor::new(Vec::new()), cfg).is_err());
}

#[test]
fn timestamps() {
    assert_eq!(Timestamp::from_unix(0), Timestamp { year: 1970, month: 1, day: 1, ..Default::default() });
    let t = Timestamp::from_unix(1_700_000_000);
    assert_eq!((t.year, t.month, t.day, t.hour, t.minute, t.second), (2023, 11, 14, 22, 13, 20));
    let t = Timestamp::from_unix(951_782_400); // 2000-02-29
    assert_eq!((t.year, t.month, t.day), (2000, 2, 29));
    // Years far outside jiff's own range are preserved with month/day/time intact and only the
    // year clamped to the MXF `u16`, exactly as the old hand-rolled conversion did (not collapsed
    // to the epoch — reviewer FredApps). `10_000_000_000_000` s → 318857-05-20 17:46:40.
    let t = Timestamp::from_unix(10_000_000_000_000);
    assert_eq!((t.year, t.month, t.day, t.hour, t.minute, t.second), (65535, 5, 20, 17, 46, 40));
    // Year 10000 (just past jiff's range) still fits the u16 field.
    let t = Timestamp::from_unix(253_402_300_800);
    assert_eq!((t.year, t.month, t.day, t.hour, t.minute, t.second), (10000, 1, 1, 0, 0, 0));
    // A negative year clamps to 0 but keeps its month/day/time.
    let t = Timestamp::from_unix(-10_000_000_000_000);
    assert_eq!((t.year, t.month, t.day, t.hour, t.minute, t.second), (0, 8, 13, 6, 13, 20));
    // The `i64` extremes the old code accepted.
    let t = Timestamp::from_unix(i64::MAX);
    assert_eq!((t.year, t.month, t.day, t.hour, t.minute, t.second), (65535, 12, 4, 15, 30, 7));
    let t = Timestamp::from_unix(i64::MIN);
    assert_eq!((t.year, t.month, t.day, t.hour, t.minute, t.second), (0, 1, 27, 8, 29, 52));
}

/// Both sides of leap days, of the 400-year cycles counted from 1970, of the last second jiff holds and of the years a
/// `u16` holds.
#[test]
fn timestamps_at_the_edges_of_the_calendar() {
    for (secs, (year, month, day), (hour, minute, second)) in [
        // The year -1 clamps to 0.
        (-62_167_219_201, (0, 12, 31), (23, 59, 59)),
        (-62_167_219_200, (0, 1, 1), (0, 0, 0)),
        (-62_162_121_600, (0, 2, 29), (0, 0, 0)),
        (-62_135_596_800, (1, 1, 1), (0, 0, 0)),
        (-11_670_955_200, (1600, 2, 29), (12, 0, 0)),
        (-2_203_891_201, (1900, 2, 28), (23, 59, 59)),
        (-2_203_891_200, (1900, 3, 1), (0, 0, 0)),
        (-1, (1969, 12, 31), (23, 59, 59)),
        (2_147_483_648, (2038, 1, 19), (3, 14, 8)),
        (4_107_542_399, (2100, 2, 28), (23, 59, 59)),
        (4_107_542_400, (2100, 3, 1), (0, 0, 0)),
        (12_622_780_799, (2369, 12, 31), (23, 59, 59)),
        (12_622_780_800, (2370, 1, 1), (0, 0, 0)),
        (253_402_207_200, (9999, 12, 30), (22, 0, 0)),
        (253_402_207_201, (9999, 12, 30), (22, 0, 1)),
        (253_402_300_799, (9999, 12, 31), (23, 59, 59)),
        (253_407_398_400, (10_000, 2, 29), (0, 0, 0)),
        (2_005_949_145_599, (65_535, 12, 31), (23, 59, 59)),
        // The year 65536 clamps to 65535, which has no February 29.
        (2_005_954_243_200, (65_535, 2, 29), (0, 0, 0)),
    ] {
        assert_eq!(Timestamp::from_unix(secs), Timestamp { year, month, day, hour, minute, second, millisecond: 0 }, "{secs}");
    }
}

/// The preface, the identification and both packages store `modified` as a big-endian year and one byte per other field.
#[test]
fn a_file_stores_the_modified_date() {
    let mut cfg = op1a_config(Rational::new(25, 1), PictureCoding::ProRes { profile: 3 });
    cfg.sound.clear();
    cfg.modified = Timestamp::from_unix(253_407_444_330); // 10000-02-29 12:45:30
    let mut w = MxfWriter::new(Cursor::new(Vec::new()), cfg).unwrap();
    w.push_picture(&prores_like(0), FrameInfo::intra()).unwrap();
    let f = w.finish().unwrap().into_inner();
    // How often the file holds a tag, the length 8, then the year 0x2710, the month, day, hour, minute, second and
    // quarter milliseconds.
    let stored = |tag: u16| {
        let [high, low] = tag.to_be_bytes();
        let item = [high, low, 0, 8, 0x27, 0x10, 2, 29, 12, 45, 30, 0];
        f.windows(item.len()).filter(|at| *at == item).count()
    };
    // The header and the footer each hold one preface, one identification, and a material and a file package.
    assert_eq!(stored(0x3B02), 2, "preface");
    assert_eq!(stored(0x3C06), 2, "identification");
    assert_eq!(stored(0x4405), 4, "package created");
    assert_eq!(stored(0x4404), 4, "package modified");
}

#[test]
fn truncated_and_mutated_files_never_panic() {
    let f = build_op1a();
    let mut opened = 0;
    for cut in (0..f.len()).step_by(41) {
        let part = f[..cut].to_vec();
        if let Ok(m) = open(&part) {
            opened += 1;
            for (ti, t) in m.tracks.iter().enumerate() {
                for i in 0..t.samples.len() {
                    assert!(m.read_sample(&part, ti, i).is_ok(), "cut {cut}");
                }
                let _ = m.read_pcm(&part, ti, 0, 3000);
            }
        }
    }
    assert!(opened > 20, "a truncated file with a complete header still opens ({opened})");
    let atom = write_opatom_pcm(
        &OpAtomPcm { sample_rate: 48_000, bits: 24, channels: 1, edit_rate: None, ids: PackageIds::from_seed("m", "m"), timecode: None },
        &(0..3000).collect::<Vec<i32>>(),
    )
    .unwrap();
    let mut seed = 0x9E37_79B9u64;
    for src in [&f, &atom] {
        for cut in (0..src.len()).step_by(53) {
            let _ = open(&src[..cut].to_vec()).map(|m| m.read_pcm(&src[..cut].to_vec(), 0, 0, 100).ok());
        }
        for _ in 0..400 {
            let mut g = src.clone();
            for _ in 0..6 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let at = (seed as usize) % g.len();
                g[at] = (seed >> 40) as u8;
            }
            if let Ok(m) = open(&g) {
                for (ti, t) in m.tracks.iter().enumerate() {
                    for i in 0..t.samples.len().min(12) {
                        let _ = m.read_sample(&g, ti, i);
                    }
                    let _ = m.read_pcm(&g, ti, 0, 500);
                }
            }
        }
    }
}

/// #210 review: a whole-clip read of long stereo PCM (more samples than the old fixed
/// 16 777 216-sample request cap, about 175 s at 48 kHz) must work; only reads far past the stored
/// essence are refused.
#[test]
fn long_pcm_reads_backed_by_the_file_are_not_capped() {
    let frames = 200 * 48_000;
    let samples: Vec<i32> = (0..frames * 2).map(|k| (k % 60_000) as i32 - 30_000).collect();
    let opts = OpAtomPcm { sample_rate: 48_000, bits: 16, channels: 2, edit_rate: None, ids: PackageIds::from_seed("long", "Long"), timecode: None };
    let f = write_opatom_pcm(&opts, &samples).unwrap();
    let m = open(&f).unwrap();
    assert_eq!(m.tracks[0].stored_sample_frames(), frames as u64);
    // a little past the end is zero padding, as before
    let pcm = m.read_pcm(&f, 0, 0, frames + 10).unwrap();
    assert_eq!((pcm.len(), pcm[0].len()), (2, frames + 10));
    for k in [0, 1, frames / 2, frames - 1] {
        assert_eq!(pcm[0][k], samples[2 * k] as f32 / 32768.0, "frame {k}");
        assert_eq!(pcm[1][k], samples[2 * k + 1] as f32 / 32768.0, "frame {k}");
    }
    assert_eq!(pcm[0][frames..], [0.0; 10]);
    // a request that is mostly not backed by data is refused before allocating
    assert!(m.read_pcm(&f, 0, 0, frames + (1 << 24)).is_err());
}

/// A TIFF-headed stand-in for a DNG dataset (the demuxer only carries the bytes).
fn dng_like(i: usize) -> Vec<u8> {
    let mut v = b"II*\0\x08\0\0\0".to_vec();
    v.extend(std::iter::repeat_n(i as u8 ^ 0x33, 300 + 11 * i));
    v
}

#[test]
fn cinemadng_op1a_reads_back() {
    for linear_raw in [false, true] {
        let mut cfg = op1a_config(Rational::new(24, 1), PictureCoding::CinemaDng { linear_raw });
        cfg.sound.truncate(1);
        let mut w = MxfWriter::new(Cursor::new(Vec::new()), cfg).unwrap();
        for i in 0..6 {
            w.push_picture(&dng_like(i), FrameInfo::intra()).unwrap();
            w.push_sound(0, &pcm16(i * 2000, 2000)).unwrap();
        }
        let f = w.finish().unwrap().into_inner();
        // CinemaDNG §7.1.1.2: picture element key 06.0E.2B.34.01.02.01.01.0D.01.03.01.15.01.42.01
        let key = [0x06, 0x0E, 0x2B, 0x34, 0x01, 0x02, 0x01, 0x01, 0x0D, 0x01, 0x03, 0x01, 0x15, 0x01, 0x42, 0x01];
        assert_eq!(f.windows(16).filter(|k| *k == key).count(), 6);
        // §7.2.1: the essence container label of the content kind
        let ec = [0x06, 0x0E, 0x2B, 0x34, 0x04, 0x01, 0x01, 0x01, 0x0F, 0x0A, 0x0D, 0x0B, 0x02, 0x7F, if linear_raw { 2 } else { 1 }, 0x00];
        assert!(f.windows(16).any(|k| k == ec));
        let m = open(&f).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let v = m.track_of_kind(TrackKind::Picture).unwrap();
        let t = &m.tracks[v];
        assert_eq!(t.codec, Codec::CinemaDng);
        assert_eq!(t.wrapping, Wrapping::Frame);
        assert_eq!(t.samples.len(), 6);
        let p = t.picture.as_ref().unwrap();
        assert!(p.rgba, "RGBA picture essence descriptor (§7.2.2)");
        assert_eq!(p.component_depth, 16);
        assert_eq!(p.black_ref_level, Some(0));
        assert_eq!(p.white_ref_level, Some(65_535));
        assert!(p.full_range());
        assert_eq!((p.frame_width(), p.frame_height()), (64, 36));
        assert!(p.picture_coding.is_none());
        for i in 0..6 {
            assert!(t.samples[i].key);
            assert_eq!(m.read_sample(&f, v, i).unwrap(), dng_like(i));
        }
        assert_eq!(m.timecode.unwrap().format(), "01:02:30:00");
    }
}

#[test]
fn cinemadng_is_never_clip_wrapped() {
    let mut cfg = WriterConfig::new(Pattern::OpAtom, Rational::new(24, 1), PackageIds::from_seed("t", "T"));
    cfg.picture = Some(PictureDesc::new(PictureCoding::CinemaDng { linear_raw: false }, 64, 36));
    assert!(MxfWriter::new(Cursor::new(Vec::new()), cfg).is_err());
}

/// One `push_sound` of a long clip must not cost more than the clip itself: draining the buffered
/// PCM from the front for every edit unit made this quadratic (about 16 s for 10 minutes). The
/// writer may shift at most as many buffered bytes as the clip holds.
#[test]
fn long_sound_only_push_stays_linear() {
    let mut cfg = WriterConfig::new(Pattern::Op1a, Rational::new(25, 1), PackageIds::from_seed("long", "Long Sound"));
    cfg.sound = vec![SoundDesc { sample_rate: 48_000, channels: 1, bits: 16 }];
    let frames = 600 * 48_000;
    let period = (0..30_000_i16).flat_map(i16::to_le_bytes).collect::<Vec<u8>>();
    let pcm = period.repeat(frames / 30_000);
    let mut w = MxfWriter::new(Cursor::new(Vec::new()), cfg).unwrap();
    SOUND_BYTES_MOVED.with(|m| m.set(0));
    w.push_sound(0, &pcm).unwrap();
    let moved = SOUND_BYTES_MOVED.with(std::cell::Cell::get);
    assert_eq!(w.edit_units(), 600 * 25);
    let f = w.finish().unwrap().into_inner();
    assert!(moved <= pcm.len() as u64, "push_sound shifted {moved} buffered bytes for a {}-byte clip", pcm.len());
    let m = open(&f).unwrap();
    let a = m.track_of_kind(TrackKind::Sound).unwrap();
    let got = m.read_pcm(&f, a, 0, frames).unwrap();
    for k in [0, 1, 1919, 1920, frames / 2, frames - 1] {
        assert_eq!(got[0][k], (k % 30_000) as f32 / 32768.0, "frame {k}");
    }
}

/// Opening a file with big pictures must not read most of the file: after a big value the walk
/// refills its window with a few KiB, not 64 KiB.
#[test]
fn open_does_not_read_through_big_pictures() {
    use std::cell::Cell;

    struct Counting<'a> {
        data: &'a [u8],
        bytes: Cell<u64>,
    }
    impl crate::mxf::ByteSource for Counting<'_> {
        fn len(&self) -> u64 {
            self.data.len() as u64
        }
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
            self.bytes.set(self.bytes.get() + buf.len() as u64);
            self.data.read_at(offset, buf)
        }
    }

    let mut cfg = op1a_config(Rational::new(25, 1), PictureCoding::ProRes { profile: 3 });
    cfg.sound.truncate(1);
    let mut w = MxfWriter::new(Cursor::new(Vec::new()), cfg).unwrap();
    let frames = 40;
    w.push_sound(0, &pcm16(0, frames * 1920)).unwrap();
    for i in 0..frames {
        let mut pic = prores_like(i);
        pic.resize(200_000 + i, i as u8);
        w.push_picture(&pic, FrameInfo::intra()).unwrap();
    }
    let f = w.finish().unwrap().into_inner();
    let src = Counting { data: &f, bytes: Cell::new(0) };
    let m = open(&src).unwrap();
    let v = m.track_of_kind(TrackKind::Picture).unwrap();
    assert_eq!(m.tracks[v].samples.len(), frames);
    assert!(m.tracks[v].samples.iter().enumerate().all(|(i, s)| s.size as usize == 200_000 + i));
    let read = src.bytes.get();
    assert!(read * 5 < f.len() as u64, "open read {read} of {} bytes", f.len());
}

/// An interlaced picture is described as two fields: the SeparateFields layout, a field's height,
/// the field that comes first; the reader gives the frame its full height back. A progressive
/// picture's descriptor does not change.
#[test]
fn interlaced_pictures_are_described_as_two_fields() {
    let written = |interlaced: bool, bottom_field_first: bool| {
        let mut cfg = WriterConfig::new(Pattern::OpAtom, Rational::new(25, 1), PackageIds::from_seed("i", "I"));
        let mut pic = PictureDesc::new(PictureCoding::ProRes { profile: 3 }, 1920, 1080);
        (pic.interlaced, pic.bottom_field_first) = (interlaced, bottom_field_first);
        cfg.picture = Some(pic);
        let mut w = MxfWriter::new(Cursor::new(Vec::new()), cfg).unwrap();
        w.push_picture(&prores_like(0), FrameInfo::intra()).unwrap();
        let f = w.finish().unwrap().into_inner();
        open(&f).unwrap().tracks[0].picture.clone().unwrap()
    };
    let p = written(true, false);
    assert_eq!((p.frame_layout, p.field_dominance, p.stored_height, p.frame_height(), p.frame_width()), (1, 1, 540, 1080, 1920));
    assert_eq!(written(true, true).field_dominance, 2);
    let p = written(false, true);
    assert_eq!((p.frame_layout, p.field_dominance, p.stored_height, p.frame_height()), (0, 0, 1080, 1080));
}

/// AVC parameter sets only in the first picture (ST 381-3 Tables 7 and 8, RP 2027 §6) are in the
/// codec configuration, so that decoding can start at any key picture. A file that repeats them
/// needs no configuration, and one without any has none to give.
#[test]
fn avc_parameter_sets_of_the_first_picture_only_are_in_the_configuration() {
    const SPS: &[u8] = &[0x67, 122, 16, 41, 0x80];
    const PPS: &[u8] = &[0x68, 0xEE, 0x80];
    let nal = |n: &[u8]| [&[0, 0, 0, 1], n].concat();
    let idr = [nal(&[0x65, 0x88]), vec![0x55; 20_000]].concat();
    let inter = nal(&[0x41, 0x9A, 0x55]);
    // An access unit delimiter, the sets, and zero bytes up to the first slice, as AVC-Intra has them.
    let mut with_sets = [nal(&[9, 0x10]), nal(SPS), nal(PPS)].concat();
    with_sets.resize(19 * 512, 0);
    with_sets.extend_from_slice(&idr);
    // The second set goes on past what is read to find it.
    let cut = [nal(SPS), nal(&[0x68; 20_000]), idr.clone()].concat();
    // The second set ends where the slice's start code takes the last 3 bytes that are read.
    let long_pps = [&[0x68][..], &vec![0xEE; 16 * 1024 - 3 - 2 * 4 - SPS.len() - 1]].concat();
    let at_the_limit = [nal(SPS), nal(&long_pps), vec![0, 0, 1, 0x65, 0x88], vec![0x55; 20_000]].concat();

    let configuration = |pattern, intra, pictures: &[(&[u8], CodedKind)]| {
        let mut cfg = WriterConfig::new(pattern, Rational::new(25, 1), PackageIds::from_seed("sets", "Sets"));
        cfg.picture = Some(PictureDesc::new(PictureCoding::Avc { profile_idc: 122, intra }, 1920, 1080));
        let mut w = MxfWriter::new(Cursor::new(Vec::new()), cfg).unwrap();
        for (i, (data, kind)) in pictures.iter().enumerate() {
            w.push_picture(data, FrameInfo { key: *kind == CodedKind::Intra, kind: *kind, display: Some(i as i64) }).unwrap();
        }
        let m = open(&w.finish().unwrap().into_inner()).unwrap();
        m.tracks[m.track_of_kind(TrackKind::Picture).unwrap()].codec_params().extradata
    };
    let (i, p) = (CodedKind::Intra, CodedKind::Predicted);
    let sets = [nal(SPS), nal(PPS)].concat();
    for pattern in [Pattern::Op1a, Pattern::OpAtom] {
        assert_eq!(configuration(pattern, true, &[(&with_sets, i), (&idr, i), (&idr, i)]), sets);
        assert!(configuration(pattern, true, &[(&with_sets, i), (&with_sets, i)]).is_empty());
    }
    // Long GOP: only the pictures decoding can start at count.
    assert_eq!(configuration(Pattern::Op1a, false, &[(&with_sets, i), (&inter, p), (&idr, i), (&inter, p)]), sets);
    assert!(configuration(Pattern::Op1a, false, &[(&with_sets, i), (&inter, p), (&with_sets, i)]).is_empty());
    assert!(configuration(Pattern::Op1a, true, &[(&idr, i), (&idr, i)]).is_empty());
    assert!(configuration(Pattern::Op1a, true, &[(&cut, i), (&idr, i)]).is_empty());
    assert_eq!(configuration(Pattern::Op1a, true, &[(&at_the_limit, i), (&idr, i)]), [nal(SPS), nal(&long_pps)].concat());
}
