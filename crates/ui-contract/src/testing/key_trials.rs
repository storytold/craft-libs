//! Trials of the bare-Tab chrome toggle: when a Tab press toggles a window's panels and when it moves focus.

use crate::runtime::commands::{AppCatalog, ChromeCommand, CommandInput, CommandSet as _, EditCommands, TypingRule};
use crate::runtime::egui::fixture::{focus as focus_in_egui, layer_of};
use crate::runtime::env::RootEnv;
use crate::runtime::focus::{
    FocusTarget, KeyUse, enter_row, focused_stop, give_back_bar, host_empty_canvas, leave_row, request, roving_move, take_for_bar,
};
use crate::runtime::frame::{ChromeToggle, take_output};
use crate::runtime::keys::{focus_holds, intents_of, take_shortcuts};
use crate::runtime::replay;
use crate::testing::focus::{Group, Stop, egui_focused, key_release, named_id, press_part, press_shape, register_group, register_stop, widget};
use crate::testing::input::{key_press, key_repeat};
use crate::testing::pointer::{click, moved, press as pointer_press, release};
use crate::testing::{Frames, trial};
use craft_behavior::{Arrows, Input, Intent, MoveMods, NavMove, NavShape, PartKey, PartRef, Roving, Sense};
use craft_keymap::{Chord, Overrides};
use egui::{Id, Key, Modifiers, Rect, Ui, ViewportId};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

fn id(name: &str) -> Id {
    named_id(name)
}

fn stop(ui: &mut Ui, name: &str, keys: KeyUse) {
    widget(ui, id(name));
    register_stop(ui.ctx(), Stop::new(id(name), keys));
}

/// A window with a document canvas, a button and a text field.
fn with_canvas(ui: &mut Ui) {
    stop(ui, "button", KeyUse::of(Input::Pointer));
    stop(ui, "canvas", KeyUse::CANVAS);
    stop(ui, "field", KeyUse::of(Input::Text));
}

/// A window without a canvas: a button and a slider.
fn without_canvas(ui: &mut Ui) {
    stop(ui, "button", KeyUse::of(Input::Pointer));
    stop(ui, "slider", KeyUse::of(Input::Pointer).with_value(true));
}

/// Frames with the app's switch `enabled`, past the first frame that registers the stops.
fn shown(enabled: bool, show: &mut impl FnMut(&mut Ui)) -> Frames {
    let mut frames = Frames::new();
    frames.root({
        let mut root = RootEnv::default();
        root.tab_toggles_chrome = enabled;
        root
    });
    frames.frame(Vec::new(), &mut *show);
    take_output(&frames.ctx);
    frames
}

/// A press of `key` with `modifiers` and its release, in one frame: a second press with no release between is a repeat.
fn press(frames: &mut Frames, show: &mut impl FnMut(&mut Ui), key: Key, modifiers: Modifiers) -> Vec<(ViewportId, ChromeToggle)> {
    frames.frame(vec![key_press(key, modifiers), key_release(key, modifiers)], &mut *show);
    take_output(&frames.ctx).chrome_toggles
}

fn focus_on(frames: &mut Frames, show: &mut impl FnMut(&mut Ui), name: &str) {
    request(&frames.ctx, FocusTarget::Id(id(name)));
    frames.frame(Vec::new(), &mut *show);
    take_output(&frames.ctx);
}

#[trial]
fn tab_in_a_window_with_a_canvas_toggles_that_window_only() {
    let mut show = with_canvas;
    let mut frames = shown(true, &mut show);
    let child = ViewportId::from_hash_of("child window");
    frames.frame_in_viewport(child, Vec::new(), without_canvas);
    take_output(&frames.ctx);
    assert_eq!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE), [(ViewportId::ROOT, ChromeToggle::Panels)], "nothing focused");
    assert_eq!(egui_focused(&frames.ctx), None, "the press moved no focus");
    focus_on(&mut frames, &mut show, "canvas");
    assert_eq!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE), [(ViewportId::ROOT, ChromeToggle::Panels)], "canvas focused");
    assert_eq!(egui_focused(&frames.ctx), Some(id("canvas")));
}

#[trial]
fn tab_in_a_window_with_a_canvas_moves_focus_off_a_control() {
    let mut show = with_canvas;
    let mut frames = shown(true, &mut show);
    focus_on(&mut frames, &mut show, "button");
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty());
    assert_eq!(egui_focused(&frames.ctx), Some(id("canvas")));
    focus_on(&mut frames, &mut show, "field");
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty(), "a text field never loses Tab");
}

/// In a window with a canvas, a component a press focused leaves Tab to the panels' toggle, as clicking a panel's row and
/// pressing Tab hides the panels in Photoshop; one the keyboard or a request focused moves focus on Tab. `focus_holds`
/// names the Tab as the component's exactly when it moves focus.
#[trial]
fn tab_toggles_from_a_pressed_component_and_moves_focus_from_a_requested_one() {
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&at);
    let mut show = move |ui: &mut Ui| {
        let rect = widget(ui, id("button"));
        register_stop(ui.ctx(), Stop::new(id("button"), KeyUse::of(Input::Pointer)));
        press_shape(ui, rect, Sense::CLICK | Sense::TAKE_FOCUS, id("button"));
        seen.set(rect);
        stop(ui, "other", KeyUse::of(Input::Pointer));
        stop(ui, "canvas", KeyUse::CANVAS);
    };
    let mut frames = shown(true, &mut show);
    click(&mut frames, at.get().center(), &mut show);
    take_output(&frames.ctx);
    assert_eq!(egui_focused(&frames.ctx), Some(id("button")), "the press focused the button");
    let tab = Chord::plain(craft_keymap::Key::Tab);
    assert!(!focus_holds(&frames.ctx, tab), "a pressed component leaves Tab to the toggle");
    assert_eq!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE), [(ViewportId::ROOT, ChromeToggle::Panels)], "a pressed component");
    assert_eq!(egui_focused(&frames.ctx), Some(id("button")), "the toggle moved no focus");
    focus_on(&mut frames, &mut show, "other");
    assert!(focus_holds(&frames.ctx, tab), "a requested component's Tab moves focus");
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty(), "a requested component");
    assert_ne!(egui_focused(&frames.ctx), Some(id("other")), "focus left the component");
}

