#![cfg(feature = "read")]
#![allow(clippy::unwrap_used, clippy::panic)]

//! `RasterImage::default_color_space` answers each draw of an image by the `/DefaultCMYK` in
//! scope at that draw (ISO 32000-2 §8.6.5.6), and a default replaces the device space that a
//! Separation, DeviceN, Indexed or Pattern space is built on as it replaces the device space itself.

/// The body of a stream object with `dict` entries and `data`.
#[cfg(feature = "interpret")]
fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut s = format!("<< {dict} /Length {} >> stream\n", data.len()).into_bytes();
    s.extend_from_slice(data);
    s.extend_from_slice(b"\nendstream");
    s
}

/// A PDF file of `objects`, numbered from 1; object 1 is the catalog.
#[cfg(feature = "interpret")]
fn file(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = b"%PDF-1.7\n".to_vec();
    let mut offsets = vec![];
    for (i, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend_from_slice(format!("{} 0 obj ", i + 1).as_bytes());
        bytes.extend_from_slice(object);
        bytes.extend_from_slice(b" endobj\n");
    }
    let xref = bytes.len();
    bytes.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for offset in offsets {
        bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    bytes.extend_from_slice(format!("trailer << /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF", objects.len() + 1).as_bytes());
    bytes
}

#[cfg(feature = "interpret")]
mod draws {
    use super::{file, stream};
    use craft_pdf::interpret::{
        BlendMode, CacheKey, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
        TransformExt, font::Glyph,
    };
    use kurbo::{Affine, BezPath, Rect};

    const CGATS: &[u8] = include_bytes!("../../../vendor/hayro-interpret/assets/CGATS001Compat-v2-micro.icc");

    /// Whether each raster image drawn was drawn in a default color space, and its cache key.
    #[derive(Default)]
    struct Defaults(Vec<(bool, u128)>);

    impl Device<'_> for Defaults {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'_>, _: &PathDrawMode) {}
        fn push_clip_path(&mut self, _: &ClipPath) {}
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
        fn draw_glyph(&mut self, _: &Glyph<'_>, _: Affine, _: Affine, _: &Paint<'_>, _: &GlyphDrawMode) {}
        fn draw_image(&mut self, image: Image<'_, '_>, _: Affine) {
            if let Image::Raster(r) = image {
                self.0.push((r.default_color_space().is_some(), r.cache_key()));
            }
        }
        fn pop_clip_path(&mut self) {}
        fn pop_transparency_group(&mut self) {}
    }

    /// A page that draws `page`, whose `/Fm0` form draws `form` with a `/DefaultCMYK` in its
    /// resources. Both have `/Im0`, a 1 × 1 DeviceCMYK image XObject, and in `/ColorSpace` `/CS0`,
    /// which is DeviceCMYK, and `/Idx`, an Indexed space over it.
    fn draw(page: &str, form: &str) -> Vec<(bool, u128)> {
        let mut objects: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 4 2] /Contents 4 0 R /Resources << /XObject << /Im0 5 0 R /Fm0 7 0 R >> /ColorSpace << /CS0 /DeviceCMYK /Idx [/Indexed /DeviceCMYK 0 <000000FF>] >> >> >>"
                .to_vec(),
        ];
        objects.push(stream("", page.as_bytes()));
        objects.push(stream("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceCMYK /BitsPerComponent 8", &[0, 0, 0, 255]));
        objects.push(stream("/N 4", CGATS));
        objects.push(stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 4 2] /Resources << /XObject << /Im0 5 0 R >> /ColorSpace << /DefaultCMYK [/ICCBased 6 0 R] /CS0 /DeviceCMYK /Idx [/Indexed /DeviceCMYK 0 <000000FF>] >> >>",
            form.as_bytes(),
        ));
        let bytes = file(&objects);

        let pdf = craft_pdf::open_slice(&bytes, None).unwrap();
        let page = &pdf.pages()[0];
        let cache = InterpreterCache::new();
        let mut context =
            Context::new(page.initial_transform(true).to_kurbo(), Rect::new(0.0, 0.0, 4.0, 2.0), &cache, page.xref(), InterpreterSettings::default());
        let mut defaults = Defaults::default();
        craft_pdf::interpret_page(page, &mut context, &mut defaults).unwrap();
        defaults.0
    }

    fn in_default(draws: &[(bool, u128)]) -> Vec<bool> {
        draws.iter().map(|&(in_default, _)| in_default).collect()
    }

    const INLINE: &str = "BI /W 1 /H 1 /CS /CMYK /BPC 8 /F /AHx ID 000000FF> EI";
    const INLINE_CS0: &str = "BI /W 1 /H 1 /CS /CS0 /BPC 8 /F /AHx ID 000000FF> EI";

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn an_image_xobject_reports_the_default_of_each_draw() {
        assert_eq!(in_default(&draw("/Im0 Do /Fm0 Do /Im0 Do", "/Im0 Do")), [false, true, false]);
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn inline_images_report_the_default_of_each_draw() {
        // A device space named directly, and one named by a `/ColorSpace` resource.
        for inline in [INLINE, INLINE_CS0] {
            assert_eq!(in_default(&draw(&format!("{inline} /Fm0 Do {inline}"), inline)), [false, true, false], "{inline}");
        }
    }

    /// The default under an Indexed space changes the picture, so a device that caches pictures
    /// by key must not reuse one drawn without it.
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn a_default_under_an_indexed_space_changes_the_image_key() {
        for space in ["/Idx", "[/I /CMYK 0 <000000FF>]"] {
            let inline = format!("BI /W 1 /H 1 /CS {space} /BPC 8 /F /AHx ID 00> EI");
            let draws = draw(&format!("{inline} /Fm0 Do {inline}"), &inline);
            let [(_, before), (_, in_form), (_, after)] = draws[..] else { panic!("{space}: {draws:?}") };
            assert_eq!(before, after, "{space}");
            assert_ne!(before, in_form, "{space}");
        }
    }
}

