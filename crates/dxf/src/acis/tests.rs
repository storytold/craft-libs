//! Regions: solid-modeler data in text (ciphered or not, lines split over groups 1 and 3) and in
//! binary form (the ACDSDATA section) comes in as one path of the region's loops; lines,
//! circles, ellipses and spline edges keep their shape, coedge and edge senses are followed, a
//! body's transform is applied, and damaged data is left out without hanging.

use super::*;

/// The element limit the tests read with.
const LIMIT: usize = 1_000_000;

/// A curve an edge runs along.
#[derive(Clone)]
enum Curve {
    Line,
    /// A circle about the z axis (`-z`: clockwise) of this center and radius.
    Circle {
        c: [f64; 2],
        r: f64,
        down: bool,
    },
    /// A curve record's text after its first three values.
    Raw(String),
}

/// An edge of a loop, from `a` to `b` as the loop runs it. `flip`: the edge is stored from `b`
/// to `a` and the coedge runs it reversed; `against`: the edge also runs against its curve.
#[derive(Clone)]
struct E {
    a: [f64; 2],
    b: [f64; 2],
    curve: Curve,
    flip: bool,
    against: bool,
}

fn line(a: [f64; 2], b: [f64; 2]) -> E {
    E { a, b, curve: Curve::Line, flip: false, against: false }
}

fn circle(c: [f64; 2], r: f64, down: bool) -> E {
    let p = [c[0] + r, c[1]];
    E { a: p, b: p, curve: Curve::Circle { c, r, down }, flip: false, against: false }
}

fn square(lo: f64, hi: f64) -> Vec<E> {
    vec![line([lo, lo], [hi, lo]), line([hi, lo], [hi, hi]), line([hi, hi], [lo, hi]), line([lo, hi], [lo, lo])]
}

/// Text data (version 700) of one face with `loops`, placed by `transform` (12 numbers and a
/// scale) when given.
fn sat(loops: &[Vec<E>], transform: Option<&str>) -> String {
    let mut recs: Vec<String> = vec![];
    let xf = if transform.is_some() { "$5" } else { "$-1" };
    recs.push(format!("body $-1 -1 $-1 $1 $-1 {xf}"));
    recs.push("lump $-1 -1 $-1 $-1 $2 $0".into());
    recs.push("shell $-1 -1 $-1 $-1 $-1 $3 $-1 $1".into());
    recs.push("face $-1 -1 $-1 $-1 $6 $2 $-1 $4 forward single".into());
    recs.push("plane-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I".into());
    recs.push(format!("transform $-1 -1 $-1 {} no_rotate no_reflect no_shear", transform.unwrap_or("1 0 0 0 1 0 0 0 1 0 0 0 1")));
    let mut base = 6;
    for (l, edges) in loops.iter().enumerate() {
        let next_loop = if l + 1 < loops.len() { format!("${}", base + 1 + 7 * edges.len()) } else { "$-1".into() };
        recs.push(format!("loop $-1 -1 $-1 {next_loop} ${} $3", base + 1));
        let n = edges.len();
        for (j, e) in edges.iter().enumerate() {
            let at = |k: usize| base + 1 + 7 * k;
            let i = at(j);
            let (coedge, edge, sv, ev, sp, ep, cv) = (i, i + 1, i + 2, i + 3, i + 4, i + 5, i + 6);
            let (start, end) = if e.flip { (e.b, e.a) } else { (e.a, e.b) };
            let ev = if start == end { sv } else { ev };
            let sense = |r: bool| if r { "reversed" } else { "forward" };
            recs.push(format!("coedge $-1 -1 $-1 ${} ${} $-1 ${edge} {} ${base} $-1", at((j + 1) % n), at((j + n - 1) % n), sense(e.flip)));
            recs.push(format!("edge $-1 -1 $-1 ${sv} 0 ${ev} 1 ${coedge} ${cv} {} @7 unknown", sense(e.against)));
            recs.push(format!("vertex $-1 -1 $-1 ${edge} ${sp}"));
            recs.push(format!("vertex $-1 -1 $-1 ${edge} ${ep}"));
            recs.push(format!("point $-1 -1 $-1 {} {} 0", start[0], start[1]));
            recs.push(format!("point $-1 -1 $-1 {} {} 0", end[0], end[1]));
            recs.push(match &e.curve {
                Curve::Line => format!("straight-curve $-1 -1 $-1 {} {} 0 {} {} 0 I I", start[0], start[1], end[0] - start[0], end[1] - start[1]),
                Curve::Circle { c, r, down } => {
                    format!("ellipse-curve $-1 -1 $-1 {} {} 0 0 0 {} {r} 0 0 1 I I", c[0], c[1], if *down { -1 } else { 1 })
                }
                Curve::Raw(s) => s.clone(),
            });
        }
        base += 1 + 7 * n;
    }
    let mut s = String::from("700 0 1 0\n9 Synthetic 3 ASM 4 none\n1 9.9999999999999995e-07 1e-10\n");
    for r in recs {
        s.push_str(&r);
        s.push_str(" #\n");
    }
    s.push_str("End-of-ACIS-data\n");
    s
}

/// DXF's cipher of text data: each printable character mapped, a space after each caret.
fn encipher(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let m = match c {
            ' ' | '\n' => c,
            '@'..='_' => char::from(159 - c as u8),
            c => char::from(c as u8 ^ 0x5F),
        };
        out.push(m);
        if m == '^' {
            out.push(' ');
        }
    }
    out
}

/// A drawing of `version` with `entities` and, when given, an ACDSDATA section.
fn drawing(version: &str, entities: &[(i32, String)], acds: &[(i32, String)]) -> Vec<u8> {
    let mut s = format!("  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\n{version}\n  0\nENDSEC\n  0\nSECTION\n  2\nENTITIES\n");
    let put = |pairs: &[(i32, String)], s: &mut String| {
        for (c, v) in pairs {
            s.push_str(&format!("{c:>3}\n{v}\n"));
        }
    };
    put(entities, &mut s);
    s.push_str("  0\nENDSEC\n");
    if !acds.is_empty() {
        s.push_str("  0\nSECTION\n  2\nACDSDATA\n");
        put(acds, &mut s);
        s.push_str("  0\nENDSEC\n");
    }
    s.push_str("  0\nEOF\n");
    s.into_bytes()
}

/// A REGION entity holding `lines` of text data (`split`: each line over 40 characters goes on
/// in group 3 from inside a word).
fn region_text(lines: &str, split: bool) -> Vec<(i32, String)> {
    let mut e = vec![
        (0, "REGION".to_string()),
        (5, "2A".into()),
        (8, "0".into()),
        (100, "AcDbEntity".into()),
        (100, "AcDbModelerGeometry".into()),
        (70, "1".into()),
    ];
    for l in lines.lines() {
        let b = l.as_bytes();
        let cut = (40..b.len()).find(|&i| !b[i - 1].is_ascii_whitespace() && !b[i].is_ascii_whitespace());
        if let Some(at) = cut.filter(|_| split) {
            e.push((1, l[..at].to_string()));
            e.push((3, l[at..].to_string()));
        } else {
            e.push((1, l.to_string()));
        }
    }
    e
}

/// The outline of each REGION in `dxf`, read as a caller would: its text data, or its binary data
/// when it has no text. `None` for a region left out.
fn outlines_with(dxf: &[u8], limit: usize) -> Vec<Option<Outline>> {
    let tags = crate::parse(dxf).unwrap();
    let doc = Document::read(&tags);
    let binary = binary_data(&doc);
    doc.entities
        .iter()
        .filter(|e| e.kind == "REGION")
        .map(|e| {
            let text = text_data(e)?;
            if text.trim().is_empty() { from_binary(binary.get(&e.record().handle()?)?, limit) } else { from_text(&text, limit) }
        })
        .collect()
}

/// The only REGION's outline.
fn only(dxf: &[u8]) -> Option<Outline> {
    let [o] = <[_; 1]>::try_from(outlines_with(dxf, LIMIT)).unwrap();
    o
}

/// The outline of text data in an R2000 drawing.
fn text_outline(text: &str) -> Option<Outline> {
    only(&drawing("AC1015", &region_text(text, false), &[]))
}

/// Read without a warning: nothing approximated, broken or ambiguous.
fn clean(o: &Outline) -> bool {
    !o.approximated && !o.broken && !o.ambiguous
}

/// Inside the path by the even-odd rule.
fn filled(bp: &BezPath, p: Point) -> bool {
    bp.winding(p) % 2 != 0
}

/// The outline is filled at `inside` and not at `outside`.
fn check(o: &Outline, inside: &[[f64; 2]], outside: &[[f64; 2]]) {
    for p in inside {
        assert!(filled(&o.path, Point::new(p[0], p[1])), "{p:?} should be filled");
    }
    for p in outside {
        assert!(!filled(&o.path, Point::new(p[0], p[1])), "{p:?} should be empty");
    }
}

fn square_with_hole() -> Vec<Vec<E>> {
    vec![square(0.0, 100.0), vec![circle([50.0, 50.0], 20.0, true)]]
}

#[test]
fn ciphered_text_data_comes_in_as_a_path_with_its_hole() {
    let o = text_outline(&encipher(&sat(&square_with_hole(), None))).unwrap();
    assert!(clean(&o), "{o:?}");
    assert!((o.path.bounding_box().area() - 10_000.0).abs() < 1e-6);
    check(&o, &[[10.0, 10.0], [50.0, 75.0], [90.0, 50.0]], &[[50.0, 50.0], [60.0, 55.0], [110.0, 50.0]]);
    // The hole is a circle.
    let center = Point::new(50.0, 50.0);
    let on_hole: Vec<f64> = o.path.segments().map(|s| ParamCurve::eval(&s, 0.5).distance(center)).filter(|d| *d < 30.0).collect();
    assert!(!on_hole.is_empty() && on_hole.iter().all(|d| (d - 20.0).abs() < 1e-3), "{on_hole:?}");
}

