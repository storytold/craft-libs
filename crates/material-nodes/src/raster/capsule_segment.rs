// Coincident endpoints still need a finite projection on both CPU and GPU
pub(super) const MIN_LENGTH_SQUARED_PX: f32 = 1e-12;

#[cfg(test)]
thread_local! {
    /// How many times this thread measured a stroke at a point
    pub(super) static MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CapsuleSegment {
    pub start: [f32; 2],
    pub end: [f32; 2],
    pub weight: f32,
}

impl CapsuleSegment {
    /// The weight of the stroke at the center of pixel `(x, y)`, which falls to zero over one pixel around `radius`
    pub(super) fn coverage(&self, radius: f32, x: u32, y: u32) -> f32 {
        let distance = self.distance([x, y].map(|pixel| f64::from(pixel) + 0.5));
        (radius - distance as f32 + 0.5).clamp(0.0, 1.0) * self.weight
    }

    /// The distance from `point` to the center line. An `f32` would lose whole pixels along an enlarged stroke.
    pub(super) fn distance(&self, point: [f64; 2]) -> f64 {
        #[cfg(test)]
        MEASURED.set(MEASURED.get() + 1);

        let ([x0, y0], [x1, y1]) = (self.start.map(f64::from), self.end.map(f64::from));
        let (px, py) = (point[0] - x0, point[1] - y0);
        let (dx, dy) = (x1 - x0, y1 - y0);
        let t = ((px * dx + py * dy) / (dx * dx + dy * dy).max(f64::from(MIN_LENGTH_SQUARED_PX))).clamp(0.0, 1.0);
        (px - dx * t).hypot(py - dy * t)
    }
}
