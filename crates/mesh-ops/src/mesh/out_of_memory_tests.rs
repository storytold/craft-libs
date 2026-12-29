use std::collections::BTreeSet;

use super::tests::{fail_reservation_after, quad};
use super::*;

/// Runs `edit` on copies of `mesh` with each of its reservations failing in turn, and checks that
/// every failure is an out-of-memory error that leaves the copy as it was. Returns what the
/// errors name.
fn failed_reservations<T: std::fmt::Debug>(mesh: &Mesh, mut edit: impl FnMut(&mut Mesh) -> Result<T>) -> BTreeSet<&'static str> {
    let mut names = BTreeSet::new();
    for reservations in 0.. {
        let mut m = mesh.clone();
        fail_reservation_after(Some(reservations));
        let result = edit(&mut m);
        fail_reservation_after(None);
        match result {
            Err(GeomError::OutOfMemory(name)) => names.insert(name),
            result => {
                result.unwrap();
                break;
            }
        };
        assert_eq!(m, *mesh, "after {reservations} reservations");
    }
    names
}

fn assert_named(names: &BTreeSet<&'static str>, expected: &[&str]) {
    for name in expected {
        assert!(names.contains(name), "{name} is not in {names:?}");
    }
}

/// A triangle, a triangle whose UVs are too small for MikkTSpace, a split quad and two faces with
/// coincident corners, one of them at a vertex of its own.
fn mixed_faces() -> Mesh {
    let at = |x: f32, y: f32| Vec3::new(x, y, 0.0);
    let tiny = 1e-19;
    Mesh {
        positions: vec![
            at(0.0, 0.0),
            at(1.0, 0.0),
            at(0.0, 1.0),
            at(2.0, 0.0),
            at(3.0, 0.0),
            at(2.0, 1.0),
            at(4.0, 0.0),
            at(5.0, 0.0),
            at(5.0, 1.0),
            at(4.0, 1.0),
            at(6.0, 0.0),
        ],
        uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ZERO, Vec2::Y * tiny, Vec2::X * tiny, Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y, Vec2::ONE],
        indices: vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 6, 8, 9, 0, 0, 1, 10, 10, 10],
        diagonals: vec![0, 0, 0b100, 0b001, 0, 0],
        ..Mesh::default()
    }
}

/// Two triangles whose UVs run in opposite directions, so the two vertices they share are split.
fn mirrored() -> Mesh {
    Mesh {
        positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0)],
        normals: vec![Vec3::Z; 4],
        uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ZERO],
        extra_uvs: vec![vec![Vec2::ONE; 4]],
        colors: vec![Vec4::ONE; 4],
        indices: vec![0, 1, 2, 1, 3, 2],
        ..Mesh::default()
    }
}

#[test]
fn tangents_that_run_out_of_memory_leave_the_mesh_unchanged() {
    let names = failed_reservations(&mixed_faces(), Mesh::try_compute_tangents);
    assert_named(
        &names,
        &[
            "normal sums",
            "normals",
            "UVs",
            "corner tangents",
            "tangent faces",
            "vertex uses",
            "welded corners",
            "weld cell counts",
            "welded corner ids",
            "welded vertices",
            "vertex face offsets",
            "selected faces",
            "visited edges",
            "MikkTSpace faces",
            "fallback corners",
            "UV gradients",
            "corner groups",
            "unpaired edges",
            "tangent sums",
            "faces with frames",
            "first frames",
            "corners without a frame",
            "tangents",
        ],
    );

    // More collapsed faces than others, and no UVs.
    let mut collapsed = Mesh { indices: vec![0, 1, 2, 0, 0, 1, 10, 10, 10], ..mixed_faces() };
    collapsed.diagonals.clear();
    assert_named(&failed_reservations(&collapsed, Mesh::try_compute_tangents), &["generated frames"]);
    collapsed.uvs.clear();
    collapsed.indices.drain(..3);
    assert_eq!(
        failed_reservations(&collapsed, Mesh::try_compute_tangents),
        BTreeSet::from(["normal sums", "normals", "UVs", "tangents"]),
        "every face is collapsed"
    );
}

