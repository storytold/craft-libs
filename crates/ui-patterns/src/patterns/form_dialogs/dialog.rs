//! `ParamDialog`: a dialog from a parameter list, with an optional preview, and `HostedParamDialog`, the same dialog
//! owned by a `DialogHost`. A command form is a `ParamDialog` without a preview.

use super::fields::{DialogFields, FieldValue};
use crate::patterns::presets::{
    NameCheck, NamedPresetEvent, NamedPresetRow, PickerField, PresetError, PresetEvent, PresetFns, PresetKind, PresetPicker, PresetRow, PresetSource,
    PresetWords,
};
use crate::runtime::requests::{ColorRequest, EyedropperRequest, HostAnswer, ListingRequest, PathRequest};

use super::form::{FormDialog, FormDialogWords};
use super::host_requests::HostRequests;
use super::param::{Param, ParamKind, edited_rows, fill_defaults, open_added_rows, open_fields, set_color_field};
use super::preview::{PagerStep, PaneOverlay, PanePager, PreviewPane, PreviewState, PreviewView, PreviewZoom};

use super::rows::{AccessLink, AccessRelay, AccessShare, ParamRows, ParamRowsOutput, RadioLayout};

use crate::contract::{
    Bind, BodyCx, CanvasGesture, CollectionEvent, Gap, NoValue, Outcome, Politeness, Props as _, Remember as _, Sampler as _, SaveKey, Show as _,
    ShowCollection as _, ShowContainer as _,
};

use crate::dialog::{
    Alert, ButtonPlace, Dialog, DialogId, DialogResult, DialogStack, DrawnColors, FieldRefusal, FooterHooks, HeldAnswer, HeldOk, HoldsOk,
    StackDialog, dialog_id, whole_number,
};

use crate::display::{Shade, Text};
use crate::form::{AfterSlider, SliderFieldLayout};
use crate::layout::RowAlign;
use crate::layout_components::{Row, Stack};
use crate::notices::{Notice, NoticeLayout};
use crate::style::DataColor;
use crate::tabs::{DialogTabLook, Tab, TabStrip};

use crate::primitives::ContentPainterCx;
use crate::runtime::env::{Env, Label};
use crate::text::RangeAlert;
use craft_behavior::{CanvasTransform, DisplayOrder, EditEvent, ItemSource, Mixed, SelectionChange};

use crate::runtime::memory::Lifetime;

use crate::runtime::overlay::CloseReason;
use crate::runtime::words::CommonWords;
use crate::sections::{DialogRole, FooterButton};

use crate::contract::{CaptionColumn, LabelScheme};
use craft_theme::Srgba;
use craft_theme::variant::Tone;
use egui::{Context, Id, Pos2, Rect, Response, Ui, Vec2};
use serde_json::Value;

use std::borrow::Cow;
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

craft_ui::words! {
    /// The words of the parameter dialog beside the common OK and Cancel.
    pub struct ParamDialogWords {
        reset: "paramDialog.reset" = "Reset";
        presets: "paramDialog.presets" = "Preset";
    }
}

/// How a parameter dialog arranges its rows, its preview pane and its buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum ParamLayout {
    /// The preview pane to the right of the rows, under the zoom row. A dialog that previews has its buttons in a
    /// column beside the body, with the Preview check box under them.
    #[default]
    Beside,
    /// The preview pane under the rows, under the zoom row. A dialog that previews has its buttons in a column beside
    /// the body, with the Preview check box under them: Photoshop's filter dialogs.
    Below,
    /// One column: each slider row stacked (the label and the number field with its unit on one line, a full-width
    /// slider under them), then the preview pane with the zoom row under it, and the buttons across the foot with the
    /// Preview check box at their start: PhotoCraft's filter dialogs. The other rows keep the form's label and control
    /// columns.
    Stacked,
    /// A document dialog, as production's: the captions at the row start with their control right after them, the
    /// option groups shaded, the preview pane under the rows and the buttons across the foot.
    Document,
}

impl ParamLayout {
    /// Where a dialog that previews stands its buttons: in a column beside the body, or across the foot.
    fn button_place(self) -> ButtonPlace {
        if matches!(self, ParamLayout::Stacked | ParamLayout::Document) { ButtonPlace::Foot } else { ButtonPlace::Side }
    }

    /// How the range rows arrange their slider and number field.
    fn sliders(self) -> SliderFieldLayout {
        match self {
            ParamLayout::Stacked => SliderFieldLayout::Stacked,
            ParamLayout::Beside | ParamLayout::Below | ParamLayout::Document => SliderFieldLayout::Inline,
        }
    }

    /// The label scheme the rows take, when the layout sets one.
    fn labels(self) -> Option<LabelScheme> {
        (self == ParamLayout::Document).then_some(LabelScheme::Inline)
    }
}

/// The layout a [`ParamDialog`] takes when it names none: set once for an app on the root's values
/// (`RootEnv::values`), so every dialog of the app lays out alike.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
pub struct DialogLayout(pub ParamLayout);

impl crate::runtime::env::EnvValue for DialogLayout {
    fn root() -> Self {
        DialogLayout::default()
    }
}

/// How a form dialog's own words read: its fixed section headings, the caption over a stacked radio group and its
/// read-only notes no caption names. Set once for an app on the root's values (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum FormLook {
    /// A section heading in the section role with its rule, a radio group's caption quiet, and a note in the normal
    /// ink inset as a field's text.
    #[default]
    Standard,
    /// Every heading and caption plain label text in the normal ink with no rule (`HeaderStrength::Subheading`), and a
    /// note in the muted ink at the caption size: FilmCraft's dialogs.
    Plain,
}

impl crate::runtime::env::EnvValue for FormLook {
    fn root() -> Self {
        FormLook::Standard
    }
}

/// One tab of a tabbed [`ParamDialog`]: a title and the rows it shows.
///
/// A read-only tab shows its rows' values without controls; its note is an inline `Notice` (`Tone::Info`) above them.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ParamTab {
    /// The tab's title.
    pub title: Label,
    /// The tab's rows.
    pub params: Vec<Param>,
    /// A note shown above the rows of a read-only tab.
    pub note: Option<Label>,
    /// Whether the rows show their values without controls.
    pub read_only: bool,
    /// The tab's key: the tab gets the automation key `<dialog key>.tab.<key>`, or `.tab.<index>` without one.
    pub key: Option<String>,
}

impl ParamTab {
    /// A tab titled `title` with the rows `params`.
    pub fn new(title: impl Into<Label>, params: Vec<Param>) -> Self {
        ParamTab { title: title.into(), params, note: None, read_only: false, key: None }
    }

    /// Sets the tab's key, which names it in the dialog's automation keys.
    #[must_use]
    pub fn key(self, key: impl Into<String>) -> Self {
        ParamTab { key: Some(key.into()), ..self }
    }

    /// The tab as a read-only one, with `note` above its rows.
    #[must_use]
    pub fn read_only(self, note: Option<Label>) -> Self {
        ParamTab { note, read_only: true, ..self }
    }
}

/// The tab titles of a tabbed dialog as an item source, keyed by position.
struct Titles<'t>(&'t [ParamTab]);

impl DisplayOrder<usize> for Titles<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|tab| Cow::Borrowed(tab.title.as_str()))
    }
}

impl ItemSource<usize> for Titles<'_> {}

/// The tab a tabbed dialog without a `tab` binding shows while it is open.
#[derive(Clone, Default)]
struct OpenTab(usize);

/// The shared rows, then the rows of every tab: their values open, validate and answer together, whichever tab shows.
/// The rows of a read-only tab are disabled here, so automation cannot set what the user cannot edit.
fn every_param<'p>(params: Cow<'p, [Param]>, tabs: &[ParamTab]) -> Cow<'p, [Param]> {
    if tabs.is_empty() {
        return params;
    }
    let mut every = params.into_owned();
    every.extend(tabs.iter().flat_map(|tab| tab.params.iter().cloned().map(move |param| if tab.read_only { param.disabled() } else { param })));
    Cow::Owned(every)
}

/// Where a tabbed dialog's own `params` go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SharedRows {
    /// Above the tab strip.
    #[default]
    Above,
    /// Under the shown tab's rows.
    Below,
}

/// The host's drawing over a hosted preview pane's picture, kept by the host between passes ([`PaneOverlay`] runs once).
pub type SharedOverlay = Arc<dyn Fn(&ContentPainterCx, CanvasTransform, Rect) + Send + Sync>;

/// What a parameter dialog answers with at OK.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ParamResult {
    /// The accepted tab, or zero for a form without tabs.
    pub tab: usize,
    /// The accepting extra button's id, or none for OK and automation confirmation.
    pub button: Option<String>,
    /// The dialog's key: the command the values are for.
    pub key: String,
    /// The values the user confirmed, keyed by parameter.
    pub fields: DialogFields,
    /// The id of the dialog that filed the result, instance ids included, so a family's step names the dialog that
    /// answered. `HostedParamDialog` sets it; a `ParamDialog` shown on its own has no host id and leaves `Id::NULL`.
    pub id: DialogId,
    remember: Option<(SaveKey, Lifetime, DialogFields)>,
}

impl ParamResult {
    /// Stores the values of a dialog built with [`ParamDialog::remember`] for the next open. The app calls it after
    /// its command succeeds, so a failed command leaves the previous values; without a remember key it does nothing.
    pub fn remember(&self, ctx: &Context) {
        if let Some((key, lifetime, values)) = &self.remember {
            let values = Some(values.clone());
            match lifetime {
                Lifetime::Run => crate::runtime::memory::set_run_value::<Option<DialogFields>>(ctx, key, values),
                _ => crate::runtime::memory::set_saved_value::<Option<DialogFields>>(ctx, key, values),
            }
        }
    }
}

/// What a parameter dialog keeps while it is open: the view of the preview pane.
#[derive(Clone, Default)]
struct Live {
    /// `None` until the pane first shows: it opens with the dialog's `preview_view`.
    view: Option<PreviewView>,
}

/// What a parameter dialog reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct ParamDialogOutput {
    pub(super) scope: Option<egui::Id>,
    accepted_tab: usize,
    accepting_button: Option<String>,
    pub(super) footer_action: Option<String>,
    /// The dialog's response.
    pub response: Response,
    /// How the dialog closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
    /// The answer, the pass the dialog closed as OK.
    pub result: Option<ParamResult>,
    /// The rows' output of this pass, with the colour, path and eyedropper requests; `None` when the dialog is closed.
    pub rows: Option<ParamRowsOutput>,
    /// OK, or an extra button that accepts the values, was pressed over the emptied text of a row that alerts when empty
    /// ([`Param::alert_when_empty`]), in this pass: the row has its value back and the dialog stays open. The host shows
    /// the invalid-entry alert ([`Alert::invalid_entry`]).
    pub emptied: Option<RangeAlert>,
    /// The values after a pass that changes them, opens the dialog, or picks either Reset button. A Reset pick
    /// includes the restored values even when they equal the binding's current values. A `values` binding that
    /// does not write through applies these values.
    pub values: Option<DialogFields>,
    /// Whether the Preview check box is on: the host renders the preview while it is. Holding the box to compare
    /// leaves it as it was until the release.
    pub preview_on: bool,
    /// Whether the Preview check box is on and held: the host shows the unfiltered picture in the preview pane while
    /// it is.
    pub comparing: bool,
    /// The point of the preview picture a click landed on this pass (`PreviewOutput::clicked`): an eyedropper on the
    /// preview samples there.
    pub preview_click: Option<Pos2>,
    /// The id of the extra footer button or the row's button pressed this pass (`ParamDialog::extra_buttons`,
    /// `CustomContext::request_action`, `Param::action`).
    pub action: Option<String>,
    /// The preset edits of this pass: Apply, Create, Rename and Delete from the presets row (`ParamDialog::presets`).
    pub presets: Vec<NamedPresetEvent<String>>,
    /// The help link a row's button reported in this pass.
    pub help_link: Option<String>,
    /// The step the preview pager took this pass (`ParamDialog::preview_pager`).
    pub preview_step: Option<PagerStep>,
    /// The picture point at the centre of the view the preview pane drew this pass; `None` without a preview.
    pub(crate) preview_centre: Option<Pos2>,
}

