//! Hand-built bitstreams exercising features libx264 never emits: I_PCM (CAVLC and CABAC), long-term
//! references, MMCO operations, frame_num gaps and reference list modification. Every picture consists
//! of I_PCM and P_Skip macroblocks only, so the expected output is known exactly (I_PCM samples are
//! lossless, P_Skip copies the selected reference with a zero motion vector, and deblocking cannot
//! modify samples at these QPs).

use crate::frame::{Samples, VideoFrame};
use crate::h264::decode::cabac::{Cabac, NEXT_STATE, RANGE_TAB_LPS};
use crate::h264::decode::{ChromaFormat, DecodedPicture, Decoder, Plane};
use craft_media::bitstream::{BitWriter, escape_rbsp};

const MB_W: usize = 4;
const MB_H: usize = 3;
const NMB: usize = MB_W * MB_H;

fn nal(ref_idc: u8, t: u8, rbsp: &[u8]) -> Vec<u8> {
    let mut v = vec![0, 0, 0, 1, (ref_idc << 5) | t];
    v.extend(escape_rbsp(rbsp));
    v
}

/// POC type used by the synthetic SPS: 0 (4-bit lsb), 1 (see below) or 2.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PocType {
    T0,
    /// offset_for_non_ref_pic = -3, one reference frame per cycle with offset 4
    T1,
    T2,
}

fn sps(profile: u8, max_refs: u32, gaps: bool, poc: PocType) -> Vec<u8> {
    sps_frame_num_bits(profile, max_refs, gaps, poc, 4)
}

/// `sps` with a `frame_num_bits`-bit frame_num; slices then set `Pic::frame_num_bits` to the same.
fn sps_frame_num_bits(profile: u8, max_refs: u32, gaps: bool, poc: PocType, frame_num_bits: u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_bits(profile as u32, 8);
    w.write_bits(0, 8);
    w.write_bits(30, 8);
    w.write_ue(0); // sps id
    w.write_ue(frame_num_bits - 4); // log2_max_frame_num - 4
    match poc {
        PocType::T0 => {
            w.write_ue(0);
            w.write_ue(0); // log2_max_pic_order_cnt_lsb - 4 -> 4-bit lsb
        }
        PocType::T1 => {
            w.write_ue(1);
            w.write_bit(false); // delta_pic_order_always_zero_flag
            w.write_se(-3); // offset_for_non_ref_pic
            w.write_se(0); // offset_for_top_to_bottom_field
            w.write_ue(1); // num_ref_frames_in_pic_order_cnt_cycle
            w.write_se(4);
        }
        PocType::T2 => w.write_ue(2), // output order = decoding order
    }
    w.write_ue(max_refs);
    w.write_bit(gaps);
    w.write_ue(MB_W as u32 - 1);
    w.write_ue(MB_H as u32 - 1);
    w.write_bit(true); // frame_mbs_only
    w.write_bit(true); // direct_8x8_inference
    w.write_bit(false); // cropping
    w.write_bit(false); // vui
    w.rbsp_trailing();
    nal(3, 7, &w.finish())
}

fn pps(cabac: bool, weighted: bool) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_ue(0);
    w.write_ue(0);
    w.write_bit(cabac);
    w.write_bit(false);
    w.write_ue(0); // slice groups
    w.write_ue(0); // num_ref_idx_l0_default - 1
    w.write_ue(0);
    w.write_bit(weighted); // weighted_pred
    w.write_bits(if weighted { 1 } else { 0 }, 2); // explicit weighted bi-prediction
    w.write_se(0); // pic_init_qp - 26
    w.write_se(0);
    w.write_se(0); // chroma_qp_index_offset
    w.write_bit(true); // deblocking_filter_control_present
    w.write_bit(false);
    w.write_bit(false);
    w.rbsp_trailing();
    nal(3, 8, &w.finish())
}

#[derive(Default, Clone)]
struct Pic {
    idr: bool,
    frame_num: u32,
    ref_idc: u8,
    long_term_ref: bool,
    /// ref_pic_list_modification entries (idc, value)
    mods: Vec<(u32, u32)>,
    /// MMCOs: (op, a, b) with a = difference_of_pic_nums_minus1 / long_term_pic_num /
    /// max_long_term_frame_idx_plus1 and b = long_term_frame_idx
    mmcos: Vec<(u32, u32, u32)>,
    /// Per MB: Some(samples) for I_PCM, None for P_Skip / B_Skip.
    mbs: Vec<Option<Vec<u8>>>,
    /// B slice (all B_Skip).
    b: bool,
    poc_lsb: Option<u32>,
    /// delta_pic_order_cnt[0] (POC type 1).
    poc_delta: Option<i32>,
    /// Explicit weights (luma, cb, cr) as (weight, offset) for refIdx 0 of list 0 and list 1;
    /// log2 denominators are 5 (luma) and 3 (chroma).
    wt: Option<[[(i32, i32); 3]; 2]>,
    /// first_mb_in_slice (`mbs` then lists the slice's macroblocks from there).
    first_mb: u32,
    /// Bits of frame_num (0 = the 4 bits of `sps`).
    frame_num_bits: u32,
}

impl Pic {
    fn is_p(&self) -> bool {
        !self.idr && !self.b && self.mbs.iter().any(|m| m.is_none())
    }
    fn inter(&self) -> bool {
        self.b || self.is_p()
    }
}

fn slice_header(w: &mut BitWriter, p: &Pic, cabac: bool) {
    w.write_ue(p.first_mb);
    w.write_ue(if p.b {
        6
    } else if p.is_p() {
        5
    } else {
        7
    });
    w.write_ue(0); // pps id
    w.write_bits(p.frame_num, if p.frame_num_bits == 0 { 4 } else { p.frame_num_bits });
    if p.idr {
        w.write_ue(0);
    }
    if let Some(lsb) = p.poc_lsb {
        w.write_bits(lsb, 4);
    }
    if let Some(d) = p.poc_delta {
        w.write_se(d);
    }
    if p.b {
        w.write_bit(true); // direct_spatial_mv_pred_flag
    }
    if p.inter() {
        w.write_bit(false); // num_ref_idx_override
        w.write_bit(!p.mods.is_empty());
        if !p.mods.is_empty() {
            for &(idc, v) in &p.mods {
                w.write_ue(idc);
                w.write_ue(v);
            }
            w.write_ue(3);
        }
        if p.b {
            w.write_bit(false); // no list 1 modification
        }
    }
    if let (Some(wt), true) = (p.wt, p.inter()) {
        w.write_ue(5);
        w.write_ue(3);
        for l in 0..if p.b { 2 } else { 1 } {
            w.write_bit(true);
            w.write_se(wt[l][0].0);
            w.write_se(wt[l][0].1);
            w.write_bit(true);
            for c in 1..3 {
                w.write_se(wt[l][c].0);
                w.write_se(wt[l][c].1);
            }
        }
    }
    if p.ref_idc != 0 {
        if p.idr {
            w.write_bit(false);
            w.write_bit(p.long_term_ref);
        } else {
            w.write_bit(!p.mmcos.is_empty());
            if !p.mmcos.is_empty() {
                for &(op, a, b) in &p.mmcos {
                    w.write_ue(op);
                    match op {
                        1 => w.write_ue(a),
                        2 => w.write_ue(a),
                        3 => {
                            w.write_ue(a);
                            w.write_ue(b);
                        }
                        4 => w.write_ue(a),
                        6 => w.write_ue(b),
                        _ => {}
                    }
                }
                w.write_ue(0);
            }
        }
    }
    if cabac && p.inter() {
        w.write_ue(0); // cabac_init_idc
    }
    w.write_se(0); // slice_qp_delta
    w.write_ue(0); // disable_deblocking_filter_idc
    w.write_se(0);
    w.write_se(0);
}

