use super::{
    Avail, Cand, MbCtx, MbEdges, MbInfo, MbKind, Mv, MvNb, Part, PartGeom, PartResult, PartSearch, Pixel, PredOut, RefPic, SearchBlock, Shape,
    SliceEnc, Src, mv_bits, sad, sad8, sad16, satd,
};
use crate::h264::encode::picture::McBlock;

/// How far above the lowest search cost a P partition's may be for Quality to code it and compare rate-distortion costs
/// (numerator, denominator): an eighth. Every partition searched measured no more on 1080p at 8 Mbit/s.
const P_RD_MARGIN: (u64, u64) = (1, 8);

fn search_starts(seed: Mv, neighbour: Mv, candidates: &[Mv]) -> ([Mv; 5], usize) {
    let mut starts = [Mv::ZERO; 5];
    starts[0] = seed;
    starts[1] = neighbour;
    let mut nstarts = 2;
    for &candidate in candidates.iter().take(starts.len() - nstarts) {
        starts[nstarts] = candidate;
        nstarts += 1;
    }
    (starts, nstarts)
}

/// Motion vectors already costed in one search: one bit per point of the square of
/// `2 * half + 1` points (`step` quarter samples apart) around `centre`. A point outside the
/// square, off the grid or past the `W` words always counts as new.
struct Visited<const W: usize> {
    centre: Mv,
    half: i32,
    step: i32,
    bits: [u64; W],
}

impl<const W: usize> Visited<W> {
    fn new(centre: Mv, half: i32, step: i32) -> Self {
        Visited { centre, half, step: step.max(1), bits: [0; W] }
    }

    /// Marks `m`; false when it was marked before.
    fn first(&mut self, m: Mv) -> bool {
        let (dx, dy) = (m.x as i32 - self.centre.x as i32, m.y as i32 - self.centre.y as i32);
        if dx % self.step != 0 || dy % self.step != 0 {
            return true;
        }
        let side = 2 * self.half + 1;
        let (gx, gy) = (dx / self.step + self.half, dy / self.step + self.half);
        if gx < 0 || gy < 0 || gx >= side || gy >= side {
            return true;
        }
        let i = (gy * side + gx) as usize;
        let Some(word) = self.bits.get_mut(i / 64) else { return true };
        let bit = 1u64 << (i % 64);
        let fresh = *word & bit == 0;
        *word |= bit;
        fresh
    }
}

impl<'a, 'b, P: Pixel> SliceEnc<'a, 'b, P> {
    // ------------------------------------------------------------------ motion estimation

