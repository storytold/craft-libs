//! A screen reader's Scroll Into View shows its node and leaves keyboard focus where it was; a Focus request moves it.

use craft_behavior::{DisplayOrder, ItemSource, Selection};
use craft_ui::buttons::Button;
use craft_ui::contract::{
    Bind, FieldLayout, Props as _, Role, STRIP_BACK, STRIP_FORWARD, Scroll, Show as _, ShowCollection as _, ShowContainer as _, SideLabel,
};
use craft_ui::form::SliderField;
use craft_ui::layout_components::Stack;
use craft_ui::list::{List, ListRow};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::layout::Block;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Id, Key, Modifiers, Rect, Vec2};
use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;

#[trial]
fn scroll_into_view_moves_no_focus() {
    let mut fixture = Fixture::new(|ui| {
        Button::new("First").show(ui);
        Button::new("Second").show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let focused = fixture.focused_stop();
    assert!(focused.is_some(), "Tab focuses the first button");
    let second = fixture.by_label("Second").expect("the second button");
    fixture.access(AccessActionKind::ScrollIntoView, &second).settle();
    assert_eq!(fixture.focused_stop(), focused, "Scroll Into View moved no focus");
    fixture.access(AccessActionKind::Focus, &second).settle();
    assert_ne!(fixture.focused_stop(), focused, "a Focus request moves it");
}

/// Whether `view` shows all of `row`: a row out of view may report bounds cut to nothing at the view's edge.
fn shows(view: Rect, row: Rect) -> bool {
    row.height() > 1.0 && view.expand(0.5).contains_rect(row)
}

/// A screen reader's Scroll Into View on a list row scrolls the list's own body until the row shows, as the old egui
/// list's scroll area did for any widget in it; on a row already in view it moves nothing. Row 150 is the selection's
/// anchor, so the list builds it, and reports its node, while it is scrolled out. A disabled list, and a disabled row
/// in an enabled one, scroll too: their rows stay readable.
#[trial]
fn scroll_into_view_on_a_list_row_scrolls_the_list_to_it() {
    for (list_enabled, row_enabled) in [(true, true), (false, true), (true, false)] {
        scroll_into_view_on_a_row(list_enabled, row_enabled);
    }
}

/// 200 rows keyed by their place; row 150 is disabled unless `row_enabled`.
struct Rows {
    row_enabled: bool,
}

impl DisplayOrder<usize> for Rows {
    fn len(&self) -> usize {
        200
    }
    fn key(&self, at: usize) -> usize {
        at
    }
    fn enabled(&self, at: usize) -> bool {
        at != 150 || self.row_enabled
    }
    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Owned(format!("Row {at}")))
    }
}

impl ItemSource<usize> for Rows {}

