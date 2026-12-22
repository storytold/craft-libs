//! The seven sections of Save PDF and the rows they share.

use super::host::{HostGate, PdfExportHost, PdfExportPart, RowState};
use super::words::PdfExportWords;
use super::{PdfExportMode, PdfSection, PresetDraft};
use crate::buttons::Button;
use crate::choice::{Checkbox, Radio, RadioGroup};
use crate::contract::{Bind, Entry, Politeness, Props, Show as _, ShowContainer as _, TooltipSpec, clicked};
use crate::display::{Shade, Text};
use crate::form::{Field, FieldGroup};
use crate::layout_components::{Row, Stack};
use crate::notices::{Notice, NoticeLayout};
use crate::pickers::Select;
use crate::runtime::env::{Label, LengthUnits, UnitKind, Units};
use crate::sections::{HeaderStrength, Section};
use crate::style::TypeRole;
use crate::text::{LinkMode, LinkedFields, NumberField, TextField};
use craft_behavior::Mixed;
use craft_pdf::settings::{
    Choice, ColorConversion, Compatibility, DOCUMENT_CMYK, Downsample, Encryption, ImageCodec, ImageCompression, PdfSettings, ProfileInclusion,
    Standard,
};
use craft_theme::variant::Tone;
use egui::{AsIdSalt, Ui};
use std::ops::RangeInclusive;

/// Trim mark weights the Trim mark weight list offers, in points.
const WEIGHTS: [f64; 3] = [0.125, 0.25, 0.5];

/// The longest length the bleed and the mark offset take, in points.
const MAX_LENGTH: f64 = 72.0;
/// The range of a resolution, in pixels per inch.
const PPI: RangeInclusive<f64> = 9.0..=2400.0;
/// The range of the font subset threshold, in percent.
const PERCENT: RangeInclusive<f64> = 0.0..=100.0;

/// The settings of the four bleed sides, which one row edits.
pub(super) const SIDES: [&str; 4] = ["bleed.top", "bleed.bottom", "bleed.left", "bleed.right"];

/// The flattener preset the None row sets, in a dialog that offers one
/// ([`PdfExportDialog::flattener_none`](super::PdfExportDialog::flattener_none)).
pub const NO_FLATTENER: &str = "None";

/// The artboards to write: all, or the typed range ("1-3, 5").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ArtboardChoice {
    /// Only the typed range is written.
    pub range_only: bool,
    /// The typed range ("1-3, 5").
    pub range: String,
}

/// The two check boxes that turn a password on. A password that is set keeps its box checked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PasswordSwitches {
    /// The check box of the open password.
    pub open: bool,
    /// The check box of the permissions password.
    pub permissions: bool,
}

/// The buttons of the sections that were pressed in this pass.
pub(super) struct SectionPresses {
    /// Custom… beside the flattener preset.
    pub custom: bool,
    /// Save Summary… at the top of the Summary.
    pub save_summary: bool,
}

/// What the sections read and edit in one pass.
pub(super) struct Sections<'a> {
    pub words: &'a PdfExportWords,
    pub units: &'a Units,
    /// The unit lengths in points are shown in.
    pub length: UnitKind,
    /// The colour profiles the app knows, for Destination and Output intent profile.
    pub profiles: &'a [String],
    /// The names of the saved flattener presets.
    pub flatteners: &'a [String],
    /// The document's bleed in points: top, bottom, left, right.
    pub document_bleed: [f64; 4],
    pub work: &'a mut PdfSettings,
    pub artboards: &'a mut ArtboardChoice,
    pub switches: &'a mut PasswordSwitches,
    /// Whether the four bleed sides move together.
    pub bleed_linked: &'a mut bool,
    /// Why the typed artboard range is refused, already worded.
    pub range_error: Option<&'a str>,
    /// The warnings of the Summary, already worded.
    pub warnings: &'a [String],
    /// The options that differ from the chosen preset, already worded.
    pub changed: &'a [String],
    /// The chosen preset's name as shown.
    pub preset_name: &'a Label,
    pub mode: PdfExportMode,
    /// A custom flattener preset is in effect: the select shows it as "[Custom]".
    pub custom_flattener: bool,
    pub pressed: &'a mut SectionPresses,
    /// The name and description a preset editor edits; its Description box stands in place of Artboards.
    pub draft: Option<&'a mut PresetDraft>,
    /// The artboards are the art bounds: General has no Artboards group.
    pub art_bounds: bool,
    /// The app's rows and its say over the dialog's.
    pub host: &'a mut dyn PdfExportHost,
    /// The app's own settings the Summary shows.
    pub setting_lines: &'a [(Label, String)],
    /// The flattener select has a None row.
    pub flattener_none: bool,
    /// Profile inclusion offers all RGB and tagged CMYK profiles.
    pub rgb_and_tagged_cmyk: bool,
}

