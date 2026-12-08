//! Slice encoding: macroblock analysis, mode decision, residual coding, reconstruction and entropy coding.

use craft_media::bitstream::BitWriter;

use crate::h264::encode::cabac::{BinSink, CabacEncoder, CabacEstimator, Contexts, CostTable};
use crate::h264::encode::dsp::{sa8d8, sad, sad8, sad16, satd, ssd};
use crate::h264::encode::intra::{Edge4, Edge8, filter8, mode_available, pred_chroma, pred4x4, pred8x8, pred16x16};
use crate::h264::encode::mbinfo::{MbInfo, MbKind, Mv, Part};
use crate::h264::encode::nal::{SliceHeader, SliceType, nal};
use crate::h264::encode::picture::{CHROMA_PAD, Frame, LUMA_PAD, RefPic, avg_into};
use crate::h264::encode::pixel::{Depth, Pixel, QP_PRIME_MAX};
use crate::h264::encode::syntax::{MbCode, NbCtx};
use crate::h264::encode::tables::{BLK4_XY, FIELD_SCAN4, FIELD_SCAN8, NUM_CTX, RASTER_TO_BLK4, chroma_qp_prime};
use crate::h264::encode::transform::{
    Deadzone, QuantTables, dequant_chroma_dc, dequant_luma_dc, dequant4, dequant8, fdct4, fdct8, idct4, idct8, quant_chroma_dc, quant_luma_dc,
    quant4, quant8,
};
use crate::h264::encode::{cabac_mb, cavlc};

mod b_slices;
mod intra;
mod macroblock;
mod motion;
mod rdoq;
mod residual;

/// Most active references per list.
pub const MAX_REFS: usize = 4;

/// Encoder tuning derived from the preset.
#[derive(Clone, Debug)]
pub struct EncParams {
    pub mbw: usize,
    pub mbh: usize,
    pub cabac: bool,
    pub t8x8: bool,
    pub i4x4: bool,
    pub i8x8: bool,
    pub partitions: bool,
    pub me_range: i32,
    /// 0 = full-pel, 1 = half-pel, 2 = quarter-pel refinement.
    pub subpel: u8,
    /// Extra quarter-pel refinement rounds.
    pub subpel_rounds: u8,
    pub rd: bool,
    /// Rate-distortion optimised quantisation of luma residuals (CABAC only), and every intra size coded in full in I
    /// slices, the best kept by rate-distortion cost.
    pub rdoq: bool,
    pub chroma_qp_offset: i32,
    pub decimate: bool,
    /// Adaptive 4x4/8x8 transform decision for inter macroblocks.
    pub adaptive_t8: bool,
    /// Always try intra in P/B frames (otherwise only when inter looks poor).
    pub always_intra: bool,
    /// Maximum CAVLC level magnitude (Baseline).
    pub cavlc_clamp: bool,
    /// Whether the 16x16 motion search tries skip, zero and co-located starts.
    pub extra_motion_search_starts: bool,
    pub depth: Depth,
    /// The pictures are fields (`mbh` is the height of one field): field scans and field CABAC contexts.
    pub field: bool,
    /// Coefficient scans (frame zig-zag or field scan, 8.5.6): scan index -> raster index.
    pub scan4: &'static [usize; 16],
    pub scan8: &'static [usize; 64],
}

/// Per-frame shared encoding state.
pub struct FrameEnc<'a, P> {
    pub p: &'a EncParams,
    pub qt: &'a QuantTables,
    pub cost_tab: &'a CostTable,
    pub st: SliceType,
    pub src: &'a Frame<P>,
    /// RefPicList0 and RefPicList1, as many entries as are active (at most [`MAX_REFS`] each).
    pub l0: Vec<&'a RefPic<P>>,
    pub l1: Vec<&'a RefPic<P>>,
    /// The field this picture is (0 top, 1 bottom), or `None` for a frame.
    pub parity: Option<u8>,
    /// Slice QP'Y (QPY + QpBdOffsetY); every `qp` in this module is a QP'.
    pub qp: u8,
    pub aq: &'a [i8],
    pub hdr: SliceHeader,
    pub nal_ref_idc: u8,
    pub nal_type: u8,
    pub cabac_table: &'a [(i8, i8); NUM_CTX],
    pub lam: &'a Lambdas,
    /// An MBAFF frame: macroblocks are coded in pairs, each pair as two frame macroblocks or two field macroblocks.
    pub mbaff: bool,
    /// The reference lists of an MBAFF frame's field macroblocks, per parity of the macroblock (0 the top one of its
    /// pair, 1 the bottom one) and list: each frame of `l0` / `l1` as its field of that parity, then its other field
    /// (8.4.2.1). Empty unless `mbaff`.
    pub fl: [[Vec<&'a RefPic<P>>; 2]; 2],
    /// How an MBAFF frame chooses between frame and field macroblock pairs.
    pub pair_mode: PairMode,
}

/// How the macroblock pairs of an MBAFF frame are given their structure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairMode {
    /// Every pair is coded both ways and the one of lower rate-distortion cost kept.
    Trial,
    /// Every pair is a frame pair (tests).
    #[cfg(test)]
    Frame,
    /// Every pair is a field pair (tests).
    #[cfg(test)]
    Field,
}

