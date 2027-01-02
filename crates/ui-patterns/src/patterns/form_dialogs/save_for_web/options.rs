//! The settings column of Save for Web: Preset, Optimize to File Size…, Format, the format's options, the Color
//! Table, Matte, Convert to sRGB, Metadata and Image Size.

use super::{
    ColorTable, ColorTableEdit, ColorTableEvent, Dither, Editing, LEAST_PERCENT, Live, MATTE_COLOR_KEY, MAX_PERCENT, OptimizeRequest, OptimizeScope,
    OptimizeStart, PALETTE_COLOR_KEY, RESAMPLE_METHODS, SaveForWebOptions, SaveForWebWords, SizingWords, TableMarks, TableOrder, WebAntiAlias,
    WebDocument, WebFormat, WebMatte, WebMetadata, WebPreset, WebPresetEvent, WebPreviewColor, WebSlices, WebView, hex, percent_of, shown_percent,
    web_size_at,
};
use crate::runtime::requests::ColorRequest;

use crate::buttons::{Button, IconButton};
use crate::choice::{CellMarks, Checkbox, Swatch, SwatchTable};
use crate::contract::{Bind, Entry, Gap, Props as _, Remember as _, Show as _, ShowContainer as _, Sizing, Trigger, Validity, clicked};

use crate::display::{Divider, Shade, Text};
use crate::form::{Field, FieldGroup, SliderField, SliderFieldLayout};

use super::model::set_pixels;
use crate::layout_components::{Row, Stack};
use crate::menu::{Menu, MenuItem};
use crate::patterns::form_dialogs::size_model::SizePart;
use crate::patterns::form_dialogs::{LinkedSize, Resample};
use crate::patterns::presets::{
    NameCheck, NamedPresetEvent, NamedPresetRow, Naming, PickerField, PresetError, PresetFns, PresetPicker, PresetRow, PresetSource, PresetWords,
};
use crate::pickers::{Select, UnitSelect};

use crate::runtime::env::{Env, Label, Message, UnitKind, Units};
use crate::runtime::focus::{self, FocusTarget};

use crate::sections::Section;
use crate::style::TypeRole;
use crate::text::{NumberField, TextField};

use craft_behavior::{CancelReason, EditEvent, EditEvents, EditedPart, IconId, NumberCodec, PixelSize, Selection, newer_or_start};
use craft_theme::{Rgba, Srgba};

use egui::Ui;
use std::cell::RefCell;
use std::ops::RangeInclusive;

// Keep file-action words separate so existing exhaustive SaveForWebWords literals remain valid.
craft_ui::words! {
    /// The optional color table file actions.
    struct TableFileWords {
        save_table: "saveForWeb.saveTable" = "Save Color Table…";
        load_table: "saveForWeb.loadTable" = "Load Color Table…";
    }
}

// The preview colour list's words, apart for the same reason.
craft_ui::words! {
    /// The preview colour list below Convert to sRGB.
    struct PreviewColorWords {
        preview_color: "saveForWeb.previewColor" = "Preview Color";
        preview_color_tip: "saveForWeb.previewColorTip" = "Choose how to simulate the image display colors in the preview";
        monitor_color: "saveForWeb.monitorColor" = "Monitor Color";
        legacy_macintosh: "saveForWeb.legacyMacintosh" = "Legacy Macintosh (No Color Management)";
        internet_standard_rgb: "saveForWeb.internetStandardRgb" = "Internet Standard RGB (No Color Management)";
        document_profile: "saveForWeb.documentProfile" = "Use Document Profile";
    }
}

// The same for the Color Table list's later entries and its tooltip.
craft_ui::words! {
    /// The Color Table list's Custom and system palette entries, and its tooltip.
    struct TableListWords {
        custom: "saveForWeb.customTable" = "Custom";
        system_mac: "saveForWeb.systemMac" = "Mac OS";
        system_windows: "saveForWeb.systemWindows" = "Windows";
        /// The tooltip of the Color Table list.
        tip: "saveForWeb.colorTableTip" = "Color reduction algorithm";
    }
}

// The JPEG quality names and Blur, apart from SaveForWebWords for the same reason.
craft_ui::words! {
    /// The JPEG quality list and the Blur row.
    struct JpegWords {
        quality_name: "saveForWeb.qualityName" = "Quality name";
        low: "saveForWeb.qualityLow" = "Low";
        medium: "saveForWeb.qualityMedium" = "Medium";
        high: "saveForWeb.qualityHigh" = "High";
        very_high: "saveForWeb.qualityVeryHigh" = "Very High";
        maximum: "saveForWeb.qualityMaximum" = "Maximum";
        blur: "saveForWeb.blur" = "Blur";
    }
}

// Kept apart from `SaveForWebWords` for the same reason as `TableFileWords`.
craft_ui::words! {
    /// The menu beside Preset and the rows of Save Settings….
    struct PresetMenuWords {
        menu: "saveForWeb.presetMenu" = "Preset Menu";
        save_settings: "saveForWeb.saveSettings" = "Save Settings…";
        delete_settings: "saveForWeb.deleteSettings" = "Delete Settings";
        repopulate: "saveForWeb.repopulateViews" = "Repopulate Views";
        link_slices: "saveForWeb.linkSlices" = "Link Slices";
        unlink_slices: "saveForWeb.unlinkSlices" = "Unlink Slices";
        unlink_all_slices: "saveForWeb.unlinkAllSlices" = "Unlink All Slices";
        edit_output: "saveForWeb.editOutputSettings" = "Edit Output Settings…";
        settings_name: "saveForWeb.settingsName" = "Settings name";
        save: "saveForWeb.saveSettingsSave" = "Save";
        cancel: "saveForWeb.saveSettingsCancel" = "Cancel";
    }
}

/// The name Save Settings… asks for.
#[derive(Clone, Debug, Default)]
pub(super) struct SettingsDraft {
    text: String,
    /// The rows have just opened and the name field asks for the focus.
    focus: bool,
}

// The table menu's further entries, kept apart from SaveForWebWords for the same reason.
craft_ui::words! {
    /// The Color Table's selection, lock, transparency, web shift and New Color entries.
    struct TableMenuWords {
        new_color: "saveForWeb.newColor" = "New Color";
        select_all: "saveForWeb.selectAllColors" = "Select All Colors";
        select_web_safe: "saveForWeb.selectWebSafe" = "Select All Web-Safe Colors";
        select_non_web_safe: "saveForWeb.selectNonWebSafe" = "Select All Non-Web-Safe Colors";
        deselect_all: "saveForWeb.deselectAllColors" = "Deselect All Colors";
        lock_toggle: "saveForWeb.lockToggle" = "Lock or Unlock Selected Colors";
        /// The lock button's label while every selected colour is locked.
        unlock: "saveForWeb.unlock" = "Unlock Colors";
        unlock_all: "saveForWeb.unlockAll" = "Unlock All Colors";
        map_toggle: "saveForWeb.mapToggle" = "Map or Unmap Selected Colors as Transparent";
        /// The transparency button's label while every selected colour is transparent.
        unmap: "saveForWeb.unmap" = "Unmap Colors from Transparent";
        unmap_all: "saveForWeb.unmapAll" = "Unmap All Transparent Colors";
        shift_toggle: "saveForWeb.shiftToggle" = "Shift or Unshift Selected Colors to Web Palette";
    }
}

/// The colours a selection entry of the table menu selects.
#[derive(Clone, Copy)]
enum TablePick {
    All,
    WebSafe,
    NonWebSafe,
    Nothing,
}

/// The selection of the cells of `palette` that `pick` selects; the last of them leads.
fn picked(palette: &[[u8; 3]], pick: TablePick) -> Selection<usize> {
    let web_safe = |color: &[u8; 3]| color.iter().all(|channel| channel % WEB_STEP == 0);
    let cells: Vec<usize> = palette
        .iter()
        .enumerate()
        .filter(|&(_, color)| match pick {
            TablePick::All => true,
            TablePick::WebSafe => web_safe(color),
            TablePick::NonWebSafe => !web_safe(color),
            TablePick::Nothing => false,
        })
        .map(|(at, _)| at)
        .collect();
    let last = cells.last().copied();
    Selection::new(cells, last, last)
}

craft_ui::words! {
    /// The entries of the Matte list and why some are disabled.
    struct MatteWords {
        none: "saveForWeb.matteNone" = "None";
        eyedropper: "saveForWeb.matteEyedropper" = "Eyedropper Color";
        foreground: "saveForWeb.matteForeground" = "Foreground Color";
        background: "saveForWeb.matteBackground" = "Background Color";
        white: "saveForWeb.matteWhite" = "White";
        black: "saveForWeb.matteBlack" = "Black";
        other: "saveForWeb.matteOther" = "Other…";
        no_eyedropper: "saveForWeb.matteNoEyedropper" = "The dialog has no eyedropper yet.";
        no_host_color: "saveForWeb.matteNoHostColor" = "The app did not give this color.";
    }
}

craft_ui::words! {
    /// The optional button that opens the host's output settings.
    struct OutputSettingsWords {
        open: "saveForWeb.outputSettings" = "Output Settings…";
    }
}

/// The range of a percent slider.
const PERCENT: RangeInclusive<f64> = 0.0..=100.0;
/// The range of Quality.
const QUALITY: RangeInclusive<f64> = 0.0..=100.0;
/// The range of Blur.
const BLUR: RangeInclusive<f64> = 0.0..=2.0;

