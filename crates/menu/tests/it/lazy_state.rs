//! Item state asked of the app as rows are drawn: `MenuBarUi::state` and `context::rows_with_state`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_host::target::Os;
use craft_menu::{
    CommandRef, Item, ItemRole, ItemState, LayoutOptions, Menu, MenuBar, MenuBarUi, MenuRole, Node, Target, apply_state, context, layout,
};
use craft_ui::buttons::Button;
use craft_ui::contract::{Show as _, ShowContainer as _, Tracked};
use craft_ui::menu::Menu as PopupMenu;
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Key, Modifiers, PointerButton};

/// What the app's state function saw and answers: `file.open` is enabled while `open` is, `view.rulers` is checked,
/// `edit.undo` shows the title "Undo Move" and `help.about` asks for the title "About This Draft".
#[derive(Clone, Default)]
struct App {
    asked: Rc<RefCell<BTreeSet<String>>>,
    open: Rc<Cell<bool>>,
}

impl App {
    fn state(&self, command: &CommandRef) -> ItemState {
        self.asked.borrow_mut().insert(command.id.to_string());
        match command.id.as_str() {
            "file.open" => ItemState::default().enabled(self.open.get()),
            "view.rulers" => ItemState::default().checked(Some(true)),
            "edit.undo" => ItemState::default().title(Some("Undo Move".to_owned())),
            "help.about" => ItemState::default().title(Some("About This Draft".to_owned())),
            _ => ItemState::default(),
        }
    }

    fn asked(&self, id: &str) -> bool {
        self.asked.borrow().contains(id)
    }
}

fn file_rows() -> Vec<Node> {
    vec![
        Item::new("file.open", "Open").into(),
        Item::new("view.rulers", "Rulers").into(),
        Node::submenu("Export", vec![Item::new("file.export.pdf", "PDF").into()]),
    ]
}

#[trial]
fn the_bar_asks_only_the_drawn_rows_of_the_open_menu() {
    let bar = Tracked::new(MenuBar::new(vec![Menu::new("File", file_rows()), Menu::new("Edit", vec![Item::new("edit.undo", "Undo").into()])]));
    let app = App::default();
    let shown = app.clone();
    let mut fixture = Fixture::new(move |ui| {
        let state = |command: &CommandRef| shown.state(command);
        MenuBarUi::new(&bar).state(&state).show(ui);
    });
    fixture.os(Os::Linux).settle();
    assert!(app.asked.borrow().is_empty(), "with no menu open nothing is asked");

    let file = fixture.by_label("File").expect("File title");
    fixture.click(&file).settle();
    assert!(app.asked("file.open") && app.asked("view.rulers"), "the open menu's rows are asked");
    assert!(!app.asked("file.export.pdf"), "a closed submenu's rows are not");
    assert!(!app.asked("edit.undo"), "a closed menu's rows are not");
    let open = fixture.by_label("Open").expect("Open row");
    assert!(fixture.tree().is_disabled_key(open.node), "the state greys the row");
    let rulers = fixture.by_label("Rulers").expect("Rulers row");
    assert_eq!(fixture.tree().toggled_of(rulers.node), Some(Mixed::Same(true)), "the state checks a plain item");

    // The app's state changes while the menu stays open, with no input to the bar.
    app.open.set(true);
    fixture.settle();
    let open = fixture.by_label("Open").expect("Open row");
    assert!(!fixture.tree().is_disabled_key(open.node), "the open menu follows the state");

    let export = fixture.by_label("Export").expect("Export row");
    fixture.click(&export).settle();
    assert!(app.asked("file.export.pdf"), "an open submenu's rows are asked");

    let edit = fixture.by_label("Edit").expect("Edit title");
    fixture.frame(vec![Event::PointerMoved(edit.center())]).settle();
    assert!(fixture.by_label("Undo Move").is_some(), "the state's title replaces the label");
    assert!(fixture.by_label("Undo").is_none());
}

