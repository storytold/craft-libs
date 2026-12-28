//! Slice data decoding: macroblock parsing (CAVLC), motion vector derivation, and reconstruction.

use crate::h264::decode::cavlc;
use crate::h264::decode::deblock;
use crate::h264::decode::error::{Result, ensure, invalid};
use crate::h264::decode::inter::{McBlock, Weight};
use crate::h264::decode::intra::{self, Avail};
use crate::h264::decode::mbtypes::{
    CBP_ME, CBP_ME_NO_CHROMA, MbTypeInfo, Part, SubMbInfo, SubPart, b_mb_type, b_sub_mb_type, intra_mb_type, p_mb_type, p_sub_mb_type,
};
use crate::h264::decode::params::{Pps, Sps};
use crate::h264::decode::picture::{Frame, FrameRef, MbKind, MbState, Planes, RefPic};
use crate::h264::decode::pixel::{PicFormat, Pixel};
use crate::h264::decode::slice::{SliceHeader, SliceType};
use crate::h264::decode::tables::{BLK4_XY, QPC_TABLE, RASTER_TO_BLK4, ZIGZAG4, ZIGZAG8};
use crate::h264::decode::transform::{self, Dequant, LevelScale};
use craft_media::bitstream::BitReader;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Per-slice data kept with the picture (deblocking, motion field export).
#[derive(Clone, Debug, Default)]
pub struct SliceInfo {
    pub disable_deblocking_filter_idc: u32,
    pub alpha_offset: i32,
    pub beta_offset: i32,
    /// Unique ids of the pictures in RefPicList0/1.
    pub ref_ids: [Vec<u32>; 2],
}

/// The picture under construction: private reconstruction buffers plus the shared [`Frame`] that
/// finished (deblocked) macroblock rows are published into.
pub struct PicState<T> {
    pub planes: Planes<T>,
    pub mbs: Vec<MbState>,
    pub slices: Vec<SliceInfo>,
    pub mb_w: usize,
    pub mb_h: usize,
    pub poc: i32,
    pub decoded_mbs: usize,
    pub frame: FrameRef,
    /// Decoded macroblocks per MB row.
    row_count: Vec<u16>,
    /// Leading MB rows that are fully reconstructed / deblocked / published.
    rows_recon: usize,
    rows_deblocked: usize,
    rows_published: usize,
    /// Draft mode for a non-reference picture: rows are published without deblocking.
    pub skip_deblock: bool,
    /// Checked once per macroblock row: when set, slice decoding stops ([`Decoder::reset`]).
    ///
    /// [`Decoder::reset`]: crate::h264::decode::Decoder::reset
    pub cancel: Option<Arc<AtomicBool>>,
}

/// Whether `decoded + add` macroblocks fit in a picture of `total`.
fn mbs_fit(decoded: usize, add: usize, total: usize) -> bool {
    decoded.checked_add(add).is_some_and(|n| n <= total)
}

impl<T: Pixel> PicState<T> {
    pub fn new(frame: FrameRef) -> Self {
        let (mb_w, mb_h) = (frame.mb_w, frame.mb_h());
        PicState {
            planes: Planes::new(mb_w * 16, mb_h * 16, frame.fmt),
            mbs: vec![MbState::default(); mb_w * mb_h],
            slices: Vec::new(),
            mb_w,
            mb_h,
            poc: frame.poc,
            decoded_mbs: 0,
            frame,
            row_count: vec![0; mb_h],
            rows_recon: 0,
            rows_deblocked: 0,
            rows_published: 0,
            skip_deblock: false,
            cancel: None,
        }
    }

    /// Reuse the buffers of a finished picture of the same size and format for a new frame.
    pub fn reset(&mut self, frame: FrameRef) {
        debug_assert_eq!((self.mb_w, self.mb_h, self.planes.fmt), (frame.mb_w, frame.mb_h(), frame.fmt));
        // start_mb() re-initialises each macroblock before use; only availability must be reset
        for m in &mut self.mbs {
            m.slice_num = u32::MAX;
        }
        self.slices.clear();
        self.poc = frame.poc;
        self.decoded_mbs = 0;
        self.frame = frame;
        self.row_count.fill(0);
        self.rows_recon = 0;
        self.rows_deblocked = 0;
        self.rows_published = 0;
        self.skip_deblock = false;
    }

    /// Fail when decoding `n` more macroblocks would exceed the picture's own count: a conforming
    /// picture reconstructs each macroblock once, so overlapping slices (compact skip runs that
    /// repeat a whole picture of prediction work) are refused before the work is done.
    #[inline]
    pub fn reserve_mbs(&self, n: usize) -> Result<()> {
        ensure!(mbs_fit(self.decoded_mbs, n, self.mb_w * self.mb_h), "slice data overlaps macroblocks already decoded in this picture");
        Ok(())
    }

    /// Record a decoded macroblock and deblock / publish rows that became final. Fails when the
    /// picture was cancelled.
    #[inline]
    pub fn mb_done(&mut self, addr: usize) -> Result<()> {
        self.decoded_mbs += 1;
        let r = addr / self.mb_w;
        self.row_count[r] += 1;
        if self.row_count[r] as usize >= self.mb_w && r == self.rows_recon {
            return self.rows_done();
        }
        Ok(())
    }

