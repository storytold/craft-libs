use super::*;
const CONFIG: &str = r#"
ocio_profile_version: 2

name: Test Config   # a comment
search_path: "luts:other"
roles:
  scene_linear: lin
  color_timing: "log2"

displays:
  sRGB:
    - !<View> {name: Standard, colorspace: gamma22}
    - !<View> {name: Raw, colorspace: raw}

colorspaces:
  - !<ColorSpace>
    name: lin
    family: ""
    description: |
      The reference.
      Linear.
    isdata: false

  - !<ColorSpace>
    name: gamma22
    aliases: [g22, "gamma 2.2"]
    to_scene_reference: !<ExponentTransform> {value: [2.2, 2.2, 2.2, 1]}

  - !<ColorSpace>
    name: half
    from_reference: !<MatrixTransform> {matrix: [0.5, 0, 0, 0,
                                                0, 0.5, 0, 0,
                                                0, 0, 0.5, 0,
                                                0, 0, 0, 1], offset: [0.1, 0.1, 0.1, 0]}

  - !<ColorSpace>
    name: log2
    from_reference: !<GroupTransform>
      children:
        - !<MatrixTransform> {matrix: [2, 0, 0, 0, 0, 2, 0, 0, 0, 0, 2, 0, 0, 0, 0, 1]}
        - !<LogTransform> {base: 2}

  - !<ColorSpace>
    name: affine
    to_reference: !<LogAffineTransform> {base: 10, logSideSlope: 0.5, logSideOffset: 0.2, linSideSlope: 2, linSideOffset: 0.01, direction: inverse}

  - !<ColorSpace>
    name: lut
    to_reference: !<FileTransform> {src: double.cube, interpolation: linear}

  - !<ColorSpace>
    name: raw
    isdata: true

  - !<ColorSpace>
    name: weird
    to_reference: !<ExposureContrastTransform> {exposure: 1}
"#;

fn close(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < tol)
}

#[test]
fn yaml_subset() {
    let y = parse_yaml("a: 1\nb:\n  - x\n  - {k: [1, 2], s: 'q: r'}\nc: !<T> {v: 3}\nd:\n- 4\n- 5\n");
    assert_eq!(y.get("a").and_then(Yaml::str), Some("1"));
    assert_eq!(y.get("b").unwrap().seq().len(), 2);
    assert_eq!(y.get("b").unwrap().seq()[1].get("k").unwrap().nums(), vec![1.0, 2.0]);
    assert_eq!(y.get("b").unwrap().seq()[1].get("s").and_then(Yaml::str), Some("q: r"));
    assert_eq!(y.get("c").unwrap().tag(), Some("T"));
    assert_eq!(y.get("c").unwrap().get("v").and_then(Yaml::str), Some("3"));
    assert_eq!(y.get("d").unwrap().seq().len(), 2, "a sequence at the key's indent");
}

/// Hostile nesting (flow brackets and block indentation) is cut off instead of exhausting
/// the stack.
#[test]
fn yaml_nesting_is_bounded() {
    let flow = format!("a: {}\nb: 1\n", "[".repeat(200_000));
    assert!(matches!(parse_yaml(&flow), Yaml::Map(_)));
    let block: String = (0..2_000).map(|i| format!("{}k{i}:\n", " ".repeat(i))).collect();
    assert!(matches!(parse_yaml(&block), Yaml::Map(_)));
    let dashes: String = (0..2_000).map(|i| format!("{}- x{i}:\n", " ".repeat(2 * i))).collect();
    let _ = parse_yaml(&dashes);
    assert!(Config::<NoFiles>::parse(&flow, Path::new(".")).is_err());
}

/// A closing bracket of the wrong kind ends the collection instead of being read forever, and a
/// flow collection spread over many lines is assembled in linear time.
#[test]
fn yaml_malformed_flow_is_bounded() {
    for text in ["a: {x: ]\nb: 1\n", "a: [x, }\nb: 1\n", "a: [{k: ], 1]\n", "a: {[}: ]}\n"] {
        let _ = parse_yaml(text);
    }
    assert!(matches!(parse_yaml("a: {x: ]\n"), Yaml::Map(_)));
    let mut many = String::from("a: [\n");
    for _ in 0..200_000 {
        many.push_str("  1,\n");
    }
    many.push_str("]\nb: 2\n");
    let y = parse_yaml(&many);
    assert_eq!(y.get("a").map(|a| a.seq().len()), Some(200_000));
    assert_eq!(y.get("b").and_then(Yaml::str), Some("2"));
}

