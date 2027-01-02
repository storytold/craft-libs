//! A screen reader's Scroll Into View shows its node and leaves keyboard focus where it was; a Focus request moves it.

use craft_behavior::{CanvasTransform, DisplayOrder, ItemSource, Selection};
use craft_ui::buttons::Button;
use craft_ui::contract::{
    Bind, Common, Component, ContainerProps, Cx, FieldLayout, MeasureCx, PaintUi, Props as _, Role, STRIP_BACK, STRIP_FORWARD, Scroll, Show as _,
    ShowCollection as _, ShowContainer as _, SideLabel,
};
use craft_ui::form::SliderField;
use craft_ui::layout_components::Stack;
use craft_ui::list::{List, ListRow};
use craft_ui::style::StyleCx;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::layout::Block;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Key, Modifiers, Rect, Response, Vec2};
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

#[derive(Component)]
struct TallLabelSlot {
    #[common]
    common: Common,
}

impl Component for TallLabelSlot {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: TallLabelSlotStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let side = SideLabel::new().layout(FieldLayout::Above);
        ui.labelled("control", cx.rect, CAPTION.into(), side, Button::new("Short control"));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn a_short_labelled_control_paints_when_its_slot_crosses_a_strip() {
    use craft_ui::runtime::env::Env;

    let panel = Id::unique("label slot strip panel");
    let composite = Id::unique("tall label slot");
    let slot = Rc::new(Cell::new(Rect::NOTHING));
    let observed = Rc::clone(&slot);
    let mut fixture = Fixture::new(move |ui| {
        let unit = Env::of(ui).tokens.size.control.md;
        Stack::new().fill_width().room_height(10.0 * unit).show(ui, |ui, _| {
            Stack::new().id(panel).fill_width().scroll(Scroll::vertical().strips()).show(ui, |ui, _| {
                Block::new(Vec2::new(unit, 6.0 * unit)).show(ui);
                let rect = Rect::from_min_size(ui.next_widget_position(), Vec2::new(8.0 * unit, 5.0 * unit));
                TallLabelSlot { common: Common::new() }.id(composite).show_at(ui, rect);
                if !ui.is_sizing_pass() {
                    observed.set(rect);
                }
                Block::new(Vec2::new(unit, 10.0 * unit)).show(ui);
            });
        });
    });
    let unit = StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.size.control.md);
    fixture.room(Vec2::splat(12.0 * unit)).settle();
    let back = fixture.part_rect(panel, STRIP_BACK).expect("the upper strip");
    let forward = fixture.part_rect(panel, STRIP_FORWARD).expect("the lower strip");
    let before = slot.get();
    assert!(before.top() < forward.top() && before.bottom() > forward.top(), "the slot crosses the lower strip");
    assert!(before.height() < forward.top() - back.bottom(), "the unshortened slot is subject to whole-row clipping");
    assert!(paints_caption(&mut fixture), "the caption fits above the strip");
    assert!(paints_text(&mut fixture, "Short control"), "the control fits at its ideal height");
    let control = fixture.node_of(composite.with("control")).expect("the control's node");
    fixture.access(AccessActionKind::ScrollIntoView, &control).settle();
    assert_eq!(slot.get(), before, "revealing the visible control leaves the view in place");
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

fn paints_exact_text(fixture: &mut Fixture, text: &str) -> bool {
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
        assert!(paints_exact_text(&mut fixture, &format!("Few {at}")), "row {at} lies whole in the view and paints");
    }
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    for step in 0..5 {
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        let focused = fixture.tree().focused_key();
        let lead =
            (0..8).find(|at| fixture.by_label(&format!("Few {at}")).is_some_and(|row| row.node == focused)).expect("the focus is on a list row");
        let rect = fixture.by_label(&format!("Few {lead}")).expect("the lead row's node").rect;
        assert!(shows(view, rect), "the lead row {lead} is in the view after {step} moves down: {rect:?} in {view:?}");
        assert!(paints_exact_text(&mut fixture, &format!("Few {lead}")), "the lead row {lead} paints");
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
    paints_text(fixture, CAPTION)
}

fn paints_text(fixture: &mut Fixture, text: &str) -> bool {
    fixture.frame_clipped_shapes().iter().any(|(clip, shape)| {
        clip.is_positive()
            && clip.intersects(shape.visual_bounding_rect())
            && matches!(shape, egui::Shape::Text(shape) if shape.galley.job.text.starts_with(text))
    })
}

#[trial]
fn an_inert_strip_row_does_not_clip_the_next_button() {
    let mut fixture = Fixture::new(|ui| {
        Stack::new().fill_width().room_height(120.0).show(ui, |ui, _| {
            Stack::new().fill_width().scroll(Scroll::vertical().strips()).show(ui, |ui, _| {
                Block::new(Vec2::new(100.0, 200.0)).show(ui);
                Block::new(Vec2::new(0.0, 60.0)).show(ui);
                Button::new("After inert row").show(ui);
                Block::new(Vec2::new(100.0, 200.0)).show(ui);
            });
        });
    });
    fixture.room(Vec2::new(300.0, 220.0)).settle();
    assert!(!paints_text(&mut fixture, "After inert row"));
    let button = fixture.by_label("After inert row").expect("the button's node");
    fixture.access(AccessActionKind::ScrollIntoView, &button).settle();
    assert!(paints_text(&mut fixture, "After inert row"), "the preceding row must leave the button's clip intact");
}

#[trial]
fn an_ordinary_strip_row_is_cut_where_its_body_paints_it() {
    transformed_strip_rows(false);
}

#[trial]
fn a_labelled_strip_row_is_cut_where_its_body_paints_it() {
    transformed_strip_rows(true);
}

#[trial]
fn a_panned_strip_row_is_cut_during_measurement_and_layout() {
    use craft_ui::contract::Sizing;
    use craft_ui::testing::layout::in_region;

    let id = Id::NULL.with("strip view");
    let pan = Rc::new(Cell::new(Vec2::ZERO));
    let offset = Rc::clone(&pan);
    let clips = Rc::new(Cell::new((None, None)));
    let observed = Rc::clone(&clips);
    let mut fixture = Fixture::new(move |ui| {
        // Change the room with the pan to force a new measurement of the body.
        let width = if offset.get() == Vec2::ZERO { 240.0 } else { 220.0 };
        let area = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 140.0));
        in_region(ui, area, |ui| {
            let props = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical().strips());
            Slab::new(props).id(id).show(ui, |ui, _| {
                let body = ContainerProps::new().transform(CanvasTransform::new(1.0, offset.get()));
                Slab::new(body).show(ui, |ui, cx| {
                    Block::new(Vec2::new(10.0, 60.0)).show(ui);
                    cx.labelled_with(
                        ui,
                        "field",
                        "Panning caption".into(),
                        SideLabel::new().layout(FieldLayout::Beside),
                        Button::new("Panning control"),
                        StripLabelSample { common: Common::new(), clips: &observed },
                    );
                    Block::new(Vec2::new(10.0, 300.0)).show(ui);
                });
            });
        });
    });
    fixture.room(Vec2::new(300.0, 220.0)).settle();
    assert!(paints_text(&mut fixture, "Panning caption"));
    let row = fixture.by_label("Panning caption").expect("the labeled row's node");
    let edge = fixture.part_rect(id, STRIP_BACK).expect("the upper strip").bottom();
    pan.set(Vec2::new(0.0, edge - row.rect.center().y));
    clips.set((None, None));
    assert!(!paints_text(&mut fixture, "Panning caption"), "the upper strip crosses the row");
    let (measured_cut, laid_out_cut) = clips.get();
    assert_eq!(laid_out_cut, Some(true), "layout cuts the row on the first pass after the pan");
    assert_eq!(measured_cut, laid_out_cut, "measurement should make the same cut decision as layout on that pass");
}

