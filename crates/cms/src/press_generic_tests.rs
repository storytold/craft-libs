use super::*;
use crate::convert::{cmyk_to_srgb_naive, srgb_to_cmyk_naive};
use crate::press_fixtures::{hsb, presses, shown};

/// The model with black-point compensation on or off, read through the clamping calls an app
/// makes.
struct Press {
    g: GenericCmyk,
    bpc: bool,
}

impl Press {
    fn srgb_to_cmyk(&self, rgb: [f32; 3], intent: Intent) -> [f32; 4] {
        self.g.from_srgb(rgb, intent, self.bpc)
    }
    fn cmyk_to_srgb(&self, cmyk: [f32; 4], absolute: bool) -> [f32; 3] {
        self.g.to_srgb(cmyk.map(|v| v.clamp(0.0, 1.0)), absolute, self.bpc)
    }
    fn cmyk_to_lab(&self, cmyk: [f32; 4]) -> Lab {
        self.g.to_lab_rel(cmyk.map(|v| v.clamp(0.0, 1.0)))
    }
    fn lab_to_cmyk(&self, l: Lab, intent: Intent) -> [f32; 4] {
        self.g.from_lab(l, intent, self.bpc)
    }
    fn out_of_gamut(&self, rgb: [f32; 3]) -> bool {
        self.g.gamut_error(srgb_to_lab(rgb), self.bpc) > 2.0
    }
}

fn generic() -> GenericCmyk {
    GenericCmyk::new(swop_like()).unwrap()
}

fn cms() -> Press {
    Press { g: generic(), bpc: true }
}

/// Without black-point compensation, relative colorimetric reproduces in-gamut colors exactly.
fn cms_no_bpc() -> Press {
    Press { g: generic(), bpc: false }
}

fn de(a: [f32; 3], b: [f32; 3]) -> f32 {
    srgb_to_lab(a).delta_e2000(srgb_to_lab(b))
}

#[test]
fn paper_white_and_rich_black() {
    let c = cms();
    assert_eq!(c.srgb_to_cmyk([1.0, 1.0, 1.0], Intent::RelativeColorimetric), [0.0; 4]);
    let k = c.srgb_to_cmyk([0.0, 0.0, 0.0], Intent::RelativeColorimetric);
    assert!(k[3] > 0.8, "black generation puts most of the black in K: {k:?}");
    assert!(k.iter().sum::<f32>() <= 3.0 + 1e-3, "TAC limit: {k:?}");
    assert!(k[0] > 0.3 && k[1] > 0.3 && k[2] > 0.3, "rich black: {k:?}");
    assert_eq!(c.cmyk_to_srgb([0.0; 4], false), [1.0, 1.0, 1.0]);
}

#[test]
fn rgb_cmyk_rgb_roundtrip_in_gamut() {
    let c = cms_no_bpc();
    for rgb in [[0.8, 0.6, 0.5], [0.5, 0.5, 0.5], [0.3, 0.45, 0.35], [0.9, 0.85, 0.3], [0.55, 0.4, 0.6], [0.35, 0.55, 0.7], [0.75, 0.75, 0.75]] {
        let cmyk = c.srgb_to_cmyk(rgb, Intent::RelativeColorimetric);
        let back = c.cmyk_to_srgb(cmyk, false);
        assert!(de(rgb, back) < 1.5, "{rgb:?} → {cmyk:?} → {back:?} ΔE {}", de(rgb, back));
    }
}

#[test]
fn cmyk_lab_cmyk_roundtrip() {
    let c = cms_no_bpc();
    for cmyk in [[0.2, 0.4, 0.6, 0.1], [0.0, 0.0, 0.0, 0.5], [0.5, 0.1, 0.0, 0.0], [0.1, 0.7, 0.3, 0.2]] {
        let l = c.cmyk_to_lab(cmyk);
        // Lab here is media-relative, i.e. what relative colorimetric reproduces exactly.
        let back = c.lab_to_cmyk(l, Intent::RelativeColorimetric);
        let l2 = c.cmyk_to_lab(back);
        assert!(l.delta_e2000(l2) < 1.0, "{cmyk:?} → {l:?} → {back:?} → {l2:?}");
    }
}

#[test]
fn gcr_puts_grey_into_black() {
    let k = cms().srgb_to_cmyk([0.4, 0.4, 0.4], Intent::RelativeColorimetric);
    assert!(k[3] > 0.2, "{k:?}");
    let spread = k[0].max(k[1]).max(k[2]) - k[0].min(k[1]).min(k[2]);
    assert!(spread < 0.2, "neutral stays balanced: {k:?}");
}

