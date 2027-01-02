//! View > Guides > New Guide, Edit Selected Guides and New Guide Layout: [`NewGuideDialog`] and [`GuideLayoutDialog`]
//! on `FormDialog`, and their `DialogHost` forms.
//!
//! Positions and sizes are lengths: the fields open in the ruler unit ("0 cm") and take any unit Photoshop's fields
//! take ("50%", "2.5 cm", "1in", "12 pt", "3 pc", "100 px"); a bare number is in the ruler unit. Percent is of the
//! target's width for vertical guides, column widths and the left and right margins, and of its height for the rest.
//! [`GuideLayoutOptions::lines`] is the layout calculation, so the dialog's live preview and the app's command make
//! the same `canvas::Guide`s.

mod layout;
pub(crate) mod new_guide;

#[cfg(feature = "suite")]
pub(crate) mod stories;
#[cfg(feature = "suite")]
pub(crate) mod trials;

pub use layout::{GuideGroup, GuideLayoutError, GuideLayoutOptions, GuideLayoutPreset, GuideLength, GuideRect, GuideTarget, GuideUnits, MAX_COUNT};

pub use new_guide::{
    GuideColoring, GuideOrientationChoice, HostedNewGuideDialog, NewGuideDialog, NewGuideOutput, NewGuideValues, OrientationControl, OrientationOrder,
};

use super::color_choice::{self, ColorChoice, ColorRowTexts, apply_color_answers};
use crate::runtime::requests::HostAnswer;

use super::{FormDialog, HostRequests};
use crate::canvas_data::{Guide, GuideColor};

use crate::choice::Checkbox;
use crate::contract::{Bind, EditResponse, Entry, NoValue, Outcome, Props as _, Remember as _, Show as _, ShowContainer as _, Sizing};

use crate::dialog::{ButtonPlace, DialogId, DialogResult, DialogStack, FieldRefusal, StackDialog, dialog_id, whole_number};

use crate::display::Text;
use crate::form::{Field, FieldGroup};

use crate::notices::{Notice, NoticeLayout};

use crate::pickers::Select;
use crate::runtime::env::{Env, Label, UnitKind, Units};

use crate::runtime::overlay::CloseReason;
use crate::sections::GroupBox;
use crate::text::{NumberField, NumberOutput};
use craft_behavior::{EditEvent, EditEvents, EditedPart, NumberCodec, newer_or_start};
use craft_theme::variant::Tone;
use craft_theme::{Rgba, Srgba};

use egui::{Response, Ui};
use serde_json::{Value, json};

use std::cell::{Cell, RefCell};

/// The [`ColorRequest::key`](crate::runtime::requests::ColorRequest::key) of New Guide's Custom colour.
pub const NEW_GUIDE_COLOR_KEY: &str = "guides.newGuide.color";
/// The [`ColorRequest::key`](crate::runtime::requests::ColorRequest::key) of New Guide Layout's Custom colour.
pub const GUIDE_LAYOUT_COLOR_KEY: &str = "guides.layout.color";

/// How far from the origin a guide may be, in pixels.
const MAX_GUIDE_PX: f64 = 1_000_000.0;
/// The largest length a layout field takes, in pixels.
const MAX_LAYOUT_PX: f64 = 300_000.0;

