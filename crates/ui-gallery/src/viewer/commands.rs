//! The viewer's commands. Every action of a menu, a panel menu or the options bar is one of them, so a key, the palette
//! or a script reaches it too.

use super::appearance::{CONTRASTS, DENSITIES, TEXT_SIZES};
use super::layout::PanelId;
use super::state::{Preview, Workspace};
use craft_theme_editor::SessionKey;
use craft_ui::contract::CommandSet;
use craft_ui::runtime::commands::CommandRef;
use std::path::PathBuf;
use std::sync::Arc;

/// The viewer's app-scope commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "gallery")]
#[non_exhaustive]
pub enum GalleryCommands {
    /// Put the shown workspace's panels back at their default places; open component tabs stay.
    #[command(label = "Reset Panels", icon = "undo")]
    ResetLayout,
    /// Give every shown story fresh state.
    #[command(label = "Reset Args")]
    ResetStories,
}

/// The File menu's recent documents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "recent")]
#[non_exhaustive]
pub enum RecentCommands {
    /// Opens the recent document the parameters name ([`RecentCommands::open`]).
    #[command(label = "Open Recent")]
    Open,
    /// Empties the recent list.
    #[command(label = "Clear Menu")]
    Clear,
}

impl RecentCommands {
    /// The Open Recent item of `document`.
    pub fn open(document: &SessionKey) -> CommandRef {
        let params = match document {
            SessionKey::File(path) => serde_json::json!({ "file": path.to_string_lossy() }),
            SessionKey::Theme(id) => serde_json::json!({ "theme": id.as_str() }),
            _ => serde_json::Value::Null,
        };
        CommandRef::with_params(RecentCommands::Open.id(), params)
    }

    /// The document an Open Recent item names.
    pub fn document(command: &CommandRef) -> Option<SessionKey> {
        if let Some(path) = command.params.get("file").and_then(|file| file.as_str()) {
            return Some(SessionKey::File(Arc::from(PathBuf::from(path).as_path())));
        }
        let id = command.params.get("theme")?.as_str()?;
        craft_theme::ThemeId::parse(id).ok().map(SessionKey::Theme)
    }
}

/// The View menu: what the preview shows and the appearance it shows it in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "view")]
#[non_exhaustive]
pub enum ViewCommands {
    /// The Components scene: a curated sampler of representative controls.
    #[command(label = "Components", default = "Cmd+1")]
    SceneComponents,
    /// The States scene: the sampler's controls in every state.
    #[command(label = "States", default = "Cmd+2")]
    SceneStates,
    /// Scene A, the canvas application with docked panels.
    #[command(label = "Canvas with Docked Panels", default = "Cmd+3")]
    SceneCanvas,
    /// Scene B, full-frame panels with a timeline (FilmCraft, EffectCraft, SoundCraft): viewer, project browser, tracks, effect controls.
    #[command(label = "Full-Frame Panels with Timeline", default = "Cmd+4")]
    SceneTimeline,
    /// Scene C, the ribbon document (WordCraft, GridCraft, DeckCraft): ribbon tabs and groups, a page, a sheet, a slide strip.
    #[command(label = "Ribbon Document", default = "Cmd+5")]
    SceneRibbon,
    /// Scene D, module and browse (LightCraft): module switcher, thumbnail grid, filmstrip, adjustment panels.
    #[command(label = "Module and Browse", default = "Cmd+6")]
    SceneBrowse,
    /// Scene E, the node graph (MaterialCraft): nodes, ports, wires, a minimap, property and preview panels.
    #[command(label = "Node Graph", default = "Cmd+7")]
    SceneNodeGraph,
    /// Scene F, the reader (PdfCraft): page thumbnails, page view, find bar, comments, a form field.
    #[command(label = "Reader", default = "Cmd+8")]
    SceneReader,
    /// Scene G, the launcher and start page: app tiles, recent list, sign-in area, search.
    #[command(label = "Launcher and Start Page", default = "Cmd+9")]
    SceneLauncher,
    /// The icon sheet.
    #[command(label = "Icons")]
    SceneIcons,
    /// The app icon sheet.
    #[command(label = "App Icons")]
    SceneAppIcons,
    /// The light mode.
    #[command(label = "Light", default = "Cmd+Alt+1")]
    Light,
    /// The dark mode.
    #[command(label = "Dark", default = "Cmd+Alt+2")]
    Dark,
    /// The light and dark modes side by side.
    #[command(label = "Side by Side", default = "Cmd+Alt+3")]
    SideBySide,
    /// The saved theme in place of the document: while the key is held, or until run again from a menu or button.
    #[command(label = "Before and After", kind = "momentary", default = "\\")]
    BeforeAfter,
    /// The theme the document is based on in place of the document, as Before and After shows the saved theme.
    #[command(label = "Compare with Base", kind = "momentary", default = "Shift+\\")]
    CompareBase,
    /// Another theme beside the document, picked in a dialog.
    #[command(label = "Compare with Theme…")]
    CompareTheme,
    /// Outline the places where the selection shows, and show the Inspector's Used by.
    #[command(label = "Show Uses", kind = "toggle", default = "Cmd+Shift+H")]
    ShowUses,
    /// Pick an element of the preview: while it is on, hover outlines the element under the pointer and a click selects it.
    #[command(label = "Pick Tool", kind = "toggle", default = "I")]
    PickTool,
    /// Outline the places whose colour differs from the saved theme.
    #[command(label = "Highlight Changes", kind = "toggle", default = "Cmd+Alt+H")]
    HighlightChanges,
    /// Show the preview larger.
    #[command(label = "Zoom In", default = "Cmd+=")]
    ZoomIn,
    /// Show the preview smaller.
    #[command(label = "Zoom Out", default = "Cmd+-")]
    ZoomOut,
    /// Show the preview at the size of its room.
    #[command(label = "Fit", default = "Cmd+0")]
    ZoomFit,
    /// The contrast the `value` parameter names ([`ViewCommands::choice`]).
    #[command(label = "Contrast")]
    Contrast,
    /// The density the `value` parameter names.
    #[command(label = "Density")]
    Density,
    /// The text size the `value` parameter names.
    #[command(label = "Text Size")]
    TextSize,
    /// The theme workspace.
    #[command(label = "Theme")]
    WorkspaceTheme,
    /// The gallery of components.
    #[command(label = "Gallery")]
    WorkspaceGallery,
    /// The developer workspace: app sizes and the preview's options.
    #[command(label = "Developer")]
    WorkspaceDeveloper,
}