#[cfg(feature = "raster")]
mod colors {
    use super::{file, stream};
    use craft_pdf::interpret::InterpreterSettings;
    use craft_pdf::interpret::color::{Ink, Plate};
    use craft_pdf::raster::{self, Options, RenderCache};

    /// An ink of a device space, written in that space and in the spaces built on it.
    struct Family {
        device: &'static str,
        default: &'static str,
        fill: &'static str,
        stroke: &'static str,
        /// The ink's components, and the same in bytes.
        ink: &'static str,
        bytes: &'static [u8],
        paper: &'static str,
        /// Calculators from the ink's components to other components: what the default spaces of a
        /// page and of another page or a form draw it as.
        first: &'static str,
        second: &'static str,
        colorants: &'static str,
    }

    const FAMILIES: [Family; 3] = [
        Family {
            device: "DeviceCMYK",
            default: "DefaultCMYK",
            fill: "k",
            stroke: "K",
            ink: "0.6 0.2 0 0",
            bytes: &[153, 51, 0, 0],
            paper: "0 0 0 0",
            first: "{ 4 1 roll }",
            second: "{ pop 0.4 }",
            colorants: "/A /B /C /D",
        },
        Family {
            device: "DeviceRGB",
            default: "DefaultRGB",
            fill: "rg",
            stroke: "RG",
            ink: "0.2 0.4 0.8",
            bytes: &[51, 102, 204],
            paper: "1 1 1",
            first: "{ 3 1 roll }",
            second: "{ pop 0 }",
            colorants: "/A /B /C",
        },
        Family {
            device: "DeviceGray",
            default: "DefaultGray",
            fill: "g",
            stroke: "G",
            ink: "0.2",
            bytes: &[51],
            paper: "1",
            first: "{ 1 exch sub }",
            second: "{ 0.5 mul }",
            colorants: "/A",
        },
    ];

    /// How many squares [`Family::squares`] paints.
    const SQUARES: usize = 14;
    const WIDTH: usize = SQUARES * 10;

