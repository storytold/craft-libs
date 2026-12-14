//! `ImageSize`: the Image Size dialog.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use super::{Kit, LinkedSize, Resample, SizeForm, SizingOutput, set_size_json, show_form, size_json, size_valid};
use crate::choice::Checkbox;
use crate::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use crate::dialog::{ChildDialog, DialogId, DialogResult, DialogStack, FieldRefusal, HeldAnswer, HeldOk, StackDialog, dialog_id};
use crate::layout_components::Row;
use crate::pickers::Select;
use crate::runtime::env::{ColumnSize, Label, UnitKind};
use crate::runtime::focus::Initial;
use crate::runtime::{keys, overlay};
use craft_behavior::PixelSize;
use craft_keymap::{Chord, Mods};
use egui::Ui;
use serde_json::json;

mod auto_resolution;
mod fit;
use auto_resolution::HostedAutoResolution;
use fit::FitTo;

/// What Image Size answers with at OK.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ImageSizeResult {
    /// The new size in pixels.
    pub size: PixelSize,
    /// The new resolution, in pixels per inch.
    pub pixels_per_inch: f64,
    /// The unit the width and height showed at OK.
    pub unit: UnitKind,
    /// The unit the resolution showed at OK.
    pub resolution_unit: UnitKind,
    /// The method the pixels are made with; `None` when Resample is off and the pixel count stays.
    pub resample: Option<Resample>,
    /// Whether layer effects scale with the image.
    pub scale_styles: bool,
    /// Whether the resolution differs from the opening one. The opening resolution is held to the dialog's range, so
    /// while this is `false` the app keeps the document's own resolution, which may lie outside it.
    pub resolution_changed: bool,
}

/// What Image Size reports: its response, how it closed and the [`ImageSizeResult`] at OK.
pub type ImageSizeOutput = SizingOutput<ImageSizeResult>;

/// The values Image Size edits: the linked size, the Resample method and Scale Styles. The app builds them when it
/// opens the dialog and keeps them in the binding the dialog edits.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageSizeValues {
    size: LinkedSize,
    method: Resample,
    scale_styles: bool,
    fit_to: FitTo,
}

impl ImageSizeValues {
    /// The document's column size (the Units preference's column width and gutter): the Width row offers Columns,
    /// converted through it. Without one the row offers no Columns.
    #[must_use]
    pub fn column_size(mut self, size: ColumnSize) -> Self {
        self.size = self.size.column_size(size);
        self
    }

    /// What OK answers with for these values.
    fn result(&self) -> ImageSizeResult {
        ImageSizeResult {
            size: self.size.pixels(),
            pixels_per_inch: self.size.pixels_per_inch(),
            unit: self.size.unit(),
            resolution_unit: self.size.resolution_unit(),
            resample: self.size.is_resampling().then_some(self.method),
            scale_styles: self.scale_styles,
            resolution_changed: self.size.resolution_changed(),
        }
    }

    /// The values for a document of `size` pixels, at 72 pixels per inch, in pixels, resampling automatically with
    /// Scale Styles on.
    pub fn new(size: PixelSize) -> Self {
        ImageSizeValues { size: LinkedSize::new(size), method: Resample::Automatic, scale_styles: true, fit_to: FitTo::OriginalSize }
    }

    /// The resolution the document opens with, in pixels per inch.
    #[must_use]
    pub fn pixels_per_inch(mut self, pixels_per_inch: f64) -> Self {
        self.size = self.size.opening_resolution(pixels_per_inch);
        self
    }

    /// The points in an inch of the Points and Picas units: 72, or 72.27 for traditional points.
    #[must_use]
    pub fn points_per_inch(mut self, points_per_inch: f64) -> Self {
        self.size = self.size.points_per_inch(points_per_inch);
        self
    }

    /// The unit the width and height open in.
    #[must_use]
    pub fn unit(mut self, unit: UnitKind) -> Self {
        self.size.set_unit(unit);
        self
    }

    /// The unit the resolution opens in.
    #[must_use]
    pub fn resolution_unit(mut self, unit: UnitKind) -> Self {
        self.size.set_resolution_unit(unit);
        self
    }

    /// Whether Resample opens on; the default is on.
    #[must_use]
    pub fn resampling(mut self, on: bool) -> Self {
        self.size.resampling(on);
        self
    }

