//! Device-bound execution of normalized image filters. A group uploads immutable inputs once,
//! uses a last-use scratch plan, and reads only the requested output back to the CPU.
mod fused_probe;
mod group_settings;
mod packed_output;
use group_settings::{GroupSettings, UNIFORM_BYTES};
use packed_output::PackedOutput;

use crate::{Backing, WgpuContext};
use craft_gpu_device::{DeviceHealth, WaitOutcome};
use craft_texture::{
    Image, ImageBacking, ImageError, Limits, StoredSamples,
    filters::{FilterPlan, GrayFilter, NormalOutput, Precision},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::mpsc,
    time::Duration,
};
use wgpu::{Buffer, BufferUsages as Usage};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
/// Measured operations and bytes for one successfully delivered device result.
pub struct Transfers {
    /// Bytes uploaded for distinct immutable inputs.
    pub uploaded_bytes: u64,
    /// Bytes read from device-resident inputs instead of uploading them.
    pub reused_bytes: u64,
    /// Peak device storage assigned to intermediate planes.
    pub scratch_bytes: u64,
    /// Bytes copied from the final device plane.
    pub readback_bytes: u64,
    /// Number of output buffers mapped on the host.
    pub readbacks: usize,
    /// Normal pixels close enough to a stored-code boundary to require host rounding.
    pub corrected_normal_pixels: u64,
    /// Number of compute passes submitted.
    pub dispatches: usize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Backend that produced the returned pixels.
pub enum Route {
    /// The CPU reference implementation completed the group.
    Cpu,
    /// The group completed on the device with these transfers.
    Device(Transfers),
}

struct Resident {
    source: ImageBacking,
    buffer: Buffer,
}
struct Kernels {
    module: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    warp: std::sync::OnceLock<wgpu::ComputePipeline>,
    blend: std::sync::OnceLock<wgpu::ComputePipeline>,
    normal: std::sync::OnceLock<wgpu::ComputePipeline>,
    normalized: Buffer,
}

/// A filter worker and immutable input cache for one device generation.
pub struct GrayFilters {
    device: wgpu::Device,
    queue: wgpu::Queue,
    health: DeviceHealth,
    display_lost: Option<Box<dyn Fn() -> bool + Send + Sync>>,
    resident: VecDeque<Resident>,
    resident_budget: u64,
    working_budget: u64,
    kernels: Option<Kernels>,
    fused_math: Option<bool>,
    probe_pending: Option<wgpu::SubmissionIndex>,
    draining: Option<wgpu::SubmissionIndex>,
}

/// Run a group using the selected worker or the CPU oracle when the host has no eligible device.
pub fn evaluate(
    plan: &FilterPlan,
    inputs: &[&Image],
    device: Option<&mut GrayFilters>,
    normal: Option<NormalOutput>,
    limits: &Limits,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Option<(Image, Route)>, ImageError> {
    if cancelled() || normal.is_some_and(|n| !n.strength.is_finite()) {
        return Ok(None);
    }
    if let Some(worker) = device
        && let Some((image, stats)) = worker.checked_dispatch(plan, inputs, normal, limits, cancelled)
    {
        return Ok(Some((image, Route::Device(stats))));
    }
    if cancelled() {
        return Ok(None);
    }
    let Some(gray) = plan.evaluate_cancellable(inputs, limits, cancelled)? else { return Ok(None) };
    let image = match normal {
        Some(normal) => normal.evaluate_cancellable(&gray, limits, cancelled)?,
        None => Some(gray),
    };
    Ok(image.filter(|_| !cancelled()).map(|im| (im, Route::Cpu)))
}

impl WgpuContext {
    /// Share the granted device, queue and loss owner with a filter worker.
    pub fn gray_filters(&self, resident_budget: u64, working_budget: u64) -> Option<GrayFilters> {
        let Backing::Device(d) = &self.backing else { return None };
        GrayFilters::new(d.device.clone(), d.queue.clone(), d.health.clone(), resident_budget, working_budget)
    }
}

impl GrayFilters {
    /// Create a worker on an existing compatible device with its health owner.
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, health: DeviceHealth, resident_budget: u64, working_budget: u64) -> Option<Self> {
        let l = device.limits();
        if device.adapter_info().backend == wgpu::Backend::Noop
            || !health.is_ok()
            || l.max_dynamic_uniform_buffers_per_pipeline_layout == 0
            || l.max_storage_buffers_per_shader_stage < 4
            || l.max_compute_invocations_per_workgroup < 64
            || l.max_compute_workgroup_size_x.min(l.max_compute_workgroup_size_y) < 8
            || l.max_storage_buffer_binding_size.min(l.max_buffer_size) < 65536 * 4
        {
            return None;
        }
        Some(Self {
            fused_math: None,
            probe_pending: None,
            device,
            queue,
            health,
            display_lost: None,
            resident: Default::default(),
            resident_budget,
            working_budget,
            draining: None,
            kernels: None,
        })
    }

    /// Reuse the presentation device and observe its owner's loss flag without replacing any callbacks.
    /// The `display-device` feature needs egui-wgpu with `RenderState::is_device_lost`
    /// (Storytold egui `c4550042` or later). Use the standalone worker with older pins.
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

    /// Release all cached inputs and outputs.
    pub fn clear(&mut self) {
        self.resident.clear();
    }
    /// Remove dead source allocations and report live device storage.
    pub fn resident_bytes(&mut self) -> u64 {
        self.resident.retain(|e| e.source.is_live());
        self.resident.iter().map(|e| e.buffer.size()).sum()
    }

    /// The adapter that executes this worker's filters, including whether it uses software rendering.
    pub fn adapter_info(&self) -> wgpu::AdapterInfo {
        self.device.adapter_info()
    }
    fn remember(&mut self, entries: Vec<Resident>) {
        let refreshed: HashSet<_> = entries.iter().map(|entry| &entry.source).collect();
        self.resident.retain(|entry| entry.source.is_live() && !refreshed.contains(&entry.source));
        let mut total: u64 = self.resident.iter().map(|entry| entry.buffer.size()).sum();
        for entry in entries {
            let bytes = entry.buffer.size();
            if bytes > self.resident_budget {
                continue;
            }
            while total > self.resident_budget - bytes {
                let Some(old) = self.resident.pop_front() else { break };
                total -= old.buffer.size();
            }
            total += bytes;
            self.resident.push_back(entry);
        }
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
        self.evaluate_to(plan, inputs, None, limits, cancelled)
    }

    /// Optionally append a backward-difference normal pass and read only its completed RGBA plane.
    pub fn evaluate_to(
        &mut self,
        plan: &FilterPlan,
        inputs: &[&Image],
        normal: Option<NormalOutput>,
        limits: &Limits,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<(Image, Route)>, ImageError> {
        evaluate(plan, inputs, Some(self), normal, limits, cancelled)
    }

    fn checked_dispatch(
        &mut self,
        plan: &FilterPlan,
        inputs: &[&Image],
        normal: Option<NormalOutput>,
        limits: &Limits,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Option<(Image, Transfers)> {
        if !self.ready(cancelled) {
            return None;
        }
        if plan.passes().iter().any(|pass| needs_fused_math(pass.filter)) && !self.supports_fused_math(cancelled) {
            return None;
        }
        let device = self.device.clone();
        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let allocation = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let output = self.dispatch(plan, inputs, normal, limits, cancelled);
        let errors = [pollster::block_on(allocation.pop()), pollster::block_on(validation.pop()), pollster::block_on(internal.pop())];
        if errors.iter().any(Option::is_some) {
            self.kernels = None;
            self.clear();
            return None;
        }
        output
    }

    fn supports_fused_math(&mut self, cancelled: &(dyn Fn() -> bool + Sync)) -> bool {
        // Some drivers round the product before the addition. Probe only when a filter needs fused rounding.
        if self.fused_math.is_none() {
            self.fused_math = fused_probe::matches_host(&self.device, &self.queue, &self.health, &mut self.probe_pending, cancelled);
        }
        self.fused_math == Some(true)
    }

    /// Wait for a superseded submission before allocating storage for its successor.
    fn ready(&mut self, cancelled: &(dyn Fn() -> bool + Sync)) -> bool {
        if self.lost() {
            self.clear();
            return false;
        }
        if cancelled() {
            return false;
        }
        if let Some(index) = self.draining.take() {
            match self.health.wait_timeout_cancelable(&self.device, index.clone(), Duration::from_secs(30), cancelled) {
                WaitOutcome::Finished => {}
                WaitOutcome::Canceled => {
                    self.draining = Some(index);
                    return false;
                }
                WaitOutcome::TimedOut => {
                    self.clear();
                    return false;
                }
            }
        }
        true
    }
    fn dispatch(
        &mut self,
        plan: &FilterPlan,
        inputs: &[&Image],
        normal: Option<NormalOutput>,
        limits: &Limits,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Option<(Image, Transfers)> {
        self.resident_bytes();
        if normal.is_some_and(|n| n.strength.abs() > 16384.0) {
            return None;
        }
        let l = self.device.limits();
        let GroupSettings { settings, stride, sizes, grids } = GroupSettings::new(plan, inputs, normal, limits, &l, self.working_budget)?;
        let &[w, h] = grids.last()?;
        let height_bits = bits(plan.passes().last()?.filter.precision());
        let result = PackedOutput::new(w, h, normal, height_bits, limits)?;
        let delivery = result.delivery;
        if delivery > l.max_buffer_size.min(l.max_storage_buffer_binding_size) {
            return None;
        }
        let count = settings.len() as u64 / stride;
        let scratch: u64 = sizes.iter().sum();
        let working = scratch.checked_add(delivery)?.checked_add(if normal.is_some() { delivery } else { 0 })?.checked_add(settings.len() as u64)?;
        if working > self.working_budget {
            return None;
        }
        let device = &self.device;
        if self.kernels.is_none() {
            self.kernels = Some(Kernels::new(device)?);
        }
        let kernels = self.kernels.as_ref()?;
        let uniform = initialized_buffer(device, "Filter group settings", Usage::UNIFORM, &settings)?;
        let settings_binding =
            wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &uniform, offset: 0, size: wgpu::BufferSize::new(UNIFORM_BYTES) });
        let mut stats = Transfers { scratch_bytes: scratch, ..Default::default() };
        let mut buffers: Vec<Option<Buffer>> = vec![None; inputs.len()];
        let mut unique = HashMap::<ImageBacking, Buffer>::new();
        let resident: HashMap<_, _> = self.resident.iter().map(|e| (&e.source, &e.buffer)).collect();
        let mut refreshed = Vec::new();
        for slot in plan.passes().iter().flat_map(|pass| pass.sources).filter(|&slot| slot < inputs.len()) {
            if buffers[slot].is_some() {
                continue;
            }
            let image = inputs[slot];
            if cancelled() {
                return None;
            }
            let key = image.backing();
            if let Some(previous) = unique.get(&key) {
                buffers[slot] = Some(previous.clone());
                continue;
            }
            let (_, bytes) = native_samples(image)?;
            let plane = (bytes.len() as u64).next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT);
            if plane > l.max_buffer_size.min(l.max_storage_buffer_binding_size) {
                return None;
            }
            let buffer = if let Some(&previous) = resident.get(&key) {
                stats.reused_bytes += plane;
                previous.clone()
            } else {
                if working.checked_add(stats.uploaded_bytes)?.checked_add(plane)? > self.working_budget {
                    return None;
                }
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Gray filter source"),
                    size: plane,
                    usage: Usage::STORAGE,
                    mapped_at_creation: true,
                });
                buffer.slice(..).get_mapped_range_mut().ok()?.slice(..bytes.len()).copy_from_slice(bytes);
                buffer.unmap();
                stats.uploaded_bytes += plane;
                buffer
            };
            unique.insert(key.clone(), buffer.clone());
            refreshed.push(Resident { source: key, buffer: buffer.clone() });
            buffers[slot] = Some(buffer);
        }
        let buffer =
            |label, size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false });
        for size in sizes {
            buffers.push(Some(buffer("Gray filter scratch", size, Usage::STORAGE | Usage::COPY_SRC)));
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        for (index, pass) in plan.passes().iter().enumerate() {
            if cancelled() {
                return None;
            }
            let pipeline = match pass.filter {
                GrayFilter::Warp { .. } => kernels.pipeline(device, &kernels.warp, "warp"),
                GrayFilter::Blend { .. } => kernels.pipeline(device, &kernels.blend, "blend_switch"),
            };
            let [a, b] = pass.sources;
            let data = [buffers[a].as_ref()?, buffers[b].as_ref()?, buffers[pass.destination].as_ref()?, &kernels.normalized];
            let bindings = bindings(device, pipeline, settings_binding.clone(), data);
            let mut compute = encoder.begin_compute_pass(&Default::default());
            compute.set_pipeline(pipeline);
            compute.set_bind_group(0, &bindings, &[(index as u64 * stride) as u32]);
            let lanes = 32 / bits(pass.filter.precision());
            let [w, h] = grids[index];
            let pixels = u64::from(w) * u64::from(h);
            let columns = w.div_ceil(lanes);
            let rows = pixels.div_ceil(u64::from(lanes) * u64::from(columns)) as u32;
            compute.dispatch_workgroups(columns.div_ceil(8), rows.div_ceil(8), 1);
            stats.dispatches += 1;
        }
        let gray = buffers[plan.output()].as_ref()?;
        let normal_buffer;
        let output = if normal.is_some() {
            normal_buffer = buffer("Terminal normal", delivery, Usage::STORAGE | Usage::COPY_SRC);
            let pipeline = kernels.pipeline(device, &kernels.normal, "height_normal");
            let group = bindings(device, pipeline, settings_binding, [gray, gray, &normal_buffer, &kernels.normalized]);
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[((count - 1) * stride) as u32]);
            pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
            stats.dispatches += 1;
            &normal_buffer
        } else {
            gray
        };
        let readback = buffer("Filter output readback", delivery, Usage::MAP_READ | Usage::COPY_DST);
        encoder.copy_buffer_to_buffer(output, 0, &readback, 0, delivery);
        if cancelled() || self.lost() {
            return None;
        }
        let index = self.queue.submit([encoder.finish()]);
        let (sent, received) = mpsc::sync_channel(1);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sent.send(result);
        });
        let timeout = Duration::from_secs(30);
        let started = std::time::Instant::now();
        match self.health.wait_timeout_cancelable(device, index.clone(), timeout, cancelled) {
            WaitOutcome::Finished => {}
            WaitOutcome::Canceled => {
                self.draining = Some(index);
                return None;
            }
            WaitOutcome::TimedOut => {
                self.clear();
                return None;
            }
        }
        if self.lost() {
            self.clear();
            return None;
        }
        if cancelled() {
            return None;
        }
        mapped_before(&received, started, timeout, cancelled)?;
        let (image, corrected) = result.decode(&slice.get_mapped_range().ok()?, limits)?;
        stats.corrected_normal_pixels = corrected;
        readback.unmap();
        if cancelled() {
            return None;
        }
        if normal.is_none() {
            refreshed.push(Resident { source: image.backing(), buffer: output.clone() });
        }
        self.remember(refreshed);
        stats.readbacks = 1;
        stats.readback_bytes = delivery;
        Some((image, stats))
    }
}

