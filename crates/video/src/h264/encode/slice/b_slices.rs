use super::{
    Avail, Cand, MbCtx, MbEdges, MbInfo, MbKind, Mv, MvNb, Part, PartGeom, PartSearch, Pixel, PredOut, Shape, SliceEnc, Src, mv_bits, sad16, satd,
};
use crate::h264::encode::picture::{RefPic, wavg_into};

/// How far above the better single list's search cost a 16x16 bi-prediction's may be for its vectors to be refined
/// together (numerator, denominator): an eighth. A gate twice as wide refined no more of the bi-predictions kept.
const BI_REFINE_MARGIN: (u64, u64) = (1, 8);

/// A macroblock's luma and chroma predictions.
type Pred<P> = ([P; 256], [P; 64], [P; 64]);

/// The direct-mode prediction of a macroblock with the reference indices and vectors of each 8x8 quadrant.
struct Direct<'d, P> {
    pred: &'d Pred<P>,
    refs: [[i8; 4]; 2],
    mvs: [[Mv; 4]; 2],
}

impl<'a, 'b, P: Pixel> SliceEnc<'a, 'b, P> {
    // ------------------------------------------------------------------ B slices

    /// Refine the two vectors of a 16x16 bi-prediction together (`mv`, from each list's own search, and `pred`, their
    /// predictions, are updated): each list's vector in turn moves to the quarter-sample neighbour (of eight) whose
    /// prediction, combined with the other list's, has the lowest SATD + lambda * vector bits against the source, up
    /// to `rounds` steps per list. A vector searched alone fits its own prediction to the source; the average of two
    /// such vectors' predictions is often fitted better by others.
    #[allow(clippy::too_many_arguments)]
    fn refine_bi(
        &self,
        (px, py): (usize, usize),
        src: &Src<P>,
        refs: [&RefPic<P>; 2],
        rref: [i8; 2],
        mvp: [Mv; 2],
        mv: &mut [Mv; 2],
        pred: &mut [Pred<P>; 2],
        lam: u32,
        rounds: usize,
    ) {
        let w = self.f.bipred.get(rref[0].max(0) as usize).and_then(|r| r.get(rref[1].max(0) as usize)).copied().unwrap_or((32, 32));
        let d = self.f.p.depth;
        let mut buf = [P::default(); 256];
        let mut comb = [P::default(); 256];
        for l in 0..2 {
            let other = pred[1 - l].0;
            let mut cost = |m: Mv| -> u32 {
                let (pr, ps) = refs[l].luma_ref(px, py, m, 16, 16, &mut buf);
                for r in 0..16 {
                    let (a, b) = (&pr[r * ps..r * ps + 16], &other[r * 16..r * 16 + 16]);
                    let (p0, p1) = if l == 0 { (a, b) } else { (b, a) };
                    let row = &mut comb[r * 16..r * 16 + 16];
                    row.copy_from_slice(p0);
                    wavg_into(row, p1, w, d);
                }
                satd(&src.y, 16, &comb, 16, 16, 16) + ((lam * mv_bits(m, mvp[l])) >> 8)
            };
            let start = mv[l];
            let mut best = (cost(start), start);
            for _ in 0..rounds {
                let c = best.1;
                for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
                    let m = Mv::new(c.x as i32 + dx, c.y as i32 + dy);
                    if self.mv_ok(px, py, 16, 16, m) {
                        let k = cost(m);
                        if k < best.0 {
                            best = (k, m);
                        }
                    }
                }
                if best.1 == c {
                    break;
                }
            }
            if best.1 != start {
                mv[l] = best.1;
                let (a, b, c) = &mut pred[l];
                self.pred_block(refs[l], (px, py), (0, 0, 16, 16), best.1, PredOut { y: a, u: b, v: c });
            }
        }
    }

    /// The bi-prediction of `rect` (x, y, w, h in the macroblock) in place: `a`, the list 0 prediction, combined with
    /// `b`, the list 1 one, with the weights of the references `r0` and `r1` (the plain average unless the picture
    /// weighs them, see [`implicit_weights`](super::implicit_weights)).
    fn bi_combine(&self, a: &mut Pred<P>, b: &Pred<P>, rect: (usize, usize, usize, usize), r0: i8, r1: i8) {
        let w = self.f.bipred.get(r0.max(0) as usize).and_then(|r| r.get(r1.max(0) as usize)).copied().unwrap_or((32, 32));
        let d = self.f.p.depth;
        let (x, y, bw, bh) = rect;
        for r in y..y + bh {
            wavg_into(&mut a.0[r * 16 + x..r * 16 + x + bw], &b.0[r * 16 + x..r * 16 + x + bw], w, d);
        }
        for r in y / 2..(y + bh) / 2 {
            let (o, n) = (r * 8 + x / 2, bw / 2);
            wavg_into(&mut a.1[o..o + n], &b.1[o..o + n], w, d);
            wavg_into(&mut a.2[o..o + n], &b.2[o..o + n], w, d);
        }
    }

    /// Spatial direct prediction (§8.4.1.2.2) with direct_8x8_inference. Returns per-8x8 refs and mvs.
    fn direct_spatial(&self, mx: usize, my: usize) -> ([[i8; 4]; 2], [[Mv; 4]; 2]) {
        let cur = MbInfo::default();
        let nb = MvNb { cur: &cur, mask: 0, mx, my };
        let mut refs = [-1i8; 2];
        let mut mvp = [Mv::ZERO; 2];
        for l in 0..2 {
            let a = self.nb_part(nb, -1, 0, l).map_or(-1, |v| v.0);
            let b = self.nb_part(nb, 0, -1, l).map_or(-1, |v| v.0);
            let c = self.nb_part(nb, 4, -1, l).or_else(|| self.nb_part(nb, -1, -1, l)).map_or(-1, |v| v.0);
            let minp = |x: i8, y: i8| if x >= 0 && y >= 0 { x.min(y) } else { x.max(y) };
            refs[l] = minp(a, minp(b, c));
        }
        let zero = refs[0] < 0 && refs[1] < 0;
        if zero {
            refs = [0, 0];
        } else {
            for l in 0..2 {
                if refs[l] >= 0 {
                    mvp[l] = self.mvp(nb, PartGeom { x: 0, y: 0, w: 4, shape: Shape::Normal }, l, refs[l]);
                }
            }
        }
        let Some(l1) = self.f.l1.first() else { return ([[0; 4]; 2], [[Mv::ZERO; 4]; 2]) };
        // The co-located macroblock, in a picture of this one's structure (a B-frame takes the structure of the
        // frame after it); a reference made over from the other structure has none.
        let col = l1.mbs.get(my * self.f.p.mbw + mx).copied().unwrap_or_default();
        let mut out_ref = [[-1i8; 4]; 2];
        let mut out_mv = [[Mv::ZERO; 4]; 2];
        for q in 0..4 {
            let corner = [0usize, 3, 12, 15][q];
            let col_zero = if col.kind.is_intra() {
                false
            } else {
                let (rc, mvc) = if col.ref_idx[0][q] >= 0 { (col.ref_idx[0][q], col.mv[0][corner]) } else { (col.ref_idx[1][q], col.mv[1][corner]) };
                rc == 0 && mvc.x.abs() <= 1 && mvc.y.abs() <= 1
            };
            for l in 0..2 {
                out_ref[l][q] = refs[l];
                if refs[l] >= 0 {
                    out_mv[l][q] = if zero || (refs[l] == 0 && col_zero) { Mv::ZERO } else { mvp[l] };
                }
            }
        }
        (out_ref, out_mv)
    }

    /// B 16x8 / 8x16 candidate: search each partition in both lists (on the reference of `seeds`, the 16x16
    /// search's vector and reference index of each list), choose L0/L1/Bi per partition, then derive
    /// the motion vector predictors in decoding order from the chosen directions. With `beat`, a
    /// candidate whose cost does not come below it is `None` before its residual is coded.
    fn b_partition(&self, m: &MbCtx<'_, P>, part: Part, lam: u32, seeds: [(Mv, i8); 2], beat: Option<u64>) -> Option<Box<Cand<P>>> {
        let MbCtx { mx, my, qp, src, .. } = *m;
        let f = self.f;
        let lists = [&f.l0[..], &f.l1[..]];
        if lists.iter().any(|l| l.is_empty()) {
            return None;
        }
        let (px, py) = (mx * 16, my * 16);
        let mut mvs = [[Mv::ZERO; 4]; 2];
        let mut prefs = [[0i8; 4]; 2];
        for l in 0..2 {
            // each partition on the reference the list's 16x16 search chose
            let s = self.search_part(lists[l], &PartSearch { mx, my, part, list: l, lam, seed: seeds[l].0, only: Some(seeds[l].1) }, src, &[]);
            mvs[l] = s.mvs;
            prefs[l] = s.refs;
        }
        let mut preds =
            [([P::default(); 256], [P::default(); 64], [P::default(); 64]), ([P::default(); 256], [P::default(); 64], [P::default(); 64])];
        for l in 0..2 {
            let (a, b, c) = &mut preds[l];
            for pi in 0..2 {
                let rp = lists[l][prefs[l][pi].max(0) as usize];
                self.pred_block(rp, (px, py), part.rect(pi), mvs[l][pi], PredOut { y: a, u: b, v: c });
            }
        }
        let mut bi = preds[0];
        for pi in 0..2 {
            self.bi_combine(&mut bi, &preds[1], part.rect(pi), prefs[0][pi], prefs[1][pi]);
        }
        let srcs = [&preds[0], &preds[1], &bi];
        let (mut py_, mut pu, mut pv) = ([P::default(); 256], [P::default(); 64], [P::default(); 64]);
        let mut dirs = [0u8; 4];
        let mut cost = ((lam * 8) >> 8) as u64;
        for pi in 0..2 {
            let (x, y, w, h) = part.rect(pi);
            let mut bestd = (u64::MAX, 0usize);
            for (d, s) in srcs.iter().enumerate() {
                let bits = if d == 2 { 14 } else { 7 };
                let c = satd(&src.y[y * 16 + x..], 16, &s.0[y * 16 + x..], 16, w, h) as u64 + ((lam * bits) >> 8) as u64;
                if c < bestd.0 {
                    bestd = (c, d);
                }
            }
            cost += bestd.0;
            dirs[pi] = bestd.1 as u8;
            if beat.is_some_and(|b| cost >= b) {
                return None;
            }
            if beat.is_some_and(|b| cost >= b) {
                return None;
            }
            let s = srcs[bestd.1];
            for r in y..y + h {
                py_[r * 16 + x..r * 16 + x + w].copy_from_slice(&s.0[r * 16 + x..r * 16 + x + w]);
            }
            for r in y / 2..(y + h) / 2 {
                let o = r * 8 + x / 2;
                pu[o..o + w / 2].copy_from_slice(&s.1[o..o + w / 2]);
                pv[o..o + w / 2].copy_from_slice(&s.2[o..o + w / 2]);
            }
        }
        // predictors in decoding order with the actual per-list references
        let mut info = MbInfo::default();
        let mut refs = [[-1i8; 4]; 2];
        let mut fmvs = [[Mv::ZERO; 4]; 2];
        let mut mvds = [[Mv::ZERO; 4]; 2];
        for pi in 0..2 {
            let (x, y, w, h) = part.rect(pi);
            let mask = Self::mask_of(part, pi);
            for l in 0..2 {
                if dirs[pi] == 2 || dirs[pi] as usize == l {
                    let mvp = self.mvp(
                        MvNb { cur: &info, mask, mx, my },
                        PartGeom { x: (x / 4) as i32, y: (y / 4) as i32, w: (w / 4) as i32, shape: Self::shape_of(part, pi) },
                        l,
                        prefs[l][pi],
                    );
                    let mv = mvs[l][pi];
                    mvds[l][pi] = Mv::new(mv.x as i32 - mvp.x as i32, mv.y as i32 - mvp.y as i32);
                    refs[l][pi] = prefs[l][pi];
                    fmvs[l][pi] = mv;
                }
            }
            for l in 0..2 {
                for by in y / 4..(y + h) / 4 {
                    for bx in x / 4..(x + w) / 4 {
                        info.mv[l][by * 4 + bx] = fmvs[l][pi];
                    }
                }
                for by8 in y / 8..(y + h).div_ceil(8) {
                    for bx8 in x / 8..(x + w).div_ceil(8) {
                        info.ref_idx[l][by8 * 2 + bx8] = refs[l][pi];
                    }
                }
            }
        }
        let mut c = Cand::new();
        c.code.kind = MbKind::BInter;
        c.code.part = part;
        c.code.bdir = dirs;
        c.code.mvd = mvds;
        Self::cand_inter_info(&mut c, part, refs, fmvs, mvds);
        self.code_inter_rd(mx, my, src, &py_, &pu, &pv, qp, &mut c);
        c.cost = cost;
        Some(c)
    }

    /// The direct-mode prediction (luma and chroma) of macroblock (`mx`, `my`) from each quadrant's references and
    /// vectors (`dref`, `dmv` from [`Self::direct_spatial`]), or `None` when a vector points out of the padded reference.
    fn direct_pred(&self, mx: usize, my: usize, dref: &[[i8; 4]; 2], dmv: &[[Mv; 4]; 2]) -> Option<Box<Pred<P>>> {
        let lists = [&self.f.l0[..], &self.f.l1[..]];
        let (px, py) = (mx * 16, my * 16);
        for q in 0..4 {
            let rect = Part::P8x8.rect(q);
            for l in 0..2 {
                if dref[l][q] >= 0 && !self.mv_ok(px + rect.0, py + rect.1, 8, 8, dmv[l][q]) {
                    return None;
                }
            }
        }
        let mut out = Box::new(([P::default(); 256], [P::default(); 64], [P::default(); 64]));
        let mut t = Box::new(([P::default(); 256], [P::default(); 64], [P::default(); 64]));
        for q in 0..4 {
            let rect = Part::P8x8.rect(q);
            let (u0, u1) = (dref[0][q] >= 0, dref[1][q] >= 0);
            let (r0, r1) =
                (lists[0][(dref[0][q].max(0) as usize).min(lists[0].len() - 1)], lists[1][(dref[1][q].max(0) as usize).min(lists[1].len() - 1)]);
            if u0 {
                let (y, u, v) = &mut *out;
                self.pred_block(r0, (px, py), rect, dmv[0][q], PredOut { y, u, v });
            }
            if u1 {
                if u0 {
                    let (y, u, v) = &mut *t;
                    self.pred_block(r1, (px, py), rect, dmv[1][q], PredOut { y, u, v });
                    self.bi_combine(&mut out, &t, rect, dref[0][q], dref[1][q]);
                } else {
                    let (y, u, v) = &mut *out;
                    self.pred_block(r1, (px, py), rect, dmv[1][q], PredOut { y, u, v });
                }
            }
        }
        Some(out)
    }

    /// B_8x8 candidate: each 8x8 sub-macroblock predicted from list 0, list 1, both, or in direct mode (B_Direct_8x8:
    /// the direct vectors of its quadrant, when `direct` is given), whichever has the lowest SATD + lambda * bits. Each
    /// list is searched per quadrant on the reference its 16x16 search chose, from its vector (`seeds`). `None` when
    /// every quadrant would be direct (B_Direct_16x16 codes that for less) or, with `beat`, when the cost does not come
    /// below it before the residual is coded.
    fn b_8x8(&self, m: &MbCtx<'_, P>, lam: u32, seeds: [(Mv, i8); 2], direct: Option<&Direct<'_, P>>, beat: Option<u64>) -> Option<Box<Cand<P>>> {
        let MbCtx { mx, my, qp, src, .. } = *m;
        let f = self.f;
        let lists = [&f.l0[..], &f.l1[..]];
        let (px, py) = (mx * 16, my * 16);
        let mut mvs = [[Mv::ZERO; 4]; 2];
        let mut mvps = [[Mv::ZERO; 4]; 2];
        let mut prefs = [[0i8; 4]; 2];
        let mut preds: [Box<Pred<P>>; 2] = [
            Box::new(([P::default(); 256], [P::default(); 64], [P::default(); 64])),
            Box::new(([P::default(); 256], [P::default(); 64], [P::default(); 64])),
        ];
        for l in 0..2 {
            let s = self.search_part(
                lists[l],
                &PartSearch { mx, my, part: Part::P8x8, list: l, lam, seed: seeds[l].0, only: Some(seeds[l].1) },
                src,
                &[],
            );
            mvs[l] = s.mvs;
            mvps[l] = s.mvps;
            prefs[l] = s.refs;
            let (a, b, c) = &mut *preds[l];
            for q in 0..4 {
                let rp = lists[l][(prefs[l][q].max(0) as usize).min(lists[l].len() - 1)];
                self.pred_block(rp, (px, py), Part::P8x8.rect(q), mvs[l][q], PredOut { y: a, u: b, v: c });
            }
        }
        let mut bi = *preds[0];
        for q in 0..4 {
            self.bi_combine(&mut bi, &preds[1], Part::P8x8.rect(q), prefs[0][q], prefs[1][q]);
        }
        let (mut py_, mut pu, mut pv) = ([P::default(); 256], [P::default(); 64], [P::default(); 64]);
        let mut dirs = [3u8; 4];
        // mb_type B_8x8 takes six bins
        let mut cost = ((lam * 6) >> 8) as u64;
        for q in 0..4 {
            let (x, y, w, h) = Part::P8x8.rect(q);
            let mut bestd = (u64::MAX, 3u8);
            for d in 0..4u8 {
                // sub_mb_type bins and the vectors' bits
                let (s, bits): (&Pred<P>, u32) = match d {
                    0 => (&preds[0], 3 + mv_bits(mvs[0][q], mvps[0][q])),
                    1 => (&preds[1], 3 + mv_bits(mvs[1][q], mvps[1][q])),
                    2 => (&bi, 5 + mv_bits(mvs[0][q], mvps[0][q]) + mv_bits(mvs[1][q], mvps[1][q])),
                    _ => match direct {
                        Some(dr) => (dr.pred, 1),
                        None => continue,
                    },
                };
                let c = satd(&src.y[y * 16 + x..], 16, &s.0[y * 16 + x..], 16, w, h) as u64 + ((lam * bits) >> 8) as u64;
                if c < bestd.0 {
                    bestd = (c, d);
                }
            }
            cost += bestd.0;
            dirs[q] = bestd.1;
            if beat.is_some_and(|b| cost >= b) {
                return None;
            }
            let s: &Pred<P> = match bestd.1 {
                0 => &preds[0],
                1 => &preds[1],
                2 => &bi,
                _ => direct.map_or(&bi, |dr| dr.pred),
            };
            for r in y..y + h {
                py_[r * 16 + x..r * 16 + x + w].copy_from_slice(&s.0[r * 16 + x..r * 16 + x + w]);
            }
            for r in y / 2..(y + h) / 2 {
                let o = r * 8 + x / 2;
                pu[o..o + w / 2].copy_from_slice(&s.1[o..o + w / 2]);
                pv[o..o + w / 2].copy_from_slice(&s.2[o..o + w / 2]);
            }
        }
        if dirs == [3; 4] {
            return None;
        }
        // the predictors in decoding order, with the vectors of the sub-macroblocks before (a direct one's derived
        // vectors too, 8.4.1.3)
        let mut info = MbInfo::default();
        let mut refs = [[-1i8; 4]; 2];
        let mut fmvs = [[Mv::ZERO; 4]; 2];
        let mut mvds = [[Mv::ZERO; 4]; 2];
        let mut dmask = 0u8;
        for q in 0..4 {
            let (x, y, _, _) = Part::P8x8.rect(q);
            match (dirs[q], direct) {
                (3, Some(dr)) => {
                    dmask |= 1 << q;
                    for l in 0..2 {
                        refs[l][q] = dr.refs[l][q];
                        fmvs[l][q] = if dr.refs[l][q] >= 0 { dr.mvs[l][q] } else { Mv::ZERO };
                    }
                }
                _ => {
                    let mask = Self::mask_of(Part::P8x8, q);
                    for l in 0..2 {
                        if dirs[q] == 2 || dirs[q] as usize == l {
                            let geom = PartGeom { x: (x / 4) as i32, y: (y / 4) as i32, w: 2, shape: Shape::Normal };
                            let mvp = self.mvp(MvNb { cur: &info, mask, mx, my }, geom, l, prefs[l][q]);
                            let mv = mvs[l][q];
                            mvds[l][q] = Mv::new(mv.x as i32 - mvp.x as i32, mv.y as i32 - mvp.y as i32);
                            refs[l][q] = prefs[l][q];
                            fmvs[l][q] = mv;
                        }
                    }
                }
            }
            for l in 0..2 {
                for by in y / 4..y / 4 + 2 {
                    for bx in x / 4..x / 4 + 2 {
                        info.mv[l][by * 4 + bx] = fmvs[l][q];
                    }
                }
                info.ref_idx[l][q] = refs[l][q];
            }
        }
        let mut c = Cand::new();
        c.code.kind = MbKind::BInter;
        c.code.part = Part::P8x8;
        c.code.bdir = dirs;
        c.code.mvd = mvds;
        Self::cand_inter_info(&mut c, Part::P8x8, refs, fmvs, mvds);
        c.info.direct8x8 = dmask;
        self.code_inter_rd(mx, my, src, &py_, &pu, &pv, qp, &mut c);
        c.cost = cost;
        Some(c)
    }

    pub(super) fn analyse_b(&self, mx: usize, my: usize, qp: u8, av: Avail, e: &MbEdges<P>, src: &Src<P>) -> Box<Cand<P>> {
        let f = self.f;
        // B slices always have both references; without them the macroblock is coded intra.
        if f.l0.is_empty() || f.l1.is_empty() {
            return self.analyse_intra(&MbCtx { mx, my, qp, av, e, src }, u64::MAX);
        }
        let lists = [&f.l0[..], &f.l1[..]];
        let lam = f.lam.sad[qp as usize];
        let (px, py) = (mx * 16, my * 16);
        // --- direct
        let (dref, dmv) = self.direct_spatial(mx, my);
        let dpred = self.direct_pred(mx, my, &dref, &dmv);
        let mut best: Option<Box<Cand<P>>> = None;
        if let Some((y, u, v)) = dpred.as_deref() {
            let mut c = Cand::new();
            c.code.kind = MbKind::BDirect;
            c.code.part = Part::P8x8;
            // store per-8x8 refs/mvs
            let refs = [[dref[0][0], dref[0][1], dref[0][2], dref[0][3]], [dref[1][0], dref[1][1], dref[1][2], dref[1][3]]];
            Self::cand_inter_info(&mut c, Part::P8x8, refs, dmv, [[Mv::ZERO; 4]; 2]);
            c.info.direct8x8 = 0xf;
            c.code.part = Part::P16x16;
            c.cost = satd(&src.y, 16, y, 16, 16, 16) as u64 + ((lam * 2) >> 8) as u64;
            self.code_inter(src, y, u, v, qp, &mut c);
            if c.code.cbp == 0 {
                c.code.kind = MbKind::BSkip;
                c.info.t8x8 = false;
                // A skip is cheap: accepted at once when the prediction is good, an absolute difference summed over the
                // macroblock of up to 24 dequantisation steps (`v4 << qp / 6`, about 16 quantiser steps each). After
                // rate-distortion optimised quantisation, which drops whatever does not pay for its bits, a residual
                // quantised to nothing says less: there only an all but exact prediction (about one such step) is
                // accepted at once. B_Skip taken whenever it was cost 1080p footage at 8 Mbit/s 0.4 VMAF; a vector of
                // each list, coded or not, often predicts better.
                let steps = if f.p.rdoq { 6 } else { 120 };
                let thresh = (f.qt.v4[(qp % 6) as usize][0] << (qp / 6)) as u64 * steps / 5;
                if sad16(&src.y, 16, y, 16, 16) as u64 <= thresh {
                    return c;
                }
            }
            best = Some(c);
        }
        // --- L0 / L1 16x16
        let mut res = [(Mv::ZERO, Mv::ZERO, u32::MAX); 2];
        let mut rref = [0i8; 2];
        for l in 0..2 {
            let s = self.search_part(lists[l], &PartSearch { mx, my, part: Part::P16x16, list: l, lam, seed: dmv[l][0], only: None }, src, &[]);
            res[l] = (s.mvs[0], s.mvps[0], s.cost);
            rref[l] = s.refs[0].max(0);
        }
        let mut preds =
            [([P::default(); 256], [P::default(); 64], [P::default(); 64]), ([P::default(); 256], [P::default(); 64], [P::default(); 64])];
        for l in 0..2 {
            let (a, b, c) = &mut preds[l];
            self.pred_block(lists[l][rref[l] as usize], (px, py), (0, 0, 16, 16), res[l].0, PredOut { y: a, u: b, v: c });
        }
        let mut bi = preds[0];
        self.bi_combine(&mut bi, &preds[1], (0, 0, 16, 16), rref[0], rref[1]);
        let mut bmv = [res[0].0, res[1].0];
        let bits = |l: usize, m: Mv| mv_bits(m, res[l].1) + Self::ref_bits(rref[l] as usize, lists[l].len());
        let mut costs = [
            res[0].2 as u64 + ((lam * 3) >> 8) as u64,
            res[1].2 as u64 + ((lam * 3) >> 8) as u64,
            satd(&src.y, 16, &bi.0, 16, 16, 16) as u64 + ((lam * (bits(0, bmv[0]) + bits(1, bmv[1]) + 5)) >> 8) as u64,
        ];
        // only a bi-prediction that comes close to the better single list's is worth refining
        if f.p.bi_refine > 0 && costs[2] * BI_REFINE_MARGIN.1 <= costs[0].min(costs[1]) * (BI_REFINE_MARGIN.0 + BI_REFINE_MARGIN.1) {
            let mut bpreds = preds;
            let rp = [lists[0][rref[0] as usize], lists[1][rref[1] as usize]];
            self.refine_bi((px, py), src, rp, rref, [res[0].1, res[1].1], &mut bmv, &mut bpreds, lam, usize::from(f.p.bi_refine));
            if bmv != [res[0].0, res[1].0] {
                bi = bpreds[0];
                self.bi_combine(&mut bi, &bpreds[1], (0, 0, 16, 16), rref[0], rref[1]);
                costs[2] = satd(&src.y, 16, &bi.0, 16, 16, 16) as u64 + ((lam * (bits(0, bmv[0]) + bits(1, bmv[1]) + 5)) >> 8) as u64;
            }
        }
        let dir = (0..3).min_by_key(|&d| costs[d]).unwrap_or(0);
        let mut ci = Cand::new();
        ci.code.kind = MbKind::BInter;
        ci.code.part = Part::P16x16;
        ci.code.bdir[0] = dir as u8;
        let mut refs = [[-1i8; 4]; 2];
        let mut mvs = [[Mv::ZERO; 4]; 2];
        let mut mvds = [[Mv::ZERO; 4]; 2];
        for l in 0..2 {
            if dir == 2 || dir == l {
                let v = if dir == 2 { bmv[l] } else { res[l].0 };
                refs[l] = [rref[l]; 4];
                mvs[l] = [v; 4];
                mvds[l][0] = Mv::new(v.x as i32 - res[l].1.x as i32, v.y as i32 - res[l].1.y as i32);
            }
        }
        ci.code.mvd = mvds;
        Self::cand_inter_info(&mut ci, Part::P16x16, refs, mvs, mvds);
        let (py_, pu, pv) = if dir == 2 { bi } else { preds[dir] };
        ci.cost = costs[dir];
        let better_than_direct = best.as_ref().is_none_or(|b| ci.cost < b.cost);
        // Without RD only costs decide from here on: the 16x16 candidate's residual is coded at
        // the end, if it is still the best then.
        let mut deferred = false;
        if better_than_direct || f.p.rd {
            if f.p.rd {
                self.code_inter_rd(mx, my, src, &py_, &pu, &pv, qp, &mut ci);
            } else {
                deferred = true;
            }
            best = Some(match best {
                None => ci,
                Some(b) => {
                    if f.p.rd {
                        if self.rd_cost(mx, my, &ci, src, qp) < self.rd_cost(mx, my, &b, src, qp) { ci } else { b }
                    } else {
                        ci
                    }
                }
            });
        }
        let mut best = best.unwrap_or_else(|| self.analyse_intra(&MbCtx { mx, my, qp, av, e, src }, u64::MAX));
        // --- 16x8 / 8x16 partitions with a per-partition prediction direction
        if f.p.partitions && best.cost > (256 * 4) << f.p.depth.shift {
            for part in [Part::P16x8, Part::P8x16] {
                // Without RD only the cost decides, so a losing candidate's residual is not coded.
                let beat = (!f.p.rd).then_some(best.cost);
                if let Some(c) = self.b_partition(&MbCtx { mx, my, qp, av, e, src }, part, lam, [(res[0].0, rref[0]), (res[1].0, rref[1])], beat) {
                    let better = if f.p.rd { self.rd_cost(mx, my, &c, src, qp) < self.rd_cost(mx, my, &best, src, qp) } else { c.cost < best.cost };
                    if better {
                        best = c;
                        deferred = false;
                    }
                }
            }
            if f.p.b8x8 {
                let direct = dpred.as_deref().map(|pred| Direct { pred, refs: dref, mvs: dmv });
                let beat = (!f.p.rd).then_some(best.cost);
                let seeds = [(res[0].0, rref[0]), (res[1].0, rref[1])];
                if let Some(c) = self.b_8x8(&MbCtx { mx, my, qp, av, e, src }, lam, seeds, direct.as_ref(), beat) {
                    let better = if f.p.rd { self.rd_cost(mx, my, &c, src, qp) < self.rd_cost(mx, my, &best, src, qp) } else { c.cost < best.cost };
                    if better {
                        best = c;
                        deferred = false;
                    }
                }
            }
        }
        let ctx = MbCtx { mx, my, qp, av, e, src };
        if let Some(intra) = self.better_intra_candidate(&ctx, &best, lam) {
            return self.or_b_skip(mx, my, qp, src, intra, &dref, &dmv, dpred.as_deref());
        }
        if deferred {
            self.code_inter_rd(mx, my, src, &py_, &pu, &pv, qp, &mut best);
        }
        self.or_b_skip(mx, my, qp, src, best, &dref, &dmv, dpred.as_deref())
    }

    /// `chosen`, or B_Skip when the direct prediction without a residual costs less by rate-distortion cost: a residual
    /// that survives quantisation is not always worth what coding the macroblock costs beyond B_Skip's one flag.
    #[allow(clippy::too_many_arguments)]
    fn or_b_skip(
        &self,
        mx: usize,
        my: usize,
        qp: u8,
        src: &Src<P>,
        chosen: Box<Cand<P>>,
        dref: &[[i8; 4]; 2],
        dmv: &[[Mv; 4]; 2],
        dpred: Option<&Pred<P>>,
    ) -> Box<Cand<P>> {
        let Some((y, u, v)) = dpred else { return chosen };
        if !self.f.p.b_skip_rd || chosen.code.kind.is_skip() {
            return chosen;
        }
        let mut sc = Cand::new();
        sc.code.kind = MbKind::BSkip;
        sc.code.part = Part::P8x8;
        Self::cand_inter_info(&mut sc, Part::P8x8, *dref, *dmv, [[Mv::ZERO; 4]; 2]);
        sc.info.direct8x8 = 0xf;
        sc.code.part = Part::P16x16;
        sc.ry = *y;
        sc.ru = *u;
        sc.rv = *v;
        if self.rd_cost(mx, my, &sc, src, qp) < self.rd_cost(mx, my, &chosen, src, qp) { sc } else { chosen }
    }

    fn better_intra_candidate(&self, ctx: &MbCtx<'_, P>, best: &Cand<P>, lam: u32) -> Option<Box<Cand<P>>> {
        let threshold = (((256 * 3) << self.f.p.depth.shift) + 16 * lam as u64 / 256) * 3;
        if !self.f.p.always_intra && best.cost <= threshold {
            return None;
        }
        let intra = self.analyse_intra(ctx, best.cost);
        let improves = if self.f.p.rd {
            self.rd_cost(ctx.mx, ctx.my, &intra, ctx.src, ctx.qp) < self.rd_cost(ctx.mx, ctx.my, best, ctx.src, ctx.qp)
        } else {
            intra.cost < best.cost
        };
        improves.then_some(intra)
    }
}