/// `blur` as the Blur field can show it: held to the range, in hundredths. Typing rounds in the field; an assistive
/// tool's value and automation's come as given.
pub(super) fn held_blur(blur: f64) -> f64 {
    (blur.clamp(*BLUR.start(), *BLUR.end()) * 100.0).round() / 100.0
}
/// The quality each JPEG quality name sets, in list order: Low, Medium, High, Very High, Maximum.
const QUALITY_NAMES: [u8; 5] = [10, 30, 60, 80, 100];
/// The range of Colors.
const COLORS: RangeInclusive<f64> = 2.0..=256.0;
/// The range of the Desired File Size, in K.
const DESIRED_K: RangeInclusive<f64> = 1.0..=100_000.0;
/// Opaque alpha of the matte colour.
const OPAQUE: u8 = 255;
/// The spacing of the web-safe palette's channel values.
const WEB_STEP: u8 = 51;

/// A row: `label` beside the control `body` shows.
fn row(ui: &mut Ui, label: &Label, key: &'static str, mut body: impl FnMut(&mut Ui)) {
    Field::new(label.clone()).id_salt(key).show(ui, |ui, _| body(ui));
}

/// A whole-number field named `name`.
fn whole(units: &Units, name: Label, value: Option<f64>, range: RangeInclusive<f64>) -> NumberField<'static> {
    NumberField::new(name, Bind::given(value)).codec(NumberCodec::new(units.reader(None), 0)).step(1.0).range(range)
}

/// A slider row named `label` over `range`, in percent when `percent`; the whole number it reports.
fn slider(ui: &mut Ui, label: &Label, key: &'static str, value: u8, range: RangeInclusive<f64>, percent: bool) -> Option<u8> {
    slider_when(ui, label, key, value, range, percent, true)
}

/// [`slider`], greyed and taking no input unless `enabled`.
fn slider_when(ui: &mut Ui, label: &Label, key: &'static str, value: u8, range: RangeInclusive<f64>, percent: bool, enabled: bool) -> Option<u8> {
    let mut picked = None;
    row(ui, label, key, |ui| {
        let mut slider = SliderField::new(label.clone(), Bind::given(f64::from(value)), range.clone())
            .step(1.0)
            .id_salt("slider")
            .enabled(enabled)
            .layout(SliderFieldLayout::Inline);
        if percent {
            slider = slider.unit_kind(UnitKind::Percent);
        }
        picked = slider.show(ui).edit.events.landed().map(|v| v.round().clamp(*range.start(), *range.end()) as u8);
    });
    picked
}

/// A check box row.
fn check(ui: &mut Ui, label: &Label, key: &'static str, value: bool) -> Option<bool> {
    Checkbox::new(Bind::given(value)).label(label.clone()).id_salt(key).show(ui).value().cloned()
}

/// What the settings column reads besides the settings.
pub(super) struct Kit<'k> {
    pub(super) words: &'k SaveForWebWords,
    pub(super) sizing: &'k SizingWords,
    pub(super) units: &'k Units,
    pub(super) presets: &'k [WebPreset],
    /// The palette of the shown pane's encode, when it has one.
    pub(super) palette: Option<&'k [[u8; 3]]>,
    /// The shown pane's encode failed: the Color Table says so and offers the generated table back.
    pub(super) failed: bool,
    /// What the host's colour table says, for the cell marks.
    pub(super) marks: Option<&'k TableMarks>,
    /// The formats the Format list offers.
    pub(super) formats: &'k [WebFormat],
    /// The palette methods the Color Table list offers.
    pub(super) color_tables: &'k [ColorTable],
    pub(super) document: &'k WebDocument,
    /// "Optimize to File Size…" shows.
    pub(super) optimize: bool,
    /// The table menu has Save Color Table… and Load Color Table….
    pub(super) table_files: bool,
    /// The preview colour list shows.
    pub(super) preview_color: bool,
    /// Embed Color Profile is greyed: the document has no profile the host writes.
    pub(super) profile_unavailable: bool,
    /// "Output Settings…" shows.
    pub(super) output_settings: bool,
    /// The JPEG rows have the Blur field.
    pub(super) blur: bool,
    /// The document has slices: the Slices choice shows.
    pub(super) has_slices: bool,
    /// The host's foreground colour, for the Matte list.
    pub(super) foreground: Option<[u8; 3]>,
    /// The host's background colour, for the Matte list.
    pub(super) background: Option<[u8; 3]>,
}

/// What the settings column asks of the dialog besides edits to the settings.
#[derive(Default)]
pub(super) struct Asked {
    /// The matte or palette colour request.
    pub(super) color: Option<ColorRequest>,
    pub(super) presets: Vec<WebPresetEvent>,
    /// The picked preset's name. Its table event follows any restore from the pick's settings.
    pub(super) picked_preset: Option<String>,
    pub(super) table: Vec<ColorTableEvent>,
    /// The Optimize rows opened: the host answers the opening size.
    pub(super) optimize_open: bool,
    pub(super) optimize_request: Option<OptimizeRequest>,
    /// Automation asked for Remember.
    pub(super) remember: bool,
    /// Output Settings… was pressed: the host opens its settings.
    pub(super) output_settings: bool,
}

/// The settings column over `options`; the Output size `live.link`, the Color Table's selection, the Preset row's
/// picker and the Optimize rows live in `live`.
pub(super) fn show(ui: &mut Ui, kit: &Kit<'_>, options: &mut SaveForWebOptions, live: &mut Live, asked: &mut Asked) {
    let Kit { words, sizing, units, has_slices, document, .. } = *kit;
    let vector = matches!(document, WebDocument::Vector { .. });
    // The matte follows its entry: the host's colours can change between opens, and a host can write the colour alone.
    options.settle_matte(kit.foreground, kit.background);
    FieldGroup::new(words.settings.clone()).gap(Gap::Section).show(ui, |ui, _| {
        Stack::new().sizing(Sizing::FillWidth).id_salt("presets").show(ui, |ui, _| {
            Row::new().id_salt("preset-line").show(ui, |ui, _| {
                preset_row(ui, kit, options, live, asked);
                preset_menu(ui, kit, options, live, asked);
            });
            // The name rows follow the entry's greying: a named preset holds these settings, so there is nothing to name.
            if kit.presets.iter().any(|preset| preset.is_set_in(options)) {
                live.save_settings = None;
            }
            if live.save_settings.is_some() {
                save_settings_rows(ui, kit, options, live, asked);
            }
            if kit.optimize {
                optimize_rows(ui, kit, options, live, asked);
            }
        });
        Stack::new().sizing(Sizing::FillWidth).id_salt("encoding").show(ui, |ui, _| {
            format_row(ui, kit, options, live, asked);
            format_options(ui, kit, options, live, asked);
        });
        if options.format.indexed() {
            color_table_section(ui, kit, options.reduction(), live, asked);
        }
        Stack::new().sizing(Sizing::FillWidth).id_salt("output").show(ui, |ui, _| {
            if options.has_matte() {
                matte_row(ui, kit, options, &mut asked.color);
            }
            if let Some(on) = check(ui, &words.convert_srgb, "srgb", options.convert_srgb) {
                options.convert_srgb = on;
            }
            if kit.preview_color {
                preview_color_row(ui, options);
            }
            metadata_row(ui, words, options);
            if vector {
                output_row(ui, words, options);
            }
            if has_slices {
                slices_rows(ui, words, options, vector);
            }
            if kit.output_settings {
                let words = Env::of(ui).words::<OutputSettingsWords>();
                asked.output_settings |= clicked(&Button::new(words.open.clone()).id_salt("output-settings").show(ui));
            }
        });
        size_section(ui, words, sizing, units, live, options, document);
    });
}

/// Sets `options` to what `preset` sets, keeping what belongs to the document: the size and its link, the resample
/// method, the slices and the artboard; and the preview colour, which is how the previews look, not a setting.
pub(super) fn apply_preset(options: &mut SaveForWebOptions, preset: &WebPreset) {
    *options = SaveForWebOptions {
        preview_color: options.preview_color,
        percent: options.percent,
        size: options.size,
        constrain_proportions: options.constrain_proportions,
        resample: options.resample,
        slices: options.slices.clone(),
        artboard: options.artboard,
        ..preset.options.clone()
    };
}

/// Switches the format of `options` to `format`: to the preset of `presets` that a switch from the current format
/// lands on ([`WebPreset::switched_from`]), the first of them in `presets` when several name the switch, else to
/// `format` alone. Returns the name of the preset it applied, which the caller treats as a pick of that preset.
pub(super) fn switch_format(options: &mut SaveForWebOptions, presets: &[WebPreset], format: WebFormat) -> Option<String> {
    let from = options.format;
    match presets.iter().find(|preset| from != format && preset.options.format == format && preset.switched_from.contains(&from)) {
        Some(preset) => {
            apply_preset(options, preset);
            Some(preset.name.clone())
        }
        None => {
            options.format = format;
            None
        }
    }
}

/// One preset row per name, keyed by the name.
fn preset_rows(names: &&[String], _: &Env) -> Vec<PresetRow<String>> {
    names.iter().map(|name| PresetRow::item(name.clone(), name.clone(), 0)).collect()
}

