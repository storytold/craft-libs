//! Print color: the blending color space of transparency groups
//! (`SerializeSettings::group_color_space`), overprint (`Surface::push_overprint`), knockout
//! groups (`Surface::push_group`), soft-mask backdrop and transfer function, DeviceN colors,
//! images and shadings, and the print output intent with the PDF/X markers.
#![cfg(feature = "write")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use backend::color::device_n::{self, Colorant, DeviceNSpace, Process};
use backend::color::separation::{SeparationColorant, SeparationSpace};
use backend::color::{cmyk, luma, rgb};
use backend::configure::{Archival, PdfVersion, ValidationError};
use backend::geom::{PathBuilder, Rect, Size, Transform};
use backend::num::NormalizedF32;
use backend::page::PageSettings;
use backend::paint::{Fill, LinearGradient, SpreadMethod, Stop};
use backend::surface::Surface;
use backend::{GroupColorSpace, SerializeSettings};
use craft_pdf::write::{self, Metadata, WriteError, Writer, backend};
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

/// The spots Gold (M20 Y80 K10) and Leaf (C100 Y100).
fn gold_and_leaf() -> [Colorant; 2] {
    let spot = |name: &str, [c, m, y, k]: [f32; 4]| Colorant::Spot { name: name.into(), alternate: cmyk::Color::new_f32(c, m, y, k) };
    [spot("Gold", [0.0, 0.2, 0.8, 0.1]), spot("Leaf", [1.0, 0.0, 1.0, 0.0])]
}

/// The process inks, Gold and Leaf.
fn process_and_spots() -> DeviceNSpace {
    DeviceNSpace::new(Process::ALL.into_iter().map(Colorant::Process).chain(gold_and_leaf())).unwrap()
}

/// [`process_and_spots`] with registration.
fn registration_space() -> DeviceNSpace {
    process_and_spots().with_registration().unwrap()
}

/// Do the attributes of DeviceN space `space` have `/Colorants`, and do they have `/Subtype` and
/// `/Process` too? `None` for a color space without attributes.
fn space_attributes(space: &Array<'_>) -> Option<(bool, bool)> {
    let attributes = space.iter::<hayro_syntax::object::Object<'_>>().nth(4)?.into_dict()?;
    let nchannel = [b"Subtype".as_slice(), b"Process"].map(|key| attributes.contains_key(key));
    assert_eq!(nchannel[0], nchannel[1]);
    Some((attributes.contains_key(b"Colorants".as_slice()), nchannel[0]))
}

/// [`space_attributes`] of the DeviceN space on the page.
fn device_n_attributes(bytes: &[u8]) -> (bool, bool) {
    let pdf = hayro_syntax::Pdf::new(Arc::new(bytes.to_vec())).unwrap();
    let page = pdf.pages().iter().next().unwrap();
    let spaces = &page.resources().color_spaces;
    let mut arrays = spaces.keys().filter_map(|key| spaces.get::<Array<'_>>(key.as_ref()));
    arrays.find_map(|space| space_attributes(&space)).unwrap()
}

/// A space with registration keeps its `/Colorants` and leaves out the `NChannel` entries. A space
/// without the four process inks can't have it.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_registration_space_has_no_nchannel_entries() {
    for (space, nchannel) in [(process_and_spots(), true), (registration_space(), false)] {
        let color = device_n::Color::new_f32(vec![0.5; 6], space).unwrap();
        let bytes = page_with(|surface| fill_rect(surface, 0.0, backend::color::Color::from(color).into()));
        assert_eq!(device_n_attributes(&bytes), (true, nchannel));
    }
    assert_eq!(DeviceNSpace::new(gold_and_leaf()).unwrap().with_registration(), None);
}