craft_ui::words! {
    /// The words of the guide dialogs (`newGuideDialog`, `guideLayoutDialog`) and of the guide colour list (`guideColor`), English by default (Photoshop's). OK, Cancel and Reset are the common words.
    pub struct GuideDialogWords {
        new_guide_title: "newGuideDialog.title" = "New Guide";
        edit_title: "newGuideDialog.editTitle" = "Edit Selected Guides";
        orientation: "newGuideDialog.orientation" = "Orientation";
        horizontal: "newGuideDialog.horizontal" = "Horizontal";
        vertical: "newGuideDialog.vertical" = "Vertical";
        position: "newGuideDialog.position" = "Position";
        color: "guideColor.label" = "Color";
        custom_color: "guideColor.custom" = "Custom…";
        light_blue: "guideColor.lightBlue" = "Light Blue";
        light_red: "guideColor.lightRed" = "Light Red";
        green: "guideColor.green" = "Green";
        medium_blue: "guideColor.mediumBlue" = "Medium Blue";
        yellow: "guideColor.yellow" = "Yellow";
        magenta: "guideColor.magenta" = "Magenta";
        cyan: "guideColor.cyan" = "Cyan";
        light_gray: "guideColor.lightGray" = "Light Gray";
        black: "guideColor.black" = "Black";
        picker_title: "guideColor.pickerTitle" = "Color Picker (Guides)";
        layout_title: "guideLayoutDialog.title" = "New Guide Layout";
        preset: "guideLayoutDialog.preset" = "Preset";
        preset_custom: "guideLayoutDialog.presetCustom" = "Custom";
        preset_five: "guideLayoutDialog.presetFive" = "5 Columns, 3 Rows";
        preset_eight: "guideLayoutDialog.presetEight" = "8 Columns";
        preset_twelve: "guideLayoutDialog.presetTwelve" = "12 Columns";
        target: "guideLayoutDialog.target" = "Target";
        document: "guideLayoutDialog.document" = "Document";
        selected_artboards: "guideLayoutDialog.selectedArtboards" = "Selected Artboards";
        columns: "guideLayoutDialog.columns" = "Columns";
        rows: "guideLayoutDialog.rows" = "Rows";
        number: "guideLayoutDialog.number" = "Number";
        width: "guideLayoutDialog.width" = "Width";
        height: "guideLayoutDialog.height" = "Height";
        gutter: "guideLayoutDialog.gutter" = "Gutter";
        automatic_size: "guideLayoutDialog.automaticSize" = "Leave empty for automatic size";
        margin: "guideLayoutDialog.margin" = "Margin";
        top: "guideLayoutDialog.top" = "Top";
        left: "guideLayoutDialog.left" = "Left";
        bottom: "guideLayoutDialog.bottom" = "Bottom";
        right: "guideLayoutDialog.right" = "Right";
        center_columns: "guideLayoutDialog.centerColumns" = "Center Columns";
        clear_existing: "guideLayoutDialog.clearExisting" = "Clear Existing Guides";
        invalid: "guideLayoutDialog.invalid" = "Invalid guide layout";
        does_not_fit: "guideLayoutDialog.doesNotFit" = "The columns or rows, their size and gutter must fit inside the margins.";
        margins_too_large: "guideLayoutDialog.marginsTooLarge" = "The margins must leave space inside the target.";
        nothing: "guideLayoutDialog.nothing" = "Turn on Columns, Rows or Margin.";
        too_many: "guideLayoutDialog.tooMany" = "The layout would make too many guides.";
        no_artboards: "guideLayoutDialog.noArtboards" = "Select an artboard or a layer inside one.";
    }
}

/// The name of `color` in the list.
fn color_label(color: GuideColor, words: &GuideDialogWords) -> Label {
    match color {
        GuideColor::LightBlue => words.light_blue.clone(),
        GuideColor::LightRed => words.light_red.clone(),
        GuideColor::Green => words.green.clone(),
        GuideColor::MediumBlue => words.medium_blue.clone(),
        GuideColor::Yellow => words.yellow.clone(),
        GuideColor::Magenta => words.magenta.clone(),
        GuideColor::Cyan => words.cyan.clone(),
        GuideColor::LightGray => words.light_gray.clone(),
        GuideColor::Black => words.black.clone(),
        GuideColor::Custom(_) => words.custom_color.clone(),
    }
}

impl ColorChoice for GuideColor {
    const NAMED: &'static [Self] = &GuideColor::NAMED;
    const CUSTOM_FIRST: bool = true;

    fn from_picked(color: Srgba) -> Self {
        GuideColor::Custom(color.to_rgba())
    }

    fn is_custom(self) -> bool {
        matches!(self, GuideColor::Custom(_))
    }

    fn srgba(self) -> Srgba {
        Srgba::from(self.rgba())
    }
}

/// The guide colour row: Custom first, then Photoshop's nine.
fn color_row(ui: &mut Ui, words: &GuideDialogWords, color: &mut GuideColor, key: &str, requests: &mut HostRequests) {
    let texts = ColorRowTexts { label: words.color.clone(), picker_title: words.picker_title.clone() };
    color_choice::color_row(ui, &texts, color, key, requests, |value| color_label(value, words));
}

/// `value` rounded to `places` decimals, for telling a typed value from the one the field already showed.
fn rounded(value: f64, places: usize) -> f64 {
    let scale = 10f64.powi(i32::try_from(places).unwrap_or(0));
    (value * scale).round() / scale
}

/// What the length fields of a guide dialog read with, and whether one of them shows text that does not parse in
/// this pass.
struct Measure<'a> {
    words: &'a GuideDialogWords,
    numbers: &'a Units,
    units: &'a GuideUnits,
    unparsed: Cell<bool>,
    /// What the number fields of the layout report in this pass; `None` while none is edited.
    edit: Cell<Option<FieldEdit>>,
}

/// The edit of a number field in a pass.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FieldEdit {
    /// The edit goes on.
    Running,
    /// The edit ended, and the field has its value from before it.
    Canceled,
    /// The edit ended with a new value.
    Applied,
}