/// Minimal CABAC encoder (9.3.4, informative) writing into a BitWriter.
struct Enc {
    low: u32,
    range: u32,
    outstanding: u32,
    first: bool,
    ctx: [u8; 1024],
}

impl Enc {
    fn new(qp: i32, init: usize) -> Self {
        let c = Cabac::new(&[0, 0, 0, 0], 0, qp, init).unwrap();
        Enc { low: 0, range: 510, outstanding: 0, first: true, ctx: c.ctx }
    }
    fn init(&mut self) {
        self.low = 0;
        self.range = 510;
        self.outstanding = 0;
        self.first = true;
    }
    fn put(&mut self, w: &mut BitWriter, b: bool) {
        if self.first {
            self.first = false;
        } else {
            w.write_bit(b);
        }
        while self.outstanding > 0 {
            w.write_bit(!b);
            self.outstanding -= 1;
        }
    }
    fn renorm(&mut self, w: &mut BitWriter) {
        while self.range < 256 {
            if self.low < 256 {
                self.put(w, false);
            } else if self.low >= 512 {
                self.low -= 512;
                self.put(w, true);
            } else {
                self.low -= 256;
                self.outstanding += 1;
            }
            self.range <<= 1;
            self.low <<= 1;
        }
    }
    fn encode(&mut self, w: &mut BitWriter, ctx_idx: usize, bin: u32) {
        let s = self.ctx[ctx_idx] as usize;
        let lps = RANGE_TAB_LPS[s >> 1][((self.range >> 6) & 3) as usize] as u32;
        self.range -= lps;
        if bin != (s & 1) as u32 {
            self.low += self.range;
            self.range = lps;
            self.ctx[ctx_idx] = NEXT_STATE[s][1];
        } else {
            self.ctx[ctx_idx] = NEXT_STATE[s][0];
        }
        self.renorm(w);
    }
    fn terminate(&mut self, w: &mut BitWriter, bin: bool) {
        self.range -= 2;
        if bin {
            self.low += self.range;
            // EncodeFlush
            self.range = 2;
            self.renorm(w);
            self.put(w, (self.low >> 9) & 1 != 0);
            w.write_bits(((self.low >> 7) & 3) | 1, 2);
        } else {
            self.renorm(w);
        }
    }
}

fn write_pcm(w: &mut BitWriter, samples: &[u8]) {
    w.align_zero();
    w.write_bytes(samples);
}

fn slice_nal(p: &Pic, cabac: bool) -> Vec<u8> {
    let mut w = BitWriter::new();
    slice_header(&mut w, p, cabac);
    if !cabac && p.b {
        w.write_ue(NMB as u32);
        w.rbsp_trailing();
    } else if !cabac {
        let mut run = 0;
        for mb in &p.mbs {
            match mb {
                None => run += 1,
                Some(s) => {
                    if p.is_p() {
                        w.write_ue(run);
                        run = 0;
                        w.write_ue(30); // I_PCM in a P slice
                    } else {
                        w.write_ue(25);
                    }
                    write_pcm(&mut w, s);
                }
            }
        }
        if run > 0 {
            w.write_ue(run);
        }
        w.rbsp_trailing();
    } else {
        while !w.is_byte_aligned() {
            w.write_bit(true); // cabac_alignment_one_bit
        }
        let mut e = Enc::new(26, if p.inter() { 0 } else { 3 });
        let skip = |i: usize| p.mbs[i].is_none();
        for (i, mb) in p.mbs.iter().enumerate() {
            let (x, y) = (i % MB_W, i / MB_W);
            let a = if x > 0 { Some(i - 1) } else { None };
            let b = if y > 0 { Some(i - MB_W) } else { None };
            if p.inter() {
                let inc = a.map(|n| !skip(n) as usize).unwrap_or(0) + b.map(|n| !skip(n) as usize).unwrap_or(0);
                e.encode(&mut w, if p.b { 24 } else { 11 } + inc, skip(i) as u32);
            }
            if let Some(s) = mb {
                if p.is_p() {
                    e.encode(&mut w, 14, 1); // intra prefix
                    e.encode(&mut w, 17, 1); // not I_NxN
                } else {
                    // neighbours are I_PCM (not I_NxN) -> condTerm 1
                    let inc = a.is_some() as usize + b.is_some() as usize;
                    e.encode(&mut w, 3 + inc, 1);
                }
                e.terminate(&mut w, true); // I_PCM
                write_pcm(&mut w, s);
                e.init();
            }
            e.terminate(&mut w, i + 1 == NMB); // end_of_slice_flag
        }
        w.align_zero();
    }
    let t = if p.idr { 5 } else { 1 };
    nal(p.ref_idc, t, &w.finish())
}

fn random_mb(seed: &mut u32) -> Vec<u8> {
    (0..384)
        .map(|_| {
            *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (*seed >> 24) as u8
        })
        .collect()
}

/// Expected cropped planes of a picture made of PCM blocks (`None` = copy from `reference`).
fn render(mbs: &[Option<Vec<u8>>], reference: Option<&(Vec<u8>, Vec<u8>, Vec<u8>)>) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let (w, h) = (MB_W * 16, MB_H * 16);
    let (mut y, mut u, mut v) = match reference {
        Some(r) => r.clone(),
        None => (vec![0; w * h], vec![0; w * h / 4], vec![0; w * h / 4]),
    };
    for (i, mb) in mbs.iter().enumerate() {
        let Some(s) = mb else { continue };
        let (x0, y0) = ((i % MB_W) * 16, (i / MB_W) * 16);
        for r in 0..16 {
            y[(y0 + r) * w + x0..(y0 + r) * w + x0 + 16].copy_from_slice(&s[r * 16..r * 16 + 16]);
        }
        for r in 0..8 {
            let o = (y0 / 2 + r) * (w / 2) + x0 / 2;
            u[o..o + 8].copy_from_slice(&s[256 + r * 8..256 + r * 8 + 8]);
            v[o..o + 8].copy_from_slice(&s[320 + r * 8..320 + r * 8 + 8]);
        }
    }
    (y, u, v)
}

