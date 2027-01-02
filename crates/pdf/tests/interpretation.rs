//! Integration tests of craft-pdf: interpretation.

#![cfg(feature = "read")]
#![allow(clippy::unwrap_used, clippy::panic)]

// A CID that is its character's vertical form draws a substitute's vertical glyph.
#[cfg(feature = "interpret")]
#[path = "interpretation/vertical_forms.rs"]
mod vertical_forms;

// A code its CMap leaves unmapped takes its whole length.
#[cfg(feature = "interpret")]
#[path = "interpretation/unmapped_codes.rs"]
mod unmapped_codes;

// A CMap uses the one that its stream dictionary names or holds.
#[cfg(feature = "interpret")]
#[path = "interpretation/used_cmaps.rs"]
mod used_cmaps;

// A glyph that two codes share has the width of each.
#[cfg(feature = "raster")]
#[path = "interpretation/outline_widths.rs"]
mod outline_widths;

#[cfg(feature = "interpret")]
#[test]
fn stitching_functions_use_the_declared_bounds_for_encoding() {
    use craft_pdf::interpret::Function;
    use craft_pdf::syntax::object::{FromBytes, Object};

    let object = Object::from_bytes(
        b"<< /FunctionType 3 /Domain [0 1] /Bounds [0.75] /Encode [1 0 1 0]
            /Functions [
                << /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 1 >>
                << /FunctionType 2 /Domain [0 1] /C0 [0.25] /C1 [1] /N 1 >>
            ] /Range [0.125 1] >>",
    )
    .unwrap();
    let function = Function::new(&object).unwrap();
    for (input, expected) in [(0., 1.), (0.375, 0.5), (0.75, 1.), (0.875, 0.625), (1., 0.25)] {
        let output = function.eval([input].into_iter().collect()).unwrap();
        assert_eq!(output.as_slice(), &[expected], "input {input}");
    }
}

#[cfg(feature = "interpret")]
#[path = "interpretation/symbolic_truetype_named_encoding.rs"]
mod symbolic_truetype_named_encoding;

#[cfg(feature = "interpret")]
mod device {
    use craft_pdf::interpret::{
        BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
        TransformExt, font::Glyph,
    };
    use kurbo::{Affine, BezPath, Rect, Shape as _};

    /// Records the clips the interpreter applies, alongside the paths painted under them.
    #[derive(Default)]
    struct ClipDevice {
        clips: Vec<BezPath>,
        paths: usize,
    }

