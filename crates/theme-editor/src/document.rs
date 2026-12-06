//! The theme as a document: New, Open, Save, Save As, Duplicate and Add to library over the suite library and theme
//! files outside it, with the name and conflict dialogs they ask.
//!
//! A document is the theme and the library pack it names. Save of a library theme writes the pack first, when it has
//! changes, then the theme, each against its stamp; a theme file outside the library carries its pack inside it.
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
use crate::session::{PackSource, SessionKey, Sessions, ThemeSession, ThemeSource};
use craft_host::{Files, PickId, PickRequest, Picked, WriteIntent};
use craft_theme::format::{self, ThemeFile};
use craft_theme::icon_pack::IconPackFile;
use craft_theme::{AppIconSetId, IconPackId, ModePins, ModeSeeds, ThemeDef, ThemeId, Variants, app_icons, builtins, icon_pack};
use craft_theme_store::{FileStamp, Op, OpOutput, StoreError, SuiteClient};
use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, CommandSet, Entry, Show as _, ShowContainer as _};
use craft_ui::dialog::{DialogHost, DialogId, DialogResult, DialogStack, Prompt, StackDialog, dialog_id};
use craft_ui::form::{Field, Help};
use craft_ui::patterns::form_dialogs::FormDialog;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::text::TextField;
use egui::Ui;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The document commands of the theme editor. The host routes them to [`ThemeDocuments::run`] and shows them where it
/// keeps its document commands; [`ThemeDocuments::is_enabled`] says which apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CommandSet)]
#[command(prefix = "theme")]
#[non_exhaustive]
pub enum ThemeCommands {
    /// A new library theme from the default theme's seeds, under a name the user gives.
    #[command(label = "New…")]
    New,
    /// Opens a theme file: one in the library folder as a library theme, any other as a file of its own.
    #[command(label = "Open…")]
    Open,
    /// Writes the shown theme's draft with the next version.
    #[command(label = "Save")]
    Save,
    /// Writes the draft as a new theme, in the library or a file, which becomes the shown document; the theme it came
    /// from goes back to its saved state.
    #[command(label = "Save As…")]
    SaveAs,
    /// Writes the shown theme as saved as a new theme, in the library or a file; the theme it came from keeps its draft.
    #[command(label = "Duplicate…")]
    Duplicate,
    /// Adds the shown theme file's draft to the library; a taken id gets a new one.
    #[command(label = "Add to Library")]
    AddToLibrary,
}

impl ThemeCommands {
    /// Every document command, in menu order.
    pub const ALL: [ThemeCommands; 6] =
        [ThemeCommands::New, ThemeCommands::Open, ThemeCommands::Save, ThemeCommands::SaveAs, ThemeCommands::Duplicate, ThemeCommands::AddToLibrary];
}

/// The id of a theme named `name`: lowercase ASCII letters and digits, every other run one `-`, at most 64 bytes.
/// It has no `.`, so it is never a built-in's `craft.` id; a name the id rules refuse as it stands (a Windows device
/// name) gets `-theme`. `None` when the name has no letter or digit.
pub fn slug(name: &str) -> Option<ThemeId> {
    const MAX_ID: usize = 64;
    let mut slug = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(MAX_ID);
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        return None;
    }
    ThemeId::parse_user(slug).or_else(|_| ThemeId::parse_user(&format!("{slug}-theme"))).ok()
}

/// Where Save As and Duplicate write the new theme.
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
    /// The name as typed; the id is its [`slug`].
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
    New,
    SaveAs(SessionKey),
    Duplicate(SessionKey),
}

