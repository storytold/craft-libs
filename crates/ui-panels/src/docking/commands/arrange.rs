//! The Window › Arrange commands and how they place the document windows.

use crate::runtime::commands::CommandState;
use craft_behavior::dock::{Arrangement, DocumentWindows, arrange_rects};
use craft_behavior::placement::cascade_rects;
use egui::{Rect, Vec2};
use std::hash::Hash;

/// The Window › Arrange commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui_macros::CommandSet)]
#[command(prefix = "arrange")]
#[non_exhaustive]
pub enum ArrangeCommands {
    /// Every document in its own cell of the document area, side by side, floating windows docked first.
    #[command(label = "Tile All Vertically")]
    TileAllVertically,
    /// Every document in its own cell of the document area, stacked, floating windows docked first.
    #[command(label = "Tile All Horizontally")]
    TileAllHorizontally,
    /// Two document groups, side by side.
    #[command(label = "2-up Vertical")]
    TwoUpVertical,
    /// Two document groups, stacked.
    #[command(label = "2-up Horizontal")]
    TwoUpHorizontal,
    /// Three document groups in a row.
    #[command(label = "3-up Vertical")]
    ThreeUpVertical,
    /// Three document groups in a column.
    #[command(label = "3-up Horizontal")]
    ThreeUpHorizontal,
    /// One large document group beside two stacked ones.
    #[command(label = "3-up Stacked")]
    ThreeUpStacked,
    /// Four document groups in a 2 by 2 grid.
    #[command(label = "4-up")]
    FourUp,
    /// Six document groups in a 3 by 2 grid.
    #[command(label = "6-up")]
    SixUp,
    /// Every document back into one tab group.
    #[command(label = "Consolidate All to Tabs")]
    ConsolidateAllToTabs,
    /// Floating windows stepped from the top left.
    #[command(label = "Cascade")]
    Cascade,
    /// Every document in an even grid of split panes, filled column by column, floating windows docked first; while nothing
    /// is docked and two or more floating windows each hold one document, the windows stay floating, one per cell.
    #[command(label = "Tile")]
    Tile,
    /// The active document into a floating window.
    #[command(label = "Float in Window")]
    FloatInWindow,
    /// Every document into its own floating window.
    #[command(label = "Float All in Windows")]
    FloatAllInWindows,
    /// A second view of the active document.
    #[command(label = "New Window for Document")]
    NewWindowForDocument,
    /// Set every document view to the active view's zoom.
    #[command(label = "Match Zoom")]
    MatchZoom,
    /// Scroll every document view to the active view's location.
    #[command(label = "Match Location")]
    MatchLocation,
    /// Set every document view to the active view's rotation.
    #[command(label = "Match Rotation")]
    MatchRotation,
    /// Match zoom, location and rotation together.
    #[command(label = "Match All")]
    MatchAll,
}

impl ArrangeCommands {
    /// The data entry this command runs.
    pub const fn arrangement(self) -> Arrangement {
        match self {
            ArrangeCommands::TileAllVertically => Arrangement::TileAllVertically,
            ArrangeCommands::TileAllHorizontally => Arrangement::TileAllHorizontally,
            ArrangeCommands::TwoUpVertical => Arrangement::TwoUpVertical,
            ArrangeCommands::TwoUpHorizontal => Arrangement::TwoUpHorizontal,
            ArrangeCommands::ThreeUpVertical => Arrangement::ThreeUpVertical,
            ArrangeCommands::ThreeUpHorizontal => Arrangement::ThreeUpHorizontal,
            ArrangeCommands::ThreeUpStacked => Arrangement::ThreeUpStacked,
            ArrangeCommands::FourUp => Arrangement::FourUp,
            ArrangeCommands::SixUp => Arrangement::SixUp,
            ArrangeCommands::ConsolidateAllToTabs => Arrangement::ConsolidateAllToTabs,
            ArrangeCommands::Cascade => Arrangement::Cascade,
            ArrangeCommands::Tile => Arrangement::Tile,
            ArrangeCommands::FloatInWindow => Arrangement::FloatInWindow,
            ArrangeCommands::FloatAllInWindows => Arrangement::FloatAllInWindows,
            ArrangeCommands::NewWindowForDocument => Arrangement::NewWindowForDocument,
            ArrangeCommands::MatchZoom => Arrangement::MatchZoom,
            ArrangeCommands::MatchLocation => Arrangement::MatchLocation,
            ArrangeCommands::MatchRotation => Arrangement::MatchRotation,
            ArrangeCommands::MatchAll => Arrangement::MatchAll,
        }
    }
}

