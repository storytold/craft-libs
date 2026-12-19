use super::*;

/// A one-page 200 × 100 pt PDF drawing `content`, with `resources` as its resource dictionary.
fn pdf(content: &str, resources: &str) -> Vec<u8> {
    pdf_with(content, resources, &[])
}

/// [`pdf`] with `extra` as objects 5, 6, ... for `resources` to name.
fn pdf_with(content: &str, resources: &str, extra: &[String]) -> Vec<u8> {
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Resources {resources} /Contents 4 0 R >>"),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len() + 1),
    ];
    objects.extend_from_slice(extra);
    assemble(&objects)
}

/// A PDF of `objects`, numbered from 1, whose first is the catalog.
fn assemble(objects: &[String]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objects.len() + 1).as_bytes());
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n\r\n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    out
}

fn picture(bytes: &[u8]) -> craft_metafile::Picture {
    let emf = Pictures::open(bytes, Limits::default()).unwrap().page(0, &InterpreterSettings::default(), "test", "page").unwrap();
    assert!((emf.size.0 - 200.0).abs() < 0.5 && (emf.size.1 - 100.0).abs() < 0.5, "{:?}", emf.size);
    craft_metafile::parse(&emf.bytes).unwrap()
}

/// The `[x0, y0, x1, y1]` bounds of a path item's points.
fn bounds(item: &craft_metafile::Item) -> Option<[f32; 4]> {
    let craft_metafile::Item::Path { segs, .. } = item else { return None };
    Some(seg_bounds(segs))
}

fn seg_bounds(segs: &[craft_metafile::Seg]) -> [f32; 4] {
    let points: Vec<(f32, f32)> = segs
        .iter()
        .flat_map(|s| match s {
            craft_metafile::Seg::Move(x, y) | craft_metafile::Seg::Line(x, y) => vec![(*x, *y)],
            craft_metafile::Seg::Cubic(a, b, c, d, e, f) => vec![(*a, *b), (*c, *d), (*e, *f)],
            craft_metafile::Seg::Close => vec![],
        })
        .collect();
    let (xs, ys): (Vec<f32>, Vec<f32>) = points.into_iter().unzip();
    let min = |v: &[f32]| v.iter().copied().fold(f32::INFINITY, f32::min);
    let max = |v: &[f32]| v.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    [min(&xs), min(&ys), max(&xs), max(&ys)]
}

#[test]
fn fills_strokes_and_text_become_vector_paths_in_page_space() {
    let font = "<< /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>";
    let content = "1 0 0 rg 10 60 30 20 re f 0 0 1 RG 4 w 100 10 m 190 10 l S BT /F1 24 Tf 0 g 10 20 Td (Hi) Tj ET";
    let items = picture(&pdf(content, font)).items;
    let paths: Vec<_> = items.iter().filter(|i| matches!(i, craft_metafile::Item::Path { .. })).collect();
    // The red rectangle: near the top of the y-down picture, where PDF's y = 60..80 lands.
    let red = paths.iter().find(|i| matches!(i, craft_metafile::Item::Path { fill: Some([255, 0, 0, _]), .. })).expect("the red fill");
    let [x0, y0, x1, y1] = bounds(red).unwrap();
    let near = |a: f32, b: f32| (a - b).abs() <= 1.0;
    assert!(near(x0, 10.0) && near(y0, 20.0) && near(x1, 40.0) && near(y1, 40.0), "{:?}", [x0, y0, x1, y1]);
    // The blue line is a stroke with its width, not a filled outline.
    assert!(paths.iter().any(|i| matches!(i, craft_metafile::Item::Path { stroke: Some(([0, 0, 255, _], w)), .. } if *w > 3.0)));
    // The two glyphs are filled outlines: black paths with curves, below the rectangle.
    let glyphs: Vec<_> = paths.iter().filter(|i| matches!(i, craft_metafile::Item::Path { fill: Some([0, 0, 0, _]), .. })).collect();
    assert!(glyphs.len() >= 2, "{glyphs:?}");
    assert!(glyphs.iter().all(|g| bounds(g).is_some_and(|b| b[1] > 50.0 && b[3] < 100.0)));
}

