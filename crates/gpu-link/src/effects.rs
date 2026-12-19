//! Point effects on two caller-owned storage buffers. No texture staging or pixel mapping.
//!
//! Adapted from the EffectCraft GPU prototype at 26c53fefd. The buffer pass, parameter
//! encoding, native error scopes and curve parameters originate in crates/gpu/src/
//! buffer_effects.rs, context.rs and effects.rs. The stage takes evaluated settings
//! and knows nothing about application projects or frame scheduling.

use crate::BufferEffect;

// Only the two live export lanes (or two monitor sizes) need to stay bound.
// The exact byte span matters when a reduced picture reuses a full-size slot.
struct ImageBinding {
    input: wgpu::Buffer,
    output: wgpu::Buffer,
    bytes: u64,
    group: wgpu::BindGroup,
}

/// A reusable pipeline for linear, premultiplied RGBA32F images on a shared device.
/// The caller owns synchronization with external producers and consumers.
pub struct BufferEffects {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    images: std::collections::VecDeque<ImageBinding>,
}

impl BufferEffects {
    /// Compile the compositor's point functions once on the caller's device and its queue.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Self, String> {
        let module = init_resource(device, "buffer effects shader", || {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("buffer effects"),
                source: wgpu::ShaderSource::Wgsl(include_str!("effects.wgsl").into()),
            })
        })?;
        let pipeline = init_resource(device, "buffer effects", || {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("link buffer effects"),
                layout: None,
                module: &module,
                entry_point: Some("buffer_effects"),
                compilation_options: Default::default(),
                cache: None,
            })
        })?;
        let layout = init_resource(device, "buffer effects layout", || pipeline.get_bind_group_layout(0))?;
        let params = init_resource(device, "buffer effects settings", || {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("buffer effects settings"),
                size: PARAM_BYTES as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        })?;
        Ok(Self { device: device.clone(), queue: queue.clone(), pipeline, layout, params, images: std::collections::VecDeque::with_capacity(2) })
    }

    /// Apply up to 12 effects in slice order. An empty stack copies the input.
    ///
    /// Both buffers must be distinct, unmapped, on this device and have STORAGE usage.
    /// Each starts with `width * height` contiguous pixels at offset zero, without row padding.
    /// The caller can reuse buffers in queue order. The returned submission is asynchronous.
    pub fn apply(
        &mut self,
        input: &wgpu::Buffer,
        output: &wgpu::Buffer,
        width: u32,
        height: u32,
        effects: &[BufferEffect],
    ) -> Result<wgpu::SubmissionIndex, String> {
        self.apply_with_timestamps(input, output, width, height, effects, None)
    }

    /// Like [Self::apply], optionally writing timestamps for this compute pass.
    /// The caller owns the query set and resolves it after this submission, in queue order.
    /// Timestamp writes require the device's TIMESTAMP_QUERY feature.
    pub fn apply_with_timestamps(
        &mut self,
        input: &wgpu::Buffer,
        output: &wgpu::Buffer,
        width: u32,
        height: u32,
        effects: &[BufferEffect],
        timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) -> Result<wgpu::SubmissionIndex, String> {
        let pixels = width.checked_mul(height).filter(|n| *n > 0).ok_or("invalid buffer image dimensions")?;
        let bytes = u64::from(pixels) * 16;
        let limits = self.device.limits();
        let (x, y) = (width.div_ceil(16), height.div_ceil(16));
        if bytes > limits.max_storage_buffer_binding_size || x.max(y) > limits.max_compute_workgroups_per_dimension {
            return Err("buffer image exceeds the device's compute limits".into());
        }
        if input == output {
            return Err("buffer effects require distinct input and output".into());
        }
        for buffer in [input, output] {
            if buffer.size() < bytes || !buffer.usage().contains(wgpu::BufferUsages::STORAGE) {
                return Err(format!("buffer effects require STORAGE buffers of at least {bytes} bytes"));
            }
        }
        let mut p = Params::default();
        if effects.len() > p.f.len() {
            return Err("too many effects for one buffer pass".into());
        }
        p.u[0] = [width, height, effects.len() as u32, 0];
        // The three remaining u32 vectors hold one mode per parameter vector. Brightness
        // uses 0..=2. RGB Invert keeps the compositor's operation number 6.
        for (i, effect) in effects.iter().copied().enumerate() {
            let (mode, settings) = match effect {
                BufferEffect::InvertRgb { mix } if (0.0..=1.0).contains(&mix) => (6, [mix, 0.0, 0.0, 0.0]),
                BufferEffect::BrightnessContrast { brightness, contrast, legacy }
                    if (-150.0..=150.0).contains(&brightness) && (-100.0..=100.0).contains(&contrast) =>
                {
                    brightness_contrast(brightness, contrast, legacy)
                }
                _ => return Err(format!("invalid buffer effect settings at index {i}")),
            };
            p.u[1 + i / 4][i % 4] = mode;
            p.f[i] = settings;
        }

        // Mutable access serializes each write and its corresponding submit.
        // Timestamps and image data remain independent of parameter updates.
        let hit = self.images.iter().position(|b| b.input == *input && b.output == *output && b.bytes == bytes);
        if let Some(i) = hit {
            self.images.swap(0, i);
        } else {
            let group = init_resource(&self.device, "buffer effects bindings", || {
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("link buffer effects"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: input,
                                offset: 0,
                                size: wgpu::BufferSize::new(bytes),
                            }),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: output,
                                offset: 0,
                                size: wgpu::BufferSize::new(bytes),
                            }),
                        },
                    ],
                })
            })?;
            self.images.truncate(1);
            self.images.push_front(ImageBinding { input: input.clone(), output: output.clone(), bytes, group });
        }
        let binding = self.images.front().ok_or("missing effect buffer binding")?;
        init_resource(&self.device, "buffer effects dispatch", || {
            self.queue.write_buffer(&self.params, 0, &p.bytes());
            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("link buffer effects") });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("link buffer effects"), timestamp_writes });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &binding.group, &[]);
                pass.dispatch_workgroups(x, y, 1);
            }
            self.queue.submit([encoder.finish()])
        })
    }
}