#[test]
fn plain_text_split_over_groups_one_and_three_reads_alike() {
    let text = sat(&square_with_hole(), None);
    let o = only(&drawing("AC1021", &region_text(&text, true), &[])).unwrap();
    assert!(clean(&o), "{o:?}");
    check(&o, &[[10.0, 10.0]], &[[50.0, 50.0]]);
    // Before version 700 a record starts with its attribute alone.
    let old: String = text.replacen("700 0 1 0", "400 0 1 0", 1).lines().map(|l| format!("{}\n", l.replacen(" $-1 -1 $-1 ", " $-1 ", 1))).collect();
    assert!(old.contains("body $-1 $1 $-1 $-1 #"), "{old}");
    let o = only(&drawing("AC1012", &region_text(&old, false), &[])).unwrap();
    assert!(clean(&o), "{o:?}");
    check(&o, &[[10.0, 10.0]], &[[50.0, 50.0]]);
}

#[test]
fn text_data_reads_only_the_modeler_geometry_groups_and_stops_past_the_limit() {
    let e = [(0, "REGION"), (5, "2A"), (100, "AcDbEntity"), (1, "not data"), (100, "AcDbModelerGeometry"), (1, "700 0"), (3, " 1 0"), (1, "next")];
    let e: Vec<(i32, String)> = e.iter().map(|(c, v)| (*c, v.to_string())).collect();
    let tags = crate::parse(&drawing("AC1015", &e, &[])).unwrap();
    let doc = Document::read(&tags);
    // Group 3 goes on with the line before it; group 1 outside the subclass is not data.
    assert_eq!(text_data(&doc.entities[0]).as_deref(), Some("700 0 1 0\nnext"));
    // Application-defined groups are left out, before the subclass and in it.
    let private = [(102, "{APP"), (100, "AcDbModelerGeometry"), (1, "private"), (102, "}")].map(|(c, v)| (c, v.to_string()));
    let with_private = [&e[..2], &private, &e[2..6], &private, &e[6..]].concat();
    let tags = crate::parse(&drawing("AC1015", &with_private, &[])).unwrap();
    assert_eq!(text_data(&Document::read(&tags).entities[0]).as_deref(), Some("700 0 1 0\nnext"));
    // Without the subclass, the whole record's groups are read.
    let r12: Vec<(i32, String)> = e.iter().filter(|(c, _)| *c != 100).cloned().collect();
    let tags = crate::parse(&drawing("AC1009", &r12, &[])).unwrap();
    assert_eq!(text_data(&Document::read(&tags).entities[0]).as_deref(), Some("not data\n700 0 1 0\nnext"));
    // With the subclass but none of its own groups, the data is binary: no text.
    let empty: Vec<(i32, String)> = e.iter().take(5).cloned().collect();
    let tags = crate::parse(&drawing("AC1027", &empty, &[])).unwrap();
    assert_eq!(text_data(&Document::read(&tags).entities[0]).as_deref(), Some(""));
    assert!(from_text(&"7".repeat(MAX_BYTES + 1), LIMIT).is_none());
    assert!(from_binary(&vec![0; MAX_BYTES + 1], LIMIT).is_none());
    // The groups of one region that together pass the limit are not read.
    let half = "7".repeat(MAX_BYTES / 2 + 1);
    let big = [(0, "REGION".to_string()), (100, "AcDbModelerGeometry".to_string()), (1, half.clone()), (1, half)];
    let tags = crate::parse(&drawing("AC1015", &big, &[])).unwrap();
    assert!(text_data(&Document::read(&tags).entities[0]).is_none());
}

/// Binary data of the same records: tagged values, type names in parts.
fn sab(text: &str) -> Vec<u8> {
    let mut b = b"ACIS BinaryFile".to_vec();
    for v in [700u32, 0, 1, 0] {
        b.extend(v.to_le_bytes());
    }
    let string = |b: &mut Vec<u8>, tag: u8, s: &str| {
        b.push(tag);
        b.push(u8::try_from(s.len()).unwrap());
        b.extend(s.as_bytes());
    };
    string(&mut b, 0x07, "Synthetic");
    b.push(0x06);
    b.extend(1.0f64.to_le_bytes());
    for line in text.lines().skip(3) {
        if line.starts_with("End-of") {
            break;
        }
        let mut words = line.split_whitespace().peekable();
        let kind = words.next().unwrap();
        let parts: Vec<&str> = kind.split('-').collect();
        for (i, p) in parts.iter().enumerate() {
            string(&mut b, if i + 1 == parts.len() { 0x0D } else { 0x0E }, p);
        }
        while let Some(w) = words.next() {
            match w {
                "#" => {}
                "forward" | "forward_v" => b.push(0x0B),
                "reversed" | "reversed_v" => b.push(0x0A),
                "{" => b.push(0x0F),
                "}" => b.push(0x10),
                w if w.starts_with('$') => {
                    b.push(0x0C);
                    b.extend(w[1..].parse::<i32>().unwrap().to_le_bytes());
                }
                w if w.starts_with('@') => {
                    let s = words.next().unwrap();
                    string(&mut b, 0x07, s);
                }
                w => match w.parse::<f64>() {
                    Ok(v) => {
                        b.push(0x06);
                        b.extend(v.to_le_bytes());
                    }
                    Err(_) => string(&mut b, 0x07, w),
                },
            }
        }
        b.push(0x11);
    }
    for p in ["End", "of", "ASM"] {
        string(&mut b, 0x0E, p);
    }
    string(&mut b, 0x0D, "data");
    b
}

/// An ACDSDATA record holding `bytes` for the entity with handle 2A, in 50-byte chunks.
fn acds(bytes: &[u8]) -> Vec<(i32, String)> {
    let mut a = vec![
        (0, "ACDSRECORD".to_string()),
        (90, "1".into()),
        (2, "AcDbDs::ID".into()),
        (280, "10".into()),
        (320, "2A".into()),
        (2, "ASM_Data".into()),
        (280, "15".into()),
        (94, bytes.len().to_string()),
    ];
    for c in bytes.chunks(50) {
        a.push((310, c.iter().map(|b| format!("{b:02X}")).collect()));
    }
    a
}

#[test]
fn binary_data_in_the_acdsdata_section_reads_alike() {
    let bytes = sab(&sat(&square_with_hole(), None));
    let e = vec![(0, "REGION".to_string()), (5, "2A".into()), (8, "0".into()), (100, "AcDbModelerGeometry".into()), (290, "0".into())];
    // ASM's signature in place of ACIS's, as DXF 2018 may write it.
    let asm = [b"ASM BinaryFile4".as_slice(), &bytes[b"ACIS BinaryFile".len()..]].concat();
    for data in [&bytes, &asm] {
        let o = only(&drawing("AC1032", &e, &acds(data))).unwrap();
        assert!(clean(&o), "{o:?}");
        check(&o, &[[10.0, 10.0], [50.0, 75.0]], &[[50.0, 50.0]]);
    }
    // Without its data the region is left out.
    assert!(only(&drawing("AC1027", &e, &[])).is_none());
    // Data shorter than its declared size is left out too.
    let mut short = acds(&bytes);
    short[7].1 = (bytes.len() + 1).to_string();
    assert!(only(&drawing("AC1032", &e, &short)).is_none());
    // A chunk with an odd number of digits or a character that is not a hex digit fails to read.
    let mut out = Vec::new();
    assert!(hex_bytes("0aFf", &mut out));
    assert_eq!(out, [0x0A, 0xFF]);
    for hex in ["0aF", "0aZZ", "0 aF"] {
        assert!(!hex_bytes(hex, &mut Vec::new()), "{hex}");
    }
    // Data longer than the limit is left out, unless its declared size cuts it within the limit.
    let sized = |len: usize, size: Option<usize>| sized_region(vec![7; len], size, 8).map(|b| b.len());
    assert_eq!(sized(10, None), None);
    assert_eq!(sized(10, Some(9)), None);
    assert_eq!(sized(10, Some(11)), None);
    assert_eq!(sized(10, Some(5)), Some(5));
    assert_eq!(sized(8, None), Some(8));
}

#[test]
fn reversed_coedges_and_edges_run_their_curves_backwards() {
    // A quarter of a circle from (100, 0) to (0, 100): on a counter-clockwise circle run along
    // it, or on a clockwise one run against it, with the edge stored either way round.
    for (down, flip, against) in [(false, true, true), (true, false, true), (true, true, false), (false, false, false)] {
        let quarter = E { a: [100.0, 0.0], b: [0.0, 100.0], curve: Curve::Circle { c: [0.0, 0.0], r: 100.0, down }, flip, against };
        let flipped_line = E { flip: true, against: true, ..line([0.0, 100.0], [0.0, 0.0]) };
        let quadrant = vec![line([0.0, 0.0], [100.0, 0.0]), quarter, flipped_line];
        let o = text_outline(&sat(&[quadrant], None)).unwrap();
        assert!(clean(&o), "{o:?}");
        // A quarter disc, not the three quarters the other way round.
        check(&o, &[[20.0, 20.0], [10.0, 50.0], [65.0, 65.0]], &[[80.0, 80.0], [-50.0, 50.0], [50.0, -50.0]]);
        let b = o.path.bounding_box();
        assert!((b.width() - 100.0).abs() < 1e-6 && (b.height() - 100.0).abs() < 1e-6, "{down} {flip} {against}: {b:?}");
    }
}

