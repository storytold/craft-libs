//! The theme workspace: the editing sessions of themes and the panels that explain a theme and its appearance. The
//! host holds one [`ThemeWorkspace`], opens a [`ThemeSession`] per document it shows (a built-in or library theme, or a
//! theme file, [`SessionKey`]), sends the edits of its controls to the session, and shows the panels through
//! [`ThemePanels`], which read the session and the pick and send the app layer they edit back out. [`ThemeDocuments`]
//! runs the document commands ([`ThemeCommands`]).

#![warn(missing_docs)]

mod app_icon_sheet;
mod app_icons;
pub(crate) mod basics;
mod changes;
mod chip;
pub mod code;
mod commands;
#[cfg(not(target_arch = "wasm32"))]
pub mod control;
mod document;
pub mod drafts;
pub(crate) mod editing;
mod fix_contrast;
mod icon_sheet;
mod icons;
mod info;
pub(crate) mod inspector;
pub(crate) mod layer;
mod library;
mod listing;
mod new_theme;
mod panels;
pub(crate) mod problems;
mod role_menu;
mod roles;
mod selection;
mod session;
mod shape_glyph;
mod status;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod stroke;
mod subject;
mod thumbnail;
mod uses;
#[cfg(not(target_arch = "wasm32"))]
mod window_host;
mod words;

pub use app_icons::{AppIconRefusal, AppIconsAction, AppIconsHost};
pub use basics::{Basics, BasicsOutput};
pub use changes::{Changes, ChangesOutput, CompanionRow, Since};
pub use commands::WorkspaceCommands;
#[cfg(not(target_arch = "wasm32"))]
pub use control::AgentControl;
pub use document::{
    ConflictChoice, ConflictDialog, DocumentCx, DocumentDialog, DocumentsOutput, NameAnswer, NameDialog, NewThemeDialog, Place, SavesInFlight,
    ShownDocument, THEME_EXTENSION, THEME_EXTENSIONS, ThemeCommands, ThemeDocuments,
};
pub use drafts::Drafts;
pub use editing::{ReadOnly, Refusal};
pub use icons::{IconRefusal, IconsAction, IconsHost};
pub use inspector::{Before, Editing, IconsContext, Inspector, InspectorOutput, Resolved, Step, blocked_sources, resolve, roles_of};
pub use layer::{AppLayerEditor, parse_sizes};
pub use library::{DeleteAnswer, DeleteDialog, DialogOutcome, LibraryAction, LibraryHost, LibraryLevel, LibraryState, Unsaved};
pub use listing::{Held, ListedTheme, RootTheme, Synced, ThemeLibrary, ThemeList, ThemeOrigin};
pub use new_theme::{NewTheme, ThemeCard};
pub use panels::{PanelsOutput, ThemePanel, ThemePanels};
pub use problems::{Problems, ProblemsOutput};
pub use role_menu::{RoleFacts, RoleMenu, copy as copy_role, role_rows, role_rows_with, show_menu};
pub use roles::RolesPanel;
pub use selection::{ContrastPair, IconSlot, Outlined, PickedPart, Selected, Selection, ShapeKey};
pub use session::{
    Companion, CompanionEdit, CompanionFile, CompanionSource, Compound, EditRefused, SessionEdit, SessionKey, SessionStatus, Sessions, ThemeSession,
    ThemeSource,
};
pub use status::{StatusSummary, ThemeStatus};
pub use subject::{DraftLibrary, ModeExplained, SuiteApp, ThemeSubject, ThemeWorkspace, draft_library, explained, mode_views, mode_views_of};
pub use thumbnail::{Specimen, Specimens};
pub use uses::{PlaceCounts, RoleUses, ShowUses, Use, UseGroup, UsedBy, UsesSummary, highlighted_roles, traces_for};
#[cfg(not(target_arch = "wasm32"))]
pub use window_host::{Wake, WindowCx};

/// The stories this crate registers for the integration binary.
#[cfg(feature = "screen-testing")]
pub mod testing {

    #[cfg(feature = "suite")]
    craft_ui::registry!();
}
