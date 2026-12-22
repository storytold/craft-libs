//! The command sets the library itself declares.

use crate::runtime::frame::ChromeToggle;
use craft_behavior::EditCommand;
use craft_keymap::CommandRef;

/// The edit commands (11.3). A focused component that lists one in `KEYS.edits` takes it as
/// `Intent::Edit`; otherwise it is an app command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::CommandSet)]
#[command(prefix = "edit")]
#[non_exhaustive]
pub enum EditCommands {
    /// Cut the selection.
    #[command(label = "Cut", modal = "declared", edit = "cut", icon = "scissors", default = "Cmd+X")]
    Cut,
    /// Copy the selection.
    #[command(label = "Copy", modal = "declared", edit = "copy", icon = "copy", default = "Cmd+C")]
    Copy,
    /// Paste the clipboard.
    #[command(label = "Paste", modal = "declared", edit = "paste", default = "Cmd+V")]
    Paste,
    /// Select everything.
    #[command(label = "Select All", modal = "declared", edit = "select_all", default = "Cmd+A")]
    SelectAll,
    /// Undo the last edit.
    #[command(label = "Undo", modal = "declared", edit = "undo", icon = "undo", default = "Cmd+Z")]
    Undo,
    /// Redo the last undone edit.
    #[command(label = "Redo", modal = "declared", edit = "redo", icon = "redo", default = "Cmd+Shift+Z")]
    Redo,
    /// Delete the selection. Delete and Backspace both bind it (the key labelled Delete on macOS reports Backspace).
    /// Those keys stay a focused text part's own deletion; a run of the command (a menu row) reaches the text part as
    /// its edit.
    #[command(label = "Delete", modal = "declared", edit = "delete", icon = "trash", default = "Delete", default = "Backspace")]
    Delete,
}

impl EditCommands {
    /// Every edit command that a focused component can take as an `Intent::Edit`.
    pub const ALL: [EditCommands; 7] = [
        EditCommands::Cut,
        EditCommands::Copy,
        EditCommands::Paste,
        EditCommands::SelectAll,
        EditCommands::Undo,
        EditCommands::Redo,
        EditCommands::Delete,
    ];

    /// The intent a component takes this command as.
    pub const fn edit(self) -> Option<EditCommand> {
        Some(match self {
            EditCommands::Cut => EditCommand::Cut,
            EditCommands::Copy => EditCommand::Copy,
            EditCommands::Paste => EditCommand::Paste,
            EditCommands::SelectAll => EditCommand::SelectAll,
            EditCommands::Undo => EditCommand::Undo,
            EditCommands::Redo => EditCommand::Redo,
            EditCommands::Delete => EditCommand::Delete,
        })
    }

    /// The command an edit intent comes from.
    pub const fn of(command: EditCommand) -> Option<Self> {
        Some(match command {
            EditCommand::Cut => EditCommands::Cut,
            EditCommand::Copy => EditCommands::Copy,
            EditCommand::Paste => EditCommands::Paste,
            EditCommand::SelectAll => EditCommands::SelectAll,
            EditCommand::Undo => EditCommands::Undo,
            EditCommand::Redo => EditCommands::Redo,
            EditCommand::Delete => EditCommands::Delete,
            _ => return None,
        })
    }
}

/// The `window` commands (16.3): a floating container moves and resizes from the keyboard. macOS binds no chord to
/// them (9.2): the title-row menu offers both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::CommandSet)]
#[command(prefix = "window", scope = "window")]
#[non_exhaustive]
pub enum WindowCommand {
    /// Move the focused window with the arrow keys.
    #[command(label = "Move", default = "Alt+F7", no_default_on = "mac")]
    Move,
    /// Resize the focused window with the arrow keys.
    #[command(label = "Size", default = "Alt+F8", no_default_on = "mac")]
    Size,
}

// The chrome commands (spec 1.8): a bare Tab or Shift+Tab that passes the key stage's gate fires one for the window it
// was pressed in, and the window's shell hides its panels (`FrameOutput.chrome_toggles`). Rebinding a command moves its key.

/// The `window` commands that hide the panels of the window they run in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::CommandSet)]
#[command(prefix = "window")]
#[non_exhaustive]
pub enum ChromeCommand {
    /// Show or hide every panel of the window.
    #[command(label = "Show or Hide Panels", default = "Tab", modal = "blocked")]
    TogglePanels,
    /// Show or hide every panel of the window except the tools.
    #[command(label = "Show or Hide Panels Except Tools", default = "Shift+Tab", modal = "blocked")]
    TogglePanelsKeepTools,
}