#[test]
fn a_spline_edge_keeps_only_its_part_of_the_curve() {
    // A parabola from (0, 0) through (100, -50) to (200, 0); the edge runs its first half,
    // stored from its end and run reversed.
    let curve = "intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 2 open 2 0 2 1 2 0 0 0 100 -100 0 200 0 0 0 } I I".to_string();
    let half = E { a: [0.0, 0.0], b: [100.0, -50.0], curve: Curve::Raw(curve), flip: true, against: true };
    let shape = vec![half, line([100.0, -50.0], [100.0, 50.0]), line([100.0, 50.0], [0.0, 0.0])];
    let o = text_outline(&sat(&[shape], None)).unwrap();
    assert!(clean(&o), "{o:?}");
    let b = o.path.bounding_box();
    assert!((b.width() - 100.0).abs() < 1e-6, "only the first half of the curve: {b:?}");
    assert!((b.height() - 100.0).abs() < 1e-6, "down to the curve's midpoint: {b:?}");
    // Below the chord from (0, 0) to (100, -50), above the curve.
    check(&o, &[[50.0, -30.0], [90.0, 0.0]], &[[50.0, -45.0], [150.0, 0.0]]);
}

#[test]
fn a_spline_edge_is_ambiguous_when_an_endpoint_lies_on_separate_parts_of_its_curve() {
    // The first and last spans both pass through (0, 0), away from their ends.
    let curve = "intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 1 open 4 0 2 1 1 2 1 3 2 -100 -100 0 100 100 0 -100 100 0 100 -100 0 } I I";
    for back in [false, true] {
        let (a, b) = if back { ([100.0, 100.0], [0.0, 0.0]) } else { ([0.0, 0.0], [100.0, 100.0]) };
        let edge = E { a, b, curve: Curve::Raw(curve.into()), flip: false, against: back };
        let shape = vec![edge, line(b, [100.0, 0.0]), line([100.0, 0.0], a)];
        let o = text_outline(&sat(&[shape], None)).unwrap();
        assert!(o.ambiguous && !o.approximated && !o.broken, "{o:?}");
        assert!(!o.path.elements().is_empty());
    }
}

#[test]
fn a_spline_edge_is_ambiguous_when_an_endpoint_is_at_one_cubic_spans_crossing() {
    let curve = "intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 3 open 2 0 3 1 3 36 -18 0 -28 26 0 -28 -26 0 36 18 0 } I I";
    let edge = E { a: [0.0, 0.0], b: [36.0, 18.0], curve: Curve::Raw(curve.into()), flip: false, against: false };
    let shape = vec![edge, line([36.0, 18.0], [36.0, 0.0]), line([36.0, 0.0], [0.0, 0.0])];
    let o = text_outline(&sat(&[shape], None)).unwrap();
    assert!(o.ambiguous && !o.approximated && !o.broken, "{o:?}");
    assert!(!o.path.elements().is_empty());
}

#[test]
fn a_closed_spline_edge_keeps_the_loop_at_one_cubic_spans_crossing() {
    // The curve crosses (0, 0) at 0.25 and 0.75; the loop reaches (-12, 0) at 0.5.
    let curve = "intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 3 open 2 0 3 1 3 36 -18 0 -28 26 0 -28 -26 0 36 18 0 } I I";
    for back in [false, true] {
        let edge = E { a: [0.0, 0.0], b: [0.0, 0.0], curve: Curve::Raw(curve.into()), flip: false, against: back };
        let o = text_outline(&sat(&[vec![edge]], None)).unwrap();
        assert!(clean(&o), "{o:?}");
        check(&o, &[[-6.0, 0.0]], &[[30.0, 0.0]]);
    }
}

#[test]
fn a_closed_spline_ring_is_ambiguous_only_when_its_vertex_is_at_the_crossing() {
    // The first and third spans cross (0, 0) halfway along each; the seam is (-100, -100).
    let curve = "intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 1 closed 5 0 2 1 1 2 1 3 1 4 2 -100 -100 0 100 100 0 -100 100 0 100 -100 0 -100 -100 0 } I I";
    for a in [[0.0, 0.0], [-100.0, -100.0]] {
        for back in [false, true] {
            let edge = E { a, b: a, curve: Curve::Raw(curve.into()), flip: false, against: back };
            let o = text_outline(&sat(&[vec![edge]], None)).unwrap();
            assert_eq!(o.ambiguous, a == [0.0, 0.0], "{a:?} {back}");
            assert!(!o.approximated && !o.broken, "{o:?}");
            check(&o, &[[0.0, 50.0], [0.0, -50.0]], &[[75.0, 0.0], [-75.0, 0.0]]);
        }
    }
}

#[test]
fn spline_joints_and_a_closed_curves_seam_are_not_ambiguous() {
    for (curve, a) in [
        ("intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 1 open 3 0 2 1 1 2 2 0 0 0 100 0 0 100 100 0 } I I", [100.0, 0.0]),
        (
            "intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 1 closed 5 0 2 1 1 2 1 3 1 4 2 0 0 0 100 0 0 100 100 0 0 100 0 0 0 0 } I I",
            [0.0, 0.0],
        ),
    ] {
        let edge = E { a, b: [100.0, 100.0], curve: Curve::Raw(curve.into()), flip: false, against: false };
        let shape = vec![edge, line([100.0, 100.0], [0.0, 100.0]), line([0.0, 100.0], a)];
        let o = text_outline(&sat(&[shape], None)).unwrap();
        assert!(clean(&o), "{o:?}");
        assert!(!o.path.elements().is_empty());
    }
}

#[test]
fn a_transform_places_the_body() {
    // Twice the size, moved 1000 along x.
    let o = text_outline(&sat(&[square(0.0, 10.0)], Some("1 0 0 0 1 0 0 0 1 1000 0 0 2"))).unwrap();
    let b = o.path.bounding_box();
    assert!((b.width() - 20.0).abs() < 1e-9 && (b.height() - 20.0).abs() < 1e-9, "{b:?}");
    assert!(b.contains(Point::new(1010.0, 10.0)), "{b:?}");
}

#[test]
fn missing_or_unreadable_body_transforms_leave_the_region_out() {
    let text = sat(&[square(0.0, 10.0)], Some("1 0 0 0 1 0 0 0 1 1000 0 0 2"));
    for damaged in [
        text.replacen("body $-1 -1 $-1 $1 $-1 $5", "body $-1 -1 $-1 $1 $-1 $99999", 1),
        text.replacen("body $-1 -1 $-1 $1 $-1 $5", "body $-1 -1 $-1 $1 $-1 $4", 1),
        text.replacen("1 0 0 0 1 0 0 0 1 1000 0 0 2 no_rotate", "1 0 0 0 1 0 0 0 1 1000 0 no_rotate", 1),
        text.replacen("1000 0 0 2 no_rotate", "1000 0 0 no_rotate", 1),
        text.replacen("1000 0 0 2 no_rotate", "1000 0 0 unreadable no_rotate", 1),
        text.replacen("1 0 0 0 1 0 0 0 1 1000", "1 unreadable 0 0 0 1 0 0 0 1 1000", 1),
    ] {
        assert_ne!(damaged, text);
        assert!(text_outline(&damaged).is_none(), "{damaged}");
    }
}

#[test]
fn missing_or_unreadable_edge_and_coedge_senses_leave_the_region_out() {
    let text = sat(&[square(0.0, 10.0)], None);
    for before in ["$8 forward $6", "$13 forward @7 unknown"] {
        assert!(text.contains(before), "{text}");
        for sense in ["", "unreadable"] {
            let damaged = text.replacen(before, &before.replace("forward", sense), 1);
            assert!(text_outline(&damaged).is_none(), "{before} {sense}");
        }
    }
}

#[test]
fn missing_curve_records_come_in_straight_and_approximated() {
    let text = sat(&square_with_hole(), None);
    let before = "$42 forward @7 unknown";
    assert!(text.contains(before), "{text}");
    let o = text_outline(&text.replacen(before, "$99999 forward @7 unknown", 1)).unwrap();
    assert!(o.approximated && !o.broken && !o.ambiguous, "{o:?}");
    check(&o, &[[10.0, 10.0], [50.0, 50.0]], &[[110.0, 50.0]]);
}

#[test]
fn disconnected_edges_are_broken_even_when_the_coedge_ring_is_complete() {
    let mut edges = square(0.0, 100.0);
    edges[1].a[0] += 5.0;
    edges[1].b[0] += 5.0;
    let mut closing = square(0.0, 100.0);
    closing[3].b[0] += 5.0;
    for edges in [edges, closing] {
        let o = text_outline(&sat(&[edges], None)).unwrap();
        assert!(o.broken, "{o:?}");
        check(&o, &[[50.0, 50.0]], &[[110.0, 50.0]]);
    }
}

#[test]
fn disconnected_edges_are_broken_wherever_the_body_is_placed() {
    let far = Some("1 0 0 0 1 0 0 0 1 1e9 -1e9 0 1");
    let mut gap = square(0.0, 100.0);
    gap[1].a[0] += 5.0;
    gap[1].b[0] += 5.0;
    let o = text_outline(&sat(&[gap], far)).unwrap();
    assert!(o.broken, "{o:?}");
    // Edges that meet exactly stay clean there.
    let o = text_outline(&sat(&square_with_hole(), far)).unwrap();
    assert!(clean(&o), "{o:?}");
    check(&o, &[[1e9 + 10.0, -1e9 + 10.0]], &[[1e9 + 50.0, -1e9 + 50.0]]);
}

#[test]
fn a_gap_between_small_edges_is_broken_whichever_edge_the_ring_starts_at() {
    let edges = [line([0.0, 0.0], [1.0, 0.0]), line([1.001, 0.0], [1.0, 1.0]), line([1.0, 1.0], [1e6, 1e6]), line([1e6, 1e6], [0.0, 0.0])];
    for start in 0..edges.len() {
        let mut ring = edges.to_vec();
        ring.rotate_left(start);
        let o = text_outline(&sat(&[ring], None)).unwrap();
        assert!(o.broken, "starting at edge {start}: {o:?}");
    }
    // Exact joins stay clean in every rotation.
    let edges = [line([0.0, 0.0], [1.0, 0.0]), line([1.0, 0.0], [1.0, 1.0]), line([1.0, 1.0], [1e6, 1e6]), line([1e6, 1e6], [0.0, 0.0])];
    for start in 0..edges.len() {
        let mut ring = edges.to_vec();
        ring.rotate_left(start);
        let o = text_outline(&sat(&[ring], None)).unwrap();
        assert!(clean(&o), "starting at edge {start}: {o:?}");
    }
}

