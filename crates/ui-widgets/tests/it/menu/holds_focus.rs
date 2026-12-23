//! A menu with no row that can take the focus has it in their place while it is open. It behaves as the same menu with one
//! enabled row does: these trials run both and compare them.

use craft_behavior::EditPolicy;
use craft_host::target::Os;
use craft_ui::buttons::{Button, ToggleButton};
use craft_ui::contract::{Bind, Props as _, Role, Show as _, ShowContainer as _, Trigger};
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
            let file = fixture.by_label("File").expect("the title");
            fixture.click(&file).settle();
            assert!(fixture.by_label("Revert").is_some(), "premise: the File menu is open");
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
        assert_eq!(disabled, run(true), "with a pick {pick}: after the click and each key");
        let on: Vec<&str> = disabled.iter().map(|(on, ..)| on.as_str()).collect();
        let expected: &[&str] = if pick { &["in File", "Undo", "Pages"] } else { &["in File", "Undo", "in File", "Pages"] };
        assert_eq!(on, expected, "with a pick {pick}: the focus after the click and each key");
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

/// How a menu is shown. In a popup its owner shows, the layer's outermost container is not the menu.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shown {
    /// `Menu::context`, by a right click.
    Context,
    /// `Menu::new`, by a press on its opener.
    New,
    /// `Menu::inline` in a popup its owner shows (a split button's body menu), by a click on the arrow.
    Popup,
    /// A menu of a menu bar, by a click on its title.
    Bar,
}

/// The state of a menu's one row that can be enabled.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    Enabled,
    Dimmed,
    /// Dimmed with a reason to read, so it can take the focus.
    Reason,
    Gone,
}

/// What the user sends to an open menu.
#[derive(Clone, Debug)]
enum Sent {
    Key(Key, Modifiers),
    /// The letter of the row that is always dimmed, which is also an app shortcut.
    Letter,
    /// A clipboard event, as the platform sends it for its chord.
    Clip(egui::Event),
}

/// The app's shortcut on the letter B.
const BRUSH: &str = "holdsFocus.brush";

/// A menu shown as `Shown` says, over a field, with a dimmed "Background" row and a "Rename" row in the state of `row`.
struct ShownRig {
    fixture: Fixture,
    row: Rc<Cell<Row>>,
    text: Rc<RefCell<String>>,
    cancels: Rc<Cell<usize>>,
}

/// What a user meets after an input: where the focus is, whether the menu is open, the draft the field committed, the app
/// commands that ran and the Escapes that reached the app.
type Met = (String, bool, String, Vec<String>, usize);

impl ShownRig {
    fn new(shown: Shown, row: Row) -> ShownRig {
        use craft_ui::buttons::SplitButton;
        use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
        let row = Rc::new(Cell::new(row));
        let (text, cancels) = (Rc::new(RefCell::new(String::new())), Rc::new(Cell::new(0_usize)));
        let (now, held, seen) = (Rc::clone(&row), Rc::clone(&text), Rc::clone(&cancels));
        let mut fixture = Fixture::new(move |ui| {
            let now = now.get();
            let rows = move |ui: &mut Ui| {
                MenuItem::new("&Background").enabled(false).show(ui);
                match now {
                    Row::Enabled => MenuItem::new("&Rename"),
                    Row::Dimmed => MenuItem::new("&Rename").enabled(false),
                    Row::Reason => MenuItem::new("&Rename").disabled_reason("The default preset keeps its name"),
                    Row::Gone => return,
                }
                .show(ui);
            };
            TextField::new("Pages", Bind::bound(&mut *held.borrow_mut()).policy(EditPolicy::OnCommit)).show(ui);
            match shown {
                Shown::Context => {
                    let target = Button::new("Preset").show(ui);
                    Menu::context("Preset menu", &target).show(ui, |ui, _| rows(ui));
                }
                Shown::New => {
                    let target = Button::new("Preset").show(ui);
                    Menu::new("Preset menu").opened_by(&target, Trigger::Press).show(ui, |ui, _| rows(ui));
                }
                Shown::Popup => {
                    let _ = SplitButton::<u8>::body("Preset menu", move |ui, _| rows(ui)).arrow_label("Preset").show(ui);
                }
                Shown::Bar => {
                    let other = MenuTitle::new("&Edit", |ui| {
                        MenuItem::new("Undo").show(ui);
                    });
                    MenuBar::new("Main menu", vec![MenuTitle::new("&Preset menu", rows), other]).show(ui);
                }
            }
            if with_window_intents(ui.ctx(), false, |intents| intents.take(Intent::Cancel)) {
                seen.set(seen.get() + 1);
            }
        });
        let brush = CommandDef::new(BRUSH, "Brush", Scope::app()).with_default(Binding::parse("B").expect("the chord parses"));
        let catalog = AppCatalog::new(vec![brush], 1).expect("the trial's catalog");
        fixture.os(Os::Linux).commands(CommandInput::new().catalog(catalog)).settle();
        ShownRig { fixture, row, text, cancels }
    }

