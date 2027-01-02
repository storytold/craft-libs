//! The RAW Develop workspace: a full-window editor of the Camera Raw settings over the app's develop.
//!
//! [`RawDevelopWorkspace`] is a [`FullWindowWorkspace`] the app opens as a `HostedWorkspace`. The window has the
//! filmstrip at the start edge while several raws are being opened, the preview canvas with its zoom bar, and at the
//! end edge the scope ([`RawScopeStrip`], or [`RawFloatingScope`] while it floats) over the [`RawDevelopPanel`]. The
//! app's [`RawDevelopSource`] develops the preview; the workspace keeps the settings, their history, the scope's state
//! and the color samplers.
//!
//! Files: `mod.rs` the workspace, `source.rs` the app's side, `filmstrip.rs` the raw tiles, `grid.rs` the ratings,
//! labels, marks, sort, filter and grid view, `commands.rs` the keys, `words.rs` the words of the workspace and of the
//! components below, `controls.rs` the panel, `mixer.rs` the Color Mixer, `scopes.rs` the scope strips, `preview.rs`
//! the samplers' readouts and the clipping overlay, `sync.rs` the settings groups that Synchronize, Copy and Paste
//! carry, their window and the settings menu, `save_images.rs` the Save Options window and the Save Image menu rows.
//!
//! [`FullWindowWorkspace`]: craft_ui::dialog::FullWindowWorkspace

mod commands;
pub(crate) mod controls;
pub(crate) mod filmstrip;
mod grid;
mod mixer;
mod preview;
mod save_images;
pub(crate) mod scopes;
mod source;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod sync;
mod words;

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::time::Duration;

use craft_behavior::edit_history::Step;
use craft_behavior::kurbo::Rect as DocRect;
use craft_behavior::{CancelReason, DocKey, EditEvent, EditHistory, Mixed, PixelSize, Selection};
use craft_color_ui::ui::{ColorSamplerMarks, ColorSamplerTool, ColorSamplers, SamplerCache, SamplerEvent};
use craft_host::target::WindowChrome;
use craft_theme::{ControlSize, TypeRole};
use craft_ui::buttons::ToggleButton;
use craft_ui::canvas::{NavigationOptions, PixelRect, RasterSource, ViewCommands, ZoomTool};
use craft_ui::contract::{Bind, Pattern, Politeness, Props as _, Remember as _, Scroll, Show as _, ShowContainer as _, announce};
use craft_ui::dialog::{
    DialogResult, FieldRefusal, FullWindowCanvas, FullWindowDialog, FullWindowSide, FullWindowStatus, FullWindowTitle, FullWindowView,
    FullWindowWorkspace, FullWindowZoomBar, WorkspaceCx, WorkspacePass, read_json, serde_fields, set_serde_field, whole_number,
};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::primitives::Checker;
use craft_ui::runtime::commands::{CommandSet as _, CommandState, Commands as _, FirePhase};
use craft_ui::runtime::env::{Env, Label, WheelScope, with_env};
use craft_ui::runtime::memory::{SaveKey, run_value, saved_value, set_run_value, set_saved_value};
use craft_ui::runtime::pending::Pending;
use craft_ui::runtime::windows::{WindowAction, WindowSpec, act};
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use egui::{Context, Id, Ui};

pub use commands::RawDevelopCommands;
pub use controls::{RawDevelopPanel, RawDevelopPanelOutput};
pub use filmstrip::{RawFilmItem, RawFilmstrip, RawFilmstripOutput};
pub use grid::{RatingCompare, RawBrowse, RawFilmMeta, RawFilter, RawLabel, RawSortBy, StripOrientation};
pub use save_images::SaveImagesWords;
pub use scopes::{RawFloatingScope, RawScopeStrip, RawScopeStripOutput};
pub use source::{RawDevelopSource, RawPreviewRequest};
pub use sync::group_fields;
pub use words::RawDevelopWords;

pub use craft_develop_model::SettingsGroup;

pub use crate::raw::Demosaic;
use crate::raw::RawDevelopSettings;
use crate::save_images::{NameInput, SaveDestination, SaveFormat, SaveImagesOptions, SavePreset};
use crate::ui::live_preview::settings_hash;
use crate::ui::scopes::{ClippingDiagnostic, ClippingMode, ScopeCommand, ScopePanel, ScopePanelState, ScopeSettings};
use grid::Mark;

/// The saved slot of the scope's settings, shared by every open of the workspace.
const SCOPE_KEY: SaveKey = SaveKey::new("craft_imaging.raw_develop.scope");
/// The saved slot of how the raws are browsed (grid view, sort, filmstrip orientation and what its tiles show).
const BROWSE_KEY: SaveKey = SaveKey::new("craft_imaging.raw_develop.browse");

/// The saved slot of the settings Apply Previous Settings applies: those of the raw last opened or finished with Done.
const PREVIOUS_KEY: SaveKey = SaveKey::new("craft_imaging.raw_develop.previous");

/// The run slot of the copied settings, so a copy made while one raw is open pastes onto the next.
const CLIPBOARD_KEY: SaveKey = SaveKey::new("craft_imaging.raw_develop.clipboard");

/// The saved slot of the options the last Save Images used, Begin Numbering moved on: the next Save Options window
/// starts from them.
const SAVE_OPTIONS_KEY: SaveKey = SaveKey::new("craft_imaging.raw_develop.save_options");

/// What a settings command gives the raws it acts on: the changes, and the raws whose new settings would fail their
/// checks (left alone).
#[derive(Default)]
struct Plan {
    changes: Vec<(usize, RawDevelopSettings)>,
    /// The raws left alone, each with the check's refusal.
    refused: Vec<(usize, String)>,
}

/// Refuses an automation request whose plan would give a raw settings that fail their checks, so it is never answered
/// as done for raws it left alone.
fn refuse_invalid(field: &str, plan: &Plan) -> Result<(), String> {
    match plan.refused.first() {
        Some((index, refusal)) => Err(format!("{field}: not applied to the raw at place {index} of the filmstrip: {refusal}")),
        None => Ok(()),
    }
}

/// What Copy Edit Settings copied: the shown raw's settings and the fields of the groups copied.
#[derive(Clone, Debug, Default, PartialEq)]
struct Copied {
    settings: RawDevelopSettings,
    fields: sync::Fields,
}

/// Where the workspace's result goes: the footer's buttons follow it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RawTarget {
    /// A filter on a layer: OK and Cancel.
    Filter,
    /// A smart filter: OK and Cancel.
    SmartFilter,
    /// Raws being opened: Open, Cancel and Done.
    OpenRaw,
}

impl RawTarget {
    /// The button that is the default outcome.
    fn accept(self) -> RawFinish {
        match self {
            RawTarget::OpenRaw => RawFinish::Open,
            RawTarget::Filter | RawTarget::SmartFilter => RawFinish::Ok,
        }
    }
}

/// What opens the workspace.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct RawDevelopOpen {
    /// The raw's or the layer's name: the title's subject.
    pub subject: String,
    /// The picture's size in document pixels.
    pub size: PixelSize,
    /// Where the result goes.
    pub target: RawTarget,
    /// The settings to start from.
    pub settings: RawDevelopSettings,
    /// The settings Reset restores.
    pub original: RawDevelopSettings,
    /// The default settings Reset to Default gives a workspace without a filmstrip; a filmstrip raw's are its tile's.
    pub defaults: RawDevelopSettings,
    /// The demosaic, while raws are being opened.
    pub demosaic: Option<Demosaic>,
    /// The filmstrip tiles, one per raw.
    pub filmstrip: Vec<RawFilmItem>,
    /// The raw shown.
    pub current: usize,
    /// The user's navigation options.
    pub navigation: NavigationOptions,
    /// The user's transparency grid.
    pub checkerboard: Option<Checker>,
    /// The formats Save Images may write; empty, there is no Save Images (a filter).
    pub save_formats: Vec<SaveFormat>,
    /// What the file names of Save Images read from each filmstrip raw (from the shown raw without a filmstrip): its
    /// file name, folder and date.
    pub save_inputs: Vec<NameInput>,
}

impl RawDevelopOpen {
    /// Opens on `subject` of `size` with `settings`, for `target`. Reset restores `settings` until
    /// [`original`](Self::original) says otherwise.
    pub fn new(subject: impl Into<String>, size: PixelSize, target: RawTarget, settings: RawDevelopSettings) -> Self {
        Self {
            subject: subject.into(),
            size,
            target,
            original: settings.clone(),
            settings,
            defaults: RawDevelopSettings::default(),
            demosaic: None,
            filmstrip: Vec::new(),
            current: 0,
            navigation: NavigationOptions::default(),
            checkerboard: None,
            save_formats: Vec::new(),
            save_inputs: Vec::new(),
        }
    }

    /// Offers Save Images, writing `formats`; `inputs` are what the file names read from each filmstrip raw, in
    /// filmstrip order (one, the shown raw's, without a filmstrip).
    #[must_use]
    pub fn save_images(mut self, formats: Vec<SaveFormat>, inputs: Vec<NameInput>) -> Self {
        self.save_formats = formats;
        self.save_inputs = inputs;
        self
    }

    /// Sets the settings Reset restores.
    #[must_use]
    pub fn original(mut self, original: RawDevelopSettings) -> Self {
        self.original = original;
        self
    }

    /// Sets the default settings Reset to Default gives a workspace without a filmstrip.
    #[must_use]
    pub fn defaults(mut self, defaults: RawDevelopSettings) -> Self {
        self.defaults = defaults;
        self
    }

    /// Sets the demosaic the raw is opened with.
    #[must_use]
    pub fn demosaic(mut self, demosaic: Demosaic) -> Self {
        self.demosaic = Some(demosaic);
        self
    }

    /// Sets the filmstrip's tiles and the raw shown.
    #[must_use]
    pub fn filmstrip(mut self, items: Vec<RawFilmItem>, current: usize) -> Self {
        self.filmstrip = items;
        self.current = current;
        self
    }

    /// Sets the user's navigation options.
    #[must_use]
    pub fn navigation(mut self, navigation: NavigationOptions) -> Self {
        self.navigation = navigation;
        self
    }

    /// Sets the user's transparency grid.
    #[must_use]
    pub fn checkerboard(mut self, checker: Checker) -> Self {
        self.checkerboard = Some(checker);
        self
    }
}

/// What the workspace reports.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum RawDevelopEvent {
    /// The settings changed.
    Settings(Box<EditEvent<RawDevelopSettings>>),
    /// A filmstrip pick, or an undo or redo of an edit made while another raw showed: the app keeps the current raw's settings and
    /// calls `show_item`.
    Show(usize),
    /// An edit of the shown raw, its undo or redo, or a row of the settings menu changed filmstrip raw `index`, selected
    /// beside it: the app keeps its settings and demosaic for that raw.
    #[non_exhaustive]
    Item {
        /// The raw's place in the filmstrip.
        index: usize,
        /// Its settings now.
        settings: Box<RawDevelopSettings>,
        /// Its demosaic now.
        demosaic: Option<Demosaic>,
    },
    /// Load Settings asks the app for a file.
    LoadSettings,
    /// Save Settings asks the app for a file.
    SaveSettings,
    /// Save Images: the app writes raws `raws` (filmstrip places, or `[0]` without a filmstrip) with `options`, in the
    /// background, and reports how far it got with `set_save_progress` and the end with `save_ended`. The window stays
    /// open meanwhile.
    #[non_exhaustive]
    SaveImages {
        /// The raws saved, in filmstrip order.
        raws: Vec<usize>,
        /// How they are saved.
        options: Box<SaveImagesOptions>,
    },
    /// Select Folder of the Save Options window: the app asks for a folder and answers with `set_save_folder`.
    ChooseSaveFolder,
    /// Stop Saving: the app stops the running Save Images after the file it is writing.
    StopSaving,
}

/// How far a running Save Images has got: `done` of `count` files.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SaveProgress {
    /// Files finished, written or failed.
    pub done: usize,
    /// Files in the save.
    pub count: usize,
}

impl SaveProgress {
    /// `done` of `count` files.
    pub fn new(done: usize, count: usize) -> Self {
        SaveProgress { done, count }
    }

    /// The share done, 0 to 1.
    pub(super) fn fraction(self) -> f32 {
        if self.count == 0 { 0.0 } else { (self.done as f32 / self.count as f32).clamp(0.0, 1.0) }
    }
}

/// How the workspace finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RawFinish {
    /// OK of a filter or a smart filter.
    Ok,
    /// Open of raws being opened.
    Open,
    /// Done of raws being opened.
    Done,
}

/// What OK answers.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RawDevelopResult {
    /// The button that finished it.
    pub finish: RawFinish,
    /// The settings at the end.
    pub settings: RawDevelopSettings,
    /// The demosaic, while raws are being opened.
    pub demosaic: Option<Demosaic>,
    /// The filmstrip raws selected at the end, in filmstrip order, the shown one among them: the ones Open opens. Empty
    /// without a filmstrip.
    pub selected: Vec<usize>,
}

/// The filmstrip raws' settings, `None` for a raw that came without any. Each is shared with the history's steps, which
/// hold only what changed between them.
type ItemSettings = Vec<Option<Arc<RawDevelopSettings>>>;

/// What one history step restores: the settings of every filmstrip raw, so a step is undone whichever raw shows by then
/// and an edit made with several raws selected on each of them. `settings` are the shown raw's, for a workspace without
/// a filmstrip, and `shown` is the raw that showed when the step was made: undo and redo go back to it.
#[derive(Clone, Debug, PartialEq)]
struct Develop {
    settings: RawDevelopSettings,
    items: Arc<ItemSettings>,
    shown: usize,
}

/// A drag owns the selection at the press. A Synchronize during it can advance the baseline for
/// just some of those raws, so they share one baseline until a command separates them.
#[derive(Clone)]
struct Drag {
    start: RawDevelopSettings,
    last_command: Option<RawDevelopSettings>,
    name: Arc<str>,
    groups: Vec<(Vec<usize>, RawDevelopSettings)>,
}

impl Drag {
    fn synced(&mut self, selected: &[usize], now: &RawDevelopSettings, fields: &sync::Fields) {
        let mut moved = Vec::new();
        for (indices, baseline) in &mut self.groups {
            let next = sync::copy_fields(now, baseline, fields);
            if next == *baseline {
                continue;
            }
            let picked: Vec<usize> = indices.extract_if(.., |index| selected.contains(index)).collect();
            if !picked.is_empty() {
                moved.push((picked, next));
            }
        }
        self.groups.retain(|(indices, _)| !indices.is_empty());
        self.groups.extend(moved);
    }
}