impl Outcome for ParamDialogOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A dialog from a parameter list: one row per [`Param`], the Preview check box when it
/// [`previews`](ParamDialog::previews), with a preview pane when the host gives a picture, and OK, Cancel, extra
/// buttons and a footer note.
///
/// - Keys: Tab walks the fields, Enter is OK unless a field owns it, Escape cancels. Holding Alt turns Cancel into
///   Reset, which restores the values from when the dialog opened, with `reset_to`'s over them, and keeps the dialog
///   open. Keys added since the open (a host's own data without a row) go.
/// - Values: the `values` binding holds them; without one the dialog keeps its own between passes. The first pass
///   fills the parameters' defaults and, with `remember`, the values saved by [`ParamResult::remember`].
/// - Preview: a dialog that `previews` has the Preview check box; the host renders from the reported values while
///   `preview_on` (on the canvas, or as the picture it hands to `preview`), the unfiltered picture while `comparing`
///   (the Preview check box held down). Drag pans the picture, the zoom buttons scale it. The
///   [`layout`](ParamDialog::layout) places the pane and the buttons.
/// - Reset button: with [`reset_button`](ParamDialog::reset_button) the footer always shows a Reset button, which does
///   what Alt's Reset does.
/// - Footer: extra buttons keep the dialog open and report `ParamDialogOutput::action`. An `Alternative` extra
///   without `stays_open(true)` closes instead and accepts with its id in `ParamResult::button`. A `Cancel` extra
///   closes and cancels the dialog, like Cancel, and reports no action. Custom row requests share the action channel.
///   [`footer_note`](ParamDialog::footer_note) is a muted line at the start edge.
/// - Tabs: with [`tabs`](ParamDialog::tabs) a `TabStrip` shows the tab titles and the shown tab's rows; the dialog's
///   own `params` are the shared rows, above the strip or under the tab's rows ([`SharedRows`]). Every tab's values
///   open, validate and answer together. The `tab` binding says which tab shows.
/// - Read-only: [`read_only`](ParamDialog::read_only) shows the values without controls, has one button and no Alt
///   reset, and answers with no values whichever way it closes.
/// - A command form is a dialog with no preview and no remember key.
#[must_use = "show the dialog with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct ParamDialog<'a> {
    key: String,
    title: Label,
    params: Cow<'a, [Param]>,
    /// The tabs of a tabbed dialog; `params` are then the shared rows. A `TabStrip` of the app's `DialogTabLook` shows the titles
    /// and the shown tab's rows. Every tab's values open, validate and answer together.
    #[prop]
    tabs: Vec<ParamTab>,
    /// Where the shared rows go: above the tab strip, or under the shown tab's rows.
    #[prop]
    shared_rows: SharedRows,
    /// Binds the shown tab to `tab`.
    #[prop]
    tab: Option<Bind<'a, usize>>,
    /// Whether the dialog shows the values only: an OK-only footer and no Alt reset.
    #[prop]
    read_only: bool,
    /// Passed on to `Dialog::title_note`.
    #[prop(into)]
    title_note: Option<Label>,
    /// Binds the values to `values`.
    #[prop(name = "values")]
    bound: Option<Bind<'a, DialogFields>>,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    /// Saves the values under `key` when the app calls [`ParamResult::remember`], and opens with them.
    #[prop]
    remember: Option<SaveKey>,
    /// How long the values `remember` keeps live; without `remember` it does nothing.
    #[prop]
    remember_for: Lifetime,
    /// The named presets row above the rows.
    #[prop]
    presets: Option<ParamPresets<'a>>,
    /// Whether OK can be pressed; Enter does nothing while it cannot.
    #[prop]
    ok_enabled: bool,
    /// Why OK is disabled: the tooltip of the disabled button.
    #[prop]
    ok_reason: Option<Label>,
    /// The values the host refuses field by field, by row key: each row shows its reason under its control in the
    /// error tone and its control reads invalid, and OK is off while any is refused. A refusal of the whole form is
    /// [`HostedParamDialog::refuse`].
    #[prop]
    field_refusals: Vec<(String, Label)>,
    /// The accepting button's key part under the dialog's key, as [`FormDialog::ok_key`]: `ok` unless named.
    #[prop]
    ok_key: &'static str,
    /// The accepting button's label when it is not OK.
    #[prop]
    ok_label: Option<Label>,
    /// OK keeps the primary look in a footer at the start edge (`FormDialog::accent_ok`).
    #[prop]
    accent_ok: bool,
    /// The start places of OK and Cancel (`button_places`).
    button_places: Option<(u8, u8)>,
    /// The second button's label when it is not Cancel (Close, say).
    #[prop]
    cancel_label: Option<Label>,
    /// What OK does: its tooltip while it can be pressed ([`FormDialog::ok_hint`]).
    #[prop(into)]
    ok_hint: Option<Label>,
    /// What the second button does: its tooltip while it closes the dialog ([`FormDialog::cancel_hint`]).
    #[prop(into)]
    cancel_hint: Option<Label>,
    /// The title of the range alert a hosted dialog words for a clamped value ([`HostedParamDialog::take_range_alert`]);
    /// the dialog's title when not set. An app names itself here.
    #[prop(into)]
    alert_title: Option<Label>,
    /// Whether holding Alt turns the second button into Reset; the default is true.
    #[prop]
    alt_resets: bool,
    /// Whether the footer shows a Reset button ([`FormDialog::reset_button`]). A read-only dialog shows none.
    #[prop]
    reset_button: bool,
    /// Whether the dialog holds one outer gesture over its fields, from open to close.
    #[prop]
    outer_gesture: bool,
    /// Whether Cmd/Ctrl+Z and Shift+Cmd/Ctrl+Z step the dialog's own values ([`FormDialog::history`]).
    #[prop]
    history: bool,
    /// Whether the body owns its scrolling. Defaults to true for tabbed forms. Pass false when the
    /// tab contains ordinary form fields so the dialog scrolls them above the footer.
    #[prop]
    collection_body: Option<bool>,
    /// The values Reset sets over the values from when the dialog opened: keys it lacks take their opening value, and
    /// keys added since the open go.
    #[prop]
    reset_to: Option<DialogFields>,
    /// How the rows, the preview pane and the buttons are arranged.
    #[prop]
    layout: Option<ParamLayout>,
    /// In a document dialog ([`ParamLayout::Document`]), the captions share one column at the row start and the
    /// controls line up after it, a group of controls (a custom row) with its caption beside it rather than over it:
    /// production's Rotate Pages (Direction:, Pages: and Rotate: in a column). Off by default: each caption is as
    /// wide as its text, and a group row's caption heads it ([`CaptionColumn`]).
    #[prop]
    caption_column: bool,
    /// The gap between the rows, over the form's (`Gap::Row`): a looser one where an app's dialog stood its rows
    /// further apart (FilmCraft's AAF export and Export Frame, as production's egui windows did).
    #[prop]
    row_gap: Option<Gap>,
    /// App values the rows take over the app's ([`env`](ParamDialog::env)): one dialog's captions at the row start
    /// (FilmCraft's AAF export, `CaptionAlign::Start`).
    env_values: crate::runtime::env::AppValues,
    /// In a document dialog ([`ParamLayout::Document`]), how the radio rows arrange their caption and options:
    /// [`RadioLayout::Line`] by default.
    #[prop]
    radios: RadioLayout,
    /// Whether the title row has a close action.
    #[prop]
    closable: bool,
    /// While no value differs from the one the dialog opened with, a Close button stands in place of OK and Cancel. A
    /// [`reset_button`](ParamDialog::reset_button) stays beside it.
    #[prop]
    close_unchanged: bool,
    /// Whether an Enter no row takes answers OK, as [`FormDialog::enter_confirms`]; the default is true. Off, Enter in
    /// a value row only applies the typed value.
    #[prop]
    enter_confirms: bool,
    /// Whether the dialog opens with its first field focused whatever the root's `DialogFocus` says, as
    /// [`FormDialog::opens_on_field`]: a dialog that opens to be typed in (a rename).
    #[prop]
    opens_on_field: bool,
    /// Whether the dialog has the Preview check box: the host previews its values while the box is on.
    #[prop]
    previews: bool,
    /// The Preview check box's value; without it the dialog keeps it, and every open starts with the box on.
    #[prop]
    preview_on: Option<Bind<'a, bool>>,
    /// The picture the preview pane shows in a dialog that [`previews`](ParamDialog::previews); without one there is
    /// no pane.
    #[prop]
    preview: Option<PreviewState>,
    /// The view the preview pane opens with: its zoom, its zoom range and the levels its zoom buttons step through
    /// (`PreviewView::zoom_levels`). The dialog keeps the view from then on. Without one the pane opens at 100 % with
    /// its own levels; a document dialog's small picture ignores it.
    #[prop]
    preview_view: Option<PreviewView>,
    /// The preview pane's size, whatever the dialog's width (`PreviewPane::well_size`): a dialog whose preview is a
    /// fixed box. Without one the pane spans its column at the plot height; a document dialog's small picture ignores
    /// it.
    #[prop(quantity = "points, the host's measured preview box")]
    preview_size: Option<Vec2>,
    /// The pager row under the preview pane; its step comes back as `ParamDialogOutput::preview_step`.
    #[prop]
    preview_pager: Option<PanePager>,
    /// Optional document thumbnail width in points, bounded by the window; other layouts ignore it.
    #[prop(quantity = "points, from the host's document thumbnail preference")]
    document_preview_width: Option<f32>,
    /// The host's drawing over the picture of a `Ready` preview.
    #[prop(func = "FnOnce(&ContentPainterCx, CanvasTransform, Rect)")]
    preview_overlay: Option<PaneOverlay<'a>>,
    /// Multiplies the `Ready` preview picture's colours (`PreviewPane::tint`).
    #[prop]
    preview_tint: Option<DataColor>,
    /// Whether a click on the preview centres it on the point clicked (`PreviewPane::click_centres`); a dialog whose
    /// preview clicks pick a colour turns it off. The default is true. While it is on and the pane shows, a primary
    /// press on the dialog's [`canvas`](ParamDialog::canvas) passes the modal layer too: the image is the pane's
    /// locator.
    #[prop]
    click_centres: bool,
    /// The canvas the rows' droppers sample (`ParamRows::canvas`). While the dialog shows, its view stays usable under
    /// the modal layer (`Sampler::keep_view_open`), and while its preview pane centres on clicks a primary press on it
    /// passes (`Sampler::pass_canvas_gesture`): the app centres the pane on the point under it.
    #[prop]
    canvas: Option<egui::Id>,
    /// Extra footer buttons after OK and Cancel, each an id and a button. A button keeps the dialog open and reports
    /// an action. An `Alternative` button without `stays_open(true)` closes, accepts the values and names itself in
    /// `ParamResult::button`. A `Cancel` button closes and cancels the dialog and reports no action. An `Accept`
    /// button is disabled while OK is, so Enter does not pick it; use `DialogRole::Other` for an action that stays
    /// available.
    #[prop]
    extra_buttons: Vec<(String, FooterButton)>,
    /// The patterns the dialog's [`ParamKind::Pattern`] rows offer. A hosted dialog's build gives a source over
    /// owned inputs.
    #[prop]
    patterns: Option<PresetSource<'a, String>>,
    /// A muted line at the footer's start edge, left of the buttons (a file size estimate, say).
    #[prop(into)]
    footer_note: Option<Label>,
    /// A section under the rows that only reads the values (a monitor note).
    #[prop(func = "Fn(&mut Ui, &DialogFields)")]
    below: Option<BelowRows<'a>>,
    shaped: Option<Shaped<'a>>,
    /// The host's answers to the requests of earlier passes; the dialog writes them into its values first.
    #[prop]
    answers: Vec<HostAnswer>,
    /// Whether this pass drops a footer flip queued before a host Reset.
    #[prop(vis = "pub(crate)")]
    drop_footer_flip: bool,
    /// Marks the bound values as opened by the host with `opening`, so the first pass doesn't open them again and
    /// Reset restores `opening`.
    #[prop(vis = "pub(crate)")]
    values_opened: Option<DialogFields>,
    /// Centres the preview pane's view on the picture point `point` in this pass; without a picture it does nothing.
    #[prop(name = "centre_on", vis = "pub(crate)")]
    centre: Option<Pos2>,
    /// The colours the colour rows show in place of their values in this pass, by row key.
    #[prop(vis = "pub(crate)")]
    preview_colors: Vec<(String, Srgba)>,
    /// The color each color row draws in place of its own, for a host that previews how a color comes out (its
    /// nearest printable one); `None`, the default, draws each row's own color, or its previewed color while a preview
    /// lasts. Display only: the values, the color requests and the accessible values keep the rows' own colors
    /// ([`ParamRows::drawn_colors`]).
    /// A custom row draws it only for the colors it passes to
    /// [`CustomContext::drawn_color`](super::CustomContext::drawn_color).
    #[prop(optional)]
    drawn_colors: Option<DrawnColors>,
    /// OK files the values in `held` and the dialog stays open; a refusal shows until the values change.
    #[prop(vis = "pub(crate)")]
    held: Option<&'a mut HeldAnswer<DialogFields>>,
    /// The preset applied last, where a hosted dialog keeps it for automation; the dialog's memory does otherwise.
    #[prop(vis = "pub(crate)")]
    applied_preset: Option<&'a mut AppliedPreset>,
    /// The lines the host shows under the rows, after `below` ([`HostedParamDialog::set_notes`]).
    #[prop(vis = "pub(crate)")]
    host_notes: Vec<Label>,
    /// Whole automation keys of host notes, by index in `host_notes` ([`HostedParamDialog::set_note_key`]).
    #[prop(vis = "pub(crate)")]
    host_note_keys: Vec<(usize, Arc<str>)>,
}

/// What `ParamDialog::shaped` applies to the built [`Dialog`].
struct Shaped<'a>(Box<dyn FnOnce(Dialog<'a>) -> Dialog<'a> + 'a>);

type BelowRowsFn<'a> = Box<dyn Fn(&mut Ui, &DialogFields) + 'a>;

/// The named presets a [`ParamDialog`] offers above its rows: the preset rows, the values each applies, and the names
/// the user cannot rename or delete.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct ParamPresets<'a> {
    /// The listed presets, by name.
    pub rows: &'a [PresetRow<String>],
    /// The values each preset applies, by name.
    pub values: &'a [(String, DialogFields)],
    /// The names of the built-in presets, which `check_name` refuses.
    pub built_in: &'a [String],
}

impl<'a> ParamPresets<'a> {
    /// The presets `rows`, applying `values`, of which `built_in` cannot be renamed or deleted.
    pub fn new(rows: &'a [PresetRow<String>], values: &'a [(String, DialogFields)], built_in: &'a [String]) -> Self {
        ParamPresets { rows, values, built_in }
    }
}

/// What `ParamDialog::below` draws under the rows.
pub struct BelowRows<'a>(BelowRowsFn<'a>);

impl<'a> BelowRows<'a> {
    /// The section that runs `draw`.
    pub fn new(draw: impl Fn(&mut Ui, &DialogFields) + 'a) -> Self {
        BelowRows(Box::new(draw))
    }
}

impl<'a> ParamDialog<'a> {
    /// A dialog for `params`, titled `title`, answering for the command `key`.
    pub fn new(key: impl Into<String>, title: impl Into<Label>, params: impl Into<Cow<'a, [Param]>>) -> Self {
        ParamDialog {
            key: key.into(),
            title: title.into(),
            params: params.into(),
            tabs: Vec::new(),
            shared_rows: SharedRows::default(),
            tab: None,
            read_only: false,
            title_note: None,
            bound: None,
            open: None,
            remember: None,
            remember_for: Lifetime::default(),
            presets: None,
            ok_enabled: true,
            ok_reason: None,
            field_refusals: Vec::new(),
            ok_key: "ok",
            ok_label: None,
            accent_ok: false,
            cancel_label: None,
            ok_hint: None,
            cancel_hint: None,
            alert_title: None,
            alt_resets: true,
            reset_button: false,
            outer_gesture: false,
            history: false,
            collection_body: None,
            reset_to: None,
            layout: None,
            caption_column: false,
            row_gap: None,
            env_values: crate::runtime::env::AppValues::default(),
            button_places: None,

            radios: RadioLayout::Line,
            closable: true,
            close_unchanged: false,
            enter_confirms: true,
            opens_on_field: false,
            previews: false,
            preview_on: None,
            preview: None,
            preview_view: None,
            preview_size: None,
            preview_pager: None,
            document_preview_width: None,
            preview_overlay: None,
            preview_tint: None,
            click_centres: true,
            canvas: None,
            extra_buttons: Vec::new(),
            patterns: None,
            footer_note: None,
            below: None,
            shaped: None,
            answers: Vec::new(),
            drop_footer_flip: false,
            values_opened: None,
            centre: None,
            preview_colors: Vec::new(),
            drawn_colors: None,
            held: None,
            applied_preset: None,
            host_notes: Vec::new(),
            host_note_keys: Vec::new(),
        }
    }

