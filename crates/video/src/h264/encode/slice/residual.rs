use super::{
    BLK4_XY, Cand, Deadzone, Depth, Pixel, SliceEnc, Src, cavlc, chroma_qp_prime, decimate_score, dequant_chroma_dc, dequant4, dequant8, fdct4,
    fdct8, idct4, idct8, quant_chroma_dc, quant4, sa8d8, satd,
};

/// `rec = clamp(pred + residual(x, y))` for the 4x4 chroma block at (`bx`, `by`) of an 8x8 chroma plane.
fn add_chroma_residual<P: Pixel>(rec: &mut [P], pred: &[P; 64], d: Depth, bx: usize, by: usize, residual: impl Fn(usize, usize) -> i32) {
    for y in 0..4 {
        for x in 0..4 {
            let i = (by + y) * 8 + bx + x;
            rec[i] = P::clip(pred[i].get() + residual(x, y), d);
        }
    }
}

impl<'a, 'b, P: Pixel> SliceEnc<'a, 'b, P> {
    // ------------------------------------------------------------------ residual coding helpers

    /// Transform + quantise chroma 4x4 block `b` of a component. Returns (unquantised DC, quantised
    /// coefficients in raster order, AC coefficients in scan order).
    fn quant_chroma_ac_block(&self, s: &[P; 64], p: &[P; 64], b: usize, qpc: u8, dz: Deadzone) -> (i32, [i32; 16], [i16; 16]) {
        let (bx, by) = ((b & 1) * 4, (b >> 1) * 4);
        let mut d = [0i32; 16];
        for y in 0..4 {
            for x in 0..4 {
                d[y * 4 + x] = s[(by + y) * 8 + bx + x].get() - p[(by + y) * 8 + bx + x].get();
            }
        }
        let mut t = fdct4(&d);
        let dc = t[0];
        quant4(&mut t, self.f.qt, qpc, dz, true);
        if self.f.p.cavlc_clamp {
            for v in t.iter_mut().skip(1) {
                *v = (*v).clamp(-cavlc::MAX_LEVEL, cavlc::MAX_LEVEL);
            }
        }
        let mut scan = [0i16; 16];
        for k in 1..16 {
            scan[k] = t[self.f.p.scan4[k]] as i16;
        }
        (dc, t, scan)
    }

    /// Code chroma residual for prediction `pu`, `pv`; fills code/info and reconstruction. Returns chroma cbp.
    pub(super) fn code_chroma(&self, src: &Src<P>, pu: &[P; 64], pv: &[P; 64], qp: u8, intra: bool, c: &mut Cand<P>) -> u8 {
        let qt = self.f.qt;
        let qpc = chroma_qp_prime(qp as i32, self.f.p.chroma_qp_offset, self.f.p.depth.qp_offset);
        let dz = if intra { Deadzone::INTRA } else { Deadzone::INTER };
        let mut dc_any = false;
        let mut ac_any = false;
        let mut coefs = [[[0i32; 16]; 4]; 2];
        let mut dcl = [[0i32; 4]; 2];
        for comp in 0..2 {
            let (s, p) = if comp == 0 { (&src.u, pu) } else { (&src.v, pv) };
            let mut dc = [0i32; 4];
            let mut ac_score = 0;
            for b in 0..4 {
                let (dc_coef, t, scan) = self.quant_chroma_ac_block(s, p, b, qpc, dz);
                dc[b] = dc_coef;
                ac_score += decimate_score(&scan[1..]);
                c.code.cac[comp * 4 + b] = scan;
                coefs[comp][b] = t;
            }
            if !intra && self.f.p.decimate && ac_score < 7 {
                for b in 0..4 {
                    c.code.cac[comp * 4 + b] = [0; 16];
                    for k in 1..16 {
                        coefs[comp][b][k] = 0;
                    }
                }
            }
            let (mut lv, _) = quant_chroma_dc(&dc, qt, qpc, dz);
            if self.f.p.cavlc_clamp {
                for v in lv.iter_mut() {
                    *v = (*v).clamp(-cavlc::MAX_LEVEL, cavlc::MAX_LEVEL);
                }
            }
            dcl[comp] = lv;
            for b in 0..4 {
                c.code.cdc[comp][b] = lv[b] as i16;
            }
            dc_any |= lv.iter().any(|&v| v != 0);
            ac_any |= c.code.cac[comp * 4..comp * 4 + 4].iter().any(|b| b.iter().any(|&v| v != 0));
        }
        let cbp = if ac_any {
            2
        } else if dc_any {
            1
        } else {
            0
        };
        c.info.dc_cbf &= 1;
        for comp in 0..2 {
            let p = if comp == 0 { pu } else { pv };
            let dcq = dequant_chroma_dc(&dcl[comp], qt, qpc);
            if dcl[comp].iter().any(|&v| v != 0) {
                c.info.dc_cbf |= 2 << comp;
            }
            for b in 0..4 {
                let (bx, by) = ((b & 1) * 4, (b >> 1) * 4);
                let mut t = coefs[comp][b];
                let nz = if cbp == 2 { t.iter().skip(1).filter(|&&v| v != 0).count() as u8 } else { 0 };
                c.info.nnz_c[comp * 4 + b] = nz;
                if cbp != 2 {
                    t = [0; 16];
                } else {
                    dequant4(&mut t, qt, qpc, true);
                }
                t[0] = dcq[b];
                let rec = if comp == 0 { &mut c.ru } else { &mut c.rv };
                if nz == 0 {
                    let dcv = (t[0] + 32) >> 6;
                    add_chroma_residual(rec, p, self.f.p.depth, bx, by, |_, _| dcv);
                } else {
                    let r = idct4(&t);
                    add_chroma_residual(rec, p, self.f.p.depth, bx, by, |x, y| r[y * 4 + x]);
                }
            }
        }
        if cbp == 0 {
            c.code.cdc = [[0; 4]; 2];
        }
        if cbp != 2 {
            c.code.cac = [[0; 16]; 8];
        }
        cbp
    }