#[test]
fn pages_gdi_cannot_draw_are_handed_back_for_raster_printing() {
    let translucent = "<< /ExtGState << /G1 << /ca 0.5 >> >> >>";
    let multiply = "<< /ExtGState << /G1 << /BM /Multiply >> >> >>";
    for (resources, content) in [(translucent, "/G1 gs 1 0 0 rg 10 10 50 50 re f"), (multiply, "/G1 gs 1 0 0 rg 10 10 50 50 re f")] {
        let result =
            Pictures::open(&pdf(content, resources), Limits::default()).and_then(|p| p.page(0, &InterpreterSettings::default(), "test", "page"));
        assert!(matches!(result, Err(Error::NeedsRaster(_))), "{result:?}");
    }
    // The same drawing without the graphics state is drawn.
    assert!(
        Pictures::open(&pdf("1 0 0 rg 10 10 50 50 re f", "<< >>"), Limits::default())
            .and_then(|p| p.page(0, &InterpreterSettings::default(), "test", "page"))
            .is_ok()
    );
}

#[test]
fn clips_are_kept_and_limits_hold() {
    let content = "q 0 0 50 50 re W n 0 g 0 0 200 100 re f Q 0 g 150 50 10 10 re f";
    let items = picture(&pdf(content, "<< >>")).items;
    // Everything is inside the page's own clip.
    let clipped = items.iter().filter(|i| matches!(i, craft_metafile::Item::Path { clips, .. } if clips.len() > 1)).count();
    let free = items.iter().filter(|i| matches!(i, craft_metafile::Item::Path { clips, .. } if clips.len() == 1)).count();
    assert!(clipped >= 1 && free >= 1, "{items:?}");
    let tight = Limits { max_ops: 1, ..Limits::default() };
    assert!(matches!(
        Pictures::open(&pdf(content, "<< >>"), tight).and_then(|p| p.page(0, &InterpreterSettings::default(), "test", "page")),
        Err(Error::OutputLimit)
    ));
    assert!(matches!(
        Pictures::open(&pdf(content, "<< >>"), Limits::default()).and_then(|p| p.page(1, &InterpreterSettings::default(), "test", "page")),
        Err(Error::PageIndex { .. })
    ));
}

#[test]
fn pictures_can_move_to_a_print_thread() {
    fn send<T: Send>() {}
    send::<Pictures>();
}

fn drawn(content: &str) -> Result<PageEmf, Error> {
    Pictures::open(&pdf(content, "<< >>"), Limits::default()).and_then(|p| p.page(0, &InterpreterSettings::default(), "test", "page"))
}

#[test]
fn a_dashed_stroke_under_a_skew_is_handed_back_and_a_solid_one_is_filled() {
    let skewed = "1 0.5 0 1 0 0 cm 0 g 2 w";
    assert!(matches!(drawn(&format!("{skewed} [3 2] 0 d 10 10 m 150 10 l S")), Err(Error::NeedsRaster(_))));
    let items = picture(&pdf(&format!("{skewed} 10 10 m 150 10 l S"), "<< >>")).items;
    assert!(items.iter().any(|i| matches!(i, craft_metafile::Item::Path { fill: Some(_), stroke: None, .. })), "{items:?}");
    // Unskewed, the same dash is a pen of its own.
    assert!(drawn("0 g 2 w [3 2] 0 d 10 10 m 150 10 l S").is_ok());
}

#[test]
fn a_fractional_miter_limit_is_filled_as_an_outline_and_a_dashed_one_is_handed_back() {
    let corner = |style: &str| format!("0 g 10 w {style} 20 20 m 100 20 l 60 80 l S");
    let stroked = |content: &str| {
        let items = picture(&pdf(content, "<< >>")).items;
        items.iter().any(|i| matches!(i, craft_metafile::Item::Path { stroke: Some(_), .. }))
    };
    // A pen keeps a whole-number limit; 2.4 would be rounded to 2 and bevel this corner.
    assert!(!stroked(&corner("0 j 2.4 M")));
    assert!(stroked(&corner("0 j 2 M")));
    assert!(stroked(&corner("1 j 2.4 M")));
    assert!(matches!(drawn(&corner("0 j 2.4 M [3 2] 0 d")), Err(Error::NeedsRaster(_))));
    assert!(drawn(&corner("0 j 2 M [3 2] 0 d")).is_ok());
}