    impl Device<'_> for ClipDevice {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'_>, _: &PathDrawMode) {
            self.paths += 1;
        }
        fn push_clip_path(&mut self, clip_path: &ClipPath) {
            self.clips.push(clip_path.path.clone());
        }
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
        fn draw_glyph(&mut self, _: &Glyph<'_>, _: Affine, _: Affine, _: &Paint<'_>, _: &GlyphDrawMode) {}
        fn draw_image(&mut self, _: Image<'_, '_>, _: Affine) {}
        fn pop_clip_path(&mut self) {}
        fn pop_transparency_group(&mut self) {}
    }

    fn clips_of(content: &str) -> ClipDevice {
        clips_with_appearance(content, None)
    }

    fn clips_with_appearance(content: &str, appearance: Option<&str>) -> ClipDevice {
        let annots = if appearance.is_some() { "/Annots [6 0 R]" } else { "" };
        let appearance = appearance.map_or_else(String::new, |ops| {
            format!(
                "6 0 obj << /Type /Annot /Subtype /Square /Rect [0 0 30 15] /AP << /N 7 0 R >> >> endobj\n7 0 obj << /Type /XObject /Subtype /Form /BBox [0 0 30 15] /Length {} >> stream\n{ops}\nendstream endobj\n",
                ops.len()
            )
        });
        let bytes = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 20] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> /XObject << /Square 8 0 R >> >> {annots} >> endobj\n4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >> endobj\n{appearance}8 0 obj << /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Length 14 >> stream\n0 0 10 10 re f\nendstream endobj\ntrailer << /Root 1 0 R >>\n%%EOF",
            content.len()
        );
        interpret_clips(&bytes)
    }

    fn interpret_clips(bytes: &str) -> ClipDevice {
        let pdf = craft_pdf::open_slice(bytes.as_bytes(), None).unwrap();
        let page = &pdf.pages()[0];
        let cache = InterpreterCache::new();
        let mut context = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, 40.0, 20.0),
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        let mut device = ClipDevice::default();
        craft_pdf::interpret_page(page, &mut context, &mut device).unwrap();
        device
    }

    #[test]
    fn a_form_hidden_by_disjoint_clips_does_not_walk_its_artwork() {
        let visible = clips_of("/Square Do");
        assert_eq!(visible.paths, 1);
        let after_hidden = clips_of("q 0 0 10 10 re W n 20 0 10 10 re W n /Square Do Q /Square Do");
        assert_eq!(after_hidden.paths, visible.paths);
    }

    /// PdfCraft #8924: the Type0 substitute must draw each mapped caron as well as its base.
    #[test]
    fn unembedded_arial_cid_letters_draw_their_mapped_carons() {
        let pairs = [(0x010C, 'C'), (0x010D, 'c'), (0x011B, 'e'), (0x0148, 'n'), (0x0159, 'r')];
        let mut mappings = String::new();
        let mut content = String::new();
        for (i, (accented, plain)) in pairs.into_iter().enumerate() {
            for (j, scalar) in [accented, u32::from(plain)].into_iter().enumerate() {
                let code = 0x0200 + i * 2 + j;
                mappings.push_str(&format!("<{code:04X}> <{scalar:04X}>\n"));
                content.push_str(&format!("q BT 7 Tr /F1 12 Tf 4 4 Td <{code:04X}> Tj ET 0 0 40 20 re f Q\n"));
            }
        }
        let cmap =
            format!("begincmap /CMapType 2 def 1 begincodespacerange <0000> <FFFF> endcodespacerange 10 beginbfchar\n{mappings}endbfchar endcmap");
        let pdf = format!(
            "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 20] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >> endobj
4 0 obj << /Length {} >> stream
{content}endstream endobj
5 0 obj << /Type /Font /Subtype /Type0 /BaseFont /Arial /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 7 0 R >> endobj
6 0 obj << /Type /Font /Subtype /CIDFontType2 /BaseFont /Arial /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> >> endobj
7 0 obj << /Length {} >> stream
{cmap}
endstream endobj
trailer << /Root 1 0 R >>
%%EOF",
            content.len(),
            cmap.len()
        );
        let device = interpret_clips(&pdf);
        assert_eq!(device.clips.len(), 2 * pairs.len());
        for (letters, paths) in pairs.iter().zip(device.clips.as_chunks::<2>().0) {
            let (accented, plain) = (&paths[0], &paths[1]);
            assert!(!plain.is_empty());
            assert!(accented.elements().starts_with(plain.elements()), "{letters:?}: keeps the base outline");
            assert!(accented.elements().len() > plain.elements().len(), "{letters:?}: adds the caron");
        }
    }

    #[test]
    fn unembedded_italic_arial_cid_slants_composed_caron_without_descriptor_flag() {
        let clip_pair = |font_name: &str, descriptor: Option<u32>| {
            let mappings = "<0200> <010C>\n<0201> <0043>\n";
            let content = "q BT 7 Tr /F1 12 Tf 4 4 Td <0200> Tj ET 0 0 40 20 re f Q\n\
                           q BT 7 Tr /F1 12 Tf 4 4 Td <0201> Tj ET 0 0 40 20 re f Q\n";
            let cmap =
                format!("begincmap /CMapType 2 def 1 begincodespacerange <0000> <FFFF> endcodespacerange 2 beginbfchar\n{mappings}endbfchar endcmap");
            let descriptor_ref = if descriptor.is_some() { " /FontDescriptor 8 0 R" } else { "" };
            let descriptor_obj = descriptor
                .map_or_else(String::new, |flags| format!("8 0 obj << /Type /FontDescriptor /FontName /{font_name} /Flags {flags} >> endobj\n"));
            let pdf = format!(
                "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 20] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >> endobj
4 0 obj << /Length {} >> stream
{content}endstream endobj
5 0 obj << /Type /Font /Subtype /Type0 /BaseFont /{font_name} /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 7 0 R >> endobj
6 0 obj << /Type /Font /Subtype /CIDFontType2 /BaseFont /{font_name} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >>{descriptor_ref} >> endobj
7 0 obj << /Length {} >> stream
{cmap}
endstream endobj
{descriptor_obj}trailer << /Root 1 0 R >>
%%EOF",
                content.len(),
                cmap.len()
            );
            let device = interpret_clips(&pdf);
            assert_eq!(device.clips.len(), 2);
            (device.clips[0].clone(), device.clips[1].clone())
        };

        let (italic_no_flag, italic_base) = clip_pair("Arial,Italic", None);
        let (italic_with_flag, _) = clip_pair("Arial,Italic", Some(64));
        let (upright_accented, upright_base) = clip_pair("Arial", None);

        assert_eq!(italic_no_flag, italic_with_flag, "name-selected italic CID substitute matches flagged italic");

        let accent_shift = |accented: &BezPath, plain: &BezPath| {
            let accent = BezPath::from_iter(accented.elements()[plain.elements().len()..].iter().copied());
            accent.bounding_box().center().x - plain.bounding_box().center().x
        };
        assert!(
            accent_shift(&italic_no_flag, &italic_base) > accent_shift(&upright_accented, &upright_base),
            "composed caron over C in Arial,Italic without Flags sits further right than in upright Arial"
        );
    }

    /// A text object's glyph outlines are accumulated into a clip at `ET`. When no glyph is
    /// shown, or all shown glyphs have no outline (such as a space), no clipping occurs
    /// (ISO 32000-1:2008, 9.3.6).
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn outline_less_glyphs_leave_the_clip_unchanged() {
        // A space contributes no glyph outline, so it leaves the clip unchanged in every clipping mode.
        for mode in 4..=7 {
            let empty = clips_of(&format!("q BT {mode} Tr /F1 12 Tf 4 4 Td ( ) Tj ET 1 0 0 rg 0 0 40 20 re f Q"));
            assert!(empty.clips.is_empty(), "mode {mode}: an outline-less glyph does not clip");
            assert_eq!(empty.paths, 1);
        }

        // Visible glyphs in the same mode clip to their outlines, as they always did: one clip, not
        // empty, and the fill still painted beneath it (noted in review).
        let visible = clips_of("q BT 7 Tr /F1 12 Tf 4 4 Td (H) Tj ET 1 0 0 rg 0 0 40 20 re f Q");
        assert_eq!(visible.clips.len(), 1, "the glyph outline is applied as the clip");
        assert!(!visible.clips[0].is_empty(), "and it holds the outline");
        assert_eq!(visible.paths, 1);

        // A clipping mode with no glyph shown at all leaves the clipping path alone.
        let none = clips_of("q BT 7 Tr /F1 12 Tf 4 4 Td ET 1 0 0 rg 0 0 40 20 re f Q");
        assert!(none.clips.is_empty(), "nothing was shown, so nothing clips");
        assert_eq!(none.paths, 1);

        // No text object: the fill is unclipped, as it always was.
        let plain = clips_of("q 1 0 0 rg 0 0 40 20 re f Q");
        assert!(plain.clips.is_empty(), "nothing clips the fill");
        assert_eq!(plain.paths, 1);

        // A painting mode never clips, outline or not.
        let painting = clips_of("q BT 0 Tr /F1 12 Tf 4 4 Td ( ) Tj ET 1 0 0 rg 0 0 40 20 re f Q");
        assert!(painting.clips.is_empty(), "a painting text mode never clips");
        assert_eq!(painting.paths, 1);
    }

    /// Counts what reaches it; `culls` is its answer to `culls_outside_view`.
    #[derive(Default)]
    struct CullDevice {
        culls: bool,
        paths: usize,
        images: usize,
    }

    impl Device<'_> for CullDevice {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'_>, _: &PathDrawMode) {
            self.paths += 1;
        }
        fn push_clip_path(&mut self, _: &ClipPath) {}
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
        fn draw_glyph(&mut self, _: &Glyph<'_>, _: Affine, _: Affine, _: &Paint<'_>, _: &GlyphDrawMode) {}
        fn draw_image(&mut self, _: Image<'_, '_>, _: Affine) {
            self.images += 1;
        }
        fn pop_clip_path(&mut self) {}
        fn pop_transparency_group(&mut self) {}
        fn culls_outside_view(&mut self) -> bool {
            self.culls
        }
    }

    /// A 100 × 100 pt page drawing `content`, where `/F` is a form with `/BBox [0 0 50 50]` and
    /// `/Matrix [matrix]` filling its box, and `/Im` a 1 × 1 image.
    fn culled(culls: bool, content: &str, matrix: &str) -> CullDevice {
        let form = "0 g 0 0 50 50 re f";
        let bytes = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /XObject << /F 5 0 R /Im 6 0 R >> >> >> endobj\n4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n5 0 obj << /Type /XObject /Subtype /Form /BBox [0 0 50 50] /Matrix [{matrix}] /Length {} >> stream\n{form}\nendstream endobj\n6 0 obj << /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 1 >> stream\n\0\nendstream endobj\ntrailer << /Root 1 0 R >>\n%%EOF",
            content.len(),
            form.len()
        );
        let pdf = craft_pdf::open_slice(bytes.as_bytes(), None).unwrap();
        let page = &pdf.pages()[0];
        let cache = InterpreterCache::new();
        let mut context = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, 100.0, 100.0),
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        let mut device = CullDevice { culls, ..Default::default() };
        craft_pdf::interpret_page(page, &mut context, &mut device).unwrap();
        device
    }

    /// Craft patch (viewport cull), adapted from pdfcer (MIT, same author): for a device that shows only
    /// its area, a form or image placed wholly outside the area in force -- off the canvas, or
    /// outside the clip -- is not run or decoded. A device that doesn't say so is given all of it.
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn a_device_that_shows_only_its_area_is_not_given_what_lies_outside_it() {
        let paths = |culls, content, matrix| culled(culls, content, matrix).paths;
        assert_eq!(paths(true, "/F Do", "1 0 0 1 120 0"), 0, "its matrix places the form right of the canvas");
        assert_eq!(paths(true, "q 1 0 0 1 0 160 cm /F Do Q", "1 0 0 1 0 0"), 0, "the matrix in force places it above");
        assert_eq!(paths(true, "60 60 40 40 re W n /F Do", "1 0 0 1 0 0"), 0, "on the canvas, outside the clip");
        assert_eq!(paths(true, "/F Do", "1 0 0 1 80 0"), 1, "partly on the canvas");
        assert_eq!(paths(true, "/F Do", "0 1 -1 0 40 0"), 1, "rotated onto the canvas");
        assert_eq!(paths(false, "/F Do", "1 0 0 1 120 0"), 1, "a device that keeps everything");

        let images = |culls, content| culled(culls, content, "1 0 0 1 0 0").images;
        assert_eq!(images(true, "q 10 0 0 10 120 20 cm /Im Do Q"), 0, "an image right of the canvas");
        assert_eq!(images(true, "q 10 0 0 10 95 20 cm /Im Do Q"), 1, "an image partly on it");
        assert_eq!(images(false, "q 10 0 0 10 120 20 cm /Im Do Q"), 1, "kept by a device that keeps everything");
    }

    /// A text object's clip uses every glyph's transform at the show, across inner `q/Q`.
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn pending_text_clip_survives_q_and_uses_each_glyph_transform() {
        let begin = "BT 7 Tr /F1 12 Tf 4 4 Td";
        let expected = clips_of(&format!("{begin} (H) Tj 16 0 Td (H) Tj ET"));
        assert_eq!(expected.clips.len(), 1);
        let nested = clips_of(&format!("{begin} (H) Tj q 1 0 0 1 16 0 cm 0 0 Td (H) Tj Q ET"));
        assert_eq!(nested.clips, expected.clips);
        let empty = clips_of(&format!("{begin} q ( ) Tj Q ET"));
        assert!(empty.clips.is_empty(), "an outline-less glyph inside q/Q does not clip");
        let mixed = clips_of(&format!("{begin} (H) Tj q ( ) Tj Q ET"));
        let one = clips_of(&format!("{begin} (H) Tj ET"));
        assert_eq!(mixed.clips, one.clips, "a space does not change a real glyph clip");
    }

    /// Once `ET` consumes a text clip, a saved graphics state cannot bring it back.
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn consumed_text_clip_is_not_restored_at_q() {
        let clips = clips_of("BT 7 Tr /F1 12 Tf 4 4 Td (H) Tj q ET Q ET");
        assert_eq!(clips.clips.len(), 1);
    }

    /// An unterminated text object on the page does not affect appearance drawing.
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn unfinished_page_text_clip_stays_out_of_annotation_appearance() {
        let appearance = Some("ET 1 0 0 rg 0 0 30 15 re f");
        let clean = clips_with_appearance("", appearance);
        assert_eq!(clean.paths, 1, "the appearance paints");
        let malformed = clips_with_appearance("Q BT 7 Tr /F1 12 Tf 4 4 Td (H) Tj q", appearance);
        assert_eq!(malformed.paths, clean.paths);
        assert_eq!(malformed.clips, clean.clips);
    }
}

