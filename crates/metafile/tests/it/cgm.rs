//! Binary Computer Graphics Metafiles read from hand-built elements: the picture's frame and its
//! scale, lines, shapes, arcs, figures, markers, text, cell arrays and clips; elements written in
//! partitions; and files that aren't binary CGM, hold no picture, are cut short or hold more than
//! one picture.

use kurbo::{Rect, Shape};

use craft_metafile::{Cap, CgmError, Item, Join, Seg, VAlign, bez_path, is_cgm, parse_cgm};

/// Big-endian 16-bit words.
fn be(v: &[i16]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_be_bytes()).collect()
}

/// One element in the short form (or the long form past 30 bytes, in one partition), padded to
/// an even length.
fn el(class: u16, id: u16, data: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    if data.len() < 31 {
        b.extend(((class << 12) | (id << 5) | data.len() as u16).to_be_bytes());
    } else {
        b.extend(((class << 12) | (id << 5) | 31).to_be_bytes());
        b.extend((data.len() as u16).to_be_bytes());
    }
    b.extend(data);
    if data.len() % 2 == 1 {
        b.push(0);
    }
    b
}

/// A string parameter.
fn s(text: &str) -> Vec<u8> {
    [vec![text.len() as u8], text.as_bytes().to_vec()].concat()
}

/// A metafile of one picture: `descriptor` after METAFILE VERSION, `picture` after BEGIN PICTURE
/// and `body` after BEGIN PICTURE BODY.
fn cgm(descriptor: &[Vec<u8>], picture: &[Vec<u8>], body: &[Vec<u8>]) -> Vec<u8> {
    let mut b = el(0, 1, &s("test"));
    b.extend(el(1, 1, &be(&[1])));
    descriptor.iter().for_each(|e| b.extend(e));
    b.extend(el(0, 3, &s("p1")));
    picture.iter().for_each(|e| b.extend(e));
    b.extend(el(0, 4, &[]));
    body.iter().for_each(|e| b.extend(e));
    b.extend(el(0, 5, &[]));
    b.extend(el(0, 2, &[]));
    b
}

/// A VDC extent of 1000 × 500 units. Read with an abstract side of 576 pt, a unit is 0.576 pt.
fn extent() -> Vec<u8> {
    el(2, 6, &be(&[0, 0, 1000, 500]))
}

/// Direct color selection: colors as 8-bit RGB.
fn direct() -> Vec<u8> {
    el(2, 2, &be(&[1]))
}

fn read(bytes: &[u8]) -> craft_metafile::Cgm {
    parse_cgm(bytes, 576.0).unwrap()
}

/// A VDC point of the 1000 × 500 extent in points: y runs up from the bottom.
fn pt(x: f64, y: f64) -> kurbo::Point {
    kurbo::Point::new(x * 0.576, (500.0 - y) * 0.576)
}

fn bounds(item: &Item) -> Rect {
    let Item::Path { segs, .. } = item else { panic!("expected a path, got {item:?}") };
    bez_path(segs).bounding_box()
}

fn near(a: Rect, b: Rect, tol: f64) -> bool {
    [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)].iter().all(|(x, y)| (x - y).abs() <= tol)
}

fn solid() -> Vec<u8> {
    el(5, 22, &be(&[1]))
}

#[test]
fn a_picture_is_its_extent_with_the_first_corner_at_the_bottom_left() {
    let bytes = cgm(&[], &[extent(), direct()], &[solid(), el(5, 23, &[255, 0, 0]), el(4, 11, &be(&[100, 100, 300, 200]))]);
    assert!(is_cgm(&bytes));
    let c = read(&bytes);
    assert_eq!((c.picture.width, c.picture.height), (576.0, 288.0));
    assert_eq!(c.picture.items.len(), 1);
    let Item::Path { fill, stroke, .. } = &c.picture.items[0] else { panic!("a path") };
    assert_eq!((*fill, *stroke), (Some([255, 0, 0, 255]), None));
    assert!(near(bounds(&c.picture.items[0]), Rect::from_points(pt(100.0, 100.0), pt(300.0, 200.0)), 1e-3));
    // An extent whose first corner is its top left turns the picture over.
    let flipped = cgm(&[], &[el(2, 6, &be(&[0, 500, 1000, 0]))], &[solid(), el(4, 11, &be(&[100, 100, 300, 200]))]);
    assert!(near(bounds(&read(&flipped).picture.items[0]), Rect::new(57.6, 57.6, 172.8, 115.2), 1e-3));
}

#[test]
fn a_metric_picture_keeps_its_size_and_others_take_the_abstract_side() {
    // 0.1 mm a unit: 100 × 50 mm, whatever the abstract side.
    let metric = el(2, 1, &[be(&[1]), 0.1f32.to_be_bytes().to_vec()].concat());
    let bytes = cgm(&[], &[metric, extent()], &[el(4, 1, &be(&[0, 0, 1000, 500]))]);
    let p = parse_cgm(&bytes, 100.0).unwrap().picture;
    let mm = 72.0 / 25.4;
    assert!((f64::from(p.width) - 100.0 * mm).abs() < 1e-3 && (f64::from(p.height) - 50.0 * mm).abs() < 1e-3, "{p:?}");
    let p = parse_cgm(&cgm(&[], &[extent()], &[]), 100.0).unwrap().picture;
    assert_eq!((p.width, p.height), (100.0, 50.0));
}

#[test]
fn a_picture_whose_frame_overflows_is_left_out() {
    let body = [el(4, 1, &be(&[0, 0, 1000, 500]))];
    let background = el(2, 7, &[255, 0, 0]);
    let bytes = cgm(&[], &[extent(), background.clone()], &body);
    let p = parse_cgm(&bytes, f64::MAX).unwrap().picture;
    assert!(p.width.is_finite() && p.height.is_finite() && p.items.is_empty());
    assert!(p.truncated);
    assert_eq!(p.truncation_reason, Some(craft_metafile::TruncationReason::OpcodeLimitExceeded));
    let metric = el(2, 1, &[be(&[1]), f32::MAX.to_be_bytes().to_vec()].concat());
    let p = read(&cgm(&[], &[extent(), metric, background], &body)).picture;
    assert!(p.width.is_finite() && p.height.is_finite() && p.items.is_empty());
    assert!(p.truncated);
    assert_eq!(p.truncation_reason, Some(craft_metafile::TruncationReason::OpcodeLimitExceeded));
}

#[test]
fn lines_take_their_width_color_type_caps_and_joins() {
    let bytes = cgm(
        &[],
        // Widths in VDC units, and line type -1: 200 units, a quarter on and three off.
        &[extent(), el(2, 3, &be(&[0])), el(2, 17, &be(&[-1, 200, 1, 3]))],
        &[
            // Color 9 from the color table.
            el(5, 34, &[9, 0, 200, 0]),
            el(5, 4, &[9]),
            el(5, 3, &be(&[10])),
            el(5, 2, &be(&[2])),
            el(5, 37, &be(&[2, 2])),
            el(5, 38, &be(&[4])),
            el(4, 1, &be(&[0, 0, 500, 0, 500, 250])),
            el(5, 2, &be(&[-1])),
            el(4, 2, &be(&[0, 400, 100, 400, 200, 400, 300, 400])),
        ],
    );
    let items = read(&bytes).picture.items;
    assert_eq!(items.len(), 2);
    let Item::Path { stroke: Some((c, w)), line, fill: None, .. } = &items[0] else { panic!("a stroke") };
    assert_eq!(*c, [0, 200, 0, 255]);
    assert!((w - 5.76).abs() < 1e-4, "{w}");
    assert_eq!((line.cap, line.join, line.dash.len()), (Cap::Flat, Join::Bevel, 2));
    let Item::Path { segs, line, .. } = &items[1] else { panic!("a stroke") };
    assert_eq!(segs.len(), 4, "two separate lines");
    assert!((line.dash[0] - 28.8).abs() < 1e-3 && (line.dash[1] - 86.4).abs() < 1e-3, "{:?}", line.dash);
}

#[test]
fn stroke_widths_and_dash_lengths_that_overflow_are_left_out_and_counted() {
    let precision = el(1, 5, &be(&[0, 12, 52]));
    let defined = el(2, 17, &[be(&[-1]), 1e40f64.to_be_bytes().to_vec(), be(&[1, 1])].concat());
    for edges in [false, true] {
        for (width, kind) in [(1e40f64, 1), (1.5e38, 2), (1.0, -1)] {
            let (width_id, type_id) = if edges { (28, 27) } else { (3, 2) };
            let primitive = if edges { el(4, 11, &be(&[0, 0, 100, 100])) } else { el(4, 1, &be(&[0, 0, 100, 100])) };
            let bytes = cgm(
                std::slice::from_ref(&precision),
                &[extent(), defined.clone()],
                &[
                    solid(),
                    el(5, 30, &be(&[1])),
                    el(5, width_id, &width.to_be_bytes()),
                    el(5, type_id, &be(&[kind])),
                    primitive.clone(),
                    el(5, width_id, &1.0f64.to_be_bytes()),
                    el(5, type_id, &be(&[1])),
                    primitive,
                ],
            );
            let c = read(&bytes);
            assert_eq!(c.notes.damaged_elements, 1, "edges {edges}, type {kind}");
            assert_eq!(c.picture.items.len(), 1);
            assert!(!c.picture.truncated);
            let Item::Path { stroke: Some((_, width)), line, .. } = &c.picture.items[0] else { panic!("a stroke") };
            assert!(width.is_finite() && line.dash.iter().all(|v| v.is_finite()));
        }
    }
}

#[test]
fn widths_and_marker_sizes_that_overflow_unit_conversion_are_left_out_and_counted() {
    for (spec_id, size_id, primitive_id) in [(3, 3, 1), (4, 7, 3), (5, 28, 11)] {
        let primitive = el(4, primitive_id, &be(if primitive_id == 3 { &[100, 100] } else { &[0, 0, 100, 100] }));
        let bytes = cgm(
            &[el(1, 5, &be(&[0, 12, 52]))],
            &[extent(), el(2, spec_id, &be(&[3]))],
            &[
                solid(),
                el(5, 30, &be(&[1])),
                el(5, size_id, &1e308f64.to_be_bytes()),
                primitive.clone(),
                el(5, size_id, &1.0f64.to_be_bytes()),
                primitive,
            ],
        );
        let c = read(&bytes);
        assert_eq!(c.notes.damaged_elements, 1, "size attribute {size_id}");
        assert_eq!(c.picture.items.len(), 1, "size attribute {size_id}");
        assert!(!c.picture.truncated);
    }
}

#[test]
fn circles_ellipses_and_arcs_are_curves_in_their_place() {
    let bytes = cgm(
        &[],
        &[extent()],
        &[
            solid(),
            el(4, 12, &be(&[500, 250, 100])),
            el(4, 17, &be(&[200, 100, 300, 100, 200, 125])),
            // A half circle from (900, 250) through (800, 350) to (700, 250): the top half.
            el(4, 13, &be(&[900, 250, 800, 350, 700, 250])),
            // A quarter circle around (100, 400), from east to north, closed as a pie.
            el(4, 16, &be(&[100, 400, 1, 0, 0, 1, 50, 0])),
            // Reversed: clockwise from east to north, three quarters.
            el(4, 20, &be(&[500, 250, 1, 0, 0, 1, 50])),
        ],
    );
    let items = read(&bytes).picture.items;
    assert_eq!(items.len(), 5);
    // Cubic Béziers stand in for the curves: within 0.03% of the radius.
    let tol = 0.05;
    assert!(near(bounds(&items[0]), Rect::from_points(pt(400.0, 150.0), pt(600.0, 350.0)), tol));
    assert!(near(bounds(&items[1]), Rect::from_points(pt(100.0, 75.0), pt(300.0, 125.0)), tol));
    assert!(near(bounds(&items[2]), Rect::from_points(pt(700.0, 250.0), pt(900.0, 350.0)), tol));
    assert!(matches!(items[2], Item::Path { fill: None, .. }), "an open arc is stroked");
    assert!(near(bounds(&items[3]), Rect::from_points(pt(100.0, 400.0), pt(150.0, 450.0)), tol));
    assert!(matches!(items[3], Item::Path { fill: Some(_), .. }), "a closed arc is filled");
    assert!(near(bounds(&items[4]), Rect::from_points(pt(450.0, 200.0), pt(550.0, 300.0)), tol));
}

#[test]
fn a_three_point_arc_that_ends_where_it_starts_is_a_whole_circle() {
    // From (400, 250) through (600, 250) and back: those two points are a diameter.
    let points = [400, 250, 600, 250, 400, 250];
    let closed = |close: i16| el(4, 14, &be(&[&points[..], &[close]].concat()));
    let items = read(&cgm(&[], &[extent()], &[solid(), el(4, 13, &be(&points)), closed(0), closed(1)])).picture.items;
    let [arc, pie, chord] = &items[..] else { panic!("three circles: {items:?}") };
    let circle = Rect::from_points(pt(400.0, 150.0), pt(600.0, 350.0));
    for item in [arc, pie, chord] {
        assert!(near(bounds(item), circle, 0.05), "{item:?}");
    }
    assert!(matches!(arc, Item::Path { fill: None, stroke: Some(_), .. }), "{arc:?}");
    assert!(matches!(chord, Item::Path { fill: Some(_), .. }), "{chord:?}");
    // A pie has one radius, from its center to where the arc starts, and the circle is closed
    // where it starts.
    let Item::Path { segs, fill: Some(_), .. } = pie else { panic!("a filled circle: {pie:?}") };
    let [Seg::Move(cx, cy), Seg::Line(x, y), Seg::Move(x0, y0), .., Seg::Cubic(..), Seg::Close] = &segs[..] else {
        panic!("a radius and a circle: {segs:?}")
    };
    let center = pt(500.0, 250.0);
    assert!((f64::from(*cx) - center.x).abs() < 1e-3 && (f64::from(*cy) - center.y).abs() < 1e-3, "{segs:?}");
    assert_eq!((x, y), (x0, y0));
}

