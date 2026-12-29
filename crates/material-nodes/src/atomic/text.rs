//! Original single-stroke font rendered as anti-aliased capsules

use crate::atomic::ATOMIC;
use crate::raster::{CapsuleRaster, CapsuleSegment, composite_text};
use crate::{CookContext, CookResult, NodeDefinition, node};

/// The font: each glyph is strokes separated by spaces, each stroke a polyline of `xy` digit pairs on a grid 4 wide where y = 0 is the cap height, 2 the x-height, 6 the baseline and 8 the descender
const GLYPHS: &[(char, &str)] = &[
    ('A', "062046 1333"),
    ('B', "06003041423303 3344453606"),
    ('C', "4130100105163645"),
    ('D', "06003041453606"),
    ('E', "40000646 0333"),
    ('F', "400006 0333"),
    ('G', "41301001051636454323"),
    ('H', "0006 4046 0343"),
    ('I', "1030 2026 1636"),
    ('J', "4045361605"),
    ('K', "0006 4004 1346"),
    ('L', "000646"),
    ('M', "0600234046"),
    ('N', "06004640"),
    ('O', "103041453616050110"),
    ('P', "06003041423303"),
    ('Q', "103041453616050110 2446"),
    ('R', "06003041423303 2346"),
    ('S', "413010010213334445361605"),
    ('T', "0040 2026"),
    ('U', "000516364540"),
    ('V', "002640"),
    ('W', "0016233640"),
    ('X', "0046 4006"),
    ('Y', "002340 2326"),
    ('Z', "00400646"),
    ('a', "4246 4332120305163645"),
    ('b', "0006 0312324345361605"),
    ('c', "4332120305163645"),
    ('d', "4046 4332120305163645"),
    ('e', "04444332120305163645"),
    ('f', "4130201116 0232"),
    ('g', "4247381807 4332120305163645"),
    ('h', "0006 0312324346"),
    ('i', "2226 20"),
    ('j', "3237281807 30"),
    ('k', "0006 3205 1436"),
    ('l', "10202536"),
    ('m', "0206 03122326 23324346"),
    ('n', "0206 0312324346"),
    ('o', "123243453616050312"),
    ('p', "0208 0312324345361605"),
    ('q', "4248 4332120305163645"),
    ('r', "0206 04223243"),
    ('s', "43321203143445361605"),
    ('t', "10152636 0232"),
    ('u', "0205163645 4246"),
    ('v', "022642"),
    ('w', "0216243642"),
    ('x', "0246 4206"),
    ('y', "0226 4218"),
    ('z', "02420646"),
    ('0', "103041453616050110 3115"),
    ('1', "112026 1636"),
    ('2', "01103041420646"),
    ('3', "01103041423313 334445361605"),
    ('4', "36300444"),
    ('5', "400003334445361605"),
    ('6', "30100105163645443303"),
    ('7', "004016"),
    ('8', "13020110304142331304051636454433"),
    ('9', "43130201103041453616"),
    ('.', "26"),
    (',', "2617"),
    ('!', "2024 26"),
    ('?', "0110304142332324 26"),
    (':', "22 26"),
    (';', "22 2617"),
    ('-', "1333"),
    ('+', "1333 2224"),
    ('=', "1232 1434"),
    ('*', "1135 3115 0333"),
    ('/', "4006"),
    ('\\', "0046"),
    ('(', "30212536"),
    (')', "10212516"),
    ('[', "30202636"),
    (']', "10202616"),
    ('<', "410345"),
    ('>', "014305"),
    ('\'', "2021"),
    ('"', "1011 3031"),
    ('_', "0747"),
    ('#', "1115 3135 0242 0444"),
    ('%', "4006 01 45"),
    (' ', ""),
];

/// A character's strokes; unknown characters show as `?`
fn glyph(c: char) -> &'static str {
    let find = |c: char| GLYPHS.iter().find(|(g, _)| *g == c).map(|(_, s)| *s);
    find(c).or_else(|| find('?')).unwrap_or("")
}

/// Each pair of digits is one point on the glyph grid.
fn strokes(glyph: &str) -> impl Iterator<Item = &[[u8; 2]]> {
    glyph.split_whitespace().map(|stroke| stroke.as_bytes().as_chunks::<2>().0)
}