impl Measure<'_> {
    /// Notes a field's response: OK waits while its text does not parse.
    fn note<T>(&self, field: &EditResponse<T>) {
        if field.unparsed {
            self.unparsed.set(true);
        }
    }

    /// Notes the edit in `events`. An applied edit of one field counts more than a canceled one of another.
    fn note_edit<T>(&self, events: &EditEvents<T>) {
        let edit = match events.ended() {
            Some(EditEvent::Cancel { before: Some(_), .. }) => FieldEdit::Canceled,
            Some(EditEvent::Commit { .. } | EditEvent::Set { .. }) => FieldEdit::Applied,
            _ if events.is_empty() => return,
            _ => FieldEdit::Running,
        };
        if self.edit.get() != Some(FieldEdit::Applied) {
            self.edit.set(Some(edit));
        }
    }

    /// `length` in the ruler unit, across `extent` pixels.
    fn in_ruler(&self, length: GuideLength, extent: f64) -> Option<f64> {
        self.units.to_pixels(length, extent).and_then(|px| self.units.from_pixels(px, self.units.ruler, extent))
    }

    /// The length that the number `typed` in the ruler unit gives: `now` where the field already shows that number.
    fn typed(&self, now: GuideLength, typed: f64, extent: f64) -> GuideLength {
        let ruler = self.units.ruler;
        let places = *ruler.decimals().end();
        let is_shown = self.in_ruler(now, extent).is_some_and(|shown| rounded(shown, places) == rounded(typed, places));
        if is_shown { now } else { GuideLength::new(typed, ruler) }
    }

    /// A number field `label` over the ruler unit showing `shown`, for lengths across `extent` pixels.
    fn input(&self, ui: &mut Ui, label: Label, shown: Option<f64>, extent: f64) -> NumberOutput {
        let ruler = self.units.ruler;
        let places = *ruler.decimals().end();
        let high = self.units.from_pixels(MAX_LAYOUT_PX, ruler, extent).filter(|v| v.is_finite()).unwrap_or(MAX_LAYOUT_PX).max(0.0);
        let codec = NumberCodec::new(self.units.reader(self.numbers, extent), places);
        let field = NumberField::new(label, Bind::given(shown)).codec(codec).range(0.0..=high).step(ruler.step()).unit(self.numbers.symbol(ruler));
        let field = field.show(ui);
        self.note(&field);
        field
    }

    /// A required length row in the ruler unit. A canceled or empty edit puts the length back in its own unit.
    fn length(&self, ui: &mut Ui, label: Label, length: &mut GuideLength, extent: f64) {
        let shown = self.in_ruler(*length, extent).unwrap_or(length.value);
        Field::new(label.clone()).show(ui, |ui, cx| {
            let field = self.input(ui, label.clone(), Some(shown), extent);
            // A required field left empty has its length from before the edit.
            self.note_edit(&field.edit.events.clone().filter_map_or_cancel(|number| number));
            let edited = cx.memory::<EditedPart<GuideLength>>();
            // The field compares numbers only. A length that the app set in another unit stays, whatever its number is.
            edited.land_whole(&field.edit.events, field.empty_draft, length, |length, number| *length = self.typed(*length, number, extent));
        });
    }
}

/// The values of New Guide Layout.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct GuideLayoutValues {
    /// The layout's settings.
    pub options: GuideLayoutOptions,
    /// The guides' colour.
    pub color: GuideColor,
}

impl GuideLayoutValues {
    /// The values for `options` and `color`.
    pub fn new(options: GuideLayoutOptions, color: GuideColor) -> Self {
        GuideLayoutValues { options, color }
    }
}

impl Default for GuideLayoutValues {
    fn default() -> Self {
        GuideLayoutValues::new(GuideLayoutOptions::default(), GuideColor::default())
    }
}

/// What New Guide Layout answers.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct GuideLayoutResult {
    /// The settings the user confirmed.
    pub options: GuideLayoutOptions,
    /// The guides OK commits: the existing guides (unless Clear Existing Guides) and the layout's.
    pub guides: Vec<Guide>,
    /// The colour chosen; the app may keep it as the guide colour preference.
    pub color: Rgba,
}

/// What New Guide Layout reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct GuideLayoutOutput {
    /// The dialog's response.
    pub response: Response,
    /// How the dialog closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
    /// The answer, the pass the dialog closed as OK.
    pub result: Option<GuideLayoutResult>,
    /// The guides the app shows on the canvas in place of the document's while the dialog is open: the full set OK
    /// would commit. `None` with Preview off; the last valid set while a field is invalid.
    pub preview: Option<Vec<Guide>>,
    /// What the dialog asks of the host in this pass (the Custom colour).
    pub requests: HostRequests,
}

impl Outcome for GuideLayoutOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The last layout that was valid, for the preview while a field is invalid.
#[derive(Clone, Default)]
struct LastValid(Option<Vec<Guide>>);

