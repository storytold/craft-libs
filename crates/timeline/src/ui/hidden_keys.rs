//! The mark of the keys a clip's trim hides: a black box in the clip's top corner at that end, as high as the name
//! band, with a white diamond, their number, and at the outer edge a chevron that points to where they are.

use craft_ui::primitives::{Draw, PaintShape, Span, TextRun};
use craft_ui::style::{StyleColor, TypeRole};
use egui::{CornerRadius, Pos2, Rect, Vec2, pos2, vec2};

/// The box that holds a digit, and the wider one that holds "+9". The mark is black and white in every theme and its
/// sizes are its own: it is a sign on the clip's fill, not a control.
const WIDTH: f32 = 42.0;
const WIDTH_MANY: f32 = 50.0;
/// The black strip of a clip too narrow for the box.
const STRIP: f32 = 6.0;
/// The diamond's side from tip to tip.
const DIAMOND: f32 = 8.4;
/// Between the diamond and the number.
const GAP: f32 = 3.5;
/// The chevron's size, how far in from the clip's side it stands, and its strokes' width along the x axis (1.6 across
/// the stroke at this slope).
const CHEVRON: Vec2 = vec2(3.6, 8.0);
const CHEVRON_INSET: f32 = 4.0;
const CHEVRON_STROKE: f32 = 1.75;

/// One end's box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Mark {
    pub(super) width: f32,
    /// How many keys are hidden past this end.
    count: u32,
    /// The box has room for more than the black.
    pub(super) numbered: bool,
}

/// Where the parts of a box stand.
struct Content {
    /// The chevron's two strokes, each a convex quad.
    chevron: [Vec<Pos2>; 2],
    /// The diamond's centre.
    diamond: Pos2,
    /// The number's left top.
    number: Pos2,
}

/// How `count` hidden keys are written: the number up to nine, "+9" above.
fn label(count: u32) -> String {
    if count > 9 { String::from("+9") } else { count.to_string() }
}

/// The boxes at the start and the end of a clip `width` wide in a row `height` high, whose boxes are `band` high, with
/// `hidden` keys past each end: none where nothing is hidden or the row is too low, black strips where the full boxes
/// do not fit side by side in the clip or `allowed` refuses them, none where the strips do not do either.
pub(super) fn marks(width: f32, height: f32, band: f32, hidden: [u32; 2], allowed: impl Fn([Option<Mark>; 2]) -> bool) -> [Option<Mark>; 2] {
    if height < band {
        return [None, None];
    }
    let of = |numbered: bool| {
        hidden.map(|count| {
            let full = if count > 9 { WIDTH_MANY } else { WIDTH };
            (count > 0).then_some(Mark { width: if numbered { full } else { STRIP }, count, numbered })
        })
    };
    let fits = |marks: &[Option<Mark>; 2]| marks.iter().flatten().map(|mark| mark.width).sum::<f32>() <= width;
    [of(true), of(false)].into_iter().find(|marks| fits(marks) && allowed(*marks)).unwrap_or([None, None])
}

/// `band` without what the boxes of `clip` take from its two ends.
pub(super) fn clear(band: Rect, clip: Rect, marks: [Option<Mark>; 2]) -> Rect {
    let [start, end] = marks;
    let left = start.map_or(band.min.x, |mark| band.min.x.max(clip.left() + mark.width));
    let right = end.map_or(band.max.x, |mark| band.max.x.min(clip.right() - mark.width));
    band.with_min_x(left).with_max_x(right.max(left))
}

/// The box of `mark` in the top corner of `clip`: at its end when `at_end`, else at its start.
fn boxed(clip: Rect, at_end: bool, mark: Mark, band: f32) -> Rect {
    let left = if at_end { clip.right() - mark.width } else { clip.left() };
    Rect::from_min_size(pos2(left, clip.top()), vec2(mark.width, band))
}

/// The chevron at the outer side of `boxed`, the diamond and the number (laid out `text` large) centred together in
/// the rest, the diamond first at either end.
fn content(boxed: Rect, at_end: bool, text: Vec2) -> Content {
    let y = boxed.center().y;
    // `x` counts from the box's outer side inwards.
    let side = |x: f32| if at_end { boxed.right() - x } else { boxed.left() + x };
    let (top, bottom) = (y - CHEVRON.y / 2.0, y + CHEVRON.y / 2.0);
    let (tip, tail) = (CHEVRON_INSET, CHEVRON_INSET + CHEVRON.x);
    let inner_tip = pos2(side(tip + CHEVRON_STROKE), y);
    let outer_tip = pos2(side(tip), y);
    let stroke = |edge: f32| vec![pos2(side(tail), edge), pos2(side(tail - CHEVRON_STROKE), edge), outer_tip, inner_tip];
    let taken = if at_end { (boxed.left(), boxed.right() - tail) } else { (boxed.left() + tail, boxed.right()) };
    let group = DIAMOND + GAP + text.x;
    let start = (taken.0 + taken.1 - group) / 2.0;
    Content { chevron: [stroke(top), stroke(bottom)], diamond: pos2(start + DIAMOND / 2.0, y), number: pos2(start + DIAMOND + GAP, y - text.y / 2.0) }
}

/// The diamond about `centre`, the shape of a key on the line.
fn diamond(centre: Pos2) -> Vec<Pos2> {
    let r = DIAMOND / 2.0;
    vec![pos2(centre.x, centre.y - r), pos2(centre.x + r, centre.y), pos2(centre.x, centre.y + r), pos2(centre.x - r, centre.y)]
}

/// Paints the boxes of `marks` in the corners of `clip`, `band` high, in `colors`: the box's and its parts'.
pub(super) fn paint(draw: &Draw<'_>, clip: Rect, marks: [Option<Mark>; 2], band: f32, colors: (StyleColor, StyleColor)) {
    for (mark, at_end) in marks.into_iter().zip([false, true]) {
        if let Some(mark) = mark {
            paint_box(draw, clip, at_end, mark, band, colors);
        }
    }
}

