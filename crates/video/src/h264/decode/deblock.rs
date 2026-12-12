//! Deblocking filter (8.7) for progressive frames, 4:2:0 and 4:2:2, 8 to 10 bits.

use crate::h264::decode::picture::{MbKind, MbState, Planes};
use crate::h264::decode::pixel::Pixel;
use crate::h264::decode::slicedec::{PicState, SliceInfo};
use crate::h264::decode::tables::{ALPHA, BETA, TC0};

/// Reference picture identity + mvs of one 4x4 block, for bS = 1 decisions.
#[derive(Clone, Copy)]
struct Motion {
    ids: [u32; 2],
    mv: [[i16; 2]; 2],
    count: u8,
}

/// Referenced picture ids per 8x8 block and list (u32::MAX = list unused).
fn ref_ids8(st: &MbState, sl: &SliceInfo) -> [[u32; 2]; 4] {
    std::array::from_fn(|b8| {
        std::array::from_fn(|l| {
            let r = st.ref_idx[l][b8];
            if r >= 0 { sl.ref_ids[l].get(r as usize).copied().unwrap_or(u32::MAX - 1) } else { u32::MAX }
        })
    })
}

#[inline(always)]
fn b8_of(raster: usize) -> usize {
    (raster >> 3) * 2 + ((raster & 3) >> 1)
}

/// A macroblock's motion for bS derivation; the reference picture ids are looked up on first use.
struct MbMotion<'a> {
    st: &'a MbState,
    sl: &'a SliceInfo,
    ids8: Option<[[u32; 2]; 4]>,
}

impl<'a> MbMotion<'a> {
    fn new(st: &'a MbState, sl: &'a SliceInfo) -> Self {
        MbMotion { st, sl, ids8: None }
    }

    #[inline(always)]
    fn block(&mut self, raster: usize) -> Motion {
        let ids = self.ids8.get_or_insert_with(|| ref_ids8(self.st, self.sl))[b8_of(raster)];
        let count = (ids[0] != u32::MAX) as u8 + (ids[1] != u32::MAX) as u8;
        Motion { ids, mv: [self.st.mv[0][raster], self.st.mv[1][raster]], count }
    }
}

/// Same reference indices and mvs in both lists. Within one slice that means the same reference
/// pictures, so bS is 0 without looking at the picture ids.
#[inline(always)]
fn same_motion(p: &MbState, rp: usize, q: &MbState, rq: usize) -> bool {
    let (bp, bq) = (b8_of(rp), b8_of(rq));
    p.ref_idx[0][bp] == q.ref_idx[0][bq] && p.ref_idx[1][bp] == q.ref_idx[1][bq] && p.mv[0][rp] == q.mv[0][rq] && p.mv[1][rp] == q.mv[1][rq]
}

/// Motion vectors differ by 4 or more quarter luma frame samples horizontally or vertically.
/// `ylim` is the vertical limit in the vectors' own units: 4 in frame macroblocks, 2 in field
/// macroblocks, whose vertical units are quarter field samples (8.7.2.1, NOTE 3).
#[inline(always)]
fn mv_far(a: [i16; 2], b: [i16; 2], ylim: i32) -> bool {
    (a[0] as i32 - b[0] as i32).abs() >= 4 || (a[1] as i32 - b[1] as i32).abs() >= ylim
}

#[inline]
fn motion_bs(p: &Motion, q: &Motion, ylim: i32) -> u8 {
    if p.ids == q.ids && p.mv == q.mv {
        return 0;
    }
    if p.count != q.count {
        return 1;
    }
    if p.count == 1 {
        let (pi, pm) = if p.ids[0] != u32::MAX { (p.ids[0], p.mv[0]) } else { (p.ids[1], p.mv[1]) };
        let (qi, qm) = if q.ids[0] != u32::MAX { (q.ids[0], q.mv[0]) } else { (q.ids[1], q.mv[1]) };
        if pi != qi {
            return 1;
        }
        return mv_far(pm, qm, ylim) as u8;
    }
    if p.count == 0 {
        return 0;
    }
    // two motion vectors each
    let same_set = (p.ids[0] == q.ids[0] && p.ids[1] == q.ids[1]) || (p.ids[0] == q.ids[1] && p.ids[1] == q.ids[0]);
    if !same_set {
        return 1;
    }
    if p.ids[0] != p.ids[1] {
        // two different reference pictures: compare mvs referring to the same picture
        if p.ids[0] == q.ids[0] {
            (mv_far(p.mv[0], q.mv[0], ylim) || mv_far(p.mv[1], q.mv[1], ylim)) as u8
        } else {
            (mv_far(p.mv[0], q.mv[1], ylim) || mv_far(p.mv[1], q.mv[0], ylim)) as u8
        }
    } else {
        // both mvs refer to the same picture
        ((mv_far(p.mv[0], q.mv[0], ylim) || mv_far(p.mv[1], q.mv[1], ylim)) && (mv_far(p.mv[0], q.mv[1], ylim) || mv_far(p.mv[1], q.mv[0], ylim)))
            as u8
    }
}

