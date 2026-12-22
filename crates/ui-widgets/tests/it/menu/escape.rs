//! Escape with a menu open: the menu on top takes it before whatever is below, wherever the focus is. A menu whose rows
//! are all disabled has no row to focus, so the focus stays where it was when the menu opened.

use craft_ui::buttons::{Button, ToggleButton};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _, Trigger};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::popover::Popover;
use craft_ui::runtime::focus::{FocusTarget, KeyUse, host_canvas, request};
use craft_ui::runtime::keys::{Intent, with_window_intents};
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Id, Key, Modifiers, Pos2, Rect, Ui, vec2};
use std::cell::Cell;
use std::rc::Rc;

/// What the menu opens over, with the focus on it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Below {
    /// A button of the window.
    Window,
    /// A button in a popover.
    Popover,
    /// The app's own egui canvas, which reads its keys from egui.
    Canvas,
}

/// What the layers below the menu saw.
#[derive(Default)]
struct Seen {
    target: Cell<Option<(Id, Rect)>>,
    popover: Cell<bool>,
    /// The picks of "Rename".
    picks: Cell<usize>,
    /// The Escapes that reached the app: as a cancel of the window, or in egui's input.
    escapes: Cell<usize>,
}

struct Rig {
    fixture: Fixture,
    seen: Rc<Seen>,
}

/// A context menu of a "Rename" row and a "Delete" row, each enabled as `enabled` says, on a target over `below`. The
/// app reads the Escape no component took last in its UI.
fn rig(below: Below, enabled: [bool; 2]) -> Rig {
    rig_with(below, enabled, None)
}

/// [`rig`], with a "More" row whose submenu holds an "Extra" row, enabled as `extra` says.
fn rig_with(below: Below, enabled: [bool; 2], extra: Option<bool>) -> Rig {
    let seen = Rc::new(Seen::default());
    seen.popover.set(true);
    let shown = Rc::clone(&seen);
    let picked = Rc::clone(&seen);
    let menu = move |ui: &mut Ui, target: &egui::Response| {
        Menu::context("Preset menu", target).show(ui, |ui, _| {
            if MenuItem::new("Rename").enabled(enabled[0]).show(ui).ran {
                picked.picks.set(picked.picks.get() + 1);
            }
            MenuItem::new("Delete").enabled(enabled[1]).show(ui);
            if let Some(extra) = extra {
                Menu::submenu_row(ui, "More", |ui, _| {
                    MenuItem::new("Extra").enabled(extra).show(ui);
                });
            }
        });
    };
    let mut fixture = Fixture::new(move |ui| {
        match below {
            Below::Window => {
                let target = Button::new("Preset").show(ui);
                shown.target.set(Some((target.id, target.rect)));
                menu(ui, &target);
            }
            Below::Popover => {
                let opener = Button::new("Options").show(ui);
                let mut open = shown.popover.get();
                Popover::new("Print options", Bind::bound(&mut open)).opened_by(&opener).show(ui, |ui, _| {
                    let target = Button::new("Preset").show(ui);
                    shown.target.set(Some((target.id, target.rect)));
                    menu(ui, &target);
                });
                shown.popover.set(open);
            }
            Below::Canvas => {
                let (rect, _) = ui.allocate_exact_size(vec2(200.0, 120.0), egui::Sense::hover());
                let target = ui.interact(rect, Id::unique("escape canvas"), egui::Sense::click());
                host_canvas(ui.ctx(), target.id, KeyUse::CANVAS);
                shown.target.set(Some((target.id, target.rect)));
                menu(ui, &target);
            }
        }
        let cancelled = with_window_intents(ui.ctx(), false, |intents| intents.take(Intent::Cancel));
        if cancelled || ui.input(|input| input.key_pressed(Key::Escape)) {
            shown.escapes.set(shown.escapes.get() + 1);
        }
    });
    fixture.settle();
    Rig { fixture, seen }
}

impl Rig {
    fn target(&self) -> (Id, Rect) {
        self.seen.target.get().expect("the target is shown")
    }

    fn focus_target(&mut self) {
        let (target, _) = self.target();
        request(self.fixture.ctx(), FocusTarget::Id(target));
        self.fixture.settle();
        assert_eq!(self.focused(), Some(target), "premise: the target has the focus");
    }

    fn focused(&self) -> Option<Id> {
        self.fixture.focused_stop().map(|(id, _)| id)
    }

    fn escape(&mut self) {
        self.seen.escapes.set(0);
        self.fixture.key(Key::Escape, Modifiers::NONE).settle();
    }

    fn menu_open(&self) -> bool {
        self.fixture.by_label("Rename").is_some()
    }
}

/// One press of Escape and its release: a second press with no release between is a repeat.
fn tap() -> Vec<Event> {
    vec![key_press(Key::Escape, Modifiers::NONE), key_release(Key::Escape, Modifiers::NONE)]
}

fn right_click(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
}