/// The state of each Arrange command with `documents` open, in `groups` docked groups and `floating` floating
/// windows.
pub fn arrange_states(documents: usize, groups: usize, floating: usize) -> Vec<(ArrangeCommands, CommandState)> {
    ALL_ARRANGE
        .into_iter()
        .map(|command| (command, CommandState::new().enabled(command.arrangement().enabled(documents, groups, floating))))
        .collect()
}

const ALL_ARRANGE: [ArrangeCommands; 19] = [
    ArrangeCommands::TileAllVertically,
    ArrangeCommands::TileAllHorizontally,
    ArrangeCommands::TwoUpVertical,
    ArrangeCommands::TwoUpHorizontal,
    ArrangeCommands::ThreeUpVertical,
    ArrangeCommands::ThreeUpHorizontal,
    ArrangeCommands::ThreeUpStacked,
    ArrangeCommands::FourUp,
    ArrangeCommands::SixUp,
    ArrangeCommands::ConsolidateAllToTabs,
    ArrangeCommands::Cascade,
    ArrangeCommands::Tile,
    ArrangeCommands::FloatInWindow,
    ArrangeCommands::FloatAllInWindows,
    ArrangeCommands::NewWindowForDocument,
    ArrangeCommands::MatchZoom,
    ArrangeCommands::MatchLocation,
    ArrangeCommands::MatchRotation,
    ArrangeCommands::MatchAll,
];

/// The document area an arrangement works in.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ArrangeSpace<D> {
    /// The document area.
    pub area: Rect,
    /// The size of a new document window.
    pub size: Vec2,
    /// The cascade step (`size.window.cascade`).
    pub step: f32,
    /// The active document.
    pub active: Option<D>,
    consolidate_in_pane_order: bool,
    n_up_in_pane_order: bool,
}

impl<D> ArrangeSpace<D> {
    /// The document area `area`, new windows of `size` stepped by `step`, and the `active` document.
    pub fn new(area: Rect, size: Vec2, step: f32, active: Option<D>) -> Self {
        ArrangeSpace { area, size, step, active, consolidate_in_pane_order: false, n_up_in_pane_order: false }
    }

    /// Consolidate All to Tabs joins the active pane first, then the remaining panes. The host
    /// supplies floating groups in current back-to-front order before running the command.
    /// Grouped floating tabs or a missing active pane use ordinary consolidation.
    #[must_use]
    pub fn consolidate_in_pane_order(mut self) -> Self {
        self.consolidate_in_pane_order = true;
        self
    }

    /// Keep existing panes when changing an n-up layout and split or join only what is needed.
    /// The host supplies floating panes in back-to-front order.
    #[must_use]
    pub fn n_up_in_pane_order(mut self) -> Self {
        self.n_up_in_pane_order = true;
        self
    }
}

/// What the host does after an arrangement changed the windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Arranged {
    /// The document windows changed: the host applies `DocumentWindows::to_actions`, and lays the docked groups out
    /// for an n-up, Tile All or Tile arrangement: with `arrange_rects` while `DocumentWindows::columns` is empty, and
    /// once panes closed (`columns` not empty, as New Window for Document leaves it) with `SplitAt::window_panes`,
    /// which gives one rect per docked group in those columns. With fewer than two docked groups one pane fills the
    /// document area: a close then leaves `columns` empty, and `arrange_rects` and `SplitAt::window_panes` give `None`.
    Windows,
    /// Every document view takes the active view's zoom, location and rotation, as flagged.
    #[non_exhaustive]
    Views {
        /// Match the zoom.
        zoom: bool,
        /// Match the scroll location.
        location: bool,
        /// Match the rotation.
        rotation: bool,
    },
}

