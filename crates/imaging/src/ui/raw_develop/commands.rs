//! The workspace's keys, in its command scope.

use craft_ui::contract::CommandSet;

use super::grid::RawLabel;

/// The keys of the RAW Develop workspace. The clipping warnings are the scope's own commands.
///
/// The ratings, labels, Set as Reject and Mark for Deletion act on the selected photos; the filmstrip's right-click menu
/// runs the same commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CommandSet)]
#[command(prefix = "rawDevelop", scope = "rawDevelop")]
#[non_exhaustive]
pub enum RawDevelopCommands {
    /// Shows the picture before the settings while held.
    #[command(modal = "in_dialogs", label = "Before", kind = "momentary", default = "Y")]
    Before,
    /// Shows the picture before the settings until pressed again: the button under the preview.
    #[command(modal = "in_dialogs", label = "Show Before", kind = "toggle", default = "\\")]
    ShowBefore,
    /// Goes through the before and after views: the button under the preview.
    #[command(modal = "in_dialogs", label = "Before and After Views", kind = "toggle", default = "Q")]
    BeforeAfterViews,
    /// One picture, after the settings.
    #[command(modal = "in_dialogs", label = "Single View", kind = "radio", group = "rawDevelop.beforeAfter")]
    ViewSingle,
    /// Before and after side by side.
    #[command(modal = "in_dialogs", label = "Left and Right", kind = "radio", group = "rawDevelop.beforeAfter")]
    ViewLeftRight,
    /// One picture split into a left half before and a right half after.
    #[command(modal = "in_dialogs", label = "Left and Right Split", kind = "radio", group = "rawDevelop.beforeAfter")]
    ViewLeftRightSplit,
    /// Before above after.
    #[command(modal = "in_dialogs", label = "Top and Bottom", kind = "radio", group = "rawDevelop.beforeAfter")]
    ViewTopBottom,
    /// One picture split into a top half before and a bottom half after.
    #[command(modal = "in_dialogs", label = "Top and Bottom Split", kind = "radio", group = "rawDevelop.beforeAfter")]
    ViewTopBottomSplit,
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
    /// Clears the stars.
    #[command(modal = "in_dialogs", label = "No Rating", default = "0")]
    RateNone,
    /// One star.
    #[command(modal = "in_dialogs", label = "1 Star", default = "1")]
    Rate1,
    /// Two stars.
    #[command(modal = "in_dialogs", label = "2 Stars", default = "2")]
    Rate2,
    /// Three stars.
    #[command(modal = "in_dialogs", label = "3 Stars", default = "3")]
    Rate3,
    /// Four stars.
    #[command(modal = "in_dialogs", label = "4 Stars", default = "4")]
    Rate4,
    /// Five stars.
    #[command(modal = "in_dialogs", label = "5 Stars", default = "5")]
    Rate5,
    /// The red label, or none when the photo has it.
    #[command(modal = "in_dialogs", label = "Select", default = "6")]
    LabelSelect,
    /// The yellow label, or none when the photo has it.
    #[command(modal = "in_dialogs", label = "Second", default = "7")]
    LabelSecond,
    /// The green label, or none when the photo has it.
    #[command(modal = "in_dialogs", label = "Approved", default = "8")]
    LabelApproved,
    /// The blue label, or none when the photo has it.
    #[command(modal = "in_dialogs", label = "Review", default = "9")]
    LabelReview,
    /// The purple label, or none when the photo has it.
    #[command(modal = "in_dialogs", label = "To Do", default = "Cmd+Shift+0")]
    LabelToDo,
    /// Rejects the photo, or takes the reject back.
    #[command(modal = "in_dialogs", label = "Set as Reject", kind = "toggle", default = "Alt+Delete")]
    Reject,
    /// Marks the photo for deletion on Done, or takes the mark back.
    #[command(modal = "in_dialogs", label = "Mark for Deletion", kind = "toggle")]
    MarkForDeletion,
    /// The grid view in place of the preview.
    #[command(modal = "in_dialogs", label = "Grid View", kind = "toggle", default = "G")]
    GridView,
    /// The filmstrip as a row under the preview.
    #[command(modal = "in_dialogs", label = "Horizontal", kind = "radio", group = "rawDevelop.orientation")]
    FilmstripHorizontal,
    /// The filmstrip as a column at the start edge.
    #[command(modal = "in_dialogs", label = "Vertical", kind = "radio", group = "rawDevelop.orientation")]
    FilmstripVertical,
    /// Turns the filmstrip between a column and a row.
    #[command(modal = "in_dialogs", label = "Filmstrip Orientation", default = "Cmd+Shift+F")]
    FilmstripOrientation,
    /// The tiles show the raws' names.
    #[command(modal = "in_dialogs", label = "Show Filenames", kind = "toggle")]
    ShowFilenames,
    /// The tiles show the stars and the colour labels.
    #[command(modal = "in_dialogs", label = "Show Ratings & Color Labels", kind = "toggle")]
    ShowRatings,
}

impl RawDevelopCommands {
    /// The rating commands, no stars first: Set Rating's rows.
    pub const RATINGS: [RawDevelopCommands; 6] = [
        RawDevelopCommands::RateNone,
        RawDevelopCommands::Rate1,
        RawDevelopCommands::Rate2,
        RawDevelopCommands::Rate3,
        RawDevelopCommands::Rate4,
        RawDevelopCommands::Rate5,
    ];

    /// The label commands in menu order: Set Label's rows.
    pub const LABELS: [RawDevelopCommands; 5] = [
        RawDevelopCommands::LabelSelect,
        RawDevelopCommands::LabelSecond,
        RawDevelopCommands::LabelApproved,
        RawDevelopCommands::LabelReview,
        RawDevelopCommands::LabelToDo,
    ];

    /// The stars a rating command sets.
    pub(crate) fn stars(self) -> Option<u8> {
        Self::RATINGS.iter().position(|command| *command == self).and_then(|n| u8::try_from(n).ok())
    }

    /// The label a label command sets.
    pub(crate) fn label(self) -> Option<RawLabel> {
        Self::LABELS.iter().position(|command| *command == self).and_then(|n| RawLabel::ALL.get(n).copied())
    }
}
