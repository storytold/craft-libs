//! The swatch library model: keys, state, groups and their editing.

use std::cell::{Cell, OnceCell};
use std::collections::{HashMap, HashSet};

use craft_behavior::{IconId, Mixed, Selection};
use craft_cms::convert::CmykConverter;
use craft_theme::Srgba;
use craft_ui::choice::SwatchFace;
use craft_ui::contract::{MemoKey, MemoProps, ReorderMove};
use craft_ui::patterns::presets::{PresetFns, PresetRow, PresetSource, PresetState, PresetWords, ThumbFn, ThumbInfo};
use craft_ui::primitives::{ContentPainterCx, IconSpec};
use craft_ui::runtime::env::Env;
use egui::Rect;
use std::collections::BTreeMap;

use super::{MAX_GROUPS, MAX_SWATCHES, SWATCH_ZOOM, SwatchesWords};
use crate::palette::{SwatchColor, SwatchEntry, SwatchGroup, SwatchPaint, SwatchReport};
use crate::ui::PickedColor;

/// What the browser names its rows by. Swatch names are unique across the library and group names among groups, so
/// both survive reordering.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum SwatchKey {
    /// A group, by name.
    Group(String),
    /// A swatch, by name.
    Swatch(String),
}

/// What the Swatches panel keeps between passes, owned by the host: the browser's view, the selected rows, the row to
/// rename in place next, and the notes of an export in flight.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SwatchesState {
    /// The browser's view settings: thumbnail size, open groups.
    pub browser: PresetState<SwatchKey>,
    /// The selected rows, with the lead.
    pub selection: Selection<SwatchKey>,
    /// A row to open the rename on in the next pass.
    pub rename: Option<SwatchKey>,
    /// The notes of the export whose file the host is writing.
    pub(super) export_notes: Option<SwatchReport>,
}

impl Default for SwatchesState {
    fn default() -> Self {
        let mut browser = PresetState::new();
        browser.zoom = SWATCH_ZOOM.default_value();
        SwatchesState { browser, selection: Selection::default(), rename: None, export_notes: None }
    }
}

/// The app's swatches: groups of named swatches, names unique across the library. Kept by the
/// app (a settings section or its presets store).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct SwatchLibrary {
    /// The groups, in display order.
    pub groups: Vec<SwatchGroup>,
}

impl Default for SwatchLibrary {
    /// The default swatches ([`default_swatches`](crate::palette::default_swatches)).
    fn default() -> Self {
        SwatchLibrary { groups: crate::palette::default_swatches() }
    }
}

/// Where a swatch is: its group's index and its index in the group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct SwatchAt {
    /// Index of the group.
    pub group: usize,
    /// Index of the swatch within its group.
    pub index: usize,
}

impl SwatchAt {
    /// The swatch at `index` of group `group`.
    pub const fn new(group: usize, index: usize) -> Self {
        SwatchAt { group, index }
    }
}

/// The swatch named `name` among `groups`.
pub(super) fn find_swatch(groups: &[SwatchGroup], name: &str) -> Option<SwatchAt> {
    groups.iter().enumerate().find_map(|(group, g)| {
        g.entries
            .iter()
            .position(|e| {
                name_reads::add(1);
                e.name == name
            })
            .map(|index| SwatchAt { group, index })
    })
}

/// The first name of `template` (numbered from 1) no swatch of `groups` has.
pub(super) fn free_name(groups: &[SwatchGroup], template: &str) -> String {
    let taken: HashSet<&str> = groups.iter().flat_map(|g| g.entries.iter().map(|e| e.name.as_str())).collect();
    (1..).map(|n| craft_i18n::fmt_plain(template, &[("n", &n.to_string())])).find(|name| !taken.contains(name.as_str())).unwrap_or_default()
}

/// `base`, or `base 1`, `base 2`… when a group of `groups` has it.
pub(super) fn unique_group_name(groups: &[SwatchGroup], base: &str) -> String {
    let taken = |n: &str| groups.iter().any(|g| g.name == n);
    if !taken(base) { base.to_owned() } else { (1..).map(|i| format!("{base} {i}")).find(|n| !taken(n)).unwrap_or_default() }
}

/// The index of the group `key` is, or is in.
pub(super) fn group_of(groups: &[SwatchGroup], key: &SwatchKey) -> Option<usize> {
    match key {
        SwatchKey::Swatch(name) => find_swatch(groups, name).map(|at| at.group),
        SwatchKey::Group(name) => find_group(groups, name),
    }
}

/// The index of the first group named `name`.
fn find_group(groups: &[SwatchGroup], name: &str) -> Option<usize> {
    groups.iter().position(|g| {
        name_reads::add(1);
        g.name == name
    })
}

/// Drops selected keys, the lead and the anchor that name no row. Reads each row's name at most once in library
/// order and stops reading each kind of name as soon as every wanted name of that kind is found.
pub(super) fn keep_live(groups: &[SwatchGroup], selection: &mut Selection<SwatchKey>) {
    let (swatches, group_names) = {
        let mut wanted_swatches = HashSet::new();
        let mut wanted_groups = HashSet::new();
        for key in selection.items.iter().chain(selection.lead.iter()).chain(selection.anchor.iter()) {
            match key {
                SwatchKey::Swatch(name) => wanted_swatches.insert(name.as_str()),
                SwatchKey::Group(name) => wanted_groups.insert(name.as_str()),
            };
        }
        if wanted_swatches.is_empty() && wanted_groups.is_empty() {
            return;
        }
        let single_swatch: Option<&str> = if wanted_swatches.len() == 1 { wanted_swatches.iter().next().copied() } else { None };
        let single_group: Option<&str> = if wanted_groups.len() == 1 { wanted_groups.iter().next().copied() } else { None };
        let mut swatches = HashSet::new();
        let mut group_names = HashSet::new();
        for group in groups {
            if wanted_swatches.is_empty() && wanted_groups.is_empty() {
                break;
            }
            if !wanted_groups.is_empty() {
                name_reads::add(1);
                if single_group == Some(group.name.as_str()) {
                    wanted_groups.clear();
                    group_names.insert(group.name.as_str());
                } else if single_group.is_none() && wanted_groups.remove(group.name.as_str()) {
                    group_names.insert(group.name.as_str());
                }
            }
            for entry in &group.entries {
                if wanted_swatches.is_empty() {
                    break;
                }
                name_reads::add(1);
                if single_swatch == Some(entry.name.as_str()) {
                    wanted_swatches.clear();
                    swatches.insert(entry.name.as_str());
                } else if single_swatch.is_none() && wanted_swatches.remove(entry.name.as_str()) {
                    swatches.insert(entry.name.as_str());
                }
            }
        }
        (swatches, group_names)
    };
    let live = |key: &SwatchKey| match key {
        SwatchKey::Swatch(name) => swatches.contains(name.as_str()),
        SwatchKey::Group(name) => group_names.contains(name.as_str()),
    };
    selection.items.retain(live);
    selection.lead = selection.lead.take().filter(live);
    selection.anchor = selection.anchor.take().filter(live);
}

/// Finds the rows of `groups` by name. The first lookup of each kind scans and stops at the row; a second lookup of
/// that kind reads every name of that kind once into a map, and later lookups read no names. A name that several
/// swatches or groups have finds the first, as [`find_swatch`] and [`group_of`] do.
pub(super) struct RowIndex<'a> {
    groups: &'a [SwatchGroup],
    group_view: GroupView<'a>,
    swatches: OnceCell<HashMap<&'a str, SwatchAt>>,
    group_names: OnceCell<HashMap<&'a str, usize>>,
    swatch_looked_up: Cell<bool>,
    group_looked_up: Cell<bool>,
}

impl<'a> RowIndex<'a> {
    /// An index of `groups`, which reads no names until the first lookup.
    pub(super) fn new(groups: &'a [SwatchGroup]) -> Self {
        RowIndex {
            groups,
            group_view: GroupView::Inline,
            swatches: OnceCell::new(),
            group_names: OnceCell::new(),
            swatch_looked_up: Cell::new(false),
            group_looked_up: Cell::new(false),
        }
    }

