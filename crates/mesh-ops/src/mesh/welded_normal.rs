//! Smooth normals over welded positions, which keep the two sides of a double-sided surface apart.

use std::collections::{HashMap, HashSet};

use glam::{DVec3, Vec3};

use super::{
    area_direction, reserve_entry, try_filled, try_grow, try_push, try_with_capacity,
    welded_face::{WeldedFace, directions_are_coplanar},
};
use crate::{GeomError, Result};

/// What [`GeomError::OutOfMemory`] names when a list of the faces around a weld, or the set of
/// their directions, cannot be reserved.
const WELD_FACES: &str = "faces around a weld";
const FACE_DIRECTIONS: &str = "face directions";

/// Most distinct faces around one welded vertex whose sides are found by following shared edges.
/// The search can compare every pair of them. A vertex with more keeps the sides its faces get
/// from their direction alone.
const MAX_CONNECTED_FACES: usize = 2_048;

/// The faces around one welded vertex, summed per side of the surface.
#[derive(Clone, Default)]
struct WeldedNormal {
    anchor_direction: Vec3,
    sums: [DVec3; 2],
    has_tilted_face: bool,
    has_wide_angle: bool,
    has_opposing_face: bool,
}

impl WeldedNormal {
    fn accumulate_by_direction(&mut self, area: DVec3, direction: Vec3) -> usize {
        if self.anchor_direction == Vec3::ZERO {
            self.anchor_direction = direction;
        }

        let cosine = self.anchor_direction.dot(direction);
        let coplanar = directions_are_coplanar(self.anchor_direction, direction, cosine);
        let opposite = cosine < 0.0;

        // Faces within 45° of the anchor cannot oppose one another.
        self.has_wide_angle |= cosine < std::f32::consts::FRAC_1_SQRT_2;
        self.has_tilted_face |= !coplanar;
        self.has_opposing_face |= coplanar && opposite;

        let side = usize::from(opposite);
        self.sums[side] += area;
        side
    }

    /// Whether the sides depend on how the faces connect. Faces in one plane have two sides
    /// already.
    fn needs_connectivity(&self) -> bool {
        self.has_tilted_face && self.has_wide_angle
    }

    /// The sum of the faces on the sides a vertex uses, or `None` when it uses both.
    fn sum_for(&self, incident_sides: [bool; 2]) -> Option<DVec3> {
        if !self.has_opposing_face {
            return Some(self.sums[0] + self.sums[1]);
        }

        match incident_sides {
            [true, true] => None,
            [false, true] => Some(self.sums[1]),
            [_, false] => Some(self.sums[0]),
        }
    }
}

/// The working memory [`classify_sides`] uses again for every weld.
#[derive(Default)]
struct Scratch {
    /// (neighbor, representative face), sorted.
    edges: Vec<(u32, usize)>,
    pending: Vec<usize>,
    connected: Vec<usize>,
}

