//! [`CropBar`]: the Crop tool's options as children of the app's options [`Bar`](craft_ui::bars::Bar).

use super::bar_words::CropBarWords;
use super::menus::{CropOptionsMenu, CropOverlayMenu};
use super::options::{
    CropFill, CropRatio, CropSettings, CropSizeFields, CropUserPreset, RATIO_DECIMALS, RATIO_MAX, RATIO_MIN, RATIO_STEP, valid_sides,
};
use super::preset_list::CropPresetList;
use super::session::CropDocument;
use super::size_cells::{self, SizeLimits};
use craft_behavior::quantity::is_unit_spelling;
use craft_behavior::{EditEvent, EditEvents, IconId, NumberCodec, newer_or_start};
use craft_ui::buttons::{Button, IconButton, ToggleButton};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{
    Bind, BodyCx, Entry, Gap, LabelKind, NoValue, Outcome, Props as _, Remember as _, Show as _, ShowContainer as _, SideLabel, clicked,
};
use craft_ui::display::Divider;
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Env, Label, UnitKind, Units};
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::text::NumberField;
use egui::{Response, Ui};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The ratio, a ratio field, a preset or W × H × Resolution changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CropRatioChange {
    /// True while a ratio field is scrubbed, so the frame refits from the frame the edit began with. A typed edit
    /// reports once, when the typing run ends, so typing never refits live.
    pub editing: bool,
    /// The swap button between the two fields was pressed: the app calls `CropTool::swap_frame` in place of
    /// `CropTool::refit`.
    pub swapped: bool,
    /// Escape cancelled a scrub of a ratio field that began over the Selection entry, or closed the preset list that
    /// opened on it: the stored ratio, ratio fields and size are back in the settings. The app calls
    /// `CropTool::cancel_refit` instead of `CropTool::refit`, so the list shows Selection again and the frame is the
    /// selection's, not fitted to the restored ratio.
    pub cancelled: bool,
}

/// What the bar reported this pass. Edits of the options go straight into the settings the bar was given
/// ([`settings_changed`](Self::settings_changed) says they changed); these are the rest. ✓ and ⊘ are the app's
/// [`Bar::commit_cancel`](craft_ui::bars::Bar::commit_cancel).
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the app refits the frame, ends the session or opens a dialog for each field that is set"]
pub struct CropBarOutput {
    /// The strip's response.
    pub response: Response,
    /// The ratio changed: the app calls `CropTool::refit` with [`CropRatioChange::editing`], `CropTool::swap_frame` when
    /// it was [`swapped`](CropRatioChange::swapped), or `CropTool::cancel_refit` when it was
    /// [`cancelled`](CropRatioChange::cancelled).
    pub ratio: Option<CropRatioChange>,
    /// The Straighten button was pressed: the app calls `CropTool::toggle_straighten`.
    pub straighten: bool,
    /// New Crop Preset…: the app opens its dialog with [`CropSettings::preset_name`].
    pub new_preset: bool,
    /// Delete Crop Preset…: the app opens its dialog.
    pub delete_preset: bool,
    /// The gear menu's Custom… or the shield swatch: the app opens its colour picker with this request and sets
    /// `CropShield::custom_color` from the answer.
    pub pick_color: Option<ColorRequest>,
    /// Any option of the settings changed this pass: the app persists them.
    pub settings_changed: bool,
    /// The help button was pressed this pass: the host opens a `HostedAlert` (the `fill_help_*` words of
    /// [`CropBarWords`]).
    pub help: bool,
    /// A value typed into a ratio field or Resolution outside its range, or into W or H over it: the field keeps the
    /// nearest limit and the host raises the range alert.
    pub out_of_range: Option<craft_ui::text::RangeAlert>,
    /// A ratio field or W or H took text with the other decimal mark ("1,5" where the decimal mark is the dot): the
    /// field keeps the number in front of the mark and the host raises the invalid-entry alert (`Alert::restored`). So
    /// does a length under W's or H's range, which brings back the length from before the edit.
    pub invalid_entry: Option<craft_ui::text::RangeAlert>,
    /// Reset was pressed this pass.
    pub reset: bool,
    /// Selection was picked in the preset list: the app calls `CropTool::take_selection_frame`.
    pub selection: bool,
}

