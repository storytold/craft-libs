//! Multi-window document host: the floating document windows Window › Arrange makes (Float in
//! Window, Float All, New Window for Document) and their return to tabs. Each window is a
//! [`Floating`](super::Floating) of the dock whose root holds a document group.

use std::hash::Hash;

use emath::{Rect, Vec2};

use super::{
    action::Action,
    arrange::{Arrangement, arrange_columns},
    layout::Layout,
};
use crate::placement::cascade_rects;

/// A document group: the documents in one tab strip, one of them shown.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(bound(deserialize = "D: serde::Deserialize<'de>"))]
#[non_exhaustive]
pub struct DocumentGroup<D> {
    /// Identifies the group; unique within its [`DocumentWindows`].
    pub id: u64,
    /// The documents in tab order.
    pub documents: Vec<D>,
    /// The selected document.
    pub shown: Option<D>,
}

/// The document windows of the app: the tabbed groups in the canvas area and the floating ones. Saved with each
/// window rect as `[x, y, width, height]`, as the dock layout saves its rects.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(bound(serialize = "D: serde::Serialize", deserialize = "D: serde::Deserialize<'de>"))]
#[non_exhaustive]
pub struct DocumentWindows<D> {
    /// The tab groups in the canvas area.
    pub docked: Vec<DocumentGroup<D>>,
    /// The floating groups, each with its window rect.
    #[serde(with = "floating_serde")]
    pub floating: Vec<(DocumentGroup<D>, Rect)>,
    /// The n-up, Tile All or Tile arrangement the document area shows: set by Window › Arrange, cleared by
    /// Consolidate and by floating a document.
    #[serde(default)]
    pub arrangement: Option<Arrangement>,
    /// How many panes each column shows, left to right, once a pane of the arrangement closed; empty while the
    /// arrangement's own cells show. `docked` then stands column by column.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    columns: Vec<usize>,
    /// The next group id to give out, so a closed window's id is not given out again.
    #[serde(default)]
    next_id: u64,
}

/// No windows. Written out so a document id type needs no `Default` of its own.
impl<D> Default for DocumentWindows<D> {
    fn default() -> Self {
        DocumentWindows { docked: Vec::new(), floating: Vec::new(), arrangement: None, columns: Vec::new(), next_id: 0 }
    }
}

/// The floating groups as `(group, [x, y, width, height])` pairs.
mod floating_serde {
    use emath::Rect;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::DocumentGroup;
    use crate::dock::rect_serde::{from_array, to_array};

    pub(super) fn serialize<D: Serialize, S: Serializer>(floating: &[(DocumentGroup<D>, Rect)], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(floating.iter().map(|(group, rect)| (group, to_array(*rect))))
    }

    pub(super) fn deserialize<'de, D: Deserialize<'de>, De: Deserializer<'de>>(deserializer: De) -> Result<Vec<(DocumentGroup<D>, Rect)>, De::Error> {
        let pairs = Vec::<(DocumentGroup<D>, [f32; 4])>::deserialize(deserializer)?;
        Ok(pairs.into_iter().map(|(group, rect)| (group, from_array(rect))).collect())
    }
}

impl<D> DocumentGroup<D> {
    /// A group with id `id` holding `documents`, none shown.
    pub fn new(id: u64, documents: Vec<D>) -> Self {
        Self { id, documents, shown: None }
    }
}

impl<D: Clone + Eq + Hash> DocumentWindows<D> {
    /// An id no group of `self` has.
    fn fresh_id(&mut self) -> u64 {
        let used = self.docked.iter().map(|g| g.id).chain(self.floating.iter().map(|(g, _)| g.id)).max().map_or(0, |id| id + 1);
        let id = self.next_id.max(used);
        self.next_id = id + 1;
        id
    }

    /// Every document in reading order: the docked groups, then the floating ones.
    fn documents(&self) -> impl Iterator<Item = &D> {
        self.docked.iter().map(|g| &g.documents).chain(self.floating.iter().map(|(g, _)| &g.documents)).flatten()
    }