impl Sections<'_> {
    pub(super) fn show(&mut self, ui: &mut Ui, section: PdfSection) {
        // Every group of the section lines its controls up at one edge.
        FieldGroup::new(section.title(self.words).clone()).show(ui, |ui, _| {
            self.host.before(ui, section, self.work);
            match section {
                PdfSection::General => self.general(ui),
                PdfSection::Compression => self.compression(ui),
                PdfSection::Marks if self.host.replaces(PdfExportPart::Marks) => self.host.replacement(ui, PdfExportPart::Marks, self.work),
                PdfSection::Marks => self.marks_and_bleeds(ui),
                PdfSection::Output => self.output(ui),
                PdfSection::Advanced => self.advanced(ui),
                PdfSection::Security => self.security(ui),
                PdfSection::Summary => self.summary(ui),
            }
            self.host.after(ui, section, self.work);
        });
    }

    fn general(&mut self, ui: &mut Ui) {
        let words = self.words;
        let plain = enabled(self.work, "preserveEditing");
        let layers = enabled(self.work, "createLayers");
        let long_pages = enabled(self.work, "longPagesInPoints");
        let gate = HostGate::new(&*self.host, self.work);
        let work = &mut *self.work;
        group(ui, "options", &words.options, |ui| {
            flag(ui, "preserve", &words.preserve_editing, &mut work.preserve_editing, gate.row("preserveEditing", plain));
            flag(ui, "thumbnails", &words.thumbnails, &mut work.thumbnails, gate.row("thumbnails", true));
            flag(ui, "fast", &words.fast_web_view, &mut work.fast_web_view, gate.row("fastWebView", true));
            flag(ui, "view", &words.view_after_saving, &mut work.view_after_saving, gate.row("viewAfterSaving", true));
            flag(ui, "layers", &words.create_layers, &mut work.create_layers, gate.row("createLayers", layers));
            flag(ui, "nonprinting", &words.include_non_printing, &mut work.include_non_printing, gate.row("includeNonPrinting", true));
            flag(ui, "longPages", &words.long_pages, &mut work.long_pages_in_points, gate.row("longPagesInPoints", long_pages));
        });
        if let Some(draft) = self.draft.as_deref_mut() {
            group(ui, "description", &words.description, |ui| {
                let typed = TextField::new(words.description.clone(), Bind::given(draft.description.clone())).lines(4).show(ui);
                if let Some(text) = typed.value().cloned() {
                    draft.description = text;
                }
            });
            return;
        }
        if self.art_bounds {
            return;
        }
        if self.host.replaces(PdfExportPart::Artboards) {
            self.host.replacement(ui, PdfExportPart::Artboards, self.work);
            return;
        }
        let artboards = &mut *self.artboards;
        let range_error = self.range_error;
        group(ui, "artboards", &words.artboards, |ui| {
            let chosen = RadioGroup::new(words.artboards.clone(), Bind::given(!artboards.range_only)).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    Radio::new(true).label(words.all.clone()).show(ui);
                    Radio::new(false).label(words.range.clone()).show(ui);
                });
            });
            if let Some(all) = chosen.output.value().cloned() {
                artboards.range_only = !all;
            }
            field(ui, "range", &words.range, artboards.range_only, |ui| {
                let typed = TextField::new(words.range.clone(), Bind::given(artboards.range.clone()))
                    .placeholder(words.range_hint.clone())
                    .enabled(artboards.range_only)
                    .show(ui);
                if let Some(text) = typed.value().cloned() {
                    artboards.range = text;
                }
            });
            if let Some(message) = range_error.filter(|_| artboards.range_only) {
                Notice::new(Tone::Bad, Label::from(message.to_owned())).layout(NoticeLayout::Inline).show(ui);
            }
        });
    }

    fn compression(&mut self, ui: &mut Ui) {
        let words = self.words;
        let gate = HostGate::new(&*self.host, self.work);
        let compression = &mut self.work.compression;
        for (id, title, image) in [("color", &words.color_images, &mut compression.color), ("gray", &words.gray_images, &mut compression.gray)] {
            let rows = ImageGate { gate: &gate, kind: id };
            group(ui, id, title, |ui| image_rows(ui, words, image, &rows));
        }
        let mono = &mut compression.mono;
        let rows = ImageGate { gate: &gate, kind: "mono" };
        group(ui, "mono", &words.mono_images, |ui| {
            resample_rows(ui, words, &mut mono.downsample, &mut mono.ppi, &mut mono.above_ppi, &rows);
            pick(ui, "codec", "monoCodec", &words.compression, words, &mut mono.compression, rows.row("compression", true));
        });
        let compress_text = &mut compression.compress_text;
        group(ui, "text", &words.compress_text, |ui| {
            flag(ui, "compress", &words.compress_text, compress_text, gate.row("compression.compressText", true));
        });
    }

    fn marks_and_bleeds(&mut self, ui: &mut Ui) {
        let (words, units, length) = (self.words, self.units, self.length);
        let gate = HostGate::new(&*self.host, self.work);
        let marks = &mut self.work.marks;
        group(ui, "marks", &words.marks, |ui| {
            let states = ["marks.trim", "marks.registration", "marks.colorBars", "marks.pageInfo"].map(|path| gate.row(path, true));
            let mut values = [&mut marks.trim, &mut marks.registration, &mut marks.color_bars, &mut marks.page_info];
            // The box stands for the marks that take input, or for all four while the app disables them all.
            let all_off = states.iter().all(|state| !state.enabled);
            let covered = states.each_ref().map(|state| state.enabled || all_off);
            let covers = covered.iter().filter(|covered| **covered).count();
            let count = values.iter().zip(covered).filter(|(value, covered)| *covered && ***value).count();
            let all = match count {
                0 => Mixed::Same(false),
                count if count == covers => Mixed::Same(true),
                _ => Mixed::Mixed,
            };
            let all_state = RowState { enabled: !all_off, reason: states.first().and_then(|state| state.reason.clone()).filter(|_| all_off) };
            let all_marks = stated(Checkbox::new(Bind::given(all)).label(words.all_marks.clone()).id_salt("all"), &all_state).show(ui);
            if let Some(on) = all_marks.value().cloned() {
                for (value, _) in values.iter_mut().zip(covered).filter(|(_, covered)| *covered) {
                    **value = on;
                }
            }
            let [trim, registration, bars, info] = states;
            flag(ui, "trim", &words.trim_marks, &mut marks.trim, trim);
            flag(ui, "registration", &words.registration_marks, &mut marks.registration, registration);
            flag(ui, "bars", &words.color_bars, &mut marks.color_bars, bars);
            flag(ui, "info", &words.page_information, &mut marks.page_info, info);
            pick(ui, "kind", "markKind", &words.mark_type, words, &mut marks.kind, gate.row("marks.kind", true));
            let mut weights: Vec<f64> = WEIGHTS.to_vec();
            if !weights.iter().any(|weight| (weight - marks.weight).abs() < f64::EPSILON) {
                weights.push(marks.weight);
            }
            let entries: Vec<Entry<usize>> =
                weights.iter().enumerate().map(|(at, weight)| Entry::new(at, Label::from(units.show(UnitKind::Points, *weight)))).collect();
            let current = weights.iter().position(|weight| (weight - marks.weight).abs() < f64::EPSILON).unwrap_or_default();
            field(ui, "weight", &words.mark_weight, gate.row("marks.weight", true), |ui| {
                let chosen = Select::new(words.mark_weight.clone(), Bind::given(current), &entries).show(ui);
                if let Some(at) = chosen.value().cloned().and_then(|at| weights.get(at).copied()) {
                    marks.weight = at;
                }
            });
            length_row(ui, "offset", &words.mark_offset, &mut marks.offset, length, gate.row("marks.offset", true));
        });
        let bleed = &mut self.work.bleed;
        let document = self.document_bleed;
        let linked = &mut *self.bleed_linked;
        // A unit that needs the document's resolution shows in points.
        let shown_unit = if length.per_inch(UnitKind::POINTS_PER_INCH).is_some() { length } else { UnitKind::Points };
        group(ui, "bleeds", &words.bleeds, |ui| {
            flag(ui, "document", &words.use_document_bleed, &mut bleed.use_document, gate.row("bleed.useDocument", true));
            // With the document's bleed the fields show it.
            let use_document = bleed.use_document;
            let shown = if use_document { document } else { bleed.values() };
            // One control edits the four sides, so the app's reason for one of them turns it off.
            let refused = SIDES.iter().map(|path| gate.row(path, !use_document)).find(|state| state.reason.is_some());
            let state = refused.unwrap_or_else(|| RowState::from(!use_document));
            let fields =
                LinkedFields::<4>::new(words.bleeds.clone(), Bind::given(shown.map(|points| Mixed::Same(Some(points)))), Bind::bound(&mut *linked))
                    .mode(LinkMode::Equal)
                    .captions([&words.top, &words.bottom, &words.left, &words.right].map(Clone::clone))
                    .range(0.0..=MAX_LENGTH)
                    .lengths(LengthUnits::new(UnitKind::Points, shown_unit, UnitKind::POINTS_PER_INCH));
            let sides = stated(fields, &state).show(ui);
            if let Some([Mixed::Same(Some(top)), Mixed::Same(Some(bottom)), Mixed::Same(Some(left)), Mixed::Same(Some(right))]) =
                sides.edit.value().copied()
                && state.enabled
            {
                (bleed.top, bleed.bottom, bleed.left, bleed.right) = (top, bottom, left, right);
            }
        });
    }

    fn output(&mut self, ui: &mut Ui) {
        let (words, profiles) = (self.words, self.profiles);
        let standard = self.work.standard;
        let profiles_on = enabled(self.work, "output.profiles");
        let rgb_and_tagged_cmyk = self.rgb_and_tagged_cmyk;
        let gate = HostGate::new(&*self.host, self.work);
        let work = &mut *self.work;
        let cmyk_only = standard.cmyk_only();
        group(ui, "color", &words.color, |ui| {
            let conversion = gate.row("output.conversion", true);
            pick(ui, "conversion", "colorConversion", &words.color_conversion, words, &mut work.output.conversion, conversion);
            let converting = enabled(work, "output.destination");
            let output = &mut work.output;
            let mut destinations = vec![(String::new(), words.document_profile.clone()), (DOCUMENT_CMYK.to_owned(), Label::from(DOCUMENT_CMYK))];
            destinations.extend(profiles.iter().map(|name| (name.clone(), Label::from(name.clone()))));
            name_row(ui, "destination", &words.destination, &mut output.destination, destinations, gate.row("output.destination", converting));
            // A standard decides whether colours are tagged.
            profiles_row(ui, words, &mut output.profiles, rgb_and_tagged_cmyk, gate.row("output.profiles", profiles_on));
            if cmyk_only {
                note(ui, &words.note_cmyk_only);
            } else if standard != Standard::None {
                note(ui, &words.note_tagged);
            }
        });
        let own = enabled(work, "output.outputIntent");
        let blank = if standard.is_pdfx() { &words.cmyk_in_effect } else { &words.no_profile };
        group(ui, "intent", &words.output_intent, |ui| {
            let output = &mut work.output;
            let mut intents = vec![(String::new(), blank.clone())];
            intents.extend(profiles.iter().map(|name| (name.clone(), Label::from(name.clone()))));
            name_row(ui, "profile", &words.intent_profile, &mut output.output_intent, intents, gate.row("output.outputIntent", own));
            text_row(ui, "condition", &words.output_condition, &mut output.output_condition, gate.row("output.outputCondition", own));
            text_row(ui, "conditionId", &words.condition_identifier, &mut output.output_condition_id, gate.row("output.outputConditionId", own));
            text_row(ui, "registry", &words.registry_name, &mut output.registry, gate.row("output.registry", own));
            flag(ui, "trapped", &words.trapped, &mut output.trapped, gate.row("output.trapped", own));
            if !own {
                note(ui, &words.note_pdfa_intent);
            }
        });
    }

    fn advanced(&mut self, ui: &mut Ui) {
        let (words, flatteners, custom_flattener, flattener_none) = (self.words, self.flatteners, self.custom_flattener, self.flattener_none);
        let editor = self.mode == PdfExportMode::PresetEditor;
        let pressed = &mut *self.pressed;
        let flat = enabled(self.work, "flattenerPreset");
        let subset_on = enabled(self.work, "advanced.fontSubsetPercent");
        let gate = HostGate::new(&*self.host, self.work);
        let work = &mut *self.work;
        group(ui, "fonts", &words.fonts, |ui| {
            let advanced = &mut work.advanced;
            field(ui, "subset", &words.subset_below, gate.row("advanced.fontSubsetPercent", subset_on), |ui| {
                Row::new().show(ui, |ui, _| {
                    let subset = &mut advanced.font_subset_percent;
                    number(ui, &words.subset_below, subset, UnitKind::Percent, &PERCENT);
                    note(ui, &words.of_characters);
                });
            });
            flag(ui, "outline", &words.outline_text, &mut advanced.outline_text, gate.row("advanced.outlineText", true));
        });
        group(ui, "overprint", &words.overprint_flattener, |ui| {
            pick(ui, "overprint", "overprint", &words.overprint, words, &mut work.advanced.overprint, gate.row("advanced.overprint", true));
            let mut presets = vec![
                ("High Resolution".to_owned(), words.flatten_high.clone()),
                ("Medium Resolution".to_owned(), words.flatten_medium.clone()),
                ("Low Resolution".to_owned(), words.flatten_low.clone()),
            ];
            // The None row takes the place of a saved preset of its name.
            let is_none = |name: &str| flattener_none && name.eq_ignore_ascii_case(NO_FLATTENER);
            presets.extend(flatteners.iter().filter(|name| !is_none(name)).map(|name| (name.clone(), Label::from(name.clone()))));
            // The empty name and the ids `high`, `medium` and `low` name the built-in presets.
            let built_in = ["high", "medium", "low"];
            let mut current = match work.flattener_preset.trim() {
                _ if custom_flattener => words.custom_flattener.as_str().to_owned(),
                "" => "High Resolution".to_owned(),
                name if is_none(name) => NO_FLATTENER.to_owned(),
                id if built_in.iter().any(|name| name.eq_ignore_ascii_case(id)) => {
                    let at = built_in.iter().position(|name| name.eq_ignore_ascii_case(id)).unwrap_or_default();
                    presets.get(at).map(|(name, _)| name.clone()).unwrap_or_default()
                }
                name => name.to_owned(),
            };
            if flattener_none {
                presets.insert(0, (NO_FLATTENER.to_owned(), words.none.clone()));
            }
            let before = current.clone();
            let state = gate.row("flattenerPreset", flat);
            Row::new().show(ui, |ui, _| {
                name_row(ui, "flattener", &words.flattener_preset, &mut current, presets.clone(), state.clone());
                if !editor && clicked(&stated(Button::new(words.custom.clone()).id_salt("custom"), &state).show(ui)) {
                    pressed.custom = true;
                }
            });
            if current != before {
                work.flattener_preset = current;
            }
            if flat {
                note(ui, &words.note_flatten);
            }
        });
    }

    fn security(&mut self, ui: &mut Ui) {
        let words = self.words;
        let plain = self.work.standard == Standard::None;
        let compatibility = self.work.compatibility;
        let plaintext_rule = enabled(self.work, "security.plaintextMetadata");
        let gate = HostGate::new(&*self.host, self.work);
        let security = &mut self.work.security;
        let switches = &mut *self.switches;
        let mut open = false;
        let mut restrict = false;
        if !plain {
            note(ui, &words.note_standard_password);
        }
        group(ui, "open", &words.open_password_heading, |ui| {
            let (path, password) = ("security.openPassword", &mut security.open_password);
            open = password_switch(ui, "require", &words.require_open_password, &mut switches.open, password, gate.row(path, plain));
            password_row(ui, "open-password", &words.open_password, password, gate.row(path, open));
        });
        group(ui, "permissions", &words.permissions, |ui| {
            let (path, password) = ("security.permissionsPassword", &mut security.permissions_password);
            restrict = password_switch(ui, "restrict", &words.restrict_permissions, &mut switches.permissions, password, gate.row(path, plain));
            password_row(ui, "permissions-password", &words.permissions_password, password, gate.row(path, restrict));
            pick(ui, "printing", "printing", &words.printing_allowed, words, &mut security.printing, gate.row("security.printing", restrict));
            pick(ui, "changes", "changes", &words.changes_allowed, words, &mut security.changes, gate.row("security.changes", restrict));
            flag(ui, "copy", &words.allow_copy, &mut security.copy, gate.row("security.copy", restrict));
            // What can be copied can be read out.
            let mut reader = security.screen_reader || security.copy;
            flag(ui, "reader", &words.allow_reader, &mut reader, gate.row("security.screenReader", restrict && !security.copy));
            if !security.copy {
                security.screen_reader = reader;
            }
            let plaintext_ok = gate.row("security.plaintextMetadata", (open || restrict) && plaintext_rule);
            flag(ui, "plaintext", &words.plaintext_metadata, &mut security.plaintext_metadata, plaintext_ok);
            let name = Encryption::for_compatibility(compatibility).label();
            note_text(ui, words.encryption_note.fill(&[("name", name)]));
        });
        // craft-pdf decides when the encryption is weak; the Summary lists the same warning. It is decided after
        // the password fields above are edited, so it shows or clears in the same frame.
        let weak = self.work.warnings(&()).into_iter().find(|warning| warning.id == "weakKey").map(|warning| words.warning_text(&warning));
        // Beside the passwords, not only in the Summary: it appears as a password is typed, away from the focus.
        if let Some(weak) = weak {
            Notice::new(Tone::Warn, Label::from(weak)).layout(NoticeLayout::Inline).announce(Politeness::Polite).show(ui);
        }
    }

    fn summary(&mut self, ui: &mut Ui) {
        let words = self.words;
        let work = &*self.work;
        let standard = words.choice("standard", work.standard.id(), work.standard.label());
        let compatibility = words.choice("compatibility", work.compatibility.id(), work.compatibility.label());
        let encryption = work.encryption().map_or_else(|| words.no_encryption.clone(), |e| Label::from(e.label()));
        // Above the lists: the host can change its warnings while the button is held down, and their height and the
        // scroll bar they bring must not move it.
        if clicked(&Button::new(words.save_summary.clone()).id_salt("save-summary").show(ui)) {
            self.pressed.save_summary = true;
        }
        group(ui, "summary", &words.options, |ui| {
            value_row(ui, "standard", &words.standard, &standard);
            value_row(ui, "compatibility", &words.compatibility, &compatibility);
            value_row(ui, "encryption", &words.encryption, &encryption);
            for (at, (label, value)) in self.setting_lines.iter().enumerate() {
                value_row(ui, ("host", at), label, &Label::from(value.clone()));
            }
        });
        Section::fixed(words.summary_changes.clone()).strength(HeaderStrength::Caption).id_salt("changes").show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                for line in self.changed {
                    Text::new(Label::from(line.clone())).show(ui);
                }
                if self.changed.is_empty() {
                    note_text(ui, words.summary_matches.fill(&[("preset", self.preset_name.as_str())]));
                }
            });
        });
        Section::fixed(words.summary_warnings.clone()).strength(HeaderStrength::Caption).id_salt("warnings").show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                if self.warnings.is_empty() {
                    note(ui, &words.no_warnings);
                }
                for warning in self.warnings {
                    Text::new(Label::from(warning.clone())).show(ui);
                }
            });
        });
    }
}

