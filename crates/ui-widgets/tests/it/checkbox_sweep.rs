//! Dragging a checkbox sets the related controls the pointer crosses.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, MemoProps, MemoView, Props as _, Role, Show as _, ShowContainer as _, Tracked, bind_tracked};
use craft_ui::form::Field;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Fixture, in_audit_run, pointer, trial};
use egui::{Area, Id, LayerId, Order, Pos2, Rect, emath::TSTransform};

/// How a sibling leaves a sweep in the pass a drag crosses it.
#[derive(Clone, Copy, Debug)]
enum Leaving {
    /// Disabled before the crossing pass.
    Disabled,
    /// Clipped away before the crossing pass, so no part of it shows.
    Hidden,
    /// Laid out lower in the crossing pass, away from the drag.
    Moved,
    /// Left out of the layout in the crossing pass.
    Removed,
}

#[trial]
fn a_checkbox_sweep_keeps_its_group_and_skips_disabled_boxes() {
    let values = Rc::new(RefCell::new([true, false, true, true, true]));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut values = shown.borrow_mut();
        Stack::new().show(ui, |ui, _| {
            for (index, label) in ["Above", "Already clear", "Disabled", "Start"].into_iter().enumerate() {
                Checkbox::new(Bind::bound(&mut values[index])).label(label).enabled(index != 2).show(ui);
            }
        });
        Stack::new().show(ui, |ui, _| {
            Checkbox::new(Bind::bound(&mut values[4])).label("Other group").show(ui);
        });
    });
    fixture.settle();
    let above = fixture.by_label("Above").expect("above");
    let start = fixture.by_label("Start").expect("start");
    let other = fixture.by_label("Other group").expect("other group");
    fixture.press(&start);
    fixture.frame(vec![pointer::moved(above.center())]);
    fixture.release(&other);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [false, false, true, false, true]);
}

/// Check boxes that each stand in a labeled row of their own belong with the rows beside them, whether the box is the
/// row's control or stands in a stack or a line inside it. A row in another layout and a disabled row take nothing.
#[trial]
fn a_checkbox_sweep_crosses_the_labeled_rows_of_one_layout() {
    let values = Rc::new(RefCell::new([false; 7]));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let [start, disabled, direct, stacked, lined, plain, other] = &mut *shown.borrow_mut();
        Stack::new().show(ui, |ui, _| {
            Field::new("Start").show(ui, |ui, _| {
                Checkbox::new(Bind::bound(start)).show(ui);
            });
            Field::new("Disabled").enabled(false).show(ui, |ui, _| {
                Checkbox::new(Bind::bound(disabled)).show(ui);
            });
            Checkbox::new(Bind::bound(direct)).label("Direct").show(ui);
            Field::new("Stacked").show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    Checkbox::new(Bind::bound(stacked)).show(ui);
                });
            });
            Field::new("In a row").show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    Checkbox::new(Bind::bound(lined)).show(ui);
                });
            });
            Field::new("Plain").show(ui, |ui, _| {
                Checkbox::new(Bind::bound(plain)).show(ui);
            });
        });
        Stack::new().show(ui, |ui, _| {
            Field::new("Other layout").show(ui, |ui, _| {
                Checkbox::new(Bind::bound(other)).show(ui);
            });
        });
    });
    fixture.settle();
    let boxes = fixture.by_role(Role::CHECK_BOX);
    let (start, other) = (boxes.first().expect("the first row's box"), boxes.last().expect("the other layout's box"));
    fixture.press(start);
    // The boxes stand after labels of their own widths, so the drag goes through each.
    for target in &boxes[1..] {
        fixture.frame(vec![pointer::moved(target.center())]);
    }
    fixture.release(other);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [true, false, true, true, true, true, false], "the enabled rows of the first layout take the first box's value");
}

