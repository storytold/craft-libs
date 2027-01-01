use super::tests::quad;
use super::*;

/// The marks of a quad split into corners `0, 1, 2` and `0, 2, 3`: edge 2 of the first triangle
/// and edge 0 of the second.
const QUAD_MARKS: [u8; 2] = [0b100, 0b001];

/// MikkTSpace run directly on vertices 0 to 3 of a mesh as one face with four corners.
struct QuadReference<'a> {
    mesh: &'a Mesh,
    out: [Vec4; 4],
}

impl mikktspace::Geometry for QuadReference<'_> {
    fn num_faces(&self) -> usize {
        1
    }
    fn num_vertices_of_face(&self, _face: usize) -> usize {
        4
    }
    fn position(&self, _face: usize, vert: usize) -> [f32; 3] {
        self.mesh.positions[vert].to_array()
    }
    fn normal(&self, _face: usize, vert: usize) -> [f32; 3] {
        self.mesh.normals[vert].to_array()
    }
    fn tex_coord(&self, _face: usize, vert: usize) -> [f32; 2] {
        [self.mesh.uvs[vert].x, 1.0 - self.mesh.uvs[vert].y]
    }
    fn set_tangent_encoded(&mut self, tangent: [f32; 4], _face: usize, vert: usize) {
        self.out[vert] = Vec4::from_array(tangent);
    }
}

/// The tangents of vertices 0 to 3 from [`QuadReference`], perpendicular to the normals.
fn quad_reference(mesh: &Mesh) -> [Vec4; 4] {
    let mut reference = QuadReference { mesh, out: [Vec4::ZERO; 4] };
    assert!(mikktspace::generate_tangents(&mut reference));
    std::array::from_fn(|v| {
        let (t, n) = (reference.out[v], mesh.normals[v]);
        (t.truncate() - n * n.dot(t.truncate())).normalize().extend(t.w)
    })
}

/// A quad with a trapezoid UV layout, split the way importers do: two fan triangles with the
/// diagonal marked. `lift` moves its third corner out of the plane of the others.
fn trapezoid_quad(lift: f32) -> Mesh {
    let mut m = Mesh::from_parts(
        vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, lift), Vec3::new(0.0, 1.0, 0.0)],
        None,
        vec![Vec2::new(0.0, 0.9), Vec2::new(1.0, 1.0), Vec2::new(0.9, 0.0), Vec2::new(0.3, 0.2)],
        vec![0, 1, 2, 0, 2, 3],
        "Default",
    )
    .unwrap();
    m.diagonals = QUAD_MARKS.to_vec();
    m.compute_tangents();
    m
}

/// Largest angle in degrees between the tangents of `a` and `b`, and whether any sign differs. Every
/// tangent must be a finite unit vector.
fn tangent_gap(a: &[Vec4], b: &[Vec4]) -> (f32, bool) {
    assert_eq!(a.len(), b.len());
    for t in a.iter().chain(b) {
        assert!((t.truncate().length() - 1.0).abs() < 1e-3, "{t} is not a unit vector");
    }
    let angle = a.iter().zip(b).map(|(x, y)| x.truncate().dot(y.truncate()).clamp(-1.0, 1.0).acos().to_degrees()).fold(0.0, f32::max);
    (angle, a.iter().zip(b).any(|(x, y)| x.w != y.w))
}

fn assert_same_tangents(a: &[Vec4], b: &[Vec4]) {
    // `acos` near 1 is accurate to about 0.03 degrees in `f32`.
    let (angle, flipped) = tangent_gap(a, b);
    assert!(angle < 0.05 && !flipped, "the tangents differ by {angle} degrees (a sign differs: {flipped})");
}

#[test]
fn warped_quad_tangents_match_quad_mikktspace() {
    let m = trapezoid_quad(0.6);
    let reference = quad_reference(&m);
    assert_same_tangents(&m.tangents, &reference);

    // Without the marks the mesh is two triangles, whose tangents are another frame.
    let mut triangles = m.clone();
    triangles.diagonals.clear();
    triangles.compute_tangents();
    assert!(tangent_gap(&triangles.tangents, &reference).0 > 0.5, "the quad and triangle frames must differ");
}

#[test]
fn a_quad_is_one_face_whichever_corner_its_triangles_start_at() {
    let warped = trapezoid_quad(0.6);
    let turned = |corners: [u32; 3], by: usize| std::array::from_fn::<u32, 3, _>(|k| corners[(k + by) % 3]);
    for first in 0..3 {
        for second in 0..3 {
            let mut m = warped.clone();
            m.indices = [turned([0, 1, 2], first), turned([0, 2, 3], second)].concat();
            // Edge 2 of the first triangle and edge 0 of the second, before the turn.
            m.diagonals = vec![1 << ((2 + 3 - first) % 3), 1 << ((3 - second) % 3)];
            assert_eq!(joined_faces(&m), Some(vec![QUAD]), "{:?} {:?}", m.indices, m.diagonals);
            m.compute_tangents();
            assert_same_tangents(&m.tangents, &warped.tangents);
        }
    }
}