#[derive(Component)]
struct StripLabelSample<'a> {
    #[common]
    common: Common,
    clips: &'a Cell<(Option<bool>, Option<bool>)>,
}

impl Component for StripLabelSample<'_> {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: StripLabelSampleStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if cx.ui.ctx().current_pass_index() == 0 {
            // The label sizes its sample again under the clip it chose for the whole row.
            let cut = Some(cx.ui.clip_rect() == Rect::NOTHING);
            let (measured, laid_out) = self.clips.get();
            self.clips.set(if cx.ui.is_sizing_pass() { (cut, laid_out) } else { (measured, cut) });
        }
        Vec2::splat(12.0)
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

fn transformed_strip_rows(labelled: bool) {
    for (scale, offset) in [(1.0, 0.0), (1.0, -116.0), (0.75, -86.0)] {
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().fill_width().room_height(120.0).show(ui, |ui, _| {
                Stack::new().fill_width().scroll(Scroll::vertical().strips()).show(ui, |ui, _| {
                    let body = ContainerProps::new();
                    let body = if offset == 0.0 { body } else { body.transform(CanvasTransform::new(scale, Vec2::new(0.0, offset))) };
                    Slab::new(body).show(ui, |ui, cx| {
                        if offset != 0.0 {
                            Block::new(Vec2::new(10.0, 120.0)).show(ui);
                        }
                        if labelled {
                            cx.labelled(
                                ui,
                                "field",
                                "Visible caption".into(),
                                SideLabel::new().layout(FieldLayout::Beside),
                                Button::new("Visible button"),
                            );
                        } else {
                            Button::new("Visible button").show(ui);
                        }
                        Block::new(Vec2::new(10.0, 100.0)).show(ui);
                        Button::new("Outside button").show(ui);
                        Block::new(Vec2::new(10.0, 100.0)).show(ui);
                    });
                });
            });
        });
        fixture.room(Vec2::new(300.0, 220.0)).settle();
        assert!(paints_text(&mut fixture, "Visible button"), "control at scale {scale}, offset {offset}");
        if labelled {
            assert!(paints_text(&mut fixture, "Visible caption"), "caption at scale {scale}, offset {offset}");
        }
        assert!(!paints_text(&mut fixture, "Outside button"), "row beyond the view at scale {scale}, offset {offset}");
    }
}