/// The `window` commands that move focus between the window's panes and onto its menu bar (spec 9.4, 9.7). Their keys
/// are the window's before any component's; a chord another command binds is that command's (`WindowShortcut`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::CommandSet)]
#[command(prefix = "window")]
#[non_exhaustive]
pub enum NavCommand {
    /// Move focus to the next pane.
    #[command(label = "Next Pane", default = "F6")]
    NextPane,
    /// Move focus to the previous pane.
    #[command(label = "Previous Pane", default = "Shift+F6")]
    PreviousPane,
    /// Focus the window's menu bar.
    #[command(label = "Focus Menu Bar", default = "F10")]
    FocusMenuBar,
}

/// The `window` commands that move focus between an owner and its open tool windows. When the owner has no tool window
/// open they move between its panes instead, as `NavCommand::NextPane` and `PreviousPane` do, so the key still cycles
/// a window whose panels are all docked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::CommandSet)]
#[command(prefix = "window")]
#[non_exhaustive]
pub enum ToolWindowCommand {
    /// Focus the next tool window or return to its owner; with none open, focus the next pane.
    #[command(label = "Next Tool Window", default = "Ctrl+F6", modal = "blocked")]
    NextToolWindow,
    /// Focus the previous tool window or return to its owner; with none open, focus the previous pane.
    #[command(label = "Previous Tool Window", default = "Ctrl+Shift+F6", modal = "blocked")]
    PreviousToolWindow,
}

/// The `window` command that quits the app (egui's own quit shortcut, which the runtime clears at install, had the same
/// default). The runtime runs it: it asks the root window to close through the window's close path
/// (`WindowAction::Close`), so the app's close decision (`embed::logic`) asks about unsaved work as it does for the
/// window's close button. It fires whatever is open; under an app-modal layer the close path refuses the close and
/// brings the modal forward. Its default chord, like the window shortcuts', yields to another command that binds the
/// same chord; an app that reads its quit key from egui itself unbinds it in its overrides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::CommandSet)]
#[command(prefix = "window")]
#[non_exhaustive]
pub enum QuitCommand {
    /// Quit the app.
    #[command(label = "Quit", default = "Cmd+Q", modal = "always")]
    Quit,
}

/// Whether `command` is a library command whose default chords yield to another command that binds the same chord:
/// the window shortcuts and Quit. An app's binding beats the framework's default.
pub(crate) fn yields_default(command: &CommandRef) -> bool {
    use super::CommandSet as _;
    WindowShortcut::of(command).is_some() || QuitCommand::from_ref(command).is_some() || ToolWindowCommand::from_ref(command).is_some()
}

/// A key the window owns before any component: a chrome toggle (Tab), a pane move (F6) or the menu bar's focus (F10),
/// as the commands of `ChromeCommand` and `NavCommand` are bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowShortcut {
    Chrome(ChromeCommand),
    Pane { forward: bool },
    MenuBar,
}

impl WindowShortcut {
    /// The window shortcut `command` is, `None` for every other command.
    pub(crate) fn of(command: &CommandRef) -> Option<WindowShortcut> {
        use super::CommandSet as _;
        if let Some(chrome) = ChromeCommand::from_ref(command) {
            return Some(WindowShortcut::Chrome(chrome));
        }
        Some(match NavCommand::from_ref(command)? {
            NavCommand::NextPane => WindowShortcut::Pane { forward: true },
            NavCommand::PreviousPane => WindowShortcut::Pane { forward: false },
            NavCommand::FocusMenuBar => WindowShortcut::MenuBar,
        })
    }
}

impl ChromeCommand {
    /// Both commands.
    pub const ALL: [ChromeCommand; 2] = [ChromeCommand::TogglePanels, ChromeCommand::TogglePanelsKeepTools];

    /// The toggle the command writes to the output.
    pub const fn toggle(self) -> ChromeToggle {
        match self {
            ChromeCommand::TogglePanels => ChromeToggle::Panels,
            ChromeCommand::TogglePanelsKeepTools => ChromeToggle::PanelsKeepTools,
        }
    }
}
