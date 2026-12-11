//! Strategy overrides and the sweep/raster settings they carry.

use craft_stencilcraft_document::{
    DitherMethod, DocError, Document, Layer, Operation, OperationKind, OperationSettings, RasterImage, RasterMode, RasterSettings, Strategy,
    SweepSettings,
};

const GOLDEN: &str = r#"{
  "board": {
    "height_mm": 150.0,
    "width_mm": 100.0
  },
  "images": [],
  "kerf": {
    "apply_to_exports": false,
    "width_mm": 0.0
  },
  "layers": [
    {
      "members": [
        1
      ],
      "name": "cut",
      "visible": true
    },
    {
      "name": "engrave",
      "visible": true
    }
  ],
  "next-shape-id": 2,
  "operations": [
    {
      "id": 1,
      "kind": "cut",
      "members": [
        1
      ],
      "name": "cut",
      "settings": {
        "deboss": false,
        "focus_mm": 0.0,
        "kerf_mm": 0.0,
        "passes": 1,
        "power": 0.0,
        "punch_diameter_mm": null,
        "speed_mm_per_min": 0.0,
        "tabs": [],
        "tip": null
      },
      "visible": true
    },
    {
      "id": 2,
      "kind": "engrave",
      "members": [
        1
      ],
      "name": "engrave",
      "settings": {
        "deboss": false,
        "focus_mm": 0.0,
        "kerf_mm": 0.0,
        "passes": 1,
        "power": 0.0,
        "punch_diameter_mm": null,
        "speed_mm_per_min": 0.0,
        "tabs": [],
        "tip": null
      },
      "visible": true
    }
  ],
  "shapes": [
    {
      "id": 1,
      "path": [
        {
          "MoveTo": {
            "x": 0.0,
            "y": 0.0
          }
        },
        {
          "LineTo": {
            "x": 10.0,
            "y": 0.0
          }
        },
        {
          "LineTo": {
            "x": 10.0,
            "y": 10.0
          }
        },
        {
          "LineTo": {
            "x": 0.0,
            "y": 10.0
          }
        },
        "ClosePath"
      ]
    }
  ],
  "stencilcraft": {
    "name": "stencilcraft",
    "version": 2
  }
}"#;

fn op(id: u64, name: &str, kind: OperationKind) -> Operation {
    Operation {
        id,
        name: name.to_string(),
        kind,
        settings: OperationSettings::default(),
        color: None,
        visible: true,
        locked: false,
        members: Vec::new(),
        icon: None,
    }
}

fn image() -> RasterImage {
    RasterImage {
        id: 0,
        name: "image".to_string(),
        x_mm: 0.0,
        y_mm: 0.0,
        width_mm: 10.0,
        height_mm: 10.0,
        rotation_deg: 0.0,
        width_px: 1,
        height_px: 1,
        png_base64: "x".into(),
        original_png_base64: None,
    }
}

fn all_kinds() -> [OperationKind; 10] {
    [
        OperationKind::Cut,
        OperationKind::KissCut,
        OperationKind::DieCut,
        OperationKind::Draw,
        OperationKind::Score,
        OperationKind::Engrave,
        OperationKind::Perforate,
        OperationKind::PrintThenCut,
        OperationKind::Punch,
        OperationKind::Guide,
    ]
}

#[test]
fn strategy_older_document_loads_and_saves_unchanged() -> Result<(), Box<dyn std::error::Error>> {
    let doc = Document::load_json(GOLDEN)?;
    assert_eq!(doc.save_json()?, GOLDEN, "a document without the new fields saves byte-for-byte");
    assert_eq!(doc.operations[0].effective_strategy(), Strategy::Line);
    assert_eq!(doc.operations[1].effective_strategy(), Strategy::Fill);
    Ok(())
}

#[test]
fn strategy_settings_round_trip() -> Result<(), Box<dyn std::error::Error>> {
    let mut doc = Document { layers: vec![Layer::new("engrave")], ..Document::default() };
    let mut sweep = op(1, "sweep", OperationKind::Engrave);
    sweep.settings.strategy = Some(Strategy::Fill);
    sweep.settings.fill = Some(SweepSettings {
        line_interval_mm: 0.25,
        angle_deg: 30.0,
        bidirectional: false,
        overscan_mm: 1.5,
        cross_hatch: true,
        flatten_tolerance_mm: 0.02,
    });
    let mut raster = op(2, "raster", OperationKind::Engrave);
    raster.settings.strategy = Some(Strategy::Raster);
    raster.settings.raster = Some(RasterSettings {
        line_interval_mm: 0.2,
        mode: RasterMode::Dither,
        threshold: 64,
        min_power_pct: 10.0,
        max_power_pct: 90.0,
        invert: true,
        scan_angle_deg: 90.0,
        bidirectional: false,
        overscan_mm: 3.0,
        dither: DitherMethod::ErrorDiffusion,
    });
    doc.operations = vec![sweep, raster];
    let back = Document::load_json(&doc.save_json()?)?;
    assert_eq!(back.operations, doc.operations);
    Ok(())
}

