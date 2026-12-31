//! Named workspaces (Window › Workspace). A workspace is a saved [`Workspace`] layout plus which bars show;
//! the set holds the app's built-in workspaces, the user's saved ones, the current one,
//! Lock Workspace and Reset.

use std::{collections::BTreeMap, hash::Hash};

use super::{layout::Layout, workspace::Workspace};

/// Chrome a workspace remembers beside the dock layout: which bars show. The default shows every bar.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct WorkspaceChrome {
    /// The menu bar shows.
    pub menu_bar: bool,
    /// The tool rail shows.
    pub tool_rail: bool,
    /// The options bar shows.
    pub options_bar: bool,
    /// The status bar shows.
    pub status_bar: bool,
}

impl Default for WorkspaceChrome {
    fn default() -> Self {
        Self { menu_bar: true, tool_rail: true, options_bar: true, status_bar: true }
    }
}

/// One named workspace.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(bound(deserialize = "P: serde::Deserialize<'de>"))]
#[non_exhaustive]
pub struct NamedWorkspace<P> {
    /// Stable id (`"essentials"`, or a slug of a saved name).
    pub id: String,
    /// The workspace's name: a saved one's as the user typed it, a built-in's in the app's source language. Saved
    /// files and name lookups use it, whatever the interface language.
    pub name: String,
    /// What the menus, the switcher and every list show, where it differs from [`name`](Self::name): a built-in's name
    /// in the interface language, which the app supplies again whenever the language changes, so it is not stored.
    /// See [`title`](Self::title).
    #[serde(skip)]
    pub shown: Option<String>,
    /// The panel layout.
    pub layout: Workspace<P>,
    /// Which bars show.
    pub chrome: WorkspaceChrome,
    /// What it captured beside the panel layout.
    #[serde(flatten)]
    pub keeps: WorkspaceKeeps,
}

/// What a saved workspace captures beside the panel layout (the Capture boxes of New Workspace). The application
/// stores and restores what each flag names; the set only records the choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct WorkspaceKeeps {
    /// Keyboard shortcuts.
    #[serde(rename = "keeps_shortcuts", default)]
    pub shortcuts: bool,
    /// Menu customizations.
    #[serde(rename = "keeps_menus", default)]
    pub menus: bool,
    /// Toolbar customizations.
    #[serde(rename = "keeps_toolbar", default)]
    pub toolbar: bool,
}

impl WorkspaceKeeps {
    /// Captures nothing beside the layout.
    pub const NONE: WorkspaceKeeps = WorkspaceKeeps { shortcuts: false, menus: false, toolbar: false };
    /// Captures shortcuts, menus and toolbar.
    pub const ALL: WorkspaceKeeps = WorkspaceKeeps { shortcuts: true, menus: true, toolbar: true };

    /// The keeps with shortcuts, menus and toolbar as given.
    pub const fn new(shortcuts: bool, menus: bool, toolbar: bool) -> Self {
        WorkspaceKeeps { shortcuts, menus, toolbar }
    }
}

/// How long a workspace keeps the edits made to its layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WorkspaceEdits {
    /// A workspace keeps its edits when it is left, until Reset or Delete.
    #[default]
    Kept,
    /// Only the current workspace's edits are kept; leaving a workspace drops them unless they were saved.
    UntilSaved,
}

/// Which saved workspaces Delete removes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WorkspaceDeletes {
    /// Any saved workspace but the current one, which is refused ([`WorkspaceError::CurrentCannotBeDeleted`]; Photoshop
    /// greys it).
    #[default]
    NotCurrent,
    /// Any saved workspace; deleting the current one first makes the first built-in current.
    Current,
}

/// The order a set lists its workspaces in, wherever they are listed together (the Edit Workspaces list, a
/// Workspaces menu).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WorkspaceOrder {
    /// The built-in workspaces in the app's order, then the saved ones in the order they were saved.
    #[default]
    Defined,
    /// Built-in and saved workspaces together, by name, ignoring case.
    ByName,
}

