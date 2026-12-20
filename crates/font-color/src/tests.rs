use super::*;
use ttf_parser::{Face, GlyphId, RgbaColor, Transform, colr};

fn font(tables: Tables, glyph_count: u16) -> Vec<u8> {
    use write_fonts::{FontBuilder, types::Tag};
    let mut head = vec![0; 54];
    head[..4].copy_from_slice(&[0, 1, 0, 0]);
    head[12..16].copy_from_slice(&0x5f0f3cf5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    let mut hhea = vec![0; 36];
    hhea[..4].copy_from_slice(&[0, 1, 0, 0]);
    hhea[34..36].copy_from_slice(&glyph_count.to_be_bytes());
    let mut maxp = vec![0, 0, 0x50, 0];
    maxp.extend(glyph_count.to_be_bytes());
    let mut builder = FontBuilder::new();
    for (tag, bytes) in [(b"head", head), (b"hhea", hhea), (b"maxp", maxp), (b"COLR", tables.colr), (b"CPAL", tables.cpal)] {
        builder.add_raw(Tag::new(tag), bytes);
    }
    builder.build()
}

#[derive(Default)]
struct Painter {
    palette: u16,
    glyphs: Vec<GlyphId>,
    fills: Vec<(&'static str, Vec<(f32, RgbaColor)>)>,
    transforms: Vec<Transform>,
}

impl<'a> colr::Painter<'a> for Painter {
    fn outline_glyph(&mut self, glyph: GlyphId) {
        self.glyphs.push(glyph);
    }
    fn paint(&mut self, paint: colr::Paint<'a>) {
        let (kind, stops) = match paint {
            colr::Paint::Solid(color) => ("solid", vec![(0., color)]),
            colr::Paint::LinearGradient(gradient) => {
                assert_eq!((gradient.x0, gradient.y0, gradient.x1, gradient.y1, gradient.x2, gradient.y2), (0., 0., 600., 0., 0., 600.));
                ("linear", gradient.stops(self.palette, &[]).map(|s| (s.stop_offset, s.color)).collect())
            }
            colr::Paint::RadialGradient(gradient) => {
                ("radial", gradient.stops(self.palette, &[]).map(|s| (s.stop_offset, s.color)).collect())
            }
            colr::Paint::SweepGradient(gradient) => {
                ("sweep", gradient.stops(self.palette, &[]).map(|s| (s.stop_offset, s.color)).collect())
            }
        };
        self.fills.push((kind, stops));
    }
    fn push_clip(&mut self) {}
    fn push_clip_box(&mut self, _: colr::ClipBox) {}
    fn pop_clip(&mut self) {}
    fn push_layer(&mut self, _: colr::CompositeMode) {}
    fn pop_layer(&mut self) {}
    fn push_transform(&mut self, transform: Transform) {
        self.transforms.push(transform);
    }
    fn pop_transform(&mut self) {}
}

fn palettes() -> [Vec<[u8; 4]>; 2] {
    [vec![[255, 0, 0, 255], [0, 0, 255, 255]], vec![[0, 255, 0, 255], [255, 255, 0, 255]]]
}

fn gradient() -> Gradient {
    Gradient {
        extend: Extend::Reflect,
        stops: vec![
            ColorStop { offset: 16384, palette_index: 1, alpha: 8192 },
            ColorStop { offset: 0, palette_index: 0, alpha: OPAQUE },
            ColorStop { offset: 8192, palette_index: 0, alpha: OPAQUE },
            ColorStop { offset: 8192, palette_index: 1, alpha: OPAQUE },
        ],
    }
}

fn solid(glyph: u16) -> Layer {
    Layer { glyph, fill: Fill::Solid { palette_index: 1, alpha: OPAQUE }, transform: None }
}

#[test]
fn gradient_layers_paint_in_order_with_palette_stops_and_opacity() -> Result<(), String> {
    let layers = vec![
        solid(2),
        Layer { glyph: 3, fill: Fill::Linear { points: [[0, 0], [600, 0], [0, 600]], gradient: gradient() }, transform: None },
        Layer { glyph: 4, fill: Fill::Radial { centers: [[300, 300]; 2], radii: [0, 300], gradient: gradient() }, transform: Some([65536, 0, 0, 32768, 0, 0]) },
        Layer { glyph: 5, fill: Fill::Sweep { center: [300, 300], angles: [-16384, 16384], gradient: gradient() }, transform: None },
    ];
    let tables = encode(7, &[Glyph { base: 6, layers: vec![solid(2)] }, Glyph { base: 1, layers }], &palettes(), 100_000)?;
    assert_eq!(&tables.colr[..2], &[0, 1]);
    let bytes = font(tables, 7);
    let face = Face::parse(&bytes, 0).map_err(|error| error.to_string())?;
    for palette in 0..2 {
        let mut painter = Painter { palette, ..Default::default() };
        face.paint_color_glyph(GlyphId(1), palette, RgbaColor::new(0, 0, 0, 255), &mut painter).ok_or("Missing color glyph")?;
        assert_eq!(painter.glyphs, [GlyphId(2), GlyphId(3), GlyphId(4), GlyphId(5)]);
        assert_eq!(painter.fills.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(), ["solid", "linear", "radial", "sweep"]);
        for (_, stops) in &painter.fills[1..] {
            assert_eq!(stops.iter().map(|(offset, _)| *offset).collect::<Vec<_>>(), [0., 0.5, 0.5, 1.]);
            let [r, g, b, _] = palettes()[usize::from(palette)][0];
            assert_eq!(stops[0].1, RgbaColor::new(r, g, b, 255));
            assert!((127..=128).contains(&stops[3].1.alpha));
            assert_ne!(stops[1].1, stops[2].1);
        }
        assert!(!painter.transforms.is_empty());
        let mut painter = Painter { palette, ..Default::default() };
        face.paint_color_glyph(GlyphId(6), palette, RgbaColor::new(0, 0, 0, 255), &mut painter).ok_or("Missing version 0 glyph")?;
        let [r, g, b, a] = palettes()[usize::from(palette)][1];
        assert_eq!(painter.fills, [("solid", vec![(0., RgbaColor::new(r, g, b, a))])]);
    }
    Ok(())
}

#[test]
fn plain_color_layers_stay_version_zero() -> Result<(), String> {
    let tables = encode(3, &[Glyph { base: 1, layers: vec![solid(2)] }], &palettes(), 100_000)?;
    assert_eq!(&tables.colr[..2], &[0, 0]);
    Ok(())
}

#[test]
fn invalid_geometry_palette_and_byte_limit_are_rejected() {
    let glyph = |fill| Glyph { base: 1, layers: vec![Layer { glyph: 2, fill, transform: None }] };
    let bad_palette = glyph(Fill::Solid { palette_index: 20, alpha: OPAQUE });
    assert!(encode(3, &[bad_palette], &palettes(), 100_000).is_err());
    let bad_geometry = glyph(Fill::Linear { points: [[0, 0], [600, 0], [500, 0]], gradient: gradient() });
    assert!(encode(3, &[bad_geometry], &palettes(), 100_000).is_err());
    let bad_opacity = glyph(Fill::Solid { palette_index: 0, alpha: OPAQUE + 1 });
    assert!(encode(3, &[bad_opacity], &palettes(), 100_000).is_err());
    assert!(encode(3, &[Glyph { base: 1, layers: vec![solid(3)] }], &palettes(), 100_000).is_err());
    assert!(encode(3, &[Glyph { base: 1, layers: vec![solid(2)] }], &palettes(), 4).is_err());
}

#[test]
fn more_than_255_gradient_layers_keep_their_paint_order() -> Result<(), String> {
    let mut layers = vec![solid(2); 260];
    layers[258] = Layer {
        glyph: 3,
        fill: Fill::Linear { points: [[0, 0], [600, 0], [0, 600]], gradient: gradient() },
        transform: None,
    };
    let bytes = font(encode(4, &[Glyph { base: 1, layers }], &palettes(), 100_000)?, 4);
    let face = Face::parse(&bytes, 0).map_err(|error| error.to_string())?;
    let mut painter = Painter::default();
    face.paint_color_glyph(GlyphId(1), 0, RgbaColor::new(0, 0, 0, 255), &mut painter).ok_or("Missing color layer graph")?;
    assert_eq!(painter.fills.len(), 260);
    assert_eq!(painter.fills[258].0, "linear");
    assert_eq!(painter.glyphs[258], GlyphId(3));
    assert_eq!(painter.fills[259].0, "solid");
    Ok(())
}
