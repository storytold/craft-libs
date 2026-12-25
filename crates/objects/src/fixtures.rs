//! Sample payloads for tests, here and in the apps.
//!
//! [`vector`] covers every version 1.0 feature; [`VECTOR_V1_0`] is it encoded by version 1.0.
//! One of its nodes lists a requirement no reader knows, so decoding draws that node as its
//! fallback: a reader that decodes [`VECTOR_V1_0`] to [`vector_decoded`] reads version 1.0. Every
//! number in the samples is exact in binary, so they compare equal after a round trip through JSON.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use kurbo::{Affine, Point, Rect, Size};

use crate::model::{
    Align, Anchor, AnchorKind, Arrowhead, ArrowheadShape, Arrowheads, BlendMode, Cap, Caps, CellBorders, CellFormat, CellFormatId, CharAttrs,
    CharStyle, CharStyleId, ClipMode, ClipPath, Colour, ColourSpace, Direction, Fallback, FillRule, FirstBaseline, Font, FontId, Frame, Generator,
    Gradient, GradientShape, Group, HeightRule, Image, ImageLink, Insets, Join, Kerning, Leading, Node, NodeId, NodeKind, Paint, ParaAttrs,
    ParaStyle, ParaStyleId, Paragraph, Path, Payload, Position, Profile, ProfileId, Run, Slope, Solid, Source, Stop, Story, StoryId, Stroke, SubPath,
    Swatch, SwatchId, TabAlign, TabStop, Table, TableRow, Tag, Text, TextAlign, VerticalAlign,
};

/// [`vector`] encoded by craft-objects version 1.0 (`fixtures/v1.0-sample.craftobjects`).
pub const VECTOR_V1_0: &[u8] = include_bytes!("../fixtures/v1.0-sample.craftobjects");

/// A 2 × 2 RGBA PNG (red, navy, blue, off-white), made for these fixtures.
pub const PNG_2X2: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02,
    0x08, 0x06, 0x00, 0x00, 0x00, 0x72, 0xb6, 0x0d, 0x24, 0x00, 0x00, 0x00, 0x1b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x78, 0x66, 0xe9, 0xf6,
    0x5f, 0xd6, 0x34, 0xfc, 0x3f, 0x83, 0x6b, 0xf5, 0xdc, 0xff, 0x1f, 0x7f, 0xbd, 0xfb, 0x0f, 0x00, 0x4e, 0x57, 0x0a, 0x41, 0x2d, 0xde, 0xaf, 0xa0,
    0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// A 1 × 1 gray RGBA PNG, made for these fixtures.
pub const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
    0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x68, 0x68, 0x68, 0xf8,
    0x0f, 0x00, 0x05, 0x84, 0x02, 0x80, 0x53, 0x93, 0x74, 0x36, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// Every sample, by name.
pub fn all() -> Vec<(&'static str, Payload)> {
    vec![("minimal", minimal()), ("vector", vector())]
}

fn generator() -> Generator {
    Generator { app: "craft-objects fixtures".into(), version: "1.0".into() }
}

fn rgb(r: f64, g: f64, b: f64) -> Colour {
    Colour { space: ColourSpace::Rgb, components: vec![r, g, b], profile: None, spot: None }
}

