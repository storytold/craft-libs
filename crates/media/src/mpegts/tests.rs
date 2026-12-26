//! Synthetic transport and program streams: a small muxer writes known access units, the
//! demuxer must give them back exactly (bytes, timestamps, flags); truncation and mutation never
//! panic.

use super::*;

mod hostile;
mod opus_av1_mpeg4;

fn ts_bytes(prefix: u8, v: i64) -> [u8; 5] {
    let v = v & ((1 << 33) - 1);
    [
        (prefix << 4) | (((v >> 30) & 7) as u8) << 1 | 1,
        (v >> 22) as u8,
        (((v >> 15) & 0x7F) as u8) << 1 | 1,
        (v >> 7) as u8,
        ((v & 0x7F) as u8) << 1 | 1,
    ]
}

pub(super) fn pes(stream_id: u8, pts: Option<i64>, dts: Option<i64>, payload: &[u8], bounded: bool) -> Vec<u8> {
    let mut h = Vec::new();
    match (pts, dts) {
        (Some(p), Some(d)) => {
            h.extend(ts_bytes(3, p));
            h.extend(ts_bytes(1, d));
        }
        (Some(p), None) => h.extend(ts_bytes(2, p)),
        _ => {}
    }
    let flags = match (pts, dts) {
        (Some(_), Some(_)) => 0xC0,
        (Some(_), None) => 0x80,
        _ => 0,
    };
    let len = if bounded { 3 + h.len() + payload.len() } else { 0 };
    let mut v = vec![0, 0, 1, stream_id, (len >> 8) as u8, len as u8, 0x80, flags, h.len() as u8];
    v.extend(h);
    v.extend_from_slice(payload);
    v
}

fn ps_pack() -> [u8; 14] {
    [0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8]
}

/// A tiny TS muxer: PAT, PMT and PES packets cut into 188-byte packets (192 with `m2ts`).
pub(super) struct TsMux {
    pub(super) out: Vec<u8>,
    cc: std::collections::HashMap<u16, u8>,
    m2ts: bool,
}

impl TsMux {
    pub(super) fn new(m2ts: bool) -> Self {
        Self { out: Vec::new(), cc: Default::default(), m2ts }
    }
    fn packet(&mut self, pid: u16, pusi: bool, payload: &[u8]) -> usize {
        let cc = self.cc.entry(pid).or_insert(0);
        let mut p = vec![0x47, (pusi as u8) << 6 | (pid >> 8) as u8, pid as u8];
        let n = payload.len().min(184);
        if n < 184 {
            // adaptation field stuffing
            let al = 183 - n;
            p.push(0x30 | *cc);
            p.push(al as u8);
            if al > 0 {
                p.push(0);
                p.extend(std::iter::repeat_n(0xFF, al - 1));
            }
        } else {
            p.push(0x10 | *cc);
        }
        *cc = (*cc + 1) & 15;
        p.extend_from_slice(&payload[..n]);
        assert_eq!(p.len(), 188);
        if self.m2ts {
            self.out.extend_from_slice(&[0, 0, 0, 0]);
        }
        self.out.extend(p);
        n
    }
    pub(super) fn section(&mut self, pid: u16, body: &[u8]) {
        let mut s = body.to_vec();
        let crc = super::ts::crc32_mpeg(&s);
        s.extend(crc.to_be_bytes());
        let mut payload = vec![0];
        payload.extend(s);
        self.packet(pid, true, &payload);
    }
    pub(super) fn psi(&mut self, streams: &[(u8, u16)]) {
        self.psi_pcr(streams, 0x100);
    }
    /// PAT and PMT; the PMT names `pcr_pid` as the PCR PID. The streams' ES info is empty.
    fn psi_pcr(&mut self, streams: &[(u8, u16)], pcr_pid: u16) {
        let descs: Vec<(u8, u16, Vec<u8>)> = streams.iter().map(|&(st, pid)| (st, pid, Vec::new())).collect();
        self.psi_full(&descs, pcr_pid);
    }
    /// PAT and PMT with ES descriptors per stream.
    fn psi_full(&mut self, streams: &[(u8, u16, Vec<u8>)], pcr_pid: u16) {
        // PAT: program 1 → PMT PID 0x100
        let pat = [0x00, 0xB0, 13, 0, 1, 0xC1, 0, 0, 0, 1, 0xE1, 0x00];
        self.section(0, &pat);
        let mut pmt = vec![0x02, 0xB0, 0, 0, 1, 0xC1, 0, 0, 0xE0 | (pcr_pid >> 8) as u8, pcr_pid as u8, 0xF0, 0];
        for (st, pid, desc) in streams {
            pmt.extend([*st, 0xE0 | (*pid >> 8) as u8, *pid as u8, 0xF0 | (desc.len() >> 8) as u8, desc.len() as u8]);
            pmt.extend_from_slice(desc);
        }
        let len = pmt.len() - 3 + 4;
        pmt[1] = 0xB0 | (len >> 8) as u8;
        pmt[2] = len as u8;
        self.section(0x100, &pmt);
    }
    /// An adaptation-field-only packet carrying a PCR with the given 33-bit base.
    fn pcr(&mut self, pid: u16, base: i64) {
        let cc = self.cc.entry(pid).or_insert(0);
        let b = base & ((1 << 33) - 1);
        let mut p = vec![0x47, (pid >> 8) as u8, pid as u8, 0x20 | *cc, 183, 0x10];
        p.extend([(b >> 25) as u8, (b >> 17) as u8, (b >> 9) as u8, (b >> 1) as u8, ((b & 1) as u8) << 7 | 0x7E, 0]);
        p.resize(188, 0xFF);
        if self.m2ts {
            self.out.extend_from_slice(&[0, 0, 0, 0]);
        }
        self.out.extend(p);
    }
    pub(super) fn pes(&mut self, pid: u16, data: &[u8]) {
        let mut rest = data;
        let mut first = true;
        while !rest.is_empty() {
            let n = self.packet(pid, first, rest);
            rest = &rest[n..];
            first = false;
        }
    }
}

/// An MPEG-2 coded frame: sequence header (on I), GOP, picture header, picture coding
/// extension and a slice of filler; or a field pair.
fn mpeg2_frame(coding_type: u8, tref: u16, fields: bool, filler: usize) -> Vec<u8> {
    let mut v = Vec::new();
    if coding_type == 1 {
        v.extend([0, 0, 1, 0xB3, 0x14, 0x00, 0xF0, 0x13, 0xFF, 0xFF, 0xE0, 0x18]);
        v.extend([0, 0, 1, 0xB8, 0, 8, 0, 0x40]);
    }
    let pics: &[u8] = if fields { &[1, 2] } else { &[3] };
    for &s in pics {
        v.extend([0, 0, 1, 0x00, (tref >> 2) as u8, ((tref & 3) << 6) as u8 | coding_type << 3, 0xFF, 0xF8]);
        v.extend([0, 0, 1, 0xB5, 0x8F, 0xFF, 0xF0 | s, 0x80, 0x80]);
        v.extend([0, 0, 1, 0x01]);
        v.extend((0..filler).map(|i| (i % 200) as u8 | 0x10));
    }
    v
}

/// MPEG-1 layer II frame, 48 kHz 192 kb/s (576 bytes).
fn mp2_frame(k: u8) -> Vec<u8> {
    let mut v = vec![0xFF, 0xFD, 0xA4, 0x00];
    v.extend((0..572).map(|i| (i as u8) ^ k));
    v
}

#[test]
fn transport_stream_units_round_trip() {
    for m2ts in [false, true] {
        let mut mux = TsMux::new(m2ts);
        mux.psi(&[(0x02, 0x1011), (0x03, 0x1100)]);
        // decode order I0 P3 B1 B2 with PTS = display time, DTS on anchors
        let frames = [(1u8, 0u16, false), (2, 3, false), (3, 1, true), (3, 2, false)];
        let mut expect_video = Vec::new();
        for (k, &(t, tref, fields)) in frames.iter().enumerate() {
            let f = mpeg2_frame(t, tref, fields, 300 + 97 * k);
            let pts = 90_000 + tref as i64 * 3600;
            let dts = (t != 3).then_some(90_000 - 3600 + k as i64 * 3600);
            mux.pes(0x1011, &pes(0xE0, Some(pts), dts, &f, false));
            expect_video.push((f, pts, t));
            // two audio frames per PES, the second without its own timestamp
            let a: Vec<u8> = [mp2_frame(2 * k as u8), mp2_frame(2 * k as u8 + 1)].concat();
            mux.pes(0x1100, &pes(0xC0, Some(90_000 + 2160 * 2 * k as i64), None, &a, true));
        }
        let data = mux.out;
        let f = open(&data).unwrap();
        assert_eq!(f.format, Format::Ts { packet_size: if m2ts { 192 } else { 188 }, sync_offset: if m2ts { 4 } else { 0 } });
        assert!(f.warnings.is_empty(), "{:?}", f.warnings);
        assert_eq!(f.program, Some(1));
        let v = f.find(Kind::Video, |_| true).unwrap();
        let s = &f.streams[v];
        assert_eq!(s.codec, Codec::Mpeg2Video);
        assert_eq!(s.units.len(), 4);
        for (i, (bytes, pts, t)) in expect_video.iter().enumerate() {
            let u = &s.units[i];
            assert_eq!(f.read_unit(&data, v, i).unwrap(), *bytes, "unit {i}");
            assert_eq!(u.pts, Some(*pts));
            assert_eq!(u.key, *t == 1);
            assert_eq!(u.disposable, *t == 3);
            assert_eq!(u.picture.unwrap().coding_type, *t);
        }
        assert_eq!(s.units[2].picture.unwrap().structure, 1, "field pair in one unit");
        assert!(s.units[0].picture.unwrap().sequence_header && s.units[0].picture.unwrap().gop);
        let a = f.find(Kind::Audio, |c| *c == Codec::MpegAudio).unwrap();
        let s = &f.streams[a];
        assert_eq!(s.units.len(), 8);
        for (i, u) in s.units.iter().enumerate() {
            assert_eq!(f.read_unit(&data, a, i).unwrap(), mp2_frame(i as u8));
            assert_eq!(u.pts, (i % 2 == 0).then_some(90_000 + 2160 * i as i64));
        }
    }
}

#[test]
fn program_stream_units_round_trip() {
    // packs of ≤ 2048 bytes: frames are split across PES packets
    let frames: Vec<Vec<u8>> = (0..5).map(|k| mpeg2_frame(if k == 0 { 1 } else { 2 }, k as u16, k == 3, 2500 + 300 * k)).collect();
    let es: Vec<u8> = frames.concat();
    let mut starts = Vec::new();
    let mut acc = 0;
    for f in &frames {
        starts.push(acc);
        acc += f.len();
    }
    let mut out = Vec::new();
    let mut p = 0;
    let mut a = 0u8;
    while p < es.len() {
        out.extend([0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8]);
        let n = (es.len() - p).min(2000);
        // a timestamp when a frame starts in this packet
        let k = starts.iter().position(|&s| s >= p && s < p + n);
        out.extend(pes(0xE0, k.map(|k| 3600 * k as i64), None, &es[p..p + n], true));
        p += n;
        // AC-3 in private stream 1 (sub-stream 0x80, 4-byte header), 448 kb/s frames
        let mut ac3 = vec![0x80, 1, 0, 1, 0x0B, 0x77, 0, 0, 30, 0x40];
        ac3.extend(std::iter::repeat_n(a, 1792 - 6));
        a += 1;
        out.extend(pes(0xBD, Some(1000 + 2880 * a as i64), None, &ac3, true));
    }
    out.extend([0, 0, 1, 0xB9]);
    let f = open(&out).unwrap();
    assert_eq!(f.format, Format::Ps { mpeg1: false });
    let v = f.find(Kind::Video, |_| true).unwrap();
    assert_eq!(f.streams[v].units.len(), 5);
    for (i, fr) in frames.iter().enumerate() {
        assert_eq!(&f.read_unit(&out, v, i).unwrap(), fr);
        assert_eq!(f.streams[v].units[i].pts, Some(3600 * i as i64));
    }
    let a = f.find(Kind::Audio, |c| *c == Codec::Ac3).unwrap();
    assert_eq!(f.streams[a].id, StreamId::Ps { stream_id: 0xBD, sub_id: Some(0x80) });
    assert_eq!(f.streams[a].units.len(), a_count(&out));
    let u0 = f.read_unit(&out, a, 0).unwrap();
    assert_eq!(&u0[..2], &[0x0B, 0x77]);
    assert_eq!(u0.len(), 1792);
}

