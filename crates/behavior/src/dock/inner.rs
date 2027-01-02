//! The private transaction steps: apply one action to a proposed copy, and the helpers that
//! check, remove and insert panels in a tree.

use std::{collections::HashSet, hash::Hash};

use emath::{Rect, vec2};

use crate::flow::Axis;

use super::{
    DockSide,
    action::{Action, DockPlacement, Location},
    edit::{node_at, open_beside, split_frame, split_frame_sized},
    groups::{Column, DockEdge, Group, GroupLocation, Moving, PanelPlace, Target, Unit},
    layout::Layout,
    limits::{MAX_DEPTH, MAX_PANELS, valid_active, valid_height, valid_offset, valid_rect, valid_size, valid_width},
    node::{Node, StackEntry},
    policy::{DockError, Permissions},
    split::SplitSize,
};

impl<P: Clone + Eq + Hash> Layout<P> {
    /// `policy` is the panels' permissions, which an outer edge drop goes by ([`Self::insert_moving`]).
    pub(super) fn apply_inner(&mut self, action: Action<P>, policy: &dyn Fn(&P) -> Permissions) -> Result<(), DockError> {
        match action {
            Action::Move { panel, anchor, placement } => {
                if panel == anchor {
                    return Err(DockError::InvalidPlacement);
                }
                if !self.contains(&anchor) {
                    return Err(DockError::MissingTarget);
                }
                if let DockPlacement::Tab { before: Some(before) } = &placement {
                    if before == &panel {
                        // A tab dropped immediately before itself has not moved.
                        return if self.same_group(&panel, &anchor) { Ok(()) } else { Err(DockError::InvalidPlacement) };
                    }
                    if !self.same_group(before, &anchor) {
                        return Err(DockError::MissingTarget);
                    }
                }
                let source = self.source_of(&panel);
                let entry = self.take(&panel).ok_or(DockError::MissingPanel)?;
                self.insert(entry, source, &anchor, placement, policy)
            }
            Action::Float { panel, rect } => {
                // A window's only panel keeps the window's id.
                let lone = self.floating.iter().find(|w| w.contains(&panel)).filter(|w| w.panels().count() == 1).map(|w| w.id);
                let source = self.source_of(&panel);
                // A panel the layout does not hold opens in the new window.
                let entry = self.take(&panel).unwrap_or(StackEntry { panel: panel.clone(), open: true, height: None });
                let moving = Moving { id: lone, ..Moving::panel(entry.panel, source) };
                self.insert_moving(moving, Target::Float { rect, edge: None }, policy)
            }
            Action::Close { panel } => self.take(&panel).map(|_| ()).ok_or(DockError::MissingPanel),
            Action::Activate { panel } => {
                let place = self.place(&panel).ok_or(DockError::MissingPanel)?;
                if let Some(group) = self.group_mut(&place) {
                    // Selecting a panel shows it: a minimized group expands.
                    group.active = group.panels.iter().position(|p| p == &panel).ok_or(DockError::MissingPanel)?;
                    group.minimized = false;
                    return Ok(());
                }
                if self.root.as_mut().is_some_and(|root| activate(root, &panel)) {
                    return Ok(());
                }
                Err(DockError::MissingPanel)
            }
            Action::Reveal { panel } => {
                let place = self.place(&panel).ok_or(DockError::MissingPanel)?;
                if let Some(column) = self.column_mut(&place) {
                    let group = column.groups.get_mut(place.group_index().ok_or(DockError::MissingPanel)?).ok_or(DockError::MissingPanel)?;
                    group.active = group.panels.iter().position(|p| p == &panel).ok_or(DockError::MissingPanel)?;
                    group.minimized = false;
                    // The panel shows only once its column does: a column collapsed to icons expands.
                    column.iconic = false;
                    return Ok(());
                }
                if self.root.as_mut().is_some_and(|root| activate(root, &panel)) {
                    return Ok(());
                }
                Err(DockError::MissingPanel)
            }
            Action::Open { panel, anchor } => {
                if self.contains(&panel) {
                    return self.apply_inner(Action::Activate { panel }, policy);
                }
                let entry = StackEntry { panel, open: true, height: None };
                if let Some(anchor) = anchor {
                    self.insert(entry, (Column::new(Vec::new()), false), &anchor, DockPlacement::Tab { before: None }, policy)
                } else if self.root.is_none() {
                    self.root = Some(Node::tabs(vec![entry.panel], 0));
                    Ok(())
                } else {
                    Err(DockError::MissingTarget)
                }
            }
            Action::OpenAt { panel, anchor, placement } => {
                if self.contains(&panel) {
                    return self.apply_inner(Action::Move { panel, anchor, placement }, policy);
                }
                if let DockPlacement::Tab { before: Some(before) } = &placement
                    && !self.same_group(before, &anchor)
                {
                    return Err(DockError::MissingTarget);
                }
                self.insert(StackEntry { panel, open: true, height: None }, (Column::new(Vec::new()), false), &anchor, placement, policy)
            }
            Action::MoveFloating { panel, rect, edge } => {
                if !valid_rect(rect) {
                    return Err(DockError::InvalidGeometry);
                }
                let window = self.floating.iter_mut().find(|g| g.contains(&panel)).ok_or(DockError::MissingPanel)?;
                window.rect = rect;
                window.edge = edge;
                Ok(())
            }
            Action::ResizeSplit { path, size } => {
                if path.len() >= MAX_DEPTH {
                    return Err(DockError::LimitExceeded);
                }
                if !valid_size(size) {
                    return Err(DockError::InvalidGeometry);
                }
                resize_split(self.root.as_mut().ok_or(DockError::MissingTarget)?, &path, size)
            }
            Action::SetStackOpen { panel, open } => {
                let entry = self.stack_entry_mut(&panel).ok_or(DockError::MissingPanel)?;
                entry.open = open;
                Ok(())
            }
            Action::ResizeStack { panel, height } => {
                if !valid_height(height) {
                    return Err(DockError::InvalidGeometry);
                }
                let entry = self.stack_entry_mut(&panel).ok_or(DockError::MissingPanel)?;
                entry.height = height;
                Ok(())
            }
            Action::MoveGroup { ref panel, ref to } | Action::MoveColumn { ref panel, ref to } | Action::MoveWindow { ref panel, ref to } => {
                let unit = unit_of(&action);
                if let Target::At { anchor, .. } = to
                    && self.members(panel, unit)?.contains(anchor)
                {
                    // Dropped on itself.
                    return Ok(());
                }
                let moving = self.take_unit(panel, unit)?;
                self.insert_moving(moving, to.clone(), policy)
            }
            Action::StepGroup { panel, up } => {
                let (anchor, placement) = self.step_target(&panel, up, &|p| policy(p).is_protected())?;
                self.apply_inner(Action::MoveGroup { panel, to: Target::At { anchor, placement } }, policy)
            }
            Action::MovePanel { panel, to } => match to {
                Target::At { anchor, placement } => self.apply_inner(Action::Move { panel, anchor, placement }, policy),
                to => {
                    let source = self.source_of(&panel);
                    let entry = self.take(&panel).ok_or(DockError::MissingPanel)?;
                    self.insert_moving(Moving::panel(entry.panel, source), to, policy)
                }
            },
            Action::Restore { panel, location } => {
                self.take(&panel).ok_or(DockError::MissingPanel)?;
                self.restore(panel, &location)
            }
            Action::CloseGroup { ref panel } | Action::CloseWindow { ref panel } => self.take_unit(panel, unit_of(&action)).map(|_| ()),
            Action::CloseOthers { panel } => {
                for other in self.members(&panel, Unit::Group)? {
                    if other != panel {
                        self.take(&other).ok_or(DockError::MissingPanel)?;
                    }
                }
                Ok(())
            }
            Action::SetMinimized { panel, minimized } => {
                let place = self.place(&panel).ok_or(DockError::MissingPanel)?;
                if let Some(group) = self.group_mut(&place) {
                    group.minimized = minimized;
                    return Ok(());
                }
                if let Some(entry) = self.stack_entry_mut(&panel) {
                    entry.open = !minimized;
                    return Ok(());
                }
                if !self.minimizes_at(&place, &|p: &P| policy(p).is_protected()) {
                    return Err(DockError::InvalidPlacement);
                }
                let Some(Node::Tabs { minimized: held, .. }) = self.node_of_mut(&place) else { return Err(DockError::InvalidPlacement) };
                *held = minimized;
                Ok(())
            }
            Action::SetTabsHidden { panel, hidden } => {
                let place = self.place(&panel).ok_or(DockError::MissingPanel)?;
                if let Some(group) = self.group_mut(&place) {
                    group.tabs_hidden = hidden;
                    return Ok(());
                }
                match self.node_of_mut(&place) {
                    Some(Node::Tabs { tabs_hidden, .. }) => {
                        *tabs_hidden = hidden;
                        Ok(())
                    }
                    _ => Err(DockError::InvalidPlacement),
                }
            }
            Action::ResizeGroup { panel, height } => {
                if !valid_height(height) {
                    return Err(DockError::InvalidGeometry);
                }
                let place = self.place(&panel).ok_or(DockError::MissingPanel)?;
                if let Some(group) = self.group_mut(&place) {
                    group.height = height;
                    return Ok(());
                }
                let entry = self.stack_entry_mut(&panel).ok_or(DockError::InvalidPlacement)?;
                entry.height = height;
                Ok(())
            }
            Action::ResizeFlyoutHeight { panel, height } => {
                if !valid_height(height) {
                    return Err(DockError::InvalidGeometry);
                }
                let place = self.place(&panel).ok_or(DockError::MissingPanel)?;
                self.group_mut(&place).ok_or(DockError::InvalidPlacement)?.flyout_height = height;
                Ok(())
            }
            Action::ResizeFlyoutWidth { panel, width } => {
                if width.is_some_and(|w| !valid_width(w)) {
                    return Err(DockError::InvalidGeometry);
                }
                let place = self.place(&panel).ok_or(DockError::MissingPanel)?;
                self.group_mut(&place).ok_or(DockError::InvalidPlacement)?.flyout_width = width;
                Ok(())
            }
            Action::MoveFlyoutTop { panel, offset } => {
                if offset.is_some_and(|o| !valid_offset(o)) {
                    return Err(DockError::InvalidGeometry);
                }
                let place = self.place(&panel).ok_or(DockError::MissingPanel)?;
                self.group_mut(&place).ok_or(DockError::InvalidPlacement)?.flyout_offset = offset;
                Ok(())
            }
            Action::SetIconic { panel, iconic } => {
                self.column_of(&panel)?.iconic = iconic;
                // A floating column that collapses hangs from the edge nearer its window, which the area takes.
                if iconic && let Some(window) = self.floating.iter_mut().find(|window| window.contains(&panel)) {
                    window.edge = None;
                }
                Ok(())
            }
            Action::ResizeColumn { panel, width } => {
                if !valid_width(width) {
                    return Err(DockError::InvalidGeometry);
                }
                let place = self.place(&panel).ok_or(DockError::MissingPanel)?;
                // A stepped column's width is its step count.
                if self.column(&place).ok_or(DockError::InvalidPlacement)?.steps.is_some() {
                    return Err(DockError::InvalidPlacement);
                }
                if let PanelPlace::Floating { window, .. } = place {
                    // A floating column is as wide as its window.
                    let window = self.floating.get_mut(window).ok_or(DockError::MissingPanel)?;
                    window.rect = Rect::from_min_size(window.rect.min, vec2(width, window.rect.height()));
                } else {
                    self.column_of(&panel)?.width = Some(width);
                }
                Ok(())
            }
            Action::SetColumnSteps { panel, steps } => {
                if steps == 0 {
                    return Err(DockError::InvalidGeometry);
                }
                self.column_of(&panel)?.steps = Some(steps);
                Ok(())
            }
            Action::ResizeIconic { panel, width } => {
                if width.is_some_and(|w| !valid_width(w)) {
                    return Err(DockError::InvalidGeometry);
                }
                self.column_of(&panel)?.iconic_width = width;
                Ok(())
            }
            Action::SetNative { panel, placement } => {
                let placement = match placement {
                    Some(placement) => Some(placement.repaired().ok_or(DockError::InvalidGeometry)?),
                    None => None,
                };
                let window = self.floating.iter_mut().find(|g| g.contains(&panel)).ok_or(DockError::InvalidPlacement)?;
                window.native = placement;
                window.native_revision = window.native_revision.wrapping_add(1);
                window.native_source = Default::default();
                Ok(())
            }
        }
    }

