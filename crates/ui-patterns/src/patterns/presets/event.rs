//! What a preset browser reports.

use super::footer::PresetFooterEvent;
use crate::contract::{DropAt, DropPayload, ListDrag, NoValue, OpenChange, Outcome, ReorderMove};
use craft_behavior::{DropOperation, EditEvent, SelectionChange};
use craft_keymap::Mods;
use egui::{Pos2, Response};

/// What a preset browser reports, in the order it happened. The host performs every command; the browser changes
/// only its `PresetState`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PresetEvent<K> {
    /// A selection edit the browser did not write to the host. With `view_selection`, user edits are reported
    /// here even for `Bind::bound`. Restoring the host selection after rows disappear emits no such event.
    Selection(SelectionChange<K>),
    /// A host payload was dropped onto a preset or between presets (`PresetBrowser::takes_drop`).
    #[non_exhaustive]
    Dropped {
        /// Where the payload landed.
        at: DropAt<K>,
        /// What the drop does.
        op: DropOperation,
        /// The payload.
        payload: DropPayload,
        /// The modifiers held at the release.
        mods: Mods,
    },
    /// A click or Space on a preset. Not an edit: the host sets its selection (and applies the preset); `mods` let
    /// Alt, Ctrl or Cmd choose a variant of the application. It fires only for a pick without Shift or Cmd/Ctrl.
    #[non_exhaustive]
    Select {
        /// The preset.
        key: K,
        /// The modifiers held.
        mods: Mods,
    },
    /// A double click or Enter on a preset.
    #[non_exhaustive]
    Activate {
        /// The preset.
        key: K,
        /// The modifiers held.
        mods: Mods,
    },
    /// A group was opened or closed. The browser has already changed its state; the event lets a host with its own
    /// open state follow.
    Open(OpenChange<K>),
    /// A rename was committed with a changed name; empty only when the browser explicitly opts in, and then
    /// `PresetLibrary::apply` refuses it.
    #[non_exhaustive]
    Rename {
        /// The preset or group.
        key: K,
        /// The new name.
        text: String,
    },
    /// Delete was chosen (context menu, Delete Group) for a preset or group.
    Delete(K),
    /// Move to was chosen: the preset goes to the end of `group`.
    #[non_exhaustive]
    MoveTo {
        /// The preset.
        key: K,
        /// The group (or folder) it goes to.
        group: K,
    },
    /// A drag to reorder, or a Cmd/Ctrl+] or [ move, as one edit gesture.
    Reorder(EditEvent<ReorderMove<K>>),
    /// A preset was dragged from the browser and released inside its drop zone (`PresetBrowser::drop_zone`: a canvas,
    /// a timeline): the host applies `key` at `at`. Items only: a group dropped on the zone reports nothing.
    #[non_exhaustive]
    DropAt {
        /// The preset.
        key: K,
        /// The pointer at the release, in the zone's layer space.
        at: Pos2,
        /// The modifiers held at the release.
        mods: Mods,
    },
    /// A button of the browser's footer was pressed, in the order it happened among the other events.
    Footer(PresetFooterEvent<K>),
    /// An action row (`PresetBrowser::actions`) was clicked or took Enter: its index among the actions.
    Action(usize),
    /// A press on a row's mark (`PresetBrowser::mark`): `on` is the state the toggle asks for. It does not select, pick or
    /// activate.
    #[non_exhaustive]
    Mark {
        /// The preset.
        target: K,
        /// The asked state.
        on: bool,
    },
    /// A row the host added to the context menu (`PresetBrowser::row_items`) was chosen for `target`.
    #[non_exhaustive]
    Menu {
        /// The preset or group the menu was opened on.
        target: K,
        /// The command the host gave the row.
        command: String,
    },
}

/// `at` with its keys mapped through `f`; `None` when one does not map, or for a place the browser never reports.
fn map_at<K, U>(at: DropAt<K>, f: &impl Fn(K) -> Option<U>) -> Option<DropAt<U>> {
    match at {
        DropAt::Onto(key) => Some(DropAt::Onto(f(key)?)),
        DropAt::Gap { key, insert, .. } => Some(DropAt::gap(map_some(key, f)?, insert)),
        _ => None,
    }
}

/// `key` mapped through `f`: `Some(None)` for no key, `None` when the key does not map.
fn map_some<K, U>(key: Option<K>, f: &impl Fn(K) -> Option<U>) -> Option<Option<U>> {
    match key {
        Some(key) => f(key).map(Some),
        None => Some(None),
    }
}