/// One normal per vertex: the area-weighted sum of the faces at its welded position that lie on
/// its side of the surface. A vertex whose own faces lie on both sides, or whose sum is zero,
/// gets the sum of its own faces, and +Y when that is zero too. `face_at` returns a triangle's
/// corners and area vector, or `None` when an index is out of range. The only error is memory
/// that cannot be reserved.
pub(super) fn smooth_welded_normals(
    positions: &[Vec3],
    welded_vertices: &[u32],
    welded_count: usize,
    triangles: &[[u32; 3]],
    face_at: impl Fn([u32; 3]) -> Option<([usize; 3], DVec3)>,
) -> Result<Vec<Vec3>> {
    let mut own_sums = try_filled(welded_vertices.len(), DVec3::ZERO, "normal sums")?;
    let mut incident_sides = try_filled(welded_vertices.len(), [false; 2], "vertex sides")?;
    let mut welded_normals = try_filled(welded_count, WeldedNormal::default(), "welded normals")?;

    for (indices, area) in triangles.iter().copied().filter_map(&face_at) {
        let Some(direction) = area_direction(area) else {
            continue;
        };

        let welds = indices.map(|index| welded_vertices[index]);
        let mut sides = [0; 3];
        for (corner, index) in indices.into_iter().enumerate() {
            let weld = welds[corner];
            let side = if let Some(first) = welds[..corner].iter().position(|&previous| previous == weld) {
                sides[first]
            } else {
                welded_normals[weld as usize].accumulate_by_direction(area, direction)
            };
            sides[corner] = side;
            incident_sides[index][side] = true;
            own_sums[index] += area;
        }
    }

    if welded_normals.iter().any(WeldedNormal::needs_connectivity) {
        resolve_connected_sides(positions, welded_vertices, triangles, &face_at, &mut welded_normals, &mut incident_sides)?;
    }

    let mut normals = try_with_capacity(welded_vertices.len(), "normals")?;
    normals.extend(welded_vertices.iter().zip(own_sums).zip(incident_sides).map(|((&weld, own_sum), sides)| {
        let welded_sum = welded_normals[weld as usize].sum_for(sides);
        welded_sum.and_then(area_direction).or_else(|| area_direction(own_sum)).unwrap_or(Vec3::Y)
    }));
    Ok(normals)
}

fn resolve_connected_sides(
    positions: &[Vec3],
    welded_vertices: &[u32],
    triangles: &[[u32; 3]],
    face_at: &impl Fn([u32; 3]) -> Option<([usize; 3], DVec3)>,
    welded_normals: &mut [WeldedNormal],
    incident_sides: &mut [[bool; 2]],
) -> Result<()> {
    // With this many faces or fewer, copies of a face are not looked up.
    const MAX_DIRECT_FACE_COUNT: usize = 16;

    let source_indices = triangles.as_flattened();

    // Only corners of triangles that `face_at` accepted are looked up here.
    let positions_at = |corner: usize| {
        let triangle = triangles[corner / 3];
        let first = corner % 3;
        [first, (first + 1) % 3, (first + 2) % 3].map(|index| positions[triangle[index] as usize])
    };
    let weld_at = |welded_normals: &[WeldedNormal], index: u32| {
        let weld = *welded_vertices.get(index as usize)? as usize;
        welded_normals[weld].needs_connectivity().then_some(weld)
    };

    let mut offsets = try_filled(welded_normals.len() + 1, 0, "weld offsets")?;
    for weld in source_indices.iter().filter_map(|&index| weld_at(welded_normals, index)) {
        offsets[weld] += 1;
    }

    // One range per weld to resolve, and the end of the last one.
    let mut corner_count = 0;
    for offset in &mut offsets {
        corner_count += *offset;
        *offset = corner_count;
    }

    // Filled backwards, so each range lists its corners in the mesh's order.
    let mut corners = try_filled(corner_count, 0, "weld corners")?;
    for (corner, &index) in source_indices.iter().enumerate().rev() {
        let Some(weld) = weld_at(welded_normals, index) else {
            continue;
        };

        offsets[weld] -= 1;
        corners[offsets[weld]] = corner;
        incident_sides[index as usize] = [false; 2];
    }

    let mut faces = Vec::new();
    let mut representatives = Vec::new();
    let mut representative_by_face = HashMap::new();
    let mut scratch = Scratch::default();

    for (welded_normal, range) in welded_normals.iter_mut().zip(offsets.windows(2)) {
        let group = &corners[range[0]..range[1]];
        if group.is_empty() {
            continue;
        }

        faces.clear();
        representatives.clear();
        representative_by_face.clear();
        let find_duplicates = group.len() > MAX_DIRECT_FACE_COUNT;

        for &corner in group {
            let Some((indices, area)) = face_at(triangles[corner / 3]) else {
                continue;
            };

            let Some(direction) = area_direction(area) else {
                continue;
            };

            let in_triangle = corner % 3;
            let neighbors = [indices[(in_triangle + 1) % 3], indices[(in_triangle + 2) % 3]].map(|index| welded_vertices[index]);

            let face_index = faces.len();
            let representative = if find_duplicates {
                let key = (neighbors, direction_bits(direction));
                reserve_entry(&mut representative_by_face, &key, "distinct faces")?;
                *representative_by_face.entry(key).or_insert(face_index)
            } else {
                face_index
            };

            if representative == face_index {
                try_push(&mut representatives, face_index, WELD_FACES)?;
            }

            let face = WeldedFace { source_corner: corner, neighbors, area, direction, representative, opposite_side: None };
            try_push(&mut faces, face, WELD_FACES)?;
        }

        welded_normal.has_opposing_face |= classify_sides(&mut faces, &representatives, &mut scratch, &positions_at)?;
        if !welded_normal.has_opposing_face {
            continue;
        }

        // Corners of the same triangle are consecutive in this weld's list.
        welded_normal.sums = [DVec3::ZERO; 2];
        let mut previous_triangle = None;
        for face in &faces {
            let side = usize::from(faces[face.representative].opposite_side == Some(true));
            let triangle = face.source_corner / 3;
            if previous_triangle != Some(triangle) {
                welded_normal.sums[side] += face.area;
                previous_triangle = Some(triangle);
            }
            incident_sides[source_indices[face.source_corner] as usize][side] = true;
        }
    }
    Ok(())
}

