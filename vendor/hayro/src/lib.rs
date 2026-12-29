/*!
A crate for rendering PDF files.

This crate allows you to render pages of a PDF file into bitmaps. It is supposed to be relatively
lightweight, since we do not have any dependencies on the GPU. All the rendering happens on the CPU.

The ultimate goal of this crate is to be a *feature-complete* and *performant* PDF rasterizer.
With that said, we are currently still very far away from reaching that goal: So far, no effort
has been put into performance optimizations, as we are still working on implementing missing features.
However, this crate is currently the most comprehensive and feature-complete
implementation of a PDF rasterizer in pure Rust. This claim is supported by the fact that we currently
include over 1000 PDF files in our regression test suite. The majority of those have been scraped
from the `pdf.js` and `PDFBOX` test suites and therefore represent a very large and diverse sample
of PDF files.

As mentioned, there are still some serious limitations, including lack of support for
encrypted/password-protected PDF files, blending and isolation, knockout groups as well as a range
of smaller features such as color key masking. But you should be able to render the vast majority
of PDF files without too many issues.

## Safety
This crate forbids unsafe code via a crate-level attribute.

## Examples
For usage examples, see the [example](https://github.com/LaurenzV/hayro/tree/master/hayro/examples) in
the GitHub repository.

## Cargo features
This crate has one optional feature:
- `embed-fonts`: See the description of [`hayro-interpret`](https://docs.rs/hayro-interpret/latest/hayro_interpret/#cargo-features) for more information.
*/

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use crate::renderer::{Edges, Renderer};
use hayro_interpret::Device;
use hayro_interpret::FillRule;
use hayro_interpret::InterpreterCache;
use hayro_interpret::InterpreterSettings;
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::hayro_syntax::page::Page;
use hayro_interpret::util::{RectExt, TransformExt};
use hayro_interpret::{BlendMode, Context};
use hayro_interpret::{ClipPath, interpret_page};
use kurbo::{Affine, Rect, Shape};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::rc::Rc;

pub use hayro_interpret;
pub use hayro_interpret::hayro_syntax;
pub use vello_cpu;

use vello_cpu::color::AlphaColor;
use vello_cpu::color::Srgb;
use vello_cpu::color::palette::css::TRANSPARENT;
use vello_cpu::color::palette::css::WHITE;
use vello_cpu::{Level, Pixmap, RenderMode};

mod renderer;
/// PdfCraft patch: exported for its regression test.
pub use renderer::{image_resampling_size, tiling_cell_pixels, tiling_cell_scale, usable_cell_scale};
/// PdfCraft patch: exported for its regression test.
#[doc(hidden)]
pub use renderer::set_skip_offscreen_paths;
/// PdfCraft patch (27): exported for its regression test.
#[doc(hidden)]
pub use renderer::set_cmyk_band_pixels;
/// PdfCraft patch (30): exported for its regression tests.
#[doc(hidden)]
pub use renderer::{OffscreenDraws, offscreen_draws};

/// A cache used by the renderer.
///
/// Ideally, such a cache should be constructed once per PDF and then reused across
/// multiple render invocations on the same document.
#[derive(Clone, Default)]
pub struct RenderCache<'a> {
    pub(crate) interpreter_cache: InterpreterCache<'a>,
    pub(crate) outline_cache: Rc<RefCell<HashMap<u128, Rc<kurbo::BezPath>>>>,
}

impl<'a> RenderCache<'a> {
    /// Create a new render cache.
    pub fn new() -> Self {
        Self {
            interpreter_cache: InterpreterCache::new(),
            outline_cache: Rc::new(RefCell::new(HashMap::new())),
        }
    }
}

/// PdfCraft patch: replacement colours for the "reading colours" view setting (Acrobat's
/// "Replace Document Colors"). Solid paints are mapped by luminance: dark paints move towards
/// `text`, light paints towards `background`. Images, shadings and patterns never pass through
/// the mapping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorReplacement {
    /// The sRGB colour that dark paints (low luminance) are mapped towards.
    pub text: [u8; 3],
    /// The sRGB colour that light paints (high luminance) are mapped towards.
    pub background: [u8; 3],
    /// When `true`, paints with a luminance above 10% are left unchanged, so only near-black
    /// text and line art is recoloured.
    pub only_black: bool,
    /// When `true`, line-art paints are mapped in addition to text paints.
    pub line_art: bool,
}

impl ColorReplacement {
    /// Maps a solid paint colour. `is_text` distinguishes glyph fills/strokes from
    /// plain path art. Alpha is copied verbatim. Never panics.
    pub fn map(&self, rgba8: [u8; 4], is_text: bool) -> [u8; 4] {
        if !is_text && !self.line_art {
            return rgba8;
        }
        let [r, g, b, a] = rgba8;
        // Luminance of the gamma-encoded sRGB bytes, normalized to `0.0..=1.0`.
        let t = (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)) / 255.0;
        if self.only_black && t > 0.10 {
            return rgba8;
        }
        let [text_r, text_g, text_b] = self.text;
        let [background_r, background_g, background_b] = self.background;
        let channel = |text_ch: u8, background_ch: u8| {
            let mixed = f32::from(text_ch) * (1.0 - t) + f32::from(background_ch) * t;
            // The mixture of two channel values with weights summing to one stays within
            // `0.0..=255.0` up to float noise; the clamp keeps the cast total anyway.
            mixed.round().clamp(0.0, 255.0) as u8
        };
        [
            channel(text_r, background_r),
            channel(text_g, background_g),
            channel(text_b, background_b),
            a,
        ]
    }
}

/// Settings to apply during rendering.
#[derive(Clone, Copy)]
pub struct RenderSettings {
    /// How much the contents should be scaled into the x direction.
    pub x_scale: f32,
    /// How much the contents should be scaled into the y direction.
    pub y_scale: f32,
    /// The width of the viewport. If this is set to `None`, the width will be chosen
    /// automatically based on the scale factor and the dimensions of the PDF.
    pub width: Option<u16>,
    /// The height of the viewport. If this is set to `None`, the height will be chosen
    /// automatically based on the scale factor and the dimensions of the PDF.
    pub height: Option<u16>,
    /// The background color. Determines the color of the base
    /// rectangle during rendering to a pixmap.
    pub bg_color: AlphaColor<Srgb>,
    /// PdfCraft patch: top-left corner of the rendered region, in device pixels of the scaled
    /// page. Together with `width`/`height` this renders one tile of a large page.
    pub x_offset: f32,
    /// See `x_offset`.
    pub y_offset: f32,
    /// PdfCraft patch: when set, solid text and line-art paint colours are remapped while
    /// rendering; `None` renders exactly as without the patch.
    pub color_replacement: Option<ColorReplacement>,
    /// PdfCraft patch (31): the most coverage values the rasterizer keeps for the page; paths
    /// past it are left out, with `InterpreterWarning::ContentTruncated`. `None` keeps as many
    /// as a strip's index reaches (2^31).
    pub max_coverage: Option<usize>,
    /// Craft patch (hard edges): fills, strokes, glyph outlines and clips are drawn with hard
    /// edges, each pixel covered or not, instead of anti-aliased, so shapes that share an edge
    /// leave no seam. Images and soft masks are drawn as before. `false` renders as without the
    /// patch.
    pub hard_edges: bool,
    /// Craft patch (hard edges): device pixels per output pixel, for a caller that reduces the
    /// render (draws at `k`× and box-averages); the thinnest-stroke floor is one output pixel.
    /// A value that is not finite or below 1 counts as 1, the unpatched floor.
    pub output_pixel: f32,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            x_scale: 1.0,
            y_scale: 1.0,
            width: None,
            height: None,
            bg_color: TRANSPARENT,
            x_offset: 0.0,
            y_offset: 0.0,
            color_replacement: None,
            max_coverage: None,
            hard_edges: false,
            output_pixel: 1.0,
        }
    }
}

/// Render the page with the given settings to a pixmap.
pub fn render<'a>(
    page: &'a Page<'a>,
    cache: &RenderCache<'a>,
    interpreter_settings: &InterpreterSettings,
    render_settings: &RenderSettings,
) -> Pixmap {
    let (pix_width, pix_height) = render_size(page, render_settings);
    let mut pixmap = Pixmap::new(pix_width, pix_height);
    render_into(
        page,
        cache,
        interpreter_settings,
        render_settings,
        pixmap.data_as_u8_slice_mut(),
    );
    pixmap
}

/// PdfCraft patch: the size in pixels of what [`render`] produces with these settings.
pub fn render_size(page: &Page<'_>, render_settings: &RenderSettings) -> (u16, u16) {
    let (width, height) = page.render_dimensions();
    let (scaled_width, scaled_height) = (
        (width * render_settings.x_scale) as f64,
        (height * render_settings.y_scale) as f64,
    );
    (
        render_settings.width.unwrap_or(scaled_width.floor() as u16),
        render_settings
            .height
            .unwrap_or(scaled_height.floor() as u16),
    )
}

/// PdfCraft patch: [`render`] into `buffer`, premultiplied RGBA8 rows of [`render_size`]
/// pixels, so the caller chooses the allocation (one aligned to whole pixels can then become
/// texture data without a copy). `buffer.len()` must be width × height × 4; any other length
/// leaves `buffer` untouched (vello_cpu asserts on the length, and a panic must not be reachable).
pub fn render_into<'a>(
    page: &'a Page<'a>,
    cache: &RenderCache<'a>,
    interpreter_settings: &InterpreterSettings,
    render_settings: &RenderSettings,
    buffer: &mut [u8],
) {
    let (x_scale, y_scale) = (render_settings.x_scale, render_settings.y_scale);
    let initial_transform = Affine::translate((-render_settings.x_offset as f64, -render_settings.y_offset as f64))
        * Affine::scale_non_uniform(x_scale as f64, y_scale as f64)
        * page.initial_transform(true).to_kurbo();

    let (pix_width, pix_height) = render_size(page, render_settings);
    let expected = (pix_width as usize)
        .checked_mul(pix_height as usize)
        .and_then(|n| n.checked_mul(4));
    if expected != Some(buffer.len()) {
        return;
    }
    let mut state = Context::new(
        initial_transform,
        Rect::new(0.0, 0.0, pix_width as f64, pix_height as f64),
        &cache.interpreter_cache,
        page.xref(),
        interpreter_settings.clone(),
    );

    let vc_settings = vello_cpu::RenderSettings {
        level: Level::new(),
        num_threads: 0,
        render_mode: RenderMode::OptimizeSpeed,
    };

    // PdfCraft patch (#7097): the full scaled page's visible device box in this render's
    // coordinates, so `snap_hairline` keeps strokes on the page's outer edges visible without
    // treating a tile seam as a page edge.
    let (page_width, page_height) = page.render_dimensions();
    // The page's last whole pixel, from the page and scale only, so a tile of any width shares
    // the full render's edge. A fractional last pixel is left out: whole-page canvases are
    // `floor` (`render_size`) or pdfcraft-render's `ceil` with a 0.01 px tolerance wide, and
    // only a whole pixel exists in both, so an edge hairline snapped onto it stays visible.
    // The scaled size is taken exactly as `render_size` takes it (an `f32` product, floored),
    // so the edge never lies past the canvas `render_size` allocates.
    let full_side = |pt: f32, scale: f32| {
        let scaled = f64::from(pt * scale);
        if !scaled.is_finite() || scaled <= 0.0 { 0.0 } else { scaled.floor() }
    };
    let x0 = -f64::from(render_settings.x_offset);
    let y0 = -f64::from(render_settings.y_offset);
    let snap_bounds = Rect::new(
        x0,
        y0,
        x0 + full_side(page_width, x_scale),
        y0 + full_side(page_height, y_scale),
    );

    let mut device = Renderer::new(
        pix_width,
        pix_height,
        vc_settings,
        cache,
        render_settings.color_replacement,
        interpreter_settings.preview,
        Edges::new(render_settings.hard_edges, render_settings.output_pixel),
        interpreter_settings.warning_sink.clone(),
        snap_bounds,
    );

    if let Some(max) = render_settings.max_coverage {
        device.ctx.set_max_coverage(max);
    }

    // PdfCraft patch (18): the page renders as one transparency group (the page group). Its
    // objects composite with an initially transparent backdrop, and the group is then put on
    // the paper (ISO 32000-2, page group), so a blend mode only blends where something was
    // drawn: a /BM /Screen fill over an empty part of the page keeps its color (#2970).
    // Under reading colors the background is painted *inside* the group instead, as its
    // initial backdrop, so a Multiply highlight blends with the dark background: outside it,
    // the highlight kept its own flat color and the words under it vanished into the band
    // (#1548). Reading colors replace the page's colors anyway; for document colors the
    // background stays outside, or every separable mode but Normal, Multiply, Darken and
    // HardLight would blend with the white paper. Craft patch: a plate render keeps the
    // background inside as well, so blend modes on a separation's film blend with the paper.
    let backdrop_inside =
        render_settings.color_replacement.is_some() || interpreter_settings.plate.is_some();
    if backdrop_inside {
        device.push_transparency_group(1.0, None, BlendMode::Normal);
    }

    device.ctx.set_paint(render_settings.bg_color);
    device
        .ctx
        .fill_rect(&Rect::new(0.0, 0.0, pix_width as f64, pix_height as f64));
    let mut clip_path = page.intersected_crop_box().to_kurbo().to_path(0.1);
    clip_path.apply_affine(initial_transform);
    device.push_clip_path(&ClipPath {
        path: clip_path,
        fill: FillRule::NonZero,
    });
    if !backdrop_inside {
        device.push_transparency_group(1.0, None, BlendMode::Normal);
    }

    interpret_page(page, &mut state, &mut device);
    // PdfCraft patch (31): what the rasterizer left out once its coverage was full (a page that
    // paints the same content millions of times over) is content left out, said as such.
    if device.ctx.coverage_full() {
        (interpreter_settings.warning_sink)(hayro_interpret::InterpreterWarning::ContentTruncated);
    }

    if !backdrop_inside {
        device.pop_transparency_group();
    }
    device.pop_clip_path();
    if backdrop_inside {
        device.pop_transparency_group();
    }

    let mut resources = vello_cpu::Resources::default();
    device.ctx.render_to_buffer(
        &mut resources,
        buffer,
        pix_width,
        pix_height,
        vc_settings.render_mode,
    );
}

