//! The workspace's keys, in its command scope.

use craft_ui::contract::CommandSet;

/// The keys of the RAW Develop workspace. The clipping warnings are the scope's own commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CommandSet)]
#[command(prefix = "rawDevelop", scope = "rawDevelop")]
#[non_exhaustive]
pub enum RawDevelopCommands {
    /// Shows the picture before the settings while held.
    #[command(modal = "in_dialogs", label = "Before", kind = "momentary", default = "Y")]
    Before,
    /// The sampler tool.
    #[command(modal = "in_dialogs", label = "Color Sampler Tool", default = "S")]
    SamplerTool,
    /// The hand tool.
    #[command(modal = "in_dialogs", label = "Hand Tool", default = "H")]
    Hand,
    /// The zoom tool.
    #[command(modal = "in_dialogs", label = "Zoom Tool", default = "Z")]
    Zoom,
    /// Selects every raw of the filmstrip.
    #[command(modal = "in_dialogs", label = "Select All", default = "Cmd+A")]
    SelectAll,
    /// Opens the Synchronize window: the ticked groups of the shown raw go to the other selected raws.
    #[command(modal = "in_dialogs", label = "Sync Settings…", default = "Alt+S")]
    SyncSettings,
    /// Copies every settings group of the shown raw.
    #[command(modal = "in_dialogs", label = "Copy Edit Settings", default = "Cmd+C")]
    CopySettings,
    /// Opens the Copy Edit Settings window, which copies the ticked groups of the shown raw.
    #[command(modal = "in_dialogs", label = "Copy Selected Edit Settings…", default = "Cmd+Alt+C")]
    CopySelectedSettings,
    /// Pastes the copied groups onto every selected raw.
    #[command(modal = "in_dialogs", label = "Paste Edit Settings", default = "Cmd+V")]
    PasteSettings,
    /// Gives every selected raw the settings it had when the window opened.
    #[command(modal = "in_dialogs", label = "Reset to Open")]
    ResetToOpen,
    /// Gives every selected raw its default settings.
    #[command(modal = "in_dialogs", label = "Reset to Default")]
    ResetToDefault,
    /// Gives every selected raw the settings of the raw last opened, or finished with Done.
    #[command(modal = "in_dialogs", label = "Apply Previous Settings")]
    ApplyPrevious,
    /// Opens the Save Options window, which saves the selected raws as files.
    #[command(modal = "in_dialogs", label = "Save Images…")]
    SaveImages,
    /// Saves the selected raws with the built-in Save as DNG preset, without the window.
    #[command(modal = "in_dialogs", label = "Save as DNG")]
    SaveAsDng,
    /// Saves the selected raws with the built-in Save as JPEG preset, without the window.
    #[command(modal = "in_dialogs", label = "Save as JPEG")]
    SaveAsJpeg,
}
