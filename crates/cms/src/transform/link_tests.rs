use super::*;
use crate::black::BlackPreserving;
use crate::builtin::Builtin;
use crate::curve::Curve;
use crate::profile::{Lut, LutKind};
use crate::transform::{Transform, TransformOptions};

const COMPRESSING: [Intent; 2] = [Intent::Perceptual, Intent::Saturation];

/// The L* at which a table prints a gray, and the L* that the table back gives for the print.
type Tables = (Curve, Curve);

const COLORIMETRIC: Tables = (Curve::Identity, Curve::Identity);

/// A table over L* 0 to 100 of 1001 lightnesses.
fn table(l: impl Fn(f64) -> f64) -> Curve {
    Curve::Table((0..=1000).map(|i| (l(f64::from(i) / 10.0) / 100.0) as f32).collect())
}

/// Every gray up to L* `start` prints at L* 10, and lighter ones on a parabola with its vertex
/// there, up to white. The print at L* 10 reads back as black.
fn parabola(start: f64) -> Tables {
    let rise = 100.0 - start;
    (
        table(|l| 10.0 + 90.0 * ((l - start).max(0.0) / rise).powi(2)),
        table(|l| if l <= 10.0 { 0.0 } else { start + rise * ((l - 10.0) / 90.0).sqrt() }),
    )
}

/// A version 2 output profile with perceptual, colorimetric and saturation tables that act on L*
/// alone. They print equal colorants, the last of which gives an even L* 0 to 100.
fn press(color_space: ColorSpace, pcs: Pcs, tables: [Tables; 3]) -> Profile {
    let mut p = Builtin::Srgb.profile().clone();
    (p.version, p.class, p.color_space, p.pcs) = ((2, 0x40), ProfileClass::Output, color_space, pcs);
    (p.matrix, p.trc, p.bytes, p.hash) = (None, None, None, Default::default());
    let n = p.channels();
    // Ink darkens, light brightens.
    let (sign, zero) = if color_space == ColorSpace::Cmyk { (-1.0, 1.0) } else { (1.0, 0.0) };
    let mut from_pcs = vec![Stage::Matrix { rows: 1, cols: 3, m: vec![1.0, 0.0, 0.0], offset: vec![0.0] }];
    let mut to_pcs = vec![Stage::Matrix { rows: 3, cols: 1, m: vec![1.0, 0.0, 0.0], offset: vec![0.0, 128.0 / 255.0, 128.0 / 255.0] }];
    if pcs == Pcs::Xyz {
        from_pcs.splice(0..0, [Stage::DecodeXyz, Stage::XyzToLab, Stage::EncodeLabV4]);
        to_pcs.extend([Stage::DecodeLabV4, Stage::LabToXyz, Stage::EncodeXyz]);
    }
    for (i, (print, back)) in tables.into_iter().enumerate() {
        let mut stages = from_pcs.clone();
        stages.push(Stage::Curves(vec![print]));
        stages.push(Stage::Matrix { rows: n, cols: 1, m: vec![sign; n], offset: vec![zero; n] });
        p.b2a[i] = Some(Lut { kind: LutKind::Ab, inputs: 3, outputs: n, stages });
        // The last colorant alone, black in CMYK.
        let m = (1..=n).map(|c| if c == n { sign } else { 0.0 }).collect();
        let mut stages = vec![Stage::Matrix { rows: 1, cols: n, m, offset: vec![zero] }, Stage::Curves(vec![back])];
        stages.extend(to_pcs.iter().cloned());
        p.a2b[i] = Some(Lut { kind: LutKind::Ab, inputs: n, outputs: 3, stages });
    }
    p
}

/// Shadows that rise from L* 16 for perceptual and L* 24 for saturation.
fn compressed(color_space: ColorSpace, pcs: Pcs) -> Profile {
    press(color_space, pcs, [parabola(16.0), COLORIMETRIC, parabola(24.0)])
}