/// The tool the canvas runs; the Hand tool is the canvas's own navigation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RawTool {
    #[default]
    Hand,
    Zoom,
    Sampler,
}

/// What a footer button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Footer {
    Finish(RawFinish),
    Save,
    Load,
    Cancel,
}

/// A change the passes ask of the workspace, applied after the dialog has been shown.
enum Action {
    /// An edit of the settings from the panel or the scope's tone zones.
    Edit(Box<EditEvent<RawDevelopSettings>>),
    /// The Auto button.
    Auto,
    /// A filmstrip pick.
    Show(usize),
    /// An undo or redo.
    Step(Step),
    /// A rating, label, reject or delete mark on the photos.
    Mark(Mark),
    /// Stars clicked on tiles.
    Rate(Vec<usize>, u8),
    /// The panel's demosaic choice.
    Demosaic(Demosaic),
    /// A settings command: a row of the settings menu, or its key.
    Settings(RawDevelopCommands),
    /// The Synchronize or Copy Edit Settings window's OK or Copy, with the fields it ticked.
    Picked(sync::Purpose, sync::Fields),
    /// A Save Images command: the button, a menu row of Save Image.
    Save(RawDevelopCommands),
    /// The Save Options window's Save, with its options.
    Saved(SaveImagesOptions),
    /// Stop Saving.
    StopSaving,
}

/// The RAW Develop workspace, titled "RAW Develop (name)" or "RAW Develop Filter (layer)".
///
/// Keys: Y shows the picture before the settings while held, and \ (or the Show Before button under the preview) until
/// pressed again; F puts the window in full screen or takes it out, and closing the workspace takes out a window F put
/// there; the wheel over the settings scrolls them and moves no value; S, H and Z pick the Color Sampler, Hand
/// and Zoom tools; U and O toggle the clipping warnings ([`ScopeCommand`]); ⌘Z and ⇧⌘Z step the history; Right and Left
/// show the next and previous photo of the filmstrip, or of the selected ones; Enter OK; Esc Cancel.
///
/// The filmstrip selects several raws beside the one shown ([`RawFilmstrip::selected`], ⌘A selects all of them): an edit
/// changes what it changed on each selected raw too, in the same history step, and reports their settings
/// ([`RawDevelopEvent::Item`]); Open's result names the selected raws. The title reads "name (2 of 4)", or "name (3/4
/// Selected)" with several selected, and a change of the count is announced.
///
/// The settings menu (the "…" button over the panel; the filmstrip's right-click menu has its copy and sync rows) acts
/// on the selected raws, each as one history step: Reset to Open (the settings each had when the window opened), Reset
/// to Default (each tile's [`RawFilmItem::defaults`]), Apply Previous Settings (those
/// [`remember_previous`](Self::remember_previous) kept), Sync Settings (⌥S, the ticked groups of the shown raw onto the
/// others), Copy Edit Settings (⌘C, every group), Copy Selected Edit Settings (⌥⌘C, the ticked groups) and Paste Edit
/// Settings (⌘V). A row that would change nothing is disabled.
///
/// Save Images (the button beside the "…", and the filmstrip's right-click menu › Save Image) saves the selected raws as
/// files, in the background, while the window stays open: Save Image… opens the Save Options window, Save as DNG and
/// Save as JPEG save at once with those built-in presets. The workspace reports [`RawDevelopEvent::SaveImages`]; the app
/// writes the files and reports progress ([`set_save_progress`](Self::set_save_progress)), which shows with a Stop Saving
/// button, and the end ([`save_ended`](Self::save_ended)). The options a save used are remembered, Begin Numbering moved on.
///
/// A pass applies only its own input: the edits, steps and picks it reports come from that pass's events, and what the
/// automation surface queued (`set_json_field`) is reported once, by the first pass that runs after it.
#[derive(Pattern)]
pub struct RawDevelopWorkspace {
    subject: String,
    size: PixelSize,
    target: RawTarget,
    settings: RawDevelopSettings,
    /// The settings the workspace, or the raw now shown, started from: a curve left as stored passes OK, so an older
    /// Smart Filter stays editable.
    stored: RawDevelopSettings,
    original: RawDevelopSettings,
    demosaic: Option<Demosaic>,
    history: EditHistory<Develop>,
    filmstrip: Vec<RawFilmItem>,
    current: usize,
    /// The filmstrip raws selected beside the current one, which always stays among them.
    selected: Selection<usize>,
    /// The selected raw a key, an undo or a redo asked to show: showing it keeps the selection.
    stepping: Option<usize>,
    /// The other filmstrip raws' settings, which an edit changes on the selected ones; the current raw's are in `settings`.
    items: Arc<ItemSettings>,
    /// How many raws were selected, and how many there were, when the counts were last announced.
    announced: (usize, usize),
    /// The settings the workspace opened with, which Reset to Open gives it without a filmstrip.
    opened: RawDevelopSettings,
    /// The defaults Reset to Default gives it without a filmstrip.
    defaults: RawDevelopSettings,
    /// The open Synchronize or Copy Edit Settings window.
    picking: Option<sync::Picking>,
    /// The settings Apply Previous Settings applies, as last read from the saved slot.
    previous: Option<RawDevelopSettings>,
    /// The copied settings, as last read from the run slot.
    copied: Option<Copied>,
    /// The formats Save Images writes; empty, no Save Images.
    save_formats: Vec<SaveFormat>,
    /// What the file names read from each raw, with empty slots for raws without a naming input.
    save_inputs: Vec<Option<NameInput>>,
    /// The open Save Options window.
    saving: Option<save_images::SaveWindow>,
    /// How far the running Save Images has got.
    save_progress: Option<SaveProgress>,
    /// A batch of automation fields runs: what waits for it to succeed.
    batch: Option<Batch>,
    navigation: NavigationOptions,
    checkerboard: Option<Checker>,
    view: FullWindowView,
    /// Show Before is on: the before picture shows until it is pressed again.
    before: bool,
    /// Y is held: the before picture shows while it is, whatever Show Before is.
    held_before: bool,
    /// The window Full Screen put in full screen: closing the workspace takes it out again.
    fullscreen_window: Option<egui::ViewportId>,
    tool: RawTool,
    zoom_tool: Option<ZoomTool>,
    canvas: Option<Id>,
    hover: Option<[f64; 2]>,
    /// The scope's state: `None` until the first pass fills it from the saved slot.
    scope: Option<ScopePanelState>,
    /// The scope settings as last written to the saved slot.
    scope_written: Option<ScopeSettings>,
    floating: bool,
    samplers: ColorSamplers,
    sampler_tool: ColorSamplerTool,
    sampler_cache: SamplerCache,
    /// The Alt-drag of Exposure, Whites or Blacks that shows the clipping overlay while it lasts.
    diagnostic: Option<ClippingDiagnostic>,
    /// The control's drag and the raws it started on.
    gesture: Option<Drag>,
    /// Navigation or a history step finished a drag. End pointer tracking before the next pass.
    gesture_moved: bool,
    status: Option<Label>,
    last_done: Option<(Duration, Option<Label>)>,
    /// The develop a slider drag's newer settings wait behind.
    coalesce: preview::Coalesce,
    queued: Vec<RawDevelopEvent>,
    /// A finish the automation surface asked for; the next pass reports it.
    requested: Option<RawFinish>,
    /// How the raws are browsed: `None` until the first pass fills it from the saved slot.
    browse: Option<RawBrowse>,
    /// The browse state as last written to the saved slot.
    browse_written: Option<RawBrowse>,
}

impl RawDevelopWorkspace {
    /// A workspace over `open`.
    pub fn new(mut open: RawDevelopOpen) -> Self {
        // A shown raw's tile without settings opened with the workspace's: Reset to Open gives those back.
        if let Some(tile) = open.filmstrip.get_mut(open.current)
            && tile.settings.is_none()
        {
            tile.settings = Some(open.settings.clone());
        }
        // The shown raw's tile carries the demosaic it opens with.
        if let (Some(item), Some(demosaic)) = (open.filmstrip.get_mut(open.current), open.demosaic) {
            item.demosaic = Some(demosaic);
        }
        let items: Arc<ItemSettings> = Arc::new(open.filmstrip.iter().map(|item| item.settings.clone().map(Arc::new)).collect());
        Self {
            subject: open.subject,
            size: open.size,
            target: open.target,
            history: EditHistory::new(&Develop { settings: open.settings.clone(), items: items.clone(), shown: open.current }),
            selected: Selection::single(open.current),
            stepping: None,
            items,
            announced: (1, open.filmstrip.len()),
            opened: open.settings.clone(),
            defaults: open.defaults,
            picking: None,
            previous: None,
            copied: None,
            save_formats: open.save_formats,
            save_inputs: open.save_inputs.into_iter().map(Some).collect(),
            saving: None,
            save_progress: None,
            batch: None,
            stored: open.settings.clone(),
            settings: open.settings,
            original: open.original,
            demosaic: open.demosaic,
            filmstrip: open.filmstrip,
            current: open.current,
            navigation: open.navigation,
            checkerboard: open.checkerboard,
            view: FullWindowView::new(),
            before: false,
            held_before: false,
            fullscreen_window: None,
            tool: RawTool::default(),
            zoom_tool: None,
            canvas: None,
            hover: None,
            scope: None,
            scope_written: None,
            floating: false,
            samplers: ColorSamplers::new(),
            sampler_tool: ColorSamplerTool::new(),
            sampler_cache: SamplerCache::default(),
            diagnostic: None,
            gesture: None,
            gesture_moved: false,
            status: None,
            last_done: None,
            coalesce: preview::Coalesce::default(),
            queued: Vec::new(),
            requested: None,
            browse: None,
            browse_written: None,
        }
    }

    /// The filmstrip's tiles with their ratings, labels and marks: what Done keeps.
    pub fn items(&self) -> &[RawFilmItem] {
        &self.filmstrip
    }

    /// The photos the ratings, labels and marks act on: the selected ones, the shown one first, so a toggle follows
    /// what the shown photo has.
    ///
    /// In the grid view only the photos the filter shows: a shown photo the filter hides is not in the grid, so the marks
    /// leave it alone (the preview still shows it outside the grid view).
    fn targets(&self) -> Vec<usize> {
        let mut targets = self.selected();
        if let Some(browse) = self.browse.as_ref().filter(|browse| browse.grid && self.filmstrip.len() > 1) {
            let shown = browse.order(&self.filmstrip);
            targets.retain(|index| shown.contains(index));
        }
        if let Some(at) = targets.iter().position(|index| *index == self.current) {
            targets.swap(0, at);
        }
        targets
    }

    /// Sets `mark` on `targets`; only raws being opened have marks.
    fn mark(&mut self, mark: Mark, targets: &[usize]) {
        if self.target == RawTarget::OpenRaw {
            mark.apply(&mut self.filmstrip, targets);
        }
    }

    /// Runs `set` on each photo the marks act on, for the automation surface. Refused for a filter, which has no
    /// photos to mark.
    fn set_marks(&mut self, field: &str, set: impl Fn(&mut RawFilmItem)) -> Result<(), String> {
        if self.target != RawTarget::OpenRaw || self.targets().is_empty() {
            return Err(FieldRefusal::Inactive.message(field));
        }
        for i in self.targets() {
            if let Some(item) = self.filmstrip.get_mut(i) {
                set(item);
            }
        }
        Ok(())
    }

    /// Fills the browse state from the saved slot on the first pass; the filter starts empty.
    fn open_browse(&mut self, ctx: &Context) {
        if self.browse.is_none() {
            let saved: RawBrowse = saved_value(ctx, &BROWSE_KEY);
            self.browse = Some(saved.clone());
            self.browse_written = Some(saved);
        }
    }

    /// Writes the browse state to the saved slot when a part of it that is kept changed.
    fn save_browse(&mut self, ctx: &Context) {
        let Some(browse) = &self.browse else { return };
        let kept = |b: &RawBrowse| RawBrowse { filter_bar: false, filter: RawFilter::default(), ..b.clone() };
        if self.browse_written.as_ref().map(kept) != Some(kept(browse)) {
            set_saved_value(ctx, &BROWSE_KEY, kept(browse));
            self.browse_written = Some(browse.clone());
        }
    }

    /// Runs a browse command: the grid view, the filmstrip's orientation and what its tiles show.
    fn run_browse(&mut self, command: RawDevelopCommands) {
        let browse = self.browse.get_or_insert_with(RawBrowse::default);
        match command {
            RawDevelopCommands::GridView => browse.grid = !browse.grid,
            RawDevelopCommands::FilmstripHorizontal => browse.orientation = StripOrientation::Horizontal,
            RawDevelopCommands::FilmstripVertical => browse.orientation = StripOrientation::Vertical,
            RawDevelopCommands::FilmstripOrientation => {
                browse.orientation = match browse.orientation {
                    StripOrientation::Vertical => StripOrientation::Horizontal,
                    StripOrientation::Horizontal => StripOrientation::Vertical,
                };
            }
            RawDevelopCommands::ShowFilenames => browse.show_names = !browse.show_names,
            RawDevelopCommands::ShowRatings => browse.show_marks = !browse.show_marks,
            _ => {}
        }
    }

    /// The mark a rating, label, reject or delete command sets.
    fn mark_of(command: RawDevelopCommands) -> Option<Mark> {
        match command {
            RawDevelopCommands::Reject => Some(Mark::Reject),
            RawDevelopCommands::MarkForDeletion => Some(Mark::Delete),
            _ => command.stars().map(Mark::Rating).or_else(|| command.label().map(Mark::Label)),
        }
    }

    /// Full Screen, for the window `ui` is in. A window that was in full screen already is not remembered, so closing
    /// leaves it alone.
    fn toggle_full_screen(&mut self, ui: &Ui) {
        let viewport = ui.ctx().viewport_id();
        let full = ui.input(|input| input.viewport().fullscreen == Some(true));
        if act(ui.ctx(), viewport, WindowAction::SetFullscreen(!full)) {
            self.fullscreen_window = (!full).then_some(viewport);
        }
    }

    /// Whether the before picture shows: Show Before is on or Y is held.
    fn shows_before(&self) -> bool {
        self.before || self.held_before
    }