    /// How many panes each column of the document area shows, left to right, once panes of the arrangement closed
    /// ([`close_empty_panes`](Self::close_empty_panes)): the docked groups then stand column by column. Empty while
    /// the arrangement's own cells show, and once a close leaves fewer than two docked groups, where one pane fills
    /// the area. A saved list with a 0 entry, or whose total is not the docked count, is
    /// not a column list: it counts as empty.
    pub fn columns(&self) -> &[usize] {
        let total = self.columns.iter().try_fold(0usize, |total, &panes| if panes == 0 { None } else { total.checked_add(panes) });
        if self.arrangement.is_some() && total == Some(self.docked.len()) { &self.columns } else { &[] }
    }

    /// The docked groups (their places in `docked`) in the columns the arrangement shows them in, left to right and
    /// each from the top. `None` with no arrangement or fewer than two docked groups: one pane fills the area.
    pub fn pane_columns(&self) -> Option<Vec<Vec<usize>>> {
        let count = self.docked.len();
        let arrangement = self.arrangement.filter(|_| count >= 2)?;
        let columns = self.columns();
        if !columns.is_empty() {
            let ends = columns.iter().scan(0, |end, panes| {
                *end += panes;
                Some(*end)
            });
            return Some(columns.iter().zip(ends).map(|(panes, end)| (end - panes..end).collect()).collect());
        }
        arrange_columns(arrangement, count)
    }

    /// Closes the docked groups that hold no document. The panes left keep their column and their order in it, a
    /// column with no pane left goes, and the arrangement stays ([`columns`](Self::columns) tells the new cells; it
    /// is empty when fewer than two panes are left). Groups the arrangement had no cell for become panes at the end of
    /// the last column.
    pub fn close_empty_panes(&mut self) {
        if self.docked.iter().all(|group| !group.documents.is_empty()) {
            return;
        }
        let shown = self.pane_columns();
        // The cells are the first groups, so their number is the place of the first group without one.
        let past_cells = shown.as_ref().map_or(usize::MAX, |columns| columns.iter().map(Vec::len).sum());
        let mut columns = shown.unwrap_or_default();
        for column in &mut columns {
            column.retain(|&pane| self.docked.get(pane).is_some_and(|group| !group.documents.is_empty()));
        }
        columns.retain(|column| !column.is_empty());
        // Groups past the arrangement's cells stood in no column: they join the last one, so the counts cover every group.
        let surplus: Vec<usize> =
            self.docked.iter().enumerate().skip(past_cells).filter(|(_, group)| !group.documents.is_empty()).map(|(pane, _)| pane).collect();
        match columns.last_mut() {
            Some(last) => last.extend(surplus),
            None if !surplus.is_empty() => columns.push(surplus),
            None => {}
        }
        let order: Vec<usize> = columns.iter().flatten().copied().collect();
        let mut panes: Vec<_> = self.docked.drain(..).enumerate().filter(|(_, group)| !group.documents.is_empty()).collect();
        panes.sort_by_key(|(pane, _)| order.iter().position(|at| at == pane).unwrap_or(usize::MAX));
        self.docked = panes.into_iter().map(|(_, group)| group).collect();
        self.columns = if self.docked.len() < 2 { Vec::new() } else { columns.iter().map(Vec::len).collect() };
    }

    /// Float `document` from its group into a new window at `rect`. A document alone in a
    /// floating window moves that window; one alone in a docked group leaves the group empty, and
    /// the group goes. `None` when no group holds `document`. Ends any n-up arrangement: the
    /// docked groups it laid out no longer match it.
    pub fn float(&mut self, document: &D, rect: Rect) -> Option<u64> {
        self.arrangement = None;
        self.columns.clear();
        if let Some((group, at)) = self.floating.iter_mut().find(|(g, _)| g.documents == std::slice::from_ref(document)) {
            *at = rect;
            return Some(group.id);
        }
        if let Some(i) = self.docked.iter().position(|g| g.documents.contains(document)) {
            take_document(&mut self.docked[i], document);
            if self.docked[i].documents.is_empty() {
                self.docked.remove(i);
            }
        } else {
            let (group, _) = self.floating.iter_mut().find(|(g, _)| g.documents.contains(document))?;
            take_document(group, document);
        }
        let id = self.fresh_id();
        self.floating.push((DocumentGroup { id, documents: vec![document.clone()], shown: Some(document.clone()) }, rect));
        Some(id)
    }

