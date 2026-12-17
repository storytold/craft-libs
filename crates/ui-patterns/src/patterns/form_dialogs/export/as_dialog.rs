//! `ExportAsDialog`: File, Export, Export As. The settings are on the left (the format, its options, metadata, colour
//! profile and image size); the preview with the size estimate is on the right. The dialog never encodes: it
//! reports the revision of the settings it wants a preview for and shows the answer the app gives back.

use super::{
    ExportAsResult, ExportAsset, ExportAssetOutput, ExportFormat, ExportFormatDefaults, ExportMetadata, ExportOptions, ExportPreview, ExportProfile,
    ExportSize, ExportWords, Revisions, ScaleRow, ScaleSize, SizeEstimate, export_file_name, size_error_label,
};
use crate::buttons::{Button, IconButton};
use crate::contract::clicked;
use crate::contract::overlay::SizeLimits;
use crate::dialog::{DialogId, DialogResult, DialogStack, FieldRefusal, HeldOk, StackDialog, dialog_id, serde_fields, set_serde_field};
use crate::patterns::form_dialogs::form::{read_bind, write_bind};
use crate::patterns::presets::{
    GroupPath, NameCheck, NamedPresetEvent, NamedPresetRow, PickerField, PresetFns, PresetLibrary, PresetPicker, PresetRow, PresetSource, PresetState,
};
use crate::runtime::requests::{HostAnswer, PathFilter, PathKind, PathRequest};
use crate::text::TextField;
use craft_behavior::IconId;

use crate::choice::{Checkbox, Radio, RadioGroup};
use crate::contract::{Bind, Entry, NoValue, Outcome, Props as _, Remember as _, SaveKey, Scroll, Show as _, ShowContainer as _, Sizing};

use crate::display::{Shade, Text};

use crate::form::{Field, FieldGroup, SliderField, SliderFieldLayout};

use crate::layout_components::{Row, Stack};

use crate::patterns::form_dialogs::{
    EXPORT_MAX_SCALE, FormDialog, FormOutput, HostRequests, LinkedSize, MAX_DOCUMENT_SIDE, PreviewPane, PreviewRequest, PreviewState, PreviewView,
    Resample, ResetFooter, ResetPick, SizeError, SizingWords, resize_from_scale_up_to,
};
use crate::pickers::Select;
use crate::runtime::env::{Env, Label, UnitKind, Units};

use crate::runtime::overlay::CloseReason;
use crate::sections::Section;
use crate::style::TypeRole;
use crate::text::{NumberField, NumberPick};
use crate::value_drag::TrackPress;

use craft_behavior::{Mixed, PixelSize};

use craft_theme::variant::Tone;
use egui::{Response, Ui};

use std::cell::RefCell;
use std::path::PathBuf;

/// Scale's preset list, in percent, as measured in the reference application. Any other value, with decimals, can be
/// typed.
const SCALE_PRESETS: [f64; 12] = [10.0, 25.0, 33.0, 50.0, 75.0, 100.0, 125.0, 150.0, 200.0, 300.0, 400.0, 500.0];
/// Percent.
const PERCENT: f64 = 100.0;

/// The greatest Scale for `source`: [`EXPORT_MAX_SCALE`], or less when the pixel limit comes first (5000 percent of a
/// 10000 pixel side is 500000 pixels; the limit is 300000). A typed value above it is held to it, with the warning.
fn max_scale(source: PixelSize) -> f64 {
    let long = f64::from(source.width.max(source.height).max(1));
    ((MAX_DOCUMENT_SIDE / long * PERCENT * 1000.0).floor() / 1000.0).clamp(1.0, EXPORT_MAX_SCALE)
}

/// The greatest side a source side `source` exports at: [`EXPORT_MAX_SCALE`] of it, within the pixel limit.
fn max_side(source: u32) -> f64 {
    (f64::from(source.max(1)) * EXPORT_MAX_SCALE / PERCENT).floor().clamp(1.0, MAX_DOCUMENT_SIDE)
}

/// The least side a source side `source` exports at: what Scale's own 1 percent gives it, rounded as
/// `resize_from_scale` rounds (201 pixels at 1 percent is 2, 150 is 2), so a valid Scale result is never pushed up by
/// the side bounds into another size.
fn min_side(source: u32) -> f64 {
    (f64::from(source.max(1)) / PERCENT).round().max(1.0)
}

/// The range an edited side (of source side `source`) can take: its own 1 to 7500 percent and the pixel limit, and,
/// with Constrain Proportions on, only as far as keeps the linked side (of source side `other`) inside its own too (a
/// 100 × 10000 source takes at most 3000 pixels wide, which is 300000 tall). Only the top is linked: the linked side is
/// never below 1 pixel, and a lower bound from it would push a valid Scale result (200 × 150 at 1 percent is 2 × 2) up
/// to 3 × 2.
fn side_range(source: u32, other: u32, lock: bool) -> (f64, f64) {
    let (min, mut max) = (min_side(source), max_side(source));
    if lock {
        // Whole-number arithmetic: 225 * (101 / 3) is 7574.999999999999 in binary64, one pixel short of the exact 7575.
        let linked = u128::from(max_side(other) as u64) * u128::from(source.max(1)) / u128::from(other.max(1));
        max = max.min(linked as f64);
    }
    (min, max.max(min))
}

/// Whether `exact` pixels had to be rounded to a whole number.
fn rounded(exact: f64) -> bool {
    (exact - exact.round()).abs() > 1e-6
}

/// Whether `scale` percent of `source` gives a side that had to be rounded.
fn inexact_scale(source: PixelSize, scale: f64) -> bool {
    rounded(f64::from(source.width.max(1)) * scale / PERCENT) || rounded(f64::from(source.height.max(1)) * scale / PERCENT)
}
/// The opening size of the resizable preview dialog.
const OPEN_SIZE: egui::Vec2 = egui::vec2(840.0, 620.0);
/// The smallest dialog size that leaves room for the preview and the independently scrolling settings.
const LEAST_SIZE: egui::Vec2 = egui::vec2(520.0, 380.0);
/// The key of the save request the dialog files at Export.
const SAVE_KEY: &str = "export";

/// The Quality scale a format's row offers: the format's own steps when it declares them, else the
/// 1 to 100 percent scale every format has used until now.
fn quality_range(format: &ExportFormat) -> std::ops::RangeInclusive<f64> {
    let steps = format.quality_steps();
    f64::from(*steps.start())..=f64::from(*steps.end())
}

/// The captions under the two ends of a format's own Quality scale; none on the percent scale.
fn quality_marks(format: &ExportFormat, words: &ExportWords) -> Vec<(f64, Label)> {
    if format.quality_scale.is_none() {
        return Vec::new();
    }
    let steps = format.quality_steps();
    vec![(f64::from(*steps.start()), words.quality_low.clone()), (f64::from(*steps.end()), words.quality_high.clone())]
}

/// What the dialog keeps while it is open besides the settings: the preview request it has numbered, the answer the app
/// gave, the preview view and the scale edit the last pass refused.
#[derive(Clone)]
struct Held {
    /// The numbering of the settings and the newest revision reported in `wanted_preview`.
    revisions: Revisions<ExportOptions>,
    shown: Option<ExportPreview>,
    view: PreviewView,
    /// Actual Pixels keeps its image origin on a device-pixel boundary while the pane is panned or resized.
    actual_pixels: bool,
    error: Option<SizeError>,
    /// The last size edit was rounded to whole pixels or held to the limits: the warning shows until the next exact
    /// edit.
    inexact: bool,
    /// The size the last pass ended with: a different one at the next pass came from Reset or a preset, which are
    /// exact sizes, so the warning of the earlier edit no longer applies.
    size_seen: Option<ExportSize>,
    /// The view of the preset picker.
    picker: PresetState<String>,
    /// The asset list as the dialog opened with it: the ticks Reset restores. `None` without a list.
    opened_assets: Option<Vec<ExportAsset>>,
    /// What the save request asks a path for: the ticked asset ids of the last pass before the save dialog opened, `None`
    /// without a list. Unset until a pass has run.
    filed: Option<Option<Vec<String>>>,
}