    /// The state of the commands the menus show checked or greyed.
    fn command_states(&self) -> Vec<(RawDevelopCommands, CommandState)> {
        let browse = self.browse.clone().unwrap_or_default();
        let marks = self.target == RawTarget::OpenRaw && !self.targets().is_empty();
        let shown = self.filmstrip.get(self.current);
        let strip = self.filmstrip.len() > 1;
        let checked = |on: bool| CommandState::new().checked(on);
        let mut states = vec![
            (RawDevelopCommands::ShowBefore, checked(self.before)),
            (RawDevelopCommands::Reject, checked(shown.is_some_and(|item| item.rejected)).enabled(marks)),
            (RawDevelopCommands::MarkForDeletion, checked(shown.is_some_and(|item| item.delete)).enabled(marks)),
            (RawDevelopCommands::GridView, checked(browse.grid).enabled(strip)),
            (RawDevelopCommands::FilmstripHorizontal, checked(browse.orientation == StripOrientation::Horizontal).enabled(strip)),
            (RawDevelopCommands::FilmstripVertical, checked(browse.orientation == StripOrientation::Vertical).enabled(strip)),
            (RawDevelopCommands::FilmstripOrientation, CommandState::new().enabled(strip)),
            (RawDevelopCommands::NextPhoto, CommandState::new().enabled(strip)),
            (RawDevelopCommands::PreviousPhoto, CommandState::new().enabled(strip)),
            (RawDevelopCommands::ShowFilenames, checked(browse.show_names).enabled(strip)),
            (RawDevelopCommands::ShowRatings, checked(browse.show_marks).enabled(strip)),
        ];
        for command in RawDevelopCommands::RATINGS {
            states.push((command, checked(shown.is_some_and(|item| Some(item.rating) == command.stars())).enabled(marks)));
        }
        for command in RawDevelopCommands::LABELS {
            states.push((command, checked(shown.is_some_and(|item| item.label.is_some() && item.label == command.label())).enabled(marks)));
        }
        states
    }

    /// The settings as they are now.
    pub fn session(&self) -> &RawDevelopSettings {
        &self.settings
    }

    /// Loads `settings` as one history step, named by the words of the app's root.
    pub fn load(&mut self, ctx: &Context, settings: RawDevelopSettings) {
        let name = Arc::from(Env::of_root(ctx).words::<RawDevelopWords>().load_step.as_str());
        self.apply(settings, name);
    }

    /// Shows raw `current` with its `settings`, the `original` Reset restores and its `demosaic`. The history goes on:
    /// showing a raw is no step. It starts over when `settings` are not the ones the workspace holds for the raw, as its
    /// steps would then restore settings the app has replaced.
    ///
    /// The raw shown before keeps its settings and demosaic in the filmstrip, and `current` is selected alone, except
    /// where an arrow key, an undo or a redo went to one of several selected raws: those stay selected.
    pub fn show_item(&mut self, current: usize, settings: RawDevelopSettings, original: RawDevelopSettings, demosaic: Option<Demosaic>) {
        let left = self.current;
        if current != left {
            // The app brings the settings of `current` itself: a drag it did not hear the end of leaves that one alone.
            let events = self.settle_gesture(Some(current));
            self.queued.extend(events);
        }
        let items = Arc::make_mut(&mut self.items);
        if let Some(slot) = items.get_mut(left) {
            *slot = Some(Arc::new(self.settings.clone()));
        }
        let mut held = false;
        if let Some(slot) = items.get_mut(current) {
            held = *slot.clone().unwrap_or_default() == settings;
            *slot = Some(Arc::new(settings.clone()));
        }
        if let Some(item) = self.filmstrip.get_mut(left) {
            item.demosaic = self.demosaic;
        }
        if let Some(item) = self.filmstrip.get_mut(current) {
            item.demosaic = demosaic;
        }
        if !held {
            self.gesture = None;
            self.history = EditHistory::new(&Develop { settings: settings.clone(), items: self.items.clone(), shown: current });
        }
        self.stored = settings.clone();
        self.settings = settings;
        self.original = original;
        self.demosaic = demosaic;
        self.current = current;
        self.selected = if self.stepping.take() == Some(current) {
            Selection::new(self.selected.items.clone(), Some(current), Some(current))
        } else {
            Selection::single(current)
        };
        self.diagnostic = None;
    }

    /// The filmstrip's tiles; their `settings` are the ones they came with ([`item_settings`](Self::item_settings) has
    /// them as edits left them), their `demosaic` the one now.
    pub fn filmstrip(&self) -> &[RawFilmItem] {
        &self.filmstrip
    }

    /// The settings of filmstrip raw `index` now: the shown raw's session, another raw's as the edits made with it
    /// selected left them. `None` past the filmstrip, or for a raw that came without settings and was not edited.
    pub fn item_settings(&self, index: usize) -> Option<&RawDevelopSettings> {
        if index == self.current && index < self.filmstrip.len() {
            return Some(&self.settings);
        }
        self.items.get(index).and_then(Option::as_deref)
    }

    /// The filmstrip raws selected, in filmstrip order: the shown one and the ones selected beside it. Empty without a
    /// filmstrip.
    pub fn selected(&self) -> Vec<usize> {
        let len = self.filmstrip.len();
        let mut selected: Vec<usize> = self.selected.items.iter().copied().chain([self.current]).filter(|index| *index < len).collect();
        selected.sort_unstable();
        selected.dedup();
        selected
    }

    /// Selects the filmstrip raws `indices` beside the shown one, which stays selected. A place past the filmstrip is
    /// refused and changes nothing.
    pub fn select(&mut self, indices: &[usize]) -> Result<(), String> {
        if let Some(bad) = indices.iter().find(|index| **index >= self.filmstrip.len()) {
            return Err(format!("no raw at place {bad} of the filmstrip"));
        }
        let mut items = vec![self.current];
        items.extend(indices.iter().copied().filter(|index| *index != self.current));
        self.selected = Selection::new(items, Some(self.current), Some(self.current));
        Ok(())
    }

    /// The raw the next (`forward`) or previous photo key shows, `None` at the end of the filmstrip's order. The filter
    /// and the sort decide the order; with several selected the key goes through those.
    fn step_photo(&mut self, forward: bool) -> Option<usize> {
        let order = self.browse.clone().unwrap_or_default().order(&self.filmstrip);
        let last = order.len().checked_sub(1)?;
        let to = match order.iter().position(|index| *index == self.current) {
            Some(at) if forward => (at + 1).min(last),
            Some(at) => at.saturating_sub(1),
            None if forward => 0,
            None => last,
        };
        let shown = filmstrip::key_target(&order, &self.selected, to, forward).filter(|index| *index != self.current)?;
        self.note_step(shown);
        Some(shown)
    }

    /// [`step_photo`](Self::step_photo) for a key: the focus stays where it is, so the photo's name is announced.
    fn key_step(&mut self, ctx: &Context, forward: bool) -> Option<Action> {
        if self.filmstrip.len() < 2 {
            return None;
        }
        let index = self.step_photo(forward)?;
        if let Some(item) = self.filmstrip.get(index) {
            announce(ctx, item.name.clone(), Politeness::Polite);
        }
        Some(Action::Show(index))
    }

    /// Notes that raw `picked` is asked for: one of several selected keeps them selected when it is shown.
    fn note_step(&mut self, picked: usize) {
        self.stepping = (self.selected.items.len() > 1 && self.selected.contains(&picked)).then_some(picked);
    }

    /// Navigation or a history step ends a drag just as a release would. An unsolicited host
    /// switch supplies its own settings for the destination, so exclude that raw.
    fn settle_gesture(&mut self, exclude: Option<usize>) -> Vec<RawDevelopEvent> {
        let Some(drag) = self.gesture.take() else { return Vec::new() };
        self.gesture_moved = true;
        self.finish_drag(drag, self.settings.clone(), exclude)
    }

    fn finish_drag(&mut self, drag: Drag, after: RawDevelopSettings, exclude: Option<usize>) -> Vec<RawDevelopEvent> {
        let was = if self.history.is_open() { self.develop_with(drag.start) } else { self.develop() };
        let mut events = Vec::new();
        for (mut indices, baseline) in drag.groups {
            indices.retain(|index| Some(*index) != exclude);
            events.extend(self.sync_with(indices, &baseline, &after));
        }
        self.settings = after;
        self.diagnostic = None;
        let now = self.develop();
        // If only the shown raw moved since the last command there is no peer change to
        // carry its release. Keep that movement independently undoable.
        let before = match drag.last_command {
            Some(start) if was == now => self.develop_with(start),
            _ => was,
        };
        self.history.record(&EditEvent::set(Mixed::Same(before), now, drag.name, None));
        events
    }

    /// Records the step `name` of a settings command, or of an edit that is no drag, which changed the workspace from
    /// `was`. During a drag, what the drag had changed on the shown raw until then is a step of its own before it, and the
    /// command's change is none of the drag's.
    fn command_ran(&mut self, was: Develop, name: Arc<str>, doc_key: Option<DocKey>) {
        if let Some(drag) = &self.gesture
            && self.history.is_open()
        {
            // The command may already have changed peer settings. Reconstruct the press from its pre-command snapshot.
            let start = self.develop_from(drag.start.clone(), was.items.clone());
            self.history.record(&EditEvent::set(Mixed::Same(start), was.clone(), drag.name.clone(), None));
        }
        if let Some(drag) = &mut self.gesture {
            drag.last_command = Some(self.settings.clone());
            carry_change(&was.settings, &self.settings, &mut drag.start);
            for (_, baseline) in &mut drag.groups {
                carry_change(&was.settings, &self.settings, baseline);
            }
        }
        self.history.record(&EditEvent::set(Mixed::Same(was), self.develop(), name, doc_key));
    }

    /// Ask for the new raw only after reporting the drag's other edits.
    fn ask_for(&mut self, index: usize) -> Vec<RawDevelopEvent> {
        let mut events = self.settle_gesture(None);
        events.push(RawDevelopEvent::Show(index));
        events
    }

    /// The raws selected beside the one shown.
    fn beside(&self) -> Vec<usize> {
        self.selected().into_iter().filter(|index| *index != self.current).collect()
    }

    /// The history's value now.
    fn develop(&self) -> Develop {
        self.develop_with(self.settings.clone())
    }

    /// The history's value with `settings` for the shown raw.
    fn develop_with(&self, settings: RawDevelopSettings) -> Develop {
        self.develop_from(settings, self.items.clone())
    }

    fn develop_from(&self, settings: RawDevelopSettings, mut items: Arc<ItemSettings>) -> Develop {
        if items.get(self.current).is_some_and(|held| held.as_deref() != Some(&settings))
            && let Some(slot) = Arc::make_mut(&mut items).get_mut(self.current)
        {
            *slot = Some(Arc::new(settings.clone()));
        }
        Develop { settings, items, shown: self.current }
    }

    /// Gives the other selected raws what changed from `before` to `after` in the shown raw's settings; each keeps its
    /// other settings. Reports each raw it changed.
    fn sync(&mut self, before: &RawDevelopSettings, after: &RawDevelopSettings) -> Vec<RawDevelopEvent> {
        self.sync_with(self.beside(), before, after)
    }

    /// [`sync`](Self::sync) with the raws `others`.
    fn sync_with(&mut self, others: Vec<usize>, before: &RawDevelopSettings, after: &RawDevelopSettings) -> Vec<RawDevelopEvent> {
        if before == after || others.is_empty() {
            return Vec::new();
        }
        let (Ok(old), Ok(new)) = (serde_json::to_value(before), serde_json::to_value(after)) else { return Vec::new() };
        let mut changed = Vec::new();
        for index in others {
            let base = self.items.get(index).cloned().flatten().unwrap_or_default();
            let Ok(mut merged) = serde_json::to_value(&*base) else { continue };
            merge_changes(&old, &new, &mut merged);
            let Ok(next) = serde_json::from_value::<RawDevelopSettings>(merged) else { continue };
            // The shown raw's curve passed its checks; this guards the merge.
            if next == *base || next.validate_changes(&base).is_err() {
                continue;
            }
            if let Some(slot) = Arc::make_mut(&mut self.items).get_mut(index) {
                *slot = Some(Arc::new(next));
                changed.push(index);
            }
        }
        changed.into_iter().map(|index| self.item_event(index)).collect()
    }

    /// Sets the demosaic of the shown raw and of the other selected raws, reporting each of those it changed.
    fn set_demosaic(&mut self, demosaic: Demosaic) -> Vec<RawDevelopEvent> {
        self.demosaic = Some(demosaic);
        if let Some(item) = self.filmstrip.get_mut(self.current) {
            item.demosaic = Some(demosaic);
        }
        let others = self.beside();
        let mut events = Vec::new();
        for index in others {
            if let Some(item) = self.filmstrip.get_mut(index)
                && item.demosaic != Some(demosaic)
            {
                item.demosaic = Some(demosaic);
                events.push(self.item_event(index));
            }
        }
        events
    }

    /// The report of filmstrip raw `index`'s settings and demosaic.
    fn item_event(&self, index: usize) -> RawDevelopEvent {
        let settings = self.settings_of(index);
        let demosaic = self.filmstrip.get(index).and_then(|item| item.demosaic);
        RawDevelopEvent::Item { index, settings: Box::new(settings), demosaic }
    }

    /// Gives the other raws the settings a history step holds: the ones that changed.
    fn restore_items(&mut self, items: Arc<ItemSettings>) -> Vec<usize> {
        // A raw without settings has the defaults: getting those by being shown is no change.
        let now = |held: &ItemSettings, index: usize| held.get(index).cloned().flatten().unwrap_or_default();
        let changed = (0..items.len()).filter(|index| *index != self.current && now(&items, *index) != now(&self.items, *index)).collect();
        self.items = items;
        changed
    }

    /// The title's subject: the shown raw's name with its place in the filmstrip, or with how many raws are selected.
    fn subject_label(&self, env: &Env, words: &RawDevelopWords) -> String {
        let Some(item) = self.filmstrip.get(self.current).filter(|_| self.filmstrip.len() > 1) else { return self.subject.clone() };
        let format = env.format();
        let count = format.integer(self.filmstrip.len() as u64);
        let selected = self.selected().len();
        if selected > 1 {
            words.title_selected.fill(&[("name", item.name.as_str()), ("k", format.integer(selected as u64).as_str()), ("count", count.as_str())])
        } else {
            words.title_place.fill(&[
                ("name", item.name.as_str()),
                ("n", format.integer(self.current as u64 + 1).as_str()),
                ("count", count.as_str()),
            ])
        }
    }

    /// Announces how many raws are selected, of how many, when either changed.
    fn announce_selection(&mut self, ctx: &Context, words: &RawDevelopWords) {
        let selected = self.selected().len();
        let counts = (selected, self.filmstrip.len());
        if counts == self.announced || self.filmstrip.len() < 2 {
            return;
        }
        self.announced = counts;
        let env = Env::of_root(ctx);
        let format = env.format();
        let text = words
            .selected_count
            .fill(&[("k", format.integer(selected as u64).as_str()), ("count", format.integer(self.filmstrip.len() as u64).as_str())]);
        announce(ctx, text, Politeness::Polite);
    }