fn solid(colour: Colour) -> Paint {
    Paint::Solid(Solid { colour, opacity: 1.0, swatch: None, tint: None })
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> SubPath {
    SubPath::new([(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Anchor::corner(Point::new(x, y))).to_vec(), true)
}

fn path(id: u32, subpaths: Vec<SubPath>, fills: Vec<Paint>, strokes: Vec<Stroke>) -> Node {
    Node::new(NodeId(id), NodeKind::Path(Path { subpaths, fill_rule: FillRule::NonZero, fills, strokes }))
}

fn group(id: u32, children: Vec<Node>) -> Node {
    Node::new(NodeId(id), NodeKind::Group(Group { children, ..Group::default() }))
}

/// One filled rectangle and nothing else.
pub fn minimal() -> Payload {
    let mut payload = Payload::new(generator());
    payload.nodes.push(path(1, vec![rect(0.0, 0.0, 100.0, 50.0)], vec![solid(rgb(0.25, 0.5, 0.75))], vec![]));
    payload
}

/// A smooth closed subpath: four smooth anchors round a centre.
fn blob(cx: f64, cy: f64, r: f64) -> SubPath {
    let k = r * 0.5;
    let anchor = |px: f64, py: f64, dx: f64, dy: f64| Anchor {
        p: Point::new(px, py),
        h_in: Point::new(px - dx, py - dy),
        h_out: Point::new(px + dx, py + dy),
        kind: AnchorKind::Smooth,
    };
    SubPath::new(vec![anchor(cx, cy - r, k, 0.0), anchor(cx + r, cy, 0.0, k), anchor(cx, cy + r, -k, 0.0), anchor(cx - r, cy, 0.0, -k)], true)
}

fn cmyk(c: f64, m: f64, y: f64, k: f64) -> Colour {
    Colour { space: ColourSpace::Cmyk, components: vec![c, m, y, k], profile: Some(ProfileId(0)), spot: None }
}

fn lab(l: f64, a: f64, b: f64) -> Colour {
    Colour { space: ColourSpace::Lab, components: vec![l, a, b], profile: None, spot: None }
}

fn sunset() -> Gradient {
    Gradient {
        shape: GradientShape::Linear,
        stops: vec![
            Stop { offset: 0.0, colour: rgb(1.0, 0.75, 0.25), opacity: 1.0, midpoint: 0.25 },
            Stop { offset: 1.0, colour: rgb(0.5, 0.125, 0.375), opacity: 0.5, midpoint: 0.5 },
        ],
        start: Point::new(0.0, 0.0),
        end: Point::new(80.0, 0.0),
        focal: None,
        swatch: Some(SwatchId(2)),
        transform: None,
    }
}

fn swatches() -> Vec<Swatch> {
    let spot = Colour { spot: Some("Spot Orange".into()), ..cmyk(0.0, 0.5, 1.0, 0.0) };
    vec![
        Swatch { name: "Brand Red".into(), paint: solid(rgb(0.875, 0.125, 0.25)), global: true, spot: false },
        Swatch { name: "Spot Orange".into(), paint: solid(spot), global: true, spot: true },
        Swatch { name: "Sunset".into(), paint: Paint::Gradient(sunset()), global: false, spot: false },
    ]
}

fn fonts() -> Vec<Font> {
    vec![
        Font {
            postscript_name: Some("ExampleSans-Bold".into()),
            family: "Example Sans".into(),
            style: "Bold".into(),
            weight: 700.0,
            width: 100.0,
            slope: Slope::Upright,
        },
        Font {
            postscript_name: None,
            family: "Example Serif".into(),
            style: "Condensed Italic".into(),
            weight: 400.0,
            width: 75.0,
            slope: Slope::Italic,
        },
    ]
}

/// A compound path: two subpaths, even-odd, a swatch fill and a dashed CMYK stroke inside.
fn compound() -> Node {
    let fill = Paint::Solid(Solid { colour: rgb(0.875, 0.125, 0.25), opacity: 1.0, swatch: Some(SwatchId(0)), tint: None });
    let stroke = Stroke {
        cap: Cap::Round,
        join: Join::Bevel,
        align: Align::Inside,
        dash: vec![6.0, 3.0],
        dash_offset: 1.5,
        ..Stroke::new(solid(cmyk(0.0, 0.25, 0.5, 0.125)), 2.0)
    };
    let mut node = path(2, vec![rect(0.0, 0.0, 120.0, 80.0), rect(30.0, 20.0, 90.0, 60.0)], vec![fill], vec![stroke]);
    if let NodeKind::Path(p) = &mut node.kind {
        p.fill_rule = FillRule::EvenOdd;
    }
    node.name = "Compound".into();
    node.blend = BlendMode::Multiply;
    node.opacity = 0.75;
    node
}

/// A clip group: a smooth blob clips a rectangle with a gradient fill and a spot tint fill.
fn clip_group() -> Node {
    let spot = Colour { spot: Some("Spot Orange".into()), ..cmyk(0.0, 0.25, 0.5, 0.0) };
    let fills = vec![Paint::Gradient(sunset()), Paint::Solid(Solid { colour: spot, opacity: 0.5, swatch: Some(SwatchId(1)), tint: Some(0.5) })];
    let mut group = group(3, vec![path(4, vec![blob(40.0, 40.0, 32.0)], vec![], vec![]), path(5, vec![rect(0.0, 0.0, 80.0, 80.0)], fills, vec![])]);
    if let NodeKind::Group(g) = &mut group.kind {
        g.clip = ClipMode::Outline;
    }
    group.name = "Clip group".into();
    group.transform = Some(Affine::translate((150.0, 10.0)));
    group
}

/// An open path with an elliptical radial gradient stroke (a gradient transform) and arrowheads of
/// two scales, scaled by its transform.
fn arrow() -> Node {
    let gradient = Gradient {
        shape: GradientShape::Radial,
        stops: vec![
            Stop { offset: 0.0, colour: rgb(1.0, 1.0, 1.0), opacity: 1.0, midpoint: 0.5 },
            Stop { offset: 0.75, colour: rgb(0.0, 0.25, 0.5), opacity: 1.0, midpoint: 0.75 },
        ],
        start: Point::new(50.0, 0.0),
        end: Point::new(100.0, 0.0),
        focal: Some(Point::new(40.0, 4.0)),
        swatch: None,
        transform: Some(Affine::new([1.0, 0.0, 0.0, 0.5, 0.0, 0.0])),
    };
    let stroke = Stroke {
        join: Join::Round,
        miter: 10.0,
        arrowheads: Arrowheads {
            start: Some(Arrowhead::new(ArrowheadShape::OpenArrow)),
            end: Some(Arrowhead { shape: ArrowheadShape::Triangle, scale: 1.5 }),
        },
        ..Stroke::new(Paint::Gradient(gradient), 4.0)
    };
    let line = SubPath::new(vec![Anchor::corner(Point::new(0.0, 0.0)), Anchor::corner(Point::new(100.0, 0.0))], false);
    let mut node = path(6, vec![line], vec![], vec![stroke]);
    node.transform = Some(Affine::new([0.5, 0.0, 0.0, 0.5, 100.0, 200.0]));
    node
}

/// A locked image with a clipping path and link, placed at 24 points per pixel.
fn image(payload: &mut Payload) -> Node {
    let asset = payload.add_asset("image/png", PNG_2X2.to_vec());
    let image = Image {
        asset,
        width: 2,
        height: 2,
        clip: Some(ClipPath { subpaths: vec![blob(1.0, 1.0, 1.0)], fill_rule: FillRule::NonZero }),
        link: Some(ImageLink { uri: "file:///samples/swatch-grid.png".into() }),
    };
    let mut node = Node::new(NodeId(7), NodeKind::Image(image));
    node.locked = true;
    node.transform = Some(Affine::new([24.0, 0.0, 0.0, 24.0, 300.0, 40.0]));
    node
}

/// A hidden, isolated knockout group holding a gray path.
fn hidden_group() -> Node {
    let gray = Colour { space: ColourSpace::Gray, components: vec![0.5], profile: None, spot: None };
    let mut group = group(8, vec![path(12, vec![rect(0.0, 0.0, 10.0, 10.0)], vec![solid(gray)], vec![])]);
    if let NodeKind::Group(g) = &mut group.kind {
        g.isolate = true;
        g.knockout = true;
    }
    group.name = "Hidden".into();
    group.visible = false;
    group
}

fn tags<T: Copy>(pairs: &[(&str, T)]) -> BTreeMap<Tag, T> {
    pairs.iter().filter_map(|(tag, value)| Some((Tag::new(tag)?, *value))).collect()
}

/// Build a story from `(text, character style, attributes)` pieces, one run each.
fn story(pieces: Vec<(&str, Option<CharStyleId>, CharAttrs)>, paragraphs: Vec<Paragraph>, frames: &[u32]) -> Story {
    Story {
        text: pieces.iter().map(|(text, _, _)| *text).collect(),
        paragraphs,
        runs: pieces.into_iter().map(|(text, style, attrs)| Run { len: text.len(), style, attrs }).collect(),
        frames: frames.iter().map(|id| NodeId(*id)).collect(),
    }
}

fn text_node(id: u32, story: u32, frame: Frame, at: (f64, f64)) -> Node {
    let mut node = Node::new(NodeId(id), NodeKind::Text(Text::new(StoryId(story), frame)));
    node.transform = Some(Affine::translate(at));
    node
}

/// The bold run's attributes, which the `Emphasis` character style also gives.
fn emphasis() -> CharAttrs {
    CharAttrs {
        tracking: 25.0,
        fill: solid(rgb(0.875, 0.125, 0.25)),
        features: tags(&[("liga", 1), ("ss01", 1)]),
        variations: tags(&[("wght", 650.0)]),
        language: "en-GB".into(),
        ..CharAttrs::new(FontId(0), 14.0)
    }
}

/// The first paragraph's attributes, which the `Body` paragraph style also gives.
fn body() -> ParaAttrs {
    ParaAttrs { align: TextAlign::JustifyStart, first_indent: 12.0, space_after: 6.0, hyphenation: true, ..ParaAttrs::default() }
}

/// Text: a point text with an outline fallback; a three-paragraph story threaded through two area
/// frames, the first with two columns and insets; and an on-path text on the other side of its path. The threaded story's runs
/// differ in font, size, fill, stroke, tracking, kerning, baseline shift, scaling, decorations,
/// caps, position, OpenType features, variation axes and language, and its paragraphs in
/// alignment, indents, spacing, tab stops, direction and hyphenation. One character style and one
/// paragraph style are linked; a second paragraph style, for the table, gives character attributes
/// too.
fn text(payload: &mut Payload) -> Vec<Node> {
    payload.char_styles = vec![CharStyle { name: "Emphasis".into(), attrs: emphasis() }];
    payload.para_styles = vec![
        ParaStyle::new("Body", body()),
        ParaStyle { char: Some(table_head()), ..ParaStyle::new("Table Head", ParaAttrs { align: TextAlign::Centre, ..ParaAttrs::default() }) },
    ];
    let en = |attrs: CharAttrs| CharAttrs { language: "en-GB".into(), ..attrs };

    let headline = CharAttrs {
        fill: Paint::Solid(Solid { colour: rgb(0.875, 0.125, 0.25), opacity: 1.0, swatch: Some(SwatchId(0)), tint: None }),
        ..en(CharAttrs::new(FontId(0), 24.0))
    };
    let point = story(vec![("Point text", None, headline)], vec![Paragraph::default()], &[13]);

    let lead = CharAttrs { leading: Leading::Points(14.5), features: tags(&[("liga", 0)]), ..en(CharAttrs::new(FontId(0), 12.0)) };
    let light = CharAttrs {
        fill: solid(cmyk(0.0, 0.25, 0.5, 0.125)),
        stroke: solid(rgb(0.0, 0.25, 0.5)),
        stroke_width: 0.5,
        underline: true,
        ..en(CharAttrs::new(FontId(1), 10.0))
    };
    let shifted = CharAttrs {
        baseline_shift: 3.0,
        horizontal_scale: 0.75,
        vertical_scale: 1.25,
        kerning: Kerning::Optical,
        strikethrough: true,
        caps: Caps::Small,
        position: Position::Superscript,
        ..en(CharAttrs::new(FontId(0), 12.0))
    };
    let table = CharAttrs { kerning: Kerning::None, caps: Caps::All, ..en(CharAttrs::new(FontId(0), 12.0)) };
    let hebrew = CharAttrs { position: Position::Subscript, language: "he".into(), ..CharAttrs::new(FontId(1), 12.0) };
    let tabs = vec![
        TabStop { position: 72.0, align: TabAlign::Start, leader: Some(".".into()), decimal: None },
        TabStop { position: 144.0, align: TabAlign::Decimal, leader: None, decimal: Some('.') },
    ];
    let paragraphs = vec![
        Paragraph { style: Some(ParaStyleId(0)), attrs: body(), table: None },
        Paragraph {
            style: None,
            attrs: ParaAttrs { align: TextAlign::Centre, start_indent: 18.0, end_indent: 9.0, tabs, ..ParaAttrs::default() },
            table: None,
        },
        Paragraph {
            style: None,
            attrs: ParaAttrs { align: TextAlign::End, space_before: 4.0, direction: Direction::Rtl, ..ParaAttrs::default() },
            table: None,
        },
    ];
    let threaded = story(
        vec![
            ("Rich text: ", None, lead),
            ("bold, ", Some(CharStyleId(0)), emphasis()),
            ("light, ", None, light),
            ("shifted.", None, shifted),
            ("\nPrice\t12.50\n", None, table),
            ("שלום עולם", None, hebrew),
        ],
        paragraphs,
        &[15, 16],
    );

    let along = CharAttrs { variations: tags(&[("wdth", 87.5), ("wght", 300.0)]), ..en(CharAttrs::new(FontId(1), 9.0)) };
    let on_path = story(vec![("Along a curve", None, along)], vec![Paragraph::default()], &[17]);
    payload.stories = vec![point, threaded, on_path];

    let mut point = text_node(13, 0, Frame::Point { origin: Point::new(0.0, 18.0) }, (36.0, 600.0));
    point.name = "Point text with outlines".into();
    let outlines = vec![rect(0.0, 0.0, 10.0, 18.0), rect(14.0, 4.0, 22.0, 18.0)];
    point.fallback = Some(Fallback::Nodes(vec![path(14, outlines, vec![solid(rgb(0.875, 0.125, 0.25))], vec![])]));

    let mut first = text_node(15, 1, Frame::Area { path: vec![rect(0.0, 0.0, 200.0, 100.0)] }, (36.0, 460.0));
    if let NodeKind::Text(t) = &mut first.kind {
        t.columns = NonZeroU32::new(2).unwrap_or(NonZeroU32::MIN);
        t.gutter = 12.0;
        t.insets = Insets { top: 6.0, right: 8.0, bottom: 6.0, left: 8.0 };
        t.vertical_align = VerticalAlign::Centre;
        t.first_baseline = FirstBaseline::CapHeight;
    }
    let mut second = text_node(16, 1, Frame::Area { path: vec![rect(0.0, 0.0, 120.0, 100.0)] }, (260.0, 460.0));
    if let NodeKind::Text(t) = &mut second.kind {
        t.vertical_align = VerticalAlign::Justify;
        t.first_baseline = FirstBaseline::Fixed { offset: 10.5 };
    }
    let curve = SubPath::new(
        vec![
            Anchor { p: Point::new(0.0, 40.0), h_in: Point::new(0.0, 40.0), h_out: Point::new(40.0, 0.0), kind: AnchorKind::Corner },
            Anchor { p: Point::new(160.0, 40.0), h_in: Point::new(120.0, 0.0), h_out: Point::new(160.0, 40.0), kind: AnchorKind::Corner },
        ],
        false,
    );
    let along = text_node(17, 2, Frame::OnPath { path: curve, start: 0.125, end: 0.875, flip: true }, (300.0, 600.0));
    vec![point, first, second, along]
}

/// The character attributes the `Table Head` paragraph style gives.
fn table_head() -> CharAttrs {
    CharAttrs { fill: solid(rgb(1.0, 1.0, 1.0)), ..CharAttrs::new(FontId(0), 10.0) }
}

/// A price table, 3 × 3, read right to left: an exact header row whose first cell spans two
/// columns, a body cell spanning two rows, empty cells and a cell of the default format. Two
/// shared formats give fills, solid and dashed borders, insets and vertical alignment. The header
/// cells' paragraphs link the `Table Head` style; one header run overrides its tracking. A
/// rendered PNG is its fallback.
fn table(payload: &mut Payload) -> Node {
    let first = payload.stories.len();
    let head = |text: &str, attrs: CharAttrs| {
        let paragraph = Paragraph { style: Some(ParaStyleId(1)), attrs: ParaAttrs { align: TextAlign::Centre, ..ParaAttrs::default() }, table: None };
        story(vec![(text, None, attrs)], vec![paragraph], &[])
    };
    let body = |text: &str, align: TextAlign| {
        let paragraph = Paragraph { style: None, attrs: ParaAttrs { align, ..ParaAttrs::default() }, table: None };
        story(vec![(text, None, CharAttrs { language: "en-GB".into(), ..CharAttrs::new(FontId(1), 9.0) })], vec![paragraph], &[])
    };
    payload.stories.extend([
        head("Item", table_head()),
        head("Price", CharAttrs { tracking: 50.0, ..table_head() }),
        body("Tea", TextAlign::Start),
        body("2.50", TextAlign::End),
    ]);
    let story_at = |n: usize| Some(StoryId(u32::try_from(first + n).unwrap_or(u32::MAX)));

    let line = Stroke::new(solid(rgb(0.0, 0.0, 0.0)), 1.0);
    let hair = Stroke::new(solid(rgb(0.5, 0.5, 0.5)), 0.5);
    let insets = Insets { top: 2.0, right: 4.0, bottom: 2.0, left: 4.0 };
    let header = CellFormat {
        fills: vec![solid(rgb(0.125, 0.25, 0.5))],
        borders: CellBorders { top: Some(line.clone()), right: Some(line.clone()), bottom: Some(line.clone()), left: Some(line) },
        insets,
        vertical_align: VerticalAlign::Centre,
    };
    let body_format = CellFormat {
        borders: CellBorders { bottom: Some(Stroke { dash: vec![2.0, 1.0], ..hair.clone() }), left: Some(hair), ..CellBorders::default() },
        insets,
        ..CellFormat::default()
    };
    let rows = vec![TableRow { height: 20.0, height_rule: HeightRule::Exact, header: true }, TableRow::new(18.0), TableRow::new(18.0)];
    let mut table = Table::new(vec![90.0, 60.0, 60.0], rows);
    table.direction = Direction::Rtl;
    table.formats = vec![header, body_format];
    let cells: [(usize, usize, Option<u32>, Option<usize>); 7] = [
        (0, 0, Some(0), Some(0)),
        (0, 2, Some(0), Some(1)),
        (1, 0, Some(1), Some(2)),
        (1, 1, Some(1), None),
        (1, 2, Some(1), Some(3)),
        (2, 1, None, None),
        (2, 2, Some(1), None),
    ];
    for (row, column, format, story) in cells {
        if let Some(cell) = table.cell_mut(row, column) {
            cell.format = format.map(CellFormatId);
            cell.story = story.and_then(story_at);
        }
    }
    let two = std::num::NonZeroU32::new(2).unwrap_or(std::num::NonZeroU32::MIN);
    for (row, column, covered) in [(0, 0, (0, 1)), (1, 0, (2, 0))] {
        if let Some(cell) = table.cell_mut(row, column) {
            if row == 0 {
                cell.col_span = two;
            } else {
                cell.row_span = two;
            }
        }
        if let Some(cell) = table.cell_mut(covered.0, covered.1) {
            cell.covered = true;
        }
    }
    let rendered = payload.add_asset("image/png", PNG_1X1.to_vec());
    let mut node = Node::new(NodeId(18), NodeKind::Table(table));
    node.name = "Price table".into();
    node.transform = Some(Affine::translate((36.0, 660.0)));
    node.fallback = Some(Fallback::Image { asset: rendered, transform: Affine::new([210.0, 0.0, 0.0, 56.0, 0.0, 0.0]) });
    node
}

/// A story with a table in its text flow between two paragraphs, shown by an area frame whose
/// outline fallback draws its text and the table. The table's paragraph centres it, with indents
/// and space before and after; the table, 2 × 1, has a bordered format and a story in each cell.
fn inline_table(payload: &mut Payload) -> Node {
    let first = payload.stories.len();
    let story_at = |n: usize| StoryId(u32::try_from(first + n).unwrap_or(u32::MAX));
    let attrs = CharAttrs { language: "en-GB".into(), ..CharAttrs::new(FontId(1), 10.0) };
    let anchor = Paragraph {
        attrs: ParaAttrs {
            align: TextAlign::Centre,
            start_indent: 6.0,
            end_indent: 6.0,
            space_before: 4.0,
            space_after: 4.0,
            ..ParaAttrs::default()
        },
        table: Some(NodeId(21)),
        ..Paragraph::default()
    };
    let host = story(
        vec![("Before the table.\n", None, attrs.clone()), ("\u{FFFC}\nAfter the table.", None, attrs.clone())],
        vec![Paragraph::default(), anchor, Paragraph::default()],
        &[19],
    );
    let cell = |text: &str| story(vec![(text, None, attrs.clone())], vec![Paragraph::default()], &[]);
    payload.stories.extend([host, cell("Size"), cell("A4")]);

    let grid = Stroke::new(solid(rgb(0.0, 0.0, 0.0)), 0.5);
    let mut table = Table::new(vec![60.0, 60.0], vec![TableRow::new(16.0)]);
    table.formats = vec![CellFormat {
        borders: CellBorders { top: Some(grid.clone()), right: Some(grid.clone()), bottom: Some(grid.clone()), left: Some(grid) },
        insets: Insets { top: 2.0, right: 3.0, bottom: 2.0, left: 3.0 },
        ..CellFormat::default()
    }];
    for (column, n) in [(0, 1), (1, 2)] {
        if let Some(cell) = table.cell_mut(0, column) {
            cell.format = Some(CellFormatId(0));
            cell.story = Some(story_at(n));
        }
    }
    let mut node = Node::new(NodeId(21), NodeKind::Table(table));
    node.name = "Inline table".into();
    payload.inline_tables.push(node);

    let mut frame = text_node(19, story_at(0).0, Frame::Area { path: vec![rect(0.0, 0.0, 160.0, 80.0)] }, (400.0, 460.0));
    let outlines = vec![rect(0.0, 0.0, 90.0, 10.0), rect(20.0, 18.0, 140.0, 34.0), rect(0.0, 42.0, 85.0, 52.0)];
    frame.fallback = Some(Fallback::Nodes(vec![path(20, outlines, vec![solid(rgb(0.0, 0.0, 0.0))], vec![])]));
    frame
}

/// The requirement the sample's effect node lists, which no reader knows.
pub const SAMPLE_REQUIREMENT: &str = "sample_requirement";

/// Every version 1.0 feature: nested and clip groups, compound paths with both fill rules, solid
/// and gradient fills with swatches, a gradient transform, dashed strokes with arrowheads of two
/// scales, CMYK, spot, gray and Lab colours, a profile with its bytes, an image with an asset, a
/// fallback of each form, a node with a requirement, the fonts table, text with stories, frames
/// of each kind and character and paragraph styles (one giving character attributes too), a table
/// with merged cells, a header row, shared formats and cell stories, and a table in a story's text
/// flow.
pub fn vector() -> Payload {
    let mut payload = Payload::new(generator());
    payload.source = Some(Source { document_uid: "sample-document".into(), page_id: "page-1".into() });
    payload.page = Some(Size::new(612.0, 792.0));
    payload.bounds = Some(Rect::new(36.0, 36.0, 400.0, 300.0));
    let icc = payload.add_asset("application/vnd.iccprofile", b"sample profile bytes, not a real ICC profile".to_vec());
    payload.profiles = vec![Profile { name: "Sample CMYK".into(), icc_hash: "00112233445566778899aabbccddeeff".into(), bytes: Some(icc) }];
    payload.swatches = swatches();
    payload.fonts = fonts();
    let image = image(&mut payload);
    let mut artwork = group(1, vec![compound(), clip_group(), arrow(), image, hidden_group()]);
    if let NodeKind::Group(g) = &mut artwork.kind {
        g.isolate = true;
    }
    artwork.name = "Artwork".into();

    let mut with_nodes = path(9, vec![blob(60.0, 400.0, 20.0)], vec![solid(rgb(0.0, 0.5, 0.25))], vec![]);
    with_nodes.name = "Effect with vector fallback".into();
    with_nodes.requires = vec![SAMPLE_REQUIREMENT.into()];
    with_nodes.fallback = Some(Fallback::Nodes(vec![path(10, vec![blob(60.0, 400.0, 22.0)], vec![solid(lab(50.0, -20.5, 30.0))], vec![])]));

    let rendered = payload.add_asset("image/png", PNG_1X1.to_vec());
    let mut with_image = path(11, vec![rect(120.0, 380.0, 160.0, 420.0)], vec![solid(rgb(0.5, 0.5, 0.5))], vec![]);
    with_image.name = "Effect with rendered fallback".into();
    with_image.fallback = Some(Fallback::Image { asset: rendered, transform: Affine::new([40.0, 0.0, 0.0, 40.0, 120.0, 380.0]) });

    payload.nodes = vec![artwork, with_nodes, with_image];
    let text = text(&mut payload);
    payload.nodes.extend(text);
    let table = table(&mut payload);
    payload.nodes.push(table);
    let frame = inline_table(&mut payload);
    payload.nodes.push(frame);
    payload
}

/// [`vector`] as [`crate::bundle::decode`] returns it: the node that lists
/// [`SAMPLE_REQUIREMENT`] is a group of its fallback nodes, with no requirement or fallback left.
pub fn vector_decoded() -> Payload {
    let mut payload = vector();
    for node in &mut payload.nodes {
        if !node.requires.is_empty()
            && let Some(Fallback::Nodes(nodes)) = node.fallback.take()
        {
            node.kind = NodeKind::Group(Group { children: nodes, ..Group::default() });
            node.requires.clear();
        }
    }
    payload
}
