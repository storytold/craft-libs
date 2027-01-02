//! `RelinkDialog`: the Link Media dialog for a document's missing links.

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;

use craft_behavior::{ColumnKey, ColumnWidth, DisplayOrder, IconId, ItemSource, Selection};
use craft_docpath::links::{
    Candidate, CandidateProblem, Link, LinkFiles, LinkSearch, MatchCriteria, SearchEnd, SearchHit, SearchUpdate, check_candidate, derive_remap, rank,
};
use craft_host::queue::{JobQueue, Priority, QueueOptions};
use craft_host::{Host, Jobs, PickId, PickRequest, Wake};
use craft_i18n::Format;
use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{
    Bind, BodyCx, CollectionEvent, ColumnEvent, ColumnSort, ColumnSpec, LeastWidth, Politeness, Props as _, SelectMode, Show as _,
    ShowCollection as _, ShowContainer as _, Sizing, announce, clicked,
};
use craft_ui::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft_ui::display::{Divider, Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{CellStatus, List, ListRow};
use craft_ui::patterns::form_dialogs::{PreviewPane, PreviewState, PreviewView};
use craft_ui::primitives::IconSpec;
use craft_ui::primitives::textures::{TextureState, TextureWords, ThumbRequest, ThumbnailOptions, Thumbnails};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::table::{Table, sort_rows};
use craft_ui::text::TextField;
use egui::load::SizedTexture;
use egui::{Context, Ui};

use crate::links::SearchRun;
use crate::thumbs::{FileThumbKey, FileThumbSource};

/// The id the dialog's widgets hang under, and its `DialogId` ([`dialog_id`] of it).
const KEY: &str = "relink";

/// The folder memory of the dialog's picks.
const PICK_PURPOSE: &str = "relink";

/// The longest side the preview asks its picture at, in points.
const PREVIEW_SIDE: f32 = 256.0;

const OWNER: ColumnKey = ColumnKey::new("owner");
const FILE_NAME: ColumnKey = ColumnKey::new("fileName");
const FILE_PATH: ColumnKey = ColumnKey::new("filePath");
const STATUS: ColumnKey = ColumnKey::new("status");

/// One missing link as the dialog's table shows it: Clip Name, File Name, File Path, Status.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RelinkRow<K> {
    /// The link.
    pub link: Link<K>,
    /// The first column: the app's name for what uses the file (a clip, a graphic).
    pub owner: String,
    /// The Status column ("Media missing"), translated.
    pub status: String,
    /// The status's tone: the cell shows it as a status (the tone's icon and ink) instead of plain text. `None` (the
    /// default) is plain text.
    pub tone: Option<Tone>,
}

impl<K> RelinkRow<K> {
    /// A row of `link` with the app's name for its user and the translated status.
    pub fn new(link: Link<K>, owner: impl Into<String>, status: impl Into<String>) -> Self {
        Self { link, owner: owner.into(), status: status.into(), tone: None }
    }

    /// Shows the status in `tone`, with the tone's icon.
    #[must_use]
    pub fn status_tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
    }
}

/// Who runs the dialog's actions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum RelinkFlow {
    /// The dialog searches, checks and links on its jobs and returns every link at Done (the default).
    #[default]
    Dialog,
    /// The host runs each action when the user asks for it, for an app whose search, relink and offline state are
    /// commands of its engine. The dialog files a [`RelinkRequest`] the host takes with
    /// [`RelinkDialog::take_request`], and the host gives back the rows still missing, the candidates and a message
    /// ([`RelinkDialog::set_rows`], [`RelinkDialog::set_candidates`], [`RelinkDialog::set_message`]). Each action is
    /// applied when asked, so there is no Done and Cancel closes the dialog; the library's match checks, which only
    /// the dialog's own search reads, are not shown, and the app's checks ([`RelinkOptions::app_criteria`]) are.
    Host,
}

/// How the search controls stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum RelinkSearchLine {
    /// "Search in:", the field and Browse… on one line; Exact name matches only and Search on the next (the default).
    #[default]
    Split,
    /// All of them on one line, the field taking the width the others leave.
    Single,
}

/// An action the user asked for in [`RelinkFlow::Host`], for the host to run. `key` is the selected row's link.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RelinkRequest<K> {
    /// Search `folder` for the file of `key`.
    #[non_exhaustive]
    Search {
        /// The link.
        key: K,
        /// The folder, as typed.
        folder: String,
        /// Exact name matches only.
        exact_names: bool,
    },
    /// Pick the file of `key`.
    #[non_exhaustive]
    Locate {
        /// The link.
        key: K,
    },
    /// Relink `key` to the candidate at `path`.
    #[non_exhaustive]
    Link {
        /// The link.
        key: K,
        /// The selected candidate's file.
        path: PathBuf,
    },
    /// Leave `key` offline.
    #[non_exhaustive]
    Offline {
        /// The link.
        key: K,
    },
    /// Leave every missing link offline.
    OfflineAll,
}

/// An app's own match property (a duration, a frame size and rate): a check row under the
/// library's name, extension and same-file checks.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RelinkCriterion {
    /// The id the app's checker reads.
    pub id: &'static str,
    /// The check's text, translated.
    pub label: String,
    /// Whether it is on.
    pub on: bool,
}

impl RelinkCriterion {
    /// The check `id` shown as `label`, `on` at the start.
    pub fn new(id: &'static str, label: impl Into<String>, on: bool) -> Self {
        Self { id, label: label.into(), on }
    }
}

/// The app's extra checks of a candidate, after `craft_docpath::links::check_candidate`: it reads
/// the file (in a job) and adds `CandidateProblem::Other` entries and score. `Send + Sync`, run
/// in the search's and Locate's jobs.
pub trait CandidateChecker<K>: Send + Sync {
    /// Checks `candidate` (already through `check_candidate`) as the new file of `link` with the
    /// app's `criteria` on; returns it with its problems, `ok` and `score` updated.
    fn check(&self, link: &Link<K>, candidate: Candidate, criteria: &[RelinkCriterion]) -> Candidate;
}

/// The dialog's start values.
#[derive(Clone)]
#[non_exhaustive]
pub struct RelinkOptions {
    /// The library's match checks (default all on).
    pub criteria: MatchCriteria,
    /// The app's checks, in order.
    pub app_criteria: Vec<RelinkCriterion>,
    /// "Relink others automatically" (default on).
    pub relink_others: bool,
    /// "Exact name matches only" (default off).
    pub exact_names: bool,
    /// The search folder to start with (the document's folder, the last one used).
    pub folder: Option<PathBuf>,
    /// The document's path, for `resolve_absolute`.
    pub document: Option<PathBuf>,
    /// Jobs for the search and checks; `None` uses the host's jobs (stories pass a `ManualJobs`).
    ///
    /// Without jobs and without a host the dialog can't run a search: Search stays disabled.
    pub jobs: Option<Arc<dyn Jobs>>,
    /// The table's column order, widths and sort to start with, as the host saved them from an earlier dialog.
    pub layout: RelinkLayout,
    /// Who runs the actions (default the dialog).
    pub flow: RelinkFlow,
    /// The app's options, as checks before Relink others on its line (Align Timecode); default none.
    pub app_options: Vec<RelinkCriterion>,
    /// What a tick box does, shown when the pointer rests on it, by its id (`fileName`, `relinkOthers`, `exactName`,
    /// an app check's or option's).
    pub hints: Vec<(&'static str, String)>,
    /// How the search controls stand (default split over two lines).
    pub search_line: RelinkSearchLine,
    /// The rows the missing table and the candidate list show before they scroll; `None` (the default) for all.
    pub rows_shown: Option<u16>,
    /// The preview's width and height in points; `None` (the default) for the preview's own size.
    pub preview_size: Option<(u16, u16)>,
}

impl RelinkOptions {
    /// Lets the host run the actions ([`RelinkFlow`]).
    #[must_use]
    pub fn flow(mut self, flow: RelinkFlow) -> Self {
        self.flow = flow;
        self
    }