    /// Adds `item` as the last tile of the filmstrip, for a raw that finished loading while the workspace is open.
    /// `save_input` is what the file names of Save Images read from it. The raw shown and the history stay.
    /// If there was no filmstrip, the shown raw becomes the first tile and is selected alone. Otherwise the selection stays.
    pub fn push_item(&mut self, item: RawFilmItem, save_input: NameInput) {
        let items = Arc::make_mut(&mut self.items);
        if self.filmstrip.is_empty() {
            let mut shown = RawFilmItem::new(self.subject.clone()).settings(self.opened.clone()).defaults(self.defaults.clone());
            shown.demosaic = self.demosaic;
            items.push(shown.settings.clone().map(Arc::new));
            self.filmstrip.push(shown);
            self.current = 0;
            self.selected = Selection::single(0);
        }
        self.save_inputs.resize(self.filmstrip.len(), None);
        self.save_inputs.push(Some(save_input));
        items.push(item.settings.clone().map(Arc::new));
        self.filmstrip.push(item);
    }

    /// Sets the picture of filmstrip tile `index` and whether the raw is edited.
    pub fn set_item_picture(&mut self, index: usize, picture: egui::load::SizedTexture, edited: bool) {
        if let Some(item) = self.filmstrip.get_mut(index) {
            item.picture = Some(picture);
            item.edited = edited;
        }
    }

    /// Shows `message` in the status line.
    pub fn status(&mut self, message: Option<Label>) {
        self.status = message;
    }

    /// Replaces the settings by `next` as one history step named `name`, and reports it. Nothing changes when `next`
    /// is the settings already.
    fn apply(&mut self, next: RawDevelopSettings, name: Arc<str>) -> bool {
        if next == self.settings {
            return false;
        }
        let event = EditEvent::set(Mixed::Same(self.settings.clone()), next.clone(), name.clone(), None);
        let was = self.develop();
        let items = self.sync(&was.settings, &next);
        self.settings = next;
        self.command_ran(was, name, None);
        self.queued.push(RawDevelopEvent::Settings(Box::new(event)));
        self.queued.extend(items);
        true
    }

    /// Takes in one edit event of the panel or the scope strip: records it and moves the settings to what it says. A
    /// finished edit changes the other selected raws too, in the same history step.
    fn take_edit(&mut self, event: EditEvent<RawDevelopSettings>, alt: bool, name: &Arc<str>, beside: &[usize]) -> Vec<RawDevelopEvent> {
        let mut items = Vec::new();
        match &event {
            EditEvent::Begin { id, label, doc_key, .. } => {
                let now = self.develop();
                self.gesture = Some(Drag {
                    start: self.settings.clone(),
                    last_command: None,
                    name: label.clone(),
                    groups: vec![(beside.to_vec(), self.settings.clone())],
                });
                self.history.record(&EditEvent::begin(*id, Mixed::Same(now), label.clone(), *doc_key));
            }
            EditEvent::Update { value, .. } => {
                self.diagnostic = alt.then(|| diagnostic_of(&self.settings, value)).flatten().or(self.diagnostic);
                self.settings = value.clone();
            }
            EditEvent::Set { before, after, label, doc_key, .. } => {
                let was = self.develop_with(before.same().cloned().unwrap_or_else(|| self.settings.clone()));
                items = self.sync(&was.settings, after);
                self.settings = after.clone();
                self.command_ran(was, label.clone(), *doc_key);
                self.diagnostic = None;
            }
            EditEvent::Commit { before, after, .. } => {
                if let Some(drag) = self.gesture.take() {
                    items = self.finish_drag(drag, after.clone(), None);
                } else {
                    let was = self.develop_with(before.same().cloned().unwrap_or_else(|| self.settings.clone()));
                    items = self.sync(&was.settings, after);
                    self.settings = after.clone();
                    self.command_ran(was, name.clone(), None);
                }
                self.diagnostic = None;
            }
            EditEvent::Cancel { id, reason, before, .. } => {
                self.gesture = None;
                if let Some(Mixed::Same(before)) = before {
                    self.settings = before.clone();
                }
                self.history.record(&EditEvent::cancel(*id, *reason, None));
                self.diagnostic = None;
            }
            _ => {}
        }
        let mut events = vec![RawDevelopEvent::Settings(Box::new(event))];
        events.extend(items);
        events
    }

    /// Steps the history and reports the step as a change of the settings named `name`.
    /// The other raws a step's edit changed step with it. A step made while another raw showed asks for that
    /// one, so the user sees what the step did. The report joins `events`, those the app has not handled yet: an earlier
    /// one of them that asks for a raw goes, as this step's settings are the ones of the raw shown now and the latest step says
    /// which raw to show.
    fn step(&mut self, step: Step, name: Arc<str>, events: &mut Vec<RawDevelopEvent>) {
        events.extend(self.settle_gesture(None));
        let before = self.settings.clone();
        let mut now = self.develop();
        // The value left behind stands for the same step the other way: it keeps the step's raw, not the one shown now.
        let entry = if step == Step::Undo { self.history.undo_value() } else { self.history.redo_value() };
        now.shown = entry.map_or(self.current, |entry| entry.shown);
        if !self.history.step(&mut now, step) {
            return;
        }
        events.retain(|event| !matches!(event, RawDevelopEvent::Show(_)));
        self.diagnostic = None;
        // A step can predate the tile on screen. Restore the late arrivals before
        // choosing the settings to display, including the original single-photo view.
        if now.items.is_empty() && !self.filmstrip.is_empty() {
            Arc::make_mut(&mut now.items).push(Some(Arc::new(now.settings.clone())));
        }
        if let Some(joined) = self.filmstrip.get(now.items.len()..).filter(|joined| !joined.is_empty()) {
            Arc::make_mut(&mut now.items).extend(joined.iter().map(|item| item.settings.clone().map(Arc::new)));
        }
        let current = now.items.get(self.current).map(|held| held.as_deref().cloned().unwrap_or_default());
        self.settings = current.unwrap_or(now.settings);
        let changed = self.restore_items(now.items);
        if changed.is_empty() || self.settings != before {
            events.push(RawDevelopEvent::Settings(Box::new(EditEvent::set(Mixed::Same(before), self.settings.clone(), name, None))));
        }
        events.extend(changed.into_iter().map(|index| self.item_event(index)));
        // A request to show a raw from before this step is gone; the one the step asks for keeps the raws selected, as
        // an arrow key does.
        self.stepping = None;

        if now.shown != self.current && now.shown < self.filmstrip.len() {
            self.note_step(now.shown);
            events.push(RawDevelopEvent::Show(now.shown));
        }
    }

    /// The result the button `finish` answers.
    fn result(&self, finish: RawFinish) -> RawDevelopResult {
        RawDevelopResult { finish, settings: self.settings.clone(), demosaic: self.demosaic, selected: self.selected() }
    }

    /// The part of the picture the preview shows, in document pixels, and the zoom (screen pixels per document
    /// pixel): what the develop renders. The whole picture until the first pass has settled the view.
    fn visible(&self) -> (PixelRect, f64) {
        let image = DocRect::new(0.0, 0.0, f64::from(self.size.width), f64::from(self.size.height));
        let part = if self.view.size().width > 0.0 { self.view.view().visible().intersect(image) } else { image };
        let rect = PixelRect::new(part.x0.floor() as i32, part.y0.floor() as i32, part.x1.ceil() as i32, part.y1.ceil() as i32);
        (rect, self.view.device_zoom())
    }

    /// Ends the gesture on the canvas, the active tool's or a momentary one's, through the host that runs it.
    fn end_gesture(&mut self, ctx: &Context, reason: CancelReason) {
        let Some(canvas) = self.canvas else { return };
        let size = [self.size.width, self.size.height];
        // These tools request no URLs, so the cancel response has nothing to open.
        match self.tool {
            RawTool::Hand => {
                let _ = FullWindowCanvas::cancel(ctx, canvas, None, reason);
            }
            RawTool::Zoom => {
                if let Some(zoom) = self.zoom_tool.as_mut() {
                    let _ = FullWindowCanvas::cancel(ctx, canvas, Some(zoom), reason);
                }
            }
            RawTool::Sampler => {
                let mut pass = self.sampler_tool.pass(&self.samplers, size);
                let _ = FullWindowCanvas::cancel(ctx, canvas, Some(&mut pass), reason);
            }
        }
    }

    /// Applies what the Color Sampler tool asked for to the points.
    fn take_sampler_events(&mut self) {
        let size = [self.size.width, self.size.height];
        for event in self.sampler_tool.take_events() {
            // A refused point (the eleventh, one off the picture) is the tool's toast, not a state change.
            let _ = match event {
                SamplerEvent::Add { at, .. } => self.samplers.add(at, size).map(|_| ()),
                SamplerEvent::Move { index, to, .. } => self.samplers.move_point(index, to, size),
                SamplerEvent::Remove { index, .. } => self.samplers.remove(index),
                _ => Ok(()),
            };
        }
    }

    /// Fills the scope's state from the saved slot on the first pass, with today's rules: samplers are never
    /// restored, the vectorscope starts off and the selected-region option is off without a selection.
    fn open_scope(&mut self, ctx: &Context, source: &dyn RawDevelopSource) {
        if self.scope.is_some() {
            return;
        }
        let saved: ScopeSettings = saved_value(ctx, &SCOPE_KEY);
        let mut settings = saved.clone();
        settings.vectorscope = false;
        settings.selected_region = settings.selected_region && source.has_selection();
        self.scope = Some(ScopePanelState { settings, range: None });
        self.scope_written = Some(saved);
    }

    /// Writes the scope's settings to the saved slot when they changed.
    fn save_scope(&mut self, ctx: &Context) {
        let Some(state) = &self.scope else { return };
        if self.scope_written.as_ref() != Some(&state.settings) {
            set_saved_value(ctx, &SCOPE_KEY, state.settings.clone());
            self.scope_written = Some(state.settings.clone());
        }
    }

    /// Runs Auto: the settings the source picks, as one step named `name`.
    fn run_auto(&mut self, source: &dyn RawDevelopSource, name: Arc<str>) {
        let next = source.auto(&self.settings);
        self.apply(next, name);
    }

    /// Sets the zoom the `view` field names: `"fit"` or a percent.
    fn set_view(&mut self, value: &serde_json::Value) -> Result<(), String> {
        match value {
            serde_json::Value::String(text) if text == "fit" => {
                self.view.apply(ViewCommands::FitOnScreen);
                Ok(())
            }
            serde_json::Value::Number(percent) => match percent.as_f64().filter(|p| p.is_finite() && *p > 0.0) {
                Some(percent) => {
                    self.view.set_device_zoom(percent / 100.0);
                    Ok(())
                }
                None => Err(FieldRefusal::Rejects(value).message("view")),
            },
            _ => Err(FieldRefusal::Rejects(value).message("view")),
        }
    }
}

/// The clipping overlay an Alt-drag of a tone control shows: Exposure and Whites the highlights, Blacks the shadows.
fn diagnostic_of(before: &RawDevelopSettings, after: &RawDevelopSettings) -> Option<ClippingDiagnostic> {
    if after.blacks != before.blacks {
        Some(ClippingDiagnostic::Shadows)
    } else if after.whites != before.whites || after.exposure != before.exposure {
        Some(ClippingDiagnostic::Highlights)
    } else {
        None
    }
}

/// Gives `target` what changed from `before` to `after`.
fn carry_change(before: &RawDevelopSettings, after: &RawDevelopSettings, target: &mut RawDevelopSettings) {
    if before == after {
        return;
    }
    let (Ok(old), Ok(new), Ok(mut merged)) = (serde_json::to_value(before), serde_json::to_value(after), serde_json::to_value(&*target)) else {
        return;
    };
    merge_changes(&old, &new, &mut merged);
    if let Ok(next) = serde_json::from_value(merged) {
        *target = next;
    }
}

/// `target` with what changed from `old` to `new`: one number at a time, so a slider, one band of the Color Mixer or one
/// part of a grading wheel changes alone; a point curve whole. Ported from texjer's filmstrip sync in photocraft#12273.
fn merge_changes(old: &serde_json::Value, new: &serde_json::Value, target: &mut serde_json::Value) {
    use serde_json::Value;
    if old == new {
        return;
    }
    match (old, new, &mut *target) {
        (Value::Object(old), Value::Object(new), Value::Object(target)) => {
            for (key, value) in new {
                if let (Some(was), Some(slot)) = (old.get(key), target.get_mut(key)) {
                    merge_changes(was, value, slot);
                }
            }
        }
        (Value::Array(old), Value::Array(new), Value::Array(target))
            if old.len() == new.len() && target.len() == new.len() && new.iter().chain(old.iter()).all(Value::is_number) =>
        {
            for ((was, value), slot) in old.iter().zip(new).zip(target.iter_mut()) {
                if was != value {
                    *slot = value.clone();
                }
            }
        }
        _ => *target = new.clone(),
    }
}

/// What a running batch of automation fields holds back until it succeeds.
#[derive(Default)]
struct Batch {
    /// A copy to announce.
    copied: bool,
    /// The options a Save Images started in the batch leaves for the next save, written once the batch succeeds.
    save_options: Option<SaveImagesOptions>,
}

/// What a batch of automation fields can change, kept so a refused batch puts it back.
struct Checkpoint {
    settings: RawDevelopSettings,
    items: Arc<ItemSettings>,
    history: EditHistory<Develop>,
    selected: Selection<usize>,
    stepping: Option<usize>,
    demosaic: Option<Demosaic>,
    demosaics: Vec<Option<Demosaic>>,
    /// Each tile's stars, label, reject and delete marks.
    marks: Vec<(u8, Option<RawLabel>, bool, bool)>,
    browse: Option<RawBrowse>,
    before: bool,
    view: FullWindowView,
    scope: Option<ScopePanelState>,
    copied: Option<Copied>,
    picking: Option<sync::Picking>,
    saving: Option<save_images::SaveWindow>,
    save_progress: Option<SaveProgress>,
    /// Whole, as a step takes back an earlier request to show a raw.
    queued: Vec<RawDevelopEvent>,
    gesture: Option<Drag>,
    gesture_moved: bool,
    requested: Option<RawFinish>,
    diagnostic: Option<ClippingDiagnostic>,
}

