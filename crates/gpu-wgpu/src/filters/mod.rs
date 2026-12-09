//! Device-bound execution of normalized image filters. A group uploads immutable inputs once,
//! uses a last-use scratch plan, and reads only the requested output back to the CPU.
use crate::{Backing, WgpuContext};
use craft_gpu_device::{DeviceHealth, WaitOutcome};
use craft_texture::{
    Image, ImageBacking, ImageError, Kind, Limits,
    filters::{FilterPlan, GrayFilter},
};
use std::{collections::VecDeque, sync::mpsc, time::Duration};
use wgpu::{Buffer, BufferUsages as Usage, util::DeviceExt};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Transfers {
    pub uploaded_bytes: u64,
    pub reused_bytes: u64,
    pub scratch_bytes: u64,
    pub readbacks: usize,
    pub dispatches: usize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Cpu,
    Device(Transfers),
}

struct Resident {
    source: ImageBacking,
    buffer: Buffer,
}
struct Kernels {
    warp: wgpu::ComputePipeline,
    blend: wgpu::ComputePipeline,
    normalized: Buffer,
}

pub struct GrayFilters {
    device: wgpu::Device,
    queue: wgpu::Queue,
    health: DeviceHealth,
    display_lost: Option<Box<dyn Fn() -> bool + Send + Sync>>,
    resident: VecDeque<Resident>,
    resident_budget: u64,
    working_budget: u64,
    kernels: Option<Kernels>,
}

impl WgpuContext {
    /// Share the granted device, queue and loss owner with a filter worker.
    pub fn gray_filters(&self, resident_budget: u64, working_budget: u64) -> Option<GrayFilters> {
        let Backing::Device(d) = &self.backing else { return None };
        GrayFilters::new(d.device.clone(), d.queue.clone(), d.health.clone(), resident_budget, working_budget)
    }
}

