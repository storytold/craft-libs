//! Where focus goes when a dialog opens: one with no text field and no default stop, and one with a field under the
//! root's `DialogFocus`.

use super::{control, focused, id, tap};
use craft_behavior::{Input, NavShape, Roving};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::focus::{DialogFocus, FocusPolicy, Initial, KeyUse};
use craft_ui::testing::focus::{Group, Stop, begin_body, egui_focused, end_body, pop_scope, push_scope, register_group, register_stop, widget};
use craft_ui::testing::{Fixture, Frames, trial};
use craft_ui::text::TextField;
use egui::{Key, Modifiers, Ui};
use std::cell::Cell;
use std::rc::Rc;

/// The stop a dialog with no field and no default stop focuses when it opens: `body` names its body's stops, `end`
/// the stops after its body (an end region's and a footer's buttons). A name starting with "text" is read-only text
/// that only a press focuses, and one starting with "row" is a child of a collection's row.
fn opens_on(body: &[&str], end: &[&str]) -> Option<egui::Id> {
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        push_scope(ui.ctx(), id("dialog"), FocusPolicy::DIALOG, None);
        begin_body(ui.ctx());
        for name in body {
            if name.starts_with("text") {
                widget(ui, id(name));
                register_stop(ui.ctx(), Stop::new(id(name), KeyUse::of(Input::Text)).press_only());
            } else if name.starts_with("row") {
                widget(ui, id(name));
                register_stop(ui.ctx(), Stop::new(id(name), KeyUse::of(Input::Pointer)).in_group(id("row")));
                register_group(ui.ctx(), Group::new(id("row"), Roving::new(NavShape::Flat)).row(id("rows")));
            } else {
                control(ui, name);
            }
        }
        end_body(ui.ctx());
        for name in end {
            control(ui, name);
        }
        pop_scope(ui.ctx());
    };
    frames.idle(3, &mut show);
    focused(&frames.ctx)
}

/// A dialog with no field and no default stop opens on the first body stop that Tab reaches, past read-only text, and
/// leaves the buttons after its body unfocused when the body has none, so Enter answers nothing nobody chose.
#[trial]
fn a_dialog_with_no_field_or_default_opens_on_its_first_reachable_body_stop() {
    assert_eq!(opens_on(&["list", "new"], &["close"]), Some(id("list")), "the body's first stop takes the focus");
    assert_eq!(opens_on(&["text", "list"], &["close"]), Some(id("list")), "read-only text that Tab passes over does not");
    assert_eq!(opens_on(&["row child", "list"], &["close"]), Some(id("list")), "nor does a row's child, which Tab passes over");
    assert_eq!(opens_on(&[], &["action", "close"]), None, "with nothing in the body, no button after it takes the focus");
}

/// Shows a dialog with `initial` holding a button, a text field and a footer button under a root whose dialogs open as
/// `dialog_focus` says; returns the frames, the dialog and the stop focused once it has opened.
fn field_dialog(dialog_focus: DialogFocus, initial: Initial) -> (Frames, impl FnMut(&mut Ui), Option<egui::Id>) {
    let mut frames = Frames::new();
    let mut root = RootEnv::default();
    root.dialog_focus = dialog_focus;
    frames.root(root);
    let show = move |ui: &mut Ui| {
        push_scope(ui.ctx(), id("dialog"), FocusPolicy::DIALOG.initial(initial), None);
        begin_body(ui.ctx());
        control(ui, "browse");
        widget(ui, id("name"));
        register_stop(ui.ctx(), Stop::new(id("name"), KeyUse::of(Input::Text)).text());
        end_body(ui.ctx());
        control(ui, "ok");
        pop_scope(ui.ctx());
    };
    let mut show = show;
    frames.idle(3, &mut show);
    let opened = focused(&frames.ctx);
    (frames, show, opened)
}

/// Under `DialogFocus::Unfocused` a dialog with the default first focus opens with nothing focused, and the first Tab
/// enters it at its first stop, so the keyboard still reaches every control. A dialog that asks for its field
/// (`Initial::Field`) takes it whatever the root says, and the default root keeps the first-field focus.
#[trial]
fn an_unfocused_root_opens_dialogs_on_nothing_and_tab_enters_them() {
    let (mut frames, mut show, opened) = field_dialog(DialogFocus::Unfocused, Initial::FirstField);
    assert_eq!(opened, None, "the dialog opens with no stop focused");
    tap(&mut frames, Key::Tab, Modifiers::NONE, &mut show);
    assert_eq!(focused(&frames.ctx), Some(id("browse")), "the first Tab enters the dialog at its first stop");
    tap(&mut frames, Key::Tab, Modifiers::NONE, &mut show);
    assert_eq!(focused(&frames.ctx), Some(id("name")), "and the next reaches its field");

    let (_, _, opened) = field_dialog(DialogFocus::Unfocused, Initial::Field);
    assert_eq!(opened, Some(id("name")), "a dialog that asks for its field takes it under the unfocused root");
    let (_, _, opened) = field_dialog(DialogFocus::FirstField, Initial::FirstField);
    assert_eq!(opened, Some(id("name")), "the default root opens a dialog on its first field");
}

/// The focus before, during and after a dialog that `Escape` closes, opened while the app's own egui widget has the
/// keyboard. `text` makes the widget a text field, else it is a button.
fn focus_over_a_dialog(text: bool) -> [Option<egui::Id>; 3] {
    let open = Rc::new(Cell::new(false));
    let shown = Rc::clone(&open);
    let mut typed = String::new();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = shown.get();
        if text {
            ui.text_edit_singleline(&mut typed)
        } else {
            ui.button("Open")
        };
        if now {
            Dialog::new("Options").opened(Bind::bound(&mut now)).show(ui, |ui, _| {
                TextField::new("Name", Bind::bound(&mut String::new())).show(ui);
            });
        }
        shown.set(now);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let before = egui_focused(fixture.ctx());
    open.set(true);
    fixture.idle(2).settle();
    let during = egui_focused(fixture.ctx());
    fixture.key(Key::Escape, Modifiers::NONE);
    assert!(!open.get(), "Escape closes the dialog");
    fixture.settle();
    [before, during, egui_focused(fixture.ctx())]
}

/// A dialog opened from the app's own egui button or text field gives it the keyboard back when it closes, as it does
/// for a component.
#[trial]
fn a_closed_dialog_gives_the_focus_back_to_the_apps_own_widget() {
    for text in [false, true] {
        let [before, during, after] = focus_over_a_dialog(text);
        assert!(before.is_some(), "Tab focuses the app's widget (text: {text})");
        assert!(during.is_some() && during != before, "the dialog's field takes the focus (text: {text})");
        assert_eq!(after, before, "the closed dialog gives the focus back (text: {text})");
    }
}
