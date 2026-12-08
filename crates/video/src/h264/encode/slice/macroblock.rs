use super::{
    BitWriter, CabacEstimator, Cand, Cur, MbCtx, MbInfo, MbKind, Mv, MvNb, NbCtx, NbSlots, PairMode, Part, PartGeom, Pixel, Shape, SliceEnc,
    SliceStats, SliceType, Src, cabac_mb, cavlc, ssd,
};
use crate::h264::encode::cabac::CabacMark;

/// How mb_field_decoding_flag goes with a macroblock of an MBAFF pair (7.3.4): the top macroblock carries it unless
/// skipped, then the bottom one unless skipped too (when it is inferred, 7.4.4).
#[derive(Clone, Copy)]
struct PairFlag {
    /// Whether the skip flag's context takes the macroblock as a field macroblock: until the pair's flag is coded,
    /// the structure the inference rule gives (9.3.3.1.1.1).
    skip_fmb: bool,
    /// The flag is written before the macroblock layer, when the macroblock is not skipped.
    write: bool,
}

/// What coding a macroblock pair changes, to code it again the other way (see [`SliceEnc::encode_pair`]).
struct PairState<P> {
    cabac: Option<CabacMark>,
    mbs: [MbInfo; 2],
    y: [P; 512],
    u: [P; 128],
    v: [P; 128],
    last_qp: u8,
    prev_dqp_nz: bool,
    stats: SliceStats,
}

impl<'a, 'b, P: Pixel> SliceEnc<'a, 'b, P> {
    // ------------------------------------------------------------------ macroblock

    /// Make (`mx`, `my`) the current macroblock, a field macroblock of an MBAFF frame for `fmb`.
    fn set_cur(&mut self, mx: usize, my: usize, fmb: bool) {
        self.cur = Cur { mx, my, fmb };
        self.nbs = self.nb_slots(fmb);
    }

    /// Where the entropy-coding neighbours of the current macroblock are, it taken to be a field macroblock for `fmb`
    /// (6.4.11.1, and the rows left of it, 6.4.11.4).
    fn nb_slots(&self, fmb: bool) -> NbSlots {
        let row = |max_h: i32, r: usize| self.locate(-1, 4 * r as i32, max_h, fmb).map(|(i, _, yw)| (i, (yw / 4) as u8));
        NbSlots {
            left: self.locate(-1, 0, 16, fmb).map(|n| n.0),
            top: self.locate(0, -1, 16, fmb).map(|n| n.0),
            left4: std::array::from_fn(|r| row(16, r)),
            leftc: std::array::from_fn(|r| row(8, r)),
        }
    }

    /// The entropy-coding context of the current macroblock with information `cur`.
    fn nb_ctx<'s>(&'s self, slots: &NbSlots, cur: &'s MbInfo, prev_dqp_nz: bool) -> NbCtx<'s> {
        let lists = self.lists();
        NbCtx {
            left: slots.left.map(|i| &self.mbs[i]),
            top: slots.top.map(|i| &self.mbs[i]),
            left4: slots.left4.map(|n| n.map(|(i, r)| (&self.mbs[i], r))),
            leftc: slots.leftc.map(|n| n.map(|(i, r)| (&self.mbs[i], r))),
            cur,
            slice_type: self.f.st,
            prev_dqp_nz,
            t8x8_mode: self.f.p.t8x8,
            field: self.field_mb(),
            mbaff: self.f.mbaff,
            num_ref: [lists[0].len() as u8, lists[1].len() as u8],
        }
    }

    pub(super) fn encode_mb(&mut self, mx: usize, my: usize) {
        self.set_cur(mx, my, false);
        let (best, qp, _) = self.analyse_mb(mx, my);
        self.commit(mx, my, qp, *best, None);
    }