fn build_and_check(cabac: bool, threads: usize) {
    let mut seed = 99u32;
    let pcm_pic = |seed: &mut u32| (0..NMB).map(|_| Some(random_mb(seed))).collect::<Vec<_>>();
    let a = pcm_pic(&mut seed);
    let b = pcm_pic(&mut seed);
    let mixed: Vec<Option<Vec<u8>>> = (0..NMB).map(|i| if i % 3 == 1 { Some(random_mb(&mut seed)) } else { None }).collect();
    let skip = vec![None; NMB];
    let pics = vec![
        // 0: IDR, all PCM, marked long-term (LongTermFrameIdx 0)
        Pic { idr: true, frame_num: 0, ref_idc: 3, long_term_ref: true, mbs: a.clone(), ..Default::default() },
        // 1: all PCM, short-term
        Pic { frame_num: 1, ref_idc: 2, mbs: b.clone(), ..Default::default() },
        // 2: P_Skip from the long-term picture via modification idc 2 (default list would use pic 1)
        Pic { frame_num: 2, ref_idc: 2, mods: vec![(2, 0)], mbs: skip.clone(), ..Default::default() },
        // 3: frame_num gap (3, 4 missing); P_Skip from pic 2 (PicNum 2) via idc 0: 5 - (2 + 1) = 2
        Pic { frame_num: 5, ref_idc: 2, mods: vec![(0, 2)], mbs: skip.clone(), ..Default::default() },
        // 4: mixed PCM / P_Skip from pic 1 (PicNum 1: 6 - 5); MMCO 4 raises MaxLongTermFrameIdx to 2,
        //    MMCO 2 drops long-term 0, MMCO 3 makes pic 1 (difference 6 - 1 - 1 = 4) long-term index 1
        Pic { frame_num: 6, ref_idc: 2, mods: vec![(0, 4)], mmcos: vec![(4, 3, 0), (2, 0, 0), (3, 4, 1)], mbs: mixed.clone(), ..Default::default() },
        // 5: non-reference P_Skip from long-term index 1 (= pic 1)
        Pic { frame_num: 7, ref_idc: 0, mods: vec![(2, 1)], mbs: skip.clone(), ..Default::default() },
        // 6: P_Skip with the default list: short-term by descending PicNum -> pic 4 first
        Pic { frame_num: 7, ref_idc: 2, mmcos: vec![(1, 0, 0), (6, 0, 2)], mbs: skip.clone(), ..Default::default() },
        // 7: MMCO 5 picture made of PCM, then 8: P_Skip referencing it (only reference left)
        Pic { frame_num: 8, ref_idc: 2, mmcos: vec![(5, 0, 0)], mbs: pcm_pic(&mut seed), ..Default::default() },
    ];
    let mut stream = sps(if cabac { 77 } else { 66 }, 8, true, PocType::T2);
    stream.extend(pps(cabac, false));
    for p in &pics {
        stream.extend(slice_nal(p, cabac));
    }
    let after5 = Pic { frame_num: 1, ref_idc: 2, mbs: skip.clone(), ..Default::default() };
    stream.extend(slice_nal(&after5, cabac));

    // expected output
    let pa = render(&a, None);
    let pb = render(&b, None);
    let p2 = pa.clone();
    let p3 = p2.clone();
    let p4 = render(&mixed, Some(&pb));
    let p5 = pb.clone();
    let p6 = p4.clone();
    let p7 = render(&pics[7].mbs, None);
    let p8 = p7.clone();
    let expected = [pa, pb, p2, p3, p4, p5, p6, p7, p8];

    if threads == 1 {
        cross_check_ffmpeg(&stream, &expected, if cabac { "synth_cabac" } else { "synth_cavlc" });
    }
    let mut dec = Decoder::with_threads(threads);
    let mut out = dec.decode(&stream, 0).unwrap();
    out.extend(dec.flush());
    assert!(dec.take_error().is_none());
    assert_eq!(out.len(), expected.len(), "cabac={cabac}");
    for (i, (p, e)) in out.iter().zip(expected.iter()).enumerate() {
        assert_eq!((p.width as usize, p.height as usize), (MB_W * 16, MB_H * 16));
        assert!(p.y == e.0 && p.u == e.1 && p.v == e.2, "picture {i} differs (cabac={cabac}, threads={threads})");
    }
    let s = dec.stats();
    assert!(s.mb_pcm > 0 && s.frame_num_gaps == 1 && s.long_term_marks >= 3, "{s:?}");
}

type Planes3 = (Vec<u8>, Vec<u8>, Vec<u8>);

/// Validate the hand-built stream and its expected output with ffmpeg when available.
fn cross_check_ffmpeg(stream: &[u8], expected: &[Planes3], name: &str) {
    let want: Vec<u8> = expected.iter().flat_map(|(y, u, v)| y.iter().chain(u).chain(v).copied()).collect();
    cross_check_ffmpeg_raw(stream, &want, name, "yuv420p");
}

/// [`cross_check_ffmpeg`] with the expected output as raw video `want` in ffmpeg pixel format
/// `pix_fmt`.
fn cross_check_ffmpeg_raw(stream: &[u8], want: &[u8], name: &str, pix_fmt: &str) {
    let Some(ff) = craft_media_testkit::ffmpeg_or_skip(name) else { return };
    let dir = craft_media_testkit::fixtures_dir("h264");
    let src = craft_media_testkit::temp_path(&dir.join(format!("{name}.h264")));
    let dst = craft_media_testkit::temp_path(&dir.join(format!("{name}.yuv")));
    std::fs::write(&src, stream).unwrap();
    let ok = std::process::Command::new(&ff)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(&src)
        .args(["-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", pix_fmt])
        .arg(&dst)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(ok, "ffmpeg failed to decode {name}");
    let got = std::fs::read(&dst).unwrap();
    let _ = std::fs::remove_file(&src);
    let _ = std::fs::remove_file(&dst);
    let first = got.iter().zip(want).position(|(a, b)| a != b);
    assert!(got == want, "ffmpeg output differs from the expected output of {name} ({} vs {} bytes, first at byte {first:?})", got.len(), want.len());
}

#[test]
fn pcm_long_term_mmco_gaps_cavlc() {
    build_and_check(false, 1);
    build_and_check(false, 4);
}

#[test]
fn pcm_long_term_mmco_gaps_cabac() {
    build_and_check(true, 1);
    build_and_check(true, 4);
}

fn weighted_check(cabac: bool, threads: usize) {
    let mut seed = 7u32;
    let a: Vec<Option<Vec<u8>>> = (0..NMB).map(|_| Some(random_mb(&mut seed))).collect();
    let b: Vec<Option<Vec<u8>>> = (0..NMB).map(|_| Some(random_mb(&mut seed))).collect();
    let skip = vec![None; NMB];
    let wp = [[(20, 3), (5, -1), (12, 2)], [(0, 0); 3]];
    let wb = [[(40, -2), (4, 1), (9, -3)], [(30, 7), (6, 0), (2, 4)]];
    // decoding order: I (POC 0), P (POC 8), B (POC 4, both refs), non-reference weighted P_Skip (POC 12)
    let pics = [
        Pic { idr: true, frame_num: 0, ref_idc: 3, poc_lsb: Some(0), mbs: a.clone(), ..Default::default() },
        Pic { frame_num: 1, ref_idc: 2, poc_lsb: Some(8), mbs: b.clone(), wt: Some(wp), ..Default::default() },
        Pic { frame_num: 2, ref_idc: 0, poc_lsb: Some(4), b: true, mbs: skip.clone(), wt: Some(wb), ..Default::default() },
        Pic { frame_num: 2, ref_idc: 0, poc_lsb: Some(12), mbs: skip.clone(), wt: Some(wp), ..Default::default() },
    ];
    let mut stream = sps(77, 2, false, PocType::T0);
    stream.extend(pps(cabac, true));
    for p in &pics {
        stream.extend(slice_nal(p, cabac));
    }
    let pa = render(&a, None);
    let pb = render(&b, None);
    let clip = |v: i32| v.clamp(0, 255) as u8;
    let mix = |x: &[u8], y: &[u8], c: usize| -> Vec<u8> {
        let (w0, o0) = wb[0][c];
        let (w1, o1) = wb[1][c];
        let d = if c == 0 { 5 } else { 3 };
        x.iter().zip(y).map(|(&p, &q)| clip(((p as i32 * w0 + q as i32 * w1 + (1 << d)) >> (d + 1)) + ((o0 + o1 + 1) >> 1))).collect()
    };
    let single = |x: &[u8], c: usize| -> Vec<u8> {
        let (w, o) = wp[0][c];
        let d = if c == 0 { 5 } else { 3 };
        x.iter().map(|&p| clip(((p as i32 * w + (1 << (d - 1))) >> d) + o)).collect()
    };
    let pbi = (mix(&pa.0, &pb.0, 0), mix(&pa.1, &pb.1, 1), mix(&pa.2, &pb.2, 2));
    let pp = (single(&pb.0, 0), single(&pb.1, 1), single(&pb.2, 2));
    let expected = [pa, pbi, pb, pp];
    if threads == 1 {
        cross_check_ffmpeg(&stream, &expected, if cabac { "synth_wp_cabac" } else { "synth_wp_cavlc" });
    }
    let mut dec = Decoder::with_threads(threads);
    let mut out = dec.decode(&stream, 0).unwrap();
    out.extend(dec.flush());
    assert!(dec.take_error().is_none());
    assert_eq!(out.len(), 4);
    for (i, (p, e)) in out.iter().zip(expected.iter()).enumerate() {
        assert!(p.y == e.0 && p.u == e.1 && p.v == e.2, "picture {i} differs (cabac={cabac}, threads={threads})");
    }
}