/// The components of a direction as bits, with a negative zero as zero.
fn direction_bits(direction: Vec3) -> [u32; 3] {
    direction.to_array().map(|component| if component == 0.0 { 0 } else { component.to_bits() })
}

/// Sets [`WeldedFace::opposite_side`] of every representative, and returns whether two of them
/// face opposite ways. With more than [`MAX_CONNECTED_FACES`] of them, only exactly opposite
/// directions count, such as those of a face and its reversed copy.
fn classify_sides(
    faces: &mut [WeldedFace],
    representatives: &[usize],
    scratch: &mut Scratch,
    positions_at: &impl Fn(usize) -> [Vec3; 3],
) -> Result<bool> {
    if representatives.len() > MAX_CONNECTED_FACES {
        let anchor = faces[0].direction;
        for &index in representatives {
            faces[index].opposite_side = Some(disconnected_side(anchor, faces[index].direction));
        }
        let mut directions: HashSet<[u32; 3]> = HashSet::new();
        #[cfg(test)]
        super::tests::reservation(FACE_DIRECTIONS)?;
        directions.try_reserve(representatives.len()).map_err(|_| GeomError::OutOfMemory(FACE_DIRECTIONS))?;
        directions.extend(representatives.iter().map(|&index| direction_bits(faces[index].direction)));
        return Ok(representatives.iter().any(|&index| directions.contains(&direction_bits(-faces[index].direction))));
    }

    scratch.edges.clear();
    try_grow(&mut scratch.edges, representatives.len() * 2, "edges around a weld")?;
    scratch.edges.extend(representatives.iter().flat_map(|&index| faces[index].neighbors.map(|neighbor| (neighbor, index))));
    scratch.edges.sort_unstable();

    let mut has_opposing_face = false;
    let mut remaining = representatives.len();
    for &seed in representatives {
        if faces[seed].opposite_side.is_some() {
            continue;
        }

        // Nothing connects this face to the ones before it, so its direction decides.
        faces[seed].opposite_side = Some(disconnected_side(faces[0].direction, faces[seed].direction));
        scratch.connected.clear();
        has_opposing_face |= propagate_edges(faces, scratch, seed, positions_at)?;

        // A face in the plane of any connected one belongs to its sheet without a shared edge.
        let mut cursor = 0;
        while scratch.connected.len() < remaining && cursor < scratch.connected.len() {
            let face = &faces[scratch.connected[cursor]];
            let (direction, side) = (face.direction, face.opposite_side == Some(true));
            cursor += 1;

            for &candidate in representatives {
                #[cfg(test)]
                tests::PLANE_CHECKS.with(|count| count.set(count.get() + 1));
                if faces[candidate].opposite_side.is_some() {
                    continue;
                }

                let candidate_direction = faces[candidate].direction;
                let cosine = direction.dot(candidate_direction);
                if !directions_are_coplanar(direction, candidate_direction, cosine) {
                    continue;
                }

                let opposite = cosine < 0.0;
                faces[candidate].opposite_side = Some(side ^ opposite);
                has_opposing_face |= opposite;
                has_opposing_face |= propagate_edges(faces, scratch, candidate, positions_at)?;
                if scratch.connected.len() == remaining {
                    break;
                }
            }
        }

        remaining -= scratch.connected.len();
    }

    Ok(has_opposing_face)
}

