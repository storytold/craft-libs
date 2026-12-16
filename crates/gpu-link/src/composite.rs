//! Place one finished foreground over the current video. The host never
//! evaluates a composition or interprets its layers.
use crate::effects::init_resource;

pub(super) struct Composite {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    sizes: wgpu::Buffer,
}

impl Composite {
    pub(super) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Self, String> {
        init_resource(device, "finished image pipeline", || {
            let label = Some("finished image");
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label,
                source: wgpu::ShaderSource::Wgsl(include_str!("composite.wgsl").into()),
            });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label,
                layout: None,
                module: &module,
                entry_point: Some("over"),
                compilation_options: Default::default(),
                cache: None,
            });
            let sizes = device.create_buffer(&wgpu::BufferDescriptor {
                label,
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            Self { device: device.clone(), queue: queue.clone(), pipeline, sizes }
        })
    }

    pub(super) fn submit(
        &self,
        buffers: [&wgpu::Buffer; 3],
        dimensions: [u32; 4],
        timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) -> Result<wgpu::SubmissionIndex, String> {
        let [video, picture, out] = buffers;
        init_resource(&self.device, "finished image composite", || {
            let label = Some("finished image");
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label,
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.sizes.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: video.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: picture.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: out.as_entire_binding() },
                ],
            });
            self.queue.write_buffer(&self.sizes, 0, bytemuck::cast_slice(&dimensions));
            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label, timestamp_writes });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.dispatch_workgroups(dimensions[0].div_ceil(16), dimensions[1].div_ceil(16), 1);
            }
            self.queue.submit([encoder.finish()])
        })
    }
}