/// New Guide Layout, Photoshop's dialog: Preset and Target lists, Color, the Columns and Rows groups (each a check
/// box with Number, Width or Height, and Gutter), the Margin group (a check box and Top, Left, Bottom, Right), Center
/// Columns and Clear Existing Guides; beside them a column of OK and Cancel with Preview under it.
///
/// - Keys: Tab walks the fields, Enter is OK when the layout is valid, Escape cancels. Holding Alt turns Cancel
///   into Reset, which restores the values from when the dialog opened and keeps the dialog open.
/// - Fields: every length takes any unit and shows the ruler unit; Width and Height left empty mean automatic size.
///   Typing in a layout field turns the preset to Custom; changing target, colour or Preview does not. A group whose
///   box is off greys its fields and keeps their values.
/// - Preview: while Preview is on and the layout is valid, [`GuideLayoutOutput::preview`] is the set the app draws.
///   An invalid layout disables OK and shows the reason under the fields.
/// - Colour: Custom asks the host for a colour (`requests`); the host's answers come back through
///   [`answers`](GuideLayoutDialog::answers).
/// - Values: the `values` binding holds them; the app keeps them for the next open.
#[must_use = "show the dialog with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct GuideLayoutDialog<'a> {
    units: GuideUnits,
    document: GuideRect,
    values: Bind<'a, GuideLayoutValues>,
    /// The selected artboards the Target list offers.
    #[prop]
    artboards: Vec<GuideRect>,
    /// The guides the document has; the layout is added to them.
    #[prop]
    existing: Vec<Guide>,
    /// The key of the first guide the layout makes.
    #[prop]
    first_key: u64,
    /// The host's answers to earlier requests.
    #[prop]
    answers: Vec<HostAnswer>,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    /// Binds the Preview check box to `preview`; without it every open starts with Preview on.
    #[prop]
    preview: Option<Bind<'a, bool>>,
}

impl<'a> GuideLayoutDialog<'a> {
    /// A dialog over `values` for the `document` measured in `units`.
    pub fn new(units: GuideUnits, document: GuideRect, values: Bind<'a, GuideLayoutValues>) -> Self {
        GuideLayoutDialog {
            units,
            document,
            values,
            artboards: Vec::new(),
            existing: Vec::new(),
            first_key: 0,
            answers: Vec::new(),
            open: None,
            preview: None,
        }
    }

    /// Shows the dialog.
    pub fn show(self, ui: &mut Ui) -> GuideLayoutOutput {
        let GuideLayoutDialog { units, document, values, artboards, existing, first_key, answers, open, preview } = self;
        let env = Env::of(ui);
        let words = env.words::<GuideDialogWords>();
        let number_units = env.units();
        let mut dialog =
            FormDialog::new(words.layout_title.clone(), values).outer_gesture(true).answers(answers).preview(preview).button_place(ButtonPlace::Side);
        if let Some(open) = open {
            dialog = dialog.opened(open);
        }
        let valid = RefCell::new(None::<Vec<Guide>>);
        let last = RefCell::new(None::<Vec<Guide>>);
        let measure = Measure { words: &words, numbers: &number_units, units: &units, unparsed: Cell::new(false), edit: Cell::new(None) };
        let rows = Form { document: &document, artboards: &artboards };
        let shown = dialog.show(ui, |ui, form, values| {
            apply_color_answers(form.take_answers(), GUIDE_LAYOUT_COLOR_KEY, &mut values.color);
            measure.unparsed.set(false);
            layout_rows(ui, &measure, &rows, values, form.requests());
            let made = layout_guides(values, &units, &document, &artboards, &existing, first_key);
            let remembered = form.memory::<LastValid>();
            let ok = match made {
                Ok(guides) => {
                    remembered.0 = Some(guides.clone());
                    *valid.borrow_mut() = Some(guides);
                    true
                }
                Err(error) => {
                    *valid.borrow_mut() = None;
                    Notice::new(Tone::Bad, words.invalid.clone()).layout(NoticeLayout::Inline).show(ui);
                    Text::new(error.message(&words)).show(ui);
                    false
                }
            };
            *last.borrow_mut() = remembered.0.clone();
            ok && !measure.unparsed.get()
        });
        let result = shown.accepted.and_then(|values| {
            valid.borrow_mut().take().map(|guides| GuideLayoutResult { options: values.options, guides, color: values.color.rgba() })
        });
        let preview = shown.preview_on.then(|| last.into_inner()).flatten();
        GuideLayoutOutput { response: shown.response, closed: shown.closed, result, preview, requests: shown.requests }
    }
}

/// The guides OK commits for `values`: the layout over its targets, in its colour, beside the `existing` guides. The
/// dialog's body and the hosted dialog's `confirm` both answer with it.
fn layout_guides(
    values: &GuideLayoutValues,
    units: &GuideUnits,
    document: &GuideRect,
    artboards: &[GuideRect],
    existing: &[Guide],
    first_key: u64,
) -> Result<Vec<Guide>, GuideLayoutError> {
    let rects = targets(&values.options, document, artboards);
    values.options.lines(&rects, existing, units, first_key, Some(values.color.rgba()))
}

/// The rectangles the layout fills for its target.
fn targets(options: &GuideLayoutOptions, document: &GuideRect, artboards: &[GuideRect]) -> Vec<GuideRect> {
    match options.target {
        GuideTarget::Document => vec![*document],
        GuideTarget::SelectedArtboards => artboards.to_vec(),
    }
}

