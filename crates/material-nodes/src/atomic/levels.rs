mod levels_curve;

use super::ATOMIC;
use super::input_resize::{InputResize, resized_input};
use crate::{CookContext, CookResult, NodeDefinition, node};
use craft_material_document::{OutputFormat, Value};
use craft_texture::{Image, Kind};
pub use levels_curve::LevelsCurve;

pub(super) fn definition() -> NodeDefinition {
    node("levels", "Levels", ATOMIC)
        .desc("Remaps the input range, midtones and output range.")
        .atomic()
        .any_in("input", "Input")
        .float4("in_low", "Level in low", [0.0; 4], 0.0, 1.0)
        .float4("in_mid", "Level in mid", [0.5; 4], 0.0, 1.0)
        .float4("in_high", "Level in high", [1.0; 4], 0.0, 1.0)
        .float4("out_low", "Level out low", [0.0; 4], 0.0, 1.0)
        .float4("out_high", "Level out high", [1.0; 4], 0.0, 1.0)
        .boolean("clamp_intermediate", "Clamp intermediate values", true)
        .any_out()
        .cook(levels)
}

fn levels(context: &CookContext) -> CookResult {
    let image = resized_input(context, 0, InputResize::Levels).unwrap_or_else(|| Image::filled(context.w, context.h, Kind::Gray, [0.0; 4]));
    let ranges = ranges(context, image.is_gray());
    let clamp = context.b("clamp_intermediate");
    if let Some(pixels) = image.gray_data() {
        let maximum = if context.input_formats.first() == Some(&OutputFormat::U8) { u8::MAX as usize } else { u16::MAX as usize };
        // A large stored plane visits each possible level many times. Build its curve once.
        let table: Vec<_> = if image.integer_sampling() && pixels.len() >= 4 * (maximum + 1) {
            (0..=maximum).map(|level| ranges[0].map(level as f32 / maximum as f32, clamp)).collect()
        } else {
            Vec::new()
        };
        let width = image.width() as usize;
        return Ok(vec![Image::gray(image.width(), image.height(), |x, y| {
            let value = pixels[y as usize * width + x as usize];
            if !table.is_empty() {
                let level = (value * maximum as f32).round() as usize;
                // External and filtered inputs can carry values between stored levels, or a signed zero.
                if level <= maximum && (level as f32 / maximum as f32).to_bits() == value.to_bits() {
                    return table[level];
                }
            }
            ranges[0].map(value, clamp)
        })]);
    }
    Ok(vec![image.map(image.kind(), |pixel| std::array::from_fn(|c| ranges[c].map(pixel[c], clamp)))])
}

pub(super) fn resolved_curve(context: &CookContext<'_>, kind: Kind) -> LevelsCurve {
    LevelsCurve { ranges: ranges(context, kind == Kind::Gray), channels: kind.channels(), clamp: context.b("clamp_intermediate") }
}

fn ranges(context: &CookContext<'_>, gray: bool) -> [ChannelRange; 4] {
    let control = |name| {
        if gray && let Some(Value::Float(level)) = context.value(name) {
            return [*level; 4];
        }

        let rgba = context.v4(name);
        if gray { [crate::ops::mean_rgb(rgba); 4] } else { rgba }
    };
    let endpoint = |name| {
        let values = control(name);
        match context.format {
            OutputFormat::U8 | OutputFormat::U16 | OutputFormat::Inherit => values.map(|v| v.clamp(0.0, 1.0)),
            OutputFormat::F16 | OutputFormat::F32 => values,
        }
    };
    let low = endpoint("in_low");
    let mid = control("in_mid");
    let high = endpoint("in_high");
    let output_low = endpoint("out_low");
    let output_high = endpoint("out_high");
    std::array::from_fn(|c| ChannelRange::new(low[c], mid[c], high[c], output_low[c], output_high[c]))
}

/// Remap a sample between the input and output ranges, clamping the intermediate value to 0 through 1.
/// A nonfinite sample counts as the lower end of the input range.
pub fn levels_fn(v: f32, in_low: f32, in_mid: f32, in_high: f32, out_low: f32, out_high: f32) -> f32 {
    ChannelRange::new(in_low, in_mid, in_high, out_low, out_high).map(v, true)
}

#[derive(Clone)]
struct ChannelRange {
    in_low: f32,
    in_high: f32,
    /// The width of the input range, or 0.0001 for coincident endpoints
    in_span: f32,
    /// The reciprocal of `in_span`, which is infinite for the narrowest ranges
    scale: f32,
    gamma: f32,
    out_low: f32,
    // Keep the original endpoint when the device replaces only the lower one
    out_high: f32,
    /// `out_high - out_low`, which is infinite for finite endpoints more than the largest `f32` apart
    out_span: f32,
}

