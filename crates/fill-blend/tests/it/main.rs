use craft_fill_blend::{FillMode, FillOptions, partial_pixel};

const MODES: [FillMode; 8] = [
    FillMode::ColorBurn,
    FillMode::LinearBurn,
    FillMode::ColorDodge,
    FillMode::LinearDodge,
    FillMode::VividLight,
    FillMode::LinearLight,
    FillMode::HardMix,
    FillMode::Difference,
];

fn close(actual: [f32; 4], expected: [f64; 4]) {
    for (channel, (a, b)) in actual.into_iter().zip(expected).enumerate() {
        assert!((f64::from(a) - b).abs() <= 2e-6 * b.abs().max(1.0), "channel {channel}: {actual:?} != {expected:?}");
    }
}

// An independent double-precision evaluation of the transfer and coverage equation. In
// particular, Hard Mix uses the direct formula rather than the production residual trick.
fn reference(mode: FillMode, dst: [f32; 4], src: [f32; 4], fill: f32, hdr: bool) -> [f64; 4] {
    let f = f64::from(fill);
    let (sa, da) = (f64::from(src[3]), f64::from(dst[3]));
    let mut out = [0.0; 4];
    for i in 0..3 {
        let (mut b, mut s) = (f64::from(dst[i]) / da, f64::from(src[i]) / sa);
        if matches!(mode, FillMode::ColorDodge | FillMode::VividLight | FillMode::LinearLight | FillMode::HardMix) {
            b = b.clamp(0.0, 1.0);
            s = s.clamp(0.0, 1.0);
        }
        let burn = |b: f64, s: f64| {
            if b >= 1.0 {
                1.0
            } else if s <= 0.0 {
                0.0
            } else {
                (1.0 - (1.0 - b) / s).max(0.0)
            }
        };
        let dodge = |b: f64, s: f64| {
            if b <= 0.0 {
                0.0
            } else if s >= 1.0 {
                1.0
            } else {
                (b / (1.0 - s)).min(1.0)
            }
        };
        let transfer = match mode {
            FillMode::ColorBurn => burn(b, 1.0 - f + f * s),
            FillMode::LinearBurn => (b - f + f * s).max(0.0),
            FillMode::ColorDodge => dodge(b, f * s),
            FillMode::LinearDodge => {
                let sum = b + f * s;
                if hdr { sum } else { sum.clamp(0.0, 1.0) }
            }
            FillMode::VividLight => {
                if s <= 0.5 {
                    burn(b, 1.0 - f + 2.0 * f * s)
                } else {
                    dodge(b, f * (2.0 * s - 1.0))
                }
            }
            FillMode::LinearLight => (b + f * (2.0 * s - 1.0)).clamp(0.0, 1.0),
            FillMode::HardMix => ((b - f * (1.0 - s)) / (1.0 - f)).clamp(0.0, 1.0),
            FillMode::Difference => (b - f * s).abs(),
            _ => panic!("the reference needs a formula for {mode:?}"),
        };
        out[i] = (1.0 - sa) * f64::from(dst[i]) + sa * da * transfer + (1.0 - da) * f64::from(src[i]) * f;
    }
    out[3] = da + (1.0 - da) * sa * f;
    out
}

#[test]
fn opaque_half_fill_matches_the_eight_family_formulas() {
    let dst = [0.6, 0.7, 0.4, 1.0];
    let src = [0.9, 0.1, 0.8, 1.0];
    for (mode, rgb) in [
        (FillMode::ColorBurn, [0.5789474, 0.4545455, 0.3333333]),
        (FillMode::LinearBurn, [0.55, 0.25, 0.3]),
        (FillMode::ColorDodge, [1.0, 0.7368421, 0.6666667]),
        (FillMode::LinearDodge, [1.0, 0.75, 0.8]),
        (FillMode::VividLight, [1.0, 0.5, 0.5714286]),
        (FillMode::LinearLight, [1.0, 0.3, 0.7]),
        (FillMode::HardMix, [1.0, 0.5, 0.6]),
        (FillMode::Difference, [0.15, 0.65, 0.0]),
    ] {
        let actual = partial_pixel(mode, dst, src, 0.5, FillOptions::INTEGER).unwrap();
        close(actual, [rgb[0], rgb[1], rgb[2], 1.0]);
    }
}

#[test]
fn byte_range_colors_and_fractional_coverage_match_independent_formulas() {
    for mode in MODES {
        for source_alpha in [64.0 / 255.0, 128.0 / 255.0, 1.0] {
            for dest_alpha in [96.0 / 255.0, 192.0 / 255.0, 1.0] {
                let dst = [64.0 / 255.0 * dest_alpha, 128.0 / 255.0 * dest_alpha, 192.0 / 255.0 * dest_alpha, dest_alpha];
                let src = [192.0 / 255.0 * source_alpha, 96.0 / 255.0 * source_alpha, 32.0 / 255.0 * source_alpha, source_alpha];
                for fill in [64.0 / 255.0, 0.5, 192.0 / 255.0] {
                    close(partial_pixel(mode, dst, src, fill, FillOptions::INTEGER).unwrap(), reference(mode, dst, src, fill, false));
                }
            }
        }
    }
}