    /// Every document into its own floating window, cascaded from `area`'s top left. A floating
    /// window that already holds one document keeps its id. `step` is the cascade offset: the
    /// host passes the one cascade step of document windows.
    pub fn float_all(&mut self, area: Rect, size: Vec2, step: f32) {
        self.arrangement = None;
        self.columns.clear();
        let mut next = self.fresh_id();
        let kept: Vec<(u64, &D)> = self.floating.iter().filter(|(g, _)| g.documents.len() == 1).map(|(g, _)| (g.id, &g.documents[0])).collect();
        let mut entries: Vec<(u64, D)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for document in self.documents() {
            if !seen.insert(document) {
                continue;
            }
            let id = match kept.iter().find(|(_, d)| *d == document) {
                Some(&(id, _)) => id,
                None => loop {
                    let id = next;
                    next += 1;
                    if !kept.iter().any(|&(k, _)| k == id) {
                        break id;
                    }
                },
            };
            entries.push((id, document.clone()));
        }
        let rects = cascade_rects(area, size, entries.len(), step);
        self.docked.clear();
        self.floating = entries
            .into_iter()
            .zip(rects)
            .map(|((id, document), rect)| (DocumentGroup { id, documents: vec![document.clone()], shown: Some(document) }, rect))
            .collect();
        self.next_id = next;
    }

    /// Every document back into one docked group, the active one shown. A document in several
    /// windows appears once. Ends any n-up arrangement.
    pub fn consolidate(&mut self, active: Option<&D>) {
        let mut seen = std::collections::HashSet::new();
        let documents: Vec<D> = self.documents().filter(|d| seen.insert(*d)).cloned().collect();
        self.finish_consolidate(documents, active);
    }

    /// Join whole panes with the active pane first. Grids are read down each column; floating
    /// panes use the host's back-to-front order. Fall back to ordinary consolidation for custom
    /// splits, repeated documents, grouped floating tabs, mixtures of multiple docked and floating
    /// panes, or when the active document is missing or belongs to no pane.
    pub fn consolidate_in_pane_order(&mut self, active: Option<&D>) {
        let custom_split = self.docked.len() > 1 && self.arrangement.is_none();
        let mixed_layout = self.docked.len() > 1 && self.floating.len() > 1;
        let grouped_float = self.floating.iter().any(|(group, _)| group.documents.len() != 1);
        let mut seen = std::collections::HashSet::new();
        if custom_split || mixed_layout || grouped_float || !self.documents().all(|doc| seen.insert(doc)) {
            self.consolidate(active);
            return;
        }

        let columns = self.docked_columns();
        let docked = (0..columns).flat_map(|column| self.docked.iter().skip(column).step_by(columns));
        let mut panes: Vec<_> = docked.chain(self.floating.iter().map(|(group, _)| group)).collect();
        let Some(lead) = active.and_then(|doc| panes.iter().position(|group| group.documents.contains(doc))) else {
            self.consolidate(active);
            return;
        };
        let first = panes.remove(lead);
        let documents = std::iter::once(first).chain(panes).flat_map(|group| group.documents.iter().cloned()).collect();
        self.finish_consolidate(documents, active);
    }

    fn finish_consolidate(&mut self, documents: Vec<D>, active: Option<&D>) {
        self.arrangement = None;
        self.columns.clear();
        let first = self.docked.first().map(|g| (g.id, g.shown.clone()));
        let id = match &first {
            Some((id, _)) => *id,
            None => self.fresh_id(),
        };
        let shown = active
            .filter(|a| documents.contains(a))
            .cloned()
            .or_else(|| first.and_then(|(_, shown)| shown).filter(|s| documents.contains(s)))
            .or_else(|| documents.first().cloned());
        self.floating.clear();
        self.docked = if documents.is_empty() { Vec::new() } else { vec![DocumentGroup { id, documents, shown }] };
    }