impl GrayFilters {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, health: DeviceHealth, resident_budget: u64, working_budget: u64) -> Option<Self> {
        let l = device.limits();
        if !health.is_ok()
            || l.max_storage_buffers_per_shader_stage < 4
            || l.max_compute_invocations_per_workgroup < 64
            || l.max_compute_workgroup_size_x.min(l.max_compute_workgroup_size_y) < 8
            || l.max_storage_buffer_binding_size.min(l.max_buffer_size) < 65536 * 4
        {
            return None;
        }
        Some(Self { device, queue, health, display_lost: None, resident: Default::default(), resident_budget, working_budget, kernels: None })
    }

    /// Reuse the presentation device and observe its owner's loss flag without replacing any callbacks.
    #[cfg(feature = "display-device")]
    pub fn from_display(display: &egui_wgpu::RenderState, resident_budget: u64, working_budget: u64) -> Option<Self> {
        if display.is_device_lost() {
            return None;
        }
        let mut worker = Self::new(display.device.clone(), display.queue.clone(), DeviceHealth::new(), resident_budget, working_budget)?;
        let display = display.clone();
        worker.display_lost = Some(Box::new(move || display.is_device_lost()));
        Some(worker)
    }

    pub fn clear(&mut self) {
        self.resident.clear();
    }
    pub fn resident_bytes(&mut self) -> u64 {
        self.resident.retain(|e| e.source.is_live());
        self.resident.iter().map(|e| e.buffer.size()).sum()
    }
    fn remember(&mut self, image: &Image, buffer: &Buffer) {
        if buffer.size() > self.resident_budget {
            return;
        }
        self.resident.retain(|e| e.source.is_live() && !e.source.matches(image));
        let mut total = self.resident_bytes();
        while total > self.resident_budget - buffer.size() {
            let Some(old) = self.resident.pop_front() else { break };
            total -= old.buffer.size();
        }
        self.resident.push_back(Resident { source: image.backing(), buffer: buffer.clone() });
    }
    fn lost(&self) -> bool {
        !self.health.is_ok() || self.display_lost.as_ref().is_some_and(|lost| lost())
    }
    /// Choose the device when the group meets its sampling and memory contract. A canceled cook
    /// returns no image. The returned route describes the producer of the image actually delivered.
    pub fn evaluate(
        &mut self,
        plan: &FilterPlan,
        inputs: &[&Image],
        limits: &Limits,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<(Image, Route)>, ImageError> {
        if cancelled() {
            return Ok(None);
        }
        if let Some((im, stats)) = self.dispatch(plan, inputs, limits, cancelled) {
            return Ok(Some((im, Route::Device(stats))));
        }
        if cancelled() {
            return Ok(None);
        }
        let image = plan.evaluate(inputs, limits)?;
        Ok(image.filter(|_| !cancelled()).map(|im| (im, Route::Cpu)))
    }
    fn dispatch(
        &mut self,
        plan: &FilterPlan,
        inputs: &[&Image],
        limits: &Limits,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Option<(Image, Transfers)> {
        if self.lost() {
            self.clear();
            return None;
        }
        self.resident_bytes();
        let grid = inputs.first()?;
        let (w, h) = (grid.width(), grid.height());
        let plane = (limits.check(w, h, Kind::Gray).ok()? as u64).checked_mul(4)?;
        let l = self.device.limits();
        if inputs.len() != plan.inputs()
            || !w.is_power_of_two()
            || !h.is_power_of_two()
            || w.max(h) > 1 << 20
            || w.max(h).div_ceil(8) > l.max_compute_workgroups_per_dimension
            || plane > l.max_buffer_size.min(l.max_storage_buffer_binding_size)
            || inputs.iter().any(|im| !im.is_gray() || !im.integer_sampling() || !im.is_normalized() || (im.width(), im.height()) != (w, h))
        {
            return None;
        }
        let scratch = plane.checked_mul(plan.working_planes() as u64)?;
        let working = scratch.checked_add(plane)?.checked_add((plan.passes().len() as u64).checked_mul(32)?)?;
        if working > self.working_budget {
            return None;
        }
        let device = &self.device;
        let kernels = self.kernels.get_or_insert_with(|| Kernels::new(device));
        let mut stats = Transfers { scratch_bytes: scratch, ..Default::default() };
        let mut buffers: Vec<Buffer> = Vec::with_capacity(inputs.len() + plan.working_planes());
        let mut unique: Vec<(&Image, usize)> = Vec::new();
        for &image in inputs {
            if cancelled() {
                return None;
            }
            let key = image.backing();
            if let Some((_, previous)) = unique.iter().find(|(im, _)| key.matches(im)) {
                buffers.push(buffers[*previous].clone());
                continue;
            }
            let buffer = if let Some(entry) = self.resident.iter().find(|e| e.source.matches(image)) {
                stats.reused_bytes += plane;
                entry.buffer.clone()
            } else {
                if working.checked_add(stats.uploaded_bytes)?.checked_add(plane)? > self.working_budget {
                    return None;
                }
                // Some adapters flush subnormals. These inputs use the CPU oracle.
                if !image.data().iter().all(|v| !v.is_subnormal() && v.to_bits() <= 1.0f32.to_bits()) {
                    return None;
                }
                stats.uploaded_bytes += plane;
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Gray filter source"),
                    contents: bytemuck::cast_slice(image.data()),
                    usage: Usage::STORAGE | Usage::COPY_SRC,
                })
            };
            unique.push((image, buffers.len()));
            buffers.push(buffer);
        }
        let buffer =
            |label, size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false });
        for _ in 0..plan.working_planes() {
            buffers.push(buffer("Gray filter scratch", plane, Usage::STORAGE | Usage::COPY_SRC));
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        for pass in plan.passes() {
            if cancelled() {
                return None;
            }
            let (pipeline, step, tile) = match pass.filter {
                GrayFilter::Warp { uv_step, repeat, .. } => (&kernels.warp, uv_step, u32::from(repeat[0]) | u32::from(repeat[1]) << 1),
                GrayFilter::Blend { opacity, .. } => (&kernels.blend, [opacity, 0.0], 0),
            };
            let settings = [w, h, w, h, step[0].to_bits(), step[1].to_bits(), tile, pass.filter.precision().maximum()];
            let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Gray filter settings"),
                usage: Usage::UNIFORM,
                contents: bytemuck::cast_slice(&settings),
            });
            let [a, b] = pass.sources;
            let bound = [&uniform, &buffers[a], &buffers[b], &buffers[pass.destination], &kernels.normalized];
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Gray filter"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &std::array::from_fn::<_, 5, _>(|i| wgpu::BindGroupEntry { binding: i as u32, resource: bound[i].as_entire_binding() }),
            });
            let mut compute = encoder.begin_compute_pass(&Default::default());
            compute.set_pipeline(pipeline);
            compute.set_bind_group(0, &group, &[]);
            compute.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
            stats.dispatches += 1;
        }
        let output = &buffers[plan.output()];
        let readback = buffer("Gray filter readback", plane, Usage::MAP_READ | Usage::COPY_DST);
        encoder.copy_buffer_to_buffer(output, 0, &readback, 0, plane);
        if cancelled() || self.lost() {
            return None;
        }
        let index = self.queue.submit([encoder.finish()]);
        let (sent, received) = mpsc::sync_channel(1);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sent.send(result);
        });
        if self.health.wait_timeout_cancelable(device, index, Duration::from_secs(30), cancelled) != WaitOutcome::Finished
            || self.lost()
            || cancelled()
        {
            self.clear();
            return None;
        }
        received.try_recv().ok()?.ok()?;
        let data = {
            let mapped = slice.get_mapped_range().ok()?;
            bytemuck::try_cast_slice::<u8, f32>(&mapped).ok()?.to_vec()
        };
        readback.unmap();
        let image = Image::from_data(w, h, Kind::Gray, data, limits).ok()?.with_integer_sampling(true);
        if cancelled() {
            return None;
        }
        for (source, i) in unique {
            self.remember(source, &buffers[i]);
        }
        self.remember(&image, output);
        stats.readbacks = 1;
        Some((image, stats))
    }
}

