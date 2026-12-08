//! The Library panel: three tiles (Themes, Icon sets, App-icon sets) to drill into, each level listing its files with
//! what each can do (Open, Use in, Show in apps, Delete), the library's file problems, and the notices of a suite choice
//! another app blocked. A theme shows the thumbnail of its two modes, its base, who uses it and whether the apps list
//! it; the built-in themes are read-only rows (Open, Use in) before the library's.
//!
//! The panel reads a [`LibraryState`] the host keeps current and sends [`LibraryAction`]s out. The host's
//! [`LibraryHost`] runs them on the suite client: Delete asks for confirmation on the window's dialog host, then sends
//! the store operation and shows the store's refusal at the item's row.

use crate::code::{Coded, Mark};
use crate::commands::WorkspaceCommands;
use crate::listing::{ThemeList, ThemeOrigin};
use crate::thumbnail::{Specimen, Specimens};
use craft_behavior::{IconId, keyed};
use craft_theme::code::base_code;
use craft_theme::{AppIconSetId, AppId, IconPackId, ThemeId};
use craft_theme_store::{AppIconsEntry, FileId, Op, PackEntry, Scope, SelectionChange, Snapshot, StoreError, SuiteClient};
use craft_ui::bars::BreadcrumbBar;
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{
    ActivateOn, Bind, CollectionEvent, Entry, Outbox, PlainData, Props as _, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _,
    Tracked,
};
use craft_ui::dialog::{DialogHost, DialogId, DialogResult, DialogStack, Prompt, StackDialog, dialog_id};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{List, ListRow, RowEvent, ThumbSize, TrailingFace, TrailingPart};
use craft_ui::menu::Menu;
use craft_ui::runtime::commands::{FireSource, fire};
use craft_ui::sections::{DialogRole, FooterButton, Section};
use craft_ui::style::TypeRole;
use egui::Ui;
use std::collections::BTreeMap;
use std::sync::Arc;

/// What a row of the Library panel asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LibraryAction {
    /// Open the library theme for editing.
    Open(ThemeId),
    /// Make the theme the choice of all apps or of one app (`scope`), for the modes it has.
    Use(ThemeId, Scope),
    /// Show the library theme in the apps' Appearance menus, or hide it there.
    ShowInApps(ThemeId, bool),
    /// Delete the library file, after a confirmation.
    Delete(FileId),
    /// Send the change another app's choice blocked again.
    ApplyMine,
    /// Send the change that failed again.
    Retry,
    /// Clear the conflict and failure notices.
    Dismiss,
}

/// What the Library panel shows; the host keeps it current with [`LibraryHost::refresh`].
#[derive(Clone, Default, PlainData)]
pub struct LibraryState {
    #[plain_data(assume = "a snapshot never changes; a new one replaces it")]
    snapshot: Option<Arc<Snapshot>>,
    #[plain_data(assume = "ids and text")]
    refused: Vec<(FileId, String)>,
    conflict: bool,
    failure: Option<String>,
    #[plain_data(assume = "thumbnails are shared and replaced whole")]
    specimens: Specimens,
    #[plain_data(assume = "rows of ids, names and shared thumbnails")]
    themes: Vec<ThemeRow>,
}

/// A library theme of the Themes level.
#[derive(Clone, Debug)]
struct ThemeRow {
    id: ThemeId,
    name: String,
    /// The code of the theme's base (`⊂ artcraft`).
    base: Option<String>,
    specimen: Option<Arc<Specimen>>,
    /// A built-in theme: read-only, always shown in apps.
    builtin: bool,
    /// The apps list the theme in their Appearance menus.
    in_apps: bool,
    /// Who uses the theme: all apps, or the apps with their own choice of it.
    used_by: Vec<Scope>,
}

/// Which level of the Library the panel shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PlainData)]
#[non_exhaustive]
pub enum LibraryLevel {
    /// The three tiles.
    #[default]
    Top,
    /// The library's themes.
    Themes,
    /// The library's icon packs.
    IconSets,
    /// The library's app-icon sets.
    AppIconSets,
}

