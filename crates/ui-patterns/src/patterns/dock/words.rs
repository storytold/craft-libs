//! Built-in words of the dock family.

craft_ui::words! {
    /// The words of New Workspace, Delete Workspace and Edit Workspaces beside the common OK, Cancel and Close and the
    /// list manager's Rename and Delete.
    pub struct WorkspaceDialogWords {
        new_title: "newWorkspaceDialog.title" = "New Workspace";
        name: "newWorkspaceDialog.name" = "Name";
        built_in: "newWorkspaceDialog.builtIn" = "A built-in workspace has this name.";
        special_characters: "newWorkspaceDialog.specialCharacters" = "These characters can't be used in a workspace name: & / : \\";
        period: "newWorkspaceDialog.period" = "A workspace name can't contain a period.";
        replaces: "newWorkspaceDialog.replaces" = "A saved workspace has this name. OK replaces it.";
        capture: "newWorkspaceDialog.capture" = "Capture";
        capture_note: "newWorkspaceDialog.captureNote" = "Panel locations are always saved in the workspace.";
        shortcuts: "newWorkspaceDialog.shortcuts" = "Keyboard Shortcuts";
        menus: "newWorkspaceDialog.menus" = "Menus";
        toolbar: "newWorkspaceDialog.toolbar" = "Toolbar";
        delete_title: "deleteWorkspaceDialog.title" = "Delete Workspace";
        workspace: "deleteWorkspaceDialog.workspace" = "Workspace";
        current: "deleteWorkspaceDialog.current" = "The current workspace can't be deleted.";
        active: template "deleteWorkspaceDialog.active" = "{name} (Active)";
        edit_title: "editWorkspacesDialog.title" = "Edit Workspaces";
        restore_original: "editWorkspacesDialog.restoreOriginal" = "Restore Original";
    }
}
