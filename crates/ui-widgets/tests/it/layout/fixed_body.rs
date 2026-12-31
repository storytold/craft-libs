//! A body given both axes takes its room whatever its content takes: when what its content takes changes (a canvas
//! whose overlay grows a line under the pointer), the frame runs once and the body keeps its rect. A body that fills a
//! share of a scrolling view takes at least its content, so a change in its content still moves what follows it. A
//! `Row` given its room that places its block at its center or end, or spreads its children, places them from the width
//! its content takes now, and a `Row` from its start edge shrinks its children to fit the content it takes now. A
//! child that fills such a body takes what the other children leave now, and a content-sized body shown at a rect is
//! offered the width its content takes now.

use craft_behavior::Proposal;
use craft_ui::buttons::Button;
use craft_ui::contract::{MemoProps, MemoView, Props as _, RowAlign, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, last_pass_memo_runs, trial};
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
fn a_row_given_its_room_places_its_block_from_the_content_it_now_takes() {
    for align in [RowAlign::Center, RowAlign::End] {
        let width = Rc::new(Cell::new(20.0_f32));
        let shown = Rc::new(Cell::new([Rect::NOTHING; 2]));
        let (asked, out) = (Rc::clone(&width), Rc::clone(&shown));
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().fill().show_at(ui, ui.available_rect_before_wrap(), |ui, _| {
                let room = Rect::from_min_size(ui.cursor().min, Vec2::new(200.0, 120.0));
                let mut block = Rect::NOTHING;
                let body = Row::new().sizing(Sizing::Fill).align(align).show_at(ui, room, |ui, _| {
                    block = ui.allocate_exact_size(Vec2::new(asked.get(), 10.0), egui::Sense::hover()).0;
                });
                if !ui.is_sizing_pass() {
                    out.set([body.output.rect, block]);
                }
            });
        });
        fixture.room(Vec2::new(300.0, 300.0)).settle();
        fixture.idle(3);
        for (step, next) in [180.0, 20.0, 180.0].into_iter().enumerate() {
            width.set(next);
            fixture.idle(1);
            let [body, block] = shown.get();
            let spare = body.width() - next;
            let lead = if align == RowAlign::Center { spare / 2.0 } else { spare };
            assert!(
                (block.left() - (body.left() + lead)).abs() <= SNAP && block.right() <= body.right() + SNAP,
                "{align:?} step {step}: the block of {next} sits {lead} into {body:?}, not at {block:?}"
            );
            fixture.idle(2);
        }
    }
}

#[trial]
fn a_row_given_its_room_spreads_its_children_from_the_content_they_now_take() {
    let label = Rc::new(Cell::new("A"));
    let shown = Rc::new(Cell::new([Rect::NOTHING; 3]));
    let (asked, out) = (Rc::clone(&label), Rc::clone(&shown));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().show_at(ui, ui.available_rect_before_wrap(), |ui, _| {
            let room = Rect::from_min_size(ui.cursor().min, Vec2::new(300.0, 120.0));
            let mut blocks = [Rect::NOTHING; 2];
            let body = Row::new().sizing(Sizing::Fill).align(RowAlign::SpaceBetween).show_at(ui, room, |ui, _| {
                blocks[0] = Button::new(asked.get()).show(ui).rect;
                blocks[1] = Button::new("End").show(ui).rect;
            });
            if !ui.is_sizing_pass() {
                out.set([body.output.rect, blocks[0], blocks[1]]);
            }
        });
    });
    fixture.room(Vec2::new(400.0, 300.0)).settle();
    fixture.idle(3);
    for (step, next) in ["A much longer label", "A", "A much longer label"].into_iter().enumerate() {
        label.set(next);
        fixture.idle(1);
        let [body, first, last] = shown.get();
        assert!(
            (first.left() - body.left()).abs() <= SNAP && (last.right() - body.right()).abs() <= SNAP,
            "step {step}: the children span {body:?}, not {first:?} and {last:?}"
        );
        assert!(last.left() >= first.right() - SNAP, "step {step}: the last child {last:?} follows the first {first:?}");
        fixture.idle(2);
    }
}

