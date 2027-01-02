use super::*;
use crate::Intent;
use crate::lab_f32::{srgb_linear, srgb_to_lab};
use crate::press_fixtures::{hsb, presses, rgb, shown};
use crate::press_generic::{GenericCmyk, GenericCmykParams, lab_differences, swop_like};

/// OKLab of encoded sRGB, with the published matrices for linear sRGB.
fn srgb_to_oklab(srgb: [f32; 3]) -> [f64; 3] {
    let [r, g, b] = srgb_linear(srgb).map(f64::from);
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
    ]
}

/// How far, in degrees, the OKLab hue turns from sRGB `a` to sRGB `b`.
fn turn(a: [f32; 3], b: [f32; 3]) -> f64 {
    let [a, b] = [a, b].map(srgb_to_oklab);
    (a[1] * b[2] - a[2] * b[1]).atan2(a[1] * b[1] + a[2] * b[2]).to_degrees()
}

/// The conversion from CIELAB gives the OKLab of the published matrices.
#[test]
fn oklab_of_cielab_is_the_published_one() {
    for hex in [0xff_ffff, 0x80_8080, 0x00_00ff, 0x7f_00ff, 0xff_6600, 0x00_ff00] {
        let (got, want) = (oklab(cones(srgb_to_lab(rgb(hex)))), srgb_to_oklab(rgb(hex)));
        let off = (0..3).map(|i| (f64::from(got[i]) - want[i]).abs()).fold(0.0, f64::max);
        assert!(off < 1e-3, "#{hex:06x}: {got:?}, not {want:?}");
    }
}

/// Blues no press prints come out as the blue nearest in look, within the ink limit.
#[test]
fn strong_blues_print_blue() {
    for press in presses() {
        let name = press.name();
        for intent in [Intent::Perceptual, Intent::RelativeColorimetric, Intent::Saturation] {
            for blue in [0x00_00ff, 0x1e_5aff, 0x00_50ff, 0x33_66cc, 0x66_33cc, 0x7f_00ff] {
                let inks = press.from_srgb(rgb(blue), intent, true);
                let turned = turn(rgb(blue), press.to_srgb(inks, false, true));
                assert!(turned.abs() < 10.0, "{name} {intent:?} #{blue:06x}: the hue turns by {turned:.1}° with {inks:?}");
                assert!(inks.iter().sum::<f32>() < 3.001, "{name} {intent:?} #{blue:06x}: {inks:?}");
            }
        }
    }
}

/// Without black-point compensation a strong blue prints blue, and no dark blue is grayed with
/// yellow or magenta to get darker, or ends clearly farther from its source than the CIELAB match.
#[track_caller]
fn navies_stay_saturated(intent: Intent) {
    let on_paper = intent == Intent::AbsoluteColorimetric;
    for press in presses() {
        let name = press.name();
        let blue = turn(rgb(0x00_00ff), press.to_srgb(press.from_srgb(rgb(0x00_00ff), intent, false), on_paper, false));
        assert!(blue.abs() < 10.0, "{name} {intent:?}: the hue of blue turns by {blue:.1}°");
        for step in 0..13 * 9 * 9u16 {
            let [hue, saturation, value] = [step / 81, step / 9 % 9, step % 9].map(f32::from);
            let color = hsb(200.0 + 5.0 * hue, 0.4 + 0.075 * saturation, 0.25 + 0.05 * value);
            let source = srgb_to_lab(color);
            let [c, m, y, k] = press.from_srgb(color, intent, false);
            let target = press.gamut_map(source, intent, false);
            let differences = |[c, m, y]: [f32; 3]| lab_differences(press.to_lab_rel([c, m, y, k]), target);
            let cielab = GenericCmyk::least_squares(differences, [c, m, y], 1e-6).0;
            assert!(m < cielab[1] + 0.002 && y < cielab[2] + 0.002, "{name} {intent:?} {color:?}: {:?}, not {cielab:?}", [c, m, y, k]);
            let off = |[c, m, y]: [f32; 3]| {
                let printed = if on_paper { press.to_lab_abs([c, m, y, k]) } else { press.to_lab_rel([c, m, y, k]) };
                printed.delta_e2000(source)
            };
            let farther = off([c, m, y]) - off(cielab);
            assert!(farther < 0.9, "{name} {intent:?} {color:?}: ΔE2000 {farther:.2} farther with {:?} than with {cielab:?}", [c, m, y, k]);
        }
    }
}