/// An MPEG-1 system stream laid out as ffmpeg's VCD writer (`-f vcd`) lays it out: a system header
/// in a pack of its own for each stream, padding, and 20 zero bytes after the last packet of some
/// packs. The zeros are not a packet: the scan resynchronises past them, and `read_unit` must skip
/// them as well, or a picture or an audio frame whose packets lie on both sides of them reads short
/// (storytold/filmcraft#5699).
#[test]
fn program_stream_unit_reads_across_bytes_between_packets() {
    // an ISO/IEC 11172-1 packet: a PTS, or no timestamp (0x0F)
    let packet = |id: u8, pts: Option<i64>, payload: &[u8]| {
        let mut v = vec![0, 0, 1, id, 0, 0];
        match pts {
            Some(p) => v.extend(ts_bytes(2, p)),
            None => v.push(0x0F),
        }
        v.extend_from_slice(payload);
        let len = (v.len() - 6) as u16;
        v[4..6].copy_from_slice(&len.to_be_bytes());
        v
    };
    let pack = [0u8, 0, 1, 0xBA, 0x21, 0, 1, 0, 1, 0x80, 0, 1];
    let system_header = |id: u8| vec![0, 0, 1, 0xBB, 0, 9, 0x80, 0, 1, 0x04, 0xE1, 0xFF, id, 0xE0, 0x2E];
    let padding = [&[0u8, 0, 1, 0xBE, 0, 100][..], &[0xFF; 100]].concat();
    let zeros = [0u8; 20];
    let frames = [mpeg2_frame(1, 0, false, 4000), mpeg2_frame(2, 1, false, 1500)];
    let video = frames.concat();
    let audio = [mp2_frame(0), mp2_frame(1)].concat();
    let data = [
        [&pack[..], &system_header(0xE0), &padding].concat(),
        [&pack[..], &packet(0xE0, Some(3600), &video[..1800])].concat(),
        [&pack[..], &system_header(0xC0), &padding, &zeros].concat(),
        [&pack[..], &packet(0xC0, Some(3600), &audio[..800]), &zeros].concat(),
        [&pack[..], &packet(0xE0, None, &video[1800..3600])].concat(),
        [&pack[..], &packet(0xC0, None, &audio[800..]), &zeros].concat(),
        [&pack[..], &packet(0xE0, Some(7200), &video[3600..])].concat(),
    ]
    .concat();
    let f = open(&data).unwrap();
    assert_eq!(f.format, Format::Ps { mpeg1: true });
    assert!(f.warnings.iter().any(|w| w.starts_with("resynchronised")), "the zeros are not packets: {:?}", f.warnings);
    let v = f.find(Kind::Video, |_| true).unwrap();
    assert_eq!(f.streams[v].units.len(), frames.len());
    for (i, frame) in frames.iter().enumerate() {
        assert_eq!(&f.read_unit(&data, v, i).unwrap(), frame, "picture {i}");
    }
    let a = f.find(Kind::Audio, |_| true).unwrap();
    for (i, u) in f.streams[a].units.iter().enumerate() {
        assert_eq!(f.read_unit(&data, a, i).unwrap(), mp2_frame(i as u8), "audio frame {i} ({} bytes)", u.size);
    }
    assert!(!f.streams[a].units.is_empty());
}

fn a_count(ps: &[u8]) -> usize {
    ps.windows(4).filter(|w| *w == [0, 0, 1, 0xBD]).count()
}

/// Original synthetic program, using the existing pack, PES, video and audio fixture builders.
fn program_end_seed() -> Vec<u8> {
    let mut data = ps_pack().to_vec();
    data.extend(pes(0xE0, Some(90_000), Some(86_400), &mpeg2_frame(1, 0, false, 20), true));
    data.extend(pes(0xC0, Some(90_000), None, &mp2_frame(1), true));
    data.extend(pes(0xBD, Some(90_000), None, &[0xA0, 1, 0, 4, 0, 0x01, 0x81, 1, 2, 3, 4, 5, 6, 7, 8], true));
    data
}

fn same_program_metadata(a: &File, b: &File) {
    assert_eq!(a.format, b.format);
    assert_eq!(a.program, b.program);
    assert_eq!(a.pcr_range, b.pcr_range);
    assert_eq!(a.streams.len(), b.streams.len());
    for (a, b) in a.streams.iter().zip(&b.streams) {
        assert_eq!(a.id, b.id);
        assert_eq!(a.stream_type, b.stream_type);
        assert_eq!(a.codec, b.codec);
        assert_eq!(a.language, b.language);
        assert_eq!(a.units, b.units);
        assert_eq!(a.lpcm, b.lpcm);
        assert_eq!(a.opus, b.opus);
        assert_eq!(a.av1c, b.av1c);
        assert_eq!(a.pes_packets, b.pes_packets);
        assert_eq!(a.skipped_bytes, b.skipped_bytes);
    }
}

#[test]
fn program_end_at_exact_eof_does_not_resynchronise_or_change_media() {
    let seed = program_end_seed();
    let base = open(&seed).unwrap();
    assert!(base.warnings.is_empty());
    assert!(base.streams.iter().all(|s| !s.units.is_empty() && s.units[0].pts.is_some()));
    assert!(base.streams.iter().any(|s| s.lpcm.is_some()));
    let mut ended = seed.clone();
    ended.extend([0, 0, 1, 0xB9]);
    let f = open(&ended).unwrap();
    assert!(f.warnings.is_empty(), "{:?}", f.warnings);
    same_program_metadata(&f, &base);
    for (s, st) in base.streams.iter().enumerate() {
        for i in 0..st.units.len() {
            assert_eq!(f.read_unit(&ended, s, i).unwrap(), base.read_unit(&seed, s, i).unwrap());
        }
    }
}

#[test]
fn program_end_keeps_the_existing_concatenated_packet_policy() {
    let mut data = program_end_seed();
    data.extend([0, 0, 1, 0xB9]);
    data.extend(ps_pack());
    data.extend(pes(0xC0, Some(180_000), None, &mp2_frame(2), true));
    let f = open(&data).unwrap();
    assert!(f.warnings.is_empty(), "{:?}", f.warnings);
    let a = f.find(Kind::Audio, |c| *c == Codec::MpegAudio).unwrap();
    assert_eq!(f.streams[a].units.len(), 2);
    assert_eq!(f.streams[a].units[1].pts, Some(180_000));
    assert_eq!(f.read_unit(&data, a, 1).unwrap(), mp2_frame(2));
}

#[test]
fn program_end_fix_preserves_truncated_headers_and_garbage_recovery() {
    let seed = program_end_seed();
    let base = open(&seed).unwrap();
    let mut tails = vec![vec![0xAA; 4]];
    tails.extend((4..ps_pack().len()).map(|n| ps_pack()[..n].to_vec()));
    for id in [0xBB, 0xBC, 0xBD, 0xC0, 0xE0] {
        tails.push(vec![0, 0, 1, id]);
        tails.push(vec![0, 0, 1, id, 0]);
    }
    for tail in tails {
        let mut data = seed.clone();
        data.extend(&tail);
        let f = open(&data).unwrap();
        assert_eq!(f.warnings, ["resynchronised 1 time(s)"], "tail {tail:?}");
        same_program_metadata(&f, &base);
    }
    // Existing policy: fewer than four trailing bytes are ignored; a length-delimited PES
    // cut inside its body stops the scan without a resync warning.
    for tail in [vec![0, 0, 1], vec![0, 0, 1, 0xE0, 0, 20, 0x80]] {
        let mut data = seed.clone();
        data.extend(tail);
        let f = open(&data).unwrap();
        assert!(f.warnings.is_empty());
        same_program_metadata(&f, &base);
    }
}

#[test]
fn sniffing() {
    assert_eq!(sniff(&[0, 0, 1, 0xBA, 0x44]), Some(Format::Ps { mpeg1: false }));
    assert_eq!(sniff(&[0, 0, 1, 0xBA, 0x21]), Some(Format::Ps { mpeg1: true }));
    assert_eq!(sniff(&[0, 0, 1, 0xB3, 0x44]), None);
    let mut ts = vec![0u8; 188 * 6];
    for k in 0..6 {
        ts[k * 188] = 0x47;
    }
    assert!(matches!(sniff(&ts), Some(Format::Ts { packet_size: 188, .. })));
}

#[test]
fn truncation_and_mutation_never_panic() {
    let mut mux = TsMux::new(false);
    mux.psi(&[(0x02, 0x1011), (0x0F, 0x1100), (0x1B, 0x1200)]);
    for k in 0..6u16 {
        mux.pes(0x1011, &pes(0xE0, Some(3600 * k as i64), None, &mpeg2_frame(if k == 0 { 1 } else { 3 }, k, k % 2 == 1, 400), false));
        let mut adts = vec![0xFF, 0xF1, 0x50, 0x80, 0x0C, 0x9F, 0xFC];
        adts.extend([0x21u8; 93]);
        mux.pes(0x1100, &pes(0xC0, Some(1920 * k as i64), None, &adts, true));
        mux.pes(0x1200, &pes(0xE1, Some(3600 * k as i64), None, &[0, 0, 0, 1, 0x09, 0xF0, 0, 0, 1, 0x65, 0x88, 1, 2, 3], false));
    }
    let data = mux.out;
    let full = open(&data).unwrap();
    assert_eq!(full.streams.len(), 3);
    assert_eq!(full.streams[1].units.len(), 6, "ADTS frames");
    assert!(full.streams[2].units.iter().all(|u| u.key), "IDR access units");
    for cut in (0..data.len()).step_by(37) {
        if let Ok(f) = open(&data[..cut].to_vec()) {
            for (s, st) in f.streams.iter().enumerate() {
                for i in 0..st.units.len() {
                    let _ = f.read_unit(&data[..cut].to_vec(), s, i);
                }
            }
        }
    }
    let mut x = 0x9E37_79B9u32;
    for _ in 0..400 {
        let mut m = data.clone();
        for _ in 0..8 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let i = x as usize % m.len();
            m[i] = (x >> 8) as u8;
        }
        if let Ok(f) = open(&m) {
            for (s, st) in f.streams.iter().enumerate() {
                for i in 0..st.units.len() {
                    let _ = f.read_unit(&m, s, i);
                }
            }
        }
    }
}

