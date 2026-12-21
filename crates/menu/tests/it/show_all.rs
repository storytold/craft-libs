//! Show All Menu Items (photocraft#14333): a menu that lost rows to Edit › Menus ends with a row that shows them again,
//! the app can show one top-level menu whole, a ⌘-click (Ctrl+click) on a title is reported and the app can open a
//! menu again.

use std::cell::Cell;
use std::rc::Rc;

use craft_host::target::Os;
use craft_menu::{
    CommandRef, Customization, Item, ItemRole, LayoutOptions, Menu, MenuBar, MenuBarUi, MenuRole, Node, Row, Target, desktop_layout, from_items,
};
use craft_ui::contract::ShowContainer as _;
use craft_ui::contract::Tracked;
use craft_ui::layout_components::Stack;
use craft_ui::testing::{Fixture, trial};

fn rows() -> Vec<Row> {
    vec![
        Row::new(&["Edit"], CommandRef::new("edit.copy"), "Copy"),
        Row::new(&["Edit"], CommandRef::new("edit.fade"), "Fade"),
        Row::new(&["Edit", "Transform"], CommandRef::new("edit.scale"), "Scale"),
        Row::new(&["Edit", "Transform"], CommandRef::new("edit.skew"), "Skew"),
        Row::new(&["Edit", "Fill"], CommandRef::new("edit.fill"), "Fill Content"),
        Row::new(&["Edit", "Paste Special"], CommandRef::new("edit.pasteInto"), "Paste Into"),
        Row::new(&["Edit"], CommandRef::new("edit.clear"), "Clear"),
        Row::new(&["File"], CommandRef::new("file.new"), "New"),
        Row::new(&["File"], CommandRef::new("file.open"), "Open"),
        Row::new(&["Image"], CommandRef::new("image.crop"), "Crop"),
    ]
}

fn show_all(path: &[String]) -> Row {
    let at: Vec<&str> = path.iter().map(String::as_str).collect();
    Row::new(&at, CommandRef::new(format!("showAll:{}", path.join(">"))), "Show All Menu Items")
}

fn path(p: &[&str]) -> Vec<String> {
    p.iter().map(|s| (*s).to_owned()).collect()
}

fn customization() -> Customization {
    Customization::new(["edit.fade", "edit.skew", "edit.fill", "file.new"].map(String::from), [])
        .with_submenus([path(&["Edit", "Paste Special"])], [])
}

fn menu<'a>(bar: &'a MenuBar, title: &str) -> &'a [Node] {
    &bar.menus.iter().find(|m| m.title == title).expect("the menu").children
}

fn submenu<'a>(nodes: &'a [Node], name: &str) -> &'a [Node] {
    nodes
        .iter()
        .find_map(|n| match n {
            Node::Submenu { label, children, .. } if label == name => Some(children.as_slice()),
            _ => None,
        })
        .expect("the submenu")
}

fn ids(nodes: &[Node]) -> Vec<String> {
    nodes
        .iter()
        .map(|n| match n {
            Node::Item(item) => item.command.id.clone(),
            Node::Separator => "---".into(),
            Node::Submenu { label, .. } => format!("<{label}>"),
            _ => "?".into(),
        })
        .collect()
}

#[trial]
fn a_menu_that_lost_rows_ends_with_show_all_after_its_submenus() {
    let mut rows = rows();
    customization().apply_showing(&mut rows, None, show_all);
    let bar = from_items(&["File", "Edit", "Image"], &rows);
    let edit = ids(menu(&bar, "Edit"));
    assert!(!edit.contains(&"edit.fade".to_owned()) && !edit.contains(&"<Paste Special>".to_owned()), "hidden rows are gone: {edit:?}");
    assert_eq!(edit.last().map(String::as_str), Some("showAll:Edit"), "Edit ends with its row, after its submenus: {edit:?}");
    assert_eq!(edit[edit.len() - 2], "---", "a separator before it");
    let transform = ids(submenu(menu(&bar, "Edit"), "Transform"));
    assert_eq!(transform.last().map(String::as_str), Some("showAll:Edit>Transform"), "a submenu that lost a row ends with its own: {transform:?}");
    let file = ids(menu(&bar, "File"));
    assert_eq!(file.last().map(String::as_str), Some("showAll:File"));
    assert!(!ids(menu(&bar, "Image")).iter().any(|id| id.starts_with("showAll:") || id == "---"), "a menu that lost nothing has neither");
    // Fill lost its only row: the submenu is gone and Edit holds the row for it, once.
    assert_eq!(edit.iter().filter(|id| id.starts_with("showAll:")).count(), 1, "{edit:?}");
    assert!(!edit.contains(&"<Fill>".to_owned()), "{edit:?}");
}

