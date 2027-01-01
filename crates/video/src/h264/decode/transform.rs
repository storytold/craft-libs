//! Scaling (dequantisation) and inverse transforms (8.5.10 - 8.5.13).

use crate::h264::decode::params::ScalingMatrices;
use crate::h264::decode::pixel::Pixel;
use crate::h264::decode::tables::{norm_adjust4, norm_adjust8};

/// LevelScale4x4 / LevelScale8x8 for all six scaling lists and qP % 6, raster order.
#[derive(Clone)]
pub struct LevelScale {
    /// [list 0..6 (IntraY, IntraCb, IntraCr, InterY, InterCb, InterCr)][qp % 6][pos]
    pub ls4: [[[i32; 16]; 6]; 6],
    /// [list 0..6 (IntraY, InterY, IntraCb, InterCb, IntraCr, InterCr)][qp % 6][pos]
    pub ls8: [[[i32; 64]; 6]; 6],
}

impl LevelScale {
    pub fn new(m: &ScalingMatrices) -> Box<Self> {
        let mut s = Box::new(LevelScale { ls4: [[[0; 16]; 6]; 6], ls8: [[[0; 64]; 6]; 6] });
        for l in 0..6 {
            for q in 0..6 {
                for p in 0..16 {
                    s.ls4[l][q][p] = m.m4[l][p] as i32 * norm_adjust4(q, p) as i32;
                }
                for p in 0..64 {
                    s.ls8[l][q][p] = m.m8[l][p] as i32 * norm_adjust8(q, p) as i32;
                }
            }
        }
        s
    }
}

/// Coefficient scaling of one block (8.5.12.1 for 4x4 AC, 8.5.13.1 for 8x8) with the qP-dependent
/// shift and rounding resolved once per block.
#[derive(Clone, Copy)]
pub struct Dequant {
    shl: u32,
    shr: u32,
    round: i32,
}

impl Dequant {
    /// 4x4 blocks (not the DC of Intra16x16 / chroma blocks).
    pub fn new4(qp: i32) -> Self {
        Self::new(qp / 6 - 4)
    }

    /// 8x8 blocks.
    pub fn new8(qp: i32) -> Self {
        Self::new(qp / 6 - 6)
    }

    fn new(shift: i32) -> Self {
        if shift >= 0 { Dequant { shl: shift as u32, shr: 0, round: 0 } } else { Dequant { shl: 0, shr: -shift as u32, round: 1 << (-shift - 1) } }
    }

    #[inline(always)]
    pub fn apply(self, c: i32, ls: i32) -> i32 {
        (c.wrapping_mul(ls) << self.shl).wrapping_add(self.round) >> self.shr
    }
}

/// Intra16x16 luma DC: inverse Hadamard + scaling (8.5.10). `c` is raster order (row*4+col);
/// output replaces `c` with dcY (raster: row i -> 4x4 block row, col j -> block column).
pub fn luma_dc_dequant(c: &mut [i32; 16], qp: i32, ls00: i32) {
    let mut t = [0i32; 16];
    // rows
    for i in 0..4 {
        let r = &c[i * 4..i * 4 + 4];
        let s01 = r[0] + r[1];
        let d01 = r[0] - r[1];
        let s23 = r[2] + r[3];
        let d23 = r[2] - r[3];
        t[i * 4] = s01 + s23;
        t[i * 4 + 1] = s01 - s23;
        t[i * 4 + 2] = d01 - d23;
        t[i * 4 + 3] = d01 + d23;
    }
    // columns
    for j in 0..4 {
        let s01 = t[j] + t[4 + j];
        let d01 = t[j] - t[4 + j];
        let s23 = t[8 + j] + t[12 + j];
        let d23 = t[8 + j] - t[12 + j];
        let f = [s01 + s23, s01 - s23, d01 - d23, d01 + d23];
        for i in 0..4 {
            c[i * 4 + j] = if qp >= 36 {
                f[i].wrapping_mul(ls00) << (qp / 6 - 6)
            } else {
                f[i].wrapping_mul(ls00).wrapping_add(1 << (5 - qp / 6)) >> (6 - qp / 6)
            };
        }
    }
}

