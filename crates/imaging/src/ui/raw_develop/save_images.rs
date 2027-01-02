//! Save Images: the Save Options window, the Save Image rows of the filmstrip's right-click menu, and the words of both.
//!
//! The window edits a draft of [`SaveImagesOptions`]: Preset, Destination, File Naming, Format (with the JPEG options,
//! or the TIFF ones where the app's writer reads them), Color Space, Image Sizing and Output Sharpening, then Save or
//! Cancel. The workspace keeps the options a Save used (with Begin Numbering moved on) in a saved slot, so the next
//! window starts from them; Cancel keeps nothing. A format the app has no writer for is listed but disabled, with the
//! reason, and the JPEG metadata choices, which the app does not write yet, show disabled with a note.

use craft_behavior::IconId;
use craft_theme::TypeRole;
use craft_ui::buttons::{Button, IconButton};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Entry, Props as _, Scroll, Show as _, ShowContainer as _, clicked};
use craft_ui::dialog::Dialog;
use craft_ui::display::{Progress, Text};
use craft_ui::form::Field;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton, Section};
use craft_ui::text::{NumberField, TextField};
use egui::Ui;

use super::commands::RawDevelopCommands;
use crate::save_images::{
    DateOrder, ExtensionCase, MAX_QUALITY, NAME_PARTS, NameCase, NameInput, NamePart, QualityBand, SaveDepth, SaveDestination, SaveFit, SaveFormat,
    SaveImagesOptions, SaveIntent, SaveMetadata, SavePreset, SaveSpace, SharpenAmount, SharpenFor, TiffCompression,
};