impl Outcome for CropBarOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The Crop tool's options, shown as children of the app's `Bar::new(label, BarKind::Options)`; ✓ and ⊘ are the bar's
/// `commit_cancel`.
///
/// - Order (Photoshop's): the preset list ([`CropPresetList`]: Selection when offered, Ratio, W x H x Resolution, the
///   ratio presets, the size presets, the user's presets, Front Image, a rule, New Crop Preset…, Delete Crop
///   Preset…); the W and H ratio fields (1 to 300,000 with 3 decimals) with the swap button between them, or in
///   W × H × Resolution mode the W, H and Resolution fields with the px/in or px/cm select; Clear; the labelled
///   Straighten toggle (pressed while armed); the frame's angle is edited on the canvas; the overlay menu ([`CropOverlayMenu`]); the gear popover
///   ([`CropOptionsMenu`]); the Delete Cropped Pixels check box; Fill and its select; the help button when a help
///   label is given; Reset.
/// - W and H keep their lengths with the unit they were entered in ([`CropLength`](super::CropLength)); a cleared
///   field is unset.
/// - A scrub or a step of a ratio field refits live; Escape puts the ratio back, also over the Selection entry, where
///   the stored ratio, fields and size come back, not the emptied ones the fields show.
/// - Delete Crop Preset… is disabled when no user preset is given; New Crop Preset… when [`CropSettings::preset_name`]
///   is `None`; Original Ratio and Front Image without a document.
/// - Fill's first entry reads Transparent while Delete Cropped Pixels is off and Background while it is on, except
///   with [`no_background`](Self::no_background), where it reads Transparent either way.
/// - Straighten is greyed while the document is [upright](CropDocument::upright).
/// - With [`delete_forced`](Self::delete_forced) the Delete Cropped Pixels check box is greyed and checked, and
///   [`CropSettings::delete_pixels`] is left as it is (the document's mode decides, not the user's option).
/// - With [`content_aware`](Self::content_aware) off the Fill select's Content-Aware Fill entry is greyed (the host
///   decides by the active layer); [`CropSettings::fill`] is left as it is.
/// - **Keyboard and AccessKit:** the list is a select named "Crop ratio" with the chosen entry as its value; the
///   fields are named Width, Height and Resolution; the Straighten toggle has its pressed state; the menus
///   open with Enter or Space.
#[must_use = "show the bar's children with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct CropBar<'a> {
    settings: &'a mut CropSettings,
    document: &'a CropDocument,
    /// The user's saved crop presets, oldest first.
    #[prop]
    user_presets: &'a [CropUserPreset],
    /// The Straighten toggle's pressed state (`CropTool::straighten_armed`).
    #[prop]
    straighten: bool,
    /// The help button after Fill; `Some` shows it, named by the label.
    #[prop(into)]
    help: Option<Label>,
    /// Whether Reset is enabled (`CropTool::modified`).
    #[prop]
    can_reset: bool,
    /// Offers Selection as the preset list's first entry.
    #[prop]
    selection_entry: bool,
    /// Shows Selection as the chosen preset (`CropTool::shows_selection_entry`). The ratio or size fields are then empty;
    /// the stored ratio or size stays in the settings until one is chosen, typed or cleared (the swap button between
    /// the empty fields changes nothing).
    #[prop]
    selection_chosen: bool,
    /// The document always deletes cropped pixels: Delete Cropped Pixels shows greyed and checked.
    #[prop]
    delete_forced: bool,
    /// The document has no Background layer: Fill's first entry reads Transparent also while Delete Cropped Pixels is
    /// on.
    #[prop]
    no_background: bool,
    /// Content-Aware Fill can be picked in the Fill select (on by default).
    #[prop]
    content_aware: bool,
}

