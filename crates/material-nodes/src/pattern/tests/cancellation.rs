use super::partial_device::drawn;
use super::probe::Probe;
use crate::atomic::{BlurAxis, BlurExecution, BlurExecutor, MaterialImage, MaterialPlane};
use crate::pattern::{GpuRaster, GpuTraversal, ResidentQuadrants};
use crate::{CookContext, find, resolve_params};
use craft_material_document::{FunctionGraph, OutputFormat, PatternGraph, PatternNodeKind, Value};
use craft_texture::{Image, Kind};
use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Cancels the cook when it reads the image.
struct CancelOnRead {
    cancel: Arc<AtomicBool>,
    readable: bool,
}

impl MaterialPlane for CancelOnRead {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn download(&self) -> Option<Image> {
        self.cancel.store(true, Ordering::Relaxed);
        self.readable.then(|| Image::gray(8, 8, |_, _| 0.5))
    }

    fn bytes(&self) -> u64 {
        8 * 8 * 4
    }
}

/// Cook on the CPU with an image that cancels on read.
fn cook(graph: &PatternGraph, port: usize, cancelable: bool, readable: bool) -> Result<(), String> {
    let values = BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(graph.clone()))), ("color_mode".into(), Value::Bool(false))]);
    let params = resolve_params(find("fx_map").unwrap(), &values);
    let context = CookContext {
        w: 8,
        h: 8,
        seed: 0,
        format: OutputFormat::F32,
        input_formats: &[],
        tile: true,
        inputs: &[],
        params: &params,
        resource: &|_| None,
        vars: &BTreeMap::new(),
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let image = MaterialImage::new([8, 8], Kind::Gray, OutputFormat::F32, Arc::new(CancelOnRead { cancel: cancel.clone(), readable }), || None);
    let mut inputs = [None; 2];
    inputs[port] = Some(&image);
    let result = super::super::cook_with_material_inputs(&context, &[], false, OutputFormat::F32, &inputs, None, cancelable.then_some(&*cancel));
    assert!(cancel.load(Ordering::Relaxed), "the image was not read");
    result.map(|_| ())
}

#[test]
fn drawing_stops_when_the_cook_is_canceled() {
    // No stamp over a background, a shape over a background, and an image as the only stamp
    for (pattern, port) in [(0, 0), (2, 0), (256, 1)] {
        let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
        graph.nodes[0].parameters.insert("patterntype".into(), Value::Int(pattern));

        assert_eq!(cook(&graph, port, false, true), Ok(()), "pattern {pattern}");
        assert_eq!(cook(&graph, port, true, true), Err("cook canceled".into()), "pattern {pattern}");
    }
}

/// Draws a pattern while the cook is canceled.
#[derive(Default)]
struct CancelOnDraw(AtomicBool);

impl CancelOnDraw {
    fn draw(&self) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        self.0.store(true, Ordering::Relaxed);
        Some(drawn())
    }
}

impl BlurExecutor for CancelOnDraw {
    fn execute(&self, _: &Image, _: &[BlurAxis], _: OutputFormat, _: Option<&AtomicBool>) -> Option<(Image, BlurExecution)> {
        None
    }

    fn fx_map(&self, _: &GpuRaster<'_>, _: OutputFormat, _: Option<&AtomicBool>) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        self.draw()
    }

    fn fx_map_resident(
        &self,
        _: &GpuTraversal<'_>,
        _: &ResidentQuadrants,
        _: OutputFormat,
        _: Option<&AtomicBool>,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        self.draw()
    }
}

#[test]
fn an_image_that_the_device_finishes_after_the_cancellation_is_an_error() {
    let mut stamp = PatternGraph::with_root(PatternNodeKind::Quadrant);
    stamp.nodes[0].parameters.insert("patterntype".into(), Value::Int(2));
    let mut tree = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let child = tree.add(PatternNodeKind::Quadrant).unwrap();
    tree.nodes[0].children.fill(Some(child));
    tree.nodes[1].parameters.insert("patterntype".into(), Value::Int(2));

    // The CPU places the only stamp of the first graph. The device places and draws the second one
    for graph in [stamp, tree] {
        let values = BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(graph))), ("color_mode".into(), Value::Bool(false))]);
        let params = resolve_params(find("fx_map").unwrap(), &values);
        let context = CookContext {
            w: 64,
            h: 64,
            seed: 0,
            format: OutputFormat::F32,
            input_formats: &[],
            tile: true,
            inputs: &[],
            params: &params,
            resource: &|_| None,
            vars: &BTreeMap::new(),
        };
        for cancelable in [false, true] {
            let device = CancelOnDraw::default();
            let cancel = cancelable.then_some(&device.0);
            let result = crate::pattern::cook_with_material_inputs(&context, &[], false, OutputFormat::F32, &[], Some(&device), cancel);

            assert!(device.0.load(Ordering::Relaxed), "the device drew nothing");
            assert_eq!(result.err(), cancelable.then(|| "cook canceled".into()));
        }
    }
}