/// The app's workspaces: built-ins first, saved ones after, one current. It is a settings
/// section (serialized as [`Workspace`] is); the layouts of built-ins are
/// code, and only their user edits ([`edited`](Self::edited)) are stored. Files of an older
/// [`Workspace::VERSION`] load too.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(from = "StoredSet<P>", bound(deserialize = "P: serde::Deserialize<'de>"))]
#[non_exhaustive]
pub struct WorkspaceSet<P> {
    /// Workspaces the app defines in code; the app supplies them again on every start, so they
    /// are not stored.
    #[serde(skip)]
    pub builtin: Vec<NamedWorkspace<P>>,
    /// Workspaces the user saved.
    pub saved: Vec<NamedWorkspace<P>>,
    /// Id of the current workspace.
    pub current: String,
    /// Lock Workspace: pass it to [`Workspace::apply`] and [`Workspace::set_visible`]. Moves,
    /// floating and closes are refused; activating, opening, minimizing, resizing and
    /// recording native windows still work.
    pub locked: bool,
    /// The live layout each workspace was left with, by id, until Reset, Save Changes or Delete. Photoshop
    /// remembers the state of each workspace this way; under [`WorkspaceEdits::UntilSaved`] only the current
    /// workspace's entry is kept.
    pub edited: BTreeMap<String, Workspace<P>>,
    /// Whether leaving a workspace keeps its edits.
    #[serde(skip)]
    pub edits: WorkspaceEdits,
    /// The order [`listed`](Self::listed) gives.
    #[serde(skip)]
    pub order: WorkspaceOrder,
    /// Whether Delete removes the current workspace.
    #[serde(skip)]
    pub deletes: WorkspaceDeletes,
    /// Names the app keeps for itself beside the built-in workspaces' (a task workspace that is not in the list):
    /// [`check_name`](Self::check_name) refuses them in any case. A workspace already saved under one still loads,
    /// selects and deletes. Not stored: the app supplies them again on every start.
    #[serde(skip)]
    pub reserved: Vec<String>,
    /// The layouts the user saved over built-in workspaces, by id; Reset falls back to them before the code layout.
    /// Not written while empty, so a set that never saves over a built-in stores what it stored before.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: BTreeMap<String, Workspace<P>>,
}

impl<P> Default for WorkspaceSet<P> {
    fn default() -> Self {
        Self {
            builtin: Vec::new(),
            saved: Vec::new(),
            current: String::new(),
            locked: false,
            edited: BTreeMap::new(),
            edits: WorkspaceEdits::default(),
            order: WorkspaceOrder::default(),
            deletes: WorkspaceDeletes::default(),
            reserved: Vec::new(),
            overrides: BTreeMap::new(),
        }
    }
}

impl<P> WorkspaceSet<P> {
    /// Every workspace, built-in and saved, in the set's [`order`](Self::order).
    pub fn listed(&self) -> Vec<&NamedWorkspace<P>> {
        let mut all: Vec<&NamedWorkspace<P>> = self.builtin.iter().chain(&self.saved).collect();
        if self.order == WorkspaceOrder::ByName {
            all.sort_by_cached_key(|w| w.title().to_lowercase());
        }
        all
    }
}

impl<P> NamedWorkspace<P> {
    /// A workspace named `name` with the stable id `id`, showing every bar and capturing nothing beside the layout.
    pub fn new(id: impl Into<String>, name: impl Into<String>, layout: Workspace<P>) -> Self {
        Self { id: id.into(), name: name.into(), shown: None, layout, chrome: WorkspaceChrome::default(), keeps: WorkspaceKeeps::NONE }
    }

    /// The workspace shown as `title` (a built-in's translated name); `name` and `id` stay as they are.
    #[must_use]
    pub fn titled(mut self, title: impl Into<String>) -> Self {
        self.set_title(title);
        self
    }

