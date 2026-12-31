//! Additional UV layouts, UV limits, UV density and hard edges the UV layout does not split.

use super::tests::{quad, reservations_of};
use super::*;

/// `m` with two additional layouts that hold a different UV for every vertex.
fn with_layouts(mut m: Mesh) -> Mesh {
    let layout = |sign: f32| (0..m.vertex_count()).map(|v| Vec2::new(v as f32 * sign, 0.5)).collect();
    m.extra_uvs = vec![layout(1.0), layout(-1.0)];
    m
}

/// The additional UVs of every triangle corner, which no vertex split may change.
fn corner_layouts(m: &Mesh) -> Vec<Vec<Vec2>> {
    m.extra_uvs.iter().map(|set| m.indices.iter().map(|&i| set[i as usize]).collect()).collect()
}

/// Two triangles that share the edge from vertex 1 to vertex 2 at x = 1. Their UVs are their
/// positions.
fn two_triangles() -> Mesh {
    let positions = vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::X * 2.0];
    let uvs = positions.iter().map(|p| p.truncate()).collect();
    with_layouts(Mesh::from_parts(positions, None, uvs, vec![0, 1, 2, 1, 3, 2], "m").unwrap())
}

#[test]
fn uv_sets_are_the_working_layout_and_the_additional_ones() {
    assert_eq!(Mesh::default().uv_set_count(), 0);
    assert_eq!(quad().uv_set_count(), 1);
    assert_eq!(with_layouts(quad()).uv_set_count(), 3);
}

#[test]
fn additional_layouts_follow_vertices_split_between_materials() {
    let mut m = with_layouts(quad());
    m.materials.push("second".into());
    m.submeshes[0].count = 3;
    m.submeshes.push(SubMesh { name: "second".into(), material: 1, start: 3, count: 3 });
    let before = corner_layouts(&m);
    m.map_material_uvs(1, |uv| uv + Vec2::X).unwrap();
    m.validate().unwrap();
    assert_eq!(m.vertex_count(), 6);
    assert_eq!(corner_layouts(&m), before);
}

#[test]
fn additional_layouts_follow_vertices_split_by_a_remap_and_its_tangents() {
    // The first map moves the second triangle's UVs away, which splits both shared vertices. The
    // second mirrors them about the shared edge: the UVs there stay, and the tangents split them.
    let maps: [fn(Vec2, Vec2) -> Vec2; 2] =
        [|c, uv| if c.x < 1.0 { uv } else { uv + Vec2::X }, |c, uv| if c.x < 1.0 { uv } else { Vec2::new(2.0 - uv.x, uv.y) }];
    for map in maps {
        let mut m = two_triangles();
        let before = corner_layouts(&m);
        m.map_material_uvs_with(0, map).unwrap();
        m.validate().unwrap();
        assert_eq!(m.vertex_count(), 6);
        assert_eq!(corner_layouts(&m), before);
    }
}

#[test]
fn additional_layouts_follow_vertices_split_by_tangents() {
    // The UVs of the second triangle run the other way, so the shared vertices get two frames.
    let mut m = two_triangles();
    m.uvs[3] = Vec2::ZERO;
    let before = corner_layouts(&m);
    assert_eq!(m.compute_tangents_split(), [1, 2]);
    m.validate().unwrap();
    assert_eq!(corner_layouts(&m), before);

    // A layout of another length keeps the vertices as they are.
    let mut m = two_triangles();
    m.uvs[3] = Vec2::ZERO;
    m.extra_uvs[1].pop();
    assert_eq!(m.compute_tangents_split(), Vec::<u32>::new());
    assert_eq!((m.vertex_count(), m.tangents.len(), m.extra_uvs[0].len(), m.extra_uvs[1].len()), (4, 4, 4, 3));
}