/// Opens `data` and reads every unit; errors are fine, panics are not.
fn open_and_read_all(data: &[u8]) {
    let data = data.to_vec();
    if let Ok(f) = open(&data) {
        for (s, st) in f.streams.iter().enumerate() {
            for i in 0..st.units.len() {
                let _ = f.read_unit(&data, s, i);
            }
        }
    }
}

#[test]
fn program_stream_cut_inside_a_pack_header_never_panics() {
    // MPEG-1 pack header cut after the 4-byte start code + 3 bytes (once panicked in `scan`).
    open_and_read_all(&[0, 0, 1, 0xBA, 0x21, 0, 0]);
    for n in 4..=12 {
        let mpeg1 = [0u8, 0, 1, 0xBA, 0x21, 0, 1, 0, 1, 0x80, 0, 1];
        open_and_read_all(&mpeg1[..n]);
    }
}

#[test]
fn program_stream_truncation_at_every_length_never_panics() {
    let frames: Vec<Vec<u8>> = (0..3).map(|k| mpeg2_frame(if k == 0 { 1 } else { 2 }, k as u16, false, 300)).collect();
    let es: Vec<u8> = frames.concat();
    for mpeg1 in [false, true] {
        let mut out = Vec::new();
        for (k, chunk) in es.chunks(500).enumerate() {
            if mpeg1 {
                out.extend([0, 0, 1, 0xBA, 0x21, 0, 1, 0, 1, 0x80, 0, 1]);
            } else {
                out.extend([0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8]);
            }
            out.extend(pes(0xE0, Some(3600 * k as i64), None, chunk, true));
        }
        out.extend([0, 0, 1, 0xB9]);
        assert!(open(&out).is_ok(), "the untruncated stream opens (mpeg1: {mpeg1})");
        for cut in 0..=out.len() {
            open_and_read_all(&out[..cut]);
        }
    }
}

#[test]
fn timestamps_unwrap_across_the_33_bit_wrap() {
    let mut u = Unwrap::default();
    let near = (1i64 << 33) - 3000;
    assert_eq!(u.unwrap(near), near);
    assert_eq!(u.unwrap(600), (1 << 33) + 600);
    // a B picture timestamp from just before the wrap
    assert_eq!(u.unwrap(near + 1000), near + 1000);
    assert_eq!(u.unwrap(4200), (1 << 33) + 4200);
}

#[test]
fn pcr_range_follows_the_pmt_pcr_pid() {
    // two PIDs carry PCRs on unrelated time bases; only the PMT's PCR_PID counts
    let mut mux = TsMux::new(false);
    mux.psi_pcr(&[(0x02, 0x101)], 0x101);
    for k in 0..3i64 {
        mux.pcr(0x101, 1000 + 40_500 * k);
        mux.pcr(0x102, (1 << 32) + 5000 + 40_500 * k);
    }
    let f = open(&mux.out).unwrap();
    assert_eq!(f.pcr_range, Some((1000 * 300, (1000 + 81_000) * 300)));
    // the other PID is the clock reference instead
    let mut mux = TsMux::new(false);
    mux.psi_pcr(&[(0x02, 0x101)], 0x102);
    for k in 0..3i64 {
        mux.pcr(0x101, 1000 + 40_500 * k);
        mux.pcr(0x102, (1 << 32) + 5000 + 40_500 * k);
    }
    let f = open(&mux.out).unwrap();
    assert_eq!(f.pcr_range, Some((((1 << 32) + 5000) * 300, ((1 << 32) + 5000 + 81_000) * 300)));
}

#[test]
fn pcr_range_without_a_usable_pcr_pid() {
    // the PMT says "no PCR" (0x1FFF) or names a PID that never carries one
    for pcr_pid in [0x1FFF, 0x150] {
        let mut mux = TsMux::new(false);
        mux.psi_pcr(&[(0x02, 0x101)], pcr_pid);
        for base in [1000, 2000, 3000, 4000] {
            mux.pcr(0x101, base);
        }
        assert_eq!(open(&mux.out).unwrap().pcr_range, None, "pcr_pid {pcr_pid:#x}");
    }
    // no PMT at all: the first PID seen with a PCR stands in
    let mut mux = TsMux::new(false);
    for k in 0..6i64 {
        mux.pcr(0x101, 1000 + 500 * k);
        mux.pcr(0x102, (1 << 32) + 5000 + 500 * k);
    }
    let f = open(&mux.out).unwrap();
    assert_eq!(f.pcr_range, Some((1000 * 300, 3500 * 300)));
}

#[test]
fn pcr_range_unwraps_the_33_bit_base() {
    let mut mux = TsMux::new(false);
    mux.psi_pcr(&[(0x02, 0x101)], 0x101);
    let near = (1i64 << 33) - 1000;
    for base in [near, near + 500, 2000, 2500] {
        mux.pcr(0x101, base);
    }
    let f = open(&mux.out).unwrap();
    assert_eq!(f.pcr_range, Some((near * 300, ((1 << 33) + 2500) * 300)));
}

#[test]
fn pcr_range_continues_when_a_later_pmt_changes_the_pcr_pid() {
    let mut mux = TsMux::new(false);
    let pat = [0x00, 0xB0, 13, 0, 1, 0xC1, 0, 0, 0, 1, 0xE1, 0x00];
    mux.section(0, &pat);
    mux.section(0x100, &pmt_section_for(1, 0, true, 0x101, &[(0x03, 0x1100)]));
    let near = (1i64 << 33) - 1000;
    mux.pcr(0x101, near);
    mux.section(0x100, &pmt_section_for(1, 1, true, 0x102, &[(0x03, 0x1100)]));
    mux.pcr(0x101, near + 500); // no longer active
    mux.pcr(0x102, 500);
    mux.pes(0x1100, &pes(0xC0, Some(90_000), None, &mp2_frame(0), true));
    let f = open(&mux.out).unwrap();
    assert_eq!(f.pcr_range, Some((near * 300, ((1 << 33) + 500) * 300)));
}

#[test]
fn pcr_before_the_pmt_is_kept_when_the_pmt_confirms_its_pid() {
    let mut mux = TsMux::new(false);
    mux.pcr(0x101, 1000);
    mux.psi_pcr(&[(0x03, 0x1100)], 0x101);
    mux.pcr(0x101, 2000);
    mux.pes(0x1100, &pes(0xC0, Some(90_000), None, &mp2_frame(0), true));
    let f = open(&mux.out).unwrap();
    assert_eq!(f.pcr_range, Some((1000 * 300, 2000 * 300)));
}

#[test]
fn pcr_before_the_pmt_is_kept_when_another_pid_carried_the_first_pcr() {
    // PID 0x102 carries the first PCR, but the PMT names 0x101: its earlier PCRs still count
    let mut mux = TsMux::new(false);
    mux.pcr(0x102, 500);
    mux.pcr(0x101, 1000);
    mux.pcr(0x101, 2000);
    mux.psi_pcr(&[(0x03, 0x1100)], 0x101);
    mux.pes(0x1100, &pes(0xC0, Some(90_000), None, &mp2_frame(0), true));
    let f = open(&mux.out).unwrap();
    assert_eq!(f.pcr_range, Some((1000 * 300, 2000 * 300)));
}

#[test]
fn streams_sharing_a_clock_stay_in_step_across_the_33_bit_wrap() {
    // video's first PTS is just before the wrap, audio's just after: one clock, so audio is
    // 2^33 + 500, not 500 (26.5 hours apart)
    let w = 1i64 << 33;
    for audio_first in [false, true] {
        let mut mux = TsMux::new(false);
        mux.psi(&[(0x03, 0x1100), (0x03, 0x1101)]);
        let (v0, a0) = (w - 1000, 500);
        let video = |mux: &mut TsMux, k: u8| mux.pes(0x1101, &pes(0xC0, Some((v0 + 2160 * k as i64) % w), None, &mp2_frame(k), true));
        let audio = |mux: &mut TsMux, k: u8| mux.pes(0x1100, &pes(0xC0, Some(a0 + 2160 * k as i64), None, &mp2_frame(k), true));
        for k in 0..3u8 {
            if audio_first {
                audio(&mut mux, k);
                video(&mut mux, k);
            } else {
                video(&mut mux, k);
                audio(&mut mux, k);
            }
        }
        let f = open(&mux.out).unwrap();
        let pts = |s: usize| f.streams[s].units.iter().map(|u| u.pts.unwrap()).collect::<Vec<_>>();
        // one timeline: audio starts 1500 ticks after video (-1000 and 500 around the wrap), whichever
        // stream the unwrapper saw first, and video steps by 2160
        let (a, v) = (pts(0), pts(1));
        assert_eq!(a[0] - v[0], 1500, "audio_first {audio_first}: audio {a:?} video {v:?}");
        assert_eq!(v[1] - v[0], 2160, "video {v:?}");
    }
}

#[test]
fn a_late_pre_wrap_timestamp_first_after_the_wrap_goes_below_zero() {
    let mut u = Unwrap::default();
    assert_eq!(u.unwrap(5), 5);
    // a B picture from just before the wrap, arriving after the wrapped one
    assert_eq!(u.unwrap((1 << 33) - 3), -3);
    assert_eq!(u.unwrap(10), 10, "the late one did not shift the timeline");
}

#[test]
fn a_forward_jump_from_a_small_first_timestamp_is_followed() {
    // spliced capture: new time base far above the first value, no wrap involved
    let mut u = Unwrap::default();
    let a = u.unwrap(90_000);
    let b = u.unwrap(0x1_8000_0000);
    let c = u.unwrap(0x1_8000_0000 + 3_000);
    assert_eq!((a, b, c), (90_000, 0x1_8000_0000, 0x1_8000_0000 + 3_000));
}

#[test]
fn a_forward_jump_after_a_wrap_stays_in_the_current_epoch() {
    let wrap = 1i64 << 33;
    let mut u = Unwrap::default();
    assert_eq!(u.unwrap(wrap - 1000), wrap - 1000);
    assert_eq!(u.unwrap(500), wrap + 500);
    let jump = 0x1_8000_0000;
    assert_eq!(u.unwrap(jump), wrap + jump);
    assert_eq!(u.unwrap(jump + 3000), wrap + jump + 3000);
}

#[test]
fn program_streams_share_their_initial_wrap_epoch() {
    let wrap = 1i64 << 33;
    for audio_first in [false, true] {
        let video = pes(0xE0, Some(wrap - 1000), None, &mpeg2_frame(1, 0, false, 100), true);
        let audio = pes(0xC0, Some(500), None, &mp2_frame(0), true);
        let mut out = ps_pack().to_vec();
        if audio_first {
            out.extend(audio);
            out.extend(video);
        } else {
            out.extend(video);
            out.extend(audio);
        }
        out.extend([0, 0, 1, 0xB9]);
        let f = open(&out).unwrap();
        let pts = |id| {
            f.streams
                .iter()
                .find(|s| s.id == (StreamId::Ps { stream_id: id, sub_id: None }))
                .and_then(|s| s.units.first())
                .and_then(|u| u.pts)
                .unwrap()
        };
        assert_eq!(pts(0xC0) - pts(0xE0), 1500, "audio_first {audio_first}");
    }
}

