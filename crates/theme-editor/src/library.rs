//! The Library panel: the suite library's themes, icon packs and app-icon sets with what each can do (Open, Use in
//! apps, Delete), the library's file problems, and the notices of a suite choice another app blocked.
//!
//! The panel reads a [`LibraryState`] the host keeps current and sends [`LibraryAction`]s out. The host's
//! [`LibraryHost`] runs them on the suite client: Delete asks for confirmation on the window's dialog host, then sends
//! the store operation and shows the store's refusal at the item's row.

use craft_behavior::{IconId, keyed};
use craft_theme::{AppIconSetId, IconPackId, SuiteChoice, ThemeId, Variants};
use craft_theme_store::{AppIconsEntry, FileId, Op, PackEntry, SelectionChange, Snapshot, StoreError, SuiteClient};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, CollectionEvent, Outbox, PlainData, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Tracked};
use craft_ui::dialog::{DialogHost, DialogId, DialogResult, DialogStack, Prompt, StackDialog, dialog_id};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Stack;
use craft_ui::list::{List, ListRow, RowEvent, TrailingFace, TrailingPart};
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
    /// Make the theme the suite's choice for the modes it has.
    Use(ThemeId),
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
    #[plain_data(assume = "a value type of plain fields")]
    shown: SuiteChoice,
    #[plain_data(assume = "ids and text")]
    refused: Vec<(FileId, String)>,
    conflict: bool,
    failure: Option<String>,
}

impl LibraryState {
    fn same_as(&self, other: &LibraryState) -> bool {
        self.snapshot.as_ref().map(|s| s.generation) == other.snapshot.as_ref().map(|s| s.generation)
            && self.shown == other.shown
            && self.refused == other.refused
            && self.conflict == other.conflict
            && self.failure == other.failure
    }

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
const USE: TrailingPart = TrailingPart::new(1);
const DELETE: TrailingPart = TrailingPart::new(2);

/// The panel's text for a part's name.
const IN_SUITE: &str = "in suite";

fn themes_of(state: &LibraryState, snapshot: &Snapshot) -> Vec<Item> {
    let chosen = [&state.shown.theme_light, &state.shown.theme_dark];
    snapshot
        .index
        .iter()
        .map(|entry| Item {
            id: FileId::Theme(entry.id.clone()),
            name: entry.name.clone(),
            detail: variants_words(entry.theme.variants).to_owned(),
            in_suite: chosen.iter().any(|slot| slot.as_ref() == Some(&entry.id)),
        })
        .collect()
}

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

fn variants_words(variants: Variants) -> &'static str {
    match variants {
        Variants::Both => "light and dark",
        Variants::LightOnly => "light",
        Variants::DarkOnly => "dark",
    }
}

/// The panel's body: the notices, the three lists and the file problems, scrolling vertically.
pub(crate) fn show(ui: &mut Ui, state: &Tracked<LibraryState>, actions: &mut Outbox<'_, LibraryAction>) {
    let state: &LibraryState = state;
    let Some(snapshot) = state.snapshot.as_deref() else {
        Text::new("The library is not listed yet").shade(Shade::Faint).show(ui);
        return;
    };
    Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
        notices(ui, state, actions);
        list(ui, "Themes", themes_of(state, snapshot), true, state, actions);
        list(ui, "Icon packs", packs_of(snapshot), false, state, actions);
        list(ui, "App icon sets", sets_of(snapshot), false, state, actions);
        if !snapshot.problems.is_empty() {
            Section::new("File problems").show(ui, |ui, _| {
                for problem in &snapshot.problems {
                    Text::new(problem.to_string()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                }
            });
        }
    });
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

fn list(ui: &mut Ui, title: &'static str, items: Vec<Item>, themes: bool, state: &LibraryState, actions: &mut Outbox<'_, LibraryAction>) {
    Section::new(title).show(ui, |ui, _| {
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
                let mut row = ListRow::new(item.name.clone()).trailing(if item.in_suite {
                    format!("{}, {IN_SUITE}", item.detail)
                } else {
                    item.detail.clone()
                });
                if themes {
                    row = row.trailing_part(OPEN, TrailingFace::Icon(IconId::new("open").into()), format!("Open {}", item.name)).trailing_part(
                        USE,
                        TrailingFace::Strong("Use".into()),
                        format!("Use {} in apps", item.name),
                    );
                }
                row = row.trailing_part(DELETE, TrailingFace::Icon(IconId::new("trash").into()), format!("Delete {}", item.name));
                match state.refusal(&item.id) {
                    Some(reason) => row.below(Text::new(reason.to_owned()).role(TypeRole::Caption).shade(Shade::Muted), |_| {}),
                    None => row,
                }
            })
            .events;
        for event in events {
            let CollectionEvent::Item(key, RowEvent::Trailing { part, .. }) = event else { continue };
            let item = &items[key as usize];
            let id = item.id.clone();
            match (part, id) {
                (OPEN, FileId::Theme(id)) => actions.send(LibraryAction::Open(id)),
                (USE, FileId::Theme(id)) => actions.send(LibraryAction::Use(id)),
                (DELETE, id) => actions.send(LibraryAction::Delete(id)),
                _ => {}
            }
        }
    });
}