fn srgb(v: f64) -> f64 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// #410: with Blender's config, Linear Rec.709 → sRGB got no sRGB curve and a blue cast:
/// ColorSpaceTransform and ExponentWithLinearTransform passed colours through, so the
/// colours stayed in the E-white XYZ reference. Every route to sRGB now encodes greys to
/// neutral sRGB values (0.18 → 0.4614).
/// ExponentWithLinearTransform is the sRGB curve at gamma 2.4 / offset 0.055, continuous at
/// its break point and inverted exactly; mirror mirrors negatives.
#[test]
fn moncurve_matches_srgb_and_inverts() {
    for v in [-0.2, 0.0, 0.002, 0.039, 0.0393, 0.2, 0.5, 1.0, 3.0] {
        let lin = moncurve(v, 2.4, 0.055, false, false);
        assert!((moncurve(lin, 2.4, 0.055, true, false) - v).abs() < 1e-12, "{v}");
        if v >= 0.0 {
            assert!((moncurve(srgb(v), 2.4, 0.055, false, false) - v).abs() < 2e-5, "{v}");
        }
    }
    let xb = 0.055 / 1.4;
    assert!((moncurve(xb - 1e-12, 2.4, 0.055, false, false) - moncurve(xb + 1e-12, 2.4, 0.055, false, false)).abs() < 1e-9);
    assert_eq!(moncurve(-0.5, 2.4, 0.055, false, true), -moncurve(0.5, 2.4, 0.055, false, false));
    assert_eq!(moncurve(-0.5, 1.0, 0.0, false, false), 0.0);
}

#[test]
fn builtin_styles() {
    for style in
        ["IDENTITY", "DISPLAY - CIE-XYZ-D65_to_sRGB", "display - cie-xyz-d65_to_rec.2100-pq", "ACEScc_to_ACES2065-1", "ACEScct_to_ACES2065-1"]
    {
        assert!(builtin::<NoFiles>(style).is_some(), "{style}");
    }
    assert!(builtin::<NoFiles>("ACES-OUTPUT - ACES2065-1_to_CIE-XYZ-D65 - SDR-VIDEO_1.0").is_none());
    // D65 white in XYZ is display white.
    let xyz = rgb_white_xyz();
    for style in ["DISPLAY - CIE-XYZ-D65_to_sRGB", "DISPLAY - CIE-XYZ-D65_to_REC.1886-REC.709", "DISPLAY - CIE-XYZ-D65_to_DisplayP3"] {
        let o = builtin::<NoFiles>(style).unwrap().apply(xyz, false);
        assert!(close(o, [1.0; 3], 1e-6), "{style}: {o:?}");
    }
    // PQ: 1.0 = 100 nits → code value ≈ 0.508.
    let pq = builtin::<NoFiles>("DISPLAY - CIE-XYZ-D65_to_REC.2100-PQ").unwrap().apply(xyz, false);
    assert!((pq[0] - 0.508).abs() < 1e-3, "{pq:?}");
    // ACEScc and ACEScct of 0.18 (ACES2065-1 grey stays grey).
    for (style, code) in [("ACEScc_to_ACES2065-1", 0.413_588_402_492_442_1), ("ACEScct_to_ACES2065-1", 0.413_588_402_492_442_1)] {
        let o = builtin::<NoFiles>(style).unwrap().apply([code; 3], false);
        assert!(close(o, [0.18; 3], 1e-6), "{style}: {o:?}");
    }
}

fn rgb_white_xyz() -> [f64; 3] {
    [D65[0] / D65[1], 1.0, (1.0 - D65[0] - D65[1]) / D65[1]]
}

#[test]
fn roles_aliases_display_and_missing_transforms() {
    let cfg = Config::<NoFiles>::parse(CONFIG, Path::new(".")).unwrap();
    let work = cfg.working_space(None).unwrap();
    assert!(cfg.working_space(Some("raw")).is_err());
    assert!(cfg.working_space(Some("absent")).is_err());
    let input = cfg.space("G22").unwrap();
    let light = cfg.convert(input, work, [0.5; 3]);
    assert!(close(light, [0.5f64.powf(2.2); 3], 1e-8));
    assert!(close(cfg.display_path(work, "sRGB", "Standard").apply(light, false), [0.5; 3], 1e-8));
    assert!(!cfg.path(cfg.space("lut").unwrap(), work).unsupported_list().is_empty());
    assert!(!cfg.path(cfg.space("weird").unwrap(), work).unsupported_list().is_empty());
}

#[test]
fn recursive_space_transform_is_reported() {
    let cfg = Config::<NoFiles>::parse(
        r#"
colorspaces:
  - !<ColorSpace> {name: reference}
  - !<ColorSpace>
    name: loop
    to_reference: !<ColorSpaceTransform> {src: loop, dst: reference}
"#,
        Path::new("."),
    )
    .unwrap();
    let path = cfg.path(cfg.space("loop").unwrap(), cfg.space("reference").unwrap());
    assert!(path.unsupported_list().iter().any(|s| s.contains("nested")));
}
