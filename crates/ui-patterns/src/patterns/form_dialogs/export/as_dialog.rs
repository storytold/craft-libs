//! `ExportAsDialog`: File, Export, Export As. The settings are on the left (the format, its options, metadata, colour
//! profile and image size); the preview with the size estimate is on the right. The dialog never encodes: it
//! reports the revision of the settings it wants a preview for and shows the answer the app gives back.

use super::{
    ExportAsAsset, ExportAsResult, ExportAsRow, ExportAsRowEstimate, ExportAsRowResult, ExportAsRows, ExportAsset, ExportAssetOutput, ExportFormat,
    ExportFormatDefaults, ExportMetadata, ExportOptions, ExportPreview, ExportProfile, ExportSize, ExportWords, Revisions, ScaleRow, ScaleSize,
    SizeEstimate, export_file_name, size_error_label,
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
use crate::contract::{
    Bind, CollectionEvent, ColumnSpec, Entry, NoValue, Outcome, Props as _, Remember as _, SaveKey, Scroll, SelectMode, Show as _,
    ShowCollection as _, ShowContainer as _, Sizing, SpaceAction, ToggleColumn,
};

use crate::display::{Shade, Text};

use crate::form::{Field, FieldGroup, SliderField, SliderFieldLayout};

use crate::layout_components::{Row, Stack};
use crate::list::{List, ListRow, ThumbSize, ToggleCell, ToggleState};

use crate::patterns::form_dialogs::size_model::merged_pixels;
use crate::patterns::form_dialogs::{
    EXPORT_MAX_SCALE, FormDialog, FormOutput, HostRequests, LinkedSize, MAX_DOCUMENT_SIDE, PreviewPane, PreviewRequest, PreviewState, PreviewView,
    Resample, ResetFooter, ResetPick, SizeError, SizingWords, resize_from_scale_up_to,
};
use crate::pickers::Select;
use crate::primitives::IconSpec;
use crate::runtime::env::{Env, Label, UnitKind, Units};

use crate::runtime::overlay::CloseReason;
use crate::sections::Section;
use crate::style::TypeRole;
use crate::text::{NumberField, NumberPick};

use craft_behavior::{ColumnKey, ColumnWidth, EditEvent, EditedPart, Mixed, PixelSize, Selection, keyed, newer_or_start};

use craft_theme::variant::Tone;
use egui::{Pos2, Rect, Response, Ui};

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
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
/// The most rows an asset list shows at once before it scrolls them in a well of its own.
const DEFAULT_ASSET_ROWS: u16 = 10;

/// The column of an asset row's tick box.
const TICK: ColumnKey = ColumnKey::new("tick");
/// The column of an asset row's name, which is the row's label.
const ROW_NAME: ColumnKey = ColumnKey::new("rowName");
/// The column of an asset row's format.
const ROW_FORMAT: ColumnKey = ColumnKey::new("rowFormat");
/// The column of an asset row's width and height.
const ROW_SIZE: ColumnKey = ColumnKey::new("rowSize");
/// The column of an asset row's size estimate.
const ROW_ESTIMATE: ColumnKey = ColumnKey::new("rowEstimate");
/// The whole of a thumbnail's texture.
const WHOLE: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));

/// What one row of the asset list shows as text: the asset's name, and for an asset with pixels the name of the
/// format its row exports with, the size those settings give that asset and the estimate the app answered for them.
/// An asset with no pixels shows nothing beside its name.
#[derive(Clone, Debug, Default, Hash)]
struct RowText {
    name: String,
    format: String,
    dimensions: String,
    estimate: String,
}

/// The Quality scale a format's row offers: the format's own steps when it declares them, else the
/// 1 to 100 percent scale every format has used until now.
fn quality_range(format: &ExportFormat) -> std::ops::RangeInclusive<f64> {
    let steps = format.quality_steps();
    f64::from(*steps.start())..=f64::from(*steps.end())
}

/// `quality` held to the Quality steps of `format`.
fn held_quality(format: &ExportFormat, quality: u8) -> u8 {
    let steps = format.quality_steps();
    quality.clamp(*steps.start(), *steps.end())
}

/// The captions under the two ends of a format's own Quality scale; none on the percent scale.
fn quality_marks(format: &ExportFormat, words: &ExportWords) -> Vec<(f64, Label)> {
    if format.quality_scale.is_none() {
        return Vec::new();
    }
    let steps = format.quality_steps();
    vec![(f64::from(*steps.start()), words.quality_low.clone()), (f64::from(*steps.end()), words.quality_high.clone())]
}

/// The output size as the Scale, Width and Height fields edit it, with the warning and the error of its last edit.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SizeEdit {
    size: ExportSize,
    /// See [`Held::inexact`].
    inexact: bool,
    error: Option<SizeError>,
    /// See [`Held::edited`].
    edited: Option<SizeField>,
    /// Whether the sides are linked. Constrain Proportions sets it, and the size fields read it.
    lock: bool,
}

/// A field that edits the output size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SizeField {
    Scale,
    Width,
    Height,
}

impl SizeEdit {
    /// The size `start` with what another control changed since the edit `left` the size, where `now` is the current size.
    /// When the sides were linked in the meantime, the height follows the width. The warning and the error of an edit that
    /// another field made in the meantime stay, also where that edit is rounded to the size that the sides had.
    fn merged(start: &Self, left: &Self, now: &Self, source: PixelSize) -> Self {
        let current = now.size.output(source);
        let opening = start.size.output(source);
        let merged = merged_pixels(opening, left.size.output(source), current, left.lock && now.lock);
        // Two scales can give the same pixels, so a stored size that nothing else changed comes back as it was.
        let is_unchanged = now.size == left.size;
        if merged == current && !is_unchanged {
            return *now;
        }
        let is_linked_since = now.lock && !left.lock;
        let mut next = if is_unchanged || merged == opening {
            // Linking the sides can change the warning too. It belongs to the size that the edit left.
            let is_edited_since = !is_linked_since && (now.edited, now.inexact, now.error) != (left.edited, left.inexact, left.error);
            let last = if is_edited_since { now } else { start };
            SizeEdit { size: start.size, lock: now.lock, ..*last }
        } else {
            SizeEdit { size: ExportSize::pixels(merged.width, merged.height), ..*now }
        };
        if is_linked_since && matches!(next.size, ExportSize::Pixels { .. }) {
            next.constrain(source);
        }
        next
    }

    /// Sets the size to `scale` percent of `source`. The flag `held` is true when the scale was held to its limits.
    fn set_scale(&mut self, source: PixelSize, scale: f64, held: bool) {
        self.edited = Some(SizeField::Scale);
        match resize_from_scale_up_to(source, scale, EXPORT_MAX_SCALE) {
            Ok(_) => *self = SizeEdit { size: ExportSize::Scale(scale), inexact: held || inexact_scale(source, scale), error: None, ..*self },
            Err(error) => self.error = Some(error),
        }
    }

