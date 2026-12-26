//! Built-in words of the dock family.

craft_ui::words! {
    /// The words of New Workspace, Delete Workspace and Edit Workspaces beside the common OK, Cancel and Close and the
    /// list manager's Rename and Delete.
    pub struct WorkspaceDialogWords {
        new_title: "newWorkspaceDialog.title" = "New Workspace";
        name: "newWorkspaceDialog.name" = "Name";
        built_in: "newWorkspaceDialog.builtIn" = "A built-in workspace has this name.";
        replaces: "newWorkspaceDialog.replaces" = "A saved workspace has this name. OK replaces it.";
        capture: "newWorkspaceDialog.capture" = "Capture";
        capture_note: "newWorkspaceDialog.captureNote" = "Panel locations are always saved in the workspace.";
        shortcuts: "newWorkspaceDialog.shortcuts" = "Keyboard Shortcuts";
        menus: "newWorkspaceDialog.menus" = "Menus";
        toolbar: "newWorkspaceDialog.toolbar" = "Toolbar";
        delete_title: "deleteWorkspaceDialog.title" = "Delete Workspace";
        workspace: "deleteWorkspaceDialog.workspace" = "Workspace";
        current: "deleteWorkspaceDialog.current" = "The current workspace can't be deleted.";
        all_saved: "deleteWorkspaceDialog.allSaved" = "All Saved Workspaces";
        none_saved: "deleteWorkspaceDialog.noneSaved" = "There is no saved workspace to delete.";
        edit_title: "editWorkspacesDialog.title" = "Edit Workspaces";
        restore_original: "editWorkspacesDialog.restoreOriginal" = "Restore Original";
    }
}
