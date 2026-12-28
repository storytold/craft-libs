//! Picture buffers and per-macroblock state.

use crate::h264::decode::pixel::{PicFormat, Pixel, RowBuf};
use std::sync::{Arc, OnceLock};

/// Planar sample buffers (MB-aligned dimensions, stride == width).
#[derive(Clone)]
pub struct Planes<T> {
    pub y: Vec<T>,
    pub cb: Vec<T>,
    pub cr: Vec<T>,
    pub width: usize,
    pub height: usize,
    pub cwidth: usize,
    pub fmt: PicFormat,
}

impl<T: Pixel> Planes<T> {
    /// Luma 0, chroma at the middle of its range.
    pub fn new(width: usize, height: usize, fmt: PicFormat) -> Self {
        let (sx, sy) = fmt.chroma.shifts();
        let (cw, ch) = (width >> sx, height >> sy);
        let mid = T::from_i32(1 << (fmt.bit_depth_chroma - 1));
        Planes { y: vec![T::default(); width * height], cb: vec![mid; cw * ch], cr: vec![mid; cw * ch], width, height, cwidth: cw, fmt }
    }
    /// Every plane at the middle of its range.
    pub fn gray(width: usize, height: usize, fmt: PicFormat) -> Self {
        let mut p = Self::new(width, height, fmt);
        p.y.fill(T::from_i32(1 << (fmt.bit_depth_luma - 1)));
        p
    }

    /// Component `comp` (Y, Cb, Cr), its stride in samples.
    #[inline]
    pub fn plane_mut(&mut self, comp: usize) -> (&mut [T], usize) {
        let stride = if comp == 0 { self.width } else { self.cwidth };
        (component(comp, [&mut self.y, &mut self.cb, &mut self.cr]), stride)
    }
}

/// The one of `[y, cb, cr]` for component `comp` (0, 1, 2).
#[inline]
fn component<P>(comp: usize, [y, cb, cr]: [P; 3]) -> P {
    match comp {
        0 => y,
        1 => cb,
        _ => cr,
    }
}

/// Macroblock coding category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MbKind {
    #[default]
    None,
    I4x4,
    I8x8,
    I16x16,
    IPcm,
    PSkip,
    BSkip,
    BDirect16x16,
    /// Any other P or B inter macroblock.
    Inter,
}

impl MbKind {
    #[inline]
    pub fn is_intra(self) -> bool {
        matches!(self, MbKind::I4x4 | MbKind::I8x8 | MbKind::I16x16 | MbKind::IPcm)
    }
}

/// Per-macroblock state kept for the whole picture (neighbour derivations, deblocking, co-located data).
#[derive(Clone, Copy)]
pub struct MbState {
    /// Slice number within the picture; `u32::MAX` = not (yet) decoded.
    pub slice_num: u32,
    pub kind: MbKind,
    pub transform_8x8: bool,
    /// coded_block_pattern: bits 0..3 luma, bits 4..5 chroma.
    pub cbp: u8,
    /// QPY (below 0 for bit depths above 8).
    pub qp: i8,
    /// QPC for Cb / Cr (used by deblocking).
    pub qpc: [i8; 2],
    pub intra_chroma_mode: u8,
    /// Intra4x4PredMode / Intra8x8PredMode per 4x4 block (raster order).
    pub intra_modes: [u8; 16],
    /// CAVLC: TotalCoeff per luma 4x4 block (raster). CABAC: coded_block_flag.
    pub nnz: [u8; 16],
    /// Same for Cb and Cr: chroma AC blocks by chroma4x4BlkIdx (raster 2x2 in 4:2:0, 2x4 in 4:2:2),
    /// in 4:4:4 4x4 blocks in the raster order of `nnz`.
    pub nnz_c: [[u8; 16]; 2],
    /// CABAC coded_block_flag of DC blocks: bit0 luma (I16x16), bit1 Cb, bit2 Cr (chroma DC, or
    /// the Intra16x16 DC of Cb / Cr in 4:4:4).
    pub cbf_dc: u8,
    /// Luma 4x4 blocks (raster bit) with non-zero coefficients, for deblocking bS = 2.
    pub nz_mask: u16,
    pub ref_idx: [[i8; 4]; 2],
    /// Motion vectors per 4x4 block (raster order).
    pub mv: [[[i16; 2]; 16]; 2],
    /// |mvd| per 4x4 block (raster), saturated, for CABAC context selection.
    pub mvd: [[[u8; 2]; 16]; 2],
    /// Bit per 8x8 block predicted in direct mode.
    pub direct8x8: u8,
}