/// The name of a new theme, with where it goes for Save As and Duplicate: a form dialog with a name field and the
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
            let id = slug(&value.name);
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
        slug(&self.value.name).is_some().then(|| self.value.clone())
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
/// Overwrite, Save As… or Cancel; for the icon pack a theme names, Overwrite or Cancel (taking the pack's file as it
/// is now would drop pack edits from the history the theme edits share).
pub struct ConflictDialog {
    id: DialogId,
    name: String,
    pack: bool,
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

/// The answers to a pack's conflict, in the order given to the prompt.
const PACK_CONFLICT_ANSWERS: [ConflictAnswer; 2] =
    [(Some(ConflictChoice::Overwrite), "Overwrite", DialogRole::Destructive), (None, "Cancel", DialogRole::Cancel)];

impl StackDialog for ConflictDialog {
    type Result = ConflictChoice;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<ConflictChoice>> {
        let message = format!("Another app changed “{}” since it was opened or saved.", self.name);
        let (table, title, paragraph): (&[ConflictAnswer], _, _) = if self.pack {
            (&PACK_CONFLICT_ANSWERS, "The icon pack changed on disk", "Overwrite replaces it with your version. Cancel leaves both as they are.")
        } else {
            (
                &CONFLICT_ANSWERS,
                "The theme changed on disk",
                "Reload shows the file as it is now and drops your changes. Overwrite replaces it with your version. Save As keeps both.",
            )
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
    /// The name of a new theme.
    Name(NameDialog),
    /// A save over a changed file.
    Conflict(ConflictDialog),
}

impl DocumentDialog {
    /// Opens the dialog on `host`.
    pub fn open_on(self, host: &mut DialogHost) {
        match self {
            DocumentDialog::Name(dialog) => {
                host.open(dialog);
            }
            DocumentDialog::Conflict(dialog) => {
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
}

impl DocumentsOutput {
    fn merge(&mut self, other: DocumentsOutput) {
        if other.show.is_some() {
            self.show = other.show;
        }
        self.notes.extend(other.notes);
        self.discarded.extend(other.discarded);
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
    file: ThemeFile,
    text: String,
    from: Option<SessionKey>,
}

/// What an import into the library is for.
enum Then {
    /// Show the new theme once the library lists it; drop the draft of the session it came from.
    Show(Option<SessionKey>),
    /// Say that the theme named so was added.
    Added(String),
}

/// What a pick is for.
enum PickFor {
    Open,
    Save(Made),
    /// A theme file the browser takes (Save As where the file service saves through the browser): the document stays
    /// as it is, since the page keeps no file of it.
    Browser,
}

/// Where a theme file goes once the sets it carries are in hand.
enum Landing {
    /// The theme file of the document `key`, at `path`.
    Save { key: SessionKey, path: Arc<Path> },
    /// A new theme file at `path`, from the session `from` (Save As).
    New { path: PathBuf, from: Option<SessionKey> },
    /// A copy the browser saves or downloads, asked for by `request`.
    Browser { request: PickRequest },
}

/// What follows a pack save once the pack is written.
enum AfterPack {
    /// Save of the document's theme (which writes nothing more when the theme has no changes).
    Save(SessionKey),
    /// The import of a new theme that names the pack (Save As into the library).
    Import(Made),
}

/// A pack on its way to the library: the document whose draft it is, the file written, and what follows.
struct PackSaving {
    key: SessionKey,
    file: IconPackFile,
    then: AfterPack,
}

/// A save whose file another app changed, waiting for the conflict dialog's answer.
enum Conflict {
    /// The theme of the document.
    Theme(SessionKey),
    /// The pack a library theme names.
    Pack(PackSaving),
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
    conflict: Option<Conflict>,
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
    /// The library pack save in flight.
    pack_saving: Option<PackSaving>,
    /// New packs on their way into the library, by import request.
    pack_imports: BTreeMap<u64, PackSaving>,
    /// New packs the store imported under the id given, waiting for the library to list them with their stamps.
    pack_listing: Vec<(PackSaving, IconPackId)>,
}

impl ThemeDocuments {
    /// Nothing started.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `command` applies to the document `shown` now: Save to an editable document with changes and no save in
    /// flight, Save As and Duplicate to any open document, Add to Library to a theme file, Open while the file service
    /// can pick.
    pub fn is_enabled(&self, command: ThemeCommands, sessions: &Sessions, shown: &SessionKey, files: &dyn Files) -> bool {
        let session = sessions.get(shown);
        match command {
            ThemeCommands::New => true,
            ThemeCommands::Open => files.can_pick(),
            ThemeCommands::Save => {
                session.is_some_and(|session| !session.is_read_only() && session.is_dirty())
                    && self.saving.is_none()
                    && !self.is_saving_pack()
                    && !self.is_embedding(shown)
            }
            ThemeCommands::SaveAs | ThemeCommands::Duplicate => session.is_some(),
            ThemeCommands::AddToLibrary => session.is_some_and(|session| session.path().is_some()),
        }
    }

    fn is_saving_pack(&self) -> bool {
        self.pack_saving.is_some() || !self.pack_imports.is_empty() || !self.pack_listing.is_empty()
    }

    fn is_embedding(&self, key: &SessionKey) -> bool {
        self.embedding.iter().any(|pending| matches!(&pending.landing, Landing::Save { key: waiting, .. } if waiting == key))
    }

    /// Starts `command` on the document `cx` shows.
    pub fn run(&mut self, command: ThemeCommands, cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        let shown = cx.shown.clone();
        match command {
            ThemeCommands::New => self.ask_name(Naming::New, "New Theme", false, String::new()),
            ThemeCommands::Open => {
                let mut request = PickRequest::open("theme").title("Open Theme").filter("Theme", &["json"]);
                if let Some(folder) = cx.suite.library_folder() {
                    request = request.default_directory(folder);
                }
                self.picks.push((cx.files.pick(request), PickFor::Open));
            }
            ThemeCommands::Save => self.save(&shown, cx, &mut out),
            ThemeCommands::SaveAs => {
                if let Some(session) = cx.sessions.get(&shown) {
                    let name = session.draft().name.clone();
                    self.ask_name(Naming::SaveAs(shown), "Save Theme As", true, name);
                }
            }
            ThemeCommands::Duplicate => {
                if let Some(session) = cx.sessions.get(&shown) {
                    let name = format!("{} copy", session.saved().name);
                    self.ask_name(Naming::Duplicate(shown), "Duplicate Theme", true, name);
                }
            }
            ThemeCommands::AddToLibrary => match cx.sessions.get(&shown).filter(|session| session.path().is_some()) {
                Some(session) => match session.draft_file() {
                    Ok(text) => {
                        let name = session.draft().name.clone();
                        self.import(cx.suite, text, Then::Added(name));
                    }
                    Err(error) => out.notes.push(format!("The theme cannot be written: {error}")),
                },
                None => out.notes.push("Add to Library takes a theme file opened from disk".to_owned()),
            },
        }
        out
    }

    /// The dialogs asked for since the last call, for the host to open.
    pub fn take_dialogs(&mut self) -> Vec<DocumentDialog> {
        std::mem::take(&mut self.asked)
    }

    /// Opens the dialogs asked for on `host` and takes their answers.
    pub fn on_dialog_host(&mut self, host: &mut DialogHost, mut cx: DocumentCx<'_>) -> DocumentsOutput {
        for dialog in self.take_dialogs() {
            dialog.open_on(host);
        }
        let mut out = DocumentsOutput::default();
        if let Some(result) = host.take::<NameDialog>() {
            out.merge(self.named(result.ok(), reborrow(&mut cx)));
        }
        if let Some(result) = host.take::<ConflictDialog>() {
            out.merge(self.resolved(result.ok(), cx));
        }
        out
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
        let mut out = DocumentsOutput::default();
        let (Some(naming), Some(answer)) = (self.naming.take(), answer) else { return out };
        let Some(id) = slug(&answer.name) else { return out };
        let made = match &naming {
            Naming::New => Ok(new_theme(id, answer.name.trim()).and_then(|file| made(file, None))),
            Naming::SaveAs(from) | Naming::Duplicate(from) => match cx.sessions.get(from) {
                Some(session) => {
                    let save_as = matches!(naming, Naming::SaveAs(_));
                    let mut theme = if save_as { (***session.draft()).clone() } else { (***session.saved()).clone() };
                    theme.id = id;
                    theme.name = answer.name.trim().to_owned();
                    theme.version = 1;
                    let from = (save_as && !session.is_read_only()).then(|| from.clone());
                    Ok(session.file_of(theme).and_then(|file| made(file, from)))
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
        let place = if naming == Naming::New { Place::Library } else { answer.place };
        let mut made = made;
        let save_as = match &naming {
            Naming::SaveAs(from) => cx.sessions.get(from).filter(|session| !session.is_read_only()).map(|session| (from.clone(), session)),
            _ => None,
        };
        match place {
            Place::Library => {
                // The new theme names the pack draft, so the pack is written first, as Save writes it.
                if let Some((from, session)) = save_as
                    && session.path().is_none()
                    && let Some(pack) = session.pack_to_save()
                {
                    match pack {
                        Ok((file, _)) => {
                            let source = session.pack_source().cloned();
                            self.save_pack(cx.suite, source, PackSaving { key: from, file, then: AfterPack::Import(made) }, &mut out);
                        }
                        Err(error) => out.notes.push(format!("The icon pack cannot be written: {error}")),
                    }
                    return out;
                }
                self.import(cx.suite, made.text, Then::Show(made.from));
            }
            Place::Elsewhere => {
                // A theme file outside the library carries the pack draft.
                if let Some((_, session)) = save_as
                    && let Some(pack) = session.embedded_pack()
                    && made.file.theme.icon_pack.as_ref() == Some(&pack.pack.id)
                {
                    made.file.embedded.icon_pack = Some(pack);
                }
                let name = format!("{}.json", made.file.theme.id.as_str());
                let mut request =
                    PickRequest::save("theme").title("Save Theme").filter("Theme", &["json"]).suggested_extension("json").file_name(name);
                if let Some(folder) =
                    made.from.as_ref().and_then(|from| cx.sessions.get(from)).and_then(|session| session.path()?.parent().map(Path::to_path_buf))
                {
                    request = request.directory(folder);
                }
                if cx.files.browser_saves() {
                    self.write_embedding(made.file, Landing::Browser { request }, cx, &mut out);
                } else {
                    self.picks.push((cx.files.pick(request), PickFor::Save(made)));
                }
            }
        }
        out
    }

    /// Takes the conflict dialog's answer; `None` when it was cancelled.
    pub fn resolved(&mut self, choice: Option<ConflictChoice>, cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        let (Some(conflict), Some(choice)) = (self.conflict.take(), choice) else { return out };
        let key = match conflict {
            Conflict::Theme(key) => key,
            Conflict::Pack(saving) => {
                if choice == ConflictChoice::Overwrite {
                    self.overwrite_pack(saving, cx, &mut out);
                }
                return out;
            }
        };
        match choice {
            ConflictChoice::Reload => self.reload(&key, cx, &mut out),
            ConflictChoice::Overwrite => self.overwrite(&key, cx, &mut out),
            ConflictChoice::SaveAs => {
                if let Some(session) = cx.sessions.get(&key) {
                    let name = session.draft().name.clone();
                    self.ask_name(Naming::SaveAs(key), "Save Theme As", true, name);
                }
            }
        }
        out
    }

    /// Takes the answers that came in: picks, imports, reloads and the library save. The host calls it each frame
    /// after [`ThemeLibrary::sync`], which takes the suite's new snapshot.
    pub fn poll(&mut self, mut cx: DocumentCx<'_>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        let picks = std::mem::take(&mut self.picks);
        for (pick, purpose) in picks {
            let Some(picked) = cx.files.take_answer(pick) else {
                self.picks.push((pick, purpose));
                continue;
            };
            if matches!(purpose, PickFor::Browser) {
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
                PickFor::Browser => {}
            }
        }
        self.take_store_answers(&mut cx, &mut out);
        let listing = std::mem::take(&mut self.listing);
        for (id, from) in listing {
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
        self.take_pack_answers(cx, out);
        if let Some((id, result)) = cx.suite.take_saved()
            && let Some((saving, file)) = self.saving.take()
        {
            if saving != id {
                self.saving = Some((saving, file));
            } else {
                let key = SessionKey::Theme(id);
                match result {
                    Ok(stamp) => {
                        if let Some(session) = cx.sessions.get_mut(&key) {
                            session.saved_as(file, ThemeSource::library(stamp));
                            out.discarded.push(key);
                        }
                    }
                    Err(StoreError::Changed(_)) => self.ask_conflict(&key, cx.sessions),
                    Err(error) => out.notes.push(format!("The theme was not saved: {error}")),
                }
            }
        }
        let snapshot = Arc::clone(cx.suite.snapshot());
        let imports: Vec<u64> = self.imports.keys().copied().collect();
        for request in imports {
            let Some(result) = snapshot.result(request) else { continue };
            let Some(then) = self.imports.remove(&request) else { continue };
            match (result, then) {
                (Ok(OpOutput::Imported(id)), Then::Show(from)) => self.listing.push((id.clone(), from)),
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
        let pack = file.theme.icon_pack.clone().filter(|id| !id.is_builtin() && file.embedded.icon_pack.is_none());
        let pack = pack.map(|id| (watch.request(Op::ExportPack(id.clone())), id));
        let icons = file.theme.app_icons.clone().filter(|id| !id.is_builtin() && file.embedded.app_icons.is_none());
        let icons = icons.map(|id| (watch.request(Op::ExportAppIcons(id.clone())), id));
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
                match result {
                    Ok(OpOutput::Exported(bytes)) => match icon_pack::parse(bytes) {
                        Ok(set) => pending.file.embedded.icon_pack = Some(set),
                        Err(error) => out.notes.push(format!("Icon pack {} cannot be embedded: {error}", id.as_str())),
                    },
                    Ok(_) => {}
                    Err(StoreError::NotFound(_)) => out.notes.push(missing_note(&pending.file, "icon pack", id.as_str())),
                    Err(error) => {
                        out.notes.push(format!("The theme was not saved: {error}"));
                        failed = true;
                    }
                }
            }
            if let Some((request, id)) = pending.icons.clone()
                && let Some(result) = snapshot.result(request)
            {
                pending.icons = None;
                match result {
                    Ok(OpOutput::Exported(bytes)) => match app_icons::parse(bytes) {
                        Ok(set) => pending.file.embedded.app_icons = Some(set),
                        Err(error) => out.notes.push(format!("App icons {} cannot be embedded: {error}", id.as_str())),
                    },
                    Ok(_) => {}
                    Err(StoreError::NotFound(_)) => out.notes.push(missing_note(&pending.file, "app-icon set", id.as_str())),
                    Err(error) => {
                        out.notes.push(format!("The theme was not saved: {error}"));
                        failed = true;
                    }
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
        self.conflict = Some(Conflict::Theme(key.clone()));
        self.asked.push(DocumentDialog::Conflict(ConflictDialog { id: dialog_id("theme.conflict"), name, pack: false, open: true }));
    }

    fn ask_pack_conflict(&mut self, saving: PackSaving) {
        let name = saving.file.pack.name.clone();
        self.conflict = Some(Conflict::Pack(saving));
        self.asked.push(DocumentDialog::Conflict(ConflictDialog { id: dialog_id("theme.conflict"), name, pack: true, open: true }));
    }

    /// Writes the pack of `saving` to the library: over its file, against the stamp it was read with, or as a new
    /// file (the store gives a free id when the pack's is taken).
    fn save_pack(&mut self, suite: &mut SuiteClient, source: Option<PackSource>, saving: PackSaving, out: &mut DocumentsOutput) {
        let text = match icon_pack::write(&saving.file) {
            Ok(text) => Arc::<[u8]>::from(text.into_bytes()),
            Err(error) => {
                out.notes.push(format!("The icon pack cannot be written: {error}"));
                return;
            }
        };
        match source {
            Some(PackSource::Library { stamp }) => {
                if self.pack_saving.is_none() && suite.save_icon_pack(saving.file.pack.id.clone(), text, stamp) {
                    self.pack_saving = Some(saving);
                }
            }
            Some(PackSource::New) => {
                let request = suite.watch().request(Op::ImportPack { bytes: text, as_copy: true });
                self.pack_imports.insert(request, saving);
            }
            _ => {}
        }
    }

    /// Overwrite, the answer to a pack's conflict: the pack written against the stamp its file has now.
    fn overwrite_pack(&mut self, saving: PackSaving, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
        let id = &saving.file.pack.id;
        match cx.suite.snapshot().packs.iter().find(|entry| entry.id == *id).map(|entry| entry.stamp) {
            Some(stamp) => self.save_pack(cx.suite, Some(PackSource::library(stamp)), saving, out),
            None => out.notes.push(format!("The icon pack {} is no longer in the library", id.as_str())),
        }
    }

    /// Takes the answers of pack saves and imports, and goes on with what follows each written pack.
    fn take_pack_answers(&mut self, cx: &mut DocumentCx<'_>, out: &mut DocumentsOutput) {
        if let Some((id, result)) = cx.suite.take_saved_pack()
            && let Some(saving) = self.pack_saving.take()
        {
            if saving.file.pack.id != id {
                self.pack_saving = Some(saving);
            } else {
                match result {
                    Ok(stamp) => self.pack_landed(saving, PackSource::library(stamp), cx, out),
                    Err(StoreError::Changed(_)) => self.ask_pack_conflict(saving),
                    Err(error) => out.notes.push(format!("The icon pack was not saved: {error}")),
                }
            }
        }
        let snapshot = Arc::clone(cx.suite.snapshot());
        let requests: Vec<u64> = self.pack_imports.keys().copied().collect();
        for request in requests {
            let Some(result) = snapshot.result(request) else { continue };
            let Some(saving) = self.pack_imports.remove(&request) else { continue };
            match result {
                Ok(OpOutput::ImportedPack(id)) => self.pack_listing.push((saving, id.clone())),
                Ok(_) => {}
                Err(error) => out.notes.push(format!("The icon pack was not added to the library: {error}")),
            }
        }
        let listing = std::mem::take(&mut self.pack_listing);
        for (mut saving, id) in listing {
            match snapshot.packs.iter().find(|entry| entry.id == id).map(|entry| entry.stamp) {
                Some(stamp) => {
                    saving.file.pack.id = id;
                    self.pack_landed(saving, PackSource::library(stamp), cx, out);
                }
                None => self.pack_listing.push((saving, id)),
            }
        }
    }

    /// A pack is in the library as `saving.file`, from `source`: the session takes it as the pack's saved version, and
    /// what was waiting on it goes on.
    fn pack_landed(&mut self, saving: PackSaving, source: PackSource, cx: &mut DocumentCx<'_>, out: &mut DocumentsOutput) {
        let PackSaving { key, file, then } = saving;
        let requested = cx.sessions.get(&key).and_then(|session| session.pack().as_ref().map(|pack| pack.id.clone()));
        let id = file.pack.id.clone();
        if let Some(session) = cx.sessions.get_mut(&key) {
            session.saved_pack(file, source);
        }
        match then {
            AfterPack::Save(key) => match cx.sessions.get(&key) {
                Some(session) if session.is_theme_dirty() => self.save(&key, reborrow(cx), out),
                Some(session) if !session.is_dirty() => out.discarded.push(key),
                _ => {}
            },
            AfterPack::Import(mut made) => {
                // A new pack the store gave a free id: the new theme names that one.
                if requested.is_some_and(|requested| requested != id) && made.file.theme.icon_pack.as_ref() != Some(&id) {
                    made.file.theme.icon_pack = Some(id);
                    match format::write(&made.file) {
                        Ok(text) => made.text = text,
                        Err(error) => {
                            out.notes.push(format!("The theme cannot be written: {error}"));
                            return;
                        }
                    }
                }
                self.import(cx.suite, made.text, Then::Show(made.from));
            }
        }
    }

    fn import(&mut self, suite: &SuiteClient, text: String, then: Then) {
        let request = suite.watch().request(Op::Import { bytes: Arc::from(text.into_bytes()), as_copy: true });
        self.imports.insert(request, then);
    }

    /// Save of the document `key`: a library theme through the store with its stamp, a theme file after checking its
    /// stamp.
    fn save(&mut self, key: &SessionKey, cx: DocumentCx<'_>, out: &mut DocumentsOutput) {
        let Some(session) = cx.sessions.get(key).filter(|session| !session.is_read_only()) else { return };
        let (file, text) = match session.to_save() {
            Ok(saved) => saved,
            Err(error) => {
                out.notes.push(format!("The theme cannot be written: {error}"));
                return;
            }
        };
        match (session.source().clone(), key) {
            (ThemeSource::Library { stamp }, SessionKey::Theme(id)) => {
                if self.is_saving_pack() {
                    return;
                }
                if let Some(pack) = session.pack_to_save() {
                    match pack {
                        Ok((pack, _)) => {
                            let source = session.pack_source().cloned();
                            self.save_pack(cx.suite, source, PackSaving { key: key.clone(), file: pack, then: AfterPack::Save(key.clone()) }, out);
                        }
                        Err(error) => out.notes.push(format!("The icon pack cannot be written: {error}")),
                    }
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
            self.import(cx.suite, made.text, Then::Show(made.from));
            return;
        }
        let Made { file, from, .. } = made;
        self.write_embedding(file, Landing::New { path: path.to_path_buf(), from }, cx, out);
    }
}

/// Writes the theme `file` where `landing` says, with the sets it now carries.
fn land(file: ThemeFile, landing: Landing, cx: DocumentCx<'_>, out: &mut DocumentsOutput, picks: &mut Vec<(PickId, PickFor)>) {
    let text = match format::write(&file) {
        Ok(text) => text,
        Err(error) => {
            out.notes.push(format!("The theme cannot be written: {error}"));
            return;
        }
    };
    match landing {
        Landing::Save { path, .. } => write_file(cx.files, cx.sessions, &path, file, &text, WriteIntent::Save, out),
        Landing::Browser { request } => picks.push((cx.files.save(request, text.into_bytes()), PickFor::Browser)),
        Landing::New { path, from } => {
            if let Err(error) = cx.files.write(&path, text.as_bytes(), WriteIntent::SaveAs) {
                out.notes.push(format!("The theme was not saved: {error}"));
                return;
            }
            let Some(stamp) = FileStamp::of_file(&path) else {
                out.notes.push(format!("{} was written but cannot be read back", path.display()));
                return;
            };
            let session = cx.sessions.replace(ThemeSession::file(file, path.as_path(), stamp));
            out.show = Some(ShownDocument { key: session.key(), root: RootTheme::Library(Arc::clone(&*session.saved())) });
            if let Some(from) = from {
                drop_draft(cx.sessions, &from, out);
            }
        }
    }
}

/// The note for a set the theme names that the library does not hold.
fn missing_note(file: &ThemeFile, kind: &str, id: &str) -> String {
    format!("{} names the {kind} {id}, which is not in the library; the file is saved without it", file.theme.name)
}

/// A shorter-lived copy of `cx`, for a step inside a step.
fn reborrow<'b>(cx: &'b mut DocumentCx<'_>) -> DocumentCx<'b> {
    DocumentCx { suite: cx.suite, files: cx.files, library: cx.library, list: cx.list, sessions: cx.sessions, shown: cx.shown }
}

/// A new theme `file` as text, from the session `from`.
fn made(file: ThemeFile, from: Option<SessionKey>) -> Result<Made, format::FormatErrors> {
    let text = format::write(&file)?;
    Ok(Made { file, text, from })
}

/// The theme New makes: the seeds of the theme the suite falls back to, both variants, no pins, version 1.
fn new_theme(id: ThemeId, name: &str) -> Result<ThemeFile, format::FormatErrors> {
    let fallback = ThemeId::suite_default();
    let seeds = builtins().iter().find(|theme| theme.id == fallback).unwrap_or(&builtins()[0]).seeds;
    let theme = ThemeDef {
        id,
        name: name.to_owned(),
        version: 1,
        seeds,
        mode_seeds: ModeSeeds::default(),
        shape: None,
        variants: Variants::Both,
        pins: ModePins::default(),
        high_contrast: ModePins::default(),
        contrast_intent: Default::default(),
        icon_pack: None,
        app_icons: None,
        apps: BTreeMap::new(),
    };
    format::to_file(&theme)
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
