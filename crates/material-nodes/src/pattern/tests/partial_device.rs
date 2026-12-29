use super::unreadable::Unreadable;
use crate::atomic::{BlurAxis, BlurExecution, BlurExecutor, MaterialPlane};
use crate::pattern::GpuRaster;
use crate::{CookContext, find, resolve_params};
use craft_material_document::{OutputFormat, PatternGraph, PatternNodeKind, Value};
use craft_texture::Image;
use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

/// Draws one batch of stamps, declines the next ones and cannot give the first one back.
#[derive(Default)]
struct OneBatch(AtomicUsize);

impl BlurExecutor for OneBatch {
    fn execute(&self, _: &Image, _: &[BlurAxis], _: OutputFormat, _: Option<&AtomicBool>) -> Option<(Image, BlurExecution)> {
        None
    }

    fn fx_map(&self, _: &GpuRaster<'_>, _: OutputFormat, _: Option<&AtomicBool>) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        if self.0.fetch_add(1, Ordering::Relaxed) > 0 {
            return None;
        }
        Some(drawn())
    }
}

/// The result of a device whose image cannot be read back.
pub(super) fn drawn() -> (Arc<dyn MaterialPlane>, BlurExecution) {
    let execution = BlurExecution {
        adapter: "test".into(),
        dispatches: 1,
        input_upload_bytes: 0,
        reused_input_bytes: 0,
        device_copy_bytes: 0,
        readback_bytes: 0,
        window_uploads: 0,
        setup_ms: 0.0,
        encode_ms: 0.0,
        submit_to_host_ms: 0.0,
        device_pass_ms: None,
    };
    (Arc::new(Unreadable), execution)
}

#[test]
fn stamps_that_the_device_cannot_return_are_drawn_again_on_the_cpu() {
    // Seven levels give 16,384 stamps, more than one batch
    let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
    for parent in 0..7 {
        let child = graph.add(PatternNodeKind::Quadrant).unwrap();
        graph.nodes[parent].children.fill(Some(child));
    }
    let leaf = &mut graph.nodes[7].parameters;
    leaf.insert("patterntype".into(), Value::Int(2));
    leaf.insert("opacity".into(), Value::Float4([0.25, 0.5, 0.75, 1.0]));
    let values = BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(graph))), ("roughness".into(), Value::Float(0.0))]);
    let params = resolve_params(find("fx_map").unwrap(), &values);
    let context = CookContext {
        w: 128,
        h: 128,
        seed: 0,
        format: OutputFormat::F32,
        input_formats: &[],
        tile: true,
        inputs: &[],
        params: &params,
        resource: &|_| None,
        vars: &BTreeMap::new(),
    };
    let expected = crate::pattern::cook(&context).unwrap().remove(0);
    let device = OneBatch::default();
    let (image, ..) = crate::pattern::cook_with_material_inputs(&context, &[], false, OutputFormat::F32, &[], Some(&device), None).unwrap();

    assert!(device.0.load(Ordering::Relaxed) > 1, "the device drew the only batch");
    assert_eq!(image.into_host().unwrap().data(), expected.data());
}