#[test]
fn edges_outline_shapes_and_polygon_sets_skip_their_hidden_edges() {
    let bytes = cgm(
        &[],
        &[extent(), direct()],
        &[
            solid(),
            el(5, 30, &be(&[1])),
            el(5, 29, &[0, 0, 255]),
            // Two squares; the first one's closing edge is hidden.
            el(4, 8, &be(&[0, 0, 1, 100, 0, 1, 100, 100, 1, 0, 100, 2, 200, 0, 1, 300, 0, 1, 300, 100, 1, 200, 100, 3])),
        ],
    );
    let items = read(&bytes).picture.items;
    assert_eq!(items.len(), 2, "a fill and its edges");
    let Item::Path { segs, .. } = &items[0] else { panic!("a fill") };
    assert_eq!(segs.iter().filter(|s| matches!(s, craft_metafile::Seg::Close)).count(), 2);
    let Item::Path { segs, stroke: Some((c, _)), .. } = &items[1] else { panic!("edges") };
    assert_eq!(*c, [0, 0, 255, 255]);
    assert_eq!(segs.iter().filter(|s| matches!(s, craft_metafile::Seg::Move(..))).count(), 2);
    assert_eq!(segs.iter().filter(|s| matches!(s, craft_metafile::Seg::Close)).count(), 1);
}

#[test]
fn polygon_set_edges_join_until_a_hidden_edge() {
    use craft_metafile::Seg;

    for hidden in [false, true] {
        let flag = if hidden { 0 } else { 1 };
        let c = read(&cgm(&[], &[extent()], &[solid(), el(5, 30, &be(&[1])), el(4, 8, &be(&[0, 0, 1, 100, 0, flag, 100, 100, 1, 0, 100, 3]))]));
        let [_, Item::Path { segs, stroke: Some(_), .. }] = &c.picture.items[..] else { panic!("a fill and its edges") };
        if hidden {
            // The visible edges run C→D→A→B, one run through the first point.
            assert!(matches!(&segs[..], [Seg::Move(..), Seg::Line(..), Seg::Line(..), Seg::Line(..)]), "{segs:?}");
        } else {
            assert!(matches!(&segs[..], [Seg::Move(..), Seg::Line(..), Seg::Line(..), Seg::Line(..), Seg::Close]));
        }
        assert_eq!(c.notes.damaged_elements, 0);
        assert!(!c.picture.truncated);
    }
}

#[test]
fn polygon_set_edges_that_run_through_the_first_point_join_there() {
    use craft_metafile::Seg;

    // A, B, C, D with flags 1, 0, 1, 3: the visible edges C→D→A→B are one run.
    let c = read(&cgm(&[], &[extent()], &[solid(), el(5, 30, &be(&[1])), el(4, 8, &be(&[0, 0, 1, 100, 0, 0, 100, 100, 1, 0, 100, 3]))]));
    let [_, Item::Path { segs, stroke: Some(_), .. }] = &c.picture.items[..] else { panic!("a fill and its edges") };
    let [Seg::Move(..), Seg::Line(..), Seg::Line(ax, ay), Seg::Line(..)] = &segs[..] else { panic!("one run: {segs:?}") };
    let a = pt(0.0, 0.0);
    assert!((f64::from(*ax) - a.x).abs() < 1e-3 && (f64::from(*ay) - a.y).abs() < 1e-3, "A is inside the run");
}

#[test]
fn a_figure_fills_its_lines_as_one_shape() {
    let bytes = cgm(
        &[],
        &[extent()],
        &[
            solid(),
            el(0, 8, &[]),
            el(4, 1, &be(&[0, 0, 100, 0])),
            el(4, 15, &be(&[100, 50, 0, -1, 0, 1, 50])),
            el(4, 1, &be(&[100, 100, 0, 100])),
            el(0, 9, &[]),
        ],
    );
    let items = read(&bytes).picture.items;
    assert_eq!(items.len(), 1);
    let Item::Path { segs, fill: Some(_), stroke: None, .. } = &items[0] else { panic!("one filled shape") };
    assert_eq!(segs.iter().filter(|s| matches!(s, craft_metafile::Seg::Move(..))).count(), 1);
    assert!(near(bounds(&items[0]), Rect::from_points(pt(0.0, 0.0), pt(150.0, 100.0)), 0.05));
}

/// A path as SVG-like steps in VDC units of the 1000 × 500 extent, curves by their end.
fn steps(segs: &[Seg]) -> String {
    // A coordinate a little below 0 is 0, not -0.
    let whole = |v: f64| v.round() + 0.0;
    let at = |x: f32, y: f32| format!("{},{}", whole(f64::from(x) / 0.576), whole(500.0 - f64::from(y) / 0.576));
    let step = |s: &Seg| match *s {
        Seg::Move(x, y) => format!("M{}", at(x, y)),
        Seg::Line(x, y) => format!("L{}", at(x, y)),
        Seg::Cubic(.., x, y) => format!("C{}", at(x, y)),
        Seg::Close => "Z".to_owned(),
    };
    segs.iter().map(step).collect::<Vec<_>>().join(" ")
}

/// The items of a figure of `body` in a solid black interior with green edges, each as its
/// [`steps`]: `fill`, `edge` and the stroke's color, or both.
fn figure(body: &[Vec<u8>]) -> Vec<String> {
    let start = [solid(), el(5, 23, &[0, 0, 0]), el(5, 29, &GREEN), el(5, 30, &be(&[1])), el(0, 8, &[])];
    figure_from(&start, body)
}

/// [`figure`] with the elements up to BEGIN FIGURE.
fn figure_from(start: &[Vec<u8>], body: &[Vec<u8>]) -> Vec<String> {
    let c = read(&cgm(&[], &[extent(), direct()], &[start, body, &[el(0, 9, &[])]].concat()));
    assert_eq!((c.notes.damaged_elements, c.picture.truncated), (0, false));
    let item = |i: &Item| {
        let Item::Path { segs, fill, stroke, .. } = i else { panic!("a path: {i:?}") };
        let fill = if fill.is_some() { "fill " } else { "" };
        let edge = stroke.map_or(String::new(), |([r, g, b, _], _)| format!("edge {r},{g},{b} "));
        format!("{fill}{edge}{}", steps(segs))
    };
    c.picture.items.iter().map(item).collect()
}

const GREEN: [u8; 3] = [0, 255, 0];

/// A polyline.
fn line(v: &[i16]) -> Vec<u8> {
    el(4, 1, &be(v))
}

/// CONNECTING EDGE.
fn connect() -> Vec<u8> {
    el(4, 21, &[])
}

#[test]
fn a_figure_outlines_only_the_visible_edges_of_a_polygon_set() {
    let set = |b: i16, d: i16| el(4, 8, &be(&[0, 0, 1, 100, 0, b, 100, 100, 1, 0, 100, d]));
    let fill = "fill M0,0 L100,0 L100,100 L0,100 Z";
    assert_eq!(figure(&[set(0, 2)]), [fill, "edge 0,255,0 M100,100 L0,100 M0,0 L100,0"]);
    // The edge back to the first point goes on over it.
    assert_eq!(figure(&[set(0, 3)]), [fill, "edge 0,255,0 M100,100 L0,100 L0,0 L100,0"]);
    assert_eq!(figure(&[set(1, 2)]), [fill, "edge 0,255,0 M0,0 L100,0 L100,100 L0,100"]);
    assert_eq!(figure(&[set(1, 3)]), ["fill edge 0,255,0 M0,0 L100,0 L100,100 L0,100 Z"]);
    let hidden = el(4, 8, &be(&[0, 0, 0, 100, 0, 0, 100, 100, 2]));
    assert_eq!(figure(&[hidden]), ["fill M0,0 L100,0 L100,100 Z"]);
}

#[test]
fn a_polygon_set_in_a_figure_keeps_the_edge_attributes_it_began_with() {
    let set = el(4, 8, &be(&[0, 0, 1, 100, 0, 0, 100, 100, 2]));
    let fill = "fill M0,0 L100,0 L100,100 Z";
    let (red, off, on) = (el(5, 29, &[255, 0, 0]), el(5, 30, &be(&[0])), el(5, 30, &be(&[1])));
    assert_eq!(figure(&[set.clone(), red.clone()]), [fill, "edge 0,255,0 M0,0 L100,0"]);
    assert_eq!(figure(&[set.clone(), off.clone()]), [fill, "edge 0,255,0 M0,0 L100,0"]);
    assert_eq!(figure(&[off, set.clone(), on]), [fill]);
    // The line before it takes the attributes at END FIGURE.
    let both = figure(&[line(&[200, 0, 300, 0]), set, red]);
    assert_eq!(both, ["fill M200,0 L300,0 Z M0,0 L100,0 L100,100 Z", "edge 255,0,0 M200,0 L300,0", "edge 0,255,0 M0,0 L100,0"]);
}

#[test]
fn a_gap_in_a_figure_is_outlined_only_after_a_connecting_edge() {
    let (a, b) = (line(&[0, 0, 100, 0]), line(&[100, 100, 0, 100]));
    let fill = "fill M0,0 L100,0 L100,100 L0,100 Z";
    assert_eq!(figure(&[a.clone(), b.clone()]), [fill, "edge 0,255,0 M100,100 L0,100 M0,0 L100,0"]);
    assert_eq!(figure(&[a.clone(), connect(), b.clone()]), [fill, "edge 0,255,0 M0,0 L100,0 L100,100 L0,100"]);
    assert_eq!(figure(&[a.clone(), b.clone(), connect()]), [fill, "edge 0,255,0 M100,100 L0,100 L0,0 L100,0"]);
    let whole = ["fill edge 0,255,0 M0,0 L100,0 L100,100 L0,100 Z"];
    assert_eq!(figure(&[a.clone(), connect(), b.clone(), connect()]), whole);
    // The connecting edge has the attributes in effect at its element, visibility included.
    let (red, green) = (el(5, 29, &[255, 0, 0]), el(5, 29, &GREEN));
    let items = figure(&[a.clone(), red, connect(), green, b.clone()]);
    assert_eq!(items, [fill, "edge 255,0,0 M100,0 L100,100", "edge 0,255,0 M100,100 L0,100 M0,0 L100,0"]);
    let (off, on) = (el(5, 30, &be(&[0])), el(5, 30, &be(&[1])));
    assert_eq!(figure(&[a, off, connect(), on, b]), [fill, "edge 0,255,0 M100,100 L0,100 M0,0 L100,0"]);
}

#[test]
fn the_regions_of_a_figure_are_closed_apart() {
    let (a, b, region) = (line(&[0, 0, 100, 0, 100, 100]), line(&[200, 0, 300, 0, 300, 100]), el(3, 10, &[]));
    let fill = "fill M0,0 L100,0 L100,100 Z M200,0 L300,0 L300,100 Z";
    let items = figure(&[a.clone(), region.clone(), b.clone()]);
    assert_eq!(items, [fill, "edge 0,255,0 M0,0 L100,0 L100,100 M200,0 L300,0 L300,100"]);
    // CONNECTING EDGE before NEW REGION closes the first region and does not reach the second.
    let items = figure(&[a, connect(), region, b]);
    assert_eq!(items, [fill, "edge 0,255,0 M0,0 L100,0 L100,100 Z M200,0 L300,0 L300,100"]);
}

#[test]
fn a_connecting_edge_leaves_the_flags_of_a_polygon_set() {
    let set = el(4, 8, &be(&[0, 0, 1, 100, 0, 0, 100, 100, 2]));
    let items = figure(&[set.clone(), connect(), line(&[200, 0, 300, 0])]);
    assert_eq!(items, ["fill M0,0 L100,0 L100,100 Z M200,0 L300,0 Z", "edge 0,255,0 M0,0 L100,0 M200,0 L300,0"]);
    let skipped = |body: &[Vec<u8>]| read(&cgm(&[], &[extent()], body)).picture.skipped_records;
    assert_eq!(skipped(&[el(0, 8, &[]), set, connect(), el(0, 9, &[])]), 1, "it follows no line");
    assert_eq!(skipped(&[el(0, 8, &[]), line(&[0, 0, 100, 0]), connect(), el(0, 9, &[])]), 0);
}

#[test]
fn a_hollow_figure_shows_its_whole_boundary_below_its_edges() {
    let hollow = |edges: i16| [el(5, 22, &be(&[0])), el(5, 23, &[0, 0, 255]), el(5, 29, &GREEN), el(5, 30, &be(&[edges])), el(0, 8, &[])];
    let set = el(4, 8, &be(&[0, 0, 1, 100, 0, 0, 100, 100, 2]));
    let boundary = "edge 0,0,255 M0,0 L100,0 L100,100 Z";
    assert_eq!(figure_from(&hollow(1), std::slice::from_ref(&set)), [boundary, "edge 0,255,0 M0,0 L100,0"]);
    assert_eq!(figure_from(&hollow(0), &[set]), [boundary]);
    let polygon = el(4, 7, &be(&[0, 0, 100, 0, 100, 100]));
    assert_eq!(figure_from(&hollow(1), &[polygon]), ["edge 0,255,0 M0,0 L100,0 L100,100 Z"]);
}