#[test]
fn gamut_warning() {
    let c = cms();
    assert!(c.out_of_gamut([0.0, 0.0, 1.0]), "sRGB blue is outside SWOP-like CMYK");
    assert!(c.out_of_gamut([0.0, 1.0, 0.0]), "sRGB green is outside");
    assert!(!c.out_of_gamut([0.8, 0.6, 0.5]), "skin tone is printable");
    assert!(!c.out_of_gamut([0.5, 0.5, 0.5]));
}

#[test]
fn intents_differ() {
    let c = cms();
    let blue = [0.0, 0.0, 1.0];
    let res: Vec<[f32; 4]> = Intent::ALL.iter().map(|i| c.srgb_to_cmyk(blue, *i)).collect();
    let dist = |a: [f32; 4], b: [f32; 4]| (0..4).map(|i| (a[i] - b[i]).abs()).sum::<f32>();
    assert!(dist(res[0], res[1]) > 0.02, "perceptual vs relative: {res:?}");
    assert!(dist(res[2], res[1]) > 0.02, "saturation vs relative: {res:?}");
    // Absolute colorimetry keeps the source white brighter than paper → less ink on light grays.
    let g = [0.88, 0.88, 0.88];
    let rel = c.srgb_to_cmyk(g, Intent::RelativeColorimetric);
    let abs = c.srgb_to_cmyk(g, Intent::AbsoluteColorimetric);
    assert!(rel.iter().sum::<f32>() > abs.iter().sum::<f32>() + 0.02, "{rel:?} vs {abs:?}");
    // Perceptual compresses in-gamut saturated colors too (relative leaves them alone).
    let red = srgb_to_lab([0.8, 0.25, 0.25]);
    let pr = c.cmyk_to_lab(c.srgb_to_cmyk([0.8, 0.25, 0.25], Intent::Perceptual));
    let rr = c.cmyk_to_lab(c.srgb_to_cmyk([0.8, 0.25, 0.25], Intent::RelativeColorimetric));
    assert!(rr.delta_e2000(red) < pr.delta_e2000(red), "relative is closer for in-gamut colors");
}

/// Light tints of every hue print as light tints, and white prints as the bare paper.
#[test]
fn compressing_intents_keep_light_tints() {
    for press in presses() {
        let name = press.name();
        for intent in [Intent::Perceptual, Intent::Saturation] {
            assert_eq!(press.from_srgb([1.0; 3], intent, true), [0.0; 4], "{name} {intent:?}");
            for (saturation, limit) in [(0.02, 2.0), (0.05, 4.5), (0.1, 9.0)] {
                for hue in 0..24u8 {
                    let tint = hsb(f32::from(hue) * 15.0, saturation, 1.0);
                    let print = shown(press, press.from_srgb(tint, intent, true), false);
                    let off = print.delta_e2000(srgb_to_lab(tint));
                    assert!(off < limit, "{name} {intent:?}: {tint:?} prints as {print:?}, ΔE2000 {off:.1}");
                }
            }
        }
    }
}

/// From L* 80 to white, neutrals and tints of each hue print lighter with each step of every intent,
/// and the compressing intents print a light gray as light as it is.
#[test]
fn ramps_to_paper_white_never_step_back_in_lightness() {
    const STEPS: u16 = 100;
    for press in presses() {
        let name = press.name();
        for intent in Intent::ALL {
            let absolute = intent == Intent::AbsoluteColorimetric;
            let print = |lab| shown(press, press.from_lab(lab, intent, true), absolute).l;
            let tints = [6.0, 20.0].into_iter().flat_map(|chroma| (0..24u8).map(move |h| (chroma, f32::from(h) * 15.0)));
            for (chroma, hue) in std::iter::once((0.0, 0.0)).chain(tints) {
                let mut before = f32::NEG_INFINITY;
                for step in 0..=STEPS {
                    let t = f32::from(step) / f32::from(STEPS);
                    let source = Lab::from_lch(80.0 + 20.0 * t, chroma * (1.0 - t), hue);
                    let l = print(source);
                    assert!(l > before - 0.1, "{name} {intent:?} hue {hue}: {source:?} prints at L* {l}, the step before at {before}");
                    if chroma == 0.0 && !absolute {
                        assert!((l - source.l).abs() < 1.0, "{name} {intent:?}: gray of L* {} prints at {l}", source.l);
                    }
                    before = l;
                }
                let paper = shown(press, [0.0; 4], absolute).l;
                assert!((before - paper).abs() < 1.0, "{name} {intent:?} hue {hue}: white prints at L* {before}, the paper is {paper}");
            }
        }
    }
}

