//! The Edit and Theme menus' workspace commands follow the selection, the app scope and the draft.

use crate::fixtures::two_mode_session;
use craft_behavior::edit_history::Step;
use craft_theme::edit::{Modes, RoleWrite, Scope, role_edit};
use craft_theme::{AppId, ColorToken, Contrast, Mode, Rgba};
use craft_theme_editor::{Selection, SessionEdit, ThemeList, ThemeWorkspace, WorkspaceCommands};
use craft_ui::runtime::commands::{CommandRef, CommandStates};
use craft_ui::testing::trial;

fn states(workspace: &ThemeWorkspace, apps: &[AppId]) -> CommandStates {
    let key = workspace.sessions.iter().next().expect("a session is open").key();
    let mut states = CommandStates::new();
    workspace.command_states(&mut states, &key, apps, &ThemeList::default(), 0);
    states
}

fn enabled(states: &CommandStates, command: impl Into<CommandRef>) -> bool {
    states.get(&command.into()).is_some_and(|state| state.is_enabled())
}

/// Copy Code takes the selected role's code; Remove App Values is on only in an app's scope where the app has values,
/// and removes them in one step; the Variants radio follows the draft; the Scope radio follows the scope.
#[trial]
fn theme_menu_commands_follow_scope_and_selection() {
    let mut workspace = ThemeWorkspace::new();
    let key = workspace.sessions.open(two_mode_session()).key();
    let app = AppId::parse("photocraft").unwrap();
    let apps = [app.clone()];

    assert!(!enabled(&states(&workspace, &apps), WorkspaceCommands::CopyCode), "nothing selected");
    workspace.selection.edit(|selected| selected.select(Selection::Role(ColorToken::StateSelected)));
    assert!(enabled(&states(&workspace, &apps), WorkspaceCommands::CopyCode));
    assert_eq!(workspace.run(&WorkspaceCommands::CopyCode.into(), &key, Contrast::Standard).as_deref(), Some("state.selected"));

    let checked = |states: &CommandStates, command: CommandRef| states.get(&command).and_then(|state| state.is_checked());
    let shown = states(&workspace, &apps);
    assert_eq!(checked(&shown, WorkspaceCommands::VariantsBoth.into()), Some(true));
    assert_eq!(checked(&shown, WorkspaceCommands::ScopeAll.into()), Some(true));
    assert!(!enabled(&shown, WorkspaceCommands::RemoveAppValues), "all apps");

    workspace.run(&WorkspaceCommands::scope(&app), &key, Contrast::Standard);
    assert_eq!(*workspace.app, Some(app.clone()));
    assert_eq!(checked(&states(&workspace, &apps), WorkspaceCommands::scope(&app)), Some(true));
    assert!(!enabled(&states(&workspace, &apps), WorkspaceCommands::RemoveAppValues), "the app has no values yet");

    let session = workspace.sessions.get_mut(&key).unwrap();
    let scope = Scope::new(Some(app.clone()), Contrast::Standard);
    let edit = role_edit(session.draft(), &scope, Modes::One(Mode::Dark), ColorToken::SurfacePanel, RoleWrite::Color(Rgba::rgb(1, 2, 3)));
    session.edit(SessionEdit::set(edit, "Pin")).unwrap();
    assert!(enabled(&states(&workspace, &apps), WorkspaceCommands::RemoveAppValues));
    workspace.run(&WorkspaceCommands::RemoveAppValues.into(), &key, Contrast::Standard);
    let session = workspace.sessions.get_mut(&key).unwrap();
    assert!(!session.draft().apps.contains_key(&app), "the app's values are gone");
    session.step(Step::Undo);
    assert!(session.draft().apps.contains_key(&app), "one undo brings them back");
}

/// Find asks the Roles panel for focus; Back and Forward step the selection and are on only where there is a step;
/// Use and Delete with a `theme` parameter queue the action for that theme, not the shown one.
#[trial]
fn find_back_forward_and_the_library_row_commands_run() {
    let mut workspace = ThemeWorkspace::new();
    let key = workspace.sessions.open(two_mode_session()).key();
    let run = |workspace: &mut ThemeWorkspace, command: CommandRef| workspace.run(&command, &key, Contrast::Standard);
    run(&mut workspace, WorkspaceCommands::Find.into());
    assert!(*workspace.find, "Find asks for the search field");

    assert!(!enabled(&states(&workspace, &[]), WorkspaceCommands::Back), "no selection history yet");
    workspace.selection.edit(|selected| selected.select(Selection::Role(ColorToken::StateSelected)));
    workspace.selection.edit(|selected| selected.select(Selection::Role(ColorToken::TextNormal)));
    assert!(enabled(&states(&workspace, &[]), WorkspaceCommands::Back));
    run(&mut workspace, WorkspaceCommands::Back.into());
    assert_eq!(workspace.selection.get(), &Selection::Role(ColorToken::StateSelected), "Back returns to the earlier selection");
    assert!(enabled(&states(&workspace, &[]), WorkspaceCommands::Forward));
    run(&mut workspace, WorkspaceCommands::Forward.into());
    assert_eq!(workspace.selection.get(), &Selection::Role(ColorToken::TextNormal));

    let other = craft_theme::ThemeId::parse("other-theme").unwrap();
    run(&mut workspace, WorkspaceCommands::delete_from_library(&other));
    assert_eq!(workspace.library_actions.len(), 1, "the row's Delete queues one action");
    assert!(matches!(&workspace.library_actions[0], craft_theme_editor::LibraryAction::Delete(craft_theme_store::FileId::Theme(id)) if *id == other));
}
