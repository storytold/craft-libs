//! The blend modes and how a blend weighs its two images.

/// The stored blend mode that interpolates all channels directly
pub const SWITCH_BLEND_MODE: i32 = 7;
/// The labels of the blend modes. The index of a label is the mode's stored number.
pub const BLEND_MODES: &[&str] = &[
    "Copy",
    "Add (Linear dodge)",
    "Subtract",
    "Multiply",
    "Add Sub",
    "Max (Lighten)",
    "Min (Darken)",
    "Switch",
    "Divide",
    "Overlay",
    "Screen",
    "Soft light",
    "Difference",
    "Color dodge",
    "Color burn",
    "Hard light",
];

/// The mean of red, green and blue. A sum past the largest `f32` is added again with more range.
pub(crate) fn mean_rgb([r, g, b, _]: [f32; 4]) -> f32 {
    let sum = r + g + b;
    if sum.is_finite() { sum / 3.0 } else { ((f64::from(r) + f64::from(g) + f64::from(b)) / 3.0) as f32 }
}

/// Blend one channel: `b` background, `f` foreground.
#[inline]
pub fn blend_channel(mode: i32, b: f32, f: f32) -> f32 {
    match mode {
        1 => b + f,
        2 => b - f,
        // Multiply starts at positive zero. Its weighted contribution can still be negative zero.
        3 => b.mul_add(f, 0.0),
        4 => b + 2.0 * f - 1.0,
        5 => b.max(f),
        6 => b.min(f),
        8 => {
            // A zero divisor produces this finite HDR value even when the numerator is zero.
            if f == 0.0 { 16_777_216.0 } else { crate::function::pixel_divide(b, f) }
        }
        9 => {
            if b < 0.5 {
                2.0 * b * f
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - f)
            }
        }
        10 => 1.0 - (1.0 - b) * (1.0 - f),
        11 => {
            // W3C soft light
            if f <= 0.5 {
                b - (1.0 - 2.0 * f) * b * (1.0 - b)
            } else {
                let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.max(0.0).sqrt() };
                b + (2.0 * f - 1.0) * (d - b)
            }
        }
        12 => (b - f).abs(),
        13 => {
            // W3C color dodge: a black background stays black, even under a white foreground
            if f >= 1.0 { if b > 0.0 { 1.0 } else { 0.0 } } else { (b / (1.0 - f)).min(1.0) }
        }
        14 => {
            // W3C color burn: a white background stays white, even under a black foreground
            if f <= 0.0 { if b < 1.0 { 0.0 } else { 1.0 } } else { 1.0 - ((1.0 - b) / f).min(1.0) }
        }
        15 => {
            if f < 0.5 {
                2.0 * b * f
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - f)
            }
        }
        _ => f,
    }
}

/// `value` as a factor of `weight`. A weight of zero hides a value that is not finite, such as an overflowed blend.
#[inline]
fn weighed(value: f32, weight: f32) -> f32 {
    if weight == 0.0 && !value.is_finite() { 0.0 } else { value }
}

