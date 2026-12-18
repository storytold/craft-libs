//! `ColorSamplerMarks` with the host's displayed pixels: the marker is a dot on the sampled pixel inside a ring, with
//! ticks standing outside the ring and the number below-right, all one device pixel per mark pixel, and every mark
//! pixel is the displayed pixel under it with its channels flipped. The tests state those rules as relations on the
//! painted shapes — symmetry, nesting, the same device-pixel geometry at every zoom and interface scale, the colour
//! flip on synthetic colours — not as a recorded raster.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_color_ui::ui::{ColorSamplerMarks, ColorSamplerPass, ColorSamplerTool, ColorSamplers, SamplerCarry};
use craft_theme::Srgba;
use craft_ui::contract::Show as _;
use craft_ui::testing::{ToolFixture, trial};
use egui::{Color32, Pos2, Rect, Shape, Stroke, pos2, vec2};

/// The colour with these 8-bit channels.
fn rgb(r: u8, g: u8, b: u8) -> Srgba {
    Srgba { r: f32::from(r) / 255.0, g: f32::from(g) / 255.0, b: f32::from(b) / 255.0, a: 1.0 }
}

/// The document size the fixture's canvas carries.
const SIZE: [u32; 2] = [1200, 900];

/// A Color Sampler canvas showing the marks of `points`: the document's origin sits at the canvas' top left, one
/// document unit to `zoom` screen points; `displayed` is the colour shown at every screen point, or none; `carried`
/// is the point the tool carries.
fn marks_fixture(
    points: &[[f64; 2]],
    zoom: f64,
    pixels_per_point: f32,
    displayed: Option<Srgba>,
    carried: Option<SamplerCarry>,
) -> ToolFixture<ColorSamplerPass<'static>> {
    let mut samplers = ColorSamplers::new();
    for p in points {
        samplers.add(*p, SIZE).unwrap();
    }
    // The fixture owns the pass for the whole trial, so the parts it borrows live as long.
    let samplers: &'static ColorSamplers = Box::leak(Box::new(samplers));
    let tool: &'static mut ColorSamplerTool = Box::leak(Box::new(ColorSamplerTool::new()));
    let read: Option<&'static dyn Fn(Pos2) -> Srgba> = displayed.map(|color| &*Box::leak(Box::new(move |_| color) as Box<dyn Fn(Pos2) -> Srgba>));
    let mut fixture = ToolFixture::with_view(
        "Color Sampler",
        tool.pass(samplers, SIZE),
        move |rect| CanvasView::new(rect, Point::new(f64::from(rect.width()) / (2.0 * zoom), f64::from(rect.height()) / (2.0 * zoom)), zoom),
        move |ui, body| {
            let marks = ColorSamplerMarks::new("Color samplers", samplers);
            let marks = match carried {
                Some(carried) => marks.carried(carried),
                None => marks,
            };
            match read {
                Some(read) => marks.displayed(read).show_at(ui, body.rect),
                None => marks.show_at(ui, body.rect),
            };
        },
    );
    fixture.fixture().pixels_per_point(pixels_per_point);
    fixture.fixture().room(vec2(800.0, 600.0));
    fixture.fixture().settle();
    fixture
}

/// Where the fixture's view draws document point `doc` at `zoom`: the origin is at the canvas' top left, or where the
/// canvas centres a document that is smaller than it.
fn screen_at(canvas: Rect, doc: [f64; 2], zoom: f32) -> Pos2 {
    let spare = |room: f32, document: u32| ((room - document as f32 * zoom) / 2.0).max(0.0);
    pos2(canvas.min.x + spare(canvas.width(), SIZE[0]) + doc[0] as f32 * zoom, canvas.min.y + spare(canvas.height(), SIZE[1]) + doc[1] as f32 * zoom)
}

/// The painted squares one device pixel on a side and unstrokeled: the marker pixels, with their top-left and fill.
fn painted_pixels(shapes: &[Shape], pixels_per_point: f32) -> Vec<(Pos2, Color32)> {
    shapes
        .iter()
        .filter_map(|s| match s {
            Shape::Rect(r)
                if r.stroke == Stroke::NONE
                    && (r.rect.width() * pixels_per_point - 1.0).abs() < 1e-3
                    && (r.rect.height() * pixels_per_point - 1.0).abs() < 1e-3 =>
            {
                Some((r.rect.min, r.fill))
            }
            _ => None,
        })
        .collect()
}