/// With `toggle_sweep`, the check boxes of the container's nested stacks take one drag; without it each stack keeps
/// its own.
#[trial]
fn a_checkbox_sweep_crosses_nested_stacks_only_under_a_container_that_asks() {
    for asks in [false, true] {
        let values = Rc::new(RefCell::new([false; 2]));
        let shown = values.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut values = shown.borrow_mut();
            let group = Stack::new();
            let group = if asks { group.toggle_sweep() } else { group };
            group.show(ui, |ui, _| {
                for (value, label) in values.iter_mut().zip(["First", "Second"]) {
                    Stack::new().id_salt(label).show(ui, |ui, _| {
                        Checkbox::new(Bind::bound(value)).label(label).show(ui);
                    });
                }
            });
        });
        fixture.settle();
        let first = fixture.by_label("First").expect("first");
        let second = fixture.by_label("Second").expect("second");
        fixture.press(&first);
        fixture.frame(vec![pointer::moved(second.center())]);
        fixture.release(&second);
        fixture.idle(2);
        assert_eq!(*values.borrow(), [asks; 2], "a drag between two nested stacks (toggle_sweep: {asks})");
    }
}

thread_local! {
    static MIDDLE_RUNS: Cell<usize> = const { Cell::new(0) };
    static OUTER_RUNS: Cell<usize> = const { Cell::new(0) };
}

#[derive(MemoProps)]
struct MemoCheckbox<'a> {
    value: Bind<'a, bool>,
    label: &'static str,
}

fn memo_checkbox(props: &mut MemoCheckbox<'_>, ui: &mut egui::Ui) {
    // An audit run is the replay audit's, not the pass's: the trials count none.
    if props.label == "Middle" && !in_audit_run(ui.ctx()) {
        MIDDLE_RUNS.with(|runs| runs.set(runs.get() + 1));
    }
    Checkbox::new(props.value.reborrowed()).label(props.label).show(ui);
}

#[trial]
fn a_checkbox_sweep_crosses_memoized_views_in_one_move() {
    let values = Rc::new(RefCell::new([false; 3].map(Tracked::new)));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().toggle_sweep().show(ui, |ui, _| {
            for (value, label) in shown.borrow_mut().iter_mut().zip(["First", "Middle", "Last"]) {
                MemoView::new(label, MemoCheckbox { value: bind_tracked!(value), label }, memo_checkbox).show(ui);
            }
        });
    });
    MIDDLE_RUNS.with(|runs| runs.set(0));
    fixture.settle();
    let runs = MIDDLE_RUNS.with(Cell::get);
    assert!(runs > 0, "the middle view ran to show its checkbox");
    fixture.idle(2);
    assert_eq!(MIDDLE_RUNS.with(Cell::get), runs, "the middle view replays while idle");

    let first = fixture.by_label("First").expect("first");
    let middle = fixture.by_label("Middle").expect("middle");
    let last = fixture.by_label("Last").expect("last");
    assert!(!middle.rect.contains(first.center()) && !middle.rect.contains(last.center()));
    fixture.press(&first);
    fixture.frame(vec![pointer::moved(last.center())]);
    assert!(*values.borrow()[1], "the middle checkbox is set during the move");
    fixture.release(&last);
    fixture.idle(2);
    assert!(values.borrow().iter().all(|value| **value), "the sweep sets all three checkboxes, including the middle one");
}

/// A sweep runs the memoized views that hold a check box of its group, and leaves one of another group to its replay.
#[trial]
fn a_checkbox_sweep_leaves_a_memoized_view_of_another_group_to_its_replay() {
    let values = Rc::new(RefCell::new([false; 3].map(Tracked::new)));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let [first, last, other] = &mut *shown.borrow_mut();
        Stack::new().toggle_sweep().show(ui, |ui, _| {
            Checkbox::new(bind_tracked!(first)).label("First").show(ui);
            Checkbox::new(bind_tracked!(last)).label("Last").show(ui);
        });
        Stack::new().id_salt("other").toggle_sweep().show(ui, |ui, _| {
            MemoView::new("other", MemoCheckbox { value: bind_tracked!(other), label: "Middle" }, memo_checkbox).show(ui);
        });
    });
    MIDDLE_RUNS.with(|runs| runs.set(0));
    fixture.settle();
    fixture.idle(2);
    let first = fixture.by_label("First").expect("first");
    let last = fixture.by_label("Last").expect("last");
    fixture.press(&first);
    fixture.idle(2);
    let runs = MIDDLE_RUNS.with(Cell::get);
    assert!(runs > 0, "the view of the other group ran to show its checkbox");
    fixture.frame(vec![pointer::moved(last.center())]);
    fixture.idle(2);
    assert_eq!(MIDDLE_RUNS.with(Cell::get), runs, "the view of the other group replays during the sweep");
    fixture.release(&last);
    fixture.idle(2);
    assert_eq!(values.borrow().each_ref().map(|value| **value), [true, true, false], "the sweep sets its own group");
}