    #[inline(never)]
    fn rows_done(&mut self) -> Result<()> {
        if self.cancelled() {
            return invalid("decoding cancelled");
        }
        while self.rows_recon < self.mb_h && self.row_count[self.rows_recon] as usize >= self.mb_w {
            self.rows_recon += 1;
        }
        self.flush_rows(false);
        Ok(())
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed))
    }

    /// Deblock and publish rows. With `finished`, everything remaining is processed (also rows with
    /// missing macroblocks, so that waiting readers never block forever).
    pub fn flush_rows(&mut self, finished: bool) {
        // Deblocking row r must wait until row r + 1 is reconstructed (its intra prediction reads the
        // unfiltered bottom line of row r); row r is final once row r + 1 is deblocked.
        let deblock_limit = if finished { self.mb_h } else { self.rows_recon.saturating_sub(1) };
        while self.rows_deblocked < deblock_limit {
            let r = self.rows_deblocked;
            if !self.skip_deblock {
                for addr in r * self.mb_w..(r + 1) * self.mb_w {
                    deblock::deblock_mb(self, addr, self.mb_w);
                }
            }
            self.rows_deblocked += 1;
        }
        let publish_limit = if finished { self.mb_h } else { self.rows_deblocked.saturating_sub(1) };
        while self.rows_published < publish_limit {
            let r = self.rows_published;
            let slices = &self.slices;
            let ids = |st: &MbState, l: usize, ri: i8| {
                slices.get(st.slice_num as usize).and_then(|s| s.ref_ids[l].get(ri as usize).copied()).unwrap_or(u32::MAX)
            };
            let row = Frame::make_row(&self.planes, r, &self.mbs, &ids);
            self.frame.publish(r, row);
            self.rows_published += 1;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WpMode {
    Default,
    Explicit,
    Implicit,
}

/// Prediction weight tables of a slice.
struct Weights {
    mode: WpMode,
    luma_denom: i32,
    chroma_denom: i32,
    /// [list][ref] -> (weight, offset) for luma and two chroma components.
    luma: [Vec<(i32, i32)>; 2],
    chroma: [Vec<[(i32, i32); 2]>; 2],
    /// Implicit weights (w0, w1) indexed by ref0 * n1 + ref1.
    implicit: Vec<(i32, i32)>,
    n1: usize,
}

/// Current macroblock syntax (prediction part).
#[derive(Clone, Copy, Default)]
pub(crate) struct MbCur {
    pub info: MbTypeInfo,
    pub sub: [SubMbInfo; 4],
    /// rem_intra_pred_mode per block, or -1 when prev_intra_pred_mode_flag was set.
    pub rem_mode: [i8; 16],
    pub cbp: u8,
    pub ref_idx: [[i8; 4]; 2],
    /// mvd per (partition * 4 + sub-partition).
    pub mvd: [[[i16; 2]; 16]; 2],
}

/// Coefficient scratch for one macroblock.
pub(crate) struct Scratch<T> {
    /// Luma (and Cb, Cr of 4:4:4): 16 4x4 blocks (raster block index * 16 + raster coefficient) or
    /// 4 8x8 blocks (b8 * 64 + raster), per component.
    pub coef: [[i32; 256]; 3],
    /// Chroma: [Cb, Cr][chroma4x4BlkIdx * 16 + raster coefficient] (4 blocks in 4:2:0, 8 in 4:2:2).
    pub coef_c: [[i32; 128]; 2],
    /// Blocks of `coef` with coefficients: raster 4x4 bits, or b8 bits in 8x8 mode.
    pub blk_nz: [u16; 3],
    /// Subset of `blk_nz` with a non-zero AC coefficient (the others take the DC-only transform).
    pub blk_ac: [u16; 3],
    /// Chroma blocks with coefficients (bit per chroma4x4BlkIdx).
    pub c_nz: [u8; 2],
    /// Subset of `c_nz` with a non-zero AC coefficient.
    pub c_ac: [u8; 2],
    pub pred: [[T; 256]; 2],
    /// Chroma predictions, stride MbWidthC (8x8 in 4:2:0, 8x16 in 4:2:2, 16x16 in 4:4:4).
    pub pred_c: [[[T; 256]; 2]; 2],
}

impl<T: Pixel> Scratch<T> {
    pub fn new() -> Box<Self> {
        Box::new(Scratch {
            coef: [[0; 256]; 3],
            coef_c: [[0; 128]; 2],
            blk_nz: [0; 3],
            blk_ac: [0; 3],
            c_nz: [0; 2],
            c_ac: [0; 2],
            pred: [[T::default(); 256]; 2],
            pred_c: [[[T::default(); 256]; 2]; 2],
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Nb {
    pub avail: bool,
    pub ref_idx: i8,
    pub mv: [i16; 2],
}

const NB_NA: Nb = Nb { avail: false, ref_idx: -1, mv: [0, 0] };

pub struct SliceDecoder<'a, T> {
    pub sh: &'a SliceHeader,
    pub pps: &'a Pps,
    pub sps: &'a Sps,
    pub pic: &'a mut PicState<T>,
    pub refs: &'a [Vec<RefPic>; 2],
    pub ls: &'a LevelScale,
    pub slice_num: u32,
    pub mb_w: usize,
    pub mb_h: usize,
    /// QPY of the current macroblock (QpBdOffsetY below 0 at bit depths above 8).
    pub qp: i32,
    pub chroma_qp_offset: [i32; 2],
    /// Sample layout of the picture.
    pub fmt: PicFormat,
    /// QpBdOffsetY and QpBdOffsetC (7-4, 7-6).
    qp_off: [i32; 2],
    /// 1 << (BitDepth − 1) and the largest sample value, luma and chroma.
    half: [i32; 2],
    max: [i32; 2],
    // current macroblock
    pub mb_addr: usize,
    pub mb_x: usize,
    pub mb_y: usize,
    /// Neighbouring macroblocks A (left), B (above), C (above right), D (above left) when available.
    pub nb: [Option<usize>; 4],
    pub mv_done: u16,
    pub cur: MbCur,
    pub s: Box<Scratch<T>>,
    weights: Weights,
    /// Temporal direct: DistScaleFactor per refIdxL0, and whether pic0 is long-term.
    tdirect: Vec<(i32, bool)>,
    /// CABAC: previous MB in decoding order had a non-zero mb_qp_delta.
    pub prev_qp_delta_nz: bool,
}

/// Interpolate a bw x bh luma block at (px, py) with motion vector `mv` from reference `f` into `y`,
/// and the corresponding chroma blocks into `c` (stride `cs`), 8.4.2.2. `fmt` is the current
/// picture's layout.
#[inline]
fn predict_block<T: Pixel>(
    f: &Frame,
    mv: [i16; 2],
    (px, py): (usize, usize),
    (bw, bh): (usize, usize),
    y: (&mut [T], usize),
    (c, cs): ([&mut [T]; 2], usize),
    fmt: PicFormat,
) {
    const LW: usize = 24;
    let mut win = [T::default(); LW * 21];
    let ix = px as i32 + (mv[0] as i32 >> 2);
    let iy = py as i32 + (mv[1] as i32 >> 2);
    // the luma interpolation process, which Cb and Cr of 4:4:4 use too
    let full = McBlock { fx: (mv[0] & 3) as u32, fy: (mv[1] & 3) as u32, bw, bh };
    f.full_res_window(0, (ix - 2, iy - 2), bw + 5, bh + 5, &mut win, LW);
    T::mc_luma_win(&win, LW, full, y.0, y.1, fmt.max_luma());
    if fmt.is_444() {
        // chroma_format_idc 3: Cb and Cr use the luma interpolation process (8.4.2.2)
        for (comp, out) in c.into_iter().enumerate() {
            f.full_res_window(comp + 1, (ix - 2, iy - 2), bw + 5, bh + 5, &mut win, LW);
            T::mc_luma_win(&win, LW, full, out, cs, fmt.max_chroma());
        }
        return;
    }
    let cx = (px / 2) as i32 + (mv[0] as i32 >> 3);
    let fx = (mv[0] & 7) as u32;
    let (cy, fy, cw, ch) = if fmt.is_422() {
        // chroma has the luma height: quarter sample vertical vectors (8-228, 8-230)
        (py as i32 + (mv[1] as i32 >> 2), ((mv[1] & 3) << 1) as u32, bw / 2, bh)
    } else {
        ((py / 2) as i32 + (mv[1] as i32 >> 3), (mv[1] & 7) as u32, bw / 2, bh / 2)
    };
    let blk = McBlock { fx, fy, bw: cw, bh: ch };
    for (comp, out) in c.into_iter().enumerate() {
        if fmt.is_422() {
            chroma_block::<T, { 16 * 17 }>(f, comp, (cx, cy), blk, out, cs);
        } else {
            chroma_block::<T, { 16 * 9 }>(f, comp, (cx, cy), blk, out, cs);
        }
    }
}

/// Interpolate chroma block `blk` of component `comp` at integer position `at` of reference `f`
/// into `out`, through a window of `N` samples (16 a line).
#[inline(always)]
fn chroma_block<T: Pixel, const N: usize>(f: &Frame, comp: usize, at: (i32, i32), blk: McBlock, out: &mut [T], os: usize) {
    let mut w = [T::default(); N];
    f.chroma_window(comp, at, blk.bw + 1, blk.bh + 1, &mut w, 16);
    T::mc_chroma_win(&w, 16, blk, out, os);
}

#[inline(always)]
fn median(a: i16, b: i16, c: i16) -> i16 {
    a.max(b).min(a.min(b).max(c))
}

impl<'a, T: Pixel> SliceDecoder<'a, T> {
    pub fn new(
        sh: &'a SliceHeader,
        pps: &'a Pps,
        sps: &'a Sps,
        pic: &'a mut PicState<T>,
        refs: &'a [Vec<RefPic>; 2],
        ls: &'a LevelScale,
    ) -> Result<Self> {
        let fmt = pic.planes.fmt;
        let slice_num = pic.slices.len() as u32;
        let chroma_qp_offset = [pps.chroma_qp_index_offset, pps.second_chroma_qp_index_offset];
        pic.slices.push(SliceInfo {
            disable_deblocking_filter_idc: sh.disable_deblocking_filter_idc,
            alpha_offset: sh.slice_alpha_c0_offset_div2 * 2,
            beta_offset: sh.slice_beta_offset_div2 * 2,
            ref_ids: [refs[0].iter().map(|r| r.id()).collect(), refs[1].iter().map(|r| r.id()).collect()],
        });
        let weights = Self::build_weights(sh, pps, refs, pic.poc, fmt);
        let mut tdirect = Vec::new();
        if sh.slice_type == SliceType::B && !sh.direct_spatial_mv_pred && !refs[1].is_empty() {
            let poc1 = refs[1][0].poc();
            for r0 in refs[0].iter() {
                let tb = (pic.poc - r0.poc()).clamp(-128, 127);
                let td = (poc1 - r0.poc()).clamp(-128, 127);
                if td == 0 || r0.long_term {
                    tdirect.push((256, true));
                } else {
                    let tx = (16384 + (td / 2).abs()) / td;
                    tdirect.push((((tb * tx + 32) >> 6).clamp(-1024, 1023), false));
                }
            }
        }
        let (mb_w, mb_h) = (pic.mb_w, pic.mb_h);
        Ok(SliceDecoder {
            sh,
            pps,
            sps,
            pic,
            refs,
            ls,
            slice_num,
            mb_w,
            mb_h,
            qp: sh.qp(pps),
            chroma_qp_offset,
            fmt,
            qp_off: [6 * (i32::from(fmt.bit_depth_luma) - 8), 6 * (i32::from(fmt.bit_depth_chroma) - 8)],
            half: [1 << (fmt.bit_depth_luma - 1), 1 << (fmt.bit_depth_chroma - 1)],
            max: [fmt.max_luma(), fmt.max_chroma()],
            mb_addr: 0,
            mb_x: 0,
            mb_y: 0,
            nb: [None; 4],
            mv_done: 0,
            cur: MbCur::default(),
            s: Scratch::new(),
            weights,
            tdirect,
            prev_qp_delta_nz: false,
        })
    }

    /// The explicit offsets are scaled to the bit depth (o = offset * (1 << (BitDepth − 8)), 8-294).
    fn build_weights(sh: &SliceHeader, pps: &Pps, refs: &[Vec<RefPic>; 2], cur_poc: i32, fmt: PicFormat) -> Weights {
        let mut w = Weights {
            mode: WpMode::Default,
            luma_denom: 0,
            chroma_denom: 0,
            luma: [Vec::new(), Vec::new()],
            chroma: [Vec::new(), Vec::new()],
            implicit: Vec::new(),
            n1: refs[1].len(),
        };
        let explicit = (pps.weighted_pred && sh.slice_type.is_p()) || (pps.weighted_bipred_idc == 1 && sh.slice_type.is_b());
        if explicit {
            if let Some(t) = &sh.pred_weight_table {
                w.mode = WpMode::Explicit;
                w.luma_denom = t.luma_log2_denom as i32;
                w.chroma_denom = t.chroma_log2_denom as i32;
                let (sy, sc) = (u32::from(fmt.bit_depth_luma) - 8, u32::from(fmt.bit_depth_chroma) - 8);
                for (l, entries) in [&t.l0, &t.l1].into_iter().enumerate() {
                    w.luma[l] = entries.iter().map(|e| (e.luma_weight, e.luma_offset << sy)).collect();
                    w.chroma[l] = entries
                        .iter()
                        .map(|e| [(e.chroma_weight[0], e.chroma_offset[0] << sc), (e.chroma_weight[1], e.chroma_offset[1] << sc)])
                        .collect();
                }
            }
        } else if pps.weighted_bipred_idc == 2 && sh.slice_type.is_b() {
            w.mode = WpMode::Implicit;
            for r0 in refs[0].iter() {
                for r1 in refs[1].iter() {
                    let tb = (cur_poc - r0.poc()).clamp(-128, 127);
                    let td = (r1.poc() - r0.poc()).clamp(-128, 127);
                    let pair = if td == 0 || r0.long_term || r1.long_term {
                        (32, 32)
                    } else {
                        let tx = (16384 + (td / 2).abs()) / td;
                        let dsf = ((tb * tx + 32) >> 6).clamp(-1024, 1023);
                        if (dsf >> 2) < -64 || (dsf >> 2) > 128 { (32, 32) } else { (64 - (dsf >> 2), dsf >> 2) }
                    };
                    w.implicit.push(pair);
                }
            }
        }
        w
    }

    // ------------------------------------------------------------------------------------------
    // Neighbour helpers
    // ------------------------------------------------------------------------------------------

    /// Set up the current macroblock address and neighbour availability.
    pub fn start_mb(&mut self, addr: usize) {
        self.mb_addr = addr;
        self.mb_x = addr % self.mb_w;
        self.mb_y = addr / self.mb_w;
        let sn = self.slice_num;
        let mbs = &self.pic.mbs;
        let w = self.mb_w;
        let (x, y) = (self.mb_x, self.mb_y);
        let ok = |a: usize| if mbs[a].slice_num == sn { Some(a) } else { None };
        self.nb = [
            if x > 0 { ok(addr - 1) } else { None },
            if y > 0 { ok(addr - w) } else { None },
            if y > 0 && x + 1 < w { ok(addr - w + 1) } else { None },
            if y > 0 && x > 0 { ok(addr - w - 1) } else { None },
        ];
        self.mv_done = 0;
        self.pic.mbs[addr] = MbState { slice_num: sn, ..MbState::default() };
    }

    #[inline]
    pub fn mb(&self) -> &MbState {
        &self.pic.mbs[self.mb_addr]
    }
    #[inline]
    pub fn mb_mut(&mut self) -> &mut MbState {
        &mut self.pic.mbs[self.mb_addr]
    }

    /// Neighbour MB usable for intra prediction (constrained_intra_pred aware).
    fn intra_nb(&self, n: usize) -> bool {
        match self.nb[n] {
            None => false,
            Some(a) => !self.pps.constrained_intra_pred || self.pic.mbs[a].kind.is_intra(),
        }
    }

    /// QPC of component `c` for luma QPY `qp` (8.5.8, Table 8-15): qPI below 30 (also below 0 at
    /// bit depths above 8) is QPC itself.
    fn chroma_qp(&self, qp: i32, c: usize) -> i32 {
        let qpi = (qp + self.chroma_qp_offset[c]).clamp(-self.qp_off[1], 51);
        if qpi < 0 { qpi } else { QPC_TABLE[qpi as usize] as i32 }
    }

    /// nC for a 4x4 block (raster index) of luma, or of Cb / Cr in 4:4:4 - 9.2.1.
    fn nc_block4(&self, comp: usize, raster: usize) -> i32 {
        let (bx, by) = (raster & 3, raster >> 2);
        let cur = self.mb().nnz(comp);
        let a = if bx > 0 { Some(cur[raster - 1]) } else { self.nb[0].map(|m| self.pic.mbs[m].nnz(comp)[by * 4 + 3]) };
        let b = if by > 0 { Some(cur[raster - 4]) } else { self.nb[1].map(|m| self.pic.mbs[m].nnz(comp)[12 + bx]) };
        match (a, b) {
            (Some(a), Some(b)) => (a as i32 + b as i32 + 1) >> 1,
            (Some(a), None) => a as i32,
            (None, Some(b)) => b as i32,
            _ => 0,
        }
    }

    /// nC for chroma AC block `raster` (2 blocks a row, 2 rows in 4:2:0 and 4 in 4:2:2) of
    /// component `c` - 9.2.1.
    fn nc_chroma(&self, c: usize, raster: usize) -> i32 {
        let (bx, by) = (raster & 1, raster >> 1);
        let cur = self.mb();
        let last_row = self.chroma_blocks() - 2;
        let a = if bx > 0 { Some(cur.nnz_c[c][raster - 1]) } else { self.nb[0].map(|m| self.pic.mbs[m].nnz_c[c][by * 2 + 1]) };
        let b = if by > 0 { Some(cur.nnz_c[c][raster - 2]) } else { self.nb[1].map(|m| self.pic.mbs[m].nnz_c[c][last_row + bx]) };
        match (a, b) {
            (Some(a), Some(b)) => (a as i32 + b as i32 + 1) >> 1,
            (Some(a), None) => a as i32,
            (None, Some(b)) => b as i32,
            _ => 0,
        }
    }

    /// Motion data of the neighbouring 4x4 block at (x, y) (4x4 units, relative to the current MB).
    pub(crate) fn nb_motion(&self, list: usize, x: i32, y: i32) -> Nb {
        let (mb, bx, by) = if x < 0 {
            if y < 0 {
                (self.nb[3], 3, 3)
            } else if y > 3 {
                (None, 0, 0)
            } else {
                (self.nb[0], 3, y as usize)
            }
        } else if x > 3 {
            if y < 0 { (self.nb[2], 0, 3) } else { (None, 0, 0) }
        } else if y < 0 {
            (self.nb[1], x as usize, 3)
        } else {
            let r = (y * 4 + x) as usize;
            if self.mv_done & (1 << r) == 0 {
                return NB_NA;
            }
            (Some(self.mb_addr), x as usize, y as usize)
        };
        let Some(m) = mb else { return NB_NA };
        let st = &self.pic.mbs[m];
        let b8 = (by >> 1) * 2 + (bx >> 1);
        let r = st.ref_idx[list][b8];
        if r < 0 {
            return Nb { avail: true, ref_idx: -1, mv: [0, 0] };
        }
        Nb { avail: true, ref_idx: r, mv: st.mv[list][by * 4 + bx] }
    }

    /// Returns (A, B, C) neighbour motion for a partition at (x, y) of width w (4x4 units), with C
    /// replaced by D when unavailable.
    fn nb_abc(&self, list: usize, x: usize, y: usize, w: usize) -> (Nb, Nb, Nb) {
        let (x, y, w) = (x as i32, y as i32, w as i32);
        let a = self.nb_motion(list, x - 1, y);
        let b = self.nb_motion(list, x, y - 1);
        let mut c = self.nb_motion(list, x + w, y - 1);
        if !c.avail {
            c = self.nb_motion(list, x - 1, y - 1);
        }
        (a, b, c)
    }

    /// Luma motion vector prediction (8.4.1.3). `shape`: 1 = 16x8, 2 = 8x16, 0 = other.
    fn mvp(&self, list: usize, (x, y): (usize, usize), w: usize, ref_idx: i8, shape: u8, part: usize) -> [i16; 2] {
        let (a, b, c) = self.nb_abc(list, x, y, w);
        if shape == 1 {
            if part == 0 && b.ref_idx == ref_idx {
                return b.mv;
            }
            if part == 1 && a.ref_idx == ref_idx {
                return a.mv;
            }
        } else if shape == 2 {
            if part == 0 && a.ref_idx == ref_idx {
                return a.mv;
            }
            if part == 1 && c.ref_idx == ref_idx {
                return c.mv;
            }
        }
        Self::median_pred(a, b, c, ref_idx)
    }

    fn median_pred(a: Nb, mut b: Nb, mut c: Nb, ref_idx: i8) -> [i16; 2] {
        if !b.avail && !c.avail && a.avail {
            b = a;
            c = a;
        }
        let ma = a.ref_idx == ref_idx;
        let mb = b.ref_idx == ref_idx;
        let mc = c.ref_idx == ref_idx;
        match (ma, mb, mc) {
            (true, false, false) => a.mv,
            (false, true, false) => b.mv,
            (false, false, true) => c.mv,
            _ => [median(a.mv[0], b.mv[0], c.mv[0]), median(a.mv[1], b.mv[1], c.mv[1])],
        }
    }

    /// Store motion for a rectangle (4x4 units) of the current MB and mark it decoded.
    fn set_motion(&mut self, x: usize, y: usize, w: usize, h: usize, refs: [i8; 2], mvs: [[i16; 2]; 2]) {
        let st = &mut self.pic.mbs[self.mb_addr];
        for yy in y..y + h {
            for xx in x..x + w {
                let r = yy * 4 + xx;
                for l in 0..2 {
                    st.mv[l][r] = if refs[l] >= 0 { mvs[l] } else { [0, 0] };
                }
                self.mv_done |= 1 << r;
            }
        }
        for l in 0..2 {
            // ref_idx is per 8x8; rectangles never straddle 8x8 blocks with different refs
            for yy in (y..y + h).step_by(1) {
                for xx in x..x + w {
                    st.ref_idx[l][(yy >> 1) * 2 + (xx >> 1)] = refs[l];
                }
            }
        }
    }

    // ------------------------------------------------------------------------------------------
    // Direct prediction (8.4.1.2)
    // ------------------------------------------------------------------------------------------

    /// Co-located (mvCol, refIdxCol, referenced picture id) for 4x4 block `raster` of the current MB.
    fn colocated(&self, raster: usize) -> ([i16; 2], i8, u32) {
        let Some(col) = self.refs[1].first() else { return ([0, 0], -1, u32::MAX) };
        let raster = if self.sps.direct_8x8_inference {
            let (bx, by) = (raster & 3, raster >> 2);
            (if by >= 2 { 12 } else { 0 }) + if bx >= 2 { 3 } else { 0 }
        } else {
            raster
        };
        if col.frame.mb_w != self.mb_w || self.mb_y >= col.frame.mb_h() {
            return ([0, 0], -1, u32::MAX);
        }
        let m = col.frame.row(self.mb_y);
        let mb = self.mb_x;
        if m.intra[mb] {
            return ([0, 0], -1, u32::MAX);
        }
        let b8 = mb * 4 + (raster >> 3) * 2 + ((raster & 3) >> 1);
        let l = if m.ref_idx[0][b8] >= 0 { 0 } else { 1 };
        (m.mv[l][mb * 16 + raster], m.ref_idx[l][b8], m.ref_id[l][b8])
    }

    /// Spatial direct: MB-level reference indices, predicted mvs and directZeroPrediction (8.4.1.2.2).
    fn spatial_direct_base(&self) -> ([i8; 2], [[i16; 2]; 2], bool) {
        let mut refs = [-1i8; 2];
        let mut nbs = [(NB_NA, NB_NA, NB_NA); 2];
        let min_pos = |x: i8, y: i8| if x >= 0 && y >= 0 { x.min(y) } else { x.max(y) };
        for (l, nb) in nbs.iter_mut().enumerate() {
            *nb = self.nb_abc(l, 0, 0, 4);
            refs[l] = min_pos(nb.0.ref_idx, min_pos(nb.1.ref_idx, nb.2.ref_idx));
        }
        let mut mvs = [[0i16; 2]; 2];
        if refs[0] < 0 && refs[1] < 0 {
            return ([0, 0], mvs, true);
        }
        for l in 0..2 {
            if refs[l] >= 0 {
                let (a, b, c) = nbs[l];
                mvs[l] = Self::median_pred(a, b, c, refs[l]);
            }
        }
        (refs, mvs, false)
    }

    /// Temporal direct mvs (8.4.1.2.3) from the co-located mv and `DistScaleFactor` (clamped
    /// to ±1024 in `SliceDecoder`): mvL0 = clip_mv((mvCol · dsf + 128) >> 8), mvL1 =
    /// clip_mv(mvL0 − mvCol), both clipped to the spec's motion-vector range −2^15..2^15−1.
    /// The i32 maths cannot overflow; a truncating `as i16` used to wrap mvL0 past the range,
    /// after which the mvL1 subtraction overflowed a debug build. mvL1 is scaled from the
    /// unclamped mvL0 with only the results clipped: dsf 512, mvCol 32767 keeps mvL1 at 32767.
    fn temporal_direct_mvs(dsf: i32, mv_col: [i16; 2]) -> ([i16; 2], [i16; 2]) {
        let clamp = |v: i32| v.clamp(-(1 << 15), (1 << 15) - 1) as i16;
        let m0 = mv_col.map(|c| (dsf * i32::from(c) + 128) >> 8);
        (m0.map(clamp), [clamp(m0[0] - i32::from(mv_col[0])), clamp(m0[1] - i32::from(mv_col[1]))])
    }

    /// Derive direct-mode motion for the 8x8 blocks in `b8_mask` of the current MB.
    fn derive_direct(&mut self, b8_mask: u8) -> Result<()> {
        let spatial = self.sh.direct_spatial_mv_pred;
        let (base_refs, base_mvs, direct_zero) = if spatial { self.spatial_direct_base() } else { ([0, 0], [[0, 0]; 2], false) };
        let col_short_term = self.refs[1].first().map(|r| !r.long_term).unwrap_or(false);
        for b8 in 0..4 {
            if b8_mask & (1 << b8) == 0 {
                continue;
            }
            let (x8, y8) = ((b8 & 1) * 2, (b8 >> 1) * 2);
            let unit = if self.sps.direct_8x8_inference { 2 } else { 1 };
            for sub in (0..4).filter(|s| unit == 1 || *s == 0) {
                let (x, y) = (x8 + (sub & 1), y8 + (sub >> 1));
                let raster = y * 4 + x;
                let (mv_col, ref_col, id_col) = self.colocated(raster);
                let (refs, mvs) = if spatial {
                    let col_zero = col_short_term && ref_col == 0 && (-1..=1).contains(&mv_col[0]) && (-1..=1).contains(&mv_col[1]);
                    let mut mvs = base_mvs;
                    for l in 0..2 {
                        if direct_zero || base_refs[l] < 0 || (base_refs[l] == 0 && col_zero) {
                            mvs[l] = [0, 0];
                        }
                    }
                    (base_refs, mvs)
                } else {
                    let ref0 = if ref_col < 0 {
                        0
                    } else {
                        match self.refs[0].iter().position(|r| r.id() == id_col) {
                            Some(i) => i as i8,
                            None => 0,
                        }
                    };
                    let (dsf, ltr) = self.tdirect.get(ref0 as usize).copied().unwrap_or((256, true));
                    let (mv0, mv1) = if ltr { (mv_col, [0, 0]) } else { Self::temporal_direct_mvs(dsf, mv_col) };
                    ([ref0, 0], [mv0, mv1])
                };
                self.set_motion(x, y, unit, unit, refs, mvs);
            }
        }
        let st = &mut self.pic.mbs[self.mb_addr];
        st.direct8x8 |= b8_mask;
        Ok(())
    }

    // ------------------------------------------------------------------------------------------
    // Motion vector derivation for a parsed inter macroblock
    // ------------------------------------------------------------------------------------------

    /// P_Skip motion (8.4.1.1).
    pub fn derive_p_skip(&mut self) {
        let a = self.nb_motion(0, -1, 0);
        let b = self.nb_motion(0, 0, -1);
        let mv = if self.nb[0].is_none() || self.nb[1].is_none() || (a.ref_idx == 0 && a.mv == [0, 0]) || (b.ref_idx == 0 && b.mv == [0, 0]) {
            [0, 0]
        } else {
            self.mvp(0, (0, 0), 4, 0, 0, 0)
        };
        self.set_motion(0, 0, 4, 4, [0, -1], [mv, [0, 0]]);
    }

    /// Derive mvs of the current (non-skip) inter MB from `self.cur` (ref_idx, mvd).
    pub fn derive_inter_motion(&mut self) -> Result<()> {
        let info = self.cur.info;
        if info.kind == MbKind::BDirect16x16 || info.kind == MbKind::BSkip {
            return self.derive_direct(0xf);
        }
        let n = [self.refs[0].len(), self.refs[1].len()];
        if info.part != Part::P8x8 {
            let shape = match info.part {
                Part::P16x8 => 1,
                Part::P8x16 => 2,
                _ => 0,
            };
            for p in 0..info.part.num_parts() {
                let (x, y, w, h) = info.part.rect(p);
                let mut refs = [-1i8; 2];
                let mut mvs = [[0i16; 2]; 2];
                for l in 0..2 {
                    if info.pred[p] & (1 << l) != 0 {
                        let r = self.cur.ref_idx[l][p];
                        ensure!((r as usize) < n[l], "ref_idx {r} out of range (list {l}, size {})", n[l]);
                        let mvp = self.mvp(l, (x, y), w, r, shape, p);
                        let d = self.cur.mvd[l][p * 4];
                        refs[l] = r;
                        mvs[l] = [mvp[0].wrapping_add(d[0]), mvp[1].wrapping_add(d[1])];
                    }
                }
                self.set_motion(x, y, w, h, refs, mvs);
            }
            return Ok(());
        }
        for p in 0..4 {
            let sub = self.cur.sub[p];
            let (x8, y8) = ((p & 1) * 2, (p >> 1) * 2);
            if sub.direct {
                self.derive_direct(1 << p)?;
                continue;
            }
            let mut refs = [-1i8; 2];
            for (l, r) in refs.iter_mut().enumerate() {
                if sub.pred & (1 << l) != 0 {
                    let v = self.cur.ref_idx[l][p];
                    ensure!((v as usize) < n[l], "ref_idx {v} out of range (list {l}, size {})", n[l]);
                    *r = v;
                }
            }
            for j in 0..sub.shape.num_parts() {
                let (sx, sy, w, h) = sub.shape.rect(j);
                let (x, y) = (x8 + sx, y8 + sy);
                let mut mvs = [[0i16; 2]; 2];
                for l in 0..2 {
                    if refs[l] >= 0 {
                        let mvp = self.mvp(l, (x, y), w, refs[l], 0, 0);
                        let d = self.cur.mvd[l][p * 4 + j];
                        mvs[l] = [mvp[0].wrapping_add(d[0]), mvp[1].wrapping_add(d[1])];
                    }
                }
                self.set_motion(x, y, w, h, refs, mvs);
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------------------------------
    // Inter prediction
    // ------------------------------------------------------------------------------------------

    fn weight_for(&self, refs: [i8; 2], comp: usize) -> Weight {
        let w = &self.weights;
        match w.mode {
            WpMode::Default => Weight::Default,
            WpMode::Implicit => {
                if refs[0] >= 0 && refs[1] >= 0 {
                    let (w0, w1) = w.implicit[refs[0] as usize * w.n1 + refs[1] as usize];
                    Weight::Weighted { log_wd: 5, w0, w1, o0: 0, o1: 0 }
                } else {
                    Weight::Default
                }
            }
            WpMode::Explicit => {
                let get = |l: usize| -> (i32, i32) {
                    if refs[l] < 0 {
                        return (0, 0);
                    }
                    let r = refs[l] as usize;
                    if comp == 0 {
                        w.luma[l].get(r).copied().unwrap_or((1 << w.luma_denom, 0))
                    } else {
                        w.chroma[l].get(r).map(|c| c[comp - 1]).unwrap_or((1 << w.chroma_denom, 0))
                    }
                };
                let (w0, o0) = get(0);
                let (w1, o1) = get(1);
                let log_wd = if comp == 0 { w.luma_denom } else { w.chroma_denom };
                Weight::Weighted { log_wd, w0, w1, o0, o1 }
            }
        }
    }

    /// Motion-compensated prediction of a rectangle (4x4 units) written into the picture.
    fn mc_rect(&mut self, x4: usize, y4: usize, w4: usize, h4: usize) {
        let st = &self.pic.mbs[self.mb_addr];
        let r = y4 * 4 + x4;
        let b8 = (y4 >> 1) * 2 + (x4 >> 1);
        let refs = [st.ref_idx[0][b8], st.ref_idx[1][b8]];
        let mvs = [st.mv[0][r], st.mv[1][r]];
        let (bw, bh) = (w4 * 4, h4 * 4);
        let wts = [self.weight_for(refs, 0), self.weight_for(refs, 1), self.weight_for(refs, 2)];
        let px = self.mb_x * 16 + x4 * 4;
        let py = self.mb_y * 16 + y4 * 4;
        let use0 = refs[0] >= 0 && self.refs[0].get(refs[0] as usize).is_some();
        let use1 = refs[1] >= 0 && self.refs[1].get(refs[1] as usize).is_some();
        let ys = self.pic.planes.width;
        let cs = self.pic.planes.cwidth;
        let fmt = self.fmt;
        let (sx, sy) = fmt.chroma.shifts();
        let (cx, cy, cbw, cbh, cps) = (px >> sx, py >> sy, bw >> sx, bh >> sy, fmt.mbwc());
        if use0 != use1 && wts.iter().all(|w| *w == Weight::Default) {
            // single-list unweighted prediction: interpolate straight into the picture
            let l = if use0 { 0 } else { 1 };
            let f = &self.refs[l][refs[l] as usize].frame;
            let planes = &mut self.pic.planes;
            predict_block(
                f,
                mvs[l],
                (px, py),
                (bw, bh),
                (&mut planes.y[py * ys + px..], ys),
                ([&mut planes.cb[cy * cs + cx..], &mut planes.cr[cy * cs + cx..]], cs),
                fmt,
            );
            return;
        }
        let s = &mut *self.s;
        for l in 0..2 {
            if refs[l] < 0 {
                continue;
            }
            let Some(rp) = self.refs[l].get(refs[l] as usize) else { continue };
            let [pc0, pc1] = &mut s.pred_c[l];
            predict_block(&rp.frame, mvs[l], (px, py), (bw, bh), (&mut s.pred[l][..], 16), ([&mut pc0[..], &mut pc1[..]], cps), fmt);
        }
        T::weighted_store(
            (&mut self.pic.planes.y[py * ys + px..], ys),
            if use0 { Some(&s.pred[0][..]) } else { None },
            if use1 { Some(&s.pred[1][..]) } else { None },
            16,
            (bw, bh),
            wts[0],
            self.max[0],
        );
        for c in 0..2 {
            let wc = wts[c + 1];
            let a = if use0 { Some(&s.pred_c[0][c][..]) } else { None };
            let b = if use1 { Some(&s.pred_c[1][c][..]) } else { None };
            let plane = if c == 0 { &mut self.pic.planes.cb } else { &mut self.pic.planes.cr };
            T::weighted_store((&mut plane[cy * cs + cx..], cs), a, b, cps, (cbw, cbh), wc, self.max[1]);
        }
    }

    /// All 16 blocks of the current MB share references and motion vectors.
    fn uniform_motion(&self) -> bool {
        let st = self.mb();
        (0..2).all(|l| {
            let r = st.ref_idx[l];
            r[1] == r[0] && r[2] == r[0] && r[3] == r[0] && st.mv[l].iter().all(|m| *m == st.mv[l][0])
        })
    }

    /// Inter prediction for the whole current MB, using the stored motion.
    pub fn predict_inter(&mut self) {
        let info = self.cur.info;
        let direct_unit = if self.sps.direct_8x8_inference { 2 } else { 1 };
        match info.kind {
            MbKind::PSkip => self.mc_rect(0, 0, 4, 4),
            MbKind::BSkip | MbKind::BDirect16x16 if self.uniform_motion() => self.mc_rect(0, 0, 4, 4),
            MbKind::BSkip | MbKind::BDirect16x16 => {
                for y in (0..4).step_by(direct_unit) {
                    for x in (0..4).step_by(direct_unit) {
                        self.mc_rect(x, y, direct_unit, direct_unit);
                    }
                }
            }
            _ => {
                if info.part != Part::P8x8 {
                    for p in 0..info.part.num_parts() {
                        let (x, y, w, h) = info.part.rect(p);
                        self.mc_rect(x, y, w, h);
                    }
                } else {
                    for p in 0..4 {
                        let sub = self.cur.sub[p];
                        let (x8, y8) = ((p & 1) * 2, (p >> 1) * 2);
                        if sub.direct {
                            for y in (0..2).step_by(direct_unit) {
                                for x in (0..2).step_by(direct_unit) {
                                    self.mc_rect(x8 + x, y8 + y, direct_unit, direct_unit);
                                }
                            }
                        } else {
                            for j in 0..sub.shape.num_parts() {
                                let (sx, sy, w, h) = sub.shape.rect(j);
                                self.mc_rect(x8 + sx, y8 + sy, w, h);
                            }
                        }
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------------------------------
    // Intra prediction mode derivation (8.3.1.1 / 8.3.2.1)
    // ------------------------------------------------------------------------------------------

    fn intra_mode_nb(&self, n: usize, bx: usize, by: usize) -> Option<u8> {
        // returns Some(mode) or None if dcPredModePredictedFlag must be set
        let m = self.nb[n]?;
        let st = &self.pic.mbs[m];
        if self.pps.constrained_intra_pred && !st.kind.is_intra() {
            return None;
        }
        Some(match st.kind {
            MbKind::I4x4 | MbKind::I8x8 => st.intra_modes[by * 4 + bx],
            _ => 2,
        })
    }

    /// Resolve Intra4x4PredMode / Intra8x8PredMode for the current MB from `self.cur.rem_mode`.
    pub fn derive_intra_modes(&mut self, is8x8: bool) {
        let step = if is8x8 { 2 } else { 1 };
        let nblk = if is8x8 { 4 } else { 16 };
        for i in 0..nblk {
            let (bx, by) = if is8x8 {
                ((i & 1) * 2, (i >> 1) * 2)
            } else {
                let (x, y) = BLK4_XY[i];
                (x as usize, y as usize)
            };
            let a = if bx > 0 { Some(self.mb().intra_modes[by * 4 + bx - 1]) } else { self.intra_mode_nb(0, 3, by) };
            let b = if by > 0 { Some(self.mb().intra_modes[(by - 1) * 4 + bx]) } else { self.intra_mode_nb(1, bx, 3) };
            let pred = match (a, b) {
                (Some(a), Some(b)) => a.min(b),
                _ => 2,
            };
            let rem = self.cur.rem_mode[i];
            let mode = if rem < 0 {
                pred
            } else if (rem as u8) < pred {
                rem as u8
            } else {
                rem as u8 + 1
            };
            let st = self.mb_mut();
            for yy in by..by + step {
                for xx in bx..bx + step {
                    st.intra_modes[yy * 4 + xx] = mode;
                }
            }
        }
    }

    // ------------------------------------------------------------------------------------------
    // Reconstruction
    // ------------------------------------------------------------------------------------------

    /// Add the residual of 4x4 block `raster` of luma, or of Cb / Cr in 4:4:4.
    fn add_block4(&mut self, comp: usize, raster: usize) {
        if self.s.blk_nz[comp] & (1 << raster) == 0 {
            return;
        }
        let max = self.max[usize::from(comp > 0)];
        let (plane, stride) = self.pic.planes.plane_mut(comp);
        let px = self.mb_x * 16 + (raster & 3) * 4;
        let py = self.mb_y * 16 + (raster >> 2) * 4;
        let Some(blk) = self.s.coef[comp].get_mut(raster * 16..).and_then(<[i32]>::first_chunk_mut::<16>) else {
            return;
        };
        let dst = &mut plane[py * stride + px..];
        if self.s.blk_ac[comp] & (1 << raster) == 0 {
            transform::idct_dc_add::<T, 4>(blk[0], dst, stride, max);
            blk[0] = 0;
        } else {
            transform::idct4_add(blk, dst, stride, max);
            blk.fill(0);
        }
    }

    /// `add_block4` for 8x8 block `b8`.
    fn add_block8(&mut self, comp: usize, b8: usize) {
        if self.s.blk_nz[comp] & (1 << b8) == 0 {
            return;
        }
        let max = self.max[usize::from(comp > 0)];
        let (plane, stride) = self.pic.planes.plane_mut(comp);
        let px = self.mb_x * 16 + (b8 & 1) * 8;
        let py = self.mb_y * 16 + (b8 >> 1) * 8;
        let Some(blk) = self.s.coef[comp].get_mut(b8 * 64..).and_then(<[i32]>::first_chunk_mut::<64>) else {
            return;
        };
        let dst = &mut plane[py * stride + px..];
        if self.s.blk_ac[comp] & (1 << b8) == 0 {
            transform::idct_dc_add::<T, 8>(blk[0], dst, stride, max);
            blk[0] = 0;
        } else {
            transform::idct8_add(blk, dst, stride, max);
            blk.fill(0);
        }
    }

    /// Number of 4x4 chroma blocks per component (4 * NumC8x8).
    #[inline]
    fn chroma_blocks(&self) -> usize {
        if self.fmt.is_422() { 8 } else { 4 }
    }

    fn add_chroma(&mut self) {
        let stride = self.pic.planes.cwidth;
        let cy0 = self.mb_y * self.fmt.mbhc();
        for c in 0..2 {
            if self.s.c_nz[c] == 0 {
                continue;
            }
            for b in 0..self.chroma_blocks() {
                if self.s.c_nz[c] & (1 << b) == 0 {
                    continue;
                }
                let px = self.mb_x * 8 + (b & 1) * 4;
                let py = cy0 + (b >> 1) * 4;
                let Some(blk) = self.s.coef_c[c].get_mut(b * 16..).and_then(<[i32]>::first_chunk_mut::<16>) else {
                    continue;
                };
                let plane = if c == 0 { &mut self.pic.planes.cb } else { &mut self.pic.planes.cr };
                let dst = &mut plane[py * stride + px..];
                if self.s.c_ac[c] & (1 << b) == 0 {
                    transform::idct_dc_add::<T, 4>(blk[0], dst, stride, self.max[1]);
                    blk[0] = 0;
                } else {
                    transform::idct4_add(blk, dst, stride, self.max[1]);
                    blk.fill(0);
                }
            }
            self.s.c_nz[c] = 0;
            self.s.c_ac[c] = 0;
        }
    }

    fn luma_avail4(&self, bx: usize, by: usize) -> Avail {
        let a = self.intra_nb(0);
        let b = self.intra_nb(1);
        let c = self.intra_nb(2);
        let d = self.intra_nb(3);
        let left = if bx > 0 { true } else { a };
        let top = if by > 0 { true } else { b };
        let top_left = match (bx > 0, by > 0) {
            (true, true) => true,
            (false, true) => a,
            (true, false) => b,
            (false, false) => d,
        };
        let top_right = if by == 0 {
            if bx < 3 { b } else { c }
        } else if bx == 3 {
            false
        } else {
            RASTER_TO_BLK4[(by - 1) * 4 + bx + 1] < RASTER_TO_BLK4[by * 4 + bx]
        };
        Avail { left, top, top_left, top_right }
    }

    /// Intra prediction and residual of luma, or of Cb / Cr in 4:4:4, which are predicted like
    /// luma with the luma prediction modes (8.3).
    fn reconstruct_intra_component(&mut self, comp: usize) {
        let kind = self.mb().kind;
        let (x0, y0) = (self.mb_x * 16, self.mb_y * 16);
        let c = usize::from(comp > 0);
        let (half, max) = (self.half[c], self.max[c]);
        match kind {
            MbKind::I4x4 => {
                for &(bx, by) in &BLK4_XY {
                    let (bx, by) = (bx as usize, by as usize);
                    let av = self.luma_avail4(bx, by);
                    let mode = self.mb().intra_modes[by * 4 + bx];
                    let (plane, stride) = self.pic.planes.plane_mut(comp);
                    intra::pred4x4(plane, stride, x0 + bx * 4, y0 + by * 4, mode, av, half);
                    self.add_block4(comp, by * 4 + bx);
                }
            }
            MbKind::I8x8 => {
                for b8 in 0..4 {
                    let (bx, by) = ((b8 & 1) * 2, (b8 >> 1) * 2);
                    let mut av = self.luma_avail4(bx, by);
                    av.top_right = match b8 {
                        0 => self.intra_nb(1),
                        1 => self.intra_nb(2),
                        2 => true,
                        _ => false,
                    };
                    let mode = self.mb().intra_modes[by * 4 + bx];
                    let (plane, stride) = self.pic.planes.plane_mut(comp);
                    intra::pred8x8(plane, stride, x0 + bx * 4, y0 + by * 4, mode, av, half);
                    self.add_block8(comp, b8);
                }
            }
            MbKind::I16x16 => {
                let av = Avail { left: self.intra_nb(0), top: self.intra_nb(1), top_left: self.intra_nb(3), top_right: false };
                let mode = self.cur.info.i16_mode;
                let (plane, stride) = self.pic.planes.plane_mut(comp);
                intra::pred16x16(plane, stride, (x0, y0), mode, av, half, max);
                for r in 0..16 {
                    self.add_block4(comp, r);
                }
            }
            _ => {}
        }
    }

    /// Reconstruct an intra MB (prediction + residual) after its syntax has been parsed.
    pub fn reconstruct_intra(&mut self) {
        for comp in 0..self.fmt.luma_coded_components() {
            self.reconstruct_intra_component(comp);
        }
        if !self.fmt.is_444() {
            let av = Avail { left: self.intra_nb(0), top: self.intra_nb(1), top_left: self.intra_nb(3), top_right: false };
            let cs = self.pic.planes.cwidth;
            let mode = self.mb().intra_chroma_mode;
            let (cx, cy) = (self.mb_x * 8, self.mb_y * self.fmt.mbhc());
            let (half, max) = (self.half[1], self.max[1]);
            for plane in [&mut self.pic.planes.cb, &mut self.pic.planes.cr] {
                if self.fmt.is_422() {
                    intra::pred_chroma::<T, 16>(plane, cs, (cx, cy), mode, av, half, max);
                } else {
                    intra::pred_chroma::<T, 8>(plane, cs, (cx, cy), mode, av, half, max);
                }
            }
            self.add_chroma();
        }
        self.s.blk_nz = [0; 3];
        self.s.blk_ac = [0; 3];
    }

    /// Add the residual of an inter MB (prediction already written).
    pub fn reconstruct_inter_residual(&mut self) {
        for comp in 0..self.fmt.luma_coded_components() {
            if self.mb().transform_8x8 {
                for b8 in 0..4 {
                    self.add_block8(comp, b8);
                }
            } else if self.s.blk_nz[comp] != 0 {
                for r in 0..16 {
                    self.add_block4(comp, r);
                }
            }
        }
        self.add_chroma();
        self.s.blk_nz = [0; 3];
        self.s.blk_ac = [0; 3];
    }

    /// Bytes of the pcm_sample_luma and pcm_sample_chroma of an I_PCM macroblock (7.3.5): 256 luma
    /// samples and 2 * MbWidthC * MbHeightC chroma ones of BitDepthY / BitDepthC bits.
    pub fn pcm_bytes(&self) -> usize {
        let fmt = self.fmt;
        (256 * usize::from(fmt.bit_depth_luma) + 2 * fmt.mbwc() * fmt.mbhc() * usize::from(fmt.bit_depth_chroma)) / 8
    }

    /// Write the I_PCM samples in `data` (at least [`Self::pcm_bytes`] long).
    pub fn write_pcm(&mut self, data: &[u8]) -> Result<()> {
        let mut r = BitReader::new(data);
        let (by, bc) = (u32::from(self.fmt.bit_depth_luma), u32::from(self.fmt.bit_depth_chroma));
        let stride = self.pic.planes.width;
        let (x0, y0) = (self.mb_x * 16, self.mb_y * 16);
        for row in 0..16 {
            let o = (y0 + row) * stride + x0;
            for v in &mut self.pic.planes.y[o..o + 16] {
                *v = T::from_i32(r.read_bits(by)? as i32);
            }
        }
        let cs = self.pic.planes.cwidth;
        let (mbwc, mbhc) = (self.fmt.mbwc(), self.fmt.mbhc());
        let (cx, cy) = (self.mb_x * mbwc, self.mb_y * mbhc);
        for c in 0..2 {
            let plane = if c == 0 { &mut self.pic.planes.cb } else { &mut self.pic.planes.cr };
            for row in 0..mbhc {
                let o = (cy + row) * cs + cx;
                for v in &mut plane[o..o + mbwc] {
                    *v = T::from_i32(r.read_bits(bc)? as i32);
                }
            }
        }
        Ok(())
    }

    /// Common state for an I_PCM MB.
    pub fn finish_pcm(&mut self) {
        let qpc = [self.chroma_qp(0, 0) as i8, self.chroma_qp(0, 1) as i8];
        let st = self.mb_mut();
        st.kind = MbKind::IPcm;
        st.qp = 0;
        st.qpc = qpc;
        st.nnz = [16; 16];
        st.nnz_c = [[16; 16]; 2];
        st.cbf_dc = 7;
        st.cbp = 0x2f;
        st.nz_mask = 0xffff;
        st.ref_idx = [[-1; 4]; 2];
    }

    /// Update QP after mb_qp_delta (7-37): mb_qp_delta lies in −(26 + QpBdOffsetY / 2) to
    /// +(25 + QpBdOffsetY / 2) and QPY in −QpBdOffsetY to 51.
    pub fn apply_qp_delta(&mut self, delta: i32) -> Result<()> {
        let off = self.qp_off[0];
        ensure!((-(26 + off / 2)..=25 + off / 2).contains(&delta), "mb_qp_delta {delta} out of range");
        self.qp = (self.qp + delta + 52 + 2 * off).rem_euclid(52 + off) - off;
        Ok(())
    }

    pub fn store_qp(&mut self) {
        let qp = self.qp;
        let qpc = [self.chroma_qp(qp, 0) as i8, self.chroma_qp(qp, 1) as i8];
        let st = self.mb_mut();
        st.qp = qp as i8;
        st.qpc = qpc;
    }

    // ------------------------------------------------------------------------------------------
    // Residual storage helpers (shared by CAVLC and CABAC)
    // ------------------------------------------------------------------------------------------

    /// qP of component `comp` (Y, Cb, Cr): QP'Y or QP'C.
    #[inline]
    fn qp_prime(&self, comp: usize) -> i32 {
        if comp == 0 { self.qp + self.qp_off[0] } else { self.chroma_qp_prime(comp - 1) }
    }

    /// Coefficients, level scales and dequantiser of 4x4 block `raster` of luma, or of Cb / Cr in
    /// 4:4:4: the residual decoders write each coefficient straight to its raster position.
    pub fn block4_dst(&mut self, comp: usize, raster: usize) -> (&mut [i32; 16], &'a [i32; 16], Dequant) {
        let qp = self.qp_prime(comp);
        // lists: Intra Y, Cb, Cr, Inter Y, Cb, Cr
        let list = comp + if self.mb().kind.is_intra() { 0 } else { 3 };
        let ls = &self.ls.ls4[list][(qp % 6) as usize];
        let blk = &mut self.s.coef[comp].as_chunks_mut::<16>().0[raster];
        (blk, ls, Dequant::new4(qp))
    }

    /// 4x4 block `raster` has coefficients; `ac` adds an AC coefficient (the block then needs the
    /// full transform, not the DC-only path). Deblocking looks at the luma coefficients only.
    pub fn mark_block4(&mut self, comp: usize, raster: usize, ac: bool) {
        self.s.blk_nz[comp] |= 1 << raster;
        self.s.blk_ac[comp] |= (ac as u16) << raster;
        if comp == 0 {
            self.pic.mbs[self.mb_addr].nz_mask |= 1 << raster;
        }
    }

    /// `block4_dst` for 8x8 block `b8`.
    pub fn block8_dst(&mut self, comp: usize, b8: usize) -> (&mut [i32; 64], &'a [i32; 64], Dequant) {
        let qp = self.qp_prime(comp);
        // lists: Intra Y, Inter Y, Intra Cb, Inter Cb, Intra Cr, Inter Cr
        let list = 2 * comp + usize::from(!self.mb().kind.is_intra());
        let ls = &self.ls.ls8[list][(qp % 6) as usize];
        let blk = &mut self.s.coef[comp].as_chunks_mut::<64>().0[b8];
        (blk, ls, Dequant::new8(qp))
    }

    /// `mark_block4` for 8x8 block `b8`.
    pub fn mark_block8(&mut self, comp: usize, b8: usize, ac: bool) {
        self.s.blk_nz[comp] |= 1 << b8;
        self.s.blk_ac[comp] |= (ac as u16) << b8;
        if comp == 0 {
            let (bx, by) = ((b8 & 1) * 2, (b8 >> 1) * 2);
            let m = (0b11u16 << (by * 4 + bx)) | (0b11u16 << ((by + 1) * 4 + bx));
            self.pic.mbs[self.mb_addr].nz_mask |= m;
        }
    }

    /// Intra16x16 DC levels in scan order -> scaled DC of each 4x4 block.
    pub fn put_i16x16_dc(&mut self, comp: usize, levels: &[i32; 16]) {
        let mut c = [0i32; 16];
        for (k, &lv) in levels.iter().enumerate() {
            c[ZIGZAG4[k] as usize] = lv;
        }
        let qp = self.qp_prime(comp);
        let ls00 = self.ls.ls4[comp][(qp % 6) as usize][0];
        transform::luma_dc_dequant(&mut c, qp, ls00);
        for (r, &dc) in c.iter().enumerate() {
            if dc != 0 {
                self.s.coef[comp][r * 16] = dc;
                self.s.blk_nz[comp] |= 1 << r;
            }
        }
    }

    /// QP'C of component `c` for the current macroblock.
    #[inline]
    fn chroma_qp_prime(&self, c: usize) -> i32 {
        self.chroma_qp(self.qp, c) + self.qp_off[1]
    }

    /// Chroma DC levels for component `c`: 4 values in raster order (4:2:0) or the 8 values of the
    /// 4:2:2 coefficient list in parsing order.
    pub fn put_chroma_dc(&mut self, c: usize, levels: &[i32; 8]) {
        let qpc = self.chroma_qp_prime(c);
        let list = if self.mb().kind.is_intra() { 1 + c } else { 4 + c };
        let mut dc = [0i32; 8];
        if self.fmt.is_422() {
            let qp_dc = qpc + 3;
            let ls00 = self.ls.ls4[list][(qp_dc % 6) as usize][0];
            dc = transform::chroma_dc_dequant_422(levels, qp_dc, ls00);
        } else {
            let ls00 = self.ls.ls4[list][(qpc % 6) as usize][0];
            let mut v = [levels[0], levels[1], levels[2], levels[3]];
            transform::chroma_dc_dequant_420(&mut v, qpc, ls00);
            dc[..4].copy_from_slice(&v);
        }
        for (b, &dc) in dc.iter().enumerate() {
            if dc != 0 {
                self.s.coef_c[c][b * 16] = dc;
                self.s.c_nz[c] |= 1 << b;
            }
        }
    }

    /// `block4_dst` for chroma AC block `b` of component `c`.
    pub fn chroma_ac_dst(&mut self, c: usize, b: usize) -> (&mut [i32; 16], &'a [i32; 16], Dequant) {
        let qpc = self.chroma_qp_prime(c);
        let list = if self.mb().kind.is_intra() { 1 + c } else { 4 + c };
        let ls = &self.ls.ls4[list][(qpc % 6) as usize];
        let blk = &mut self.s.coef_c[c].as_chunks_mut::<16>().0[b];
        (blk, ls, Dequant::new4(qpc))
    }

    /// Chroma AC block `b` of component `c` has coefficients; `ac` adds an AC coefficient (the block
    /// then needs the full transform, not the DC-only path).
    pub fn mark_chroma_ac(&mut self, c: usize, b: usize, ac: bool) {
        self.s.c_nz[c] |= 1 << b;
        self.s.c_ac[c] |= (ac as u8) << b;
    }

    // ------------------------------------------------------------------------------------------
    // CAVLC macroblock layer
    // ------------------------------------------------------------------------------------------

    /// Decode a P_Skip or B_Skip macroblock at the current address.
    pub fn decode_skip(&mut self) -> Result<()> {
        let b = self.sh.slice_type.is_b();
        self.cur = MbCur::default();
        self.cur.info.kind = if b { MbKind::BSkip } else { MbKind::PSkip };
        self.mb_mut().kind = self.cur.info.kind;
        self.store_qp();
        if b {
            self.derive_direct(0xf)?;
        } else {
            ensure!(!self.refs[0].is_empty(), "P_Skip with empty reference list");
            self.derive_p_skip();
        }
        self.predict_inter();
        self.prev_qp_delta_nz = false;
        Ok(())
    }

    fn read_te(r: &mut BitReader, range: u32) -> Result<u32> {
        Ok(if range > 1 { r.read_ue()? } else { !r.read_bit()? as u32 })
    }

    /// Parse and reconstruct one macroblock_layer() with CAVLC.
    pub fn decode_mb_cavlc(&mut self, r: &mut BitReader) -> Result<()> {
        let mb_type = r.read_ue()?;
        let st = self.sh.slice_type;
        let info = match st {
            SliceType::I | SliceType::Si => intra_mb_type(mb_type),
            SliceType::P | SliceType::Sp => {
                if mb_type < 5 {
                    p_mb_type(mb_type)
                } else {
                    intra_mb_type(mb_type - 5)
                }
            }
            SliceType::B => {
                if mb_type < 23 {
                    b_mb_type(mb_type)
                } else {
                    intra_mb_type(mb_type - 23)
                }
            }
        };
        let Some(mut info) = info else { return invalid(format!("mb_type {mb_type} out of range")) };
        self.cur = MbCur { info, ..Default::default() };
        if info.kind == MbKind::IPcm {
            r.byte_align();
            let pos = r.byte_pos();
            let n = self.pcm_bytes();
            let Some(samples) = r.data().get(pos..).and_then(|d| d.get(..n)) else {
                return invalid("truncated I_PCM macroblock");
            };
            self.finish_pcm();
            self.write_pcm(samples)?;
            r.skip(n * 8)?;
            return Ok(());
        }
        let mut transform_8x8 = false;
        if info.kind == MbKind::I4x4 && self.pps.transform_8x8_mode && r.read_flag()? {
            transform_8x8 = true;
            info.kind = MbKind::I8x8;
            self.cur.info.kind = MbKind::I8x8;
        }
        self.mb_mut().kind = info.kind;
        self.mb_mut().transform_8x8 = transform_8x8;
        let n_ref = [self.sh.num_ref_idx_active[0], self.sh.num_ref_idx_active[1]];
        match info.kind {
            MbKind::I4x4 | MbKind::I8x8 => {
                let n = if info.kind == MbKind::I8x8 { 4 } else { 16 };
                for i in 0..n {
                    self.cur.rem_mode[i] = if r.read_flag()? { -1 } else { r.read_bits(3)? as i8 };
                }
                self.derive_intra_modes(info.kind == MbKind::I8x8);
                self.read_chroma_mode(r)?;
            }
            MbKind::I16x16 => self.read_chroma_mode(r)?,
            MbKind::BDirect16x16 => {}
            _ => {
                if info.part == Part::P8x8 {
                    for p in 0..4 {
                        let t = r.read_ue()?;
                        let sub = if st.is_b() { b_sub_mb_type(t) } else { p_sub_mb_type(t) };
                        let Some(sub) = sub else { return invalid(format!("sub_mb_type {t} out of range")) };
                        self.cur.sub[p] = sub;
                    }
                    for l in 0..2 {
                        for p in 0..4 {
                            let sub = self.cur.sub[p];
                            if sub.direct || sub.pred & (1 << l) == 0 {
                                continue;
                            }
                            self.cur.ref_idx[l][p] = if n_ref[l] > 1 && !info.ref0 { Self::read_te(r, n_ref[l] - 1)? as i8 } else { 0 };
                        }
                    }
                    for l in 0..2 {
                        for p in 0..4 {
                            let sub = self.cur.sub[p];
                            if sub.direct || sub.pred & (1 << l) == 0 {
                                continue;
                            }
                            for j in 0..sub.shape.num_parts() {
                                let x = r.read_se()?;
                                let y = r.read_se()?;
                                self.cur.mvd[l][p * 4 + j] = [x as i16, y as i16];
                            }
                        }
                    }
                } else {
                    let np = info.part.num_parts();
                    for l in 0..2 {
                        for p in 0..np {
                            if info.pred[p] & (1 << l) != 0 {
                                self.cur.ref_idx[l][p] = if n_ref[l] > 1 { Self::read_te(r, n_ref[l] - 1)? as i8 } else { 0 };
                            }
                        }
                    }
                    for l in 0..2 {
                        for p in 0..np {
                            if info.pred[p] & (1 << l) != 0 {
                                let x = r.read_se()?;
                                let y = r.read_se()?;
                                self.cur.mvd[l][p * 4] = [x as i16, y as i16];
                            }
                        }
                    }
                }
            }
        }
        // coded_block_pattern
        let cbp = if info.kind == MbKind::I16x16 {
            self.check_i16_cbp(info.i16_cbp)?
        } else {
            let code = r.read_ue()?;
            let table: &[(u8, u8)] = if self.fmt.is_444() { &CBP_ME_NO_CHROMA } else { &CBP_ME };
            let Some(&(i, p)) = table.get(code as usize) else { return invalid("coded_block_pattern out of range") };
            if info.kind.is_intra() { i } else { p }
        };
        self.cur.cbp = cbp;
        self.mb_mut().cbp = cbp;
        if !info.kind.is_intra() && cbp & 15 != 0 && self.pps.transform_8x8_mode && self.no_sub_8x8_lt() {
            let t = r.read_flag()?;
            self.mb_mut().transform_8x8 = t;
        }
        if !info.kind.is_intra() {
            self.derive_inter_motion()?;
        }
        if cbp != 0 || info.kind == MbKind::I16x16 {
            let d = r.read_se()?;
            self.apply_qp_delta(d)?;
        }
        self.store_qp();
        self.residual_cavlc(r, cbp)?;
        if info.kind.is_intra() {
            self.reconstruct_intra();
        } else {
            self.predict_inter();
            self.reconstruct_inter_residual();
        }
        Ok(())
    }

    /// intra_chroma_pred_mode, absent in 4:4:4 (7.3.5.1).
    fn read_chroma_mode(&mut self, r: &mut BitReader) -> Result<()> {
        if !self.fmt.is_444() {
            let m = r.read_ue()?;
            ensure!(m <= 3, "intra_chroma_pred_mode out of range");
            self.mb_mut().intra_chroma_mode = m as u8;
        }
        Ok(())
    }

    /// The coded_block_pattern of an Intra16x16 mb_type: its chroma part must be 0 in 4:4:4, which
    /// has no separate chroma residual.
    pub fn check_i16_cbp(&self, cbp: u8) -> Result<u8> {
        ensure!(!self.fmt.is_444() || cbp >> 4 == 0, "mb_type with a chroma coded_block_pattern in 4:4:4");
        Ok(cbp)
    }

    /// Whether transform_size_8x8_flag may be present for an inter MB (NoSubMbPartSizeLessThan8x8 etc.).
    pub fn no_sub_8x8_lt(&self) -> bool {
        let info = self.cur.info;
        match info.kind {
            MbKind::BDirect16x16 => self.sps.direct_8x8_inference,
            MbKind::Inter if info.part == Part::P8x8 => {
                self.cur.sub.iter().all(|s| if s.direct { self.sps.direct_8x8_inference } else { s.shape == SubPart::S8x8 })
            }
            _ => true,
        }
    }

    /// residual_luma() (7.3.5.3) of component `comp`: luma, then Cb and Cr in 4:4:4.
    fn residual_luma_cavlc(&mut self, r: &mut BitReader, comp: usize, cbp: u8) -> Result<()> {
        let kind = self.mb().kind;
        let t8 = self.mb().transform_8x8;
        if kind == MbKind::I16x16 {
            let nc = self.nc_block4(comp, 0);
            let mut lv = [0i32; 16];
            cavlc::residual_block(r, 0, 15, 16, nc, |k, v| lv[k] = v)?;
            self.put_i16x16_dc(comp, &lv);
        }
        for b8 in 0..4 {
            let (bx8, by8) = ((b8 & 1) * 2, (b8 >> 1) * 2);
            if cbp & (1 << b8) == 0 {
                continue;
            }
            if t8 {
                let mut any = false;
                let mut ac = false;
                for i4 in 0..4 {
                    let raster = (by8 + (i4 >> 1)) * 4 + bx8 + (i4 & 1);
                    let nc = self.nc_block4(comp, raster);
                    let (blk, ls, dq) = self.block8_dst(comp, b8);
                    let tc = cavlc::residual_block(r, 0, 15, 16, nc, |k, v| {
                        let p = ZIGZAG8[4 * k + i4] as usize;
                        ac |= p != 0;
                        blk[p] = dq.apply(v, ls[p]);
                    })?;
                    self.mb_mut().nnz_mut(comp)[raster] = tc;
                    any |= tc > 0;
                }
                if any {
                    self.mark_block8(comp, b8, ac);
                }
            } else {
                for i4 in 0..4 {
                    let raster = (by8 + (i4 >> 1)) * 4 + bx8 + (i4 & 1);
                    let nc = self.nc_block4(comp, raster);
                    let (blk, ls, dq) = self.block4_dst(comp, raster);
                    let mut ac = false;
                    let tc = if kind == MbKind::I16x16 {
                        cavlc::residual_block(r, 0, 14, 15, nc, |k, v| {
                            let p = ZIGZAG4[k + 1] as usize;
                            ac = true;
                            blk[p] = dq.apply(v, ls[p]);
                        })?
                    } else {
                        cavlc::residual_block(r, 0, 15, 16, nc, |k, v| {
                            let p = ZIGZAG4[k] as usize;
                            ac |= p != 0;
                            blk[p] = dq.apply(v, ls[p]);
                        })?
                    };
                    self.mb_mut().nnz_mut(comp)[raster] = tc;
                    if tc > 0 {
                        self.mark_block4(comp, raster, ac);
                    }
                }
            }
        }
        Ok(())
    }

    fn residual_cavlc(&mut self, r: &mut BitReader, cbp: u8) -> Result<()> {
        for comp in 0..self.fmt.luma_coded_components() {
            self.residual_luma_cavlc(r, comp, cbp)?;
        }
        let cbp_c = cbp >> 4;
        if cbp_c & 3 != 0 {
            // 4 * NumC8x8 coefficients, nC -1 (4:2:0) or -2 (4:2:2), 9.2.1
            let (n, nc) = if self.fmt.is_422() { (8, -2) } else { (4, -1) };
            for c in 0..2 {
                let mut lv = [0i32; 8];
                cavlc::residual_block(r, 0, n - 1, n, nc, |k, v| lv[k] = v)?;
                self.put_chroma_dc(c, &lv);
            }
        }
        if cbp_c & 2 != 0 {
            for c in 0..2 {
                for b in 0..self.chroma_blocks() {
                    let nc = self.nc_chroma(c, b);
                    let (blk, ls, dq) = self.chroma_ac_dst(c, b);
                    let tc = cavlc::residual_block(r, 0, 14, 15, nc, |k, v| {
                        let p = ZIGZAG4[k + 1] as usize;
                        blk[p] = dq.apply(v, ls[p]);
                    })?;
                    self.mb_mut().nnz_c[c][b] = tc;
                    if tc > 0 {
                        self.mark_chroma_ac(c, b, true);
                    }
                }
            }
        }
        Ok(())
    }

    /// Decode slice_data() with CAVLC. `r` is positioned after the slice header.
    pub fn decode_cavlc(&mut self, r: &mut BitReader) -> Result<()> {
        let total = self.mb_w * self.mb_h;
        let mut addr = self.sh.first_mb_in_slice as usize;
        let intra_slice = self.sh.slice_type.is_intra();
        loop {
            ensure!(addr < total, "macroblock address {addr} out of range");
            if !intra_slice {
                let run = r.read_ue()? as usize;
                ensure!(addr + run <= total, "mb_skip_run out of range");
                self.pic.reserve_mbs(run)?;
                for _ in 0..run {
                    self.start_mb(addr);
                    self.decode_skip()?;
                    self.pic.mb_done(addr)?;
                    addr += 1;
                }
                if run > 0 && !r.more_rbsp_data() {
                    break;
                }
                ensure!(addr < total, "macroblock address {addr} out of range");
            }
            self.pic.reserve_mbs(1)?;
            self.start_mb(addr);
            self.decode_mb_cavlc(r)?;
            self.pic.mb_done(addr)?;
            addr += 1;
            if !r.more_rbsp_data() {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod overlap_tests {
    use super::mbs_fit;

    #[test]
    fn a_picture_takes_each_macroblock_once() {
        assert!(mbs_fit(0, 99, 99));
        assert!(!mbs_fit(1, 99, 99));
        assert!(!mbs_fit(usize::MAX, 1, 99));
    }
}

#[cfg(test)]
mod temporal_direct_tests {
    use super::SliceDecoder;

    /// Temporal direct mvs stay inside the spec's motion-vector range −2^15..2^15−1 with a
    /// large `DistScaleFactor` and a co-located mv at an i16 extreme: the scale used to
    /// truncate past the range with `as i16`, and mvL0 − mvCol then overflowed a debug build
    /// ("attempt to subtract with overflow"). `dsf` 256 is the identity scale.
    #[test]
    fn temporal_direct_mvs_at_i16_extremes_stay_in_the_spec_range() {
        for dsf in [-1024i32, -1, 256, 1023] {
            for col in [[i16::MIN, i16::MIN], [i16::MAX, i16::MAX], [i16::MIN, i16::MAX]] {
                let (mv0, mv1) = SliceDecoder::<u8>::temporal_direct_mvs(dsf, col);
                for mv in [mv0, mv1] {
                    for c in mv {
                        assert!((-(1 << 15)..(1 << 15)).contains(&i32::from(c)), "dsf {dsf}, col {col:?}: {mv:?}");
                    }
                }
                if dsf == 256 {
                    assert_eq!((mv0, mv1), (col, [0, 0]), "dsf 256 is the identity scale");
                }
            }
        }
        // mvL1 is scaled from the unclamped mvL0 with only the results clipped; deriving it from
        // the clipped mvL0 gave [0, 0] here.
        let (mv0, mv1) = SliceDecoder::<u8>::temporal_direct_mvs(512, [i16::MAX, 0]);
        assert_eq!((mv0, mv1), ([i16::MAX, 0], [i16::MAX, 0]), "mvL1 keeps mvL0's off-range part");
    }
}