#[test]
fn additional_layouts_survive_flat_normals_and_subdivision() {
    let m = with_layouts(quad());
    let mut flat = m.clone();
    flat.try_flat_normals().unwrap();
    flat.validate().unwrap();
    assert_eq!(corner_layouts(&flat), corner_layouts(&m));

    let fine = m.try_subdivided().unwrap();
    fine.validate().unwrap();
    assert_eq!(fine.extra_uvs[0][..4], m.extra_uvs[0]);
    // The first triangle's children start (0, midpoint of 0 and 1, midpoint of 2 and 0).
    let marks: Vec<f32> = fine.indices[..3].iter().map(|&i| fine.extra_uvs[0][i as usize].x).collect();
    assert_eq!(marks, [0.0, 0.5, 1.0]);
}

#[test]
fn append_pads_the_additional_layouts_a_side_lacks_with_zeros() {
    let extra = with_layouts(quad());
    let mut joined = quad();
    joined.append(&extra).unwrap();
    joined.append(&quad()).unwrap();
    let mut one = quad();
    one.extra_uvs = vec![vec![Vec2::ONE; 4]];
    joined.append(&one).unwrap();
    joined.validate().unwrap();
    let zeros = [Vec2::ZERO; 4];
    for (set, layout) in extra.extra_uvs.iter().enumerate() {
        assert_eq!(joined.extra_uvs[set][..4], zeros);
        assert_eq!(joined.extra_uvs[set][4..8], layout[..]);
        assert_eq!(joined.extra_uvs[set][8..12], zeros);
    }
    assert_eq!(joined.extra_uvs[0][12..], [Vec2::ONE; 4]);
    assert_eq!(joined.extra_uvs[1][12..], zeros);

    let mut from_empty = Mesh::default();
    from_empty.append(&extra).unwrap();
    assert_eq!(from_empty.extra_uvs, extra.extra_uvs);
}

#[test]
fn an_additional_layout_of_another_length_is_an_error() {
    let mut short = with_layouts(quad());
    short.extra_uvs[1].pop();
    let before = short.clone();
    assert!(short.validate().is_err());
    assert!(short.try_flat_normals().is_err());
    assert!(short.try_subdivided().is_err());
    assert!(short.map_material_uvs(0, |uv| uv).is_err());
    assert!(short.uv_tiles(0).is_empty());
    assert!(short.remapped_extra_uvs([(0, 0)].into_iter()).is_err());
    assert!(short.append(&quad()).is_err());
    assert_eq!(short, before);
    let mut m = quad();
    assert!(m.append(&short).is_err());
    assert_eq!(m, quad());

    let mut seam = with_layouts(quad());
    seam.uvs = vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ONE];
    assert!(!seam.clone().compute_tangents_split().is_empty());
    seam.extra_uvs[1].pop();
    let (indices, vertex_count) = (seam.indices.clone(), seam.vertex_count());
    assert!(seam.compute_tangents_split().is_empty());
    assert_eq!(seam.indices, indices);
    assert_eq!(seam.vertex_count(), vertex_count);
}

#[test]
fn remapped_layouts_take_each_new_vertex_from_its_source() {
    let m = with_layouts(quad());
    let pairs = [(3, 1), (0, 0), (3, 2)];
    let sets = m.remapped_extra_uvs(pairs.into_iter()).unwrap();
    assert_eq!(sets, m.extra_uvs.iter().map(|set| vec![set[0], set[3], set[3]]).collect::<Vec<_>>());
    assert_eq!(quad().remapped_extra_uvs(pairs.into_iter()).unwrap(), Vec::<Vec<Vec2>>::new());
    // A source past the last vertex, a new vertex past the count, and one that no pair names.
    for bad in [[(4, 0), (0, 1)], [(0, 0), (1, 2)], [(0, 0), (1, 0)]] {
        assert!(m.remapped_extra_uvs(bad.into_iter()).is_err(), "{bad:?}");
        assert!(quad().remapped_extra_uvs(bad.into_iter()).unwrap().is_empty(), "{bad:?}");
    }
}