    /// Sets the width, or the height, to `typed` pixels, and the other side to match while the sides are linked. The side
    /// is held to the linked limit: 200 pixels wide on a 1 × 4001 source is 74. The flag `held` is true when the field
    /// held the number to its range.
    fn set_side(&mut self, source: PixelSize, is_width: bool, typed: f64, held: bool) {
        let lock = self.lock;
        let (own, other) = if is_width { (source.width, source.height) } else { (source.height, source.width) };
        let (_, max) = side_range(own, other, lock);
        let side = typed.round().min(max);
        let mut linked = linked_at(source, self.size.output(source), lock);
        if is_width {
            linked.set_width(side);
        } else {
            linked.set_height(side);
        }
        let ratio = f64::from(other.max(1)) / f64::from(own.max(1));
        let inexact = held || typed.round() > max || rounded(typed) || (lock && rounded(side * ratio));
        let PixelSize { width, height, .. } = linked.pixels();
        let edited = Some(if is_width { SizeField::Width } else { SizeField::Height });
        *self = SizeEdit { size: ExportSize::pixels(width, height), inexact, error: None, edited, lock };
    }

    /// Links the sides again: the height follows the width.
    fn constrain(&mut self, source: PixelSize) {
        let size = self.size.output(source);
        let width = f64::from(size.width);
        let mut linked = linked_at(source, size, true);
        linked.set_width(width);
        let pixels = linked.pixels();
        // The linked height is also held back when it had to be cut to the limit.
        let wanted = width * f64::from(source.height.max(1)) / f64::from(source.width.max(1));
        let inexact = rounded(wanted) || wanted.round() != f64::from(pixels.height);
        *self = SizeEdit { size: ExportSize::pixels(pixels.width, pixels.height), inexact, error: None, lock: true, ..*self };
    }
}

/// The linked width and height of a `source` size that is now `size`.
fn linked_at(source: PixelSize, size: PixelSize, lock: bool) -> LinkedSize {
    let mut linked = LinkedSize::new(source);
    linked.lock(false);
    linked.set_width(f64::from(size.width));
    linked.set_height(f64::from(size.height));
    linked.lock(lock);
    linked
}