/// The vertex of these parabolas is also where they reach black, so the published steps give the
/// start by hand: L* 16 and L* 24, of luminance (32/116)³ and (40/116)³.
#[test]
fn a_version_2_table_has_the_black_where_its_shadows_start() {
    for color_space in [ColorSpace::Gray, ColorSpace::Rgb, ColorSpace::Cmyk] {
        for pcs in [Pcs::Lab, Pcs::Xyz] {
            let p = compressed(color_space, pcs);
            for (intent, want) in COMPRESSING.into_iter().zip([0.020_993, 0.041_002]) {
                let got = black_point(&p, intent, false).unwrap();
                assert!((got - want).abs() < 1e-4, "{color_space:?} {pcs:?} {intent:?}: {got}, not {want}");
                // As a source, its darkest color reads back as black.
                let source = black_point(&p, intent, true).unwrap();
                assert!(source < 1e-4, "{color_space:?} {pcs:?} {intent:?}: {source}");
            }
        }
    }
}

/// L* 40 has luminance 0.112504. Moved to a black of luminance 0.020993 it is 0.131141, L* 42.935,
/// which prints at 10 + 90·((42.935 - 16)/84)² = L* 19.254. Uncompensated it prints at
/// 10 + 90·((40 - 16)/84)² = L* 17.347.
#[test]
fn a_conversion_maps_black_to_the_start_of_the_shadows() {
    let p = compressed(ColorSpace::Rgb, Pcs::Lab);
    let printed = |l: f32, bpc| {
        let opts = TransformOptions { intent: Intent::Perceptual, bpc, ..Default::default() };
        let mut o = [0.0f32; 3];
        let t = Transform::exact_with_options(Builtin::LabD50.profile(), &p, opts).unwrap();
        t.eval(&[l / 100.0, 128.0 / 255.0, 128.0 / 255.0], &mut o).unwrap();
        o[1] * 100.0
    };
    for (l, bpc, want) in [(40.0, true, 19.254), (40.0, false, 17.347), (0.0, true, 10.0), (0.0, false, 10.0), (100.0, true, 100.0)] {
        assert!((printed(l, bpc) - want).abs() < 0.01, "L* {l}, compensated {bpc}: {}, not {want}", printed(l, bpc));
    }
    // Without compensation a dark gray prints as black does. With it, the gray is lighter.
    assert!((printed(14.0, false) - 10.0).abs() < 0.01 && printed(14.0, true) > 10.3, "{} and {}", printed(14.0, false), printed(14.0, true));
}

#[test]
fn other_destinations_keep_their_black() {
    let mut p = compressed(ColorSpace::Cmyk, Pcs::Lab);
    assert!(black_point(&p, Intent::RelativeColorimetric, false).unwrap() < 1e-6);
    p.version = (4, 0x30);
    for intent in COMPRESSING {
        assert_eq!(black_point(&p, intent, false).unwrap(), PERCEPTUAL_BLACK[1], "{intent:?}");
        assert_eq!(black_point(Builtin::Srgb.profile(), intent, false).unwrap(), 0.0, "{intent:?}: no table");
    }
}

/// A table that prints L* 0 to 100 as L* 15 to 100 compresses its shadows from black on, so black
/// needs no compensation, though the darkest ink is far from L* 0.
#[test]
fn a_table_that_compresses_every_gray_has_the_black_of_the_pcs() {
    let whole = || (Curve::Table(vec![0.15, 1.0]), Curve::Identity);
    let p = press(ColorSpace::Cmyk, Pcs::Lab, [whole(), COLORIMETRIC, whole()]);
    for intent in COMPRESSING {
        let y = black_point(&p, intent, false).unwrap();
        assert!(y < 1e-5, "{intent:?}: {y}");
    }
}