    /// Sets the size the resize `action` names to the one `from` holds for the group, column or accordion section of the
    /// same panel. `None`, with nothing changed, for another action or a panel that either layout holds in no such place.
    pub(super) fn restore_size(&mut self, from: &Self, action: &Action<P>) -> Option<()> {
        // A group's resize also names an accordion's section.
        if let Action::ResizeStack { panel, .. } | Action::ResizeGroup { panel, .. } = action
            && let Some(Node::Stack { entries }) = from.node_of(&from.place(panel)?)
        {
            let height = entries.iter().find(|entry| entry.panel == *panel)?.height;
            self.stack_entry_mut(panel)?.height = height;
            return Some(());
        }
        match action {
            Action::ResizeGroup { panel, .. }
            | Action::ResizeFlyoutHeight { panel, .. }
            | Action::ResizeFlyoutWidth { panel, .. }
            | Action::MoveFlyoutTop { panel, .. } => {
                let held = from.group(&from.place(panel)?)?;
                let place = self.place(panel)?;
                let group = self.group_mut(&place)?;
                match action {
                    Action::ResizeGroup { .. } => group.height = held.height,
                    Action::ResizeFlyoutHeight { .. } => group.flyout_height = held.flyout_height,
                    Action::ResizeFlyoutWidth { .. } => group.flyout_width = held.flyout_width,
                    _ => group.flyout_offset = held.flyout_offset,
                }
            }
            Action::ResizeColumn { panel, .. } | Action::SetColumnSteps { panel, .. } | Action::ResizeIconic { panel, .. } => {
                let place = self.place(panel)?;
                // The width of a floating column is its window's.
                if matches!((action, &place), (Action::ResizeColumn { .. }, PanelPlace::Floating { .. })) {
                    return None;
                }
                let held = from.column(&from.place(panel)?)?;
                let column = self.column_mut(&place)?;
                match action {
                    Action::ResizeColumn { .. } => column.width = held.width,
                    Action::SetColumnSteps { .. } => column.steps = held.steps,
                    _ => column.iconic_width = held.iconic_width,
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// The column holding `panel`, docked or floating.
    pub(super) fn column_of(&mut self, panel: &P) -> Result<&mut Column<P>, DockError> {
        let place = self.place(panel).ok_or(DockError::MissingPanel)?;
        self.column_mut(&place).ok_or(DockError::InvalidPlacement)
    }

    /// The state a new column made of `panel` keeps: its column's ([`Self::source_column`]), or none for a panel
    /// outside a column or absent; and whether other panels stay in that column ([`Moving::part`]).
    pub(super) fn source_of(&self, panel: &P) -> (Column<P>, bool) {
        let Some(place) = self.place(panel) else { return (Column::new(Vec::new()), false) };
        let part = self.column(&place).is_some_and(|column| column.panels().any(|other| other != panel));
        (self.source_column(&place), part)
    }

    /// The accordion entry of `panel` in the docked tree.
    pub(super) fn stack_entry_mut(&mut self, panel: &P) -> Option<&mut StackEntry<P>> {
        stack_entry_mut(self.root.as_mut()?, panel)
    }

    pub(super) fn same_group(&self, panel: &P, anchor: &P) -> bool {
        let place = self.place(panel);
        place.is_some() && place == self.place(anchor)
    }

    pub(super) fn take(&mut self, panel: &P) -> Option<StackEntry<P>> {
        let mut removed = None;
        self.root = self.root.take().and_then(|n| remove_node(n, panel, &mut removed));
        if removed.is_some() {
            return removed;
        }
        let index = self.floating.iter().position(|w| w.contains(panel))?;
        let window = self.floating.get_mut(index)?;
        let removed = remove_from_column(&mut window.column, panel);
        if window.column.groups.is_empty() {
            self.floating.remove(index);
        }
        removed
    }

    /// Where [`Action::Open`] without an anchor puts an absent `panel` in a layout with a root:
    /// the end of the first shown dock group that accepts tabs, in the end-side dock if one has
    /// such a group, else a new frame at the end edge of the docked area, or a dock column there for a panel with
    /// [`Permissions::side_edge_columns`]. A panel that shares no column ([`Permissions::shares_column`]) joins no group.
    pub(super) fn open_place(&self, panel: &P, permissions: impl Fn(&P) -> Permissions) -> Option<(P, DockPlacement<P>)> {
        let docked: Vec<(&P, PanelPlace)> = self
            .panels()
            .into_iter()
            .filter_map(|p| Some((p, self.place(p)?)))
            .filter(|(_, place)| !matches!(place, PanelPlace::Floating { .. }))
            .collect();
        let side = |place: &PanelPlace| match place {
            PanelPlace::Dock { path, .. } => match self.root.as_ref().and_then(|root| node_at(root, path)) {
                Some(Node::Dock { side, .. }) => Some(*side),
                _ => None,
            },
            _ => None,
        };
        // A minimized group or an iconic column would leave the panel open but not shown.
        let shown = |place: &PanelPlace| match place {
            PanelPlace::Dock { group, .. } => self.column(place).is_some_and(|c| !c.iconic && c.groups.get(*group).is_some_and(|g| !g.minimized)),
            _ => false,
        };
        let joins = permissions(panel).shares_column;
        let groups = docked.iter().filter(|(p, place)| {
            let anchor = permissions(p);
            joins && side(place).is_some() && shown(place) && anchor.accepts_tabs && anchor.shares_column
        });
        if let Some((panel, _)) = groups.clone().find(|(_, place)| side(place) == Some(DockEdge::End)).or_else(|| groups.clone().next()) {
            return Some(((*panel).clone(), DockPlacement::Tab { before: None }));
        }
        // A canvas anchor would narrow the edge to the canvas column.
        let edge = docked.iter().find(|(p, _)| !permissions(p).is_protected()).or(docked.first());
        edge.map(|(panel, _)| ((*panel).clone(), DockPlacement::Edge(DockSide::End)))
    }

    /// Put `entry` at `placement` relative to `anchor`. `source` is the state of the column the panel left
    /// ([`Self::source_of`]), which a new column made of it keeps.
    pub(super) fn insert(
        &mut self,
        entry: StackEntry<P>,
        source: (Column<P>, bool),
        anchor: &P,
        placement: DockPlacement<P>,
        policy: &dyn Fn(&P) -> Permissions,
    ) -> Result<(), DockError> {
        let place = self.place(anchor).ok_or(DockError::MissingTarget)?;
        let Some(path) = place
            .tree_path()
            .filter(|_| !matches!(placement, DockPlacement::Group { .. } | DockPlacement::Column { .. } | DockPlacement::Edge(_)))
            .map(<[bool]>::to_vec)
        else {
            return self.insert_moving(Moving::panel(entry.panel, source), Target::At { anchor: anchor.clone(), placement }, policy);
        };
        let root = self.root.as_mut().ok_or(DockError::MissingTarget)?;
        if let DockPlacement::Split(zone) = placement
            && zone != DockSide::Center
        {
            let new = Node::tabs(vec![entry.panel], 0);
            return if split_frame(root, &path, new, zone) { Ok(()) } else { Err(DockError::MissingTarget) };
        }
        if let DockPlacement::SplitSized { zone, size, outer } = placement {
            let new = Node::tabs(vec![entry.panel], 0);
            return if split_frame_sized(root, &path, new, zone, size, outer) { Ok(()) } else { Err(DockError::InvalidPlacement) };
        }
        if insert_node(root, &entry, anchor, &placement) { Ok(()) } else { Err(DockError::MissingTarget) }
    }
}

pub(super) fn unit_of<P>(action: &Action<P>) -> Unit {
    match action {
        Action::MoveColumn { .. } => Unit::Column,
        Action::MoveWindow { .. } | Action::CloseWindow { .. } => Unit::Window,
        _ => Unit::Group,
    }
}

pub(super) fn check_panel<'a, P: Eq + Hash>(panel: &'a P, seen: &mut HashSet<&'a P>) -> Result<(), DockError> {
    if seen.len() >= MAX_PANELS {
        return Err(DockError::LimitExceeded);
    }
    if !seen.insert(panel) {
        return Err(DockError::DuplicatePanel);
    }
    Ok(())
}

/// A `Tabs` or `Stack` node: not empty, a valid selection and heights, panels not seen before.
pub(super) fn check_leaf<'a, P: Eq + Hash>(node: &'a Node<P>, seen: &mut HashSet<&'a P>) -> Result<(), DockError> {
    match node {
        Node::Tabs { panels, active, .. } => {
            if panels.is_empty() {
                return Err(DockError::InvalidGeometry);
            }
            check_tabs(panels, *active, seen)
        }
        Node::Stack { entries } => {
            if entries.is_empty() {
                return Err(DockError::InvalidGeometry);
            }
            if entries.len() > MAX_PANELS {
                return Err(DockError::LimitExceeded);
            }
            for entry in entries {
                if !valid_height(entry.height) {
                    return Err(DockError::InvalidGeometry);
                }
                check_panel(&entry.panel, seen)?;
            }
            Ok(())
        }
        Node::Split { .. } | Node::Dock { .. } => Ok(()),
    }
}

pub(super) fn check_group<'a, P: Eq + Hash>(group: &'a Group<P>, seen: &mut HashSet<&'a P>) -> Result<(), DockError> {
    if group.panels.is_empty()
        || !valid_height(group.height)
        || !valid_height(group.flyout_height)
        || group.flyout_width.is_some_and(|w| !valid_width(w))
        || group.flyout_offset.is_some_and(|o| !valid_offset(o))
    {
        return Err(DockError::InvalidGeometry);
    }
    check_tabs(&group.panels, group.active, seen)
}

pub(super) fn check_tabs<'a, P: Eq + Hash>(panels: &'a [P], active: usize, seen: &mut HashSet<&'a P>) -> Result<(), DockError> {
    if panels.len() > MAX_PANELS {
        return Err(DockError::LimitExceeded);
    }
    if !valid_active(panels.len(), active) {
        return Err(DockError::InvalidSelection);
    }
    for panel in panels {
        check_panel(panel, seen)?;
    }
    Ok(())
}