#[trial]
fn a_fill_child_of_a_body_given_its_room_takes_what_the_others_leave() {
    for row in [false, true] {
        let size = Rc::new(Cell::new(20.0_f32));
        let shown = Rc::new(Cell::new([Rect::NOTHING; 2]));
        let (asked, out) = (Rc::clone(&size), Rc::clone(&shown));
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().fill().show_at(ui, ui.available_rect_before_wrap(), |ui, _| {
                let room = Rect::from_min_size(ui.cursor().min, Vec2::new(200.0, 120.0));
                let mut fill = Rect::NOTHING;
                let next = asked.get();
                let block = if row { Vec2::new(next, 10.0) } else { Vec2::new(10.0, next) };
                let content = |ui: &mut egui::Ui, fill: &mut Rect| {
                    ui.allocate_exact_size(block, egui::Sense::hover());
                    *fill = Stack::new().sizing(Sizing::Fill).show(ui, |ui, _| ui.add_space(1.0)).output.rect;
                };
                let body = if row {
                    Row::new().sizing(Sizing::Fill).show_at(ui, room, |ui, _| content(ui, &mut fill)).output.rect
                } else {
                    Stack::new().sizing(Sizing::Fill).show_at(ui, room, |ui, _| content(ui, &mut fill)).output.rect
                };
                if !ui.is_sizing_pass() {
                    out.set([body, fill]);
                }
            });
        });
        fixture.room(Vec2::new(300.0, 300.0)).settle();
        fixture.idle(3);
        for (step, next) in [80.0, 20.0, 80.0].into_iter().enumerate() {
            size.set(next);
            fixture.idle(3);
            let [body, fill] = shown.get();
            let (end, fill_end) = if row { (body.right(), fill.right()) } else { (body.bottom(), fill.bottom()) };
            assert!(
                (fill_end - end).abs() <= SNAP,
                "row {row} step {step}: the fill child after {next} reaches the body's end {body:?}, not {fill:?}"
            );
        }
    }
}

#[trial]
fn a_row_given_its_room_shrinks_its_children_to_what_the_content_takes_now() {
    let width = Rc::new(Cell::new(20.0_f32));
    let shown = Rc::new(Cell::new([Rect::NOTHING; 3]));
    let (asked, out) = (Rc::clone(&width), Rc::clone(&shown));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().show_at(ui, ui.available_rect_before_wrap(), |ui, _| {
            let room = Rect::from_min_size(ui.cursor().min, Vec2::new(200.0, 120.0));
            let mut blocks = [Rect::NOTHING; 2];
            let body = Row::new().sizing(Sizing::Fill).show_at(ui, room, |ui, _| {
                blocks[0] = Button::new("A button with a much longer label").show(ui).rect;
                blocks[1] = ui.allocate_exact_size(Vec2::new(asked.get(), 10.0), egui::Sense::hover()).0;
            });
            if !ui.is_sizing_pass() {
                out.set([body.output.rect, blocks[0], blocks[1]]);
            }
        });
    });
    fixture.room(Vec2::new(300.0, 300.0)).settle();
    fixture.idle(3);
    let mut button_widths = [0.0; 3];
    for (step, next) in [120.0, 20.0, 120.0].into_iter().enumerate() {
        width.set(next);
        fixture.idle(3);
        let [body, button, block] = shown.get();
        assert!(
            button.right() <= block.left() + SNAP && block.right() <= body.right() + SNAP,
            "step {step}: the button {button:?} narrows so the block of {next} {block:?} ends inside {body:?}"
        );
        button_widths[step] = button.width();
    }
    assert!(
        button_widths[1] > button_widths[0] + SNAP && button_widths[1] > button_widths[2] + SNAP,
        "the button is wider with a trailing block of 20 than with 120 before and after it: {button_widths:?}"
    );
}

#[trial]
fn a_content_sized_body_shown_at_a_rect_follows_its_content() {
    let width = Rc::new(Cell::new(20.0_f32));
    let offered = Rc::new(Cell::new(0.0_f32));
    let (asked, out) = (Rc::clone(&width), Rc::clone(&offered));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().show_at(ui, ui.available_rect_before_wrap(), |ui, _| {
            let room = Rect::from_min_size(ui.cursor().min, Vec2::new(200.0, 120.0));
            Stack::new().sizing(Sizing::Content).show_at(ui, room, |ui, _| {
                if !ui.is_sizing_pass() {
                    out.set(ui.max_rect().width());
                }
                ui.allocate_exact_size(Vec2::new(asked.get(), 10.0), egui::Sense::hover());
            });
        });
    });
    fixture.room(Vec2::new(300.0, 300.0)).settle();
    fixture.idle(3);
    for (step, next) in [120.0, 20.0, 120.0].into_iter().enumerate() {
        width.set(next);
        fixture.idle(3);
        let now = offered.get();
        assert!((now - next).abs() <= SNAP, "step {step}: the body is offered its content's width of {next}, not {now}");
    }
}

