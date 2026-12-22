//! What a window hides and reveals: the chrome toggles, the Tab reveal and the edge reveal of body-only mode.

use crate::contract::PaneEdge;
use crate::runtime::env::RevealEdge;
use crate::runtime::frame::ChromeToggle;
use crate::shell::{ScreenMode, Slot};
use egui::{Id, Pos2, Rect, pos2};

/// The width of the strip along a window edge where the pointer reveals the edge's hidden slots. In standard screen mode
/// the shell keeps the body out of the strips where they reveal hidden panels; a host that hides more of a side's panels
/// than the shell knows of (the tools with the panels beside them) leaves its side's strip free the same width.
pub const EDGE_REVEAL_STRIP: f32 = 10.0;
const SHOW_DELAY: f64 = 0.65;
const FULL_SCREEN_END_SHOW_DELAY: f64 = 0.7;
const HIDE_DELAY: f64 = 0.85;

/// The reveal state of one window.
///
/// - `hidden`: the user hid every panel, tool and bar in normal mode (Tab); the window then behaves as in body-only
///   mode, and Tab shows them again.
/// - `chrome`: in standard screen mode the user hid the editor's chrome (Tab): the bars and rails built to hide with it
///   go, the title and status slots stay, and Tab shows them again. The window does not become body-only.
/// - `panels_hidden`: the panels are hidden and the tools and bars stay (Shift+Tab).
/// - `tab`: in body-only mode, Tab shows the slots built to reveal until the next Tab.
/// - `dock`: in body-only mode, Shift+Tab flipped the end dock against the Tab reveal: it shows alone without the Tab
///   reveal and hides under it. Tab while it is set shows everything.
/// - `edges`: in body-only mode the pointer at the top, start or end edge shows the slots of that edge.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Reveal {
    hidden: bool,
    chrome: bool,
    panels_hidden: bool,
    tab: bool,
    dock: bool,
    edges: [bool; 3],
    deadlines: [Option<f64>; 3],
    shown: Vec<EdgePanel>,
    /// The popups opened from an edge the pointer just hid, for the shell to close.
    closing: Vec<Id>,
    /// The edges as the last [`track`](Self::track) left them: the ones the open popups were opened from. A request or
    /// a mode change between two passes may change `edges` first.
    tracked: [bool; 3],
    /// The edge a reveal request pinned, with the pointer the pinning pass saw: the pin holds while the pointer stays
    /// the same.
    pinned: Option<(RevealEdge, Option<Option<Pos2>>)>,
}

/// A panel on an edge that showed in the last pass. The pointer over any of them holds the edge's reveal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EdgePanel {
    pub(crate) edge: RevealEdge,
    pub(crate) rect: Rect,
    /// The panel hides when the edge does. A slot that stays on screen after Shift+Tab does not, and neither do the
    /// popups opened from it.
    pub(crate) hides: bool,
}

/// What the reveal depends on in this pass.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tracking {
    /// The window shows the body only.
    pub(crate) only: bool,
    /// The pointer at the top edge reveals: off in Standard after Tab and in Full Screen, where only the start and end
    /// edges do.
    pub(crate) top: bool,
    /// The reveal works at all; off for a presentation.
    pub(crate) allow_reveal: bool,
    /// The pointer at an edge reveals (the Auto-Show Hidden Panels preference).
    pub(crate) edge_reveal: bool,
}

/// Where the pointer is; the strips it reveals from are [`EDGE_REVEAL_STRIP`] wide.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Aim<'a> {
    /// The pointer position in the window.
    pub(crate) pointer: Option<Pos2>,
    /// A button is held or a modal layer is open.
    pub(crate) frozen: bool,
    /// The open popups: each one's id, the rect it was opened from and its rect.
    pub(crate) popups: &'a [(Id, Rect, Rect)],
    /// The shell's rect.
    pub(crate) window: Rect,
    /// Start and end are mirrored.
    pub(crate) rtl: bool,
}

const fn at(edge: RevealEdge) -> usize {
    match edge {
        RevealEdge::Top => 0,
        RevealEdge::Start => 1,
        _ => 2,
    }
}

impl Tracking {
    /// The reveal's inputs for one pass.
    pub(crate) const fn new(only: bool, top: bool, allow_reveal: bool, edge_reveal: bool) -> Self {
        Tracking { only, top, allow_reveal, edge_reveal }
    }
}

impl<'a> Aim<'a> {
    /// The pointer and the strips for one pass.
    pub(crate) const fn new(pointer: Option<Pos2>, frozen: bool, popups: &'a [(Id, Rect, Rect)], window: Rect, rtl: bool) -> Self {
        Aim { pointer, frozen, popups, window, rtl }
    }
}

