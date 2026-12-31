//! The viewer's state: the root values the stories are shown under, the component tree, the story each component
//! shows and the dock layout.

use super::appearance::VariantAxis;
use super::catalog::Catalog;
use super::commands::GalleryCommands;
use super::layout::{self, PanelId};
use super::picks::Cells;
use super::settings::GallerySettings;
use super::tree::{self, TreeKey};
use crate::chrome::GallerySpecs;
use craft_behavior::Selection;
use craft_behavior::dock::Workspace as Dock;
use craft_ui::contract::{Level, Tracked};
use craft_ui::display::InspectLayers;
use craft_ui::list::OpenSet;
use craft_ui::runtime::env::RootEnv;
use std::collections::HashMap;
use std::sync::Arc;

/// What the panels browse: the catalog, the tree's state and the shown cells. The values a panel reads or edits are
/// `Tracked`, so a panel's memoized view keys on their revisions.
#[non_exhaustive]
pub struct Browser {
    /// What is listed.
    pub catalog: Catalog,
    /// The text that narrows the tree.
    pub filter: Tracked<String>,
    /// The selected row of the tree.
    pub selection: Tracked<Selection<TreeKey>>,
    /// The open level groups.
    pub open: Tracked<OpenSet<TreeKey>>,
    /// The story each component's card shows, by the component's registered name and the story's name. A component
    /// without an entry shows its first story.
    pub story_of: Tracked<HashMap<&'static str, &'static str>>,
    /// The level the Overview shows, as its slug; empty until one is chosen.
    pub level: Tracked<String>,
    /// Counts the resets of the stories; a card's id scope names it, so a reset mounts the card anew.
    pub generation: u32,
    /// The shown stories' values.
    pub cells: Cells,
    /// The selection the Overview's cards last followed: its level shown and its card brought into view; the outer `None`
    /// before they first ran.
    pub followed: Tracked<Option<Option<&'static str>>>,
    /// The selected component the tree last opened the level of; the outer `None` before the first pass. Applying settings
    /// sets it to the restored selection, so a level closed before a restart stays closed.
    pub tree_seen: Tracked<Option<Option<&'static str>>>,
}

/// The viewer: the options bar's values and the browser.
#[non_exhaustive]
pub struct Viewer {
    /// The root values the window and every story run under, with the chosen theme.
    pub env: RootEnv,
    /// The Variants view of the target story, over the front centre tab, while one is open.
    pub variants: Option<VariantAxis>,
    /// The centre tab the Variants view is open in.
    pub variants_tab: Option<PanelId>,
    /// Whether the More popover of the options bar is open.
    pub more_open: bool,
    /// What the panels browse.
    pub browser: Browser,
    /// The dock layout.
    pub dock: Arc<Dock<PanelId>>,
    /// The panel specs the dock shows.
    pub specs: Tracked<GallerySpecs>,
    /// The drawings the inspector shows over the selected card's stories.
    pub inspect_layers: Tracked<InspectLayers>,
}

impl Viewer {
    /// The viewer of `catalog`, in the state `settings` saved.
    pub fn new(catalog: Catalog, settings: &GallerySettings) -> Self {
        let browser = Browser {
            catalog,
            filter: Tracked::default(),
            selection: Tracked::default(),
            open: Tracked::new(OpenSet::new()),
            story_of: Tracked::default(),
            level: Tracked::default(),
            generation: 0,
            cells: Cells::default(),
            followed: Tracked::default(),
            tree_seen: Tracked::default(),
        };
        let mut viewer = Viewer {
            env: RootEnv::default(),
            variants: None,
            variants_tab: None,
            more_open: false,
            browser,
            dock: Arc::new(layout::default_layout()),
            specs: Tracked::new(GallerySpecs),
            inspect_layers: Tracked::new(InspectLayers::default()),
        };
        viewer.restore(settings);
        viewer
    }

    /// Takes the state `settings` saved, keeping the catalog and the cells.
    pub fn restore(&mut self, settings: &GallerySettings) {
        settings.restore_env(&mut self.env);
        let browser = &mut self.browser;
        browser.filter.edit(|filter| filter.clone_from(&settings.filter));
        let mut open = OpenSet::new();
        for level in settings.open_levels.iter().filter_map(|saved| tree::level_named(saved)) {
            open.set(&TreeKey::Level(level), true);
        }
        *browser.open = open;
        *browser.selection = browser
            .catalog
            .component(&settings.selected)
            .map_or_else(Selection::default, |component| Selection::single(TreeKey::Component(component.type_name)));
        *browser.tree_seen = Some(browser.selected_type());
        browser.level.edit(|level| level.clone_from(&settings.level));
        *browser.story_of = settings.story_of(&browser.catalog);
        Arc::make_mut(&mut self.dock).replace(layout::load(&settings.dock, &browser.catalog));
    }

    /// The registered name of the selected component.
    pub fn selected_type(&self) -> Option<&'static str> {
        self.browser.selected_type()
    }

    /// The slugs of the levels of the tree that are open, in level order.
    pub fn open_levels(&self) -> Vec<String> {
        let browser = &self.browser;
        Level::ALL.into_iter().filter(|level| browser.open.is_open(&TreeKey::Level(*level))).map(tree::slug).collect()
    }

    /// Opens the tab of the component registered as `type_name` beside the Overview and shows it.
    pub fn open_component(&mut self, type_name: &str) {
        let _ = Arc::make_mut(&mut self.dock)
            .set_visible(PanelId::component(type_name), true, Some(PanelId::Overview), false, |panel| panel.permissions());
    }

    /// Puts the panels back at their default places. The open component tabs are documents and stay.
    pub fn reset_layout(&mut self) {
        let tabs = layout::open_tabs(&self.dock);
        Arc::make_mut(&mut self.dock).replace(layout::default_layout());
        for tab in tabs {
            self.open_component(&tab);
        }
        let _ = Arc::make_mut(&mut self.dock).set_visible(PanelId::Overview, true, None, false, |panel| panel.permissions());
    }

    /// Runs `command`.
    pub fn run(&mut self, command: GalleryCommands) {
        match command {
            GalleryCommands::ResetLayout => self.reset_layout(),
            GalleryCommands::ResetStories => self.browser.reset_stories(),
        }
    }
}

impl Browser {
    /// The registered name of the selected component.
    pub fn selected_type(&self) -> Option<&'static str> {
        self.selection.items.iter().rev().find_map(|key| match key {
            TreeKey::Component(type_name) => Some(*type_name),
            _ => None,
        })
    }

    /// The index in the catalog of the story the selected component shows: the one picked for it, else its first.
    pub fn target_story(&self) -> Option<usize> {
        let type_name = self.selected_type()?;
        self.catalog.pick(type_name, self.story_of.get(type_name).copied())
    }

    /// The indices of the stories of the selected component, in listing order.
    pub fn selected_stories(&self) -> &[usize] {
        self.selected_type().map_or(&[], |type_name| self.catalog.stories_of(type_name))
    }

    /// Gives every shown cell fresh state.
    pub fn reset_stories(&mut self) {
        self.generation += 1;
        self.cells.clear();
    }
}