impl<'a> CropBar<'a> {
    /// The bar editing `settings`, over `document` (Original Ratio's numbers and Front Image).
    pub fn new(settings: &'a mut CropSettings, document: &'a CropDocument) -> Self {
        Self {
            settings,
            document,
            user_presets: &[],
            straighten: false,
            help: None,
            can_reset: false,
            selection_entry: false,
            selection_chosen: false,
            delete_forced: false,
            no_background: false,
            content_aware: true,
        }
    }

    /// Shows the bar's children.
    pub fn show(self, ui: &mut Ui) -> CropBarOutput {
        let Self {
            settings,
            document,
            user_presets,
            straighten,
            help,
            can_reset,
            selection_entry,
            selection_chosen,
            delete_forced,
            content_aware,
            no_background,
        } = self;
        let env = Env::of(ui);
        let words = env.words::<CropBarWords>();
        let units = env.units();
        let has_document = document.size.width > 0.0 && document.size.height > 0.0;
        let before = settings.clone();
        if selection_chosen {
            settings.clear();
        }
        // The fields as the bar shows them while Selection is chosen: what a pass that only moved the empty fields leaves.
        let emptied = settings.clone();
        let mut picked = false;
        let mut clear_pressed = false;
        let mut report = Report::default();
        let (mut help_pressed, mut reset_pressed) = (false, false);
        let mut out_of_range = None;
        let mut invalid_entry = None;
        // The options are the bar's members, spaced as the bar spaces them.
        let shown = Row::new().gap(Gap::Item).show(ui, |ui, cx| {
            // The list keeps the stored ratio or size for Escape, so it takes the settings with them. The fields after it
            // are empty again, unless a choice in the list set them. A later run of the body keeps what an earlier one set.
            let is_emptied = selection_chosen && same_choice(settings, &emptied);
            if is_emptied {
                put_choice(&before, settings);
            }
            let list = CropPresetList::new(settings, document)
                .user_presets(user_presets)
                .selection_entry(selection_entry)
                .selection_chosen(selection_chosen)
                .show(ui);
            if is_emptied && list.ratio.is_none() {
                settings.clear();
            }
            report.ratio = list.ratio;
            picked |= list.ratio.is_some();
            report.new_preset = list.new_preset;
            report.delete_preset = list.delete_preset;
            report.selection = list.selection;
            if settings.ratio == CropRatio::Size {
                let cells = size_cells::show(ui, cx, &mut settings.size, SizeLimits::CROP, document, &units, &words);
                if cells.changed {
                    report.ratio = Some(CropRatioChange { editing: false, swapped: cells.swapped, cancelled: false });
                }
                // The body can run more than once in a pass: a later run does not drop an alert an earlier one raised.
                if cells.out_of_range.is_some() {
                    out_of_range = cells.out_of_range;
                }
                if cells.invalid_entry.is_some() {
                    invalid_entry = cells.invalid_entry;
                }
            } else {
                ratio_fields(ui, cx, settings, &before, selection_chosen, &words, document, has_document, &units, &mut report);
                // As above: a later run of the body does not drop an alert an earlier one raised.
                if report.out_of_range.is_some() {
                    out_of_range = report.out_of_range.take();
                }
                if report.invalid_entry.is_some() {
                    invalid_entry = report.invalid_entry.take();
                }
            }
            Divider::vertical().show(ui);
            if clicked(&Button::new(words.clear.clone()).show(ui)) {
                settings.clear();
                clear_pressed = true;
                report.ratio = Some(CropRatioChange { editing: false, swapped: false, cancelled: false });
            }
            let toggle = ToggleButton::new(words.straighten_name.clone(), Bind::given(straighten))
                .enabled(!document.upright)
                .icon(IconId::new("ruler"))
                .tooltip(words.straighten.clone())
                .show(ui);
            report.straighten |= toggle.value().is_some();
            CropOverlayMenu::new(settings).show(ui);
            report.pick_color = CropOptionsMenu::new(settings).show(ui).pick_color;
            let mut forced = true;
            let delete = if delete_forced { Bind::bound(&mut forced) } else { Bind::bound(&mut settings.delete_pixels) };
            Checkbox::new(delete).enabled(!delete_forced).label(words.delete_pixels.clone()).show(ui);
            let deletes = settings.delete_pixels || delete_forced;
            let background = if deletes && !no_background { words.fill_background.clone() } else { words.fill_transparent.clone() };
            let selected_fill = if settings.fill == CropFill::Background { &background } else { &words.fill_content_aware };
            let fill_description = selected_fill.as_str().to_owned();
            let fills = [
                Entry::new(CropFill::Background, background),
                Entry::new(CropFill::ContentAware, words.fill_content_aware.clone()).enabled(content_aware),
            ];
            Field::new(words.fill_name.clone()).id_salt("fill").show(ui, |ui, _| {
                let pick = Select::new(words.fill_name.clone(), Bind::given(settings.fill), &fills).description(fill_description.clone()).show(ui);
                if let Some(fill) = pick.landed().copied() {
                    settings.fill = fill;
                }
            });
            if let Some(label) = help.clone() {
                help_pressed = clicked(&IconButton::new(IconId::new("info")).label(label).show(ui));
            }
            reset_pressed = clicked(&IconButton::new(IconId::new("undo_2")).label(words.reset_tip.clone()).enabled(can_reset).show(ui));
        });
        // The stored ratio, ratio fields and size stay until one is picked, typed or cleared. A swap of the two empty
        // fields changes none of them, though it reports a change.
        if selection_chosen && !picked && !clear_pressed && !report.selection && same_choice(settings, &emptied) {
            put_choice(&before, settings);
            report.ratio = None;
        }
        let changed = *settings != before;
        CropBarOutput {
            response: shown.output,
            ratio: report.ratio,
            straighten: report.straighten,
            new_preset: report.new_preset,
            delete_preset: report.delete_preset,
            pick_color: report.pick_color,
            settings_changed: changed,
            help: help_pressed,
            out_of_range,
            invalid_entry,
            reset: reset_pressed,
            selection: report.selection,
        }
    }
}

