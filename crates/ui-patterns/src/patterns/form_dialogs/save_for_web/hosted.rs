//! HostedSaveForWeb: the Save for Web dialog owned by a DialogHost.

#[cfg(doc)]
use super::MATTE_COLOR_KEY;
use super::model::{
    Animation, ColorTable, ColorTableEdit, ColorTableEvent, OptimizeAnswer, OptimizeRequest, OptimizeScope, OptimizeStart, SaveForWebOptions,
    SaveForWebResult, TableMarks, WantedVariant, WebDocument, WebFormat, WebMatte, WebPreset, WebPresetEvent, WebVariant, reduction_drops_edits,
};
use super::options::{apply_preset, held_blur, switch_format};
use super::{
    BrowserPreview, COLOR_TABLES, DEFAULT_OPTIMIZE_K, EYEDROPPER_KEY, FinishAction, LEAST_PERCENT, Last, MAX_PERCENT, OPENING_SPEED,
    PALETTE_COLOR_KEY, SaveForWebDialog, WEB_SPEEDS, WebInput, WebPane, WebPictures, WebSlice, WebView, ZOOM_RANGE, hex, parse_hex, result_of,
    save_request, shown_percent, web_link,
};
use crate::contract::Bind;
use crate::dialog::{DialogId, DialogResult, DialogStack, FieldRefusal, HeldOk, StackDialog, dialog_id, serde_fields, set_serde_field, whole_number};
use crate::patterns::form_dialogs::FormReset;
use crate::patterns::form_dialogs::host_requests::HostRequests;
use crate::runtime::env::{Env, Label};
use crate::runtime::memory::SaveKey;
use crate::runtime::requests::{ColorRequest, PathRequest};
use craft_behavior::PixelSize;
use craft_theme::Srgba;
use egui::load::SizedTexture;
use egui::{Pos2, Ui};
use serde_json::Value;
use std::path::PathBuf;

craft_ui::words! {
    struct HeldSaveWords {
        optimize_open: "saveForWeb.saveWhileOptimizeOpen" = "Close Optimize before choosing a save destination.";
    }
}

/// A [`SaveForWebDialog`] the [`DialogHost`](crate::dialog::DialogHost) owns. It keeps the settings and what the app
/// answers (the pictures), drops stale answers, keeps the colour and path requests until the app takes them, and
/// finishes with the result when the file dialog's path comes back or the user presses Done.
///
/// ```ignore
/// let mut web = HostedSaveForWeb::new("poster.psd", PixelSize::new(1200, 800), original).animation(Animation::new(12, 24.0));
/// // each pass: for want in web.wanted_variants() { encode(want) -> web.set_variant(variant) }
/// // when web.frame() changed: web.set_original(picture of that frame)
/// // host.take_color_request() -> picker -> host.answer_color(id, MATTE_COLOR_KEY, color)
/// // web.pick_path() -> file dialog -> web.answer_path(key, path)
/// ```
pub struct HostedSaveForWeb {
    id: DialogId,
    name: String,
    size: PixelSize,
    options: SaveForWebOptions,
    presets: Vec<WebPreset>,
    animation: Option<Animation>,
    remember: Option<SaveKey>,
    /// Whether the remembered settings and view were recalled: once, before the first show, OK, set or Reset reads them.
    recalled: bool,
    reset: FormReset<SaveForWebOptions>,
    pictures: WebPictures,
    taken: u64,
    wanted: Vec<WantedVariant>,
    frame: u32,
    requests: HostRequests,
    saving: bool,
    /// The host answered the save request and the dialog has not taken the answer yet.
    answering: bool,
    variant_pending: bool,
    finish_pending: bool,
    confirm_after_variant: Option<FinishAction>,
    accepted_after_variant: Option<(Option<u64>, SaveForWebResult)>,
    refused_after_variant: Option<Label>,
    /// Whether the dialog is open: bound to the dialog's `opened` prop.
    open: bool,
    /// The document's slices.
    slices: Vec<WebSlice>,
    slice_warning: Option<Label>,
    /// The view tab: bound to the dialog's `view` prop, so automation reads and writes it here.
    view: WebView,
    /// The path the app answered the save request with.
    path: Option<PathBuf>,
    document: WebDocument,
    formats: Vec<WebFormat>,
    color_tables: Vec<ColorTable>,
    marks: TableMarks,
    browser: BrowserPreview,
    optimize: bool,
    table_files: bool,
    preview_color: bool,
    profile_unavailable: bool,
    output_settings: bool,
    blur: bool,
    ok_label: Option<Label>,
    /// The host's foreground and background colours, for the Matte list.
    foreground: Option<[u8; 3]>,
    background: Option<[u8; 3]>,
    /// The matte entry and colour the settings came with, for [`Self::matte_colors`] called after [`Self::options`].
    given_matte: (WebMatte, [u8; 3]),
    /// The next confirm answers Done: the settings with no path.
    done: bool,
    /// What automation set on the dialog's own state, handed to the next pass once.
    inputs: Vec<WebInput>,
    browser_pressed: bool,
    output_settings_pressed: bool,
    preset_events: Vec<WebPresetEvent>,
    table_events: Vec<ColorTableEvent>,
    optimize_opened: bool,
    optimize_start: Option<u64>,
    optimize_request: Option<OptimizeRequest>,
    optimize_answer: Option<Result<OptimizeAnswer, Label>>,
    optimize_forget: bool,
    /// What the last pass showed, for `json_fields`.
    speed: f64,
    zoom: Option<f32>,
    selection: Vec<[u8; 3]>,
    optimize_state: Option<(f64, OptimizeStart, OptimizeScope)>,
    /// The pane and picture point of the last Eyedropper click, until the host takes it.
    sample: Option<(WebPane, Pos2)>,
    /// The colour the eyedropper last took.
    eyedropper_color: [u8; 3],
    /// The tool strip's active tool, as the dialog last reported it.
    tool: super::panes::WebTool,
    /// Whether Toggle Slices Visibility hid the slices, as the dialog last reported it.
    slices_hidden: bool,
    /// The settings the last Remember stored, until the host takes them.
    remembered: Option<SaveForWebResult>,
    remember_button: bool,
}

