//! Safe 8-pixel Structure-of-Arrays (SoA) chunked auto-vectorization for `RGBA32F` spans.
//!
//! # Vectorization Design (`#![forbid(unsafe_code)]`)
//! The workspace forbids `unsafe` (`[workspace.lints.rust] unsafe_code = "forbid"` in `Cargo.toml`
//! and `AGENTS.md`), and targets stable Rust (`edition = "2024"`). Rather than architecture-specific
//! `std::arch` intrinsics, this module transposes fixed 8-pixel chunks (`slice::as_chunks::<8>()`)
//! on the stack from Array-of-Structures (`[[f32; 4]; 8]`) into Structure-of-Arrays (`[f32; 8]` per
//! channel) with branchless inner loops so LLVM emits packed vector instructions (`SSE`/`AVX` on
//! `x86_64`, `NEON` on `aarch64`, `simd128` on `wasm32` when enabled).
//!
//! Every expression in [`normal_lanes`] and [`separable_blend_lanes`] matches the IEEE-754
//! operation tree of [`crate::float::composite_f32`], and tail pixels (`len % 8`) run through
//! [`crate::float::composite_f32`]. Rust does not fuse `+`/`*` into FMA on `f32`, so the chunked
//! path and [`crate::float::blit_rgba32f_scalar`] produce bit-identical IEEE-754 outputs across
//! CPUs.
//!
//! Provenance: [`normal_lanes`] is adapted from `storytold/photocraft`
//! (`crates/compose/src/psblend.rs`, MIT OR Apache-2.0; see root `NOTICE`) and generalized in
//! [`separable_blend_lanes`] to 9 additional separable modes.

use crate::BlendMode;

/// Number of `RGBA32F` pixels processed per SoA vector chunk (`8 * f32 = 256 bits`).
const LANES: usize = 8;

/// Minimum pixel count before `parallel` entry points split work across Rayon (`4096` pixels).
#[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
pub(crate) const PAR_THRESHOLD: usize = 4096;

/// Stack conversion from Array-of-Structures (`[[f32; 4]; 8]`) to Structure-of-Arrays (`[f32; 8]` x 4).
#[inline(always)]
fn transpose_from_aos(p: &[[f32; 4]; LANES]) -> ([f32; LANES], [f32; LANES], [f32; LANES], [f32; LANES]) {
    let r = std::array::from_fn(|i| p[i][0]);
    let g = std::array::from_fn(|i| p[i][1]);
    let b = std::array::from_fn(|i| p[i][2]);
    let a = std::array::from_fn(|i| p[i][3]);
    (r, g, b, a)
}

/// Vectorized straight-alpha `Normal` `source-over` blend over an 8-pixel block (`W3C` §5 / §9.1.2).
#[inline]
fn normal_lanes(b: &mut [[f32; 4]; LANES], s: &[[f32; 4]; LANES], opacity: f32) {
    let (b0, b1, b2, ab) = transpose_from_aos(b);
    let (s0, s1, s2, s3) = transpose_from_aos(s);
    let as_: [f32; LANES] = std::array::from_fn(|i| s3[i] * opacity);
    let kb: [f32; LANES] = std::array::from_fn(|i| ab[i] * (1.0 - as_[i]));
    let ao: [f32; LANES] = std::array::from_fn(|i| as_[i] + kb[i]);
    let inv: [f32; LANES] = std::array::from_fn(|i| if ao[i] > 0.0 { 1.0 / ao[i] } else { 0.0 });
    for (i, dst) in b.iter_mut().enumerate() {
        let mix =
            [(kb[i] * b0[i] + as_[i] * s0[i]) * inv[i], (kb[i] * b1[i] + as_[i] * s1[i]) * inv[i], (kb[i] * b2[i] + as_[i] * s2[i]) * inv[i], ao[i]];
        let keep = (s3[i].is_nan() || s3[i] <= 0.0) | (as_[i].is_nan() || as_[i] <= 0.0);
        let gone = ao[i].is_nan() || ao[i] <= 0.0;
        *dst = if keep {
            *dst
        } else if gone {
            [0.0; 4]
        } else {
            mix
        };
    }
}

