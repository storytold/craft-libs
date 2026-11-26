//! `WorkspaceSwitcher`: a select over the workspace set's names with the workspace commands in its list, or with
//! `SwitcherKind::Caps` a compact upper-cased face that opens the same list.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::contract::{Bind, Entry, NoValue, Outcome, Props as _, Show as _, Sizing};
use crate::display::Divider;
use crate::docking::{DockWords, WorkspaceCommands};
use crate::menu::MenuItem;
use crate::pickers::{Select, SelectLook};
use crate::runtime::commands::CommandRef;
use crate::runtime::env::Env;
use craft_behavior::dock::WorkspaceSet;
use craft_theme::ControlSize;
use egui::{Response, Ui};
use std::sync::Arc;

/// What a [`WorkspaceSwitcher`] reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host carries out the switch"]
pub struct WorkspaceSwitcherOutput {
    /// The select's response.
    pub response: Response,
    /// The id of the workspace the user picked this pass.
    pub switched: Option<String>,
}

impl Outcome for WorkspaceSwitcherOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// How a [`WorkspaceSwitcher`] shows the current workspace's name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwitcherKind {
    /// A select showing the name as it is.
    #[default]
    Select,
    /// A compact caption-role face (`SelectLook::Caption`) showing the name upper-cased for the interface language; it
    /// opens the same list, which shows the names as they are.
    Caps,
}

/// The switcher at the end of an options bar: a small select showing the current workspace's name. Its list has the
/// built-in and saved workspaces, then Reset, New, Delete and Lock Workspace as the `WorkspaceCommands` rows. A row
/// fires its command, which the host takes with its other app commands and runs with `run_workspace`; the host
/// switches with `WorkspaceSet::select`. The switcher edits nothing.
#[must_use = "show the switcher with `show`"]
#[derive(crate::contract::Pattern)]
#[pattern(probe(WorkspaceSwitcher<'static, u32>))]
pub struct WorkspaceSwitcher<'a, P> {
    set: &'a WorkspaceSet<P>,
    /// The header menu's command rows in place of the default ones ([`WorkspaceSwitcher::commands`]).
    commands: Option<Vec<CommandRef>>,
    look: SelectLook,
    kind: SwitcherKind,
    /// The face's script name and the key the header rows are keyed under ([`WorkspaceSwitcher::automation_keys`]).
    keys: Option<(Arc<str>, Arc<str>)>,
}

impl<'a, P> WorkspaceSwitcher<'a, P> {
    /// A switcher over `set`.
    pub fn new(set: &'a WorkspaceSet<P>) -> Self {
        WorkspaceSwitcher { set, commands: None, look: SelectLook::Field, kind: SwitcherKind::default(), keys: None }
    }

    /// Script names: the face is keyed `face`, and each header row `<rows>.<action>`, where `action` is the last
    /// dot-separated part of its command's id (`window.workspace.reset` is `<rows>.reset`). Unkeyed by default.
    pub fn automation_keys(mut self, face: impl Into<Arc<str>>, rows: impl Into<Arc<str>>) -> Self {
        self.keys = Some((face.into(), rows.into()));
        self
    }

    /// The header menu's command rows, in place of the default `WorkspaceCommands` rows.
    pub fn commands(mut self, rows: Vec<CommandRef>) -> Self {
        self.commands = Some(rows);
        self
    }

    /// How the select looks and how wide it is: a field as wide as the widest workspace name by default, or a quiet box
    /// as wide as the current one (`SelectLook::Quiet`). [`kind(SwitcherKind::Caps)`](WorkspaceSwitcher::kind) sets
    /// its own look and overrides this one.
    pub fn look(mut self, look: SelectLook) -> Self {
        self.look = look;
        self
    }

    /// How the current name is shown: as a select, or upper-cased on a compact face that opens the same list. `Caps`
    /// sets the face's look and overrides [`look`](WorkspaceSwitcher::look).
    pub fn kind(mut self, kind: SwitcherKind) -> Self {
        self.kind = kind;
        self
    }

    /// Shows the switcher and reports the workspace picked.
    pub fn show(self, ui: &mut Ui) -> WorkspaceSwitcherOutput {
        let WorkspaceSwitcher { set, commands, look, kind, keys } = self;
        // A header row, keyed under the rows key when the switcher has one.
        let row = |ui: &mut Ui, command: CommandRef| {
            let key = keys.as_ref().map(|(_, rows)| format!("{rows}.{}", command.id.rsplit('.').next().unwrap_or(command.id.as_str())));
            let mut item = MenuItem::command(command);
            if let Some(key) = key {
                item = item.automation_key(key);
            }
            item.show(ui);
        };
        let env = Env::of(ui);
        let words = env.words::<DockWords>();
        let named = set.builtin.iter().chain(&set.saved);
        // Both kinds show the one select over the same entries and header rows; `Caps` only changes the closed face: the
        // entry's closed label is its upper-cased name, while the list, type-ahead and the accessible value keep the name.
        let (entries, look): (Vec<Entry<String>>, SelectLook) = match kind {
            SwitcherKind::Select => (named.map(|w| Entry::new(w.id.clone(), w.name.clone())).collect(), look),
            SwitcherKind::Caps => {
                let folder = env.folder();
                (named.map(|w| Entry::new(w.id.clone(), w.name.clone()).closed_label(folder.to_upper(&w.name))).collect(), SelectLook::Caption)
            }
        };
        let mut select = Select::new(words.choose_workspace.clone(), Bind::given(set.current.clone()), &entries)
            .size(ControlSize::Sm)
            .sizing(Sizing::Content)
            .look(look)
            .header_menu(|ui, _| match &commands {
                Some(rows) => {
                    for command in rows {
                        row(ui, command.clone());
                    }
                }
                None => {
                    for ran in [WorkspaceCommands::Reset, WorkspaceCommands::New, WorkspaceCommands::Delete, WorkspaceCommands::Lock] {
                        if ran == WorkspaceCommands::Lock {
                            Divider::horizontal().show(ui);
                        }
                        row(ui, CommandRef::from(ran));
                    }
                }
            });
        if let Some((face, _)) = &keys {
            select = select.automation_key(face.clone());
        }
        let shown = select.show(ui);
        let switched = shown.value().cloned();
        WorkspaceSwitcherOutput { response: shown.response, switched }
    }
}
