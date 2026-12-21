//! Print color: the blending color space of transparency groups
//! (`SerializeSettings::group_color_space`), overprint (`Surface::push_overprint`), knockout
//! groups (`Surface::push_group`), soft-mask backdrop and transfer function, DeviceN colors,
//! images and shadings, and the print output intent with the PDF/X markers.
#![cfg(feature = "write")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use backend::color::{cmyk, luma};
use backend::geom::{PathBuilder, Rect, Size, Transform};
use backend::num::NormalizedF32;
use backend::page::PageSettings;
use backend::paint::{Fill, LinearGradient, SpreadMethod, Stop};
use backend::surface::Surface;
use backend::{GroupColorSpace, SerializeSettings};
use craft_pdf::write::{Metadata, Writer, backend};
use hayro_syntax::object::{Array, Dict};

fn cmyk_settings() -> SerializeSettings {
    SerializeSettings { group_color_space: GroupColorSpace::Cmyk, ..Default::default() }
}

/// One page drawn by `draw`, written with CMYK blending.
fn page_with(draw: impl FnOnce(&mut Surface<'_>)) -> Vec<u8> {
    let mut writer = Writer::new(cmyk_settings(), Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::new(Size::from_wh(300.0, 60.0).unwrap()));
    let mut surface = page.surface();
    draw(&mut surface);
    surface.finish();
    page.finish();
    writer.finish().unwrap()
}

fn stops(colors: [backend::color::Color; 2]) -> Vec<Stop> {
    let [a, b] = colors;
    vec![
        Stop { offset: NormalizedF32::ZERO, color: a, opacity: NormalizedF32::ONE },
        Stop { offset: NormalizedF32::ONE, color: b, opacity: NormalizedF32::ONE },
    ]
}

fn fill_rect(surface: &mut Surface<'_>, x: f32, paint: backend::paint::Paint) {
    let mut path = PathBuilder::new();
    path.push_rect(Rect::from_xywh(x, 10.0, 40.0, 40.0).unwrap());
    surface.set_fill(Some(Fill { paint, ..Default::default() }));
    surface.draw_path(&path.finish().unwrap());
}

fn linear(colors: [backend::color::Color; 2]) -> backend::paint::Paint {
    LinearGradient {
        x1: 0.0,
        y1: 0.0,
        x2: 40.0,
        y2: 0.0,
        transform: Transform::identity(),
        spread_method: SpreadMethod::Pad,
        stops: stops(colors),
        anti_alias: false,
    }
    .into()
}

/// The colors of a shading's function (`/C0` and `/C1` of the first shading's exponential
/// function).
fn shading_ends(bytes: &[u8]) -> (Vec<f32>, Vec<f32>) {
    let pdf = hayro_syntax::Pdf::new(Arc::new(bytes.to_vec())).unwrap();
    let page = pdf.pages().iter().next().unwrap();
    let patterns = &page.resources().patterns;
    let key = patterns.keys().next().unwrap();
    let pattern = patterns.get::<Dict<'_>>(key.as_ref()).unwrap();
    let shading = pattern.get::<Dict<'_>>(b"Shading".as_slice()).unwrap();
    let function = shading.get::<Dict<'_>>(b"Function".as_slice()).unwrap();
    let floats = |key: &[u8]| -> Vec<f32> { function.get::<Array<'_>>(key).unwrap().iter::<f32>().collect() };
    (floats(b"C0"), floats(b"C1"))
}

/// A gray stop in a CMYK gradient becomes the black ink `1 - gray`: gray 0.96 is K 0.04, and the
/// 8-bit gray 128 is K 127/255, as `cmyk::Color::new` writes it.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn gray_stops_keep_their_exact_black_in_cmyk_shadings() {
    let cyan = || -> backend::color::Color { cmyk::Color::new_f32(0.04, 0.0, 0.0, 0.0).into() };
    let bytes = page_with(|surface| fill_rect(surface, 0.0, linear([luma::Color::new_f32(0.96).into(), cyan()])));
    assert_eq!(shading_ends(&bytes), (vec![0.0, 0.0, 0.0, 0.04], vec![0.04, 0.0, 0.0, 0.0]));
    let bytes = page_with(|surface| fill_rect(surface, 0.0, linear([luma::Color::new(128).into(), cyan()])));
    assert_eq!(shading_ends(&bytes).0, vec![0.0, 0.0, 0.0, 127.0 / 255.0]);
}

/// Inspect the `/CS` of every `/Luminosity` soft mask's `/G` group in `bytes`:
/// `"DeviceGray"`, `"DeviceRGB"`, `"DeviceCMYK"`, or `"ICCBased(N=k)"`.
fn luminosity_mask_group_cs(bytes: &[u8]) -> Vec<String> {
    use hayro_syntax::object::{Name, Object, Stream};

    let pdf = hayro_syntax::Pdf::new(Arc::new(bytes.to_vec())).unwrap();
    let page = pdf.pages().iter().next().unwrap();
    let mut out = Vec::new();
    for key in page.resources().ext_g_states.keys() {
        let gs = page.resources().ext_g_states.get::<Dict<'_>>(key.as_ref()).unwrap();
        let Some(smask) = gs.get::<Dict<'_>>(b"SMask".as_slice()) else { continue };
        if smask.get::<Name<'_>>(b"S".as_slice()).map(|n| n.as_str().to_owned()).as_deref() != Some("Luminosity") {
            continue;
        }
        let form = smask.get::<Stream<'_>>(b"G".as_slice()).unwrap();
        let group = form.dict().get::<Dict<'_>>(b"Group".as_slice()).unwrap();
        let cs = match group.get::<Object<'_>>(b"CS".as_slice()).unwrap() {
            Object::Name(n) => n.as_str().to_owned(),
            Object::Array(a) => {
                let mut items = a.iter::<Object<'_>>();
                let kind = items.next().unwrap().into_name().unwrap();
                assert_eq!(kind.as_str(), "ICCBased");
                let profile = items.next().unwrap().into_stream().unwrap();
                let n = profile.dict().get::<i32>(b"N".as_slice()).unwrap();
                format!("ICCBased(N={n})")
            }
            other => panic!("unexpected /CS object: {other:?}"),
        };
        out.push(cs);
    }
    out
}