#[test]
fn a_closed_spline_edge_keeps_its_small_loop_beside_a_long_unused_tail() {
    // The curve visits (0, 0) at its start and again after the triangle (0, 0), (1, 0), (1, 1),
    // then runs far away.
    let curve = "intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 1 open 6 0 2 1 1 2 1 3 1 4 1 5 2 0 0 0 1 0 0 1 1 0 0 0 0 1000000 0 0 1000000 1000000 0 } I I";
    let edge = E { a: [0.0, 0.0], b: [0.0, 0.0], curve: Curve::Raw(curve.into()), flip: false, against: false };
    let o = text_outline(&sat(&[vec![edge]], None)).unwrap();
    assert!(clean(&o), "{o:?}");
    check(&o, &[[0.7, 0.3]], &[[500_000.0, 100_000.0], [0.3, 0.7]]);
    // A tail that only passes near (0, 0) after the loop does not count as a third visit.
    let curve = "intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 1 open 7 0 2 1 1 2 1 3 1 4 1 5 1 6 2 0 0 0 10 0 0 10 10 0 0 0 0 0 0.5 0 0.5 0.5 0 0.5 1000000 0 } I I";
    let edge = E { a: [0.0, 0.0], b: [0.0, 0.0], curve: Curve::Raw(curve.into()), flip: false, against: false };
    let o = text_outline(&sat(&[vec![edge]], None)).unwrap();
    assert!(clean(&o), "{o:?}");
    check(&o, &[[7.0, 3.0]], &[[0.25, 1000.0], [3.0, 7.0]]);
    // Several short spans leaving (0, 0) after the loop are one visit, and a tail that starts
    // near (0, 0) without reaching it is none.
    for (a, b) in [("2e-7", "4e-7"), ("2e-4", "4e-4")] {
        let curve = format!(
            "intcurve-curve $-1 -1 $-1 forward {{ exactcur 0 nubs 1 open 7 0 2 1 1 2 1 3 1 4 1 5 1 6 2 0 0 0 10 0 0 10 10 0 0 0 0 {a} 0 0 {b} 0 0 {b} 1000000 0 }} I I"
        );
        let edge = E { a: [0.0, 0.0], b: [0.0, 0.0], curve: Curve::Raw(curve), flip: false, against: false };
        let o = text_outline(&sat(&[vec![edge]], None)).unwrap();
        assert!(clean(&o), "{a}: {o:?}");
        check(&o, &[[7.0, 3.0]], &[[0.0, 1000.0], [3.0, 7.0]]);
    }
    // A return that misses (0, 0) by 1e-8, inside the endpoint tolerance, is the second visit.
    let curve =
        "intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 1 open 6 0 2 1 1 2 1 3 1 4 1 5 2 0 0 0 10 0 0 10 10 0 0 1e-8 0 0 10 0 -10 10 0 } I I";
    let edge = E { a: [0.0, 0.0], b: [0.0, 0.0], curve: Curve::Raw(curve.into()), flip: false, against: false };
    let o = text_outline(&sat(&[vec![edge]], None)).unwrap();
    assert!(clean(&o), "{o:?}");
    check(&o, &[[7.0, 3.0]], &[[3.0, 7.0], [-5.0, 6.0]]);
    // A long unused span among the segments nearest (0, 0) does not widen the match, so the
    // tail's corner at (0.5, 0.5) is not a third visit, whichever way the controls run.
    let mut ctrl = [[-1e6, 0.0], [0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 0.0], [0.0, 10.0], [0.5, 10.0], [0.5, 0.5], [1e6, 0.5], [1e6, 1e6]];
    for reversed in [false, true] {
        if reversed {
            ctrl.reverse();
        }
        let pts: String = ctrl.iter().map(|c| format!(" {} {} 0", c[0], c[1])).collect();
        let curve = format!("intcurve-curve $-1 -1 $-1 forward {{ exactcur 0 nubs 1 open 10 0 2 1 1 2 1 3 1 4 1 5 1 6 1 7 1 8 1 9 2{pts} }} I I");
        let edge = E { a: [0.0, 0.0], b: [0.0, 0.0], curve: Curve::Raw(curve), flip: false, against: false };
        let o = text_outline(&sat(&[vec![edge]], None)).unwrap();
        assert!(clean(&o), "reversed {reversed}: {o:?}");
        check(&o, &[[7.0, 3.0]], &[[3.0, 7.0], [0.25, 5.0], [-5.0, 0.1]]);
    }
}

#[test]
fn a_closed_degree_four_spline_edge_of_straight_spans_keeps_its_small_loop() {
    // Degree-four spans that are straight lines through these vertices fit exactly, so the
    // passage at (0, 2), 2 away from (0, 0), is not a third visit of (0, 0).
    let vertices = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 0.0], [0.0, 10.0], [-10.0, 10.0], [-10.0, 2.0], [0.0, 2.0], [10.0, 2.0], [1e6, 1e6]];
    let mut knots = "0 5".to_string();
    for k in 1..vertices.len() - 1 {
        knots.push_str(&format!(" {k} 4"));
    }
    knots.push_str(&format!(" {} 5", vertices.len() - 1));
    let mut ctrl = String::new();
    for w in vertices.windows(2) {
        for j in 0..4 {
            let t = j as f64 / 4.0;
            ctrl.push_str(&format!(" {} {} 0", w[0][0] + t * (w[1][0] - w[0][0]), w[0][1] + t * (w[1][1] - w[0][1])));
        }
    }
    let last = vertices[vertices.len() - 1];
    ctrl.push_str(&format!(" {} {} 0", last[0], last[1]));
    let curve = format!("intcurve-curve $-1 -1 $-1 forward {{ exactcur 0 nubs 4 open {} {knots}{ctrl} }} I I", vertices.len());
    let edge = E { a: [0.0, 0.0], b: [0.0, 0.0], curve: Curve::Raw(curve), flip: false, against: false };
    let o = text_outline(&sat(&[vec![edge]], None)).unwrap();
    assert!(clean(&o), "{o:?}");
    check(&o, &[[7.0, 3.0]], &[[3.0, 7.0], [-5.0, 6.0], [500_000.0, 100_000.0]]);
}

#[test]
fn an_outline_with_a_point_that_is_not_a_number_is_left_out() {
    // Finite numbers that overflow: x at (2, 2) is 2e308 - 2e308, not a number, while the
    // other corners stay finite, and so does the bounding box.
    let corners = vec![line([0.0, 0.0], [1.0, 0.0]), line([1.0, 0.0], [2.0, 2.0]), line([2.0, 2.0], [0.0, 1.0]), line([0.0, 1.0], [0.0, 0.0])];
    let text = sat(std::slice::from_ref(&corners), Some("1e308 0 0 -1e308 1 0 0 0 1 0 0 0 1"));
    assert!(text_outline(&text).is_none());
    assert!(text_outline(&sat(&[corners], None)).is_some());
}

#[test]
fn topology_chains_are_charged_as_they_are_followed() {
    let m = sat_model(&sat(&[square(0.0, 10.0)], None)).unwrap();
    let mut broken = false;
    // The square's ring of four coedges starts at record 7.
    let mut visits = MAX_VISITS - 4;
    assert_eq!(m.chain(7, "coedge", 0, &mut broken, &mut visits).map(|r| r.len()), Some(4));
    let mut visits = MAX_VISITS - 2;
    assert!(m.chain(7, "coedge", 0, &mut broken, &mut visits).is_none());
    // It stops at the record past the limit.
    assert_eq!(visits, MAX_VISITS + 1);
    assert!(!broken);
}

#[test]
fn a_backward_spline_edge_across_a_seam_that_differs_by_rounding_is_one_path_from_its_start() {
    // A closed square whose seam ends differ by 1e-8; the edge runs back from (50, 0) across the
    // seam to (0, 50).
    let curve = "intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 1 closed 5 0 2 1 1 2 1 3 1 4 2 0 0 0 100 0 0 100 100 0 0 100 0 0 1e-8 0 } I I";
    let edge = E { a: [50.0, 0.0], b: [0.0, 50.0], curve: Curve::Raw(curve.into()), flip: false, against: true };
    let shape = vec![edge, line([0.0, 50.0], [50.0, 50.0]), line([50.0, 50.0], [50.0, 0.0])];
    let o = text_outline(&sat(&[shape], None)).unwrap();
    assert!(clean(&o), "{o:?}");
    let starts: Vec<Point> = o.path.elements().iter().filter_map(|e| if let PathEl::MoveTo(p) = e { Some(*p) } else { None }).collect();
    assert_eq!(starts, [Point::new(50.0, 0.0)]);
    check(&o, &[[25.0, 25.0], [5.0, 5.0]], &[[75.0, 25.0], [25.0, 75.0]]);
}

#[test]
fn an_open_spline_edge_runs_to_the_match_of_its_end_that_follows_its_start() {
    // The edge runs forward from (100, 100), the end of the first span, to (0, 0), which the
    // curve passes in its first span and again in its third: the third follows the start.
    let curve = "intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 1 open 4 0 2 1 1 2 1 3 2 -100 -100 0 100 100 0 -100 100 0 100 -100 0 } I I";
    let edge = E { a: [100.0, 100.0], b: [0.0, 0.0], curve: Curve::Raw(curve.into()), flip: false, against: false };
    let shape = vec![edge, line([0.0, 0.0], [100.0, 0.0]), line([100.0, 0.0], [100.0, 100.0])];
    let o = text_outline(&sat(&[shape], None)).unwrap();
    assert!(o.ambiguous && !o.approximated && !o.broken, "{o:?}");
    let b = o.path.bounding_box();
    assert!((b.x0 + 100.0).abs() < 1e-6 && (b.x1 - 100.0).abs() < 1e-6, "through (-100, 100): {b:?}");
    let first = o.path.elements().first().and_then(|e| e.end_point());
    assert_eq!(first, Some(Point::new(100.0, 100.0)));
}