/// Whether `a` and `b` have the same ratio, ratio fields and size.
fn same_choice(a: &CropSettings, b: &CropSettings) -> bool {
    a.ratio == b.ratio && a.ratio_fields == b.ratio_fields && a.size == b.size
}

/// Writes the ratio, the ratio fields and the size of `from` to `to`.
fn put_choice(from: &CropSettings, to: &mut CropSettings) {
    to.ratio = from.ratio;
    to.ratio_fields = from.ratio_fields;
    to.size = from.size.clone();
}

/// What the cells reported this pass.
#[derive(Default)]
struct Report {
    ratio: Option<CropRatioChange>,
    straighten: bool,
    new_preset: bool,
    delete_preset: bool,
    pick_color: Option<ColorRequest>,
    selection: bool,
    out_of_range: Option<craft_ui::text::RangeAlert>,
    invalid_entry: Option<craft_ui::text::RangeAlert>,
}

/// The running edit of a ratio field, for Escape.
#[derive(Clone, Default)]
struct RatioStart(Option<RatioEdit>);

/// The ratio, its fields and the size.
type RatioParts = (CropRatio, [f64; 2], CropSizeFields);

#[derive(Clone)]
struct RatioEdit {
    /// What Escape puts back.
    start: RatioParts,
    /// What the last pass left.
    left: RatioParts,
    /// Whether the edit began over the Selection entry (the settings the bar was given then were the stored ones, which
    /// the bar had emptied). False once the app set some of the parts.
    from_selection: bool,
}

/// The ratio, the ratio fields and the size of `settings`.
fn ratio_parts(settings: &CropSettings) -> RatioParts {
    (settings.ratio, settings.ratio_fields, settings.size.clone())
}