#[test]
fn lines_of_a_figure_that_meet_are_one_edge() {
    // A line, a half circle from its end, and a line from there.
    let arc = el(4, 15, &be(&[100, 50, 0, -1, 0, 1, 50]));
    let body = [line(&[0, 0, 100, 0]), arc, line(&[100, 100, 0, 100])];
    let [_, edge] = &figure(&body)[..] else { panic!("a fill and its edges") };
    assert_eq!(edge, "edge 0,255,0 M0,0 L100,0 L100,0 C150,50 C100,100 L100,100 L0,100");
    // A line back to where the region starts leaves nothing to close.
    let ring = line(&[0, 0, 100, 0, 100, 100, 0, 0]);
    assert_eq!(figure(std::slice::from_ref(&ring)), ["fill edge 0,255,0 M0,0 L100,0 L100,100 L0,0 Z"]);
    // A connecting edge there is a dot in its own attributes.
    let items = figure(&[ring.clone(), el(5, 29, &[255, 0, 0]), connect(), el(5, 29, &GREEN)]);
    assert_eq!(items, ["fill M0,0 L100,0 L100,100 L0,0 Z", "edge 255,0,0 M0,0 L0,0", "edge 0,255,0 M0,0 L100,0 L100,100 L0,0"]);
    // One without visible edges has no length to hide there: it does not cut the outline in two.
    let (off, on) = (el(5, 30, &be(&[0])), el(5, 30, &be(&[1])));
    assert_eq!(figure(&[ring, off.clone(), connect(), on.clone()]), ["fill edge 0,255,0 M0,0 L100,0 L100,100 L0,0 Z"]);
    let items = figure(&[line(&[0, 0, 100, 0]), off, connect(), on, line(&[100, 0, 100, 100])]);
    assert_eq!(items, ["fill M0,0 L100,0 L100,0 L100,100 Z", "edge 0,255,0 M0,0 L100,0 L100,0 L100,100"]);
}

#[test]
fn the_lines_of_a_disjoint_polyline_bound_one_region_of_a_figure() {
    let lines = el(4, 2, &be(&[0, 0, 100, 0, 100, 100, 0, 100]));
    let items = figure(&[lines]);
    assert_eq!(items, ["fill M0,0 L100,0 L100,100 L0,100 Z", "edge 0,255,0 M100,100 L0,100 M0,0 L100,0"]);
}

#[test]
fn text_is_set_at_its_character_height_in_the_listed_font() {
    let bytes = cgm(
        &[el(1, 13, &[s("Times-Roman"), s("Helvetica-BoldOblique")].concat())],
        &[extent()],
        &[
            el(5, 10, &be(&[2])),
            el(5, 15, &be(&[70])),
            // Not final: the rest of the string follows in APPEND TEXT.
            el(4, 4, &[be(&[100, 200, 0]), s("Hel")].concat()),
            el(4, 6, &[be(&[1]), s("lo")].concat()),
            // Cap-aligned text: its baseline is a character height below the point.
            el(5, 18, &be(&[0, 2, 0, 0, 0, 0])),
            el(4, 4, &[be(&[100, 100, 1]), s("Cap")].concat()),
        ],
    );
    let c = read(&bytes);
    assert_eq!(c.notes, Default::default());
    let [Item::Text(a), Item::Text(b)] = &c.picture.items[..] else { panic!("two strings: {:?}", c.picture.items) };
    assert_eq!(a.text, "Hello");
    assert_eq!((a.font.family.as_str(), a.font.weight, a.font.italic), ("Helvetica", 700, true));
    // 70 units are 40.32 pt of cap height, 0.7 of the type size.
    assert!((f64::from(a.font.height) + 57.6).abs() < 1e-3, "{}", a.font.height);
    let at = pt(100.0, 200.0);
    assert!((a.transform[4] - at.x).abs() < 1e-6 && (a.transform[5] - at.y).abs() < 1e-6, "{:?}", a.transform);
    assert_eq!(b.v_align, VAlign::Baseline);
    assert!((b.transform[5] - (pt(100.0, 100.0).y + 40.32)).abs() < 1e-6, "{:?}", b.transform);
}

#[test]
fn text_follows_the_orientation_of_the_vdc_extent() {
    // The default character orientation in the ordinary extent draws upright text; an extent
    // whose first corner is its top left turns the picture over, and the text with it.
    let det = |extent: Vec<u8>| {
        let c = read(&cgm(&[], &[extent], &[el(4, 4, &[be(&[100, 200, 1]), s("A")].concat())]));
        let [Item::Text(t)] = &c.picture.items[..] else { panic!("one string: {:?}", c.picture.items) };
        t.transform[0] * t.transform[3] - t.transform[1] * t.transform[2]
    };
    assert!(det(extent()) > 0.0);
    assert!(det(el(2, 6, &be(&[0, 500, 1000, 0]))) < 0.0);
}

#[test]
fn characters_widen_by_the_ratio_of_the_base_vector_to_the_up_vector() {
    // The up vector, the base vector and the expansion factor (fixed point), then the width.
    for (orientation, expansion, width) in [([0, 1, 2, 0], [1, 0], 2.0), ([0, 100, 50, 0], [1, 0], 0.5), ([0, 50, 100, 0], [3, 0], 6.0)] {
        let text = el(4, 4, &[be(&[100, 200, 1]), s("A")].concat());
        let c = read(&cgm(&[], &[extent()], &[el(5, 16, &be(&orientation)), el(5, 12, &be(&expansion)), text]));
        let [Item::Text(t)] = &c.picture.items[..] else { panic!("one string: {:?}", c.picture.items) };
        assert!((t.transform[0] - width).abs() < 1e-9, "{orientation:?}: {:?}", t.transform);
        // Their height stays the character height.
        assert!((t.transform[3] - 1.0).abs() < 1e-9, "{orientation:?}: {:?}", t.transform);
    }
}

#[test]
fn characters_widen_by_vectors_of_any_length() {
    let real = |v: &[f64]| v.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<_>>();
    // VDC and real numbers of 64 bits.
    let float64 = be(&[0, 12, 52]);
    let descriptor = [el(1, 3, &be(&[1])), el(1, 5, &float64)];
    // The smallest number is 2^-1074, which powi reaches in two steps.
    let two = |e: i32| 2f64.powi(e / 2) * 2f64.powi(e - e / 2);
    // Text in a picture `size` units wide, for a base vector, an up vector and an expansion factor
    // given as powers of two.
    let text = |size: f64, base: i32, up: i32, expansion: i32| {
        let picture = [el(3, 2, &float64), el(2, 6, &real(&[0.0, 0.0, size, size / 2.0]))];
        let text = el(4, 4, &[real(&[size / 10.0, size / 5.0]), be(&[1]), s("A")].concat());
        let body = [el(5, 16, &real(&[0.0, two(up), two(base), 0.0])), el(5, 12, &real(&[two(expansion)])), text];
        read(&cgm(&descriptor, &picture, &body))
    };
    // The last number is the width, also as a power of two. The last two rows have vectors whose
    // lengths in points are too large and too small for a number.
    for (size, base, up, expansion, width) in [
        (1000.0, 600, -476, -1074, 2),
        (1000.0, 600, -470, -1074, -4),
        (1000.0, -500, 600, 1023, -77),
        (1000.0, -1074, -1074, 0, 0),
        (1.0, 1023, 1022, 0, 1),
        (1e6, -1073, -1074, 0, 1),
    ] {
        let c = text(size, base, up, expansion);
        assert_eq!(c.notes.damaged_elements, 0, "base 2^{base}, up 2^{up}");
        let [Item::Text(t)] = &c.picture.items[..] else { panic!("one string: {:?}", c.picture.items) };
        assert!((t.transform[0] / two(width) - 1.0).abs() < 1e-9, "base 2^{base}, up 2^{up}: {:?}", t.transform);
        assert!((t.transform[3] - 1.0).abs() < 1e-9, "base 2^{base}, up 2^{up}: {:?}", t.transform);
    }
    // A width past the largest number, or one that rounds to 0, cannot be drawn: the text is
    // dropped and counted.
    for (base, up, expansion) in [(1000, -1000, 0), (1023, 0, 1), (-1000, 1000, 0), (-1074, 0, -1)] {
        let c = text(1000.0, base, up, expansion);
        assert_eq!(c.notes.damaged_elements, 1, "base 2^{base}, up 2^{up}");
        assert!(c.picture.items.is_empty(), "base 2^{base}, up 2^{up}: {:?}", c.picture.items);
    }
}

#[test]
fn font_names_are_read_in_the_encoding_begin_metafile_gives() {
    // BEGIN METAFILE's string starts with ESC 2/5 2/15 4/9 for UTF-8 and 4/12 for UTF-16.
    let family = |id: &[u8], name: &[u8]| {
        let string = |bytes: &[u8]| [vec![bytes.len() as u8], bytes.to_vec()].concat();
        let rest = cgm(&[el(1, 13, &string(name))], &[extent()], &[el(4, 4, &[be(&[100, 200, 1]), s("A")].concat())]);
        let c = read(&[&el(0, 1, &string(id))[..], &rest[el(0, 1, &s("test")).len()..]].concat());
        assert_eq!(c.notes, Default::default());
        let [Item::Text(t)] = &c.picture.items[..] else { panic!("one string: {:?}", c.picture.items) };
        t.font.family.clone()
    };
    let utf16: Vec<u8> = "Größe".encode_utf16().flat_map(u16::to_be_bytes).collect();
    assert_eq!(family(b"\x1B%/Itest", "Größe".as_bytes()), "Größe");
    assert_eq!(family(b"\x1B%/Ltest", &utf16), "Größe");
    assert_eq!(family(b"test", b"Gr\xF6\xDFe"), "Größe");
}

#[test]
fn appended_text_counts_characters_not_bytes() {
    // 16,383 two-byte characters in Latin-1 as UTF-8 would be 32,766 bytes: one more character
    // fits, so "b" is kept and "c" is cut.
    let text = vec![0xE9u8; 16_383];
    let string = [
        vec![255],
        (0x8000u16 | 8192).to_be_bytes().to_vec(),
        text[..8192].to_vec(),
        ((text.len() - 8192) as u16).to_be_bytes().to_vec(),
        text[8192..].to_vec(),
    ]
    .concat();
    let data = [be(&[100, 200, 0]), string].concat();
    let mut element = ((4u16 << 12) | (4 << 5) | 31).to_be_bytes().to_vec();
    element.extend((0x8000u16 | 8192).to_be_bytes());
    element.extend_from_slice(&data[..8192]);
    element.extend(((data.len() - 8192) as u16).to_be_bytes());
    element.extend_from_slice(&data[8192..]);
    if data.len() % 2 == 1 {
        element.push(0);
    }
    // Latin-1 as the alternate character set, selected for the string.
    let list = el(1, 14, &[be(&[0]), s("B"), be(&[1]), s("A")].concat());
    let body = [el(5, 19, &be(&[1])), el(5, 20, &be(&[2])), element, el(4, 6, &[be(&[1]), s("bc")].concat())];
    let c = read(&cgm(&[list], &[extent()], &body));
    assert!(c.notes.text_cut);
    let [Item::Text(t)] = &c.picture.items[..] else { panic!("one string: {:?}", c.picture.items) };
    assert_eq!(t.text, format!("{}b", "é".repeat(16_383)));
}

#[test]
fn text_cut_at_the_character_limit_is_noted() {
    for append in [false, true] {
        for extra in [0, 1] {
            let text = "a".repeat(if append { 16_383 } else { 16_384 + extra });
            // Both the string and the long-form TEXT element span two partitions.
            let string = [
                vec![255],
                (0x8000u16 | 8192).to_be_bytes().to_vec(),
                text.as_bytes()[..8192].to_vec(),
                ((text.len() - 8192) as u16).to_be_bytes().to_vec(),
                text.as_bytes()[8192..].to_vec(),
            ]
            .concat();
            let data = [be(&[100, 200, if append { 0 } else { 1 }]), string].concat();
            let mut element = ((4u16 << 12) | (4 << 5) | 31).to_be_bytes().to_vec();
            element.extend((0x8000u16 | 8192).to_be_bytes());
            element.extend_from_slice(&data[..8192]);
            element.extend(((data.len() - 8192) as u16).to_be_bytes());
            element.extend_from_slice(&data[8192..]);
            if data.len() % 2 == 1 {
                element.push(0);
            }
            let mut body = vec![element];
            if append {
                body.push(el(4, 6, &[be(&[1]), s(if extra == 0 { "b" } else { "bc" })].concat()));
            }
            let c = read(&cgm(&[], &[extent()], &body));
            assert_eq!(c.notes.text_cut, extra > 0, "append={append}, extra={extra}");
            assert!(!c.picture.truncated);
            let [Item::Text(t)] = &c.picture.items[..] else { panic!("one string: {:?}", c.picture.items) };
            let expected = if append { format!("{}b", "a".repeat(16_383)) } else { "a".repeat(16_384) };
            assert_eq!(t.text, expected);
        }
    }
}