impl HostedSaveForWeb {
    /// The document's slices, for the Slices choice.
    #[must_use]
    pub fn slices(mut self, slices: Vec<WebSlice>) -> Self {
        self.slices = slices;
        self
    }

    /// A notice placed below the preview captions when the host omits slices.
    #[must_use]
    pub fn slice_warning(mut self, warning: Option<Label>) -> Self {
        self.slice_warning = warning;
        self
    }

    /// Picks the variant: a raster or a vector document.
    #[must_use]
    pub fn document(mut self, document: WebDocument) -> Self {
        self.document = document;
        self
    }

    /// The formats the host encodes, in list order.
    #[must_use]
    pub fn formats(mut self, formats: Vec<WebFormat>) -> Self {
        self.formats = formats;
        self
    }

    /// The Color Table list the host offers.
    #[must_use]
    pub fn color_tables(mut self, tables: Vec<ColorTable>) -> Self {
        self.color_tables = tables;
        self
    }

    /// Whether the zoom row has Preview in Browser.
    #[must_use]
    pub fn browser_preview(mut self, preview: BrowserPreview) -> Self {
        self.browser = preview;
        self
    }

    /// Shows "Optimize to File Size…" under the Preset row.
    #[must_use]
    pub fn optimize(mut self) -> Self {
        self.optimize = true;
        self
    }

    /// Holding Alt turns Done into Remember, which keeps the dialog open and hands the settings to
    /// [`take_remembered`](HostedSaveForWeb::take_remembered); automation's `remember` field does the same. For a host
    /// that stores those settings. Without it Done stays Done whatever the Alt state.
    #[must_use]
    pub fn remember_button(mut self) -> Self {
        self.remember_button = true;
        self
    }

    /// Shows Save Color Table… and Load Color Table… in the table menu; each comes back from `take_table_events` as a
    /// [`ColorTableEdit::Save`] or [`ColorTableEdit::Load`] event, and the host asks for the file.
    #[must_use]
    pub fn table_files(mut self) -> Self {
        self.table_files = true;
        self
    }

    /// Shows the preview colour list below Convert to sRGB. Opt in only when the app applies
    /// [`SaveForWebOptions::preview_color`] to the panes, or says which entry it does not simulate. A pick asks for
    /// new encoded previews through [`wanted_variants`](Self::wanted_variants); the Original pane is the app's own
    /// picture and gets no request, so the app reads [`current`](Self::current) each pass and gives the simulated
    /// picture with [`set_original`](Self::set_original).
    #[must_use]
    pub fn preview_color(mut self) -> Self {
        self.preview_color = true;
        self
    }

    /// Greys Embed Color Profile in every format that shows it: the document has no profile the host writes into a
    /// web file (a CMYK document, say). The box shows unticked meanwhile; the setting stays as it is, and the host writes
    /// no profile.
    #[must_use]
    pub fn profile_unavailable(mut self) -> Self {
        self.profile_unavailable = true;
        self
    }

    /// Shows Output Settings… after the output rows; `take_output_settings` reports the press, and the host opens its
    /// own settings. Automation presses it with the field `outputSettingsOpen: true`.
    #[must_use]
    pub fn output_settings(mut self) -> Self {
        self.output_settings = true;
        self
    }

    /// Shows the Blur field under the JPEG quality; the value comes back in [`SaveForWebOptions::blur`]. Off by
    /// default: turn it on once the encoder applies the blur, so the field never shows a setting that does nothing.
    /// Automation's `blur` field is refused until then, so it never reports a blur the encoder does not apply.
    #[must_use]
    pub fn blur(mut self) -> Self {
        self.blur = true;
        self
    }

    /// The label of the confirming button; Save… unless named.
    #[must_use]
    pub fn ok_label(mut self, label: impl Into<Label>) -> Self {
        self.ok_label = Some(label.into());
        self
    }

    /// The pane and the point of its picture, in the picture's pixels, of the last Eyedropper click, once. The host
    /// reads that pixel of the picture it gave the pane and answers its colour with
    /// [`answer_eyedropper`](Self::answer_eyedropper).
    pub fn take_eyedropper_sample(&mut self) -> Option<(WebPane, Pos2)> {
        self.sample.take()
    }

    /// The colour of the pixel the last Eyedropper click landed on: the tool strip's eyedropper colour from the next
    /// pass on.
    pub fn answer_eyedropper(&mut self, color: Srgba) {
        self.requests.answer_eyedropper(EYEDROPPER_KEY, color);
    }

    /// The colour the eyedropper last took; black until it takes one.
    pub fn eyedropper_color(&self) -> [u8; 3] {
        self.eyedropper_color
    }

