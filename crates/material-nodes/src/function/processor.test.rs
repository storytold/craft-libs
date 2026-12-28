use super::*;
use crate::function::FunctionScope;
use craft_material_document::{FunctionGraph, OutputFormat};
use std::collections::BTreeMap;

#[test]
fn coordinate_reuse_preserves_both_axes_and_implicit_random_positions() {
    let mut graph = FunctionGraph::default();
    let pos = graph.add("get_float2", &[], Some(Value::Text("$pos".into())));
    let x = graph.add("swizzle1", &[pos], Some(Value::Int(0)));
    let y = graph.add("swizzle1", &[pos], Some(Value::Int(1)));
    let product = graph.add("mul", &[x, y], None);
    let unit = graph.add_constant(Value::Float(1.0));
    let random = graph.add("rand", &[unit], None);
    let vars = BTreeMap::new();
    let (w, h) = (17, 9);
    let frame = EvaluationContext {
        image_formats: &[],
        scope: FunctionScope::PixelProcessor,
        position: [0.0; 2],
        size: [w as f32, h as f32],
        images: &[],
        tile: true,
        variables: &vars,
    };

    for output in [x, y, product, random] {
        graph.output = Some(output);
        let params = BTreeMap::from([("function".into(), Value::Function(Box::new(graph.clone()))), ("color_mode".into(), Value::Bool(false))]);
        let ctx = CookContext {
            w,
            h,
            seed: 5,
            format: OutputFormat::F32,
            input_formats: &[],
            tile: true,
            inputs: &[],
            params: &params,
            resource: &|_| None,
            vars: &vars,
        };
        let (image, _) = pixel_processor_with_dependencies(&ctx).unwrap();
        let program = super::super::compile::compile_program(&graph, ctx.seed, &[], Some(&frame)).unwrap();
        let mut state = EvaluationState::default();
        for row in 0..h {
            for column in 0..w {
                let point = EvaluationContext { position: [(column as f32 + 0.5) / w as f32, (row as f32 + 0.5) / h as f32], ..frame };
                let expected = program.evaluate_pixel(&point, &mut state).unwrap().as_f32().unwrap();
                assert_eq!(image.get_gray(column.into(), row.into(), false).to_bits(), expected.to_bits());
            }
        }
    }
}
