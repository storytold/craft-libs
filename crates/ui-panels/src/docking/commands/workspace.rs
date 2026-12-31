//! The Window › Workspace commands and how they change the workspace set.

use crate::runtime::commands::CommandState;
use craft_behavior::dock::{Workspace, WorkspaceSet};
use std::hash::Hash;

/// The Window › Workspace commands over the workspace set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui_macros::CommandSet)]
#[command(prefix = "workspace")]
#[non_exhaustive]
pub enum WorkspaceCommands {
    /// Return the current workspace to its stored layout.
    #[command(label = "Reset Workspace")]
    Reset,
    /// Ask for a name and save the live layout under it.
    #[command(label = "New Workspace…")]
    New,
    /// Ask which saved workspace to delete.
    #[command(label = "Delete Workspace…")]
    Delete,
    /// Refuse moves and closes until it is unlocked. Resizing still works, unless the dock holds the sizes too
    /// ([`DockConfig::lock_holds_sizes`](crate::docking::DockConfig::lock_holds_sizes)).
    #[command(label = "Lock Workspace", kind = "toggle")]
    Lock,
    /// Save the live layout as the current workspace's layout.
    #[command(label = "Save Workspace Changes")]
    SaveChanges,
    /// Ask which workspaces to edit.
    #[command(label = "Edit Workspaces…")]
    Edit,
}

/// What the host asks the user after a workspace command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WorkspaceAsk {
    /// A name for `WorkspaceSet::save`.
    Name,
    /// A saved workspace for `WorkspaceSet::delete`.
    Which,
    /// The workspaces to edit: the host shows its workspace editor.
    Edit,
}

/// Runs a workspace command: Reset, Save Changes and Lock take effect, New, Delete and Edit say what to ask.
pub fn run_workspace<P: Clone + Eq + Hash>(set: &mut WorkspaceSet<P>, live: &mut Workspace<P>, command: WorkspaceCommands) -> Option<WorkspaceAsk> {
    match command {
        WorkspaceCommands::Reset => {
            let _ = set.reset(live);
            None
        }
        WorkspaceCommands::Lock => {
            set.locked = !set.locked;
            None
        }
        WorkspaceCommands::New => Some(WorkspaceAsk::Name),
        WorkspaceCommands::Delete => Some(WorkspaceAsk::Which),
        WorkspaceCommands::SaveChanges => {
            let _ = set.save_changes(live);
            None
        }
        WorkspaceCommands::Edit => Some(WorkspaceAsk::Edit),
    }
}

/// The state of each workspace command: Reset when the current workspace has edits or an override, Save Changes
/// when it has edits, Delete while a saved workspace exists, Lock checked while the set is locked.
pub fn workspace_states<P: Clone + Eq + Hash>(set: &WorkspaceSet<P>) -> Vec<(WorkspaceCommands, CommandState)> {
    let edited = set.edited.contains_key(&set.current);
    let overridden = set.overrides.contains_key(&set.current);
    vec![
        (WorkspaceCommands::Reset, CommandState::new().enabled(edited || overridden)),
        (WorkspaceCommands::New, CommandState::new()),
        (WorkspaceCommands::Delete, CommandState::new().enabled(!set.saved.is_empty())),
        (WorkspaceCommands::Lock, CommandState::new().checked(set.locked)),
        (WorkspaceCommands::SaveChanges, CommandState::new().enabled(edited)),
        (WorkspaceCommands::Edit, CommandState::new()),
    ]
}