impl MbState {
    /// `nnz` of component `comp` (Y, Cb, Cr).
    #[inline]
    pub fn nnz(&self, comp: usize) -> &[u8; 16] {
        if comp == 0 { &self.nnz } else { &self.nnz_c[comp - 1] }
    }
    #[inline]
    pub fn nnz_mut(&mut self, comp: usize) -> &mut [u8; 16] {
        if comp == 0 { &mut self.nnz } else { &mut self.nnz_c[comp - 1] }
    }
    #[inline]
    pub fn kind_is_skip(&self) -> bool {
        matches!(self.kind, MbKind::PSkip | MbKind::BSkip)
    }
}

impl Default for MbState {
    fn default() -> Self {
        MbState {
            slice_num: u32::MAX,
            kind: MbKind::None,
            transform_8x8: false,
            cbp: 0,
            qp: 0,
            qpc: [0; 2],
            intra_chroma_mode: 0,
            intra_modes: [2; 16],
            nnz: [0; 16],
            nnz_c: [[0; 16]; 2],
            cbf_dc: 0,
            nz_mask: 0,
            ref_idx: [[-1; 4]; 2],
            mv: [[[0; 2]; 16]; 2],
            mvd: [[[0; 2]; 16]; 2],
            direct8x8: 0,
        }
    }
}

/// One published macroblock row of a decoded frame: final (deblocked) samples plus the motion data
/// needed as co-located information for direct prediction.
pub struct FrameRow {
    /// 16 luma lines.
    pub y: RowBuf,
    /// MbHeightC (8 or 16) lines per chroma component.
    pub cb: RowBuf,
    pub cr: RowBuf,
    /// Per 4x4 block: index mb_x * 16 + raster.
    pub mv: [Box<[[i16; 2]]>; 2],
    /// Per 8x8 block: index mb_x * 4 + b8.
    pub ref_idx: [Box<[i8]>; 2],
    /// Unique id of the referenced picture per 8x8 block (u32::MAX = none).
    pub ref_id: [Box<[u32]>; 2],
    pub intra: Box<[bool]>,
}

/// A decoded (or in-progress) frame as stored in the DPB and referenced by later pictures.
///
/// Rows are published in order by the thread decoding the picture; readers block (per row) until the
/// data they need is available, which lets several pictures decode concurrently.
pub struct Frame {
    pub id: u32,
    pub poc: i32,
    pub width: usize,
    pub height: usize,
    pub cwidth: usize,
    pub cheight: usize,
    pub mb_w: usize,
    pub fmt: PicFormat,
    rows: Box<[OnceLock<FrameRow>]>,
}

impl Frame {
    pub fn new(id: u32, poc: i32, mb_w: usize, mb_h: usize, fmt: PicFormat) -> Self {
        Frame {
            id,
            poc,
            width: mb_w * 16,
            height: mb_h * 16,
            cwidth: mb_w * fmt.mbwc(),
            cheight: mb_h * fmt.mbhc(),
            mb_w,
            fmt,
            rows: (0..mb_h).map(|_| OnceLock::new()).collect(),
        }
    }

    pub fn mb_h(&self) -> usize {
        self.rows.len()
    }

    /// Sample bytes this picture holds (luma and both chroma planes), as the decoder's memory
    /// budget counts a picture.
    pub fn bytes(&self) -> u64 {
        (self.width as u64)
            .saturating_mul(self.height as u64)
            .saturating_add((self.cwidth as u64).saturating_mul(self.cheight as u64).saturating_mul(2))
            .saturating_mul(self.fmt.sample_bytes())
    }

    /// Publish MB row `r` (ignored if already published).
    pub fn publish(&self, r: usize, row: FrameRow) {
        let _ = self.rows[r].set(row);
    }