    /// Integer + sub-pel search for a w x h block at picture (bx, by). Returns (mv, cost, satd).
    fn search(&self, r: &RefPic<P>, blk: &SearchBlock<'_, P>, mvp: Mv, cands: &[Mv], lam: u32) -> (Mv, u32) {
        let SearchBlock { x: bx, y: by, w, h, src, sstride } = *blk;
        let pl = &r.frame.y;
        let p = self.f.p;
        let fcost = |mv: Mv| -> u32 {
            let i = pl.idx(bx as isize + (mv.x as isize >> 2), by as isize + (mv.y as isize >> 2));
            let d = match w {
                16 => sad16(src, sstride, &pl.data[i..], pl.stride, h),
                8 => sad8(src, sstride, &pl.data[i..], pl.stride, h),
                _ => sad(src, sstride, &pl.data[i..], pl.stride, w, h),
            };
            d + ((lam * mv_bits(mv, mvp)) >> 8)
        };
        let mut best = Mv::new((mvp.x as i32 + 2) & !3, (mvp.y as i32 + 2) & !3);
        if !self.mv_ok(bx, by, w, h, best) {
            best = Mv::ZERO;
        }
        let mut bcost = fcost(best);
        for &c in cands {
            let c = Mv::new((c.x as i32 + 2) & !3, (c.y as i32 + 2) & !3);
            if c != best && self.mv_ok(bx, by, w, h, c) {
                let k = fcost(c);
                if k < bcost {
                    bcost = k;
                    best = c;
                }
            }
        }
        // hexagon search (full-pel units = 4 quarter samples)
        let range = p.me_range;
        let centre0 = best;
        // a point costed once is never better than the best since: skip it when it comes up again
        let mut seen = Visited::<40>::new(centre0, range, 4);
        seen.first(centre0);
        const HEX: [(i32, i32); 6] = [(-2, 0), (2, 0), (-1, -2), (1, -2), (-1, 2), (1, 2)];
        for _ in 0..range {
            let mut moved = false;
            let c = best;
            for &(dx, dy) in &HEX {
                let m = Mv::new(c.x as i32 + dx * 4, c.y as i32 + dy * 4);
                if ((m.x as i32 - centre0.x as i32).abs() >> 2) > range
                    || ((m.y as i32 - centre0.y as i32).abs() >> 2) > range
                    || !self.mv_ok(bx, by, w, h, m)
                    || !seen.first(m)
                {
                    continue;
                }
                let k = fcost(m);
                if k < bcost {
                    bcost = k;
                    best = m;
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }
        // small diamond / square refinement
        for _ in 0..2 {
            let c = best;
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
                let m = Mv::new(c.x as i32 + dx * 4, c.y as i32 + dy * 4);
                if !self.mv_ok(bx, by, w, h, m) || !seen.first(m) {
                    continue;
                }
                let k = fcost(m);
                if k < bcost {
                    bcost = k;
                    best = m;
                }
            }
            if best == c {
                break;
            }
        }
        // sub-pel refinement with SATD
        let mut buf = [P::default(); 256];
        let scost = |mv: Mv, buf: &mut [P; 256]| -> u32 {
            let (pr, ps) = r.luma_ref(bx, by, mv, w, h, buf);
            satd(src, sstride, pr, ps, w, h) + ((lam * mv_bits(mv, mvp)) >> 8)
        };
        let mut bs = scost(best, &mut buf);
        let mut seen = Visited::<2>::new(best, 4, 1);
        seen.first(best);
        if p.subpel >= 1 {
            for step in [2, 1] {
                if step == 1 && p.subpel < 2 {
                    break;
                }
                let rounds = if step == 1 { 1 + p.subpel_rounds as usize } else { 1 };
                for _ in 0..rounds {
                    let c = best;
                    for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                        let m = Mv::new(c.x as i32 + dx * step, c.y as i32 + dy * step);
                        if !self.mv_ok(bx, by, w, h, m) || !seen.first(m) {
                            continue;
                        }
                        let k = scost(m, &mut buf);
                        if k < bs {
                            bs = k;
                            best = m;
                        }
                    }
                    if best == c {
                        break;
                    }
                }
            }
        }
        (best, bs)
    }

    /// Motion-compensated luma + chroma prediction of `rect` (x, y, w, h within the macroblock whose
    /// top-left luma sample is `origin`) into `out`.
    pub(super) fn pred_block(&self, r: &RefPic<P>, origin: (usize, usize), rect: (usize, usize, usize, usize), mv: Mv, out: PredOut<'_, P>) {
        let (px, py) = origin;
        let (x, yy, w, h) = rect;
        r.mc_luma(McBlock { x: px + x, y: py + yy, w, h }, mv, &mut out.y[yy * 16 + x..], 16);
        let co = (yy / 2) * 8 + x / 2;
        let cmv = Mv::new(mv.x as i32, mv.y as i32 + self.chroma_dy(r));
        r.mc_chroma(McBlock { x: (px + x) / 2, y: (py + yy) / 2, w: w / 2, h: h / 2 }, cmv, (&mut out.u[co..], &mut out.v[co..]), 8);
    }

    pub(super) fn cand_inter_info(c: &mut Cand<P>, part: Part, refs: [[i8; 4]; 2], mvs: [[Mv; 4]; 2], mvds: [[Mv; 4]; 2]) {
        c.code.refs = refs;
        for p in 0..part.count() {
            let (x, y, w, h) = part.rect(p);
            for by in y / 4..(y + h) / 4 {
                for bx in x / 4..(x + w) / 4 {
                    let r = by * 4 + bx;
                    for l in 0..2 {
                        c.info.mv[l][r] = if refs[l][p] >= 0 { mvs[l][p] } else { Mv::ZERO };
                        let d = if refs[l][p] >= 0 { mvds[l][p] } else { Mv::ZERO };
                        c.info.mvd[l][r] = [d.x.unsigned_abs().min(127) as u8, d.y.unsigned_abs().min(127) as u8];
                    }
                }
            }
            for by8 in y / 8..(y + h).div_ceil(8) {
                for bx8 in x / 8..(x + w).div_ceil(8) {
                    for l in 0..2 {
                        c.info.ref_idx[l][by8 * 2 + bx8] = refs[l][p];
                    }
                }
            }
        }
    }

    pub(super) fn mask_of(part: Part, upto: usize) -> u16 {
        let mut m = 0u16;
        for p in 0..upto {
            let (x, y, w, h) = part.rect(p);
            for by in y / 4..(y + h) / 4 {
                for bx in x / 4..(x + w) / 4 {
                    m |= 1 << (by * 4 + bx);
                }
            }
        }
        m
    }

