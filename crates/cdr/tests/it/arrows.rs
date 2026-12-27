//! Outline arrowheads: the shapes that show them, the ones left out with a warning and hostile
//! records.

use std::sync::Arc;

use craft_cdr::model::{Arrowheads, Drawing, Object, Pt, Segment, Shape};
use craft_cdr::synth::{self, Pen, V, chunk, color, color3, list};
use craft_cdr::{Limits, Warning, WriteError, read, read_with_blends, write, write_cmx};
use proptest::prelude::*;

/// Every layout of the records: version 3, whose objects hold their outlines, versions 4 and 5,
/// the versions before 13, from it, and from 16 in data streams.
const VERSIONS: [u16; 8] = [300, 400, 500, 600, 700, 1200, 1300, 1700];
/// A filled triangle with its tip on the end of the line, and an open V.
const TRIANGLE: [(f64, f64, u8); 4] = [(0.0, 0.0, 0x0C), (-6.0, 3.0, 0x44), (-6.0, -2.0, 0x44), (0.0, 0.0, 0x48)];
const VEE: [(f64, f64, u8); 3] = [(-4.0, 2.0, 0x04), (0.0, 0.0, 0x44), (-4.0, -2.0, 0x44)];

/// Art of `version` with a dashed outline of `line_type` whose arrowheads are `ids`.
#[derive(Clone, Copy)]
struct Art {
    version: u16,
    line_type: u16,
    ids: [u32; 2],
}

impl Art {
    /// The outline names arrowheads 7 and 8.
    fn new(version: u16) -> Art {
        Art { version, line_type: 4, ids: [7, 8] }
    }

    fn pen(self) -> Pen {
        Pen { line_type: self.line_type, width: 2.0, cap: 0, join: 0 }
    }

    /// A drawing with `heads` as the file's arrowheads and one layer of `objects`.
    fn file(self, heads: Vec<synth::Node>, objects: Vec<synth::Node>) -> Vec<u8> {
        let v = V(self.version);
        let mut doc = vec![list(b"arrt", heads)];
        // Version 3 has no outline records.
        if self.version >= 400 {
            let outline = v.arrowed(v.outline(1, self.pen(), &color(5, [0, 0, 255, 0]), &[3, 1]), 2, self.ids);
            doc.push(list(b"otlt", vec![chunk(b"outl", outline)]));
        }
        synth::file_of(self.version, vec![list(b"doc ", doc), synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "Art", objects)])])
    }

    /// An object of type `kind` and coordinates `coords` with the outline.
    fn object(self, kind: u32, coords: Vec<u8>) -> synth::Node {
        let outline = if self.version >= 400 {
            1u32.to_le_bytes().to_vec()
        } else {
            synth::arrowed3(synth::outline3(self.pen(), color3(1, [0, 0, 0, 100]), &[3, 1]), self.ids)
        };
        synth::object(V(self.version), kind, &[(10, outline), (30, coords)], None)
    }

    /// A curve through `points` with the outline.
    fn curve(self, points: &[(f64, f64, u8)]) -> synth::Node {
        self.object(3, V(self.version).points(points))
    }

    fn line(self) -> synth::Node {
        self.curve(&[(0.0, 0.0, 0x00), (72.0, 0.0, 0x40)])
    }
}

/// Whether arrowheads lie in the later chunk, for each chunk that `version` is read from.
fn chunks(version: u16) -> &'static [bool] {
    if version < 600 { &[false] } else { &[false, true] }
}

/// Arrowhead `id` of `version`, in the later chunk when `later`.
fn head(version: u16, later: bool, id: u32, stop: f64, points: &[(f64, f64, u8)], gap: usize) -> synth::Node {
    if version < 600 {
        return chunk(b"arrw", synth::arrow_short(id, stop, points, gap));
    }
    chunk(if later { b"arrx" } else { b"arrw" }, synth::arrow(id, later, stop, points, gap))
}

/// The triangle as arrowhead 7 and the V as arrowhead 8, in the later chunk when `later`.
fn heads(version: u16, later: bool) -> Vec<synth::Node> {
    vec![head(version, later, 7, 5.0, &TRIANGLE, 1), head(version, later, 8, 1.5, &VEE, 0)]
}

fn shapes(d: &Drawing) -> Vec<&Shape> {
    d.pages[0].layers[0]
        .objects
        .iter()
        .map(|o| match o {
            Object::Shape(s) => &**s,
            _ => panic!("not a shape: {o:?}"),
        })
        .collect()
}