    /// Shows the workspace as `title`; a title equal to [`name`](Self::name) clears it. Reports whether it changed.
    pub fn set_title(&mut self, title: impl Into<String>) -> bool {
        let title = title.into();
        let shown = (title != self.name).then_some(title);
        let changed = shown != self.shown;
        self.shown = shown;
        changed
    }

    /// What the menus, the switcher and every list show: its title, else its name. A user's workspace shows its name.
    pub fn title(&self) -> &str {
        self.shown.as_deref().unwrap_or(&self.name)
    }
}

impl<P: Clone + Eq + Hash> WorkspaceSet<P> {
    /// A set of `builtin` workspaces with the first one current.
    pub fn new(builtin: Vec<NamedWorkspace<P>>) -> Self {
        let current = builtin.first().map(|w| w.id.clone()).unwrap_or_default();
        Self { builtin, current, ..Self::default() }
    }

    /// The set with `edits` as its edit policy.
    pub fn edits(mut self, edits: WorkspaceEdits) -> Self {
        self.edits = edits;
        self
    }

    /// The set listing its workspaces in `order`.
    pub fn order(mut self, order: WorkspaceOrder) -> Self {
        self.order = order;
        self
    }

    /// The set with `deletes` as its delete policy.
    pub fn deletes(mut self, deletes: WorkspaceDeletes) -> Self {
        self.deletes = deletes;
        self
    }

    /// The set refusing `names` for a workspace, as it refuses a built-in's name.
    pub fn reserved(mut self, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.reserved = names.into_iter().map(Into::into).collect();
        self
    }

    /// Save `live` as the current workspace's layout: a saved workspace takes it, a built-in gets an override
    /// (its code layout stays, for [`restore_original`](Self::restore_original)). The edit it saves is dropped,
    /// since the workspace now shows it as its own layout.
    pub fn save_changes(&mut self, live: &Workspace<P>) -> Result<(), WorkspaceError> {
        let id = self.current.clone();
        if self.builtin.iter().any(|w| w.id == id) {
            self.overrides.insert(id.clone(), live.clone());
        } else if let Some(named) = self.saved.iter_mut().find(|w| w.id == id) {
            named.layout = live.clone();
        } else {
            return Err(WorkspaceError::UnknownId);
        }
        self.edited.remove(&id);
        Ok(())
    }

    /// Drop the built-in workspace `id`'s override and its edit. When `id` is the current workspace, `live`
    /// shows its code layout; another workspace's restore leaves `live` alone, since `live` shows the current one.
    /// [`WorkspaceError::UnknownId`] when `id` has no override.
    pub fn restore_original(&mut self, id: &str, live: &mut Workspace<P>) -> Result<(), WorkspaceError> {
        if self.overrides.remove(id).is_none() {
            return Err(WorkspaceError::UnknownId);
        }
        self.edited.remove(id);
        if id == self.current
            && let Some(layout) = self.saved_layout(id)
        {
            live.replace(layout.clone());
        }
        Ok(())
    }