/// A memoized view whose check box is in the swept group replays in each pass whose motion does not cross the box, and
/// in each pass without motion.
#[trial]
fn a_checkbox_sweep_runs_a_memoized_view_of_its_group_only_when_it_crosses_the_box() {
    let values = Rc::new(RefCell::new([false; 4].map(Tracked::new)));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let [first, second, middle, last] = &mut *shown.borrow_mut();
        Stack::new().toggle_sweep().show(ui, |ui, _| {
            Checkbox::new(bind_tracked!(first)).label("First").show(ui);
            Checkbox::new(bind_tracked!(second)).label("Second").show(ui);
            MemoView::new("middle", MemoCheckbox { value: bind_tracked!(middle), label: "Middle" }, memo_checkbox).show(ui);
            Checkbox::new(bind_tracked!(last)).label("Last").show(ui);
        });
    });
    MIDDLE_RUNS.with(|runs| runs.set(0));
    fixture.settle();
    let first = fixture.by_label("First").expect("first");
    let second = fixture.by_label("Second").expect("second");
    let last = fixture.by_label("Last").expect("last");
    fixture.press(&first);
    fixture.idle(2);
    let runs = MIDDLE_RUNS.with(Cell::get);
    assert!(runs > 0, "the view ran to show its checkbox");
    fixture.frame(vec![pointer::moved(second.center())]);
    assert!(*values.borrow()[1], "the sweep of the view's group runs");
    assert_eq!(MIDDLE_RUNS.with(Cell::get), runs, "a move that crosses another box of the group replays the view");
    fixture.idle(3);
    assert_eq!(MIDDLE_RUNS.with(Cell::get), runs, "a held sweep without motion replays the view");
    fixture.frame(vec![pointer::moved(last.center())]);
    assert!(MIDDLE_RUNS.with(Cell::get) > runs, "the move that crosses the view's box runs it");
    fixture.release(&last);
    fixture.idle(2);
    assert!(values.borrow().iter().all(|value| **value), "the sweep sets every checkbox");
}

/// A memoized view that replays at another place takes the sweep that crosses its check box there, also when the view
/// around it ran at the new place while it replayed.
#[trial]
fn a_checkbox_sweep_crosses_a_memoized_view_at_the_place_it_replays_at() {
    for rerun_outer in [false, true] {
        let values = Rc::new(RefCell::new([false; 2].map(Tracked::new)));
        let (top, version) = (Rc::new(Cell::new(8.0_f32)), Rc::new(Cell::new(0_u32)));
        let (shown, region_top, outer_version) = (values.clone(), top.clone(), version.clone());
        let mut fixture = Fixture::new(move |ui| {
            let [middle, last] = &mut *shown.borrow_mut();
            // A region of one size, so its views keep their rooms when it moves.
            let region = Rect::from_min_size(Pos2::new(8.0, region_top.get()), egui::vec2(300.0, 90.0));
            in_region(ui, region, |ui| {
                Stack::new().toggle_sweep().show(ui, |ui, _| {
                    MemoView::new("outer", NestedMemoCheckbox { value: bind_tracked!(middle), version: outer_version.get() }, nested_memo_checkbox)
                        .show(ui);
                    Checkbox::new(bind_tracked!(last)).label("Last").show(ui);
                });
            });
        });
        fixture.settle();
        let before = fixture.by_label("Middle").expect("middle before the move").rect;
        MIDDLE_RUNS.with(|runs| runs.set(0));
        top.set(188.0);
        version.set(u32::from(rerun_outer));
        fixture.idle(2);
        assert_eq!(MIDDLE_RUNS.with(Cell::get), 0, "the view replays at its new place (outer rerun: {rerun_outer})");
        let middle = fixture.by_label("Middle").expect("middle after the move").rect;
        let last = fixture.by_label("Last").expect("last");
        // The drag ends above the box, clear of the place the view ran at.
        let end = egui::pos2(last.center().x, middle.top() - 20.0);
        assert!(end.y > before.bottom(), "the drag stays below the view's old place");
        fixture.press(&last);
        fixture.frame(vec![pointer::moved(end)]);
        assert!(*values.borrow()[0], "the move sets the checkbox at its new place (outer rerun: {rerun_outer})");
        fixture.frame(vec![pointer::release(end)]);
        fixture.idle(2);
        assert!(values.borrow().iter().all(|value| **value), "the sweep sets both checkboxes (outer rerun: {rerun_outer})");
    }
}