/// Default font color; the device text pass draws only this color.
pub(super) const WHITE: [f32; 4] = [1.0; 4];

/// Longest text drawn (an allocation cap)
pub(super) const MAX_CHARS: usize = 10_000;

/// Explicit authoring choice for the built-in strokes, separate from an empty package font reference.
pub const BUILTIN_STROKE_FONT: &str = "materialcraft://font/stroke";

pub fn uses_builtin_font(node: &craft_material_document::Node) -> bool {
    node.def == "text" && matches!(node.params.get("fontdata"), Some(craft_material_document::Value::Text(name)) if name == BUILTIN_STROKE_FONT)
}

pub(super) fn definition() -> NodeDefinition {
    node("text", "Text", ATOMIC)
        .desc("Draws text with the selected package font or the MaterialCraft-only built-in stroke font. \\n starts a new line.")
        .atomic()
        .generator()
        .any_in("background", "Background")
        .boolean("color_mode", "Color output", false)
        .color("background", "Background color", [0.0, 0.0, 0.0, 1.0])
        .color("font_color", "Font color", WHITE)
        .text("text", "Text", "")
        .text("fontdata", "Font reference", "")
        .float("fontsize", "Font size", 0.25, 0.0, 1.0)
        .float2("position", "Position", [0.0; 2], -1.0, 1.0)
        .float4("matrix", "Transform matrix", [1.0, 0.0, 0.0, 1.0], -10.0, 10.0)
        .choice("alignment", "Alignment", &["Left", "Center", "Right"], 1)
        .any_out()
        .cook(text)
}

const MAX_DRAW_SCALE: f64 = 1e4;

// Bound the work of drawing strokes and curves that extend far past the canvas.
pub(super) fn check_draw_scale(inverse: &[f64], size: f64) -> Result<(), String> {
    let size = size.max(0.0);
    if inverse.iter().all(|value| (value * size).abs() <= MAX_DRAW_SCALE) {
        Ok(())
    } else {
        Err("the transform matrix is nearly singular: a line of text would be more than 10000 times the image size".into())
    }
}

/// The stored matrix maps output positions to the drawing. A stored half scale draws twice as large.
/// A zero determinant draws untransformed.
fn drawing_matrix(matrix: [f32; 4], size: f64) -> Result<[f64; 4], String> {
    let [a, b, c, d] = matrix.map(f64::from);
    let determinant = a * d - b * c;
    let inverse = if determinant == 0.0 { [1.0, 0.0, 0.0, 1.0] } else { [d / determinant, -b / determinant, -c / determinant, a / determinant] };
    check_draw_scale(&inverse, size)?;
    Ok(inverse)
}

/// The capsule segments of `text` in pixel space
fn layout(context: &CookContext, text: &str) -> Result<Vec<CapsuleSegment>, String> {
    let size = f64::from(context.f("fontsize").max(0.0));
    let unit = size * f64::from(context.h) / 8.0;
    let (advance, line_height) = (6.0, 10.0);
    let (alignment, position) = (context.i("alignment"), context.v2("position"));
    let matrix = drawing_matrix(context.v4("matrix"), size)?;
    if unit == 0.0 {
        // Every stroke would collapse to a dot at the anchor
        return Ok(Vec::new());
    }

    let (width_px, height_px) = (f64::from(context.w.max(1)), f64::from(context.h.max(1)));
    let anchor = [(0.5 + f64::from(position[0])) * width_px, (0.5 + f64::from(position[1])) * height_px];
    let lines = text.split('\n');

    // Center from the first cap height to the last baseline
    let top = -((lines.clone().count() - 1) as f32 * line_height + 6.0) * 0.5;
    let mut segments = Vec::new();
    for (line_index, line) in lines.enumerate() {
        let characters = line.chars().count() as f32;
        let width = if characters > 0.0 { (characters - 1.0) * advance + 4.0 } else { 0.0 };
        let x0 = match alignment {
            0 => 0.0,
            1 => -width * 0.5,
            _ => -width,
        };

        let y0 = top + line_index as f32 * line_height;
        for (character_index, character) in line.chars().enumerate() {
            let glyph_x = x0 + character_index as f32 * advance;
            for stroke in strokes(glyph(character)) {
                // Apply the column-major matrix in the canvas unit square
                let mut points = stroke.iter().map(|point| {
                    let [x, y] = point.map(|digit| f32::from(digit.saturating_sub(b'0')));
                    let u = f64::from(glyph_x + x) * unit / width_px;
                    let v = f64::from(y0 + y) * unit / height_px;

                    [
                        (anchor[0] + width_px * (u * matrix[0] + v * matrix[2])) as f32,
                        (anchor[1] + height_px * (u * matrix[1] + v * matrix[3])) as f32,
                    ]
                });
                let Some(mut start) = points.next() else { continue };

                // A one-point stroke is a dot
                if points.len() == 0 {
                    segments.push(CapsuleSegment { start, end: start, weight: 1.0 });
                }

                for end in points {
                    segments.push(CapsuleSegment { start, end, weight: 1.0 });
                    start = end;
                }
            }
        }
    }

    Ok(segments)
}

