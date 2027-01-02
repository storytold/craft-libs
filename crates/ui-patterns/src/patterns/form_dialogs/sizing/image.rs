//! `ImageSize`: the Image Size dialog.

use super::{Kit, LENGTH_UNITS, LinkedSize, Resample, SizeForm, SizingOutput, set_size_json, show_form, size_json, size_valid};
use crate::choice::Checkbox;
use crate::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use crate::dialog::{DialogId, DialogResult, DialogStack, FieldRefusal, HeldAnswer, HeldOk, StackDialog, dialog_id, whole_number};
use crate::form::{Field, SliderField, SliderFieldLayout};
use crate::layout::place_in_flow;
use crate::layout_components::{Row, Stack};
use crate::patterns::form_dialogs::{FormDialogWords, PreviewPane, PreviewState, PreviewView, PreviewZoom, TypedSide};
use crate::pickers::Select;
use crate::runtime::env::{ColumnSize, Env, Label, UnitKind};
use crate::runtime::focus::{self, Initial};
use crate::runtime::{keys, overlay};
use craft_behavior::{PixelSize, Proposal};
use craft_keymap::{Chord, Mods};
use egui::{Ui, Vec2, vec2};
use serde_json::json;
use std::sync::{Arc, Mutex};

craft_ui::words! {
    struct NoiseWords {
        reduce_noise: "sizing.reduceNoise" = "Reduce Noise";
    }
}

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
    /// Opted-in noise reduction, 0..=100, only when resampling with Preserve Details.
    /// `None` for existing callers, other methods and Resample off.
    pub noise: Option<u8>,
    /// The width or height the user typed, while the size it made stands ([`LinkedSize::typed`]): an app that records
    /// the step keeps that side (or a percentage) rather than both sides of this image's new size.
    pub typed: Option<TypedSide>,
    /// The accepted edit and its original constraint, even if the link changed before OK.
    pub accepted_typed: Option<TypedSide>,
    /// Whether Constrain Proportions linked the sides at OK (always, with Resample off).
    pub linked: bool,
}

/// What Image Size reports: its response, how it closed and the [`ImageSizeResult`] at OK.
pub type ImageSizeOutput = SizingOutput<ImageSizeResult>;

/// The values Image Size edits: the linked size, the Resample method, Scale Styles and the opted-in noise reduction.
/// The app builds them when it opens the dialog and keeps them in the binding the dialog edits.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageSizeValues {
    size: LinkedSize,
    method: Resample,
    scale_styles: bool,
    noise: Option<u8>,
    physical: LastPhysical,
}

/// The physical length the sides showed last, which turning Resample off switches pixels and percent to. It is a
/// memory of the dialog, not a value it shows: the clones the dialog makes of its values (the copy a pass edits, the
/// opening values Reset puts back, the undo steps) share one memory, so a change to it is never lost with a copy and
/// Reset and undo leave it. It takes no part in equality, which compares what the dialog shows.
#[derive(Clone, Debug)]
struct LastPhysical(Arc<Mutex<UnitChoice>>);

#[derive(Clone, Copy, Debug)]
struct UnitChoice {
    unit: UnitKind,
    revision: u64,
}

impl UnitChoice {
    fn select(&mut self, unit: UnitKind) {
        self.unit = unit;
        // Choosing the current unit again still supersedes an earlier choice.
        self.revision = self.revision.wrapping_add(1);
    }
}

impl LastPhysical {
    fn new(unit: UnitKind) -> Self {
        LastPhysical(Arc::new(Mutex::new(UnitChoice { unit, revision: 0 })))
    }

    fn snapshot(&self) -> Option<UnitChoice> {
        self.0.lock().ok().map(|choice| *choice)
    }

    /// The unit remembered; Inches if the memory cannot be read.
    fn get(&self) -> UnitKind {
        self.snapshot().map_or(UnitKind::Inches, |choice| choice.unit)
    }

    /// Remembers `unit` when it is a physical length.
    fn note(&self, unit: UnitKind) {
        if is_physical(unit)
            && let Ok(mut remembered) = self.0.lock()
        {
            remembered.select(unit);
        }
    }
}

impl PartialEq for LastPhysical {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// Whether `unit` is a physical length the width and height can show: a length unit of the rows other than pixels
/// and percent.
fn is_physical(unit: UnitKind) -> bool {
    !matches!(unit, UnitKind::Pixels | UnitKind::Percent) && LENGTH_UNITS.contains(&unit)
}

impl ImageSizeValues {
    /// Remembers the shared unit when it is a physical length.
    fn note_unit(&self) {
        self.physical.note(self.size.unit());
    }

