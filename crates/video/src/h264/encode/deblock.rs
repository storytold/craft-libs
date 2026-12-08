//! In-loop deblocking filter (§8.7) for 4:2:0 frame, field and MBAFF frame pictures, 8 to 10 bits.
//!
//! Operates on a band of macroblock rows (of macroblock pair rows in an MBAFF frame) that begins at a slice
//! boundary; the top edge of the band is never filtered (slices are row aligned and either there is one slice, or
//! `disable_deblocking_filter_idc = 2` is used).

use crate::h264::encode::mbinfo::{MbInfo, Mv};
use crate::h264::encode::pixel::{Depth, Pixel};
use crate::h264::encode::slice::MAX_REFS;
use crate::h264::encode::tables::{ALPHA, BETA, TC0, chroma_qp_prime};

pub struct DeblockParams {
    pub alpha_offset: i32,
    pub beta_offset: i32,
    pub chroma_qp_offset: i32,
    /// Picture identity of each (list, ref_idx); two entries naming the same picture are equal.
    pub ref_ids: [[i32; MAX_REFS]; 2],
    pub depth: Depth,
    /// A field picture: its macroblocks are field macroblocks (8.7.2.1).
    pub field: bool,
    /// The picture identity of each (list, ref_idx) of the field macroblocks of an MBAFF frame, per their parity (the
    /// top or bottom macroblock of a pair): their references are fields.
    pub field_ref_ids: [[[i32; MAX_REFS]; 2]; 2],
}

/// A mutable band of rows of a padded plane: sample (x, y) with y relative to the band top.
pub struct BandPlane<'a, P> {
    pub data: &'a mut [P],
    pub stride: usize,
    pub pad: usize,
}

impl<P> BandPlane<'_, P> {
    #[inline]
    fn idx(&self, x: usize, y: usize) -> usize {
        y * self.stride + self.pad + x
    }
}

#[inline]
fn nz8(m: &MbInfo, blk: usize) -> bool {
    if m.t8x8 {
        let (x, y) = ((blk & 3) >> 1, (blk >> 2) >> 1);
        let b = y * 8 + x * 2;
        m.nnz[b] | m.nnz[b + 1] | m.nnz[b + 4] | m.nnz[b + 5] != 0
    } else {
        m.nnz[blk] != 0
    }
}

/// Whether two vectors differ by a quarter-sample step of 4 or more; vertically, of a field macroblock, by 2
/// (4 in quarter frame samples is 2 in quarter field samples, 8.7.2.1).
#[inline]
fn mvdiff(a: Mv, b: Mv, ylim: i32) -> bool {
    (a.x as i32 - b.x as i32).abs() >= 4 || (a.y as i32 - b.y as i32).abs() >= ylim
}

fn bs_inter(p: &MbInfo, ip: usize, q: &MbInfo, iq: usize, ids: &[[i32; MAX_REFS]; 2], ylim: i32) -> u8 {
    if nz8(p, ip) || nz8(q, iq) {
        return 2;
    }
    bs_motion(p, ip, q, iq, ids, ylim)
}