#[trial]
fn context_rows_ask_only_the_drawn_rows() {
    let nodes = file_rows();
    let app = App::default();
    let shown = app.clone();
    let mut fixture = Fixture::new(move |ui| {
        let target = Button::new("Target").show(ui);
        let state = |command: &CommandRef| shown.state(command);
        let _ = PopupMenu::context("Target menu", &target).show(ui, |ui, _| context::rows_with_state(ui, &nodes, &state));
    });
    fixture.os(Os::Linux).settle();
    assert!(app.asked.borrow().is_empty(), "a closed context menu asks nothing");

    let at = fixture.by_label("Target").expect("the target").center();
    let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    fixture.frame(vec![Event::PointerMoved(at), button(true)]).frame(vec![button(false)]).settle();
    assert!(app.asked("file.open") && app.asked("view.rulers"), "the open menu's rows are asked");
    assert!(!app.asked("file.export.pdf"), "a closed submenu's rows are not");
    let open = fixture.by_label("Open").expect("Open row");
    assert!(fixture.tree().is_disabled_key(open.node), "the state greys the row");
    let rulers = fixture.by_label("Rulers").expect("Rulers row");
    assert_eq!(fixture.tree().toggled_of(rulers.node), Some(Mixed::Same(true)), "the state checks a plain item");

    let export = fixture.by_label("Export").expect("Export row");
    fixture.click(&export).settle();
    assert!(app.asked("file.export.pdf"), "an open submenu's rows are asked");
}

#[trial]
fn the_bar_stops_asking_once_its_menu_closes() {
    let bar = Tracked::new(MenuBar::new(vec![Menu::new("File", file_rows())]));
    let app = App::default();
    let shown = app.clone();
    let mut fixture = Fixture::new(move |ui| {
        let state = |command: &CommandRef| shown.state(command);
        MenuBarUi::new(&bar).state(&state).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let file = fixture.by_label("File").expect("File title");
    fixture.click(&file).settle();
    assert!(app.asked("file.open"), "the open menu's rows are asked");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Open").is_none(), "Escape closes the menu");
    // The closing menu still draws its rows while it fades out.
    fixture.settle();

    app.asked.borrow_mut().clear();
    app.open.set(true);
    fixture.settle();
    assert!(app.asked.borrow().is_empty(), "a closed menu asks nothing, whatever the state does");
}

/// The preferred letter M is in the title "Undo Move" and not in the label "Undo".
const PREFERRED: &[(&str, char)] = &[("edit.undo", 'M')];

#[trial]
fn a_title_takes_the_mnemonic_apply_state_gives_it() {
    for asked in [false, true] {
        let mut bar =
            Tracked::new(MenuBar::new(vec![Menu::new("Edit", vec![Item::new("edit.undo", "Undo").into(), Item::new("edit.cut", "Cut").into()])]));
        let app = App::default();
        if !asked {
            apply_state(&mut bar, |command| app.state(command));
        }
        let shown = app.clone();
        let mut fixture = Fixture::new(move |ui| {
            let state = |command: &CommandRef| shown.state(command);
            let menus = MenuBarUi::new(&bar).mnemonics(PREFERRED);
            if asked { menus.state(&state) } else { menus }.show(ui);
        });
        fixture.os(Os::Linux).settle();
        let edit = fixture.by_label("Edit").expect("Edit title");
        fixture.click(&edit).settle();
        assert!(fixture.by_label("Undo Move").is_some(), "the title shows");
        take_output(fixture.ctx());
        fixture.key(Key::M, Modifiers::NONE).settle();
        let fired: Vec<CommandRef> = take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command).collect();
        assert_eq!(fired, [CommandRef::new("edit.undo")], "M runs the retitled row (state asked as drawn: {asked})");
    }
}

/// `apply_state` runs before the layout, which writes About's label over a title; asked as drawn, the title stays off too.
#[trial]
fn a_title_leaves_the_label_the_layout_writes() {
    let mut model = MenuBar::new(vec![Menu::new("Help", vec![Item::new("help.about", "About").into(), Item::new("edit.undo", "Undo").into()])]);
    model.tag_menu("Help", MenuRole::Help);
    model.tag_item(&"help.about".into(), ItemRole::About);
    let bar = Tracked::new(layout(&model, Target::Linux, &LayoutOptions::new("Sample")).bar);
    let app = App::default();
    let shown = app.clone();
    let mut fixture = Fixture::new(move |ui| {
        let state = |command: &CommandRef| shown.state(command);
        MenuBarUi::new(&bar).state(&state).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let help = fixture.by_label("Help").expect("Help title");
    fixture.click(&help).settle();
    assert!(fixture.by_label("Undo Move").is_some(), "an ordinary item shows its title");
    assert!(fixture.by_label("About Sample").is_some(), "About keeps the layout's label");
    assert!(fixture.by_label("About This Draft").is_none());
}
