//! `WorkspaceSwitcher`: a select over the workspace set's names with the workspace commands in its list.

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
    /// A compact caption-role text button showing the name upper-cased for the interface language; it opens the same list.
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
}

impl<'a, P> WorkspaceSwitcher<'a, P> {
    /// A switcher over `set`.
    pub fn new(set: &'a WorkspaceSet<P>) -> Self {
        WorkspaceSwitcher { set, commands: None, look: SelectLook::Field, kind: SwitcherKind::default() }
    }

    /// The header menu's command rows, in place of the default `WorkspaceCommands` rows.
    pub fn commands(mut self, rows: Vec<CommandRef>) -> Self {
        self.commands = Some(rows);
        self
    }

    /// How the select looks and how wide it is: a field as wide as the widest workspace name by default, or a quiet box
    /// as wide as the current one (`SelectLook::Quiet`).
    pub fn look(mut self, look: SelectLook) -> Self {
        self.look = look;
        self
    }

    /// How the current name is shown: as a select, or upper-cased in a compact caption button that opens the same list.
    pub fn kind(mut self, kind: SwitcherKind) -> Self {
        self.kind = kind;
        self
    }

    /// Shows the switcher and reports the workspace picked.
    pub fn show(self, ui: &mut Ui) -> WorkspaceSwitcherOutput {
        let WorkspaceSwitcher { set, commands, look, kind } = self;
        let _ = kind; // P3(shell-w3): sh.C8
        let words = Env::of(ui).words::<DockWords>();
        let entries: Vec<Entry<String>> = set.builtin.iter().chain(&set.saved).map(|w| Entry::new(w.id.clone(), w.name.clone())).collect();
        let shown = Select::new(words.choose_workspace.clone(), Bind::given(set.current.clone()), &entries)
            .size(ControlSize::Sm)
            .sizing(Sizing::Content)
            .look(look)
            .header_menu(|ui, _| match &commands {
                Some(rows) => {
                    for row in rows {
                        MenuItem::command(row.clone()).show(ui);
                    }
                }
                None => {
                    for ran in [WorkspaceCommands::Reset, WorkspaceCommands::New, WorkspaceCommands::Delete, WorkspaceCommands::Lock] {
                        if ran == WorkspaceCommands::Lock {
                            Divider::horizontal().show(ui);
                        }
                        MenuItem::command(ran).show(ui);
                    }
                }
            })
            .show(ui);
        let switched = shown.value().cloned();
        WorkspaceSwitcherOutput { response: shown.response, switched }
    }
}