#[test]
fn unknown_curves_come_in_straight_and_damaged_data_is_left_out() {
    let mut edges = square(0.0, 100.0);
    edges[0].curve = Curve::Raw("helix-curve $-1 -1 $-1 0 0 0".into());
    let o = text_outline(&sat(&[edges], None)).unwrap();
    assert!(o.approximated, "{o:?}");
    check(&o, &[[50.0, 50.0]], &[]);
    // A ring of coedges whose second points at itself ends there; a body pointing out of range
    // and text that isn't data are left out.
    let ring = sat(&[square(0.0, 10.0)], None);
    assert!(ring.contains("coedge $-1 -1 $-1 $21 $7 $-1"));
    let ring = ring.replace("coedge $-1 -1 $-1 $21 $7 $-1", "coedge $-1 -1 $-1 $14 $7 $-1");
    let wild = sat(&[square(0.0, 10.0)], None).replace("body $-1 -1 $-1 $1", "body $-1 -1 $-1 $99999");
    let mut e = region_text(&ring, false);
    for text in [wild.as_str(), "not data", "700 0 1 0\n"] {
        e.extend(region_text(text, false));
    }
    let all = outlines_with(&drawing("AC1015", &e, &[]), LIMIT);
    assert_eq!(all.len(), 4);
    assert!(all[1..].iter().all(Option::is_none), "{all:?}");
    let o = all[0].as_ref().unwrap();
    assert!(o.broken, "{o:?}");
    // The ring's two edges and the line that closes them.
    check(o, &[[8.0, 2.0]], &[[2.0, 8.0]]);
    // A hole whose ring of coedges is missing is reported, not dropped quietly.
    let holed = sat(&[square(0.0, 100.0), square(40.0, 60.0)], None);
    assert!(holed.contains("loop $-1 -1 $-1 $-1 $36 $3"), "{holed}");
    let o = text_outline(&holed.replace("loop $-1 -1 $-1 $-1 $36 $3", "loop $-1 -1 $-1 $-1 $99999 $3")).unwrap();
    assert!(o.broken, "{o:?}");
}

#[test]
fn shared_topology_chains_are_walked_within_a_limit() {
    // 100 lumps share one chain of 100 shells, each shell one chain of 100 faces: the first face
    // a square, the others without loops. That is 1,000,000 faces visited, over the limit of
    // records visited, though only 40,000 coedges.
    let one = sat(&[square(0.0, 10.0)], None);
    let mut recs: Vec<String> = one.lines().skip(3).take_while(|l| !l.starts_with("End-of")).map(str::to_string).collect();
    let (lumps, shells, faces) = (recs.len(), recs.len() + 100, recs.len() + 200);
    recs[0] = format!("body $-1 -1 $-1 ${lumps} $-1 $-1 #");
    let next = |i: usize, n: usize, at: usize| if i + 1 < n { format!("${}", at + i + 1) } else { "$-1".into() };
    for i in 0..100 {
        recs.push(format!("lump $-1 -1 $-1 {} ${shells} $0 #", next(i, 100, lumps)));
    }
    for i in 0..100 {
        recs.push(format!("shell $-1 -1 $-1 {} $-1 ${faces} $-1 ${lumps} #", next(i, 100, shells)));
    }
    for i in 0..100 {
        let lp = if i == 0 { "$6" } else { "$-1" };
        recs.push(format!("face $-1 -1 $-1 {} {lp} ${shells} $-1 $4 forward single #", next(i, 100, faces)));
    }
    let text = format!("{}\n{}\nEnd-of-ACIS-data\n", one.lines().take(3).collect::<Vec<_>>().join("\n"), recs.join("\n"));
    assert!(text_outline(&text).is_none());
    // One lump, shell and face of the same records come in.
    let small = text.replacen(&format!("lump $-1 -1 $-1 ${} ", lumps + 1), "lump $-1 -1 $-1 $-1 ", 1);
    let small = small.replacen(&format!("shell $-1 -1 $-1 ${} ", shells + 1), "shell $-1 -1 $-1 $-1 ", 1);
    let small = small.replacen(&format!("face $-1 -1 $-1 ${} ", faces + 1), "face $-1 -1 $-1 $-1 ", 1);
    let o = text_outline(&small).unwrap();
    assert!(clean(&o), "{o:?}");
    check(&o, &[[5.0, 5.0]], &[[15.0, 5.0]]);
}

#[test]
fn broken_topology_chains_are_reported_when_the_next_record_is_missing_or_the_wrong_type() {
    let text = sat(&[square(0.0, 100.0), square(40.0, 60.0)], None);
    for (before, prefix) in [
        ("lump $-1 -1 $-1 $-1", "lump $-1 -1 $-1"),
        ("shell $-1 -1 $-1 $-1", "shell $-1 -1 $-1"),
        ("face $-1 -1 $-1 $-1", "face $-1 -1 $-1"),
        ("loop $-1 -1 $-1 $35", "loop $-1 -1 $-1"),
    ] {
        for next in ["$99999", "$4"] {
            assert!(text.contains(before), "{before}");
            let o = text_outline(&text.replacen(before, &format!("{prefix} {next}"), 1)).unwrap();
            assert!(o.broken, "{before} {next}: {o:?}");
            check(&o, &[[10.0, 10.0]], &[[110.0, 10.0]]);
        }
    }
}

#[test]
fn shared_spline_loops_are_left_out_when_their_generated_outline_passes_the_element_limit() {
    // Many faces share one loop. Its degree-one spline follows a square with many knot spans,
    // so generated elements reach their limit well before topology visits do.
    let spans = 1024;
    let mut curve = format!("intcurve-curve $-1 -1 $-1 forward {{ exactcur 0 nubs 1 closed {} 0 2", spans + 1);
    for i in 1..spans {
        curve.push_str(&format!(" {i} 1"));
    }
    curve.push_str(&format!(" {spans} 2"));
    for i in 0..=spans {
        let t = (i % (spans / 4)) as f64 / (spans / 4) as f64;
        let (x, y) = match i / (spans / 4) {
            0 => (t, 0.0),
            1 => (1.0, t),
            2 => (1.0 - t, 1.0),
            _ => (0.0, 1.0 - t),
        };
        let (x, y) = if i == spans { (0.0, 0.0) } else { (x, y) };
        curve.push_str(&format!(" {x} {y} 0"));
    }
    curve.push_str(" } I I");
    let edge = E { a: [0.0, 0.0], b: [0.0, 0.0], curve: Curve::Raw(curve), flip: false, against: false };
    let one = sat(&[vec![edge]], None);
    let o = text_outline(&one).unwrap();
    assert!(clean(&o), "{o:?}");
    check(&o, &[[0.5, 0.5]], &[[1.5, 0.5]]);
    // One loop is within a limit of its own size and past one element less.
    let size = o.path.elements().len();
    let dxf = drawing("AC1015", &region_text(&one, false), &[]);
    assert!(outlines_with(&dxf, size)[0].is_some());
    assert!(outlines_with(&dxf, size - 1)[0].is_none());
    let mut recs: Vec<String> = one.lines().skip(3).take_while(|l| !l.starts_with("End-of")).map(str::to_string).collect();
    let faces = recs.len();
    // Ten uses of a loop of `size` elements pass a limit of five loops, though not that of the
    // records visited.
    let count = 10;
    recs[2] = format!("shell $-1 -1 $-1 $-1 $-1 ${faces} $-1 $1 #");
    for i in 0..count {
        let next = if i + 1 < count { format!("${}", faces + i + 1) } else { "$-1".into() };
        recs.push(format!("face $-1 -1 $-1 {next} $6 $2 $-1 $4 forward single #"));
    }
    let text = format!("{}\n{}\nEnd-of-ACIS-data\n", one.lines().take(3).collect::<Vec<_>>().join("\n"), recs.join("\n"));
    let dxf = drawing("AC1015", &region_text(&text, false), &[]);
    assert!(outlines_with(&dxf, size * count)[0].is_some());
    assert!(outlines_with(&dxf, size * 5)[0].is_none());
}

#[test]
fn cubic_crossings_have_two_distinct_parameters() {
    let cubic = kurbo::CubicBez::new((36.0, -18.0), (-28.0, 26.0), (-28.0, -26.0), (36.0, 18.0));
    let (s, t) = cubic_crossing(cubic).unwrap();
    assert!((s - 0.25).abs() < 1e-12 && (t - 0.75).abs() < 1e-12, "{s}, {t}");
    let plain = kurbo::CubicBez::new((0.0, 0.0), (30.0, 50.0), (70.0, -50.0), (100.0, 0.0));
    assert!(cubic_crossing(plain).is_none());
}

#[test]
fn deciphering_maps_each_character_back_and_drops_the_caret_space() {
    // "Ab@_ 7#" ciphered: A→^ (and a space), b→=, @→_, _→@, 7→h, #→|.
    assert_eq!(decipher("^ =_@ h|"), "Ab@_ 7#");
}

/// A closed square spline's text (its seam at (0, 0)).
const SQUARE_RING: &str =
    "intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 1 closed 5 0 2 1 1 2 1 3 1 4 2 0 0 0 100 0 0 100 100 0 0 100 0 0 0 0 } I I";

#[test]
fn a_spline_ring_edge_with_two_vertex_records_at_one_point_is_the_whole_ring() {
    let edge = E { a: [0.0, 0.0], b: [0.0, 0.0], curve: Curve::Raw(SQUARE_RING.into()), flip: false, against: false };
    let text = sat(&[vec![edge]], None);
    let one = text_outline(&text).unwrap();
    assert!(clean(&one), "{one:?}");
    // The edge's end vertex is the next record: another one, at the same point.
    assert!(text.contains("edge $-1 -1 $-1 $9 0 $9 1 "), "{text}");
    let o = text_outline(&text.replace("edge $-1 -1 $-1 $9 0 $9 1 ", "edge $-1 -1 $-1 $9 0 $10 1 ")).unwrap();
    assert!(clean(&o), "{o:?}");
    check(&o, &[[50.0, 50.0], [5.0, 5.0]], &[[150.0, 50.0]]);
}