const EDGES: [RevealEdge; 3] = [RevealEdge::Top, RevealEdge::Start, RevealEdge::End];

impl Reveal {
    /// Applies the toggles the window's shell took from the frame state in this pass. `host_only` says the screen mode
    /// shows the body only; `allow_reveal` is off for a presentation; `standard` says the screen mode is Standard,
    /// where Tab hides the editor's chrome bars and rails while the window keeps its title and status slots.
    pub(crate) fn apply(&mut self, toggles: &[ChromeToggle], host_only: bool, allow_reveal: bool, standard: bool) {
        for toggle in toggles {
            self.toggle(*toggle, host_only, allow_reveal, standard);
        }
    }

    fn toggle(&mut self, toggle: ChromeToggle, host_only: bool, allow_reveal: bool, standard: bool) {
        match toggle {
            ChromeToggle::Panels if host_only => {
                if allow_reveal {
                    // While Shift+Tab left the dock apart from the rest, Tab shows everything.
                    self.tab = self.dock || !self.tab;
                    self.dock = false;
                    self.pinned = None;
                    if self.tab {
                        self.edges = [false; 3];
                        self.cancel_dwell();
                    }
                }
            }
            ChromeToggle::Panels if standard => {
                self.chrome = !(self.chrome || self.panels_hidden);
                self.panels_hidden = false;
                self.end_reveal();
            }
            ChromeToggle::Panels => {
                self.hidden = !(self.hidden || self.panels_hidden);
                self.panels_hidden = false;
                self.end_reveal();
            }
            // With the pointer in the end strip the edge reveal shows the dock again right after a Shift+Tab that hid
            // it, as it does after Shift+Tab in normal mode: the pointer at an edge always shows that edge's panels.
            ChromeToggle::PanelsKeepTools if host_only => {
                if allow_reveal {
                    self.dock = !self.dock;
                    self.edges = [false; 3];
                    self.pinned = None;
                }
            }
            ChromeToggle::PanelsKeepTools if !(self.hidden || self.chrome) => self.panels_hidden = !self.panels_hidden,
            // Under the Tab reveal, Shift+Tab's hidden dock shows again and the bars stay.
            ChromeToggle::ShowPanels if self.tab && self.dock => self.dock = false,
            ChromeToggle::ShowPanels => {
                if self.hidden || self.chrome || self.panels_hidden {
                    self.hidden = false;
                    self.chrome = false;
                    self.panels_hidden = false;
                    self.end_reveal();
                }
            }
            ChromeToggle::Reveal(Some(edge)) if allow_reveal && !self.tab && (self.only(host_only) || self.chrome || self.panels_hidden()) => {
                self.edges = [false; 3];
                self.cancel_dwell();
                self.edges[at(edge)] = true;
                self.pinned = Some((edge, None));
            }
            ChromeToggle::Reveal(None) => {
                self.edges = [false; 3];
                self.cancel_dwell();
                self.pinned = None;
            }
            _ => {}
        }
    }

    /// Ends the Tab and edge reveal and the user's hiding: every screen-mode change does.
    pub(crate) fn clear(&mut self) {
        self.hidden = false;
        self.chrome = false;
        self.panels_hidden = false;
        self.end_reveal();
    }

    fn end_reveal(&mut self) {
        self.tab = false;
        self.dock = false;
        self.edges = [false; 3];
        self.cancel_dwell();
        self.pinned = None;
    }

    pub(crate) fn cancel_dwell(&mut self) {
        self.deadlines = [None; 3];
    }

    /// Whether the window shows the body only: the screen mode says so or the user hid the chrome.
    pub(crate) fn only(&self, host_only: bool) -> bool {
        host_only || self.hidden
    }

    /// Whether the panels are hidden and the tools stay.
    pub(crate) fn panels_hidden(&self) -> bool {
        self.panels_hidden && !self.hidden
    }

    /// Whether the Tab reveal is on.
    pub(crate) fn tab(&self) -> bool {
        self.tab
    }

    /// Whether Shift+Tab flipped the end dock in body-only mode: it shows alone without the Tab reveal and hides under
    /// it.
    pub(crate) fn dock_flipped(&self) -> bool {
        self.dock
    }

    /// Whether the user hid every panel, tool and bar.
    pub(crate) fn hidden(&self) -> bool {
        self.hidden
    }

    /// Whether the user hid the editor's chrome bars and rails with Tab in standard screen mode; the window's title
    /// and status slots, and everything of the body that is not a bar, stay.
    pub(crate) fn chrome_hidden(&self) -> bool {
        self.chrome
    }

    /// The edge whose reveal is on, when one is.
    pub(crate) fn revealed_edge(&self) -> Option<RevealEdge> {
        EDGES.into_iter().find(|edge| self.edges[at(*edge)])
    }