#[test]
fn paint_geometry_is_everything_but_the_additional_layouts() {
    let m = quad();
    assert!(m.same_paint_geometry(&m));
    assert!(m.same_paint_geometry(&with_layouts(m.clone())));
    let changes: [fn(&mut Mesh); 9] = [
        |m| m.positions[0].x += 1.0,
        |m| m.normals[0] = Vec3::X,
        |m| m.tangents[0].w = -m.tangents[0].w,
        |m| m.uvs[0].x += 1.0,
        |m| m.colors = vec![Vec4::ONE; 4],
        |m| m.indices.rotate_left(3),
        |m| m.submeshes[0].name.push('2'),
        |m| m.materials[0].push('2'),
        |m| m.diagonals = vec![0, 0],
    ];
    for (i, change) in changes.into_iter().enumerate() {
        let mut other = m.clone();
        change(&mut other);
        assert!(!m.same_paint_geometry(&other), "change {i}");
    }
}

#[test]
fn validate_rejects_uvs_beyond_the_limit_in_every_layout() {
    let valid = |uv: Vec2| {
        let mut working = quad();
        working.uvs[1] = uv;
        let mut additional = with_layouts(quad());
        additional.extra_uvs[1][2] = uv;
        let results = [working.validate().is_ok(), additional.validate().is_ok()];
        assert_eq!(results[0], results[1], "{uv}");
        results[0]
    };
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.0e30, -2.0e6, MAX_UV.next_up()] {
        assert!(!valid(Vec2::new(bad, 0.0)), "{bad}");
        assert!(!valid(Vec2::new(0.0, bad)), "{bad}");
    }
    // A UDIM layout, and the limit itself.
    assert!(valid(Vec2::new(1009.5, 0.5)));
    assert!(valid(Vec2::new(-MAX_UV, MAX_UV)));
}

#[test]
fn a_remap_to_a_uv_beyond_the_limit_is_an_error() {
    let mut m = quad();
    assert!(m.map_material_uvs(0, |uv| uv * 2.0e6).is_err());
    assert!(m.map_material_uvs_with(0, |_, uv| uv * 2.0e6).is_err());
    assert_eq!(m, quad());
}

const KEEP: UvMapOptions = UvMapOptions { keep_tangents: true, max_triangles: MAX_TRIANGLES };

#[test]
fn a_remap_that_keeps_the_tangents_changes_only_the_uvs() {
    // The plane's stored tangents turned around their normals, as a file can bring them along.
    let mut m = crate::primitives::plane(3.0, 4);
    for (tangent, normal) in m.tangents.iter_mut().zip(&m.normals) {
        *tangent = (glam::Quat::from_axis_angle(*normal, 0.5) * tangent.truncate()).extend(tangent.w);
    }
    let mut expected = m.clone();
    for uv in &mut expected.uvs {
        *uv = *uv * 0.5 + Vec2::splat(0.25);
    }
    let map = |_: Vec2, uv: Vec2| uv * 0.5 + Vec2::splat(0.25);
    let mut again = m.clone();
    m.map_material_uvs_with_options(0, KEEP, map).unwrap();
    m.validate().unwrap();
    assert_eq!(m, expected);

    // The default computes them again.
    again.map_material_uvs_with(0, map).unwrap();
    assert_ne!(again.tangents, expected.tangents);
}

#[test]
fn a_remap_that_keeps_the_tangents_splits_only_different_uvs() {
    // Mirrored about the shared edge, the UVs there stay. Moved away, they differ.
    let maps: [fn(Vec2, Vec2) -> Vec2; 2] =
        [|c, uv| if c.x < 1.0 { uv } else { Vec2::new(2.0 - uv.x, uv.y) }, |c, uv| if c.x < 1.0 { uv } else { uv + Vec2::X }];
    for (map, vertices) in maps.into_iter().zip([4, 6]) {
        let mut m = two_triangles();
        m.tangents = (0..4).map(|v| Vec4::new(v as f32, 1.0, 0.0, -1.0)).collect();
        let corner_tangents = |m: &Mesh| m.indices.iter().map(|&i| m.tangents[i as usize]).collect::<Vec<_>>();
        let (layouts, tangents) = (corner_layouts(&m), corner_tangents(&m));
        m.map_material_uvs_with_options(0, KEEP, map).unwrap();
        m.validate().unwrap();
        assert_eq!(m.vertex_count(), vertices);
        assert_eq!((corner_layouts(&m), corner_tangents(&m)), (layouts, tangents));
    }
}