#[trial]
fn a_full_menu_shows_every_row_and_no_show_all() {
    let mut rows = rows();
    customization().apply_showing(&mut rows, Some("Edit"), show_all);
    let bar = from_items(&["File", "Edit", "Image"], &rows);
    let edit = menu(&bar, "Edit");
    let all = ids(edit);
    for id in ["edit.fade", "<Paste Special>", "<Fill>"] {
        assert!(all.contains(&id.to_owned()), "{id} is back: {all:?}");
    }
    assert!(ids(submenu(edit, "Transform")).contains(&"edit.skew".to_owned()));
    assert!(!all.iter().any(|id| id.starts_with("showAll:")), "{all:?}");
    assert!(!ids(submenu(edit, "Transform")).iter().any(|id| id.starts_with("showAll:")));
    assert!(ids(menu(&bar, "File")).iter().any(|id| id == "showAll:File"), "the other menus keep theirs");
}

#[trial]
fn nothing_hidden_adds_nothing() {
    let mut rows = rows();
    let before = rows.len();
    Customization::default().apply_showing(&mut rows, None, show_all);
    assert_eq!(rows.len(), before);
}

fn two_menus() -> Tracked<MenuBar> {
    Tracked::new(MenuBar::new(vec![
        Menu::new("File", vec![Item::new("file.open", "Open").into()]),
        Menu::new("Edit", vec![Item::new("edit.copy", "Copy").into()]),
    ]))
}

#[trial]
fn a_command_click_on_a_title_is_reported() {
    let bar = two_menus();
    let seen = Rc::new(Cell::new(None));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        if let Some(at) = MenuBarUi::new(&bar).show(ui).command_opened {
            out.set(Some(at));
        }
    });
    fixture.os(Os::Linux).settle();
    let edit = fixture.by_label("Edit").expect("Edit title");
    fixture.click(&edit).settle();
    assert!(fixture.by_label("Copy").is_some(), "a plain click opens Edit");
    assert_eq!(seen.get(), None, "a plain click reports nothing");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    fixture.hold(egui::Modifiers::COMMAND);
    fixture.click(&edit).settle();
    fixture.hold(egui::Modifiers::NONE);
    assert!(fixture.by_label("Copy").is_some(), "a Ctrl+click opens Edit too");
    assert_eq!(seen.get(), Some(1), "and is reported for Edit");
}

#[trial]
fn the_app_opens_a_menu_again() {
    let bar = two_menus();
    let open = Rc::new(Cell::new(None::<usize>));
    let request = Rc::clone(&open);
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = MenuBarUi::new(&bar);
        if let Some(at) = request.take() {
            shown = shown.open_menu(at);
        }
        shown.show(ui);
    });
    fixture.os(Os::Linux).settle();
    assert!(fixture.by_label("Copy").is_none());
    open.set(Some(1));
    fixture.settle();
    assert!(fixture.by_label("Copy").is_some(), "Edit opens on request");
    open.set(Some(0));
    fixture.settle();
    assert!(fixture.by_label("Open").is_some() && fixture.by_label("Copy").is_none(), "File opens in its place");
    fixture.settle();
    assert!(fixture.by_label("Open").is_some(), "and stays open once the request is gone");
}

#[trial]
fn the_windows_layout_keeps_the_row_last() {
    let mut rows = rows();
    rows.push(Row::new(&["Edit", "Preferences"], CommandRef::new("prefs.general"), "General"));
    rows.push(Row::new(&["File"], CommandRef::new("file.exit"), "Exit"));
    customization().apply_showing(&mut rows, None, show_all);
    let mut bar = from_items(&["File", "Edit", "Image", "Help"], &rows);
    bar.tag_item(&CommandRef::new("file.exit"), ItemRole::Quit);
    bar.tag_menu("Edit", MenuRole::Edit);
    bar.tag_menu("File", MenuRole::File);
    bar.tag_submenu(MenuRole::Edit, "Preferences", ItemRole::Settings);
    for id in ["showAll:Edit", "showAll:File"] {
        bar.tag_item(&CommandRef::new(id), ItemRole::ShowAllMenuItems);
    }
    let laid = desktop_layout(&bar, Target::Windows, &LayoutOptions::new("App")).bar;
    let edit = ids(menu(&laid, "Edit"));
    assert_eq!(edit[edit.len() - 2..], ["---".to_owned(), "showAll:Edit".to_owned()], "after Preferences: {edit:?}");
    assert!(edit.contains(&"<Preferences>".to_owned()), "{edit:?}");
    let file = ids(menu(&laid, "File"));
    assert_eq!(file[file.len() - 2..], ["---".to_owned(), "showAll:File".to_owned()], "after Exit: {file:?}");
    assert!(file.contains(&"file.exit".to_owned()), "{file:?}");
}