    /// Split one tab strip for an n-up `arrangement` as the reference application does. The
    /// first group keeps the active document and every document not split out, in tab order,
    /// the active one shown; each other group takes one document from the end of the tab order,
    /// skipping the active one (the second group the last tab, the third the one before it).
    /// The groups are stored in the cells' reading order, and the split-out documents fill the
    /// cells of 4-up's and 6-up's grids column by column: with W1..W6 and W1 active, 6-up is
    /// \[W1\] W5 W3 over W6 W4 W2. The active document falls back to the strip's shown one, then
    /// its first. `false`, changing nothing, for any other arrangement, while documents stand in
    /// more than one docked group or any window floats (the caller splits those as before).
    pub fn split_out_from_end(&mut self, arrangement: Arrangement, active: Option<&D>) -> bool {
        let (n, columns) = match arrangement {
            Arrangement::TwoUpVertical | Arrangement::TwoUpHorizontal => (2, 1),
            Arrangement::ThreeUpVertical | Arrangement::ThreeUpHorizontal | Arrangement::ThreeUpStacked => (3, 1),
            Arrangement::FourUp => (4, 2),
            Arrangement::SixUp => (6, 3),
            _ => return false,
        };
        let mut strips = self.docked.iter().filter(|group| !group.documents.is_empty());
        let (Some(strip), None) = (strips.next(), strips.next()) else { return false };
        if !self.floating.is_empty() {
            return false;
        }
        let mut seen = std::collections::HashSet::new();
        let documents: Vec<D> = strip.documents.iter().filter(|document| seen.insert(*document)).cloned().collect();
        let lead = active
            .filter(|a| documents.contains(a))
            .or_else(|| strip.shown.as_ref().filter(|s| documents.contains(s)))
            .or(documents.first())
            .cloned();
        let (Some(lead), id) = (lead, strip.id) else { return false };
        let groups = n.min(documents.len());
        let split_out: Vec<D> = documents.iter().rev().filter(|document| **document != lead).take(groups - 1).cloned().collect();
        let kept: Vec<D> = documents.into_iter().filter(|document| !split_out.contains(document)).collect();
        // The cells in the order they are filled: down each column of a grid, left to right.
        let mut cells: Vec<usize> = (0..groups).collect();
        cells.sort_by_key(|&cell| (cell % columns, cell / columns));
        let mut contents: Vec<Vec<D>> = vec![Vec::new(); groups];
        for (cell, documents) in cells.into_iter().zip(std::iter::once(kept).chain(split_out.into_iter().map(|document| vec![document]))) {
            contents[cell] = documents;
        }
        let mut docked = Vec::with_capacity(groups);
        for documents in contents {
            let id = if docked.is_empty() { id } else { self.fresh_id_after(&docked) };
            let shown = if documents.contains(&lead) { Some(lead.clone()) } else { documents.first().cloned() };
            docked.push(DocumentGroup { id, documents, shown });
        }
        self.docked = docked;
        self.columns.clear();
        true
    }

    /// Split the docked documents into `n` groups for an n-up arrangement, in order. The first
    /// groups take the extra documents; with fewer documents than `n` there are fewer groups.
    pub fn split_into(&mut self, n: usize) {
        let documents: Vec<D> = self.docked.iter().flat_map(|g| g.documents.iter().cloned()).collect();
        if n == 0 || documents.is_empty() {
            return;
        }
        let shown: Vec<D> = self.docked.iter().filter_map(|g| g.shown.clone()).collect();
        let groups = n.min(documents.len());
        let (base, extra) = (documents.len() / groups, documents.len() % groups);
        let old_ids: Vec<u64> = self.docked.iter().map(|g| g.id).collect();
        let mut rest = documents.into_iter();
        let mut docked = Vec::with_capacity(groups);
        for i in 0..groups {
            let chunk: Vec<D> = rest.by_ref().take(base + usize::from(i < extra)).collect();
            let id = match old_ids.get(i) {
                Some(&id) => id,
                None => self.fresh_id_after(&docked),
            };
            let shown = shown.iter().find(|s| chunk.contains(s)).or(chunk.first()).cloned();
            docked.push(DocumentGroup { id, documents: chunk, shown });
        }
        self.docked = docked;
        self.columns.clear();
    }

