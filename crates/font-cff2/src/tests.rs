use super::*;
use ttf_parser::{Face, GlyphId, OutlineBuilder, Tag};

#[derive(Default)]
struct Outline(Vec<Vec<f32>>);

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push(vec![x, y]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push(vec![x, y]);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.push(vec![x1, y1, x, y]);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.push(vec![x1, y1, x2, y2, x, y]);
    }
    fn close(&mut self) {}
}

fn region() -> Vec<AxisRegion> {
    vec![AxisRegion { start: 0, peak: 16384, end: 16384 }]
}

fn glyph() -> Glyph {
    Glyph {
        outline: vec![
            CubicCommand::Move([50, 0]),
            CubicCommand::Line([200, 0]),
            CubicCommand::Curve([240, 200, 260, 300, 50, 500]),
            CubicCommand::Line([50, 0]),
        ],
        variations: vec![GlyphVariation {
            region: 0,
            outline_deltas: vec![
                CubicCommand::Move([20, 0]),
                CubicCommand::Line([80, 0]),
                CubicCommand::Curve([80, 0, 100, 0, 20, 0]),
                CubicCommand::Line([20, 0]),
            ],
            advance_delta: 100,
            left_bearing_delta: 20,
            right_bearing_delta: 20,
        }],
    }
}