pub(super) fn remove_tab<P: Clone + Eq>(panels: &mut Vec<P>, active: &mut usize, panel: &P) -> Option<P> {
    let index = panels.iter().position(|p| p == panel)?;
    let selected = panels.get(*active).cloned();
    let removed = panels.remove(index);
    *active = selected.as_ref().and_then(|p| panels.iter().position(|q| q == p)).unwrap_or(index.min(panels.len().saturating_sub(1)));
    Some(removed)
}

pub(super) fn remove_node<P: Clone + Eq>(node: Node<P>, panel: &P, removed: &mut Option<StackEntry<P>>) -> Option<Node<P>> {
    match node {
        Node::Tabs { mut panels, mut active, minimized, tabs_hidden } => {
            if let Some(panel) = remove_tab(&mut panels, &mut active, panel) {
                *removed = Some(StackEntry { panel, open: true, height: None });
            }
            (!panels.is_empty()).then_some(Node::Tabs { panels, active, minimized, tabs_hidden })
        }
        Node::Stack { mut entries } => {
            if let Some(i) = entries.iter().position(|e| &e.panel == panel) {
                *removed = Some(entries.remove(i));
            }
            (!entries.is_empty()).then_some(Node::Stack { entries })
        }
        Node::Split { axis, size, first, second } => {
            let first = remove_node(*first, panel, removed);
            let second = remove_node(*second, panel, removed);
            match (first, second) {
                (Some(first), Some(second)) => Some(Node::Split { axis, size, first: Box::new(first), second: Box::new(second) }),
                (node, None) | (None, node) => node,
            }
        }
        Node::Dock { side, mut columns } => {
            // A dock that was already empty stays; one emptied by this removal collapses.
            let had_columns = !columns.is_empty();
            for column in &mut columns {
                if let Some(entry) = remove_from_column(column, panel) {
                    *removed = Some(entry);
                }
            }
            columns.retain(|c| !c.groups.is_empty());
            (!had_columns || !columns.is_empty()).then_some(Node::Dock { side, columns })
        }
    }
}

