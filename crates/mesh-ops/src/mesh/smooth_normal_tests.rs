use super::tests::quad;
use super::*;

#[test]
fn try_compute_smooth_normals_replaces_normals_and_keeps_tangents() {
    let mut mesh = quad();
    mesh.normals.fill(-Vec3::Z);
    mesh.tangents.fill(Vec3::Y.extend(-1.0));
    let normals = mesh.smooth_normals();
    let tangents = mesh.tangents.clone();

    mesh.try_compute_smooth_normals().unwrap();

    assert_eq!(mesh.normals, normals);
    assert_eq!(mesh.tangents, tangents);
}

#[test]
fn smooth_normals_keep_opposite_faces_on_double_sided_geometry() {
    let corners = [Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y];
    let corner_uvs = [Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y];
    let front = [0, 1, 2, 0, 2, 3];

    // The reverse side can use either diagonal across the card.
    for back in [[4, 6, 5, 4, 7, 6], [4, 7, 5, 5, 7, 6]] {
        let indices = front.into_iter().chain(back).collect();
        let mut card = Mesh::from_parts(corners.repeat(2), None, corner_uvs.repeat(2), indices, "Card").unwrap();

        card.compute_smooth_normals();

        for normal in &card.normals[..4] {
            assert!((*normal - Vec3::Z).length() < 1e-5, "front side should face +Z: {normal:?}");
        }
        for normal in &card.normals[4..] {
            assert!((*normal + Vec3::Z).length() < 1e-5, "back side should face -Z: {normal:?}");
        }
    }
}

#[test]
fn smooth_normals_join_the_two_sides_of_a_seam() {
    // Two panels meet at a right angle along Y, each with its own vertices there.
    let positions = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ZERO, Vec3::Y, Vec3::Z];
    let mut mesh = Mesh { positions, indices: (0..6).collect(), ..Mesh::default() };
    let joined = (Vec3::X + Vec3::Z).normalize();

    let normals = mesh.smooth_normals();
    for corner in [0, 2, 3, 4] {
        assert!(normals[corner].abs_diff_eq(joined, 1e-5), "corner {corner}: {:?}", normals[corner]);
    }

    // Normals over the index buffer keep the panels apart.
    mesh.compute_normals();
    assert_eq!((mesh.normals[0], mesh.normals[3]), (Vec3::Z, Vec3::X));
}

#[test]
fn smooth_normals_leave_out_bad_triangles_and_give_unused_vertices_up() {
    let positions = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::splat(5.0)];
    let mut mesh = Mesh { positions, indices: vec![0, 1, 2, 0, 1, 9, 0, 1, 1], ..Mesh::default() };
    assert_eq!(mesh.smooth_normals(), [Vec3::Z, Vec3::Z, Vec3::Z, Vec3::Y]);

    // The same with a second vertex at the origin, which takes the path over welded positions.
    mesh.positions[3] = Vec3::ZERO;
    assert_eq!(mesh.smooth_normals(), [Vec3::Z; 4]);

    // A triangle with a non-finite corner does not reach its other corners.
    mesh.positions[3] = Vec3::splat(f32::NAN);
    mesh.indices.extend([0, 1, 3]);
    let normals = mesh.smooth_normals();
    assert_eq!(normals[..3], [Vec3::Z; 3]);
    assert!(normals[3].is_finite());
    assert_eq!(Mesh::default().smooth_normals(), Vec::<Vec3>::new());
}

#[test]
fn smooth_normals_preserve_thin_face_direction_with_or_without_welds() {
    // The cross product survives only when the products retain their low bits.
    let mut mesh = Mesh {
        positions: vec![Vec3::ZERO, Vec3::new(4096.0, 4097.0, 0.0), Vec3::new(8191.0, 8193.0, 0.0)],
        indices: vec![0, 1, 2],
        ..Mesh::default()
    };

    let unique_normals = mesh.smooth_normals();
    mesh.positions.push(Vec3::ZERO);
    let welded_normals = mesh.smooth_normals();

    for (&unique, &welded) in unique_normals.iter().zip(&welded_normals) {
        assert!(welded.dot(Vec3::Z) > 0.999, "welded normal: {welded:?}");
        assert!(unique.dot(welded) > 0.999, "unique normal {unique:?} should match {welded:?}");
    }
}