    pub fn is_published(&self, r: usize) -> bool {
        self.rows[r].get().is_some()
    }

    /// MB row `r`, waiting until it has been published.
    #[inline]
    pub fn row(&self, r: usize) -> &FrameRow {
        #[cfg(feature = "threads")]
        {
            self.rows[r].wait()
        }
        #[cfg(not(feature = "threads"))]
        {
            // Rows are decoded in order here, so a row is published before it is read; one that
            // is not reads as gray with no motion instead of panicking.
            self.rows[r].get_or_init(|| self.gray_row())
        }
    }

    /// A gray intra row with no motion, what "non-existing" frames publish.
    #[cfg(not(feature = "threads"))]
    fn gray_row(&self) -> FrameRow {
        let per_list = |n: usize| -> [Box<[_]>; 2] { [vec![u32::MAX; n].into(), vec![u32::MAX; n].into()] };
        let (yn, cn) = (self.width * 16, self.cwidth * self.fmt.mbhc());
        let (ym, cm) = (1 << (self.fmt.bit_depth_luma - 1), 1 << (self.fmt.bit_depth_chroma - 1));
        let buf = |n: usize, v: i32| -> RowBuf {
            if self.fmt.wide() { RowBuf::U16(vec![v as u16; n].into()) } else { RowBuf::U8(vec![v as u8; n].into()) }
        };
        FrameRow {
            y: buf(yn, ym),
            cb: buf(cn, cm),
            cr: buf(cn, cm),
            mv: [vec![[0; 2]; self.mb_w * 16].into(), vec![[0; 2]; self.mb_w * 16].into()],
            ref_idx: [vec![-1; self.mb_w * 4].into(), vec![-1; self.mb_w * 4].into()],
            ref_id: per_list(self.mb_w * 4),
            intra: vec![true; self.mb_w].into(),
        }
    }

    /// Wait until the whole frame is available.
    pub fn wait_complete(&self) {
        for r in 0..self.rows.len() {
            self.row(r);
        }
    }

    /// Build a published row from a contiguous plane set (rows of MB row `r`) and motion data.
    pub fn make_row<T: Pixel>(planes: &Planes<T>, r: usize, mbs: &[MbState], ref_ids: &dyn Fn(&MbState, usize, i8) -> u32) -> FrameRow {
        let w = planes.width;
        let cw = planes.cwidth;
        let mb_w = w / 16;
        let n = cw * planes.fmt.mbhc();
        let rows = |p: &[T], n: usize| T::into_buf(p.get(r * n..(r + 1) * n).unwrap_or(&[]).into());
        let y = rows(&planes.y, 16 * w);
        let cb = rows(&planes.cb, n);
        let cr = rows(&planes.cr, n);
        let row_mbs = &mbs[r * mb_w..(r + 1) * mb_w];
        let mut mv = [vec![[0i16; 2]; mb_w * 16], vec![[0i16; 2]; mb_w * 16]];
        let mut ref_idx = [vec![-1i8; mb_w * 4], vec![-1i8; mb_w * 4]];
        let mut ref_id = [vec![u32::MAX; mb_w * 4], vec![u32::MAX; mb_w * 4]];
        let mut intra = vec![true; mb_w];
        for (x, st) in row_mbs.iter().enumerate() {
            if st.slice_num == u32::MAX {
                continue;
            }
            intra[x] = st.kind.is_intra();
            for l in 0..2 {
                mv[l][x * 16..x * 16 + 16].copy_from_slice(&st.mv[l]);
                for b in 0..4 {
                    let ri = st.ref_idx[l][b];
                    ref_idx[l][x * 4 + b] = ri;
                    if ri >= 0 {
                        ref_id[l][x * 4 + b] = ref_ids(st, l, ri);
                    }
                }
            }
        }
        let [mv0, mv1] = mv;
        let [ri0, ri1] = ref_idx;
        let [id0, id1] = ref_id;
        FrameRow { y, cb, cr, mv: [mv0.into(), mv1.into()], ref_idx: [ri0.into(), ri1.into()], ref_id: [id0.into(), id1.into()], intra: intra.into() }
    }