#[test]
fn absolute_colorimetric_keeps_navies() {
    navies_stay_saturated(Intent::AbsoluteColorimetric);
}

#[test]
fn relative_colorimetric_without_compensation_keeps_navies() {
    navies_stay_saturated(Intent::RelativeColorimetric);
}

/// Under a low ink limit too, a blue ends hardly farther from its source than the CIELAB match that
/// keeps the limit.
#[test]
fn a_low_ink_limit_keeps_blues_near_their_source() {
    const LIMIT: f32 = 1.8;
    let press = GenericCmyk::new(GenericCmykParams { tac: LIMIT, ..swop_like() }).unwrap();
    for step in 0..13 * 5 * 9u16 {
        let [hue, saturation, value] = [step / 45, step / 9 % 5, step % 9].map(f32::from);
        let color = hsb(200.0 + 7.5 * hue, 0.6 + 0.1 * saturation, 0.4 + 0.075 * value);
        let source = srgb_to_lab(color);
        let [c, m, y, k] = press.from_srgb(color, Intent::RelativeColorimetric, false);
        let differences = |[c, m, y]: [f32; 3]| lab_differences(press.to_lab_rel([c, m, y, k]), source);
        let cielab = GenericCmyk::least_squares(differences, [c, m, y], 1e-6).0;
        let scale = ((LIMIT - k) / cielab.iter().sum::<f32>()).min(1.0);
        let off = |[c, m, y]: [f32; 3]| press.to_lab_rel([c, m, y, k]).delta_e2000(source);
        let farther = off([c, m, y]) - off(cielab.map(|v| v * scale));
        assert!(farther < 0.85, "{color:?}: ΔE2000 {farther:.2} farther with {:?} than with {cielab:?} times {scale}", [c, m, y, k]);
    }
}

/// Printable colors and hues other than blue and violet keep the inks of the CIELAB match.
#[test]
fn printable_colors_and_other_hues_keep_their_inks() {
    const PRINTABLE: f32 = 1e-4;
    // The search for the inks of a color that no build prints ends at slightly different ones on each platform.
    const UNPRINTABLE: f32 = 1e-3;
    let press = &presses()[0];
    for (color, inks, within) in [
        (0x87_ceeb, [0.436_576, 0.028_987, 0.048_556, 0.0], PRINTABLE),
        (0x5a_7d9a, [0.702_336, 0.463_939, 0.273_601, 0.001_476], PRINTABLE),
        (0x80_8080, [0.505_193, 0.422_055, 0.420_323, 0.074_751], PRINTABLE),
        (0xf1_c27d, [0.058_455, 0.256_613, 0.564_754, 0.0], PRINTABLE),
        (0x00_ffff, [0.747_620, 0.0, 0.314_442, 0.0], UNPRINTABLE),
        (0xc0_00a0, [0.260_649, 1.0, 0.0, 0.0], UNPRINTABLE),
        (0xff_6600, [0.0, 0.728_752, 1.0, 0.0], UNPRINTABLE),
    ] {
        let got = press.from_srgb(rgb(color), Intent::RelativeColorimetric, true);
        let moved = |from: [f32; 4]| (0..4).map(|ink| (got[ink] - from[ink]).abs()).fold(0.0, f32::max);
        let cielab = press.build_for(srgb_to_lab(rgb(color)), Intent::RelativeColorimetric, true, |_| None);
        assert!(moved(cielab) < 1e-4, "#{color:06x}: {got:?}, not {cielab:?}");
        assert!(moved(inks) < within, "#{color:06x}: {got:?}, not {inks:?}");
    }
}