craft_ui::words! {
    /// The words of Save Images, English by default.
    #[non_exhaustive]
    pub struct SaveImagesWords {
        /// The Save Images button and its menu row.
        save_images: "rawDevelopSave.saveImages" = "Save Images…";
        /// The right-click menu's Save Image submenu.
        save_image: "rawDevelopSave.saveImage" = "Save Image";
        /// The window's title.
        title: "rawDevelopSave.title" = "Save Options";
        /// The window's accept button.
        save: "rawDevelopSave.save" = "Save";
        /// The Preset list.
        preset: "rawDevelopSave.preset" = "Preset";
        /// The user's own options.
        preset_custom: "rawDevelopSave.presetCustom" = "Custom";
        /// The preset entry that saves the options as a new preset.
        preset_save_as: "rawDevelopSave.presetSaveAs" = "Save Custom Preset As…";
        /// Why Save Custom Preset As is disabled.
        preset_save_as_note: "rawDevelopSave.presetSaveAsNote" = "Saving your own presets is not available yet";
        /// The built-in DNG preset and its menu row.
        save_as_dng: "rawDevelopSave.saveAsDng" = "Save as DNG";
        /// The built-in JPEG preset and its menu row.
        save_as_jpeg: "rawDevelopSave.saveAsJpeg" = "Save as JPEG";
        /// The Destination section.
        destination: "rawDevelopSave.destination" = "Destination";
        /// Save next to each original.
        same_location: "rawDevelopSave.sameLocation" = "Save in Same Location";
        /// Save in the chosen folder.
        new_location: "rawDevelopSave.newLocation" = "Save in New Location";
        /// The button that asks for the folder.
        select_folder: "rawDevelopSave.selectFolder" = "Select Folder…";
        /// The folder line while none is chosen.
        no_folder: "rawDevelopSave.noFolder" = "No folder chosen";
        /// The File Naming section.
        file_naming: "rawDevelopSave.fileNaming" = "File Naming";
        /// The Example line's name.
        example: "rawDevelopSave.example" = "Example";
        /// A name part's list; `{n}` is its place.
        name_part: template "rawDevelopSave.namePart" = "Name part {n}";
        /// A name part's typed text; `{n}` is its place.
        name_text: template "rawDevelopSave.nameText" = "Text of name part {n}";
        /// An empty name part.
        part_none: "rawDevelopSave.partNone" = "(none)";
        /// A name part of typed text.
        part_text: "rawDevelopSave.partText" = "Text";
        /// The document name as it is.
        part_name: "rawDevelopSave.partName" = "Document Name";
        /// The document name in lower case.
        part_name_lower: "rawDevelopSave.partNameLower" = "document name";
        /// The document name in upper case.
        part_name_upper: "rawDevelopSave.partNameUpper" = "DOCUMENT NAME";
        /// A serial number part; `{n}` is its number of digits.
        part_serial: template "rawDevelopSave.partSerial" = "{n} Digit Serial Number";
        /// The lower-case serial letter part.
        part_letter: "rawDevelopSave.partLetter" = "Serial Letter (a, b, c…)";
        /// The upper-case serial letter part.
        part_letter_upper: "rawDevelopSave.partLetterUpper" = "Serial Letter (A, B, C…)";
        /// The date parts; `{order}` is the digit order.
        part_date: template "rawDevelopSave.partDate" = "Date ({order})";
        /// Begin Numbering.
        begin: "rawDevelopSave.begin" = "Begin Numbering";
        /// Begin Numbering as the names show it; `{text}` is the padded number.
        begin_shown: template "rawDevelopSave.beginShown" = "Written as {text}";
        /// The File Extension list.
        file_extension: "rawDevelopSave.fileExtension" = "File Extension";
        /// The Format section and list.
        format: "rawDevelopSave.format" = "Format";
        /// Why a format is disabled.
        format_missing: "rawDevelopSave.formatMissing" = "No writer for this format yet";
        /// Digital Negative.
        format_dng: "rawDevelopSave.formatDng" = "Digital Negative";
        /// JPEG.
        format_jpeg: "rawDevelopSave.formatJpeg" = "JPEG";
        /// JPEG XL.
        format_jpeg_xl: "rawDevelopSave.formatJpegXl" = "JPEG XL";
        /// AVIF.
        format_avif: "rawDevelopSave.formatAvif" = "AVIF";
        /// OpenEXR.
        format_open_exr: "rawDevelopSave.formatOpenExr" = "OpenEXR";
        /// TIFF.
        format_tiff: "rawDevelopSave.formatTiff" = "TIFF";
        /// The layered document format.
        format_psd: "rawDevelopSave.formatPsd" = "PSD";
        /// PNG.
        format_png: "rawDevelopSave.formatPng" = "PNG";
        /// The JPEG Metadata list.
        metadata: "rawDevelopSave.metadata" = "Metadata";
        /// Metadata: the copyright only.
        metadata_copyright: "rawDevelopSave.metadataCopyright" = "Copyright Only";
        /// Metadata: copyright and contact.
        metadata_contact: "rawDevelopSave.metadataContact" = "Copyright and Contact Only";
        /// Metadata: all but the develop settings.
        metadata_no_develop: "rawDevelopSave.metadataNoDevelop" = "All Except Develop Settings";
        /// Metadata: all but camera data and develop settings.
        metadata_no_camera: "rawDevelopSave.metadataNoCamera" = "All Except Camera Data and Develop Settings";
        /// Metadata: everything.
        metadata_all: "rawDevelopSave.metadataAll" = "All";
        /// Remove Location Info.
        remove_location: "rawDevelopSave.removeLocation" = "Remove Location Info";
        /// Why the metadata choices are disabled.
        metadata_note: "rawDevelopSave.metadataNote" = "Choosing which metadata to keep is not available yet";
        /// The JPEG Quality field.
        quality: "rawDevelopSave.quality" = "Quality";
        /// The quality band list.
        quality_band: "rawDevelopSave.qualityBand" = "Quality band";
        /// Quality 0 to 4.
        band_low: "rawDevelopSave.bandLow" = "Low (0-4)";
        /// Quality 5 to 7.
        band_medium: "rawDevelopSave.bandMedium" = "Medium (5-7)";
        /// Quality 8 and 9.
        band_high: "rawDevelopSave.bandHigh" = "High (8-9)";
        /// Quality 10 to 12.
        band_maximum: "rawDevelopSave.bandMaximum" = "Maximum (10-12)";
        /// Limit File Size To.
        limit_size: "rawDevelopSave.limitSize" = "Limit File Size To";
        /// The size limit field, in kilobytes.
        limit_kb: "rawDevelopSave.limitKb" = "File size limit (K)";
        /// The TIFF Compression list.
        tiff_compression: "rawDevelopSave.tiffCompression" = "Compression";
        /// TIFF compression: none.
        compression_none: "rawDevelopSave.compressionNone" = "None";
        /// TIFF compression: LZW.
        compression_lzw: "rawDevelopSave.compressionLzw" = "LZW";
        /// TIFF compression: ZIP.
        compression_zip: "rawDevelopSave.compressionZip" = "ZIP";
        /// TIFF: Save Transparency.
        tiff_transparency: "rawDevelopSave.tiffTransparency" = "Save Transparency";
        /// Why Save Transparency is disabled.
        tiff_transparency_note: "rawDevelopSave.tiffTransparencyNote" = "No empty areas to keep transparent";
        /// The Color Space section.
        color_space: "rawDevelopSave.colorSpace" = "Color Space";
        /// The Space list.
        space: "rawDevelopSave.space" = "Space";
        /// sRGB.
        space_srgb: "rawDevelopSave.spaceSrgb" = "sRGB IEC61966-2.1";
        /// Adobe RGB (1998) compatible.
        space_adobe: "rawDevelopSave.spaceAdobe" = "Adobe RGB (1998) compatible";
        /// ProPhoto RGB.
        space_prophoto: "rawDevelopSave.spaceProphoto" = "ProPhoto RGB";
        /// Display P3.
        space_p3: "rawDevelopSave.spaceP3" = "Display P3";
        /// The Depth list.
        depth: "rawDevelopSave.depth" = "Depth";
        /// 8 bits per channel.
        depth_8: "rawDevelopSave.depth8" = "8 Bits/Channel";
        /// 16 bits per channel.
        depth_16: "rawDevelopSave.depth16" = "16 Bits/Channel";
        /// Why Depth is off for an 8-bit format.
        depth_note: "rawDevelopSave.depthNote" = "This format holds 8 bits per channel";
        /// The Intent list.
        intent: "rawDevelopSave.intent" = "Intent";
        /// Perceptual.
        intent_perceptual: "rawDevelopSave.intentPerceptual" = "Perceptual";
        /// Relative colorimetric.
        intent_relative: "rawDevelopSave.intentRelative" = "Relative";
        /// Saturation.
        intent_saturation: "rawDevelopSave.intentSaturation" = "Saturation";
        /// Absolute colorimetric.
        intent_absolute: "rawDevelopSave.intentAbsolute" = "Absolute";
        /// The Image Sizing section.
        image_sizing: "rawDevelopSave.imageSizing" = "Image Sizing";
        /// Resize to Fit.
        resize: "rawDevelopSave.resize" = "Resize to Fit";
        /// The fit list.
        fit: "rawDevelopSave.fit" = "Fit";
        /// Fit: width and height.
        fit_width_height: "rawDevelopSave.fitWidthHeight" = "Width & Height";
        /// Fit: dimensions.
        fit_dimensions: "rawDevelopSave.fitDimensions" = "Dimensions";
        /// Fit: long side.
        fit_long: "rawDevelopSave.fitLong" = "Long Side";
        /// Fit: short side.
        fit_short: "rawDevelopSave.fitShort" = "Short Side";
        /// Fit: megapixels.
        fit_megapixels: "rawDevelopSave.fitMegapixels" = "Megapixels";
        /// Fit: percentage.
        fit_percentage: "rawDevelopSave.fitPercentage" = "Percentage";
        /// The width field, in pixels.
        width: "rawDevelopSave.width" = "W (pixels)";
        /// The height field, in pixels.
        height: "rawDevelopSave.height" = "H (pixels)";
        /// The side field, in pixels.
        side: "rawDevelopSave.side" = "Side (pixels)";
        /// The megapixels field.
        megapixels: "rawDevelopSave.megapixels" = "Megapixels";
        /// The percentage field.
        percent: "rawDevelopSave.percent" = "Percent";
        /// Don't Enlarge.
        dont_enlarge: "rawDevelopSave.dontEnlarge" = "Don't Enlarge";
        /// The Resolution field.
        resolution: "rawDevelopSave.resolution" = "Resolution (pixels/inch)";
        /// The Output Sharpening section.
        output_sharpening: "rawDevelopSave.outputSharpening" = "Output Sharpening";
        /// Sharpen For.
        sharpen_for: "rawDevelopSave.sharpenFor" = "Sharpen For";
        /// Screen.
        sharpen_screen: "rawDevelopSave.sharpenScreen" = "Screen";
        /// Matte paper.
        sharpen_matte: "rawDevelopSave.sharpenMatte" = "Matte Paper";
        /// Glossy paper.
        sharpen_glossy: "rawDevelopSave.sharpenGlossy" = "Glossy Paper";
        /// The Amount list.
        amount: "rawDevelopSave.amount" = "Amount";
        /// Low.
        amount_low: "rawDevelopSave.amountLow" = "Low";
        /// Standard.
        amount_standard: "rawDevelopSave.amountStandard" = "Standard";
        /// High.
        amount_high: "rawDevelopSave.amountHigh" = "High";
        /// The progress line; `{k}` files of `{count}` are saved.
        saving: template "rawDevelopSave.saving" = "Saving {k} of {count}";
        /// The button that stops a running save.
        stop: "rawDevelopSave.stop" = "Stop Saving";
        /// The progress bar's name.
        progress: "rawDevelopSave.progress" = "Save Images progress";
    }
}

