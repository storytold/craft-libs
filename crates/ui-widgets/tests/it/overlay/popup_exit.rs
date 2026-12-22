//! `PopupExit`: a popup fades out as it closes by default, and under `AtOnce` nothing of it paints once it is closed.

use std::cell::Cell;
use std::rc::Rc;

use craft_behavior::MotionMode;
use craft_ui::buttons::Button;
use craft_ui::contract::overlay::PopupExit;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::popover::Popover;
use craft_ui::runtime::env::with_env;
use craft_ui::testing::{Fixture, trial};

const BODY: &str = "Brush options body";

/// Whether the popover's body still paints in the frame that finds it closed and in the one after, under `exit`.
fn paints_once_closed(exit: PopupExit) -> [bool; 2] {
    let open = Rc::new(Cell::new(true));
    let shown = open.clone();
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(exit);
            },
            |ui| {
                let opener = Button::new("Brush").show(ui);
                let mut is_open = shown.get();
                Popover::new("Brush options", Bind::bound(&mut is_open)).opened_by(&opener).show(ui, |ui, _| {
                    let _ = Text::new(BODY).show(ui);
                });
                shown.set(is_open);
            },
        );
    });
    fixture.motion(MotionMode::Full).settle();
    let mut paints = || fixture.frame_shapes().iter().any(|shape| matches!(shape, egui::Shape::Text(text) if text.galley.text() == BODY));
    assert!(paints(), "the open popover paints its body");

    open.set(false);
    [paints(), paints()]
}

#[trial]
fn a_popup_that_leaves_at_once_paints_nothing_once_closed() {
    assert_eq!(paints_once_closed(PopupExit::Fade), [true, true], "by default it fades out");
    assert_eq!(paints_once_closed(PopupExit::AtOnce), [false, false], "at once, it is gone in the frame that finds it closed");
}