/// What `steps` + 1 colors from sRGB `from` to `to` show as when printed.
fn ramp(press: &GenericCmyk, [from, to]: [u32; 2], steps: u16) -> Vec<Lab> {
    let [from, to] = [from, to].map(rgb);
    let at = |i: u16| {
        let t = f32::from(i) / f32::from(steps);
        let color = [0, 1, 2].map(|c| from[c] + (to[c] - from[c]) * t);
        shown(press, press.from_srgb(color, Intent::RelativeColorimetric, true), false)
    };
    (0..=steps).map(at).collect()
}

/// Neighboring colors on fine ramps through blue stay close, also where they leave the gamut.
#[test]
fn ramps_through_blue_have_no_steps() {
    let ramps = [[0x00_0000, 0x00_00ff], [0x00_00ff, 0xff_ffff], [0x00_50ff, 0xa0_d8ff], [0x33_66cc, 0x00_00ff]];
    for press in presses() {
        for ends in ramps {
            let shown = ramp(press, ends, 2048);
            let step = shown.windows(2).map(|w| w[0].delta_e76(w[1])).fold(0.0, f32::max);
            assert!(step < 1.2, "{}: ΔE {step:.2} on {ends:06x?}", press.name());
        }
    }
}

/// Ramps through violet, where one match gives way to the other, show no edge: the color changes
/// evenly and does not turn dark and light again.
#[test]
fn ramps_through_violet_have_no_dark_edge() {
    // The most ΔE2000 over 1/32 of the ramp, and the most L* that it falls by in all.
    let ramps = [([0x00_00ff, 0xff_00ff], [1.8, 2.1, 2.5], 2.5), ([0xff_00ff, 0x00_ffff], [4.6, 5.6, 4.6], 11.0)];
    assert_eq!(presses().len(), 3, "each press has its limit");
    for (p, press) in presses().iter().enumerate() {
        for (ends, fastest, falls) in ramps {
            let shown = ramp(press, ends, 512);
            let change = shown.windows(17).map(|w| w[0].delta_e2000(w[16])).fold(0.0, f32::max);
            assert!(change < fastest[p], "{}: ΔE2000 {change:.2} over 1/32 of {ends:06x?}", press.name());
            let fall: f32 = shown.windows(2).map(|w| (w[0].l - w[1].l).max(0.0)).sum();
            assert!(fall < falls, "{}: L* falls by {fall:.1} on {ends:06x?}", press.name());
        }
    }
}

/// The same for CIELAB blues outside sRGB, of wide RGB spaces and beyond any light.
#[test]
fn ramps_through_lab_blues_have_no_steps() {
    let ramps = [[[20.0, 30.0, -128.0], [90.0, 0.0, 0.0]], [[0.0, 0.0, -128.0], [80.0, 0.0, -128.0]]];
    for press in presses() {
        let name = press.name();
        let print = |l, a, b| shown(press, press.from_lab(Lab::new(l, a, b), Intent::RelativeColorimetric, true), false);
        for [from, to] in ramps {
            let at = |i: u16| {
                let [l, a, b] = [0, 1, 2].map(|c| from[c] + (to[c] - from[c]) * f32::from(i) / 256.0);
                print(l, a, b)
            };
            let shown: Vec<_> = (0..=256).map(at).collect();
            let step = shown.windows(2).map(|w| w[0].delta_e76(w[1])).fold(0.0, f32::max);
            assert!(step < 1.2, "{name}: ΔE {step:.2} from {from:?} to {to:?}");
        }
        // An ink that the first match puts on its bound in one tiny step leaves the others to move.
        let step = print(12.121_084, 42.139_187, -69.127_52).delta_e76(print(12.279_499, 42.376_564, -69.516_93));
        assert!(step < 1.0, "{name}: ΔE {step:.2} between neighbors");
    }
}