    /// Changes the built [`Dialog`] before it shows, for the `Dialog` settings a form track needs and `ParamDialog`
    /// has no setter for (`Dialog::overlay`, say). It runs after the settings `ParamDialog` makes itself.
    pub fn shaped(mut self, shape: impl FnOnce(Dialog<'a>) -> Dialog<'a> + 'a) -> Self {
        self.shaped = Some(Shaped(Box::new(shape)));
        self
    }

    /// Sets app values for this dialog's rows over the app's own (`with_env` round the rows): a dialog that lays out its
    /// captions apart from the app's other dialogs.
    pub fn env(mut self, set: impl FnOnce(&mut crate::runtime::env::AppValues)) -> Self {
        set(&mut self.env_values);
        self
    }

    /// Stands OK at `ok` and Cancel at `cancel` in a footer row that orders by start places, the extra buttons at theirs
    /// (`FormDialog::button_places`).
    pub fn button_places(mut self, ok: u8, cancel: u8) -> Self {
        self.button_places = Some((ok, cancel));
        self
    }

    /// The answer OK gives with `fields`: with `remember`, it keeps the part of them the dialog saves.
    fn result(key: String, params: &[Param], remember: Option<SaveKey>, remember_for: Lifetime, fields: DialogFields) -> ParamResult {
        let remember = remember.map(|save| (save, remember_for, Self::remembered(params, &fields)));
        ParamResult { key, fields, remember, id: DialogId::NULL, button: None, tab: 0 }
    }

    /// Opens `values` for `params`: the `saved` values a remembering dialog keeps over them, then the defaults of
    /// the keys still missing, then the snapshot Reset restores. A saved pattern that is not among `patterns` any more
    /// is left out, so its row starts at its default.
    fn open_values(params: &[Param], patterns: &[PresetRow<String>], saved: Option<&DialogFields>, values: &mut DialogFields) {
        if let Some(saved) = saved {
            let offered = |value: &FieldValue| matches!(value, FieldValue::Text(id) if patterns.iter().any(|row| row.kind == PresetKind::Item && row.key == *id));
            let pattern_row = |name: &str| params.iter().any(|param| param.key == name && matches!(param.kind, ParamKind::Pattern { .. }));
            for (name, value) in Self::remembered(params, saved).iter() {
                if !pattern_row(name) || offered(value) {
                    values.set(name, value.clone());
                }
            }
        }
        open_fields(params, values);
    }

    /// The part of `fields` a remembering dialog saves: numbers, angles, choices, check boxes, colours, blend modes and
    /// patterns of the remembered rows and their unit choices; a free-text row opts in with [`Param::remember_text`].
    /// Grids, points, channels, other free text, files and custom rows start from their defaults. A colour row whose
    /// default follows the document opts out with [`Param::not_remembered`]. A range row's number is kept at its
    /// [`decimals`](Param::decimals), as an edit stores it.
    pub fn remembered(params: &[Param], fields: &DialogFields) -> DialogFields {
        let kept = |param: &Param| {
            param.is_remembered()
                && param.footer_on().is_none()
                && (param.remembers_text()
                    || matches!(
                        param.kind,
                        ParamKind::Range { .. }
                            | ParamKind::Angle { .. }
                            | ParamKind::Int { .. }
                            | ParamKind::Number { .. }
                            | ParamKind::Bool { .. }
                            | ParamKind::Choice { .. }
                            | ParamKind::Radio { .. }
                            | ParamKind::Color { .. }
                            | ParamKind::Blend { .. }
                            | ParamKind::Pattern { .. }
                    ))
        };
        let units = params.iter().filter(|param| param.is_remembered()).filter_map(Param::unit_key);
        // A choice row's colour option keeps its colour with the choice.
        let picked = params.iter().filter(|param| kept(param)).filter_map(Param::picked_color_key);
        let keys: Vec<&str> = params.iter().filter(|param| kept(param)).map(|param| param.key.as_str()).chain(units).chain(picked).collect();
        let mut values = fields.clone();
        // A color with opacity stored as four integers (`[1, 0, 0, 1]`, opaque red) reads back as a grid.
        for param in params {
            if let ParamKind::Color { alpha: Some(_), .. } = param.kind
                && let Some(FieldValue::Grid(_)) = values.get(&param.key)
                && let Some(rgba) = values.rgba(&param.key)
            {
                values.set(param.key.as_str(), FieldValue::Rgba(rgba));
            }
        }
        values.retain_fitting(&keys, |key, value| params.iter().any(|param| param.accepts_remembered(key, value)));
        // A number remembered before its row took fewer decimals opens as the row shows it.
        for param in params {
            if let Some(value) = values.get(&param.key).cloned() {
                values.set(param.key.as_str(), param.stored_as_edited(value));
            }
        }
        values
    }

    /// A form for the command `key`, titled `title`: one row per parameter, OK and Cancel, no preview and no remember
    /// key. Batch, Image Processor, Open EXR Parts and Fit Image are command forms. It has every option of the
    /// dialog.
    pub fn command(key: impl Into<String>, title: impl Into<Label>, params: impl Into<Cow<'a, [Param]>>) -> Self {
        Self::new(key, title, params)
    }

    /// Shows the dialog.
    pub fn show(self, ui: &mut Ui) -> ParamDialogOutput {
        let ParamDialog {
            key,
            title,
            params,
            tabs,
            shared_rows,
            mut tab,
            read_only,
            title_note,
            bound,
            open,
            remember,
            remember_for,
            presets,
            ok_enabled,
            ok_reason,
            field_refusals,
            ok_key,
            ok_label,
            accent_ok,
            cancel_label,
            ok_hint,
            cancel_hint,
            alert_title: _,
            alt_resets,
            reset_button,
            outer_gesture,
            history,
            collection_body,
            reset_to,
            layout,
            caption_column,
            row_gap,
            env_values,
            button_places,
            radios,
            closable,
            close_unchanged,
            enter_confirms,
            opens_on_field,
            previews,
            preview_on,
            preview,
            preview_view,
            preview_size,
            preview_pager,
            document_preview_width,
            mut preview_overlay,
            preview_tint,
            click_centres,
            canvas,
            extra_buttons,
            patterns,
            footer_note,
            below,
            shaped,
            answers,
            drop_footer_flip,
            values_opened,
            centre,
            preview_colors,
            drawn_colors,
            held,
            mut applied_preset,
            host_notes,
            host_note_keys,
        } = self;
        let extra_buttons: Vec<(String, FooterButton)> = extra_buttons.into_iter().map(|(id, button)| (id, extra_button(button))).collect();
        let env = Env::of(ui);
        let layout = layout.unwrap_or_else(|| env.view().get::<DialogLayout>().0);
        let preview_label = env.words::<FormDialogWords>().preview.clone();
        // A read-only dialog has one button, so there is no second one for Alt to turn into Reset.
        let alt_resets = alt_resets && !read_only;
        // The footer `FormDialog` builds for this pass, made the same way, so its `pick` reads `FormOutput::picked`.
        let footer = ResetFooter::new(ui, cancel_label.clone(), alt_resets);
        let tabbed = !tabs.is_empty();
        let every = every_param(Cow::Borrowed(&*params), &tabs);
        let read_only_ok = read_only.then(|| {
            let label = ok_label.clone().unwrap_or_else(|| env.words::<CommonWords>().ok.clone());
            hinted(FooterButton::new(label, DialogRole::Accept).key(ok_key), ok_hint.as_ref())
        });

        let mut form = match bound {
            Some(bind) => FormDialog::new(title.clone(), bind),
            None => FormDialog::own(title.clone()),
        };
        form = form.automation_key(key.clone());
        // A field the host refuses holds OK off, with the first refusal as the reason.
        let ok_reason = field_refusals.first().map(|(_, reason)| reason.clone()).or(ok_reason);
        form = form
            .ok_enabled(ok_enabled && field_refusals.is_empty())
            .ok_key(ok_key)
            .alt_resets(alt_resets)
            // Its index follows the extras and the footer rows, so `extra_buttons` holds nothing at it.
            .reset_button(reset_button && !read_only)
            .outer_gesture(outer_gesture)
            .history(history)
            // The tab strip is a collection in the body, as a browse list is.
            .collection_body(collection_body.unwrap_or(tabbed))
            .closable(closable)
            .close_unchanged(close_unchanged)
            .enter_confirms(enter_confirms)
            .opens_on_field(opens_on_field)
            .answers(answers);
        let reset_ctx = ui.ctx().clone();
        form = form.on_reset(move |_| {
            if let Some(scope) = crate::runtime::focus::open_scope(&reset_ctx) {
                crate::contract::retire_drafts(&reset_ctx, scope, None);
            }
        });
        if let Some(held) = held {
            form = form.held(held);
        }
        if let Some(reset_to) = reset_to {
            form = form.reset_with(move |_, opened, _| reset_target(opened, Some(&reset_to)));
        }
        if let Some(reason) = ok_reason {
            form = form.ok_reason(reason);
        }
        if let Some(label) = ok_label {
            form = form.ok_label(label);
        }
        form = form.accent_ok(accent_ok);
        if let Some((ok, cancel)) = button_places {
            form = form.button_places(ok, cancel);
        }
        if let Some(label) = cancel_label {
            form = form.cancel_label(label);
        }
        if let Some(hint) = ok_hint {
            form = form.ok_hint(hint);
        }
        if let Some(hint) = cancel_hint {
            form = form.cancel_hint(hint);
        }
        let host_opened = values_opened.is_some();
        if let Some(opening) = values_opened {
            form = form.opening(opening);
        }
        if let Some(open) = open {
            form = form.opened(open);
        }
        if previews {
            form = form.preview(preview_on).button_place(layout.button_place());
        }
        // The pane shows only in a dialog that previews.
        let preview = preview.filter(|_| previews);
        // The footer rows' buttons follow the extra buttons; the body settles them by tag after it reads the fields.
        let footer_rows: Vec<&Param> = params.iter().filter(|param| param.footer_on().is_some()).collect();
        let footer_buttons = footer_rows.iter().map(|param| footer_toggle(param, false, true));
        let footer_owner = crate::runtime::overlay::running_dialog(ui.ctx()).unwrap_or_else(|| ui.scope_id());
        let footer_owner = crate::runtime::memory::unique(("paramDialog.footer.owner", footer_owner, key.as_str()));
        let buttons: Vec<FooterButton> = extra_buttons.iter().map(|(id, button)| button.clone().key(id.clone())).chain(footer_buttons).collect();
        if !buttons.is_empty() {
            form = form.extra_buttons(buttons);
        }
        let presets_label = Env::of(ui).words::<ParamDialogWords>().presets.clone();
        let mut preset_events = Vec::new();
        if let Some(note) = footer_note {
            form = form.footer_extra(move |ui| {
                Text::new(note.clone()).shade(Shade::Muted).show(ui);
            });
        }
        // `FormDialog` has one slot for `Dialog` settings: the read-only footer, then the title note, then the caller's
        // shape, last so it can still change what the dialog set itself.
        if read_only_ok.is_some() || title_note.is_some() || shaped.is_some() {
            form = form.shaped(move |mut dialog| {
                if let Some(ok) = read_only_ok {
                    dialog = dialog.buttons([ok]);
                }
                if let Some(note) = title_note {
                    dialog = dialog.title_note(note);
                }
                if let Some(Shaped(shape)) = shaped {
                    dialog = shape(dialog);
                }
                dialog
            });
        }

        // OK over a row's emptied text leaves the dialog open. Only a dialog with a row that asks for it has the rule.
        let refuses_ok = every.iter().any(|param| param.option().alert_when_empty()).then(|| Rc::new(Cell::new(false)));
        if let Some(refuses) = &refuses_ok {
            form = form.refuses_ok(Rc::clone(refuses));
        }
        let mut emptied = None;
        let mut live = Live::default();
        let mut rows = None;
        let mut shown_preview = ShownPreview::default();
        let mut scope = None;
        let mut accepted_tab = 0;
        let body = DialogRows {
            title: &title,
            key: &key,
            shared: &params,
            tabs: &tabs,
            place: shared_rows,
            patterns: patterns.as_ref(),
            preview_colors: &preview_colors,
            drawn_colors: drawn_colors.as_ref(),
            field_refusals: &field_refusals,
            sliders: layout.sliders(),
            // A tabbed document dialog (Document Properties) is an aligned form: no colons, one caption column, the
            // controls filling the rest of the row.
            labels: if layout == ParamLayout::Document && !tabs.is_empty() { Some(LabelScheme::Inspector) } else { layout.labels() },
            caption_column: caption_column && layout == ParamLayout::Document,
            row_gap,
            env_values: &env_values,
            radios,
            canvas,
            read_only,
        };
        let shown = form.show(ui, |ui, cx, values| {
            scope = crate::runtime::focus::open_scope(ui.ctx());
            if cx.first() && !host_opened {
                let saved = remember.as_ref().and_then(|key| remembered_values(ui.ctx(), key, remember_for));
                let offered = patterns.as_ref().map(|source| source.rows(ui.ctx(), &Env::of(ui))).unwrap_or_default();
                Self::open_values(&every, &offered, saved.as_ref(), values);
            }
            let before = values.clone();
            apply_answers(&every, values, cx.take_answers());
            if let Some(scope) = scope {
                let changed = edited_rows(&every, &before, values);
                let owners: Vec<egui::Id> =
                    every.iter().filter(|param| changed.contains(&param.key)).filter_map(|param| param.owned_drafts()).collect();
                if !owners.is_empty() {
                    crate::contract::retire_drafts(ui.ctx(), scope, Some(&owners));
                }
            }
            // A footer row pressed in the previous pass flips once; a measuring run leaves it for the real one.
            FooterToggles::apply(ui.ctx(), footer_owner, &footer_rows, values, drop_footer_flip);
            if let Some(presets) = &presets {
                let mut memory = std::mem::take(cx.memory::<PresetMemory>());
                // A hosted dialog's applied preset stands in for the memory's while the row shows.
                let mut held = applied_preset.as_deref_mut();
                if let Some(held) = held.as_deref_mut() {
                    std::mem::swap(&mut memory.applied, held);
                }
                show_presets(ui, &every, &presets_label, presets, values, &mut preset_events, &mut memory);
                if let Some(held) = held {
                    std::mem::swap(&mut memory.applied, held);
                }
                *cx.memory::<PresetMemory>() = memory;
            }
            if let Some(canvas) = canvas {
                cx.keep_view_open(canvas);
            }
            // The canvas shows the picture the pane does: while a click on the pane centres it, a press on the image is
            // the pane's locator press, which the app answers with `HostedParamDialog::centre_preview`.
            if let Some(canvas) = canvas.filter(|_| click_centres && preview.is_some()) {
                cx.pass_canvas_gesture(canvas, CanvasGesture::PRIMARY);
            }
            live = cx.memory::<Live>().clone();
            let mut view = live.view.clone().or_else(|| preview_view.clone()).unwrap_or_default();
            // Whether a pane showed the view this pass: the dialog keeps the view from then on.
            let mut viewed = false;
            // Only a `Ready` preview has a picture to centre on.
            if let (Some(point), Some(PreviewState::Ready(texture))) = (centre, &preview) {
                view = view.centred_on(point, texture.size);
            }
            // The `tab` binding, when there is one, says which tab shows; the dialog's memory does otherwise.
            let last = tabs.len().saturating_sub(1);
            let bound_tab = match tab.as_mut().map(|bind| bind.reborrow().read(&mut **cx)) {
                Some(Some(Mixed::Same(at))) => Some(at),
                _ => None,
            };
            let held_tab = bound_tab.unwrap_or_else(|| cx.memory::<OpenTab>().0).min(last);
            let mut shown_tab = held_tab;
            // The deferred access-key presses the rows' groups left for this pass.
            let mut relay = std::mem::take(cx.memory::<AccessRelay>());
            let mut show_rows = |ui: &mut Ui, values: &mut DialogFields| rows = body.show(ui, &mut shown_tab, values, &mut relay);
            // A measuring run paints nothing, so it leaves the overlay, which runs once, to the real run.
            let overlay = if crate::runtime::measure::active(ui.ctx()) { None } else { preview_overlay.take() };
            let mut extras = PaneExtras { pager: preview_pager.clone(), overlay, tint: preview_tint, size: preview_size };
            match (&preview, layout) {
                (Some(state), ParamLayout::Beside) => {
                    Row::new().show(ui, |ui, _| {
                        show_rows(ui, values);
                        Stack::new().show(ui, |ui, _| {
                            shown_preview = show_preview(ui, &preview_label, state, &mut extras, click_centres, ZoomRow::Above, &mut view);
                            viewed = true;
                        });
                    });
                }
                (Some(state), ParamLayout::Document) => {
                    Stack::new().show(ui, |ui, _| {
                        show_rows(ui, values);
                        let notes = (host_notes.as_slice(), host_note_keys.as_slice());
                        shown_preview = show_thumbnail_preview(ui, &preview_label, state, &mut extras, click_centres, notes, document_preview_width);
                    });
                }
                (Some(state), layout) => {
                    let zoom = match layout {
                        ParamLayout::Document => ZoomRow::Hidden,
                        ParamLayout::Stacked => ZoomRow::Below,
                        _ => ZoomRow::Above,
                    };
                    Stack::new().show(ui, |ui, _| {
                        show_rows(ui, values);
                        shown_preview = show_preview(ui, &preview_label, state, &mut extras, click_centres, zoom, &mut view);
                        viewed = true;
                    });
                }
                (None, _) => show_rows(ui, values),
            }
            if let Some(bind) = tab.as_mut().filter(|_| bound_tab != Some(shown_tab)) {
                let event = EditEvent::set(bound_tab.map_or(Mixed::Mixed, Mixed::Same), shown_tab, title.as_str().into(), None);
                let _ = bind.reborrow().write(&mut **cx, &event);
            }
            *cx.memory::<AccessRelay>() = relay;
            cx.memory::<OpenTab>().0 = shown_tab;
            accepted_tab = shown_tab;
            if let Some(BelowRows(draw)) = &below {
                draw(ui, values);
            }
            // A document dialog's notes stand beside its small picture.
            if !(preview.is_some() && layout == ParamLayout::Document) {
                show_host_notes(ui, &host_notes, &host_note_keys);
            }
            if viewed {
                live.view = Some(view);
            }
            *cx.memory::<Live>() = live.clone();
            *cx.memory::<FooterToggles>() = FooterToggles::from_rows(footer_owner, &footer_rows, values);
            if let Some(refuses) = refuses_ok.as_ref().filter(|_| !crate::runtime::measure::active(ui.ctx())) {
                let left = rows.as_mut().and_then(|rows: &mut ParamRowsOutput| rows.emptied.take());
                let entry = cx.memory::<EmptiedEntry>();
                refuses.set(entry.settle(left, !crate::runtime::pointer::held_in_any_window(ui.ctx()).is_empty()));
                emptied.clone_from(&entry.alert);
            }
            // OK and Enter wait while a row's text does not parse, and in the pass a typed value past a row's range was
            // clamped: the Enter or click that left the field shows the range alert over the open dialog, as the
            // reference does, rather than also answering OK with the clamped value (and losing the alert with the dialog).
            // An entry a row took as invalid holds them the same way.
            rows.as_ref().is_none_or(|rows| !rows.unparsed && rows.out_of_range.is_none() && rows.invalid_entry.is_none())
                && scope.is_none_or(|scope| crate::contract::drafts_parse(ui.ctx(), scope))
        });

        // dialog/frame.rs forwards FooterBar's per-pass pick; a second pass has no pick to report again.
        let pick = footer.pick(shown.picked);
        let extra = match pick {
            Some(ResetPick::Extra(at)) => extra_buttons.get(at),
            _ => None,
        };
        let accepting_button = extra.filter(|(_, button)| accepts_button(button)).map(|(id, _)| id.clone());
        let pressed = extra.filter(|(_, button)| !button.closes()).map(|(id, _)| id.clone());
        // Footer and row buttons share one channel. The rows' own slot is emptied, so a host that absorbs the rows
        // files the press once.
        let action = rows.as_mut().and_then(|rows: &mut ParamRowsOutput| rows.action.take()).or_else(|| pressed.clone());
        let help_link = rows.as_ref().and_then(|rows| rows.help_link.clone());
        // A read-only dialog answers with no values, whichever way it closes.
        let mut result = if read_only {
            shown.closed.is_some().then(|| Self::result(key, &every, None, remember_for, DialogFields::new()))
        } else {
            shown.accepted.map(|fields| Self::result(key, &every, remember, remember_for, fields))
        };
        if let Some(result) = result.as_mut() {
            result.button = accepting_button.clone();
            result.tab = accepted_tab;
        }
        ParamDialogOutput {
            scope,
            accepted_tab,
            accepting_button,
            footer_action: pressed,
            response: shown.response,
            closed: shown.closed,
            result,
            rows,
            emptied: emptied.filter(|_| shown.ok_refused),
            values: shown.value,
            preview_on: shown.preview_on,
            comparing: shown.comparing,
            preview_click: shown_preview.clicked,
            action,
            presets: preset_events,
            help_link,
            preview_step: shown_preview.step,
            preview_centre: shown_preview.centre,
        }
    }
}

/// The values Reset restores: those from when the dialog opened, with `reset_to`'s over them. The one rule for the
/// Alt footer and for a host's reset.
fn reset_target(opened: &DialogFields, reset_to: Option<&DialogFields>) -> DialogFields {
    let mut values = opened.clone();
    for (name, value) in reset_to.into_iter().flat_map(DialogFields::iter) {
        values.set(name, value.clone());
    }
    values
}

/// What the presets row keeps between passes.
#[derive(Clone, Default)]
struct PresetMemory {
    /// Whether the last rename asked for a name another preset has.
    rename_clash: bool,
    applied: AppliedPreset,
}

/// The preset the user or automation applied last: its name and saved values. Several presets can round to the same
/// values, so the values alone don't say which one Rename and Delete are for.
#[derive(Clone, Default)]
pub(crate) struct AppliedPreset {
    /// The name and saved values of the preset applied last.
    applied: Option<(String, DialogFields)>,
    /// The names the catalog held when Save as New asked the host for a new preset. The applied preset stays current
    /// until the catalog holds another name, since the host may refuse the save and leave the catalog as it was.
    saving: Option<Vec<String>>,
}

impl AppliedPreset {
    fn of(name: &str, saved: &DialogFields) -> Self {
        Self { applied: Some((name.to_owned(), saved.clone())), saving: None }
    }