#[test]
fn a_program_stream_first_seen_after_a_wrap_joins_the_current_epoch() {
    let wrap = 1i64 << 33;
    let mut out = ps_pack().to_vec();
    out.extend(pes(0xC0, Some(wrap - 1000), None, &mp2_frame(0), true));
    out.extend(pes(0xC0, Some(500), None, &mp2_frame(1), true));
    out.extend(pes(0xC1, Some(600), None, &mp2_frame(2), true));
    out.extend([0, 0, 1, 0xB9]);
    let f = open(&out).unwrap();
    let pts = |id| {
        f.streams.iter().find(|s| s.id == (StreamId::Ps { stream_id: id, sub_id: None })).and_then(|s| s.units.first()).and_then(|u| u.pts).unwrap()
    };
    assert_eq!(pts(0xC1), wrap + 600);
}

#[test]
fn program_stream_scr_is_unwrapped_and_ordered() {
    // two packs, the SCR wraps between them: the range is first..last, not a 2^33 jump backwards
    fn scr_pack(base: i64) -> Vec<u8> {
        let b = base & ((1 << 33) - 1);
        let mut v = vec![0, 0, 1, 0xBA];
        v.extend([
            0x44 | (((b >> 30) & 7) as u8) << 3 | ((b >> 28) & 3) as u8,
            (b >> 20) as u8,
            0x04 | (((b >> 15) & 0x1F) as u8) << 3 | ((b >> 13) & 3) as u8,
            (b >> 5) as u8,
            0x04 | ((b & 0x1F) as u8) << 3,
            1,
            1,
            0x89,
            0xC3,
            0xF8,
        ]);
        v
    }
    let near = (1i64 << 33) - 1000;
    let mut out = scr_pack(near);
    out.extend(pes(0xE0, Some(0), None, &mpeg2_frame(1, 0, false, 100), true));
    out.extend(scr_pack(2000));
    out.extend(pes(0xE0, Some(3600), None, &mpeg2_frame(2, 1, false, 100), true));
    out.extend([0, 0, 1, 0xB9]);
    let f = open(&out).unwrap();
    assert_eq!(f.pcr_range, Some((near * 300, ((1 << 33) + 2000) * 300)));
}

#[test]
fn language_descriptor_accepts_only_three_letters() {
    let cases: [([u8; 3], Option<&str>); 5] = [(*b"ger", Some("ger")), (*b"ENG", Some("eng")), ([0, 0, 0], None), (*b"e\0g", None), (*b"d e", None)];
    for (code, want) in cases {
        let mut desc = vec![0x0A, 4];
        desc.extend(code);
        desc.push(0);
        let mut mux = TsMux::new(false);
        mux.psi_full(&[(0x03, 0x1100, desc)], 0x100);
        mux.pes(0x1100, &pes(0xC0, Some(0), None, &mp2_frame(0), true));
        let f = open(&mux.out).unwrap();
        assert_eq!(f.streams[0].language.as_deref(), want, "{code:?}");
    }
}

/// Audio-only TS: `n` PES packets of two MPEG-1 layer II frames each (7 transport packets apiece).
fn audio_ts(n: u8) -> Vec<u8> {
    let mut mux = TsMux::new(false);
    mux.psi(&[(0x03, 0x1100)]);
    for k in 0..n {
        let a: Vec<u8> = [mp2_frame(2 * k), mp2_frame(2 * k + 1)].concat();
        mux.pes(0x1100, &pes(0xC0, Some(90_000 + 4320 * k as i64), None, &a, true));
    }
    mux.out
}

/// Byte offset of the `n`-th (0-based) packet of `pid` that has no unit start.
fn nth_continuation(data: &[u8], pid: u16, n: usize) -> usize {
    (0..data.len() / 188)
        .map(|i| i * 188)
        .filter(|&o| data[o] == 0x47 && (((data[o + 1] & 0x1F) as u16) << 8 | data[o + 2] as u16) == pid && data[o + 1] & 0x40 == 0)
        .nth(n)
        .expect("packet exists")
}

fn audio_bytes(f: &File, data: &[u8]) -> Vec<Vec<u8>> {
    let a = f.find(Kind::Audio, |_| true).unwrap();
    (0..f.streams[a].units.len()).map(|i| f.read_unit(data, a, i).unwrap()).collect()
}

#[test]
fn packet_with_transport_error_indicator_is_dropped() {
    let clean = audio_ts(6);
    let base = open(&clean).unwrap();
    assert!(base.warnings.is_empty(), "{:?}", base.warnings);
    let mut data = clean.clone();
    let o = nth_continuation(&data, 0x1100, 10);
    data[o + 1] |= 0x80;
    // a corrupted payload must not reach the splitter either
    data[o + 20] ^= 0xFF;
    let f = open(&data).unwrap();
    assert!(f.warnings.iter().any(|w| w.contains("1 packet(s) with the transport error indicator")), "{:?}", f.warnings);
    let a = f.find(Kind::Audio, |_| true).unwrap();
    let total = |f: &File| f.streams[a].units.iter().map(|u| u.size as u64).sum::<u64>();
    assert!(total(&f) < total(&base), "the 184 payload bytes of the flagged packet are gone");
    for unit in audio_bytes(&f, &data) {
        assert!(!unit.is_empty());
    }
}

/// An Annex B NAL unit: start code, header bytes and `n` bytes of payload (no zero runs).
fn nal(header: &[u8], body: &[u8]) -> Vec<u8> {
    let mut v = vec![0, 0, 0, 1];
    v.extend(header);
    v.extend(body);
    v
}

/// A slice of `n` filler bytes after the first byte of the slice header (0x88: first_mb 0).
fn slice(header: &[u8], first: u8, n: usize) -> Vec<u8> {
    let mut body = vec![first];
    body.extend((0..n).map(|i| 0x40 | (i % 31) as u8));
    nal(header, &body)
}

const AUD: [u8; 2] = [0x09, 0xF0];

fn h264_idr(n: usize) -> Vec<u8> {
    [nal(&AUD, &[]), nal(&[0x67], &[0x42, 0x80, 0x1E]), nal(&[0x68], &[0xCE, 0x38, 0x80]), slice(&[0x65], 0x88, n)].concat()
}

fn h264_p(n: usize) -> Vec<u8> {
    [nal(&AUD, &[]), slice(&[0x41], 0x88, n)].concat()
}

/// A non-reference B picture (nal_ref_idc 0).
fn h264_b(n: usize) -> Vec<u8> {
    [nal(&AUD, &[]), slice(&[0x01], 0x88, n)].concat()
}

/// A non-IDR I picture introduced by SEI with a buffering period message and a recovery point.
fn h264_recovery_i(n: usize) -> Vec<u8> {
    let sei = nal(&[0x06], &[0x00, 0x02, 0xAA, 0xBB, 0x06, 0x01, 0x84, 0x80]);
    [nal(&AUD, &[]), sei, slice(&[0x41], 0x88, n)].concat()
}

fn h264_units(aus: &[(Option<i64>, Vec<u8>)]) -> (Vec<u8>, File) {
    let mut mux = TsMux::new(false);
    mux.psi(&[(0x1B, 0x1011)]);
    for (pts, au) in aus {
        mux.pes(0x1011, &pes(0xE0, *pts, None, au, false));
    }
    let data = mux.out;
    let f = open(&data).unwrap();
    (data, f)
}

#[test]
fn h264_recovery_point_is_a_random_access_point() {
    let aus = [(Some(90_000), h264_idr(300)), (Some(93_600), h264_p(300)), (Some(97_200), h264_recovery_i(300)), (Some(100_800), h264_p(300))];
    let (data, f) = h264_units(&aus);
    let s = &f.streams[0];
    assert_eq!(s.codec, Codec::H264);
    assert_eq!(s.units.iter().map(|u| u.key).collect::<Vec<_>>(), [true, false, true, false]);
    for (i, (pts, au)) in aus.iter().enumerate() {
        assert_eq!(f.read_unit(&data, 0, i).unwrap(), *au, "unit {i}");
        assert_eq!(s.units[i].pts, *pts);
    }
    // a stream cut so that it starts at a recovery point (no IDR at all) has a key unit
    let (_, f) = h264_units(&[(Some(1000), h264_recovery_i(400)), (Some(4600), h264_p(400)), (Some(8200), h264_p(400))]);
    assert_eq!(f.streams[0].units.iter().map(|u| u.key).collect::<Vec<_>>(), [true, false, false]);
    // SEI without a recovery point message is not one
    let sei = nal(&[0x06], &[0x00, 0x02, 0xAA, 0xBB, 0x80]);
    let au = [nal(&AUD, &[]), sei, slice(&[0x41], 0x88, 600)].concat();
    let (_, f) = h264_units(&[(Some(1000), au)]);
    assert!(!f.streams[0].units[0].key);
}

#[test]
fn h264_intra_refresh_recovery_point_is_not_a_random_access_point() {
    // recovery_frame_cnt 1 (ue(v) "010"): decoding from here shows broken pictures
    let sei = nal(&[0x06], &[0x00, 0x02, 0xAA, 0xBB, 0x06, 0x01, 0x44, 0x80]);
    let au = [nal(&AUD, &[]), sei, slice(&[0x41], 0x88, 300)].concat();
    let (_, f) = h264_units(&[(Some(1000), au), (Some(4600), h264_p(300))]);
    assert_eq!(f.streams[0].units.iter().map(|u| u.key).collect::<Vec<_>>(), [false, false]);
}

#[test]
fn h264_several_access_units_in_one_pes_are_separate_units() {
    // IDR, then in one PES a non-reference B picture and a reference P picture, only the first
    // access unit of the PES has a timestamp
    let (idr, b, p) = (h264_idr(400), h264_b(300), h264_p(250));
    let (data, f) = h264_units(&[(Some(90_000), idr.clone()), (Some(93_600), [b.clone(), p.clone()].concat()), (Some(100_800), h264_p(100))]);
    let s = &f.streams[0];
    assert_eq!(s.units.len(), 4);
    assert_eq!(s.units.iter().map(|u| u.pts).collect::<Vec<_>>(), [Some(90_000), Some(93_600), None, Some(100_800)]);
    assert_eq!(s.units.iter().map(|u| u.key).collect::<Vec<_>>(), [true, false, false, false]);
    assert_eq!(s.units.iter().map(|u| u.disposable).collect::<Vec<_>>(), [false, true, false, false]);
    assert_eq!(f.read_unit(&data, 0, 0).unwrap(), idr);
    assert_eq!(f.read_unit(&data, 0, 1).unwrap(), b);
    assert_eq!(f.read_unit(&data, 0, 2).unwrap(), p);
}

#[test]
fn h264_units_without_delimiters_split_at_the_first_slice() {
    // no AUD or SEI: a slice with first_mb_in_slice 0 starts the next access unit, a further
    // slice of the same picture (first_mb != 0) does not
    let two_slices = [slice(&[0x41], 0x88, 300), slice(&[0x41], 0x42, 300)].concat();
    let idr = slice(&[0x65], 0x88, 200);
    let (data, f) = h264_units(&[(Some(0), [idr.clone(), two_slices.clone(), two_slices.clone()].concat())]);
    let s = &f.streams[0];
    assert_eq!(s.units.len(), 3);
    assert_eq!(s.units.iter().map(|u| u.key).collect::<Vec<_>>(), [true, false, false]);
    assert_eq!(f.read_unit(&data, 0, 1).unwrap(), two_slices);
    assert_eq!(f.read_unit(&data, 0, 0).unwrap(), idr);
}