/// Removes `panel` from the groups of `column`, dropping a group it empties.
pub(super) fn remove_from_column<P: Clone + Eq>(column: &mut Column<P>, panel: &P) -> Option<StackEntry<P>> {
    let mut removed = None;
    for group in &mut column.groups {
        if let Some(panel) = remove_tab(&mut group.panels, &mut group.active, panel) {
            removed = Some(StackEntry { panel, open: true, height: None });
        }
    }
    column.groups.retain(|g| !g.panels.is_empty());
    removed
}

pub(super) fn resize_split<P>(mut node: &mut Node<P>, path: &[bool], size: SplitSize) -> Result<(), DockError> {
    for second_child in path {
        let Node::Split { first, second, .. } = node else { return Err(DockError::MissingTarget) };
        node = if *second_child { second } else { first };
    }
    let Node::Split { size: old, .. } = node else { return Err(DockError::MissingTarget) };
    *old = size;
    Ok(())
}

pub(super) fn activate<P: Eq>(node: &mut Node<P>, panel: &P) -> bool {
    match node {
        Node::Tabs { panels, active, minimized, .. } => {
            if let Some(i) = panels.iter().position(|p| p == panel) {
                *active = i;
                *minimized = false;
                true
            } else {
                false
            }
        }
        Node::Stack { entries } => {
            if let Some(entry) = entries.iter_mut().find(|e| &e.panel == panel) {
                entry.open = true;
                true
            } else {
                false
            }
        }
        Node::Split { first, second, .. } => activate(first, panel) || activate(second, panel),
        Node::Dock { .. } => false,
    }
}