/// Whether the to and above rows of an image apply: its downsampling is on.
fn resamples(downsample: Downsample) -> bool {
    downsample != Downsample::None
}

/// Whether the codec has a quality.
fn is_lossy(codec: ImageCodec) -> bool {
    !matches!(codec, ImageCodec::None | ImageCodec::Zip)
}

/// Whether the setting at `path` (a path of `summary::leaves`) can be changed under the other settings: the one place
/// the rows and a host's write ask. A password row's enable also follows the dialog's switches, which are not
/// settings, so those rows keep the switch and ask only for the standard's rule.
pub(super) fn enabled(settings: &PdfSettings, path: &str) -> bool {
    let standard = settings.standard;
    let plain = standard == Standard::None;
    match path {
        "preserveEditing" => plain,
        // PDF layers need PDF 1.5, and PDF/X-1a and PDF/X-3 have none.
        "createLayers" => standard.allows_layers() && settings.compatibility.has_layers(),
        // Only a file without a standard and above PDF 1.4 can carry a page over the limit at all.
        "longPagesInPoints" => plain && !matches!(settings.compatibility, Compatibility::Pdf13 | Compatibility::Pdf14),
        // PDF/X-1a converts to CMYK even without a conversion.
        "output.destination" => settings.output.conversion != ColorConversion::None || standard.cmyk_only(),
        // A standard decides whether colours are tagged.
        "output.profiles" => plain,
        // PDF/A files carry their own output intent; PDF/X files always have one.
        "output.outputIntent" | "output.outputCondition" | "output.outputConditionId" | "output.registry" | "output.trapped" => {
            standard != Standard::PdfA2b
        }
        "advanced.fontSubsetPercent" => !settings.advanced.outline_text,
        // PDF 1.3 files (PDF/X-1a and PDF/X-3 ones too) have no transparency: it is flattened.
        "flattenerPreset" => settings.pdf13(),
        "bleed.top" | "bleed.bottom" | "bleed.left" | "bleed.right" => !settings.bleed.use_document,
        "security.openPassword" | "security.permissionsPassword" | "security.printing" | "security.changes" | "security.copy" => plain,
        // What can be copied can be read out.
        "security.screenReader" => plain && !settings.security.copy,
        "security.plaintextMetadata" => plain && !matches!(settings.compatibility, Compatibility::Pdf13 | Compatibility::Pdf14),
        _ => match path.strip_prefix("compression.").and_then(|rest| rest.split_once('.')) {
            Some((kind, field)) => {
                let compression = &settings.compression;
                let (downsample, codec) = match kind {
                    "color" => (compression.color.downsample, Some(compression.color.compression)),
                    "gray" => (compression.gray.downsample, Some(compression.gray.compression)),
                    "mono" => (compression.mono.downsample, None),
                    _ => return true,
                };
                match field {
                    "ppi" | "abovePpi" => resamples(downsample),
                    "quality" => codec.is_none_or(is_lossy),
                    _ => true,
                }
            }
            None => true,
        },
    }
}