    /// The groups the index finds rows in.
    pub(super) fn groups(&self) -> &'a [SwatchGroup] {
        self.groups
    }

    pub(super) fn group_view(mut self, view: GroupView<'a>) -> Self {
        self.group_view = view;
        self
    }

    /// Whether the row belongs to the current navigation view.
    pub(super) fn in_view(&self, key: &SwatchKey) -> bool {
        match self.group_view {
            GroupView::Inline => true,
            GroupView::Folders => match key {
                SwatchKey::Group(_) => true,
                SwatchKey::Swatch(_) => self.group_of(key).is_some_and(|at| !has_header(&self.groups[at])),
            },
            GroupView::Contents(name) => matches!(key, SwatchKey::Swatch(_)) && self.group_of(key).is_some_and(|at| self.groups[at].name == name),
        }
    }

    /// Reorder positions count the full library, including the swatches behind a folder tile.
    pub(super) fn library_reorder(&self, mut edit: ReorderMove<SwatchKey>) -> ReorderMove<SwatchKey> {
        if self.group_view == GroupView::Inline {
            return edit;
        }
        let moved_groups: HashSet<_> = edit
            .keys
            .iter()
            .filter_map(|key| match key {
                SwatchKey::Group(name) => Some(name.as_str()),
                _ => None,
            })
            .collect();
        let moved_swatches: HashSet<_> = edit
            .keys
            .iter()
            .filter_map(|key| match key {
                SwatchKey::Swatch(name) => Some(name.as_str()),
                _ => None,
            })
            .collect();
        let mut to = edit.to;
        let mut full = 0;
        for group in self.groups {
            if moved_groups.contains(group.name.as_str()) {
                continue;
            }
            let entries = group.entries.iter().filter(|entry| !moved_swatches.contains(entry.name.as_str())).count();
            let header = usize::from(has_header(group));
            match self.group_view {
                GroupView::Folders if matches!(edit.key, SwatchKey::Swatch(_)) && header == 0 => {
                    full += to.min(entries);
                    edit.parent = Some(SwatchKey::Group(group.name.clone()));
                    break;
                }
                GroupView::Folders => {
                    let visible = if header == 1 { 1 } else { entries };
                    if to < visible {
                        full += to;
                        break;
                    }
                    to -= visible;
                }
                GroupView::Contents(open) if group.name == open => {
                    full += header + to.min(entries);
                    edit.parent = Some(SwatchKey::Group(group.name.clone()));
                    break;
                }
                _ => {}
            }
            full += header + entries;
        }
        edit.to = full;
        edit
    }

    /// The swatch named `name`.
    pub(super) fn swatch(&self, name: &str) -> Option<SwatchAt> {
        if !self.swatch_looked_up.replace(true) {
            return find_swatch(self.groups, name);
        }
        let swatches = self.swatches.get_or_init(|| {
            let mut swatches = HashMap::new();
            for (group, g) in self.groups.iter().enumerate() {
                name_reads::add(g.entries.len());
                for (index, e) in g.entries.iter().enumerate() {
                    swatches.entry(e.name.as_str()).or_insert(SwatchAt { group, index });
                }
            }
            swatches
        });
        swatches.get(name).copied()
    }

    /// The index of the group named `name`.
    pub(super) fn group(&self, name: &str) -> Option<usize> {
        if !self.group_looked_up.replace(true) {
            return find_group(self.groups, name);
        }
        let group_names = self.group_names.get_or_init(|| {
            name_reads::add(self.groups.len());
            let mut group_names = HashMap::with_capacity(self.groups.len());
            for (index, g) in self.groups.iter().enumerate() {
                group_names.entry(g.name.as_str()).or_insert(index);
            }
            group_names
        });
        group_names.get(name).copied()
    }

    /// The index of the group `key` is, or is in.
    pub(super) fn group_of(&self, key: &SwatchKey) -> Option<usize> {
        match key {
            SwatchKey::Swatch(name) => self.swatch(name).map(|at| at.group),
            SwatchKey::Group(name) => self.group(name),
        }
    }

    /// Whether `key` names a row.
    pub(super) fn has(&self, key: &SwatchKey) -> bool {
        self.group_of(key).is_some()
    }
}

/// Counts the names that swatch and group lookups compare or read, in test builds.
#[cfg(test)]
pub(crate) mod name_reads {
    use std::cell::Cell;

    thread_local! {
        static READS: Cell<usize> = const { Cell::new(0) };
    }

    pub(crate) fn add(n: usize) {
        READS.with(|reads| reads.set(reads.get() + n));
    }

    /// The names read since the last call; counting starts again from zero.
    pub(crate) fn take() -> usize {
        READS.with(|reads| reads.replace(0))
    }
}

#[cfg(not(test))]
mod name_reads {
    #[inline(always)]
    pub(super) fn add(_: usize) {}
}

/// Whether the groups hold the most swatches a library may.
pub(super) fn swatches_full(groups: &[SwatchGroup]) -> bool {
    groups.iter().map(|g| g.entries.len()).sum::<usize>() >= MAX_SWATCHES
}

/// The name the swatch at `at` takes when renamed to `text`; `None` when `at` names nothing, the name is empty or
/// another swatch has it.
pub(super) fn swatch_rename(groups: &[SwatchGroup], at: SwatchAt, text: &str) -> Option<String> {
    let name = text.trim();
    groups.get(at.group)?.entries.get(at.index)?;
    (!name.is_empty() && find_swatch(groups, name).is_none_or(|other| other == at)).then(|| name.to_owned())
}

/// The name group `index` takes when renamed to `text`; `None` when there is no such group, the name is empty or
/// another group has it.
pub(super) fn group_rename(groups: &[SwatchGroup], index: usize, text: &str) -> Option<String> {
    let name = text.trim();
    groups.get(index)?;
    (!name.is_empty() && !groups.iter().enumerate().any(|(i, g)| i != index && g.name == name)).then(|| name.to_owned())
}

/// Whether the browser shows a header row for `group`: every group but the one with an empty name, which holds the
/// swatches outside every group.
fn has_header(group: &SwatchGroup) -> bool {
    !group.name.is_empty()
}

/// The flat rows of the browser: each group's header (none for the swatches outside every group), then its swatches.
fn flat<'a>(groups: impl IntoIterator<Item = &'a SwatchGroup>) -> Vec<SwatchKey> {
    let mut rows = Vec::new();
    for group in groups {
        if has_header(group) {
            rows.push(SwatchKey::Group(group.name.clone()));
        }
        rows.extend(group.entries.iter().map(|e| SwatchKey::Swatch(e.name.clone())));
    }
    rows
}

/// The names a reorder moves, read once into a set.
fn name_set<'a>(names: &[&'a str]) -> HashSet<&'a str> {
    name_reads::add(names.len());
    names.iter().copied().collect()
}

/// Whether `name` is one of the names in `set`.
fn in_set(set: &HashSet<&str>, name: &str) -> bool {
    name_reads::add(1);
    set.contains(name)
}

/// The group and the slot the swatches named in `names` land in when dropped at flat row `to` (counted over the rows
/// that remain once they are out). The slot counts the entries that stay, so it survives taking the moved ones out.
fn resolve_move(groups: &[SwatchGroup], names: &HashSet<&str>, to: usize, parent: Option<&SwatchKey>) -> Option<(usize, usize)> {
    let moved = |e: &SwatchEntry| in_set(names, &e.name);
    let remaining: Vec<SwatchKey> = flat(groups).into_iter().filter(|k| !matches!(k, SwatchKey::Swatch(n) if in_set(names, n))).collect();
    let before = &remaining[..to.min(remaining.len())];
    let (group, slot) = match before.last() {
        Some(SwatchKey::Swatch(n)) => {
            let at = find_swatch(groups, n)?;
            let slot = groups[at.group].entries[..=at.index].iter().filter(|e| !moved(e)).count();
            match parent {
                Some(SwatchKey::Group(g)) if groups[at.group].name != *g => (groups.iter().position(|x| x.name == *g)?, 0),
                _ => (at.group, slot),
            }
        }
        Some(SwatchKey::Group(g)) => (groups.iter().position(|x| x.name == *g)?, 0),
        None => (0, 0),
    };
    (group < groups.len()).then_some((group, slot))
}

/// The slot the groups named in `names` land in when dropped at flat row `to`, counted in the groups that stay: each
/// staying group whose first row (its header, or its first swatch when it has none) is above `to`. Groups never land
/// above the swatches outside every group when those come first.
fn group_slot(groups: &[SwatchGroup], names: &HashSet<&str>, to: usize) -> usize {
    let mut row = 0;
    let mut slot = 0;
    let mut staying = groups.iter().filter(|g| !in_set(names, &g.name)).peekable();
    let floor = usize::from(staying.peek().is_some_and(|g| !has_header(g)));
    for group in staying {
        if row < to {
            slot += 1;
        }
        row += usize::from(has_header(group)) + group.entries.len();
    }
    slot.max(floor)
}

