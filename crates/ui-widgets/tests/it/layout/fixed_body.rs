//! A body given both axes takes its room whatever its content takes: when what its content takes changes (a canvas
//! whose overlay grows a line under the pointer), the frame runs once and the body keeps its rect. A body that fills a
//! share of a scrolling view takes at least its content, so a change in its content still moves what follows it.

use craft_ui::buttons::Button;
use craft_ui::contract::{Props as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::Stack;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const SNAP: f32 = 1.0;

#[trial]
fn a_change_in_the_content_of_a_body_given_its_room_runs_the_frame_once() {
    let height = Rc::new(Cell::new(10.0_f32));
    let shown = Rc::new(Cell::new(Rect::NOTHING));
    let (asked, out) = (Rc::clone(&height), Rc::clone(&shown));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().show_at(ui, ui.available_rect_before_wrap(), |ui, _| {
            Button::new("Tabs").show(ui);
            let room = Rect::from_min_size(ui.cursor().min, Vec2::new(200.0, 120.0));
            let body = Stack::new().sizing(Sizing::Fill).show_at(ui, room, |ui, _| {
                ui.add_space(asked.get());
            });
            if !ui.is_sizing_pass() {
                out.set(body.output.rect);
            }
        });
    });
    fixture.room(Vec2::new(300.0, 300.0)).settle();
    fixture.idle(3);
    let before = shown.get();
    assert!(before.width() > 0.0 && before.min != Pos2::ZERO, "the body shows: {before:?}");
    for (step, next) in [15.0, 10.0, 15.0, 10.0].into_iter().enumerate() {
        height.set(next);
        fixture.idle(1);
        assert_eq!(fixture.passes(), 1, "step {step}: the content taking {next} runs the frame once");
        let now = shown.get();
        assert!(
            (now.min - before.min).length() <= SNAP && (now.size() - before.size()).length() <= SNAP,
            "step {step}: the body keeps {before:?}, not {now:?}"
        );
        fixture.idle(2);
    }
}

#[trial]
fn a_change_in_the_content_of_a_share_of_a_scrolling_view_moves_what_follows_it() {
    let height = Rc::new(Cell::new(10.0_f32));
    let shown = Rc::new(Cell::new([Rect::NOTHING; 2]));
    let (asked, out) = (Rc::clone(&height), Rc::clone(&shown));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
            let body = Stack::new().sizing(Sizing::Fill).show(ui, |ui, _| {
                ui.add_space(asked.get());
            });
            let after = Button::new("After").show(ui);
            if !ui.is_sizing_pass() {
                out.set([body.output.rect, after.rect]);
            }
        });
    });
    fixture.room(Vec2::new(200.0, 200.0)).settle();
    fixture.idle(3);
    for (step, next) in [400.0, 10.0, 400.0].into_iter().enumerate() {
        height.set(next);
        fixture.idle(1);
        let [body, after] = shown.get();
        if next > 200.0 {
            assert!(body.height() >= next - SNAP, "step {step}: the body takes its content of {next}, not {body:?}");
        }
        assert!(after.top() >= body.bottom() - SNAP, "step {step}: the button follows the body {body:?}, not {after:?}");
        fixture.idle(2);
    }
}