/// What the running edits of the settings keep between passes. They belong to the row whose settings the dialog shows: when
/// another row is selected, they start anew, so a cancel never puts a setting of one row into another.
#[derive(Clone, Default)]
struct RowEdits {
    /// The size from before a running edit of the Scale, the Width and the Height field, which a cancel puts back.
    size: [EditedPart<SizeEdit>; 3],
    /// For the Width and the Height field, the number of a running edit and the output size that it gave. The field shows
    /// that number until the edit ends, also where the linked limit gives a smaller side.
    side_typed: [Option<(ExportSize, f64)>; 2],
    /// The format, the quality and Lossless from before a pick in the Format list.
    format: EditedPart<(String, u8, bool)>,
    quality: EditedPart<u8>,
    bits: EditedPart<u8>,
    resample: EditedPart<Resample>,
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
    /// The field of the last size edit, which `inexact` and `error` describe. `None` while no field has set the size.
    edited: Option<SizeField>,
    /// The size the last pass ended with: a different one at the next pass came from Reset or a preset, which are
    /// exact sizes, so the warning of the earlier edit no longer applies.
    size_seen: Option<ExportSize>,
    edits: RowEdits,
    /// The view of the preset picker.
    picker: PresetState<String>,
    /// Which row's settings the form's value holds, counted from 0; unused without an asset list.
    value_row: usize,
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
            edited: None,
            size_seen: None,
            edits: RowEdits::default(),
            picker: PresetState::default(),
            value_row: 0,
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
    /// The rows whose size estimate the app should measure, when the dialog shows an asset list
    /// ([`rows`](ExportAsDialog::rows)): each entry names the asset and the settings to measure, and the dialog asks
    /// for a row once per change of its settings. An asset with no pixels is asked for nothing. The app answers with
    /// [`HostedExportAs::set_row_estimate`].
    pub wanted_estimates: Vec<ExportAsRowEstimate>,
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
///   turns Cancel into Reset, which restores the selected row's own opening settings when the dialog draws an
///   [`asset list`](ExportAsDialog::rows) and the value the dialog opened with when it draws none. Export asks the app
///   for a file
///   to write (`ExportAsOutput::requests`), or a folder with more than one Scale All row, and the dialog stays open
///   until the app answers with the path. Without [`folder_export`](ExportAsDialog::folder_export), more than one row,
///   or more than one ticked asset, refuses Export with a note. An export of several files ([`files`](ExportAsDialog::files)) asks for a folder
///   too where the app can write one.
/// - Settings: the dialog opens on the value in the bind, fitted to the document, and writes its edits back.
/// - Previews: whenever the settings change, `wanted_preview` carries a new revision. The app encodes a proxy and
///   gives it back with `preview`; a size estimate shows at once ("≈ 1.2 MB"), and the app may follow with an exact
///   one for the same revision.
/// - Several assets ([`rows`](ExportAsDialog::rows)): the dialog draws a list on its left, one row per asset with its
///   tick box, thumbnail, name, format, size and estimate. The arrow keys move which row is selected and Space flips
///   that row's tick box; the settings and the preview are the selected row's, and the row shows them as they change.
///   An asset with no pixels says so where the preview is, and a row that is not ticked carries a warning mark that
///   says the image will not be exported. Export asks for a folder when more than one row is ticked, and the answer
///   carries each ticked row with the settings it exports with.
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
    /// pass (a field edited before the dialog was first shown is not the Reset target). With an
    /// [`asset list`](ExportAsDialog::rows) the rows carry their own opening settings, and Reset restores the selected
    /// row's.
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
    /// The assets of an export of several assets: one row each, and which row the settings edit. `None` draws no list,
    /// which is how every caller of [`new`](ExportAsDialog::new) works today.
    #[prop]
    rows: Option<Bind<'a, ExportAsRows>>,
    /// The most rows the asset list shows at once: past this it is as tall as its first rows and scrolls the rest in a
    /// well of its own, so a long list stays in the dialog and its last row is reached by the wheel. A list of no rows
    /// is not a shape this dialog has: unset, or a count below one, ten rows.
    #[prop]
    max_rows: Option<u16>,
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
            rows: None,
            max_rows: None,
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
            mut rows,
            max_rows,
            mut assets,
            filed: filed_outside,
        } = self;
        let env = Env::of(ui);
        let words = env.words::<ExportWords>();
        // A frame can run the body twice: the library lives in a cell the passes share, and `events` collects the edits
        // of both passes (the first pass alone gets the frame's input).
        let library = presets.as_mut().map(|bind| RefCell::new(read_bind(bind).unwrap_or_default()));
        // The row list and the asset list live in cells the passes share. The row list wins when both are given:
        // the two lists are mutually exclusive, and a caller that gives both gets the rows.
        let rows_cell = rows.as_mut().map(|bind| RefCell::new(read_bind(bind).unwrap_or_default()));
        let row_listed = rows_cell.as_ref().is_some_and(|cell| !cell.borrow().rows.is_empty());
        // The estimates the list asked the app for in this frame, in the passes it runs.
        let asked = RefCell::new(Vec::new());
        let events = RefCell::new(Vec::new());
        // The asset list lives in a cell the passes share too, so a tick of the first pass shows in the second.
        let asset_list = assets.as_mut().map(|bind| RefCell::new(read_bind(bind).unwrap_or_default())).filter(|_| !row_listed);
        let listed = asset_list.as_ref().is_some_and(|list| !list.borrow().is_empty());
        let pass = Pass {
            formats: &formats,
            methods: &methods,
            source: Cell::new(source),
            words: &words,
            sizing: env.words::<SizingWords>(),
            units: env.units(),
            defaults,
            library: library.as_ref(),
            events: &events,
            asked: &asked,
            list_id: ui.scope_id().with("export-as-rows"),
            max_rows: max_rows.filter(|rows| *rows > 0).unwrap_or(DEFAULT_ASSET_ROWS),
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
        // With an asset list the settings belong to the rows, so what Reset restores belongs to a row too: the
        // settings the selected row opened with, fitted to that row's own asset, whether or not the caller gave
        // opening settings. The caller's opening settings stand for a dialog over one file and for a list with no
        // rows in it.
        let row_opening = rows_cell.as_ref().and_then(|cell| {
            let held = cell.borrow();
            held.rows.get(held.selected.min(held.rows.len().saturating_sub(1))).map(|row| (row.asset.options.clone(), row.asset.source))
        });
        if let Some((options, asset)) = row_opening {
            dialog = dialog.opening(options.fitted(&formats, &methods, asset));
        } else if let Some(opening) = opening {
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
            let first = form.first();
            if first {
                let last = remember.as_ref().and_then(|key| form.saved::<Option<ExportOptions>>(key).clone());
                *values = opened_options(values.clone(), last, &formats, &methods, source);
                if let Some(cell) = rows_cell.as_ref() {
                    // Each row opens with the settings the app gave it, fitted to the row's own asset.
                    let mut held_rows = cell.borrow_mut();
                    for row in held_rows.rows.iter_mut() {
                        row.options = row.options.clone().fitted(&formats, &methods, row.asset.source);
                    }
                }
            }
            // The ticked row ids of the row list or the ticked asset ids of the asset list, `None` without a list.
            let selection = || match rows_cell.as_ref().filter(|_| row_listed) {
                Some(cell) => Some(ticked_row_ids(&cell.borrow())),
                None => asset_list.as_ref().filter(|_| listed).map(|list| ticked_ids(&list.borrow())),
            };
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
            // The row of the row list whose settings this pass edits; `None` without a row list.
            let mut editing = None;
            // The selected row's asset has no pixels: the preview's place says so.
            let mut empty = false;
            Row::new().fill().show(ui, |ui, _| {
                if let Some(cell) = rows_cell.as_ref().filter(|_| row_listed)
                    && !cell.borrow().rows.is_empty()
                {
                    // While the save dialog is open the rows and ticks stay as the request was filed for.
                    Stack::new().show(ui, |ui, _| {
                        ui.add_enabled_ui(!saving, |ui| pass.row_list(ui, cell));
                    });
                    // The list ran first, so the settings, the preview and the answer follow the row it selected.
                    let at = pass.row_of(cell);
                    pass.source.set(cell.borrow().rows[at].asset.source);
                    // The row's settings are the value the form edits. They are read when the row changes rather than
                    // in every pass: settings a host or a Reset put into the value stay, and the pass that follows
                    // writes them into the row. A pass that edits nothing still writes its value back into the row,
                    // so the value must hold the selected row's settings before it does.
                    if first || held.value_row != at {
                        *values = cell.borrow().rows[at].options.clone();
                    }
                    if !first && held.value_row != at {
                        // Another asset is selected: the picture and estimate shown belong to the one before, and the
                        // app is asked for this one's even when its settings equal the other's. The size error a
                        // rejected edit left, the size warning and the running edits belong to that one before too:
                        // the new row's own settings are valid, and a cancel leaves them as they are.
                        held.shown = None;
                        held.error = None;
                        held.inexact = false;
                        held.edited = None;
                        held.edits = RowEdits::default();
                        held.revisions.renew();
                    }
                    held.value_row = at;
                    editing = Some(at);
                    empty = cell.borrow().rows[at].asset.empty;
                } else if let Some(list) = asset_list.as_ref().filter(|_| listed) {
                    // While the save dialog is open the ticks stay as the request was filed for.
                    Stack::new().sizing(Sizing::FillHeight).scroll(Scroll::vertical()).id_salt("assets").show(ui, |ui, _| {
                        ui.add_enabled_ui(!saving, |ui| pass.asset_list(ui, values, list.borrow_mut().as_mut_slice()));
                    });
                }
                Stack::new().sizing(Sizing::FillHeight).scroll(Scroll::vertical()).id_salt("settings").show(ui, |ui, _| {
                    FieldGroup::new(words.title.clone()).show(ui, |ui, _| pass.settings(ui, values, &mut held));
                });
                // A measuring pass edits nothing, so it writes nothing back into the row either.
                if let (Some(cell), Some(at)) = (rows_cell.as_ref().filter(|_| row_listed), editing)
                    && !crate::runtime::measure::active(ui.ctx())
                    && let Some(row) = cell.borrow_mut().rows.get_mut(at)
                {
                    row.options.clone_from(values);
                }
                Stack::new().fill().id_salt("preview").show(ui, |ui, _| pass.preview(ui, values, &mut held, empty));
            });
            let (exportable, chosen) = if row_listed {
                let held_rows = rows_cell.as_ref().map(|cell| cell.borrow());
                let written = written_options(values, held_rows.as_deref());
                let exportable = exports(&written, folder_export);
                if !exportable && !written.is_empty() {
                    // Nothing ticked is refused without a note: each unticked row says it is not exported.
                    let note = if written.len() > 1 { &words.folder_needed_assets } else { &words.folder_needed };
                    Text::new(note.clone()).role(TypeRole::Caption).tone(Tone::Bad).show(ui);
                }
                (exportable, true)
            } else if listed {
                let ticked_now = asset_list.as_ref().map_or(0, |list| list.borrow().iter().filter(|asset| asset.export).count());
                let sizes_fit = folder_export || values.scale_all.len() <= 1;
                let assets_fit = folder_export || ticked_now <= 1;
                if !sizes_fit {
                    Text::new(words.folder_needed.clone()).role(TypeRole::Caption).tone(Tone::Bad).show(ui);
                }
                if !assets_fit {
                    Text::new(words.folder_needed_assets.clone()).role(TypeRole::Caption).tone(Tone::Bad).show(ui);
                }
                let chosen = ticked_now > 0;
                if !chosen {
                    Text::new(words.no_assets.clone()).role(TypeRole::Caption).tone(Tone::Bad).show(ui);
                }
                (sizes_fit && assets_fit, chosen)
            } else {
                // One file: the sizes rule alone, as before any list.
                (folder_export || values.scale_all.len() <= 1, true)
            };
            // An asset with no pixels has nothing to preview. The layout can measure the row again. Publish the
            // revision from the live form pass.
            if !empty
                && !crate::runtime::measure::active(ui.ctx())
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
            let held_rows = rows_cell.as_ref().map(|cell| cell.borrow());
            let written = written_options(options, held_rows.as_deref());
            // The ticked assets of the asset list write files of their own too: more than one of them writes a
            // folder, past the `files` the export writes before Scale All.
            requests.request_path(save_request(&formats, &written, options, &file_name, files.max(ticked), folder_export, &words));
        }
        let result = accepted.zip(answered.into_inner()).map(|(options, (path, list))| {
            let listed_rows = rows_cell.as_ref().map(|cell| cell.borrow());
            answer_of(options, source, path, remember, listed_rows.as_deref(), &list)
        });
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
        if let (Some(bind), Some(cell)) = (rows.as_mut(), rows_cell) {
            write_bind(bind, cell.into_inner());
        }
        ExportAsOutput {
            response,
            closed,
            result,
            wanted_preview: wanted.into_inner(),
            requests,
            presets: events,
            wanted_estimates: asked.into_inner(),
        }
    }
}

