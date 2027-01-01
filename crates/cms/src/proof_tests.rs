use super::*;
use crate::Builtin;
use crate::convert::{cmyk_to_srgb_naive, srgb_to_cmyk_naive};
use crate::lab_f32::srgb_to_lab;
use crate::press_generic::swop_like;

fn press() -> GenericCmyk {
    match GenericCmyk::new(swop_like()) {
        Ok(g) => g,
        Err(e) => panic!("generic press: {e}"),
    }
}

/// ΔE2000 between two display sRGB colors.
fn de(a: [f32; 3], b: [f32; 3]) -> f32 {
    srgb_to_lab(a).delta_e2000(srgb_to_lab(b))
}

fn ok<T>(r: Result<T, CmsError>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("{e}"),
    }
}

/// The working proof of an sRGB color on the press: separated relative colorimetric with
/// black-point compensation, then shown media-relative.
fn press_proof(g: &GenericCmyk, rgb: [f32; 3], simulate_black: bool) -> [f32; 3] {
    CmykDevice::Generic(g).proof_srgb(g.from_srgb(rgb, Intent::RelativeColorimetric, true), false, simulate_black, true)
}

#[test]
fn proof_lut_matches_direct_proof() {
    let g = press();
    let lut = ProofLut::build(|rgb| press_proof(&g, rgb, false));
    for rgb in [[0.8, 0.6, 0.5], [0.0, 0.0, 1.0], [0.3, 0.9, 0.2]] {
        let direct = press_proof(&g, rgb, false);
        let via_lut = lut.apply(rgb);
        assert!(de(direct, via_lut) < 2.5, "{rgb:?}: {direct:?} vs {via_lut:?}");
    }
    // Out-of-gamut blue gets visibly duller in the proof.
    let b = press_proof(&g, [0.0, 0.0, 1.0], false);
    assert!(de(b, [0.0, 0.0, 1.0]) > 5.0, "{b:?}");
    // The 8-bit lookup rounds the same values.
    let eight = lut.apply8([204, 153, 128]);
    let want = lut.apply([204.0 / 255.0, 153.0 / 255.0, 128.0 / 255.0]).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    assert_eq!(eight, want);
}

/// The table holds the sampled values at its grid points and interpolates linearly between them,
/// so a function linear in each ink comes back unchanged anywhere in the hypercube.
#[test]
fn cmyk_lut_interpolates_between_grid_points() {
    let lut = CmykLut::build(|[c, m, y, k]| [c, 0.5 * m + 0.25, 1.0 - y, c * k]);
    let s = (LUT_N - 1) as f32;
    let at = [3.0 / s, 7.0 / s, 0.0, 1.0];
    let got = lut.apply(at);
    let want = [at[0], 0.5 * at[1] + 0.25, 1.0 - at[2], at[0] * at[3]];
    assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{got:?} vs {want:?}");
    let mid = [0.33, 0.61, 0.07, 0.9];
    let got = lut.apply(mid);
    let want = [0.33, 0.5 * 0.61 + 0.25, 0.93, 0.33 * 0.9];
    assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-5), "{got:?} vs {want:?}");
    // Out-of-range inks clamp to the hypercube.
    assert_eq!(lut.apply([2.0, -1.0, 0.0, 0.0]), lut.apply([1.0, 0.0, 0.0, 0.0]));
    assert_eq!(lut.apply8([255, 0, 0, 255]), [255, 64, 255, 255]);
}

#[test]
fn cmyk_lut_propagates_nan_ink() {
    let lut = CmykLut::build(|inks| inks);
    let got = lut.apply([f32::NAN, 0.0, 0.0, 0.0]);
    assert!(got.iter().all(|v| v.is_nan()), "{got:?}");
}

#[test]
fn colour_blindness_proofs() {
    let red = Dichromacy::Protanopia.simulate([0.9, 0.1, 0.1]);
    let green = Dichromacy::Protanopia.simulate([0.1, 0.6, 0.1]);
    assert!(de(red, green) < de([0.9, 0.1, 0.1], [0.1, 0.6, 0.1]) * 0.5, "red/green confusion");
    assert_ne!(Dichromacy::Deuteranopia.simulate([0.9, 0.1, 0.1]), [0.9, 0.1, 0.1]);
    for d in Dichromacy::ALL {
        assert_eq!(Dichromacy::parse(d.id()), Some(d));
    }
    assert_eq!(Dichromacy::parse("monitor"), None);
}

