use super::*;

#[test]
fn pq_extended_codes_stay_finite_and_saturate() {
    let peak = Tf::Pq.decode(1.0);
    assert!(Tf::Pq.decode(1.1) > peak);
    for v in [1.99, 2.0, Tf::Pq.encode(f64::MAX)] {
        assert_eq!(Tf::Pq.decode(v), 65504.0);
    }
}

#[test]
fn negative_srgb_uses_the_linear_toe_unless_mirror_is_requested() {
    // OpenColorIO 2.6, DISPLAY - CIE-XYZ-D65_to_sRGB on a negative D65 grey.
    let display = builtin::<NoFiles>("DISPLAY - CIE-XYZ-D65_to_sRGB").unwrap();
    let grey = rgb_white_xyz().map(|c| c * -0.214);
    assert!(close(display.apply(grey, false), [-2.7655; 3], 0.001));
    let p3 = builtin::<NoFiles>("DISPLAY - CIE-XYZ-D65_to_DisplayP3").unwrap();
    assert!(close(p3.apply(grey, false), [-0.5; 3], 0.001));
    let default = transform_path("!<ExponentWithLinearTransform> {gamma: 2.4, offset: 0.055}");
    let mirror = transform_path("!<ExponentWithLinearTransform> {gamma: 2.4, offset: 0.055, style: mirror}");
    assert!(close(default.apply([-0.214; 3], true), [-2.7655; 3], 0.001));
    assert!(close(mirror.apply([-0.214; 3], true), [-0.5; 3], 0.001));
}

#[test]
fn yaml_preserves_scalar_content_and_sequence_siblings() {
    let y = parse_yaml("a: |-\n  Title\n\n    # note\n  % text\nb: >-\n  a\n  b\n\n  c\nc:\n-\n- x\n- y\n");
    assert_eq!(y.text("a"), "Title\n\n  # note\n% text");
    assert_eq!(y.text("b"), "a b\nc");
    assert!(matches!(y.get("c").unwrap().seq(), [Yaml::Null, Yaml::Str(x), Yaml::Str(y)] if x=="x" && y=="y"));
    let cfg = Config::<NoFiles>::parse("colorspaces: [{name: \"Camera\n  #1\"}, {name: Camera's Log}]", Path::new(".")).unwrap();
    assert_eq!(cfg.space_names(), ["Camera #1", "Camera's Log"]);
}

#[test]
fn block_endings_are_only_kept_when_present() {
    for marker in ["|", "|+", ">", ">+"] {
        let text = format!("a: {marker}\n  text");
        assert_eq!(parse_yaml(&text).text("a"), "text");
        assert_eq!(parse_yaml(&(text + "\r\n")).text("a"), "text\n");
    }
}

#[test]
fn plain_brackets_do_not_start_a_flow() {
    let y = parse_yaml("family: Camera [\nname: |-\n  Lin\n  Grade");
    assert_eq!(y.text("name"), "Lin\nGrade");
}

#[test]
fn escaped_and_folded_flow_breaks_differ() {
    let cfg = Config::<NoFiles>::parse(
        r#"colorspaces: [{name: "Camera\
  #1"}, {name: "Camera
  #2"}, {name: "Camera\\
  #3"}]"#,
        Path::new("."),
    )
    .unwrap();
    assert_eq!(cfg.space_names(), ["Camera#1", "Camera #2", "Camera\\ #3"]);
}

#[test]
fn quoted_flow_blank_lines_survive_folding() {
    let text = "colorspaces: [{name: \"Camera\n  \n Log\"}, {name: 'Day\n\n\n Light'}, {name: \"A\\\n\n B\"}]";
    let cfg = Config::<NoFiles>::parse(text, Path::new(".")).unwrap();
    assert_eq!(cfg.space_names(), ["Camera\nLog", "Day\n\nLight", "A\nB"]);
}

#[test]
fn over_indented_transform_cannot_silently_become_identity() {
    let text = "colorspaces:\n  - name: src\n      to_reference: !<ExponentTransform> {value: 2}\n  - name: dst";
    assert!(Config::<NoFiles>::parse(text, Path::new(".")).is_err());
    assert!(Config::<NoFiles>::parse(&text.replace("      to_", "    to_"), Path::new(".")).is_ok());
}

#[test]
fn invalid_log_and_cdl_parameters_are_reported() {
    for xf in [
        "!<LogTransform> {base: 1}",
        "!<LogTransform> {base: -2}",
        "!<LogAffineTransform> {base: 0}",
        "!<LogAffineTransform> {base: inf}",
        "!<LogAffineTransform> {base: typo}",
        "!<LogAffineTransform> {log_side_slope: [1, 0, 1], direction: inverse}",
        "!<LogAffineTransform> {linSideSlope: 0}",
        "!<CDLTransform> {sat: NaN}",
        "!<CDLTransform> {sat: oops}",
    ] {
        let path = transform_path(xf);
        assert!(!path.unsupported_list().is_empty(), "{xf}");
        assert_eq!(path.apply([0.5; 3], false), [0.5; 3]);
    }
    assert!(close(transform_path("!<LogTransform> {base: 0.5}").apply([0.5; 3], false), [1.; 3], 1e-12));
}

#[test]
fn inverse_space_reference_chooses_the_authored_return_path() {
    let cfg = Config::<NoFiles>::parse(
        r#"
colorspaces:
  - {name: lin}
  - {name: grade, to_reference: !<ExponentTransform> {value: 2}, from_reference: !<ExponentTransform> {value: 3}}
  - {name: test, to_reference: !<ColorSpaceTransform> {src: grade, dst: lin, direction: inverse}}
"#,
        Path::new("."),
    )
    .unwrap();
    let lin = cfg.space("lin").unwrap();
    let expected = cfg.convert(lin, cfg.space("grade").unwrap(), [0.5; 3]);
    assert_eq!(cfg.convert(cfg.space("test").unwrap(), lin, [0.5; 3]), expected);
}

#[test]
fn partial_or_malformed_vectors_are_unsupported() {
    for xf in [
        "!<CDLTransform> {slope: [2, 3]}",
        "!<LogAffineTransform> {log_side_offset: [1, nope, 3]}",
        "!<ExponentWithLinearTransform> {gamma: [2, NaN, 3]}",
        "!<ExponentTransform> {value: [1, 2]}",
    ] {
        let path = transform_path(xf);
        assert!(!path.unsupported_list().is_empty(), "{xf}");
        assert_eq!(path.apply([0.5; 3], false), [0.5; 3]);
    }
}

