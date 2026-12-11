//! The viewer's dock layouts: the panels of each workspace, the default arrangements, what the user may do with a
//! panel, and the saved form of a layout.
//!
//! A saved layout names a component tab by its component's registered name. Loading resolves each name through the
//! catalog and drops the tabs it does not list, so a layout saved by another build costs at most its component tabs.

use super::catalog::{Catalog, display_name};
use super::state::Workspace;
use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Group, Layout, Node, Permissions, SplitSize, Workspace as Dock};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The name of a component tab: its component's registered type name, owned by the layout that holds the tab.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, craft_ui::contract::MemoProps)]
pub struct TabName(Arc<str>);

/// Saved as the name's text.
impl Serialize for TabName {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for TabName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(TabName(String::deserialize(deserializer)?.into()))
    }
}

impl TabName {
    /// The registered type name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for TabName {
    fn from(name: &str) -> Self {
        TabName(name.into())
    }
}

impl std::ops::Deref for TabName {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

/// A panel of the viewer's dock layouts.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum PanelId {
    /// The component tree.
    Components,
    /// The target component's stories.
    Stories,
    /// The target story's facts and values.
    Properties,
    /// The decision record of the target component.
    Inspect,
    /// The role browser.
    Roles,
    /// The centre's first tab: every component of one level.
    Overview,
    /// A centre tab with every story of one component, by the component's registered type name.
    Component(TabName),
    /// The theme workspace's centre: the mock app or the Controls level.
    Preview,
    /// The selection's view.
    Inspector,
    /// The theme's contrast problems.
    Problems,
    /// The app sizes editor.
    AppSizes,
    /// The theme's name, variants, seeds, shape and icons.
    Basics,
    /// The differences between the saved theme and the draft.
    Changes,
    /// The theme's app sections: control derivation and own shape.
    /// The suite library's themes, icon packs and app-icon sets.
    Library,
    /// The pack the theme draws its icons from.
    Icons,
    /// The app-icon set the theme draws its apps' icons from.
    AppIcons,
}

impl PanelId {
    /// The tab of the component registered as `type_name`.
    pub fn component(type_name: &str) -> Self {
        PanelId::Component(type_name.into())
    }

    /// The panel's title.
    pub fn title(&self) -> String {
        match self {
            PanelId::Components => "Components".to_owned(),
            PanelId::Stories => "Stories".to_owned(),
            PanelId::Properties => "Properties".to_owned(),
            PanelId::Inspect => "Inspect".to_owned(),
            PanelId::Roles => "Roles".to_owned(),
            PanelId::Overview => "Overview".to_owned(),
            PanelId::Component(type_name) => display_name(type_name),
            PanelId::Preview => "Preview".to_owned(),
            PanelId::Inspector => "Inspector".to_owned(),
            PanelId::Problems => "Issues".to_owned(),
            PanelId::AppSizes => "App sizes".to_owned(),
            PanelId::Basics => "Basics".to_owned(),
            PanelId::Changes => "Changes".to_owned(),
            PanelId::Library => "Library".to_owned(),
            PanelId::Icons => "Icons".to_owned(),
            PanelId::AppIcons => "App icons".to_owned(),
        }
    }

    /// Whether the layout of `workspace` holds the panel. The role browser is in all three, the preview and the
    /// inspector in the two theme workspaces.
    pub fn in_workspace(&self, workspace: Workspace) -> bool {
        match self {
            PanelId::Components | PanelId::Stories | PanelId::Properties | PanelId::Inspect | PanelId::Overview | PanelId::Component(_) => {
                workspace == Workspace::Components
            }
            PanelId::Roles => true,
            PanelId::Preview | PanelId::Inspector => workspace != Workspace::Components,
            PanelId::AppSizes => workspace == Workspace::Developer,
            PanelId::Problems | PanelId::Basics | PanelId::Changes | PanelId::Library | PanelId::Icons | PanelId::AppIcons => {
                workspace == Workspace::Theme
            }
        }
    }

    /// Panels move, float and tab freely, but for the Overview: it stays where the layout puts it, and the component
    /// tabs open beside it as tabs. The preview is the centre and stays open. The theme panels close, and Window opens
    /// them again.
    pub fn permissions(&self) -> Permissions {
        match self {
            PanelId::Overview => Permissions::ALL.movable(false).floatable(false).closable(false),
            PanelId::Preview => Permissions::ALL.closable(false),
            // The Components workspace has no Window menu: its panels stay, but for its component tabs and the roles.
            _ => Permissions::ALL.closable(matches!(self, PanelId::Component(_) | PanelId::Roles) || !self.in_workspace(Workspace::Components)),
        }
    }
}

/// The share a split beside a dock records. The dock's width comes from its columns, so the split never reads it.
const BESIDE_DOCK: SplitSize = SplitSize::Ratio(0.5);

/// The component tree column's width; the side column takes the dock column token.
const TREE_WIDTH: f32 = 220.0;