/// The `at` of each edit that moves `moved` (in library order, named in `names`) one by one within `order`, so that
/// they end up together at `slot` among the names that stay. Edits run in turn: the first lands right after the
/// `slot`th staying name (at the end when fewer names stay), and each later one right after the one before it. Each
/// index counts the staying names and the placed ones above it, and the moved names of `order` still waiting above
/// it. Names are unique, as in the library.
fn move_slots(order: &[&str], moved: &[&str], names: &HashSet<&str>, slot: usize) -> Vec<usize> {
    let mut slot = slot;
    let mut anchor = 0;
    if slot > 0 {
        let mut staying = 0;
        anchor = order.len();
        for (index, name) in order.iter().enumerate() {
            if !in_set(names, name) {
                staying += 1;
                if staying == slot {
                    anchor = index + 1;
                    break;
                }
            }
        }
        slot = slot.min(staying);
    }
    let above: HashSet<&str> = order[..anchor].iter().copied().filter(|name| in_set(names, name)).collect();
    let mut waiting = moved.iter().filter(|name| in_set(&above, name)).count();
    moved
        .iter()
        .enumerate()
        .map(|(i, name)| {
            if in_set(&above, name) {
                waiting -= 1;
            }
            slot + i + waiting
        })
        .collect()
}

/// The edits a reorder of the browser makes, one per moved swatch or group in library order; each `at` counts the
/// edits before it, so the host keeps their order. Anything the library cannot do gives none.
pub(super) fn reorder_edits(groups: &[SwatchGroup], mv: &ReorderMove<SwatchKey>) -> Vec<SwatchEdit> {
    if mv.copy {
        return Vec::new();
    }
    let swatches: Option<Vec<&str>> = mv.keys.iter().map(|k| if let SwatchKey::Swatch(n) = k { Some(n.as_str()) } else { None }).collect();
    let group_names: Option<Vec<&str>> = mv.keys.iter().map(|k| if let SwatchKey::Group(n) = k { Some(n.as_str()) } else { None }).collect();
    if let Some(names) = swatches {
        let names = name_set(&names);
        let Some((group, slot)) = resolve_move(groups, &names, mv.to, mv.parent.as_ref()) else { return Vec::new() };
        let target = &groups[group];
        let order: Vec<&str> = target.entries.iter().map(|e| e.name.as_str()).collect();
        let moved: Vec<&str> = groups.iter().flat_map(|g| g.entries.iter()).map(|e| e.name.as_str()).filter(|n| in_set(&names, n)).collect();
        return move_slots(&order, &moved, &names, slot)
            .into_iter()
            .zip(&moved)
            .map(|(at, name)| SwatchEdit::MoveTo { swatch: (*name).to_owned(), group: target.name.clone(), at })
            .collect();
    }
    let Some(names) = group_names else { return Vec::new() };
    let names = name_set(&names);
    let slot = group_slot(groups, &names, mv.to);
    let order: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
    let moved: Vec<&str> = order.iter().copied().filter(|n| in_set(&names, n)).collect();
    move_slots(&order, &moved, &names, slot)
        .into_iter()
        .zip(&moved)
        .map(|(to, name)| SwatchEdit::MoveGroup { group: (*name).to_owned(), to })
        .collect()
}

impl SwatchLibrary {
    /// A library of `groups`.
    pub fn new(groups: Vec<SwatchGroup>) -> Self {
        SwatchLibrary { groups }
    }

    /// Every swatch, in order.
    pub fn total(&self) -> usize {
        self.groups.iter().map(|g| g.entries.len()).sum()
    }

    /// The swatch named `name`.
    pub fn find(&self, name: &str) -> Option<SwatchAt> {
        find_swatch(&self.groups, name)
    }

    /// The swatch at `at`, or `None` when out of range.
    pub fn get(&self, at: SwatchAt) -> Option<&SwatchEntry> {
        self.groups.get(at.group)?.entries.get(at.index)
    }

    /// Adds `color` to group `group` (the first group when `None`, a new "Swatches" group when
    /// the library is empty) under a free name ("Color Swatch N" when `name` is `None` or taken);
    /// where it went, or `None` when the library holds [`MAX_SWATCHES`].
    // pc: crates/engine/src/cmd/swatch_cmds.rs:150-171 (`swatches.add`: the cap, the name, group 0).
    pub fn add(&mut self, color: SwatchColor, name: Option<&str>, group: Option<usize>) -> Option<SwatchAt> {
        self.add_entry(color.into(), name, group)
    }

    /// [`add`](Self::add) for any paint.
    fn add_entry(&mut self, paint: SwatchPaint, name: Option<&str>, group: Option<usize>) -> Option<SwatchAt> {
        if swatches_full(&self.groups) {
            return None;
        }
        let name = name
            .map(str::trim)
            .filter(|n| !n.is_empty() && self.find(n).is_none())
            .map_or_else(|| free_name(&self.groups, SwatchesWords::default().swatch_n.as_str()), str::to_owned);
        if self.groups.is_empty() {
            self.groups.push(SwatchGroup { name: "Swatches".to_owned(), entries: Vec::new() });
        }
        let group = group.unwrap_or(0).min(self.groups.len() - 1);
        let entries = &mut self.groups[group].entries;
        entries.push(SwatchEntry::with_paint(name, paint));
        Some(SwatchAt { group, index: entries.len() - 1 })
    }

    /// Add to Swatches from the picker: in the model the user typed (CMYK inks or Lab values the
    /// picker kept), else RGB; `None` when the library is full.
    // pc: crates/ui-egui/src/panels/swatches_ui.rs:260 `add_from_picker`.
    pub fn add_picked(&mut self, picked: &PickedColor) -> Option<SwatchAt> {
        let color = match picked.model {
            Some(m) if m.model == "cmyk" => SwatchColor::Cmyk([0, 1, 2, 3].map(|i| (m.values[i] / 100.0).clamp(0.0, 1.0))),
            Some(m) if m.model == "lab" => SwatchColor::Lab([m.values[0], m.values[1], m.values[2]]),
            _ => SwatchColor::Rgb(picked.color.to_rgb_array().map(|v| v.clamp(0.0, 1.0))),
        };
        self.add(color, None, None)
    }

    /// Renames a swatch; `false` when the name is empty or taken.
    pub fn rename(&mut self, at: SwatchAt, name: &str) -> bool {
        let Some(name) = swatch_rename(&self.groups, at, name) else { return false };
        self.groups[at.group].entries[at.index].name = name;
        true
    }

    /// Removes and returns the swatch at `at`, or `None` when out of range.
    pub fn remove(&mut self, at: SwatchAt) -> Option<SwatchEntry> {
        let entries = &mut self.groups.get_mut(at.group)?.entries;
        (at.index < entries.len()).then(|| entries.remove(at.index))
    }

    /// Moves a swatch to the end of group `to`.
    pub fn move_to(&mut self, at: SwatchAt, to: usize) {
        if to >= self.groups.len() {
            return;
        }
        if let Some(entry) = self.remove(at) {
            self.groups[to].entries.push(entry);
        }
    }

    /// Adds an empty group named `name` (made unique); its index, or `None` when the library
    /// holds [`MAX_GROUPS`].
    pub fn new_group(&mut self, name: &str) -> Option<usize> {
        if self.groups.len() >= MAX_GROUPS {
            return None;
        }
        let name = unique_group_name(&self.groups, name.trim());
        self.groups.push(SwatchGroup { name, entries: Vec::new() });
        Some(self.groups.len() - 1)
    }

    /// Renames a group; `false` when the name is empty or another group has it.
    fn rename_group(&mut self, group: usize, name: &str) -> bool {
        let Some(name) = group_rename(&self.groups, group, name) else { return false };
        self.groups[group].name = name;
        true
    }

    /// Appends the groups read from a file (names made unique), or replaces the library with
    /// them.
    // pc: crates/ui-egui/src/panels/swatches_ui.rs:155 `import_bytes` (`mode: append | replace`).
    pub fn import(&mut self, groups: Vec<SwatchGroup>, replace: bool) {
        if replace {
            self.groups.clear();
        }
        let mut taken: HashSet<String> = self.groups.iter().flat_map(|g| g.entries.iter().map(|e| e.name.clone())).collect();
        let mut group_taken: HashSet<String> = self.groups.iter().map(|g| g.name.clone()).collect();
        for mut group in groups {
            if group_taken.contains(&group.name) {
                group.name = (1..).map(|i| format!("{} {i}", group.name)).find(|n| !group_taken.contains(n)).unwrap_or_default();
            }
            group_taken.insert(group.name.clone());
            for entry in &mut group.entries {
                if taken.contains(&entry.name) {
                    entry.name = (2..).map(|i| format!("{} {i}", entry.name)).find(|n| !taken.contains(n)).unwrap_or_default();
                }
                taken.insert(entry.name.clone());
            }
            self.groups.push(group);
        }
    }