impl Kernels {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Normalized grayscale filters"),
            source: wgpu::ShaderSource::Wgsl(concat!(include_str!("warp.wgsl"), include_str!("normalized.wgsl")).into()),
        });
        let pipeline = |name| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: None,
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        // Correctly rounded division lives in one shared lookup table across devices and passes.
        let values: Vec<_> = (0..=u16::MAX).map(|n| f32::from(n) / 65535.0).collect();
        let normalized = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("UNORM16 values"),
            usage: Usage::STORAGE,
            contents: bytemuck::cast_slice(&values),
        });
        Self { warp: pipeline("warp"), blend: pipeline("blend_switch"), normalized }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_gpu::WorkerKind;
    use craft_texture::filters::Precision;
    #[test]
    fn filter_group_routes_fanout_and_reuses_sources_after_cancel_and_fallback() {
        let ctx = WgpuContext::new(WorkerKind::Main);
        let Some(mut device) = ctx.gray_filters(8 << 20, 16 << 20) else {
            assert!(std::env::var_os("CRAFT_REQUIRE_FILTER_GPU").is_none(), "an executing adapter was required");
            return;
        };
        let l = Limits::default();
        let image = |w: u32, seed: u32| {
            Image::from_unorm16(w, 32, Kind::Gray, (0..w * 32).map(|i| i.wrapping_mul(16771 + seed) as u16).collect(), &l).unwrap()
        };
        let (a, b) = (image(64, 7), image(64, 31));
        let mut ops = Vec::new();
        for (i, uv_step) in [[0.125, -0.09375], [-0.125, 0.03125], [0.0, 0.25], [0.25, 0.0]].into_iter().enumerate() {
            ops.push(GrayFilter::Warp { source: 0, map: 1, uv_step, repeat: [i % 2 == 0, i % 3 == 0], precision: Precision::U16 });
        }
        let mut last = 1;
        for fg in 2..6 {
            ops.push(GrayFilter::Blend { foreground: fg, background: last, opacity: 0.25, precision: Precision::U8 });
            last = ops.len() + 1;
        }
        let plan = FilterPlan::new(2, &ops, last).unwrap();
        let expected = plan.evaluate(&[&a, &b], &l).unwrap().unwrap();
        let (out, route) = device.evaluate(&plan, &[&a, &b], &l, &|| false).unwrap().unwrap();
        let Route::Device(stats) = route else { panic!("expected a real dispatch") };
        assert_eq!(out.data(), expected.data());
        assert_eq!(stats.dispatches, ops.len());
        assert_eq!(stats.readbacks, 1);
        assert_eq!(stats.uploaded_bytes, 2 * 64 * 32 * 4);
        assert!(device.evaluate(&plan, &[&a, &b], &l, &|| true).unwrap().is_none());
        let odd = image(63, 2);
        assert_eq!(device.evaluate(&plan, &[&odd, &odd], &l, &|| false).unwrap().unwrap().1, Route::Cpu);
        let (next, Route::Device(warm)) = device.evaluate(&plan, &[&out, &b], &l, &|| false).unwrap().unwrap() else { panic!("lost eligible route") };
        assert_eq!(warm.uploaded_bytes, 0);
        assert_eq!(warm.reused_bytes, stats.uploaded_bytes);
        assert_eq!(next.data(), plan.evaluate(&[&out, &b], &l).unwrap().unwrap().data());
        drop((a, b, out, next));
        assert_eq!(device.resident_bytes(), 0);
        let (a, b) = (image(64, 7), image(64, 31));
        ctx.health().unwrap().confirm_device_lost("retired filter device".into());
        assert_eq!(device.evaluate(&plan, &[&a, &b], &l, &|| false).unwrap().unwrap().1, Route::Cpu);
        drop((device, ctx));
        let replacement = WgpuContext::new(WorkerKind::Main);
        let mut worker = replacement.gray_filters(0, 16 << 20).unwrap();
        assert!(matches!(worker.evaluate(&plan, &[&a, &b], &l, &|| false).unwrap().unwrap().1, Route::Device(_)));
        assert_eq!(worker.resident_bytes(), 0);
    }
}
