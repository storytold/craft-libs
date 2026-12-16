//! Sample payloads for tests, here and in the apps.
//!
//! [`vector`] covers every version 1.0 feature; [`VECTOR_V1_0`] is it encoded by version 1.0.
//! A reader that decodes [`VECTOR_V1_0`] to [`vector`] reads version 1.0. Every number in the
//! samples is exact in binary, so they compare equal after a round trip through JSON.

use craft_geom::{Anchor, AnchorKind, FillRule, SubPath};
use kurbo::{Affine, Point, Rect, Size};

use crate::model::{
    Align, Arrowhead, Arrowheads, BlendMode, Cap, ClipPath, Colour, ColourSpace, Fallback, Font, Generator, Gradient, GradientShape, Group, Image,
    ImageLink, Join, Node, NodeId, NodeKind, Paint, Path, Payload, Profile, ProfileId, Slope, Solid, Source, Stop, Stroke, Swatch, SwatchId,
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
    }
}

fn swatches() -> Vec<Swatch> {
    let spot = Colour { spot: Some("Spot Orange".into()), ..cmyk(0.0, 0.5, 1.0, 0.0) };
    vec![
        Swatch { name: "Brand Red".into(), paint: solid(rgb(0.875, 0.125, 0.25)), global: true, spot: false, alternate: None },
        Swatch { name: "Spot Orange".into(), paint: solid(spot), global: true, spot: true, alternate: Some(lab(70.0, 40.5, 72.25)) },
        Swatch { name: "Sunset".into(), paint: Paint::Gradient(sunset()), global: false, spot: false, alternate: None },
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
        g.clip = true;
    }
    group.name = "Clip group".into();
    group.transform = Some(Affine::translate((150.0, 10.0)));
    group
}

/// An open path with a radial gradient stroke and arrowheads, scaled by its transform.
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
    };
    let stroke = Stroke {
        join: Join::Round,
        miter: 10.0,
        arrowheads: Arrowheads { start: Arrowhead::OpenArrow, end: Arrowhead::Triangle },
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

/// Every version 1.0 feature: nested and clip groups, compound paths with both fill rules, solid
/// and gradient fills with swatches, dashed strokes with arrowheads, CMYK, spot, gray and Lab
/// colours, a profile, an image with an asset, a fallback of each form, and the fonts table.
pub fn vector() -> Payload {
    let mut payload = Payload::new(generator());
    payload.source = Some(Source { document_uid: "sample-document".into(), page_id: "page-1".into() });
    payload.page = Some(Size::new(612.0, 792.0));
    payload.bounds = Some(Rect::new(36.0, 36.0, 400.0, 300.0));
    payload.profiles = vec![Profile { name: "Sample CMYK".into(), icc_hash: "00112233445566778899aabbccddeeff".into(), bytes: None }];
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
    with_nodes.fallback = Some(Fallback::Nodes(vec![path(10, vec![blob(60.0, 400.0, 22.0)], vec![solid(lab(50.0, -20.5, 30.0))], vec![])]));

    let rendered = payload.add_asset("image/png", PNG_1X1.to_vec());
    let mut with_image = path(11, vec![rect(120.0, 380.0, 160.0, 420.0)], vec![solid(rgb(0.5, 0.5, 0.5))], vec![]);
    with_image.name = "Effect with rendered fallback".into();
    with_image.fallback = Some(Fallback::Image { asset: rendered, transform: Affine::new([40.0, 0.0, 0.0, 40.0, 120.0, 380.0]) });

    payload.nodes = vec![artwork, with_nodes, with_image];
    payload
}
