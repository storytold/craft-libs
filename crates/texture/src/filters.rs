//! Normalized grayscale sampling and dependency-ordered filter passes shared by CPU and device callers.
use crate::{Image, ImageError, Kind, Limits};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Normalized channel storage for an intermediate or output.
pub enum Precision {
    /// Eight-bit normalized codes.
    U8,
    /// Sixteen-bit normalized codes.
    U16,
}
impl Precision {
    /// Largest code in this precision.
    pub fn maximum(self) -> u32 {
        match self {
            Self::U8 => 255,
            Self::U16 => 65535,
        }
    }
    /// Fixed-point conversion with ties toward the lower stored code.
    pub fn store(self, v: f32) -> f32 {
        let scale = match self {
            Self::U8 => 4096.0,
            Self::U16 => 1048576.0,
        };
        let max = f64::from(self.maximum());
        let fixed = (f64::from(v).clamp(0.0, 1.0) * scale).floor() / scale;
        ((fixed * max - 0.5).ceil() as u32) as f32 / self.maximum() as f32
    }
}

/// Four integer texels with eight-bit fixed-point filter weights. Each axis tiles independently.
pub fn sample_gray(image: &Image, uv: [f32; 2], repeat: [bool; 2]) -> Option<f32> {
    if !image.is_gray() || !image.integer_sampling() || !image.is_normalized() {
        return None;
    }
    Some(sample_normalized(image, uv, repeat))
}

fn sample_normalized(image: &Image, uv: [f32; 2], repeat: [bool; 2]) -> f32 {
    if !uv.iter().all(|v| v.is_finite()) {
        return 0.0;
    }
    let axis = |u: f32, n: u32, tile: bool| {
        let u = if tile { u.fract() } else { u.clamp(-1.0, 2.0) };
        let p = f64::from(u) * f64::from(n) - 0.5;
        (p.floor() as i64, ((p - p.floor()) * 256.0).round() as u32)
    };
    let (x, dx) = axis(uv[0], image.width(), repeat[0]);
    let (y, dy) = axis(uv[1], image.height(), repeat[1]);
    let diagonal = (dx * dy + 128) / 256;
    let weights = [256 - dx - (dy - diagonal), dx - diagonal, dy - diagonal, diagonal];
    let coords = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)];
    let sum: u32 =
        coords.into_iter().zip(weights).map(|((ix, iy), weight)| (image.get_axes(ix, iy, repeat)[0] * 65535.0).round() as u32 * weight).sum();
    ((sum + 128) / 256) as f32 / 65535.0
}

#[derive(Clone, Copy, Debug)]
/// A binary operation referencing earlier input or operation slots.
pub enum GrayFilter {
    Warp { source: usize, map: usize, uv_step: [f32; 2], repeat: [bool; 2], precision: Precision },
    Blend { foreground: usize, background: usize, opacity: f32, precision: Precision },
}
impl GrayFilter {
    /// Operand slots, preserving foreground and background order.
    pub fn inputs(self) -> [usize; 2] {
        match self {
            Self::Warp { source, map, .. } => [source, map],
            Self::Blend { foreground, background, .. } => [foreground, background],
        }
    }
    /// A warp writes one sample per map texel. A pointwise blend requires matching grids.
    pub fn output_extent(self, first: [u32; 2], second: [u32; 2]) -> Option<[u32; 2]> {
        match self {
            Self::Warp { .. } => Some(second),
            Self::Blend { .. } => (first == second).then_some(first),
        }
    }
    /// Storage precision after this operation.
    pub fn precision(self) -> Precision {
        match self {
            Self::Warp { precision, .. } | Self::Blend { precision, .. } => precision,
        }
    }
    fn valid(self) -> bool {
        match self {
            Self::Warp { uv_step, .. } => uv_step.iter().all(|v| v.is_finite()),
            Self::Blend { opacity, .. } => (0.0..=1.0).contains(&opacity),
        }
    }
}

#[derive(Clone, Copy, Debug)]
/// A scheduled operation and the physical buffer indices it uses.
pub struct Pass {
    /// The original operation and its numerical parameters.
    pub filter: GrayFilter,
    /// Input and scratch buffer indices in the physical plan.
    pub sources: [usize; 2],
    /// The scratch plane to write, distinct from both source planes.
    pub destination: usize,
}