#[test]
fn an_image_is_drawn_and_one_that_cannot_be_decoded_is_handed_back() {
    let good = "q 50 0 0 50 10 10 cm BI /W 2 /H 1 /CS /G /BPC 8 /F /AHx ID ff00> EI Q";
    let items = picture(&pdf(good, "<< >>")).items;
    assert!(items.iter().any(|i| !matches!(i, craft_metafile::Item::Path { .. })), "{items:?}");
    let broken = "q 50 0 0 50 10 10 cm BI /W 2 /H 1 /CS /G /BPC 8 /F /DCT ID notajpeg EI Q";
    assert!(matches!(drawn(broken), Err(Error::NeedsRaster(_))));
}

fn drawn_with(content: &str, resources: &str, extra: &[String], limits: Limits) -> Result<PageEmf, Error> {
    Pictures::open(&pdf_with(content, resources, extra), limits).and_then(|p| p.page(0, &InterpreterSettings::default(), "test", "page"))
}

#[test]
fn a_page_the_interpreter_cuts_short_is_not_a_picture() {
    // The page's second content stream cannot be decoded: the interpreter draws the first only.
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Resources << >> /Contents [4 0 R 5 0 R] >>".to_string(),
        "<< /Length 26 >>
stream
1 0 0 rg 10 10 20 20 re f
endstream"
            .to_string(),
        "<< /Filter /ASCII85Decode /Length 6 >>
stream
vvvvv
endstream"
            .to_string(),
    ];
    let bytes = assemble(&objects);
    let result = Pictures::open(&bytes, Limits::default()).and_then(|p| p.page(0, &InterpreterSettings::default(), "test", "page"));
    assert!(matches!(result, Err(Error::ContentTruncated)), "{result:?}");
    // The first stream alone is a picture.
    assert!(drawn("1 0 0 rg 10 10 20 20 re f").is_ok());
}

#[test]
fn a_refusal_after_the_limit_is_passed_still_reports_the_limit() {
    let multiply = "<< /ExtGState << /G1 << /BM /Multiply >> >> >>";
    let content = "0 g 0 0 10 10 re f /G1 gs 0 0 10 10 re f";
    let result = drawn_with(content, multiply, &[], Limits { max_ops: 0, ..Limits::default() });
    assert!(matches!(result, Err(Error::OutputLimit)), "{result:?}");
}

#[test]
fn clips_closed_at_the_end_of_the_page_count_against_the_op_limit() {
    // The stray `Q` undoes the page's own save, so the clip is still in force at the end.
    let content = "Q 0 0 50 50 re W n 0 g 0 0 10 10 re f";
    assert!(drawn_with(content, "<< >>", &[], Limits { max_ops: 5, ..Limits::default() }).is_ok());
    let result = drawn_with(content, "<< >>", &[], Limits { max_ops: 4, ..Limits::default() });
    assert!(matches!(result, Err(Error::OutputLimit)), "{result:?}");
}

#[test]
fn a_dash_pattern_no_pen_can_draw_is_handed_back() {
    // A pen's dashes start at the path's start; a phase moves them.
    assert!(matches!(drawn("0 g 2 w [5 5] 1 d 10 10 m 150 10 l S"), Err(Error::NeedsRaster(_))));
    assert!(drawn("0 g 2 w [5 5] 0 d 10 10 m 150 10 l S").is_ok());
}

#[test]
fn a_zero_width_stroke_under_a_skew_is_a_hairline() {
    let items = picture(&pdf("1 0.5 0 1 0 0 cm 0 g 0 w 10 10 m 150 10 l S", "<< >>")).items;
    assert!(items.iter().any(|i| matches!(i, craft_metafile::Item::Path { stroke: Some(_), .. })), "{items:?}");
    let outline = |i: &craft_metafile::Item| matches!(i, craft_metafile::Item::Path { fill: Some(_), stroke: None, .. });
    assert!(!items.iter().any(outline), "{items:?}");
}