    /// A frame with every row published from `planes` and no motion (intra), e.g. "non-existing"
    /// frames inferred for frame_num gaps.
    pub fn from_planes<T: Pixel>(id: u32, poc: i32, planes: &Planes<T>) -> Self {
        let (mb_w, mb_h) = (planes.width / 16, planes.height / 16);
        let f = Frame::new(id, poc, mb_w, mb_h, planes.fmt);
        let blank = vec![MbState::default(); mb_w * mb_h];
        for r in 0..mb_h {
            f.publish(r, Frame::make_row(planes, r, &blank, &|_, _, _| u32::MAX));
        }
        f
    }

    /// Copy the w x h window of component `comp` at (x0, y0) (clamped to the picture) into `out`
    /// (stride `os`). For luma, and for Cb / Cr of 4:4:4 (which have the luma size).
    #[inline]
    pub fn full_res_window<T: Pixel>(&self, comp: usize, (x0, y0): (i32, i32), w: usize, h: usize, out: &mut [T], os: usize) {
        let (width, height) = (self.width, self.height);
        for r in 0..h {
            let yy = (y0 + r as i32).clamp(0, height as i32 - 1) as usize;
            let row = self.row(yy >> 4);
            let plane = T::buf(component(comp, [&row.y, &row.cb, &row.cr]));
            let line = plane.get((yy & 15) * width..(yy & 15) * width + width).unwrap_or(&[]);
            copy_line::<T, 24>(line, x0, &mut out[r * os..], w);
        }
    }

    /// Copy the w x h window of chroma component `c` at (x0, y0) (clamped) into `out`.
    #[inline]
    pub fn chroma_window<T: Pixel>(&self, c: usize, (x0, y0): (i32, i32), w: usize, h: usize, out: &mut [T], os: usize) {
        let (cw, ch) = (self.cwidth, self.cheight);
        let (sh, mask) = (self.fmt.cshift(), self.fmt.mbhc() - 1);
        for r in 0..h {
            let yy = (y0 + r as i32).clamp(0, ch as i32 - 1) as usize;
            let row = self.row(yy >> sh);
            let plane = T::buf(if c == 0 { &row.cb } else { &row.cr });
            let line = plane.get((yy & mask) * cw..(yy & mask) * cw + cw).unwrap_or(&[]);
            copy_line::<T, 16>(line, x0, &mut out[r * os..], w);
        }
    }

    /// Crop and copy the frame into planar buffers (waits for completion). The chroma crop
    /// follows the frame's chroma format.
    pub fn copy_cropped<T: Pixel>(&self, crop: (usize, usize, usize, usize)) -> (Vec<T>, Vec<T>, Vec<T>) {
        let (cx, cy, cw, ch) = crop;
        let mut y = T::alloc(cw * ch);
        for r in cy..cy + ch {
            let row = self.row(r >> 4);
            let o = (r & 15) * self.width + cx;
            y.extend_from_slice(T::buf(&row.y).get(o..o + cw).unwrap_or(&[]));
        }
        let ((ccx, ccy, ccw, cch), (sh, mask)) = (chroma_crop(crop, self.fmt), (self.fmt.cshift(), self.fmt.mbhc() - 1));
        let mut u = T::alloc(ccw * cch);
        let mut v = T::alloc(ccw * cch);
        for r in ccy..ccy + cch {
            let row = self.row(r >> sh);
            let o = (r & mask) * self.cwidth + ccx;
            u.extend_from_slice(T::buf(&row.cb).get(o..o + ccw).unwrap_or(&[]));
            v.extend_from_slice(T::buf(&row.cr).get(o..o + ccw).unwrap_or(&[]));
        }
        (y, u, v)
    }
}

/// The chroma rectangle (x, y, width, height) of luma crop rectangle `crop`.
pub fn chroma_crop((cx, cy, cw, ch): (usize, usize, usize, usize), fmt: PicFormat) -> (usize, usize, usize, usize) {
    let (sx, sy) = fmt.chroma.shifts();
    (cx >> sx, cy >> sy, cw.div_ceil(1 << sx), ch.div_ceil(1 << sy))
}