// GLSL ES 3.10 may round the multiply before the add. Zero and binary scale factors need no fusion
fn needs_fused_math(filter: GrayFilter) -> bool {
    match filter {
        GrayFilter::Blend { opacity, .. } => opacity > 0.0 && opacity < 1.0,
        GrayFilter::Warp { uv_step, .. } => uv_step.iter().any(|step| {
            const FRACTION_BITS: u32 = (1 << (f32::MANTISSA_DIGITS - 1)) - 1;
            *step != 0.0 && (!step.is_normal() || step.abs() > 1.0 || step.to_bits() & FRACTION_BITS != 0)
        }),
    }
}

fn bits(precision: Precision) -> u32 {
    match precision {
        Precision::U8 => 8,
        Precision::U16 => 16,
    }
}

fn packed_bytes(samples: u64, bits: u32) -> u64 {
    samples.div_ceil(u64::from(32 / bits)) * 4
}

fn native_samples(image: &Image) -> Option<(u32, &[u8])> {
    match image.stored_samples() {
        StoredSamples::Float(v) => Some((32, bytemuck::cast_slice(v))),
        StoredSamples::U8(v) => Some((8, v)),
        StoredSamples::U16(v) => Some((16, bytemuck::cast_slice(v))),
        _ => None,
    }
}