/// Paints the box of `mark` in one corner of `clip`: black, with its parts in white.
fn paint_box(draw: &Draw<'_>, clip: Rect, at_end: bool, mark: Mark, band: f32, (black, white): (StyleColor, StyleColor)) {
    let boxed = boxed(clip, at_end, mark, band);
    draw.fill(&PaintShape::Rect(boxed, CornerRadius::ZERO), black);
    if !mark.numbered {
        return;
    }
    let mut number = Span::new(label(mark.count));
    number.strong = true;
    let layout = draw.layout(&TextRun::spans(vec![number]).role(TypeRole::Caption).color(white), mark.width);
    let parts = content(boxed, at_end, layout.size());
    for stroke in parts.chevron {
        draw.fill(&PaintShape::Polygon(stroke), white);
    }
    draw.fill(&PaintShape::Polygon(diamond(parts.diamond)), white);
    draw.galley(parts.number, &layout);
}

#[cfg(test)]
#[craft_ui::testing::trial]
fn hidden_key_counts_read_as_a_digit_and_above_nine_as_plus_nine() {
    assert_eq!([label(1), label(9)], ["1", "9"]);
    assert_eq!([label(10), label(4_000_000_000)], ["+9", "+9"]);
}

#[cfg(test)]
#[craft_ui::testing::trial]
fn each_end_marks_its_own_side_and_shrinks_then_leaves_with_the_room() {
    let marks = |width: f32, height: f32, hidden| marks(width, height, 17.0, hidden, |_| true);
    let [start, end] = marks(300.0, 65.0, [0, 2]);
    assert!(start.is_none(), "nothing is hidden before the start");
    let end = end.expect("two keys are hidden past the end");
    assert!(end.numbered);
    let many = marks(300.0, 65.0, [12, 0])[0].expect("a box at the start");
    assert!(many.width > end.width, "\"+9\" takes a wider box");
    assert_eq!(marks(300.0, 65.0, [0, 0]), [None, None]);
    // Narrower than the box: a black strip, then nothing.
    let strip = marks(end.width - 1.0, 65.0, [0, 2])[1].expect("a strip");
    assert!(!strip.numbered && strip.width < end.width);
    assert_eq!(marks(strip.width - 1.0, 65.0, [0, 2]), [None, None]);
    // Two boxes share the clip's width and never run into each other.
    for width in 0..120 {
        let taken: f32 = marks(width as f32, 65.0, [1, 30]).iter().flatten().map(|mark| mark.width).sum();
        assert!(taken <= width as f32, "{width}: the boxes take {taken}");
    }
    assert_eq!(marks(300.0, 16.0, [1, 1]), [None, None], "a row lower than the box takes none");
}

#[cfg(test)]
#[craft_ui::testing::trial]
fn the_chevron_points_out_and_the_diamond_and_number_follow_in_order() {
    let clip = Rect::from_min_size(pos2(100.0, 40.0), vec2(300.0, 65.0));
    // a digit and "+9" in the caption role
    for (count, text) in [(2, vec2(7.0, 14.0)), (12, vec2(15.0, 14.0))] {
        for at_end in [false, true] {
            let mark = marks(clip.width(), clip.height(), 17.0, [count, count], |_| true)[usize::from(at_end)].expect("a box");
            let boxed = boxed(clip, at_end, mark, 17.0);
            assert!(clip.contains_rect(boxed), "inside its clip");
            assert_eq!(if at_end { boxed.right_top() } else { boxed.left_top() }, if at_end { clip.right_top() } else { clip.left_top() });
            let parts = content(boxed, at_end, text);
            let chevron = Rect::from_points(&parts.chevron.concat());
            let tips = Rect::from_points(&diamond(parts.diamond));
            let number = Rect::from_min_size(parts.number, text);
            assert!([chevron, tips, number].iter().all(|part| boxed.contains_rect(*part)), "count {count}, at_end {at_end}");
            assert!(tips.right() < number.left(), "the diamond stands before the number");
            assert!(if at_end { chevron.left() > number.right() } else { chevron.right() < tips.left() }, "the chevron is outermost");
            // The two strokes meet in a point on the outer side.
            let tip = parts.chevron[0][2];
            assert_eq!(tip, parts.chevron[1][2]);
            assert!(parts.chevron[0].iter().all(|p| if at_end { p.x <= tip.x } else { p.x >= tip.x }), "it points outwards");
        }
    }
}

#[cfg(test)]
#[craft_ui::testing::trial]
fn a_name_band_the_boxes_fill_is_empty_and_no_narrower() {
    // a low row's band stands a hairline inside the clip the boxes are measured from
    let clip = Rect::from_min_size(pos2(0.0, 0.0), vec2(WIDTH, 24.0));
    let one = marks(WIDTH, 24.0, 17.0, [1, 0], |_| true);
    assert!(clear(clip.shrink(1.0), clip, one).width() >= 0.0);
}

#[cfg(test)]
#[craft_ui::testing::trial]
fn the_clear_part_of_a_name_band_ends_where_the_boxes_begin() {
    let band = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 17.0));
    assert_eq!(clear(band, band, [None, None]), band);
    let both = marks(200.0, 65.0, 17.0, [1, 2], |_| true);
    let free = clear(band, band, both);
    assert!(!free.intersects(boxed(band, false, both[0].unwrap_or_else(|| panic!("a box")), 17.0).shrink(0.1)));
    assert!(!free.intersects(boxed(band, true, both[1].unwrap_or_else(|| panic!("a box")), 17.0).shrink(0.1)));
}