/// A memoized view shown under a stack that starts to ask for one sweep takes that sweep, though nothing else of the
/// view changed.
#[trial]
fn a_memoized_checkbox_joins_the_sweep_its_container_starts_to_ask_for() {
    let values = Rc::new(RefCell::new([false; 3].map(Tracked::new)));
    let asks = Rc::new(Cell::new(false));
    let (shown, asked) = (values.clone(), asks.clone());
    let mut fixture = Fixture::new(move |ui| {
        let [first, middle, last] = &mut *shown.borrow_mut();
        let group = Stack::new();
        let group = if asked.get() { group.toggle_sweep() } else { group };
        group.show(ui, |ui, _| {
            Checkbox::new(bind_tracked!(first)).label("First").show(ui);
            Stack::new().show(ui, |ui, _| {
                MemoView::new("middle", MemoCheckbox { value: bind_tracked!(middle), label: "Middle" }, memo_checkbox).show(ui);
            });
            Checkbox::new(bind_tracked!(last)).label("Last").show(ui);
        });
    });
    fixture.settle();
    asks.set(true);
    fixture.idle(2);
    let first = fixture.by_label("First").expect("first");
    let last = fixture.by_label("Last").expect("last");
    fixture.press(&first);
    fixture.frame(vec![pointer::moved(last.center())]);
    assert!(*values.borrow()[1], "the view's checkbox takes the sweep that crosses it");
    fixture.release(&last);
    fixture.idle(2);
    assert!(values.borrow().iter().all(|value| **value), "the sweep sets all three checkboxes");
}

#[derive(MemoProps)]
struct NestedMemoCheckbox<'a> {
    value: Bind<'a, bool>,
    version: u32,
}

fn nested_memo_checkbox(props: &mut NestedMemoCheckbox<'_>, ui: &mut egui::Ui) {
    if !in_audit_run(ui.ctx()) {
        OUTER_RUNS.with(|runs| runs.set(runs.get() + 1));
    }
    let _ = props.version;
    MemoView::new("inner", MemoCheckbox { value: props.value.reborrowed(), label: "Middle" }, memo_checkbox).show(ui);
}

#[trial]
fn a_checkbox_sweep_crosses_a_nested_memoized_view_in_one_move() {
    // The outer view must remember the inner toggle both when the inner view runs and when it replays.
    for rerun_outer in [false, true] {
        let values = Rc::new(RefCell::new([false; 3].map(Tracked::new)));
        let version = Rc::new(Cell::new(0_u32));
        let (shown, outer_version) = (values.clone(), version.clone());
        let mut fixture = Fixture::new(move |ui| {
            let [first, middle, last] = &mut *shown.borrow_mut();
            Stack::new().toggle_sweep().show(ui, |ui, _| {
                Checkbox::new(bind_tracked!(first)).label("First").show(ui);
                MemoView::new("outer", NestedMemoCheckbox { value: bind_tracked!(middle), version: outer_version.get() }, nested_memo_checkbox)
                    .show(ui);
                Checkbox::new(bind_tracked!(last)).label("Last").show(ui);
            });
        });
        MIDDLE_RUNS.with(|runs| runs.set(0));
        OUTER_RUNS.with(|runs| runs.set(0));
        fixture.settle();
        let runs = MIDDLE_RUNS.with(Cell::get);
        let outer_runs = OUTER_RUNS.with(Cell::get);
        assert!(runs > 0 && outer_runs > 0, "both views ran to show the checkbox");
        if rerun_outer {
            version.set(1);
            fixture.idle(2);
            assert!(OUTER_RUNS.with(Cell::get) > outer_runs, "the outer view ran again after its version changed");
            assert_eq!(MIDDLE_RUNS.with(Cell::get), runs, "the inner view replays when the outer view runs again");
        }
        let first = fixture.by_label("First").expect("first");
        let last = fixture.by_label("Last").expect("last");
        fixture.press(&first);
        fixture.frame(vec![pointer::moved(last.center())]);
        assert!(*values.borrow()[1], "the one move sets the nested checkbox (outer rerun: {rerun_outer})");
        fixture.release(&last);
        fixture.idle(2);
        assert!(values.borrow().iter().all(|value| **value), "the nested checkbox takes the sweep (outer rerun: {rerun_outer})");
    }
}

