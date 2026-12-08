//! The workspace commands of the Edit and Theme menus: they act on the selection, the app scope and the shown draft.
//! The host routes them to [`ThemeWorkspace::run`] and takes their states from [`ThemeWorkspace::command_states`].
//! [`ThemeWorkspace::copy`] answers Edit › Copy while no text part takes it.

use crate::library::LibraryAction;
use crate::listing::{ThemeList, ThemeOrigin};
use crate::selection::Selection;
use crate::session::{SessionEdit, SessionKey};
use crate::subject::ThemeWorkspace;
use craft_theme::edit::base_diff;
use craft_theme::edit::{Edit, Key, Meta, Value, read};
use craft_theme::{AppId, Contrast, Mode, ThemeDef, ThemeId, Variants, resolve};
use craft_theme_store::{FileId, Scope};
use craft_ui::contract::CommandSet;
use craft_ui::runtime::commands::{CommandRef, CommandState, CommandStates};

/// The theme workspace's commands in the Edit and Theme menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CommandSet)]
#[command(prefix = "themeWorkspace")]
#[non_exhaustive]
pub enum WorkspaceCommands {
    /// Copies the code of the selected role or seed (`state.selected`, `accent`).
    #[command(label = "Copy Code")]
    CopyCode,
    /// Edits values for every app.
    #[command(label = "All Apps")]
    ScopeAll,
    /// Edits the values of one app, named by the `app` parameter ([`WorkspaceCommands::scope`]).
    #[command(label = "App")]
    Scope,
    /// Removes every value the app in scope sets, as one step.
    #[command(label = "Remove App Values")]
    RemoveAppValues,
    /// The theme has a light and a dark mode.
    #[command(label = "Light and Dark")]
    VariantsBoth,
    /// The theme has a light mode only.
    #[command(label = "Light Only")]
    VariantsLight,
    /// The theme has a dark mode only.
    #[command(label = "Dark Only")]
    VariantsDark,
    /// Makes a theme the choice of all apps (no `app` parameter) or of one app, for the modes it has: the theme the
    /// `theme` parameter names ([`WorkspaceCommands::use_in`]), else the shown one.
    #[command(label = "Use in")]
    UseIn,
    /// Deletes a library theme from the library, after a confirmation: the one the `theme` parameter names
    /// ([`WorkspaceCommands::delete_from_library`]), else the shown one.
    #[command(label = "Delete")]
    DeleteFromLibrary,
    /// Opens the Fix Contrast dialog.
    #[command(label = "Fix Contrast\u{2026}")]
    FixContrast,
    /// Copies the failing pairs, one per line.
    #[command(label = "Copy Report")]
    CopyReport,
    /// Lists the changes since the saved theme.
    #[command(label = "Since Saved")]
    ChangesSinceSaved,
    /// Lists the changes since the base theme.
    #[command(label = "Since Base")]
    ChangesSinceBase,
    /// Reverts every change since the saved theme, as one step.
    #[command(label = "Revert All")]
    RevertAll,
    /// Reverts every change since the base theme, as one step.
    #[command(label = "Revert All to Base")]
    RevertAllToBase,
    /// Focuses the Roles panel's search field.
    #[command(label = "Find\u{2026}", default = "Cmd+F")]
    Find,
    /// Steps the selection back to the one before.
    #[command(label = "Back", default = "Cmd+Alt+[")]
    Back,
    /// Steps the selection forward again after a Back.
    #[command(label = "Forward", default = "Cmd+Alt+]")]
    Forward,
}

impl WorkspaceCommands {
    /// The Variants items, in menu order, with the variants each sets.
    pub const VARIANTS: [(WorkspaceCommands, Variants); 3] = [
        (WorkspaceCommands::VariantsBoth, Variants::Both),
        (WorkspaceCommands::VariantsLight, Variants::LightOnly),
        (WorkspaceCommands::VariantsDark, Variants::DarkOnly),
    ];

    /// The Scope item of `app`.
    pub fn scope(app: &AppId) -> CommandRef {
        CommandRef::with_params(WorkspaceCommands::Scope.id(), serde_json::json!({ "app": app.as_str() }))
    }

    /// The Scope item of all apps.
    pub fn scope_all() -> CommandRef {
        CommandRef::new(WorkspaceCommands::ScopeAll.id())
    }

    /// The Use in item of the theme `theme` (the shown one when `None`) for `app` (all apps when `None`).
    pub fn use_in(theme: Option<&ThemeId>, app: Option<&AppId>) -> CommandRef {
        let mut params = serde_json::Map::new();
        if let Some(theme) = theme {
            params.insert("theme".into(), theme.as_str().into());
        }
        if let Some(app) = app {
            params.insert("app".into(), app.as_str().into());
        }
        CommandRef::with_params(WorkspaceCommands::UseIn.id(), serde_json::Value::Object(params))
    }