    /// Notes that the host was asked to store a new preset made of the held values.
    fn save_asked(&mut self, presets: &[(String, DialogFields)]) {
        if self.applied.is_some() {
            self.saving = Some(presets.iter().map(|(name, _)| name.clone()).collect());
        }
    }

    /// Whether the catalog holds a preset the host stored since the save was asked, which is made of the held values.
    fn superseded(&self, presets: &[(String, DialogFields)]) -> bool {
        self.saving.as_ref().is_some_and(|before| presets.iter().any(|(name, _)| !before.contains(name)))
    }

    /// Forgets the applied preset once the host has stored the new one.
    fn settle(&mut self, presets: &[(String, DialogFields)]) {
        if self.superseded(presets) {
            *self = Self::default();
        }
    }
}

/// The emptied entry of a row that alerts when empty ([`Param::alert_when_empty`]), kept from the pass that left the
/// row until the pointer press that left it has ended: a click on OK leaves the field at its press and picks OK at its
/// release.
#[derive(Clone, Default)]
struct EmptiedEntry {
    alert: Option<RangeAlert>,
    /// Whether a button was down at the end of the last pass.
    held: bool,
}

impl EmptiedEntry {
    /// Takes this pass's entry `left` and drops the one of a press that ended before this pass. Returns whether there
    /// is an entry an OK in this pass has to answer.
    fn settle(&mut self, left: Option<RangeAlert>, held: bool) -> bool {
        self.alert = left.or_else(|| self.alert.take().filter(|_| self.held));
        self.held = held;
        self.alert.is_some()
    }
}

/// An alert a row of a [`HostedParamDialog`] raised, not worded yet.
enum RowAlert {
    /// A typed value past the row's range was clamped.
    OutOfRange(RangeAlert),
    /// OK was pressed over the row's emptied text ([`Param::alert_when_empty`]).
    Emptied(RangeAlert),
    /// A row took a typed fraction or text that is no number as an invalid entry ([`Param::strict_whole`]).
    Invalid(RangeAlert),
}

/// The presets row above the rows: a pick writes the preset's values over `values` as one edit, and the presets made,
/// renamed or deleted come back in `events` for the host to store.
fn show_presets(
    ui: &mut Ui,
    params: &[Param],
    label: &Label,
    presets: &ParamPresets<'_>,
    values: &mut DialogFields,
    events: &mut Vec<NamedPresetEvent<String>>,
    memory: &mut PresetMemory,
) {
    let PresetMemory { rename_clash, applied } = memory;
    applied.settle(presets.values);
    let current = current_preset(params, presets.values, values, applied).cloned();
    #[derive(crate::contract::MemoProps)]
    struct Listed<'a> {
        rows: &'a [PresetRow<String>],
        built_in: &'a [String],
        name_taken: Label,
    }
    let editable = |listed: &Listed<'_>, key: &String| !listed.built_in.contains(key);
    let rename_problem = |listed: &Listed<'_>, key: &String, name: &str| {
        let name = name.trim().to_lowercase();
        let used = listed.built_in.iter().any(|built_in| built_in.trim().to_lowercase() == name)
            || listed.rows.iter().any(|row| row.key != *key && row.label.trim().to_lowercase() == name);
        used.then(|| listed.name_taken.clone())
    };
    let source = PresetSource::new(
        Listed { rows: presets.rows, built_in: presets.built_in, name_taken: Env::of(ui).words::<PresetWords>().name_taken.clone() },
        PresetFns::new(|listed: &Listed<'_>, _| listed.rows.to_vec()).can_rename(editable).can_delete(editable).rename_problem(rename_problem),
    );
    let picker = PresetPicker::new(label.clone(), Bind::given(current), &source, Bind::kept()).field(PickerField::Name);
    let taken: Vec<&str> = presets.built_in.iter().map(String::as_str).chain(presets.rows.iter().map(|row| row.label.as_str())).collect();
    let check = NameCheck::new(taken, |taken, name| {
        let name = name.to_lowercase();
        taken.iter().any(|other| other.trim().to_lowercase() == name).then_some(PresetError::NameTaken)
    });
    let shown = NamedPresetRow::new(label.clone(), picker).check_name(check).built_in(|name: &String| presets.built_in.contains(name)).show(ui);
    if !shown.events.is_empty() {
        *rename_clash = false;
    }
    for event in shown.events {
        match event {
            NamedPresetEvent::Apply(name) => {
                if let Some((_, preset)) = presets.values.iter().find(|(preset, _)| *preset == name) {
                    *applied = apply_preset(params, &name, preset, values);
                }
            }
            event @ NamedPresetEvent::Create { .. } => {
                // The new preset is made of these values, so the one applied before stops being the current one once
                // the host has stored it; a refused save leaves it current.
                applied.save_asked(presets.values);
                events.push(event);
            }
            event @ (NamedPresetEvent::Rename { .. } | NamedPresetEvent::Delete(_)) => {
                // A catalog change after this is the host's rename or delete, not a stored new preset.
                applied.saving = None;
                events.push(event);
            }
            _ => {}
        }
    }
    // Browser actions identify their row by name even when it cannot be applied.
    for event in shown.picker {
        match event {
            PresetEvent::Rename { key, text, .. } if !presets.built_in.contains(&key) => {
                let name = text.to_lowercase();
                let used = presets.built_in.iter().any(|built_in| built_in.trim().to_lowercase() == name)
                    || presets.rows.iter().any(|row| row.key != key && row.label.trim().to_lowercase() == name);
                *rename_clash = used;
                if !used {
                    events.push(NamedPresetEvent::Rename { key, text });
                }
            }
            PresetEvent::Delete(key) if !presets.built_in.contains(&key) => {
                *rename_clash = false;
                events.push(NamedPresetEvent::Delete(key));
            }
            _ => {}
        }
    }
    if *rename_clash {
        let words = Env::of(ui).words::<PresetWords>();
        Notice::new(Tone::Info, words.name_taken.clone()).layout(NoticeLayout::Inline).announce(Politeness::Polite).show(ui);
    }
}

/// The current preset of `values`. While they hold the `applied` one as it applies, it is that one, under a new name
/// too; once it is gone, only a preset whose saved values they hold. Else it is one whose saved values they hold, else
/// the one they hold once its numbers are stored at their rows' decimals, as applying it stores them; none when presets
/// with different saved values all do. A Save as New does not end the applied one: it does once the catalog holds a new
/// preset, as the host may refuse the save.
fn current_preset<'v>(params: &[Param], presets: &'v [(String, DialogFields)], values: &DialogFields, applied: &AppliedPreset) -> Option<&'v String> {
    let as_saved = |preset: &DialogFields| holds_every(values, preset.iter().map(|(key, value)| (key, value.clone())));
    let as_applied = |preset: &DialogFields| holds_every(values, preset_values(params, preset));
    let exact = || presets.iter().find(|(_, preset)| as_saved(preset));
    let held = applied.applied.as_ref().filter(|_| !applied.superseded(presets));
    if let Some((name, saved)) = held.filter(|(_, saved)| as_applied(saved)) {
        let named = presets.iter().find(|(preset, held)| preset == name && as_applied(held));
        let found = named.or_else(|| presets.iter().find(|(_, preset)| preset == saved)).or_else(exact);
        return found.map(|(name, _)| name);
    }
    if let Some((name, _)) = exact() {
        return Some(name);
    }
    let mut rounded = presets.iter().filter(|(_, preset)| as_applied(preset));
    let (name, first) = rounded.next()?;
    rounded.all(|(_, preset)| preset == first).then_some(name)
}

/// Whether `values` hold each of `wanted`, a whole number as an int or a number.
fn holds_every<'k>(values: &DialogFields, mut wanted: impl Iterator<Item = (&'k str, FieldValue)>) -> bool {
    wanted.all(|(key, value)| values.get(key).is_some_and(|held| held.same_as(&value)))
}

/// Writes the values of the preset `name` over `values`, and gives it as the applied one.
fn apply_preset(params: &[Param], name: &str, preset: &DialogFields, values: &mut DialogFields) -> AppliedPreset {
    for (key, value) in preset_values(params, preset) {
        values.set(key, value);
    }
    AppliedPreset::of(name, preset)
}

/// The values of `preset` as `params` store them: a number saved before its row took fewer decimals is rounded.
fn preset_values<'p>(params: &'p [Param], preset: &'p DialogFields) -> impl Iterator<Item = (&'p str, FieldValue)> {
    preset.iter().map(|(key, value)| (key, stored_value(params, key, value)))
}

/// `value` under `key` as the row of `params` with that key stores it; a key no row has keeps its value.
fn stored_value(params: &[Param], key: &str, value: &FieldValue) -> FieldValue {
    let row = params.iter().find(|param| param.key == key);
    row.map_or_else(|| value.clone(), |row| row.stored_as_edited(value.clone()))
}

/// The values `ctx` remembers under `key` for `lifetime`: the saved tier for `Saved`, the session tier for `Run`.
fn remembered_values(ctx: &Context, key: &SaveKey, lifetime: Lifetime) -> Option<DialogFields> {
    match lifetime {
        Lifetime::Run => crate::runtime::memory::run_value::<Option<DialogFields>>(ctx, key),
        // PLAN: plan error: peek_saved restoration conflicts with the writer rule requiring saved_value for SAVED reads
        _ => crate::runtime::memory::saved_value::<Option<DialogFields>>(ctx, key),
    }
}

/// Applies the host's `answers` to `values` for `params`: a colour, path or eyedropper answer writes its row, and a
/// row that resets other rows drops them.
pub(crate) fn apply_answers(params: &[Param], values: &mut DialogFields, answers: Vec<HostAnswer>) {
    for answer in answers {
        let answered = match &answer {
            HostAnswer::Color { key, .. } | HostAnswer::Eyedropper { key, .. } | HostAnswer::Path { key, .. } => {
                params.iter().find(|param| param.key == *key)
            }
            HostAnswer::Listing { .. } => None,
        };
        let held = answered.and_then(|param| values.get(&param.key).cloned());
        match answer {
            HostAnswer::Color { key, color } | HostAnswer::Eyedropper { key, color } => set_color_field(params, values, &key, color),
            HostAnswer::Path { key, path } => values.set(&key, FieldValue::Text(path.to_string_lossy().into_owned())),
            HostAnswer::Listing { key, files } => {
                let files = files.into_iter().map(|file| FieldValue::Text(file.to_string_lossy().into_owned())).collect();
                if let Some(param) = params.iter().find(|param| param.key == key) {
                    values.set(param.folder_files_key(), FieldValue::List(files));
                }
            }
        }
        if let Some(param) = answered {
            param.changed(held.as_ref(), values);
        }
    }
}

/// What the footer of an installed Reset footer reads from the body.
#[derive(Clone, Copy, Default)]
struct Footing {
    changed: bool,
    ok: Option<bool>,
}

/// The current labels and enablement of the generated footer buttons, from this dialog's body.
#[derive(Clone, Default)]
pub(super) struct FooterToggles {
    owner: Option<Id>,
    buttons: Vec<(String, FooterButton)>,
}

/// One pass of queued flips, keyed by dialog instance. Flips whose dialogs do not show on the next pass expire.
#[derive(Default)]
struct FooterFlips {
    ready: HashMap<Id, String>,
    next: HashMap<Id, String>,
}

impl crate::runtime::frame::Stored for FooterFlips {}

fn footer_flips<R>(ctx: &Context, f: impl FnOnce(&mut FooterFlips) -> R) -> R {
    use crate::runtime::frame::{PassStep, PerViewport, Stamped, running};
    let (viewport, pass) = if let Some(facts) = running(ctx) {
        (facts.viewport, facts.pass_nr)
    } else {
        let viewport = ctx.viewport_id();
        (viewport, ctx.cumulative_pass_nr_for(viewport))
    };
    PerViewport::<Stamped<FooterFlips>>::with_pass(
        ctx,
        viewport,
        pass,
        |flips, step| match step {
            PassStep::Next => flips.ready = std::mem::take(&mut flips.next),
            PassStep::Skipped => *flips = FooterFlips::default(),
        },
        f,
    )
}

impl FooterToggles {
    pub(super) fn apply(ctx: &Context, owner: egui::Id, rows: &[&Param], values: &mut DialogFields, drop_flip: bool) {
        if (!rows.is_empty() || drop_flip)
            && !crate::runtime::measure::active(ctx)
            && let Some(flip) = footer_flips(ctx, |flips| flips.ready.remove(&owner))
            && !drop_flip
            && let Some(param) = rows.iter().find(|param| param.key == flip && param.visible(values) && param.enabled(values))
        {
            let before = values.get(&flip).cloned();
            let on = values.bool(&flip).unwrap_or(false);
            values.set(flip, FieldValue::Bool(!on));
            param.changed(before.as_ref(), values);
        }
    }

    pub(super) fn from_rows(owner: egui::Id, rows: &[&Param], values: &DialogFields) -> Self {
        Self {
            owner: Some(owner),
            buttons: rows
                .iter()
                .map(|param| {
                    let toggle = footer_toggle(param, values.bool(&param.key).unwrap_or(false), param.enabled(values)).shown(param.visible(values));
                    (param.key.clone(), toggle)
                })
                .collect(),
        }
    }
}

pub(super) fn footer_toggle(param: &Param, on: bool, enabled: bool) -> FooterButton {
    let label = param.footer_on().filter(|_| on).unwrap_or_else(|| param.label.clone());
    let tag = crate::runtime::memory::unique(("paramDialog.footer", &param.key));
    FooterButton::new(label, DialogRole::Other).tagged(tag).stays_open(true).enabled(enabled)
}

/// What a footer with a Reset alternative answered with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResetPick {
    /// The accepting button.
    Accept,
    /// The second button while Alt is held, or the [`reset_button`](ResetFooter::reset_button): the dialog resets its
    /// values and stays open.
    Reset,
    /// The second button while Alt is not held: the dialog closes without an answer.
    Cancel,
    /// The extra button at this index in the order [`extra`](ResetFooter::extra) was given.
    Extra(usize),
}

/// Whether an extra button accepts values rather than cancelling or reporting an action.
pub(super) fn accepts_button(button: &FooterButton) -> bool {
    button.role() != DialogRole::Cancel && button.closes()
}

/// Whether `button` is the `Accept` extra `original` installed, not a caller's replacement in its place; such an extra
/// is disabled while OK is.
fn installed_accept_extra(button: &FooterButton, original: &FooterButton) -> bool {
    original.role() == DialogRole::Accept
        && button.role() == DialogRole::Accept
        && button.label() == original.label()
        && button.tag() == original.tag()
}

/// An extra footer button as a form dialog shows it: it keeps the dialog open, except an `Alternative` without
/// `stays_open(true)`, which closes and accepts the values, and a `Cancel`, which closes and cancels
/// (`FooterButton::closes`).
pub(super) fn extra_button(button: FooterButton) -> FooterButton {
    if button.role() == DialogRole::Alternative { button } else { button.stays_open(true) }
}

/// `button` with `hint`, when there is one, as its tooltip.
pub(super) fn hinted(button: FooterButton, hint: Option<&Label>) -> FooterButton {
    match hint {
        Some(hint) => button.tooltip(hint.clone()),
        None => button,
    }
}

/// The two footer buttons of a dialog whose Cancel turns into Reset while Alt is held. Reset restores the values from
/// when the dialog opened and keeps the dialog open (`FooterButton::stays_open`). The dialog takes them through
/// `Dialog::buttons`, so close reasons, `close_guard`, Enter and `DialogOutput::picked` work as for any other buttons;
/// [`pick`](ResetFooter::pick) reads which one was picked. `ParamDialog` builds its footer with it, and so does any
/// other dialog with this behaviour.
///
/// ```ignore
/// let footer = ResetFooter::new(ui, None, true);
/// let accept = FooterButton::new(common.ok.clone(), DialogRole::Accept);
/// let dialog = footer.install(Dialog::new("Levels"), accept, |cx| { /* restore the values and what the body keeps */ });
/// let shown = dialog.show(ui, |ui, cx| {
///     /* rows */
///     ResetFooter::report(cx, values_changed, true);
/// });
/// ```
#[derive(Clone, Debug)]
pub struct ResetFooter {
    resetting: bool,
    cancel: Label,
    cancel_hint: Option<Label>,
    reset: Label,
    extra: Vec<FooterButton>,
    holding: bool,
    /// The start places of the accepting and the second button (`places`).
    places: Option<(u8, u8)>,
    /// Whether the footer includes an explicit Reset button (`reset_button`).
    reset_button: bool,
    /// The label of the button that stands in place of the others while nothing changed (`close_label`).
    close: Option<Label>,
}

/// The tag of the Reset button that Cancel turns into while Alt is held.
fn alt_reset_tag() -> egui::Id {
    crate::runtime::memory::unique("dialog.reset-footer")
}

/// The tag of the Reset button a footer always shows ([`ResetFooter::reset_button`]).
fn reset_button_tag() -> egui::Id {
    crate::runtime::memory::unique("dialog.reset-button")
}

