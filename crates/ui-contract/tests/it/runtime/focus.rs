//! Focus after the focused stop goes away.

use craft_ui::contract::{ContainerProps, Props as _, Scroll, Show as _, ShowContainer as _};
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{Probe, Seen};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};

const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
const VIEW: Vec2 = Vec2::new(200.0, 100.0);

/// Application key gates must respect both framework focus and focus held by an app's own widget.
#[trial]
fn any_focus_includes_framework_and_foreign_widgets() {
    use craft_behavior::Sense;
    use craft_ui::runtime::focus;
    use craft_ui::testing::pointer::click;

    let seen = RefCell::new(Seen::default());
    let control = Cell::new(Rect::NOTHING);
    let foreign = Cell::new(Rect::NOTHING);
    let foreign_focused = Cell::new(false);
    let observed = Cell::new(false);
    let mut text = String::new();
    let mut show = |ui: &mut Ui| {
        let response = Probe::new(&seen).sense(Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS).id_salt("control").show(ui);
        control.set(response.rect);
        let field = ui.add(egui::TextEdit::singleline(&mut text));
        foreign.set(field.rect);
        foreign_focused.set(field.has_focus());
        observed.set(focus::has_any(ui.ctx()));
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    assert!(!observed.get(), "nothing initially holds focus");

    click(&mut frames, control.get().center(), &mut show);
    let control_id = seen.borrow().id.expect("the framework control ran");
    assert!(focus::has(&frames.ctx, control_id), "the click focused the framework control");
    assert!(observed.get(), "framework focus blocks application keys");

    click(&mut frames, foreign.get().center(), &mut show);
    assert!(foreign_focused.get(), "the click focused the foreign text field");
    assert!(!focus::has(&frames.ctx, control_id), "the framework control no longer holds focus");
    assert!(observed.get(), "foreign focus also blocks application keys");

    click(&mut frames, egui::pos2(700.0, 500.0), &mut show);
    assert!(!foreign_focused.get(), "clicking empty space releases the foreign field");
    assert!(!observed.get(), "application keys are available with nothing focused");
}

/// How a pass draws the app's own field besides measuring it.
#[derive(Clone, Copy, PartialEq)]
enum Drawn {
    Enabled,
    Disabled,
    Nowhere,
}

/// Types "x" into the app's own egui field, which holds the focus with "ab" of its "abc" selected, in a frame that
/// measures it in a `measure_slot` and then draws it as `drawn`: whether it still has the focus after the frame, and its
/// text.
fn type_while_measured(drawn: Drawn) -> (bool, String) {
    use craft_ui::layout::measure_slot;
    use craft_ui::testing::focus::{egui_focused, named_id};
    use egui::text::{CCursor, CCursorRange};
    use egui::{TextEdit, UiBuilder};

    let field = named_id("app_field");
    let mut text = String::from("abc");
    let now = Cell::new(Drawn::Enabled);
    let measures = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        if measures.get() {
            measure_slot(ui, VIEW.x, |ui| {
                ui.add(TextEdit::singleline(&mut text).id(field));
            });
        }
        let builder = if now.get() == Drawn::Disabled { UiBuilder::new().disabled() } else { UiBuilder::new() };
        if now.get() != Drawn::Nowhere {
            ui.scope_builder(builder, |ui| ui.add(TextEdit::singleline(&mut text).id(field)));
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    frames.ctx.memory_mut(|memory| memory.request_focus(field));
    frames.idle(2, &mut show);
    let mut state = TextEdit::load_state(&frames.ctx, field).expect("the field was drawn");
    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(2))));
    TextEdit::store_state(&frames.ctx, field, state);
    assert_eq!(egui_focused(&frames.ctx), Some(field), "the field has the focus");
    measures.set(true);
    now.set(drawn);
    frames.frame(vec![egui::Event::Text("x".into())], &mut show);
    (egui_focused(&frames.ctx) == Some(field), text)
}