/// Lambda tables indexed by QP'. At higher bit depths QP' = QP + 6 * (BitDepth - 8), so the same QP gets
/// a lambda 4^(BitDepth - 8) times larger, matching the larger SSD (and 2^(BitDepth - 8) for SATD).
pub struct Lambdas {
    /// SATD/SAD-domain lambda, Q8.
    pub sad: [u32; QP_PRIME_MAX + 1],
    /// SSD-domain lambda (for RD), Q8 per 1/256 bit.
    pub ssd: [f64; QP_PRIME_MAX + 1],
}

impl Lambdas {
    pub fn new() -> Self {
        let mut sad = [0u32; QP_PRIME_MAX + 1];
        let mut ssd_ = [0f64; QP_PRIME_MAX + 1];
        for qp in 0..=QP_PRIME_MAX {
            let l = 0.85 * 2f64.powf((qp as f64 - 12.0) / 3.0);
            ssd_[qp] = l;
            sad[qp] = ((l.sqrt()) * 256.0).round().max(16.0) as u32;
        }
        Lambdas { sad, ssd: ssd_ }
    }
}

impl Default for Lambdas {
    fn default() -> Self {
        Self::new()
    }
}

/// Mutable band of reconstructed rows belonging to one slice.
pub struct Band<'b, P> {
    pub y: &'b mut [P],
    pub u: &'b mut [P],
    pub v: &'b mut [P],
    pub ys: usize,
    pub cs: usize,
}

#[derive(Default, Clone, Debug)]
pub struct SliceStats {
    pub bits: u64,
    pub intra: u32,
    pub skip: u32,
    pub inter: u32,
    pub qp_sum: u64,
    pub mbs: u32,
}

pub struct SliceOut {
    pub nal: Vec<u8>,
    #[allow(dead_code)]
    pub stats: SliceStats,
}

#[derive(Clone, Copy)]
struct Avail {
    left: bool,
    top: bool,
    tr: bool,
    tl: bool,
}

struct MbEdges<P> {
    top: [P; 24],
    left: [P; 16],
    tl: P,
    ctop: [[P; 8]; 2],
    cleft: [[P; 8]; 2],
    ctl: [P; 2],
}

#[derive(Clone)]
struct Cand<P> {
    code: MbCode,
    info: MbInfo,
    ry: [P; 256],
    ru: [P; 64],
    rv: [P; 64],
    cost: u64,
}

impl<P: Pixel> Cand<P> {
    fn new() -> Box<Cand<P>> {
        Box::new(Cand {
            code: MbCode::default(),
            info: MbInfo::default(),
            ry: [P::default(); 256],
            ru: [P::default(); 64],
            rv: [P::default(); 64],
            cost: u64::MAX,
        })
    }
}

#[inline]
fn se_bits(v: i32) -> u32 {
    let k = if v > 0 { 2 * v as u32 - 1 } else { (-2 * v) as u32 };
    2 * (31 - (k + 1).leading_zeros()) + 1
}

#[inline]
fn mv_bits(mv: Mv, mvp: Mv) -> u32 {
    se_bits(mv.x as i32 - mvp.x as i32) + se_bits(mv.y as i32 - mvp.y as i32)
}