pub(super) fn stack_entry_mut<'a, P: Eq>(node: &'a mut Node<P>, panel: &P) -> Option<&'a mut StackEntry<P>> {
    match node {
        Node::Stack { entries } => entries.iter_mut().find(|e| &e.panel == panel),
        Node::Split { first, second, .. } => stack_entry_mut(first, panel).or_else(|| stack_entry_mut(second, panel)),
        Node::Tabs { .. } | Node::Dock { .. } => None,
    }
}

pub(super) fn insert_node<P: Clone + Eq>(node: &mut Node<P>, entry: &StackEntry<P>, anchor: &P, placement: &DockPlacement<P>) -> bool {
    let here = match node {
        Node::Split { first, second, .. } => return insert_node(first, entry, anchor, placement) || insert_node(second, entry, anchor, placement),
        Node::Tabs { panels, .. } => panels.contains(anchor),
        Node::Stack { entries } => entries.iter().any(|e| &e.panel == anchor),
        Node::Dock { .. } => false,
    };
    if !here {
        return false;
    }
    match node {
        Node::Tabs { panels, active, .. } => {
            let index = match placement {
                DockPlacement::Tab { before } => before.as_ref().and_then(|p| panels.iter().position(|q| q == p)).unwrap_or(panels.len()),
                _ => panels.iter().position(|p| p == anchor).map_or(panels.len(), |i| i + 1),
            };
            panels.insert(index, entry.panel.clone());
            *active = index;
        }
        Node::Stack { entries } => {
            let index = match placement {
                DockPlacement::Tab { before } => before.as_ref().and_then(|p| entries.iter().position(|e| &e.panel == p)).unwrap_or(entries.len()),
                _ => entries.iter().position(|e| &e.panel == anchor).map_or(entries.len(), |i| i + 1),
            };
            entries.insert(index, entry.clone());
        }
        Node::Split { .. } | Node::Dock { .. } => return false,
    }
    true
}