    /// Opens the menu with the focus in the field, which holds a draft.
    fn open(&mut self, shown: Shown) {
        let pages = self.fixture.by_label("Pages").expect("the field is shown");
        self.fixture.click(&pages).settle();
        self.fixture.type_text("12").settle();
        assert!(self.fixture.tree().focused_key() == pages.node && self.text.borrow().is_empty(), "{shown:?}: premise: the field holds a draft");
        let opener = self.fixture.by_label(if shown == Shown::Bar { "Preset menu" } else { "Preset" }).expect("the opener is shown");
        if shown == Shown::Context {
            right_click(&mut self.fixture, opener.center());
        } else {
            self.fixture.click(&opener).settle();
        }
        let _ = self.met();
    }

    fn send(&mut self, sent: &Sent) {
        match sent {
            Sent::Key(key, mods) => self.fixture.key(*key, *mods),
            Sent::Letter => self.fixture.type_key(Key::B, "b"),
            Sent::Clip(event) => self.fixture.frame(vec![event.clone()]),
        }
        .settle();
    }

    fn met(&self) -> Met {
        let focus = focus(&self.fixture, ("Preset menu", "Rename"), &["Pages", "Undo", "Preset", "Preset menu"]);
        let fired = craft_ui::runtime::frame::take_output(self.fixture.ctx()).fired.into_iter().map(|fired| fired.command.id).collect();
        (focus, self.fixture.by_label("Background").is_some(), self.text.borrow().clone(), fired, self.cancels.take())
    }
}

/// However a menu is shown, every key and clipboard event does in a menu with no row to focus what it does in one with an
/// enabled row: the menu had none as it opened, or its last one is dimmed or goes away while it has the focus.
#[trial]
fn every_key_does_in_a_menu_of_disabled_rows_what_it_does_with_an_enabled_row() {
    let keys = [
        Key::Escape,
        Key::Enter,
        Key::Space,
        Key::ArrowUp,
        Key::ArrowDown,
        Key::ArrowLeft,
        Key::ArrowRight,
        Key::Home,
        Key::End,
        Key::PageUp,
        Key::PageDown,
        Key::Tab,
    ];
    let clips = [egui::Event::Copy, egui::Event::Cut, egui::Event::Paste("text".to_owned())];
    let mut inputs: Vec<Sent> = keys.into_iter().map(|key| Sent::Key(key, Modifiers::NONE)).collect();
    inputs.push(Sent::Key(Key::Tab, Modifiers::SHIFT));
    inputs.push(Sent::Letter);
    inputs.extend(clips.into_iter().map(Sent::Clip));
    for sent in inputs.iter().filter(|sent| !matches!(sent, Sent::Key(..))) {
        let mut rig = ShownRig::new(Shown::Context, Row::Dimmed);
        let _ = rig.met();
        rig.send(sent);
        assert!(!rig.met().3.is_empty(), "{sent:?}: premise: with no menu open and nothing focused it runs a command");
    }
    for shown in [Shown::Context, Shown::New, Shown::Popup, Shown::Bar] {
        for sent in &inputs {
            let run = |before: Row, after: Row| {
                let mut rig = ShownRig::new(shown, before);
                rig.open(shown);
                rig.row.set(after);
                rig.fixture.settle();
                let role = focused_role(&rig.fixture);
                let open = rig.met();
                rig.send(sent);
                let then = rig.met();
                rig.send(&Sent::Key(Key::Escape, Modifiers::NONE));
                (role, [open, then, rig.met()])
            };
            let (role, reference) = run(Row::Enabled, Row::Enabled);
            assert_eq!(role, Some(Role::MENU_ITEM), "{shown:?}: premise: the focus is on the enabled row");
            for (before, after) in [(Row::Dimmed, Row::Dimmed), (Row::Enabled, Row::Dimmed), (Row::Enabled, Row::Gone)] {
                let case = format!("{shown:?}, {before:?} then {after:?}, {sent:?}");
                let (role, met) = run(before, after);
                assert_eq!(role, Some(Role::MENU), "{case}: the menu itself has the focus");
                assert_eq!(met, reference, "{case}: while open, after the input, after an Escape");
                assert_eq!(met[0], ("in Preset menu".to_owned(), true, "12".to_owned(), Vec::new(), 0), "{case}: while open");
                assert!(met[1].3.is_empty() && met[1].4 == 0, "{case}: the input reaches nothing of the app's: {:?}", met[1]);
            }
        }
    }
}

/// A row that can take the focus by now, enabled or dimmed with a reason to read, is reached by Up and by Down from the
/// menu that had the focus in its place, however the menu is shown.
#[trial]
fn the_arrows_reach_a_row_that_can_take_the_focus_while_the_menu_is_open() {
    for shown in [Shown::Context, Shown::New, Shown::Popup, Shown::Bar] {
        for row in [Row::Enabled, Row::Reason] {
            for key in [Key::ArrowDown, Key::ArrowUp] {
                let case = format!("{shown:?}, {row:?}, {key:?}");
                let mut rig = ShownRig::new(shown, Row::Dimmed);
                rig.open(shown);
                rig.row.set(row);
                rig.fixture.settle();
                assert_eq!(focused_role(&rig.fixture), Some(Role::MENU), "{case}: the menu keeps the focus");
                rig.send(&Sent::Key(key, Modifiers::NONE));
                let to = rig.fixture.by_label("Rename").expect("the menu is open").node;
                assert_eq!(rig.fixture.tree().focused_key(), to, "{case}: the focus is on the row");
                rig.send(&Sent::Key(Key::Escape, Modifiers::NONE));
                assert!(rig.fixture.by_label("Rename").is_none(), "{case}: Escape closes the menu");
            }
        }
    }
}