fn bindings(device: &wgpu::Device, pipeline: &wgpu::ComputePipeline, settings: wgpu::BindingResource<'_>, data: [&Buffer; 4]) -> wgpu::BindGroup {
    let resources = [settings, data[0].as_entire_binding(), data[1].as_entire_binding(), data[2].as_entire_binding(), data[3].as_entire_binding()];
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Filter pass"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &std::array::from_fn::<_, 5, _>(|i| wgpu::BindGroupEntry { binding: i as u32, resource: resources[i].clone() }),
    })
}

fn initialized_buffer(device: &wgpu::Device, label: &str, usage: Usage, bytes: &[u8]) -> Option<Buffer> {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: bytes.len() as u64, usage, mapped_at_creation: true });
    buffer.slice(..).get_mapped_range_mut().ok()?.copy_from_slice(bytes);
    buffer.unmap();
    Some(buffer)
}

impl Kernels {
    fn new(device: &wgpu::Device) -> Option<Self> {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Normalized grayscale filters"),
            source: wgpu::ShaderSource::Wgsl(concat!(include_str!("warp.wgsl"), include_str!("normalized.wgsl"), include_str!("normal.wgsl")).into()),
        });
        // Correctly rounded division lives in one shared lookup table across devices and passes.
        let values: Vec<_> = (0..=u16::MAX).map(|n| f32::from(n) / 65535.0).collect();
        let normalized = initialized_buffer(device, "UNORM16 values", Usage::STORAGE, bytemuck::cast_slice(&values))?;
        let group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Gray filters"),
            entries: &std::array::from_fn::<_, 5, _>(|i| wgpu::BindGroupLayoutEntry {
                binding: i as u32,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: if i == 0 { wgpu::BufferBindingType::Uniform } else { wgpu::BufferBindingType::Storage { read_only: i != 3 } },
                    has_dynamic_offset: i == 0,
                    min_binding_size: None,
                },
                count: None,
            }),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Gray filters"),
            bind_group_layouts: &[Some(&group)],
            immediate_size: 0,
        });
        Some(Self { module, layout, warp: Default::default(), blend: Default::default(), normal: Default::default(), normalized })
    }
    fn pipeline<'a>(&self, device: &wgpu::Device, slot: &'a std::sync::OnceLock<wgpu::ComputePipeline>, name: &str) -> &'a wgpu::ComputePipeline {
        slot.get_or_init(|| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&self.layout),
                module: &self.module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        })
    }
}