/// A hidden run that measures an app's own egui widget leaves its focus and its selection for the run that shows it,
/// which alone takes the typing. A widget the pass draws disabled, or only in the hidden run, loses the focus.
#[trial]
fn a_hidden_run_leaves_an_app_widgets_focus_to_the_run_that_shows_it() {
    assert_eq!(type_while_measured(Drawn::Enabled), (true, "xc".into()), "the shown field replaces its selection once");
    assert!(!type_while_measured(Drawn::Disabled).0, "a disabled field loses the focus");
    assert_eq!(type_while_measured(Drawn::Nowhere), (false, "abc".into()), "a field that is only measured loses the focus");
}

/// A hidden run that panics after it drew the field, in an app that catches it, gives the focus and the pass's events back
/// all the same.
#[trial]
fn a_hidden_run_that_panics_gives_the_focus_and_the_events_back() {
    use craft_ui::layout::measure_slot;
    use craft_ui::testing::focus::{egui_focused, named_id};
    use std::panic::{AssertUnwindSafe, catch_unwind, panic_any};

    let field = named_id("app_field");
    let mut text = String::new();
    let panics = Cell::new(false);
    let caught = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        if panics.get() {
            let run = || {
                measure_slot(ui, VIEW.x, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut text).id(field));
                    panic_any("measuring")
                })
            };
            caught.set(catch_unwind(AssertUnwindSafe(run)).is_err());
        }
        ui.add(egui::TextEdit::singleline(&mut text).id(field));
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    frames.ctx.memory_mut(|memory| memory.request_focus(field));
    frames.idle(2, &mut show);
    panics.set(true);
    frames.frame(vec![egui::Event::Text("x".into())], &mut show);
    assert!(caught.get(), "the hidden run panicked");
    assert_eq!(egui_focused(&frames.ctx), Some(field), "the field keeps the focus");
    assert_eq!(text, "x", "the field takes the typing");
}

/// The focused stop goes away while the next stop in its scope lies far below a scrolling body's view: the focus goes
/// nowhere and the body stays where it is (#15555: the rulers' corner panned the canvas when a closed text editor
/// handed it the focus).
#[trial]
fn a_removed_stop_hands_its_focus_to_no_neighbour_and_the_body_stays() {
    let (first, next) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let shown = Cell::new(true);
    let top = Cell::new(0.0f32);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, _| {
                top.set(ui.next_widget_position().y);
                if shown.get() {
                    Probe::new(&first).label("First").id_salt("first").show(ui);
                }
                Block::new(Vec2::new(VIEW.x, VIEW.y * 4.0)).show(ui);
                Probe::new(&next).label("Next").id_salt("next").show(ui);
            });
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let first_id = first.borrow().id.expect("the first stop ran");
    request(&frames.ctx, FocusTarget::Id(first_id));
    frames.idle(3, &mut show);
    assert_eq!(craft_ui::testing::focus::egui_focused(&frames.ctx), Some(first_id), "the first stop took the focus");
    let start = top.get();
    shown.set(false);
    frames.idle(6, &mut show);
    assert!(next.borrow().id.is_some(), "the next stop ran");
    assert_eq!(craft_ui::testing::focus::egui_focused(&frames.ctx), None, "no neighbour inherits the focus");
    assert!((top.get() - start).abs() < 0.5, "the body keeps its offset: content top {} from {start}", top.get());
}

