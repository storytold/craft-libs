//! `Segmented` in a room narrower than its line.

use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, Entry, Role, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;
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
        Segmented::new("Combine", Bind::bound(&mut value), &entries).show(ui);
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
    let last = segments.last().expect("the last segment").clone();
    assert!(last.rect.top() > segments[0].rect.top(), "the row wraps to a second line");
    fixture.click(&last).settle();
    assert_eq!(usize::from(picked.get()), MODES.len() - 1, "the wrapped last segment picks");
}