#[test]
fn hdr_colors_keep_each_family_clamp_policy() {
    let dst = [1.0, -0.125, 0.25, 0.5];
    let src = [0.375, 0.75, -0.125, 0.25];
    for mode in MODES {
        for (hdr, options) in [(false, FillOptions::INTEGER), (true, FillOptions::HDR)] {
            close(partial_pixel(mode, dst, src, 0.4, options).unwrap(), reference(mode, dst, src, 0.4, hdr));
        }
    }
}

#[test]
fn integer_add_clips_before_source_coverage_but_hdr_does_not() {
    let dst = [0.8, 0.8, 0.8, 1.0];
    let src = [0.4, 0.4, 0.4, 0.5];
    close(partial_pixel(FillMode::LinearDodge, dst, src, 0.5, FillOptions::INTEGER).unwrap(), [0.9, 0.9, 0.9, 1.0]);
    close(partial_pixel(FillMode::LinearDodge, dst, src, 0.5, FillOptions::HDR).unwrap(), [1.0, 1.0, 1.0, 1.0]);
}

#[test]
fn retained_integer_add_keeps_clipping_at_the_last_key_only_for_add() {
    let dst = [0.8, 0.8, 0.8, 1.0];
    let src = [0.4, 0.4, 0.4, 0.5];
    let options = FillOptions::INTEGER_RETAIN_ADD;
    let before = partial_pixel(FillMode::LinearDodge, dst, src, 1.0_f32.next_down(), options);
    let full = partial_pixel(FillMode::LinearDodge, dst, src, 1.0, options);
    assert_eq!(full, before);
    close(full.unwrap(), [0.9, 0.9, 0.9, 1.0]);
    assert_eq!(partial_pixel(FillMode::LinearDodge, dst, src, f32::INFINITY, options), full);
    for mode in MODES {
        if mode != FillMode::LinearDodge {
            assert_eq!(partial_pixel(mode, dst, src, 1.0, options), None);
        }
    }
}

#[test]
fn hard_mix_preserves_the_residual_near_full_fill() {
    let near_full = f32::from_bits(1.0_f32.to_bits() - 1);
    let below_half = f32::from_bits(0.5_f32.to_bits() - 1);
    let twice_below_full = f32::from_bits(1.0_f32.to_bits() - 2);
    for (bottom, top, fill) in [
        (0.4_f32, 0.6_f32, 0.9999_f32),
        (0.8, 0.2, near_full),
        (0.2, 0.8, near_full),
        (0.6, 0.4, near_full),
        (0.9, 0.1, near_full),
        (below_half, below_half, twice_below_full),
    ] {
        let dst = [bottom, bottom, bottom, 1.0];
        let src = [top, top, top, 1.0];
        close(partial_pixel(FillMode::HardMix, dst, src, fill, FillOptions::INTEGER).unwrap(), reference(FillMode::HardMix, dst, src, fill, false));
    }
}

#[test]
fn hard_mix_keeps_unpremultiplication_precision_at_the_threshold() {
    let fill = f32::from_bits(1.0_f32.to_bits() - 1);
    let backdrop = [0.15, 0.15, 0.15, 0.75];
    let source = [0.6, 0.6, 0.6, 0.75];
    close(
        partial_pixel(FillMode::HardMix, backdrop, source, fill, FillOptions::INTEGER).unwrap(),
        reference(FillMode::HardMix, backdrop, source, fill, false),
    );
}

#[test]
fn full_fill_delegates_to_the_host_and_zero_fill_keeps_the_backdrop() {
    let dst = [0.3, 0.35, 0.2, 0.5];
    let src = [0.35, 0.1, 0.3, 0.5];
    for mode in MODES {
        for options in [FillOptions::INTEGER, FillOptions::HDR] {
            assert_eq!(partial_pixel(mode, dst, src, 1.0, options), None);
            assert_eq!(partial_pixel(mode, dst, src, 2.0, options), None);
            assert_eq!(partial_pixel(mode, dst, src, 0.0, options), Some(dst));
            assert_eq!(partial_pixel(mode, dst, src, -0.5, options), Some(dst));
            assert_eq!(partial_pixel(mode, dst, [0.0; 4], 0.5, options), Some(dst));
            assert_eq!(partial_pixel(mode, [0.0; 4], src, 0.5, options), Some(src.map(|v| v * 0.5)));
        }
    }
}

#[test]
fn hard_mix_includes_transparent_source_and_backdrop_contributions() {
    close(
        partial_pixel(FillMode::HardMix, [0.3, 0.35, 0.2, 0.5], [0.35, 0.1, 0.3, 0.5], 0.5, FillOptions::HDR).unwrap(),
        [0.4625, 0.35, 0.275, 0.625],
    );
}

#[test]
fn non_finite_fill_follows_the_zero_and_full_fill_contract() {
    let dst = [0.3, 0.35, 0.2, 0.5];
    let src = [0.35, 0.1, 0.3, 0.5];
    for mode in MODES {
        for options in [FillOptions::INTEGER, FillOptions::HDR] {
            assert_eq!(partial_pixel(mode, dst, src, f32::NAN, options), Some(dst));
            assert_eq!(partial_pixel(mode, dst, src, f32::NEG_INFINITY, options), Some(dst));
            assert_eq!(partial_pixel(mode, dst, src, f32::INFINITY, options), None);
        }
    }
}