/// A component that asks for the focus in the pass of a press on another component keeps it: the press's own focus
/// move at the pass's end does not take it back, as a text editor that appears under a click on the canvas and asks
/// for the keys keeps them. Guards against the end hook's press move overriding every request of the pass but a
/// layer's that appeared in it.
#[trial]
fn a_request_in_a_press_pass_keeps_the_focus_from_the_press() {
    use craft_behavior::{Input, Sense};
    use craft_ui::runtime::focus::KeyUse;
    use craft_ui::testing::focus::{Stop, egui_focused, named_id, press_shape, register_stop, widget};
    let (canvas, editor) = (named_id("press_canvas"), named_id("press_editor"));
    let at = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        let rect = widget(ui, canvas);
        register_stop(&ctx, Stop::new(canvas, KeyUse::CANVAS));
        press_shape(ui, rect, Sense::CLICK | Sense::TAKE_FOCUS, canvas);
        at.set(rect);
        widget(ui, editor);
        register_stop(&ctx, Stop::new(editor, KeyUse::of(Input::Text)));
        if ctx.input(|input| input.pointer.primary_pressed()) {
            request(&ctx, FocusTarget::Id(editor));
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    craft_ui::testing::pointer::click(&mut frames, at.get().center(), &mut show);
    assert_eq!(egui_focused(&frames.ctx), Some(editor), "the request of the press's pass holds");
}

/// An accessibility client can move focus without pressing a key. Show where it moved, even after a
/// pointer click, without making an accessibility activation look like keyboard navigation.
#[trial]
fn an_accessibility_focus_request_shows_the_ring_after_a_click() {
    use craft_behavior::Sense;
    use craft_ui::testing::focus::{AccessActionKind, access_request, focus_visible, is_focused, named_id};
    use craft_ui::testing::pointer::click;

    let first = RefCell::new(Seen::default());
    let second = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        let sense = Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS;
        Probe::new(&first).id_salt("first").sense(sense).show(ui);
        Probe::new(&second).id_salt("second").sense(sense).show(ui);
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let a = first.borrow().id.expect("the first control ran");
    let b = second.borrow().id.expect("the second control ran");
    let at = first.borrow().rect.center();
    click(&mut frames, at, &mut show);
    assert!(is_focused(&frames.ctx, a));
    assert!(!focus_visible(&frames.ctx, a), "the pointer leaves the ring hidden");

    frames.frame(vec![access_request(AccessActionKind::Focus, named_id("gone"))], &mut show);
    assert!(!focus_visible(&frames.ctx, a), "a stale request cannot show a ring on the current control");

    frames.frame(vec![access_request(AccessActionKind::Focus, b)], &mut show);
    assert!(is_focused(&frames.ctx, b));
    assert!(focus_visible(&frames.ctx, b), "an explicit focus request shows the destination");
    assert_eq!(second.borrow().activations, 0);

    frames.frame(vec![access_request(AccessActionKind::Click, a)], show);
    assert!(is_focused(&frames.ctx, a));
    assert!(!focus_visible(&frames.ctx, a), "a click is still a click");
}

/// A Cmd chord shows the focus ring of a shortcut recorder focused by a pointer press.
#[trial]
fn a_cmd_chord_shows_focus_on_a_shortcut_recorder() {
    use craft_behavior::Sense;
    use craft_ui::runtime::focus::KeyUse;
    use craft_ui::testing::focus::{Stop, focus_visible, is_focused, named_id, press_shape, register_stop, widget};
    use craft_ui::testing::input::key_press;
    use craft_ui::testing::pointer::click;
    use egui::{Key, Modifiers};

    let recorder = named_id("shortcut_recorder");
    let rect = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        let bounds = widget(ui, recorder);
        register_stop(ui.ctx(), Stop::new(recorder, KeyUse::RECORDER));
        press_shape(ui, bounds, Sense::CLICK | Sense::TAKE_FOCUS, recorder);
        rect.set(bounds);
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    click(&mut frames, rect.get().center(), &mut show);
    assert!(is_focused(&frames.ctx, recorder), "the pointer focuses the recorder");
    assert!(!focus_visible(&frames.ctx, recorder), "the pointer hides the ring");

    frames.frame(vec![key_press(Key::Z, Modifiers::COMMAND)], &mut show);
    assert!(focus_visible(&frames.ctx, recorder), "the recorder's chord shows the ring");
}

/// A Space that the focused stop leaves to the app's command leaves the ring as it was, with its text and while it is
/// held: hidden after a press, shown after the keyboard. An arrow, and a key that runs nothing, show the ring.
#[trial]
fn a_space_that_runs_a_command_leaves_the_focus_ring_as_it_was() {
    use craft_behavior::Sense;
    use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
    use craft_ui::runtime::focus::KeyUse;
    use craft_ui::runtime::frame::take_output;
    use craft_ui::testing::focus::{Stop, focus_visible, is_focused, key_release, named_id, press_shape, register_stop, widget};
    use craft_ui::testing::input::{key_press, text};
    use craft_ui::testing::pointer::click;
    use egui::{Key, Modifiers};

    let play = CommandDef::new("ringTrial.play", "Play", Scope::app()).with_default(Binding::parse("Space").expect("the trial's chord parses"));
    let divider = named_id("space_ring_divider");
    let rect = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        let bounds = widget(ui, divider);
        register_stop(ui.ctx(), Stop::new(divider, KeyUse::SPLITTER));
        press_shape(ui, bounds, Sense::CLICK | Sense::TAKE_FOCUS, divider);
        rect.set(bounds);
    };
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(AppCatalog::new(vec![play], 1).expect("the trial's catalog is taken")));
    frames.idle(2, &mut show);

    for key in [Key::ArrowRight, Key::F8] {
        click(&mut frames, rect.get().center(), &mut show);
        assert!(is_focused(&frames.ctx, divider), "the pointer focuses the divider");
        for (shown, before) in [(false, "after the pointer"), (true, "after the keyboard")] {
            if shown {
                frames.frame(vec![key_press(key, Modifiers::NONE)], &mut show);
                frames.frame(vec![key_release(key, Modifiers::NONE)], &mut show);
            }
            assert_eq!(focus_visible(&frames.ctx, divider), shown, "{before}: {key:?}");
            take_output(&frames.ctx);
            frames.frame(vec![key_press(Key::Space, Modifiers::NONE), text(" ")], &mut show);
            assert!(!take_output(&frames.ctx).fired.is_empty(), "{before}: Space runs the command");
            assert_eq!(focus_visible(&frames.ctx, divider), shown, "{before}: the command's Space");
            for _ in 0..3 {
                frames.frame(vec![key_press(Key::Space, Modifiers::NONE), text(" ")], &mut show);
            }
            assert_eq!(focus_visible(&frames.ctx, divider), shown, "{before}: the held Space");
            frames.frame(vec![key_release(Key::Space, Modifiers::NONE)], &mut show);
            assert_eq!(focus_visible(&frames.ctx, divider), shown, "{before}: the released Space");
        }
    }
}