/// What the clip does to the page, rendered: the device test above shows the clip the interpreter
/// sets, this shows the pixels it leaves (noted in review).
#[cfg(all(feature = "raster", not(target_arch = "wasm32")))]
mod rendered {
    use craft_pdf::raster::{self, Options, RenderCache};

    /// The share of a 40 x 20 pt page painted red (the fill), after `text` and then the fill.
    fn red_share(text: &str) -> f64 {
        let content = format!("q {text} 1 0 0 rg 0 0 40 20 re f Q");
        let bytes = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 20] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> /XObject << /Square 6 0 R >> >> >> endobj\n4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >> endobj\n6 0 obj << /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Length 14 >> stream\n0 0 10 10 re f\nendstream endobj\ntrailer << /Root 1 0 R >>\n%%EOF",
            content.len()
        );
        let pdf = craft_pdf::open_slice(bytes.as_bytes(), None).unwrap();
        let page = raster::render(&pdf.pages()[0], &RenderCache::new(), &Default::default(), &Options { background: [255; 4], ..Default::default() })
            .unwrap();
        let pixels = page.bytes().as_chunks::<4>().0;
        let red = pixels.iter().filter(|p| p[0] > 200 && p[1] < 80 && p[2] < 80).count();
        red as f64 / pixels.len() as f64
    }

    #[test]
    fn outline_less_text_leaves_paint_visible_and_a_real_outline_clips_it() {
        assert!(red_share("") > 0.99, "no text object: the fill covers the page");
        assert!(red_share("BT 7 Tr /F1 12 Tf 4 4 Td ( ) Tj ET") > 0.99, "outline-less text leaves the fill visible");
        let through = red_share("BT 7 Tr /F1 12 Tf 4 4 Td (H) Tj ET");
        assert!(through > 0.02 && through < 0.5, "visible glyphs in 7 Tr: the fill shows through the H only ({through})");
        assert!(red_share("BT 7 Tr /F1 12 Tf 4 4 Td ET") > 0.99, "no glyph shown: the clip is unchanged");
    }
}

