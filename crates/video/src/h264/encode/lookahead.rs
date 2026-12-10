//! Cheap half-resolution analysis used for rate control, scene-cut detection and adaptive quantisation.

use crate::h264::encode::dsp::{block_var, sad, satd};
use crate::h264::encode::picture::Frame;
use crate::h264::encode::pixel::Pixel;

/// Half-resolution 8-bit luma (2x2 box filtered) of the macroblock-aligned picture. Higher bit depths are
/// scaled down to 8 bits, so rate control and scene-cut decisions see the same numbers at every depth.
#[derive(Clone)]
pub struct LowRes {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

impl LowRes {
    pub fn new<P: Pixel>(f: &Frame<P>, shift: u32) -> Self {
        let (w, h) = (f.y.w / 2, f.y.h / 2);
        let mut data = vec![0u8; w * h];
        let row = |y: usize, out: &mut [u8]| {
            let r0 = f.y.idx(0, (2 * y) as isize);
            let r1 = f.y.idx(0, (2 * y + 1) as isize);
            for x in 0..w {
                let s = f.y.data[r0 + 2 * x].get() + f.y.data[r0 + 2 * x + 1].get() + f.y.data[r1 + 2 * x].get() + f.y.data[r1 + 2 * x + 1].get();
                out[x] = ((s + (2 << shift)) >> (2 + shift)).min(255) as u8;
            }
        };
        #[cfg(feature = "threads")]
        {
            use rayon::prelude::*;
            data.par_chunks_mut(w).enumerate().for_each(|(y, r)| row(y, r));
        }
        #[cfg(not(feature = "threads"))]
        for (y, r) in data.chunks_mut(w).enumerate() {
            row(y, r);
        }
        LowRes { w, h, data }
    }
}

/// Per-frame complexity estimates (sum over 8x8 low-res blocks, i.e. per macroblock).
#[derive(Clone, Copy, Debug, Default)]
pub struct Complexity {
    pub intra: u64,
    /// Inter cost against the previous frame (min with intra per block); equals `intra` when there is no previous frame.
    pub inter: u64,
}

fn block_rows<F: Fn(usize) -> (u64, u64) + Sync + Send>(rows: usize, f: F) -> (u64, u64) {
    #[cfg(feature = "threads")]
    {
        use rayon::prelude::*;
        (0..rows).into_par_iter().map(f).reduce(|| (0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
    }
    #[cfg(not(feature = "threads"))]
    {
        (0..rows).map(f).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
    }
}

/// The intra cost of the 8x8 low-resolution block at (`x0`, `y0`): the best of DC / H / V predictions from the source
/// neighbours, by SATD.
fn intra_block(cur: &LowRes, x0: usize, y0: usize) -> u64 {
    let base = y0 * cur.w + x0;
    let mut blk = [0u8; 64];
    let mut best = u32::MAX;
    for mode in 0..3 {
        if (mode == 1 && x0 == 0) || (mode == 2 && y0 == 0) {
            continue;
        }
        for y in 0..8 {
            for x in 0..8 {
                blk[y * 8 + x] = match mode {
                    0 => {
                        if x0 > 0 && y0 > 0 {
                            ((cur.data[(y0 - 1) * cur.w + x0 + x] as u32 + cur.data[(y0 + y) * cur.w + x0 - 1] as u32) / 2) as u8
                        } else {
                            128
                        }
                    }
                    1 => cur.data[(y0 + y) * cur.w + x0 - 1],
                    _ => cur.data[(y0 - 1) * cur.w + x0 + x],
                };
            }
        }
        best = best.min(satd(&cur.data[base..], cur.w, &blk, 8, 8, 8));
    }
    best as u64 + 16
}

/// SAD of the 8x8 block at (`x0`, `y0`) of `cur` against `p` displaced by `mv` (whole low-resolution samples), or `None`
/// when the displaced block leaves `p`.
fn sad_at(cur: &LowRes, p: &LowRes, x0: usize, y0: usize, mv: (i32, i32)) -> Option<u32> {
    let (x, y) = (x0 as i32 + mv.0, y0 as i32 + mv.1);
    if x < 0 || y < 0 || x + 8 > p.w as i32 || y + 8 > p.h as i32 {
        return None;
    }
    Some(sad(&cur.data[y0 * cur.w + x0..], cur.w, &p.data[y as usize * p.w + x as usize..], p.w, 8, 8))
}

/// Diamond search on SAD from the best of `starts` (and the zero vector), at most `rounds` steps.
fn diamond(cur: &LowRes, p: &LowRes, x0: usize, y0: usize, starts: &[(i32, i32)], rounds: usize) -> (i32, i32) {
    let mut bmv = (0i32, 0i32);
    let mut bc = sad_at(cur, p, x0, y0, bmv).unwrap_or(u32::MAX);
    for &s in starts {
        if s != bmv
            && let Some(c) = sad_at(cur, p, x0, y0, s)
            && c < bc
        {
            (bmv, bc) = (s, c);
        }
    }
    for _ in 0..rounds {
        let c = bmv;
        for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-2, 0), (2, 0), (0, -2), (0, 2)] {
            if let Some(k) = sad_at(cur, p, x0, y0, (c.0 + dx, c.1 + dy))
                && k < bc
            {
                bc = k;
                bmv = (c.0 + dx, c.1 + dy);
            }
        }
        if bmv == c {
            break;
        }
    }
    bmv
}

/// The frame's complexity against the frames it is predicted from: per 8x8 low-resolution block the cheaper of its
/// intra cost and its best inter cost against any of `refs` (the intra cost alone without references).
pub fn complexity(cur: &LowRes, refs: &[&LowRes]) -> Complexity {
    let bw = cur.w / 8;
    let bh = cur.h / 8;
    let (intra, inter) = block_rows(bh, |by| {
        let mut ci = 0u64;
        let mut cp = 0u64;
        for bx in 0..bw {
            let (x0, y0) = (bx * 8, by * 8);
            let base = y0 * cur.w + x0;
            let intra_c = intra_block(cur, x0, y0);
            ci += intra_c;
            let mut block_inter = intra_c;
            for p in refs {
                // small diamond search on SAD, then SATD of the best
                let (mx, my) = diamond(cur, p, x0, y0, &[], 8);
                let x = (x0 as i32 + mx) as usize;
                let y = (y0 as i32 + my) as usize;
                let inter_c = satd(&cur.data[base..], cur.w, &p.data[y * p.w + x..], p.w, 8, 8) as u64 + 8;
                block_inter = block_inter.min(inter_c);
            }
            cp += block_inter;
        }
        (ci, cp)
    });
    Complexity { intra, inter }
}

/// The intra cost of every 8x8 low-resolution block (one per macroblock), in raster order.
pub fn intra_costs(cur: &LowRes) -> Vec<u32> {
    let bw = cur.w / 8;
    let mut out = vec![0u32; bw * (cur.h / 8)];
    let row = |by: usize, r: &mut [u32]| {
        for (bx, c) in r.iter_mut().enumerate() {
            *c = intra_block(cur, bx * 8, by * 8).min(u64::from(u32::MAX)) as u32;
        }
    };
    #[cfg(feature = "threads")]
    {
        use rayon::prelude::*;
        out.par_chunks_mut(bw.max(1)).enumerate().for_each(|(by, r)| row(by, r));
    }
    #[cfg(not(feature = "threads"))]
    for (by, r) in out.chunks_mut(bw.max(1)).enumerate() {
        row(by, r);
    }
    out
}

/// How each 8x8 low-resolution block of a frame is best predicted from the frames it refers to: its cost (the
/// intra cost when nothing predicts it better), where from (0: list 0, 1: list 1, 2: both, averaged, 3: intra) and the
/// vector of each list, in whole low-resolution samples.
pub struct Motion {
    pub cost: Vec<u32>,
    pub dir: Vec<u8>,
    pub mv: [Vec<(i16, i16)>; 2],
}

/// [`Motion`] of `cur` predicted from `l0` and (a B-frame) `l1`; `intra` holds its blocks' [`intra_costs`].
pub fn motion(cur: &LowRes, intra: &[u32], l0: &LowRes, l1: Option<&LowRes>) -> Motion {
    let bw = cur.w / 8;
    let n = bw * (cur.h / 8);
    let mut cost = vec![0u32; n];
    let mut dir = vec![3u8; n];
    let mut mv0 = vec![(0i16, 0i16); n];
    let mut mv1 = vec![(0i16, 0i16); n];
    let row = |by: usize, cost: &mut [u32], dir: &mut [u8], mv0: &mut [(i16, i16)], mv1: &mut [(i16, i16)]| {
        let mut left = [(0i32, 0i32); 2];
        let mut pred = [0u8; 64];
        for bx in 0..bw {
            let (x0, y0) = (bx * 8, by * 8);
            let b = by * bw + bx;
            let base = y0 * cur.w + x0;
            let mut best = (intra.get(b).copied().unwrap_or(u32::MAX), 3u8);
            let mut found = [None; 2];
            for (l, p) in [Some(l0), l1].into_iter().enumerate() {
                let Some(p) = p else { continue };
                let m = diamond(cur, p, x0, y0, &[left[l]], 16);
                let (x, y) = ((x0 as i32 + m.0) as usize, (y0 as i32 + m.1) as usize);
                let c = satd(&cur.data[base..], cur.w, &p.data[y * p.w + x..], p.w, 8, 8) + 8;
                if c < best.0 {
                    best = (c, l as u8);
                }
                left[l] = m;
                found[l] = Some((m, y * p.w + x));
            }
            if let (Some((_, i0)), Some((_, i1)), Some(p1)) = (found[0], found[1], l1) {
                for r in 0..8 {
                    for c in 0..8 {
                        pred[r * 8 + c] = ((u16::from(l0.data[i0 + r * l0.w + c]) + u16::from(p1.data[i1 + r * p1.w + c]) + 1) >> 1) as u8;
                    }
                }
                let c = satd(&cur.data[base..], cur.w, &pred, 8, 8, 8) + 12;
                if c < best.0 {
                    best = (c, 2);
                }
            }
            cost[bx] = best.0;
            dir[bx] = best.1;
            let clip = |m: (i32, i32)| (m.0.clamp(-32768, 32767) as i16, m.1.clamp(-32768, 32767) as i16);
            mv0[bx] = found[0].map_or((0, 0), |f| clip(f.0));
            mv1[bx] = found[1].map_or((0, 0), |f| clip(f.0));
        }
    };
    #[cfg(feature = "threads")]
    {
        use rayon::prelude::*;
        cost.par_chunks_mut(bw.max(1))
            .zip(dir.par_chunks_mut(bw.max(1)))
            .zip(mv0.par_chunks_mut(bw.max(1)))
            .zip(mv1.par_chunks_mut(bw.max(1)))
            .enumerate()
            .for_each(|(by, (((c, d), a), b))| row(by, c, d, a, b));
    }
    #[cfg(not(feature = "threads"))]
    for (by, (((c, d), a), b)) in
        cost.chunks_mut(bw.max(1)).zip(dir.chunks_mut(bw.max(1))).zip(mv0.chunks_mut(bw.max(1))).zip(mv1.chunks_mut(bw.max(1))).enumerate()
    {
        row(by, c, d, a, b);
    }
    Motion { cost, dir, mv: [mv0, mv1] }
}

/// One frame of a macroblock tree: its blocks' intra costs, how they are predicted, and the frames (indices into the
/// tree, coded before it) its lists refer to.
pub struct TreeFrame<'a> {
    pub intra: &'a [u32],
    pub motion: Option<&'a Motion>,
    pub refs: [Option<usize>; 2],
}