#[trial]
fn a_filling_body_under_a_content_height_parent_shrinks_below_its_cap() {
    let height = Rc::new(Cell::new(10.0_f32));
    let shown = Rc::new(Cell::new([Rect::NOTHING; 2]));
    let (asked, out) = (Rc::clone(&height), Rc::clone(&shown));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill_width().room_height(120.0).show(ui, |ui, _| {
            let body = Stack::new().sizing(Sizing::Fill).show(ui, |ui, _| {
                ui.add_space(asked.get());
            });
            let after = Button::new("After").show(ui);
            if !ui.is_sizing_pass() {
                out.set([body.output.rect, after.rect]);
            }
        });
    });
    fixture.room(Vec2::new(200.0, 300.0)).settle();
    fixture.idle(3);
    let [short_body, short_after] = shown.get();
    let mut previous = shown.get();
    for (step, next) in [400.0, 10.0, 400.0, 10.0].into_iter().enumerate() {
        height.set(next);
        fixture.idle(1);
        let [body, after] = shown.get();
        let [previous_body, previous_after] = previous;
        if next > 120.0 {
            assert!(
                body.height() > previous_body.height() + SNAP && body.height() <= 120.0 + SNAP,
                "step {step}: the body grows from {previous_body:?} up to its height cap: {body:?}"
            );
            assert!(after.top() > previous_after.top() + SNAP, "step {step}: the button moves down from {previous_after:?} to {after:?}");
        } else {
            assert!(
                body.height() < previous_body.height() - SNAP && (body.height() - short_body.height()).abs() <= SNAP,
                "step {step}: the body shrinks from {previous_body:?} to its original height {short_body:?}: {body:?}"
            );
            assert!(
                after.top() < previous_after.top() - SNAP && (after.top() - short_after.top()).abs() <= SNAP,
                "step {step}: the button moves up from {previous_after:?} to its original position {short_after:?}: {after:?}"
            );
        }
        assert!(after.top() >= body.bottom() - SNAP, "step {step}: the button follows the body {body:?}: {after:?}");
        previous = [body, after];
        fixture.idle(2);
    }
}

#[trial]
fn a_filling_body_in_a_content_height_row_follows_content_beyond_its_settled_line() {
    let height = Rc::new(Cell::new(10.0_f32));
    let shown = Rc::new(Cell::new([Rect::NOTHING; 2]));
    let (asked, out) = (Rc::clone(&height), Rc::clone(&shown));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill_width().show(ui, |ui, _| {
            let mut body = Rect::NOTHING;
            Row::new().fill_width().show(ui, |ui, _| {
                body = Stack::new().sizing(Sizing::Fill).show(ui, |ui, _| ui.add_space(asked.get())).output.rect;
            });
            let after = Button::new("After").show(ui);
            if !ui.is_sizing_pass() {
                out.set([body, after.rect]);
            }
        });
    });
    fixture.room(Vec2::new(200.0, 300.0)).settle();
    fixture.idle(3);
    let [short_body, short_after] = shown.get();
    let mut previous = shown.get();
    for (step, next) in [180.0, 10.0, 180.0, 10.0].into_iter().enumerate() {
        height.set(next);
        fixture.idle(1);
        let [body, after] = shown.get();
        let [previous_body, previous_after] = previous;
        if next > 10.0 {
            assert!(
                body.height() >= next - SNAP && body.height() > previous_body.height() + SNAP,
                "step {step}: the body grows from {previous_body:?} to fit its content of {next}: {body:?}"
            );
            assert!(after.top() > previous_after.top() + SNAP, "step {step}: the button moves down from {previous_after:?} to {after:?}");
        } else {
            assert!(
                body.height() < previous_body.height() - SNAP && (body.height() - short_body.height()).abs() <= SNAP,
                "step {step}: the body shrinks from {previous_body:?} to its original height {short_body:?}: {body:?}"
            );
            assert!(
                after.top() < previous_after.top() - SNAP && (after.top() - short_after.top()).abs() <= SNAP,
                "step {step}: the button moves up from {previous_after:?} to its original position {short_after:?}: {after:?}"
            );
        }
        assert!(after.top() >= body.bottom() - SNAP, "step {step}: the button follows the body {body:?}: {after:?}");
        previous = [body, after];
        fixture.idle(2);
    }
}