    /// Analyse the current macroblock: its quantiser, source and best candidate.
    fn analyse_mb(&self, mx: usize, my: usize) -> (Box<Cand<P>>, u8, Src<P>) {
        let f = self.f;
        let mbw = f.p.mbw;
        // (A field macroblock of an MBAFF frame takes the offset of the frame macroblock in its place: averaging the
        // pair's two offsets measured 0.03 dB lower on 1080i.)
        let aq = f.aq.get(my * mbw + mx).map_or(0, |&a| i32::from(a));
        let qp = (f.qp as i32 + aq).clamp(0, 51 + f.p.depth.qp_offset) as u8;
        let av = self.avail(mx, my);
        let px = mx * 16;
        let mut src_y = [P::default(); 256];
        let mut src_u = [P::default(); 64];
        let mut src_v = [P::default(); 64];
        {
            let s = &f.src.y;
            for r in 0..16 {
                let i = s.idx(px as isize, self.yrow(r as isize) as isize);
                src_y[r * 16..r * 16 + 16].copy_from_slice(&s.data[i..i + 16]);
            }
            for r in 0..8 {
                let row = self.crow(r as isize) as isize;
                let i = f.src.u.idx((px / 2) as isize, row);
                src_u[r * 8..r * 8 + 8].copy_from_slice(&f.src.u.data[i..i + 8]);
                let i = f.src.v.idx((px / 2) as isize, row);
                src_v[r * 8..r * 8 + 8].copy_from_slice(&f.src.v.data[i..i + 8]);
            }
        }
        let src = Src { y: src_y, u: src_u, v: src_v };
        let edges = self.edges(mx, my, av);
        let best = match f.st {
            SliceType::I => self.analyse_intra(&MbCtx { mx, my, qp, av, e: &edges, src: &src }, u64::MAX),
            SliceType::P => self.analyse_p(mx, my, qp, av, &edges, &src),
            SliceType::B => self.analyse_b(mx, my, qp, av, &edges, &src),
        };
        (best, qp, src)
    }

    /// The structure an MBAFF pair is taken to have when neither of its macroblocks carries the flag (both skipped,
    /// 7.4.4): the left pair's, else the above pair's in the slice, else frame.
    fn inferred_field(&self, mx: usize, pr: usize) -> bool {
        if mx > 0 {
            self.mbs[self.slot(mx - 1, 2 * pr)].field
        } else if pr > self.y0 / 2 {
            self.mbs[self.slot(mx, 2 * pr - 2)].field
        } else {
            false
        }
    }

    /// Code the macroblock pair (`mx`, `pr`) of an MBAFF frame. With [`PairMode::Trial`] it is coded as a frame pair
    /// and as a field pair, each into the real entropy coder, and the one of lower squared error plus lambda times
    /// its bits kept.
    pub(super) fn encode_pair(&mut self, mx: usize, pr: usize) {
        let inferred = self.inferred_field(mx, pr);
        match self.f.pair_mode {
            #[cfg(test)]
            PairMode::Frame => {
                self.code_pair(mx, pr, false, inferred);
            }
            #[cfg(test)]
            PairMode::Field => {
                self.code_pair(mx, pr, true, inferred);
            }
            PairMode::Trial => {
                // The inferred structure first: a pair it codes as two skipped macroblocks (a still part of the
                // picture) is kept without trying the other.
                let before = self.save_pair(mx, pr, None);
                let j_first = self.code_pair(mx, pr, inferred, inferred);
                if self.mbs[self.slot(mx, 2 * pr)].kind.is_skip() && self.mbs[self.slot(mx, 2 * pr + 1)].kind.is_skip() {
                    return;
                }
                let first = self.save_pair(mx, pr, before.cabac.as_ref().map(|m| m.from));
                self.restore_pair(mx, pr, &before);
                let j_other = self.code_pair(mx, pr, !inferred, inferred);
                if j_first <= j_other {
                    self.restore_pair(mx, pr, &first);
                }
            }
        }
    }