/// The motion part of bS (1 or 0) between two inter blocks without coefficients.
fn bs_motion(p: &MbInfo, ip: usize, q: &MbInfo, iq: usize, ids: &[[i32; MAX_REFS]; 2], ylim: i32) -> u8 {
    let rp = [p.ref_at(0, ip), p.ref_at(1, ip)];
    let rq = [q.ref_at(0, iq), q.ref_at(1, iq)];
    // The picture each prediction refers to, whatever list and index name it.
    let pic = |r: i8, l: usize| if r >= 0 { ids[l].get(r as usize).copied().unwrap_or(-1) } else { -1 };
    let mvdiff = |a: Mv, b: Mv| mvdiff(a, b, ylim);
    let pp = [pic(rp[0], 0), pic(rp[1], 1)];
    let pq = [pic(rq[0], 0), pic(rq[1], 1)];
    let np = (pp[0] >= 0) as u8 + (pp[1] >= 0) as u8;
    let nq = (pq[0] >= 0) as u8 + (pq[1] >= 0) as u8;
    if np != nq {
        return 1;
    }
    if np == 1 {
        let (a, ma) = if pp[0] >= 0 { (pp[0], p.mv[0][ip]) } else { (pp[1], p.mv[1][ip]) };
        let (b, mb) = if pq[0] >= 0 { (pq[0], q.mv[0][iq]) } else { (pq[1], q.mv[1][iq]) };
        if a != b {
            return 1;
        }
        return mvdiff(ma, mb) as u8;
    }
    if np == 0 {
        return 0;
    }
    // two motion vectors each
    let (mp0, mp1, mq0, mq1) = (p.mv[0][ip], p.mv[1][ip], q.mv[0][iq], q.mv[1][iq]);
    let same_set = (pp[0] == pq[0] && pp[1] == pq[1]) || (pp[0] == pq[1] && pp[1] == pq[0]);
    if !same_set {
        return 1;
    }
    if pp[0] != pp[1] {
        // two different pictures: compare mvs referring to the same picture
        if pp[0] == pq[0] { (mvdiff(mp0, mq0) || mvdiff(mp1, mq1)) as u8 } else { (mvdiff(mp0, mq1) || mvdiff(mp1, mq0)) as u8 }
    } else {
        ((mvdiff(mp0, mq0) || mvdiff(mp1, mq1)) && (mvdiff(mp0, mq1) || mvdiff(mp1, mq0))) as u8
    }
}

