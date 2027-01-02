//! Photo Filter: its presets, value and editor.

use std::sync::Arc;

use craft_behavior::EditEvent;
use craft_theme::Srgba;
use craft_ui::choice::{Checkbox, Radio, RadioGroup, Swatch};
use craft_ui::contract::{
    Bind, EditResponse, Entry, LabelKind, Outcome, Pattern, Props as _, Remember as _, Show as _, ShowContainer as _, SideLabel, Sizing,
};
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Label, UnitKind};
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::text::RangeAlert;
use egui::Ui;

use crate::ui::adjust::sliders::{Run, editor_group, lifted, read, words};
use crate::ui::adjust::{AdjustContext, AdjustField, AdjustWords};

/// An opaque colour from 8-bit sRGB channels.
fn srgb8(r: u8, g: u8, b: u8) -> Srgba {
    Srgba::rgb(f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0)
}

/// The colour request's key.
const COLOR_KEY: &str = "photoFilter.color";

/// Density's default.
const DENSITY_DEFAULT: f64 = 25.0;

/// Density's range in the Image › Adjustments dialog.
const DENSITY_DIALOG: std::ops::RangeInclusive<f64> = 0.0..=100.0;

/// Density's range for a Photo Filter layer in the Properties panel: it starts at 1.
const DENSITY_LAYER: std::ops::RangeInclusive<f64> = 1.0..=100.0;

/// Photo Filter's presets, in Photoshop's menu order, with their colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum PhotoFilterPreset {
    /// Warming Filter (85): (236, 138, 0), the default.
    Warming85,
    /// Warming Filter (LBA): (250, 150, 0).
    WarmingLba,
    /// Warming Filter (81): (235, 177, 19).
    Warming81,
    /// Cooling Filter (80): (0, 109, 255).
    Cooling80,
    /// Cooling Filter (LBB): (0, 93, 255).
    CoolingLbb,
    /// Cooling Filter (82): (0, 181, 255).
    Cooling82,
    /// Red: (234, 26, 26).
    Red,
    /// Orange: (243, 132, 23).
    Orange,
    /// Yellow: (249, 227, 28).
    Yellow,
    /// Green: (25, 201, 25).
    Green,
    /// Cyan: (29, 203, 234).
    Cyan,
    /// Blue: (29, 53, 234).
    Blue,
    /// Violet: (155, 29, 234).
    Violet,
    /// Magenta: (227, 24, 227).
    Magenta,
    /// Sepia: (172, 122, 51).
    Sepia,
    /// Deep Red: (255, 0, 0).
    DeepRed,
    /// Deep Blue: (0, 34, 205).
    DeepBlue,
    /// Deep Emerald: (0, 141, 0).
    DeepEmerald,
    /// Deep Yellow: (255, 213, 0).
    DeepYellow,
    /// Underwater: (0, 194, 177).
    Underwater,
}

impl PhotoFilterPreset {
    /// Every preset, in menu order.
    pub const ALL: [PhotoFilterPreset; 20] = [
        PhotoFilterPreset::Warming85,
        PhotoFilterPreset::WarmingLba,
        PhotoFilterPreset::Warming81,
        PhotoFilterPreset::Cooling80,
        PhotoFilterPreset::CoolingLbb,
        PhotoFilterPreset::Cooling82,
        PhotoFilterPreset::Red,
        PhotoFilterPreset::Orange,
        PhotoFilterPreset::Yellow,
        PhotoFilterPreset::Green,
        PhotoFilterPreset::Cyan,
        PhotoFilterPreset::Blue,
        PhotoFilterPreset::Violet,
        PhotoFilterPreset::Magenta,
        PhotoFilterPreset::Sepia,
        PhotoFilterPreset::DeepRed,
        PhotoFilterPreset::DeepBlue,
        PhotoFilterPreset::DeepEmerald,
        PhotoFilterPreset::DeepYellow,
        PhotoFilterPreset::Underwater,
    ];

    /// The preset's colour, as in each variant's doc (8-bit sRGB).
    pub fn color(self) -> Srgba {
        let (r, g, b) = match self {
            PhotoFilterPreset::Warming85 => (236, 138, 0),
            PhotoFilterPreset::WarmingLba => (250, 150, 0),
            PhotoFilterPreset::Warming81 => (235, 177, 19),
            PhotoFilterPreset::Cooling80 => (0, 109, 255),
            PhotoFilterPreset::CoolingLbb => (0, 93, 255),
            PhotoFilterPreset::Cooling82 => (0, 181, 255),
            PhotoFilterPreset::Red => (234, 26, 26),
            PhotoFilterPreset::Orange => (243, 132, 23),
            PhotoFilterPreset::Yellow => (249, 227, 28),
            PhotoFilterPreset::Green => (25, 201, 25),
            PhotoFilterPreset::Cyan => (29, 203, 234),
            PhotoFilterPreset::Blue => (29, 53, 234),
            PhotoFilterPreset::Violet => (155, 29, 234),
            PhotoFilterPreset::Magenta => (227, 24, 227),
            PhotoFilterPreset::Sepia => (172, 122, 51),
            PhotoFilterPreset::DeepRed => (255, 0, 0),
            PhotoFilterPreset::DeepBlue => (0, 34, 205),
            PhotoFilterPreset::DeepEmerald => (0, 141, 0),
            PhotoFilterPreset::DeepYellow => (255, 213, 0),
            PhotoFilterPreset::Underwater => (0, 194, 177),
        };
        srgb8(r, g, b)
    }