    /// Adds an app check after the library's.
    #[must_use]
    pub fn app_criterion(mut self, criterion: RelinkCriterion) -> Self {
        self.app_criteria.push(criterion);
        self
    }

    /// Explains the tick box `id` on hover.
    #[must_use]
    pub fn hint(mut self, id: &'static str, text: impl Into<String>) -> Self {
        self.hints.push((id, text.into()));
        self
    }

    /// Adds an app option before Relink others.
    #[must_use]
    pub fn app_option(mut self, option: RelinkCriterion) -> Self {
        self.app_options.push(option);
        self
    }

    /// Whether Exact name matches only starts on.
    #[must_use]
    pub fn exact_names(mut self, on: bool) -> Self {
        self.exact_names = on;
        self
    }

    /// Stands the search controls as `line` says.
    #[must_use]
    pub fn search_line(mut self, line: RelinkSearchLine) -> Self {
        self.search_line = line;
        self
    }

    /// Shows `rows` rows of the missing table and of the candidate list before they scroll.
    #[must_use]
    pub fn rows_shown(mut self, rows: u16) -> Self {
        self.rows_shown = Some(rows);
        self
    }

    /// Shows the preview `width` by `height` points, the picture fitted in it (production FilmCraft's 192 by 108).
    #[must_use]
    pub fn preview_size(mut self, width: u16, height: u16) -> Self {
        self.preview_size = Some((width, height));
        self
    }

    /// Starts the search in `folder`.
    #[must_use]
    pub fn folder(mut self, folder: impl Into<PathBuf>) -> Self {
        self.folder = Some(folder.into());
        self
    }

    /// Whether Relink others automatically starts on.
    #[must_use]
    pub fn relink_others(mut self, on: bool) -> Self {
        self.relink_others = on;
        self
    }

    /// Runs the search and checks on `jobs`.
    #[must_use]
    pub fn jobs(mut self, jobs: Arc<dyn Jobs>) -> Self {
        self.jobs = Some(jobs);
        self
    }

    /// Starts the table with the column order, widths and sort of `layout`.
    #[must_use]
    pub fn layout(mut self, layout: RelinkLayout) -> Self {
        self.layout = layout;
        self
    }
}

/// The dialog table's columns as the user left them: their order, the widths they were dragged to and the sort. A
/// `craft_host::Section`: the host reads it with [`RelinkDialog::layout`] after any outcome (Done, Cancel, Escape),
/// saves it, and gives it to the next dialog through [`RelinkOptions::layout`].
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
#[serde(default)]
pub struct RelinkLayout {
    /// The column keys in display order; empty for the default order.
    pub order: Vec<ColumnKey>,
    /// The widths the user dragged columns to.
    pub widths: Vec<(ColumnKey, f32)>,
    /// The sort; `None` keeps the rows in the document's order.
    pub sort: Option<ColumnSort>,
}

impl craft_host::Section for RelinkLayout {
    const KEY: &'static str = "relink_dialog";
}

impl RelinkLayout {
    /// `columns` in this layout's order, a dragged column at its width.
    fn apply(&self, mut columns: Vec<ColumnSpec>) -> Vec<ColumnSpec> {
        columns.sort_by_key(|spec| self.order.iter().position(|key| *key == spec.key).unwrap_or(usize::MAX));
        for spec in &mut columns {
            if let Some((_, width)) = self.widths.iter().find(|(key, _)| *key == spec.key) {
                spec.width = ColumnWidth::Fixed(*width);
            }
        }
        columns
    }

    /// Takes in a change the table's header reported; `shown` are the column keys in the order shown this pass.
    fn note(&mut self, change: ColumnEvent, shown: &[ColumnKey]) {
        match change {
            ColumnEvent::Sort { key, descending, .. } => self.sort = Some(ColumnSort::new(key, descending)),
            ColumnEvent::Resized { key, width, .. } => match self.widths.iter_mut().find(|(held, _)| *held == key) {
                Some((_, held)) => *held = width,
                None => self.widths.push((key, width)),
            },
            ColumnEvent::Moved { key, to, .. } => {
                let mut order: Vec<ColumnKey> = shown.iter().filter(|held| **held != key).cloned().collect();
                order.insert(to.min(order.len()), key);
                self.order = order;
            }
            _ => {}
        }
    }
}

impl Default for RelinkOptions {
    fn default() -> Self {
        Self {
            criteria: MatchCriteria::default(),
            app_criteria: Vec::new(),
            relink_others: true,
            exact_names: false,
            folder: None,
            document: None,
            jobs: None,
            layout: RelinkLayout::default(),
            flow: RelinkFlow::Dialog,
            app_options: Vec::new(),
            hints: Vec::new(),
            search_line: RelinkSearchLine::Split,
            rows_shown: None,
            preview_size: None,
        }
    }
}

/// What Done returns: every link the dialog made and every row left offline, applied by the
/// host as one undo step.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RelinkOutcome<K> {
    /// The links relinked, each with its checked candidate (path and identity to store).
    pub linked: Vec<(K, Candidate)>,
    /// The links the user left offline.
    pub offline: Vec<K>,
}

craft_ui::words! {
    /// The dialog's words, English by default.
    #[non_exhaustive]
    pub struct RelinkWords {
        title: "relinkDialog.title" = "Link Media";
        message: "relinkDialog.message" = "Find the missing files, or leave them offline.";
        owner: "relinkDialog.owner" = "Clip Name";
        file_name: "relinkDialog.fileName" = "File Name";
        file_path: "relinkDialog.filePath" = "File Path";
        status: "relinkDialog.status" = "Status";
        match_heading: "relinkDialog.match" = "Match file properties";
        match_name: "relinkDialog.matchName" = "File Name";
        match_extension: "relinkDialog.matchExtension" = "File Extension";
        match_same_file: "relinkDialog.matchSameFile" = "Same File";
        relink_others: "relinkDialog.others" = "Relink others automatically";
        search_in: "relinkDialog.searchIn" = "Search in:";
        browse: "relinkDialog.browse" = "Browse…";
        exact_names: "relinkDialog.exactNames" = "Exact name matches only";
        search: "relinkDialog.search" = "Search";
        cancel_search: "relinkDialog.cancelSearch" = "Stop";
        search_started: "relinkDialog.searchStarted" = "Searching…";
        search_done: "relinkDialog.searchDone" = "Search finished";
        /// `{n}` the files indexed so far.
        searching: count "relinkDialog.searching" = "Searching… {n} file" | "Searching… {n} files";
        same_file: "relinkDialog.sameFile" = "same file";
        matches: "relinkDialog.matches" = "matches";
        different_file: "relinkDialog.differentFile" = "different file";
        not_found: "relinkDialog.notFound" = "No candidates found";
        name_differs: template "relinkDialog.nameDiffers" = "File name differs ({found} vs {wanted})";
        extension_differs: template "relinkDialog.extensionDiffers" = "Extension differs (.{found} vs .{wanted})";
        size_differs: template "relinkDialog.sizeDiffers" = "Not the same file: {found} bytes, the original had {wanted}";
        fingerprint_differs: "relinkDialog.fingerprintDiffers" = "Not the same file: the contents differ";
        unreadable: template "relinkDialog.unreadable" = "Can't read the file: {reason}";
        candidates: "relinkDialog.candidates" = "Candidates";
        no_candidates: "relinkDialog.noCandidates" = "No candidates yet. Search a folder or locate the file.";
        folder_hint: "relinkDialog.folderHint" = "Folder";
        preview: "relinkDialog.preview" = "Preview";
        no_preview: "relinkDialog.noPreview" = "No preview";
        locate: "relinkDialog.locate" = "Locate…";
        link: "relinkDialog.link" = "Link";
        link_anyway: "relinkDialog.linkAnyway" = "Link Anyway";
        offline: "relinkDialog.offline" = "Leave Offline";
        offline_all: "relinkDialog.offlineAll" = "Leave All Offline";
        done: "relinkDialog.done" = "Done";
    }
}