    /// Rename the saved workspace `id` to `name`, keeping its id and whether it is current. A built-in keeps its
    /// name; [`check_name`](Self::check_name) refuses the name, and a name another saved workspace has is taken.
    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), WorkspaceError> {
        if self.builtin.iter().any(|w| w.id == id) {
            return Err(WorkspaceError::BuiltinKeepsName);
        }
        let Some(i) = self.saved.iter().position(|w| w.id == id) else {
            return Err(WorkspaceError::UnknownId);
        };
        let (name, existing) = self.check_name(name)?;
        if existing.is_some_and(|other| other != id) {
            return Err(WorkspaceError::NameTaken);
        }
        let name = name.to_string();
        self.saved[i].name = name;
        Ok(())
    }

    /// The current workspace, or `None` when `current` names none.
    pub fn current(&self) -> Option<&NamedWorkspace<P>> {
        self.find(&self.current)
    }

    /// The workspace with this id.
    pub fn find(&self, id: &str) -> Option<&NamedWorkspace<P>> {
        self.builtin.iter().chain(&self.saved).find(|w| w.id == id)
    }

    /// `base`, or `base-2`, `base-3`… when another workspace has the id.
    fn free_id(&self, base: &str) -> String {
        let taken = |id: &str| self.find(id).is_some();
        if !taken(base) {
            return base.to_string();
        }
        (2..).map(|n| format!("{base}-{n}")).find(|id| !taken(id)).unwrap_or_default()
    }

    /// The layout the current workspace shows: what it was left with, else a built-in's override, else its
    /// stored one.
    pub fn layout(&self) -> Option<&Workspace<P>> {
        self.shown(&self.current)
    }

    /// The layout workspace `id` shows: its edit, else its override, else its stored layout. The one lookup
    /// behind [`layout`](Self::layout), [`select`](Self::select) and [`delete`](Self::delete).
    fn shown(&self, id: &str) -> Option<&Workspace<P>> {
        self.edited.get(id).or_else(|| self.saved_layout(id))
    }

    /// The layout workspace `id` returns to without its edit: a built-in's override, else its stored layout. The
    /// one lookup behind [`shown`](Self::shown), [`reset`](Self::reset) and
    /// [`restore_original`](Self::restore_original).
    fn saved_layout(&self, id: &str) -> Option<&Workspace<P>> {
        self.overrides.get(id).or_else(|| self.find(id).map(|w| &w.layout))
    }

    /// Switch to `id` and replace `live` with the layout it shows. Under [`WorkspaceEdits::Kept`] the current
    /// workspace's live layout is kept under its id first (Photoshop remembers the state of each workspace until
    /// Reset); under [`WorkspaceEdits::UntilSaved`] its edit is dropped. Selecting the current workspace changes
    /// nothing.
    pub fn select(&mut self, id: &str, live: &mut Workspace<P>) -> Result<(), WorkspaceError> {
        if self.find(id).is_none() {
            return Err(WorkspaceError::UnknownId);
        }
        if id == self.current {
            return Ok(());
        }
        match self.edits {
            WorkspaceEdits::Kept => {
                if self.find(&self.current).is_some() {
                    self.edited.insert(self.current.clone(), live.clone());
                }
            }
            WorkspaceEdits::UntilSaved => {
                self.edited.remove(&self.current);
            }
        }
        self.current = id.to_string();
        live.replace(self.layout().cloned().unwrap_or_default());
        Ok(())
    }

    /// Whether `name` can be saved: the name with the spaces around it but no line break or tab there, and the id of the
    /// saved workspace it would replace (any case), if any. The first rule it breaks refuses it: one with `&`, `/`, `:`
    /// or `\`, one with a period, one of only spaces, and a built-in's name, title or id or a
    /// [`reserved`](Self::reserved) name, whatever spaces are around it.
    pub fn check_name<'n>(&self, name: &'n str) -> Result<(&'n str, Option<&str>), WorkspaceError> {
        // Only the line breaks and tabs the earlier trim cut: another control character stays, so a stored name that has
        // one at an end keeps its own identity beside the name without it.
        let name = name.trim_matches(|c: char| matches!(c, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}'));
        if name.contains(['&', '/', ':', '\\']) {
            return Err(WorkspaceError::SpecialCharacters);
        }
        if name.contains('.') {
            return Err(WorkspaceError::Period);
        }
        let holder = self.name_holder(name)?;
        let bare = name.trim().to_lowercase();
        if self.reserved.iter().any(|name| name.trim().to_lowercase() == bare) {
            return Err(WorkspaceError::NameTaken);
        }
        Ok((name, holder))
    }

    /// The id of the saved workspace named `name` (any case), if any; an empty name and a built-in's are refused.
    fn name_holder(&self, name: &str) -> Result<Option<&str>, WorkspaceError> {
        let bare = name.trim().to_lowercase();
        if bare.is_empty() {
            return Err(WorkspaceError::EmptyName);
        }
        let same = |other: &str| other.to_lowercase() == bare;
        if self.builtin.iter().any(|w| same(&w.name) || same(w.title()) || same(&w.id)) {
            return Err(WorkspaceError::NameTaken);
        }
        let wanted = name.to_lowercase();
        Ok(self.saved.iter().find(|w| w.name.to_lowercase() == wanted).map(|w| w.id.as_str()))
    }

    /// Save `live` under `name`, capturing `keeps`, and make it current; [`check_name`](Self::check_name) refuses
    /// the name or names the saved workspace it replaces.
    pub fn save(&mut self, name: &str, live: Workspace<P>, chrome: WorkspaceChrome, keeps: WorkspaceKeeps) -> Result<String, WorkspaceError> {
        let (name, _) = self.check_name(name)?;
        self.save_stored(name, live, chrome, keeps)
    }

    /// [`save`](Self::save) for a workspace an earlier version of the app stored: it keeps a name whose characters
    /// [`check_name`](Self::check_name) refuses today, and a [`reserved`](Self::reserved) one. An empty name and a
    /// built-in's are refused all the same.
    pub fn save_stored(&mut self, name: &str, live: Workspace<P>, chrome: WorkspaceChrome, keeps: WorkspaceKeeps) -> Result<String, WorkspaceError> {
        let existing = self.name_holder(name)?.map(str::to_owned);
        let id = existing.clone().unwrap_or_else(|| self.free_id(&slug(name)));
        let workspace = NamedWorkspace { id: id.clone(), name: name.to_string(), shown: None, layout: live, chrome, keeps };
        match self.saved.iter().position(|w| Some(&w.id) == existing.as_ref()) {
            Some(i) => self.saved[i] = workspace,
            None => self.saved.push(workspace),
        }
        self.edited.remove(&id);
        self.current = id.clone();
        Ok(id)
    }

    /// Delete a saved workspace other than the current one; the current one can't be deleted (Photoshop greys it),
    /// whatever [`WorkspaceDeletes`] says. [`delete_live`](Self::delete_live) follows [`WorkspaceDeletes::Current`].
    pub fn delete(&mut self, id: &str) -> Result<(), WorkspaceError> {
        let Some(i) = self.saved.iter().position(|w| w.id == id) else {
            return Err(WorkspaceError::UnknownId);
        };
        if self.current == id {
            return Err(WorkspaceError::CurrentCannotBeDeleted);
        }
        self.saved.remove(i);
        self.edited.remove(id);
        Ok(())
    }

    /// Delete a saved workspace. Under [`WorkspaceDeletes::NotCurrent`] (the default) the current one can't be deleted
    /// (Photoshop greys it) and `live` is left alone, as [`delete`](Self::delete); under [`WorkspaceDeletes::Current`]
    /// deleting the current one first makes the first built-in current and shows its layout in `live`; with no
    /// built-in, `current` is left empty and `live` alone.
    pub fn delete_live(&mut self, id: &str, live: &mut Workspace<P>) -> Result<(), WorkspaceError> {
        let Some(i) = self.saved.iter().position(|w| w.id == id) else {
            return Err(WorkspaceError::UnknownId);
        };
        if self.current == id {
            if self.deletes == WorkspaceDeletes::NotCurrent {
                return Err(WorkspaceError::CurrentCannotBeDeleted);
            }
            self.current = self.builtin.first().map(|w| w.id.clone()).unwrap_or_default();
            if let Some(layout) = self.layout().cloned() {
                live.replace(layout);
            }
        }
        self.saved.remove(i);
        self.edited.remove(id);
        Ok(())
    }

    /// Reset the current workspace: drop what it was left with and replace `live` with the layout saved over it
    /// (a built-in's override), else its stored layout (a built-in's code layout, or the layout it was saved with).
    pub fn reset(&mut self, live: &mut Workspace<P>) -> Result<(), WorkspaceError> {
        let saved = self.saved_layout(&self.current).cloned().ok_or(WorkspaceError::UnknownId)?;
        self.edited.remove(&self.current);
        live.replace(saved);
        Ok(())
    }
}