/// The widths and heights percentages are of: the first target's.
fn extents(options: &GuideLayoutOptions, document: &GuideRect, artboards: &[GuideRect]) -> (f64, f64) {
    let rect = targets(options, document, artboards).first().copied().unwrap_or(*document);
    (rect.width(), rect.height())
}

/// The fields of New Guide Layout.
fn layout_rows(ui: &mut Ui, measure: &Measure<'_>, form: &Form<'_>, values: &mut GuideLayoutValues, requests: &mut HostRequests) {
    let words = measure.words;
    let before = values.options;
    let (across, down) = extents(&values.options, form.document, form.artboards);
    FieldGroup::new(words.layout_title.clone()).show(ui, |ui, cx| {
        measure.edit.set(None);
        preset_row(ui, words, &mut values.options);
        target_row(ui, words, &mut values.options, !form.artboards.is_empty());
        color_row(ui, words, &mut values.color, GUIDE_LAYOUT_COLOR_KEY, requests);
        group_box(ui, measure, &mut values.options.columns, GroupKind::Columns, across);
        group_box(ui, measure, &mut values.options.rows, GroupKind::Rows, down);
        margin_box(ui, measure, &mut values.options, across, down);
        let center = values.options.center_columns;
        if let Some(on) = Checkbox::new(Bind::given(center)).label(words.center_columns.clone()).show(ui).value().copied() {
            values.options.center_columns = on;
        }
        let clear = values.options.clear_existing;
        if let Some(on) = Checkbox::new(Bind::given(clear)).label(words.clear_existing.clone()).show(ui).value().copied() {
            values.options.clear_existing = on;
        }
        let left = cx.memory::<LeftPreset>();
        let edit = measure.edit.get();
        if turn_custom(&mut values.options, &before) && edit == Some(FieldEdit::Running) {
            left.0 = Some(before);
        }
        if edit == Some(FieldEdit::Canceled)
            && let Some(held) = left.0.take().filter(|held| values.options.same_fields(held))
        {
            // The canceled edit was the only change since the preset, so the fields are the preset's again.
            values.options.preset = held.preset;
        }
        if edit == Some(FieldEdit::Applied) || values.options.preset != GuideLayoutPreset::Custom {
            left.0 = None;
        }
    });
}

/// The options from before the running edit of a field turned the preset to Custom.
#[derive(Clone, Default)]
struct LeftPreset(Option<GuideLayoutOptions>);

/// Turns the preset to Custom when a layout field changed from `before` and the preset did not: an edit leaves the
/// preset, a preset pick does not. Changing target, colour or Preview is no layout field. Returns whether it left a preset.
fn turn_custom(options: &mut GuideLayoutOptions, before: &GuideLayoutOptions) -> bool {
    let turns = !options.same_fields(before) && options.preset == before.preset && before.preset != GuideLayoutPreset::Custom;
    if turns {
        options.preset = GuideLayoutPreset::Custom;
    }
    turns
}

/// What the layout rows read besides the values.
struct Form<'a> {
    document: &'a GuideRect,
    artboards: &'a [GuideRect],
}

fn preset_row(ui: &mut Ui, words: &GuideDialogWords, options: &mut GuideLayoutOptions) {
    let entries: Vec<Entry<GuideLayoutPreset>> = GuideLayoutPreset::ALL.into_iter().map(|preset| Entry::new(preset, preset.label(words))).collect();
    let current = options.preset;
    Field::new(words.preset.clone()).show(ui, |ui, cx| {
        let edited = cx.memory::<EditedPart<GuideLayoutOptions>>();
        // A layout field that the app changes turns the preset to Custom.
        let shown = edited.entry(current, |left| left.preset, |preset| *preset == GuideLayoutPreset::Custom);
        let picked = Select::new(words.preset.clone(), Bind::given(shown), &entries).sizing(Sizing::Content).show(ui);
        // A preset leaves the target and Clear Existing Guides alone, so a change of these is no part of the edit.
        let mut layout = GuideLayoutOptions { target: GuideTarget::default(), clear_existing: false, ..*options };
        edited.land_entry(&picked.events, &mut layout, merged_layout, pick_preset);
        *options = GuideLayoutOptions { target: options.target, clear_existing: options.clear_existing, ..layout };
    });
}