/// A path reaches the device as a rectangle only when it is one. A five-point open polyline whose
/// points reach every corner of its own bounding box (VectorCraft #2920, a zigzag in an `.ai`
/// file) used to be drawn as that box.
#[cfg(feature = "interpret")]
mod rectangles {
    use craft_pdf::interpret::{
        BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
        TransformExt, font::Glyph,
    };
    use kurbo::{Affine, BezPath, Rect};

    #[derive(Default)]
    struct Shapes {
        rects: usize,
        paths: Vec<BezPath>,
        clips: usize,
    }

    impl Device<'_> for Shapes {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, path: &BezPath, _: Affine, _: &Paint<'_>, _: &PathDrawMode) {
            self.paths.push(path.clone());
        }
        fn draw_rect(&mut self, _: &Rect, _: Affine, _: &Paint<'_>, _: &PathDrawMode) {
            self.rects += 1;
        }
        fn push_clip_path(&mut self, _: &ClipPath) {
            self.clips += 1;
        }
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
        fn draw_glyph(&mut self, _: &Glyph<'_>, _: Affine, _: Affine, _: &Paint<'_>, _: &GlyphDrawMode) {}
        fn draw_image(&mut self, _: Image<'_, '_>, _: Affine) {}
        fn pop_clip_path(&mut self) {}
        fn pop_transparency_group(&mut self) {}
    }

    fn draw(content: &str) -> Shapes {
        let bytes = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 120 60] /Contents 4 0 R >> endobj\n4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\ntrailer << /Root 1 0 R >>\n%%EOF",
            content.len()
        );
        let pdf = craft_pdf::open_slice(bytes.as_bytes(), None).unwrap();
        let page = &pdf.pages()[0];
        let cache = InterpreterCache::new();
        let mut context = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, 120.0, 60.0),
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        let mut shapes = Shapes::default();
        craft_pdf::interpret_page(page, &mut context, &mut shapes).unwrap();
        shapes
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn a_closed_path_through_the_corners_out_of_order_is_not_a_rectangle() {
        // A bow tie: every point is a corner of the bounding box, but two sides are diagonals.
        let shapes = draw("0 0 0 RG 10 10 m 50 40 l 10 40 l 50 10 l h S");
        assert_eq!(shapes.rects, 0);
        assert_eq!(shapes.paths.len(), 1);
    }
}

/// A simple font the document names but doesn't embed is drawn with a stand-in, each glyph
/// narrowed to a narrower `/Widths` advance so neighbours don't overlap. A `/Widths` entry of 0
/// is no width to narrow to: the glyph was scaled to nothing and vanished, where PDFium and
/// pdf.js draw the stand-in's shape and only move on by the declared 0 (pdfcraft #8524, an
/// unembedded `Arial-BoldMT` whose `/Widths` holds zeros for the letters of its headings).
#[cfg(all(feature = "raster", not(target_arch = "wasm32")))]
mod zero_width_stand_in {
    use craft_pdf::raster::{self, Options, RenderCache};

    /// The columns holding dark pixels when `H` is shown at 24 pt in an unembedded `Arial-BoldMT`
    /// whose `/Widths` gives the letter `width`, on a 60 × 30 pt page.
    fn dark_columns(width: u32) -> Vec<u32> {
        let content = "BT /F1 24 Tf 4 6 Td (H) Tj ET";
        let bytes = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 60 30] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj\n4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n5 0 obj << /Type /Font /Subtype /TrueType /BaseFont /Arial-BoldMT /Encoding /WinAnsiEncoding /FirstChar 72 /LastChar 72 /Widths [{width}] /FontDescriptor 6 0 R >> endobj\n6 0 obj << /Type /FontDescriptor /FontName /Arial-BoldMT /Flags 32 /FontBBox [-600 -200 2000 1000] /ItalicAngle 0 /Ascent 900 /Descent -200 /CapHeight 700 /StemV 140 /FontWeight 700 >> endobj\ntrailer << /Root 1 0 R >>\n%%EOF",
            content.len()
        );
        let pdf = craft_pdf::open_slice(bytes.as_bytes(), None).unwrap();
        let page = raster::render(&pdf.pages()[0], &RenderCache::new(), &Default::default(), &Options { background: [255; 4], ..Default::default() })
            .unwrap();
        let pixels = page.bytes().as_chunks::<4>().0;
        let width = page.width as usize;
        (0..width).filter(|&x| pixels.iter().skip(x).step_by(width).any(|p| p[0] < 128)).map(|x| x as u32).collect()
    }

    #[test]
    fn a_zero_width_keeps_the_stand_ins_glyph_shape() {
        let natural = dark_columns(722);
        let zero = dark_columns(0);
        assert!(!zero.is_empty(), "the H is drawn");
        // Helvetica-Bold's H is 722 units wide, so a 722 advance leaves it as it is; the zero
        // advance draws the same shape.
        assert_eq!(zero, natural, "the glyph is the stand-in's own, not scaled to nothing");
        // A narrower advance still narrows the glyph: 300 units at 24 pt is 7.2 pt.
        let narrowed = dark_columns(300);
        assert!(!narrowed.is_empty() && narrowed.len() <= 9, "narrowed to its advance: {narrowed:?}");
        assert!(narrowed.len() < zero.len(), "{narrowed:?} vs {zero:?}");
    }

    /// The columns holding dark pixels when `H` is shown at 24 pt in a Type 0 font over an
    /// unembedded CIDFontType2 whose `/W` gives CID 1 (the `H`) `width`, or no width when `None`.
    /// The font's name matches no standard font, so the resolver's OpenType stand-in draws it.
    fn cid_dark_columns(width: Option<u32>) -> Vec<u32> {
        use craft_pdf::interpret::InterpreterSettings;
        use craft_pdf::interpret::font::FontQuery;
        use std::sync::Arc;

        let content = "BT /F1 24 Tf 4 6 Td <0001> Tj ET";
        let cmap = "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /Test def 1 begincodespacerange <0000> <FFFF> endcodespacerange 1 beginbfchar <0001> <0048> endbfchar endcmap CMapName currentdict /CMap defineresource pop end end";
        let w = width.map(|w| format!("/W [1 [{w}]]")).unwrap_or_default();
        let bytes = format!(
            "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 60 30] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /Font /Subtype /Type0 /BaseFont /Drawing-Regular /Encoding /Identity-H /DescendantFonts [7 0 R] /ToUnicode 8 0 R >> endobj
6 0 obj << /Type /FontDescriptor /FontName /Drawing-Regular /Flags 32 /FontBBox [-600 -200 2000 1000] /ItalicAngle 0 /Ascent 900 /Descent -200 /CapHeight 700 /StemV 80 >> endobj
7 0 obj << /Type /Font /Subtype /CIDFontType2 /BaseFont /Drawing-Regular /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 6 0 R {w} /CIDToGIDMap /Identity >> endobj
8 0 obj << /Length {} >> stream
{cmap}
endstream endobj
trailer << /Root 1 0 R >>
%%EOF",
            content.len(),
            cmap.len()
        );
        let defaults = InterpreterSettings::default();
        let standard = defaults.font_resolver.clone();
        let settings = InterpreterSettings {
            font_resolver: Arc::new(move |query: &FontQuery| match query {
                FontQuery::Fallback(_) => Some((Arc::new(include_bytes!("../../font-subset/tests/data/abeezee/ABeeZee-Regular.ttf").as_slice()), 0)),
                _ => standard(query),
            }),
            ..defaults
        };
        let pdf = craft_pdf::open_slice(bytes.as_bytes(), None).unwrap();
        let page = raster::render(&pdf.pages()[0], &RenderCache::new(), &settings, &Options { background: [255; 4], ..Default::default() }).unwrap();
        let pixels = page.bytes().as_chunks::<4>().0;
        let width = page.width as usize;
        (0..width).filter(|&x| pixels.iter().skip(x).step_by(width).any(|p| p[0] < 128)).map(|x| x as u32).collect()
    }

    /// A CID font's stand-in is stretched to its `/W` width, and a `/W` of 0 scaled it to
    /// nothing in the same way.
    #[test]
    fn a_zero_cid_width_keeps_the_stand_ins_glyph_shape() {
        let natural = cid_dark_columns(None);
        let zero = cid_dark_columns(Some(0));
        assert!(!natural.is_empty(), "the H is drawn at the stand-in's own width");
        assert_eq!(zero, natural, "the glyph is the stand-in's own, not scaled to nothing");
        let narrowed = cid_dark_columns(Some(300));
        assert!(!narrowed.is_empty() && narrowed.len() < natural.len(), "{narrowed:?} vs {natural:?}");
    }
}