/// The expected colors were computed separately with NumPy from the same published inputs (linear
/// sRGB to XYZ from IEC 61966-2-1, Smith & Pokorny's XYZ to LMS, Judd-Vos XYZ at 485 nm and 660 nm),
/// following Brettel, Viénot & Mollon (1997) with the display's white as the neutral axis.
#[test]
fn tritanopia_proof_follows_brettel_1997() {
    let t = Dichromacy::Tritanopia;
    assert_eq!(Dichromacy::parse("tritanopia"), Some(t));
    assert_eq!(t.id(), "tritanopia");
    for g in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let out = t.simulate([g; 3]);
        assert!(out.iter().all(|v| (v - g).abs() < 1e-4), "gray {g} stays gray: {out:?}");
    }
    let cases = [
        // The 660 nm half-plane.
        ([1.0, 0.0, 0.0], [1.0, 0.0, 0.299_231]),
        ([1.0, 0.0, 1.0], [0.934_206, 0.388_351, 0.467_178]),
        ([0.9, 0.6, 0.1], [0.926_825, 0.557_667, 0.599_649]),
        // The 485 nm half-plane.
        ([0.0, 0.0, 1.0], [0.0, 0.377_268, 0.519_933]),
        ([0.0, 1.0, 0.0], [0.480_503, 0.920_568, 1.0]),
        ([0.2, 0.4, 0.8], [0.0, 0.464_73, 0.563_516]),
    ];
    for (rgb, want) in cases {
        let got = t.simulate(rgb);
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-3), "{rgb:?}: {got:?}, expected {want:?}");
    }
}