#[test]
fn a_remap_that_keeps_the_tangents_reuses_a_copy_for_the_same_uv() {
    let mut m = quad();
    m.indices.extend([0, 1, 3]);
    m.submeshes[0].count = 9;
    let first_uv = m.uvs[0];
    // The last two triangles give vertex 0 the same new UV.
    m.map_material_uvs_with_options(0, KEEP, |c, uv| if c.x < 0.5 && uv == first_uv { uv + Vec2::X } else { uv }).unwrap();
    assert_eq!(m.indices[3], m.indices[6]);
    assert_ne!(m.indices[3], m.indices[0]);
    assert_eq!(m.vertex_count(), 5);
}

#[test]
fn a_remap_that_keeps_the_tangents_copies_vertices_of_other_materials() {
    let mut m = quad();
    m.materials.push("second".into());
    m.submeshes[0].count = 3;
    m.submeshes.push(SubMesh { name: "second".into(), material: 1, start: 3, count: 3 });
    let before = m.clone();
    m.map_material_uvs_with_options(1, KEEP, |_, uv| uv + Vec2::X).unwrap();
    m.validate().unwrap();
    assert_eq!(m.vertex_count(), 6);
    assert_eq!(m.uvs[..3], before.uvs[..3]);
    assert_eq!(m.tangents[4..], [before.tangents[0], before.tangents[2]]);
}

#[test]
fn a_remap_reserves_only_what_its_splits_and_tangents_need() {
    // The room for UVs of split vertices, for the vertices whose tangents are computed again and
    // for the triangles whose indices can change.
    let room = |remap: &dyn Fn(&mut Mesh), tangents: usize| {
        let mut m = two_triangles();
        m.tangents = vec![Vec4::new(1.0, 0.0, 0.0, 1.0); tangents];
        let noted = reservations_of(|| remap(&mut m));
        m.validate_attributes(true, MAX_TRIANGLES).unwrap();
        assert_eq!(m.tangents.is_empty(), tangents == 0);
        ["split UVs", "remapped vertices", "remapped triangles"]
            .map(|name| noted.iter().filter(|(what, _)| *what == name).map(|(_, capacity)| capacity).sum::<usize>())
    };
    let same = |_: Vec2, uv: Vec2| uv;
    let moved = |_: Vec2, uv: Vec2| uv + Vec2::X;
    let split = |c: Vec2, uv: Vec2| if c.x < 1.0 { uv } else { uv + Vec2::X };

    assert_eq!(room(&|m| m.map_material_uvs_with(0, same).unwrap(), 4), [0, 0, 0]);
    assert_eq!(room(&|m| m.map_material_uvs_with(0, moved).unwrap(), 4), [0, 6, 2]);
    // Two corners of the second triangle leave the UVs of the vertices they share with the first.
    assert_eq!(room(&|m| m.map_material_uvs_with(0, split).unwrap(), 4), [2, 6, 2]);
    assert_eq!(room(&|m| m.map_material_uvs_with(0, split).unwrap(), 0), [2, 0, 2]);
    assert_eq!(room(&|m| m.map_material_uvs_with_options(0, KEEP, moved).unwrap(), 4), [0, 0, 0]);
    assert_eq!(room(&|m| m.map_material_uvs_with_options(0, KEEP, split).unwrap(), 4), [2, 0, 2]);
    // The map without the centroid gives each vertex one UV.
    assert_eq!(room(&|m| m.map_material_uvs(0, |uv| uv).unwrap(), 4), [0, 0, 0]);
    assert_eq!(room(&|m| m.map_material_uvs(0, |uv| uv + Vec2::X).unwrap(), 4), [0, 4, 2]);
    assert_eq!(room(&|m| m.map_material_uvs(0, |uv| uv + Vec2::X).unwrap(), 0), [0, 0, 0]);
}

