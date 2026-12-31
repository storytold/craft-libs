//! The in-window bar's own rules over the model.

use craft_host::target::Os;
use craft_i18n::Direction;
use craft_menu::{Item, Menu, MenuBar, MenuBarUi, Node};
use craft_ui::contract::{ShowContainer as _, Tracked};
use craft_ui::layout_components::Stack;
use craft_ui::testing::{Fixture, trial};

#[trial]
fn compact_commands_and_submenus_share_the_same_row_height() {
    let bar = Tracked::new(MenuBar::new(vec![Menu::new(
        "File",
        vec![
            Item::new("file.open", "Open").into(),
            Node::submenu("Export", vec![Item::new("export.pdf", "PDF").into()]),
            Node::submenu("Recent", vec![]),
            Item::new(craft_menu::Builtin::Quit.command(), "Quit").into(),
        ],
    )]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).compact(true).icons(false).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let file = fixture.by_label("File").expect("File title");
    fixture.click(&file).settle();
    let ordinary = fixture.by_label("Open").expect("Open").rect.height();
    for label in ["Export", "Recent", "Quit"] {
        let height = fixture.by_label(label).expect("menu row").rect.height();
        assert!((height - ordinary).abs() < 1.0, "{label} is {height} high, Open is {ordinary}");
    }
}

/// A display-only submenu can remain reachable without making any of its children runnable.
#[trial]
fn a_submenu_can_show_disabled_children_without_running_them() {
    let bar = Tracked::new(MenuBar::new(vec![Menu::new(
        "View",
        vec![Node::submenu("Proof Setup", vec![Item::new("view.proof", "Working Space").enabled(false).into()]).open_with_disabled_children(true)],
    )]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let view = fixture.by_label("View").expect("View title");
    fixture.click(&view).settle();
    let proof = fixture.by_label("Proof Setup").expect("Proof Setup row");
    assert!(!fixture.tree().is_disabled_key(proof.node));
    fixture.click(&proof).settle();
    let working = fixture.by_label("Working Space").expect("the disabled child is visible");
    assert!(fixture.tree().is_disabled_key(working.node));
    craft_ui::runtime::frame::take_output(fixture.ctx());
    fixture.click(&working).settle();
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    assert!(craft_ui::runtime::frame::take_output(fixture.ctx()).fired.is_empty(), "neither clicking nor Enter runs the disabled child");
}

#[trial]
fn disabled_child_opt_in_preserves_explicit_disabling_empty_and_nested_menus() {
    let disabled = || vec![Item::new("view.proof", "Working Space").enabled(false).into()];
    let bar = Tracked::new(MenuBar::new(vec![Menu::new(
        "View",
        vec![
            Node::submenu("Automatic", disabled()),
            Node::submenu("Explicitly Disabled", disabled()).open_with_disabled_children(true).enabled(false),
            Node::submenu("Empty", vec![]).open_with_disabled_children(true),
            Node::submenu("Nested", vec![Node::submenu("Proof Setup", disabled()).open_with_disabled_children(true)]),
        ],
    )]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let view = fixture.by_label("View").expect("View title");
    fixture.click(&view).settle();
    for label in ["Automatic", "Explicitly Disabled", "Empty"] {
        let row = fixture.by_label(label).expect("submenu row");
        assert!(fixture.tree().is_disabled_key(row.node), "{label} stays disabled");
        fixture.click(&row).settle();
        assert!(fixture.by_label("Working Space").is_none());
    }
    let nested = fixture.by_label("Nested").expect("nested parent");
    assert!(!fixture.tree().is_disabled_key(nested.node), "an opted-in descendant makes its ancestors reachable");
    fixture.click(&nested).settle();
    let proof = fixture.by_label("Proof Setup").expect("nested Proof Setup");
    fixture.click(&proof).settle();
    assert!(fixture.by_label("Working Space").is_some());
}

/// A submenu the app disables stays greyed and never opens, though its rows could be chosen
/// (Open Recent with a placeholder row while the app keeps no recent files).
#[trial]
fn a_disabled_submenu_is_greyed_and_does_not_open() {
    let bar = Tracked::new(MenuBar::new(vec![Menu::new(
        "File",
        vec![
            Node::submenu("Open Recent", vec![Item::new("file.recent.a", "notes.txt").into()]).enabled(false),
            Node::submenu("Export", vec![Item::new("file.export.pdf", "PDF").into()]),
        ],
    )]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    // The in-window bar's rules; a Mac's menus are in the system bar.
    fixture.os(Os::Linux);
    fixture.settle();
    let Some(file) = fixture.by_label("File") else { panic!("the bar shows File") };
    fixture.click(&file).settle();
    let Some(recent) = fixture.by_label("Open Recent") else { panic!("File shows Open Recent") };
    let Some(export) = fixture.by_label("Export") else { panic!("File shows Export") };
    assert!(fixture.tree().is_disabled_key(recent.node), "the disabled submenu is greyed");
    assert!(!fixture.tree().is_disabled_key(export.node), "its enabled sibling is not");
    fixture.click(&recent).settle();
    assert!(fixture.by_label("notes.txt").is_none(), "a click does not open it");
    fixture.click(&export).settle();
    assert!(fixture.by_label("PDF").is_some(), "the enabled one opens");
}

/// A model item marked `mixed` reaches the row as the mixed toggle state: the bar's row builder maps
/// `ItemKind::Mixed` to a checked row showing the mixed dash, so a screen reader hears "mixed" where a
/// plain checked item is heard as "checked".
#[trial]
fn a_mixed_item_in_the_bar_reports_the_mixed_state() {
    use craft_behavior::Mixed;
    let bar = Tracked::new(MenuBar::new(vec![Menu::new(
        "Edit",
        vec![
            Item::new("edit.snap", "Snap").mixed().into(),
            Item::new("edit.rulers", "Rulers").check(true).into(),
            Item::new("edit.grid", "Show Grid").into(),
        ],
    )]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    // The in-window bar's rows; the same row builder runs for a context menu.
    fixture.os(Os::Linux);
    fixture.settle();
    let Some(edit) = fixture.by_label("Edit") else { panic!("the bar shows Edit") };
    fixture.click(&edit).settle();
    let tree = fixture.tree();
    let mixed = fixture.by_label("Snap").expect("Edit shows the mixed item").node;
    let checked = fixture.by_label("Rulers").expect("Edit shows the checked item").node;
    let plain = fixture.by_label("Show Grid").expect("Edit shows the plain item").node;
    assert_eq!(tree.toggled_of(mixed), Some(Mixed::Mixed), "the mixed item reports the mixed state");
    assert_eq!(tree.toggled_of(checked), Some(Mixed::Same(true)), "a checked item reports checked");
    assert_eq!(tree.toggled_of(plain), None, "a plain item reports no toggle state");
}

#[trial]
fn hovering_another_title_switches_the_open_menu() {
    let bar = Tracked::new(MenuBar::new(vec![
        Menu::new("File", vec![Item::new("file.open", "Open file").into()]),
        Menu::new("Edit", vec![Item::new("edit.copy", "Copy item").into()]),
    ]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let edit = fixture.by_label("Edit").expect("Edit title");
    fixture.frame(vec![egui::Event::PointerMoved(edit.center())]).settle();
    assert!(fixture.by_label("Copy item").is_none());
    let file = fixture.by_label("File").expect("File title");
    fixture.click(&file).settle();
    assert!(fixture.by_label("Open file").is_some());
    fixture.frame(vec![egui::Event::PointerMoved(edit.center())]).settle();
    assert!(fixture.by_label("Open file").is_none());
    assert!(fixture.by_label("Copy item").is_some());
}

/// `alt_keys` reaches the bar's view when it changes: on, a lone Alt focuses the bar and Alt+F opens File; turned off,
/// neither does, and F10 followed by F still opens File.
#[trial]
fn alt_keys_off_leaves_alt_to_the_app_and_keeps_f10() {
    use craft_ui::contract::Show as _;
    use egui::{Key, Modifiers};
    use std::cell::Cell;
    use std::rc::Rc;
    let bar = Tracked::new(MenuBar::new(vec![
        Menu::new("File", vec![Item::new("file.open", "Open file").into()]),
        Menu::new("Edit", vec![Item::new("edit.copy", "Copy item").into()]),
    ]));
    let (alt_keys, button) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(None)));
    let (shown, seen) = (Rc::clone(&alt_keys), Rc::clone(&button));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).alt_keys(shown.get()).show(ui);
        seen.set(Some(craft_ui::buttons::Button::new("Layer").show(ui).response.id));
    });
    fixture.os(Os::Windows).settle();
    let layer = button.get().expect("the button ran");
    for on in [true, false] {
        alt_keys.set(on);
        craft_ui::runtime::focus::request(fixture.ctx(), craft_ui::runtime::focus::FocusTarget::Id(layer));
        fixture.settle();
        assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(layer), "alt_keys {on}: the button has the keyboard");
        fixture.hold(Modifiers::ALT).settle();
        fixture.hold(Modifiers::NONE).settle();
        let on_bar = fixture.focused_stop().is_some_and(|(id, _)| id != layer);
        assert_eq!(on_bar, on, "alt_keys {on}: a lone Alt focuses the bar only where Alt reaches it");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        fixture.key(Key::F, Modifiers::ALT).settle();
        assert_eq!(fixture.by_label("Open file").is_some(), on, "alt_keys {on}: Alt+F opens File only where Alt reaches the bar");
        fixture.key(Key::Escape, Modifiers::NONE);
        fixture.key(Key::Escape, Modifiers::NONE).settle();
    }
    fixture.key(Key::F10, Modifiers::NONE).settle();
    fixture.key(Key::F, Modifiers::NONE).settle();
    assert!(fixture.by_label("Open file").is_some(), "with alt_keys off, F10 then F opens File");
}

/// A `keep_open` row runs its command and leaves the menu open (Show All Menu Items); an ordinary row closes it.
#[trial]
fn a_keep_open_row_runs_and_leaves_the_menu_open() {
    let bar = Tracked::new(MenuBar::new(vec![Menu::new(
        "Edit",
        vec![Item::new("edit.copy", "Copy").into(), Item::new("edit.show_all", "Show All Menu Items").keep_open(true).into()],
    )]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let edit = fixture.by_label("Edit").expect("Edit title");
    fixture.click(&edit).settle();
    craft_ui::runtime::frame::take_output(fixture.ctx());
    let show_all = fixture.by_label("Show All Menu Items").expect("the kept-open row");
    fixture.click(&show_all).settle();
    let fired = craft_ui::runtime::frame::take_output(fixture.ctx()).fired;
    assert!(fired.iter().any(|f| f.command.id == "edit.show_all"), "the row runs its command: {fired:?}");
    assert!(fixture.by_label("Copy").is_some(), "the menu stays open");
    let copy = fixture.by_label("Copy").expect("Copy row");
    fixture.click(&copy).settle();
    assert!(fixture.by_label("Copy").is_none(), "an ordinary row closes the menu");
}

/// The app answers a kept-open row by changing the menu under it (Show All Menu Items shows the hidden rows and goes
/// away): the menu stays open with the new rows.
#[trial]
fn a_menu_stays_open_when_its_kept_open_row_changes_it() {
    let edit = |rows: Vec<Node>| Tracked::new(MenuBar::new(vec![Menu::new("Edit", rows)]));
    let bar = std::rc::Rc::new(std::cell::RefCell::new(edit(vec![
        Item::new("edit.copy", "Copy").into(),
        Item::new("edit.show_all", "Show All Menu Items").keep_open(true).into(),
    ])));
    let shown = std::rc::Rc::clone(&bar);
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&shown.borrow()).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let title = fixture.by_label("Edit").expect("Edit title");
    fixture.click(&title).settle();
    let show_all = fixture.by_label("Show All Menu Items").expect("the kept-open row");
    fixture.click(&show_all).settle();
    *bar.borrow_mut() = edit(vec![Item::new("edit.copy", "Copy").into(), Item::new("edit.fade", "Fade").into()]);
    fixture.settle();
    assert!(fixture.by_label("Fade").is_some(), "the menu stays open and shows the row that was hidden");
    assert!(fixture.by_label("Show All Menu Items").is_none(), "the row that ran is gone");
}

/// A row's detail is a second line under its label, which makes the row taller, and its accessible description.
#[trial]
fn a_rows_detail_is_a_line_under_the_label_and_its_description() {
    let bar = Tracked::new(MenuBar::new(vec![Menu::new(
        "File",
        vec![Item::new("file.recent.0", "notes.txt").into(), Item::new("file.recent.1", "gone.txt").detail("Missing").into()],
    )]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let file = fixture.by_label("File").expect("File title");
    fixture.click(&file).settle();
    let plain = fixture.by_label("notes.txt").expect("the plain row");
    let missing = fixture.by_label("gone.txt").expect("the row with a detail");
    assert!(missing.rect.height() > plain.rect.height(), "the detail adds a line");
    assert_eq!(fixture.tree().description_of(missing.node), Some("Missing"), "the detail is the row's description");
    assert_ne!(fixture.tree().description_of(plain.node), Some("Missing"));
}

/// photocraft#26021: a system set to right-handed menus opens each menu to the left of its title's right edge. In a
/// right-to-left bar the menus hang there either way.
#[trial]
fn right_aligned_menus_end_at_their_titles_right_edge() {
    let titles = ["File", "Edit", "Image", "Layer", "Type", "Select", "Filter", "View"];
    let menus = titles.map(|title| Menu::new(title, vec![Item::new(format!("{title}.row").as_str(), "A row wider than its title").into()]));
    let bar = Tracked::new(MenuBar::new(menus.into()));
    for (direction, right_aligned) in [(Direction::Ltr, false), (Direction::Ltr, true), (Direction::Rtl, false), (Direction::Rtl, true)] {
        let bar = bar.clone();
        let mut fixture = Fixture::new(move |ui| {
            // The bar is only as wide as its titles unless a full-width container holds it.
            Stack::new().fill_width().show(ui, |ui, _| {
                MenuBarUi::new(&bar).right_aligned(right_aligned).show(ui);
            });
        });
        fixture.os(Os::Windows).room(egui::vec2(800.0, 300.0)).direction(direction).settle();
        // Filter has room for its menu, 204 points wide, on both sides in both reading directions.
        let filter = fixture.by_label("Filter").expect("Filter title");
        fixture.click(&filter).settle();
        let popups = craft_ui::runtime::overlay::open_popups(fixture.ctx());
        let [(_, title, menu)] = popups[..] else { panic!("one open menu: {popups:?}") };
        let case = format!("{direction:?}, right_aligned {right_aligned}: title {title:?}, menu {menu:?}");
        assert!(menu.width() > title.width() + 8.0, "the menu is wider than its title, {case}");
        let from_right = right_aligned || direction == Direction::Rtl;
        assert_eq!((menu.right() - title.right()).abs() < 1.0, from_right, "{case}");
        assert_eq!((menu.left() - title.left()).abs() < 1.0, !from_right, "{case}");
    }
}