/// Lower-case alphanumerics joined by single dashes; the name itself when it has none.
fn slug(name: &str) -> String {
    let words: Vec<String> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    if words.is_empty() { name.to_string() } else { words.join("-") }
}

/// Why a [`WorkspaceSet`] edit was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WorkspaceError {
    /// No workspace has the id.
    UnknownId,
    /// A built-in workspace already has the name, or the app [reserves](WorkspaceSet::reserved) it.
    NameTaken,
    /// The name is empty or only spaces.
    EmptyName,
    /// The name has a `&`, `/`, `:` or `\`.
    SpecialCharacters,
    /// The name has a period.
    Period,
    /// The current workspace cannot be deleted ([`WorkspaceDeletes::NotCurrent`]).
    CurrentCannotBeDeleted,
    /// A built-in workspace keeps its name.
    BuiltinKeepsName,
}

/// The file shape of a [`WorkspaceSet`], which also reads the files of format versions 1 and 2.
/// Those carried a `locked` and a `saved` layout on every [`Workspace`]; the set owns both now.
#[derive(serde::Deserialize)]
#[serde(bound(deserialize = "P: serde::Deserialize<'de>"))]
struct StoredSet<P> {
    #[serde(default = "Vec::new")]
    saved: Vec<StoredNamed<P>>,
    #[serde(default)]
    current: String,
    #[serde(default)]
    locked: bool,
    #[serde(default = "BTreeMap::new")]
    edited: BTreeMap<String, StoredWorkspace<P>>,
    #[serde(default = "BTreeMap::new")]
    overrides: BTreeMap<String, Workspace<P>>,
}