    /// The method Resample opens with, and returns to when it is turned on again.
    #[must_use]
    pub fn method(mut self, method: Resample) -> Self {
        self.method = method;
        self
    }

    /// Whether Scale Styles opens on.
    #[must_use]
    pub fn scale_styles(mut self, on: bool) -> Self {
        self.scale_styles = on;
        self
    }
}

impl Default for ImageSizeValues {
    /// The values of an empty document, which the dialog refuses to answer with.
    fn default() -> Self {
        ImageSizeValues::new(PixelSize::new(0, 0))
    }
}

impl SizeForm for ImageSizeValues {
    fn pixels(&self) -> PixelSize {
        self.size.pixels()
    }
}

/// Image Size: the width, height and resolution with a unit each, the chain that keeps the proportions, Resample with
/// its method list and Scale Styles, over a readout of the file size and the dimensions.
///
/// - Keys: Tab walks the fields, Enter is OK unless a field owns it, Escape cancels. Holding Alt turns Cancel into
///   Reset, which restores the values from when the dialog opened and keeps the dialog open. Ctrl/Cmd+Z steps the
///   dialog's own settings.
/// - With Resample off the pixel count is fixed: the width and height in pixels or percent are disabled, and a
///   physical size changes the resolution.
/// - OK is refused while a side is under 1 or over `MAX_DOCUMENT_SIDE` pixels.
/// - Values: the `values` binding holds them; the app builds them with [`ImageSizeValues::new`] when it opens the
///   dialog.
#[must_use = "show the dialog with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct ImageSize<'a> {
    values: Bind<'a, ImageSizeValues>,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    /// The methods the list offers, in the order given; all of them when empty.
    #[prop]
    methods: Vec<Resample>,
    /// The bytes one pixel of the flat image takes, for the file size readout: the mode's colour channels at the
    /// document's depth, no alpha (1/8 for Bitmap, 1 for Indexed).
    #[prop(quantity = "bytes per pixel")]
    bytes_per_pixel: f64,
    /// Where focus goes when the dialog opens: Width (the first field) unless a caller asks for `Initial::Keep`.
    #[prop]
    initial_focus: Initial,
    /// OK files the values in `held` and the dialog stays open until the host answers.
    #[prop(vis = "pub(crate)")]
    held: Option<&'a mut HeldAnswer<ImageSizeValues>>,
    /// When hosted, the flag that asks the host to open Auto Resolution.
    auto_resolution: Option<&'a mut bool>,
}

impl<'a> ImageSize<'a> {
    /// The dialog over `values`.
    pub fn new(values: Bind<'a, ImageSizeValues>) -> Self {
        ImageSize {
            values,
            open: None,
            methods: Vec::new(),
            bytes_per_pixel: 4.0,
            initial_focus: Initial::FirstField,
            held: None,
            auto_resolution: None,
        }
    }