#[test]
fn text_the_reader_sets_differently_is_noted() {
    let bytes = cgm(
        &[],
        &[extent()],
        &[
            el(5, 13, &[0, 0, 0x80, 0]),
            el(4, 5, &[be(&[300, 70, 100, 50, 1]), s("Box")].concat()),
            el(5, 17, &be(&[2])),
            el(4, 4, &[be(&[0, 0, 1]), s("up")].concat()),
        ],
    );
    let n = read(&bytes).notes;
    assert!(n.restricted_text && n.character_spacing && n.text_path, "{n:?}");
}

#[test]
fn appended_text_after_a_text_attribute_change_is_noted() {
    let body = |color: [u8; 3]| {
        cgm(
            &[],
            &[extent(), direct()],
            &[
                el(5, 14, &[255, 0, 0]),
                el(4, 4, &[be(&[100, 200, 0]), s("Hel")].concat()),
                el(5, 14, &color),
                el(4, 6, &[be(&[1]), s("lo")].concat()),
            ],
        )
    };
    let c = read(&body([0, 0, 255]));
    assert!(c.notes.append_attributes, "{:?}", c.notes);
    let [Item::Text(t)] = &c.picture.items[..] else { panic!("one string: {:?}", c.picture.items) };
    assert_eq!(t.text, "Hello");
    // The same color again is no change.
    assert!(!read(&body([255, 0, 0])).notes.append_attributes);
}

#[test]
fn text_in_a_utf8_character_set_is_decoded_as_utf8() {
    // CHARACTER SET LIST: Latin-1's G-set, then UTF-8 as a complete code.
    let list = el(1, 14, &[be(&[0]), s("B"), be(&[4]), s("/I"), be(&[4]), s("/L")].concat());
    let text = |index: i16, bytes: &[u8]| {
        let string = [vec![bytes.len() as u8], bytes.to_vec()].concat();
        let c = read(&cgm(std::slice::from_ref(&list), &[extent()], &[el(5, 19, &be(&[index])), el(4, 4, &[be(&[100, 200, 1]), string].concat())]));
        let [Item::Text(t)] = &c.picture.items[..] else { panic!("one string: {:?}", c.picture.items) };
        t.text.clone()
    };
    assert_eq!(text(2, "é".as_bytes()), "é");
    assert_eq!(text(1, &[0xE9]), "é");
    // UTF-16, big-endian; a last odd byte is no character of its own.
    assert_eq!(text(3, &[0x00, 0xE9, 0x4E]), "é\u{FFFD}");
}

#[test]
fn alpha_color_models_read_four_components() {
    // COLOUR MODEL 6 is RGB-alpha: a transparent red cell, then an opaque blue one.
    let data = [be(&[0, 0, 200, 100, 200, 0, 2, 1, 8, 1]), vec![255, 0, 0, 0, 0, 0, 255, 255]].concat();
    let c = read(&cgm(&[el(1, 19, &be(&[6]))], &[extent(), direct()], &[el(4, 9, &data)]));
    let [Item::Path { .. }, Item::Bitmap { rgba, .. }] = &c.picture.items[..] else { panic!("a background and a bitmap: {:?}", c.picture.items) };
    assert_eq!(rgba, &[255, 0, 0, 0, 0, 0, 255, 255]);
    assert!(!c.notes.cie_colors, "{:?}", c.notes);
    // A direct line color takes four components too, keeps its alpha, and the line after it is
    // still read.
    let c = read(&cgm(&[el(1, 19, &be(&[8]))], &[extent(), direct()], &[el(5, 4, &[0, 255, 0, 128]), el(4, 1, &be(&[0, 0, 100, 100]))]));
    let [Item::Path { .. }, Item::Path { stroke: Some((color, _)), .. }] = &c.picture.items[..] else {
        panic!("a background and a line: {:?}", c.picture.items)
    };
    assert_eq!(*color, [0, 255, 0, 128]);
}

#[test]
fn alpha_color_models_keep_alpha_in_the_background_and_the_color_table() {
    // RGB-alpha: a translucent background, then table entry 2 drawn as an indexed line color.
    let model = el(1, 19, &be(&[6]));
    let table = el(5, 34, &[2, 0, 0, 255, 64]);
    let c = read(&cgm(
        std::slice::from_ref(&model),
        &[extent(), el(2, 7, &[10, 20, 30, 40])],
        &[table.clone(), el(5, 4, &[2]), el(4, 1, &be(&[0, 0, 100, 100]))],
    ));
    let [Item::Path { fill: Some(bg), .. }, Item::Path { stroke: Some((line, _)), .. }] = &c.picture.items[..] else {
        panic!("a background and a line: {:?}", c.picture.items)
    };
    assert_eq!(*bg, [10, 20, 30, 40]);
    assert_eq!(*line, [0, 0, 255, 64]);
    // A white background is drawn too, under the translucent colors.
    let c = read(&cgm(std::slice::from_ref(&model), &[extent(), el(2, 7, &[255, 255, 255, 255])], &[]));
    let [Item::Path { fill: Some(bg), .. }] = &c.picture.items[..] else { panic!("a background: {:?}", c.picture.items) };
    assert_eq!(*bg, [255, 255, 255, 255]);
    // An indexed cell array takes the alpha of its table entries; the default ones are opaque.
    // Without BACKGROUND COLOUR the default opaque white is drawn first.
    let data = [be(&[0, 0, 200, 100, 200, 0, 2, 1, 8, 1]), vec![2, 1]].concat();
    let c = read(&cgm(&[model], &[extent()], &[table, el(4, 9, &data)]));
    let [Item::Path { fill: Some([255, 255, 255, 255]), .. }, Item::Bitmap { rgba, .. }] = &c.picture.items[..] else {
        panic!("a background and a bitmap: {:?}", c.picture.items)
    };
    assert_eq!(rgba, &[0, 0, 255, 64, 0, 0, 0, 255]);
}

#[test]
fn text_in_an_unsupported_character_set_is_noted() {
    // ASCII's 94-character G-set, Latin-1's 96-character G-set, UTF-8, and a 94-character
    // multibyte set.
    let list = el(1, 14, &[be(&[0]), s("B"), be(&[1]), s("A"), be(&[4]), s("/I"), be(&[2]), s("A")].concat());
    // CHARACTER SET INDEX and ALTERNATE CHARACTER SET INDEX, then one string.
    let text = |index: i16, alternate: i16, string: Vec<u8>| {
        let sets = [el(5, 19, &be(&[index])), el(5, 20, &be(&[alternate])), el(4, 4, &[be(&[100, 200, 1]), string].concat())];
        let c = read(&cgm(std::slice::from_ref(&list), &[extent()], &sets));
        let [Item::Text(t)] = &c.picture.items[..] else { panic!("one string: {:?}", c.picture.items) };
        (t.text.clone(), c.notes.unsupported_char_set)
    };
    let note = |index: i16, alternate: i16, string: Vec<u8>| text(index, alternate, string).1;
    assert_eq!(text(1, 2, vec![1, 0xE9]), ("é".to_string(), false));
    assert_eq!(text(2, 2, vec![1, 0xE9]), ("é".to_string(), false));
    // The multibyte set is read as Latin-1.
    assert_eq!(text(4, 2, s("a")), ("a".to_string(), true));
    // Bytes from 0x80 and spaces are not in the selected set, so they are no note.
    assert_eq!(text(4, 2, vec![3, 0xE9, 0x20, 0xE9]), ("é é".to_string(), false));
    // An index the list does not hold is noted.
    assert!(note(9, 2, s("a")));
    assert!(note(1, 9, vec![1, 0xE9]));
    // Bytes from 0x80 in an alternate set that is not Latin-1 are noted: the multibyte set, and
    // ASCII, the default alternate set here.
    assert!(note(1, 4, vec![1, 0xE9]));
    assert!(note(1, 1, vec![1, 0xE9]));
    assert!(!note(1, 4, s("a")));
    // Listing the set without selecting it is no note.
    let c = read(&cgm(std::slice::from_ref(&list), &[extent()], &[el(4, 4, &[be(&[100, 200, 1]), s("a")].concat())]));
    assert!(!c.notes.unsupported_char_set);
    // SHIFT OUT, an escape sequence and a single shift are not decoded, so they are noted even
    // with Latin-1 as the alternate set.
    assert!(note(1, 2, vec![2, 0x0E, 0x69]));
    assert!(note(1, 2, vec![4, 0x1B, 0x28, 0x30, 0x61]));
    assert!(note(1, 2, vec![2, 0x8E, 0x69]));
}

#[test]
fn cell_arrays_become_bitmaps_packed_or_run_length() {
    // 2 × 2 cells over (0, 0) to (200, 100), the first row along the bottom: red, green, then
    // blue, white.
    let corners = be(&[0, 0, 200, 100, 200, 0]);
    let packed = [corners.clone(), be(&[2, 2, 8, 1]), vec![255, 0, 0, 0, 255, 0], vec![0, 0, 255, 255, 255, 255]].concat();
    let run = |color: [u8; 3]| [be(&[1]), color.to_vec()].concat();
    let runs = [corners.clone(), be(&[2, 2, 8, 0]), run([255, 0, 0]), run([0, 255, 0]), run([0, 0, 255]), run([255, 255, 255])].concat();
    for data in [packed, runs] {
        let items = read(&cgm(&[], &[extent(), direct()], &[el(4, 9, &data)])).picture.items;
        let [Item::Bitmap { width: 2, height: 2, rgba, transform, .. }] = &items[..] else { panic!("one bitmap: {items:?}") };
        assert_eq!(&rgba[..8], &[255, 0, 0, 255, 0, 255, 0, 255]);
        assert_eq!(&rgba[8..12], &[0, 0, 255, 255]);
        // The unit square's top-left corner (the first cell) is P, at the bottom of the picture.
        let p = pt(0.0, 0.0);
        assert!((transform[4] - p.x).abs() < 1e-6 && (transform[5] - p.y).abs() < 1e-6 && transform[3] < 0.0, "{transform:?}");
    }
    // 4-bit indexed cells through the default color table, each row padded to a word.
    let indexed = [corners, be(&[2, 2, 4, 1]), vec![0x23, 0, 0x41, 0]].concat();
    let items = read(&cgm(&[], &[extent()], &[el(4, 9, &indexed)])).picture.items;
    let [Item::Bitmap { rgba, .. }] = &items[..] else { panic!("one bitmap") };
    assert_eq!(rgba, &[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 0, 0, 0, 255]);
    // Cells that run past the data are left out and counted, and so is an array of more than
    // 2^24 cells, before its cells are read. Every row of that array holds one complete run (a
    // count, a cell and the pad to a word), so the file is large enough for the run-length
    // allowance to admit it and only the cell limit drops it.
    let short = [be(&[0, 0, 200, 100, 200, 0, 2, 2, 8, 1]), vec![255, 0, 0]].concat();
    let p = read(&cgm(&[], &[extent(), direct()], &[el(4, 9, &short)])).picture;
    assert!(p.items.is_empty() && p.dropped_images == 1);
    let row = [be(&[4097]), vec![255, 0, 0, 0]].concat();
    let huge = [be(&[0, 0, 200, 100, 200, 0, 4097, 4096, 8, 0]), row.repeat(4096)].concat();
    let p = read(&cgm(&[], &[extent(), direct()], &[el(4, 9, &huge)])).picture;
    assert!(p.items.is_empty() && p.dropped_images == 1);
}

#[test]
fn cell_rows_start_on_a_word_of_the_file() {
    // With 8-bit integers the parameters before the rows take 17 bytes: three points, nx, ny,
    // the local precision and the mode. The row of indexed cells 2 and 3 (red and green) starts
    // after the pad byte.
    let narrow = [el(1, 4, &be(&[8]))];
    let head = [be(&[0, 0, 200, 100, 200, 0]), vec![2, 1, 8], be(&[1])].concat();
    assert_eq!(head.len(), 17);
    let red_green = [255, 0, 0, 255, 0, 255, 0, 255];
    let short = el(4, 9, &[head.clone(), vec![0, 2, 3]].concat());
    // The same array in two partitions, the first ending after the 17 bytes: its pad byte is the
    // word boundary, so the row starts at the second partition.
    let mut parts = ((4u16 << 12) | (9 << 5) | 31).to_be_bytes().to_vec();
    parts.extend((0x8000u16 | 17).to_be_bytes());
    parts.extend(&head);
    parts.push(0);
    parts.extend(2u16.to_be_bytes());
    parts.extend([2, 3]);
    for element in [short, parts] {
        let items = read(&cgm(&narrow, &[extent()], &[element])).picture.items;
        let [Item::Bitmap { width: 2, height: 1, rgba, .. }] = &items[..] else { panic!("one bitmap: {items:?}") };
        assert_eq!(rgba, &red_green);
    }
}

/// A run-length cell array of `ny` rows of `nx` cells of one color: eight bytes a row that
/// decode to `4 * nx` bytes. The integer precision is 32 bits so that one run can be that long.
fn long_run(nx: u32, ny: u32) -> Vec<u8> {
    let (x, y, local, mode) = (nx.to_be_bytes(), ny.to_be_bytes(), 0u32.to_be_bytes(), be(&[0]));
    // A count and a cell, then the pad to a word.
    let row = [x.to_vec(), vec![255, 0, 0, 0]].concat();
    el(4, 9, &[be(&[0, 0, 200, 100, 200, 0]), x.to_vec(), y.to_vec(), local.to_vec(), mode, row.repeat(ny as usize)].concat())
}

