//! Stories of `WorkspaceSwitcher`.

use super::{SwitcherActions, SwitcherKind, WorkspaceSwitcher};
use crate::docking::WorkspaceCommands;
use crate::pickers::SelectLook;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_behavior::dock::{NamedWorkspace, Workspace, WorkspaceSet};
use egui::Ui;

#[story(WorkspaceSwitcher<'static, u32>, covers = [], drive = Drive::Never)]
fn workspace_switcher(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let essentials = NamedWorkspace::new("essentials", "Essentials", Workspace::<u32>::default());
    let painting = NamedWorkspace::new("painting", "Painting", Workspace::<u32>::default());
    let set = WorkspaceSet::new(vec![essentials, painting]);
    WorkspaceSwitcher::new(&set).show(ui).into()
}

/// A switcher whose list offers the app's own command rows in place of the default ones.
#[story(WorkspaceSwitcher<'static, u32>, covers = [], drive = Drive::Never)]
fn workspace_switcher_commands(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let essentials = NamedWorkspace::new("essentials", "Essentials", Workspace::<u32>::default());
    let set = WorkspaceSet::new(vec![essentials]);
    WorkspaceSwitcher::new(&set).commands(vec![WorkspaceCommands::New.into(), WorkspaceCommands::Reset.into()]).show(ui).into()
}

/// The switcher of an app header whose list shows the command rows under the names, with no More options button.
#[story(WorkspaceSwitcher<'static, u32>, covers = [], drive = Drive::Never)]
fn workspace_switcher_inline_actions(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let editing = NamedWorkspace::new("editing", "Editing", Workspace::<u32>::default());
    let color = NamedWorkspace::new("color", "Color", Workspace::<u32>::default());
    let set = WorkspaceSet::new(vec![editing, color]);
    WorkspaceSwitcher::new(&set).kind(SwitcherKind::Caps).actions(SwitcherActions::Inline).show(ui).into()
}

/// The compact caps switcher of an app header: the current name upper-cased; its list keeps the names as they are.
#[story(WorkspaceSwitcher<'static, u32>, covers = [], drive = Drive::Never)]
fn workspace_switcher_caps(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let editing = NamedWorkspace::new("editing", "Editing", Workspace::<u32>::default());
    let color = NamedWorkspace::new("color", "Color", Workspace::<u32>::default());
    let set = WorkspaceSet::new(vec![editing, color]);
    WorkspaceSwitcher::new(&set).kind(SwitcherKind::Caps).show(ui).into()
}

/// The caps switcher as a label: the current name upper-cased with the workspaces glyph after it, on no box.
#[story(WorkspaceSwitcher<'static, u32>, covers = [], drive = Drive::Never)]
fn workspace_switcher_caps_mark(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let editing = NamedWorkspace::new("editing", "Editing", Workspace::<u32>::default());
    let color = NamedWorkspace::new("color", "Color", Workspace::<u32>::default());
    let set = WorkspaceSet::new(vec![editing, color]);
    WorkspaceSwitcher::new(&set).kind(SwitcherKind::CapsMark).actions(SwitcherActions::Inline).show(ui).into()
}

/// A quiet switcher, as wide as the current workspace's name, beside a longer one: it sits on the panel surface with
/// no edge until it has focus.
#[story(WorkspaceSwitcher<'static, u32>, covers = [], drive = Drive::Never)]
fn workspace_switcher_quiet(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let essentials = NamedWorkspace::new("essentials", "Essentials", Workspace::<u32>::default());
    let long = NamedWorkspace::new("print", "Print production and prepress", Workspace::<u32>::default());
    let set = WorkspaceSet::new(vec![essentials, long]);
    WorkspaceSwitcher::new(&set).look(SelectLook::Quiet).show(ui).into()
}