/// The settings of the files Export writes: the ticked rows' of an asset list, in the list's order, and `options` for a
/// dialog over one file or over a list of no rows.
fn written_options<'o>(options: &'o ExportOptions, listed: Option<&'o ExportAsRows>) -> Vec<&'o ExportOptions> {
    match listed.filter(|rows| !rows.rows.is_empty()) {
        Some(rows) => rows.ticked().map(|row| &row.options).collect(),
        None => vec![options],
    }
}

/// Whether Export may go on for the `written` settings: something is ticked, and where the app cannot write a folder,
/// one file is written with one size.
fn exports(written: &[&ExportOptions], folder_export: bool) -> bool {
    !written.is_empty() && (folder_export || (written.len() == 1 && written[0].scale_all.len() <= 1))
}

/// The save dialog Export asks for: the name with the extension and filter of the format the written files have; a
/// folder when any written row has more than one Scale All row, or when the export writes several files (`files`, a
/// layer export of more than one layer, or more than one ticked row), where the app can write a folder. The first
/// written row's settings give the format of a single file; `options` stand where none is written.
fn save_request(
    formats: &[ExportFormat],
    written: &[&ExportOptions],
    options: &ExportOptions,
    file_name: &str,
    files: usize,
    folder_export: bool,
    words: &ExportWords,
) -> PathRequest {
    if written.iter().any(|written| written.scale_all.len() > 1) || (folder_export && (files > 1 || written.len() > 1)) {
        return PathRequest::new(SAVE_KEY, PathKind::Folder);
    }
    let options = written.first().copied().unwrap_or(options);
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

/// The ids of the ticked rows of `rows`, in the list's order.
fn ticked_row_ids(rows: &ExportAsRows) -> Vec<String> {
    rows.ticked().map(|row| row.asset.id.clone()).collect()
}

/// What Export answers with: the confirmed options, the chosen path, the output size, the rows of a row-list export,
/// the ticked ones of an asset list each at its own size, and the options to remember when the dialog has a key.
/// The rows are the ticked ones, in the list's order, each with the settings the user confirmed for it and its size
/// from its own asset; an export over one file has none. The single-file size and outputs describe the row the
/// settings edit — with a row list that row's own asset, the same asset its entry in the rows is measured from —
/// and the document's size otherwise.
fn answer_of(
    options: ExportOptions,
    source: PixelSize,
    path: PathBuf,
    remember: Option<SaveKey>,
    listed: Option<&ExportAsRows>,
    assets: &[ExportAsset],
) -> ExportAsResult {
    let rows = listed.map_or_else(Vec::new, |rows| {
        rows.ticked()
            .map(|row| ExportAsRowResult {
                id: row.asset.id.clone(),
                size: row.options.output_size(row.asset.source),
                outputs: row.options.outputs(row.asset.source),
                options: row.options.clone(),
            })
            .collect()
    });
    let assets = assets
        .iter()
        .filter(|asset| asset.export)
        .map(|asset| ExportAssetOutput {
            id: asset.id.clone(),
            size: options.asset_output_size(source, asset.size),
            outputs: options.asset_outputs(source, asset.size),
        })
        .collect();
    let source = listed.and_then(|rows| rows.rows.get(rows.selected.min(rows.rows.len().saturating_sub(1)))).map_or(source, |row| row.asset.source);
    ExportAsResult {
        size: options.output_size(source),
        outputs: options.outputs(source),
        rows,
        assets,
        remember: remember.map(|key| (key, options.clone())),
        options,
        path,
    }
}

/// An [`ExportAsDialog`] the [`DialogHost`](crate::dialog::DialogHost) owns. It keeps the settings and the app's
/// preview, keeps the preview and save requests until the app takes them, and finishes with the result when the save
/// dialog's path comes back. With [`rows`](HostedExportAs::rows) it also keeps the row list: one row per asset, the
/// selected row's settings, the tick boxes and the size estimates the app has been asked for; with
/// [`assets`](HostedExportAs::assets) it keeps the artboards list, one shared set of settings over the ticked ones.
///
/// ```ignore
/// host.open(HostedExportAs::new("poster", PixelSize::new(1200, 800), ExportOptions::default()));
/// // each pass: wanted_preview() -> encode -> set_preview(preview);
/// // pick_path() -> file dialog -> answer_path(key, path), or cancel_requests() when the user cancels it
/// ```
///
/// ```ignore
/// host.open(HostedExportAs::new("poster", PixelSize::new(1200, 800), options).rows(rows));
/// // each pass: wanted_preview() and wanted_estimates() -> the app's answers;
/// // asset_rows() reads which rows are ticked and what each row exports with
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
    /// The row list, as the user left it; `None` over one file.
    rows: Option<ExportAsRows>,
    /// How many rows of that list the dialog shows at once before it scrolls them
    /// ([`ExportAsDialog::max_rows`]).
    max_rows: Option<u16>,
    /// The row estimates the app has not taken yet.
    estimates: Vec<ExportAsRowEstimate>,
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
            rows: None,
            max_rows: None,
            estimates: Vec::new(),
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

    /// Opens with one row per asset ([`ExportAsRows`]) in a list on the dialog's left: the settings and the preview
    /// follow the selected row, a tick box decides which rows Export writes, and Export asks for a folder where more
    /// than one row is ticked. Each row starts ticked unless its asset has no pixels, and with the settings the asset
    /// carries, fitted to that asset; holding Alt and pressing Reset puts those settings back into the row that is
    /// selected, and into no other. The asset ids must be unique ([`ExportAsAsset::id`]): what an app calls its assets
    /// may repeat — a layers panel holds layers of the same name — so the host passes ids its names do not share. The
    /// list shows ten rows at a time and scrolls the rest in a well of its own; [`max_rows`](Self::max_rows) changes
    /// that. It is the row list, beside [`assets`](Self::assets), the document's artboards: the two lists are
    /// mutually exclusive, and a caller that gives both gets the rows.
    #[must_use]
    pub fn rows(mut self, assets: impl IntoIterator<Item = ExportAsAsset>) -> Self {
        self.rows = Some(ExportAsRows::new(assets));
        self
    }

    /// Shows at most `rows` of the row list at once; past that the list is as tall as its first `rows` rows and
    /// scrolls the rest itself ([`ExportAsDialog::max_rows`]). A count below one reads as the default of ten, and
    /// without [`rows`](Self::rows) there is no list to bound.
    #[must_use]
    pub fn max_rows(mut self, rows: u16) -> Self {
        self.max_rows = Some(rows);
        self
    }

    /// The row list as the user left it, `None` when the dialog was opened over one file: which rows are ticked,
    /// what each row exports with, and which row the settings edit.
    pub fn asset_rows(&self) -> Option<&ExportAsRows> {
        self.rows.as_ref()
    }

    /// The rows whose size estimate the app should measure: the asset's id and the settings to measure them for.
    /// Returned once per change of a row's settings; an asset with no pixels is asked for nothing. Answer with
    /// [`set_row_estimate`](Self::set_row_estimate).
    pub fn wanted_estimates(&mut self) -> Vec<ExportAsRowEstimate> {
        std::mem::take(&mut self.estimates)
    }

    /// The app's estimate for row `id`, measured for `options`: the row shows it while it still holds those settings,
    /// and waits ("…") while it holds settings the app has been asked for and has not answered. An answer of `None`
    /// says the app cannot measure the row: it shows the no-estimate mark. An answer for settings the row no longer
    /// holds does nothing.
    pub fn set_row_estimate(&mut self, id: &str, options: &ExportOptions, estimate: Option<SizeEstimate>) {
        if let Some(rows) = self.rows.as_mut()
            && let Some(asked) = rows.estimates.iter_mut().find(|asked| asked.id == id && &asked.asked == options)
        {
            asked.estimate = estimate;
            asked.answered = true;
        }
    }

    /// The assets the export can write as files of their own, with their opening ticks ([`ExportAsDialog::assets`]).
    /// The artboards list, beside [`rows`](Self::rows), the assets each with their own settings.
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

    /// The settings the dialog shows: with an asset list, the selected row's.
    pub fn options(&self) -> &ExportOptions {
        &self.options
    }

    /// The preview to make, when the settings changed since the last call. Returned once. With an asset list a request
    /// is also made when another row is selected, even with equal settings: the preview is of the selected row's
    /// asset ([`rows`](Self::rows)), and an asset with no pixels is asked for none.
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
        // The row list decides what Export may write by its ticked rows; the artboards list by its own ticks.
        if self.rows.is_some() {
            let written = written_options(&self.options, self.rows.as_ref());
            if !exports(&written, self.folder_export) {
                return None;
            }
        } else {
            if !self.folder_export && (self.options.scale_all.len() > 1 || self.ticked() > 1) {
                return None;
            }
            // A list with no asset ticked has nothing to write.
            if !self.assets.is_empty() && self.ticked() == 0 {
                return None;
            }
        }
        let Some(path) = self.path.clone() else {
            if !self.saving {
                let words = Env::of_root(ctx).words::<ExportWords>();
                if self.rows.is_some() {
                    let written = written_options(&self.options, self.rows.as_ref());
                    let request = save_request(&self.formats, &written, &self.options, &self.file_name, self.files, self.folder_export, &words);
                    self.requests.request_path(request);
                } else {
                    // The ticked artboards are files of their own: more than one of them writes a folder.
                    let written = written_options(&self.options, None);
                    let files = self.files.max(self.ticked());
                    self.requests.request_path(save_request(
                        &self.formats,
                        &written,
                        &self.options,
                        &self.file_name,
                        files,
                        self.folder_export,
                        &words,
                    ));
                }
                self.saving = true;
                self.filed = Some(match self.rows.as_ref().filter(|rows| !rows.rows.is_empty()) {
                    Some(rows) => Some(ticked_row_ids(rows)),
                    None => (!self.assets.is_empty()).then(|| ticked_ids(&self.assets)),
                });
            }
            return None;
        };
        Some(answer_of(self.options.clone(), self.source, path, self.remember.clone(), self.rows.as_ref(), &self.assets))
    }

    /// Waiting while the save dialog Export asked for is open.
    fn held_state(&self) -> Option<HeldOk> {
        self.saving.then_some(HeldOk::Waiting)
    }

    /// The options by their serde keys, the path (`path`, null until one was answered or set). With a row list the
    /// selected row's id is `row` and the ids of the ticked rows, in the list's order, are `ticked` (both null
    /// without a list); with an asset list the ids of the ticked assets in the list's order are `assets`.
    fn json_fields(&self) -> Option<serde_json::Value> {
        let mut fields = serde_fields(&self.options)?;
        if let serde_json::Value::Object(map) = &mut fields {
            let path = self.path.as_ref().map_or(serde_json::Value::Null, |path| serde_json::Value::String(path.to_string_lossy().into_owned()));
            map.insert("path".to_owned(), path);
            let row = self
                .rows
                .as_ref()
                .and_then(|rows| rows.rows.get(rows.selected))
                .map_or(serde_json::Value::Null, |row| serde_json::Value::String(row.asset.id.clone()));
            map.insert("row".to_owned(), row);
            let ticked = self.rows.as_ref().map_or(serde_json::Value::Null, |rows| {
                serde_json::Value::Array(rows.ticked().map(|row| serde_json::Value::String(row.asset.id.clone())).collect())
            });
            map.insert("ticked".to_owned(), ticked);
            if !self.assets.is_empty() {
                let ticked = self.assets.iter().filter(|asset| asset.export).map(|asset| serde_json::Value::String(asset.id.clone())).collect();
                map.insert("assets".to_owned(), serde_json::Value::Array(ticked));
            }
        }
        Some(fields)
    }

    /// Sets an option as the serde round trip takes it, the path to a string, or, with a list, the rows or assets to
    /// tick. A `resample` method the list does not offer, and an id no row or asset has, are refused. With a row list
    /// the option fields edit the selected row, and `row` selects the row with that id; `ticked` takes the array of
    /// ids of the rows to tick, and unticks the others; an id the list has no row for refuses the whole value. With
    /// an asset list, `assets` takes the ticked assets to a list of their ids. A path set here is used as given,
    /// without the save dialog: for an export of more than one file (several Scale All rows, layers or ticked
    /// assets) it has to name a folder, as [`ExportAsResult::path`] says.
    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        if field == "path" {
            let path = value.as_str().filter(|path| !path.is_empty()).ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
            self.path = Some(PathBuf::from(path));
            return Ok(());
        }
        // The save request was filed for the rows and ticks as they stood (a file or a folder): they stay as they
        // were while the save dialog is open and until the dialog has taken its answer, so a row or a tick does not
        // move under the request. The path stays writable, for the host's answer.
        if self.saving || self.answering {
            return Err(FieldRefusal::Inactive.message(field));
        }
        if field == "row" {
            let id = value.as_str().filter(|id| !id.is_empty()).ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
            let refusal = || FieldRefusal::Rejects(&value).message(field);
            let Some(rows) = self.rows.as_mut() else { return Err(refusal()) };
            let Some(at) = rows.rows.iter().position(|row| row.asset.id == id) else { return Err(refusal()) };
            rows.selected = at;
            if let Some(row) = rows.rows.get(at) {
                self.options = row.options.clone();
            }
            return Ok(());
        }
        if field == "ticked" {
            let refusal = || FieldRefusal::Rejects(&value).message(field);
            let ids: Vec<&str> = value.as_array().and_then(|ids| ids.iter().map(serde_json::Value::as_str).collect()).ok_or_else(refusal)?;
            let Some(rows) = self.rows.as_mut() else { return Err(refusal()) };
            if ids.iter().any(|id| !rows.rows.iter().any(|row| row.asset.id == *id)) {
                return Err(refusal());
            }
            for row in &mut rows.rows {
                row.ticked = ids.contains(&row.asset.id.as_str());
            }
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
        set_serde_field(&mut self.options, field, value)?;
        // The selected row owns the settings the pass reads back, so an answer set here reaches that row and no other.
        if let Some(rows) = self.rows.as_mut()
            && let Some(row) = rows.rows.get_mut(rows.selected)
        {
            row.options.clone_from(&self.options);
        }
        Ok(())
    }

    /// Sets the fields in turn, each over the values the ones before it left. A refusal puts back the options, the
    /// path, the rows and the assets as they were before the first: no value sets a path back to none, and an option
    /// set again would reach the row the list selected.
    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, serde_json::Value)]) -> Result<(), String> {
        let before = (self.options.clone(), self.path.clone(), self.rows.clone(), self.assets.clone());
        for (field, value) in fields {
            if let Err(refusal) = self.set_json_field(ctx, field, value.clone()) {
                (self.options, self.path, self.rows, self.assets) = before;
                return Err(refusal);
            }
        }
        Ok(())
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
            rows: self.rows.as_mut().map(Bind::bound),
            max_rows: self.max_rows,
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
        self.estimates.extend(std::mem::take(&mut shown.wanted_estimates));
        if let Some(wanted) = shown.wanted_preview {
            self.wanted = Some(wanted);
        }
        // The selected row's asset has no pixels, so the dialog asks nothing for it: a request an earlier selection
        // filed is not this row's and is dropped, that `wanted_preview` cannot hand it out.
        if self.rows.as_ref().is_some_and(|rows| rows.rows.get(rows.selected).is_some_and(|row| row.asset.empty)) {
            self.wanted = None;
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
    /// The size the settings, the preview and the answer are for: the document's, or the selected asset's once the
    /// asset list has run in this pass.
    source: Cell<PixelSize>,
    words: &'p ExportWords,
    sizing: std::sync::Arc<SizingWords>,
    units: Units,
    defaults: ExportFormatDefaults,
    /// The bound saved presets; `None` shows no preset row.
    library: Option<&'p RefCell<PresetLibrary<ExportOptions>>>,
    /// Each preset edit of the frame.
    events: &'p RefCell<Vec<NamedPresetEvent<String>>>,
    /// The row estimates the list asked the app for in the frame.
    asked: &'p RefCell<Vec<ExportAsRowEstimate>>,
    /// The id of the asset list, so the collection keeps its lead and its layout from pass to pass.
    list_id: egui::Id,
    /// The most rows the asset list shows at once before it scrolls them in a well of its own.
    max_rows: u16,
    /// The asset list when one is shown: its ticked assets are what is written, not the document.
    assets: Option<&'p RefCell<Vec<ExportAsset>>>,
}

impl Pass<'_> {
    /// The row the asset list has selected, kept inside the rows the app gave.
    fn row_of(&self, cell: &RefCell<ExportAsRows>) -> usize {
        let rows = cell.borrow();
        rows.selected.min(rows.rows.len().saturating_sub(1))
    }

    /// The text `row` shows: its asset's name, and for an asset with pixels the name of the format its settings pick,
    /// the size those settings give that asset and the estimate the app answered for the settings the row holds.
    /// `asked_by_id` holds the list's estimate entries, grouped by the asset id they belong to.
    fn row_text(&self, row: &ExportAsRow, asked_by_id: &HashMap<&str, Vec<&ExportAsRowEstimate>>) -> RowText {
        let words = self.words;
        let asset = &row.asset;
        if asset.empty {
            return RowText { name: asset.name.clone(), ..RowText::default() };
        }
        let format = self
            .formats
            .iter()
            .find(|format| format.id == row.options.format)
            .or(self.formats.first())
            .map_or_else(String::new, |format| format.name.to_uppercase());
        let size = row.options.output_size(asset.source);
        let dimensions = words.dimensions.fill(&[
            ("width", self.units.number(f64::from(size.width), 0..=0).as_str()),
            ("height", self.units.number(f64::from(size.height), 0..=0).as_str()),
        ]);
        let asked = asked_by_id.get(asset.id.as_str()).and_then(|entries| entries.iter().rev().find(|asked| asked.asked == row.options));
        let estimate = match asked.and_then(|asked| asked.estimate) {
            Some(SizeEstimate::Proxy(bytes)) => words.estimate.fill(&[("size", self.units.file_size(bytes).as_str())]),
            Some(SizeEstimate::Exact(bytes)) => self.units.file_size(bytes),
            // The app answered that it cannot measure the row: the mark the preview line shows for no estimate.
            None if asked.is_some_and(|asked| asked.answered) => words.no_estimate.as_str().to_owned(),
            // Asked for and not answered yet: the mark the footer note shows while it waits. An empty asset is asked
            // for nothing, and its row shows no estimate at all.
            None => words.estimating.as_str().to_owned(),
        };
        RowText { name: asset.name.clone(), format, dimensions, estimate }
    }

    /// The asset list on the dialog's left: one row per asset, each with its tick box, picture, name, format, size and
    /// estimate. The arrow keys move which row is selected — the row the settings beside the list edit — and Space
    /// flips the selected row's tick box, as does a press on the box. A row that is not ticked carries a warning mark
    /// that says the image will not be exported; an asset with no pixels has no picture, format, size or estimate.
    /// The list shows [`max_rows`](ExportAsDialog::max_rows) rows at a time and scrolls the rest in a well of its own.
    /// Each row whose settings have no estimate yet is asked of the app, once.
    fn row_list(&self, ui: &mut Ui, cell: &RefCell<ExportAsRows>) {
        let words = self.words;
        let (rows, estimates) = {
            let held = cell.borrow();
            (held.rows.clone(), held.estimates.clone())
        };
        // The id is the only handle a row, its estimate answer and its result share (`ExportAsAsset::id`), so the
        // entries the app has been asked for are grouped by it: a panel of a few hundred layers asks for its
        // estimates, keeps them and shows them in a pass over its rows, not one over every pair of row and entry.
        let mut asked_by_id: HashMap<&str, Vec<&ExportAsRowEstimate>> = HashMap::new();
        for asked in &estimates {
            asked_by_id.entry(asked.id.as_str()).or_default().push(asked);
        }
        let texts: Vec<RowText> = rows.iter().map(|row| self.row_text(row, &asked_by_id)).collect();
        // The list measures its Content columns from the text its rows hold and keeps that measure while its rows are
        // the same set — so the text is what says the set is the same. An estimate the app answers after the dialog
        // opened, a format the user picked while another row was selected and a unit the app switched to all change
        // what a row holds, and the column holding it has to be measured again. A stamp that changes starts the lead
        // over, which this list survives: its selection is bound below, and the lead comes back from that selection.
        let stamp = {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(&rows.len(), &mut hasher);
            for (row, text) in rows.iter().zip(&texts) {
                std::hash::Hash::hash(&row.ticked, &mut hasher);
                std::hash::Hash::hash(text, &mut hasher);
            }
            std::hash::Hasher::finish(&hasher)
        };
        let columns = vec![
            ColumnSpec::toggle(TICK, Label::Empty, ToggleColumn::sweepable()),
            ColumnSpec::new(ROW_NAME, Label::Empty, ColumnWidth::fill(1.0)),
            ColumnSpec::new(ROW_FORMAT, Label::Empty, ColumnWidth::Content),
            ColumnSpec::new(ROW_SIZE, Label::Empty, ColumnWidth::Content),
            ColumnSpec::new(ROW_ESTIMATE, Label::Empty, ColumnWidth::Content),
        ];
        let order: Vec<usize> = (0..rows.len()).collect();
        let names: Vec<String> = texts.iter().map(|text| text.name.clone()).collect();
        let ticked: Vec<bool> = rows.iter().map(|row| row.ticked).collect();
        let source = keyed(&order[..], |at: &usize| *at)
            .with_text(move |at: &usize| Cow::Owned(names[*at].clone()))
            .with_toggled(move |at: &usize, column: &ColumnKey| *column == TICK && ticked[*at]);
        let selected = cell.borrow().selected.min(rows.len().saturating_sub(1));
        let mut selection = if rows.is_empty() { Selection::default() } else { Selection::single(selected) };
        let out = List::<usize>::new(words.assets.clone())
            .id(self.list_id)
            .select(SelectMode::Single)
            .allow_empty(false)
            .arrows_select(true)
            .header(false)
            .space(SpaceAction::ToggleCell)
            .sizing(Sizing::FillWidth)
            .max_rows(self.max_rows)
            .rows_stamp(stamp)
            .columns(columns)
            .selection(Bind::bound(&mut selection))
            .show_items(ui, &source, &mut |at, icx| {
                let row = &rows[*at];
                let text = &texts[*at];
                let asset = &row.asset;
                let mut item = ListRow::new(text.name.clone()).cells(icx.cells()).state(icx.row.clone()).toggle(ToggleCell::check(
                    TICK,
                    ToggleState::of(row.ticked),
                    asset.name.clone(),
                ));
                if let (false, Some(texture)) = (asset.empty, asset.thumbnail) {
                    item = item.thumb(ThumbSize::Small, move |paint, rect| paint.picture(texture.id, rect, WHOLE, 0.0));
                }
                if !asset.empty {
                    item =
                        item.cell(ROW_FORMAT, text.format.clone()).cell(ROW_SIZE, text.dimensions.clone()).cell(ROW_ESTIMATE, text.estimate.clone());
                }
                if !row.ticked {
                    item = item.trailing_icon(IconSpec::svg(IconId::new("warning")), words.row_not_exported.clone());
                }
                item
            });
        let mut held = cell.borrow_mut();
        if let Some(at) = selection.items.first().copied() {
            held.selected = at;
        }
        for event in out.events {
            if let CollectionEvent::Toggle(edit) = event
                && let Some(toggle) = edit.value()
                && let Some(row) = held.rows.get_mut(toggle.key)
            {
                row.ticked = toggle.on;
            }
        }
        // An entry lives while the row of its id still holds the settings it was asked for; a row whose settings have
        // no entry yet is asked for one, once. Both questions go by the id rather than across the other list.
        let mut options_of: HashMap<&str, Vec<&ExportOptions>> = HashMap::new();
        for row in &rows {
            options_of.entry(row.asset.id.as_str()).or_default().push(&row.options);
        }
        held.estimates.retain(|asked| options_of.get(asked.id.as_str()).is_some_and(|options| options.contains(&&asked.asked)));
        let missing: Vec<(String, ExportOptions)> = held
            .rows
            .iter()
            .filter(|row| !row.asset.empty)
            .filter(|row| !asked_by_id.get(row.asset.id.as_str()).is_some_and(|asked| asked.iter().any(|entry| entry.asked == row.options)))
            .map(|row| (row.asset.id.clone(), row.options.clone()))
            .collect();
        for (id, options) in missing {
            let asked = ExportAsRowEstimate { id, asked: options, estimate: None, answered: false };
            self.asked.borrow_mut().push(asked.clone());
            held.estimates.push(asked);
        }
    }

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
                    let size = options.asset_output_size(self.source.get(), asset.size);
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
        Section::fixed(words.file_settings.clone()).id_salt("file").show(ui, |ui, _| format = self.file_settings(ui, options, &mut held.edits));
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
    fn file_settings(&self, ui: &mut Ui, options: &mut ExportOptions, edits: &mut RowEdits) -> Option<&ExportFormat> {
        let words = self.words;
        let chosen = self.formats.iter().position(|format| format.id == options.format).unwrap_or(0);
        let entries: Vec<Entry<usize>> = self.formats.iter().enumerate().map(|(at, format)| Entry::new(at, format.name)).collect();
        Field::new(words.format.clone()).id_salt("format").show(ui, |ui, _| {
            let picked = Select::new(words.format.clone(), Bind::given(chosen), &entries).show(ui);
            // A format sets the quality and Lossless too. Escape puts all three back, except what the app set since.
            let mut part = (options.format.clone(), options.quality, options.lossless);
            let edited = &mut edits.format;
            edited.take_in(&part, |start, left, now| {
                let format = newer_or_start(&start.0, &left.0, &now.0);
                let mut quality = newer_or_start(&start.1, &left.1, &now.1);
                // A quality that the app set for the other format is held to the steps of the format from before.
                if quality != start.1
                    && let Some(format) = self.formats.iter().find(|known| known.id == format)
                {
                    quality = held_quality(format, quality);
                }
                (format, quality, newer_or_start(&start.2, &left.2, &now.2))
            });
            let base = options.clone();
            let wrote = edited.land(&picked.events.clone().map(Some), false, &mut part, |part, at| {
                if self.formats.get(at).is_some_and(|format| format.id != part.0) {
                    let mut switched = base.clone();
                    (switched.format, switched.quality, switched.lossless) = part.clone();
                    self.switch(&mut switched, at);
                    *part = (switched.format, switched.quality, switched.lossless);
                }
            });
            if wrote {
                (options.format, options.quality, options.lossless) = part;
            }
        });
        let now = self.formats.iter().position(|format| format.id == options.format).unwrap_or(chosen);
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
                let marks = quality_marks(format, words);
                let field = if marks.is_empty() { field } else { field.marks_labelled(marks) };
                let field = field.show(ui);
                let set = |quality: &mut u8, value: f64| *quality = value.round().clamp(*range.start(), *range.end()) as u8;
                if edits.quality.land_entry(&field.edit.events, &mut options.quality, newer_or_start, set) {
                    // The app can change the format during the edit, so a restored quality is held to the steps too.
                    options.quality = held_quality(format, options.quality);
                }
            });
        }
        if !format.bits.is_empty() {
            let entries: Vec<Entry<u8>> = std::iter::once(Entry::new(0, words.auto.clone()))
                .chain(format.bits.iter().map(|bits| Entry::new(*bits, bits.to_string())))
                .collect();
            choose(ui, &words.bits, "bits", &entries, &mut edits.bits, &mut options.bits);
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
                        *options = item.value.clone().fitted(self.formats, self.methods, self.source.get());
                        held.error = None;
                        held.inexact = false;
                        held.edited = None;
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
                if let Some(size) = Select::new(name, Bind::given(row.size), &sizes).show(ui).landed().copied() {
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
        let clamp = |quality: u8| held_quality(format, quality);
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
        let source = self.source.get();
        if held.size_seen.is_some_and(|seen| seen != options.size) {
            held.inexact = false;
            held.edited = None;
        }
        let size = options.output_size(source);
        let scale = match options.size {
            ExportSize::Scale(scale) => scale,
            ExportSize::Pixels { width, .. } => f64::from(width) / f64::from(source.width.max(1)) * PERCENT,
        };
        let top_scale = max_scale(source);
        let mut edit = SizeEdit { size: options.size, inexact: held.inexact, error: held.error, edited: held.edited, lock: options.lock_aspect };
        // Each field takes in what the fields before it changed in this pass.
        let merged = |start: &SizeEdit, left: &SizeEdit, now: &SizeEdit| SizeEdit::merged(start, left, now, source);
        let RowEdits { size: [scale_edit, width_edit, height_edit], side_typed: [width_typed, height_typed], .. } = &mut held.edits;
        let presets: Vec<Entry<NumberPick>> =
            SCALE_PRESETS.iter().map(|&scale| Entry::new(NumberPick::Number(scale), format!("{}%", self.units.number(scale, 0..=0)))).collect();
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
            let scale_held = field.out_of_range.is_some() || picked.is_some_and(|picked| picked > top_scale);
            let set = |edit: &mut SizeEdit, scale: f64| edit.set_scale(source, scale.clamp(1.0, top_scale), scale_held);
            scale_edit.take_in(&edit, merged);
            scale_edit.land(&field.edit.events, field.empty_draft, &mut edit, set);
            if let Some(picked) = picked {
                set(&mut edit, picked);
            }
        });
        let lock = options.lock_aspect;
        let sides = [
            ("width", &words.width, size.width, true, (width_edit, width_typed)),
            ("height", &words.height, size.height, false, (height_edit, height_typed)),
        ];
        for (salt, name, pixels, is_width, (side_edit, side_typed)) in sides {
            let (own, other) = if is_width { (source.width, source.height) } else { (source.height, source.width) };
            let (min, max) = side_range(own, other, lock);
            let value = side_typed.filter(|(size, _)| *size == options.size).map_or(f64::from(pixels), |(_, typed)| typed);
            // The range reaches up to the value shown, so a valid Scale result just above the linked limit (75 pixels on
            // a 1 × 4001 source at 7498 percent) is left alone until the side is edited.
            let top = max.max(value);
            row(ui, name, salt, |ui| {
                let field = NumberField::new(name.clone(), Bind::given(Some(value)))
                    .unit_kind(UnitKind::Pixels)
                    .step(UnitKind::Pixels.step())
                    .range(min..=top)
                    .show(ui);
                let held = field.out_of_range.is_some();
                side_edit.take_in(&edit, merged);
                side_edit.land(&field.edit.events, field.empty_draft, &mut edit, |edit, typed| edit.set_side(source, is_width, typed, held));
                match field.edit.events.last() {
                    Some(EditEvent::Update { value: Some(typed), .. }) if !field.empty_draft => *side_typed = Some((edit.size, *typed)),
                    Some(_) => *side_typed = None,
                    None => {}
                }
            });
        }
        let mut constrain = options.lock_aspect;
        check(ui, &words.constrain, "constrain", &mut constrain);
        if constrain != options.lock_aspect {
            options.lock_aspect = constrain;
            if constrain {
                edit.constrain(source);
            }
        }
        options.size = edit.size;
        held.inexact = edit.inexact;
        held.error = edit.error;
        held.edited = edit.edited;
        held.size_seen = Some(options.size);
        let methods = Resample::entries(&self.sizing, self.methods);
        choose(ui, &self.sizing.resample, "resample", &methods, &mut held.edits.resample, &mut options.resample);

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

    /// The preview pane with the format and size line under it. For the row of an asset with no pixels, the pane shows
    /// that in the picture's place instead of a picture.
    fn preview(&self, ui: &mut Ui, options: &ExportOptions, held: &mut Held, empty: bool) {
        let words = self.words;
        let format = self.formats.iter().find(|format| format.id == options.format);
        // A file without transparency previews with no checkerboard, which would read as transparent parts it lacks.
        let opaque = !(options.transparency && format.is_some_and(|format| format.transparency));
        let state = match (empty, held.shown.as_ref()) {
            (true, _) => PreviewState::Failed(words.image_empty.clone()),
            (false, Some(shown)) => shown.state.clone(),
            (false, None) => PreviewState::Pending(None),
        };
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
                    let size = options.output_size(self.source.get());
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
        if empty {
            // An asset with no pixels has no format, size or estimate to name.
            return;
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

/// A select of `entries` in a field named `name`, over `value`, whose running gesture is in `edited`.
fn choose<T: craft_behavior::Value + Copy>(ui: &mut Ui, name: &Label, salt: &str, entries: &[Entry<T>], edited: &mut EditedPart<T>, value: &mut T) {
    row(ui, name, salt, |ui| {
        let picked = Select::new(name.clone(), Bind::given(*value), entries).show(ui);
        edited.land_entry(&picked.events, value, newer_or_start, |value, picked| *value = picked);
    });
}

/// One preset row per name, keyed by it.
fn name_rows(names: &&[String], _: &Env) -> Vec<PresetRow<String>> {
    names.iter().map(|name| PresetRow::item(name.clone(), name.clone(), 0)).collect()
}
