//! `Segmented`'s layout: `SegmentedLayout::Row` keeps its segments on one row; `SegmentedLayout::Wrap` flows them onto
//! further lines, a control high and `space.gap.item` apart, inside the room it is offered.

use craft_ui::choice::{Segmented, SegmentedLayout};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Id, Rect, Vec2};

const NAMES: [&str; 5] = ["New", "Add", "Subtract", "Intersect", "Exclude"];

/// The room the trial offers: narrower than the five segments on one row.
const ROOM: f32 = 200.0;

/// The rects of the `Segmented` and of its segments in entry order, laid out by `layout` in a room `ROOM` wide, and
/// the item gap of the theme.
fn shown(layout: SegmentedLayout) -> (Rect, Vec<Rect>, f32) {
    let id = Id::unique("segmented layout");
    let mut fixture = Fixture::new(move |ui| {
        let entries: Vec<Entry<u8>> = (0..).zip(NAMES).map(|(at, name)| Entry::new(at, name)).collect();
        let _ = Segmented::new("Combine", Bind::given(0_u8), &entries).layout(layout).id(id).show(ui);
    });
    fixture.room(Vec2::new(ROOM, 300.0)).settle();
    let row = fixture.node_of(id).expect("the segmented row's node").rect;
    let segments = NAMES.iter().map(|name| fixture.by_label(name).expect("a segment's node").rect).collect();
    let gap = craft_ui::style::StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.space.gap.item);
    (row, segments, gap)
}

#[trial]
fn a_segmented_row_wraps_inside_its_room() {
    let (row, segments, _) = shown(SegmentedLayout::Row);
    let dump = format!("{row:?}: {segments:?}");
    assert!(segments.iter().all(|segment| (segment.top() - segments[0].top()).abs() < 0.5), "Row stays one row: {dump}");
    assert!(segments.iter().map(Rect::width).sum::<f32>() > ROOM, "premise: one row is wider than the room: {dump}");

    let (row, segments, gap) = shown(SegmentedLayout::Wrap);
    let dump = format!("{row:?}: {segments:?}");
    assert!(segments.iter().all(|segment| row.expand(0.5).contains_rect(*segment)), "every segment lies inside the row: {dump}");
    assert!(row.right() <= ROOM + 0.5, "the wrapped row stays inside its room: {dump}");
    for (at, a) in segments.iter().enumerate() {
        for b in &segments[at + 1..] {
            assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "no two segments overlap: {a:?}, {b:?} in {dump}");
        }
    }
    // The lines in reading order: entry order never steps back to an earlier line.
    let mut lines: Vec<Rect> = Vec::new();
    for segment in &segments {
        match lines.last_mut() {
            Some(line) if (segment.top() - line.top()).abs() < 0.5 => *line = line.union(*segment),
            Some(line) => {
                assert!(segment.top() > line.bottom(), "a later line lies below the one before: {dump}");
                lines.push(*segment);
            }
            None => lines.push(*segment),
        }
    }
    assert!(lines.len() > 1, "a room narrower than one row wraps the segments: {dump}");
    for pair in lines.windows(2) {
        let between = pair[1].top() - pair[0].bottom();
        assert!((between - gap).abs() < 0.5, "lines stand the item gap apart ({between} against {gap}): {dump}");
        assert!((pair[1].height() - pair[0].height()).abs() < 0.5, "every line is the control height: {dump}");
    }
    let last = lines.last().map_or(row.bottom(), Rect::bottom);
    assert!((row.bottom() - last).abs() < 0.5, "the measured height ends at the last line, as the parts lay it out: {dump}");
}

use craft_ui::contract::Role;
use std::cell::Cell;
use std::rc::Rc;

const MODES: [&str; 5] = ["New selection", "Add to selection", "Subtract", "Intersect", "Exclude overlap"];

