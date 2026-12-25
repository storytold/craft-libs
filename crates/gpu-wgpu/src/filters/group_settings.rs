use super::{bits, native_samples, packed_bytes};
use craft_texture::{
    Image, Kind, Limits,
    filters::{FilterPlan, GrayFilter, NormalOutput},
};

type Uniform = [u32; 10];
// Round the uniform binding up to a 16-byte boundary for native shader layouts.
pub(super) const UNIFORM_BYTES: u64 = (size_of::<Uniform>() as u64).next_multiple_of(16);

pub(super) struct GroupSettings {
    pub settings: Vec<u8>,
    pub stride: u64,
    pub sizes: Vec<u64>,
    pub grids: Vec<[u32; 2]>,
}

impl GroupSettings {
    pub fn new(plan: &FilterPlan, inputs: &[&Image], normal: Option<NormalOutput>, limits: &Limits, l: &wgpu::Limits, budget: u64) -> Option<Self> {
        if inputs.len() != plan.inputs() {
            return None;
        }
        let mut sizes = vec![0; plan.working_planes()];
        let mut planes: Vec<_> = inputs
            .iter()
            .map(|im| {
                let (w, h) = (im.width(), im.height());
                if !im.is_gray()
                    || !im.integer_sampling()
                    || !im.is_portable_unorm()
                    || !w.is_power_of_two()
                    || !h.is_power_of_two()
                    || w.max(h) > 1 << 20
                    || w.checked_mul(h).is_none()
                {
                    return None;
                }
                Some((native_samples(im)?.0, [w, h]))
            })
            .collect::<Option<_>>()?;
        planes.resize(inputs.len() + sizes.len(), (0, [0; 2]));
        let stride = UNIFORM_BYTES.next_multiple_of(u64::from(l.min_uniform_buffer_offset_alignment.max(1)));
        let count = plan.passes().len() + usize::from(normal.is_some());
        let settings_bytes = stride.checked_mul(count as u64)?;
        if settings_bytes > budget.min(u64::from(u32::MAX)).min(l.max_buffer_size) {
            return None;
        }
        let mut settings = vec![0u8; settings_bytes as usize];
        let mut grids = Vec::with_capacity(plan.passes().len());
        let mut add_settings = |i: usize, words: Uniform| {
            let offset = i * stride as usize;
            settings[offset..offset + size_of::<Uniform>()].copy_from_slice(bytemuck::cast_slice(&words));
        };
        for (i, pass) in plan.passes().iter().enumerate() {
            let (step, tile) = match pass.filter {
                GrayFilter::Warp { uv_step, repeat, .. } => (uv_step, u32::from(repeat[0]) | u32::from(repeat[1]) << 1),
                GrayFilter::Blend { opacity, .. } => ([opacity, 0.0], 0),
            };
            let [(a, source), (b, other)] = pass.sources.map(|slot| planes[slot]);
            let [w, h] = pass.filter.output_extent(source, other)?;
            let pixels = limits.check(w, h, Kind::Gray).ok()? as u64;
            if w.max(h).div_ceil(8) > l.max_compute_workgroups_per_dimension {
                return None;
            }
            grids.push([w, h]);
            add_settings(i, [a, b, w, h, step[0].to_bits(), step[1].to_bits(), tile, pass.filter.precision().maximum(), source[0], source[1]]);
            let bits = bits(pass.filter.precision());
            planes[pass.destination] = (bits, [w, h]);
            let slot = &mut sizes[pass.destination - inputs.len()];
            *slot = (*slot).max(packed_bytes(pixels, bits));
        }
        if let Some(n) = normal {
            let (bits, [w, h]) = planes[plan.output()];
            let flags = u32::from(n.repeat[0]) | u32::from(n.repeat[1]) << 1 | u32::from(n.green_down) << 2 | u32::from(n.height_in_alpha) << 3;
            add_settings(count - 1, [bits, 0, w, h, n.strength.to_bits(), 0, flags, n.precision.maximum(), w, h]);
        }
        if sizes.iter().any(|&bytes| bytes > l.max_buffer_size.min(l.max_storage_buffer_binding_size)) {
            return None;
        }
        Some(Self { settings, stride, sizes, grids })
    }
}