impl ViewCommands {
    /// The scene items, in menu order, with the preview each shows.
    pub const SCENES: [(ViewCommands, Preview); 11] = [
        (ViewCommands::SceneComponents, Preview::Components),
        (ViewCommands::SceneStates, Preview::States),
        (ViewCommands::SceneCanvas, Preview::CanvasApp),
        (ViewCommands::SceneTimeline, Preview::Timeline),
        (ViewCommands::SceneRibbon, Preview::Ribbon),
        (ViewCommands::SceneBrowse, Preview::Browse),
        (ViewCommands::SceneNodeGraph, Preview::NodeGraph),
        (ViewCommands::SceneReader, Preview::Reader),
        (ViewCommands::SceneLauncher, Preview::Launcher),
        (ViewCommands::SceneIcons, Preview::Icons),
        (ViewCommands::SceneAppIcons, Preview::AppIcons),
    ];

    /// The commands only the theme workspaces' preview runs.
    pub const PREVIEW: [ViewCommands; 10] = [
        ViewCommands::SideBySide,
        ViewCommands::BeforeAfter,
        ViewCommands::CompareBase,
        ViewCommands::CompareTheme,
        ViewCommands::ShowUses,
        ViewCommands::PickTool,
        ViewCommands::HighlightChanges,
        ViewCommands::ZoomIn,
        ViewCommands::ZoomOut,
        ViewCommands::ZoomFit,
    ];

    /// The workspace items, in menu order, with the workspace each shows.
    pub const WORKSPACES: [(ViewCommands, Workspace); 3] = [
        (ViewCommands::WorkspaceTheme, Workspace::Theme),
        (ViewCommands::WorkspaceGallery, Workspace::Components),
        (ViewCommands::WorkspaceDeveloper, Workspace::Developer),
    ];

    /// The item of `command` (Contrast, Density or Text Size) that chooses the value saved as `name`.
    pub fn choice(command: ViewCommands, name: &str) -> CommandRef {
        CommandRef::with_params(command.id(), serde_json::json!({ "value": name }))
    }

    /// The saved names of the values `command` chooses between, with their labels.
    pub fn choices(command: ViewCommands) -> Vec<(&'static str, &'static str)> {
        match command {
            ViewCommands::Contrast => CONTRASTS.0.iter().filter(|choice| choice.name != "system").map(|choice| (choice.name, choice.label)).collect(),
            ViewCommands::Density => DENSITIES.0.iter().map(|choice| (choice.name, choice.label)).collect(),
            ViewCommands::TextSize => TEXT_SIZES.0.iter().map(|choice| (choice.name, choice.label)).collect(),
            _ => Vec::new(),
        }
    }
}

/// The Window menu's panel items: each shows its panel, or closes it while it is the front tab. Alt+Shift keeps the
/// first five clear of the View menu's Mode shortcuts (Cmd+Alt+1 and 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "panel")]
#[non_exhaustive]
pub enum PanelCommands {
    /// The seeds and shape.
    #[command(label = "Basics", default = "Cmd+Alt+Shift+1")]
    Basics,
    /// Every colour role.
    #[command(label = "Roles", default = "Cmd+Alt+Shift+2")]
    Roles,
    /// The selection's view.
    #[command(label = "Inspector", default = "Cmd+Alt+Shift+3")]
    Inspector,
    /// The preview.
    #[command(label = "Preview", default = "Cmd+Alt+Shift+4")]
    Preview,
    /// The contrast issues.
    #[command(label = "Issues", default = "Cmd+Alt+Shift+5")]
    Issues,
    /// The changes against saved.
    #[command(label = "Changes")]
    Changes,
    /// The icon pack.
    #[command(label = "Icons")]
    Icons,
    /// The app-icon set.
    #[command(label = "App Icons")]
    AppIcons,
    /// The suite library.
    #[command(label = "Library")]
    Library,
    /// Shows the Issues panel, which the Theme menu's Check Contrast opens and never closes. Not a Window item.
    #[command(label = "Check Contrast", default = "Cmd+Shift+K")]
    CheckContrast,
}

impl PanelCommands {
    /// The panel items, in menu order, with the panel each shows.
    pub const PANELS: [(PanelCommands, PanelId); 9] = [
        (PanelCommands::Basics, PanelId::Basics),
        (PanelCommands::Roles, PanelId::Roles),
        (PanelCommands::Inspector, PanelId::Inspector),
        (PanelCommands::Preview, PanelId::Preview),
        (PanelCommands::Issues, PanelId::Problems),
        (PanelCommands::Changes, PanelId::Changes),
        (PanelCommands::Icons, PanelId::Icons),
        (PanelCommands::AppIcons, PanelId::AppIcons),
        (PanelCommands::Library, PanelId::Library),
    ];
}