fn mapped_before(
    rx: &mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
    start: std::time::Instant,
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Option<()> {
    loop {
        if cancelled() {
            return None;
        }
        let left = timeout.checked_sub(start.elapsed())?;
        match rx.recv_timeout(left.min(Duration::from_millis(5))) {
            Ok(result) => return result.ok(),
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_gpu::WorkerKind;
    use craft_texture::{Kind, filters::Precision};

    #[test]
    fn cpu_routing_stops_inside_a_gray_pass_and_inside_a_terminal_normal() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let limits = Limits::default();
        let source = Image::from_unorm8(4096, 8, Kind::Gray, (0..4096 * 8).map(|n| n as u8).collect(), &limits).unwrap();
        let warp = GrayFilter::Warp { source: 0, map: 0, uv_step: [0.125, 0.0], repeat: [true; 2], precision: Precision::U16 };
        let normal = NormalOutput { strength: 1.0, repeat: [true; 2], green_down: false, height_in_alpha: true, precision: Precision::U8 };
        let plan = FilterPlan::new(1, &[warp], 1).unwrap();
        let gray_polls = AtomicUsize::new(0);
        evaluate(&plan, &[&source], None, None, &limits, &|| {
            gray_polls.fetch_add(1, Ordering::Relaxed);
            false
        })
        .unwrap()
        .unwrap();
        for (terminal, stop) in [(None, 8), (Some(normal), gray_polls.load(Ordering::Relaxed) + 8)] {
            let polls = AtomicUsize::new(0);
            let cancelled = || polls.fetch_add(1, Ordering::Relaxed) >= stop;
            assert!(evaluate(&plan, &[&source], None, terminal, &limits, &cancelled).unwrap().is_none());
            let (image, route) = evaluate(&plan, &[&source], None, terminal, &limits, &|| false).unwrap().unwrap();
            assert!(matches!(route, Route::Cpu));
            let expected = plan.evaluate(&[&source], &limits).unwrap().unwrap();
            let expected = terminal.map_or_else(|| expected.clone(), |n| n.evaluate(&expected, &limits).unwrap().unwrap());
            assert_eq!(image, expected);
        }
    }

    #[test]
    fn warps_follow_map_grids_across_scratch_reuse_and_upload_each_source_once() {
        let ctx = WgpuContext::new(WorkerKind::Main);
        let Some(mut worker) = ctx.gray_filters(32 << 20, 64 << 20) else {
            assert!(std::env::var_os("CRAFT_REQUIRE_FILTER_GPU").is_none());
            return;
        };
        let limits = Limits::default();
        let plane =
            |w, h, seed: u8| Image::from_unorm8(w, h, Kind::Gray, (0..w * h).map(|i| (i as u8).wrapping_mul(seed)).collect(), &limits).unwrap();
        let source = plane(4096, 4096, 17);
        let small = plane(8, 8, 61);
        let wide = plane(128, 32, 113);
        let inputs = [&source, &small, &wide];
        let warp = |source, map, precision| GrayFilter::Warp { source, map, uv_step: [0.125, -0.25], repeat: [true, false], precision };
        let filters = [warp(0, 1, Precision::U8), warp(3, 2, Precision::U16), warp(4, 2, Precision::U16)];
        let normal = NormalOutput { strength: 2.5, repeat: [true, false], green_down: true, height_in_alpha: true, precision: Precision::U8 };
        let plan = FilterPlan::new(3, &filters, 5).unwrap();
        let (expected, route) = evaluate(&plan, &inputs, None, Some(normal), &limits, &|| false).unwrap().unwrap();
        assert_eq!(route, Route::Cpu);
        assert_eq!((expected.width(), expected.height()), (wide.width(), wide.height()));
        worker.working_budget = 1 << 20;
        let (fallback, route) = worker.evaluate_to(&plan, &inputs, Some(normal), &limits, &|| false).unwrap().unwrap();
        assert_eq!(route, Route::Cpu, "a tiny map still requires its large source to fit for upload");
        assert_eq!(fallback, expected);
        worker.working_budget = 64 << 20;
        let input_bytes = inputs.iter().map(|image| image.storage_bytes() as u64).sum::<u64>();
        for cold in [true, false] {
            let (actual, Route::Device(stats)) = worker.evaluate_to(&plan, &inputs, Some(normal), &limits, &|| false).unwrap().unwrap() else {
                panic!("mixed extents should dispatch")
            };
            assert_eq!(actual, expected);
            assert_eq!(stats.dispatches, filters.len() + 1);
            assert_eq!(stats.readbacks, 1);
            assert_eq!(stats.uploaded_bytes, if cold { input_bytes } else { 0 });
            assert_eq!(stats.reused_bytes, if cold { 0 } else { input_bytes });
        }
    }

    #[test]
    fn fractional_switch_weights_match_every_u16_channel() {
        let limits = Limits::default();
        let plane =
            |stride: u16| Image::from_unorm16(256, 256, Kind::Gray, (0..=u16::MAX).map(|i| i.wrapping_mul(stride)).collect(), &limits).unwrap();
        let fg = plane(1571);
        let bg = plane(9041);
        let inputs = [&fg, &bg];
        let ctx = WgpuContext::new(WorkerKind::Main);
        let Some(mut worker) = ctx.gray_filters(8 << 20, 16 << 20) else {
            assert!(std::env::var_os("CRAFT_REQUIRE_FILTER_GPU").is_none());
            return;
        };
        // Cancel while the optional probe is waiting. The next fractional filter can still measure the device.
        let checks = std::sync::atomic::AtomicUsize::new(0);
        let cancelled = || checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 2;
        assert!(!worker.supports_fused_math(&cancelled));
        assert_eq!(worker.fused_math, None);
        assert!(worker.probe_pending.is_some(), "cancellation after submission keeps the fence");
        assert!(!worker.supports_fused_math(&|| true));
        assert!(worker.probe_pending.is_some(), "a canceled retry leaves the earlier fence pending");
        assert!(worker.health.is_ok(), "{:?}", worker.health.fault());
        for opacity in [0.1, 0.2713, 0.8] {
            let step = GrayFilter::Blend { foreground: 0, background: 1, opacity, precision: Precision::U16 };
            let plan = FilterPlan::new(2, &[step], 2).unwrap();
            let cpu = plan.evaluate(&inputs, &limits).unwrap().unwrap();
            let (gpu, route) = worker.evaluate(&plan, &inputs, &limits, &|| false).unwrap().unwrap();
            if worker.fused_math != Some(true) {
                assert_eq!(route, Route::Cpu);
            } else {
                assert!(matches!(route, Route::Device(work) if work.dispatches == 1 && work.readbacks == 1));
            }
            let different = gpu.data().iter().zip(cpu.data()).position(|(a, b)| a.to_bits() != b.to_bits());
            assert_eq!(different, None, "stored result with opacity {opacity}");
        }
    }

    #[test]
    fn fractional_blends_fall_back_on_gles_and_endpoint_blends_still_dispatch() {
        let ctx = WgpuContext::new(WorkerKind::Main);
        let Some(mut worker) = ctx.gray_filters(8 << 20, 16 << 20) else {
            assert!(std::env::var_os("CRAFT_REQUIRE_FILTER_GPU").is_none());
            return;
        };
        let limits = Limits::default();
        let plane = |code| Image::from_unorm16(8, 8, Kind::Gray, vec![code; 64], &limits).unwrap();
        let (foreground, background) = (plane(34755), plane(23345));
        let inputs = [&foreground, &background];
        worker.fused_math = Some(false);
        for opacity in [0.2713, 0.0, 1.0] {
            let pass = GrayFilter::Blend { foreground: 0, background: 1, opacity, precision: Precision::U16 };
            let plan = FilterPlan::new(2, &[pass], 2).unwrap();
            let (image, route) = worker.evaluate(&plan, &inputs, &limits, &|| false).unwrap().unwrap();
            assert_eq!(image.data(), plan.evaluate(&inputs, &limits).unwrap().unwrap().data());
            if opacity == 0.2713 {
                assert_eq!(route, Route::Cpu);
                assert_eq!(image.data()[0], 26440.0 / 65535.0);
            } else {
                assert!(matches!(route, Route::Device(stats) if stats.dispatches == 1));
            }
        }
        for (step, expected_device) in [(0.2713, false), (0.125, true)] {
            let pass = GrayFilter::Warp { source: 0, map: 1, uv_step: [step, 0.0], repeat: [true; 2], precision: Precision::U16 };
            let plan = FilterPlan::new(2, &[pass], 2).unwrap();
            let (image, route) = worker.evaluate(&plan, &inputs, &limits, &|| false).unwrap().unwrap();
            assert_eq!(matches!(route, Route::Device(_)), expected_device);
            assert_eq!(image.data(), plan.evaluate(&inputs, &limits).unwrap().unwrap().data());
        }
    }

    #[test]
    fn narrow_packed_planes_and_mixed_normal_precision_match_the_cpu() {
        let ctx = WgpuContext::new(WorkerKind::Main);
        let Some(mut worker) = ctx.gray_filters(2 << 20, 8 << 20) else {
            assert!(std::env::var_os("CRAFT_REQUIRE_FILTER_GPU").is_none());
            return;
        };
        let limits = Limits::default();
        for (w, h) in [(1, 1), (1, 32), (2, 16), (128, 64)] {
            let a = Image::from_unorm8(w, h, Kind::Gray, (0..w * h).map(|i| (i * 171) as u8).collect(), &limits).unwrap();
            let b = Image::from_data(w, h, Kind::Gray, (0..w * h).map(|i| ((i * 1957) % 65536) as f32 / 65535.0).collect::<Vec<_>>(), &limits)
                .unwrap()
                .with_integer_sampling(true);
            let step = GrayFilter::Blend { foreground: 1, background: 0, opacity: 1.0, precision: Precision::U16 };
            let plan = FilterPlan::new(2, &[step], 2).unwrap();
            let normal = NormalOutput { strength: 7.25, repeat: [true, false], green_down: true, height_in_alpha: true, precision: Precision::U8 };
            let expected = normal.evaluate(&plan.evaluate(&[&a, &b], &limits).unwrap().unwrap(), &limits).unwrap().unwrap();
            let (actual, Route::Device(stats)) = worker.evaluate_to(&plan, &[&a, &b], Some(normal), &limits, &|| false).unwrap().unwrap() else {
                panic!("expected packed output")
            };
            let pixels = u64::from(w) * u64::from(h);
            assert_eq!(stats.uploaded_bytes, packed_bytes(pixels, 8) + packed_bytes(pixels, 32));
            assert_eq!(stats.readback_bytes, 4 * pixels + packed_bytes(pixels, 16));
            assert_eq!(actual.storage_bytes() as u64, 4 * pixels);
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn rejected_mapped_upload_returns_control_to_the_filter_caller() {
        let ctx = WgpuContext::new(WorkerKind::Main);
        let Some(worker) = ctx.gray_filters(8 << 20, 16 << 20) else {
            assert!(std::env::var_os("CRAFT_REQUIRE_FILTER_GPU").is_none());
            return;
        };
        let device = &worker.device;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let failed = initialized_buffer(device, "Rejected filter settings", Usage::empty(), &[0; 16]);
        assert!(pollster::block_on(scope.pop()).is_some());
        assert!(failed.is_none());
        assert!(initialized_buffer(device, "Filter settings", Usage::UNIFORM, &[0; 16]).is_some());
    }

    fn fanout(fused_math: bool) -> (Vec<GrayFilter>, usize) {
        let mut ops = Vec::new();
        let y_step = if fused_math { -0.09375 } else { -0.0625 };
        for (i, uv_step) in [[0.125, y_step], [-0.125, 0.03125], [0.0, 0.25], [0.25, 0.0]].into_iter().enumerate() {
            ops.push(GrayFilter::Warp { source: 0, map: 1, uv_step, repeat: [i % 2 == 0, i % 3 == 0], precision: Precision::U16 });
        }
        let mut last = 1;
        for fg in 2..6 {
            ops.push(GrayFilter::Blend { foreground: fg, background: last, opacity: if !fused_math { 1.0 } else { 0.25 }, precision: Precision::U8 });
            last = ops.len() + 1;
        }
        (ops, last)
    }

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
        let (ops, last) = fanout(device.supports_fused_math(&|| false));
        let plan = FilterPlan::new(2, &ops, last).unwrap();
        let expected = plan.evaluate(&[&a, &b], &l).unwrap().unwrap();
        let packed_bytes = a.storage_bytes() + b.storage_bytes();
        let (out, route) = device.evaluate(&plan, &[&a, &b], &l, &|| false).unwrap().unwrap();
        let Route::Device(stats) = route else { panic!("expected a real dispatch") };
        assert_eq!(out.data(), expected.data());
        assert_eq!(stats.dispatches, ops.len());
        assert_eq!(stats.readbacks, 1);
        assert_eq!(a.storage_bytes() + b.storage_bytes(), packed_bytes);
        assert_eq!(stats.uploaded_bytes, packed_bytes as u64);
        assert_eq!(stats.readback_bytes, 64 * 32);
        assert!(device.evaluate(&plan, &[&a, &b], &l, &|| true).unwrap().is_none());
        let odd = image(63, 2);
        assert_eq!(device.evaluate(&plan, &[&odd, &odd], &l, &|| false).unwrap().unwrap().1, Route::Cpu);
        let (next, Route::Device(warm)) = device.evaluate(&plan, &[&out, &b], &l, &|| false).unwrap().unwrap() else { panic!("lost eligible route") };
        assert_eq!(warm.uploaded_bytes, 0);
        assert_eq!(warm.reused_bytes, stats.readback_bytes + b.storage_bytes() as u64);
        assert_eq!(next.data(), plan.evaluate(&[&out, &b], &l).unwrap().unwrap().data());
        for precision in [Precision::U8, Precision::U16] {
            for strength in [-2.5, 0.0, 7.0] {
                let normal = NormalOutput { strength, repeat: [true, false], green_down: true, height_in_alpha: true, precision };
                let (n, Route::Device(t)) = device.evaluate_to(&plan, &[&a, &b], Some(normal), &l, &|| false).unwrap().unwrap() else {
                    panic!("terminal normal declined")
                };
                let reference = normal.evaluate(&expected, &l).unwrap().unwrap();
                assert_eq!(n.storage_bytes() as u64, t.readback_bytes);
                assert_eq!(n.data(), reference.data());
                assert_eq!(t.readbacks, 1);
                assert_eq!(t.readback_bytes, 4 * 64 * 32 * u64::from(bits(precision) / 8));
                assert_eq!(t.dispatches, ops.len() + 1);
            }
        }
        // Cancel successively at every checkpoint of a real submission, including its bounded wait.
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = AtomicUsize::new(0);
        device
            .evaluate(&plan, &[&a, &b], &l, &|| {
                calls.fetch_add(1, Ordering::Relaxed);
                false
            })
            .unwrap()
            .unwrap();
        for stop in 0..calls.load(Ordering::Relaxed) {
            let at = AtomicUsize::new(0);
            let canceled = device.evaluate(&plan, &[&a, &b], &l, &|| at.fetch_add(1, Ordering::Relaxed) >= stop).unwrap();
            if let Some((image, _)) = canceled {
                assert_eq!(image.data(), expected.data());
            } // A short wait can finish before another poll.
            let (image, Route::Device(stats)) = device.evaluate(&plan, &[&a, &b], &l, &|| false).unwrap().unwrap() else {
                panic!("failed to recover after cancellation")
            };
            assert_eq!(stats.uploaded_bytes, 0);
            assert_eq!(image.data(), expected.data());
        }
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