/// Runs an Arrange command on the document windows.
pub fn arrange<D: Clone + Eq + Hash>(windows: &mut DocumentWindows<D>, command: ArrangeCommands, space: &ArrangeSpace<D>) -> Arranged {
    let arrangement = command.arrangement();
    let ArrangeSpace { area, size, step, active, .. } = space;
    let next_slot = |windows: &DocumentWindows<D>| cascade_rects(*area, *size, windows.floating.len() + 1, *step).pop();
    match arrangement {
        Arrangement::Tile if tile_floating(windows, *area, active.as_ref()) => {}
        Arrangement::TileAllVertically | Arrangement::TileAllHorizontally | Arrangement::Tile => {
            windows.consolidate(active.as_ref());
            let documents = windows.docked.first().map_or(0, |group| group.documents.len());
            windows.split_into(documents);
            windows.arrangement = Some(arrangement);
        }
        Arrangement::TwoUpVertical
        | Arrangement::TwoUpHorizontal
        | Arrangement::ThreeUpVertical
        | Arrangement::ThreeUpHorizontal
        | Arrangement::ThreeUpStacked
        | Arrangement::FourUp
        | Arrangement::SixUp => {
            // From one tab strip the active document's pane keeps the rest and each other pane takes one document from
            // the end. With the host's opt-in, panes split up already keep their order and only what the layout needs
            // is joined or split; otherwise (and for the start states the opt-in does not cover) the documents are
            // joined and cut into even runs.
            if !windows.split_out_from_end(arrangement, active.as_ref())
                && !(space.n_up_in_pane_order && windows.split_into_in_pane_order(arrangement, active.as_ref()))
            {
                windows.consolidate(active.as_ref());
                windows.split_into(arrangement.group_count(0).unwrap_or(0));
            }
            windows.arrangement = Some(arrangement);
        }
        Arrangement::ConsolidateAllToTabs if space.consolidate_in_pane_order => windows.consolidate_in_pane_order(active.as_ref()),
        Arrangement::ConsolidateAllToTabs => windows.consolidate(active.as_ref()),
        Arrangement::Cascade => {
            let rects = cascade_rects(*area, *size, windows.floating.len(), *step);
            for ((_, rect), cascaded) in windows.floating.iter_mut().zip(rects) {
                *rect = cascaded;
            }
        }
        Arrangement::FloatInWindow => {
            if let (Some(document), Some(rect)) = (active, next_slot(windows)) {
                windows.float(document, rect);
            }
        }
        Arrangement::FloatAllInWindows => windows.float_all(*area, *size, *step),
        Arrangement::NewWindowForDocument => {
            if let (Some(document), Some(rect)) = (active, next_slot(windows)) {
                windows.new_window_for(document, rect);
            }
        }
        Arrangement::MatchZoom => return Arranged::Views { zoom: true, location: false, rotation: false },
        Arrangement::MatchLocation => return Arranged::Views { zoom: false, location: true, rotation: false },
        Arrangement::MatchRotation => return Arranged::Views { zoom: false, location: false, rotation: true },
        Arrangement::MatchAll => return Arranged::Views { zoom: true, location: true, rotation: true },
        _ => {}
    }
    Arranged::Windows
}

/// Tile while every document is alone in its own floating window (two or more windows): the windows stay floating and
/// each takes one of Tile's cells over the document area, in the order of `floating` except the window of the `active`
/// document, which takes the last cell (bottom right with six), and any earlier arrangement ends. `false`, changing
/// nothing, while a document is docked, a floating window holds tabs, or there are fewer than two windows: Tile then
/// docks them as before.
fn tile_floating<D: Eq>(windows: &mut DocumentWindows<D>, area: Rect, active: Option<&D>) -> bool {
    if windows.docked.iter().any(|group| !group.documents.is_empty()) || windows.floating.iter().any(|(group, _)| group.documents.len() != 1) {
        return false;
    }
    let Some(mut cells) = arrange_rects(Arrangement::Tile, area, windows.floating.len()) else { return false };
    if let Some(at) = active.and_then(|document| windows.floating.iter().position(|(group, _)| group.documents.contains(document))) {
        let last = cells.pop();
        if let Some(last) = last {
            cells.insert(at, last);
        }
    }
    for ((_, rect), cell) in windows.floating.iter_mut().zip(cells) {
        *rect = cell;
    }
    // Ends any n-up arrangement, as floating a document does: the document area shows no split.
    windows.arrangement = None;
    true
}
