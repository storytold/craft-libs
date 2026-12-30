//! Window › Arrange: the document arrangements over the floating document windows and
//! the document tab groups, and the rects they produce.

use emath::{Rect, vec2};

/// One Window › Arrange entry. The n-up entries split the document area into that many
/// cells and put one document group in each, and Tile All and Tile one cell per document; the
/// rest act on windows and views. Saved under the command names (`"twoUpVertical"`, `"tile"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum Arrangement {
    /// One cell per document across the document area, side by side, floating windows docked
    /// first.
    TileAllVertically,
    /// One cell per document across the document area, stacked, floating windows docked first.
    TileAllHorizontally,
    /// Two cells, side by side.
    TwoUpVertical,
    /// Two cells, stacked.
    TwoUpHorizontal,
    /// Three cells in a row.
    ThreeUpVertical,
    /// Three cells in a column.
    ThreeUpHorizontal,
    /// Three cells: one large cell beside two stacked cells.
    ThreeUpStacked,
    /// Four cells in a 2 by 2 grid.
    FourUp,
    /// Six cells in a 3 by 2 grid.
    SixUp,
    /// Every document back into one tab group.
    ConsolidateAllToTabs,
    /// Floating windows stepped from the top left ([`cascade_rects`](crate::placement::cascade_rects)).
    Cascade,
    /// Every document in an even grid of cells filled column by column, floating windows docked
    /// first; while nothing is docked and two or more floating windows each hold one document,
    /// the windows stay floating, one per cell.
    Tile,
    /// The active document into a floating window.
    FloatInWindow,
    /// Every document into its own floating window.
    FloatAllInWindows,
    /// A second view of the active document.
    NewWindowForDocument,
    /// Sets every document view to the active view's zoom.
    MatchZoom,
    /// Scrolls every document view to the active view's location.
    MatchLocation,
    /// Sets every document view to the active view's rotation.
    MatchRotation,
    /// Matches zoom, location and rotation together.
    MatchAll,
}

impl Arrangement {
    /// How many document groups an n-up or tile arrangement wants, `None` for the window and
    /// view entries.
    pub fn group_count(self, documents: usize) -> Option<usize> {
        match self {
            Self::TileAllVertically | Self::TileAllHorizontally | Self::Tile => Some(documents),
            Self::TwoUpVertical | Self::TwoUpHorizontal => Some(2),
            Self::ThreeUpVertical | Self::ThreeUpHorizontal | Self::ThreeUpStacked => Some(3),
            Self::FourUp => Some(4),
            Self::SixUp => Some(6),
            _ => None,
        }
    }

    /// Whether the entry is enabled with `documents` documents open, `groups` docked document groups and
    /// `floating` floating document windows, with one document window per document. A host that can show a
    /// document in more than one window (New Window for Document) passes its window count to
    /// [`enabled_with_windows`](Self::enabled_with_windows) instead.
    pub fn enabled(self, documents: usize, groups: usize, floating: usize) -> bool {
        self.enabled_with_windows(documents, documents, groups, floating)
    }

    /// Whether the entry is enabled with `documents` documents open in `windows` document windows (every tab of a
    /// docked group and of a floating window, so a second window of a document counts again), `groups` docked
    /// document groups and `floating` floating document windows: 2-up needs two documents and 3-up three, 4-up needs
    /// four document windows and 6-up six, Consolidate All to Tabs and the Match entries work from one
    /// document, Cascade needs a floating document window, Float in Window a docked one. No entry greys because of
    /// how the documents are split up, so `groups` decides nothing: Consolidate All to Tabs is also enabled with a
    /// single tab group.
    pub fn enabled_with_windows(self, documents: usize, windows: usize, _groups: usize, floating: usize) -> bool {
        match self {
            Self::ConsolidateAllToTabs => documents > 0,
            Self::FloatInWindow => documents > floating,
            Self::NewWindowForDocument => documents > 0,
            Self::TileAllVertically | Self::TileAllHorizontally | Self::Tile | Self::FloatAllInWindows => documents > 0,
            // Cascade steps floating windows only: greyed while every document is tabbed or tiled.
            Self::Cascade => floating > 0,
            Self::TwoUpVertical | Self::TwoUpHorizontal => documents >= 2,
            Self::ThreeUpVertical | Self::ThreeUpHorizontal | Self::ThreeUpStacked => documents >= 3,
            // Measured by document windows, not documents: greyed with three, 4-up enabled from four and
            // 6-up from six; three documents plus a second window of one of them enable 4-up only.
            Self::FourUp => windows >= 4,
            Self::SixUp => windows >= 6,
            // Match Rotation is enabled from one document too, where it changes nothing.
            Self::MatchRotation | Self::MatchZoom | Self::MatchLocation | Self::MatchAll => documents > 0,
        }
    }
}