#[test]
fn an_image_past_the_pixel_budget_is_the_limit_even_when_its_mask_is_finer() {
    let image = "q 50 0 0 50 10 10 cm BI /W 4 /H 1 /CS /G /BPC 8 /F /AHx ID ff00> EI Q";
    let result = drawn_with(image, "<< >>", &[], Limits { max_image_pixels: 1, ..Limits::default() });
    assert!(matches!(result, Err(Error::OutputLimit)), "{result:?}");
    // The budget is checked before the image's RGBA copy is built or its mask looked at.
    let (resources, content) = ("<< /XObject << /I 5 0 R >> >>", "q 50 0 0 50 10 10 cm /I Do Q");
    let result =
        drawn_with(content, resources, &[masked_image("/SMask 6 0 R"), mask(2, "00ff>")], Limits { max_image_pixels: 0, ..Limits::default() });
    assert!(matches!(result, Err(Error::OutputLimit)), "{result:?}");
}

#[test]
fn a_pattern_painted_stencil_past_the_pixel_budget_is_the_limit() {
    let resources = "<< /Pattern << /P 5 0 R >> >>";
    let content = "/Pattern cs /P scn q 50 0 0 50 10 10 cm BI /W 1 /H 1 /IM true /F /AHx ID 00> EI Q";
    let shading = "<< /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 1 0] /Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >> >> >>";
    let result = drawn_with(content, resources, &[shading.to_string()], Limits { max_image_pixels: 0, ..Limits::default() });
    assert!(matches!(result, Err(Error::OutputLimit)), "{result:?}");
    // Within the budget the pattern is what the picture cannot draw.
    let result = drawn_with(content, resources, &[shading.to_string()], Limits::default());
    assert!(matches!(result, Err(Error::NeedsRaster(_))), "{result:?}");
}

/// A one-row grey image XObject `width` samples wide, with `entries` in its dictionary.
fn grey_image(width: u32, hex: &str, entries: &str) -> String {
    format!(
        "<< /Type /XObject /Subtype /Image /Width {width} /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 {entries} /Filter /ASCIIHexDecode /Length {} >>\nstream\n{hex}\nendstream",
        hex.len()
    )
}

/// A 1 x 1 grey image XObject (object 5) with `smask` in its dictionary.
fn masked_image(smask: &str) -> String {
    grey_image(1, "00>", smask)
}

/// A one-row grey soft mask `width` samples wide.
fn mask(width: u32, hex: &str) -> String {
    grey_image(width, hex, "")
}

#[test]
fn a_soft_mask_finer_than_its_image_is_handed_back() {
    let (resources, content) = ("<< /XObject << /I 5 0 R >> >>", "q 50 0 0 50 10 10 cm /I Do Q");
    let finer = drawn_with(content, resources, &[masked_image("/SMask 6 0 R"), mask(2, "00ff>")], Limits::default());
    assert!(matches!(finer, Err(Error::NeedsRaster(_))), "{finer:?}");
    assert!(drawn_with(content, resources, &[masked_image("/SMask 6 0 R"), mask(1, "ff>")], Limits::default()).is_ok());
}

#[test]
fn a_coarser_mask_is_kept_only_when_its_samples_cover_whole_image_pixels() {
    let (resources, content) = ("<< /XObject << /I 5 0 R >> >>", "q 50 0 0 50 10 10 cm /I Do Q");
    let page = |image: String, mask: String| drawn_with(content, resources, &[image, mask], Limits::default());
    let (three, four) = (grey_image(3, "000000>", "/SMask 6 0 R"), grey_image(4, "00000000>", "/SMask 6 0 R"));
    let uneven = page(three, mask(2, "00ff>"));
    assert!(matches!(uneven, Err(Error::NeedsRaster(_))), "{uneven:?}");
    assert!(page(four, mask(2, "00ff>")).is_ok());
}

