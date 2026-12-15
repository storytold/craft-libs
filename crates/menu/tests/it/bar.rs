//! The in-window bar's own rules over the model.

use craft_host::target::Os;
use craft_menu::{Builtin, Item, ItemKind, Menu, MenuBar, MenuBarUi, Node, Row, from_items};
use craft_ui::contract::Tracked;
use craft_ui::runtime::commands::{CommandRef, CommandState, FireSource};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::{Fixture, trial};

#[trial]
fn opted_in_commands_keep_the_cascade_open_for_pointer_and_keyboard_picks() {
    use craft_behavior::Mixed;
    use egui::{Key, Modifiers};

    let path = &["View", "Show"];
    let bar = Tracked::new(from_items(
        &["View"],
        &[
            Row::new(path, "view.grid", "Grid").kind(ItemKind::Check(false)).keep_open(true),
            Row::new(path, "view.rulers", "Rulers").kind(ItemKind::Check(false)).keep_open(true),
            Row::new(path, "view.options", "Options").kind(ItemKind::Check(false)),
        ],
    ));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let open = |fixture: &mut Fixture| {
        let view = fixture.by_label("View").expect("View title");
        fixture.click(&view).settle();
        let show = fixture.by_label("Show").expect("Show submenu");
        fixture.click(&show).settle();
    };
    let fired = |fixture: &Fixture| take_output(fixture.ctx()).fired.into_iter().map(|fire| (fire.command, fire.source)).collect::<Vec<_>>();

    open(&mut fixture);
    let grid = fixture.by_label("Grid").expect("Grid command");
    assert_eq!(fixture.tree().toggled_of(grid.node), Some(Mixed::Same(false)));
    fixture.click(&grid).settle();
    assert_eq!(fired(&fixture), [(CommandRef::new("view.grid"), FireSource::Menu)]);
    fixture.command_state("view.grid", CommandState::new().checked(true)).settle();
    let grid = fixture.by_label("Grid").expect("Grid stays visible after picking it");
    assert_eq!(fixture.tree().toggled_of(grid.node), Some(Mixed::Same(true)));

    fixture.type_key(Key::R, "r").settle();
    assert_eq!(fired(&fixture), [(CommandRef::new("view.rulers"), FireSource::Menu)]);
    let options = fixture.by_label("Options").expect("the submenu stays open after the keyboard pick");
    fixture.click(&options).settle();
    assert_eq!(fired(&fixture), [(CommandRef::new("view.options"), FireSource::Menu)]);
    assert!(fixture.by_label("Show").is_none(), "an ordinary command closes the whole menu, even with a check mark");

    open(&mut fixture);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Grid").is_none(), "Escape still dismisses the submenu");
    assert!(fired(&fixture).is_empty(), "Escape does not run a command");
}

#[trial]
fn keep_open_does_not_apply_to_local_minimize() {
    let bar = Tracked::new(MenuBar::new(vec![Menu::new(
        "Window",
        vec![Item::new(Builtin::Minimize.command(), "Minimize").keep_open(true).into()],
    )]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let window = fixture.by_label("Window").expect("Window title");
    fixture.click(&window).settle();
    let minimize = fixture.by_label("Minimize").expect("local Minimize action");
    fixture.click(&minimize).settle();
    assert!(
        fixture.by_label("Minimize").is_none(),
        "local window actions dismiss the menu even when keep_open is set"
    );
}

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