/// bS of one edge segment. Next to an intra macroblock a macroblock edge is 4, except a horizontal edge between
/// field macroblocks, which is 3 (8.7.2.1).
#[inline]
#[allow(clippy::too_many_arguments)]
fn bs_of(p: &MbInfo, ip: usize, q: &MbInfo, iq: usize, mb_edge: bool, horizontal: bool, dp: &DeblockParams) -> u8 {
    if p.kind.is_intra() || q.kind.is_intra() {
        return if mb_edge && !(horizontal && dp.field) { 4 } else { 3 };
    }
    bs_inter(p, ip, q, iq, &dp.ref_ids, if dp.field { 2 } else { 4 })
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn filter_luma<P: Pixel>(d: &mut [P], q0i: usize, step: usize, bs: u8, alpha: i32, beta: i32, tc0: i32, dep: Depth) {
    let p0 = d[q0i - step].get();
    let q0 = d[q0i].get();
    let p1 = d[q0i - 2 * step].get();
    let q1 = d[q0i + step].get();
    if (p0 - q0).abs() >= alpha || (p1 - p0).abs() >= beta || (q1 - q0).abs() >= beta {
        return;
    }
    let p2 = d[q0i - 3 * step].get();
    let q2 = d[q0i + 2 * step].get();
    let ap = (p2 - p0).abs();
    let aq = (q2 - q0).abs();
    if bs < 4 {
        let tc = tc0 + (ap < beta) as i32 + (aq < beta) as i32;
        let delta = ((((q0 - p0) << 2) + (p1 - q1) + 4) >> 3).clamp(-tc, tc);
        d[q0i - step] = P::clip(p0 + delta, dep);
        d[q0i] = P::clip(q0 - delta, dep);
        if ap < beta {
            d[q0i - 2 * step] = P::of(p1 + ((p2 + ((p0 + q0 + 1) >> 1) - (p1 << 1)) >> 1).clamp(-tc0, tc0));
        }
        if aq < beta {
            d[q0i + step] = P::of(q1 + ((q2 + ((p0 + q0 + 1) >> 1) - (q1 << 1)) >> 1).clamp(-tc0, tc0));
        }
    } else {
        let p3 = d[q0i - 4 * step].get();
        let q3 = d[q0i + 3 * step].get();
        let strong = (p0 - q0).abs() < ((alpha >> 2) + 2);
        if ap < beta && strong {
            d[q0i - step] = P::of((p2 + 2 * p1 + 2 * p0 + 2 * q0 + q1 + 4) >> 3);
            d[q0i - 2 * step] = P::of((p2 + p1 + p0 + q0 + 2) >> 2);
            d[q0i - 3 * step] = P::of((2 * p3 + 3 * p2 + p1 + p0 + q0 + 4) >> 3);
        } else {
            d[q0i - step] = P::of((2 * p1 + p0 + q1 + 2) >> 2);
        }
        if aq < beta && strong {
            d[q0i] = P::of((p1 + 2 * p0 + 2 * q0 + 2 * q1 + q2 + 4) >> 3);
            d[q0i + step] = P::of((p0 + q0 + q1 + q2 + 2) >> 2);
            d[q0i + 2 * step] = P::of((2 * q3 + 3 * q2 + q1 + q0 + p0 + 4) >> 3);
        } else {
            d[q0i] = P::of((2 * q1 + q0 + p1 + 2) >> 2);
        }
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn filter_chroma<P: Pixel>(d: &mut [P], q0i: usize, step: usize, bs: u8, alpha: i32, beta: i32, tc0: i32, dep: Depth) {
    let p0 = d[q0i - step].get();
    let q0 = d[q0i].get();
    let p1 = d[q0i - 2 * step].get();
    let q1 = d[q0i + step].get();
    if (p0 - q0).abs() >= alpha || (p1 - p0).abs() >= beta || (q1 - q0).abs() >= beta {
        return;
    }
    if bs < 4 {
        let tc = tc0 + 1;
        let delta = ((((q0 - p0) << 2) + (p1 - q1) + 4) >> 3).clamp(-tc, tc);
        d[q0i - step] = P::clip(p0 + delta, dep);
        d[q0i] = P::clip(q0 - delta, dep);
    } else {
        d[q0i - step] = P::of((2 * p1 + p0 + q1 + 2) >> 2);
        d[q0i] = P::of((2 * q1 + q0 + p1 + 2) >> 2);
    }
}

struct EdgeQ {
    alpha: i32,
    beta: i32,
    idx_a: usize,
    /// tC0 scale, 1 << (BitDepth - 8) (§8.7.2.3).
    tc_scale: i32,
}

impl EdgeQ {
    #[inline]
    fn tc0(&self, bs: u8) -> i32 {
        if bs < 4 { TC0[self.idx_a][bs as usize - 1] as i32 * self.tc_scale } else { 0 }
    }
}

/// Edge thresholds from the unprimed QPs (QPY, or QPC for chroma) of the two macroblocks; α and β are
/// scaled by 1 << (BitDepth - 8) (§8.7.2.2).
fn edge_q(qp_p: i32, qp_q: i32, dp: &DeblockParams) -> EdgeQ {
    let qav = (qp_p + qp_q + 1) >> 1;
    let ia = (qav + dp.alpha_offset).clamp(0, 51) as usize;
    let ib = (qav + dp.beta_offset).clamp(0, 51) as usize;
    let sh = dp.depth.shift;
    EdgeQ { alpha: (ALPHA[ia] as i32) << sh, beta: (BETA[ib] as i32) << sh, idx_a: ia, tc_scale: 1 << sh }
}

/// Deblock `rows` macroblock rows of a band. `mbs` holds the band's MbInfo (row-major, `mbw` wide).
pub fn deblock_band<'a, P: Pixel>(
    y: &mut BandPlane<'a, P>,
    u: &mut BandPlane<'a, P>,
    v: &mut BandPlane<'a, P>,
    mbs: &[MbInfo],
    mbw: usize,
    rows: usize,
    dp: &DeblockParams,
) {
    let off = dp.depth.qp_offset;
    for my in 0..rows {
        for mx in 0..mbw {
            let q = &mbs[my * mbw + mx];
            // MbInfo::qp is QP'Y; the filter works on QPY and QPC.
            let yqp = |m: &MbInfo| m.qp as i32 - off;
            let cqp = |m: &MbInfo| chroma_qp_prime(m.qp as i32, dp.chroma_qp_offset, off) as i32 - off;
            // ---- vertical edges (dir 0) then horizontal (dir 1)
            for dir in 0..2 {
                let mut bs_all = [[0u8; 4]; 4];
                for e in 0..4 {
                    if e == 0 && ((dir == 0 && mx == 0) || (dir == 1 && my == 0)) {
                        continue;
                    }
                    if e & 1 == 1 && q.t8x8 {
                        continue;
                    }
                    let p_mb = if e == 0 { if dir == 0 { &mbs[my * mbw + mx - 1] } else { &mbs[(my - 1) * mbw + mx] } } else { q };
                    let mut bs = [0u8; 4];
                    for s in 0..4 {
                        let (iq, ip) = if dir == 0 {
                            let iq = s * 4 + e;
                            (iq, if e == 0 { s * 4 + 3 } else { iq - 1 })
                        } else {
                            let iq = e * 4 + s;
                            (iq, if e == 0 { 12 + s } else { iq - 4 })
                        };
                        bs[s] = bs_of(p_mb, ip, q, iq, e == 0, dir == 1, dp);
                    }
                    bs_all[e] = bs;
                    if bs == [0; 4] {
                        continue;
                    }
                    let eq = edge_q(yqp(p_mb), yqp(q), dp);
                    if eq.alpha == 0 || eq.beta == 0 {
                        continue;
                    }
                    for k in 0..16 {
                        let b = bs[k >> 2];
                        if b == 0 {
                            continue;
                        }
                        let (qi, step) =
                            if dir == 0 { (y.idx(mx * 16 + e * 4, my * 16 + k), 1) } else { (y.idx(mx * 16 + k, my * 16 + e * 4), y.stride) };
                        filter_luma(y.data, qi, step, b, eq.alpha, eq.beta, eq.tc0(b), dp.depth);
                    }
                }
                // chroma edges 0 and 2 (chroma sample offsets 0 and 4)
                for e in [0usize, 2] {
                    if e == 0 && ((dir == 0 && mx == 0) || (dir == 1 && my == 0)) {
                        continue;
                    }
                    let bs = bs_all[e];
                    if bs == [0; 4] {
                        continue;
                    }
                    let p_mb = if e == 0 { if dir == 0 { &mbs[my * mbw + mx - 1] } else { &mbs[(my - 1) * mbw + mx] } } else { q };
                    let eq = edge_q(cqp(p_mb), cqp(q), dp);
                    if eq.alpha == 0 || eq.beta == 0 {
                        continue;
                    }
                    for plane in [&mut *u, &mut *v] {
                        for k in 0..8 {
                            let b = bs[k >> 1];
                            if b == 0 {
                                continue;
                            }
                            let (qi, step) = if dir == 0 {
                                (plane.idx(mx * 8 + e * 2, my * 8 + k), 1)
                            } else {
                                (plane.idx(mx * 8 + k, my * 8 + e * 2), plane.stride)
                            };
                            filter_chroma(plane.data, qi, step, b, eq.alpha, eq.beta, eq.tc0(b), dp.depth);
                        }
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------ MBAFF frames

/// A luma or chroma plane of a band and where the current macroblock's lines are in it.
struct Lines {
    /// Band row of the macroblock's line 0, and rows between two of its lines (2 for a field macroblock).
    row0: usize,
    step: usize,
}

/// Filter the luma lines `ks` of a vertical edge at band column `x`, line k of the macroblock at band row
/// `row(k)`, with bS `bs(k)` and thresholds from qPp `qpp(k)` and qPq.
#[allow(clippy::too_many_arguments)]
fn filter_vertical_lines<P: Pixel>(
    pl: &mut BandPlane<'_, P>,
    x: usize,
    n: usize,
    row: impl Fn(usize) -> usize,
    bs: impl Fn(usize) -> u8,
    qpp: impl Fn(usize) -> i32,
    qpq: i32,
    chroma: bool,
    dp: &DeblockParams,
) {
    for k in 0..n {
        let b = bs(k);
        if b == 0 {
            continue;
        }
        let eq = edge_q(qpp(k), qpq, dp);
        if eq.alpha == 0 || eq.beta == 0 {
            continue;
        }
        let qi = pl.idx(x, row(k));
        if chroma {
            filter_chroma(pl.data, qi, 1, b, eq.alpha, eq.beta, eq.tc0(b), dp.depth);
        } else {
            filter_luma(pl.data, qi, 1, b, eq.alpha, eq.beta, eq.tc0(b), dp.depth);
        }
    }
}

/// Filter a horizontal edge of `n` samples from band column `x0`, the q0 samples on band row `row_q0` and the lines
/// across it `step` rows apart, with bS `bs[k * 4 / n]` per sample k.
#[allow(clippy::too_many_arguments)]
fn filter_horizontal<P: Pixel>(
    pl: &mut BandPlane<'_, P>,
    x0: usize,
    n: usize,
    row_q0: usize,
    step: usize,
    bs: [u8; 4],
    qpp: i32,
    qpq: i32,
    chroma: bool,
    dp: &DeblockParams,
) {
    if bs == [0; 4] {
        return;
    }
    let eq = edge_q(qpp, qpq, dp);
    if eq.alpha == 0 || eq.beta == 0 {
        return;
    }
    let st = step * pl.stride;
    for k in 0..n {
        let b = bs[k * 4 / n];
        if b == 0 {
            continue;
        }
        let qi = pl.idx(x0 + k, row_q0);
        if chroma {
            filter_chroma(pl.data, qi, st, b, eq.alpha, eq.beta, eq.tc0(b), dp.depth);
        } else {
            filter_luma(pl.data, qi, st, b, eq.alpha, eq.beta, eq.tc0(b), dp.depth);
        }
    }
}

/// Deblock the macroblock pair rows of a band of an MBAFF frame (`rows` macroblock rows, even), macroblocks in
/// decoding order: pair by pair, the top macroblock of a pair first (8.7). `mbs` holds the band's macroblock
/// information row by row, a pair's top macroblock on an even row and its bottom one below.
pub fn deblock_band_mbaff<'a, P: Pixel>(
    y: &mut BandPlane<'a, P>,
    u: &mut BandPlane<'a, P>,
    v: &mut BandPlane<'a, P>,
    mbs: &[MbInfo],
    mbw: usize,
    rows: usize,
    dp: &DeblockParams,
) {
    for pr in 0..rows / 2 {
        for mx in 0..mbw {
            for b in 0..2 {
                deblock_mbaff_mb(y, u, v, mbs, mbw, (mx, pr, b), dp);
            }
        }
    }
}

/// Deblock macroblock `b` (0 top, 1 bottom) of pair (`mx`, `pr`) of an MBAFF frame. A field macroblock filters its
/// own lines, every other row of its pair. A left edge between a frame and a field pair is filtered line by line,
/// each line's p samples in the left macroblock holding that row (8.7.1); the top edge of a frame macroblock under a
/// field pair is filtered once per field (8.7, step 3c). Edges between pairs of different structure take bS 1 at least
/// and never compare motion (mixedModeEdgeFlag, 8.7.2.1).
#[allow(clippy::too_many_arguments)]
fn deblock_mbaff_mb<'a, P: Pixel>(
    y: &mut BandPlane<'a, P>,
    u: &mut BandPlane<'a, P>,
    v: &mut BandPlane<'a, P>,
    mbs: &[MbInfo],
    mbw: usize,
    (mx, pr, b): (usize, usize, usize),
    dp: &DeblockParams,
) {
    let my = 2 * pr + b;
    let at = |row: usize, x: usize| &mbs[row * mbw + x];
    let q = at(my, mx);
    let off = dp.depth.qp_offset;
    let yqp = |m: &MbInfo| m.qp as i32 - off;
    let cqp = |m: &MbInfo| chroma_qp_prime(m.qp as i32, dp.chroma_qp_offset, off) as i32 - off;
    let fld = q.field;
    let luma = if fld { Lines { row0: 32 * pr + b, step: 2 } } else { Lines { row0: 16 * my, step: 1 } };
    let chroma = if fld { Lines { row0: 16 * pr + b, step: 2 } } else { Lines { row0: 8 * my, step: 1 } };
    let ids = if fld { &dp.field_ref_ids[b] } else { &dp.ref_ids };
    let ylim = if fld { 2 } else { 4 };
    let intra = |p: &MbInfo| p.kind.is_intra() || q.kind.is_intra();
    // bS of an edge between macroblocks of the same structure (or inside the current one)
    let bs_same = |p: &MbInfo, ip: usize, iq: usize, mb_edge: bool, horizontal: bool| -> u8 {
        if intra(p) {
            return if mb_edge && (!horizontal || !fld) { 4 } else { 3 };
        }
        bs_inter(p, ip, q, iq, ids, ylim)
    };
    // bS of an edge between pairs of different structure
    let bs_mixed = |p: &MbInfo, ip: usize, iq: usize, horizontal: bool| -> u8 {
        if intra(p) {
            return if horizontal { 3 } else { 4 };
        }
        if nz8(p, ip) || nz8(q, iq) { 2 } else { 1 }
    };

    // ---- left edge: the bS and left macroblock of each luma line
    let left_pair = (mx > 0).then(|| at(2 * pr, mx - 1));
    let left_mixed = left_pair.is_some_and(|l| l.field != fld);
    // the left macroblock (its row in `mbs`) and its line holding pair row `r` (0..32) of a pair of the other
    // structure: a field pair's macroblocks alternate rows, a frame pair's hold the upper and lower half
    let left_of = |r: usize| -> (usize, usize) { if fld { (2 * pr + r / 16, r % 16) } else { (2 * pr + r % 2, r / 2) } };
    let pair_row = |k: usize| if fld { 2 * k + b } else { 16 * b + k };
    let mut left_bs = [0u8; 16];
    let mut left_qp = [0i32; 16];
    if left_pair.is_some() {
        for k in 0..16 {
            let (prow, pl) = if left_mixed { left_of(pair_row(k)) } else { (my, k) };
            let p = at(prow, mx - 1);
            let (ip, iq) = ((pl / 4) * 4 + 3, (k / 4) * 4);
            left_bs[k] = if left_mixed { bs_mixed(p, ip, iq, false) } else { bs_same(p, ip, iq, true, false) };
            left_qp[k] = yqp(p);
        }
        filter_vertical_lines(y, mx * 16, 16, |k| luma.row0 + k * luma.step, |k| left_bs[k], |k| left_qp[k], yqp(q), false, dp);
    }
    // ---- internal vertical edges
    let mut bs_int = [[[0u8; 4]; 4]; 2];
    for e in 1..4 {
        if e & 1 == 1 && q.t8x8 {
            continue;
        }
        bs_int[0][e] = std::array::from_fn(|s| bs_same(q, s * 4 + e - 1, s * 4 + e, false, false));
        filter_vertical_lines(y, mx * 16 + e * 4, 16, |k| luma.row0 + k * luma.step, |k| bs_int[0][e][k / 4], |_| yqp(q), yqp(q), false, dp);
    }
    // ---- top edge
    enum Top<'m> {
        None,
        /// One edge with macroblock `p`, of the other structure for `mixed`.
        Edge(&'m MbInfo, bool),
        /// A frame macroblock under a field pair: an edge per field with the pair's top and bottom macroblocks.
        Fields(&'m MbInfo, &'m MbInfo),
    }
    let top = if !fld && b == 1 {
        Top::Edge(at(my - 1, mx), false)
    } else if pr == 0 {
        Top::None
    } else {
        let (above_top, above_bottom) = (at(2 * pr - 2, mx), at(2 * pr - 1, mx));
        match (fld, above_top.field) {
            (false, false) => Top::Edge(above_bottom, false),
            (false, true) => Top::Fields(above_top, above_bottom),
            (true, true) => Top::Edge(if b == 0 { above_top } else { above_bottom }, false),
            (true, false) => Top::Edge(above_bottom, true),
        }
    };
    let top_bs = |p: &MbInfo, mixed: bool| -> [u8; 4] {
        std::array::from_fn(|s| if mixed { bs_mixed(p, 12 + s, s, true) } else { bs_same(p, 12 + s, s, true, true) })
    };
    match top {
        Top::None => {}
        Top::Edge(p, mixed) => filter_horizontal(y, mx * 16, 16, luma.row0, luma.step, top_bs(p, mixed), yqp(p), yqp(q), false, dp),
        Top::Fields(pt, pb) => {
            for (k, p) in [pt, pb].into_iter().enumerate() {
                filter_horizontal(y, mx * 16, 16, luma.row0 + k, 2, top_bs(p, true), yqp(p), yqp(q), false, dp);
            }
        }
    }
    // ---- internal horizontal edges
    for e in 1..4 {
        if e & 1 == 1 && q.t8x8 {
            continue;
        }
        bs_int[1][e] = std::array::from_fn(|s| bs_same(q, (e - 1) * 4 + s, e * 4 + s, false, true));
        filter_horizontal(y, mx * 16, 16, luma.row0 + 4 * e * luma.step, luma.step, bs_int[1][e], yqp(q), yqp(q), false, dp);
    }

    // ---- chroma, each plane: left edge, internal vertical edge, top edge, internal horizontal edge
    // chroma line c takes the bS of the luma line of the same field holding luma row 2c of that field: line 2c of a
    // field macroblock, 4 * (c / 2) + c % 2 of a frame one (8.7.2)
    let cluma = |c: usize| if fld { 2 * c } else { 4 * (c / 2) + c % 2 };
    // the left macroblock holding chroma pair row `r` (0..16): the one holding luma pair row 2r - r % 2
    let cpair_row = |c: usize| if fld { 2 * c + b } else { 8 * b + c };
    for plane in [&mut *u, &mut *v] {
        if left_pair.is_some() {
            let cqpp = |c: usize| {
                let prow = if left_mixed {
                    let r = cpair_row(c);
                    left_of(2 * r - r % 2).0
                } else {
                    my
                };
                cqp(at(prow, mx - 1))
            };
            filter_vertical_lines(plane, mx * 8, 8, |c| chroma.row0 + c * chroma.step, |c| left_bs[cluma(c)], cqpp, cqp(q), true, dp);
        }
        filter_vertical_lines(plane, mx * 8 + 4, 8, |c| chroma.row0 + c * chroma.step, |c| bs_int[0][2][(2 * c) / 4], |_| cqp(q), cqp(q), true, dp);
        match top {
            Top::None => {}
            Top::Edge(p, mixed) => filter_horizontal(plane, mx * 8, 8, chroma.row0, chroma.step, top_bs(p, mixed), cqp(p), cqp(q), true, dp),
            Top::Fields(pt, pb) => {
                for (k, p) in [pt, pb].into_iter().enumerate() {
                    filter_horizontal(plane, mx * 8, 8, chroma.row0 + k, 2, top_bs(p, true), cqp(p), cqp(q), true, dp);
                }
            }
        }
        filter_horizontal(plane, mx * 8, 8, chroma.row0 + 4 * chroma.step, chroma.step, bs_int[1][2], cqp(q), cqp(q), true, dp);
    }
}