#[derive(Debug)]
/// Dependency-ordered passes with bounded live scratch storage.
pub struct FilterPlan {
    inputs: usize,
    planes: usize,
    output: usize,
    passes: Vec<Pass>,
}

impl FilterPlan {
    /// Slots begin with the input images followed by one slot per operation. Build an iterative
    /// postorder over the requested output, consuming the deeper sibling first. In-place writes
    /// never alias either input of the same dispatch.
    pub fn new(input_count: usize, filters: &[GrayFilter], output: usize) -> Option<Self> {
        let count = input_count.checked_add(filters.len())?;
        if output >= count || output < input_count {
            return None;
        }
        // Size every input-indexed allocation before initializing planes. Oversized public plans decline.
        fn reserved<T>(len: usize) -> Option<Vec<T>> {
            let mut values = Vec::new();
            values.try_reserve_exact(len).ok()?;
            Some(values)
        }
        let mut depth = reserved(count)?;
        depth.resize(count, 0usize);
        for (i, &filter) in filters.iter().enumerate() {
            let [a, b] = filter.inputs();
            let dest = input_count + i;
            if a >= dest || b >= dest || !filter.valid() {
                return None;
            }
            depth[dest] = 1 + depth[a].max(depth[b]);
        }
        let mut order = reserved(filters.len())?;
        let mut seen = reserved(count)?;
        seen.resize(count, false);
        let mut stack = reserved(filters.len().checked_mul(2)?.checked_add(1)?)?;
        stack.push((output, false));
        let mut reads = reserved(count)?;
        reads.resize(count, 0usize);
        while let Some((id, expanded)) = stack.pop() {
            if id < input_count {
                continue;
            }
            if expanded {
                order.push(id);
                continue;
            }
            if std::mem::replace(&mut seen[id], true) {
                continue;
            }
            let [a, b] = filters[id - input_count].inputs();
            reads[a] += 1;
            reads[b] += 1;
            stack.push((id, true));
            let [deep, other] = if depth[a] >= depth[b] { [a, b] } else { [b, a] };
            stack.push((other, false));
            stack.push((deep, false));
        }
        let mut physical = reserved(count)?;
        physical.extend(0..count);
        let mut next = input_count;
        let mut free = reserved(order.len())?;
        let mut passes = reserved(order.len())?;
        for id in order {
            let filter = filters[id - input_count];
            let args = filter.inputs();
            let destination = free.pop().unwrap_or_else(|| {
                let slot = next;
                next += 1;
                slot
            });
            physical[id] = destination;
            passes.push(Pass { filter, sources: args.map(|n| physical[n]), destination });
            for n in args {
                reads[n] -= 1;
                if n >= input_count && reads[n] == 0 {
                    free.push(physical[n]);
                }
            }
        }
        Some(Self { inputs: input_count, planes: next - input_count, output: physical[output], passes })
    }
    /// Number of external input planes required by the plan.
    pub fn inputs(&self) -> usize {
        self.inputs
    }
    /// Peak number of writable planes in the schedule.
    pub fn working_planes(&self) -> usize {
        self.planes
    }
    /// Physical plane containing the requested result after the last pass.
    pub fn output(&self) -> usize {
        self.output
    }
    /// The ordered operations to dispatch.
    pub fn passes(&self) -> &[Pass] {
        &self.passes
    }

    /// Run the same schedule on the CPU, or decline an incompatible input layout.
    pub fn evaluate(&self, inputs: &[&Image], limits: &Limits) -> Result<Option<Image>, ImageError> {
        self.evaluate_cancellable(inputs, limits, &|| false)
    }