static PLANE_ALLOCATOR: std::sync::OnceLock<fn(usize) -> Vec<u8>> = std::sync::OnceLock::new();

/// Where output planes come from: an empty buffer with room for the given number of samples.
/// The host sets it once to recycle the planes of pictures it is done with; the first call wins.
/// It serves 8-bit planes ([`Plane::U8`](super::Plane::U8)) only: 16-bit planes
/// ([`Plane::U16`](super::Plane::U16)) are always freshly allocated.
pub fn set_plane_allocator(alloc: fn(usize) -> Vec<u8>) {
    let _ = PLANE_ALLOCATOR.set(alloc);
}

pub(super) fn plane_allocator() -> fn(usize) -> Vec<u8> {
    PLANE_ALLOCATOR.get().copied().unwrap_or(Vec::with_capacity)
}

/// Copy `w` samples of `line` starting at x0 into `out`; when possible a fixed-size block of `N`
/// samples is copied instead (cheaper than a variable-length copy; `out` must then have room for `N`).
#[inline(always)]
fn copy_line<T: Pixel, const N: usize>(line: &[T], x0: i32, out: &mut [T], w: usize) {
    if w <= N
        && x0 >= 0
        && let Some(src) = line.get(x0 as usize..).and_then(|l| l.first_chunk::<N>())
        && let Some(dst) = out.first_chunk_mut::<N>()
    {
        *dst = *src;
    } else {
        copy_clamped(line, x0, &mut out[..w]);
    }
}

/// Copy `out.len()` samples of `line` starting at x0, replicating edge samples outside the line.
/// Kept out of line so the fixed-size path of `copy_line` stays an inline move rather than being
/// merged with this variable-length copy into a libc memcpy call.
/// A line that is missing (a reference of another sample type, never in a decodable stream)
/// reads as zeros.
#[cold]
#[inline(never)]
fn copy_clamped<T: Pixel>(line: &[T], x0: i32, out: &mut [T]) {
    let w = out.len();
    if x0 >= 0 && x0 as usize + w <= line.len() {
        out.copy_from_slice(&line[x0 as usize..x0 as usize + w]);
    } else if line.is_empty() {
        out.fill(T::default());
    } else {
        let max = line.len() as i32 - 1;
        for (c, o) in out.iter_mut().enumerate() {
            *o = line[(x0 + c as i32).clamp(0, max) as usize];
        }
    }
}

pub type FrameRef = Arc<Frame>;

/// An entry of RefPicList0/1 for the current slice.
#[derive(Clone)]
pub struct RefPic {
    pub frame: FrameRef,
    pub long_term: bool,
}

impl RefPic {
    pub fn poc(&self) -> i32 {
        self.frame.poc
    }
    pub fn id(&self) -> u32 {
        self.frame.id
    }
}

#[cfg(all(test, not(feature = "threads")))]
mod row_tests {
    use super::*;

    /// Without threads a row read before it was published is gray, not a panic.
    #[test]
    fn an_unpublished_row_reads_as_gray_without_threads() {
        let f = Frame::new(0, 0, 2, 2, PicFormat::default());
        let row = f.row(1);
        let (y, cb, cr) = (u8::buf(&row.y), u8::buf(&row.cb), u8::buf(&row.cr));
        assert!(y.iter().chain(cb.iter()).chain(cr.iter()).all(|&s| s == 128));
        assert_eq!((y.len(), cb.len(), row.mv[0].len(), row.ref_idx[1].len(), row.intra.len()), (32 * 16, 16 * 8, 32, 8, 2));
        let f = Frame::new(0, 0, 2, 2, PicFormat { chroma: crate::h264::decode::ChromaFormat::C422, bit_depth_luma: 10, bit_depth_chroma: 9 });
        let row = f.row(1);
        assert!(u16::buf(&row.y).iter().all(|&s| s == 512) && u16::buf(&row.cr).iter().all(|&s| s == 256));
        assert_eq!((u16::buf(&row.y).len(), u16::buf(&row.cb).len(), u8::buf(&row.cb).len()), (32 * 16, 16 * 16, 0));
        assert!(row.intra.iter().all(|&i| i) && row.ref_id[0].iter().all(|&id| id == u32::MAX));
    }
}