fn fade_linear_gradient() -> backend::paint::Paint {
    LinearGradient {
        x1: 0.0,
        y1: 0.0,
        x2: 400.0,
        y2: 0.0,
        transform: Transform::identity(),
        spread_method: SpreadMethod::Pad,
        stops: vec![
            Stop { offset: NormalizedF32::ZERO, color: luma::Color::black().into(), opacity: NormalizedF32::ONE },
            Stop { offset: NormalizedF32::ONE, color: luma::Color::black().into(), opacity: NormalizedF32::ZERO },
        ],
        anti_alias: false,
    }
    .into()
}

fn draw_with_settings(settings: SerializeSettings, draw: impl FnOnce(&mut Surface<'_>)) -> Vec<u8> {
    let mut writer = Writer::new(settings, Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::new(Size::from_wh(400.0, 100.0).unwrap()));
    let mut surface = page.surface();
    draw(&mut surface);
    surface.finish();
    page.finish();
    writer.finish().unwrap()
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn gradient_opacity_mask_uses_gray_group_colorspace() {
    use backend::paint::{MeshGradient, MeshPatch, RadialGradient, SweepGradient};

    let draw_rect = |surface: &mut Surface<'_>, paint: backend::paint::Paint| {
        let mut path = PathBuilder::new();
        path.push_rect(Rect::from_xywh(0.0, 0.0, 400.0, 100.0).unwrap());
        surface.set_fill(Some(Fill { paint, ..Default::default() }));
        surface.draw_path(&path.finish().unwrap());
    };

    // Linear gradient fading to transparent under RGB and CMYK blending, and under no_device_cs.
    for (settings, expected) in [
        (SerializeSettings::default(), "DeviceGray"),
        (cmyk_settings(), "DeviceGray"),
        (SerializeSettings { no_device_cs: true, ..Default::default() }, "ICCBased(N=1)"),
    ] {
        let bytes = draw_with_settings(settings, |s| draw_rect(s, fade_linear_gradient()));
        assert_eq!(luminosity_mask_group_cs(&bytes), vec![expected]);
    }

    // Radial, sweep, and mesh gradients with transparent stops also get a DeviceGray mask group.
    let radial: backend::paint::Paint = RadialGradient {
        fx: 200.0,
        fy: 50.0,
        fr: 0.0,
        cx: 200.0,
        cy: 50.0,
        cr: 200.0,
        transform: Transform::identity(),
        spread_method: SpreadMethod::Pad,
        stops: vec![
            Stop { offset: NormalizedF32::ZERO, color: luma::Color::black().into(), opacity: NormalizedF32::ONE },
            Stop { offset: NormalizedF32::ONE, color: luma::Color::black().into(), opacity: NormalizedF32::ZERO },
        ],
        anti_alias: false,
    }
    .into();
    let sweep: backend::paint::Paint = SweepGradient {
        cx: 200.0,
        cy: 50.0,
        start_angle: 0.0,
        end_angle: 360.0,
        transform: Transform::identity(),
        spread_method: SpreadMethod::Pad,
        stops: vec![
            Stop { offset: NormalizedF32::ZERO, color: luma::Color::black().into(), opacity: NormalizedF32::ONE },
            Stop { offset: NormalizedF32::ONE, color: luma::Color::black().into(), opacity: NormalizedF32::ZERO },
        ],
        anti_alias: false,
    }
    .into();
    let mesh: backend::paint::Paint = MeshGradient {
        patches: vec![MeshPatch {
            points: [
                (0.0, 0.0),
                (0.0, 33.0),
                (0.0, 66.0),
                (0.0, 100.0),
                (133.0, 100.0),
                (266.0, 100.0),
                (400.0, 100.0),
                (400.0, 66.0),
                (400.0, 33.0),
                (400.0, 0.0),
                (266.0, 0.0),
                (133.0, 0.0),
            ],
            colors: [luma::Color::black().into(), luma::Color::black().into(), luma::Color::black().into(), luma::Color::black().into()],
            opacities: [NormalizedF32::ONE, NormalizedF32::ONE, NormalizedF32::ZERO, NormalizedF32::ZERO],
        }],
        transform: Transform::identity(),
        anti_alias: false,
    }
    .into();
    for paint in [radial, sweep, mesh] {
        let bytes = draw_with_settings(SerializeSettings::default(), |s| draw_rect(s, paint));
        assert_eq!(luminosity_mask_group_cs(&bytes), vec!["DeviceGray"]);
    }

    // Explicit user luminosity masks keep their own group blending color space.
    let explicit = draw_with_settings(SerializeSettings::default(), |surface| {
        let stream = {
            let mut builder = surface.stream_builder();
            let mut ms = builder.surface();
            let mut path = PathBuilder::new();
            path.push_rect(Rect::from_xywh(0.0, 0.0, 100.0, 100.0).unwrap());
            ms.set_fill(Some(Fill { paint: backend::color::rgb::Color::new(255, 255, 255).into(), ..Default::default() }));
            ms.draw_path(&path.finish().unwrap());
            ms.finish();
            builder.finish()
        };
        surface.push_mask(backend::mask::Mask::new(stream, backend::mask::MaskType::Luminosity));
        draw_rect(surface, backend::color::rgb::Color::new(0, 0, 0).into());
        surface.pop();
    });
    assert_eq!(luminosity_mask_group_cs(&explicit), vec!["DeviceRGB"]);
}

/// Rendering a black-to-transparent linear gradient over white with a `/DeviceGray` soft mask
/// group keeps the ramp linear (midpoint near 128, monotonically lighter across the width).
#[cfg(feature = "raster")]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn gradient_opacity_mask_renders_linear_ramp() {
    use craft_pdf::interpret::InterpreterSettings;
    use craft_pdf::raster::{self, Options, RenderCache};

    let bytes = draw_with_settings(SerializeSettings::default(), |surface| {
        let mut path = PathBuilder::new();
        path.push_rect(Rect::from_xywh(0.0, 0.0, 400.0, 100.0).unwrap());
        surface.set_fill(Some(Fill { paint: fade_linear_gradient(), ..Default::default() }));
        surface.draw_path(&path.finish().unwrap());
    });
    assert_eq!(luminosity_mask_group_cs(&bytes), vec!["DeviceGray"]);

    let doc = craft_pdf::open_slice(&bytes, None).unwrap();
    let options = Options { background: [255; 4], ..Default::default() };
    let raster = raster::render(&doc.pages()[0], &RenderCache::new(), &InterpreterSettings::default(), &options).unwrap();
    assert_eq!((raster.width, raster.height), (400, 100));
    let sample = |x: usize| raster.bytes()[(50 * 400 + x) * 4];
    let positions = [40usize, 100, 200, 300, 360];
    let samples = positions.map(sample);
    assert!(samples.windows(2).all(|w| w[0] < w[1]), "not monotonic: {samples:?}");
    for (x, actual) in positions.into_iter().zip(samples) {
        let expected = (255.0 * (x as f64 + 0.5) / 400.0).round();
        assert!((f64::from(actual) - expected).abs() <= 4.0, "at x={x}: expected ~{expected}, got {actual}");
    }
}
