//! A menu with no row that can take the focus has it in their place while it is open. It behaves as the same menu with one
//! enabled row does: these trials run both and compare them.

use craft_behavior::EditPolicy;
use craft_host::target::Os;
use craft_ui::buttons::{Button, ToggleButton};
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _, Trigger};
use craft_ui::menu::bar::{MenuBar, MenuTitle};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::popover::Popover;
use craft_ui::runtime::focus::{FocusTarget, Initial, KeyUse, host_canvas, request};
use craft_ui::runtime::keys::{Intent, with_window_intents};
use craft_ui::runtime::overlay::close_popups;
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::text::TextField;
use egui::{Id, Key, Modifiers, Pos2, Rect, Ui, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Where the menu's target stands.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Below {
    /// The window, after a text field.
    Window,
    /// A popover, after a text field.
    Popover,
    /// A popover that takes no focus as it opens and closes when the focus leaves it.
    KeepPopover,
    /// The target is the app's own egui canvas, which reads its keys from egui.
    Canvas,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Opens {
    /// A right click on the target, with the focus in the field, which holds a draft (or on the canvas).
    RightClick,
    /// Shift+F10 on the focused target.
    Key,
    /// A press on the target, with the focus in the field, which holds a draft.
    Press,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Closes {
    Escape,
    Beside,
    Enter,
    /// What a command that runs does to the open popups.
    Command,
    /// The app asks for the focus elsewhere.
    Request,
}

#[derive(Default)]
struct Shared {
    target: Cell<Option<(Id, Rect)>>,
    other: Cell<Option<Id>>,
    popover: Cell<bool>,
    command: Cell<bool>,
    text: RefCell<String>,
    /// The Escapes that reached the app: as a cancel of the window, or in egui's input.
    escapes: Cell<usize>,
}

/// What a user meets at one moment. A menu that has the focus in place of its rows and one with it on a row read alike.
#[derive(Clone, Debug, PartialEq)]
struct State {
    focus: String,
    menu: bool,
    popover: bool,
    committed: String,
    app_got_escape: bool,
}

struct Rig {
    fixture: Fixture,
    shared: Rc<Shared>,
}

fn right_click(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
}

/// A point of the window beside every control and layer.
fn beside(fixture: &Fixture) -> Pos2 {
    fixture.ctx().content_rect().max - vec2(4.0, 4.0)
}

/// The role of the node that has the focus.
fn focused_role(fixture: &Fixture) -> Option<Role> {
    fixture.tree().role_of(fixture.tree().focused_key())
}

/// The menu the focus is in, itself or on its row `row`, else the control of `labels` it is on, else "none".
fn focus(fixture: &Fixture, (menu, row): (&str, &str), labels: &[&str]) -> String {
    let tree = fixture.tree();
    let key = tree.focused_key();
    let is = |label: &str| fixture.by_label(label).is_some_and(|target| target.node == key);
    if tree.role_of(key) == Some(Role::MENU) && tree.name_of(key) == Some(menu) || is(row) {
        return format!("in {menu}");
    }
    labels.iter().copied().find(|label| is(label)).unwrap_or("none").to_owned()
}

impl Rig {
    /// A menu of a "Rename" and a "Delete" row, the first enabled as `enabled` says, on a target over `below`. The app
    /// reads the Escape no component took last in its UI.
    fn new(below: Below, opens: Opens, enabled: bool) -> Rig {
        let shared = Rc::new(Shared::default());
        shared.popover.set(true);
        let at = Rc::clone(&shared);
        let menu = move |ui: &mut Ui, target: &egui::Response| {
            let menu =
                if opens == Opens::Press { Menu::new("Preset menu").opened_by(target, Trigger::Press) } else { Menu::context("Preset menu", target) };
            menu.show(ui, |ui, _| {
                MenuItem::new("Rename").enabled(enabled).show(ui);
                MenuItem::new("Delete").enabled(false).show(ui);
            });
        };
        let mut fixture = Fixture::new(move |ui| {
            if at.command.take() {
                close_popups(ui.ctx());
            }
            let controls = |ui: &mut Ui| {
                TextField::new("Pages", Bind::bound(&mut *at.text.borrow_mut()).policy(EditPolicy::OnCommit)).show(ui);
                let target = Button::new("Preset").show(ui);
                at.target.set(Some((target.id, target.rect)));
                menu(ui, &target);
            };
            at.other.set(Some(Button::new("Other").show(ui).id));
            match below {
                Below::Window => controls(ui),
                Below::Popover | Below::KeepPopover => {
                    let opener = Button::new("Options").show(ui);
                    let mut open = at.popover.get();
                    let popover = Popover::new("Print options", Bind::bound(&mut open)).opened_by(&opener);
                    let popover = if below == Below::KeepPopover { popover.initial_focus(Initial::Keep) } else { popover };
                    popover.show(ui, |ui, _| controls(ui));
                    at.popover.set(open);
                }
                Below::Canvas => {
                    let (rect, _) = ui.allocate_exact_size(vec2(200.0, 120.0), egui::Sense::hover());
                    let target = ui.interact(rect, Id::unique("holds focus canvas"), egui::Sense::click());
                    host_canvas(ui.ctx(), target.id, KeyUse::CANVAS);
                    at.target.set(Some((target.id, target.rect)));
                    menu(ui, &target);
                }
            }
            let cancelled = with_window_intents(ui.ctx(), false, |intents| intents.take(Intent::Cancel));
            if cancelled || ui.input(|input| input.key_pressed(Key::Escape)) {
                at.escapes.set(at.escapes.get() + 1);
            }
        });
        fixture.settle();
        Rig { fixture, shared }
    }

    fn target(&self) -> (Id, Rect) {
        self.shared.target.get().expect("the target is shown")
    }

    fn state(&self) -> State {
        let on_target = self.fixture.focused_stop().map(|(id, _)| id) == Some(self.target().0);
        State {
            focus: if on_target { "the target".to_owned() } else { focus(&self.fixture, ("Preset menu", "Rename"), &["Pages", "Other", "Options"]) },
            menu: self.fixture.by_label("Rename").is_some(),
            popover: self.shared.popover.get(),
            committed: self.shared.text.borrow().clone(),
            app_got_escape: self.shared.escapes.take() > 0,
        }
    }

    fn open(&mut self, below: Below, opens: Opens) {
        let (target, rect) = self.target();
        if below == Below::Canvas || opens == Opens::Key {
            request(self.fixture.ctx(), FocusTarget::Id(target));
            self.fixture.settle();
            assert_eq!(self.state().focus, "the target", "{below:?} {opens:?}: premise");
        } else {
            let pages = self.fixture.by_label("Pages").expect("the field is shown");
            self.fixture.click(&pages).settle();
            self.fixture.type_text("12").settle();
            let before = self.state();
            assert_eq!((before.focus.as_str(), before.committed.as_str()), ("Pages", ""), "{below:?} {opens:?}: premise: the field holds a draft");
        }
        match opens {
            Opens::RightClick => right_click(&mut self.fixture, rect.center()),
            Opens::Key => {
                self.fixture.key(Key::F10, Modifiers::SHIFT).settle();
            }
            Opens::Press => {
                self.fixture.click_at(rect.center()).settle();
            }
        }
        self.shared.escapes.set(0);
    }

    fn close(&mut self, closes: Closes) {
        match closes {
            Closes::Escape => {
                self.fixture.key(Key::Escape, Modifiers::NONE).settle();
            }
            Closes::Beside => {
                let at = beside(&self.fixture);
                self.fixture.click_at(at).settle();
            }
            Closes::Enter => {
                self.fixture.key(Key::Enter, Modifiers::NONE).settle();
            }
            Closes::Command => {
                self.shared.command.set(true);
                self.fixture.idle(1).settle();
            }
            Closes::Request => {
                let other = self.shared.other.get().expect("the other button is shown");
                request(self.fixture.ctx(), FocusTarget::Id(other));
                self.fixture.settle();
            }
        }
    }
}

/// Over each kind of ground, opened and closed in each way: the focus while the menu is open and after it, whether the
/// field's draft is committed, and what the next Escape does are those of the menu with an enabled row.
#[trial]
fn a_menu_of_disabled_rows_behaves_as_one_with_an_enabled_row() {
    let ways = [
        (Below::Window, Opens::RightClick),
        (Below::Window, Opens::Key),
        (Below::Window, Opens::Press),
        (Below::Popover, Opens::RightClick),
        (Below::Popover, Opens::Key),
        (Below::Popover, Opens::Press),
        (Below::KeepPopover, Opens::RightClick),
        (Below::KeepPopover, Opens::Key),
        (Below::KeepPopover, Opens::Press),
        (Below::Canvas, Opens::RightClick),
    ];
    for (below, opens) in ways {
        for closes in [Closes::Escape, Closes::Beside, Closes::Enter, Closes::Command, Closes::Request] {
            let case = format!("{below:?}, opened by {opens:?}, closed by {closes:?}");
            let run = |enabled: bool| {
                let mut rig = Rig::new(below, opens, enabled);
                rig.open(below, opens);
                let role = if enabled { Role::MENU_ITEM } else { Role::MENU };
                assert_eq!(focused_role(&rig.fixture), Some(role), "{case}, a row enabled {enabled}: the menu has the focus");
                let open = rig.state();
                rig.close(closes);
                let closed = rig.state();
                rig.fixture.key(Key::Escape, Modifiers::NONE).settle();
                [open, closed, rig.state()]
            };
            let (disabled, reference) = (run(false), run(true));
            assert_eq!(disabled, reference, "{case}: while open, once closed, after the next Escape");
            let [open, closed, _] = disabled;
            assert!(open.menu && open.focus == "in Preset menu", "{case}: premise: the menu is open: {open:?}");
            if closes == Closes::Escape {
                assert!(!closed.menu && closed.popover && !closed.app_got_escape, "{case}: one Escape closes the menu alone: {closed:?}");
                assert_eq!(closed.focus, "the target", "{case}: the focus is where the menu was opened");
            }
        }
    }
}

/// An Escape in the very frame after a press beside the menu closed it, before the focus is back, still reaches the app.
#[trial]
fn an_escape_right_after_a_press_beside_the_menu_reaches_the_app() {
    for below in [Below::Window, Below::Canvas] {
        for enabled in [false, true] {
            let case = format!("{below:?}, a row enabled {enabled}");
            let mut rig = Rig::new(below, Opens::RightClick, enabled);
            rig.open(below, Opens::RightClick);
            assert!(rig.state().menu, "{case}: premise: the menu is open");
            let at = beside(&rig.fixture);
            rig.fixture.frame(vec![pointer::moved(at)]);
            rig.fixture.frame(vec![pointer::press(at)]);
            rig.fixture.key(Key::Escape, Modifiers::NONE);
            rig.fixture.frame(vec![pointer::release(at)]);
            rig.fixture.settle();
            let after = rig.state();
            assert!(!after.menu && after.app_got_escape, "{case}: the menu is closed and the Escape is the app's: {after:?}");
        }
    }
}

/// A menu with a "Markers" submenu of one row, enabled as `enabled` says, opened by a click with the focus on "Break".
fn with_submenu(enabled: bool) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Insert").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("Break").show(ui);
            Menu::submenu_row(ui, "Markers", |ui, _| {
                MenuItem::new("Page number").enabled(enabled).show(ui);
            });
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    assert_eq!(submenu_state(&fixture), ("Break".to_owned(), true, false), "premise: the menu is open with the focus on its first row");
    fixture
}

/// Where the focus is, and whether the menu and the submenu are open.
fn submenu_state(fixture: &Fixture) -> (String, bool, bool) {
    // The submenu and its row share a name: the row is a menu item.
    let on = focus(fixture, ("Markers", "Page number"), &["Break", "Open"]);
    let tree = fixture.tree();
    let on_row = focused_role(fixture) == Some(Role::MENU_ITEM) && tree.name_of(tree.focused_key()) == Some("Markers");
    let on = if on_row { "Markers".to_owned() } else { on };
    (on, fixture.by_label("Break").is_some(), fixture.by_label("Page number").is_some())
}

/// A submenu of disabled rows, opened by the pointer while the focus is on another row or by Right: it has the focus, each
/// Escape closes one level, and Left, Enter and the pointer on another row do what they do with an enabled row.
#[trial]
fn a_submenu_of_disabled_rows_behaves_as_one_with_an_enabled_row() {
    for by_pointer in [true, false] {
        for close in ["Escape", "Left", "Enter", "pointer"] {
            let case = format!("opened by the pointer {by_pointer}, then {close}");
            let run = |enabled: bool| {
                let mut fixture = with_submenu(enabled);
                if by_pointer {
                    let markers = fixture.by_label("Markers").expect("the submenu's row").center();
                    fixture.frame(vec![pointer::moved(markers)]).settle();
                } else {
                    for key in [Key::ArrowDown, Key::ArrowDown, Key::ArrowRight] {
                        fixture.key(key, Modifiers::NONE).settle();
                    }
                }
                let open = submenu_state(&fixture);
                match close {
                    "Escape" => fixture.key(Key::Escape, Modifiers::NONE),
                    "Left" => fixture.key(Key::ArrowLeft, Modifiers::NONE),
                    "Enter" => fixture.key(Key::Enter, Modifiers::NONE),
                    _ => {
                        let other = fixture.by_label("Break").expect("the other row").center();
                        fixture.frame(vec![pointer::moved(other)])
                    }
                }
                .settle();
                let closed = submenu_state(&fixture);
                fixture.key(Key::Escape, Modifiers::NONE).settle();
                [open, closed, submenu_state(&fixture)]
            };
            let disabled = run(false);
            assert_eq!(disabled[0], ("in Markers".to_owned(), true, true), "{case}: the submenu is open and has the focus");
            if close == "Enter" {
                assert_eq!(disabled[1], ("Open".to_owned(), false, false), "{case}: every menu closes, and the focus is on the opener");
            }
            if close == "Escape" {
                assert_eq!(disabled[1], ("Markers".to_owned(), true, false), "{case}: the submenu alone closes, and the focus is on its row");
                assert!(!disabled[2].1, "{case}: the next Escape closes the menu");
            }
            // Enter with no row lit closes a submenu of enabled rows alone and leaves the menu before it without the focus.
            if !(by_pointer && close == "Enter") {
                assert_eq!(disabled, run(true), "{case}: while open, once closed, after the next Escape");
            }
        }
    }
}

/// A focused control that claims Escape as a chord, an armed toggle button, gets none of the menu's: the first Escape
/// closes the menu and leaves it armed, the next one disarms it.
#[trial]
fn escape_closes_a_menu_before_a_focused_control_that_claims_escape() {
    let armed = Rc::new(Cell::new(true));
    let id = Rc::new(Cell::new(None));
    let (shown, toggle_id) = (Rc::clone(&armed), Rc::clone(&id));
    let mut fixture = Fixture::new(move |ui| {
        let mut on = shown.get();
        let pick = ToggleButton::new("Pick colour", Bind::bound(&mut on)).escape_disarms().show(ui);
        shown.set(on);
        toggle_id.set(Some(pick.edit.response.id));
        Menu::context("Colour menu", &pick.edit.response).show(ui, |ui, _| {
            MenuItem::new("Rename").enabled(false).show(ui);
        });
    });
    fixture.settle();
    let toggle = fixture.by_label("Pick colour").expect("the toggle");
    request(fixture.ctx(), FocusTarget::Id(id.get().expect("the toggle is shown")));
    fixture.settle();
    assert_eq!(fixture.tree().focused_key(), toggle.node, "premise: the toggle has the focus");
    right_click(&mut fixture, toggle.center());
    assert!(fixture.by_label("Rename").is_some() && armed.get(), "premise: the menu is open over the armed toggle");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Rename").is_none(), "the first Escape closes the menu");
    assert!(armed.get(), "the first Escape leaves the toggle armed");
    assert_eq!(fixture.tree().focused_key(), toggle.node, "the toggle has the focus again");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!armed.get(), "the next Escape disarms the toggle");
}

