//! Trials of mixer strip layout and culling.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_audio::ui::mixer::{ChannelStrip, StripKind, StripRow};
use craft_ui::buttons::Button;
use craft_ui::contract::{Gap, Scroll, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::testing::{Fixture, is_measuring, pointer, trial};
use egui::{Pos2, Rect, Vec2};

fn row_fixture(count: usize, width: f32) -> (Fixture, Rc<RefCell<Vec<Rect>>>, Rc<Cell<usize>>) {
    let rects = Rc::new(RefCell::new(vec![Rect::NOTHING; count]));
    let runs = Rc::new(Cell::new(0));
    let (shown, called) = (Rc::clone(&rects), Rc::clone(&runs));
    let ids: Vec<u64> = (0..count as u64).collect();
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().scroll(Scroll::horizontal()).show(ui, |ui, _| {
            StripRow::new("Mixer").share(true).show(ui, &ids, |ui, index| {
                if !is_measuring(ui.ctx()) {
                    called.set(called.get() + 1);
                }
                let response = ChannelStrip::new("A", "Audio channel")
                    .kind(StripKind::Clip)
                    .switches(|ui, _| {
                        Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                            for label in ["M", "S", "R"] {
                                Button::new(label).show(ui);
                            }
                        });
                    })
                    .show(ui);
                shown.borrow_mut()[index] = response.rect;
            });
        });
    });
    fixture.room(Vec2::new(width, 240.0)).settle();
    (fixture, rects, runs)
}

#[trial]
fn a_shared_strip_row_narrows_strips_to_their_least_width_then_scrolls() {
    let (_wide, wide_rects, _) = row_fixture(8, 1600.0);
    let (_narrow, narrow_rects, _) = row_fixture(8, 800.0);
    let wide = wide_rects.borrow();
    let narrow = narrow_rects.borrow();
    assert!(narrow[0].width() < wide[0].width(), "strips narrow as their room shrinks");
    assert!(narrow.windows(2).all(|pair| pair[0].right() <= pair[1].left()), "strips do not overlap: {narrow:?}");
    assert!(narrow[7].right() <= 800.0, "eight strips fit before scrolling: {narrow:?}");
    drop(narrow);
    drop(wide);

    let (mut many, rects, _) = row_fixture(30, 800.0);
    assert_eq!(rects.borrow()[29], Rect::NOTHING, "the last strip starts out of view");
    many.frame(vec![
        pointer::moved(Pos2::new(300.0, 120.0)),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(-10000.0, 0.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        },
    ])
    .settle();
    assert_ne!(rects.borrow()[29], Rect::NOTHING, "scrolling reaches the last strip");
}

#[trial]
fn a_strip_row_runs_only_the_strips_in_view() {
    let (mut sixty, _, runs60) = row_fixture(60, 400.0);
    let (mut many, _, runs120) = row_fixture(120, 400.0);
    runs60.set(0);
    runs120.set(0);
    sixty.frame(vec![]);
    many.frame(vec![]);
    assert!(runs60.get() < 60 && runs120.get() < 120, "out-of-view strips do not run");
    assert!(runs120.get() <= runs60.get() + 1, "doubling the offscreen strips does not double work");
}

fn fader_visibility(height: f32) -> (bool, bool) {
    let fader = Rc::new(Cell::new(false));
    let value = Rc::new(Cell::new(false));
    let (shown_fader, shown_value) = (Rc::clone(&fader), Rc::clone(&value));
    let mut fixture = Fixture::new(move |ui| {
        ChannelStrip::new("A1", "Audio")
            .fader_meter(|ui, _| {
                if !is_measuring(ui.ctx()) {
                    shown_fader.set(true);
                }
                Text::new("Fader and meter").show(ui);
            })
            .value(|ui, _| {
                if !is_measuring(ui.ctx()) {
                    shown_value.set(true);
                }
                Text::new("Value").show(ui);
            })
            .show(ui);
    });
    fixture.room(Vec2::new(180.0, height)).settle();
    (fader.get(), value.get())
}

#[trial]
fn a_strip_drops_its_fader_region_when_it_has_no_room_for_a_usable_fader() {
    let tall = fader_visibility(300.0);
    let short = fader_visibility(35.0);
    assert!(tall.0 && tall.1, "the tall strip shows the fader and value");
    assert!(!short.0 && short.1, "the short strip keeps the value but drops the fader");
}
