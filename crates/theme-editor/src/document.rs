//! The theme as a document: the File menu's commands (New Theme, Open, Close, Save, Save As, Save a Copy, Revert to
//! Saved, Add to Library, Export, Theme Info) over the suite library and theme files outside it, with the dialogs they
//! ask.
//!
//! A document is the theme and the library icon pack and app-icon set it names (its companions). Save of a library
//! theme writes each companion with changes first, in order, then the theme, each against its stamp; a failed
//! companion save stops the rest. A theme file outside the library carries its companions inside it.
//!
//! The host holds one [`ThemeDocuments`] and drives it from its frame:
//!
//! - a fired [`ThemeCommands`] goes to [`ThemeDocuments::run`];
//! - each frame, after [`ThemeLibrary::sync`], [`ThemeDocuments::poll`] takes the answers of the pickers and the store
//!   operations it started;
//! - [`ThemeDocuments::on_dialog_host`] opens the dialogs it asks for on the shell's dialog host and takes their
//!   answers.
//!
//! Each returns a [`DocumentsOutput`]: the document to show, notes for the user, and the documents whose draft records
//! the host discards ([`Drafts::discard`](crate::Drafts::discard)).

use crate::listing::{RootTheme, ThemeLibrary, ThemeList};
use crate::new_theme::{self, NewTheme};
use crate::session::SessionEdit;
use crate::session::{Companion, CompanionFile, CompanionSource, SessionKey, Sessions, ThemeSession, ThemeSource};
use crate::thumbnail::Specimens;
use crate::{info, stroke};
use craft_host::{Files, PickId, PickRequest, Picked, WriteIntent};
use craft_theme::edit::copy_of;
use craft_theme::format::{self, ThemeFile};
use craft_theme::{AppIconSetId, IconPackId, ThemeDef, ThemeId, app_icons, icon_pack};
use craft_theme_store::{FileStamp, Op, OpOutput, StoreError, SuiteClient, embed};
use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, CommandSet, Entry, PlainData, Show as _, ShowContainer as _, Tracked};
use craft_ui::dialog::{
    CloseAnswer, CloseScope, DialogHost, DialogId, DialogResult, DialogStack, HostedUnsavedChangesDialog, Prompt, StackDialog, UnsavedChangesDialog,
    dialog_id,
};
use craft_ui::form::{Field, Help};
use craft_ui::patterns::form_dialogs::{DialogFields, FormDialog, HostedNewDocument, HostedPropertiesDialog};
use craft_ui::runtime::commands::CommandRef;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::text::TextField;
use egui::Ui;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use craft_theme::format::THEME_EXTENSION;
/// The extensions a theme file is opened or imported with; `.json` is what earlier exports wrote.
pub const THEME_EXTENSIONS: [&str; 2] = [THEME_EXTENSION, "json"];

/// The document commands of the theme editor: the File menu. The host routes them to [`ThemeDocuments::run`];
/// [`ThemeDocuments::is_enabled`] says which apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CommandSet)]
#[command(prefix = "theme")]
#[non_exhaustive]
pub enum ThemeCommands {
    /// A new library theme copied from a theme the user picks, which becomes its base.
    #[command(label = "New Theme…", default = "Cmd+N")]
    New,
    /// Opens a theme file: one in the library folder as a library theme, any other as a file of its own.
    #[command(label = "Open…", default = "Cmd+O")]
    Open,
    /// Closes a document, asking to save its changes: the one its parameters name ([`ThemeCommands::close`]), else the
    /// shown one. The host chooses what shows next ([`DocumentsOutput::closed`]).
    #[command(label = "Close", default = "Cmd+W")]
    Close,
    /// Writes the shown theme's draft with the next version.
    #[command(label = "Save", default = "Cmd+S")]
    Save,
    /// Writes the draft as a new theme, in the library or a file, which becomes the shown document; the theme it came
    /// from goes back to its saved state.
    #[command(label = "Save As…", default = "Cmd+Shift+S")]
    SaveAs,
    /// Writes the shown theme as saved as a new theme, in the library or a file. The theme it came from keeps its draft
    /// and stays shown, and a note names the copy; the copy of a read-only theme is shown instead.
    #[command(label = "Save a Copy…", default = "Cmd+Alt+S")]
    SaveCopy,
    /// Drops the draft's changes, as one step Undo takes back.
    #[command(label = "Revert to Saved")]
    RevertToSaved,
    /// Adds the shown theme file's draft to the library; a taken id gets a new one.
    #[command(label = "Add to Library")]
    AddToLibrary,
    /// Writes the draft as one shareable file with the icon and app-icon sets it names embedded; the document stays as
    /// it is.
    #[command(label = "Theme File…", default = "Cmd+E")]
    ExportTheme,
    /// Writes the draft of the library icon pack the theme names as a pack file.
    #[command(label = "Icon Set…")]
    ExportIconSet,
    /// Writes the draft of the library app-icon set the theme names as a set file.
    #[command(label = "App-Icon Set…")]
    ExportAppIcons,
    /// The theme's name, author, description, variants and contrast intent.
    #[command(label = "Theme Info…", default = "Cmd+I")]
    ThemeInfo,
    /// The stroke width of the icon pack the theme draws from.
    #[command(label = "Stroke Width…")]
    StrokeWidth,
}

impl ThemeCommands {
    /// Every document command, in menu order.
    pub const ALL: [ThemeCommands; 13] = [
        ThemeCommands::New,
        ThemeCommands::Open,
        ThemeCommands::Close,
        ThemeCommands::Save,
        ThemeCommands::SaveAs,
        ThemeCommands::SaveCopy,
        ThemeCommands::RevertToSaved,
        ThemeCommands::AddToLibrary,
        ThemeCommands::ExportTheme,
        ThemeCommands::ExportIconSet,
        ThemeCommands::ExportAppIcons,
        ThemeCommands::ThemeInfo,
        ThemeCommands::StrokeWidth,
    ];

    /// Close of the document `key`, shown or not: a document tab's close button fires it.
    pub fn close(key: &SessionKey) -> CommandRef {
        CommandRef::with_params(ThemeCommands::Close.id(), key.params())
    }

    /// The document a fired command names in its parameters; `None` for a command on the shown document.
    pub fn document(command: &CommandRef) -> Option<SessionKey> {
        SessionKey::from_params(&command.params)
    }
}

/// Writes the companion `file` as `text` over its library file, against `stamp`; false while a save of its kind runs.
fn save_to_library(suite: &mut SuiteClient, file: &CompanionFile, text: Arc<[u8]>, stamp: FileStamp) -> bool {
    match file {
        CompanionFile::IconPack(file) => suite.save_icon_pack(file.pack.id.clone(), text, stamp),
        CompanionFile::AppIcons(file) => suite.save_app_icons(file.set.id.clone(), text, stamp),
    }
}

/// The answer to the library save of a companion of kind `companion`: its id and how it went.
fn take_saved(suite: &mut SuiteClient, companion: Companion) -> Option<(String, Result<FileStamp, StoreError>)> {
    match companion {
        Companion::IconPack => suite.take_saved_pack().map(|(id, result)| (id.as_str().to_owned(), result)),
        Companion::AppIcons => suite.take_saved_app_icons().map(|(id, result)| (id.as_str().to_owned(), result)),
    }
}

/// The store operation that adds `bytes` as a new library file of kind `companion`, under a free id.
fn import_op(companion: Companion, bytes: Arc<[u8]>) -> Op {
    match companion {
        Companion::IconPack => Op::ImportPack { bytes, as_copy: true },
        Companion::AppIcons => Op::ImportAppIcons { bytes, as_copy: true },
    }
}

/// The id a companion import gave the new file.
fn imported_id(output: &OpOutput) -> Option<&str> {
    match output {
        OpOutput::ImportedPack(id) => Some(id.as_str()),
        OpOutput::ImportedAppIcons(id) => Some(id.as_str()),
        _ => None,
    }
}

/// The stamp of the library file `id` of kind `companion`, once the library lists it.
fn library_stamp(snapshot: &craft_theme_store::Snapshot, companion: Companion, id: &str) -> Option<FileStamp> {
    match companion {
        Companion::IconPack => snapshot.packs.iter().find(|entry| entry.id.as_str() == id).map(|entry| entry.stamp),
        Companion::AppIcons => snapshot.app_icon_sets.iter().find(|entry| entry.id.as_str() == id).map(|entry| entry.stamp),
    }
}

/// Where Save As and Save a Copy write the new theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Place {
    /// Into the suite library, which the apps list.
    #[default]
    Library,
    /// A file the save picker asks for.
    Elsewhere,
}

/// What the name dialog answers: the new theme's name and where it goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct NameAnswer {
    /// The name as typed; the id is its [`ThemeId::slug`].
    pub name: String,
    /// Where the theme goes; New always goes into the library.
    pub place: Place,
}

