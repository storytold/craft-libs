//! Stories of New Workspace, Delete Workspace and Edit Workspaces.

use super::{DeleteWorkspaceDialog, EditWorkspacesAction, EditWorkspacesDialog, NewWorkspaceDialog, WorkspaceRemoval};
use crate::buttons::Button;
use crate::contract::{Bind, Show as _, clicked};
use crate::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use craft_behavior::dock::{NamedWorkspace, Workspace, WorkspaceChrome, WorkspaceKeeps, WorkspaceSet};
use egui::Ui;

/// Essentials and Painting built in, Mine and Review saved, Review current.
fn workspaces() -> WorkspaceSet<u32> {
    let mut set = WorkspaceSet::new(vec![
        NamedWorkspace::new("essentials", "Essentials", Workspace::default()),
        NamedWorkspace::new("painting", "Painting", Workspace::default()),
    ]);
    for name in ["Mine", "Review"] {
        let _ = set.save(name, Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE);
    }
    set
}

#[story(NewWorkspaceDialog<'static, u32>, covers = [], drive = Drive::Never)]
fn new_workspace_dialog(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let set = data.value("set", workspaces());
    NewWorkspaceDialog::new(set).opened(Bind::given(true)).show(ui).into()
}

#[story(DeleteWorkspaceDialog<'static, u32>, covers = [], drive = Drive::Never)]
fn delete_workspace_dialog(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let set = data.value("set", workspaces());
    DeleteWorkspaceDialog::new(set).opened(Bind::given(true)).show(ui).into()
}

/// The label of the button that opens Edit Workspaces in its stories.
const OPEN: &str = "Edit Workspaces…";

/// Edit Workspaces over `start`, closed until its button opens it. The story is the host: it runs each reported action
/// on its set and live workspace, and the dialog shows the changed set from the next pass.
fn edit_workspaces(ui: &mut Ui, data: &mut StoryData, start: fn() -> WorkspaceSet<u32>) -> StoryOutput {
    edit_workspaces_as(ui, data, start, WorkspaceRemoval::Separate)
}

/// [`edit_workspaces`], offering Delete and Restore Original as `removal` says.
fn edit_workspaces_as(ui: &mut Ui, data: &mut StoryData, start: fn() -> WorkspaceSet<u32>, removal: WorkspaceRemoval) -> StoryOutput {
    let (((set, live), _), (open, open_at)) = data.pair_at(("set", (start(), Workspace::<u32>::default())), ("open", false));
    if clicked(&Button::new(OPEN).show(ui)) {
        *open = true;
    }
    let shown = EditWorkspacesDialog::new(set).opened(open_at.bind(&mut *open)).removal(removal).show(ui);
    // A refused action (a name another workspace has) leaves the set as it was; the dialog stays open either way.
    let _ = match &shown.action {
        Some(EditWorkspacesAction::Rename { id, name }) => set.rename(id, name),
        Some(EditWorkspacesAction::Delete(id)) => set.delete_live(id, live),
        Some(EditWorkspacesAction::RestoreOriginal(id)) => set.restore_original(id, live),
        None => Ok(()),
    };
    shown.into()
}

/// The set of [`workspaces`] with a saved override on Painting.
fn overridden() -> WorkspaceSet<u32> {
    let mut set = workspaces();
    set.overrides.insert("painting".to_owned(), Workspace::default());
    set
}

/// Opens Edit Workspaces from its button.
fn open(fixture: &mut Fixture) {
    if let Some(button) = fixture.by_label(OPEN) {
        fixture.click(&button).idle(4);
    }
}

/// Opens Edit Workspaces and picks the row `name`.
fn open_and_pick(fixture: &mut Fixture, name: &str) {
    open(fixture);
    if let Some(row) = fixture.by_label(name) {
        fixture.click(&row).idle(4);
    }
}

fn open_on_built_in(fixture: &mut Fixture) {
    open_and_pick(fixture, "Essentials");
}

fn open_on_saved(fixture: &mut Fixture) {
    open_and_pick(fixture, "Mine");
}

fn open_on_override(fixture: &mut Fixture) {
    open_and_pick(fixture, "Painting");
}

/// Edit Workspaces, opened from its button with nothing picked: every action waits for a row.
#[story(EditWorkspacesDialog<'static, u32>, covers = [], drive = Drive::Custom(open))]
fn edit_workspaces_dialog(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    edit_workspaces(ui, data, workspaces)
}

/// A built-in workspace picked: no Rename or Delete, and no Restore Original without an override.
#[story(EditWorkspacesDialog<'static, u32>, covers = [], drive = Drive::Custom(open_on_built_in))]
fn edit_workspaces_dialog_built_in(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    edit_workspaces(ui, data, workspaces)
}

/// A saved workspace picked: Rename and Delete are offered.
#[story(EditWorkspacesDialog<'static, u32>, covers = [], drive = Drive::Custom(open_on_saved))]
fn edit_workspaces_dialog_saved(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    edit_workspaces(ui, data, workspaces)
}

/// A built-in workspace with a saved override picked: Restore Original is offered.
#[story(EditWorkspacesDialog<'static, u32>, covers = [], drive = Drive::Custom(open_on_override))]
fn edit_workspaces_dialog_with_override(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    edit_workspaces(ui, data, overridden)
}

/// FilmCraft's one switching button (`WorkspaceRemoval::Switching`) on a built-in workspace with a saved override: it
/// reads Restore Original, where a saved workspace's reads Delete.
#[story(EditWorkspacesDialog<'static, u32>, covers = [], drive = Drive::Custom(open_on_override), title = "Switching removal")]
fn edit_workspaces_dialog_switching(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    edit_workspaces_as(ui, data, overridden, WorkspaceRemoval::Switching)
}