#[trial]
fn a_menu_reopened_after_a_pick_stays_open() {
    let bar = two_menus();
    let open = Rc::new(Cell::new(None::<usize>));
    let request = Rc::clone(&open);
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = MenuBarUi::new(&bar);
        if let Some(at) = request.take() {
            shown = shown.open_menu(at);
        }
        shown.show(ui);
    });
    fixture.os(Os::Linux).settle();
    let edit = fixture.by_label("Edit").expect("Edit title");
    fixture.click(&edit).settle();
    let copy = fixture.by_label("Copy").expect("Copy");
    fixture.click(&copy);
    assert!(fixture.by_label("Copy").is_none(), "the pick closes Edit");
    open.set(Some(1));
    fixture.settle();
    assert!(fixture.by_label("Copy").is_some(), "Edit opens again after the pick");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(fixture.by_label("Copy").is_none(), "Escape closes it");
}

#[trial]
fn a_submenu_keeps_its_row_last() {
    let mut row = Item::new("showAll:Edit>Theme", "Show All Menu Items");
    row.role = Some(ItemRole::ShowAllMenuItems);
    let bar = MenuBar::new(vec![Menu::new(
        "Edit",
        vec![
            Item::new("edit.copy", "Copy").into(),
            Node::submenu(
                "Theme",
                vec![Item::new("theme.dark", "Dark").into(), Node::Separator, row.into(), Item::new("theme.next", "Next Theme").into()],
            ),
        ],
    )]);
    let laid = desktop_layout(&bar, Target::Windows, &LayoutOptions::new("App")).bar;
    let theme = ids(submenu(menu(&laid, "Edit"), "Theme"));
    assert_eq!(theme[theme.len() - 2..], ["---".to_owned(), "showAll:Edit>Theme".to_owned()], "{theme:?}");
}

#[trial]
fn the_pass_of_a_pick_reports_the_menu_closed() {
    let bar = two_menus();
    let seen = Rc::new(Cell::new(false));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| out.set(MenuBarUi::new(&bar).show(ui).open));
    fixture.os(Os::Linux).settle();
    let edit = fixture.by_label("Edit").expect("Edit title");
    fixture.click(&edit).settle();
    assert!(seen.get(), "Edit is open");
    let copy = fixture.by_label("Copy").expect("Copy").center();
    let button = |pressed| egui::Event::PointerButton { pos: copy, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    fixture.frame(vec![egui::Event::PointerMoved(copy)]);
    fixture.frame(vec![button(true)]);
    fixture.frame(vec![button(false)]);
    assert!(!seen.get(), "the pass that runs Copy reports Edit closed");
}

#[trial]
fn the_open_title_follows_a_switch() {
    let bar = two_menus();
    let seen = Rc::new(Cell::new(None));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| out.set(MenuBarUi::new(&bar).show(ui).open_title));
    fixture.os(Os::Linux).settle();
    let (file, edit) = (fixture.by_label("File").expect("File title"), fixture.by_label("Edit").expect("Edit title"));
    fixture.click(&edit).settle();
    assert_eq!(seen.get(), Some(1), "Edit is open");
    fixture.frame(vec![egui::Event::PointerMoved(file.center())]).settle();
    assert_eq!(seen.get(), Some(0), "hovering File switches to it");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert_eq!(seen.get(), None, "nothing is open");
}

#[trial]
fn a_folded_menu_reopens_through_the_overflow_menu() {
    let titles = ["File", "Edit", "Image", "Layer", "Select", "Filter", "View", "Window"];
    let bar = Tracked::new(MenuBar::new(
        titles.iter().map(|t| Menu::new(*t, vec![Item::new(CommandRef::new(format!("{t}.row")), format!("{t} row")).into()])).collect(),
    ));
    let open = Rc::new(Cell::new(None::<usize>));
    let request = Rc::clone(&open);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().show(ui, |ui, _| {
            let mut shown = MenuBarUi::new(&bar);
            if let Some(at) = request.get() {
                shown = shown.open_menu(at);
            }
            if shown.show(ui).open {
                request.set(None);
            }
        });
    });
    fixture.os(Os::Linux).room(egui::vec2(200.0, 400.0)).settle();
    assert!(fixture.by_label("Window").is_none(), "Window is folded into the overflow menu");
    open.set(Some(7));
    fixture.settle();
    assert!(fixture.by_label("Window").is_some(), "the overflow menu opens and lists Window");
}