    /// Applies a reorder of the browser: swatches go into a group at a place, or groups to a place among the
    /// groups. `to` counts in the flat rows (a header, then its swatches; no header for the group with an empty
    /// name) that remain once the moved ones are taken out. Anything else leaves the library as it is.
    pub fn apply_reorder(&mut self, mv: &ReorderMove<SwatchKey>) -> bool {
        if mv.copy {
            return false;
        }
        let swatches: Option<Vec<&str>> = mv.keys.iter().map(|k| if let SwatchKey::Swatch(n) = k { Some(n.as_str()) } else { None }).collect();
        let groups: Option<Vec<&str>> = mv.keys.iter().map(|k| if let SwatchKey::Group(n) = k { Some(n.as_str()) } else { None }).collect();
        if let Some(names) = swatches {
            return self.move_swatches(&name_set(&names), mv.to, mv.parent.as_ref());
        }
        groups.is_some_and(|names| self.move_groups(&name_set(&names), mv.to))
    }

    fn move_swatches(&mut self, names: &HashSet<&str>, to: usize, parent: Option<&SwatchKey>) -> bool {
        let Some((group, slot)) = resolve_move(&self.groups, names, to, parent) else { return false };
        let taken: Vec<_> = self.groups.iter_mut().flat_map(|g| g.entries.extract_if(.., |e| in_set(names, &e.name))).collect();
        if taken.is_empty() {
            return false;
        }
        let entries = &mut self.groups[group].entries;
        let slot = slot.min(entries.len());
        entries.splice(slot..slot, taken);
        true
    }

    fn move_groups(&mut self, names: &HashSet<&str>, to: usize) -> bool {
        let slot = group_slot(&self.groups, names, to);
        let taken: Vec<_> = self.groups.extract_if(.., |g| in_set(names, &g.name)).collect();
        if taken.is_empty() {
            return false;
        }
        let slot = slot.min(self.groups.len());
        self.groups.splice(slot..slot, taken);
        true
    }
}

/// A swatch's value in its own model, for the tooltip and a screen reader.
pub(super) fn value_text(color: &SwatchColor, book: &str) -> String {
    let pct = |v: f32| (v * 100.0).round();
    match *color {
        SwatchColor::Rgb(v) => {
            let [r, g, b] = v.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
            format!("#{r:02x}{g:02x}{b:02x}")
        }
        SwatchColor::Hsb([h, s, b]) => format!("H {} S {}% B {}%", h.round(), pct(s), pct(b)),
        SwatchColor::Cmyk([c, m, y, k]) => format!("C {}% M {}% Y {}% K {}%", pct(c), pct(m), pct(y), pct(k)),
        SwatchColor::Lab([l, a, b]) => format!("L {} a {} b {}", l.round(), a.round(), b.round()),
        SwatchColor::Gray(k) => format!("K {}%", pct(k)),
        SwatchColor::Book { .. } => book.to_owned(),
    }
}

/// One resolved edit of the swatch library for the host to run.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum SwatchEdit {
    /// Adds `paint` named `name` to `group`, or the first group.
    #[non_exhaustive]
    Add {
        /// The group's name, `None` for the first group.
        group: Option<String>,
        /// The new swatch's name.
        name: String,
        /// What the new swatch holds.
        paint: SwatchPaint,
    },
    /// Adds an empty group.
    #[non_exhaustive]
    NewGroup {
        /// The new group's name.
        name: String,
    },
    /// Renames a swatch.
    #[non_exhaustive]
    Rename {
        /// The swatch's current name.
        swatch: String,
        /// Its new name.
        name: String,
    },
    /// Renames a group.
    #[non_exhaustive]
    RenameGroup {
        /// The group's current name.
        group: String,
        /// Its new name.
        name: String,
    },
    /// Deletes a swatch.
    #[non_exhaustive]
    Delete {
        /// The swatch's name.
        swatch: String,
    },
    /// Deletes a group with its swatches.
    #[non_exhaustive]
    DeleteGroup {
        /// The group's name.
        group: String,
    },
    /// Moves a swatch.
    #[non_exhaustive]
    MoveTo {
        /// The swatch's name.
        swatch: String,
        /// The group it goes to.
        group: String,
        /// Its index in `group` once it is taken out: the group's length for a drop on its header.
        at: usize,
    },
    /// Moves a group.
    #[non_exhaustive]
    MoveGroup {
        /// The group's name.
        group: String,
        /// The group's new index.
        to: usize,
    },
    /// Moves several swatches or groups together in browser order.
    Reorder(ReorderMove<SwatchKey>),
    /// Puts the default swatches back.
    Reset,
    /// Imports `groups`, replacing the library when `replace`.
    #[non_exhaustive]
    Import {
        /// The groups the file holds.
        groups: Vec<SwatchGroup>,
        /// Whether they replace the library.
        replace: bool,
    },
}

impl SwatchEdit {
    /// Adds `paint` named `name` to `group`, or the first group.
    pub fn add(group: Option<String>, name: String, paint: impl Into<SwatchPaint>) -> Self {
        SwatchEdit::Add { group, name, paint: paint.into() }
    }

    /// Deletes the swatch named `swatch`.
    pub fn delete(swatch: String) -> Self {
        SwatchEdit::Delete { swatch }
    }

    /// Moves the group named `group` to position `to`.
    pub fn move_group(group: String, to: usize) -> Self {
        SwatchEdit::MoveGroup { group, to }
    }
}

impl SwatchLibrary {
    /// Runs `edit` on the library: the in-memory host's path (stories, tests). False when the edit names nothing in the
    /// library.
    pub fn apply(&mut self, edit: &SwatchEdit) -> bool {
        match edit {
            SwatchEdit::Add { group, name, paint } => {
                let group = match group {
                    Some(g) => match self.groups.iter().position(|x| x.name == *g) {
                        Some(index) => Some(index),
                        None => return false,
                    },
                    None => None,
                };
                self.add_entry(paint.clone(), Some(name), group).is_some()
            }
            SwatchEdit::NewGroup { name } => self.new_group(name).is_some(),
            SwatchEdit::Rename { swatch, name } => self.find(swatch).is_some_and(|at| self.rename(at, name)),
            SwatchEdit::RenameGroup { group, name } => match self.groups.iter().position(|g| g.name == *group) {
                Some(index) => self.rename_group(index, name),
                None => false,
            },
            SwatchEdit::Delete { swatch } => match self.find(swatch) {
                Some(at) => self.remove(at).is_some(),
                None => false,
            },
            SwatchEdit::DeleteGroup { group } => match self.groups.iter().position(|g| g.name == *group) {
                Some(index) => {
                    self.groups.remove(index);
                    true
                }
                None => false,
            },
            SwatchEdit::MoveTo { swatch, group, at } => {
                let (Some(from), Some(to)) = (self.find(swatch), self.groups.iter().position(|g| g.name == *group)) else {
                    return false;
                };
                let Some(entry) = self.remove(from) else { return false };
                let entries = &mut self.groups[to].entries;
                let slot = (*at).min(entries.len());
                entries.insert(slot, entry);
                true
            }
            SwatchEdit::MoveGroup { group, to } => {
                let Some(from) = self.groups.iter().position(|g| g.name == *group) else { return false };
                let moved = self.groups.remove(from);
                let slot = (*to).min(self.groups.len());
                self.groups.insert(slot, moved);
                true
            }
            SwatchEdit::Reorder(mv) => self.apply_reorder(mv),
            SwatchEdit::Reset => {
                self.groups = crate::palette::default_swatches();
                true
            }
            SwatchEdit::Import { groups, replace } => {
                self.import(groups.clone(), *replace);
                true
            }
        }
    }
}

/// A host's thumbnail painter over its own inputs, as `PresetFns::thumb` takes one: `key` holds the inputs and the
/// `fn`, so the swatch list keys on what the painter reads.
#[derive(craft_ui::contract::MemoProps)]
pub(super) struct HostThumb<'a> {
    key: u128,
    #[memo_props(covered_by = "key", reason = "the painter runs the host's `fn` over the host's inputs, and `key` holds both")]
    paint: Box<PaintThumb<'a>>,
}

/// The painter a [`HostThumb`] holds: the host's `fn` over its inputs.
type PaintThumb<'a> = dyn Fn(&ContentPainterCx<'_>, Rect, ThumbInfo<'_, SwatchKey>) + Send + 'a;