/// Vectorized straight-alpha `source-over` separable blend over an 8-pixel block (`W3C` §10):
/// `Co = ((1 - as) * ab * Cb + (1 - ab) * as * Cs + as * ab * B(Cb, Cs)) / ao`.
#[inline(always)]
fn separable_blend_lanes<F>(b: &mut [[f32; 4]; LANES], s: &[[f32; 4]; LANES], opacity: f32, blend_fn: F)
where
    F: Fn([f32; LANES], [f32; LANES]) -> [f32; LANES],
{
    let (b0, b1, b2, ab) = transpose_from_aos(b);
    let (s0, s1, s2, s3) = transpose_from_aos(s);

    let as_: [f32; LANES] = std::array::from_fn(|i| s3[i] * opacity);
    let wb: [f32; LANES] = std::array::from_fn(|i| (1.0 - as_[i]) * ab[i]);
    let ws: [f32; LANES] = std::array::from_fn(|i| (1.0 - ab[i]) * as_[i]);
    let wbs: [f32; LANES] = std::array::from_fn(|i| as_[i] * ab[i]);
    let ao: [f32; LANES] = std::array::from_fn(|i| as_[i] + wb[i]);
    let inv: [f32; LANES] = std::array::from_fn(|i| if ao[i] > 0.0 { 1.0 / ao[i] } else { 0.0 });

    let br = blend_fn(b0, s0);
    let bg = blend_fn(b1, s1);
    let bb = blend_fn(b2, s2);

    for (i, dst) in b.iter_mut().enumerate() {
        let mix = [
            (wb[i] * b0[i] + ws[i] * s0[i] + wbs[i] * br[i]) * inv[i],
            (wb[i] * b1[i] + ws[i] * s1[i] + wbs[i] * bg[i]) * inv[i],
            (wb[i] * b2[i] + ws[i] * s2[i] + wbs[i] * bb[i]) * inv[i],
            ao[i],
        ];
        let keep = (s3[i].is_nan() || s3[i] <= 0.0) | (as_[i].is_nan() || as_[i] <= 0.0);
        let gone = ao[i].is_nan() || ao[i] <= 0.0;
        *dst = if keep {
            *dst
        } else if gone {
            [0.0; 4]
        } else {
            mix
        };
    }
}

/// Vectorized `Multiply` blend over 8 pixels (`W3C` §10.1.2).
#[inline]
fn multiply_lanes(b: &mut [[f32; 4]; LANES], s: &[[f32; 4]; LANES], opacity: f32) {
    separable_blend_lanes(b, s, opacity, |cb, cs| std::array::from_fn(|i| cb[i] * cs[i]));
}

/// Vectorized `Screen` blend over 8 pixels (`W3C` §10.1.3).
#[inline]
fn screen_lanes(b: &mut [[f32; 4]; LANES], s: &[[f32; 4]; LANES], opacity: f32) {
    separable_blend_lanes(b, s, opacity, |cb, cs| std::array::from_fn(|i| cb[i] + cs[i] - cb[i] * cs[i]));
}

/// Vectorized `LinearDodge` (Add) blend over 8 pixels (`Khronos` `LINEARDODGE_NV` / `PLUS_NV`).
#[inline]
fn add_lanes(b: &mut [[f32; 4]; LANES], s: &[[f32; 4]; LANES], opacity: f32, hdr: bool) {
    if hdr {
        separable_blend_lanes(b, s, opacity, |cb, cs| std::array::from_fn(|i| (cb[i] + cs[i]).min(f32::MAX)));
    } else {
        separable_blend_lanes(b, s, opacity, |cb, cs| std::array::from_fn(|i| (cb[i] + cs[i]).min(1.0)));
    }
}