/// A gradient keeps registration when its stops share a space. Mixed-space stops are rewritten
/// into a space without registration.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_gradient_keeps_registration_when_its_stops_share_the_space() {
    let space = registration_space();
    let half = device_n::Color::new_f32(vec![0.5; 6], space.clone()).unwrap();
    let gold = device_n::Color::new_f32(vec![0.0, 0.0, 0.0, 0.0, 1.0, 0.0], space).unwrap();
    let paper = cmyk::Color::new_f32(0.0, 0.0, 0.0, 0.0);
    let cases = [("Gold in the same space", gold.into(), (true, false)), ("CMYK paper", paper.into(), (true, true))];
    for (what, to, attributes) in cases {
        let bytes = page_with(|surface| fill_rect(surface, 0.0, linear([half.clone().into(), to])));
        let (start, end) = shading_ends(&bytes);
        assert_eq!((start.len(), end.len()), (6, 6), "{what}: a tint for each ink");
        let pdf = hayro_syntax::Pdf::new(Arc::new(bytes)).unwrap();
        let page = pdf.pages().iter().next().unwrap();
        let patterns = &page.resources().patterns;
        let key = patterns.keys().next().unwrap();
        let pattern = patterns.get::<Dict<'_>>(key.as_ref()).unwrap();
        let shading = pattern.get::<Dict<'_>>(b"Shading".as_slice()).unwrap();
        let space = shading.get::<Array<'_>>(b"ColorSpace".as_slice()).unwrap();
        assert_eq!(space_attributes(&space), Some(attributes), "{what}");
    }
}

/// In a space with registration, one tint of every ink shows as that tint of the process inks, and a
/// spot shows what it has above the least tint. Without it, the spots add to the process inks.
#[cfg(feature = "raster")]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn registration_shows_as_its_tint_of_the_process_inks() {
    use craft_pdf::interpret::InterpreterSettings;
    use craft_pdf::raster::{self, Options, RenderCache};

    // The tints, and the CMYK that they show: 0.325 is 1 - (1 - 0.25)(1 - 0.5 × 0.2).
    let cases = [
        ([0.5, 0.5, 0.5, 0.5, 0.5, 0.5], [0.5, 0.5, 0.5, 0.5]),
        ([0.25, 0.25, 0.25, 0.25, 0.75, 0.25], [0.25, 0.325, 0.55, 0.2875]),
        ([0.0, 0.0, 0.0, 0.0, 1.0, 0.0], [0.0, 0.2, 0.8, 0.1]),
        // The least tint is that of black.
        ([0.75, 0.5, 0.5, 0.25, 0.25, 0.25], [0.75, 0.5, 0.5, 0.25]),
    ];
    for (tints, shown) in cases {
        let inks = |space: DeviceNSpace| -> backend::color::Color { device_n::Color::new_f32(tints.to_vec(), space).unwrap().into() };
        let [c, m, y, k] = shown;
        let bytes = page_with(|surface| {
            fill_rect(surface, 0.0, inks(registration_space()).into());
            fill_rect(surface, 100.0, cmyk::Color::new_f32(c, m, y, k).into());
            fill_rect(surface, 200.0, inks(process_and_spots()).into());
        });
        let doc = craft_pdf::open_slice(&bytes, None).unwrap();
        let options = Options { background: [255; 4], ..Default::default() };
        let raster = raster::render(&doc.pages()[0], &RenderCache::new(), &InterpreterSettings::default(), &options).unwrap();
        let pixel = |x: usize| -> [u8; 4] { raster.bytes()[(30 * raster.width as usize + x) * 4..][..4].try_into().unwrap() };
        let (registration, want, plain) = (pixel(20), pixel(120), pixel(220));
        let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1);
        assert!(near(registration, want), "{tints:?}: {registration:?}, not {want:?}");
        // The spots add nothing only where the least tint is 0.
        assert_eq!(near(plain, want), tints.contains(&0.0), "{tints:?}: {plain:?} beside {want:?}");
    }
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

/// Three pixels in the tints of the spot Gold, whose fallback color is RGB.
#[derive(Clone, Hash)]
struct GoldPixels {
    tints: Vec<u8>,
    /// In a Separation space, else in a DeviceN space of the one ink.
    separation: bool,
}

