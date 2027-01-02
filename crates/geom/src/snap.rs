//! Snapping math shared by tools and smart guides.

use kurbo::Point;

/// Snap a value to a grid with the given spacing and origin.
/// Non-finite or non-positive spacing leaves the value unchanged.
pub fn snap_to_grid(v: f64, spacing: f64, origin: f64) -> f64 {
    if !spacing.is_finite() || spacing <= 0.0 {
        return v;
    }
    ((v - origin) / spacing).round() * spacing + origin
}

pub fn snap_point_to_grid(p: Point, spacing: f64) -> Point {
    Point::new(snap_to_grid(p.x, spacing, 0.0), snap_to_grid(p.y, spacing, 0.0))
}

/// A candidate alignment line for smart guides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Axis {
    X,
    Y,
}

/// Find the closest target within `tol` to `v`. Returns (target, delta).
pub fn closest(v: f64, targets: impl IntoIterator<Item = f64>, tol: f64) -> Option<(f64, f64)> {
    targets.into_iter().map(|t| (t, t - v)).filter(|(_, d)| d.abs() <= tol).min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid() {
        assert_eq!(snap_to_grid(13.0, 10.0, 0.0), 10.0);
        assert_eq!(snap_to_grid(16.0, 10.0, 0.0), 20.0);
        assert_eq!(snap_to_grid(16.0, 10.0, 3.0), 13.0);
        assert_eq!(snap_point_to_grid(Point::new(16.0, -13.0), 10.0), Point::new(20.0, -10.0));
    }

    #[test]
    fn invalid_grid_spacing_leaves_coordinates_unchanged() {
        let point = Point::new(16.0, -13.0);
        for spacing in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -0.0, -10.0] {
            assert_eq!(snap_to_grid(point.x, spacing, 3.0), point.x, "spacing: {spacing}");
            assert_eq!(snap_point_to_grid(point, spacing), point, "spacing: {spacing}");
        }
    }

    #[test]
    fn closest_target() {
        assert_eq!(closest(10.0, [0.0, 11.0, 9.5], 2.0), Some((9.5, -0.5)));
        assert_eq!(closest(10.0, [0.0, 20.0], 2.0), None);
    }
}