    impl Family {
        /// A default space over the device space it replaces, which stays the device space.
        fn default_space(&self, calculator: usize) -> String {
            format!("/{} [/DeviceN [{}] /{} {} 0 R]", self.default, self.colorants, self.device, 13 + calculator)
        }

        /// `/ColorSpace` entries of the spaces built on the device space.
        fn spaces(&self) -> String {
            let device = self.device;
            format!(
                "/Sep [/Separation /Ink /{device} 12 0 R] /DevN [/DeviceN [/Ink /None] /{device} 15 0 R] /Idx [/Indexed /{device} 0 <{table}>] \
                 /IdxSep [/Indexed [/Separation /Ink /{device} 12 0 R] 0 <FF>] /Pat [/Pattern /{device}] /PatSep [/Pattern [/Separation /Ink /{device} 12 0 R]]",
                table = self.hex()
            )
        }

        fn hex(&self) -> String {
            self.bytes.iter().map(|byte| format!("{byte:02X}")).collect()
        }

        /// The ink in 10 pt squares side by side: first in the device space itself, then in the
        /// spaces built on it as fills, strokes, images, a shading and an uncolored pattern.
        fn squares(&self) -> String {
            let (ink, hex) = (self.ink, self.hex());
            [
                format!("{ink} {} 0 0 10 10 re f", self.fill),
                format!("{ink} {} 10 w 0 5 m 10 5 l S", self.stroke),
                "/Sep cs 1 scn 0 0 10 10 re f".into(),
                "/Sep CS 1 SCN 10 w 0 5 m 10 5 l S".into(),
                "/DevN cs 1 0 scn 0 0 10 10 re f".into(),
                "/Idx cs 0 scn 0 0 10 10 re f".into(),
                "10 0 0 10 0 0 cm /ImSep Do".into(),
                "10 0 0 10 0 0 cm /ImDevN Do".into(),
                "10 0 0 10 0 0 cm /ImIdx Do".into(),
                "10 0 0 10 0 0 cm /ImIdxSep Do".into(),
                "10 0 0 10 0 0 cm BI /W 1 /H 1 /CS /Idx /BPC 8 /F /AHx ID 00> EI".into(),
                format!("10 0 0 10 0 0 cm BI /W 1 /H 1 /CS [/I /{} 0 <{hex}>] /BPC 8 /F /AHx ID 00> EI", self.device),
                "/Sh sh".into(),
                format!("/Pat cs {ink} /Cell scn 0 0 5 10 re f /PatSep cs 1 /Cell scn 5 0 5 10 re f"),
            ]
            .iter()
            .enumerate()
            .map(|(i, paint)| format!("q {} 0 10 10 re W n 1 0 0 1 {} 0 cm {paint} Q\n", i * 10, i * 10))
            .collect()
        }

        /// The resources of content that draws [`Self::squares`], with `default` in its `/ColorSpace`.
        fn resources(&self, default: &str) -> String {
            format!(
                "/ColorSpace << {} {default} >> /Pattern << /Cell 10 0 R >> /Shading << /Sh 11 0 R >> \
                 /XObject << /ImSep 6 0 R /ImDevN 7 0 R /ImIdx 8 0 R /ImIdxSep 9 0 R >>",
                self.spaces()
            )
        }