/// The host's say over the rows of one kind of image (`color`, `gray` or `mono`).
struct ImageGate<'a> {
    gate: &'a HostGate<'a>,
    kind: &'static str,
}

impl ImageGate<'_> {
    /// The state of the row for the setting `leaf` (`"ppi"`), which the dialog's own rules leave `enabled`.
    fn row(&self, leaf: &str, enabled: bool) -> RowState {
        self.gate.row(&format!("compression.{}.{leaf}", self.kind), enabled)
    }
}

/// The settings of one kind of image: downsampling, resolution, compression and, for lossy codecs, quality.
fn image_rows(ui: &mut Ui, words: &PdfExportWords, image: &mut ImageCompression, rows: &ImageGate<'_>) {
    resample_rows(ui, words, &mut image.downsample, &mut image.ppi, &mut image.above_ppi, rows);
    pick(ui, "codec", "imageCodec", &words.compression, words, &mut image.compression, rows.row("compression", true));
    let quality = rows.row("quality", is_lossy(image.compression));
    pick(ui, "quality", "jpegQuality", &words.quality, words, &mut image.quality, quality);
}

/// Downsampling, to and above rows of one kind of image.
fn resample_rows(ui: &mut Ui, words: &PdfExportWords, downsample: &mut Downsample, ppi: &mut f64, above: &mut f64, rows: &ImageGate<'_>) {
    pick(ui, "downsample", "downsample", &words.downsampling, words, downsample, rows.row("downsample", true));
    let enabled = resamples(*downsample);
    for (id, leaf, label, value) in [("ppi", "ppi", &words.to, ppi), ("above", "abovePpi", &words.above, above)] {
        number_row(ui, id, label, value, NumberSetup { kind: UnitKind::PixelsPerInch, range: PPI, state: rows.row(leaf, enabled) });
    }
}