impl Default for Held {
    fn default() -> Self {
        Held {
            revisions: Revisions::default(),
            shown: None,
            view: PreviewView::fitting(),
            actual_pixels: false,
            error: None,
            inexact: false,
            size_seen: None,
            picker: PresetState::default(),
            opened_assets: None,
            filed: None,
        }
    }
}

impl Held {
    /// Takes the app's answer when it is for the newest revision asked for or later, and not older than the one
    /// shown.
    fn adopt(&mut self, given: Option<&ExportPreview>) {
        let Some(given) = given else { return };
        let newest = self.shown.as_ref().map_or(0, |shown| shown.revision);
        if self.revisions.adopts(given.revision) && given.revision >= newest {
            self.shown = Some(given.clone());
        }
    }
}

/// What Export As reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct ExportAsOutput {
    /// The dialog's response.
    pub response: Response,
    /// How the dialog closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
    /// The answer, the pass the dialog closed with the path the app gave.
    pub result: Option<ExportAsResult>,
    /// The settings and revision of a preview the app should make, when the settings changed since the last pass. The
    /// app encodes a proxy and gives the answer back with [`ExportAsDialog::preview`].
    pub wanted_preview: Option<PreviewRequest<ExportOptions>>,
    /// The Export button pressed this pass files a save request here, with the file name and the format's filter; the
    /// app opens its file dialog for it, then answers with [`ExportAsDialog::answers`]. A cancelled pick leaves the
    /// dialog open.
    pub requests: HostRequests,
    /// The saved-preset edits the user made this pass (create, rename, delete), for the app to store, keyed by the
    /// preset's name before the event.
    pub presets: Vec<NamedPresetEvent<String>>,
}

impl Outcome for ExportAsOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// File, Export, Export As: format, size, quality, metadata, colour profile, a preview and a size estimate the app
/// computes.
///
/// - The settings: the format, then that format's rows (Lossless, Quality, Bits/Pixel, Transparency), Metadata,
///   Color Space (Convert to sRGB, on by default, and Embed Color Profile), Image Size (Scale, Width, Height,
///   Constrain Proportions, Resample) and Scale All: rows of a size and a file-name suffix, + adding the next size
///   ([`ScaleRow::next`]) and each row's trash button removing it while more than one is left.
/// - Keys: Tab walks the fields and Escape cancels; Enter does not export, only the Export button does. Holding Alt
///   turns Cancel into Reset, which restores the settings the dialog opened with. Export asks the app for a file
///   to write (`ExportAsOutput::requests`), or a folder with more than one Scale All row, and the dialog stays open
///   until the app answers with the path. Without [`folder_export`](ExportAsDialog::folder_export), more than one row,
///   or more than one ticked asset, refuses Export with a note. An export of several files ([`files`](ExportAsDialog::files)) asks for a folder
///   too where the app can write one.
/// - Settings: the dialog opens on the value in the bind, fitted to the document, and writes its edits back.
/// - Previews: whenever the settings change, `wanted_preview` carries a new revision. The app encodes a proxy and
///   gives it back with `preview`; a size estimate shows at once ("≈ 1.2 MB"), and the app may follow with an exact
///   one for the same revision.
/// - Assets: with [`assets`](ExportAsDialog::assets), a list beside the settings holds Select All and a tick box per
///   asset (an artboard), named by the asset's name, with the size the asset is written at. The settings apply to
///   every ticked asset at its own size ([`ExportOptions::asset_output_size`]); Export answers one entry per ticked
///   asset, asks for a folder when more than one is ticked, and waits, with a note, while none is.
#[must_use = "show the dialog with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct ExportAsDialog<'a> {
    file_name: String,
    source: PixelSize,
    bound: Bind<'a, ExportOptions>,
    /// The formats the list offers.
    #[prop(into)]
    formats: Vec<ExportFormat>,
    /// The resample methods the list offers, in the order given; all of them when empty. A method the list lacks,
    /// remembered or from a preset, opens as Automatic when listed, else as the first listed one.
    #[prop]
    methods: Vec<Resample>,
    /// The dialog's title in place of "Export As" ("Export As: Layer 1").
    #[prop(into)]
    title: Option<Label>,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    /// The quality and WebP mode a format takes when the user switches to it.
    #[prop]
    defaults: ExportFormatDefaults,
    /// The app's preview and estimate.
    #[prop]
    preview: Option<ExportPreview>,
    /// The host's answers to the requests of earlier passes: the path its save dialog picked. A path answered for other
    /// ticked assets than the request was filed for (the list changed while the save dialog was open) is dropped, and
    /// the dialog stays open for Export to be pressed again.
    #[prop]
    answers: Vec<HostAnswer>,
    /// The app's save dialog is open: Export waits.
    #[prop]
    saving: bool,
    /// Binds the saved presets of the settings to `presets`.
    #[prop]
    presets: Option<Bind<'a, PresetLibrary<ExportOptions>>>,
    /// Saves the settings under `key` when the app calls [`ExportAsResult::remember`], and opens with them.
    #[prop]
    remember: Option<SaveKey>,
    /// The settings the host opened the dialog with: what Reset restores, in place of the bound settings of the first
    /// pass (a field edited before the dialog was first shown is not the Reset target).
    #[prop]
    opening: Option<ExportOptions>,
    /// Whether the app can write a folder of files, for more than one Scale All row or ticked asset; the default is true. A build
    /// whose file dialog answers no folder (the browser) sets it off.
    #[prop]
    folder_export: bool,
    /// How many files the export writes before Scale All, one per exportable layer of a layer export; the default is
    /// 1. With more than one and [`folder_export`](ExportAsDialog::folder_export), Export asks for a folder.
    #[prop]
    files: usize,
    /// The assets the export can write as files of their own (the document's artboards), listed beside the settings
    /// with a tick box each. Bound, so the ticks are kept: Export answers the ticked ones in
    /// [`ExportAsResult::assets`]. Unset or empty: no list, and the export is of the document.
    #[prop]
    assets: Option<Bind<'a, Vec<ExportAsset>>>,
    /// The ticked asset ids a hosted dialog filed its save request for, when it filed one outside a pass (automation's
    /// OK): `Some(None)` for no list. Unset, the dialog keeps what its last pass before the save dialog showed.
    filed: Option<Option<Vec<String>>>,
}

impl<'a> ExportAsDialog<'a> {
    /// The dialog for the document named `file_name` (no extension) of size `source`, over the settings in `options`.
    pub fn new(file_name: impl Into<String>, source: PixelSize, options: Bind<'a, ExportOptions>) -> Self {
        ExportAsDialog {
            file_name: file_name.into(),
            source,
            bound: options,
            formats: ExportFormat::standard(),
            methods: Vec::new(),
            title: None,
            open: None,
            defaults: ExportFormatDefaults::default(),
            preview: None,
            answers: Vec::new(),
            saving: false,
            presets: None,
            remember: None,
            opening: None,
            folder_export: true,
            files: 1,
            assets: None,
            filed: None,
        }
    }