#[test]
fn a_run_length_cell_array_that_decodes_to_far_more_than_its_bytes_is_dropped() {
    let wide = [el(1, 4, &be(&[32]))];
    let one = |nx: u32, ny: u32| read(&cgm(&wide, &[extent(), direct()], &[long_run(nx, ny)])).picture;
    // 8 KiB of cells decode to 64 MiB: left out and counted, without being decoded.
    let element = long_run(1 << 14, 1 << 10);
    assert!(element.len() < 10_000, "{}", element.len());
    let p = one(1 << 14, 1 << 10);
    assert!(p.items.is_empty() && p.dropped_images == 1 && !p.truncated, "{p:?}");
    // The same array at a size a small file is allowed is a bitmap.
    let p = one(30_000, 1);
    assert!(matches!(&p.items[..], [Item::Bitmap { width: 30_000, height: 1, rgba, .. }] if rgba.len() == 4 * 30_000), "{p:?}");
    assert_eq!(p.dropped_images, 0);
    // The allowance is shared by all the arrays of a file: two of 8 MiB fit, a third does not.
    let p = read(&cgm(&wide, &[extent(), direct()], &[long_run(30_000, 70), long_run(30_000, 70), long_run(30_000, 70)])).picture;
    assert_eq!((p.items.len(), p.dropped_images), (2, 1), "{p:?}");
}

#[test]
fn primitives_cut_short_are_left_out_and_counted() {
    // A rectangle with one corner, an arc closed without its close type, a polyline of one point
    // and polylines that end partway through their second or third point. Polygon sets end
    // partway through a point or before its edge flag.
    let c = read(&cgm(
        &[],
        &[extent()],
        &[
            solid(),
            el(4, 11, &be(&[0, 0])),
            el(4, 16, &be(&[100, 400, 1, 0, 0, 1, 50])),
            el(4, 1, &be(&[5, 5])),
            el(4, 1, &be(&[0, 0, 10])),
            el(4, 1, &be(&[0, 0, 10, 10, 20])),
            el(4, 8, &be(&[0, 0, 1, 10, 0, 1, 10, 10, 3, 20])),
            el(4, 8, &be(&[0, 0, 1, 10, 0, 1, 10, 10, 3, 20, 20])),
            el(4, 11, &be(&[0, 0, 10, 10])),
        ],
    ));
    assert_eq!(c.picture.items.len(), 1);
    assert_eq!(c.notes.damaged_elements, 7);
    assert!(!c.picture.truncated);
}

#[test]
fn paths_whose_real_coordinates_overflow_are_counted_once_per_element() {
    let real = |v: &[f64]| v.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<_>>();
    let fixed = |v: f64| ((v * 65536.0) as i32).to_be_bytes().to_vec();
    let real_extent = el(2, 6, &[fixed(0.0), fixed(0.0), fixed(576.0), fixed(288.0)].concat());
    // These coordinates are finite in f64, but the mapped points do not fit in f32.
    let large = 1e40;
    let line = el(4, 1, &real(&[large, 0.0, large, 10.0]));
    let set = [real(&[large, 0.0]), be(&[1]), real(&[large, 10.0]), be(&[1]), real(&[large, 20.0]), be(&[3])].concat();
    let cases = [
        (vec![line.clone()], 1),
        (vec![el(4, 7, &real(&[large, 0.0, large, 10.0, large, 20.0]))], 1),
        (vec![el(4, 8, &set)], 1),
        // Two rejected markers still count once, and a valid marker in the same element survives.
        (vec![el(4, 3, &real(&[large, 0.0, large, 10.0, 10.0, 10.0]))], 2),
        (vec![el(4, 12, &real(&[large, 0.0, 10.0]))], 1),
        (vec![el(4, 15, &real(&[large, 0.0, 1.0, 0.0, 0.0, 1.0, 10.0]))], 1),
        (vec![el(4, 16, &[real(&[large, 0.0, 1.0, 0.0, 0.0, 1.0, 10.0]), be(&[0])].concat())], 1),
        (vec![el(4, 17, &real(&[large, 0.0, 0.0, 10.0, 10.0, 0.0]))], 1),
        (vec![el(4, 26, &[be(&[2]), real(&[large, 0.0, large, 10.0, large, 20.0, large, 30.0])].concat())], 1),
        (vec![el(0, 8, &[]), line, el(0, 9, &[])], 1),
    ];
    for (primitives, kept) in cases {
        let mut body = vec![solid(), el(5, 30, &be(&[1])), el(3, 2, &be(&[0, 12, 52]))];
        body.extend(primitives);
        // Valid empty paths are harmless, and a subsequent valid shape still draws.
        body.extend([el(4, 8, &[]), el(0, 8, &[]), el(0, 9, &[]), el(4, 11, &real(&[0.0, 0.0, 10.0, 10.0]))]);
        let c = read(&cgm(&[el(1, 3, &be(&[1]))], std::slice::from_ref(&real_extent), &body));
        assert_eq!(c.notes.damaged_elements, 1, "{body:?}");
        assert_eq!(c.picture.items.len(), kept, "{body:?}");
        assert!(!c.picture.truncated);
    }
}

/// `n` POLYLINEs of two points: an item of two segments each, small enough that the picture
/// reaches its item limit before its byte budget.
fn lines(n: usize) -> Vec<Vec<u8>> {
    vec![el(4, 1, &be(&[0, 0, 10, 10])); n]
}

#[test]
fn a_picture_past_its_item_limit_stops_there() {
    // More lines than a picture keeps items, then a primitive the reader doesn't play: past the
    // limit it is not reached. The lines stay well inside the segment and byte limits.
    let c = read(&cgm(&[], &[extent()], &[lines((1 << 20) + 1), vec![el(4, 24, &be(&[0, 0]))]].concat()));
    assert!(c.picture.truncated);
    assert_eq!(c.picture.items.len(), 1 << 20);
    assert_eq!(c.picture.skipped_records, 0);
}

#[test]
fn a_cell_array_at_the_item_limit_is_counted_as_dropped() {
    let cells = el(4, 9, &[be(&[0, 0, 10, 10, 10, 0, 1, 1, 8, 1]), vec![1, 0]].concat());
    {
        // Its cells are cut short: at the limit the array is dropped without being decoded.
        let short = el(4, 9, &be(&[0, 0, 10, 10, 10, 0, 1, 1, 8, 1]));
        let full = read(&cgm(&[], &[extent()], &[lines(1 << 20), vec![short]].concat()));
        assert_eq!(full.picture.truncation_reason, Some(craft_metafile::TruncationReason::OpcodeLimitExceeded));
        assert_eq!((full.picture.items.len(), full.picture.dropped_images), (1 << 20, 1));
    }
    let room = read(&cgm(&[], &[extent()], &[lines((1 << 20) - 1), vec![cells]].concat()));
    assert!(!room.picture.truncated);
    assert_eq!(room.picture.dropped_images, 0);
    assert!(matches!(room.picture.items.last(), Some(Item::Bitmap { .. })));
}

#[test]
fn text_continued_after_a_clip_change_keeps_the_clip_it_began_under() {
    let body = [el(4, 4, &[be(&[100, 100, 0]), s("Hel")].concat()), el(3, 5, &be(&[0, 0, 500, 250])), el(4, 6, &[be(&[1]), s("lo")].concat())];
    let items = read(&cgm(&[], &[extent()], &body)).picture.items;
    let [Item::Text(t)] = &items[..] else { panic!("one text: {items:?}") };
    assert_eq!(t.text, "Hello");
    assert_eq!(t.region, Some(vec![[0.0, 0.0, 576.0, 288.0]]), "the extent");
}

#[test]
fn markers_are_drawn_at_their_points() {
    let items = read(&cgm(&[], &[extent()], &[el(5, 6, &be(&[4])), el(4, 3, &be(&[100, 100, 900, 400]))])).picture.items;
    assert_eq!(items.len(), 2);
    // A nominal marker is 1/100 of the longer side across: 5.76 pt.
    let b = bounds(&items[1]);
    assert!((b.center() - pt(900.0, 400.0)).hypot() < 1e-3 && (b.width() - 5.76).abs() < 1e-2, "{b:?}");
}

#[test]
fn the_clip_rectangle_clips_what_follows_while_clipping_is_on() {
    let region = |item: &Item| match item {
        Item::Path { region, .. } => region.clone(),
        _ => None,
    };
    let body = [solid(), el(4, 11, &be(&[0, 0, 10, 10])), el(3, 5, &be(&[0, 0, 500, 250])), el(4, 11, &be(&[0, 0, 10, 10]))];
    let items = read(&cgm(&[], &[extent()], &body)).picture.items;
    assert_eq!(region(&items[0]), Some(vec![[0.0, 0.0, 576.0, 288.0]]), "the extent");
    assert_eq!(region(&items[1]), Some(vec![[0.0, 144.0, 288.0, 288.0]]));
    let off = read(&cgm(&[], &[extent()], &[solid(), el(3, 6, &be(&[0])), el(4, 11, &be(&[0, 0, 10, 10]))])).picture.items;
    assert_eq!(region(&off[0]), None);
    // A clip rectangle reaching past the extent is cut to it, and one outside it hides everything.
    let past = [solid(), el(3, 5, &be(&[500, 0, 1500, 500])), el(4, 11, &be(&[0, 0, 10, 10]))];
    assert_eq!(region(&read(&cgm(&[], &[extent()], &past)).picture.items[0]), Some(vec![[288.0, 0.0, 576.0, 288.0]]));
    let outside = [solid(), el(3, 5, &be(&[1100, 0, 1500, 500])), el(4, 11, &be(&[0, 0, 10, 10]))];
    assert_eq!(region(&read(&cgm(&[], &[extent()], &outside)).picture.items[0]), Some(Vec::new()));
}

#[test]
fn transparency_leaves_the_background_drawn() {
    let background = el(2, 7, &[255, 0, 0]);
    let c = read(&cgm(&[], &[extent(), direct(), background, el(3, 4, &be(&[1]))], &[solid(), el(4, 11, &be(&[0, 0, 10, 10]))]));
    let Item::Path { fill, .. } = &c.picture.items[0] else { panic!("the background") };
    assert_eq!(*fill, Some([255, 0, 0, 255]));
    assert_eq!(c.picture.items.len(), 2);
}

#[test]
fn a_degenerate_extent_clips_to_the_default_frame() {
    let c = read(&cgm(&[], &[el(2, 6, &be(&[10, 10, 10, 20]))], &[el(4, 1, &be(&[0, 0, 100, 100]))]));
    let [Item::Path { region, .. }] = &c.picture.items[..] else { panic!("one line: {:?}", c.picture.items) };
    assert!(region.as_ref().is_some_and(|r| r.iter().all(|[x0, y0, x1, y1]| x1 > x0 && y1 > y0) && !r.is_empty()), "{region:?}");
}

#[test]
fn an_explicit_white_background_is_drawn() {
    let c = read(&cgm(&[], &[extent(), el(2, 7, &[255, 255, 255])], &[]));
    let [Item::Path { fill, .. }] = &c.picture.items[..] else { panic!("the background: {:?}", c.picture.items) };
    assert_eq!(*fill, Some([255, 255, 255, 255]));
    // Without BACKGROUND COLOUR nothing is drawn.
    assert!(read(&cgm(&[], &[extent()], &[])).picture.items.is_empty());
}

#[test]
fn a_font_list_keeps_its_first_256_names() {
    let names: Vec<u8> = (0..300).flat_map(|i| s(&format!("F{i}"))).collect();
    let text = |font: i16| [el(5, 10, &be(&[font])), el(4, 4, &[be(&[100, 100, 1]), s("x")].concat())];
    let bytes = cgm(&[el(1, 13, &names)], &[extent()], &[text(256), text(257)].concat());
    let c = read(&bytes);
    assert!(c.notes.fonts_cut);
    let [Item::Text(a), Item::Text(b)] = &c.picture.items[..] else { panic!("two texts: {:?}", c.picture.items) };
    assert_eq!(a.font.family, "F255");
    assert_ne!(b.font.family, "F256");
}

#[test]
fn clip_coordinates_beyond_f32_keep_clipping_the_picture() {
    let real = |v: &[f64]| v.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<_>>();
    let bytes = cgm(
        &[el(1, 3, &be(&[1]))],
        &[el(3, 2, &be(&[0, 12, 52])), el(2, 6, &real(&[0.0, 0.0, 1000.0, 500.0]))],
        &[
            solid(),
            el(3, 5, &real(&[-2e40, -2e40, -1e40, -1e40])),
            el(4, 11, &real(&[0.0, 0.0, 100.0, 100.0])),
            el(3, 5, &real(&[-1e40, -1e40, 1e40, 1e40])),
            el(4, 11, &real(&[0.0, 0.0, 100.0, 100.0])),
        ],
    );
    let c = read(&bytes);
    assert_eq!(c.picture.items.len(), 2);
    let frame = Rect::new(0.0, 0.0, f64::from(c.picture.width), f64::from(c.picture.height));
    for (i, item) in c.picture.items.iter().enumerate() {
        let Item::Path { region: Some(region), .. } = item else { panic!("a clipped path: {item:?}") };
        if i == 0 {
            assert!(region.is_empty(), "a clip outside the frame hides everything: {region:?}");
            continue;
        }
        let [r] = &region[..] else { panic!("one clip rectangle: {region:?}") };
        assert!(r.iter().all(|v| v.is_finite()));
        let clip = Rect::new(f64::from(r[0]), f64::from(r[1]), f64::from(r[2]), f64::from(r[3]));
        assert!(clip.x0 <= frame.x0 && clip.y0 <= frame.y0 && clip.x1 >= frame.x1 && clip.y1 >= frame.y1, "{clip:?}");
    }
}