/// A profile converts to itself without compensation, though its black differs by direction.
#[test]
fn a_profile_converts_to_itself_without_compensation() {
    let p = compressed(ColorSpace::Cmyk, Pcs::Lab);
    // The same tables saved again under another name.
    let copy = Profile { version: (2, 0x10), description: "Copy".into(), ..p.clone() };
    for intent in COMPRESSING {
        let [source, destination] = [true, false].map(|input| black_point(&p, intent, input).unwrap());
        assert!(destination - source > 0.01, "{intent:?}: {source} and {destination}");
        for same in [&p, &copy] {
            assert_eq!(connection(&p, same, intent, true).unwrap(), None, "{intent:?} {}", same.description);
        }
        assert!(connection(Builtin::CoatedCmyk.profile(), &p, intent, true).unwrap().is_some(), "{intent:?}: another profile");
    }
}

/// Black alone prints as light as the ordinary transform makes it. The tables of these presses read
/// black alone, so the two are the same ink.
#[test]
fn preserved_black_is_as_dark_as_the_ordinary_transform_prints_it() {
    let source = Builtin::CoatedCmyk.profile();
    let press = compressed(ColorSpace::Cmyk, Pcs::Lab);
    // Many files hold the colorimetric table to the PCS for every intent.
    let mut colorimetric = press.clone();
    colorimetric.a2b = [1, 1, 1].map(|i| press.a2b[i].clone());
    for intent in COMPRESSING {
        let opts = TransformOptions { intent, ..Default::default() };
        for (name, press) in [("inverse", &press), ("colorimetric", &colorimetric)] {
            let kept = BlackPreserving::new(source, press, opts).unwrap();
            for k in [0.3f32, 0.5, 0.7] {
                let mut o = [0.0f32; 4];
                kept.transform().eval(&[0.0, 0.0, 0.0, k], &mut o).unwrap();
                assert!((kept.map_k(k) - o[3]).abs() < 0.002, "{name} {intent:?} {k}: {}, not {}", kept.map_k(k), o[3]);
            }
            let same = BlackPreserving::new(press, press, opts).unwrap();
            assert!((same.map_k(0.5) - 0.5).abs() < 1e-3, "{name} {intent:?}: {}", same.map_k(0.5));
        }
    }
}

/// A table that prints L* 50 to 55 darker by `depth` prints the darker grays below L* 50 lighter
/// again. Preserved black follows a shallow notch to within 1 L*, and a deep one is refused.
#[test]
fn a_destination_that_prints_black_in_reverse_is_refused() {
    let press_of = |depth: f64| {
        let notched = || (table(|l| 10.0 + 0.9 * l - if (50.0..55.0).contains(&l) { depth } else { 0.0 }), Curve::Identity);
        press(ColorSpace::Cmyk, Pcs::Lab, [notched(), COLORIMETRIC, notched()])
    };
    let source = Builtin::CoatedCmyk.profile();
    for intent in COMPRESSING {
        let opts = TransformOptions { intent, ..Default::default() };
        let kept = BlackPreserving::new(source, &press_of(0.5), opts).unwrap();
        for k in (0..=100).map(|k| k as f32 / 100.0) {
            let mut o = [0.0f32; 4];
            kept.transform().eval(&[0.0, 0.0, 0.0, k], &mut o).unwrap();
            assert!((kept.map_k(k) - o[3]).abs() < 0.01, "{intent:?} {k}: {}, not {}", kept.map_k(k), o[3]);
        }
        let refused = BlackPreserving::new(source, &press_of(3.0), opts);
        assert!(matches!(refused, Err(CmsError::Unsupported(_))), "{intent:?}: {refused:?}");
    }
}

/// The printed ramp evens out a reversal of half an L*, so it has to be found in the source itself.
#[test]
fn a_source_whose_black_reverses_is_refused() {
    let press_of = |back: Vec<f32>| {
        let tables = || (Curve::Identity, Curve::Table(back.clone()));
        press(ColorSpace::Cmyk, Pcs::Lab, [tables(), tables(), tables()])
    };
    let dst = compressed(ColorSpace::Cmyk, Pcs::Lab);
    for intent in COMPRESSING {
        let opts = TransformOptions { intent, ..Default::default() };
        assert!(BlackPreserving::new(&press_of(vec![0.0, 0.2, 0.6, 1.0]), &dst, opts).is_ok(), "{intent:?}");
        let refused = BlackPreserving::new(&press_of(vec![0.0, 0.5, 0.495, 1.0]), &dst, opts);
        assert!(matches!(refused, Err(CmsError::Unsupported(_))), "{intent:?}: {refused:?}");
    }
}

