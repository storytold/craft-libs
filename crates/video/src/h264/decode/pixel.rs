//! Sample storage: pictures with 8-bit luma and chroma keep `u8` samples and the 8-bit kernels;
//! higher bit depths (High 10, High 4:2:2 and High 4:4:4 up to 10 bits) keep `u16` samples. The decoding code is
//! generic over [`Pixel`]; the kernels whose 8-bit forms pack samples or use 16-bit
//! intermediates have their own wide forms.

use crate::h264::decode::ChromaFormat;
use crate::h264::decode::deblock::{self, EdgeParams};
use crate::h264::decode::inter::{self, McBlock, Weight};

/// The samples of one published row of one plane.
pub enum RowBuf {
    U8(Box<[u8]>),
    U16(Box<[u16]>),
}

/// A sample type of the reconstruction buffers.
pub trait Pixel: Copy + Default + PartialEq + Eq + std::fmt::Debug + Send + Sync + 'static + Into<i32> {
    /// Bound of the dequantised coefficients the inverse transforms work with: r lies in
    /// −2^(7 + bitDepth)..2^(7 + bitDepth) − 1 in a conforming stream (8.5.12.1, 8.5.13.1).
    const R_BOUND: i32;
    /// `v` (in range) as a sample.
    fn from_i32(v: i32) -> Self;
    /// Clip1: `v` clipped to 0..=`max`. 8-bit samples ignore `max` (always 255).
    fn clip(v: i32, max: i32) -> Self;
    /// The samples of `b`, empty when `b` holds the other type.
    fn buf(b: &RowBuf) -> &[Self];
    fn into_buf(v: Box<[Self]>) -> RowBuf;
    /// An empty output plane with room for `n` samples.
    fn alloc(n: usize) -> Vec<Self>;
    fn into_plane(v: Vec<Self>) -> super::Plane;
    /// Luma interpolation (8.4.2.2.1), see [`inter::mc_luma_win`].
    fn mc_luma_win(src: &[Self], ss: usize, blk: McBlock, out: &mut [Self], os: usize, max: i32);
    /// Chroma interpolation (8.4.2.2.2), see [`inter::mc_chroma_win`].
    fn mc_chroma_win(src: &[Self], ss: usize, blk: McBlock, out: &mut [Self], os: usize);
    /// Weighted sample prediction (8.4.2.3), see [`inter::weighted_store`].
    fn weighted_store(dst: (&mut [Self], usize), p0: Option<&[Self]>, p1: Option<&[Self]>, ps: usize, size: (usize, usize), w: Weight, max: i32);
    /// Filter a vertical edge for `N` lines (8.7.2), see [`deblock`].
    fn filter_vertical<const N: usize>(pix: &mut [Self], stride: usize, x: usize, y: usize, ep: &EdgeParams, chroma: bool, max: i16);
    /// Filter a horizontal edge for `N` columns (8.7.2), see [`deblock`].
    fn filter_horizontal<const N: usize>(pix: &mut [Self], stride: usize, x: usize, y: usize, ep: &EdgeParams, chroma: bool, max: i16);
}

impl Pixel for u8 {
    const R_BOUND: i32 = 1 << 15;
    #[inline(always)]
    fn from_i32(v: i32) -> Self {
        v as u8
    }
    #[inline(always)]
    fn clip(v: i32, _max: i32) -> Self {
        v.clamp(0, 255) as u8
    }
    #[inline(always)]
    fn buf(b: &RowBuf) -> &[Self] {
        match b {
            RowBuf::U8(s) => s,
            RowBuf::U16(_) => &[],
        }
    }
    fn into_buf(v: Box<[Self]>) -> RowBuf {
        RowBuf::U8(v)
    }
    fn alloc(n: usize) -> Vec<Self> {
        super::picture::plane_allocator()(n)
    }
    fn into_plane(v: Vec<Self>) -> super::Plane {
        super::Plane::U8(v)
    }
    #[inline(always)]
    fn mc_luma_win(src: &[Self], ss: usize, blk: McBlock, out: &mut [Self], os: usize, _max: i32) {
        inter::mc_luma_win(src, ss, blk, out, os);
    }
    #[inline(always)]
    fn mc_chroma_win(src: &[Self], ss: usize, blk: McBlock, out: &mut [Self], os: usize) {
        inter::mc_chroma_win(src, ss, blk, out, os);
    }
    #[inline(always)]
    fn weighted_store(
        (dst, ds): (&mut [Self], usize),
        p0: Option<&[Self]>,
        p1: Option<&[Self]>,
        ps: usize,
        size: (usize, usize),
        w: Weight,
        _max: i32,
    ) {
        inter::weighted_store(dst, ds, p0, p1, ps, size, w);
    }
    #[inline(always)]
    fn filter_vertical<const N: usize>(pix: &mut [Self], stride: usize, x: usize, y: usize, ep: &EdgeParams, chroma: bool, _max: i16) {
        deblock::filter_vertical::<N>(pix, stride, x, y, ep, chroma);
    }
    #[inline(always)]
    fn filter_horizontal<const N: usize>(pix: &mut [Self], stride: usize, x: usize, y: usize, ep: &EdgeParams, chroma: bool, _max: i16) {
        deblock::filter_horizontal::<N>(pix, stride, x, y, ep, chroma);
    }
}