pub(super) fn group_location<P: Clone + Eq>(panels: &[P], panel: &P) -> Option<Location<P>> {
    let index = panels.iter().position(|p| p == panel)?;
    let anchor = panels.iter().find(|p| *p != panel).cloned();
    let before = panels.get(index + 1).cloned();
    Some(Location::new(anchor, DockPlacement::Tab { before }))
}

pub(super) fn first_panel<P>(node: &Node<P>) -> Option<&P> {
    match node {
        Node::Tabs { panels, .. } => panels.first(),
        Node::Stack { entries } => entries.first().map(|e| &e.panel),
        Node::Split { first, second, .. } => first_panel(first).or_else(|| first_panel(second)),
        Node::Dock { columns, .. } => columns.iter().flat_map(|c| c.groups.iter()).find_map(|g| g.panels.first()),
    }
}

pub(super) fn node_location<P: Clone + Eq>(node: &Node<P>, panel: &P) -> Option<Location<P>> {
    match node {
        Node::Tabs { panels, tabs_hidden, .. } => {
            let mut location = group_location(panels, panel)?;
            // A tree group's one state of its own: a location of a group that shows its tabs stays as it was saved before.
            location.group = tabs_hidden.then(|| GroupLocation::new(false, None, None).with_tabs_hidden(true));
            Some(location)
        }
        Node::Stack { entries } => {
            let entry = entries.iter().find(|e| &e.panel == panel)?;
            let panels: Vec<P> = entries.iter().map(|e| e.panel.clone()).collect();
            let mut location = group_location(&panels, panel)?;
            location.stack = Some((entry.open, entry.height));
            Some(location)
        }
        Node::Split { axis, size, first, second } => {
            let (mut location, sibling, is_first) = if let Some(location) = node_location(first, panel) {
                (location, second, true)
            } else {
                (node_location(second, panel)?, first, false)
            };
            if location.anchor.is_none()
                && let Some(anchor) = first_panel(sibling)
            {
                location.anchor = Some(anchor.clone());
                location.placement = DockPlacement::Split(match (*axis, is_first) {
                    (Axis::X, true) => DockSide::Start,
                    (Axis::X, false) => DockSide::End,
                    (Axis::Y, true) => DockSide::Top,
                    (Axis::Y, false) => DockSide::Bottom,
                });
                location.size = Some(*size);
                let mut members = Vec::new();
                node_members(sibling, &mut members);
                location.sibling = members.into_iter().cloned().collect();
            }
            Some(location)
        }
        Node::Dock { .. } => None,
    }
}