    /// Code both macroblocks of pair (`mx`, `pr`) as field macroblocks (`fmb`) or frame ones; `inferred` is the
    /// structure the pair has if both are skipped. Returns the pair's squared error plus lambda times its bits.
    fn code_pair(&mut self, mx: usize, pr: usize, fmb: bool, inferred: bool) -> f64 {
        let bits0 = self.cabac.as_ref().map_or(0.0, |c| c.bits());
        self.pair_ssd = 0;
        let mut top_skipped = false;
        let mut lam = 0.0;
        for b in 0..2 {
            let my = 2 * pr + b;
            self.set_cur(mx, my, fmb);
            let (mut best, qp, src) = self.analyse_mb(mx, my);
            // Both macroblocks skipped would give the pair the inferred structure: one of the other keeps a
            // macroblock layer.
            if b == 1 && top_skipped && fmb != inferred && best.code.kind.is_skip() {
                self.unskip(&mut best);
            }
            lam += self.f.lam.ssd[qp as usize] / 2.0;
            self.pair_ssd += ssd(&src.y, 16, &best.ry, 16, 16, 16) + ssd(&src.u, 8, &best.ru, 8, 8, 8) + ssd(&src.v, 8, &best.rv, 8, 8, 8);
            let skipped = best.code.kind.is_skip();
            let flag = PairFlag { skip_fmb: if b == 0 || top_skipped { inferred } else { fmb }, write: b == 0 || top_skipped };
            self.commit(mx, my, qp, *best, Some(flag));
            if b == 0 {
                top_skipped = skipped;
            }
        }
        let bits = self.cabac.as_ref().map_or(0.0, |c| c.bits()) - bits0;
        self.pair_ssd as f64 + lam * bits
    }

    /// A skipped macroblock coded with a macroblock layer that predicts the same: P_Skip as P_L0_16x16 with its vector
    /// on the first reference, B_Skip as B_Direct_16x16, neither with a residual.
    fn unskip(&self, c: &mut Cand<P>) {
        match c.code.kind {
            MbKind::PSkip => {
                let mv = c.info.mv[0][0];
                let none = MbInfo::default();
                let mvp = self.mvp(MvNb { cur: &none, mask: 0 }, PartGeom { x: 0, y: 0, w: 4, shape: Shape::Normal }, 0, 0);
                let mvd = Mv::new(mv.x as i32 - mvp.x as i32, mv.y as i32 - mvp.y as i32);
                let mvds = [[mvd; 4], [Mv::ZERO; 4]];
                c.code.kind = MbKind::PInter;
                c.code.part = Part::P16x16;
                c.code.mvd = mvds;
                c.code.cbp = 0;
                c.code.t8x8 = false;
                Self::cand_inter_info(c, Part::P16x16, [[0; 4], [-1; 4]], [[mv; 4], [Mv::ZERO; 4]], mvds);
            }
            MbKind::BSkip => {
                c.code.kind = MbKind::BDirect;
                c.code.part = Part::P16x16;
                c.code.cbp = 0;
                c.code.t8x8 = false;
            }
            _ => {}
        }
    }

    /// What coding pair (`mx`, `pr`) changes: the entropy coder (from byte `from` of its output, or from where it is
    /// now), the pair's macroblock information and reconstruction, the quantiser prediction and the statistics.
    fn save_pair(&self, mx: usize, pr: usize, from: Option<usize>) -> PairState<P> {
        let mut st = PairState {
            cabac: self.cabac.as_ref().map(|c| match from {
                Some(f) => c.mark_from(f),
                None => c.mark(),
            }),
            mbs: [self.mbs[self.slot(mx, 2 * pr)], self.mbs[self.slot(mx, 2 * pr + 1)]],
            y: [P::default(); 512],
            u: [P::default(); 128],
            v: [P::default(); 128],
            last_qp: self.last_qp,
            prev_dqp_nz: self.prev_dqp_nz,
            stats: self.stats.clone(),
        };
        for r in 0..32 {
            let i = self.ry(mx * 16, 32 * pr + r);
            st.y[r * 16..r * 16 + 16].copy_from_slice(&self.band.y[i..i + 16]);
        }
        for r in 0..16 {
            let i = self.rc(mx * 8, 16 * pr + r);
            st.u[r * 8..r * 8 + 8].copy_from_slice(&self.band.u[i..i + 8]);
            st.v[r * 8..r * 8 + 8].copy_from_slice(&self.band.v[i..i + 8]);
        }
        st
    }