impl LibraryLevel {
    const ALL: [LibraryLevel; 3] = [LibraryLevel::Themes, LibraryLevel::IconSets, LibraryLevel::AppIconSets];

    fn title(self) -> &'static str {
        match self {
            LibraryLevel::Top => "Library",
            LibraryLevel::Themes => "Themes",
            LibraryLevel::IconSets => "Icon sets",
            LibraryLevel::AppIconSets => "App-icon sets",
        }
    }

    fn tip(self) -> &'static str {
        match self {
            LibraryLevel::Top => "",
            LibraryLevel::Themes => "Theme files of the suite library",
            LibraryLevel::IconSets => "Icon packs of the suite library",
            LibraryLevel::AppIconSets => "App-icon sets of the suite library",
        }
    }

    /// The breadcrumb value of the level.
    fn at(self) -> u8 {
        self as u8
    }

    fn of(at: u8) -> LibraryLevel {
        [LibraryLevel::Top, LibraryLevel::Themes, LibraryLevel::IconSets, LibraryLevel::AppIconSets].get(usize::from(at)).copied().unwrap_or_default()
    }
}

impl LibraryState {
    /// The library's icon packs, as the last snapshot lists them.
    pub(crate) fn packs(&self) -> &[PackEntry] {
        self.snapshot.as_ref().map_or(&[], |snapshot| &snapshot.packs)
    }

    /// The library's name of the pack `id`, when the last snapshot lists it.
    pub(crate) fn pack_name(&self, id: &IconPackId) -> Option<&str> {
        self.packs().iter().find(|entry| entry.id == *id).map(|entry| entry.name.as_str())
    }

    /// How many library themes other than `this` name the pack `id`.
    pub(crate) fn naming(&self, id: &IconPackId, this: &ThemeId) -> usize {
        let Some(snapshot) = &self.snapshot else { return 0 };
        snapshot.index.iter().filter(|entry| entry.id != *this && entry.theme.icon_pack.as_ref() == Some(id)).count()
    }

    /// The library's app-icon sets, as the last snapshot lists them.
    pub(crate) fn app_icon_sets(&self) -> &[AppIconsEntry] {
        self.snapshot.as_ref().map_or(&[], |snapshot| &snapshot.app_icon_sets)
    }

    /// The library's name of the app-icon set `id`, when the last snapshot lists it.
    pub(crate) fn app_icon_set_name(&self, id: &AppIconSetId) -> Option<&str> {
        self.app_icon_sets().iter().find(|entry| entry.id == *id).map(|entry| entry.name.as_str())
    }

    /// How many library themes other than `this` name the app-icon set `id`.
    pub(crate) fn naming_app_icons(&self, id: &AppIconSetId, this: &ThemeId) -> usize {
        let Some(snapshot) = &self.snapshot else { return 0 };
        snapshot.index.iter().filter(|entry| entry.id != *this && entry.theme.app_icons.as_ref() == Some(id)).count()
    }

    fn refusal(&self, id: &FileId) -> Option<&str> {
        self.refused.iter().find(|(held, _)| held == id).map(|(_, reason)| reason.as_str())
    }
}

/// One listed file of the library.
struct Item {
    id: FileId,
    name: String,
    detail: String,
    in_suite: bool,
}

const OPEN: TrailingPart = TrailingPart::new(0);
const DELETE: TrailingPart = TrailingPart::new(2);
const SHOW: TrailingPart = TrailingPart::new(1);

fn packs_of(snapshot: &Snapshot) -> Vec<Item> {
    snapshot
        .packs
        .iter()
        .map(|entry| Item {
            id: FileId::IconPack(entry.id.clone()),
            name: entry.name.clone(),
            detail: format!("{} icons", entry.icons),
            in_suite: snapshot.active_packs.iter().any(|record| record.pack.id == entry.id),
        })
        .collect()
}

