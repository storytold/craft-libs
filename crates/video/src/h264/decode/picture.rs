//! Picture buffers and per-macroblock state.

use crate::h264::decode::pixel::{PicFormat, Pixel, RowBuf};
use std::sync::{Arc, OnceLock};

/// Planar sample buffers (MB-aligned dimensions, stride == width) of a 4:2:0 or 4:2:2 picture.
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
        let (cw, ch) = (width / 2, if fmt.c422 { height } else { height / 2 });
        let mid = T::from_i32(1 << (fmt.bit_depth_chroma - 1));
        Planes { y: vec![T::default(); width * height], cb: vec![mid; cw * ch], cr: vec![mid; cw * ch], width, height, cwidth: cw, fmt }
    }
    /// Every plane at the middle of its range.
    pub fn gray(width: usize, height: usize, fmt: PicFormat) -> Self {
        let mut p = Self::new(width, height, fmt);
        p.y.fill(T::from_i32(1 << (fmt.bit_depth_luma - 1)));
        p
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
    /// Same for chroma AC blocks [Cb, Cr][chroma4x4BlkIdx: raster 2x2 (4:2:0) or 2x4 (4:2:2)].
    pub nnz_c: [[u8; 8]; 2],
    /// CABAC coded_block_flag of DC blocks: bit0 luma (I16x16), bit1 Cb, bit2 Cr.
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
    /// A field macroblock: every macroblock of a field picture, and the macroblocks of a field
    /// macroblock pair in an MBAFF frame (mb_field_decoding_flag, 7.4.4).
    pub field: bool,
    /// MBAFF: the bottom macroblock of its pair.
    pub bottom: bool,
}