#[cfg(test)]
fn clip3(lo: i32, hi: i32, v: i32) -> i32 {
    v.clamp(lo, hi)
}

/// Filter one set of eight samples p3 p2 p1 p0 | q0 q1 q2 q3 across an edge (8.7.2.3 / 8.7.2.4),
/// clipping to 0..=`max`: the per-line reference for [`filter_lanes`].
#[cfg(test)]
fn filter8<T: Pixel>(v: &mut [T; 8], bs: u8, alpha: i32, beta: i32, tc0: i32, chroma: bool, max: i32) {
    let p0: i32 = v[3].into();
    let q0: i32 = v[4].into();
    let p1: i32 = v[2].into();
    let q1: i32 = v[5].into();
    if (p0 - q0).abs() >= alpha || (p1 - p0).abs() >= beta || (q1 - q0).abs() >= beta {
        return;
    }
    let s = T::from_i32;
    if chroma {
        if bs < 4 {
            let tc = tc0 + 1;
            let delta = clip3(-tc, tc, (((q0 - p0) << 2) + (p1 - q1) + 4) >> 3);
            v[3] = T::clip(p0 + delta, max);
            v[4] = T::clip(q0 - delta, max);
        } else {
            v[3] = s((2 * p1 + p0 + q1 + 2) >> 2);
            v[4] = s((2 * q1 + q0 + p1 + 2) >> 2);
        }
        return;
    }
    let p2: i32 = v[1].into();
    let q2: i32 = v[6].into();
    let ap = (p2 - p0).abs();
    let aq = (q2 - q0).abs();
    if bs < 4 {
        let tc = tc0 + (ap < beta) as i32 + (aq < beta) as i32;
        let delta = clip3(-tc, tc, (((q0 - p0) << 2) + (p1 - q1) + 4) >> 3);
        v[3] = T::clip(p0 + delta, max);
        v[4] = T::clip(q0 - delta, max);
        if ap < beta {
            v[2] = s(p1 + clip3(-tc0, tc0, (p2 + ((p0 + q0 + 1) >> 1) - (p1 << 1)) >> 1));
        }
        if aq < beta {
            v[5] = s(q1 + clip3(-tc0, tc0, (q2 + ((p0 + q0 + 1) >> 1) - (q1 << 1)) >> 1));
        }
    } else {
        let strong = (p0 - q0).abs() < ((alpha >> 2) + 2);
        if ap < beta && strong {
            let p3: i32 = v[0].into();
            v[3] = s((p2 + 2 * p1 + 2 * p0 + 2 * q0 + q1 + 4) >> 3);
            v[2] = s((p2 + p1 + p0 + q0 + 2) >> 2);
            v[1] = s((2 * p3 + 3 * p2 + p1 + p0 + q0 + 4) >> 3);
        } else {
            v[3] = s((2 * p1 + p0 + q1 + 2) >> 2);
        }
        if aq < beta && strong {
            let q3: i32 = v[7].into();
            v[4] = s((p1 + 2 * p0 + 2 * q0 + 2 * q1 + q2 + 4) >> 3);
            v[5] = s((p0 + q0 + q1 + q2 + 2) >> 2);
            v[6] = s((2 * q3 + 3 * q2 + q1 + q0 + p0 + 4) >> 3);
        } else {
            v[4] = s((2 * q1 + q0 + p1 + 2) >> 2);
        }
    }
}

/// Edge filter parameters for `n` lines; `bs[i]` / `tc0[i]` apply to lines `i * n / 4 .. (i + 1) * n / 4`.
pub struct EdgeParams {
    bs: [u8; 4],
    tc0: [i32; 4],
    alpha: i32,
    beta: i32,
}