    /// Keep whole panes where possible when regrouping for an n-up layout. The host supplies
    /// floating windows in back-to-front order and sets the arrangement after this succeeds.
    /// Returns false without editing when the layout or current panes need the legacy path:
    /// 3-up Horizontal and 3-up Stacked (not measured from split panes), custom splits, repeated
    /// documents, floating windows with tabs, several floating windows with several docked panes.
    pub fn split_into_in_pane_order(&mut self, arrangement: Arrangement, active: Option<&D>) -> bool {
        if matches!(arrangement, Arrangement::ThreeUpHorizontal | Arrangement::ThreeUpStacked) {
            return false;
        }
        let (Some(count), Some(active)) = (arrangement.group_count(0).filter(|count| *count > 1), active) else {
            return false;
        };
        let custom_split = self.docked.len() > 1 && self.arrangement.is_none();
        let mixed_layout = self.docked.len() > 1 && self.floating.len() > 1;
        let grouped_float = self.floating.iter().any(|(group, _)| group.documents.len() != 1);
        let has_empty_pane = self.docked.iter().any(|group| group.documents.is_empty());
        let mut seen = std::collections::HashSet::new();
        if custom_split
            || mixed_layout
            || grouped_float
            || has_empty_pane
            || !self.documents().all(|doc| seen.insert(doc))
            || seen.len() < count
            || !seen.contains(active)
        {
            return false;
        }

        self.transpose_panes(self.docked_columns());
        self.columns.clear();
        self.docked.extend(self.floating.drain(..).map(|(group, _)| group));
        if self.docked.len() > count
            && let Some(lead) = self.docked.iter().position(|group| group.documents.contains(active))
        {
            let mut first = self.docked.remove(lead);
            first.shown = Some(active.clone());
            let tail = self.docked.split_off(count - 1);
            first.documents.extend(tail.into_iter().flat_map(|group| group.documents));
            self.docked.insert(0, first);
        } else if self.docked.len() < count {
            if let Some(group) = self.docked.iter_mut().find(|group| group.documents.contains(active)) {
                group.shown = Some(active.clone());
            }
            self.split_tail_panes(count, active);
        }
        if matches!(arrangement, Arrangement::FourUp | Arrangement::SixUp) {
            // Dock storage remains in the row order used by arrange_rects.
            self.transpose_panes(2);
        }
        true
    }

    /// How many columns the docked panes are stored across in reading order: Tile stores its panes column by column
    /// already, as every layout does once a pane closed; the 4-up and 6-up grids store them row by row.
    fn docked_columns(&self) -> usize {
        match self.arrangement {
            _ if !self.columns().is_empty() => 1,
            Some(Arrangement::FourUp) => 2,
            Some(Arrangement::SixUp) => 3,
            _ => 1,
        }
    }

    fn transpose_panes(&mut self, stride: usize) {
        if stride > 1 {
            let mut panes: Vec<_> = self.docked.drain(..).enumerate().collect();
            panes.sort_unstable_by_key(|(i, _)| (i % stride, i / stride));
            self.docked.extend(panes.into_iter().map(|(_, group)| group));
        }
    }

    fn split_tail_panes(&mut self, count: usize, active: &D) {
        while self.docked.len() < count {
            let Some((group, tab)) = self.docked.iter_mut().rev().find_map(|group| {
                if group.documents.len() < 2 {
                    return None;
                }
                let tab = group.documents.iter().rposition(|doc| doc != active)?;
                Some((group, tab))
            }) else {
                break;
            };
            let document = group.documents.remove(tab);
            if group.shown.as_ref() == Some(&document) {
                group.shown = group.documents.last().cloned();
            }
            let id = self.fresh_id();
            self.docked.push(DocumentGroup { id, documents: vec![document.clone()], shown: Some(document) });
        }
    }