    /// The host's foreground and background colours: the Matte list's Foreground Color and Background Color stand for
    /// them. Without them those entries are disabled, and settings that name one hold their colour as a picked one.
    #[must_use]
    pub fn matte_colors(mut self, foreground: [u8; 3], background: [u8; 3]) -> Self {
        self.foreground = Some(foreground);
        self.background = Some(background);
        // Settled before the colours were known, a host colour's entry became `Other`: settle what was given again.
        (self.options.matte_kind, self.options.matte) = self.given_matte;
        self.options.settle_matte(self.foreground, self.background);
        self
    }

    /// Preview in Browser was pressed since the last call, once; the host previews `current()`.
    pub fn take_browser_preview(&mut self) -> bool {
        std::mem::take(&mut self.browser_pressed)
    }

    /// Output Settings… was pressed since the last call, once; the host opens its own settings.
    pub fn take_output_settings(&mut self) -> bool {
        std::mem::take(&mut self.output_settings_pressed)
    }

    /// What the user did to the presets since the last call; the host stores them and gives the new list with
    /// `set_presets`.
    pub fn take_preset_events(&mut self) -> Vec<WebPresetEvent> {
        std::mem::take(&mut self.preset_events)
    }

    /// Replaces the Preset list on an open dialog.
    pub fn set_presets(&mut self, presets: Vec<WebPreset>) {
        self.presets = presets;
    }

    /// What the host's colour table says, for the cell marks.
    pub fn set_marks(&mut self, marks: TableMarks) {
        self.marks = marks;
    }

    /// The colour table edits since the last call. The result has those that are left when the dialog closes
    /// ([`SaveForWebResult::table_events`]). While an accepted result waits to be collected there are none, as later
    /// edits are not part of it.
    pub fn take_table_events(&mut self) -> Vec<ColorTableEvent> {
        if self.accepted_after_variant.is_some() {
            return Vec::new();
        }
        std::mem::take(&mut self.table_events)
    }

    /// The Optimize rows opened since the last call; the host answers the opening size.
    pub fn take_optimize_open(&mut self) -> bool {
        std::mem::take(&mut self.optimize_opened)
    }

    /// The Desired File Size the rows open at, in bytes (32 K for `None`).
    pub fn answer_optimize_start(&mut self, bytes: Option<u64>) {
        self.optimize_start = Some(bytes.unwrap_or((DEFAULT_OPTIMIZE_K * 1024.0) as u64));
    }

    /// The search to run, once.
    pub fn take_optimize_request(&mut self) -> Option<OptimizeRequest> {
        self.optimize_request.take()
    }

    /// The host's answer to the search: `Ok` closes the rows and shows the result line; `Err` keeps them open with the
    /// reason.
    pub fn answer_optimize(&mut self, answer: Result<OptimizeAnswer, Label>) {
        self.optimize_answer = Some(answer);
    }

    /// Drops the shown Optimize result: the art changed.
    pub fn forget_optimized(&mut self) {
        self.optimize_forget = true;
    }

    /// The settings Remember (Done while Alt is held, in a dialog with
    /// [`remember_button`](HostedSaveForWeb::remember_button)) stored since the last call, with no path, once: the dialog stays
    /// open, and the host remembers them as it does Done's result, writing no file.
    pub fn take_remembered(&mut self) -> Option<SaveForWebResult> {
        self.remembered.take()
    }

    /// The options as the user left them.
    pub fn current(&self) -> &SaveForWebOptions {
        &self.options
    }

    /// A hosted dialog for the document `name` of `size` pixels showing `original` in the Original pane.
    pub fn new(name: impl Into<String>, size: PixelSize, original: SizedTexture) -> Self {
        let options = SaveForWebOptions::default();
        HostedSaveForWeb {
            given_matte: (options.matte_kind, options.matte),
            id: dialog_id("save-for-web"),
            name: name.into(),
            size,
            options,
            presets: Vec::new(),
            animation: None,
            remember: None,
            recalled: false,
            reset: FormReset::default(),
            pictures: WebPictures::new().original(original),
            taken: 0,
            wanted: Vec::new(),
            frame: 0,
            requests: HostRequests::new(),
            saving: false,
            answering: false,
            variant_pending: false,
            finish_pending: false,
            confirm_after_variant: None,
            accepted_after_variant: None,
            refused_after_variant: None,
            open: true,
            slices: Vec::new(),
            slice_warning: None,
            view: WebView::default(),
            path: None,
            document: WebDocument::default(),
            formats: WebFormat::ALL.to_vec(),
            color_tables: COLOR_TABLES.to_vec(),
            marks: TableMarks::default(),
            browser: BrowserPreview::default(),
            optimize: false,
            table_files: false,
            preview_color: false,
            profile_unavailable: false,
            output_settings: false,
            blur: false,
            ok_label: None,
            foreground: None,
            background: None,
            done: false,
            inputs: Vec::new(),
            browser_pressed: false,
            output_settings_pressed: false,
            preset_events: Vec::new(),
            table_events: Vec::new(),
            optimize_opened: false,
            optimize_start: None,
            optimize_request: None,
            optimize_answer: None,
            optimize_forget: false,
            speed: OPENING_SPEED,
            zoom: None,
            selection: Vec::new(),
            optimize_state: None,
            sample: None,
            eyedropper_color: [0, 0, 0],
            tool: super::panes::WebTool::default(),
            slices_hidden: false,
            remembered: None,
            remember_button: false,
        }
    }