/// In a room narrower than its segments' line, a segmented row wraps: every segment lies whole inside the room and
/// the row, none overlaps another, and the last one still picks.
#[trial]
fn a_segmented_row_in_a_narrow_room_wraps_without_cutting_a_segment() {
    let picked = Rc::new(Cell::new(0_u8));
    let held = Rc::clone(&picked);
    let mut fixture = Fixture::new(move |ui| {
        let entries: Vec<Entry<u8>> = (0..).zip(MODES).map(|(at, mode)| Entry::new(at, mode)).collect();
        let mut value = held.get();
        Segmented::new("Combine", Bind::bound(&mut value), &entries).layout(SegmentedLayout::Wrap).show(ui);
        held.set(value);
    });
    let room = 200.0;
    fixture.room(Vec2::new(room, 300.0));
    fixture.settle();
    let row = fixture.by_role(Role::RADIO_GROUP).into_iter().next().expect("the segmented row").rect;
    let segments: Vec<_> = MODES.iter().map(|mode| fixture.by_label(mode).expect("a segment's node")).collect();
    for segment in &segments {
        assert!(segment.rect.right() <= room + 0.5, "a segment lies inside the room: {:?} in {room}", segment.rect);
        assert!(row.expand(0.5).contains_rect(segment.rect), "a segment lies inside its row: {:?} in {row:?}", segment.rect);
    }
    for (at, one) in segments.iter().enumerate() {
        for other in &segments[at + 1..] {
            assert!(!one.rect.shrink(0.5).intersects(other.rect.shrink(0.5)), "segments do not overlap: {:?} and {:?}", one.rect, other.rect);
        }
    }
    let last = *segments.last().expect("the last segment");
    assert!(last.rect.top() > segments[0].rect.top(), "the row wraps to a second line");
    fixture.click(&last).settle();
    assert_eq!(usize::from(picked.get()), MODES.len() - 1, "the wrapped last segment picks");
}

/// Each segment exposes its own help through pointer hover and the accessibility tree.
#[trial]
fn text_segments_show_and_announce_their_own_descriptions() {
    const FIRST: &str = "Apply to the first region";
    const SECOND: &str = "Apply to the second region";
    let mut fixture = Fixture::new(|ui| {
        let entries = [Entry::new(0_u8, "First").description(FIRST), Entry::new(1, "Second").description(SECOND), Entry::new(2, "Third")];
        let mut value = 0;
        Segmented::new("Region", Bind::bound(&mut value), &entries).show(ui);
    });
    fixture.settle();
    for (label, expected) in [("First", Some(FIRST)), ("Second", Some(SECOND)), ("Third", None)] {
        let target = fixture.by_label(label).expect("the segment keeps its label");
        assert_eq!(fixture.tree().description_of(target.node), expected);
        fixture.frame(vec![pointer::moved(target.rect.center())]);
        fixture.advance(DELAY).settle();
        for text in [FIRST, SECOND] {
            assert_eq!(fixture.texts().iter().any(|run| run.text == text), expected == Some(text), "hovering {label}");
        }
    }
}

/// Whether any shape in `shapes` draws a visible outline inside `within`.
fn outlined(shapes: &[egui::Shape], within: Rect) -> bool {
    shapes.iter().any(|shape| match shape {
        egui::Shape::Vec(nested) => outlined(nested, within),
        egui::Shape::Rect(rect) => within.contains_rect(rect.rect) && rect.stroke.width > 0.0 && rect.stroke.color.a() > 0,
        egui::Shape::Path(path) => {
            within.contains_rect(path.visual_bounding_rect())
                && path.stroke.width > 0.0
                && matches!(path.stroke.color, egui::epaint::ColorMode::Solid(color) if color.a() > 0)
        }
        _ => false,
    })
}

/// A segment that is not chosen still draws an edge, so it reads as an option to press and not as a label beside one.
#[trial]
fn an_unchosen_segment_draws_an_edge() {
    let id = Id::unique("segment edges");
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0_u8, "Left"), Entry::new(1_u8, "Right")];
        let _ = Segmented::new("Side", Bind::given(0_u8), &entries).id(id).show(ui);
    });
    fixture.room(Vec2::new(300.0, 100.0)).settle();
    let chosen = fixture.by_label("Left").expect("the chosen segment").rect.expand(1.0);
    let other = fixture.by_label("Right").expect("the other segment").rect.expand(1.0);
    let shapes = fixture.frame_shapes();
    assert!(outlined(&shapes, chosen), "premise: the chosen segment draws its edge");
    assert!(outlined(&shapes, other), "the unchosen segment draws an edge too");
}