#[test]
fn explicit_weighted_prediction_p_and_b_skip() {
    for cabac in [false, true] {
        weighted_check(cabac, 1);
        weighted_check(cabac, 3);
    }
}

/// POC type 1: non-reference pictures are displayed before the preceding reference picture.
#[test]
fn poc_type1_reordering() {
    for cabac in [false, true] {
        let mut seed = 5u32;
        let contents: Vec<Vec<Option<Vec<u8>>>> = (0..5).map(|_| (0..NMB).map(|_| Some(random_mb(&mut seed))).collect()).collect();
        // (frame_num, ref_idc): POCs 0, 4, 1, 8, 5
        let spec = [(0, 3), (1, 2), (2, 0), (2, 2), (3, 0)];
        let mut stream = sps(77, 2, false, PocType::T1);
        stream.extend(pps(cabac, false));
        for (i, &(frame_num, ref_idc)) in spec.iter().enumerate() {
            let p = Pic { idr: i == 0, frame_num, ref_idc, poc_delta: Some(0), mbs: contents[i].clone(), ..Default::default() };
            stream.extend(slice_nal(&p, cabac));
        }
        let expected_order = [0usize, 2, 1, 4, 3];
        let expected_poc = [0, 1, 4, 5, 8];
        for threads in [1, 2] {
            let mut dec = Decoder::with_threads(threads);
            let mut out = dec.decode(&stream, 0).unwrap();
            out.extend(dec.flush());
            assert_eq!(out.len(), 5);
            for (k, p) in out.iter().enumerate() {
                let e = render(&contents[expected_order[k]], None);
                assert_eq!(p.poc, expected_poc[k]);
                assert!(p.y == e.0 && p.u == e.1 && p.v == e.2, "output {k} (cabac={cabac})");
            }
        }
    }
}

/// A stream this decoder does not implement fails as unsupported whatever its slice headers hold
/// (#626). A 10-bit slice may code a QP below 0 (down to -12); checked against the 8-bit range
/// first, it failed as invalid, so the media pool took it for a damaged frame and rendered black
/// instead of the unreadable slate. 4:4:4 here, which stays unsupported after High 10 and 4:2:2.
#[test]
fn unsupported_stream_fails_as_unsupported_at_any_slice_qp() {
    let mut w = BitWriter::new();
    w.write_bits(244, 8); // High 4:4:4 Predictive
    w.write_bits(0, 8);
    w.write_bits(30, 8);
    w.write_ue(0); // sps id
    w.write_ue(3); // chroma_format_idc: 4:4:4
    w.write_bit(false); // separate_colour_plane
    w.write_ue(2); // bit_depth_luma - 8
    w.write_ue(2); // bit_depth_chroma - 8
    w.write_bit(false); // qpprime_y_zero_transform_bypass
    w.write_bit(false); // seq_scaling_matrix_present
    w.write_ue(0); // log2_max_frame_num - 4
    w.write_ue(2); // pic_order_cnt_type
    w.write_ue(0); // max_num_ref_frames
    w.write_bit(false); // gaps
    w.write_ue(MB_W as u32 - 1);
    w.write_ue(MB_H as u32 - 1);
    w.write_bit(true); // frame_mbs_only
    w.write_bit(true); // direct_8x8_inference
    w.write_bit(false); // cropping
    w.write_bit(false); // vui
    w.rbsp_trailing();
    let sps = nal(3, 7, &w.finish());
    // QP 26, and QP -4 (pic_init_qp 26 + slice_qp_delta -30)
    for qp_delta in [0, -30] {
        let mut w = BitWriter::new();
        w.write_ue(0); // first_mb
        w.write_ue(7); // I slice
        w.write_ue(0); // pps id
        w.write_bits(0, 4); // frame_num
        w.write_ue(0); // idr_pic_id
        w.write_bit(false); // no_output_of_prior_pics
        w.write_bit(false); // long_term_reference
        w.write_se(qp_delta);
        w.write_ue(1); // disable_deblocking_filter_idc
        w.rbsp_trailing();
        let mut stream = sps.clone();
        stream.extend(pps(false, false));
        stream.extend(nal(3, 5, &w.finish()));
        for threads in [1, 2] {
            let r = Decoder::with_threads(threads).decode(&stream, 0).map(|pics| pics.len());
            assert!(
                matches!(&r, Err(crate::h264::decode::Error::Unsupported(m)) if m.contains("chroma_format_idc 3")),
                "slice_qp_delta {qp_delta}: {r:?}"
            );
        }
    }
}

#[test]
fn avcc_accepts_generated_sps_and_pps() {
    let sps = sps(66, 4, false, PocType::T2);
    let pps = pps(false, false);
    let (sps, pps) = (&sps[4..], &pps[4..]);
    let mut avcc = vec![1, 66, 0, 30, 0xff, 0xe1];
    avcc.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    avcc.extend_from_slice(sps);
    avcc.push(1);
    avcc.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    avcc.extend_from_slice(pps);
    assert!(Decoder::from_avcc(&avcc).is_ok());
}

#[test]
fn avcc_rejects_a_valid_picture_slice_without_starting_a_picture() {
    let sequence = sps(66, 4, false, PocType::T0);
    let picture = pps(false, false);
    let slice = slice_nal(
        &Pic {
            idr: true,
            frame_num: 0,
            ref_idc: 3,
            long_term_ref: false,
            mods: vec![],
            mmcos: vec![],
            mbs: vec![Some(vec![128; 384]); NMB],
            b: false,
            poc_lsb: Some(0),
            poc_delta: None,
            wt: None,
            first_mb: 0,
            frame_num_bits: 0,
        },
        false,
    );
    let mut avcc = vec![1, 66, 0, 30, 0xff, 0xe1];
    let nal = &sequence[4..];
    avcc.extend_from_slice(&(nal.len() as u16).to_be_bytes());
    avcc.extend_from_slice(nal);
    avcc.push(2);
    avcc.extend_from_slice(&((picture.len() - 4) as u16).to_be_bytes());
    avcc.extend_from_slice(&picture[4..]);
    avcc.extend_from_slice(&((slice.len() - 4) as u16).to_be_bytes());
    avcc.extend_from_slice(&slice[4..]);

    let mut decoder = Decoder::with_threads(1);
    assert!(decoder.configure_avcc(&avcc).is_err());
    assert!(decoder.flush().is_empty());
    assert_eq!(decoder.stats().pictures, 0);
}

/// One IDR picture of PCM macroblocks.
fn idr_stream(max_refs: u32) -> Vec<u8> {
    let mut seed = 5u32;
    let mbs: Vec<Option<Vec<u8>>> = (0..NMB).map(|_| Some(random_mb(&mut seed))).collect();
    let mut stream = sps(66, max_refs, false, PocType::T2);
    stream.extend(pps(false, false));
    stream.extend(slice_nal(&Pic { idr: true, frame_num: 0, ref_idc: 3, mbs, ..Default::default() }, false));
    stream
}

fn decodes_within(stream: &[u8], budget: u64) -> bool {
    let mut dec = Decoder::with_threads(1);
    dec.set_memory_budget(budget);
    let Ok(mut out) = dec.decode(stream, 0) else { return false };
    out.extend(dec.flush());
    dec.take_error().is_none() && out.len() == 1
}