    fn restore_pair(&mut self, mx: usize, pr: usize, st: &PairState<P>) {
        if let (Some(c), Some(m)) = (self.cabac.as_mut(), st.cabac.as_ref()) {
            c.reset(m);
        }
        let (top, bottom) = (self.slot(mx, 2 * pr), self.slot(mx, 2 * pr + 1));
        self.mbs[top] = st.mbs[0];
        self.mbs[bottom] = st.mbs[1];
        for r in 0..32 {
            let i = self.ry(mx * 16, 32 * pr + r);
            self.band.y[i..i + 16].copy_from_slice(&st.y[r * 16..r * 16 + 16]);
        }
        for r in 0..16 {
            let i = self.rc(mx * 8, 16 * pr + r);
            self.band.u[i..i + 8].copy_from_slice(&st.u[r * 8..r * 8 + 8]);
            self.band.v[i..i + 8].copy_from_slice(&st.v[r * 8..r * 8 + 8]);
        }
        self.last_qp = st.last_qp;
        self.prev_dqp_nz = st.prev_dqp_nz;
        self.stats = st.stats.clone();
    }

    /// Keep candidate `c` for the current macroblock: its reconstruction, information and syntax. `pair` says how an
    /// MBAFF pair's field flag goes with it.
    fn commit(&mut self, mx: usize, my: usize, qp: u8, mut c: Cand<P>, pair: Option<PairFlag>) {
        let px = mx * 16;
        // reconstruction
        for r in 0..16 {
            let i = self.ry(px, self.yrow(r as isize));
            self.band.y[i..i + 16].copy_from_slice(&c.ry[r * 16..r * 16 + 16]);
        }
        for r in 0..8 {
            let i = self.rc(px / 2, self.crow(r as isize));
            self.band.u[i..i + 8].copy_from_slice(&c.ru[r * 8..r * 8 + 8]);
            self.band.v[i..i + 8].copy_from_slice(&c.rv[r * 8..r * 8 + 8]);
        }
        let kind = c.code.kind;
        let has_dqp = !kind.is_skip() && (c.code.cbp != 0 || kind == MbKind::I16x16);
        let prev_dqp_nz = self.prev_dqp_nz;
        if has_dqp {
            // mb_qp_delta lies in -(26 + QpBdOffset/2)..=25 + QpBdOffset/2 and wraps modulo 52 + QpBdOffset (7.4.5).
            let off = self.f.p.depth.qp_offset;
            let mut d = qp as i32 - self.last_qp as i32;
            if d < -(26 + off / 2) {
                d += 52 + off;
            } else if d > 25 + off / 2 {
                d -= 52 + off;
            }
            c.code.qp_delta = d;
            self.prev_dqp_nz = d != 0;
            self.last_qp = qp;
        } else {
            c.code.qp_delta = 0;
            self.prev_dqp_nz = false;
        }
        c.info.qp = self.last_qp;
        c.info.slice = self.slice_no + 1;
        c.info.kind = kind;
        c.info.cbp = if kind.is_skip() { 0 } else { c.code.cbp };
        c.info.field = self.cur.fmb;
        self.stats.mbs += 1;
        self.stats.qp_sum += c.info.qp as u64;
        if kind.is_intra() {
            self.stats.intra += 1;
        } else if kind.is_skip() {
            self.stats.skip += 1;
        } else {
            self.stats.inter += 1;
        }
        let idx = self.slot(mx, my);
        self.mbs[idx] = c.info;
        // entropy coding
        let slots = self.nbs;
        let skip_slots = match pair {
            Some(pf) if pf.skip_fmb != self.cur.fmb => self.nb_slots(pf.skip_fmb),
            _ => slots,
        };
        // the field flag's neighbours: the left and the above pair of the slice (6.4.10); only an MBAFF frame has
        // pairs, and only its slices start on a pair's top row
        let pr = my / 2;
        let flag_nb = (pair.is_some() && mx > 0).then(|| self.slot(mx - 1, 2 * pr));
        let flag_above = (pair.is_some() && pr > self.y0 / 2).then(|| self.slot(mx, 2 * pr - 2));
        let mut cabac = self.cabac.take();
        let mut cavlc = self.cavlc.take();
        let mut skip_run = self.skip_run;
        {
            let nb = self.nb_ctx(&slots, &self.mbs[idx], prev_dqp_nz);
            if let Some(cab) = cabac.as_mut() {
                if nb.slice_type != SliceType::I {
                    let sk = NbCtx {
                        left: skip_slots.left.map(|i| &self.mbs[i]),
                        top: skip_slots.top.map(|i| &self.mbs[i]),
                        ..self.nb_ctx(&slots, &self.mbs[idx], prev_dqp_nz)
                    };
                    cabac_mb::write_skip_flag(cab, &sk, kind.is_skip());
                }
                if !kind.is_skip() {
                    if pair.is_some_and(|pf| pf.write) {
                        cabac_mb::write_field_flag(cab, flag_nb.map(|i| &self.mbs[i]), flag_above.map(|i| &self.mbs[i]), self.cur.fmb);
                    }
                    cabac_mb::write_mb(cab, &nb, &c.code);
                }
            } else if let Some(w) = cavlc.as_mut() {
                if kind.is_skip() {
                    skip_run += 1;
                } else {
                    if nb.slice_type != SliceType::I {
                        w.write_ue(skip_run);
                        skip_run = 0;
                    }
                    cavlc::write_mb(w, &nb, &c.code);
                }
            }
        }
        self.cabac = cabac;
        self.cavlc = cavlc;
        self.skip_run = skip_run;
    }