    /// Shows the dialog.
    pub fn show(self, ui: &mut Ui) -> ImageSizeOutput {
        let ImageSize { values, open, methods, bytes_per_pixel, initial_focus, held, mut auto_resolution } = self;
        let kit = Kit::new(ui);
        let entries = Resample::entries(kit.words(), &methods);
        let first_method = entries.first().and_then(|entry| entry.value().copied());

        let words = kit.words();
        let title = words.image_size_title.clone();
        show_form(
            ui,
            title,
            open,
            values,
            (held, initial_focus),
            |ui, state| {
                if let (false, Some(first)) = (entries.iter().any(|entry| entry.value() == Some(&state.method)), first_method) {
                    state.method = first;
                }
                let (now, original) = (state.size.pixels(), state.size.original());
                let tone = kit.tone_of(now);
                let size = kit.file_size(now, bytes_per_pixel);
                // "(was …)" only once the pixel size differs from the document's.
                let shown = if now == original {
                    size
                } else {
                    words.size_was.fill(&[("size", size.as_str()), ("old", kit.file_size(original, bytes_per_pixel).as_str())])
                };
                show_image_size_options(ui, words, shown, tone, &mut state.scale_styles);
                kit.readout(ui, &words.dimensions, kit.dimensions(now), tone);
                kit.refusal(ui, now);
                if show_fit_to(ui, words, state, auto_resolution.is_some())
                    && let Some(request) = auto_resolution.as_deref_mut()
                {
                    *request = true;
                }
                let edited_sides = kit.sides(ui, &mut state.size);
                let edited_resolution = kit.resolution(ui, &mut state.size);
                if edited_sides || edited_resolution {
                    state.fit_to = FitTo::Custom;
                }

                if !ui.is_sizing_pass() && overlay::drawing_top_modal(ui.ctx()) {
                    let owner = ui.scope_id().with("resample-keys");
                    for (key, method) in Resample::KEYS {
                        let chord = Chord::new(Mods::ALT, key);
                        keys::capture(ui.ctx(), owner, chord);
                        while keys::take_claimed(ui.ctx(), owner, chord) {
                            let offered = |method: &Resample| entries.iter().any(|entry| entry.value() == Some(method));
                            if let Some(method) = method.filter(|method| state.size.is_resampling() && offered(method)) {
                                state.method = method;
                                state.fit_to = FitTo::Custom;
                            }
                        }
                    }
                }
                // Resample and its method share a row that starts in the control column.
                Row::new().id_salt("resample-row").show(ui, |ui, _| {
                    let on = Checkbox::new(Bind::given(state.size.is_resampling())).label(words.resample.clone()).id_salt("resample").show(ui);
                    if let Some(on) = on.value().copied() {
                        state.size.resampling(on);
                        state.fit_to = FitTo::Custom;
                    }
                    if state.size.is_resampling() {
                        let picked = Select::new(words.resample_method.clone(), Bind::given(state.method), &entries).id_salt("method").show(ui);
                        if let Some(method) = picked.value().copied() {
                            state.method = method;
                            state.fit_to = FitTo::Custom;
                        }
                    }
                });
            },
            ImageSizeValues::result,
        )
    }
}

/// Shows Fit To and reports a committed request to open Auto Resolution.
fn show_fit_to(ui: &mut Ui, words: &super::SizingWords, state: &mut ImageSizeValues, can_open_auto: bool) -> bool {
    use crate::form::Field;
    let entries = FitTo::entries(words, state.size.is_resampling(), can_open_auto);
    let shown = Field::new(words.fit_to.clone())
        .show(ui, |ui, _| Select::new(words.fit_to.clone(), Bind::given(state.fit_to), &entries).id_salt("fit-to").show(ui))
        .inner;
    let Some(output) = shown else { return false };
    // Browsing proposes a row; only a committed choice changes the parent or opens a child.
    match output.events.ended().and_then(|event| event.value()).copied() {
        Some(FitTo::AutoResolution) => true,
        Some(choice) => {
            state.set_fit_to(choice);
            false
        }
        None => false,
    }
}

fn show_image_size_options(ui: &mut Ui, words: &super::SizingWords, size: String, tone: Option<craft_theme::variant::Tone>, scale_styles: &mut bool) {
    use crate::buttons::IconButton;
    use crate::contract::{PopupKind, Trigger};
    use crate::display::Text;
    use crate::form::Field;
    use crate::menu::{Menu, MenuItem};
    use craft_behavior::IconId;

    Field::new(words.image_size.clone()).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            let text = Text::new(size.clone());
            match tone {
                Some(tone) => text.tone(tone).show(ui),
                None => text.show(ui),
            };
            let label = words.image_size_options.clone();
            let gear = IconButton::new(IconId::new("settings"))
                .label(label.clone())
                .tooltip(label.clone())
                .id_salt("image-size-options")
                .popup(PopupKind::Menu)
                .show(ui);
            let _ = Menu::new(label).opened_by(&gear, Trigger::Click).show(ui, |ui, _| {
                if MenuItem::new(words.scale_styles.clone()).check(*scale_styles).show(ui).ran {
                    *scale_styles = !*scale_styles;
                }
            });
        });
    });
}

/// Builds the dialog over the host-owned values of a [`HostedImageSize`] for one pass.
type Build = dyn for<'b> Fn(Bind<'b, ImageSizeValues>) -> ImageSize<'b> + Send;