impl Checkpoint {
    fn of(w: &RawDevelopWorkspace) -> Self {
        Checkpoint {
            settings: w.settings.clone(),
            items: w.items.clone(),
            history: w.history.clone(),
            selected: w.selected.clone(),
            stepping: w.stepping,
            demosaic: w.demosaic,
            demosaics: w.filmstrip.iter().map(|item| item.demosaic).collect(),
            marks: w.filmstrip.iter().map(|item| (item.rating, item.label, item.rejected, item.delete)).collect(),
            browse: w.browse.clone(),
            before: w.before,
            view: w.view,
            scope: w.scope.clone(),
            copied: w.copied.clone(),
            picking: w.picking.clone(),
            saving: w.saving.clone(),
            save_progress: w.save_progress,
            queued: w.queued.clone(),
            gesture: w.gesture.clone(),
            gesture_moved: w.gesture_moved,
            requested: w.requested,
            diagnostic: w.diagnostic,
        }
    }

    fn restore(self, w: &mut RawDevelopWorkspace, ctx: &Context) {
        w.settings = self.settings;
        w.items = self.items;
        w.history = self.history;
        w.selected = self.selected;
        w.stepping = self.stepping;
        w.demosaic = self.demosaic;
        for (item, demosaic) in w.filmstrip.iter_mut().zip(self.demosaics) {
            item.demosaic = demosaic;
        }
        for (item, marks) in w.filmstrip.iter_mut().zip(self.marks) {
            (item.rating, item.label, item.rejected, item.delete) = marks;
        }
        // The batch may have saved the browse state: the old one is saved again.
        w.browse = self.browse;
        w.save_browse(ctx);
        w.before = self.before;
        w.view = self.view;
        // The batch wrote no saved scope, so only the state goes back.
        w.scope = self.scope;
        if w.copied != self.copied {
            set_run_value(ctx, &CLIPBOARD_KEY, self.copied.clone());
            w.copied = self.copied;
        }
        w.picking = self.picking;
        w.saving = self.saving;
        w.save_progress = self.save_progress;
        w.queued = self.queued;
        w.gesture = self.gesture;
        w.gesture_moved = self.gesture_moved;
        w.requested = self.requested;
        w.diagnostic = self.diagnostic;
    }
}

/// The boolean an action field asks for.
fn flag(field: &str, value: &serde_json::Value) -> Result<bool, String> {
    value.as_bool().ok_or_else(|| FieldRefusal::Rejects(value).message(field))
}

impl FullWindowWorkspace for RawDevelopWorkspace {
    type Source = dyn RawDevelopSource;
    type Event = RawDevelopEvent;
    type Result = RawDevelopResult;

    const KEY: &'static str = "filter.cameraRaw";

