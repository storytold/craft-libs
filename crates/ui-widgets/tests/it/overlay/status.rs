//! Input passes through a passive status layer.

use super::kit::{Leaf, Opened, Opener, Seen};
use craft_ui::contract::{Overlay, Props as _, Show as _, Trigger};
use craft_ui::testing::focus::is_focused;
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::snapshot::layer_rects;
use craft_ui::testing::{Frames, trial};
use egui::{Align2, Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};

const BODY: Rect = Rect { min: Pos2::new(100.0, 100.0), max: Pos2::new(600.0, 450.0) };
const OPENER: Rect = Rect { min: Pos2::new(20.0, 20.0), max: Pos2::new(100.0, 40.0) };

fn status() -> Overlay {
    Overlay::status(BODY, Align2::CENTER_TOP)
}

#[trial]
fn a_status_card_takes_no_pointer_and_no_focus() {
    let mut frames = Frames::new();
    let (below, content) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let opened = Opened::default();
    let open = Cell::new(false);
    let rerun = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        opened.shown.set(false);
        Leaf::new(&below, BODY.size()).id_salt("below").show_at(ui, BODY);
        Opener::new(&opened, &content, Trigger::Manual, status).open(open.get()).id_salt("opener").show_at(ui, OPENER);
        if rerun.replace(false) {
            ui.ctx().request_discard("check the next pass");
        }
    };
    frames.idle(3, &mut show);
    open.set(true);
    frames.frame(vec![], &mut show);
    open.set(false);
    frames.idle(30, &mut show);
    let layers = layer_rects(&frames.ctx);
    assert_eq!(layers.len(), 1, "the status layer is open");
    let at = layers[0].center();
    assert!(BODY.contains(at), "the status is over the control");
    frames.frame(vec![moved(at)], &mut show);
    rerun.set(true);
    frames.frame(vec![press(at)], &mut show);
    frames.frame(vec![release(at)], &mut show);
    assert_eq!(below.borrow().activations, 1, "the click reaches the control once across both passes");
    let outside = Pos2::new(700.0, 500.0);
    frames.frame(vec![moved(outside)], &mut show);
    frames.frame(vec![press(outside)], &mut show);
    frames.frame(vec![release(outside)], &mut show);
    assert!(opened.shown.get(), "an outside press leaves the status open");
    for _ in 0..4 {
        frames.frame(vec![key_press(Key::Tab, Modifiers::NONE)], &mut show);
        assert!(!content.borrow().id.is_some_and(|id| is_focused(&frames.ctx, id)), "Tab does not enter the status layer");
    }
}

#[trial]
fn a_passive_overlay_keeps_its_button_accessible_and_passes_the_click_through() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::{ContainerProps, Mount, ShowContainer as _, clicked};
    use craft_ui::testing::Fixture;
    use craft_ui_test_kit::body::Slab;
    use std::rc::Rc;

    let under = Rc::new(Cell::new(0));
    let action = Rc::new(Cell::new(0));
    let (under_seen, action_seen) = (under.clone(), action.clone());
    let mut fixture = Fixture::new(move |ui| {
        if clicked(&Button::new("Under").show_at(ui, BODY)) {
            under_seen.set(under_seen.get() + 1);
        }
        let props = ContainerProps::new().mount(Mount::Layer(status()));
        Slab::new(props).id_salt("passive").show(ui, |ui, _| {
            if clicked(&Button::new("Status action").automation_key("status.action").show(ui)) {
                action_seen.set(action_seen.get() + 1);
            }
        });
    });
    fixture.settle();
    let node = fixture.tree().find_key("status.action");
    assert_eq!(node.len(), 1, "the status action stays in the access tree");
    let button = fixture.target(node[0]).expect("the action has bounds");
    fixture.click(&button).settle();
    assert_eq!(under.get(), 1, "the click reaches the control under the status");
    assert_eq!(action.get(), 0, "the passive action takes no click");
}
