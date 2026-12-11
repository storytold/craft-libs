//! Focus after the focused stop goes away.

use craft_ui::contract::{ContainerProps, Props as _, Scroll, Show as _, ShowContainer as _};
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{Probe, Seen};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};

const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
const VIEW: Vec2 = Vec2::new(200.0, 100.0);

/// Application key gates must respect both framework focus and focus held by an app's own widget.
#[trial]
fn any_focus_includes_framework_and_foreign_widgets() {
    use craft_behavior::Sense;
    use craft_ui::runtime::focus;
    use craft_ui::testing::pointer::click;

    let seen = RefCell::new(Seen::default());
    let control = Cell::new(Rect::NOTHING);
    let foreign = Cell::new(Rect::NOTHING);
    let foreign_focused = Cell::new(false);
    let observed = Cell::new(false);
    let mut text = String::new();
    let mut show = |ui: &mut Ui| {
        let response = Probe::new(&seen).sense(Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS).id_salt("control").show(ui);
        control.set(response.rect);
        let field = ui.add(egui::TextEdit::singleline(&mut text));
        foreign.set(field.rect);
        foreign_focused.set(field.has_focus());
        observed.set(focus::has_any(ui.ctx()));
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    assert!(!observed.get(), "nothing initially holds focus");

    click(&mut frames, control.get().center(), &mut show);
    let control_id = seen.borrow().id.expect("the framework control ran");
    assert!(focus::has(&frames.ctx, control_id), "the click focused the framework control");
    assert!(observed.get(), "framework focus blocks application keys");

    click(&mut frames, foreign.get().center(), &mut show);
    assert!(foreign_focused.get(), "the click focused the foreign text field");
    assert!(!focus::has(&frames.ctx, control_id), "the framework control no longer holds focus");
    assert!(observed.get(), "foreign focus also blocks application keys");

    click(&mut frames, egui::pos2(700.0, 500.0), &mut show);
    assert!(!foreign_focused.get(), "clicking empty space releases the foreign field");
    assert!(!observed.get(), "application keys are available with nothing focused");
}

/// The focused stop goes away while the next stop in its scope lies far below a scrolling body's view: the focus goes
/// nowhere and the body stays where it is (#15555: the rulers' corner panned the canvas when a closed text editor
/// handed it the focus).
#[trial]
fn a_removed_stop_hands_its_focus_to_no_neighbour_and_the_body_stays() {
    let (first, next) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let shown = Cell::new(true);
    let top = Cell::new(0.0f32);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, _| {
                top.set(ui.next_widget_position().y);
                if shown.get() {
                    Probe::new(&first).label("First").id_salt("first").show(ui);
                }
                Block::new(Vec2::new(VIEW.x, VIEW.y * 4.0)).show(ui);
                Probe::new(&next).label("Next").id_salt("next").show(ui);
            });
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let first_id = first.borrow().id.expect("the first stop ran");
    request(&frames.ctx, FocusTarget::Id(first_id));
    frames.idle(3, &mut show);
    assert_eq!(craft_ui::testing::focus::egui_focused(&frames.ctx), Some(first_id), "the first stop took the focus");
    let start = top.get();
    shown.set(false);
    frames.idle(6, &mut show);
    assert!(next.borrow().id.is_some(), "the next stop ran");
    assert_eq!(craft_ui::testing::focus::egui_focused(&frames.ctx), None, "no neighbour inherits the focus");
    assert!((top.get() - start).abs() < 0.5, "the body keeps its offset: content top {} from {start}", top.get());
}

