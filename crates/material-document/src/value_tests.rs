use crate::*;

#[test]
fn curve_identity_and_monotone() {
    let c = Curve::default();
    for i in 0..=10 {
        let x = i as f32 / 10.0;
        assert!((c.eval(x) - x).abs() < 1e-4);
    }
    let s = Curve { points: vec![CurvePoint::new(0.0, 0.0), CurvePoint::new(0.3, 0.1), CurvePoint::new(0.7, 0.9), CurvePoint::new(1.0, 1.0)] };
    let mut last = -1.0;
    for i in 0..=100 {
        let v = s.eval(i as f32 / 100.0);
        assert!(v >= last - 1e-5);
        last = v;
    }
}

#[test]
fn coerce_from_json() {
    assert_eq!(Value::Float(0.0).coerce_json(&serde_json::json!(0.5)), Some(Value::Float(0.5)));
    assert_eq!(Value::Color([0.0; 4]).coerce_json(&serde_json::json!("#ffffff")), Some(Value::Color([1.0, 1.0, 1.0, 1.0])));
    assert_eq!(Value::Float2([0.0; 2]).coerce_json(&serde_json::json!([1, 2])), Some(Value::Float2([1.0, 2.0])));
    assert_eq!(Value::Float(0.0).coerce_json(&serde_json::json!("x")), None);
    assert_eq!(Value::Float(0.0).coerce_json(&serde_json::json!(f64::MAX)), None);
    // A typed value of another type converts through its payload
    assert_eq!(Value::Int(0).coerce_json(&serde_json::json!({"t": "float", "v": 8.6})), Some(Value::Int(9)));
    assert_eq!(Value::Int(0).coerce_json(&serde_json::json!({"t": "text", "v": "x"})), None);
}

#[test]
fn decimal_parameter_text_preserves_a_float_midpoint() {
    let input = serde_json::from_str("[0.37710319459438324, -0.37710319459438324]").unwrap();
    let rounded = f32::from_bits(0x3ec1_13ac);
    assert_eq!(Value::Float2([0.0; 2]).coerce_json(&input), Some(Value::Float2([rounded, -rounded])));
}

#[test]
fn coerce_json_int_vectors_accept_floats() {
    assert_eq!(Value::Int2([0; 2]).coerce_json(&serde_json::json!([3.0, 4.0])), Some(Value::Int2([3, 4])));
    assert_eq!(Value::Int3([0; 3]).coerce_json(&serde_json::json!([1.0, 2, 8.6])), Some(Value::Int3([1, 2, 9])));
    assert_eq!(Value::Int4([0; 4]).coerce_json(&serde_json::json!([1.0, 2.0, 3.0, 4.0])), Some(Value::Int4([1, 2, 3, 4])));
    assert_eq!(Value::Int2([0; 2]).coerce_json(&serde_json::json!([1e20, 1.0])), None);
}

#[test]
fn an_invalid_color_component_rejects_the_color() {
    use serde_json::json;
    assert_eq!(parse_color(&json!([1, 0.5, 0])), Some([1.0, 0.5, 0.0, 1.0]));
    assert_eq!(parse_color(&json!([1, 0.5, 0, 0.25])), Some([1.0, 0.5, 0.0, 0.25]));
    assert_eq!(parse_color(&json!([1, "bad", 0, 0.5])), None);
    assert_eq!(parse_color(&json!([1, 0, 0, null])), None);
    assert_eq!(parse_color(&json!([1, 1e300, 0, 0.5])), None);
    assert_eq!(Value::Color([0.0; 4]).coerce_json(&json!([1, "bad", 0, 0.5])), None);
}

