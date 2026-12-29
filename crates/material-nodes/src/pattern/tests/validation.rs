use super::partial_device::drawn;
use super::*;
use crate::atomic::{BlurAxis, BlurExecution, BlurExecutor, MaterialImage, MaterialPlane};
use crate::pattern::{GpuRaster, GpuTraversal, TRAVERSAL_WORDS};
use craft_material_document::{OutputFormat, ValueType};
use craft_texture::{Image, Kind};
use std::sync::{Arc, atomic::AtomicBool};

fn context(params: &BTreeMap<String, Value>) -> CookContext<'_> {
    static VARS: BTreeMap<String, Value> = BTreeMap::new();
    CookContext {
        w: 8,
        h: 8,
        seed: 0,
        format: OutputFormat::F32,
        input_formats: &[],
        tile: false,
        inputs: &[],
        params,
        resource: &|_| None,
        vars: &VARS,
    }
}

fn params(graph: PatternGraph) -> BTreeMap<String, Value> {
    resolve_params(
        find("fx_map").unwrap(),
        &BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(graph))), ("color_mode".into(), Value::Bool(false))]),
    )
}

fn constant(value: Value) -> Value {
    Value::Function(Box::new(FunctionGraph::constant(value)))
}

#[test]
fn properties_report_incompatible_authored_and_computed_values() {
    let float_vector = Value::Float2([1.0; 2]);
    let bad_scalar = Value::Int2([1; 2]);
    for (kind, property, value) in [
        (PatternNodeKind::Iterate, "numberadded", float_vector.clone()),
        (PatternNodeKind::Iterate, "randomseed", float_vector.clone()),
        (PatternNodeKind::Iterate, "randominherited", float_vector.clone()),
        (PatternNodeKind::Switch, "switch", float_vector.clone()),
        (PatternNodeKind::Quadrant, "patterntype", float_vector.clone()),
        (PatternNodeKind::Quadrant, "opacity", Value::Bool(true)),
        (PatternNodeKind::Quadrant, "branchoffset", Value::Bool(true)),
        (PatternNodeKind::Quadrant, "frameoffset", Value::Bool(true)),
        (PatternNodeKind::Quadrant, "patternsize", Value::Bool(true)),
        (PatternNodeKind::Quadrant, "patternrotation", bad_scalar.clone()),
        (PatternNodeKind::Quadrant, "patternsuppl", bad_scalar),
        (PatternNodeKind::Quadrant, "blendingmode", float_vector.clone()),
        (PatternNodeKind::Quadrant, "imagefiltering", float_vector.clone()),
        (PatternNodeKind::Quadrant, "imagepremul", float_vector.clone()),
        (PatternNodeKind::Quadrant, "imageindex", float_vector),
    ] {
        for value in [value.clone(), constant(value)] {
            let mut graph = PatternGraph::with_root(kind);
            if kind == PatternNodeKind::Quadrant {
                graph.nodes[0].parameters.insert("patterntype".into(), Value::Int(1));
            }
            graph.nodes[0].parameters.insert(property.into(), value);
            let error = super::cook(graph).unwrap_err();
            assert!(error.contains(property), "{property}: {error}");
        }
    }
}

#[test]
fn iteration_uses_its_default_when_missing_or_unbound_and_rounds_convertible_values() {
    let mut graph = PatternGraph::with_root(PatternNodeKind::Iterate);
    let leaf = graph.add(PatternNodeKind::Quadrant).unwrap();
    graph.nodes[0].children[1] = Some(leaf);
    graph.nodes[1].parameters.insert("patterntype".into(), Value::Int(2));
    let default = super::cook(graph.clone()).unwrap().remove(0);
    assert!(default.data().iter().any(|&sample| sample > 0.0));

    for value in [Value::Function(Box::new(FunctionGraph::input("missing", ValueType::Float2))), constant(Value::Float(0.75)), Value::Int2([1, 0])] {
        graph.nodes[0].parameters.insert("numberadded".into(), value);
        assert_eq!(super::cook(graph.clone()).unwrap().remove(0), default);
    }
}

#[test]
fn authored_and_computed_negative_iteration_counts_are_errors() {
    for value in [Value::Int(-1), constant(Value::Int(-1))] {
        let mut graph = PatternGraph::with_root(PatternNodeKind::Iterate);
        graph.nodes[0].parameters.insert("numberadded".into(), value);
        assert_eq!(super::cook(graph).unwrap_err(), "iteration count cannot be negative");
    }
}

