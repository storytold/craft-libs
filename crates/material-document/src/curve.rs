use serde::{Deserialize, Serialize};

use crate::CurvePoint;

/// Anchors closer than this cannot supply a stable tangent, so the segment between them is a straight line.
const MIN_SPAN: f32 = 1e-6;

/// A tone curve through sorted control points. Points without handles get tangents that keep each segment
/// monotone, so two such points make a straight line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    pub points: Vec<CurvePoint>,
}

impl Default for Curve {
    fn default() -> Self {
        Curve { points: vec![CurvePoint::new(0.0, 0.0), CurvePoint::new(1.0, 1.0)] }
    }
}

impl Curve {
    /// Points sorted by position (call after editing). Points at the same position keep their order.
    pub fn sort(&mut self) {
        // Adding 0.0 turns -0.0 into 0.0, which `total_cmp` puts after it
        self.points.sort_by(|a, b| (a.x + 0.0).total_cmp(&(b.x + 0.0)));
    }

    pub fn eval(&self, x: f32) -> f32 {
        self.eval_from(x, &mut 0)
    }

    /// Sample successive positions, reusing the last segment while positions increase.
    pub fn sampler(&self) -> impl FnMut(f32) -> f32 + '_ {
        let mut index = 0;
        let mut previous = f32::NEG_INFINITY;
        move |x| {
            if x < previous || previous.is_nan() {
                index = 0;
            }

            previous = x;
            self.eval_from(x, &mut index)
        }
    }

    fn eval_from(&self, x: f32, index: &mut usize) -> f32 {
        let Some(first) = self.points.first() else { return x };
        if x <= first.x {
            return first.y;
        }

        while let Some(next) = self.points.get(*index + 1) {
            if x <= next.x {
                break;
            }

            *index += 1;
        }

        let Some([start, control_left, control_right, end]) = self.segment(*index) else {
            return self.points.last().map_or(x, |point| point.y);
        };

        // An identity segment has y = x at every point, including between representable parameters
        if [start, control_left, control_right, end].iter().all(|point| point[0] == point[1]) {
            return x;
        }

        let width = end[0] - start[0];
        if width < MIN_SPAN && !self.has_authored_handle(*index) {
            // Every control point lies on the line, and rounding in the search below would exceed its width
            let t = (x - start[0]) / width;
            return start[1] * (1.0 - t) + end[1] * t;
        }

        let bezier = |axis: usize, t: f32| {
            let inverse = 1.0 - t;
            inverse.powi(3) * start[axis]
                + 3.0 * inverse.powi(2) * t * control_left[axis]
                + 3.0 * inverse * t * t * control_right[axis]
                + t.powi(3) * end[axis]
        };

        let (mut low, mut high) = (0.0, 1.0);

        // A binary32 significand has 24 bits
        for _ in 0..f32::MANTISSA_DIGITS {
            let middle = (low + high) * 0.5;
            if bezier(0, middle) < x {
                low = middle;
            } else {
                high = middle;
            }
        }

        bezier(1, (low + high) * 0.5)
    }

    pub fn segment(&self, index: usize) -> Option<[[f32; 2]; 4]> {
        let left = self.points.get(index)?;
        let right = self.points.get(index.checked_add(1)?)?;
        let span = right.x - left.x;
        let rises = if span < MIN_SPAN { [right.y - left.y; 2] } else { self.tangents(index, left, right, span).map(|slope| slope * span) };

        let left_handle = if left.right_broken { [left.x, left.y] } else { left.right.unwrap_or([left.x + span / 3.0, left.y + rises[0] / 3.0]) };
        let right_handle =
            if right.left_broken { [right.x, right.y] } else { right.left.unwrap_or([right.x - span / 3.0, right.y - rises[1] / 3.0]) };
        Some([[left.x, left.y], left_handle, right_handle, [right.x, right.y]])
    }

    fn has_authored_handle(&self, index: usize) -> bool {
        self.points.get(index).is_some_and(|left| !left.right_broken && left.right.is_some())
            || self.points.get(index + 1).is_some_and(|right| !right.left_broken && right.left.is_some())
    }

    /// The slopes at both ends of a segment at least [`MIN_SPAN`] wide, limited so that the segment stays monotone.
    fn tangents(&self, index: usize, left: &CurvePoint, right: &CurvePoint, span: f32) -> [f32; 2] {
        let slope = |index: usize| {
            let left = self.points.get(index.saturating_sub(1));
            let right = self.points.get((index + 1).min(self.points.len().saturating_sub(1)));
            match (left, right) {
                (Some(left), Some(right)) if (right.x - left.x).abs() > MIN_SPAN => (right.y - left.y) / (right.x - left.x),
                _ => 0.0,
            }
        };

        let secant = (right.y - left.y) / span;
        let mut slopes = [slope(index), slope(index + 1)];
        if secant == 0.0 {
            slopes = [0.0; 2];
        } else {
            for slope in &mut slopes {
                if *slope * secant < 0.0 {
                    *slope = 0.0;
                }
            }

            // Limit the normalized tangent pair to the monotone cubic's radius
            const MAX_RADIUS: f32 = 3.0;
            let length_squared = (slopes[0] / secant).powi(2) + (slopes[1] / secant).powi(2);
            if length_squared > MAX_RADIUS * MAX_RADIUS {
                slopes = slopes.map(|slope| slope * MAX_RADIUS / length_squared.sqrt());
            }
        }

        slopes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampling_keeps_the_first_matching_segment_and_rewinds() {
        let curve =
            Curve { points: vec![CurvePoint::new(0.0, 0.2), CurvePoint::new(0.5, 0.8), CurvePoint::new(0.5, 0.1), CurvePoint::new(1.0, 0.3)] };
        let mut sample = curve.sampler();

        for position in [-0.1, 0.25, 0.5, 0.75, 1.1, 0.5, 0.25, 0.75] {
            assert_eq!(sample(position), curve.eval(position));
        }
    }

    #[test]
    fn a_segment_between_nearly_coincident_points_is_a_straight_line() {
        let curve = Curve { points: vec![CurvePoint::new(0.0, 0.0), CurvePoint::new(1e-7, 1.0)] };
        let [start, left, right, end] = curve.segment(0).unwrap();
        assert!(start[0] < left[0] && left[0] < right[0] && right[0] < end[0], "{left:?} {right:?}");
        assert!((curve.eval(2.5e-8) - 0.25).abs() < 1e-5);
        assert_eq!(curve.eval(1e-7), 1.0);

        // Authored handles still shape the segment
        let mut curve = curve;
        curve.points[0].right = Some([0.0, 1.0]);
        curve.points[1].left = Some([1e-7, 1.0]);
        assert!((curve.eval(5e-8) - 0.875).abs() < 1e-3);

        // Neighboring f32 positions reach the second value exactly
        let next = 0.5f32.next_up();
        let curve = Curve { points: vec![CurvePoint::new(0.5, 0.2), CurvePoint::new(next, 0.9)] };
        assert_eq!(curve.eval(next), 0.9);

        let coincident = Curve { points: vec![CurvePoint::new(0.5, 0.0), CurvePoint::new(0.5, 1.0)] };
        assert!(coincident.segment(0).unwrap().iter().all(|point| point[0] == 0.5));
    }
}