    pub(super) fn shape_of(part: Part, p: usize) -> Shape {
        match (part, p) {
            (Part::P16x8, 0) => Shape::Top16x8,
            (Part::P16x8, _) => Shape::Bottom16x8,
            (Part::P8x16, 0) => Shape::Left8x16,
            (Part::P8x16, _) => Shape::Right8x16,
            _ => Shape::Normal,
        }
    }

    /// Search each partition of `ps.part` for list `ps.list` sequentially (mvp depends on earlier partitions) on
    /// every reference of `refs`: each partition takes the reference whose cost, with its ref_idx bits, is lowest.
    pub(super) fn search_part(&self, refs: &[&RefPic<P>], ps: &PartSearch, src: &Src<P>, candidates: &[Mv]) -> PartResult {
        let PartSearch { mx, my, part, list, lam, seed, only } = *ps;
        let (px, py) = (mx * 16, my * 16);
        let mut info = MbInfo::default();
        let mut res = PartResult { refs: [-1; 4], mvs: [Mv::ZERO; 4], mvps: [Mv::ZERO; 4], cost: 0 };
        for p in 0..part.count() {
            let (x, y, w, h) = part.rect(p);
            let nb = MvNb { cur: &info, mask: Self::mask_of(part, p), mx, my };
            let geom = PartGeom { x: (x / 4) as i32, y: (y / 4) as i32, w: (w / 4) as i32, shape: Self::shape_of(part, p) };
            let blk = SearchBlock { x: px + x, y: py + y, w, h, src: &src.y[y * 16 + x..], sstride: 16 };
            let (starts, nstarts) = search_starts(seed, res.mvs[0], candidates);
            let mut best: Option<(i8, Mv, Mv, u32)> = None;
            for (ri, r) in refs.iter().enumerate() {
                if only.is_some_and(|o| o as usize != ri) {
                    continue;
                }
                let mvp = self.mvp(nb, geom, list, ri as i8);
                let (mv, cost) = self.search(r, &blk, mvp, &starts[..nstarts], lam);
                let cost = cost + ((lam * Self::ref_bits(ri, refs.len())) >> 8);
                if best.is_none_or(|b| cost < b.3) {
                    best = Some((ri as i8, mv, mvp, cost));
                }
            }
            let Some((rf, mv, mvp, cost)) = best else { break };
            res.refs[p] = rf;
            res.mvs[p] = mv;
            res.mvps[p] = mvp;
            res.cost += cost;
            // record in scratch info for the next partition's predictor
            for by in y / 4..(y + h) / 4 {
                for bx in x / 4..(x + w) / 4 {
                    info.mv[list][by * 4 + bx] = mv;
                }
            }
            for by8 in y / 8..(y + h).div_ceil(8) {
                for bx8 in x / 8..(x + w).div_ceil(8) {
                    info.ref_idx[list][by8 * 2 + bx8] = rf;
                }
            }
        }
        res
    }

