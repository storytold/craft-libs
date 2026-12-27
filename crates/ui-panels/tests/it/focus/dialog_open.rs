//! Where focus goes when a dialog opens: one with no text field and no default stop, and one with a field under the
//! root's `DialogFocus`.

use super::{control, focused, id, tap};
use craft_behavior::{Input, NavShape, Roving};
use craft_host::target::Os;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _, clicked};
use craft_ui::dialog::Dialog;
use craft_ui::menu::bar::{MenuBar, MenuTitle};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::focus::{DialogFocus, FocusPolicy, Initial, KeyUse};
use craft_ui::testing::focus::{
    Group, Stop, begin_body, egui_focused, end_body, key_release, pop_scope, push_scope, register_group, register_stop, widget,
};
use craft_ui::testing::input::{key_press, key_repeat, text};
use craft_ui::testing::{Fixture, Frames, trial};
use craft_ui::text::TextField;
use egui::{Event, Key, Modifiers, Ui};
use std::cell::{Cell, RefCell};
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

/// How often the app's own egui button ran, and the text its own field holds, behind a dialog that closes on a press of
/// its focused Done button.
#[derive(Default)]
struct Behind {
    pressed: Cell<u32>,
    open: Cell<bool>,
    typed: RefCell<String>,
}

/// A dialog open over the app's own focused widget (a text field when `in_field`, else a button that opens the dialog
/// again), with its Done button focused.
fn done_over_the_app(in_field: bool) -> (Rc<Behind>, Fixture, Option<egui::Id>) {
    let behind = Rc::new(Behind::default());
    let shared = Rc::clone(&behind);
    let mut fixture = Fixture::new(move |ui| {
        if in_field {
            ui.text_edit_multiline(&mut *shared.typed.borrow_mut());
        } else if ui.button("Open").clicked() {
            shared.pressed.set(shared.pressed.get() + 1);
            shared.open.set(true);
        }
        let _ = ui.button("Next");
        let mut open = shared.open.get();
        let mut done = false;
        if open {
            Dialog::new("Options").opened(Bind::bound(&mut open)).show(ui, |ui, _| {
                done = clicked(&Button::new("Done").show(ui));
            });
        }
        shared.open.set(open && !done);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let widget = egui_focused(fixture.ctx());
    behind.open.set(true);
    fixture.idle(2).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    (behind, fixture, widget)
}

/// How a platform sends a key that is held down.
#[derive(Clone, Copy, Debug)]
enum Sends {
    /// Each auto-repeat is marked as one.
    Marked,
    /// An auto-repeat looks like a press, as egui-winit sends it: egui tells it by the key being down.
    Unmarked,
    /// Marked, with the typed text ahead of its key, as a browser sends it.
    TextFirst,
}

/// The events of a press or an auto-repeat of `key`, with the text it types.
fn stroke(key: Key, repeat: bool, sends: Sends) -> Vec<Event> {
    let marked = repeat && !matches!(sends, Sends::Unmarked);
    let event = if marked { key_repeat(key, Modifiers::NONE) } else { key_press(key, Modifiers::NONE) };
    let mut events: Vec<Event> = std::iter::once(event).chain((key == Key::Space).then(|| text(" "))).collect();
    if matches!(sends, Sends::TextFirst) {
        events.reverse();
    }
    events
}

/// A key held on the button that closes a dialog presses nothing behind it: its auto-repeats, which egui counts as
/// presses, reach neither the app's own button nor its text field when the focus goes back there, from the first frame
/// after the close on. The key's next press is the widget's again, also when it comes with the release in one frame.
#[trial]
fn a_key_held_on_a_closed_dialogs_button_reaches_nothing_behind_it() {
    for (key, in_field, together, sends) in [Key::Enter, Key::Space]
        .into_iter()
        .flat_map(|key| [false, true].map(|field| (key, field)))
        .flat_map(|(key, field)| [false, true].map(|together| (key, field, together)))
        .flat_map(|(key, field, together)| [Sends::Marked, Sends::Unmarked, Sends::TextFirst].map(|sends| (key, field, together, sends)))
    {
        let case = format!("{key:?}, {sends:?}, text field: {in_field}, released and pressed in one frame: {together}");
        let (behind, mut fixture, widget) = done_over_the_app(in_field);
        fixture.frame(stroke(key, false, sends));
        for _ in 0..40 {
            fixture.frame(stroke(key, true, sends));
        }
        assert_eq!(behind.pressed.get(), 0, "{case}: the held key presses nothing");
        assert!(!behind.open.get(), "{case}: the press closes the dialog");
        assert_eq!(egui_focused(fixture.ctx()), widget, "{case}: the focus is back on the app's widget");
        assert_eq!(behind.typed.borrow().as_str(), "", "{case}: the held key types nothing");

        let release = key_release(key, Modifiers::NONE);
        if together {
            fixture.frame(std::iter::once(release).chain(stroke(key, false, sends)).collect());
        } else {
            fixture.frame(vec![release]);
            fixture.frame(stroke(key, false, sends));
        }
        if in_field {
            fixture.frame(stroke(key, true, sends));
            let one = if key == Key::Space { " " } else { "\n" };
            assert_eq!(behind.typed.borrow().as_str(), one.repeat(2), "{case}: the next press and its repeat type");
        } else {
            assert_eq!(behind.pressed.get(), 1, "{case}: the next press is the button's");
        }
    }
}

/// A key pressed right after the dialog closed is the widget's own: held on, it goes on repeating there.
#[trial]
fn a_key_pressed_as_the_dialog_is_gone_repeats_in_the_field() {
    for sends in [Sends::Marked, Sends::Unmarked] {
        let (behind, mut fixture, _) = done_over_the_app(true);
        fixture.frame(stroke(Key::Space, false, sends));
        assert!(!behind.open.get(), "{sends:?}: the press closes the dialog");
        fixture.idle(1);
        fixture.frame(stroke(Key::Enter, false, sends));
        for _ in 0..3 {
            fixture.frame(stroke(Key::Enter, true, sends));
        }
        assert_eq!(behind.typed.borrow().as_str(), "\n\n\n\n", "{sends:?}: the press and its three repeats");
    }
}

/// A dropped repeat is still another key pressed while Alt is down, so the Alt is no lone one for the menu bar.
#[trial]
fn a_held_over_key_keeps_alt_from_the_menu_bar() {
    for held_over in [true, false] {
        let open = Rc::new(Cell::new(false));
        let shared = Rc::clone(&open);
        let mut fixture = Fixture::new(move |ui| {
            MenuBar::new("Main menu", vec![MenuTitle::new("&File", |_| {})]).show(ui);
            let _ = ui.button("Open");
            let mut opened = shared.get();
            let mut done = false;
            if opened {
                Dialog::new("Options").opened(Bind::bound(&mut opened)).show(ui, |ui, _| {
                    done = clicked(&Button::new("Done").show(ui));
                });
            }
            shared.set(opened && !done);
        });
        fixture.os(Os::Windows).settle();
        // the bar is the first stop
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let widget = egui_focused(fixture.ctx());
        assert!(widget.is_some(), "the second Tab focuses the app's button");
        if held_over {
            open.set(true);
            fixture.idle(2).settle();
            fixture.key(Key::Tab, Modifiers::NONE).settle();
            fixture.frame(stroke(Key::Space, false, Sends::Unmarked)).idle(3);
            assert!(!open.get(), "Space on Done closes the dialog");
            assert_eq!(egui_focused(fixture.ctx()), widget, "the focus is back on the app's button");
        }
        let stop = fixture.focused_stop();
        fixture.hold(Modifiers::ALT).settle();
        if held_over {
            fixture.frame(vec![key_press(Key::Space, Modifiers::ALT)]).settle();
        }
        fixture.hold(Modifiers::NONE).settle();
        assert_eq!(fixture.focused_stop() == stop, held_over, "a repeat with Alt down: {held_over}");
    }
}

/// A held Tab goes on moving the focus after the dialog it was pressed in closes over the app's own widget.
#[trial]
fn a_held_tab_goes_on_past_a_closed_dialog() {
    let (behind, mut fixture, widget) = done_over_the_app(false);
    fixture.frame(vec![key_press(Key::Tab, Modifiers::NONE)]);
    behind.open.set(false);
    fixture.idle(3);
    assert_eq!(egui_focused(fixture.ctx()), widget, "the focus is back on the app's widget");
    fixture.frame(vec![key_repeat(Key::Tab, Modifiers::NONE)]).idle(1);
    let next = egui_focused(fixture.ctx());
    assert!(next.is_some() && next != widget, "the repeat moves the focus on: {next:?}");
}

/// Text typed in the frame of a dropped repeat stays the field's: only the held key's own is dropped, whichever of the
/// key and its text a platform sends first.
#[trial]
fn typing_beside_a_held_over_key_reaches_the_field() {
    for sends in [Sends::Marked, Sends::Unmarked, Sends::TextFirst] {
        for held_first in [true, false] {
            let (behind, mut fixture, _) = done_over_the_app(true);
            fixture.frame(stroke(Key::Space, false, sends)).idle(2);
            let mut typed = vec![key_press(Key::X, Modifiers::NONE), text("x")];
            if matches!(sends, Sends::TextFirst) {
                typed.reverse();
            }
            let held = stroke(Key::Space, true, sends);
            fixture.frame(if held_first { [held, typed].concat() } else { [typed, held].concat() });
            assert_eq!(behind.typed.borrow().as_str(), "x", "{sends:?}, the held key first: {held_first}");
        }
    }
}

/// A Tab pressed as soon as a dialog has closed over the app's own editor, which keeps Tab for itself (`lock_focus`),
/// types a tab there: giving the focus back leaves the editor its key filter.
#[trial]
fn tab_after_a_closed_dialog_types_in_an_editor_that_keeps_it() {
    for idle in 0..4 {
        let typed = Rc::new(RefCell::new(String::new()));
        let open = Rc::new(Cell::new(false));
        let (text, shown) = (Rc::clone(&typed), Rc::clone(&open));
        let mut fixture = Fixture::new(move |ui| {
            ui.add(egui::TextEdit::multiline(&mut *text.borrow_mut()).lock_focus(true));
            let _ = ui.button("Next");
            let mut now = shown.get();
            if now {
                Dialog::new("Options").opened(Bind::bound(&mut now)).show(ui, |ui, _| {
                    TextField::new("Name", Bind::bound(&mut String::new())).show(ui);
                });
            }
            shown.set(now);
        });
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let editor = egui_focused(fixture.ctx());
        open.set(true);
        fixture.idle(2).settle();
        assert_ne!(egui_focused(fixture.ctx()), editor, "the dialog has the focus");
        fixture.frame(vec![key_press(Key::Escape, Modifiers::NONE)]);
        assert!(!open.get(), "Escape closes the dialog");
        fixture.frame(vec![key_release(Key::Escape, Modifiers::NONE)]);
        fixture.idle(idle);
        assert_eq!(egui_focused(fixture.ctx()), editor, "the focus is back, {idle} frames later");
        fixture.frame(vec![key_press(Key::Tab, Modifiers::NONE)]).idle(2);
        assert_eq!(typed.borrow().as_str(), "\t", "the first Tab, {idle} frames later");
        assert_eq!(egui_focused(fixture.ctx()), editor);
    }
}