#[test]
fn a_remap_that_changes_no_index_writes_the_uv_of_the_first_corner() {
    // The centroid's side gives the shared vertices zeros of different signs.
    let signed = |c: Vec2, uv: Vec2| Vec2::new(uv.x + 1.0, if c.x < 1.0 { 0.0 } else { -0.0 });
    let mut m = two_triangles();
    let before = m.clone();
    m.map_material_uvs_with_options(0, KEEP, signed).unwrap();
    assert_eq!((&m.indices, m.vertex_count()), (&before.indices, 4));
    for (v, uv) in m.uvs.iter().enumerate() {
        assert_eq!(uv.x, before.uvs[v].x + 1.0);
        assert_eq!(uv.y.is_sign_negative(), v == 3, "vertex {v}");
    }
}

#[test]
fn bounds_of_a_material_cover_only_its_triangles() {
    let mut m = quad();
    assert_eq!(m.bounds_of_material(0), Some((Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0))));
    assert_eq!(m.bounds_of_material(1), None);

    // The second triangle has a material of its own and a corner nothing else uses.
    m.positions[3] = Vec3::new(-2.0, 1.0, 5.0);
    m.materials.push("second".into());
    m.submeshes[0].count = 3;
    m.submeshes.push(SubMesh { name: "second".into(), material: 1, start: 3, count: 3 });
    assert_eq!(m.bounds_of_material(0), Some((Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0))));
    assert_eq!(m.bounds_of_material(1), Some((Vec3::new(-2.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 5.0))));
    m.positions[3].x = f32::NAN;
    assert_eq!(m.bounds_of_material(1), Some((Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0))));
}

#[test]
fn uv_density_is_mesh_units_per_uv_unit() {
    assert_eq!(quad().uv_density(0), Some(1.0));
    let plane = crate::primitives::plane(3.0, 4).uv_density(0).unwrap();
    assert!((plane - 3.0).abs() < 1e-4, "{plane}");
    assert_eq!(quad().uv_density(1), None, "no triangles of that material");
}

#[test]
fn uv_density_holds_for_very_small_and_large_areas() {
    for (uv_scale, scale) in [(1e-4, 1.0), (1e-25, 1.0), (1.0, 1e25), (1e-10, 1e25)] {
        let mut m = quad();
        m.uvs.iter_mut().for_each(|uv| *uv *= uv_scale);
        m.positions.iter_mut().for_each(|p| *p *= scale);
        let density = m.uv_density(0).unwrap();
        assert!((density * uv_scale / scale - 1.0).abs() < 1e-5, "uv scale {uv_scale}, scale {scale}: {density}");
    }
    let mut m = quad();
    m.uvs.fill(Vec2::ZERO);
    assert_eq!(m.uv_density(0), None, "no UV area");
    let mut m = quad();
    m.uvs[0].x = f32::NAN;
    assert_eq!(m.uv_density(0), None, "no finite UV area");
    // The differences from the first corner round to one direction, but the triangle has UV area.
    let mut m = quad();
    m.indices.truncate(3);
    m.submeshes[0].count = 3;
    m.uvs[..3].copy_from_slice(&[Vec2::ONE, Vec2::ZERO, Vec2::new(0.0, 2f32.powi(-60))]);
    assert_eq!(m.uv_density(0), Some(2f32.powi(30)));
    // 1e30 mesh units over 1e-19 UV units do not fit in `f32`.
    let mut m = quad();
    m.uvs.iter_mut().for_each(|uv| *uv *= 1e-19);
    m.positions.iter_mut().for_each(|p| *p *= 1e30);
    assert_eq!(m.uv_density(0), None);

    let tiny = f32::from_bits(1);
    let m = Mesh::from_parts(
        vec![Vec3::ZERO, Vec3::X * tiny, Vec3::Y * tiny],
        None,
        vec![Vec2::ZERO, Vec2::X * MAX_UV, Vec2::Y * MAX_UV],
        vec![0, 1, 2],
        "m",
    )
    .unwrap();
    assert_eq!(m.uv_density(0), None, "positive density rounds to zero");
}

/// [`quad`] with vertex 4 a copy of vertex 0 at `uv` with `normal`, used by the second triangle:
/// the diagonal (0, 2) and (4, 2) has two sides.
fn split_quad(uv: Vec2, normal: Vec3) -> Mesh {
    let mut mesh = quad();
    mesh.positions.push(mesh.positions[0]);
    mesh.normals.push(normal);
    mesh.tangents.push(mesh.tangents[0]);
    mesh.uvs.push(uv);
    mesh.indices[3] = 4;
    mesh
}