/// How the user reached a component decides its Tab, also after a menu bar took the focus from it and gave it back: a
/// pressed one leaves Tab to the panels' toggle, one a request reached last moves the focus on, and a press on one that
/// has the focus already makes it a pressed one.
#[trial]
fn a_component_the_menu_bar_gives_the_focus_back_to_keeps_what_tab_does_there() {
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&at);
    let mut show = move |ui: &mut Ui| {
        let rect = widget(ui, id("button"));
        register_stop(ui.ctx(), Stop::new(id("button"), KeyUse::of(Input::Pointer)));
        press_shape(ui, rect, Sense::CLICK | Sense::TAKE_FOCUS, id("button"));
        seen.set(rect);
        stop(ui, "bar", KeyUse::of(Input::Pointer));
        stop(ui, "canvas", KeyUse::CANVAS);
    };
    let through_the_bar = |frames: &mut Frames, show: &mut dyn FnMut(&mut Ui)| {
        take_for_bar(&frames.ctx, id("bar"), FocusTarget::Id(id("bar")));
        frames.frame(Vec::new(), &mut *show);
        assert_eq!(egui_focused(&frames.ctx), Some(id("bar")), "the bar takes the focus");
        assert!(give_back_bar(&frames.ctx), "the bar has a component to give the focus back to");
        frames.frame(Vec::new(), &mut *show);
        take_output(&frames.ctx);
        assert_eq!(egui_focused(&frames.ctx), Some(id("button")), "the button has the focus again");
    };
    let mut frames = shown(true, &mut show);
    click(&mut frames, at.get().center(), &mut show);
    through_the_bar(&mut frames, &mut show);
    assert_eq!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE), [(ViewportId::ROOT, ChromeToggle::Panels)], "a pressed component");

    focus_on(&mut frames, &mut show, "canvas");
    focus_on(&mut frames, &mut show, "button");
    through_the_bar(&mut frames, &mut show);
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty(), "a requested component");
    assert_eq!(egui_focused(&frames.ctx), Some(id("bar")), "Tab moved the focus on");

    focus_on(&mut frames, &mut show, "button");
    click(&mut frames, at.get().center(), &mut show);
    take_output(&frames.ctx);
    assert_eq!(
        press(&mut frames, &mut show, Key::Tab, Modifiers::NONE),
        [(ViewportId::ROOT, ChromeToggle::Panels)],
        "a press on the requested component that has the focus"
    );
}

/// The app gives its own widget the focus through egui, so nothing says how the user reached it and Tab moves on. A
/// press on the widget then makes it a pressed one.
#[trial]
fn a_press_on_the_app_s_own_focused_widget_leaves_tab_to_the_panels() {
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&at);
    let mut show = move |ui: &mut Ui| {
        seen.set(widget(ui, id("own")));
        stop(ui, "button", KeyUse::of(Input::Pointer));
        stop(ui, "canvas", KeyUse::CANVAS);
    };
    for pressed in [false, true] {
        let mut frames = shown(true, &mut show);
        focus_in_egui(&frames.ctx, id("own"));
        frames.frame(Vec::new(), &mut show);
        assert_eq!(egui_focused(&frames.ctx), Some(id("own")), "the app's widget has the focus");
        if pressed {
            click(&mut frames, at.get().center(), &mut show);
        }
        take_output(&frames.ctx);
        let toggles = press(&mut frames, &mut show, Key::Tab, Modifiers::NONE);
        assert_eq!(toggles.len(), usize::from(pressed), "Tab hides the panels (after a press: {pressed})");
        assert_eq!(egui_focused(&frames.ctx) == Some(id("own")), pressed, "the focus stays (after a press: {pressed})");
    }
}

/// A press on an arena beside its members, such as on a disabled button of a dock, reaches no member: the one the
/// keyboard focused still passes Tab on.
#[trial]
fn a_press_beside_the_focused_member_of_an_arena_leaves_its_tab() {
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&at);
    let mut show = move |ui: &mut Ui| {
        seen.set(widget(ui, id("arena")));
        register_stop(ui.ctx(), Stop::new(id("member"), KeyUse::of(Input::Pointer)).root(id("arena")));
        stop(ui, "canvas", KeyUse::CANVAS);
    };
    let mut frames = shown(true, &mut show);
    focus_on(&mut frames, &mut show, "member");
    assert_eq!(focused_stop(&frames.ctx), Some((id("member"), None)), "the member has the focus");
    click(&mut frames, at.get().center(), &mut show);
    take_output(&frames.ctx);
    assert_eq!(focused_stop(&frames.ctx), Some((id("member"), None)), "the press leaves the focus there");
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty(), "Tab hides no panel");
    assert_ne!(focused_stop(&frames.ctx), Some((id("member"), None)), "Tab moves the focus on");
}