fn scroll_into_view_on_a_row(list_enabled: bool, row_enabled: bool) {
    let list_id = Id::NULL.with("rows");
    let mut fixture = Fixture::new(move |ui| {
        let source = Rows { row_enabled };
        let list = List::new("Rows").id(list_id).enabled(list_enabled).selection(Bind::given(Selection::single(150_usize)));
        list.show_items(ui, &source, &mut |key, _| ListRow::new(format!("Row {key}")));
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let view = fixture.node_of(list_id).expect("the list's node").rect;
    let row = fixture.by_label("Row 150").expect("row 150's node, kept as the anchor");
    assert!(!shows(view, row.rect), "row 150 starts out of view: {:?} in {view:?}", row.rect);
    fixture.access(AccessActionKind::ScrollIntoView, &row).settle();
    let shown = fixture.by_label("Row 150").expect("row 150's node").rect;
    assert!(
        shows(view, shown),
        "Scroll Into View brought row 150 into the list's view (list enabled: {list_enabled}, row enabled: {row_enabled}): {shown:?} in {view:?}"
    );
    let near = fixture.by_label("Row 148").expect("row 148, in view beside row 150");
    assert!(shows(view, near.rect), "row 148 shows: {:?} in {view:?}", near.rect);
    fixture.access(AccessActionKind::ScrollIntoView, &near).settle();
    let after = fixture.by_label("Row 150").expect("row 150's node").rect;
    assert!((after.min - shown.min).length() <= 0.5, "Scroll Into View on a row in view moved nothing: {after:?}, was {shown:?}");
}

/// A screen reader's Scroll Into View on a button below a scrolling stack's view scrolls the stack until the button
/// shows, as Tab to it does. `room_height` caps the room a container offers its children, not the container itself, so
/// the 100 points go on a host around the scrolling stack: the stack takes at most that room and scrolls the 300-point
/// block and the button under it, as a small window's dialog column does.
#[trial]
fn scroll_into_view_on_a_button_below_a_stacks_view_scrolls_the_stack_to_it() {
    let view = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill_width().room_height(100.0).show(ui, |ui, _| {
            Stack::new().fill_width().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                if !ui.is_sizing_pass() {
                    seen.set(cx.rect);
                }
                Block::new(Vec2::new(100.0, 300.0)).show(ui);
                Button::new("Far").show(ui);
            });
        });
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let button = fixture.by_label("Far").expect("the button's node");
    assert!(view.get().height() <= 100.5, "the stack takes at most its host's room: {:?}", view.get());
    assert!(!shows(view.get(), button.rect), "the button starts out of view: {:?} in {:?}", button.rect, view.get());
    fixture.access(AccessActionKind::ScrollIntoView, &button).settle();
    let shown = fixture.by_label("Far").expect("the button's node").rect;
    assert!(shows(view.get(), shown), "Scroll Into View brought the button into the stack's view: {shown:?} in {:?}", view.get());
}

#[trial]
fn scroll_into_view_reveals_a_control_and_its_caption_between_strips() {
    let mut fixture = strip_field();
    let bottom = fixture.by_label("Bottom").expect("the bottom button's node");
    fixture.access(AccessActionKind::ScrollIntoView, &bottom).settle();
    assert!(!paints_caption(&mut fixture), "the caption starts above the scrolling view");
    let target = fixture.by_label(CAPTION).expect("the control's labelled node");
    fixture.access(AccessActionKind::ScrollIntoView, &target).settle();
    assert!(paints_caption(&mut fixture), "revealing the control also reveals its caption");
}

#[trial]
fn scroll_into_view_on_the_caption_reveals_its_strip_row() {
    let mut fixture = strip_field();
    assert!(!paints_caption(&mut fixture), "the caption starts below the scrolling view");
    let caption =
        fixture.by_role(Role::LABEL).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(CAPTION)).expect("the caption's node");
    fixture.access(AccessActionKind::ScrollIntoView, &caption).settle();
    assert!(paints_caption(&mut fixture), "revealing the caption also reveals its control's row");
}

#[trial]
fn scrolling_to_a_number_field_reveals_its_stacked_slider_between_strips() {
    let stack = Id::NULL.with("strip-scroll");
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill_width().room_height(120.0).show(ui, |ui, _| {
            Stack::new().id(stack).fill_width().scroll(Scroll::vertical().strips()).show(ui, |ui, _| {
                Block::new(Vec2::new(100.0, 200.0)).show(ui);
                SliderField::new("Strength", Bind::given(50.0), 0.0..=100.0).show(ui);
                Block::new(Vec2::new(100.0, 200.0)).show(ui);
            });
        });
    });
    fixture.room(Vec2::new(300.0, 220.0)).settle();
    let back = fixture.part_rect(stack, STRIP_BACK).expect("the upper strip");
    let forward = fixture.part_rect(stack, STRIP_FORWARD).expect("the lower strip");
    let view = Rect::from_min_max(back.left_bottom(), forward.right_top());
    let field = fixture.by_role(Role::SPIN_BUTTON).first().copied().expect("the number field");
    let slider = fixture.by_role(Role::SLIDER).first().copied().expect("the slider");
    assert!(!shows(view, slider.rect), "the slider starts below the scroll view");
    fixture.access(AccessActionKind::ScrollIntoView, &field).settle();
    let slider = fixture.target(slider.node).expect("the slider after scrolling");
    assert!(shows(view, slider.rect), "revealing the number field also reveals its stacked slider");
}