// Just a convenience method for testing.
#[doc(hidden)]
pub fn render_pdf(
    pdf: &Pdf,
    scale: f32,
    settings: InterpreterSettings,
    color_replacement: Option<ColorReplacement>,
    range: Option<RangeInclusive<usize>>,
) -> Option<Vec<Pixmap>> {
    let cache = RenderCache::new();
    let rendered = pdf
        .pages()
        .iter()
        .enumerate()
        .flat_map(|(idx, page)| {
            if range.clone().is_some_and(|range| !range.contains(&idx)) {
                return None;
            }

            let pixmap = render(
                page,
                &cache,
                &settings,
                &RenderSettings {
                    x_scale: scale,
                    y_scale: scale,
                    bg_color: WHITE,
                    color_replacement,
                    ..Default::default()
                },
            );

            Some(pixmap)
        })
        .collect();

    Some(rendered)
}

pub(crate) fn derive_settings(settings: &vello_cpu::RenderSettings) -> vello_cpu::RenderSettings {
    vello_cpu::RenderSettings {
        num_threads: 0,
        ..*settings
    }
}

// PdfCraft patch: unit tests for the reading-colours mapping.
#[cfg(test)]
mod color_replacement_tests {
    use super::ColorReplacement;

    fn config(
        text: [u8; 3],
        background: [u8; 3],
        only_black: bool,
        line_art: bool,
    ) -> ColorReplacement {
        ColorReplacement {
            text,
            background,
            only_black,
            line_art,
        }
    }

    #[test]
    fn black_maps_to_text_colour() {
        let r = config([0x12, 0x34, 0x56], [0xff, 0xff, 0xff], false, true);
        assert_eq!(r.map([0x00, 0x00, 0x00, 0xff], true), [0x12, 0x34, 0x56, 0xff]);
    }

    #[test]
    fn white_maps_to_background() {
        let r = config([0x00, 0x00, 0x00], [0xab, 0xcd, 0xef], false, true);
        assert_eq!(r.map([0xff, 0xff, 0xff, 0xff], true), [0xab, 0xcd, 0xef, 0xff]);
    }

    #[test]
    fn midgrey_interpolates() {
        // 0x80 grey between black text and a white background lands near 0x80.
        let r = config([0x00, 0x00, 0x00], [0xff, 0xff, 0xff], false, true);
        let [mapped_r, mapped_g, mapped_b, mapped_a] = r.map([0x80, 0x80, 0x80, 0xff], true);
        assert!(mapped_r.abs_diff(0x80) <= 2);
        assert!(mapped_g.abs_diff(0x80) <= 2);
        assert!(mapped_b.abs_diff(0x80) <= 2);
        assert_eq!(mapped_a, 0xff);
    }

    #[test]
    fn alpha_copied_verbatim() {
        let r = config([0xff, 0x00, 0x00], [0x00, 0x00, 0xff], false, true);
        assert_eq!(r.map([0x00, 0x00, 0x00, 137], true), [0xff, 0x00, 0x00, 137]);
        assert_eq!(r.map([0xff, 0xff, 0xff, 0], true), [0x00, 0x00, 0xff, 0]);
    }

    #[test]
    fn only_black_threshold() {
        // White text on black: a mapped grey v becomes 255 - v, so mapped and skipped
        // values are distinguishable.
        let r = config([0xff, 0xff, 0xff], [0x00, 0x00, 0x00], true, true);
        // Luminance t = 25/255 ≈ 0.098 is just under the 0.10 threshold: mapped.
        assert_eq!(r.map([25, 25, 25, 255], true), [230, 230, 230, 255]);
        // Luminance t = 27/255 ≈ 0.106 is just over it: left unchanged.
        assert_eq!(r.map([27, 27, 27, 255], true), [27, 27, 27, 255]);
    }

    #[test]
    fn line_art_false_skips_paths_but_not_text() {
        let r = config([0xff, 0xff, 0xff], [0x00, 0x00, 0x00], false, false);
        // A plain path fill is left unchanged when line art is off.
        assert_eq!(r.map([0x00, 0x00, 0x00, 255], false), [0x00, 0x00, 0x00, 255]);
        // Text fills/strokes still map.
        assert_eq!(r.map([0x00, 0x00, 0x00, 255], true), [0xff, 0xff, 0xff, 255]);
    }
}

// PdfCraft patch: end-to-end test for the reading-colours renderer hook.
#[cfg(test)]
mod color_replacement_render_tests {
    use super::{ColorReplacement, InterpreterSettings, Pdf, Pixmap, render_pdf};
    use vello_cpu::color::{AlphaColor, Srgb};

    /// A one-page 200×100 pt PDF with a white background rect, black Helvetica text,
    /// a solid red `rg` rect, a CMYK-filled rect and a 4×4 uncompressed `/DeviceRGB`
    /// image. Byte-level object layout follows `fixture()` in
    /// `crates/automation/tests/automation.rs`.
    fn fixture() -> Vec<u8> {
        let body = "1 1 1 rg 0 0 200 100 re f\n\
                    0 0 0 rg BT /F1 24 Tf 20 70 Td (HI) Tj ET\n\
                    1 0 0 rg 20 20 50 40 re f\n\
                    1 0 0 0 k 100 20 50 40 re f\n\
                    q 20 0 0 20 160 20 cm /Im0 Do Q";
        // 16 opaque pure-blue pixels; blue's low luminance makes an (incorrect) mapping
        // immediately visible as a light grey.
        let image: Vec<u8> = (0..16).flat_map(|_| [0x00_u8, 0x00, 0xff]).collect();

        let mut objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [4 0 R] /Count 1 /MediaBox [0 0 200 100] >>".to_vec(),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << /Font << /F1 3 0 R >> \
              /XObject << /Im0 6 0 R >> >> >>"
                .to_vec(),
            format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()).into_bytes(),
        ];
        let mut image_obj = format!(
            "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 /ColorSpace /DeviceRGB \
             /BitsPerComponent 8 /Length {} >>\nstream\n",
            image.len()
        )
        .into_bytes();
        image_obj.extend_from_slice(&image);
        image_obj.extend_from_slice(b"\nendstream");
        objs.push(image_obj);

        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    fn replacement(line_art: bool) -> ColorReplacement {
        ColorReplacement {
            text: [0xff, 0xff, 0xff],
            background: [0x00, 0x00, 0x00],
            only_black: false,
            line_art,
        }
    }

    /// A one-page 100×50 pt PDF whose only content is a 4×4 `/ImageMask` stencil (CCITT-style
    /// line art) painted with the current fill colour, black. Each row's four samples are
    /// `0011`: under `/Decode [0 1]` a sample value of 0 marks the painted area, so the left
    /// half of the 40×40 pt image paints and the right half does not.
    fn stencil_fixture() -> Vec<u8> {
        let body = "0 0 0 rg q 40 0 0 40 30 5 cm /Im0 Do Q";
        // Four rows, one byte each (a 4-wide row uses the top nibble): samples 0,0,1,1 —
        // under Decode [0 1] the zeros paint, so the left half of every row is ink and the
        // right half is unpainted.
        let mask: [u8; 4] = [0x30, 0x30, 0x30, 0x30];

        let objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 100 50] >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /XObject << /Im0 5 0 R >> >> >>"
                .to_vec(),
            format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()).into_bytes(),
            {
                let mut o = format!(
                    "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 /ImageMask true \
                     /BitsPerComponent 1 /Decode [0 1] /Length {} >>\nstream\n",
                    mask.len()
                )
                .into_bytes();
                o.extend_from_slice(&mask);
                o.extend_from_slice(b"\nendstream");
                o
            },
        ];

        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    /// Renders the stencil fixture the way the app's render crate drives hayro for a
    /// white-on-black user: the page clears to `bg` (`RenderSettings.bg_color`) while the
    /// solid paints go through `color_replacement`. `render_pdf` cannot express the mapped
    /// clear colour (it always clears white).
    fn render_stencil_on(
        bg: AlphaColor<Srgb>,
        color_replacement: Option<ColorReplacement>,
    ) -> Pixmap {
        use super::{RenderCache, RenderSettings, render};

        let pdf = Pdf::new(stencil_fixture()).unwrap();
        let cache = RenderCache::new();
        let settings = RenderSettings {
            x_scale: 1.0,
            y_scale: 1.0,
            bg_color: bg,
            color_replacement,
            ..RenderSettings::default()
        };
        render(
            pdf.pages().get(0).expect("the fixture has one page"),
            &cache,
            &InterpreterSettings::default(),
            &settings,
        )
    }

    fn render(color_replacement: Option<ColorReplacement>) -> Pixmap {
        let pdf = Pdf::new(fixture()).unwrap();
        render_pdf(
            &pdf,
            1.0,
            InterpreterSettings::default(),
            color_replacement,
            None,
        )
        .unwrap()
        .remove(0)
    }

    /// Samples the pixel at (x, y); all fixture content is opaque, so the premultiplied
    /// value is the straight colour.
    fn sample(pixmap: &Pixmap, x: u16, y: u16) -> [u8; 4] {
        let p = pixmap.sample(x, y);
        [p.r, p.g, p.b, p.a]
    }

    fn count_pixels(
        pixmap: &Pixmap,
        region: (u16, u16, u16, u16),
        matches: impl Fn([u8; 4]) -> bool,
    ) -> u32 {
        let (x0, y0, x1, y1) = region;
        let mut count = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                if matches(sample(pixmap, x, y)) {
                    count += 1;
                }
            }
        }
        count
    }

    #[test]
    fn color_replacement_maps_text_and_line_art() {
        let is_white = |p: [u8; 4]| p == [255, 255, 255, 255];
        let is_black = |p: [u8; 4]| p == [0, 0, 0, 255];

        let control = render(None);
        let replaced = render(Some(replacement(true)));

        // Background: the full-page white rect is line art and maps to the
        // `background` colour exactly (t = 1.0).
        assert_eq!(sample(&control, 5, 5), [255, 255, 255, 255]);
        assert_eq!(sample(&replaced, 5, 5), [0, 0, 0, 255]);

        // Text: solid black glyph cores in the control, fully white after replacement.
        // Region covers the "HI" glyphs (PDF baseline y=70, 24 pt → device y 10..34).
        let text_region = (16, 10, 56, 34);
        assert!(count_pixels(&control, text_region, is_black) >= 10);
        assert!(count_pixels(&replaced, text_region, is_white) >= 10);

        // Red rect: luminance t ≈ 0.2126 maps every channel to 255·(1−t) ≈ 201 (≈0xC9),
        // a near-white neutral grey.
        assert_eq!(sample(&control, 45, 60), [255, 0, 0, 255]);
        let [r, g, b, a] = sample(&replaced, 45, 60);
        assert!(r.abs_diff(201) <= 4, "red channel {r} not ≈ 201");
        assert!(g.abs_diff(201) <= 4 && b.abs_diff(201) <= 4, "g/b not ≈ 201: {g}/{b}");
        assert_eq!(a, 255);

        // CMYK rect (cyan): mapped to a neutral grey that differs from the control
        // colour, whatever exact value the CMYK→RGB transform produces.
        let cmyk_control = sample(&control, 125, 60);
        let cmyk_replaced = sample(&replaced, 125, 60);
        assert_ne!(cmyk_control[..3], cmyk_replaced[..3]);
        assert!(
            (i32::from(cmyk_replaced[0]) - i32::from(cmyk_replaced[1])).abs() <= 2
                && (i32::from(cmyk_replaced[1]) - i32::from(cmyk_replaced[2])).abs() <= 2,
            "mapped CMYK not neutral: {cmyk_replaced:?}"
        );
        assert_eq!(cmyk_replaced[3], 255);

        // Image pixels pass through untouched, identical to the control render.
        assert_eq!(sample(&control, 170, 70), [0, 0, 255, 255]);
        assert_eq!(sample(&replaced, 170, 70), [0, 0, 255, 255]);

        // With line-art replacement off, the red rect and the background rect keep
        // their original colours while text is still replaced.
        let no_line_art = render(Some(replacement(false)));
        assert_eq!(sample(&no_line_art, 45, 60), [255, 0, 0, 255]);
        assert_eq!(sample(&no_line_art, 5, 5), [255, 255, 255, 255]);
        assert!(count_pixels(&no_line_art, text_region, is_white) >= 10);
    }

    /// A stencil mask's ink paints with the mapped solid colour on the mapped background:
    /// it is line art in disguise, so white-on-black must leave it visible (black ink on
    /// black would disappear). The image occupies device x 30..70, y 5..45 (PDF 30..70 ×
    /// 5..45 pt); its left half is painted ink, its right half shows the page background.
    #[test]
    fn color_replacement_maps_stencil_mask_ink() {
        use vello_cpu::color::palette::css::{BLACK, WHITE};

        let control = render_stencil_on(WHITE, None);
        let replaced = render_stencil_on(BLACK, Some(replacement(true)));

        // Control: the page clears white and the stencil's ink keeps its black fill colour.
        assert_eq!(sample(&control, 5, 5), [255, 255, 255, 255]);
        assert_eq!(sample(&control, 40, 25), [0, 0, 0, 255]);
        // With white-on-black, the background clears black and the ink maps to white: ink
        // and background stay distinguishable, and each matches its mapped colour exactly.
        assert_eq!(sample(&replaced, 5, 5), [0, 0, 0, 255]);
        let ink = sample(&replaced, 40, 25);
        assert_eq!(ink, [255, 255, 255, 255]);
        assert_ne!(ink[..3], sample(&replaced, 5, 5)[..3], "ink must differ from the background");
        // The unpainted right half of the image area shows the mapped background.
        assert_eq!(sample(&replaced, 60, 25), [0, 0, 0, 255]);

        // The line-art gate holds: with line-art replacement off, the ink keeps its
        // original colour while the page still clears to the background.
        let no_line_art = render_stencil_on(BLACK, Some(replacement(false)));
        assert_eq!(sample(&no_line_art, 5, 5), [0, 0, 0, 255]);
        assert_eq!(sample(&no_line_art, 40, 25), [0, 0, 0, 255]);
    }
}