#[test]
fn a_line_takes_the_arrowheads_its_outline_names() {
    for version in VERSIONS {
        for &later in chunks(version) {
            let art = Art::new(version);
            let d = read(&art.file(heads(version, later), vec![art.line(), art.line()]), Limits::default()).unwrap();
            assert_eq!(d.warnings, [], "{version} {later}");
            let [one, two] = shapes(&d)[..] else { panic!("{version} {later}") };
            assert_eq!(one.outline.as_ref().unwrap().dashes, [3.0, 1.0], "{version} {later}");
            let Arrowheads { start: Some(start), end: Some(end) } = &one.arrowheads else { panic!("{version} {later}: {:?}", one.arrowheads) };
            // The triangle's points as the file gives them, in outline widths, y included.
            let [t] = &start.path.subpaths[..] else { panic!("{:?}", start.path) };
            assert!(t.closed && t.start == Pt { x: 0.0, y: 0.0 }, "{version} {later}: {t:?}");
            let corners = [Pt { x: -6.0, y: 3.0 }, Pt { x: -6.0, y: -2.0 }, Pt { x: 0.0, y: 0.0 }].map(Segment::Line);
            assert_eq!((t.segments.as_slice(), start.stop), (corners.as_slice(), 5.0), "{version} {later}");
            assert!(!end.path.subpaths[0].closed && end.stop == 1.5, "{version} {later}: {end:?}");
            // Shapes share the heads, which are decoded once.
            assert!(two.arrowheads.start.as_ref().is_some_and(|s| Arc::ptr_eq(s, start)), "{version} {later}");
        }
    }
}

/// Version 4 names an arrowhead by the low 16 bits of its id, the other versions by all 32.
#[test]
fn version_4_names_an_arrowhead_by_the_low_half_of_its_id() {
    for (version, found) in [(300, false), (400, true), (500, false), (600, false)] {
        let art = Art { ids: [0x0001_0007, 0x0001_0000], ..Art::new(version) };
        let held = vec![head(version, false, 0x000a_0007, 5.0, &TRIANGLE, 1)];
        let d = read(&art.file(held, vec![art.line()]), Limits::default()).unwrap();
        let [s] = shapes(&d)[..] else { panic!("{version}") };
        assert_eq!((s.arrowheads.start.is_some(), s.arrowheads.end.is_some()), (found, false), "{version}");
        assert_eq!(d.warnings, if found { vec![] } else { vec![Warning::Arrowheads] }, "{version}");
    }
}

#[test]
fn shapes_without_ends_and_lines_without_an_outline_take_no_arrowheads() {
    for version in VERSIONS {
        let art = Art::new(version);
        let closed = art.curve(&[(0.0, 0.0, 0x08), (72.0, 0.0, 0x40), (0.0, 72.0, 0x40), (0.0, 0.0, 0x48)]);
        let rect = art.object(1, V(version).rect(20.0, 10.0, 0.0));
        // No arrowhead is looked for, so ids without a record give no warning.
        let d = read(&art.file(vec![], vec![closed, rect]), Limits::default()).unwrap();
        assert_eq!(d.warnings, [], "{version}");
        assert_eq!(shapes(&d).len(), 2, "{version}");
        assert!(shapes(&d).iter().all(|s| s.outline.is_some() && s.arrowheads == Arrowheads::default()), "{version}");
        // Line type 1: no outline.
        let art = Art { line_type: 1, ..art };
        let d = read(&art.file(heads(version, false), vec![art.line()]), Limits::default()).unwrap();
        let [s] = shapes(&d)[..] else { panic!("{version}") };
        assert!(s.outline.is_none() && s.arrowheads == Arrowheads::default(), "{version}");
    }
}

#[test]
fn an_arrowhead_that_cant_be_read_is_left_out_with_a_warning() {
    // The end's record is missing, cut short, or past the coordinate limit after the line's 2
    // points and the triangle's 4.
    for version in [300, 500, 1200] {
        let art = Art::new(version);
        let whole = if version < 600 { synth::arrow_short(8, 1.5, &VEE, 0) } else { synth::arrow(8, false, 1.5, &VEE, 0) };
        let cut = vec![heads(version, false).remove(0), chunk(b"arrw", whole[..whole.len() - 2].to_vec())];
        let few = Limits { coordinates: 8, ..Limits::default() };
        for (heads, limits, warning) in [
            (vec![heads(version, false).remove(0)], Limits::default(), Warning::Arrowheads),
            (cut, Limits::default(), Warning::Damaged),
            (heads(version, false), few, Warning::TooDeep),
        ] {
            let d = read(&art.file(heads, vec![art.line()]), limits).unwrap();
            assert_eq!(d.warnings, [warning], "{version}");
            let [s] = shapes(&d)[..] else { panic!("{version} {warning:?}") };
            assert!(s.arrowheads.start.is_some() && s.arrowheads.end.is_none(), "{version} {warning:?}");
        }
    }
}