    /// The Delete item of the library theme `id`.
    pub fn delete_from_library(id: &ThemeId) -> CommandRef {
        CommandRef::with_params(WorkspaceCommands::DeleteFromLibrary.id(), serde_json::json!({ "theme": id.as_str() }))
    }

    /// The theme a Use in or Delete item names.
    fn theme_of(command: &CommandRef) -> Option<ThemeId> {
        command.params.get("theme")?.as_str().and_then(|theme| ThemeId::parse(theme).ok())
    }

    /// The app a Scope item names.
    pub fn app_of(command: &CommandRef) -> Option<AppId> {
        command.params.get("app")?.as_str().and_then(|app| AppId::parse(app).ok())
    }
}

impl ThemeWorkspace {
    /// The states of the workspace commands for the document `shown`, the apps the Scope menu lists (`apps`), the
    /// listed themes and the contrast `issues` the status bar counts: enabled, checked, and Remove App Values' title
    /// naming the app.
    pub fn command_states(&self, states: &mut CommandStates, shown: &SessionKey, apps: &[AppId], list: &ThemeList, issues: usize) {
        let session = self.sessions.get(shown);
        let draft = session.map(|session| &***session.draft());
        let editable = session.is_some_and(|session| !session.is_read_only());
        let selection = self.selection.get();
        states.set(WorkspaceCommands::CopyCode, CommandState::new().enabled(code_of(selection).is_some()));
        let app = (*self.app).clone();
        states.set(WorkspaceCommands::ScopeAll, CommandState::new().checked(app.is_none()));
        for listed in apps {
            states.set(WorkspaceCommands::scope(listed), CommandState::new().checked(app.as_ref() == Some(listed)));
        }
        let has_values = app.as_ref().is_some_and(|app| draft.is_some_and(|theme| theme.apps.contains_key(app)));
        let remove = match &app {
            Some(app) => CommandState::new().enabled(editable && has_values).title(format!("Remove {app} Values")),
            None => CommandState::new().enabled(false),
        };
        states.set(WorkspaceCommands::RemoveAppValues, remove);
        for (command, variants) in WorkspaceCommands::VARIANTS {
            states.set(command, CommandState::new().enabled(editable).checked(draft.is_some_and(|theme| theme.variants == variants)));
        }
        let in_library = matches!(shown, SessionKey::Theme(id) if matches!(list.get(id).map(|listed| listed.origin), Some(ThemeOrigin::Library(_))));
        let saved = session.is_some_and(|session| !session.is_dirty());
        let usable = matches!(shown, SessionKey::Theme(_)) && saved;
        states.set(WorkspaceCommands::use_in(None, None), CommandState::new().enabled(usable));
        for listed in apps {
            states.set(WorkspaceCommands::use_in(None, Some(listed)), CommandState::new().enabled(usable));
        }
        states.set(WorkspaceCommands::DeleteFromLibrary, CommandState::new().enabled(in_library));
        for listed in list.iter() {
            let saved = self.sessions.get(&listed.id).is_none_or(|session| !session.is_dirty());
            states.set(WorkspaceCommands::use_in(Some(&listed.id), None), CommandState::new().enabled(saved));
            for app in apps {
                states.set(WorkspaceCommands::use_in(Some(&listed.id), Some(app)), CommandState::new().enabled(saved));
            }
            if matches!(listed.origin, ThemeOrigin::Library(_)) {
                states.set(WorkspaceCommands::delete_from_library(&listed.id), CommandState::new().enabled(true));
            }
        }
        states.set(WorkspaceCommands::FixContrast, CommandState::new().enabled(editable && issues > 0));
        let to_base = draft.zip((*self.base).as_deref()).is_some_and(|(draft, base)| !base_diff(base, draft).is_empty());
        states.set(WorkspaceCommands::RevertAllToBase, CommandState::new().enabled(editable && to_base));
        states.set(WorkspaceCommands::Back, CommandState::new().enabled(self.selection.can_back()));
        states.set(WorkspaceCommands::Forward, CommandState::new().enabled(self.selection.can_forward()));
    }