#[test]
fn a_quad_with_uvs_mirrored_along_a_diagonal_stays_two_triangles() {
    let mut m = quad();
    m.uvs = vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ONE];
    m.diagonals = QUAD_MARKS.to_vec();
    assert_eq!(joined_faces(&m), None);
    // A concave UV outline is mirrored along the other diagonal only.
    let mut concave = m.clone();
    concave.uvs = vec![Vec2::new(0.1, 0.5), Vec2::new(0.0, 0.375), Vec2::new(1.0, 0.5), Vec2::new(0.0, 0.625)];
    assert_eq!(joined_faces(&concave), None);
    // Both ends of the diagonal are split, and the two sides get opposite signs.
    assert_eq!(m.compute_tangents_split().len(), 2);
    let signs: Vec<f32> = m.indices.iter().map(|&v| m.tangents[v as usize].w).collect();
    assert!(signs[..3].iter().all(|&w| w == signs[0]) && signs[3..].iter().all(|&w| w == -signs[0]), "{signs:?}");
}

#[test]
fn quad_tangents_with_a_square_uv_layout_do_not_change() {
    let mut m = quad();
    let before = m.tangents.clone();
    m.diagonals = QUAD_MARKS.to_vec();
    m.compute_tangents();
    assert_same_tangents(&m.tangents, &before);
}

#[test]
fn a_quad_among_triangles_leaves_their_tangents_alone() {
    // A separate triangle on each side of the quad, and a collapsed one.
    let warped = trapezoid_quad(0.6);
    let mut m = quad();
    m.indices.truncate(3);
    m.submeshes[0].count = 3;
    let lone = m.clone();
    m.append(&warped).unwrap();
    m.append(&lone).unwrap();
    m.indices.extend([4, 4, 5]);
    m.diagonals.push(0);
    assert_eq!(m.diagonals, [0, QUAD_MARKS[0], QUAD_MARKS[1], 0, 0]);

    m.compute_tangents();

    let mut lone = lone;
    lone.compute_tangents();
    assert_same_tangents(&m.tangents[..3], &lone.tangents[..3]);
    assert_same_tangents(&m.tangents[4..8], &warped.tangents);
    assert_same_tangents(&m.tangents[8..11], &lone.tangents[..3]);
}

#[test]
fn a_folded_quad_with_two_corners_at_one_position_stays_triangles() {
    // Corner 3 has the position of corner 1 and a UV of its own, so MikkTSpace could split the
    // quad into two triangles that both have two corners at one position.
    let mut m = Mesh::from_parts(
        vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::X],
        Some(vec![Vec3::Z; 4]),
        vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(1.0, 0.0), Vec2::new(0.5, 0.5)],
        vec![0, 1, 2, 0, 2, 3],
        "Default",
    )
    .unwrap();
    let before = m.tangents.clone();
    m.diagonals = QUAD_MARKS.to_vec();
    m.compute_tangents();
    assert_eq!(m.tangents, before);
}

#[test]
fn marks_that_are_not_an_intact_quad_keep_the_triangle_tangents() {
    let without_marks = |mut m: Mesh| {
        m.diagonals.clear();
        m.compute_tangents();
        m.tangents
    };
    // A repeated corner, a non-finite UV and a quad collapsed to a point.
    for edit in 0..3 {
        let mut m = trapezoid_quad(0.6);
        match edit {
            0 => m.indices = vec![0, 1, 1, 0, 1, 3],
            1 => m.uvs[2] = Vec2::new(f32::NAN, 0.0),
            _ => m.positions = vec![Vec3::ZERO; 4],
        }
        m.compute_tangents();
        assert!(m.tangents.iter().all(|t| t.is_finite()), "edit {edit}: {:?}", m.tangents);
        assert_eq!(m.tangents, without_marks(m.clone()), "edit {edit}");
    }
    // Marks of other edges, and marks for one triangle only.
    for marks in [vec![0b100, 0b100], vec![0b001, 0b100], vec![0b101, 0b001], vec![0b100]] {
        let mut m = trapezoid_quad(0.6);
        m.diagonals = marks;
        m.compute_tangents();
        assert_eq!(m.tangents, without_marks(m.clone()), "{:?}", m.diagonals);
    }
    // A mesh whose triangles do not share the marked edge.
    let mut m = trapezoid_quad(0.6);
    m.indices = vec![0, 1, 2, 2, 3, 0];
    m.compute_tangents();
    assert_eq!(m.tangents, without_marks(m.clone()));
}