/// The open Save Options window: the options it shows and edits.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SaveWindow {
    pub(super) draft: SaveImagesOptions,
}

/// How the window ended in a pass, or what it asks of the app.
pub(super) enum SaveOutcome {
    /// Save, with the options.
    Save(SaveImagesOptions),
    /// Cancel, Escape or the close action.
    Cancel,
    /// Select Folder: the app asks for the folder and answers with `set_save_folder`.
    ChooseFolder,
}

/// What the window shows besides the draft.
pub(super) struct SaveView<'a> {
    /// The formats the app writes.
    pub(super) formats: &'a [SaveFormat],
    /// The formats whose own options the app's writer reads: only for these does a format show its own rows.
    pub(super) format_options: &'a [SaveFormat],
    /// The first photo saved, for the Example line.
    pub(super) first: Option<&'a NameInput>,
    /// A save is running: Save waits until it has ended.
    pub(super) running: bool,
}

/// What a name part's list picks.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum PartKind {
    None,
    Text,
    Token(NamePart),
}

/// The words of a format.
fn format_word(words: &SaveImagesWords, format: SaveFormat) -> Label {
    match format {
        SaveFormat::Dng => words.format_dng.clone(),
        SaveFormat::Jpeg => words.format_jpeg.clone(),
        SaveFormat::JpegXl => words.format_jpeg_xl.clone(),
        SaveFormat::Avif => words.format_avif.clone(),
        SaveFormat::OpenExr => words.format_open_exr.clone(),
        SaveFormat::Tiff => words.format_tiff.clone(),
        SaveFormat::Psd => words.format_psd.clone(),
        SaveFormat::Png => words.format_png.clone(),
    }
}