/// A press on a component beside its parts, such as on a gap or a disabled part, reaches no part: the one the keyboard
/// focused still passes Tab on. A press on the part itself leaves Tab to the panels.
#[trial]
fn a_press_beside_the_focused_part_of_a_component_leaves_its_tab() {
    let part = PartRef::from(PartKey::new("cell"));
    let focused = Some((id("cells"), Some(part)));
    for on_part in [false, true] {
        let at = Rc::new(Cell::new(Rect::NOTHING));
        let seen = Rc::clone(&at);
        let mut show = move |ui: &mut Ui| {
            let rect = widget(ui, id("cells"));
            register_stop(ui.ctx(), Stop::new(id("cells"), KeyUse::of(Input::Pointer)).part(part));
            if on_part {
                press_part(ui, rect, Sense::CLICK | Sense::TAKE_FOCUS, id("cells"), part);
            }
            seen.set(rect);
            stop(ui, "canvas", KeyUse::CANVAS);
        };
        let mut frames = shown(true, &mut show);
        request(&frames.ctx, FocusTarget::Part(id("cells"), part));
        frames.frame(Vec::new(), &mut show);
        assert_eq!(focused_stop(&frames.ctx), focused, "the part has the focus");
        click(&mut frames, at.get().center(), &mut show);
        take_output(&frames.ctx);
        assert_eq!(focused_stop(&frames.ctx), focused, "the press leaves the focus there (on the part: {on_part})");
        let toggles = press(&mut frames, &mut show, Key::Tab, Modifiers::NONE);
        assert_eq!(toggles.len(), usize::from(on_part), "Tab hides the panels (a press on the part: {on_part})");
        assert_eq!(focused_stop(&frames.ctx) == focused, on_part, "the focus stays (a press on the part: {on_part})");
    }
}

/// An arrow or Escape that leaves a row's child for its list is the keyboard reaching the list: Tab moves the focus on
/// from there, though a press had focused the list first.
#[trial]
fn a_list_the_keyboard_comes_back_to_from_a_row_moves_tab_on() {
    for out in ["the first child's back arrow", "leaving the row"] {
        let at = Rc::new(Cell::new(Rect::NOTHING));
        let seen = Rc::clone(&at);
        let mut show = move |ui: &mut Ui| {
            let rect = widget(ui, id("list"));
            register_stop(ui.ctx(), Stop::new(id("list"), KeyUse::of(Input::Pointer)));
            press_shape(ui, rect, Sense::CLICK | Sense::TAKE_FOCUS, id("list"));
            seen.set(rect);
            register_group(ui.ctx(), Group::new(id("row"), Roving::new(NavShape::Flat)).row(id("list")));
            widget(ui, id("eye"));
            register_stop(ui.ctx(), Stop::new(id("eye"), KeyUse::of(Input::Pointer)).in_group(id("row")));
            stop(ui, "canvas", KeyUse::CANVAS);
        };
        let mut frames = shown(true, &mut show);
        click(&mut frames, at.get().center(), &mut show);
        assert!(enter_row(&frames.ctx, id("row")), "the row has a child");
        frames.frame(Vec::new(), &mut show);
        assert_eq!(egui_focused(&frames.ctx), Some(id("eye")), "the row's child has the focus");
        if out == "leaving the row" {
            assert!(leave_row(&frames.ctx, (id("eye"), None)).is_some());
        } else {
            assert!(roving_move(&frames.ctx, (id("eye"), None), NavMove::Back, MoveMods::default(), true).is_some());
        }
        frames.frame(Vec::new(), &mut show);
        take_output(&frames.ctx);
        assert_eq!(egui_focused(&frames.ctx), Some(id("list")), "{out}: the list has the focus");
        assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty(), "{out}: Tab hides no panel");
        assert_ne!(egui_focused(&frames.ctx), Some(id("list")), "{out}: Tab moves the focus on");
    }
}

/// The stop Down goes to from the stop `from`, where a group of `inner` rules is nested in a group of placed rows. Each
/// stop of `stops` has its name, its full place and whether the nested group holds it; only what lies above `visible`
/// shows.
fn down_in_nested_group(inner: Roving, stops: &[(&'static str, Rect, bool)], from: &str, visible: f32) -> Option<Id> {
    let mut show = |ui: &mut Ui| {
        register_group(ui.ctx(), Group::new(id("rows"), Roving::new(NavShape::PlacedRows)));
        register_group(ui.ctx(), Group::new(id("nested"), inner).parent(id("rows")));
        for &(name, _, nested) in stops {
            widget(ui, id(name));
            let group = if nested { "nested" } else { "rows" };
            register_stop(ui.ctx(), Stop::new(id(name), KeyUse::of(Input::Pointer)).in_group(id(group)));
        }
        ui.set_clip_rect(Rect::everything_above(visible));
        for &(name, place, _) in stops {
            press_shape(ui, place, Sense::CLICK, id(name));
        }
    };
    let mut frames = shown(false, &mut show);
    focus_on(&mut frames, &mut show, from);
    assert_eq!(egui_focused(&frames.ctx), Some(id(from)));
    assert!(roving_move(&frames.ctx, (id(from), None), NavMove::Down, MoveMods::default(), true).is_some(), "a group takes the move");
    frames.frame(Vec::new(), &mut show);
    egui_focused(&frames.ctx)
}

/// A spatial group in a group of placed rows weighs the visible part of its members, as it does on its own: Down goes to
/// a tall control whose visible part is under the lead, not to the one beside it, though the middle of the whole tall
/// control is farther.
#[trial]
fn a_spatial_group_in_placed_rows_goes_by_what_shows_of_its_members() {
    let stops = [
        ("lead", Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(20.0, 20.0)), true),
        ("tall", Rect::from_min_size(egui::pos2(0.0, 30.0), egui::vec2(20.0, 170.0)), true),
        ("beside", Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(20.0, 20.0)), true),
    ];
    assert_eq!(down_in_nested_group(Roving::new(NavShape::Spatial), &stops, "lead", 60.0), Some(id("tall")));
}