#[test]
fn default_role_and_authored_views_are_explicit() {
    let cfg = Config::<NoFiles>::parse(
        r#"
roles: {scene_linear: lin}
colorspaces:
  - {name: scene_linear}
  - {name: lin}
  - {name: raw, isdata: true}
  - {name: test, to_reference: !<DisplayViewTransform> {src: lin, display: d, view: Typo}}
displays:
  d:
    - !<View> {name: v, colorspace: raw, looks: bright}
looks:
  - !<Look> {name: bright, process_space: lin, transform: !<ExponentTransform> {value: 2}}
"#,
        Path::new("."),
    )
    .unwrap();
    let lin = cfg.space("lin").unwrap();
    assert_eq!(cfg.working_space(None).unwrap().name, "lin");
    assert_eq!(cfg.working_space(Some("scene_linear")).unwrap().name, "scene_linear");
    assert!(!cfg.path(cfg.space("test").unwrap(), lin).unsupported_list().is_empty());
    assert_eq!(cfg.display_path(lin, "d", "v").apply([0.5; 3], false), [0.5; 3]);
}

#[test]
fn complete_look_alternatives_and_authored_inverses() {
    let cfg = Config::<NoFiles>::parse(
        r#"
colorspaces:
  - {name: lin}
  - {name: first, to_reference: !<LookTransform> {src: lin, dst: lin, looks: 'A | B,A'}}
  - {name: fallback, to_reference: !<LookTransform> {src: lin, dst: lin, looks: 'B,Missing | -A'}}
  - {name: inverse, from_reference: !<GroupTransform> {children: [!<LookTransform> {src: lin, dst: lin, looks: 'A,B'}]}}
looks:
  - !<Look> {name: A, process_space: lin, transform: !<ExponentTransform> {value: 2}, inverse_transform: !<ExponentTransform> {value: 3}}
  - !<Look> {name: B, process_space: lin, transform: !<MatrixTransform> {offset: [0.1,0.1,0.1,0]}}
"#,
        Path::new("."),
    )
    .unwrap();
    for (name, expected) in [("first", 0.25), ("fallback", 0.125), ("inverse", 0.064)] {
        let path = cfg.path(cfg.space(name).unwrap(), cfg.space("lin").unwrap());
        assert!(path.unsupported_list().is_empty());
        assert!(close(path.apply([0.5; 3], false), [expected; 3], 1e-9), "{name}");
    }
}

/// Looks whose first alternative lifts by 0.1 and then needs the LUT `{shot}`; the second is a
/// plain cube. `back` runs the same looks inverted.
fn shot_config<F: FileTransform>(shot: &str) -> Config<F> {
    let text = format!(
        r#"
colorspaces:
  - {{name: lin}}
  - {{name: graded, to_reference: !<LookTransform> {{src: lin, dst: lin, looks: 'shot, contrast | neutral'}}}}
  - {{name: back, from_reference: !<LookTransform> {{src: lin, dst: lin, looks: 'shot, contrast | neutral'}}}}
  - {{name: neutral_only, to_reference: !<LookTransform> {{src: lin, dst: lin, looks: neutral}}}}
  - {{name: no_alternative, to_reference: !<LookTransform> {{src: lin, dst: lin, looks: 'shot, contrast | absent'}}}}
looks:
  - !<Look> {{name: shot, process_space: lin, transform: !<GroupTransform> {{children: [!<MatrixTransform> {{offset: [0.1,0.1,0.1,0]}}, !<FileTransform> {{src: {shot}}}]}}}}
  - !<Look> {{name: contrast, process_space: lin, transform: !<ExponentTransform> {{value: 2}}}}
  - !<Look> {{name: neutral, process_space: lin, transform: !<ExponentTransform> {{value: 3}}}}
"#
    );
    Config::parse(&text, Path::new(".")).unwrap()
}

fn graded<F: FileTransform>(cfg: &Config<F>, space: &str) -> (Vec<String>, [f64; 3]) {
    let path = cfg.path(cfg.space(space).unwrap(), cfg.space("lin").unwrap());
    (path.unsupported_list(), path.apply([0.5; 3], false))
}

/// A host LUT that halves; says why it does not load the other files.
#[derive(Clone, Debug)]
struct Outcomes;
impl FileTransform for Outcomes {
    fn load(_: &str, _: &Path, _: &[String]) -> Option<Arc<Self>> {
        Some(Arc::new(Outcomes))
    }
    fn load_file(src: &str, _: &Path, _: &[String]) -> FileLoad<Self> {
        match src {
            "missing.cube" => FileLoad::Missing,
            "refused.cube" => FileLoad::Refused("outside the project".into()),
            _ => FileLoad::Loaded(Arc::new(Outcomes)),
        }
    }
    fn apply(&self, rgb: [f32; 3], _: u32, _: bool, _: &str) -> [f32; 3] {
        rgb.map(|v| v * 0.5)
    }
}

/// A host that only implements `load`: `half.cube` halves, nothing else loads.
#[derive(Clone, Debug)]
struct Legacy;
impl FileTransform for Legacy {
    fn load(src: &str, _: &Path, _: &[String]) -> Option<Arc<Self>> {
        (src == "half.cube").then(|| Arc::new(Legacy))
    }
    fn apply(&self, rgb: [f32; 3], _: u32, _: bool, _: &str) -> [f32; 3] {
        rgb.map(|v| v * 0.5)
    }
}

#[test]
fn missing_look_file_falls_back_to_the_next_alternative() {
    let cfg = shot_config::<Outcomes>("missing.cube");
    let (neutral_report, neutral) = graded(&cfg, "neutral_only");
    assert!(neutral_report.is_empty());
    let (report, colour) = graded(&cfg, "graded");
    assert!(report.is_empty(), "{report:?}");
    assert_eq!(colour, neutral);
    let (report, colour) = graded(&cfg, "back");
    assert!(report.is_empty(), "{report:?}");
    assert!(close(colour, [0.5f64.powf(1.0 / 3.0); 3], 1e-12));
    // With no alternative to fall back to, the first one stays and its missing file is reported.
    let (report, colour) = graded(&cfg, "no_alternative");
    assert!(report.iter().any(|r| r.contains("missing.cube")), "{report:?}");
    assert!(close(colour, [0.36; 3], 1e-12));
}