    /// The settings the dialog opens with.
    #[must_use]
    pub fn options(mut self, options: SaveForWebOptions) -> Self {
        self.given_matte = (options.matte_kind, options.matte);
        self.options = options;
        self.options.clamp_exact_size(self.size);
        self.options.settle_matte(self.foreground, self.background);
        self
    }

    /// The Preset list.
    #[must_use]
    pub fn presets(mut self, presets: Vec<WebPreset>) -> Self {
        self.presets = presets;
        self
    }

    /// The document is an animation of `animation.frames` frames.
    #[must_use]
    pub fn animation(mut self, animation: Animation) -> Self {
        self.animation = Some(animation);
        self
    }

    /// Remembers the last view and settings under `key`.
    #[must_use]
    pub fn remember(mut self, key: SaveKey) -> Self {
        self.remember = Some(key);
        self
    }

    /// The frame the panes show; the app encodes this frame.
    pub fn frame(&self) -> u32 {
        self.frame
    }

    /// Shows `original` in the Original pane from the next pass, for example the document at a new
    /// [`frame`](Self::frame) of its animation.
    pub fn set_original(&mut self, original: SizedTexture) {
        self.pictures.original = Some(original);
    }

    /// The panes to encode when they changed since the last call.
    pub fn wanted_variants(&mut self) -> Vec<WantedVariant> {
        std::mem::take(&mut self.wanted)
    }

    /// An encoded pane; one for an older revision than the last asked for is dropped.
    pub fn set_variant(&mut self, variant: WebVariant) {
        if variant.revision >= self.taken {
            self.pictures.set(variant);
        }
    }

    /// The file dialog requested by Save…, keyed [`SAVE_PATH_KEY`](super::SAVE_PATH_KEY), after any pending variant resolves.
    /// Returned once; answer with [`answer_path`](Self::answer_path).
    pub fn pick_path(&mut self) -> Option<PathRequest> {
        self.requests.take_path()
    }

    /// Answers the file dialog request `key` with the chosen path, which finishes the dialog.
    pub fn answer_path(&mut self, key: impl Into<String>, path: PathBuf) {
        self.saving = false;
        self.answering = true;
        self.path = Some(path.clone());
        self.requests.answer_path(key, path);
    }

    /// Whether the format stays: Save… asked for a file name in it, and the dialog has not taken the answer yet.
    fn format_held(&self) -> bool {
        self.saving || self.answering
    }

    /// Whether Save, Done or Remember waits for the selected variant, Save waits for a file name, or automation's Remember
    /// waits for the next pass.
    fn finish_held(&self) -> bool {
        self.format_held() || self.finish_pending || self.confirm_after_variant.is_some() || self.inputs.contains(&WebInput::Remember)
    }

    /// The host cancelled its picker or file dialog: the requests not taken yet are dropped and Save… works again.
    pub fn cancel_requests(&mut self) {
        if let Some((_, mut result)) = self.accepted_after_variant.take() {
            // The dialog stays open, so the host takes the events from it again.
            result.table_events.append(&mut self.table_events);
            self.table_events = result.table_events;
        }
        self.refused_after_variant = None;
        self.confirm_after_variant = None;
        self.saving = false;
        self.answering = false;
        self.requests.cancel();
    }

    /// Replaces the settings and the view with the remembered ones, once, as the dialog's first pass would: automation may
    /// set, reset or confirm before any pass. Reset restores these settings. A remembered Foreground Color or Background
    /// Color matte gets the color that the host gave for it.
    fn recall(&mut self, ctx: &egui::Context) {
        if std::mem::replace(&mut self.recalled, true) {
            return;
        }
        if let Some(last) = self.remember.as_ref().and_then(|key| crate::runtime::memory::saved_value::<Option<Last>>(ctx, key)) {
            self.view = last.view;
            self.options = last.options.recalled(self.preview_color);
            self.options.settle_matte(self.foreground, self.background);
        }
        self.reset = FormReset::new(self.options.clone());
    }

    /// Drops the edits of the generated table when a field or Reset changes the palette's reduction and clears the preset
    /// pick. The dialog's next pass also needs to see the move, since a second change can undo it in the settings.
    fn restore_if_reduced(&mut self, before: (WebFormat, ColorTable, u16, bool)) {
        if reduction_drops_edits(before, self.options.reduction()) {
            self.inputs.push(WebInput::ReductionMoved);
            self.inputs.push(WebInput::Preset(None));
            self.table_events.push(ColorTableEvent { edit: ColorTableEdit::Restore, colors: Vec::new() });
        }
    }

    /// Drops answers superseded by Reset. A pending table edit is kept when the palette reduction stays the same, unless the
    /// edit would pick the Custom table over the restored one, which it does where the app lists that table.
    /// A successful Optimize answer closes the rows without applying its settings or showing a result.
    fn drop_reset_answers(&mut self, same_palette: bool) {
        let picks_custom = self.options.color_table != ColorTable::Custom && self.color_tables.contains(&ColorTable::Custom);
        let keeps_edit = same_palette && !picks_custom;
        self.requests.drop_answers_to(|key| !keeps_edit || key != PALETTE_COLOR_KEY);
        if let Some(Ok(found)) = &mut self.optimize_answer {
            found.options = None;
            self.optimize_forget = true;
        }
    }