/// The marker pixel offsets painted around `at`, in device pixels (rounded to whole pixels, within the marker's reach).
fn offsets_around(pixels: &[(Pos2, Color32)], at: Pos2, pixels_per_point: f32) -> Vec<[i32; 2]> {
    let mut out: Vec<[i32; 2]> = pixels
        .iter()
        .filter(|(min, _)| (min.x - at.x).abs() * pixels_per_point <= 8.0 && (min.y - at.y).abs() * pixels_per_point <= 8.0)
        .map(|(min, _)| [((min.x - at.x) * pixels_per_point).round() as i32, ((min.y - at.y) * pixels_per_point).round() as i32])
        .collect();
    out.sort();
    out
}

/// A painted number: its top-left, its digits, and the colours of its glyph mesh vertices.
struct Number<'a> {
    at: Pos2,
    text: &'a str,
    colors: Vec<Color32>,
}

fn painted_numbers(shapes: &[Shape]) -> Vec<Number<'_>> {
    shapes
        .iter()
        .filter_map(|s| match s {
            Shape::Text(t) => {
                let text = t.galley.text();
                (!text.is_empty() && text.chars().all(|c| c.is_ascii_digit())).then(|| Number {
                    at: t.pos,
                    text,
                    colors: t.galley.rows.iter().flat_map(|r| r.row.visuals.mesh.vertices.iter().map(|v| v.color)).collect(),
                })
            }
            _ => None,
        })
        .collect()
}

