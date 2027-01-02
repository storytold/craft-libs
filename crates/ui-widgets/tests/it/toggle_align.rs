//! Where a toggle button wider than its content puts its label (`ToggleButton::align`): centred unless it asks for the
//! reading start, where the label stands in both directions while a trailing icon keeps the reading end.

use craft_behavior::IconId;
use craft_ui::buttons::ToggleButton;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::Stack;
use craft_ui::primitives::HAlign;
use craft_ui::runtime::env::Direction;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, vec2};
use std::cell::Cell;
use std::rc::Rc;

const SNAP: f32 = 1.0;

/// A full-width toggle named "Name" with a trailing check, its label at `align` when given: the button's rect and its
/// label's, in `direction`.
fn shown(align: Option<HAlign>, direction: Direction) -> (Rect, Rect) {
    let button = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&button);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill_width().show(ui, |ui, _| {
            let toggle = ToggleButton::new("Name", Bind::given(true)).trailing_icon(IconId::new("check")).sizing(Sizing::FillWidth);
            let toggle = match align {
                Some(align) => toggle.align(align),
                None => toggle,
            };
            seen.set(toggle.show(ui).edit.response.rect);
        });
    });
    fixture.direction(direction).room(vec2(320.0, 80.0)).settle();
    let label = fixture.texts().iter().find(|run| run.text == "Name").expect("the toggle paints its label").rect;
    (button.get(), label)
}

#[trial]
fn a_wide_toggles_label_is_centred_unless_it_asks_for_the_reading_start() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let (button, centred) = shown(None, direction);
        let (same, start) = shown(Some(HAlign::Start), direction);
        assert!(button.width() > 3.0 * centred.width(), "{direction:?}: the button is much wider than its label: {button:?} {centred:?}");
        assert!((button.size() - same.size()).length() <= SNAP, "{direction:?}: the alignment keeps the button's size: {button:?} {same:?}");
        assert!((start.size() - centred.size()).length() <= SNAP, "{direction:?}: and the label's: {centred:?} {start:?}");
        // The label and the check together are centred by default, so the label lies around the middle.
        assert!(centred.left() < button.center().x && centred.right() > button.left() + button.width() / 4.0, "{direction:?}: {centred:?}");
        // From the reading start: the gap between the button's start edge and the label.
        let lead = |label: Rect| if direction == Direction::Rtl { button.right() - label.right() } else { label.left() - button.left() };
        assert!(lead(start) >= 0.0, "{direction:?}: the label stays inside the button: {start:?} in {button:?}");
        assert!(
            lead(start) < lead(centred) - button.width() / 4.0,
            "{direction:?}: the label moves to the start: {} vs {}",
            lead(start),
            lead(centred)
        );
        assert!(lead(start) < start.height() * 2.0, "{direction:?}: it stands at the padding, not in the middle: {}", lead(start));
    }
}
