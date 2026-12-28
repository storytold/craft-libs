use craft_material_document::Value;
use craft_material_nodes::{CookContext, find, resolve_params};
use craft_texture::{Image, Kind};
use std::collections::BTreeMap;

fn cook(def: &str, values: BTreeMap<String, Value>, inputs: &[Option<Image>]) -> Image {
    let definition = find(def).unwrap();
    let params = resolve_params(definition, &values);
    let context = CookContext {
        input_formats: &[],
        format: craft_material_document::OutputFormat::F32,
        w: 64,
        h: 64,
        seed: 0,
        tile: true,
        inputs,
        params: &params,
        resource: &|_| None,
        vars: &BTreeMap::new(),
    };

    (definition.cook)(&context).unwrap().remove(0)
}

#[test]
fn hsl_hue_endpoints_and_half_turn_preserve_alpha() {
    let color = [0.7, 0.3, 0.1, 0.6];
    let inputs = [Some(Image::filled(64, 64, Kind::Color, color))];
    for (hue, expected) in [
        (0.0, [0.69990844, 0.29946107, 0.10009158]),
        (0.5, [0.69990844, 0.29946128, 0.10009158]),
        (1.0, [0.69990844, 0.29946128, 0.10009158]),
        (0.75, [0.10009158, 0.5005387, 0.69990844]),
    ] {
        let image = cook("hsl", BTreeMap::from([("hue".into(), Value::Float(hue))]), &inputs);
        let pixel = image.get(0, 0, false);
        for (actual, expected) in pixel.into_iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-6, "hue {hue}: {actual} != {expected}");
        }
        assert_eq!(pixel[3], color[3]);
    }
}

#[test]
fn hsl_offsets_clamp_in_normalized_lightness_and_restore_hdr_gain() {
    let gray = [0.125, 0.125, 0.125, 0.5];
    for (source, slider, value, expected) in [
        (gray, "saturation", 0.75, [0.1875, 0.0625, 0.0625, 0.5]),
        (gray, "lightness", 0.75, [0.625, 0.625, 0.625, 0.5]),
        ([0.25, 0.5, 0.75, 0.5], "saturation", 0.25, [0.5; 4]),
        ([1.7890625, -0.046875, 0.734375, 1.515625], "lightness", 1.0, [1.7890625, 1.7890625, 1.7890625, 1.515625]),
    ] {
        let inputs = [Some(Image::filled(64, 64, Kind::Color, source))];
        let image = cook("hsl", BTreeMap::from([(slider.into(), Value::Float(value))]), &inputs);
        assert_eq!(image.get(0, 0, false), expected);
    }
}

#[test]
fn hsl_wraps_the_hue_before_reconstructing_rgb() {
    let low = 1.0 / 8192.0;
    let high = 1.0 - low;
    let bias = 3.0 / 4096.0;
    for (color, hue, rgb) in [
        ([0.5; 3], 1.0, [1.0, f32::EPSILON, 0.0]),
        ([low, high - 0.5 - bias, high], 1.0 / 3.0, [0.5, 1.0, 0.0]),
        ([low, high - bias, high], 0.375_f32.next_up(), [0.49999946, 1.0, 0.0]),
    ] {
        let [r, g, b] = color;
        let source = Image::filled(64, 64, Kind::Color, [r, g, b, 0.75]);
        let values = BTreeMap::from([("hue".into(), Value::Float(hue)), ("saturation".into(), Value::Float(1.0))]);
        let pixel = cook("hsl", values, &[Some(source)]).get(0, 0, false);
        assert_eq!(pixel, [rgb[0], rgb[1], rgb[2], 0.75], "hue {hue}");
    }
}

#[test]
fn hsl_rounds_saturation_after_adding_the_slider_shift() {
    let source = Image::filled(16, 16, Kind::Color, [0.6109035, 0.6431967, 0.35680333, 0.75]);
    let values = BTreeMap::from([("hue".into(), Value::Float(0.359375)), ("saturation".into(), Value::Float(0.8125))]);
    let pixel = cook("hsl", values, &[Some(source)]).get(0, 0, false);
    assert_eq!(pixel.map(f32::to_bits), [0x3f74_a640, 0x3d35_9c00, 0x3f12_0e45, 0x3f40_0000]);
}

#[test]
fn hsl_rounds_the_channel_bias_before_computing_hue() {
    for (source, rgb) in [
        ([0x3eff_a001, 0x3eff_a001, 0x3eff_a001, 0x3f80_0000], [0x3f7f_a001, 0x38ff_a001, 0]),
        ([0x3ee0_32ed, 0x3f10_f4b6, 0x3ede_1694, 0x3e8a_0000], [0x3d1d_60a0, 0x3f80_0000, 0]),
        ([0x3eff_ffff, 0x3eff_ffff, 0x3eff_ffff, 0x3f80_0000], [0x3f7f_ffff, 0, 0x38ff_ffff]),
        ([0x3eff_fffd, 0x3eff_fffd, 0x3eff_fffd, 0x3f80_0000], [0x3f7f_fffd, 0x38ff_fffd, 0]),
        ([0x3eff_fffc, 0x3eff_ffff, 0x3f00_0001, 0x3ea8_0000], [0x3f7f_ffff, 0x3b1f_dfff, 0]),
        ([0x3eff_fff9, 0x3eff_fff6, 0x3eff_fffb, 0x3ebc_0000], [0, 0x3f7f_fff8, 0x3abf_dffa]),
        ([0x3eff_ffff, 0x3f00_0001, 0x3eff_fffc, 0x3f31_0000], [0x3b1f_dfff, 0, 0x3f7f_ffff]),
    ] {
        let inputs = [Some(Image::filled(64, 64, Kind::Color, source.map(f32::from_bits)))];
        let image = cook("hsl", BTreeMap::from([("saturation".into(), Value::Float(1.0))]), &inputs);
        assert_eq!(image.get(0, 0, false).map(f32::to_bits), [rgb[0], rgb[1], rgb[2], source[3]]);
    }
}

#[test]
fn hsl_expands_chroma_about_the_adjusted_lightness() {
    for (source, [hue, saturation, lightness], rgb) in [
        ([0x3dff_7fff, 0x3dff_7fff, 0x3dff_7fff, 0x3f80_0000], [0.5, 1.0, 0.5], [0x3e7f_8000, 0xb280_0000, 0x36ff_0001]),
        ([0x3cff_53d5, 0x3cff_53d5, 0x3cff_53d5, 0x3e44_0000], [0.5625, 0.75, 0.5625], [0x3e6f_dfb9, 0x3e47_e56a, 0x3d9f_ea7a]),
        ([0x3e3f_ea73, 0x3e3f_ea76, 0x3e3f_ea6c, 0x3f3f_0000], [0.390625, 0.6875, 0.46875], [0x3d9f_e508, 0x3e2f_e25e, 0x3e12_18d9]),
    ] {
        let inputs = [Some(Image::filled(64, 64, Kind::Color, source.map(f32::from_bits)))];
        let values = BTreeMap::from([
            ("hue".into(), Value::Float(hue)),
            ("saturation".into(), Value::Float(saturation)),
            ("lightness".into(), Value::Float(lightness)),
        ]);
        let image = cook("hsl", values, &inputs);
        assert_eq!(image.get(0, 0, false).map(f32::to_bits), [rgb[0], rgb[1], rgb[2], source[3]]);
    }
}