/// From a menu bar's menu of disabled rows, opened over a field that holds a draft, Right goes to the neighbouring menu and
/// Left back, Escape and a pick give the focus back, and the draft is committed, all as with an enabled row.
#[trial]
fn a_bars_menu_of_disabled_rows_leads_to_its_neighbour() {
    for pick in [false, true] {
        let run = |enabled: bool| {
            let text = Rc::new(RefCell::new(String::new()));
            let picks = Rc::new(Cell::new(0_usize));
            let (held, picked) = (Rc::clone(&text), Rc::clone(&picks));
            let mut fixture = Fixture::new(move |ui| {
                let picked = Rc::clone(&picked);
                let titles = vec![
                    MenuTitle::new("&File", move |ui| {
                        MenuItem::new("Revert").enabled(enabled).show(ui);
                    }),
                    MenuTitle::new("&Edit", move |ui| {
                        if MenuItem::new("Undo").show(ui).ran {
                            picked.set(picked.get() + 1);
                        }
                    }),
                ];
                MenuBar::new("Main menu", titles).show(ui);
                TextField::new("Pages", Bind::bound(&mut *held.borrow_mut()).policy(EditPolicy::OnCommit)).show(ui);
            });
            fixture.os(Os::Windows).settle();
            let pages = fixture.by_label("Pages").expect("the field");
            fixture.click(&pages).settle();
            fixture.type_text("12").settle();
            assert!(fixture.tree().focused_key() == pages.node && text.borrow().is_empty(), "premise: the field holds a draft");
            fixture.key(Key::F, Modifiers::ALT).settle();
            let role = if enabled { Role::MENU_ITEM } else { Role::MENU };
            assert_eq!(focused_role(&fixture), Some(role), "a row enabled {enabled}: the File menu has the focus");
            let state = |fixture: &Fixture| (focus(fixture, ("File", "Revert"), &["Undo", "Pages"]), text.borrow().clone(), picks.get());
            let mut states = vec![state(&fixture)];
            let last: &[Key] = if pick { &[Key::Enter] } else { &[Key::ArrowLeft, Key::Escape] };
            for key in [Key::ArrowRight].iter().chain(last) {
                fixture.key(*key, Modifiers::NONE).settle();
                states.push(state(&fixture));
            }
            states
        };
        let disabled = run(false);
        assert_eq!(disabled, run(true), "with a pick {pick}: after Alt+F and each key");
        let on: Vec<&str> = disabled.iter().map(|(on, ..)| on.as_str()).collect();
        let expected: &[&str] = if pick { &["in File", "Undo", "Pages"] } else { &["in File", "Undo", "in File", "Pages"] };
        assert_eq!(on, expected, "with a pick {pick}: the focus after Alt+F and each key");
        assert_eq!(disabled.last().map(|(_, text, picks)| (text.as_str(), *picks)), Some(("12", usize::from(pick))), "with a pick {pick}");
    }
}