impl Pixel for u16 {
    /// Enough for 14-bit samples; the i32 butterflies of the transforms stay below 2^28.
    const R_BOUND: i32 = 1 << 21;
    #[inline(always)]
    fn from_i32(v: i32) -> Self {
        v as u16
    }
    #[inline(always)]
    fn clip(v: i32, max: i32) -> Self {
        v.max(0).min(max) as u16
    }
    #[inline(always)]
    fn buf(b: &RowBuf) -> &[Self] {
        match b {
            RowBuf::U16(s) => s,
            RowBuf::U8(_) => &[],
        }
    }
    fn into_buf(v: Box<[Self]>) -> RowBuf {
        RowBuf::U16(v)
    }
    fn alloc(n: usize) -> Vec<Self> {
        Vec::with_capacity(n)
    }
    fn into_plane(v: Vec<Self>) -> super::Plane {
        super::Plane::U16(v)
    }
    #[inline(always)]
    fn mc_luma_win(src: &[Self], ss: usize, blk: McBlock, out: &mut [Self], os: usize, max: i32) {
        inter::mc_luma_win_wide(src, ss, blk, out, os, max);
    }
    #[inline(always)]
    fn mc_chroma_win(src: &[Self], ss: usize, blk: McBlock, out: &mut [Self], os: usize) {
        inter::mc_chroma_win_wide(src, ss, blk, out, os);
    }
    #[inline(always)]
    fn weighted_store(dst: (&mut [Self], usize), p0: Option<&[Self]>, p1: Option<&[Self]>, ps: usize, size: (usize, usize), w: Weight, max: i32) {
        inter::weighted_store_wide(dst, p0, p1, ps, size, w, max);
    }
    #[inline(always)]
    fn filter_vertical<const N: usize>(pix: &mut [Self], stride: usize, x: usize, y: usize, ep: &EdgeParams, chroma: bool, max: i16) {
        deblock::filter_vertical_wide::<N>(pix, stride, x, y, ep, chroma, max);
    }
    #[inline(always)]
    fn filter_horizontal<const N: usize>(pix: &mut [Self], stride: usize, x: usize, y: usize, ep: &EdgeParams, chroma: bool, max: i16) {
        deblock::filter_horizontal_wide::<N>(pix, stride, x, y, ep, chroma, max);
    }
}

/// How the samples of a picture are laid out: chroma format and bit depths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PicFormat {
    /// ChromaArrayType 1, 2 or 3.
    pub chroma: ChromaFormat,
    pub bit_depth_luma: u8,
    pub bit_depth_chroma: u8,
}

impl Default for PicFormat {
    fn default() -> Self {
        PicFormat { chroma: ChromaFormat::C420, bit_depth_luma: 8, bit_depth_chroma: 8 }
    }
}

impl PicFormat {
    /// The samples are kept as `u16`.
    #[inline]
    pub fn wide(self) -> bool {
        self.bit_depth_luma > 8 || self.bit_depth_chroma > 8
    }
    /// ChromaArrayType 2: chroma is 8x16 a macroblock.
    #[inline]
    pub fn is_422(self) -> bool {
        self.chroma == ChromaFormat::C422
    }
    /// ChromaArrayType 3: Cb and Cr are coded like luma.
    #[inline]
    pub fn is_444(self) -> bool {
        self.chroma == ChromaFormat::C444
    }
    /// MbWidthC: chroma samples per macroblock line.
    #[inline]
    pub fn mbwc(self) -> usize {
        if self.is_444() { 16 } else { 8 }
    }
    /// MbHeightC: chroma lines per macroblock.
    #[inline]
    pub fn mbhc(self) -> usize {
        if self.chroma == ChromaFormat::C420 { 8 } else { 16 }
    }
    /// log2(MbHeightC).
    #[inline]
    pub fn cshift(self) -> u32 {
        if self.chroma == ChromaFormat::C420 { 3 } else { 4 }
    }
    /// Components coded like luma: 3 in 4:4:4, else 1.
    #[inline]
    pub fn luma_coded_components(self) -> usize {
        if self.is_444() { 3 } else { 1 }
    }
    /// Largest luma / chroma sample value.
    #[inline]
    pub fn max_luma(self) -> i32 {
        (1 << self.bit_depth_luma) - 1
    }
    #[inline]
    pub fn max_chroma(self) -> i32 {
        (1 << self.bit_depth_chroma) - 1
    }
    /// Bytes per stored sample.
    #[inline]
    pub fn sample_bytes(self) -> u64 {
        if self.wide() { 2 } else { 1 }
    }
}