    /// The preset's menu name from `words` (the channel words for Red, Yellow, Green, Cyan, Blue and Magenta).
    pub fn label(self, words: &AdjustWords) -> Label {
        match self {
            PhotoFilterPreset::Warming85 => &words.warming_85,
            PhotoFilterPreset::WarmingLba => &words.warming_lba,
            PhotoFilterPreset::Warming81 => &words.warming_81,
            PhotoFilterPreset::Cooling80 => &words.cooling_80,
            PhotoFilterPreset::CoolingLbb => &words.cooling_lbb,
            PhotoFilterPreset::Cooling82 => &words.cooling_82,
            PhotoFilterPreset::Red => &words.red,
            PhotoFilterPreset::Orange => &words.orange,
            PhotoFilterPreset::Yellow => &words.yellow,
            PhotoFilterPreset::Green => &words.green,
            PhotoFilterPreset::Cyan => &words.cyan,
            PhotoFilterPreset::Blue => &words.blue,
            PhotoFilterPreset::Violet => &words.violet,
            PhotoFilterPreset::Magenta => &words.magenta,
            PhotoFilterPreset::Sepia => &words.sepia,
            PhotoFilterPreset::DeepRed => &words.deep_red,
            PhotoFilterPreset::DeepBlue => &words.deep_blue,
            PhotoFilterPreset::DeepEmerald => &words.deep_emerald,
            PhotoFilterPreset::DeepYellow => &words.deep_yellow,
            PhotoFilterPreset::Underwater => &words.underwater,
        }
        .clone()
    }

    /// The preset whose colour is `color` in 8-bit sRGB, if any (how the editor tells a preset from a custom colour).
    pub fn of(color: Srgba) -> Option<PhotoFilterPreset> {
        PhotoFilterPreset::ALL.into_iter().find(|preset| preset.color().same_rgb8(color))
    }
}

/// A Photo Filter value.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PhotoFilter {
    /// The filter colour (a preset's or the user's).
    pub color: Srgba,
    /// Density 0..=100 %, default 25.
    pub density: f64,
    /// Preserve Luminosity; on by default.
    pub preserve_luminosity: bool,
}

impl PhotoFilter {
    /// A value of the filter `color`, `density` and Preserve Luminosity.
    pub fn new(color: Srgba, density: f64, preserve_luminosity: bool) -> Self {
        Self { color, density, preserve_luminosity }
    }
}

impl Default for PhotoFilter {
    fn default() -> Self {
        Self { color: PhotoFilterPreset::Warming85.color(), density: DENSITY_DEFAULT, preserve_luminosity: true }
    }
}

/// What a Photo Filter editor keeps between passes: Filter or Color, and the value its running gesture began with.
#[derive(Clone, Default)]
struct FilterMemory {
    use_color: Option<bool>,
    began: Option<PhotoFilter>,
}

/// What [`PhotoFilterEditor::show`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct PhotoFilterOutput {
    /// The edit of the value, as every editor reports it.
    pub edit: EditResponse<PhotoFilter>,
    /// The user clicked the Color swatch: open the colour picker with this request (key `"photoFilter.color"`, title
    /// "Filter Color" in the dialog, "Photo Filter Color" in the Properties panel) and write the answer into the value's
    /// `color`.
    pub pick_color: Option<ColorRequest>,
    /// In the Properties panel: a Density typed outside 1..100 or with a fraction, held to the range and rounded, in
    /// the pass it committed. The host shows the range alert. Never in the dialog, or for a slider drag or a step.
    pub out_of_range: Option<RangeAlert>,
}

impl Outcome for PhotoFilterOutput {
    type Value = PhotoFilter;

    fn response(&self) -> &egui::Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

impl std::ops::Deref for PhotoFilterOutput {
    type Target = EditResponse<PhotoFilter>;