#[test]
fn nonfinite_roughness_is_rejected_for_cpu_and_resident_patterns() {
    for kind in [PatternNodeKind::Quadrant, PatternNodeKind::Iterate] {
        let mut graph = PatternGraph::with_root(kind);
        let child = graph.add(PatternNodeKind::Quadrant).unwrap();
        graph.nodes[0].children[usize::from(kind == PatternNodeKind::Iterate)] = Some(child);
        graph.nodes[1].parameters.insert("patterntype".into(), Value::Int(2));
        let resident = |context: &CookContext<'_>| {
            if kind == PatternNodeKind::Quadrant {
                super::super::resident_quadrants::parameters(context, &graph, 1, false).is_some()
            } else {
                super::super::resident_iterations::parameters(context, &graph, &[], &[], &[]).is_some()
            }
        };
        let mut params = params(graph.clone());
        assert!(resident(&context(&params)));
        for roughness in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            params.insert("roughness".into(), Value::Float(roughness));
            let context = context(&params);
            assert!(!resident(&context));
            let error = crate::pattern::cook(&context).unwrap_err();
            assert_eq!(error, "pattern roughness must be finite and nonnegative");
            let result =
                crate::pattern::cook_with_material_inputs(&context, &[], false, context.format, &[], Some(&super::unavailable::Unavailable), None);
            assert_eq!(result.err().as_deref(), Some(error.as_str()));
        }
    }
}

struct TraversalReply {
    records: Vec<[u32; TRAVERSAL_WORDS]>,
    required: bool,
}

impl BlurExecutor for TraversalReply {
    fn execute(&self, _: &Image, _: &[BlurAxis], _: OutputFormat, _: Option<&AtomicBool>) -> Option<(Image, BlurExecution)> {
        None
    }

    fn fx_map_traversal(&self, _: &GpuTraversal<'_>, _: Option<&AtomicBool>) -> Option<(Vec<[u32; TRAVERSAL_WORDS]>, BlurExecution)> {
        Some((self.records.clone(), drawn().1))
    }

    fn require_fx_map_gpu(&self) -> bool {
        self.required
    }
}

#[test]
fn malformed_traversal_replies_fail_required_cooks_and_replay_optional_cooks() {
    let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let child = graph.add(PatternNodeKind::Quadrant).unwrap();
    graph.nodes[0].children[0] = Some(child);
    graph.nodes[1].parameters.insert("patterntype".into(), Value::Int(2));
    let params = params(graph);
    let context = context(&params);
    let cpu = crate::pattern::cook(&context).unwrap().remove(0);
    assert!(cpu.data().iter().any(|&sample| sample > 0.0));

    let header = |count, status| {
        let mut record = [0; TRAVERSAL_WORDS];
        record[..2].copy_from_slice(&[count, status]);
        record
    };
    let mut invalid_node = [0; TRAVERSAL_WORDS];
    invalid_node[15] = 3 << 1;
    for (records, error) in [
        (vec![], "missing pattern GPU traversal header"),
        (vec![header(0, 2)], "incomplete pattern GPU traversal"),
        (vec![header(1, 1)], "incomplete pattern GPU traversal"),
        (vec![header(1, 1), invalid_node], "invalid pattern GPU visit"),
    ] {
        let mut executor = TraversalReply { records, required: true };
        let cook =
            |executor: &TraversalReply| crate::pattern::cook_with_material_inputs(&context, &[], false, context.format, &[], Some(executor), None);
        assert_eq!(cook(&executor).err().as_deref(), Some(error));
        executor.required = false;
        let (image, _, execution) = cook(&executor).unwrap();
        assert!(execution.is_none());
        assert_eq!(image.into_host().unwrap(), cpu);
    }
}

struct RasterReply {
    formats: Vec<OutputFormat>,
    resize_format: OutputFormat,
}

impl BlurExecutor for RasterReply {
    fn execute(&self, _: &Image, _: &[BlurAxis], _: OutputFormat, _: Option<&AtomicBool>) -> Option<(Image, BlurExecution)> {
        None
    }