/// The macroblock tree: how much of the information of every block of every frame later frames take over, through
/// the blocks that predict from it and, in turn, the blocks that predict from those. `frames` are in coding order
/// (every frame after the frames it refers to) and `bw` blocks wide. A block passes on the part of its own information
/// (its intra cost) and of what it passes on in turn that prediction saves, `1 - cost / intra`, spread over the blocks
/// of its reference that its vector covers, by area (half to each reference when it is predicted from both).
pub fn propagate(frames: &[TreeFrame<'_>], bw: usize) -> Vec<Vec<f32>> {
    let n = frames.first().map_or(0, |f| f.intra.len());
    let bh = n / bw.max(1);
    let mut prop = vec![vec![0f32; n]; frames.len()];
    for (f, fr) in frames.iter().enumerate().rev() {
        let Some(m) = fr.motion else { continue };
        let own = std::mem::take(&mut prop[f]);
        for b in 0..n.min(m.cost.len()) {
            let (intra, cost) = (fr.intra[b] as f32, m.cost[b] as f32);
            let d = m.dir[b];
            if d > 2 || cost >= intra || intra <= 0.0 {
                continue;
            }
            let amount = (intra + own[b]) * (1.0 - cost / intra);
            let (bx, by) = ((b % bw) as i32, (b / bw) as i32);
            for l in 0..2 {
                if d != 2 && usize::from(d) != l {
                    continue;
                }
                let Some(r) = fr.refs[l].filter(|&r| r < f) else { continue };
                let share = if d == 2 { 0.5 * amount } else { amount };
                let (mx, my) = m.mv[l][b];
                let (x, y) = (bx * 8 + i32::from(mx), by * 8 + i32::from(my));
                let (x0, y0, fx, fy) = (x.div_euclid(8), y.div_euclid(8), x.rem_euclid(8), y.rem_euclid(8));
                let dst = &mut prop[r];
                for (dx, dy, w) in [(0, 0, (8 - fx) * (8 - fy)), (1, 0, fx * (8 - fy)), (0, 1, (8 - fx) * fy), (1, 1, fx * fy)] {
                    let (cx, cy) = (x0 + dx, y0 + dy);
                    if w > 0 && cx >= 0 && cy >= 0 && (cx as usize) < bw && (cy as usize) < bh {
                        dst[cy as usize * bw + cx as usize] += share * w as f32 / 64.0;
                    }
                }
            }
        }
        prop[f] = own;
    }
    prop
}

/// How many of the 16x16 luma blocks of a `w` x `h` frame are combed, and how many blocks there are. A block is
/// combed when its lines differ from the mean of their neighbours (the other field) by more than 4 per sample and by
/// an eighth more than from the mean of the lines two away (their own field): the two fields show different moments
/// of motion. Progressive and still pictures differ less from their neighbours, and noise or film grain about
/// equally (the eighth keeps it out). Every other column is measured.
pub fn combed_blocks<P: Pixel>(f: &Frame<P>, w: usize, h: usize, shift: u32) -> (u64, u64) {
    let (bw, bh) = (w / 16, h / 16);
    block_rows(bh, |by| {
        let mut combed = 0;
        for bx in 0..bw {
            let (mut cross, mut own) = (0i64, 0i64);
            for y in (by * 16).max(2)..(by * 16 + 16).min(h.saturating_sub(2)) {
                let row = |d: isize| f.y.idx(0, y as isize + d);
                let (a, b, c, d, e) = (row(-2), row(-1), row(0), row(1), row(2));
                for x in (bx * 16..bx * 16 + 16).step_by(2) {
                    let p = |i: usize| i64::from(f.y.data[i + x].get());
                    let mid = 2 * p(c);
                    cross += (mid - p(b) - p(d)).abs();
                    own += (mid - p(a) - p(e)).abs();
                }
            }
            // 128 samples measured: a mean second difference of 4 at 8 bits
            if cross * 8 > own * 9 && cross > (512 << shift) {
                combed += 1;
            }
        }
        (combed, bw as u64)
    })
}

/// Variance-based adaptive quantisation offsets per macroblock (QP units, mean ~0). Variances are measured
/// in 8-bit units (divided by 4^`shift`).
pub fn aq_offsets<P: Pixel>(f: &Frame<P>, mbw: usize, mbh: usize, strength: f32, shift: u32) -> Vec<f32> {
    let mut e = vec![0f32; mbw * mbh];
    let norm = (1u32 << (2 * shift)) as f32;
    let row = |my: usize, e: &mut [f32]| {
        for mx in 0..mbw {
            let i = f.y.idx((mx * 16) as isize, (my * 16) as isize);
            let vy = block_var(&f.y.data[i..], f.y.stride, 16, 16) as f32 / 256.0;
            let iu = f.u.idx((mx * 8) as isize, (my * 8) as isize);
            let vu = block_var(&f.u.data[iu..], f.u.stride, 8, 8) as f32 / 64.0;
            let iv = f.v.idx((mx * 8) as isize, (my * 8) as isize);
            let vv = block_var(&f.v.data[iv..], f.v.stride, 8, 8) as f32 / 64.0;
            e[mx] = ((vy + 0.5 * (vu + vv)) / norm + 1.0).log2();
        }
    };
    #[cfg(feature = "threads")]
    {
        use rayon::prelude::*;
        e.par_chunks_mut(mbw).enumerate().for_each(|(my, r)| row(my, r));
    }
    #[cfg(not(feature = "threads"))]
    for (my, r) in e.chunks_mut(mbw).enumerate() {
        row(my, r);
    }
    let mean = e.iter().sum::<f32>() / e.len() as f32;
    e.iter().map(|&v| (strength * (v - mean)).clamp(-8.0, 8.0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn motion(n: usize, cost: u32, dir: u8, mv: (i16, i16)) -> Motion {
        Motion { cost: vec![cost; n], dir: vec![dir; n], mv: [vec![mv; n], vec![mv; n]] }
    }

    /// A row of four blocks over three frames: the second predicts each block from the block of the first one to its
    /// right (the last one from outside the picture), the third each block from the same block of the second.
    #[test]
    fn propagation_follows_the_vectors_down_the_chain() {
        let intra = vec![100u32; 4];
        let (right, still) = (motion(4, 10, 0, (8, 0)), motion(4, 10, 0, (0, 0)));
        let frames = [
            TreeFrame { intra: &intra, motion: None, refs: [None, None] },
            TreeFrame { intra: &intra, motion: Some(&right), refs: [Some(0), None] },
            TreeFrame { intra: &intra, motion: Some(&still), refs: [Some(1), None] },
        ];
        let p = propagate(&frames, 4);
        assert!(p[2].iter().all(|&v| v == 0.0), "nothing refers to the last frame: {:?}", p[2]);
        assert!(p[1].iter().all(|&v| v > 0.0), "{:?}", p[1]);
        // the first block of the first frame is nobody's reference; the others carry their own share and the third
        // frame's, passed on through the second
        assert_eq!(p[0][0], 0.0, "{:?}", p[0]);
        assert!(p[0][1..].iter().all(|&v| v > p[1][0]), "{:?} against {:?}", p[0], p[1]);
        // the last block of the second frame points outside the picture: what it would pass on is lost
        assert!(p[0].iter().sum::<f32>() < 4.0 * p[0][1]);
    }

    /// A vector between two blocks shares its block between them by area, and a block predicted from both lists
    /// passes half to each reference; a block that is cheaper coded intra passes nothing.
    #[test]
    fn propagation_splits_by_area_and_list() {
        let intra = vec![100u32; 2];
        let half = motion(2, 10, 2, (4, 0));
        let frames = [
            TreeFrame { intra: &intra, motion: None, refs: [None, None] },
            TreeFrame { intra: &intra, motion: None, refs: [None, None] },
            TreeFrame { intra: &intra, motion: Some(&half), refs: [Some(0), Some(1)] },
        ];
        let p = propagate(&frames, 2);
        // block 0 of frame 2 lands half on each block of each reference; block 1 half on block 1, half outside
        assert!((p[0][0] - p[0][1] / 2.0).abs() < 1e-3 && p[0][0] > 0.0, "{:?}", p[0]);
        assert_eq!(p[0], p[1]);
        let intra_cheaper = motion(2, 100, 0, (0, 0));
        let frames = [
            TreeFrame { intra: &intra, motion: None, refs: [None, None] },
            TreeFrame { intra: &intra, motion: Some(&intra_cheaper), refs: [Some(0), None] },
        ];
        assert!(propagate(&frames, 2)[0].iter().all(|&v| v == 0.0));
    }
}