#[test]
fn polygons_beyond_four_corners_stay_triangles() {
    // A fan of three triangles (a pentagon) marks 0b100, 0b101 and 0b001.
    let mut m = Mesh::from_parts(
        vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.3, 1.0, 0.4), Vec3::new(0.5, 1.5, 0.0), Vec3::new(-0.3, 1.0, 0.0)],
        Some(vec![Vec3::Z; 5]),
        vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(0.8, 0.0), Vec2::new(0.5, 0.0), Vec2::new(0.2, 0.0)],
        vec![0, 1, 2, 0, 2, 3, 0, 3, 4],
        "Default",
    )
    .unwrap();
    let before = m.tangents.clone();
    m.diagonals = vec![0b100, 0b101, 0b001];
    m.compute_tangents();
    assert_eq!(m.tangents, before);
}

#[test]
fn a_quad_whose_triangles_have_vertices_of_their_own_is_one_face() {
    let warped = trapezoid_quad(0.6);
    let mut m = warped.clone();
    let (a, c) = (m.duplicate_vertex(0), m.duplicate_vertex(2));
    m.indices = vec![0, 1, 2, a, c, 3];
    m.compute_tangents();
    assert_same_tangents(&m.tangents[..4], &warped.tangents);
    assert_same_tangents(&m.tangents[4..], &[warped.tangents[0], warped.tangents[2]]);

    // A UV seam along the diagonal makes it two triangles.
    m.uvs[a as usize].x += 0.1;
    m.compute_tangents();
    let mut triangles = m.clone();
    triangles.diagonals.clear();
    triangles.compute_tangents();
    assert_eq!(m.tangents, triangles.tangents);
}

#[test]
fn flat_normals_compute_the_tangents_of_planar_quads_from_the_quad() {
    let mut m = trapezoid_quad(0.0);
    let reference = quad_reference(&m);
    m.try_flat_normals().unwrap();
    assert_same_tangents(&m.tangents, &[0, 1, 2, 0, 2, 3].map(|v| reference[v]));
}

#[test]
fn a_uv_remap_computes_tangents_from_the_quads() {
    let mut m = trapezoid_quad(0.6);
    let before = m.tangents.clone();
    m.map_material_uvs(0, |uv| uv + Vec2::X).unwrap();
    assert_same_tangents(&m.tangents, &before);
}

#[test]
fn a_uv_remap_uses_source_triangle_adjacency_for_quads() {
    for gap in [false, true] {
        let mut m = trapezoid_quad(0.6);
        let separate = Mesh::from_parts(
            vec![Vec3::X * 3.0, Vec3::X * 4.0, Vec3::X * 3.0 + Vec3::Y],
            None,
            vec![Vec2::ZERO, Vec2::X, Vec2::Y],
            vec![0, 1, 2],
            "Default",
        )
        .unwrap();
        m.append(&separate).unwrap();
        if gap {
            m.indices[3..].rotate_left(3);
            m.diagonals.swap(1, 2);
            m.materials.push("Other".into());
        }
        let middle_material = usize::from(gap);
        let (separate_start, second_half_start) = if gap { (3, 6) } else { (6, 3) };
        m.submeshes = [(0, 0), (separate_start, middle_material), (second_half_start, 0)]
            .map(|(start, material)| SubMesh { start, count: 3, material, name: m.materials[material].clone() })
            .to_vec();

        let remap = |uv| uv + Vec2::X;
        let mut expected = m.clone();
        let remapped_vertices = if gap { 4 } else { expected.vertex_count() };
        for uv in &mut expected.uvs[..remapped_vertices] {
            *uv = remap(*uv);
        }
        expected.compute_tangents_split();
        m.map_material_uvs(0, remap).unwrap();
        let quad_tangents = |m: &Mesh| [0, 1, 2, second_half_start as usize + 2].map(|slot| m.tangents[m.indices[slot] as usize]);
        assert_same_tangents(&quad_tangents(&m), &quad_tangents(&expected));
    }
}

#[test]
fn append_computes_missing_tangents_from_the_quads() {
    let warped = trapezoid_quad(0.6);
    let mut without = warped.clone();
    without.tangents.clear();
    let mut m = quad();
    m.append(&without).unwrap();
    assert_same_tangents(&m.tangents[4..], &warped.tangents);
}