#[test]
fn a_mask_to_be_interpolated_is_handed_back_whatever_its_size() {
    let (resources, content) = ("<< /XObject << /I 5 0 R >> >>", "q 50 0 0 50 10 10 cm /I Do Q");
    let image = grey_image(4, "00000000>", "/SMask 6 0 R");
    for (width, hex) in [(2, "00ff>"), (4, "00ff00ff>")] {
        let page = |entries: &str| drawn_with(content, resources, &[image.clone(), grey_image(width, hex, entries)], Limits::default());
        let smooth = page("/Interpolate true");
        assert!(matches!(smooth, Err(Error::NeedsRaster(_))), "{width} samples: {smooth:?}");
        assert!(page("").is_ok(), "{width} samples");
    }
}

#[test]
fn an_image_to_be_interpolated_is_handed_back() {
    let (resources, content) = ("<< /XObject << /I 5 0 R >> >>", "q 50 0 0 50 10 10 cm /I Do Q");
    let stencil = |entries: &str| {
        format!(
            "<< /Type /XObject /Subtype /Image /ImageMask true /Width 8 /Height 1 /BitsPerComponent 1 {entries} /Filter /ASCIIHexDecode /Length 3 >>
stream
55>
endstream"
        )
    };
    let image = |entries: &str| grey_image(2, "00ff>", entries);
    for image in [&image as &dyn Fn(&str) -> String, &stencil] {
        let page = |entries: &str| drawn_with(content, resources, &[image(entries)], Limits::default());
        let smooth = page("/Interpolate true");
        assert!(matches!(smooth, Err(Error::NeedsRaster(_))), "{smooth:?}");
        assert!(page("").is_ok());
    }
}

#[test]
fn a_page_or_pen_past_the_metafiles_range_is_handed_back() {
    let page = |unit: u32| {
        let bytes = page_pdf(&format!("/MediaBox [0 0 200 100] /UserUnit {unit}"), "0 g 0 0 10 10 re f");
        drawn_as(&bytes, &InterpreterSettings::default())
    };
    let vast = page(75_000);
    assert!(matches!(vast, Err(Error::NeedsRaster(_))), "{vast:?}");
    assert!(page(50_000).is_ok());

    let wide = drawn("200000000 w 10 10 m 150 10 l S");
    assert!(matches!(wide, Err(Error::NeedsRaster(_))), "{wide:?}");
    assert!(drawn("10000000 w 10 10 m 150 10 l S").is_ok());
}

#[test]
fn a_clip_to_a_path_without_lines_hides_what_follows() {
    for clip in ["20 20 m h W n", "20 20 m W n"] {
        let items = picture(&pdf(&format!("{clip} 0 g 0 0 200 100 re f"), "<< >>")).items;
        for item in &items {
            let craft_metafile::Item::Path { clips, .. } = item else { panic!("{item:?}") };
            let off_page = |c: &Arc<craft_metafile::ClipPath>| seg_bounds(&c.segs)[2] < 0.0;
            assert!(clips.iter().any(off_page), "{clip}: {item:?}");
        }
    }
}

#[test]
fn clips_in_force_at_once_are_capped() {
    let content = "0 0 50 50 re W n 0 0 40 40 re W n 0 0 30 30 re W n 0 g 0 0 10 10 re f";
    assert!(drawn_with(content, "<< >>", &[], Limits { max_clip_depth: 3, ..Limits::default() }).is_ok());
    let result = drawn_with(content, "<< >>", &[], Limits { max_clip_depth: 2, ..Limits::default() });
    assert!(matches!(result, Err(Error::OutputLimit)), "{result:?}");
}

fn multiplied_then_clipped() -> (&'static str, &'static str) {
    ("/G1 gs 0 g 0 0 10 10 re f 0 0 50 50 re W n 0 0 40 40 re W n", "<< /ExtGState << /G1 << /BM /Multiply >> >> >>")
}

#[test]
fn clips_after_a_refusal_do_not_turn_it_into_the_limit() {
    let (content, resources) = multiplied_then_clipped();
    let result = drawn_with(content, resources, &[], Limits { max_clip_depth: 1, ..Limits::default() });
    assert!(matches!(result, Err(Error::NeedsRaster(_))), "{result:?}");
}