impl ResetFooter {
    /// The footer for this pass: `cancel` names the second button when it is not Cancel; with `alt_resets` false
    /// the second button stays Cancel whatever is held.
    pub fn new(ui: &Ui, cancel: Option<Label>, alt_resets: bool) -> Self {
        let env = Env::of(ui);
        ResetFooter {
            resetting: alt_resets && crate::runtime::pointer::mods(ui.ctx()).alt,
            cancel: cancel.unwrap_or_else(|| env.words::<CommonWords>().cancel.clone()),
            cancel_hint: None,
            reset: env.words::<ParamDialogWords>().reset.clone(),
            extra: Vec::new(),
            holding: false,
            places: None,
            reset_button: false,
            close: None,
        }
    }

    /// Whether [`install`](ResetFooter::install) adds an explicit Reset button. It is always enabled, runs the same
    /// `restore` as the Alt replacement, and keeps the dialog open.
    ///
    /// Its pick index follows the extras. In display order it follows other buttons of the same role, except that
    /// [`FooterButton::last`] places a button after it in a side column. In rows ordered by start place, Reset uses
    /// `u8::MAX` and ties follow platform role order. For example, OK at the same place follows Reset on macOS and Linux.
    #[must_use]
    pub fn reset_button(mut self, on: bool) -> Self {
        self.reset_button = on;
        self
    }

    /// The tooltip of the second button while it is Cancel, not Reset.
    #[must_use]
    pub fn cancel_hint(mut self, hint: impl Into<Label>) -> Self {
        self.cancel_hint = Some(hint.into());
        self
    }

    /// Stands the accepting button at `accept` and the second one (Cancel or Reset) at `second` in a footer row that
    /// orders by start places (`FooterButton::start_place`); the extras carry their own.
    #[must_use]
    pub fn places(mut self, accept: u8, second: u8) -> Self {
        self.places = Some((accept, second));
        self
    }

    /// Buttons after the second one, which [`install`](ResetFooter::install) gives the dialog with the two.
    #[must_use]
    pub fn extra(mut self, buttons: impl IntoIterator<Item = FooterButton>) -> Self {
        self.extra = buttons.into_iter().collect();
        self
    }

    /// Holds accepting extras until the host settles their answer.
    pub(super) fn holding(mut self, holding: bool) -> Self {
        self.holding = holding;
        self
    }

    /// With a label, a button named by it stands in place of every button but the explicit Reset while the body reports
    /// no change, as `Dialog::close_unchanged` does for a footer without that Reset.
    pub(super) fn close_label(mut self, label: Option<Label>) -> Self {
        self.close = label;
        self
    }

    /// Turns the Cancel button into one named `close` and hides the others but the explicit Reset. Each button keeps its
    /// index, so a pick reads the same. A footer without an accepting or a Cancel button (Alt's Reset stands there)
    /// stays as it is.
    fn settle_unchanged(&self, buttons: &mut [FooterButton], close: &Label) {
        let accepts = buttons.iter().any(|button| button.role() == DialogRole::Accept);
        let Some(cancel_at) = buttons.iter().position(|button| button.role() == DialogRole::Cancel).filter(|_| accepts) else { return };
        for (at, button) in buttons.iter_mut().enumerate() {
            if at == cancel_at {
                let closing = FooterButton::new(close.clone(), DialogRole::Cancel).key("cancel");
                *button = match self.places {
                    Some((_, second)) => closing.start_place(second),
                    None => closing,
                };
            } else if button.tag() != Some(reset_button_tag()) {
                *button = button.clone().shown(false);
            }
        }
    }

    /// Installs the Close-only footer with the acceptance rules of the full footer.
    pub(super) fn install_close<'a>(self, dialog: Dialog<'a>, buttons: Vec<FooterButton>) -> Dialog<'a> {
        let originals = buttons.clone();
        let buttons = buttons.into_iter().map(|button| if self.holding && accepts_button(&button) { button.stays_open(true) } else { button });
        dialog.buttons(buttons).settle_buttons(move |cx, buttons| {
            let ok = cx.memory::<Footing>().ok.unwrap_or(true);
            for (button, original) in buttons.iter_mut().zip(&originals) {
                if accepts_button(original) {
                    button.set_enabled(original.is_enabled() && ok);
                } else if installed_accept_extra(button, original) {
                    button.set_enabled(button.is_enabled() && ok);
                }
            }
        })
    }

    /// Whether the second button is Reset in this pass.
    pub fn resetting(&self) -> bool {
        self.resetting
    }

    /// `accept` and the second button, for `Dialog::buttons`. The second is Reset (role `Other`, stays open, enabled
    /// while `changed`) or Cancel.
    pub fn buttons(&self, accept: FooterButton, changed: bool) -> [FooterButton; 2] {
        let second = if self.resetting {
            FooterButton::new(self.reset.clone(), DialogRole::Other).tagged(alt_reset_tag()).stays_open(true).enabled(changed)
        } else {
            hinted(FooterButton::new(self.cancel.clone(), DialogRole::Cancel).key("cancel"), self.cancel_hint.as_ref())
        };
        match self.places {
            Some((at_accept, at_second)) => [accept.start_place(at_accept), second.start_place(at_second)],
            None => [accept, second],
        }
    }

    /// Sets the enabled state of the Alt replacement for Cancel to `changed`. This lets `Dialog::settle_buttons`
    /// apply edits reported by the body in the same pass. The explicit Reset button stays enabled.
    pub fn settle(&self, buttons: &mut [FooterButton], changed: bool) {
        if let (true, Some(second)) = (self.resetting, buttons.get_mut(1)) {
            second.set_enabled(changed);
        }
    }

    /// `dialog` (a `Dialog` or a `FullWindowDialog`) with this footer: `accept` and the second button, their enabled state settled from what the body
    /// passed to [`report`](ResetFooter::report) in the same pass, and `restore` run in the footer step when the Reset
    /// button is picked. `restore` gets the dialog's body context, so it reaches the values and the body's memory;
    /// the dialog shows the restored values in its next pass.
    pub fn install<'a, D: FooterHooks<'a>>(self, dialog: D, accept: FooterButton, restore: impl FnMut(&mut BodyCx<'_>) + 'a) -> D {
        let mut restore = restore;
        let pick = self.clone();
        let settle = self.clone();
        let extra = self.extra.iter().cloned().map(|button| if self.holding && accepts_button(&button) { button.stays_open(true) } else { button });
        let reset = self.reset_button.then(|| {
            // The explicit Reset has its own key and uses the largest start place in a placed row.
            let button = FooterButton::new(self.reset.clone(), DialogRole::Other).key("reset_button").start_place(u8::MAX);
            button.tagged(reset_button_tag()).stays_open(true)
        });
        dialog
            .buttons(self.buttons(accept, false).into_iter().chain(extra).chain(reset))
            .settle_buttons(move |cx, buttons| {
                let footing = *cx.memory::<Footing>();
                settle.settle(buttons, footing.changed);
                if let (Some(ok), Some(accept)) = (footing.ok, buttons.first_mut()) {
                    accept.set_enabled(ok);
                }
                for (button, original) in buttons.iter_mut().skip(2).zip(&settle.extra) {
                    if accepts_button(original) {
                        button.set_enabled(original.is_enabled() && footing.ok.unwrap_or(true));
                    } else if installed_accept_extra(button, original) {
                        button.set_enabled(button.is_enabled() && footing.ok.unwrap_or(true));
                    }
                }
                let toggles = &cx.memory::<FooterToggles>().buttons;
                for button in buttons.iter_mut() {
                    if let Some(tag) = button.tag()
                        && let Some((_, toggle)) = toggles.iter().find(|(_, toggle)| toggle.tag() == Some(tag))
                    {
                        *button = toggle.clone();
                    }
                }
                // Last, so no toggle of a footer row shows again.
                if let Some(close) = settle.close.as_ref().filter(|_| !footing.changed) {
                    settle.settle_unchanged(buttons, close);
                }
            })
            .on_pick(move |button, cx| {
                let tag = button.tag();
                if (pick.resetting && tag == Some(alt_reset_tag())) || (pick.reset_button && tag == Some(reset_button_tag())) {
                    restore(cx);
                    crate::runtime::frame::request_repaint(cx.memory.ctx());
                }
                let toggles = cx.memory::<FooterToggles>();
                if let (Some(owner), Some(tag)) = (toggles.owner, button.tag())
                    && let Some((key, _)) = toggles.buttons.iter().find(|(_, toggle)| toggle.tag() == Some(tag))
                {
                    let key = key.clone();
                    let ctx = cx.memory.ctx();
                    footer_flips(ctx, |flips| {
                        flips.next.insert(owner, key);
                    });
                    crate::runtime::frame::request_repaint(ctx);
                }
            })
    }

    /// Reports the body's edit state and OK availability to the [installed](ResetFooter::install) footer in the
    /// same pass. The `changed` flag enables the Alt replacement for Cancel. The explicit Reset stays enabled.
    pub fn report(cx: &mut BodyCx<'_>, changed: bool, ok: bool) {
        *cx.memory::<Footing>() = Footing { changed, ok: Some(ok) };
        Dialog::report_changed(cx, changed);
    }

    /// Which button `DialogOutput::picked` names, for the buttons of this footer.
    pub fn pick(&self, picked: Option<usize>) -> Option<ResetPick> {
        match picked? {
            0 => Some(ResetPick::Accept),
            1 if self.resetting => Some(ResetPick::Reset),
            1 => Some(ResetPick::Cancel),
            at if self.reset_button && at == self.extra.len() + 2 => Some(ResetPick::Reset),
            at => Some(ResetPick::Extra(at - 2)),
        }
    }
}

/// The rows a dialog shows: its own rows and, in a tabbed dialog, its tabs, all drawn the same way.
struct DialogRows<'p> {
    /// The dialog's title, which names its own rows and its tab strip.
    title: &'p Label,
    key: &'p str,
    /// The dialog's own rows: the shared rows of a tabbed dialog.
    shared: &'p [Param],
    tabs: &'p [ParamTab],
    place: SharedRows,
    patterns: Option<&'p PresetSource<'p, String>>,
    preview_colors: &'p [(String, Srgba)],
    /// The color the color rows draw in place of theirs ([`ParamDialog::drawn_colors`]).
    drawn_colors: Option<&'p DrawnColors>,
    field_refusals: &'p [(String, Label)],
    sliders: SliderFieldLayout,
    /// The label scheme the layout sets for the rows.
    labels: Option<LabelScheme>,
    /// The rows' captions share one column ([`ParamDialog::caption_column`]).
    caption_column: bool,
    /// The gap between the rows ([`ParamDialog::row_gap`]).
    row_gap: Option<Gap>,
    /// App values the rows take ([`ParamDialog::env`]).
    env_values: &'p crate::runtime::env::AppValues,
    /// How radio rows arrange their options ([`ParamDialog::radios`]).
    radios: RadioLayout,
    canvas: Option<egui::Id>,
    /// The dialog shows values only.
    read_only: bool,
}

impl DialogRows<'_> {
    /// The rows `params` over `values`, their group named `label`; `read_only` for the rows of a read-only tab. A group
    /// with a `link` takes its access keys with the dialog's other groups.
    fn group(
        &self,
        ui: &mut Ui,
        label: &Label,
        params: &[Param],
        read_only: bool,
        values: &mut DialogFields,
        link: Option<AccessLink<'_>>,
    ) -> ParamRowsOutput {
        let mut rows = ParamRows::new(label.clone(), params, Bind::bound(values))
            .automation_prefix(self.key)
            .preview_colors(self.preview_colors)
            .field_refusals(self.field_refusals)
            .sliders(self.sliders)
            .after_slider(AfterSlider::FocusNumber)
            .radios(self.radios)
            .read_only(self.read_only || read_only);
        if let Some(drawn) = self.drawn_colors {
            rows = rows.drawn_colors(drawn);
        }
        if let Some(source) = self.patterns {
            rows = rows.patterns(source);
        }
        if let Some(scheme) = self.labels {
            rows = rows.labels(scheme);
        }
        if let Some(gap) = self.row_gap {
            rows = rows.gap(gap);
        }
        if let Some(canvas) = self.canvas {
            rows = rows.canvas(canvas);
        }
        if let Some(link) = link {
            rows = rows.access_link(link);
        }
        if self.caption_column || !self.env_values.is_empty() {
            return crate::runtime::env::with_env(
                ui,
                |scope| {
                    scope.values = self.env_values.clone();
                    if self.caption_column {
                        scope.values.set(CaptionColumn::SHARED);
                    }
                },
                |ui| rows.show(ui),
            );
        }
        rows.show(ui)
    }

    /// The body's rows. A tabbed dialog shows its shared rows where `place` puts them, the tab strip (with more than one
    /// tab), whose pick moves `shown`, and the rows of the tab `shown` under its note. One output for all the rows drawn.
    ///
    /// The groups share their access keys ([`Param::access_key`]): a press goes to the first eligible row of either,
    /// and the group shown last that takes input takes the presses. `relay` keeps the deferred presses between passes.
    fn show(&self, ui: &mut Ui, shown: &mut usize, values: &mut DialogFields, relay: &mut AccessRelay) -> Option<ParamRowsOutput> {
        let (title, shared, tabs) = (self.title, self.shared, self.tabs);
        if tabs.is_empty() {
            return Some(self.group(ui, title, shared, false, values, None));
        }
        let any = shared.iter().chain(tabs.iter().flat_map(|tab| &tab.params)).any(|param| param.access().is_some());
        let share = RefCell::new(AccessShare::new(Id::NULL.with(("access-keys", self.key)), any, relay));
        let started = any.then(|| values.clone());
        // The groups in the order shown: the shared rows come first or last, the shown tab's rows between. The last that
        // takes input is the one that takes the presses, which the shown tab decides for the shared rows above it.
        let above = self.place == SharedRows::Above;
        let (tab_at, shared_at) = if above { (1, 0) } else { (0, 1) };
        let writable = !self.read_only;
        let tab_takes = |tab: &ParamTab| writable && !tab.read_only;
        let shared_shown = !shared.is_empty();
        let mut out = None;
        if above && shared_shown {
            let takes = writable && !tabs.get(*shown).is_some_and(tab_takes);
            let link = AccessLink::new(&share, shared_at, takes);
            merge_rows(&mut out, self.group(ui, title, shared, false, values, Some(link)));
        }
        if tabs.len() > 1 {
            let last = tabs.len() - 1;
            let look = Env::of(ui).get::<DialogTabLook>();
            let kind = look.kind();
            let strip = TabStrip::new(title.clone()).kind(kind).shown(*shown).show_items(ui, &Titles(tabs), &mut |key, _| {
                let tab = tabs.get(*key);
                let part = tab.and_then(|tab| tab.key.clone()).unwrap_or_else(|| key.to_string());
                Tab::new(tab.map_or_else(Label::default, |tab| tab.title.clone()))
                    .automation_key(crate::runtime::access::part_key(self.key, &format!("tab.{part}")))
            });
            for event in strip.response.events {
                if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                    && let Some(key) = keys.into_iter().last()
                {
                    *shown = key.min(last);
                }
            }
            if look.rule_under() {
                crate::display::Divider::horizontal().show(ui);
            }
        }
        if let Some(tab) = tabs.get(*shown) {
            if let Some(note) = tab.note.as_ref().filter(|_| tab.read_only) {
                Notice::new(Tone::Info, note.clone()).layout(NoticeLayout::Inline).show(ui);
            }
            let takes = tab_takes(tab) && !(!above && shared_shown && writable);
            let link = AccessLink::new(&share, tab_at, takes);
            merge_rows(&mut out, self.group(ui, &tab.title, &tab.params, tab.read_only, values, Some(link)));
        }
        if self.place == SharedRows::Below && shared_shown {
            let link = AccessLink::new(&share, shared_at, writable);
            merge_rows(&mut out, self.group(ui, title, shared, false, values, Some(link)));
        }
        let toggled = share.into_inner().finish(relay, ui.is_sizing_pass());
        // A press that ticked a check box of one group changes the values the other group's rows own: those rows were
        // edited too, though the group that took the press only knew its own.
        if let (Some(mut filled), Some(rows), true) = (started, out.as_mut(), toggled) {
            for params in [shared, tabs.get(*shown).map_or(&[][..], |tab| &tab.params[..])] {
                fill_defaults(params, &mut filled);
            }
            for params in [shared, tabs.get(*shown).map_or(&[][..], |tab| &tab.params[..])] {
                for key in edited_rows(params, &filled, values) {
                    if !rows.edited.contains(&key) {
                        rows.edited.push(key);
                    }
                }
            }
        }
        out
    }
}

/// Adds `next`, the output of rows shown after those of `out`, to `out`.
fn merge_rows(out: &mut Option<ParamRowsOutput>, next: ParamRowsOutput) {
    *out = Some(match out.take() {
        Some(earlier) => earlier.merged(next),
        None => next,
    });
}

/// What a dialog's preview pane shows beside its picture: the pager row under it, the host's drawing over the picture
/// and the tint; and the size the host fixed the pane at.
struct PaneExtras<'p> {
    pager: Option<PanePager>,
    /// Taken by the run that paints: it runs once.
    overlay: Option<PaneOverlay<'p>>,
    tint: Option<DataColor>,
    /// The pane's fixed size (`ParamDialog::preview_size`).
    size: Option<Vec2>,
}