/// The faces MikkTSpace gets for `m`, whose normals are +Z.
fn joined_faces(m: &Mesh) -> Option<Vec<usize>> {
    let (normals, mut corners) = (vec![Vec3::Z; m.vertex_count()], vec![Vec4::ZERO; m.indices.len()]);
    let mut g = Mikk {
        positions: &m.positions,
        normals: &normals,
        uvs: &m.uvs,
        indices: &m.indices,
        diagonals: &m.diagonals,
        corners: &mut corners,
        faces: None,
    };
    let cost = g.welding().unwrap();
    assert!(within_limits(cost), "{cost:?}");
    g.join_quads(cost, None).unwrap();
    g.faces
}

#[test]
fn quads_checked_on_all_threads_join_like_those_checked_on_one() {
    for (subdivisions, parallel) in [(16, false), (128, true)] {
        let mut m = crate::primitives::plane(2.0, subdivisions);
        // The second quad has no marks, so it stays two triangles.
        m.diagonals[2..4].fill(0);
        let count = m.indices.len() / 3;
        assert_eq!(count >= PARALLEL_FACES, parallel);
        let expected: Vec<usize> = [QUAD, 2, 3].into_iter().chain((4..count).step_by(2).map(|first| first | QUAD)).collect();
        assert_eq!(joined_faces(&m), Some(expected), "{subdivisions} subdivisions");
    }
}

#[test]
fn a_quad_stays_triangles_where_its_other_diagonal_has_unsafe_uvs() {
    let mut m = quad();
    assert_eq!(joined_faces(&m), None, "no marks");
    m.diagonals = QUAD_MARKS.to_vec();
    assert_eq!(joined_faces(&m), Some(vec![QUAD]));
    // The UV area of corners 0, 1 and 3 underflows `f32`; the two triangles have ordinary areas.
    m.uvs = vec![Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::new(0.5, 1e-39)];
    assert_eq!(joined_faces(&m), None);
}

#[test]
fn a_quad_stays_triangles_when_mikk_corner_order_loses_the_uv_area() {
    let mut m = quad();
    m.uvs = vec![Vec2::ONE, Vec2::ZERO, Vec2::new(2f32.powi(-26), 0.0), Vec2::new(3.0, 1.0)];
    m.indices = vec![1, 2, 0, 0, 2, 3];
    m.diagonals = vec![0b010, 0b001];
    assert!(m.indices.as_chunks::<3>().0.iter().all(|half| mikk_uvs_safe(&m.positions, &m.uvs, half)));
    assert_eq!(joined_faces(&m), None);
}

#[test]
fn quads_stay_triangles_when_joining_them_could_pass_the_valence_limit() {
    // `count` parallelograms around one point, which is the second corner of each: a corner of
    // one triangle, or of two when MikkTSpace splits along the other diagonal.
    let fan = |count: usize| {
        let mut m = Mesh { positions: vec![Vec3::ZERO], ..Mesh::default() };
        for i in 0..count {
            let at = |step: f32| {
                let (sin, cos) = ((i as f32 + step) * std::f32::consts::TAU / count as f32).sin_cos();
                Vec3::new(cos, sin, 0.0)
            };
            let (from, to) = (at(0.0), at(0.5));
            let first = m.vertex_count() as u32;
            m.positions.extend([from, to, from + to]);
            m.indices.extend([first, 0, first + 1, first, first + 1, first + 2]);
            m.diagonals.extend(QUAD_MARKS);
        }
        m.uvs = m.positions.iter().map(|p| p.truncate()).collect();
        m
    };
    let few = MAX_MIKKTSPACE_VALENCE / 2;
    assert_eq!(joined_faces(&fan(few)).map(|faces| faces.len()), Some(few));
    assert_eq!(joined_faces(&fan(few + 1)), None);
}

#[test]
fn weld_work_is_exact_past_the_limit_and_bounded_within_it() {
    // 100 corners at each of 8,192 evenly spaced positions. The first pass over 2,048 cells puts
    // four positions together, which is past the limit; split fully, each stands alone.
    let mut vertices: Vec<WeldedCorners> = (0..8192).map(|i| (Vec3::X * (i as f32 / 8192.0), 100)).collect();
    assert_eq!(weld_work(vertices.clone()).unwrap(), 8192 * 100 * 100);
    // Few enough corners stay within the limit unsplit, whatever their exact work is.
    let few: Vec<_> = vertices.iter().map(|&(p, _)| (p, 6)).collect();
    assert!((8192 * 36..=MAX_MIKKTSPACE_WELD_WORK).contains(&weld_work(few).unwrap()));
    // 12,000 more corners at one of them cannot be split.
    vertices.push((Vec3::ZERO, 12_000));
    assert_eq!(weld_work(vertices).unwrap(), 12_100 * 12_100 + 8191 * 100 * 100);
    assert_eq!(weld_work(Vec::new()).unwrap(), 0);
}
