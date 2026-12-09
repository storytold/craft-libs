//! Partial Fill transfers on premultiplied pixels, independent of layer storage and effects.
//!
//! Unlike opacity, Fill changes the transfer of eight blend families. Hosts map their own
//! mode identifiers to [`FillMode`], retain their established full-Fill compositor, and decide
//! whether the document uses integer-depth or HDR arithmetic. This crate does not quantize
//! pixels or decide how a host orders styles, mattes, coverage and layer opacity.
//!
//! Based on Storytold EffectCraft's Fill transfer. Hard Mix uses wider intermediate precision near full Fill.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

/// Blend families whose partial Fill changes the transfer instead of only source opacity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FillMode {
    ColorBurn,
    LinearBurn,
    ColorDodge,
    /// Also called Add. Integer documents clip the transfer before source coverage applies.
    LinearDodge,
    VividLight,
    LinearLight,
    HardMix,
    Difference,
}

/// Arithmetic options for the compositor that owns the pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FillOptions {
    hdr: bool,
}

impl FillOptions {
    /// Clip the Add transfer before source coverage, as in integer-depth documents.
    pub const INTEGER: Self = Self { hdr: false };

    /// Preserve over-range Add values for HDR compositing.
    pub const HDR: Self = Self { hdr: true };
}

impl FillMode {
    fn supports_hdr(self) -> bool {
        matches!(self, Self::ColorBurn | Self::LinearBurn | Self::LinearDodge | Self::Difference)
    }
}

fn burn(cb: f32, cs: f32) -> f32 {
    if cb >= 1.0 {
        1.0
    } else if cs <= 0.0 {
        0.0
    } else {
        1.0 - ((1.0 - cb) / cs).min(1.0)
    }
}

fn dodge(cb: f32, cs: f32) -> f32 {
    if cb <= 0.0 {
        0.0
    } else if cs >= 1.0 {
        1.0
    } else {
        (cb / (1.0 - cs)).min(1.0)
    }
}

fn channel(mode: FillMode, cb: f32, cs: f32) -> f32 {
    match mode {
        FillMode::ColorBurn => burn(cb, cs),
        FillMode::LinearBurn => (cb + cs - 1.0).max(0.0),
        FillMode::ColorDodge => dodge(cb, cs),
        FillMode::LinearDodge => cb + cs,
        FillMode::VividLight => {
            if cs <= 0.5 {
                burn(cb, 2.0 * cs)
            } else {
                dodge(cb, 2.0 * (cs - 0.5))
            }
        }
        FillMode::LinearLight => (cb + 2.0 * cs - 1.0).clamp(0.0, 1.0),
        FillMode::Difference => (cb - cs).abs(),
        // Hard Mix's partial transfer is evaluated directly in `partial_pixel`.
        FillMode::HardMix => {
            if cb + cs >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
    }
}

/// Composite partial Fill on a premultiplied source and backdrop.
///
/// `src` includes source coverage and layer opacity, but not Fill. `fill` is clamped to
/// `[0, 1]`. NaN acts like zero Fill and leaves the backdrop unchanged. Negative infinity
/// clamps to zero and positive infinity to full Fill. At full Fill this returns `None`: use the host's existing full-Fill blend path,
/// preserving its rounding, legacy modes and endpoint behavior without unpremultiplication.
/// Other Fill values return the premultiplied result, including zero Fill (`dst`).
///
/// `FillOptions::INTEGER` clips the Linear Dodge/Add transfer to `[0, 1]` *before* source coverage
/// applies. `FillOptions::HDR` preserves its over-range values. This does
/// not change which other families clamp their straight-color inputs or outputs.
/// Inputs follow the host's floating-point pixel conventions; no quantization is performed.
pub fn partial_pixel(mode: FillMode, dst: [f32; 4], src: [f32; 4], fill: f32, options: FillOptions) -> Option<[f32; 4]> {
    let f = if fill.is_nan() { 0.0 } else { fill.clamp(0.0, 1.0) };
    if f >= 1.0 {
        return None;
    }
    let (sa, da) = (src[3], dst[3]);
    if f <= 0.0 || sa <= 0.0 {
        return Some(dst);
    }
    if da <= 0.0 {
        return Some(src.map(|v| v * f));
    }
    let blend = if mode == FillMode::HardMix {
        // Near full Fill the small denominator magnifies rounding at the Hard Mix threshold.
        let remaining = 1.0 - f64::from(f);
        std::array::from_fn(|i| {
            let backdrop = (f64::from(dst[i]) / f64::from(da)).clamp(0.0, 1.0);
            let source = (f64::from(src[i]) / f64::from(sa)).clamp(0.0, 1.0);
            let residual = backdrop + source - 1.0;
            (residual / remaining + (1.0 - source)).clamp(0.0, 1.0) as f32
        })
    } else {
        let mut cs = [src[0] / sa, src[1] / sa, src[2] / sa];
        let mut cb = [dst[0] / da, dst[1] / da, dst[2] / da];
        if !mode.supports_hdr() {
            cs = cs.map(|v| v.clamp(0.0, 1.0));
            cb = cb.map(|v| v.clamp(0.0, 1.0));
        }
        let neutral = match mode {
            FillMode::ColorBurn | FillMode::LinearBurn => 1.0,
            FillMode::VividLight | FillMode::LinearLight => 0.5,
            _ => 0.0,
        };
        let top = cs.map(|v| neutral + (v - neutral) * f);
        let b = [channel(mode, cb[0], top[0]), channel(mode, cb[1], top[1]), channel(mode, cb[2], top[2])];
        if !options.hdr && mode == FillMode::LinearDodge { b.map(|v| v.clamp(0.0, 1.0)) } else { b }
    };
    let mut out = [0.0; 4];
    for i in 0..3 {
        out[i] = (1.0 - sa) * dst[i] + sa * da * blend[i] + (1.0 - da) * src[i] * f;
    }
    out[3] = da + (1.0 - da) * sa * f;
    Some(out)
}