    /// Shows the dialog.
    pub fn show(self, ui: &mut Ui) -> ExportAsOutput {
        let ExportAsDialog {
            file_name,
            source,
            bound,
            formats,
            methods,
            title,
            open,
            defaults,
            preview,
            answers,
            saving,
            mut presets,
            remember,
            opening,
            folder_export,
            files,
            mut assets,
            filed: filed_outside,
        } = self;
        let env = Env::of(ui);
        let words = env.words::<ExportWords>();
        // A frame can run the body twice: the library lives in a cell the passes share, and `events` collects the edits
        // of both passes (the first pass alone gets the frame's input).
        let library = presets.as_mut().map(|bind| RefCell::new(read_bind(bind).unwrap_or_default()));
        let events = RefCell::new(Vec::new());
        // The asset list lives in a cell the passes share too, so a tick of the first pass shows in the second.
        let asset_list = assets.as_mut().map(|bind| RefCell::new(read_bind(bind).unwrap_or_default()));
        let listed = asset_list.as_ref().is_some_and(|list| !list.borrow().is_empty());
        let pass = Pass {
            formats: &formats,
            methods: &methods,
            source,
            words: &words,
            sizing: env.words::<SizingWords>(),
            units: env.units(),
            defaults,
            library: library.as_ref(),
            events: &events,
            assets: asset_list.as_ref().filter(|_| listed),
        };

        // Keep a remembered resize inside the current window after the host window itself shrinks.
        let viewport = ui.ctx().viewport_rect();
        let viewport_size = viewport.size();
        let min_size = egui::vec2(LEAST_SIZE.x.min(viewport_size.x), LEAST_SIZE.y.min(viewport_size.y));

        let reset = ResetFooter::new(ui, None, true);
        let wanted = RefCell::new(None::<PreviewRequest<ExportOptions>>);
        let latest = RefCell::new(None::<ExportOptions>);
        // The path the host answered, with the asset list as it stood when the answer was taken.
        let answered = RefCell::new(None::<(PathBuf, Vec<ExportAsset>)>);
        let mut dialog = FormDialog::new(title.unwrap_or_else(|| words.title.clone()), bound)
            .ok_label(words.export.clone())
            .ok_enabled(!saving)
            .accept_stays_open(true)
            .enter_confirms(false)
            .collection_body(true)
            .outer_gesture(true)
            .answers(answers)
            .shaped(|dialog| {
                dialog.resizable(true).overlay(|overlay| {
                    overlay.size(OPEN_SIZE).size_limits(SizeLimits::new(min_size, viewport_size)).bounds(viewport).fit_saved_layer_size_to_room(true)
                })
            });
        if let Some(open) = open {
            dialog = dialog.opened(open);
        }
        if let Some(opening) = opening {
            let last = remember.as_ref().and_then(|key| crate::runtime::memory::saved_value::<Option<ExportOptions>>(ui.ctx(), key));
            dialog = dialog.opening(opened_options(opening, last, &formats, &methods, source));
        }
        // Reset puts the ticks back as the dialog opened with them, for the assets still listed.
        // While the save dialog is open the ticks stay as the request was filed for.
        dialog = dialog.on_reset(|cx| {
            if saving {
                return;
            }
            let Some(list) = asset_list.as_ref() else { return };
            let Some(opened) = cx.memory::<Held>().opened_assets.clone() else { return };
            if let Ok(mut list) = list.try_borrow_mut() {
                for asset in list.iter_mut() {
                    if let Some(was) = opened.iter().find(|was| was.id == asset.id) {
                        asset.export = was.export;
                    }
                }
            }
        });
        // A tick that differs from the opening is an edit too, so Reset is enabled when only the ticks changed.
        dialog = dialog.kept_edited(|cx| {
            let Some(list) = asset_list.as_ref() else { return false };
            let Some(opened) = cx.memory::<Held>().opened_assets.clone() else { return false };
            let Ok(list) = list.try_borrow() else { return false };
            list.iter().any(|asset| opened.iter().any(|was| was.id == asset.id && was.export != asset.export))
        });
        let shown = dialog.show(ui, |ui, form, values| {
            if form.first() {
                let last = remember.as_ref().and_then(|key| form.saved::<Option<ExportOptions>>(key).clone());
                *values = opened_options(values.clone(), last, &formats, &methods, source);
            }
            // The ticked asset ids, `None` without a list.
            let selection = || asset_list.as_ref().filter(|_| listed).map(|list| ticked_ids(&list.borrow()));
            let filed = filed_outside.clone().or_else(|| form.memory::<Held>().filed.clone());
            for answer in form.take_answers() {
                if let HostAnswer::Path { key, path } = answer
                    && key == SAVE_KEY
                    // A path chosen for other assets than the ones ticked now is not used for these.
                    && filed.as_ref().is_none_or(|filed| *filed == selection())
                {
                    let list = asset_list.as_ref().filter(|_| listed).map(|list| list.borrow().clone()).unwrap_or_default();
                    *answered.borrow_mut() = Some((path, list));
                    form.request_close_as(CloseReason::Activated);
                }
            }
            let mut held = form.memory::<Held>().clone();
            held.adopt(preview.as_ref());
            if form.first() {
                held.opened_assets = asset_list.as_ref().filter(|_| listed).map(|list| list.borrow().clone());
            }
            Row::new().fill().show(ui, |ui, _| {
                if let Some(list) = asset_list.as_ref().filter(|_| listed) {
                    // While the save dialog is open the ticks stay as the request was filed for.
                    Stack::new().sizing(Sizing::FillHeight).scroll(Scroll::vertical()).id_salt("assets").show(ui, |ui, _| {
                        ui.add_enabled_ui(!saving, |ui| pass.asset_list(ui, values, list.borrow_mut().as_mut_slice()));
                    });
                }
                Stack::new().sizing(Sizing::FillHeight).scroll(Scroll::vertical()).id_salt("settings").show(ui, |ui, _| {
                    FieldGroup::new(words.title.clone()).show(ui, |ui, _| pass.settings(ui, values, &mut held));
                });
                Stack::new().fill().id_salt("preview").show(ui, |ui, _| pass.preview(ui, values, &mut held));
            });
            let ticked_now = asset_list.as_ref().filter(|_| listed).map_or(0, |list| list.borrow().iter().filter(|asset| asset.export).count());
            let sizes_fit = folder_export || values.scale_all.len() <= 1;
            let assets_fit = folder_export || ticked_now <= 1;
            if !sizes_fit {
                Text::new(words.folder_needed.clone()).role(TypeRole::Caption).tone(Tone::Bad).show(ui);
            }
            if !assets_fit {
                Text::new(words.folder_needed_assets.clone()).role(TypeRole::Caption).tone(Tone::Bad).show(ui);
            }
            let exportable = sizes_fit && assets_fit;
            let chosen = !listed || ticked_now > 0;
            if !chosen {
                Text::new(words.no_assets.clone()).role(TypeRole::Caption).tone(Tone::Bad).show(ui);
            }
            // The layout can measure the row again. Publish the revision from the live form pass.
            if !crate::runtime::measure::active(ui.ctx())
                && let Some(request) = held.revisions.request(values)
            {
                *wanted.borrow_mut() = Some(request);
            }
            if !saving {
                held.filed = Some(selection());
            }
            *form.memory::<Held>() = held;
            *latest.borrow_mut() = Some(values.clone());
            exportable && chosen
        });

        let FormOutput { response, closed, picked, accepted, mut requests, .. } = shown;
        let latest = latest.into_inner();
        let asset_list = asset_list.map(RefCell::into_inner);
        let ticked = asset_list.as_ref().map_or(0, |list| list.iter().filter(|asset| asset.export).count());
        if reset.pick(picked) == Some(ResetPick::Accept)
            && let Some(options) = &latest
        {
            requests.request_path(save_request(&formats, options, &file_name, folder_export && (files > 1 || ticked > 1), &words));
        }
        let result = accepted.zip(answered.into_inner()).map(|(options, (path, list))| answer_of(options, source, path, remember, &list));
        if let (Some(bind), Some(list)) = (assets.as_mut(), asset_list)
            // A mixed or kept binding read as an empty list: it has no list of ours to replace.
            && read_bind(bind).is_some_and(|held| held != list)
        {
            write_bind(bind, list);
        }
        let events = events.into_inner();
        if !events.is_empty()
            && let (Some(bind), Some(cell)) = (presets.as_mut(), library)
        {
            write_bind(bind, cell.into_inner());
        }
        ExportAsOutput { response, closed, result, wanted_preview: wanted.into_inner(), requests, presets: events }
    }
}