    /// Inter luma residual with the 4x4 transform. Returns luma cbp.
    fn code_luma4(&self, src: &[P; 256], pred: &[P; 256], qp: u8, dz: Deadzone, c: &mut Cand<P>) -> u8 {
        let decimate = self.f.p.decimate;
        let qt = self.f.qt;
        let mut coefs = [[0i32; 16]; 16];
        let mut score8 = [0u32; 4];
        for blk in 0..16 {
            let (bx, by) = BLK4_XY[blk];
            let mut d = [0i32; 16];
            for y in 0..4 {
                for x in 0..4 {
                    let i = (by * 4 + y) * 16 + bx * 4 + x;
                    d[y * 4 + x] = src[i].get() - pred[i].get();
                }
            }
            let mut t = fdct4(&d);
            self.quant_luma4(&mut t, qp, dz);
            if self.f.p.cavlc_clamp {
                for v in t.iter_mut() {
                    *v = (*v).clamp(-cavlc::MAX_LEVEL, cavlc::MAX_LEVEL);
                }
            }
            let mut scan = [0i16; 16];
            for k in 0..16 {
                scan[k] = t[self.f.p.scan4[k]] as i16;
            }
            score8[blk / 4] += decimate_score(&scan);
            c.code.luma4[blk] = scan;
            coefs[blk] = t;
        }
        let mut cbp = 0u8;
        let total: u32 = score8.iter().sum();
        for b8 in 0..4 {
            let kill = decimate && (score8[b8] < 4 || total < 6);
            for i in 0..4 {
                let blk = b8 * 4 + i;
                if kill {
                    c.code.luma4[blk] = [0; 16];
                    coefs[blk] = [0; 16];
                }
                if c.code.luma4[blk].iter().any(|&v| v != 0) {
                    cbp |= 1 << b8;
                }
            }
        }
        for blk in 0..16 {
            let (bx, by) = BLK4_XY[blk];
            let nz = c.code.luma4[blk].iter().filter(|&&v| v != 0).count() as u8;
            c.info.nnz[by * 4 + bx] = nz;
            let off = by * 4 * 16 + bx * 4;
            if nz == 0 {
                for y in 0..4 {
                    c.ry[off + y * 16..off + y * 16 + 4].copy_from_slice(&pred[off + y * 16..off + y * 16 + 4]);
                }
            } else {
                let mut t = coefs[blk];
                dequant4(&mut t, qt, qp, false);
                let r = idct4(&t);
                for y in 0..4 {
                    for x in 0..4 {
                        let i = off + y * 16 + x;
                        c.ry[i] = P::clip(pred[i].get() + r[y * 4 + x], self.f.p.depth);
                    }
                }
            }
        }
        cbp
    }