    fn show(&mut self, ui: &mut Ui, cx: WorkspaceCx<'_, Self::Source>) -> WorkspacePass<Self::Event, Self::Result> {
        let WorkspaceCx { source, revision, open, hold_ok, ok_waits, .. } = cx;
        let env = Env::of(ui);
        let words = env.words::<RawDevelopWords>();
        let common = env.words::<CommonWords>();
        let save_words = env.words::<SaveImagesWords>();
        let ctx = ui.ctx().clone();
        let alt = craft_ui::runtime::pointer::mods(&ctx).alt;
        if std::mem::take(&mut self.gesture_moved) {
            craft_ui::runtime::edit::cancel_all(&ctx, CancelReason::HostChanged);
        }
        self.open_scope(&ctx, source);
        self.read_slots(&ctx);
        let settings_states: Vec<(RawDevelopCommands, bool)> = SETTINGS_FIELDS
            .iter()
            .map(|(_, command)| (*command, self.settings_enabled(*command)))
            .chain(SAVE_COMMANDS.map(|command| (command, self.save_enabled(command))))
            .collect();
        self.open_browse(&ctx);

        let name = if self.target == RawTarget::OpenRaw { words.name.clone() } else { words.name_filter.clone() };
        let title: Label = FullWindowTitle::new(name).subject(self.subject_label(&env, &words)).zoom(self.view.zoom_percent()).label(&env);
        // A held OK files its answer for the app and keeps the workspace open until the app answers; the buttons that finish wait meanwhile.
        let finishing = |button: FooterButton| button.stays_open(hold_ok).enabled(!ok_waits);
        let mut plan =
            vec![(Footer::Finish(self.target.accept()), finishing(FooterButton::new(self.target_label(&words, &common), DialogRole::Accept)))];
        if self.target == RawTarget::OpenRaw {
            plan.push((Footer::Finish(RawFinish::Done), finishing(FooterButton::new(words.done.clone(), DialogRole::Other))));
        }
        plan.push((Footer::Save, FooterButton::new(words.save_settings.clone(), DialogRole::Other).stays_open(true)));
        plan.push((Footer::Load, FooterButton::new(words.load_settings.clone(), DialogRole::Other).stays_open(true)));
        plan.push((Footer::Cancel, FooterButton::new(common.cancel.clone(), DialogRole::Cancel)));
        let (kinds, buttons): (Vec<Footer>, Vec<FooterButton>) = plan.into_iter().unzip();

        let settings_hash_key = settings_hash(&[format!("{:?}", (&self.settings, self.demosaic)).as_bytes()]);
        let can_step = (self.history.can_undo() || self.history.is_open(), self.history.can_redo());
        let actions = RefCell::new(Vec::<Action>::new());

        // A filmstrip pick in this pass can change selection before the panel events are delivered.
        let beside = self.beside();
        let ws = RefCell::new(&mut *self);

        let shown = FullWindowDialog::new(title)
            // The OS title bar and its window buttons: the dialog's header draws no minimize, maximize or close, so an
            // inherited integrated frame (Windows) leaves a window that opens as large as the screen no way to shrink it.
            .own_window(WindowSpec::dialog().chrome(WindowChrome::Native))
            .remember(SaveKey::new("craft_imaging.raw_develop.window"))
            .opened(open)
            .command_scope(RawDevelopCommands::SCOPE)
            .buttons(buttons)
            .sides(|ui, _| {
                let mut guard = ws.borrow_mut();
                let w = &mut **guard;
                let settings = w.settings.clone();
                let demosaic = w.demosaic;
                let original = w.original.clone();
                let (before, floating_now) = (w.shows_before(), w.floating);
                let (at, has_selection) = (w.hover, source.has_selection());
                let (offers_save, save_on, progress) = (!w.save_formats.is_empty(), w.save_enabled(RawDevelopCommands::SaveImages), w.save_progress);
                FullWindowSide::new(words.settings.clone()).headerless().unscrolled().fill_rest().show(ui, |ui, _| {
                    Row::new().show(ui, |ui, _| {
                        if offers_save && save_images::save_button(ui, &save_words, save_on) {
                            actions.borrow_mut().push(Action::Save(RawDevelopCommands::SaveImages));
                        }
                        sync::settings_button(ui, &words);
                    });
                    if let Some(progress) = progress
                        && save_images::progress_row(ui, progress, &save_words)
                    {
                        actions.borrow_mut().push(Action::StopSaving);
                    }
                    let mut floating = floating_now;
                    if let Some(state) = w.scope.as_mut()
                        && !floating_now
                    {
                        let region = state.settings.selected_region;
                        let mut out = None;
                        source.scope(before, region, at, &mut |frame| {
                            let strip = RawScopeStrip::new(&mut *state, frame.as_ref(), Bind::given(settings.clone()))
                                .floating(Bind::bound(&mut floating))
                                .has_selection(has_selection)
                                .show(ui);
                            out = Some(strip);
                        });
                        // A source that shows no frame still gets its strip.
                        let strip = out.unwrap_or_else(|| {
                            RawScopeStrip::new(&mut *state, None, Bind::given(settings.clone()))
                                .floating(Bind::bound(&mut floating))
                                .has_selection(has_selection)
                                .show(ui)
                        });
                        actions.borrow_mut().extend(strip.edit.events.into_iter().map(|event| Action::Edit(Box::new(event))));
                    }
                    // Scroll only the controls so the docked histogram stays in view. The wheel and a trackpad scroll
                    // them and never move a value, focused or not (photocraft#23834).
                    let controls = Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
                        with_env(
                            ui,
                            |set| set.wheel = Some(WheelScope::Scroll),
                            |ui| {
                                let mut panel = RawDevelopPanel::new(Bind::given(settings.clone()).reset(original.clone()));
                                if let Some(demosaic) = demosaic {
                                    panel = panel.demosaic(demosaic);
                                }
                                panel.show(ui)
                            },
                        )
                    });
                    if let Some(out) = controls.inner {
                        let mut queued = actions.borrow_mut();
                        queued.extend(out.edit.events.into_iter().map(|event| Action::Edit(Box::new(event))));
                        if out.auto {
                            queued.push(Action::Auto);
                        }
                        if let Some(next) = out.demosaic {
                            queued.push(Action::Demosaic(next));
                        }
                    }
                    w.floating = floating;
                });
            })
            .show(ui, |ui, cx| {
                let mut guard = ws.borrow_mut();
                let w = &mut **guard;
                while let Some(step) = cx.take_step(can_step.0, can_step.1) {
                    w.end_gesture(&ctx, CancelReason::UndoDuringGesture);
                    actions.borrow_mut().push(Action::Step(step));
                }
                for (command, enabled) in &settings_states {
                    cx.publish(*command, CommandState::new().enabled(*enabled));
                }
                let mut view = w.view;
                while let Some((command, _)) = cx.take_command::<ViewCommands>() {
                    view.apply(command);
                }
                w.view = view;
                for (command, state) in w.command_states() {
                    cx.publish(command, state);
                }
                while let Some((command, fired)) = cx.take_command::<RawDevelopCommands>() {
                    if fired.phase == FirePhase::Press {
                        if let Some(mark) = RawDevelopWorkspace::mark_of(command) {
                            actions.borrow_mut().push(Action::Mark(mark));
                        }
                        w.run_browse(command);
                    }
                    match (command, fired.phase) {
                        (RawDevelopCommands::Before, FirePhase::Press) => w.held_before = true,
                        (RawDevelopCommands::Before, FirePhase::Release) => w.held_before = false,
                        (RawDevelopCommands::ShowBefore, FirePhase::Press) => w.before = !w.before,
                        (RawDevelopCommands::FullScreen, FirePhase::Press) => w.toggle_full_screen(ui),
                        (RawDevelopCommands::SamplerTool, FirePhase::Press) => {
                            w.end_gesture(&ctx, CancelReason::Removed);
                            w.tool = RawTool::Sampler;
                        }
                        (RawDevelopCommands::Hand, FirePhase::Press) => {
                            w.end_gesture(&ctx, CancelReason::Removed);
                            w.tool = RawTool::Hand;
                        }
                        (RawDevelopCommands::Zoom, FirePhase::Press) => {
                            w.end_gesture(&ctx, CancelReason::Removed);
                            w.tool = RawTool::Zoom;
                        }
                        (RawDevelopCommands::SelectAll, FirePhase::Press) if w.filmstrip.len() > 1 => {
                            let all: Vec<usize> = (0..w.filmstrip.len()).collect();
                            let _ = w.select(&all);
                        }
                        (RawDevelopCommands::NextPhoto | RawDevelopCommands::PreviousPhoto, FirePhase::Press) => {
                            actions.borrow_mut().extend(w.key_step(&ctx, command == RawDevelopCommands::NextPhoto));
                        }
                        (command, FirePhase::Press) if SETTINGS_FIELDS.iter().any(|(_, settings)| *settings == command) => {
                            actions.borrow_mut().push(Action::Settings(command));
                        }
                        (command, FirePhase::Press) if SAVE_COMMANDS.contains(&command) => {
                            actions.borrow_mut().push(Action::Save(command));
                        }
                        _ => {}
                    }
                }

                // One develop for each settings, demosaic, visible part and zoom: Before and a samplers change start none.
                // A develop still running for older settings runs on and shows; the newest settings' job is submitted
                // beside it, and the source decides whether it waits (`Coalesce`).
                let (visible, zoom) = w.visible();
                let key: preview::PreviewKey = (revision, settings_hash_key, format!("{visible:?}"), zoom.to_bits());
                let request = RawPreviewRequest::new(revision, w.settings.clone(), w.demosaic, visible, zoom);
                let status = cx.pending(key.clone(), || source.develop(&request)).clone();
                let kept_loading = match w.coalesce.kept(&key) {
                    Some((kept, kept_request)) => {
                        let kept_status = cx.pending(kept, || source.develop(&kept_request)).clone();
                        if let Pending::Ready(done) = &kept_status {
                            w.last_done = Some((done.timing, done.backend.clone()));
                        }
                        matches!(kept_status, Pending::Loading { .. })
                    }
                    None => false,
                };
                w.coalesce.settle(&key, &request, matches!(status, Pending::Loading { .. }), kept_loading);
                if let Pending::Ready(done) = &status {
                    w.last_done = Some((done.timing, done.backend.clone()));
                }
                let progress = FullWindowStatus::of(&status).progress();
                let note: Option<Label> = w.status.clone().or_else(|| {
                    w.last_done.as_ref().map(|(timing, backend)| {
                        let milliseconds = timing.as_millis().to_string();
                        match backend {
                            Some(backend) => {
                                Label::from(words.preview_ms_backend.fill(&[("n", milliseconds.as_str()), ("backend", backend.as_str())]))
                            }
                            None => Label::from(words.preview_ms.fill(&[("n", milliseconds.as_str())])),
                        }
                    })
                });

                let raster: &dyn RasterSource = if w.shows_before() { source.before() } else { source.after() };
                let state_settings = w.scope.as_ref().map(|state| state.settings.clone()).unwrap_or_default();
                let mode = state_settings.clipping_mode(w.diagnostic);
                let mode = (mode != ClippingMode::None).then_some(mode);
                let readouts = if w.samplers.points().is_empty() {
                    None
                } else {
                    let rev = settings_hash(&[&revision.to_le_bytes(), &settings_hash_key.to_le_bytes()]);
                    Some(preview::sampler_readouts(&w.samplers, source, w.shows_before(), rev, state_settings.lab_readouts, &mut w.sampler_cache))
                };
                let carried = w.sampler_tool.carried();
                let size = [w.size.width, w.size.height];
                let navigation = w.navigation;
                let checkerboard = w.checkerboard;
                let tool = w.tool;
                let show_strip = w.filmstrip.len() > 1;
                let items = w.filmstrip.clone();
                let browse = RefCell::new(w.browse.clone().unwrap_or_default());
                let order = browse.borrow().order(&items);
                let (vertical, grid_on) = {
                    let browse = browse.borrow();
                    (browse.orientation == StripOrientation::Vertical, show_strip && browse.grid)
                };
                let marks_on = w.target == RawTarget::OpenRaw && !items.is_empty();
                let offers_save = !w.save_formats.is_empty();
                let current = Cell::new(w.current);
                let selected = RefCell::new(w.selected.clone());
                let rated = RefCell::new(None::<(Vec<usize>, u8)>);
                let star_mark = Cell::new(None::<Mark>);
                let mut hover = None;
                let mut canvas_id = None;
                let mut nudge = None;
                // The filmstrip and the bar under it: its tiles in the sort's order, the filter's ones only.
                let strip = |ui: &mut Ui| {
                    let browse_now = browse.borrow().clone();
                    let mut at = current.get();
                    let mut selection = selected.borrow_mut();
                    let out = RawFilmstrip::new(&items, Bind::bound(&mut at))
                        .selected(&mut selection)
                        .order(&order)
                        .orientation(browse_now.orientation)
                        .shows(browse_now.show_names, browse_now.show_marks)
                        .save_rows(offers_save)
                        .show(ui);
                    current.set(at);
                    if let Some(found) = out.rated {
                        *rated.borrow_mut() = Some(found);
                    }
                    grid::browse_bar(ui, &words, &items, &mut browse.borrow_mut());
                };

                Stack::new().fill().command_scope(ScopeCommand::SCOPE).show(ui, |ui, scope_cx| {
                    while let Some((command, _)) = scope_cx.take_command::<ScopeCommand>() {
                        if let Some(state) = w.scope.as_mut() {
                            ScopePanel::run_command(state, command);
                        }
                    }
                    Row::new().fill().show(ui, |ui, _| {
                        if show_strip && vertical {
                            Stack::new().show(ui, |ui, _| strip(ui));
                        }
                        let mut body = Stack::new().fill();
                        if marks_on || (show_strip && !vertical) {
                            body = body.footer(|ui, _| {
                                if marks_on
                                    && (!grid_on || order.contains(&current.get()))
                                    && let Some(item) = items.get(current.get())
                                {
                                    Row::new().fill_width().align(craft_ui::layout::RowAlign::Center).show(ui, |ui, _| {
                                        if let Some(mark) = grid::star_bar(ui, &words, item) {
                                            star_mark.set(Some(mark));
                                        }
                                    });
                                }
                                if show_strip && !vertical {
                                    strip(ui);
                                }
                            });
                        }
                        body.show(ui, |ui, _| {
                            Row::new().fill_width().show(ui, |ui, _| {
                                let mut bar = FullWindowZoomBar::new(Bind::bound(&mut view)).progress(progress);
                                if let Some(note) = note.clone() {
                                    bar = bar.note(note);
                                }
                                bar.show(ui);
                                ToggleButton::command(RawDevelopCommands::ShowBefore).size(ControlSize::Sm).show(ui);
                            });
                            if show_strip && browse.borrow().filter_bar {
                                let mut held = browse.borrow_mut();
                                grid::filter_row(ui, &words, &items, &mut held.filter);
                            }
                            if let Some(readouts) = &readouts {
                                Row::new().show(ui, |ui, _| {
                                    for readout in readouts.iter() {
                                        let text = match readout.lab {
                                            Some([l, a, b]) => Label::from(words.sampler_readout_lab.fill(&[
                                                ("n", readout.number.to_string().as_str()),
                                                ("l", l.to_string().as_str()),
                                                ("a", a.to_string().as_str()),
                                                ("b", b.to_string().as_str()),
                                            ])),
                                            None => Label::from(words.sampler_readout.fill(&[
                                                ("n", readout.number.to_string().as_str()),
                                                ("r", readout.rgb[0].to_string().as_str()),
                                                ("g", readout.rgb[1].to_string().as_str()),
                                                ("b", readout.rgb[2].to_string().as_str()),
                                            ])),
                                        };
                                        Text::new(text).role(TypeRole::Caption).show(ui);
                                    }
                                });
                            }
                            let samplers = &w.samplers;
                            let clipping_label = words.clipping.clone();
                            let samplers_label = words.samplers.clone();
                            // The mask the source hands out is held for the pass; the overlay borrows it.
                            let clipping = mode.and_then(|mode| preview::clipping_state(source, mode).map(|held| (held, mode)));
                            let controls = move |ui: &mut Ui, rect: egui::Rect| {
                                if let Some((held, mode)) = &clipping {
                                    preview::clipping_overlay(clipping_label.clone(), held, *mode).show_at(ui, rect);
                                }
                                let marks = ColorSamplerMarks::new(samplers_label.clone(), samplers);
                                let marks = match carried {
                                    Some(carried) => marks.carried(carried),
                                    None => marks,
                                };
                                marks.show_at(ui, rect);
                            };
                            let canvas = FullWindowCanvas::new(Bind::bound(&mut view), raster).navigation(navigation).controls(controls);
                            let canvas = match checkerboard {
                                Some(checker) => canvas.checkerboard(checker),
                                None => canvas,
                            };
                            let canvas = if show_strip { canvas.takes_arrows() } else { canvas };
                            if grid_on {
                                let out = grid::grid_view(ui, &items, &order, current.get(), &mut selected.borrow_mut(), &mut browse.borrow_mut());
                                if let Some(index) = out.picked {
                                    current.set(index);
                                }
                                if out.rated.is_some() {
                                    *rated.borrow_mut() = out.rated;
                                }
                                return;
                            }
                            let out = match tool {
                                RawTool::Hand => canvas.show(ui),
                                RawTool::Zoom => {
                                    let zoom = w.zoom_tool.get_or_insert_with(|| ZoomTool::new(navigation));
                                    zoom.options = navigation;
                                    canvas.tool(zoom).show(ui)
                                }
                                RawTool::Sampler => {
                                    let mut pass = w.sampler_tool.pass(&w.samplers, size);
                                    canvas.tool(&mut pass).show(ui)
                                }
                            };
                            canvas_id = Some(out.response.id);
                            nudge = out.nudge;
                            hover = out.hover.map(|point| [point.x, point.y]);
                        });
                    });
                });
                w.view = view;
                w.canvas = canvas_id;
                w.hover = hover;
                w.take_sampler_events();
                // The canvas holds the arrows while it, or nothing, has the focus; its tools leave them.
                if let Some((direction, mods)) = nudge
                    && mods == craft_keymap::Mods::NONE
                    && direction.x != 0.0
                {
                    actions.borrow_mut().extend(w.key_step(&ctx, direction.x > 0.0));
                }
                w.browse = Some(browse.into_inner());
                w.selected = selected.into_inner();
                let picked = current.get();
                if picked != w.current && picked < w.filmstrip.len() {
                    w.note_step(picked);
                    actions.borrow_mut().push(Action::Show(picked));
                }
                if let Some(mark) = star_mark.get() {
                    actions.borrow_mut().push(Action::Mark(mark));
                }
                if let Some((keys, stars)) = rated.into_inner() {
                    actions.borrow_mut().push(Action::Rate(keys, stars));
                }

                // The floating scope is a child dialog of the workspace; it shows the same state the strip does.
                if w.floating {
                    let settings = w.settings.clone();
                    let (before, at, has_selection) = (w.shows_before(), w.hover, source.has_selection());
                    let mut floating = w.floating;
                    if let Some(state) = w.scope.as_mut() {
                        let region = state.settings.selected_region;
                        let mut out = None;
                        source.scope(before, region, at, &mut |frame| {
                            out = Some(
                                RawFloatingScope::new(&mut *state, frame.as_ref(), Bind::bound(&mut floating), Bind::given(settings.clone()))
                                    .has_selection(has_selection)
                                    .show(ui),
                            );
                        });
                        if let Some(float) = out {
                            actions.borrow_mut().extend(float.edit.events.into_iter().map(|event| Action::Edit(Box::new(event))));
                        }
                    }
                    w.floating = floating;
                }

                // The Synchronize or Copy Edit Settings window, over the workspace.
                let source_settings = w.settings.clone();
                let source_defaults = w.default_of(w.current);
                if let Some(picking) = w.picking.as_mut() {
                    match sync::show_picker(ui, picking, (&source_settings, &source_defaults), &words, &common) {
                        Some(sync::Picked::Accept(fields)) => {
                            actions.borrow_mut().push(Action::Picked(picking.purpose, fields));
                            w.picking = None;
                        }
                        Some(sync::Picked::Cancel) => w.picking = None,
                        None => {}
                    }
                }

                // The Save Options window, over the workspace.
                let first = w.targets().first().and_then(|index| w.save_inputs.get(*index)?.as_ref()).cloned();
                let formats = w.save_formats.clone();
                if let Some(window) = w.saving.as_mut() {
                    let view = save_images::SaveView { formats: &formats, first: first.as_ref(), running: w.save_progress.is_some() };
                    match save_images::show_window(ui, window, &view, &save_words, &common) {
                        Some(save_images::SaveOutcome::Save(options)) => {
                            actions.borrow_mut().push(Action::Saved(options));
                            w.saving = None;
                        }
                        Some(save_images::SaveOutcome::Cancel) => w.saving = None,
                        Some(save_images::SaveOutcome::ChooseFolder) => w.queued.push(RawDevelopEvent::ChooseSaveFolder),
                        None => {}
                    }
                }
            });

        let output = shown.output;
        let mut events = std::mem::take(&mut self.queued);
        for step in actions.borrow().iter().filter_map(|action| if let Action::Step(step) = action { Some(*step) } else { None }) {
            self.step(step, Arc::from(words.name.as_str()), &mut events);
        }
        let mut asked = None;
        for action in actions.into_inner() {
            match action {
                // The pass collected these edits before the history step finished the drag.
                Action::Edit(event) if self.gesture_moved && !matches!(*event, EditEvent::Set { .. }) => {}
                Action::Edit(event) => events.extend(self.take_edit(*event, alt, &Arc::from(words.name.as_str()), &beside)),
                Action::Demosaic(demosaic) => events.extend(self.set_demosaic(demosaic)),
                Action::Auto => self.run_auto(source, Arc::from(words.auto.as_str())),
                Action::Show(index) => asked = Some(index),
                Action::Settings(command) => self.run_settings(&ctx, command, &words),
                Action::Picked(purpose, fields) => self.take_picked(&ctx, purpose, fields, &words),
                Action::Save(command) => self.run_save(&ctx, command),
                Action::Saved(options) => self.start_save(&ctx, options, true),
                Action::StopSaving => events.push(RawDevelopEvent::StopSaving),
                Action::Mark(mark) => {
                    let targets = self.targets();
                    self.mark(mark, &targets);
                }
                Action::Rate(keys, stars) => self.mark(Mark::Rating(stars), &keys),
                Action::Step(_) => {}
            }
        }
        events.append(&mut self.queued);
        // Last, as the other events are about the raw still shown.
        if let Some(index) = asked {
            events.extend(self.ask_for(index));
        }
        // Queued fields and history steps can request a switch before later edits.
        // The host applies Settings to the photo on screen until it receives Show.
        let mut destination = None;
        events.retain(|event| {
            if let RawDevelopEvent::Show(index) = event {
                destination = Some(*index);
                return false;
            }
            true
        });
        if let Some(index) = destination {
            self.stepping = self.stepping.filter(|&step| step == index);
            events.push(RawDevelopEvent::Show(index));
        }
        self.save_scope(&ctx);
        self.save_browse(&ctx);
        self.announce_selection(&ctx, &words);

        let footer = output.picked.and_then(|index| kinds.get(index)).copied();
        match footer {
            Some(Footer::Save) => events.push(RawDevelopEvent::SaveSettings),
            Some(Footer::Load) => events.push(RawDevelopEvent::LoadSettings),
            _ => {}
        }
        let finish = match footer {
            Some(Footer::Finish(finish)) => finish,
            _ => self.target.accept(),
        };
        let (result, held) = match (self.requested.take(), hold_ok) {
            (Some(finish), true) => (None, Some(self.result(finish))),
            (Some(finish), false) => (Some(DialogResult::Ok(self.result(finish))), None),
            // Esc and Cancel close the workspace either way.
            (None, true) => (output.closed.map(|_| DialogResult::Cancel), matches!(footer, Some(Footer::Finish(_))).then(|| self.result(finish))),
            (None, false) => (output.result(|| self.result(finish)), None),
        };
        WorkspacePass::new(output.response, events).held(held).result(result).canvas(self.canvas)
    }

    fn closed(&mut self, ctx: &Context) {
        if let Some(viewport) = self.fullscreen_window.take() {
            act(ctx, viewport, WindowAction::SetFullscreen(false));
        }
    }

    fn json_fields(&self, source: &Self::Source) -> Option<serde_json::Value> {
        let mut fields = serde_fields(&self.settings)?;
        if let serde_json::Value::Object(map) = &mut fields {
            // `before` is the picture the preview shows (Show Before on or Y held), which the scope and readouts follow;
            // `showBefore` is the Show Before toggle alone.
            map.insert("before".to_owned(), serde_json::Value::Bool(self.shows_before()));
            map.insert("showBefore".to_owned(), serde_json::Value::Bool(self.before));
            map.insert("demosaic".to_owned(), serde_json::to_value(self.demosaic).unwrap_or(serde_json::Value::Null));
            let view = if self.view.is_fit() { serde_json::Value::from("fit") } else { serde_json::Value::from(self.view.zoom_percent()) };
            map.insert("view".to_owned(), view);
            let scope = self.scope.as_ref().map(|state| state.settings.clone()).unwrap_or_default();
            let lab = scope.lab_readouts;
            map.insert("scope".to_owned(), serde_json::to_value(scope).unwrap_or(serde_json::Value::Null));
            let read = |at: [f64; 2]| preview::readout_json(source, at, self.shows_before(), lab);
            map.insert("pointerReadout".to_owned(), self.hover.map_or(serde_json::Value::Null, read));
            map.insert("samplerReadouts".to_owned(), self.samplers.points().iter().copied().map(read).collect());
            if self.target == RawTarget::OpenRaw {
                let selected = self.selected();
                let photos = self.filmstrip.iter().enumerate().map(|(i, item)| {
                    serde_json::json!({
                        "name": item.name,
                        "shown": i == self.current,
                        "selected": selected.contains(&i),
                        "rating": item.rating,
                        "label": item.label,
                        "rejected": item.rejected,
                        "markedForDeletion": item.delete,
                    })
                });
                map.insert("photos".to_owned(), photos.collect());
                let browse = self.browse.clone().unwrap_or_default();
                map.insert("shownOrder".to_owned(), serde_json::to_value(browse.order(&self.filmstrip)).unwrap_or(serde_json::Value::Null));
                let mut value = serde_json::to_value(&browse).unwrap_or(serde_json::Value::Null);
                if let serde_json::Value::Object(fields) = &mut value {
                    fields.insert("filter".to_owned(), serde_json::to_value(&browse.filter).unwrap_or(serde_json::Value::Null));
                    let sorts = RawSortBy::ALL.into_iter().filter(|sort| sort.has_data(&self.filmstrip));
                    fields.insert("sorts".to_owned(), sorts.map(|sort| serde_json::to_value(sort).unwrap_or(serde_json::Value::Null)).collect());
                }
                map.insert("browse".to_owned(), value);
            }
            if !self.filmstrip.is_empty() {
                let selected = self.selected();
                let items: Vec<serde_json::Value> = self
                    .filmstrip
                    .iter()
                    .enumerate()
                    .map(|(index, item)| serde_json::json!({"name": item.name, "edited": item.edited, "selected": selected.contains(&index)}))
                    .collect();
                map.insert("filmstrip".to_owned(), serde_json::json!({"current": self.current, "selected": selected, "items": items}));
            }
            let menu: serde_json::Map<String, serde_json::Value> = SETTINGS_FIELDS
                .iter()
                .map(|(field, command)| ((*field).to_owned(), serde_json::Value::Bool(self.settings_enabled(*command))))
                .collect();
            map.insert("settingsMenu".to_owned(), serde_json::Value::Object(menu));
            let copied = self.copied.as_ref().map_or(serde_json::Value::Null, |copied| serde_json::Value::from(sync::group_names(&copied.fields)));
            map.insert("copiedGroups".to_owned(), copied);
            if !self.save_formats.is_empty() {
                map.insert("saveImages".to_owned(), self.save_fields());
            }
        }
        Some(fields)
    }

    fn set_json_field(&mut self, ctx: &Context, source: &Self::Source, field: &str, value: serde_json::Value) -> Result<(), String> {
        let words = Env::of_root(ctx).words::<RawDevelopWords>();
        // The reply describes the settings menu: a request before the first pass reads the slots it depends on.
        self.read_slots(ctx);
        match field {
            "auto" => {
                if flag(field, &value)? {
                    self.run_auto(source, Arc::from(words.auto.as_str()));
                }
                Ok(())
            }
            "undo" | "redo" => {
                if flag(field, &value)? {
                    let step = if field == "undo" { Step::Undo } else { Step::Redo };
                    self.end_gesture(ctx, CancelReason::UndoDuringGesture);
                    let mut queued = std::mem::take(&mut self.queued);
                    self.step(step, Arc::from(words.name.as_str()), &mut queued);
                    self.queued = queued;
                }
                Ok(())
            }
            "done" => {
                let on = flag(field, &value)?;
                if self.target != RawTarget::OpenRaw {
                    return Err(FieldRefusal::Inactive.message(field));
                }
                if on {
                    self.requested = Some(RawFinish::Done);
                }
                Ok(())
            }
            "saveSettings" | "loadSettings" => {
                if flag(field, &value)? {
                    self.queued.push(if field == "saveSettings" { RawDevelopEvent::SaveSettings } else { RawDevelopEvent::LoadSettings });
                }
                Ok(())
            }
            "before" | "showBefore" => {
                self.before = flag(field, &value)?;
                Ok(())
            }
            "demosaic" => {
                if self.demosaic.is_none() {
                    return Err(FieldRefusal::Inactive.message(field));
                }
                let demosaic = serde_json::from_value(value.clone()).map_err(|_| FieldRefusal::Rejects(&value).message(field))?;
                let events = self.set_demosaic(demosaic);
                self.queued.extend(events);
                Ok(())
            }
            "select" | "selectAll" | "show" | "showNext" | "showPrevious" if self.filmstrip.len() < 2 => Err(FieldRefusal::Inactive.message(field)),
            "select" => {
                let indices: Vec<usize> = read_json(&value).map_err(|_| FieldRefusal::Rejects(&value).message(field))?;
                self.select(&indices)
            }
            "selectAll" => {
                if flag(field, &value)? {
                    let all: Vec<usize> = (0..self.filmstrip.len()).collect();
                    self.select(&all)?;
                }
                Ok(())
            }
            "show" => {
                let index = whole_number::<usize>(&value).filter(|index| *index < self.filmstrip.len());
                let index = index.ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
                if index != self.current {
                    self.stepping = None;
                    let events = self.ask_for(index);
                    self.queued.extend(events);
                }
                Ok(())
            }
            "showNext" | "showPrevious" => {
                // Before the first pass the order is the saved one, not the default.
                self.open_browse(ctx);
                if flag(field, &value)?
                    && let Some(index) = self.step_photo(field == "showNext")
                {
                    let events = self.ask_for(index);
                    self.queued.extend(events);
                }
                Ok(())
            }
            "view" => self.set_view(&value),
            _ if SAVE_FIELDS.contains(&field) => self.set_save_field(ctx, field, value),
            _ if SETTINGS_FIELDS.iter().any(|(name, _)| *name == field) => {
                let command = SETTINGS_FIELDS.iter().find(|(name, _)| *name == field).map(|(_, command)| *command);
                match command {
                    Some(command) => self.set_settings_field(ctx, field, command, &value),
                    None => Err(FieldRefusal::Rejects(&value).message(field)),
                }
            }
            "photos" => {
                // The marks of every photo at once, by place, as `json_fields` reports them: a batch that fails puts
                // them back through this field.
                if self.target != RawTarget::OpenRaw {
                    return Err(FieldRefusal::Inactive.message(field));
                }
                let given = value
                    .as_array()
                    .filter(|given| given.len() == self.filmstrip.len())
                    .ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
                let mut next = self.filmstrip.clone();
                for (item, photo) in next.iter_mut().zip(given) {
                    let rating = photo.get("rating").and_then(whole_number::<u8>).filter(|n| *n <= 5);
                    let label = match photo.get("label") {
                        None | Some(serde_json::Value::Null) => Some(None),
                        Some(label) => serde_json::from_value::<RawLabel>(label.clone()).ok().map(Some),
                    };
                    let rejected = photo.get("rejected").and_then(serde_json::Value::as_bool);
                    let delete = photo.get("markedForDeletion").and_then(serde_json::Value::as_bool);
                    let (Some(rating), Some(label), Some(rejected), Some(delete)) = (rating, label, rejected, delete) else {
                        return Err(FieldRefusal::Rejects(&value).message(field));
                    };
                    (item.rating, item.label, item.rejected, item.delete) = (rating, label, rejected, delete);
                }
                self.filmstrip = next;
                Ok(())
            }
            "rating" => {
                let stars = whole_number::<u8>(&value).filter(|n| *n <= 5).ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
                self.set_marks(field, |item| item.rating = stars)
            }
            "label" => {
                let label = match &value {
                    serde_json::Value::Null => None,
                    _ => Some(serde_json::from_value::<RawLabel>(value.clone()).map_err(|_| FieldRefusal::Rejects(&value).message(field))?),
                };
                self.set_marks(field, |item| item.label = label)
            }
            "rejected" | "markedForDeletion" => {
                let on = flag(field, &value)?;
                let reject = field == "rejected";
                self.set_marks(field, |item| if reject { item.rejected = on } else { item.delete = on })
            }
            "browse" => {
                if self.target != RawTarget::OpenRaw {
                    return Err(FieldRefusal::Inactive.message(field));
                }
                // An update before the first pass merges into what was saved, not into the defaults.
                self.open_browse(ctx);
                // The fields given replace those of the browse state; the rest stay.
                let held = self.browse.clone().unwrap_or_default();
                let mut merged = serde_json::to_value(&held).unwrap_or(serde_json::Value::Null);
                let (serde_json::Value::Object(into), serde_json::Value::Object(given)) = (&mut merged, &value) else {
                    return Err(FieldRefusal::Rejects(&value).message(field));
                };
                into.extend(given.iter().filter(|(key, _)| key.as_str() != "filter").map(|(key, v)| (key.clone(), v.clone())));
                let mut next: RawBrowse = serde_json::from_value(merged).map_err(|_| FieldRefusal::Rejects(&value).message(field))?;
                next.filter = held.filter;
                next.filter_bar = held.filter_bar;
                if !next.grid_size.is_finite() {
                    return Err(FieldRefusal::Rejects(&value).message(field));
                }
                next.grid_size = next.grid_size.clamp(*grid::GRID_ZOOM.range().start(), *grid::GRID_ZOOM.range().end());
                if let Some(filter) = value.get("filter") {
                    next.filter = read_json(filter).map_err(|_| FieldRefusal::Rejects(&value).message(field))?;
                    next.filter.stars = next.filter.stars.min(5);
                }
                next.filter_bar = next.filter_bar || next.filter.is_set();
                self.browse = Some(next);
                self.save_browse(ctx);
                Ok(())
            }
            "scope" => {
                let settings: ScopeSettings = serde_json::from_value(value.clone()).map_err(|_| FieldRefusal::Rejects(&value).message(field))?;
                self.scope.get_or_insert_with(ScopePanelState::default).settings = settings;
                // In a batch the saved slot is written once the batch succeeds.
                if self.batch.is_none() {
                    self.save_scope(ctx);
                }
                Ok(())
            }
            _ => {
                let mut next = self.settings.clone();
                set_serde_field(&mut next, field, value)?;
                next.validate_changes(&self.settings)?;
                // The step is named as the panel names the row that edits the field; a field no one row edits takes
                // the workspace's name.
                let name: Arc<str> = Arc::from(controls::field_word(&words, field).unwrap_or(&words.name).as_str());
                self.apply(next, name);
                Ok(())
            }
        }
    }

    fn set_json_fields(&mut self, ctx: &Context, source: &Self::Source, fields: &[(String, serde_json::Value)]) -> Result<(), String> {
        // An edit with several raws selected, a settings command and a step change more than their own field, so a
        // refused batch puts the whole state back rather than replaying the fields (which would sync old values onto
        // the selection).
        // The browse state read first, so the checkpoint holds what a browse field would merge into.
        self.open_browse(ctx);
        let checkpoint = Checkpoint::of(self);
        self.batch = Some(Batch::default());
        for (field, value) in fields {
            if let Err(refusal) = self.set_json_field(ctx, source, field, value.clone()) {
                self.batch = None;
                checkpoint.restore(self, ctx);
                return Err(refusal);
            }
        }
        let batch = self.batch.take().unwrap_or_default();
        self.save_scope(ctx);
        if let Some(options) = batch.save_options {
            set_saved_value(ctx, &SAVE_OPTIONS_KEY, Some(options));
        }
        if batch.copied {
            let words = Env::of_root(ctx).words::<RawDevelopWords>();
            announce(ctx, words.copied.as_str().to_owned(), Politeness::Polite);
        }
        Ok(())
    }

    fn confirm(&mut self, ctx: &Context, source: &Self::Source) -> Option<Self::Result> {
        let _ = (ctx, source);
        // A curve passes as stored or as the shown raw opened with it (Reset to Open after an edit reached it beside
        // another raw), so an older curve stays confirmable.
        let opened = self.opened_of(self.current);
        if self.settings.validate_changes(&self.stored).is_err() {
            self.settings.validate_changes(&opened).ok()?;
        }
        Some(self.result(self.target.accept()))
    }
}