#[trial]
fn scroll_into_view_on_a_transformed_descendant_reveals_its_enclosing_strip_row() {
    reveal_transformed_descendant(AccessActionKind::ScrollIntoView);
}

#[trial]
fn focusing_a_transformed_descendant_reveals_its_enclosing_strip_row() {
    reveal_transformed_descendant(AccessActionKind::Focus);
}

fn reveal_transformed_descendant(action: AccessActionKind) {
    for (scale, offset) in [(1.0, 0.0), (1.0, -8.0), (0.75, -8.0)] {
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().fill_width().room_height(140.0).show(ui, |ui, _| {
                Stack::new().fill_width().scroll(Scroll::vertical().strips()).show(ui, |ui, _| {
                    Block::new(Vec2::new(80.0, 200.0)).show(ui);
                    let labelled = ContainerProps::new().label(SideLabel::new().layout(FieldLayout::Above));
                    Slab::new(labelled).label(CAPTION).show(ui, |ui, _| {
                        let body = ContainerProps::new();
                        let body = if offset == 0.0 { body } else { body.transform(CanvasTransform::new(scale, Vec2::new(0.0, offset))) };
                        Slab::new(body).show(ui, |ui, _| {
                            Block::new(Vec2::new(80.0, 12.0)).show(ui);
                            Button::new("Nested button").show(ui);
                        });
                    });
                    Block::new(Vec2::new(80.0, 200.0)).show(ui);
                });
            });
        });
        fixture.room(Vec2::new(300.0, 220.0)).settle();
        let button = fixture.by_label("Nested button").expect("the descendant's node");
        assert!(!paints_caption(&mut fixture));
        fixture.access(action, &button).settle();
        assert!(paints_caption(&mut fixture), "{action:?} reveals the caption at scale {scale}, offset {offset}");
        assert!(paints_text(&mut fixture, "Nested button"), "{action:?} reveals the button at scale {scale}, offset {offset}");
    }
}