#[test]
fn a_spline_ring_edge_with_two_vertex_records_at_a_point_off_the_curve_comes_in_straight() {
    let edge = E { a: [50.0, 50.0], b: [50.0, 50.0], curve: Curve::Raw(SQUARE_RING.into()), flip: false, against: false };
    let text = sat(&[vec![edge]], None);
    assert!(text.contains("edge $-1 -1 $-1 $9 0 $9 1 "), "{text}");
    let o = text_outline(&text.replace("edge $-1 -1 $-1 $9 0 $9 1 ", "edge $-1 -1 $-1 $9 0 $10 1 ")).unwrap();
    assert!(o.approximated, "{o:?}");
    // The straight line from the vertex to itself, not the ring.
    assert!(o.path.bounding_box().area() < 1e-9, "{o:?}");
}

#[test]
fn a_closed_edge_on_an_open_spline_is_ambiguous_only_with_more_than_two_matches() {
    // A parabola from (0, 0) to (200, 0): the vertex is on it once, or off it.
    let curve = "intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 2 open 2 0 2 1 2 0 0 0 100 -100 0 200 0 0 0 } I I";
    for a in [[0.0, 0.0], [0.0, 10.0]] {
        let edge = E { a, b: a, curve: Curve::Raw(curve.into()), flip: false, against: false };
        let o = text_outline(&sat(&[vec![edge]], None)).unwrap();
        assert!(!o.ambiguous && !o.approximated, "{a:?}: {o:?}");
    }
    // The parts of a spline that cross three times at the vertex stay ambiguous.
    let curve = "intcurve-curve $-1 -1 $-1 forward { exactcur 0 nubs 1 open 5 0 2 1 1 2 1 3 1 4 2 -100 -100 0 100 100 0 -100 100 0 100 -100 0 -100 -100 0 } I I";
    let edge = E { a: [0.0, 0.0], b: [0.0, 0.0], curve: Curve::Raw(curve.into()), flip: false, against: false };
    assert!(text_outline(&sat(&[vec![edge]], None)).unwrap().ambiguous);
}

#[test]
fn splines_the_converter_does_not_take_are_not_read_and_come_in_straight() {
    let toks = |s: &str| s.split_whitespace().map(sat_tok).collect::<Vec<_>>();
    // Degree 1 with 3 points reads; degrees past the converter's limit and multiplicities that
    // no control points could go with do not.
    assert!(bspline(&toks("nubs 1 open 2 0 2 1 2 0 0 0 1 1 0")).is_some());
    let high = crate::paths::MAX_SPLINE_DEGREE + 1;
    assert!(bspline(&toks(&format!("nubs {high} open 2 0 {} 1 {} 0 0 0 1 1 0", high + 1, high + 1))).is_none());
    let many = "0 11 ".repeat(1000);
    assert!(bspline(&toks(&format!("nubs 10 open 1000 {many} 0 0 0 1 1 0 2 2 0"))).is_none());
    let mut edges = square(0.0, 100.0);
    edges[0].curve =
        Curve::Raw(format!("intcurve-curve $-1 -1 $-1 forward {{ exactcur 0 nubs {high} open 2 0 {} 1 {} 0 0 0 1 1 0 }} I I", high + 1, high + 1));
    let o = text_outline(&sat(&[edges], None)).unwrap();
    assert!(o.approximated, "{o:?}");
}

#[test]
fn a_sat_number_that_overflows_leaves_its_ellipse_out_instead_of_shifting_its_values() {
    // The center's z is not a number; read as a word, the values after it would move up.
    let at = |z: &str| {
        let curve = format!("ellipse-curve $-1 -1 $-1 50 50 {z} 0 0 1 20 0 0 1 I I");
        let edge = E { a: [70.0, 50.0], b: [70.0, 50.0], curve: Curve::Raw(curve), flip: false, against: false };
        text_outline(&sat(&[vec![edge]], None)).unwrap()
    };
    let o = at("0");
    assert!(clean(&o), "{o:?}");
    check(&o, &[[50.0, 50.0]], &[[100.0, 50.0]]);
    assert!(at("1e400").approximated);
}

#[test]
fn a_binary_vector_before_the_first_record_is_a_header_value() {
    let text = sat(&[square(0.0, 10.0)], None);
    let plain = sab(&text);
    // Right after the magic, the four numbers, and the product and tolerance values.
    let at = b"ACIS BinaryFile".len() + 16 + 2 + "Synthetic".len() + 9;
    for tag in [0x13u8, 0x14, 0x16] {
        let mut b = plain[..at].to_vec();
        b.push(tag);
        b.extend(std::iter::repeat_n(1.5f64.to_le_bytes(), if tag == 0x16 { 2 } else { 3 }).flatten());
        b.extend(&plain[at..]);
        let o = from_binary(&b, LIMIT).unwrap();
        assert!(clean(&o), "{tag}: {o:?}");
        check(&o, &[[5.0, 5.0]], &[[15.0, 5.0]]);
    }
}

#[test]
fn a_shared_spline_is_charged_for_its_spans_at_each_use() {
    // An open zigzag of 200 spans; the edge runs its first span. Many faces share the loop:
    // each use looks along all 200 spans for the edge's ends.
    let spans = 200;
    let mut curve = format!("intcurve-curve $-1 -1 $-1 forward {{ exactcur 0 nubs 1 open {} 0 2", spans + 1);
    for i in 1..spans {
        curve.push_str(&format!(" {i} 1"));
    }
    curve.push_str(&format!(" {spans} 2"));
    for i in 0..=spans {
        curve.push_str(&format!(" {i} {} 0", i % 2));
    }
    curve.push_str(" } I I");
    let edge = E { a: [0.0, 0.0], b: [1.0, 1.0], curve: Curve::Raw(curve), flip: false, against: false };
    let one = sat(&[vec![edge, line([1.0, 1.0], [0.0, 0.0])]], None);
    let shared = |count: usize| {
        let mut recs: Vec<String> = one.lines().skip(3).take_while(|l| !l.starts_with("End-of")).map(str::to_string).collect();
        let faces = recs.len();
        recs[2] = format!("shell $-1 -1 $-1 $-1 $-1 ${faces} $-1 $1 #");
        for i in 0..count {
            let next = if i + 1 < count { format!("${}", faces + i + 1) } else { "$-1".into() };
            recs.push(format!("face $-1 -1 $-1 {next} $6 $2 $-1 $4 forward single #"));
        }
        format!("{}\n{}\nEnd-of-ACIS-data\n", one.lines().take(3).collect::<Vec<_>>().join("\n"), recs.join("\n"))
    };
    let o = text_outline(&shared(100)).unwrap();
    assert!(clean(&o), "{o:?}");
    // About 5,000 faces of a few records each are far from 1,000,000 records, but 200 spans each are not.
    assert!(text_outline(&shared(MAX_VISITS / spans + 100)).is_none());
}

/// `text` read as text data and as binary data: the outline of each.
fn read_both(text: &str) -> [Outline; 2] {
    let e = vec![(0, "REGION".to_string()), (5, "2A".into()), (8, "0".into()), (100, "AcDbModelerGeometry".into()), (290, "0".into())];
    let binary = only(&drawing("AC1032", &e, &acds(&sab(text)))).unwrap();
    [text_outline(text).unwrap(), binary]
}

/// The surfaces of the faces of both readings, which must agree.
fn surfaces(text: &str) -> Vec<Surface> {
    let [t, b] = read_both(text);
    let (t, b): (Vec<_>, Vec<_>) = (t.faces.into_iter().map(|f| f.surface).collect(), b.faces.into_iter().map(|f| f.surface).collect());
    assert_eq!(t, b, "text and binary data read alike");
    t
}

const PLANE: &str = "plane-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0";

/// The unit-length part of a normal: its direction.
fn direction(n: [f64; 3]) -> [f64; 3] {
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    n.map(|c| c / len)
}

#[test]
fn a_face_on_a_plane_says_its_normal() {
    // The plane's own normal is +z, so the normal comes back as +z.
    let [Surface::Plane { normal }] = surfaces(&sat(&[square(0.0, 10.0)], None))[..] else { panic!("one plane") };
    assert_eq!(direction(normal), [0.0, 0.0, 1.0]);
    // A plane's normal is read from its own record, not assumed: a tilted one comes back tilted.
    let tilted = sat(&[square(0.0, 10.0)], None).replace(PLANE, "plane-surface $-1 -1 $-1 0 0 0 0 3 4 1 0 0");
    let [Surface::Plane { normal }] = surfaces(&tilted)[..] else { panic!("one plane") };
    assert!(normal[2] > normal[1] && normal[1] > 0.0 && normal[0] == 0.0, "{normal:?}");
    assert!((direction(normal)[1] - 0.6).abs() < 1e-12, "{normal:?}");
}

#[test]
fn a_face_on_a_vertical_plane_has_a_normal_without_a_z_part() {
    let text = sat(&[square(0.0, 10.0)], None).replace(PLANE, "plane-surface $-1 -1 $-1 0 0 0 1 0 0 0 0 1");
    let [Surface::Plane { normal }] = surfaces(&text)[..] else { panic!("one plane") };
    assert_eq!(direction(normal), [1.0, 0.0, 0.0]);
}