#[test]
fn smooth_normals_keep_a_thin_card_split_across_different_diagonals() {
    let u = Vec3::new(4096.0, 4097.0, 0.0);
    let v = Vec3::new(4095.0, 4096.0, 1.0);
    let mesh = Mesh { positions: [Vec3::ZERO, u, u + v, v].repeat(2), indices: vec![0, 1, 2, 0, 2, 3, 4, 7, 5, 5, 7, 6], ..Mesh::default() };
    let front = Vec3::new(u.y, -u.x, 1.0).normalize();

    let normals = mesh.smooth_normals();

    for (corner, &normal) in normals.iter().enumerate() {
        let expected = if corner < 4 { front } else { -front };
        assert!(normal.abs_diff_eq(expected, 1e-5), "corner {corner}: {normal:?}");
    }
}

#[test]
fn smooth_normals_keep_a_translated_card_split_across_different_diagonals() {
    let across = Vec3::new(1.0, 0.1, 0.1);
    let up = Vec3::new(0.1, 1.0, 0.1);
    let front = across.cross(up).normalize();
    let corners = [Vec3::ZERO, across, across + up, up].map(|corner| Vec3::splat(1000.0) + corner);
    let mut card = Mesh { positions: corners.repeat(2), indices: vec![0, 1, 2, 0, 2, 3, 4, 7, 5, 5, 7, 6], ..Mesh::default() };

    for _ in 0..4 {
        let normals = card.smooth_normals();

        for (corner, &normal) in normals.iter().enumerate() {
            let expected = if corner < 4 { front } else { -front };
            assert!(normal.dot(expected) > 0.999, "corner {corner}: {normal:?}");
        }

        card.indices.rotate_left(3);
    }
}

#[test]
fn smooth_normals_keep_a_resolvable_nearly_closed_fold_smooth() {
    let corners = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ZERO, Vec3::X, Vec3::Y + Vec3::Z / 128.0];

    // The gap remains representable even at the larger translation.
    for translation in [1000.0, 32768.0] {
        let positions = corners.map(|corner| Vec3::splat(translation) + corner).to_vec();
        let mut fold = Mesh { positions, indices: vec![0, 1, 2, 4, 3, 5], ..Mesh::default() };

        for _ in 0..2 {
            let normals = fold.smooth_normals();

            for corner in [0, 1, 3, 4] {
                assert!(normals[corner].dot(Vec3::Y) > 0.999, "translation {translation}, hinge corner {corner}: {:?}", normals[corner]);
            }

            fold.indices.rotate_left(3);
        }
    }
}

#[test]
fn smooth_normals_keep_card_sides_split_when_a_third_panel_comes_first() {
    let mut mesh = Mesh {
        positions: vec![
            Vec3::ZERO,
            Vec3::Y / 8.0,
            Vec3::Z / 2.0,
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Vec3::ZERO,
            Vec3::Y / 2.0,
            Vec3::X / 2.0,
            (Vec3::X + Vec3::Y) / 2.0,
        ],
        indices: vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 7, 5, 9, 8, 9, 4, 7, 9, 8],
        ..Mesh::default()
    };

    for _ in 0..3 {
        let normals = mesh.smooth_normals();

        assert!(normals[3].dot(Vec3::Z) > 0.99, "front corner: {:?}", normals[3]);
        assert!(normals[6].dot(-Vec3::Z) > 0.99, "back corner: {:?}", normals[6]);

        mesh.indices[..9].rotate_left(3);
    }
}

#[test]
fn smooth_normals_orient_a_disconnected_fold_using_both_panels() {
    let mut mesh = Mesh {
        positions: vec![
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Vec3::ZERO,
            Vec3::Y,
            -Vec3::Z,
            Vec3::ZERO,
            -Vec3::Z / 2.0,
            Vec3::Y / 2.0,
            Vec3::ZERO,
            Vec3::Y / 2.0,
            Vec3::X / 2.0,
        ],
        indices: (0..12).collect(),
        ..Mesh::default()
    };
    let front = (Vec3::Z - Vec3::X).normalize();

    for _ in 0..4 {
        let normals = mesh.smooth_normals();

        for corner in [0, 3] {
            assert!(normals[corner].abs_diff_eq(front, 1e-5), "front corner {corner}: {:?}", normals[corner]);
        }
        for corner in [6, 9] {
            assert!(normals[corner].abs_diff_eq(-front, 1e-5), "back corner {corner}: {:?}", normals[corner]);
        }

        mesh.indices.rotate_left(3);
    }
}