/// A click while the Space of a command is held hides the ring, and the key's auto-repeats leave it hidden: whether the
/// ring showed already as Space went down, or the click reached the pass of the press.
#[trial]
fn a_held_space_that_ran_a_command_leaves_the_ring_hidden_after_a_click() {
    use craft_behavior::Sense;
    use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
    use craft_ui::runtime::focus::KeyUse;
    use craft_ui::runtime::frame::take_output;
    use craft_ui::testing::focus::{Stop, focus_visible, is_focused, key_release, named_id, press_shape, register_stop, widget};
    use craft_ui::testing::input::{key_press, text};
    use craft_ui::testing::pointer::{click, moved, press, release};
    use egui::{Key, Modifiers};

    let play = CommandDef::new("ringHeld.play", "Play", Scope::app()).with_default(Binding::parse("Space").expect("the trial's chord parses"));
    let divider = named_id("held_space_ring_divider");
    let rect = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        let bounds = widget(ui, divider);
        register_stop(ui.ctx(), Stop::new(divider, KeyUse::SPLITTER));
        press_shape(ui, bounds, Sense::CLICK | Sense::TAKE_FOCUS, divider);
        rect.set(bounds);
    };
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(AppCatalog::new(vec![play], 1).expect("the trial's catalog is taken")));
    frames.idle(2, &mut show);
    let space = || vec![key_press(Key::Space, Modifiers::NONE), text(" ")];

    // The cases whose held Space brought the ring back.
    let mut ringed = Vec::new();
    for (name, one_pass) in [("the ring showed already", false), ("the click in the press's pass", true)] {
        click(&mut frames, rect.get().center(), &mut show);
        assert!(is_focused(&frames.ctx, divider), "{name}: the pointer focuses the divider");
        let at = rect.get().center();
        take_output(&frames.ctx);
        if one_pass {
            frames.frame(vec![moved(at)], &mut show);
            let mut events = space();
            events.extend([press(at), release(at)]);
            frames.frame(events, &mut show);
            frames.idle(2, &mut show);
        } else {
            frames.frame(vec![key_press(Key::F8, Modifiers::NONE)], &mut show);
            frames.frame(vec![key_release(Key::F8, Modifiers::NONE)], &mut show);
            frames.frame(space(), &mut show);
            assert!(focus_visible(&frames.ctx, divider), "{name}: the keyboard shows the ring");
            click(&mut frames, at, &mut show);
        }
        assert!(!take_output(&frames.ctx).fired.is_empty(), "{name}: Space runs the command");
        assert!(!focus_visible(&frames.ctx, divider), "{name}: the click hides the ring");
        for _ in 0..3 {
            frames.frame(space(), &mut show);
        }
        if focus_visible(&frames.ctx, divider) {
            ringed.push(name);
        }
        frames.frame(vec![key_release(Key::Space, Modifiers::NONE)], &mut show);
    }
    assert!(ringed.is_empty(), "the held Space brings up no ring: {ringed:?}");
}