/// The digit order's spelling in the name part list.
fn order_text(order: DateOrder) -> &'static str {
    match order {
        DateOrder::Mmddyy => "mmddyy",
        DateOrder::Mmdd => "mmdd",
        DateOrder::Yyyymmdd => "yyyymmdd",
        DateOrder::Yymmdd => "yymmdd",
        DateOrder::Yyddmm => "yyddmm",
        DateOrder::Ddmmyy => "ddmmyy",
        DateOrder::Ddmm => "ddmm",
    }
}

/// The name part list's entries: none, typed text, then every token.
fn part_entries(words: &SaveImagesWords) -> Vec<Entry<PartKind>> {
    let mut entries = vec![Entry::new(PartKind::None, words.part_none.clone()), Entry::new(PartKind::Text, words.part_text.clone())];
    for token in NamePart::tokens() {
        let label = match &token {
            NamePart::Name(NameCase::AsIs) => words.part_name.clone(),
            NamePart::Name(NameCase::Lower) => words.part_name_lower.clone(),
            NamePart::Name(NameCase::Upper) => words.part_name_upper.clone(),
            NamePart::Serial { digits } => Label::from(words.part_serial.fill(&[("n", digits.to_string().as_str())])),
            NamePart::SerialLetter { upper: false } => words.part_letter.clone(),
            NamePart::SerialLetter { upper: true } => words.part_letter_upper.clone(),
            NamePart::Date(order) => Label::from(words.part_date.fill(&[("order", order_text(*order))])),
            _ => continue,
        };
        entries.push(Entry::new(PartKind::Token(token), label));
    }
    entries
}

/// The kind of a name part.
fn kind_of(part: Option<&NamePart>) -> PartKind {
    match part {
        None => PartKind::None,
        Some(NamePart::Text(_)) => PartKind::Text,
        Some(token) => PartKind::Token(token.clone()),
    }
}

/// A select over `value` among `choices`, named `name`; writes a pick into `value`.
fn choose<T: craft_behavior::Value + Copy>(ui: &mut Ui, name: &Label, value: &mut T, choices: &[(T, Label)], salt: &str) {
    let entries: Vec<Entry<T>> = choices.iter().map(|(value, label)| Entry::new(*value, label.clone())).collect();
    if let Some(picked) = Select::new(name.clone(), Bind::given(*value), &entries).id_salt(salt).show(ui).value() {
        *value = *picked;
    }
}

/// A whole-number field over `value` in `range`, named `name`.
fn whole(ui: &mut Ui, name: &Label, value: &mut u32, range: std::ops::RangeInclusive<f64>, enabled: bool, salt: &str) {
    Field::new(name.clone()).id_salt(salt).enabled(enabled).show(ui, |ui, _| {
        let typed = NumberField::new(name.clone(), Bind::given(Some(f64::from(*value))))
            .range(range.clone())
            .step(1.0)
            .fixed_decimals(0)
            .commit_decimals(0)
            .id_salt("field")
            .show(ui);
        if let Some(Some(next)) = typed.edit.value() {
            *value = next.round().clamp(*range.start(), *range.end()) as u32;
        }
    });
}

/// A number field over `value` in `range`, named `name`.
fn decimal(ui: &mut Ui, name: &Label, value: &mut f64, range: std::ops::RangeInclusive<f64>, enabled: bool, salt: &str) {
    Field::new(name.clone()).id_salt(salt).enabled(enabled).show(ui, |ui, _| {
        let typed = NumberField::new(name.clone(), Bind::given(Some(*value))).range(range.clone()).step(1.0).id_salt("field").show(ui);
        if let Some(Some(next)) = typed.edit.value() {
            *value = next.clamp(*range.start(), *range.end());
        }
    });
}

