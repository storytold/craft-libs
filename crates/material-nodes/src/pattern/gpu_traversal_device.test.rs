//! Runs the traversal shader and compares it with the CPU. Without a graphics adapter the comparison is
//! skipped with a note on stderr, unless `WGPU_BACKEND` asks for one.
use super::*;
use crate::function::{EvaluationContext, compile};
use craft_material_document::FunctionGraph;
use craft_texture::Image;

struct Device {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl Device {
    fn open() -> Option<Self> {
        let selected = wgpu::Backends::from_env();
        let backends = selected.unwrap_or(wgpu::Backends::all().difference(wgpu::Backends::GL));
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() });
        let adapter = match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) {
            Ok(adapter) => adapter,
            Err(error) => {
                assert!(selected.is_none(), "WGPU_BACKEND selects {selected:?}, and no adapter was found: {error}");
                eprintln!("{error}: the comparison with the CPU is skipped");
                return None;
            }
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("the adapter opens a device");
        Some(Self { device, queue })
    }

    fn storage(&self, words: &[u32]) -> wgpu::Buffer {
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, &bytes);
        buffer
    }

    /// The header and the records of one dispatch. The only image of the traversal is gray and has the format F32.
    fn run(&self, job: &GpuTraversal<'_>, image: &Image) -> Vec<[u32; TRAVERSAL_WORDS]> {
        let texels: Vec<u32> = image.gray_data().unwrap().iter().map(|value| value.to_bits()).collect();
        let state_words = usize::try_from(job.state_bytes / 4).unwrap() + job.max_records as usize * TRAVERSAL_WORDS;
        let state = self.storage(&vec![0; state_words]);
        // The offset, the width, the height and the number of channels of the image
        let descriptor = self.storage(&[0, image.width(), image.height(), 1]);
        let buffers = [self.storage(job.constants.as_flattened()), state.clone(), self.storage(&texels), descriptor];
        let module =
            self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl((&*job.source).into()) });
        let pipeline = self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("traverse"),
            compilation_options: Default::default(),
            cache: None,
        });
        let entries: Vec<_> =
            buffers.iter().zip(0..).map(|(buffer, binding)| wgpu::BindGroupEntry { binding, resource: buffer.as_entire_binding() }).collect();
        let group =
            self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipeline.get_bind_group_layout(0), entries: &entries });
        let size = u64::from(job.max_records) * size_of::<[u32; TRAVERSAL_WORDS]>() as u64;
        let result = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&state, 0, &result, 0, size);
        self.queue.submit([encoder.finish()]);
        result.slice(..).map_async(wgpu::MapMode::Read, |mapped| mapped.expect("the result can be read"));
        self.device.poll(wgpu::PollType::wait_indefinitely()).expect("the shader finishes");
        let bytes = result.slice(..).get_mapped_range().expect("the result is mapped");
        let word = |at: usize| u32::from_le_bytes(std::array::from_fn(|byte| bytes[4 * at + byte]));
        (0..job.max_records as usize).map(|record| std::array::from_fn(|i| word(record * TRAVERSAL_WORDS + i))).collect()
    }
}

#[test]
fn image_reads_of_a_traversal_match_the_cpu() {
    let Some(device) = Device::open() else { return };
    // Three columns, because a power of two hides the rounding of the scaled coordinate
    let images = [None, Some(Image::gray(3, 1, |x, _| [0.25, 0.5, 1.0][x as usize]))];
    let infinite_neighbor = [None, Some(Image::gray(3, 1, |x, _| [0.25, 0.5, f32::INFINITY][x as usize]))];

    // The large coordinates hold no half texel. The center read gives the infinite neighbor zero weight.
    let samples = [0.3, 1.0, -0.25, -1.0, 4_194_304.0, -4_194_304.0, 1.0e20, f32::MAX]
        .into_iter()
        .flat_map(|u| {
            let images = &images;
            (0..4).map(move |setting| (images, u, setting))
        })
        .chain([(&infinite_neighbor, 0.5, 1)]);
    for (images, u, setting) in samples {
        let context = CookContext {
            w: 8,
            h: 8,
            seed: 0,
            format: OutputFormat::F32,
            input_formats: &[OutputFormat::F32; 2],
            tile: true,
            inputs: images,
            params: &BTreeMap::new(),
            resource: &|_| None,
            vars: &BTreeMap::new(),
        };
        let frame = EvaluationContext {
            scope: FunctionScope::FxMap,
            position: [0.5; 2],
            size: [8.0; 2],
            images: &images[1..],
            image_formats: &[OutputFormat::F32],
            tile: true,
            variables: &BTreeMap::new(),
        };

        let mut opacity = FunctionGraph::default();
        let uv = opacity.add_constant(Value::Float2([u, 0.5]));
        opacity.output = Some(opacity.add("samplelum", &[uv], Some(Value::Int2([0, setting]))));
        let program = compile(&opacity, 0).unwrap();
        let Value::Float(cpu) = program.evaluate(&frame, &mut EvaluationState::default()).unwrap() else {
            panic!("a sampled gray value is a number")
        };

        let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
        let node = &mut graph.nodes[0];
        node.parameters.insert("patterntype".into(), Value::Int(2));
        node.parameters.insert("opacity".into(), Value::Function(Box::new(opacity)));
        let functions = BTreeMap::from([((node.id, "opacity"), (program, BTreeMap::new()))]);
        let fixed_switches = Default::default();
        let options = TraversalOptions {
            functions: &functions,
            fixed_switches: &fixed_switches,
            opacity_depth: 0,
            separate_children: false,
            bound_draw: false,
        };
        let job = plan(&context, &graph, &options, 32, &[]).unwrap();
        let records = device.run(&job, images[1].as_ref().unwrap());

        assert_eq!(records[0][..2], [1, 1], "{u}, setting {setting}: one completed visit");
        let gpu = decode(records[1]).color[3];
        assert!((gpu - cpu).abs() < 1.0e-5, "{u}, setting {setting}: {gpu} on the GPU and {cpu} on the CPU");
    }
}