/// Prefer the selected preset when more than one preset has the current settings.
fn held_preset<'a>(kit: &Kit<'a>, options: &SaveForWebOptions, picked: Option<&str>) -> Option<&'a WebPreset> {
    let presets = kit.presets;
    let is_held = |preset: &WebPreset| preset.is_applied_in(options, kit.foreground, kit.background);
    let selected = picked.and_then(|name| presets.iter().find(|preset| preset.name == name && is_held(preset)));
    selected.or_else(|| presets.iter().find(|preset| is_held(preset)))
}

/// The Preset row: pick, save under a new name, rename and delete. The host stores the presets, so the row reports
/// events in `asked` and the host gives the list back.
fn preset_row(ui: &mut Ui, kit: &Kit<'_>, options: &mut SaveForWebOptions, live: &mut Live, asked: &mut Asked) {
    let Kit { words, presets, .. } = *kit;
    let names: Vec<String> = presets.iter().map(|preset| preset.name.clone()).collect();
    live.follow_pick(&names);
    let rows = PresetSource::new(names.as_slice(), PresetFns::new(preset_rows));
    let held = held_preset(kit, options, live.picked_preset.as_deref()).map(|preset| preset.name.clone());
    let picker = PresetPicker::new(words.preset.clone(), Bind::given(held), &rows, Bind::bound(&mut live.preset))
        .field(PickerField::Name)
        .placeholder(words.unnamed.clone())
        .unmatched_row(words.unnamed.clone());
    let named = NamedPresetRow::new(words.preset.clone(), picker)
        .suggest_name(words.new_preset_name.as_str().to_owned())
        .check_name(NameCheck::new(names.as_slice(), |names, typed| {
            names.iter().any(|name| name.eq_ignore_ascii_case(typed)).then_some(PresetError::NameTaken)
        }))
        .built_in(|key| presets.iter().any(|preset| preset.built_in && preset.name == *key))
        .show(ui);
    for event in named.events {
        match event {
            NamedPresetEvent::Apply(key) => {
                if let Some(preset) = presets.iter().find(|preset| preset.name == key) {
                    apply_preset(options, preset);
                    // A preset's Foreground Color or Background Color is this host's colour now, not the saved one.
                    options.settle_matte(kit.foreground, kit.background);
                    asked.picked_preset = Some(key);
                }
            }
            NamedPresetEvent::Create { name, .. } => {
                // The preview colour is not a preset setting: a preset stores the default, as `apply_preset` and
                // `is_set_in` ignore it.
                let stored = SaveForWebOptions { preview_color: WebPreviewColor::default(), ..options.without_document_fields() };
                asked.presets.push(WebPresetEvent::Saved(WebPreset::new(name, stored)));
            }
            NamedPresetEvent::Rename { key, text, .. } => {
                if live.picked_preset.as_ref() == Some(&key) {
                    live.renamed_preset = Some(text.clone());
                }
                asked.presets.push(WebPresetEvent::Renamed { from: key, to: text });
            }
            NamedPresetEvent::Delete(key) => asked.presets.push(WebPresetEvent::Deleted(key)),
            _ => {}
        }
    }
}

/// The menu right of the Preset row, in the reference application's order: Save Settings… (greyed while a named
/// preset is selected), Delete Settings (for a user preset), Optimize to File Size…, Repopulate Views (greyed in a
/// one-pane view), the slice entries and Edit Output Settings…. Nothing links slices or edits the output settings yet,
/// so those entries stay greyed.
fn preset_menu(ui: &mut Ui, kit: &Kit<'_>, options: &SaveForWebOptions, live: &mut Live, asked: &mut Asked) {
    let Kit { words, presets, .. } = *kit;
    let menu_words = Env::of(ui).words::<PresetMenuWords>();
    let held = held_preset(kit, options, live.picked_preset.as_deref());
    // As the Preset row: a name a built-in preset has is not deleted, since the host deletes by name.
    let user = held.filter(|held| !presets.iter().any(|preset| preset.built_in && preset.name == held.name));
    let one_pane = matches!(live.view, WebView::Original | WebView::Optimized);
    let button = IconButton::new(IconId::new("more")).label(menu_words.menu.clone()).id_salt("preset-menu").show(ui);
    let _ = Menu::new(menu_words.menu.clone()).opened_by(&button, Trigger::Click).show(ui, |ui, _| {
        if MenuItem::new(menu_words.save_settings.clone()).enabled(held.is_none()).show(ui).ran {
            // Rows that are open keep the name typed in them and take the focus again.
            let draft = live.save_settings.get_or_insert_with(|| SettingsDraft { text: words.new_preset_name.as_str().to_owned(), focus: false });
            draft.focus = true;
        }
        if MenuItem::new(menu_words.delete_settings.clone()).enabled(user.is_some()).show(ui).ran
            && let Some(preset) = user
        {
            asked.presets.push(WebPresetEvent::Deleted(preset.name.clone()));
        }
        Divider::horizontal().show(ui);
        if MenuItem::new(words.optimize_open.clone()).enabled(kit.optimize && !live.optimize.open).show(ui).ran {
            live.optimize.open();
            asked.optimize_open = true;
        }
        Divider::horizontal().show(ui);
        if MenuItem::new(menu_words.repopulate.clone()).enabled(!one_pane).show(ui).ran {
            live.repopulate = true;
        }
        Divider::horizontal().show(ui);
        for label in [&menu_words.link_slices, &menu_words.unlink_slices, &menu_words.unlink_all_slices] {
            let _ = MenuItem::new(label.clone()).enabled(false).show(ui);
        }
        Divider::horizontal().show(ui);
        let _ = MenuItem::new(menu_words.edit_output.clone()).enabled(false).show(ui);
    });
}

/// The rows of Save Settings…: the name, focused when they open, then Save and Cancel. Save, or Enter in the field,
/// reports the current settings as a new preset under the name; a blank name waits, and a name the list has is
/// refused through the field, as in the Preset row's own prompt. Cancel closes the rows. In a modal dialog Escape is the
/// dialog's Cancel, as in its other fields; where the field takes Escape itself, it closes the rows.
fn save_settings_rows(ui: &mut Ui, kit: &Kit<'_>, options: &SaveForWebOptions, live: &mut Live, asked: &mut Asked) {
    let env = Env::of(ui);
    let menu_words = env.words::<PresetMenuWords>();
    let preset_words = env.words::<PresetWords>();
    let Some(mut draft) = live.save_settings.clone() else { return };
    let names: Vec<&str> = kit.presets.iter().map(|preset| preset.name.as_str()).collect();
    let check = NameCheck::new(names, |names, typed| names.iter().any(|name| name.eq_ignore_ascii_case(typed)).then_some(PresetError::NameTaken));
    let naming = Naming::new(Some(&check), &preset_words.name_taken, &preset_words.name_invalid);
    let (mut submitted, mut escaped) = (false, false);
    row(ui, &menu_words.settings_name, "settings-name", |ui| {
        let bind = Bind::given(draft.text.clone()).check_with(&naming, |naming, text| match naming.problem(text.trim()) {
            Some(message) => Validity::Refuse(Message::new(message)),
            None => Validity::Ok,
        });
        let edit = TextField::new(menu_words.settings_name.clone(), bind).id_salt("settings-name-text").select_on_focus().submits().show(ui);
        if draft.focus {
            draft.focus = !focus::request(ui.ctx(), FocusTarget::Id(edit.response.id));
        }
        if let Some(value) = edit.value() {
            draft.text.clone_from(value);
        }
        submitted |= edit.submitted;
        escaped |= edit.escaped;
    });
    let name = draft.text.trim().to_owned();
    let usable = !name.is_empty() && naming.problem(&name).is_none();
    let (mut save, mut cancel) = (submitted && usable, escaped);
    Row::new().id_salt("settings-buttons").show(ui, |ui, _| {
        save |= clicked(&Button::new(menu_words.save.clone()).id_salt("settings-save").enabled(usable).show(ui));
        cancel |= clicked(&Button::new(menu_words.cancel.clone()).id_salt("settings-cancel").show(ui));
    });
    if save {
        // The preview colour is not a preset setting: a preset stores the default, as the Preset row's Create does.
        let stored = SaveForWebOptions { preview_color: WebPreviewColor::default(), ..options.without_document_fields() };
        asked.presets.push(WebPresetEvent::Saved(WebPreset::new(name, stored)));
        live.save_settings = None;
    } else if cancel {
        live.save_settings = None;
    } else {
        live.save_settings = Some(draft);
    }
}