    /// Stop between passes and within each output plane when the caller supersedes this cook.
    pub fn evaluate_cancellable(
        &self,
        inputs: &[&Image],
        limits: &Limits,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Image>, ImageError> {
        if cancelled()
            || inputs.len() != self.inputs
            || inputs.iter().any(|im| !im.is_gray() || !im.integer_sampling() || !im.normalized_while(cancelled))
        {
            return Ok(None);
        }
        let mut planes: Vec<Option<Image>> = inputs.iter().map(|im| Some((**im).clone())).collect();
        planes.resize(self.inputs + self.planes, None);
        for pass in &self.passes {
            let [a, b] = pass.sources;
            let (Some(a), Some(b)) = (&planes[a], &planes[b]) else { return Ok(None) };
            let Some([w, h]) = pass.filter.output_extent([a.width(), a.height()], [b.width(), b.height()]) else { return Ok(None) };
            let Some(im) = render_plane(w, h, Kind::Gray, limits, cancelled, |x, y| {
                let at = |im: &Image| im.get(i64::from(x), i64::from(y), false)[0];
                let value = match pass.filter {
                    GrayFilter::Warp { uv_step, repeat, .. } => {
                        let uv = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
                        let amount = at(b);
                        sample_normalized(a, [uv_step[0].mul_add(amount, uv[0]), uv_step[1].mul_add(amount, uv[1])], repeat)
                    }
                    GrayFilter::Blend { opacity, .. } => at(b).mul_add(1.0 - opacity, at(a) * opacity),
                };
                [pass.filter.precision().store(value); 4]
            })?
            else {
                return Ok(None);
            };
            planes[pass.destination] = Some(im);
        }
        Ok(planes[self.output].take())
    }
}

/// Generate whole rows in parallel when enabled, checking cancellation within wide rows too.
fn render_plane(
    w: u32,
    h: u32,
    kind: Kind,
    limits: &Limits,
    cancelled: &(dyn Fn() -> bool + Sync),
    pixel: impl Fn(u32, u32) -> [f32; 4] + Sync,
) -> Result<Option<Image>, ImageError> {
    if cancelled() {
        return Ok(None);
    }
    let len = limits.check(w, h, kind)?;
    let channels = kind.channels();
    let stride = w as usize * channels;
    let mut data = Vec::new();
    data.try_reserve_exact(len).map_err(|_| ImageError::OutOfMemory(w, h))?;
    data.resize(len, 0.0);
    let row = |(y, output): (usize, &mut [f32])| {
        for (block, span) in output.chunks_mut(1024 * channels).enumerate() {
            if cancelled() {
                return Err(());
            }
            for (x, dst) in span.chunks_exact_mut(channels).enumerate() {
                dst.copy_from_slice(&pixel((1024 * block + x) as u32, y as u32)[..channels]);
            }
        }
        Ok(())
    };
    #[cfg(feature = "parallel")]
    let completed = {
        use rayon::prelude::*;
        data.par_chunks_mut(stride).enumerate().try_for_each(row)
    };
    #[cfg(not(feature = "parallel"))]
    let completed = data.chunks_mut(stride).enumerate().try_for_each(row);
    if completed.is_err() || cancelled() {
        return Ok(None);
    }
    Ok(Some(Image::from_data(w, h, kind, data, limits)?.with_integer_sampling(true)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_warp_samples_the_source_at_map_centers_while_a_blend_needs_matching_grids() {
        let limits = Limits::default();
        let source = Image::from_unorm8(3, 2, Kind::Gray, vec![0, 40, 142, 240, 3, 77], &limits).unwrap();
        let map = Image::from_unorm8(2, 3, Kind::Gray, vec![0, 45, 87, 128, 201, 255], &limits).unwrap();
        let repeat = [true, false];
        let warp = GrayFilter::Warp { source: 0, map: 1, uv_step: [0.5, -0.25], repeat, precision: Precision::U16 };
        let inputs = [&source, &map];
        let image = FilterPlan::new(2, &[warp], 2).unwrap().evaluate(&inputs, &limits).unwrap().unwrap();
        assert_eq!((image.width(), image.height()), (map.width(), map.height()));
        for y in 0..map.height() {
            for x in 0..map.width() {
                let amount = map.get(x.into(), y.into(), false)[0];
                let uv = [(x as f32 + 0.5) / map.width() as f32 + 0.5 * amount, (y as f32 + 0.5) / map.height() as f32 - 0.25 * amount];
                assert_eq!(image.get(x.into(), y.into(), false)[0], Precision::U16.store(sample_gray(&source, uv, repeat).unwrap()));
            }
        }
        let blend = GrayFilter::Blend { foreground: 2, background: 0, opacity: 0.5, precision: Precision::U8 };
        assert!(FilterPlan::new(2, &[warp, blend], 3).unwrap().evaluate(&inputs, &limits).unwrap().is_none());
    }

    #[test]
    fn oversized_plans_decline_and_extreme_slopes_retain_direction() {
        let op = GrayFilter::Blend { foreground: 0, background: 0, opacity: 0.5, precision: Precision::U16 };
        assert!(FilterPlan::new(usize::MAX - 1, &[op], usize::MAX - 1).is_none());
        let normal = NormalOutput { strength: f32::MAX, repeat: [false; 2], green_down: false, height_in_alpha: false, precision: Precision::U16 };
        let slope = normal.stored(1.0, 0.0, 0.0);
        assert!(slope[0] < 0.2 && slope[1] > 0.8 && slope[2] < 0.51);
    }

    #[test]
    fn interleaving_four_samples_limits_live_planes_and_preserves_operand_order() {
        let warp = GrayFilter::Warp { source: 0, map: 1, uv_step: [0.0; 2], repeat: [true, false], precision: Precision::U16 };
        let mut filters = vec![warp; 4];
        let mut bg = 1;
        for fg in 2..6 {
            filters.push(GrayFilter::Blend { foreground: fg, background: bg, opacity: 0.25, precision: Precision::U8 });
            bg = filters.len() + 1;
        }
        let plan = FilterPlan::new(2, &filters, bg).unwrap();
        assert!(plan.working_planes() < 4);
        let (a, b) = (
            Image::from_unorm16(2, 1, Kind::Gray, vec![65535, 0], &Limits::default()).unwrap(),
            Image::from_unorm8(2, 1, Kind::Gray, vec![0, 255], &Limits::default()).unwrap(),
        );
        let im = plan.evaluate(&[&a, &b], &Limits::default()).unwrap().unwrap();
        let mut expected = 0.0f32;
        for _ in 0..4 {
            expected = Precision::U8.store(expected.mul_add(0.75, 0.25));
        }
        assert_eq!(im.get(0, 0, false)[0], expected);
        assert_eq!(sample_gray(&a, [-0.25, 0.5], [true, false]), Some(0.0));
        assert_eq!(sample_gray(&a, [-0.25, 0.5], [false, false]), Some(1.0));
    }
}

/// A terminal tangent-space normal from the backward height differences at each pixel.
/// Strength is in texel units. Applications choose any resolution scaling before dispatch.
#[derive(Clone, Copy, Debug)]
pub struct NormalOutput {
    /// Scale applied to the signed horizontal and vertical differences.
    pub strength: f32,
    /// Wrap independently at the horizontal and vertical edges.
    pub repeat: [bool; 2],
    /// Negate the green component before encoding.
    pub green_down: bool,
    /// Preserve input height in alpha. Otherwise the output is opaque.
    pub height_in_alpha: bool,
    /// Normalized precision of the final color plane.
    pub precision: Precision,
}
impl NormalOutput {
    /// CPU reference for an optional terminal normal pass.
    pub fn evaluate(self, height: &Image, limits: &Limits) -> Result<Option<Image>, ImageError> {
        self.evaluate_cancellable(height, limits, &|| false)
    }

    /// Compute the terminal normal with the same cancellation points as the gray passes.
    pub fn evaluate_cancellable(self, height: &Image, limits: &Limits, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<Option<Image>, ImageError> {
        if !self.strength.is_finite() || !height.is_gray() {
            return Ok(None);
        }
        render_plane(height.width(), height.height(), Kind::Color, limits, cancelled, |x, y| {
            let (x, y) = (i64::from(x), i64::from(y));
            let h = height.get(x, y, false)[0];
            self.stored(h, height.get_axes(x - 1, y, self.repeat)[0], height.get_axes(x, y - 1, self.repeat)[0])
        })
    }
    /// Encode a normal from the center, left and upper height samples with the host's exact rounding.
    pub fn stored(self, h: f32, left: f32, above: f32) -> [f32; 4] {
        let nx = -(h - left) * self.strength;
        let ny = (h - above) * self.strength;
        let len = (nx * nx + ny * ny + 1.0).sqrt();
        if !len.is_finite() {
            let x = (f64::from(left) - f64::from(h)) * f64::from(self.strength);
            let y = (f64::from(h) - f64::from(above)) * f64::from(self.strength);
            let length = x.hypot(y).hypot(1.0);
            let y = if self.green_down { -y } else { y };
            return [
                (x / length * 0.5 + 0.5) as f32,
                (y / length * 0.5 + 0.5) as f32,
                (0.5 / length + 0.5) as f32,
                if self.height_in_alpha { h } else { 1.0 },
            ]
            .map(|v| self.precision.store(v));
        }
        let ny = if self.green_down { -ny } else { ny };
        [nx / len * 0.5 + 0.5, ny / len * 0.5 + 0.5, 1.0 / len * 0.5 + 0.5, if self.height_in_alpha { h } else { 1.0 }]
            .map(|v| self.precision.store(v))
    }
}
