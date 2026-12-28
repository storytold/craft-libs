//! A click on RAW Develop's picture switches between the whole picture and a close view (photocraft#28712).

use craft_imaging::ui::raw_develop::RawFilmItem;
use craft_ui::runtime::access::Role;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{pointer, trial};
use egui::{Key, Modifiers, Pos2, Vec2};
use serde_json::{Value, json};

use super::raw_develop::focus_canvas;
use super::raw_develop_sync::{Harness, NAMES, open_with, settings};

fn open() -> (Harness, Pos2) {
    let harness = Harness::new(open_with(settings(0.0, 0.0), NAMES.map(RawFilmItem::new)));
    let canvas = harness.fixture.by_role(Role::CANVAS).into_iter().next().expect("the workspace shows a canvas");
    (harness, canvas.center() + Vec2::new(60.0, 30.0))
}

/// One click, and the zoom once no ease can run; the wait also keeps the next click from making a double click with it.
fn click(harness: &mut Harness, at: Pos2, modifiers: Modifiers) -> Value {
    harness.fixture.hold(modifiers).click_at(at).hold(Modifiers::NONE).idle(24);
    harness.fields()["view"].clone()
}

#[trial]
fn a_click_with_the_zoom_tool_switches_between_fit_and_the_last_zoom() {
    let (mut harness, at) = open();
    harness.key(Key::Z, Modifiers::NONE);
    assert_eq!(click(&mut harness, at, Modifiers::NONE), json!(100.0), "100 % at first");
    assert_eq!(click(&mut harness, at, Modifiers::NONE), json!("fit"));

    harness.set("view", json!(300.0)).expect("a zoom");
    assert_eq!(click(&mut harness, at, Modifiers::NONE), json!("fit"), "from any other zoom the whole picture shows");
    assert_eq!(click(&mut harness, at, Modifiers::NONE), json!(300.0), "and the next click goes back to that zoom");
    assert_eq!(click(&mut harness, at, Modifiers::ALT), json!(200.0), "Alt goes one level out");
}

#[trial]
fn a_scrub_with_the_zoom_tool_is_no_click() {
    let (mut harness, at) = open();
    harness.key(Key::Z, Modifiers::NONE);
    harness.fixture.idle(24).frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    let end = (1..=6).map(|step| at + Vec2::new(20.0 * step as f32, 0.0)).inspect(|to| {
        harness.fixture.frame(vec![pointer::moved(*to)]);
    });
    let end = end.last().expect("six moves");
    harness.fixture.frame(vec![pointer::release(end)]);
    harness.fixture.idle(24);
    let shown = harness.fields()["view"].clone();
    assert!(shown.as_f64().is_some_and(|zoom| zoom > 100.0 && zoom != 200.0), "the scrub's own zoom stays: {shown}");
}

#[trial]
fn a_double_click_with_the_hand_does_the_same_and_one_click_does_nothing() {
    let (mut harness, at) = open();
    assert_eq!(click(&mut harness, at, Modifiers::NONE), json!("fit"));
    harness.fixture.click_at(at).click_at(at).idle(24);
    assert_eq!(harness.fields()["view"], json!(100.0));
    harness.fixture.click_at(at).click_at(at).idle(24);
    assert_eq!(harness.fields()["view"], json!("fit"));
}

#[trial]
fn two_quick_clicks_of_the_held_zoom_go_two_levels_in() {
    let (mut harness, at) = open();
    harness.set("view", json!(100.0)).expect("a zoom");
    focus_canvas(&mut harness.fixture);
    harness.fixture.hold(Modifiers::COMMAND).frame(vec![pointer::moved(at), key_press(Key::Space, Modifiers::COMMAND)]);
    harness.fixture.click_at(at).click_at(at).idle(24);
    harness.fixture.hold(Modifiers::NONE).idle(4);
    let shown = harness.fields()["view"].clone();
    assert_eq!(shown, json!(300.0), "the momentary Zoom keeps its steps: its double click is not the Hand's");
}