    /// Whether the edge reveal of `edge` is on.
    pub(crate) fn edge(&self, edge: RevealEdge) -> bool {
        self.edges[at(edge)]
    }

    /// Updates the reveal at the start of a pass. A held button, an open modal or a popup opened from outside the
    /// revealed panels freezes the edge reveal and a pinned edge: they neither start nor end. A popup opened from a
    /// revealed panel, or from such a popup, is part of its edge: the pointer over it holds the edge, and when the edge
    /// hides it is queued to close (see [`take_closing`](Self::take_closing)). Hidden panels reveal from the start and
    /// end strips as body-only mode does; the top strip reveals only where `mode.top` says so. Returns the earliest
    /// pending pointer transition as a delay for the next viewport repaint.
    pub(crate) fn track(&mut self, mode: Tracking, aim: Aim, delay_sides: bool, screen: ScreenMode, now: f64) -> Option<f64> {
        let next = self.update(mode, aim, delay_sides, screen, now);
        self.tracked = self.edges;
        next
    }

    /// One pass of [`track`](Self::track). The popups belong to the edges the last pass showed, and the ones of an edge
    /// hidden since then, by this pass or by a request before it, are queued to close.
    fn update(&mut self, mode: Tracking, aim: Aim, delay_sides: bool, screen: ScreenMode, now: f64) -> Option<f64> {
        let before = self.tracked;
        let owners = self.popup_edges(aim.popups, before);
        if !mode.allow_reveal || !(mode.only || self.panels_hidden()) {
            self.end_reveal();
            self.close_hidden(aim.popups, &owners, before);
            return None;
        }
        if self.tab || (!mode.edge_reveal && self.pinned.is_none()) {
            self.edges = [false; 3];
            self.cancel_dwell();
            self.close_hidden(aim.popups, &owners, before);
            return None;
        }
        if aim.frozen || owners.iter().any(Option::is_none) {
            self.cancel_dwell();
            // A request before this pass may have hidden an edge already; its popups close even while frozen.
            self.close_hidden(aim.popups, &owners, before);
            return None;
        }
        // The pin holds while the pointer is where the pinning pass saw it (a request carries no pointer, so the first
        // pass records it); a move or a leave hands the edge back to the strips.
        let pinned_edge = self.pinned.map(|(edge, _)| edge);
        if let Some((edge, seen)) = self.pinned {
            match seen {
                None => self.pinned = Some((edge, Some(aim.pointer))),
                Some(held) if held != aim.pointer => self.pinned = None,
                Some(_) => {}
            }
        }
        if let Some((edge, _)) = self.pinned {
            self.edges = [false; 3];
            self.edges[at(edge)] = true;
            self.close_hidden(aim.popups, &owners, before);
            return None;
        }
        if !mode.edge_reveal {
            self.edges = [false; 3];
            self.cancel_dwell();
            self.close_hidden(aim.popups, &owners, before);
            return None;
        }
        let pointer = aim.pointer.filter(|point| aim.window.contains(*point));
        let mut next: Option<f64> = None;
        for edge in EDGES {
            let index = at(edge);
            // Where the top strip does not reveal, a top reveal a command started still holds while the pointer is
            // over its bars.
            let starts = mode.top || edge != RevealEdge::Top;
            let in_zone = starts && pointer.is_some_and(|point| strip(aim.window, edge, aim.rtl).contains(point));
            let over_slot = self.edges[index]
                && pointer.is_some_and(|point| {
                    self.shown.iter().any(|panel| panel.edge == edge && panel.rect.contains(point))
                        || aim.popups.iter().zip(&owners).any(|((_, _, rect), owner)| *owner == Some(edge) && rect.contains(point))
                });
            let wanted = (edge != RevealEdge::Top || mode.only) && (in_zone || over_slot);
            if !delay_sides || edge == RevealEdge::Top || pinned_edge == Some(edge) {
                self.edges[index] = wanted;
                self.deadlines[index] = None;
            } else if let Some(remaining) = self.track_delay(index, edge, wanted, screen, now) {
                next = Some(next.map_or(remaining, |earliest| earliest.min(remaining)));
            }
        }
        self.close_hidden(aim.popups, &owners, before);
        next
    }

    /// Queues the popups opened from an edge that showed in `before` and is hidden now, whatever hid it, for the shell
    /// to close.
    fn close_hidden(&mut self, popups: &[(Id, Rect, Rect)], owners: &[Option<RevealEdge>], before: [bool; 3]) {
        for ((id, _, _), owner) in popups.iter().zip(owners) {
            if owner.is_some_and(|edge| before[at(edge)] && !self.edges[at(edge)]) {
                self.closing.push(*id);
            }
        }
    }