impl<'a> HostThumb<'a> {
    /// `paint` over `inputs`.
    pub(super) fn new<I: MemoProps + Send + 'a>(inputs: I, paint: ThumbFn<I, SwatchKey>) -> Self {
        let key = MemoKey::of(&(&inputs, paint as usize));
        HostThumb {
            key,
            paint: Box::new(move |cx: &ContentPainterCx<'_>, rect: Rect, info: ThumbInfo<'_, SwatchKey>| paint(&inputs, cx, rect, info)),
        }
    }
}

/// How the swatch list presents named groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui::contract::MemoProps)]
pub(super) enum GroupView<'a> {
    Inline,
    Folders,
    Contents(&'a str),
}

/// The swatch list's groups and whether it includes None swatches, its colors and trailing icons by name,
/// and the host's thumbnail painter. A None swatch uses the No Color face with the default painter.
#[derive(craft_ui::contract::MemoProps)]
struct SwatchInputs<'a> {
    groups: &'a [SwatchGroup],
    drawn: BTreeMap<&'a str, Option<Srgba>>,
    icons: BTreeMap<&'a str, Vec<(IconSpec<'static>, String)>>,
    host: Option<HostThumb<'a>>,
    group_view: GroupView<'a>,
    include_none: bool,
    labels: Option<&'a BTreeMap<SwatchKey, String>>,
}

/// The presets of the swatch list: each group at depth 0 with its count, each swatch at depth 1 with "name, value" as
/// its tooltip and accessible name. A color swatch uses its color through `cmyk`, a None swatch uses the No Color
/// face and "name, No Color", and a gradient or pattern swatch uses its name alone.
pub fn swatch_source<'a>(groups: &'a [SwatchGroup], cmyk: &CmykConverter) -> PresetSource<'a, SwatchKey> {
    swatch_source_with_none(groups, cmyk, true)
}

/// [`swatch_source`] that leaves None swatches out when `include_none` is off, for a paint chip without No Color.
pub(in crate::ui) fn swatch_source_with_none<'a>(groups: &'a [SwatchGroup], cmyk: &CmykConverter, include_none: bool) -> PresetSource<'a, SwatchKey> {
    panel_source(groups, cmyk, BTreeMap::new(), None, GroupView::Inline, include_none, None)
}

/// The entries of `group` the list shows: every entry, or every entry but the None swatches when `include_none` is off.
pub(in crate::ui) fn visible_entries(group: &SwatchGroup, include_none: bool) -> impl Iterator<Item = &SwatchEntry> + Clone {
    group.entries.iter().filter(move |entry| include_none || !matches!(entry.paint, SwatchPaint::None))
}

/// [`swatch_source`] with `icons` trailing the swatch rows they name and the `host` painter, if any, painting every
/// swatch.
pub(super) fn panel_source<'a>(
    groups: &'a [SwatchGroup],
    cmyk: &CmykConverter,
    icons: BTreeMap<&'a str, Vec<(IconSpec<'static>, String)>>,
    host: Option<HostThumb<'a>>,
    group_view: GroupView<'a>,
    include_none: bool,
    labels: Option<&'a BTreeMap<SwatchKey, String>>,
) -> PresetSource<'a, SwatchKey> {
    let drawn = if host.is_some() {
        BTreeMap::new()
    } else {
        groups
            .iter()
            .flat_map(|group| visible_entries(group, include_none))
            .filter_map(|e| match (&e.paint, e.color()) {
                (SwatchPaint::None, _) => Some((e.name.as_str(), None)),
                (_, color) => color.map(|color| (e.name.as_str(), Some(color.to_srgb(cmyk)))),
            })
            .collect()
    };
    let fns = PresetFns::new(source_rows).thumb(paint_swatch).accepts(|inputs, drag, over, _| {
        let groups = matches!(drag.grabbed, SwatchKey::Group(_));
        // Moving swatches within the root only changes the ungrouped rows. The host's onto
        // drop handles a swatch placed over a folder.
        let over_folder = inputs.group_view == GroupView::Folders && matches!(over, Some(SwatchKey::Group(_)));
        (groups || !over_folder) && drag.keys.iter().all(|key| matches!(key, SwatchKey::Group(_)) == groups)
    });
    PresetSource::new(SwatchInputs { groups, drawn, icons, host, group_view, include_none, labels }, fns)
}

fn source_rows(inputs: &SwatchInputs<'_>, env: &Env) -> Vec<PresetRow<SwatchKey>> {
    let words = env.words::<SwatchesWords>();
    let mut rows = match inputs.group_view {
        GroupView::Inline => inline_rows(inputs.groups, &words, inputs.include_none, inputs.labels),
        GroupView::Contents(open) => inputs
            .groups
            .iter()
            .filter(|g| g.name == open)
            .flat_map(|g| group_swatch_rows(g, &words, 0, inputs.include_none, inputs.labels))
            .collect(),
        GroupView::Folders => {
            let preset = env.words::<PresetWords>();
            let format = env.format();
            let mut rows = Vec::new();
            for group in inputs.groups {
                let entries = visible_entries(group, inputs.include_none);
                if has_header(group) {
                    let len = if inputs.include_none { group.entries.len() } else { entries.clone().count() } as u64;
                    let count = preset.group_count.text(len, &format.integer(len));
                    let key = SwatchKey::Group(group.name.clone());
                    let label = shown_label(inputs.labels, &key, &group.name);
                    let mut row = PresetRow::item(key, label, 0).tag(count.clone()).accessible_name(format!("{label}, {count}")).keywords(
                        entries.flat_map(|entry| {
                            let translated = inputs
                                .labels
                                .and_then(|labels| labels.get(&SwatchKey::Swatch(entry.name.clone())))
                                .map(String::as_str)
                                .filter(|label| !label.trim().is_empty() && *label != entry.name);
                            std::iter::once(entry.name.as_str()).chain(translated)
                        }),
                    );
                    if label != group.name {
                        row.search_name = Some(group.name.clone());
                    }
                    rows.push(row);
                } else {
                    rows.extend(entries.map(|e| swatch_row(e, &words, 0, inputs.labels)));
                }
            }
            rows
        }
    };
    if !inputs.icons.is_empty() {
        for row in &mut rows {
            if let SwatchKey::Swatch(name) = &row.key
                && let Some(icons) = inputs.icons.get(name.as_str())
            {
                row.trailing.clone_from(icons);
            }
        }
    }
    rows
}

/// The rows the Swatches panel lists for `groups`, with each group's header followed by its swatches.
/// Each swatch reads by name and, when available, its color value or "No Color". Swatches in an unnamed group
/// show at the top level.
pub fn swatch_rows(groups: &[SwatchGroup], words: &SwatchesWords) -> Vec<PresetRow<SwatchKey>> {
    inline_rows(groups, words, true, None)
}

fn shown_label<'a>(labels: Option<&'a BTreeMap<SwatchKey, String>>, key: &SwatchKey, name: &'a str) -> &'a str {
    labels.and_then(|labels| labels.get(key)).map(String::as_str).filter(|label| !label.trim().is_empty()).unwrap_or(name)
}

fn inline_rows(
    groups: &[SwatchGroup],
    words: &SwatchesWords,
    include_none: bool,
    labels: Option<&BTreeMap<SwatchKey, String>>,
) -> Vec<PresetRow<SwatchKey>> {
    let mut rows = Vec::with_capacity(groups.len() + groups.iter().map(|g| g.entries.len()).sum::<usize>());
    for group in groups {
        let header = has_header(group);
        let depth = usize::from(header);
        let entries = visible_entries(group, include_none);
        if header {
            let count = if include_none { group.entries.len() } else { entries.clone().count() };
            let key = SwatchKey::Group(group.name.clone());
            let label = shown_label(labels, &key, &group.name);
            let mut row = PresetRow::group(key, label, 0).count(count);
            if label != group.name {
                row.search_name = Some(group.name.clone());
            }
            rows.push(row);
        }
        rows.extend(group_swatch_rows(group, words, depth, include_none, labels));
    }
    rows
}

/// A search for a color group also matches the swatches it contains, in inline lists and open folders.
fn group_swatch_rows<'a>(
    group: &'a SwatchGroup,
    words: &'a SwatchesWords,
    depth: usize,
    include_none: bool,
    labels: Option<&'a BTreeMap<SwatchKey, String>>,
) -> impl Iterator<Item = PresetRow<SwatchKey>> + 'a {
    let stored = group.name.as_str();
    let label = shown_label(labels, &SwatchKey::Group(group.name.clone()), stored);
    visible_entries(group, include_none).map(move |entry| {
        let row = swatch_row(entry, words, depth, labels);
        if stored.is_empty() { row } else { row.keywords(std::iter::once(stored).chain((label != stored).then_some(label))) }
    })
}