#[test]
fn a_face_on_another_surface_or_a_plane_without_a_normal_is_other() {
    let text = sat(&[square(0.0, 10.0)], None);
    // The same numbers on a cone, a sphere, a surface that is not there, and a plane whose
    // normal is not a number or has too few values.
    for replaced in [
        "cone-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0",
        "sphere-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0",
        "plane-surface $-1 -1 $-1 0 0 0 1e999 0 1 1 0 0",
        "plane-surface $-1 -1 $-1 0 0 0",
        "plane-surface $-1 -1 $-1 0 0 0 0 0 0 1 0 0",
    ] {
        assert_eq!(surfaces(&text.replace(PLANE, replaced)), [Surface::Other], "{replaced}");
    }
    // A face whose surface pointer names nothing.
    let none = text.replace("face $-1 -1 $-1 $-1 $6 $2 $-1 $4 forward", "face $-1 -1 $-1 $-1 $6 $2 $-1 $-1 forward");
    assert_eq!(surfaces(&none), [Surface::Other]);
    // The outline itself is read as before.
    for o in read_both(&text.replace(PLANE, "cone-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0")) {
        assert!(clean(&o), "{o:?}");
    }
}

#[test]
fn every_face_of_the_region_is_listed_in_the_order_the_path_takes_them() {
    // A second face on a vertical plane, after the first, which is on a horizontal one. It shares
    // the first's loop, as a face of another body would have its own.
    let text = sat(&[square(0.0, 10.0)], None);
    let records = text.lines().filter(|l| !l.is_empty()).count() - 4;
    let (second, plane) = (records, records + 1);
    let text = text
        .replace("face $-1 -1 $-1 $-1 $6", &format!("face $-1 -1 $-1 ${second} $6"))
        .replace("End-of-ACIS-data", &format!("face $-1 -1 $-1 $-1 $6 $2 $-1 ${plane} forward single #\nplane-surface $-1 -1 $-1 0 0 0 0 1 0 1 0 0 forward_v I I I I #\nEnd-of-ACIS-data"));
    let found = surfaces(&text);
    let [Surface::Plane { normal: first }, Surface::Plane { normal: second }] = found[..] else { panic!("two planes: {found:?}") };
    assert_eq!(direction(first), [0.0, 0.0, 1.0]);
    assert_eq!(direction(second), [0.0, 1.0, 0.0]);
}

#[test]
fn a_body_transform_turns_and_scales_a_planes_normal_but_does_not_move_it() {
    // Rows 1 0 0 / 0 0 1 / 0 -1 0 turn +z to -y; the scale doubles it; the translation (5, 6, 7)
    // does not change a direction.
    let text = sat(&[square(0.0, 10.0)], Some("1 0 0 0 0 1 0 -1 0 5 6 7 2"));
    let [Surface::Plane { normal }] = surfaces(&text)[..] else { panic!("one plane") };
    assert_eq!(normal, [0.0, -2.0, 0.0]);
    // Placed so that its plane is vertical, the outline's loops lie on a line seen from above.
    let b = read_both(&text)[0].path.bounding_box();
    assert!(b.height() < 1e-9, "{b:?}");
    // A transform with a zero scale leaves no direction.
    let flat = sat(&[square(0.0, 10.0)], Some("1 0 0 0 1 0 0 0 1 0 0 0 0"));
    assert_eq!(surfaces(&flat), [Surface::Other]);
}

#[test]
fn a_shear_does_not_tilt_the_normal_of_a_plane_that_stays_flat() {
    // Points go (x, y, z) to (x + z, y, z): the plane z = 0 stays where it is, so its normal stays +z
    // (the matrix applied to the normal itself would tilt it to (1, 0, 1)).
    let text = sat(&[square(0.0, 10.0)], Some("1 0 0 0 1 0 1 0 1 0 0 0 1"));
    let [Surface::Plane { normal }] = surfaces(&text)[..] else { panic!("one plane") };
    assert_eq!(direction(normal), [0.0, 0.0, 1.0]);
}

#[test]
fn many_faces_on_one_plane_record_with_a_long_tail_are_read_without_reading_the_tail_each_time() {
    // Faces share one plane record that carries a million values after the ones a plane uses. Reading
    // the whole record for every face is tens of billions of steps: measured in a debug build, 385 s
    // with the whole record read and 0.7 s with the six numbers that matter. A regression shows as a
    // test that runs for minutes.
    const FACES: usize = 20_000;
    let text = sat(&[square(0.0, 10.0)], None);
    let head = text.lines().take(3).count();
    let records = text.lines().skip(head).take_while(|l| !l.starts_with("End-of-ACIS-data")).count();
    let tail = " 0".repeat(1_000_000);
    let mut text = text.replace(PLANE, &format!("{PLANE}{tail}"));
    // The real face (record 3) goes on to the extra ones, each on the plane (record 4).
    let first = records;
    text = text.replace("face $-1 -1 $-1 $-1 $6", &format!("face $-1 -1 $-1 ${first} $6"));
    let mut extra = String::new();
    for k in 0..FACES {
        let next = if k + 1 < FACES { format!("${}", first + k + 1) } else { "$-1".into() };
        extra.push_str(&format!("face $-1 -1 $-1 {next} $-1 $2 $-1 $4 forward single #\n"));
    }
    text = text.replace("End-of-ACIS-data", &format!("{extra}End-of-ACIS-data"));
    let o = text_outline(&text).expect("the outline of the real face");
    assert_eq!(o.faces.len(), FACES + 1);
    assert!(o.faces.iter().all(|f| matches!(f.surface, Surface::Plane { .. })));
}

#[test]
fn a_plane_whose_normal_holds_something_that_is_not_a_number_is_other() {
    // The values are read where the format puts them: a word in the normal's place does not move
    // the numbers after it into the normal (which would give 0 1 1), in text and in binary data.
    for bad in ["0 0 0 0 x 1 1 0 0", "0 0 0 x 0 1 1 0 0", "0 0 0 0 0 x 1 0 0", "0 0 0 0 0 $3 1 0 0", "x 0 0 0 0 1 1 0 0"] {
        let text = sat(&[square(0.0, 10.0)], None).replace(PLANE, &format!("plane-surface $-1 -1 $-1 {bad}"));
        assert_eq!(surfaces(&text), [Surface::Other], "{bad}");
    }
}

#[test]
fn faces_on_a_plane_record_with_few_numbers_and_a_long_tail_are_read_without_reading_the_tail() {
    // The shared plane record has five numbers, then a million words. Looking for a sixth number
    // would scan the whole tail for every face: measured in a debug build, minutes. By position,
    // the sixth value is a word and every face is Other at once.
    const FACES: usize = 20_000;
    let text = sat(&[square(0.0, 10.0)], None);
    let head = text.lines().take(3).count();
    let records = text.lines().skip(head).take_while(|l| !l.starts_with("End-of-ACIS-data")).count();
    let tail = " w".repeat(1_000_000);
    let mut text = text.replace(PLANE, &format!("plane-surface $-1 -1 $-1 0 0 0 0 0{tail}"));
    text = text.replace("face $-1 -1 $-1 $-1 $6", &format!("face $-1 -1 $-1 ${records} $6"));
    let mut extra = String::new();
    for k in 0..FACES {
        let next = if k + 1 < FACES { format!("${}", records + k + 1) } else { "$-1".into() };
        extra.push_str(&format!("face $-1 -1 $-1 {next} $-1 $2 $-1 $4 forward single #\n"));
    }
    text = text.replace("End-of-ACIS-data", &format!("{extra}End-of-ACIS-data"));
    let o = text_outline(&text).expect("the outline of the real face");
    assert_eq!(o.faces.len(), FACES + 1);
    assert!(o.faces.iter().all(|f| f.surface == Surface::Other));
}

#[test]
fn a_faces_surface_pointer_is_looked_for_only_at_the_head_of_its_record() {
    // The real face's surface pointer is its fifth. Padded with words ahead of it, it is still
    // found while the padding is short, and not once the padding passes the head: the lookup reads
    // no more than a short head of a face record, whatever its length, because a face is
    // visited again by every chain that reaches it and the visit budget does not count the scan.
    let text = sat(&[square(0.0, 10.0)], None);
    let padded = |pad: usize| text.replace("face $-1 -1 $-1 $-1 $6 $2 $-1 $4", &format!("face $-1 -1 $-1 $-1 $6 $2 $-1{} $4", " w".repeat(pad)));
    assert!(matches!(surfaces(&padded(8))[..], [Surface::Plane { .. }]));
    assert_eq!(surfaces(&padded(1_000)), [Surface::Other]);
}

#[test]
fn a_face_with_no_surface_pointer_and_a_long_tail_costs_no_more_each_time_a_chain_reaches_it() {
    // Many shells share one face chain, so the face is visited once per shell. Its record has no
    // surface pointer and a long tail of words: looking for the pointer through the tail at each
    // visit is billions of steps the visit budget does not count.
    const SHELLS: usize = 3_000;
    let text = sat(&[square(0.0, 10.0)], None);
    let head = text.lines().take(3).count();
    let records = text.lines().skip(head).take_while(|l| !l.starts_with("End-of-ACIS-data")).count();
    let tail = " w".repeat(1_000_000);
    let mut text = text.replace("face $-1 -1 $-1 $-1 $6 $2 $-1 $4 forward single", &format!("face $-1 -1 $-1 $-1 $6 $2 $-1 forward single{tail}"));
    text = text.replace("shell $-1 -1 $-1 $-1 $-1 $3", &format!("shell $-1 -1 $-1 ${records} $-1 $3"));
    let mut extra = String::new();
    for k in 0..SHELLS - 1 {
        let next = if k + 2 < SHELLS { format!("${}", records + k + 1) } else { "$-1".into() };
        extra.push_str(&format!("shell $-1 -1 $-1 {next} $-1 $3 $-1 $1 #\n"));
    }
    text = text.replace("End-of-ACIS-data", &format!("{extra}End-of-ACIS-data"));
    let o = text_outline(&text).expect("the outline of the shared face");
    assert_eq!(o.faces.len(), SHELLS);
    assert!(o.faces.iter().all(|f| f.surface == Surface::Other));
}