#[trial]
fn a_completed_checkbox_sweep_crosses_a_memoized_checkbox_before_the_next_press() {
    let values = Rc::new(RefCell::new([false; 3].map(Tracked::new)));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let [middle, owner, next] = &mut *shown.borrow_mut();
        Stack::new().toggle_sweep().show(ui, |ui, _| {
            Button::new("Above").show(ui);
            MemoView::new("middle", MemoCheckbox { value: bind_tracked!(middle), label: "Middle" }, memo_checkbox).show(ui);
            Checkbox::new(bind_tracked!(owner)).label("Owner").show(ui);
            Checkbox::new(bind_tracked!(next)).label("Next").show(ui);
        });
    });
    fixture.settle();
    let above = fixture.by_label("Above").expect("above");
    let middle = fixture.by_label("Middle").expect("middle");
    let owner = fixture.by_label("Owner").expect("owner");
    let next = fixture.by_label("Next").expect("next");
    // Cross the memoized box without ending the move or the next press inside its view.
    let end = egui::pos2(middle.center().x, above.center().y);
    fixture.press(&owner);
    fixture.frame(vec![pointer::moved(end), pointer::release(end), pointer::moved(next.center()), pointer::press(next.center())]);
    assert!(*values.borrow()[0], "the finished sweep sets the memoized box before the next press");
    assert!(*values.borrow()[1], "the finished sweep sets its owner");
    assert!(!*values.borrow()[2], "the next press has not set its box");
    fixture.release(&next);
    fixture.idle(2);
    assert!(values.borrow().iter().all(|value| **value), "the next click still sets its checkbox");
}

#[trial]
fn a_checkbox_drag_that_reaches_no_related_box_cancels_like_any_press_released_outside() {
    let values = Rc::new(RefCell::new([false; 2]));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut values = shown.borrow_mut();
        Stack::new().show(ui, |ui, _| {
            Checkbox::new(Bind::bound(&mut values[0])).label("Pressed").show(ui);
        });
        Stack::new().show(ui, |ui, _| {
            Checkbox::new(Bind::bound(&mut values[1])).label("Other group").show(ui);
        });
    });
    fixture.settle();
    let pressed = fixture.by_label("Pressed").expect("pressed");
    let other = fixture.by_label("Other group").expect("other group");
    fixture.press(&pressed);
    fixture.frame(vec![pointer::moved(other.center())]);
    fixture.release(&other);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [false, false], "a drag released away from the box, past no related box, changes nothing");

    fixture.click(&pressed);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [true, false], "the next click on the same box still toggles it");

    fixture.press(&pressed);
    fixture.frame(vec![pointer::moved(other.center())]);
    fixture.release(&pressed);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [false, false], "a drag that comes back and ends on its own box sets it");
}

#[trial]
fn a_checkbox_press_released_far_away_with_no_move_between_cancels() {
    let values = Rc::new(RefCell::new([false; 2]));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut values = shown.borrow_mut();
        Stack::new().show(ui, |ui, _| {
            Checkbox::new(Bind::bound(&mut values[0])).label("Pressed").show(ui);
        });
        Stack::new().show(ui, |ui, _| {
            Checkbox::new(Bind::bound(&mut values[1])).label("Other group").show(ui);
        });
    });
    fixture.settle();
    let pressed = fixture.by_label("Pressed").expect("pressed");
    let other = fixture.by_label("Other group").expect("other group");
    fixture.press(&pressed);
    fixture.release(&other);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [false, false], "the pointer jumped away before the button went up: no click and no sweep");
}