#[test]
fn precisions_real_coordinates_partitions_and_default_replacements() {
    // Real VDC (fixed point 16.16), a line width set in the metafile's defaults, and a polyline
    // in two partitions.
    let fixed = |v: f64| ((v * 65536.0) as i32).to_be_bytes().to_vec();
    let mdr = el(1, 12, &[el(2, 3, &be(&[0])), el(5, 3, &fixed(100.0))].concat());
    let real_extent = el(2, 6, &[fixed(0.0), fixed(0.0), fixed(1000.0), fixed(500.0)].concat());
    let points: Vec<u8> = [0.0, 0.0, 500.0, 0.0, 500.0, 250.0, 1000.0, 500.0].iter().flat_map(|v| fixed(*v)).collect();
    let mut body = vec![];
    body.extend(((4u16 << 12) | (1 << 5) | 31).to_be_bytes());
    body.extend((0x8000u16 | 16).to_be_bytes());
    body.extend(&points[..16]);
    body.extend(16u16.to_be_bytes());
    body.extend(&points[16..]);
    let items = read(&cgm(&[el(1, 3, &be(&[1])), mdr], &[real_extent], &[body])).picture.items;
    assert_eq!(items.len(), 1);
    assert!(near(bounds(&items[0]), Rect::new(0.0, 0.0, 576.0, 288.0), 1e-3));
    let Item::Path { stroke: Some((_, w)), .. } = &items[0] else { panic!("a stroke") };
    assert!((w - 57.6).abs() < 1e-3, "{w}");
}

#[test]
fn text_whose_font_height_overflows_is_left_out_and_counted() {
    let fixed = |v: f64| ((v * 65536.0) as i32).to_be_bytes().to_vec();
    let real_extent = el(2, 6, &[fixed(0.0), fixed(0.0), fixed(576.0), fixed(288.0)].concat());
    let text = |value: &str| el(4, 4, &[0.0f64.to_be_bytes().to_vec(), 0.0f64.to_be_bytes().to_vec(), be(&[1]), s(value)].concat());
    // The first height fits in f32, but its font size after cap-height conversion does not.
    for height in [f64::from(f32::MAX) * 0.9, 1e300] {
        let c = read(&cgm(
            &[el(1, 3, &be(&[1]))],
            std::slice::from_ref(&real_extent),
            &[el(3, 2, &be(&[0, 12, 52])), el(5, 15, &height.to_be_bytes()), text("overflow"), el(5, 15, &12.0f64.to_be_bytes()), text("kept")],
        ));
        let [Item::Text(t)] = &c.picture.items[..] else { panic!("one text: {:?}", c.picture.items) };
        assert_eq!(t.text, "kept");
        assert!(t.font.height.is_finite() && t.transform.iter().all(|v| v.is_finite()));
        assert_eq!(c.notes.damaged_elements, 1);
        assert!(!c.picture.truncated);
    }
}

#[test]
fn files_that_are_not_binary_cgm_are_refused() {
    assert_eq!(parse_cgm(b"", 576.0), Err(CgmError::NotCgm));
    assert_eq!(parse_cgm(&[0; 64], 576.0), Err(CgmError::NotCgm));
    assert!(!is_cgm(&[0; 64]));
    assert_eq!(parse_cgm(b"BEGMF 'drawing';\nmfversion 1;\n", 576.0), Err(CgmError::NotBinary));
    let mut b = el(0, 1, &s("empty"));
    b.extend(el(1, 1, &be(&[1])));
    b.extend(el(0, 2, &[]));
    assert!(is_cgm(&b));
    assert_eq!(parse_cgm(&b, 576.0), Err(CgmError::NoPicture));
    // No-ops between BEGIN METAFILE and METAFILE VERSION are skipped; another element is not.
    let with = |between: Vec<u8>| [el(0, 1, &s("x")), between, el(1, 1, &be(&[1]))].concat();
    assert!(is_cgm(&with([el(0, 0, &[]), el(0, 0, &[0, 0])].concat())));
    assert!(!is_cgm(&with(el(1, 2, &s("d")))));
}

#[test]
fn a_picture_without_end_picture_is_cut_short() {
    let mut b = el(0, 1, &s("test"));
    b.extend(el(1, 1, &be(&[1])));
    b.extend(el(0, 3, &s("p1")));
    b.extend(extent());
    b.extend(el(0, 4, &[]));
    b.extend(solid());
    b.extend(el(4, 11, &be(&[0, 0, 100, 100])));
    b.extend(el(0, 2, &[]));
    let p = read(&b).picture;
    assert_eq!(p.items.len(), 1);
    assert_eq!(p.truncation_reason, Some(craft_metafile::TruncationReason::PrematureEof));
}

#[test]
fn a_picture_cut_short_keeps_what_came_before() {
    let full = cgm(&[], &[extent()], &[solid(), el(4, 11, &be(&[0, 0, 100, 100])), el(4, 11, &be(&[200, 0, 300, 100]))]);
    let p = read(&full[..full.len() - 10]).picture;
    assert_eq!(p.items.len(), 1);
    assert!(p.truncated);
    assert!(!read(&full).picture.truncated);
}

#[test]
fn a_figure_open_where_the_file_ends_keeps_its_segments() {
    let mut b = el(0, 1, &s("test"));
    b.extend(el(1, 1, &be(&[1])));
    b.extend(el(0, 3, &s("p1")));
    b.extend(extent());
    b.extend(el(0, 4, &[]));
    b.extend(solid());
    b.extend(el(0, 8, &[]));
    let mut lines = b.clone();
    b.extend(el(4, 7, &be(&[0, 0, 100, 0, 100, 100])));
    let p = read(&b).picture;
    assert!(p.truncated);
    let [Item::Path { fill: Some(_), .. }] = &p.items[..] else { panic!("the open figure's shape: {:?}", p.items) };
    // So does its outline when that is an item of its own.
    lines.extend(el(5, 30, &be(&[1])));
    lines.extend(line(&[0, 0, 100, 0, 100, 100]));
    let p = read(&lines).picture;
    assert!(p.truncated);
    let [Item::Path { fill: Some(_), .. }, Item::Path { segs, stroke: Some(_), .. }] = &p.items[..] else {
        panic!("the open figure's shape and outline: {:?}", p.items)
    };
    assert_eq!(steps(segs), "M0,0 L100,0 L100,100");
}

#[test]
fn text_pending_in_a_figure_closed_by_the_picture_or_file_end_is_drawn_over_its_fill() {
    let figure = [solid(), el(0, 8, &[]), el(4, 1, &be(&[0, 0, 100, 0, 100, 100])), el(4, 4, &[be(&[10, 10, 0]), s("Hi")].concat())];
    let start = || {
        let mut b = el(0, 1, &s("test"));
        b.extend(el(1, 1, &be(&[1])));
        b.extend(el(0, 3, &s("p1")));
        b.extend(extent());
        b.extend(el(0, 4, &[]));
        figure.iter().for_each(|e| b.extend(e));
        b
    };
    let kinds = |bytes: &[u8]| read(bytes).picture.items.iter().map(|i| matches!(i, Item::Text(_))).collect::<Vec<_>>();
    let closed = kinds(&cgm(&[], &[extent()], &[figure.to_vec(), vec![el(0, 9, &[])]].concat()));
    assert_eq!(closed, [false, true], "after END FIGURE the text is drawn over the fill");
    let at_end_picture = cgm(&[], &[extent()], &figure);
    let at_end_metafile = [start(), el(0, 2, &[])].concat();
    let at_file_end = start();
    for (end, bytes) in [("END PICTURE", at_end_picture), ("END METAFILE", at_end_metafile), ("the end of the file", at_file_end)] {
        assert_eq!(kinds(&bytes), closed, "a figure closed by {end}");
    }
}

#[test]
fn begin_picture_body_opens_a_picture_once() {
    let rect = |x: i16| el(4, 11, &be(&[x, 0, x + 100, 100]));
    // Another BEGIN PICTURE BODY inside the picture draws no second background.
    let bytes = cgm(&[], &[extent(), direct(), el(2, 7, &[255, 0, 0])], &[solid(), rect(0), el(0, 4, &[]), rect(200)]);
    let c = read(&bytes);
    assert_eq!(c.picture.items.len(), 3, "{:?}", c.picture.items);
    // One after END PICTURE draws nothing into the finished picture.
    let full = cgm(&[], &[extent()], &[solid(), rect(0)]);
    let end = full.len() - 2;
    let bytes = [&full[..end], &el(0, 4, &[]), &rect(200), &full[end..]].concat();
    let c = read(&bytes);
    assert_eq!(c.picture.items.len(), 1, "{:?}", c.picture.items);
    assert!(!c.picture.truncated);
}

#[test]
fn damage_after_end_picture_leaves_the_picture_complete() {
    let full = cgm(&[], &[extent()], &[solid(), el(4, 11, &be(&[0, 0, 100, 100]))]);
    // A stray byte where END METAFILE should be.
    let bytes = [&full[..full.len() - 2], &[0u8][..]].concat();
    let p = read(&bytes).picture;
    assert_eq!(p.items.len(), 1);
    assert!(!p.truncated, "{:?}", p.truncation_reason);
}

#[test]
fn settings_cut_short_are_counted() {
    let rect = el(4, 11, &be(&[0, 0, 100, 100]));
    // A VDC EXTENT cut short in the picture, and in METAFILE DEFAULTS REPLACEMENT a LINE WIDTH
    // cut short followed by an element that runs past the end.
    let mdr = el(1, 12, &[el(5, 3, &[0]), vec![0x50, 0x6A]].concat());
    let c = read(&cgm(&[mdr], &[el(2, 6, &be(&[0, 0, 1000]))], &[solid(), rect]));
    assert_eq!(c.picture.items.len(), 1);
    assert_eq!(c.notes.damaged_elements, 3);
}

#[test]
fn settings_that_keep_part_of_what_they_read_are_counted() {
    let rect = el(4, 11, &be(&[0, 0, 100, 100]));
    // A metric SCALING MODE without its factor, and a COLOR TABLE whose second color has one of
    // its three components.
    let c = read(&cgm(&[], &[el(2, 1, &be(&[1])), extent()], &[el(5, 34, &[1, 255, 0, 0, 0, 255]), solid(), rect.clone()]));
    assert_eq!(c.notes.damaged_elements, 2);
    assert_eq!(c.picture.width, 576.0);
    // A metric SCALING MODE whose factor is not positive.
    let c = read(&cgm(&[], &[el(2, 1, &[be(&[1]), (-1.0f32).to_be_bytes().to_vec()].concat()), extent()], &[solid(), rect.clone()]));
    assert_eq!(c.notes.damaged_elements, 1);
    assert_eq!(c.picture.width, 576.0);
    // A setting cut short after END PICTURE cannot change the picture and is not counted.
    let full = cgm(&[], &[extent()], &[solid(), rect]);
    let end = full.len() - 2;
    let c = read(&[&full[..end], &el(5, 3, &[0]), &full[end..]].concat());
    assert_eq!(c.notes.damaged_elements, 0);
    // Nor is a descriptor cut short there.
    let c = read(&[&full[..end], &el(1, 4, &[0]), &full[end..]].concat());
    assert_eq!(c.notes.damaged_elements, 0);
}

#[test]
fn an_end_picture_before_the_first_picture_is_ignored() {
    let full = cgm(&[], &[extent()], &[solid(), el(4, 11, &be(&[0, 0, 100, 100]))]);
    // After BEGIN METAFILE and METAFILE VERSION.
    let at = el(0, 1, &s("test")).len() + el(1, 1, &be(&[1])).len();
    let c = read(&[&full[..at], &el(0, 5, &[]), &full[at..]].concat());
    assert_eq!(c.picture.items.len(), 1);
    assert!(!c.picture.truncated);
}

#[test]
fn a_list_with_a_damaged_last_entry_keeps_the_entries_before_it() {
    // The last name claims five bytes that are not there.
    let fonts = el(1, 13, &[s("Alpha"), s("Beta"), vec![5]].concat());
    let text = |font: i16| [el(5, 10, &be(&[font])), el(4, 4, &[be(&[100, 100, 1]), s("x")].concat())];
    let c = read(&cgm(&[fonts], &[extent()], &text(2)));
    assert_eq!(c.notes.damaged_elements, 1);
    let [Item::Text(t)] = &c.picture.items[..] else { panic!("one text: {:?}", c.picture.items) };
    assert_eq!(t.font.family, "Beta");
    // A line type whose last dash length is cut short keeps its other dashes.
    // Line type -1, a repeat length of 10 (fixed point), dashes of 20 and 30, then one byte.
    let dashes = el(2, 17, &[be(&[-1, 10, 0, 20, 30]), vec![0]].concat());
    let stroke = [el(5, 2, &be(&[-1])), el(4, 1, &be(&[0, 0, 100, 0]))];
    let c = read(&cgm(&[], &[extent(), dashes.clone()], &stroke));
    assert_eq!(c.notes.damaged_elements, 1);
    let [Item::Path { line, .. }] = &c.picture.items[..] else { panic!("one line: {:?}", c.picture.items) };
    assert_eq!(line.dash.len(), 2, "{line:?}");
    // A redefinition cut short after one dash length keeps the earlier pattern.
    let cut = el(2, 17, &[be(&[-1, 10, 0, 40]), vec![0]].concat());
    let c = read(&cgm(&[], &[extent(), dashes, cut], &stroke));
    assert_eq!(c.notes.damaged_elements, 2);
    let [Item::Path { line: cut_line, .. }] = &c.picture.items[..] else { panic!("one line: {:?}", c.picture.items) };
    assert_eq!(cut_line.dash, line.dash);
    // So does one cut short after two zero lengths.
    let zeros = el(2, 17, &[be(&[-1, 10, 0, 0, 0]), vec![0]].concat());
    let c = read(&cgm(&[], &[extent(), el(2, 17, &be(&[-1, 10, 0, 20, 30])), zeros], &stroke));
    let [Item::Path { line: zero_line, .. }] = &c.picture.items[..] else { panic!("one line: {:?}", c.picture.items) };
    assert_eq!(zero_line.dash, line.dash);
}