/// A move the nested group leaves to the group of placed rows goes by the whole shape of each member: Down reaches the
/// control under the lead at the foot of a tall one, though it is out of view and the tall one shows.
#[trial]
fn a_move_out_of_a_nested_group_goes_by_the_whole_members_of_the_placed_rows() {
    let sideways = Roving::new(NavShape::Flat).arrows(Arrows::Horizontal);
    let stops = [
        ("lead", Rect::from_min_size(egui::pos2(24.0, 0.0), egui::vec2(20.0, 20.0)), true),
        ("tall", Rect::from_min_size(egui::pos2(0.0, 24.0), egui::vec2(20.0, 176.0)), false),
        ("foot", Rect::from_min_size(egui::pos2(24.0, 150.0), egui::vec2(20.0, 20.0)), false),
    ];
    assert_eq!(down_in_nested_group(sideways, &stops, "lead", 60.0), Some(id("foot")));
}

/// Each window keeps how its own components were reached: a press in one window turns no Tab of another window's
/// component into the panels' toggle.
#[trial]
fn a_press_in_one_window_changes_no_tab_of_another() {
    let mut show = with_canvas;
    let mut frames = shown(true, &mut show);
    let child = ViewportId::from_hash_of("child window");
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&at);
    let palette = move |ui: &mut Ui| {
        let rect = widget(ui, id("swatch"));
        register_stop(ui.ctx(), Stop::new(id("swatch"), KeyUse::of(Input::Pointer)));
        press_shape(ui, rect, Sense::CLICK | Sense::TAKE_FOCUS, id("swatch"));
        seen.set(rect);
        stop(ui, "child canvas", KeyUse::CANVAS);
    };
    frames.frame_in_viewport(child, Vec::new(), &palette);
    focus_on(&mut frames, &mut show, "button");
    let point = at.get().center();
    for event in [moved(point), pointer_press(point), release(point)] {
        frames.frame_in_viewport(child, vec![event], &palette);
    }
    take_output(&frames.ctx);
    let tab = || vec![key_press(Key::Tab, Modifiers::NONE), key_release(Key::Tab, Modifiers::NONE)];
    frames.frame_in_viewport(child, tab(), &palette);
    assert_eq!(take_output(&frames.ctx).chrome_toggles, [(child, ChromeToggle::Panels)], "the window whose component was pressed");
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty(), "the window whose component was requested");
}

/// A text field keeps Tab for going to the next field however it got the focus: clicking into a value, typing and
/// pressing Tab commits it and moves on, as in Photoshop.
#[trial]
fn tab_moves_focus_from_a_pressed_text_field() {
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&at);
    let mut show = move |ui: &mut Ui| {
        let rect = widget(ui, id("field"));
        register_stop(ui.ctx(), Stop::new(id("field"), KeyUse::of(Input::Text)));
        press_shape(ui, rect, Sense::CLICK | Sense::TAKE_FOCUS, id("field"));
        seen.set(rect);
        stop(ui, "other", KeyUse::of(Input::Pointer));
        stop(ui, "canvas", KeyUse::CANVAS);
    };
    let mut frames = shown(true, &mut show);
    click(&mut frames, at.get().center(), &mut show);
    take_output(&frames.ctx);
    assert_eq!(egui_focused(&frames.ctx), Some(id("field")), "the press focused the field");
    assert!(focus_holds(&frames.ctx, Chord::plain(craft_keymap::Key::Tab)), "the field's Tab moves focus");
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty(), "a pressed text field toggles nothing");
    assert_ne!(egui_focused(&frames.ctx), Some(id("field")), "focus left the field");
}

/// A component that declares `KeyUse::tab_moves_on` keeps Tab for moving the focus after a press focused it, where
/// another pressed control leaves it to the panels' toggle (storytold/photocraft#27802).
#[trial]
fn tab_moves_focus_from_a_pressed_component_that_declares_it() {
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&at);
    let mut show = move |ui: &mut Ui| {
        let rect = widget(ui, id("dropdown"));
        register_stop(ui.ctx(), Stop::new(id("dropdown"), KeyUse::of(Input::Pointer).with_tab_moves_on()));
        press_shape(ui, rect, Sense::CLICK | Sense::TAKE_FOCUS, id("dropdown"));
        seen.set(rect);
        stop(ui, "other", KeyUse::of(Input::Pointer));
        stop(ui, "canvas", KeyUse::CANVAS);
    };
    let mut frames = shown(true, &mut show);
    click(&mut frames, at.get().center(), &mut show);
    take_output(&frames.ctx);
    assert_eq!(egui_focused(&frames.ctx), Some(id("dropdown")), "the press focused the dropdown");
    assert!(focus_holds(&frames.ctx, Chord::plain(craft_keymap::Key::Tab)), "the dropdown's Tab moves focus");
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty(), "Tab toggles nothing");
    assert_eq!(egui_focused(&frames.ctx), Some(id("other")), "focus went to the next stop");
}

/// Read-only text a press focused to select from (a label's selection part, a stop only a press reaches) is no text
/// field: Tab toggles the panels from it, as from any pressed control. Guards against a toggle that read every stop of
/// the text class as a field that keeps Tab for the next field.
#[trial]
fn tab_toggles_from_pressed_read_only_text() {
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&at);
    let mut show = move |ui: &mut Ui| {
        let rect = widget(ui, id("label"));
        register_stop(ui.ctx(), Stop::new(id("label"), KeyUse::of(Input::Text)).press_only());
        press_shape(ui, rect, Sense::CLICK | Sense::TAKE_FOCUS, id("label"));
        seen.set(rect);
        stop(ui, "canvas", KeyUse::CANVAS);
    };
    let mut frames = shown(true, &mut show);
    click(&mut frames, at.get().center(), &mut show);
    take_output(&frames.ctx);
    assert_eq!(egui_focused(&frames.ctx), Some(id("label")), "the press focused the text");
    assert_eq!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE), [(ViewportId::ROOT, ChromeToggle::Panels)], "pressed read-only text");
    assert_eq!(egui_focused(&frames.ctx), Some(id("label")), "the toggle moved no focus");
}