impl NameAnswer {
    /// The answer `name` at `place`.
    pub fn new(name: impl Into<String>, place: Place) -> Self {
        NameAnswer { name: name.into(), place }
    }
}

/// The answer to a save whose file another app changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ConflictChoice {
    /// The file as it is now replaces the draft.
    Reload,
    /// The draft replaces the file.
    Overwrite,
    /// The draft goes to a new theme ([`ThemeCommands::SaveAs`]).
    SaveAs,
}

/// Why the name dialog asks.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Naming {
    SaveAs(SessionKey),
    SaveCopy(SessionKey),
}

/// The name of a new theme, with where it goes for Save As and Save a Copy: a form dialog with a name field and the
/// place. OK is refused while the name gives no id.
pub struct NameDialog {
    id: DialogId,
    title: &'static str,
    offers_place: bool,
    value: NameAnswer,
    open: bool,
}

impl NameDialog {
    fn new(title: &'static str, offers_place: bool, name: String) -> Self {
        NameDialog { id: dialog_id("theme.name"), title, offers_place, value: NameAnswer { name, place: Place::Library }, open: true }
    }
}

impl StackDialog for NameDialog {
    type Result = NameAnswer;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<NameAnswer>> {
        let offers_place = self.offers_place;
        let places = [Entry::new(Place::Library, "In the library"), Entry::new(Place::Elsewhere, "Another folder…")];
        let shown = FormDialog::new(self.title, Bind::bound(&mut self.value)).opened(Bind::bound(&mut self.open)).show(ui, |ui, _, value| {
            let id = ThemeId::slug(&value.name);
            let help = match &id {
                Some(id) => Help::Text(format!("Id: {}", id.as_str()).into()),
                None => Help::Text("The name needs a letter or a digit".into()),
            };
            Field::new("Name").help(help).show(ui, |ui, _| {
                TextField::new("Name", Bind::bound(&mut value.name)).show(ui);
            });
            if offers_place {
                Field::new("Place").show(ui, |ui, _| {
                    Segmented::new("Place", Bind::bound(&mut value.place), &places).show(ui);
                });
            }
            id.is_some()
        });
        match (shown.accepted, shown.closed) {
            (Some(value), _) => Some(DialogResult::Ok(value)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn key(&self) -> Option<&str> {
        Some("theme.name")
    }

    fn confirm(&mut self, _: &egui::Context) -> Option<NameAnswer> {
        ThemeId::slug(&self.value.name).is_some().then(|| self.value.clone())
    }

    fn json_fields(&self) -> Option<serde_json::Value> {
        let place = match self.value.place {
            Place::Library => "library",
            Place::Elsewhere => "elsewhere",
        };
        Some(serde_json::json!({ "name": self.value.name, "place": place }))
    }

    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        use craft_ui::dialog::FieldRefusal;
        match (field, value.as_str()) {
            ("name", Some(name)) => self.value.name = name.to_owned(),
            ("place", Some("library")) if self.offers_place => self.value.place = Place::Library,
            ("place", Some("elsewhere")) if self.offers_place => self.value.place = Place::Elsewhere,
            ("name" | "place", _) => return Err(FieldRefusal::Rejects(&value).message(field)),
            _ => return Err(FieldRefusal::Unknown.message(field)),
        }
        Ok(())
    }
}

/// The question a save asks when another app changed the file it writes, in the platform's order: for a theme Reload,
/// Overwrite, Save As… or Cancel; for a companion the theme names, Overwrite or Cancel (taking the companion's file as
/// it is now would drop its edits from the history the theme edits share).
pub struct ConflictDialog {
    id: DialogId,
    name: String,
    companion: Option<Companion>,
    open: bool,
}

/// An answer of the conflict dialog: the choice (none for Cancel), its label and its role.
type ConflictAnswer = (Option<ConflictChoice>, &'static str, DialogRole);

/// The answers to a theme's conflict, in the order given to the prompt.
const CONFLICT_ANSWERS: [ConflictAnswer; 4] = [
    (Some(ConflictChoice::Reload), "Reload", DialogRole::Alternate),
    (Some(ConflictChoice::Overwrite), "Overwrite", DialogRole::Destructive),
    (None, "Cancel", DialogRole::Cancel),
    (Some(ConflictChoice::SaveAs), "Save As…", DialogRole::Alternative),
];

/// The answers to a companion's conflict, in the order given to the prompt.
const COMPANION_CONFLICT_ANSWERS: [ConflictAnswer; 2] =
    [(Some(ConflictChoice::Overwrite), "Overwrite", DialogRole::Destructive), (None, "Cancel", DialogRole::Cancel)];

impl StackDialog for ConflictDialog {
    type Result = ConflictChoice;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<ConflictChoice>> {
        let message = format!("Another app changed “{}” since it was opened or saved.", self.name);
        let (table, title, paragraph): (&[ConflictAnswer], _, _) = match self.companion {
            Some(companion) => (
                &COMPANION_CONFLICT_ANSWERS,
                format!("The {} changed on disk", companion.noun()),
                "Overwrite replaces it with your version. Cancel leaves both as they are.",
            ),
            None => (
                &CONFLICT_ANSWERS,
                "The theme changed on disk".to_owned(),
                "Reload shows the file as it is now and drops your changes. Overwrite replaces it with your version. Save As keeps both.",
            ),
        };
        let answers: Vec<FooterButton> = table.iter().map(|(_, label, role)| FooterButton::new(*label, *role)).collect();
        let shown = Prompt::new(title, message).paragraph(paragraph).answers(answers).opened(Bind::bound(&mut self.open)).show(ui);
        match (shown.picked.and_then(|at| table.get(at)).map(|(choice, ..)| *choice), shown.closed) {
            (Some(Some(choice)), _) => Some(DialogResult::Ok(choice)),
            (Some(None), _) | (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn key(&self) -> Option<&str> {
        Some("theme.conflict")
    }
}

/// A dialog [`ThemeDocuments`] asks the host to open.
#[non_exhaustive]
pub enum DocumentDialog {
    /// The name of a new theme and where it goes (Save As, Save a Copy).
    Name(NameDialog),
    /// A save over a changed file.
    Conflict(ConflictDialog),
    /// New Theme: the theme to copy and the new name.
    NewTheme(NewThemeDialog),
    /// Theme Info of the shown theme.
    Info(Box<HostedPropertiesDialog>),
    /// Stroke Width of the shown theme's icon pack.
    Stroke(Box<HostedPropertiesDialog>),
    /// Save, Don't Save or Cancel before closing a theme with changes.
    Unsaved(HostedUnsavedChangesDialog),
}

/// New Theme as asked: the themes it offers, their thumbnails and the theme it opens on.
pub struct NewThemeDialog {
    list: ThemeList,
    specimens: Specimens,
    base: ThemeId,
}

impl DocumentDialog {
    /// Opens the dialog on `host`; `ctx` gives New Theme the root's words.
    pub fn open_on(self, host: &mut DialogHost, ctx: &egui::Context) {
        match self {
            DocumentDialog::Name(dialog) => {
                host.open(dialog);
            }
            DocumentDialog::Conflict(dialog) => {
                host.open(dialog);
            }
            DocumentDialog::NewTheme(NewThemeDialog { list, specimens, base }) => {
                host.open(new_theme::dialog(ctx, &list, specimens, &base));
            }
            DocumentDialog::Info(dialog) => {
                host.open(*dialog);
            }
            DocumentDialog::Stroke(dialog) => {
                host.open(*dialog);
            }
            DocumentDialog::Unsaved(dialog) => {
                host.open(dialog);
            }
        }
    }
}

/// The document to show after a step, and the theme the root shows for it.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ShownDocument {
    /// The document.
    pub key: SessionKey,
    /// What the root shows: a built-in by id, else the saved definition.
    pub root: RootTheme,
}

/// What the host acts on after a step of [`ThemeDocuments`].
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct DocumentsOutput {
    /// The document to show, when a step opened or made one.
    pub show: Option<ShownDocument>,
    /// What to tell the user, in order.
    pub notes: Vec<String>,
    /// Documents whose drafts were saved or dropped: the host removes their draft records.
    pub discarded: Vec<SessionKey>,
    /// Documents that closed: the host shows another in place of a closed shown one.
    pub closed: Vec<SessionKey>,
    /// Library saves of documents that landed: the theme's saved version, or why it wasn't saved. A save the conflict
    /// dialog then asks about lands as [`StoreError::Changed`].
    pub saved: Vec<(SessionKey, Result<u32, StoreError>)>,
    /// Imports into the library that landed, by the store request that sent them ([`ThemeDocuments::create`]): the id
    /// the new theme got, or why it wasn't added.
    pub imported: Vec<(u64, Result<ThemeId, StoreError>)>,
    /// Theme files written to a path ([`ThemeDocuments::export_to`]): the path, or why it wasn't written.
    pub exported: Vec<(PathBuf, Result<(), String>)>,
}

impl DocumentsOutput {
    pub(crate) fn merge(&mut self, other: DocumentsOutput) {
        if other.show.is_some() {
            self.show = other.show;
        }
        self.notes.extend(other.notes);
        self.discarded.extend(other.discarded);
        self.closed.extend(other.closed);
        self.saved.extend(other.saved);
        self.imported.extend(other.imported);
        self.exported.extend(other.exported);
    }
}

/// What a step works on: the host's suite client, file service, library follow-up, the listed themes, the open
/// sessions and the document shown.
pub struct DocumentCx<'a> {
    suite: &'a mut SuiteClient,
    files: &'a dyn Files,
    library: &'a mut ThemeLibrary,
    list: &'a ThemeList,
    sessions: &'a mut Sessions,
    shown: &'a SessionKey,
}

impl<'a> DocumentCx<'a> {
    /// The step's state: `suite`, `files`, the `library` follow-up and its `list`, the open `sessions`, and the
    /// document `shown`.
    pub fn new(
        suite: &'a mut SuiteClient,
        files: &'a dyn Files,
        library: &'a mut ThemeLibrary,
        list: &'a ThemeList,
        sessions: &'a mut Sessions,
        shown: &'a SessionKey,
    ) -> Self {
        DocumentCx { suite, files, library, list, sessions, shown }
    }
}

/// A new theme on its way to its place: the file and its text, and the session whose draft it took (Save As).
struct Made {
    // Boxed: a theme file is large, and the enums that carry a `Made` stay small.
    file: Box<ThemeFile>,
    text: String,
    from: Option<SessionKey>,
    /// The name of the copy, when the document it was made from stays shown and a note says where the copy went.
    kept: Option<String>,
}

/// What an import into the library is for.
enum Then {
    /// Show the new theme once the library lists it; drop the draft of the session it came from.
    Show(Option<SessionKey>),
    /// Say that the theme named so was added.
    Added(String),
    /// Say that the copy named so was saved; the document it was made from stays shown.
    Copied(String),
}

/// What a pick is for.
enum PickFor {
    Open,
    Save(Made),
    /// A copy the file service writes where the user picks (Export, and Save As where the file service saves through
    /// the browser): the document stays as it is.
    Copy,
}

/// Where a theme file goes once the sets it carries are in hand.
enum Landing {
    /// The theme file of the document `key`, at `path`.
    Save { key: SessionKey, path: Arc<Path> },
    /// A new theme file at `path`, from the session `from` (Save As).
    New { path: PathBuf, from: Option<SessionKey>, kept: Option<String> },
    /// A copy the file service writes where the user picks, asked for by `request`: Export, and Save As where the
    /// browser saves; the document stays as it is.
    Copy { request: PickRequest },
    /// A copy written at `path`, named by the caller (an agent's export); the document stays as it is.
    Path { path: PathBuf },
}

/// What follows a companion save once the companion is written.
enum After {
    /// Save of the document: the companions after it, then its theme (which writes nothing more when nothing has
    /// changes).
    Save(SessionKey),
    /// The import of a new theme that names the companions (Save As into the library), after the companions after it.
    Import(Made),
}

/// A companion on its way to the library: the document whose draft it is, the file written, and what follows.
struct CompanionSaving {
    key: SessionKey,
    file: CompanionFile,
    then: After,
}

/// A save whose file another app changed, waiting for the conflict dialog's answer.
enum Conflict {
    /// The theme of the document.
    Theme(SessionKey),
    /// A companion a library theme names.
    Companion(CompanionSaving),
}

/// A theme file waiting for library sets to embed: the export requests it sent, by set.
struct Embedding {
    file: ThemeFile,
    pack: Option<(u64, IconPackId)>,
    icons: Option<(u64, AppIconSetId)>,
    landing: Landing,
}

/// The document steps of the theme editor: what each command starts, the picks, store operations and dialogs it waits
/// for, and what their answers do.
#[derive(Default)]
pub struct ThemeDocuments {
    asked: Vec<DocumentDialog>,
    naming: Option<Naming>,
    /// The conflict the open question is about.
    conflict: Option<Conflict>,
    /// Conflicts that came while a question was open, with their questions, asked in turn.
    waiting_conflicts: VecDeque<(Conflict, ConflictDialog)>,
    picks: Vec<(PickId, PickFor)>,
    imports: BTreeMap<u64, Then>,
    /// New themes the store imported, waiting for the library to list them.
    listing: Vec<(ThemeId, Option<SessionKey>)>,
    /// Library themes whose file was asked for to reload, by request.
    reloads: BTreeMap<u64, ThemeId>,
    /// The library save in flight: the theme and the file it writes.
    saving: Option<(ThemeId, ThemeFile)>,
    /// Theme files waiting for the library's copies of the sets they name.
    embedding: Vec<Embedding>,
    /// The library companion save in flight.
    companion_saving: Option<CompanionSaving>,
    /// New companions on their way into the library, by import request.
    companion_imports: BTreeMap<u64, CompanionSaving>,
    saves: Tracked<SavesInFlight>,
    /// The thumbnails New Theme showed last, kept for the themes that did not change since.
    specimens: Specimens,
    /// The document Theme Info is open for.
    info: Option<SessionKey>,
    /// The document Stroke Width is open for.
    stroke: Option<SessionKey>,
    /// The document Close waits on: for the answer to the unsaved-changes question, or (`saving`) for its save.
    closing: Option<Closing>,
}

/// A Close waiting on the user or on a save.
#[derive(Clone, Debug, PartialEq)]
struct Closing {
    key: SessionKey,
    /// The user answered Save: the document closes once its save lands.
    saving: bool,
}

/// The saves the document steps wait for, which hold Save back: a library save (a theme, or a companion before it), and
/// the theme files waiting for library sets to embed.
#[derive(Clone, Debug, Default, PartialEq, PlainData)]
#[non_exhaustive]
pub struct SavesInFlight {
    /// A save into the library runs.
    pub library: bool,
    /// The theme files whose save waits for the library's copies of the sets they name.
    pub files: Vec<SessionKey>,
}

impl ThemeDocuments {
    /// Nothing started.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `command` applies to the document `shown` now: Save and Revert to Saved to an editable document with
    /// changes (Save also with no save in flight), Close, Save As, Save a Copy, Export and Theme Info to any open
    /// document, Export of a set while the theme names a library set, Add to Library to a theme file, Open while the
    /// file service can pick. It reads the sessions' [`status`](ThemeSession::status) and [`saves`](Self::saves), so a
    /// caller keys on their revisions.
    pub fn is_enabled(&self, command: ThemeCommands, sessions: &Sessions, shown: &SessionKey, files: &dyn Files) -> bool {
        let session = sessions.get(shown);
        let changed = session.is_some_and(|session| !session.is_read_only() && session.is_dirty());
        match command {
            ThemeCommands::New => true,
            ThemeCommands::Open => files.can_pick(),
            ThemeCommands::Save => changed && !self.saves.library && !self.saves.files.contains(shown),
            ThemeCommands::RevertToSaved => changed,
            ThemeCommands::Close | ThemeCommands::SaveAs | ThemeCommands::SaveCopy | ThemeCommands::ExportTheme | ThemeCommands::ThemeInfo => {
                session.is_some()
            }
            ThemeCommands::ExportIconSet => session.is_some_and(|session| session.pack().is_some()),
            ThemeCommands::ExportAppIcons => session.is_some_and(|session| session.app_icons().is_some()),
            ThemeCommands::StrokeWidth => session.is_some_and(|session| !session.is_read_only() && session.pack().is_some()),
            ThemeCommands::AddToLibrary => session.is_some_and(|session| session.path().is_some()),
        }
    }

    /// The saves in flight, written when they change.
    pub fn saves(&self) -> &Tracked<SavesInFlight> {
        &self.saves
    }

    /// Writes the saves in flight, when they changed: at the end of each step.
    fn settle(&mut self) {
        let saves = SavesInFlight {
            library: self.saving.is_some() || self.is_saving_companion(),
            files: self
                .embedding
                .iter()
                .filter_map(|pending| match &pending.landing {
                    Landing::Save { key, .. } => Some(key.clone()),
                    _ => None,
                })
                .collect(),
        };
        if *self.saves != saves {
            *self.saves = saves;
        }
    }

    fn is_saving_companion(&self) -> bool {
        self.companion_saving.is_some() || !self.companion_imports.is_empty()
    }

    fn is_embedding(&self, key: &SessionKey) -> bool {
        self.embedding.iter().any(|pending| matches!(&pending.landing, Landing::Save { key: waiting, .. } if waiting == key))
    }

    /// Starts `command` on the document `cx` shows.
    pub fn run(&mut self, command: ThemeCommands, cx: DocumentCx<'_>) -> DocumentsOutput {
        let out = self.start(command, cx);
        self.settle();
        out
    }

    /// Closes the document `key`, shown or not, as Close closes the shown one: a document with changes asks first.
    pub fn close(&mut self, key: SessionKey, cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        self.ask_close(key, cx, &mut out);
        self.settle();
        out
    }

    fn ask_close(&mut self, key: SessionKey, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
        match cx.sessions.get(&key) {
            Some(session) if !session.is_read_only() && session.is_dirty() => {
                let name = session.draft().name.clone();
                self.closing = Some(Closing { key, saving: false });
                let question = UnsavedChangesDialog::new(CloseScope::Close, name);
                self.asked.push(DocumentDialog::Unsaved(HostedUnsavedChangesDialog::new(question)));
            }
            Some(_) => close(&key, cx, out),
            None => {}
        }
    }

    fn start(&mut self, command: ThemeCommands, cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        let shown = cx.shown.clone();
        match command {
            ThemeCommands::New => {
                self.specimens = Specimens::of_list(cx.list, &self.specimens);
                let base = cx.sessions.get(&shown).map_or_else(ThemeId::suite_default, |session| session.saved().id.clone());
                let dialog = NewThemeDialog { list: cx.list.clone(), specimens: self.specimens.clone(), base };
                self.asked.push(DocumentDialog::NewTheme(dialog));
            }
            ThemeCommands::Open => {
                let mut request = PickRequest::open("theme").title("Open Theme").filter("Theme", &THEME_EXTENSIONS);
                if let Some(folder) = cx.suite.library_folder() {
                    request = request.default_directory(folder);
                }
                self.picks.push((cx.files.pick(request), PickFor::Open));
            }
            ThemeCommands::Close => self.ask_close(shown, cx, &mut out),
            ThemeCommands::Save => self.save(&shown, cx, &mut out),
            ThemeCommands::SaveAs => {
                if let Some(session) = cx.sessions.get(&shown) {
                    let name = session.draft().name.clone();
                    self.ask_name(Naming::SaveAs(shown), "Save Theme As", true, name);
                }
            }
            ThemeCommands::SaveCopy => {
                if let Some(session) = cx.sessions.get(&shown) {
                    let name = format!("{} copy", session.saved().name);
                    self.ask_name(Naming::SaveCopy(shown), "Save a Copy", true, name);
                }
            }
            ThemeCommands::RevertToSaved => {
                if let Some(session) = cx.sessions.get_mut(&shown).filter(|session| !session.is_read_only() && session.is_dirty())
                    && let Err(refused) = session.edit(SessionEdit::revert_all("Revert to Saved"))
                {
                    out.notes.push(format!("The theme was not reverted: {refused:?}"));
                }
            }
            ThemeCommands::AddToLibrary => match cx.sessions.get(&shown).filter(|session| session.path().is_some()) {
                Some(session) => match session.draft_file() {
                    Ok(text) => {
                        let mut name = session.draft().name.clone();
                        // An exported built-in carries a reserved id: it joins the library as a copy under a new id.
                        let text = match format::builtin_copy(text.as_bytes()) {
                            Some(Some(theme)) => {
                                name = theme.name.clone();
                                match format::to_file(&theme).and_then(|file| made(file, None)) {
                                    Ok(made) => Ok(made.text),
                                    Err(error) => Err(error.to_string()),
                                }
                            }
                            Some(None) => Err("invalid: name".to_string()),
                            None => Ok(text),
                        };
                        match text {
                            Ok(text) => {
                                self.import(cx.suite, text, Then::Added(name));
                            }
                            Err(error) => out.notes.push(format!("The theme cannot be written: {error}")),
                        }
                    }
                    Err(error) => out.notes.push(format!("The theme cannot be written: {error}")),
                },
                None => out.notes.push("Add to Library takes a theme file opened from disk".to_owned()),
            },
            ThemeCommands::ExportTheme => self.export_theme(&shown, cx, &mut out),
            ThemeCommands::ExportIconSet | ThemeCommands::ExportAppIcons => export_set(command, &shown, &cx, &mut self.picks, &mut out),
            ThemeCommands::StrokeWidth => {
                if let Some(session) = cx.sessions.get(&shown)
                    && let Some(pack) = &**session.pack()
                {
                    self.stroke = Some(shown.clone());
                    self.asked.push(DocumentDialog::Stroke(Box::new(stroke::dialog(pack))));
                }
            }
            ThemeCommands::ThemeInfo => {
                if let Some(session) = cx.sessions.get(&shown) {
                    self.info = Some(shown.clone());
                    let dialog = info::dialog(session.draft(), session.is_read_only());
                    self.asked.push(DocumentDialog::Info(Box::new(dialog)));
                }
            }
        }
        out
    }

    /// Export › Theme File: the draft of the document `key` as one file with the drafts of the sets it names, written
    /// where the user picks; the document stays as it is.
    fn export_theme(&mut self, key: &SessionKey, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
        let Some(file) = shared_file(key, cx.sessions, out) else { return };
        let name = format!("{}.{THEME_EXTENSION}", file.theme.id.as_str());
        let request =
            PickRequest::save("theme").title("Export Theme").filter("Theme", &[THEME_EXTENSION]).suggested_extension(THEME_EXTENSION).file_name(name);
        self.write_embedding(file, Landing::Copy { request }, cx, out);
    }

    /// Export › Theme File of the document `key` written at `path` instead of where the user picks: the draft with the
    /// sets it names embedded. [`DocumentsOutput::exported`] names `path` once it is written or refused.
    pub fn export_to(&mut self, key: &SessionKey, path: PathBuf, cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        match shared_file(key, cx.sessions, &mut out) {
            Some(file) => self.write_embedding(file, Landing::Path { path }, cx, &mut out),
            None => {
                let why = out.notes.last().cloned().unwrap_or_else(|| "not-found".to_owned());
                out.exported.push((path, Err(why)));
            }
        }
        self.settle();
        out
    }

    /// The dialogs asked for since the last call, for the host to open.
    pub fn take_dialogs(&mut self) -> Vec<DocumentDialog> {
        std::mem::take(&mut self.asked)
    }

    /// Opens the dialogs asked for on `host` and takes their answers; `ctx` gives New Theme the root's words.
    pub fn on_dialog_host(&mut self, host: &mut DialogHost, ctx: &egui::Context, mut cx: DocumentCx<'_>) -> DocumentsOutput {
        for dialog in self.take_dialogs() {
            dialog.open_on(host, ctx);
        }
        let mut out = DocumentsOutput::default();
        if let Some(result) = host.take::<NameDialog>() {
            out.merge(self.named(result.ok(), reborrow(&mut cx)));
        }
        if let Some(result) = host.take::<ConflictDialog>() {
            out.merge(self.resolved(result.ok(), reborrow(&mut cx)));
        }
        if let Some(result) = host.take::<HostedNewDocument<NewTheme>>() {
            out.merge(self.created(result.ok().map(|result| result.options), reborrow(&mut cx)));
        }
        if self.info.is_some()
            && let Some(result) = host.take_by_id::<HostedPropertiesDialog>(dialog_id(info::INFO_KEY))
        {
            out.merge(self.info_answered(result.ok(), reborrow(&mut cx)));
        }
        if self.stroke.is_some()
            && let Some(result) = host.take_by_id::<HostedPropertiesDialog>(dialog_id(stroke::STROKE_KEY))
        {
            out.merge(self.stroke_answered(result.ok(), reborrow(&mut cx)));
        }
        if let Some(result) = host.take::<HostedUnsavedChangesDialog>() {
            out.merge(self.close_answered(result.ok().map(|answer| answer.answer), cx));
        }
        out
    }

    /// Takes New Theme's answer; `None` when it was closed. The new theme is the picked theme's saved definition under
    /// the new name, based on it; it goes into the library and is shown once the library lists it.
    pub fn created(&mut self, answer: Option<NewTheme>, cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        let Some(answer) = answer else { return out };
        let Some(base) = ThemeId::parse(&answer.base).ok().and_then(|id| cx.list.get(&id)) else {
            out.notes.push(format!("{} is no longer listed", answer.base));
            return out;
        };
        let Some(theme) = copy_of(&base.theme, &answer.name) else { return out };
        self.create(theme, cx).0
    }

    /// Adds `theme`, a new theme, to the library, where New Theme puts its copy: shown once the library lists it.
    /// Returns the store request that adds it, which [`DocumentsOutput::imported`] names when it lands; none when the
    /// theme cannot be written.
    pub fn create(&mut self, theme: ThemeDef, cx: DocumentCx<'_>) -> (DocumentsOutput, Option<u64>) {
        let mut out = DocumentsOutput::default();
        let request = match format::to_file(&theme).and_then(|file| made(file, None)) {
            Ok(made) => Some(self.import_made(cx.suite, made)),
            Err(error) => {
                out.notes.push(format!("The theme cannot be written: {error}"));
                None
            }
        };
        self.settle();
        (out, request)
    }

    /// Takes Theme Info's answer; `None` when it was cancelled. The values that changed are written to the draft of the
    /// document it was opened for as one step.
    pub fn info_answered(&mut self, answer: Option<DialogFields>, cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        let (Some(key), Some(fields)) = (self.info.take(), answer) else { return out };
        let Some(session) = cx.sessions.get_mut(&key).filter(|session| !session.is_read_only()) else { return out };
        let edits = info::edits(session.draft(), &fields);
        if !edits.is_empty()
            && let Err(refused) = session.edit(SessionEdit::set(edits, "Theme Info"))
        {
            out.notes.push(format!("Theme Info was not applied: {refused:?}"));
        }
        out
    }

    /// Takes Stroke Width's answer; `None` when it was cancelled. A changed width is written to the pack draft of the
    /// document it was opened for as one step.
    pub fn stroke_answered(&mut self, answer: Option<DialogFields>, cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        let (Some(key), Some(fields)) = (self.stroke.take(), answer) else { return out };
        let Some(session) = cx.sessions.get_mut(&key).filter(|session| !session.is_read_only()) else { return out };
        let edit = (**session.pack()).as_ref().and_then(|pack| stroke::edit(pack, &fields));
        if let Some(edit) = edit
            && let Err(refused) = session.edit(SessionEdit::pack(edit, "Stroke Width"))
        {
            out.notes.push(format!("Stroke Width was not applied: {refused:?}"));
        }
        out
    }

    /// Takes the answer to the unsaved-changes question Close asked; `None` when the dialog was closed from outside.
    /// Save saves and closes once the save lands; Don't Save closes and drops the changes; Cancel keeps the document.
    pub fn close_answered(&mut self, answer: Option<CloseAnswer>, cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        let Some(closing) = self.closing.take() else { return out };
        match answer {
            Some(CloseAnswer::Save) => {
                self.closing = Some(Closing { key: closing.key.clone(), saving: true });
                self.save(&closing.key, cx, &mut out);
            }
            Some(CloseAnswer::DontSave) => close(&closing.key, cx, &mut out),
            _ => {}
        }
        self.settle();
        out
    }

    /// Closes the document Close saved once its save landed; gives up, with a note, when the save ended without
    /// landing (it failed, or its conflict question was cancelled).
    fn finish_closing(&mut self, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
        let Some(Closing { key, saving: true }) = self.closing.clone() else { return };
        let Some(session) = cx.sessions.get(&key) else {
            self.closing = None;
            return;
        };
        if !session.is_dirty() {
            self.closing = None;
            close(&key, cx, out);
            return;
        }
        let waiting = self.saving.is_some() || self.is_saving_companion() || self.is_embedding(&key) || self.conflict.is_some();
        if !waiting {
            self.closing = None;
            out.notes.push(format!("{} was not saved, so it stays open", session.draft().name));
        }
    }

    /// Opens the theme file at `path` as Open… opens a picked one: a file in the library folder as the library theme
    /// of its name, any other as a document of its own. A file that cannot be read gives a note and no document.
    pub fn open_file(&mut self, path: &Path, cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        self.open_path(path, cx, &mut out);
        out
    }

    /// Takes the name dialog's answer; `None` when it was cancelled.
    pub fn named(&mut self, answer: Option<NameAnswer>, cx: DocumentCx<'_>) -> DocumentsOutput {
        let out = self.take_name(answer, cx);
        self.settle();
        out
    }

    fn take_name(&mut self, answer: Option<NameAnswer>, cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        let (Some(naming), Some(answer)) = (self.naming.take(), answer) else { return out };
        let made = match &naming {
            Naming::SaveAs(from) | Naming::SaveCopy(from) => match cx.sessions.get(from) {
                Some(session) => {
                    let save_as = matches!(naming, Naming::SaveAs(_));
                    // A copy is based on the theme it was copied from, even when that theme has a base of its own; the
                    // draft keeps the saved theme's id and version.
                    let base = if save_as { session.draft() } else { session.saved() };
                    let Some(theme) = copy_of(base, &answer.name) else { return out };
                    let theme_name = theme.name.clone();
                    let from = (save_as && !session.is_read_only()).then(|| from.clone());
                    let file = if save_as { session.file_of(theme) } else { session.saved_file_of(theme) };
                    // A copy of a theme that can be edited leaves it shown; a copy of a read-only one is shown.
                    let kept = (!save_as && !session.is_read_only()).then(|| theme_name.clone());
                    Ok(file.and_then(|file| made(file, from)).map(|made| Made { kept, ..made }))
                }
                None => Err(()),
            },
        };
        let made = match made {
            Ok(Ok(made)) => made,
            Ok(Err(error)) => {
                out.notes.push(format!("The theme cannot be written: {error}"));
                return out;
            }
            Err(()) => return out,
        };
        match answer.place {
            Place::Library => self.to_library(made, cx, &mut out),
            Place::Elsewhere => {
                let name = format!("{}.{THEME_EXTENSION}", made.file.theme.id.as_str());
                let mut request = PickRequest::save("theme")
                    .title("Save Theme")
                    .filter("Theme", &[THEME_EXTENSION])
                    .suggested_extension(THEME_EXTENSION)
                    .file_name(name);
                if let Some(folder) =
                    made.from.as_ref().and_then(|from| cx.sessions.get(from)).and_then(|session| session.path()?.parent().map(Path::to_path_buf))
                {
                    request = request.directory(folder);
                }
                if cx.files.browser_saves() {
                    let (file, _) = outside(made, cx.sessions);
                    self.write_embedding(file, Landing::Copy { request }, cx, &mut out);
                } else {
                    self.picks.push((cx.files.pick(request), PickFor::Save(made)));
                }
            }
        }
        out
    }

    /// Takes the conflict dialog's answer; `None` when it was cancelled. A conflict that waited asks next.
    pub fn resolved(&mut self, choice: Option<ConflictChoice>, cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        if let (Some(conflict), Some(choice)) = (self.conflict.take(), choice) {
            self.resolve(conflict, choice, cx, &mut out);
        }
        if self.conflict.is_none()
            && let Some((conflict, dialog)) = self.waiting_conflicts.pop_front()
        {
            self.conflict = Some(conflict);
            self.asked.push(DocumentDialog::Conflict(dialog));
        }
        self.settle();
        out
    }

    fn resolve(&mut self, conflict: Conflict, choice: ConflictChoice, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
        let key = match conflict {
            Conflict::Theme(key) => key,
            Conflict::Companion(saving) => {
                if choice == ConflictChoice::Overwrite {
                    self.overwrite_companion(saving, cx, out);
                }
                return;
            }
        };
        match choice {
            ConflictChoice::Reload => self.reload(&key, cx, out),
            ConflictChoice::Overwrite => self.overwrite(&key, cx, out),
            ConflictChoice::SaveAs => {
                if let Some(session) = cx.sessions.get(&key) {
                    let name = session.draft().name.clone();
                    self.ask_name(Naming::SaveAs(key), "Save Theme As", true, name);
                }
            }
        }
    }

    /// Takes the answers that came in: picks, imports, reloads and the library save. The host calls it each frame
    /// after [`ThemeLibrary::sync`], which takes the suite's new snapshot.
    pub fn poll(&mut self, mut cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = self.take_answers(reborrow(&mut cx));
        self.finish_closing(cx, &mut out);
        self.settle();
        out
    }

    fn take_answers(&mut self, mut cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        let picks = std::mem::take(&mut self.picks);
        for (pick, purpose) in picks {
            let Some(picked) = cx.files.take_answer(pick) else {
                self.picks.push((pick, purpose));
                continue;
            };
            if matches!(purpose, PickFor::Copy) {
                match &picked {
                    Picked::Downloaded(name) => out.notes.push(format!("{name} was downloaded")),
                    Picked::Saved { path, .. } => out.notes.push(format!("{} was saved", path.display())),
                    Picked::Failed(message) => out.notes.push(message.clone()),
                    _ => {}
                }
                continue;
            }
            let path = match &picked {
                Picked::Paths(paths) => paths.first().cloned(),
                Picked::Saved { path, .. } => Some(path.clone()),
                Picked::Unavailable(cause) => {
                    out.notes.push(format!("No file dialog can open here: {cause}"));
                    None
                }
                Picked::Failed(message) => {
                    out.notes.push(message.clone());
                    None
                }
                _ => None,
            };
            let Some(path) = path else { continue };
            match purpose {
                PickFor::Open => self.open_path(&path, reborrow(&mut cx), &mut out),
                PickFor::Save(made) => self.save_made_to(&path, made, reborrow(&mut cx), &mut out),
                PickFor::Copy => {}
            }
        }
        self.take_store_answers(&mut cx, &mut out);
        let snapshot = Arc::clone(cx.suite.snapshot());
        let listing = std::mem::take(&mut self.listing);
        for (id, from) in listing {
            // The snapshot that carries an import's result lists its file: one that lists it no more lost it since.
            if !snapshot.index.iter().any(|entry| entry.id == id) {
                out.notes.push(gone_note(id.as_str()));
                continue;
            }
            if cx.list.get(&id).is_none() {
                self.listing.push((id, from));
                continue;
            }
            if let Some(root) = cx.library.open(cx.suite, &id, cx.list, cx.sessions) {
                out.show = Some(ShownDocument { key: SessionKey::Theme(id), root });
            }
            if let Some(from) = from {
                drop_draft(cx.sessions, &from, &mut out);
            }
        }
        out
    }

    fn take_store_answers(&mut self, cx: &mut DocumentCx<'_>, out: &mut DocumentsOutput) {
        self.take_companion_answers(cx, out);
        if let Some((id, result)) = cx.suite.take_saved()
            && let Some((saving, file)) = self.saving.take()
        {
            if saving != id {
                self.saving = Some((saving, file));
            } else {
                let key = SessionKey::Theme(id);
                match &result {
                    Ok(stamp) => {
                        if let Some(session) = cx.sessions.get_mut(&key) {
                            session.saved_as(file.clone(), ThemeSource::library(*stamp));
                            out.discarded.push(key.clone());
                        }
                    }
                    Err(StoreError::Changed(_)) => self.ask_conflict(&key, cx.sessions),
                    Err(error) => out.notes.push(format!("The theme was not saved: {error}")),
                }
                out.saved.push((key, result.map(|_| file.theme.version)));
            }
        }
        let snapshot = Arc::clone(cx.suite.snapshot());
        let imports: Vec<u64> = self.imports.keys().copied().collect();
        for request in imports {
            let Some(result) = snapshot.result(request) else { continue };
            let Some(then) = self.imports.remove(&request) else { continue };
            let landed = match result {
                Ok(OpOutput::Imported(id)) => Some(Ok(id.clone())),
                Ok(_) => None,
                Err(error) => Some(Err(error.clone())),
            };
            out.imported.extend(landed.map(|landed| (request, landed)));
            match (result, then) {
                (Ok(OpOutput::Imported(id)), Then::Show(from)) => self.listing.push((id.clone(), from)),
                (Ok(OpOutput::Imported(_)), Then::Copied(name)) => out.notes.push(copied_note(&name)),
                (Ok(OpOutput::Imported(id)), Then::Added(name)) => out.notes.push(format!("Added “{name}” to the library as {}", id.as_str())),
                (Ok(_), _) => {}
                (Err(error), _) => out.notes.push(format!("The theme was not added to the library: {error}")),
            }
        }
        self.take_exports(&snapshot, cx, out);
        let reloads: Vec<u64> = self.reloads.keys().copied().collect();
        for request in reloads {
            let Some(result) = snapshot.result(request) else { continue };
            let Some(id) = self.reloads.remove(&request) else { continue };
            let stamp = snapshot.index.iter().find(|entry| entry.id == id).map(|entry| entry.stamp);
            let parsed = match result {
                Ok(OpOutput::Exported(bytes)) => format::parse(bytes).map_err(|error| error.to_string()),
                Ok(_) => continue,
                Err(error) => Err(error.to_string()),
            };
            let key = SessionKey::Theme(id);
            match (parsed, stamp, cx.sessions.get_mut(&key)) {
                (Ok(file), Some(stamp), Some(session)) => {
                    session.take_disk(file, ThemeSource::library(stamp));
                    out.discarded.push(key);
                }
                (Err(error), _, _) => out.notes.push(format!("The theme cannot be reloaded: {error}")),
                _ => {}
            }
        }
    }

    /// Writes the theme `file` where `landing` says. A set the draft names that the file does not carry is asked for
    /// from the library first; the write waits for the answers.
    fn write_embedding(&mut self, file: ThemeFile, landing: Landing, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
        let watch = cx.suite.watch();
        let wanted = embed::wanted(&file);
        let pack = wanted.pack.map(|id| (watch.request(Op::ExportPack(id.clone())), id));
        let icons = wanted.app_icons.map(|id| (watch.request(Op::ExportAppIcons(id.clone())), id));
        if pack.is_none() && icons.is_none() {
            land(file, landing, cx, out, &mut self.picks);
        } else {
            self.embedding.push(Embedding { file, pack, icons, landing });
        }
    }

    /// Takes the library copies asked for by [`write_embedding`](Self::write_embedding) and writes the files whose sets
    /// are all in. A set the library lacks is left out, with a note; any other failure stops that write.
    fn take_exports(&mut self, snapshot: &craft_theme_store::Snapshot, cx: &mut DocumentCx<'_>, out: &mut DocumentsOutput) {
        let waiting = std::mem::take(&mut self.embedding);
        for mut pending in waiting {
            let mut failed = false;
            if let Some((request, id)) = pending.pack.clone()
                && let Some(result) = snapshot.result(request)
            {
                pending.pack = None;
                if let Some(copy) = exported_bytes(result) {
                    let embedded = embed::embed_pack(&mut pending.file, &id, copy);
                    failed |= take_embedded(embedded, &pending.landing, out);
                }
            }
            if let Some((request, id)) = pending.icons.clone()
                && let Some(result) = snapshot.result(request)
            {
                pending.icons = None;
                if let Some(copy) = exported_bytes(result) {
                    let embedded = embed::embed_app_icons(&mut pending.file, &id, copy);
                    failed |= take_embedded(embedded, &pending.landing, out);
                }
            }
            if failed {
                continue;
            }
            if pending.pack.is_some() || pending.icons.is_some() {
                self.embedding.push(pending);
            } else {
                land(pending.file, pending.landing, reborrow(cx), out, &mut self.picks);
            }
        }
    }

    fn ask_name(&mut self, naming: Naming, title: &'static str, offers_place: bool, name: String) {
        self.naming = Some(naming);
        self.asked.push(DocumentDialog::Name(NameDialog::new(title, offers_place, name)));
    }

    fn ask_conflict(&mut self, key: &SessionKey, sessions: &Sessions) {
        let name = sessions.get(key).map(|session| session.draft().name.clone()).unwrap_or_default();
        self.ask_about(Conflict::Theme(key.clone()), ConflictDialog { id: dialog_id("theme.conflict"), name, companion: None, open: true });
    }

    fn ask_companion_conflict(&mut self, saving: CompanionSaving) {
        let name = saving.file.name().to_owned();
        let companion = Some(saving.file.companion());
        self.ask_about(Conflict::Companion(saving), ConflictDialog { id: dialog_id("theme.conflict"), name, companion, open: true });
    }

    /// Asks `dialog` about `conflict` now, or once the questions asked before it are answered.
    fn ask_about(&mut self, conflict: Conflict, dialog: ConflictDialog) {
        if self.conflict.is_some() {
            self.waiting_conflicts.push_back((conflict, dialog));
        } else {
            self.conflict = Some(conflict);
            self.asked.push(DocumentDialog::Conflict(dialog));
        }
    }

    /// Writes the companion of `saving`, from `source`, to the library: over its file, against the stamp it was read
    /// with, or as a new file (the store gives a free id when its id is taken).
    fn save_companion(&mut self, suite: &mut SuiteClient, source: CompanionSource, saving: CompanionSaving, out: &mut DocumentsOutput) {
        let noun = saving.file.companion().noun();
        let text = match saving.file.write() {
            Ok(text) => Arc::<[u8]>::from(text.into_bytes()),
            Err(error) => {
                out.notes.push(format!("The {noun} cannot be written: {error}"));
                return;
            }
        };
        match source {
            CompanionSource::Library { stamp } => {
                if self.companion_saving.is_none() && save_to_library(suite, &saving.file, text, stamp) {
                    self.companion_saving = Some(saving);
                }
            }
            CompanionSource::New => {
                let request = suite.watch().request(import_op(saving.file.companion(), text));
                self.companion_imports.insert(request, saving);
            }
            CompanionSource::Embedded => {}
        }
    }

    /// Overwrite, the answer to a companion's conflict: the companion written against the stamp its file has now.
    fn overwrite_companion(&mut self, saving: CompanionSaving, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
        match library_stamp(cx.suite.snapshot(), saving.file.companion(), saving.file.id()) {
            Some(stamp) => self.save_companion(cx.suite, CompanionSource::library(stamp), saving, out),
            None => out.notes.push(format!("The {} {} is no longer in the library", saving.file.companion().noun(), saving.file.id())),
        }
    }

    /// Takes the answers of companion saves and imports, and goes on with what follows each written companion.
    fn take_companion_answers(&mut self, cx: &mut DocumentCx<'_>, out: &mut DocumentsOutput) {
        if let Some(saving) = self.companion_saving.take() {
            match take_saved(cx.suite, saving.file.companion()) {
                Some((id, result)) if id == saving.file.id() => match result {
                    Ok(stamp) => self.companion_landed(saving, CompanionSource::library(stamp), cx, out),
                    Err(StoreError::Changed(_)) => self.ask_companion_conflict(saving),
                    Err(error) => out.notes.push(format!("The {} was not saved: {error}", saving.file.companion().noun())),
                },
                _ => self.companion_saving = Some(saving),
            }
        }
        let snapshot = Arc::clone(cx.suite.snapshot());
        let requests: Vec<u64> = self.companion_imports.keys().copied().collect();
        for request in requests {
            let Some(result) = snapshot.result(request) else { continue };
            let Some(saving) = self.companion_imports.remove(&request) else { continue };
            let id = match result {
                Ok(output) => match imported_id(output) {
                    Some(id) => id.to_owned(),
                    None => continue,
                },
                Err(error) => {
                    out.notes.push(format!("The {} was not added to the library: {error}", saving.file.companion().noun()));
                    continue;
                }
            };
            // The snapshot that carries the import's result lists the file under the id the store gave: one that does
            // not lost it since.
            match library_stamp(&snapshot, saving.file.companion(), &id) {
                Some(stamp) => {
                    let CompanionSaving { key, file, then } = saving;
                    if let Some(file) = file.with_id(&id) {
                        self.companion_landed(CompanionSaving { key, file, then }, CompanionSource::library(stamp), cx, out);
                    }
                }
                None => out.notes.push(gone_note(&id)),
            }
        }
    }

    /// A companion is in the library as `saving.file`, from `source`: the session takes it as that companion's saved
    /// version, and what was waiting on it goes on: the next companion with changes, then the theme.
    fn companion_landed(&mut self, saving: CompanionSaving, source: CompanionSource, cx: &mut DocumentCx<'_>, out: &mut DocumentsOutput) {
        let CompanionSaving { key, file, then } = saving;
        let companion = file.companion();
        let saved = file.clone();
        if let Some(session) = cx.sessions.get_mut(&key) {
            session.saved_companion(file, source);
        }
        let next = cx.sessions.get(&key).and_then(|session| session.next_to_save(Some(companion)));
        match then {
            After::Save(key) => match (next, cx.sessions.get(&key)) {
                (Some((file, source)), _) => {
                    self.save_companion(cx.suite, source, CompanionSaving { key: key.clone(), file, then: After::Save(key) }, out)
                }
                (None, Some(session)) if session.is_theme_dirty() => self.save(&key, reborrow(cx), out),
                (None, Some(session)) if !session.is_dirty() => out.discarded.push(key),
                _ => {}
            },
            After::Import(mut made) => {
                // A new companion the store gave a free id: the new theme names that one.
                if !saved.is_named_by(&made.file.theme) {
                    saved.name_in(&mut made.file.theme);
                    match format::write(&made.file) {
                        Ok(text) => made.text = text,
                        Err(error) => {
                            out.notes.push(format!("The theme cannot be written: {error}"));
                            return;
                        }
                    }
                }
                match next {
                    Some((file, source)) => self.save_companion(cx.suite, source, CompanionSaving { key, file, then: After::Import(made) }, out),
                    None => {
                        self.import_made(cx.suite, made);
                    }
                }
            }
        }
    }

    fn import(&mut self, suite: &SuiteClient, text: String, then: Then) -> u64 {
        let request = suite.watch().request(Op::Import { bytes: Arc::from(text.into_bytes()), as_copy: true });
        self.imports.insert(request, then);
        request
    }

    /// Save of the document `key`: a library theme through the store with its stamp, a theme file after checking its
    /// stamp.
    fn save(&mut self, key: &SessionKey, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
        let Some(session) = cx.sessions.get(key).filter(|session| !session.is_read_only()) else { return };
        let (file, text) = match session.to_save() {
            Ok(saved) => saved,
            Err(error) => {
                out.notes.push(format!("The theme cannot be written: {error}"));
                out.saved.push((key.clone(), Err(StoreError::Format(error))));
                return;
            }
        };
        match (session.source().clone(), key) {
            (ThemeSource::Library { stamp }, SessionKey::Theme(id)) => {
                if self.is_saving_companion() {
                    return;
                }
                if let Some((file, source)) = session.next_to_save(None) {
                    self.save_companion(cx.suite, source, CompanionSaving { key: key.clone(), file, then: After::Save(key.clone()) }, out);
                    return;
                }
                if self.saving.is_none() && cx.suite.save_theme(id.clone(), Arc::from(text.into_bytes()), stamp) {
                    self.saving = Some((id.clone(), file));
                }
            }
            (ThemeSource::File { path, stamp }, _) => {
                if !self.is_embedding(key) {
                    if FileStamp::of_file(&path) == Some(stamp) {
                        self.write_embedding(file, Landing::Save { key: key.clone(), path }, cx, out);
                    } else {
                        self.ask_conflict(key, cx.sessions);
                    }
                }
            }
            _ => {}
        }
    }

    fn reload(&mut self, key: &SessionKey, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
        match key {
            SessionKey::Theme(id) => {
                let request = cx.suite.watch().request(Op::Export(id.clone()));
                self.reloads.insert(request, id.clone());
            }
            SessionKey::File(path) => match read_file(cx.files, path) {
                Ok((file, stamp)) => {
                    if let Some(session) = cx.sessions.get_mut(key) {
                        session.take_disk(file, ThemeSource::file(Arc::clone(path), stamp));
                        out.discarded.push(key.clone());
                    }
                }
                Err(error) => out.notes.push(error),
            },
        }
    }

    fn overwrite(&mut self, key: &SessionKey, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
        let Some(session) = cx.sessions.get(key) else { return };
        let (file, text) = match session.to_save() {
            Ok(saved) => saved,
            Err(error) => {
                out.notes.push(format!("The theme cannot be written: {error}"));
                return;
            }
        };
        match key {
            SessionKey::Theme(id) => {
                let now = cx.suite.snapshot().index.iter().find(|entry| entry.id == *id).map(|entry| entry.stamp);
                match now {
                    Some(stamp) => {
                        if self.saving.is_none() && cx.suite.save_theme(id.clone(), Arc::from(text.into_bytes()), stamp) {
                            self.saving = Some((id.clone(), file));
                        }
                    }
                    None => out.notes.push(format!("{} is no longer in the library: use Save As", id.as_str())),
                }
            }
            SessionKey::File(path) => {
                if !self.is_embedding(key) {
                    self.write_embedding(file, Landing::Save { key: key.clone(), path: Arc::clone(path) }, cx, out);
                }
            }
        }
    }

    /// Opens the theme file at `path`: one in the library folder as the library theme of its name, any other as a
    /// document of its own.
    fn open_path(&mut self, path: &Path, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
        if cx.suite.is_library_file(path) {
            let listed =
                path.file_stem().and_then(|stem| stem.to_str()).and_then(|stem| ThemeId::parse(stem).ok()).filter(|id| cx.list.get(id).is_some());
            match listed {
                Some(id) => {
                    if let Some(root) = cx.library.open(cx.suite, &id, cx.list, cx.sessions) {
                        out.show = Some(ShownDocument { key: SessionKey::Theme(id), root });
                    }
                }
                None => out.notes.push(format!("{} is not a theme the library lists", path.display())),
            }
            return;
        }
        let key = SessionKey::File(Arc::from(path));
        if cx.sessions.get(&key).is_none() {
            match read_file(cx.files, path) {
                Ok((file, stamp)) => {
                    cx.sessions.open(ThemeSession::file(file, path, stamp));
                }
                Err(error) => {
                    out.notes.push(error);
                    return;
                }
            }
        }
        if let Some(session) = cx.sessions.get(&key) {
            out.show = Some(ShownDocument { root: RootTheme::Library(Arc::clone(&*session.saved())), key });
        }
    }

    /// Writes the new theme `made` at the path the save picker answered: into the library through the store when the
    /// path is in the library folder, else as a theme file that opens as its own document.
    fn save_made_to(&mut self, path: &Path, made: Made, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
        if cx.suite.is_library_file(path) {
            self.to_library(made, cx, out);
            return;
        }
        let kept = made.kept.clone();
        let (file, from) = outside(made, cx.sessions);
        self.write_embedding(file, Landing::New { path: path.to_path_buf(), from, kept }, cx, out);
    }

    /// Adds the new theme `made` to the library. It names the companion drafts of the session it came from (Save As),
    /// so those with changes or no file yet are written first, as Save writes them.
    fn to_library(&mut self, made: Made, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
        let next = made.from.as_ref().and_then(|from| Some((from.clone(), cx.sessions.get(from)?.next_to_save(None)?)));
        match next {
            Some((key, (file, source))) => self.save_companion(cx.suite, source, CompanionSaving { key, file, then: After::Import(made) }, out),
            None => {
                self.import_made(cx.suite, made);
            }
        }
    }

    /// Imports the new theme `made` into the library: shown once listed, unless its original stays shown. Returns the
    /// store request.
    fn import_made(&mut self, suite: &SuiteClient, made: Made) -> u64 {
        let then = match made.kept {
            Some(name) => Then::Copied(name),
            None => Then::Show(made.from),
        };
        self.import(suite, made.text, then)
    }
}

/// Writes the theme `file` where `landing` says, with the sets it now carries.
fn land(file: ThemeFile, landing: Landing, cx: DocumentCx<'_>, out: &mut DocumentsOutput, picks: &mut Vec<(PickId, PickFor)>) {
    let text = match format::write(&file) {
        Ok(text) => text,
        Err(error) => {
            if let Landing::Path { path } = landing {
                out.exported.push((path, Err(error.to_string())));
            }
            out.notes.push(format!("The theme cannot be written: {error}"));
            return;
        }
    };
    match landing {
        Landing::Save { path, .. } => write_file(cx.files, cx.sessions, &path, file, &text, WriteIntent::Save, out),
        Landing::Copy { request } => picks.push((cx.files.save(request, text.into_bytes()), PickFor::Copy)),
        Landing::Path { path } => {
            let written = cx.files.write(&path, text.as_bytes(), WriteIntent::SaveAs).map(|_| ()).map_err(|error| error.to_string());
            out.exported.push((path, written));
        }
        Landing::New { path, from, kept } => {
            if let Err(error) = cx.files.write(&path, text.as_bytes(), WriteIntent::SaveAs) {
                out.notes.push(format!("The theme was not saved: {error}"));
                return;
            }
            let Some(stamp) = FileStamp::of_file(&path) else {
                out.notes.push(format!("{} was written but cannot be read back", path.display()));
                return;
            };
            let session = cx.sessions.replace(ThemeSession::file(file, path.as_path(), stamp));
            match kept {
                Some(name) => out.notes.push(copied_note(&name)),
                None => out.show = Some(ShownDocument { key: session.key(), root: RootTheme::Library(Arc::clone(&*session.saved())) }),
            }
            if let Some(from) = from {
                drop_draft(cx.sessions, &from, out);
            }
        }
    }
}

/// The draft of the document `key` as a file for sharing, with the drafts of the sets it names; none (with a note when
/// it can't be written) when the document is not open.
fn shared_file(key: &SessionKey, sessions: &Sessions, out: &mut DocumentsOutput) -> Option<ThemeFile> {
    let session = sessions.get(key)?;
    match session.saved_file_of((***session.draft()).clone()) {
        Ok(mut file) => {
            session.embed_drafts(&mut file);
            Some(file)
        }
        Err(error) => {
            out.notes.push(format!("The theme cannot be written: {error}"));
            None
        }
    }
}

/// The library's copy of a set an export asked for, as [`embed`] takes it; none for an answer of another kind.
fn exported_bytes(result: &Result<OpOutput, StoreError>) -> Option<Result<&[u8], &StoreError>> {
    match result {
        Ok(OpOutput::Exported(bytes)) => Some(Ok(bytes)),
        Ok(_) => None,
        Err(error) => Some(Err(error)),
    }
}

/// Notes what came of embedding one set into a file on its way to `landing`; true when the write stops.
fn take_embedded(embedded: embed::Embedded, landing: &Landing, out: &mut DocumentsOutput) -> bool {
    match embedded {
        embed::Embedded::Carried => false,
        embed::Embedded::Left(why) => {
            out.notes.push(why);
            false
        }
        embed::Embedded::Failed(error) => {
            if let Landing::Path { path } = landing {
                out.exported.push((path.clone(), Err(error.to_string())));
            }
            out.notes.push(format!("The theme was not saved: {error}"));
            true
        }
        _ => false,
    }
}

/// The note for a copy saved while its original stays shown.
fn copied_note(name: &str) -> String {
    format!("Saved a copy as {name}")
}

/// The note for a file the store added that the library no longer lists (another app removed it).
fn gone_note(id: &str) -> String {
    format!("{id} was added to the library but is no longer in it")
}

/// The theme file of `made` as a file outside the library holds it: with the drafts of the companions it names, from
/// the session it came from (Save As); and that session.
fn outside(made: Made, sessions: &Sessions) -> (ThemeFile, Option<SessionKey>) {
    let Made { mut file, from, .. } = made;
    if let Some(session) = from.as_ref().and_then(|from| sessions.get(from)) {
        session.embed_drafts(&mut file);
    }
    (*file, from)
}

/// A shorter-lived copy of `cx`, for a step inside a step.
fn reborrow<'b>(cx: &'b mut DocumentCx<'_>) -> DocumentCx<'b> {
    DocumentCx { suite: cx.suite, files: cx.files, library: cx.library, list: cx.list, sessions: cx.sessions, shown: cx.shown }
}

/// A new theme `file` as text, from the session `from`.
fn made(file: ThemeFile, from: Option<SessionKey>) -> Result<Made, format::FormatErrors> {
    let text = format::write(&file)?;
    Ok(Made { file: Box::new(file), text, from, kept: None })
}

/// Closes the document `key`: its session and draft record go, and the host shows another in its place.
fn close(key: &SessionKey, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
    cx.sessions.remove(key.clone());
    out.discarded.push(key.clone());
    out.closed.push(key.clone());
}

/// Export › Icon Set or App-Icon Set: the draft of the library set the document `key` names, written where the user
/// picks.
fn export_set(command: ThemeCommands, key: &SessionKey, cx: &DocumentCx<'_>, picks: &mut Vec<(PickId, PickFor)>, out: &mut DocumentsOutput) {
    let Some(session) = cx.sessions.get(key) else { return };
    let written = match command {
        ThemeCommands::ExportIconSet => {
            session.pack().as_ref().map(|pack| (pack.id.as_str().to_owned(), icon_pack::to_file(pack).and_then(|file| icon_pack::write(&file))))
        }
        _ => session.app_icons().as_ref().map(|set| (set.id.as_str().to_owned(), app_icons::to_file(set).and_then(|file| app_icons::write(&file)))),
    };
    let Some((id, written)) = written else { return };
    match written {
        Ok(text) => {
            let (title, kind) =
                if command == ThemeCommands::ExportIconSet { ("Export Icon Set", "Icon set") } else { ("Export App-Icon Set", "App-icon set") };
            let request =
                PickRequest::save("theme-set").title(title).filter(kind, &["json"]).suggested_extension("json").file_name(format!("{id}.json"));
            picks.push((cx.files.save(request, text.into_bytes()), PickFor::Copy));
        }
        Err(error) => out.notes.push(format!("{id} cannot be written: {error}")),
    }
}

/// Drops the draft of the session `from` after Save As took it to a new theme.
fn drop_draft(sessions: &mut Sessions, from: &SessionKey, out: &mut DocumentsOutput) {
    if let Some(session) = sessions.get_mut(from) {
        session.drop_draft();
        out.discarded.push(from.clone());
    }
}

/// The theme file at `path`, parsed, and its stamp.
fn read_file(files: &dyn Files, path: &Path) -> Result<(ThemeFile, FileStamp), String> {
    let bytes = files.read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let file = format::parse_shared(&bytes).map_err(|error| format!("{}: {error}", path.display()))?;
    let stamp = FileStamp::of_file(path).ok_or_else(|| format!("{} cannot be read", path.display()))?;
    Ok((file, stamp))
}

/// Writes `text` (the file `file`) at `path`, the theme file of a document, and makes it the session's saved theme.
fn write_file(
    files: &dyn Files,
    sessions: &mut Sessions,
    path: &Arc<Path>,
    file: ThemeFile,
    text: &str,
    intent: WriteIntent,
    out: &mut DocumentsOutput,
) {
    if let Err(error) = files.write(path, text.as_bytes(), intent) {
        out.notes.push(format!("The theme was not saved: {error}"));
        return;
    }
    let key = SessionKey::File(Arc::clone(path));
    match (FileStamp::of_file(path), sessions.get_mut(&key)) {
        (Some(stamp), Some(session)) => {
            session.saved_as(file, ThemeSource::file(Arc::clone(path), stamp));
            out.discarded.push(key);
        }
        (None, _) => out.notes.push(format!("{} was written but cannot be read back", path.display())),
        _ => {}
    }
}