#[derive(serde::Deserialize)]
#[serde(bound(deserialize = "P: serde::Deserialize<'de>"))]
struct StoredNamed<P> {
    id: String,
    name: String,
    layout: StoredWorkspace<P>,
    chrome: WorkspaceChrome,
    #[serde(flatten)]
    keeps: WorkspaceKeeps,
}

/// A [`Workspace`] with the fields of format version 2 it no longer has.
#[derive(serde::Deserialize)]
#[serde(bound(deserialize = "P: serde::Deserialize<'de>"))]
struct StoredWorkspace<P> {
    #[serde(flatten)]
    workspace: Workspace<P>,
    #[serde(default)]
    locked: bool,
    #[serde(default = "no_layout")]
    saved: Option<Layout<P>>,
}

fn no_layout<P>() -> Option<Layout<P>> {
    None
}

impl<P> From<StoredSet<P>> for WorkspaceSet<P> {
    /// A lock on any stored workspace locks the set. A saved arrangement becomes the stored
    /// layout Reset returns to; one on a built-in is dropped, since the code supplies it.
    fn from(stored: StoredSet<P>) -> Self {
        let mut locked = stored.locked;
        let mut saved: Vec<NamedWorkspace<P>> = stored
            .saved
            .into_iter()
            .map(|named| {
                let StoredWorkspace { mut workspace, locked: lock, saved } = named.layout;
                locked |= lock;
                if let Some(layout) = saved {
                    workspace = workspace.with_layout(layout);
                }
                NamedWorkspace { id: named.id, name: named.name, shown: None, layout: workspace, chrome: named.chrome, keeps: named.keeps }
            })
            .collect();
        let mut edited = BTreeMap::new();
        for (id, stored) in stored.edited {
            locked |= stored.locked;
            if let Some(layout) = stored.saved
                && let Some(named) = saved.iter_mut().find(|w| w.id == id)
            {
                named.layout = std::mem::take(&mut named.layout).with_layout(layout);
            }
            edited.insert(id, stored.workspace);
        }
        Self {
            builtin: Vec::new(),
            saved,
            current: stored.current,
            locked,
            edited,
            edits: WorkspaceEdits::default(),
            order: WorkspaceOrder::default(),
            deletes: WorkspaceDeletes::default(),
            reserved: Vec::new(),
            overrides: stored.overrides,
        }
    }
}
