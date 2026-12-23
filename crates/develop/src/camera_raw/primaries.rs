//! Fixed matrices between the linear RGB of the working spaces a document may be in.
//!
//! The measured stages read a pixel in sRGB's primaries, so a document in ProPhoto RGB or
//! Adobe RGB is converted there and back. The matrices follow from the published primaries and
//! white points: IEC 61966-2-1 (sRGB, D65), ISO 22028-2 / ROMM RGB (ProPhoto, D50), the Adobe
//! RGB (1998) Color Image Encoding (D65), with D65 adapted to D50 by the Bradford transform
//! (ICC.1 v4, Annex E), as the ICC profiles of these spaces do.

/// A row-major 3 × 3 matrix.
pub(crate) type Mat = [[f32; 3]; 3];

/// Linear sRGB to linear ProPhoto RGB, and back.
pub(crate) const SRGB_TO_PROPHOTO: Mat = [[0.529_345, 0.330_072, 0.140_580], [0.098_374, 0.873_461, 0.028_167], [0.016_883, 0.117_672, 0.865_444]];
pub(crate) const PROPHOTO_TO_SRGB: Mat =
    [[2.034_078, -0.727_334, -0.306_739], [-0.228_813, 1.231_731, -0.002_920], [-0.008_570, -0.153_286, 1.161_857]];
/// Linear Adobe RGB (1998) to linear ProPhoto RGB, and back.
pub(crate) const ADOBE_TO_PROPHOTO: Mat = [[0.740_176, 0.113_207, 0.146_618], [0.137_555, 0.833_071, 0.029_374], [0.023_607, 0.073_788, 0.902_605]];
pub(crate) const PROPHOTO_TO_ADOBE: Mat =
    [[1.389_521, -0.169_320, -0.220_201], [-0.228_813, 1.231_73, -0.002_917], [-0.017_637, -0.096_265, 1.113_902]];

/// `m` times the column `v`.
pub(crate) fn mat(m: &Mat, v: [f32; 3]) -> [f32; 3] {
    m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_pair_is_an_inverse_and_keeps_white() {
        for (to, back) in [(SRGB_TO_PROPHOTO, PROPHOTO_TO_SRGB), (ADOBE_TO_PROPHOTO, PROPHOTO_TO_ADOBE)] {
            let white = mat(&to, [1.0; 3]);
            assert!(white.iter().all(|v| (v - 1.0).abs() < 1e-3), "{white:?}");
            for c in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.3, 0.6, 0.1]] {
                let r = mat(&back, mat(&to, c));
                assert!((0..3).all(|k| (r[k] - c[k]).abs() < 1e-4), "{c:?} -> {r:?}");
            }
        }
    }
}
