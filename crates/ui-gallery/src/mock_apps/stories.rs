//! The mock apps as stories: one pattern, `MockApp`, with a story per shell type, each filling a card.

use craft_ui::contract::ShowContainer as _;
use craft_ui::layout_components::Stack;
use craft_ui::testing::{StoryData, StoryOutput, room_height, stage_fitting, story};
use egui::Ui;

/// The shell type a mock app shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Shell {
    /// Full-frame panels with a timeline (FilmCraft, EffectCraft, SoundCraft).
    #[cfg(feature = "timeline")]
    Timeline,
    /// The ribbon document (WordCraft, GridCraft, DeckCraft).
    #[cfg(feature = "menu")]
    Ribbon,
    /// Module and browse (LightCraft).
    Browse,
    /// The node graph (MaterialCraft).
    NodeGraph,
    /// The reader (PdfCraft).
    Reader,
}

/// A mock app window of one shell type, composed from library components only, filling the room it is shown in.
#[derive(craft_ui::contract::Pattern)]
pub struct MockApp {
    shell: Shell,
}

impl MockApp {
    /// The mock app of `shell`.
    pub fn new(shell: Shell) -> Self {
        MockApp { shell }
    }

    /// Shows the window at `rect`, taking that rect's room in the flow of `ui`.
    pub fn show_at(self, ui: &mut Ui, rect: egui::Rect) {
        let shell = self.shell;
        Stack::new().fill().show_at(ui, rect, |ui, _| match shell {
            #[cfg(feature = "timeline")]
            Shell::Timeline => super::timeline::show(ui),
            #[cfg(feature = "menu")]
            Shell::Ribbon => super::ribbon::show(ui),
            Shell::Browse => super::browse::show(ui),
            Shell::NodeGraph => super::node_graph::show(ui),
            Shell::Reader => super::reader::show(ui),
        });
    }
}

/// `shell`'s window on a stage as tall as the card's room.
fn shown(ui: &mut Ui, shell: Shell) -> StoryOutput {
    let height = room_height(ui);
    let room = stage_fitting(ui, |_| height);
    MockApp::new(shell).show_at(ui, room);
    StoryOutput::default()
}

/// Effect controls with keyframes, program viewer, project browser, the timeline and the audio meters.
#[cfg(feature = "timeline")]
#[story(MockApp, covers = [])]
fn timeline(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, Shell::Timeline)
}

/// The shared ribbon over a page, a sheet and a deck, each in its own tab.
#[cfg(feature = "menu")]
#[story(MockApp, covers = [])]
fn ribbon(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, Shell::Ribbon)
}

/// Module switcher, folders, thumbnail grid, filmstrip and adjustment panels.
#[story(MockApp, covers = [])]
fn browse(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, Shell::Browse)
}

/// Nodes, ports and wires with a minimap, property and preview panels.
#[story(MockApp, covers = [])]
fn node_graph(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, Shell::NodeGraph)
}

/// Page thumbnails, the page view with its find bar, comments and a form field.
#[story(MockApp, covers = [])]
fn reader(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, Shell::Reader)
}
