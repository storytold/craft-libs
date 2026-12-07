//! The in-window bar's own rules over the model.

use craft_host::target::Os;
use craft_menu::{Item, Menu, MenuBar, MenuBarUi, Node};
use craft_ui::contract::Tracked;
use craft_ui::testing::{Fixture, trial};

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

/// In a compact, text-only bar a submenu row is as tall as the command rows around it, enabled or
/// not: it takes the menu's `compact` and `icons` as they do.
#[trial]
fn a_compact_text_only_bar_gives_submenu_rows_the_command_rows_height() {
    let bar = Tracked::new(MenuBar::new(vec![Menu::new(
        "File",
        vec![
            Item::new("file.new", "New").into(),
            Node::submenu("Export", vec![Item::new("file.export.pdf", "PDF").into()]),
            Node::submenu("Open Recent", vec![Item::new("file.recent.a", "notes.txt").into()]).enabled(false),
        ],
    )]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).compact(true).icons(false).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let file = fixture.by_label("File").expect("File title");
    fixture.click(&file).settle();
    let new = fixture.by_label("New").expect("New row").rect;
    for label in ["Export", "Open Recent"] {
        let row = fixture.by_label(label).expect("submenu row").rect;
        assert!((row.height() - new.height()).abs() < 0.5, "{label} is {} tall, the command row {}", row.height(), new.height());
        assert!((row.left() - new.left()).abs() < 0.5, "{label} starts where the command row does");
    }
}