    /// The physical unit turning Resample off switches pixels and percent to until the sides show another (the unit
    /// used last, which the app keeps); Inches without one. A kind that is not a physical length is ignored.
    #[must_use]
    pub fn physical_unit(self, unit: UnitKind) -> Self {
        self.physical.note(unit);
        self
    }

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
            noise: self.active_noise(),
            typed: self.size.typed(),
            accepted_typed: self.size.accepted_typed(),
            linked: self.size.is_linked(),
        }
    }

    /// The values for a document of `size` pixels, at 72 pixels per inch, in pixels, resampling automatically with
    /// Scale Styles on.
    pub fn new(size: PixelSize) -> Self {
        ImageSizeValues {
            size: LinkedSize::new(size),
            method: Resample::Automatic,
            scale_styles: true,
            noise: None,
            physical: LastPhysical::new(UnitKind::Inches),
        }
    }

    /// Opt into a Reduce Noise row for Preserve Details. Existing callers have no row or JSON
    /// field. The opening percentage is capped at 100; the automation setter validates strictly.
    #[must_use]
    pub fn noise_reduction(mut self, percent: u8) -> Self {
        self.noise = Some(percent.min(100));
        self
    }

    fn active_noise(&self) -> Option<u8> {
        self.noise.filter(|_| self.size.is_resampling() && self.method == Resample::PreserveDetails)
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
        self.note_unit();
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

type ImagePreview<'a> = dyn Fn(&egui::Context, &ImageSizeResult, PixelSize) -> PreviewState + 'a;

/// Image Size: the width, height and resolution with a unit each, the chain that keeps the proportions, Resample with
/// its method list and Scale Styles, over a readout of the file size and the dimensions. An opt-in Reduce Noise row
/// ([`ImageSizeValues::noise_reduction`]) appears under Resample while Resample is on with Preserve Details.
///
/// - Keys: Tab walks the fields, Enter is OK unless a field owns it, Escape cancels. Holding Alt turns Cancel into
///   Reset, which restores the values from when the dialog opened and keeps the dialog open. Ctrl/Cmd+Z steps the
///   dialog's own settings.
/// - With Resample off the pixel count is fixed: the width and height in pixels or percent are disabled, and a
///   physical size changes the resolution. Turning the checkbox off switches them to the physical unit shown last
///   ([`LinkedSize::check_resampling`]); Pixels is greyed in their unit menus, and the method and Dimensions are
///   greyed.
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
    /// Shows a host-rendered picture beside the fields. The host receives the current output settings and
    /// the preview well's maximum width and height in whole logical UI points, carried as a PixelSize.
    /// Supply the centred part of the resized image, or the whole image if smaller. At the fixed 100% zoom,
    /// one output pixel occupies one logical point; the display may use multiple device pixels per point.
    /// Cache renders across unchanged requests. Without this callback, only the fields are shown.
    #[prop(boxed = "Fn(&egui::Context, &ImageSizeResult, PixelSize) -> PreviewState + 'a")]
    preview: Option<Box<ImagePreview<'a>>>,
}

impl<'a> ImageSize<'a> {
    /// The dialog over `values`.
    pub fn new(values: Bind<'a, ImageSizeValues>) -> Self {
        ImageSize { values, open: None, methods: Vec::new(), bytes_per_pixel: 4.0, initial_focus: Initial::FirstField, held: None, preview: None }
    }

