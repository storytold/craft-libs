use craft_blitter::{BlendMode, BlitOptions, composite};

const EPS: f32 = 1e-5;

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < EPS
}

fn eval_channel(mode: BlendMode, cb: f32, cs: f32, hdr: bool) -> f32 {
    composite([cb, cb, cb, 1.0], [cs, cs, cs, 1.0], BlitOptions::new(mode, 1.0).with_hdr(hdr))[0]
}

fn eval_rgb(mode: BlendMode, cb: [f32; 3], cs: [f32; 3], hdr: bool) -> [f32; 3] {
    let out = composite([cb[0], cb[1], cb[2], 1.0], [cs[0], cs[1], cs[2], 1.0], BlitOptions::new(mode, 1.0).with_hdr(hdr));
    [out[0], out[1], out[2]]
}

fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

#[test]
fn all_modes_stay_finite_and_in_unit_gamut_for_sdr() {
    assert_eq!(BlendMode::W3C_MODES.len(), 16);
    assert_eq!(BlendMode::LAYER_MODES.len(), 26);
    assert_eq!(BlendMode::ALL.len(), 32);

    let samples = [[0.0f32, 0.0, 0.0], [1.0, 1.0, 1.0], [0.5, 0.5, 0.5], [0.2, 0.5, 0.9], [0.8, 0.25, 0.1]];
    for mode in BlendMode::ALL {
        for cb in samples {
            for cs in samples {
                let out = eval_rgb(mode, cb, cs, false);
                for ch in out {
                    assert!(ch.is_finite() && (-EPS..=1.0 + EPS).contains(&ch), "{mode:?}({cb:?}, {cs:?}) -> {out:?}");
                }
            }
        }
    }
}

#[test]
fn w3c_separable_formulas_and_identities() {
    // W3C Compositing and Blending Level 1, §10.1:
    // https://www.w3.org/TR/compositing-1/#blendingseparable
    for cb in [0.0f32, 0.15, 0.25, 0.5, 0.75, 1.0] {
        assert!(close(eval_channel(BlendMode::Normal, cb, 0.35, false), 0.35));
        assert!(close(eval_channel(BlendMode::Multiply, cb, 1.0, false), cb));
        assert!(close(eval_channel(BlendMode::Multiply, cb, 0.0, false), 0.0));
        assert!(close(eval_channel(BlendMode::Screen, cb, 0.0, false), cb));
        assert!(close(eval_channel(BlendMode::Screen, cb, 1.0, false), 1.0));
        assert!(close(eval_channel(BlendMode::Darken, cb, 1.0, false), cb));
        assert!(close(eval_channel(BlendMode::Lighten, cb, 0.0, false), cb));
        assert!(close(eval_channel(BlendMode::Difference, cb, 0.0, false), cb));
        assert!(close(eval_channel(BlendMode::Exclusion, cb, 0.0, false), cb));
        assert!(close(eval_channel(BlendMode::HardLight, cb, 0.5, false), cb));
        assert!(close(eval_channel(BlendMode::SoftLight, cb, 0.5, false), cb));
        assert!(close(eval_channel(BlendMode::Overlay, 0.5, cb, false), cb));
    }

    assert!(close(eval_channel(BlendMode::Multiply, 0.4, 0.5, false), 0.2));
    assert!(close(eval_channel(BlendMode::Screen, 0.4, 0.5, false), 0.7));
    assert!(close(eval_channel(BlendMode::Overlay, 0.2, 0.6, false), 0.24));
    assert!(close(eval_channel(BlendMode::HardLight, 0.2, 0.6, false), 0.36));
    assert!(close(eval_channel(BlendMode::Difference, 0.2, 0.7, false), 0.5));
    assert!(close(eval_channel(BlendMode::Exclusion, 0.5, 0.5, false), 0.5));

    // SoftLight cubic D(cb) for cb <= 0.25 vs sqrt(cb) for cb > 0.25 (W3C §10.1.10).
    let d_cubic = ((16.0 * 0.2 - 12.0) * 0.2 + 4.0) * 0.2;
    assert!(close(eval_channel(BlendMode::SoftLight, 0.2, 0.75, false), 0.2 + 0.5 * (d_cubic - 0.2)));
    assert!(close(eval_channel(BlendMode::SoftLight, 0.64, 0.75, false), 0.64 + 0.5 * (0.8 - 0.64)));
    assert!(close(eval_channel(BlendMode::SoftLight, 0.25, 0.8, false), 0.25 + 0.6 * (0.5 - 0.25)));
}

#[test]
fn w3c_vs_classic_color_burn_and_dodge_corners() {
    assert_eq!(eval_channel(BlendMode::ColorBurn, 1.0, 0.0, false), 1.0);
    assert_eq!(eval_channel(BlendMode::ClassicColorBurn, 1.0, 0.0, false), 0.0);
    assert_eq!(eval_channel(BlendMode::ColorBurn, 0.5, 0.0, false), 0.0);
    assert!(close(eval_channel(BlendMode::ColorBurn, 0.75, 0.5, false), 0.5));
    assert_eq!(eval_channel(BlendMode::ColorBurn, 0.9999, 0.0, false), 0.0);

    assert_eq!(eval_channel(BlendMode::ColorDodge, 0.0, 1.0, false), 0.0);
    assert_eq!(eval_channel(BlendMode::ClassicColorDodge, 0.0, 1.0, false), 1.0);
    assert_eq!(eval_channel(BlendMode::ColorDodge, 0.5, 1.0, false), 1.0);
    assert!(close(eval_channel(BlendMode::ColorDodge, 0.25, 0.5, false), 0.5));
    assert_eq!(eval_channel(BlendMode::ColorDodge, 0.0001, 1.0, false), 1.0);
}