fn sets_of(snapshot: &Snapshot) -> Vec<Item> {
    snapshot
        .app_icon_sets
        .iter()
        .map(|entry| Item {
            id: FileId::AppIcons(entry.id.clone()),
            name: entry.name.clone(),
            detail: format!("{} apps", entry.apps),
            in_suite: snapshot.active_app_icons.iter().any(|record| record.set.id == entry.id),
        })
        .collect()
}

/// The words of who uses a theme: `All`, the app's name, or a count; the tooltip names them all.
fn used_by_words(users: &[Scope]) -> (String, String) {
    let name = |scope: &Scope| match scope {
        Scope::Suite => "All apps".to_owned(),
        Scope::App(app) => app.display_name(),
    };
    let all = users.iter().map(name).collect::<Vec<_>>().join(", ");
    let apps = users.iter().filter(|scope| matches!(scope, Scope::App(_))).count();
    let short = match (users.contains(&Scope::Suite), apps) {
        (true, 0) => "All".to_owned(),
        (true, count) => format!("All +{count}"),
        (false, 1) => users.iter().map(name).next().unwrap_or_default(),
        (false, count) => format!("{count} apps"),
    };
    (short, format!("Used by {all}"))
}

/// The panel's body: the notices, then the tiles or the level drilled into, scrolling vertically.
pub(crate) fn show(ui: &mut Ui, state: &Tracked<LibraryState>, level: &mut Tracked<LibraryLevel>, actions: &mut Outbox<'_, LibraryAction>) {
    let state: &LibraryState = state;
    let Some(snapshot) = state.snapshot.as_deref() else {
        Text::new("The library is not listed yet").shade(Shade::Faint).show(ui);
        return;
    };
    Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
        notices(ui, state, actions);
        let shown = **level;
        if shown == LibraryLevel::Top {
            tiles(ui, state, snapshot, level);
        } else {
            header(ui, shown, level);
            match shown {
                LibraryLevel::Themes => themes(ui, state, actions),
                LibraryLevel::IconSets => files(ui, shown.title(), packs_of(snapshot), state, actions),
                _ => files(ui, shown.title(), sets_of(snapshot), state, actions),
            }
        }
        if !snapshot.problems.is_empty() {
            Section::new("File problems").show(ui, |ui, _| {
                for problem in &snapshot.problems {
                    Text::new(problem.to_string()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                }
            });
        }
    });
}

/// The three tiles, each with how many files it holds and a tip; a click drills in.
fn tiles(ui: &mut Ui, state: &LibraryState, snapshot: &Snapshot, level: &mut Tracked<LibraryLevel>) {
    let counts = [state.themes.len(), snapshot.packs.len(), snapshot.app_icon_sets.len()];
    let rows: Vec<u64> = (0..LibraryLevel::ALL.len() as u64).collect();
    let source = keyed(&rows, |at: &u64| *at);
    let events = List::<u64>::new("Library")
        .natural_height(true)
        .select(SelectMode::None)
        .activate(ActivateOn::Click)
        .show_items(ui, &source, &mut |key, _| {
            let tile = LibraryLevel::ALL[*key as usize];
            ListRow::new(tile.title()).trailing(counts[*key as usize].to_string()).trailing_icon(IconId::new("info"), tile.tip())
        })
        .events;
    for event in events {
        if let CollectionEvent::Activate(key) = event {
            **level = LibraryLevel::ALL[key as usize];
        }
    }
}

/// Back and the crumbs `Library > <level>`.
fn header(ui: &mut Ui, shown: LibraryLevel, level: &mut Tracked<LibraryLevel>) {
    let crumbs = [Entry::new(LibraryLevel::Top.at(), LibraryLevel::Top.title()), Entry::new(shown.at(), shown.title())];
    Row::new().fill_width().show(ui, |ui, _| {
        if IconButton::new(IconId::new("chevron_left")).label("Back").tooltip("Back").show(ui).clicks > 0 {
            **level = LibraryLevel::Top;
        }
        if let Some(at) = BreadcrumbBar::new("Library", &crumbs).show(ui).picked {
            **level = LibraryLevel::of(at);
        }
    });
}