    fn deref(&self) -> &Self::Target {
        &self.edit
    }
}

/// Photo Filter: the Filter radio with the preset select, the Color radio with a swatch, Density and Preserve
/// Luminosity.
///
/// - Filter or Color is view state of the editor, Color at first when the value's colour is no preset
///   ([`PhotoFilterPreset::of`]). The other row's control is disabled, except the preset select in a dialog: there
///   it stays enabled while Color is selected, and picking a preset selects Filter. The Properties panel keeps it
///   disabled under Color.
/// - The preset select lists [`PhotoFilterPreset::ALL`], with "Custom" first while the colour is no preset (the colour
///   a running gesture began with, so the open list keeps its entries). A pick is a `Set` of its colour, or the
///   `Commit` of a running preview: the arrow keys in the open list preview the entry they reach as a running edit
///   (`Begin`, `Update`), which Enter, Tab or the end of a wheel run commits and Escape cancels: the colour goes back
///   and Filter or Color stays as it was.
/// - The swatch asks for a colour through [`PhotoFilterOutput::pick_color`].
/// - Density 0..100 % in the dialog, default 25 on a reset; Preserve Luminosity a `Set`.
/// - In the Properties panel ([`AdjustContext::properties`]) Density runs 1..100 % and its field takes whole numbers:
///   a value typed outside the range or with a fraction is held to it, rounded, and reported in
///   [`PhotoFilterOutput::out_of_range`]; typed text keeps its leading number ("3abc" is 3), a leading `+` is the
///   number's sign ("+9" is 9), and Up/Down add 1 and Shift+Up/Down 10 to the value as it is.
/// - In a dialog the checkbox reads "Preserve luminosity", as the reference application's Photo Filter dialog writes
///   it; the Properties panel keeps "Preserve Luminosity".
/// - In the Properties panel the captions read "Filter:", "Color:" and "Density:", the preset select reaches the
///   row's end, Density writes its "%" after the field, and the swatch is named "Photo Filter Color". The dialog keeps
///   "Filter", "Color", "Density", a content-wide select and "Filter Color". A preset pick's edit is labelled "Filter"
///   and a Density edit "Density" in both.
#[must_use = "show the editor with `show`"]
#[derive(Pattern)]
pub struct PhotoFilterEditor<'a> {
    label: Label,
    value: Bind<'a, PhotoFilter>,
    context: AdjustContext,
}