    /// Shows the dialog.
    pub fn show(self, ui: &mut Ui) -> ImageSizeOutput {
        let ImageSize { values, open, methods, bytes_per_pixel, initial_focus, held, preview } = self;
        let kit = Kit::new(ui).resample_off_greys_pixels();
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
                // An unfocused dialog enters the size fields on Tab. Reserve their place before the preview
                // or options menu registers its own stop, without moving either control on screen.
                let fields = ui.scope_id().with("image-size-fields");
                if initial_focus == Initial::Keep || (preview.is_some() && initial_focus == Initial::FirstField) {
                    focus::reserve_slot(ui.ctx(), fields);
                }
                let rows = |ui: &mut Ui, state: &mut ImageSizeValues| {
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
                    // Without resampling the pixel dimensions cannot change, so their line is greyed.
                    kit.readout_enabled(ui, &words.dimensions, kit.dimensions(now), tone, state.size.is_resampling());
                    kit.refusal(ui, now);
                    focus::fill_slot(&ui.ctx().clone(), fields, || {
                        kit.sides(ui, &mut state.size);
                        state.note_unit();
                        kit.resolution(ui, &mut state.size);
                    });

                    if !ui.is_sizing_pass() && overlay::drawing_top_modal(ui.ctx()) {
                        let owner = ui.scope_id().with("resample-keys");
                        for (key, method) in Resample::KEYS {
                            let chord = Chord::new(Mods::ALT, key);
                            keys::capture(ui.ctx(), owner, chord);
                            while keys::take_claimed(ui.ctx(), owner, chord) {
                                let offered = |method: &Resample| entries.iter().any(|entry| entry.value() == Some(method));
                                if let Some(method) = method.filter(|method| state.size.is_resampling() && offered(method)) {
                                    state.method = method;
                                }
                            }
                        }
                    }
                    // Resample and its method share a row that starts in the control column.
                    Row::new().id_salt("resample-row").show(ui, |ui, _| {
                        let on = Checkbox::new(Bind::given(state.size.is_resampling())).label(words.resample.clone()).id_salt("resample").show(ui);
                        if let Some(on) = on.value().copied() {
                            state.size.check_resampling(on, state.physical.get());
                        }
                        // Greyed, not hidden, while Resample is off: it keeps the method it returns to.
                        let resampling = state.size.is_resampling();
                        let picked = Select::new(words.resample_method.clone(), Bind::given(state.method), &entries)
                            .id_salt("method")
                            .enabled(resampling)
                            .show(ui);
                        if let (true, Some(method)) = (resampling, picked.value().copied()) {
                            state.method = method;
                        }
                    });
                    if let Some(noise) = state.active_noise() {
                        let label = Env::of(ui).words::<NoiseWords>().reduce_noise.clone();
                        Field::new(label.clone()).id_salt("reduce-noise").show(ui, |ui, _| {
                            let shown = SliderField::new(label.clone(), Bind::given(f64::from(noise)), 0.0..=100.0)
                                .step(1.0)
                                .unit("%")
                                .layout(SliderFieldLayout::Inline)
                                .show(ui);
                            if let Some(value) = shown.value().filter(|value| value.is_finite()) {
                                state.noise = Some(value.round().clamp(0.0, 100.0) as u8);
                            }
                        });
                    }
                };
                if let Some(preview) = preview.as_deref() {
                    let before = state.result();
                    Row::new().show(ui, |ui, _| {
                        Stack::new().show(ui, |ui, _| show_preview(ui, &before, preview));
                        Stack::new().show(ui, |ui, _| rows(ui, state));
                    });
                    if !ui.is_sizing_pass() && state.result() != before {
                        ui.ctx().request_repaint();
                    }
                } else {
                    rows(ui, state);
                }
            },
            ImageSizeValues::result,
        )
    }
}

/// The measured Image Size well at its nominal size. Smaller windows reduce this proportionally.
const IMAGE_SIZE_PREVIEW_WELL: Vec2 = vec2(274.0, 298.0);

