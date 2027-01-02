//! A three-channel RGB profile that has an AToB0 table but no BToA0 table can be a destination:
//! its AToB0 table is inverted numerically.

use craft_cms::clut::Clut;
use craft_cms::math::delta_e76;
use craft_cms::pipeline::{Pipeline, Stage};
use craft_cms::profile::{Lut, LutKind};
use craft_cms::{Builtin, CmsError, Curve, Intent, Pcs, Profile, Transform};

const INTENT: Intent = Intent::RelativeColorimetric;

/// Largest ΔE*ab between a colour and the same colour sent through the inverse and back through
/// the AToB table, for colours inside the device gamut. The table is sampled on 33 points per
/// axis; interpolating between its nodes is what costs the difference.
const ROUND_TRIP_DELTA_E: f64 = 2.0;

/// An RGB profile with only an AToB0 table (17 points per axis): the colours of sRGB, with the PCS
/// of `pcs`.
fn a2b_only(pcs: Pcs) -> Profile {
    let srgb = Builtin::Srgb.profile();
    let (mut stages, _) = srgb.device_to_pcs(INTENT).unwrap();
    match pcs {
        Pcs::Lab => stages.extend([Stage::XyzToLab, Stage::EncodeLabV2]),
        Pcs::Xyz => stages.push(Stage::EncodeXyz),
    }
    let pipe = Pipeline::new(3, stages).unwrap();
    let clut = Clut::sample(vec![17; 3], 3, |rgb, out| pipe.eval(rgb, out).unwrap()).unwrap();
    let mut p = Profile::matrix_shaper(srgb.white_point, srgb.matrix.unwrap(), srgb.trc.clone().unwrap()).unwrap();
    p.matrix = None;
    p.trc = None;
    p.pcs = pcs;
    p.a2b[0] = Some(Lut {
        kind: LutKind::Lut16,
        inputs: 3,
        outputs: 3,
        stages: vec![Stage::Curves(vec![Curve::Identity; 3]), Stage::Clut(clut), Stage::Curves(vec![Curve::Identity; 3])],
    });
    p
}

fn decode_lab(v: [f32; 3]) -> [f64; 3] {
    [f64::from(v[0]) * 100.0, f64::from(v[1]) * 255.0 - 128.0, f64::from(v[2]) * 255.0 - 128.0]
}

/// Worst ΔE*ab of device → Lab (through the AToB table) → device (through its inverse) → Lab,
/// over colours inside the gamut.
fn worst_round_trip(p: &Profile) -> f64 {
    let lab = Builtin::LabD50.profile();
    let forward = Transform::new(p, lab, INTENT, false).unwrap();
    let inverse = Transform::new(lab, p, INTENT, false).unwrap();
    let levels = [0.1f32, 0.3, 0.5, 0.7, 0.9];
    let mut worst = 0.0f64;
    for r in levels {
        for g in levels {
            for b in levels {
                let (mut l, mut device, mut again) = ([0.0; 3], [0.0; 3], [0.0; 3]);
                forward.eval(&[r, g, b], &mut l).unwrap();
                inverse.eval(&l, &mut device).unwrap();
                forward.eval(&device, &mut again).unwrap();
                worst = worst.max(delta_e76(decode_lab(l), decode_lab(again)));
            }
        }
    }
    worst
}

#[test]
fn a_lab_a2b_only_profile_written_to_bytes_round_trips_as_a_destination() {
    let p = Profile::parse(&a2b_only(Pcs::Lab).to_bytes()).unwrap();
    assert!(p.a2b[0].is_some() && p.b2a.iter().all(Option::is_none) && p.matrix.is_none() && p.trc.is_none());
    assert!(p.can_be_destination());
    let worst = worst_round_trip(&p);
    assert!(worst < ROUND_TRIP_DELTA_E, "worst round trip ΔE*ab {worst}");
}

#[test]
fn an_xyz_a2b_only_profile_round_trips_as_a_destination() {
    let p = a2b_only(Pcs::Xyz);
    let worst = worst_round_trip(&p);
    assert!(worst < ROUND_TRIP_DELTA_E, "worst round trip ΔE*ab {worst}");
}

#[test]
fn an_intent_specific_a2b_inverse_is_only_reported_for_its_own_intent() {
    for (index, present, absent) in [(1, Intent::RelativeColorimetric, Intent::Saturation), (2, Intent::Saturation, Intent::RelativeColorimetric)] {
        let mut p = with_input_curves(Curve::Identity);
        p.a2b.swap(0, index);
        assert!(p.supports_intent(present, false));
        assert!(p.pcs_to_device(present).is_ok());
        assert!(!p.supports_intent(absent, false));
        assert!(matches!(p.pcs_to_device(absent), Err(CmsError::Unsupported(_))));
    }
}

