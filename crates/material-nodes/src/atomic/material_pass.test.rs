use super::*;
use craft_material_document::Value;

/// A device that accepts every pass and draws nothing.
struct Accepting;

struct Plane;

impl MaterialPlane for Plane {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn download(&self) -> Option<Image> {
        None
    }

    fn bytes(&self) -> u64 {
        0
    }
}

fn accepted() -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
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
    Some((Arc::new(Plane), execution))
}

impl BlurExecutor for Accepting {
    fn execute(&self, _: &Image, _: &[super::super::BlurAxis], _: OutputFormat, _: Option<&AtomicBool>) -> Option<(Image, BlurExecution)> {
        None
    }

    fn fx_map(&self, _: &crate::pattern::GpuRaster<'_>, _: OutputFormat, _: Option<&AtomicBool>) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        accepted()
    }

    fn material_pass(
        &self,
        _: &MaterialPass,
        _: &[Option<MaterialInput<'_>>],
        _: [u32; 2],
        _: Kind,
        _: OutputFormat,
        _: Option<&AtomicBool>,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        accepted()
    }
}

#[test]
fn a_placed_or_nearest_bitmap_stays_on_the_cpu() {
    let definition = crate::find("bitmap").unwrap();
    let source = Image::filled(16, 8, Kind::Color, [1.0; 4]).with_integer_sampling(true);
    let vars = BTreeMap::new();
    let accepts = |values: &[(&str, Value)]| {
        let values = values.iter().map(|(key, value)| ((*key).into(), value.clone())).collect();
        let params = crate::resolve_params(definition, &values);
        let context = CookContext {
            w: 16,
            h: 16,
            seed: 0,
            format: OutputFormat::U8,
            input_formats: &[],
            tile: false,
            inputs: &[],
            params: &params,
            resource: &|_| None,
            vars: &vars,
        };
        MaterialPass::execute("bitmap", &context, &[Some(MaterialInput::Host(&source))], &Accepting, None).is_some()
    };

    assert!(accepts(&[]));
    assert!(!accepts(&[("resize_mode", Value::Enum(1))]));
    assert!(!accepts(&[("resize_mode", Value::Enum(2))]));
    assert!(!accepts(&[("resize_method", Value::Enum(1))]));
}

#[test]
fn a_resize_past_the_largest_image_is_declined() {
    let input = MaterialImage::new([3, 5], Kind::Gray, OutputFormat::U8, Arc::new(Plane), || None);
    let accepts = |target| MaterialPass::resize_connected(&input, target, OutputFormat::U8, [false; 2], &Accepting, None).is_some();

    assert!(accepts([craft_texture::MAX_SIDE, 7]));
    for target in [[craft_texture::MAX_SIDE + 1, 7], [7, u32::MAX], [u32::MAX; 2], [0, 7]] {
        assert!(!accepts(target), "{target:?}");
    }
}