/// CIELAB of encoded ProPhoto RGB, a space with colors far outside every press: gamma 1.8 and the
/// D50 matrix of its published primaries.
fn prophoto_to_lab(rgb: [f32; 3]) -> Lab {
    let [r, g, b] = rgb.map(|v| v.powf(1.8));
    xyz_to_lab([0.797_674_9 * r + 0.135_191_7 * g + 0.031_353_4 * b, 0.288_040_2 * r + 0.711_874_1 * g + 0.000_085_7 * b, 0.825_21 * b])
}

/// Colors on fine ramps to white and to black change evenly, also from colors of a wide space.
#[test]
fn compressing_intents_have_no_steps_on_ramps_to_white_and_black() {
    type ToLab = fn([f32; 3]) -> Lab;
    let strong = [[0.0, 0.0, 1.0], [0.5, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 1.0, 1.0]];
    let spaces: [(&str, ToLab); 2] = [("sRGB", srgb_to_lab), ("ProPhoto RGB", prophoto_to_lab)];
    for press in presses() {
        for (space, to_lab) in spaces {
            for intent in [Intent::Perceptual, Intent::Saturation] {
                for (from, to) in strong.into_iter().flat_map(|from| [(from, 1.0), (from, 0.0)]) {
                    let print = |i: u16| {
                        let color = from.map(|v: f32| v + (to - v) * f32::from(i) / 1024.0);
                        shown(press, press.from_lab(to_lab(color), intent, true), false)
                    };
                    let shown: Vec<_> = (0..=1024).map(print).collect();
                    let step = shown.windows(2).map(|w| w[0].delta_e76(w[1])).fold(0.0, f32::max);
                    assert!(step < 2.5, "{} {intent:?}: ΔE {step:.1} from {from:?} to {to} in {space}", press.name());
                }
            }
        }
    }
}

/// Colors of one lightness and hue keep close lightnesses as their chroma grows past what the press
/// prints.
#[test]
fn compressing_intents_move_lightness_evenly_with_chroma() {
    let mut steps = Vec::new();
    for press in presses() {
        for intent in [Intent::Perceptual, Intent::Saturation] {
            let colors =
                [30.0, 60.0, 85.0, 95.0, 99.49].into_iter().flat_map(|l| (0..18u8).map(move |h| (l, 20.0 * f32::from(h)))).chain([(98.98, 341.03)]);
            for (l, hue) in colors {
                let mapped: Vec<_> = (0..=4096u16).map(|i| press.gamut_map(Lab::from_lch(l, f32::from(i) / 32.0, hue), intent, true).l).collect();
                let step = mapped.windows(2).map(|w| (w[0] - w[1]).abs()).fold(0.0, f32::max);
                if step > 1.0 {
                    steps.push((step, press.name(), intent, l, hue));
                }
            }
        }
    }
    assert!(steps.is_empty(), "{steps:.2?}");
}

/// Light colors beyond the gamut keep close lightnesses as their hue turns.
#[test]
fn compressing_intents_move_lightness_evenly_with_hue() {
    let mut steps = Vec::new();
    for press in presses() {
        for intent in [Intent::Perceptual, Intent::Saturation] {
            for (l, chroma) in [80.0, 99.0].into_iter().flat_map(|l| [(l, 40.0), (l, 80.0)]) {
                let mapped: Vec<_> =
                    (0..=14_400u16).map(|i| press.gamut_map(Lab::from_lch(l, chroma, f32::from(i) / 40.0), intent, true).l).collect();
                let step = mapped.windows(2).map(|w| (w[0] - w[1]).abs()).fold(0.0, f32::max);
                if step > 1.0 {
                    steps.push((step, press.name(), intent, l, chroma));
                }
            }
        }
    }
    assert!(steps.is_empty(), "{steps:.2?}");
}

/// The gamut warning measures the nearest build, also for a blue that prints with another one.
#[test]
fn the_gamut_error_of_a_blue_is_that_of_the_nearest_build() {
    let press = &presses()[0];
    let source = srgb_to_lab([0.15, 0.18, 0.61]);
    let nearest = shown(press, [1.0, 1.0, 0.0, 0.0], false).delta_e2000(source);
    let printed = shown(press, press.from_lab(source, Intent::RelativeColorimetric, true), false).delta_e2000(source);
    let error = press.gamut_error(source, true);
    assert!(error < nearest + 0.02 && error < printed - 0.1, "{error}, the nearest build {nearest}, the printed one {printed}");
}