/// Table 6-4 (6.4.12.2): the macroblock of an MBAFF frame holding the luma (or chroma, `max_h` 8) location (`xn`,
/// `yn`) left of, above left of, above or above right of the current macroblock (`yn` below `max_h`). `frame` and
/// `bottom` describe the current macroblock; `pair(dx, dy)` says whether the pair at that offset from the current
/// pair is available and whether it is a frame pair. Returns the pair's offset ((0, 0): the current pair), whether
/// the location is in its bottom macroblock (mbAddrX + 1), and yM.
fn mbaff_neighbour(
    xn: i32,
    yn: i32,
    max_h: i32,
    frame: bool,
    bottom: bool,
    pair: impl Fn(isize, isize) -> Option<bool>,
) -> Option<(isize, isize, bool, i32)> {
    let max_w = max_h;
    if xn < 0 && yn < 0 {
        // mbAddrD, or mbAddrA for a bottom frame macroblock
        return match (frame, bottom) {
            (true, false) | (false, true) => pair(-1, -1).map(|_| (-1, -1, true, yn)),
            (true, true) => pair(-1, 0).map(|af| if af { (-1, 0, false, yn) } else { (-1, 0, true, (yn + max_h) >> 1) }),
            (false, false) => pair(-1, -1).map(|df| if df { (-1, -1, true, 2 * yn) } else { (-1, -1, false, yn) }),
        };
    }
    if xn < 0 {
        if yn < 0 {
            return None;
        }
        let af = pair(-1, 0)?;
        let (lower, ym) = match (frame, bottom, af) {
            (true, false, true) => (false, yn),
            (true, false, false) => (yn % 2 != 0, yn >> 1),
            (true, true, true) => (true, yn),
            (true, true, false) => (yn % 2 != 0, (yn + max_h) >> 1),
            (false, false, true) if yn < max_h / 2 => (false, yn << 1),
            (false, false, true) => (true, (yn << 1) - max_h),
            (false, true, true) if yn < max_h / 2 => (false, (yn << 1) + 1),
            (false, true, true) => (true, (yn << 1) + 1 - max_h),
            (false, false, false) => (false, yn),
            (false, true, false) => (true, yn),
        };
        return Some((-1, 0, lower, ym));
    }
    if yn >= 0 {
        // right of the macroblock on its own rows: not available
        return None;
    }
    // mbAddrB (xn within the macroblock) or mbAddrC (beyond it)
    let dx = if xn < max_w { 0 } else { 1 };
    match (frame, bottom) {
        (true, true) => (dx == 0).then_some((0, 0, false, yn)),
        (true, false) | (false, true) => pair(dx, -1).map(|_| (dx, -1, true, yn)),
        (false, false) => pair(dx, -1).map(|nf| if nf { (dx, -1, true, 2 * yn) } else { (dx, -1, false, yn) }),
    }
}

fn median(a: i16, b: i16, c: i16) -> i16 {
    a.max(b).min(a.min(b).max(c))
}

