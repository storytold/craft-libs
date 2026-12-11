//! ThemeCraft's menu bar in the window: its menus fire the View commands, and their shortcuts fire them too. Over the
//! bar alone, in a window just large enough for the bar and an open submenu.

use craft_host::target::Os;
use craft_menu::HelpCommand;
use craft_ui::contract::CommandSet as _;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::commands::CommandRef;
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::{Fixture, Target, trial};
use craft_ui_gallery::chrome::Menus;
use craft_ui_gallery::viewer::ViewCommands;
use std::cell::RefCell;
use std::rc::Rc;

/// The menu row or title named `name`.
pub(crate) fn menu_item(fixture: &Fixture, name: &str) -> Target {
    let tree = fixture.tree();
    [Role::MENU_ITEM, Role::MENU_ITEM_RADIO, Role::MENU_ITEM_CHECK_BOX]
        .into_iter()
        .flat_map(|role| fixture.by_role(role))
        .find(|item| tree.name_of(item.node) == Some(name))
        .unwrap_or_else(|| panic!("the menu item {name} shows"))
}

/// The View and Help commands fired since the last call.
fn fired(fixture: &Fixture) -> Vec<CommandRef> {
    take_output(fixture.ctx())
        .fired
        .into_iter()
        .map(|fired| fired.command)
        .filter(|command| ViewCommands::from_ref(command).is_some() || HelpCommand::from_command(command).is_some())
        .collect()
}

/// On Linux the menus are in the window: View › Mode › Dark fires Dark, Ctrl+Alt+1 fires Light, and Help › ThemeCraft
/// Help runs the help-center command and Help › About the about command (the dialog itself is the shell's).
#[trial]
fn the_window_menu_bar_fires_view_commands() {
    let menus = Rc::new(RefCell::new(Menus::new()));
    let shown = Rc::clone(&menus);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().show(ui));
    fixture.os(Os::Linux).room(egui::vec2(640.0, 360.0)).settle();
    let _ = fired(&fixture);
    for name in ["View", "Mode", "Dark"] {
        let item = menu_item(&fixture, name);
        fixture.click(&item).settle();
    }
    assert_eq!(fired(&fixture), [CommandRef::from(ViewCommands::Dark)], "the menu fired Dark");
    fixture.key(egui::Key::Num1, egui::Modifiers::COMMAND | egui::Modifiers::ALT).settle();
    assert_eq!(fired(&fixture), [CommandRef::from(ViewCommands::Light)], "the shortcut fired Light");
    let help = menu_item(&fixture, "Help");
    fixture.click(&help).settle();
    let row = menu_item(&fixture, "ThemeCraft Help");
    fixture.click(&row).settle();
    assert_eq!(fired(&fixture), [CommandRef::from(HelpCommand::HelpCenter.command_id())], "the Help row ran the help-center command");
    let help = menu_item(&fixture, "Help");
    fixture.click(&help).settle();
    let about = menu_item(&fixture, "About ThemeCraft");
    fixture.click(&about).settle();
    assert_eq!(fired(&fixture), [CommandRef::from(HelpCommand::About.command_id())], "the About row ran the about command");
}

/// The scene shortcuts Cmd+4 to Cmd+9, Check Contrast, Find and Back fire their commands; the Theme and View menus list
/// the rows they belong to.
#[trial]
fn the_theme_menus_shortcuts_fire_their_commands() {
    use craft_theme_editor::WorkspaceCommands;
    use craft_ui_gallery::viewer::PanelCommands;
    let menus = Rc::new(RefCell::new(Menus::new()));
    let shown = Rc::clone(&menus);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().show(ui));
    fixture.os(Os::Linux).room(egui::vec2(640.0, 360.0)).settle();
    let fired_all = |fixture: &Fixture| -> Vec<CommandRef> { take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command).collect() };
    let _ = fired_all(&fixture);
    let scenes = [
        (egui::Key::Num4, ViewCommands::SceneTimeline),
        (egui::Key::Num5, ViewCommands::SceneRibbon),
        (egui::Key::Num6, ViewCommands::SceneBrowse),
        (egui::Key::Num7, ViewCommands::SceneNodeGraph),
        (egui::Key::Num8, ViewCommands::SceneReader),
        (egui::Key::Num9, ViewCommands::SceneLauncher),
    ];
    for (key, scene) in scenes {
        fixture.key(key, egui::Modifiers::COMMAND).settle();
        assert_eq!(fired_all(&fixture), [CommandRef::from(scene)], "Cmd+{key:?} fires its scene");
    }
    fixture.key(egui::Key::K, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT).settle();
    assert_eq!(fired_all(&fixture), [CommandRef::from(PanelCommands::CheckContrast)], "Cmd+Shift+K fires Check Contrast");
    fixture.key(egui::Key::F, egui::Modifiers::COMMAND).settle();
    assert_eq!(fired_all(&fixture), [CommandRef::from(WorkspaceCommands::Find)], "Cmd+F fires Find");
    fixture.key(egui::Key::OpenBracket, egui::Modifiers::COMMAND | egui::Modifiers::ALT).settle();
    assert_eq!(fired_all(&fixture), [CommandRef::from(WorkspaceCommands::Back)], "Cmd+Alt+[ fires Back");
    for names in [["Theme", "Fix Contrast\u{2026}"], ["Theme", "Revert All to Base"], ["Edit", "Find\u{2026}"], ["View", "Forward"]] {
        fixture.click(&menu_item(&fixture, names[0])).settle();
        let _ = menu_item(&fixture, names[1]);
        fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    }
}