impl backend::image::CustomImage for GoldPixels {
    fn color_channel(&self) -> &[u8] {
        &self.tints
    }
    fn alpha_channel(&self) -> Option<&[u8]> {
        None
    }
    fn bits_per_component(&self) -> backend::image::BitsPerComponent {
        backend::image::BitsPerComponent::Eight
    }
    fn size(&self) -> (u32, u32) {
        (3, 1)
    }
    fn icc_profile(&self) -> Option<&[u8]> {
        None
    }
    fn color_space(&self) -> backend::image::ImageColorspace {
        backend::image::ImageColorspace::DeviceN
    }
    fn device_n_space(&self) -> Option<DeviceNSpace> {
        let [gold, _] = gold_and_leaf();
        (!self.separation).then(|| DeviceNSpace::new([gold]).unwrap())
    }
    fn separation_space(&self) -> Option<SeparationSpace> {
        let gold = SeparationColorant::Custom("Gold".into());
        self.separation.then(|| SeparationSpace::new(gold, rgb::Color::new(212, 175, 55).into()))
    }
}

/// `image` on a page of a PDF/A-2b file.
fn archived(image: GoldPixels) -> Result<Vec<u8>, WriteError> {
    let configuration = write::configuration(PdfVersion::Pdf17, Some(Archival::A2_B)).unwrap();
    let settings = SerializeSettings { configuration, ..Default::default() };
    let created = Some(backend::metadata::DateTime::new(2026).month(10).day(9));
    let mut writer = Writer::new(settings, Metadata { created, ..Default::default() });
    let mut page = writer.document_mut().start_page_with(PageSettings::new(Size::from_wh(30.0, 10.0).unwrap()));
    let mut surface = page.surface();
    surface.draw_image(backend::image::Image::from_custom(image, false).unwrap(), Size::from_wh(30.0, 10.0).unwrap());
    surface.finish();
    page.finish();
    writer.finish()
}

/// A PDF/A file holds an image in a Separation space, with its ink name, and refuses the same image in
/// a DeviceN space, whose tint transform is a calculator function.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_separation_image_is_written_in_pdf_a() {
    use hayro_syntax::object::{Object, Stream};

    let tints = vec![0, 128, 255];
    let bytes = archived(GoldPixels { tints: tints.clone(), separation: true }).unwrap();
    let pdf = hayro_syntax::Pdf::new(Arc::new(bytes)).unwrap();
    let page = pdf.pages().iter().next().unwrap();
    let images = &page.resources().x_objects;
    let key = images.keys().next().unwrap();
    let image = images.get::<Stream<'_>>(key.as_ref()).unwrap();
    let space = image.dict().get::<Array<'_>>(b"ColorSpace".as_slice()).unwrap();
    let names: Vec<String> = space.iter::<Object<'_>>().take(2).map(|o| o.into_name().unwrap().as_str().to_owned()).collect();
    assert_eq!(names, ["Separation", "Gold"]);
    let transform = space.iter::<Object<'_>>().nth(3).unwrap().into_dict().unwrap();
    assert_eq!(transform.get::<i32>(b"FunctionType".as_slice()), Some(2));

    let Err(WriteError::Serialization(refused)) = archived(GoldPixels { tints, separation: false }) else {
        panic!("a PDF/A file has no calculator functions");
    };
    let backend::error::KrillaError::Validation(errors) = *refused else { panic!("{refused:?}") };
    assert!(errors.iter().any(|(error, _)| matches!(error, ValidationError::ContainsPostScript(_))), "{errors:?}");
}

/// An image in a Separation space has one sample per pixel.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_separation_image_has_one_sample_per_pixel() {
    let made = |tints: Vec<u8>| backend::image::Image::from_custom(GoldPixels { tints, separation: true }, false).map(|image| image.size());
    assert_eq!(made(vec![0, 128, 255]), Ok((3, 1)));
    assert_eq!(made(vec![0; 9]), Err("color channel length doesn't match the image dimensions".to_string()));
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