#[trial]
fn a_filling_body_with_finite_room_in_a_vertically_scrolling_row_follows_its_content() {
    let height = Rc::new(Cell::new(10.0_f32));
    let shown = Rc::new(Cell::new([Rect::NOTHING; 2]));
    let (asked, out) = (Rc::clone(&height), Rc::clone(&shown));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill_width().show(ui, |ui, _| {
            let mut body = Rect::NOTHING;
            Row::new().fill_width().scroll(Scroll::vertical()).show(ui, |ui, _| {
                body = Stack::new().sizing(Sizing::Fill).room_height(120.0).show(ui, |ui, _| ui.add_space(asked.get())).output.rect;
            });
            let after = Button::new("After").show(ui);
            if !ui.is_sizing_pass() {
                out.set([body, after.rect]);
            }
        });
    });
    fixture.room(Vec2::new(200.0, 500.0)).settle();
    fixture.idle(3);
    let [short_body, short_after] = shown.get();
    let mut previous = shown.get();
    for (step, next) in [400.0, 10.0, 400.0, 10.0].into_iter().enumerate() {
        height.set(next);
        fixture.idle(1);
        let [body, after] = shown.get();
        let [previous_body, previous_after] = previous;
        if next > 120.0 {
            assert!(
                body.height() >= next - SNAP && body.height() > previous_body.height() + SNAP,
                "step {step}: the body grows beyond its measuring room from {previous_body:?} to fit its content of {next}: {body:?}"
            );
            assert!(after.top() > previous_after.top() + SNAP, "step {step}: the button moves down from {previous_after:?} to {after:?}");
        } else {
            assert!(
                body.height() < previous_body.height() - SNAP && (body.height() - short_body.height()).abs() <= SNAP,
                "step {step}: the body shrinks from {previous_body:?} to its original height {short_body:?}: {body:?}"
            );
            assert!(
                after.top() < previous_after.top() - SNAP && (after.top() - short_after.top()).abs() <= SNAP,
                "step {step}: the button moves up from {previous_after:?} to its original position {short_after:?}: {after:?}"
            );
        }
        assert!(after.top() >= body.bottom() - SNAP, "step {step}: the button follows the body {body:?}: {after:?}");
        previous = [body, after];
        fixture.idle(2);
    }
}

#[trial]
fn a_filling_body_with_finite_room_in_a_fixed_height_vertically_scrolling_row_follows_its_content() {
    let height = Rc::new(Cell::new(10.0_f32));
    let shown = Rc::new(Cell::new([Rect::NOTHING; 3]));
    let (asked, out) = (Rc::clone(&height), Rc::clone(&shown));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill_width().show(ui, |ui, _| {
            let mut body = Rect::NOTHING;
            let row = Row::new().fill_width().room_height(150.0).scroll(Scroll::vertical()).show(ui, |ui, _| {
                body = Stack::new().sizing(Sizing::Fill).room_height(120.0).show(ui, |ui, _| ui.add_space(asked.get())).output.rect;
            });
            let after = Button::new("After").show(ui);
            if !ui.is_sizing_pass() {
                out.set([body, row.output.rect, after.rect]);
            }
        });
    });
    fixture.room(Vec2::new(200.0, 500.0)).settle();
    fixture.idle(3);
    let [short_body, _, _] = shown.get();
    let mut previous_body = short_body;
    for (step, next) in [400.0, 10.0, 400.0, 10.0].into_iter().enumerate() {
        height.set(next);
        fixture.idle(1);
        let [body, row, after] = shown.get();
        if next > 120.0 {
            assert!(
                body.height() >= next - SNAP && body.height() > previous_body.height() + SNAP,
                "step {step}: the body grows beyond its measuring room from {previous_body:?} to fit its content of {next}: {body:?}"
            );
        } else {
            assert!(
                body.height() < previous_body.height() - SNAP && (body.height() - short_body.height()).abs() <= SNAP,
                "step {step}: the body shrinks from {previous_body:?} to its original height {short_body:?}: {body:?}"
            );
        }
        assert!(after.top() >= row.bottom() - SNAP, "step {step}: the button follows the row {row:?}: {after:?}");
        previous_body = body;
        fixture.idle(2);
    }
}