#[test]
fn overprint_is_drawn_as_vectors() {
    for key in ["op", "OP"] {
        let resources = format!("<< /ExtGState << /G1 << /{key} true >> >> >>");
        let result = drawn_with("/G1 gs 0 1 0 0 k 10 10 50 50 re f", &resources, &[], Limits::default());
        assert!(result.is_ok(), "{key}: {result:?}");
    }
}

/// A page with `page` in its dictionary, drawing `content`.
fn page_pdf(page: &str, content: &str) -> Vec<u8> {
    assemble(&[
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R {page} /Resources << >> /Contents 4 0 R >>"),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len() + 1),
    ])
}

/// The bounds of the clips on each path of the picture of `page_pdf`'s page.
fn clip_bounds(page: &str, content: &str) -> Vec<Vec<[f32; 4]>> {
    let emf =
        Pictures::open(&page_pdf(page, content), Limits::default()).and_then(|p| p.page(0, &InterpreterSettings::default(), "test", "page")).unwrap();
    let items = craft_metafile::parse(&emf.bytes).unwrap().items;
    let of = |c: &Arc<craft_metafile::ClipPath>| seg_bounds(&c.segs).map(f32::round);
    items
        .iter()
        .filter_map(|i| match i {
            craft_metafile::Item::Path { clips, .. } => Some(clips.iter().map(of).collect()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_picture_is_clipped_to_the_crop_box() {
    let bleed = "0 g 0 0 612 792 re f";
    assert_eq!(clip_bounds("/MediaBox [0 0 612 792] /CropBox [36 36 576 756]", bleed), [[[0.0, 0.0, 540.0, 720.0]]]);
    assert_eq!(clip_bounds("/MediaBox [0 0 612 792] /CropBox [36 36 576 756] /Rotate 90", bleed), [[[0.0, 0.0, 720.0, 540.0]]]);
}

#[test]
fn a_clip_is_dropped_only_when_it_covers_the_picture() {
    // In the picture this clip is [0 0 100 180] of 100 x 200; as numbers it covers the crop box.
    let page = "/MediaBox [100 0 300 100] /Rotate 90";
    let hiding = "100 0 180 100 re W n 0 g 100 0 200 100 re f";
    assert_eq!(clip_bounds(page, hiding), [[[0.0, 0.0, 100.0, 200.0], [0.0, 0.0, 100.0, 180.0]]]);
    assert_eq!(clip_bounds(page, "100 0 200 100 re W n 0 g 100 0 200 100 re f"), [[[0.0, 0.0, 100.0, 200.0]]]);
    // Offset boxes: user-space x 0 to 40 is the picture's 10 to 50.
    let offset = "/MediaBox [-10 -10 30 30]";
    assert_eq!(clip_bounds(offset, "0 0 40 40 re W n 0 g -10 -10 40 40 re f"), [[[0.0, 0.0, 40.0, 40.0], [10.0, -10.0, 50.0, 30.0]]]);
}

#[test]
fn a_text_clip_is_the_glyphs_outline_in_page_space() {
    let font = "<< /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>";
    let items = picture(&pdf("BT /F1 24 Tf 7 Tr 10 20 Td (H) Tj ET 0 g 0 0 200 100 re f", font)).items;
    let [craft_metafile::Item::Path { clips, .. }] = items.as_slice() else { panic!("{items:?}") };
    assert_eq!(clips.len(), 2);
    // The H stands on y = 20 from the page's bottom, so 80 down, and is about 17 pt tall.
    for seg in &clips[1].segs {
        if let craft_metafile::Seg::Move(x, y) | craft_metafile::Seg::Line(x, y) = seg {
            assert!((10.0..30.0).contains(x) && (60.0..81.0).contains(y), "{seg:?}");
        }
    }
    // Down the middle the H is only its crossbar: open above and below it.
    let path = outline(&clips[1].segs);
    let area = path.bounding_box();
    let inside = |down: f64| path.contains(kurbo::Point::new(area.center().x, area.y0 + area.height() * down));
    assert!((30..70).any(|percent| inside(f64::from(percent) / 100.0)));
    assert!(!inside(0.15) && !inside(0.85));
}

/// `segs` as one path.
fn outline(segs: &[craft_metafile::Seg]) -> BezPath {
    let point = |x: &f32, y: &f32| (f64::from(*x), f64::from(*y));
    let mut path = BezPath::new();
    for seg in segs {
        match seg {
            craft_metafile::Seg::Move(x, y) => path.move_to(point(x, y)),
            craft_metafile::Seg::Line(x, y) => path.line_to(point(x, y)),
            craft_metafile::Seg::Cubic(a, b, c, d, e, f) => path.curve_to(point(a, b), point(c, d), point(e, f)),
            craft_metafile::Seg::Close => path.close_path(),
        }
    }
    path
}

fn drawn_as(bytes: &[u8], settings: &InterpreterSettings) -> Result<PageEmf, Error> {
    Pictures::open(bytes, Limits::default()).and_then(|p| p.page(0, settings, "test", "page"))
}

#[test]
fn the_hosts_settings_decide_what_is_drawn() {
    let bytes = assemble(&[
        "<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R] /D << >> >> >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Resources << /Properties << /L 5 0 R >> >> /Contents 4 0 R >>".to_string(),
        "<< /Length 41 >>\nstream\n/OC /L BDC 0 g 10 10 50 50 re f EMC       \nendstream".to_string(),
        "<< /Type /OCG /Name (Layer) >>".to_string(),
    ]);
    let items = |settings: &InterpreterSettings| craft_metafile::parse(&drawn_as(&bytes, settings).unwrap().bytes).unwrap().items.len();
    assert_eq!(items(&InterpreterSettings::default()), 1);
    let off = InterpreterSettings { ocg_overrides: Arc::new(vec![(5, 0, false)]), ..Default::default() };
    assert_eq!(items(&off), 0);
}

#[test]
fn the_hosts_warnings_and_cancellation_are_kept() {
    let told = Arc::new(AtomicBool::new(false));
    let sink = told.clone();
    let settings = InterpreterSettings { warning_sink: Arc::new(move |_| sink.store(true, Ordering::Relaxed)), ..Default::default() };
    let broken = pdf("q 50 0 0 50 10 10 cm BI /W 2 /H 1 /CS /G /BPC 8 /F /DCT ID notajpeg EI Q", "<< >>");
    assert!(drawn_as(&broken, &settings).is_err());
    assert!(told.load(Ordering::Relaxed));

    let plain = pdf("0 g 0 0 10 10 re f", "<< >>");
    let cancelled = |set| InterpreterSettings { cancelled: Some(Arc::new(AtomicBool::new(set))), ..Default::default() };
    assert!(matches!(drawn_as(&plain, &cancelled(true)), Err(Error::Cancelled)));
    assert!(drawn_as(&plain, &cancelled(false)).is_ok());
}

fn luma(width: u32, height: u32, data: Vec<u8>) -> LumaData {
    LumaData { data, width, height, interpolate: false, one_bit: false, scale_factors: (1.0, 1.0) }
}

#[test]
fn a_stencil_whose_samples_do_not_fill_it_is_not_drawn() {
    assert_eq!(stencil_rgba(&luma(2, 1, vec![0]), [1, 2, 3]), None);
    assert_eq!(stencil_rgba(&luma(2, 1, vec![0, 255, 9]), [1, 2, 3]), Some(vec![1, 2, 3, 0, 1, 2, 3, 255]));
}

#[test]
fn an_image_whose_alpha_does_not_fill_it_is_not_drawn_opaque() {
    let image = hayro_interpret::ImageData::Luma(luma(2, 1, vec![7, 8]));
    assert_eq!(rgba(&image, Some(&luma(2, 1, vec![0]))), None);
    assert_eq!(rgba(&image, Some(&luma(2, 1, vec![0, 128]))), Some(vec![7, 7, 7, 0, 8, 8, 8, 128]));
}