/// The Save Images commands, in the Save Image submenu's order.
const SAVE_COMMANDS: [RawDevelopCommands; 3] = [RawDevelopCommands::SaveImages, RawDevelopCommands::SaveAsDng, RawDevelopCommands::SaveAsJpeg];

/// The automation fields of Save Images: `saveImages` opens the Save Options window, `saveOptions` sets what it shows
/// (a part of the options object), `saveImagesSave` and `saveImagesCancel` are its buttons, `saveAsDng` and
/// `saveAsJpeg` save at once, `stopSaving` stops a running save.
const SAVE_FIELDS: [&str; 7] = ["saveImages", "saveOptions", "saveImagesSave", "saveImagesCancel", "saveAsDng", "saveAsJpeg", "stopSaving"];

/// The settings commands with the automation field that runs each, in the settings menu's order.
const SETTINGS_FIELDS: [(&str, RawDevelopCommands); 7] = [
    ("resetToOpen", RawDevelopCommands::ResetToOpen),
    ("resetToDefault", RawDevelopCommands::ResetToDefault),
    ("applyPrevious", RawDevelopCommands::ApplyPrevious),
    ("syncSettings", RawDevelopCommands::SyncSettings),
    ("copySettings", RawDevelopCommands::CopySettings),
    ("copySelectedSettings", RawDevelopCommands::CopySelectedSettings),
    ("pasteSettings", RawDevelopCommands::PasteSettings),
];

impl RawDevelopWorkspace {
    /// Keeps `settings` as the ones Apply Previous Settings applies, across later opens and runs: the app calls it once a
    /// raw has opened, or finished with Done, with that raw's settings.
    pub fn remember_previous(ctx: &Context, settings: &RawDevelopSettings) {
        set_saved_value(ctx, &PREVIOUS_KEY, Some(settings.clone()));
    }

    /// Reads the settings Apply Previous applies and the copied ones from their slots.
    fn read_slots(&mut self, ctx: &Context) {
        self.previous = saved_value::<Option<RawDevelopSettings>>(ctx, &PREVIOUS_KEY);
        self.copied = run_value::<Option<Copied>>(ctx, &CLIPBOARD_KEY);
    }

    /// The raws the settings menu acts on: the selected ones, or the one shown without a filmstrip.
    fn settings_targets(&self) -> Vec<usize> {
        if self.filmstrip.is_empty() { vec![self.current] } else { self.selected() }
    }

    /// The settings of raw `index` now.
    fn settings_of(&self, index: usize) -> RawDevelopSettings {
        if index == self.current {
            return self.settings.clone();
        }
        self.items.get(index).and_then(Option::as_deref).cloned().unwrap_or_default()
    }

    /// The settings raw `index` had when the window opened: its tile's, or the workspace's without a filmstrip.
    fn opened_of(&self, index: usize) -> RawDevelopSettings {
        match self.filmstrip.get(index) {
            Some(item) => item.settings.clone().unwrap_or_default(),
            None => self.opened.clone(),
        }
    }

    /// The default settings of raw `index`: its tile's, or the workspace's without a filmstrip.
    fn default_of(&self, index: usize) -> RawDevelopSettings {
        match self.filmstrip.get(index) {
            Some(item) => item.defaults.clone().unwrap_or_default(),
            None => self.defaults.clone(),
        }
    }

    /// What `next` gives each of `targets`: the raws it changes, and those it would give settings that fail their checks
    /// against the raw's own (a copied one-point curve), which it leaves alone.
    /// With `checked` off the new settings are the raw's own (Reset to Open's snapshot, a legacy curve included) and
    /// are not checked.
    fn plan_for(&self, targets: Vec<usize>, checked: bool, next: impl Fn(usize, &RawDevelopSettings) -> Option<RawDevelopSettings>) -> Plan {
        let mut plan = Plan::default();
        for index in targets {
            let now = self.settings_of(index);
            let Some(next) = next(index, &now).filter(|next| *next != now) else { continue };
            match next.validate_changes(&now) {
                Err(refusal) if checked => plan.refused.push((index, refusal)),
                _ => plan.changes.push((index, next)),
            }
        }
        plan
    }