/// The Link Media dialog for a document's missing links; a `StackDialog` returning
/// [`RelinkOutcome`] (Done) or `Cancel` (Cancel, Esc).
///
/// - **Layout.** A `Dialog`: the message; the missing `Table` (owner, file name, path, status);
///   the match checks (library, then the app's [`RelinkCriterion`]s) and Relink others; "Search
///   in:" a `TextField` with Browse… (a folder pick through the host's files), Exact name matches
///   only, Search; the candidate `List` (before a search, a note that there are none yet) across
///   the row up to a preview of the selected candidate at its end (a content-sized `PreviewPane`
///   over a `Thumbnails` cache of the `FileThumbSource` the host gives with `.preview(..)`); the
///   buttons Leave All Offline, Leave Offline, Locate…, Done, Cancel and Link. A table dialog's
///   least width ([`LeastWidth::TableDialog`]).
/// - **Variants.** [`RelinkOptions`] names what an app changes: who runs the actions
///   ([`RelinkFlow`]), its own checks and options, the search line ([`RelinkSearchLine`]) and
///   the rows shown; [`RelinkRow::status_tone`] tones a status; `automation_key` keys the
///   controls; `words` replaces the catalog's words.
/// - **Flow.** The table selects the first row; picking a row clears the candidates. Search
///   starts a [`SearchRun`] over the `LinkFiles`, on `RelinkOptions::jobs` or the host's (with
///   neither, Search is disabled); the progress line shows the count and a polite announcement
///   tells the start and the end only; Stop cancels; hits for the selected row fill the list as
///   they arrive, already through the app's checker; ranked (`rank`), a passing same file first.
///   Each candidate shows its mark (check or cross, in words) with its problems as the tooltip.
///   Locate… picks one file and adds it, checked in a job, as the selected candidate. Link (the
///   default button, which keeps the dialog open) links the selected candidate and moves to the
///   next missing row; when the candidate fails a check the button reads Link Anyway. With Relink
///   others, a link derives a `Remap` (`derive_remap`) and every other missing row it fits is
///   checked in a job and linked; rows that fail stay missing. Leave Offline and Leave All
///   Offline mark rows. Done returns the outcome; Cancel and Esc return nothing; Esc while a pick
///   is open closes the pick only. A network or device link is refused before any read.
/// - **Never blocks.** The search and every check are jobs; results arrive through `Wake`.
#[derive(craft_ui::contract::Pattern)]
#[pattern(probe(RelinkDialog<u32>))]
pub struct RelinkDialog<K> {
    id: DialogId,
    /// The dialog's open state; Esc with a pick open writes it false and the dialog sets it back.
    open: bool,
    /// The automation key the dialog and its controls hang under; `None` leaves them unkeyed.
    key: Option<String>,
    /// The host's words, over the catalog's.
    words: Option<Arc<RelinkWords>>,
    model: Model<K>,
}

/// The row a missing link is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    Missing,
    Linked,
    Offline,
}

/// What a check job was asked for, so its answer finds its place.
#[derive(Clone, Copy, Debug)]
enum Purpose {
    /// A file the user located for `row`.
    Locate { row: usize, generation: u64 },
    /// The file a remap offers for `row` when another row was linked.
    Other { row: usize },
}

struct Checked {
    purpose: Purpose,
    candidate: Candidate,
}

/// A folder or file pick the user has open.
#[derive(Clone, Copy, Debug)]
enum Pick {
    Folder(PickId),
    Locate { id: PickId, row: usize },
}

impl Pick {
    fn id(self) -> PickId {
        match self {
            Pick::Folder(id) | Pick::Locate { id, .. } => id,
        }
    }
}

/// What a footer button asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    OfflineAll,
    Offline,
    Locate,
    Link,
    Done,
    Cancel,
}

/// The queues and wake the dialog starts jobs with; made on the first pass, when the host or the
/// options give jobs.
struct Runtime {
    jobs: Arc<dyn Jobs>,
    wake: Wake,
    /// Checks of located files and of the files a remap offers; a search checks its own hits.
    checks: JobQueue<u64, Checked>,
}

/// The progress line's last announcement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Announced {
    Nothing,
    Started,
    Ended,
}

struct Model<K> {
    rows: Vec<RelinkRow<K>>,
    fates: Vec<Fate>,
    files: Arc<dyn LinkFiles>,
    options: RelinkOptions,
    checker: Option<Arc<dyn CandidateChecker<K>>>,
    preview: Option<FileThumbSource>,
    runtime: Option<Runtime>,
    /// The host of the last pass, for the picks a cancel forgets.
    host: Option<Arc<Host>>,
    layout: RelinkLayout,
    row_sel: Selection<usize>,
    cand_sel: Selection<PathBuf>,
    /// The candidate selection was made by the dialog (the best one so far), not by the user.
    auto_selected: bool,
    folder: String,
    search: Option<SearchRun<K>>,
    /// Files indexed by the running search.
    progress: usize,
    /// The last search ran to its end.
    searched: bool,
    /// A search filed for the host that it has not answered yet ([`RelinkFlow::Host`]).
    asked: bool,
    announced: Announced,
    candidates: Vec<Candidate>,
    /// Bumped whenever the candidate list is emptied, so answers for an older list are dropped.
    generation: u64,
    ticket: u64,
    pick: Option<Pick>,
    linked: Vec<(K, Candidate)>,
    offline: Vec<K>,
    /// The action the host has not taken yet ([`RelinkFlow::Host`]).
    request: Option<RelinkRequest<K>>,
    /// The host's message under the candidates ([`RelinkFlow::Host`]): why the last action failed.
    message: String,
    /// The automation key, copied from the dialog for the body's controls.
    key: Option<String>,
}