/// 4:2:0 chroma DC: 2x2 transform + scaling (8.5.11). `c` = [c00, c01, c10, c11].
pub fn chroma_dc_dequant_420(c: &mut [i32; 4], qp: i32, ls00: i32) {
    let s0 = c[0].wrapping_add(c[1]);
    let d0 = c[0].wrapping_sub(c[1]);
    let s1 = c[2].wrapping_add(c[3]);
    let d1 = c[2].wrapping_sub(c[3]);
    let f = [s0.wrapping_add(s1), d0.wrapping_add(d1), s0.wrapping_sub(s1), d0.wrapping_sub(d1)];
    for k in 0..4 {
        c[k] = (f[k].wrapping_mul(ls00) << (qp / 6)) >> 5;
    }
}

/// 4:2:2 chroma DC: inverse raster scan, 4x2 transform and scaling (8.5.11.1, 8.5.11.2). `levels`
/// is the coefficient list c in parsing order; `qp_dc` is QP'C + 3 and `ls00`
/// LevelScale4x4(qp_dc % 6, 0, 0). The output is dcC in chroma4x4BlkIdx order (block 2i + j is
/// dcC[i][j], Figure 8-7).
pub fn chroma_dc_dequant_422(levels: &[i32; 8], qp_dc: i32, ls00: i32) -> [i32; 8] {
    // c[i][j], 4 rows by 2 columns (8-330)
    let l = levels;
    let c = [[l[0], l[2]], [l[1], l[5]], [l[3], l[6]], [l[4], l[7]]];
    // f = A c B with the 4x4 matrix A of 8-331 and the 2x2 matrix [[1, 1], [1, -1]]
    let mut f = [[0i32; 2]; 4];
    for j in 0..2 {
        let (c0, c1, c2, c3) = (c[0][j], c[1][j], c[2][j], c[3][j]);
        let s01 = c0.wrapping_add(c1);
        let d01 = c0.wrapping_sub(c1);
        let s23 = c2.wrapping_add(c3);
        let d23 = c2.wrapping_sub(c3);
        let a = [s01.wrapping_add(s23), s01.wrapping_sub(s23), d01.wrapping_sub(d23), d01.wrapping_add(d23)];
        for i in 0..4 {
            f[i][j] = a[i];
        }
    }
    let mut out = [0i32; 8];
    for i in 0..4 {
        let (a, b) = (f[i][0], f[i][1]);
        for (j, v) in [a.wrapping_add(b), a.wrapping_sub(b)].into_iter().enumerate() {
            out[2 * i + j] = if qp_dc >= 36 {
                v.wrapping_mul(ls00) << (qp_dc / 6 - 6)
            } else {
                v.wrapping_mul(ls00).wrapping_add(1 << (5 - qp_dc / 6)) >> (6 - qp_dc / 6)
            };
        }
    }
    out
}

/// A dequantised coefficient the inverse transforms are defined for: the dequantisation wraps
/// by design (see `huge_levels_dequantise_without_overflow_panics`), so their butterflies
/// clamp an r outside −2^(7+bitDepth)..2^(7+bitDepth)−1 ([`Pixel::R_BOUND`]: bit depth 8 for
/// `u8` samples, 14 for `u16`) to this range — where the spec leaves the output unspecified
/// anyway (8.5.12.1, 8.5.13.1) — instead of overflowing the plain i32 additions.
#[inline(always)]
fn r_clamp<T: Pixel>(v: i32) -> i32 {
    v.clamp(-T::R_BOUND, T::R_BOUND - 1)
}