#[test]
fn h264_one_access_unit_per_pes_is_unchanged() {
    // parameter sets inside the access unit (after the AUD, before the slices) do not split it
    let aus: Vec<(Option<i64>, Vec<u8>)> =
        (0..6).map(|k| (Some(90_000 + 3600 * k), if k % 3 == 0 { h264_idr(500) } else { h264_p(150 + 70 * k as usize) })).collect();
    let (data, f) = h264_units(&aus);
    let s = &f.streams[0];
    assert_eq!(s.units.len(), 6);
    for (i, (pts, au)) in aus.iter().enumerate() {
        assert_eq!(f.read_unit(&data, 0, i).unwrap(), *au);
        assert_eq!(s.units[i].pts, *pts);
        assert_eq!(s.units[i].key, i % 3 == 0);
        assert!(!s.units[i].disposable);
    }
}

#[test]
fn scrambled_packet_is_skipped_with_a_warning() {
    let clean = audio_ts(6);
    let base = open(&clean).unwrap();
    let mut data = clean.clone();
    let o = nth_continuation(&data, 0x1100, 10);
    data[o + 3] |= 0x80; // transport_scrambling_control = 2 (even key)
    let f = open(&data).unwrap();
    assert!(f.warnings.iter().any(|w| w.contains("1 scrambled packet(s) skipped")), "{:?}", f.warnings);
    assert!(!f.warnings.iter().any(|w| w.contains("continuity")), "{:?}", f.warnings);
    let a = f.find(Kind::Audio, |_| true).unwrap();
    let total = |f: &File| f.streams[a].units.iter().map(|u| u.size as u64).sum::<u64>();
    assert!(total(&f) < total(&base));
}

#[test]
fn repeated_pat_and_pmt_packets_are_dropped_before_the_section_parser() {
    let clean = audio_ts(2);
    let first = |pid: u16| {
        (0..clean.len() / 188).map(|i| i * 188).find(|&o| (((clean[o + 1] & 0x1F) as u16) << 8 | clean[o + 2] as u16) == pid).expect("packet exists")
    };
    let mut dup = clean.clone();
    for pid in [0x100, 0] {
        let o = first(pid);
        let copy = dup[o..o + 188].to_vec();
        dup.splice(o + 188..o + 188, copy);
    }
    let f = open(&dup).unwrap();
    assert!(f.warnings.iter().any(|w| w.contains("2 duplicate packet(s) dropped")), "{:?}", f.warnings);
    assert!(!f.warnings.iter().any(|w| w.contains("continuity") || w.contains("CRC")), "{:?}", f.warnings);
}

#[test]
fn duplicate_packet_is_dropped_but_a_different_payload_with_the_same_counter_is_kept() {
    let clean = audio_ts(6);
    let base = open(&clean).unwrap();
    let expect = audio_bytes(&base, &clean);
    let o = nth_continuation(&clean, 0x1100, 10);
    // exact duplicate right behind the original
    let mut dup = clean.clone();
    let copy = dup[o..o + 188].to_vec();
    dup.splice(o + 188..o + 188, copy);
    let f = open(&dup).unwrap();
    assert!(f.warnings.iter().any(|w| w.contains("1 duplicate packet(s) dropped")), "{:?}", f.warnings);
    assert!(!f.warnings.iter().any(|w| w.contains("continuity")), "{:?}", f.warnings);
    assert_eq!(audio_bytes(&f, &dup), expect, "the repeated payload is not fed twice");
    // same counter but other content: not a duplicate, kept
    let mut other = clean.clone();
    let mut copy = other[o..o + 188].to_vec();
    copy[187] ^= 0x55;
    other.splice(o + 188..o + 188, copy);
    let f = open(&other).unwrap();
    assert!(!f.warnings.iter().any(|w| w.contains("duplicate")), "{:?}", f.warnings);
    let a = f.find(Kind::Audio, |_| true).unwrap();
    let total = |f: &File| f.streams[a].units.iter().map(|u| u.size as u64).sum::<u64>();
    assert!(total(&f) > total(&base), "the differing packet's payload is kept");
}

/// A PMT section with the given program, version, applicability, PCR PID and streams (valid CRC).
fn pmt_section_for(program: u16, version: u8, current_next: bool, pcr_pid: u16, streams: &[(u8, u16)]) -> Vec<u8> {
    let mut pmt = vec![
        0x02,
        0xB0,
        0,
        (program >> 8) as u8,
        program as u8,
        0xC0 | (version << 1) | current_next as u8,
        0,
        0,
        0xE0 | (pcr_pid >> 8) as u8,
        pcr_pid as u8,
        0xF0,
        0,
    ];
    for &(st, pid) in streams {
        pmt.extend([st, 0xE0 | (pid >> 8) as u8, pid as u8, 0xF0, 0]);
    }
    let len = pmt.len() - 3 + 4;
    pmt[1] = 0xB0 | (len >> 8) as u8;
    pmt[2] = len as u8;
    pmt
}

/// A PMT section for program 1 with the given version / current_next / streams (valid CRC).
fn pmt_section(version: u8, current_next: bool, streams: &[(u8, u16)]) -> Vec<u8> {
    pmt_section_for(1, version, current_next, 0x100, streams)
}

#[test]
fn later_pmt_adds_streams_but_never_changes_or_removes_known_ones() {
    let mut mux = TsMux::new(false);
    mux.psi(&[(0x03, 0x1100)]);
    let audio = |mux: &mut TsMux, k: u8| {
        let a: Vec<u8> = [mp2_frame(2 * k), mp2_frame(2 * k + 1)].concat();
        mux.pes(0x1100, &pes(0xC0, Some(90_000 + 4320 * k as i64), None, &a, true));
    };
    audio(&mut mux, 0);
    // version 1: the PID becomes AAC and a second stream appears; version 2: PID removed
    mux.section(0x100, &pmt_section(1, true, &[(0x0F, 0x1100), (0x03, 0x1200)]));
    audio(&mut mux, 1);
    mux.section(0x100, &pmt_section(2, true, &[(0x03, 0x1200)]));
    mux.section(0x100, &pmt_section(2, true, &[(0x03, 0x1200)]));
    audio(&mut mux, 2);
    let f = open(&mux.out).unwrap();
    assert!(f.streams.iter().any(|s| s.id == StreamId::Pid(0x1200)), "the PID added by a later PMT is read");
    assert_eq!(f.streams[0].id, StreamId::Pid(0x1100));
    assert_eq!(f.streams[0].codec, Codec::MpegAudio);
    assert_eq!(f.streams[0].units.len(), 6, "audio kept flowing through the first PMT's splitter");
    assert_eq!(f.warnings.iter().filter(|w| w.contains("program map table changed")).count(), 1, "{:?}", f.warnings);
}

#[test]
fn audio_pid_announced_in_a_later_pmt_is_read_without_warning() {
    let mut mux = TsMux::new(false);
    mux.psi(&[(0x03, 0x1100)]);
    let a: Vec<u8> = [mp2_frame(0), mp2_frame(1)].concat();
    mux.pes(0x1100, &pes(0xC0, Some(90_000), None, &a, true));
    // version 1 keeps 0x1100 as it was and announces a second audio PID
    mux.section(0x100, &pmt_section(1, true, &[(0x03, 0x1100), (0x03, 0x1200)]));
    let b: Vec<u8> = [mp2_frame(2), mp2_frame(3)].concat();
    mux.pes(0x1200, &pes(0xC0, Some(90_000 + 8640), None, &b, true));
    let f = open(&mux.out).unwrap();
    let late = f.streams.iter().find(|s| s.id == StreamId::Pid(0x1200)).expect("late audio PID");
    assert!(!late.units.is_empty(), "the late stream has units");
    assert!(f.warnings.iter().all(|w| !w.contains("program map table")), "{:?}", f.warnings);
}

#[test]
fn pmt_not_yet_applicable_is_ignored() {
    let mut mux = TsMux::new(false);
    let pat = [0x00, 0xB0, 13, 0, 1, 0xC1, 0, 0, 0, 1, 0xE1, 0x00];
    mux.section(0, &pat);
    // current_next_indicator 0: describes a future table, must not be used
    mux.section(0x100, &pmt_section(3, false, &[(0x03, 0x1200)]));
    mux.section(0x100, &pmt_section(0, true, &[(0x03, 0x1100)]));
    let a: Vec<u8> = [mp2_frame(0), mp2_frame(1)].concat();
    mux.pes(0x1100, &pes(0xC0, Some(90_000), None, &a, true));
    let f = open(&mux.out).unwrap();
    assert_eq!(f.streams.len(), 1);
    assert_eq!(f.streams[0].id, StreamId::Pid(0x1100));
    assert!(f.warnings.is_empty(), "{:?}", f.warnings);
}

#[test]
fn a_bad_crc_on_the_current_pmt_version_is_reported() {
    let mut mux = TsMux::new(false);
    mux.psi(&[(0x03, 0x1100)]);
    mux.section(0x100, &pmt_section(0, true, &[(0x03, 0x1100)]));
    // A short PSI section is placed at the end of its stuffed packet, so the final byte is CRC.
    if let Some(last) = mux.out.last_mut() {
        *last ^= 1;
    }
    mux.pes(0x1100, &pes(0xC0, Some(90_000), None, &mp2_frame(0), true));
    let f = open(&mux.out).unwrap();
    assert!(f.warnings.iter().any(|w| w == "1 PSI section(s) with bad CRC"), "{:?}", f.warnings);
}

#[test]
fn a_pmt_for_another_program_on_the_same_pid_is_ignored() {
    let mut mux = TsMux::new(false);
    let pat = [0x00, 0xB0, 13, 0, 1, 0xC1, 0, 0, 0, 1, 0xE1, 0x00];
    mux.section(0, &pat);
    // The other program deliberately has the same PMT version and arrives first.
    mux.section(0x100, &pmt_section_for(2, 0, true, 0x102, &[(0x03, 0x1200)]));
    mux.section(0x100, &pmt_section_for(1, 0, true, 0x101, &[(0x03, 0x1100)]));
    mux.pcr(0x101, 1000);
    mux.pcr(0x101, 2000);
    mux.pcr(0x102, 50_000);
    mux.pes(0x1100, &pes(0xC0, Some(90_000), None, &mp2_frame(0), true));
    let f = open(&mux.out).unwrap();
    assert_eq!(f.program, Some(1));
    assert_eq!(f.streams.len(), 1);
    assert_eq!(f.streams[0].id, StreamId::Pid(0x1100));
    assert_eq!(f.pcr_range, Some((1000 * 300, 2000 * 300)));
}

#[test]
fn hevc_several_access_units_in_one_pes_are_separate_units() {
    let aud = nal(&[0x46, 0x01], &[0x50]);
    let idr = [aud.clone(), slice(&[0x26, 0x01], 0x80, 300)].concat();
    // TRAIL_N picture: sub-layer non-reference
    let trail_n = [aud.clone(), slice(&[0x00, 0x01], 0x80, 300)].concat();
    let trail_r = [aud, slice(&[0x02, 0x01], 0x80, 200)].concat();
    let mut mux = TsMux::new(false);
    mux.psi(&[(0x24, 0x1011)]);
    mux.pes(0x1011, &pes(0xE0, Some(90_000), None, &idr, false));
    mux.pes(0x1011, &pes(0xE0, Some(93_600), None, &[trail_n.clone(), trail_r.clone()].concat(), false));
    let f = open(&mux.out).unwrap();
    let s = &f.streams[0];
    assert_eq!(s.codec, Codec::Hevc);
    assert_eq!(s.units.iter().map(|u| u.pts).collect::<Vec<_>>(), [Some(90_000), Some(93_600), None]);
    assert_eq!(s.units.iter().map(|u| u.key).collect::<Vec<_>>(), [true, false, false]);
    assert_eq!(s.units.iter().map(|u| u.disposable).collect::<Vec<_>>(), [false, true, false]);
    assert_eq!(f.read_unit(&mux.out, 0, 1).unwrap(), trail_n);
    assert_eq!(f.read_unit(&mux.out, 0, 2).unwrap(), trail_r);
}

