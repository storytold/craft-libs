//! `WorkspaceSwitcher`: a select over the workspace set's names with the workspace commands in its list, or with
//! `SwitcherKind::Caps` a compact upper-cased face that opens the same list.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::buttons::Button;
use crate::contract::{Bind, Entry, NoValue, Outcome, Props as _, Show as _, Sizing, clicked};
use crate::display::Divider;
use crate::docking::{DockWords, WorkspaceCommands};
use crate::menu::MenuItem;
use crate::pickers::{Select, SelectLook};
use crate::primitives::{HAlign, IconSpec};
use crate::runtime::commands::CommandRef;
use crate::runtime::env::Env;
use craft_behavior::IconId;
use craft_behavior::dock::WorkspaceSet;
use craft_theme::{ControlSize, Variant};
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
#[non_exhaustive]
pub enum SwitcherKind {
    /// A select showing the name as it is.
    #[default]
    Select,
    /// A compact caption-role face (`SelectLook::Caption`) showing the name upper-cased for the interface language; it
    /// opens the same list, which shows the names as they are.
    Caps,
    /// The upper-cased name as a label with the workspaces glyph after it in place of the chevron, on no box
    /// (`SelectLook::Mark`): an app header's switcher that reads as the workspace's name.
    CapsMark,
}

/// Where a [`WorkspaceSwitcher`]'s command rows show in its open list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SwitcherActions {
    /// In the menu the list's More options button opens.
    #[default]
    Menu,
    /// Under the workspace names, after a rule, directly in the list: an app header's workspace menu.
    Inline,
}

/// The switcher at the end of an options bar: a small select showing the current workspace's name. Its list has the
/// built-in and saved workspaces, and the More options button in the list's header opens Reset, New, Delete and Lock
/// Workspace as the `WorkspaceCommands` rows; with [`SwitcherActions::Inline`] those rows stand under the names
/// instead. A row fires its command, which the host takes with its other app commands and runs with `run_workspace`;
/// an inline row closes the list. The host switches with `WorkspaceSet::select`. The switcher edits nothing.
#[must_use = "show the switcher with `show`"]
#[derive(crate::contract::Pattern)]
#[pattern(probe(WorkspaceSwitcher<'static, u32>))]
pub struct WorkspaceSwitcher<'a, P> {
    set: &'a WorkspaceSet<P>,
    /// The header menu's command rows in place of the default ones ([`WorkspaceSwitcher::commands`]).
    commands: Option<Vec<CommandRef>>,
    look: SelectLook,
    kind: SwitcherKind,
    actions: SwitcherActions,
    /// The face's script name and the key the header rows are keyed under ([`WorkspaceSwitcher::automation_keys`]).
    keys: Option<(Arc<str>, Arc<str>)>,
}

impl<'a, P> WorkspaceSwitcher<'a, P> {
    /// A switcher over `set`.
    pub fn new(set: &'a WorkspaceSet<P>) -> Self {
        WorkspaceSwitcher {
            set,
            commands: None,
            look: SelectLook::Field,
            kind: SwitcherKind::default(),
            actions: SwitcherActions::default(),
            keys: None,
        }
    }

    /// Where the command rows show: behind the list's More options button by default, or under the names.
    pub fn actions(mut self, actions: SwitcherActions) -> Self {
        self.actions = actions;
        self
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
        let WorkspaceSwitcher { set, commands, look, kind, actions, keys } = self;
        // The command rows, each with whether a rule goes before it.
        let rows: Vec<(CommandRef, bool)> = match commands {
            Some(rows) => rows.into_iter().map(|command| (command, false)).collect(),
            None => [WorkspaceCommands::Reset, WorkspaceCommands::New, WorkspaceCommands::Delete, WorkspaceCommands::Lock]
                .into_iter()
                .map(|ran| {
                    let rule = ran == WorkspaceCommands::Lock;
                    (CommandRef::from(ran), rule)
                })
                .collect(),
        };
        // A row's key, under the rows key when the switcher has one.
        let key_of =
            |command: &CommandRef| keys.as_ref().map(|(_, rows)| format!("{rows}.{}", command.id.rsplit('.').next().unwrap_or(command.id.as_str())));
        let env = Env::of(ui);
        let words = env.words::<DockWords>();
        // The set's own order (`WorkspaceSet::order`), as every list of its workspaces takes it.
        let named = set.listed().into_iter();
        // Both kinds show the one select over the same entries and header rows; `Caps` only changes the closed face: the
        // entry's closed label is its upper-cased name, while the list, type-ahead and the accessible value keep the name.
        let (entries, look): (Vec<Entry<String>>, SelectLook) = match kind {
            SwitcherKind::Select => (named.map(|w| Entry::new(w.id.clone(), w.title().to_owned())).collect(), look),
            SwitcherKind::Caps | SwitcherKind::CapsMark => {
                let folder = env.folder();
                let look = if kind == SwitcherKind::Caps { SelectLook::Caption } else { SelectLook::Mark };
                (named.map(|w| Entry::new(w.id.clone(), w.title().to_owned()).closed_label(folder.to_upper(w.title()))).collect(), look)
            }
        };
        let mut select = Select::new(words.choose_workspace.clone(), Bind::given(set.current.clone()), &entries)
            .size(ControlSize::Sm)
            .sizing(Sizing::Content)
            .look(look)
            .mark(IconSpec::svg(IconId::new("workspaces")));
        select = match actions {
            SwitcherActions::Menu => select.header_menu(|ui, _| {
                for (command, rule) in &rows {
                    if *rule {
                        Divider::horizontal().show(ui);
                    }
                    let mut item = MenuItem::command(command.clone());
                    if let Some(key) = key_of(command) {
                        item = item.automation_key(key);
                    }
                    item.show(ui);
                }
            }),
            // Full-width rows that name their command at the reading start, as the list's own rows do.
            SwitcherActions::Inline => select.list_actions(|ui, _| {
                let mut ran = false;
                for (command, rule) in &rows {
                    if *rule {
                        Divider::horizontal().show(ui);
                    }
                    let mut button = Button::command(command.clone()).variant(Variant::GHOST).sizing(Sizing::FillWidth).align(HAlign::Start);
                    if let Some(key) = key_of(command) {
                        button = button.automation_key(key);
                    }
                    ran |= clicked(&button.show(ui));
                }
                ran
            }),
        };
        if let Some((face, _)) = &keys {
            select = select.automation_key(face.clone());
        }
        let shown = select.show(ui);
        let switched = shown.value().cloned();
        WorkspaceSwitcherOutput { response: shown.response, switched }
    }
}