fn show_preview(ui: &mut Ui, current: &ImageSizeResult, picture: &ImagePreview<'_>) {
    let nominal = IMAGE_SIZE_PREVIEW_WELL;
    let window = ui.ctx().content_rect().size();
    let scale = 1.0_f32.min(window.x * 0.42 / nominal.x).min(window.y * 0.5 / nominal.y);
    let size = (nominal * scale).floor().max(egui::Vec2::splat(1.0));
    let rect = place_in_flow(ui, size);
    let limit = PixelSize::new(size.x as u32, size.y as u32);
    let label = Env::of(ui).words::<FormDialogWords>().preview.clone();
    let preview = if ui.is_sizing_pass() { PreviewState::Pending(None) } else { picture(ui.ctx(), current, limit) };
    let mut view = PreviewView::fixed();
    view.fit = false;
    // The centre and 100% scale remain fixed until pan and zoom behavior is specified.
    PreviewPane::state(label, preview, &view).click_centres(false).show_at(ui, rect);
    let zoom = |ui: &mut Ui, _: &mut crate::contract::BodyCx<'_>| PreviewZoom::new(&view).show(ui);
    if ui.rect_contains_pointer(rect) {
        Stack::new().show(ui, zoom);
    } else {
        // Keep the row's footprint without publishing unseen controls or shifting the dialog on hover.
        let size = Stack::new().measure_in(ui, Proposal::Ideal, zoom);
        place_in_flow(ui, size);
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
}

impl StackDialog for HostedImageSize {
    type Result = ImageSizeResult;

    /// Answers what OK answers; `None` while OK is refused (a side out of range). A held dialog files the answer for the
    /// host, as its button does, and answers none; once the host accepted the held answer, it answers that.
    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Self::Result> {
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
    /// `noise` is present only for opted-in Preserve Details with Resample on.
    fn json_fields(&self) -> Option<serde_json::Value> {
        let values = &self.values;
        let mut fields = size_json(&values.size);
        fields.insert("resolution".into(), json!(values.size.resolution()));
        fields.insert("resolutionUnit".into(), json!(values.size.resolution_unit()));
        fields.insert("resample".into(), json!(values.size.is_resampling().then_some(values.method)));
        fields.insert("constrain".into(), json!(values.size.is_linked()));
        fields.insert("scaleStyles".into(), json!(values.scale_styles));
        if let Some(noise) = values.active_noise() {
            fields.insert("noise".into(), json!(noise));
        }
        Some(serde_json::Value::Object(fields))
    }

    /// Sets a field through the setter its row calls. The chain and Scale Styles refuse as inactive while their
    /// rows are disabled; `resample` takes a method the dialog lists or `null` (Resample off). `noise` (only after
    /// [`ImageSizeValues::noise_reduction`]) takes a whole percent from 0 to 100 and refuses as inactive unless
    /// Resample is on with Preserve Details; without the opt-in it is an unknown field.
    fn set_json_field(&mut self, _ctx: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        let methods = (self.build)(Bind::bound(&mut self.values)).methods;
        let values = &mut self.values;
        if let Some(done) = set_size_json(&mut values.size, field, &value) {
            values.note_unit();
            return done;
        }
        let rejects = || FieldRefusal::Rejects(&value).message(field);
        match field {
            "noise" if values.noise.is_some() => {
                if values.active_noise().is_none() {
                    return Err(FieldRefusal::Inactive.message(field));
                }
                let percent = whole_number::<u8>(&value).filter(|percent| *percent <= 100);
                values.noise = Some(percent.ok_or_else(rejects)?);
            }
            "resolution" => {
                let number = value.as_f64().ok_or_else(rejects)?;
                values.size.set_resolution(number);
            }
            "resolutionUnit" => {
                let kind = serde_json::from_value::<UnitKind>(value.clone()).map_err(|_| rejects())?;
                if !values.size.set_resolution_unit(kind) {
                    return Err(rejects());
                }
            }
            "resample" if value.is_null() => values.size.resampling(false),
            "resample" => {
                let method = serde_json::from_value::<Resample>(value.clone()).map_err(|_| rejects())?;
                if !methods.is_empty() && !methods.contains(&method) {
                    return Err(rejects());
                }
                values.size.resampling(true);
                values.method = method;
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

    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, serde_json::Value)]) -> Result<(), String> {
        // JSON deliberately omits inactive noise. Restoring just the visible fields would
        // therefore keep a hidden draft changed by an earlier field of a refused batch.
        let before = self.values.clone();
        // Clones share unit memory across undo and reset. Stage changes privately so a refusal
        // never writes through that shared handle over a change made by another clone.
        self.values.physical = LastPhysical::new(before.physical.get());
        let mut staged_revision = 0;
        let mut pending = None;
        for (field, value) in fields {
            if let Err(refusal) = self.set_json_field(ctx, field, value.clone()) {
                self.values = before;
                return Err(refusal);
            }
            // The builder can update another clone between fields. Remember which shared
            // choice this field superseded. Any accepted size field (width and height too) re-notes
            // the dialog's current unit, which bumps the staged revision when that unit is physical.
            if let Some(staged) = self.values.physical.snapshot()
                && staged.revision != staged_revision
            {
                staged_revision = staged.revision;
                pending = before.physical.snapshot().map(|shared| (shared.revision, staged.unit));
            }
        }
        self.values.physical = before.physical;
        if let Some((revision, unit)) = pending
            && let Ok(mut shared) = self.values.physical.0.lock()
            && shared.revision == revision
        {
            shared.select(unit);
        }
        Ok(())
    }

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<ImageSizeResult>> {
        let dialog = (self.build)(Bind::bound(&mut self.values)).opened(Bind::bound(&mut self.open));
        let dialog = if self.hold { dialog.held(&mut self.held) } else { dialog };
        let shown = dialog.show(ui);
        #[cfg(feature = "testing")]
        {
            self.facts = crate::contract::Outcome::story_facts(&shown);
        }
        shown.hosted()
    }

    fn key(&self) -> Option<&str> {
        Some(Self::KEY)
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.facts.clone()
    }
}