/// What the preview pane reported in a pass.
#[derive(Clone, Copy, Default)]
struct ShownPreview {
    /// The picture point a click landed on.
    clicked: Option<Pos2>,
    /// The picture point at the centre of the view the pane drew.
    centre: Option<Pos2>,
    /// The step a press on the pager made.
    step: Option<PagerStep>,
}

/// Where the zoom row stands: over the preview pane, under it or nowhere.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ZoomRow {
    Above,
    Below,
    /// No zoom row: the pane zooms with the wheel alone, as a document dialog's does.
    Hidden,
}

/// A document dialog's preview: a small picture of the page at the start, and beside it the pager ("Preview: page 1 of
/// 3") with the host's `notes` under it. There is no well across the dialog and no zoom row.
fn show_thumbnail_preview(
    ui: &mut Ui,
    label: &Label,
    state: &PreviewState,
    extras: &mut PaneExtras<'_>,
    click_centres: bool,
    (notes, note_keys): (&[Label], &[(usize, Arc<str>)]),
    width: Option<f32>,
) -> ShownPreview {
    let picture = match state {
        PreviewState::Ready(texture) => Some(texture.size),
        PreviewState::Pending(_) | PreviewState::Failed(_) | PreviewState::Empty(_) => None,
    };
    let mut shown = ShownPreview::default();
    Row::new().show(ui, |ui, _| {
        let mut pane = PreviewPane::state(label.clone(), state.clone(), &PreviewView::fixed()).click_centres(click_centres).thumbnail(true);
        if let Some(width) = width {
            pane = pane.thumbnail_width(width);
        }
        if let Some(tint) = extras.tint {
            pane = pane.tint(tint);
        }
        // `ParamDialog::show` leaves no overlay in a measuring run, which paints nothing.
        if let Some(overlay) = extras.overlay.take() {
            pane = pane.overlay(overlay.into_paint());
        }
        let pane = pane.show(ui);
        let mut step = None;
        Stack::new().show(ui, |ui, _| {
            step = extras.pager.as_ref().and_then(|pager| pager.clone().show_in(ui, true));
            show_host_notes(ui, notes, note_keys);
        });
        shown = ShownPreview { clicked: pane.clicked, centre: picture.map(|size| pane.shown.centre(size)), step };
    });
    shown
}

/// The host's notes, one line each, a note keyed for automation where `keys` names its index.
fn show_host_notes(ui: &mut Ui, notes: &[Label], keys: &[(usize, Arc<str>)]) {
    for (at, note) in notes.iter().enumerate() {
        let text = Text::new(note.clone());
        let text = match keys.iter().find(|(index, _)| *index == at) {
            Some((_, key)) => text.automation_key(key.clone()),
            None => text,
        };
        text.show(ui);
    }
}

/// The pane, the zoom row where `zoom_row` puts it and the pager centred under them. Only a `Ready` picture has a zoom
/// row above the pane, and a centre: a pending or failed preview has nothing to zoom (the row under it shows always).
fn show_preview(
    ui: &mut Ui,
    label: &Label,
    state: &PreviewState,
    extras: &mut PaneExtras<'_>,
    click_centres: bool,
    zoom_row: ZoomRow,
    view: &mut PreviewView,
) -> ShownPreview {
    let picture = match state {
        PreviewState::Ready(texture) => Some(texture.size),
        PreviewState::Pending(_) | PreviewState::Failed(_) | PreviewState::Empty(_) => None,
    };
    let above = (picture.is_some() && zoom_row == ZoomRow::Above).then(|| PreviewZoom::new(view).show(ui));
    let mut pane = PreviewPane::state(label.clone(), state.clone(), view).click_centres(click_centres);
    if let Some(size) = extras.size {
        pane = pane.well_size(size);
    }
    if let Some(tint) = extras.tint {
        pane = pane.tint(tint);
    }
    // `ParamDialog::show` leaves no overlay in a measuring run, which paints nothing.
    if let Some(overlay) = extras.overlay.take() {
        pane = pane.overlay(overlay.into_paint());
    }
    let pane = pane.show(ui);
    // Under the pane the row is there before the picture is: a dialog sized from its first pass keeps room for it.
    let below = (zoom_row == ZoomRow::Below).then(|| PreviewZoom::new(view).show(ui));
    let step = extras
        .pager
        .as_ref()
        .and_then(|pager| Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| pager.clone().show(ui)).inner.flatten());
    *view = above.or(below).and_then(|zoom| zoom.view).or(pane.view).unwrap_or(pane.shown.clone());
    ShownPreview { clicked: pane.clicked, centre: picture.map(|size| pane.shown.centre(size)), step }
}

/// Builds the dialog over the host-owned values of a [`HostedParamDialog`] for one pass.
type Build = dyn for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send;

/// A [`ParamDialog`] the [`DialogHost`](crate::dialog::DialogHost) owns: the host keeps the values, and `build` makes
/// the dialog over them each pass.
///
/// - The host keeps the Preview check box of a dialog that [`previews`](ParamDialog::previews): it starts on, so
///   [`is_previewing`](HostedParamDialog::is_previewing) holds from construction, before the first pass.
/// - The preview picture comes from [`set_preview`](HostedParamDialog::set_preview) between passes, since `build` cannot
///   capture a picture that changes; [`is_previewing`](HostedParamDialog::is_previewing) and
///   [`is_comparing`](HostedParamDialog::is_comparing) say what to render.
/// - What the host's jobs find about the values comes the same way: the lines under the rows from
///   [`set_notes`](HostedParamDialog::set_notes), a row's label and whether it shows from
///   [`set_param_label`](HostedParamDialog::set_param_label) and [`set_param_shown`](HostedParamDialog::set_param_shown),
///   and whether OK can be pressed from
///   [`set_ready`](HostedParamDialog::set_ready). What the values alone decide stays in `build`.
/// - With [`held_ok`](HostedParamDialog::held_ok), OK files its answer for the host to check
///   ([`take_ok`](HostedParamDialog::take_ok)) and the dialog waits, OK disabled, for
///   [`answer_ok`](HostedParamDialog::answer_ok).
///
/// ```ignore
/// host.open(HostedParamDialog::new(ctx, "radial-blur", DialogFields::new(), |fields| {
///     ParamDialog::new("radial-blur", "Radial Blur", params.clone()).values(Bind::bound(fields))
/// }));
/// // each pass: if dialog.is_previewing() { dialog.set_preview(Some(render(dialog.fields()))) }
/// ```
pub struct HostedParamDialog {
    id: DialogId,
    key: String,
    instance: Option<DialogId>,
    fields: DialogFields,
    build: Box<Build>,
    requests: HostRequests,
    /// A Reset ran since the last pass: the next one drops a press of a footer row that waits for it.
    drop_footer_flip: bool,
    /// The drawn color the host last gave ([`StackDialog::drawn_colors`]), over the one `build` gives; `None` until the
    /// host gives one.
    drawn_colors: Option<Option<DrawnColors>>,
    /// The last alert a row raised, with its title and the env the dialog showed in (which words it), until the host
    /// takes it.
    row_alert: Option<(Label, RowAlert, Env)>,
    /// The values the dialog opened with, passed to the form as the values Reset restores.
    opening: DialogFields,
    /// Whether the dialog has the Preview check box ([`ParamDialog::previews`] of `build`).
    previews: bool,
    /// The Preview check box's value: bound to the dialog's `preview_on` prop, so it is known before the first pass.
    preview_on: bool,
    /// An opt-in observer of the final live values, before they are discarded.
    close_values: Option<CloseValues>,
    preview_changed: Option<Box<dyn FnMut(bool) + Send>>,
    /// The preview picture the host last gave (`set_preview`).
    picture: Option<PreviewState>,
    /// The pager row under the preview pane the host last gave (`set_preview_pager`).
    pager: Option<PanePager>,
    /// The host's drawing over the preview picture (`set_preview_overlay`).
    overlay: Option<SharedOverlay>,
    /// The tint of the preview picture (`set_preview_tint`).
    tint: Option<DataColor>,
    /// The lines under the rows the host last gave (`set_notes`).
    notes: Vec<Label>,
    /// The fields the host refuses, by row key, with their reasons (`refuse_field`).
    field_refusals: Vec<(String, Label)>,
    /// Whole automation keys of the notes, by index (`set_note_key`).
    note_keys: Vec<(usize, Arc<str>)>,
    /// The row labels and shown states the host last gave (`set_param_label`, `set_param_shown`).
    rows: HostRows,
    /// Whether the host lets OK be pressed, and why not (`set_ready`).
    ready: Result<(), Label>,
    /// The tab a tabbed dialog shows: bound to the dialog's `tab` prop, so the host sets it before a pass.
    tab: usize,
    /// What the dialog showed in its last pass.
    shown: ShownState,
    /// Whether OK files its answer for the host instead of closing ([`held_ok`](HostedParamDialog::held_ok)).
    hold: bool,
    accept_stays_open: bool,
    modeless: bool,
    scope: Option<egui::Id>,
    /// Model invalidations await a context; they are consumed before drawing or confirming.
    retire_rows: Vec<String>,
    filed_button: Option<String>,
    filed_tab: usize,
    /// The OK the host holds back until it answers `answer_ok`, and its refusal, shown until a value changes.
    held: HeldAnswer<DialogFields>,
    /// The picture point the next pass centres the preview on ([`centre_preview`](HostedParamDialog::centre_preview)).
    centre: Option<Pos2>,
    /// The named presets the presets row lists ([`set_presets`](HostedParamDialog::set_presets)).
    presets: Option<HeldPresets>,
    /// The preset edits of the dialog's passes, until the host takes them.
    preset_events: Vec<NamedPresetEvent<String>>,
    /// The rows the last pass or automated set built, which the current preset is read against.
    preset_rows: Vec<Param>,
    /// The preset applied last, by a pick or by automation.
    applied_preset: AppliedPreset,
}

type CloseValues = Box<dyn FnOnce(&Context, &DialogFields, bool) + Send>;

/// The presets a hosted dialog lists: the rows, the values each applies and the built-in names.
struct HeldPresets {
    rows: Vec<PresetRow<String>>,
    values: Vec<(String, DialogFields)>,
    built_in: Vec<String>,
}

/// What a [`HostedParamDialog`] showed in its last pass: whether the Preview check box is held for comparing, and the
/// picture point at the centre of the preview pane.
#[derive(Clone, Copy, Debug, Default)]
struct ShownState {
    comparing: bool,
    centre: Option<Pos2>,
}

/// What a [`HostedParamDialog`]'s host says about rows `build` makes, by row key: the label, a read-only row's text,
/// and whether the row shows.
#[derive(Default)]
struct HostRows {
    labels: Vec<(String, Label)>,
    texts: Vec<(String, Label)>,
    shown: Vec<(String, bool)>,
    actions: Vec<(String, bool)>,
}

impl HostRows {
    /// Puts `value` under `key`, replacing what `key` had.
    fn put<T>(list: &mut Vec<(String, T)>, key: String, value: T) {
        match list.iter_mut().find(|(k, _)| *k == key) {
            Some((_, old)) => *old = value,
            None => list.push((key, value)),
        }
    }

    /// Gives the rows of `dialog`, shared and in every tab, the host's labels and shown states.
    fn apply(&self, dialog: &mut ParamDialog<'_>) {
        if self.labels.is_empty() && self.texts.is_empty() && self.shown.is_empty() {
            return;
        }
        let apply = |params: &mut [Param]| {
            for param in params {
                if let Some((_, label)) = self.labels.iter().find(|(key, _)| *key == param.key) {
                    param.label = label.clone();
                }
                if let ParamKind::ReadOnlyText { text } = &mut param.kind
                    && let Some((_, shown)) = self.texts.iter().find(|(key, _)| *key == param.key)
                {
                    *text = shown.clone();
                }
                if let Some((_, shown)) = self.shown.iter().find(|(key, _)| *key == param.key) {
                    param.shown = *shown;
                }
            }
        };
        apply(dialog.params.to_mut());
        for tab in &mut dialog.tabs {
            apply(&mut tab.params);
        }
    }
}

impl HostedParamDialog {
    /// The rows the user sees, the host's labels and shown states over every tab's rows, and whether the dialog is
    /// read-only. Built on the dialog's own fields, so what `build` writes there stays, as in a pass.
    fn shown_rows(&mut self) -> (Vec<Param>, bool) {
        let mut dialog = (self.build)(&mut self.fields);
        self.rows.apply(&mut dialog);
        let ParamDialog { params, tabs, read_only, .. } = dialog;
        (every_param(params, &tabs).into_owned(), read_only)
    }

    /// Holds OK for the host and withdraws a successful answer instead of closing.
    #[must_use]
    pub fn accept_stays_open(mut self) -> Self {
        self.hold = true;
        self.accept_stays_open = true;
        self
    }

    /// Shows the hosted form modelessly; the default is modal.
    #[must_use]
    pub fn modeless(mut self) -> Self {
        self.modeless = true;
        self
    }

    /// A hosted dialog for the command `key`, opening with `fields`; `build` makes the dialog over the values. The
    /// values open now, as a `ParamDialog`'s first pass opens its own: the remembered values `ctx` keeps over
    /// `fields`, then the defaults of the keys still missing. Automation reads and sets these values before any pass.
    pub fn new(
        ctx: &Context,
        key: impl Into<String>,
        mut fields: DialogFields,
        build: impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static,
    ) -> Self {
        let key = key.into();
        let ParamDialog { params, tabs, remember, remember_for, patterns, previews, .. } = build(&mut fields);
        // No pass runs here: the rows are built in the root scope, whose words name them; only their keys are read.
        let patterns = patterns.map(|source| source.rows(ctx, &Env::of_root(ctx))).unwrap_or_default();
        let params = every_param(params, &tabs).into_owned();
        let saved = remember.and_then(|key| remembered_values(ctx, &key, remember_for));
        ParamDialog::open_values(&params, &patterns, saved.as_ref(), &mut fields);
        let id = dialog_id(key.as_str());
        HostedParamDialog {
            id,
            key,
            instance: Some(id),
            opening: fields.clone(),
            fields,
            build: Box::new(build),
            requests: HostRequests::new(),
            drop_footer_flip: false,
            drawn_colors: None,
            row_alert: None,
            previews,
            preview_on: true,
            close_values: None,
            preview_changed: None,
            picture: None,
            pager: None,
            overlay: None,
            tint: None,
            notes: Vec::new(),
            field_refusals: Vec::new(),
            note_keys: Vec::new(),
            rows: HostRows::default(),
            ready: Ok(()),
            tab: 0,
            shown: ShownState::default(),
            hold: false,
            accept_stays_open: false,
            modeless: false,
            scope: None,
            retire_rows: Vec::new(),
            filed_button: None,
            filed_tab: 0,
            held: HeldAnswer::new(),
            centre: None,
            presets: None,
            preset_rows: params,
            applied_preset: AppliedPreset::default(),
            preset_events: Vec::new(),
        }
    }

    /// A hosted command form: the same as [`new`](HostedParamDialog::new), with `build` making a
    /// [`ParamDialog::command`].
    pub fn command(
        ctx: &Context,
        key: impl Into<String>,
        fields: DialogFields,
        build: impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static,
    ) -> Self {
        Self::new(ctx, key, fields, build)
    }

    /// Names this dialog among others made with the same key (one per document, say), so they keep separate state.
    /// Without it the dialog is the one of its key: dialogs of different keys stay open together, and the same key
    /// opened again replaces it. Its result is taken with [`DialogHost::take_keyed`](crate::dialog::DialogHost::take_keyed)
    /// or by id.
    #[must_use]
    pub fn instance(mut self, instance: impl std::hash::Hash + std::fmt::Debug) -> Self {
        self.id = dialog_id((self.key.as_str(), instance));
        self.instance = Some(self.id);
        self
    }

    /// The values the dialog shows.
    pub fn fields(&self) -> &DialogFields {
        &self.fields
    }

    /// The Browse button that was pressed, once.
    pub fn pick_path(&mut self) -> Option<PathRequest> {
        self.requests.take_path()
    }

    /// The point of the preview picture the last click landed on (`ParamDialogOutput::preview_click`), once.
    pub fn take_preview_click(&mut self) -> Option<Pos2> {
        self.requests.take_preview_click()
    }

    /// Answers the Browse request `key` with the chosen path.
    pub fn answer_path(&mut self, key: impl Into<String>, path: std::path::PathBuf) {
        self.requests.answer_path(key, path);
    }

    /// Answers the eyedropper request `key` with the sampled colour.
    pub fn answer_eyedropper(&mut self, key: impl Into<String>, color: craft_theme::Srgba) {
        self.requests.answer_eyedropper(key, color);
    }

    /// Sets what the preview pane shows from the next pass on: the progress line, the failure or the picture; `None`
    /// shows none.
    pub fn set_preview(&mut self, preview: Option<PreviewState>) {
        self.picture = preview;
    }

    /// Sets the pager row under the preview pane from the next pass on; `None` shows none.
    pub fn set_preview_pager(&mut self, pager: Option<PanePager>) {
        self.pager = pager;
    }