/// CIELAB values that no light has still separate to inks between 0 and 100% within the ink limit.
#[test]
fn values_beyond_light_separate_within_the_ink_limit() {
    for press in presses() {
        for intent in Intent::ALL {
            for bpc in [false, true] {
                for l in [-20.0, 0.0, 50.0, 100.0, 140.0] {
                    for (a, b) in [(-200.0, -200.0), (200.0, -200.0), (0.0, -200.0), (200.0, 200.0), (-200.0, 200.0)] {
                        let inks = press.from_lab(Lab::new(l, a, b), intent, bpc);
                        let fits = inks.iter().all(|v| (0.0..=1.0).contains(v)) && inks.iter().sum::<f32>() <= press.params().tac + 2e-3;
                        assert!(fits, "{} {intent:?} {bpc} L* {l} a* {a} b* {b}: {inks:?}", press.name());
                    }
                }
            }
        }
    }
}

#[test]
fn simulate_paper_tints_white() {
    let c = cms();
    let rel = c.cmyk_to_srgb([0.0; 4], false);
    let abs = c.cmyk_to_srgb([0.0; 4], true);
    assert_eq!(rel, [1.0; 3]);
    assert!(abs[0] < 0.98 && abs[2] < abs[0], "paper is darker and slightly warm: {abs:?}");
}

/// The uncalibrated device formulas keep their numbers next to the press model.
#[test]
fn device_cmyk_keeps_legacy_numbers() {
    assert_eq!(cmyk_to_srgb_naive([1.0, 0.0, 0.0, 0.0]), [0.0, 1.0, 1.0]);
    assert_eq!(srgb_to_cmyk_naive([1.0, 0.0, 0.0]), [0.0, 1.0, 1.0, 0.0]);
}

/// With black-point compensation, sRGB black separates to the black point (a rich black) and
/// displays as black again (hex 000000 -> C75 M68 Y67 K90 -> 000000, not a dark gray).
#[test]
fn generic_cmyk_black_round_trips_with_bpc() {
    let c = cms();
    let cmyk = c.srgb_to_cmyk([0.0; 3], Intent::RelativeColorimetric);
    let back = c.cmyk_to_srgb(cmyk, false).map(|v| (v * 255.0).round() as u8);
    assert_eq!(back, [0, 0, 0], "{cmyk:?}");
    // The paper still shows as white, and without compensation the press black stays a dark gray.
    assert_eq!(c.cmyk_to_srgb([0.0; 4], false), [1.0, 1.0, 1.0]);
    let raw = cms_no_bpc().cmyk_to_srgb(cmyk, false);
    assert!(raw.iter().all(|v| *v > 0.05), "{raw:?}");
}

/// Each ink's 40% and 50% tints gain like CGATS TR 001 (SWOP): the colorimetric tone value increase
/// (Murray–Davies on X for cyan, Y for magenta and black, Z for yellow) is C 20.0, M 17.6, Y 16.8 and
/// K 21.6 points at 50%, and C 20.0, M 17.3, Y 16.7 and K 21.9 points at 40%.
#[test]
fn generic_cmyk_tints_gain_like_tr001() {
    let g = generic();
    let tvi = |ink: usize, a: f32| {
        let ch = [0, 1, 2, 1][ink];
        let mut cmyk = [0.0f32; 4];
        cmyk[ink] = a;
        let tint = g.to_xyz_rel(cmyk)[ch];
        cmyk[ink] = 1.0;
        let solid = g.to_xyz_rel(cmyk)[ch];
        let paper = g.to_xyz_rel([0.0; 4])[ch];
        (paper - tint) / (paper - solid) - a
    };
    for (ink, (at50, at40)) in [(0.200, 0.200), (0.176, 0.173), (0.168, 0.167), (0.216, 0.219)].into_iter().enumerate() {
        assert!((tvi(ink, 0.5) - at50).abs() < 0.002, "ink {ink} at 50%: {}", tvi(ink, 0.5));
        assert!((tvi(ink, 0.4) - at40).abs() < 0.002, "ink {ink} at 40%: {}", tvi(ink, 0.4));
    }
}

/// An ink with no increase at 50% still gains its 40% increase: with cyan's 50% value at 0 and its
/// 40% value at 0.05, a 40% cyan prints as 45% and a 50% cyan as 50%.
#[test]
fn generic_cmyk_keeps_the_40_percent_gain_when_the_50_percent_gain_is_zero() {
    let mut p = swop_like();
    p.tvi50[0] = 0.0;
    p.tvi40[0] = 0.05;
    let g = GenericCmyk::new(p).unwrap();
    assert!((g.gain(0, 0.4) - 0.45).abs() < 1e-5, "{}", g.gain(0, 0.4));
    assert!((g.gain(0, 0.5) - 0.5).abs() < 1e-5, "{}", g.gain(0, 0.5));
}