#[test]
fn refused_and_legacy_look_files_do_not_fall_back() {
    let found = shot_config::<Outcomes>("found.cube");
    let (report, colour) = graded(&found, "graded");
    assert!(report.is_empty(), "{report:?}");
    assert!(close(colour, [0.09; 3], 1e-6));

    let refused = shot_config::<Outcomes>("refused.cube");
    let (report, colour) = graded(&refused, "graded");
    assert!(report.iter().any(|r| r.contains("refused.cube") && r.contains("outside the project")), "{report:?}");
    assert!(close(colour, [0.36; 3], 1e-12));

    let legacy = shot_config::<Legacy>("absent.cube");
    let (report, colour) = graded(&legacy, "graded");
    assert!(report.iter().any(|r| r.contains("absent.cube")), "{report:?}");
    assert!(close(colour, [0.36; 3], 1e-12));
    let (report, colour) = graded(&shot_config::<Legacy>("half.cube"), "graded");
    assert!(report.is_empty(), "{report:?}");
    assert!(close(colour, [0.09; 3], 1e-6));
}

#[test]
fn unsupported_tag_text_is_not_a_host_refusal() {
    let mut cfg = shot_config::<Outcomes>("missing.cube");
    let shot = cfg.looks.iter_mut().find(|look| look.name == "shot").unwrap();
    let file = shot.transform.take().unwrap();
    shot.transform = Some(Xf::Group(vec![file, Xf::Unsupported("FileTransform (could not load `label`)".into())]));
    assert_eq!(graded(&cfg, "graded"), graded(&cfg, "neutral_only"));
}

#[test]
fn refused_look_file_next_to_a_missing_one_does_not_fall_back() {
    let cfg = Config::<Outcomes>::parse(
        r#"
colorspaces:
  - {name: lin}
  - {name: graded, to_reference: !<LookTransform> {src: lin, dst: lin, looks: 'shot, contrast | neutral'}}
  - {name: back, from_reference: !<LookTransform> {src: lin, dst: lin, looks: 'shot, contrast | neutral'}}
looks:
  - !<Look> {name: shot, process_space: lin, transform: !<GroupTransform> {children: [!<MatrixTransform> {offset: [0.1,0.1,0.1,0]}, !<FileTransform> {src: missing.cube}, !<FileTransform> {src: refused.cube}]}}
  - !<Look> {name: contrast, process_space: lin, transform: !<ExponentTransform> {value: 2}}
  - !<Look> {name: neutral, process_space: lin, transform: !<ExponentTransform> {value: 3}}
"#,
        Path::new("."),
    )
    .unwrap();
    for (space, expected) in [("graded", 0.36), ("back", 0.5f64.sqrt() - 0.1)] {
        let (report, colour) = graded(&cfg, space);
        assert!(report.iter().any(|r| r.contains("missing.cube")), "{space}: {report:?}");
        assert!(report.iter().any(|r| r.contains("refused.cube") && r.contains("outside the project")), "{space}: {report:?}");
        assert!(close(colour, [expected; 3], 1e-12), "{space}: {colour:?}");
    }
}

#[test]
fn cdl_reads_xml_text_without_treating_processing_instructions_as_grades() {
    let values = parse_cdl_xml(
        r#"<?note <ColorCorrection id="skip"/> ?>
        <ColorCorrection id="A>B"><Slope>&#50; 3 4</Slope ><Saturation>&#x32;</Saturation></ColorCorrection >
        <ColorCorrection id="next"/>"#,
    );
    assert_eq!(values.len(), 2);
    assert_eq!(values[0].0, "A>B");
    assert_eq!(values[0].1.slope, [2., 3., 4.]);
    assert_eq!(values[0].1.sat, 2.);
    assert_eq!(values[1].0, "next");
    let cdl = Cdl { slope: [1e-10; 3], ..Default::default() };
    assert!(close(cdl.invert(cdl.apply([0.5; 3], false), false), [0.5; 3], 1e-9));
}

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

    // Both inputs are balanced configurations. Only the nesting depth differs.
    let nested = |n| {
        let text = format!("colorspaces: [{{name: src}}]\nextra: {}1{}", "[".repeat(n), "]".repeat(n));
        Config::<NoFiles>::parse(&text, Path::new("."))
    };
    assert!(nested(MAX_YAML_DEPTH).is_ok());
    assert!(nested(MAX_YAML_DEPTH + 1).is_err());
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

#[test]
fn collection_preserves_ids_and_empty_corrections() {
    let rows = parse_cdl_xml(
        r#"<ColorCorrectionCollection>
        <ColorCorrection otherid="first" id = 'day' />
        <ColorCorrection id="night"><SOPNode><Slope>2 2 2</Slope></SOPNode></ColorCorrection>
    </ColorCorrectionCollection>"#,
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], ("day".into(), Cdl::default()));
    assert_eq!(rows[1].0, "night");
    assert_eq!(rows[1].1.slope, [2.0; 3]);
    assert_eq!(parse_cdl_xml("<ColorCorrection id=\u{e9} />")[0].0, "");
}