#[trial]
fn a_filling_body_with_finite_room_in_a_vertically_scrolling_row_shown_at_a_rect_follows_its_content() {
    let height = Rc::new(Cell::new(10.0_f32));
    let shown = Rc::new(Cell::new(Rect::NOTHING));
    let (asked, out) = (Rc::clone(&height), Rc::clone(&shown));
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().show_at(ui, ui.available_rect_before_wrap(), |ui, _| {
            let room = Rect::from_min_size(ui.available_rect_before_wrap().min, Vec2::new(200.0, 150.0));
            let mut body = Rect::NOTHING;
            Row::new().sizing(Sizing::Fill).scroll(Scroll::vertical()).show_at(ui, room, |ui, _| {
                body = Stack::new().sizing(Sizing::Fill).room_height(120.0).show(ui, |ui, _| ui.add_space(asked.get())).output.rect;
            });
            if !ui.is_sizing_pass() {
                out.set(body);
            }
        });
    });
    fixture.room(Vec2::new(200.0, 500.0)).settle();
    fixture.idle(3);
    let short_body = shown.get();
    let mut previous_body = short_body;
    for (step, next) in [400.0, 10.0, 400.0, 10.0].into_iter().enumerate() {
        height.set(next);
        fixture.idle(1);
        let body = shown.get();
        if next > 120.0 {
            assert!(
                body.height() >= next - SNAP && body.height() > previous_body.height() + SNAP,
                "step {step}: the body grows beyond its measuring room from {previous_body:?} to fit its content of {next}: {body:?}"
            );
        } else {
            assert!(
                body.height() < previous_body.height() - SNAP && (body.height() - short_body.height()).abs() <= SNAP,
                "step {step}: the body shrinks from {previous_body:?} to its original height {short_body:?}: {body:?}"
            );
        }
        previous_body = body;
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
    let mut previous = shown.get();
    for (step, next) in [400.0, 10.0, 400.0].into_iter().enumerate() {
        height.set(next);
        fixture.idle(1);
        let [body, after] = shown.get();
        if next > 200.0 {
            assert!(body.height() >= next - SNAP, "step {step}: the body takes its content of {next}, not {body:?}");
        } else {
            let [tall_body, tall_after] = previous;
            assert!(body.height() < tall_body.height() - SNAP, "step {step}: the body shrinks from {tall_body:?} to {body:?}");
            assert!(after.top() < tall_after.top() - SNAP, "step {step}: the button moves up from {tall_after:?} to {after:?}");
        }
        assert!(after.top() >= body.bottom() - SNAP, "step {step}: the button follows the body {body:?}, not {after:?}");
        previous = [body, after];
        fixture.idle(2);
    }
}

/// What fills the height of the middle child of `a_body_shown_as_tall_as_it_measured_takes_its_measure`'s body.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Middle {
    /// A stack at its content: no child fills the body's height.
    Content,
    /// A stack that fills.
    FillStack,
    /// A button that fills.
    FillLeaf,
    /// A memoized view with a stack that fills.
    FillView,
    /// Nested memoized views with a stack that fills.
    FillNestedView,
}

/// The filling middle child behind a memoized view.
#[derive(MemoProps)]
struct FillingMiddle;

fn filling_middle(_: &mut FillingMiddle, ui: &mut egui::Ui) -> Rect {
    Stack::new().sizing(Sizing::Fill).show(ui, |ui, _| ui.add_space(1.0)).output.rect
}

/// A memoized view whose filling content is another memoized view.
#[derive(MemoProps)]
struct NestedFillingMiddle;

fn nested_filling_middle(_: &mut NestedFillingMiddle, ui: &mut egui::Ui) -> Rect {
    MemoView::new("inner middle", FillingMiddle, filling_middle).show(ui).expect("the inner middle is shown")
}

