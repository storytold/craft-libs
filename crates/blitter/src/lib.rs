//! `craft-blitter`: CPU raster blending and Porter-Duff compositing for the Craft apps.
//!
//! Covers in-place slice blitting and single-pixel compositing across `RGBA8` (`&mut [u8]`),
//! `RGBA16` (`&mut [u16]`), and `RGBA32F` (`&mut [[f32; 4]]`), with:
//! - 32 documented blend modes from W3C Compositing and Blending Level 1, ISO 32000-1 / PDF
//!   Blend Modes, Khronos `GL_NV_blend_equation_advanced` / `VG_KHR_advanced_blending`, Adobe's
//!   public Blending Modes reference, Pegtop Blend Modes, and Paint.NET's Blend Modes reference.
//! - Straight (unassociated) and premultiplied (associated) alpha conventions ([`AlphaMode`]).
//! - Porter-Duff `source-over` and `source-atop` compositing operators ([`CompositeOp`]).
//! - Fixed-point integer fast paths for `RGBA8` and `RGBA16` with deterministic nearest-integer
//!   rounding.
//! - Safe 8-pixel Structure-of-Arrays (SoA) chunked auto-vectorization (`slice::as_chunks::<8>()`)
//!   with an exact IEEE-754 scalar fallback and optional Rayon parallelization (default-on
//!   `parallel` feature).
//! - `#![forbid(unsafe_code)]`, zero panics on malformed or mismatched slices, zero heap
//!   allocations on serial paths (and on parallel paths once Rayon's global pool is initialized),
//!   and `wasm32-unknown-unknown` support.
//!
//! Spatial dithering (`Dissolve`) and layer-tree group scoping (`PassThrough`) stay in each
//! application's compositor.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod blend;
mod fixed;
mod float;
mod simd;

/// Separable and non-separable color blend modes.
///
/// Each variant's mathematical definition is cited by URL on its corresponding kernel in
/// [`crate::blend`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
pub enum BlendMode {
    #[default]
    Normal,
    Darken,
    Multiply,
    ColorBurn,
    LinearBurn,
    DarkerColor,
    Lighten,
    Screen,
    ColorDodge,
    LinearDodge,
    LighterColor,
    Overlay,
    SoftLight,
    HardLight,
    VividLight,
    LinearLight,
    PinLight,
    HardMix,
    Difference,
    Exclusion,
    Subtract,
    Divide,
    Hue,
    Saturation,
    Color,
    Luminosity,
    Reflect,
    Glow,
    Negation,
    Xor,
    ClassicColorBurn,
    ClassicColorDodge,
}

impl BlendMode {
    /// The 16 blend modes defined in W3C Compositing and Blending Level 1 (§10):
    /// <https://www.w3.org/TR/compositing-1/#blending>
    pub const W3C_MODES: [BlendMode; 16] = [
        BlendMode::Normal,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::Darken,
        BlendMode::Lighten,
        BlendMode::ColorDodge,
        BlendMode::ColorBurn,
        BlendMode::HardLight,
        BlendMode::SoftLight,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
    ];

    /// The 26 non-spatial Adobe layer blend modes (excluding `Dissolve` and `PassThrough`, which
    /// are spatial/tree operations owned by each app).
    pub const LAYER_MODES: [BlendMode; 26] = [
        BlendMode::Normal,
        BlendMode::Darken,
        BlendMode::Multiply,
        BlendMode::ColorBurn,
        BlendMode::LinearBurn,
        BlendMode::DarkerColor,
        BlendMode::Lighten,
        BlendMode::Screen,
        BlendMode::ColorDodge,
        BlendMode::LinearDodge,
        BlendMode::LighterColor,
        BlendMode::Overlay,
        BlendMode::SoftLight,
        BlendMode::HardLight,
        BlendMode::VividLight,
        BlendMode::LinearLight,
        BlendMode::PinLight,
        BlendMode::HardMix,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Subtract,
        BlendMode::Divide,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
    ];