/// A row that becomes enabled while its menu has the focus in its place: Down goes to it and Enter runs it, and the draft
/// of the field the user came from is committed, not left behind.
#[trial]
fn a_row_enabled_while_the_menu_is_open_is_reached_and_runs() {
    let (enabled, picks) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0_usize)));
    let text = Rc::new(RefCell::new(String::new()));
    let (on, picked, held) = (Rc::clone(&enabled), Rc::clone(&picks), Rc::clone(&text));
    let mut fixture = Fixture::new(move |ui| {
        TextField::new("Pages", Bind::bound(&mut *held.borrow_mut()).policy(EditPolicy::OnCommit)).show(ui);
        let target = Button::new("Preset").show(ui);
        Menu::context("Preset menu", &target).show(ui, |ui, _| {
            if MenuItem::new("Rename").enabled(on.get()).show(ui).ran {
                picked.set(picked.get() + 1);
            }
        });
    });
    fixture.settle();
    let pages = fixture.by_label("Pages").expect("the field");
    fixture.click(&pages).settle();
    fixture.type_text("12").settle();
    assert!(text.borrow().is_empty(), "premise: the field holds a draft");
    let target = fixture.by_label("Preset").expect("the target");
    right_click(&mut fixture, target.center());
    enabled.set(true);
    fixture.idle(2);
    assert_eq!(focused_role(&fixture), Some(Role::MENU), "the menu keeps the focus");
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    let row = fixture.by_label("Rename").expect("the menu is open").node;
    assert_eq!(fixture.tree().focused_key(), row, "Down goes to the row");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(picks.get(), 1, "Enter runs the row");
    assert!(fixture.by_label("Rename").is_none(), "and closes the menu");
    assert_eq!(fixture.tree().focused_key(), target.node, "the focus is where the menu was opened");
    assert_eq!(*text.borrow(), "12", "the field's draft is committed");
}