    /// The Optimize rows' fields only take a value while the rows are open.
    fn rows_open(&self, field: &str) -> Result<(), String> {
        if self.optimize_state.is_some() { Ok(()) } else { Err(format!("{field}: the Optimize rows are not open")) }
    }
}

/// The value of `field` parsed as `T`, or the refusal message.
fn parsed<T: serde::de::DeserializeOwned>(field: &str, value: &Value) -> Result<T, String> {
    serde_json::from_value(value.clone()).map_err(|_| FieldRefusal::Rejects(value).message(field))
}

impl HostedSaveForWeb {
    fn finish(&mut self, action: FinishAction) -> Option<SaveForWebResult> {
        let path = match action {
            FinishAction::Done => None,
            FinishAction::Save => {
                let Some(path) = self.path.clone() else {
                    if !self.saving {
                        self.requests.request_path(save_request(&self.name, self.options.format));
                        self.saving = true;
                    }
                    return None;
                };
                Some(path)
            }
        };
        Some(result_of(self.options.clone(), path, self.options.output_size(self.size), self.view, self.remember.clone()))
    }

    /// Adds the pending table events to `result`. Later events belong to later settings.
    fn closing(&mut self, mut result: SaveForWebResult) -> SaveForWebResult {
        result.table_events = self.take_table_events();
        result
    }
}

impl StackDialog for HostedSaveForWeb {
    type Result = SaveForWebResult;

    /// Done (the `choice` field) answers at once with the settings and no path. Otherwise it answers only once the app
    /// answered the save request with a path, as the dialog's own Save… does: without a path it asks for the file
    /// dialog as Save… does and answers none. A pending variant holds the confirmation until the choice resolves.
    fn confirm(&mut self, ctx: &egui::Context) -> Option<Self::Result> {
        self.recall(ctx);
        self.refused_after_variant = None;
        if let Some((_, result)) = self.accepted_after_variant.take() {
            return Some(result);
        }
        if self.confirm_after_variant.is_some() {
            return None;
        }
        let action = if std::mem::take(&mut self.done) { FinishAction::Done } else { FinishAction::Save };
        if self.variant_pending {
            self.confirm_after_variant = Some(action);
            return None;
        }
        let result = self.finish(action)?;
        Some(self.closing(result))
    }

    fn take_color_request(&mut self) -> Option<ColorRequest> {
        self.requests.take_color()
    }

    fn answer_color(&mut self, key: &str, color: Srgba) {
        self.requests.answer_color(key, color);
    }

    /// Waiting on a pending variant or file dialog, or Accepted while a deferred result awaits collection.
    fn held_state(&self) -> Option<HeldOk> {
        if self.accepted_after_variant.is_some() {
            Some(HeldOk::Accepted)
        } else if let Some(reason) = &self.refused_after_variant {
            Some(HeldOk::Refused(reason.clone()))
        } else {
            (self.saving || self.confirm_after_variant.is_some()).then_some(HeldOk::Waiting)
        }
    }