    /// What `command` (Reset to Open, Reset to Default, Apply Previous Settings or Paste Edit Settings) gives each
    /// selected raw.
    fn planned(&self, command: RawDevelopCommands) -> Plan {
        self.plan_for(self.settings_targets(), command != RawDevelopCommands::ResetToOpen, |index, now| match command {
            RawDevelopCommands::ResetToOpen => Some(self.opened_of(index)),
            RawDevelopCommands::ResetToDefault => Some(self.default_of(index)),
            RawDevelopCommands::ApplyPrevious => self.previous.clone(),
            RawDevelopCommands::PasteSettings => self.copied.as_ref().map(|copied| sync::copy_fields(&copied.settings, now, &copied.fields)),
            _ => None,
        })
    }

    /// What Synchronize gives each other selected raw: the shown raw's `fields`.
    fn sync_plan(&self, fields: &sync::Fields) -> Plan {
        let others = self.settings_targets().into_iter().filter(|index| *index != self.current).collect();
        self.plan_for(others, true, |_, now| Some(sync::copy_fields(&self.settings, now, fields)))
    }

    /// Gives each raw of `changes` its settings as one history step named `name`, and reports each. Nothing changes,
    /// and no step is recorded, when `changes` is empty.
    fn apply_changes(&mut self, changes: Vec<(usize, RawDevelopSettings)>, name: Arc<str>) -> bool {
        if changes.is_empty() {
            return false;
        }
        let was = self.develop();
        let mut others = Vec::new();
        for (index, next) in changes {
            if index == self.current {
                self.settings = next;
            } else if let Some(slot) = Arc::make_mut(&mut self.items).get_mut(index) {
                *slot = Some(Arc::new(next));
                others.push(index);
            }
        }
        self.diagnostic = None;
        let before = was.settings.clone();
        self.command_ran(was, name.clone(), None);
        if self.settings != before {
            self.queued.push(RawDevelopEvent::Settings(Box::new(EditEvent::set(Mixed::Same(before), self.settings.clone(), name, None))));
        }
        let reports: Vec<RawDevelopEvent> = others.into_iter().map(|index| self.item_event(index)).collect();
        self.queued.extend(reports);
        true
    }

    /// Whether the settings menu's row of `command` would do something now.
    fn settings_enabled(&self, command: RawDevelopCommands) -> bool {
        match command {
            RawDevelopCommands::SyncSettings => self.settings_targets().len() > 1,
            // 7: Paste with a copy that changes no selected raw has nothing to do either.
            RawDevelopCommands::PasteSettings
            | RawDevelopCommands::ResetToOpen
            | RawDevelopCommands::ResetToDefault
            | RawDevelopCommands::ApplyPrevious => !self.planned(command).changes.is_empty(),
            _ => true,
        }
    }

    /// Copies the shown raw's `fields` for Paste Edit Settings, and announces it.
    fn copy(&mut self, ctx: &Context, fields: sync::Fields, words: &RawDevelopWords) {
        let copied = Copied { settings: self.settings.clone(), fields };
        set_run_value(ctx, &CLIPBOARD_KEY, Some(copied.clone()));
        self.copied = Some(copied);
        match self.batch.as_mut() {
            // In a batch the copy is announced once the batch succeeds.
            Some(batch) => batch.copied = true,
            None => announce(ctx, words.copied.as_str().to_owned(), Politeness::Polite),
        }
    }

    /// Runs the settings command `command`: the windows open, the copies copy and the rest change the selected raws.
    fn run_settings(&mut self, ctx: &Context, command: RawDevelopCommands, words: &RawDevelopWords) {
        if !self.settings_enabled(command) {
            return;
        }
        let name = match command {
            RawDevelopCommands::SyncSettings => {
                self.picking = Some(sync::Picking::new(sync::Purpose::Sync));
                return;
            }
            RawDevelopCommands::CopySelectedSettings => {
                self.picking = Some(sync::Picking::new(sync::Purpose::Copy));
                return;
            }
            RawDevelopCommands::CopySettings => {
                self.copy(ctx, sync::all_fields(), words);
                return;
            }
            RawDevelopCommands::ResetToOpen => &words.reset_to_open,
            RawDevelopCommands::ResetToDefault => &words.reset_to_default,
            RawDevelopCommands::ApplyPrevious => &words.apply_previous,
            RawDevelopCommands::PasteSettings => &words.paste_settings,
            _ => return,
        };
        let plan = self.planned(command);
        self.apply_changes(plan.changes, Arc::from(name.as_str()));
    }

    /// Acts on the Synchronize or Copy Edit Settings window's OK or Copy.
    fn take_picked(&mut self, ctx: &Context, purpose: sync::Purpose, fields: sync::Fields, words: &RawDevelopWords) {
        match purpose {
            sync::Purpose::Sync => {
                let plan = self.sync_plan(&fields);
                let selected = self.settings_targets();
                self.apply_changes(plan.changes, Arc::from(words.sync_title.as_str()));
                if let Some(drag) = &mut self.gesture {
                    drag.synced(&selected, &self.settings, &fields);
                }
            }
            sync::Purpose::Copy => self.copy(ctx, fields, words),
        }
    }

    /// The automation field `field` of the settings menu: `value` is `true`, or the settings groups for
    /// `copySettings` and `syncSettings`.
    fn set_settings_field(&mut self, ctx: &Context, field: &str, command: RawDevelopCommands, value: &serde_json::Value) -> Result<(), String> {
        let words = Env::of_root(ctx).words::<RawDevelopWords>();
        self.read_slots(ctx);
        match command {
            RawDevelopCommands::CopySettings | RawDevelopCommands::CopySelectedSettings => {
                let fields = sync::requested_fields(field, value)?;
                self.copy(ctx, fields, &words);
            }
            RawDevelopCommands::SyncSettings => {
                let fields = sync::requested_fields(field, value)?;
                if self.settings_targets().len() < 2 {
                    return Err(format!("{field} needs two or more selected raws"));
                }
                refuse_invalid(field, &self.sync_plan(&fields))?;
                self.take_picked(ctx, sync::Purpose::Sync, fields, &words);
            }
            _ => {
                if !flag(field, value)? {
                    return Ok(());
                }
                match command {
                    RawDevelopCommands::ApplyPrevious if self.previous.is_none() => {
                        return Err(format!("{field}: no raw has been opened yet, so there are no previous settings"));
                    }
                    RawDevelopCommands::PasteSettings if self.copied.is_none() => return Err(format!("{field}: no settings have been copied")),
                    _ => {
                        refuse_invalid(field, &self.planned(command))?;
                        self.run_settings(ctx, command, &words);
                    }
                }
            }
        }
        Ok(())
    }

    /// The options the next Save Options window starts from: those the last save used, Begin Numbering moved on.
    fn remembered_options(ctx: &Context) -> SaveImagesOptions {
        saved_value::<Option<SaveImagesOptions>>(ctx, &SAVE_OPTIONS_KEY).unwrap_or_default()
    }

    /// Whether the Save Images command `command` can run now: the app writes its format and no save is running.
    fn save_enabled(&self, command: RawDevelopCommands) -> bool {
        if self.save_formats.is_empty() || self.save_progress.is_some() {
            return false;
        }
        match command {
            RawDevelopCommands::SaveAsDng => self.save_formats.contains(&SaveFormat::Dng),
            RawDevelopCommands::SaveAsJpeg => self.save_formats.contains(&SaveFormat::Jpeg),
            _ => true,
        }
    }

    /// Runs a Save Images command: Save Image… opens the window, the presets save at once.
    fn run_save(&mut self, ctx: &Context, command: RawDevelopCommands) {
        if !self.save_enabled(command) {
            return;
        }
        let remembered = Self::remembered_options(ctx);
        match command {
            RawDevelopCommands::SaveAsDng => self.start_save(ctx, remembered.with_preset(SavePreset::SaveAsDng), false),
            RawDevelopCommands::SaveAsJpeg => self.start_save(ctx, remembered.with_preset(SavePreset::SaveAsJpeg), false),
            _ => self.saving = Some(save_images::SaveWindow { draft: remembered }),
        }
    }

    /// Reports a save of the selected raws with `options` and remembers what the next save starts from: the options
    /// themselves when they come from the window (`keep`), else the remembered ones; Begin Numbering moves on either way.
    fn start_save(&mut self, ctx: &Context, options: SaveImagesOptions, keep: bool) {
        // One save at a time: a second one would move Begin Numbering on again and replace the first one's progress.
        if self.save_progress.is_some() {
            return;
        }
        let raws = self.targets();
        let base = if keep { options.clone() } else { Self::remembered_options(ctx) };
        let next = base.after_save(raws.len());
        // In a batch of automation fields the saved slot is written once the batch succeeds.
        match self.batch.as_mut() {
            Some(batch) => batch.save_options = Some(next),
            None => set_saved_value(ctx, &SAVE_OPTIONS_KEY, Some(next)),
        }
        self.save_progress = Some(SaveProgress::new(0, raws.len()));
        self.queued.push(RawDevelopEvent::SaveImages { raws, options: Box::new(options) });
    }

    /// Sets the folder of Save in New Location: the app's answer to [`RawDevelopEvent::ChooseSaveFolder`].
    pub fn set_save_folder(&mut self, folder: impl Into<String>) {
        if let Some(window) = self.saving.as_mut() {
            window.draft.folder = folder.into();
            window.draft.destination = SaveDestination::NewLocation;
            window.draft.preset = SavePreset::Custom;
        }
    }

    /// Shows how far the running Save Images has got; `None` once it has ended.
    pub fn set_save_progress(&mut self, progress: Option<SaveProgress>) {
        self.save_progress = progress;
    }

    /// Ends the running Save Images: `message` (how many files were written, which failed) shows in the status line and
    /// is announced.
    pub fn save_ended(&mut self, ctx: &Context, message: Label) {
        self.save_progress = None;
        announce(ctx, message.as_str().to_owned(), Politeness::Polite);
        self.status = Some(message);
    }

    /// The `saveImages` reply: whether the window is open, the options it shows, the formats the app writes, the
    /// Example line, the running save and whether a save can start.
    fn save_fields(&self) -> serde_json::Value {
        let options = self.saving.as_ref().map(|window| window.draft.clone());
        let first = self.targets().first().and_then(|index| self.save_inputs.get(*index)?.as_ref()).cloned();
        let progress = self.save_progress.map_or(serde_json::Value::Null, |p| serde_json::json!({"done": p.done, "count": p.count}));
        serde_json::json!({
            "windowOpen": self.saving.is_some(),
            "options": options.as_ref().map_or(serde_json::Value::Null, |o| serde_json::to_value(o).unwrap_or(serde_json::Value::Null)),
            "example": options.as_ref().zip(first.as_ref()).map(|(o, first)| o.example(first)),
            "formats": self.save_formats.iter().map(|format| format.id()).collect::<Vec<_>>(),
            "progress": progress,
            "enabled": SAVE_COMMANDS.iter().any(|command| self.save_enabled(*command)),
        })
    }

    /// An automation field of Save Images ([`SAVE_FIELDS`]).
    fn set_save_field(&mut self, ctx: &Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        if self.save_formats.is_empty() {
            return Err(FieldRefusal::Inactive.message(field));
        }
        match field {
            "saveOptions" => {
                let window = self.saving.as_mut().ok_or_else(|| format!("{field}: the Save Options window is not open; send saveImages first"))?;
                let mut merged = serde_json::to_value(&window.draft).map_err(|e| e.to_string())?;
                let (serde_json::Value::Object(target), serde_json::Value::Object(changes)) = (&mut merged, &value) else {
                    return Err(FieldRefusal::Rejects(&value).message(field));
                };
                for (key, change) in changes {
                    target.insert(key.clone(), change.clone());
                }
                let next: SaveImagesOptions = read_json(&merged).map_err(|e| format!("{field}: {e}"))?;
                // A preset picks its format, so the writer is checked on the options the preset gives.
                let next = if changes.contains_key("preset") {
                    next.clone().with_preset(next.preset)
                } else {
                    SaveImagesOptions { preset: SavePreset::Custom, ..next }
                };
                if !self.save_formats.contains(&next.format) {
                    return Err(format!("{field}: there is no writer for {} files yet", next.format.id()));
                }
                window.draft = next;
                Ok(())
            }
            "stopSaving" => {
                if flag(field, &value)? {
                    if self.save_progress.is_none() {
                        return Err(format!("{field}: no save is running"));
                    }
                    self.queued.push(RawDevelopEvent::StopSaving);
                }
                Ok(())
            }
            "saveImagesCancel" => {
                if flag(field, &value)? {
                    self.saving.take().ok_or_else(|| format!("{field}: the Save Options window is not open"))?;
                }
                Ok(())
            }
            "saveImagesSave" => {
                if !flag(field, &value)? {
                    return Ok(());
                }
                let window = self.saving.as_ref().ok_or_else(|| format!("{field}: the Save Options window is not open; send saveImages first"))?;
                if self.save_progress.is_some() {
                    return Err(format!("{field}: a save is still running"));
                }
                if let Some(problem) = window.draft.problem() {
                    return Err(format!("{field}: {problem}"));
                }
                if !self.save_formats.contains(&window.draft.format) {
                    return Err(format!("{field}: there is no writer for {} files yet", window.draft.format.id()));
                }
                let options = window.draft.clone();
                self.saving = None;
                self.start_save(ctx, options, true);
                Ok(())
            }
            _ => {
                if !flag(field, &value)? {
                    return Ok(());
                }
                let command = match field {
                    "saveAsDng" => RawDevelopCommands::SaveAsDng,
                    "saveAsJpeg" => RawDevelopCommands::SaveAsJpeg,
                    _ => RawDevelopCommands::SaveImages,
                };
                if !self.save_enabled(command) {
                    return Err(if self.save_progress.is_some() {
                        format!("{field}: a save is still running")
                    } else {
                        format!("{field}: there is no writer for this format yet")
                    });
                }
                self.run_save(ctx, command);
                Ok(())
            }
        }
    }

    /// The label of the default footer button: OK for a filter, Open for raws being opened.
    fn target_label(&self, words: &RawDevelopWords, common: &CommonWords) -> Label {
        match self.target {
            RawTarget::OpenRaw => words.open.clone(),
            RawTarget::Filter | RawTarget::SmartFilter => common.ok.clone(),
        }
    }
}