/// "Optimize to File Size…" and, once opened, its rows; OK, or Enter in the Desired File Size field, files the search.
/// OK waits while the Desired File Size holds text that does not parse. While the rows are closed, the host's last
/// answer shows as a line while the settings are the ones it found.
fn optimize_rows(ui: &mut Ui, kit: &Kit<'_>, options: &SaveForWebOptions, live: &mut Live, asked: &mut Asked) {
    let Kit { words, units, .. } = *kit;
    if !live.optimize.open {
        if clicked(&Button::new(words.optimize_open.clone()).id_salt("optimize").show(ui)) {
            live.optimize.open();
            asked.optimize_open = true;
        }
        // The preview colour is how the panes look, not what the search found: a pick keeps the line.
        let found_here = |found: &SaveForWebOptions| *found == SaveForWebOptions { preview_color: found.preview_color, ..options.clone() };
        if let Some(answer) = live.optimize.answer.as_ref().filter(|answer| answer.options.as_ref().is_none_or(found_here)) {
            let word = if answer.achieved { &words.optimize_reached } else { &words.optimize_missed };
            let line = word.fill(&[("size", units.file_size(answer.bytes).as_str()), ("target", units.file_size(answer.target_bytes).as_str())]);
            Text::new(Label::from(line)).role(TypeRole::Caption).shade(Shade::Faint).id_salt("optimize-result").show(ui);
        }
        return;
    }
    let mut unparsed = false;
    row(ui, &words.optimize_size, "optimize-size", |ui| {
        // An `f32` field takes no blank value, so empty text does not parse, as text that is not a number does not.
        let edit = NumberField::named(words.optimize_size.clone(), Bind::given(live.optimize.desired_k() as f32))
            .codec(NumberCodec::new(units.reader(None), 0))
            .step(1.0)
            .range(DESIRED_K)
            .submits()
            .show(ui)
            .edit;
        unparsed = edit.unparsed;
        if let Some(k) = edit.landed().copied() {
            live.optimize.k = Some(f64::from(k));
        }
        if edit.submitted && edit.submit_mods == craft_keymap::Mods::NONE {
            asked.optimize_request = Some(live.optimize.request(options));
        }
    });
    let starts = [Entry::new(OptimizeStart::Current, words.start_current.clone()), Entry::new(OptimizeStart::Auto, words.start_auto.clone())];
    row(ui, &words.optimize_start, "optimize-start", |ui| {
        if let Some(start) = Select::new(words.optimize_start.clone(), Bind::given(live.optimize.start), &starts).show(ui).landed().copied() {
            live.optimize.start = start;
        }
    });
    let scopes = [
        Entry::new(OptimizeScope::AllSlices, words.all_slices.clone()),
        Entry::new(OptimizeScope::EachSlice, words.scope_each.clone()),
        Entry::new(OptimizeScope::CurrentSlice, words.scope_current.clone()),
    ];
    row(ui, &words.optimize_use, "optimize-use", |ui| {
        if let Some(scope) = Select::new(words.optimize_use.clone(), Bind::given(live.optimize.scope), &scopes).show(ui).landed().copied() {
            live.optimize.scope = scope;
        }
    });
    if let Some(reason) = &live.optimize.refused {
        Text::new(reason.clone()).role(TypeRole::Caption).shade(Shade::Faint).id_salt("optimize-refused").show(ui);
    }
    Row::new().id_salt("optimize-buttons").show(ui, |ui, _| {
        if clicked(&Button::new(words.optimize_ok.clone()).id_salt("optimize-ok").enabled(!unparsed).default_stop().show(ui)) {
            asked.optimize_request = Some(live.optimize.request(options));
        }
        if clicked(&Button::new(words.optimize_cancel.clone()).id_salt("optimize-cancel").show(ui)) {
            live.optimize.close();
        }
    });
}

/// The picked preset whose color table the entries of an open list replace.
#[derive(Clone, Default)]
struct HeldPreset {
    /// The preset picked when the list opened.
    before: Option<String>,
    /// The preset that the list's last entry left as the picked one; `None` while the list has applied no entry.
    left: Option<Option<String>>,
    /// What decides the generated palette, as the list's last entry left it.
    palette: Option<Palette>,
}

/// What [`SaveForWebOptions::reduction`] gives.
type Palette = (WebFormat, ColorTable, u16, bool);

impl HeldPreset {
    /// Takes in `options`, the settings before the pass's events of the list. A color table or a count of colors that the
    /// app set while the list is open stays, so the table of the preset is not picked again.
    fn take_in(&mut self, options: &SaveForWebOptions) {
        if self.palette.is_some_and(|palette| palette != options.reduction()) {
            *self = HeldPreset::default();
        }
    }

    /// Follows a pass's `events` of the list, which left the settings `options`. `applied` is the preset that the list
    /// applied in the pass, `picked` the picked preset before it, given with the `presets`. Returns the preset to pick
    /// again when a cancel puts the settings from before back.
    fn follow<T>(
        &mut self,
        events: &EditEvents<T>,
        options: &SaveForWebOptions,
        applied: Option<&String>,
        (picked, presets): (Option<&String>, &[WebPreset]),
    ) -> Option<String> {
        if events.began() {
            *self = HeldPreset { before: picked.cloned(), left: None, palette: None };
        }
        if events.value().is_some() {
            self.left = Some(applied.cloned());
            self.palette = Some(options.reduction());
            return None;
        }
        events.landed()?;
        let HeldPreset { before, left, .. } = std::mem::take(self);
        // A preset that the app picked while the list was open stays.
        let replaced = before.as_ref() != picked && left.is_some_and(|left| left.as_ref() == picked);
        before.filter(|name| replaced && presets.iter().any(|preset| preset.name == *name))
    }
}

/// The running edit of the Format list.
#[derive(Clone, Default)]
struct FormatEdit {
    options: EditedPart<SaveForWebOptions>,
    preset: HeldPreset,
}

/// The running edit of the Color Table list: the table with its automatic count.
#[derive(Clone, Default)]
struct TableEdit {
    table: EditedPart<(ColorTable, bool)>,
    preset: HeldPreset,
}

fn format_row(ui: &mut Ui, kit: &Kit<'_>, options: &mut SaveForWebOptions, live: &Live, asked: &mut Asked) {
    let words = kit.words;
    let entries: Vec<Entry<WebFormat>> = kit.formats.iter().map(|format| Entry::new(*format, Label::from(format.name()))).collect();
    Field::new(words.format.clone()).id_salt("format").show(ui, |ui, cx| {
        let picked = Select::new(words.format.clone(), Bind::given(options.format), &entries).show(ui);
        let edit = cx.memory::<FormatEdit>();
        // Escape keeps each setting that the app changed while the list was open.
        edit.options.take_in(options, SaveForWebOptions::merged);
        edit.preset.take_in(options);
        let applied = RefCell::new(None);
        edit.options.land(&picked.events.clone().map(Some), false, options, |options, format| {
            applied.replace(switch_format(options, kit.presets, format));
        });
        let applied = applied.into_inner().filter(|_| picked.value().is_some());
        let again = edit.preset.follow(&picked.events, options, applied.as_ref(), (live.picked_preset.as_ref(), kit.presets));
        if let Some(name) = again.or(applied) {
            asked.picked_preset = Some(name);
        }
    });
}

/// The rows of the chosen format.
fn format_options(ui: &mut Ui, kit: &Kit<'_>, options: &mut SaveForWebOptions, live: &mut Live, asked: &mut Asked) {
    let Kit { words, units, .. } = *kit;
    match options.format {
        WebFormat::Gif | WebFormat::Png8 => {
            color_table_row(ui, kit, options, live, asked);
            colors_row(ui, kit, options);
            dither_row(ui, words, options);
            // No Dither has no amount: the slider greys and keeps its value.
            if let Some(amount) = slider_when(ui, &words.amount, "amount", options.dither_amount, PERCENT, true, options.dither != Dither::None) {
                options.dither_amount = amount;
            }
            if let Some(on) = check(ui, &words.transparency, "transparency", options.transparency) {
                options.transparency = on;
            }
            if options.transparency {
                transparency_dither_rows(ui, words, options);
            }
            if let Some(on) = check(ui, &words.interlaced, "interlaced", options.interlaced) {
                options.interlaced = on;
            }
            if let Some(snap) = slider(ui, &words.web_snap, "snap", options.web_snap, PERCENT, true) {
                options.web_snap = snap;
            }
            if options.format == WebFormat::Gif
                && let Some(lossy) = slider(ui, &words.lossy, "lossy", options.lossy, PERCENT, true)
            {
                options.lossy = lossy;
            }
            // PNG-8 has Embed Color Profile where GIF has Lossy.
            if options.format == WebFormat::Png8 {
                embed_profile_row(ui, kit, options);
            }
        }
        WebFormat::Jpeg => {
            jpeg_quality_rows(ui, words, units, options, &mut live.quality_before, kit.blur);
            if let Some(on) = check(ui, &words.progressive, "progressive", options.progressive) {
                options.progressive = on;
            }
            if let Some(on) = check(ui, &words.optimized_box, "optimized", options.optimized) {
                options.optimized = on;
            }
            embed_profile_row(ui, kit, options);
        }
        WebFormat::WebP => {
            if let Some(on) = check(ui, &words.lossless, "lossless", options.lossless) {
                options.lossless = on;
            }
            if options.has_quality() {
                quality_row(ui, words, options);
            }
            if let Some(on) = check(ui, &words.transparency, "transparency", options.transparency) {
                options.transparency = on;
            }
            embed_profile_row(ui, kit, options);
        }
        WebFormat::Wbmp => {
            // The same list as GIF and PNG-8, and the amount, greyed with No Dither (photocraft#26490).
            dither_row(ui, words, options);
            let dithered = options.dither != Dither::None;
            if let Some(amount) = slider_when(ui, &words.amount, "amount", options.dither_amount, PERCENT, true, dithered) {
                options.dither_amount = amount;
            }
        }
        WebFormat::Png24 => {
            if let Some(on) = check(ui, &words.transparency, "transparency", options.transparency) {
                options.transparency = on;
            }
            if let Some(on) = check(ui, &words.interlaced, "interlaced", options.interlaced) {
                options.interlaced = on;
            }
            embed_profile_row(ui, kit, options);
        }
    }
}

/// Embed Color Profile, greyed while the host has no profile to write for the document. Greyed, it shows unticked, as
/// no profile is written, and the setting stays as it is.
fn embed_profile_row(ui: &mut Ui, kit: &Kit<'_>, options: &mut SaveForWebOptions) {
    let shown = Checkbox::new(Bind::given(options.embed_profile && !kit.profile_unavailable))
        .label(kit.words.embed_profile.clone())
        .id_salt("profile")
        .enabled(!kit.profile_unavailable)
        .show(ui);
    if let Some(on) = shown.value().cloned() {
        options.embed_profile = on;
    }
}