#[test]
fn khronos_extended_separable_modes() {
    assert_eq!(eval_channel(BlendMode::VividLight, 1.0, 0.0, false), 0.0);
    assert_eq!(eval_channel(BlendMode::VividLight, 0.0, 1.0, false), 1.0);
    assert!(close(eval_channel(BlendMode::VividLight, 0.37, 0.5, false), 0.37));
    assert!(close(eval_channel(BlendMode::VividLight, 0.75, 0.25, false), 0.5));
    assert!(close(eval_channel(BlendMode::VividLight, 0.25, 0.75, false), 0.5));

    assert_eq!(eval_channel(BlendMode::HardMix, 0.0, 1.0, false), 1.0);
    assert_eq!(eval_channel(BlendMode::HardMix, 1.0, 0.0, false), 1.0);
    assert_eq!(eval_channel(BlendMode::HardMix, 0.6, 0.4, false), 1.0);
    assert_eq!(eval_channel(BlendMode::HardMix, 0.6, 0.39, false), 0.0);

    assert!(close(eval_channel(BlendMode::LinearBurn, 0.7, 0.6, false), 0.3));
    assert_eq!(eval_channel(BlendMode::LinearBurn, 0.3, 0.4, false), 0.0);
    assert_eq!(eval_channel(BlendMode::LinearDodge, 0.7, 0.6, false), 1.0);
    assert!(close(eval_channel(BlendMode::LinearDodge, 1.5, 0.75, true), 2.25));
    assert!(close(eval_channel(BlendMode::LinearLight, 0.4, 0.6, false), 0.6));
    assert!(close(eval_channel(BlendMode::PinLight, 0.6, 0.2, false), 0.4));
    assert!(close(eval_channel(BlendMode::PinLight, 0.3, 0.8, false), 0.6));
    assert!(close(eval_channel(BlendMode::Subtract, 0.7, 0.25, false), 0.45));
    assert_eq!(eval_channel(BlendMode::Subtract, 0.2, 0.7, false), 0.0);
}

#[test]
fn adobe_divide_and_darker_lighter_color() {
    assert_eq!(eval_channel(BlendMode::Divide, 0.0, 0.0, false), 0.0);
    assert_eq!(eval_channel(BlendMode::Divide, -0.5, 0.0, false), 0.0);
    assert_eq!(eval_channel(BlendMode::Divide, 0.5, 0.0, false), 1.0);
    assert_eq!(eval_channel(BlendMode::Divide, 3.0, 0.0, true), 1.0);
    assert!(close(eval_channel(BlendMode::Divide, 0.4, 0.8, false), 0.5));
    assert_eq!(eval_channel(BlendMode::Divide, 2.0, 0.5, false), 1.0);
    assert!(close(eval_channel(BlendMode::Divide, 2.0, 0.5, true), 4.0));

    let a = [0.9f32, 0.0, 0.0];
    let b = [0.0f32, 0.5, 0.5];
    assert_eq!(eval_rgb(BlendMode::DarkerColor, a, b, false), a);
    assert_eq!(eval_rgb(BlendMode::DarkerColor, b, a, false), a);
    assert_eq!(eval_rgb(BlendMode::LighterColor, a, b, false), b);
    assert_eq!(eval_rgb(BlendMode::LighterColor, b, a, false), b);
}

#[test]
fn w3c_non_separable_modes_and_hdr_gamut() {
    let cb = [0.2f32, 0.5, 0.9];
    let cs = [0.8f32, 0.3, 0.1];

    for mode in [BlendMode::Hue, BlendMode::Saturation, BlendMode::Color] {
        let out = eval_rgb(mode, cb, cs, false);
        assert!((lum(out) - lum(cb)).abs() < 1e-4, "{mode:?}: {out:?}");
    }
    let lum_out = eval_rgb(BlendMode::Luminosity, cb, cs, false);
    assert!((lum(lum_out) - lum(cs)).abs() < 1e-4);

    let desat = eval_rgb(BlendMode::Saturation, cb, [0.5; 3], false);
    assert!(sat(desat) < 1e-5);
    assert!((desat[0] - lum(cb)).abs() < 1e-5);

    let hdr_out = eval_rgb(BlendMode::Luminosity, [0.5, 0.25, 0.125], [2.0; 3], true);
    assert!(hdr_out[0] > 1.0);
    assert!((lum(hdr_out) - 2.0).abs() < 1e-4);

    for mode in [BlendMode::Hue, BlendMode::Saturation, BlendMode::Color, BlendMode::Luminosity] {
        let g = eval_rgb(mode, [2.0; 3], [4.0; 3], true);
        assert!(g.iter().all(|v| v.is_finite()));
    }
}

#[test]
fn pegtop_and_paint_net_modes() {
    assert!(close(eval_channel(BlendMode::Reflect, 0.6, 0.4, false), 0.36 / 0.6));
    assert_eq!(eval_channel(BlendMode::Reflect, 0.0, 1.0, false), 1.0);
    assert!(close(eval_channel(BlendMode::Glow, 0.6, 0.4, false), eval_channel(BlendMode::Reflect, 0.4, 0.6, false)));
    assert_eq!(eval_channel(BlendMode::Glow, 1.0, 0.0, false), 1.0);
    assert!(close(eval_channel(BlendMode::Negation, 0.2, 0.7, false), 0.9));

    for b in [0u8, 1, 85, 128, 170, 255] {
        for s in [0u8, 1, 85, 128, 170, 255] {
            let got = eval_channel(BlendMode::Xor, f32::from(b) / 255.0, f32::from(s) / 255.0, false);
            let want = f32::from(b ^ s) / 255.0;
            assert!(close(got, want));
        }
    }
}