/// The two sides of a ratio that the fields set; `None` for a ratio with a name and for a size.
fn typed_sides((ratio, fields): (CropRatio, [f64; 2])) -> Option<[f64; 2]> {
    match ratio {
        CropRatio::Sides { width, height } => Some([width, height]),
        CropRatio::Free => Some(fields),
        _ => None,
    }
}

/// The ratio and its fields that Escape puts back: the ones of `start`, with what the app changed in `now` since the edit
/// left them as `left`. Each side of a typed ratio comes back on its own, with every digit. A ratio with a name and a size
/// come back as a whole.
pub(super) fn merged_ratio(start: (CropRatio, [f64; 2]), left: (CropRatio, [f64; 2]), now: (CropRatio, [f64; 2])) -> (CropRatio, [f64; 2]) {
    let whole = newer_or_start(&start, &left, &now);
    let (Some(old), Some(edited), Some(new)) = (typed_sides(start), typed_sides(left), typed_sides(now)) else { return whole };
    let sides @ [width, height] = [0, 1].map(|side| newer_or_start(&old[side], &edited[side], &new[side]));
    if sides == old {
        start
    } else if sides == new {
        now
    } else if valid_sides(width, height) {
        (CropRatio::Sides { width, height }, sides)
    } else {
        (CropRatio::Free, sides)
    }
}

impl RatioEdit {
    /// Takes in a side of the ratio, a ratio or a size that the app set since the last pass, so Escape keeps it.
    fn take_in(&mut self, settings: &CropSettings) {
        let now = ratio_parts(settings);
        if now == self.left {
            return;
        }
        let (start, left) = (&self.start, &self.left);
        let (ratio, fields) = merged_ratio((start.0, start.1), (left.0, left.1), (now.0, now.1));
        self.start = (ratio, fields, CropSizeFields::merged(&start.2, &left.2, &now.2));
        self.left = now;
        self.from_selection = false;
    }
}

/// The two ratio fields with the swap button between them.
#[expect(clippy::too_many_arguments, reason = "the bar's inputs")]
fn ratio_fields(
    ui: &mut Ui,
    cx: &mut BodyCx<'_>,
    settings: &mut CropSettings,
    stored: &CropSettings,
    selection_chosen: bool,
    words: &CropBarWords,
    document: &CropDocument,
    has_document: bool,
    units: &Units,
    report: &mut Report,
) {
    if let Some(edit) = &mut cx.memory::<RatioStart>().0 {
        edit.take_in(settings);
    }
    let shown = settings.shown_ratio_fields(document);
    let mut changed = false;
    let mut editing = false;
    let mut cancelled = false;
    let (mut alert, mut invalid) = (None, None);
    let start = (stored, selection_chosen);
    ratio_field(ui, cx, 0, &words.width, shown, settings, start, units, (&mut changed, &mut editing, &mut cancelled), (&mut alert, &mut invalid));
    let original = settings.ratio == CropRatio::Original;
    let swap = IconButton::new(IconId::new("swap_horizontal")).label(words.swap.clone()).enabled(has_document || !original).show(ui);
    ratio_field(ui, cx, 1, &words.height, shown, settings, start, units, (&mut changed, &mut editing, &mut cancelled), (&mut alert, &mut invalid));
    // A swap during an edit is a change by another control, which Escape keeps.
    if let Some(edit) = &mut cx.memory::<RatioStart>().0 {
        edit.left = ratio_parts(settings);
    }
    let swapped = clicked(&swap);
    if swapped {
        if original {
            settings.swap(document);
        } else {
            settings.swap_fields();
        }
        changed = true;
    }
    if changed {
        report.ratio = Some(CropRatioChange { editing, swapped, cancelled });
    }
    if alert.is_some() {
        report.out_of_range = alert;
    }
    if invalid.is_some() {
        report.invalid_entry = invalid;
    }
}