/// Filter one edge for `N` lines at once (lane `i` = line `i` across the edge). `s[k][i]` holds
/// sample p3 p2 p1 p0 q0 q1 q2 q3 (k = 0..8) of line `i`. Branch-free per lane, so the loops
/// vectorise; bit-exact with [`filter8`] applied to every line (8.7.2.3 / 8.7.2.4).
/// Samples are clipped to 0..=`max` (255 for 8-bit samples; lanes hold samples of up to 12
/// bits without overflow).
#[inline(always)]
fn filter_lanes<const N: usize>(s: &mut [[i16; N]; 8], ep: &EdgeParams, chroma: bool, max: i16) {
    let per = N / 4;
    let (alpha, beta) = (ep.alpha as i16, ep.beta as i16);
    let mut bs_on = [false; N];
    let mut tc0 = [0i16; N];
    for k in 0..4 {
        for i in k * per..(k + 1) * per {
            bs_on[i] = ep.bs[k] != 0;
            tc0[i] = ep.tc0[k] as i16;
        }
    }
    let [p3, p2, p1, p0, q0, q1, q2, q3] = *s;
    // Masks are 0 / -1 per lane, selects are bitwise, and clipping to per-lane bounds uses
    // min / max (`clamp` would assert its bounds per lane), so every loop below vectorises.
    let lt = |x: i16, y: i16| -((x < y) as i16);
    let sel = |m: i16, a: i16, b: i16| (a & m) | (b & !m);
    let mut on = [0i16; N];
    let mut any = 0i16;
    for i in 0..N {
        on[i] = -(bs_on[i] as i16) & lt((p0[i] - q0[i]).abs(), alpha) & lt((p1[i] - p0[i]).abs(), beta) & lt((q1[i] - q0[i]).abs(), beta);
        any |= on[i];
    }
    if any == 0 {
        return;
    }
    // bS 4 is only ever assigned to all four segments of an edge
    let strong_edge = ep.bs[0] >= 4;
    if chroma {
        for i in 0..N {
            let (np0, nq0) = if strong_edge {
                ((2 * p1[i] + p0[i] + q1[i] + 2) >> 2, (2 * q1[i] + q0[i] + p1[i] + 2) >> 2)
            } else {
                let tc = tc0[i] + 1;
                let delta = ((((q0[i] - p0[i]) << 2) + (p1[i] - q1[i]) + 4) >> 3).max(-tc).min(tc);
                ((p0[i] + delta).max(0).min(max), (q0[i] - delta).max(0).min(max))
            };
            s[3][i] = sel(on[i], np0, p0[i]);
            s[4][i] = sel(on[i], nq0, q0[i]);
        }
        return;
    }
    if strong_edge {
        let lim = (alpha >> 2) + 2;
        for i in 0..N {
            let (a, b, c, d, e, f, g, h) = (p3[i], p2[i], p1[i], p0[i], q0[i], q1[i], q2[i], q3[i]);
            let strong = lt((d - e).abs(), lim);
            let sp = on[i] & lt((b - d).abs(), beta) & strong;
            let sq = on[i] & lt((g - e).abs(), beta) & strong;
            let wp0 = (2 * c + d + f + 2) >> 2;
            let wq0 = (2 * f + e + c + 2) >> 2;
            let sp0 = (b + 2 * c + 2 * d + 2 * e + f + 4) >> 3;
            let sq0 = (c + 2 * d + 2 * e + 2 * f + g + 4) >> 3;
            s[3][i] = sel(sp, sp0, sel(on[i], wp0, d));
            s[2][i] = sel(sp, (b + c + d + e + 2) >> 2, c);
            s[1][i] = sel(sp, (2 * a + 3 * b + c + d + e + 4) >> 3, b);
            s[4][i] = sel(sq, sq0, sel(on[i], wq0, e));
            s[5][i] = sel(sq, (d + e + f + g + 2) >> 2, f);
            s[6][i] = sel(sq, (2 * h + 3 * g + f + e + d + 4) >> 3, g);
        }
    } else {
        for i in 0..N {
            let ap = lt((p2[i] - p0[i]).abs(), beta);
            let aq = lt((q2[i] - q0[i]).abs(), beta);
            let t0 = tc0[i];
            let tc = t0 - ap - aq;
            let delta = ((((q0[i] - p0[i]) << 2) + (p1[i] - q1[i]) + 4) >> 3).max(-tc).min(tc);
            let avg = (p0[i] + q0[i] + 1) >> 1;
            let np1 = p1[i] + ((p2[i] + avg - (p1[i] << 1)) >> 1).max(-t0).min(t0);
            let nq1 = q1[i] + ((q2[i] + avg - (q1[i] << 1)) >> 1).max(-t0).min(t0);
            s[3][i] = sel(on[i], (p0[i] + delta).max(0).min(max), p0[i]);
            s[4][i] = sel(on[i], (q0[i] - delta).max(0).min(max), q0[i]);
            s[2][i] = sel(on[i] & ap, np1, p1[i]);
            s[5][i] = sel(on[i] & aq, nq1, q1[i]);
        }
    }
}