impl MbState {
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
            nnz_c: [[0; 8]; 2],
            cbf_dc: 0,
            nz_mask: 0,
            ref_idx: [[-1; 4]; 2],
            mv: [[[0; 2]; 16]; 2],
            mvd: [[[0; 2]; 16]; 2],
            direct8x8: 0,
            field: false,
            bottom: false,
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
    /// Unique id of the referenced picture per 8x8 block (u64::MAX = none).
    pub ref_id: [Box<[u64]>; 2],
    pub intra: Box<[bool]>,
    /// Per macroblock: a field macroblock (fieldDecodingFlagX of Table 8-8 in an MBAFF frame).
    pub field: Box<[bool]>,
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
            cwidth: mb_w * 8,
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
        let per_list = |n: usize| -> [Box<[_]>; 2] { [vec![u64::MAX; n].into(), vec![u64::MAX; n].into()] };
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
            field: vec![false; self.mb_w].into(),
        }
    }

    /// Wait until the whole frame is available.
    pub fn wait_complete(&self) {
        for r in 0..self.rows.len() {
            self.row(r);
        }
    }

    /// Build a published row from a contiguous plane set (rows of MB row `r`) and motion data.
    pub fn make_row<T: Pixel>(planes: &Planes<T>, r: usize, mbs: &[MbState], ref_ids: &dyn Fn(&MbState, usize, i8) -> u64) -> FrameRow {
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
        let mut ref_id = [vec![u64::MAX; mb_w * 4], vec![u64::MAX; mb_w * 4]];
        let mut intra = vec![true; mb_w];
        let mut field = vec![false; mb_w];
        for (x, st) in row_mbs.iter().enumerate() {
            if st.slice_num == u32::MAX {
                continue;
            }
            intra[x] = st.kind.is_intra();
            field[x] = st.field;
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
        FrameRow {
            y,
            cb,
            cr,
            mv: [mv0.into(), mv1.into()],
            ref_idx: [ri0.into(), ri1.into()],
            ref_id: [id0.into(), id1.into()],
            intra: intra.into(),
            field: field.into(),
        }
    }

    /// A frame with every row published from `planes` and no motion (intra), e.g. "non-existing"
    /// frames inferred for frame_num gaps.
    pub fn from_planes<T: Pixel>(id: u32, poc: i32, planes: &Planes<T>) -> Self {
        let (mb_w, mb_h) = (planes.width / 16, planes.height / 16);
        let f = Frame::new(id, poc, mb_w, mb_h, planes.fmt);
        let blank = vec![MbState::default(); mb_w * mb_h];
        for r in 0..mb_h {
            f.publish(r, Frame::make_row(planes, r, &blank, &|_, _, _| u64::MAX));
        }
        f
    }

    /// Copy the w x h luma window at (x0, y0) (clamped to the picture) into `out` (stride `os`).
    #[inline]
    pub fn luma_window<T: Pixel>(&self, (x0, y0): (i32, i32), w: usize, h: usize, out: &mut [T], os: usize) {
        let (width, height) = (self.width, self.height);
        for r in 0..h {
            let yy = (y0 + r as i32).clamp(0, height as i32 - 1) as usize;
            let row = self.row(yy >> 4);
            let line = T::buf(&row.y).get((yy & 15) * width..(yy & 15) * width + width).unwrap_or(&[]);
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
    if fmt.c422 { (cx / 2, cy, cw.div_ceil(2), ch) } else { (cx / 2, cy / 2, cw.div_ceil(2), ch.div_ceil(2)) }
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

/// A decoded picture as the DPB stores it: a frame, or the fields of a field pair. A field is a
/// half-height [`Frame`] of its own; the second field of a pair may be missing (a non-paired
/// field).
#[derive(Clone)]
pub enum Stored {
    Frame(FrameRef),
    /// [top, bottom]; at least one is present.
    Fields([Option<FrameRef>; 2]),
}

impl Stored {
    /// How the output picture is made up.
    pub fn structure(&self) -> super::PictureStructure {
        use super::PictureStructure as S;
        match self {
            Stored::Frame(_) => S::Frame,
            Stored::Fields([Some(_), Some(_)]) => S::FieldPair,
            Stored::Fields([None, _]) => S::BottomField,
            Stored::Fields([Some(_), None]) => S::TopField,
        }
    }

    /// The pictures holding the samples.
    pub fn pictures(&self) -> impl Iterator<Item = &FrameRef> {
        let (a, b) = match self {
            Stored::Frame(f) => (Some(f), None),
            Stored::Fields([t, b]) => (t.as_ref(), b.as_ref()),
        };
        a.into_iter().chain(b)
    }

    /// Size of the frame in macroblocks (a field pair's frame is twice a field's height).
    pub fn mb_size(&self) -> (usize, usize) {
        match self {
            Stored::Frame(f) => (f.mb_w, f.mb_h()),
            Stored::Fields(_) => self.pictures().next().map_or((0, 0), |f| (f.mb_w, 2 * f.mb_h())),
        }
    }

    /// Id of the picture decoded first (unique among stored pictures, and unchanged when a
    /// second field joins the first).
    pub fn id(&self) -> u32 {
        self.pictures().map(|f| f.id).min().unwrap_or(0)
    }

    /// Key of a view of this picture: the frame (or field pair) for `None`, field `parity` (0 top,
    /// 1 bottom) otherwise. Views of different stored pictures get different keys, below the
    /// `u64::MAX` sentinel; keys only need to be unique among pictures alive at the same time.
    pub fn view_key(&self, parity: Option<usize>) -> u64 {
        (u64::from(self.id()) << 2) | parity.map_or(0, |p| (p as u64 & 1) + 1)
    }

    pub fn bytes(&self) -> u64 {
        self.pictures().fold(0u64, |n, f| n.saturating_add(f.bytes()))
    }

    /// Every picture has published its last row.
    pub fn is_complete(&self) -> bool {
        self.pictures().all(|f| f.mb_h().checked_sub(1).is_none_or(|r| f.is_published(r)))
    }

    /// Wait until every picture has published its last row.
    pub fn wait_complete(&self) {
        self.pictures().for_each(|f| f.wait_complete());
    }

    /// Frame line `y` of a plane as (picture, line in it): the field lines interleave, and a
    /// missing field repeats the lines of the other one.
    fn frame_line(&self, y: usize) -> Option<(&Frame, usize)> {
        match self {
            Stored::Frame(f) => Some((f, y)),
            Stored::Fields(fields) => {
                let f = fields[y & 1].as_ref().or(fields[(y & 1) ^ 1].as_ref())?;
                Some((f, y >> 1))
            }
        }
    }

    /// The sample layout of the pictures.
    pub fn format(&self) -> PicFormat {
        self.pictures().next().map_or_else(PicFormat::default, |f| f.fmt)
    }

    /// Crop and copy the frame (a field pair woven) into planar buffers (waits for completion).
    pub fn copy_cropped<T: Pixel>(&self, crop: (usize, usize, usize, usize)) -> (Vec<T>, Vec<T>, Vec<T>) {
        if let Stored::Frame(f) = self {
            return f.copy_cropped(crop);
        }
        let (cx, cy, cw, ch) = crop;
        let mut y = T::alloc(cw * ch);
        for r in cy..cy + ch {
            if let Some((f, l)) = self.frame_line(r) {
                let row = f.row(l >> 4);
                let o = (l & 15) * f.width + cx;
                y.extend_from_slice(T::buf(&row.y).get(o..o + cw).unwrap_or(&[]));
            }
        }
        let fmt = self.format();
        let ((ccx, ccy, ccw, cch), (sh, mask)) = (chroma_crop(crop, fmt), (fmt.cshift(), fmt.mbhc() - 1));
        let mut u = T::alloc(ccw * cch);
        let mut v = T::alloc(ccw * cch);
        for r in ccy..ccy + cch {
            if let Some((f, l)) = self.frame_line(r) {
                let row = f.row(l >> sh);
                let o = (l & mask) * f.cwidth + ccx;
                u.extend_from_slice(T::buf(&row.cb).get(o..o + ccw).unwrap_or(&[]));
                v.extend_from_slice(T::buf(&row.cr).get(o..o + ccw).unwrap_or(&[]));
            }
        }
        (y, u, v)
    }
}

/// How a reference picture is seen by the picture being decoded.
#[derive(Clone)]
pub enum RefSrc {
    /// A frame referenced by a frame, or a field (picture) referenced by a field.
    Whole(FrameRef),
    /// Field `parity` (0 top, 1 bottom) of a coded frame, referenced by a field: field line y is
    /// frame line 2y + parity.
    FieldOf(FrameRef, usize),
    /// A field pair [top, bottom] referenced by a frame: frame line y is line y / 2 of field y % 2.
    Pair(FrameRef, FrameRef),
}

/// An entry of RefPicList0/1 for the current slice.
#[derive(Clone)]
pub struct RefPic {
    pub src: RefSrc,
    pub long_term: bool,
    /// PicOrderCnt of the reference as the current picture sees it (8.2.1).
    poc: i32,
    /// TopFieldOrderCnt and BottomFieldOrderCnt of a frame or field pair (the field's own count
    /// twice for a field).
    pub field_poc: [i32; 2],
    id: u64,
    /// Added to the vertical chroma motion vector: a field referencing a field of the other
    /// parity (Table 8-10, 4:2:0 only).
    pub chroma_dy: i16,
}

impl RefPic {
    /// `key` identifies the referenced frame, field pair or field ([`Stored::view_key`]).
    pub fn new(src: RefSrc, long_term: bool, poc: i32, field_poc: [i32; 2], key: u64) -> Self {
        RefPic { src, long_term, poc, field_poc, id: key, chroma_dy: 0 }
    }

    pub fn poc(&self) -> i32 {
        self.poc
    }

    /// Field `parity` of this frame or field pair as a reference of a field macroblock of parity
    /// `cur` in an MBAFF frame (8.4.2.1), with its own key, order count and chroma offset
    /// (Table 8-10).
    pub fn field(&self, parity: usize, cur: usize) -> RefPic {
        let src = match &self.src {
            RefSrc::Whole(f) => RefSrc::FieldOf(f.clone(), parity),
            RefSrc::FieldOf(f, p) => RefSrc::FieldOf(f.clone(), *p),
            RefSrc::Pair(t, b) => RefSrc::Whole(if parity == 0 { t.clone() } else { b.clone() }),
        };
        let poc = self.field_poc[parity & 1];
        let mut r = RefPic::new(src, self.long_term, poc, [poc; 2], (self.id & !3) | ((parity as u64 & 1) + 1));
        r.chroma_dy = match (parity, cur) {
            (1, 0) => -2,
            (0, 1) => 2,
            _ => 0,
        };
        r
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// Luma width and height as seen by the current picture.
    fn luma_size(&self) -> (usize, usize) {
        match &self.src {
            RefSrc::Whole(f) => (f.width, f.height),
            RefSrc::FieldOf(f, _) => (f.width, f.height / 2),
            RefSrc::Pair(t, b) => (t.width, t.height + b.height),
        }
    }

    /// Line `y` (already clamped) of a plane of this view as (picture, line in it).
    #[inline]
    fn line(&self, y: usize) -> (&Frame, usize) {
        match &self.src {
            RefSrc::Whole(f) => (f, y),
            RefSrc::FieldOf(f, p) => (f, 2 * y + p),
            RefSrc::Pair(t, b) => (if y & 1 == 0 { t } else { b }, y >> 1),
        }
    }

    /// Copy the w x h luma window at (x0, y0) (clamped to the picture) into `out` (stride `os`).
    #[inline]
    pub fn luma_window<T: Pixel>(&self, (x0, y0): (i32, i32), w: usize, h: usize, out: &mut [T], os: usize) {
        if let RefSrc::Whole(f) = &self.src {
            return f.luma_window((x0, y0), w, h, out, os);
        }
        let height = self.luma_size().1;
        for r in 0..h {
            let yy = (y0 + r as i32).clamp(0, height as i32 - 1) as usize;
            let (f, l) = self.line(yy);
            let row = f.row(l >> 4);
            let line = T::buf(&row.y).get((l & 15) * f.width..(l & 15) * f.width + f.width).unwrap_or(&[]);
            copy_line::<T, 24>(line, x0, &mut out[r * os..], w);
        }
    }

    /// Copy the w x h window of chroma component `c` at (x0, y0) (clamped) into `out`.
    #[inline]
    pub fn chroma_window<T: Pixel>(&self, c: usize, (x0, y0): (i32, i32), w: usize, h: usize, out: &mut [T], os: usize) {
        if let RefSrc::Whole(f) = &self.src {
            return f.chroma_window(c, (x0, y0), w, h, out, os);
        }
        let fmt = self.format();
        let ch = if fmt.c422 { self.luma_size().1 } else { self.luma_size().1 / 2 };
        let (sh, mask) = (fmt.cshift(), fmt.mbhc() - 1);
        for r in 0..h {
            let yy = (y0 + r as i32).clamp(0, ch as i32 - 1) as usize;
            let (f, l) = self.line(yy);
            let row = f.row(l >> sh);
            let plane = T::buf(if c == 0 { &row.cb } else { &row.cr });
            let line = plane.get((l & mask) * f.cwidth..(l & mask) * f.cwidth + f.cwidth).unwrap_or(&[]);
            copy_line::<T, 16>(line, x0, &mut out[r * os..], w);
        }
    }

    /// The sample layout of the referenced picture.
    #[inline]
    pub fn format(&self) -> PicFormat {
        match &self.src {
            RefSrc::Whole(f) | RefSrc::FieldOf(f, _) | RefSrc::Pair(f, _) => f.fmt,
        }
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
        let f = Frame::new(0, 0, 2, 2, PicFormat { c422: true, bit_depth_luma: 10, bit_depth_chroma: 9 });
        let row = f.row(1);
        assert!(u16::buf(&row.y).iter().all(|&s| s == 512) && u16::buf(&row.cr).iter().all(|&s| s == 256));
        assert_eq!((u16::buf(&row.y).len(), u16::buf(&row.cb).len(), u8::buf(&row.cb).len()), (32 * 16, 16 * 16, 0));
        assert!(row.intra.iter().all(|&i| i) && row.ref_id[0].iter().all(|&id| id == u64::MAX));
    }
}

#[cfg(test)]
mod key_tests {
    use super::*;

    /// View keys of pictures far apart in decoding order stay apart (a long-term reference can be
    /// kept for any number of pictures) and below the sentinel.
    #[test]
    fn view_keys_of_distant_pictures_differ() {
        let stored = |id| Stored::Frame(FrameRef::new(Frame::new(id, 0, 1, 1, PicFormat::default())));
        let (old, new) = (stored(1), stored(1 + (1 << 29)));
        for parity in [None, Some(0), Some(1)] {
            assert_ne!(old.view_key(parity), new.view_key(parity));
        }
        assert!(stored(u32::MAX).view_key(Some(1)) < u64::MAX);
    }
}
