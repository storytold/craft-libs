//! `request_on_open`: where a scope opens when its body asks for the focus in the pass it opens in.

use craft_behavior::{DocKey, Input};
use craft_ui::runtime::focus::{FocusPolicy, FocusTarget, KeyUse, request_on_open};
use craft_ui::testing::focus::{Stop, egui_focused, named_id, pop_scope, push_scope, register_doc, register_stop, widget};
use craft_ui::testing::{Frames, trial};
use egui::{Id, Ui};
use std::cell::Cell;

fn control(ui: &mut Ui, name: &str) {
    widget(ui, named_id(name));
    register_stop(ui.ctx(), Stop::new(named_id(name), KeyUse::of(Input::Pointer)));
}

fn dialog(ui: &mut Ui, name: &str, body: impl FnOnce(&mut Ui)) {
    push_scope(ui.ctx(), named_id(name), FocusPolicy::DIALOG, None);
    body(ui);
    pop_scope(ui.ctx());
}

/// The stop focused two frames after the one in which `show` first runs, told `true` in that frame only.
fn opened_on(show: impl Fn(&mut Ui, bool)) -> Option<Id> {
    let mut frames = Frames::new();
    let opening = Cell::new(true);
    let mut run = |ui: &mut Ui| show(ui, opening.get());
    frames.frame(Vec::new(), |_: &mut Ui| {});
    frames.frame(Vec::new(), &mut run);
    opening.set(false);
    frames.idle(2, &mut run);
    egui_focused(&frames.ctx)
}

/// Asks for `name` in the opening frame.
fn ask(ui: &Ui, opening: bool, name: &str) {
    if opening {
        request_on_open(ui.ctx(), FocusTarget::Id(named_id(name)));
    }
}

/// The stop the body asks for wins over the scope's first one, whether it registers before the request or after it; a
/// target that registers no stop, and a stop outside the scope, leave the scope its initial focus.
#[trial]
fn a_scope_opens_on_the_stop_its_body_asks_for_or_on_its_initial_one() {
    let after = opened_on(|ui, opening| {
        dialog(ui, "dialog", |ui| {
            control(ui, "first");
            control(ui, "second");
            ask(ui, opening, "second");
        });
    });
    assert_eq!(after, Some(named_id("second")), "a stop registered before the request");
    let before = opened_on(|ui, opening| {
        dialog(ui, "dialog", |ui| {
            ask(ui, opening, "second");
            control(ui, "first");
            control(ui, "second");
        });
    });
    assert_eq!(before, Some(named_id("second")), "a stop that registers after the request");
    let missing = opened_on(|ui, opening| {
        dialog(ui, "dialog", |ui| {
            control(ui, "first");
            ask(ui, opening, "missing");
            control(ui, "second");
        });
    });
    assert_eq!(missing, Some(named_id("first")), "a target that registers no stop");
    let outside = opened_on(|ui, opening| {
        control(ui, "outside");
        dialog(ui, "dialog", |ui| {
            control(ui, "first");
            ask(ui, opening, "outside");
        });
    });
    assert_eq!(outside, Some(named_id("first")), "a stop behind the dialog");
}

/// Scopes that open in one pass: every scope around the request leaves the focus where it went, and a scope the request
/// was not made in takes its own initial focus.
#[trial]
fn only_the_scopes_around_a_request_give_way_to_it() {
    let inner = opened_on(|ui, opening| {
        dialog(ui, "outer", |ui| {
            control(ui, "first");
            dialog(ui, "inner", |ui| {
                control(ui, "inner first");
                control(ui, "inner second");
                ask(ui, opening, "inner second");
            });
            control(ui, "last");
        });
    });
    assert_eq!(inner, Some(named_id("inner second")), "asked for in the inner scope, neither moves it");
    let outer = opened_on(|ui, opening| {
        dialog(ui, "outer", |ui| {
            control(ui, "first");
            control(ui, "second");
            ask(ui, opening, "second");
            dialog(ui, "inner", |ui| control(ui, "inner first"));
        });
    });
    assert_eq!(outer, Some(named_id("inner first")), "a scope that opens after the request opens as usual");
    // A second dialog, in the same pass and in a later frame.
    for later in [false, true] {
        let second = opened_on(|ui, opening| {
            dialog(ui, "one", |ui| {
                control(ui, "first");
                control(ui, "second");
                ask(ui, opening, "second");
            });
            if !(later && opening) {
                dialog(ui, "two", |ui| {
                    control(ui, "two first");
                    control(ui, "two second");
                });
            }
        });
        assert_eq!(second, Some(named_id("two first")), "the second dialog opens on its own first stop, later: {later}");
    }
}

/// A target that is no stop of the scope leaves it its initial focus also when a scope inside took the focus, before the
/// request or after it: that focus is not what the body asked for. A document key is a target like any other once a
/// component has it.
#[trial]
fn a_target_that_is_no_stop_of_the_scope_leaves_its_initial_focus_to_it() {
    const NOWHERE: DocKey = DocKey::new("focus-on-open.nowhere");
    const SECOND: DocKey = DocKey::new("focus-on-open.second");
    let opened = |target: FocusTarget, inner_first: bool| {
        opened_on(move |ui, opening| {
            let request = |ui: &Ui| {
                if opening {
                    request_on_open(ui.ctx(), target);
                }
            };
            control(ui, "outside");
            dialog(ui, "outer", |ui| {
                control(ui, "first");
                control(ui, "second");
                register_doc(ui.ctx(), SECOND, named_id("second"));
                if !inner_first {
                    request(ui);
                }
                dialog(ui, "inner", |ui| control(ui, "inner first"));
                if inner_first {
                    request(ui);
                }
            });
        })
    };
    for inner_first in [false, true] {
        for target in [FocusTarget::Doc(NOWHERE), FocusTarget::Id(named_id("missing")), FocusTarget::Id(named_id("outside"))] {
            assert_eq!(opened(target, inner_first), Some(named_id("first")), "{target:?}, inner scope first: {inner_first}");
        }
    }
    for target in [FocusTarget::Doc(SECOND), FocusTarget::Id(named_id("second"))] {
        assert_eq!(opened(target, true), Some(named_id("second")), "{target:?}");
    }
}

/// A pass egui discards takes nothing from the request: the frame the scope opens in may run twice.
#[trial]
fn a_request_holds_through_an_opening_frame_of_two_passes() {
    let passes = Cell::new(0);
    let opened = opened_on(|ui, opening| {
        if opening {
            passes.set(passes.get() + 1);
            if ui.ctx().current_pass_index() == 0 {
                ui.ctx().request_discard("the opening frame runs twice");
            }
        }
        dialog(ui, "dialog", |ui| {
            control(ui, "first");
            control(ui, "second");
            ask(ui, opening, "second");
        });
    });
    assert_eq!(passes.get(), 2, "premise: the opening frame ran twice");
    assert_eq!(opened, Some(named_id("second")));
}