#[test]
fn picture_store_is_checked_against_the_memory_budget() {
    let stream = idr_stream(4);
    let sps_nal = sps(66, 4, false, PocType::T2);
    let parsed = crate::h264::decode::params::Sps::parse(&craft_media::bitstream::unescape_rbsp(&sps_nal[5..])).unwrap();
    // 4:2:0, 8-bit: luma plus two quarter-size chroma planes per picture; the DPB, the current
    // picture and threads + 2 in flight.
    let one = (NMB * 256 + 2 * NMB * 64) as u64;
    let pictures = (parsed.max_dpb_frames() + 1 + 3) as u64;
    assert!(decodes_within(&stream, pictures * one));
    assert!(!decodes_within(&stream, pictures * one - 1));
    assert!(decodes_within(&stream, crate::budget::DECODE_MEMORY_BUDGET));
}

#[test]
fn largest_accepted_h264_size_is_over_the_default_budget() {
    // 1024 x 1024 macroblocks (16384 x 16384) with 16 references and 3 in flight.
    let shape = crate::budget::PictureShape { width: 16384, height: 16384, shift_x: 1, shift_y: 1, chroma_planes: 2, bytes_per_sample: 1 };
    assert!(!shape.fits(16 + 1 + 3, crate::budget::DECODE_MEMORY_BUDGET));
}

fn gap_stream(gaps: bool) -> Vec<u8> {
    let mut seed = 7u32;
    let a: Vec<Option<Vec<u8>>> = (0..NMB).map(|_| Some(random_mb(&mut seed))).collect();
    let mut stream = sps(66, 2, gaps, PocType::T2);
    stream.extend(pps(false, false));
    stream.extend(slice_nal(&Pic { idr: true, frame_num: 0, ref_idc: 3, mbs: a, ..Default::default() }, false));
    // frame_num 1..=9 are missing.
    stream.extend(slice_nal(&Pic { frame_num: 10, ref_idc: 2, mbs: vec![None; NMB], ..Default::default() }, false));
    stream
}

#[test]
fn frame_num_gap_is_concealed_even_when_the_sps_forbids_gaps() {
    // A cut or lossy stream: the gap is filled (bounded) instead of dropping the picture.
    let mut dec = Decoder::with_threads(1);
    let mut out = dec.decode(&gap_stream(false), 0).unwrap();
    out.extend(dec.flush());
    assert_eq!(out.len(), 2);
    assert_eq!(dec.stats().frame_num_gaps, 1);
}

#[test]
fn frame_num_gap_is_filled_when_the_sps_allows_gaps() {
    let mut dec = Decoder::with_threads(1);
    let mut out = dec.decode(&gap_stream(true), 0).unwrap();
    out.extend(dec.flush());
    assert!(dec.take_error().is_none());
    assert_eq!(out.len(), 2);
    assert_eq!(dec.stats().frame_num_gaps, 1);
}

/// The shared sets and the first pictures of a stream cut at an I picture that is not an IDR
/// picture, in decoding order: the I picture (`a`), a B picture shown before it (which refers to a
/// picture from before the cut), a P picture (`b`), and a B picture between the two. The picture
/// order count is negative at the I picture and crosses 0 at the P picture.
fn cut_open_gop(bits: u32, frame_num: u32, a: &[Option<Vec<u8>>], b: &[Option<Vec<u8>>]) -> Vec<u8> {
    let next = |n: u32| (frame_num + n) % (1 << bits);
    let skip = vec![None; NMB];
    let pics = [
        Pic { frame_num, ref_idc: 2, poc_lsb: Some(12), mbs: a.to_vec(), ..Default::default() },
        Pic { frame_num: next(1), ref_idc: 0, poc_lsb: Some(10), b: true, mbs: skip.clone(), ..Default::default() },
        Pic { frame_num: next(1), ref_idc: 2, poc_lsb: Some(4), mbs: b.to_vec(), ..Default::default() },
        Pic { frame_num: next(2), ref_idc: 0, poc_lsb: Some(14), b: true, mbs: skip, ..Default::default() },
    ];
    let mut stream = sps_frame_num_bits(77, 4, false, PocType::T0, bits);
    stream.extend(pps(false, false));
    for p in pics {
        stream.extend(slice_nal(&Pic { frame_num_bits: bits, ..p }, false));
    }
    stream
}

/// frame_num of the first picture is where counting starts: a decoder that starts in the middle of
/// a stream, or goes on there after a reset, has no earlier picture to measure a gap from.
#[test]
fn decoding_starts_at_an_i_picture_with_any_frame_num() {
    let mut seed = 3u32;
    let a: Vec<Option<Vec<u8>>> = (0..NMB).map(|_| Some(random_mb(&mut seed))).collect();
    let b: Vec<Option<Vec<u8>>> = (0..NMB).map(|_| Some(random_mb(&mut seed))).collect();
    let (pa, pb) = (render(&a, None), render(&b, None));
    let mean = |x: &[u8], y: &[u8]| -> Vec<u8> { x.iter().zip(y).map(|(&p, &q)| (p as u16 + q as u16).div_ceil(2) as u8).collect() };
    let between = (mean(&pa.0, &pb.0), mean(&pa.1, &pb.1), mean(&pa.2, &pb.2));
    for threads in [1, 3] {
        let mut dec = Decoder::with_threads(threads);
        for (bits, frame_num) in [(4, 0), (4, 1), (4, 9), (4, 15), (8, 18), (8, 244), (16, 40000), (16, 65535)] {
            let what = format!("{bits}-bit frame_num {frame_num}, {threads} threads");
            let mut out = dec.decode(&cut_open_gop(bits, frame_num, &a, &b), 0).unwrap_or_else(|e| panic!("{what}: {e}"));
            out.extend(dec.flush());
            assert_eq!(dec.take_error(), None, "{what}");
            assert_eq!(out.len(), 4, "{what}: the picture shown before the I picture comes out too");
            for (i, (p, want)) in out[1..].iter().zip([&pa, &between, &pb]).enumerate() {
                assert!((&p.y, &p.u, &p.v) == (&want.0, &want.1, &want.2), "{what}: picture {i} from the start on differs");
            }
            assert_eq!(dec.stats().frame_num_gaps, 0, "{what}");
            dec.reset();
        }
    }
}

/// A stream with a gradual refresh has no I pictures to start at: what its first pictures refer to
/// is gray (D.2.8), whatever the first frame_num.
#[test]
fn decoding_starts_at_a_p_picture_from_gray() {
    let mut seed = 5u32;
    let half: Vec<Option<Vec<u8>>> = (0..NMB).map(|i| (i % 2 == 0).then(|| random_mb(&mut seed))).collect();
    let gray = (vec![128; NMB * 256], vec![128; NMB * 64], vec![128; NMB * 64]);
    let want = render(&half, Some(&gray));
    for (bits, frame_num) in [(4, 0), (4, 1), (4, 9), (8, 244), (16, 65535)] {
        let pic = |n: u32, mbs: Vec<Option<Vec<u8>>>| {
            slice_nal(&Pic { frame_num: (frame_num + n) % (1 << bits), ref_idc: 2, mbs, frame_num_bits: bits, ..Default::default() }, false)
        };
        let stream = [sps_frame_num_bits(66, 2, false, PocType::T2, bits), pps(false, false), pic(0, half.clone()), pic(1, vec![None; NMB])].concat();
        let what = format!("{bits}-bit frame_num {frame_num}");
        let mut dec = Decoder::with_threads(1);
        let mut out = dec.decode(&stream, 0).unwrap_or_else(|e| panic!("{what}: {e}"));
        out.extend(dec.flush());
        assert_eq!(dec.take_error(), None, "{what}");
        assert_eq!(out.len(), 2, "{what}");
        for (i, p) in out.iter().enumerate() {
            assert!((&p.y, &p.u, &p.v) == (&want.0, &want.1, &want.2), "{what}: picture {i} differs");
        }
    }
}