/// A tone curve whose two measured points make it bend back never prints less ink for more: with
/// cyan's 50% value at 0 and its 40% value at 0.098 (as a measured fit can give), the effective area
/// does not fall anywhere on a 0.1% grid. A 40% value that overflows the curve is rejected.
#[test]
fn generic_cmyk_tone_curves_never_fall() {
    let mut p = swop_like();
    p.tvi50[0] = 0.0;
    p.tvi40[0] = 0.098;
    let g = GenericCmyk::new(p).unwrap();
    let mut last = g.gain(0, 0.0);
    for n in 1..=1000 {
        let a = n as f32 / 1000.0;
        let e = g.gain(0, a);
        assert!(e >= last, "{a}: {e} < {last}");
        last = e;
    }
    assert!((g.gain(0, 0.4) - 0.498).abs() < 1e-5, "{}", g.gain(0, 0.4));
    let mut p = swop_like();
    p.tvi40[0] = f32::MAX;
    assert!(GenericCmyk::new(p).is_err());
}

/// A tone value increase whose curve overflows at no ink or full ink is rejected, so every model
/// the constructor accepts gives paper white for no ink.
#[test]
fn generic_cmyk_rejects_a_tone_curve_that_overflows() {
    let mut p = swop_like();
    p.tvi50[0] = -2e38;
    p.tvi40[0] = -2.3e38;
    assert!(matches!(GenericCmyk::new(p), Err(CmsError::InvalidArgument(_))));
}

/// More of any ink never makes a Generic CMYK color lighter, in any XYZ channel: on a 10% grid of
/// builds within the 300% ink limit, adding 10% of one ink keeps X, Y and Z or lowers them.
#[test]
fn generic_cmyk_more_ink_is_never_lighter() {
    let g = generic();
    let steps = (0..=10).map(|i| i as f32 / 10.0);
    for c in steps.clone() {
        for m in steps.clone() {
            for y in steps.clone() {
                for k in steps.clone() {
                    let base = [c, m, y, k];
                    if base.iter().sum::<f32>() > 3.0 - 0.1 + 1e-4 {
                        continue;
                    }
                    let x0 = g.to_xyz_rel(base);
                    for ink in 0..4 {
                        if base[ink] >= 1.0 {
                            continue;
                        }
                        let mut more = base;
                        more[ink] += 0.1;
                        let x1 = g.to_xyz_rel(more);
                        assert!((0..3).all(|ch| x1[ch] <= x0[ch] + 1e-5), "{base:?} plus ink {ink}: {x0:?} to {x1:?}");
                    }
                }
            }
        }
    }
}

/// sRGB black separates to 90% black under neutral CMY that fills the 300% ink limit, light grays
/// carry no black, and black rises steadily from the light end of the gray ramp to the dark end.
#[test]
fn generic_cmyk_black_generation_follows_the_black_curve() {
    let c = cms();
    let black = c.srgb_to_cmyk([0.0; 3], Intent::RelativeColorimetric);
    assert!((black[3] - 0.9).abs() < 0.005, "{black:?}");
    assert!((black.iter().sum::<f32>() - 3.0).abs() < 0.01, "{black:?}");
    let lab = c.cmyk_to_lab(black);
    assert!(lab.a.abs() < 0.05 && lab.b.abs() < 0.05, "neutral: {lab:?}");
    let light = c.srgb_to_cmyk([0.7; 3], Intent::RelativeColorimetric);
    assert_eq!(light[3], 0.0, "{light:?}");
    let mut prev = 0.0;
    for v in (0..=50).rev().map(|i| i as f32 / 50.0) {
        let k = c.srgb_to_cmyk([v; 3], Intent::RelativeColorimetric)[3];
        assert!(k >= prev - 1e-4, "gray {v}: K {k} after {prev}");
        prev = k;
    }
}

