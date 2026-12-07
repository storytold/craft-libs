//! The dock: what the dock asks of the viewer for each panel of the shown workspace.

use super::inspect::{self, Inspect};
use super::overview::{self, Centre};
use super::panels;
use super::scenes;
use super::variants::{VariantsEvent, VariantsIn};
use crate::viewer::{Browser, GalleryCommands, PanelId, Preview, PreviewState, Row};
use craft_behavior::dock::Permissions;
use craft_theme::{AppId, ColorToken, ThemeId};
use craft_theme_editor::{PickedPart, SessionKey, Specimens, ThemeCommands, ThemeList, ThemePanels, WorkspaceCommands};
use craft_ui::contract::{BodyCx, Outbox, ShowContainer as _, SizeLimits, ThemeScope, Tracked};
use craft_ui::display::InspectLayers;
use craft_ui::docking::{DockHeights, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::layout_components::Stack;
use craft_ui::menu::PanelRow;
use craft_ui::shell::ScreenMode;
use craft_ui::tabs::{DocumentTab, DocumentTabsEvent};
use craft_window::policy::WindowKind;
use egui::Ui;

/// The viewer's panels as the dock's contents. The panels' requests that change the viewer beyond the browser's state
/// collect in `opened` and `variants_out` for the shell to apply after the dock.
#[non_exhaustive]
pub struct GalleryDock<'a> {
    /// What the panels browse.
    pub browser: &'a mut Browser,
    /// Where the inspector is on.
    pub inspect: Inspect,
    /// The drawings the inspector shows; the Inspect panel edits them.
    pub layers: &'a mut Tracked<InspectLayers>,
    /// The centre tab an open Variants view is in, and the view.
    pub variants: Option<(PanelId, VariantsIn)>,
    /// The theme workspace's panels.
    pub theme: ThemePanels<'a>,
    /// The themes the Variants view offers.
    pub themes: &'a Tracked<ThemeList>,
    /// The open draft's scope: what the components centre resolves its tokens from, while the root holds the saved
    /// theme.
    pub scope: Option<ThemeScope>,
    /// What the theme workspace's preview shows.
    pub preview: &'a mut Preview,
    /// The preview's look and comparisons.
    pub preview_state: &'a mut PreviewState,
    /// The themes the preview shows: the document's row, then the compared theme's.
    pub rows: (Row, Option<Row>),
    /// What Show Uses asked the preview to outline.
    pub outlined: Option<craft_theme_editor::Outlined>,
    /// The legend's × or Escape asked to clear the outlines in this pass.
    pub outlines_cleared: bool,
    /// What Show Uses outlines, which the context bar's legend names while it outlines something.
    pub legend: Option<super::context_bar::Legend>,
    /// The preview's regions trace their components' styles (see `scenes::traces`).
    pub traced: bool,
    /// The part the editor has selected, which the preview outlines.
    pub picked: Option<PickedPart>,
    /// The part the preview's pick tool picked in this pass.
    pub pick_out: Option<PickedPart>,
    /// The role a row of the picked part's menu chose in this pass, and whether it also turns Show Uses on.
    pub role_out: Option<(ColorToken, bool)>,
    /// The roles whose colour changed, whose places Highlight Changes outlines.
    pub changed: Vec<ColorToken>,
    /// The foreground of the pair an Issues row showed, whose places get a target mark.
    pub issue: Option<ColorToken>,
    /// The app scope the context bar shows; the shell takes a change after the dock.
    pub scope_app: Option<AppId>,
    /// The apps the scope offers.
    pub apps: Vec<AppId>,
    /// The suite's apps: their names and icons.
    pub suite: Vec<craft_theme_editor::SuiteApp>,
    /// How many roles the chosen app's section sets itself.
    pub app_roles: Option<usize>,
    /// The thumbnails the Compare with Theme picker shows.
    pub specimens: &'a mut Specimens,
    /// The document's theme id, which the picker leaves out.
    pub document: Option<ThemeId>,
    /// The open documents, as the Preview's tabs show them.
    pub documents: Vec<DocumentTab<SessionKey>>,
    /// The document the Preview shows.
    pub shown_document: SessionKey,
    /// What the Preview's tabs did in this pass, for the shell to apply after the dock ([`super::document_tabs`]).
    pub document_out: Vec<DocumentTabsEvent<SessionKey>>,
    /// The mock application scene A shows.
    pub app: &'a mut crate::mock::MockState,
    /// The screen mode the scene previews show.
    pub scene_mode: &'a mut ScreenMode,
    /// The components whose tab a panel asked to open in this pass.
    pub opened: Vec<&'static str>,
    /// What the Variants view asked for in this pass.
    pub variants_out: Vec<VariantsEvent>,
}