        /// A file with a page per content and resources in `pages`, and `extra` objects from 16 on.
        fn pdf(&self, pages: [(&str, &str); 3], extra: &[Vec<u8>]) -> Vec<u8> {
            let device = self.device;
            let image = |space: &str, samples: &[u8]| {
                stream(&format!("/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace {space}"), samples)
            };
            let calculator = |inputs: usize, code: &str| {
                let unit = |n: usize| "0 1 ".repeat(n);
                stream(&format!("/FunctionType 4 /Domain [{}] /Range [{}]", unit(inputs), unit(self.bytes.len())), code.as_bytes())
            };
            let tint = format!("/FunctionType 2 /Domain [0 1] /C0 [{}] /C1 [{}] /N 1", self.paper, self.ink);
            let page = |content: usize, resources: &str| {
                format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {WIDTH} 20] /Contents {content} 0 R /Resources << {resources} >> >>")
                    .into_bytes()
            };
            let last = 16 + extra.len();
            let mut objects = vec![
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>".to_vec(),
                page(last, pages[0].1),
                page(last + 1, pages[1].1),
                page(last + 2, pages[2].1),
                image(&format!("[/Separation /Ink /{device} 12 0 R]"), &[255]),
                image(&format!("[/DeviceN [/Ink /None] /{device} 15 0 R]"), &[255, 0]),
                image(&format!("[/Indexed /{device} 0 <{}>]", self.hex()), &[0]),
                image(&format!("[/Indexed [/Separation /Ink /{device} 12 0 R] 0 <FF>]"), &[0]),
                stream("/PatternType 1 /PaintType 2 /TilingType 1 /BBox [0 0 5 5] /XStep 5 /YStep 5 /Resources << >>", b"0 0 5 5 re f"),
                format!("<< /ShadingType 2 /ColorSpace [/Separation /Ink /{device} 12 0 R] /Coords [0 0 1 0] /Extend [true true] /Function << /FunctionType 2 /Domain [0 1] /C0 [1] /C1 [1] /N 1 >> >>")
                    .into_bytes(),
                format!("<< {tint} >>").into_bytes(),
                calculator(self.bytes.len(), self.first),
                calculator(self.bytes.len(), self.second),
                calculator(2, &format!("{{ pop pop {} }}", self.ink)),
            ];
            objects.extend_from_slice(extra);
            objects.extend(pages.iter().map(|(content, _)| stream("", content.as_bytes())));
            file(&objects)
        }
    }

    type Rgb = [u8; 3];

    /// The colors of the squares in the rows at y 0 and y 10 of each page of `pdf`, rendered in
    /// `order` with one cache; `None` for a row whose squares differ.
    fn rows(pdf: &[u8], order: [usize; 3], settings: &InterpreterSettings) -> [[Option<Rgb>; 2]; 3] {
        let pdf = craft_pdf::open_slice(pdf, None).unwrap();
        let cache = RenderCache::new();
        let mut pages = [[None; 2]; 3];
        for page in order {
            let raster = raster::render(&pdf.pages()[page], &cache, settings, &Options { background: [255; 4], ..Default::default() }).unwrap();
            assert!(raster.diagnostics.is_empty(), "{:?}", raster.diagnostics);
            // Two pixels per square: the pattern square holds two paints.
            let row = |y: usize| {
                let pixel = |x: usize| -> Rgb { raster.bytes()[(y * WIDTH + x) * 4..][..3].try_into().unwrap() };
                let colors: Vec<Rgb> = (0..SQUARES * 2).map(|half| pixel(half * 5 + 2)).collect();
                let same = colors.iter().all(|color| color.iter().zip(colors[0]).all(|(a, b)| a.abs_diff(b) <= 1));
                if !same {
                    eprintln!("page {page}, row at {y}: {colors:?}");
                }
                same.then_some(colors[0])
            };
            pages[page] = [row(15), row(5)];
        }
        pages
    }

    fn all_differ(colors: [Rgb; 3]) -> bool {
        colors[0] != colors[1] && colors[1] != colors[2] && colors[0] != colors[2]
    }

    /// Two pages with different defaults and one with none draw the same objects: on each page the
    /// ink has one color in every space, the page's own, whichever page is drawn first.
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn a_default_replaces_the_device_space_under_a_special_space() {
        for family in &FAMILIES {
            let squares = format!("{0} 1 0 0 1 0 10 cm {0}", family.squares());
            let [first, second, none] = [family.default_space(0), family.default_space(1), String::new()].map(|default| family.resources(&default));
            let pdf = family.pdf([(&squares, &first), (&squares, &second), (&squares, &none)], &[]);
            for order in [[0, 1, 2], [2, 1, 0]] {
                let pages = rows(&pdf, order, &Default::default());
                let colors = pages.map(|[lower, upper]| {
                    assert_eq!(lower, upper, "{}", family.device);
                    lower.unwrap_or_else(|| panic!("{} {order:?}: the ink has several colors on a page", family.device))
                });
                assert!(all_differ(colors), "{} {order:?}: each page draws in its own default: {colors:?}", family.device);
            }
        }
    }

    /// A form and a Type 3 glyph with resources of their own draw in their own default beside a
    /// page that draws in another or in none; a form without resources draws in its page's.
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn nested_content_draws_special_spaces_in_its_own_default() {
        for family in &FAMILIES {
            let own = family.resources(&family.default_space(1));
            let form = format!("/Type /XObject /Subtype /Form /BBox [0 0 {WIDTH} 10]");
            let extra = [
                stream(&format!("{form} /Resources << {own} >>"), family.squares().as_bytes()),
                stream(&form, family.squares().as_bytes()),
                format!(
                    "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 {WIDTH} 10] /FontMatrix [1 0 0 1 0 0] /FirstChar 97 /LastChar 97 /Widths [{WIDTH}] \
                     /Encoding << /Differences [97 /a] >> /CharProcs << /a 19 0 R >> /Resources << {own} >> >>"
                )
                .into_bytes(),
                stream("", format!("{WIDTH} 0 d0 {}", family.squares()).as_bytes()),
            ];
            let resources = |default: &str| {
                let resources = family.resources(default).replace("/XObject <<", "/XObject << /Own 16 0 R /Inherits 17 0 R");
                format!("{resources} /Font << /T 18 0 R >>")
            };
            let (first, none) = (resources(&family.default_space(0)), resources(""));
            let beside = |nested: &str| format!("q {nested} Q 1 0 0 1 0 10 cm {}", family.squares());
            let (own, glyph, inherits) = (beside("/Own Do"), beside("BT /T 1 Tf (a) Tj ET"), beside("/Inherits Do"));
            for nested in [&own, &glyph] {
                let pages = rows(&family.pdf([(nested, &first), (nested, &none), (&inherits, &first)], &extra), [0, 1, 2], &Default::default());
                let [[Some(in_first), Some(page_first)], [Some(in_none), Some(page_none)], [Some(inherited), Some(page)]] = pages else {
                    panic!("{}: the ink has several colors in a row: {pages:?}", family.device)
                };
                assert_eq!(in_first, in_none, "{}: the nested content's own default", family.device);
                assert!(all_differ([in_first, page_first, page_none]), "{}: {pages:?}", family.device);
                assert_eq!([inherited, page], [page_first; 2], "{}: the page's default", family.device);
            }
        }
    }

    /// Plates separate a color by its inks, so no default moves them.
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn a_default_leaves_the_plates_of_special_spaces_alone() {
        let family = &FAMILIES[0];
        let [first, second, none] = [family.default_space(0), family.default_space(1), String::new()].map(|default| family.resources(&default));
        let paint = "/Idx cs 0 scn 0 0 10 10 re f q 10 0 0 10 10 0 cm /ImIdx Do Q /Sep cs 1 scn 20 0 10 10 re f";
        let pdf = family.pdf([(paint, &first), (paint, &second), (paint, &none)], &[]);
        let pdf = craft_pdf::open_slice(&pdf, None).unwrap();
        for spots_as_process in [false, true] {
            let cache = RenderCache::new();
            // The composite render fills the cache with the spaces read with a default.
            let films = [None, Some(Ink::Cyan), Some(Ink::Magenta)].map(|ink| {
                let plate = ink.map(|ink| Plate { ink, overprint: false, simulation: None, spots_as_process });
                let settings = InterpreterSettings { plate, ..Default::default() };
                [0, 1, 2].map(|page| raster::render(&pdf.pages()[page], &cache, &settings, &Options::default()).unwrap().bytes().to_vec())
            });
            let [composite, plates @ ..] = films;
            assert!(composite[0] != composite[2] && composite[1] != composite[2]);
            for [first, second, none] in plates {
                assert!(first == none && second == none, "spots as process: {spots_as_process}");
            }
        }
    }
}
