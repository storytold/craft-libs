use super::{Footprint, Triangle, aligned_sum, gradient_product, gradient_significand_product, leading_power, plane_origin};
use crate::function::{pixel_divide, truncate_float};

pub(super) struct Plane {
    base: f64,
    step: [f64; 2],
    pair_offset: [[f64; 2]; 2],
    quantum: f64,
    inverse_quantum: f64,
}

impl Plane {
    /// Conservative horizontal extent of |sample| <= 1 over a strip of rows.
    pub(super) fn clip_strip(&self, origin: [f64; 2], [left, right]: [u32; 2], [top, bottom]: [u32; 2]) -> [u32; 2] {
        let [dx, dy] = self.step;
        if dx == 0.0 {
            return [left, right];
        }

        // Bound both interpolation lanes and the truncation toward zero in sample()
        let [a, b] = [top, bottom - 1].map(|y| (f64::from(y) + 0.5 - origin[1]) * dy);
        let lanes = self.pair_offset.iter().map(|[even, odd]| even.abs().max(odd.abs())).sum::<f64>();
        let limit = f64::from(1.0_f32.next_up()) + self.quantum + lanes;

        // Include roundoff in the plane evaluation and the inverse projection, even after cancellation
        let scale = self.base.abs() + a.abs().max(b.abs()) + (origin[0].abs() + f64::from(right)) * dx.abs() + limit;
        let limit = limit + 16.0 * f64::EPSILON * scale;
        let x = |v: f64| origin[0] - 0.5 + (v - self.base) / dx;
        let low = x(-limit - a.max(b));
        let high = x(limit - a.min(b));
        if !low.is_finite() || !high.is_finite() {
            return [left, right];
        }

        let start = (low.min(high).ceil() as u32).clamp(left, right);
        let end = ((low.max(high).floor() + 1.0) as u32).clamp(start, right);
        [start, end]
    }

    pub(super) fn gpu_fixed(&self, origin: [f64; 2], size: [u32; 2]) -> Option<[u32; 16]> {
        let base = self.base + (0.5 - origin[0]) * self.step[0] + (0.5 - origin[1]) * self.step[1];
        super::fixed_terms(base, self.step, self.pair_offset, self.quantum, false, size, None).or_else(|| {
            // A near-axis rotation can put the smaller slope below the guard bits of the larger one
            // Keep the triangle origin separate so the shader rounds each sum in the CPU order
            let extent = std::array::from_fn(|axis| {
                let edge = origin[axis].max((f64::from(size[axis]) - origin[axis]).abs());
                (2.0 * edge + 1.0) as u32
            });
            super::fixed_terms(self.base, self.step.map(|step| step * 0.5), self.pair_offset, self.quantum, false, extent, Some(origin))
        })
    }

    pub(super) fn gpu_terms(&self, origin: [f64; 2]) -> [f32; 12] {
        let base = self.base;
        let high = base as f32;
        [
            high,
            (base - f64::from(high)) as f32,
            self.step[0] as f32,
            self.step[1] as f32,
            self.pair_offset[0][0] as f32,
            self.pair_offset[0][1] as f32,
            self.pair_offset[1][0] as f32,
            self.pair_offset[1][1] as f32,
            self.quantum as f32,
            self.inverse_quantum as f32,
            origin[0] as f32,
            origin[1] as f32,
        ]
    }

    pub(super) fn affine(&self, [x, y]: [u32; 2], origin: [f64; 2]) -> [f32; 3] {
        let dx = f64::from(x) + 0.5 - origin[0];
        let dy = f64::from(y) + 0.5 - origin[1];
        [self.step[0] as f32, self.step[1] as f32, (self.base + dx * self.step[0] + dy * self.step[1]) as f32]
    }

    pub(super) fn y_term(&self, y: u32, dy: f64) -> f64 {
        dy * self.step[1] + self.pair_offset[1][(y & 1) as usize]
    }