fn quality_row(ui: &mut Ui, words: &SaveForWebWords, options: &mut SaveForWebOptions) {
    if let Some(quality) = slider(ui, &words.quality, "quality", options.quality, QUALITY, false) {
        options.quality = quality;
    }
}

/// The quality name a JPEG quality reads as, keyed by the quality the name sets: 0-29 Low, 30-59 Medium, 60-79 High,
/// 80-99 Very High, 100 Maximum.
fn quality_name(quality: u8) -> u8 {
    let [low, medium, high, very_high, maximum] = QUALITY_NAMES;
    match quality {
        0..=29 => low,
        30..=59 => medium,
        60..=79 => high,
        80..=99 => very_high,
        _ => maximum,
    }
}

/// JPEG's quality: the name list left of the Quality slider (a name sets its quality; the quality picks its name),
/// then Blur, 0.00 to 2.00 in hundredths. `before` keeps the quality from before the name list's running gesture: a
/// cancel (Escape, a press outside) puts it back, since the list's own value from before is only the name's quality.
/// It also keeps the quality the gesture last left, so a quality the app set since is not taken back (automation's
/// Quality or preset also drops `before`, since it may set the very quality the list previews); nor is one put back when
/// the rows were taken away under the open list (a preset of another format) and show again.
fn jpeg_quality_rows(
    ui: &mut Ui,
    words: &SaveForWebWords,
    units: &Units,
    options: &mut SaveForWebOptions,
    before: &mut Option<(u8, u8)>,
    blur: bool,
) {
    let jpeg = Env::of(ui).words::<JpegWords>();
    let names = [&jpeg.low, &jpeg.medium, &jpeg.high, &jpeg.very_high, &jpeg.maximum];
    let entries: Vec<Entry<u8>> = QUALITY_NAMES.into_iter().zip(names).map(|(quality, name)| Entry::new(quality, name.clone())).collect();
    if before.is_some_and(|(_, left)| left != options.quality) {
        *before = None;
    }
    Row::new().id_salt("quality-row").show(ui, |ui, _| {
        let name = Select::new(jpeg.quality_name.clone(), Bind::given(quality_name(options.quality)), &entries).id_salt("quality-name").show(ui);
        for event in &name.events {
            match event {
                EditEvent::Begin { .. } => *before = Some((options.quality, options.quality)),
                EditEvent::Cancel { reason, .. } => {
                    // A list taken away mid-gesture reports it only once it shows again: the quality is the app's by then.
                    let asked = !reason.document_moved() && *reason != CancelReason::Removed;
                    if let Some((quality, _)) = before.take().filter(|_| asked) {
                        options.quality = quality;
                    }
                }
                _ => {
                    let began = before.map_or(options.quality, |(began, _)| began);
                    if let Some(quality) = event.value().copied() {
                        options.quality = quality;
                    }
                    *before = match event {
                        EditEvent::Commit { .. } | EditEvent::Set { .. } => None,
                        EditEvent::Update { .. } => Some((began, options.quality)),
                        _ => before.map(|_| (began, options.quality)),
                    };
                }
            }
        }
        quality_row(ui, words, options);
    });
    if !blur {
        return;
    }
    Field::new(jpeg.blur.clone()).id_salt("blur").show(ui, |ui, cx| {
        let field = NumberField::new(jpeg.blur.clone(), Bind::given(Some(options.blur)))
            .codec(NumberCodec::new(units.reader(None), 2).fixed())
            .step(0.01)
            .commit_decimals(2)
            .range(BLUR)
            .show(ui);
        let set = |blur: &mut f64, typed: f64| *blur = held_blur(typed);
        cx.memory::<EditedPart<f64>>().land_whole(&field.edit.events, field.empty_draft, &mut options.blur, set);
    });
}

/// The word of the palette method `table`.
fn color_table_name(words: &SaveForWebWords, list_words: &TableListWords, table: ColorTable) -> Label {
    match table {
        ColorTable::Perceptual => words.perceptual.clone(),
        ColorTable::Selective => words.selective.clone(),
        ColorTable::Adaptive => words.adaptive.clone(),
        ColorTable::Restrictive => words.restrictive.clone(),
        ColorTable::Exact => words.exact.clone(),
        ColorTable::BlackWhite => words.black_white.clone(),
        ColorTable::Grayscale => words.grayscale.clone(),
        ColorTable::Custom => list_words.custom.clone(),
        ColorTable::SystemMac => list_words.system_mac.clone(),
        ColorTable::SystemWindows => list_words.system_windows.clone(),
    }
}

/// The Color Table list's entries for `tables`, in their order, with a separator wherever the group changes: the
/// generated palettes, Custom, then the fixed palettes.
fn color_table_entries(words: &SaveForWebWords, list_words: &TableListWords, tables: &[ColorTable]) -> Vec<Entry<ColorTable>> {
    let mut entries = Vec::with_capacity(tables.len() + 2);
    for (at, table) in tables.iter().enumerate() {
        if at > 0 && tables[at - 1].group() != table.group() {
            entries.push(Entry::separator());
        }
        entries.push(Entry::new(*table, color_table_name(words, list_words, *table)));
    }
    entries
}

fn color_table_row(ui: &mut Ui, kit: &Kit<'_>, options: &mut SaveForWebOptions, live: &Live, asked: &mut Asked) {
    let words = kit.words;
    let list_words = Env::of(ui).words::<TableListWords>();
    let entries = color_table_entries(words, &list_words, kit.color_tables);
    Field::new(words.color_table.clone()).id_salt("table").show(ui, |ui, cx| {
        let select = Select::new(words.color_table.clone(), Bind::given(options.color_table), &entries).tooltip(list_words.tip.clone());
        let picked = select.show(ui);
        let edit = cx.memory::<TableEdit>();
        let mut table = (options.color_table, options.auto_colors);
        edit.table.take_in(&table, newer_or_start);
        edit.preset.take_in(options);
        if edit.table.land(&picked.events.clone().map(Some), false, &mut table, |table, pick| *table = SaveForWebOptions::table_pick(pick)) {
            (options.color_table, options.auto_colors) = table;
        }
        if let Some(name) = edit.preset.follow(&picked.events, options, None, (live.picked_preset.as_ref(), kit.presets)) {
            asked.picked_preset = Some(name);
        }
    });
}

/// Colors: the count, 2 to 256. With an automatic count ([`SaveForWebOptions::automatic_colors`]) the field is blank
/// and reads Auto; a typed count turns that off, and with the Restrictive table a cleared field turns it back on. The
/// other tables keep a count.
fn colors_row(ui: &mut Ui, kit: &Kit<'_>, options: &mut SaveForWebOptions) {
    let Kit { words, units, .. } = *kit;
    let offers_auto = options.color_table == ColorTable::Restrictive;
    let shown = (!options.automatic_colors()).then_some(f64::from(options.colors));
    row(ui, &words.colors, "colors", |ui| {
        // While automatic, a typed count waits for the commit: a draft that is then rejected leaves Auto, and the
        // host's table edits, as they were.
        let field = whole(units, words.colors.clone(), shown, COLORS).automatic(offers_auto).commit_typed(options.automatic_colors());
        match field.show(ui).edit.value().cloned() {
            Some(Some(v)) => {
                options.colors = v.round().clamp(*COLORS.start(), *COLORS.end()) as u16;
                options.auto_colors = false;
            }
            Some(None) if offers_auto => options.auto_colors = true,
            _ => {}
        }
    });
}

/// A palette entry as a swatch colour.
fn srgba([r, g, b]: [u8; 3]) -> Srgba {
    Srgba::from(Rgba([r, g, b, OPAQUE]))
}

/// The marks of the cell showing `color`: the host's locked, transparent and shifted colours, and whether it is web-safe.
fn cell_marks(marks: Option<&TableMarks>, color: Option<[u8; 3]>) -> CellMarks {
    let Some(color) = color else { return CellMarks::default() };
    let mut cell = CellMarks::default().web_safe(color.iter().all(|channel| channel % WEB_STEP == 0));
    if let Some(marks) = marks {
        cell = cell.locked(marks.locked.contains(&color)).transparent(marks.transparent.contains(&color));
        if let Some((from, _)) = marks.shifted.iter().find(|(_, to)| *to == color) {
            cell = cell.source(srgba(*from));
        }
    }
    cell
}