/// The first [`MAX_CHARS`] characters of the node's text. An escaped newline counts as the one character it becomes.
pub(super) fn drawn_text(context: &CookContext) -> String {
    let mut chars = context.text("text").chars().peekable();
    std::iter::from_fn(|| {
        let next = chars.next()?;
        Some(if next == '\\' && chars.next_if_eq(&'n').is_some() { '\n' } else { next })
    })
    .take(MAX_CHARS)
    .collect()
}

fn raster(context: &CookContext, max_bin: usize) -> Result<CapsuleRaster, String> {
    if context.text("fontdata") != BUILTIN_STROKE_FONT {
        return Err(format!("font resource `{}` is unavailable", context.text("fontdata")));
    }

    let text = drawn_text(context);

    // The built-in glyph grid is eight units high with a 0.7-unit pen
    const STROKE_WIDTH: f32 = 0.7;
    let radius = STROKE_WIDTH * context.f("fontsize").max(0.0) * context.h as f32 / 16.0;
    CapsuleRaster::try_new(layout(context, &text)?, radius, context.w, context.h, context.tiling_axes(), max_bin)
        .ok_or_else(|| "too many overlapping text strokes".into())
}

pub(super) fn gpu_geometry(context: &CookContext) -> Option<Vec<u32>> {
    // Bound the per-pixel shader loop
    raster(context, CapsuleRaster::MAX_GPU_BIN).ok()?.text_geometry()
}