/// Vectorized `Darken` blend over 8 pixels (`W3C` §10.1.5).
#[inline]
fn darken_lanes(b: &mut [[f32; 4]; LANES], s: &[[f32; 4]; LANES], opacity: f32) {
    separable_blend_lanes(b, s, opacity, |cb, cs| std::array::from_fn(|i| cb[i].min(cs[i])));
}

/// Vectorized `Lighten` blend over 8 pixels (`W3C` §10.1.6).
#[inline]
fn lighten_lanes(b: &mut [[f32; 4]; LANES], s: &[[f32; 4]; LANES], opacity: f32) {
    separable_blend_lanes(b, s, opacity, |cb, cs| std::array::from_fn(|i| cb[i].max(cs[i])));
}

/// Vectorized `Difference` blend over 8 pixels (`W3C` §10.1.11).
#[inline]
fn difference_lanes(b: &mut [[f32; 4]; LANES], s: &[[f32; 4]; LANES], opacity: f32) {
    separable_blend_lanes(b, s, opacity, |cb, cs| std::array::from_fn(|i| (cb[i] - cs[i]).abs()));
}

/// Vectorized `LinearBurn` blend over 8 pixels (`Khronos` `LINEARBURN_NV`).
#[inline]
fn linear_burn_lanes(b: &mut [[f32; 4]; LANES], s: &[[f32; 4]; LANES], opacity: f32) {
    separable_blend_lanes(b, s, opacity, |cb, cs| std::array::from_fn(|i| (cb[i] + cs[i] - 1.0).max(0.0)));
}

/// Vectorized `Exclusion` blend over 8 pixels (`W3C` §10.1.12).
#[inline]
fn exclusion_lanes(b: &mut [[f32; 4]; LANES], s: &[[f32; 4]; LANES], opacity: f32) {
    separable_blend_lanes(b, s, opacity, |cb, cs| std::array::from_fn(|i| cb[i] + cs[i] - 2.0 * cb[i] * cs[i]));
}

/// Vectorized `Subtract` blend over 8 pixels (`Khronos` `MINUS_CLAMPED_NV`).
#[inline]
fn subtract_lanes(b: &mut [[f32; 4]; LANES], s: &[[f32; 4]; LANES], opacity: f32) {
    separable_blend_lanes(b, s, opacity, |cb, cs| std::array::from_fn(|i| (cb[i] - cs[i]).max(0.0)));
}

/// Returns `true` if `mode` has a branchless 8-lane SoA kernel in this module.
#[inline]
const fn supports_lanes(mode: BlendMode) -> bool {
    matches!(
        mode,
        BlendMode::Normal
            | BlendMode::Multiply
            | BlendMode::Screen
            | BlendMode::LinearDodge
            | BlendMode::Darken
            | BlendMode::Lighten
            | BlendMode::Difference
            | BlendMode::LinearBurn
            | BlendMode::Exclusion
            | BlendMode::Subtract
    )
}

/// Dispatches an 8-pixel block for supported separable modes, returning `false` otherwise.
#[inline]
fn blend_lanes(b: &mut [[f32; 4]; LANES], s: &[[f32; 4]; LANES], mode: BlendMode, opacity: f32, hdr: bool) -> bool {
    match mode {
        BlendMode::Normal => normal_lanes(b, s, opacity),
        BlendMode::Multiply => multiply_lanes(b, s, opacity),
        BlendMode::Screen => screen_lanes(b, s, opacity),
        BlendMode::LinearDodge => add_lanes(b, s, opacity, hdr),
        BlendMode::Darken => darken_lanes(b, s, opacity),
        BlendMode::Lighten => lighten_lanes(b, s, opacity),
        BlendMode::Difference => difference_lanes(b, s, opacity),
        BlendMode::LinearBurn => linear_burn_lanes(b, s, opacity),
        BlendMode::Exclusion => exclusion_lanes(b, s, opacity),
        BlendMode::Subtract => subtract_lanes(b, s, opacity),
        _ => return false,
    }
    true
}