#[trial]
fn a_checkbox_that_becomes_enabled_during_a_sweep_and_is_crossed_engages_the_owner() {
    for released_with_the_move in [false, true] {
        let values = Rc::new(RefCell::new([false; 2]));
        let enabled = Rc::new(Cell::new(false));
        let (shown, sibling_enabled) = (values.clone(), enabled.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut values = shown.borrow_mut();
            Checkbox::new(Bind::bound(&mut values[0])).label("Owner").show(ui);
            Checkbox::new(Bind::bound(&mut values[1])).label("Sibling").enabled(sibling_enabled.get()).show(ui);
        });
        fixture.settle();
        let owner = fixture.by_label("Owner").expect("owner");
        // A disabled check box offers no action, so `by_label` would find the text of its label beside it, and a drag
        // there crosses no box. A sweep crosses a toggle by its box: the drag goes to the sibling's box.
        let sibling = fixture.by_role(Role::CHECK_BOX).get(1).expect("the sibling's box").center();
        fixture.press(&owner);
        enabled.set(true);
        if released_with_the_move {
            fixture.frame(vec![pointer::moved(sibling), pointer::release(sibling)]);
        } else {
            fixture.frame(vec![pointer::moved(sibling)]);
            fixture.frame(vec![pointer::release(sibling)]);
        }
        fixture.idle(2);
        assert_eq!(
            *values.borrow(),
            [true, true],
            "the sibling enabled during the press takes the sweep, so its owner does too (released with the move: {released_with_the_move})"
        );
    }
}

#[trial]
fn a_checkbox_sweep_held_over_a_crossed_box_sets_the_box_before_it() {
    let values = Rc::new(RefCell::new([false; 2]));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut values = shown.borrow_mut();
        for (value, label) in values.iter_mut().zip(["Owner", "Crossed"]) {
            Checkbox::new(Bind::bound(value)).label(label).show(ui);
        }
    });
    fixture.settle();
    let owner = fixture.by_label("Owner").expect("owner");
    let crossed = fixture.by_label("Crossed").expect("crossed").center();

    fixture.press(&owner);
    fixture.frame(vec![pointer::moved(crossed)]);
    fixture.settle();
    assert_eq!(
        *values.borrow(),
        [true, true],
        "the drag pauses over the crossed box with the button still held, and the box drawn before it takes the value in the pass the sweep asks for"
    );

    fixture.release_at(crossed);
    fixture.settle();
    assert_eq!(*values.borrow(), [true, true], "a release over the crossed box leaves both boxes set");
}

#[trial]
fn a_checkbox_sibling_that_leaves_the_sweep_in_the_crossing_pass_does_not_engage_its_owner() {
    for leaving in [Leaving::Disabled, Leaving::Hidden, Leaving::Moved, Leaving::Removed] {
        let values = Rc::new(RefCell::new([false; 2]));
        let left = Rc::new(Cell::new(false));
        let (shown, left_before_the_crossing) = (values.clone(), left.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut values = shown.borrow_mut();
            Checkbox::new(Bind::bound(&mut values[0])).label("Owner").show(ui);
            let left = left_before_the_crossing.get();
            match leaving {
                Leaving::Disabled => {
                    Checkbox::new(Bind::bound(&mut values[1])).label("Sibling").enabled(!left).show(ui);
                }
                Leaving::Hidden => {
                    let clip = ui.clip_rect();
                    ui.set_clip_rect(if left { Rect::from_min_max(clip.min, clip.min) } else { clip });
                    Checkbox::new(Bind::bound(&mut values[1])).label("Sibling").show(ui);
                    ui.set_clip_rect(clip);
                }
                Leaving::Moved => {
                    if left {
                        ui.add_space(80.0);
                    }
                    Checkbox::new(Bind::bound(&mut values[1])).label("Sibling").show(ui);
                }
                Leaving::Removed => {
                    if !left {
                        Checkbox::new(Bind::bound(&mut values[1])).label("Sibling").show(ui);
                    }
                }
            }
        });
        fixture.settle();
        let owner = fixture.by_label("Owner").expect("owner");
        // The drag crosses the sibling by its box: a disabled box offers no action, so `by_label` would find the text
        // of its label beside it. The press on the owner goes up there, off the owner.
        let sibling = fixture.by_role(Role::CHECK_BOX).get(1).expect("the sibling's box").center();
        fixture.press(&owner);
        left.set(true);
        fixture.frame(vec![pointer::moved(sibling), pointer::release(sibling)]);
        fixture.idle(2);
        assert_eq!(
            *values.borrow(),
            [false, false],
            "a sibling the crossing pass leaves takes no sweep, so the press is one released outside the owner and neither box changes (leaving: {leaving:?})"
        );
    }
}