fn font(tables: Tables, glyph_count: u16) -> Vec<u8> {
    use write_fonts::FontBuilder;
    use write_fonts::tables::cmap::Cmap;
    use write_fonts::types::{GlyphId as WriteGlyphId, Tag};

    let mut head = vec![0; 54];
    head[..4].copy_from_slice(&[0, 1, 0, 0]);
    head[12..16].copy_from_slice(&0x5f0f3cf5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    let mut hhea = vec![0; 36];
    hhea[..4].copy_from_slice(&[0, 1, 0, 0]);
    hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
    hhea[34..36].copy_from_slice(&glyph_count.to_be_bytes());
    let mut hmtx = Vec::new();
    for _ in 0..glyph_count {
        hmtx.extend(400u16.to_be_bytes());
        hmtx.extend(50i16.to_be_bytes());
    }
    let mut maxp = vec![0, 0, 0x50, 0];
    maxp.extend(glyph_count.to_be_bytes());
    let mut fvar = vec![0, 1, 0, 0, 0, 16, 0, 2, 0, 1, 0, 20, 0, 0, 0, 8];
    fvar.extend(b"wght");
    for value in [400i32, 400, 900] {
        fvar.extend((value << 16).to_be_bytes());
    }
    fvar.extend([0, 0, 1, 0]);
    let mut builder = FontBuilder::new();
    builder.add_table(&Cmap::from_mappings([('A', WriteGlyphId::new(1))]).unwrap()).unwrap();
    for (tag, data) in
        [(b"head", head), (b"hhea", hhea), (b"hmtx", hmtx), (b"maxp", maxp), (b"fvar", fvar), (b"CFF2", tables.cff2), (b"HVAR", tables.hvar)]
    {
        builder.add_raw(Tag::new(tag), data);
    }
    builder.build()
}

#[test]
fn variable_cubic_and_metrics_interpolate_at_default_middle_and_peak() -> Result<(), String> {
    let tables = encode(1, &[region()], &[Glyph::default(), glyph()], 1_000_000)?;
    let bytes = font(tables, 2);
    let mut face = Face::parse(&bytes, 0).map_err(|error| error.to_string())?;
    assert!(face.is_variable());
    assert!(face.tables().cff2.is_some());
    for (weight, advance, bearing, x) in [(400., 400, 50, 200.), (650., 450, 60, 240.), (900., 500, 70, 280.)] {
        assert!(face.set_variation(Tag::from_bytes(b"wght"), weight).is_some());
        let mut outline = Outline::default();
        assert!(face.outline_glyph(GlyphId(1), &mut outline).is_some());
        assert_eq!(outline.0[1], [x, 0.]);
        assert_eq!(face.glyph_hor_advance(GlyphId(1)), Some(advance));
        assert_eq!(face.glyph_hor_side_bearing(GlyphId(1)), Some(bearing));
        let mut shaper = rustybuzz::Face::from_slice(&bytes, 0).ok_or("The shaping engine could not read CFF2.")?;
        shaper.set_variations(&[rustybuzz::Variation { tag: rustybuzz::ttf_parser::Tag::from_bytes(b"wght"), value: weight }]);
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str("A");
        let shaped = rustybuzz::shape(&shaper, &[], buffer);
        assert_eq!(shaped.glyph_infos()[0].glyph_id, 1);
        assert_eq!(shaped.glyph_positions()[0].x_advance, i32::from(advance));
    }
    Ok(())
}

#[test]
fn advance_only_hvar_leaves_changing_outline_extrema_to_the_rasterizer() -> Result<(), String> {
    let triangle = Glyph {
        outline: vec![CubicCommand::Move([0, 0]), CubicCommand::Line([-100, 1000]), CubicCommand::Line([200, 0])],
        variations: vec![GlyphVariation {
            region: 0,
            outline_deltas: vec![CubicCommand::Move([0, 0]), CubicCommand::Line([213, 0]), CubicCommand::Line([0, 0])],
            advance_delta: 100,
            left_bearing_delta: 100,
            right_bearing_delta: 100,
        }],
    };
    let tables = encode_advance_only(1, &[region()], &[Glyph::default(), triangle], 1_000_000)?;
    // HVAR's optional left and right side-bearing mapping offsets must be null.
    assert_eq!(&tables.hvar[12..20], &[0; 8]);
    let bytes = font(tables, 2);
    let mut face = Face::parse(&bytes, 0).map_err(|error| error.to_string())?;
    for (weight, left, advance) in [(400., -100, 400), (650., 0, 450), (900., 0, 500)] {
        face.set_variation(Tag::from_bytes(b"wght"), weight).ok_or("Missing weight axis")?;
        assert_eq!(face.glyph_bounding_box(GlyphId(1)).map(|bounds| bounds.x_min), Some(left));
        assert_eq!(face.glyph_hor_advance(GlyphId(1)), Some(advance));
    }
    Ok(())
}

#[test]
fn glyph_specific_regions_and_empty_metric_only_glyphs() -> Result<(), String> {
    let regions = [vec![AxisRegion { start: 0, peak: 8192, end: 16384 }], vec![AxisRegion { start: 8192, peak: 16384, end: 16384 }]];
    let first = glyph();
    let mut second = glyph();
    second.variations[0].region = 1;
    let space = Glyph {
        outline: Vec::new(),
        variations: vec![GlyphVariation { region: 1, outline_deltas: Vec::new(), advance_delta: 50, left_bearing_delta: 0, right_bearing_delta: 50 }],
    };
    let bytes = font(encode(1, &regions, &[Glyph::default(), first, second, space], 1_000_000)?, 4);
    let mut face = Face::parse(&bytes, 0).map_err(|error| error.to_string())?;
    assert!(face.set_variation(Tag::from_bytes(b"wght"), 900.).is_some());
    let mut first = Outline::default();
    let mut second = Outline::default();
    assert!(face.outline_glyph(GlyphId(1), &mut first).is_some());
    assert!(face.outline_glyph(GlyphId(2), &mut second).is_some());
    assert_eq!(first.0[1], [200., 0.]);
    assert_eq!(second.0[1], [280., 0.]);
    assert_eq!(face.glyph_hor_advance(GlyphId(1)), Some(400));
    assert_eq!(face.glyph_hor_advance(GlyphId(2)), Some(500));
    assert_eq!(face.glyph_hor_advance(GlyphId(3)), Some(450));
    assert!(face.outline_glyph(GlyphId(3), &mut Outline::default()).is_none());
    Ok(())
}

#[test]
fn invalid_topology_regions_and_coordinate_ranges_are_rejected() {
    let mut invalid = glyph();
    invalid.variations[0].outline_deltas.remove(0);
    assert!(encode(1, &[region()], &[invalid], 1_000_000).is_err());
    let mut invalid = glyph();
    invalid.variations[0].outline_deltas[0] = CubicCommand::Line([0, 0]);
    assert!(encode(1, &[region()], &[invalid], 1_000_000).is_err());
    let mut invalid = glyph();
    invalid.variations.push(invalid.variations[0].clone());
    assert!(encode(1, &[region()], &[invalid], 1_000_000).is_err());
    assert!(encode(1, &[vec![AxisRegion { start: 1, peak: 0, end: 2 }]], &[glyph()], 1_000_000).is_err());
    let overflow = Glyph { outline: vec![CubicCommand::Move([i16::MIN, 0]), CubicCommand::Line([i16::MAX, 0])], variations: Vec::new() };
    assert!(encode(1, &[region()], &[overflow], 1_000_000).is_err());
    assert!(encode(1, &[region()], &[glyph()], 10).is_err());
}

#[test]
fn multiple_region_operands_interpolate_together() -> Result<(), String> {
    let regions = [vec![AxisRegion { start: 0, peak: 8192, end: 16384 }], vec![AxisRegion { start: 8192, peak: 16384, end: 16384 }]];
    let mut variable = glyph();
    let mut second = variable.variations[0].clone();
    second.region = 1;
    second.outline_deltas[1] = CubicCommand::Line([40, 0]);
    second.advance_delta = 60;
    variable.variations.push(second);
    let bytes = font(encode(1, &regions, &[Glyph::default(), variable], 1_000_000)?, 2);
    let mut face = Face::parse(&bytes, 0).map_err(|error| error.to_string())?;
    for (weight, x, advance) in [(650., 280., 500), (775., 260., 480), (900., 240., 460)] {
        assert!(face.set_variation(Tag::from_bytes(b"wght"), weight).is_some());
        let mut outline = Outline::default();
        assert!(face.outline_glyph(GlyphId(1), &mut outline).is_some());
        assert_eq!(outline.0[1], [x, 0.]);
        assert_eq!(face.glyph_hor_advance(GlyphId(1)), Some(advance));
    }
    Ok(())
}

#[test]
fn metric_word_counts_cannot_set_the_long_word_flag() {
    let axis = |peak| AxisRegion { start: 0, peak, end: 16384 };
    let regions: Vec<_> = (0..32769).map(|index| vec![axis((index / 16384 + 1) as i16), axis((index % 16384 + 1) as i16)]).collect();
    for metric in 0..3 {
        let glyph = |count, delta| Glyph {
            outline: Vec::new(),
            variations: (0..count)
                .map(|index| GlyphVariation {
                    region: index as u16,
                    outline_deltas: Vec::new(),
                    advance_delta: if metric == 0 { delta } else { 0 },
                    left_bearing_delta: if metric == 1 { delta } else { 0 },
                    right_bearing_delta: if metric == 2 { delta } else { 0 },
                })
                .collect(),
        };
        assert!(encode(2, &regions, &[Glyph::default(), glyph(32767, 128)], 2_000_000).is_ok());
        assert!(encode(2, &regions, &[Glyph::default(), glyph(32769, 1)], 2_000_000).is_ok());
        assert!(encode(2, &regions, &[Glyph::default(), glyph(32769, 128)], 2_000_000).is_err(), "metric {metric}");
    }
}