    /// Every [`BlendMode`] variant supported by `craft-blitter`.
    pub const ALL: [BlendMode; 32] = [
        BlendMode::Normal,
        BlendMode::Darken,
        BlendMode::Multiply,
        BlendMode::ColorBurn,
        BlendMode::LinearBurn,
        BlendMode::DarkerColor,
        BlendMode::Lighten,
        BlendMode::Screen,
        BlendMode::ColorDodge,
        BlendMode::LinearDodge,
        BlendMode::LighterColor,
        BlendMode::Overlay,
        BlendMode::SoftLight,
        BlendMode::HardLight,
        BlendMode::VividLight,
        BlendMode::LinearLight,
        BlendMode::PinLight,
        BlendMode::HardMix,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Subtract,
        BlendMode::Divide,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
        BlendMode::Reflect,
        BlendMode::Glow,
        BlendMode::Negation,
        BlendMode::Xor,
        BlendMode::ClassicColorBurn,
        BlendMode::ClassicColorDodge,
    ];

    /// Returns `true` if this blend mode evaluates each color channel independently.
    #[inline]
    pub const fn is_separable(self) -> bool {
        !self.is_non_separable()
    }

    /// Returns `true` if this blend mode requires all three RGB channels together.
    #[inline]
    pub const fn is_non_separable(self) -> bool {
        matches!(
            self,
            BlendMode::DarkerColor | BlendMode::LighterColor | BlendMode::Hue | BlendMode::Saturation | BlendMode::Color | BlendMode::Luminosity
        )
    }
}

/// Alpha representation of source and destination buffers.
///
/// Reference: W3C Compositing and Blending Level 1, §5 (Simple alpha compositing):
/// <https://www.w3.org/TR/compositing-1/#simplealphacompositing>
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
pub enum AlphaMode {
    /// Straight (unassociated) alpha: RGB channels store un-premultiplied color values in
    /// `[0, 1]` (`0..=255` for `RGBA8`, `0..=65535` for `RGBA16`).
    #[default]
    Straight,
    /// Premultiplied (associated) alpha: RGB channels store `color * alpha`.
    Premultiplied,
}

/// Porter-Duff compositing operator combined with color blending.
///
/// Reference:
/// - W3C Compositing and Blending Level 1, §9.1.2 (`source-over`) & §9.1.6 (`source-atop`), and
///   §10 (General Formula for Compositing and Blending):
///   <https://www.w3.org/TR/compositing-1/>
/// - W3C SVG Compositing Specification (`comp-op: src-over`, `comp-op: src-atop`):
///   <https://www.w3.org/TR/SVGCompositing/>
/// - Khronos `GL_NV_blend_equation_advanced`, Table X.1 (`(X, Y, Z)` weights):
///   <https://registry.khronos.org/OpenGL/extensions/NV/NV_blend_equation_advanced.txt>
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
pub enum CompositeOp {
    /// Porter-Duff `source-over` (`(X, Y, Z) = (1, 1, 1)`):
    /// `ao = as + ab * (1 - as)` and
    /// `ao * Co = (1 - as) * ab * Cb + (1 - ab) * as * Cs + as * ab * B(Cb, Cs)`.
    #[default]
    SourceOver,
    /// Porter-Duff `source-atop` (`(X, Y, Z) = (1, 0, 1)`), preserving destination alpha (used
    /// for alpha-locked painting and clipping masks):
    /// `ao = ab` and `ao * Co = (1 - as) * ab * Cb + as * ab * B(Cb, Cs)`.
    SourceAtop,
}

// ---- Public Slice & Pixel Blitting APIs ----

/// Configuration for [`blit_rgba8`], [`blit_rgba16`], [`blit_rgba32f`], and [`composite`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct BlitOptions {
    /// Color blend mode (default: [`BlendMode::Normal`]).
    pub mode: BlendMode,
    /// Layer opacity in `[0.0, 1.0]` (`NaN` or `<= 0.0` is a no-op; default: `1.0`).
    pub opacity: f32,
    /// Alpha storage convention of both `dst` and `src` (default: [`AlphaMode::Straight`]).
    pub alpha_mode: AlphaMode,
    /// Porter-Duff compositing operator (default: [`CompositeOp::SourceOver`]).
    pub op: CompositeOp,
    /// When `true` on `RGBA32F` surfaces, unbounded modes (`LinearDodge`, `Divide`, and
    /// non-separable W3C modes) do not clamp positive channel values at `1.0` (default: `false`).
    pub hdr: bool,
}

impl Default for BlitOptions {
    #[inline]
    fn default() -> Self {
        Self::new(BlendMode::Normal, 1.0)
    }
}