    pub(super) fn analyse_p(&self, mx: usize, my: usize, qp: u8, av: Avail, e: &MbEdges<P>, src: &Src<P>) -> Box<Cand<P>> {
        let f = self.f;
        // P slices always have a reference; without one the macroblock is coded intra.
        let Some(&r) = f.l0.first() else { return self.analyse_intra(&MbCtx { mx, my, qp, av, e, src }, u64::MAX) };
        let lam = f.lam.sad[qp as usize];
        let (px, py) = (mx * 16, my * 16);
        let skip_mv = self.pskip_mv(mx, my);
        let skip_ok = self.mv_ok(px, py, 16, 16, skip_mv);
        // --- try P_Skip early
        let mut skip_pred = None;
        if skip_ok {
            let mut y = [P::default(); 256];
            let mut u = [P::default(); 64];
            let mut v = [P::default(); 64];
            self.pred_block(r, (px, py), (0, 0, 16, 16), skip_mv, PredOut { y: &mut y, u: &mut u, v: &mut v });
            let s = sad16(&src.y, 16, &y, 16, 16);
            let qstep_thresh = (f.qt.v4[(qp % 6) as usize][0] << (qp / 6)) as u32 * 16;
            if s < qstep_thresh * 2 {
                let mut c = Cand::new();
                c.code.kind = MbKind::PInter;
                c.code.part = Part::P16x16;
                self.code_inter(src, &y, &u, &v, qp, &mut c);
                if c.code.cbp == 0 {
                    c.code.kind = MbKind::PSkip;
                    Self::cand_inter_info(&mut c, Part::P16x16, [[0; 4], [-1; 4]], [[skip_mv; 4], [Mv::ZERO; 4]], [[Mv::ZERO; 4]; 2]);
                    c.info.nnz = [0; 16];
                    c.info.nnz_c = [0; 8];
                    c.info.dc_cbf = 0;
                    c.info.t8x8 = false;
                    c.ry = y;
                    c.ru = u;
                    c.rv = v;
                    return c;
                }
            }
            skip_pred = Some((y, u, v));
        }
        // --- 16x16 search
        let mut cands = Vec::new();
        if f.p.extra_motion_search_starts {
            cands.push(skip_mv);
            cands.push(Mv::ZERO);
            if let Some(colo) = r.mbs.get(my * f.p.mbw + mx).filter(|c| c.ref_idx[0][0] >= 0) {
                cands.push(colo.mv[0][0]);
            }
        }
        let s16 = self.search_part(&f.l0, &PartSearch { mx, my, part: Part::P16x16, list: 0, lam, seed: skip_mv, only: None }, src, &cands);
        // The partitions are searched on the reference the 16x16 search chose: most of what a choice per
        // partition gains for a fraction of the time.
        let mut best_part = Part::P16x16;
        let mut best = s16;
        let mut best_cost = s16.cost as u64 + (lam >> 8) as u64;
        let mut tried = vec![(Part::P16x16, s16, best_cost)];
        if f.p.partitions {
            let big = s16.cost as u64 > (256 * 4) << f.p.depth.shift;
            if big {
                for part in [Part::P8x8, Part::P16x8, Part::P8x16] {
                    if part != Part::P8x8 && best_part == Part::P16x16 {
                        continue;
                    }
                    let s = self.search_part(&f.l0, &PartSearch { mx, my, part, list: 0, lam, seed: s16.mvs[0], only: Some(s16.refs[0]) }, src, &[]);
                    let extra = match part {
                        Part::P8x8 => 10,
                        _ => 3,
                    };
                    let c = s.cost as u64 + ((lam * extra) >> 8) as u64;
                    tried.push((part, s, c));
                    if c < best_cost {
                        best_cost = c;
                        best_part = part;
                        best = s;
                    }
                }
            }
        }
        if f.p.rd {
            return self.p_rd_choice(&MbCtx { mx, my, qp, av, e, src }, &tried, best_cost, skip_mv, skip_pred.as_ref());
        }
        let (best_mvs, best_mvps) = (best.mvs, best.mvps);
        let mut best_refs = best.refs;
        best_refs[best_part.count()..].fill(-1);
        // --- build inter candidate
        let mut ci = Cand::new();
        ci.code.kind = MbKind::PInter;
        ci.code.part = best_part;
        let mut py_ = [P::default(); 256];
        let mut pu = [P::default(); 64];
        let mut pv = [P::default(); 64];
        if let (Part::P16x16, true, Some((a, b, c))) = (best_part, best_mvs[0] == skip_mv && best_refs[0] == 0, skip_pred) {
            py_ = a;
            pu = b;
            pv = c;
        } else {
            for p in 0..best_part.count() {
                let rp = f.l0.get(best_refs[p].max(0) as usize).copied().unwrap_or(r);
                self.pred_block(rp, (px, py), best_part.rect(p), best_mvs[p], PredOut { y: &mut py_, u: &mut pu, v: &mut pv });
            }
        }
        let mut mvds = [[Mv::ZERO; 4]; 2];
        for p in 0..best_part.count() {
            mvds[0][p] = Mv::new(best_mvs[p].x as i32 - best_mvps[p].x as i32, best_mvs[p].y as i32 - best_mvps[p].y as i32);
        }
        ci.code.mvd = mvds;
        Self::cand_inter_info(&mut ci, best_part, [best_refs, [-1; 4]], [best_mvs, [Mv::ZERO; 4]], mvds);
        // The residual decides a P_Skip; otherwise it only matters when the inter candidate is kept, so it is coded
        // after an intra candidate had its chance.
        let skip_candidate = best_part == Part::P16x16 && best_mvs[0] == skip_mv && best_refs[0] == 0 && skip_ok;
        let coded_now = skip_candidate;
        if coded_now {
            self.code_inter_rd(mx, my, src, &py_, &pu, &pv, qp, &mut ci);
        }
        ci.cost = best_cost;
        if skip_candidate && ci.code.cbp == 0 {
            ci.code.kind = MbKind::PSkip;
            ci.info.t8x8 = false;
            ci.info.mvd = [[[0; 2]; 16]; 2];
            return ci;
        }
        // --- intra
        let need_intra = f.p.always_intra || f.p.p_intra || best_cost > (((256 * 3) << f.p.depth.shift) + 16 * lam as u64 / 256) * 2;
        if need_intra {
            let ic = self.analyse_intra(&MbCtx { mx, my, qp, av, e, src }, best_cost);
            if ic.cost < best_cost {
                return ic;
            }
        }
        if !coded_now {
            self.code_inter_rd(mx, my, src, &py_, &pu, &pv, qp, &mut ci);
        }
        ci
    }