impl<K: Clone + PartialEq + Send + Sync + 'static> RelinkDialog<K> {
    /// The dialog over the missing `rows`, reading files through `files`.
    pub fn new(rows: Vec<RelinkRow<K>>, files: Arc<dyn LinkFiles>, options: RelinkOptions) -> Self {
        let folder = options.folder.as_ref().map(|f| f.display().to_string()).unwrap_or_default();
        let row_sel = if rows.is_empty() { Selection::default() } else { Selection::single(0) };
        let layout = options.layout.clone();
        let model = Model {
            fates: vec![Fate::Missing; rows.len()],
            rows,
            files,
            options,
            checker: None,
            preview: None,
            runtime: None,
            host: None,
            layout,
            row_sel,
            cand_sel: Selection::default(),
            auto_selected: true,
            folder,
            search: None,
            progress: 0,
            searched: false,
            asked: false,
            announced: Announced::Nothing,
            candidates: Vec::new(),
            generation: 0,
            ticket: 0,
            pick: None,
            linked: Vec::new(),
            offline: Vec::new(),
            request: None,
            message: String::new(),
            key: None,
        };
        Self { id: dialog_id(KEY), open: true, key: None, words: None, model }
    }

    /// Keys the dialog `key` (its `DialogId` is [`dialog_id`] of it and its `StackDialog::key`) and its controls under
    /// it: `<key>.row.<n>`, `<key>.match.<id>` (the library's `fileName`, `extension`, `sameFile` and the app's
    /// criteria), `<key>.<option id>`, `<key>.relinkOthers`, `<key>.folder`, `<key>.browse`, `<key>.exactName`,
    /// `<key>.search`, `<key>.candidate.<n>`, `<key>.preview` and the buttons `<key>.offlineAll`, `<key>.offline`,
    /// `<key>.locate`, `<key>.done`, `<key>.cancel`, `<key>.link`.
    #[must_use]
    pub fn automation_key(mut self, key: impl Into<String>) -> Self {
        let key = key.into();
        self.id = dialog_id(key.as_str());
        self.model.key = Some(key.clone());
        self.key = Some(key);
        self
    }

    /// Shows `words` instead of the catalog's.
    #[must_use]
    pub fn words(mut self, words: RelinkWords) -> Self {
        self.set_words(words);
        self
    }

    /// Shows `words` from the next pass on: a host whose message counts the rows left gives it again as they change.
    pub fn set_words(&mut self, words: RelinkWords) {
        self.words = Some(Arc::new(words));
    }

    /// The action the user asked for in [`RelinkFlow::Host`], once.
    pub fn take_request(&mut self) -> Option<RelinkRequest<K>> {
        self.model.request.take()
    }

    /// Replaces the rows with the links still missing ([`RelinkFlow::Host`]). The selection stays on its link while
    /// that is listed, else moves to the first row and the candidates are cleared.
    pub fn set_rows(&mut self, rows: Vec<RelinkRow<K>>) {
        let m = &mut self.model;
        if m.rows == rows {
            return;
        }
        let selected = m.selected_row().map(|row| m.rows[row].link.key.clone());
        let at = selected.as_ref().and_then(|key| rows.iter().position(|row| row.link.key == *key));
        m.fates = vec![Fate::Missing; rows.len()];
        m.rows = rows;
        if at.is_none() {
            m.clear_candidates();
        }
        m.row_sel = at.or_else(|| (!m.rows.is_empty()).then_some(0)).map_or_else(Selection::default, Selection::single);
    }

    /// Shows `candidates` for the selected row, in the host's order, `selected` of them selected ([`RelinkFlow::Host`]).
    pub fn set_candidates(&mut self, candidates: Vec<Candidate>, selected: Option<usize>) {
        let m = &mut self.model;
        m.generation += 1;
        m.cand_sel = selected.and_then(|at| candidates.get(at)).map_or_else(Selection::default, |c| Selection::single(c.path.clone()));
        m.auto_selected = false;
        m.candidates = candidates;
        m.answered();
    }

    /// Shows `message` under the candidates, in the bad tone; an empty one shows nothing ([`RelinkFlow::Host`]).
    pub fn set_message(&mut self, message: impl Into<String>) {
        self.model.message = message.into();
        if !self.model.message.is_empty() {
            self.model.answered();
        }
    }

    /// The message under the candidates.
    pub fn message(&self) -> &str {
        &self.model.message
    }

    /// The rows, in the dialog's order (not the table's sort).
    pub fn rows(&self) -> &[RelinkRow<K>] {
        &self.model.rows
    }

    /// The selected row, while it is still missing.
    pub fn selected_row(&self) -> Option<usize> {
        self.model.selected_row()
    }

    /// Selects row `at`, as a click on it does; `false` when there is no such missing row.
    pub fn select_row(&mut self, at: usize) -> bool {
        let m = &mut self.model;
        if m.fates.get(at) != Some(&Fate::Missing) {
            return false;
        }
        if m.row_sel.lead != Some(at) {
            m.row_sel = Selection::single(at);
            m.clear_candidates();
        }
        true
    }

    /// The candidates, in the order shown.
    pub fn candidates(&self) -> &[Candidate] {
        &self.model.candidates
    }

    /// The selected candidate's place in [`candidates`](Self::candidates).
    pub fn selected_candidate(&self) -> Option<usize> {
        let path = self.model.cand_sel.lead.as_ref()?;
        self.model.candidates.iter().position(|c| &c.path == path)
    }

    /// Selects candidate `at` (none for `None`), as a click on it does; `false` when there is no such candidate.
    pub fn select_candidate(&mut self, at: Option<usize>) -> bool {
        let m = &mut self.model;
        match at {
            Some(at) => match m.candidates.get(at) {
                Some(c) => m.cand_sel = Selection::single(c.path.clone()),
                None => return false,
            },
            None => m.cand_sel = Selection::default(),
        }
        m.auto_selected = false;
        true
    }

    /// The search folder as typed.
    pub fn folder(&self) -> &str {
        &self.model.folder
    }

    /// Types `folder` into the search field.
    pub fn set_folder(&mut self, folder: impl Into<String>) {
        self.model.folder = folder.into();
    }

    /// The options as the user left them: the checks, Relink others and Exact name matches only.
    pub fn options(&self) -> &RelinkOptions {
        &self.model.options
    }

    /// Turns the check `id` on or off, as a click on it does: the library's `fileName`, `extension` and `sameFile`
    /// (shown in [`RelinkFlow::Dialog`] only), an app criterion's or option's id, `relinkOthers` or `exactName`.
    /// `false` when the dialog shows no such check.
    pub fn set_check(&mut self, id: &str, on: bool) -> bool {
        let options = &mut self.model.options;
        let library = options.flow == RelinkFlow::Dialog;
        let flag = match id {
            "fileName" if library => &mut options.criteria.file_name,
            "extension" if library => &mut options.criteria.extension,
            "sameFile" if library => &mut options.criteria.same_file,
            "relinkOthers" => &mut options.relink_others,
            "exactName" => &mut options.exact_names,
            _ => match options.app_criteria.iter_mut().chain(options.app_options.iter_mut()).find(|c| c.id == id) {
                Some(check) => &mut check.on,
                None => return false,
            },
        };
        *flag = on;
        true
    }

    /// The app's extra checks.
    #[must_use]
    pub fn checker(mut self, checker: Arc<dyn CandidateChecker<K>>) -> Self {
        self.model.checker = Some(checker);
        self
    }

    /// The table's column order, widths and sort as the user left them, for the host to save after any outcome.
    pub fn layout(&self) -> &RelinkLayout {
        &self.model.layout
    }

    /// The source of the preview's picture of the selected candidate. Without one the preview
    /// stays empty.
    #[must_use]
    pub fn preview(mut self, source: FileThumbSource) -> Self {
        self.model.preview = Some(source);
        self
    }
}

#[cfg(feature = "screen-testing")]
impl<K: Clone + PartialEq + Send + Sync + 'static> RelinkDialog<K> {
    /// Starts the search as the Search button does, for a story that shows a search in progress.
    pub(super) fn begin_search(&mut self) {
        self.model.start_search();
    }
}

