//! The hidden-panel prune of a dock area: what the host hides, the shell's panel visibility and Maximize Frame
//! decide which panels the area shows. The area derives the pruned layout under a [`PruneKey`] and keeps it while the
//! key holds.

use super::area::ModelKey;
use crate::contract::Tracked;
use crate::docking::frame::{FrameView, maximize};
use crate::docking::{HidePanels, PanelKey};
use crate::runtime::env::{PaneEdge, RevealEdge, ShellCx};
use craft_behavior::dock::{DockEdge, Layout, Node, PanelPlace, node_at};
use egui::Vec2;
use std::collections::BTreeSet;
use std::hash::Hash;

/// What the pruned layout is a function of: the workspace, the specs and the lock (the protected panels), what the
/// host hides, which docks the shell shows, whether floating windows show, the maximized panel and where the view
/// shows the floating windows.
#[derive(crate::contract::MemoProps)]
pub(super) struct PruneKey<'h> {
    model: ModelKey,
    hide: HidePanels<'h>,
    shows: Option<Shows>,
    /// Floating windows show: the shell shows them, or it hides the panels and the view keeps what the host names.
    pub(super) floating: bool,
    maximized: Option<PanelKey>,
    /// What the view adds to the layout's float rects to show them in the area's layer space (`FloatOrigin`).
    pub(super) origin: Vec2,
}

impl<'h> PruneKey<'h> {
    /// The key of the prune of the workspace `model` with the host's `hide` under `shell`, edge reveals read when
    /// `overlays`, its floating windows shown `origin` from where the layout keeps them.
    pub(super) fn new(
        model: ModelKey,
        hide: HidePanels<'h>,
        shell: Option<&ShellCx>,
        maximized: Option<PanelKey>,
        overlays: bool,
        origin: Vec2,
    ) -> Self {
        let floating = shell.is_none_or(|shell| shell.panels_hidden() || shell.floating_visible());
        PruneKey { model, hide, shows: shell.map(|shell| Shows::of(shell, overlays)), floating, maximized, origin }
    }
}

/// Which docks the shell shows, as the prune reads it.
#[derive(Clone, Copy, crate::contract::MemoProps)]
struct Shows {
    /// The shell hides the panels and keeps the tools (Shift+Tab).
    panels_hidden: bool,
    /// The dock at the start edge shows.
    start: bool,
    /// The dock at the end edge shows.
    end: bool,
    /// The panels outside the start and end docks show.
    other: bool,
    reveal: [bool; 2],
}

impl Shows {
    fn of(shell: &ShellCx, overlays: bool) -> Self {
        Shows {
            panels_hidden: shell.panels_hidden(),
            start: shell.dock_visible(PaneEdge::Start),
            end: shell.dock_visible(PaneEdge::End),
            other: shell.dock_visible(PaneEdge::Top),
            reveal: reveal_edges(Some(shell), overlays),
        }
    }

    /// The panels hidden in the dock at `side` (`None`: panels outside every dock). A dock that shows keeps the host's
    /// `hide`, except that while the shell hides only the panels (Shift+Tab) a dock shows only because its edge
    /// reveals it, and then shows every panel; a hidden one keeps the host's `Except` while the shell hides only the
    /// panels, and nothing under Tab.
    fn resolved(self, hide: HidePanels<'_>, side: Option<DockEdge>) -> HidePanels<'_> {
        let (shows, reveal) = match side {
            Some(DockEdge::Start) => (self.start, self.reveal[0]),
            Some(DockEdge::End) => (self.end, self.reveal[1]),
            _ => (self.other, false),
        };
        match hide {
            HidePanels::Except(_) if (shows || reveal) && self.panels_hidden => HidePanels::None,
            _ if shows => hide,
            HidePanels::Except(_) if self.panels_hidden => hide,
            _ => HidePanels::All,
        }
    }
}

pub(super) fn reveal_edges(shell: Option<&ShellCx>, overlays: bool) -> [bool; 2] {
    [RevealEdge::Start, RevealEdge::End].map(|edge| overlays && shell.is_some_and(|shell| shell.edge_revealed(edge)))
}

/// `layout` with the host's `hide`, the shell's panel visibility and the frame of `maximized` applied. Protected
/// panels always stay, so a canvas shows while the dock is hidden. The shell decides per dock (see
/// [`Shows::resolved`]): while it hides the panels and keeps the tools (Shift+Tab), the panels the host's
/// `HidePanels::Except` names stay, docked or floating, and every other panel of a hidden dock hides; while it hides the
/// dock (Tab, body-only mode), every panel of a hidden dock hides. Size edits made on the view go back through
/// `FrameView::write_back`.
pub(super) fn shown<'a, P: Clone + Eq + Hash>(
    layout: &'a Layout<P>,
    maximized: Option<&P>,
    key: &PruneKey<'_>,
    protected: &dyn Fn(&P) -> bool,
) -> FrameView<'a, P> {
    maximize(layout, maximized, Prune::from_shows(layout, key.hide, key.shows).hide(), protected)
}