fn adts_frame(k: u8) -> Vec<u8> {
    let mut v = vec![0xFF, 0xF1, 0x50, 0x80, 0x0C, 0x9F, 0xFC];
    v.extend([k; 93]);
    v
}

#[test]
fn non_pes_payload_is_dropped_until_the_next_unit_start() {
    // a unit start whose payload is not a PES header, then continuation packets that happen to
    // hold ADTS frames: nothing of it may become a unit
    let mut mux = TsMux::new(false);
    mux.psi(&[(0x0F, 0x1100)]);
    mux.packet(0x1100, true, &[0x55; 184]);
    for k in 0..10 {
        mux.packet(0x1100, false, &adts_frame(k));
    }
    let f = open(&mux.out).unwrap();
    assert_eq!(f.streams.first().map(|s| s.units.len()), Some(0));
    // a real PES packet afterwards is indexed again
    let mut mux2 = TsMux::new(false);
    mux2.psi(&[(0x0F, 0x1100)]);
    mux2.packet(0x1100, true, &[0x55; 184]);
    mux2.packet(0x1100, false, &adts_frame(1));
    mux2.pes(0x1100, &pes(0xC0, Some(9000), None, &adts_frame(2), true));
    let f = open(&mux2.out).unwrap();
    let u = &f.streams[0].units;
    assert_eq!(u.len(), 1);
    assert_eq!(u[0].pts, Some(9000));
}

#[test]
fn adaptation_field_only_unit_start_keeps_the_pes_in_progress() {
    let mut mux = TsMux::new(false);
    mux.psi(&[(0x03, 0x1100)]);
    let data = pes(0xC0, Some(9000), None, &[mp2_frame(0), mp2_frame(1)].concat(), true);
    mux.packet(0x1100, true, &data[..184]);
    // PUSI set, adaptation field only (no payload)
    let cc = mux.cc.get(&0x1100).copied().unwrap_or(0);
    let mut af = vec![0x47, 0x40 | 0x11, 0x00, 0x20 | cc, 183, 0x00];
    af.resize(188, 0xFF);
    mux.out.extend(af);
    for chunk in data[184..].chunks(184) {
        mux.packet(0x1100, false, chunk);
    }
    let f = open(&mux.out).unwrap();
    let s = &f.streams[0];
    assert_eq!(s.units.len(), 2);
    assert_eq!(s.units[0].pts, Some(9000));
    assert_eq!(f.read_unit(&mux.out, 0, 1).unwrap(), mp2_frame(1));
}

#[test]
fn oversized_unit_is_refused_without_reserving_it() {
    let f = File {
        format: Format::Ts { packet_size: 188, sync_offset: 0 },
        streams: vec![Stream {
            id: StreamId::Pid(0x100),
            stream_type: 0x1B,
            codec: Codec::H264,
            language: None,
            units: vec![Unit { pts: None, dts: None, key: true, disposable: false, size: u32::MAX, pos: 0, offset: 0, picture: None }],
            lpcm: None,
            opus: None,
            av1c: None,
            pes_packets: 0,
            skipped_bytes: 0,
        }],
        program: None,
        pcr_range: None,
        warnings: Vec::new(),
    };
    assert!(matches!(f.read_unit(&Vec::<u8>::new(), 0, 0), Err(Error::Invalid(_))));
}

/// A `ByteSource` that counts the bytes requested through `read_at`.
struct Counting<'a> {
    data: &'a [u8],
    read: std::cell::Cell<u64>,
}

impl ByteSource for Counting<'_> {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        self.read.set(self.read.get() + buf.len() as u64);
        self.data.read_at(offset, buf)
    }
}

#[test]
fn bad_adaptation_fields_do_not_amplify_reads() {
    // aligned packets whose adaptation_field_length (255) overruns the packet: the packet grid is
    // intact, so this must cost one pass over the file, not one block read per packet
    let mut data = Vec::new();
    for _ in 0..3000 {
        data.extend([0x47, 0x11, 0x00, 0x30]);
        data.extend(std::iter::repeat_n(0xFF, 184));
    }
    let src = Counting { data: &data, read: Default::default() };
    let f = open(&src).unwrap();
    assert!(f.warnings.iter().any(|w| w.contains("adaptation field")), "{:?}", f.warnings);
    assert!(!f.warnings.iter().any(|w| w.contains("lost packet sync")), "{:?}", f.warnings);
    let read = src.read.get();
    assert!(read <= 4 * data.len() as u64, "read {read} bytes of a {}-byte file", data.len());
}

#[test]
fn garbage_without_sync_does_not_amplify_reads() {
    // a sync byte every 189 bytes: five-in-a-row never lines up, every 0x47 is a false candidate
    let mut data = Vec::new();
    for _ in 0..3000 {
        data.extend([0x47]);
        data.extend(std::iter::repeat_n(0x11, 188));
    }
    let head: Vec<u8> = (0..188 * 8).map(|i| if i % 188 == 0 { 0x47 } else { 0 }).collect();
    let mut all = head;
    all.extend(data);
    let src = Counting { data: &all, read: Default::default() };
    let f = open(&src).unwrap();
    assert!(f.warnings.iter().any(|w| w.contains("lost packet sync")), "{:?}", f.warnings);
    let read = src.read.get();
    assert!(read <= 4 * all.len() as u64, "read {read} bytes of a {}-byte file", all.len());
}

#[test]
fn transport_stream_resyncs_after_garbage() {
    const BLOCK_PACKETS: usize = 4096;
    for m2ts in [false, true] {
        let ps = if m2ts { 192 } else { 188 };
        // garbage in front of the stream (shorter than 8 packets) and, at a few places around the
        // first block boundary, between two frames; lengths that are not a multiple of the packet
        for (delta, glen) in [(0usize, 100usize), (1, 37), (2, 188), (3, 301), (5, 5), (8, 1000)] {
            let edge = (BLOCK_PACKETS - delta) * ps;
            let mut mux = TsMux::new(m2ts);
            mux.out.extend([0x11, 0x47, 0x22]); // garbage prefix with a lone 0x47
            mux.psi(&[(0x02, 0x1011)]);
            let mut expect = Vec::new();
            let mut placed = false;
            let mut k = 0usize;
            while k < 3000 || !placed {
                if !placed && mux.out.len() >= edge {
                    // garbage between two PES packets, with lone sync bytes inside
                    let mut g: Vec<u8> = (0..glen).map(|i| 0x10 + (i % 7) as u8).collect();
                    if let Some(b) = g.get_mut(3) {
                        *b = 0x47;
                    }
                    mux.out.extend(g);
                    placed = true;
                }
                let f = mpeg2_frame(if k == 0 { 1 } else { 2 }, (k % 1000) as u16, false, 40 + k % 300);
                mux.pes(0x1011, &pes(0xE0, Some(90_000 + 3600 * k as i64), None, &f, false));
                expect.push(f);
                k += 1;
            }
            assert!(mux.out.len() > (BLOCK_PACKETS + 4) * ps, "stream must cross a block boundary");
            let data = mux.out;
            let f = open(&data).unwrap();
            assert!(f.warnings.iter().any(|w| w.contains("lost packet sync")), "{:?}", f.warnings);
            let v = f.find(Kind::Video, |_| true).unwrap();
            let s = &f.streams[v];
            assert_eq!(s.units.len(), expect.len(), "m2ts {m2ts} delta {delta} glen {glen}");
            for (i, fr) in expect.iter().enumerate() {
                assert_eq!(&f.read_unit(&data, v, i).unwrap(), fr, "unit {i} (m2ts {m2ts} delta {delta} glen {glen})");
                assert_eq!(s.units[i].pts, Some(90_000 + 3600 * i as i64));
            }
        }
    }
}

/// An in-memory [`IndexStore`] that counts what it is asked, and serves only the thread that made
/// it: other tests open files while it is registered, and they neither find nor save anything in
/// it.
struct CountingStore {
    thread: std::thread::ThreadId,
    kept: std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>,
    loads: std::sync::atomic::AtomicUsize,
    saves: std::sync::atomic::AtomicUsize,
}

impl CountingStore {
    fn new() -> Self {
        CountingStore { thread: std::thread::current().id(), kept: Default::default(), loads: Default::default(), saves: Default::default() }
    }

    fn counts(&self) -> (usize, usize) {
        (self.loads.load(std::sync::atomic::Ordering::SeqCst), self.saves.load(std::sync::atomic::Ordering::SeqCst))
    }

    /// Changes the one index it keeps.
    fn change(&self, f: impl FnOnce(&mut Vec<u8>)) {
        let mut kept = self.kept.lock().unwrap();
        assert_eq!(kept.len(), 1);
        f(kept.values_mut().next().unwrap());
    }
}

impl IndexStore for CountingStore {
    fn load(&self, key: &str) -> Option<Vec<u8>> {
        if std::thread::current().id() != self.thread {
            return None;
        }
        self.loads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.kept.lock().unwrap().get(key).cloned()
    }
    fn save(&self, key: &str, index: &[u8]) {
        if std::thread::current().id() != self.thread {
            return;
        }
        self.saves.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.kept.lock().unwrap().insert(key.to_owned(), index.to_vec());
    }
}

/// Held by each test that registers a store: one store serves the whole process.
static STORE_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Bytes in memory with a content version, as a file on disk has one, so the store is used for
/// them (a plain buffer has none, and is scanned at every open).
struct Versioned<'a>(&'a [u8]);

impl ByteSource for Versioned<'_> {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        self.0.read_at(offset, buf)
    }
    fn content_version(&self) -> Option<Vec<u8>> {
        Some(vec![1])
    }
}

/// A store registered for as long as this lives: dropping it (at the end of a scope, or when an
/// assertion fails) registers again the store that was registered before.
struct Registered(Option<std::sync::Arc<dyn IndexStore>>);

impl Registered {
    fn new(store: std::sync::Arc<dyn IndexStore>) -> Self {
        let before = index_store::index_store();
        set_index_store(Some(store));
        Registered(before)
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        set_index_store(self.0.take());
    }
}