impl<K: Clone + PartialEq + Send + Sync + 'static> StackDialog for RelinkDialog<K> {
    type Result = RelinkOutcome<K>;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _stack: &DialogStack) -> Option<DialogResult<RelinkOutcome<K>>> {
        let env = Env::of(ui);
        let words = self.words.clone().unwrap_or_else(|| env.words::<RelinkWords>());
        let common = env.words::<CommonWords>();
        let model = &mut self.model;
        model.host = env.view().host().cloned();
        model.poll(ui.ctx());

        let host_runs = model.options.flow == RelinkFlow::Host;
        let open = model.fates.contains(&Fate::Missing);
        let candidate = model.selected_candidate();
        let link_label = match candidate {
            _ if !open && !host_runs => &words.done,
            Some(c) if !c.ok => &words.link_anyway,
            _ => &words.link,
        };
        let link_enabled = if host_runs { candidate.is_some() } else { !open || candidate.is_some() };
        let offline_all =
            (Action::OfflineAll, FooterButton::new(words.offline_all.clone(), DialogRole::Other).stays_open(true).enabled(open).key("offlineAll"));
        let offline = (Action::Offline, FooterButton::new(words.offline.clone(), DialogRole::Other).stays_open(true).enabled(open).key("offline"));
        let locate = (
            Action::Locate,
            FooterButton::new(words.locate.clone(), DialogRole::Other).stays_open(true).enabled(open && model.pick.is_none()).key("locate"),
        );
        let cancel = (Action::Cancel, FooterButton::new(common.cancel.clone(), DialogRole::Cancel).key("cancel"));
        let link =
            (Action::Link, FooterButton::new(link_label.clone(), DialogRole::Accept).stays_open(open || host_runs).enabled(link_enabled).key("link"));
        // The host's Link keeps its accent in a row at the start edge, as production FilmCraft's did.
        let link = if host_runs { (link.0, link.1.accented(true)) } else { link };
        let actions = if host_runs {
            // Each action applies at once: no Done, and Cancel before Locate… and Link, which act on the selected row.
            vec![offline_all, offline, cancel, locate, link]
        } else {
            let mut actions = vec![offline_all, offline, locate];
            if open {
                actions.push((Action::Done, FooterButton::new(words.done.clone(), DialogRole::Other).key("done")));
            }
            actions.extend([cancel, link]);
            actions
        };
        // A row at the start edge keeps the dialog's own order (`DialogFooterLook::Start`).
        let buttons: Vec<FooterButton> = actions.iter().zip(0u8..).map(|((_, button), place)| button.clone().start_place(place)).collect();

        let dialog = Dialog::new(words.title.clone())
            .collection_body()
            .least_width(LeastWidth::TableDialog)
            .opened(Bind::bound(&mut self.open))
            .buttons(buttons);
        let dialog = match &self.key {
            Some(key) => dialog.automation_key(key.clone()),
            None => dialog,
        };
        let shown = dialog.show(ui, |ui, cx| model.body(ui, cx, &env, &words));
        let output = shown.output;
        if output.closed == Some(CloseReason::Escape) && model.pick.is_some() {
            // Esc while a pick is open closes the pick only.
            model.forget_pick();
            self.open = true;
            return None;
        }
        let picked = output.picked.and_then(|at| actions.get(at)).map(|(action, _)| *action);
        if host_runs {
            let key = model.selected_row().map(|row| model.rows[row].link.key.clone());
            let request = match (picked, key) {
                (Some(Action::OfflineAll), _) => Some(RelinkRequest::OfflineAll),
                (Some(Action::Offline), Some(key)) => Some(RelinkRequest::Offline { key }),
                (Some(Action::Locate), Some(key)) => Some(RelinkRequest::Locate { key }),
                (Some(Action::Link), Some(key)) => model.selected_candidate().map(|c| RelinkRequest::Link { key, path: c.path.clone() }),
                _ => None,
            };
            if request.is_some() {
                model.request = request;
            }
            return output.closed.map(|_| DialogResult::Cancel);
        }
        match picked {
            Some(Action::OfflineAll) => model.leave_all_offline(),
            Some(Action::Offline) => model.leave_selected_offline(),
            Some(Action::Locate) => model.locate(&words),
            Some(Action::Link) if open => model.link_selected(ui.ctx()),
            Some(Action::Link | Action::Done) => return Some(DialogResult::Ok(model.outcome())),
            Some(Action::Cancel) | None => {}
        }
        if output.closed.is_some() {
            model.search = None;
            model.forget_pick();
            return Some(DialogResult::Cancel);
        }
        None
    }

    fn cancelled(&mut self, _ctx: &Context) {
        self.model.search = None;
        self.model.forget_pick();
    }

    fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }
}

/// The rows of the missing table in the order shown, keyed by the row's position in the dialog.
struct MissingRows(Vec<usize>);

impl DisplayOrder<usize> for MissingRows {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        self.0[at]
    }
}

impl ItemSource<usize> for MissingRows {}

/// The candidates as the list's item source: a candidate's path is its key.
struct CandidateRows<'a>(&'a [Candidate]);

impl DisplayOrder<PathBuf> for CandidateRows<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> PathBuf {
        self.0[at].path.clone()
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Owned(self.0[at].path.display().to_string()))
    }
}

impl ItemSource<PathBuf> for CandidateRows<'_> {}