#[cfg(feature = "interpret")]
mod image_limits {
    use craft_pdf::interpret::{
        BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, ImageData, InterpreterCache, InterpreterSettings, InterpreterWarning, Paint,
        PathDrawMode, SoftMask, TransformExt, font::Glyph, pattern::Pattern,
    };
    use craft_pdf::syntax::DecodeLimits;
    use kurbo::{Affine, BezPath, Rect};
    use std::sync::{Arc, Mutex};

    /// The samples and alpha of a raster image.
    type Pixels = (Vec<u8>, Option<Vec<u8>>);

    /// The RGB and grayscale output of each raster image (`None`: that layout was not returned).
    #[derive(Default)]
    struct Images(Vec<Option<Pixels>>, Vec<Option<Pixels>>);

    impl Images {
        /// The RGB samples of each image, without alpha.
        fn rgb(&self) -> Vec<Option<Vec<u8>>> {
            self.0.iter().map(|i| i.as_ref().map(|(rgb, _)| rgb.clone())).collect()
        }
    }

    impl<'a> Device<'a> for Images {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, _: &BezPath, _: Affine, paint: &Paint<'a>, _: &PathDrawMode) {
            if let Paint::Pattern(pattern) = paint
                && let Pattern::Tiling(cell) = &**pattern
            {
                cell.interpret(self, Affine::IDENTITY, false);
            }
        }
        fn push_clip_path(&mut self, _: &ClipPath) {}
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
        fn draw_glyph(&mut self, glyph: &Glyph<'a>, transform: Affine, glyph_transform: Affine, paint: &Paint<'a>, _: &GlyphDrawMode) {
            if let Glyph::Type3(glyph) = glyph {
                glyph.interpret(self, transform, glyph_transform, paint);
            }
        }
        fn draw_image(&mut self, image: Image<'a, '_>, _: Affine) {
            let mut rgb = None;
            let mut gray = None;
            if let Image::Raster(r) = image {
                r.with_rgba(
                    |img, alpha| match img {
                        ImageData::Rgb(d) => rgb = Some((d.data, alpha.map(|a| a.data))),
                        ImageData::Luma(d) => gray = Some((d.data, alpha.map(|a| a.data))),
                    },
                    None,
                );
            }
            self.0.push(rgb);
            self.1.push(gray);
        }
        fn pop_clip_path(&mut self) {}
        fn pop_transparency_group(&mut self) {}
    }

    /// A page that draws a 4 × 2 `DeviceRGB` image of 8-bit samples 0, 1, … 23, read with `limits`.
    /// The samples are one run-length literal run, written in hex.
    fn draw(limits: DecodeLimits) -> Images {
        draw_with(limits, RGB)
    }

    /// The color space and sample size of [`draw`]'s image.
    const RGB: &str = "/ColorSpace /DeviceRGB /BitsPerComponent 8";

    /// [`draw`], with `extra` in the image's dictionary instead of [`RGB`].
    fn draw_with(limits: DecodeLimits, extra: &str) -> Images {
        draw_samples(limits, extra, &(0..24).collect::<Vec<_>>())
    }

    fn draw_samples(limits: DecodeLimits, extra: &str, samples: &[u8]) -> Images {
        draw_objects(limits, &image(5, &format!("{SIZE} {extra}"), "", samples)).0
    }

    /// The size of [`draw`]'s image.
    const SIZE: &str = "/Width 4 /Height 2";

    /// Image object `n`: `data` as one run-length literal run, written in hex, that `codec`, if
    /// any, decodes last.
    fn image(n: u32, dict: &str, codec: &str, data: &[u8]) -> String {
        let run: Vec<u8> = [u8::try_from(data.len() - 1).unwrap()].into_iter().chain(data.iter().copied()).chain([128]).collect();
        let hex: String = run.iter().map(|b| format!("{b:02X}")).collect();
        format!(
            "{n} 0 obj << /Type /XObject /Subtype /Image /Filter [/ASCIIHexDecode /RunLengthDecode {codec}] {dict} /Length {} >> stream\n{hex}>\nendstream endobj\n",
            hex.len() + 1
        )
    }

    /// A page that draws image object 5 of `objects`, and the warnings it gave.
    fn draw_objects(limits: DecodeLimits, objects: &str) -> (Images, Vec<InterpreterWarning>) {
        draw_times(limits, objects, 1)
    }

    /// [`draw_objects`], with the image drawn `times` times.
    fn draw_times(limits: DecodeLimits, objects: &str, times: usize) -> (Images, Vec<InterpreterWarning>) {
        let content = "q 4 0 0 2 0 0 cm /Im0 Do Q ".repeat(times);
        let bytes = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 4 2] /Contents 4 0 R /Resources << /XObject << /Im0 5 0 R >> >> >> endobj\n4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n{objects}trailer << /Root 1 0 R >>\n%%EOF",
            content.len(),
        );
        images_and_warnings_of(bytes.as_bytes(), limits)
    }

    /// The images that the first page of the file `bytes`, read with `limits`, draws, and the
    /// warnings it gave.
    fn images_and_warnings_of(bytes: &[u8], limits: DecodeLimits) -> (Images, Vec<InterpreterWarning>) {
        let options = craft_pdf::OpenOptions { decode_limits: limits, ..Default::default() };
        let pdf = craft_pdf::open_slice_with_options(bytes, None, &options).unwrap();
        let page = &pdf.pages()[0];
        let cache = InterpreterCache::new();
        let warnings = Arc::new(Mutex::new(Vec::new()));
        let sink = warnings.clone();
        let settings = InterpreterSettings { warning_sink: Arc::new(move |warning| sink.lock().unwrap().push(warning)), ..Default::default() };
        let mut context = Context::new(page.initial_transform(true).to_kurbo(), Rect::new(0.0, 0.0, 4.0, 2.0), &cache, page.xref(), settings);
        let mut images = Images::default();
        craft_pdf::interpret_page(page, &mut context, &mut images).unwrap();
        let warnings = std::mem::take(&mut *warnings.lock().unwrap());
        (images, warnings)
    }

    /// Asserts that `warnings` holds `ContentTruncated` `times` times and nothing else.
    #[track_caller]
    fn assert_truncated(warnings: &[InterpreterWarning], times: usize) {
        assert!(warnings.iter().all(|w| matches!(w, InterpreterWarning::ContentTruncated)), "{warnings:?}");
        assert_eq!(warnings.len(), times);
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn an_image_cut_at_the_byte_limit_is_reported() {
        let object = image(5, &format!("{SIZE} {RGB}"), "", &(0..24).collect::<Vec<_>>());
        let low = |max| DecodeLimits::default().with_max_decoded_image(max);
        // Within a row, between the rows, and with nothing left to draw.
        for (max, drawn) in [(10, true), (12, true), (0, false)] {
            // Drawn again, the image comes from the cache and still lacks its samples.
            let (images, warnings) = draw_times(low(max), &object, 2);
            assert_eq!(images.rgb().iter().map(Option::is_some).collect::<Vec<_>>(), [drawn; 2], "limit {max}");
            assert_truncated(&warnings, 2);
        }
        assert_truncated(&draw_objects(low(24), &object).1, 0);
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn an_image_the_limit_took_nothing_from_is_not_reported() {
        let dict = format!("{SIZE} {RGB}");
        // The filter stops at twice the image's 24 bytes, with more to give.
        let (images, warnings) = draw_objects(DecodeLimits::default(), &image(5, &dict, "", &[7; 60]));
        assert_eq!(images.rgb(), [Some(vec![7; 24])]);
        assert_truncated(&warnings, 0);
        // The data has one of the two rows, and ends where the limit is.
        let (images, warnings) = draw_objects(DecodeLimits::default().with_max_decoded_image(12), &image(5, &dict, "", &[7; 12]));
        assert_eq!(images.rgb(), [Some(vec![7; 12])]);
        assert_truncated(&warnings, 0);
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn a_mask_cut_at_the_byte_limit_is_reported() {
        // The image's two one-bit rows fit the limit; its mask's eight samples do not.
        let gray = "/ColorSpace /DeviceGray /BitsPerComponent";
        let objects =
            [image(5, &format!("{SIZE} {gray} 1 /SMask 6 0 R"), "", &[0xAF, 0x51]), image(6, &format!("{SIZE} {gray} 8"), "", &[9; 8])].concat();
        let low = |max| DecodeLimits::default().with_max_decoded_image(max);
        assert_truncated(&draw_times(low(4), &objects, 2).1, 2);
        assert_truncated(&draw_objects(low(8), &objects).1, 0);
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn an_image_whose_codec_got_cut_data_is_reported() {
        // A blank 8 × 4 JBIG2 page: its information segment (30 bytes), then its end segment.
        let mut page = vec![0, 0, 0, 0, 48, 0, 1, 0, 0, 0, 19, 0, 0, 0, 8, 0, 0, 0, 4];
        page.extend_from_slice(&[0; 11]);
        page.extend_from_slice(&[0, 0, 0, 1, 49, 0, 1, 0, 0, 0, 0]);
        let object = image(5, "/Width 8 /Height 4 /ColorSpace /DeviceGray /BitsPerComponent 1", "/JBIG2Decode", &page);
        let low = |max| DecodeLimits::default().with_max_decoded_stream(max);
        // Within the information segment, which cannot be read then, and after it.
        for (max, drawn, times) in [(10, false, 1), (30, true, 1), (page.len(), true, 0)] {
            let (images, warnings) = draw_objects(low(max), &object);
            assert_eq!(images.0.iter().chain(&images.1).any(Option::is_some), drawn, "limit {max}");
            assert_truncated(&warnings, times);
        }
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn device_rgb_samples_arrive_as_written() {
        assert_eq!(draw(DecodeLimits::default()).0, [Some(((0..24).collect::<Vec<u8>>(), None))]);
        // An inverted `/Decode` inverts them.
        let inverted: Vec<u8> = (0..24).map(|s| 255 - s).collect();
        assert_eq!(draw_with(DecodeLimits::default(), &format!("{RGB} /Decode [1 0 1 0 1 0]")).rgb(), [Some(inverted)]);
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn a_color_key_mask_reads_device_rgb_samples() {
        // Pixels 0 (0, 1, 2) and 1 (3, 4, 5) have every sample in 0 to 5, so they are masked out.
        let images = draw_with(DecodeLimits::default(), &format!("{RGB} /Mask [0 5 0 5 0 5]"));
        assert_eq!(images.0, [Some(((0..24).collect::<Vec<u8>>(), Some(vec![0, 0, 255, 255, 255, 255, 255, 255])))]);
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn a_color_key_mask_of_an_emptied_gray_image_reads_its_padding() {
        // A 1-bit inverted gray image whose samples the byte limit leaves out: the missing samples
        // read as 0, white once inverted, and inside the key range, so every pixel is masked out.
        let images =
            draw_with(DecodeLimits::default().with_max_decoded_image(0), "/ColorSpace /DeviceGray /BitsPerComponent 1 /Decode [1 0] /Mask [0 0]");
        assert_eq!(images.0, [Some((vec![255; 24], Some(vec![0; 8])))]);
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn packed_gray_rows_decode_to_one_sample_per_pixel() {
        let dict = "/ColorSpace /DeviceGray /BitsPerComponent 1";
        // A four-pixel row occupies a byte. The low four padding bits differ between rows.
        let packed = [0xAF, 0x51];
        let gray = vec![255, 0, 255, 0, 0, 255, 0, 255];
        let image = draw_samples(DecodeLimits::default(), dict, &packed);
        assert_eq!(image.0, [None]);
        assert_eq!(image.1, [Some((gray.clone(), None))]);
        let inverted = draw_samples(DecodeLimits::default(), &format!("{dict} /Decode [1 0]"), &packed);
        assert_eq!(inverted.1, [Some((gray.iter().map(|v| 255 - v).collect(), None))]);

        let uncommon = draw_samples(DecodeLimits::default(), &format!("{dict} /Decode [0.25 0.75]"), &packed);
        let levels: Vec<u8> = gray.iter().flat_map(|v| [if *v == 0 { 64 } else { 191 }; 3]).collect();
        assert_eq!(uncommon.0, [Some((levels, None))]);

        let masked = draw_samples(DecodeLimits::default(), &format!("{dict} /Mask [0 0]"), &packed);
        let rgb: Vec<u8> = gray.iter().flat_map(|v| [*v; 3]).collect();
        assert_eq!(masked.0, [Some((rgb, Some(gray)))]);
        let truncated = draw_samples(DecodeLimits::default(), dict, &packed[..1]);
        let padded: Vec<u8> = [255, 0, 255, 0, 0, 0, 0, 0].into_iter().flat_map(|v| [v; 3]).collect();
        assert_eq!(truncated.0, [Some((padded, None))]);
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn the_pixel_limit_comes_from_the_document() {
        assert_eq!(draw(DecodeLimits::default().with_max_image_pixels(7)).0, [None], "8 pixels are past a limit of 7");
        assert_eq!(draw(DecodeLimits::default().with_max_image_pixels(8)).rgb(), [Some((0..24).collect::<Vec<u8>>())]);
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn the_image_byte_limit_comes_from_the_document() {
        // The run-length filter stops at 10 bytes: one row is left, its last two samples zero.
        let cut: Vec<u8> = (0..10).chain([0, 0]).collect();
        assert_eq!(draw(DecodeLimits::default().with_max_decoded_image(10)).rgb(), [Some(cut)]);
        assert_eq!(draw(DecodeLimits::default().with_max_decoded_image(1 << 40)).rgb(), [Some((0..24).collect::<Vec<u8>>())]);
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn the_pixel_limit_rises_with_the_images_own_data() {
        // One sample byte is stored in 7 bytes and two in 9, in a file of several hundred bytes.
        let dict = "/ColorSpace /DeviceGray /BitsPerComponent 1";
        let low = DecodeLimits::default().with_max_image_pixels(7);
        let raised = low.with_image_pixels_raise(1, 1 << 20);
        let drawn = |limits, samples: &[u8]| {
            let images = draw_samples(limits, dict, samples);
            images.0.iter().chain(&images.1).any(Option::is_some)
        };
        assert!(!drawn(low, &[0xAF, 0x51]), "8 pixels are past a limit of 7");
        assert!(!drawn(raised, &[0xAF]), "7 bytes of data allow 7 pixels");
        assert!(drawn(raised, &[0xAF, 0x51]), "9 bytes of data allow 9 pixels");
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn the_image_byte_limit_rises_with_the_images_own_data() {
        let low = DecodeLimits::default().with_max_decoded_image(10);
        let whole: Vec<u8> = (0..24).collect();
        assert_eq!(draw(low.with_decoded_image_raise(1, 1 << 20)).rgb(), [Some(whole)], "the stored data is longer than its 24 samples");
        // A raise to 12 bytes leaves the first of the two rows.
        assert_eq!(draw(low.with_decoded_image_raise(1, 12)).rgb(), [Some((0..12).collect::<Vec<u8>>())]);
    }

    /// A 4 × 2 `DeviceRGB` inline image of the samples `first`, `first` + 1, … in [`draw`]'s encoding.
    fn inline_image(first: u8) -> String {
        let hex: String = [23].into_iter().chain(first..first + 24).chain([128]).map(|b| format!("{b:02X}")).collect();
        format!("BI /W 4 /H 2 /CS /RGB /BPC 8 /F [/AHx /RL] ID {hex}> EI")
    }

    /// Draws an inline image in each kind of content, read with `limits`: the samples start at 0 in
    /// the page, 30 in a form, 60 in the cell of a tiling pattern and 90 in a Type 3 glyph.
    #[cfg(feature = "test-support")]
    fn draw_inline(limits: DecodeLimits) -> Images {
        // The first 64 KiB window ends inside the inline image, so the next window reads it again.
        let padding = " ".repeat((64 << 10) - 64);
        let bytes = craft_pdf::testing::Pdf::new()
            .obj("<< /Type /Catalog /Pages 2 0 R >>")
            .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
            .obj("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 4 2] /Contents 4 0 R /Resources << /XObject << /Fm 5 0 R >> /Pattern << /P 6 0 R >> /Font << /F 7 0 R >> >> >>")
            .stream("", format!("{padding}{} /Fm Do /Pattern cs /P scn 0 0 1 1 re f BT /F 1 Tf (a) Tj ET", inline_image(0)))
            .stream("/Type /XObject /Subtype /Form /BBox [0 0 4 2]", inline_image(30))
            .stream("/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 1 1] /XStep 1 /YStep 1 /Resources << >>", inline_image(60))
            .obj("<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] /CharProcs << /a 8 0 R >> /Encoding << /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths [1] /Resources << >> >>")
            .stream("", format!("1 0 d0 {}", inline_image(90)))
            .build();
        images_and_warnings_of(&bytes, limits).0
    }

    #[cfg(feature = "test-support")]
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn inline_images_have_the_documents_limits_in_every_kind_of_content() {
        let whole = [0, 30, 60, 90].map(|first| Some((first..first + 24).collect::<Vec<u8>>()));
        let cut = [0, 30, 60, 90].map(|first| Some((first..first + 10).chain([0, 0]).collect::<Vec<u8>>()));
        assert_eq!(draw_inline(DecodeLimits::default()).rgb(), whole);
        assert_eq!(draw_inline(DecodeLimits::default().with_max_image_pixels(8)).rgb(), whole);
        let refused = draw_inline(DecodeLimits::default().with_max_image_pixels(7));
        assert_eq!((refused.0, refused.1), (vec![None; 4], vec![None; 4]), "8 pixels are past a limit of 7");
        let low = DecodeLimits::default().with_max_decoded_image(10);
        assert_eq!(draw_inline(low).rgb(), cut);
        // No `endstream` marks the end of an inline image, so the length of its data raises nothing.
        assert_eq!(draw_inline(low.with_decoded_image_raise(8, 1 << 20)).rgb(), cut);
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn limits_set_on_a_content_iterator_replace_the_documents() {
        use craft_pdf::syntax::content::TypedIter;

        // The document allows 7 pixels, and the image has 8.
        let low = DecodeLimits::default().with_max_image_pixels(7);
        let pdf = craft_pdf::open_slice_with_options(
            b"%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 4 2] >> endobj\ntrailer << /Root 1 0 R >>\n%%EOF",
            None,
            &craft_pdf::OpenOptions { decode_limits: low, ..Default::default() },
        )
        .unwrap();
        let page = &pdf.pages()[0];
        let content = inline_image(0);
        let drawn = |limits: Option<DecodeLimits>| {
            let mut ops = TypedIter::new(content.as_bytes());
            if let Some(limits) = limits {
                ops.set_decode_limits(limits);
            }
            let cache = InterpreterCache::new();
            let mut context = Context::new(Affine::IDENTITY, Rect::new(0.0, 0.0, 4.0, 2.0), &cache, page.xref(), InterpreterSettings::default());
            let mut images = Images::default();
            craft_pdf::interpret::interpret(ops, page.resources(), &mut context, &mut images);
            images.rgb()
        };
        assert_eq!(drawn(None), [None]);
        assert_eq!(drawn(Some(DecodeLimits::default())), [Some((0..24).collect::<Vec<u8>>())]);
    }
}

#[cfg(feature = "interpret")]
mod inline_images {
    use craft_pdf::interpret::{
        BlendMode, CacheKey, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
        TransformExt, font::Glyph,
    };
    use kurbo::{Affine, BezPath, Rect};

    /// The cache key of every image drawn, in order.
    #[derive(Default)]
    struct Keys(Vec<u128>);

    impl Device<'_> for Keys {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'_>, _: &PathDrawMode) {}
        fn push_clip_path(&mut self, _: &ClipPath) {}
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
        fn draw_glyph(&mut self, _: &Glyph<'_>, _: Affine, _: Affine, _: &Paint<'_>, _: &GlyphDrawMode) {}
        fn draw_image(&mut self, image: Image<'_, '_>, _: Affine) {
            self.0.push(image.cache_key());
        }
        fn pop_clip_path(&mut self) {}
        fn pop_transparency_group(&mut self) {}
    }

    /// The image keys of a page drawing `content`, with image XObject `/Im0` (object 5) available.
    fn keys(content: &str) -> Vec<u128> {
        let im0 = "/Type /XObject /Subtype /Image /Width 8 /Height 8 /BitsPerComponent 1 /ImageMask true /Filter /ASCIIHexDecode";
        let im0_data = "1818181818181818>";
        let bytes = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /XObject << /Im0 5 0 R >> >> >> endobj\n4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n5 0 obj << {im0} /Length {} >> stream\n{im0_data}\nendstream endobj\ntrailer << /Root 1 0 R >>\n%%EOF",
            content.len(),
            im0_data.len()
        );
        let pdf = craft_pdf::open_slice(bytes.as_bytes(), None).unwrap();
        let page = &pdf.pages()[0];
        let cache = InterpreterCache::new();
        let mut context = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, 100.0, 100.0),
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        let mut device = Keys::default();
        craft_pdf::interpret_page(page, &mut context, &mut device).unwrap();
        device.0
    }

    /// An 8 × 8 one-bit inline image with samples `hex`, drawn at `x`. The dictionary is the same
    /// for every call, as it is for the same-size bitmap glyphs of a Type 3 font.
    fn inline(dict: &str, x: u32, hex: &str) -> String {
        format!("q 10 0 0 10 {x} 10 cm BI {dict} /F /AHx ID {hex}> EI Q ")
    }

    const VBAR: &str = "1818181818181818";
    const HBAR: &str = "000000FFFF000000";

    /// Inline images with equal dictionaries and different samples get different keys: keyed by
    /// the dictionary alone, an importer that reuses an image by its key drew every same-size
    /// glyph bitmap of a Type 3 font with the first glyph's pixels (VectorCraft).
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn inline_images_with_equal_dictionaries_are_told_apart_by_their_samples() {
        for dict in ["/IM true /W 8 /H 8 /BPC 1", "/W 8 /H 8 /BPC 1 /CS /G"] {
            let k = keys(&format!("0 g {}{}{}", inline(dict, 10, VBAR), inline(dict, 30, HBAR), inline(dict, 50, VBAR)));
            assert_eq!(k.len(), 3, "{dict}");
            assert_ne!(k[0], k[1], "different samples share a key: {dict}");
            assert_eq!(k[0], k[2], "the same inline image drawn again keeps its key: {dict}");
        }
    }

    /// An image XObject keeps one key however often it is drawn, so it is still read once.
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn an_image_xobject_drawn_twice_keeps_one_key() {
        let k = keys("0 g q 10 0 0 10 10 10 cm /Im0 Do Q q 10 0 0 10 30 10 cm /Im0 Do Q");
        assert_eq!(k.len(), 2);
        assert_eq!(k[0], k[1]);
    }
}