/// Serial 8-lane vectorized span runner with scalar remainder tail.
///
/// Returns `false` without mutating `dst` if `mode` is not handled by [`blend_lanes`].
pub(crate) fn composite_separable_rgb_span_serial(dst: &mut [[f32; 4]], src: &[[f32; 4]], mode: BlendMode, opacity: f32, hdr: bool) -> bool {
    if !supports_lanes(mode) {
        return false;
    }
    if opacity.is_nan() || opacity <= 0.0 {
        return true;
    }
    let opacity = opacity.min(1.0);
    let n = dst.len().min(src.len());
    let (dc, dt) = dst[..n].as_chunks_mut::<LANES>();
    let (sc, st) = src[..n].as_chunks::<LANES>();

    for (b, s) in dc.iter_mut().zip(sc) {
        blend_lanes(b, s, mode, opacity, hdr);
    }
    for (b, s) in dt.iter_mut().zip(st) {
        if s[3].is_nan() || s[3] <= 0.0 {
            continue;
        }
        *b = crate::float::composite_f32(mode, *b, *s, opacity, hdr);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{composite_separable_rgb_span_serial, supports_lanes};
    use crate::float::blit_rgba32f_scalar;
    use crate::{BlendMode, BlitOptions, blit_rgba32f};

    fn assert_bits_eq_span(a: &[[f32; 4]], b: &[[f32; 4]], ctx: &str) {
        assert_eq!(a.len(), b.len(), "{ctx}: length mismatch");
        for (i, (pa, pb)) in a.iter().zip(b).enumerate() {
            for c in 0..4 {
                assert_eq!(pa[c].to_bits(), pb[c].to_bits(), "{ctx} pixel {i} ch {c}: {pa:?} != {pb:?}");
            }
        }
    }

    #[test]
    fn simd_lanes_and_parallel_spans_are_bit_identical_to_scalar_fallback() {
        let lengths = [0usize, 1, 7, 8, 9, 15, 16, 17, 63, 64, 65, 4095, 4096, 4097, 5000];

        for &len in &lengths {
            let base_dst: Vec<[f32; 4]> = (0..len)
                .map(|i| match i % 5 {
                    0 => [0.0, 0.0, 0.0, 0.0],
                    1 => [0.25, 0.5, 0.75, 1.0],
                    2 => [0.8, 0.1, 0.4, 0.4],
                    3 => [1.5, 0.2, 2.25, 0.85],
                    _ => [0.1, 0.9, 0.3, -0.0],
                })
                .collect();
            let src: Vec<[f32; 4]> = (0..len)
                .map(|i| match i % 6 {
                    0 => [0.9, 0.2, 0.5, 0.0],
                    1 => [0.6, 0.3, 0.8, 1.0],
                    2 => [0.15, 0.85, 0.35, 0.55],
                    3 => [2.0, 0.5, 1.25, 0.7],
                    4 => [0.4, 0.4, 0.4, f32::NAN],
                    _ => [0.7, 0.2, 0.1, -0.25],
                })
                .collect();

            for mode in BlendMode::ALL {
                for hdr in [false, true] {
                    for opacity in [0.0f32, 0.37, 1.0] {
                        let opts = BlitOptions::new(mode, opacity).with_hdr(hdr);
                        let mut scalar = base_dst.clone();
                        blit_rgba32f_scalar(&mut scalar, &src, opts);

                        if supports_lanes(mode) {
                            let mut simd_serial = base_dst.clone();
                            assert!(composite_separable_rgb_span_serial(&mut simd_serial, &src, mode, opacity, hdr));
                            assert_bits_eq_span(&simd_serial, &scalar, &format!("serial {mode:?} len={len} hdr={hdr} op={opacity}"));
                        }

                        let mut public_out = base_dst.clone();
                        blit_rgba32f(&mut public_out, &src, opts);
                        assert_bits_eq_span(&public_out, &scalar, &format!("public {mode:?} len={len} hdr={hdr} op={opacity}"));
                    }
                }
            }
        }
    }
}