#[trial]
fn tab_in_a_window_without_a_canvas_moves_focus() {
    let mut show = without_canvas;
    let mut frames = shown(true, &mut show);
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty(), "nothing focused");
    assert_eq!(egui_focused(&frames.ctx), Some(id("button")));
    focus_on(&mut frames, &mut show, "slider");
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty(), "a slider");
    assert_ne!(egui_focused(&frames.ctx), Some(id("slider")), "focus left the slider");
}

#[trial]
fn a_repeated_tab_toggles_nothing_and_moves_no_focus() {
    let mut show = with_canvas;
    let mut frames = shown(true, &mut show);
    frames.frame(vec![key_repeat(Key::Tab, Modifiers::NONE)], &mut show);
    assert!(take_output(&frames.ctx).chrome_toggles.is_empty());
    assert_eq!(egui_focused(&frames.ctx), None);
}

/// A window whose document area shows no document toggles its panels with Tab, though it has no canvas; Shift+Tab, a Tab
/// from a control the keyboard focused and a window that no longer shows the empty area move the focus.
#[trial]
fn tab_in_a_window_with_an_empty_document_area_toggles_the_panels() {
    let empty = Rc::new(Cell::new(true));
    let shows = Rc::clone(&empty);
    let mut show = move |ui: &mut Ui| {
        without_canvas(ui);
        if shows.get() {
            host_empty_canvas(ui.ctx());
        }
    };
    let mut frames = shown(true, &mut show);
    for _ in 0..2 {
        assert_eq!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE), [(ViewportId::ROOT, ChromeToggle::Panels)], "nothing focused");
        assert_eq!(egui_focused(&frames.ctx), None, "the press moved no focus");
    }
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::SHIFT).is_empty(), "Shift+Tab toggles nothing");
    assert_eq!(egui_focused(&frames.ctx), Some(id("slider")), "Shift+Tab moves the focus to the last control");
    focus_on(&mut frames, &mut show, "button");
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty(), "a control the keyboard focused");
    assert_eq!(egui_focused(&frames.ctx), Some(id("slider")), "Tab moves the focus on");

    let mut frames = shown(true, &mut show);
    let tabs = [Modifiers::SHIFT, Modifiers::NONE].map(|mods| [key_press(Key::Tab, mods), key_release(Key::Tab, mods)]);
    frames.frame(tabs.concat(), &mut show);
    assert!(take_output(&frames.ctx).chrome_toggles.is_empty(), "a Tab in the frame of the Shift+Tab that moved the focus moves it on");

    let mut frames = shown(true, &mut show);
    empty.set(false);
    frames.idle(1, &mut show);
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty(), "the area no longer shows empty");
    assert_eq!(egui_focused(&frames.ctx), Some(id("button")), "Tab moves the focus into the window");
}

/// With the menu bar outside the window (macOS), hiding the panels can leave a window with no stop: Tab still brings the
/// panels back, and Shift+Tab, or Tab in an app that turned the toggle off, stays the app's own.
#[trial]
fn tab_in_an_empty_document_area_with_no_stop_toggles_the_panels() {
    let reached = Rc::new(Cell::new(false));
    let sink = Rc::clone(&reached);
    let mut show = move |ui: &mut Ui| {
        host_empty_canvas(ui.ctx());
        sink.set(ui.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::Key { key: Key::Tab, pressed: true, .. }))));
    };
    let mut frames = shown(true, &mut show);
    assert_eq!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE), [(ViewportId::ROOT, ChromeToggle::Panels)]);
    assert!(!reached.get(), "the toggling Tab does not reach the app");
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::SHIFT).is_empty());
    assert!(reached.get(), "Shift+Tab reaches the app");

    let mut frames = shown(false, &mut show);
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty());
    assert!(reached.get(), "with the toggle off, Tab reaches the app");

    let mut overrides = Overrides::default();
    overrides.insert(ChromeCommand::TogglePanels.id(), vec!["F9".to_owned()]);
    let mut frames = shown(true, &mut show);
    frames.commands(CommandInput::new().overrides(Arc::new(overrides)));
    frames.frame(Vec::new(), &mut show);
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty());
    assert!(reached.get(), "with the command on another key, Tab reaches the app");
}

/// A settled view that declared the empty document area declares it again when it replays.
#[trial]
fn a_replayed_view_declares_its_empty_document_area_again() {
    let mut frames = shown(true, &mut without_canvas);
    let mut record = None;
    frames.frame(Vec::new(), |ui| {
        without_canvas(ui);
        replay::open(ui.ctx());
        host_empty_canvas(ui.ctx());
        record = Some(replay::close(ui.ctx(), layer_of(ui)));
    });
    let mut show = move |ui: &mut Ui| {
        without_canvas(ui);
        if let Some(record) = &record {
            replay::replay(ui.ctx(), record, &egui::RecordShift::none(Rect::EVERYTHING));
        }
    };
    frames.frame(Vec::new(), &mut show);
    take_output(&frames.ctx);
    assert_eq!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE), [(ViewportId::ROOT, ChromeToggle::Panels)]);
}