/// Presses that reach one pass together: the ring stays away when a command runs for each, an auto-repeat counts with
/// its press, and a key that runs nothing shows it.
#[trial]
fn one_pass_of_keys_shows_the_ring_only_for_a_key_that_is_more_than_a_command() {
    use craft_behavior::{Input, Sense};
    use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
    use craft_ui::runtime::focus::KeyUse;
    use craft_ui::runtime::frame::take_output;
    use craft_ui::testing::focus::{Stop, focus_visible, is_focused, key_release, named_id, press_shape, register_stop, widget};
    use craft_ui::testing::input::{key_press, text};
    use craft_ui::testing::pointer::click;
    use egui::{Key, Modifiers};

    let command = |id, chord| CommandDef::new(id, id, Scope::app()).with_default(Binding::parse(chord).expect("the trial's chord parses"));
    let commands = vec![command("ringPass.play", "Space"), command("ringPass.back", "Shift+Space")];
    let control = named_id("one_pass_ring_control");
    let rect = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        let bounds = widget(ui, control);
        // A stop that reads none of these keys itself.
        register_stop(ui.ctx(), Stop::new(control, KeyUse::of(Input::Display)));
        press_shape(ui, bounds, Sense::CLICK | Sense::TAKE_FOCUS, control);
        rect.set(bounds);
    };
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(AppCatalog::new(commands, 1).expect("the trial's catalog is taken")));
    frames.idle(2, &mut show);

    let press = |key| key_press(key, Modifiers::NONE);
    let release = |key| key_release(key, Modifiers::NONE);
    let back = || key_press(Key::Space, Modifiers::SHIFT);
    let cases = [
        ("two commands", vec![press(Key::Space), text(" "), release(Key::Space), back(), text(" ")], 2, false),
        ("a press and its auto-repeat", vec![press(Key::Space), text(" "), press(Key::Space), text(" ")], 1, false),
        ("a command and a key that runs nothing", vec![press(Key::Space), press(Key::F8)], 1, true),
        ("a key that runs nothing and a command", vec![press(Key::F8), press(Key::Space)], 1, true),
    ];
    for (name, events, fired, shown) in cases {
        click(&mut frames, rect.get().center(), &mut show);
        assert!(is_focused(&frames.ctx, control), "{name}: the pointer focuses the control");
        assert!(!focus_visible(&frames.ctx, control), "{name}: the pointer hides the ring");
        take_output(&frames.ctx);
        frames.frame(events, &mut show);
        assert_eq!(take_output(&frames.ctx).fired.len(), fired, "{name}: the commands that ran");
        assert_eq!(focus_visible(&frames.ctx, control), shown, "{name}");
        frames.frame([Key::Space, Key::F8].map(release).to_vec(), &mut show);
    }
}