#[trial]
fn a_checkbox_sweep_includes_the_release_position() {
    let values = Rc::new(RefCell::new([false, false, false]));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut values = shown.borrow_mut();
        for (value, label) in values.iter_mut().zip(["First", "Middle", "Last"]) {
            Checkbox::new(Bind::bound(value)).label(label).show(ui);
        }
    });
    fixture.settle();
    let first = fixture.by_label("First").expect("first");
    let last = fixture.by_label("Last").expect("last");
    fixture.press(&last);
    fixture.release(&first);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [true, true, true]);
}

#[trial]
fn a_completed_checkbox_sweep_replays_before_the_next_press() {
    let values = Rc::new(RefCell::new([false; 3]));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut values = shown.borrow_mut();
        for (value, label) in values.iter_mut().zip(["Earlier sibling", "Sweep start", "Next checkbox"]) {
            Checkbox::new(Bind::bound(value)).label(label).show(ui);
        }
    });
    fixture.settle();
    let earlier = fixture.by_label("Earlier sibling").expect("earlier").center();
    let start = fixture.by_label("Sweep start").expect("start").center();
    let next = fixture.by_label("Next checkbox").expect("next").center();

    fixture.frame(vec![pointer::moved(start)]);
    fixture.frame(vec![pointer::press(start), pointer::moved(earlier), pointer::release(earlier)]);
    assert_eq!(*values.borrow(), [false; 3], "the first frame only delivers the press");
    fixture.frame(vec![pointer::moved(next), pointer::press(next)]);
    assert_eq!(*values.borrow(), [true, true, false], "the completed sweep edits the earlier sibling even as the next press starts");
    fixture.frame(vec![pointer::release(next)]);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [true, true, true], "the next click still toggles its own checkbox");
}

#[trial]
fn a_completed_checkbox_sweep_that_crossed_a_box_below_its_owner_still_sets_the_owner() {
    let values = Rc::new(RefCell::new([false; 3]));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut values = shown.borrow_mut();
        for (value, label) in values.iter_mut().zip(["Sweep start", "Crossed checkbox", "Next checkbox"]) {
            Checkbox::new(Bind::bound(value)).label(label).show(ui);
        }
    });
    fixture.settle();
    let start = fixture.by_label("Sweep start").expect("start").center();
    let crossed = fixture.by_label("Crossed checkbox").expect("crossed").center();
    let next = fixture.by_label("Next checkbox").expect("next").center();

    fixture.frame(vec![pointer::moved(start)]);
    fixture.frame(vec![pointer::press(start), pointer::moved(crossed), pointer::release(crossed)]);
    fixture.frame(vec![pointer::moved(next), pointer::press(next)]);
    assert_eq!(*values.borrow(), [true, true, false], "a sweep that finishes as the next press starts still sets the box it began on");
    fixture.frame(vec![pointer::release(next)]);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [true, true, true], "the next click still toggles its own checkbox");
}

#[trial]
fn a_completed_checkbox_sweep_taken_after_its_owner_asked_still_sets_the_owner() {
    let values = Rc::new(RefCell::new([false; 3]));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut values = shown.borrow_mut();
        for (value, label) in values.iter_mut().zip(["Owner", "Crossed checkbox", "Next checkbox"]) {
            Checkbox::new(Bind::bound(value)).label(label).show(ui);
        }
    });
    fixture.settle();
    let owner = fixture.by_label("Owner").expect("owner");
    let crossed = fixture.by_label("Crossed checkbox").expect("crossed").center();
    let next = fixture.by_label("Next checkbox").expect("next").center();

    fixture.press(&owner);
    // The crossing move, the release over the crossed box and the next press reach the sweep in one batch, so it finishes
    // before either box it passed has taken its value: the owner asks first, and the crossed box takes it after.
    fixture.frame(vec![pointer::moved(crossed), pointer::release(crossed), pointer::moved(next), pointer::press(next)]);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [true, true, false], "the owner, drawn before the box it crossed, takes the value that box took");
    fixture.frame(vec![pointer::release(next)]);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [true, true, true], "the next click still toggles its own checkbox");
}