/// An SPS with a shorter frame_num that no IDR picture activates (two recordings joined, or a
/// hostile stream): the numbers of the pictures before it mean nothing in the new one, and its first
/// picture is a start of its own. Measuring the gap between them underflowed.
#[test]
fn another_frame_num_length_without_an_idr_picture_is_a_new_start() {
    let mut seed = 13u32;
    let mut pcm = || (0..NMB).map(|_| Some(random_mb(&mut seed))).collect::<Vec<_>>();
    let pics = [pcm(), pcm(), pcm(), pcm()];
    let pic = |bits: u32, frame_num: u32, mbs: &[Option<Vec<u8>>]| {
        slice_nal(&Pic { idr: frame_num == 0, frame_num, ref_idc: 2, mbs: mbs.to_vec(), frame_num_bits: bits, ..Default::default() }, false)
    };
    let mut stream = sps_frame_num_bits(66, 4, false, PocType::T2, 5);
    stream.extend(pps(false, false));
    for (frame_num, mbs) in [(0, &pics[0]), (15, &pics[1]), (30, &pics[2])] {
        stream.extend(pic(5, frame_num, mbs));
    }
    stream.extend(sps(66, 4, false, PocType::T2));
    stream.extend(pps(false, false));
    stream.extend(pic(4, 3, &pics[3]));
    stream.extend(pic(4, 4, &vec![None; NMB]));
    let mut dec = Decoder::with_threads(1);
    let mut out = dec.decode(&stream, 0).unwrap();
    out.extend(dec.flush());
    assert_eq!(dec.take_error(), None);
    let want: Vec<Planes3> = [0, 1, 2, 3, 3].iter().map(|&i: &usize| render(&pics[i], None)).collect();
    assert_eq!(out.len(), want.len());
    for (i, (p, want)) in out.iter().zip(&want).enumerate() {
        assert!((&p.y, &p.u, &p.v) == (&want.0, &want.1, &want.2), "picture {i} differs");
    }
}

/// An IDR picture followed by `pictures` reference P pictures of P_Skip macroblocks.
fn skip_stream(pictures: u32) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut seed = 11u32;
    let a: Vec<Option<Vec<u8>>> = (0..NMB).map(|_| Some(random_mb(&mut seed))).collect();
    let mut head = sps(66, 2, false, PocType::T2);
    head.extend(pps(false, false));
    head.extend(slice_nal(&Pic { idr: true, frame_num: 0, ref_idc: 3, mbs: a, ..Default::default() }, false));
    let ps = (1..=pictures).map(|k| slice_nal(&Pic { frame_num: k % 16, ref_idc: 2, mbs: vec![None; NMB], ..Default::default() }, false)).collect();
    (head, ps)
}

#[test]
fn overlapping_slices_are_not_reconstructed_twice() {
    let (head, ps) = skip_stream(1);
    let mut once = Decoder::with_threads(1);
    let mut out = once.decode(&[head.clone(), ps[0].clone()].concat(), 0).unwrap();
    out.extend(once.flush());
    assert!(once.take_error().is_none());
    assert_eq!(out.len(), 2);
    // A second slice of the same picture starting at macroblock 1 covers those macroblocks again.
    let again = slice_nal(&Pic { frame_num: 1, ref_idc: 2, mbs: vec![None; NMB - 1], first_mb: 1, ..Default::default() }, false);
    let mut twice = Decoder::with_threads(1);
    let result = twice.decode(&[head, ps[0].clone(), again].concat(), 0);
    twice.flush();
    let err = result.err().or_else(|| twice.take_error()).expect("overlapping slice refused");
    assert!(err.to_string().contains("overlaps"), "{err}");
}

#[test]
fn output_queue_counts_against_the_memory_budget() {
    let (head, ps) = skip_stream(40);
    let sps_nal = sps(66, 2, false, PocType::T2);
    let parsed = crate::h264::decode::params::Sps::parse(&craft_media::bitstream::unescape_rbsp(&sps_nal[5..])).unwrap();
    let one = (NMB * 256 + 2 * NMB * 64) as u64;
    let budget = (parsed.max_dpb_frames() + 1 + 3) as u64 * one;
    // One access unit per call: output drains as it goes, and the stream fits.
    let mut dec = Decoder::with_threads(1);
    dec.set_memory_budget(budget);
    let mut out = dec.decode(&head, 0).unwrap();
    for (i, p) in ps.iter().enumerate() {
        out.extend(dec.decode(p, i as i64 + 1).unwrap());
    }
    out.extend(dec.flush());
    assert!(dec.take_error().is_none());
    assert_eq!(out.len(), 41);
    // Every access unit in one call: the pictures held for output stop fitting the budget.
    let mut dec = Decoder::with_threads(1);
    dec.set_memory_budget(budget);
    let err = dec.decode(&[head, ps.concat()].concat(), 0).expect_err("output queue is over budget");
    assert!(err.to_string().contains("memory budget"), "{err}");
}

/// A held picture is charged at its own size (luma and both chroma planes, two bytes a sample
/// above 8 bits), the same count the budget uses for the incoming SPS's pictures.
#[test]
fn a_held_frame_is_charged_at_its_own_size() {
    use crate::h264::decode::picture::Frame;
    use crate::h264::decode::pixel::PicFormat;
    let f = Frame::new(0, 0, 2, 3, PicFormat::default());
    assert_eq!(f.bytes(), (2 * 3 * 256 + 2 * 2 * 3 * 64) as u64);
    let f = Frame::new(0, 0, 2, 3, PicFormat { c422: true, bit_depth_luma: 10, bit_depth_chroma: 10 });
    assert_eq!(f.bytes(), 2 * (2 * 3 * 256 + 2 * 2 * 3 * 128) as u64);
}

/// A slice_qp_delta at the end of the Exp-Golomb range is an error, not an overflow of
/// `pic_init_qp + slice_qp_delta`.
#[test]
fn slice_qp_addition_does_not_overflow() {
    for qp_delta in [26, i32::MAX, -i32::MAX] {
        let mut w = BitWriter::new();
        w.write_ue(0); // first_mb
        w.write_ue(7); // I slice
        w.write_ue(0); // pps id
        w.write_bits(0, 4); // frame_num
        w.write_ue(0); // idr_pic_id
        w.write_bit(false); // no_output_of_prior_pics
        w.write_bit(false); // long_term_reference
        w.write_se(qp_delta);
        w.write_ue(1); // disable_deblocking_filter_idc
        w.rbsp_trailing();
        let mut stream = sps(66, 1, false, PocType::T2);
        stream.extend(pps(false, false));
        stream.extend(nal(3, 5, &w.finish()));
        let r = Decoder::with_threads(1).decode(&stream, 0).map(|pics| pics.len());
        assert!(matches!(&r, Err(crate::h264::decode::Error::Invalid(m)) if m.contains("slice QP")), "slice_qp_delta {qp_delta}: {r:?}");
    }
}

// ------------------------------------------------------------------------------------------------
// High 4:2:2 and High 10: I_PCM samples of 8 to 10 bits
// ------------------------------------------------------------------------------------------------
//
// The same I_PCM / skip construction in the sample formats `Decoder::decode_pictures` adds:
// I_PCM carries BitDepthY / BitDepthC bits a sample (7.3.5) and 16 chroma lines a macroblock in
// 4:2:2, a skipped macroblock copies its reference, and deblocking cannot change these pictures.