impl ChannelRange {
    fn new(in_low: f32, in_mid: f32, in_high: f32, out_low: f32, out_high: f32) -> Self {
        let span = in_high - in_low;
        // Coincident endpoints use the slope of a 0.0001-wide interval. Narrow nonzero spans retain their own slope.
        let (in_span, scale) = if span == 0.0 { (0.0001, 10_000.0) } else { (span, span.recip()) };
        // The texture evaluator flushes a subnormal slope before it multiplies the input.
        let scale = if scale.is_subnormal() { 0.0_f32.copysign(scale) } else { scale };
        let mid = if in_mid.is_finite() { in_mid.clamp(0.0, 1.0) } else { 0.5 };
        let gamma = if mid <= 0.5 { (9.0 - 16.0 * mid).recip() } else { 16.0 * mid - 7.0 };
        Self { in_low, in_high, in_span, scale, gamma, out_low, out_high, out_span: out_high - out_low }
    }

    fn map(&self, value: f32, clamp: bool) -> f32 {
        if value == self.in_high
            && self.in_low != self.in_high
            && self.scale != 0.0
            && [self.in_low, self.in_high, self.out_low, self.out_high].into_iter().all(f32::is_finite)
        {
            return self.out_high;
        }

        let t = (value - self.in_low) * self.scale;
        if !t.is_finite() {
            return self.map_wide(value, clamp);
        }

        let t = if clamp { t.clamp(0.0, 1.0) } else { t };
        let curved = if t == 0.0 || t == 1.0 { t } else { crate::function::signed_pixel_power(t, self.gamma) };
        // Adding the rounded distance to a much larger lower endpoint can miss the upper one
        if curved == 1.0 {
            return self.out_high;
        }

        let output = curved.mul_add(self.out_span, self.out_low);
        if output.is_finite() {
            output
        } else if curved.is_finite() {
            self.output_wide(curved.into())
        } else {
            self.map_wide(value, clamp)
        }
    }

    /// [`Self::map`] with the range for a step that overflows an `f32`, such as the slope of a narrow input range
    fn map_wide(&self, value: f32, clamp: bool) -> f32 {
        let t = (f64::from(value) - f64::from(self.in_low)) / f64::from(self.in_span);
        // A nonfinite input or range must not spread NaN through the graph.
        let t = if !t.is_finite() {
            0.0
        } else if self.scale == 0.0 {
            0.0_f64.copysign(t)
        } else {
            t
        };
        let t = if clamp { t.clamp(0.0, 1.0) } else { t };
        self.output_wide(t.abs().powf(self.gamma.into()).copysign(t))
    }

    /// The output for the value `curved` of the curve, or the largest `f32` in its direction
    fn output_wide(&self, curved: f64) -> f32 {
        if curved == 1.0 {
            return self.out_high;
        }

        let (low, high) = (f64::from(self.out_low), f64::from(self.out_high));
        let output = curved.clamp(f64::MIN, f64::MAX).mul_add(high - low, low);
        output.clamp(f32::MIN.into(), f32::MAX.into()) as f32
    }
}

#[cfg(test)]
mod levels_tests {
    use super::levels_fn;

    #[test]
    fn enormous_ranges_flush_the_reciprocal_before_scaling_the_pixel() {
        assert!(levels_fn(3.0, 0.0, 0.5, 2.0_f32.powi(125), 0.0, 1.0) > f32::MIN_POSITIVE);
        assert_eq!(levels_fn(3.0, 0.0, 0.5, 2.0_f32.powi(127), 0.0, 1.0).to_bits(), 0);
    }

    #[test]
    fn a_flushed_slope_keeps_the_lower_output_when_the_offset_overflows() {
        let range = super::ChannelRange::new(-2e38, 0.5, 1e38, 0.0, 1.0);
        assert_eq!([5e37, 2e38].map(|value| range.map(value, false)), [0.0; 2]);
    }

    #[test]
    fn a_narrow_input_range_maps_the_values_above_it_to_the_upper_output() {
        // The reciprocal of the first range overflows, and the product with the slope of the second one
        for high in [1e-39, 2e-38] {
            assert_eq!([-9.0, 0.0, high, 9.0].map(|value| levels_fn(value, 0.0, 0.5, high, 0.25, 0.75)), [0.25, 0.25, 0.75, 0.75], "{high}");
        }

        assert!((levels_fn(5e-40, 0.0, 0.5, 1e-39, 0.25, 0.75) - 0.5).abs() < 1e-3, "the ramp between the endpoints remains");

        // The normalized value does not fit in an `f32`, and the output does
        let steep = super::ChannelRange::new(0.0, 0.5, 1e-39, 0.0, 1e-38);
        assert!((steep.map(10.0, false) - 100.0).abs() < 1e-3);

        let unclamped = super::ChannelRange::new(0.0, 1.0, 1e-39, 0.0, 2.0);
        assert_eq!([-9.0, 9.0].map(|value| unclamped.map(value, false)), [f32::MIN, f32::MAX]);
        assert_eq!(unclamped.map(f32::INFINITY, false), 0.0);
    }