/// `text` with `shells` shells in all, every one naming the one face of the data: the face and what
/// hangs on it are visited once for each.
fn with_shells_sharing_the_face(text: &str, shells: usize) -> String {
    let head = text.lines().take(3).count();
    let records = text.lines().skip(head).take_while(|l| !l.starts_with("End-of-ACIS-data")).count();
    let text = text.replace("shell $-1 -1 $-1 $-1 $-1 $3", &format!("shell $-1 -1 $-1 ${records} $-1 $3"));
    let mut extra = String::new();
    for k in 0..shells - 1 {
        let next = if k + 2 < shells { format!("${}", records + k + 1) } else { "$-1".into() };
        extra.push_str(&format!("shell $-1 -1 $-1 {next} $-1 $3 $-1 $1 #\n"));
    }
    text.replace("End-of-ACIS-data", &format!("{extra}End-of-ACIS-data"))
}

/// A face bounded by one circle (radius 20 at 50, 50) whose curve record is `curve`.
fn circle_with_curve(curve: String) -> String {
    let edge = E { a: [70.0, 50.0], b: [70.0, 50.0], curve: Curve::Raw(curve), flip: false, against: false };
    sat(&[vec![edge]], None)
}

#[test]
fn an_ellipses_numbers_are_read_from_the_head_of_its_record() {
    // The ellipse's ten numbers are found with a few words ahead of them, and not once a thousand
    // words come first: the record is read at its head only (the coedge reads it at each visit).
    let at =
        |pad: usize| text_outline(&circle_with_curve(format!("ellipse-curve $-1 -1 $-1{} 50 50 0 0 0 1 20 0 0 1 I I", " w".repeat(pad)))).unwrap();
    assert!(clean(&at(4)), "{:?}", at(4));
    assert!(at(1_000).approximated, "the circle is left out of the outline, as one that cannot be read");
}

#[test]
fn an_ellipse_with_a_long_tail_costs_no_more_each_time_a_coedge_reaches_it() {
    // Many shells share the face, so its one coedge reads the ellipse record once per shell. The record
    // has a million numbers after the ten it uses.
    const SHELLS: usize = 3_000;
    let tail = " 0".repeat(1_000_000);
    let text = circle_with_curve(format!("ellipse-curve $-1 -1 $-1 50 50 0 0 0 1 20 0 0 1{tail} I I"));
    let o = text_outline(&with_shells_sharing_the_face(&text, SHELLS)).expect("the outline of the shared face");
    assert_eq!(o.faces.len(), SHELLS);
    assert!(clean(&o), "{:?}", (o.approximated, o.broken, o.ambiguous));
}

#[test]
fn a_transform_with_a_long_run_of_numbers_costs_no_more_for_each_body_that_names_it() {
    // Many bodies name one transform record whose run of numbers is a million long: reading it whole
    // for each body is billions of steps.
    const BODIES: usize = 3_000;
    let tail = " 0".repeat(1_000_000);
    let text = sat(&[square(0.0, 10.0)], Some(&format!("1 0 0 0 1 0 0 0 1 0 0 0 1{tail}")));
    let extra = "body $-1 -1 $-1 $1 $-1 $5 #\n".repeat(BODIES - 1);
    let text = text.replace("End-of-ACIS-data", &format!("{extra}End-of-ACIS-data"));
    let o = text_outline(&text).expect("the outline of the bodies");
    assert_eq!(o.faces.len(), BODIES);
}

#[test]
fn a_body_transform_pointer_past_the_head_of_its_record_leaves_the_region_out() {
    // The body's transform pointer, pushed past the head of its record by padding, is not looked
    // for there: the body would come out placed by the identity.
    let pad = " w".repeat(100);
    let moved = sat(&[square(0.0, 10.0)], Some("1 0 0 0 1 0 0 0 1 1000 0 0 2"));
    let late = moved.replacen("body $-1 -1 $-1 $1 $-1 $5", &format!("body $-1 -1 $-1 $1 $-1{pad} $5"), 1);
    assert_ne!(late, moved);
    assert!(text_outline(&moved).is_some());
    assert!(text_outline(&late).is_none(), "a transform the lookup missed was drawn without");
}

#[test]
fn a_chain_link_past_the_head_of_its_record_makes_the_outline_broken() {
    // A second lump, reached from the first, has its shell pointer pushed past the head: the shell
    // and its faces are dropped, and the first lump's square is still drawn.
    let text = sat(&[square(0.0, 10.0)], None);
    let records = text.lines().skip(3).take_while(|l| !l.starts_with("End-of-ACIS-data")).count();
    let pad = " w".repeat(100);
    let mut text = text.replacen("lump $-1 -1 $-1 $-1 $2 $0", &format!("lump $-1 -1 $-1 ${records} $2 $0"), 1);
    text = text.replace("End-of-ACIS-data", &format!("lump $-1 -1 $-1 $-1{pad} $2 $0 #\nEnd-of-ACIS-data"));
    let o = text_outline(&text).expect("the first lump's outline");
    assert!(o.broken, "a shell link the lookup missed went unflagged");
    // The same second lump with its pointers in the head is a clean extra lump.
    let fine = text.replacen(&format!("$-1{pad} $2 $0 #"), "$-1 $2 $0 #", 1);
    assert_ne!(fine, text);
    assert!(clean(&text_outline(&fine).unwrap()));
}

#[test]
fn a_pointer_past_the_head_that_the_reader_does_not_need_keeps_the_outline_clean() {
    // Records read correctly from their head, each with one more pointer after a long run of words:
    // nothing was missed, so nothing is flagged.
    let pad = " w".repeat(100);
    let text = sat(&[square(0.0, 10.0)], None);
    let body = text.replacen("body $-1 -1 $-1 $1 $-1 $-1", &format!("body $-1 -1 $-1 $1 $-1 $-1{pad} $3"), 1);
    assert_ne!(body, text);
    assert!(clean(&text_outline(&body).unwrap()), "a body with an unused late pointer");
    let edge = text.replacen("@7 unknown", &format!("@7 unknown{pad} $3"), 1);
    assert_ne!(edge, text);
    assert!(clean(&text_outline(&edge).unwrap()), "an edge with an unused late pointer");
}

#[test]
fn a_link_past_the_head_of_its_record_is_reported_at_every_level() {
    // A second body with its own lump, shell, face and loop on the same ring, so that the first
    // body still draws whatever the second one misses.
    let text = sat(&[square(0.0, 10.0)], None);
    let n = text.lines().skip(3).take_while(|l| !l.starts_with("End-of-ACIS-data")).count();
    let chain = [
        format!("body $-1 -1 $-1 ${}", n + 1),
        format!("lump $-1 -1 $-1 $-1 ${} ${n}", n + 2),
        format!("shell $-1 -1 $-1 $-1 $-1 ${} $-1 ${}", n + 3, n + 1),
        format!("face $-1 -1 $-1 $-1 ${} ${} $-1 $4 forward single", n + 4, n + 2),
        format!("loop $-1 -1 $-1 $-1 $7 ${}", n + 3),
    ];
    let with = |chain: &[String]| {
        let extra: String = chain.iter().map(|r| format!("{r} #\n")).collect();
        text.replace("End-of-ACIS-data", &format!("{extra}End-of-ACIS-data"))
    };
    let o = text_outline(&with(&chain)).expect("two bodies");
    assert!(clean(&o) && o.faces.len() == 2, "{o:?}");
    // The record and the pointer to push past the head: body to lump, shell to face, face to loop
    // and loop to coedge.
    let pad = " w".repeat(100);
    for (record, pointer) in [(0, format!(" ${}", n + 1)), (2, format!(" ${}", n + 3)), (3, format!(" ${}", n + 4)), (4, " $7".to_string())] {
        let mut late = chain.clone();
        late[record] = late[record].replacen(&pointer, &format!("{pad}{pointer}"), 1);
        assert_ne!(late[record], chain[record]);
        let o = text_outline(&with(&late)).expect("the first body's outline");
        assert!(o.broken, "a missed link of record {record} went unflagged");
    }
    // A `next` pointer: a second lump whose only pointer is the late one, so no link below it is
    // there to report the miss.
    let ends = text.replacen("lump $-1 -1 $-1 $-1 $2 $0", &format!("lump $-1 -1 $-1 ${n} $2 $0"), 1);
    assert_ne!(ends, text);
    let ends = ends.replace("End-of-ACIS-data", &format!("lump $-1 -1 $-1{pad} $1 #\nEnd-of-ACIS-data"));
    assert!(text_outline(&ends).expect("the first lump's outline").broken, "a missed next link went unflagged");
}

#[test]
fn an_edge_whose_curve_pointer_is_past_the_head_is_not_drawn_as_a_straight_line() {
    let text = sat(&[vec![circle([0.0, 0.0], 5.0, false)]], None);
    assert!(text_outline(&text).is_some());
    // The circle's edge is record 8; its curve pointer is $13.
    let late = text.replacen(" $13 forward", &format!("{} $13 forward", " w".repeat(100)), 1);
    assert_ne!(late, text);
    assert!(text_outline(&late).is_none());
}

#[test]
fn a_region_of_mixed_surfaces_is_one_path_and_lists_every_surface() {
    // Two faces with a loop each, one on a plane and one on a cone: the path holds both, so a
    // caller that draws planes only has to leave the whole outline out.
    let text = sat(&[square(0.0, 10.0), square(20.0, 30.0)], None);
    let n = text.lines().skip(3).take_while(|l| !l.starts_with("End-of-ACIS-data")).count();
    let text = text
        .replace("loop $-1 -1 $-1 $35 $7 $3", "loop $-1 -1 $-1 $-1 $7 $3")
        .replace("face $-1 -1 $-1 $-1 $6", &format!("face $-1 -1 $-1 ${n} $6"))
        .replace(
            "End-of-ACIS-data",
            &format!("face $-1 -1 $-1 $-1 $35 $2 $-1 ${} forward single #\ncone-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 #\nEnd-of-ACIS-data", n + 1),
        );
    assert!(matches!(surfaces(&text)[..], [Surface::Plane { .. }, Surface::Other]));
    for o in read_both(&text) {
        assert!(clean(&o), "{o:?}");
        check(&o, &[[5.0, 5.0], [25.0, 25.0]], &[[15.0, 15.0]]);
    }
}