fn decimate_score(levels: &[i16]) -> u32 {
    const T: [u32; 16] = [3, 2, 2, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut score = 0;
    let mut run = 0usize;
    for &l in levels {
        if l == 0 {
            run += 1;
            continue;
        }
        if l.unsigned_abs() > 1 {
            return 64;
        }
        score += T[run.min(15)];
        run = 0;
    }
    score
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Normal,
    Top16x8,
    Bottom16x8,
    Left8x16,
    Right8x16,
}

pub struct SliceEnc<'a, 'b, P> {
    f: &'a FrameEnc<'a, P>,
    band: Band<'b, P>,
    mbs: &'b mut [MbInfo],
    y0: usize,
    y1: usize,
    slice_no: u16,
    last_qp: u8,
    prev_dqp_nz: bool,
    cabac: Option<CabacEncoder>,
    cavlc: Option<BitWriter>,
    skip_run: u32,
    stats: SliceStats,
    /// The macroblock being analysed or written, and where its entropy-coding neighbours are.
    cur: Cur,
    nbs: NbSlots,
    /// The squared error of the macroblocks of the pair being coded (MBAFF), summed as they are committed.
    pair_ssd: u64,
}

/// The neighbours of [`NbCtx`] as indices into the slice's [`MbInfo`] array (see [`SliceEnc::nb_slots`]).
#[derive(Clone, Copy, Default)]
struct NbSlots {
    left: Option<usize>,
    top: Option<usize>,
    left4: [Option<(usize, u8)>; 4],
    leftc: [Option<(usize, u8)>; 2],
}

/// The macroblock being coded: column `mx` and row `my` of the picture's macroblocks (its index in the slice's
/// [`MbInfo`] array); in an MBAFF frame `my / 2` is its pair's row and `my % 2` says whether it is the pair's
/// bottom macroblock, and `fmb` whether the pair is a field pair.
#[derive(Clone, Copy, Default)]
struct Cur {
    mx: usize,
    my: usize,
    fmb: bool,
}

impl<'a, 'b, P: Pixel> SliceEnc<'a, 'b, P> {
    pub fn new(f: &'a FrameEnc<'a, P>, band: Band<'b, P>, mbs: &'b mut [MbInfo], y0: usize, y1: usize, slice_no: u16) -> Self {
        SliceEnc {
            f,
            band,
            mbs,
            y0,
            y1,
            slice_no,
            last_qp: f.qp,
            prev_dqp_nz: false,
            cabac: None,
            cavlc: None,
            skip_run: 0,
            stats: SliceStats::default(),
            cur: Cur::default(),
            nbs: NbSlots::default(),
            pair_ssd: 0,
        }
    }

    pub fn encode(mut self) -> SliceOut {
        let f = self.f;
        let mbw = f.p.mbw;
        let mut hdr = f.hdr.clone();
        // first_mb_in_slice counts macroblock pairs in an MBAFF frame (7-26)
        hdr.first_mb = (if f.mbaff { self.y0 / 2 } else { self.y0 } * mbw) as u32;
        let mut bw = BitWriter::new();
        hdr.write(&mut bw);
        if f.p.cabac {
            while !bw.is_byte_aligned() {
                bw.write_bit(true);
            }
            let ctx = Contexts::init(f.cabac_table, f.qp as i32 - f.p.depth.qp_offset);
            self.cabac = Some(CabacEncoder::new(ctx, bw.finish()));
        } else {
            self.cavlc = Some(bw);
        }
        if f.mbaff {
            // pairs in raster order, each the top macroblock then the bottom one; end_of_slice_flag after each pair
            for pr in self.y0 / 2..self.y1 / 2 {
                for mx in 0..mbw {
                    self.encode_pair(mx, pr);
                    if let Some(c) = self.cabac.as_mut() {
                        let last = 2 * pr + 2 >= self.y1 && mx + 1 == mbw;
                        if !last {
                            c.terminate(0);
                        }
                    }
                }
            }
        } else {
            for my in self.y0..self.y1 {
                for mx in 0..mbw {
                    self.encode_mb(mx, my);
                    if let Some(c) = self.cabac.as_mut() {
                        let last = my + 1 == self.y1 && mx + 1 == mbw;
                        if !last {
                            c.terminate(0);
                        }
                    }
                }
            }
        }
        let rbsp = if let Some(c) = self.cabac.take() {
            c.finish()
        } else {
            let mut w = self.cavlc.take().unwrap_or_default();
            if self.skip_run > 0 {
                w.write_ue(self.skip_run);
            }
            w.rbsp_trailing();
            w.finish()
        };
        self.stats.bits = rbsp.len() as u64 * 8;
        SliceOut { nal: nal(f.nal_ref_idc, f.nal_type, &rbsp), stats: self.stats }
    }

    // ------------------------------------------------------------------ neighbour access

    /// The index in `mbs` of macroblock (`mx`, `my`).
    #[inline]
    fn slot(&self, mx: usize, my: usize) -> usize {
        (my - self.y0) * self.f.p.mbw + mx
    }

    /// Which neighbours of the current macroblock intra prediction may use. In an MBAFF frame the macroblocks to the
    /// left are the left pair's, those above the pairs above, except that a frame macroblock at the bottom of its pair
    /// has the top one above it (and none above right): 6.4.12.2.
    fn avail(&self, mx: usize, my: usize) -> Avail {
        let mbw = self.f.p.mbw;
        if !self.f.mbaff {
            let top = my > self.y0;
            return Avail { left: mx > 0, top, tr: top && mx + 1 < mbw, tl: top && mx > 0 };
        }
        let (left, above) = (mx > 0, my / 2 > self.y0 / 2);
        if !self.cur.fmb && my % 2 == 1 {
            Avail { left, top: true, tr: false, tl: left }
        } else {
            Avail { left, top: above, tr: above && mx + 1 < mbw, tl: above && left }
        }
    }

    /// Whether the current macroblock is coded with field scans and contexts: a field picture's or a field
    /// macroblock.
    #[inline]
    fn field_mb(&self) -> bool {
        self.f.p.field || self.cur.fmb
    }

    #[inline]
    fn scan4(&self) -> &'static [usize; 16] {
        if self.cur.fmb { &FIELD_SCAN4 } else { self.f.p.scan4 }
    }

    #[inline]
    fn scan8(&self) -> &'static [usize; 64] {
        if self.cur.fmb { &FIELD_SCAN8 } else { self.f.p.scan8 }
    }

    /// The field the current macroblock's samples are in: a field picture's parity, a field macroblock's (0 at the
    /// top of its pair, 1 at the bottom); `None` in a frame.
    #[inline]
    fn parity(&self) -> Option<u8> {
        if self.cur.fmb { Some((self.cur.my % 2) as u8) } else { self.f.parity }
    }

    /// The reference lists of the current macroblock: the picture's, or a field macroblock's field lists.
    #[inline]
    fn lists(&self) -> [&'a [&'a RefPic<P>]; 2] {
        let f: &'a FrameEnc<'a, P> = self.f;
        if self.cur.fmb {
            let k = self.cur.my % 2;
            [&f.fl[k][0], &f.fl[k][1]]
        } else {
            [&f.l0, &f.l1]
        }
    }

    /// The top-left luma sample of the current macroblock in the picture its samples and references are in: the
    /// frame, or for a field macroblock its field of the frame.
    #[inline]
    fn origin(&self) -> (usize, usize) {
        let Cur { mx, my, fmb } = self.cur;
        if fmb { (mx * 16, (my / 2) * 16) } else { (mx * 16, my * 16) }
    }

    /// The luma height of the picture of [`Self::origin`].
    #[inline]
    fn pic_h(&self) -> usize {
        if self.cur.fmb { self.f.p.mbh * 8 } else { self.f.p.mbh * 16 }
    }

    /// The row of the picture (the band's rows) holding luma line `k` (-1 to 15) of the current macroblock: a field
    /// macroblock's lines are every other row of its pair, from the top row of its parity.
    #[inline]
    fn yrow(&self, k: isize) -> usize {
        let Cur { my, fmb, .. } = self.cur;
        let r = if fmb { 32 * (my / 2) as isize + (my % 2) as isize + 2 * k } else { 16 * my as isize + k };
        r.max(0) as usize
    }

    /// [`Self::yrow`] for chroma line `k` (-1 to 7).
    #[inline]
    fn crow(&self, k: isize) -> usize {
        let Cur { my, fmb, .. } = self.cur;
        let r = if fmb { 16 * (my / 2) as isize + (my % 2) as isize + 2 * k } else { 8 * my as isize + k };
        r.max(0) as usize
    }

    /// The macroblock (its index in `mbs`) holding the luma location (`xn`, `yn`) (chroma for `max_h` 8) relative to
    /// the current macroblock, and the location (xW, yW) in it (6.4.12): `None` when it is not available (outside the
    /// picture or the slice, or not coded yet). `fmb` is the structure the current macroblock is taken to have: an
    /// MBAFF pair's skip flags are coded before its field flag, with the inferred one (9.3.3.1.1.1).
    fn locate(&self, xn: i32, yn: i32, max_h: i32, fmb: bool) -> Option<(usize, usize, usize)> {
        let Cur { mx, my, .. } = self.cur;
        let mbw = self.f.p.mbw;
        let max_w = max_h;
        if yn >= max_h {
            return None;
        }
        let xw = xn.rem_euclid(max_w) as usize;
        if (0..max_w).contains(&xn) && yn >= 0 {
            return Some((self.slot(mx, my), xw, yn as usize));
        }
        if !self.f.mbaff {
            let dx: isize = if xn < 0 {
                -1
            } else if xn >= max_w {
                1
            } else {
                0
            };
            if yn >= 0 && dx == 1 {
                return None;
            }
            let x = mx.checked_add_signed(dx).filter(|&x| x < mbw)?;
            let y = if yn < 0 { my.checked_sub(1).filter(|&y| y >= self.y0)? } else { my };
            return Some((self.slot(x, y), xw, yn.rem_euclid(max_h) as usize));
        }
        let (pr, pr0) = (my / 2, self.y0 / 2);
        // whether the pair at (dx, dy) from the current one is available, and a frame pair
        let pair = |dx: isize, dy: isize| -> Option<bool> {
            let x = mx.checked_add_signed(dx).filter(|&x| x < mbw)?;
            let y = pr.checked_add_signed(dy).filter(|&y| y >= pr0)?;
            Some(!self.mbs[self.slot(x, 2 * y)].field)
        };
        let (dx, dy, lower, ym) = mbaff_neighbour(xn, yn, max_h, !fmb, my % 2 == 1, pair)?;
        let x = mx.checked_add_signed(dx)?;
        let y = pr.checked_add_signed(dy)?;
        Some((self.slot(x, 2 * y + usize::from(lower)), xw, ym.rem_euclid(max_h) as usize))
    }

    #[inline]
    fn ry(&self, x: usize, y: usize) -> usize {
        (y - self.y0 * 16) * self.band.ys + LUMA_PAD + x
    }
    #[inline]
    fn rc(&self, x: usize, y: usize) -> usize {
        (y - self.y0 * 8) * self.band.cs + CHROMA_PAD + x
    }

    /// The samples around the current macroblock that intra prediction uses: the line above it, the column left of
    /// it and the sample above left, on its own lines (every other one of its pair for a field macroblock), which in
    /// an MBAFF frame is where 6.4.12.2 finds them whatever the neighbouring pairs' structure.
    fn edges(&self, mx: usize, _my: usize, av: Avail) -> MbEdges<P> {
        let px = mx * 16;
        let m = P::of(self.f.p.depth.mid);
        let mut e = MbEdges { top: [m; 24], left: [m; 16], tl: m, ctop: [[m; 8]; 2], cleft: [[m; 8]; 2], ctl: [m; 2] };
        if av.top {
            let i = self.ry(px, self.yrow(-1));
            e.top[..16].copy_from_slice(&self.band.y[i..i + 16]);
            if av.tr {
                e.top[16..24].copy_from_slice(&self.band.y[i + 16..i + 24]);
            } else {
                let v = e.top[15];
                e.top[16..24].fill(v);
            }
            for (c, pl) in [&*self.band.u, &*self.band.v].into_iter().enumerate() {
                let i = self.rc(px / 2, self.crow(-1));
                e.ctop[c].copy_from_slice(&pl[i..i + 8]);
            }
        }
        if av.left {
            for y in 0..16 {
                e.left[y] = self.band.y[self.ry(px - 1, self.yrow(y as isize))];
            }
            for (c, pl) in [&*self.band.u, &*self.band.v].into_iter().enumerate() {
                for y in 0..8 {
                    e.cleft[c][y] = pl[self.rc(px / 2 - 1, self.crow(y as isize))];
                }
            }
        }
        if av.tl {
            e.tl = self.band.y[self.ry(px - 1, self.yrow(-1))];
            e.ctl[0] = self.band.u[self.rc(px / 2 - 1, self.crow(-1))];
            e.ctl[1] = self.band.v[self.rc(px / 2 - 1, self.crow(-1))];
        }
        e
    }

    /// The motion of the partition covering luma location (`xs`, `ys`) relative to the current macroblock (8.4.1.3.2):
    /// `None` when not available; Some((ref, mv)) with ref = -1 for intra / list unused. Inside the current macroblock
    /// only the 4x4 blocks of `nb.mask` (partitions already decided, in `nb.cur`) count. In an MBAFF frame a
    /// neighbour of the other structure has its vertical vector and reference index scaled to the current
    /// macroblock's (8-214 to 8-217; `/` truncating toward zero).
    fn nb_part(&self, nb: MvNb, xs: i32, ys: i32, list: usize) -> Option<(i8, Mv)> {
        let MvNb { cur, mask, .. } = nb;
        if (0..16).contains(&xs) && (0..16).contains(&ys) {
            let r = ((ys / 4) * 4 + xs / 4) as usize;
            if mask & (1 << r) != 0 {
                return Some((cur.ref_at(list, r), cur.mv[list][r]));
            }
            return None;
        }
        let (slot, xw, yw) = self.locate(xs, ys, 16, self.cur.fmb)?;
        let m = &self.mbs[slot];
        let r = (yw / 4) * 4 + xw / 4;
        if m.kind.is_intra() {
            return Some((-1, Mv::ZERO));
        }
        let rf = m.ref_at(list, r);
        if rf < 0 {
            return Some((-1, Mv::ZERO));
        }
        let mv = m.mv[list][r];
        if !self.f.mbaff || m.field == self.cur.fmb {
            return Some((rf, mv));
        }
        Some(if self.cur.fmb { (rf.saturating_mul(2), Mv { x: mv.x, y: mv.y / 2 }) } else { (rf / 2, Mv { x: mv.x, y: mv.y.saturating_mul(2) }) })
    }

    /// Motion vector predictor (§8.4.1.3) for a partition at 4x4 coords (x, y) of size (w, h) (in 4x4 units).
    fn mvp(&self, nb: MvNb, geom: PartGeom, list: usize, rf: i8) -> Mv {
        let PartGeom { x, y, w, shape } = geom;
        let (x, y, w) = (4 * x, 4 * y, 4 * w);
        let a = self.nb_part(nb, x - 1, y, list);
        let b = self.nb_part(nb, x, y - 1, list);
        let mut c = self.nb_part(nb, x + w, y - 1, list);
        if c.is_none() {
            c = self.nb_part(nb, x - 1, y - 1, list);
        }
        let (mut b, mut c) = (b, c);
        if b.is_none() && c.is_none() && a.is_some() {
            b = a;
            c = a;
        }
        let a = a.unwrap_or((-1, Mv::ZERO));
        let b = b.unwrap_or((-1, Mv::ZERO));
        let c = c.unwrap_or((-1, Mv::ZERO));
        match shape {
            Shape::Top16x8 if b.0 == rf => return b.1,
            Shape::Bottom16x8 if a.0 == rf => return a.1,
            Shape::Left8x16 if a.0 == rf => return a.1,
            Shape::Right8x16 if c.0 == rf => return c.1,
            _ => {}
        }
        let n = (a.0 == rf) as u32 + (b.0 == rf) as u32 + (c.0 == rf) as u32;
        if n == 1 {
            if a.0 == rf {
                return a.1;
            }
            if b.0 == rf {
                return b.1;
            }
            return c.1;
        }
        Mv { x: median(a.1.x, b.1.x, c.1.x), y: median(a.1.y, b.1.y, c.1.y) }
    }

    fn pskip_mv(&self) -> Mv {
        let cur = MbInfo::default();
        let nb = MvNb { cur: &cur, mask: 0 };
        let a = self.nb_part(nb, -1, 0, 0);
        let b = self.nb_part(nb, 0, -1, 0);
        match (a, b) {
            (None, _) | (_, None) => Mv::ZERO,
            (Some((0, m)), _) if m == Mv::ZERO => Mv::ZERO,
            (_, Some((0, m))) if m == Mv::ZERO => Mv::ZERO,
            _ => self.mvp(nb, PartGeom { x: 0, y: 0, w: 4, shape: Shape::Normal }, 0, 0),
        }
    }

    /// Whether a luma block at picture (x, y) of size w x h with `mv` stays within the padded reference.
    /// A field's vertical vectors are in field lines, so they are held to half the frame range.
    fn mv_ok(&self, x: usize, y: usize, w: usize, h: usize, mv: Mv) -> bool {
        let pw = (self.f.p.mbw * 16) as i32;
        let ph = self.pic_h() as i32;
        let m = LUMA_PAD as i32 - 20;
        let x0 = x as i32 + (mv.x as i32 >> 2);
        let y0 = y as i32 + (mv.y as i32 >> 2);
        let ylim = if self.field_mb() { 1000 } else { 2000 };
        mv.x.unsigned_abs() < 2000 && mv.y.unsigned_abs() < ylim && x0 >= -m && y0 >= -m && x0 + w as i32 <= pw + m && y0 + h as i32 <= ph + m
    }

    /// The vertical offset (in 1/8 chroma samples) a chroma vector gets in a field (a field picture or a field
    /// macroblock) predicted from a field of the other parity (8.4.1.4, Table 8-10): -2 from a bottom field into a
    /// top one, +2 the other way.
    fn chroma_dy(&self, r: &RefPic<P>) -> i32 {
        match (self.parity(), r.parity) {
            (Some(0), Some(1)) => -2,
            (Some(1), Some(0)) => 2,
            _ => 0,
        }
    }

    /// The CABAC context states rate-distortion optimised quantisation prices levels at (`None`: deadzone quantisation).
    fn rdoq_states(&self) -> Option<&crate::h264::encode::cabac::Contexts> {
        if !self.f.p.rdoq {
            return None;
        }
        self.cabac.as_ref().map(|c| &c.ctx)
    }

    /// Quantise a 4x4 luma block (raster) at QP' `qp`: rate-distortion optimised (see [`rdoq`]) when the preset does
    /// that, else with deadzone `dz`. Returns the number of non-zero levels.
    fn quant_luma4(&self, t: &mut [i32; 16], qp: u8, dz: Deadzone) -> u32 {
        match self.rdoq_states() {
            Some(states) => rdoq::quantise(
                t,
                &self.f.qt.mf4[(qp % 6) as usize],
                15 + u32::from(qp / 6),
                self.scan4(),
                0,
                rdoq::Kind::Luma4x4,
                self.field_mb(),
                states,
                self.f.cost_tab,
            ),
            None => quant4(t, self.f.qt, qp, dz, false),
        }
    }

    /// Quantise the AC coefficients of an Intra 16x16 luma 4x4 block (raster; the DC coefficient is left as it is) at
    /// QP' `qp`, like [`Self::quant_luma4`].
    fn quant_luma_ac4(&self, t: &mut [i32; 16], qp: u8, dz: Deadzone) -> u32 {
        match self.rdoq_states() {
            Some(states) => rdoq::quantise(
                t,
                &self.f.qt.mf4[(qp % 6) as usize],
                15 + u32::from(qp / 6),
                self.scan4(),
                1,
                rdoq::Kind::LumaAc,
                self.field_mb(),
                states,
                self.f.cost_tab,
            ),
            None => quant4(t, self.f.qt, qp, dz, true),
        }
    }

    /// [`Self::quant_luma4`] for an 8x8 block.
    fn quant_luma8(&self, t: &mut [i32; 64], qp: u8, dz: Deadzone) -> u32 {
        match self.rdoq_states() {
            Some(states) => rdoq::quantise(
                t,
                &self.f.qt.mf8[(qp % 6) as usize],
                22 + u32::from(qp / 6),
                self.scan8(),
                0,
                rdoq::Kind::Luma8x8,
                self.field_mb(),
                states,
                self.f.cost_tab,
            ),
            None => quant8(t, self.f.qt, qp, dz),
        }
    }

    /// Approximate bits of ref_idx `i` in a list of `n` active references (none with one).
    fn ref_bits(i: usize, n: usize) -> u32 {
        if n < 2 { 0 } else { i as u32 + 1 }
    }
}