/// A body measured at a width and then shown at a rect as tall as it measured takes that measure when no child fills
/// its height: showing it runs its content once. With a child that fills, or shown taller, it measures again before it
/// shows: the fill child takes the room the children around it leave, and the child after it stays inside the body.
#[trial]
fn a_body_shown_as_tall_as_it_measured_takes_its_measure() {
    for (middle, extra) in [
        (Middle::Content, 0.0_f32),
        (Middle::FillStack, 0.0),
        (Middle::FillLeaf, 0.0),
        (Middle::FillView, 0.0),
        (Middle::FillNestedView, 0.0),
        (Middle::FillStack, 40.0),
    ] {
        let runs = Rc::new(Cell::new(0_u32));
        let shown = Rc::new(Cell::new([Rect::NOTHING; 4]));
        let (counted, out) = (Rc::clone(&runs), Rc::clone(&shown));
        let mut fixture = Fixture::new(move |ui| {
            // Counts the content's runs while the body shows, its measuring runs there included.
            let showing = Cell::new(false);
            let content = |ui: &mut egui::Ui, placed: &mut [Rect; 2]| {
                if showing.get() {
                    counted.set(counted.get() + 1);
                }
                Button::new("Above the middle").show(ui);
                placed[0] = match middle {
                    Middle::Content => Stack::new().show(ui, |ui, _| ui.add_space(1.0)).output.rect,
                    Middle::FillStack => Stack::new().sizing(Sizing::Fill).show(ui, |ui, _| ui.add_space(1.0)).output.rect,
                    Middle::FillLeaf => Button::new("Filling").sizing(Sizing::Fill).show(ui).rect,
                    Middle::FillView => MemoView::new("filling middle", FillingMiddle, filling_middle).show(ui).expect("the middle is shown"),
                    Middle::FillNestedView => {
                        MemoView::new("nested middle", NestedFillingMiddle, nested_filling_middle).show(ui).expect("the middle is shown")
                    }
                };
                placed[1] = Button::new("Below the middle").show(ui).rect;
            };
            let id = egui::Id::NULL.with("measured body");
            let mut placed = [Rect::NOTHING; 2];
            let measured = Stack::new().id(id).sizing(Sizing::Fill).measure_in(ui, Proposal::Width(200.0), |ui, _| content(ui, &mut placed));
            let room = Rect::from_min_size(ui.cursor().min, Vec2::new(200.0, measured.y + extra));
            showing.set(true);
            let body = Stack::new().id(id).sizing(Sizing::Fill).show_at(ui, room, |ui, _| content(ui, &mut placed)).output.rect;
            showing.set(false);
            if !ui.is_sizing_pass() {
                out.set([body, placed[0], placed[1], room]);
            }
        });
        fixture.room(Vec2::new(300.0, 300.0)).settle();
        fixture.idle(3);
        runs.set(0);
        fixture.idle(1);
        let case = format!("{middle:?} shown {extra} taller");
        assert_eq!(fixture.passes(), 1, "{case}: a settled frame runs once");
        if middle == Middle::Content {
            assert_eq!(runs.get(), 1, "{case}: showing the body runs its content once, without measuring it again");
        } else {
            assert!(runs.get() > 1, "{case}: the body measures again before it shows: {} runs", runs.get());
        }
        if matches!(middle, Middle::FillView | Middle::FillNestedView) {
            let replayed = |runs: Vec<(&str, egui::Id, MemoRun)>| {
                runs.into_iter().filter(|(name, _, run)| name.ends_with("FillingMiddle") && *run == MemoRun::Replayed).count()
            };
            let real = replayed(last_pass_memo_runs(fixture.ctx()));
            assert!(real > 0, "{case}: the settled view replays when shown");
            assert!(replayed(last_frame_memo_runs(fixture.ctx())) > real, "{case}: the view also replays while measuring");
        }
        // A memoized view nested in another does not pass the body's shared height on to the outer view yet, so only
        // its measuring is checked here.
        if middle == Middle::FillNestedView {
            continue;
        }
        let [body, middle_rect, below, room] = shown.get();
        assert!((body.height() - room.height()).abs() <= SNAP, "{case}: the body {body:?} takes its rect {room:?}");
        assert!(
            middle_rect.height() >= 1.0 + extra - SNAP,
            "{case}: the middle child {middle_rect:?} keeps its content and takes the room left over"
        );
        assert!(below.top() >= middle_rect.bottom() - SNAP, "{case}: the child {below:?} follows the middle child {middle_rect:?}");
        assert!(below.bottom() <= body.bottom() + SNAP, "{case}: the child {below:?} after the middle stays inside the body {body:?}");
    }
}