/// A check box over `value`, labelled `name`.
fn check(ui: &mut Ui, name: &Label, value: &mut bool, enabled: bool, salt: &str) {
    if let Some(&on) = Checkbox::new(Bind::given(*value)).label(name.clone()).enabled(enabled).id_salt(salt).show(ui).events.value() {
        *value = on;
    }
}

/// Shows the window over `window`. `None` while it stays open.
pub(super) fn show_window(
    ui: &mut Ui,
    window: &mut SaveWindow,
    view: &SaveView<'_>,
    words: &SaveImagesWords,
    common: &CommonWords,
) -> Option<SaveOutcome> {
    let format_ok = view.formats.contains(&window.draft.format);
    let ready = format_ok && window.draft.problem_for(view.format_options).is_none() && !view.running;
    let buttons =
        [FooterButton::new(words.save.clone(), DialogRole::Accept).enabled(ready), FooterButton::new(common.cancel.clone(), DialogRole::Cancel)];
    let mut open = true;
    let mut choose_folder = false;
    let before = window.draft.clone();
    let mut preset_picked = false;
    let shown = Dialog::new(words.title.clone()).opened(Bind::bound(&mut open)).buttons(buttons).show(ui, |ui, _| {
        let draft = &mut window.draft;
        Stack::new().scroll(Scroll::vertical()).show(ui, |ui, _| {
            preset_picked = preset_row(ui, draft, view, words);
            Section::new(words.destination.clone()).initially_open(true).show(ui, |ui, _| {
                choose(
                    ui,
                    &words.destination,
                    &mut draft.destination,
                    &[(SaveDestination::SameLocation, words.same_location.clone()), (SaveDestination::NewLocation, words.new_location.clone())],
                    "destination",
                );
                if draft.destination == SaveDestination::NewLocation {
                    Row::new().show(ui, |ui, _| {
                        if clicked(&Button::new(words.select_folder.clone()).id_salt("select-folder").show(ui)) {
                            choose_folder = true;
                        }
                        let folder = if draft.folder.is_empty() { words.no_folder.clone() } else { Label::from(draft.folder.clone()) };
                        Text::new(folder).role(TypeRole::Caption).show(ui);
                    });
                }
            });
            Section::new(words.file_naming.clone()).initially_open(true).show(ui, |ui, _| naming_rows(ui, draft, view, words));
            Section::new(words.format.clone()).initially_open(true).show(ui, |ui, _| format_rows(ui, draft, view, words));
            Section::new(words.color_space.clone()).initially_open(true).show(ui, |ui, _| color_rows(ui, draft, words));
            Section::new(words.image_sizing.clone()).initially_open(true).show(ui, |ui, _| sizing_rows(ui, draft, words));
            Section::new(words.output_sharpening.clone()).initially_open(true).show(ui, |ui, _| sharpening_rows(ui, draft, words));
        });
    });
    // Any edit but a pick of a preset makes the options the user's own.
    if !preset_picked && window.draft != before {
        window.draft.preset = SavePreset::Custom;
    }
    if choose_folder {
        return Some(SaveOutcome::ChooseFolder);
    }
    match shown.output.closed {
        Some(CloseReason::Enter | CloseReason::Activated) if shown.output.picked.is_none_or(|at| at == 0) && ready => {
            Some(SaveOutcome::Save(window.draft.clone()))
        }
        Some(CloseReason::Enter | CloseReason::Activated) if shown.output.picked.is_none_or(|at| at == 0) => None,
        Some(_) => Some(SaveOutcome::Cancel),
        None if !open => Some(SaveOutcome::Cancel),
        None => None,
    }
}

/// The Preset list; whether a preset was picked this pass.
fn preset_row(ui: &mut Ui, draft: &mut SaveImagesOptions, view: &SaveView<'_>, words: &SaveImagesWords) -> bool {
    /// The list's entries: the presets, then the action that saves a preset, which is not available yet.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    enum Pick {
        Preset(SavePreset),
        SaveAs,
    }
    let format_entry = |preset: SavePreset, label: &Label, format: SaveFormat| {
        let entry = Entry::new(Pick::Preset(preset), label.clone());
        if view.formats.contains(&format) { entry } else { entry.enabled(false).disabled_reason(words.format_missing.clone()) }
    };
    let entries = vec![
        Entry::new(Pick::Preset(SavePreset::Custom), words.preset_custom.clone()),
        Entry::new(Pick::SaveAs, words.preset_save_as.clone()).enabled(false).disabled_reason(words.preset_save_as_note.clone()),
        format_entry(SavePreset::SaveAsDng, &words.save_as_dng, SaveFormat::Dng),
        format_entry(SavePreset::SaveAsJpeg, &words.save_as_jpeg, SaveFormat::Jpeg),
    ];
    match Select::new(words.preset.clone(), Bind::given(Pick::Preset(draft.preset)), &entries).id_salt("preset").show(ui).value() {
        Some(Pick::Preset(preset)) => {
            *draft = draft.clone().with_preset(*preset);
            true
        }
        _ => false,
    }
}