/// Blend `fg` over `bg` with `mode`, weighted by `opacity` (0..1, already including any mask).
/// For modes that honor `blend_alpha`, true composites the returned alpha and false keeps the background alpha.
/// Switch, Straight alpha, and Copy with Premultiplied alpha return their own alpha. RGB is independent of the flag.
#[inline]
pub fn blend_px(mode: i32, bg: [f32; 4], fg: [f32; 4], opacity: f32, color_blending: i32, blend_alpha: bool, clamp: bool) -> [f32; 4] {
    if mode == SWITCH_BLEND_MODE {
        // Switch interpolates each channel directly, including alpha.
        let mut out = if opacity > 0.0 && opacity < 1.0 {
            // Fractional weights flush subnormals before multiplication, after the first product and after the final add.
            use crate::function::flush_subnormal;
            std::array::from_fn(|k| {
                let foreground = flush_subnormal(flush_subnormal(fg[k]) * opacity);
                flush_subnormal(flush_subnormal(bg[k]).mul_add(1.0 - opacity, foreground))
            })
        } else {
            std::array::from_fn(|k| weighed(bg[k], 1.0 - opacity).mul_add(1.0 - opacity, weighed(fg[k], opacity) * opacity))
        };
        if clamp {
            for c in &mut out[..3] {
                *c = c.clamp(0.0, 1.0);
            }
        }
        return out;
    }
    if ((0..=2).contains(&mode) && color_blending == 0) || (matches!(mode, 3..=6 | 8) && color_blending != 2) {
        // The color weights use the complement of transparency. Coverage uses the original alpha.
        let alpha = if color_blending == 1 { 1.0 } else { 1.0 - (1.0 - fg[3]) };
        let alpha = weighed(alpha, opacity);
        let source_weight = alpha * opacity;
        let background_weight = (-alpha).mul_add(opacity, 1.0);
        let mut out = bg;
        for k in 0..3 {
            let source = weighed(blend_channel(mode, bg[k], fg[k]), source_weight);
            let color = weighed(bg[k], background_weight).mul_add(background_weight, source * source_weight);
            out[k] = if clamp { color.clamp(0.0, 1.0) } else { color };
        }
        if blend_alpha {
            out[3] = (1.0 - bg[3]).mul_add(weighed(fg[3], opacity) * opacity, bg[3]);
        }
        return out;
    }

    let t = opacity * weighed(fg[3], opacity);
    let coverage = bg[3] * (1.0 - t) + t;
    let mut o = [0.0; 4];
    for k in 0..3 {
        let v = blend_channel(mode, bg[k], fg[k]);
        let term = |value, weight| weighed(value, weight) * weight;

        // Weight before adding to preserve integer-boundary rounding
        o[k] = match color_blending {
            1 => term(bg[k], 1.0 - opacity) + term(v, opacity),
            2 if coverage > 0.0 => {
                let v = if clamp { v.clamp(0.0, 1.0) } else { v };
                // Each product keeps its order, which its rounding depends on
                let product = |value, first: f32, second: f32| weighed(value, first.abs().min(second.abs())) * first * second;
                (product(bg[k], bg[3], 1.0 - t) + product(fg[k], t, 1.0 - bg[3]) + product(v, bg[3], t)) / coverage
            }
            2 => bg[k],
            3 if mode == 0 => term(bg[k], 1.0 - t) + term(fg[k], opacity),
            _ => term(bg[k], 1.0 - t) + term(v, t),
        };
        if clamp {
            o[k] = o[k].clamp(0.0, 1.0);
        }
    }

    o[3] = if blend_alpha || color_blending == 2 || (color_blending == 3 && mode == 0) { coverage } else { bg[3] };

    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_sub_blend_weights_source_color_and_coverage_separately() {
        let background = [24.0, 5.0, 8.0, 8.0].map(|byte| byte / 255.0);
        let foreground = [231.0, 250.0, 247.0, 8.0].map(|byte| byte / 255.0);
        let result = blend_px(4, background, foreground, 0.5, 0, true, false);
        assert_eq!(result.map(f32::to_bits), [0x3dda_d4cf, 0x3d0e_0b89, 0x3d3c_b8b5, 0x3d3e_bcbb]);
    }

    #[test]
    fn multiply_blend_preserves_the_sign_after_weighting_a_zero_product() {
        let background = [-0.0, 1.0, -0.5, 0.0];
        for (alpha, expected) in [(0.0, [0.0, 1.0, -0.5, 0.0]), (-1.0, [-0.0, 3.0, -1.25, -1.0])] {
            let result = blend_px(3, background, [0.0, -1.0, -0.5, alpha], 1.0, 0, true, false);
            assert_eq!(result.map(f32::to_bits), expected.map(f32::to_bits));
        }
    }

    #[test]
    fn an_overflowed_blend_without_weight_leaves_the_background() {
        let background = [f32::MAX, 0.5, -3.0, 1.0];
        for mode in 0..BLEND_MODES.len() as i32 {
            for color_blending in 0..=3 {
                for alpha in [1.0, f32::INFINITY, f32::NAN] {
                    let hidden = blend_px(mode, background, [f32::MAX, f32::INFINITY, f32::NAN, alpha], 0.0, color_blending, true, false);
                    assert_eq!(hidden, background, "mode {mode}, color blending {color_blending}, alpha {alpha}");
                }
            }
        }

        // A foreground that replaces the background hides its color in the same way
        assert_eq!(blend_px(0, [f32::INFINITY; 4], [0.5; 4], 1.0, 1, false, false)[0], 0.5);
        assert_eq!(blend_px(SWITCH_BLEND_MODE, [f32::INFINITY; 4], [0.5; 4], 1.0, 0, false, false), [0.5; 4]);
    }

    #[test]
    fn divide_blend_handles_zero_and_small_nonzero_divisors() {
        for numerator in [-8.0, 0.0, 0.5] {
            assert_eq!(blend_channel(8, numerator, 0.0), 16_777_216.0);
            assert_eq!(blend_channel(8, numerator, -0.0), 16_777_216.0);
        }
        assert_eq!(blend_channel(8, -8.0, 1e-10), -80_000_000_000.0);
    }

    #[test]
    fn color_dodge_and_burn_keep_black_and_white_backgrounds() {
        const DODGE: i32 = 13;
        const BURN: i32 = 14;

        // (background, foreground, expected), W3C compositing formulas
        for (b, f, expected) in [(0.0, 1.0, 0.0), (0.0, 0.5, 0.0), (0.5, 1.0, 1.0), (0.25, 0.5, 0.5), (1.0, 0.75, 1.0)] {
            assert_eq!(blend_channel(DODGE, b, f), expected, "dodge b={b} f={f}");
        }

        for (b, f, expected) in [(1.0, 0.0, 1.0), (1.0, 0.5, 1.0), (0.5, 0.0, 0.0), (0.75, 0.5, 0.5), (0.0, 0.25, 0.0)] {
            assert_eq!(blend_channel(BURN, b, f), expected, "burn b={b} f={f}");
        }
    }
}