/// A file's index is saved to the registered store after a scan and taken from it at the next
/// open, which gives the same `File` as a scan, its warnings too. A saved index whose units do not
/// start at their stream's packets in the file, or that was damaged in the store, is not used: the
/// file is scanned again and saved again. For a transport stream (192-byte packets, garbage that
/// loses sync once), a program stream, and a transport stream of Opus (with a trim), AV1 and
/// MPEG-4 Part 2. A buffer without a content version does not use the store.
#[test]
fn an_index_store_keeps_the_scan() {
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut mux = TsMux::new(true);
    mux.psi(&[(0x02, 0x1011), (0x03, 0x1100)]);
    for k in 0..40u16 {
        if k == 20 {
            mux.out.extend([0x11, 0x47, 0x22]);
        }
        let f = mpeg2_frame(if k % 10 == 0 { 1 } else { 2 }, k % 10, k % 3 == 1, 300 + 37 * k as usize);
        mux.pes(0x1011, &pes(0xE0, Some(90_000 + 3600 * k as i64), None, &f, false));
        mux.pes(0x1100, &pes(0xC0, Some(90_000 + 2160 * k as i64), None, &mp2_frame(k as u8), true));
    }
    let ts = mux.out;
    let ps = work_tests::big_program_stream(false, 40).0;
    for (data, loses_sync) in [(ts, true), (ps, false), (opus_av1_mpeg4::seed(), false)] {
        let reference = open(&data).unwrap();
        let expected = format!("{reference:?}");
        assert!(reference.streams.iter().all(|s| !s.units.is_empty()), "{expected}");
        if loses_sync {
            assert!(reference.warnings.iter().any(|w| w.contains("lost packet sync")), "{:?}", reference.warnings);
        }
        let store = std::sync::Arc::new(CountingStore::new());
        let registered = Registered::new(store.clone());
        let versioned = Versioned(&data);
        // Scanned and saved; then taken from the store: the same file.
        assert_eq!(format!("{:?}", open(&versioned).unwrap()), expected);
        assert_eq!(store.counts(), (1, 1));
        assert_eq!(format!("{:?}", open(&versioned).unwrap()), expected);
        assert_eq!(store.counts(), (2, 1));
        // A buffer without a content version is scanned, and the store is not asked.
        assert_eq!(format!("{:?}", open(&data).unwrap()), expected);
        assert_eq!(store.counts(), (2, 1));
        // A unit moved off its packet (an index saved whole, its checksum matching): scanned again,
        // and saved again.
        store.change(|saved| {
            let mut file = index_store::decode(saved, data.len() as u64).unwrap();
            file.streams[0].units[0].pos += 1;
            *saved = index_store::encode(&file, data.len() as u64).unwrap();
        });
        assert_eq!(format!("{:?}", open(&versioned).unwrap()), expected);
        assert_eq!(store.counts(), (3, 2));
        assert_eq!(format!("{:?}", open(&versioned).unwrap()), expected);
        assert_eq!(store.counts(), (4, 2));
        // An index damaged in the store (its checksum does not match): scanned again, and saved again.
        store.change(|saved| {
            let middle = saved.len() / 2;
            saved[middle] ^= 0x10;
        });
        assert_eq!(format!("{:?}", open(&versioned).unwrap()), expected);
        assert_eq!(store.counts(), (5, 3));
        assert_eq!(format!("{:?}", open(&versioned).unwrap()), expected);
        assert_eq!(store.counts(), (6, 3));
        drop(registered);
    }
}

/// The index of `data` is saved, then changed in the store by `change` and saved whole (its checksum
/// matches): the next open does not use it, but scans the file again and saves that index.
fn scanned_again_after(data: &[u8], change: impl FnOnce(&mut File)) {
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let scanned = open(data).unwrap();
    let store = std::sync::Arc::new(CountingStore::new());
    let registered = Registered::new(store.clone());
    let versioned = Versioned(data);
    assert_eq!(format!("{:?}", open(&versioned).unwrap()), format!("{scanned:?}"));
    store.change(|saved| {
        let mut file = scanned.clone();
        change(&mut file);
        assert_ne!(format!("{file:?}"), format!("{scanned:?}"));
        *saved = index_store::encode(&file, data.len() as u64).unwrap();
    });
    assert_eq!(format!("{:?}", open(&versioned).unwrap()), format!("{scanned:?}"));
    assert_eq!(store.counts(), (2, 2));
    assert_eq!(format!("{:?}", open(&versioned).unwrap()), format!("{scanned:?}"));
    assert_eq!(store.counts(), (3, 2));
    drop(registered);
}

/// An offset a packet can hold, but past what the unit's own packet holds after its PES header: a
/// read of the unit would give bytes of the packets after it.
#[test]
fn a_saved_unit_past_its_transport_stream_packet_is_not_used() {
    scanned_again_after(&hostile::ts_seed(false), |f| f.streams[0].units[0].offset = 183);
}

#[test]
fn a_saved_unit_past_its_program_stream_packet_is_not_used() {
    scanned_again_after(&hostile::ps_seed(), |f| f.streams[0].units[0].offset = 60_000);
}

/// Both are private stream 1: a read of the LPCM unit would skip the AC-3 packet and give the bytes
/// of a later LPCM packet.
#[test]
fn a_saved_lpcm_unit_at_an_ac3_packet_is_not_used() {
    scanned_again_after(&hostile::ps_seed(), |f| {
        let first = |codec: Codec| f.streams.iter().position(|s| s.codec == codec).unwrap();
        let (ac3, lpcm) = (first(Codec::Ac3), first(Codec::LpcmDvd));
        f.streams[lpcm].units[0].pos = f.streams[ac3].units[0].pos;
    });
}

#[test]
fn a_saved_program_stream_without_streams_is_not_used() {
    scanned_again_after(&hostile::ps_seed(), |f| f.streams.clear());
}

/// Its packets and stream ids are those of the file; only the format differs.
#[test]
fn a_saved_mpeg1_index_of_an_mpeg2_program_stream_is_not_used() {
    scanned_again_after(&hostile::ps_seed(), |f| f.format = Format::Ps { mpeg1: true });
}

/// 100 MPEG-2 frames of about 2 KiB, a PES packet each; frame `edited`'s PTS is `shift` ticks later
/// than the others' 3600-tick steps.
fn spread_packets(edited: u16, shift: i64, bounded: bool) -> impl Iterator<Item = Vec<u8>> {
    (0..100u16).map(move |k| {
        let f = mpeg2_frame(if k % 10 == 0 { 1 } else { 2 }, k % 10, false, 2000);
        let pts = 90_000 + 3600 * i64::from(k) + if k == edited { shift } else { 0 };
        pes(0xE0, Some(pts), None, &f, bounded)
    })
}

/// A transport stream of [`spread_packets`].
fn spread_frames(edited: u16, shift: i64) -> Vec<u8> {
    let mut mux = TsMux::new(false);
    mux.psi(&[(0x02, 0x1011)]);
    for packet in spread_packets(edited, shift, false) {
        mux.pes(0x1011, &packet);
    }
    mux.out
}

/// A program stream of [`spread_packets`], a pack each.
fn spread_program_frames(edited: u16, shift: i64) -> Vec<u8> {
    let mut out = Vec::new();
    for packet in spread_packets(edited, shift, true) {
        out.extend(ps_pack());
        out.extend(packet);
    }
    out.extend([0, 0, 1, 0xB9]);
    out
}

/// A file on disk whose index was saved, then edited in the middle: one frame's PTS changed, its
/// length and its first and last 64 KiB as they were, its modification time not. An open then
/// gives what a scan of the edited file gives, not the saved index, through a `std::fs::File` and a
/// [`crate::FileReader`] opened each time and through a `FileReader` kept open over the edit. The
/// readers take the index from the store before the edit, and that of the edited file after it. So
/// does the `std::fs::File` on Unix; elsewhere it does not use the store.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_file_edited_in_the_middle_is_not_taken_from_the_store() {
    use std::time::{Duration, SystemTime};
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = spread_frames(50, 0);
    let after = spread_frames(50, 1800);
    assert_eq!(before.len(), after.len());
    let window = 64 * 1024;
    let changed: Vec<usize> = (0..before.len()).filter(|&i| before[i] != after[i]).collect();
    assert!(!changed.is_empty() && changed.iter().all(|&i| i >= window && i < before.len() - window), "{changed:?}");
    let scan_before = format!("{:?}", open(&before).unwrap());
    let scan_after = format!("{:?}", open(&after).unwrap());
    assert_ne!(scan_before, scan_after);
    let dir = craft_media_testkit::private_dir("mpegts-index-store-edit");
    let path = dir.join("edited.ts");
    let write = |bytes: &[u8], modified: u64| {
        std::fs::write(&path, bytes).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(modified)).unwrap();
    };
    let edited = |stored: bool, open_file: &dyn Fn() -> String| {
        let store = std::sync::Arc::new(CountingStore::new());
        let registered = Registered::new(store.clone());
        let counts = |loads, saves| assert_eq!(store.counts(), if stored { (loads, saves) } else { (0, 0) });
        // Scanned and saved, then taken from the store.
        assert_eq!(open_file(), scan_before);
        counts(1, 1);
        assert_eq!(open_file(), scan_before);
        counts(2, 1);
        // Edited in the middle: what a scan of the edited file gives, saved and then taken from
        // the store too.
        write(&after, 1_700_000_000);
        assert_eq!(open_file(), scan_after);
        counts(3, 2);
        assert_eq!(open_file(), scan_after);
        counts(4, 2);
        drop(registered);
    };
    write(&before, 1_600_000_000);
    edited(cfg!(unix), &|| format!("{:?}", open(&std::fs::File::open(&path).unwrap()).unwrap()));
    write(&before, 1_600_000_000);
    edited(true, &|| format!("{:?}", open(&crate::FileReader::open(&path).unwrap()).unwrap()));
    write(&before, 1_600_000_000);
    let reader = crate::FileReader::open(&path).unwrap();
    edited(true, &|| format!("{:?}", open(&reader).unwrap()));
    drop(reader);
    std::fs::remove_dir_all(&dir).ok();
}

