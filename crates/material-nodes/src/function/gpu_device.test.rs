//! Runs generated shaders and compares them with the CPU. Without a graphics adapter the comparison is
//! skipped with a note on stderr, unless `WGPU_BACKEND` asks for one.
use super::super::{EvaluationState, compile, compile_pixel};
use super::*;
use craft_material_document::{GraphInstance, GraphPort};
use craft_texture::Image;

/// The host declarations of the crate's README, without the pixel samplers, and an entry point for one call.
/// A division by zero gives a large number, because WGSL does not define it.
const HOST_WGSL: &str = "
@group(0) @binding(0) var<storage, read> parameters: array<vec4f>;
@group(0) @binding(1) var<storage, read_write> output: vec4f;
@group(0) @binding(2) var<storage, read> unorm16: array<f32>;
fn function_divide(numerator: f32, denominator: f32) -> f32 {
    return select(numerator / denominator, 3.0e38, denominator == 0.0);
}
fn function_sqrt(value: f32) -> f32 { return sqrt(value); }
@compute @workgroup_size(1)
fn main() {
    // Keep the table in the pipeline's layout when no image reads it
    let entries = arrayLength(&parameters) + arrayLength(&unorm16);
    output = evaluate_function(vec2f(0.5)) * f32(min(entries, 1u));
}
";

struct Device {
    device: wgpu::Device,
    queue: wgpu::Queue,
    unorm16: wgpu::Buffer,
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
        let table: Vec<u32> = (0..=u16::MAX).map(|n| (f32::from(n) / 65535.0).to_bits()).collect();
        let unorm16 = storage(&device, &queue, &table);
        Some(Self { device, queue, unorm16 })
    }

    fn run(&self, shader: &GpuFunction, inputs: &[Vec<u32>]) -> [f32; 4] {
        assert_eq!(shader.bindings.len(), inputs.len());
        let words: Vec<u32> = std::iter::once([0.0; 4]).chain(shader.uniforms.iter().copied()).flatten().map(f32::to_bits).collect();
        let parameters = storage(&self.device, &self.queue, &words);
        let output = storage(&self.device, &self.queue, &[0; 4]);
        let inputs: Vec<_> = inputs.iter().map(|words| storage(&self.device, &self.queue, words)).collect();
        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(format!("{HOST_WGSL}{}", shader.source).into()),
        });
        let pipeline = self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let entries: Vec<_> = [&parameters, &output, &self.unorm16]
            .into_iter()
            .chain(&inputs)
            .zip(0..)
            .map(|(buffer, binding)| wgpu::BindGroupEntry { binding, resource: buffer.as_entire_binding() })
            .collect();
        let group =
            self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipeline.get_bind_group_layout(0), entries: &entries });
        let result = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: output.size(),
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
        encoder.copy_buffer_to_buffer(&output, 0, &result, 0, output.size());
        self.queue.submit([encoder.finish()]);
        result.slice(..).map_async(wgpu::MapMode::Read, |mapped| mapped.expect("the result can be read"));
        self.device.poll(wgpu::PollType::wait_indefinitely()).expect("the shader finishes");
        let bytes = result.slice(..).get_mapped_range().expect("the result is mapped");
        std::array::from_fn(|i| f32::from_le_bytes(std::array::from_fn(|byte| bytes[4 * i + byte])))
    }
}

fn storage(device: &wgpu::Device, queue: &wgpu::Queue, words: &[u32]) -> wgpu::Buffer {
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    queue.write_buffer(&buffer, 0, &bytes);
    buffer
}

fn value_samples_match_the_cpu(device: &Device) {
    let sources = [
        (OutputFormat::U16, crate::output_precision::apply(Image::gray(8, 8, |x, y| (x * 8 + y) as f32 / 64.0), OutputFormat::U16)),
        (OutputFormat::F32, Image::gray(8, 8, |x, _| if x == 1 { f32::INFINITY } else { 0.5 })),
    ];
    let sources = sources.map(|(format, image)| {
        let texels: Vec<u32> = image.gray_data().unwrap().iter().map(|value| value.to_bits()).collect();
        (format, [Some(image)], texels)
    });

    // The large coordinates hold no half texel. The center read gives the infinite neighbor zero weight.
    let samples = [[0.3, 0.7], [0.0, 1.0], [-0.25, -1.3], [1.45, 0.01], [2_097_152.0, 0.0625], [-2_097_152.0, 0.3]]
        .into_iter()
        .flat_map(|uv| (0..4).map(move |setting| (0, uv, setting)))
        .chain([(1, [0.0625; 2], 1)]);
    for (source, uv, setting) in samples {
        let (format, images, texels) = &sources[source];
        let mut graph = FunctionGraph::input("uv", ValueType::Float2);
        graph.output = Some(graph.add("samplelum", &[graph.output.unwrap()], Some(Value::Int2([0, setting]))));
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [8.0; 2],
            images,
            image_formats: &[*format],
            tile: true,
            variables: &BTreeMap::from([("uv".into(), Value::Float2(uv))]),
        };
        let shader = compile_gpu_function(&graph, 0, &[], &frame, &[Some(([8; 2], Kind::Gray))], &BTreeMap::new(), None).unwrap();
        let Value::Float(cpu) = compile(&graph, 0).unwrap().evaluate(&frame, &mut EvaluationState::default()).unwrap() else {
            panic!("a sampled gray value is a number")
        };
        let gpu = device.run(&shader, std::slice::from_ref(texels))[0];
        assert!((gpu - cpu).abs() < 1.0e-5, "{uv:?}, setting {setting}: {gpu} on the GPU and {cpu} on the CPU");
    }
}