impl<K: Clone + PartialEq + Send + Sync + 'static> Model<K> {
    // --- state ---

    fn unresolved(&self) -> Vec<usize> {
        (0..self.rows.len()).filter(|&i| self.fates[i] == Fate::Missing).collect()
    }

    /// The row shown selected, while it is still missing.
    fn selected_row(&self) -> Option<usize> {
        self.row_sel.lead.filter(|&i| self.fates.get(i) == Some(&Fate::Missing))
    }

    fn selected_candidate(&self) -> Option<&Candidate> {
        let path = self.cand_sel.lead.as_ref()?;
        self.candidates.iter().find(|c| &c.path == path)
    }

    fn outcome(&mut self) -> RelinkOutcome<K> {
        self.search = None;
        RelinkOutcome { linked: std::mem::take(&mut self.linked), offline: std::mem::take(&mut self.offline) }
    }

    /// The host answered the search it was asked for ([`RelinkFlow::Host`]): the search has ended, as the dialog's own
    /// does when its run ends.
    fn answered(&mut self) {
        if std::mem::take(&mut self.asked) {
            self.searched = true;
        }
    }

    /// Empties the candidate list and stops the search: the selected row changed or was resolved.
    fn clear_candidates(&mut self) {
        self.candidates.clear();
        self.cand_sel = Selection::default();
        self.auto_selected = true;
        self.generation += 1;
        self.search = None;
        self.progress = 0;
        self.searched = false;
        self.asked = false;
    }

    /// Selects the next missing row after `row` (wrapping), or none.
    fn advance(&mut self, row: usize) {
        self.clear_candidates();
        let missing = self.unresolved();
        let next = missing.iter().copied().find(|&i| i > row).or_else(|| missing.first().copied());
        self.row_sel = next.map_or_else(Selection::default, Selection::single);
    }

    fn add_candidate(&mut self, candidate: Candidate, chosen: bool) {
        let path = candidate.path.clone();
        self.candidates.retain(|c| c.path != path);
        self.candidates.push(candidate);
        rank(&mut self.candidates);
        if chosen {
            self.cand_sel = Selection::single(path);
            self.auto_selected = false;
        } else if self.cand_sel.items.is_empty() || self.auto_selected {
            self.cand_sel = Selection::single(self.candidates[0].path.clone());
            self.auto_selected = true;
        }
    }

    // --- jobs ---

    /// Makes the queues once jobs are known, then takes in whatever the jobs and picks finished.
    fn poll(&mut self, ctx: &Context) {
        if self.runtime.is_none()
            && let Some(jobs) = self.options.jobs.clone().or_else(|| self.host.as_ref().map(|host| Arc::clone(host.jobs_shared())))
        {
            let wake = {
                let ctx = ctx.clone();
                Wake::new(move || ctx.request_repaint())
            };
            let checks = JobQueue::new(Arc::clone(&jobs), wake.clone(), QueueOptions { lanes: 1, name: "relink-check", ..QueueOptions::default() });
            self.runtime = Some(Runtime { jobs, wake, checks });
        }
        self.poll_pick();
        self.poll_search();
        self.poll_checks();
    }

    fn poll_pick(&mut self) {
        let (Some(pick), Some(host)) = (self.pick, self.host.clone()) else { return };
        let Some(answer) = host.files().take_answer(pick.id()) else { return };
        self.pick = None;
        let Some(path) = answer.first_path() else { return };
        match pick {
            Pick::Folder(_) => self.folder = path.display().to_string(),
            Pick::Locate { row, .. } => {
                let generation = self.generation;
                self.submit_check(Purpose::Locate { row, generation }, row, path);
            }
        }
    }

    fn poll_search(&mut self) {
        let Some(run) = self.search.as_mut() else { return };
        let end = run.end();
        let updates = run.take_updates();
        for update in updates {
            match update {
                SearchUpdate::Progress { files } => self.progress = files,
                SearchUpdate::Hit(hit) => self.on_hit(hit),
            }
        }
        if let Some(end) = end {
            self.search = None;
            self.searched = end != SearchEnd::Cancelled;
        }
    }

    /// A hit arrives checked: the search's checker hook ran in its job.
    fn on_hit(&mut self, hit: SearchHit<K>) {
        if self.selected_row().is_some() {
            self.add_candidate(hit.candidate, false);
        }
    }

    fn poll_checks(&mut self) {
        let Some(runtime) = &self.runtime else { return };
        let mut done = Vec::new();
        while let Some(finished) = runtime.checks.try_recv() {
            done.push(finished.result);
        }
        for Checked { purpose, candidate } in done {
            match purpose {
                Purpose::Locate { row, generation } if generation == self.generation && self.selected_row() == Some(row) => {
                    self.add_candidate(candidate, true);
                }
                Purpose::Other { row } if self.fates[row] == Fate::Missing && candidate.ok => {
                    self.record_link(row, candidate);
                    if self.selected_row().is_none() {
                        self.advance(row);
                    }
                }
                _ => {}
            }
        }
    }

    /// Starts the checks of `path` as the new file of `row` in a job.
    fn submit_check(&mut self, purpose: Purpose, row: usize, path: PathBuf) {
        let Some(runtime) = &self.runtime else { return };
        let link = self.rows[row].link.clone();
        let files = Arc::clone(&self.files);
        let checker = self.checker.clone();
        let criteria = self.options.criteria;
        let app = self.options.app_criteria.clone();
        self.ticket += 1;
        runtime.checks.submit(self.ticket, Priority::VISIBLE, move |_| {
            let candidate = check_candidate(&link, &path, &criteria, &*files);
            let candidate = match &checker {
                Some(checker) => checker.check(&link, candidate, &app),
                None => candidate,
            };
            Checked { purpose, candidate }
        });
    }

    // --- commands ---

    fn start_search(&mut self) {
        if self.options.flow == RelinkFlow::Host {
            if let Some(row) = self.selected_row() {
                let (key, folder) = (self.rows[row].link.key.clone(), self.folder.trim().to_owned());
                self.request = Some(RelinkRequest::Search { key, folder, exact_names: self.options.exact_names });
                self.searched = false;
                self.asked = true;
            }
            return;
        }
        let (Some(row), Some(runtime)) = (self.selected_row(), &self.runtime) else { return };
        let folder = self.folder.trim();
        if folder.is_empty() {
            return;
        }
        let mut search = LinkSearch::new(folder);
        search.exact_names = self.options.exact_names;
        search.criteria = self.options.criteria;
        let checker = self.checker.clone();
        let app = self.options.app_criteria.clone();
        let checker = Arc::new(move |link: &Link<K>, candidate: Candidate| match &checker {
            Some(checker) => checker.check(link, candidate, &app),
            None => candidate,
        });
        let run = SearchRun::start(
            search,
            vec![self.rows[row].link.clone()],
            Arc::clone(&self.files),
            checker,
            Arc::clone(&runtime.jobs),
            runtime.wake.clone(),
        );
        self.clear_candidates();
        self.search = Some(run);
    }

    fn stop_search(&mut self) {
        if let Some(run) = self.search.as_mut() {
            run.cancel();
        }
        self.search = None;
        self.searched = false;
    }

    fn browse(&mut self, words: &RelinkWords) {
        let Some(host) = self.host.clone() else { return };
        self.forget_pick();
        let mut request = PickRequest::folder(PICK_PURPOSE).title(words.browse.as_str());
        if let Some(folder) = self.options.folder.as_ref().filter(|_| self.folder.trim().is_empty()) {
            request = request.directory(folder.clone());
        }
        self.pick = Some(Pick::Folder(host.files().pick(request)));
    }

    fn locate(&mut self, words: &RelinkWords) {
        let (Some(host), Some(row)) = (self.host.clone(), self.selected_row()) else { return };
        self.forget_pick();
        let id = host.files().pick(PickRequest::open(PICK_PURPOSE).title(words.locate.as_str()));
        self.pick = Some(Pick::Locate { id, row });
    }

    fn forget_pick(&mut self) {
        if let (Some(pick), Some(host)) = (self.pick.take(), &self.host) {
            host.files().forget(pick.id());
        }
    }

    fn record_link(&mut self, row: usize, candidate: Candidate) {
        self.fates[row] = Fate::Linked;
        self.linked.push((self.rows[row].link.key.clone(), candidate));
    }

    /// Links the selected row to the selected candidate and goes on to the next row; with Relink
    /// others, every other missing row the same folder change fits is checked in a job.
    fn link_selected(&mut self, ctx: &Context) {
        let (Some(row), Some(candidate)) = (self.selected_row(), self.selected_candidate().cloned()) else { return };
        let remap = self.options.relink_others.then(|| derive_remap(&self.rows[row].link.stored, &candidate.path.to_string_lossy())).flatten();
        self.record_link(row, candidate);
        if let Some(remap) = remap {
            for other in self.unresolved() {
                let moved = remap.apply(&self.rows[other].link.stored);
                // A network or device path is refused here, before any file is read.
                let Some(path) = moved.and_then(|moved| craft_docpath::resolve_absolute(&moved, self.options.document.as_deref()).ok()) else {
                    continue;
                };
                self.submit_check(Purpose::Other { row: other }, other, path);
            }
        }
        self.advance(row);
        ctx.request_repaint();
    }

    fn leave_selected_offline(&mut self) {
        let Some(row) = self.selected_row() else { return };
        self.fates[row] = Fate::Offline;
        self.offline.push(self.rows[row].link.key.clone());
        self.advance(row);
    }

    fn leave_all_offline(&mut self) {
        for row in self.unresolved() {
            self.fates[row] = Fate::Offline;
            self.offline.push(self.rows[row].link.key.clone());
        }
        self.clear_candidates();
        self.row_sel = Selection::default();
    }

    // --- drawing ---

    fn body(&mut self, ui: &mut Ui, _cx: &mut BodyCx<'_>, env: &Env, words: &RelinkWords) {
        Text::new(words.message.clone()).show(ui);
        self.table(ui, env, words);
        Divider::horizontal().show(ui);
        self.match_checks(ui, words);
        Divider::horizontal().show(ui);
        self.search_rows(ui, words);
        self.progress_line(ui, env, words);
        self.candidates_and_preview(ui, env, words);
    }

    fn table(&mut self, ui: &mut Ui, env: &Env, words: &RelinkWords) {
        let columns = self.layout.apply(vec![
            ColumnSpec::new(OWNER, words.owner.clone(), ColumnWidth::fill(1.0)).sortable().resizable().movable(),
            ColumnSpec::new(FILE_NAME, words.file_name.clone(), ColumnWidth::fill(1.0)).sortable().resizable().movable(),
            ColumnSpec::new(FILE_PATH, words.file_path.clone(), ColumnWidth::fill(2.0)).sortable().resizable().movable(),
            ColumnSpec::new(STATUS, words.status.clone(), ColumnWidth::fill(1.0)).sortable().resizable().movable(),
        ]);
        let collator = env.collator();
        let mut order = self.unresolved();
        let rows = &self.rows;
        let text = |row: usize, column: &ColumnKey| -> &str {
            let row = &rows[row];
            match column {
                c if *c == OWNER => row.owner.as_str(),
                c if *c == FILE_NAME => file_name(&row.link.stored),
                c if *c == FILE_PATH => row.link.stored.as_str(),
                _ => row.status.as_str(),
            }
        };
        sort_rows(&mut order, self.layout.sort.as_ref(), |&a, &b, column| collator.compare(text(a, column), text(b, column)));
        let source = MissingRows(order);
        let before = self.row_sel.lead;
        let mut selection = self.row_sel.clone();
        let key = self.key.as_deref();
        let table = Table::<usize>::new(words.title.clone(), columns.clone())
            .id_salt((KEY, "table"))
            .select(SelectMode::Single)
            .selection(Bind::bound(&mut selection))
            .sort(self.layout.sort.clone())
            .sizing(Sizing::FillWidth);
        let table = match self.options.rows_shown {
            Some(rows) => table.max_rows(rows),
            None => table,
        };
        let out = table.show_items(ui, &source, &mut |&row, icx| {
            let data = &rows[row];
            let shown = ListRow::new(data.owner.clone())
                .cells(icx.cells())
                .striped(icx.at % 2 == 1)
                .cell(FILE_NAME, file_name(&data.link.stored).to_owned())
                .cell(FILE_PATH, data.link.stored.clone());
            let shown = match data.tone {
                Some(tone) => shown.cell_status(STATUS, CellStatus::new(tone, data.status.clone())),
                None => shown.cell(STATUS, data.status.clone()),
            };
            keyed(key, shown, format_args!("row.{}", icx.at))
        });
        let shown: Vec<ColumnKey> = columns.iter().map(|spec| spec.key.clone()).collect();
        for event in out.events {
            if let CollectionEvent::Column(change) = event {
                self.layout.note(change, &shown);
            }
        }
        self.row_sel = selection;
        if self.row_sel.lead.is_none() {
            // A row stays selected while any is missing.
            self.row_sel = before.map_or_else(Selection::default, Selection::single);
        }
        if self.row_sel.lead != before {
            self.clear_candidates();
        }
    }

    fn match_checks(&mut self, ui: &mut Ui, words: &RelinkWords) {
        let key = self.key.as_deref();
        let hints = &self.options.hints;
        let library = self.options.flow == RelinkFlow::Dialog;
        let criteria = &mut self.options.criteria;
        let app = &mut self.options.app_criteria;
        // The heading names the checks under it: with neither the library's nor the app's, there is nothing to head.
        let checks = library || !app.is_empty();
        Row::new().wrap(true).show(ui, |ui, _| {
            if checks {
                Text::new(words.match_heading.clone()).show(ui);
            }
            if library {
                for (id, label, value) in [
                    ("fileName", &words.match_name, &mut criteria.file_name),
                    ("extension", &words.match_extension, &mut criteria.extension),
                    ("sameFile", &words.match_same_file, &mut criteria.same_file),
                ] {
                    keyed(key, hinted(hints, id, Checkbox::new(Bind::bound(value)).label(label.clone())), format_args!("match.{id}")).show(ui);
                }
            }
            for criterion in app.iter_mut() {
                let id = criterion.id;
                let check = Checkbox::new(Bind::bound(&mut criterion.on)).label(criterion.label.clone());
                keyed(key, hinted(hints, id, check), format_args!("match.{id}")).show(ui);
            }
        });
        let others = &mut self.options.relink_others;
        if self.options.app_options.is_empty() {
            keyed(key, hinted(hints, "relinkOthers", Checkbox::new(Bind::bound(others)).label(words.relink_others.clone())), "relinkOthers").show(ui);
        } else {
            let options = &mut self.options.app_options;
            Row::new().wrap(true).show(ui, |ui, _| {
                for option in options.iter_mut() {
                    let id = option.id;
                    keyed(key, hinted(hints, id, Checkbox::new(Bind::bound(&mut option.on)).label(option.label.clone())), id).show(ui);
                }
                let check = Checkbox::new(Bind::bound(&mut *others)).label(words.relink_others.clone());
                keyed(key, hinted(hints, "relinkOthers", check), "relinkOthers").show(ui);
            });
        }
    }

    fn search_rows(&mut self, ui: &mut Ui, words: &RelinkWords) {
        let key = self.key.clone();
        let key = key.as_deref();
        let single = self.options.search_line == RelinkSearchLine::Single;
        let hints = &self.options.hints;
        let searching = self.search.is_some();
        let host_runs = self.options.flow == RelinkFlow::Host;
        let (label, enabled) = if searching {
            (&words.cancel_search, true)
        } else if host_runs {
            (&words.search, self.selected_row().is_some())
        } else {
            (&words.search, self.runtime.is_some() && self.selected_row().is_some() && !self.folder.trim().is_empty())
        };
        let mut browse = false;
        let mut submitted = false;
        let mut toggle = false;
        let row = if single { Row::new().fill_width() } else { Row::new() };
        row.show(ui, |ui, _| {
            Text::new(words.search_in.clone()).show(ui);
            let field = TextField::new(words.search_in.clone(), Bind::bound(&mut self.folder)).limit(None).placeholder(words.folder_hint.clone());
            let field = if single { field.sizing(Sizing::FillWidth) } else { field };
            submitted = keyed(key, field, "folder").show(ui).submitted;
            browse = clicked(&keyed(key, Button::new(words.browse.clone()), "browse").show(ui));
            if single {
                let check = Checkbox::new(Bind::bound(&mut self.options.exact_names)).label(words.exact_names.clone());
                keyed(key, hinted(hints, "exactName", check), "exactName").show(ui);
                toggle = clicked(&keyed(key, Button::new(label.clone()).enabled(enabled), "search").show(ui));
            }
        });
        if !single {
            Row::new().show(ui, |ui, _| {
                let check = Checkbox::new(Bind::bound(&mut self.options.exact_names)).label(words.exact_names.clone());
                keyed(key, hinted(hints, "exactName", check), "exactName").show(ui);
                toggle = clicked(&keyed(key, Button::new(label.clone()).enabled(enabled), "search").show(ui));
            });
        }
        if submitted && self.search.is_none() {
            self.start_search();
        }
        if browse {
            self.browse(words);
        }
        if toggle {
            if searching {
                self.stop_search();
            } else {
                self.start_search();
            }
        }
    }

    /// The progress line. Its count changes every pass, so it is drawn silent; a polite
    /// announcement tells the start and the end of a search only.
    fn progress_line(&mut self, ui: &mut Ui, env: &Env, words: &RelinkWords) {
        let state = if self.search.is_some() {
            Announced::Started
        } else if self.searched {
            Announced::Ended
        } else {
            Announced::Nothing
        };
        if self.search.is_some() {
            let n = self.progress as u64;
            let text = words.searching.text(n, &env.format().integer(n));
            Text::new(text).shade(Shade::Muted).show(ui);
        } else if self.searched && self.candidates.is_empty() {
            Text::new(words.not_found.clone()).shade(Shade::Muted).show(ui);
        }
        if state != self.announced {
            let message = match (state, self.candidates.is_empty()) {
                (Announced::Started, _) => Some(words.search_started.as_str()),
                (Announced::Ended, true) => Some(words.not_found.as_str()),
                (Announced::Ended, false) => Some(words.search_done.as_str()),
                (Announced::Nothing, _) => None,
            };
            if let Some(message) = message {
                announce(ui.ctx(), message, Politeness::Polite);
            }
            self.announced = state;
        }
    }

    fn candidates_and_preview(&mut self, ui: &mut Ui, env: &Env, words: &RelinkWords) {
        let selected_path = self.selected_candidate().map(|c| c.path.clone());
        let format = env.format();
        let key = self.key.clone();
        let key = key.as_deref();
        // The candidates take the row up to the preview, which keeps its own width at the row's end.
        Row::new().fill_width().show(ui, |ui, _| {
            Stack::new().sizing(Sizing::Fill).show(ui, |ui, _| {
                if self.candidates.is_empty() {
                    if self.search.is_none() && !self.searched {
                        Text::new(words.no_candidates.clone()).shade(Shade::Muted).show(ui);
                    }
                    return;
                }
                let before = self.cand_sel.lead.clone();
                let mut selection = self.cand_sel.clone();
                let candidates = &self.candidates;
                let source = CandidateRows(candidates);
                let list = List::<PathBuf>::new(words.candidates.clone())
                    .id_salt((KEY, "candidates"))
                    .select(SelectMode::Single)
                    .selection(Bind::bound(&mut selection))
                    .sizing(Sizing::FillWidth);
                let list = match self.options.rows_shown {
                    Some(rows) => list.max_rows(rows),
                    None => list,
                };
                let _ = list.show_items(ui, &source, &mut |_, icx| {
                    keyed(key, candidate_row(words, format, &candidates[icx.at], icx.at), format_args!("candidate.{}", icx.at))
                });
                self.cand_sel = selection;
                if self.cand_sel.lead != before {
                    self.auto_selected = false;
                }
            });
            self.preview_box(ui, env, words, selected_path.clone());
        });
        if !self.message.is_empty() {
            Text::new(self.message.clone()).tone(Tone::Bad).show(ui);
        }
    }

    fn preview_box(&self, ui: &mut Ui, env: &Env, words: &RelinkWords, path: Option<PathBuf>) {
        let state = match (&self.preview, path, &self.runtime) {
            // Nothing selected yet: the box with its name, muted; nothing failed.
            (_, None, _) => PreviewState::Empty(words.preview.clone()),
            (Some(source), Some(path), Some(runtime)) => {
                let ctx = ui.ctx().clone();
                let options = ThumbnailOptions::new().jobs(Arc::clone(&runtime.jobs));
                let thumbnails = Thumbnails::<FileThumbKey>::in_context(&ctx, (KEY, "preview"), options);
                let request = ThumbRequest::for_cell(PREVIEW_SIDE, ctx.pixels_per_point());
                match thumbnails.state(&ctx, source, &FileThumbKey::file(path), &request, Priority::VISIBLE) {
                    TextureState::Ready(texture) | TextureState::Loading { stand_in: Some(texture), .. } => {
                        PreviewState::Ready(SizedTexture::new(texture.id, texture.size_vec2()))
                    }
                    TextureState::Failed { failure, .. } => PreviewState::Failed(Label::from(failure.text(&env.words::<TextureWords>()).to_owned())),
                    TextureState::Empty => PreviewState::Failed(words.no_preview.clone()),
                    _ => PreviewState::Pending(None),
                }
            }
            _ => PreviewState::Failed(words.no_preview.clone()),
        };
        let pane = PreviewPane::state(words.preview.clone(), state, &PreviewView::fitting());
        match self.options.preview_size.filter(|(width, height)| *width > 0 && *height > 0) {
            Some((width, height)) => {
                let mut pane = Some(pane.sizing(Sizing::FillWidth).sized(f32::from(width) / f32::from(height)));
                Stack::new().width(LeastWidth::Points(width)).show(ui, |ui, _| {
                    if let Some(pane) = pane.take() {
                        keyed(self.key.as_deref(), pane, "preview").show(ui);
                    }
                });
            }
            None => {
                keyed(self.key.as_deref(), pane.sizing(Sizing::Content), "preview").show(ui);
            }
        }
    }
}