/// The sample format of a synthetic High 4:2:2 or High 10 stream.
#[derive(Clone, Copy, Debug)]
struct Wide {
    c422: bool,
    bits_y: u32,
    bits_c: u32,
}

impl Wide {
    /// Chroma lines a macroblock (MbHeightC).
    fn mbhc(self) -> usize {
        if self.c422 { 16 } else { 8 }
    }
    /// ffmpeg's raw pixel format of this layout, if it has one.
    fn pix_fmt(self) -> Option<&'static str> {
        match (self.c422, self.bits_y, self.bits_c) {
            (true, 8, 8) => Some("yuv422p"),
            (true, 9, 9) => Some("yuv422p9le"),
            (true, 10, 10) => Some("yuv422p10le"),
            (false, 8, 8) => Some("yuv420p"),
            (false, 9, 9) => Some("yuv420p9le"),
            (false, 10, 10) => Some("yuv420p10le"),
            _ => None,
        }
    }
    /// A plane as `decode_pictures` returns it: `U8` when luma and chroma are 8-bit, else `U16`.
    fn plane(self, v: &[u16]) -> Plane {
        if self.bits_y == 8 && self.bits_c == 8 { Plane::U8(v.iter().map(|&s| s as u8).collect()) } else { Plane::U16(v.to_vec()) }
    }
}

/// Planes (Y, Cb, Cr) of a synthetic picture.
type Wide3 = (Vec<u16>, Vec<u16>, Vec<u16>);

/// SPS of High 4:2:2 (profile_idc 122) or High 10 (110) in format `fmt`: POC type 0 with a 4-bit
/// lsb, 4 reference frames, MB_W x MB_H macroblocks.
fn wide_sps(fmt: Wide) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_bits(if fmt.c422 { 122 } else { 110 }, 8);
    w.write_bits(0, 8);
    w.write_bits(30, 8);
    w.write_ue(0); // sps id
    w.write_ue(if fmt.c422 { 2 } else { 1 }); // chroma_format_idc
    w.write_ue(fmt.bits_y - 8); // bit_depth_luma_minus8
    w.write_ue(fmt.bits_c - 8); // bit_depth_chroma_minus8
    w.write_bit(false); // qpprime_y_zero_transform_bypass_flag
    w.write_bit(false); // seq_scaling_matrix_present_flag
    w.write_ue(0); // log2_max_frame_num - 4
    w.write_ue(0); // pic_order_cnt_type
    w.write_ue(0); // log2_max_pic_order_cnt_lsb - 4
    w.write_ue(4); // max_num_ref_frames
    w.write_bit(false); // gaps
    w.write_ue(MB_W as u32 - 1);
    w.write_ue(MB_H as u32 - 1);
    w.write_bit(true); // frame_mbs_only_flag
    w.write_bit(true); // direct_8x8_inference
    w.write_bit(false); // cropping
    w.write_bit(false); // vui
    w.rbsp_trailing();
    nal(3, 7, &w.finish())
}

/// The pcm_sample_luma and pcm_sample_chroma of one I_PCM macroblock in format `fmt`, packed as
/// coded (`bits_y` / `bits_c` bits each; a whole number of bytes for these formats).
fn wide_pcm_mb(fmt: Wide, seed: &mut u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    for i in 0..256 + 2 * 8 * fmt.mbhc() {
        *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let bits = if i < 256 { fmt.bits_y } else { fmt.bits_c };
        w.write_bits(*seed >> (32 - bits), bits);
    }
    w.finish()
}

/// The samples of a packed I_PCM macroblock (see [`wide_pcm_mb`]): luma, Cb, Cr in raster order.
fn wide_pcm_samples(fmt: Wide, packed: &[u8]) -> (Vec<u16>, Vec<u16>, Vec<u16>) {
    let mut pos = 0usize;
    let mut read = |bits: u32| {
        let mut v = 0u16;
        for _ in 0..bits {
            v = (v << 1) | u16::from(packed[pos / 8] >> (7 - pos % 8) & 1);
            pos += 1;
        }
        v
    };
    let y = (0..256).map(|_| read(fmt.bits_y)).collect();
    let cb = (0..8 * fmt.mbhc()).map(|_| read(fmt.bits_c)).collect();
    let cr = (0..8 * fmt.mbhc()).map(|_| read(fmt.bits_c)).collect();
    (y, cb, cr)
}

/// Planes of a picture `mb_w` x `mb_h` macroblocks: its I_PCM macroblocks over `reference` (zero
/// planes without one).
fn render_wide(fmt: Wide, mbs: &[Option<Vec<u8>>], mb_w: usize, mb_h: usize, reference: Option<&Wide3>) -> Wide3 {
    let (w, cw, ch) = (mb_w * 16, mb_w * 8, mb_h * fmt.mbhc());
    let (mut y, mut u, mut v) = reference.cloned().unwrap_or_else(|| (vec![0; w * mb_h * 16], vec![0; cw * ch], vec![0; cw * ch]));
    for (i, mb) in mbs.iter().enumerate() {
        let Some(packed) = mb else { continue };
        let (sy, su, sv) = wide_pcm_samples(fmt, packed);
        let (x0, y0) = ((i % mb_w) * 16, (i / mb_w) * 16);
        for r in 0..16 {
            y[(y0 + r) * w + x0..][..16].copy_from_slice(&sy[r * 16..][..16]);
        }
        let cy0 = (i / mb_w) * fmt.mbhc();
        for r in 0..fmt.mbhc() {
            let o = (cy0 + r) * cw + x0 / 2;
            u[o..o + 8].copy_from_slice(&su[r * 8..][..8]);
            v[o..o + 8].copy_from_slice(&sv[r * 8..][..8]);
        }
    }
    (y, u, v)
}

/// Decode `stream` through `decode_pictures` at 1 and 3 threads and compare with `expected`
/// (`mb_h` macroblock rows a frame); with a name, check that ffmpeg agrees where it has the format.
fn check_wide(fmt: Wide, stream: &[u8], expected: &[Wide3], mb_h: usize, name: Option<&str>) {
    if let (Some(name), Some(pix_fmt)) = (name, fmt.pix_fmt()) {
        let bytes = |v: &[u16], bits: u32| -> Vec<u8> {
            if bits == 8 { v.iter().map(|&s| s as u8).collect() } else { v.iter().flat_map(|s| s.to_le_bytes()).collect() }
        };
        let want: Vec<u8> =
            expected.iter().flat_map(|(y, u, v)| [bytes(y, fmt.bits_y), bytes(u, fmt.bits_c), bytes(v, fmt.bits_c)].concat()).collect();
        cross_check_ffmpeg_raw(stream, &want, name, pix_fmt);
    }
    for threads in [1, 3] {
        let mut dec = Decoder::with_threads(threads);
        let mut out: Vec<DecodedPicture> = dec.decode_pictures(stream, 0).unwrap();
        out.extend(dec.flush_pictures());
        assert!(dec.take_error().is_none(), "{fmt:?} threads={threads}");
        assert_eq!(out.len(), expected.len(), "{fmt:?} threads={threads}");
        for (i, (p, e)) in out.iter().zip(expected).enumerate() {
            let chroma = if fmt.c422 { ChromaFormat::C422 } else { ChromaFormat::C420 };
            assert_eq!(
                (p.width, p.height, p.chroma_width, p.chroma_height, p.chroma, p.bit_depth, p.bit_depth_chroma),
                ((MB_W * 16) as u32, (mb_h * 16) as u32, (MB_W * 8) as u32, (mb_h * fmt.mbhc()) as u32, chroma, fmt.bits_y, fmt.bits_c),
                "{fmt:?} picture {i}"
            );
            assert!(p.y == fmt.plane(&e.0), "{fmt:?} picture {i}: luma differs (threads={threads})");
            assert!(p.u == fmt.plane(&e.1) && p.v == fmt.plane(&e.2), "{fmt:?} picture {i}: chroma differs (threads={threads})");
            // As a frame, each plane keeps its own bit depth, and the storage is 16-bit for every
            // plane when either depth is above 8 (8-bit luma next to deeper chroma too).
            let frame = VideoFrame::try_from(p.clone()).unwrap_or_else(|err| panic!("{fmt:?} picture {i}: {err}"));
            let depths: Vec<u32> = frame.planes().iter().map(|pl| u32::from(pl.bit_depth())).collect();
            assert_eq!(depths, [fmt.bits_y, fmt.bits_c, fmt.bits_c], "{fmt:?} picture {i}: bit depths as a frame");
            let wide = fmt.bits_y > 8 || fmt.bits_c > 8;
            assert!(frame.planes().iter().all(|pl| matches!(pl.samples(), Samples::U16(_)) == wide), "{fmt:?} picture {i}: storage as a frame");
        }
        // `decode` returns 8-bit 4:2:0 only
        let mut dec = Decoder::with_threads(threads);
        assert!(matches!(dec.decode(stream, 0), Err(crate::h264::decode::Error::Unsupported(_))), "{fmt:?}");
    }
}