/// Carries the side of `seed` across shared edges to every face they reach, adds those faces to
/// `scratch.connected`, and returns whether an edge joins two faces that face opposite ways.
fn propagate_edges(faces: &mut [WeldedFace], scratch: &mut Scratch, seed: usize, positions_at: &impl Fn(usize) -> [Vec3; 3]) -> Result<bool> {
    let mut has_opposing_face = false;
    try_push(&mut scratch.pending, seed, WELD_FACES)?;

    while let Some(index) = scratch.pending.pop() {
        try_push(&mut scratch.connected, index, WELD_FACES)?;
        let side = faces[index].opposite_side == Some(true);
        for neighbor in faces[index].neighbors {
            let first_edge = scratch.edges.partition_point(|&(edge, _)| edge < neighbor);
            for &(_, adjacent) in scratch.edges[first_edge..].iter().take_while(|&&(edge, _)| edge == neighbor) {
                if index == adjacent {
                    continue;
                }

                let Some(opposite) = faces[index].side_across_edge(&faces[adjacent], positions_at) else {
                    continue;
                };

                has_opposing_face |= opposite;
                if faces[adjacent].opposite_side.is_none() {
                    faces[adjacent].opposite_side = Some(side ^ opposite);
                    try_push(&mut scratch.pending, adjacent, WELD_FACES)?;
                }
            }
        }
    }

    Ok(has_opposing_face)
}

/// The side of a face that no edge or plane connects to the anchor. For perpendicular directions
/// the signs of their largest components decide.
fn disconnected_side(anchor: Vec3, direction: Vec3) -> bool {
    let cosine = anchor.dot(direction);
    if cosine.abs() <= f32::EPSILON { dominant_component_is_negative(anchor) != dominant_component_is_negative(direction) } else { cosine < 0.0 }
}