#[test]
fn tables_that_give_no_ramp_still_convert() {
    // Every gray prints alike.
    let flat = || (Curve::Table(vec![0.4, 0.4]), Curve::Identity);
    let p = press(ColorSpace::Cmyk, Pcs::Lab, [flat(), COLORIMETRIC, flat()]);
    for intent in COMPRESSING {
        assert!(black_point(&p, intent, false).unwrap() < 1e-9, "{intent:?}");
        assert!(link_stages(Builtin::Srgb.profile(), &p, intent, true).is_ok(), "{intent:?}");
    }
    // Only the saturation table reads inks back: black is its darkest ink, as for a source.
    let mut p = compressed(ColorSpace::Cmyk, Pcs::Lab);
    (p.a2b[0], p.a2b[1]) = (None, None);
    assert!(black_point(&p, Intent::Saturation, false).unwrap() < 1e-4);
}

#[test]
fn shadows_start_where_the_fitted_curve_leaves_black() {
    let start = |printed: &dyn Fn(f64) -> f64| shadow_start(&(0..256).map(|i| printed(f64::from(i) * 100.0 / 255.0)).collect::<Vec<_>>());
    let near = |printed: &dyn Fn(f64) -> f64, want: f64, slack: f64| {
        let got = start(printed).unwrap();
        assert!((got - want).abs() < slack, "{got}, not {want}");
    };
    let rise = |l: f64| ((l - 16.0) / 84.0).max(0.0);
    let line = |l: f64| 10.0 + 90.0 * rise(l);
    near(&line, 16.0, 1e-6);
    // Parabolas through L* 16 that rise ever faster and ever slower.
    near(&|l| 10.0 + 90.0 * rise(l) * (0.5 + 0.5 * rise(l)), 16.0, 1e-6);
    near(&|l| 10.0 + 90.0 * rise(l) * (1.5 - 0.5 * rise(l)), 16.0, 1e-6);
    near(&|l| 10.0 + 90.0 * rise(l).powi(2), 16.0, 1e-3);
    // The start is the lightness of the gray, not the one it prints at.
    near(&|l| 15.0 + 0.85 * l, 0.0, 1e-6);
    // A rounded corner below 3 % and a gray that prints lighter than a lighter one do not count.
    near(&|l| if l < 18.0 { 10.0 + 2.0 * (l / 18.0).powi(8) } else { line(l) }, 16.0, 0.3);
    near(&|l| if (5.0..6.0).contains(&l) { 20.0 } else { line(l) }, 16.0, 1e-6);
    // Shadows that rise too slowly for the curve to reach black start at its vertex.
    let slow = start(&|l| 10.0 + 90.0 * rise(l).powi(3)).unwrap();
    assert!(slow > 16.0 && slow < 50.0, "{slow}");
    // No black is lighter than L* 50.
    assert_eq!(start(&|l| ((l - 70.0) * 5.0).clamp(0.0, 100.0)), Some(50.0));
    // Nothing to measure.
    assert_eq!(start(&|_| 40.0), None);
    assert_eq!(start(&|l| 100.0 - l), None);
    assert_eq!(start(&|l| if l < 60.0 { 0.0 } else { 100.0 }), None);
    // The grays to fit print alike, or differ by less than the tables resolve.
    for bend in [0.0, 1e-7] {
        let level = |l: f64| match l {
            ..20.0 => 0.0,
            20.0..60.0 => 10.0 + bend * (l - 20.0).powi(2),
            _ => 100.0,
        };
        assert_eq!(start(&level), None, "{bend}");
    }
    assert_eq!(start(&|_| f64::NAN), None);
    assert_eq!(shadow_start(&[]), None);
    assert_eq!(shadow_start(&[20.0]), None);
}
