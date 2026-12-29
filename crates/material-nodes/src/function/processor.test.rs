use super::*;
use crate::function::FunctionScope;
use craft_material_document::{FunctionGraph, OutputFormat};
use std::collections::BTreeMap;

#[test]
fn a_cancel_during_the_cook_stops_it_at_any_check() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let mut graph = FunctionGraph::default();
    let pos = graph.add("get_float2", &[], Some(Value::Text("$pos".into())));
    let x = graph.add("swizzle1", &[pos], Some(Value::Int(0)));
    let y = graph.add("swizzle1", &[pos], Some(Value::Int(1)));
    let vars = BTreeMap::new();
    // One output changes along x only, so its first row is copied to the others
    for (output, evaluates_pixels) in [(x, true), (y, false)] {
        graph.output = Some(output);
        let params = BTreeMap::from([("function".into(), Value::Function(Box::new(graph.clone()))), ("color_mode".into(), Value::Bool(false))]);
        let ctx = CookContext {
            w: 300,
            h: 4,
            seed: 0,
            format: OutputFormat::F32,
            input_formats: &[],
            tile: true,
            inputs: &[],
            params: &params,
            resource: &|_| None,
            vars: &vars,
        };
        let kernel = PixelKernel::new(&ctx).unwrap();
        let checks = AtomicUsize::new(0);
        assert!(kernel.pixels(|| checks.fetch_add(1, Ordering::Relaxed) == usize::MAX).is_ok());

        // Every row is checked, and a long row also while its pixels are evaluated
        let checks = checks.into_inner();
        let rows = ctx.h as usize + 2;
        assert!(if evaluates_pixels { checks > rows } else { checks >= rows }, "{checks}");
        for limit in 0..checks {
            let seen = AtomicUsize::new(0);
            assert!(kernel.pixels(|| seen.fetch_add(1, Ordering::Relaxed) >= limit).is_err(), "check {limit}");
        }
    }
}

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

#[test]
fn a_sliced_cook_reports_cancellation() {
    use std::{
        future::{Future, ready},
        task::{Context, Poll, Waker},
    };

    let graph = FunctionGraph::constant(Value::Float(0.5));
    let params = BTreeMap::from([("function".into(), Value::Function(Box::new(graph))), ("color_mode".into(), Value::Bool(false))]);
    let context = CookContext {
        w: 1,
        h: 1,
        seed: 0,
        format: OutputFormat::F32,
        input_formats: &[],
        tile: false,
        inputs: &[],
        params: &params,
        resource: &|_| None,
        vars: &BTreeMap::new(),
    };

    let mut cook = std::pin::pin!(pixel_processor_sliced(&context, || ready(false)));
    let result = cook.as_mut().poll(&mut Context::from_waker(Waker::noop()));
    assert!(matches!(result, Poll::Ready(Err(error)) if error == "cook canceled"));
}