/// The number painted with its top-left within reach of `at`, if any.
fn number_at(numbers: &[Number<'_>], at: Pos2) -> Option<usize> {
    numbers.iter().position(|n| (n.at.x - at.x).abs() < 20.0 && (n.at.y - at.y).abs() < 20.0)
}

/// The rules the marker's pixels, as offsets in device pixels from the sampled pixel, keep: a dot on the sampled
/// pixel, a ring around it that is mirror-symmetric on both axes and the diagonal and leaves the centre clear, and
/// ticks on the axes that stand outside the ring.
fn assert_marker_rules(offsets: &[[i32; 2]], what: &str) {
    assert!(offsets.contains(&[0, 0]), "{what}: a dot on the sampled pixel");
    let mut unique = offsets.to_vec();
    unique.dedup();
    assert_eq!(unique.len(), offsets.len(), "{what}: no pixel is painted twice");
    for [x, y] in offsets {
        for mirrored in [[-x, *y], [*x, -y], [*y, *x]] {
            assert!(offsets.contains(&mirrored), "{what}: the pixel {:?} has its mirror {mirrored:?}", [x, y]);
        }
    }

    let ring_reach = offsets.iter().filter(|[x, y]| *x != 0 && *y != 0).map(|[x, y]| x.abs().max(y.abs())).max().expect("ring pixels off the axes");
    assert!(ring_reach >= 2, "{what}: a ring with room for the dot inside");
    assert!(
        offsets.iter().filter(|o| **o != [0, 0]).all(|[x, y]| x.abs().max(y.abs()) >= ring_reach / 2),
        "{what}: nothing but the dot inside the ring's hollow"
    );
    assert!(offsets.contains(&[ring_reach, 0]) && offsets.contains(&[0, -ring_reach]), "{what}: the ring reaches the axes at its reach");

    let ticks: Vec<i32> = offsets.iter().filter(|[x, y]| *y == 0 && x.abs() > ring_reach).map(|[x, _]| x.abs()).collect();
    assert!(!ticks.is_empty(), "{what}: ticks outside the ring");
    let column: Vec<i32> = offsets.iter().filter(|[x, y]| *x == 0 && y.abs() > ring_reach).map(|[_, y]| y.abs()).collect();
    assert_eq!(column.len(), ticks.len(), "{what}: the same ticks on the column as on the row");
}

/// Where the number's top-left lies from the sampled pixel, in device pixels, rounded.
fn number_offset(numbers: &[Number<'_>], at: Pos2, pixels_per_point: f32) -> [i32; 2] {
    let found = number_at(numbers, at + vec2(8.0, 5.0) / pixels_per_point).expect("a number near the point");
    [((numbers[found].at.x - at.x) * pixels_per_point).round() as i32, ((numbers[found].at.y - at.y) * pixels_per_point).round() as i32]
}

/// The marker's contract, written down independently of the library's code: the ring is the eight-fold mirror of
/// these (far, near) offsets from the sampled pixel, a nine-pixel-wide outline with its corners left out; the ticks
/// run along the axes over `TICKS` on each side; the number's top-left lies at `NUMBER`. All in device pixels.
const RING: [(i32, i32); 3] = [(4, 0), (4, 1), (3, 2)];
const TICKS: std::ops::RangeInclusive<i32> = 5..=7;
const NUMBER: [i32; 2] = [8, 5];

/// The marker's pixel offsets by the contract, sorted: the dot, the ring and the ticks.
fn contract_offsets() -> Vec<[i32; 2]> {
    let mut out = vec![[0, 0]];
    for (far, near) in RING {
        for (a, b) in [(far, near), (near, far)] {
            for (sa, sb) in [(1, 1), (1, -1), (-1, 1), (-1, -1)] {
                out.push([a * sa, b * sb]);
            }
        }
    }
    for arm in TICKS {
        out.extend([[arm, 0], [-arm, 0], [0, arm], [0, -arm]]);
    }
    out.sort();
    out.dedup();
    out
}

#[trial]
fn the_marker_is_a_dot_in_a_ring_with_ticks_outside_it_and_the_number_below_right() {
    let docs = [[300.0, 150.0], [390.0, 240.0]];
    let mut fixture = marks_fixture(&docs, 1.0, 1.0, Some(rgb(200, 200, 200)), None);
    let canvas = fixture.canvas().rect;
    let shapes = fixture.fixture().frame_shapes();
    let pixels = painted_pixels(&shapes, 1.0);
    let numbers = painted_numbers(&shapes);
    assert_eq!(numbers.len(), 2, "one number per point, no drop shadow run");

    let mut first = None;
    for (index, doc) in docs.into_iter().enumerate() {
        let at = screen_at(canvas, doc, 1.0);
        let offsets = offsets_around(&pixels, at, 1.0);
        assert_marker_rules(&offsets, &format!("the point {index}"));
        // The geometry is a rule in the centre: every point gets the contract's offsets.
        assert_eq!(offsets, contract_offsets(), "the marker of the point {index}");
        first.get_or_insert(offsets);

        assert_eq!(number_offset(&numbers, at, 1.0), NUMBER, "the number's top-left is right of and below the sampled pixel");
        assert_eq!(numbers[number_at(&numbers, at + vec2(8.0, 5.0)).expect("its number")].text, (index + 1).to_string());
    }
    assert_eq!(pixels.len(), 2 * first.expect("a marker").len(), "no marker pixel outside the two markers");
    assert!(!shapes.iter().any(|s| matches!(s, Shape::Circle(_))), "no circle reticle stroke remains");
}

#[trial]
fn the_marker_keeps_its_device_pixel_size_and_centre_at_a_hidpi_interface_scale() {
    let (offsets, number) = (contract_offsets(), NUMBER);
    // One document pixel per device pixel at two device pixels per point: the view shows 0.5 points per unit.
    let ppp = 2.0_f32;
    let docs = [[300.0, 150.0], [391.0, 241.0]];
    let mut fixture = marks_fixture(&docs, 0.5, ppp, Some(rgb(200, 200, 200)), None);
    let canvas = fixture.canvas().rect;
    let shapes = fixture.fixture().frame_shapes();
    let pixels = painted_pixels(&shapes, ppp);
    let numbers = painted_numbers(&shapes);
    assert_eq!(numbers.len(), 2);

    for doc in docs {
        let at = screen_at(canvas, doc, 0.5);
        assert_eq!(offsets_around(&pixels, at, ppp), offsets, "the marker spans the contract's device pixels, at {doc:?}");
        assert_eq!(number_offset(&numbers, at, ppp), number, "the number keeps its device-pixel offset, at {doc:?}");

        // The dot is the sampled device pixel itself: one device pixel wide, with its corner on that pixel's.
        let dot = pixels.iter().find(|(min, _)| ((min.x - at.x) * ppp).abs() < 0.01 && ((min.y - at.y) * ppp).abs() < 0.01);
        assert!(dot.is_some(), "the dot sits on the sampled device pixel at {doc:?}");
    }
    assert_eq!(pixels.len(), 2 * offsets.len(), "no marker pixel outside the two markers");
}

#[trial]
fn every_marker_pixel_is_the_displayed_pixel_under_it_flipped() {
    // Synthetic colours with channels in both halves of the range.
    for (r, g, b) in [(10_u8, 200_u8, 99_u8), (130, 5, 250), (127, 128, 0)] {
        let displayed = rgb(r, g, b);
        let flip = |c: u8| if c < 128 { c + 128 } else { c - 128 };
        let expected = Color32::from_rgb(flip(r), flip(g), flip(b));
        let mut fixture = marks_fixture(&[[300.0, 150.0]], 1.0, 1.0, Some(displayed), None);
        fixture.canvas();
        let shapes = fixture.fixture().frame_shapes();

        let pixels = painted_pixels(&shapes, 1.0);
        assert!(!pixels.is_empty(), "marker pixels for the displayed {displayed:?}");
        assert!(pixels.iter().all(|(_, fill)| *fill == expected), "every marker pixel is the displayed pixel under it with each channel flipped");

        let numbers = painted_numbers(&shapes);
        assert_eq!(numbers.len(), 1);
        assert!(numbers[0].colors.iter().all(|c| *c == expected), "the number is flipped too, with no halo-coloured shadow run");
    }
}

#[trial]
fn the_marker_and_the_number_keep_their_screen_geometry_at_66_7_percent_zoom() {
    let (offsets, number) = (contract_offsets(), NUMBER);
    let docs = [[300.0, 150.0], [600.0, 240.0]];
    let mut fixture = marks_fixture(&docs, 2.0 / 3.0, 1.0, Some(rgb(200, 200, 200)), None);
    let canvas = fixture.canvas().rect;
    let shapes = fixture.fixture().frame_shapes();
    let pixels = painted_pixels(&shapes, 1.0);
    let numbers = painted_numbers(&shapes);
    assert_eq!(numbers.len(), 2);

    for doc in docs {
        let at = screen_at(canvas, doc, 2.0 / 3.0);
        assert_eq!(offsets_around(&pixels, at, 1.0), offsets, "the same screen geometry as at 100 %, at {doc:?}");
        assert_eq!(number_offset(&numbers, at, 1.0), number, "the number keeps its place, at {doc:?}");
    }
    assert_eq!(pixels.len(), 2 * offsets.len());
}

#[trial]
fn a_carried_point_draws_the_same_marker() {
    let offsets = contract_offsets();
    let carried = SamplerCarry { index: None, at: [450.0, 240.0] };
    let mut fixture = marks_fixture(&[[300.0, 150.0]], 1.0, 1.0, Some(rgb(200, 200, 200)), Some(carried));
    let canvas = fixture.canvas().rect;
    let shapes = fixture.fixture().frame_shapes();
    let pixels = painted_pixels(&shapes, 1.0);

    for doc in [[300.0, 150.0], [450.0, 240.0]] {
        let at = screen_at(canvas, doc, 1.0);
        assert_eq!(offsets_around(&pixels, at, 1.0), offsets, "the carried point draws at the pointer in the same look");
    }
    assert_eq!(pixels.len(), 2 * offsets.len());
    let numbers = painted_numbers(&shapes);
    assert_eq!(numbers.len(), 2, "and under the next number");
    assert!(numbers.iter().any(|n| n.text == "2"), "the new point is number 2");
}

#[trial]
fn marks_without_displayed_pixels_keep_the_theme_reticle() {
    // A host that hands in no pixels (all hosts today): the double-stroked reticle and the shadowed number.
    let mut fixture = marks_fixture(&[[300.0, 150.0]], 1.0, 1.0, None, None);
    fixture.canvas();
    let shapes = fixture.fixture().frame_shapes();

    assert_eq!(painted_pixels(&shapes, 1.0).len(), 0, "no pixel-drawn marker without the host's pixels");
    assert!(shapes.iter().any(|s| matches!(s, Shape::Circle(_))), "the stroked reticle stays");
    let numbers = painted_numbers(&shapes);
    assert_eq!(numbers.len(), 2, "today's number: its halo run under the ink run");
    assert!(numbers.iter().all(|n| n.text == "1"));
}