/// Inverse 4x4 transform of raster-order `d` and add to `dst` (8.5.12.2, 8.5.14), the result
/// clipped to 0..=`max`.
///
/// Rows first, then columns (the spec's order: the `>> 1` steps make it matter). The column
/// pass and the reconstruction run across all columns at once so they vectorise.
pub fn idct4_add<T: Pixel>(d: &[i32; 16], dst: &mut [T], stride: usize, max: i32) {
    let d: [i32; 16] = std::array::from_fn(|i| r_clamp::<T>(d[i]));
    let mut t = [[0i32; 4]; 4];
    for (i, row) in t.iter_mut().enumerate() {
        let r = &d[i * 4..i * 4 + 4];
        let e = r[0] + r[2];
        let f = r[0] - r[2];
        let g = (r[1] >> 1) - r[3];
        let h = r[1] + (r[3] >> 1);
        *row = [e + h, f + g, f - g, e - h];
    }
    let mut o = [[0i32; 4]; 4];
    for j in 0..4 {
        let e = t[0][j] + t[2][j];
        let f = t[0][j] - t[2][j];
        let g = (t[1][j] >> 1) - t[3][j];
        let h = t[1][j] + (t[3][j] >> 1);
        o[0][j] = e + h;
        o[1][j] = f + g;
        o[2][j] = f - g;
        o[3][j] = e - h;
    }
    for (i, row) in o.iter().enumerate() {
        let Some(line) = dst.get_mut(i * stride..).and_then(|d| d.first_chunk_mut::<4>()) else {
            return;
        };
        for (p, &v) in line.iter_mut().zip(row) {
            *p = T::clip((*p).into() + ((v + 32) >> 6), max);
        }
    }
}

/// `idct4_add` / `idct8_add` when all AC coefficients are zero: every output sample is
/// `(dc + 32) >> 6`, so the transform reduces to adding that to the `N`x`N` block.
pub fn idct_dc_add<T: Pixel, const N: usize>(dc: i32, dst: &mut [T], stride: usize, max: i32) {
    let v = (r_clamp::<T>(dc) + 32) >> 6;
    for i in 0..N {
        let Some(line) = dst.get_mut(i * stride..).and_then(|d| d.first_chunk_mut::<N>()) else {
            return;
        };
        for p in line {
            *p = T::clip((*p).into() + v, max);
        }
    }
}

#[inline(always)]
fn idct8_1d(d: [i32; 8]) -> [i32; 8] {
    let a0 = d[0] + d[4];
    let a4 = d[0] - d[4];
    let a2 = (d[2] >> 1) - d[6];
    let a6 = d[2] + (d[6] >> 1);
    let b0 = a0 + a6;
    let b2 = a4 + a2;
    let b4 = a4 - a2;
    let b6 = a0 - a6;
    let a1 = -d[3] + d[5] - d[7] - (d[7] >> 1);
    let a3 = d[1] + d[7] - d[3] - (d[3] >> 1);
    let a5 = -d[1] + d[7] + d[5] + (d[5] >> 1);
    let a7 = d[3] + d[5] + d[1] + (d[1] >> 1);
    let b1 = a1 + (a7 >> 2);
    let b7 = a7 - (a1 >> 2);
    let b3 = a3 + (a5 >> 2);
    let b5 = (a3 >> 2) - a5;
    [b0 + b7, b2 + b5, b4 + b3, b6 + b1, b6 - b1, b4 - b3, b2 - b5, b0 - b7]
}