/// The save dialog Export asks for: the document's name with the format's extension and filter; a folder for more than
/// one Scale All row, or when `several_files` (a layer export of more than one layer, where the app writes a folder).
fn save_request(formats: &[ExportFormat], options: &ExportOptions, file_name: &str, several_files: bool, words: &ExportWords) -> PathRequest {
    if options.scale_all.len() > 1 || several_files {
        return PathRequest::new(SAVE_KEY, PathKind::Folder);
    }
    let format = formats.iter().find(|format| format.id == options.format);
    let extension = format.map_or("png", |format| format.extension);
    let name = format!("{}.{extension}", export_file_name(file_name, words.untitled.as_str()));
    let filters = format.map(|format| PathFilter::new(format.name, &[format.extension]));
    PathRequest::save(SAVE_KEY, name, filters)
}

/// The ids of the ticked ones of `assets`, in the list's order.
fn ticked_ids(assets: &[ExportAsset]) -> Vec<String> {
    assets.iter().filter(|asset| asset.export).map(|asset| asset.id.clone()).collect()
}

/// What Export answers with: the confirmed options, the chosen path, the output size, the ticked ones of `assets` each
/// at its own size, and the options to remember when the dialog has a key.
fn answer_of(options: ExportOptions, source: PixelSize, path: PathBuf, remember: Option<SaveKey>, assets: &[ExportAsset]) -> ExportAsResult {
    let assets = assets
        .iter()
        .filter(|asset| asset.export)
        .map(|asset| ExportAssetOutput {
            id: asset.id.clone(),
            size: options.asset_output_size(source, asset.size),
            outputs: options.asset_outputs(source, asset.size),
        })
        .collect();
    ExportAsResult {
        size: options.output_size(source),
        outputs: options.outputs(source),
        assets,
        remember: remember.map(|key| (key, options.clone())),
        options,
        path,
    }
}

/// An [`ExportAsDialog`] the [`DialogHost`](crate::dialog::DialogHost) owns. It keeps the settings and the app's
/// preview, keeps the preview and save requests until the app takes them, and finishes with the result when the save
/// dialog's path comes back.
///
/// ```ignore
/// host.open(HostedExportAs::new("poster", PixelSize::new(1200, 800), ExportOptions::default()));
/// // each pass: wanted_preview() -> encode -> set_preview(preview);
/// // pick_path() -> file dialog -> answer_path(key, path), or cancel_requests() when the user cancels it
/// ```
pub struct HostedExportAs {
    id: DialogId,
    file_name: String,
    source: PixelSize,
    options: ExportOptions,
    /// The settings the dialog was made with: what Reset restores, whatever automation sets before the first show.
    opening: ExportOptions,
    formats: Vec<ExportFormat>,
    methods: Vec<Resample>,
    title: Option<Label>,
    defaults: ExportFormatDefaults,
    preview: Option<ExportPreview>,
    wanted: Option<PreviewRequest<ExportOptions>>,
    requests: HostRequests,
    saving: bool,
    open: bool,
    /// The saved presets the app gave, as the user left them.
    presets: PresetLibrary<ExportOptions>,
    /// Whether the app gave a library: the preset row shows only then.
    with_presets: bool,
    /// The saved-preset edits the app has not taken yet.
    events: Vec<NamedPresetEvent<String>>,
    remember: Option<SaveKey>,
    /// The path the host's save dialog answered, or automation set; Export finishes with it.
    path: Option<PathBuf>,
    folder_export: bool,
    files: usize,
    /// The asset list with the ticks as the user or automation left them; empty for no list.
    assets: Vec<ExportAsset>,
    /// The host answered the save request and the dialog has not taken the answer yet: the ticks stay as they were.
    answering: bool,
    /// The ticked asset ids automation's OK filed the save request for (`Some(None)` for no list), until it is answered.
    filed: Option<Option<Vec<String>>>,
    #[cfg(feature = "testing")]
    facts: crate::testing::StoryOutput,
}

impl HostedExportAs {
    /// Opens with `library` as the saved presets, which shows the preset row under Image Size.
    #[must_use]
    pub fn presets(mut self, library: PresetLibrary<ExportOptions>) -> Self {
        self.presets = library;
        self.with_presets = true;
        self
    }

    /// Saves the settings under `key` when the app calls [`ExportAsResult::remember`], and opens with them.
    #[must_use]
    pub fn remember(mut self, key: SaveKey) -> Self {
        self.remember = Some(key);
        self
    }

    /// The saved presets as the user left them.
    pub fn saved_presets(&self) -> &PresetLibrary<ExportOptions> {
        &self.presets
    }

    /// The saved-preset edits since the last call, for the app to store. A created preset's value is in
    /// [`saved_presets`](Self::saved_presets) under its name.
    pub fn take_preset_events(&mut self) -> Vec<NamedPresetEvent<String>> {
        std::mem::take(&mut self.events)
    }

    /// A hosted dialog for the document named `file_name` (no extension) of size `source`, opening with `options`.
    pub fn new(file_name: impl Into<String>, source: PixelSize, options: ExportOptions) -> Self {
        HostedExportAs {
            id: dialog_id(EXPORT_KEY),
            file_name: file_name.into(),
            source,
            opening: options.clone(),
            options,
            formats: ExportFormat::standard(),
            methods: Vec::new(),
            title: None,
            defaults: ExportFormatDefaults::default(),
            preview: None,
            wanted: None,
            requests: HostRequests::new(),
            saving: false,
            open: true,
            presets: PresetLibrary::new(),
            with_presets: false,
            events: Vec::new(),
            remember: None,
            path: None,
            folder_export: true,
            files: 1,
            assets: Vec::new(),
            answering: false,
            filed: None,
            #[cfg(feature = "testing")]
            facts: crate::testing::StoryOutput::default(),
        }
    }

    /// Whether the app can write a folder of files ([`ExportAsDialog::folder_export`]).
    #[must_use]
    pub fn folder_export(mut self, on: bool) -> Self {
        self.folder_export = on;
        self
    }

    /// How many files the export writes before Scale All ([`ExportAsDialog::files`]).
    #[must_use]
    pub fn files(mut self, count: usize) -> Self {
        self.files = count;
        self
    }

    /// The assets the export can write as files of their own, with their opening ticks ([`ExportAsDialog::assets`]).
    #[must_use]
    pub fn assets(mut self, assets: Vec<ExportAsset>) -> Self {
        self.assets = assets;
        self
    }

    /// The asset list with the ticks as the user or automation left them; empty without a list.
    pub fn asset_list(&self) -> &[ExportAsset] {
        &self.assets
    }

    /// The number of ticked assets.
    fn ticked(&self) -> usize {
        self.assets.iter().filter(|asset| asset.export).count()
    }