#[trial]
fn a_retained_strip_row_rechecks_visibility_when_the_view_moves() {
    use craft_ui::contract::{MemoView, Sizing};
    use craft_ui::testing::layout::in_region;

    let id = Id::NULL.with("moving strip view");
    let top = Rc::new(Cell::new(0.0));
    let offset = Rc::clone(&top);
    let fixed = Rect::from_min_size(egui::pos2(20.0, 70.0), Vec2::new(180.0, 50.0));
    let mut fixture = Fixture::new(move |ui| {
        let area = Rect::from_min_size(egui::pos2(0.0, offset.get()), Vec2::new(240.0, 140.0));
        in_region(ui, area, |ui| {
            let props = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical().strips());
            Slab::new(props).id(id).show(ui, |ui, _| {
                in_region(ui, fixed, |ui| {
                    ui.set_clip_rect(fixed);
                    MemoView::new("fixed row", (), |_: &mut (), ui: &mut egui::Ui| {
                        Button::new("Retained row").show(ui);
                    })
                    .show(ui);
                });
                Block::new(Vec2::new(100.0, 300.0)).show(ui);
            });
        });
    });
    fixture.room(Vec2::new(300.0, 260.0)).settle();
    assert!(paints_text(&mut fixture, "Retained row"));
    let row = fixture.by_label("Retained row").expect("the row's node");
    let back = fixture.part_rect(id, STRIP_BACK).expect("the upper strip");
    top.set((row.rect.center().y - back.bottom()).round());
    fixture.settle();
    assert!(!paints_text(&mut fixture, "Retained row"), "the upper strip now crosses the retained row");
    top.set(0.0);
    fixture.settle();
    assert!(paints_text(&mut fixture, "Retained row"), "the row returns when the view includes it again");
}

#[trial]
fn a_retained_strip_row_rechecks_visibility_when_its_layer_pans() {
    retained_member_after_pan(false, false);
}

#[trial]
fn a_retained_bar_member_rechecks_visibility_when_its_layer_pans() {
    retained_member_after_pan(true, true);
}

#[trial]
fn an_ordinary_horizontal_memo_replays_when_its_layer_pans() {
    retained_member_after_pan(true, false);
}