/// A gamma 1.8 display shows sRGB mid-tones lighter, and black and white as they are.
#[test]
fn legacy_mac_rgb_lightens_mid_tones() {
    let ends = legacy_mac_rgb([0.0, 1.0, 2.0]);
    assert!(ends.iter().zip([0.0, 1.0, 1.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{ends:?}");
    let mid = legacy_mac_rgb([0.5; 3]);
    assert!(mid[0] > 0.55 && mid[0] < 0.6, "{mid:?}");
}

/// Simulate Black Ink shows the press black as the dark gray it prints, where the proof otherwise
/// shows it as black; Simulate Paper Color shows it so as well, on the paper's color.
#[test]
fn simulate_black_ink_shows_the_press_black_as_gray() {
    let g = press();
    let device = CmykDevice::Generic(&g);
    let plain = press_proof(&g, [0.0; 3], false);
    let gray = press_proof(&g, [0.0; 3], true);
    assert!(plain.iter().all(|v| *v < 0.02), "black stays black: {plain:?}");
    assert!(gray.iter().all(|v| *v > 0.05), "the press black shows as a gray: {gray:?}");
    assert_eq!(press_proof(&g, [1.0; 3], true), [1.0; 3], "the paper stays white");
    let black = g.from_srgb([0.0; 3], Intent::RelativeColorimetric, true);
    assert!(device.proof_srgb(black, true, false, true).iter().all(|v| *v > 0.05));
    assert_eq!(device.proof_srgb(black, true, true, true), device.proof_srgb(black, true, false, true), "paper color implies black ink");
    let k100 = [0.0, 0.0, 0.0, 1.0];
    assert!(device.proof_srgb(k100, false, true, true)[0] > device.proof_srgb(k100, false, false, true)[0] + 0.05);
    // The table a canvas draws through is made for each setting.
    let black_lut = ProofLut::build(|rgb| press_proof(&g, rgb, true));
    let plain_lut = ProofLut::build(|rgb| press_proof(&g, rgb, false));
    assert!(de(black_lut.apply([0.0; 3]), gray) < 2.5);
    assert!(de(plain_lut.apply([0.0; 3]), plain) < 2.5);
}

/// A CMYK ICC profile as the device shows its darkest ink as black with black-point
/// compensation, and Simulate Black Ink shows it as the lighter gray the press prints, as the
/// device does without compensation.
#[test]
fn simulate_black_ink_shows_a_cmyk_profiles_black_as_gray() {
    let fogra = ok(CmykProfile::new(Builtin::CoatedFogra39.profile()));
    let device = CmykDevice::Profile(&fogra);
    let k100 = [0.0, 0.0, 0.0, 1.0];
    let plain = device.proof_srgb(k100, false, false, true);
    let black = device.proof_srgb(k100, false, true, true);
    assert!(plain.iter().zip(black).all(|(a, b)| b > a + 0.03), "black ink {black:?}, without {plain:?}");
    let plain_off = device.proof_srgb(k100, false, false, false);
    assert!(plain_off.iter().zip(black).all(|(a, b)| (a - b).abs() < 0.02), "without compensation {plain_off:?}, black ink {black:?}");
    let white = device.proof_srgb([0.0; 4], false, true, true);
    assert!(white.iter().all(|v| *v > 0.99), "{white:?}");
}

/// Preserve CMYK Numbers sends the color's CMYK numbers to the simulated device unchanged: K50 in
/// uncalibrated device CMYK shows as the press prints K50 (darker, with its dot gain). Converted
/// into the device's space instead, the gray looks as it does on screen.
#[test]
fn preserve_cmyk_numbers_sends_the_numbers_unchanged() {
    let g = press();
    let device = CmykDevice::Generic(&g);
    let k50 = [0.0, 0.0, 0.0, 0.5];
    let gray = cmyk_to_srgb_naive(k50);
    assert_eq!(srgb_to_cmyk_naive(gray), k50);
    let preserved = device.proof_srgb(srgb_to_cmyk_naive(gray), false, false, true);
    let want = g.to_srgb(k50, false, true);
    assert!(de(preserved, want) < 0.5, "{preserved:?} vs {want:?}");
    let converted = press_proof(&g, gray, false);
    assert!(de(converted, gray) < 1.5, "{converted:?} vs {gray:?}");
    assert!(de(converted, preserved) > 3.0, "{converted:?} vs {preserved:?}");
}

/// An RGB profile as the device: with Preserve RGB Numbers the numbers show as that device shows
/// them (sRGB numbers on a Display P3 device look more saturated); without it a color the device
/// can show looks the same.
#[test]
fn rgb_device_proofs_show_the_device_numbers() {
    let p3 = ok(RgbDevice::new(Builtin::DisplayP3.profile(), Intent::RelativeColorimetric));
    let red = [0.7, 0.3, 0.25];
    let converted = p3.proof_srgb(red);
    assert!(de(converted, red) < 1.0, "{converted:?}");
    let preserved = p3.numbers_srgb(red);
    assert!(preserved[0] > red[0] + 0.02 && preserved[1] < red[1] - 0.02, "{preserved:?}");
    // sRGB numbers on an sRGB device: as they are either way.
    let srgb = ok(RgbDevice::new(Builtin::Srgb.profile(), Intent::Perceptual));
    assert!(de(srgb.numbers_srgb(red), red) < 0.01);
    assert!(de(srgb.proof_srgb(red), red) < 0.01);
    // Numbers outside 0..1 clamp to the device's range.
    assert_eq!(srgb.numbers_srgb([0.0, 1.2, -0.3]), srgb.numbers_srgb([0.0, 1.0, 0.0]));
}

/// A device is built only from a profile of its own model: an RGB device from an RGB profile and
/// a CMYK device from a CMYK profile.
#[test]
fn devices_refuse_profiles_of_another_model() {
    let gray = Builtin::GrayGamma22.profile();
    let cmyk = Builtin::CoatedFogra39.profile();
    assert!(matches!(RgbDevice::new(gray, Intent::Perceptual), Err(CmsError::InvalidArgument(_))));
    assert!(matches!(RgbDevice::new(cmyk, Intent::Perceptual), Err(CmsError::InvalidArgument(_))));
    assert!(matches!(CmykProfile::new(gray), Err(CmsError::InvalidArgument(_))));
    assert!(matches!(CmykProfile::new(Builtin::Srgb.profile()), Err(CmsError::InvalidArgument(_))));
}

/// The devices evaluate one color at a time through the exact pipeline, so their transforms carry
/// no lookup tables.
#[test]
fn devices_build_no_lookup_tables() {
    let fogra = ok(CmykProfile::new(Builtin::CoatedFogra39.profile()));
    for xf in [&fogra.relative, &fogra.relative_bpc, &fogra.absolute] {
        assert!(!xf.has_tables());
    }
    let p3 = ok(RgbDevice::new(Builtin::DisplayP3.profile(), Intent::Perceptual));
    assert!(!p3.from_srgb.has_tables());
    assert!(!p3.to_srgb.has_tables());
}

/// An RGB profile whose sRGB → device table writes four channels is refused instead of proofing
/// every color as black.
#[test]
fn rgb_device_refuses_a_transform_of_another_channel_count() {
    let mut odd = Builtin::DisplayP3.profile().clone();
    odd.b2a = Builtin::CoatedFogra39.profile().b2a.clone();
    odd.bytes = None;
    odd.hash = Default::default();
    assert!(matches!(RgbDevice::new(&odd, Intent::Perceptual), Err(CmsError::InvalidArgument(_))));
}