#[test]
fn missing_seams_are_hard_edges_the_uv_layout_does_not_split() {
    let none = vec![Vec::<(u32, u32)>::new()];
    assert_eq!(quad().missing_seam_edges(), none, "a smooth quad has no hard edge");

    let shared_uv = quad().uvs[0];
    let smooth_split = split_quad(shared_uv, Vec3::Z);
    assert_eq!(smooth_split.missing_seam_edges(), none, "the same normal on both sides is a smooth edge");

    let hard = split_quad(shared_uv, Vec3::new(1.0, 0.0, 1.0).normalize());
    assert_eq!(hard.missing_seam_edges(), vec![vec![(0, 2), (2, 4)]], "a hard edge inside one UV island");

    let seamed = split_quad(Vec2::new(0.9, 0.9), hard.normals[4]);
    assert_eq!(seamed.missing_seam_edges(), none, "a hard edge on a UV seam is fine");

    let mut short_normals = quad();
    short_normals.normals.iter_mut().for_each(|normal| *normal *= 0.5);
    assert_eq!(short_normals.missing_seam_edges(), none, "normals shorter than unit length point the same way");
    assert_eq!(split_quad(shared_uv, Vec3::Z * 0.5).missing_seam_edges(), none, "normals of different lengths point the same way");

    let mut no_normals = quad();
    no_normals.normals.fill(Vec3::ZERO);
    assert_eq!(no_normals.missing_seam_edges(), none, "two missing normals agree");
}

#[test]
fn a_third_side_with_other_uvs_does_not_hide_a_missing_seam() {
    // A third triangle at the diagonal has UVs and vertices of its own.
    let mut mesh = split_quad(quad().uvs[0], Vec3::X);
    let first = mesh.vertex_count() as u32;
    mesh.positions.extend([mesh.positions[0], mesh.positions[2], Vec3::Z]);
    mesh.normals.extend([Vec3::Y; 3]);
    mesh.tangents.extend([mesh.tangents[0]; 3]);
    mesh.uvs.extend([Vec2::splat(3.0), Vec2::splat(4.0), Vec2::new(3.0, 4.0)]);
    mesh.indices.extend([first, first + 1, first + 2]);
    mesh.submeshes[0].count = 9;
    assert_eq!(mesh.missing_seam_edges(), vec![vec![(0, 2), (2, 4)]]);
}

#[test]
fn a_missing_seam_does_not_depend_on_which_of_three_sides_comes_first() {
    // Three triangles share one edge and its UVs. Two normals lean 0.9 degrees to either side of
    // the third, so only that pair is far enough apart.
    let lean = |degrees: f32| Vec3::new(degrees.to_radians().sin(), 0.0, degrees.to_radians().cos());
    for leans in [[0.0, 0.9, -0.9], [0.9, 0.0, -0.9], [0.9, -0.9, 0.0]] {
        let mut mesh = Mesh::default();
        for (degrees, tip) in leans.into_iter().zip([Vec3::X, Vec3::Z, Vec3::NEG_X]) {
            mesh.positions.extend([Vec3::ZERO, Vec3::Y, tip]);
            mesh.normals.extend([lean(degrees); 3]);
            mesh.uvs.extend([Vec2::ZERO, Vec2::Y, Vec2::X]);
        }
        mesh.indices = (0..9).collect();
        mesh.submeshes = vec![SubMesh { name: "m".into(), material: 0, start: 0, count: 9 }];
        assert_eq!(mesh.missing_seam_edges(), vec![vec![(0, 1), (3, 4), (6, 7)]], "{leans:?}");
    }
}

#[test]
fn missing_seams_join_positions_with_opposite_signed_zero() {
    let mut mesh = split_quad(quad().uvs[0], Vec3::X);
    mesh.positions[4] = Vec3::new(-0.0, 0.0, 0.0);
    assert_eq!(mesh.positions[0], mesh.positions[4]);
    assert_eq!(mesh.missing_seam_edges(), vec![vec![(0, 2), (2, 4)]]);
}