/// PdfCraft patch (#3296): a mesh shading paints its triangles alone (`EncodedShadingPattern::extent`),
/// and one with no triangle on the canvas paints nothing.
#[cfg(test)]
mod mesh_extent_tests {
    use super::{InterpreterSettings, Pdf, Pixmap, RenderCache, RenderSettings, render};
    use vello_cpu::color::palette::css::WHITE;

    /// A one-page 200×200 pt PDF whose content is `body`, with a type 4 (free-form triangle)
    /// shading `/Sh0`: one red triangle with corners (x0, y0), (x1, y0) and (x0, y1) in user
    /// space, and an ExtGState `/Half` with 50% alpha.
    fn fixture(body: &str, (x0, y0, x1, y1): (i32, i32, i32, i32)) -> Vec<u8> {
        // Three vertices: a flag, x and y (8 bits each, decoded into the ranges) and RGB.
        let mesh: [u8; 18] = [
            0, 0, 0, 255, 0, 0, //
            0, 255, 0, 255, 0, 0, //
            0, 0, 255, 255, 0, 0,
        ];
        let mut objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Shading << /Sh0 5 0 R >> \
              /ExtGState << /Half << /ca 0.5 /CA 0.5 >> >> >> >>"
                .to_vec(),
            format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()).into_bytes(),
        ];
        let mut shading = format!(
            "<< /ShadingType 4 /ColorSpace /DeviceRGB /BitsPerCoordinate 8 /BitsPerComponent 8 \
             /BitsPerFlag 8 /Decode [{x0} {x1} {y0} {y1} 0 1 0 1 0 1] /Length {} >>\nstream\n",
            mesh.len()
        )
        .into_bytes();
        shading.extend_from_slice(&mesh);
        shading.extend_from_slice(b"\nendstream");
        objs.push(shading);

        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes(),
        );
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    fn render_at(pdf: Vec<u8>, scale: f32) -> Pixmap {
        let pdf = Pdf::new(pdf).unwrap();
        let cache = RenderCache::new();
        let settings = RenderSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
            ..RenderSettings::default()
        };
        render(
            pdf.pages().get(0).expect("the fixture has one page"),
            &cache,
            &InterpreterSettings::default(),
            &settings,
        )
    }

    fn px(pixmap: &Pixmap, x: u16, y: u16) -> [u8; 4] {
        let p = pixmap.sample(x, y);
        [p.r, p.g, p.b, p.a]
    }

    fn inked(pixmap: &Pixmap) -> usize {
        (0..pixmap.height())
            .flat_map(|y| (0..pixmap.width()).map(move |x| (x, y)))
            .filter(|&(x, y)| px(pixmap, x, y) != [255, 255, 255, 255])
            .count()
    }

    /// The triangle (100, 100)–(110, 100)–(100, 110) in a 200 pt page: in device space (y
    /// down) the pixel (102, 97) is inside it, (108, 91) past its hypotenuse, and the rest of
    /// the page is nowhere near it.
    #[test]
    fn a_mesh_paints_its_triangles_alone() {
        let white = [255, 255, 255, 255];
        for scale in [1.0_f32, 4.0] {
            let p = render_at(fixture("/Sh0 sh", (100, 100, 110, 110)), scale);
            let at = |x: f32, y: f32| ((x * scale) as u16, (y * scale) as u16);
            let (x, y) = at(102.5, 97.5);
            assert_eq!(
                px(&p, x, y),
                [255, 0, 0, 255],
                "scale {scale}: inside the triangle"
            );
            let (x, y) = at(108.5, 91.5);
            assert_eq!(px(&p, x, y), white, "scale {scale}: past the hypotenuse");
            let (x, y) = at(150.0, 50.0);
            assert_eq!(px(&p, x, y), white, "scale {scale}: far from it");
            let (x, y) = at(10.0, 190.0);
            assert_eq!(
                px(&p, x, y),
                white,
                "scale {scale}: the texture is not repeated"
            );
            // A 10 × 10 pt right triangle covers 50 pt²; the sampler counts the pixels whose
            // corner lies inside it (36 at scale 1, nearer 50 as the scale grows), and nothing
            // beyond its own bounding box is touched.
            let area = inked(&p) as f32 / (scale * scale);
            assert!(
                (30.0..=60.0).contains(&area),
                "scale {scale}: {area} pt² inked"
            );
        }
    }

    /// The alpha of the graphics state still applies: red at 50% over white is pink.
    #[test]
    fn a_mesh_keeps_the_graphics_state_alpha() {
        let p = render_at(fixture("/Half gs /Sh0 sh", (100, 100, 110, 110)), 1.0);
        let [r, g, b, a] = px(&p, 102, 97);
        assert!(
            r == 255 && (120..=136).contains(&g) && g == b && a == 255,
            "{:?}",
            [r, g, b, a]
        );
    }

    /// A mesh whose triangle lies off the canvas paints nothing, and costs no texture.
    #[test]
    fn a_mesh_off_the_canvas_paints_nothing() {
        let p = render_at(fixture("/Sh0 sh", (300, 300, 310, 310)), 1.0);
        assert_eq!(inked(&p), 0);
        // One straddling the edge paints its part on the canvas.
        let p = render_at(fixture("/Sh0 sh", (195, 100, 205, 110)), 1.0);
        assert_eq!(px(&p, 196, 98), [255, 0, 0, 255]);
        assert_eq!(px(&p, 150, 50), [255, 255, 255, 255]);
    }
    // Adapted from storytold/pdfcraft#5318, approved head 8b1d5f96 (MIT OR Apache-2.0).
    /// ISO 32000-2 §11.6.4.4: the fill and stroke opacity (`ca`, `CA`) in effect when a tiling
    /// pattern paints apply to the whole pattern, as to a solid colour or a shading pattern. A
    /// coloured pattern drew opaque whatever the opacity, and an uncoloured one took the fill
    /// opacity current at `scn`, so a `gs` after it had no effect. MuPDF and Ghostscript draw every
    /// band below at 25 %, except the uncoloured stroke, which takes its own 75 % stroke opacity
    /// under a 25 % fill opacity (so a stroke that took `ca` would show). Poppler and PDFium don't
    /// follow the stroke opacity for a pattern: the coloured stroke comes out opaque and the
    /// uncoloured one at `ca`.
    #[test]
    fn tiling_pattern_uses_the_alpha_current_at_paint_time() {
        let content = "q /F1 gs /Pattern cs /P0 scn 0 80 100 15 re f Q \
                       q /Pattern cs /P0 scn /F1 gs 0 55 100 15 re f Q \
                       q /Pattern cs /P0 scn /F1 gs 0 70 50 10 re f /F2 gs 50 70 50 10 re f Q \
                       q /CS0 cs 1 0 0 /P1 scn /F1 gs 0 30 100 15 re f Q \
                       q /Pattern CS /P0 SCN /S1 gs 10 w 0 12 m 100 12 l S Q \
                       q /F1 gs /CS0 CS 1 0 0 /P1 SCN /S2 gs 6 w 0 23 m 100 23 l S Q \
                       q /Pattern cs /P0 scn 0 0 10 5 re f Q";
        let pdf = format!(
            "%PDF-1.7
    1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
    2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
    3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R
      /Resources << /ExtGState << /S1 << /CA 0.25 >> /S2 << /CA 0.75 >> /F1 << /ca 0.25 >> /F2 << /ca 0.75 >> >> /ColorSpace << /CS0 [/Pattern /DeviceRGB] >>
      /Pattern << /P0 5 0 R /P1 6 0 R >> >> >> endobj
    4 0 obj << /Length {} >> stream
    {content}
    endstream endobj
    5 0 obj << /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 /Resources << >> /Length 23 >> stream
    1 0 0 rg 0 0 10 10 re f
    endstream endobj
    6 0 obj << /PatternType 1 /PaintType 2 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 /Resources << >> /Length 14 >> stream
    0 0 10 10 re f
    endstream endobj
    trailer << /Root 1 0 R >>
    %%EOF",
            content.len()
        );
        let p = render_at(pdf.into_bytes(), 1.0);
        let px = |x: u16, y: u16| {
            let c = p.sample(x, y);
            vec![c.r, c.g, c.b, c.a]
        };
        // Red at 25% over white is about (255, 191, 191); opaque red would be (255, 0, 0).
        for (what, y) in [
            ("coloured, /ca set before scn", 13),
            ("coloured, /ca set after scn", 38),
            ("uncoloured, /ca set after scn", 63),
            ("coloured stroke, /CA set after SCN", 88),
        ] {
            let c = px(50, y);
            assert!(c[0] >= 250 && (185..=197).contains(&c[1]) && (185..=197).contains(&c[2]), "{what}: {c:?}");
        }
        // Red at 75% over white is about (255, 64, 64): the stroke opacity, not the fill's 25%.
        let c = px(50, 77);
        assert!(c[0] >= 250 && (55..=73).contains(&c[1]) && (55..=73).contains(&c[2]), "uncoloured stroke, /CA set after SCN: {c:?}");
        // The same selected pattern keeps different alpha values in the cell cache.
        for (x, expected) in [(25, 185..=197), (75, 55..=73)] {
            let c = px(x, 25);
            assert!(c[0] >= 250 && expected.contains(&c[1]) && expected.contains(&c[2]), "reused fill at x={x}: {c:?}");
        }
        // Without an opacity in force the pattern stays opaque.
        assert_eq!(px(5, 97), vec![255, 0, 0, 255], "no opacity");
    }

    /// The same rule where a step too large for a cell pixmap draws the cell once (#3349): the cell
    /// is rendered on its own and must take the opacity in force too, fill and stroke alike,
    /// coloured or uncoloured.
    #[test]
    fn a_tiling_pattern_drawn_once_uses_the_alpha_current_at_paint_time() {
        let render = |content: &str| {
            let cell = "0 0 1 rg 0 0 10 10 re f";
            let pdf = format!(
                "%PDF-1.7
    1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
    2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
    3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R
      /Resources << /ExtGState << /F1 << /ca 0.25 >> /F2 << /ca 0.75 >> /S1 << /CA 0.25 >> >> /ColorSpace << /CS0 [/Pattern /DeviceRGB] >> /Pattern << /P1 5 0 R /P2 6 0 R >> >> >> endobj
    4 0 obj << /Length {} >> stream
    {content}
    endstream endobj
    5 0 obj << /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 3 /BBox [0 0 10 10] /XStep 2147480100 /YStep 2147480100 /Matrix [1 0 0 -1 10 20] /Length {} >> stream
    {cell}
    endstream endobj
    6 0 obj << /Type /Pattern /PatternType 1 /PaintType 2 /TilingType 3 /BBox [0 0 10 10] /XStep 2147480100 /YStep 2147480100 /Matrix [1 0 0 -1 10 20] /Length 14 >> stream
    0 0 10 10 re f
    endstream endobj
    trailer << /Root 1 0 R >>
    %%EOF",
                content.len(),
                cell.len()
            );
            render_at(pdf.into_bytes(), 1.0)
        };
        let sample = |p: &Pixmap, x| {
            let c = p.sample(x, 25);
            [c.r, c.g, c.b, c.a]
        };
        // Blue at 25% over white is about (191, 191, 255); opaque blue would be (0, 0, 255).
        for (what, content) in [
            ("fill under /ca 0.25", "/F1 gs /Pattern cs /P1 scn 0 0 40 40 re f"),
            ("stroke under /CA 0.25", "/Pattern CS /P1 SCN /S1 gs 20 w 0 15 m 40 15 l S"),
            ("uncoloured fill, /ca set after scn", "/CS0 cs 0 0 1 /P2 scn /F1 gs 0 0 40 40 re f"),
            ("uncoloured stroke, /CA set after SCN", "/CS0 CS 0 0 1 /P2 SCN /S1 gs 20 w 0 15 m 40 15 l S"),
        ] {
            let c = sample(&render(content), 15);
            assert!((185..=197).contains(&c[0]) && (185..=197).contains(&c[1]) && c[2] >= 250, "{what}: {c:?}");
        }
        let opaque = render("/Pattern cs /P1 scn 0 0 40 40 re f");
        assert_eq!(sample(&opaque, 15), [0, 0, 255, 255], "no opacity");

        let reused = render("/Pattern cs /P1 scn /F1 gs 10 10 5 10 re f /F2 gs 15 10 5 10 re f");
        for (x, expected) in [(12, 185..=197), (17, 55..=73)] {
            let c = sample(&reused, x);
            assert!(expected.contains(&c[0]) && expected.contains(&c[1]) && c[2] >= 250, "reused single cell at x={x}: {c:?}");
        }
    }


}