#[trial]
fn a_rebound_command_fires_on_its_new_key_and_tab_then_moves_focus() {
    let mut overrides = Overrides::default();
    overrides.insert(ChromeCommand::TogglePanels.id(), vec!["F9".to_owned()]);
    let mut show = with_canvas;
    let mut frames = Frames::new();
    frames.root({
        let mut root = RootEnv::default();
        root.tab_toggles_chrome = true;
        root
    });
    frames.commands(CommandInput::new().overrides(Arc::new(overrides)));
    frames.frame(Vec::new(), &mut show);
    take_output(&frames.ctx);
    assert_eq!(press(&mut frames, &mut show, Key::F9, Modifiers::NONE), [(ViewportId::ROOT, ChromeToggle::Panels)]);
    assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty());
    assert_eq!(egui_focused(&frames.ctx), Some(id("button")), "Tab moves focus once its command is rebound");
}

/// The window's toggles from a press of F7, the key its Show or Hide Panels command is rebound to, under an app catalog
/// whose typing rule lets nothing fire while typing (`TypingRule::AllWait`), with the stop `focused` holding the keys,
/// or nothing focused.
fn chrome_key_under_all_wait(focused: Option<&str>) -> Vec<(ViewportId, ChromeToggle)> {
    let mut overrides = Overrides::default();
    overrides.insert(ChromeCommand::TogglePanels.id(), vec!["F7".to_owned()]);
    let Ok(catalog) = AppCatalog::new(Vec::new(), 1) else { return Vec::new() };
    let mut show = with_canvas;
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog.typing_rule(TypingRule::AllWait)).overrides(Arc::new(overrides)));
    frames.frame(Vec::new(), &mut show);
    take_output(&frames.ctx);
    if let Some(name) = focused {
        focus_on(&mut frames, &mut show, name);
    }
    press(&mut frames, &mut show, Key::F7, Modifiers::NONE)
}

/// A chrome command's key waits for a text field that has the keys as every command's key does under the app's typing
/// rule: with `AllWait` a bound function key does not toggle the panels while the field is focused (production
/// TextureCraft runs no shortcut while typing), and toggles them with nothing focused.
#[trial]
fn a_chrome_key_waits_for_a_text_field_under_the_typing_rule() {
    assert!(chrome_key_under_all_wait(Some("field")).is_empty(), "F7 in the focused field toggles nothing");
    assert_eq!(chrome_key_under_all_wait(None), [(ViewportId::ROOT, ChromeToggle::Panels)], "with nothing focused F7 toggles the panels");
}

/// What a press of Ctrl+Shift+K gave the stop `name`: the chords it took, and the shortcut events left to the
/// application's commands.
fn press_k(name: &str) -> (Vec<craft_keymap::Chord>, usize) {
    let taken = std::rc::Rc::new(std::cell::RefCell::new((Vec::new(), 0)));
    let sink = std::rc::Rc::clone(&taken);
    let stop_id = id(name);
    let mut show = move |ui: &mut Ui| {
        stop(ui, "button", KeyUse::of(Input::Pointer));
        stop(ui, "recorder", KeyUse::RECORDER);
        let mut intents = intents_of(ui.ctx(), Some(stop_id), false);
        let chords = intents.take_chords();
        if !chords.is_empty() {
            let shortcuts = take_shortcuts(ui.ctx()).keys.len();
            *sink.borrow_mut() = (chords, shortcuts);
        }
    };
    let mut frames = shown(false, &mut show);
    focus_on(&mut frames, &mut show, name);
    frames.frame(vec![key_press(Key::K, Modifiers::COMMAND | Modifiers::SHIFT)], &mut show);

    taken.borrow().clone()
}

#[trial]
fn a_recorder_reads_a_press_as_one_chord_and_no_command_runs() {
    let chord = craft_keymap::Chord { mods: craft_keymap::Mods { shift: true, ..craft_keymap::Mods::CMD }, key: craft_keymap::Key::K };
    assert_eq!(press_k("recorder"), (vec![chord], 0), "the recorder owns the press");
    assert_eq!(press_k("button").0, Vec::new(), "no other role reads chords");
}

/// With nothing focused, the window's document canvas takes the arrows' nudge and an unbound Page Up, as while it has
/// the focus; the press is its alone, so no app shortcut runs with it as well (a page view would turn twice). A page key
/// the app binds to a command that runs is the app's (Page Down to the next artboard). Without a canvas every press is
/// the app's.
#[trial]
fn an_unfocused_press_the_window_canvas_takes_reaches_no_app_shortcut() {
    let paged = Rc::new(Cell::new(0));
    let canvas = Rc::new(Cell::new(true));
    let (sink, shows) = (Rc::clone(&paged), Rc::clone(&canvas));
    let mut show = move |ui: &mut Ui| {
        stop(ui, "button", KeyUse::of(Input::Pointer));
        if shows.get() {
            stop(ui, "canvas", KeyUse::CANVAS);
        }
        let mut intents = intents_of(ui.ctx(), Some(id("canvas")), false);
        for page in [craft_behavior::NavMove::PageDown, craft_behavior::NavMove::PageUp] {
            if intents.take(Intent::Move(page, craft_behavior::MoveMods::PLAIN)) {
                sink.set(sink.get() + 1);
            }
        }
    };
    let mut bound = Overrides::default();
    bound.insert(EditCommands::Delete.id(), vec!["PageDown".to_owned()]);
    bound.insert(EditCommands::SelectAll.id(), vec!["Right".to_owned()]);
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().overrides(Arc::new(bound)));
    frames.frame(Vec::new(), &mut show);
    take_output(&frames.ctx);
    let fired = |frames: &mut Frames, show: &mut dyn FnMut(&mut Ui), key: Key| {
        frames.frame(vec![key_press(key, Modifiers::NONE), key_release(key, Modifiers::NONE)], &mut *show);
        frames.frame(Vec::new(), &mut *show);
        take_output(&frames.ctx).fired.len()
    };
    assert_eq!(fired(&mut frames, &mut show, Key::ArrowRight), 0, "the arrow is the canvas's nudge");
    assert_eq!(fired(&mut frames, &mut show, Key::PageUp), 0, "the unbound Page Up is the canvas's");
    assert_eq!(paged.get(), 1, "the canvas pages");
    assert_eq!(fired(&mut frames, &mut show, Key::PageDown), 1, "the bound Page Down is the app's");
    assert_eq!(paged.get(), 1, "the canvas does not page with it");
    canvas.set(false);
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    let presses = [Key::PageDown, Key::ArrowRight].map(|key| fired(&mut frames, &mut show, key));
    assert_eq!(presses, [1, 1], "without a canvas both presses are the app's");
}