// Four u32 vectors followed by twelve f32 vectors, matching the WGSL uniform layout.
const PARAM_BYTES: usize = 16 * 16;
#[derive(Default)]
struct Params {
    u: [[u32; 4]; 4],
    f: [[f32; 4]; 12],
}

impl Params {
    fn bytes(&self) -> [u8; PARAM_BYTES] {
        let mut bytes = [0; PARAM_BYTES];
        let modes = self.u.iter().flatten().copied();
        let values = self.f.iter().flatten().map(|x| x.to_bits());
        for (dst, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(modes.chain(values)) {
            *dst = word.to_le_bytes();
        }
        bytes
    }
}

fn brightness_contrast(brightness: f32, contrast: f32, legacy: bool) -> (u32, [f32; 4]) {
    let br = brightness / 100.0;
    let ct = contrast / 100.0;
    let k = if ct >= 0.0 { 1.0 / (1.0 - ct * 0.99) } else { 1.0 + ct };
    // Mode: 0 = identity, 1 = legacy linear, 2 = tone curves.
    let mode = if br == 0.0 && ct == 0.0 {
        0
    } else if legacy {
        1
    } else {
        2
    };
    (mode, [br, k, ct, 0.0])
}

/// Contain synchronous native initialization errors without replacing the device owner's
/// handlers. Scopes are thread-local with wgpu's enabled `std` feature. The pinned native
/// wgpu-core backend returns an immediately-ready future from pop_error_scope, so these
/// drains do not poll or wait for unrelated submitted GPU work.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn init_resource<T>(device: &wgpu::Device, label: &str, create: impl FnOnce() -> T) -> Result<T, String> {
    let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    // Some native drivers/wgpu paths can still unwind instead of reporting a scoped error.
    // Keep the last-resort guard inside the scopes, then drain every scope even on failure.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(create));
    let validation_error = pollster::block_on(validation.pop());
    let internal_error = pollster::block_on(internal.pop());
    let oom_error = pollster::block_on(oom.pop());
    if let Some(error) = validation_error.or(internal_error).or(oom_error) {
        return Err(format!("GPU {label} failed with {error}"));
    }
    result.map_err(|payload| {
        let reason = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or("native backend panicked");
        format!("GPU {label} failed with {reason}")
    })
}

/// The browser handles asynchronous errors through its normal device callbacks.
#[cfg(target_arch = "wasm32")]
fn init_resource<T>(_device: &wgpu::Device, _label: &str, create: impl FnOnce() -> T) -> Result<T, String> {
    Ok(create())
}