#[test]
fn text_that_maps_to_no_area_is_left_out_and_counted() {
    let text = el(4, 4, &[be(&[100, 100, 1]), s("x")].concat());
    // Character orientation: up vector, then base vector.
    for (orientation, height) in [([0, 0, 1, 0], 70), ([1, 0, 1, 0], 70), ([3, 4, 3, 4], 70), ([3, 4, 21, 28], 70), ([0, 1, 1, 0], 0)] {
        let c = read(&cgm(&[], &[extent()], &[el(5, 15, &be(&[height])), el(5, 16, &be(&orientation)), text.clone()]));
        assert!(c.picture.items.is_empty(), "{orientation:?} {height}: {:?}", c.picture.items);
        assert_eq!(c.notes.damaged_elements, 1, "{orientation:?} {height}");
    }
    // Parallel vectors stay parallel at an expansion of 1.5 (fixed point 1 + 32768/65536).
    let c = read(&cgm(&[], &[extent()], &[el(5, 12, &be(&[1, -32768])), el(5, 16, &be(&[3, 4, 3, 4])), text.clone()]));
    assert!(c.picture.items.is_empty(), "{:?}", c.picture.items);
    assert_eq!(c.notes.damaged_elements, 1);
    // A character expansion factor of 0 (fixed point).
    let c = read(&cgm(&[], &[extent()], &[el(5, 12, &be(&[0, 0])), text]));
    assert!(c.picture.items.is_empty());
    assert_eq!(c.notes.damaged_elements, 1);
}

#[test]
fn only_the_first_picture_is_read_and_unread_primitives_are_counted() {
    let mut b = cgm(&[], &[extent()], &[solid(), el(4, 11, &be(&[0, 0, 100, 100])), el(4, 24, &be(&[0, 0]))]);
    b.truncate(b.len() - 2);
    b.extend(el(0, 3, &s("p2")));
    b.extend(el(0, 4, &[]));
    b.extend(el(4, 11, &be(&[0, 0, 500, 500])));
    b.extend(el(0, 5, &[]));
    b.extend(el(0, 2, &[]));
    let c = read(&b);
    assert_eq!(c.picture.items.len(), 1);
    assert_eq!(c.picture.skipped_records, 1);
    assert!(c.notes.more_pictures);
}

#[test]
fn cell_arrays_the_reader_cannot_draw_are_counted_as_dropped() {
    let wide = [el(1, 4, &be(&[32]))];
    let dropped = |nx: u32, ny: u32| read(&cgm(&wide, &[extent(), direct()], &[long_run(nx, ny)])).picture;
    // A side past 30,000 is never drawn, so the array is left out before it is decoded.
    let p = dropped(30_001, 1);
    assert!(p.items.is_empty() && p.dropped_images == 1 && !p.truncated, "{p:?}");
    let p = dropped(1, 30_001);
    assert!(p.items.is_empty() && p.dropped_images == 1, "{p:?}");
    // A representation mode that is neither run-length (0) nor packed (1) decodes to nothing.
    let corners = be(&[0, 0, 200, 100, 200, 0]);
    let packed = |mode: i16| el(4, 9, &[corners.clone(), be(&[1, 1, 8, mode]), vec![9, 9, 9, 0]].concat());
    let c = read(&cgm(&[], &[extent(), direct()], &[packed(1)]));
    assert_eq!((c.picture.items.len(), c.picture.dropped_images), (1, 0));
    for mode in [2, -1] {
        let c = read(&cgm(&[], &[extent(), direct()], &[packed(mode)]));
        assert_eq!((c.picture.items.len(), c.picture.dropped_images), (0, 1), "mode {mode}");
    }
}

#[test]
fn a_cell_array_at_another_precision_scales_to_the_color_value_extent() {
    // 16-bit colors whose white is 32768; a cell of 8-bit components of 64 is a quarter of the
    // range of its precision, half of the extent.
    let descriptor = [el(1, 7, &be(&[16])), el(1, 10, &[0, 0, 0, 0, 0, 0, 0x80, 0, 0x80, 0, 0x80, 0])];
    let cell = el(4, 9, &[be(&[0, 0, 200, 100, 200, 0, 1, 1, 8, 1]), vec![64, 64, 64, 0]].concat());
    let items = read(&cgm(&descriptor, &[extent(), direct()], &[cell])).picture.items;
    let [Item::Bitmap { rgba, .. }] = &items[..] else { panic!("one bitmap: {items:?}") };
    assert!((i32::from(rgba[0]) - 128).abs() <= 1, "{rgba:?}");
}

#[test]
fn cells_of_the_transparent_cell_color_are_clear() {
    let head = |local: i16| be(&[0, 0, 200, 100, 200, 0, 2, 1, local, 1]);
    let cells = |picture: &[Vec<u8>], body: &[Vec<u8>]| {
        let items = read(&cgm(&[], picture, body)).picture.items;
        let [Item::Bitmap { rgba, .. }] = &items[..] else { panic!("one bitmap: {items:?}") };
        rgba.clone()
    };
    // TRANSPARENT CELL COLOUR: an indicator, then a color.
    let clear = |on: i16, color: &[u8]| el(3, 20, &[be(&[on]), color.to_vec()].concat());
    let red_green = el(4, 9, &[head(8), vec![255, 0, 0, 0, 255, 0]].concat());
    let picture = [extent(), direct()];
    assert_eq!(cells(&picture, &[clear(1, &[255, 0, 0]), red_green.clone()]), [0, 0, 0, 0, 0, 255, 0, 255]);
    // The indicator turns it off again.
    assert_eq!(cells(&picture, &[clear(1, &[255, 0, 0]), clear(0, &[255, 0, 0]), red_green]), [255, 0, 0, 255, 0, 255, 0, 255]);
    // An indicator that is neither leaves the color as it was.
    let green_red = el(4, 9, &[head(8), vec![0, 255, 0, 255, 0, 0]].concat());
    assert_eq!(cells(&picture, &[clear(1, &[255, 0, 0]), clear(2, &[0, 255, 0]), green_red]), [0, 255, 0, 255, 0, 0, 0, 0]);
    // Cells of 1-bit components (red, then white) are compared as the colors they are.
    let narrow = el(4, 9, &[head(1), vec![0b1001_1100, 0]].concat());
    assert_eq!(cells(&picture, &[clear(1, &[255, 0, 0]), narrow]), [0, 0, 0, 0, 255, 255, 255, 255]);
    // At 16 bits, the color one step off is another color, though both are (128, 0, 0) in RGBA.
    let deep = |r: u16| [r.to_be_bytes().to_vec(), vec![0; 4]].concat();
    let steps = el(4, 9, &[head(16), deep(0x8000), deep(0x8001)].concat());
    let items = read(&cgm(&[el(1, 7, &be(&[16]))], &picture, &[clear(1, &deep(0x8000)), steps])).picture.items;
    let [Item::Bitmap { rgba, .. }] = &items[..] else { panic!("one bitmap: {items:?}") };
    assert_eq!(rgba[..], [0, 0, 0, 0, 128, 0, 0, 255]);
    // Indexed cells are compared by index: entry 9 is red too, and stays.
    let table = el(5, 34, &[9, 255, 0, 0]);
    let indexed = el(4, 9, &[head(8), vec![2, 9]].concat());
    assert_eq!(cells(&[extent()], &[table, clear(1, &[2]), indexed]), [0, 0, 0, 0, 255, 0, 0, 255]);
}

#[test]
fn text_set_in_a_way_the_reader_cannot_follow_is_noted() {
    let text = el(4, 4, &[be(&[100, 100, 1]), s("x")].concat());
    let alignment = |h: i16, v: i16| read(&cgm(&[], &[extent()], &[el(5, 18, &be(&[h, v, 0, 0, 0, 0])), text.clone()])).notes.text_alignment;
    assert!(alignment(4, 0) && alignment(0, 6) && alignment(4, 6));
    assert!(!alignment(0, 0) && !alignment(3, 3) && !alignment(2, 5));
    let marker = |kind: i16| read(&cgm(&[], &[extent()], &[el(5, 6, &be(&[kind])), el(4, 3, &be(&[100, 100]))])).notes.marker_types;
    assert!(marker(0) && marker(6) && marker(-3));
    assert!((1..=5).all(|kind| !marker(kind)));
}

/// The elements of the bundled attributes model are noted, wherever they set the picture's
/// attributes, and change nothing that is drawn.
#[test]
fn elements_of_the_bundled_attributes_model_are_noted_and_not_applied() {
    let line = [el(5, 2, &be(&[2])), el(4, 1, &be(&[0, 0, 100, 100]))];
    let with =
        |defaults: &[Vec<u8>], picture: &[Vec<u8>], body: &[Vec<u8>]| read(&cgm(defaults, &[&[extent()], picture].concat(), &[body, &line].concat()));
    let plain = with(&[], &[], &[]);
    assert!(!plain.notes.bundled_attributes, "{:?}", plain.notes);
    // The representations of the line, marker, text, fill and edge bundles, then their indexes and
    // ASPECT SOURCE FLAGS.
    for (class, id) in [(2, 11), (2, 12), (2, 13), (2, 14), (2, 15), (5, 1), (5, 5), (5, 9), (5, 21), (5, 26), (5, 35)] {
        let e = el(class, id, &be(&[1, 1]));
        let places = [with(&[el(1, 12, &e)], &[], &[]), with(&[], std::slice::from_ref(&e), &[]), with(&[], &[], std::slice::from_ref(&e))];
        for c in places {
            assert!(c.notes.bundled_attributes, "{class}, {id}: {:?}", c.notes);
            assert_eq!(c.picture, plain.picture, "{class}, {id}");
        }
    }
    // The elements next to them are no part of the model.
    for (class, id, data) in [(2, 16, be(&[1])), (5, 10, be(&[1])), (5, 22, be(&[1])), (5, 36, be(&[0, 1]))] {
        let c = with(&[], &[], &[el(class, id, &data)]);
        assert!(!c.notes.bundled_attributes, "{class}, {id}: {:?}", c.notes);
    }
}

#[test]
fn appended_text_after_a_change_of_path_alignment_or_orientation_is_noted() {
    let first = el(4, 4, &[be(&[100, 100, 0]), s("a")].concat());
    let more = el(4, 6, &[be(&[1]), s("b")].concat());
    let noted = |change: Option<Vec<u8>>| {
        let body = [vec![first.clone()], change.into_iter().collect(), vec![more.clone()]].concat();
        let c = read(&cgm(&[], &[extent()], &body));
        assert!(matches!(&c.picture.items[..], [Item::Text(t)] if t.text == "ab"));
        c.notes.append_attributes
    };
    assert!(!noted(None));
    assert!(noted(Some(el(5, 17, &be(&[1])))));
    assert!(noted(Some(el(5, 18, &be(&[3, 1, 0, 0, 0, 0])))));
    assert!(noted(Some(el(5, 16, &be(&[1, 0, 0, 1])))));
    assert!(noted(Some(el(5, 12, &be(&[2, 0])))));
}

#[test]
fn appended_text_without_text_before_it_adds_no_notes() {
    // Bytes that a Latin-1 string would note (an escape) and 16,385 characters.
    let long = vec![255u8, 0x40, 0x01, 0x00].into_iter().chain(std::iter::repeat_n(b'a', 16_385)).chain([0, 0]).collect::<Vec<u8>>();
    for string in [vec![1, 0x1B], long] {
        let c = read(&cgm(&[], &[extent()], &[el(4, 6, &[be(&[1]), string].concat())]));
        assert_eq!(c.notes.damaged_elements, 1);
        assert!(!c.notes.unsupported_char_set && !c.notes.text_cut);
    }
}