fn a_normalized_vector_flushes_each_square(device: &Device) {
    let mut unit = FunctionGraph::input("v", ValueType::Float2);
    let vector = unit.output.unwrap();
    let squared = unit.add("dot", &[vector, vector], None);
    let length = unit.add("sqrt", &[squared], None);
    let one = unit.add_constant(Value::Float(1.0));
    let ratio = unit.add("div", &[one, length], None);
    unit.output = Some(unit.add("mulscalar", &[vector, ratio], None));
    let mut graph = FunctionGraph::input("direction", ValueType::Float2);
    let normalize = graph.add("instance", &[graph.output.unwrap()], None);
    graph.output = Some(normalize);
    let node = graph.nodes.last_mut().unwrap();
    node.instance = Some(GraphInstance {
        graph: "Direction".into(),
        package: String::new(),
        label: String::new(),
        inputs: vec![GraphPort { identifier: "v".into(), type_code: ValueType::Float2 as u32 }],
        outputs: Vec::new(),
        defaults: BTreeMap::from([("v".into(), Value::Float2([0.0; 2]))]),
    });
    node.source = Some(Ok(Arc::new(unit)));

    let both = |component| pixel(device, &graph, &BTreeMap::from([("direction".into(), Value::Float2([component; 2]))]));
    let (gpu, cpu) = both(0.75);
    assert!((gpu - cpu).abs() < 1.0e-5, "{gpu} on the GPU and {cpu} on the CPU");

    // Each square is below the smallest normal number, and their sum is not
    let (gpu, cpu) = both(0.75 / (1_u64 << 63) as f32);
    assert!(gpu > 1.0 && cpu > 1.0, "{gpu} on the GPU and {cpu} on the CPU");

    let small = graph.add_constant(Value::Float(f32::MIN_POSITIVE));
    let half = graph.add_constant(Value::Float(0.5));
    let x = graph.add("mul", &[small, half], None);
    let y = graph.add("get_float1", &[], Some(Value::Text("y".into())));
    let vector = graph.add("vector2", &[x, y], None);
    graph.nodes.iter_mut().find(|node| node.id == normalize).unwrap().inputs[0] = Some(vector);
    let variables = BTreeMap::from([("y".into(), Value::Float(2.0_f32.powi(-60)))]);
    assert_eq!(pixel(device, &graph, &variables), (0.0, 0.0));
}

fn a_fused_sum_flushes_a_subnormal_factor(device: &Device) {
    let mut graph = FunctionGraph::constant(Value::Float(f32::MIN_POSITIVE));
    let half = graph.add_constant(Value::Float(0.5));
    let subnormal = graph.add("mul", &[graph.output.unwrap(), half], None);
    let gain = graph.add("get_float1", &[], Some(Value::Text("gain".into())));
    let bias = graph.add("get_float1", &[], Some(Value::Text("bias".into())));
    let product = graph.add("mul", &[subnormal, gain], None);
    graph.output = Some(graph.add("add", &[product, bias], None));

    let variables = BTreeMap::from([("gain".into(), Value::Float(2.0_f32.powi(126))), ("bias".into(), Value::Float(0.25))]);
    assert_eq!(pixel(device, &graph, &variables), (0.25, 0.25));
}

/// The first channel of one pixel on the GPU and on the CPU
fn pixel(device: &Device, graph: &FunctionGraph, variables: &BTreeMap<String, Value>) -> (f32, f32) {
    let frame = EvaluationContext {
        scope: FunctionScope::PixelProcessor,
        position: [0.5; 2],
        size: [8.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables,
    };
    let shader = compile_gpu_function(graph, 0, &[], &frame, &[], &BTreeMap::new(), Some(true)).unwrap();
    let cpu = compile_pixel(graph, 0, &[], &frame).unwrap().evaluate_image_pixel(&frame, &mut EvaluationState::default()).unwrap();
    (device.run(&shader, &[])[0], value_type::floats(&cpu).unwrap()[0])
}

// One test, because several wgpu instances on parallel threads can crash a software Vulkan driver
#[test]
fn generated_shaders_give_the_results_of_the_cpu() {
    let Some(device) = Device::open() else { return };
    value_samples_match_the_cpu(&device);
    a_normalized_vector_flushes_each_square(&device);
    a_fused_sum_flushes_a_subnormal_factor(&device);
}