#[test]
fn welding_past_the_valence_limit_reports_every_reservation_failure() {
    let mesh = Mesh {
        positions: [Vec3::ZERO, Vec3::X, Vec3::Y].repeat(2),
        normals: vec![Vec3::Z; 6],
        uvs: [Vec2::ZERO, Vec2::X, Vec2::Y].repeat(2),
        indices: [0, 1, 2, 3, 4, 5].repeat(MAX_MIKKTSPACE_VALENCE / 2 + 1),
        ..Mesh::default()
    };
    let names = failed_reservations(&mesh, |m| {
        Mikk { positions: &m.positions, normals: &m.normals, uvs: &m.uvs, indices: &m.indices, diagonals: &[], corners: &mut [], faces: None }
            .welding()
            .inspect(|&(valence, _)| assert!(valence > MAX_MIKKTSPACE_VALENCE))
    });
    assert_named(&names, &["corner counts", "welded corner counts"]);
}

#[test]
fn repeated_fallback_edges_report_map_and_queue_allocation_failures() {
    let origin = Vec3::X * 2_000_000.0;
    let mesh = Mesh {
        positions: vec![origin, origin + Vec3::X, origin + Vec3::Y, origin + Vec3::Y * 2.0],
        normals: vec![Vec3::Z; 4],
        uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::Y],
        indices: vec![0, 1, 2, 0, 1, 3],
        ..Mesh::default()
    };
    let names = failed_reservations(&mesh, Mesh::try_compute_tangents);
    assert_named(&names, &["unpaired edges", "repeated edges", "repeated edge queue"]);
}

#[test]
fn taking_a_queued_edge_does_not_grow_the_map() {
    let mut queues: HashMap<u32, VecDeque<u32>> = HashMap::new();
    assert_eq!(take_queued(&mut queues, &0), None);
    assert_eq!(queues.capacity(), 0, "a lookup in an empty map");

    queues.insert(0, VecDeque::from([10, 11]));
    // A full map would grow for a missing key.
    while queues.len() < queues.capacity() {
        queues.insert(queues.len() as u32, VecDeque::from([12]));
    }
    let full = queues.capacity();
    assert_eq!(take_queued(&mut queues, &u32::MAX), None);
    assert_eq!(queues.capacity(), full, "a lookup in a full map");

    assert_eq!(take_queued(&mut queues, &0), Some(10));
    assert_eq!(queues.len(), full, "a queue with items left stays");
    assert_eq!(take_queued(&mut queues, &0), Some(11));
    assert_eq!(queues.len(), full - 1, "an empty queue is dropped");
    assert_eq!(take_queued(&mut queues, &0), None);
}

#[test]
fn adding_a_safe_neighbor_to_fallback_faces_reports_allocation_failure() {
    let mesh = Mesh {
        positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, -Vec3::Y],
        uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::Y * 1e-39],
        indices: vec![0, 1, 2, 1, 0, 3],
        ..Mesh::default()
    };
    assert!(mikk_uvs_safe(&mesh.positions, &mesh.uvs, &mesh.indices[..3]));
    assert!(!mikk_uvs_safe(&mesh.positions, &mesh.uvs, &mesh.indices[3..]));

    let mut face_failures = 0;
    let names = failed_reservations(&mesh, |m| {
        let result = connected_fallback_faces(&m.indices, &[0, 1], &[1]);
        if matches!(result, Err(GeomError::OutOfMemory(FACES))) {
            face_failures += 1;
        }
        result.inspect(|faces| assert_eq!(faces.as_slice(), [0, 1]))
    });
    assert_named(&names, &[FACES, "visited edges"]);
    // The face reservations cover the incident list, the seed copy, and the neighbor append.
    assert_eq!(face_failures, 3);
}

#[test]
fn a_tangent_split_that_runs_out_of_memory_leaves_the_mesh_unchanged() {
    let mut m = mirrored();
    let names = failed_reservations(&m, Mesh::try_compute_tangents_split);
    assert_named(
        &names,
        &["corner tangents", "vertex copies", "copied frames", "split indices", "positions", "normals", "UVs", "colors", "additional UVs"],
    );
    assert_eq!(m.try_compute_tangents_split().unwrap(), [1, 2]);
    m.validate().unwrap();

    let without_normals = Mesh { normals: Vec::new(), ..mirrored() };
    assert_named(&failed_reservations(&without_normals, Mesh::try_compute_tangents_split), &["normal sums", "colors"]);
}