    fn json_fields(&self) -> Option<serde_json::Value> {
        let mut fields = serde_fields(&self.options)?;
        let map = fields.as_object_mut()?;
        let size = self.options.output_size(self.size);
        map.insert("width".into(), size.width.into());
        map.insert("height".into(), size.height.into());
        // The percent the Percent row shows: a size set by percent is written at the percent that fits the side limit.
        map.insert("percent".into(), shown_percent(&self.options, size, self.size).into());
        map.insert("__constrain".into(), self.options.constrain_proportions.into());
        map.insert("view".to_owned(), serde_json::to_value(self.view).ok()?);
        map.insert("frame".to_owned(), Value::from(self.frame));
        let path = self.path.as_ref().map_or(Value::Null, |path| Value::String(path.to_string_lossy().into_owned()));
        map.insert("path".to_owned(), path);
        map.insert("kbps".to_owned(), Value::from(self.speed));
        map.insert("zoom".to_owned(), self.zoom.map_or_else(|| Value::from("fit"), Value::from));
        map.insert("choice".to_owned(), Value::from(if self.done { "done" } else { "save" }));
        map.insert("colorSelection".to_owned(), self.selection.iter().map(|color| Value::String(hex(*color))).collect());
        map.insert("eyedropperColor".to_owned(), Value::String(hex(self.eyedropper_color)));
        map.insert("tool".to_owned(), serde_json::to_value(self.tool).ok()?);
        map.insert("slicesVisible".to_owned(), Value::from(!self.slices.is_empty() && !self.slices_hidden));
        if let Some((k, start, scope)) = self.optimize_state {
            map.insert("optimizeK".to_owned(), Value::from(k));
            map.insert("optimizeStart".to_owned(), serde_json::to_value(start).ok()?);
            map.insert("optimizeUse".to_owned(), serde_json::to_value(scope).ok()?);
        }
        Some(fields)
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        // Before the first show a refusal leaves the app's settings, as a refused list does.
        if !self.recalled {
            return self.set_json_fields(ctx, &[(field.to_owned(), value)]);
        }
        let before = self.options.reduction();
        let rejected = || FieldRefusal::Rejects(&value).message(field);
        match field {
            "format" | "preset" if self.format_held() => Err(FieldRefusal::Inactive.message(field)),
            "view" => {
                self.view = parsed(field, &value)?;
                Ok(())
            }
            "path" => {
                let Value::String(path) = &value else { return Err(rejected()) };
                self.path = Some(PathBuf::from(path));
                Ok(())
            }
            // The panes show the frame from the next pass; one past the last frame is the last, as Play keeps it.
            "frame" => {
                let frame = whole_number::<u64>(&value).ok_or_else(rejected)?;
                let last = self.animation.map_or(0, |animation| animation.frames.saturating_sub(1));
                self.frame = u32::try_from(frame).unwrap_or(u32::MAX).min(last);
                Ok(())
            }
            "kbps" => {
                let kbps = value.as_f64().filter(|kbps| WEB_SPEEDS.contains(kbps)).ok_or_else(rejected)?;
                self.speed = kbps;
                self.inputs.push(WebInput::Speed(kbps));
                Ok(())
            }
            "tool" => {
                self.tool = parsed(field, &value)?;
                self.inputs.push(WebInput::Tool(self.tool));
                Ok(())
            }
            // As the strip's toggle, which is disabled while the document has no slices.
            "slicesVisible" => {
                let visible = value.as_bool().filter(|_| !self.slices.is_empty()).ok_or_else(rejected)?;
                self.slices_hidden = !visible;
                self.inputs.push(WebInput::SlicesVisible(visible));
                Ok(())
            }
            "zoom" => {
                let zoom = match &value {
                    Value::String(text) if text == "fit" => None,
                    other => Some(other.as_f64().map(|scale| scale as f32).filter(|scale| ZOOM_RANGE.contains(scale)).ok_or_else(rejected)?),
                };
                self.zoom = zoom;
                self.inputs.push(WebInput::Zoom(zoom));
                Ok(())
            }
            "choice" => {
                self.done = match value.as_str() {
                    Some("done") => true,
                    Some("save") => false,
                    _ => return Err(rejected()),
                };
                Ok(())
            }
            "colorSelection" => {
                let colors = value
                    .as_array()
                    .and_then(|items| items.iter().map(|item| item.as_str().and_then(parse_hex)).collect::<Option<Vec<_>>>())
                    .ok_or_else(rejected)?;
                self.inputs.push(WebInput::Selection(colors));
                Ok(())
            }
            // The Blur row is hidden until the app turns it on, so the field takes no input either.
            "blur" if !self.blur => Err(FieldRefusal::Inactive.message(field)),
            "blur" => {
                let blur = value.as_f64().filter(|blur| blur.is_finite()).ok_or_else(rejected)?;
                self.options.blur = held_blur(blur);
                Ok(())
            }
            "format" => {
                let format: WebFormat = parsed(field, &value)?;
                let landed = switch_format(&mut self.options, &self.presets, format);
                self.options.clamp_exact_size(self.size);
                self.restore_if_reduced(before);
                if let Some(name) = landed {
                    self.inputs.push(WebInput::Preset(Some(name.clone())));
                    self.table_events.push(ColorTableEvent { edit: ColorTableEdit::Preset(name), colors: Vec::new() });
                }
                Ok(())
            }
            "preset" => {
                let name = value.as_str().ok_or_else(rejected)?;
                let preset = self.presets.iter().find(|preset| preset.name == name).ok_or_else(rejected)?;
                apply_preset(&mut self.options, preset);
                self.options.settle_matte(self.foreground, self.background);
                self.restore_if_reduced(before);
                self.inputs.push(WebInput::QualitySet);
                self.inputs.push(WebInput::Preset(Some(name.to_owned())));
                self.table_events.push(ColorTableEvent { edit: ColorTableEdit::Preset(name.to_owned()), colors: Vec::new() });
                Ok(())
            }
            // Remember, as Done while Alt is held: the dialog stays open and the host takes the settings.
            "remember" if self.remember_button => {
                if value != Value::Bool(true) {
                    return Err(rejected());
                }
                self.inputs.push(WebInput::Remember);
                Ok(())
            }
            "outputSettingsOpen" if self.output_settings => {
                if value != Value::Bool(true) {
                    return Err(rejected());
                }
                self.output_settings_pressed = true;
                Ok(())
            }
            "optimizeOpen" => {
                if value != Value::Bool(true) {
                    return Err(rejected());
                }
                self.inputs.push(WebInput::OptimizeOpen);
                Ok(())
            }
            "optimizeK" => {
                self.rows_open(field)?;
                let k = value.as_f64().filter(|k| k.is_finite() && *k > 0.0).ok_or_else(rejected)?;
                self.inputs.push(WebInput::OptimizeK(k));
                Ok(())
            }
            "optimizeStart" => {
                self.rows_open(field)?;
                self.inputs.push(WebInput::OptimizeStart(parsed(field, &value)?));
                Ok(())
            }
            "optimizeUse" => {
                self.rows_open(field)?;
                self.inputs.push(WebInput::OptimizeUse(parsed(field, &value)?));
                Ok(())
            }
            "optimizeGo" => {
                self.rows_open(field)?;
                if value != Value::Bool(true) {
                    return Err(rejected());
                }
                self.inputs.push(WebInput::OptimizeGo);
                Ok(())
            }
            "width" | "height" => {
                let pixels = value.as_f64().filter(|v| v.is_finite() && *v > 0.0).ok_or_else(rejected)?;
                let mut link = web_link(self.size);
                self.options.apply_size(&mut link);
                if field == "width" {
                    link.set_width(pixels);
                } else {
                    link.set_height(pixels);
                }
                self.options.set_exact_size(&link);
                Ok(())
            }
            "__constrain" => {
                let constrain = value.as_bool().ok_or_else(rejected)?;
                let mut link = web_link(self.size);
                self.options.apply_size(&mut link);
                self.options.constrain(&mut link, constrain);
                Ok(())
            }
            "percent" => {
                set_serde_field(&mut self.options, field, value.clone())?;
                // Held to the Percent row's range, as a typed percent is.
                self.options.percent = self.options.percent.clamp(LEAST_PERCENT, MAX_PERCENT);
                self.options.size = None;
                Ok(())
            }
            // A colour set on its own is a picked colour, as the colour picker's answer is.
            "matte" => {
                set_serde_field(&mut self.options, field, value.clone())?;
                self.options.matte_kind = WebMatte::Other;
                Ok(())
            }
            // The entry alone, and the matte follows it. An entry the list does not offer is refused, as its row is
            // disabled.
            "matteKind" => {
                let kind: WebMatte = parsed(field, &value)?;
                if !kind.offered(self.foreground, self.background) {
                    return Err(rejected());
                }
                self.options.matte_kind = kind;
                self.options.resolve_matte(self.foreground, self.background);
                Ok(())
            }
            // As the form does: a count turns the automatic count off, and a table pick sets it for Restrictive only.
            "colors" => {
                set_serde_field(&mut self.options, field, value.clone())?;
                self.options.auto_colors = false;
                self.restore_if_reduced(before);
                Ok(())
            }
            "colorTable" => {
                let table = parsed(field, &value)?;
                self.options.pick_color_table(table);
                self.restore_if_reduced(before);
                Ok(())
            }
            _ => {
                // A table the host does not list is not one its list can show or its encoder was offered.
                if field == "colorTable" && !self.color_tables.contains(&parsed::<ColorTable>(field, &value)?) {
                    return Err(rejected());
                }
                set_serde_field(&mut self.options, field, value.clone())?;
                self.options.clamp_exact_size(self.size);
                self.restore_if_reduced(before);
                if field == "quality" {
                    self.inputs.push(WebInput::QualitySet);
                }
                Ok(())
            }
        }
    }