#[trial]
fn an_ime_commit_shows_focus_after_a_modified_press() {
    use craft_behavior::{Input, Sense};
    use craft_ui::runtime::focus::KeyUse;
    use craft_ui::testing::focus::{Stop, focus_visible, is_focused, key_release, named_id, press_shape, register_stop, widget};
    use craft_ui::testing::input::key_press;
    use craft_ui::testing::pointer::click;
    use egui::{Event, ImeEvent, Key, Modifiers};

    for mods in [Modifiers::CTRL | Modifiers::ALT, Modifiers::COMMAND] {
        let field = named_id("ime_ring_field");
        let rect = Cell::new(Rect::NOTHING);
        let mut show = |ui: &mut Ui| {
            let bounds = widget(ui, field);
            register_stop(ui.ctx(), Stop::new(field, KeyUse::of(Input::Text)).text());
            press_shape(ui, bounds, Sense::CLICK | Sense::TAKE_FOCUS, field);
            rect.set(bounds);
        };
        let mut frames = Frames::new();
        frames.idle(2, &mut show);
        click(&mut frames, rect.get().center(), &mut show);
        assert!(is_focused(&frames.ctx, field), "the pointer focuses the text stop");
        assert!(!focus_visible(&frames.ctx, field), "the pointer hides the ring");
        frames.frame(vec![key_press(Key::Quote, mods)], &mut show);
        assert!(!focus_visible(&frames.ctx, field), "a chord without a commit stays quiet");
        frames.frame(vec![key_release(Key::Quote, mods)], &mut show);
        frames.frame(vec![key_press(Key::Quote, mods), Event::Ime(ImeEvent::Commit("{".into()))], &mut show);
        assert!(focus_visible(&frames.ctx, field), "the associated input-method commit shows the ring");
    }
}

/// A popover opened with nothing focused closes while a stop in it holds the focus: from the first pass of its exit
/// fade, while its body still draws, the focus is nowhere, so a key pressed during the fade is not the stop's
/// (VectorCraft: Cmd+A after the Artboards flyout closed still selected the list's rows).
#[trial]
fn a_stop_in_a_layer_that_fades_out_loses_the_focus_at_once() {
    use craft_behavior::overlay::{Align, Side};
    use craft_ui::contract::overlay::{Anchor, Place};
    use craft_ui::contract::{Mount, Overlay, Sizing};
    use craft_ui::testing::focus::{AccessActionKind, access_request, focus_visible, is_focused};
    let next = RefCell::new(Seen::default());
    let seen = RefCell::new(Seen::default());
    let (close, drawn) = (Cell::new(false), Cell::new(0u32));
    let mut show = |ui: &mut Ui| {
        Probe::new(&next).id_salt("next").show(ui);
        let overlay = Overlay::popover().place(Place::anchored(Anchor::Rect(Rect::from_min_size(ORIGIN, VIEW)), Side::Below, Align::Start));
        Slab::new(ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content)).id_salt("flyout").show(ui, |ui, cx| {
            drawn.set(drawn.get() + 1);
            if close.get() {
                cx.request_close();
            }
            Probe::new(&seen).label("List").id_salt("list").show(ui);
        });
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let list = seen.borrow().id.expect("the list ran");
    request(&frames.ctx, FocusTarget::Id(list));
    frames.idle(2, &mut show);
    assert_eq!(craft_ui::testing::focus::egui_focused(&frames.ctx), Some(list), "the list took the focus");
    close.set(true);
    frames.idle(1, &mut show);
    close.set(false);
    drawn.set(0);
    frames.idle(1, &mut show);
    assert!(drawn.get() > 0, "the layer still draws its fade");
    assert_eq!(craft_ui::testing::focus::egui_focused(&frames.ctx), None, "the fading layer's stop has no focus");

    let target = next.borrow().id.expect("the next stop ran");
    request(&frames.ctx, FocusTarget::Id(target));
    frames.frame(vec![access_request(AccessActionKind::Focus, list)], show);
    assert!(is_focused(&frames.ctx, target), "a stale request cannot return focus to the fading layer");
    assert!(!focus_visible(&frames.ctx, target), "the stale request cannot show a ring elsewhere");
}