/// A component that asks for the focus in the pass of a press on another component keeps it: the press's own focus
/// move at the pass's end does not take it back, as a text editor that appears under a click on the canvas and asks
/// for the keys keeps them. Guards against the end hook's press move overriding every request of the pass but a
/// layer's that appeared in it.
#[trial]
fn a_request_in_a_press_pass_keeps_the_focus_from_the_press() {
    use craft_behavior::{Input, Sense};
    use craft_ui::runtime::focus::KeyUse;
    use craft_ui::testing::focus::{Stop, egui_focused, named_id, press_shape, register_stop, widget};
    let (canvas, editor) = (named_id("press_canvas"), named_id("press_editor"));
    let at = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        let rect = widget(ui, canvas);
        register_stop(&ctx, Stop::new(canvas, KeyUse::CANVAS));
        press_shape(ui, rect, Sense::CLICK | Sense::TAKE_FOCUS, canvas);
        at.set(rect);
        widget(ui, editor);
        register_stop(&ctx, Stop::new(editor, KeyUse::of(Input::Text)));
        if ctx.input(|input| input.pointer.primary_pressed()) {
            request(&ctx, FocusTarget::Id(editor));
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    craft_ui::testing::pointer::click(&mut frames, at.get().center(), &mut show);
    assert_eq!(egui_focused(&frames.ctx), Some(editor), "the request of the press's pass holds");
}

/// A one-line text field in the body of a `Spatial` group that moves with Up and Down, which it did not join, hands
/// the group Down: the move starts from the group's registered lead and lands on the member below it, read from where
/// the members sit, instead of the group taking the key and leaving the focus in the field (as a menu's search field
/// over its rows does).
#[trial]
fn a_text_field_hands_down_to_the_spatial_group_of_its_body() {
    use craft_behavior::{Arrows, Input, NavShape, Roving, Sense};
    use craft_ui::runtime::focus::KeyUse;
    use craft_ui::testing::focus::{Group, Stop, is_focused, key_release, named_id, press_shape, register_group, register_stop, widget};
    use craft_ui::testing::input::key_press;
    use egui::{Key, Modifiers};
    let (group, field) = (named_id("spatial_body"), named_id("spatial_field"));
    // Two rows of two: the lead is the top right member, the bottom left one comes next in member order.
    let members = [("top_left", 0.0, 0.0), ("top_right", 100.0, 0.0), ("bottom_left", 0.0, 40.0), ("bottom_right", 100.0, 40.0)]
        .map(|(name, x, y)| (named_id(name), Rect::from_min_size(Pos2::new(ORIGIN.x + x, ORIGIN.y + 60.0 + y), Vec2::new(40.0, 20.0))));
    let reads = RefCell::new([false; 5]);
    let mut show = |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        widget(ui, field);
        register_stop(&ctx, Stop::new(field, KeyUse::of(Input::Text)).text().in_body(Some(group)));
        widget(ui, group);
        for (member, rect) in members {
            register_stop(&ctx, Stop::new(member, KeyUse::of(Input::Pointer)).root(group).in_group(group));
            press_shape(ui, rect, Sense::CLICK, member);
        }
        let roving = Roving::new(NavShape::Spatial).arrows(Arrows::Vertical);
        register_group(&ctx, Group::new(group, roving).owner(group).lead((members[1].0, None)));
        let mut now = [false; 5];
        now[0] = is_focused(&ctx, field);
        for (at, (member, _)) in members.iter().enumerate() {
            now[at + 1] = is_focused(&ctx, *member);
        }
        *reads.borrow_mut() = now;
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    request(&frames.ctx, FocusTarget::Id(field));
    frames.idle(2, &mut show);
    assert_eq!(*reads.borrow(), [true, false, false, false, false], "the text field holds the focus");
    frames.frame(vec![key_press(Key::ArrowDown, Modifiers::NONE)], &mut show);
    frames.frame(vec![key_release(Key::ArrowDown, Modifiers::NONE)], &mut show);
    assert!(!reads.borrow()[0], "Down moves the focus out of the field, not taken with the focus left there");
    assert!(reads.borrow()[4], "Down lands on the member below the group's lead: {:?}", reads.borrow());
}

/// A popover opened with nothing focused closes while a stop in it holds the focus: from the first pass of its exit
/// fade, while its body still draws, the focus is nowhere, so a key pressed during the fade is not the stop's
/// (VectorCraft: Cmd+A after the Artboards flyout closed still selected the list's rows).
#[trial]
fn a_stop_in_a_layer_that_fades_out_loses_the_focus_at_once() {
    use craft_behavior::overlay::{Align, Side};
    use craft_ui::contract::overlay::{Anchor, Place};
    use craft_ui::contract::{Mount, Overlay, Sizing};
    let seen = RefCell::new(Seen::default());
    let (close, drawn) = (Cell::new(false), Cell::new(0u32));
    let mut show = |ui: &mut Ui| {
        let overlay = Overlay::popover().place(Place::anchored(Anchor::Rect(Rect::from_min_size(ORIGIN, VIEW)), Side::Below, Align::Start));
        Slab::new(ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content)).id_salt("flyout").show(ui, |ui, cx| {
            drawn.set(drawn.get() + 1);
            if close.get() {
                cx.request_close();
            }
            Probe::new(&seen).label("List").id_salt("list").show(ui);
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let list = seen.borrow().id.expect("the list ran");
    request(&frames.ctx, FocusTarget::Id(list));
    frames.idle(2, &mut show);
    assert_eq!(craft_ui::testing::focus::egui_focused(&frames.ctx), Some(list), "the list took the focus");
    close.set(true);
    frames.idle(1, &mut show);
    close.set(false);
    drawn.set(0);
    frames.idle(1, &mut show);
    assert!(drawn.get() > 0, "the layer still draws its fade");
    assert_eq!(craft_ui::testing::focus::egui_focused(&frames.ctx), None, "the fading layer's stop has no focus");
}
