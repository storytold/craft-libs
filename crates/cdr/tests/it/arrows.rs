//! Outline arrowheads: the shapes that show them, the ones left out with a warning and hostile
//! records.

use std::sync::Arc;

use craft_cdr::model::{Arrowheads, Drawing, Object, Pt, Segment, Shape};
use craft_cdr::synth::{self, Pen, V, chunk, color, list};
use craft_cdr::{Limits, Warning, WriteError, read, write, write_cmx};
use proptest::prelude::*;

/// Every layout of the records: before version 13, from it, and from 16 in data streams.
const VERSIONS: [u16; 5] = [600, 700, 1200, 1300, 1700];
/// A filled triangle with its tip on the end of the line, and an open V.
const TRIANGLE: [(f64, f64, u8); 4] = [(0.0, 0.0, 0x0C), (-6.0, 3.0, 0x44), (-6.0, -2.0, 0x44), (0.0, 0.0, 0x48)];
const VEE: [(f64, f64, u8); 3] = [(-4.0, 2.0, 0x04), (0.0, 0.0, 0x44), (-4.0, -2.0, 0x44)];

/// A drawing of `version` with a dashed outline 1 of `line_type` whose arrowheads are `ids`,
/// `heads` as the file's arrowheads and one layer of `objects`.
fn drawing(version: u16, line_type: u16, ids: [u32; 2], heads: Vec<synth::Node>, objects: Vec<synth::Node>) -> Vec<u8> {
    let v = V(version);
    let pen = Pen { line_type, width: 2.0, cap: 0, join: 0 };
    let outline = v.arrowed(v.outline(1, pen, &color(5, [0, 0, 255, 0]), &[3, 1]), 2, ids);
    synth::file_of(
        version,
        vec![
            list(b"doc ", vec![list(b"arrt", heads), list(b"otlt", vec![chunk(b"outl", outline)])]),
            synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "Art", objects)]),
        ],
    )
}

/// The triangle as arrowhead 7 and the V as arrowhead 8, in the later chunk when `later`.
fn heads(later: bool) -> Vec<synth::Node> {
    let id = if later { b"arrx" } else { b"arrw" };
    vec![chunk(id, synth::arrow(7, later, 5.0, &TRIANGLE, 1)), chunk(id, synth::arrow(8, later, 1.5, &VEE, 0))]
}

/// A curve through `points` with outline 1.
fn curve(v: V, points: &[(f64, f64, u8)]) -> synth::Node {
    synth::object(v, 3, &[(10, 1u32.to_le_bytes().to_vec()), (30, v.points(points))], None)
}

fn line(v: V) -> synth::Node {
    curve(v, &[(0.0, 0.0, 0x00), (72.0, 0.0, 0x40)])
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
        for later in [false, true] {
            let v = V(version);
            let d = read(&drawing(version, 4, [7, 8], heads(later), vec![line(v), line(v)]), Limits::default()).unwrap();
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

#[test]
fn shapes_without_ends_and_lines_without_an_outline_take_no_arrowheads() {
    for version in VERSIONS {
        let v = V(version);
        let closed = curve(v, &[(0.0, 0.0, 0x08), (72.0, 0.0, 0x40), (0.0, 72.0, 0x40), (0.0, 0.0, 0x48)]);
        let rect = synth::object(v, 1, &[(10, 1u32.to_le_bytes().to_vec()), (30, v.rect(20.0, 10.0, 0.0))], None);
        // No arrowhead is looked for, so ids without a record give no warning.
        let d = read(&drawing(version, 4, [7, 8], vec![], vec![closed, rect]), Limits::default()).unwrap();
        assert_eq!(d.warnings, [], "{version}");
        assert!(shapes(&d).iter().all(|s| s.outline.is_some() && s.arrowheads == Arrowheads::default()), "{version}");
        // Line type 1: no outline.
        let d = read(&drawing(version, 1, [7, 8], heads(false), vec![line(v)]), Limits::default()).unwrap();
        let [s] = shapes(&d)[..] else { panic!("{version}") };
        assert!(s.outline.is_none() && s.arrowheads == Arrowheads::default(), "{version}");
    }
}

#[test]
fn an_arrowhead_that_cant_be_read_is_left_out_with_a_warning() {
    let v = V(1200);
    // The end's record is missing, cut short, or past the coordinate limit after the line's 2
    // points and the triangle's 4.
    let cut = |n: usize| {
        let whole = synth::arrow(8, false, 1.5, &VEE, 0);
        vec![heads(false).remove(0), chunk(b"arrw", whole[..n].to_vec())]
    };
    let few = Limits { coordinates: 8, ..Limits::default() };
    for (heads, limits, warning) in [
        (vec![heads(false).remove(0)], Limits::default(), Warning::Arrowheads),
        (cut(30), Limits::default(), Warning::Damaged),
        (heads(false), few, Warning::TooDeep),
    ] {
        let d = read(&drawing(1200, 4, [7, 8], heads, vec![line(v)]), limits).unwrap();
        assert_eq!(d.warnings, [warning]);
        let [s] = shapes(&d)[..] else { panic!("{warning:?}") };
        assert!(s.arrowheads.start.is_some() && s.arrowheads.end.is_none(), "{warning:?}");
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
            list(b"arrt", [heads(false), vec![padding]].concat()),
            synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "Art", vec![line(v)])]),
        ];
        let limits = Limits { member: 1 << 16, ..Limits::default() };
        let d = read(&synth::package16(1700, &body, true, &[]), limits).unwrap();
        assert_eq!(d.warnings, warnings, "{ids:?}");
        assert_eq!(shapes(&d).len(), 1, "{ids:?}");
    }
}

#[test]
fn the_writers_do_not_drop_arrowheads_in_silence() {
    let v = V(1200);
    for (ids, headed) in [([0, 0], false), ([7, 0], true), ([0, 7], true)] {
        let d = read(&drawing(1200, 4, ids, heads(false), vec![line(v)]), Limits::default()).unwrap();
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
        let mut b = drawing(version, 4, [7, 8], heads(later), vec![line(V(version))]);
        let n = b.len();
        for (at, x) in edits {
            b[at % n] = x;
        }
        let _ = read(&b, Limits::default());
    }
}