/// Filter a vertical edge whose q0 column is at `x`, for `N` lines starting at row `y`.
#[inline(always)]
pub fn filter_vertical<const N: usize>(pix: &mut [u8], stride: usize, x: usize, y: usize, ep: &EdgeParams, chroma: bool) {
    // Each line's eight samples as one little-endian word: byte k = sample k (p3 .. q3).
    let mut w = [0u64; N];
    for (i, w) in w.iter_mut().enumerate() {
        let o = (y + i) * stride + x - 4;
        let Some(&b) = pix.get(o..).and_then(<[u8]>::first_chunk::<8>) else {
            return;
        };
        *w = u64::from_le_bytes(b);
    }
    let mut s = [[0i16; N]; 8];
    for (k, row) in s.iter_mut().enumerate() {
        for i in 0..N {
            row[i] = ((w[i] >> (8 * k)) & 0xff) as i16;
        }
    }
    filter_lanes(&mut s, ep, chroma, 255);
    for (i, w) in w.iter_mut().enumerate() {
        *w = (0..8).fold(0u64, |acc, k| acc | ((s[k][i] as u8 as u64) << (8 * k)));
    }
    for (i, w) in w.iter().enumerate() {
        let o = (y + i) * stride + x - 4;
        pix[o..o + 8].copy_from_slice(&w.to_le_bytes());
    }
}

/// Filter a horizontal edge whose q0 row is `y`, for `N` columns starting at `x`.
#[inline(always)]
pub fn filter_horizontal<const N: usize>(pix: &mut [u8], stride: usize, x: usize, y: usize, ep: &EdgeParams, chroma: bool) {
    let base = (y - 4) * stride + x;
    let mut s = [[0i16; N]; 8];
    for (k, row) in s.iter_mut().enumerate() {
        let Some(src) = pix.get(base + k * stride..).and_then(<[u8]>::first_chunk::<N>) else {
            return;
        };
        for i in 0..N {
            row[i] = src[i] as i16;
        }
    }
    filter_lanes(&mut s, ep, chroma, 255);
    let (k0, k1) = if chroma { (3, 5) } else { (1, 7) };
    for (k, row) in s.iter().enumerate().take(k1).skip(k0) {
        let Some(dst) = pix.get_mut(base + k * stride..).and_then(<[u8]>::first_chunk_mut::<N>) else {
            return;
        };
        for i in 0..N {
            dst[i] = row[i] as u8;
        }
    }
}

/// [`filter_vertical`] for u16 samples (bit depths above 8), clipped to 0..=`max`.
#[inline(always)]
pub fn filter_vertical_wide<const N: usize>(pix: &mut [u16], stride: usize, x: usize, y: usize, ep: &EdgeParams, chroma: bool, max: i16) {
    let mut s = [[0i16; N]; 8];
    for i in 0..N {
        let o = (y + i) * stride + x - 4;
        let Some(src) = pix.get(o..).and_then(<[u16]>::first_chunk::<8>) else {
            return;
        };
        for k in 0..8 {
            s[k][i] = src[k] as i16;
        }
    }
    filter_lanes(&mut s, ep, chroma, max);
    for i in 0..N {
        let o = (y + i) * stride + x - 4;
        if let Some(dst) = pix.get_mut(o..).and_then(<[u16]>::first_chunk_mut::<8>) {
            for k in 1..7 {
                dst[k] = s[k][i] as u16;
            }
        }
    }
}

/// [`filter_horizontal`] for u16 samples (bit depths above 8), clipped to 0..=`max`.
#[inline(always)]
pub fn filter_horizontal_wide<const N: usize>(pix: &mut [u16], stride: usize, x: usize, y: usize, ep: &EdgeParams, chroma: bool, max: i16) {
    let base = (y - 4) * stride + x;
    let mut s = [[0i16; N]; 8];
    for (k, row) in s.iter_mut().enumerate() {
        let Some(src) = pix.get(base + k * stride..).and_then(<[u16]>::first_chunk::<N>) else {
            return;
        };
        for i in 0..N {
            row[i] = src[i] as i16;
        }
    }
    filter_lanes(&mut s, ep, chroma, max);
    let (k0, k1) = if chroma { (3, 5) } else { (1, 7) };
    for (k, row) in s.iter().enumerate().take(k1).skip(k0) {
        let Some(dst) = pix.get_mut(base + k * stride..).and_then(<[u16]>::first_chunk_mut::<N>) else {
            return;
        };
        for i in 0..N {
            dst[i] = row[i] as u16;
        }
    }
}

/// Boundary strengths `[dir][edge][segment]`; dir 0 = vertical edges (x), 1 = horizontal edges (y).
type MbBs = [[[u8; 4]; 4]; 2];