fn dominant_component_is_negative(direction: Vec3) -> bool {
    let absolute = direction.abs();
    if absolute.x >= absolute.y && absolute.x >= absolute.z {
        direction.x < 0.0
    } else if absolute.y >= absolute.z {
        direction.y < 0.0
    } else {
        direction.z < 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mesh;
    use crate::mesh::tests::fail_reservation_after;

    thread_local! {
        /// Times [`classify_sides`] looked at a face while searching for one in the same plane.
        pub(super) static PLANE_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    #[test]
    fn a_triangle_counts_once_at_each_weld_in_both_passes() {
        let e = 2.0f32.powi(-24);
        let mut mesh =
            Mesh { positions: vec![Vec3::ZERO, e * Vec3::X, Vec3::Y, Vec3::Y + e * Vec3::Z], indices: vec![0, 1, 2, 0, 2, 3], ..Mesh::default() };
        let expected = (Vec3::X + Vec3::Z).normalize();
        let normals = mesh.smooth_normals();
        for normal in &normals {
            assert!(normal.abs_diff_eq(expected, 1e-6), "{normal}");
        }

        // A reversed copy adds a second side and triggers the connectivity pass.
        mesh.positions.extend([Vec3::ZERO, e * Vec3::X, Vec3::Y]);
        mesh.indices.extend([4, 6, 5]);
        let normals = mesh.smooth_normals();
        for normal in &normals[..4] {
            assert!(normal.abs_diff_eq(expected, 1e-6), "{normal}");
        }
        for normal in &normals[4..] {
            assert!(normal.abs_diff_eq(-Vec3::Z, 1e-6), "{normal}");
        }
    }

    /// `count` separate slivers around one point, each tilted by a different amount and followed
    /// by a copy with the opposite winding. Slivers share no edge with one another.
    fn slivers(count: usize) -> Mesh {
        let mut positions = Vec::new();
        for i in 0..count {
            let angle = i as f32 * std::f32::consts::TAU / count as f32;
            let across = Vec3::new(angle.cos(), angle.sin(), 0.0);
            let side = Vec3::new(-angle.sin(), angle.cos(), 1.0 + i as f32 / count as f32);
            positions.extend([Vec3::ZERO, across, across + side * 1e-3]);
            positions.extend([Vec3::ZERO, across + side * 1e-3, across]);
        }
        Mesh { indices: (0..positions.len() as u32).collect(), positions, ..Mesh::default() }
    }

    #[test]
    fn a_weld_with_too_many_distinct_faces_gets_its_sides_from_their_directions() {
        for (count, searched) in [(MAX_CONNECTED_FACES / 2, true), (MAX_CONNECTED_FACES, false)] {
            PLANE_CHECKS.with(|checks| checks.set(0));
            let normals = slivers(count).smooth_normals();
            assert_eq!(PLANE_CHECKS.with(|checks| checks.get()) > 0, searched, "{count} slivers");

            assert!(normals.iter().all(|normal| normal.is_normalized()), "every vertex has a unit normal");
            assert!((normals[3] + normals[0]).length() < 1e-5, "the reversed copy of the first sliver faces the other way: {:?}", normals[3]);
        }
    }

    #[test]
    fn a_weld_with_too_many_distinct_faces_reports_a_failed_reservation() {
        for (allowed, fails) in [(0, true), (1, false)] {
            let face = |source_corner| WeldedFace {
                source_corner,
                neighbors: [1, 2],
                area: DVec3::Z,
                direction: Vec3::Z,
                representative: source_corner,
                opposite_side: None,
            };
            let mut faces: Vec<_> = (0..=MAX_CONNECTED_FACES).map(face).collect();
            let representatives: Vec<usize> = (0..faces.len()).collect();
            fail_reservation_after(Some(allowed));
            let result = classify_sides(&mut faces, &representatives, &mut Scratch::default(), &|_| [Vec3::ZERO; 3]);
            fail_reservation_after(None);
            assert_eq!(matches!(result, Err(GeomError::OutOfMemory(FACE_DIRECTIONS))), fails);
            assert_eq!(matches!(result, Ok(false)), !fails);
        }
    }

    #[test]
    fn reversed_faces_keep_their_sides_when_the_first_of_many_faces_is_another() {
        // A small face toward +X comes before the slivers, and no face looks toward -X.
        let count = MAX_CONNECTED_FACES;
        let mut mesh = Mesh { positions: vec![Vec3::ZERO, Vec3::Y * 1e-4, Vec3::Z * 1e-4], ..Mesh::default() };
        mesh.positions.extend(slivers(count).positions);
        mesh.indices = (0..mesh.positions.len() as u32).collect();

        let normals = mesh.smooth_normals();

        for sliver in [count / 8, count / 4, count / 3] {
            let (front, back) = (normals[3 + sliver * 6], normals[3 + sliver * 6 + 3]);
            assert!((front + back).length() < 1e-3, "sliver {sliver}: {front} {back}");
        }
    }

    #[test]
    fn perpendicular_reversed_faces_keep_opposite_sides_above_the_limit() {
        let mut mesh = Mesh { positions: vec![Vec3::ZERO, Vec3::Y * 1e-4, Vec3::Z * 1e-4], ..Mesh::default() };
        mesh.positions.extend(slivers(MAX_CONNECTED_FACES).positions);
        mesh.indices = (0..mesh.positions.len() as u32).collect();
        PLANE_CHECKS.with(|checks| checks.set(0));

        let normals = mesh.smooth_normals();

        assert_eq!(PLANE_CHECKS.with(|checks| checks.get()), 0);
        assert!(normals[3].dot(normals[6]) < -0.99);
    }
}