/// The layout that Escape in the Preset list puts back: `start` with each setting that the app changed since the list `left`
/// the layout, where `now` is the current one. A setting of the app turns the preset to Custom.
fn merged_layout(start: &GuideLayoutOptions, left: &GuideLayoutOptions, now: &GuideLayoutOptions) -> GuideLayoutOptions {
    let group = |start: &GuideGroup, left: &GuideGroup, now: &GuideGroup| GuideGroup {
        enabled: newer_or_start(&start.enabled, &left.enabled, &now.enabled),
        number: newer_or_start(&start.number, &left.number, &now.number),
        size: newer_or_start(&start.size, &left.size, &now.size),
        gutter: newer_or_start(&start.gutter, &left.gutter, &now.gutter),
    };
    let mut next = GuideLayoutOptions {
        preset: newer_or_start(&start.preset, &left.preset, &now.preset),
        columns: group(&start.columns, &left.columns, &now.columns),
        rows: group(&start.rows, &left.rows, &now.rows),
        margin_enabled: newer_or_start(&start.margin_enabled, &left.margin_enabled, &now.margin_enabled),
        margin: [0, 1, 2, 3].map(|side| newer_or_start(&start.margin[side], &left.margin[side], &now.margin[side])),
        center_columns: newer_or_start(&start.center_columns, &left.center_columns, &now.center_columns),
        ..*now
    };
    if next.preset == start.preset && !next.same_fields(start) {
        next.preset = GuideLayoutPreset::Custom;
    }
    next
}

/// Applies `preset` to `options` as a pick in the Preset list does.
fn pick_preset(options: &mut GuideLayoutOptions, preset: GuideLayoutPreset) {
    preset.apply(options);
    options.preset = preset;
}

/// The automation names of the presets.
const PRESET_NAMES: [(GuideLayoutPreset, &str); 4] = [
    (GuideLayoutPreset::Custom, "custom"),
    (GuideLayoutPreset::FiveColumnsThreeRows, "fiveColumnsThreeRows"),
    (GuideLayoutPreset::EightColumns, "eightColumns"),
    (GuideLayoutPreset::TwelveColumns, "twelveColumns"),
];

/// The automation names of the targets.
const TARGET_NAMES: [(GuideTarget, &str); 2] = [(GuideTarget::Document, "document"), (GuideTarget::SelectedArtboards, "selectedArtboards")];