#[test]
fn a_cook_canceled_before_start_skips_compilation_and_device_work() {
    struct UnusedExecutor;

    impl BlurExecutor for UnusedExecutor {
        fn execute(&self, _: &Image, _: &[BlurAxis], _: OutputFormat, _: Option<&AtomicBool>) -> Option<(Image, BlurExecution)> {
            panic!("the canceled cook called the executor");
        }

        fn fx_map_traversal(
            &self,
            _: &GpuTraversal<'_>,
            _: Option<&AtomicBool>,
        ) -> Option<(Vec<[u32; crate::pattern::TRAVERSAL_WORDS]>, BlurExecution)> {
            panic!("the canceled cook called the executor");
        }

        fn require_fx_map_gpu(&self) -> bool {
            panic!("the canceled cook called the executor");
        }
    }

    let mut shape = FunctionGraph::default();
    let uv = shape.add_constant(Value::Float2([0.5; 2]));
    let sample = shape.add("samplelum", &[uv], Some(Value::Int2([0, 1])));
    shape.output = Some(shape.add("toint1", &[sample], None));
    let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
    graph.nodes[0].parameters.insert("patterntype".into(), Value::Function(Box::new(shape)));
    graph.nodes[0]
        .parameters
        .insert("opacity".into(), Value::Function(Box::new(FunctionGraph::input("amount", craft_material_document::ValueType::Float))));
    let mut invalid = graph.clone();
    invalid.nodes[0].parameters.insert("patternrotation".into(), Value::Function(Box::default()));

    let probe = Arc::new(Probe(Some(2.0), Default::default()));
    let format = OutputFormat::F32;
    let image = MaterialImage::new([8, 8], Kind::Gray, format, probe.clone(), || None);
    let vars = BTreeMap::from([("amount".into(), Value::Float(1.0))]);
    let cancel = AtomicBool::new(true);
    for graph in [graph, invalid] {
        let params = resolve_params(find("fx_map").unwrap(), &BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(graph)))]));
        let context = CookContext {
            w: 8,
            h: 8,
            seed: 0,
            format,
            input_formats: &[format; 2],
            tile: true,
            inputs: &[],
            params: &params,
            resource: &|_| None,
            vars: &vars,
        };
        let result =
            crate::pattern::cook_with_material_inputs(&context, &[], false, format, &[None, Some(&image)], Some(&UnusedExecutor), Some(&cancel));
        assert_eq!(result.err().as_deref(), Some("cook canceled"));
        assert_eq!(probe.1.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn placement_stops_when_the_cook_is_canceled() {
    let mut opacity = FunctionGraph::default();
    let uv = opacity.add_constant(Value::Float2([0.25, 0.75]));
    opacity.output = Some(opacity.add("samplelum", &[uv], Some(Value::Int2([0, 0]))));

    // The root reads the image. The iterations below it are more than a cook may run
    let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let iterations = graph.add(PatternNodeKind::Iterate).unwrap();
    let leaf = graph.add(PatternNodeKind::Quadrant).unwrap();
    graph.nodes[0].children[0] = Some(iterations);
    graph.nodes[0].parameters.insert("patterntype".into(), Value::Int(2));
    graph.nodes[0].parameters.insert("opacity".into(), Value::Function(Box::new(opacity)));
    graph.nodes[1].children[1] = Some(leaf);
    graph.nodes[1].parameters.insert("numberadded".into(), Value::Int(i32::MAX));
    graph.nodes[2].parameters.insert("patterntype".into(), Value::Int(2));

    assert_eq!(cook(&graph, 1, false, true), Err("pattern iteration count exceeds the execution budget".into()));
    assert_eq!(cook(&graph, 1, true, true), Err("cook canceled".into()));
}

#[test]
fn cancellation_takes_precedence_over_a_failed_device_read() {
    let mut sample = FunctionGraph::default();
    let uv = sample.add_constant(Value::Float2([0.25, 0.75]));
    sample.output = Some(sample.add("samplelum", &[uv], Some(Value::Int2([0, 0]))));

    for (pattern, port, property_reads_image, error) in [
        (0, 0, false, "pattern background could not be read"),
        (256, 1, false, "pattern input could not be read"),
        (2, 1, true, "pattern input could not be read"),
    ] {
        let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
        graph.nodes[0].parameters.insert("patterntype".into(), Value::Int(pattern));
        if property_reads_image {
            graph.nodes[0].parameters.insert("opacity".into(), Value::Function(Box::new(sample.clone())));
        }
        let failure = cook(&graph, port, false, false).unwrap_err();
        assert!(failure.contains(error), "{failure}");
        assert_eq!(cook(&graph, port, true, false), Err("cook canceled".into()));
    }
}

#[test]
fn a_failed_accumulator_read_reports_cancellation() {
    use crate::pattern::{pattern_inputs::PatternInputs, raster};

    let params = BTreeMap::new();
    let context = CookContext {
        w: 8,
        h: 8,
        seed: 0,
        format: OutputFormat::F32,
        input_formats: &[],
        tile: false,
        inputs: &[],
        params: &params,
        resource: &|_| None,
        vars: &BTreeMap::new(),
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let inputs =
        PatternInputs { context: &context, base_level_only: &[], background: None, device_inputs: &[], executor: None, cancel: Some(&cancel) };
    let mut work = raster::RasterWork::new(8, 8);
    work.device_background = Some(Arc::new(MaterialImage::new(
        [8, 8],
        Kind::Gray,
        OutputFormat::F32,
        Arc::new(CancelOnRead { cancel: cancel.clone(), readable: false }),
        || None,
    )));
    let result = raster::render(&inputs, &[], &Ok(vec![1.0]), false, false, &mut work);
    assert_eq!(result.unwrap_err(), "cook canceled");
}