#[test]
fn missing_seams_between_materials_belong_to_both_materials() {
    let mut mesh = split_quad(quad().uvs[0], Vec3::X);
    mesh.materials.push("second".into());
    mesh.submeshes[0].count = 3;
    mesh.submeshes.push(SubMesh { name: "second".into(), material: 1, start: 3, count: 3 });

    assert_eq!(mesh.missing_seam_edges(), vec![vec![(0, 2)], vec![(2, 4)]]);
    mesh.normals[4] = mesh.normals[0];
    assert_eq!(mesh.missing_seam_edges(), vec![Vec::<(u32, u32)>::new(); 2], "a material boundary alone is not a hard edge");
}

#[test]
fn edge_lists_use_clamped_submesh_ranges_once_per_material() {
    let mut mesh = split_quad(quad().uvs[0], Vec3::X);
    mesh.materials.extend(["unlisted".to_owned(), "second".to_owned()]);
    mesh.submeshes[0].count = 3;
    mesh.submeshes.push(SubMesh { name: "second".into(), material: 2, start: 3, count: 3 });
    let mut repeated = mesh.clone();
    repeated.submeshes.swap(0, 1);
    repeated.submeshes[0].count = u32::MAX;
    repeated.submeshes.extend(mesh.submeshes.iter().cloned());

    let listed: Vec<Vec<_>> = repeated.listed_triangles_by_material().map(Iterator::collect).collect();
    assert_eq!(listed, vec![vec![0], vec![], vec![1]]);
    assert_eq!(repeated.missing_seam_edges(), vec![vec![(0, 2)], vec![], vec![(2, 4)]]);
    assert_eq!(repeated.wire_edges(), mesh.wire_edges());

    mesh.uvs[4] = Vec2::splat(0.5);
    repeated.uvs[4] = mesh.uvs[4];
    assert_eq!(repeated.uv_seam_edges(), vec![vec![(0, 2)], vec![], vec![(2, 4)]]);
    mesh.diagonals = vec![4, 1];
    repeated.diagonals.clone_from(&mesh.diagonals);
    assert_eq!(repeated.wire_edges(), mesh.wire_edges());
}

#[test]
fn missing_seams_compare_at_most_the_first_64_sides() {
    let lean = |degrees: f32| Vec3::new(degrees.to_radians().sin(), 0.0, degrees.to_radians().cos());
    let mut mesh = Mesh::default();
    for (side, normal) in [Vec3::Z; 64].into_iter().chain([lean(0.9), lean(-0.9)]).enumerate() {
        mesh.positions.extend([Vec3::ZERO, Vec3::Y, Vec3::X]);
        mesh.normals.extend([normal; 3]);
        mesh.uvs.extend([Vec2::ZERO, Vec2::Y, Vec2::new(side as f32 + 1.0, 0.0)]);
    }
    mesh.indices = (0..mesh.positions.len() as u32).collect();
    mesh.submeshes.push(SubMesh { name: "m".into(), material: 0, start: 0, count: mesh.indices.len() as u32 });

    assert!(mesh.missing_seam_edges()[0].is_empty());
    mesh.normals.swap(63 * 3, 64 * 3);
    assert!(mesh.missing_seam_edges()[0].contains(&(0, 1)));
}

#[test]
fn missing_seams_skip_edges_between_vertices_at_one_position() {
    // Two triangles, each with vertices 0 and 1 at one position, list that edge both ways round.
    let mesh = Mesh {
        positions: vec![Vec3::ZERO, Vec3::ZERO, Vec3::X, Vec3::Y],
        normals: vec![Vec3::Z, Vec3::X, Vec3::Z, Vec3::Z],
        uvs: vec![Vec2::ZERO; 4],
        indices: vec![0, 1, 2, 1, 0, 3],
        submeshes: vec![SubMesh { name: "m".into(), material: 0, start: 0, count: 6 }],
        ..Mesh::default()
    };
    assert_eq!(mesh.missing_seam_edges(), vec![vec![(0, 2), (0, 3), (1, 2), (1, 3)]]);
}
