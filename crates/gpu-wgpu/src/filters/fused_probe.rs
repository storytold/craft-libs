//! Test the arithmetic actually produced by the driver before routing fractional filters to it.
use super::initialized_buffer;
use craft_gpu_device::DeviceHealth;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};
use wgpu::BufferUsages as Usage;

const TIMEOUT: Duration = Duration::from_secs(5);

pub(super) fn matches_host(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    health: &DeviceHealth,
    pending: &mut Option<wgpu::SubmissionIndex>,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Option<bool> {
    if cancelled() {
        return None;
    }
    let started = Instant::now();
    // A canceled cook can leave its probe on the shared display queue. Do not
    // allocate another probe until that submission completes, and do not mark a
    // healthy device lost just because this optional check exceeded its budget.
    if let Some(index) = pending.as_ref() {
        if !health.wait_with_check(device, index.clone(), || !cancelled() && started.elapsed() < TIMEOUT) {
            return None;
        }
        *pending = None;
        if cancelled() || started.elapsed() >= TIMEOUT {
            return None;
        }
    }
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let allocation = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let result = probe(device, queue, health, pending, started, cancelled);
    let errors = [pollster::block_on(allocation.pop()), pollster::block_on(validation.pop()), pollster::block_on(internal.pop())];
    if errors.iter().any(Option::is_some) { None } else { result }
}

fn probe(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    health: &DeviceHealth,
    pending: &mut Option<wgpu::SubmissionIndex>,
    started: Instant,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Option<bool> {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Filter arithmetic probe"),
        source: wgpu::ShaderSource::Wgsl(
            "@group(0) @binding(0) var<storage,read_write> v: array<f32>;
            @compute @workgroup_size(1) fn probe() { v[3] = fma(v[0],v[1],v[2]); }"
                .into(),
        ),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("Filter arithmetic probe"),
        layout: None,
        module: &shader,
        entry_point: Some("probe"),
        compilation_options: Default::default(),
        cache: None,
    });
    // The exact product differs from one by 2^-46, which disappears if the product is rounded first.
    let inputs = [1.0 + f32::EPSILON, 1.0 - f32::EPSILON, -1.0, 0.0];
    let expected = inputs[0].mul_add(inputs[1], inputs[2]);
    let values = initialized_buffer(device, "Filter arithmetic inputs", Usage::STORAGE | Usage::COPY_SRC, bytemuck::cast_slice(&inputs))?;
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: values.as_entire_binding() }],
    });
    let result =
        device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 4, usage: Usage::MAP_READ | Usage::COPY_DST, mapped_at_creation: false });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&values, 12, &result, 0, 4);
    if cancelled() || started.elapsed() >= TIMEOUT {
        return None;
    }
    let index = queue.submit([encoder.finish()]);
    *pending = Some(index.clone());
    let (tx, rx) = mpsc::sync_channel(1);
    let slice = result.slice(..);
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    if !health.wait_with_check(device, index, || !cancelled() && started.elapsed() < TIMEOUT) {
        return None;
    }
    *pending = None;
    super::mapped_before(&rx, started, TIMEOUT, cancelled)?;
    let observed = f32::from_le_bytes(slice.get_mapped_range().ok()?.as_ref().try_into().ok()?);
    result.unmap();
    Some(observed.to_bits() == expected.to_bits())
}