/// File Naming: the Example line, the four name parts, Begin Numbering and File Extension.
fn naming_rows(ui: &mut Ui, draft: &mut SaveImagesOptions, view: &SaveView<'_>, words: &SaveImagesWords) {
    let sample = NameInput::new("IMG_0001.CR3");
    let example = draft.example(view.first.unwrap_or(&sample));
    Field::new(words.example.clone()).value(example.clone()).id_salt("example").show(ui, |ui, _| {
        Text::new(Label::from(example.clone())).show(ui);
    });
    draft.parts.resize(NAME_PARTS, None);
    let entries = part_entries(words);
    for (at, part) in draft.parts.iter_mut().enumerate().take(NAME_PARTS) {
        let n = (at + 1).to_string();
        let name = Label::from(words.name_part.fill(&[("n", n.as_str())]));
        Row::new().id_salt(("name-part", at)).show(ui, |ui, _| {
            let kind = kind_of(part.as_ref());
            if let Some(picked) = Select::new(name.clone(), Bind::given(kind.clone()), &entries).id_salt("kind").show(ui).value()
                && *picked != kind
            {
                *part = match picked {
                    PartKind::None => None,
                    PartKind::Text => Some(NamePart::Text(String::new())),
                    PartKind::Token(token) => Some(token.clone()),
                };
            }
            if let Some(NamePart::Text(text)) = part.as_mut() {
                let label = Label::from(words.name_text.fill(&[("n", n.as_str())]));
                TextField::new(label, Bind::bound(text)).id_salt("text").show(ui);
            }
        });
    }
    let numbers = draft.numbers();
    whole(ui, &words.begin, &mut draft.begin, 0.0..=999_999.0, numbers, "begin");
    if let Some(text) = draft.begin_text() {
        Text::new(Label::from(words.begin_shown.fill(&[("text", text.as_str())]))).role(TypeRole::Caption).show(ui);
    }
    let ext = draft.format.extension();
    choose(
        ui,
        &words.file_extension,
        &mut draft.extension,
        &[(ExtensionCase::Lower, Label::from(format!(".{ext}"))), (ExtensionCase::Upper, Label::from(format!(".{}", ext.to_ascii_uppercase())))],
        "extension",
    );
}

/// Format: the list (formats without a writer disabled, with the reason), the JPEG options and, where the app's writer
/// reads them, the TIFF options.
fn format_rows(ui: &mut Ui, draft: &mut SaveImagesOptions, view: &SaveView<'_>, words: &SaveImagesWords) {
    let entries: Vec<Entry<SaveFormat>> = SaveFormat::ALL
        .iter()
        .map(|format| {
            let entry = Entry::new(*format, format_word(words, *format));
            if view.formats.contains(format) { entry } else { entry.enabled(false).disabled_reason(words.format_missing.clone()) }
        })
        .collect();
    if let Some(picked) = Select::new(words.format.clone(), Bind::given(draft.format), &entries).id_salt("format").show(ui).value() {
        draft.format = *picked;
    }
    if draft.format != SaveFormat::Jpeg {
        if draft.format == SaveFormat::Tiff && view.format_options.contains(&SaveFormat::Tiff) {
            tiff_rows(ui, draft, words);
        }
        return;
    }
    let metadata: Vec<(SaveMetadata, Label)> = SaveMetadata::ALL
        .iter()
        .map(|choice| {
            let label = match choice {
                SaveMetadata::CopyrightOnly => &words.metadata_copyright,
                SaveMetadata::CopyrightAndContact => &words.metadata_contact,
                SaveMetadata::AllExceptDevelopSettings => &words.metadata_no_develop,
                SaveMetadata::AllExceptCameraAndDevelop => &words.metadata_no_camera,
                _ => &words.metadata_all,
            };
            (*choice, label.clone())
        })
        .collect();
    let entries: Vec<Entry<SaveMetadata>> =
        metadata.iter().map(|(value, label)| Entry::new(*value, label.clone()).enabled(false).disabled_reason(words.metadata_note.clone())).collect();
    Select::new(words.metadata.clone(), Bind::given(draft.metadata), &entries).id_salt("metadata").enabled(false).show(ui);
    check(ui, &words.remove_location, &mut draft.remove_location, false, "remove-location");
    Text::new(words.metadata_note.clone()).role(TypeRole::Caption).show(ui);
    Row::new().id_salt("quality").show(ui, |ui, _| {
        let mut quality = u32::from(draft.quality);
        whole(ui, &words.quality, &mut quality, 0.0..=f64::from(MAX_QUALITY), true, "quality");
        draft.quality = u8::try_from(quality.min(u32::from(MAX_QUALITY))).unwrap_or(MAX_QUALITY);
        let bands: Vec<Entry<QualityBand>> = QualityBand::ALL
            .iter()
            .map(|band| {
                let label = match band {
                    QualityBand::Low => &words.band_low,
                    QualityBand::Medium => &words.band_medium,
                    QualityBand::High => &words.band_high,
                    QualityBand::Maximum => &words.band_maximum,
                };
                Entry::new(*band, label.clone())
            })
            .collect();
        if let Some(band) =
            Select::new(words.quality_band.clone(), Bind::given(QualityBand::of(draft.quality)), &bands).id_salt("band").show(ui).value()
        {
            draft.quality = band.quality();
        }
    });
    Row::new().id_salt("limit").show(ui, |ui, _| {
        check(ui, &words.limit_size, &mut draft.limit_size, true, "limit-size");
        whole(ui, &words.limit_kb, &mut draft.limit_kb, 1.0..=1_000_000.0, draft.limit_size, "limit-kb");
    });
}