/// A hosted Image Size: the `DialogHost` owns the values, and `build` makes the dialog over them each pass. The app
/// opens it with the values of its document and takes the [`ImageSizeResult`] from the host.
///
/// ```ignore
/// host.open(HostedImageSize::new(ImageSizeValues::new(document_size), |values| ImageSize::new(values)));
/// if let Some(DialogResult::Ok(result)) = host.take::<HostedImageSize>() {
///     resize(result);
/// }
/// ```
pub struct HostedImageSize {
    id: DialogId,
    open: bool,
    values: ImageSizeValues,
    build: Box<Build>,
    /// Whether OK files its answer for the host instead of closing ([`held_ok`](HostedImageSize::held_ok)).
    hold: bool,
    /// The OK the host holds back until it answers `answer_ok`.
    held: HeldAnswer<ImageSizeValues>,
    auto_resolution_requested: bool,
    auto_resolution_child: Option<HostedAutoResolution>,
    auto_resolution_result: Option<Receiver<f64>>,
    #[cfg(feature = "testing")]
    facts: crate::testing::StoryOutput,
}

impl HostedImageSize {
    /// The dialog's key: its [`DialogId`] is `dialog_id(KEY)`, so an app finds the open dialog by it.
    pub const KEY: &'static str = "sizing.imageSize";

    /// A dialog opening with `values`; `build` makes it over the values (`ImageSize::new` with its settings).
    pub fn new(values: ImageSizeValues, build: impl for<'b> Fn(Bind<'b, ImageSizeValues>) -> ImageSize<'b> + Send + 'static) -> Self {
        HostedImageSize {
            id: dialog_id(Self::KEY),
            open: true,
            values,
            build: Box::new(build),
            hold: false,
            held: HeldAnswer::new(),
            auto_resolution_requested: false,
            auto_resolution_child: None,
            auto_resolution_result: None,
            #[cfg(feature = "testing")]
            facts: crate::testing::StoryOutput::default(),
        }
    }

    /// The values the dialog shows.
    pub fn values(&self) -> &ImageSizeValues {
        &self.values
    }

    /// Makes OK file its answer for the host to take instead of closing: the host checks it and answers with
    /// [`answer_ok`](Self::answer_ok). OK stays disabled until then.
    #[must_use]
    pub fn held_ok(mut self) -> Self {
        self.hold = true;
        self
    }

    /// [`held_ok`](Self::held_ok) for a dialog already open.
    pub fn hold_ok(&mut self) {
        self.hold = true;
    }

    /// The OK filed by a held dialog, once.
    pub fn take_ok(&mut self) -> Option<ImageSizeResult> {
        self.held.take().map(|values| values.result())
    }

    /// The host's answer to the held OK: `Ok` closes the dialog with the held answer in the next pass; `Err` enables
    /// OK again and shows the label under the rows until a value changes. Without a held OK it does nothing.
    pub fn answer_ok(&mut self, answer: Result<(), Label>) {
        self.held.answer(answer);
    }

    fn apply_auto_resolution(&mut self) {
        match self.auto_resolution_result.as_ref().map(Receiver::try_recv) {
            Some(Ok(ppi)) => {
                self.auto_resolution_result = None;
                if self.values.size.is_resampling() {
                    self.values.size.set_print_resolution(ppi);
                    self.values.fit_to = FitTo::AutoResolution;
                }
            }
            Some(Err(TryRecvError::Disconnected)) => self.auto_resolution_result = None,
            _ => {}
        }
    }
}

impl StackDialog for HostedImageSize {
    type Result = ImageSizeResult;

    /// Answers what OK answers; `None` while OK is refused (a side out of range). A held dialog files the answer for the
    /// host, as its button does, and answers none; once the host accepted the held answer, it answers that.
    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Self::Result> {
        self.apply_auto_resolution();
        if self.auto_resolution_requested {
            return None;
        }
        if self.held.is_accepted() {
            return self.held.finish().map(|values| values.result());
        }
        if self.held.is_waiting() {
            return None;
        }
        if !size_valid(self.values.pixels()) {
            return None;
        }
        if self.hold {
            self.held.file(self.values.clone());
            return None;
        }
        Some(self.values.result())
    }

    fn confirms_accepted(&self) -> bool {
        true
    }

    fn held_state(&self) -> Option<HeldOk> {
        self.held.state()
    }

