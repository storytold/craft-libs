#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use super::markup_tests::plane;
use super::tests::{Fs, Occ, PLAIN, graphics, model, palette, part_with, plate, prc, ref_base, single, translate};
use crate::bits::BitReader;
use crate::entity::Ctx;
use crate::tess::tests::two_face_square;
use crate::testw::W;
use crate::{LightKind, MAX_LIGHTS, PrcError, PrcFile, Rgba, Schema};

const RED: Rgba = Rgba { r: 1., g: 0., b: 0., a: 1. };
const GREEN: Rgba = Rgba { r: 0., g: 1., b: 0., a: 1. };
const BLUE: Rgba = Rgba { r: 0., g: 0., b: 1., a: 1. };
const WHITE: Rgba = Rgba { r: 1., g: 1., b: 1., a: 1. };
const BLACK: Rgba = Rgba { r: 0., g: 0., b: 0., a: 1. };
/// [`palette`]'s colours as biased colour indices, which count doubles: `3i + 1`.
const C_RED: u32 = 1;
const C_GREEN: u32 = 4;
const C_BLUE: u32 = 7;

/// A light of type `t` named `name`, with biased `(ambient, diffuse, specular)` colour
/// indices and its own doubles.
fn light(t: u32, name: Option<&str>, colours: [u32; 3], doubles: &[f64]) -> W {
    let mut w = W::default();
    w.uint(t);
    ref_base(&mut w, name, 5);
    for c in colours {
        w.uint(c);
    }
    for &d in doubles {
        w.double(d);
    }
    w
}

/// One light of each kind, with the doubles [`each_kind_keeps_its_fields_and_colours`]
/// checks.
fn four_lights() -> Vec<W> {
    vec![
        light(731, Some("Fill"), [C_RED, 0, 0], &[]),
        light(732, None, [0, C_GREEN, C_BLUE], &[1., 2., 3., 1., 0.5, 0.25]),
        light(733, None, [C_BLUE, C_GREEN, C_BLUE], &[0., 0., 2., 0.5]),
        light(734, None, [0, 0, 0], &[0., 0., 0., 1., 0., 0., 3., 0., 0., 90., 2.]),
    ]
}

/// Scene display parameters holding `lights`, at authoring version 8137.
fn scene(lights: &[W], active: bool, absolute: bool) -> W {
    let mut w = W::default();
    w.uint(741);
    ref_base(&mut w, None, 6);
    w.bit(active).uint(u32::try_from(lights.len()).unwrap());
    for l in lights {
        w.append(l);
    }
    w.bit(false).bit(false).uint(0).uint(0).uint(0).uint(0).bit(absolute);
    w
}

/// No markup data, then the views `vs`: what a part or an occurrence carries before its
/// filters.
fn views(vs: &[W]) -> W {
    let mut w = W::default();
    w.uint(0).uint(0).uint(0).uint(0).uint(u32::try_from(vs.len()).unwrap());
    for v in vs {
        w.append(v);
    }
    w
}

/// An `MKP_View` named `name` carrying `scene`, at authoring version 8137.
fn view(name: &str, default: bool, scene: &W) -> W {
    let mut w = W::default();
    w.uint(501);
    graphics(&mut w, Some(name), 7, PLAIN);
    w.uint(0);
    plane(&mut w);
    w.bit(true).append(scene);
    w.bit(false).bit(default).bit(false).uint(0).uint(0).uint(0);
    w
}

/// A rotation by a quarter turn about z (x to y), then a move by `t`.
fn quarter_turn(t: [f64; 3]) -> W {
    let mut w = W::default();
    w.uint(202).put(0x03, 8);
    for v in t.into_iter().chain([0., 1., 0., -1., 0., 0.]) {
        w.double(v);
    }
    w
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-12)
}