    /// An id no group of `self` and none of `building` has.
    fn fresh_id_after(&mut self, building: &[DocumentGroup<D>]) -> u64 {
        loop {
            let id = self.fresh_id();
            if !building.iter().any(|g| g.id == id) {
                return id;
            }
        }
    }

    /// A second view of `document`: the same document id in a new window; the app keeps one
    /// view state per (document, window).
    pub fn new_window_for(&mut self, document: &D, rect: Rect) -> u64 {
        let id = self.fresh_id();
        self.floating.push((DocumentGroup { id, documents: vec![document.clone()], shown: Some(document.clone()) }, rect));
        id
    }

    /// Closes floating window `id`. Its documents return to the first docked group, or to a new docked group when
    /// there is none; a document another group still holds (the window was a second view of it) stays only there.
    /// The id is not given out again. `false` when no floating window has `id`.
    pub fn close_window(&mut self, id: u64) -> bool {
        let Some(at) = self.floating.iter().position(|(g, _)| g.id == id) else { return false };
        let (group, _) = self.floating.remove(at);
        let returning: Vec<D> = group.documents.into_iter().filter(|d| !self.documents().any(|held| held == d)).collect();
        self.dock(returning, group.shown);
        true
    }

    /// Adds `document` to the first docked group, or to a new docked group when there is none. A document a group
    /// already holds stays where it is.
    pub fn add_document(&mut self, document: &D) {
        if !self.documents().any(|held| held == document) {
            self.dock(vec![document.clone()], None);
        }
    }

    /// Puts `documents` at the end of the first docked group, or into a new docked group showing `shown` (else the
    /// first of them) when there is none.
    fn dock(&mut self, documents: Vec<D>, shown: Option<D>) {
        if documents.is_empty() {
            return;
        }
        match self.docked.first_mut() {
            Some(first) => {
                if first.shown.is_none() {
                    first.shown = documents.first().cloned();
                }
                first.documents.extend(documents);
            }
            None => {
                let id = self.fresh_id();
                let shown = shown.filter(|s| documents.contains(s)).or_else(|| documents.first().cloned());
                self.docked.push(DocumentGroup { id, documents, shown });
            }
        }
    }

    /// The dock actions that put `self` into `layout`, for the dock to draw the windows. The
    /// dock holds the floating groups only, one panel (`panel_of(group id)`) each; the docked
    /// groups are drawn as tabs in the canvas
    /// area. A floating group whose panel is absent opens and floats, a docked one floats, one
    /// already floating moves when its rect differs; the panel of a docked group still in the
    /// layout closes.
    pub fn to_actions<P: Clone + Eq + Hash>(&self, layout: &Layout<P>, panel_of: impl Fn(u64) -> P) -> Vec<Action<P>> {
        let mut actions = Vec::new();
        for (group, rect) in &self.floating {
            let panel = panel_of(group.id);
            let rect = *rect;
            match layout.floating.iter().find(|w| w.contains(&panel)) {
                Some(window) if window.rect == rect => {}
                Some(_) => actions.push(Action::move_floating(panel, rect)),
                None => {
                    if !layout.contains(&panel) {
                        actions.push(Action::Open { panel: panel_of(group.id), anchor: None });
                    }
                    actions.push(Action::Float { panel, rect });
                }
            }
        }
        for group in &self.docked {
            let panel = panel_of(group.id);
            if layout.contains(&panel) {
                actions.push(Action::Close { panel });
            }
        }
        actions
    }
}

/// Removes one `document` from `group`; the shown one moves to its neighbour.
fn take_document<D: PartialEq + Clone>(group: &mut DocumentGroup<D>, document: &D) {
    let Some(at) = group.documents.iter().position(|d| d == document) else { return };
    group.documents.remove(at);
    if group.shown.as_ref() == Some(document) && !group.documents.contains(document) {
        group.shown = group.documents.get(at).or_else(|| group.documents.get(at.wrapping_sub(1))).cloned();
    }
}

#[cfg(test)]
mod tests {
    use emath::{Rect, pos2, vec2};