    #[test]
    fn an_overflowing_power_is_retried_with_a_small_output_span() {
        let value = 65_536.0_f32;
        let out_high = 2.0_f32.powi(-30);
        let range = super::ChannelRange::new(0.0, 1.0, 1.0, 0.0, out_high);
        let normalized = (value - range.in_low) * range.scale;
        assert!(normalized.is_finite());
        assert!(crate::function::signed_pixel_power(normalized, range.gamma).is_infinite());

        let expected = f64::from(value).powi(9) * f64::from(out_high);
        let actual = f64::from(range.map(value, false));
        assert!(((actual - expected) / expected).abs() < 1e-3, "expected {expected}, got {actual}");
    }

    #[test]
    fn an_overflowing_output_saturates_when_the_power_is_finite() {
        let range = super::ChannelRange::new(0.0, 0.5, 1.0, 0.0, 2.0);
        for (value, expected) in [(2e38, f32::MAX), (-2e38, f32::MIN)] {
            let normalized = (value - range.in_low) * range.scale;
            let curved = crate::function::signed_pixel_power(normalized, range.gamma);
            assert!(normalized.is_finite());
            assert!(curved.is_finite());
            assert!(curved.mul_add(range.out_span, range.out_low).is_infinite());
            assert_eq!(range.map(value, false), expected);
        }
    }

    #[test]
    fn the_upper_output_is_exact_beside_a_much_larger_lower_one() {
        for (low, high) in [(1e10, 1.0), (-2e38, 3.0), (1.0, 1e-9)] {
            assert_eq!(levels_fn(1.0, 0.0, 0.5, 1.0, low, high), high);
            assert_eq!(levels_fn(0.0, 0.0, 0.5, 1.0, low, high), low);
        }
    }

    #[test]
    fn the_upper_input_maps_exactly_when_its_normalized_value_rounds_down() {
        let high = 0.0009_f32;
        let range = super::ChannelRange::new(0.0, 1.0, high, 1e30, 0.0);
        assert_eq!(range.map(high, true).to_bits(), 0);
        assert_eq!(range.map(high, false).to_bits(), 0);
    }

    #[test]
    fn output_endpoints_further_apart_than_the_largest_float_stay_finite() {
        use super::{ChannelRange, LevelsCurve};

        let mapped = [0.0, 0.5, 1.0].map(|value| levels_fn(value, 0.0, 0.5, 1.0, -2e38, 2e38));
        assert_eq!(mapped, [-2e38, 0.0, 2e38]);

        // Such endpoints are not split for a device, which subtracts them as `f32`. Their tables still differ.
        let curve = |high| LevelsCurve { ranges: [0; 4].map(|_| ChannelRange::new(0.0, 0.5, 1.0, -2e38, high)), channels: 1, clamp: true };
        assert!(curve(2e38).split_output().is_none());
        assert!(curve(1.0).split_output().is_none());
        assert!(!curve(2e38).same_table(&curve(3e38)));
    }

    #[test]
    fn splitting_output_preserves_the_stored_upper_level() {
        use super::{ChannelRange, LevelsCurve};

        let curve = |low, high| LevelsCurve { ranges: [0; 4].map(|_| ChannelRange::new(0.0, 0.5, 1.0, low, high)), channels: 1, clamp: true };
        assert!(curve(1.0, 8.582_137_5e-6).split_output().is_none());
        assert!(curve(0.1, 0.7).split_output().is_some());
    }

    #[test]
    fn levels_remaps_the_input_range_midtones_and_output_range() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-5;

        // Identity by default
        for v in [0.0, 0.25, 0.5, 1.0] {
            assert!(close(levels_fn(v, 0.0, 0.5, 1.0, 0.0, 1.0), v));
        }

        // The input range stretches and clips
        assert!(close(levels_fn(0.4, 0.2, 0.5, 0.6, 0.0, 1.0), 0.5));
        assert!(close(levels_fn(0.1, 0.2, 0.5, 0.6, 0.0, 1.0), 0.0));
        assert!(close(levels_fn(0.9, 0.2, 0.5, 0.6, 0.0, 1.0), 1.0));

        // The same gamma curve applies after normalizing the input range
        assert!(close(levels_fn(0.25, 0.0, 0.25, 1.0, 0.0, 1.0), 0.7578583));
        assert!(close(levels_fn(0.3, 0.2, 0.25, 0.6, 0.0, 1.0), 0.7578583));

        // The output range, inverted when low > high
        assert!(close(levels_fn(0.5, 0.0, 0.5, 1.0, 0.2, 0.6), 0.4));
        assert!(close(levels_fn(0.0, 0.0, 0.5, 1.0, 1.0, 0.0), 1.0));

        // At coincident endpoints the low output begins a steep finite ramp.
        assert_eq!(levels_fn(0.49, 0.5, 0.5, 0.5, 0.0, 1.0), 0.0);
        assert_eq!(levels_fn(0.5, 0.5, 0.5, 0.5, 0.0, 1.0), 0.0);
        assert_eq!(levels_fn(0.51, 0.5, 0.5, 0.5, 0.0, 1.0), 1.0);
        assert!(levels_fn(f32::NAN, 0.0, 0.5, 1.0, 0.0, 1.0).is_finite());
        assert!(levels_fn(0.5, f32::NAN, 0.5, f32::NAN, 0.0, 1.0).is_finite());
    }
}