fn retained_member_after_pan(horizontal: bool, bar: bool) {
    use craft_ui::contract::{InBar, MemoView, Sizing};
    use craft_ui::runtime::env::with_env;
    use craft_ui::testing::layout::in_region;
    use craft_ui::testing::{MemoRun, last_pass_memo_runs};

    let id = Id::NULL.with("fixed scroll view");
    let pan = Rc::new(Cell::new(1.0));
    let offset = Rc::clone(&pan);
    let width = Rc::new(Cell::new(240.0));
    let view_width = Rc::clone(&width);
    let axis = if horizontal { Vec2::X } else { Vec2::Y };
    let scroll = if horizontal { Scroll::horizontal() } else { Scroll::vertical().strips() };
    let fixed = Rect::from_min_size(egui::pos2(20.0, 70.0), Vec2::new(180.0, 50.0));
    let mut fixture = Fixture::new(move |ui| {
        let area = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(view_width.get(), 140.0));
        in_region(ui, area, |ui| {
            let props = ContainerProps::new().sizing(Sizing::Fill).scroll(scroll);
            Slab::new(props).id(id).show(ui, |ui, _| {
                let body = ContainerProps::new().transform(CanvasTransform::new(1.0, axis * offset.get()));
                Slab::new(body).show(ui, |ui, _| {
                    in_region(ui, fixed, |ui| {
                        // Hold the local room and clip steady while the layer or view edge moves.
                        ui.set_clip_rect(fixed);
                        MemoView::new("panning member", bar, |bar: &mut bool, ui: &mut egui::Ui| {
                            // The bar scope can start inside the recording.
                            with_env(
                                ui,
                                |overrides| {
                                    overrides.values.set(InBar(*bar));
                                },
                                |ui| {
                                    Button::new("Panning member").show(ui);
                                },
                            );
                        })
                        .show(ui);
                    });
                    Block::new(Vec2::splat(100.0) + axis * 200.0).show(ui);
                });
            });
        });
    });
    fixture.room(Vec2::new(300.0, 260.0)).settle();
    let member = fixture.by_label("Panning member").expect("the member's node");
    let cut = if horizontal {
        -member.rect.center().x
    } else {
        fixture.part_rect(id, STRIP_BACK).expect("the upper strip").bottom() - member.rect.center().y
    };
    fixture.ctx().disable_accesskit();
    fixture.settle();
    assert!(paints_text(&mut fixture, "Panning member"));
    let expected = if horizontal && !bar { MemoRun::Replayed } else { MemoRun::Ran };
    assert!(last_pass_memo_runs(fixture.ctx()).iter().any(|(_, _, run)| *run == expected), "the unchanged member is {expected:?}");

    if horizontal && !bar {
        pan.set(pan.get() + 8.0);
        assert!(paints_text(&mut fixture, "Panning member"), "the panned member is still visible");
        assert!(
            last_pass_memo_runs(fixture.ctx()).iter().any(|(_, _, run)| *run == MemoRun::Replayed),
            "an ordinary horizontal member replays after its layer pans"
        );
        width.set(width.get() - 8.0);
        assert!(paints_text(&mut fixture, "Panning member"), "the ordinary member is still visible after resizing");
        assert!(
            last_pass_memo_runs(fixture.ctx()).iter().any(|(_, _, run)| *run == MemoRun::Replayed),
            "an ordinary horizontal member replays after the viewport resizes"
        );
        return;
    }

    pan.set(pan.get() + cut.round());
    fixture.settle();
    assert!(!paints_text(&mut fixture, "Panning member"), "the view edge now crosses the retained member");

    pan.set(1.0);
    fixture.settle();
    assert!(paints_text(&mut fixture, "Panning member"), "the whole member returns when its layer pans back");

    if bar {
        pan.set(pan.get() + (width.get() - member.rect.center().x).round());
        fixture.settle();
        assert!(!paints_text(&mut fixture, "Panning member"), "the right edge now crosses the retained member");

        let narrow = width.get();
        width.set(narrow + member.rect.width());
        fixture.settle();
        assert!(paints_text(&mut fixture, "Panning member"), "widening the viewport reveals the whole member without panning");

        width.set(narrow);
        fixture.settle();
        assert!(!paints_text(&mut fixture, "Panning member"), "narrowing the viewport hides the partial member again");
    }
}