    /// The formats the list offers.
    #[must_use]
    pub fn formats(mut self, formats: Vec<ExportFormat>) -> Self {
        self.formats = formats;
        self
    }

    /// The resample methods the list offers, in the order given; all of them when empty
    /// ([`ExportAsDialog::methods`]).
    #[must_use]
    pub fn methods(mut self, methods: Vec<Resample>) -> Self {
        self.methods = methods;
        self
    }

    /// The dialog's title in place of "Export As" ([`ExportAsDialog::title`]).
    #[must_use]
    pub fn title(mut self, title: impl Into<Label>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// The quality and WebP mode a format takes when the user switches to it.
    #[must_use]
    pub fn defaults(mut self, defaults: ExportFormatDefaults) -> Self {
        self.defaults = defaults;
        self
    }

    /// The settings the dialog shows.
    pub fn options(&self) -> &ExportOptions {
        &self.options
    }

    /// The preview to make, when the settings changed since the last call. Returned once.
    pub fn wanted_preview(&mut self) -> Option<PreviewRequest<ExportOptions>> {
        self.wanted.take()
    }

    /// The app's preview and estimate; the dialog shows it unless a newer revision was asked for.
    pub fn set_preview(&mut self, preview: ExportPreview) {
        self.preview = Some(preview);
    }

    /// Export was pressed in the pass since the last call: the save dialog to open. Returned once; answer with
    /// [`answer_path`](Self::answer_path).
    pub fn pick_path(&mut self) -> Option<PathRequest> {
        self.requests.take_path()
    }

    /// Answers the save request `key` with the chosen path, which finishes the dialog.
    pub fn answer_path(&mut self, key: impl Into<String>, path: PathBuf) {
        self.saving = false;
        self.answering = true;
        self.path = Some(path.clone());
        self.requests.answer_path(key, path);
    }

    /// The host cancelled its save dialog: the request not taken yet is dropped and Export works again.
    pub fn cancel_requests(&mut self) {
        self.saving = false;
        self.answering = false;
        self.filed = None;
        self.requests.cancel();
    }
}

/// The key of the hosted Export As dialog.
const EXPORT_KEY: &str = "file.exportAs";

impl StackDialog for HostedExportAs {
    type Result = ExportAsResult;

    /// Answers what the save answer answers. Without a path it asks for the save dialog as Export does and answers
    /// none until the app answers the path.
    fn confirm(&mut self, ctx: &egui::Context) -> Option<Self::Result> {
        if !self.folder_export && (self.options.scale_all.len() > 1 || self.ticked() > 1) {
            return None;
        }
        // A list with no asset ticked has nothing to write.
        if !self.assets.is_empty() && self.ticked() == 0 {
            return None;
        }
        let Some(path) = self.path.clone() else {
            if !self.saving {
                let words = Env::of_root(ctx).words::<ExportWords>();
                let several_files = self.folder_export && (self.files > 1 || self.ticked() > 1);
                self.requests.request_path(save_request(&self.formats, &self.options, &self.file_name, several_files, &words));
                self.saving = true;
                self.filed = Some((!self.assets.is_empty()).then(|| ticked_ids(&self.assets)));
            }
            return None;
        };
        Some(answer_of(self.options.clone(), self.source, path, self.remember.clone(), &self.assets))
    }

    /// Waiting while the save dialog Export asked for is open.
    fn held_state(&self) -> Option<HeldOk> {
        self.saving.then_some(HeldOk::Waiting)
    }

    /// The options by their serde keys, the path (`path`, null until one was answered or set), and with an asset list
    /// the ids of the ticked assets in the list's order (`assets`).
    fn json_fields(&self) -> Option<serde_json::Value> {
        let mut fields = serde_fields(&self.options)?;
        if let serde_json::Value::Object(map) = &mut fields {
            let path = self.path.as_ref().map_or(serde_json::Value::Null, |path| serde_json::Value::String(path.to_string_lossy().into_owned()));
            map.insert("path".to_owned(), path);
            if !self.assets.is_empty() {
                let ticked = self.assets.iter().filter(|asset| asset.export).map(|asset| serde_json::Value::String(asset.id.clone())).collect();
                map.insert("assets".to_owned(), serde_json::Value::Array(ticked));
            }
        }
        Some(fields)
    }

    /// Sets an option as the serde round trip takes it, the path to a string, or, with an asset list, the ticked assets
    /// to a list of their ids. A `resample` method the list does not offer, and an id no asset has, are refused. A path
    /// set here is used as given, without the save dialog: for an export of more than one file (several Scale All rows,
    /// layers or ticked assets) it has to name a folder, as [`ExportAsResult::path`] says.
    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        if field == "path" {
            let path = value.as_str().filter(|path| !path.is_empty()).ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
            self.path = Some(PathBuf::from(path));
            return Ok(());
        }
        if field == "assets" && !self.assets.is_empty() {
            // The save request was filed for the ticks of then (a file or a folder): they stay while it is open and until
            // the dialog has taken its answer.
            if self.saving || self.answering {
                return Err(FieldRefusal::Inactive.message(field));
            }
            let ids = serde_json::from_value::<Vec<String>>(value.clone()).map_err(|_| FieldRefusal::Rejects(&value).message(field))?;
            if ids.iter().any(|id| !self.assets.iter().any(|asset| asset.id == *id)) {
                return Err(FieldRefusal::Rejects(&value).message(field));
            }
            for asset in &mut self.assets {
                asset.export = ids.contains(&asset.id);
            }
            return Ok(());
        }
        if field == "resample"
            && !self.methods.is_empty()
            && serde_json::from_value::<Resample>(value.clone()).is_ok_and(|method| !self.methods.contains(&method))
        {
            return Err(FieldRefusal::Rejects(&value).message(field));
        }
        set_serde_field(&mut self.options, field, value)
    }

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<ExportAsResult>> {
        let measuring = crate::runtime::measure::active(ui.ctx());
        let answers = if measuring { Vec::new() } else { self.requests.take_answers() };
        let dialog = ExportAsDialog {
            formats: self.formats.clone(),
            methods: self.methods.clone(),
            title: self.title.clone(),
            defaults: self.defaults,
            preview: self.preview.clone(),
            answers,
            saving: self.saving,
            open: Some(Bind::bound(&mut self.open)),
            presets: self.with_presets.then(|| Bind::bound(&mut self.presets)),
            remember: self.remember.clone(),
            opening: Some(self.opening.clone()),
            folder_export: self.folder_export,
            files: self.files,
            assets: (!self.assets.is_empty()).then(|| Bind::bound(&mut self.assets)),
            filed: self.filed.clone(),
            ..ExportAsDialog::new(self.file_name.clone(), self.source, Bind::bound(&mut self.options))
        };
        let mut shown = dialog.show(ui);
        if !measuring && self.answering {
            self.answering = false;
            self.filed = None;
        }
        #[cfg(feature = "testing")]
        {
            self.facts = crate::contract::Outcome::story_facts(&shown);
        }
        self.events.extend(std::mem::take(&mut shown.presets));
        if let Some(wanted) = shown.wanted_preview {
            self.wanted = Some(wanted);
        }
        if let Some(request) = shown.requests.take_path() {
            self.requests.request_path(request);
            self.saving = true;
        }
        match (shown.result, shown.closed) {
            (Some(result), _) => Some(DialogResult::Ok(result)),
            (None, Some(_)) => {
                self.cancel_requests();
                Some(DialogResult::Cancel)
            }
            (None, None) => None,
        }
    }

    fn key(&self) -> Option<&str> {
        Some(EXPORT_KEY)
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.facts.clone()
    }