    /// Sets every field or none. A refused batch leaves the options, the path, the table events and the queued inputs
    /// as they were, and the presses, view, frame, speed, zoom and choice that [`json_fields`](StackDialog::json_fields)
    /// lists or not. They are put back wholesale, not field by field: putting fields back one by one would run each
    /// field's side effect again (a count turns the automatic count off, a reduction change files a Restore, replaying
    /// the old format can apply a preset, a matte colour written back makes the entry Other, a width written back turns
    /// a percentage into an exact size), cannot put back "no path" (replaying an unset destination is refused), and
    /// takes back no input. What the batch queued for the dialog's next pass and for the host (inputs, table edits, a
    /// press of Output Settings…) is dropped, so a refused batch starts nothing; what was queued before the batch stays.
    /// The remembered settings come in with the first field before the first pass: a refusal takes them out again.
    ///
    /// A batch that sets both `matte` and `matteKind` applies the entry after the colour, whatever their order, and is
    /// refused when the entry stands for another colour, which would be lost.
    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, Value)]) -> Result<(), String> {
        let options = self.options.clone();
        let opened = (self.recalled, self.reset.clone());
        let path = self.path.clone();
        let shown = (self.view, self.frame, self.speed, self.zoom, self.done, self.tool, self.slices_hidden);
        let queued = (self.inputs.len(), self.table_events.len(), self.output_settings_pressed);
        let mut ordered: Vec<&(String, Value)> = fields.iter().collect();
        if fields.iter().any(|(field, _)| field == "matte") {
            ordered.sort_by_key(|(field, _)| field == "matteKind");
        }
        let mut colour = None;
        for (field, value) in ordered {
            self.recall(ctx);
            let held = self.options.matte;
            let set = self.set_json_field(ctx, field, value.clone()).and_then(|()| {
                let lost = field == "matteKind" && colour == Some(held) && self.options.matte != held;
                if lost { Err(FieldRefusal::Rejects(value).message(field)) } else { Ok(()) }
            });
            if field == "matte" {
                colour = Some(self.options.matte);
            }
            if let Err(refusal) = set {
                self.options = options;
                (self.recalled, self.reset) = opened;
                self.path = path;
                (self.view, self.frame, self.speed, self.zoom, self.done, self.tool, self.slices_hidden) = shown;
                self.inputs.truncate(queued.0);
                self.table_events.truncate(queued.1);
                self.output_settings_pressed = queued.2;
                return Err(refusal);
            }
        }
        Ok(())
    }

    /// Reset is unavailable while Save, Done or Remember waits, for the selected variant, a file name or the next pass.
    fn can_reset(&self) -> bool {
        !self.finish_held() && self.reset.can_reset(&self.options)
    }

    /// Restores the opening settings, or after Remember the ones it stored. The view, the frame, the download speed and the
    /// destination stay. Settings that change the palette's reduction drop the edits of the generated table, as a field
    /// does.
    fn reset(&mut self, ctx: &egui::Context) -> bool {
        if self.finish_held() {
            return false;
        }
        self.recall(ctx);
        let before = self.options.reduction();
        let reset = self.reset.reset(ctx, &mut self.options);
        if reset {
            let same_palette = self.options.reduction() == before;
            self.drop_reset_answers(same_palette);
        }
        self.restore_if_reduced(before);
        reset
    }

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<SaveForWebResult>> {
        self.recall(ui.ctx());
        // A measuring run keeps the host's answers and the inputs: the real run of the pass takes them.
        let measuring = crate::runtime::measure::active(ui.ctx());
        let frame = crate::runtime::frame::running(ui.ctx()).map(|pass| pass.frame_nr);
        if !measuring
            && self.accepted_after_variant.as_ref().is_some_and(|(accepted_frame, _)| *accepted_frame != frame)
            && let Some((_, result)) = self.accepted_after_variant.take()
        {
            return Some(DialogResult::Ok(result));
        }
        let answers = if measuring { Vec::new() } else { self.requests.take_answers() };
        let mut shown = {
            let dialog = SaveForWebDialog::new(self.name.clone(), self.size, self.pictures.clone(), Bind::bound(&mut self.options))
                .presets(self.presets.clone())
                .saving(self.saving)
                .answers(answers);
            let dialog = SaveForWebDialog {
                animation: self.animation,
                remember: self.remember.clone(),
                slices: &self.slices,
                slice_warning: self.slice_warning.clone(),
                view: Some(Bind::bound(&mut self.view)),
                frame: Some(Bind::bound(&mut self.frame)),
                open: Some(Bind::bound(&mut self.open)),
                document: self.document.clone(),
                formats: &self.formats,
                color_tables: &self.color_tables,
                marks: Some(&self.marks),
                optimize: self.optimize,
                table_files: self.table_files,
                preview_color: self.preview_color,
                profile_unavailable: self.profile_unavailable,
                output_settings: self.output_settings,
                blur: self.blur,
                browser_preview: self.browser.clone(),
                optimize_start: if measuring { None } else { self.optimize_start.take() },
                optimize_answer: if measuring { None } else { self.optimize_answer.take() },
                optimize_forget: !measuring && std::mem::take(&mut self.optimize_forget),
                ok_label: self.ok_label.clone(),
                remember_button: self.remember_button,
                foreground: self.foreground,
                background: self.background,
                inputs: if measuring { Vec::new() } else { std::mem::take(&mut self.inputs) },
                recalled: true,
                hosted_reset: Some(&mut self.reset),
                ..dialog
            };
            // The field setters and both Resets of a hosted dialog file their `Restore` themselves.
            dialog.show_with_bound_restore(ui, false)
        };
        if !measuring {
            self.variant_pending = shown.variant_pending;
            self.finish_pending = shown.finish_pending;
            self.answering = false;
        }
        if let Some(last) = shown.wanted_variants.first() {
            self.taken = last.request.revision;
            self.wanted = shown.wanted_variants;
        }
        if let Some(request) = shown.requests.take_color() {
            self.requests.request_color(request);
        }
        self.preset_events.extend(shown.preset_events);
        self.table_events.extend(shown.table);
        // The footer's Reset runs after the body, and `shown` has the options that the body left.
        if !measuring {
            self.restore_if_reduced(shown.options.reduction());
        }
        self.browser_pressed |= shown.browser_preview;
        self.output_settings_pressed |= shown.output_settings;
        self.optimize_opened |= shown.optimize_open;
        if shown.optimize_request.is_some() {
            self.optimize_request = shown.optimize_request;
        }
        self.speed = shown.speed;
        self.zoom = shown.zoom;
        self.selection = shown.selection;
        self.eyedropper_color = shown.eyedropper_color;
        self.tool = shown.tool;
        self.slices_hidden = shown.slices_hidden;
        if shown.eyedropper.is_some() {
            self.sample = shown.eyedropper;
        }
        self.optimize_state = shown.optimize_state;
        if let Some(remembered) = shown.remembered.take() {
            self.reset.set_opening(remembered.options.clone());
            self.remembered = Some(remembered);
        }
        if !measuring
            && !self.variant_pending
            && shown.closed.is_none()
            && let Some(action) = self.confirm_after_variant.take()
        {
            // A held confirmation already chose Save or Done. A footer click cannot publish a different completion.
            let _ = shown.requests.take_path();
            let accepted = match (action, shown.result.take()) {
                (FinishAction::Done, Some(result)) if result.path.is_none() => Some(result),
                (FinishAction::Save, Some(result)) if result.path.is_some() => Some(result),
                (FinishAction::Save, _) if self.optimize_state.is_some() && self.path.is_none() => {
                    self.refused_after_variant = Some(Env::of(ui).words::<HeldSaveWords>().optimize_open.clone());
                    crate::runtime::frame::refuse(ui.ctx());
                    None
                }
                _ => self.finish(action),
            };
            if let Some(result) = accepted {
                // The automation control channel polls accepted answers before the next dialog pass closes them.
                self.accepted_after_variant = Some((frame, self.closing(result)));
                ui.ctx().request_repaint();
            }
        }
        if let Some(request) = shown.requests.take_path() {
            self.requests.request_path(request);
            self.saving = true;
        }
        match (shown.result, shown.closed) {
            (Some(result), _) => Some(DialogResult::Ok(self.closing(result))),
            (None, Some(_)) => {
                self.saving = false;
                self.requests.cancel();
                Some(DialogResult::Cancel)
            }
            (None, None) => None,
        }
    }

    fn key(&self) -> Option<&str> {
        Some("save-for-web")
    }

    fn cancelled(&mut self, _: &egui::Context) {
        self.cancel_requests();
    }
}