/// The macroblock (`mx`, `my`) being analysed: quantiser, neighbour availability and edge samples, and source.
#[derive(Clone, Copy)]
struct MbCtx<'x, P> {
    mx: usize,
    my: usize,
    qp: u8,
    av: Avail,
    e: &'x MbEdges<P>,
    src: &'x Src<P>,
}

/// A motion-vector-predictor neighbour lookup for the current macroblock: its already decided partitions (`mask`
/// over the 4x4 blocks of `cur`) are visible.
#[derive(Clone, Copy)]
struct MvNb<'c> {
    cur: &'c MbInfo,
    mask: u16,
}

/// A partition for motion-vector prediction: 4x4-block origin (`x`, `y`), width `w` (in 4x4 units), and shape.
#[derive(Clone, Copy)]
struct PartGeom {
    x: i32,
    y: i32,
    w: i32,
    shape: Shape,
}

/// A luma block to motion-search at picture position (`x`, `y`) against `src` (row stride `sstride`).
#[derive(Clone, Copy)]
struct SearchBlock<'s, P> {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    src: &'s [P],
    sstride: usize,
}

/// Parameters of a sequential per-partition search of the current macroblock for one reference list.
#[derive(Clone, Copy)]
struct PartSearch {
    part: Part,
    list: usize,
    lam: u32,
    seed: Mv,
    /// Search only this reference index (the one the 16x16 search chose), not every reference of the list.
    only: Option<i8>,
}

/// The result of a per-partition search: the reference index, vector and predictor of each partition, and the
/// summed cost.
#[derive(Clone, Copy)]
struct PartResult {
    refs: [i8; 4],
    mvs: [Mv; 4],
    mvps: [Mv; 4],
    cost: u32,
}

/// Destination buffers (luma 16x16, chroma 8x8 each) of a motion-compensated prediction.
struct PredOut<'p, P> {
    y: &'p mut [P; 256],
    u: &'p mut [P; 64],
    v: &'p mut [P; 64],
}

struct Src<P> {
    y: [P; 256],
    u: [P; 64],
    v: [P; 64],
}
