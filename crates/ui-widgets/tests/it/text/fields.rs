//! Typing runs, submit and escape, undo, completion, the number field and the caret blink.

use super::kit::Rig;
use craft_behavior::{Input, Intent};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, ContainerProps, Mount, Overlay, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::primitives::{Completer, Completion, SubmitKey};
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Dispatch, Scope};
use craft_ui::runtime::focus::{FocusTarget, KeyUse, request};
use craft_ui::testing::focus::{Stop, intents_of, is_focused, key_release, named_id, register_stop, widget};
use craft_ui::testing::input::{key_press, key_repeat};
use craft_ui::testing::text::{caret, painted};
use craft_ui::testing::{Frames, trial};
use craft_ui::text::{NumberField, TextField};
use craft_ui_test_kit::body::Slab;
use egui::{Event, Key, Modifiers, Ui};
use std::cell::{Cell, RefCell};
use std::ops::Range;

struct Prefixes;

impl Completer for Prefixes {
    fn complete(&self, text: &str, caret: usize, out: &mut Vec<Completion>) -> Option<Range<usize>> {
        let before = text.get(..caret)?;
        let hits: Vec<_> = ["alpha", "alps", "beta"].into_iter().filter(|word| !before.is_empty() && word.starts_with(before)).collect();
        out.extend(hits.iter().map(|word| Completion::new(*word, *word)));
        (!hits.is_empty()).then_some(0..caret)
    }
}

/// The completion list gets Up, Down and Tab from the field while it is open, and the caret does not move.
#[trial]
fn completion_list_takes_arrows_and_tab_while_open_and_the_caret_does_not_move() {
    let mut rig = Rig::new("");
    rig.focus();
    let frame = |rig: &mut Rig, events: Vec<Event>| {
        let (text, seen) = (&mut rig.text, &mut rig.seen);
        rig.frames.frame(events, |ui| {
            let out = TextField::new("Name", Bind::bound(&mut *text)).complete(Prefixes).id_salt("name").show(ui);
            seen.rect = out.response.rect;
            seen.id = out.response.id;
        });
    };
    frame(&mut rig, vec![Event::Text("al".into())]);
    for _ in 0..4 {
        frame(&mut rig, vec![]);
    }
    let shapes = {
        let (text, seen) = (&mut rig.text, &mut rig.seen);
        rig.frames.frame_shapes(|ui| {
            let out = TextField::new("Name", Bind::bound(&mut *text)).complete(Prefixes).id_salt("name").show(ui);
            seen.id = out.response.id;
        })
    };
    let shown = painted(&shapes);
    assert!(shown.iter().any(|t| t == "alpha") && shown.iter().any(|t| t == "alps"), "typing opens the list: {shown:?}");
    let widget = rig.widget();
    let before = caret(&rig.frames.ctx, widget);
    for key in [Key::ArrowDown, Key::ArrowDown, Key::ArrowUp, Key::ArrowDown] {
        frame(&mut rig, vec![key_press(key, Modifiers::NONE)]);
        frame(&mut rig, vec![]);
    }
    assert_eq!(caret(&rig.frames.ctx, widget), before, "Up and Down go to the list and do not also move the caret");
    let focus = craft_ui::testing::focus::egui_focused(&rig.frames.ctx);
    frame(&mut rig, vec![key_press(Key::Tab, Modifiers::NONE)]);
    for _ in 0..4 {
        frame(&mut rig, vec![]);
    }
    assert_eq!(craft_ui::testing::focus::egui_focused(&rig.frames.ctx), focus, "Tab went to the list, not to the next stop");
    assert_eq!(rig.text, "alps", "Tab accepted the highlighted candidate");
}

