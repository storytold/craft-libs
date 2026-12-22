//! A menu none of whose rows can take the focus has it itself while it is open, so its keys are its own and not those of
//! the control below it, and the focus goes back where it was.

use craft_behavior::EditPolicy;
use craft_host::target::Os;
use craft_ui::buttons::{Button, ToggleButton};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _, Trigger};
use craft_ui::menu::bar::{MenuBar, MenuTitle};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::popover::Popover;
use craft_ui::runtime::focus::{FocusTarget, KeyUse, host_canvas, request};
use craft_ui::runtime::keys::{Intent, with_window_intents};
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::text::TextField;
use egui::{Id, Key, Modifiers, Pos2, Rect, Ui, vec2};
use std::cell::{Cell, RefCell};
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
    let seen = Rc::new(Seen::default());
    seen.popover.set(true);
    let shown = Rc::clone(&seen);
    let menu = move |ui: &mut Ui, target: &egui::Response| {
        Menu::context("Preset menu", target).show(ui, |ui, _| {
            MenuItem::new("Rename").enabled(enabled[0]).show(ui);
            MenuItem::new("Delete").enabled(enabled[1]).show(ui);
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

/// The name of the node a screen reader reads as focused.
fn heard(fixture: &Fixture) -> Option<String> {
    let tree = fixture.tree();
    tree.name_of(tree.focused_key()).map(str::to_owned)
}

fn right_click(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
}

/// One Escape closes the menu alone, whichever of its rows are disabled, whatever it opened over and whether the pointer
/// or the keyboard opened it, and the focus is back where it was. The next Escape is for what is below.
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
                let first = if enabled[0] { "Rename" } else { "Delete" };
                let on = if enabled == [false, false] { "Preset menu" } else { first };
                assert_eq!(heard(&rig.fixture).as_deref(), Some(on), "{case}: the menu has the focus on its first row that can run, else itself");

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

/// A press beside a menu of disabled rows closes it, and an Escape in the very next frame, before the focus is back,
/// still reaches the app.
#[trial]
fn an_escape_right_after_a_press_beside_the_menu_reaches_the_app() {
    for below in [Below::Window, Below::Canvas] {
        let mut rig = rig(below, [false, false]);
        rig.focus_target();
        let at = rig.target().1.center();
        right_click(&mut rig.fixture, at);
        assert!(rig.menu_open(), "{below:?}: premise: the menu is open");
        let beside = rig.fixture.ctx().content_rect().max - vec2(4.0, 4.0);
        rig.seen.escapes.set(0);
        rig.fixture.frame(vec![pointer::moved(beside)]);
        rig.fixture.frame(vec![pointer::press(beside)]);
        rig.fixture.key(Key::Escape, Modifiers::NONE);
        rig.fixture.frame(vec![pointer::release(beside)]);
        rig.fixture.settle();
        assert!(!rig.menu_open(), "{below:?}: the menu is closed");
        assert!(rig.seen.escapes.get() > 0, "{below:?}: the Escape reaches the app");
    }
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
    assert_eq!(heard(&fixture).as_deref(), Some("Break"), "premise: the focus is on another row than the submenu's");
    let markers = fixture.by_label("Markers").expect("premise: the menu is open").center();
    fixture.frame(vec![pointer::moved(markers)]).settle();
    assert!(fixture.by_label("Page number").is_some(), "premise: the submenu is open");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Page number").is_none(), "the first Escape closes the submenu");
    assert_eq!(heard(&fixture).as_deref(), Some("Markers"), "the menu stays open, with the focus on the submenu's row");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Markers").is_none(), "the second Escape closes the menu");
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
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Rename").is_none(), "the first Escape closes the menu");
    assert!(armed.get(), "the first Escape leaves the toggle armed");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!armed.get(), "the next Escape disarms the toggle");
}

/// A text field keeps its typing run under a menu of disabled rows that another control opened: what is typed over the
/// open menu does not reach it, and once the menu closes it has the focus again with its draft uncommitted.
#[trial]
fn a_field_keeps_its_draft_under_a_menu_of_disabled_rows() {
    for by_escape in [true, false] {
        let case = format!("closed by Escape {by_escape}");
        let text = Rc::new(RefCell::new(String::new()));
        let held = Rc::clone(&text);
        let mut fixture = Fixture::new(move |ui| {
            TextField::new("Pages", Bind::bound(&mut *held.borrow_mut()).policy(EditPolicy::OnCommit)).show(ui);
            let target = Button::new("Preset").show(ui);
            Menu::context("Preset menu", &target).show(ui, |ui, _| {
                MenuItem::new("Rename").enabled(false).show(ui);
            });
        });
        fixture.settle();
        let pages = fixture.by_label("Pages").expect("the field");
        fixture.click(&pages).settle();
        fixture.type_text("12").settle();
        let at = fixture.by_label("Preset").expect("the target").center();
        right_click(&mut fixture, at);
        assert_eq!(heard(&fixture).as_deref(), Some("Preset menu"), "{case}: the menu has the focus");
        fixture.type_text("7").settle();
        if by_escape {
            fixture.key(Key::Escape, Modifiers::NONE).settle();
        } else {
            fixture.click_at(fixture.ctx().content_rect().max - vec2(4.0, 4.0)).settle();
        }
        assert!(fixture.by_label("Rename").is_none(), "{case}: the menu is closed");
        assert_eq!(heard(&fixture).as_deref(), Some("Pages"), "{case}: the field has the focus again");
        assert_eq!(*text.borrow(), "", "{case}: its typing is not committed");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*text.borrow(), "12", "{case}: Enter commits what was typed in the field alone");
    }
}

/// A menu of a menu bar whose rows are all disabled takes the arrows from the field below it: Right and Left go to the
/// neighbouring menus and back, and Escape gives the focus back to the field.
#[trial]
fn the_arrows_leave_a_bars_menu_of_disabled_rows_for_its_neighbour() {
    let mut fixture = Fixture::new(|ui| {
        let titles = vec![
            MenuTitle::new("&File", |ui| {
                MenuItem::new("Revert").enabled(false).show(ui);
            }),
            MenuTitle::new("&Edit", |ui| {
                MenuItem::new("Undo").show(ui);
            }),
        ];
        MenuBar::new("Main menu", titles).show(ui);
        let mut text = "hello".to_owned();
        TextField::new("Pages", Bind::bound(&mut text)).show(ui);
    });
    fixture.os(Os::Windows).settle();
    let pages = fixture.by_label("Pages").expect("the field");
    fixture.click(&pages).settle();
    fixture.key(Key::F, Modifiers::ALT).settle();
    assert_eq!(heard(&fixture).as_deref(), Some("File"), "the File menu has the focus");
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert!(fixture.by_label("Revert").is_none(), "Right closes File");
    assert_eq!(heard(&fixture).as_deref(), Some("Undo"), "and opens Edit on its first row");
    fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert_eq!(heard(&fixture).as_deref(), Some("File"), "Left goes back to File");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Revert").is_none(), "Escape closes File");
    assert_eq!(heard(&fixture).as_deref(), Some("Pages"), "the field has the focus again");
}

/// A row that becomes enabled while its menu has the focus itself: Enter runs nothing the user has not chosen, and Down
/// puts the focus on the row.
#[trial]
fn a_row_enabled_later_is_reached_by_the_arrows() {
    let (enabled, picks) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0_usize)));
    let (on, picked) = (Rc::clone(&enabled), Rc::clone(&picks));
    let mut fixture = Fixture::new(move |ui| {
        let target = Button::new("Preset").show(ui);
        Menu::context("Preset menu", &target).show(ui, |ui, _| {
            if MenuItem::new("Rename").enabled(on.get()).show(ui).ran {
                picked.set(picked.get() + 1);
            }
        });
    });
    fixture.settle();
    let at = fixture.by_label("Preset").expect("the target").center();
    right_click(&mut fixture, at);
    enabled.set(true);
    fixture.idle(2);
    assert_eq!(heard(&fixture).as_deref(), Some("Preset menu"), "the menu keeps the focus");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(fixture.by_label("Rename").is_some() && picks.get() == 0, "Enter runs nothing and leaves the menu open");
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(heard(&fixture).as_deref(), Some("Rename"), "Down goes to the row");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(picks.get(), 1, "Enter runs the row");
}