    /// The prediction of the list 0 candidate of partition `part` with the search result `res`, and the candidate
    /// (its vectors, differences and references; no residual yet).
    #[allow(clippy::type_complexity)]
    fn p_inter_cand(&self, mx: usize, my: usize, part: Part, res: &PartResult) -> (Box<Cand<P>>, Box<([P; 256], [P; 64], [P; 64])>) {
        let f = self.f;
        let mut refs = res.refs;
        refs[part.count()..].fill(-1);
        let mut c = Cand::new();
        c.code.kind = MbKind::PInter;
        c.code.part = part;
        let mut pred = Box::new(([P::default(); 256], [P::default(); 64], [P::default(); 64]));
        let mut mvds = [[Mv::ZERO; 4]; 2];
        for p in 0..part.count() {
            if let Some(&rp) = f.l0.get(refs[p].max(0) as usize) {
                let (y, u, v) = &mut *pred;
                self.pred_block(rp, (mx * 16, my * 16), part.rect(p), res.mvs[p], PredOut { y, u, v });
            }
            mvds[0][p] = Mv::new(res.mvs[p].x as i32 - res.mvps[p].x as i32, res.mvs[p].y as i32 - res.mvps[p].y as i32);
        }
        c.code.mvd = mvds;
        Self::cand_inter_info(&mut c, part, [refs, [-1; 4]], [res.mvs, [Mv::ZERO; 4]], mvds);
        (c, pred)
    }

    /// The rate-distortion choice of a P macroblock (Quality): each searched partition whose search cost is within
    /// [`P_RD_MARGIN`] of the lowest, coded (with both transform sizes, see [`Self::code_inter_rd`]), P_Skip and,
    /// when the inter costs say it may pay, the best intra candidate: the lowest squared error plus lambda times
    /// CABAC-estimated bits is kept.
    fn p_rd_choice(
        &self,
        m: &MbCtx<'_, P>,
        tried: &[(Part, PartResult, u64)],
        best_cost: u64,
        skip_mv: Mv,
        skip_pred: Option<&([P; 256], [P; 64], [P; 64])>,
    ) -> Box<Cand<P>> {
        let f = self.f;
        let MbCtx { mx, my, qp, src, .. } = *m;
        let margin = best_cost.saturating_add(best_cost.saturating_mul(P_RD_MARGIN.0) / P_RD_MARGIN.1);
        let mut best: Option<(u64, Box<Cand<P>>)> = None;
        let offer = |best: &mut Option<(u64, Box<Cand<P>>)>, j: u64, c: Box<Cand<P>>| {
            if best.as_ref().is_none_or(|b| j < b.0) {
                *best = Some((j, c));
            }
        };
        for (part, res, cost) in tried {
            if *cost > margin {
                continue;
            }
            let (mut c, pred) = self.p_inter_cand(mx, my, *part, res);
            self.code_inter_rd(mx, my, src, &pred.0, &pred.1, &pred.2, qp, &mut c);
            // the skip vector on the first reference without a residual is what P_Skip codes for less
            if *part == Part::P16x16 && res.refs[0] == 0 && res.mvs[0] == skip_mv && skip_pred.is_some() && c.code.cbp == 0 {
                continue;
            }
            offer(&mut best, self.rd_cost(mx, my, &c, src, qp), c);
        }
        if let Some((y, u, v)) = skip_pred {
            let mut sc = Cand::new();
            sc.code.kind = MbKind::PSkip;
            Self::cand_inter_info(&mut sc, Part::P16x16, [[0; 4], [-1; 4]], [[skip_mv; 4], [Mv::ZERO; 4]], [[Mv::ZERO; 4]; 2]);
            sc.ry = *y;
            sc.ru = *u;
            sc.rv = *v;
            offer(&mut best, self.rd_cost(mx, my, &sc, src, qp), sc);
        }
        let lam = f.lam.sad[qp as usize];
        if f.p.always_intra || best_cost > (((256 * 3) << f.p.depth.shift) + 16 * lam as u64 / 256) * 2 || best.is_none() {
            let ic = self.analyse_intra(m, best_cost);
            offer(&mut best, self.rd_cost(mx, my, &ic, src, qp), ic);
        }
        match best {
            Some((_, c)) => c,
            None => self.analyse_intra(m, u64::MAX),
        }
    }
}