    pub(super) fn sample(&self, x: u32, dx: f64, y_term: f64) -> f32 {
        let value = self.base + dx * self.step[0] + self.pair_offset[0][(x & 1) as usize] + y_term;
        let fixed = (value * self.inverse_quantum).floor();
        truncate_float((if fixed < 0.0 { fixed + 1.0 } else { fixed }) * self.quantum)
    }
}

pub(super) fn planes(triangle: &Triangle, frame: &Footprint, size: [f32; 2], [[left, right], [top, bottom]]: [[f32; 2]; 2]) -> Option<[Plane; 2]> {
    let scale = size.map(|s| pixel_divide(2.0, s));
    let vertices = [[left, top], [right, top], [left, bottom]]
        .map(|[x, y]| [y.mul_add(frame.sine, x * frame.cosine) * scale[0], y.mul_add(frame.cosine, -x * frame.sine) * scale[1]]);
    if vertices.iter().flatten().any(|v| !v.is_finite()) {
        return None;
    }
    let anchor = triangle.far_axis.map_or(0, |axis| axis + 1);
    let square = triangle.far[0] - triangle.near[0] == triangle.far[1] - triangle.near[1];
    let planes: [Plane; 2] = std::array::from_fn(|component| {
        let gradient: [f32; 2] = std::array::from_fn(|axis| {
            let start = vertices[0][component];
            let end = vertices[axis + 1][component];
            let basis = triangle.basis[axis];
            if square && anchor != 0 && anchor != axis + 1 {
                // Across the far edge of a square, the two slope terms share the
                // opposite vertex. Align their wide products before subtracting.
                let vertex = vertices[anchor][component];
                let (first, first_scale) = wide_slope(basis, half_span(end, vertex));
                let (second, second_scale) = wide_slope(basis, half_span(start, vertex));
                return truncate_float(aligned_sum([first, -second], first_scale.max(second_scale), 2));
            }
            let span = half_span(end, start);
            let exponents = (span.abs().to_bits() >> 23) + (basis.to_bits() >> 23);
            // The partial-product path assumes a normal, finite result at the stored exponent.
            if !span.is_normal() || !(128..=380).contains(&exponents) {
                return truncate_float(f64::from(basis) * f64::from(span));
            }
            gradient_product(basis, span.abs()).copysign(span)
        });
        let units = gradient.map(|v| f64::from(v.abs().next_up()) - f64::from(v.abs()));
        let base = plane_origin(vertices[anchor][component], triangle.offset, gradient, units);
        let step = gradient.map(f64::from);
        let unit = units[0].max(units[1]);
        // The two samples of a pair share the value at their midpoint. Its signed
        // half-step discards gradient bits below a quarter of the larger gradient's ULP.
        let quarter = unit * 0.25;
        let pair_offset = step.map(|v| {
            let half_remainder = (v - (v / quarter).trunc() * quarter) * 0.5;
            [half_remainder, -half_remainder]
        });
        let quantum = unit / 64.0;
        let inverse_quantum = quantum.recip();
        // A narrow stamp can have a tiny origin between steep steps. Discard its
        // sub-quantum bits before adding either step, including for negative origins.
        let base = (f64::from(base) * inverse_quantum).trunc() * quantum;
        Plane { base, step, pair_offset, quantum, inverse_quantum }
    });
    planes.iter().all(|p| p.quantum.is_finite()).then_some(planes)
}

fn half_span(end: f32, start: f32) -> f32 {
    let (end, start) = (f64::from(end), f64::from(start));
    truncate_float(aligned_sum([end, -start], leading_power(start.abs().max(end.abs())), 1) * 0.5)
}

fn wide_slope(basis: f32, span: f32) -> (f64, f64) {
    let scale = leading_power(f64::from(basis)) * leading_power(f64::from(span));
    if !span.is_normal() || !basis.is_normal() {
        return (f64::from(span) * f64::from(basis), scale);
    }
    let product = gradient_significand_product(basis, span.abs()) as f64;
    let slope = product * (scale / (1_u64 << 46) as f64);
    (slope.copysign(f64::from(span)), scale)
}