/// [`mirrored`] with a third triangle of another material on the edge from vertex 0 to vertex 2,
/// and equal UVs on both sides of the shared edge until a remap changes them.
fn two_materials() -> Mesh {
    let positions = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0), -Vec3::X];
    let listing = |material: usize, start: u32, count: u32| SubMesh { name: "s".into(), material, start, count };
    Mesh {
        normals: vec![Vec3::Z; 5],
        tangents: vec![Vec4::new(1.0, 0.0, 0.0, 1.0); 5],
        uvs: positions.iter().map(|p| p.truncate()).collect(),
        extra_uvs: vec![positions.iter().map(|p| p.truncate() * 0.5).collect()],
        colors: vec![Vec4::ONE; 5],
        indices: vec![0, 1, 2, 1, 3, 2, 0, 2, 4],
        materials: vec!["a".into(), "b".into()],
        submeshes: vec![listing(0, 0, 6), listing(1, 6, 3)],
        positions,
        ..Mesh::default()
    }
}

#[test]
fn a_uv_remap_that_runs_out_of_memory_leaves_the_mesh_unchanged() {
    // The second triangle's centroid is the one past the diagonal from (1, 0) to (0, 1).
    let second = |c: Vec2| c.x + c.y > 1.0;
    let reserved =
        ["vertex copies", "duplicated vertices", "remapped triangles", "positions", "normals", "tangents", "UVs", "colors", "additional UVs"];

    // Both triangles keep the UVs of the edge they share, and the second is mirrored, so the
    // vertices on that edge get tangent copies.
    let mirror = |c: Vec2, uv: Vec2| if second(c) { Vec2::ONE - Vec2::new(uv.y, uv.x) } else { uv };
    let mut m = two_materials();
    let names = failed_reservations(&m, |m| m.map_material_uvs_with(0, mirror));
    assert_named(&names, &reserved);
    assert_named(&names, &["remapped vertices", "remapped vertex sources", "corner tangents", "copied frames"]);
    m.map_material_uvs_with(0, mirror).unwrap();
    m.validate().unwrap();
    assert_eq!(m.vertex_count(), 9, "copies of vertices 0 and 2 for the other material, then of the shared edge for the tangents");
    assert_eq!(m.positions[5..], [Vec3::ZERO, Vec3::Y, Vec3::X, Vec3::Y]);
    assert_eq!(m.indices[6..], [0, 2, 4]);

    let mut without_normals = Mesh { normals: Vec::new(), ..two_materials() };
    let names = failed_reservations(&without_normals, |m| m.map_material_uvs_with(0, mirror));
    assert_named(&names, &["normal sums"]);
    without_normals.map_material_uvs_with(0, mirror).unwrap();
    assert!(without_normals.normals.is_empty());

    // The second triangle moves away, so the vertices on the shared edge get copies for their UVs.
    let moved = |c: Vec2, uv: Vec2| if second(c) { uv + Vec2::X } else { uv };
    let keep = UvMapOptions { keep_tangents: true, ..UvMapOptions::default() };
    let mut m = two_materials();
    let names = failed_reservations(&m, |m| m.map_material_uvs_with_options(0, keep, moved));
    assert_named(&names, &reserved);
    assert_named(&names, &["split UVs", "split vertices"]);
    assert!(!names.contains("corner tangents"), "the tangents are kept");
    m.map_material_uvs_with_options(0, keep, moved).unwrap();
    m.validate().unwrap();
    assert_eq!(m.positions[5..], [Vec3::ZERO, Vec3::Y, Vec3::X, Vec3::Y]);
    assert_eq!(m.extra_uvs[0][5..], [Vec2::ZERO, Vec2::Y * 0.5, Vec2::X * 0.5, Vec2::Y * 0.5]);
    assert_eq!(m.uvs[7..], [Vec2::X * 2.0, Vec2::ONE]);

    // A split quad whose second triangle is listed first.
    let mut quads = two_materials();
    quads.diagonals = vec![0b010, 0b100, 0];
    (quads.submeshes[0].start, quads.submeshes[0].count) = (3, 3);
    quads.submeshes.push(SubMesh { start: 0, ..quads.submeshes[0].clone() });
    let names = failed_reservations(&quads, |m| m.map_material_uvs(0, |uv| uv + Vec2::X));
    assert_named(&names, &reserved);
    assert_named(&names, &["seen vertices", "submesh ranges", "diagonals", "corner tangents"]);
    let corners = |m: &Mesh| m.indices.iter().map(|&v| m.positions[v as usize]).collect::<Vec<_>>();
    let before = corners(&quads);
    quads.map_material_uvs(0, |uv| uv + Vec2::X).unwrap();
    quads.validate().unwrap();
    assert_eq!(corners(&quads), before);
}