/// The host's `hide` with the shell's per-dock visibility applied over a layout. `maximize` and `Placing` take one
/// `HidePanels` for the whole layout, so while the shell shows some docks and hides others the prune holds the set of
/// panels it keeps.
pub(super) struct Prune<'h> {
    hide: HidePanels<'h>,
    keep: Option<Tracked<BTreeSet<PanelKey>>>,
}

impl<'h> Prune<'h> {
    /// The prune of `layout` under `shell`. When every dock resolves alike the resolved `hide` goes through unchanged,
    /// so `maximize` can skip the prune.
    pub(super) fn new<P: Clone + Eq + Hash>(layout: &Layout<P>, hide: HidePanels<'h>, shell: Option<&ShellCx>, overlays: bool) -> Self {
        Self::from_shows(layout, hide, shell.map(|shell| Shows::of(shell, overlays)))
    }

    fn from_shows<P: Clone + Eq + Hash>(layout: &Layout<P>, hide: HidePanels<'h>, shows: Option<Shows>) -> Self {
        let Some(shows) = shows else { return Prune { hide, keep: None } };
        if shows.start == shows.other && shows.end == shows.other && !shows.reveal.contains(&true) {
            return Prune { hide: shows.resolved(hide, None), keep: None };
        }
        let keep = layout
            .panels()
            .into_iter()
            .filter(|panel| match shows.resolved(hide, dock_side(layout, *panel)) {
                HidePanels::All => false,
                HidePanels::Except(keep) => keep.contains(&PanelKey::of(*panel)),
                // `None`, and a way of hiding this code does not know, hide nothing.
                _ => true,
            })
            .map(PanelKey::of)
            .collect();
        Prune { hide, keep: Some(Tracked::new(keep)) }
    }

    /// The prune of the floating windows under `shell`, by which a unit that floats shows its panels, also one a revealed
    /// dock shows whole. While the shell hides every window it is the host's `hide`, by which they show again.
    pub(super) fn floating(hide: HidePanels<'h>, shell: Option<&ShellCx>, overlays: bool) -> Self {
        let resolved = shell.map_or(hide, |shell| Shows::of(shell, overlays).resolved(hide, None));
        Prune { hide: if matches!(resolved, HidePanels::All) { hide } else { resolved }, keep: None }
    }

    /// The panels the area hides.
    pub(super) fn hide(&self) -> HidePanels<'_> {
        self.keep.as_ref().map_or(self.hide, HidePanels::Except)
    }

    /// Whether the area shows `panel` where its layout has it; a `protected` one always shows.
    pub(super) fn shows<P: Hash>(&self, panel: &P, protected: &dyn Fn(&P) -> bool) -> bool {
        match self.hide() {
            HidePanels::All => protected(panel),
            HidePanels::Except(keep) => protected(panel) || keep.contains(&PanelKey::of(panel)),
            // `None`, and a way of hiding this code does not know, hide nothing.
            _ => true,
        }
    }
}

/// The side of the dock `panel` sits in; `None` for a panel outside every dock.
pub(super) fn dock_side<P: Clone + Eq + Hash>(layout: &Layout<P>, panel: &P) -> Option<DockEdge> {
    let PanelPlace::Dock { path, .. } = layout.place(panel)? else { return None };
    match layout.root.as_ref().and_then(|root| node_at(root, &path))? {
        Node::Dock { side, .. } => Some(*side),
        _ => None,
    }
}