impl GalleryDock<'_> {
    /// The centre tab `tab`'s view of the browser, with the rest of the browser's values the Overview reads.
    pub(super) fn centre_body(&mut self, ui: &mut Ui, tab: &PanelId) {
        let Browser { catalog, filter, selection, story_of, cells, generation, level, followed, .. } = &mut *self.browser;
        let centre = Centre {
            catalog,
            selection,
            story_of,
            cells,
            generation: *generation,
            themes: self.themes,
            inspected: self.inspect.of(tab, **self.layers),
            variants: self.variants.as_ref().filter(|(owner, _)| owner == tab).map(|(_, view)| view.clone()),
            opened: Outbox::new(&mut self.opened),
            variants_out: Outbox::new(&mut self.variants_out),
        };
        match tab {
            PanelId::Overview => overview::overview(ui, centre, &*filter, level, followed),
            _ => overview::component_tab(ui, centre, tab),
        }
    }
}

/// Runs `add` in a container that resolves its tokens under `scope` when there is one. It sits at the dock body,
/// outside every memoized view, so the views under it key on the scope's theme. The container may run its body more
/// than once in a pass (a measuring run before the real one), and each run shows `add`.
fn in_scope(ui: &mut Ui, scope: Option<ThemeScope>, mut add: impl FnMut(&mut Ui)) {
    match scope {
        Some(scope) => {
            Stack::new().fill().theme(scope).show(ui, |ui, _| add(ui));
        }
        None => add(ui),
    }
}

/// The gallery's panel specs: each panel's follow from its id.
#[derive(Clone, Copy, Debug, Default, PartialEq, craft_ui::contract::PlainData)]
pub struct GallerySpecs;

impl PanelSpecs<PanelId> for GallerySpecs {
    fn spec(&self, panel: &PanelId) -> PanelSpec {
        let spec = PanelSpec::new(panel.title()).limits(SizeLimits::default());
        match panel {
            PanelId::Stories => spec.heights(DockHeights::new(80.0).compact(60.0)),
            PanelId::Properties | PanelId::Inspect | PanelId::Roles => spec.heights(DockHeights::new(240.0).compact(120.0).fill(300.0)),
            PanelId::Basics
            | PanelId::Icons
            | PanelId::AppIcons
            | PanelId::Problems
            | PanelId::Inspector
            | PanelId::AppSizes
            | PanelId::Changes
            | PanelId::Library => spec.heights(DockHeights::new(210.0)),
            // The centre's pages are documents: the dock shows them edge to edge.
            PanelId::Overview | PanelId::Component(_) | PanelId::Preview => spec.window_kind(WindowKind::Document),
            _ => spec,
        }
    }

    fn permissions(&self, panel: &PanelId) -> Permissions {
        panel.permissions()
    }
}

impl DockPanels<PanelId> for GalleryDock<'_> {
    fn body(&mut self, panel: &PanelId, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let scope = self.scope.clone();
        match panel {
            PanelId::Preview => scenes::show(self, ui),
            PanelId::Components => panels::components(ui, self.browser, &mut self.opened),
            PanelId::Stories => panels::stories(ui, self.browser),
            PanelId::Properties => panels::properties(ui, self.browser),
            PanelId::Inspect => inspect::panel(ui, self.browser, &self.inspect, self.layers),
            PanelId::Overview | PanelId::Component(_) => in_scope(ui, scope, |ui| self.centre_body(ui, panel)),
            _ => {
                if let Some(panel) = panels::theme_panel(panel) {
                    self.theme.show(ui, panel);
                }
            }
        }
    }

    /// Reset args and Reset layout in the menu of the group that holds the target story's panels.
    fn panel_rows(&mut self, panel: &PanelId) -> Vec<PanelRow> {
        match panel {
            PanelId::Properties | PanelId::Inspect | PanelId::Roles => {
                vec![PanelRow::Command(GalleryCommands::ResetStories.into()), PanelRow::Command(GalleryCommands::ResetLayout.into())]
            }
            PanelId::Library => vec![
                PanelRow::Command(ThemeCommands::New.into()),
                PanelRow::Command(ThemeCommands::Open.into()),
                PanelRow::Command(WorkspaceCommands::DeleteFromLibrary.into()),
                PanelRow::Command(WorkspaceCommands::UseInAllApps.into()),
            ],
            PanelId::Icons => vec![PanelRow::Command(ThemeCommands::StrokeWidth.into())],
            PanelId::Problems => {
                vec![PanelRow::Command(WorkspaceCommands::FixContrast.into()), PanelRow::Command(WorkspaceCommands::CopyReport.into())]
            }
            PanelId::Changes => vec![
                PanelRow::Command(WorkspaceCommands::ChangesSinceSaved.into()),
                PanelRow::Command(WorkspaceCommands::ChangesSinceBase.into()),
                PanelRow::Command(WorkspaceCommands::RevertAll.into()),
            ],
            _ => Vec::new(),
        }
    }
}