/// The TIFF options: Compression, under its name, and Save Transparency. Save Transparency is listed so the window
/// reads as the reference's, but greyed, as it is there for a photo without empty areas: nothing in RAW Develop leaves
/// any yet (its Geometry section, photocraft#27267, and a crop past the picture, photocraft#28606, will), and the
/// option comes with what fills them (photocraft#28654).
fn tiff_rows(ui: &mut Ui, draft: &mut SaveImagesOptions, words: &SaveImagesWords) {
    let compressions = [
        Entry::new(TiffCompression::None, words.compression_none.clone()),
        Entry::new(TiffCompression::Lzw, words.compression_lzw.clone()),
        Entry::new(TiffCompression::Zip, words.compression_zip.clone()),
    ];
    // Bound to the draft, so Escape in the open list gives back the compression it opened with.
    Field::new(words.tiff_compression.clone()).id_salt("tiff-compression").show(ui, |ui, _| {
        Select::new(words.tiff_compression.clone(), Bind::bound(&mut draft.tiff_compression), &compressions).id_salt("list").show(ui);
    });
    Row::new().id_salt("tiff-transparency").show(ui, |ui, _| {
        Checkbox::new(Bind::given(false))
            .label(words.tiff_transparency.clone())
            .enabled(false)
            .description(words.tiff_transparency_note.as_str().to_owned())
            .id_salt("box")
            .show(ui);
        Text::new(words.tiff_transparency_note.clone()).role(TypeRole::Caption).show(ui);
    });
}

/// Color Space: Space, Depth (off for an 8-bit format) and Intent.
fn color_rows(ui: &mut Ui, draft: &mut SaveImagesOptions, words: &SaveImagesWords) {
    let spaces: Vec<(SaveSpace, Label)> = SaveSpace::ALL
        .iter()
        .map(|space| {
            let label = match space {
                SaveSpace::AdobeRgb => &words.space_adobe,
                SaveSpace::DisplayP3 => &words.space_p3,
                SaveSpace::ProPhoto => &words.space_prophoto,
                _ => &words.space_srgb,
            };
            (*space, label.clone())
        })
        .collect();
    choose(ui, &words.space, &mut draft.space, &spaces, "space");
    let eight = draft.format.eight_bit_only();
    let mut depth = draft.bits();
    let entries = [Entry::new(SaveDepth::Bits8, words.depth_8.clone()), Entry::new(SaveDepth::Bits16, words.depth_16.clone())];
    if let Some(picked) = Select::new(words.depth.clone(), Bind::given(depth), &entries).id_salt("depth").enabled(!eight).show(ui).value() {
        depth = *picked;
    }
    if eight {
        Text::new(words.depth_note.clone()).role(TypeRole::Caption).show(ui);
    } else {
        draft.depth = depth;
    }
    let intents: Vec<(SaveIntent, Label)> = SaveIntent::ALL
        .iter()
        .map(|intent| {
            let label = match intent {
                SaveIntent::Perceptual => &words.intent_perceptual,
                SaveIntent::Relative => &words.intent_relative,
                SaveIntent::Saturation => &words.intent_saturation,
                SaveIntent::Absolute => &words.intent_absolute,
            };
            (*intent, label.clone())
        })
        .collect();
    choose(ui, &words.intent, &mut draft.intent, &intents, "intent");
}