#[test]
fn coerce_rejects_numbers_beyond_f32() {
    use serde_json::json;
    let gradient = Value::Gradient(Gradient::default());
    let curve = Value::Curve(Curve::default());
    let function = |value: f64| json!({"t": "function", "v": {"nodes": [{"id": 1, "op": "const_float1", "value": {"t": "float", "v": value}}]}});
    let any_function = Value::Function(Box::default());
    for (target, json) in [
        (&Value::Float(0.0), json!({"t": "float", "v": 1e300})),
        (&Value::Float2([0.0; 2]), json!({"t": "float2", "v": [0.0, -1e300]})),
        (&Value::Color([0.0; 4]), json!({"t": "color", "v": [0.0, 0.0, 1e300, 1.0]})),
        (&curve, json!({"t": "curve", "v": {"points": [{"x": 0.0, "y": 1e300}]}})),
        (&curve, json!([[0.0, 0.0], [1.0, 1e300]])),
        (&gradient, json!({"t": "gradient", "v": {"keys": [{"pos": 1e300, "color": [0.0, 0.0, 0.0, 1.0]}]}})),
        (&gradient, json!([[1e300, "#ffffff"]])),
        (&gradient, json!([[0.0, "#000000"], [1.0, "bad"]])),
        (&any_function, function(1e300)),
    ] {
        assert_eq!(target.coerce_json(&json), None, "{json}");
    }

    let typed = serde_json::to_value(&gradient).unwrap();
    assert_eq!(gradient.coerce_json(&typed), Some(gradient));
    assert!(any_function.coerce_json(&function(0.5)).is_some());
}

#[test]
fn typed_curves_and_gradients_are_sorted() {
    use serde_json::json;
    let points = |xs: [f32; 3]| xs.map(|x| CurvePoint::new(x, x * x)).to_vec();
    let curve = Value::Curve(Curve { points: points([1.0, 0.0, 0.5]) });
    let sorted = Curve { points: points([0.0, 0.5, 1.0]) };
    let Some(Value::Curve(read)) = curve.coerce_json(&json!(curve)) else { panic!("a typed curve is a curve") };
    assert_eq!(read, sorted);
    assert_eq!(read.eval(0.5), 0.25);

    let keys = |stops: [f32; 3]| stops.map(|pos| GradientKey::new(pos, [pos, 0.0, 0.0, 1.0])).to_vec();
    let gradient = Value::Gradient(Gradient { keys: keys([1.0, 0.0, 0.5]) });
    let Some(Value::Gradient(read)) = gradient.coerce_json(&json!(gradient)) else { panic!("a typed gradient is a gradient") };
    assert_eq!(read.keys, keys([0.0, 0.5, 1.0]));
    assert_eq!(read.eval(0.5), [0.5, 0.0, 0.0, 1.0]);

    // Points at one position keep their order, and -0.0 is the same position as 0.0
    let curve = Value::Curve(Curve { points: vec![CurvePoint::new(0.0, 0.25), CurvePoint::new(-0.0, 0.75)] });
    assert_eq!(curve.coerce_json(&json!(curve)), Some(curve));
    let gradient = Value::Gradient(Gradient { keys: vec![GradientKey::new(0.0, [0.0; 4]), GradientKey::new(-0.0, [1.0; 4])] });
    assert_eq!(gradient.coerce_json(&json!(gradient)), Some(gradient));
}

#[test]
fn gradient_reaches_a_stop_right_after_another() {
    let stops = [GradientKey::new(0.0, [0.0, 0.0, 0.0, 1.0]), GradientKey::new(1e-7, [1.0; 4])];
    assert_eq!(Gradient { keys: stops.to_vec() }.eval(1e-7), [1.0; 4]);

    let coincident = [GradientKey::new(0.5, [0.0; 4]), GradientKey::new(0.5, [1.0; 4])];
    assert_eq!(Gradient { keys: coincident.to_vec() }.eval(0.5), [0.0; 4]);
    assert_eq!(Gradient { keys: coincident.to_vec() }.eval(0.6), [1.0; 4]);
}

#[test]
fn gradient_interpolates() {
    let g = Gradient::default();
    assert_eq!(g.eval(0.5), [0.5, 0.5, 0.5, 1.0]);
    assert_eq!(Gradient { keys: vec![] }.eval(0.25)[0], 0.25);
}
