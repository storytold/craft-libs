//! One triangle at a welded vertex, and which side of the surface it lies on next to another.

use glam::{DVec3, Vec3};

use super::SAME_NORMAL_MIN_COSINE;

/// A triangle corner at a welded vertex.
pub(super) struct WeldedFace {
    /// Index into the mesh's index buffer.
    pub(super) source_corner: usize,
    /// The welded vertices of the triangle's next and previous corners.
    pub(super) neighbors: [u32; 2],
    /// Twice the triangle's area times its unit normal.
    pub(super) area: DVec3,
    /// The triangle's unit normal.
    pub(super) direction: Vec3,
    /// The first face of the weld with the same neighbors and direction, which carries the side
    /// of every copy.
    pub(super) representative: usize,
    /// Whether the face lies on the side opposite to the weld's first face; `None` until known.
    pub(super) opposite_side: Option<bool>,
}

impl WeldedFace {
    /// Whether `other` faces the opposite way from this face, or `None` when the two do not say:
    /// they share no edge, or both, and turn less than 120° from one another.
    pub(super) fn side_across_edge(&self, other: &Self, positions_at: &impl Fn(usize) -> [Vec3; 3]) -> Option<bool> {
        // The cosine of 120°.
        const OPPOSITE_SIDE_COSINE: f32 = -0.5;

        let cosine = self.direction.dot(other.direction);

        // Coplanar overlaps can use either winding along an edge when their triangulations differ.
        if directions_are_coplanar(self.direction, other.direction, cosine) {
            return Some(cosine < 0.0);
        }

        let [next, previous] = self.neighbors;
        let [other_next, other_previous] = other.neighbors;
        let shares_next_edge = next == other_previous;
        let shares_previous_edge = previous == other_next;

        // Opposite winding along one shared edge continues the sheet around a bend.
        if shares_next_edge != shares_previous_edge {
            if cosine > -SAME_NORMAL_MIN_COSINE {
                return Some(false);
            }

            // Rounded positions can make a flat card look like a nearly closed fold.
            let [corner, next, previous] = positions_at(self.source_corner);
            let [other_corner, other_next, other_previous] = positions_at(other.source_corner);
            let (edge, other_edge, third, other_third) =
                if shares_next_edge { (next, other_previous, previous, other_next) } else { (previous, other_next, next, other_previous) };

            // Welding can join nearby edges that do not lie on one line.
            return Some(corner == other_corner && edge == other_edge && plane_matches_within_position_precision([corner, edge, third, other_third]));
        }

        (cosine <= OPPOSITE_SIDE_COSINE).then_some(true)
    }
}

/// Whether two unit normals with this dot product describe one plane, on either side of it.
pub(super) fn directions_are_coplanar(anchor: Vec3, direction: Vec3, cosine: f32) -> bool {
    // The rounding of one plane's normal computed from different corners.
    const UNIT_DIRECTION_TOLERANCE: f32 = 8.0 * f32::EPSILON;

    let aligned = if cosine < 0.0 { -anchor } else { anchor };
    cosine.abs() >= SAME_NORMAL_MIN_COSINE && direction.abs_diff_eq(aligned, UNIT_DIRECTION_TOLERANCE)
}

/// Whether the four positions can lie in one plane, given how far each coordinate was rounded.
fn plane_matches_within_position_precision(positions: [Vec3; 4]) -> bool {
    let [a, b, c, d] = positions.map(|position| position.as_dvec3());
    let (ab, ac, ad) = (b - a, c - a, d - a);
    let plane = ab.cross(ac);
    let volume = plane.dot(ad).abs();

    // How much the volume changes per unit that each corner moves: the area vector of the
    // opposite face.
    let sensitivities = [(c - b).cross(d - b), ac.cross(ad), ad.cross(ab), plane];

    let volume_uncertainty = positions
        .into_iter()
        .zip(sensitivities)
        .map(|(position, sensitivity)| {
            let radius = DVec3::from_array(position.to_array().map(coordinate_rounding_radius));
            radius.dot(sensitivity.abs())
        })
        .sum::<f64>();

    volume <= volume_uncertainty
}

/// Half the distance from `coordinate` to the next `f32` away from zero, or to the one below it
/// at `f32::MAX`.
fn coordinate_rounding_radius(coordinate: f32) -> f64 {
    let magnitude = coordinate.abs();
    let next = magnitude.next_up();
    let spacing = if next.is_finite() { f64::from(next) - f64::from(magnitude) } else { f64::from(magnitude) - f64::from(magnitude.next_down()) };
    spacing / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rounding_radius_is_half_the_step_to_the_next_value() {
        assert_eq!(coordinate_rounding_radius(-1.0), f64::from(f32::EPSILON) / 2.0);
        // The step above `f32::MAX` is not finite, so the step below it counts: 2^104.
        assert_eq!(coordinate_rounding_radius(f32::MAX), 2.0f64.powi(103));
    }
}