/// A color whose solve holds an ink at a bound separates to the same inks when its values change by
/// a few float steps: hex f01482 (cyan held at 0) and hex ed1e79 (magenta held at 100%), each with
/// its red stepped one `f32` at a time over 4,001 values (about 0.00024 in all), stay within 0.001
/// on every ink.
#[test]
fn generic_cmyk_separates_nearby_colors_at_the_gamut_edge_alike() {
    let c = cms();
    let spread = |pink: [f32; 3]| {
        let (mut lo, mut hi) = ([f32::MAX; 4], [f32::MIN; 4]);
        for step in -2000i32..=2000 {
            let mut rgb = pink;
            rgb[0] = f32::from_bits(pink[0].to_bits().wrapping_add_signed(step));
            let ink = c.srgb_to_cmyk(rgb, Intent::RelativeColorimetric);
            assert!(ink.iter().all(|v| v.is_finite()), "{rgb:?} separates to {ink:?}");
            for i in 0..4 {
                lo[i] = lo[i].min(ink[i]);
                hi[i] = hi[i].max(ink[i]);
            }
        }
        (lo, hi)
    };
    let (lo, hi) = spread([240.0f32 / 255.0, 20.0 / 255.0, 130.0 / 255.0]);
    assert!((0..4).all(|i| hi[i] - lo[i] < 1e-3), "{lo:?} to {hi:?}");
    assert_eq!(lo[0], 0.0, "{lo:?}");
    let (lo, hi) = spread([237.0f32 / 255.0, 30.0 / 255.0, 121.0 / 255.0]);
    assert!((0..4).all(|i| hi[i] - lo[i] < 1e-3), "{lo:?} to {hi:?}");
    assert_eq!(hi[1], 1.0, "{hi:?}");
}

/// A color whose solve holds cyan and magenta at 1 separates to the same inks when its values change
/// by a few float steps: sRGB (0, 0, 0.25) with its blue stepped one `f32` at a time over 121 values
/// stays within 0.001 on every ink.
#[test]
fn generic_cmyk_separates_nearby_colors_with_inks_at_full_alike() {
    let c = cms();
    let (mut lo, mut hi) = ([f32::MAX; 4], [f32::MIN; 4]);
    for step in -60i32..=60 {
        let blue = f32::from_bits(0.25f32.to_bits().wrapping_add_signed(step));
        let ink = c.srgb_to_cmyk([0.0, 0.0, blue], Intent::RelativeColorimetric);
        assert!(ink.iter().all(|v| v.is_finite()), "{:?} separates to {ink:?}", [0.0, 0.0, blue]);
        for i in 0..4 {
            lo[i] = lo[i].min(ink[i]);
            hi[i] = hi[i].max(ink[i]);
        }
    }
    assert!((0..4).all(|i| hi[i] - lo[i] < 1e-3), "{lo:?} to {hi:?}");
    assert_eq!((lo[0], lo[1]), (1.0, 1.0), "{lo:?}");
}

/// With an ink limit below 100%, black alone stays within it: in the black point and in the
/// separation of a dark gray.
#[test]
fn black_stays_within_a_low_ink_limit() {
    let g = GenericCmyk::new(GenericCmykParams { tac: 0.8, ..swop_like() }).unwrap();
    let bp = g.black_point_build();
    assert!(bp.iter().sum::<f32>() <= 0.8 + 1e-4, "{bp:?}");
    for intent in Intent::ALL {
        let ink = g.from_srgb([0.05; 3], intent, true);
        assert!(ink.iter().sum::<f32>() <= 0.8 + 1e-3, "{intent:?}: {ink:?}");
    }
}

/// With no ink budget the paper still displays as white.
#[test]
fn a_zero_ink_limit_keeps_the_paper_white() {
    let g = GenericCmyk::new(GenericCmykParams { tac: 0.0, ..swop_like() }).unwrap();
    assert_eq!(g.black_point_build(), [0.0; 4]);
    assert_eq!(g.to_srgb([0.0; 4], false, true), [1.0; 3]);
}

/// With a tiny ink budget, source black still separates to the black point and displays as black.
#[test]
fn a_tiny_ink_limit_keeps_black_black() {
    let g = GenericCmyk::new(GenericCmykParams { tac: 0.0001, ..swop_like() }).unwrap();
    let ink = g.from_srgb([0.0; 3], Intent::RelativeColorimetric, true);
    assert_eq!(ink, g.black_point_build());
    let rgb = g.to_srgb(ink, false, true);
    assert!(rgb.iter().all(|v| *v < 0.01), "{ink:?} shows as {rgb:?}");
    let g = GenericCmyk::new(GenericCmykParams { tac: 0.00001, ..swop_like() }).unwrap();
    assert_eq!(g.from_srgb([1.0; 3], Intent::RelativeColorimetric, true), [0.0; 4], "white stays paper");
}