    /// Runs `command` on the document `shown`: the scope and the library action change the workspace, the others edit
    /// the draft as one step. Returns text for the clipboard (Copy Code).
    pub fn run(&mut self, command: &CommandRef, shown: &SessionKey, contrast: Contrast) -> Option<String> {
        let workspace_command = WorkspaceCommands::from_ref(command)?;
        match workspace_command {
            WorkspaceCommands::CopyCode => return code_of(self.selection.get()),
            WorkspaceCommands::ScopeAll => self.set_app(None),
            WorkspaceCommands::Scope => self.set_app(WorkspaceCommands::app_of(command)),
            WorkspaceCommands::RemoveAppValues => {
                if let Some(app) = (*self.app).clone() {
                    self.edit(shown, Edit::RemoveApp(app.clone()), &format!("Remove {app} Values"));
                }
            }
            WorkspaceCommands::VariantsBoth | WorkspaceCommands::VariantsLight | WorkspaceCommands::VariantsDark => {
                if let Some((_, variants)) = WorkspaceCommands::VARIANTS.into_iter().find(|(c, _)| *c == workspace_command) {
                    self.edit(shown, Edit::SetMeta(Meta::Variants(variants)), "Variants");
                }
            }
            WorkspaceCommands::UseIn => {
                let named = WorkspaceCommands::theme_of(command);
                if let Some(id) = named.or_else(|| if let SessionKey::Theme(id) = shown { Some(id.clone()) } else { None }) {
                    let scope = WorkspaceCommands::app_of(command).map_or(Scope::Suite, Scope::App);
                    self.library_actions.push(LibraryAction::Use(id, scope));
                }
            }
            WorkspaceCommands::FixContrast => self.fix_contrast.edit(|open| *open = true),
            WorkspaceCommands::CopyReport => {
                let theme = self.sessions.get(shown)?.shown();
                return Some(craft_theme::report::issues_text(theme, (*self.app).as_ref(), &self.sizes, contrast));
            }
            WorkspaceCommands::ChangesSinceSaved => self.changes_against.edit(|since| *since = crate::changes::Since::Saved),
            WorkspaceCommands::ChangesSinceBase => self.changes_against.edit(|since| *since = crate::changes::Since::Base),
            WorkspaceCommands::RevertAll => self.apply(shown, vec![SessionEdit::revert_all("Revert all changes")]),
            WorkspaceCommands::DeleteFromLibrary => {
                let named = WorkspaceCommands::theme_of(command);
                if let Some(id) = named.or_else(|| if let SessionKey::Theme(id) = shown { Some(id.clone()) } else { None }) {
                    self.library_actions.push(LibraryAction::Delete(FileId::Theme(id)));
                }
            }
            WorkspaceCommands::RevertAllToBase => {
                let changes = (*self.base)
                    .as_deref()
                    .zip(self.sessions.get(shown))
                    .map(|(base, session)| base_diff(base, &***session.draft()))
                    .unwrap_or_default();
                if !changes.is_empty() {
                    self.apply(shown, vec![SessionEdit::revert_changes(changes, "Revert all changes since base")]);
                }
            }
            WorkspaceCommands::Find => self.find.edit(|find| *find = true),
            WorkspaceCommands::Back => {
                self.selection.edit(|selected| {
                    selected.back();
                });
            }
            WorkspaceCommands::Forward => {
                self.selection.edit(|selected| {
                    selected.forward();
                });
            }
        }
        None
    }

    /// Edit › Copy with a value selected and no text part taking it: the hex of the selected role or seed in `mode`,
    /// as the shown draft resolves it. `None` when the selection has no colour.
    pub fn copy(&self, shown: &SessionKey, mode: Mode) -> Option<String> {
        let session = self.sessions.get(shown)?;
        let theme: &ThemeDef = session.shown();
        let selection = self.selection.get();
        let color = match selection {
            Selection::Seed(seed) => {
                let value = read(theme, &Key::ModeSeed(mode, *seed)).or_else(|| read(theme, &Key::Seed(*seed)));
                let Some(Value::Color(color)) = value else { return None };
                color
            }
            _ => {
                let role = selection.role()?;
                let appearance = craft_theme::Appearance {
                    mode,
                    contrast: craft_theme::Contrast::Standard,
                    size: Default::default(),
                    text_size: Default::default(),
                    reduced_motion: false,
                };
                resolve(theme, appearance, (*self.app).as_ref()).tokens.color(role)
            }
        };
        Some(color.to_hex())
    }

    fn set_app(&mut self, app: Option<AppId>) {
        if *self.app != app {
            *self.app = app;
        }
    }

    /// Writes `edit` to the draft of `shown` as one step labelled `label`; a refusal stays on the session.
    fn edit(&mut self, shown: &SessionKey, edit: Edit, label: &str) {
        if let Some(session) = self.sessions.get_mut(shown).filter(|session| !session.is_read_only()) {
            // A refused edit is kept on the session's refusal, which the panels show.
            let _ = session.edit(SessionEdit::set(edit, label.to_owned()));
        }
    }
}

/// The code Copy Code copies for `selection`: a role's or a seed's.
fn code_of(selection: &Selection) -> Option<String> {
    match selection {
        Selection::Seed(seed) => Some(craft_theme::code::seed_code(*seed).to_owned()),
        _ => selection.role().map(|role| role.path().to_owned()),
    }
}