/// Image Sizing: Resize to Fit, the fit and its sizes, Don't Enlarge and Resolution.
fn sizing_rows(ui: &mut Ui, draft: &mut SaveImagesOptions, words: &SaveImagesWords) {
    let fits: Vec<(SaveFit, Label)> = SaveFit::ALL
        .iter()
        .map(|fit| {
            let label = match fit {
                SaveFit::WidthHeight => &words.fit_width_height,
                SaveFit::Dimensions => &words.fit_dimensions,
                SaveFit::LongSide => &words.fit_long,
                SaveFit::ShortSide => &words.fit_short,
                SaveFit::Megapixels => &words.fit_megapixels,
                _ => &words.fit_percentage,
            };
            (*fit, label.clone())
        })
        .collect();
    Row::new().id_salt("resize").show(ui, |ui, _| {
        check(ui, &words.resize, &mut draft.resize, true, "resize");
        choose(ui, &words.fit, &mut draft.fit, &fits, "fit");
    });
    let on = draft.resize;
    match draft.fit {
        SaveFit::WidthHeight | SaveFit::Dimensions => {
            Row::new().id_salt("box").show(ui, |ui, _| {
                whole(ui, &words.width, &mut draft.width, 1.0..=65_535.0, on, "width");
                whole(ui, &words.height, &mut draft.height, 1.0..=65_535.0, on, "height");
            });
        }
        SaveFit::LongSide | SaveFit::ShortSide => whole(ui, &words.side, &mut draft.side, 1.0..=65_535.0, on, "side"),
        SaveFit::Megapixels => decimal(ui, &words.megapixels, &mut draft.megapixels, 0.1..=1000.0, on, "megapixels"),
        _ => decimal(ui, &words.percent, &mut draft.percent, 1.0..=1000.0, on, "percent"),
    }
    check(ui, &words.dont_enlarge, &mut draft.dont_enlarge, on, "dont-enlarge");
    whole(ui, &words.resolution, &mut draft.resolution, 1.0..=999.0, true, "resolution");
}

/// Output Sharpening: Sharpen For and Amount.
fn sharpening_rows(ui: &mut Ui, draft: &mut SaveImagesOptions, words: &SaveImagesWords) {
    Row::new().id_salt("sharpen").show(ui, |ui, _| {
        check(ui, &words.sharpen_for, &mut draft.sharpen, true, "sharpen");
        let media = [
            (SharpenFor::Screen, words.sharpen_screen.clone()),
            (SharpenFor::MattePaper, words.sharpen_matte.clone()),
            (SharpenFor::GlossyPaper, words.sharpen_glossy.clone()),
        ];
        choose(ui, &words.sharpen_for, &mut draft.sharpen_for, &media, "medium");
    });
    let amounts = [
        (SharpenAmount::Low, words.amount_low.clone()),
        (SharpenAmount::Standard, words.amount_standard.clone()),
        (SharpenAmount::High, words.amount_high.clone()),
    ];
    choose(ui, &words.amount, &mut draft.amount, &amounts, "amount");
}

/// The Save Image submenu of the filmstrip's right-click menu: Save Image…, Save as DNG and Save as JPEG.
pub(super) fn menu_rows(ui: &mut Ui, words: &SaveImagesWords) {
    Menu::submenu_row(ui, words.save_image.clone(), |ui, _| {
        for command in [RawDevelopCommands::SaveImages, RawDevelopCommands::SaveAsDng, RawDevelopCommands::SaveAsJpeg] {
            MenuItem::command(command).show(ui);
        }
    });
}

/// The Save Images button beside the "…", enabled when `enabled`: whether it was pressed.
pub(super) fn save_button(ui: &mut Ui, words: &SaveImagesWords, enabled: bool) -> bool {
    let button = IconButton::new(IconId::new("save"))
        .label(words.save_images.clone())
        .tooltip(words.save_images.clone())
        .enabled(enabled)
        .id_salt("save-images")
        .show(ui);
    clicked(&button)
}

/// The running save's row: its progress bar, how many files are saved and Stop Saving. Whether Stop Saving was pressed.
pub(super) fn progress_row(ui: &mut Ui, progress: super::SaveProgress, words: &SaveImagesWords) -> bool {
    let mut stop = false;
    Row::new().id_salt("save-progress").show(ui, |ui, _| {
        Progress::new(progress.fraction()).label(words.progress.clone()).show(ui);
        let text = words.saving.fill(&[("k", progress.done.to_string().as_str()), ("count", progress.count.to_string().as_str())]);
        Text::new(Label::from(text)).role(TypeRole::Caption).show(ui);
        stop = clicked(&Button::new(words.stop.clone()).id_salt("stop-saving").show(ui));
    });
    stop
}