#[test]
fn smooth_normals_count_each_copy_of_a_welded_face() {
    let copies = 24;
    let panel = copies * 3;
    let back = panel + 3;
    let mut positions = [Vec3::ZERO, Vec3::X, Vec3::Y].repeat(copies);
    positions.extend([Vec3::ZERO, Vec3::Y, Vec3::Z, Vec3::ZERO, Vec3::Y, Vec3::X]);
    let mesh = Mesh { indices: (0..positions.len() as u32).collect(), positions, ..Mesh::default() };
    let front = (Vec3::Z * copies as f32 + Vec3::X).normalize();

    let normals = mesh.smooth_normals();

    for copy in 0..copies {
        for corner in [copy * 3, copy * 3 + 2] {
            assert!(normals[corner].abs_diff_eq(front, 1e-5), "copy corner {corner}: {:?}", normals[corner]);
        }
    }
    for corner in [panel, panel + 1] {
        assert!(normals[corner].abs_diff_eq(front, 1e-5), "panel corner {corner}: {:?}", normals[corner]);
    }
    for corner in [back, back + 1] {
        assert!(normals[corner].abs_diff_eq(-Vec3::Z, 1e-5), "back corner {corner}: {:?}", normals[corner]);
    }
}

#[test]
fn smooth_normals_separate_both_sides_of_a_bent_sheet_at_a_uv_seam() {
    let rotation = glam::Quat::from_rotation_y(2.0);
    let across = rotation * Vec3::X;
    let hinge = Vec3::Y;
    let up = rotation * Vec3::Z;
    let corners = [Vec3::ZERO, across, hinge, Vec3::ZERO, hinge, up];
    let mut sheet = Mesh { positions: corners.repeat(2), indices: vec![0, 1, 2, 3, 4, 5, 6, 8, 7, 9, 11, 10], ..Mesh::default() };

    for _ in 0..2 {
        let normals = sheet.smooth_normals();

        for (front, back) in [(0, 6), (3, 9), (2, 8), (4, 10)] {
            assert!(normals[front].dot(across) > 0.5 && normals[front].dot(up) > 0.5, "{normals:?}");
            assert!((normals[front] + normals[back]).length() < 1e-5, "{normals:?}");
        }

        // Visit the perpendicular pair before the original anchor.
        sheet.indices.rotate_left(3);
    }
}

#[test]
fn smooth_normals_do_not_change_when_incident_faces_split_an_index() {
    let mut mesh = Mesh {
        positions: vec![Vec3::ZERO, 3.0 * Vec3::X, Vec3::Y, Vec3::ZERO, Vec3::X + 2.0 * Vec3::Z, -Vec3::Y, -Vec3::X + 2.0 * Vec3::Z],
        indices: vec![0, 1, 2, 3, 4, 5, 3, 5, 6],
        ..Mesh::default()
    };

    let joined = mesh.smooth_normals();

    mesh.indices[6] = mesh.vertex_count() as u32;
    mesh.positions.push(Vec3::ZERO);
    let split = mesh.smooth_normals();

    assert!(joined[0].dot(joined[3]) > 0.999, "{joined:?}");
    for normal in [split[0], split[3], split[7]] {
        assert!(normal.dot(joined[3]) > 0.999, "{split:?}");
    }
}

#[test]
fn smooth_normals_use_incident_faces_when_an_index_is_shared_by_both_sides() {
    let mesh = Mesh {
        positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, -Vec3::X, 2.0 * Vec3::Y, Vec3::ZERO, Vec3::X, Vec3::Y],
        indices: vec![0, 1, 2, 0, 3, 4, 5, 6, 7],
        ..Mesh::default()
    };

    let normals = mesh.smooth_normals();

    assert!(normals[0].dot(-Vec3::Z) > 0.999, "the shared index follows its larger incident face");
    assert!(normals[5].dot(Vec3::Z) > 0.999, "the separate front index still follows its own side");
}