/// bS of a macroblock edge next to an intra macroblock: 4, except for horizontal edges of field
/// macroblocks, which get 3 (8.7.2.1).
#[inline(always)]
fn intra_edge_bs(dir: usize, field: bool) -> u8 {
    if dir == 1 && field { 3 } else { 4 }
}

/// The bS of internal edge `e` of direction `dir` is needed: luma filters edges 1 and 3 only
/// without the 8x8 transform, but 4:2:2 chroma filters the horizontal chroma edges that take
/// their bS from luma edges 1 and 3 in either case (8.7, 8.7.2).
#[inline(always)]
fn edge_needed(t8: bool, c422: bool, dir: usize, e: usize) -> bool {
    !(t8 && e % 2 == 1) || (c422 && dir == 1)
}

/// Boundary strengths of an intra macroblock (8.7.2.1).
fn intra_mb_bs(t8: bool, c422: bool, left: Option<usize>, top: Option<usize>, field: bool) -> MbBs {
    let mut bs = [[[0u8; 4]; 4]; 2];
    for (dir, neighbor) in [left, top].into_iter().enumerate() {
        if neighbor.is_some() {
            bs[dir][0] = [intra_edge_bs(dir, field); 4];
        }
        for e in 1..4 {
            if edge_needed(t8, c422, dir, e) {
                bs[dir][e] = [3; 4];
            }
        }
    }
    bs
}

/// Boundary strengths of the macroblock edge between neighbour `p` and the inter macroblock `q`.
fn inter_outer_edge_bs<T: Pixel>(pic: &PicState<T>, p: &MbState, q: &MbState, qm: &mut MbMotion, dir: usize, field: bool) -> [u8; 4] {
    if p.kind.is_intra() {
        return [intra_edge_bs(dir, field); 4];
    }
    let ylim = if field { 2 } else { 4 };
    let same_slice = p.slice_num == q.slice_num;
    let mut pm = MbMotion::new(p, &pic.slices[p.slice_num as usize]);
    let mut out = [0u8; 4];
    for (k, o) in out.iter_mut().enumerate() {
        let (rq, rp) = if dir == 0 { (k * 4, k * 4 + 3) } else { (k, 12 + k) };
        *o = if (p.nz_mask >> rp) & 1 != 0 || (q.nz_mask >> rq) & 1 != 0 {
            2
        } else if same_slice && same_motion(p, rp, q, rq) {
            0
        } else {
            motion_bs(&pm.block(rp), &qm.block(rq), ylim)
        };
    }
    out
}

/// Boundary strengths of internal edge `e` (1..4) of the inter macroblock `q`.
fn inter_inner_edge_bs(q: &MbState, qm: &mut MbMotion, dir: usize, e: usize, ylim: i32) -> [u8; 4] {
    let mut out = [0u8; 4];
    for (k, o) in out.iter_mut().enumerate() {
        let (rq, rp) = if dir == 0 { (k * 4 + e, k * 4 + e - 1) } else { (e * 4 + k, e * 4 + k - 4) };
        *o = if (q.nz_mask >> rp) & 1 != 0 || (q.nz_mask >> rq) & 1 != 0 {
            2
        } else if same_motion(q, rp, q, rq) {
            0
        } else {
            motion_bs(&qm.block(rp), &qm.block(rq), ylim)
        };
    }
    out
}

/// Boundary strengths of an inter macroblock (8.7.2.1).
fn inter_mb_bs<T: Pixel>(pic: &PicState<T>, q: &MbState, sq: &SliceInfo, left: Option<usize>, top: Option<usize>) -> MbBs {
    let mut bs = [[[0u8; 4]; 4]; 2];
    let ylim = if sq.field { 2 } else { 4 };
    let t8 = q.transform_8x8;
    let c422 = pic.planes.fmt.c422;
    let q_uniform = (0..2).all(|l| {
        let r = q.ref_idx[l];
        r[1] == r[0] && r[2] == r[0] && r[3] == r[0] && q.mv[l].iter().all(|m| *m == q.mv[l][0])
    });
    let mut qm = MbMotion::new(q, sq);
    for (dir, neighbor) in [left, top].into_iter().enumerate() {
        if let Some(n) = neighbor {
            bs[dir][0] = inter_outer_edge_bs(pic, &pic.mbs[n], q, &mut qm, dir, sq.field);
        }
        if q_uniform && q.nz_mask == 0 {
            // one motion for the whole MB and no coefficients: all internal edges have bS 0
            continue;
        }
        for e in 1..4 {
            if edge_needed(t8, c422, dir, e) {
                bs[dir][e] = inter_inner_edge_bs(q, &mut qm, dir, e, ylim);
            }
        }
    }
    bs
}