/// Alt with a key of the window's document canvas runs the Alt variant of the command bound to the key, focused or
/// not, as the key itself runs the command. A command without a variant leaves the Alt press alone.
#[trial]
fn the_window_canvas_leaves_an_alt_press_to_the_variant_of_a_bound_command() {
    use crate::runtime::commands::{Binding, CommandDef, Scope};
    let keys = [
        (Key::PageUp, "PageUp", Modifiers::NONE),
        (Key::Home, "Home", Modifiers::NONE),
        (Key::Enter, "Cmd+Enter", Modifiers::COMMAND),
        (Key::ArrowUp, "Cmd+Up", Modifiers::COMMAND),
    ];
    for (key, chord, mods) in keys {
        for (focused, has_variant) in [(false, true), (true, true), (false, false), (true, false)] {
            let case = format!("{chord}, focused: {focused}, variant: {has_variant}");
            let catalog = Binding::parse(chord).ok().and_then(|binding| {
                let def = CommandDef::new("trialVariant.step", "Step", Scope::app()).with_default(binding);
                AppCatalog::new(vec![if has_variant { def.with_alt_variant() } else { def }], 1).ok()
            });
            assert!(catalog.is_some(), "{case}: the trial's catalog is valid");
            let mut show = with_canvas;
            let mut frames = Frames::new();
            if let Some(catalog) = catalog {
                frames.commands(CommandInput::new().catalog(catalog));
            }
            frames.frame(Vec::new(), &mut show);
            if focused {
                focus_on(&mut frames, &mut show, "canvas");
            }
            take_output(&frames.ctx);
            let mut fired = |mods: Modifiers| {
                frames.frame(vec![key_press(key, mods), key_release(key, mods)], &mut show);
                frames.frame(Vec::new(), &mut show);
                take_output(&frames.ctx).fired.into_iter().map(|fired| fired.alt_variant).collect::<Vec<_>>()
            };
            assert_eq!(fired(mods), [false], "{case}: the key runs the command");
            assert_eq!(fired(mods | Modifiers::ALT), vec![true; usize::from(has_variant)], "{case}: with Alt");
        }
    }
}

/// An Alt chord bound in another panel goes before the Alt variant of the application's command, so with nothing
/// focused the window's document canvas nudges on it, as on any chord of another panel. Without that panel the variant
/// runs.
#[trial]
fn the_window_canvas_nudges_on_an_alt_chord_another_panel_binds() {
    use crate::runtime::commands::{Binding, CommandDef, Scope, WindowCommand, register_instance};
    use crate::runtime::focus::NudgeMods;
    let catalog = Binding::parse("Cmd+Up").ok().zip(Binding::parse("Cmd+Alt+Up").ok()).and_then(|(plain, alt)| {
        let step = CommandDef::new("trialExact.step", "Step", Scope::app()).with_default(plain).with_alt_variant();
        AppCatalog::new(vec![step], 1).ok().map(|catalog| catalog.replace_defaults(WindowCommand::Move.id(), vec![alt]))
    });
    assert!(catalog.is_some(), "the trial's catalog is valid");
    for panel in [true, false] {
        let nudged = Rc::new(Cell::new(0));
        let sink = Rc::clone(&nudged);
        let mut show = move |ui: &mut Ui| {
            if panel {
                register_instance(ui.ctx(), WindowCommand::SCOPE, id("panel"));
            }
            stop(ui, "canvas", KeyUse::CANVAS.with_nudge_mods(NudgeMods::ALL));
            if intents_of(ui.ctx(), None, false).take_nudge().is_some() {
                sink.set(sink.get() + 1);
            }
        };
        let mut frames = Frames::new();
        if let Some(catalog) = &catalog {
            frames.commands(CommandInput::new().catalog(catalog.clone()));
        }
        frames.idle(2, &mut show);
        take_output(&frames.ctx);
        let mods = Modifiers::COMMAND | Modifiers::ALT;
        frames.frame(vec![key_press(Key::ArrowUp, mods), key_release(Key::ArrowUp, mods)], &mut show);
        frames.frame(Vec::new(), &mut show);
        let variants: Vec<bool> = take_output(&frames.ctx).fired.into_iter().map(|fired| fired.alt_variant).collect();
        assert_eq!((nudged.get(), variants), if panel { (1, Vec::new()) } else { (0, vec![true]) }, "the other panel is shown: {panel}");
    }
}