#[trial]
fn a_moved_memo_reruns_to_clip_a_member_in_a_scaled_viewport() {
    use craft_ui::contract::{InBar, MemoView, Sizing};
    use craft_ui::runtime::env::with_env;
    use craft_ui::testing::{MemoRun, last_pass_memo_runs};
    use egui::{LayerId, UiBuilder, emath::TSTransform, pos2};

    let offset = Rc::new(Cell::new(0.0));
    let moved = Rc::clone(&offset);
    let mut fixture = Fixture::new(move |ui| {
        let offset = moved.get();
        let member_layer = ui.layer_id();
        let view_layer = LayerId::new(member_layer.order, ui.scope_id().with("scaled viewport"));
        ui.ctx().set_transform_layer(view_layer, TSTransform::from_scaling(2.0));
        let view_room = Rect::from_min_size(pos2(40.0 + offset, 0.0), Vec2::new(160.0, 100.0));
        let mut view = ui.new_child(UiBuilder::new().id_salt("viewport").layer_id(view_layer).max_rect(view_room));
        view.set_clip_rect(view_room);
        let props = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::horizontal());
        Slab::new(props).show(&mut view, |ui, _| {
            // The viewport moves twice as far on screen as the memo, though both move by the same local offset.
            let room = Rect::from_min_size(pos2(84.0 + offset, 70.0), Vec2::new(180.0, 50.0));
            let mut member = ui.new_child(UiBuilder::new().id_salt("member").layer_id(member_layer).max_rect(room));
            member.set_clip_rect(room);
            with_env(
                &mut member,
                |overrides| {
                    overrides.values.set(InBar(true));
                },
                |ui| {
                    MemoView::new("scaled viewport member", (), |_, ui| {
                        Button::new("Scaled viewport member").show(ui);
                    })
                    .show(ui);
                },
            );
            Block::new(Vec2::new(300.0, 40.0)).show(ui);
        });
    });
    fixture.room(Vec2::new(500.0, 240.0));
    fixture.ctx().disable_accesskit();
    fixture.settle();
    assert!(paints_text(&mut fixture, "Scaled viewport member"), "the whole member paints before the move");

    offset.set(10.0);
    assert!(!paints_text(&mut fixture, "Scaled viewport member"), "the viewport edge clips the member after the move");
    assert!(last_pass_memo_runs(fixture.ctx()).iter().any(|(_, _, run)| *run == MemoRun::Ran), "the moved memo reruns");
}

#[trial]
fn access_reveals_a_target_at_the_far_end_of_a_wide_strip_row() {
    reveal_wide_strip_row(AccessActionKind::ScrollIntoView);
}

#[trial]
fn focus_reveals_the_strip_row_of_a_control_in_a_nested_room() {
    reveal_nested_strip_row(AccessActionKind::Focus);
}

#[trial]
fn access_reveals_the_strip_row_of_a_control_in_a_nested_room() {
    reveal_nested_strip_row(AccessActionKind::ScrollIntoView);
}

#[trial]
fn a_reveal_from_a_nested_scroller_shows_its_whole_strip_row() {
    use craft_ui::runtime::env::Env;

    for action in [AccessActionKind::Focus, AccessActionKind::ScrollIntoView] {
        let panel = Id::unique("outer strip panel");
        let control = Id::unique("nested scroller control");
        let geometry = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
        let observed = Rc::clone(&geometry);
        let mut fixture = Fixture::new(move |ui| {
            let unit = Env::of(ui).tokens.size.control.md;
            Stack::new().fill_width().room_height(10.0 * unit).show(ui, |ui, _| {
                Stack::new().id(panel).fill_width().scroll(Scroll::vertical().strips()).show(ui, |ui, _| {
                    Block::new(Vec2::new(unit, 6.0 * unit)).show(ui);
                    let inner =
                        ContainerProps::new().label(SideLabel::new().layout(FieldLayout::Above)).room_height(5.0 * unit).scroll(Scroll::vertical());
                    let row = Slab::new(inner).label(CAPTION).show(ui, |ui, _| {
                        let child = Button::new("Nested scroller control").id(control).show(ui).rect;
                        Block::new(Vec2::new(unit, 10.0 * unit)).show(ui);
                        child
                    });
                    if !ui.is_sizing_pass() {
                        observed.set((row.output.rect, row.inner.unwrap_or_else(|| observed.get().1)));
                    }
                    Block::new(Vec2::new(unit, 10.0 * unit)).show(ui);
                });
            });
        });
        let unit = StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.size.control.md);
        fixture.room(Vec2::splat(12.0 * unit)).settle();
        let back = fixture.part_rect(panel, STRIP_BACK).expect("the upper strip");
        let forward = fixture.part_rect(panel, STRIP_FORWARD).expect("the lower strip");
        let view = Rect::from_min_max(back.left_bottom(), forward.right_top());
        let (row, child) = geometry.get();
        assert!(shows(view, child), "the child's bounds already fit inside the outer view");
        assert!(row.height() < view.height() && row.bottom() > view.bottom(), "the strip cuts the inner scroller's row");
        assert!(!paints_caption(&mut fixture), "the cut row's caption starts hidden");
        let target = fixture.node_of(control).expect("the nested control's node");
        fixture.access(action, &target).settle();
        assert!(shows(view, geometry.get().0), "{action:?} reveals the inner scroller's whole row");
        assert!(paints_caption(&mut fixture), "{action:?} reveals the caption");
        assert!(paints_text(&mut fixture, "Nested scroller control"), "{action:?} reveals the control");
    }
}