/// One Escape closes the menu alone, whichever of its rows are disabled, whatever it opened over and whether the pointer
/// or the keyboard opened it. The next Escape is for what is below.
#[trial]
fn escape_closes_an_open_menu_before_what_is_below_it() {
    for below in [Below::Window, Below::Popover, Below::Canvas] {
        for enabled in [[true, true], [false, true], [false, false]] {
            for keyboard in [false, true] {
                // The app's own canvas opens its menu by the pointer.
                if keyboard && below == Below::Canvas {
                    continue;
                }
                let case = format!("{below:?}, rows enabled {enabled:?}, keyboard {keyboard}");
                let mut rig = rig(below, enabled);
                rig.focus_target();
                let (target, rect) = rig.target();
                if keyboard {
                    rig.fixture.key(Key::F10, Modifiers::SHIFT).settle();
                } else {
                    right_click(&mut rig.fixture, rect.center());
                }
                assert!(rig.menu_open(), "{case}: premise: the menu is open");
                assert_eq!(rig.focused() == Some(target), enabled == [false, false], "{case}: premise: only a row that can run takes the focus");

                rig.escape();
                assert!(!rig.menu_open(), "{case}: the first Escape closes the menu");
                assert!(rig.seen.popover.get(), "{case}: the first Escape leaves the popover open");
                assert_eq!(rig.seen.escapes.get(), 0, "{case}: the app gets no Escape that closed a menu");
                assert_eq!(rig.focused(), Some(target), "{case}: the focus is on the target");

                rig.escape();
                if below == Below::Popover {
                    assert!(!rig.seen.popover.get(), "{case}: the next Escape closes the popover");
                } else {
                    assert!(rig.seen.escapes.get() > 0, "{case}: the next Escape reaches the app");
                }
            }
        }
    }
}

/// Escapes that come one frame after another, with no frame between, and Escapes of one frame: each closes one level, and
/// the first one after the last level is the app's.
///
/// | On top | The focus | The last frame closed | The next Escape |
/// |---|---|---|---|
/// | submenu | the menu before, or the submenu | nothing | closes the submenu |
/// | menu | the menu, the closed submenu, or the popover | the submenu | closes the menu |
/// | popover | the popover, or the closed menu | the menu | closes the popover |
/// | nothing | the window, or the closed popover | the popover | reaches the app |
#[trial]
fn each_of_a_run_of_escapes_closes_one_level() {
    // The rows' enabled states and the submenu's, with how many levels are open over the window.
    for (enabled, extra, levels) in
        [([false, false], None, 2), ([true, true], None, 2), ([true, true], Some(false), 3), ([true, true], Some(true), 3)]
    {
        for escapes in 0..=4 {
            for one_frame in [false, true] {
                let case = format!("rows {enabled:?}, submenu {extra:?}, {escapes} Escapes, in one frame {one_frame}");
                let mut rig = rig_with(Below::Popover, enabled, extra);
                rig.focus_target();
                let at = rig.target().1.center();
                right_click(&mut rig.fixture, at);
                assert!(rig.menu_open(), "{case}: premise: the menu is open");
                if extra.is_some() {
                    let more = rig.fixture.by_label("More").expect("the submenu's row").center();
                    rig.fixture.frame(vec![pointer::moved(more)]).settle();
                    assert!(rig.fixture.by_label("Extra").is_some(), "{case}: premise: the submenu is open");
                }
                rig.seen.escapes.set(0);
                if one_frame {
                    rig.fixture.frame((0..escapes).flat_map(|_| tap()).collect());
                } else {
                    for _ in 0..escapes {
                        rig.fixture.frame(tap());
                    }
                }
                rig.fixture.settle();
                let open = [rig.seen.popover.get(), rig.menu_open(), rig.fixture.by_label("Extra").is_some()];
                let left = open.into_iter().filter(|open| *open).count();
                assert_eq!(left, usize::saturating_sub(levels, escapes), "{case}: one level closes for each Escape: {open:?}");
                assert!(open.is_sorted_by(|below, above| below >= above), "{case}: the top levels close first: {open:?}");
                assert_eq!(rig.seen.escapes.get() > 0, escapes > levels, "{case}: the app gets the Escapes after the last level");
            }
        }
    }
}