/// Inverse 8x8 transform of raster-order `d` and add to `dst` (8.5.13.2): rows, then columns,
/// the column pass and reconstruction across all columns at once (they vectorise).
pub fn idct8_add<T: Pixel>(d: &[i32; 64], dst: &mut [T], stride: usize, max: i32) {
    let d: [i32; 64] = std::array::from_fn(|i| r_clamp::<T>(d[i]));
    let mut t = [[0i32; 8]; 8];
    for (row, src) in t.iter_mut().zip(d.as_chunks::<8>().0) {
        *row = idct8_1d(*src);
    }
    let mut o = [[0i32; 8]; 8];
    for j in 0..8 {
        let col = idct8_1d(std::array::from_fn(|i| t[i][j]));
        for i in 0..8 {
            o[i][j] = col[i];
        }
    }
    for (i, row) in o.iter().enumerate() {
        let Some(line) = dst.get_mut(i * stride..).and_then(|d| d.first_chunk_mut::<8>()) else {
            return;
        };
        for (p, &v) in line.iter_mut().zip(row) {
            *p = T::clip((*p).into() + ((v + 32) >> 6), max);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The straightforward per-column formulation (8.5.12.2 / 8.5.13.2) the vectorised
    /// transforms must equal.
    fn reference_add(d: &[i32], n: usize, dst: &mut [u8], stride: usize) {
        let one = |v: &[i32]| -> Vec<i32> {
            if n == 4 {
                let (e, f, g, h) = (v[0] + v[2], v[0] - v[2], (v[1] >> 1) - v[3], v[1] + (v[3] >> 1));
                vec![e + h, f + g, f - g, e - h]
            } else {
                idct8_1d(v.try_into().unwrap()).to_vec()
            }
        };
        let rows: Vec<Vec<i32>> = (0..n).map(|i| one(&d[i * n..i * n + n])).collect();
        for j in 0..n {
            let col = one(&(0..n).map(|i| rows[i][j]).collect::<Vec<_>>());
            for i in 0..n {
                let p = &mut dst[i * stride + j];
                *p = (*p as i32 + ((col[i] + 32) >> 6)).clamp(0, 255) as u8;
            }
        }
    }

    #[test]
    fn vectorised_transforms_match_reference() {
        let mut rng = 0x1234_5678_9abc_def1u64;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        for iter in 0..5000 {
            let range = [64u64, 1024, 8192, 1 << 15][iter % 4];
            let d4: [i32; 16] = std::array::from_fn(|_| (next() % (2 * range + 1)) as i32 - range as i32);
            let d8: [i32; 64] = std::array::from_fn(|_| (next() % (2 * range + 1)) as i32 - range as i32);
            let base: Vec<u8> = (0..24 * 8).map(|_| next() as u8).collect();
            let (mut a, mut b) = (base.clone(), base.clone());
            idct4_add(&d4, &mut a[3..], 24, 255);
            reference_add(&d4, 4, &mut b[3..], 24);
            assert_eq!(a, b, "4x4 iteration {iter}");
            let (mut a, mut b) = (base.clone(), base);
            idct8_add(&d8, &mut a[5..], 24, 255);
            reference_add(&d8, 8, &mut b[5..], 24);
            assert_eq!(a, b, "8x8 iteration {iter}");
        }
    }

    #[test]
    fn idct4_dc_only_matches_shortcut() {
        let mut d = [0i32; 16];
        d[0] = 640; // -> +10 everywhere
        let mut a = [100u8; 16];
        let mut b = [100u8; 16];
        idct4_add(&d, &mut a, 4, 255);
        idct_dc_add::<u8, 4>(640, &mut b, 4, 255);
        assert_eq!(a, b);
        assert!(a.iter().all(|&v| v == 110));
    }

    #[test]
    fn dc_shortcut_matches_full_transforms() {
        let mut rng = 0x0bad_cafe_dead_beefu64;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        for iter in 0..5000 {
            let range = [64u64, 1024, 8192, 1 << 15][iter % 4];
            let dc = (next() % (2 * range + 1)) as i32 - range as i32;
            let base: Vec<u8> = (0..24 * 8).map(|_| next() as u8).collect();
            let mut d4 = [0i32; 16];
            d4[0] = dc;
            let (mut a, mut b) = (base.clone(), base.clone());
            idct4_add(&d4, &mut a[3..], 24, 255);
            idct_dc_add::<u8, 4>(dc, &mut b[3..], 24, 255);
            assert_eq!(a, b, "4x4 iteration {iter}");
            let mut d8 = [0i32; 64];
            d8[0] = dc;
            let (mut a, mut b) = (base.clone(), base);
            idct8_add(&d8, &mut a[5..], 24, 255);
            idct_dc_add::<u8, 8>(dc, &mut b[5..], 24, 255);
            assert_eq!(a, b, "8x8 iteration {iter}");
        }
    }

    #[test]
    fn idct4_hand_example() {
        // d = [[64, 64, 0, 0], 0...]: row0: e=64,f=64,g=32,h=64 -> [128, 96, 32, 0]; columns: each col only row0 set
        // col j: e=f=t0j, g=0, h=0 -> all rows = t0j. Result (t+32)>>6 = [2, 2, 1, 0] for every row.
        let mut d = [0i32; 16];
        d[0] = 64;
        d[1] = 64;
        let mut out = [0u8; 16];
        idct4_add(&d, &mut out, 4, 255);
        for i in 0..4 {
            assert_eq!(&out[i * 4..i * 4 + 4], &[2, 2, 1, 0]);
        }
    }

    #[test]
    fn idct8_dc() {
        let mut d = [0i32; 64];
        d[0] = 64 * 5;
        let mut out = [10u8; 64];
        idct8_add(&d, &mut out, 8, 255);
        assert!(out.iter().all(|&v| v == 15));
    }

    #[test]
    fn luma_dc_flat() {
        // single DC coefficient spreads equally to all 16 blocks
        let mut c = [0i32; 16];
        c[0] = 4;
        luma_dc_dequant(&mut c, 36, 16 * 16);
        assert!(c.iter().all(|&v| v == 4 * 256));
    }

    #[test]
    fn chroma_dc() {
        let mut c = [1, 0, 0, 0];
        chroma_dc_dequant_420(&mut c, 6, 16 * 16);
        // f = [1,1,1,1] -> ((1*256) << 1) >> 5 = 16
        assert_eq!(c, [16, 16, 16, 16]);
    }

    #[test]
    fn scale_functions() {
        assert_eq!(Dequant::new4(24).apply(2, 160), 2 * 160);
        assert_eq!(Dequant::new4(12).apply(2, 160), (2 * 160 + 2) >> 2);
        assert_eq!(Dequant::new8(36).apply(1, 320), 320);
        assert_eq!(Dequant::new8(30).apply(1, 320), (320 + 1) >> 1);
    }

    /// The 8.5.12.1 / 8.5.13.1 formulas, per coefficient.
    #[test]
    fn dequant_matches_spec_formulas() {
        for qp in 0..52 {
            let (d4, d8) = (Dequant::new4(qp), Dequant::new8(qp));
            for c in [-2047, -300, -17, -1, 1, 2, 5, 64, 1000, 2047] {
                for ls in [10, 16, 25, 160, 288, 2880, 18 * 255] {
                    let want4 = if qp >= 24 { (c * ls) << (qp / 6 - 4) } else { (c * ls + (1 << (3 - qp / 6))) >> (4 - qp / 6) };
                    let want8 = if qp >= 36 { (c * ls) << (qp / 6 - 6) } else { (c * ls + (1 << (5 - qp / 6))) >> (6 - qp / 6) };
                    assert_eq!(d4.apply(c, ls), want4, "4x4 qp {qp} c {c} ls {ls}");
                    assert_eq!(d8.apply(c, ls), want8, "8x8 qp {qp} c {c} ls {ls}");
                }
            }
        }
    }

    /// Corrupt streams can carry huge coefficient levels: dequantisation wraps (as release
    /// builds always did) instead of panicking with "attempt to multiply with overflow" in
    /// debug builds (found by mutation fuzzing an H.264 transport stream).
    /// The same wrapping dequantisation hands the inverse transforms any i32 coefficient, and
    /// their butterflies add in plain i32: `i32::MAX + i32::MAX` panicked a debug build. The
    /// spec leaves the transforms' output unspecified when a dequantised value falls outside
    /// −2^15..2^15−1 (8.5.12.1, 8.5.13.1), so those inputs are clamped to that range —
    /// bit-exact for every stream inside it — instead of panicking.
    #[test]
    fn huge_coefficients_are_clamped_to_the_spec_r_range() {
        assert_eq!(r_clamp::<u8>(-32769), -32768);
        assert_eq!(r_clamp::<u8>(-32768), -32768);
        assert_eq!(r_clamp::<u8>(32767), 32767);
        assert_eq!(r_clamp::<u8>(32768), 32767);
        let clamp = |v: i32| v.clamp(-(1 << 15), (1 << 15) - 1);
        for d in [[i32::MAX; 16], [i32::MIN; 16], std::array::from_fn(|i| if i % 2 == 0 { i32::MIN } else { i32::MAX })] {
            let clamped = std::array::from_fn(|i| clamp(d[i]));
            let (mut a, mut b) = ([0u8; 64], [0u8; 64]);
            idct4_add(&d, &mut a, 8, 255);
            idct4_add(&clamped, &mut b, 8, 255);
            assert_eq!(a, b, "idct4 of extremes equals idct4 of the spec range");
        }
        for d in [[i32::MIN; 64], [i32::MAX; 64]] {
            let clamped = std::array::from_fn(|i| clamp(d[i]));
            let (mut a, mut b) = ([0u8; 64], [0u8; 64]);
            idct8_add(&d, &mut a, 8, 255);
            idct8_add(&clamped, &mut b, 8, 255);
            assert_eq!(a, b, "idct8 of extremes equals idct8 of the spec range");
        }
    }

    #[test]
    fn huge_levels_dequantise_without_overflow_panics() {
        let mut c = [i32::MAX / 2, i32::MAX / 3, -i32::MAX / 2, 7];
        chroma_dc_dequant_420(&mut c, 51, 16 * 25);
        let _ = Dequant::new4(51).apply(i32::MAX, 16 * 25);
        let _ = Dequant::new4(0).apply(i32::MAX, 16 * 25);
        let _ = Dequant::new8(51).apply(i32::MIN, 16 * 25);
        let _ = Dequant::new8(0).apply(i32::MIN, 16 * 25);
    }

    /// The 4:2:2 chroma DC path as the specification writes it: the levels to the 4x2 array c by
    /// the raster scan of 8-330, f = A c B with the matrices of 8-325, then the scaling of
    /// 8-327..8-329 (qPDC = QP'C + 3; in 8-328 the shift uses qPDC like 8-329, as the reference
    /// decoders do).
    fn chroma_dc_422_by_matrices(levels: &[i32; 8], qp_dc: i32, ls: i32) -> [i32; 8] {
        const A: [[i64; 4]; 4] = [[1, 1, 1, 1], [1, 1, -1, -1], [1, -1, -1, 1], [1, -1, 1, -1]];
        const B: [[i64; 2]; 2] = [[1, 1], [1, -1]];
        let l = levels.map(i64::from);
        let c = [[l[0], l[2]], [l[1], l[5]], [l[3], l[6]], [l[4], l[7]]];
        let mut out = [0; 8];
        for i in 0..4 {
            for j in 0..2 {
                let f: i64 = (0..4).flat_map(|k| (0..2).map(move |m| (k, m))).map(|(k, m)| A[i][k] * c[k][m] * B[m][j]).sum();
                let (qp, ls) = (i64::from(qp_dc), i64::from(ls));
                let dc = if qp >= 36 { (f * ls) << (qp / 6 - 6) } else { (f * ls + (1 << (5 - qp / 6))) >> (6 - qp / 6) };
                out[2 * i + j] = dc as i32;
            }
        }
        out
    }

    /// One DC level c00 = 1 spreads to every entry of f; at qPDC 33 with the flat LevelScale of
    /// qPDC % 6 = 3 (16 x 14) each scaled value is (224 + 1) >> 1.
    #[test]
    fn chroma_dc_422_single_level() {
        assert_eq!(chroma_dc_dequant_422(&[1, 0, 0, 0, 0, 0, 0, 0], 33, 16 * 14), [112; 8]);
        // c10 = 1 (level 1): f = rows of A's second column [1, 1, -1, -1] in both columns
        assert_eq!(chroma_dc_dequant_422(&[0, 1, 0, 0, 0, 0, 0, 0], 33, 16 * 14), [112, 112, 112, 112, -112, -112, -112, -112]);
    }

    /// The decoder's 4:2:2 chroma DC path equals the matrix form for random levels at every qPDC
    /// of 8- to 10-bit streams (3..=66) and both branches of the scaling.
    #[test]
    fn chroma_dc_422_matches_the_matrix_form() {
        let mut seed = 7u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 8
        };
        for qp_dc in 3..=66 {
            for _ in 0..50 {
                let levels: [i32; 8] = std::array::from_fn(|_| (next() % 2001) as i32 - 1000);
                let ls = 16 * (10 + (next() % 16) as i32);
                assert_eq!(
                    chroma_dc_dequant_422(&levels, qp_dc, ls),
                    chroma_dc_422_by_matrices(&levels, qp_dc, ls),
                    "qPDC {qp_dc} levels {levels:?}"
                );
            }
        }
    }
}