    /// Sets the host's drawing over the preview picture from the next pass on; `None` draws none.
    pub fn set_preview_overlay(&mut self, overlay: Option<SharedOverlay>) {
        self.overlay = overlay;
    }

    /// Sets the tint that multiplies the `Ready` preview picture's colours from the next pass on; `None` shows it
    /// untinted.
    pub fn set_preview_tint(&mut self, tint: Option<DataColor>) {
        self.tint = tint;
    }

    /// Sets the lines shown under the rows, after the build's `below` section, from the next pass on: what the host's
    /// jobs found about the values (pages still being checked, pages a picture covers), which `build` cannot capture
    /// as they change. An empty list shows none.
    pub fn set_notes(&mut self, notes: Vec<Label>) {
        self.notes = notes;
    }

    /// Keys the note at `index` of [`set_notes`](Self::set_notes) for automation with `key`, a whole key the host
    /// supplies, from the next pass on; it holds for whatever note stands at that index.
    pub fn set_note_key(&mut self, index: usize, key: impl Into<Arc<str>>) {
        self.note_keys.retain(|(at, _)| *at != index);
        self.note_keys.push((index, key.into()));
    }

    /// Sets the label of the row `key` from the next pass on, over the one `build` gives: when the words come from the
    /// host's jobs (the pages a box applies to), which `build` cannot capture as they change.
    pub fn set_param_label(&mut self, key: impl Into<String>, label: impl Into<Label>) {
        HostRows::put(&mut self.rows.labels, key.into(), label.into());
    }

    /// Sets the text of the read-only row `key` ([`Param::read_only_text`]) from the next pass on, over the one `build`
    /// gives: a figure the host works out on request (a disk space a Calculate button measures). Other rows ignore it.
    pub fn set_param_text(&mut self, key: impl Into<String>, text: impl Into<Label>) {
        HostRows::put(&mut self.rows.texts, key.into(), text.into());
    }

    /// Sets whether the row `key` shows from the next pass on, over `build`'s [`Param::shown`]: when the host's jobs
    /// decide it (a box offered only when a check finds something). A hidden row takes no space and refuses a set
    /// through automation, as one hidden by [`Param::visible_when`]; its value stays in the fields and the result.
    pub fn set_param_shown(&mut self, key: impl Into<String>, shown: bool) {
        let key = key.into();
        if !shown {
            self.retire_rows.push(key.clone());
        }
        HostRows::put(&mut self.rows.shown, key, shown);
    }

    /// Sets whether the extra footer button `id` shows from the next pass on, as [`set_param_shown`](Self::set_param_shown)
    /// does for a row: a hidden button takes no key and no Tab stop.
    pub fn set_action_shown(&mut self, id: impl Into<String>, shown: bool) {
        HostRows::put(&mut self.rows.actions, id.into(), shown);
    }

    /// Withdraws the held answer: nothing is held, OK is enabled again, the values are kept and the dialog stays open.
    /// With [`set_notes`](Self::set_notes) the notes show a neutral result line.
    pub fn withdraw_ok(&mut self) {
        self.held.withdraw();
    }

    /// Sets whether the host lets OK be pressed from the next pass on: `Err` disables OK, Enter and `confirm`, with
    /// the label as the disabled button's tooltip, whatever `build` allows; `Ok` leaves OK to `build`. A host whose
    /// jobs decide OK (a check that runs over the document) sets it as their results come in.
    pub fn set_ready(&mut self, ready: Result<(), Label>) {
        self.ready = ready;
    }

    /// The step the preview pager took, once.
    pub fn take_preview_step(&mut self) -> Option<PagerStep> {
        self.requests.take_preview_step()
    }

    /// Opens the dialog on the tab `tab` of a tabbed dialog ([`ParamDialog::tabs`]).
    #[must_use]
    pub fn tab(mut self, tab: usize) -> Self {
        self.tab = tab;
        self
    }

    /// Shows the tab `tab` from the next pass on.
    pub fn set_tab(&mut self, tab: usize) {
        self.tab = tab;
    }

    /// The tab shown in the last pass; before the first pass, the tab it opens on.
    pub fn shown_tab(&self) -> usize {
        self.tab
    }

    /// Whether the dialog previews and its Preview check box is on: the host renders the preview while it is. The box
    /// starts on, so this holds from construction.
    pub fn is_previewing(&self) -> bool {
        self.previews && self.preview_on
    }

    /// Whether the Preview check box was held down in the last pass, to compare with the unfiltered picture.
    pub fn is_comparing(&self) -> bool {
        self.shown.comparing
    }

    /// The eyedropper toggle that was pressed, once.
    pub fn take_eyedropper(&mut self) -> Option<EyedropperRequest> {
        self.requests.take_eyedropper()
    }

    /// The Preview check box starts off.
    #[must_use]
    pub fn preview_off(mut self) -> Self {
        self.preview_on = false;
        self
    }

    /// Observe the final live fields and [`Self::is_previewing`] once when the dialog closes,
    /// whether accepted or cancelled (including an external cancel or replacement). The observer
    /// runs before draft retirement and disposal of the dialog; it does not accept the values or
    /// change cancellation's normal cleanup. A held or refused OK does not close the dialog.
    #[must_use]
    pub fn on_close_values(mut self, observer: impl FnOnce(&Context, &DialogFields, bool) + Send + 'static) -> Self {
        self.close_values = Some(Box::new(observer));
        self
    }

    /// Reports changes to the Preview check box so the host can remember its last choice across OK and Cancel.
    #[must_use]
    pub fn on_preview_changed(mut self, report: impl FnMut(bool) + Send + 'static) -> Self {
        self.preview_changed = Some(Box::new(report));
        self
    }

    fn report_preview_change(&mut self, previous: bool) {
        if previous != self.preview_on
            && let Some(report) = self.preview_changed.as_mut()
        {
            report(self.preview_on);
        }
    }

    /// The ids of the actions the custom rows requested since the last call (`CustomContext::request_action`).
    pub fn take_actions(&mut self) -> Vec<String> {
        self.requests.take_actions()
    }

    /// Makes OK file its answer for the host to take instead of closing: the host checks it and answers with
    /// [`answer_ok`](HostedParamDialog::answer_ok). OK stays disabled until then.
    #[must_use]
    pub fn held_ok(mut self) -> Self {
        self.hold = true;
        self
    }

    /// [`held_ok`](HostedParamDialog::held_ok) for a dialog already open.
    pub fn hold_ok(&mut self) {
        self.hold = true;
    }

    /// The OK filed by a held dialog, once.
    pub fn take_ok(&mut self) -> Option<ParamResult> {
        let fields = self.held.take()?;
        let mut result = self.result_of(fields);
        result.button = self.filed_button.clone();
        result.tab = self.filed_tab;
        Some(result)
    }

    /// The host's answer to the held OK: `Ok` closes in the next pass, or withdraws the answer with
    /// [`accept_stays_open`](Self::accept_stays_open); `Err` enables
    /// OK again and shows the label under the rows until a value changes. Without a held OK it does nothing.
    pub fn answer_ok(&mut self, answer: Result<(), Label>) {
        if self.accept_stays_open && answer.is_ok() && self.held.is_waiting() {
            self.held.withdraw();
            self.filed_button = None;
        } else {
            self.held.answer(answer);
        }
    }

    /// `Some`: the host refuses the current values, and OK stays off with `reason` shown under the rows until the values
    /// change; `None` ends the refusal.
    pub fn refuse(&mut self, reason: Option<Label>) {
        match reason {
            Some(reason) => self.held.refuse(reason, self.fields.clone()),
            None => self.held.clear_refusal(),
        }
    }

    /// `Some`: the host refuses the value of the field `key`, and its row shows `reason` under its control in the error
    /// tone, its control reads invalid and OK stays off until the host ends the refusal; `None` ends it. The value
    /// stands, so the user corrects it in place. A refusal of the whole form is [`refuse`](Self::refuse).
    pub fn refuse_field(&mut self, key: &str, reason: Option<Label>) {
        self.field_refusals.retain(|(refused, _)| refused != key);
        if let Some(reason) = reason {
            self.field_refusals.push((key.to_owned(), reason));
        }
    }

    /// Sets the named presets the dialog's presets row lists (`ParamDialog::presets`): the rows, the values each
    /// applies and the built-in names, which `check_name` refuses.
    pub fn set_presets(&mut self, rows: Vec<PresetRow<String>>, values: Vec<(String, DialogFields)>, built_in: Vec<String>) {
        self.presets = Some(HeldPresets { rows, values, built_in });
    }

    /// The preset edits of the last pass (Create, Rename, Delete), once.
    pub fn take_preset_events(&mut self) -> Vec<NamedPresetEvent<String>> {
        std::mem::take(&mut self.preset_events)
    }

    /// Whether an Escape ended a row's sampling in the last pass, once; the next Escape cancels as usual.
    pub fn take_sampling_ended(&mut self) -> bool {
        self.requests.take_sampling_ended()
    }

    /// The help link a row's button reported in the last pass, once.
    pub fn take_help_link(&mut self) -> Option<String> {
        self.requests.take_help_link()
    }

    /// What the Reset footer restores: the opening values with the dialog's `reset_to` over them. `None` in a dialog whose
    /// footer never shows Reset: a read-only one, or one with neither `alt_resets` nor a Reset button.
    fn reset_goal(&self) -> Option<DialogFields> {
        let mut fields = self.fields.clone();
        let ParamDialog { read_only, alt_resets, reset_button, reset_to, .. } = (self.build)(&mut fields);
        let resets = !read_only && (alt_resets || reset_button);
        resets.then(|| reset_target(&self.opening, reset_to.as_ref()))
    }

    /// Gives the rows that `build` added since the dialog opened their defaults, in the values and in the ones Reset
    /// restores. It reads the rows over the opening values: a row that `build` adds for an edited value is a part of that
    /// edit.
    fn open_added_rows(&mut self) {
        let mut values = self.opening.clone();
        let ParamDialog { params, tabs, .. } = (self.build)(&mut values);
        let rows = every_param(params, &tabs).into_owned();
        open_added_rows(&rows, &mut self.opening, &mut self.fields);
    }

    /// Reconciles model invalidations with the registered drafts before acceptance can read them.
    fn reconcile_drafts(&mut self, ctx: &Context) {
        if self.retire_rows.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.retire_rows);
        let Some(scope) = self.scope else { return };
        let params = {
            let mut dialog = (self.build)(&mut self.fields);
            self.rows.apply(&mut dialog);
            every_param(dialog.params, &dialog.tabs).into_owned()
        };
        let owners: Vec<egui::Id> = params
            .iter()
            .filter(|param| !param.visible(&self.fields) || pending.iter().any(|key| param.owns_field(key)))
            .map(|param| Param::draft_owner(self.id, &param.key))
            .collect();
        if !owners.is_empty() {
            crate::contract::retire_drafts(ctx, scope, Some(&owners));
        }
    }

    /// Clears drafts when the scope resets or closes, including cancellation before another draw.
    fn retire_drafts(&mut self, ctx: &Context) {
        self.retire_rows.clear();
        if let Some(scope) = self.scope {
            crate::contract::retire_drafts(ctx, scope, None);
        }
    }

    fn observe_close_values(&mut self, ctx: &Context) {
        let preview = self.is_previewing();
        if let Some(observer) = self.close_values.take() {
            observer(ctx, &self.fields, preview);
        }
    }

    /// The answer OK gives with `fields`: the key, the part a remembering dialog saves and this dialog's id, as the
    /// dialog's own build says them.
    /// A read-only dialog answers with no values, as its OK does.
    fn result_of(&mut self, fields: DialogFields) -> ParamResult {
        let ParamDialog { key, params, tabs, remember, remember_for, read_only, .. } = (self.build)(&mut self.fields);
        let params = every_param(params, &tabs).into_owned();
        let mut result = if read_only {
            ParamDialog::result(key, &params, None, remember_for, DialogFields::new())
        } else {
            ParamDialog::result(key, &params, remember, remember_for, fields)
        };
        result.id = self.id;
        result.tab = if tabs.is_empty() { 0 } else { self.tab.min(tabs.len() - 1) };
        result
    }

    /// The id of the footer button or custom row button that was pressed, once (`ParamDialog::extra_buttons`).
    pub fn take_action(&mut self) -> Option<String> {
        self.requests.take_action()
    }

    /// The row keys an edit changed since the last take: an edit in a row or a set through automation. The host's own
    /// [`set_field`](HostedParamDialog::set_field), its answers and Reset are no edit of a row.
    pub fn take_edited(&mut self) -> Vec<String> {
        self.requests.take_edited()
    }

    /// The fields a set through automation named since the last take, in the order first named, including a field
    /// the set left at the value it had (which [`take_edited`](Self::take_edited) does not list). A request the
    /// dialog refused names none.
    pub fn take_named(&mut self) -> Vec<String> {
        self.requests.take_named()
    }

    /// The folder listing a files row asked for, once.
    pub fn take_listing(&mut self) -> Option<ListingRequest> {
        self.requests.take_listing()
    }

    /// The range alert of a value typed past a row's range and clamped, the invalid-entry alert of an OK over a
    /// row's emptied text ([`Param::alert_when_empty`]), or the invalid-entry alert of a fraction or of text that is
    /// no number typed into a row that reports them ([`Param::strict_whole`]), worded and titled
    /// ([`ParamDialog::alert_title`]), once: the host opens it.
    pub fn take_range_alert(&mut self) -> Option<Alert<'static>> {
        let (title, alert, env) = self.row_alert.take()?;
        Some(match alert {
            RowAlert::OutOfRange(alert) => Alert::range(title, &alert, &env),
            RowAlert::Emptied(alert) => Alert::invalid_entry(title, &alert, &env),
            // Text that is no number left the row its value (`typed` is `kept`, or neither is a number); a fraction
            // was cut to the whole number beside it.
            RowAlert::Invalid(alert) if alert.typed == alert.kept || alert.typed.is_nan() => Alert::invalid_entry(title, &alert, &env),
            RowAlert::Invalid(alert) => Alert::invalid_closest(title, &alert, &env),
        })
    }

    /// Answers the listing request `key` with the `files` of its folder.
    pub fn answer_listing(&mut self, key: impl Into<String>, files: Vec<std::path::PathBuf>) {
        self.requests.answer_listing(key, files);
    }

    /// Sets the value under `key`; the dialog shows it in its next pass. Unchecked: the app writes a value its own
    /// custom row holds (Blur Gallery's pins dragged on the canvas), which has no JSON form to check. It is the app's
    /// own write, not an edit of a row, so it removes no keys a row [`resets`](Param::resets).
    pub fn set_field(&mut self, key: impl Into<String>, value: FieldValue) {
        let key = key.into();
        self.retire_rows.push(key.clone());
        self.fields.set(key, value);
    }

    /// Removes the value under `key`, as if it had never been set; the dialog shows that in its next pass.
    pub fn clear_field(&mut self, key: &str) {
        self.retire_rows.push(key.to_owned());
        self.fields.remove(key);
    }

    /// Centres the preview pane on `point` of the picture in the next pass, as a click on the pane does. Without a
    /// preview picture in that pass the point is dropped.
    pub fn centre_preview(&mut self, point: Pos2) {
        self.centre = Some(point);
    }

    /// The point of the picture at the centre of the preview pane in the last pass; `None` before the pane has shown.
    pub fn preview_centre(&self) -> Option<Pos2> {
        self.shown.centre
    }

    /// Shows `color` as the live preview of the colour row `key` from the next pass on; `None` ends it. The dialog's
    /// values are left as they are.
    pub fn preview_color(&mut self, key: &str, color: Option<craft_theme::Srgba>) {
        self.requests.preview_color(key, color);
    }

    /// The colours the colour rows preview in place of their values, by row key ([`preview_color`](Self::preview_color)).
    pub fn previewed_colors(&self) -> &[(String, Srgba)] {
        self.requests.previewed_colors()
    }

    /// The host cancelled its picker, file dialog or dropper: the requests not taken yet are dropped.
    pub fn cancel_requests(&mut self) {
        self.requests.cancel();
    }
}

/// Checks `value` against the row `field` of `params` and sets it in `fields`, as the user editing the row would; `Err`
/// says why the row refused (`FieldRefusal`). The field is a row's key, its unit key or a custom row's companion key
/// ([`Param::companions`]); a Files row takes a `{files, folder, useFolder}` object and sets its two companion keys with
/// it. A custom row with a set-time rule ([`Param::on_set`]) writes its key and companions through that rule instead.
/// A range number is stored at the decimals an edit stores, except on a row whose readout is truncated, which keeps
/// recorded exact values. A whole-number row takes a number written with a zero fraction (`4.0`), and the refusal of a
/// number row names the numbers it takes. Every dialog built on `Param`s sets its fields through this one rule.
pub fn set_param_field(params: &[Param], fields: &mut DialogFields, field: &str, value: Value) -> Result<(), String> {
    let companion = |param: &Param| matches!(&param.kind, ParamKind::Custom(row) if row.has_companion(field));
    let Some(param) = params.iter().find(|param| param.owns_field(field)) else {
        return Err(FieldRefusal::Unknown.message(field));
    };
    if !param.visible(fields) || !param.enabled(fields) {
        return Err(FieldRefusal::Inactive.message(field));
    }
    let held = fields.get(&param.key).cloned();
    let rule = match &param.kind {
        ParamKind::Custom(row) => row.on_set(),
        _ => None,
    };
    match rule {
        Some(set) => set(fields, field, value)?,
        None => write_param_field(param, fields, field, value, companion(param))?,
    }
    param.changed(held.as_ref(), fields);
    Ok(())
}