#[test]
fn each_kind_keeps_its_fields_and_colours() {
    let occs = [Occ { scenes: vec![scene(&four_lights(), true, false)], ..Occ::default() }];
    let lights = single(&[], &occs).lights().unwrap();
    let kinds: Vec<_> = lights.iter().map(|l| l.kind.name()).collect();
    assert_eq!(kinds, ["ambient", "point", "directional", "spot"]);
    assert!(lights.iter().all(|l| l.node == 0));
    let [ambient, point, sun, spot] = &lights[..] else { panic!("four lights") };
    assert_eq!((ambient.name.as_deref(), ambient.colour, ambient.ambient, ambient.specular), (Some("Fill"), RED, RED, None));
    assert_eq!(point.kind, LightKind::Point { position: [1., 2., 3.], attenuation: [1., 0.5, 0.25] });
    assert_eq!((point.colour, point.ambient, point.specular), (GREEN, BLACK, Some(BLUE)));
    assert_eq!(sun.kind, LightKind::Directional { direction: [0., 0., 1.] }, "made unit length");
    assert_eq!((sun.intensity, sun.ambient, sun.specular), (0.5, BLUE, None), "a specular index equal to the ambient one is unused");
    let LightKind::Spot { direction, angle, exponent, .. } = spot.kind else { panic!("a spot light") };
    assert_eq!((direction, exponent, spot.intensity), ([1., 0., 0.], 2., 1.));
    assert!((angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "degrees read as radians");
    assert_eq!((spot.colour, spot.ambient), (WHITE, BLACK), "no colour named");
}

#[test]
fn a_scene_moves_with_its_occurrence_unless_absolute_and_inactive_ones_are_left_out() {
    let point = || light(732, None, [0, C_GREEN, 0], &[1., 0., 0., 1., 0., 0.]);
    let sun = || light(733, None, [0, C_GREEN, 0], &[1., 0., 0., 1.]);
    let occs = [Occ {
        location: Some(quarter_turn([10., 0., 0.])),
        scenes: vec![scene(&[point(), sun()], true, false), scene(&[point(), sun()], true, true), scene(&[point()], false, false)],
        ..Occ::default()
    }];
    let lights = single(&[], &occs).lights().unwrap();
    assert_eq!(lights.len(), 4, "the inactive scene's light is left out");
    let placed: Vec<_> = lights
        .iter()
        .map(|l| match l.kind {
            LightKind::Point { position, .. } => position,
            LightKind::Directional { direction } => direction,
            _ => panic!("not placed"),
        })
        .collect();
    assert!(close(placed[0], [10., 1., 0.]), "moved and turned: {:?}", placed[0]);
    assert!(close(placed[1], [0., 1., 0.]), "turned, not moved: {:?}", placed[1]);
    assert_eq!(placed[2..], [[1., 0., 0.]; 2], "absolute");
}

/// A far move does not swallow the turn: at 1e16 a unit step is below the rounding.
#[test]
fn a_direction_turns_however_far_its_occurrence_moves() {
    let occs = [Occ {
        location: Some(quarter_turn([1e16; 3])),
        scenes: vec![scene(&[light(733, None, [0, C_GREEN, 0], &[1., 0., 0., 1.])], true, false)],
        ..Occ::default()
    }];
    let lights = single(&[], &occs).lights().unwrap();
    assert_eq!(lights[0].kind, LightKind::Directional { direction: [0., 1., 0.] });
}

/// A homogeneous scale of -1 negates every point, so it reverses a direction too.
#[test]
fn a_negative_homogeneous_scale_reverses_a_direction() {
    let mut location = W::default();
    location.uint(202).put(0x40, 8);
    for v in [0., 0., 0., -1.] {
        location.double(v);
    }
    let sun = light(733, None, [0, C_GREEN, 0], &[1., 0., 0., 1.]);
    let occs = [Occ { location: Some(location), scenes: vec![scene(&[sun], true, false)], ..Occ::default() }];
    let lights = single(&[], &occs).lights().unwrap();
    assert_eq!(lights[0].kind, LightKind::Directional { direction: [-1., 0., 0.] });
}

/// A perspective location (`w = z / 2 + 1`) bends a spot light's axis: it follows the ray's
/// image at the lamp, `(A d) / w - (A p + t) (v d) / w^2`, here (1/2, 0, 1/4) for `d` = (1, 0, 1)
/// at `p` = (0, 0, 2); the 3x3 block alone would give (1, 0, 1).
#[test]
fn a_spot_axis_follows_the_ray_under_a_projective_location() {
    let mut location = W::default();
    location.uint(207);
    for v in [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.5, 0., 0., 0., 1.] {
        location.double(v);
    }
    let spot = light(734, None, [0, 0, 0], &[0., 0., 2., 1., 0., 0., 1., 0., 1., 45., 1.]);
    let occs = [Occ { location: Some(location), scenes: vec![scene(&[spot], true, false)], ..Occ::default() }];
    let lights = single(&[], &occs).lights().unwrap();
    let LightKind::Spot { position, direction, .. } = lights[0].kind else { panic!("a spot light") };
    assert!(close(position, [0., 0., 1.]));
    let n = 5_f64.sqrt();
    assert!(close(direction, [2. / n, 0., 1. / n]), "{direction:?}");
}

/// Squaring the components must not decide the length: a tiny or a huge direction still
/// becomes a unit vector, and a zero one still has none.
#[test]
fn a_direction_of_any_finite_size_is_made_unit_length() {
    use super::light::direction;
    assert_eq!(direction([1e-200, 0., 0.]), [1., 0., 0.]);
    assert_eq!(direction([0., 1e200, 0.]), [0., 1., 0.]);
    assert_eq!(direction([0., 0., 2.]), [0., 0., 1.]);
    assert_eq!(direction([0., 0., 0.]), [0., 0., -1.]);
    assert_eq!(direction([f64::NAN, 0., 0.]), [0., 0., -1.]);
}

/// An ambient light that reuses the current name (`same_name`).
fn same_name_light() -> W {
    let mut w = W::default();
    w.uint(731).uint(0).bit(true).uint(0).uint(0).uint(5).uint(0).uint(0).uint(0);
    w
}

/// Any number of lights can reuse one long name, so each listed light shares it.
#[test]
fn lights_that_reuse_a_name_share_it() {
    let lit = scene(&[light(731, Some("Fill"), [0; 3], &[]), same_name_light(), same_name_light()], true, false);
    let occs = [Occ { scenes: vec![lit], ..Occ::default() }];
    let lights = single(&[], &occs).lights().unwrap();
    let names: Vec<_> = lights.iter().map(|l| l.name.as_ref().unwrap()).collect();
    assert_eq!(names.len(), 3);
    assert!(names.iter().all(|n| &***n == "Fill" && Arc::ptr_eq(n, names[0])));
}

#[test]
fn a_reader_keeps_lights_only_when_asked() {
    let bytes = scene(&four_lights(), true, false).bytes();
    let schema = Schema::default();
    let kept = |lit| {
        let mut c = Ctx::new(BitReader::new(&bytes), &schema, 8137);
        c.light_room = lit;
        c.scene_display_parameters().unwrap().lights.len()
    };
    assert_eq!((kept(Some(4)), kept(None)), (4, 0));
}

/// A suppressed occurrence's lights are listed with the drawn ones, and each names the tree
/// node that carries it.
#[test]
fn an_occurrence_light_names_its_tree_node_drawn_or_not() {
    let lit = || Occ { part: 1, scenes: vec![scene(&four_lights(), true, false)], ..Occ::default() };
    let occs = [Occ { sons: vec![1, 2], ..Occ::default() }, lit(), Occ { suppressed: true, ..lit() }];
    let f = single(&[plate(1)], &occs);
    let tree = f.model_tree().unwrap();
    assert!(tree[1].drawn && !tree[2].drawn);
    let nodes: Vec<_> = f.lights().unwrap().iter().map(|l| l.node).collect();
    assert_eq!(nodes, [1, 1, 1, 1, 2, 2, 2, 2]);
}

#[test]
fn views_on_an_occurrence_and_on_its_part_list_their_lights() {
    let lit = scene(&four_lights(), true, false);
    let part = part_with(Some("Plate"), PLAIN, 0, |_| {}, &views(&[view("Part view", false, &lit)]));
    let occs = [
        Occ { sons: vec![1], ..Occ::default() },
        Occ { part: 1, location: Some(translate([0., 0., 5.])), markups: Some(views(&[view("Front", true, &lit)])), ..Occ::default() },
    ];
    let f = single(&[part], &occs);
    let lit = f.view_lights().unwrap();
    let summary: Vec<_> = lit.iter().map(|v| (v.view.as_deref(), v.default, v.active, v.node, v.lights.len())).collect();
    assert_eq!(summary, [(Some("Front"), true, true, 1, 4), (Some("Part view"), false, true, 1, 4)]);
    assert!(lit.iter().flat_map(|v| &v.lights).all(|l| l.node == 1));
    let LightKind::Point { position, .. } = lit[1].lights[1].kind else { panic!("a point light") };
    assert_eq!(position, [1., 2., 8.], "a part's view is placed by the occurrence drawing it");
    assert!(f.lights().unwrap().is_empty(), "no occurrence lights");
}

#[test]
fn a_directional_light_has_an_intensity_only_from_8030() {
    let read = |version, doubles: &[f64]| {
        let mut w = light(733, None, [0, 0, 0], doubles);
        w.uint(0x5A5A);
        let bytes = w.bytes();
        let schema = Schema::default();
        let mut c = Ctx::new(BitReader::new(&bytes), &schema, version);
        let l = c.light().unwrap();
        assert_eq!(c.r.unsigned_integer().unwrap(), 0x5A5A);
        l.intensity
    };
    assert_eq!(read(8020, &[0., 0., 1.]), 1.);
    assert_eq!(read(8030, &[0., 0., 1., 0.25]), 0.25);
}

/// Shared subtrees can repeat one occurrence's lights past any useful count: listing them
/// stops at [`MAX_LIGHTS`], and the placements, which list no lights, still walk.
#[test]
fn lights_past_the_ceiling_are_an_error_that_leaves_the_placements_alone() {
    let occs = [
        Occ { sons: vec![1; MAX_LIGHTS + 1], ..Occ::default() },
        Occ { scenes: vec![scene(&[light(731, None, [0, 0, 0], &[])], true, false)], ..Occ::default() },
    ];
    let fs = Fs { globals: palette(), tree: super::tests::tree(&[], &occs), tess: two_face_square() };
    let f = PrcFile::parse(&prc(&[fs], &model(&[(0, 1)]))).unwrap();
    assert!(matches!(f.lights(), Err(PrcError::Malformed(m)) if m.contains("lights")));
    assert_eq!(f.model_tree().map(|n| n.len()), Ok(MAX_LIGHTS + 2));
}

/// Scenes with no lights, or inactive ones, still count towards the ceiling, so repeating
/// them through a shared subtree cannot make listing the lights run without bound.
#[test]
fn empty_and_inactive_scenes_count_towards_the_ceiling() {
    let occs = [
        Occ { sons: vec![1; MAX_LIGHTS / 2 + 1], ..Occ::default() },
        Occ { scenes: vec![scene(&[], true, false), scene(&[light(731, None, [0, 0, 0], &[])], false, false)], ..Occ::default() },
    ];
    let fs = Fs { globals: palette(), tree: super::tests::tree(&[], &occs), tess: two_face_square() };
    let f = PrcFile::parse(&prc(&[fs], &model(&[(0, 1)]))).unwrap();
    assert!(matches!(f.lights(), Err(PrcError::Malformed(m)) if m.contains("lights")));
}

/// Lights that no root reaches are still stored while the file is read, so the ceiling caps
/// them too, over all its file structures together.
#[test]
fn stored_lights_count_towards_the_ceiling_across_file_structures() {
    let fs = || {
        let occs = [Occ::default(), Occ { scenes: vec![scene(&[], true, false); MAX_LIGHTS / 2 + 1], ..Occ::default() }];
        Fs { globals: palette(), tree: super::tests::tree(&[], &occs), tess: two_face_square() }
    };
    let f = PrcFile::parse(&prc(&[fs(), fs()], &model(&[(0, 1)]))).unwrap();
    assert!(matches!(f.lights(), Err(PrcError::Malformed(m)) if m.contains("lights")));
    assert_eq!(f.model_tree().map(|n| n.len()), Ok(1));
}