/// A body that owns a view rather than a scroll area, as a canvas does, and passes its children's reveals on.
#[derive(Component)]
#[component(container, unregistered)]
struct OwnView {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for OwnView {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: OwnViewStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        use craft_ui::contract::Focus as _;
        let view = cx.rect;
        cx.take_reveal(view);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl craft_ui::contract::Container for OwnView {}

#[trial]
fn a_reveal_from_a_custom_view_owner_shows_its_whole_strip_row() {
    use craft_ui::runtime::env::Env;

    for action in [AccessActionKind::Focus, AccessActionKind::ScrollIntoView] {
        let panel = Id::unique("outer strip panel");
        let control = Id::unique("custom view control");
        let geometry = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
        let observed = Rc::clone(&geometry);
        let mut fixture = Fixture::new(move |ui| {
            let unit = Env::of(ui).tokens.size.control.md;
            Stack::new().fill_width().room_height(10.0 * unit).show(ui, |ui, _| {
                Stack::new().id(panel).fill_width().scroll(Scroll::vertical().strips()).show(ui, |ui, _| {
                    Block::new(Vec2::new(unit, 6.0 * unit)).show(ui);
                    let props = ContainerProps::new().label(SideLabel::new().layout(FieldLayout::Above)).scroll_owner(true);
                    let row = OwnView { common: Common::new(), props }.label(CAPTION).show(ui, |ui, _| {
                        let child = Button::new("Custom view control").id(control).show(ui).rect;
                        Block::new(Vec2::new(unit, 2.0 * unit)).show(ui);
                        child
                    });
                    if !ui.is_sizing_pass() {
                        observed.set((row.output.rect, row.inner.unwrap_or_else(|| observed.get().1)));
                    }
                    Block::new(Vec2::new(unit, 10.0 * unit)).show(ui);
                });
            });
        });
        let unit = StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.size.control.md);
        fixture.room(Vec2::splat(12.0 * unit)).settle();
        let back = fixture.part_rect(panel, STRIP_BACK).expect("the upper strip");
        let forward = fixture.part_rect(panel, STRIP_FORWARD).expect("the lower strip");
        let view = Rect::from_min_max(back.left_bottom(), forward.right_top());
        let (row, child) = geometry.get();
        assert!(shows(view, child), "the child's bounds already fit inside the outer view");
        assert!(row.height() < view.height() && row.bottom() > view.bottom(), "the strip cuts the custom owner's row");
        assert!(!paints_caption(&mut fixture), "the cut row's caption starts hidden");
        let target = fixture.node_of(control).expect("the custom view control's node");
        fixture.access(action, &target).settle();
        assert!(shows(view, geometry.get().0), "{action:?} reveals the custom owner's whole row");
        assert!(paints_caption(&mut fixture), "{action:?} reveals the caption");
        assert!(paints_text(&mut fixture, "Custom view control"), "{action:?} reveals the control");
    }
}

fn reveal_nested_strip_row(action: AccessActionKind) {
    use craft_ui::runtime::env::in_room;

    let control = Id::unique("nested strip control");
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill_width().room_height(180.0).show(ui, |ui, _| {
            Stack::new().fill_width().scroll(Scroll::vertical().strips()).show(ui, |ui, _| {
                Block::new(Vec2::new(80.0, 200.0)).show(ui);
                let labelled = ContainerProps::new().label(SideLabel::new().layout(FieldLayout::Above));
                Slab::new(labelled).label(CAPTION).show(ui, |ui, _| {
                    let room = Rect::from_min_size(ui.next_widget_position(), Vec2::new(130.0, 40.0));
                    in_room(ui, room, |ui| Button::new("Nested control").id(control).show(ui));
                    Block::new(Vec2::new(80.0, 30.0)).show(ui);
                });
                Block::new(Vec2::new(80.0, 200.0)).show(ui);
            });
        });
    });
    fixture.room(Vec2::new(300.0, 240.0)).settle();
    let target = fixture.node_of(control).expect("the nested control's access node");
    assert!(!paints_text(&mut fixture, "Nested control"), "the control starts below the view");
    let focus = fixture.focused_stop();
    fixture.access(action, &target).settle();
    assert!(paints_text(&mut fixture, "Nested control"), "{action:?} shows the control in the nested room");
    assert!(paints_caption(&mut fixture), "{action:?} shows the surrounding strip row");
    match action {
        AccessActionKind::Focus => assert_eq!(fixture.focused_stop().map(|(owner, _)| owner), Some(control)),
        _ => assert_eq!(fixture.focused_stop(), focus),
    }
}