    /// `width`, `height`, `unit` and `widthUnit` (as the size rows show them), `resolution`, `resolutionUnit`,
    /// `resample` (the method, `null` while Resample is off), `constrain` and `scaleStyles`.
    fn json_fields(&self) -> Option<serde_json::Value> {
        let values = &self.values;
        let mut fields = size_json(&values.size);
        fields.insert("resolution".into(), json!(values.size.resolution()));
        fields.insert("resolutionUnit".into(), json!(values.size.resolution_unit()));
        fields.insert("resample".into(), json!(values.size.is_resampling().then_some(values.method)));
        fields.insert("constrain".into(), json!(values.size.is_linked()));
        fields.insert("scaleStyles".into(), json!(values.scale_styles));
        fields.insert("fitTo".into(), json!(values.fit_to));
        Some(serde_json::Value::Object(fields))
    }

    /// Sets a field through the setter its row calls. The chain and Scale Styles refuse as inactive while their
    /// rows are disabled; `resample` takes a method the dialog lists or `null` (Resample off).
    fn set_json_field(&mut self, _ctx: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        self.apply_auto_resolution();
        let methods = (self.build)(Bind::bound(&mut self.values)).methods;
        let values = &mut self.values;
        if let Some(done) = set_size_json(&mut values.size, field, &value) {
            if done.is_ok() && matches!(field, "width" | "height") {
                values.fit_to = FitTo::Custom;
            }
            return done;
        }
        let rejects = || FieldRefusal::Rejects(&value).message(field);
        match field {
            "fitTo" => {
                let fit = serde_json::from_value::<FitTo>(value.clone()).map_err(|_| rejects())?;
                if fit == FitTo::AutoResolution && values.size.is_resampling() {
                    self.auto_resolution_requested = true;
                } else if !values.set_fit_to(fit) {
                    return Err(FieldRefusal::Inactive.message(field));
                }
            }
            "resolution" => {
                let number = value.as_f64().ok_or_else(rejects)?;
                values.size.set_resolution(number);
                values.fit_to = FitTo::Custom;
            }
            "resolutionUnit" => {
                let kind = serde_json::from_value::<UnitKind>(value.clone()).map_err(|_| rejects())?;
                if !values.size.set_resolution_unit(kind) {
                    return Err(rejects());
                }
            }
            "resample" if value.is_null() => {
                values.size.resampling(false);
                values.fit_to = FitTo::Custom;
            }
            "resample" => {
                let method = serde_json::from_value::<Resample>(value.clone()).map_err(|_| rejects())?;
                if !methods.is_empty() && !methods.contains(&method) {
                    return Err(rejects());
                }
                values.size.resampling(true);
                values.method = method;
                values.fit_to = FitTo::Custom;
            }
            "constrain" => {
                let on = value.as_bool().ok_or_else(rejects)?;
                if !values.size.is_resampling() {
                    return Err(FieldRefusal::Inactive.message(field));
                }
                values.size.lock(on);
            }
            "scaleStyles" => {
                let on = value.as_bool().ok_or_else(rejects)?;
                values.scale_styles = on;
            }
            _ => return Err(FieldRefusal::Unknown.message(field)),
        }
        Ok(())
    }

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, stack: &DialogStack) -> Option<DialogResult<ImageSizeResult>> {
        self.apply_auto_resolution();
        let mut requested = std::mem::take(&mut self.auto_resolution_requested);
        let mut dialog = (self.build)(Bind::bound(&mut self.values)).opened(Bind::bound(&mut self.open));
        dialog.auto_resolution = Some(&mut requested);
        let dialog = if self.hold { dialog.held(&mut self.held) } else { dialog };
        let shown = dialog.show(ui);
        if requested && stack.is_top(self.id) && self.auto_resolution_result.is_none() && self.values.size.is_resampling() {
            let (answer, result) = channel();
            self.auto_resolution_result = Some(result);
            self.auto_resolution_child = Some(HostedAutoResolution::new(ui.ctx(), answer));
        }
        #[cfg(feature = "testing")]
        {
            self.facts = crate::contract::Outcome::story_facts(&shown);
        }
        shown.hosted()
    }

    fn take_child(&mut self) -> Option<ChildDialog> {
        self.auto_resolution_child.take().map(ChildDialog::new)
    }

    fn key(&self) -> Option<&str> {
        Some(Self::KEY)
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.facts.clone()
    }
}