pub(super) fn tile_columns(panes: usize) -> usize {
    (panes.max(1) as f32).sqrt().ceil() as usize
}

/// The first `n` cells of [`arrange_rects`] in the columns they stand in, left to right and each from the top: no
/// more cells than the arrangement has (2, 3, 4 or 6), so groups past them stand in no column. `None` for an
/// arrangement without cells.
pub(super) fn arrange_columns(arrangement: Arrangement, n: usize) -> Option<Vec<Vec<usize>>> {
    let n = arrangement.group_count(n).map_or(n, |cells| cells.min(n));
    let grid = |columns: usize| (0..columns.min(n)).map(|column| (column..n).step_by(columns).collect()).collect();
    Some(match arrangement {
        Arrangement::TileAllVertically | Arrangement::TwoUpVertical | Arrangement::ThreeUpVertical => (0..n).map(|cell| vec![cell]).collect(),
        Arrangement::TileAllHorizontally | Arrangement::TwoUpHorizontal | Arrangement::ThreeUpHorizontal => vec![(0..n).collect()],
        Arrangement::ThreeUpStacked => [0..n.min(1), n.min(1)..n].into_iter().filter(|cells| !cells.is_empty()).map(Iterator::collect).collect(),
        Arrangement::FourUp => grid(2),
        Arrangement::SixUp => grid(3),
        Arrangement::Tile => {
            let cells: Vec<usize> = (0..n).collect();
            cells.chunks(n.div_ceil(tile_columns(n)).max(1)).map(<[usize]>::to_vec).collect()
        }
        _ => return None,
    })
}

/// The cells of an n-up, Tile All or Tile arrangement inside `area`, in reading order except
/// Tile's. `Tile All Vertically` gives `n` columns, `Horizontally` `n` rows, 3-up Stacked one
/// left cell and two stacked on the right, 4-up and 6-up grids of 2×2 and 3×2. Tile gives a
/// grid of about √n columns filled column by column, as Photoshop's does: with six documents,
/// cells 0 and 1 make the first column, 2 and 3 the second, 4 and 5 the third.
pub fn arrange_rects(arrangement: Arrangement, area: Rect, n: usize) -> Option<Vec<Rect>> {
    if n < 2 {
        return None;
    }
    let grid = |cols: usize, rows: usize, count: usize| -> Vec<Rect> {
        let (w, h) = (area.width() / cols as f32, area.height() / rows as f32);
        (0..count.min(cols * rows)).map(|i| Rect::from_min_size(area.min + vec2((i % cols) as f32 * w, (i / cols) as f32 * h), vec2(w, h))).collect()
    };
    Some(match arrangement {
        Arrangement::TileAllVertically => grid(n, 1, n),
        Arrangement::TileAllHorizontally => grid(1, n, n),
        Arrangement::TwoUpVertical => grid(2, 1, 2),
        Arrangement::TwoUpHorizontal => grid(1, 2, 2),
        Arrangement::ThreeUpVertical => grid(3, 1, 3),
        Arrangement::ThreeUpHorizontal => grid(1, 3, 3),
        Arrangement::ThreeUpStacked => {
            let (w, h) = (area.width() / 2.0, area.height() / 2.0);
            let right = area.min + vec2(w, 0.0);
            vec![
                Rect::from_min_size(area.min, vec2(w, area.height())),
                Rect::from_min_size(right, vec2(w, h)),
                Rect::from_min_size(right + vec2(0.0, h), vec2(w, h)),
            ]
        }
        Arrangement::FourUp => grid(2, 2, 4),
        Arrangement::SixUp => grid(3, 2, 6),
        Arrangement::Tile => {
            let cols = tile_columns(n);
            let rows = n.div_ceil(cols);
            let (w, h) = (area.width() / cols as f32, area.height() / rows as f32);
            (0..n).map(|i| Rect::from_min_size(area.min + vec2((i / rows) as f32 * w, (i % rows) as f32 * h), vec2(w, h))).collect()
        }
        _ => return None,
    })
}