#[test]
fn a_color_table_past_the_last_index_does_not_wrap_to_entry_zero() {
    // Color indices are 32 bits wide. The table starts at the last index and has a second color.
    let wide = el(1, 8, &be(&[32]));
    let table = el(5, 34, &[0xFF, 0xFF, 0xFF, 0xFF, 255, 0, 0, 0, 255, 0]);
    let fill = |index: u8| [el(5, 22, &be(&[1])), el(5, 23, &[0, 0, 0, index]), el(4, 11, &be(&[0, 0, 10, 10]))];
    let body = [vec![table], fill(0).to_vec()].concat();
    let c = read(&cgm(std::slice::from_ref(&wide), &[extent()], &body));
    let [Item::Path { fill: Some(zero), .. }] = &c.picture.items[..] else { panic!("one fill: {:?}", c.picture.items) };
    assert_eq!(*zero, [255, 255, 255, 255], "entry 0 is the default white");
    assert_eq!(c.notes.damaged_elements, 1);
    // The color at the last index was kept.
    let last = el(5, 23, &[0xFF, 0xFF, 0xFF, 0xFF]);
    let body = [el(5, 34, &[0xFF, 0xFF, 0xFF, 0xFF, 255, 0, 0]), el(5, 22, &be(&[1])), last, el(4, 11, &be(&[0, 0, 10, 10]))];
    let c = read(&cgm(&[wide], &[extent()], &body));
    let [Item::Path { fill: Some(red), .. }] = &c.picture.items[..] else { panic!("one fill: {:?}", c.picture.items) };
    assert_eq!(*red, [255, 0, 0, 255]);
    assert_eq!(c.notes.damaged_elements, 0);
}

#[test]
fn clear_text_files_are_recognized_past_underscores_and_comments() {
    for text in ["BEG_MF 'a';", "beg_mf 'a';", "% a comment %\n  BEGMF 'a';", "%a%%b% BEGMF;"] {
        assert_eq!(parse_cgm(text.as_bytes(), 576.0), Err(CgmError::NotBinary), "{text}");
    }
    for text in ["%PDF-1.4", "% never closed BEGMF", "BEGIN 'a';", "%%%"] {
        assert_eq!(parse_cgm(text.as_bytes(), 576.0), Err(CgmError::NotCgm), "{text}");
    }
}

#[test]
fn a_closed_shape_in_a_figure_closes_the_line_before_it() {
    let edges = el(5, 30, &be(&[1]));
    let body = [solid(), edges, el(0, 8, &[]), el(4, 1, &be(&[0, 0, 100, 0])), el(4, 7, &be(&[200, 0, 300, 0, 300, 100])), el(0, 9, &[])];
    let items = read(&cgm(&[], &[extent()], &body)).picture.items;
    let [Item::Path { segs, fill: Some(_), .. }, Item::Path { segs: edges, stroke: Some(_), .. }] = &items[..] else {
        panic!("a figure and its outline: {items:?}")
    };
    // The run of the line ends in a close before the polygon's move. That closing line is no edge.
    assert_eq!(steps(segs), "M0,0 L100,0 Z M200,0 L300,0 L300,100 Z");
    assert_eq!(steps(edges), "M0,0 L100,0 M200,0 L300,0 L300,100 Z");
}

#[test]
fn a_defined_line_type_repeats_in_the_width_mode_it_was_defined_in() {
    // Line type -1 repeats every 10 line widths when it is defined. LINE WIDTH SPECIFICATION
    // MODE then becomes abstract and the line is 100 VDC units (57.6 pt) wide.
    let define = el(2, 17, &be(&[-1, 10, 0, 20, 30]));
    let body = [el(5, 2, &be(&[-1])), el(5, 3, &be(&[100])), el(4, 1, &be(&[0, 0, 500, 0]))];
    let c = read(&cgm(&[], &[extent(), define, el(2, 3, &be(&[0]))], &body));
    let [Item::Path { line, .. }] = &c.picture.items[..] else { panic!("one line: {:?}", c.picture.items) };
    let period: f32 = line.dash.iter().sum();
    assert!((period - 576.0).abs() < 1.0, "{line:?}");
}

#[test]
fn a_defined_line_type_repeats_by_its_length_in_millimetre_and_fractional_modes() {
    // Line type -1, defined while LINE WIDTH SPECIFICATION MODE is the given one, repeats every
    // 5 mm or every hundredth of the picture's longer side whatever the (nominal) line width is.
    let body = [el(5, 2, &be(&[-1])), el(4, 1, &be(&[0, 0, 500, 0]))];
    let side = 576.0f32;
    // The repeat length is a fixed-point real: 5.0, or 0.01 as 655/65536.
    for (mode, real, want) in [(3i16, [5i16, 0], 5.0 * 72.0 / 25.4), (2, [0, 655], 0.01 * side)] {
        let define = el(2, 17, &be(&[-1, real[0], real[1], 20, 30]));
        let c = read(&cgm(&[], &[extent(), el(2, 3, &be(&[mode])), define], &body));
        let [Item::Path { line, .. }] = &c.picture.items[..] else { panic!("one line: {:?}", c.picture.items) };
        assert_eq!(line.dash.len(), 2, "mode {mode}: {line:?}");
        let period: f32 = line.dash.iter().sum();
        assert!((period - want).abs() < 0.05, "mode {mode}: period {period}, want {want}");
    }
}

#[test]
fn a_defined_line_type_that_repeats_too_finely_draws_solid() {
    // A repeat length of 1/65536 line widths cuts a line into millions of dashes.
    let body = [el(5, 2, &be(&[-1])), el(4, 1, &be(&[0, 0, 500, 0]))];
    for (repeat, dashes) in [([0, 1], 0), ([10, 0], 2)] {
        let define = el(2, 17, &be(&[-1, repeat[0], repeat[1], 20, 30]));
        let c = read(&cgm(&[], &[extent(), define], &body));
        let [Item::Path { line, .. }] = &c.picture.items[..] else { panic!("one line: {:?}", c.picture.items) };
        assert_eq!(line.dash.len(), dashes, "{repeat:?}");
    }
}

#[test]
fn line_types_and_dash_lengths_past_their_limits_are_dropped() {
    // 257 line types in the picture descriptor: the 257th is not kept and draws solid.
    let kinds: Vec<i16> = (100..357).collect();
    let defines: Vec<Vec<u8>> = std::iter::once(extent()).chain(kinds.iter().map(|k| el(2, 17, &be(&[*k, 10, 0, 20, 30])))).collect();
    let dashes = |kind: i16| {
        let body = [el(5, 2, &be(&[kind])), el(4, 1, &be(&[0, 0, 500, 0]))];
        let c = read(&cgm(&[], &defines, &body));
        let [Item::Path { line, .. }] = &c.picture.items[..] else { panic!("one line: {:?}", c.picture.items) };
        line.dash.len()
    };
    assert_eq!((dashes(100), dashes(355), dashes(356)), (2, 2, 0));
    // A definition of 65 dash lengths keeps 64.
    let mut many = vec![-1i16, 10, 0];
    many.extend([1i16; 65]);
    let c = read(&cgm(&[], &[extent(), el(2, 17, &be(&many))], &[el(5, 2, &be(&[-1])), el(4, 1, &be(&[0, 0, 500, 0]))]));
    let [Item::Path { line, .. }] = &c.picture.items[..] else { panic!("one line: {:?}", c.picture.items) };
    assert_eq!(line.dash.len(), 64);
}

#[test]
fn a_file_of_more_than_2_pow_24_elements_stops_there() {
    // No-ops (two zero bytes each) before END PICTURE.
    let full = cgm(&[], &[extent()], &[solid(), el(4, 11, &be(&[0, 0, 100, 100]))]);
    let end = full.len() - 4;
    let bytes = [&full[..end], &vec![0u8; 2 << 24], &full[end..]].concat();
    let p = read(&bytes).picture;
    assert_eq!(p.items.len(), 1);
    assert!(p.truncated);
    assert_eq!(p.truncation_reason, Some(craft_metafile::TruncationReason::OpcodeLimitExceeded));
}

#[test]
fn random_bytes_after_a_valid_start_never_panic() {
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as u32
    };
    // BEGIN METAFILE, METAFILE VERSION, BEGIN PICTURE, VDC EXTENT and BEGIN PICTURE BODY, so that
    // the random elements after them are played.
    let head = [el(0, 1, &s("test")), el(1, 1, &be(&[1])), el(0, 3, &s("p1")), extent(), el(0, 4, &[])].concat();
    for i in 0..3000 {
        let len = (next() % 400) as usize;
        let tail: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        let bytes = if i % 3 == 0 { tail } else { [head.clone(), tail].concat() };
        let _ = parse_cgm(&bytes, 576.0);
        let _ = is_cgm(&bytes);
    }
}

#[test]
fn damaged_files_never_panic() {
    // One of every primitive and every attribute class the reader plays, so that each is cut and
    // damaged at every byte.
    let run = |color: [u8; 3]| [be(&[1]), color.to_vec()].concat();
    let corners = be(&[0, 0, 200, 100, 200, 0]);
    let sample = cgm(
        &[
            el(1, 13, &[s("Helvetica"), s("Times-Roman")].concat()),
            el(1, 14, &[be(&[4]), vec![2, 0x2F, 0x49]].concat()),
            el(1, 12, &el(1, 13, &s("Courier"))),
        ],
        &[extent(), direct(), el(2, 3, &be(&[0])), el(2, 17, &be(&[-1, 200, 1, 3])), el(2, 7, &[240, 240, 240])],
        &[
            solid(),
            el(5, 34, &[9, 0, 200, 0]),
            // Line, marker, edge and fill attributes.
            el(5, 2, &be(&[2])),
            el(5, 3, &be(&[4])),
            el(5, 4, &[0, 0, 255]),
            el(5, 6, &be(&[2])),
            el(5, 7, &be(&[10])),
            el(5, 8, &[255, 0, 0]),
            el(5, 22, &be(&[1])),
            el(5, 23, &[0, 255, 0]),
            el(5, 27, &be(&[-1])),
            el(5, 28, &be(&[2])),
            el(5, 29, &[255, 0, 255]),
            el(5, 30, &be(&[1])),
            el(5, 37, &be(&[2, 2])),
            el(5, 38, &be(&[4])),
            el(5, 44, &be(&[2])),
            el(5, 45, &be(&[2])),
            el(3, 19, &be(&[2, 0])),
            // Text attributes.
            el(5, 10, &be(&[2])),
            el(5, 12, &be(&[1, 0])),
            el(5, 13, &be(&[0, 0])),
            el(5, 14, &[255, 0, 0]),
            el(5, 15, &be(&[20])),
            el(5, 16, &be(&[0, 1, 1, 0])),
            el(5, 17, &be(&[0])),
            el(5, 18, &be(&[2, 2, 0, 0, 0, 0])),
            el(5, 19, &be(&[1])),
            // Lines, markers, shapes and arcs.
            el(4, 1, &be(&[0, 0, 100, 0, 100, 100])),
            el(4, 2, &be(&[0, 0, 100, 0, 0, 10, 100, 10])),
            el(4, 3, &be(&[100, 100, 900, 400])),
            el(4, 7, &be(&[0, 0, 100, 0, 50, 80])),
            el(4, 8, &be(&[0, 0, 1, 100, 0, 1, 100, 100, 1, 0, 100, 2, 200, 0, 1, 300, 0, 1, 300, 100, 3])),
            el(4, 11, &be(&[10, 10, 90, 60])),
            el(4, 12, &be(&[500, 250, 100])),
            el(4, 13, &be(&[900, 250, 800, 350, 700, 250])),
            el(4, 14, &be(&[900, 250, 800, 350, 700, 250, 0])),
            el(4, 15, &be(&[100, 50, 0, -1, 0, 1, 50])),
            el(4, 16, &be(&[100, 400, 1, 0, 0, 1, 50, 0])),
            el(4, 17, &be(&[200, 100, 300, 100, 200, 125])),
            el(4, 18, &be(&[300, 400, 350, 400, 300, 420, 1, 0, 0, 1])),
            el(4, 19, &be(&[300, 400, 350, 400, 300, 420, 1, 0, 0, 1, 1])),
            el(4, 20, &be(&[500, 250, 1, 0, 0, 1, 50])),
            el(4, 21, &be(&[500, 250, 1, 0, 0, 1, 50, 1])),
            el(4, 26, &be(&[1, 0, 0, 10, 0, 20, 10, 30, 10])),
            // A figure of lines and an arc.
            el(0, 8, &[]),
            el(4, 1, &be(&[0, 0, 100, 0])),
            el(4, 15, &be(&[100, 50, 0, -1, 0, 1, 50])),
            el(0, 9, &[]),
            // Text, restricted text and appended text, then a clip.
            el(4, 4, &[be(&[10, 10, 0]), s("abc")].concat()),
            el(4, 6, &[be(&[1]), s("def")].concat()),
            el(4, 5, &[be(&[100, 50, 20, 20, 1]), s("box")].concat()),
            el(3, 5, &be(&[0, 0, 500, 250])),
            el(3, 6, &be(&[1])),
            // A transparent cell color.
            el(3, 20, &[be(&[1]), vec![255, 0, 0]].concat()),
            // Cell arrays: packed, run-length and indexed.
            el(4, 9, &[corners.clone(), be(&[2, 2, 8, 1]), vec![1; 12]].concat()),
            el(4, 9, &[corners.clone(), be(&[2, 2, 8, 0]), run([255, 0, 0]), run([0, 255, 0]), run([0, 0, 255]), run([255, 255, 255])].concat()),
            el(5, 2, &be(&[1])),
        ],
    );
    for cut in 0..sample.len() {
        let _ = parse_cgm(&sample[..cut], 576.0);
    }
    for at in 0..sample.len() {
        for v in [0x00, 0x7F, 0x80, 0xFF] {
            let mut b = sample.clone();
            b[at] = v;
            let _ = parse_cgm(&b, 576.0);
        }
    }
}