/// Slice-level filter offsets (`FilterOffsetA` / `FilterOffsetB`).
#[derive(Clone, Copy)]
struct FilterOffsets {
    alpha: i32,
    beta: i32,
}

/// Edge filter parameters for neighbouring QPs `qpp` / `qpq` (8.7.2.2); `shift` is
/// BitDepth − 8 of the plane (α, β and tC0 scale with the bit depth, 8-460, 8-461, 8-469).
fn edge_params(qpp: i32, qpq: i32, b: [u8; 4], off: FilterOffsets, shift: u32) -> EdgeParams {
    let qpav = (qpp + qpq + 1) >> 1;
    let index_a = (qpav + off.alpha).clamp(0, 51) as usize;
    let index_b = (qpav + off.beta).clamp(0, 51) as usize;
    let tc = |b: u8| if (1..4).contains(&b) { (TC0[index_a][b as usize - 1] as i32) << shift } else { 0 };
    EdgeParams {
        bs: b,
        tc0: [tc(b[0]), tc(b[1]), tc(b[2]), tc(b[3])],
        alpha: (ALPHA[index_a] as i32) << shift,
        beta: (BETA[index_b] as i32) << shift,
    }
}

/// Everything the per-plane edge filters need to know about one macroblock.
struct MbEdges {
    bs: MbBs,
    offsets: FilterOffsets,
    mx: usize,
    /// The macroblock's first luma and chroma row.
    lrow: usize,
    crow: usize,
    q_qp: i32,
    q_qpc: [i32; 2],
    /// (luma QP, chroma QPs) of the left and top neighbours.
    p_qp: [Option<(i32, [i32; 2])>; 2],
    /// transform_size_8x8_flag: the internal luma edges 1 and 3 are not filtered.
    t8: bool,
}

/// Filter luma edge `e` of direction `dir` of one macroblock.
#[inline(always)]
fn filter_luma_edge<T: Pixel>(planes: &mut Planes<T>, m: &MbEdges, dir: usize, e: usize) {
    if m.bs[dir][e] == [0; 4] || (m.t8 && e % 2 == 1) {
        return;
    }
    let qpp = if e == 0 { m.p_qp[dir].map(|p| p.0).unwrap_or(m.q_qp) } else { m.q_qp };
    let fmt = planes.fmt;
    let ep = edge_params(qpp, m.q_qp, m.bs[dir][e], m.offsets, u32::from(fmt.bit_depth_luma) - 8);
    if ep.alpha == 0 || ep.beta == 0 {
        // filterSamplesFlag needs |p0 - q0| < alpha and |p1 - p0| < beta (8.7.2.2): no sample of
        // the edge changes (low QPs)
        return;
    }
    let (stride, y) = (planes.width, m.lrow);
    let max = fmt.max_luma() as i16;
    if dir == 0 {
        T::filter_vertical::<16>(&mut planes.y, stride, m.mx * 16 + e * 4, y, &ep, false, max);
    } else {
        T::filter_horizontal::<16>(&mut planes.y, stride, m.mx * 16, y + e * 4, &ep, false, max);
    }
}

/// Filter the luma edges of one macroblock.
fn filter_luma_edges<T: Pixel>(planes: &mut Planes<T>, m: &MbEdges) {
    for dir in 0..2 {
        for e in 0..4 {
            filter_luma_edge(planes, m, dir, e);
        }
    }
}

/// Chroma edges of direction `dir` in a macroblock: the vertical ones at chroma x 0 and 4, the
/// horizontal ones at chroma y 0 and 4 (4:2:0) or 0, 4, 8 and 12 (4:2:2).
#[inline(always)]
fn chroma_edges(c422: bool, dir: usize) -> usize {
    if c422 && dir == 1 { 4 } else { 2 }
}

/// Filter chroma edge `ce` (at chroma sample 4 * `ce`) of direction `dir` of component `c`. Its
/// bS is that of the luma edge holding the corresponding luma samples (8.7.2): luma edge 2 * `ce`,
/// or `ce` for the horizontal edges of 4:2:2 chroma, which has the luma height.
#[inline(always)]
fn filter_chroma_edge<T: Pixel>(planes: &mut Planes<T>, m: &MbEdges, c: usize, dir: usize, ce: usize) {
    let fmt = planes.fmt;
    let e = if dir == 1 && fmt.c422 { ce } else { ce * 2 };
    if m.bs[dir][e] == [0; 4] {
        return;
    }
    let qpp = if e == 0 { m.p_qp[dir].map(|p| p.1[c]).unwrap_or(m.q_qpc[c]) } else { m.q_qpc[c] };
    let ep = edge_params(qpp, m.q_qpc[c], m.bs[dir][e], m.offsets, u32::from(fmt.bit_depth_chroma) - 8);
    if ep.alpha == 0 || ep.beta == 0 {
        return;
    }
    let (stride, y) = (planes.cwidth, m.crow);
    let pix = if c == 0 { &mut planes.cb } else { &mut planes.cr };
    let max = fmt.max_chroma() as i16;
    match (dir, fmt.c422) {
        (0, false) => T::filter_vertical::<8>(pix, stride, m.mx * 8 + ce * 4, y, &ep, true, max),
        (0, true) => T::filter_vertical::<16>(pix, stride, m.mx * 8 + ce * 4, y, &ep, true, max),
        _ => T::filter_horizontal::<8>(pix, stride, m.mx * 8, y + ce * 4, &ep, true, max),
    }
}