/// `set_param_field`'s write of `value` under `field` when the row has no set-time rule: the row's own key, its
/// unit, a choice row's colour key, a Files row's keys or a custom row's companion (`companion`), each checked with
/// `Param::accepts`.
fn write_param_field(param: &Param, fields: &mut DialogFields, field: &str, value: Value, companion: bool) -> Result<(), String> {
    let writes = if companion {
        Some(vec![(field.to_owned(), (!value.is_null()).then_some(FieldValue::Json(value.clone())))])
    } else if param.picked_color_key() == Some(field) {
        read_value(&ParamKind::color(None), value.clone()).map(|read| vec![(field.to_owned(), Some(read))])
    } else if param.key != field {
        value.as_str().map(|unit| vec![(field.to_owned(), Some(FieldValue::Text(unit.to_owned())))])
    } else if matches!(param.kind, ParamKind::Files { .. }) {
        read_files(param, &value)
    } else {
        read_value(&param.kind, value.clone()).map(|read| vec![(field.to_owned(), Some(param.stored_as_edited(read)))])
    };
    // `Param::accepts` checks every key a value sets, the Files row's companions included; `None` clears a key.
    let writes = writes.filter(|writes| writes.iter().all(|(key, read)| read.as_ref().is_none_or(|read| param.accepts(key, read))));
    let Some(writes) = writes else {
        let refusal = FieldRefusal::Rejects(&value).message(field);
        return Err(match param.numbers_taken().filter(|_| param.key == field) {
            Some(numbers) => format!("{refusal}: it takes {numbers}"),
            None => refusal,
        });
    };
    for (key, read) in writes {
        match read {
            Some(read) => fields.set(key, read),
            None => {
                fields.remove(&key);
            }
        }
    }
    Ok(())
}

/// The keys a Files row's `{files, folder, useFolder}` object sets: the row's list, its folder (cleared by a `null` or
/// missing `folder`) and its Files/Folder mode; `None` when `value` is not that object.
fn read_files(param: &Param, value: &Value) -> Option<Vec<(String, Option<FieldValue>)>> {
    let files = read_value(&param.kind, value.clone())?;
    let folder = match value.get("folder") {
        None | Some(Value::Null) => None,
        Some(folder) => Some(FieldValue::Text(folder.as_str()?.to_owned())),
    };
    let use_folder = FieldValue::Bool(value.get("useFolder")?.as_bool()?);
    Some(vec![(param.key.clone(), Some(files)), (param.folder_key(), folder), (param.use_folder_key(), Some(use_folder))])
}

/// `value` read as the value a row of `kind` keeps under its own key; `None` when it isn't one, or the row keeps none.
fn read_value(kind: &ParamKind, value: Value) -> Option<FieldValue> {
    Some(match kind {
        ParamKind::Range { .. } | ParamKind::Angle { .. } | ParamKind::Number { .. } | ParamKind::OptionalNumber { .. } => {
            FieldValue::Number(value.as_f64()?)
        }
        ParamKind::Int { .. } | ParamKind::Channel { .. } => FieldValue::Int(whole_number(&value)?),
        ParamKind::Bool { .. } => FieldValue::Bool(value.as_bool()?),
        ParamKind::Choice { .. } | ParamKind::Radio { .. } | ParamKind::Text { .. } => FieldValue::Text(value.as_str()?.to_owned()),
        ParamKind::Color { alpha: None, .. } => FieldValue::Color(serde_json::from_value(value).ok()?),
        ParamKind::Color { alpha: Some(_), .. } => FieldValue::Rgba(serde_json::from_value(value).ok()?),
        ParamKind::Point { .. } => FieldValue::Point(serde_json::from_value(value).ok()?),
        ParamKind::Grid { .. } => FieldValue::Grid(value.as_array()?.iter().map(whole_number).collect::<Option<_>>()?),
        ParamKind::Blend { .. } | ParamKind::Pattern { .. } => FieldValue::Text(value.as_str()?.to_owned()),
        ParamKind::Files { .. } => {
            let files = value.get("files")?.as_array()?;
            FieldValue::List(files.iter().map(|file| file.as_str().map(|path| FieldValue::Text(path.to_owned()))).collect::<Option<_>>()?)
        }
        ParamKind::Custom(_) => FieldValue::Json(value),
        ParamKind::ReadOnlyText { .. } | ParamKind::Section => return None,
    })
}

impl HoldsOk for HostedParamDialog {
    type Answer = ParamResult;

    fn held_ok(self) -> Self {
        HostedParamDialog::held_ok(self)
    }

    fn take_ok(&mut self) -> Option<ParamResult> {
        HostedParamDialog::take_ok(self)
    }

    fn answer_ok(&mut self, answer: Result<(), Label>) {
        HostedParamDialog::answer_ok(self, answer);
    }
}

impl StackDialog for HostedParamDialog {
    type Result = ParamResult;

    fn id(&self) -> DialogId {
        self.id
    }

    fn modeless(&self) -> bool {
        self.modeless
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<ParamResult>> {
        self.open_added_rows();
        let was_waiting = self.held.is_waiting();
        let finishing = self.held.is_accepted();
        let measuring = crate::runtime::measure::active(ui.ctx());
        if !measuring {
            self.reconcile_drafts(ui.ctx());
        }
        let answers = if measuring { Vec::new() } else { self.requests.take_answers() };
        // A measuring run keeps the centre: the real run of the pass takes it.
        let centre = if measuring { self.centre } else { self.centre.take() };
        let mut dialog = (self.build)(&mut self.fields);
        self.rows.apply(&mut dialog);
        // Kept without presets too: the host may set them and read the current one before the next pass.
        self.preset_rows = every_param(dialog.params.clone(), &dialog.tabs).into_owned();
        dialog.extra_buttons.retain(|(id, _)| self.rows.actions.iter().find(|(key, _)| key == id).is_none_or(|(_, shown)| *shown));
        for param in dialog.params.to_mut().iter_mut().chain(dialog.tabs.iter_mut().flat_map(|tab| &mut tab.params)) {
            param.own_drafts(self.id);
        }
        if self.modeless {
            let shape = dialog.shaped.take();
            dialog = dialog.shaped(move |dialog| {
                let dialog = match shape {
                    Some(Shaped(shape)) => shape(dialog),
                    None => dialog,
                };
                dialog.modeless()
            });
        }
        // A hosted form holds its rows until OK answers the host, so one Escape cancels its typing with it, modeless
        // too, after whatever shape the caller gave it.
        let shape = dialog.shaped.take();
        dialog = dialog.shaped(move |dialog| {
            let dialog = match shape {
                Some(Shaped(shape)) => shape(dialog),
                None => dialog,
            };
            dialog.holds_edits(true)
        });
        self.previews = dialog.previews;
        let preview_before = self.preview_on;
        dialog = dialog
            .preview_on(Bind::bound(&mut self.preview_on))
            .values_opened(self.opening.clone())
            .answers(answers)
            .drop_footer_flip(!measuring && std::mem::take(&mut self.drop_footer_flip))
            .preview_colors(self.requests.previewed_colors().to_vec())
            .field_refusals(self.field_refusals.clone());
        if let Some(drawn) = &self.drawn_colors {
            dialog = dialog.drawn_colors(drawn.clone());
        }
        // A refusal the host keeps holds OK off with its reason whatever the values are.
        if let Some((reason, _)) = self.held.refusal().filter(|_| self.held.refusal_blocks()) {
            dialog = dialog.ok_enabled(false).ok_reason(reason.clone());
        }
        if let Some(presets) = &self.presets {
            dialog = dialog.presets(ParamPresets::new(&presets.rows, &presets.values, &presets.built_in)).applied_preset(&mut self.applied_preset);
        }
        // The held answer also carries a refusal the host keeps on a dialog without a held OK: its notice shows the reason
        // under the rows, and OK is off meanwhile, so nothing is filed.
        if self.hold || self.held.refusal_blocks() {
            dialog = dialog.held(&mut self.held);
        }
        if let Some(point) = centre {
            dialog = dialog.centre_on(point);
        }
        if let Err(reason) = &self.ready {
            dialog = dialog.ok_enabled(false).ok_reason(reason.clone());
        }
        if !self.notes.is_empty() {
            dialog = dialog.host_notes(self.notes.clone()).host_note_keys(self.note_keys.clone());
        }
        if let Some(picture) = self.picture.clone() {
            dialog = dialog.preview(picture);
        }
        if let Some(pager) = self.pager.clone() {
            dialog = dialog.preview_pager(pager);
        }
        if let Some(overlay) = self.overlay.clone() {
            dialog = dialog.preview_overlay(move |cx, transform, rect| overlay(cx, transform, rect));
        }
        if let Some(tint) = self.tint {
            dialog = dialog.preview_tint(tint);
        }
        dialog = dialog.tab(Bind::bound(&mut self.tab));
        let alert_title = dialog.alert_title.clone().unwrap_or_else(|| dialog.title.clone());
        let shown = dialog.show(ui);
        if !measuring {
            self.scope = shown.scope;
            // The filing transition owns the metadata even if the host subsequently selects another tab.
            if !was_waiting && self.held.is_waiting() {
                self.filed_button = shown.accepting_button;
                self.filed_tab = shown.accepted_tab;
            }
        }
        if let Some(mut rows) = shown.rows {
            self.requests.absorb(&mut rows);
            let raised = rows.out_of_range.map(RowAlert::OutOfRange).or(rows.invalid_entry.map(RowAlert::Invalid));
            if let Some(alert) = raised {
                self.row_alert = Some((alert_title.clone(), alert, Env::of(ui)));
            }
        }
        if let Some(alert) = shown.emptied {
            self.row_alert = Some((alert_title, RowAlert::Emptied(alert), Env::of(ui)));
        }
        if let Some(point) = shown.preview_click {
            self.requests.request_preview_click(point);
        }
        // The pass reports a press only in the pass that took the input, so a second pass of the frame files nothing.
        if let Some(action) = shown.action {
            self.requests.request_action(action);
        }
        if let Some(step) = shown.preview_step {
            self.requests.request_preview_step(step);
        }
        self.shown = ShownState { comparing: shown.comparing, centre: shown.preview_centre };
        self.preset_events.extend(shown.presets);
        if !measuring && (shown.closed.is_some() || shown.result.is_some()) {
            self.observe_close_values(ui.ctx());
        }
        if !measuring && shown.closed.is_some() {
            self.retire_drafts(ui.ctx());
        }
        if !measuring {
            self.report_preview_change(preview_before);
        }
        match (shown.result, shown.closed) {
            (Some(mut result), _) => {
                result.id = self.id;
                if finishing {
                    result.button = self.filed_button.take();
                    result.tab = self.filed_tab;
                }
                Some(DialogResult::Ok(result))
            }
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn key(&self) -> Option<&str> {
        Some(&self.key)
    }

    fn instance(&self) -> Option<DialogId> {
        self.instance
    }

    fn confirms_accepted(&self) -> bool {
        true
    }

    fn held_state(&self) -> Option<HeldOk> {
        self.held.state()
    }

    fn take_color_request(&mut self) -> Option<ColorRequest> {
        self.requests.take_color()
    }

    fn answer_color(&mut self, key: &str, color: craft_theme::Srgba) {
        self.requests.answer_color(key, color);
    }

    /// Sets the fields on a clone of the values and commits the clone only when every field is accepted. The rows are
    /// those the user sees: the host's labels and shown states over every tab's rows; a read-only dialog refuses all.
    fn set_json_fields(&mut self, ctx: &Context, fields: &[(String, Value)]) -> Result<(), String> {
        let (params, read_only) = self.shown_rows();
        let mut staged = self.fields.clone();
        let mut preview = self.preview_on;
        let mut applied = self.applied_preset.clone();
        for (field, value) in fields {
            if read_only {
                return Err(FieldRefusal::Inactive.message(field));
            }
            match (field.as_str(), &self.presets) {
                ("preview", _) if self.previews => {
                    preview = value.as_bool().ok_or_else(|| FieldRefusal::Rejects(value).message(field))?;
                }
                ("preset", Some(presets)) => {
                    let preset = value.as_str().and_then(|name| presets.values.iter().find(|(preset, _)| preset == name));
                    let (name, preset) = preset.ok_or_else(|| FieldRefusal::Rejects(value).message(field))?;
                    applied = apply_preset(&params, name, preset, &mut staged);
                }
                _ => set_param_field(&params, &mut staged, field, value.clone())?,
            }
        }
        self.requests.request_set(&params, &self.fields, &staged);
        self.requests.request_named(fields.iter().map(|(key, _)| key.clone()));
        self.retire_rows.extend(edited_rows(&params, &self.fields, &staged));
        self.retire_rows.extend(fields.iter().map(|(key, _)| key.clone()));
        self.fields = staged;
        self.preset_rows = params;
        self.applied_preset = applied;
        let previous = std::mem::replace(&mut self.preview_on, preview);
        self.report_preview_change(previous);
        self.reconcile_drafts(ctx);
        Ok(())
    }

    /// Whether the dialog has a Reset that would change the values.
    fn can_reset(&self) -> bool {
        self.reset_goal().is_some_and(|goal| self.fields != goal)
    }

    /// Runs the restore the Reset footer runs: the opening values with `reset_to` over them. `true` also when the dialog
    /// has these values already; `false`, with the dialog as it was, when its footer never shows Reset.
    fn reset(&mut self, ctx: &Context) -> bool {
        let Some(goal) = self.reset_goal() else { return false };
        self.retire_drafts(ctx);
        self.fields = goal;
        self.requests.drop_answers();
        self.drop_footer_flip = true;
        true
    }

    /// Answers OK as the button does: none while OK is disabled. The result keeps what a remembering dialog saves. A
    /// held dialog files the answer for the host, as its button does, and answers none; once the host accepted the
    /// held answer, it answers that.
    fn confirm(&mut self, ctx: &Context) -> Option<ParamResult> {
        self.reconcile_drafts(ctx);
        if self.held.is_accepted() {
            let fields = self.held.finish()?;
            let mut result = self.result_of(fields);
            result.button = self.filed_button.take();
            result.tab = self.filed_tab;
            self.observe_close_values(ctx);
            self.retire_drafts(ctx);
            return Some(result);
        }
        if self.held.is_waiting() {
            return None;
        }
        // OK is off while the dialog says so, a refusal the host keeps (of the form or of a field) holds it, or the host
        // is not ready.
        let ok_enabled = (self.build)(&mut self.fields).ok_enabled && !self.held.refusal_blocks() && self.field_refusals.is_empty();
        if !ok_enabled || self.ready.is_err() || self.scope.is_some_and(|scope| !crate::contract::drafts_parse(ctx, scope)) {
            return None;
        }
        if self.hold {
            self.filed_button = None;
            self.filed_tab = self.result_of(self.fields.clone()).tab;
            self.held.file(self.fields.clone());
            return None;
        }
        let fields = self.fields.clone();
        self.observe_close_values(ctx);
        self.retire_drafts(ctx);
        Some(self.result_of(fields))
    }

    fn cancelled(&mut self, ctx: &Context) {
        self.observe_close_values(ctx);
        self.retire_drafts(ctx);
    }

    /// The values by parameter key, as [`DialogFields`] serializes them, with the Preview check box under `preview`
    /// for a dialog that previews and, for one with presets, the current preset under `preset`: the one applied last
    /// while the values hold it, else one they equal; `null` when none, or when only presets that differ round to them.
    fn json_fields(&self) -> Option<Value> {
        let mut fields = serde_json::to_value(&self.fields).ok()?;
        if let Some(map) = fields.as_object_mut() {
            if self.previews {
                map.insert("preview".to_owned(), Value::Bool(self.preview_on));
            }
            if let Some(presets) = &self.presets {
                let current = current_preset(&self.preset_rows, &presets.values, &self.fields, &self.applied_preset);
                map.insert("preset".to_owned(), current.map_or(Value::Null, |name| Value::String(name.clone())));
            }
        }
        Some(fields)
    }

    /// Keeps `value` when the row `field` names (a parameter or its unit choice) is shown, takes input, and takes
    /// the value ([`set_param_field`]).
    fn set_json_field(&mut self, ctx: &Context, field: &str, value: Value) -> Result<(), String> {
        self.set_json_fields(ctx, &[(field.to_owned(), value)])
    }

    /// Shows a child picker's live colour in the colour row `key`, as [`HostedParamDialog::preview_color`] does.
    fn preview_color(&mut self, key: &str, color: Option<craft_theme::Srgba>) {
        self.requests.preview_color(key, color);
    }

    /// Draws the color rows in the host's color from the next pass on ([`ParamDialog::drawn_colors`]).
    fn drawn_colors(&mut self, drawn: Option<DrawnColors>) {
        self.drawn_colors = Some(drawn);
    }
}