#[trial]
fn a_completed_checkbox_sweep_allows_an_immediate_click_on_its_owner() {
    for batched_click in [false, true] {
        let values = Rc::new(RefCell::new([false; 2]));
        let shown = values.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut values = shown.borrow_mut();
            for (value, label) in values.iter_mut().zip(["Crossed checkbox", "Sweep owner"]) {
                Checkbox::new(Bind::bound(value)).label(label).show(ui);
            }
        });
        fixture.settle();
        let crossed = fixture.by_label("Crossed checkbox").expect("crossed").center();
        let owner = fixture.by_label("Sweep owner").expect("owner").center();

        fixture.frame(vec![pointer::moved(owner)]);
        fixture.frame(vec![pointer::press(owner), pointer::moved(crossed), pointer::release(crossed)]);
        let mut click = vec![pointer::moved(owner), pointer::press(owner)];
        if batched_click {
            click.push(pointer::release(owner));
        }
        fixture.frame(click);
        if !batched_click {
            fixture.frame(vec![pointer::release(owner)]);
        }
        fixture.idle(2);
        assert_eq!(*values.borrow(), [true, false], "the next click toggles the same owner (batched: {batched_click})");
    }
}

#[trial]
fn a_checkbox_sweep_uses_an_exposed_sliver_but_skips_covered_and_clipped_boxes() {
    let values = Rc::new(RefCell::new([false; 5]));
    let shown = values.clone();
    let covers = Rc::new(RefCell::new(Vec::<Rect>::new()));
    let overlays = covers.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut values = shown.borrow_mut();
        let clip = ui.clip_rect();
        for (i, (value, label)) in values.iter_mut().zip(["Start", "Sliver", "Covered", "Clipped", "End"]).enumerate() {
            if i == 3 {
                ui.set_clip_rect(Rect::from_min_max(clip.min, clip.min));
            }
            Checkbox::new(Bind::bound(value)).label(label).show(ui);
            ui.set_clip_rect(clip);
        }
        for (i, rect) in overlays.borrow().iter().enumerate() {
            let id = Id::unique(("checkbox-sweep-cover", i));
            let pos = Pos2::new(rect.min.x.floor(), rect.min.y.floor());
            ui.ctx().set_transform_layer(LayerId::new(Order::Foreground, id), TSTransform::from_translation(rect.min - pos));
            Area::new(id).order(Order::Foreground).fixed_pos(pos).default_size(rect.size()).show(ui.ctx(), |ui| {
                ui.set_min_size(rect.size());
            });
        }
    });
    fixture.settle();
    let start = fixture.by_label("Start").expect("start");
    let sliver = fixture.by_label("Sliver").expect("sliver").rect;
    let covered = fixture.by_label("Covered").expect("covered").rect;
    let end = fixture.by_label("End").expect("end");
    let edge = sliver.top() + 2.2;
    let x = start.center().x;
    *covers.borrow_mut() = vec![
        Rect::from_min_max(Pos2::new(x - 12.0, sliver.top() - 1.0), Pos2::new(x + 12.0, edge)),
        Rect::from_min_max(Pos2::new(x - 12.0, edge + 0.15), Pos2::new(x + 12.0, sliver.bottom() + 1.0)),
        Rect::from_min_max(Pos2::new(x - 12.0, covered.top() - 1.0), Pos2::new(x + 12.0, covered.bottom() + 1.0)),
    ];
    fixture.settle();
    fixture.press(&start);
    fixture.frame(vec![pointer::moved(Pos2::new(x, end.center().y))]);
    fixture.release(&end);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [true, true, false, false, true]);
}