/// The components workspace: the component tree at the start edge, the overview in the centre, the stories above the
/// properties, the inspector and the token browser at the end edge.
pub fn default_components() -> Dock<PanelId> {
    let tree = Column::new(vec![Group::new(vec![PanelId::Components], 0)]).with_width(TREE_WIDTH);
    let side = Column::new(vec![Group::new(vec![PanelId::Stories], 0), Group::new(vec![PanelId::Properties, PanelId::Inspect, PanelId::Roles], 0)]);
    let centre = Node::split(Axis::X, BESIDE_DOCK, Node::tabs(vec![PanelId::Overview], 0), Node::dock(DockEdge::End, vec![side]));
    let root = Node::split(Axis::X, BESIDE_DOCK, Node::dock(DockEdge::Start, vec![tree]), centre);
    Dock::new(Layout::new(Some(root), Vec::new()))
}

/// The start column's width in the theme workspaces, and the end column's.
const THEME_START_WIDTH: f32 = 280.0;
const THEME_END_WIDTH: f32 = 360.0;

/// The height of the group under the columns in the theme workspace.
const ISSUES_HEIGHT: f32 = 160.0;

/// The theme workspace: Basics, Roles, Icons and App icons as one group at the start, the preview in the centre, the
/// inspector at the end, and Issues and Changes in a short group under the preview, open on Issues. Library and the
/// panels the Window menu opens are shown when asked for.
pub fn default_theme() -> Dock<PanelId> {
    let start =
        Column::new(vec![Group::new(vec![PanelId::Basics, PanelId::Roles, PanelId::Icons, PanelId::AppIcons], 0)]).with_width(THEME_START_WIDTH);
    let end = Column::new(vec![Group::new(vec![PanelId::Inspector], 0)]).with_width(THEME_END_WIDTH);
    let centre = Node::split(
        Axis::Y,
        SplitSize::FixedSecond(ISSUES_HEIGHT),
        Node::tabs(vec![PanelId::Preview], 0),
        Node::tabs(vec![PanelId::Problems, PanelId::Changes], 0),
    );
    Dock::new(Layout::new(Some(columns_around(centre, start, end)), Vec::new()))
}

/// The developer workspace: Roles and App sizes at the start, the preview in the centre, the inspector at the end.
pub fn default_developer() -> Dock<PanelId> {
    let start = Column::new(vec![Group::new(vec![PanelId::Roles], 0), Group::new(vec![PanelId::AppSizes], 0)]).with_width(THEME_START_WIDTH);
    let end = Column::new(vec![Group::new(vec![PanelId::Inspector], 0)]).with_width(THEME_END_WIDTH);
    Dock::new(Layout::new(Some(columns_around(Node::tabs(vec![PanelId::Preview], 0), start, end)), Vec::new()))
}

/// `centre` between a start column and an end column.
fn columns_around(centre: Node<PanelId>, start: Column<PanelId>, end: Column<PanelId>) -> Node<PanelId> {
    let inner = Node::split(Axis::X, BESIDE_DOCK, centre, Node::dock(DockEdge::End, vec![end]));
    Node::split(Axis::X, BESIDE_DOCK, Node::dock(DockEdge::Start, vec![start]), inner)
}

/// The default layout of `workspace`.
pub fn default_for(workspace: Workspace) -> Dock<PanelId> {
    match workspace {
        Workspace::Components => default_components(),
        Workspace::Theme => default_theme(),
        Workspace::Developer => default_developer(),
    }
}

/// `saved` made valid for `workspace`: a layout that fails validation is replaced by the default, panels of the other
/// workspace and component tabs `catalog` does not list are dropped, and missing panels come back where the default has
/// them.
pub fn reconciled(mut saved: Dock<PanelId>, workspace: Workspace, catalog: &Catalog) -> Dock<PanelId> {
    let registered = |panel: &PanelId| {
        panel.in_workspace(workspace)
            && match panel {
                PanelId::Component(name) => catalog.component_named(name).is_some(),
                _ => true,
            }
    };
    saved.reconcile(registered, PanelId::permissions, &default_for(workspace));
    saved.forget_hidden(|panel| !registered(panel));
    saved
}

/// The saved text of `layout`.
pub fn save(layout: &Dock<PanelId>) -> String {
    serde_json::to_string(layout).unwrap_or_default()
}

/// The layout saved as `text`, made valid for `workspace` with the component tabs `catalog` lists; the default when the
/// text is empty or unreadable.
pub fn load(text: &str, workspace: Workspace, catalog: &Catalog) -> Dock<PanelId> {
    serde_json::from_str::<Dock<PanelId>>(text).ok().map_or_else(|| default_for(workspace), |saved| reconciled(saved, workspace, catalog))
}

/// The component tabs `layout` holds, in layout order.
pub fn open_tabs(layout: &Dock<PanelId>) -> Vec<TabName> {
    layout
        .layout()
        .panels()
        .into_iter()
        .filter_map(|panel| match panel {
            PanelId::Component(name) => Some(name.clone()),
            _ => None,
        })
        .collect()
}