/// PdfCraft patch (#7936): a minified 1-bit Type 3 glyph uses bilinear (`Medium`) sampling for its
/// final draw so thin-stroke coverage survives fractional placement, while non-1-bit Type 3
/// glyphs keep nearest-neighbour (`Low`) sampling.
#[cfg(test)]
mod type3_one_bit_minification_tests {
    use super::{InterpreterSettings, Pdf, Pixmap, RenderCache, RenderSettings, render};
    use vello_cpu::color::palette::css::WHITE;

    fn render_type3_glyph(image_obj: &str) -> Pixmap {
        let content = "BT /F1 1 Tf 1 0 0 1 10.6 4 Tm (A) Tj ET";
        let glyph = "10 0 d0 q 5.1 0 0 2 0 0 cm /Im0 Do Q";
        let objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 30 10] >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_vec(),
            format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
            b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 6 2] /FontMatrix [1 0 0 1 0 0] \
              /FirstChar 65 /LastChar 65 /Widths [6] /Encoding << /Differences [65 /a] >> \
              /CharProcs << /a 6 0 R >> /Resources << /XObject << /Im0 7 0 R >> >> >>"
                .to_vec(),
            format!("<< /Length {} >>\nstream\n{glyph}\nendstream", glyph.len()).into_bytes(),
            image_obj.as_bytes().to_vec(),
        ];

        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes(),
        );
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );

        let pdf = Pdf::new(out).unwrap();
        let cache = RenderCache::new();
        let settings = RenderSettings {
            x_scale: 1.0,
            y_scale: 1.0,
            bg_color: WHITE,
            ..RenderSettings::default()
        };
        render(
            pdf.pages().get(0).expect("fixture has one page"),
            &cache,
            &InterpreterSettings::default(),
            &settings,
        )
    }

    fn px(pixmap: &Pixmap, x: u16, y: u16) -> [u8; 4] {
        let p = pixmap.sample(x, y);
        [p.r, p.g, p.b, p.a]
    }

    fn has_ink_in_glyph_box(pixmap: &Pixmap) -> bool {
        (3..8).any(|y| (9..18).any(|x| px(pixmap, x, y) != [255, 255, 255, 255]))
    }

    /// A 10x1 1-bit `/ImageMask` glyph shrunk to 5.1 px (`new_width = 6`) and placed at x = 10.6
    /// puts the area-averaged stroke pixel in `[10.6, 11.45]`, between pixel centres 10.5 and
    /// 11.5. Nearest-neighbour sampling drops it completely; bilinear (`Medium`) sampling preserves
    /// its coverage.
    #[test]
    fn one_bit_type3_glyph_keeps_thin_stroke_at_fractional_placement() {
        let data = "7FFF>";
        let img = format!(
            "<< /Type /XObject /Subtype /Image /Width 10 /Height 1 /ImageMask true \
             /BitsPerComponent 1 /Filter /ASCIIHexDecode /Length {} >>\nstream\n{data}\nendstream",
            data.len()
        );
        let p = render_type3_glyph(&img);
        assert!(has_ink_in_glyph_box(&p), "1-bit Type 3 stroke vanished at fractional placement");
        assert_eq!(px(&p, 2, 2), [255, 255, 255, 255], "far pixel stays white");
        assert_eq!(px(&p, 25, 5), [255, 255, 255, 255], "far pixel stays white");
    }

    /// An 8-bit `/DeviceGray` Type 3 glyph (`one_bit == false`) at the same fractional placement
    /// keeps nearest-neighbour (`Low`) sampling rather than being promoted to `Medium`.
    #[test]
    fn non_one_bit_type3_glyph_keeps_nearest_sampling_at_fractional_placement() {
        let data = "00FFFFFFFFFFFFFFFFFF>";
        let img = format!(
            "<< /Type /XObject /Subtype /Image /Width 10 /Height 1 /ColorSpace /DeviceGray \
             /BitsPerComponent 8 /Filter /ASCIIHexDecode /Length {} >>\nstream\n{data}\nendstream",
            data.len()
        );
        let p = render_type3_glyph(&img);
        assert!(!has_ink_in_glyph_box(&p), "non-1-bit Type 3 glyph should keep Low sampling");
    }
}

/// Craft patch (skipped images): an image the interpreter decodes but the renderer leaves out is
/// reported through the page's warning sink, wherever on the page it is drawn.
#[cfg(test)]
mod skipped_image_tests {
    use super::renderer::skipped_image_tests::with_kept_logs;
    use super::renderer::{CMYK_BANDS, REFUSED_IMAGE_BUFFER};
    use super::{InterpreterSettings, Pdf, Pixmap, RenderCache, RenderSettings, render};
    use hayro_interpret::InterpreterWarning;
    use std::sync::{Arc, Mutex};
    use vello_cpu::color::palette::css::WHITE;

    fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
        let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        out.extend_from_slice(data);
        out.extend_from_slice(b"\nendstream");
        out
    }

    const BLACK: u8 = 0;
    /// As a mask, this shows what it masks.
    const OPAQUE: u8 = 255;

    /// A one-row 8-bit `/DeviceGray` image with every sample `value`; `extra` adds dictionary
    /// entries.
    fn gray(width: usize, value: u8, extra: &str) -> Vec<u8> {
        let dict = format!(
            "/Type /XObject /Subtype /Image /Width {width} /Height 1 /ColorSpace /DeviceGray \
             /BitsPerComponent 8 {extra}"
        );
        stream(&dict, &vec![value; width])
    }

    /// An all-painted, one-row stencil mask.
    fn stencil(width: usize) -> Vec<u8> {
        let dict = format!(
            "/Type /XObject /Subtype /Image /Width {width} /Height 1 /ImageMask true /BitsPerComponent 1"
        );
        stream(&dict, &vec![0; width.div_ceil(8)])
    }

    /// Renders a 40 × 20 pt page that draws `content` with `resources`, on white. `objects` are
    /// numbered from 5. Also returns the warnings the render gave.
    fn render_page(content: &str, resources: &str, objects: Vec<Vec<u8>>) -> (Pixmap, Vec<InterpreterWarning>) {
        let mut objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 40 20] >>".to_vec(),
            format!("<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << {resources} >> >>").into_bytes(),
            stream("", content.as_bytes()),
        ];
        objs.extend(objects);

        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes(),
        );

        let pdf = Pdf::new(out).expect("the fixture parses");
        let warnings = Arc::new(Mutex::new(Vec::new()));
        let sink = warnings.clone();
        let settings = InterpreterSettings {
            warning_sink: Arc::new(move |warning| sink.lock().expect("warnings").push(warning)),
            ..InterpreterSettings::default()
        };
        let pixmap = render(
            pdf.pages().first().expect("the fixture has one page"),
            &RenderCache::new(),
            &settings,
            &RenderSettings { bg_color: WHITE, ..RenderSettings::default() },
        );
        let warnings = std::mem::take(&mut *warnings.lock().expect("warnings"));
        (pixmap, warnings)
    }

    /// More samples than the 65,535 a pixmap's side holds: drawn at one device pixel or more to
    /// the sample the image is skipped, shrunk it is drawn.
    const WIDE: usize = 1 << 16;

    /// The matrix that draws an image `width` pt wide over the page's lower left corner.
    fn placed(width: usize) -> String {
        format!("{width} 0 0 10 0 0 cm")
    }

    /// Renders the page `page` gives for an image drawn wide enough to be skipped, which must be
    /// reported, and for the same image shrunk to the page, which must not be.
    fn assert_only_the_skipped_image_is_reported(
        what: &str,
        page: impl Fn(&str) -> (Pixmap, Vec<InterpreterWarning>),
    ) {
        // Inside the shrunk image, and inside the part of the wide one the page shows.
        let painted = |pixmap: &Pixmap| {
            let p = pixmap.sample(15, 15);
            [p.r, p.g, p.b] != [255; 3]
        };
        // A little over one device pixel to the sample.
        let (pixmap, warnings) = page(&placed(WIDE + 64));
        assert!(!painted(&pixmap), "{what}: the wide image is skipped");
        assert!(!warnings.is_empty(), "{what}: the skipped image is reported");
        assert!(
            warnings.iter().all(|w| matches!(w, InterpreterWarning::ImageDecodeFailure)),
            "{what}: {warnings:?}"
        );
        let (pixmap, warnings) = page(&placed(30));
        assert!(painted(&pixmap), "{what}: the shrunk image is drawn");
        assert!(warnings.is_empty(), "{what}: the shrunk image is not reported, {warnings:?}");
    }

    #[test]
    fn a_skipped_image_is_reported() {
        assert_only_the_skipped_image_is_reported("raster", |cm| {
            render_page(&format!("{cm} /Im0 Do"), "/XObject << /Im0 5 0 R >>", vec![gray(WIDE, BLACK, "")])
        });
        // The renderer of the alpha mask is the one that skips.
        assert_only_the_skipped_image_is_reported("alpha mask", |cm| {
            let image = gray(1, BLACK, "/SMask 6 0 R");
            render_page(&format!("{cm} /Im0 Do"), "/XObject << /Im0 5 0 R >>", vec![image, gray(WIDE, OPAQUE, "")])
        });
    }

    #[test]
    fn a_skipped_stencil_is_reported() {
        assert_only_the_skipped_image_is_reported("stencil", |cm| {
            render_page(&format!("1 0 0 rg {cm} /Im0 Do"), "/XObject << /Im0 5 0 R >>", vec![stencil(WIDE)])
        });
        assert_only_the_skipped_image_is_reported("patterned stencil", |cm| {
            let cell = stream(
                "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 4 4] /XStep 4 /YStep 4 \
                 /Resources << >>",
                b"1 0 0 rg 0 0 4 4 re f",
            );
            render_page(
                &format!("/Pattern cs /P0 scn {cm} /Im0 Do"),
                "/XObject << /Im0 5 0 R >> /Pattern << /P0 6 0 R >>",
                vec![stencil(WIDE), cell],
            )
        });
    }

    /// Soft masks, pattern cells and Type 3 glyphs are drawn by renderers or rules of their own.
    #[test]
    fn an_image_skipped_in_nested_content_is_reported() {
        for space in ["DeviceGray", "DeviceCMYK"] {
            assert_only_the_skipped_image_is_reported(&format!("{space} soft mask"), |cm| {
                let group = stream(
                    &format!(
                        "/Type /XObject /Subtype /Form /BBox [0 0 40 20] /Group << /S /Transparency /CS /{space} >> \
                         /Resources << /XObject << /Im0 5 0 R >> >>"
                    ),
                    format!("{cm} /Im0 Do").as_bytes(),
                );
                render_page(
                    "/GS0 gs 0 0 40 20 re f",
                    "/ExtGState << /GS0 << /SMask << /S /Luminosity /G 6 0 R >> >> >>",
                    vec![gray(WIDE, OPAQUE, ""), group],
                )
            });
        }
        // The mask of a transparency group is drawn when the group is pushed.
        assert_only_the_skipped_image_is_reported("masked group", |cm| {
            let form = |content: &str| {
                stream(
                    "/Type /XObject /Subtype /Form /BBox [0 0 40 20] /Group << /S /Transparency /CS /DeviceGray >> \
                     /Resources << /XObject << /Im0 5 0 R >> >>",
                    content.as_bytes(),
                )
            };
            render_page(
                "/GS0 gs /Fm0 Do",
                "/ExtGState << /GS0 << /SMask << /S /Luminosity /G 6 0 R >> >> >> /XObject << /Fm0 7 0 R >>",
                vec![gray(WIDE, OPAQUE, ""), form(&format!("{cm} /Im0 Do")), form("0 0 40 20 re f")],
            )
        });
        assert_only_the_skipped_image_is_reported("tiling cell", |cm| {
            let cell = stream(
                "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 \
                 /Resources << /XObject << /Im0 5 0 R >> >>",
                format!("{cm} /Im0 Do").as_bytes(),
            );
            render_page(
                "/Pattern cs /P0 scn 0 0 40 20 re f",
                "/Pattern << /P0 6 0 R >>",
                vec![gray(WIDE, BLACK, ""), cell],
            )
        });
        assert_only_the_skipped_image_is_reported("Type 3 glyph", |cm| {
            let font = b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 40 20] /FontMatrix [1 0 0 1 0 0] \
                /FirstChar 65 /LastChar 65 /Widths [40] /Encoding << /Differences [65 /a] >> \
                /CharProcs << /a 7 0 R >> /Resources << /XObject << /Im0 5 0 R >> >> >>";
            // Fits a pixmap by itself, but not with the frame a glyph's image gets.
            let image = gray(usize::from(u16::MAX) - 2, BLACK, "");
            let glyph = stream("", format!("40 0 d0 {cm} /Im0 Do").as_bytes());
            render_page("BT /F0 1 Tf (A) Tj ET", "/Font << /F0 6 0 R >>", vec![image, font.to_vec(), glyph])
        });
    }

    /// Nothing of an image off the canvas, or collapsed to a line across it, is missing from the
    /// render.
    #[test]
    fn a_wide_image_that_covers_nothing_is_not_reported() {
        let off_canvas = format!("1 0 0 1 0 100 cm {}", placed(WIDE + 64));
        let line = format!("{} 0 10 0 0 5 cm", WIDE + 64);
        for cm in [off_canvas, line] {
            let content = format!("{cm} /Im0 Do");
            let (_, warnings) = render_page(&content, "/XObject << /Im0 5 0 R >>", vec![gray(WIDE, BLACK, "")]);
            assert!(warnings.is_empty(), "{cm}: {warnings:?}");
        }
        // A slanted line across the page. Dividing its matrix by three rows rounds, which leaves
        // the axes not quite parallel.
        let dict = format!(
            "/Type /XObject /Subtype /Image /Width {WIDE} /Height 3 /ColorSpace /DeviceGray /BitsPerComponent 8"
        );
        let image = stream(&dict, &vec![BLACK; WIDE * 3]);
        let content = "655360 458752 1310720 917504 0 0 cm /Im0 Do";
        let (_, warnings) = render_page(content, "/XObject << /Im0 5 0 R >>", vec![image]);
        assert!(warnings.is_empty(), "slanted line: {warnings:?}");
    }

    const RED: [u8; 3] = [255, 0, 0];

    /// Renders a red rectangle with `element` drawn half opaque over it, both in a group with the
    /// attributes `knockout` that covers the white page. `element` can draw `image` as `/Im0` and a
    /// group with the attributes `nested` and the content `images` as `/Fm1`. `more` are the objects
    /// from 8, the font `/F0` first and the form `/Fm2` second. `/GS1` sets the blend mode Multiply.
    fn render_knockout(
        image: Vec<u8>,
        (nested, images): (&str, &str),
        (knockout, element): (&str, &str),
        more: Vec<Vec<u8>>,
    ) -> (Pixmap, Vec<InterpreterWarning>) {
        let group = |attributes: &str, content: &str| {
            stream(
                &format!(
                    "/Type /XObject /Subtype /Form /BBox [0 0 40 20] /Group << /S /Transparency {attributes} >> \
                     /Resources << /XObject << /Im0 5 0 R /Fm1 6 0 R /Fm2 9 0 R >> \
                     /ExtGState << /GS0 << /ca 0.5 >> /GS1 << /BM /Multiply >> >> \
                     /Font << /F0 8 0 R >> >>"
                ),
                content.as_bytes(),
            )
        };
        let mut objects = vec![
            image,
            group(nested, images),
            group(knockout, &format!("1 0 0 rg 0 0 40 20 re f /GS0 gs {element}")),
        ];
        objects.extend(more);
        render_page("/Fm0 Do", "/XObject << /Fm0 7 0 R >>", objects)
    }

    fn color(pixmap: &Pixmap, x: u16, y: u16) -> [u8; 3] {
        let p = pixmap.sample(x, y);
        [p.r, p.g, p.b]
    }

    /// Gray where the image replaces the red, red where it is skipped. The image is an element of
    /// the knockout group, or is in a group that is one.
    #[test]
    fn an_image_skipped_in_a_knockout_group_keeps_what_is_under_it() {
        let render = |knockout: &str, element: &str, images: &str| {
            let (pixmap, warnings) =
                render_knockout(gray(WIDE, BLACK, ""), ("/I true", images), (knockout, element), vec![]);
            ([color(&pixmap, 15, 15), color(&pixmap, 35, 15)], warnings)
        };
        let image = |width: usize| format!("q {} /Im0 Do Q ", placed(width));
        let (skipped, drawn) = (image(WIDE + 64), image(30));
        for knockout in ["/K true /I true", "/K true"] {
            for nested in [false, true] {
                let page = |images: &str| render(knockout, if nested { "/Fm1 Do" } else { images }, images);
                let what = format!("{knockout}, nested: {nested}");

                let ([color, _], warnings) = page(&skipped);
                assert_eq!(color, RED, "{what}: a skipped image clears nothing");
                assert!(!warnings.is_empty(), "{what}: the skipped image is reported");

                let ([replaced, _], warnings) = page(&drawn);
                assert!(replaced[0] == replaced[1] && replaced[1] == replaced[2], "{what}: {replaced:?}");
                assert!(replaced[0] > 0 && replaced[0] < 255, "{what}: {replaced:?}");
                assert!(warnings.is_empty(), "{what}: {warnings:?}");

                // Neither image is taken for the other.
                let ([color, skipped_color], _) = page(&format!("{skipped}{drawn}"));
                assert_eq!(color, replaced, "{what}: an image drawn after a skipped one");
                assert_eq!(skipped_color, RED, "{what}: red outside the image drawn second");
                let ([color, skipped_color], _) = page(&format!("{drawn}{skipped}"));
                assert_eq!(color, replaced, "{what}: an image skipped after a drawn one");
                assert_eq!(skipped_color, RED, "{what}: red outside the image drawn first");
            }
        }
    }

    /// An image of a nested group whose buffer is refused replaces nothing.
    #[test]
    fn an_image_out_of_memory_in_a_knockout_group_keeps_what_is_under_it() {
        let image = format!("q {} /Im0 Do Q ", placed(30));
        let twice = image.repeat(2);
        let page = |refused: Option<usize>, nested: &str, images: &str, element: &str| {
            REFUSED_IMAGE_BUFFER.set(refused);
            let knockout = ("/K true /I true", element);
            let (pixmap, warnings) = render_knockout(gray(1, BLACK, ""), (nested, images), knockout, vec![]);
            assert_eq!(REFUSED_IMAGE_BUFFER.replace(None), None, "{element}: a buffer was refused");
            (color(&pixmap, 15, 15), warnings.len())
        };
        let (replaced, warnings) = page(None, "/I true", &image, "/Fm1 Do");
        assert_ne!(replaced, RED);
        assert_eq!(warnings, 0);
        for (what, refused, nested, images, element, expected) in [
            ("an element", 0, "/I true", "", image.as_str(), RED),
            ("in a group", 0, "/I true", image.as_str(), "/Fm1 Do", RED),
            ("in a nested knockout group", 0, "/K true /I true", image.as_str(), "/Fm1 Do", RED),
            // The other image replaced the red.
            ("the first of two in one place", 0, "/I true", twice.as_str(), "/Fm1 Do", replaced),
            ("the second of two in one place", 1, "/I true", twice.as_str(), "/Fm1 Do", replaced),
            ("in the first of two groups", 0, "/I true", image.as_str(), "/Fm1 Do /Fm1 Do", replaced),
        ] {
            assert_eq!(page(Some(refused), nested, images, element), (expected, 1), "{what}");
        }
    }

    /// Draws one image twice in one place, first in the left half of the page and then in the right
    /// one. The half whose buffer is refused stays red, and only that half.
    #[test]
    fn an_image_out_of_memory_under_one_clip_is_drawn_under_the_other() {
        let halves = |state: &str| {
            let place = placed(40);
            format!(
                "q 0 0 20 20 re W n {state} {place} /Im0 Do Q q 20 0 20 20 re W n {place} /Im0 Do Q"
            )
        };
        let form = |content: &str| {
            stream(
                "/Type /XObject /Subtype /Form /BBox [0 0 40 20] /Group << /S /Transparency /K true >> \
                 /Resources << /XObject << /Im0 5 0 R >> /ExtGState << /GS1 << /BM /Multiply >> >> >>",
                content.as_bytes(),
            )
        };
        let nested_in = ("/K true /I true", "/Fm1 Do".to_owned());
        for (what, nested, images, (attributes, element)) in [
            ("a group", "/I true", halves(""), nested_in.clone()),
            ("a nested knockout group", "/K true /I true", halves(""), nested_in.clone()),
            // The two images have different blend modes.
            ("a knockout group in the group", "/I true", "/Fm2 Do".to_owned(), nested_in),
            ("a knockout group over the page", "/I true", String::new(), ("/K true", halves("/GS1 gs"))),
        ] {
            for refused in [None, Some(0), Some(1)] {
                REFUSED_IMAGE_BUFFER.set(refused);
                let more = vec![b"null".to_vec(), form(&halves("/GS1 gs"))];
                let knockout = (attributes, element.as_str());
                let (pixmap, warnings) = render_knockout(gray(1, BLACK, ""), (nested, &images), knockout, more);
                assert_eq!(REFUSED_IMAGE_BUFFER.replace(None), None, "{what}, {refused:?}");
                assert_eq!(warnings.len(), usize::from(refused.is_some()), "{what}, {refused:?}");
                for (half, x) in [5, 35].into_iter().enumerate() {
                    let color = color(&pixmap, x, 15);
                    if refused == Some(half) {
                        assert_eq!(color, RED, "{what}, {refused:?}: column {x}");
                    } else {
                        assert!(color[0] == color[1] && color[1] == color[2], "{what}, {refused:?}: {color:?}");
                        assert!(color[0] > 0 && color[0] < 255, "{what}, {refused:?}: {color:?}");
                    }
                }
            }
        }
    }

    /// One image is drawn twice in one place, in the left half by a form or a Type 3 glyph and in the
    /// right half by the group itself. The glyph after them spends the page's budget for nested
    /// content. The content of a group is interpreted once, so the budget still has room for the left
    /// drawing.
    #[test]
    fn a_knockout_group_draws_its_content_once_from_the_nesting_budget() {
        let place = placed(40);
        let form = |resources: &str, content: &str| {
            let dict = format!("/Type /XObject /Subtype /Form /BBox [0 0 40 20] /Resources << /XObject << {resources} >> >>");
            stream(&dict, content.as_bytes())
        };
        let font = b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 40 20] /FontMatrix [1 0 0 1 0 0] \
            /FirstChar 65 /LastChar 66 /Widths [40 40] /Encoding << /Differences [65 /a /b] >> \
            /CharProcs << /a 12 0 R /b 13 0 R >> /Resources << /XObject << /Im0 5 0 R /Fm3 10 0 R >> >> >>";
        let glyph = format!("40 0 d0 {place} /Im0 Do");
        // The renderer tells the interpreter to skip forms outside the clip, but not in a glyph.
        let spend = format!("40 0 d0 {}", "/Fm3 Do ".repeat(50));
        let page = |nested: &str, images: &str, (attributes, element): (&str, &str), refused: Option<usize>| {
            REFUSED_IMAGE_BUFFER.set(refused);
            let more = vec![
                font.to_vec(),
                form("/Im0 5 0 R", &format!("{place} /Im0 Do")),
                // Outside the clip the forms take from the budget and draw nothing.
                form("/Fm4 11 0 R", &format!("100 100 1 1 re W n {}", "/Fm4 Do ".repeat(999))),
                form("", ""),
                stream("", glyph.as_bytes()),
                stream("", spend.as_bytes()),
            ];
            let (pixmap, warnings) =
                render_knockout(gray(1, BLACK, ""), (nested, images), (attributes, element), more);
            assert_eq!(REFUSED_IMAGE_BUFFER.replace(None), None, "{element}, {refused:?}");
            assert_eq!(warnings.len(), usize::from(refused.is_some()), "{element}, {refused:?}");
            (color(&pixmap, 5, 15), color(&pixmap, 35, 15))
        };
        for left in ["/Fm2 Do", "BT /F0 1 Tf (A) Tj ET"] {
            let images = format!(
                "q 0 0 20 20 re W n {left} Q q 20 0 20 20 re W n {place} /Im0 Do Q BT /F0 1 Tf (B) Tj ET"
            );
            let multiplied = format!("/GS1 gs {images}");
            for (what, images, knockout) in [
                ("a knockout group over the page", "", ("/K true", multiplied.as_str())),
                ("a group in a knockout group", images.as_str(), ("/K true /I true", "/Fm1 Do")),
            ] {
                let (drawn, right) = page("/I true", images, knockout, None);
                assert_eq!(drawn, right, "{what}, {left}: drawn within the budget");
                assert!(right[0] == right[1] && right[1] == right[2], "{what}, {left}: {right:?}");
                assert!(right[0] > 0 && right[0] < 255, "{what}, {left}: {right:?}");
                assert_eq!(page("/I true", images, knockout, Some(0)), (RED, right), "{what}, {left}");
            }
        }
    }

    /// The image is decoded and scaled for one draw, so there is no second buffer to refuse.
    #[test]
    fn an_image_in_a_nested_group_is_prepared_once() {
        let image = format!("{} /Im0 Do", placed(30));
        let page = |nested: &str, refused: Option<usize>| {
            REFUSED_IMAGE_BUFFER.set(refused);
            let knockout = ("/K true /I true", "/Fm1 Do");
            let (pixmap, warnings) = render_knockout(gray(1, BLACK, ""), (nested, &image), knockout, vec![]);
            (color(&pixmap, 15, 15), warnings.len(), REFUSED_IMAGE_BUFFER.replace(None))
        };
        for nested in ["/I true", "/K true /I true"] {
            let (replaced, warnings, _) = page(nested, None);
            assert_ne!(replaced, RED, "{nested}");
            assert_eq!(warnings, 0, "{nested}");
            assert_eq!(page(nested, Some(1)), (replaced, 0, Some(0)), "{nested}: one buffer");
        }
    }

    /// An image with a blend mode in a knockout group that is not isolated is prepared once too, and
    /// one that is left out replaces nothing.
    #[test]
    fn an_image_with_a_blend_mode_in_a_knockout_group_is_prepared_once() {
        let image = format!("q {} /Im0 Do Q", placed(30));
        let page = |element: &str, refused: Option<usize>| {
            REFUSED_IMAGE_BUFFER.set(refused);
            let knockout = ("/K true", element);
            let (pixmap, warnings) = render_knockout(gray(1, BLACK, ""), ("/I true", &image), knockout, vec![]);
            (color(&pixmap, 15, 15), warnings.len(), REFUSED_IMAGE_BUFFER.replace(None))
        };
        for element in [format!("/GS1 gs {image}"), "/GS1 gs /Fm1 Do".to_owned()] {
            let (replaced, warnings, _) = page(&element, None);
            assert!(replaced[0] == replaced[1] && replaced[1] == replaced[2], "{element}: {replaced:?}");
            assert!(replaced[0] > 0 && replaced[0] < 255, "{element}: {replaced:?}");
            assert_eq!(warnings, 0, "{element}");
            assert_eq!(page(&element, Some(0)), (RED, 1, None), "{element}: left out");
            assert_eq!(page(&element, Some(1)), (replaced, 0, Some(0)), "{element}: one buffer");
        }
    }

    /// The image is stretched across so far that its resampled size is past the pixel limit, so it
    /// keeps its resolution. The nested knockout group draws it twice in one place, under two clips.
    #[test]
    fn a_kept_resolution_is_logged_once_for_an_image_in_one_place() {
        const HEIGHT: usize = 16_400;
        let dict = format!(
            "/Type /XObject /Subtype /Image /Width 1 /Height {HEIGHT} /ColorSpace /DeviceGray /BitsPerComponent 8"
        );
        let image = stream(&dict, &[BLACK; HEIGHT]);
        let place = "40000 0 0 8200 0 0 cm /Im0 Do";
        let form = stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 40 20] /Group << /S /Transparency /K true >> \
             /Resources << /XObject << /Im0 5 0 R >> /ExtGState << /GS1 << /BM /Multiply >> >> >>",
            format!("q 0 0 20 20 re W n /GS1 gs {place} Q q 20 0 20 20 re W n {place} Q").as_bytes(),
        );
        for (what, images) in [("a group", place), ("a knockout group in the group", "/Fm2 Do")] {
            let ((pixmap, warnings), logs) = with_kept_logs(|| {
                let more = vec![b"null".to_vec(), form.clone()];
                render_knockout(image.clone(), ("/I true", images), ("/K true /I true", "/Fm1 Do"), more)
            });
            assert!(warnings.is_empty(), "{what}: {warnings:?}");
            assert_ne!(color(&pixmap, 15, 15), RED, "{what}");
            assert_eq!(logs, 1, "{what}");
        }
    }

    /// Shrunk, the image is snapped to whole device pixels; enlarged, it paints every pixel it
    /// touches.
    #[test]
    fn an_image_in_a_knockout_group_clears_the_pixels_it_paints() {
        let dict =
            "/Type /XObject /Subtype /Image /Width 10 /Height 20 /ColorSpace /DeviceGray /BitsPerComponent 8";
        let large = stream(dict, &[BLACK; 10 * 20]);
        let placed = "q 5 0 0 10 10.4 0 cm /Im0 Do Q";
        for (what, image, painted) in [("shrunk", large, 10..15), ("enlarged", gray(1, BLACK, ""), 10..16)] {
            for element in [placed, "/Fm1 Do"] {
                let knockout = ("/K true /I true", element);
                let (pixmap, warnings) = render_knockout(image.clone(), ("/I true", placed), knockout, vec![]);
                assert!(warnings.is_empty(), "{what}, {element}: {warnings:?}");
                let replaced = color(&pixmap, 12, 15);
                assert!(replaced[0] == replaced[1] && replaced[1] == replaced[2], "{what}, {element}: {replaced:?}");
                for x in 0..40 {
                    let expected = if painted.contains(&x) { replaced } else { RED };
                    assert_eq!(color(&pixmap, x, 15), expected, "{what}, {element}: column {x}");
                }
            }
        }
    }

    /// The transparent frame of a glyph's image is two samples wide, here 20 device pixels.
    #[test]
    fn the_frame_of_a_glyph_image_clears_nothing() {
        let font = b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 40 20] /FontMatrix [1 0 0 1 0 0] \
            /FirstChar 65 /LastChar 65 /Widths [40] /Encoding << /Differences [65 /a] >> \
            /CharProcs << /a 9 0 R >> /Resources << /XObject << /Im0 5 0 R >> >> >>";
        let glyph = stream("", b"40 0 d0 10 0 0 10 10 0 cm /Im0 Do");
        let knockout = ("/K true /I true", "BT /F0 1 Tf (A) Tj ET");
        let (pixmap, warnings) =
            render_knockout(gray(1, BLACK, ""), ("/I true", ""), knockout, vec![font.to_vec(), glyph]);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_ne!(color(&pixmap, 15, 15), RED, "the image");
        for x in [5, 25, 35] {
            assert_eq!(color(&pixmap, x, 15), RED, "column {x}");
        }
    }

    /// A stencil's ink has its fill color, as a path painted with the same color has.
    #[test]
    fn a_stencil_is_drawn_in_its_fill_color() {
        let content = format!("1 0.5 0 rg q {} /Im0 Do Q 0 10 30 10 re f", placed(30));
        let (pixmap, _) = render_page(&content, "/XObject << /Im0 5 0 R >>", vec![stencil(8)]);
        let (path, ink) = (pixmap.sample(15, 5), pixmap.sample(15, 15));
        assert_eq!([ink.r, ink.g, ink.b, ink.a], [path.r, path.g, path.b, path.a]);
        assert!(ink.r > ink.g && ink.g > ink.b, "{ink:?}");
    }

    /// Craft patch (knockout groups): in a knockout group the cell of a tiling pattern is drawn once for
    /// its color and once for its shape, however often it is painted, and once outside such a group.
    #[test]
    fn a_tiling_cell_is_drawn_once_more_for_its_shape() {
        let cells = |outer: &str, cell: &str| {
            let pattern = stream(
                "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 \
                 /Resources << /ExtGState << /GS0 << /ca 0.5 >> >> >>",
                cell.as_bytes(),
            );
            let group = stream(
                &format!(
                    "/Type /XObject /Subtype /Form /BBox [0 0 40 20] /Group << /S /Transparency {outer} >> \
                     /Resources << /Pattern << /P0 5 0 R >> >>"
                ),
                format!("/Pattern cs /P0 scn {}", "0 0 40 20 re f ".repeat(5)).as_bytes(),
            );
            let before = super::offscreen_draws().tiling_cells;
            render_page("/Fm0 Do", "/XObject << /Fm0 6 0 R >>", vec![pattern, group]);
            super::offscreen_draws().tiling_cells - before
        };
        for cell in ["0 0 1 rg 0 0 5 10 re f", "/GS0 gs 0 0 1 rg 0 0 5 10 re f"] {
            assert_eq!(cells("/I true", cell), 1, "{cell}");
            assert_eq!(cells("/K true /I true", cell), 2, "{cell}");
        }
    }

    /// Craft patch (knockout groups): the shape of a DeviceCMYK group takes a third pass in each band,
    /// so its bands are smaller, and none holds more than a band of a group without a shape.
    #[test]
    fn the_shape_of_a_cmyk_group_stays_within_the_memory_of_a_band() {
        // Six rows of the page.
        const BAND: usize = 240;
        let bands = |outer: &str| {
            super::set_cmyk_band_pixels(Some(BAND as u64));
            CMYK_BANDS.take();
            let before = super::offscreen_draws().pixels;
            let nested = ("/I true /CS /DeviceCMYK", "1 0 0 0 k 0 0 40 20 re f");
            render_knockout(gray(1, BLACK, ""), nested, (outer, "/Fm1 Do"), vec![]);
            super::set_cmyk_band_pixels(None);
            (CMYK_BANDS.take(), super::offscreen_draws().pixels - before)
        };
        // Two passes and the result at 4 bytes a pixel, the tints at 4 and their RGB at 3.
        let whole = 19 * BAND;
        let (plain, plain_pixels) = bands("/I true");
        assert_eq!(plain, [whole, whole, whole, whole / 3]);
        // The third pass adds 4 bytes, in bands of four rows.
        let (shaped, shaped_pixels) = bands("/K true /I true");
        assert_eq!(shaped, [23 * (BAND / 3 * 2); 5]);
        assert!(shaped[0] <= whole, "{} bytes, not more than {whole}", shaped[0]);
        // Over the whole group: the third pass, and the shape beside the finished group.
        assert_eq!(shaped_pixels - plain_pixels, 2 * 40 * 20);
    }
}