/// A black curve that never reaches the black point's black is accepted, and the black point's
/// black is capped at the curve's maximum.
#[test]
fn a_black_curve_below_the_black_point_caps_the_black_point() {
    let mut p = swop_like();
    for knot in &mut p.bg.curve {
        knot.1 = 0.0;
    }
    p.bg.black_point_k = 1.0;
    let g = GenericCmyk::new(p).unwrap();
    assert_eq!(g.black_point_build()[3], 0.0);
    let g = generic();
    for intent in [Intent::Perceptual, Intent::RelativeColorimetric, Intent::Saturation] {
        let ink = g.from_srgb([0.0; 3], intent, true);
        assert_eq!(ink, g.black_point_build(), "{intent:?}");
    }
}

/// A curve below the requested black point still allows forward conversion.
#[test]
fn a_black_curve_below_the_black_point_keeps_forward_colors() {
    let plain = generic();
    let mut p = swop_like();
    for knot in &mut p.bg.curve {
        knot.1 *= 0.5;
    }
    let g = GenericCmyk::new(p).unwrap();
    for build in [[0.0; 4], [0.2, 0.4, 0.6, 0.1], [0.0, 0.0, 0.0, 1.0]] {
        assert_eq!(g.to_lab_rel(build), plain.to_lab_rel(build), "{build:?}");
        assert_eq!(g.to_lab_abs(build), plain.to_lab_abs(build), "{build:?}");
    }
    let black = g.black_point_build();
    assert!(black[3] <= 0.5, "{black:?}");
    for intent in [Intent::Perceptual, Intent::RelativeColorimetric, Intent::Saturation] {
        let ink = g.from_lab(Lab::new(0.0, 0.0, 0.0), intent, true);
        assert_eq!(ink, black, "{intent:?}");
        let rgb = g.to_srgb(ink, false, true);
        assert!(rgb.iter().all(|v| *v < 0.01), "{intent:?}: {ink:?} shows as {rgb:?}");
    }
}

/// With a tiny ink budget, near-black grays display darker than paper white.
#[test]
fn a_tiny_ink_limit_keeps_near_black_dark() {
    let g = GenericCmyk::new(GenericCmykParams { tac: 0.0001, ..swop_like() }).unwrap();
    let src = Lab::new(0.001, 0.00001, -0.00001);
    assert!(lab_to_xyz(src).iter().any(|v| *v > 1e-6), "the source is outside the exact-black shortcut");
    let paper = xyz_to_lab(g.display_xyz([0.0; 4], false, true));
    for intent in [Intent::Perceptual, Intent::RelativeColorimetric, Intent::Saturation] {
        let ink = g.from_lab(src, intent, true);
        assert!(ink.iter().any(|v| *v > 0.0), "{intent:?}: {ink:?}");
        assert!(ink.iter().sum::<f32>() <= g.params().tac, "{intent:?}: {ink:?}");
        let shown = xyz_to_lab(g.display_xyz(ink, false, true));
        assert!(shown.l < paper.l * 0.5, "{intent:?}: {ink:?} shows as {shown:?}, paper {paper:?}");
    }
}

/// With a tiny ink budget, a neutral ramp from black to white displays in order, without a jump
/// from black to white between neighboring grays.
#[test]
fn a_tiny_ink_limit_keeps_a_gray_ramp_in_order() {
    let g = GenericCmyk::new(GenericCmykParams { tac: 0.0001, ..swop_like() }).unwrap();
    for intent in [Intent::Perceptual, Intent::RelativeColorimetric, Intent::Saturation] {
        let mut prev = -1.0f32;
        for i in 0..=50 {
            let ink = g.from_lab(Lab::new(i as f32 * 2.0, 0.0, 0.0), intent, true);
            assert!(ink.iter().sum::<f32>() <= g.params().tac + 1e-6, "{intent:?} L {}: {ink:?}", i * 2);
            let shown = xyz_to_lab(g.display_xyz(ink, false, true)).l;
            assert!(shown >= prev - 0.5, "{intent:?} L {}: shows {shown}, the darker step before showed {prev}", i * 2);
            assert!(shown - prev.max(0.0) < 25.0, "{intent:?} L {}: shows {shown} after {prev}", i * 2);
            prev = shown;
        }
        assert!(prev > 95.0, "{intent:?}: white shows as {prev}");
    }
}

/// At zero ink, the gamut grid evaluates paper white once.
#[test]
fn a_zero_ink_limit_samples_paper_once() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Count(Arc<AtomicUsize>);
    impl Correction for Count {
        fn at(&self, _: [f32; 4]) -> [f32; 3] {
            self.0.fetch_add(1, Ordering::Relaxed);
            [0.0; 3]
        }
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let g = GenericCmyk::with_correction(GenericCmykParams { tac: 0.0, ..swop_like() }, Box::new(Count(Arc::clone(&calls)))).unwrap();
    calls.store(0, Ordering::Relaxed);
    g.gbd();
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    g.gbd();
    assert_eq!(calls.load(Ordering::Relaxed), 1, "the descriptor is cached");
}

