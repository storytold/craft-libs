//! A panel's title room: the header's title row keeps room for one control of the caller, between the title and the
//! row's actions, and the title elides before the room narrows.

use craft_ui::buttons::Button;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::sections::{HeaderAction, Panel};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect, vec2};

const TITLE: &str = "Brightness and contrast of the picked layer";

/// A titled panel `width` wide with a Close action whose title room holds the button "Mask".
fn panel(width: f32) -> Fixture {
    let mut fixture = Fixture::new(|ui| {
        Panel::new(TITLE)
            .titled()
            .actions([HeaderAction::Close])
            .title_room(80.0)
            .title_control(|ui, _, room| {
                Button::new("Mask").show_at(ui, room);
            })
            .show(ui, |ui, _| {
                Text::new("body").show(ui);
            });
    });
    fixture.room(vec2(width, 240.0)).settle();
    fixture
}

/// The bounds of the title's painted text and whether it is cut.
fn title(fixture: &Fixture) -> (Rect, bool) {
    let run =
        fixture.texts().iter().find(|run| TITLE.starts_with(run.text.trim_end_matches('…')) && run.text != "body").expect("the title is painted");
    (run.rect, run.elided)
}

#[trial]
fn a_panel_title_room_holds_a_control_between_the_title_and_the_actions() {
    let wide = panel(900.0);
    let control = wide.by_label("Mask").expect("the title room shows its control").rect;
    let close = wide.by_label("Close").expect("the close action").rect;
    let body = wide.texts().iter().find(|run| run.text == "body").expect("the body text").rect;
    let (text, elided) = title(&wide);
    assert!(!elided, "a wide row shows the whole title");
    assert!(text.right() <= control.left(), "the control stands after the title: {text:?} then {control:?}");
    assert!(control.right() <= close.left(), "the control stands before the actions: {control:?} then {close:?}");
    assert!(control.bottom() <= body.top(), "the control stands in the header, over the body: {control:?} over {body:?}");

    let narrow = panel(260.0);
    let kept = narrow.by_label("Mask").expect("a narrow row still shows the control").rect;
    let close = narrow.by_label("Close").expect("the close action").rect;
    let (text, elided) = title(&narrow);
    assert!(elided, "the title elides on a narrow row");
    assert!((kept.width() - control.width()).abs() <= 0.5, "the control keeps its width while the title elides: {kept:?} against {control:?}");
    assert!(text.right() <= kept.left() && kept.right() <= close.left(), "title, control, action in order: {text:?}, {kept:?}, {close:?}");
}

/// The control is shown after the title row, but Tab reaches it before the row's actions, as they read.
#[trial]
fn a_panel_title_room_control_is_a_tab_stop_before_the_actions() {
    let mut fixture = panel(900.0);
    let mut order = Vec::new();
    for _ in 0..4 {
        fixture.key(Key::Tab, Modifiers::NONE).idle(2);
        let focused = craft_ui::testing::access::focused_key(fixture.tree());
        for label in ["Mask", "Close"] {
            if fixture.by_label(label).is_some_and(|target| target.node == focused) && !order.contains(&label) {
                order.push(label);
            }
        }
    }
    assert_eq!(order, ["Mask", "Close"], "Tab reaches the control, then the close action");
}

/// A panel with no title row has no room to keep: the content does not show.
#[trial]
fn a_panel_without_a_title_row_shows_no_title_room_content() {
    let mut fixture = Fixture::new(|ui| {
        Panel::new("Layers")
            .title_room(80.0)
            .title_control(|ui, _, room| {
                Button::new("Mask").show_at(ui, room);
            })
            .show(ui, |ui, _| {
                Text::new("body").show(ui);
            });
    });
    fixture.room(vec2(400.0, 240.0)).settle();
    assert!(fixture.by_label("Mask").is_none(), "no title row, no title room");
    assert!(fixture.texts().iter().any(|run| run.text == "body"), "the body still shows");
}