/// An Escape in the frame after a row's pick, as to cancel the command it started, or after a press beside a menu of
/// disabled rows: the menu that closed takes none of it, and it reaches what is below.
#[trial]
fn an_escape_right_after_a_menu_closed_reaches_what_is_below() {
    for below in [Below::Window, Below::Popover, Below::Canvas] {
        for pick in [true, false] {
            let case = format!("{below:?}, closed by a pick {pick}");
            let mut rig = rig(below, [pick, pick]);
            rig.focus_target();
            let at = rig.target().1.center();
            right_click(&mut rig.fixture, at);
            let row = rig.fixture.by_label("Rename").expect("premise: the menu is open").center();
            let beside = rig.fixture.ctx().content_rect().max - vec2(4.0, 4.0);
            let at = if pick { row } else { beside };
            rig.seen.escapes.set(0);
            rig.fixture.frame(vec![pointer::moved(at)]);
            rig.fixture.frame(vec![pointer::press(at)]);
            if pick {
                rig.fixture.frame(vec![pointer::release(at)]);
            }
            assert_eq!(rig.seen.picks.get(), usize::from(pick), "{case}: premise: the last frame closed the menu");
            rig.fixture.frame(tap());
            if !pick {
                rig.fixture.frame(vec![pointer::release(at)]);
            }
            rig.fixture.settle();
            assert!(!rig.menu_open(), "{case}: the menu is closed");
            if below == Below::Popover {
                assert!(!rig.seen.popover.get(), "{case}: the Escape closes the popover");
                assert_eq!(rig.seen.escapes.get(), 0, "{case}: the app gets no Escape that closed the popover");
            } else {
                assert!(rig.seen.escapes.get() > 0, "{case}: the Escape reaches the app");
            }
        }
    }
}

/// A focused control that claims Escape as a chord, an armed toggle button, gets none of the menu's: the first Escape
/// closes the menu and leaves it armed, the next one disarms it.
#[trial]
fn escape_closes_a_menu_before_a_focused_control_that_claims_escape() {
    let armed = Rc::new(Cell::new(true));
    let button = Rc::new(Cell::new(None));
    let (shown, id) = (Rc::clone(&armed), Rc::clone(&button));
    let mut fixture = Fixture::new(move |ui| {
        let mut on = shown.get();
        let pick = ToggleButton::new("Pick colour", Bind::bound(&mut on)).escape_disarms().show(ui);
        id.set(Some(pick.edit.response.id));
        shown.set(on);
        let target = Button::new("Preset").show(ui);
        Menu::context("Preset menu", &target).show(ui, |ui, _| {
            MenuItem::new("Rename").enabled(false).show(ui);
        });
    });
    fixture.settle();
    let id = button.get().expect("the toggle is shown");
    request(fixture.ctx(), FocusTarget::Id(id));
    fixture.settle();
    let at = fixture.by_label("Preset").expect("the target").center();
    right_click(&mut fixture, at);
    assert!(fixture.by_label("Rename").is_some(), "premise: the menu is open");
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(id), "premise: the toggle keeps the focus");
    fixture.frame(tap());
    fixture.settle();
    assert!(fixture.by_label("Rename").is_none(), "the first Escape closes the menu");
    assert!(armed.get(), "the first Escape leaves the toggle armed");
    fixture.frame(tap());
    fixture.settle();
    assert!(!armed.get(), "the next Escape disarms the toggle");
}

/// A submenu whose rows are all disabled, opened by the pointer while the focus is on another row of the menu: each
/// Escape closes one level.
#[trial]
fn each_escape_closes_one_level_under_a_submenu_of_disabled_rows() {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Insert").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("Break").show(ui);
            Menu::submenu_row(ui, "Markers", |ui, _| {
                MenuItem::new("Page number").enabled(false).show(ui);
            });
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let markers = fixture.by_label("Markers").expect("premise: the menu is open").center();
    fixture.frame(vec![pointer::moved(markers)]).settle();
    assert!(fixture.by_label("Page number").is_some(), "premise: the submenu is open");
    let focused = fixture.tree().focused_key();
    assert_eq!(fixture.tree().name_of(focused), Some("Break"), "premise: the focus is on another row than the submenu's");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Page number").is_none(), "the first Escape closes the submenu");
    assert!(fixture.by_label("Markers").is_some(), "the first Escape leaves the menu open");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Markers").is_none(), "the second Escape closes the menu");
}

/// A press still held when the keyboard opens the menu goes first: the first Escape cancels the press, the next one closes
/// the menu.
#[trial]
fn escape_cancels_a_held_press_before_it_closes_a_menu_of_disabled_rows() {
    let mut rig = rig(Below::Popover, [false, false]);
    rig.focus_target();
    let at = rig.target().1.center();
    rig.fixture.frame(vec![pointer::moved(at)]);
    rig.fixture.frame(vec![pointer::press(at)]);
    rig.fixture.key(Key::F10, Modifiers::SHIFT).idle(2);
    assert!(rig.menu_open(), "premise: the menu is open");
    assert!(pointer::press_captured(rig.fixture.ctx()), "premise: the press is held");
    rig.fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert!(!pointer::press_captured(rig.fixture.ctx()), "the first Escape cancels the press");
    assert!(rig.menu_open(), "the first Escape leaves the menu open");
    rig.escape();
    assert!(!rig.menu_open(), "the next Escape closes the menu");
    assert!(rig.seen.popover.get(), "the popover below stays open");
    assert_eq!(rig.seen.escapes.get(), 0, "the app gets no Escape");
}