pub(super) fn restore_parent_size<P: Eq>(node: &mut Node<P>, panel: &P, size: SplitSize) -> bool {
    fn alone<P: Eq>(node: &Node<P>, panel: &P) -> bool {
        matches!(node, Node::Tabs { panels, .. } if panels.len() == 1 && panels.first() == Some(panel))
    }
    if let Node::Split { size: current, first, second, .. } = node {
        if alone(first, panel) || alone(second, panel) {
            *current = size;
            true
        } else {
            restore_parent_size(first, panel, size) || restore_parent_size(second, panel, size)
        }
    } else {
        false
    }
}

/// Hides the tab strip of the tree group that holds `panel` alone: the group a restore made for it. A group the panel
/// joined keeps its own strip.
pub(super) fn restore_tabs_hidden<P: Eq>(node: &mut Node<P>, panel: &P) {
    match node {
        Node::Tabs { panels, tabs_hidden, .. } if panels.len() == 1 && panels.first() == Some(panel) => *tabs_hidden = true,
        Node::Split { first, second, .. } => {
            restore_tabs_hidden(first, panel);
            restore_tabs_hidden(second, panel);
        }
        _ => {}
    }
}

pub(super) fn restore_stack_kind<P: Clone + Eq>(node: &mut Node<P>, panel: &P) {
    match node {
        Node::Tabs { panels, .. } if panels.len() == 1 && panels.first() == Some(panel) => {
            *node = Node::Stack { entries: vec![StackEntry { panel: panel.clone(), open: true, height: None }] };
        }
        Node::Split { first, second, .. } => {
            restore_stack_kind(first, panel);
            restore_stack_kind(second, panel);
        }
        _ => {}
    }
}