/// `control` as its row's `state` has it: greyed while it takes no input, with the host's reason as its description
/// and its tooltip.
fn stated<C: Props>(control: C, state: &RowState) -> C {
    let control = control.enabled(state.enabled);
    match &state.reason {
        Some(reason) => control.description(reason.as_str()).tooltip(TooltipSpec::new(reason.clone()).disabled_text(reason.clone())),
        None => control,
    }
}

/// A titled group of rows: a section under a quiet heading whose body is a field group in the page's label column.
fn group(ui: &mut Ui, id: &'static str, title: &Label, mut rows: impl FnMut(&mut Ui)) {
    Section::fixed(title.clone()).strength(HeaderStrength::Caption).id_salt(id).show(ui, |ui, _| {
        FieldGroup::new(title.clone()).joined(true).show(ui, |ui, _| rows(ui));
    });
}

/// `body` in a field named `label`, greyed while its row takes no input.
pub(super) fn field(ui: &mut Ui, id: impl AsIdSalt, label: &Label, state: impl Into<RowState>, mut body: impl FnMut(&mut Ui)) {
    stated(Field::new(label.clone()).id_salt(id), &state.into()).show(ui, |ui, _| body(ui));
}

/// A muted note under the rows.
fn note(ui: &mut Ui, text: &Label) {
    Text::new(text.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
}

fn note_text(ui: &mut Ui, text: String) {
    Text::new(Label::from(text)).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
}

/// A check box row, greyed while it takes no input.
fn flag(ui: &mut Ui, id: &'static str, label: &Label, value: &mut bool, state: RowState) {
    let shown = stated(Checkbox::new(Bind::given(*value)).label(label.clone()).id_salt(id), &state).show(ui);
    if let Some(on) = shown.value().cloned() {
        *value = on;
    }
}

/// Every choice of `T` with its words.
fn entries<T: Choice + Copy>(kind: &str, words: &PdfExportWords) -> Vec<(T, Label)> {
    T::ALL
        .iter()
        .zip(T::IDS)
        .zip(T::LABELS)
        .map(|((choice, choice_id), choice_label)| (*choice, words.choice(kind, choice_id, choice_label)))
        .collect()
}

/// A list of the choices of `T`, worded through `words`.
fn pick<T: Choice + Copy + PartialEq + Send + Sync>(
    ui: &mut Ui,
    id: &'static str,
    kind: &str,
    label: &Label,
    words: &PdfExportWords,
    value: &mut T,
    state: RowState,
) {
    let entries: Vec<Entry<T>> = entries::<T>(kind, words).into_iter().map(|(choice, text)| Entry::new(choice, text)).collect();
    field(ui, id, label, state, |ui| {
        let chosen = Select::new(label.clone(), Bind::given(*value), &entries).show(ui);
        if let Some(next) = chosen.value().cloned() {
            *value = next;
        }
    });
}

/// Profile inclusion: a list whose first entry, `words.profile_default`, stands for `None`. All RGB and tagged CMYK
/// profiles is in it when the app offers it (`rgb_and_tagged_cmyk`) or the settings hold it.
fn profiles_row(ui: &mut Ui, words: &PdfExportWords, value: &mut Option<ProfileInclusion>, rgb_and_tagged_cmyk: bool, state: RowState) {
    let held = *value;
    let offered = |choice: ProfileInclusion| choice != ProfileInclusion::RgbAndTaggedCmyk || rgb_and_tagged_cmyk || held == Some(choice);
    let mut options = vec![Entry::new(None, words.profile_default.clone())];
    let choices = entries::<ProfileInclusion>("profileInclusion", words).into_iter().filter(|(choice, _)| offered(*choice));
    options.extend(choices.map(|(choice, text)| Entry::new(Some(choice), text)));
    field(ui, "profiles", &words.profile_inclusion, state, |ui| {
        let chosen = Select::new(words.profile_inclusion.clone(), Bind::given(*value), &options).show(ui);
        if let Some(next) = chosen.value().cloned() {
            *value = next;
        }
    });
}

/// A list of names (`value`, `label`); a current value that is not among them is added.
fn name_row(ui: &mut Ui, id: &'static str, label: &Label, current: &mut String, mut names: Vec<(String, Label)>, state: RowState) {
    if !names.iter().any(|(value, _)| value == current) {
        names.push((current.clone(), Label::from(current.clone())));
    }
    let entries: Vec<Entry<String>> = names.into_iter().map(|(value, text)| Entry::new(value, text)).collect();
    field(ui, id, label, state, |ui| {
        let chosen = Select::new(label.clone(), Bind::given(current.clone()), &entries).show(ui);
        if let Some(next) = chosen.value().cloned() {
            *current = next;
        }
    });
}

fn text_row(ui: &mut Ui, id: &'static str, label: &Label, value: &mut String, state: RowState) {
    field(ui, id, label, state, |ui| {
        let typed = TextField::new(label.clone(), Bind::given(value.clone())).show(ui);
        if let Some(text) = typed.value().cloned() {
            *value = text;
        }
    });
}

fn password_row(ui: &mut Ui, id: &'static str, label: &Label, value: &mut String, state: RowState) {
    field(ui, id, label, state, |ui| {
        let typed = TextField::new(label.clone(), Bind::given(value.clone())).masked().show(ui);
        if let Some(text) = typed.value().cloned() {
            *value = text;
        }
    });
}

/// The check box that turns a password on. Unchecking it clears the password. Returns whether the password applies.
fn password_switch(ui: &mut Ui, id: &'static str, label: &Label, switch: &mut bool, password: &mut String, state: RowState) -> bool {
    let enabled = state.enabled;
    let mut on = *switch || !password.is_empty();
    flag(ui, id, label, &mut on, state);
    if on != (*switch || !password.is_empty()) {
        *switch = on;
        if !on {
            password.clear();
        }
    }
    on && enabled
}

/// A label and a value that is shown, not edited.
fn value_row(ui: &mut Ui, id: impl AsIdSalt, label: &Label, value: &Label) {
    field(ui, id, label, true, |ui| {
        Text::new(value.clone()).show(ui);
    });
}

/// How a number row reads and limits its value.
struct NumberSetup {
    kind: UnitKind,
    range: RangeInclusive<f64>,
    state: RowState,
}

/// A number of `setup.kind` in a field.
fn number_row(ui: &mut Ui, id: &'static str, label: &Label, value: &mut f64, setup: NumberSetup) {
    let NumberSetup { kind, range, state } = setup;
    field(ui, id, label, state, |ui| number(ui, label, value, kind, &range));
}

/// The field of a number of `kind`, without its row.
fn number(ui: &mut Ui, label: &Label, value: &mut f64, kind: UnitKind, range: &RangeInclusive<f64>) {
    let number = NumberField::new(label.clone(), Bind::given(Some(*value))).unit_kind(kind).range(range.clone()).show(ui);
    if let Some(typed) = number.edit.value().cloned().flatten() {
        *value = typed;
    }
}

/// A length stored in points and shown in `unit`: a length kind, else points.
fn length_row(ui: &mut Ui, id: &'static str, label: &Label, points: &mut f64, unit: UnitKind, state: RowState) {
    let (kind, scale) = match unit.per_inch(UnitKind::POINTS_PER_INCH) {
        Some(per_inch) => (unit, per_inch / UnitKind::POINTS_PER_INCH),
        None => (UnitKind::Points, 1.0),
    };
    let mut shown = *points * scale;
    number_row(ui, id, label, &mut shown, NumberSetup { kind, range: 0.0..=MAX_LENGTH * scale, state });
    if (shown - *points * scale).abs() > f64::EPSILON {
        *points = shown / scale;
    }
}
