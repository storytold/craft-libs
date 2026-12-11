use super::{bits, native_samples, packed_bytes};
use craft_texture::{
    Image,
    filters::{FilterPlan, GrayFilter, NormalOutput},
};

pub(super) struct GroupSettings {
    pub settings: Vec<u8>,
    pub stride: u64,
    pub sizes: Vec<u64>,
}

impl GroupSettings {
    pub fn new(plan: &FilterPlan, inputs: &[&Image], normal: Option<NormalOutput>, l: &wgpu::Limits, budget: u64) -> Option<Self> {
        let grid = inputs.first()?;
        let (w, h) = (grid.width(), grid.height());
        let pixels = u64::from(w) * u64::from(h);
        let mut sizes = vec![0; plan.working_planes()];
        let mut encodings: Vec<_> = inputs.iter().map(|im| native_samples(im).map(|(bits, _)| bits)).collect::<Option<_>>()?;
        encodings.resize(inputs.len() + sizes.len(), 0);
        let stride = u64::from(l.min_uniform_buffer_offset_alignment).max(32);
        let count = plan.passes().len() + usize::from(normal.is_some());
        let settings_bytes = stride.checked_mul(count as u64)?;
        if settings_bytes > budget.min(u64::from(u32::MAX)).min(l.max_buffer_size) {
            return None;
        }
        let mut settings = vec![0u8; settings_bytes as usize];
        let mut add_settings = |i: usize, words: [u32; 8]| {
            let offset = i * stride as usize;
            settings[offset..offset + 32].copy_from_slice(bytemuck::cast_slice(&words));
        };
        for (i, pass) in plan.passes().iter().enumerate() {
            let (step, tile) = match pass.filter {
                GrayFilter::Warp { uv_step, repeat, .. } => (uv_step, u32::from(repeat[0]) | u32::from(repeat[1]) << 1),
                GrayFilter::Blend { opacity, .. } => ([opacity, 0.0], 0),
            };
            let [a, b] = pass.sources;
            add_settings(i, [encodings[a], encodings[b], w, h, step[0].to_bits(), step[1].to_bits(), tile, pass.filter.precision().maximum()]);
            let bits = bits(pass.filter.precision());
            encodings[pass.destination] = bits;
            let slot = &mut sizes[pass.destination - inputs.len()];
            *slot = (*slot).max(packed_bytes(pixels, bits));
        }
        if let Some(n) = normal {
            let flags = u32::from(n.repeat[0]) | u32::from(n.repeat[1]) << 1 | u32::from(n.green_down) << 2 | u32::from(n.height_in_alpha) << 3;
            add_settings(count - 1, [encodings[plan.output()], 0, w, h, n.strength.to_bits(), 0, flags, n.precision.maximum()]);
        }
        if sizes.iter().any(|&bytes| bytes > l.max_buffer_size.min(l.max_storage_buffer_binding_size)) {
            return None;
        }
        Some(Self { settings, stride, sizes })
    }
}