/// PdfCraft patch (#7097): equivalent automatic and explicit viewport dimensions share the
/// same snapping extent on a fractional-sized page.
#[cfg(test)]
mod hairline_viewport_tests {
    use super::{InterpreterSettings, Pdf, RenderCache, RenderSettings, render};
    use vello_cpu::color::palette::css::WHITE;

    fn fractional_page_hairline_pdf() -> Vec<u8> {
        page_hairline_pdf("130.25", "130")
    }

    fn page_hairline_pdf(page_width: &str, line_x: &str) -> Vec<u8> {
        page_pdf(page_width, &format!("0 w 0 0 0 RG {line_x} 5 m {line_x} 35 l S"), "", &[])
    }

    /// A one-page PDF, 40 pt high, that draws `body` with `resources`. The `streams`, each the
    /// entries of its dictionary and its content, are objects 5 and up.
    fn page_pdf(page_width: &str, body: &str, resources: &str, streams: &[(&str, &str)]) -> Vec<u8> {
        let stream = |entries: &str, content: &str| {
            format!("<< {entries} /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes()
        };
        let mut objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_width} 40] /Contents 4 0 R \
                 /Resources << {resources} >> >>"
            )
            .into_bytes(),
            stream("", body),
        ];
        objs.extend(streams.iter().map(|(entries, content)| stream(entries, content)));
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::with_capacity(objs.len());
        for (i, obj) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(obj);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
        out
    }

    #[test]
    fn hairline_snapping_matches_for_equivalent_auto_and_explicit_viewports() {
        let pdf = Pdf::new(fractional_page_hairline_pdf()).unwrap();
        let page = pdf.pages().get(0).expect("the fixture has one page");
        let cache = RenderCache::new();
        let interpreter = InterpreterSettings::default();
        let auto = render(page, &cache, &interpreter, &RenderSettings { bg_color: WHITE, ..RenderSettings::default() });
        let explicit = render(
            page,
            &cache,
            &interpreter,
            &RenderSettings { width: Some(130), height: Some(40), bg_color: WHITE, ..RenderSettings::default() },
        );
        assert_eq!(auto.data_as_u8_slice(), explicit.data_as_u8_slice());
        let px = explicit.sample(129, 20);
        assert_ne!([px.r, px.g, px.b, px.a], [255, 255, 255, 255]);
    }

    #[test]
    fn a_tile_narrower_than_the_page_inks_the_page_edge_hairline_like_the_full_render() {
        let pdf = Pdf::new(fractional_page_hairline_pdf()).unwrap();
        let page = pdf.pages().get(0).expect("the fixture has one page");
        let cache = RenderCache::new();
        let interpreter = InterpreterSettings::default();
        let full = render(page, &cache, &interpreter, &RenderSettings { bg_color: WHITE, ..RenderSettings::default() });
        let tile = render(
            page,
            &cache,
            &interpreter,
            &RenderSettings {
                width: Some(80),
                height: Some(40),
                x_offset: 50.0,
                bg_color: WHITE,
                ..RenderSettings::default()
            },
        );
        for y in 0..40 {
            for x in 0..80 {
                let (a, b) = (full.sample(x + 50, y), tile.sample(x, y));
                assert_eq!([a.r, a.g, a.b, a.a], [b.r, b.g, b.b, b.a], "tile pixel ({x}, {y})");
            }
        }
        let px = tile.sample(79, 20);
        assert_ne!([px.r, px.g, px.b, px.a], [255, 255, 255, 255]);
    }

    #[test]
    fn a_page_just_short_of_a_whole_pixel_keeps_its_edge_hairline_on_the_canvas() {
        // 130.995 px wide: the canvas is 130 px, and a hairline whose centre lies in the last
        // partial pixel must not snap onto a column past the canvas.
        let pdf = Pdf::new(page_hairline_pdf("130.995", "130.2")).unwrap();
        let page = pdf.pages().get(0).expect("the fixture has one page");
        let cache = RenderCache::new();
        let interpreter = InterpreterSettings::default();
        let full = render(page, &cache, &interpreter, &RenderSettings { bg_color: WHITE, ..RenderSettings::default() });
        assert_eq!(full.width(), 130);
        let px = full.sample(129, 20);
        assert_ne!([px.r, px.g, px.b, px.a], [255, 255, 255, 255]);
    }

    /// The grey level of the pixels of row 20 of the page `pdf` draws on white.
    fn middle_row(pdf: Vec<u8>) -> Vec<u8> {
        let pdf = Pdf::new(pdf).unwrap();
        let page = pdf.pages().get(0).expect("the fixture has one page");
        let settings = RenderSettings { bg_color: WHITE, ..RenderSettings::default() };
        let pixmap = render(page, &RenderCache::new(), &InterpreterSettings::default(), &settings);
        (0..pixmap.width()).map(|x| pixmap.sample(x, 20).r).collect()
    }

    /// A hairline on the edge of a clip snaps onto the clip's own edge pixel: the pixel past it is
    /// clipped away, and the line vanished. Once the clip is gone, the same line snaps as usual.
    #[test]
    fn a_hairline_on_a_clip_edge_stays_visible() {
        let line = "0.1 w 10 0 m 10 40 l S";
        let row = middle_row(page_pdf("40", &format!("q 0 0 10 40 re W n {line} Q"), "", &[]));
        assert_eq!((row[8], row[9], row[10]), (255, 0, 255), "{row:?}");
        let row = middle_row(page_pdf("40", &format!("q 10 0 20 40 re W n {line} Q"), "", &[]));
        assert_eq!((row[9], row[10], row[11]), (255, 0, 255), "{row:?}");
        let row = middle_row(page_pdf("40", &format!("q 0 0 10 40 re W n Q {line}"), "", &[]));
        assert_eq!((row[9], row[10], row[11]), (255, 0, 255), "{row:?}");
        // The inner of two clips that overlap ends at x = 10 as well.
        let nested = format!("q 0 0 10 40 re W n 5 0 20 40 re W n {line} Q");
        let row = middle_row(page_pdf("40", &nested, "", &[]));
        assert_eq!((row[8], row[9], row[10]), (255, 0, 255), "{row:?}");
    }

    /// Snapping never costs a hairline much of the ink that a clip leaves it, wherever the clip's
    /// edges and the line fall within their pixels.
    #[test]
    fn a_hairline_near_a_fractional_clip_edge_keeps_its_ink() {
        for (x0, x1) in [(0.0, 10.05), (0.0, 9.7), (9.95, 30.0), (10.3, 30.0), (9.6, 10.0), (9.6, 10.02), (9.9, 10.4)] {
            for step in 0..=20 {
                let x = 9.0 + f64::from(step) * 0.1;
                // The ink of the one-pixel line as given: a pixel's share of the line times its
                // share of the clip, which is how the rasterizer applies an anti-aliased clip.
                let share = |pixel: f64, from: f64, to: f64| ((pixel + 1.0).min(to) - pixel.max(from)).max(0.0);
                let given: f64 =
                    (0..40).map(f64::from).map(|p| share(p, x - 0.5, x + 0.5) * share(p, x0, x1)).sum();
                // That smears a clip over its edge pixel; no more than this is truly inside it.
                let given = given.min(((x + 0.5).min(x1) - (x - 0.5).max(x0)).max(0.0));
                let body = format!("{x0} 0 {} 40 re W n 0.1 w {x} 0 m {x} 40 l S", x1 - x0);
                let row = middle_row(page_pdf("40", &body, "", &[]));
                let ink: f64 = row.iter().map(|v| f64::from(255 - v) / 255.0).sum();
                assert!(ink > given - 0.05, "clip {x0}..{x1}, line at {x}: ink {ink} of {given}: {row:?}");
            }
        }
    }

    /// An isolated group that blends in `DeviceCMYK` is drawn on a canvas of its own, which ends
    /// at the clip the group is painted through.
    #[test]
    fn a_hairline_in_a_cmyk_group_on_the_clip_edge_around_it_stays_visible() {
        let row = middle_row(page_pdf(
            "40",
            "0 0 10 40 re W n /F0 Do",
            "/XObject << /F0 5 0 R >>",
            &[(
                "/Type /XObject /Subtype /Form /BBox [0 0 40 40] \
                 /Group << /S /Transparency /I true /CS /DeviceCMYK >>",
                "0 0 0 1 K 0.1 w 10 0 m 10 40 l S",
            )],
        ));
        assert!(row[9] < 128, "{row:?}");
    }

    /// A soft mask set inside a tiling-pattern cell is drawn on the cell's canvas, so its hairlines
    /// keep to the cell's edges: a mask line on the cell's right edge snaps onto the cell's last
    /// column instead of the next one, off the cell, where it vanished.
    #[test]
    fn a_soft_mask_hairline_on_a_pattern_cells_edge_stays_visible() {
        // 10 pt cells filled black through a luminosity mask that is black (hides) except for a
        // white 0.1 pt line down the cell's right edge.
        let row = middle_row(page_pdf(
            "40",
            "/Pattern cs /P0 scn 0 0 40 40 re f",
            "/Pattern << /P0 5 0 R >>",
            &[
                (
                    "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] \
                     /XStep 10 /YStep 10 \
                     /Resources << /ExtGState << /G0 << /SMask << /S /Luminosity /G 6 0 R >> >> >> >>",
                    "/G0 gs 0 0 0 rg 0 0 10 10 re f",
                ),
                (
                    "/Type /XObject /Subtype /Form /BBox [0 0 10 10] \
                     /Group << /S /Transparency /CS /DeviceGray >>",
                    "1 G 0.1 w 10 0 m 10 10 l S",
                ),
            ],
        ));
        assert!(row.iter().any(|v| *v < 128), "the mask's edge hairline is drawn: {row:?}");
    }

    /// A soft mask's group: a form that covers the page and blends in gray.
    const MASK_GROUP: &str =
        "/Type /XObject /Subtype /Form /BBox [0 0 40 40] /Group << /S /Transparency /CS /DeviceGray >>";

    /// A hairline in a soft mask keeps to the clip the mask is set in: masks of either kind, in gray
    /// and in `DeviceCMYK`, with the line on the clip's right or left edge.
    #[test]
    fn a_soft_mask_hairline_on_the_edge_of_the_clip_around_it_stays_visible() {
        let cmyk_group = MASK_GROUP.replace("DeviceGray", "DeviceCMYK");
        for (kind, group, white) in
            [("Luminosity", MASK_GROUP, "1 G"), ("Alpha", MASK_GROUP, "1 G"), ("Luminosity", &cmyk_group, "0 0 0 0 K")]
        {
            let resources = format!("/ExtGState << /G0 << /SMask << /S /{kind} /G 5 0 R >> >> >>");
            let mask = format!("{white} 0.1 w 10 0 m 10 40 l S");
            for (clip, column) in [("0 0 10 40", 9), ("10 0 20 40", 10)] {
                let body = format!("{clip} re W n /G0 gs 0 0 40 40 re f");
                let row = middle_row(page_pdf("40", &body, &resources, &[(group, &mask)]));
                assert!(row[column] < 128, "{kind} {white}, clip {clip}: {row:?}");
            }
        }
    }

    /// The clip around a mask is also the `/BBox` of the form that sets it, and the clip around the
    /// isolated `DeviceCMYK` group that sets it, whose canvas ends there.
    #[test]
    fn a_soft_mask_hairline_on_the_edge_of_the_form_or_cmyk_group_around_it_stays_visible() {
        let resources = "/Resources << /ExtGState << /G0 << /SMask << /S /Luminosity /G 6 0 R >> >> >> >>";
        let mask = (MASK_GROUP, "1 G 0.1 w 10 0 m 10 40 l S");
        let form = format!("/Type /XObject /Subtype /Form /BBox [0 0 10 40] {resources}");
        let group = format!(
            "/Type /XObject /Subtype /Form /BBox [0 0 40 40] {resources} \
             /Group << /S /Transparency /I true /CS /DeviceCMYK >>"
        );
        for (body, form) in [("/F0 Do", form), ("0 0 10 40 re W n /F0 Do", group)] {
            let streams = [(form.as_str(), "/G0 gs 0 0 0 1 k 0 0 40 40 re f"), mask];
            let row = middle_row(page_pdf("40", body, "/XObject << /F0 5 0 R >>", &streams));
            assert!(row[9] < 140, "{body}: {row:?}");
        }
    }

    /// Tiles whose seam lies on the edge of the clip around a mask draw the mask's hairlines as the
    /// full render does, on either side of the seam.
    #[test]
    fn a_soft_mask_hairline_on_a_clip_edge_at_a_tile_seam_matches_the_full_render() {
        let resources = "/ExtGState << /G0 << /SMask << /S /Luminosity /G 5 0 R >> >> >>";
        for (clip, x) in [
            ("0 0 20 40", "20"),
            ("0 0 20 40", "20.3"),
            ("20 0 20 40", "20"),
            ("20 0 20 40", "19.7"),
            // No clip edge at the seam: the seam must not count as one.
            ("0 0 40 40", "20"),
        ] {
            let body = format!("{clip} re W n /G0 gs 0 0 40 40 re f");
            let mask = format!("1 G 0.1 w {x} 0 m {x} 40 l S");
            let (tiles, full) = seam_rows(page_pdf("40", &body, resources, &[(MASK_GROUP, &mask)]));
            assert!(full.iter().any(|v| *v < 255), "clip {clip}, line at {x}: {full:?}");
            assert_eq!(tiles, full, "clip {clip}, line at {x}");
        }
    }

    /// So does a hairline drawn through such a clip itself. It covers a whole tile, which is thus
    /// not clipped by it, but the line still has to keep to its edge.
    #[test]
    fn a_hairline_on_a_clip_edge_at_a_tile_seam_matches_the_full_render() {
        for (clip, x) in [("0 0 20 40", "20"), ("20 0 20 40", "19.7")] {
            let line = format!("0.1 w {x} 0 m {x} 40 l S");
            let (tiles, full) = seam_rows(page_pdf("40", &format!("{clip} re W n {line}"), "", &[]));
            assert!(full.iter().any(|v| *v < 255), "clip {clip}, line at {x}: {full:?}");
            assert_eq!(tiles, full, "clip {clip}, line at {x}");
            // The clip ends with its `Q`.
            let (tiles, full) = seam_rows(page_pdf("40", &format!("q {clip} re W n Q {line}"), "", &[]));
            assert_eq!(tiles, full, "after clip {clip}, line at {x}");
        }
    }

    /// Row 20 of the 40 px wide page `pdf` draws, from two tiles that meet at x = 20 and in full.
    fn seam_rows(pdf: Vec<u8>) -> (Vec<u8>, Vec<u8>) {
        let pdf = Pdf::new(pdf).unwrap();
        let page = pdf.pages().get(0).expect("the fixture has one page");
        let row = |x_offset: f32, width: u16| -> Vec<u8> {
            let settings = RenderSettings {
                width: Some(width),
                height: Some(40),
                x_offset,
                bg_color: WHITE,
                ..RenderSettings::default()
            };
            let pixmap = render(page, &RenderCache::new(), &InterpreterSettings::default(), &settings);
            (0..width).map(|x| pixmap.sample(x, 20).r).collect()
        };
        ([row(0.0, 20), row(20.0, 20)].concat(), row(0.0, 40))
    }

    /// The middle row of a page that shows one Type 3 glyph, which draws `content` with `resources`.
    fn type3_glyph_row(content: &str, resources: &str, forms: &[(&str, &str)]) -> Vec<u8> {
        let font = format!(
            "/Font << /T0 << /Type /Font /Subtype /Type3 /FontBBox [0 0 40 40] /FontMatrix [1 0 0 1 0 0] \
             /FirstChar 65 /LastChar 65 /Widths [40] /Encoding << /Type /Encoding /Differences [65 /a] >> \
             /CharProcs << /a 5 0 R >> /Resources << {resources} >> >> >>"
        );
        let content = format!("40 0 d0 {content}");
        let streams = [&[("", content.as_str())], forms].concat();
        middle_row(page_pdf("40", "BT /T0 1 Tf (A) Tj ET", &font, &streams))
    }

    /// A thin stroke of a Type 3 glyph stays where the glyph put it, across the pixel edge at
    /// x = 10, also in a group the glyph draws that blends in `DeviceCMYK`.
    #[test]
    fn a_thin_stroke_in_a_cmyk_group_of_a_type3_glyph_is_not_snapped() {
        let group = "/Type /XObject /Subtype /Form /BBox [0 0 40 40] \
                     /Group << /S /Transparency /I true /CS /DeviceCMYK >>";
        let row = type3_glyph_row("/F0 Do", "/XObject << /F0 6 0 R >>", &[(group, "0 0 0 1 K 0.5 w 10 0 m 10 40 l S")]);
        assert!(row[9] < 255 && row[9].abs_diff(row[10]) <= 2, "{row:?}");
    }

    /// Nor is one in a soft mask the glyph sets, or in a mask that mask sets.
    #[test]
    fn a_thin_stroke_in_a_soft_mask_of_a_type3_glyph_is_not_snapped() {
        let resources = "/ExtGState << /G0 << /SMask << /S /Luminosity /G 6 0 R >> >> >>";
        let line = (MASK_GROUP, "1 G 0.5 w 10 0 m 10 40 l S");
        let row = type3_glyph_row("/G0 gs 0 0 40 40 re f", resources, &[line]);
        assert!(row[9] < 255 && row[9].abs_diff(row[10]) <= 2, "{row:?}");
        let outer = format!("{MASK_GROUP} /Resources << {} >>", resources.replace("6 0 R", "7 0 R"));
        let row = type3_glyph_row("/G0 gs 0 0 40 40 re f", resources, &[(&outer, "/G0 gs 1 g 0 0 40 40 re f"), line]);
        assert!(row[9] < 255 && row[9].abs_diff(row[10]) <= 2, "{row:?}");
    }

    /// A canvas rounded up from a fractional page (as PdfCraft sizes it) has a last column and row
    /// the page barely reaches: a hairline just inside the page's right or bottom edge must not
    /// move onto them, where the page's own clip leaves next to nothing of it.
    #[test]
    fn a_hairline_just_inside_a_fractional_page_edge_keeps_its_ink() {
        // At this scale the page is 40.05 px wide and high; the lines lie at 40.0 px.
        let scale = 40.05 / 40.0;
        let (x, y) = (40.0 / scale, 0.05 / scale);
        let body = format!("0.1 w {x} 0 m {x} 40 l S 0 {y} m 40 {y} l S");
        let pdf = Pdf::new(page_pdf("40", &body, "", &[])).unwrap();
        let page = pdf.pages().get(0).expect("the fixture has one page");
        let settings = RenderSettings {
            x_scale: scale as f32,
            y_scale: scale as f32,
            width: Some(41),
            height: Some(41),
            bg_color: WHITE,
            ..RenderSettings::default()
        };
        let pixmap = render(page, &RenderCache::new(), &InterpreterSettings::default(), &settings);
        let (right, bottom) = (pixmap.sample(39, 20).r, pixmap.sample(20, 39).r);
        assert!(right < 140 && bottom < 140, "right edge {right}, bottom edge {bottom}");
    }
}