/// Filter the chroma edges of one macroblock.
fn filter_chroma_edges<T: Pixel>(planes: &mut Planes<T>, m: &MbEdges) {
    let c422 = planes.fmt.c422;
    for c in 0..2 {
        for dir in 0..2 {
            for ce in 0..chroma_edges(c422, dir) {
                filter_chroma_edge(planes, m, c, dir, ce);
            }
        }
    }
}

/// Deblock one macroblock (macroblocks must be processed in raster order).
pub fn deblock_mb<T: Pixel>(pic: &mut PicState<T>, addr: usize, mb_w: usize) {
    let q = &pic.mbs[addr];
    if q.slice_num == u32::MAX {
        return;
    }
    let sq = &pic.slices[q.slice_num as usize];
    if sq.disable_deblocking_filter_idc == 1 {
        return;
    }
    let (mx, my) = (addr % mb_w, addr / mb_w);
    let usable = |n: Option<usize>| -> Option<usize> {
        let n = n?;
        let st = &pic.mbs[n];
        if st.slice_num == u32::MAX || (sq.disable_deblocking_filter_idc == 2 && st.slice_num != q.slice_num) {
            return None;
        }
        Some(n)
    };
    let left = usable(if mx > 0 { Some(addr - 1) } else { None });
    let top = usable(if my > 0 { Some(addr - mb_w) } else { None });
    let c422 = pic.planes.fmt.c422;
    let bs = if q.kind.is_intra() { intra_mb_bs(q.transform_8x8, c422, left, top, sq.field) } else { inter_mb_bs(pic, q, sq, left, top) };
    let neighbor_qp = |n: Option<usize>| n.map(|n| (qp_of(&pic.mbs[n]), qpc_of(&pic.mbs[n])));
    let edges = MbEdges {
        bs,
        offsets: FilterOffsets { alpha: sq.alpha_offset, beta: sq.beta_offset },
        mx,
        lrow: my * 16,
        crow: my * pic.planes.fmt.mbhc(),
        q_qp: qp_of(q),
        q_qpc: qpc_of(q),
        p_qp: [neighbor_qp(left), neighbor_qp(top)],
        t8: q.transform_8x8,
    };
    filter_luma_edges(&mut pic.planes, &edges);
    filter_chroma_edges(&mut pic.planes, &edges);
}

/// Luma QP of a macroblock for deblocking (0 for I_PCM, 8.7.2).
fn qp_of(st: &MbState) -> i32 {
    if st.kind == MbKind::IPcm { 0 } else { i32::from(st.qp) }
}