/// The automation name of `item` in `names`.
fn name_of<T: PartialEq + Copy>(names: &[(T, &'static str)], item: T) -> Value {
    names.iter().find(|(named, _)| *named == item).map_or(Value::Null, |(_, name)| json!(name))
}

/// The item `value` names in `names`.
fn named<T: Copy>(names: &[(T, &'static str)], value: &Value) -> Option<T> {
    let name = value.as_str()?;
    names.iter().find(|(_, named)| *named == name).map(|(item, _)| *item)
}

/// A guide colour as automation reads it: the colour in the `Srgba` form.
fn color_json(color: GuideColor) -> Value {
    json!(Srgba::from(color.rgba()))
}

/// The guide colour `value` gives in the `Srgba` form: a named colour when it is one, else Custom, as the colour
/// row shows a picked colour.
fn read_color(value: &Value) -> Option<GuideColor> {
    let color = serde_json::from_value::<Srgba>(value.clone()).ok()?;
    Some(GuideColor::from_rgba(color.to_rgba()))
}

/// A layout length as automation reads it: `{value, unit}`.
fn length_json(length: GuideLength) -> Value {
    json!({ "value": length.value, "unit": length.unit })
}

/// The length `value` gives as `{value, unit}`: a number of at least 0 in pixels, percent or a length unit, what the
/// layout fields take.
fn read_length(value: &Value) -> Option<GuideLength> {
    let number = value.get("value")?.as_f64().filter(|number| *number >= 0.0)?;
    let unit = serde_json::from_value::<UnitKind>(value.get("unit")?.clone()).ok()?;
    let takes = matches!(unit, UnitKind::Pixels | UnitKind::Percent) || UnitKind::LENGTHS.contains(&unit);
    takes.then_some(GuideLength::new(number, unit))
}

/// A column or row group as automation reads it: `{enabled, number, size, gutter}`, `size` `null` for automatic.
fn group_json(group: &GuideGroup) -> Value {
    json!({
        "enabled": group.enabled,
        "number": group.number,
        "size": group.size.map(length_json),
        "gutter": length_json(group.gutter),
    })
}

/// The group `value` gives as [`group_json`] writes it; `number` 1 to [`MAX_COUNT`].
fn read_group(value: &Value) -> Option<GuideGroup> {
    let enabled = value.get("enabled")?.as_bool()?;
    let number = whole_number::<u32>(value.get("number")?).filter(|number| (1..=MAX_COUNT).contains(number))?;
    let size = match value.get("size")? {
        Value::Null => None,
        size => Some(read_length(size)?),
    };
    let gutter = read_length(value.get("gutter")?)?;
    Some(GuideGroup::new(enabled, number, size, gutter))
}

fn target_row(ui: &mut Ui, words: &GuideDialogWords, options: &mut GuideLayoutOptions, artboards: bool) {
    let mut entries = vec![Entry::new(GuideTarget::Document, words.document.clone())];
    if artboards {
        entries.push(Entry::new(GuideTarget::SelectedArtboards, words.selected_artboards.clone()));
    }
    let current = options.target;
    Field::new(words.target.clone()).show(ui, |ui, _| {
        if let Some(picked) = Select::new(words.target.clone(), Bind::given(current), &entries).sizing(Sizing::Content).show(ui).landed().copied() {
            options.target = picked;
        }
    });
}

#[derive(Clone, Copy, PartialEq)]
enum GroupKind {
    Columns,
    Rows,
}

fn group_box(ui: &mut Ui, measure: &Measure<'_>, group: &mut GuideGroup, kind: GroupKind, extent: f64) {
    let words = measure.words;
    let (title, size_label) = match kind {
        GroupKind::Columns => (words.columns.clone(), words.width.clone()),
        GroupKind::Rows => (words.rows.clone(), words.height.clone()),
    };
    let mut enabled = group.enabled;
    let on = group.enabled;
    GroupBox::new(title, Some(Bind::bound(&mut enabled))).fill(false).show(ui, |ui, _| {
        Field::new(words.number.clone()).enabled(on).show(ui, |ui, _| {
            let number = Some(f64::from(group.number));
            let field = NumberField::new(words.number.clone(), Bind::given(number)).range(1.0..=f64::from(MAX_COUNT)).step(1.0).commit_decimals(0);
            let field = field.show(ui);
            measure.note(&field);
            measure.note_edit(&field.edit.events.clone().filter_map_or_cancel(|number| number));
            if let Some(value) = field.edit.events.landed_number() {
                group.number = (value.round() as u32).clamp(1, MAX_COUNT);
            }
        });
        let shown = group.size.and_then(|size| measure.in_ruler(size, extent));
        Field::new(size_label.clone()).enabled(on).tooltip(words.automatic_size.clone()).show(ui, |ui, cx| {
            let field = measure.input(ui, size_label.clone(), shown, extent);
            measure.note_edit(&field.edit.events);
            let edited = cx.memory::<EditedPart<Option<GuideLength>>>();
            // An empty field is a value of its own here: the automatic size.
            let events = field.edit.events.clone().map(Some);
            edited.land_whole(&events, false, &mut group.size, |size, typed: Option<f64>| {
                *size = typed.map(|number| match *size {
                    Some(now) => measure.typed(now, number, extent),
                    None => GuideLength::new(number, measure.units.ruler),
                });
            });
        });
        let mut gutter = group.gutter;
        measure.length(ui, words.gutter.clone(), &mut gutter, extent);
        group.gutter = gutter;
    });
    group.enabled = enabled;
}

fn margin_box(ui: &mut Ui, measure: &Measure<'_>, options: &mut GuideLayoutOptions, across: f64, down: f64) {
    let words = measure.words;
    let sides = [words.top.clone(), words.left.clone(), words.bottom.clone(), words.right.clone()];
    let mut enabled = options.margin_enabled;
    GroupBox::new(words.margin.clone(), Some(Bind::bound(&mut enabled))).fill(false).show(ui, |ui, _| {
        for (index, label) in sides.iter().enumerate() {
            let extent = if index % 2 == 0 { down } else { across };
            let mut length = options.margin[index];
            measure.length(ui, label.clone(), &mut length, extent);
            options.margin[index] = length;
        }
    });
    options.margin_enabled = enabled;
}

/// Builds the dialog over the host-owned values of a [`HostedGuideLayoutDialog`] for one pass.
type Build = dyn for<'b> Fn(Bind<'b, GuideLayoutValues>) -> GuideLayoutDialog<'b> + Send;

/// A hosted New Guide Layout: the `DialogHost` owns the values, and `build` makes the dialog over them each pass.
///
/// ```ignore
/// host.open(HostedGuideLayoutDialog::new(GuideLayoutValues::default(), move |values| {
///     GuideLayoutDialog::new(units, document, values).existing(guides.clone())
/// }));
/// ```
pub struct HostedGuideLayoutDialog {
    id: DialogId,
    values: GuideLayoutValues,
    build: Box<Build>,
    preview: Option<Vec<Guide>>,
    requests: HostRequests,
    /// Whether the dialog is open: bound to the dialog's `opened` prop, so the host's dialog closes with it.
    open: bool,
    /// The Preview check box, bound to the dialog's `preview` prop so automation reads and sets it. Starts on, as
    /// the unbound dialog does at every open.
    preview_on: bool,
}

impl HostedGuideLayoutDialog {
    /// A dialog opening with `values`; `build` makes it over the values.
    pub fn new(values: GuideLayoutValues, build: impl for<'b> Fn(Bind<'b, GuideLayoutValues>) -> GuideLayoutDialog<'b> + Send + 'static) -> Self {
        HostedGuideLayoutDialog {
            id: dialog_id("guides.layout"),
            values,
            build: Box::new(build),
            preview: None,
            requests: HostRequests::new(),
            open: true,
            preview_on: true,
        }
    }

    /// The values the dialog shows.
    pub fn values(&self) -> &GuideLayoutValues {
        &self.values
    }

    /// The guides to draw on the canvas while the dialog is open, as of the last pass.
    pub fn preview(&self) -> Option<&[Guide]> {
        self.preview.as_deref()
    }

    /// What the dialog asked of the host and the host's answers: take the colour request, answer it.
    pub fn requests(&mut self) -> &mut HostRequests {
        &mut self.requests
    }
}

impl StackDialog for HostedGuideLayoutDialog {
    type Result = GuideLayoutResult;

    /// Answers what OK answers: the guide list of `layout_guides`; `None` while the layout is invalid.
    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Self::Result> {
        let GuideLayoutDialog { units, document, artboards, existing, first_key, .. } = (self.build)(Bind::bound(&mut self.values));
        let values = self.values;
        let guides = layout_guides(&values, &units, &document, &artboards, &existing, first_key).ok()?;
        Some(GuideLayoutResult { options: values.options, guides, color: values.color.rgba() })
    }

    /// `preset`, `target`, `columns` and `rows` (`{enabled, number, size, gutter}`), `marginEnabled`, `margin` (top,
    /// left, bottom, right), `centerColumns`, `clearExisting`, `color` and `preview`. A length is `{value, unit}`.
    fn json_fields(&self) -> Option<Value> {
        let options = &self.values.options;
        Some(json!({
            "preset": name_of(&PRESET_NAMES, options.preset),
            "target": name_of(&TARGET_NAMES, options.target),
            "columns": group_json(&options.columns),
            "rows": group_json(&options.rows),
            "marginEnabled": options.margin_enabled,
            "margin": options.margin.map(length_json),
            "centerColumns": options.center_columns,
            "clearExisting": options.clear_existing,
            "color": color_json(self.values.color),
            "preview": self.preview_on,
        }))
    }

    /// Sets a field as its row does: `preset` applies the preset, an edit of a layout field turns the preset to
    /// Custom, and `target` takes Selected Artboards only while the dialog lists it.
    fn set_json_field(&mut self, _ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let has_artboards = !(self.build)(Bind::bound(&mut self.values)).artboards.is_empty();
        let rejects = || FieldRefusal::Rejects(&value).message(field);
        let before = self.values.options;
        let options = &mut self.values.options;
        let flag = || value.as_bool().ok_or_else(rejects);
        match field {
            "preset" => pick_preset(options, named(&PRESET_NAMES, &value).ok_or_else(rejects)?),
            "target" => match named(&TARGET_NAMES, &value) {
                Some(GuideTarget::SelectedArtboards) if !has_artboards => return Err(rejects()),
                Some(target) => options.target = target,
                None => return Err(rejects()),
            },
            "columns" => options.columns = read_group(&value).ok_or_else(rejects)?,
            "rows" => options.rows = read_group(&value).ok_or_else(rejects)?,
            "marginEnabled" => options.margin_enabled = flag()?,
            "margin" => {
                let sides = value.as_array().filter(|sides| sides.len() == 4).ok_or_else(rejects)?;
                let mut margin = options.margin;
                for (side, length) in margin.iter_mut().zip(sides) {
                    *side = read_length(length).ok_or_else(rejects)?;
                }
                options.margin = margin;
            }
            "centerColumns" => options.center_columns = flag()?,
            "clearExisting" => options.clear_existing = flag()?,
            "color" => self.values.color = read_color(&value).ok_or_else(rejects)?,
            "preview" => self.preview_on = flag()?,
            _ => return Err(FieldRefusal::Unknown.message(field)),
        }
        if field != "preset" {
            turn_custom(&mut self.values.options, &before);
        }
        Ok(())
    }

    /// Sets the fields in turn, each over the values the ones before it left. A refusal puts back the values and the
    /// Preview box as they were before the first: setting a listed layout field back turns the preset to Custom.
    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, Value)]) -> Result<(), String> {
        let before = (self.values, self.preview_on);
        for (field, value) in fields {
            if let Err(refusal) = self.set_json_field(ctx, field, value.clone()) {
                (self.values, self.preview_on) = before;
                return Err(refusal);
            }
        }
        Ok(())
    }

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<GuideLayoutResult>> {
        let measuring = crate::runtime::measure::active(ui.ctx());
        let answers = if measuring { Vec::new() } else { self.requests.take_answers() };
        let shown = (self.build)(Bind::bound(&mut self.values))
            .answers(answers)
            .opened(Bind::bound(&mut self.open))
            .preview(Bind::bound(&mut self.preview_on))
            .show(ui);
        self.preview = shown.preview;
        self.requests.extend(shown.requests);
        match (shown.result, shown.closed) {
            (Some(result), _) => Some(DialogResult::Ok(result)),
            (None, Some(_)) => {
                self.requests.cancel();
                Some(DialogResult::Cancel)
            }
            (None, None) => None,
        }
    }

    fn key(&self) -> Option<&str> {
        Some("guides.layout")
    }

    fn cancelled(&mut self, _: &egui::Context) {
        self.requests.cancel();
    }
}

/// The most a guide's position can be from the origin, in pixels.
pub(super) const GUIDE_LIMIT: f64 = MAX_GUIDE_PX;