#[trial]
fn focus_reveals_a_target_at_the_far_end_of_a_wide_strip_row() {
    reveal_wide_strip_row(AccessActionKind::Focus);
}

fn reveal_wide_strip_row(action: AccessActionKind) {
    use craft_ui::layout_components::Row;
    use craft_ui::runtime::env::in_room;

    for (transformed, nested) in [(false, false), (true, false), (false, true)] {
        let panel = Id::unique("wide strip row panel");
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().fill_width().room_height(140.0).show(ui, |ui, _| {
                Stack::new().fill_width().scroll(Scroll::both().strips()).id(panel).show(ui, |ui, _| {
                    Block::new(Vec2::new(80.0, 200.0)).show(ui);
                    let labelled = ContainerProps::new().label(SideLabel::new().layout(FieldLayout::Above));
                    Slab::new(labelled).label(CAPTION).show(ui, |ui, _| {
                        Row::new().show(ui, |ui, _| {
                            Block::new(Vec2::new(400.0, 12.0)).show(ui);
                            if transformed {
                                let transform = CanvasTransform::new(0.6, Vec2::new(4.0, 0.0));
                                Slab::new(ContainerProps::new().transform(transform)).show(ui, |ui, _| {
                                    Button::new("Far end").show(ui);
                                });
                            } else if nested {
                                let room = Rect::from_min_size(ui.next_widget_position(), Vec2::new(130.0, 40.0));
                                in_room(ui, room, |ui| Button::new("Far end").show(ui));
                            } else {
                                Button::new("Far end").show(ui);
                            }
                            Block::new(Vec2::new(80.0, 12.0)).show(ui);
                        });
                    });
                    Block::new(Vec2::new(80.0, 200.0)).show(ui);
                });
            });
        });
        fixture.room(Vec2::new(300.0, 220.0)).settle();
        let button = fixture.by_label("Far end").expect("the far button has an access node");
        let edge = fixture.part_rect(panel, STRIP_FORWARD).expect("the lower strip").right();
        assert!(button.rect.left() > edge && !paints_text(&mut fixture, "Far"));
        fixture.access(action, &button).settle();
        let shown = fixture.by_label("Far end").expect("the revealed button");
        assert!((shown.rect.right() - edge).abs() <= 1.0, "reveal moves just far enough along x: {:?}, edge {edge}", shown.rect);
        let platform = fixture.platform_tree().bounds_of(shown.node).expect("the platform gets the revealed button's bounds");
        assert!(
            shows(platform, shown.rect),
            "{action:?} reveals the whole button (transformed = {transformed}, nested = {nested}): {platform:?}, {shown:?}"
        );
        assert!(paints_text(&mut fixture, "Far"), "{action:?} paints the revealed button (transformed = {transformed}, nested = {nested})");
    }
}