const WIDE_FORMATS: [Wide; 6] = [
    Wide { c422: true, bits_y: 8, bits_c: 8 },
    Wide { c422: true, bits_y: 9, bits_c: 9 },
    Wide { c422: true, bits_y: 10, bits_c: 10 },
    Wide { c422: false, bits_y: 10, bits_c: 10 },
    // luma and chroma of different bit depths (ffmpeg has no such raw format)
    Wide { c422: true, bits_y: 10, bits_c: 9 },
    Wide { c422: false, bits_y: 8, bits_c: 10 },
];

/// I_PCM macroblocks of 8, 9 and 10 bits in 4:2:2 and 4:2:0, in an I picture and between skipped
/// macroblocks of P pictures, CAVLC and CABAC.
#[test]
fn pcm_of_4_2_2_and_high_bit_depths() {
    for fmt in WIDE_FORMATS {
        for cabac in [false, true] {
            let mut seed = 21 + fmt.bits_y + 3 * fmt.bits_c;
            let all: Vec<Option<Vec<u8>>> = (0..NMB).map(|_| Some(wide_pcm_mb(fmt, &mut seed))).collect();
            let mixed: Vec<Option<Vec<u8>>> = (0..NMB).map(|i| (i % 3 == 1).then(|| wide_pcm_mb(fmt, &mut seed))).collect();
            let pics = [
                Pic { idr: true, ref_idc: 3, poc_lsb: Some(0), mbs: all.clone(), ..Default::default() },
                Pic { frame_num: 1, ref_idc: 2, poc_lsb: Some(2), mbs: mixed.clone(), ..Default::default() },
                Pic { frame_num: 2, ref_idc: 0, poc_lsb: Some(4), mbs: vec![None; NMB], ..Default::default() },
            ];
            let mut stream = wide_sps(fmt);
            stream.extend(pps(cabac, false));
            for p in &pics {
                stream.extend(slice_nal(p, cabac));
            }
            let p0 = render_wide(fmt, &all, MB_W, MB_H, None);
            let p1 = render_wide(fmt, &mixed, MB_W, MB_H, Some(&p0));
            let name =
                format!("synth_pcm_{}_{}_{}_{}", if fmt.c422 { 422 } else { 420 }, fmt.bits_y, fmt.bits_c, if cabac { "cabac" } else { "cavlc" });
            check_wide(fmt, &stream, &[p0, p1.clone(), p1], MB_H, Some(&name));
        }
    }
}

/// One IDR period in `fmt` (its SPS and PPS, an IDR picture of I_PCM macroblocks and a skipped
/// non-reference P picture) and the planes of both pictures.
fn wide_period(fmt: Wide, seed: &mut u32) -> (Vec<u8>, Wide3) {
    let all: Vec<Option<Vec<u8>>> = (0..NMB).map(|_| Some(wide_pcm_mb(fmt, seed))).collect();
    let pics = [
        Pic { idr: true, ref_idc: 3, poc_lsb: Some(0), mbs: all.clone(), ..Default::default() },
        Pic { frame_num: 1, ref_idc: 0, poc_lsb: Some(2), mbs: vec![None; NMB], ..Default::default() },
    ];
    let mut stream = wide_sps(fmt);
    stream.extend(pps(false, false));
    for p in &pics {
        stream.extend(slice_nal(p, false));
    }
    (stream, render_wide(fmt, &all, MB_W, MB_H, None))
}

const PLAIN: Wide = Wide { c422: false, bits_y: 8, bits_c: 8 };
const DEEP: Wide = Wide { c422: true, bits_y: 10, bits_c: 10 };

/// `decode` and `flush` return 8-bit 4:2:0 pictures only. Pictures of another format that
/// `decode_pictures` left queued are not returned there, and that is reported as unsupported
/// instead of the pictures going missing without a word.
#[test]
fn pictures_decode_and_flush_cannot_return_are_reported() {
    use crate::h264::decode::Error;
    let mut seed = 5;
    let (deep, _) = wide_period(DEEP, &mut seed);
    let (plain, plain_pic) = wide_period(PLAIN, &mut seed);
    let unsupported = |e: &Option<Error>| matches!(e, Some(Error::Unsupported(m)) if m.contains("flush_pictures"));

    // `flush` after `decode_pictures`
    let mut dec = Decoder::with_threads(1);
    let early = dec.decode_pictures(&deep, 0).unwrap().len();
    assert!(early < 2, "a picture is still queued");
    assert!(dec.flush().is_empty());
    let e = dec.take_error();
    assert!(unsupported(&e), "{e:?}");

    // `decode` after `decode_pictures`: the IDR of an 8-bit 4:2:0 period outputs the queued
    // pictures, and the next call returns the report
    let mut dec = Decoder::with_threads(1);
    let early = dec.decode_pictures(&deep, 0).unwrap().len();
    assert!(early < 2, "a picture is still queued");
    let mut got = dec.decode(&plain, 1).unwrap();
    let e = dec.decode(&[], 2).err();
    assert!(unsupported(&e), "{e:?}");
    // the 8-bit 4:2:0 pictures still come out, with nothing else reported
    got.extend(dec.flush());
    assert!(dec.take_error().is_none());
    assert_eq!(got.len(), 2);
    assert!(got.iter().all(|p| p.y.iter().map(|&s| u16::from(s)).eq(plain_pic.0.iter().copied())), "8-bit pictures after the report");
}

/// A stream that changes between 8-bit and wider samples keeps no recycled picture buffers of the
/// sample type it left: they cannot serve its pictures.
#[test]
fn recycled_buffers_follow_a_change_of_sample_type() {
    let mut seed = 9;
    let (deep, _) = wide_period(DEEP, &mut seed);
    let (plain, _) = wide_period(PLAIN, &mut seed);
    let mut dec = Decoder::with_threads(1);
    for (i, (stream, wide)) in [(&plain, false), (&deep, true), (&plain, false)].into_iter().enumerate() {
        dec.decode_pictures(stream, i as i64).unwrap();
        let (narrow_held, wide_held) = dec.recycled_buffers();
        let (kept, left) = if wide { (wide_held, narrow_held) } else { (narrow_held, wide_held) };
        assert!(kept > 0 && left == 0, "period {i} (wide {wide}): {narrow_held} 8-bit and {wide_held} wide buffers held");
    }
}