/// Chroma QPs of a macroblock for deblocking (those of QPY 0 for I_PCM, which
/// [`MbState::qpc`] then holds, 8.7.2).
fn qpc_of(st: &MbState) -> [i32; 2] {
    st.qpc.map(i32::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The vectorised edge filter equals the per-line reference [`filter8`] on random edges
    /// (small differences across the edge so that every filter branch is taken), for 8- and
    /// 10-bit samples (α, β and tC0 scaled by the bit depth, the clip bound `max`).
    #[test]
    fn lane_filter_matches_per_line_reference() {
        let mut rng = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        for shift in [0u32, 2] {
            let max = (256i32 << shift) - 1;
            for iter in 0..20_000 {
                let chroma = iter % 3 == 0;
                let strong = iter % 4 == 1;
                let bs: [u8; 4] = if strong { [4; 4] } else { std::array::from_fn(|_| (next() % 4) as u8) };
                let index_a = (next() % 52) as usize;
                let index_b = (next() % 52) as usize;
                let tc = |b: u8| if (1..4).contains(&b) { (TC0[index_a][b as usize - 1] as i32) << shift } else { 0 };
                let ep = EdgeParams { bs, tc0: bs.map(tc), alpha: (ALPHA[index_a] as i32) << shift, beta: (BETA[index_b] as i32) << shift };
                let base = (next() % (max as u64 + 1)) as i32;
                let spread = (1 + (next() % 24) as i32) << shift;
                let mut lines = [[0u16; 8]; 16];
                for l in lines.iter_mut() {
                    for v in l.iter_mut() {
                        *v = (base + (next() % (2 * spread as u64 + 1)) as i32 - spread).clamp(0, max) as u16;
                    }
                }
                let n = if chroma { 8 } else { 16 };
                let mut want = lines;
                for (i, l) in want.iter_mut().enumerate().take(n) {
                    let k = i / (n / 4);
                    if bs[k] != 0 {
                        filter8(l, bs[k], ep.alpha, ep.beta, ep.tc0[k], chroma, max);
                    }
                }
                let got: Vec<[u16; 8]> = if chroma {
                    let mut s = [[0i16; 8]; 8];
                    for i in 0..8 {
                        for k in 0..8 {
                            s[k][i] = lines[i][k] as i16;
                        }
                    }
                    filter_lanes(&mut s, &ep, true, max as i16);
                    (0..8).map(|i| std::array::from_fn(|k| s[k][i] as u16)).collect()
                } else {
                    let mut s = [[0i16; 16]; 8];
                    for i in 0..16 {
                        for k in 0..8 {
                            s[k][i] = lines[i][k] as i16;
                        }
                    }
                    filter_lanes(&mut s, &ep, false, max as i16);
                    (0..16).map(|i| std::array::from_fn(|k| s[k][i] as u16)).collect()
                };
                assert_eq!(&got[..], &want[..n], "{} bit, iteration {iter}: bs {bs:?} indexA {index_a} indexB {index_b}", 8 + shift);
            }
        }
    }
}

#[cfg(test)]
mod speed {
    use super::*;

    /// Rough timing of the edge filters (`cargo test --release -p craft-video --features h264-decode,threads --lib edge_filter_speed -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn edge_filter_speed() {
        let (w, h) = (1024usize, 256usize);
        let mut pix: Vec<u8> = (0..w * h).map(|i| (128 + ((i * 7919) % 13) as i32 - 6) as u8).collect();
        let eps = [
            EdgeParams { bs: [4; 4], tc0: [0; 4], alpha: 40, beta: 9 },
            EdgeParams { bs: [3; 4], tc0: [2; 4], alpha: 40, beta: 9 },
            EdgeParams { bs: [2, 1, 0, 2], tc0: [1, 1, 0, 1], alpha: 40, beta: 9 },
        ];
        let t0 = std::time::Instant::now();
        let mut n = 0;
        for _ in 0..20 {
            for my in 1..h / 16 {
                for mx in 1..w / 16 {
                    for (j, ep) in eps.iter().enumerate() {
                        filter_horizontal::<16>(&mut pix, w, mx * 16, my * 16 + j * 4, ep, false);
                        n += 1;
                    }
                }
            }
        }
        let dt = t0.elapsed();
        let tv = std::time::Instant::now();
        for _ in 0..20 {
            for my in 1..h / 16 {
                for mx in 1..w / 16 {
                    for (j, ep) in eps.iter().enumerate() {
                        filter_vertical::<16>(&mut pix, w, mx * 16 + j * 4, my * 16, ep, false);
                    }
                }
            }
        }
        println!("vertical: {:.1} ns/edge", tv.elapsed().as_nanos() as f64 / n as f64);
        let t1 = std::time::Instant::now();
        for _ in 0..20 {
            for my in 1..h / 16 {
                for mx in 1..w / 16 {
                    for ep in eps.iter() {
                        for (vert, x, y) in [(true, mx * 16, my * 16), (false, mx * 16, my * 16)] {
                            for i in 0..16 {
                                let b = ep.bs[i / 4];
                                if b == 0 {
                                    continue;
                                }
                                let mut v = [0u8; 8];
                                for k in 0..8 {
                                    v[k] = if vert { pix[(y + i) * w + x - 4 + k] } else { pix[(y - 4 + k) * w + x + i] };
                                }
                                filter8(&mut v, b, ep.alpha, ep.beta, ep.tc0[i / 4], false, 255);
                                for k in 1..7 {
                                    if vert {
                                        pix[(y + i) * w + x - 4 + k] = v[k];
                                    } else {
                                        pix[(y - 4 + k) * w + x + i] = v[k];
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        println!("scalar reference (both): {:.1} ns/edge", t1.elapsed().as_nanos() as f64 / (2 * n) as f64);
        println!(
            "horizontal: {n} luma edges in {dt:?}: {:.1} ns/edge (checksum {})",
            dt.as_nanos() as f64 / n as f64,
            pix.iter().map(|&v| v as u64).sum::<u64>()
        );
    }
}