impl<'a> PhotoFilterEditor<'a> {
    /// The editor named `label` of `value`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, PhotoFilter>) -> Self {
        Self { label: label.into(), value, context: AdjustContext::dialog(true) }
    }

    /// Dialog or Properties panel; a dialog by default.
    pub fn context(mut self, context: AdjustContext) -> Self {
        self.context = context;
        self
    }

    /// Shows the editor and returns this pass's edit and any colour-picker request.
    pub fn show(self, ui: &mut Ui) -> PhotoFilterOutput {
        let PhotoFilterEditor { label, mut value, context } = self;
        let words = words(ui);
        let mut out = None;
        let preserve_label = if context.is_dialog() { &words.photo_filter_preserve_luminosity } else { &words.preserve_luminosity };

        let panel = !context.is_dialog();
        let (filter_word, color_word, density_word, swatch_word) = if panel {
            (&words.photo_filter_filter, &words.photo_filter_color, &words.photo_filter_density, &words.photo_filter_swatch)
        } else {
            (&words.filter, &words.color, &words.density, &words.filter_color)
        };
        // The select fills the rest of its row in the panel, and is as wide as its longest preset in the dialog.
        let select_sizing = if panel { Sizing::FillWidth } else { Sizing::Content };
        let shown = editor_group(ui, label, context, |ui, cx| {
            let stored = read(&mut value, cx).unwrap_or_default();
            // The editor works from the Density its row shows: inside the row's range, and for a layer a whole number.
            // A layer stored with 0 edits as 1, so a preset or Preserve Luminosity does not write the 0 back, and one
            // stored with a fraction steps from the whole number shown. The stored value stays the one an edit names as
            // the value before it and the one a cancelled gesture goes back to.
            let density = density_field(&words, density_word, context);
            let held = density.clamp(stored.density);
            let now = PhotoFilter { density: if context.is_dialog() { held } else { density.round(held) }, ..stored };
            let preset = PhotoFilterPreset::of(now.color);
            let use_color = cx.memory::<FilterMemory>().use_color.unwrap_or(preset.is_none());
            // The entries stay as they are while a gesture runs: the open list keeps its rows by position, so "Custom"
            // goes only once the edit that left the custom colour has ended.
            let began = cx.memory::<FilterMemory>().began;
            let lists_custom = PhotoFilterPreset::of(began.unwrap_or(now).color).is_none();
            let mut preset_edit = None;
            let mut pick_color = None;
            let group = RadioGroup::new(filter_word.clone(), Bind::given(use_color)).show(ui, |ui, _| {
                let mut entries: Vec<Entry<Option<PhotoFilterPreset>>> = Vec::new();
                if lists_custom {
                    entries.push(Entry::new(None, words.custom.clone()));
                }
                entries.extend(PhotoFilterPreset::ALL.into_iter().map(|each| Entry::new(Some(each), each.label(&words))));
                Field::new(filter_word.clone()).side(SideLabel::new().kind(LabelKind::Hidden)).id_salt("filter").show(ui, |ui, _| {
                    Row::new().sizing(select_sizing).show(ui, |ui, _| {
                        Radio::new(false).label(filter_word.clone()).show(ui);
                        preset_edit = Some(
                            Select::new(filter_word.clone(), Bind::given(preset), &entries)
                                .enabled(!use_color || context.is_dialog())
                                .sizing(select_sizing)
                                .id_salt("preset")
                                .show(ui),
                        );
                    });
                });
                Field::new(color_word.clone()).side(SideLabel::new().kind(LabelKind::Hidden)).id_salt("color").show(ui, |ui, _| {
                    Row::new().show(ui, |ui, _| {
                        Radio::new(true).label(color_word.clone()).show(ui);
                        let swatch = Swatch::new(swatch_word.clone(), now.color).picker(COLOR_KEY).enabled(use_color).id_salt("swatch").show(ui);
                        pick_color = swatch.pick_color;
                    });
                });
            });
            let mode = group.output.value().copied();
            let mut run = Run::start(&mut value, context, now, began).stored(stored);
            // A preset picked this pass (from Color, only a dialog's select takes a pick); "Custom" is no preset. A
            // preview the arrow keys make in the open list is no pick.
            let chosen = preset_edit.as_ref().and_then(|picked| picked.events.committed()).copied().flatten();
            run.slider_row(ui, cx, &density, now.density, |now, density| PhotoFilter { density, ..*now });
            let out_of_range = run.take_out_of_range().filter(|_| !context.is_dialog());
            // The select's edit is the same gesture on the value, so a preview that Escape cancels puts the colour back.
            // Closing the list is not the editor's Enter or Escape, and picking the entry already shown is no edit. The
            // edit is named "Filter" in both contexts, whatever the select's caption reads ("Filter:" in the panel), and
            // carries the Density the row shows, not a stored one outside the layer's range that a gesture began with.
            if let Some(mut picked) = preset_edit {
                picked.submitted = false;
                picked.escaped = false;
                // Several keys in one pass of the closed list are one edit, to the last entry.
                let mut sets = picked.events.iter().filter(|event| matches!(event, EditEvent::Set { .. })).count();
                picked.events = std::mem::take(&mut picked.events)
                    .into_iter()
                    .filter(|event| {
                        let EditEvent::Set { after, .. } = event else { return true };
                        sets -= 1;
                        sets == 0 && *after != preset
                    })
                    .map(|mut event| {
                        if let EditEvent::Begin { label, .. } | EditEvent::Set { label, .. } = &mut event {
                            *label = Arc::from(words.filter.as_str());
                        }
                        event
                    })
                    .collect();
                run.push(cx, picked, |base, entry| PhotoFilter {
                    // The preset of the color before the edit gives that color with every digit.
                    color: entry.filter(|entry| Some(*entry) != PhotoFilterPreset::of(base.color)).map_or(base.color, PhotoFilterPreset::color),
                    density: now.density,
                    ..*base
                });
            }
            let preserve = Checkbox::new(Bind::given(now.preserve_luminosity)).label(preserve_label.clone()).show(ui);
            run.push(cx, preserve, |now, on| PhotoFilter { preserve_luminosity: *on, ..*now });
            let memory = cx.memory::<FilterMemory>();
            memory.began = run.began();
            // Picking a preset selects Filter.
            memory.use_color = Some(if chosen.is_some() { false } else { mode.unwrap_or(use_color) });
            out = Some((run.finish(), pick_color, out_of_range));
        });
        let (edit, pick_color, out_of_range) =
            out.map_or((None, None, None), |(edit, pick_color, out_of_range)| (Some(edit), pick_color, out_of_range));
        PhotoFilterOutput { edit: lifted(edit, shown.output), pick_color, out_of_range }
    }
}

/// The Density row: the dialog's 0..100 %, or a layer's 1..100 % whose field reads typed text as the Properties panel
/// does. `caption` is the row's caption, which has a colon in the panel; the panel's edit keeps the shared name and
/// its "%" is written after the field.
fn density_field(words: &AdjustWords, caption: &Label, context: AdjustContext) -> AdjustField {
    let range = if context.is_dialog() { DENSITY_DIALOG } else { DENSITY_LAYER };
    let field = AdjustField::new("density", caption.clone(), range, DENSITY_DEFAULT).unit_kind(UnitKind::Percent);
    if context.is_dialog() {
        field
    } else {
        field
            .unit_beside(words.percent_sign.clone())
            .edit_label(words.density.clone())
            .whole_only()
            .reads_leading_number()
            .reads_plus_as_sign()
            .steps_from_value()
    }
}