/// The library's themes: thumbnail, name, base and the suite's marks; a click opens the theme.
fn themes(ui: &mut Ui, state: &LibraryState, actions: &mut Outbox<'_, LibraryAction>) {
    if state.themes.is_empty() {
        Text::new("None in the library").shade(Shade::Faint).show(ui);
        return;
    }
    let rows: Vec<u64> = (0..state.themes.len() as u64).collect();
    let source = keyed(&rows, |at: &u64| *at);
    let out = List::<u64>::new("Themes").natural_height(true).select(SelectMode::None).activate(ActivateOn::Click).row_menu().show_items(
        ui,
        &source,
        &mut |key, _| {
            let theme = &state.themes[*key as usize];
            let mut based = theme.base.iter().flat_map(|base| [Coded::new([Mark::Base], base.clone())]).collect::<Vec<_>>();
            based.push(Coded::new([], ""));
            let specimen = theme.specimen.clone();
            let row = ListRow::new(theme.name.clone()).thumb(ThumbSize::Medium, move |cx, rect| {
                if let Some(specimen) = &specimen {
                    specimen.paint(cx, rect);
                }
            });
            let row = row.trailing_part(OPEN, TrailingFace::Icon(IconId::new("open").into()), format!("Open {}", theme.name));
            let row = match theme.builtin {
                true => row.trailing_icon(IconId::new("lock"), "Built-in"),
                false => {
                    let (icon, tip) = match theme.in_apps {
                        true => ("eye", format!("Hide {} in apps", theme.name)),
                        false => ("eye_off", format!("Show {} in apps", theme.name)),
                    };
                    row.trailing_part(SHOW, TrailingFace::Icon(IconId::new(icon).into()), tip).trailing_part(
                        DELETE,
                        TrailingFace::Icon(IconId::new("trash").into()),
                        format!("Delete {}", theme.name),
                    )
                }
            };
            let row = match theme.used_by.is_empty() {
                true => row,
                false => {
                    let (words, tip) = used_by_words(&theme.used_by);
                    row.trailing_named(words, tip)
                }
            };
            let row = based.iter().fold(row, |row, coded| match coded.text.is_empty() {
                true => coded.on_row(row),
                false => coded.on_row(row).trailing_named(coded.text.clone(), "base"),
            });
            below_refusal(row, state, &FileId::Theme(theme.id.clone()))
        },
    );
    for event in &out.events {
        match event {
            CollectionEvent::Activate(key) => actions.send(LibraryAction::Open(state.themes[*key as usize].id.clone())),
            CollectionEvent::Item(key, RowEvent::Trailing { part, .. }) => {
                let theme = &state.themes[*key as usize];
                match *part {
                    OPEN => actions.send(LibraryAction::Open(theme.id.clone())),
                    SHOW => actions.send(LibraryAction::ShowInApps(theme.id.clone(), !theme.in_apps)),
                    DELETE => {
                        let _ = fire(ui.ctx(), WorkspaceCommands::delete_from_library(&theme.id), FireSource::Pointer);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if let Some(request) = &out.menu {
        let theme = &state.themes[request.key as usize];
        let apps = craft_theme::suite_apps();
        let entries: Vec<Entry<Option<AppId>>> = [Entry::heading("Use in"), Entry::new(None, "All Apps")]
            .into_iter()
            .chain(apps.iter().map(|(id, name)| Entry::new(Some(id.clone()), *name)))
            .collect();
        if let Some(app) = Menu::context("Use in", &out.response).pick(ui, &entries).picked {
            let _ = fire(ui.ctx(), WorkspaceCommands::use_in(Some(&theme.id), app.as_ref()), FireSource::Pointer);
        }
    }
}

/// The store's refusal of the file's delete, under its row.
fn below_refusal<'a>(row: ListRow<'a>, state: &'a LibraryState, id: &FileId) -> ListRow<'a> {
    match state.refusal(id) {
        Some(reason) => row.below(Text::new(reason.to_owned()).role(TypeRole::Caption).shade(Shade::Muted), |_| {}),
        None => row,
    }
}

/// The icon packs or app-icon sets of the library.
fn files(ui: &mut Ui, title: &'static str, items: Vec<Item>, state: &LibraryState, actions: &mut Outbox<'_, LibraryAction>) {
    if items.is_empty() {
        Text::new("None in the library").shade(Shade::Faint).show(ui);
        return;
    }
    let rows: Vec<u64> = (0..items.len() as u64).collect();
    let source = keyed(&rows, |at: &u64| *at);
    let events = List::<u64>::new(title)
        .natural_height(true)
        .select(SelectMode::None)
        .show_items(ui, &source, &mut |key, _| {
            let item = &items[*key as usize];
            let detail = if item.in_suite { format!("{}, in suite", item.detail) } else { item.detail.clone() };
            let row = ListRow::new(item.name.clone()).trailing(detail).trailing_part(
                DELETE,
                TrailingFace::Icon(IconId::new("trash").into()),
                format!("Delete {}", item.name),
            );
            below_refusal(row, state, &item.id)
        })
        .events;
    for event in events {
        if let CollectionEvent::Item(key, RowEvent::Trailing { part: DELETE, .. }) = event {
            actions.send(LibraryAction::Delete(items[key as usize].id.clone()));
        }
    }
}

fn notices(ui: &mut Ui, state: &LibraryState, actions: &mut Outbox<'_, LibraryAction>) {
    if state.conflict {
        Text::new("Changed in another Craft app; your choice wasn't applied").role(TypeRole::Caption).show(ui);
        if Button::new("Apply mine").show(ui).clicks > 0 {
            actions.send(LibraryAction::ApplyMine);
        }
    }
    if let Some(reason) = &state.failure {
        Text::new(format!("The choice was not saved: {reason}")).role(TypeRole::Caption).show(ui);
        if Button::new("Retry").show(ui).clicks > 0 {
            actions.send(LibraryAction::Retry);
        }
    }
    if (state.conflict || state.failure.is_some()) && Button::new("Dismiss").show(ui).clicks > 0 {
        actions.send(LibraryAction::Dismiss);
    }
}

/// Whether the theme a delete is about has unsaved changes in an open document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Unsaved {
    /// No open document holds changes to it.
    No,
    /// An open document other than the shown one holds changes.
    Hidden,
    /// The shown document holds changes; the question offers Save As… first.
    Shown,
}

/// What the delete question was answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeleteAnswer {
    /// Delete the file.
    Delete,
    /// Keep the file and save the shown document's changes under a new name first.
    SaveAs,
}

/// The question Delete asks before it sends the operation.
pub struct DeleteDialog {
    id: DialogId,
    name: String,
    unsaved: Unsaved,
    open: bool,
}

impl DeleteDialog {
    /// The answers in footer order and what each means; the last is Cancel.
    fn answers(&self) -> Vec<(&'static str, DialogRole, Option<DeleteAnswer>)> {
        let mut answers = Vec::new();
        match self.unsaved {
            Unsaved::Shown => {
                answers.push(("Save As…", DialogRole::Alternative, Some(DeleteAnswer::SaveAs)));
                answers.push(("Delete Anyway", DialogRole::Destructive, Some(DeleteAnswer::Delete)));
            }
            _ => answers.push(("Delete", DialogRole::Destructive, Some(DeleteAnswer::Delete))),
        }
        answers.push(("Cancel", DialogRole::Cancel, None));
        answers
    }

    fn message(&self) -> String {
        match self.unsaved {
            Unsaved::No => format!("Delete “{}” from the library? The file is removed.", self.name),
            _ => format!("“{}” has unsaved changes. Delete it from the library anyway? The file is removed and the changes are lost.", self.name),
        }
    }
}

impl StackDialog for DeleteDialog {
    type Result = DeleteAnswer;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<DeleteAnswer>> {
        let answers = self.answers();
        let buttons: Vec<FooterButton> = answers.iter().map(|(label, role, _)| FooterButton::new(*label, *role)).collect();
        let shown = Prompt::new("Delete from the library", self.message()).answers(buttons).opened(Bind::bound(&mut self.open)).show(ui);
        match (shown.picked, shown.closed) {
            (Some(at), _) => Some(answers[at].2.map_or(DialogResult::Cancel, DialogResult::Ok)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn key(&self) -> Option<&str> {
        Some("theme.library.delete")
    }
}

/// What the dialog host's answers asked the window for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DialogOutcome {
    /// A delete was sent: the library state shows it is gone or refused once the store answers.
    pub sent: bool,
    /// Save As… was picked: the window runs [`ThemeCommands::SaveAs`](crate::ThemeCommands::SaveAs) on the shown document.
    pub save_as: bool,
    /// The file the delete question was about, when it was answered with anything but Delete.
    pub declined: Option<FileId>,
}

/// The host's side of the Library panel: runs the panel's actions on the suite client, asks the delete question on
/// the dialog host and keeps the store's refusals.
#[derive(Default)]
pub struct LibraryHost {
    /// The file the delete question is about, once the dialog is asked for.
    confirming: Option<FileId>,
    asked: Option<DeleteDialog>,
    /// Delete requests in flight, by request.
    deleting: BTreeMap<u64, FileId>,
    /// Show in apps requests in flight, by request.
    showing: BTreeMap<u64, FileId>,
    refused: Vec<(FileId, String)>,
}

impl LibraryHost {
    /// Nothing asked.
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs `action`. Returns the theme an Open asks the host to show.
    pub fn run(&mut self, action: LibraryAction, client: &mut SuiteClient, unsaved: &dyn Fn(&ThemeId) -> Unsaved) -> Option<ThemeId> {
        match action {
            LibraryAction::Open(id) => return Some(id),
            LibraryAction::Use(id, scope) => {
                let variants = craft_theme::builtins()
                    .iter()
                    .find(|theme| theme.id == id)
                    .map(|theme| theme.variants)
                    .or_else(|| client.snapshot().index.iter().find(|entry| entry.id == id).map(|entry| entry.theme.variants));
                if let Some(variants) = variants {
                    client.change(scope, SelectionChange::use_theme(id, variants));
                }
            }
            LibraryAction::ShowInApps(id, shown) => {
                let request = client.show_in_apps(id.clone(), shown);
                self.refused.retain(|(held, _)| *held != FileId::Theme(id.clone()));
                self.showing.insert(request, FileId::Theme(id));
            }
            LibraryAction::Delete(id) => {
                let name = name_of(client.snapshot(), &id);
                let unsaved = match &id {
                    FileId::Theme(theme) => unsaved(theme),
                    _ => Unsaved::No,
                };
                self.asked = Some(DeleteDialog { id: dialog_id("theme.library.delete"), name, unsaved, open: true });
                self.confirming = Some(id);
            }
            LibraryAction::ApplyMine => client.apply_mine(),
            LibraryAction::Retry => client.retry(),
            LibraryAction::Dismiss => client.dismiss(),
        }
        None
    }

    /// Opens the delete question asked for on `host` and sends the delete when it is confirmed.
    pub fn on_dialog_host(&mut self, host: &mut DialogHost, client: &SuiteClient) -> DialogOutcome {
        let mut outcome = DialogOutcome::default();
        if let Some(dialog) = self.asked.take() {
            host.open(dialog);
        }
        if let Some(result) = host.take::<DeleteDialog>() {
            let Some(id) = self.confirming.take() else { return outcome };
            match result.ok() {
                Some(DeleteAnswer::SaveAs) => {
                    outcome.save_as = true;
                    outcome.declined = Some(id);
                }
                Some(DeleteAnswer::Delete) => {
                    self.refused.retain(|(held, _)| *held != id);
                    let op = match &id {
                        FileId::Theme(id) => Op::Delete(id.clone()),
                        FileId::IconPack(id) => Op::DeletePack(id.clone()),
                        FileId::AppIcons(id) => Op::DeleteAppIcons(id.clone()),
                        _ => return outcome,
                    };
                    let request = client.watch().request(op);
                    self.deleting.insert(request, id);
                    outcome.sent = true;
                }
                None => outcome.declined = Some(id),
            }
        }
        outcome
    }

    /// Takes the results of the deletes in flight: an error is kept as the refusal shown at the item's row. Returns the
    /// deletes that landed, with how each went.
    pub fn poll(&mut self, client: &SuiteClient) -> Vec<(FileId, Result<(), StoreError>)> {
        let mut landed = Vec::new();
        let snapshot = client.snapshot();
        let requests: Vec<u64> = self.deleting.keys().copied().collect();
        for request in requests {
            let Some(result) = snapshot.result(request) else { continue };
            let Some(id) = self.deleting.remove(&request) else { continue };
            if let Err(error) = result {
                self.refused.push((id.clone(), refusal_words(error)));
            }
            landed.push((id, result.as_ref().map(|_| ()).map_err(Clone::clone)));
        }
        let requests: Vec<u64> = self.showing.keys().copied().collect();
        for request in requests {
            let Some(result) = snapshot.result(request) else { continue };
            let Some(id) = self.showing.remove(&request) else { continue };
            self.refused.retain(|(held, _)| *held != id);
            if let Err(error) = result {
                self.refused.push((id, refusal_words(error)));
            }
        }
        landed
    }

    /// Makes `state` show the client's latest snapshot, choice and notices, and the thumbnails and bases of the
    /// library themes of `list`. The window calls it when the store synced, an action ran or a delete was sent or
    /// answered, not every frame.
    pub fn refresh(&mut self, state: &mut Tracked<LibraryState>, client: &SuiteClient, list: &ThemeList) {
        let snapshot = Arc::clone(client.snapshot());
        let present = |id: &FileId| match id {
            FileId::Theme(id) => snapshot.index.iter().any(|entry| entry.id == *id),
            FileId::IconPack(id) => snapshot.packs.iter().any(|entry| entry.id == *id),
            FileId::AppIcons(id) => snapshot.app_icon_sets.iter().any(|entry| entry.id == *id),
            _ => false,
        };
        self.refused.retain(|(id, _)| present(id));
        let specimens = Specimens::of_list(list, &state.specimens);
        let accepted = client.accepted();
        let in_apps = accepted.shown_in_apps();
        // The library's themes first, then the read-only built-ins.
        let library = list.iter().filter(|listed| matches!(listed.origin, ThemeOrigin::Library(_)));
        let builtins = list.iter().filter(|listed| matches!(listed.origin, ThemeOrigin::Builtin));
        let themes = library
            .chain(builtins)
            .map(|listed| ThemeRow {
                id: listed.id.clone(),
                name: listed.name.clone(),
                base: listed.theme.based_on.as_ref().map(|base| base_code(base.id.as_str())),
                specimen: specimens.get(listed.id.as_str()).cloned(),
                builtin: matches!(listed.origin, ThemeOrigin::Builtin),
                in_apps: in_apps.contains(&listed.id),
                used_by: accepted.users(&listed.id),
            })
            .collect();
        **state = LibraryState {
            refused: self.refused.clone(),
            conflict: client.conflict().is_some(),
            failure: client.failure().map(|(_, _, error)| error.to_string()),
            snapshot: Some(snapshot),
            specimens,
            themes,
        };
    }
}

fn refusal_words(error: &StoreError) -> String {
    error.to_string()
}

fn name_of(snapshot: &Snapshot, id: &FileId) -> String {
    let found = match id {
        FileId::Theme(id) => snapshot.index.iter().find(|entry| entry.id == *id).map(|entry| entry.name.clone()),
        FileId::IconPack(id) => snapshot.packs.iter().find(|entry| entry.id == *id).map(|entry| entry.name.clone()),
        FileId::AppIcons(id) => snapshot.app_icon_sets.iter().find(|entry| entry.id == *id).map(|entry| entry.name.clone()),
        _ => None,
    };
    found.unwrap_or_else(|| id.as_str().to_owned())
}