    use super::{Arrangement, DocumentGroup, DocumentWindows};

    fn rect() -> Rect {
        Rect::from_min_size(pos2(10.0, 20.0), vec2(200.0, 100.0))
    }

    #[test]
    fn closing_a_floating_window_docks_its_documents_and_its_id_is_not_given_out_again() {
        let mut windows = DocumentWindows::<u32>::default();
        windows.docked.push(DocumentGroup { id: 0, documents: vec![1, 2], shown: Some(1) });
        let floated = windows.float(&2, rect()).expect("document 2 floats");
        assert!(windows.close_window(floated));
        assert!(windows.floating.is_empty());
        assert_eq!(windows.docked[0].documents, vec![1, 2], "the document returns to the first docked group");
        assert!(!windows.close_window(floated), "the window is gone");
        assert_ne!(windows.new_window_for(&1, rect()), floated, "a later window takes a fresh id");

        let mut alone = DocumentWindows::<u32>::default();
        alone.docked.push(DocumentGroup::new(0, vec![3]));
        let only = alone.float(&3, rect()).expect("document 3 floats");
        assert!(alone.docked.is_empty());
        assert!(alone.close_window(only));
        assert_eq!((alone.docked.len(), alone.docked[0].documents.clone(), alone.docked[0].shown), (1, vec![3], Some(3)), "a new docked group");
        assert_ne!(alone.docked[0].id, only);
    }

    #[test]
    fn panes_left_after_a_close_keep_their_columns_and_join_in_that_order() {
        // 6-up in reading order: columns 1 over 4, 2 over 5, 3 over 6.
        let docked = (1..=6).map(|n| DocumentGroup { id: u64::from(n), documents: vec![n], shown: Some(n) }).collect();
        let mut windows = DocumentWindows::<u32> { docked, arrangement: Some(Arrangement::SixUp), ..DocumentWindows::default() };
        let close = |windows: &mut DocumentWindows<u32>, document: u32| {
            windows.docked.iter_mut().for_each(|group| group.documents.retain(|d| *d != document));
            windows.close_empty_panes();
        };
        let stored = |windows: &DocumentWindows<u32>| windows.docked.iter().flat_map(|g| g.documents.clone()).collect::<Vec<_>>();
        close(&mut windows, 2);
        assert_eq!((windows.columns(), stored(&windows)), (&[2, 1, 2][..], vec![1, 4, 5, 3, 6]));
        close(&mut windows, 5);
        assert_eq!((windows.columns(), stored(&windows)), (&[2, 2][..], vec![1, 4, 3, 6]), "an empty column goes");
        let mut joined = windows.clone();
        joined.consolidate_in_pane_order(Some(&3));
        assert_eq!(stored(&joined), [3, 1, 4, 6], "the active pane, then down each column");
        assert!(windows.split_into_in_pane_order(Arrangement::FourUp, Some(&3)));
        windows.arrangement = Some(Arrangement::FourUp);
        assert!(windows.columns().is_empty(), "a new arrangement shows its own cells");
        assert_eq!(stored(&windows), [1, 3, 4, 6], "the columns stay columns of the grid");
    }

    #[test]
    fn saved_columns_that_do_not_describe_the_docked_groups_are_ignored() {
        let docked = (1..=2).map(|n| DocumentGroup { id: u64::from(n), documents: vec![n], shown: Some(n) }).collect();
        let mut windows = DocumentWindows::<u32> { docked, arrangement: Some(Arrangement::TwoUpVertical), ..DocumentWindows::default() };
        windows.columns = vec![1, 1];
        assert_eq!(windows.columns(), [1, 1]);
        for corrupt in [vec![0, 2], vec![usize::MAX, 3], vec![2, 1]] {
            windows.columns = corrupt;
            assert!(windows.columns().is_empty());
            assert_eq!(windows.pane_columns(), Some(vec![vec![0], vec![1]]), "the arrangement's own cells show");
        }
    }