pub(super) fn node_members<'a, P>(node: &'a Node<P>, members: &mut Vec<&'a P>) {
    match node {
        Node::Tabs { panels, .. } => members.extend(panels),
        Node::Stack { entries } => members.extend(entries.iter().map(|e| &e.panel)),
        Node::Split { first, second, .. } => {
            node_members(first, members);
            node_members(second, members);
        }
        Node::Dock { columns, .. } => members.extend(columns.iter().flat_map(|c| c.groups.iter()).flat_map(|g| g.panels.iter())),
    }
}

pub(super) fn restore_around_subtree<P: Clone + Eq + Hash>(
    node: &mut Node<P>,
    panel: &P,
    members: &HashSet<&P>,
    zone: DockSide,
    size: SplitSize,
) -> bool {
    let mut actual = Vec::new();
    node_members(node, &mut actual);
    if actual.len() == members.len() && actual.iter().all(|p| members.contains(p)) {
        let new = Node::tabs(vec![panel.clone()], 0);
        let mut old = std::mem::replace(node, Node::tabs(Vec::new(), 0));
        let axis = if matches!(zone, DockSide::Top | DockSide::Bottom) { Axis::Y } else { Axis::X };
        open_beside(&mut old, axis);
        let (first, second) = if matches!(zone, DockSide::Start | DockSide::Top) { (new, old) } else { (old, new) };
        *node = Node::Split { axis, size, first: Box::new(first), second: Box::new(second) };
        true
    } else if let Node::Split { first, second, .. } = node {
        restore_around_subtree(first, panel, members, zone, size) || restore_around_subtree(second, panel, members, zone, size)
    } else {
        false
    }
}