#[test]
fn smooth_normals_keep_a_single_sided_tip_smooth_across_seams() {
    let rim = [Vec3::X, Vec3::Y, -Vec3::X, -Vec3::Y];

    for height in [4.0, 4000.0] {
        let apex = height * Vec3::Z;
        let positions = (0..4).flat_map(|side| [apex, rim[side], rim[(side + 1) % 4]]).collect();
        let mesh = Mesh { positions, indices: (0..12).collect(), ..Mesh::default() };

        let normals = mesh.smooth_normals();

        for normal in normals.iter().step_by(3) {
            assert!(normal.dot(Vec3::Z) > 0.999, "split apex at height {height}: {normal:?}");
        }
    }
}

#[test]
fn smooth_normals_keep_nonadjacent_faces_on_the_same_side_of_a_tip() {
    let rim = [Vec3::X, Vec3::Y, -Vec3::X, -Vec3::Y];
    let apex = 4.0 * Vec3::Z;
    let positions = (0..4).flat_map(|side| [apex, rim[side], rim[(side + 1) % 4]]).collect();
    let mut mesh = Mesh { positions, indices: (0..12).collect(), ..Mesh::default() };
    let front = mesh.smooth_normals();

    mesh.positions.extend_from_within(..);
    mesh.indices.extend((12..24).step_by(3).flat_map(|corner| [corner, corner + 2, corner + 1]));
    let double_sided = mesh.smooth_normals();

    for (corner, expected) in front.iter().enumerate() {
        assert!(double_sided[corner].abs_diff_eq(*expected, 1e-5), "front corner {corner}: {double_sided:?}");
        assert!(double_sided[corner + front.len()].abs_diff_eq(-*expected, 1e-5), "back corner {corner}: {double_sided:?}");
    }
}

#[test]
fn smooth_normals_separate_a_reverse_panel_perpendicular_to_the_first_face() {
    let mut mesh = Mesh { positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ZERO, Vec3::Y, Vec3::Z], indices: (0..6).collect(), ..Mesh::default() };
    let fold = mesh.smooth_normals();

    for corner in [0, 2, 3, 4] {
        assert!(fold[corner].dot(Vec3::X) > 0.5 && fold[corner].dot(Vec3::Z) > 0.5, "ordinary fold: {fold:?}");
    }

    mesh.positions.extend([Vec3::ZERO, Vec3::Z, Vec3::Y]);
    mesh.indices.extend(6..9);

    for _ in 0..3 {
        let double_sided = mesh.smooth_normals();

        for (corner, expected) in fold.iter().enumerate() {
            assert!(double_sided[corner].abs_diff_eq(*expected, 1e-5), "front corner {corner}: {double_sided:?}");
        }
        for normal in &double_sided[6..] {
            assert!(normal.dot(-Vec3::X) > 0.999, "reverse panel: {double_sided:?}");
        }

        mesh.indices.rotate_left(3);
    }
}

#[test]
fn smooth_normals_preserve_face_contributions_at_different_scales() {
    let corners = [Vec3::ZERO, Vec3::X, Vec3::Y, -Vec3::X, -Vec3::Y];

    // The area at the smallest and largest scale does not fit in `f32`.
    for scale in [1e-30, 4e-12, 1e10, 1e30] {
        let mut mesh =
            Mesh { positions: corners.map(|vertex| vertex * scale).to_vec(), indices: vec![0, 1, 2, 0, 2, 3, 0, 3, 4, 0, 4, 1], ..Mesh::default() };
        assert!(mesh.smooth_normals().iter().all(|normal| normal.abs_diff_eq(Vec3::Z, 1e-5)), "scale {scale}");

        // A second vertex at the center takes the path over welded positions.
        mesh.indices[0] = 5;
        mesh.positions.push(Vec3::ZERO);
        let normals = mesh.smooth_normals();
        assert!(normals.iter().all(|normal| normal.abs_diff_eq(Vec3::Z, 1e-5)), "scale {scale}: {normals:?}");
    }
}