/// The data stream of the arrowheads is inflated only for a line that names one.
#[test]
fn arrowheads_that_no_line_names_are_not_looked_at() {
    let v = V(1700);
    let pen = Pen { line_type: 0, width: 2.0, cap: 0, join: 0 };
    for (ids, warnings) in [([0, 0], vec![]), ([7, 0], vec![Warning::Arrowheads, Warning::TooDeep])] {
        let outline = v.arrowed(v.outline(1, pen, &color(5, [0, 0, 255, 0]), &[]), 0, ids);
        let padding = chunk(b"othr", vec![0; 1 << 17]);
        let body = [
            chunk(b"vrsn", 1700u16.to_le_bytes().to_vec()),
            list(b"doc ", vec![list(b"otlt", vec![chunk(b"outl", outline)])]),
            list(b"arrt", [heads(1700, false), vec![padding]].concat()),
            synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "Art", vec![Art::new(1700).line()])]),
        ];
        let limits = Limits { member: 1 << 16, ..Limits::default() };
        let d = read(&synth::package16(1700, &body, true, &[]), limits).unwrap();
        assert_eq!(d.warnings, warnings, "{ids:?}");
        assert_eq!(shapes(&d).len(), 1, "{ids:?}");
    }
}

/// The path of a blend is looked for once every page is read, so the objects it looks at take no
/// inflated bytes that the arrowheads of a later page need.
#[test]
fn the_search_for_a_blend_path_leaves_later_pages_their_arrowheads() {
    let v = V(1700);
    let art = Art { ids: [7, 0], ..Art::new(1700) };
    let outline = v.arrowed(v.outline(1, art.pen(), &color(5, [0, 0, 255, 0]), &[3, 1]), 2, art.ids);
    let rect = |number| synth::numbered(synth::object(v, 1, &[(30, v.rect(20.0, 10.0, 0.0))], None), number);
    // The number of the last page's object is in the page's data stream, since it is longer than a
    // redirect record can hold.
    let synth::Node::List(form, mut kids) = rect(9) else { panic!("not a list") };
    kids[0] = chunk(b"spnd", [9u32.to_le_bytes(), [0; 4], [0; 4]].concat());
    let page = |objects| synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "Art", objects)]);
    let blend = synth::blend(v, 8, &[(3000, synth::BlendSettings::even(4).record())]);
    let body = [
        chunk(b"vrsn", 1700u16.to_le_bytes().to_vec()),
        list(b"doc ", vec![synth::link_table(&[[0x20, 8, 1, 2, 5]]), list(b"otlt", vec![chunk(b"outl", outline)])]),
        list(b"arrt", [heads(1700, false), vec![chunk(b"othr", vec![0; 1 << 12])]].concat()),
        page(vec![rect(1), blend, rect(2)]),
        page(vec![synth::numbered(art.line(), 5)]),
        page(vec![list(&form, kids)]),
    ];
    let members = synth::package16_members(1700, &body, true, &[]);
    // All but the last page.
    let inflated = members.iter().rev().skip(1).map(|m| m.data.len()).sum();
    let (file, limits) = (synth::zip(&members, b""), Limits { inflated, ..Limits::default() });
    let plain = read(&file, limits).unwrap();
    let [Object::Shape(line)] = plain.pages[1].layers[0].objects.as_slice() else { panic!("{:?}", plain.pages[1]) };
    assert!(line.arrowheads.start.is_some());
    assert!(plain.pages[2].layers[0].objects.is_empty());
    let d = read_with_blends(&file, limits).unwrap();
    assert_eq!(d.drawing.pages, plain.pages);
    let [chain] = d.blends.as_slice() else { panic!("{:?}", d.blends) };
    assert!(chain.steps[0].path.is_some());
}

#[test]
fn the_writers_do_not_drop_arrowheads_in_silence() {
    for (ids, headed) in [([0, 0], false), ([7, 0], true), ([0, 7], true)] {
        let art = Art { ids, ..Art::new(1200) };
        let d = read(&art.file(heads(1200, false), vec![art.line()]), Limits::default()).unwrap();
        let written = write(&d, Limits::default());
        if headed {
            assert_eq!(written, Err(WriteError::Unwritable("arrowheads")), "{ids:?}");
        } else {
            assert!(written.is_ok(), "{written:?}");
        }
        assert_eq!(write_cmx(&d, Limits::default()).unwrap().left_out, headed, "{ids:?}");
    }
}

proptest! {
    #[test]
    fn never_panics_on_mutated_arrowheads(version in prop::sample::select(VERSIONS.to_vec()), later: bool, edits in prop::collection::vec((any::<usize>(), any::<u8>()), 1..24)) {
        let art = Art::new(version);
        let mut b = art.file(heads(version, later), vec![art.line()]);
        let n = b.len();
        for (at, x) in edits {
            b[at % n] = x;
        }
        let _ = read(&b, Limits::default());
    }
}