/// Two files on disk that differ in the middle only (the PTS of frame 50), with the same length and
/// times. Each is opened twice, the first one first: every open gives what a scan of its own file
/// gives, not the other's times. Through a [`crate::FileReader`] each keeps an index of its own in
/// the store. A `std::fs::File` can tell itself from another on Unix only: elsewhere it does not
/// use the store.
#[cfg(not(target_arch = "wasm32"))]
fn alike_files_keep_their_own_index(name: &str, files: [Vec<u8>; 2]) {
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let [a, b] = &files;
    assert_eq!(a.len(), b.len());
    let window = 64 * 1024;
    let changed: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
    assert!(!changed.is_empty() && changed.iter().all(|&i| i >= window && i < a.len() - window), "{changed:?}");
    let dir = craft_media_testkit::private_dir(name);
    let paths = [dir.join("a.bin"), dir.join("b.bin")];
    for (path, bytes) in paths.iter().zip(&files) {
        crate::file::tests::write_with_equal_times(path, bytes);
    }
    let opened_twice = |stored: bool, open_file: &dyn Fn(&std::path::Path) -> File| {
        let store = std::sync::Arc::new(CountingStore::new());
        let registered = Registered::new(store.clone());
        for ((path, bytes), pts) in paths.iter().zip(&files).zip([270_000, 271_800]) {
            let scan = format!("{:?}", open(bytes).unwrap());
            for _ in 0..2 {
                let file = open_file(path);
                assert_eq!(file.streams[0].units[50].pts, Some(pts));
                assert_eq!(format!("{file:?}"), scan);
            }
        }
        assert_eq!(store.counts(), if stored { (4, 2) } else { (0, 0) });
        drop(registered);
    };
    opened_twice(true, &|path| open(&crate::FileReader::open(path).unwrap()).unwrap());
    opened_twice(cfg!(unix), &|path| open(&std::fs::File::open(path).unwrap()).unwrap());
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn alike_transport_streams_keep_their_own_index() {
    alike_files_keep_their_own_index("mpegts-index-store-alike-ts", [spread_frames(50, 0), spread_frames(50, 1800)]);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn alike_program_streams_keep_their_own_index() {
    alike_files_keep_their_own_index("mpegts-index-store-alike-ps", [spread_program_frames(50, 0), spread_program_frames(50, 1800)]);
}

/// An index saved in the form before this one, from a scan that gave another offset to the first
/// audio frame after a PES header split across two packets (they differ by the 9 bytes of the
/// header in the second one): whole, and it fits the file, but the frame reads from another place.
/// The file is scanned again and its index saved anew.
#[test]
fn an_index_saved_in_an_earlier_form_is_not_used() {
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut mux = TsMux::new(false);
    mux.psi(&[(0x03, 0x1100)]);
    let first = pes(0xC0, Some(3600), None, &mp2_frame(1), true);
    mux.packet(0x1100, true, &first[..5]);
    let mut rest = &first[5..];
    while !rest.is_empty() {
        let n = mux.packet(0x1100, false, rest);
        rest = &rest[n..];
    }
    mux.pes(0x1100, &pes(0xC0, Some(7200), None, &mp2_frame(2), true));
    let data = mux.out;
    let mut file = open(&data).unwrap();
    let scanned = format!("{file:?}");
    file.streams[0].units[0].offset ^= 9;
    let mut earlier = index_store::encode(&file, data.len() as u64).unwrap();
    assert!(index_store::fits(&file, file.format, &data), "only the version tells");
    earlier[..8].copy_from_slice(b"CMTSIX02");
    earlier.truncate(earlier.len() - 8);
    index_store::seal(&mut earlier);
    let store = std::sync::Arc::new(CountingStore::new());
    let registered = Registered::new(store.clone());
    let versioned = Versioned(&data);
    open(&versioned).unwrap();
    store.change(|saved| *saved = earlier);
    assert_eq!(format!("{:?}", open(&versioned).unwrap()), scanned);
    assert_eq!(store.counts(), (2, 2));
    assert_eq!(format!("{:?}", open(&versioned).unwrap()), scanned);
    assert_eq!(store.counts(), (3, 2));
    drop(registered);
}

/// A file written while it is read: `before` with content version 1 until a read reaches between
/// its first and last 64 KiB, then `after` with content version 2.
struct EditedWhileRead<'a> {
    before: &'a [u8],
    after: &'a [u8],
    edited: std::sync::atomic::AtomicBool,
}

impl ByteSource for EditedWhileRead<'_> {
    fn len(&self) -> u64 {
        self.before.len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let window = 64 * 1024;
        if offset + buf.len() as u64 > window && offset < self.len() - window {
            self.edited.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let bytes = if self.edited.load(std::sync::atomic::Ordering::SeqCst) { self.after } else { self.before };
        bytes.read_at(offset, buf)
    }
    fn content_version(&self) -> Option<Vec<u8>> {
        Some(vec![if self.edited.load(std::sync::atomic::Ordering::SeqCst) { 2 } else { 1 }])
    }
}

/// A file edited in the middle during the scan of an open (its content version changing with it)
/// gives what the scan read, and that is not saved under the key of the file before the edit: when
/// the file is back as it was, with the content version it had (a copy that keeps its times), an
/// open gives what a scan of it gives, not the index of the edited bytes.
#[test]
fn a_file_edited_during_the_scan_is_not_saved() {
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = spread_frames(50, 0);
    let after = spread_frames(50, 1800);
    assert_eq!(before.len(), after.len());
    let scan_before = format!("{:?}", open(&before).unwrap());
    let scan_after = format!("{:?}", open(&after).unwrap());
    assert_ne!(scan_before, scan_after);
    let store = std::sync::Arc::new(CountingStore::new());
    let registered = Registered::new(store.clone());
    let edited = EditedWhileRead { before: &before, after: &after, edited: Default::default() };
    assert_eq!(format!("{:?}", open(&edited).unwrap()), scan_after);
    assert!(edited.edited.load(std::sync::atomic::Ordering::SeqCst));
    // Back as it was: scanned and saved, then taken from the store.
    assert_eq!(format!("{:?}", open(&Versioned(&before)).unwrap()), scan_before);
    assert_eq!(format!("{:?}", open(&Versioned(&before)).unwrap()), scan_before);
    assert_eq!(store.counts(), (3, 1));
    drop(registered);
}

/// A file that is `before` with content version 1 until `edited` is set, then `after` with content
/// version `after_version`.
struct EditedBetweenReads<'a> {
    before: &'a [u8],
    after: &'a [u8],
    after_version: Option<Vec<u8>>,
    edited: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl EditedBetweenReads<'_> {
    fn is_edited(&self) -> bool {
        self.edited.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn bytes(&self) -> &[u8] {
        if self.is_edited() { self.after } else { self.before }
    }
}

impl ByteSource for EditedBetweenReads<'_> {
    fn len(&self) -> u64 {
        self.bytes().len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        self.bytes().read_at(offset, buf)
    }
    fn content_version(&self) -> Option<Vec<u8>> {
        if self.is_edited() { self.after_version.clone() } else { Some(vec![1]) }
    }
}

/// A [`CountingStore`] during whose load the file is edited: once `edits` is set, the next index it
/// finds is given back only after `edited` is set.
struct EditingStore {
    store: CountingStore,
    edits: std::sync::atomic::AtomicBool,
    edited: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl IndexStore for EditingStore {
    fn load(&self, key: &str) -> Option<Vec<u8>> {
        let found = self.store.load(key)?;
        if self.edits.swap(false, std::sync::atomic::Ordering::SeqCst) {
            self.edited.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        Some(found)
    }
    fn save(&self, key: &str, index: &[u8]) {
        self.store.save(key, index);
    }
}

/// The file `before` becomes `after`, its content version changing with it, while the store loads
/// its index: the open gives what a scan of `after` gives. That is saved under the key of `after`,
/// or not at all when the source can no longer tell its version; the index of `before` stays.
fn edited_during_the_load(before: &[u8], after: &[u8]) {
    use std::sync::atomic::Ordering::SeqCst;
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let scan_before = format!("{:?}", open(before).unwrap());
    let scan_after = format!("{:?}", open(after).unwrap());
    assert_ne!(scan_before, scan_after);
    for after_version in [Some(vec![2]), None] {
        let versioned = after_version.is_some();
        let edited = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let source = EditedBetweenReads { before, after, after_version, edited: edited.clone() };
        let store = std::sync::Arc::new(EditingStore { store: CountingStore::new(), edits: Default::default(), edited: edited.clone() });
        let registered = Registered::new(store.clone());
        // Scanned and saved, then taken from the store.
        assert_eq!(format!("{:?}", open(&source).unwrap()), scan_before);
        assert_eq!(format!("{:?}", open(&source).unwrap()), scan_before);
        assert_eq!(store.store.counts(), (2, 1));
        // Edited during the load.
        store.edits.store(true, SeqCst);
        assert_eq!(format!("{:?}", open(&source).unwrap()), scan_after);
        assert!(edited.load(SeqCst));
        assert_eq!(store.store.counts(), (3, if versioned { 2 } else { 1 }));
        // The next open of either takes its own index from the store.
        assert_eq!(format!("{:?}", open(&source).unwrap()), scan_after);
        edited.store(false, SeqCst);
        assert_eq!(format!("{:?}", open(&source).unwrap()), scan_before);
        assert_eq!(store.store.counts(), if versioned { (5, 2) } else { (4, 1) });
        drop(registered);
    }
}

/// One frame's PTS edited in the middle of a transport stream while the store loads its index.
#[test]
fn a_transport_stream_edited_during_the_load_is_scanned() {
    let (before, after) = (spread_frames(50, 0), spread_frames(50, 1800));
    assert_eq!(before.len(), after.len());
    edited_during_the_load(&before, &after);
}

/// One frame's PTS edited in the middle of a program stream while the store loads its index.
#[test]
fn a_program_stream_edited_during_the_load_is_scanned() {
    let (before, after) = (spread_program_frames(50, 0), spread_program_frames(50, 1800));
    assert_eq!(before.len(), after.len());
    edited_during_the_load(&before, &after);
}

/// A transport stream replaced by a program stream while the store loads its index is scanned as a
/// program stream: its format is read again, with the rest.
#[test]
fn a_file_replaced_during_the_load_is_scanned_in_its_new_format() {
    edited_during_the_load(&spread_frames(50, 0), &spread_program_frames(50, 0));
}

/// A file replaced twice: `files[0]` until `edited` is set, then `files[1]` until its last bytes are
/// read, then `files[2]`, each with a content version of its own.
struct ReplacedTwice<'a> {
    files: [&'a [u8]; 3],
    edited: std::sync::Arc<std::sync::atomic::AtomicBool>,
    replaced: std::sync::atomic::AtomicBool,
}

impl ReplacedTwice<'_> {
    fn at(&self) -> usize {
        use std::sync::atomic::Ordering::SeqCst;
        if self.replaced.load(SeqCst) { 2 } else { usize::from(self.edited.load(SeqCst)) }
    }
}

impl ByteSource for ReplacedTwice<'_> {
    fn len(&self) -> u64 {
        self.files[self.at()].len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let at = self.at();
        self.files[at].read_at(offset, buf)?;
        if at == 1 && offset + buf.len() as u64 == self.len() {
            self.replaced.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        Ok(())
    }
    fn content_version(&self) -> Option<Vec<u8>> {
        Some(vec![self.at() as u8 + 1])
    }
}

/// A transport stream edited while the store loads its index, and replaced by a program stream
/// while the open reads the edited one's key, is scanned as a program stream and saved as one.
#[test]
fn a_file_replaced_again_while_its_key_is_read_is_scanned_in_its_new_format() {
    use std::sync::atomic::Ordering::SeqCst;
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (before, between, after) = (spread_frames(50, 0), spread_frames(50, 1800), spread_program_frames(50, 0));
    let scan_before = format!("{:?}", open(&before).unwrap());
    let scan_after = format!("{:?}", open(&after).unwrap());
    let edited = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let source = ReplacedTwice { files: [&before, &between, &after], edited: edited.clone(), replaced: Default::default() };
    let store = std::sync::Arc::new(EditingStore { store: CountingStore::new(), edits: Default::default(), edited });
    let registered = Registered::new(store.clone());
    assert_eq!(format!("{:?}", open(&source).unwrap()), scan_before);
    store.edits.store(true, SeqCst);
    assert_eq!(format!("{:?}", open(&source).unwrap()), scan_after);
    assert!(source.replaced.load(SeqCst));
    assert_eq!(store.store.counts(), (2, 2));
    // Saved under the key of the program stream, so the next open takes it from the store.
    assert_eq!(format!("{:?}", open(&source).unwrap()), scan_after);
    assert_eq!(store.store.counts(), (3, 2));
    drop(registered);
}

/// A file written all the time, its content version another one at every look, is read again only a
/// few times: then it is scanned, and its index is not saved.
#[test]
fn a_file_written_all_the_time_is_scanned_and_not_saved() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    struct Restless<'a>(&'a [u8], AtomicUsize);
    impl ByteSource for Restless<'_> {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
            self.0.read_at(offset, buf)
        }
        fn content_version(&self) -> Option<Vec<u8>> {
            Some(self.1.fetch_add(1, SeqCst).to_le_bytes().to_vec())
        }
    }
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let data = spread_frames(50, 0);
    let expected = format!("{:?}", open(&data).unwrap());
    let store = std::sync::Arc::new(CountingStore::new());
    let registered = Registered::new(store.clone());
    let source = Restless(&data, AtomicUsize::new(0));
    assert_eq!(format!("{:?}", open(&source).unwrap()), expected);
    assert_eq!(store.counts(), (1, 0));
    assert!(source.1.load(SeqCst) <= 10, "{} looks at the version", source.1.load(SeqCst));
    drop(registered);
}