    #[test]
    fn groups_past_the_arrangements_cells_stand_in_no_column() {
        let docked = (1..=4).map(|n| DocumentGroup { id: u64::from(n), documents: vec![n], shown: Some(n) }).collect();
        let mut windows = DocumentWindows::<u32> { docked, arrangement: Some(Arrangement::TwoUpVertical), ..DocumentWindows::default() };
        assert_eq!(windows.pane_columns(), Some(vec![vec![0], vec![1]]));
        windows.arrangement = Some(Arrangement::ThreeUpStacked);
        assert_eq!(windows.pane_columns(), Some(vec![vec![0], vec![1, 2]]));
        windows.arrangement = Some(Arrangement::SixUp);
        assert_eq!(windows.pane_columns(), Some(vec![vec![0, 3], vec![1], vec![2]]));
    }

    #[test]
    fn groups_past_the_cells_join_the_last_column_when_a_pane_closes() {
        let restored = |arrangement: Arrangement, count: u32| {
            let docked = (1..=count).map(|n| DocumentGroup { id: u64::from(n), documents: vec![n], shown: Some(n) }).collect();
            DocumentWindows::<u32> { docked, arrangement: Some(arrangement), ..DocumentWindows::default() }
        };
        let left = |mut windows: DocumentWindows<u32>, closed: &[u32]| {
            windows.docked.iter_mut().for_each(|group| group.documents.retain(|d| !closed.contains(d)));
            windows.close_empty_panes();
            let documents: Vec<u32> = windows.docked.iter().flat_map(|g| g.documents.clone()).collect();
            (windows.columns().to_vec(), documents)
        };
        assert_eq!(left(restored(Arrangement::SixUp, 7), &[2]), (vec![2, 1, 3], vec![1, 4, 5, 3, 6, 7]), "the other panes keep their columns");
        assert_eq!(left(restored(Arrangement::SixUp, 7), &[7]), (vec![2, 2, 2], vec![1, 4, 2, 5, 3, 6]), "a closed group past the cells just goes");
        assert_eq!(left(restored(Arrangement::TwoUpVertical, 4), &[1, 2]), (vec![2], vec![3, 4]), "no cell is left");
    }

    #[test]
    fn saved_columns_with_a_zero_or_an_overflowing_total_are_not_columns() {
        let docked = (1..=3).map(|n| DocumentGroup { id: u64::from(n), documents: vec![n], shown: Some(n) }).collect();
        let windows = DocumentWindows::<u32> { docked, arrangement: Some(Arrangement::FourUp), ..DocumentWindows::default() };
        let read = |columns: serde_json::Value| {
            let mut saved = serde_json::to_value(&windows).unwrap();
            saved["columns"] = columns;
            serde_json::from_value::<DocumentWindows<u32>>(saved).unwrap()
        };
        assert_eq!(read(serde_json::json!([1, 2])).columns(), &[1, 2][..], "a list that adds up is kept");
        assert!(read(serde_json::json!([0, 3])).columns().is_empty(), "a 0 entry is refused");
        assert!(read(serde_json::json!([0, 1, 2])).columns().is_empty(), "a 0 entry is refused");
        assert!(read(serde_json::json!([usize::MAX, 4])).columns().is_empty(), "a total that overflows is refused");
        assert!(read(serde_json::json!([usize::MAX, 4])).pane_columns().is_some_and(|columns| columns.len() > 1));
    }

    #[test]
    fn the_windows_survive_a_save_with_their_rects_and_arrangement() {
        let mut windows = DocumentWindows::<u32>::default();
        windows.docked.push(DocumentGroup { id: 0, documents: vec![1, 2, 3], shown: Some(1) });
        windows.float(&3, rect());
        windows.split_into(2);
        windows.arrangement = Some(Arrangement::TwoUpVertical);
        let saved = serde_json::to_value(&windows).unwrap();
        assert_eq!(saved["floating"][0][1], serde_json::json!([10.0, 20.0, 200.0, 100.0]), "a window rect is saved as the dock saves rects");
        assert_eq!(saved["arrangement"], "twoUpVertical", "the arrangement is saved under its command name");
        let read: DocumentWindows<u32> = serde_json::from_value(saved).unwrap();
        assert_eq!(read, windows);
    }
}