impl BlitOptions {
    /// Creates options for straight-alpha `SourceOver` SDR compositing with `mode` and `opacity`.
    #[inline]
    pub const fn new(mode: BlendMode, opacity: f32) -> Self {
        Self { mode, opacity, alpha_mode: AlphaMode::Straight, op: CompositeOp::SourceOver, hdr: false }
    }

    /// Sets the [`AlphaMode`] convention.
    #[inline]
    pub const fn with_alpha_mode(mut self, alpha_mode: AlphaMode) -> Self {
        self.alpha_mode = alpha_mode;
        self
    }

    /// Sets the [`CompositeOp`] operator.
    #[inline]
    pub const fn with_op(mut self, op: CompositeOp) -> Self {
        self.op = op;
        self
    }

    /// Enables or disables unbounded HDR handling for `RGBA32F` paths.
    #[inline]
    pub const fn with_hdr(mut self, hdr: bool) -> Self {
        self.hdr = hdr;
        self
    }
}

/// Blits an `RGBA8` source slice into `dst` according to `opts` using fixed-point integer math.
///
/// Clamps to `min(dst.len() / 4, src.len() / 4)` whole pixels without panicking.
pub fn blit_rgba8(dst: &mut [u8], src: &[u8], opts: BlitOptions) {
    let num_pixels = (dst.len() / 4).min(src.len() / 4);
    if num_pixels == 0 {
        return;
    }
    let total_bytes = num_pixels * 4;
    let dst_slice = &mut dst[..total_bytes];
    let src_slice = &src[..total_bytes];

    #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
    if num_pixels >= simd::PAR_THRESHOLD {
        use rayon::prelude::{IndexedParallelIterator, ParallelIterator, ParallelSlice, ParallelSliceMut};
        const CHUNK_BYTES: usize = simd::PAR_THRESHOLD * 4;
        dst_slice.par_chunks_mut(CHUNK_BYTES).zip(src_slice.par_chunks(CHUNK_BYTES)).for_each(|(d, s)| {
            fixed::blit_rgba8_fixed(d, s, opts);
        });
        return;
    }

    fixed::blit_rgba8_fixed(dst_slice, src_slice, opts);
}

/// Blits an `RGBA16` source slice into `dst` according to `opts` using fixed-point integer math.
///
/// Clamps to `min(dst.len() / 4, src.len() / 4)` whole pixels without panicking.
pub fn blit_rgba16(dst: &mut [u16], src: &[u16], opts: BlitOptions) {
    let num_pixels = (dst.len() / 4).min(src.len() / 4);
    if num_pixels == 0 {
        return;
    }
    let total_words = num_pixels * 4;
    let dst_slice = &mut dst[..total_words];
    let src_slice = &src[..total_words];

    #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
    if num_pixels >= simd::PAR_THRESHOLD {
        use rayon::prelude::{IndexedParallelIterator, ParallelIterator, ParallelSlice, ParallelSliceMut};
        const CHUNK_WORDS: usize = simd::PAR_THRESHOLD * 4;
        dst_slice.par_chunks_mut(CHUNK_WORDS).zip(src_slice.par_chunks(CHUNK_WORDS)).for_each(|(d, s)| {
            fixed::blit_rgba16_fixed(d, s, opts);
        });
        return;
    }

    fixed::blit_rgba16_fixed(dst_slice, src_slice, opts);
}

/// Blits an `RGBA32F` source slice into `dst` according to `opts`.
pub fn blit_rgba32f(dst: &mut [[f32; 4]], src: &[[f32; 4]], opts: BlitOptions) {
    let n = dst.len().min(src.len());
    if n == 0 {
        return;
    }
    let dst_slice = &mut dst[..n];
    let src_slice = &src[..n];

    #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
    if n >= simd::PAR_THRESHOLD {
        use rayon::prelude::{IndexedParallelIterator, ParallelIterator, ParallelSlice, ParallelSliceMut};
        dst_slice.par_chunks_mut(simd::PAR_THRESHOLD).zip(src_slice.par_chunks(simd::PAR_THRESHOLD)).for_each(|(d, s)| {
            float::blit_rgba32f_serial(d, s, opts);
        });
        return;
    }

    float::blit_rgba32f_serial(dst_slice, src_slice, opts);
}

/// Composites a single `RGBA32F` `source` pixel over `backdrop` according to `opts`.
#[inline]
pub fn composite(backdrop: [f32; 4], source: [f32; 4], opts: BlitOptions) -> [f32; 4] {
    float::composite_pixel(backdrop, source, opts)
}