/// The Color Table: the shown pane's palette, one cell per index, with icon buttons, a menu and the Delete key for the
/// selected colours. Opening a cell asks the host for its colour, keyed [`PALETTE_COLOR_KEY`]; the colour waits in
/// `live.editing` for the answer, with the `reduction` it was asked under. While the shown pane's encode failed, the note and Restore Generated Table show.
fn color_table_section(ui: &mut Ui, kit: &Kit<'_>, reduction: (WebFormat, ColorTable, u16, bool), live: &mut Live, asked: &mut Asked) {
    let Kit { words, marks, failed, .. } = *kit;
    let Some(palette) = kit.palette.filter(|palette| !palette.is_empty()) else {
        if failed {
            Section::fixed(words.color_table.clone()).id_salt("palette").show(ui, |ui, _| {
                Text::new(words.table_failed.clone()).role(TypeRole::Caption).shade(Shade::Faint).id_salt("table-failed").show(ui);
                if clicked(&Button::new(words.restore_table.clone()).id_salt("restore").show(ui)) {
                    asked.table.push(ColorTableEvent { edit: ColorTableEdit::Restore, colors: Vec::new() });
                }
            });
        }
        return;
    };
    let entries: Vec<(Label, Srgba)> =
        palette.iter().enumerate().map(|(index, color)| (Label::from(format!("{index} {}", hex(*color))), srgba(*color))).collect();
    Section::fixed(words.color_table.clone()).id_salt("palette").show(ui, |ui, _| {
        let shown = SwatchTable::new(words.color_table.clone(), &entries)
            .per_row(16)
            .tips(true)
            .multiple(true)
            .marks(|at: &usize| cell_marks(marks, palette.get(*at).copied()))
            .selection(Bind::bound(&mut live.table))
            .show_all(ui);
        let selected: Vec<[u8; 3]> = shown.chosen.iter().filter_map(|at| palette.get(*at).copied()).collect();
        if let Some(color) = shown.open.and_then(|index| palette.get(index).copied()) {
            asked.color = Some(ColorRequest::new(PALETTE_COLOR_KEY, srgba(color)));
            live.editing = Some(Editing { color, asked_under: reduction, superseded: false });
        }
        let deleted: Vec<[u8; 3]> = shown.delete.iter().filter_map(|at| palette.get(*at).copied()).collect();
        if !deleted.is_empty() {
            asked.table.push(ColorTableEvent { edit: ColorTableEdit::Delete, colors: deleted });
        }
        let web_shifted = marks.and_then(|marks| marks.web_shifted.as_deref());
        let shifted_count = web_shifted.map(|shifted| selected.iter().filter(|color| shifted.contains(color)).count());
        // A mixed selection offers both actions. Each keeps its identity when the other appears or disappears.
        let show_shift = shifted_count.is_none_or(|count| count == 0 || count < selected.len());
        let show_unshift = shifted_count.is_none_or(|count| count > 0);
        let any = !selected.is_empty();
        let menu_words = Env::of(ui).words::<TableMenuWords>();
        let locked = marks.map_or(&[][..], |marks| marks.locked.as_slice());
        let transparent = marks.map_or(&[][..], |marks| marks.transparent.as_slice());
        // Lock and Map toggle: a selection whose colours all carry the mark takes it off.
        let all_locked = any && selected.iter().all(|color| locked.contains(color));
        let all_transparent = any && selected.iter().all(|color| transparent.contains(color));
        let (lock_label, lock_edit) = if all_locked { (&menu_words.unlock, ColorTableEdit::Unlock) } else { (&words.lock, ColorTableEdit::Lock) };
        let (map_label, map_edit) =
            if all_transparent { (&menu_words.unmap, ColorTableEdit::Unmap) } else { (&words.make_transparent, ColorTableEdit::Transparent) };
        // The icon, the label, the edit, the slot of a Shift or Unshift button among the focus targets, and whether it
        // is enabled. New Color needs no selection.
        let tools = [
            Some(("grid", map_label, map_edit.clone(), None, any)),
            show_shift.then_some(("web_colors", &words.web_shift, ColorTableEdit::WebShift, Some(0), any)),
            show_unshift.then_some(("undo", &words.unshift, ColorTableEdit::Unshift, Some(1), any)),
            Some(("lock", lock_label, lock_edit.clone(), None, any)),
            Some(("plus", &menu_words.new_color, ColorTableEdit::New, None, true)),
            Some(("trash", &words.delete_color, ColorTableEdit::Delete, None, any)),
        ];
        // The colours an edit applies to: Unshift only the web-shifted ones, New and the others the selection.
        let colors_for = |edit: &ColorTableEdit| match (edit, web_shifted) {
            (ColorTableEdit::Unshift, Some(shifted)) => selected.iter().copied().filter(|color| shifted.contains(color)).collect(),
            _ => selected.clone(),
        };
        Row::new().id_salt("table-tools").show(ui, |ui, _| {
            let interactive = !crate::runtime::measure::active(ui.ctx());
            let focused_action = live.table_actions.iter().position(|id| id.is_some_and(|id| focus::is_focused(ui.ctx(), id)));
            let mut targets = [None; 2];
            for tool in &tools {
                let Some((icon, label, edit, slot, enabled)) = tool else { continue };
                let button = IconButton::new(IconId::new(icon)).label((*label).clone()).enabled(*enabled).id_salt(*icon).show(ui);
                if *enabled && let Some(target) = slot.and_then(|slot| targets.get_mut(slot)) {
                    *target = Some(button.response.id);
                }
                if clicked(&button) {
                    asked.table.push(ColorTableEvent { edit: edit.clone(), colors: colors_for(edit) });
                }
            }
            let more = IconButton::new(IconId::new("more")).label(words.table_menu.clone()).id_salt("menu").show(ui);
            if interactive {
                let mut recover = focused_action.is_some_and(|index| targets[index].is_none());
                // A press or a key in this pass chooses its own focus, so the recovery waits for the pass after it.
                if live.recover_table_focus && focus::focused_rec(ui.ctx()).is_none() {
                    if crate::runtime::pointer::press_state(ui.ctx()).press.is_some() || crate::runtime::keys::keyed(ui.ctx()) {
                        recover = true;
                    } else {
                        let target = targets.into_iter().flatten().next().unwrap_or(more.response.id);
                        focus::request(ui.ctx(), FocusTarget::Id(target));
                    }
                }
                live.recover_table_focus = recover;
                live.table_actions = targets;
                if recover {
                    crate::runtime::frame::request_repaint(ui.ctx());
                }
            }
            // An "All" entry is on while the host's marks hold such colours. Where the host does not say (no marks, or
            // for Unshift All no web-shift state and no shifted pair), a selection enables it.
            let any_marked = |marked: Option<bool>| marked.unwrap_or(any);
            let shifted_any = marks
                .and_then(|marks| if marks.shifted.is_empty() { marks.web_shifted.as_ref().map(|shifted| !shifted.is_empty()) } else { Some(true) });
            // Without the host's web-shift state the menu's one entry goes by the shifted pairs: it unshifts a selection
            // of shifted colours and shifts any other.
            let pairs = marks.map_or(&[][..], |marks| marks.shifted.as_slice());
            let all_paired = any && selected.iter().all(|color| pairs.iter().any(|(_, to)| to == color));
            let unshift = if web_shifted.is_some() { !show_shift } else { all_paired };
            let shift = if unshift { ColorTableEdit::Unshift } else { ColorTableEdit::WebShift };
            let menu = TableMenu {
                words,
                menu_words: &menu_words,
                palette,
                selected: &selected,
                lock: lock_edit.clone(),
                map: map_edit.clone(),
                shift: (shift.clone(), colors_for(&shift)),
                unlock_all: any_marked(marks.map(|marks| !marks.locked.is_empty())),
                unmap_all: any_marked(marks.map(|marks| !marks.transparent.is_empty())),
                unshift_all: any_marked(shifted_any),
                order: marks.and_then(|marks| marks.order),
                files: kit.table_files,
            };
            table_menu(ui, &more.response, &menu, live, asked);
        });
    });
}

/// What the Color Table menu shows and files.
struct TableMenu<'m> {
    words: &'m SaveForWebWords,
    menu_words: &'m TableMenuWords,
    palette: &'m [[u8; 3]],
    selected: &'m [[u8; 3]],
    /// Lock or Unlock, by whether every selected colour is locked.
    lock: ColorTableEdit,
    /// Transparent or Unmap, by whether every selected colour is transparent.
    map: ColorTableEdit,
    /// Web Shift or Unshift and the colours it applies to. With the host's web-shift state, a selection that mixes
    /// shifted and other colours shifts; without it, the entry unshifts only a selection whose colours are all targets
    /// of the `shifted` pairs.
    shift: (ColorTableEdit, Vec<[u8; 3]>),
    unlock_all: bool,
    unmap_all: bool,
    unshift_all: bool,
    /// The order the host's table is in, which the menu marks; `None` marks no order.
    order: Option<TableOrder>,
    /// Load Color Table… and Save Color Table… show.
    files: bool,
}