#[test]
fn smooth_normals_that_run_out_of_memory_leave_the_mesh_unchanged() {
    let named = |mesh: &Mesh, expected: &[&str]| {
        assert_named(&failed_reservations(mesh, |m| m.try_smooth_normals()), expected);
        assert_named(&failed_reservations(mesh, Mesh::try_compute_smooth_normals), expected);
    };
    named(&mirrored(), &["weld cells", "welded vertex ids", "normal sums", "normals"]);

    // A bent sheet and its reversed copy, whose sides come from how the faces connect. The faces
    // around the first weld are listed often enough to look up copies.
    let positions = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
    let mut bent = Mesh { positions: positions.repeat(2), ..Mesh::default() };
    bent.indices = [0, 1, 2, 0, 2, 3, 4, 6, 5, 4, 7, 6].repeat(5);
    named(
        &bent,
        &[
            "vertex sides",
            "welded normals",
            "normal sums",
            "weld offsets",
            "weld corners",
            "faces around a weld",
            "distinct faces",
            "edges around a weld",
            "normals",
        ],
    );
}

#[test]
fn a_skipped_tangent_split_that_runs_out_of_memory_leaves_the_mesh_unchanged() {
    let mesh = Mesh { positions: vec![Vec3::ZERO, Vec3::X], indices: vec![0, 0, 1], tangents: vec![Vec4::Y; 2], ..Mesh::default() };
    let names = failed_reservations(&mesh, |m| m.try_compute_tangents_split().inspect(|sources| assert!(sources.is_empty())));
    assert_named(&names, &["normal sums", "normals", "UVs", "tangents"]);
}

#[test]
fn normals_that_run_out_of_memory_leave_the_mesh_unchanged() {
    assert_eq!(failed_reservations(&mirrored(), Mesh::try_compute_normals), BTreeSet::from(["normal sums", "normals"]));
}

#[test]
fn edits_that_compute_tangents_return_their_out_of_memory_error() {
    let mut split_quad = quad();
    split_quad.diagonals = vec![0b100, 0b001];
    assert_named(&failed_reservations(&split_quad, Mesh::try_flat_normals), &["corner tangents", "tangents"]);

    let mut bare = quad();
    bare.normals.clear();
    bare.tangents.clear();
    bare.uvs.clear();
    assert_named(&failed_reservations(&split_quad, |m| m.append(&bare)), &["normal sums", "corner tangents"]);
    assert_named(&failed_reservations(&bare, |m| m.append(&split_quad)), &["normal sums", "corner tangents"]);

    let from_parts = |m: &mut Mesh| {
        let source = mirrored();
        *m = Mesh::from_parts(source.positions, None, source.uvs, source.indices, "m")?;
        Ok(())
    };
    assert_named(&failed_reservations(&Mesh::default(), from_parts), &["normal sums", "corner tangents"]);
}

#[test]
fn append_all_keeps_the_first_part_when_the_second_runs_out_of_memory_computing_tangents() {
    let original = quad();
    let first = quad();
    let second = Mesh { tangents: Vec::new(), ..quad() };
    let mut with_first = original.clone();
    with_first.append(&first).unwrap();

    let mut second_part_errors = BTreeSet::new();
    for reservations in 0.. {
        let mut mesh = original.clone();
        fail_reservation_after(Some(reservations));
        let result = mesh.append_all([&first, &second]);
        fail_reservation_after(None);
        match result {
            Err(GeomError::OutOfMemory(name)) => {
                assert!(mesh == original || mesh == with_first, "after {reservations} reservations: {name}");
                if mesh == with_first {
                    second_part_errors.insert(name);
                }
            }
            result => {
                result.unwrap();
                break;
            }
        }
    }
    assert_named(&second_part_errors, &["corner tangents"]);
}