    /// Estimated bits (1/256 units) of coding candidate `c` at the current entropy state.
    fn est_bits(&self, _mx: usize, _my: usize, c: &Cand<P>, qp: u8) -> u64 {
        let mut info = c.info;
        info.kind = c.code.kind;
        info.cbp = c.code.cbp;
        info.field = self.cur.fmb;
        let mut code = c.code.clone();
        code.qp_delta = qp as i32 - self.last_qp as i32;
        let nb = self.nb_ctx(&self.nbs, &info, self.prev_dqp_nz);
        if let Some(cab) = self.cabac.as_ref() {
            let mut est = CabacEstimator::new(cab.ctx.clone(), self.f.cost_tab);
            if nb.slice_type != SliceType::I {
                cabac_mb::write_skip_flag(&mut est, &nb, code.kind.is_skip());
            }
            if !code.kind.is_skip() {
                cabac_mb::write_mb(&mut est, &nb, &code);
            }
            est.cost
        } else {
            if code.kind.is_skip() {
                return 256;
            }
            let mut w = BitWriter::new();
            if nb.slice_type != SliceType::I {
                w.write_ue(self.skip_run);
            }
            cavlc::write_mb(&mut w, &nb, &code);
            w.bit_len() as u64 * 256
        }
    }

    pub(super) fn rd_cost(&self, mx: usize, my: usize, c: &Cand<P>, src: &Src<P>, qp: u8) -> u64 {
        let d = ssd(&src.y, 16, &c.ry, 16, 16, 16) + ssd(&src.u, 8, &c.ru, 8, 8, 8) + ssd(&src.v, 8, &c.rv, 8, 8, 8);
        let bits = self.est_bits(mx, my, c, qp);
        let lam = self.f.lam.ssd[qp as usize];
        (d as f64 * 256.0 + lam * bits as f64) as u64
    }
}