/// A small ink limit still leaves a gamut with chroma in the hue of each single ink.
#[test]
fn a_small_ink_limit_keeps_a_gamut() {
    let g = GenericCmyk::new(GenericCmykParams { tac: 0.05, ..swop_like() }).unwrap();
    for build in [[0.05, 0.0, 0.0, 0.0], [0.0, 0.05, 0.0, 0.0], [0.0, 0.0, 0.05, 0.0]] {
        let lab = g.to_lab_rel(build);
        assert!(g.max_chroma(lab.l, lab.hue()) > 0.5 * lab.chroma(), "{build:?}: {lab:?}");
    }
}

/// With any ink limit the gamut holds the light tints of each single ink, and no chroma at the
/// paper.
#[test]
fn the_gamut_holds_the_light_tints_of_each_ink() {
    for tac in [0.001, 0.05, 0.5, 0.999, 1.0, 3.0] {
        let g = GenericCmyk::new(GenericCmykParams { tac, ..swop_like() }).unwrap();
        for ink in 0..3 {
            for amount in [0.001, 0.02, 0.05, 0.1, 0.2] {
                if amount > tac {
                    continue;
                }
                let mut build = [0.0; 4];
                build[ink] = amount;
                let lab = g.to_lab_rel(build);
                let most = g.max_chroma(lab.l, lab.hue());
                assert!(most > 0.8 * lab.chroma(), "limit {tac}, {build:?}: {lab:?} has more chroma than {most}");
                assert_eq!(g.max_chroma(100.0, lab.hue()), 0.0, "limit {tac}, {build:?}");
            }
        }
    }
}

/// A number that is not finite, or a negative ink limit, is refused with an error.
#[test]
fn bad_parameters_are_refused() {
    for p in [
        GenericCmykParams { tac: f32::NAN, ..swop_like() },
        GenericCmykParams { tac: -0.1, ..swop_like() },
        GenericCmykParams { tvi50: [0.2, f32::INFINITY, 0.2, 0.2], ..swop_like() },
        GenericCmykParams { paper: Lab::new(f32::NAN, 0.0, 0.0), ..swop_like() },
        GenericCmykParams { bg: BlackGeneration { shortfall: f32::NAN, ..swop_like().bg }, ..swop_like() },
        GenericCmykParams { paper: Lab::new(0.0, 0.0, 0.0), ..swop_like() },
        {
            let mut p = swop_like();
            p.bg.curve[3].0 = p.bg.curve[2].0;
            p
        },
    ] {
        assert!(matches!(GenericCmyk::new(p.clone()), Err(CmsError::InvalidArgument(_))), "{p:?}");
    }
}

/// Building the black point never asks a correction about negative ink, even when the ink limit
/// leaves C and M next to zero.
#[test]
fn black_point_probes_stay_within_the_ink_range() {
    struct InRange;
    impl Correction for InRange {
        fn at(&self, cmyk: [f32; 4]) -> [f32; 3] {
            assert!(cmyk.iter().all(|v| (0.0..=1.0).contains(v)), "{cmyk:?}");
            [0.0; 3]
        }
    }
    GenericCmyk::with_correction(GenericCmykParams { tac: 0.9003, ..swop_like() }, Box::new(InRange)).unwrap();
}

/// A correction adds its Lab offset to the model, and XYZ follows the corrected Lab.
#[test]
fn a_correction_shifts_the_model_lab() {
    struct Shift;
    impl Correction for Shift {
        fn at(&self, cmyk: [f32; 4]) -> [f32; 3] {
            [-2.0 * cmyk[0], cmyk[1], -0.5 * cmyk[2]]
        }
    }
    let plain = generic();
    let shifted = GenericCmyk::with_correction(swop_like(), Box::new(Shift)).unwrap();
    let build = [0.5, 0.2, 0.1, 0.0];
    let (a, b) = (plain.to_lab_rel(build), shifted.to_lab_rel(build));
    assert!((b.l - (a.l - 1.0)).abs() < 1e-4 && (b.a - (a.a + 0.2)).abs() < 1e-4 && (b.b - (a.b - 0.05)).abs() < 1e-4, "{a:?} {b:?}");
    assert_eq!(shifted.to_lab_rel([0.0; 4]), plain.to_lab_rel([0.0; 4]), "the paper stays white");
    let back = xyz_to_lab(shifted.to_xyz_rel(build));
    assert!(back.delta_e2000(b) < 1e-2, "{back:?} {b:?}");
}
