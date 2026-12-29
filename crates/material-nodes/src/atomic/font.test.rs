use super::*;
use craft_material_document::{OutputFormat, Value};

const INTER: &[u8] = include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf");

#[test]
fn package_font_text_draws_ink_inside_the_image() {
    let definition = crate::find("text").unwrap();
    let values = BTreeMap::from([("text".into(), Value::Text("H".into())), ("fontsize".into(), Value::Float(0.5))]);
    let params = crate::resolve_params(definition, &values);
    let context = CookContext {
        w: 64,
        h: 64,
        seed: 0,
        format: OutputFormat::U16,
        input_formats: &[],
        tile: false,
        inputs: &[],
        params: &params,
        resource: &|_| None,
        vars: &BTreeMap::new(),
    };

    let image = text_with_font(&context, INTER).unwrap().remove(0);
    assert!(image.data().iter().any(|ink| *ink > 0.9));
    assert_eq!(image.get_gray(0, 0, false), 0.0);

    assert!(text_with_font(&context, b"not a font").is_err());
    assert!(text_with_font(&context, &INTER[..INTER.len() / 2]).is_err());
}

#[test]
fn a_mark_at_the_end_of_a_line_does_not_shorten_the_line() {
    let letter = widened(None, [180.0, 1342.0]);
    assert_eq!(letter, [180.0, 1342.0]);
    assert_eq!(widened(Some(letter), [600.0, 900.0]), letter);
    assert_eq!(widened(Some(letter), [100.0, 1500.0]), [100.0, 1500.0]);
}

fn drawing(tiled: [bool; 2]) -> Drawing {
    Drawing {
        coverage: vec![0; 64 * 64],
        generator: StripGenerator::new(64, 64, Level::baseline()),
        strips: StripStorage::default(),
        width: 64,
        height: 64,
        tiled,
        remaining: MAX_ELEMENTS,
    }
}

#[test]
fn a_glyph_outside_an_untiled_axis_is_not_copied_along_the_other() {
    let bounds = Rect::new(0.0, 0.0, 8.0, 8.0);
    let ink = Glyph { path: bounds.to_path(0.1), bounds };
    // So far along the tiled axis that a tile has no number
    let draw = |tiled, y| drawing(tiled).glyph(&ink, Affine::translate((1e13, y)), Rect::new(-1e14, -1e14, 1e14, 1e14));

    assert!(draw([true, false], -500.0).is_ok());
    assert!(draw([true, false], 8.0).is_err());
    assert!(draw([true; 2], -500.0).is_err());
}

#[test]
fn a_glyph_does_not_keep_the_coverage_of_the_one_before() {
    let mut drawing = drawing([false; 2]);
    let mut path = BezPath::new();
    path.move_to((8.0, 8.0));
    path.line_to((56.0, 20.0));
    path.line_to((20.0, 56.0));
    path.close_path();
    let mut draw = || {
        drawing.composite_glyph(&path, Affine::IDENTITY, Rect::new(0.0, 0.0, 64.0, 64.0));
        drawing.strips.alphas.len()
    };

    let first = draw();
    assert!(first > 0);
    assert_eq!(draw(), first);
}