/// Every key of `keys` mapped through `f`; `None` when one does not map.
fn map_all<K, U>(keys: Vec<K>, f: &impl Fn(K) -> Option<U>) -> Option<Vec<U>> {
    keys.into_iter().map(f).collect()
}

impl<K> PresetEvent<K> {
    /// The event with its keys mapped through `f`; an event any of whose keys `f` does not map is dropped.
    pub fn map_keys<U>(self, f: impl Fn(K) -> Option<U>) -> Option<PresetEvent<U>> {
        let f = &f;
        Some(match self {
            PresetEvent::Selection(change) => PresetEvent::Selection(match change {
                SelectionChange::Set(keys) => SelectionChange::Set(map_all(keys, f)?),
                SelectionChange::Toggle(key) => SelectionChange::Toggle(f(key)?),
                SelectionChange::Clear => SelectionChange::Clear,
                // A browser selects rows, never cells.
                _ => return None,
            }),
            PresetEvent::Dropped { at, op, payload, mods } => PresetEvent::Dropped { at: map_at(at, f)?, op, payload, mods },
            PresetEvent::Select { key, mods } => PresetEvent::Select { key: f(key)?, mods },
            PresetEvent::Activate { key, mods } => PresetEvent::Activate { key: f(key)?, mods },
            PresetEvent::Open(change) => PresetEvent::Open(OpenChange { key: f(change.key)?, open: change.open, all: change.all }),
            PresetEvent::Rename { key, text } => PresetEvent::Rename { key: f(key)?, text },
            PresetEvent::Delete(key) => PresetEvent::Delete(f(key)?),
            PresetEvent::MoveTo { key, group } => PresetEvent::MoveTo { key: f(key)?, group: f(group)? },
            PresetEvent::Reorder(edit) => PresetEvent::Reorder(edit.filter_map(|mv| {
                Some(ReorderMove { key: f(mv.key)?, keys: map_all(mv.keys, f)?, to: mv.to, copy: mv.copy, parent: map_some(mv.parent, f)? })
            })?),
            PresetEvent::DropAt { key, at, mods } => PresetEvent::DropAt { key: f(key)?, at, mods },
            PresetEvent::Footer(event) => PresetEvent::Footer(match event {
                PresetFooterEvent::New => PresetFooterEvent::New,
                PresetFooterEvent::NewGroup => PresetFooterEvent::NewGroup,
                PresetFooterEvent::Delete => PresetFooterEvent::Delete,
                PresetFooterEvent::Custom { index } => PresetFooterEvent::Custom { index },
                PresetFooterEvent::CustomDrop { index, keys } => PresetFooterEvent::CustomDrop { index, keys: map_all(keys, f)? },
            }),
            PresetEvent::Action(at) => PresetEvent::Action(at),
            PresetEvent::Mark { target, on } => PresetEvent::Mark { target: f(target)?, on },
            PresetEvent::Menu { target, command } => PresetEvent::Menu { target: f(target)?, command },
        })
    }

    /// A click on `key` with `mods` held.
    pub fn select(key: K, mods: Mods) -> Self {
        PresetEvent::Select { key, mods }
    }

    /// A double click on `key` with `mods` held.
    pub fn activate(key: K, mods: Mods) -> Self {
        PresetEvent::Activate { key, mods }
    }

    /// `key` renamed to `text`.
    pub fn rename(key: K, text: impl Into<String>) -> Self {
        PresetEvent::Rename { key, text: text.into() }
    }

    /// `key` moved to the end of `group`.
    pub fn move_to(key: K, group: K) -> Self {
        PresetEvent::MoveTo { key, group }
    }

    /// `key` dropped on the drop zone at `at` with `mods` held.
    pub fn drop_at(key: K, at: Pos2, mods: Mods) -> Self {
        PresetEvent::DropAt { key, at, mods }
    }
}

/// What `PresetBrowser::show` returns.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the browser's events"]
pub struct PresetOutput<K> {
    /// The browser: its focus and its rect.
    pub response: Response,
    /// What happened this frame, in order.
    pub events: Vec<PresetEvent<K>>,
    /// While a preset or group is dragged, its payload, so the host can draw its own drop highlight; `None`
    /// otherwise.
    pub drag: Option<ListDrag<K>>,
}

impl<K> PresetOutput<K> {
    /// The output of a browser pass.
    pub fn new(response: Response, events: Vec<PresetEvent<K>>, drag: Option<ListDrag<K>>) -> Self {
        PresetOutput { response, events, drag }
    }
}

impl<K> Outcome for PresetOutput<K> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}