    fn fx_map(&self, raster: &GpuRaster<'_>, _: OutputFormat, _: Option<&AtomicBool>) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        assert_eq!(raster.input_formats, self.formats);
        assert_eq!(raster.resize_format, self.resize_format);
        Some(drawn())
    }
}

#[test]
fn a_connected_bitmap_requires_a_supported_filter_on_either_raster_path() {
    for (filter, size) in [(-1, 1.0), (3, 1.0), (-1, 0.0), (3, 0.0)] {
        let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
        graph.nodes[0].parameters.insert("patterntype".into(), Value::Int(1));
        graph.nodes[0].parameters.insert("imagefiltering".into(), Value::Int(filter));
        graph.nodes[0].parameters.insert("patternsize".into(), Value::Float2([size; 2]));
        let params = params(graph);
        let inputs = [None, Some(Image::gray(8, 8, |_, _| 0.5))];
        let context = CookContext { inputs: &inputs, ..context(&params) };
        let executor = RasterReply { formats: Vec::new(), resize_format: context.format };
        for executor in [None, Some(&executor as &dyn BlurExecutor)] {
            let result = crate::pattern::cook_with_executor(&context, &[], false, context.format, None, executor, None);
            assert_eq!(result.err().as_deref(), Some(format!("unsupported pattern imagefiltering {filter}").as_str()));
        }

        let disconnected = CookContext { inputs: &[], ..context };
        assert!(crate::pattern::cook(&disconnected).is_ok());
    }
}

#[test]
fn device_background_and_bitmap_supply_missing_formats_to_the_rasterizer() {
    let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
    graph.nodes[0].parameters.insert("patterntype".into(), Value::Int(1));
    let params = params(graph);
    let context = CookContext { format: OutputFormat::U8, ..context(&params) };
    let background = MaterialImage::new([4; 2], Kind::Gray, OutputFormat::F16, Arc::new(super::unreadable::Unreadable), || None);
    let bitmap = MaterialImage::new([8; 2], Kind::Gray, OutputFormat::F32, Arc::new(super::unreadable::Unreadable), || None);
    let executor = RasterReply { formats: vec![background.format, bitmap.format], resize_format: OutputFormat::F16 };

    let (_, _, execution) =
        crate::pattern::cook_with_material_inputs(&context, &[], false, context.format, &[Some(&background), Some(&bitmap)], Some(&executor), None)
            .unwrap();
    assert!(execution.is_some());

    let inputs = [Some(Image::gray(4, 4, |_, _| 0.5)), None];
    let context = CookContext { inputs: &inputs, ..context };
    let executor = RasterReply { formats: vec![OutputFormat::F32, bitmap.format], resize_format: OutputFormat::F32 };
    let (_, _, execution) =
        crate::pattern::cook_with_material_inputs(&context, &[], false, context.format, &[None, Some(&bitmap)], Some(&executor), None).unwrap();
    assert!(execution.is_some());
}

#[test]
fn cpu_rasterization_uses_the_format_of_a_downloaded_input() {
    let source = Image::gray(2, 2, |x, _| 0.5 + x as f32 / 2048.0);
    for (pattern, port) in [(0, 0), (1, 1)] {
        let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
        graph.nodes[0].parameters.insert("patterntype".into(), Value::Int(pattern));
        graph.nodes[0].parameters.insert("imagefiltering".into(), Value::Int(1));
        let params = params(graph);
        let context = CookContext { w: 1, h: 1, ..context(&params) };
        let replica = source.clone();
        let plane = MaterialImage::new([2; 2], Kind::Gray, OutputFormat::F16, Arc::new(super::unreadable::Unreadable), move || Some(replica));
        let mut device = [None; 2];
        device[port] = Some(&plane);
        let (image, _, _) = crate::pattern::cook_with_material_inputs(&context, &[], false, context.format, &device, None, None).unwrap();

        let mut host = [None, None];
        host[port] = Some(source.clone());
        let reference = CookContext { inputs: &host, input_formats: &[OutputFormat::F16; 2], ..context };
        let expected = crate::pattern::cook(&reference).unwrap().remove(0);
        let full_precision = CookContext { input_formats: &[OutputFormat::F32; 2], ..reference };
        assert_ne!(crate::pattern::cook(&full_precision).unwrap().remove(0), expected);
        assert_eq!(image.into_host().unwrap(), expected);
    }
}