/// `props` keyed `<key>.<part>` under the dialog's automation key, or as it is without one.
fn keyed<P: craft_ui::contract::Props>(key: Option<&str>, props: P, part: impl std::fmt::Display) -> P {
    match key {
        Some(key) => props.automation_key(format!("{key}.{part}")),
        None => props,
    }
}

/// The identity-free file tail of a stored path, for the File Name column.
fn file_name(stored: &str) -> &str {
    stored.rsplit(['/', '\\']).next().unwrap_or(stored)
}

/// The mark of a candidate: its icon, tone and words ("same file", "matches", "different file";
/// none for a candidate that fails on a name or extension check).
fn mark<'w>(candidate: &Candidate, words: &'w RelinkWords) -> (&'static str, Tone, Option<&'w Label>) {
    match (candidate.ok, candidate.same_file) {
        (true, Some(true)) => ("check", Tone::Good, Some(&words.same_file)),
        (true, _) => ("check", Tone::Good, Some(&words.matches)),
        (false, Some(false)) => ("close", Tone::Bad, Some(&words.different_file)),
        (false, _) => ("close", Tone::Bad, None),
    }
}

/// Why a candidate fails, in the user's words, in check order.
fn problem_words(candidate: &Candidate, words: &RelinkWords, format: &Format) -> Vec<String> {
    let number = |n: u64| format.integer(n);
    candidate
        .problems
        .iter()
        .map(|problem| match problem {
            CandidateProblem::NameDiffers { found, wanted } => words.name_differs.fill(&[("found", found), ("wanted", wanted)]),
            CandidateProblem::ExtensionDiffers { found, wanted } => words.extension_differs.fill(&[("found", found), ("wanted", wanted)]),
            CandidateProblem::DifferentFile { found, wanted } if found == wanted => words.fingerprint_differs.as_str().to_owned(),
            CandidateProblem::DifferentFile { found, wanted } => words.size_differs.fill(&[("found", &number(*found)), ("wanted", &number(*wanted))]),
            CandidateProblem::Unreadable(reason) => words.unreadable.fill(&[("reason", reason)]),
            CandidateProblem::Other(text) => text.clone(),
            _ => String::new(),
        })
        .filter(|words| !words.is_empty())
        .collect()
}

/// The list row of one candidate: its path, striped, with its mark before the path and in words
/// at the end, and its problems as the tooltip.
fn candidate_row<'r>(words: &RelinkWords, format: &Format, candidate: &Candidate, at: usize) -> ListRow<'r> {
    let (icon, tone, mark_words) = mark(candidate, words);
    let path = candidate.path.display().to_string();
    let problems = problem_words(candidate, words, format).join("; ");
    let name = match mark_words {
        Some(mark_words) => format!("{path}, {}", mark_words.as_str()),
        None => path.clone(),
    };
    let mut row = ListRow::new(path).striped(at % 2 == 1).icon(IconSpec::svg(IconId::new(icon))).tone(tone).accessible_name(name);
    if let Some(mark_words) = mark_words {
        row = row.trailing(mark_words.clone());
    }
    if !problems.is_empty() {
        row = row.tooltip(problems);
    }
    row
}

/// `check` with the hint the app gave for `id`, shown when the pointer rests on it.
fn hinted<'a>(hints: &[(&'static str, String)], id: &str, check: Checkbox<'a>) -> Checkbox<'a> {
    match hints.iter().find(|(held, _)| *held == id) {
        Some((_, text)) => check.tooltip(text.clone()),
        None => check,
    }
}