    /// The edge, among those `edges` shows, each of `popups` was opened from: from a panel of it that hides with it, or
    /// from a popup opened from it; `None` for a popup opened from anywhere else.
    fn popup_edges(&self, popups: &[(Id, Rect, Rect)], edges: [bool; 3]) -> Vec<Option<RevealEdge>> {
        let mut owners: Vec<Option<RevealEdge>> = vec![None; popups.len()];
        loop {
            let mut found = false;
            for index in 0..popups.len() {
                if owners[index].is_some() {
                    continue;
                }
                let from = popups[index].1.center();
                let panel = EDGES
                    .into_iter()
                    .find(|edge| edges[at(*edge)] && self.shown.iter().any(|panel| panel.hides && panel.edge == *edge && panel.rect.contains(from)));
                let owner = panel.or_else(|| popups.iter().zip(&owners).find_map(|((_, _, rect), owner)| owner.filter(|_| rect.contains(from))));
                if owner.is_some() {
                    owners[index] = owner;
                    found = true;
                }
            }
            if !found {
                return owners;
            }
        }
    }

    /// The popups opened from an edge the pointer hid since the last call; the shell closes them, so nothing in them
    /// is chosen.
    pub(crate) fn take_closing(&mut self) -> Vec<Id> {
        std::mem::take(&mut self.closing)
    }

    fn track_delay(&mut self, index: usize, edge: RevealEdge, wanted: bool, screen: ScreenMode, now: f64) -> Option<f64> {
        if self.edges[index] == wanted {
            self.deadlines[index] = None;
            return None;
        }
        let delay = match (wanted, screen, edge) {
            (false, _, _) => HIDE_DELAY,
            (true, ScreenMode::FullScreen, RevealEdge::End) => FULL_SCREEN_END_SHOW_DELAY,
            (true, _, _) => SHOW_DELAY,
        };
        let deadline = *self.deadlines[index].get_or_insert(now + delay);
        if now < deadline {
            return Some(deadline - now);
        }
        self.edges[index] = wanted;
        self.deadlines[index] = None;
        None
    }

    /// Whether `slot` on `edge` shows in `mode`. The screen bar shows in Focus and Immersive only; the drop-down slot in
    /// Focus while `dropped` is set. Any other slot: its `visible` flag in normal mode; in body-only mode, if it
    /// reveals and a Tab or edge reveal shows it.
    pub(crate) fn shows(&self, slot: &Slot, edge: PaneEdge, only: bool, allow_reveal: bool, mode: ScreenMode, dropped: bool) -> bool {
        if slot.is_screen_bar() {
            return mode.has_screen_bar();
        }
        if slot.drops_down() {
            return mode == ScreenMode::Focus && dropped;
        }
        if !only {
            return slot.is_visible();
        }
        allow_reveal && slot.reveals() && (self.tab || edge.reveal_edge().is_some_and(|edge| self.edges[at(edge)]))
    }

    /// Records the rects of the shown slots and the revealed panels the body registered, by the edge they sit on, for
    /// the next pass's hit test.
    pub(crate) fn record(&mut self, shown: Vec<EdgePanel>) {
        self.shown = shown;
    }
}

/// `body` less the strips of [`EDGE_REVEAL_STRIP`] along the start (`start`) and end (`end`) sides of `window`, so
/// the pointer in a strip is over no part of the body.
pub(crate) fn clear_strips(body: Rect, window: Rect, start: bool, end: bool, rtl: bool) -> Rect {
    let (left, right) = if rtl { (end, start) } else { (start, end) };
    let mut cleared = body;
    if left {
        cleared.min.x = cleared.min.x.max(window.min.x + EDGE_REVEAL_STRIP);
    }
    if right {
        cleared.max.x = cleared.max.x.min(window.max.x - EDGE_REVEAL_STRIP);
    }
    cleared.max.x = cleared.max.x.max(cleared.min.x);
    cleared
}

/// The strip of [`EDGE_REVEAL_STRIP`] along `edge` of `window`.
fn strip(window: Rect, edge: RevealEdge, rtl: bool) -> Rect {
    let zone = EDGE_REVEAL_STRIP;
    match edge {
        RevealEdge::Top => Rect::from_min_max(window.min, pos2(window.max.x, window.min.y + zone)),
        _ => {
            let at_left = (edge == RevealEdge::Start) != rtl;
            if at_left {
                Rect::from_min_max(window.min, pos2(window.min.x + zone, window.max.y))
            } else {
                Rect::from_min_max(pos2(window.max.x - zone, window.min.y), window.max)
            }
        }
    }
}