    /// Inter luma residual with the 8x8 transform. Returns luma cbp.
    fn code_luma8(&self, src: &[P; 256], pred: &[P; 256], qp: u8, dz: Deadzone, c: &mut Cand<P>) -> u8 {
        let decimate = self.f.p.decimate;
        let qt = self.f.qt;
        let mut coefs = [[0i32; 64]; 4];
        let mut score = [0u32; 4];
        for b8 in 0..4 {
            let (ox, oy) = ((b8 & 1) * 8, (b8 >> 1) * 8);
            let mut d = [0i32; 64];
            for y in 0..8 {
                for x in 0..8 {
                    let i = (oy + y) * 16 + ox + x;
                    d[y * 8 + x] = src[i].get() - pred[i].get();
                }
            }
            let mut t = fdct8(&d);
            self.quant_luma8(&mut t, qp, dz);
            let mut scan = [0i16; 64];
            for k in 0..64 {
                scan[k] = t[self.f.p.scan8[k]] as i16;
            }
            score[b8] = decimate_score(&scan);
            c.code.luma8[b8] = scan;
            coefs[b8] = t;
        }
        let total: u32 = score.iter().sum();
        let mut cbp = 0;
        for b8 in 0..4 {
            let (ox, oy) = ((b8 & 1) * 8, (b8 >> 1) * 8);
            if decimate && (score[b8] < 4 || total < 6) {
                c.code.luma8[b8] = [0; 64];
                coefs[b8] = [0; 64];
            }
            let nz = c.code.luma8[b8].iter().filter(|&&v| v != 0).count() as u8;
            let (bx, by) = (ox / 4, oy / 4);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                c.info.nnz[(by + dy) * 4 + bx + dx] = nz;
            }
            if nz == 0 {
                for y in 0..8 {
                    let o = (oy + y) * 16 + ox;
                    c.ry[o..o + 8].copy_from_slice(&pred[o..o + 8]);
                }
                continue;
            }
            cbp |= 1 << b8;
            let mut t = coefs[b8];
            dequant8(&mut t, qt, qp);
            let r = idct8(&t);
            for y in 0..8 {
                for x in 0..8 {
                    let i = (oy + y) * 16 + ox + x;
                    c.ry[i] = P::clip(pred[i].get() + r[y * 8 + x], self.f.p.depth);
                }
            }
        }
        cbp
    }

    /// Code an inter candidate's residual given its luma/chroma prediction. With the adaptive transform size, the 8x8
    /// transform is taken when the 8x8 Hadamard cost of the residual is no higher than the 4x4 one (SA8D against
    /// SATD), and only that size is coded. A candidate that may be kept goes through [`Self::code_inter_rd`] instead.
    pub(super) fn code_inter(&self, src: &Src<P>, py: &[P; 256], pu: &[P; 64], pv: &[P; 64], qp: u8, c: &mut Cand<P>) {
        self.code_inter_sized(src, py, pu, pv, qp, c, None)
    }

    /// Code the residual of the inter candidate of macroblock (`mx`, `my`) that the decision keeps, or that
    /// rate-distortion costs compare. With [`EncParams::rd_t8`](super::EncParams::rd_t8) it is coded with both
    /// transform sizes and the one of lower squared error plus lambda times its CABAC-estimated bits kept: on 1080p at
    /// 8 and 25 Mbit/s that measured 0.05 to 0.09 dB and 0.15 VMAF more than the Hadamard costs' choice, at a tenth
    /// of the speed of Balanced.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn code_inter_rd(&self, mx: usize, my: usize, src: &Src<P>, py: &[P; 256], pu: &[P; 64], pv: &[P; 64], qp: u8, c: &mut Cand<P>) {
        if !(self.f.p.rd_t8 && self.f.p.t8x8 && self.f.p.adaptive_t8) {
            return self.code_inter(src, py, pu, pv, qp, c);
        }
        let mut c8 = Box::new(c.clone());
        self.code_inter_sized(src, py, pu, pv, qp, c, Some(false));
        self.code_inter_sized(src, py, pu, pv, qp, &mut c8, Some(true));
        // a residual that quantises to nothing codes no transform size: the 4x4 candidate is the same
        if c8.code.t8x8 && self.rd_cost(mx, my, &c8, src, qp) < self.rd_cost(mx, my, c, src, qp) {
            *c = *c8;
        }
    }

    /// [`Self::code_inter`] with the transform size given (`Some(true)`: 8x8) instead of chosen.
    #[allow(clippy::too_many_arguments)]
    fn code_inter_sized(&self, src: &Src<P>, py: &[P; 256], pu: &[P; 64], pv: &[P; 64], qp: u8, c: &mut Cand<P>, size8: Option<bool>) {
        let use8 = self.f.p.t8x8
            && size8.unwrap_or(true)
            && (size8.is_some() || !self.f.p.adaptive_t8 || {
                let s4 = satd(&src.y, 16, py, 16, 16, 16);
                let s8: u32 = (0..4).map(|b| (b >> 1) * 128 + (b & 1) * 8).map(|o| sa8d8(&src.y[o..], 16, &py[o..], 16)).sum();
                s8 <= s4
            });
        let cbpl = if use8 { self.code_luma8(&src.y, py, qp, Deadzone::INTER, c) } else { self.code_luma4(&src.y, py, qp, Deadzone::INTER, c) };
        c.code.t8x8 = use8 && cbpl != 0;
        c.info.t8x8 = c.code.t8x8;
        let cbpc = self.code_chroma(src, pu, pv, qp, false, c);
        c.code.cbp = cbpl | (cbpc << 4);
    }
}
