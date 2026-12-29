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

/// Pass a context of `[w, h]` 8-bit tiled pixels for the node `id` to `check`.
fn with_context<T>(id: &str, [w, h]: [u32; 2], values: &[(&str, Value)], check: impl FnOnce(&CookContext<'_>) -> T) -> T {
    let values = values.iter().map(|(key, value)| ((*key).into(), value.clone())).collect();
    let params = crate::resolve_params(crate::find(id).unwrap(), &values);
    check(&CookContext {
        w,
        h,
        seed: 0,
        format: OutputFormat::U8,
        input_formats: &[OutputFormat::U8; 3],
        tile: true,
        inputs: &[],
        params: &params,
        resource: &|_| None,
        vars: &BTreeMap::new(),
    })
}

#[test]
fn a_placed_or_nearest_bitmap_stays_on_the_cpu() {
    let source = Image::filled(16, 8, Kind::Color, [1.0; 4]).with_integer_sampling(true);
    let accepts = |values: &[(&str, Value)]| {
        with_context("bitmap", [16; 2], values, |context| {
            MaterialPass::execute("bitmap", context, &[Some(MaterialInput::Host(&source))], &Accepting, None).is_some()
        })
    };

    assert!(accepts(&[]));
    assert!(!accepts(&[("resize_mode", Value::Enum(1))]));
    assert!(!accepts(&[("resize_mode", Value::Enum(2))]));
    assert!(!accepts(&[("resize_method", Value::Enum(1))]));
}

#[test]
fn a_nearest_or_offset_directional_warp_stays_on_the_cpu() {
    let image = Image::filled(16, 16, Kind::Gray, [1.0; 4]).with_integer_sampling(true);
    let accepts = |values: &[(&str, Value)]| {
        with_context("directional_warp", [16; 2], values, |context| {
            let inputs = [Some(MaterialInput::Host(&image)); 2];
            let executed = MaterialPass::execute("directional_warp", context, &inputs, &Accepting, None).is_some();
            assert_eq!(MaterialPass::prepare("directional_warp", context, &inputs).is_some(), executed, "{values:?}");
            executed
        })
    };

    assert!(accepts(&[]));
    assert!(!accepts(&[("nearest", Value::Bool(true))]));
    assert!(!accepts(&[("map_offset", Value::Float(0.5))]));
    assert!(!accepts(&[("intensity", Value::Float(1e30))]), "the device cannot address such a distance");
}

#[test]
fn an_output_size_no_image_can_have_is_declined() {
    let accepts = |id, size| {
        with_context(id, size, &[], |context| {
            let executed = MaterialPass::execute(id, context, &[], &Accepting, None).is_some();
            assert_eq!(MaterialPass::prepare(id, context, &[]).is_some(), executed, "{id} {size:?}");
            executed
        })
    };

    assert!(accepts("uniform", [craft_texture::MAX_SIDE, 1]));
    for size in [[0, 16], [16, 0], [craft_texture::MAX_SIDE + 1, 16], [u32::MAX; 2]] {
        assert!(!accepts("uniform", size), "{size:?}");
    }
}

#[test]
fn alpha_blending_follows_the_foreground_kind() {
    let color = Image::filled(4, 4, Kind::Color, [0.5; 4]);
    let gray = Image::filled(4, 4, Kind::Gray, [0.5; 4]);
    let blends_alpha = |foreground, background| {
        with_context("blend", [4; 2], &[], |context| {
            let inputs = [Some(MaterialInput::Host(foreground)), Some(MaterialInput::Host(background))];
            match MaterialPass::prepare("blend", context, &inputs) {
                Some((MaterialPass::Blend { alpha, .. }, Kind::Color)) => alpha,
                _ => panic!("no color blend"),
            }
        })
    };

    assert!(blends_alpha(&color, &gray));
    assert!(!blends_alpha(&gray, &color));
}

#[test]
fn blur_taps_outside_a_supported_window_are_empty() {
    let axis = |reach| super::super::BlurAxis { reach, horizontal: true, tile: true };
    let taps = |reach, slope| axis(reach).normalized_taps(16, 5, slope).len();

    for slope in [None, Some(0.5)] {
        assert!(taps(6.0, slope) > 0);
        for reach in [f32::INFINITY, f32::NAN, f32::MAX, 16.0, 0.0, -1.0] {
            assert_eq!(taps(reach, slope), 0, "{reach} {slope:?}");
        }
    }
    assert_eq!(taps(6.0, Some(f32::NAN)), 0);

    // A short blur without a shear wraps around an axis that is shorter than its window
    assert_eq!(axis(2.0).normalized_taps(1, 0, None).len(), 3);
    assert!(axis(2.0).normalized_taps(1, 0, Some(0.5)).is_empty());
    assert!(!axis(2.0).normalized_taps(4, 0, Some(0.5)).is_empty());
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