#[test]
fn root_flow_quotes_and_truncated_configs() {
    let cfg = Config::<NoFiles>::parse(r##"{colorspaces: [{name: 'Camera''s Log'}, {name: "A \"quoted\" # name"}]}"##, Path::new(".")).unwrap();
    assert_eq!(cfg.space_names(), vec!["Camera's Log", "A \"quoted\" # name"]);
    for tail in ["[1,2", "[1,2}", "{x: [1]"] {
        assert!(Config::<NoFiles>::parse(&format!("{CONFIG}\nextra: {tail}"), Path::new(".")).is_err());
    }
}

#[test]
fn scaled_and_singular_inverses() {
    let cfg = Config::<NoFiles>::parse(
        r#"
colorspaces:
  - {name: lin}
  - {name: tiny, from_reference: !<MatrixTransform> {matrix: [1e-5,0,0, 0,1e-5,0, 0,0,1e-5]}}
  - {name: flat, from_reference: !<MatrixTransform> {matrix: [0,0,0, 0,1,0, 0,0,1]}}
"#,
        Path::new("."),
    )
    .unwrap();
    let lin = cfg.space("lin").unwrap();
    let flat = cfg.space("flat").unwrap();
    assert!(cfg.path(lin, flat).unsupported_list().is_empty());
    let inverse = cfg.path(flat, lin);
    assert!(!inverse.unsupported_list().is_empty());
    assert_eq!(inverse.apply([1.0; 3], true), [0.0, 1.0, 1.0]);
    assert!(close(cfg.convert(cfg.space("tiny").unwrap(), lin, [1e-5; 3]), [1.0; 3], 1e-9));
}

#[test]
fn reverse_diagnostics_name_a_missing_inverse() {
    let text = "colorspaces: [{name: lin}, {name: flat, from_reference: !<MatrixTransform> {matrix: [0,0,0, 0,1,0, 0,0,1]}}]";
    let cfg = Config::<NoFiles>::parse(text, Path::new(".")).unwrap();
    let (lin, flat) = (cfg.space("lin").unwrap(), cfg.space("flat").unwrap());
    let path = cfg.path(lin, flat);
    assert!(path.unsupported_list().is_empty());
    assert_eq!(path.unsupported_list_in(false), path.unsupported_list());
    // The same compiled path applied in reverse needs the singular matrix's inverse.
    let reverse = path.unsupported_list_in(true);
    assert!(reverse.iter().any(|s| s.contains("singular")), "{reverse:?}");
    let colour = [0.2, 0.4, 0.6];
    assert_eq!(path.apply(colour, false), [0.0, 0.4, 0.6]);
    assert_eq!(path.apply(colour, true), colour);
    // The opposite path carries the inverse step, so its directions swap.
    let back = cfg.path(flat, lin);
    assert_eq!(back.unsupported_list(), reverse);
    assert!(back.unsupported_list_in(true).is_empty());
}

#[test]
fn display_data_override_and_unknown_look_space() {
    let cfg = Config::<NoFiles>::parse(
        r#"
colorspaces:
  - {name: raw, isdata: true}
  - {name: lin}
  - {name: out, from_reference: !<ExponentTransform> {value: [2,2,2,1]}}
  - {name: test, to_reference: !<DisplayViewTransform> {src: raw, display: d, view: v, data_bypass: false}}
displays:
  d:
    - !<View> {name: v, colorspace: out}
    - !<View> {name: broken, colorspace: lin, looks: wrong}
looks:
  - !<Look> {name: wrong, process_space: typo, transform: !<ExponentTransform> {value: [2,2,2,1]}}
"#,
        Path::new("."),
    )
    .unwrap();
    let lin = cfg.space("lin").unwrap();
    assert_eq!(cfg.convert(cfg.space("test").unwrap(), lin, [0.5; 3]), [0.25; 3]);
    let path = cfg.display_path(lin, "d", "broken");
    assert!(!path.unsupported_list().is_empty());
    assert_eq!(path.apply([0.5; 3], false), [0.5; 3]);
}

#[test]
fn empty_groups_spend_the_traversal_budget() {
    let cfg = Config::<NoFiles>::parse(CONFIG, Path::new(".")).unwrap();
    let mut builder = Build::new(&cfg);
    builder.visits = 3;
    builder.xf(&Xf::Group(vec![Xf::Group(vec![]); 3]), false, 0);
    assert!(!builder.done().unsupported_list().is_empty());
}

#[test]
fn checked_spaces_and_unclipped_identity() {
    use space::{ACES_CCT, Xform};
    let invalid = sp("Bad", [[0.3, 0.3]; 3], D65, Tf::Linear);
    assert!(invalid.try_to_ref(true).is_none());
    assert!(Xform::try_new(&invalid, &ACES_CG).is_none());
    for s in space::SPACES {
        assert!(Xform::try_new(s, &ACES_CG).is_some());
    }
    let identity = Xform::try_new(&ACES_CCT, &ACES_CCT).expect("valid ACEScct identity");
    assert_eq!(identity.apply([2.0; 3]), [2.0; 3]);
    let mut bad_white = ACES_CG;
    bad_white.prims.as_mut().unwrap().1 = [0.3, -0.3];
    assert!(bad_white.try_to_ref(false).is_none());
    assert!(bad_white.try_to_ref(true).is_none());
}

#[test]
fn doubled_apostrophes_keep_yaml_delimiters_quoted() {
    for input in [
        "colorspaces: [{name: 'Camera''s # Log'}] # end",
        "colorspaces:\n  - name: 'Camera''s # Log' # end",
        "colorspaces: [{name: 'Camera''s [ # Log',\n    family: input}]",
    ] {
        let cfg = Config::<NoFiles>::parse(input, Path::new(".")).unwrap();
        let name = if input.contains(" [ #") { "Camera's [ # Log" } else { "Camera's # Log" };
        assert_eq!(cfg.space_names(), vec![name]);
    }
}

#[test]
fn cdl_cdata_is_text_even_when_it_contains_markup() {
    let rows = parse_cdl_xml(
        r#"<ColorCorrection id="active">
        <Description><![CDATA[<!-- <Slope>9 9 9</Slope>]]></Description>
        <!-- <Slope>3 3 3</Slope> -->
        <Slope><![CDATA[2 2 2]]></Slope>
        </ColorCorrection>"#,
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "active");
    assert_eq!(rows[0].1.slope, [2.0; 3]);
}

#[test]
fn cdl_ignores_longer_element_names() {
    let rows = parse_cdl_xml("<ColorCorrection><SlopeXYZ>9 9 9</SlopeXYZ><Slope unit='x'>2 3 4</Slope></ColorCorrection>");
    assert_eq!(rows[0].1.slope, [2., 3., 4.]);
}

#[test]
fn cdl_skips_comments_and_decodes_ids_once() {
    let rows = parse_cdl_xml(
        r#"<ColorCorrectionCollection>
      <!-- <ColorCorrection id="disabled" /> -->
      <ColorCorrection id="&#100;&#x61;y&amp;&quot;&apos;&lt;&gt;&amp;lt;">
        <!-- <Slope>3 3 3</Slope> --><Slope>2 2 2</Slope>
      </ColorCorrection>
    </ColorCorrectionCollection>"#,
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "day&\"'<>&lt;");
    assert_eq!(rows[0].1.slope, [2.0; 3]);
}

#[test]
fn flow_separators_and_document_boundaries() {
    for text in [
        r#"{colorspaces: [{"name" "lin"}]}"#,
        "colorspaces: [{name: a} {name: b}]",
        "colorspaces: [{name: a, aliases: ['x' 'y']}]",
        "roles: {scene_linear: lin}\n---\ncolorspaces: [{name: lin}]",
        "colorspaces: [{name: lin}]\n...\nroles: {scene_linear: lin}",
    ] {
        assert!(Config::<NoFiles>::parse(text, Path::new(".")).is_err(), "{text}");
    }
    let cfg = Config::<NoFiles>::parse("---\ncolorspaces: [{name: Camera's Log},] # ok\n...", Path::new(".")).unwrap();
    assert!(cfg.space("Camera's Log").is_some());
}

#[test]
fn malformed_matrix_and_offset_are_reported() {
    for body in ["matrix: [2,0,0,0,oops,0,0,0,2]", "matrix: [2,0,0,0,1,0,0,0,2,oops]", "offset: [0,NaN,0]", "matrix: []"] {
        let text = format!("colorspaces: [{{name: lin}}, {{name: bad, to_reference: !<MatrixTransform> {{{body}}}}}]");
        let cfg = Config::<NoFiles>::parse(&text, Path::new(".")).unwrap();
        let path = cfg.path(cfg.space("bad").unwrap(), cfg.space("lin").unwrap());
        assert!(!path.unsupported_list().is_empty(), "{body}");
    }
}

fn range_path(body: &str) -> Xf {
    let text = format!("colorspaces: [{{name: lin}}, {{name: test, to_reference: !<RangeTransform> {{{body}}}}}]");
    let cfg = Config::<NoFiles>::parse(&text, Path::new(".")).unwrap();
    cfg.path(cfg.space("test").unwrap(), cfg.space("lin").unwrap())
}

#[test]
fn invalid_range_bounds_are_reported() {
    for body in [
        "min_in_value: -1e308, max_in_value: 1e308, min_out_value: 0, max_out_value: 1",
        "min_in_value: 0, max_in_value: 1, min_out_value: -1e308, max_out_value: 1e308",
        "min_in_value: 1, max_in_value: 0, min_out_value: 0, max_out_value: 1",
        "min_in_value: 0, max_in_value: 1, min_out_value: 1, max_out_value: 0",
        "",
        "style: noClamp",
        "min_in_value: 0",
        "min_out_value: 0",
        "max_in_value: 1",
        "max_out_value: 1",
        "min_in_value: 0, max_out_value: 1",
        "min_in_value: 0, max_in_value: 1",
        "min_in_value: 0, min_out_value: 0, max_in_value: 1",
        "min_out_value: 0, max_in_value: 1, max_out_value: 1",
        "min_in_value: 0, min_out_value: 0.1",
        "max_in_value: 1, max_out_value: 2",
        "min_in_value: 0, direction: inverse",
        "min_in_value: 0, min_out_value: 0, max_in_value: oops",
        "min_in_value: 0, min_out_value: 0, max_out_value: []",
        "min_in_value: NaN, min_out_value: NaN",
        "min_in_value: 0, max_in_value: inf, min_out_value: 0, max_out_value: 1",
        "min_in_value: 0.5, max_in_value: 0.5, min_out_value: 0, max_out_value: 1",
    ] {
        let path = range_path(body);
        assert!(!path.unsupported_list().is_empty(), "{body}");
        assert_eq!(path.apply([-0.5, 0.5, 1.5], false), [-0.5, 0.5, 1.5], "{body}");
    }
}

#[test]
fn paired_range_bounds_clamp_and_remap() {
    for (body, expected) in [
        ("min_in_value: 0.25, min_out_value: 0.25", [0.25, 0.5, 1.5]),
        ("max_in_value: 1, max_out_value: 1", [-0.5, 0.5, 1.0]),
        ("min_in_value: 0, max_in_value: 1, min_out_value: 1, max_out_value: 3", [1.0, 2.0, 3.0]),
        ("min_in_value: 0, max_in_value: 1, min_out_value: 1, max_out_value: 3, style: noClamp", [0.0, 2.0, 4.0]),
    ] {
        let path = range_path(body);
        assert!(path.unsupported_list().is_empty(), "{body}");
        assert_eq!(path.apply([-0.5, 0.5, 1.5], false), expected, "{body}");
    }
}

/// A narrow input range far from zero: `v · scale + offset` rounds the output's quarter away.
#[test]
fn narrow_range_far_from_zero_keeps_its_output_bounds() {
    const FAR: f64 = 1e16;
    let forward = "min_in_value: 1e16, max_in_value: 10000000000000002, min_out_value: 0.25, max_out_value: 1.25";
    let inverse = "min_in_value: 0.25, max_in_value: 1.25, min_out_value: 1e16, max_out_value: 10000000000000002, direction: inverse";
    for body in [forward, inverse] {
        let clamped = range_path(body);
        assert!(clamped.unsupported_list().is_empty(), "{body}");
        assert_eq!(clamped.apply([FAR, FAR + 2.0, FAR + 4.0], false), [0.25, 1.25, 1.25], "{body}");
        assert_eq!(clamped.apply([FAR - 2.0, f64::NEG_INFINITY, f64::INFINITY], false), [0.25, 0.25, 1.25], "{body}");
        assert!(clamped.apply([f64::NAN; 3], false).iter().all(|v| v.is_nan()), "{body}");

        let open = range_path(&format!("{body}, style: noClamp"));
        assert_eq!(open.apply([FAR - 2.0, FAR + 2.0, FAR + 4.0], false), [-0.75, 1.25, 2.25], "{body}");
        assert_eq!(open.apply([f64::NEG_INFINITY, FAR, f64::INFINITY], false), [f64::NEG_INFINITY, 0.25, f64::INFINITY], "{body}");
    }
    // A wide range around zero: measuring from its far endpoint would lose small values instead.
    let wide = range_path("min_in_value: -1e16, max_in_value: 1e16, min_out_value: -3e16, max_out_value: 3e16");
    assert_eq!(wide.apply([-0.5, 0.25, 3.0], false), [-1.5, 0.75, 9.0]);
}

const CONSTANT_RANGE: &str = "min_in_value: 0, max_in_value: 1, min_out_value: 0.5, max_out_value: 0.5";

fn cdl_config(body: &str) -> Config<NoFiles> {
    let text = format!("ocio_profile_version: 2\ncolorspaces: [{{name: lin}}, {{name: test, from_reference: !<CDLTransform> {{{body}}}}}]");
    Config::<NoFiles>::parse(&text, Path::new(".")).unwrap()
}

const CDL_SOP: &str = "slope: [2, 1.5, 1], offset: [0.1, 0, -0.05], power: [1, 1.2, 0.8]";

#[test]
fn zero_saturation_cdl_maps_forward_but_has_no_inverse() {
    let colour = [0.2, 0.4, 0.6];
    let cfg = cdl_config(&format!("{CDL_SOP}, sat: 0"));
    let (lin, test) = (cfg.space("lin").unwrap(), cfg.space("test").unwrap());
    let into = cfg.path(lin, test);
    assert!(into.unsupported_list().is_empty());
    let grey = into.apply(colour, false);
    assert!(close(grey, [grey[0]; 3], 1e-12) && grey[0] > 0.0);
    // The opposite direction expands to the inverse step, which has no chroma to recover.
    let back = cfg.path(test, lin);
    assert!(!back.unsupported_list().is_empty());
    assert_eq!(back.apply(colour, false), colour);
    assert_eq!(back.apply(grey, false), grey);

    let authored = cdl_config(&format!("{CDL_SOP}, sat: 0, direction: inverse"));
    let (lin, test) = (authored.space("lin").unwrap(), authored.space("test").unwrap());
    let into = authored.path(lin, test);
    assert!(!into.unsupported_list().is_empty());
    assert_eq!(into.apply(colour, false), colour);
    let back = authored.path(test, lin);
    assert!(back.unsupported_list().is_empty());
    assert!(close(back.apply(colour, false), grey, 1e-12));

    let control = cdl_config(&format!("{CDL_SOP}, sat: 0.5"));
    let (lin, test) = (control.space("lin").unwrap(), control.space("test").unwrap());
    let (into, back) = (control.path(lin, test), control.path(test, lin));
    assert!(into.unsupported_list().is_empty() && back.unsupported_list().is_empty());
    let graded = into.apply(colour, false);
    assert!(graded != colour && graded[0] != graded[2]);
    assert!(close(back.apply(graded, false), colour, 1e-9));
}

#[test]
fn constant_range_maps_forward_but_has_no_inverse() {
    let forward = range_path(CONSTANT_RANGE);
    assert!(forward.unsupported_list().is_empty());
    assert_eq!(forward.apply([-0.5, 0.25, 1.5], false), [0.5; 3]);

    let authored = range_path(&format!("{CONSTANT_RANGE}, direction: inverse"));
    assert!(!authored.unsupported_list().is_empty());
    assert_eq!(authored.apply([0.5, 0.25, 0.75], false), [0.5, 0.25, 0.75]);

    let text = format!("colorspaces: [{{name: lin}}, {{name: test, from_reference: !<RangeTransform> {{{CONSTANT_RANGE}}}}}]");
    let cfg = Config::<NoFiles>::parse(&text, Path::new(".")).unwrap();
    let (lin, test) = (cfg.space("lin").unwrap(), cfg.space("test").unwrap());
    let into = cfg.path(lin, test);
    assert!(into.unsupported_list().is_empty());
    assert_eq!(into.apply([-0.5, 0.25, 1.5], false), [0.5; 3]);
    let back = cfg.path(test, lin);
    assert!(!back.unsupported_list().is_empty());
    assert_eq!(back.apply([0.5, 0.25, 0.75], false), [0.5, 0.25, 0.75]);
}

#[test]
fn remap_range_still_inverts() {
    let text = "colorspaces: [{name: lin}, {name: test, from_reference: !<RangeTransform> {min_in_value: 0, max_in_value: 1, min_out_value: 1, max_out_value: 3}}]";
    let cfg = Config::<NoFiles>::parse(text, Path::new(".")).unwrap();
    let back = cfg.path(cfg.space("test").unwrap(), cfg.space("lin").unwrap());
    assert!(back.unsupported_list().is_empty());
    assert_eq!(back.apply([1.0, 2.0, 3.0], false), [0.0, 0.5, 1.0]);
}

fn transform_path(xf: &str) -> Xf {
    let text = format!("colorspaces: [{{name: lin}}, {{name: test, to_reference: {xf}}}]");
    let cfg = Config::<NoFiles>::parse(&text, Path::new(".")).unwrap();
    cfg.path(cfg.space("test").unwrap(), cfg.space("lin").unwrap())
}

#[test]
fn exponent_values_keep_their_channels() {
    for (body, expected) in [("", [0.5, 0.5, 0.5]), ("value: 2", [0.25, 0.25, 0.25]), ("value: [1, 2, 3, 1]", [0.5, 0.25, 0.125])] {
        let path = transform_path(&format!("!<ExponentTransform> {{{body}}}"));
        assert!(path.unsupported_list().is_empty(), "{body}");
        assert!(close(path.apply([0.5; 3], false), expected, 1e-12), "{body}");
    }
    for body in ["value: oops", "value: []", "value: [1, oops, 3, 1]", "value: [1, NaN, 3, 1]", "value: [2, 2, 2, inf]"] {
        let path = transform_path(&format!("!<ExponentTransform> {{{body}}}"));
        assert!(!path.unsupported_list().is_empty(), "{body}");
        assert_eq!(path.apply([0.5; 3], false), [0.5; 3], "{body}");
    }
}

#[test]
fn allocation_vars_keep_their_positions() {
    // Defaults: uniform 0..1, lg2 2^-15..2^6.
    let uniform = transform_path("!<AllocationTransform> {allocation: uniform}");
    assert!(uniform.unsupported_list().is_empty());
    assert!(close(uniform.apply([0.5; 3], false), [0.5; 3], 1e-12));
    let lg2 = transform_path("!<AllocationTransform> {allocation: lg2}");
    assert!(lg2.unsupported_list().is_empty());
    assert!(close(lg2.apply([1.0; 3], false), [15.0 / 21.0; 3], 1e-12));
    for (body, input, expected) in [
        ("allocation: uniform, vars: [0, 2]", 1.0, 0.5),
        ("allocation: lg2, vars: [-8, 4]", 1.0, 8.0 / 12.0),
        ("allocation: lg2, vars: [-8, 4, 1]", 1.0, 9.0 / 12.0),
    ] {
        let path = transform_path(&format!("!<AllocationTransform> {{{body}}}"));
        assert!(path.unsupported_list().is_empty(), "{body}");
        assert!(close(path.apply([input; 3], false), [expected; 3], 1e-12), "{body}");
    }
    for body in [
        "allocation: lg2, vars: [-8, oops, 4]",
        "allocation: lg2, vars: [-8, 4, oops]",
        "allocation: uniform, vars: [oops, 0, 2]",
        "allocation: uniform, vars: [0, 2, 1]",
        "allocation: lg2, vars: [-8, 4, 1, 0]",
        "allocation: lg2, vars: [-8]",
        "allocation: uniform, vars: []",
        "allocation: uniform, vars: [0, inf]",
        "allocation: uniform, vars: 2",
    ] {
        let path = transform_path(&format!("!<AllocationTransform> {{{body}}}"));
        assert!(!path.unsupported_list().is_empty(), "{body}");
        assert_eq!(path.apply([1.0; 3], false), [1.0; 3], "{body}");
    }
}

#[test]
fn transform_body_must_be_a_mapping() {
    for (xf, expected) in [("!<ExponentTransform> {value: 2}", [0.25; 3]), ("!<ExponentTransform> {}", [0.5; 3]), ("!<GroupTransform> {}", [0.5; 3])]
    {
        let path = transform_path(xf);
        assert!(path.unsupported_list().is_empty(), "{xf}");
        assert!(close(path.apply([0.5; 3], false), expected, 1e-12), "{xf}");
    }
    let block = |body: &str| {
        let text = format!("colorspaces:\n  - name: lin\n  - name: test\n    to_reference: !<ExponentTransform>\n{body}");
        let cfg = Config::<NoFiles>::parse(&text, Path::new(".")).unwrap();
        cfg.path(cfg.space("test").unwrap(), cfg.space("lin").unwrap())
    };
    for (body, expected) in [("", [0.5; 3]), ("      value: 2\n", [0.25; 3])] {
        let path = block(body);
        assert!(path.unsupported_list().is_empty(), "{body}");
        assert!(close(path.apply([0.5; 3], false), expected, 1e-12), "{body}");
    }
    for xf in [
        "!<ExponentTransform> [2]",
        "!<MatrixTransform> [2, 0, 0, 0, 2, 0, 0, 0, 2]",
        "!<GroupTransform> [!<ExponentTransform> {value: 2}]",
        "!<CDLTransform> []",
    ] {
        let path = transform_path(xf);
        assert!(!path.unsupported_list().is_empty(), "{xf}");
        assert_eq!(path.apply([0.5; 3], false), [0.5; 3], "{xf}");
    }
    for body in ["      - 2\n", "      oops\n"] {
        let path = block(body);
        assert!(path.unsupported_list().iter().any(|s| s.contains("ExponentTransform")), "{body}");
        assert_eq!(path.apply([0.5; 3], false), [0.5; 3], "{body}");
    }
}

#[test]
fn group_children_must_be_a_list() {
    for body in ["", "children: []"] {
        let path = transform_path(&format!("!<GroupTransform> {{{body}}}"));
        assert!(path.unsupported_list().is_empty(), "{body}");
        assert_eq!(path.apply([0.5; 3], false), [0.5; 3], "{body}");
    }
    let path = transform_path("!<GroupTransform> {children: [!<ExponentTransform> {value: 2}]}");
    assert!(path.unsupported_list().is_empty());
    assert!(close(path.apply([0.5; 3], false), [0.25; 3], 1e-12));
    for body in ["children: oops", "children: {a: b}", "children: !<ExponentTransform> {value: 2}"] {
        let path = transform_path(&format!("!<GroupTransform> {{{body}}}"));
        assert!(!path.unsupported_list().is_empty(), "{body}");
        assert_eq!(path.apply([0.5; 3], false), [0.5; 3], "{body}");
    }
}

#[test]
fn look_alternatives_spend_the_resolution_budget() {
    let cfg = Config::<NoFiles>::parse(CONFIG, Path::new(".")).unwrap();
    let mut build = Build::new(&cfg);
    build.budget = 1;
    build.looks(cfg.space("lin").unwrap(), "absent|missing", 0);
    assert!(build.full);
    for spec in ["||missing", ",,missing"] {
        let mut build = Build::new(&cfg);
        build.budget = 1;
        build.looks(cfg.space("lin").unwrap(), spec, 0);
        assert!(build.full, "{spec}");
    }
}

#[test]
fn display_transform_honors_data_destination_override() {
    let cfg = Config::<NoFiles>::parse(
        r#"
colorspaces:
  - {name: lin}
  - {name: test, to_reference: !<DisplayViewTransform> {src: lin, display: d, view: v, data_bypass: false}}
display_colorspaces:
  - {name: raw, isdata: true, from_display_reference: !<ExponentTransform> {value: [2,2,2,1]}}
view_transforms:
  - !<ViewTransform> {name: vt, from_scene_reference: !<MatrixTransform> {}}
displays:
  d:
    - !<View> {name: v, view_transform: vt, display_colorspace: raw}
"#,
        Path::new("."),
    )
    .unwrap();
    let lin = cfg.space("lin").unwrap();
    assert_eq!(cfg.convert(cfg.space("test").unwrap(), lin, [0.5; 3]), [0.25; 3]);
    assert_eq!(cfg.display_path(lin, "d", "v").apply([0.5; 3], false), [0.5; 3]);
}

#[test]
fn log_affine_uses_standard_keys_before_aliases() {
    let cfg = Config::<NoFiles>::parse(
        r#"
ocio_profile_version: 2
colorspaces:
  - {name: lin}
  - name: log
    to_reference: !<LogAffineTransform> {base: 2, lin_side_slope: [2,2,2], linSideSlope: 5}
  - name: all
    to_reference: !<LogAffineTransform> {base: 2, lin_side_slope: 2, lin_side_offset: 1, log_side_slope: 3, log_side_offset: 4}
"#,
        Path::new("."),
    )
    .unwrap();
    let lin = cfg.space("lin").unwrap();
    for (name, expected) in [("log", 0.0), ("all", 7.0)] {
        let path = cfg.path(cfg.space(name).unwrap(), lin);
        assert!(path.unsupported_list().is_empty());
        assert_eq!(path.apply([0.5; 3], false), [expected; 3]);
        assert_eq!(path.apply([expected; 3], true), [0.5; 3]);
    }
}

#[test]
fn profile_one_cdl_clips_at_power_but_preserves_saturated_highlights() {
    let cfg = Config::<NoFiles>::parse(
        r#"
ocio_profile_version: 1
colorspaces:
  - {name: lin}
  - name: test
    to_reference: !<CDLTransform> {slope: [2, 2, 2], offset: [0.5, 0.5, 0.5], power: [2, 2, 2], sat: 2}
"#,
        Path::new("."),
    )
    .unwrap();
    let path = cfg.path(cfg.space("test").unwrap(), cfg.space("lin").unwrap());
    let out = path.apply([-0.5, 0.0, 0.5], false);
    let luma = 0.7152 * 0.25 + 0.0722 * 2.25;
    assert!(close(out, [-luma, 0.5 - luma, 4.5 - luma], 1e-10));
    assert!(close(path.apply(out, true), [-0.25, 0.0, 0.5], 1e-7));
}

#[test]
fn cdl_style_survives_group_compilation_in_both_directions() {
    for (version, style, clamp) in [("2", "", false), ("2.1", "style: asc", true), ("2", "style: noClamp", false), ("1", "", false)] {
        let text = format!(
            r#"
ocio_profile_version: {version}
colorspaces:
  - {{name: lin}}
  - name: test
    to_reference: !<GroupTransform> {{children: [!<CDLTransform> {{{style}}}]}}
"#
        );
        let cfg = Config::<NoFiles>::parse(&text, Path::new(".")).unwrap();
        let path = cfg.path(cfg.space("test").unwrap(), cfg.space("lin").unwrap());
        assert!(path.unsupported_list().is_empty());
        for inverse in [false, true] {
            let rgb = [-0.125, 0.5, 1.5];
            assert!(close(path.apply(rgb, inverse), if clamp { [0.0, 0.5, 1.0] } else { rgb }, 1e-10));
        }
    }
}

#[test]
fn lut_host_receives_decoded_yaml_paths() {
    #[derive(Clone, Debug)]
    struct Lut;
    impl FileTransform for Lut {
        fn load(src: &str, _: &Path, search: &[String]) -> Option<Arc<Self>> {
            assert_eq!(src, "café.cube");
            assert_eq!(search, ["café", "日", "🎞"]);
            Some(Arc::new(Lut))
        }
        fn apply(&self, rgb: [f32; 3], _: u32, _: bool, _: &str) -> [f32; 3] {
            rgb
        }
    }
    let cfg = Config::<Lut>::parse(
        r#"
search_path: ["caf\xe9", "\u65E5", "\U0001F39E"]
colorspaces:
  - {name: lin}
  - {name: test, to_reference: !<FileTransform> {src: "caf\u00e9.cube"}}
"#,
        Path::new("."),
    )
    .unwrap();
    assert!(matches!(cfg.space("test").unwrap().to_ref, Some(Xf::File { xf: Some(_), .. })));
    assert_eq!(unquote(r#""\\u00e9""#), r"\u00e9");
    assert_eq!(unquote(r"'\u00e9'"), r"\u00e9");
    assert_eq!(unquote(r#""\uD800""#), r"\uD800");
}

#[test]
fn quoted_names_and_mapping_keys_are_decoded_before_lookup() {
    let text = r#"colorspaces: [{name: "Camera\nLog\tA"}, {name: 'Camera\nLog\tA'}]"#;
    let cfg = Config::<NoFiles>::parse(text, Path::new(".")).unwrap();
    assert_eq!(cfg.space_names(), ["Camera\nLog\tA", r"Camera\nLog\tA"]);
    assert_eq!(unquote(r#""\0\a\b\v\f\r\e\ \/\\\N\_\L\P""#), "\0\x07\x08\x0b\x0c\r\x1b /\\\u{85}\u{a0}\u{2028}\u{2029}");
}

#[test]
fn duplicate_keys_cannot_silently_choose_a_grade() {
    for text in [
        "colorspaces: [{name: test, to_reference: !<ExponentTransform> {value: 1, 'value': 2}}]",
        "colorspaces:\n  - name: test\n    \"na\\u006de\": another",
        "colorspaces: [{name: a}]\ncolorspaces: [{name: b}]",
    ] {
        assert!(Config::<NoFiles>::parse(text, Path::new(".")).is_err(), "{text}");
    }
}

#[test]
fn doctype_literals_are_not_corrections() {
    let xml = r#"<!DOCTYPE ColorCorrection [
        <!-- a ]> inside a comment -->
        <!ENTITY unused "<ColorCorrection id='unused'/>">
    ]><ColorCorrection id="intended"/>"#;
    let rows = parse_cdl_xml(xml);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "intended");
}

#[test]
fn supplied_invalid_parameters_do_not_silently_select_defaults() {
    for xf in [
        "!<ExponentTransform> {direction: backwards, value: 3}",
        "!<ExponentTransform> {direction: [inverse], value: 3}",
        "!<RangeTransform> {style: noClmp, min_in_value: 0, min_out_value: 0}",
        "!<AllocationTransform> {allocation: lg3, vars: [-8, 4]}",
        "!<AllocationTransform> {allocation: uniform, vars: [0, 1e-12]}",
    ] {
        let path = transform_path(xf);
        assert!(!path.unsupported_list().is_empty(), "{xf}");
        assert_eq!(path.apply([0.5; 3], false), [0.5; 3]);
    }
    let path = transform_path("!<ExponentTransform> {direction: forward, value: 2}");
    assert!(path.unsupported_list().is_empty());
    assert_eq!(path.apply([0.5; 3], false), [0.25; 3]);
}

#[test]
fn cdl_parameters_are_validated_before_profile_dispatch() {
    for version in [1, 2] {
        for params in ["power: [1, 0, 1]", "slope: -1", "sat: -0.5"] {
            let text =
                format!("ocio_profile_version: {version}\ncolorspaces: [{{name: lin}}, {{name: test, to_reference: !<CDLTransform> {{{params}}}}}]");
            let cfg = Config::<NoFiles>::parse(&text, Path::new(".")).unwrap();
            let (report, result) = graded(&cfg, "test");
            assert!(!report.is_empty(), "{version} {params}");
            assert_eq!(result, [0.5; 3]);
        }
    }
}

#[test]
fn zero_slope_preserves_forward_cdl_and_reports_only_the_unavailable_inverse() {
    let cfg = cdl_config("slope: [0, 2, 1]");
    let (lin, test) = (cfg.space("lin").unwrap(), cfg.space("test").unwrap());
    let rgb = [0.4, 0.2, 0.3];
    let path = cfg.path(lin, test);
    assert!(path.unsupported_list().is_empty());
    assert!(close(path.apply(rgb, false), [0.0, 0.4, 0.3], 1e-12));
    assert!(!path.unsupported_list_in(true).is_empty());
    assert_eq!(path.apply(rgb, true), rgb);
    let back = cfg.path(test, lin);
    assert!(!back.unsupported_list().is_empty());
    assert_eq!(back.apply(rgb, false), rgb);
}

#[test]
fn missing_lut_cannot_hide_a_missing_process_space() {
    let cfg = Config::<Outcomes>::parse(
        r#"
colorspaces:
  - {name: lin}
  - {name: test, to_reference: !<LookTransform> {src: lin, dst: lin, looks: 'broken, shot | replacement'}}
looks:
  - !<Look> {name: broken, process_space: absent, transform: !<ExponentTransform> {value: 2}}
  - !<Look> {name: shot, process_space: lin, transform: !<FileTransform> {src: missing.cube}}
  - !<Look> {name: replacement, process_space: lin, transform: !<ExponentTransform> {value: 3}}
"#,
        Path::new("."),
    )
    .unwrap();
    let (report, result) = graded(&cfg, "test");
    assert!(report.iter().any(|s| s.contains("absent")), "{report:?}");
    assert!(report.iter().any(|s| s.contains("missing.cube")), "{report:?}");
    assert_eq!(result, [0.5; 3]);
}

#[test]
fn empty_named_view_transform_is_not_an_identity() {
    let cfg = Config::<NoFiles>::parse(
        r#"
colorspaces: [{name: lin}]
display_colorspaces: [{name: input}, {name: output}]
view_transforms:
  - !<ViewTransform> {name: empty}
displays:
  monitor:
    - !<View> {name: view, view_transform: empty, display_colorspace: output}
"#,
        Path::new("."),
    )
    .unwrap();
    let path = cfg.display_path(cfg.space("input").unwrap(), "monitor", "view");
    assert!(path.unsupported_list().iter().any(|s| s.contains("empty")));
}