/// The Color Table menu that `opener` opens: New Color and Delete Color; the selection entries; lock, transparency and
/// web shift, each with its All entry; the orders, the current one marked; Load and Save when the host has them.
/// Entries that act on the selection are disabled without one. The selection entries change only `live.table`.
fn table_menu(ui: &mut Ui, opener: &egui::Response, menu: &TableMenu<'_>, live: &mut Live, asked: &mut Asked) {
    let TableMenu { words, menu_words, palette, selected, .. } = *menu;
    let any = !selected.is_empty();
    let _ = Menu::new(words.table_menu.clone()).opened_by(opener, Trigger::Click).show(ui, |ui, _| {
        let mut run = |ui: &mut Ui, item: MenuItem<'_>, edit: ColorTableEdit, colors: Vec<[u8; 3]>| {
            if item.show(ui).ran {
                asked.table.push(ColorTableEvent { edit, colors });
            }
        };
        run(ui, MenuItem::new(menu_words.new_color.clone()), ColorTableEdit::New, selected.to_vec());
        run(ui, MenuItem::new(words.delete_color.clone()).enabled(any), ColorTableEdit::Delete, selected.to_vec());
        Divider::horizontal().show(ui);
        let picks = [
            (&menu_words.select_all, true, TablePick::All),
            (&menu_words.select_web_safe, true, TablePick::WebSafe),
            (&menu_words.select_non_web_safe, true, TablePick::NonWebSafe),
            (&menu_words.deselect_all, any, TablePick::Nothing),
        ];
        for (label, enabled, pick) in picks {
            if MenuItem::new(label.clone()).enabled(enabled).show(ui).ran {
                live.table = picked(palette, pick);
            }
        }
        Divider::horizontal().show(ui);
        run(ui, MenuItem::new(menu_words.lock_toggle.clone()).enabled(any), menu.lock.clone(), selected.to_vec());
        run(ui, MenuItem::new(menu_words.unlock_all.clone()).enabled(menu.unlock_all), ColorTableEdit::UnlockAll, Vec::new());
        Divider::horizontal().show(ui);
        run(ui, MenuItem::new(menu_words.map_toggle.clone()).enabled(any), menu.map.clone(), selected.to_vec());
        run(ui, MenuItem::new(menu_words.unmap_all.clone()).enabled(menu.unmap_all), ColorTableEdit::UnmapAll, Vec::new());
        Divider::horizontal().show(ui);
        run(ui, MenuItem::new(menu_words.shift_toggle.clone()).enabled(any), menu.shift.0.clone(), menu.shift.1.clone());
        run(ui, MenuItem::new(words.unshift_all.clone()).enabled(menu.unshift_all), ColorTableEdit::UnshiftAll, Vec::new());
        Divider::horizontal().show(ui);
        let orders = [
            (&words.order_unsorted, TableOrder::Unsorted),
            (&words.order_hue, TableOrder::Hue),
            (&words.order_luminance, TableOrder::Luminance),
            (&words.order_popularity, TableOrder::Popularity),
        ];
        for (label, order) in orders {
            run(ui, MenuItem::new(label.clone()).radio_mark(Some(order) == menu.order), ColorTableEdit::Sort(order), Vec::new());
        }
        if menu.files {
            Divider::horizontal().show(ui);
            let file_words = Env::of(ui).words::<TableFileWords>();
            for (label, edit) in [(&file_words.load_table, ColorTableEdit::Load), (&file_words.save_table, ColorTableEdit::Save)] {
                run(ui, MenuItem::new(label.clone()), edit, Vec::new());
            }
        }
    });
}

/// The Slices choice (All Slices, All User Slices, Selected Slices) and, for a raster document, the Save HTML and
/// Images check box.
fn slices_rows(ui: &mut Ui, words: &SaveForWebWords, options: &mut SaveForWebOptions, vector: bool) {
    let entries = [
        Entry::new(0usize, words.all_slices.clone()),
        Entry::new(1usize, words.user_slices.clone()),
        Entry::new(2usize, words.selected_slices.clone()),
    ];
    let current = match options.slices {
        WebSlices::All => 0usize,
        WebSlices::User => 1,
        _ => 2,
    };
    row(ui, &words.slices, "slices", |ui| {
        let picked = Select::new(words.slices.clone(), Bind::given(current), &entries).show(ui);
        picked.apply_to(&mut options.slices, |slices, kind| {
            *slices = match kind {
                0 => WebSlices::All,
                1 => WebSlices::User,
                _ => WebSlices::Selected(slices.selected().to_vec()),
            };
        });
    });
    if !vector && let Some(on) = check(ui, &words.save_html, "html", options.html) {
        options.html = on;
    }
}

/// A vector document's Output row: images alone, or HTML and images.
fn output_row(ui: &mut Ui, words: &SaveForWebWords, options: &mut SaveForWebOptions) {
    let entries = [Entry::new(false, words.output_images.clone()), Entry::new(true, words.output_html.clone())];
    row(ui, &words.output, "output", |ui| {
        if let Some(html) = Select::new(words.output.clone(), Bind::given(options.html), &entries).show(ui).landed().copied() {
            options.html = html;
        }
    });
}

/// The Dither list of GIF, PNG-8 and WBMP.
fn dither_row(ui: &mut Ui, words: &SaveForWebWords, options: &mut SaveForWebOptions) {
    let entries = [
        Entry::new(Dither::None, words.no_dither.clone()),
        Entry::new(Dither::Diffusion, words.diffusion.clone()),
        Entry::new(Dither::Pattern, words.pattern.clone()),
        Entry::new(Dither::Noise, words.noise.clone()),
    ];
    row(ui, &words.dither, "dither", |ui| {
        if let Some(dither) = Select::new(words.dither.clone(), Bind::given(options.dither), &entries).show(ui).landed().cloned() {
            options.dither = dither;
        }
    });
}

/// GIF and PNG-8 with Transparency: the Transparency Dither list and, for Diffusion, its amount.
fn transparency_dither_rows(ui: &mut Ui, words: &SaveForWebWords, options: &mut SaveForWebOptions) {
    let entries = [
        Entry::new(Dither::None, words.no_transparency_dither.clone()),
        Entry::new(Dither::Diffusion, words.diffusion.clone()),
        Entry::new(Dither::Pattern, words.pattern.clone()),
        Entry::new(Dither::Noise, words.noise.clone()),
    ];
    row(ui, &words.transparency_dither, "transparency-dither", |ui| {
        let select = Select::new(words.transparency_dither.clone(), Bind::given(options.transparency_dither), &entries);
        if let Some(dither) = select.show(ui).landed().cloned() {
            options.transparency_dither = dither;
        }
    });
    if options.transparency_dither == Dither::Diffusion
        && let Some(amount) = slider(ui, &words.transparency_amount, "transparency-amount", options.transparency_dither_amount, PERCENT, true)
    {
        options.transparency_dither_amount = amount;
    }
}

/// An entry of the Matte list that stands for a colour of the host's: disabled, saying why, while the host gave none.
fn host_entry(value: WebMatte, label: &Label, color: Option<[u8; 3]>, reason: &Label) -> Entry<WebMatte> {
    let entry = Entry::new(value, label.clone());
    if color.is_some() { entry } else { entry.disabled_reason(reason.clone()) }
}

/// The Matte list (None; Eyedropper Color, Foreground Color, Background Color, White, Black; Other…) with the swatch of
/// the chosen colour beside it. Other… and a click on the swatch ask the app's colour picker; the picked colour becomes
/// the matte. Eyedropper Color stays disabled: the dialog has no eyedropper.
fn matte_row(ui: &mut Ui, kit: &Kit<'_>, options: &mut SaveForWebOptions, ask: &mut Option<ColorRequest>) {
    let words = kit.words;
    let matte = Env::of(ui).words::<MatteWords>();
    let entries = [
        Entry::new(WebMatte::None, matte.none.clone()),
        Entry::separator(),
        Entry::new(WebMatte::Eyedropper, matte.eyedropper.clone()).disabled_reason(matte.no_eyedropper.clone()),
        host_entry(WebMatte::Foreground, &matte.foreground, kit.foreground, &matte.no_host_color),
        host_entry(WebMatte::Background, &matte.background, kit.background, &matte.no_host_color),
        Entry::new(WebMatte::White, matte.white.clone()),
        Entry::new(WebMatte::Black, matte.black.clone()),
        Entry::separator(),
        // Other… is an action, not a matte to step onto: it opens the app's colour picker.
        Entry::new(WebMatte::Other, matte.other.clone()).stepped(false),
    ];
    let [r, g, b] = options.matte;
    // No matte shows as a clear swatch.
    let alpha = if options.matte_kind == WebMatte::None { 0 } else { OPAQUE };
    let color = Srgba::from(Rgba([r, g, b, alpha]));
    row(ui, &words.matte, "matte", |ui| {
        Row::new().show(ui, |ui, _| {
            let shown = Select::new(words.matte.clone(), Bind::given(options.matte_kind), &entries).id_salt("kind").show(ui);
            // Only a finished pick counts: a row the keys only highlight in the open list is not the matte, and Escape
            // leaves the matte as it was.
            match shown.events.committed().copied() {
                // The entry changes when the picker answers, so a dismissed picker keeps the matte.
                Some(WebMatte::Other) => *ask = Some(ColorRequest::new(MATTE_COLOR_KEY, srgba(options.matte))),
                Some(kind) => {
                    options.matte_kind = kind;
                    options.resolve_matte(kit.foreground, kit.background);
                }
                None => {}
            }
            let swatch = Swatch::new(words.matte_hex.clone(), color).picker(MATTE_COLOR_KEY).id_salt("choose").show(ui);
            if let Some(mut request) = swatch.pick_color {
                // The picker opens on the matte's colour, also while the swatch shows no matte as clear.
                request.color = Some(srgba(options.matte));
                *ask = Some(request);
            }
        });
    });
}

/// The preview colour list (photocraft#26492): how the panes simulate display colours. A change asks for new previews,
/// as any change of the settings does; the app leaves it out of what it writes.
fn preview_color_row(ui: &mut Ui, options: &mut SaveForWebOptions) {
    let words = Env::of(ui).words::<PreviewColorWords>();
    let entries = WebPreviewColor::ALL.map(|color| {
        let word = match color {
            WebPreviewColor::MonitorColor => &words.monitor_color,
            WebPreviewColor::LegacyMacintosh => &words.legacy_macintosh,
            WebPreviewColor::InternetStandardRgb => &words.internet_standard_rgb,
            WebPreviewColor::DocumentProfile => &words.document_profile,
        };
        Entry::new(color, word.clone())
    });
    let select = Select::new(words.preview_color.clone(), Bind::given(options.preview_color), &entries)
        .tooltip(words.preview_color_tip.clone())
        .id_salt("preview-color");
    if let Some(color) = select.show(ui).value().cloned() {
        options.preview_color = color;
    }
}