/// A recorder holds every press: the app reads none from egui's input, and `focus_holds` answers so before the press.
#[trial]
fn a_recorder_holds_its_presses_from_the_app() {
    let saw = std::cell::Cell::new(false);
    let mut show = |ui: &mut Ui| {
        stop(ui, "button", KeyUse::of(Input::Pointer));
        stop(ui, "recorder", KeyUse::RECORDER);
        saw.set(saw.get() || ui.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::Key { key: Key::K, pressed: true, .. }))));
    };
    let mut frames = shown(false, &mut show);
    focus_on(&mut frames, &mut show, "recorder");
    let chord = craft_keymap::Chord { mods: craft_keymap::Mods { shift: true, ..craft_keymap::Mods::CMD }, key: craft_keymap::Key::K };
    assert!(crate::runtime::keys::focus_holds(&frames.ctx, chord), "the recorder names the chord as its own");
    frames.frame(vec![key_press(Key::K, Modifiers::COMMAND | Modifiers::SHIFT)], &mut show);
    assert!(!saw.get(), "the app reads no press the recorder holds");
}

// A dialog opened in a pass takes that pass's Escape, also when the press that opened it moved focus off the stop the
// Escape was routed to: the stop it left gets no Cancel.
#[trial]
fn a_dialog_opened_in_a_pass_takes_its_escape_after_focus_moved() {
    let opens = std::rc::Rc::new(std::cell::Cell::new(false));
    let cancels = std::rc::Rc::new(std::cell::Cell::new(0));
    let (open, seen) = (std::rc::Rc::clone(&opens), std::rc::Rc::clone(&cancels));
    let mut show = move |ui: &mut Ui| {
        stop(ui, "button", KeyUse::of(Input::Pointer));
        stop(ui, "canvas", KeyUse::CANVAS);
        if open.get() {
            // The press on the button that opens the dialog takes focus first.
            request(ui.ctx(), FocusTarget::Id(id("button")));
            crate::runtime::overlay::take_keys_for_new_dialog(ui.ctx());
        }
        if intents_of(ui.ctx(), Some(id("canvas")), false).untaken(&Intent::Cancel) {
            seen.set(seen.get() + 1);
        }
    };
    let mut frames = shown(false, &mut show);
    focus_on(&mut frames, &mut show, "canvas");
    press(&mut frames, &mut show, Key::Escape, Modifiers::NONE);
    assert_eq!(cancels.get(), 1, "with no dialog opening, the focused canvas gets the Escape");
    focus_on(&mut frames, &mut show, "canvas");
    opens.set(true);
    press(&mut frames, &mut show, Key::Escape, Modifiers::NONE);
    assert_eq!(cancels.get(), 1, "the dialog opened in the pass takes it");
}

/// A bare Tab that an app command took from Toggle Panels (the window shortcut yields its default chord to the app's
/// binding) runs that command where Tab would toggle the panels, and still moves focus from a text field. Guards
/// against a Tab gate that only took chrome commands, so an app command bound to Tab never ran.
#[trial]
fn tab_runs_the_app_command_bound_to_it_where_it_would_toggle_the_panels() {
    use crate::runtime::commands::{AppCatalog, Binding, CommandDef, Scope};
    let catalog = Binding::parse("Tab")
        .ok()
        .and_then(|binding| AppCatalog::new(vec![CommandDef::new("trialTab.dock", "Dock", Scope::app()).with_default(binding)], 1).ok());
    assert!(catalog.is_some(), "the trial's catalog is valid");
    let mut show = with_canvas;
    let mut frames = Frames::new();
    frames.root({
        let mut root = RootEnv::default();
        root.tab_toggles_chrome = true;
        root
    });
    if let Some(catalog) = catalog {
        frames.commands(CommandInput::new().catalog(catalog));
    }
    frames.frame(Vec::new(), &mut show);
    take_output(&frames.ctx);
    let mut tab = |frames: &mut Frames| {
        frames.frame(vec![key_press(Key::Tab, Modifiers::NONE), key_release(Key::Tab, Modifiers::NONE)], &mut show);
        let out = take_output(&frames.ctx);
        (out.chrome_toggles, out.fired.into_iter().map(|fired| fired.command.id).collect::<Vec<_>>())
    };
    assert_eq!(tab(&mut frames), (Vec::new(), vec!["trialTab.dock".to_owned()]), "nothing focused: the app's command runs");
    assert_eq!(egui_focused(&frames.ctx), None, "and the press moved no focus");
    focus_on(&mut frames, &mut with_canvas, "field");
    assert!(tab(&mut frames).1.is_empty(), "a text field keeps Tab as its focus move");
}

/// A focused editor that keeps Tab (`KeyUse::CODE`: a canvas text box or a code editor, where Tab types) takes the press
/// as its own `Intent::Tab`; the window's panels stay, whether or not the app turned the Tab toggle on and whether or not
/// the window has a canvas. Guards against the shortcut leg toggling the chrome on the press the editor kept.
#[trial]
fn tab_in_an_editor_that_keeps_tab_toggles_nothing() {
    for (enabled, canvas) in [(false, false), (true, true)] {
        let tabs = Rc::new(Cell::new(0));
        let sink = Rc::clone(&tabs);
        let mut show = move |ui: &mut Ui| {
            if canvas {
                with_canvas(ui)
            } else {
                without_canvas(ui)
            }
            stop(ui, "editor", KeyUse::CODE);
            if intents_of(ui.ctx(), Some(id("editor")), false).take(Intent::Tab) {
                sink.set(sink.get() + 1);
            }
        };
        let mut frames = shown(enabled, &mut show);
        focus_on(&mut frames, &mut show, "editor");
        let case = format!("toggle on: {enabled}, canvas: {canvas}");
        assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::NONE).is_empty(), "{case}: Tab toggled the panels");
        assert!(press(&mut frames, &mut show, Key::Tab, Modifiers::SHIFT).is_empty(), "{case}: Shift+Tab toggled the panels");
        assert_eq!(tabs.get(), 1, "{case}: the editor took the Tab");
        assert_eq!(egui_focused(&frames.ctx), Some(id("editor")), "{case}: the editor kept the focus");
    }
}