fn text(context: &CookContext) -> CookResult {
    // SBS text with no resolved font contributes no coverage
    if context.text("fontdata").is_empty() {
        return Ok(vec![crate::raster::text_background(context)]);
    }

    let (width, height) = craft_texture::clamp_size(context.w, context.h);
    let raster = raster(context, usize::MAX)?.with_crowded_bins(width, height);
    Ok(vec![composite_text(context, |x, y| raster.coverage(x, y))])
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::{find, resolve_params};

    /// Guards the matrix's direction: a stored half scale draws the text larger, as the package font and files read it.
    #[test]
    fn a_stored_half_scale_draws_the_text_larger() {
        let definition = find("text").unwrap();
        let vars = BTreeMap::new();
        let extent = |matrix: [f32; 4]| {
            use craft_material_document::Value;
            let controls = BTreeMap::from([("text".into(), Value::Text("AB".into())), ("matrix".into(), Value::Float4(matrix))]);
            let params = resolve_params(definition, &controls);
            let context = CookContext {
                w: 256,
                h: 256,
                seed: 0,
                format: craft_material_document::OutputFormat::U16,
                tile: false,
                inputs: &[],
                input_formats: &[],
                params: &params,
                resource: &|_| None,
                vars: &vars,
            };
            let xs: Vec<f32> = layout(&context, "AB").unwrap().iter().flat_map(|segment| [segment.start[0], segment.end[0]]).collect();
            xs.iter().copied().fold(f32::MIN, f32::max) - xs.iter().copied().fold(f32::MAX, f32::min)
        };

        assert!(extent([0.5, 0.0, 0.0, 0.5]) > extent([1.0, 0.0, 0.0, 1.0]), "half the stored scale is twice the drawn size");

        // In the stored matrix, b couples y to x without changing the drawn width
        assert!((extent([1.0, 0.5, 0.0, 1.0]) - extent([1.0, 0.0, 0.0, 1.0])).abs() < 0.5, "b shears y by x, leaving the x extent");
    }

    #[test]
    fn a_nearly_singular_matrix_is_refused() {
        assert!(drawing_matrix([1.0, 1.0, 1.0, 1.000_001], 0.5).is_err());
        assert!(drawing_matrix([1e-39, 0.0, 0.0, 1.0], 0.5).is_err());
        assert_eq!(drawing_matrix([0.0; 4], 0.5), Ok([1.0, 0.0, 0.0, 1.0]));

        let scale = 1e-39_f32;
        let size = f64::from(scale * 0.5);
        let inverse = drawing_matrix([scale, 0.0, 0.0, scale], size).unwrap();
        assert!((inverse[0] * size - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_nonfinite_matrix_is_refused() {
        for coefficient in [f32::INFINITY, f32::NAN] {
            assert!(drawing_matrix([coefficient, 0.0, 0.0, 1.0], 0.5).is_err());
        }
    }

    fn scaled_strokes(content: &str, scale: f32, tile: bool) -> Result<CapsuleRaster, String> {
        use craft_material_document::Value;

        let controls = BTreeMap::from([
            ("fontdata".into(), Value::Text(BUILTIN_STROKE_FONT.into())),
            ("text".into(), Value::Text(content.into())),
            ("matrix".into(), Value::Float4([scale, 0.0, 0.0, scale])),
            ("fontsize".into(), Value::Float(0.01)),
        ]);
        let params = resolve_params(&definition(), &controls);
        let context = CookContext {
            w: 1024,
            h: 1024,
            seed: 0,
            format: craft_material_document::OutputFormat::F32,
            tile,
            inputs: &[],
            input_formats: &[],
            params: &params,
            resource: &|_| None,
            vars: &BTreeMap::new(),
        };

        raster(&context, usize::MAX)
    }

    #[test]
    fn text_of_size_zero_draws_no_ink() {
        use craft_material_document::Value;

        for fontsize in [0.0, -1.0] {
            let controls = BTreeMap::from([
                ("fontdata".into(), Value::Text(BUILTIN_STROKE_FONT.into())),
                ("text".into(), Value::Text("H".into())),
                ("fontsize".into(), Value::Float(fontsize)),
            ]);
            let params = resolve_params(&definition(), &controls);
            let context = CookContext {
                w: 33,
                h: 33,
                seed: 0,
                format: craft_material_document::OutputFormat::F32,
                tile: true,
                inputs: &[],
                input_formats: &[],
                params: &params,
                resource: &|_| None,
                vars: &BTreeMap::new(),
            };
            assert_eq!(raster(&context, usize::MAX).unwrap().coverage(16, 16), 0.0);
            assert!(gpu_geometry(&context).is_some());
        }
    }

    #[test]
    fn the_tiling_of_one_axis_repeats_strokes_along_it_only() {
        use craft_material_document::Value;

        // The dash crosses the left edge, and the text line crosses the top edge
        let covered = |text: &str, position: [f32; 2], mask: i32, at: [u32; 2]| {
            let controls = BTreeMap::from([
                ("fontdata".into(), Value::Text(BUILTIN_STROKE_FONT.into())),
                ("text".into(), Value::Text(text.into())),
                ("fontsize".into(), Value::Float(0.5)),
                ("position".into(), Value::Float2(position)),
            ]);
            let params = resolve_params(&definition(), &controls);
            let vars = BTreeMap::from([("$tiling".into(), Value::Int(mask))]);
            let context = CookContext {
                w: 64,
                h: 64,
                seed: 0,
                format: craft_material_document::OutputFormat::F32,
                tile: mask != 0,
                inputs: &[],
                input_formats: &[],
                params: &params,
                resource: &|_| None,
                vars: &vars,
            };
            raster(&context, usize::MAX).unwrap().coverage(at[0], at[1]) > 0.0
        };

        for mask in 0..=3 {
            assert_eq!(covered("-", [-0.5, 0.0], mask, [63, 32]), mask & 1 != 0, "horizontal, mask {mask}");
            assert_eq!(covered("I", [0.0, -0.5], mask, [32, 60]), mask & 2 != 0, "vertical, mask {mask}");
        }
    }

    #[test]
    fn strokes_outside_an_untiled_axis_are_not_copied_along_the_other() {
        let far = CapsuleSegment { start: [-1e6, -500.0], end: [1e6, -500.0], weight: 1.0 };
        let raster = |tile| CapsuleRaster::try_new(vec![far; 100], 1.0, 64, 64, tile, usize::MAX);

        assert!(raster([true, false]).is_some_and(|raster| raster.coverage(32, 32) == 0.0));
        assert!(raster([true; 2]).is_none(), "the copies of the same strokes exceed the limit when they are visible");
    }

    #[test]
    fn enlarged_untiled_strokes_span_the_visible_canvas() {
        let line = scaled_strokes("-", 0.001, false).unwrap();

        assert!(line.coverage(32, 512) > 0.0);
        assert!(line.coverage(992, 512) > 0.0);
    }

    #[test]
    fn enlarged_tiled_strokes_span_the_visible_canvas() {
        let line = scaled_strokes("-", 0.001, true).unwrap();

        assert!(line.coverage(32, 512) > 0.0);
        assert!(line.coverage(992, 512) > 0.0);
    }

    #[test]
    fn enlarged_tiled_strokes_cannot_fill_every_bin_without_limit() {
        let text = "X".repeat(300);

        assert!(scaled_strokes(&text, 1.0, true).is_ok());
        assert!(scaled_strokes(&text, 0.001, true).is_err());
    }

    #[test]
    fn an_escaped_newline_at_the_character_limit_is_one_character() {
        use craft_material_document::Value;

        let content = "a".repeat(MAX_CHARS - 1) + "\\nb";
        let params = resolve_params(&definition(), &BTreeMap::from([("text".into(), Value::Text(content))]));
        let context = CookContext {
            w: 8,
            h: 8,
            seed: 0,
            format: craft_material_document::OutputFormat::F32,
            tile: false,
            inputs: &[],
            input_formats: &[],
            params: &params,
            resource: &|_| None,
            vars: &BTreeMap::new(),
        };
        let drawn = drawn_text(&context);

        assert!(drawn.ends_with("a\n") && drawn.chars().count() == MAX_CHARS);
    }

    #[test]
    fn font_data_is_well_formed() {
        for (c, s) in GLYPHS {
            for t in s.split(' ').filter(|t| !t.is_empty()) {
                assert!(t.len() % 2 == 0 && t.bytes().all(|b| b.is_ascii_digit()), "{c:?}: {t}");
                assert!(t.as_bytes().chunks(2).all(|p| p[0] <= b'4' && p[1] <= b'8'), "{c:?}: {t} leaves the grid");
            }
        }
        for c in ('A'..='Z').chain('a'..='z').chain('0'..='9') {
            assert!(GLYPHS.iter().any(|(g, _)| *g == c), "{c} missing");
        }
    }

    #[test]
    fn text_pass_declines_package_fonts_and_excessive_overlap() {
        let definition = find("text").unwrap();
        let vars = BTreeMap::new();
        let geometry = |text: &str, font: &str| {
            use craft_material_document::Value;
            let controls = BTreeMap::from([
                ("text".into(), Value::Text(text.into())),
                ("fontdata".into(), Value::Text(font.into())),
                ("matrix".into(), Value::Float4([0.0; 4])),
            ]);
            let params = resolve_params(definition, &controls);
            gpu_geometry(&CookContext {
                w: 64,
                h: 64,
                seed: 0,
                format: craft_material_document::OutputFormat::U16,
                tile: true,
                inputs: &[],
                input_formats: &[],
                params: &params,
                resource: &|_| None,
                vars: &vars,
            })
        };
        assert!(geometry("A", BUILTIN_STROKE_FONT).is_some());
        assert!(geometry("A", "font").is_none());
        assert!(geometry(&"W".repeat(MAX_CHARS), BUILTIN_STROKE_FONT).is_none());
    }

    #[test]
    fn renders_material_craft() {
        let def = find("text").unwrap();
        let p = resolve_params(
            def,
            &BTreeMap::from([
                ("text".into(), craft_material_document::Value::Text("MaterialCraft".into())),
                ("fontdata".into(), craft_material_document::Value::Text(BUILTIN_STROKE_FONT.into())),
            ]),
        );
        let no_res = |_: &str| None;
        let vars = BTreeMap::new();
        let context = CookContext {
            input_formats: &[],
            format: craft_material_document::OutputFormat::F32,
            w: 256,
            h: 256,
            seed: 0,
            tile: true,
            inputs: &[],
            params: &p,
            resource: &no_res,
            vars: &vars,
        };

        let img = &text(&context).unwrap()[0];
        let lit = img.data().iter().filter(|value| **value > 0.5).count();

        assert!(lit > 300, "{lit} pixels");

        // Centered: nothing in the top and bottom quarters
        assert!((0..256).all(|x| img.get(x, 20, false)[0] == 0.0 && img.get(x, 236, false)[0] == 0.0));
    }

    #[test]
    fn unassigned_text_preserves_the_connected_background_including_hidden_rgb() {
        use craft_material_document::Value;
        use craft_texture::{Image, Kind};

        let params =
            resolve_params(&definition(), &BTreeMap::from([("color_mode".into(), Value::Bool(true)), ("text".into(), Value::Text("Ab".into()))]));
        let background = Image::generate(32, 16, Kind::Color, |x, y| [x as f32 / 31.0, 0.25, y as f32 / 15.0, 0.0]);
        let inputs = [Some(background.clone())];
        let context = CookContext {
            input_formats: &[],
            format: craft_material_document::OutputFormat::F32,
            w: 32,
            h: 16,
            seed: 0,
            tile: false,
            inputs: &inputs,
            params: &params,
            resource: &|_| None,
            vars: &BTreeMap::new(),
        };
        let output = text(&context).unwrap().remove(0);

        assert_eq!(output.data(), background.data());
    }

    #[test]
    fn text_takes_the_font_color_over_the_background() {
        use craft_material_document::Value;
        let definition = find("text").unwrap();
        let vars = BTreeMap::new();
        let cook = |color_mode: bool, font: Option<[f32; 4]>| {
            let mut controls = BTreeMap::from([
                ("fontdata".into(), Value::Text(BUILTIN_STROKE_FONT.into())),
                ("text".into(), Value::Text("H".into())),
                ("fontsize".into(), Value::Float(1.0)),
                ("color_mode".into(), Value::Bool(color_mode)),
            ]);
            if let Some(font) = font {
                controls.insert("font_color".into(), Value::Color(font));
            }
            let params = resolve_params(definition, &controls);
            text(&CookContext {
                w: 32,
                h: 32,
                seed: 0,
                format: craft_material_document::OutputFormat::F32,
                tile: false,
                inputs: &[],
                input_formats: &[],
                params: &params,
                resource: &|_| None,
                vars: &vars,
            })
            .unwrap()
            .remove(0)
        };
        let brightest = |image: &craft_texture::Image, channel: usize| {
            (0..32).flat_map(|y| (0..32).map(move |x| (x, y))).map(|(x, y)| image.get(x, y, false)[channel]).fold(0.0, f32::max)
        };

        // The default font color draws white ink
        let white = cook(true, None);

        assert!(brightest(&white, 0) > 0.9 && brightest(&white, 2) > 0.9);

        // Red ink keeps blue at the black background's level
        let red = cook(true, Some([1.0, 0.0, 0.0, 1.0]));

        assert!(brightest(&red, 0) > 0.9);
        assert_eq!(brightest(&red, 2), 0.0);

        // White ink on opaque black measures fractional coverage at edges
        for alpha in [0.0, 0.25] {
            let rgba = cook(true, Some([1.0, 0.0, 0.0, alpha]));
            for y in 0..32 {
                for x in 0..32 {
                    let coverage = white.get(x, y, false)[0];
                    let pixel = rgba.get(x, y, false);

                    assert_eq!(pixel[0], coverage);
                    assert!((pixel[3] - (1.0 - coverage + coverage * alpha)).abs() < 1e-6);
                }
            }
        }

        // Grayscale output uses the color's mean: darker than white ink
        let gray = cook(false, Some([1.0, 0.0, 0.0, 1.0]));

        assert!(brightest(&gray, 0) < brightest(&cook(false, None), 0));
    }
}