fn metadata_row(ui: &mut Ui, words: &SaveForWebWords, options: &mut SaveForWebOptions) {
    let entries = [
        Entry::new(WebMetadata::None, words.metadata_none.clone()),
        Entry::new(WebMetadata::Copyright, words.metadata_copyright.clone()),
        Entry::new(WebMetadata::CopyrightAndContact, words.metadata_contact.clone()),
        Entry::new(WebMetadata::AllExceptCameraInfo, words.metadata_all_except_camera.clone()),
        Entry::new(WebMetadata::All, words.metadata_all.clone()),
    ];
    row(ui, &words.metadata, "metadata", |ui| {
        if let Some(metadata) = Select::new(words.metadata.clone(), Bind::given(options.metadata), &entries).show(ui).landed().cloned() {
            options.metadata = metadata;
        }
    });
}

/// The output size as the Width, Height and Percent fields edit it: the exact size or the percent of the settings, with
/// the fields' own part of the linked size.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct WebSize {
    size: Option<PixelSize>,
    percent: f64,
    link: SizePart,
    /// Whether the sides are linked. Constrain proportions sets it, and a restored size leaves it as it is.
    linked: bool,
}

impl WebSize {
    fn of(options: &SaveForWebOptions, link: &LinkedSize) -> Self {
        WebSize { size: options.size, percent: options.percent, link: link.part(), linked: link.is_linked() }
    }

    fn write_to(self, options: &mut SaveForWebOptions, link: &mut LinkedSize) {
        options.size = self.size;
        options.percent = self.percent;
        link.put(self.link);
    }

    /// The size `start` with what another control changed since the edit `left` the size, where `now` is the current size
    /// and `sides` the current linked size. When the sides were linked in the meantime, the height of an exact size
    /// follows its width.
    fn merged(start: &Self, left: &Self, now: &Self, sides: &LinkedSize) -> Self {
        let original = sides.original();
        let link = SizePart::merged(&start.link, &left.link, &now.link, (left.linked, now.linked));
        let pixels = link.pixels();
        // Two percents can give the same pixels, so a stored size that nothing else changed comes back as it was.
        let (size, percent) = if (now.size, now.percent) == (left.size, left.percent) {
            (start.size, start.percent)
        } else if pixels == now.link.pixels() {
            (now.size, now.percent)
        } else if pixels == start.link.pixels() {
            (start.size, start.percent)
        } else {
            (Some(pixels), percent_of(pixels, original))
        };
        if now.linked && !left.linked && size.is_some() && pixels != now.link.pixels() {
            let mut sides = sides.clone();
            sides.put(link);
            let unit = sides.unit();
            sides.set_unit(UnitKind::Pixels);
            sides.set_width(f64::from(pixels.width));
            sides.set_unit(unit);
            let pixels = sides.pixels();
            return WebSize { size: Some(pixels), percent: percent_of(pixels, original), link: sides.part(), linked: true };
        }
        WebSize { size, percent, link, linked: now.linked }
    }
}

/// Applies the `events` of the size field whose running gesture is in `edited`. A typed number goes through `set`. A
/// canceled or empty edit puts back the exact size from before it, and keeps what another field changed in the meantime.
fn land_size(
    options: &mut SaveForWebOptions,
    link: &mut LinkedSize,
    edited: &mut EditedPart<WebSize>,
    (events, empty): (&EditEvents<Option<f64>>, bool),
    set: impl Fn(&mut SaveForWebOptions, &mut LinkedSize, f64),
) {
    let mut now = WebSize::of(options, link);
    edited.take_in(&now, |start, left, now| WebSize::merged(start, left, now, link));
    if events.is_empty() {
        return;
    }
    let (base, base_link) = (options.clone(), link.clone());
    let wrote = edited.land(events, empty, &mut now, |size, number| {
        let (mut options, mut link) = (base.clone(), base_link.clone());
        size.clone().write_to(&mut options, &mut link);
        set(&mut options, &mut link, number);
        *size = WebSize::of(&options, &link);
    });
    if wrote {
        now.write_to(options, link);
    }
}

/// Image Size: Width and Height in pixels or percent, the Percent row and, for a raster document, the Resample method
/// or, for a vector one, Anti-aliasing, Clip to Artboard and the Artboard.
fn size_section(
    ui: &mut Ui,
    words: &SaveForWebWords,
    sizing: &SizingWords,
    units: &Units,
    live: &mut Live,
    options: &mut SaveForWebOptions,
    document: &WebDocument,
) {
    let Live { link, size_edits: [width_edit, height_edit, percent_edit], .. } = live;
    let kinds = [Entry::new(UnitKind::Pixels, units.name(UnitKind::Pixels)), Entry::new(UnitKind::Percent, units.name(UnitKind::Percent))];
    Section::fixed(words.image_size.clone()).id_salt("size").show(ui, |ui, _| {
        row(ui, &words.width, "width", |ui| {
            let range = link.width_range();
            let field = UnitSelect::new(words.width.clone(), Bind::given(Some(link.width())), Bind::given(link.unit()), &kinds)
                .unit_label(words.size_unit.clone())
                .range(range)
                .show(ui);
            land_size(options, link, width_edit, (&field.edit.events, field.empty_draft), |options, link, width| {
                link.set_width(width);
                options.set_exact_size(link);
            });
            if let Some(unit) = field.unit.landed().copied() {
                link.set_unit(unit);
            }
        });
        row(ui, &words.height, "height", |ui| {
            let range = link.height_range();
            let field = UnitSelect::new(words.height.clone(), Bind::given(Some(link.height())), Bind::given(link.unit()), &kinds)
                .unit_label(words.size_unit.clone())
                .range(range)
                .show(ui);
            land_size(options, link, height_edit, (&field.edit.events, field.empty_draft), |options, link, height| {
                link.set_height(height);
                options.set_exact_size(link);
            });
            if let Some(unit) = field.unit.landed().copied() {
                link.set_unit(unit);
            }
        });
        row(ui, &words.percent, "percent", |ui| {
            let percent = shown_percent(options, link.pixels(), link.original());
            let field = NumberField::new(words.percent.clone(), Bind::given(Some(percent)))
                .codec(NumberCodec::new(units.reader(Some(UnitKind::Percent)), 2))
                .range(LEAST_PERCENT..=MAX_PERCENT)
                .show(ui);
            land_size(options, link, percent_edit, (&field.edit.events, field.empty_draft), |options, link, typed| {
                let typed = if typed.is_finite() { typed.clamp(LEAST_PERCENT, MAX_PERCENT) } else { percent };
                set_pixels(link, web_size_at(link.original(), typed));
                options.percent = typed;
                options.size = None;
            });
        });
        if let Some(on) = check(ui, &words.constrain, "constrain", link.is_linked()) {
            options.constrain(link, on);
        }
        match document {
            WebDocument::Raster => {
                let methods = Resample::entries(sizing, &RESAMPLE_METHODS);
                row(ui, &sizing.resample_method, "resample", |ui| {
                    if let Some(method) =
                        Select::new(sizing.resample_method.clone(), Bind::given(options.resample), &methods).show(ui).landed().copied()
                    {
                        options.resample = method;
                    }
                });
            }
            WebDocument::Vector { artboards, artboard_fill_control } => vector_rows(ui, words, options, artboards, *artboard_fill_control),
        }
    });
}

/// A vector document's rows of Image Size: Anti-aliasing, Clip to Artboard and, while clipped with more than one
/// artboard, the Artboard.
fn vector_rows(ui: &mut Ui, words: &SaveForWebWords, options: &mut SaveForWebOptions, artboards: &[String], artboard_fill_control: bool) {
    let entries = [
        Entry::new(WebAntiAlias::None, words.anti_alias_none.clone()),
        Entry::new(WebAntiAlias::Art, words.anti_alias_art.clone()),
        Entry::new(WebAntiAlias::Type, words.anti_alias_type.clone()),
    ];
    row(ui, &words.anti_alias, "anti-alias", |ui| {
        if let Some(mode) = Select::new(words.anti_alias.clone(), Bind::given(options.anti_alias), &entries).show(ui).landed().cloned() {
            options.anti_alias = mode;
        }
    });
    if let Some(on) = check(ui, &words.clip_to_artboard, "clip", options.clip_to_artboard) {
        options.clip_to_artboard = on;
    }
    if artboard_fill_control
        && let Some(on) = Checkbox::new(Bind::given(options.include_artboard_fill))
            .label(words.include_artboard_fill.clone())
            .id_salt("include-artboard-fill")
            .enabled(options.clip_to_artboard)
            .show(ui)
            .value()
            .copied()
    {
        options.include_artboard_fill = on;
    }
    if options.clip_to_artboard && artboards.len() > 1 {
        let entries: Vec<Entry<usize>> = artboards.iter().enumerate().map(|(at, name)| Entry::new(at, Label::from(name.clone()))).collect();
        row(ui, &words.artboard, "artboard", |ui| {
            let current = options.artboard.unwrap_or(0);
            let picked = Select::new(words.artboard.clone(), Bind::given(current), &entries).show(ui);
            picked.apply_to(&mut options.artboard, |artboard, at| *artboard = Some(*at));
        });
    }
}