/// A value set from outside while a draft is open ends the run: the field shows the new value at once and Enter
/// commits that value, not the draft.
#[trial]
fn a_value_set_outside_ends_the_typing_run() {
    let value = std::rc::Rc::new(std::cell::RefCell::new(Some(1.0f64)));
    let shown = value.clone();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        NumberField::new("Size", Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.type_text("12");
    fixture.idle(1);
    *value.borrow_mut() = Some(7.0);
    fixture.idle(1);
    assert!(fixture.texts().iter().any(|run| run.text.contains('7')), "the new value shows in the next pass");
    assert!(fixture.texts().iter().all(|run| !run.text.contains("12")), "the stale draft is gone");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(3);
    const SET: f64 = 7.0;
    assert_eq!(*value.borrow(), Some(SET), "Enter commits the value that was set, not the draft");
}

/// Enter pressed in a popup stays down while the popup closes onto a control, and Shift joins it. The app runs
/// Shift+Enter itself, so the repeat is that command's alone: it stays in egui's input for the app, and neither
/// activates a button, nor submits a field, nor breaks its line. A fresh Shift+Enter reaches each of them.
#[trial]
fn a_held_enter_that_a_command_owns_does_nothing_in_the_control_under_a_closed_popup() {
    for (control, broken) in [("button", "Hi"), ("one line", "Hi"), ("lines", "Hi\n")] {
        let binding = Binding::parse("Shift+Enter").expect("the trial's chord parses");
        let own = CommandDef::new("fieldsTrial.own", "Own", Scope::app()).with_default(binding).with_dispatch(Dispatch::App);
        let mut frames = Frames::new();
        frames.commands(CommandInput::new().catalog(AppCatalog::new(vec![own], 1).expect("the trial's catalog is valid")));
        let row = named_id("popup row");
        let (open, id, acts, kept) = (Cell::new(true), Cell::new(row), Cell::new(0), Cell::new(false));
        let text = RefCell::new("Hi".to_owned());
        let mut show = |ui: &mut Ui| {
            let (shown, acted) = if control == "button" {
                let out = Button::new("Go").show(ui);
                (out.response.id, out.clicked())
            } else {
                let mut text = text.borrow_mut();
                let field = TextField::new("Reply", Bind::bound(&mut *text)).id_salt("reply");
                let field = if control == "lines" { field.lines(3).submits().submit_key(SubmitKey::Enter) } else { field };
                let out = field.show(ui);
                (out.response.id, out.submitted)
            };
            id.set(shown);
            acts.set(acts.get() + u32::from(acted));
            if open.get() {
                let props = ContainerProps::new().mount(Mount::Layer(Overlay::popover())).sizing(Sizing::Content);
                Slab::new(props).id_salt("popup").show(ui, |ui, _| {
                    widget(ui, row);
                    register_stop(ui.ctx(), Stop::new(row, KeyUse::of(Input::Pointer)));
                });
            }
            kept.set(ui.input(|input| input.key_pressed(Key::Enter)));
        };
        frames.idle(3, &mut show);
        request(&frames.ctx, FocusTarget::Id(row));
        frames.idle(2, &mut show);
        assert!(is_focused(&frames.ctx, row), "CONTROL: the popup's row has the focus, {control}");
        frames.frame(vec![key_press(Key::Enter, Modifiers::NONE)], &mut show);
        open.set(false);
        request(&frames.ctx, FocusTarget::Id(id.get()));
        frames.idle(3, &mut show);
        assert_eq!(acts.get(), 0, "CONTROL: the popup's Enter is not the control's, {control}");

        frames.hold(Modifiers::SHIFT);
        frames.frame(vec![key_repeat(Key::Enter, Modifiers::SHIFT)], &mut show);
        assert!(kept.get(), "the repeat stays in egui's input for the app, {control}");
        frames.idle(2, &mut show);
        assert_eq!((acts.get(), text.borrow().as_str()), (0, "Hi"), "the repeat does nothing in the control, {control}");

        frames.frame(vec![key_release(Key::Enter, Modifiers::SHIFT)], &mut show);
        frames.frame(vec![key_press(Key::Enter, Modifiers::SHIFT)], &mut show);
        frames.idle(2, &mut show);
        let fresh = u32::from(control != "lines");
        assert_eq!((acts.get(), text.borrow().as_str()), (fresh, broken), "a fresh press reaches the control, {control}");
    }
}

/// Enter on an open completion list commits the text as typed unless the field completes on Enter; Tab always takes
/// the highlighted candidate.
#[trial]
fn enter_accepts_a_completion_only_where_the_field_completes_on_enter() {
    for on_enter in [false, true] {
        let mut rig = Rig::new("");
        rig.focus();
        let frame = |rig: &mut Rig, events: Vec<Event>| {
            let (text, seen) = (&mut rig.text, &mut rig.seen);
            rig.frames.frame(events, |ui| {
                let field = TextField::new("Name", Bind::bound(&mut *text)).complete(Prefixes).id_salt("name");
                let out = if on_enter { field.complete_on_enter() } else { field }.show(ui);
                seen.rect = out.response.rect;
                seen.id = out.response.id;
            });
        };
        frame(&mut rig, vec![Event::Text("al".into())]);
        for _ in 0..4 {
            frame(&mut rig, vec![]);
        }
        frame(&mut rig, vec![key_press(Key::Enter, Modifiers::NONE)]);
        for _ in 0..4 {
            frame(&mut rig, vec![]);
        }
        let expected = if on_enter { "alpha" } else { "al" };
        assert_eq!(rig.text, expected, "Enter with complete_on_enter {on_enter}");
    }
}

/// The Enter a field hands to its open list keeps its place among the pass's events, so the list tells the press from
/// the auto-repeats of the held key.
#[trial]
fn a_held_enter_reaches_the_completion_list_as_one_press() {
    for marked in [true, false] {
        let mut rig = Rig::new("");
        rig.focus();
        let presses = Cell::new(0);
        let submits = Cell::new(0);
        let frame = |rig: &mut Rig, events: Vec<Event>| {
            let (text, seen) = (&mut rig.text, &mut rig.seen);
            let list = seen.id.with("completions");
            rig.frames.frame(events, |ui| {
                let ctx = ui.ctx().clone();
                let mut intents = intents_of(&ctx, Some(list), false);
                while intents.take_press(&ctx, &Intent::Activate) {
                    presses.set(presses.get() + 1);
                }
                let field = TextField::new("Name", Bind::bound(&mut *text)).complete(Prefixes).complete_on_enter().id_salt("name");
                let out = field.show(ui);
                submits.set(submits.get() + usize::from(out.submitted));
                seen.rect = out.response.rect;
                seen.id = out.response.id;
            });
        };
        frame(&mut rig, vec![Event::Text("al".into())]);
        for _ in 0..4 {
            frame(&mut rig, vec![]);
        }
        let repeat = if marked { key_repeat(Key::Enter, Modifiers::NONE) } else { key_press(Key::Enter, Modifiers::NONE) };
        frame(&mut rig, vec![key_press(Key::Enter, Modifiers::NONE), repeat, key_press(Key::Space, Modifiers::NONE)]);
        assert_eq!(presses.get(), 1, "the list reads one press and no repeat, repeats marked: {marked}");
        for _ in 0..4 {
            frame(&mut rig, vec![]);
        }
        assert_eq!(rig.text, "alpha", "Enter picks the lead completion");

        frame(&mut rig, vec![key_repeat(Key::Enter, Modifiers::SHIFT)]);
        assert_eq!(submits.get(), 0, "adding Shift to the held completion key does not submit the field");
        frame(&mut rig, vec![key_repeat(Key::Enter, Modifiers::ALT)]);
        assert_eq!(submits.get(), 0, "adding Alt to the held completion key does not submit the field");

        frame(
            &mut rig,
            vec![
                key_repeat(Key::Enter, Modifiers::NONE),
                key_release(Key::Enter, Modifiers::NONE),
                key_repeat(Key::Space, Modifiers::NONE),
                Event::Text(" ".into()),
                key_release(Key::Space, Modifiers::NONE),
            ],
        );
        assert_eq!(submits.get(), 0, "the held completion key does not submit the field before key-up");
        assert_eq!(rig.text, "alpha ", "Space still types after the popup closes");

        frame(&mut rig, vec![key_press(Key::Enter, Modifiers::SHIFT)]);
        assert_eq!(submits.get(), 1, "a fresh Shift+Enter submits the field");
    }
}

/// Completes "sum" and "sumif", each marked, with a description.
struct Marked;

impl Completer for Marked {
    fn complete(&self, text: &str, caret: usize, out: &mut Vec<Completion>) -> Option<Range<usize>> {
        let before = text.get(..caret)?;
        let hits: Vec<_> = [("sum", "Adds numbers."), ("sumif", "Adds numbers that meet a condition.")]
            .into_iter()
            .filter(|(word, _)| !before.is_empty() && word.starts_with(before))
            .collect();
        out.extend(hits.iter().map(|(word, what)| Completion::new(*word, *word).mark("ƒ").description(*what)));
        (!hits.is_empty()).then_some(0..caret)
    }
}

/// The list marks each candidate and describes the highlighted one: the description follows the highlight.
#[trial]
fn the_completion_list_describes_the_highlighted_candidate() {
    let mut rig = Rig::new("");
    rig.focus();
    let shown_after = |rig: &mut Rig, events: Vec<Event>| {
        let (text, seen) = (&mut rig.text, &mut rig.seen);
        let mut show = |ui: &mut egui::Ui| {
            let out = TextField::new("Name", Bind::bound(&mut *text)).complete(Marked).id_salt("name").show(ui);
            seen.rect = out.response.rect;
            seen.id = out.response.id;
        };
        rig.frames.frame(events, &mut show);
        for _ in 0..4 {
            rig.frames.frame(vec![], &mut show);
        }
        painted(&rig.frames.frame_shapes(&mut show))
    };
    let first = shown_after(&mut rig, vec![Event::Text("su".into())]);
    assert!(first.iter().any(|t| t == "ƒ"), "each candidate shows its mark: {first:?}");
    assert!(
        first.iter().any(|t| t == "Adds numbers.") && !first.iter().any(|t| t == "Adds numbers that meet a condition."),
        "the first candidate is described: {first:?}"
    );
    let second = shown_after(&mut rig, vec![key_press(Key::ArrowDown, Modifiers::NONE)]);
    assert!(second.iter().any(|t| t == "Adds numbers that meet a condition."), "the description follows the highlight: {second:?}");
}

/// What a frame of a field built with `up_down_reports` (and `tab_reports` when `with_tab`) handed back: the passes
/// that reported Up or Down, with the direction, and the passes that reported Tab.
fn recall_frame(rig: &mut Rig, with_tab: bool, events: Vec<Event>) -> (Vec<bool>, Vec<bool>) {
    let (text, seen) = (&mut rig.text, &mut rig.seen);
    let (mut up_down, mut tab) = (Vec::new(), Vec::new());
    rig.frames.frame(events, |ui| {
        let field = TextField::new("Name", Bind::bound(&mut *text)).id_salt("name").up_down_reports();
        let out = if with_tab { field.tab_reports() } else { field }.show(ui);
        seen.rect = out.response.rect;
        seen.id = out.response.id;
        up_down.extend(out.up_down);
        tab.extend(out.tab);
    });
    (up_down, tab)
}

/// A field that reports Up and Down keeps them: each comes back once, in the pass that received it, with its
/// direction, the caret stays where it was and the text is unchanged. With `tab_reports` as well, the field keeps
/// both: Up and Down still report, and Tab reports and leaves the focus in the field.
#[trial]
fn a_field_that_reports_up_and_down_keeps_them_and_hands_each_back() {
    for with_tab in [false, true] {
        let mut rig = Rig::new("loop 4");
        rig.focus();
        for key in [Key::Home, Key::ArrowRight, Key::ArrowRight] {
            recall_frame(&mut rig, with_tab, vec![key_press(key, Modifiers::NONE)]);
            recall_frame(&mut rig, with_tab, vec![]);
        }
        let widget = rig.widget();
        let before = caret(&rig.frames.ctx, widget);
        assert!(before.is_some_and(|at| at > 0), "with tab {with_tab}: the caret stands inside the text: {before:?}");
        for (key, up) in [(Key::ArrowUp, true), (Key::ArrowDown, false)] {
            let (reported, _) = recall_frame(&mut rig, with_tab, vec![key_press(key, Modifiers::NONE)]);
            assert_eq!(reported, [up], "with tab {with_tab}: {key:?} is handed back once, with its direction");
            let (later, _) = recall_frame(&mut rig, with_tab, vec![]);
            assert!(later.is_empty(), "with tab {with_tab}: {key:?} was reported again in a frame without it");
            assert_eq!(caret(&rig.frames.ctx, widget), before, "with tab {with_tab}: {key:?} moved the caret");
        }
        assert_eq!(rig.text, "loop 4", "with tab {with_tab}: Up and Down changed the text");
        if with_tab {
            let focus = craft_ui::testing::focus::egui_focused(&rig.frames.ctx);
            let (up_down, tab) = recall_frame(&mut rig, with_tab, vec![key_press(Key::Tab, Modifiers::NONE)]);
            recall_frame(&mut rig, with_tab, vec![]);
            assert_eq!(tab, [true], "Tab is reported once beside Up and Down");
            assert!(up_down.is_empty(), "Tab was reported as Up or Down");
            assert_eq!(craft_ui::testing::focus::egui_focused(&rig.frames.ctx), focus, "Tab left a field that reports it");
        }
    }
}

/// A single-line field that reports Tab still moves its caret with Left and Right and selects with Shift, and Tab is
/// reported and leaves the focus in the field (#3163).
#[trial]
fn a_field_that_reports_tab_moves_its_caret_with_left_and_right() {
    let mut rig = Rig::new("ad");
    rig.focus();
    let frame = |rig: &mut Rig, events: Vec<Event>| {
        let (text, seen) = (&mut rig.text, &mut rig.seen);
        let mut tab = None;
        rig.frames.frame(events, |ui| {
            let out = TextField::new("Name", Bind::bound(&mut *text)).id_salt("name").tab_reports().show(ui);
            seen.id = out.response.id;
            tab = tab.or(out.tab);
        });
        tab
    };
    let press = |rig: &mut Rig, key: Key, modifiers: Modifiers| {
        let tab = frame(rig, vec![key_press(key, modifiers)]);
        frame(rig, vec![]);
        tab
    };
    press(&mut rig, Key::Home, Modifiers::NONE);
    press(&mut rig, Key::ArrowRight, Modifiers::NONE);
    frame(&mut rig, vec![Event::Text("bc".into())]);
    assert_eq!(rig.text, "abcd", "Right put the caret after the first letter");
    press(&mut rig, Key::ArrowLeft, Modifiers::NONE);
    press(&mut rig, Key::ArrowLeft, Modifiers::SHIFT);
    frame(&mut rig, vec![Event::Text("x".into())]);
    assert_eq!(rig.text, "axcd", "Left moved the caret back and Shift+Left selected the letter before it");
    let focus = craft_ui::testing::focus::egui_focused(&rig.frames.ctx);
    assert_eq!(press(&mut rig, Key::Tab, Modifiers::NONE), Some(true), "Tab is still reported");
    assert_eq!(craft_ui::testing::focus::egui_focused(&rig.frames.ctx), focus, "Tab stays in the field");
    assert_eq!(rig.text, "axcd", "Tab changes no text");
}

/// With `RootEnv::escape_leaves_fields` Escape takes the focus from a field clicked into, with typing to revert or none;
/// without it the field keeps the focus, as before.
#[trial]
fn escape_gives_up_a_fields_focus_only_where_the_app_asks() {
    for leaves in [false, true] {
        for typed in [None, Some("12")] {
            let value = std::rc::Rc::new(std::cell::RefCell::new(Some(1.0f64)));
            let shown = value.clone();
            let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
                NumberField::new("Opacity", Bind::bound(&mut *shown.borrow_mut())).show(ui);
            });
            let mut root = craft_ui::runtime::env::RootEnv::new();
            root.escape_leaves_fields = leaves;
            fixture.root(root).settle();
            let field = fixture.by_label("Opacity").expect("the field has a node");
            fixture.click(&field).settle();
            assert!(fixture.focused().is_some(), "a click puts the focus in the field");
            if let Some(text) = typed {
                fixture.type_text(text);
                fixture.idle(1);
            }
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            assert_eq!(fixture.focused().is_none(), leaves, "leaves {leaves}, typed {typed:?}: Escape gives up the focus only when asked");
            assert_eq!(*value.borrow(), Some(1.0), "leaves {leaves}, typed {typed:?}: Escape keeps the value from before the typing");
        }
    }
}