/// Eight rows keyed by their place.
struct Few;

impl DisplayOrder<usize> for Few {
    fn len(&self) -> usize {
        8
    }
    fn key(&self, at: usize) -> usize {
        at
    }
    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Owned(format!("Few {at}")))
    }
}

impl ItemSource<usize> for Few {}

fn paints_text(fixture: &mut Fixture, text: &str) -> bool {
    fixture.frame_clipped_shapes().iter().any(|(clip, shape)| {
        clip.is_positive()
            && clip.intersects(shape.visual_bounding_rect())
            && matches!(shape, egui::Shape::Text(galley) if galley.galley.job.text == text)
    })
}

/// A list between strips is not one strip row: the rows that lie whole in the view paint, and the arrow keys bring the
/// lead row into view.
#[trial]
fn a_list_between_strips_paints_its_whole_rows_and_the_arrow_keys_show_the_lead_row() {
    let stack = Id::NULL.with("strip-list");
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill_width().room_height(280.0).show(ui, |ui, _| {
            Stack::new().id(stack).fill_width().scroll(Scroll::vertical().strips()).show(ui, |ui, _| {
                Block::new(Vec2::new(100.0, 180.0)).show(ui);
                List::new("Few").show_items(ui, &Few, &mut |key, _| ListRow::new(format!("Few {key}")));
                Block::new(Vec2::new(100.0, 180.0)).show(ui);
            });
        });
    });
    fixture.room(Vec2::new(300.0, 320.0)).settle();
    let back = fixture.part_rect(stack, STRIP_BACK).expect("the upper strip");
    let forward = fixture.part_rect(stack, STRIP_FORWARD).expect("the lower strip");
    let view = Rect::from_min_max(back.left_bottom(), forward.right_top());
    let whole: Vec<usize> = (0..8).filter(|at| fixture.by_label(&format!("Few {at}")).is_some_and(|row| shows(view, row.rect))).collect();
    assert!(!whole.is_empty(), "the fixture puts a list row whole in the view");
    for at in whole {
        assert!(paints_text(&mut fixture, &format!("Few {at}")), "row {at} lies whole in the view and paints");
    }
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    for step in 0..5 {
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        let focused = fixture.tree().focused_key();
        let lead =
            (0..8).find(|at| fixture.by_label(&format!("Few {at}")).is_some_and(|row| row.node == focused)).expect("the focus is on a list row");
        let rect = fixture.by_label(&format!("Few {lead}")).expect("the lead row's node").rect;
        assert!(shows(view, rect), "the lead row {lead} is in the view after {step} moves down: {rect:?} in {view:?}");
        assert!(paints_text(&mut fixture, &format!("Few {lead}")), "the lead row {lead} paints");
    }
}

const CAPTION: &str = "Target caption";

fn strip_field() -> Fixture {
    let mut fixture = Fixture::new(|ui| {
        Stack::new().fill_width().room_height(120.0).show(ui, |ui, _| {
            Stack::new().fill_width().scroll(Scroll::vertical().strips()).show(ui, |ui, cx| {
                Block::new(Vec2::new(100.0, 200.0)).show(ui);
                let side = SideLabel::new().layout(FieldLayout::Above);
                cx.labelled(ui, "target", CAPTION.into(), side, NumberField::new("Target value", Bind::given(Some(10.0))));
                Block::new(Vec2::new(100.0, 200.0)).show(ui);
                Button::new("Bottom").show(ui);
            });
        });
    });
    fixture.room(Vec2::new(300.0, 220.0)).settle();
    fixture
}

fn paints_caption(fixture: &mut Fixture) -> bool {
    fixture.frame_clipped_shapes().iter().any(|(clip, shape)| {
        clip.is_positive()
            && clip.intersects(shape.visual_bounding_rect())
            && matches!(shape, egui::Shape::Text(text) if text.galley.job.text.starts_with(CAPTION))
    })
}