#[test]
fn strategy_override_only_on_engrave() {
    for kind in all_kinds() {
        for strategy in [Strategy::Fill, Strategy::Raster] {
            let mut candidate = op(1, "op", kind);
            candidate.settings.strategy = Some(strategy);
            let result = candidate.validate();
            if kind == OperationKind::Engrave {
                assert!(result.is_ok(), "{kind:?} accepts {strategy:?}: {result:?}");
            } else {
                assert!(matches!(result, Err(DocError::Model(_))), "{kind:?} rejects {strategy:?}");
            }
        }
    }

    let mut line = op(1, "engrave", OperationKind::Engrave);
    line.settings.strategy = Some(Strategy::Line);
    assert!(line.validate().is_err(), "engrave only overrides to fill or raster");

    let mut cut_fill = op(1, "cut", OperationKind::Cut);
    cut_fill.settings.fill = Some(SweepSettings::default());
    assert!(cut_fill.validate().is_err(), "fill settings are not a Cut concern");

    let mut fill = op(1, "engrave", OperationKind::Engrave);
    fill.settings.fill = Some(SweepSettings::default());
    assert!(fill.validate().is_ok(), "unset strategy keeps the engrave default Fill");

    let mut mismatched = op(1, "engrave", OperationKind::Engrave);
    mismatched.settings.strategy = Some(Strategy::Raster);
    mismatched.settings.fill = Some(SweepSettings::default());
    assert!(mismatched.validate().is_ok(), "an inactive strategy block is kept for a later switch back");

    let mut raster = op(1, "engrave", OperationKind::Engrave);
    raster.settings.raster = Some(RasterSettings::default());
    assert!(raster.validate().is_ok(), "raster settings on an Engrave are valid before the strategy is chosen");
    raster.settings.strategy = Some(Strategy::Raster);
    assert!(raster.validate().is_ok(), "raster settings match a Raster override");
}

#[test]
fn strategy_switch_keeps_the_inactive_block() {
    let mut both = op(1, "engrave", OperationKind::Engrave);
    both.settings.strategy = Some(Strategy::Fill);
    both.settings.fill = Some(SweepSettings::default());
    both.settings.raster = Some(RasterSettings::default());
    assert!(both.validate().is_ok(), "both blocks may be stored");

    both.settings.strategy = Some(Strategy::Raster);
    assert!(both.validate().is_ok(), "switching to Raster still validates");
    assert!(both.settings.fill.is_some(), "switching keeps the Fill block for a switch back");

    both.settings.strategy = Some(Strategy::Fill);
    assert!(both.validate().is_ok(), "switching back validates");
    assert!(both.settings.raster.is_some(), "switching back keeps the Raster block");
}

#[test]
fn strategy_params_are_range_checked() {
    let sweep_cases = [
        SweepSettings { line_interval_mm: 0.001, ..SweepSettings::default() },
        SweepSettings { line_interval_mm: 11.0, ..SweepSettings::default() },
        SweepSettings { line_interval_mm: f64::NAN, ..SweepSettings::default() },
        SweepSettings { angle_deg: 361.0, ..SweepSettings::default() },
        SweepSettings { angle_deg: f64::INFINITY, ..SweepSettings::default() },
        SweepSettings { overscan_mm: -1.0, ..SweepSettings::default() },
        SweepSettings { flatten_tolerance_mm: 0.0, ..SweepSettings::default() },
    ];
    for sweep in sweep_cases {
        assert!(matches!(sweep.validate(), Err(DocError::Model(_))), "{sweep:?}");
    }

    let raster_cases = [
        RasterSettings { line_interval_mm: 0.01, ..RasterSettings::default() },
        RasterSettings { line_interval_mm: 6.0, ..RasterSettings::default() },
        RasterSettings { min_power_pct: 120.0, ..RasterSettings::default() },
        RasterSettings { max_power_pct: -1.0, ..RasterSettings::default() },
        RasterSettings { min_power_pct: 80.0, max_power_pct: 20.0, ..RasterSettings::default() },
        RasterSettings { scan_angle_deg: 45.0, ..RasterSettings::default() },
        RasterSettings { overscan_mm: f64::NAN, ..RasterSettings::default() },
    ];
    for raster in raster_cases {
        assert!(matches!(raster.validate(), Err(DocError::Model(_))), "{raster:?}");
    }
}