    fn cancelled(&mut self, _: &egui::Context) {
        self.cancel_requests();
    }
}

/// The settings the dialog opens with: the remembered ones when there are any, else `base`, fitted to the formats and
/// the source.
fn opened_options(
    base: ExportOptions,
    last: Option<ExportOptions>,
    formats: &[ExportFormat],
    methods: &[Resample],
    source: PixelSize,
) -> ExportOptions {
    last.unwrap_or(base).fitted(formats, methods, source)
}

/// What the rows read besides the dialog's state.
struct Pass<'p> {
    formats: &'p [ExportFormat],
    /// The resample methods the list offers; all when empty.
    methods: &'p [Resample],
    source: PixelSize,
    words: &'p ExportWords,
    sizing: std::sync::Arc<SizingWords>,
    units: Units,
    defaults: ExportFormatDefaults,
    /// The bound saved presets; `None` shows no preset row.
    library: Option<&'p RefCell<PresetLibrary<ExportOptions>>>,
    /// Each preset edit of the frame.
    events: &'p RefCell<Vec<NamedPresetEvent<String>>>,
    /// The asset list when one is shown: its ticked assets are what is written, not the document.
    assets: Option<&'p RefCell<Vec<ExportAsset>>>,
}

impl Pass<'_> {
    /// The asset list: Select All over every tick box (mixed while only some are ticked), then a tick box per asset,
    /// named by the asset's name, with the size the asset is written at beside it.
    fn asset_list(&self, ui: &mut Ui, options: &ExportOptions, assets: &mut [ExportAsset]) {
        let words = self.words;
        Section::fixed(words.assets.clone()).id_salt("assets").show(ui, |ui, _| {
            let ticked = assets.iter().filter(|asset| asset.export).count();
            let every = if ticked == 0 || ticked == assets.len() { Mixed::Same(ticked > 0) } else { Mixed::Mixed };
            let all = Checkbox::new(Bind::given(every)).label(words.select_all.clone()).id_salt("select-all").show(ui);
            if let Some(on) = all.value().copied() {
                for asset in assets.iter_mut() {
                    asset.export = on;
                }
            }
            for (at, asset) in assets.iter_mut().enumerate() {
                Row::new().id_salt(("asset", at)).show(ui, |ui, _| {
                    let tick = Checkbox::new(Bind::given(asset.export)).label(asset.name.clone()).id_salt(("asset-tick", at)).show(ui);
                    if let Some(on) = tick.value().copied() {
                        asset.export = on;
                    }
                    let size = options.asset_output_size(self.source, asset.size);
                    let dimensions = words.dimensions.fill(&[
                        ("width", self.units.number(f64::from(size.width), 0..=0).as_str()),
                        ("height", self.units.number(f64::from(size.height), 0..=0).as_str()),
                    ]);
                    Text::new(dimensions).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                });
            }
        });
    }

    fn settings(&self, ui: &mut Ui, options: &mut ExportOptions, held: &mut Held) {
        let words = self.words;
        let mut format = None;
        Section::fixed(words.file_settings.clone()).id_salt("file").show(ui, |ui, _| format = self.file_settings(ui, options));
        let Some(format) = format else { return };
        Section::fixed(words.color_space.clone()).id_salt("color-space").show(ui, |ui, _| {
            let mut srgb = options.profile == ExportProfile::Srgb;
            check(ui, &words.convert_srgb, "profile", &mut srgb);
            options.profile = if srgb { ExportProfile::Srgb } else { ExportProfile::Document };
            check(ui, &words.embed_profile, "embed", &mut options.embed_profile);
        });

        Section::fixed(words.image_size.clone()).id_salt("size").show(ui, |ui, _| self.size(ui, options, held, format));
        Section::fixed(words.scale_all.clone()).id_salt("scale-all").show(ui, |ui, _| self.scale_all(ui, options));
        if let Some(library) = self.library {
            self.preset_row(ui, options, held, library);
        }
    }

    /// File Settings: the format, its options and the metadata; the format shown, `None` when the list has none.
    fn file_settings(&self, ui: &mut Ui, options: &mut ExportOptions) -> Option<&ExportFormat> {
        let words = self.words;
        let chosen = self.formats.iter().position(|format| format.id == options.format).unwrap_or(0);
        let entries: Vec<Entry<usize>> = self.formats.iter().enumerate().map(|(at, format)| Entry::new(at, format.name)).collect();
        let mut now = chosen;
        choose(ui, &words.format, "format", &entries, &mut now);
        if now != chosen {
            self.switch(options, now);
        }
        let format = self.formats.get(now)?;

        if format.lossless {
            check(ui, &words.lossless, "lossless", &mut options.lossless);
        }
        if format.quality && !(format.lossless && options.lossless) {
            let range = quality_range(format);
            row(ui, &words.quality, "quality", |ui| {
                let field = SliderField::new(words.quality.clone(), Bind::given(f64::from(options.quality)), range.clone())
                    .step(1.0)
                    .layout(SliderFieldLayout::Inline);
                let field = if let Some(steps) = format.quality_page_steps {
                    field.track_press(TrackPress::PageOnRelease(steps)).slider_arrow_keys(false)
                } else {
                    field
                };
                let marks = quality_marks(format, words);
                let field = if marks.is_empty() { field } else { field.marks_labelled(marks) };
                let field = field.show(ui);
                if let Some(value) = field.value() {
                    options.quality = value.round().clamp(*range.start(), *range.end()) as u8;
                }
            });
        }
        if !format.bits.is_empty() {
            let entries: Vec<Entry<u8>> = std::iter::once(Entry::new(0, words.auto.clone()))
                .chain(format.bits.iter().map(|bits| Entry::new(*bits, bits.to_string())))
                .collect();
            choose(ui, &words.bits, "bits", &entries, &mut options.bits);
        }
        if format.transparency {
            check(ui, &words.transparency, "transparency", &mut options.transparency);
        }
        // Metadata is None or Copyright and Contact Info, two radio buttons, as measured; `fitted` loads the earlier
        // EXIF and All as the second.
        row(ui, &words.metadata, "metadata", |ui| {
            let chosen = RadioGroup::new(words.metadata.clone(), Bind::given(options.metadata)).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    Radio::new(ExportMetadata::None).label(words.metadata_none.clone()).show(ui);
                    Radio::new(ExportMetadata::Copyright).label(words.metadata_copyright.clone()).show(ui);
                });
            });
            if let Some(metadata) = chosen.output.value().copied() {
                options.metadata = metadata;
            }
        });
        Some(format)
    }

    /// The preset row under Image Size: a pick applies the preset's options, and each new, renamed or deleted preset
    /// is made in the library and reported in `events`, keyed by the preset's name before the event.
    fn preset_row(&self, ui: &mut Ui, options: &mut ExportOptions, held: &mut Held, library: &RefCell<PresetLibrary<ExportOptions>>) {
        let words = self.words;
        let shown = {
            let presets = library.borrow();
            let names: Vec<String> = presets.items().iter().map(|item| item.name.clone()).collect();
            let rows = PresetSource::new(names.as_slice(), PresetFns::new(name_rows));
            let current = presets.items().iter().find(|item| item.value == *options).map(|item| item.name.clone());
            let picker = PresetPicker::new(words.preset.clone(), Bind::given(current), &rows, Bind::bound(&mut held.picker)).field(PickerField::Name);
            NamedPresetRow::new(words.preset.clone(), picker)
                .suggest_name(words.new_preset_name.as_str().to_owned())
                .check_name(NameCheck::new(presets.names(), |names, typed| names.name_error(typed)))
                .show(ui)
        };
        for event in shown.events {
            let mut presets = library.borrow_mut();
            let id_of =
                |presets: &PresetLibrary<ExportOptions>, name: &str| presets.items().iter().find(|item| item.name == name).map(|item| item.id);
            match event {
                NamedPresetEvent::Apply(name) => {
                    if let Some(item) = presets.items().into_iter().find(|item| item.name == name) {
                        *options = item.value.clone().fitted(self.formats, self.methods, self.source);
                        held.error = None;
                        held.inexact = false;
                    }
                }
                NamedPresetEvent::Create { name } => {
                    if let Ok(id) = presets.add(&GroupPath::root(), &name, options.clone()) {
                        let stored = presets.get(id).map_or(name, |item| item.name.clone());
                        self.events.borrow_mut().push(NamedPresetEvent::Create { name: stored });
                    }
                }
                NamedPresetEvent::Rename { key, text } => {
                    if let Some(id) = id_of(&presets, &key)
                        && presets.rename(id, &text).is_ok()
                    {
                        self.events.borrow_mut().push(NamedPresetEvent::Rename { key, text });
                    }
                }
                NamedPresetEvent::Delete(name) => {
                    if let Some(id) = id_of(&presets, &name)
                        && presets.delete(id).is_ok()
                    {
                        self.events.borrow_mut().push(NamedPresetEvent::Delete(name));
                    }
                }
                _ => {}
            }
        }
    }

    /// Scale All: a row per size, each a size list, a suffix field and a trash button (disabled while one row is left),
    /// and + adding the next size. The rows are kept only while there is more than one, so a single 1x row with no
    /// suffix is no rows.
    fn scale_all(&self, ui: &mut Ui, options: &mut ExportOptions) {
        let words = self.words;
        let mut rows = options.scale_rows();
        let sizes: Vec<Entry<ScaleSize>> = ScaleSize::ALL.iter().map(|size| Entry::new(*size, size.name())).collect();
        let next = ScaleRow::next(&rows);
        let add = IconButton::new(IconId::new("plus"))
            .label(words.add_size.clone())
            .tooltip(words.add_size.clone())
            .enabled(next.is_some())
            .id_salt("add-size")
            .show(ui);
        if clicked(&add)
            && let Some(row) = next
        {
            rows.push(row);
        }
        let single = rows.len() == 1;
        let mut remove = None;
        for (at, row) in rows.iter_mut().enumerate() {
            let n = (at + 1).to_string();
            Row::new().id_salt(("scale-row", at)).show(ui, |ui, _| {
                let name = words.size_n.fill(&[("n", n.as_str())]);
                if let Some(size) = Select::new(name, Bind::given(row.size), &sizes).show(ui).value().copied() {
                    row.size = size;
                }
                let name = Label::from(words.suffix_n.fill(&[("n", n.as_str())]));
                let typed =
                    TextField::new(name, Bind::given(row.suffix.clone())).limit(ScaleRow::MAX_SUFFIX).placeholder(words.suffix.clone()).show(ui);
                if let Some(suffix) = typed.value().cloned() {
                    row.suffix = suffix;
                }
                let name = Label::from(words.remove_size.fill(&[("n", n.as_str())]));
                if clicked(&IconButton::new(IconId::new("trash")).label(name.clone()).tooltip(name).enabled(!single).id_salt("remove").show(ui)) {
                    remove = Some(at);
                }
            });
        }
        if let Some(at) = remove {
            rows.remove(at);
        }
        let rows = if rows.len() == 1 && rows[0] == ScaleRow::default() { Vec::new() } else { rows };
        if rows != options.scale_all {
            options.scale_all = rows;
        }
    }

    /// The format list picked `index`: JPG and WebP take the app's default quality, and every format holds the
    /// quality to its own scale.
    fn switch(&self, options: &mut ExportOptions, index: usize) {
        let Some(format) = self.formats.get(index) else { return };
        options.format = format.id.to_owned();
        let steps = format.quality_steps();
        let clamp = |quality: u8| quality.clamp(*steps.start(), *steps.end());
        match format.id {
            "jpg" => options.quality = clamp(self.defaults.jpeg_quality),
            "webp" => {
                options.quality = clamp(self.defaults.webp_quality);
                options.lossless = self.defaults.webp_lossless;
            }
            // Every other format keeps the quality it is given, held to its own scale (1 to 100 unless it names one).
            _ => options.quality = clamp(options.quality),
        }
    }

    /// Scale, Width, Height, Constrain Proportions, Resample and the notes under them. Scale is an editable list
    /// ([`SCALE_PRESETS`], or any value with decimals); all three stop at 1 to 7500 percent of the source and the pixel
    /// limit. A size that was held to those limits or rounded to whole pixels shows a warning until the next exact
    /// edit. The sides are edited through a [`LinkedSize`], the one model of linked width and height.
    fn size(&self, ui: &mut Ui, options: &mut ExportOptions, held: &mut Held, format: &ExportFormat) {
        let words = self.words;
        let source = self.source;
        if held.size_seen.is_some_and(|seen| seen != options.size) {
            held.inexact = false;
        }
        let size = options.output_size(source);
        let scale = match options.size {
            ExportSize::Scale(scale) => scale,
            ExportSize::Pixels { width, .. } => f64::from(width) / f64::from(source.width.max(1)) * PERCENT,
        };
        let top_scale = max_scale(source);
        let mut linked = LinkedSize::new(source);
        linked.lock(false);
        linked.set_width(f64::from(size.width));
        linked.set_height(f64::from(size.height));
        linked.lock(options.lock_aspect);
        let presets: Vec<Entry<NumberPick>> =
            SCALE_PRESETS.iter().map(|&scale| Entry::new(NumberPick::Number(scale), format!("{}%", self.units.number(scale, 0..=0)))).collect();
        let (mut scaled, mut scale_held) = (None, false);
        row(ui, &words.scale, "scale", |ui| {
            let shown = ((scale * 1000.0).round() / 1000.0).clamp(1.0, top_scale);
            let field = NumberField::new(words.scale.clone(), Bind::given(Some(shown)))
                .unit_kind(UnitKind::Percent)
                .max_decimals(3)
                .step(UnitKind::Percent.step())
                .range(1.0..=top_scale)
                .presets(presets.as_slice())
                .show(ui);
            let picked = match field.preset {
                Some(NumberPick::Number(picked)) => Some(picked),
                _ => None,
            };
            // A preset past the limit (500 percent of a 100000 pixel side) applies held to it and says so.
            scale_held = field.out_of_range.is_some() || picked.is_some_and(|picked| picked > top_scale);
            scaled = picked.or_else(|| field.edit.value().copied().flatten()).map(|scale| scale.clamp(1.0, top_scale));
        });
        let mut resized = None;
        let lock = options.lock_aspect;
        for (salt, name, value, is_width) in [("width", &words.width, size.width, true), ("height", &words.height, size.height, false)] {
            let (own, other) = if is_width { (source.width, source.height) } else { (source.height, source.width) };
            let (min, max) = side_range(own, other, lock);
            // The range reaches up to the value shown, so a valid Scale result just above the linked limit (75 pixels on
            // a 1 × 4001 source at 7498 percent) is left alone until the side is edited.
            let top = max.max(f64::from(value));
            row(ui, name, salt, |ui| {
                let field = NumberField::new(name.clone(), Bind::given(Some(f64::from(value))))
                    .unit_kind(UnitKind::Pixels)
                    .step(UnitKind::Pixels.step())
                    .range(min..=top)
                    .show(ui);
                if let Some(typed) = field.edit.value().copied().flatten() {
                    // An edit is held to the linked limit, not to the value that was there: 200 pasted on that source is
                    // 74 pixels.
                    let held_to = typed.round().min(max);
                    if is_width {
                        linked.set_width(held_to);
                    } else {
                        linked.set_height(held_to);
                    }
                    let held_back = field.out_of_range.is_some() || typed.round() > max;
                    let ratio = f64::from(other.max(1)) / f64::from(own.max(1));
                    resized = Some(held_back || rounded(typed) || (lock && rounded(held_to * ratio)));
                }
            });
        }
        let mut constrain = options.lock_aspect;
        check(ui, &words.constrain, "constrain", &mut constrain);
        if constrain != options.lock_aspect {
            linked.lock(constrain);
            options.lock_aspect = constrain;
            if constrain {
                linked.set_width(f64::from(size.width));
                let ratio = f64::from(source.height.max(1)) / f64::from(source.width.max(1));
                // The linked height is also held back when it had to be cut to the limit.
                let wanted = f64::from(size.width) * ratio;
                resized = Some(rounded(wanted) || wanted.round() != f64::from(linked.pixels().height));
            }
        }
        match scaled {
            Some(scale) => match resize_from_scale_up_to(source, scale, EXPORT_MAX_SCALE) {
                Ok(_) => {
                    options.size = ExportSize::Scale(scale);
                    held.error = None;
                    held.inexact = scale_held || inexact_scale(source, scale);
                }
                Err(error) => held.error = Some(error),
            },
            None => {
                if let Some(inexact) = resized {
                    let pixels = linked.pixels();
                    options.size = ExportSize::pixels(pixels.width, pixels.height);
                    held.error = None;
                    held.inexact = inexact;
                }
            }
        }

        held.size_seen = Some(options.size);
        row(ui, &self.sizing.resample, "resample", |ui| {
            let entries = Resample::entries(&self.sizing, self.methods);
            if let Some(method) = Select::new(self.sizing.resample.clone(), Bind::given(options.resample), &entries).show(ui).value().copied() {
                options.resample = method;
            }
        });

        let size = options.output_size(source);
        let dimensions = words.dimensions.fill(&[
            ("width", self.units.number(f64::from(size.width), 0..=0).as_str()),
            ("height", self.units.number(f64::from(size.height), 0..=0).as_str()),
        ]);
        Text::new(dimensions).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        if held.inexact {
            Text::new(words.size_inexact.clone()).role(TypeRole::Caption).tone(Tone::Warn).show(ui);
        }
        if let Some(error) = held.error {
            Text::new(size_error_label(words, error)).role(TypeRole::Caption).tone(Tone::Bad).show(ui);
        }
        if let Some(limit) = format.max_side {
            let over = |size: PixelSize| size.width > limit || size.height > limit;
            // With an asset list the ticked assets are written, each at its own size, and the document is not.
            let too_big = match self.assets.and_then(|list| list.try_borrow().ok()) {
                Some(list) => list.iter().filter(|asset| asset.export).any(|asset| over(options.asset_output_size(source, asset.size))),
                None => over(size),
            };
            if too_big {
                Text::new(words.ico_limit.clone()).role(TypeRole::Caption).tone(Tone::Warn).show(ui);
            }
        }
    }

    /// The preview pane with the format and size line under it.
    fn preview(&self, ui: &mut Ui, options: &ExportOptions, held: &mut Held) {
        let words = self.words;
        let state = held.shown.as_ref().map_or(PreviewState::Pending(None), |shown| shown.state.clone());
        let format = self.formats.iter().find(|format| format.id == options.format);
        // A file without transparency previews with no checkerboard, which would read as transparent parts it lacks.
        let opaque = !(options.transparency && format.is_some_and(|format| format.transparency));
        let ready = matches!(&state, PreviewState::Ready(_));
        let pane = PreviewPane::state(words.preview.clone(), state, &held.view)
            .fit_below_min_zoom()
            .click_centres(true)
            .pixel_aligned_origin(held.actual_pixels)
            .opaque(opaque)
            .aspect(1.0)
            .sizing(Sizing::Fill)
            .show(ui);
        held.view = pane.view.unwrap_or(pane.shown);
        let was_actual_pixels = held.actual_pixels;
        if ready {
            let exact = held.shown.as_ref().is_some_and(|shown| {
                if let PreviewState::Ready(texture) = &shown.state {
                    let size = options.output_size(self.source);
                    shown.output_pixels
                        && shown.revision == held.revisions.revision
                        && held.revisions.requested.as_ref() == Some(options)
                        && texture.size == egui::vec2(size.width as f32, size.height as f32)
                } else {
                    false
                }
            });
            if !exact {
                held.actual_pixels = false;
            }
            let actual_scale = ui.ctx().pixels_per_point().recip();
            if held.actual_pixels && (held.view.transform.scale - actual_scale).abs() > f32::EPSILON * actual_scale {
                // A wheel zoom or a display-scale change leaves the special one-device-pixel view.
                held.actual_pixels = false;
            }
            if was_actual_pixels && !held.actual_pixels {
                let view = held.view.clone().zoom_range(PreviewView::fitting().range);
                let scale = view.transform.scale;
                held.view = if view.fit { view } else { view.zoomed_to(scale) };
            }
            Row::new().show(ui, |ui, _| {
                if clicked(&Button::new(words.fit_preview.clone()).show(ui)) {
                    held.actual_pixels = false;
                    held.view = PreviewView::fitting();
                }
                if exact && clicked(&Button::new(words.actual_pixels.clone()).show(ui)) {
                    let scale = ui.ctx().pixels_per_point().recip();
                    let min = (*held.view.range.start()).min(scale);
                    let max = (*held.view.range.end()).max(scale);
                    held.view = held.view.clone().zoom_range(min..=max).zoomed_to(scale);
                    held.actual_pixels = true;
                }
            });
        }
        let name = format.map_or("", |format| format.name).to_uppercase();
        let estimate = match held.shown.as_ref().and_then(|shown| shown.estimate) {
            Some(SizeEstimate::Proxy(bytes)) => words.estimate.fill(&[("size", self.units.file_size(bytes).as_str())]),
            Some(SizeEstimate::Exact(bytes)) => self.units.file_size(bytes),
            None => words.no_estimate.as_str().to_owned(),
        };
        Text::new(words.preview_line.fill(&[("format", name.as_str()), ("estimate", estimate.as_str())]))
            .role(TypeRole::Caption)
            .shade(Shade::Muted)
            .show(ui);
    }
}

/// Shows `body` in a field named `name`.
fn row(ui: &mut Ui, name: &Label, salt: &str, mut body: impl FnMut(&mut Ui)) {
    Field::new(name.clone()).id_salt(salt).show(ui, |ui, _| body(ui));
}

/// A check box named `name` over `value`.
fn check(ui: &mut Ui, name: &Label, salt: &str, value: &mut bool) {
    if let Some(checked) = Checkbox::new(Bind::given(*value)).label(name.clone()).id_salt(salt).show(ui).value().copied() {
        *value = checked;
    }
}

/// A select of `entries` in a field named `name`, over `value`.
fn choose<T: craft_behavior::Value>(ui: &mut Ui, name: &Label, salt: &str, entries: &[Entry<T>], value: &mut T) {
    row(ui, name, salt, |ui| {
        if let Some(picked) = Select::new(name.clone(), Bind::given(value.clone()), entries).show(ui).value().cloned() {
            *value = picked;
        }
    });
}

/// One preset row per name, keyed by it.
fn name_rows(names: &&[String], _: &Env) -> Vec<PresetRow<String>> {
    names.iter().map(|name| PresetRow::item(name.clone(), name.clone(), 0)).collect()
}