#[test]
fn an_a2b0_output_fallback_is_distinct_from_a_dedicated_intent() {
    let p = with_input_curves(Curve::Identity);
    assert!(p.supports_intent(Intent::Perceptual, false));
    assert!(!p.supports_intent(INTENT, false));
    assert!(p.pcs_to_device(INTENT).is_ok());
    let srgb = Builtin::Srgb.profile();
    assert!(srgb.supports_intent(INTENT, false));
    assert!(srgb.pcs_to_device(INTENT).is_ok());
}

#[test]
fn colors_outside_the_a2b_gamut_come_out_as_valid_device_values() {
    let p = a2b_only(Pcs::Lab);
    let lab = Builtin::LabD50.profile();
    let inverse = Transform::new(lab, &p, INTENT, false).unwrap();
    let forward = Transform::new(&p, lab, INTENT, false).unwrap();
    let grey = {
        let mut l = [0.0f32; 3];
        forward.eval(&[0.5, 0.5, 0.5], &mut l).unwrap();
        l
    };
    // Lab (50, 100, 0) and Lab (90, -120, 80) are far beyond sRGB's gamut.
    for target in [[0.5f32, (100.0 + 128.0) / 255.0, 128.0 / 255.0], [0.9, 8.0 / 255.0, 208.0 / 255.0]] {
        let mut device = [0.0f32; 3];
        inverse.eval(&target, &mut device).unwrap();
        assert!(device.iter().all(|v| (0.0..=1.0).contains(v)), "{device:?}");
        let mut result = [0.0f32; 3];
        forward.eval(&device, &mut result).unwrap();
        let (goal, got, flat) = (decode_lab(target), decode_lab(result), decode_lab(grey));
        assert!(delta_e76(goal, got) < delta_e76(goal, flat), "{device:?} is no closer to {goal:?} than mid-grey");
    }
}

/// A Lab profile whose AToB0 table is `toe` on each input, then an identity table.
fn with_input_curves(toe: Curve) -> Profile {
    let mut p = a2b_only(Pcs::Lab);
    let identity = Clut::sample(vec![2; 3], 3, |u, out| out.copy_from_slice(u)).unwrap();
    p.a2b[0] = Some(Lut {
        kind: LutKind::Ab,
        inputs: 3,
        outputs: 3,
        stages: vec![Stage::Curves(vec![toe; 3]), Stage::Clut(identity), Stage::Curves(vec![Curve::Identity; 3])],
    });
    p
}

#[test]
fn a_profile_whose_input_curves_start_flat_round_trips_as_a_destination() {
    // Each input curve maps 0..0.25 to 0. The first node solves to device black, and the
    // finite-difference probes of the nodes that start from there see no change.
    let p = with_input_curves(Curve::Table(vec![0.0, 0.0, 0.75, 0.875, 1.0]));
    let worst = worst_round_trip(&p);
    assert!(worst < ROUND_TRIP_DELTA_E, "worst round trip ΔE*ab {worst}");
}

#[test]
fn a_flat_input_toe_does_not_hide_colours_between_inverse_nodes() {
    // The second curve's flat toe ends at 7/13, which rounds beyond the flat samples.
    let non_binary_edge = [vec![0.0; 8], (1..=6).map(|i| i as f32 / 6.0).collect()].concat();
    for samples in [vec![0.0, 0.0, 0.75, 0.875, 1.0], non_binary_edge] {
        let sample_count = samples.len();
        let p = with_input_curves(Curve::Table(samples));
        let (to_device, _) = p.pcs_to_device(INTENT).unwrap();
        let (to_pcs, _) = p.device_to_pcs(INTENT).unwrap();
        let target = decode_lab([0.0, 0.0, 1.0 / 64.0]);
        let (mut device, mut result) = ([0.0; 3], [0.0; 3]);
        Pipeline::new(3, to_device).unwrap().eval(&target.map(|v| v as f32), &mut device).unwrap();
        Pipeline::new(3, to_pcs).unwrap().eval(&device, &mut result).unwrap();
        let error = delta_e76(target, result.map(f64::from));
        assert!(error < ROUND_TRIP_DELTA_E, "{sample_count} samples: target {target:?}, got {result:?} through {device:?} (ΔE*ab {error})");
    }
}

#[test]
fn a_profile_whose_input_curves_start_nearly_flat_round_trips_as_a_destination() {
    // Each input curve maps 0..0.25 to 0..1/65536. The Jacobian at device black is invertible,
    // but its Newton step overshoots to the far face of the cube at every damping, so the solve
    // from black is refused outright.
    let p = with_input_curves(Curve::Table(vec![0.0, 1.0 / 65536.0, 0.75, 0.875, 1.0]));
    let worst = worst_round_trip(&p);
    assert!(worst < ROUND_TRIP_DELTA_E, "worst round trip ΔE*ab {worst}");
}

#[test]
fn a_cmyk_profile_without_b2a_tables_still_cannot_be_a_destination() {
    let mut p = Builtin::CoatedCmyk.profile().clone();
    p.b2a = [None, None, None];
    assert!(matches!(p.pcs_to_device(INTENT), Err(CmsError::Unsupported(_))));
    assert!(!p.can_be_destination());
}