#[test]
fn strategy_any_operation_holds_shapes_and_images() -> Result<(), Box<dyn std::error::Error>> {
    let mut doc = Document { layers: vec![Layer::new("engrave")], ..Document::default() };
    let image_id = doc.push_image(image())?;
    let mut path = kurbo::BezPath::new();
    path.move_to(kurbo::Point::new(0.0, 0.0));
    path.line_to(kurbo::Point::new(2.0, 0.0));
    path.line_to(kurbo::Point::new(2.0, 2.0));
    path.close_path();
    let shape_id = doc.push_shape(0, path)?.id;
    let mut raster = op(1, "raster", OperationKind::Engrave);
    raster.settings.strategy = Some(Strategy::Raster);
    raster.settings.raster = Some(RasterSettings::default());
    raster.members = vec![image_id, shape_id];
    doc.operations = vec![raster];
    doc.validate_model()?;

    let mut cut = op(1, "cut", OperationKind::Cut);
    cut.members = vec![image_id];
    doc.operations = vec![cut];
    doc.validate_model()?;

    let mut missing = op(1, "fill", OperationKind::Engrave);
    missing.members = vec![shape_id + image_id + 100];
    doc.operations = vec![missing];
    assert!(doc.validate_model().is_err(), "a member must name a live shape or image");
    Ok(())
}

#[test]
fn strategy_raster_members_prune_with_the_object_they_name() -> Result<(), Box<dyn std::error::Error>> {
    let mut doc = Document { layers: vec![Layer::new("engrave")], ..Document::default() };
    let image_id = doc.push_image(image())?;
    let mut path = kurbo::BezPath::new();
    path.move_to(kurbo::Point::new(0.0, 0.0));
    path.line_to(kurbo::Point::new(2.0, 0.0));
    path.line_to(kurbo::Point::new(2.0, 2.0));
    path.close_path();
    let shape_id = doc.push_shape(0, path)?.id;
    let mut raster = op(1, "raster", OperationKind::Engrave);
    raster.settings.strategy = Some(Strategy::Raster);
    raster.settings.raster = Some(RasterSettings::default());
    raster.members = vec![image_id, shape_id];
    doc.operations = vec![raster];
    doc.images.clear();
    doc.prune_members();
    assert_eq!(doc.operations[0].members, vec![shape_id], "the stale image is dropped and the live shape stays");
    doc.shapes.clear();
    doc.prune_members();
    assert!(doc.operations[0].members.is_empty(), "a member that names nothing is dropped");
    doc.save_json()?;
    Ok(())
}

#[test]
fn strategy_membership_is_geometry_not_a_strategy_decision() -> Result<(), Box<dyn std::error::Error>> {
    let mut doc = Document { layers: vec![Layer::new("engrave")], ..Document::default() };
    let image_id = doc.push_image(image())?;
    let shape_id = doc.push_shape(0, kurbo::BezPath::new())?.id;
    let mut engrave = op(7, "engrave", OperationKind::Engrave);
    engrave.members = vec![shape_id, image_id];
    doc.operations = vec![engrave];

    let raster = OperationSettings { strategy: Some(Strategy::Raster), ..OperationSettings::default() };
    assert!(doc.incompatible_members(7, &raster).is_empty(), "a Raster operation takes shapes as well as images");
    assert!(
        doc.incompatible_members(7, &OperationSettings::default()).is_empty(),
        "a shape strategy takes images too: the strategy decides what it burns"
    );
    assert!(doc.incompatible_members(99, &raster).is_empty(), "unknown operations have no members");
    Ok(())
}

#[test]
fn strategy_production_sequence_skips_images_for_shape_queries() -> Result<(), Box<dyn std::error::Error>> {
    let mut doc = Document { layers: vec![Layer::new("engrave")], ..Document::default() };
    let image_id = doc.push_image(image())?;
    let mut raster = op(1, "raster", OperationKind::Engrave);
    raster.settings.strategy = Some(Strategy::Raster);
    raster.settings.raster = Some(RasterSettings::default());
    raster.members = vec![image_id];
    doc.operations = vec![raster];
    assert!(doc.operation_of_shape(image_id).is_none());
    let back = Document::load_json(&doc.save_json()?)?;
    assert_eq!(back.operations[0].members, vec![image_id]);
    Ok(())
}
