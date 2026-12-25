//! Shared writer selection and serialization for neutral scenes and pixels.

use kurbo::{BezPath, PathEl, Point};

use crate::{CAPABILITIES, Error, ImportFormat};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteFormat {
    Svg,
    Svgz,
    Dxf,
    Pdf,
    Png,
    Jpeg,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutputLayer {
    /// Product-facing name. SVG stores it as `data-layer`.
    pub name: String,
    /// Already mapped/sanitized format name, supplied by the application adapter.
    pub dxf_name: String,
    pub visible: bool,
    pub dxf_color_index: u8,
    pub class: Option<String>,
    pub data_kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutputPath {
    pub path: BezPath,
    pub layer: usize,
    pub color_rgb: [u8; 3],
    pub stroke_width_mm: f64,
    pub class: Option<String>,
    pub data_kind: Option<String>,
    /// Close each open contour for formats that require closed cutting operations.
    pub close_open_contours: bool,
    /// The colour the path is filled with in SVG and PDF output (even-odd, as drawn); `None`
    /// leaves it unfilled. Cutter and DXF writers ignore it.
    pub fill_rgb: Option<[u8; 3]>,
}

/// A placed raster picture: straight RGBA pixels, row by row from the top, and the box it
/// fills in view-box coordinates (millimetres for the PDF writer).
#[derive(Debug, Clone, PartialEq)]
pub struct OutputImage {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub width_px: u32,
    pub height_px: u32,
    pub rgba: Vec<u8>,
}

/// The largest side of an [`OutputImage`], in pixels.
pub const MAX_IMAGE_SIDE_PX: u32 = 16_384;

/// The most images one scene or page holds.
pub const MAX_IMAGES: usize = 1_000;

impl OutputImage {
    /// Whether the box is finite and positive and `rgba` holds exactly `width_px × height_px`
    /// pixels within [`MAX_IMAGE_SIDE_PX`].
    pub fn is_valid(&self) -> bool {
        let pixels = u64::from(self.width_px) * u64::from(self.height_px);
        [self.x, self.y, self.width, self.height].iter().all(|v| v.is_finite())
            && self.width > 0.0
            && self.height > 0.0
            && (1..=MAX_IMAGE_SIDE_PX).contains(&self.width_px)
            && (1..=MAX_IMAGE_SIDE_PX).contains(&self.height_px)
            && u64::try_from(self.rgba.len()).is_ok_and(|len| Some(len) == pixels.checked_mul(4))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutputScene {
    pub width_mm: f64,
    pub height_mm: f64,
    pub view_box: [f64; 4],
    pub layers: Vec<OutputLayer>,
    pub paths: Vec<OutputPath>,
    /// Placed pictures, drawn under the paths in order. The PDF writer embeds them; the SVG,
    /// DXF and cutter writers leave them out.
    pub images: Vec<OutputImage>,
}

/// One page for the shared PDF path writer. Coordinates and stroke widths are millimetres.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfPage {
    pub width_mm: f64,
    pub height_mm: f64,
    pub view_box: [f64; 4],
    pub paths: Vec<PdfPath>,
    /// Placed pictures in view-box coordinates, drawn under the paths in order.
    pub images: Vec<OutputImage>,
}

/// A PDF path with either a fill or a stroke. `None` fills the path; `Some(width)` strokes it.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfPath {
    pub path: BezPath,
    pub color_rgb: [u8; 3],
    pub stroke_width_mm: Option<f64>,
}

/// Match a target extension to the centralized writer registry.
pub fn writer_format_for_extension(extension: &str) -> Option<WriteFormat> {
    let family = writer_family_for_extension(extension)?;
    let extension = extension.trim_start_matches('.');
    Some(match family {
        ImportFormat::Svg => WriteFormat::Svg,
        ImportFormat::Svgz => WriteFormat::Svgz,
        ImportFormat::Dxf => WriteFormat::Dxf,
        ImportFormat::Pdf => WriteFormat::Pdf,
        ImportFormat::Raster if extension.eq_ignore_ascii_case("png") => WriteFormat::Png,
        ImportFormat::Raster => WriteFormat::Jpeg,
        ImportFormat::Eps | ImportFormat::Embroidery | ImportFormat::Metafile => return None,
    })
}

/// Product handler family for a writer extension.
pub fn writer_family_for_extension(extension: &str) -> Option<ImportFormat> {
    let extension = extension.trim_start_matches('.');
    for capability in CAPABILITIES {
        if !capability.write_extensions.iter().any(|candidate| candidate.eq_ignore_ascii_case(extension)) {
            continue;
        }
        return Some(capability.format);
    }
    None
}

/// Vector extensions the writer registry supports.
pub fn supported_vector_write_extensions() -> Vec<&'static str> {
    CAPABILITIES.iter().filter(|capability| capability.vector).flat_map(|capability| capability.write_extensions.iter().copied()).collect()
}

/// Serialize a neutral vector scene as SVG, SVGZ, DXF, or PDF according to the extension.
pub fn write_vector(extension: &str, scene: &OutputScene) -> Result<Vec<u8>, Error> {
    match writer_format_for_extension(extension).ok_or_else(|| Error::Write(format!("no writer for .{extension}")))? {
        WriteFormat::Svg => write_svg(scene).map(String::into_bytes),
        WriteFormat::Svgz => write_svg(scene).map(|svg| craft_svg::svgz::compress(svg.as_bytes())),
        WriteFormat::Dxf => write_dxf(scene).map(String::into_bytes),
        WriteFormat::Pdf => write_pdf(scene),
        WriteFormat::Png | WriteFormat::Jpeg => Err(Error::Write("raster output requires pixels".into())),
    }
}

/// Encode an RGBA image using the writer selected by its extension.
pub fn write_raster(extension: &str, width: u32, height: u32, rgba: &[u8], jpeg_quality: u8) -> Result<Vec<u8>, Error> {
    write_raster_with_dpi(extension, width, height, rgba, jpeg_quality, None)
}

/// Encode an RGBA image using the writer selected by its extension, embedding physical
/// resolution (`dpi`) in PNG `pHYs` or JPEG JFIF/EXIF metadata when supplied.
pub fn write_raster_with_dpi(
    extension: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
    jpeg_quality: u8,
    dpi: Option<(f32, f32)>,
) -> Result<Vec<u8>, Error> {
    let pixels = craft_raster_codecs::common::Pixels::from_raw(width, height, rgba.to_vec()).ok_or(Error::InvalidGeometry)?;
    match writer_format_for_extension(extension).ok_or_else(|| Error::Write(format!("no writer for .{extension}")))? {
        WriteFormat::Png => craft_raster_codecs::common::encode_png_with_dpi(&pixels, dpi).map_err(|error| Error::Write(error.to_string())),
        WriteFormat::Jpeg => {
            craft_raster_codecs::common::encode_jpeg_with_dpi(&pixels, jpeg_quality, dpi).map_err(|error| Error::Write(error.to_string()))
        }
        _ => Err(Error::Write("vector output requires paths".into())),
    }
}

fn write_svg(scene: &OutputScene) -> Result<String, Error> {
    validate_scene(scene)?;
    let view_scale = (scene.width_mm / scene.view_box[2]).min(scene.height_mm / scene.view_box[3]);
    if !(view_scale.is_finite() && view_scale > 0.0) {
        return Err(Error::InvalidGeometry);
    }
    let paths_by_layer = paths_by_layer(scene);
    let elements = scene
        .layers
        .iter()
        .enumerate()
        .map(|(layer_index, layer)| {
            let paths = paths_by_layer[layer_index]
                .iter()
                .map(|path| {
                    let color = path.color_rgb;
                    let fill = path.fill_rgb.map_or_else(|| "none".to_string(), |[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"));
                    let mut attributes = vec![
                        craft_svg::write::Attribute::text("fill", fill),
                        craft_svg::write::Attribute::text("stroke", format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2])),
                        craft_svg::write::Attribute::text("stroke-width", format_float(path.stroke_width_mm / view_scale)),
                    ];
                    if path.fill_rgb.is_some() {
                        attributes.push(craft_svg::write::Attribute::text("fill-rule", "evenodd"));
                    }
                    if let Some(class) = &path.class {
                        attributes.push(craft_svg::write::Attribute::text("class", class.clone()));
                    }
                    if let Some(data_kind) = &path.data_kind {
                        attributes.push(craft_svg::write::Attribute::text("data-kind", data_kind.clone()));
                    }
                    craft_svg::write::Element::Path { attributes, path: path.path.clone() }
                })
                .collect::<Vec<_>>();
            let mut attributes = vec![
                craft_svg::write::Attribute::text("data-layer", layer.name.clone()),
                craft_svg::write::Attribute::text("style", if layer.visible { "display:inline" } else { "display:none" }),
            ];
            if let Some(class) = &layer.class {
                attributes.push(craft_svg::write::Attribute::text("class", class.clone()));
            }
            if let Some(data_kind) = &layer.data_kind {
                attributes.push(craft_svg::write::Attribute::text("data-kind", data_kind.clone()));
            }
            craft_svg::write::Element::Group { attributes, children: paths }
        })
        .collect();
    Ok(craft_svg::write::Scene { width_mm: scene.width_mm, height_mm: scene.height_mm, view_box: scene.view_box, elements }.write())
}

fn write_pdf(scene: &OutputScene) -> Result<Vec<u8>, Error> {
    validate_scene(scene)?;
    let paths_by_layer = paths_by_layer(scene);
    // Match SVG's painter order: layers in order, then paths in source order within each layer.
    let paths = scene
        .layers
        .iter()
        .enumerate()
        .filter(|(_, layer)| layer.visible)
        .flat_map(|(layer_index, _)| paths_by_layer[layer_index].iter().copied())
        // A filled path paints its fill, then its line over it.
        .flat_map(|path| {
            let fill = path.fill_rgb.map(|rgb| PdfPath { path: path.path.clone(), color_rgb: rgb, stroke_width_mm: None });
            fill.into_iter().chain(std::iter::once(PdfPath {
                path: path.path.clone(),
                color_rgb: path.color_rgb,
                stroke_width_mm: Some(path.stroke_width_mm),
            }))
        })
        .collect();
    write_pdf_pages_with_rule(
        &[PdfPage { width_mm: scene.width_mm, height_mm: scene.height_mm, view_box: scene.view_box, paths, images: scene.images.clone() }],
        craft_pdf::write::backend::paint::FillRule::EvenOdd,
    )
}

/// Group the neutral paths once so writing does not rescan all paths for every layer.
fn paths_by_layer(scene: &OutputScene) -> Vec<Vec<&OutputPath>> {
    let mut grouped: Vec<Vec<&OutputPath>> = (0..scene.layers.len()).map(|_| Vec::new()).collect();
    for path in &scene.paths {
        if let Some(layer) = grouped.get_mut(path.layer) {
            layer.push(path);
        }
    }
    grouped
}

/// Encode a neutral list of laid-out pages with vector paths as PDF.
pub fn write_pdf_pages(pages: &[PdfPage]) -> Result<Vec<u8>, Error> {
    write_pdf_pages_with_rule(pages, craft_pdf::write::backend::paint::FillRule::NonZero)
}

// Scene fills are explicitly even-odd. Keep the existing standalone PDF page API's nonzero rule.
fn write_pdf_pages_with_rule(pages: &[PdfPage], fill_rule: craft_pdf::write::backend::paint::FillRule) -> Result<Vec<u8>, Error> {
    use craft_pdf::write::{Metadata, Writer, backend};
    const PT_PER_MM: f64 = 72.0 / 25.4;
    craft_pdf::write::guard(|| {
        let settings = backend::SerializeSettings {
            configuration: craft_pdf::write::configuration(backend::configure::PdfVersion::Pdf14, None)?,
            ..Default::default()
        };
        let mut writer = Writer::new(settings, Metadata::default());
        for source_page in pages {
            let [view_x, view_y, view_width, view_height] = source_page.view_box;
            if !(source_page.width_mm.is_finite()
                && source_page.height_mm.is_finite()
                && source_page.width_mm > 0.0
                && source_page.height_mm > 0.0
                && view_x.is_finite()
                && view_y.is_finite()
                && view_width.is_finite()
                && view_height.is_finite()
                && view_width > 0.0
                && view_height > 0.0)
            {
                return Err(Error::InvalidGeometry);
            }
            let width = source_page.width_mm * PT_PER_MM;
            let height = source_page.height_mm * PT_PER_MM;
            if !(width.is_finite()
                && height.is_finite()
                && width > 0.0
                && height > 0.0
                && width <= f64::from(f32::MAX)
                && height <= f64::from(f32::MAX))
            {
                return Err(Error::Write("page dimensions are outside the PDF range".into()));
            }
            let page_settings = backend::page::PageSettings::from_wh(width as f32, height as f32)
                .ok_or_else(|| Error::Write("page dimensions are not finite or positive".into()))?;
            let mut page = writer.document_mut().start_page_with(page_settings);
            let mut surface = page.surface();
            let view_scale = (source_page.width_mm / view_width).min(source_page.height_mm / view_height);
            let offset_x = (source_page.width_mm - view_width * view_scale) / 2.0;
            let offset_y = (source_page.height_mm - view_height * view_scale) / 2.0;
            if !(view_scale.is_finite() && view_scale > 0.0 && offset_x.is_finite() && offset_y.is_finite()) {
                return Err(Error::InvalidGeometry);
            }
            if source_page.images.len() > MAX_IMAGES {
                return Err(Error::Write(format!("more than {MAX_IMAGES} images on a page")));
            }
            for image in &source_page.images {
                if !image.is_valid() {
                    return Err(Error::Write("an image's box or pixels are not usable".into()));
                }
                let x = ((image.x - view_x) * view_scale + offset_x) * PT_PER_MM;
                let y = ((image.y - view_y) * view_scale + offset_y) * PT_PER_MM;
                let w = image.width * view_scale * PT_PER_MM;
                let h = image.height * view_scale * PT_PER_MM;
                if ![x, y, w, h].iter().all(|v| v.is_finite() && v.abs() <= f64::from(f32::MAX)) {
                    return Err(Error::Write("an image is outside the PDF range".into()));
                }
                let size = backend::geom::Size::from_wh(w as f32, h as f32).ok_or_else(|| Error::Write("an image has no size".into()))?;
                let picture = backend::image::Image::from_rgba8(image.rgba.clone(), image.width_px, image.height_px);
                surface.push_transform(&backend::geom::Transform::from_translate(x as f32, y as f32));
                surface.draw_image(picture, size);
                surface.pop();
            }
            for source in &source_page.paths {
                let mut path = backend::geom::PathBuilder::new();
                for element in source.path.elements() {
                    let point = |p: Point| -> Result<(f32, f32), Error> {
                        let x = ((p.x - view_x) * view_scale + offset_x) * PT_PER_MM;
                        let y = ((p.y - view_y) * view_scale + offset_y) * PT_PER_MM;
                        if !(p.x.is_finite()
                            && p.y.is_finite()
                            && x.is_finite()
                            && y.is_finite()
                            && x.abs() <= f64::from(f32::MAX)
                            && y.abs() <= f64::from(f32::MAX))
                        {
                            return Err(Error::Write("path coordinate is outside the PDF range".into()));
                        }
                        Ok((x as f32, y as f32))
                    };
                    match *element {
                        PathEl::MoveTo(p) => {
                            let (x, y) = point(p)?;
                            path.move_to(x, y);
                        }
                        PathEl::LineTo(p) => {
                            let (x, y) = point(p)?;
                            path.line_to(x, y);
                        }
                        PathEl::QuadTo(a, b) => {
                            let (x1, y1) = point(a)?;
                            let (x, y) = point(b)?;
                            path.quad_to(x1, y1, x, y);
                        }
                        PathEl::CurveTo(a, b, c) => {
                            let (x1, y1) = point(a)?;
                            let (x2, y2) = point(b)?;
                            let (x, y) = point(c)?;
                            path.cubic_to(x1, y1, x2, y2, x, y);
                        }
                        PathEl::ClosePath => path.close(),
                    }
                }
                if let Some(path) = path.finish() {
                    let color = backend::color::rgb::Color::new(source.color_rgb[0], source.color_rgb[1], source.color_rgb[2]);
                    match source.stroke_width_mm {
                        Some(width_mm) => {
                            let width_pt = width_mm * PT_PER_MM;
                            if !(width_mm.is_finite() && width_mm > 0.0 && width_pt.is_finite() && width_pt <= f64::from(f32::MAX)) {
                                return Err(Error::Write("stroke width must be finite and positive".into()));
                            }
                            surface.set_fill(None);
                            surface.set_stroke(Some(backend::paint::Stroke { paint: color.into(), width: width_pt as f32, ..Default::default() }));
                        }
                        None => {
                            surface.set_stroke(None);
                            surface.set_fill(Some(backend::paint::Fill { paint: color.into(), rule: fill_rule, ..Default::default() }));
                        }
                    }
                    surface.draw_path(&path);
                }
            }
            surface.finish();
            page.finish();
        }
        writer.finish().map_err(|error| Error::Write(error.to_string()))
    })
}

fn write_dxf(scene: &OutputScene) -> Result<String, Error> {
    validate_scene(scene)?;
    let mut drawing = craft_dxf::model::write::Drawing::default();
    // R2000 is the first version that writes the millimetre unit header.
    drawing.format = craft_dxf::model::write::Format::R2000;
    drawing.insunits = 4;
    drawing.metric = true;
    drawing.extents = [0.0, 0.0, scene.width_mm, scene.height_mm];
    drawing.limits = drawing.extents;
    for layer in &scene.layers {
        drawing.layers.push(craft_dxf::model::Layer {
            handle: None,
            name: layer.dxf_name.clone(),
            color: craft_dxf::model::Color::Index(layer.dxf_color_index),
            on: layer.visible,
            frozen: false,
            vp_freeze_new: false,
            locked: false,
            plot: true,
            linetype: "Continuous".into(),
            lineweight: craft_dxf::model::Lineweight::Default,
            plot_style: None,
            transparency: craft_dxf::model::Transparency::ByLayer,
            description: None,
        });
    }
    for output in &scene.paths {
        let Some(layer) = scene.layers.get(output.layer) else {
            return Err(Error::InvalidGeometry);
        };
        let view_scale = (scene.width_mm / scene.view_box[2]).min(scene.height_mm / scene.view_box[3]);
        let offset_x = (scene.width_mm - scene.view_box[2] * view_scale) / 2.0;
        let offset_y = (scene.height_mm - scene.view_box[3] * view_scale) / 2.0;
        let mut page_path = output.path.clone();
        page_path.apply_affine(kurbo::Affine::new([
            view_scale,
            0.0,
            0.0,
            view_scale,
            offset_x - scene.view_box[0] * view_scale,
            offset_y - scene.view_box[1] * view_scale,
        ]));
        for (points, closed) in flatten(&page_path)? {
            if points.len() < 2 {
                continue;
            }
            let mut vertices = Vec::with_capacity(points.len());
            for point in points {
                let y = scene.height_mm - point.y;
                if !(point.x.is_finite() && y.is_finite()) {
                    return Err(Error::InvalidGeometry);
                }
                vertices.push(craft_dxf::model::LwVertex { x: point.x, y, ..Default::default() });
            }
            drawing.entities.push(craft_dxf::model::Entity {
                common: craft_dxf::model::Common {
                    handle: None,
                    owner: None,
                    layer: layer.dxf_name.clone(),
                    linetype: None,
                    color: craft_dxf::model::Color::ByLayer,
                    lineweight: craft_dxf::model::Lineweight::ByLayer,
                    ltscale: 1.0,
                    visible: true,
                    paper_space: false,
                    transparency: craft_dxf::model::Transparency::ByLayer,
                    thickness: 0.0,
                    extrusion: [0.0, 0.0, 1.0],
                    plot_style: None,
                },
                kind: craft_dxf::model::EntityKind::LwPolyline(craft_dxf::model::LwPolyline {
                    vertices,
                    closed: closed || output.close_open_contours,
                    plinegen: false,
                    const_width: 0.0,
                    elevation: 0.0,
                }),
            });
        }
    }
    let (tags, skipped) = drawing.tags();
    if skipped > 0 {
        return Err(Error::Write(format!("DXF writer skipped {skipped} entities")));
    }
    Ok(craft_dxf::write_ascii(&tags))
}

fn flatten(path: &BezPath) -> Result<Vec<(Vec<Point>, bool)>, Error> {
    const MAX_POINTS: usize = 2_000_000;
    let mut contours: Vec<(Vec<Point>, bool)> = Vec::new();
    let mut count = 0usize;
    craft_geom::flatten(path.iter(), 0.05, |element| {
        count = count.saturating_add(1);
        if count > MAX_POINTS {
            return;
        }
        match element {
            PathEl::MoveTo(point) => contours.push((vec![point], false)),
            PathEl::LineTo(point) => {
                if let Some((points, _)) = contours.last_mut() {
                    points.push(point);
                }
            }
            PathEl::ClosePath => {
                if let Some((_, closed)) = contours.last_mut() {
                    *closed = true;
                }
            }
            PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
        }
    });
    if count > MAX_POINTS {
        return Err(Error::Write("path exceeds the DXF flattening limit".into()));
    }
    Ok(contours)
}

fn validate_scene(scene: &OutputScene) -> Result<(), Error> {
    if !(scene.width_mm.is_finite() && scene.height_mm.is_finite() && scene.width_mm > 0.0 && scene.height_mm > 0.0) {
        return Err(Error::InvalidGeometry);
    }
    if scene.images.len() > MAX_IMAGES || scene.images.iter().any(|image| !image.is_valid()) {
        return Err(Error::InvalidGeometry);
    }
    if !(scene.view_box.iter().all(|value| value.is_finite()) && scene.view_box[2] > 0.0 && scene.view_box[3] > 0.0)
        || scene.paths.len() > crate::MAX_SHAPES
        || scene.paths.iter().any(|path| {
            path.layer >= scene.layers.len()
                || !(path.stroke_width_mm.is_finite() && path.stroke_width_mm > 0.0)
                || path.path.elements().iter().any(|element| match *element {
                    PathEl::MoveTo(point) | PathEl::LineTo(point) => !point_is_finite(point),
                    PathEl::QuadTo(a, b) => !point_is_finite(a) || !point_is_finite(b),
                    PathEl::CurveTo(a, b, c) => !point_is_finite(a) || !point_is_finite(b) || !point_is_finite(c),
                    PathEl::ClosePath => false,
                })
        })
    {
        return Err(Error::InvalidGeometry);
    }
    Ok(())
}

fn point_is_finite(point: Point) -> bool {
    point.x.is_finite() && point.y.is_finite()
}

fn format_float(value: f64) -> String {
    value.to_string()
}

#[cfg(test)]
mod fill_tests {
    use super::*;

    fn scene(fill_rgb: Option<[u8; 3]>) -> OutputScene {
        let mut square = BezPath::new();
        square.move_to((10.0, 10.0));
        square.line_to((30.0, 10.0));
        square.line_to((30.0, 30.0));
        square.line_to((10.0, 30.0));
        square.close_path();
        OutputScene {
            width_mm: 50.0,
            height_mm: 50.0,
            view_box: [0.0, 0.0, 50.0, 50.0],
            layers: vec![OutputLayer { name: "cut".into(), dxf_name: "CUT".into(), visible: true, dxf_color_index: 1, class: None, data_kind: None }],
            paths: vec![OutputPath {
                path: square,
                layer: 0,
                color_rgb: [255, 0, 0],
                stroke_width_mm: 0.25,
                class: None,
                data_kind: None,
                close_open_contours: false,
                fill_rgb,
            }],
            images: Vec::new(),
        }
    }

    #[test]
    fn dxf_records_millimetres_in_the_header() {
        let dxf = write_dxf(&scene(None)).unwrap();
        let tags = craft_dxf::parse_ascii(&dxf).unwrap();
        let drawing = craft_dxf::model::Document::read(&tags);
        assert_eq!(drawing.header.insunits(), 4);
    }

    #[test]
    fn dxf_rejects_overflow_after_y_reflection() {
        let mut sheet = scene(None);
        sheet.height_mm = f64::MAX;
        sheet.view_box[3] = f64::MAX;
        let mut path = BezPath::new();
        path.move_to((0.0, -f64::MAX));
        path.line_to((1.0, 0.0));
        sheet.paths[0].path = path;
        assert!(matches!(write_dxf(&sheet), Err(Error::InvalidGeometry)));
    }

    #[test]
    fn a_filled_path_is_filled_in_svg_and_pdf() {
        let svg = write_svg(&scene(Some([0x12, 0x34, 0x56]))).unwrap();
        assert!(svg.contains("fill=\"#123456\""), "{svg}");
        assert!(write_svg(&scene(None)).unwrap().contains("fill=\"none\""));
        let filled = write_pdf(&scene(Some([0x12, 0x34, 0x56]))).unwrap();
        let plain = write_pdf(&scene(None)).unwrap();
        assert!(filled.len() > plain.len(), "a fill is drawn as well as the line");
    }

    #[test]
    fn same_direction_nested_contours_preserve_the_hole() {
        let mut scene = scene(Some([255, 0, 0]));
        let path = &mut scene.paths[0].path;
        path.move_to((15.0, 15.0));
        path.line_to((25.0, 15.0));
        path.line_to((25.0, 25.0));
        path.line_to((15.0, 25.0));
        path.close_path();
        assert!(write_svg(&scene).unwrap().contains("fill-rule=\"evenodd\""));
        let sample = |pdf: &[u8], x_mm: f64, y_mm: f64| {
            let image = crate::render_pdf_page(pdf, 0, 72.0, crate::Limits::default()).unwrap();
            let (x, y) = ((x_mm / 25.4 * 72.0) as u32, (y_mm / 25.4 * 72.0) as u32);
            let i = ((y * image.width + x) * 4) as usize;
            [image.rgba[i], image.rgba[i + 1], image.rgba[i + 2]]
        };
        let pdf = write_pdf(&scene).unwrap();
        assert_eq!(sample(&pdf, 12.0, 12.0), [255, 0, 0]);
        assert_eq!(sample(&pdf, 20.0, 20.0), [255, 255, 255]);
        let standalone = write_pdf_pages(&[PdfPage {
            width_mm: scene.width_mm,
            height_mm: scene.height_mm,
            view_box: scene.view_box,
            paths: vec![PdfPath { path: scene.paths[0].path.clone(), color_rgb: [255, 0, 0], stroke_width_mm: None }],
            images: Vec::new(),
        }])
        .unwrap();
        assert_eq!(sample(&standalone, 20.0, 20.0), [255, 0, 0], "standalone PDF API retains nonzero fill");
    }
}

#[cfg(test)]
mod image_tests {
    use super::*;

    fn page(images: Vec<OutputImage>) -> PdfPage {
        let mut square = BezPath::new();
        square.move_to((10.0, 10.0));
        square.line_to((20.0, 10.0));
        square.line_to((20.0, 20.0));
        square.close_path();
        PdfPage {
            width_mm: 100.0,
            height_mm: 100.0,
            view_box: [0.0, 0.0, 100.0, 100.0],
            paths: vec![PdfPath { path: square, color_rgb: [255, 0, 0], stroke_width_mm: Some(0.25) }],
            images,
        }
    }

    fn picture(width_px: u32, height_px: u32) -> OutputImage {
        OutputImage { x: 30.0, y: 30.0, width: 40.0, height: 20.0, width_px, height_px, rgba: vec![200; (width_px * height_px * 4) as usize] }
    }

    #[test]
    fn a_placed_picture_is_embedded_under_the_paths() {
        let plain = write_pdf_pages(&[page(Vec::new())]).unwrap();
        let with = write_pdf_pages(&[page(vec![picture(4, 2)])]).unwrap();
        let text = String::from_utf8_lossy(&with);
        assert!(text.contains("/Subtype/Image"), "an image XObject");
        assert!(!String::from_utf8_lossy(&plain).contains("/Subtype/Image"));
    }

    #[test]
    fn unusable_pictures_are_errors_not_crashes() {
        let mut short = picture(4, 2);
        short.rgba.pop();
        for bad in [
            short,
            OutputImage { width: f64::NAN, ..picture(4, 2) },
            OutputImage { height: 0.0, ..picture(4, 2) },
            OutputImage { width_px: 0, rgba: Vec::new(), ..picture(4, 2) },
            OutputImage { width_px: MAX_IMAGE_SIDE_PX + 1, ..picture(4, 2) },
        ] {
            assert!(!bad.is_valid());
            assert!(write_pdf_pages(&[page(vec![bad])]).is_err());
        }
    }

    #[test]
    fn write_raster_with_dpi_roundtrips_png_and_jpeg_density() {
        let rgba = vec![128u8; 709 * 473 * 4];
        for (ext, name) in [("png", "board.png"), ("jpg", "board.jpg")] {
            let bytes = write_raster_with_dpi(ext, 709, 473, &rgba, 90, Some((300.0, 300.0))).unwrap();
            let crate::Imported::Raster(img) = crate::import(name, &bytes, crate::Limits::default()).unwrap() else {
                panic!("expected raster import for {ext}");
            };
            assert_eq!((img.width, img.height), (709, 473), "{ext}");
            let (xdpi, ydpi) = img.dpi.unwrap_or_else(|| panic!("{ext} dropped DPI metadata"));
            assert!((xdpi - 300.0).abs() < 0.5 && (ydpi - 300.0).abs() < 0.5, "{ext} dpi={:?}", img.dpi);
        }
        assert!(write_raster_with_dpi("png", 4, 4, &[0u8; 64], 90, Some((0.0, 300.0))).is_err());
        assert!(write_raster_with_dpi("jpg", 4, 4, &[0u8; 64], 90, Some((f32::NAN, 300.0))).is_err());
    }
}