fn swatch_row(entry: &SwatchEntry, words: &SwatchesWords, depth: usize, labels: Option<&BTreeMap<SwatchKey, String>>) -> PresetRow<SwatchKey> {
    let key = SwatchKey::Swatch(entry.name.clone());
    let label = shown_label(labels, &key, &entry.name);
    let named = match (&entry.paint, entry.color()) {
        (SwatchPaint::None, _) => format!("{label}, {}", words.no_color.as_str()),
        (_, Some(color)) => format!("{label}, {}", value_text(color, words.book_color.as_str())),
        (_, None) => label.to_owned(),
    };
    let mut row = PresetRow::item(key, label, depth).tooltip(named.clone()).accessible_name(named);
    if label != entry.name {
        row.search_name = Some(entry.name.clone());
    }
    row
}

fn paint_swatch(inputs: &SwatchInputs<'_>, cx: &ContentPainterCx<'_>, rect: Rect, info: ThumbInfo<'_, SwatchKey>) {
    if inputs.group_view == GroupView::Folders && matches!(info.key, SwatchKey::Group(_)) {
        cx.with_draw(|draw| draw.icon(rect, &IconSpec::svg(IconId::new("folder"))));
    } else if let Some(host) = &inputs.host {
        (host.paint)(cx, rect, info);
    } else if let SwatchKey::Swatch(name) = info.key
        && let Some(color) = inputs.drawn.get(name.as_str())
    {
        SwatchFace::optional(Mixed::Same(*color)).selected(info.selected).paint(cx, rect);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    fn group(name: &str, entries: &[&str]) -> SwatchGroup {
        SwatchGroup { name: name.to_owned(), entries: entries.iter().map(|n| SwatchEntry::new((*n).to_owned(), SwatchColor::Gray(0.5))).collect() }
    }

    #[trial]
    fn translated_rows_keep_their_stored_keys_and_search_names() {
        let groups = vec![group("Grays", &["White", "Other"])];
        let group_key = SwatchKey::Group("Grays".into());
        let swatch_key = SwatchKey::Swatch("White".into());
        let labels = BTreeMap::from([
            (group_key.clone(), "Translated group".into()),
            (swatch_key.clone(), "Translated swatch".into()),
            (SwatchKey::Swatch("Other".into()), "  ".into()),
        ]);
        let rows = inline_rows(&groups, &SwatchesWords::default(), true, Some(&labels));
        assert_eq!(rows[0].key, group_key);
        assert_eq!(rows[0].label, "Translated group");
        assert_eq!(rows[0].search_name.as_deref(), Some("Grays"));
        assert_eq!(rows[1].key, swatch_key);
        assert_eq!(rows[1].label, "Translated swatch");
        assert_eq!(rows[1].search_name.as_deref(), Some("White"));
        assert!(rows[1].tooltip.as_deref().is_some_and(|tip| tip.starts_with("Translated swatch")));
        assert!(rows[1].accessible_name.as_deref().is_some_and(|name| name.starts_with("Translated swatch")));
        assert_eq!(rows[2].label, "Other");
        assert_eq!(rows[2].search_name, None);
    }

    #[trial]
    fn a_folder_reorder_counts_the_hidden_swatches_without_moving_them() {
        let mut library = SwatchLibrary::new(vec![group("", &["Red"]), group("A", &["A1", "A2"]), group("B", &["B1"]), group("C", &["C1"])]);
        let key = SwatchKey::Group("C".to_owned());
        // C goes between A and B in the root view, where A's two swatches do not have rows.
        let edit = RowIndex::new(&library.groups).group_view(GroupView::Folders).library_reorder(ReorderMove::new(key.clone(), vec![key], 2, false));
        assert!(library.apply_reorder(&edit));
        assert_eq!(library.groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["", "A", "C", "B"]);

        let key = SwatchKey::Swatch("A1".to_owned());
        let edit =
            RowIndex::new(&library.groups).group_view(GroupView::Contents("A")).library_reorder(ReorderMove::new(key.clone(), vec![key], 1, false));
        assert!(library.apply_reorder(&edit));
        assert_eq!(library.groups[1].entries.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["A2", "A1"]);
        assert_eq!(library.groups[2].entries[0].name, "C1");
    }

    /// The swatches outside every group (the group with an empty name) have no header row, so a place below them
    /// counts them as rows: a group dropped there lands after them, and a swatch dropped there joins them. A group
    /// dropped above them lands after them too.
    #[trial]
    fn drops_below_the_ungrouped_swatches_land_after_them() {
        let library = SwatchLibrary::new(vec![group("", &["A", "B"]), group("G", &["C"]), group("H", &["D"])]);
        let rows: Vec<_> = swatch_rows(&library.groups, &SwatchesWords::default()).into_iter().map(|row| row.key).collect();
        assert_eq!(rows, flat(&library.groups), "the reorder counts the rows the browser shows");

        for to in [0, 2] {
            let mut moved = library.clone();
            assert!(moved.apply_reorder(&ReorderMove::new(SwatchKey::Group("H".to_owned()), vec![SwatchKey::Group("H".to_owned())], to, false)));
            let order: Vec<_> = moved.groups.iter().map(|g| g.name.as_str()).collect();
            assert_eq!(order, ["", "H", "G"], "H dropped at row {to} lands below the ungrouped swatches, above G");
        }

        let mut moved = library.clone();
        assert!(moved.apply_reorder(&ReorderMove::new(SwatchKey::Swatch("C".to_owned()), vec![SwatchKey::Swatch("C".to_owned())], 2, false)));
        assert_eq!(moved.find("C"), Some(SwatchAt::new(0, 2)), "C joins the ungrouped swatches, after B");
    }

    #[trial]
    fn bulk_reorder_keeps_untouched_group_storage() {
        let mut library = SwatchLibrary::new(vec![group("G", &["A", "B"]), group("H", &["C", "D"]), group("J", &["E"])]);
        let original = library.groups[1].entries.as_ptr();
        let moved = [SwatchKey::Swatch("A".into()), SwatchKey::Swatch("B".into())];
        let reorder = ReorderMove::new(moved[0].clone(), moved.to_vec(), 6, false).in_group(Some(SwatchKey::Group("J".into())));
        assert!(library.apply_reorder(&reorder));
        assert_eq!(library.groups[1].entries.as_ptr(), original, "untouched group's allocation");
        assert_eq!(library.groups[1].entries.iter().map(|swatch| swatch.name.as_str()).collect::<Vec<_>>(), ["C", "D"]);
    }

    #[trial]
    fn opted_in_bulk_reorder_keeps_the_individual_edit_order() {
        use super::super::menu::event_edits;
        use craft_behavior::{EditEvent, Mixed};
        use craft_ui::patterns::presets::PresetEvent;

        let library = SwatchLibrary::new(vec![group("", &["A", "B"]), group("G", &["C", "D"]), group("H", &["E"])]);
        let rows = RowIndex::new(&library.groups);
        let swatch = |name: &str| SwatchKey::Swatch(name.to_owned());
        let reorder =
            |keys: Vec<SwatchKey>, row, copy| ReorderMove::new(keys[0].clone(), keys, row, copy).in_group(Some(SwatchKey::Group("H".into())));
        let resolve = |mv: ReorderMove<_>, minimum| {
            let event = PresetEvent::Reorder(EditEvent::set(Mixed::Same(mv.clone()), mv, "Reorder".into(), None));
            event_edits(&rows, &mut SwatchesState::default(), event, Srgba::rgb(0.0, 0.0, 0.0), &SwatchesWords::default(), minimum)
        };
        let moved = reorder(vec![swatch("B"), swatch("C")], 4, false);
        let individual = resolve(moved.clone(), None);
        let bulk = resolve(moved, Some(2));
        assert_eq!(individual.len(), 2);
        assert!(matches!(&bulk[..], [SwatchEdit::Reorder(_)]), "one bulk edit: {bulk:?}");

        let apply = |edits: &[SwatchEdit]| {
            let mut out = library.clone();
            for edit in edits {
                assert!(out.apply(edit));
            }
            out
        };
        let expected = apply(&individual);
        assert_eq!(apply(&bulk), expected);
        assert_eq!(expected.groups[2].entries.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["B", "C", "E"]);
        assert!(matches!(&resolve(reorder(vec![swatch("B")], 5, false), Some(2))[..], [SwatchEdit::MoveTo { .. }]));
        assert!(resolve(reorder(vec![swatch("B"), swatch("C")], 4, true), Some(2)).is_empty());
    }

    /// Edits that move several items down or up give the order the browser's own reorder gives.
    #[trial]
    fn multi_item_moves_apply_as_the_reorder_does() {
        let library = SwatchLibrary::new(vec![group("G", &["A", "B", "C", "D"]), group("H", &["E"])]);
        let swatch = |n: &str| SwatchKey::Swatch(n.to_owned());
        let group_key = |n: &str| SwatchKey::Group(n.to_owned());
        let moves = [
            ReorderMove::new(swatch("A"), vec![swatch("A"), swatch("B")], 3, false),
            ReorderMove::new(swatch("C"), vec![swatch("C"), swatch("D")], 1, false),
            ReorderMove::new(group_key("G"), vec![group_key("G")], 2, false),
        ];
        for mv in moves {
            let mut expected = library.clone();
            assert!(expected.apply_reorder(&mv));
            let mut applied = library.clone();
            for edit in reorder_edits(&library.groups, &mv) {
                assert!(applied.apply(&edit));
            }
            assert_eq!(applied, expected);
        }
    }

    /// For every set of swatches or groups and every drop row, with and without a parent group, the edits give the
    /// order the library's own reorder gives.
    #[trial]
    fn every_small_move_applies_as_the_reorder_does() {
        let library = SwatchLibrary::new(vec![group("", &["A", "B"]), group("G", &["C", "D", "E"]), group("H", &["F"]), group("K", &[])]);
        let swatches: Vec<_> = ["A", "B", "C", "D", "E", "F"].map(|n| SwatchKey::Swatch(n.to_owned())).to_vec();
        let groups: Vec<_> = ["G", "H", "K"].map(|n| SwatchKey::Group(n.to_owned())).to_vec();
        let parents = [None, Some(SwatchKey::Group("G".to_owned())), Some(SwatchKey::Group("K".to_owned()))];
        let mut checked = 0;
        for keys in [&swatches, &groups] {
            for subset in 1..(1_usize << keys.len()) {
                let moved: Vec<_> = keys.iter().enumerate().filter(|(i, _)| subset & (1 << i) != 0).map(|(_, k)| k.clone()).collect();
                let rows = flat(&library.groups).len() - moved.len();
                for to in 0..=rows {
                    for parent in &parents {
                        let mv = ReorderMove::new(moved[0].clone(), moved.clone(), to, false).in_group(parent.clone());
                        let mut expected = library.clone();
                        expected.apply_reorder(&mv);
                        let mut applied = library.clone();
                        for edit in reorder_edits(&library.groups, &mv) {
                            assert!(applied.apply(&edit), "{edit:?} of {mv:?} applies");
                        }
                        assert_eq!(applied, expected, "the edits of {mv:?} give the library's reorder");
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 1_000, "moves checked: {checked}");
    }

    /// Moving every swatch of 20 groups of 100 into the first group, or every other group of 2,000 empty groups to the
    /// middle of the rest, reads each name a few times, not once per moved name for each row: for the edits and for
    /// the library's own reorder. Each path reads every moved name into the set and checks every moved row against it,
    /// so it reads at least two names per moved row.
    #[trial]
    fn reordering_many_rows_reads_each_name_a_few_times() {
        let swatch_library = SwatchLibrary::new(large_library());
        let swatches: Vec<_> = swatch_library.groups.iter().flat_map(|g| g.entries.iter()).map(|e| SwatchKey::Swatch(e.name.clone())).collect();
        // With every swatch out, the rows left are the 20 headers, and row 1 is just below the first.
        let swatch_move = ReorderMove::new(swatches[0].clone(), swatches.clone(), 1, false);

        let group_library = SwatchLibrary::new((0..2_000).map(|g| group(&format!("G{g}"), &[])).collect());
        let every_other: Vec<_> = (0..2_000).step_by(2).map(|g| SwatchKey::Group(format!("G{g}"))).collect();
        // The 1,000 groups that stay are the rows left, and row 500 is in the middle of them.
        let group_move = ReorderMove::new(every_other[0].clone(), every_other.clone(), 500, false);

        for (library, mv) in [(swatch_library, swatch_move), (group_library, group_move)] {
            let rows = flat(&library.groups).len();
            let moved = mv.keys.len();
            name_reads::take();
            let edits = reorder_edits(&library.groups, &mv);
            let reads = name_reads::take();
            assert_eq!(edits.len(), moved, "one edit per moved row");
            assert!(reads >= 2 * moved, "names read for the edits of {moved} moved rows, at least two per moved row: {reads}");
            assert!(reads < 5 * rows, "names read for the edits of {moved} moved rows over {rows} rows: {reads}");

            let mut expected = library.clone();
            name_reads::take();
            assert!(expected.apply_reorder(&mv));
            let reads = name_reads::take();
            assert!(reads >= 2 * moved, "names read to reorder {moved} rows, at least two per moved row: {reads}");
            assert!(reads < 5 * rows, "names read to reorder {moved} rows over {rows} rows: {reads}");

            let mut applied = library.clone();
            for edit in &edits {
                assert!(applied.apply(edit));
            }
            assert_eq!(applied, expected, "the edits give the library's reorder");
        }
    }

    /// Placing every other name of 2,000 among the rest, at the top or in the middle, gives each edit's index and
    /// reads each name a few times, not once per moved name for each name in the list. In the middle, each moved name
    /// is checked against the names above the slot at least once.
    #[trial]
    fn placing_many_moved_names_reads_each_name_a_few_times() {
        let names: Vec<String> = (0..2_000).map(|i| format!("N{i}")).collect();
        let order: Vec<&str> = names.iter().map(String::as_str).collect();
        let moved: Vec<&str> = order.iter().copied().step_by(2).collect();
        let set = name_set(&moved);

        name_reads::take();
        let slots = move_slots(&order, &moved, &set, 0);
        let reads = name_reads::take();
        assert_eq!(slots, (0..1_000).collect::<Vec<_>>(), "at the top, each moved name lands right after the one before it");
        assert!(reads < 5 * order.len(), "names read to place 1000 moved names at the top of 2000 names: {reads}");

        name_reads::take();
        let slots = move_slots(&order, &moved, &set, 500);
        let reads = name_reads::take();
        // Each of the 500 moved names above the slot lands at index 999, below the moved names above it that are not
        // placed yet; the 500 moved names below the slot follow at 1,000 to 1,499.
        let expected: Vec<usize> = std::iter::repeat_n(999, 500).chain(1_000..1_500).collect();
        assert_eq!(slots, expected, "in the middle, the moved names end up together after the 500th staying name");
        assert!(reads >= moved.len(), "names read to place 1000 moved names in the middle, at least one per moved name: {reads}");
        assert!(reads < 5 * order.len(), "names read to place 1000 moved names in the middle of 2000 names: {reads}");
    }

    /// A slot past the names that stay places the moved names at the end, as the slot of the last staying name does.
    #[trial]
    fn a_slot_past_the_staying_names_places_the_moved_names_at_the_end() {
        let order = ["A", "B", "C", "D"];
        let moved = ["A", "C"];
        let names = name_set(&moved);
        assert_eq!(move_slots(&order, &moved, &names, 2), [3, 3], "slot 2 is after D, the last staying name");
        for slot in [3, 9] {
            assert_eq!(move_slots(&order, &moved, &names, slot), [3, 3], "slot {slot} places A and C after D");
        }
        assert_eq!(move_slots(&order, &["B"], &name_set(&["B"]), 5), [3], "slot 5 places B after A, C and D");
    }

    /// 20 groups of 100 swatches each.
    fn large_library() -> Vec<SwatchGroup> {
        (0..20)
            .map(|g| SwatchGroup {
                name: format!("G{g}"),
                entries: (0..100).map(|i| SwatchEntry::new(format!("S{g}-{i}"), SwatchColor::Gray(0.5))).collect(),
            })
            .collect()
    }

    /// The row index finds the swatch and the group the scans find, the first one when a name repeats.
    #[trial]
    fn the_row_index_finds_the_rows_the_scans_find() {
        let groups = vec![group("", &["A", "B"]), group("G", &["C", "A"]), group("G", &["D"]), group("H", &[])];
        let rows = RowIndex::new(&groups);
        for name in ["A", "B", "C", "D", "", "missing"] {
            let fresh = RowIndex::new(&groups);
            for rows in [&fresh, &rows] {
                assert_eq!(rows.swatch(name), find_swatch(&groups, name), "swatch {name:?}");
                let key = SwatchKey::Swatch(name.to_owned());
                assert_eq!(rows.group_of(&key), group_of(&groups, &key), "group of swatch {name:?}");
            }
        }
        for name in ["", "G", "H", "missing"] {
            let fresh = RowIndex::new(&groups);
            for rows in [&fresh, &rows] {
                let key = SwatchKey::Group(name.to_owned());
                assert_eq!(rows.group_of(&key), group_of(&groups, &key), "group {name:?}");
                assert_eq!(rows.has(&key), name != "missing", "group {name:?}");
            }
        }
    }

    /// The first lookup of each kind scans to the row, the second builds a map, and later lookups read no names.
    #[trial]
    fn a_single_lookup_scans_and_builds_no_map() {
        let groups = large_library();
        let rows = RowIndex::new(&groups);
        name_reads::take();
        assert_eq!(rows.swatch("S0-0"), Some(SwatchAt::new(0, 0)));
        assert_eq!(name_reads::take(), 1, "the first swatch lookup scans to the first entry");
        assert_eq!(rows.swatch("S0-1"), Some(SwatchAt::new(0, 1)));
        assert_eq!(name_reads::take(), 2_000, "the second swatch lookup reads every entry into the map");
        assert_eq!(rows.swatch("S19-99"), Some(SwatchAt::new(19, 99)));
        assert_eq!(name_reads::take(), 0, "later swatch lookups read no names");

        let rows = RowIndex::new(&groups);
        assert_eq!(rows.group("G0"), Some(0));
        assert_eq!(name_reads::take(), 1, "the first group lookup scans to the first group");
        assert_eq!(rows.group("G1"), Some(1));
        assert_eq!(name_reads::take(), 20, "the second group lookup reads every group into the map");
        assert_eq!(rows.group("G19"), Some(19));
        assert_eq!(name_reads::take(), 0, "later group lookups read no names");
    }

    /// Dropping selected keys that name no row reads each row at most once per call, stops when all wanted names
    /// are found, and reads only the kinds of names the selection needs.
    #[trial]
    fn keeping_the_live_selection_reads_each_row_once() {
        let groups = large_library();
        name_reads::take();
        let mut empty = Selection::default();
        keep_live(&groups, &mut empty);
        assert_eq!(name_reads::take(), 0, "an empty selection reads no rows");

        let first = SwatchKey::Swatch("S0-0".to_owned());
        let mut one = Selection::new(vec![first.clone()], Some(first.clone()), Some(first.clone()));
        keep_live(&groups, &mut one);
        assert_eq!(name_reads::take(), 1, "names read to check the first swatch as the selection, its lead and its anchor");
        assert_eq!(one, Selection::new(vec![first.clone()], Some(first.clone()), Some(first)), "the first swatch stays selected");

        let two_swatches = vec![SwatchKey::Swatch("S0-0".to_owned()), SwatchKey::Swatch("S0-1".to_owned())];
        let mut two = Selection::new(two_swatches.clone(), None, None);
        keep_live(&groups, &mut two);
        assert_eq!(name_reads::take(), 2, "names read to check the first two distinct swatches");
        assert_eq!(two.items, two_swatches, "both swatches stay selected");

        let first_group_swatches: Vec<_> = (0..100).map(|i| SwatchKey::Swatch(format!("S0-{i}"))).collect();
        let mut partial = Selection::new(first_group_swatches.iter().cloned().chain([SwatchKey::Swatch("gone".to_owned())]).collect(), None, None);
        keep_live(&groups, &mut partial);
        assert_eq!(name_reads::take(), 2_000, "names read to check the first group's swatches and a missing swatch");
        assert_eq!(partial.items, first_group_swatches, "the first group's swatches stay selected and the missing swatch is dropped");

        let five_groups: Vec<_> = (15..20).map(|g| SwatchKey::Group(format!("G{g}"))).collect();
        let mut only_groups = Selection::new(five_groups.clone(), None, None);
        keep_live(&groups, &mut only_groups);
        assert_eq!(name_reads::take(), 20, "names read to check 5 selected groups among 20 groups of 100 swatches");
        assert_eq!(only_groups.items, five_groups, "the selected groups stay selected");

        let gone = SwatchKey::Swatch("gone".to_owned());
        let every_row = flat(&groups);
        let last = every_row.last().cloned();
        let mut selection = Selection::new(every_row.iter().cloned().chain([gone.clone()]).collect(), Some(gone), last.clone());
        keep_live(&groups, &mut selection);
        assert_eq!(name_reads::take(), 2_020, "names read to check every row of 2,000 swatches in 20 groups");
        assert_eq!(selection.items, every_row, "every row stays selected and the missing swatch is dropped");
        assert_eq!((selection.lead.clone(), selection.anchor.clone()), (None, last), "the missing lead is dropped");

        let last_swatch = SwatchKey::Swatch("S19-99".to_owned());
        let mut one = Selection::new(vec![last_swatch.clone()], None, None);
        keep_live(&groups, &mut one);
        assert_eq!(name_reads::take(), 2_000, "names read to check the last swatch without reading group names");
        assert_eq!(one, Selection::new(vec![last_swatch], None, None), "the last swatch stays selected");
    }

    /// With every row and a missing key selected, the panel drops the missing key and keeps every live row in order.
    /// Each pass reads a few names per row, not one name per row for each selected key. The body can run more than
    /// once a pass, so the bound is ten names per row.
    #[trial]
    fn the_panel_checks_every_selected_row_in_one_read_of_the_rows() {
        use std::cell::RefCell;
        use std::rc::Rc;

        use craft_ui::contract::Bind;
        use craft_ui::testing::Fixture;

        use super::super::SwatchesPanel;

        let groups = large_library();
        let rows = flat(&groups).len();
        let mut selected = flat(&groups);
        selected.push(SwatchKey::Swatch("gone".to_owned()));
        let state = Rc::new(RefCell::new(SwatchesState { selection: Selection::new(selected, None, None), ..SwatchesState::default() }));
        let passes = Rc::new(Cell::new(0_usize));
        let (held, counted) = (Rc::clone(&state), Rc::clone(&passes));
        let panel_groups = groups.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut current = held.borrow().clone();
            let _ = SwatchesPanel::new(&panel_groups, Bind::bound(&mut current), Srgba::rgb(0.0, 0.0, 0.0)).show(ui);
            *held.borrow_mut() = current;
            counted.set(counted.get() + 1);
        });
        name_reads::take();
        fixture.room(egui::vec2(320.0, 400.0)).settle();
        let reads = name_reads::take();
        assert!(passes.get() > 0, "the panel was shown");
        assert_eq!(state.borrow().selection.items, flat(&groups), "every live row stays selected in order and the missing key is dropped");
        assert!(reads < 10 * rows * passes.get(), "names read in {} passes over {rows} selected rows: {reads}", passes.get());
    }

    /// Delete events and the footer's Delete each scan once per kind, then build one map per kind.
    #[trial]
    fn deleting_every_row_reads_each_row_once() {
        use craft_ui::patterns::presets::{PresetEvent, PresetFooterEvent};

        use super::super::menu::event_edits;

        let groups = large_library();
        let words = SwatchesWords::default();
        let mut st = SwatchesState { selection: Selection::new(flat(&groups), None, None), ..SwatchesState::default() };
        name_reads::take();
        let rows = RowIndex::new(&groups);
        let edits: Vec<_> = flat(&groups)
            .into_iter()
            .flat_map(|key| event_edits(&rows, &mut st, PresetEvent::Delete(key), Srgba::rgb(0.0, 0.0, 0.0), &words, None))
            .collect();
        assert_eq!(edits.len(), 2_020, "each row's Delete event deletes it");
        assert_eq!(name_reads::take(), 2_022, "names read by Delete events: one per first scan, 20 groups and 2,000 swatches for maps");

        let rows = RowIndex::new(&groups);
        let edits = event_edits(&rows, &mut st, PresetEvent::Footer(PresetFooterEvent::Delete), Srgba::rgb(0.0, 0.0, 0.0), &words, None);
        let delete_groups: Vec<_> = (0..20).map(|g| SwatchEdit::DeleteGroup { group: format!("G{g}") }).collect();
        assert_eq!(edits, delete_groups, "the selected groups are deleted with their swatches");
        assert_eq!(
            name_reads::take(),
            2_022,
            "names read by footer Delete: group scans and map for delete_edit, swatch scans and map for with_group"
        );

        let mut st = SwatchesState { selection: Selection::new(vec![SwatchKey::Swatch("S0-0".to_owned())], None, None), ..SwatchesState::default() };
        let rows = RowIndex::new(&groups);
        let edits = event_edits(&rows, &mut st, PresetEvent::Footer(PresetFooterEvent::Delete), Srgba::rgb(0.0, 0.0, 0.0), &words, None);
        assert_eq!(edits, vec![SwatchEdit::Delete { swatch: "S0-0".to_owned() }]);
        assert_eq!(name_reads::take(), 1, "footer Delete reads only the first swatch's name when no group is selected");
    }
}