/// One ratio field: `shown` is both fields' numbers as drawn; an empty field is 0. A typed number outside
/// [`RATIO_MIN`]..=[`RATIO_MAX`] keeps the nearest end and is reported in the first of `alerts`; text with the other
/// decimal mark keeps the number in front of it and is reported in the second.
#[expect(clippy::too_many_arguments, reason = "the bar's inputs")]
fn ratio_field(
    ui: &mut Ui,
    cx: &mut BodyCx<'_>,
    side: usize,
    caption: &Label,
    shown: [f64; 2],
    settings: &mut CropSettings,
    start: (&CropSettings, bool),
    units: &Units,
    edit: (&mut bool, &mut bool, &mut bool),
    alerts: (&mut Option<craft_ui::text::RangeAlert>, &mut Option<craft_ui::text::RangeAlert>),
) {
    let (out_of_range, invalid_entry) = alerts;
    let (changed, editing, cancelled) = edit;
    let (stored, selection_chosen) = start;
    let current = shown.get(side).copied().unwrap_or(0.0);
    let salt = if side == 0 { "ratio-width" } else { "ratio-height" };
    let mut events = EditEvents::new();
    Field::new(caption.clone()).side(SideLabel::new().kind(LabelKind::Hidden)).id_salt(salt).show(ui, |ui, _| {
        // A ratio has no unit: one typed as a length ("400 px", "10 cm") keeps its number, which is not converted.
        let lengths = units.clone();
        let codec = NumberCodec::new(units.reader(None), RATIO_DECIMALS).or_parse_from(move |text, start| {
            lengths.document_reader(UnitKind::Pixels, 1.0, 72.0, 72.0).read(text, start).ok()?;
            // The unit is what may spell one for the reader ("cm", "″"); a percent sign is no length, so it stays.
            let number = text.trim_end_matches(|c: char| c != '%' && is_unit_spelling(c.encode_utf8(&mut [0; 4])));
            lengths.reader(None).read(number, start).ok()
        });
        let field = NumberField::new(caption.clone(), Bind::given((current > 0.0).then_some(current)))
            .codec(codec)
            .range(RATIO_MIN..=RATIO_MAX)
            .step(RATIO_STEP)
            .automatic(true)
            .strict_decimal()
            .show(ui);
        events = field.edit.events.clone();
        if field.out_of_range.is_some() {
            *out_of_range = field.out_of_range;
        }
        if field.invalid_entry.is_some() {
            *invalid_entry = field.invalid_entry;
        }
    });
    // Returns whether the value changed the settings.
    let apply = |settings: &mut CropSettings, value: Option<f64>| {
        let new = value.unwrap_or(0.0);
        if (new - current).abs() < 0.5 * 10f64.powi(-(RATIO_DECIMALS as i32)) {
            return false;
        }
        // The other side keeps what the bar shows, so an Original ratio becomes its sides.
        if let Some(other) = settings.ratio_fields.get_mut(1 - side) {
            *other = shown.get(1 - side).copied().unwrap_or(0.0);
        }
        settings.set_ratio_field(side, new);
        true
    };
    for event in events {
        match event {
            EditEvent::Begin { .. } => {
                // Over the Selection entry the bar has emptied the settings: Escape brings back the stored ones.
                let origin = if selection_chosen { stored } else { &*settings };
                let start = ratio_parts(origin);
                cx.memory::<RatioStart>().0 = Some(RatioEdit { left: start.clone(), start, from_selection: selection_chosen });
                *editing = true;
            }
            EditEvent::Update { value, .. } => {
                *editing = true;
                *changed |= apply(settings, value);
            }
            EditEvent::Commit { after: value, .. } => {
                cx.memory::<RatioStart>().0 = None;
                *changed |= apply(settings, value);
            }
            EditEvent::Set { after: value, .. } => *changed |= apply(settings, value),
            EditEvent::Cancel { before, .. } => {
                // Without a value from before the edit, the app changed the ratio and its settings stay.
                if let Some(edit) = cx.memory::<RatioStart>().0.take().filter(|_| before.is_some()) {
                    (settings.ratio, settings.ratio_fields, settings.size) = edit.start;
                    *changed = true;
                    *cancelled |= edit.from_selection;
                }
            }
            _ => {}
        }
    }
}