/// The question Delete asks before it sends the operation.
pub struct DeleteDialog {
    id: DialogId,
    name: String,
    open: bool,
}

/// The answers, in the order given to the prompt.
const DELETE_ANSWERS: [(&str, DialogRole); 2] = [("Delete", DialogRole::Destructive), ("Cancel", DialogRole::Cancel)];

impl StackDialog for DeleteDialog {
    type Result = ();

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let answers = DELETE_ANSWERS.map(|(label, role)| FooterButton::new(label, role));
        let shown = Prompt::new("Delete from the library", format!("Delete “{}” from the library? The file is removed.", self.name))
            .answers(answers)
            .opened(Bind::bound(&mut self.open))
            .show(ui);
        match (shown.picked, shown.closed) {
            (Some(0), _) => Some(DialogResult::Ok(())),
            (Some(_), _) | (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn key(&self) -> Option<&str> {
        Some("theme.library.delete")
    }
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
    refused: Vec<(FileId, String)>,
}

impl LibraryHost {
    /// Nothing asked.
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs `action`. Returns the theme an Open asks the host to show.
    pub fn run(&mut self, action: LibraryAction, client: &mut SuiteClient) -> Option<ThemeId> {
        match action {
            LibraryAction::Open(id) => return Some(id),
            LibraryAction::Use(id) => {
                let variants = client.snapshot().index.iter().find(|entry| entry.id == id).map(|entry| entry.theme.variants);
                let light = SelectionChange::theme_light(id.clone());
                let dark = SelectionChange::theme_dark(id);
                client.change(match variants {
                    Some(Variants::LightOnly) => light,
                    Some(Variants::DarkOnly) => dark,
                    _ => light.then(dark),
                });
            }
            LibraryAction::Delete(id) => {
                let name = name_of(client.snapshot(), &id);
                self.asked = Some(DeleteDialog { id: dialog_id("theme.library.delete"), name, open: true });
                self.confirming = Some(id);
            }
            LibraryAction::ApplyMine => client.apply_mine(),
            LibraryAction::Retry => client.retry(),
            LibraryAction::Dismiss => client.dismiss(),
        }
        None
    }

    /// Opens the delete question asked for on `host` and sends the delete when it is confirmed.
    pub fn on_dialog_host(&mut self, host: &mut DialogHost, client: &SuiteClient) {
        if let Some(dialog) = self.asked.take() {
            host.open(dialog);
        }
        if let Some(result) = host.take::<DeleteDialog>() {
            let Some(id) = self.confirming.take() else { return };
            if result.ok().is_some() {
                self.refused.retain(|(held, _)| *held != id);
                let op = match &id {
                    FileId::Theme(id) => Op::Delete(id.clone()),
                    FileId::IconPack(id) => Op::DeletePack(id.clone()),
                    FileId::AppIcons(id) => Op::DeleteAppIcons(id.clone()),
                    _ => return,
                };
                let request = client.watch().request(op);
                self.deleting.insert(request, id);
            }
        }
    }

    /// Takes the results of the deletes in flight: an error is kept as the refusal shown at the item's row.
    pub fn poll(&mut self, client: &SuiteClient) {
        let snapshot = client.snapshot();
        let requests: Vec<u64> = self.deleting.keys().copied().collect();
        for request in requests {
            let Some(result) = snapshot.result(request) else { continue };
            let Some(id) = self.deleting.remove(&request) else { continue };
            if let Err(error) = result {
                self.refused.push((id, refusal_words(error)));
            }
        }
    }

    /// Makes `state` show the client's latest snapshot, choice and notices; it changes only when they differ.
    pub fn refresh(&mut self, state: &mut Tracked<LibraryState>, client: &SuiteClient) {
        let snapshot = Arc::clone(client.snapshot());
        let present = |id: &FileId| match id {
            FileId::Theme(id) => snapshot.index.iter().any(|entry| entry.id == *id),
            FileId::IconPack(id) => snapshot.packs.iter().any(|entry| entry.id == *id),
            FileId::AppIcons(id) => snapshot.app_icon_sets.iter().any(|entry| entry.id == *id),
            _ => false,
        };
        self.refused.retain(|(id, _)| present(id));
        let next = LibraryState {
            shown: client.shown(),
            refused: self.refused.clone(),
            conflict: client.conflict().is_some(),
            failure: client.failure().map(|(_, error)| error.to_string()),
            snapshot: Some(snapshot),
        };
        if !state.same_as(&next) {
            **state = next;
        }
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
