//! The seven sections of Save PDF and the rows they share.

use super::host::{PdfExportHost, PdfHostSetting, RowState, drawn, draws_any, focusing, own_state, row};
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
    Choice, ColorConversion, Compatibility, DOCUMENT_CMYK, Downsample, Encryption, ImageCodec, ImageCompression, PdfSettings, Standard,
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

/// The settings the All printer's marks box stands for.
const MARKS: [&str; 4] = ["marks.trim", "marks.registration", "marks.colorBars", "marks.pageInfo"];

// The settings of each group, which is there while one of its rows is.
const OPTIONS: [&str; 7] =
    ["preserveEditing", "thumbnails", "fastWebView", "viewAfterSaving", "createLayers", "includeNonPrinting", "longPagesInPoints"];
const MARK_ROWS: [&str; 7] = ["marks.trim", "marks.registration", "marks.colorBars", "marks.pageInfo", "marks.kind", "marks.weight", "marks.offset"];
const COLOR: [&str; 3] = ["output.conversion", "output.destination", "output.profiles"];
const INTENT: [&str; 5] = ["output.outputIntent", "output.outputCondition", "output.outputConditionId", "output.registry", "output.trapped"];
const FONTS: [&str; 2] = ["advanced.fontSubsetPercent", "advanced.outlineText"];
const OVERPRINT: [&str; 2] = ["advanced.overprint", "flattenerPreset"];
const PERMISSIONS: [&str; 6] =
    ["security.permissionsPassword", "security.printing", "security.changes", "security.copy", "security.screenReader", "security.plaintextMetadata"];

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
    pub setting_lines: &'a [PdfHostSetting],
}

impl Sections<'_> {
    pub(super) fn show(&mut self, ui: &mut Ui, section: PdfSection) {
        // Every group of the section lines its controls up at one edge.
        FieldGroup::new(section.title(self.words).clone()).show(ui, |ui, _| {
            self.host.before(ui, section, self.work);
            self.rows(ui, section);
            self.host.after(ui, section, self.work);
        });
    }

    fn rows(&mut self, ui: &mut Ui, section: PdfSection) {
        match section {
            PdfSection::General => self.general(ui),
            PdfSection::Compression => self.compression(ui),
            PdfSection::Marks if self.host.replaces("marks") => self.host.replacement(ui, "marks", self.work),
            PdfSection::Marks => self.marks_and_bleeds(ui),
            PdfSection::Output => self.output(ui),
            PdfSection::Advanced => self.advanced(ui),
            PdfSection::Security => self.security(ui),
            PdfSection::Summary => self.summary(ui),
        }
    }

    fn general(&mut self, ui: &mut Ui) {
        let words = self.words;
        let plain = enabled(self.work, "preserveEditing");
        let layers = enabled(self.work, "createLayers");
        let long_pages = enabled(self.work, "longPagesInPoints");
        let (host, work) = (&mut *self.host, &mut *self.work);
        group_of(ui, draws_any(host, &OPTIONS), "options", &words.options, |ui| {
            row(host, ui, "preserveEditing", plain, work, |ui, s, on| flag(ui, "preserve", &words.preserve_editing, &mut s.preserve_editing, on));
            row(host, ui, "thumbnails", true, work, |ui, s, on| flag(ui, "thumbnails", &words.thumbnails, &mut s.thumbnails, on));
            row(host, ui, "fastWebView", true, work, |ui, s, on| flag(ui, "fast", &words.fast_web_view, &mut s.fast_web_view, on));
            row(host, ui, "viewAfterSaving", true, work, |ui, s, on| flag(ui, "view", &words.view_after_saving, &mut s.view_after_saving, on));
            row(host, ui, "createLayers", layers, work, |ui, s, on| flag(ui, "layers", &words.create_layers, &mut s.create_layers, on));
            row(host, ui, "includeNonPrinting", true, work, |ui, s, on| {
                flag(ui, "nonprinting", &words.include_non_printing, &mut s.include_non_printing, on);
            });
            row(host, ui, "longPagesInPoints", long_pages, work, |ui, s, on| {
                flag(ui, "longPages", &words.long_pages, &mut s.long_pages_in_points, on);
            });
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
        let Some(state) = drawn(host, ui, "artboards", true, work) else { return };
        let artboards = &mut *self.artboards;
        let range_error = self.range_error;
        group(ui, "artboards", &words.artboards, |ui| {
            let chosen = stated(RadioGroup::new(words.artboards.clone(), Bind::given(!artboards.range_only)), &state).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    Radio::new(true).label(words.all.clone()).show(ui);
                    Radio::new(false).label(words.range.clone()).show(ui);
                });
            });
            if let Some(all) = chosen.output.value().cloned() {
                artboards.range_only = !all;
            }
            let range_state = state.clone().only_if(artboards.range_only);
            let range_on = range_state.enabled;
            field(ui, "range", &words.range, range_state, |ui| {
                let typed = TextField::new(words.range.clone(), Bind::given(artboards.range.clone()))
                    .placeholder(words.range_hint.clone())
                    .enabled(range_on)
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
        let (host, work) = (&mut *self.host, &mut *self.work);
        for (id, title) in [("color", &words.color_images), ("gray", &words.gray_images)] {
            group_of(ui, draws_any(host, &image_paths(id)), id, title, |ui| image_rows(host, ui, words, work, id));
        }
        group_of(ui, draws_any(host, &image_paths("mono")), "mono", &words.mono_images, |ui| {
            resample_rows(host, ui, words, work, "mono");
            row(host, ui, "compression.mono.compression", true, work, |ui, s, on| {
                pick(ui, "codec", "monoCodec", &words.compression, words, &mut s.compression.mono.compression, on);
            });
        });
        group_of(ui, draws_any(host, &["compression.compressText"]), "text", &words.compress_text, |ui| {
            row(host, ui, "compression.compressText", true, work, |ui, s, on| {
                flag(ui, "compress", &words.compress_text, &mut s.compression.compress_text, on);
            });
        });
    }

    fn marks_and_bleeds(&mut self, ui: &mut Ui) {
        let (words, units, length) = (self.words, self.units, self.length);
        let (host, work) = (&mut *self.host, &mut *self.work);
        group_of(ui, draws_any(host, &MARK_ROWS), "marks", &words.marks, |ui| {
            all_marks_row(host, ui, words, work);
            row(host, ui, "marks.trim", true, work, |ui, s, on| flag(ui, "trim", &words.trim_marks, &mut s.marks.trim, on));
            row(host, ui, "marks.registration", true, work, |ui, s, on| {
                flag(ui, "registration", &words.registration_marks, &mut s.marks.registration, on);
            });
            row(host, ui, "marks.colorBars", true, work, |ui, s, on| flag(ui, "bars", &words.color_bars, &mut s.marks.color_bars, on));
            row(host, ui, "marks.pageInfo", true, work, |ui, s, on| flag(ui, "info", &words.page_information, &mut s.marks.page_info, on));
            row(host, ui, "marks.kind", true, work, |ui, s, on| pick(ui, "kind", "markKind", &words.mark_type, words, &mut s.marks.kind, on));
            let marks = &work.marks;
            let mut weights: Vec<f64> = WEIGHTS.to_vec();
            if !weights.iter().any(|weight| (weight - marks.weight).abs() < f64::EPSILON) {
                weights.push(marks.weight);
            }
            let entries: Vec<Entry<usize>> =
                weights.iter().enumerate().map(|(at, weight)| Entry::new(at, Label::from(units.show(UnitKind::Points, *weight)))).collect();
            let current = weights.iter().position(|weight| (weight - marks.weight).abs() < f64::EPSILON).unwrap_or_default();
            row(host, ui, "marks.weight", true, work, |ui, s, on| {
                field(ui, "weight", &words.mark_weight, on, |ui| {
                    let chosen = Select::new(words.mark_weight.clone(), Bind::given(current), &entries).show(ui);
                    if let Some(at) = chosen.value().cloned().and_then(|at| weights.get(at).copied()) {
                        s.marks.weight = at;
                    }
                });
            });
            row(host, ui, "marks.offset", true, work, |ui, s, on| length_row(ui, "offset", &words.mark_offset, &mut s.marks.offset, length, on));
        });
        let document = self.document_bleed;
        let linked = &mut *self.bleed_linked;
        // A unit that needs the document's resolution shows in points.
        let shown_unit = if length.per_inch(UnitKind::POINTS_PER_INCH).is_some() { length } else { UnitKind::Points };
        group_of(ui, draws_any(host, &["bleed.useDocument", "bleed.top"]), "bleeds", &words.bleeds, |ui| {
            row(host, ui, "bleed.useDocument", true, work, |ui, s, on| {
                flag(ui, "document", &words.use_document_bleed, &mut s.bleed.use_document, on);
            });
            // With the document's bleed the fields show it.
            let use_document = work.bleed.use_document;
            let Some(on) = drawn(host, ui, "bleed.top", !use_document, work) else { return };
            let bleed = &mut work.bleed;
            let shown = if use_document { document } else { bleed.values() };
            let sides =
                LinkedFields::<4>::new(words.bleeds.clone(), Bind::given(shown.map(|points| Mixed::Same(Some(points)))), Bind::bound(&mut *linked))
                    .mode(LinkMode::Equal)
                    .captions([&words.top, &words.bottom, &words.left, &words.right].map(Clone::clone))
                    .range(0.0..=MAX_LENGTH)
                    .lengths(LengthUnits::new(UnitKind::Points, shown_unit, UnitKind::POINTS_PER_INCH));
            let sides = stated(sides, &on).show(ui);
            if let Some([Mixed::Same(Some(top)), Mixed::Same(Some(bottom)), Mixed::Same(Some(left)), Mixed::Same(Some(right))]) =
                sides.edit.value().copied()
                && on.enabled
            {
                (bleed.top, bleed.bottom, bleed.left, bleed.right) = (top, bottom, left, right);
            }
        });
    }

    fn output(&mut self, ui: &mut Ui) {
        let (words, profiles) = (self.words, self.profiles);
        let standard = self.work.standard;
        let profiles_on = enabled(self.work, "output.profiles");
        let (host, work) = (&mut *self.host, &mut *self.work);
        let cmyk_only = standard.cmyk_only();
        group_of(ui, draws_any(host, &COLOR), "color", &words.color, |ui| {
            row(host, ui, "output.conversion", true, work, |ui, s, on| {
                pick(ui, "conversion", "colorConversion", &words.color_conversion, words, &mut s.output.conversion, on);
            });
            let converting = enabled(work, "output.destination");
            let mut destinations = vec![(String::new(), words.document_profile.clone()), (DOCUMENT_CMYK.to_owned(), Label::from(DOCUMENT_CMYK))];
            destinations.extend(profiles.iter().map(|name| (name.clone(), Label::from(name.clone()))));
            row(host, ui, "output.destination", converting, work, |ui, s, on| {
                name_row(ui, "destination", &words.destination, &mut s.output.destination, destinations, on);
            });
            // A standard decides whether colours are tagged.
            row(host, ui, "output.profiles", profiles_on, work, |ui, s, on| {
                pick_or_unset(ui, "profiles", "profileInclusion", &words.profile_inclusion, words, &mut s.output.profiles, on);
            });
            if cmyk_only {
                note(ui, &words.note_cmyk_only);
            } else if standard != Standard::None {
                note(ui, &words.note_tagged);
            }
        });
        let own = enabled(work, "output.outputIntent");
        let blank = if standard.is_pdfx() { &words.cmyk_in_effect } else { &words.no_profile };
        group_of(ui, draws_any(host, &INTENT), "intent", &words.output_intent, |ui| {
            let mut intents = vec![(String::new(), blank.clone())];
            intents.extend(profiles.iter().map(|name| (name.clone(), Label::from(name.clone()))));
            row(host, ui, "output.outputIntent", own, work, |ui, s, on| {
                name_row(ui, "profile", &words.intent_profile, &mut s.output.output_intent, intents, on);
            });
            row(host, ui, "output.outputCondition", own, work, |ui, s, on| {
                text_row(ui, "condition", &words.output_condition, &mut s.output.output_condition, on);
            });
            row(host, ui, "output.outputConditionId", own, work, |ui, s, on| {
                text_row(ui, "conditionId", &words.condition_identifier, &mut s.output.output_condition_id, on);
            });
            row(host, ui, "output.registry", own, work, |ui, s, on| text_row(ui, "registry", &words.registry_name, &mut s.output.registry, on));
            row(host, ui, "output.trapped", own, work, |ui, s, on| flag(ui, "trapped", &words.trapped, &mut s.output.trapped, on));
            if !own {
                note(ui, &words.note_pdfa_intent);
            }
        });
    }

    fn advanced(&mut self, ui: &mut Ui) {
        let (words, flatteners, custom_flattener) = (self.words, self.flatteners, self.custom_flattener);
        let editor = self.mode == PdfExportMode::PresetEditor;
        let pressed = &mut *self.pressed;
        let flat = enabled(self.work, "flattenerPreset");
        let subset_on = enabled(self.work, "advanced.fontSubsetPercent");
        let (host, work) = (&mut *self.host, &mut *self.work);
        group_of(ui, draws_any(host, &FONTS), "fonts", &words.fonts, |ui| {
            row(host, ui, "advanced.fontSubsetPercent", subset_on, work, |ui, s, on| {
                field(ui, "subset", &words.subset_below, on, |ui| {
                    Row::new().show(ui, |ui, _| {
                        let subset = &mut s.advanced.font_subset_percent;
                        number(ui, &words.subset_below, subset, UnitKind::Percent, &PERCENT);
                        note(ui, &words.of_characters);
                    });
                });
            });
            row(host, ui, "advanced.outlineText", true, work, |ui, s, on| {
                flag(ui, "outline", &words.outline_text, &mut s.advanced.outline_text, on);
            });
        });
        group_of(ui, draws_any(host, &OVERPRINT), "overprint", &words.overprint_flattener, |ui| {
            row(host, ui, "advanced.overprint", true, work, |ui, s, on| {
                pick(ui, "overprint", "overprint", &words.overprint, words, &mut s.advanced.overprint, on);
            });
            let Some(on) = drawn(host, ui, "flattenerPreset", flat, work) else { return };
            let mut presets = vec![
                ("High Resolution".to_owned(), words.flatten_high.clone()),
                ("Medium Resolution".to_owned(), words.flatten_medium.clone()),
                ("Low Resolution".to_owned(), words.flatten_low.clone()),
            ];
            presets.extend(flatteners.iter().map(|name| (name.clone(), Label::from(name.clone()))));
            // The empty name and the ids `high`, `medium` and `low` name the built-in presets.
            let built_in = ["high", "medium", "low"];
            let mut current = match work.flattener_preset.trim() {
                _ if custom_flattener => words.custom_flattener.as_str().to_owned(),
                "" => "High Resolution".to_owned(),
                id if built_in.iter().any(|name| name.eq_ignore_ascii_case(id)) => {
                    let at = built_in.iter().position(|name| name.eq_ignore_ascii_case(id)).unwrap_or_default();
                    presets.get(at).map(|(name, _)| name.clone()).unwrap_or_default()
                }
                name => name.to_owned(),
            };
            let before = current.clone();
            Row::new().show(ui, |ui, _| {
                name_row(ui, "flattener", &words.flattener_preset, &mut current, presets.clone(), on.clone());
                if !editor && clicked(&stated(Button::new(words.custom.clone()).id_salt("custom"), &on).show(ui)) {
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
        let (host, work) = (&mut *self.host, &mut *self.work);
        let switches = &mut *self.switches;
        // A password whose rows the app draws itself applies while it is set.
        let mut open = plain && !work.security.open_password.is_empty();
        let mut restrict = plain && !work.security.permissions_password.is_empty();
        let (open_there, permissions_there) = (draws_any(host, &["security.openPassword"]), draws_any(host, &PERMISSIONS));
        // The field of the password the app wants corrected, not its check box.
        let corrects = |path: &str| host.focus_row() == Some(path);
        let (to_open, to_permissions) = (corrects("security.openPassword"), corrects("security.permissionsPassword"));
        if !plain && (open_there || permissions_there) {
            note(ui, &words.note_standard_password);
        }
        group_of(ui, open_there, "open", &words.open_password_heading, |ui| {
            row(host, ui, "security.openPassword", plain, work, |ui, s, on| {
                let password = &mut s.security.open_password;
                open = password_switch(ui, "require", &words.require_open_password, &mut switches.open, password, on.clone()) && plain;
                focusing(ui, to_open, |ui| password_row(ui, "open-password", &words.open_password, password, on.only_if(open)));
            });
        });
        group_of(ui, permissions_there, "permissions", &words.permissions, |ui| {
            row(host, ui, "security.permissionsPassword", plain, work, |ui, s, on| {
                let password = &mut s.security.permissions_password;
                restrict = password_switch(ui, "restrict", &words.restrict_permissions, &mut switches.permissions, password, on.clone()) && plain;
                focusing(ui, to_permissions, |ui| {
                    password_row(ui, "permissions-password", &words.permissions_password, password, on.only_if(restrict))
                });
            });
            row(host, ui, "security.printing", restrict, work, |ui, s, on| {
                pick(ui, "printing", "printing", &words.printing_allowed, words, &mut s.security.printing, on);
            });
            row(host, ui, "security.changes", restrict, work, |ui, s, on| {
                pick(ui, "changes", "changes", &words.changes_allowed, words, &mut s.security.changes, on);
            });
            row(host, ui, "security.copy", restrict, work, |ui, s, on| flag(ui, "copy", &words.allow_copy, &mut s.security.copy, on));
            // What can be copied can be read out.
            let copy = work.security.copy;
            row(host, ui, "security.screenReader", restrict && !copy, work, |ui, s, on| {
                let mut reader = s.security.screen_reader || copy;
                flag(ui, "reader", &words.allow_reader, &mut reader, on);
                if !copy {
                    s.security.screen_reader = reader;
                }
            });
            let plaintext_ok = (open || restrict) && plaintext_rule;
            row(host, ui, "security.plaintextMetadata", plaintext_ok, work, |ui, s, on| {
                flag(ui, "plaintext", &words.plaintext_metadata, &mut s.security.plaintext_metadata, on);
            });
            let name = Encryption::for_compatibility(compatibility).label();
            note_text(ui, words.encryption_note.fill(&[("name", name)]));
        });
        // craft-pdf decides when the encryption is weak; the Summary lists the same warning. It is decided after
        // the password fields above are edited, so it shows or clears in the same frame.
        let weak = self.work.warnings(&()).into_iter().find(|warning| warning.id == "weakKey").map(|warning| words.warning_text(&warning));
        // Beside the passwords, not only in the Summary: it appears as a password is typed, away from the focus.
        if let Some(weak) = weak.filter(|_| self.host.shows_warning("weakKey")) {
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
            if self.host.shows("standard") {
                value_row(ui, "standard", &words.standard, &standard);
            }
            if self.host.shows("compatibility") {
                value_row(ui, "compatibility", &words.compatibility, &compatibility);
            }
            if self.host.shows("security.openPassword") || self.host.shows("security.permissionsPassword") {
                value_row(ui, "encryption", &words.encryption, &encryption);
            }
            for (at, line) in self.setting_lines.iter().enumerate() {
                value_row(ui, ("host", at), &line.label, &Label::from(line.value.clone()));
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

/// The settings of one kind of image: downsampling, resolution, compression and, for lossy codecs, quality.
fn image_rows(host: &mut dyn PdfExportHost, ui: &mut Ui, words: &PdfExportWords, work: &mut PdfSettings, kind: &str) {
    resample_rows(host, ui, words, work, kind);
    row(host, ui, &format!("compression.{kind}.compression"), true, work, |ui, s, on| {
        pick(ui, "codec", "imageCodec", &words.compression, words, &mut image_of(s, kind).compression, on);
    });
    let lossy = is_lossy(image_of(work, kind).compression);
    row(host, ui, &format!("compression.{kind}.quality"), lossy, work, |ui, s, on| {
        pick(ui, "quality", "jpegQuality", &words.quality, words, &mut image_of(s, kind).quality, on);
    });
}

/// The settings of the colour or the greyscale images.
fn image_of<'a>(work: &'a mut PdfSettings, kind: &str) -> &'a mut ImageCompression {
    if kind == "color" { &mut work.compression.color } else { &mut work.compression.gray }
}

/// The downsampling, the resolution and the threshold of one kind of image.
fn resampling<'a>(work: &'a mut PdfSettings, kind: &str) -> (&'a mut Downsample, &'a mut f64, &'a mut f64) {
    if kind == "mono" {
        let mono = &mut work.compression.mono;
        return (&mut mono.downsample, &mut mono.ppi, &mut mono.above_ppi);
    }
    let image = image_of(work, kind);
    (&mut image.downsample, &mut image.ppi, &mut image.above_ppi)
}

/// The paths of the settings of one kind of image.
fn image_paths(kind: &str) -> Vec<String> {
    let leaves = ["downsample", "ppi", "abovePpi", "compression", "quality"];
    leaves.iter().filter(|leaf| kind != "mono" || **leaf != "quality").map(|leaf| format!("compression.{kind}.{leaf}")).collect()
}

/// Downsampling, to and above rows of one kind of image.
fn resample_rows(host: &mut dyn PdfExportHost, ui: &mut Ui, words: &PdfExportWords, work: &mut PdfSettings, kind: &str) {
    row(host, ui, &format!("compression.{kind}.downsample"), true, work, |ui, s, on| {
        pick(ui, "downsample", "downsample", &words.downsampling, words, resampling(s, kind).0, on);
    });
    let enabled = resamples(*resampling(work, kind).0);
    row(host, ui, &format!("compression.{kind}.ppi"), enabled, work, |ui, s, enabled| {
        number_row(ui, "ppi", &words.to, resampling(s, kind).1, NumberSetup { kind: UnitKind::PixelsPerInch, range: PPI, enabled });
    });
    row(host, ui, &format!("compression.{kind}.abovePpi"), enabled, work, |ui, s, enabled| {
        number_row(ui, "above", &words.above, resampling(s, kind).2, NumberSetup { kind: UnitKind::PixelsPerInch, range: PPI, enabled });
    });
}

/// The All printer's marks box. It stands for the marks whose own rows take input, or for every row there is while none
/// does.
fn all_marks_row(host: &dyn PdfExportHost, ui: &mut Ui, words: &PdfExportWords, work: &mut PdfSettings) {
    let states = MARKS.map(|path| own_state(host, path, true, work));
    let Some(first) = states.iter().flatten().next() else { return };
    let any = states.iter().flatten().any(|state| state.enabled);
    let marks = &mut work.marks;
    let values = [&mut marks.trim, &mut marks.registration, &mut marks.color_bars, &mut marks.page_info];
    let covered = values.into_iter().zip(&states).filter(|(_, state)| matches!(state, Some(state) if state.enabled || !any));
    let mut covered: Vec<&mut bool> = covered.map(|(value, _)| value).collect();
    let all = match covered.iter().filter(|on| ***on).count() {
        0 => Mixed::Same(false),
        count if count == covered.len() => Mixed::Same(true),
        _ => Mixed::Mixed,
    };
    let state = if any { RowState::from(true) } else { first.clone() };
    let all_marks = stated(Checkbox::new(Bind::given(all)).label(words.all_marks.clone()).id_salt("all"), &state).show(ui);
    if let Some(on) = all_marks.value().cloned() {
        covered.iter_mut().for_each(|value| **value = on);
    }
}

/// `control` in the state of its row: greyed while it takes no input, with the app's reason as its description and its
/// tooltip.
fn stated<C: Props>(control: C, state: &RowState) -> C {
    let control = control.enabled(state.enabled);
    match &state.reason {
        Some(reason) => control.description(reason.as_str()).tooltip(TooltipSpec::new(reason.clone()).disabled_text(reason.clone())),
        None => control,
    }
}

/// [`group`] while any of its rows is `there`.
fn group_of(ui: &mut Ui, there: bool, id: &'static str, title: &Label, rows: impl FnMut(&mut Ui)) {
    if there {
        group(ui, id, title, rows);
    }
}

/// A titled group of rows: a section under a quiet heading whose body is a field group in the page's label column.
fn group(ui: &mut Ui, id: &'static str, title: &Label, mut rows: impl FnMut(&mut Ui)) {
    Section::fixed(title.clone()).strength(HeaderStrength::Caption).id_salt(id).show(ui, |ui, _| {
        FieldGroup::new(title.clone()).joined(true).show(ui, |ui, _| rows(ui));
    });
}

/// `body` in a field named `label`, greyed while not `enabled`.
pub(super) fn field(ui: &mut Ui, id: impl AsIdSalt, label: &Label, enabled: impl Into<RowState>, mut body: impl FnMut(&mut Ui)) {
    stated(Field::new(label.clone()).id_salt(id), &enabled.into()).show(ui, |ui, _| body(ui));
}

/// A muted note under the rows.
fn note(ui: &mut Ui, text: &Label) {
    Text::new(text.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
}

fn note_text(ui: &mut Ui, text: String) {
    Text::new(Label::from(text)).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
}

/// A check box row; `enabled` off greys it.
fn flag(ui: &mut Ui, id: &'static str, label: &Label, value: &mut bool, enabled: RowState) {
    let shown = stated(Checkbox::new(Bind::given(*value)).label(label.clone()).id_salt(id), &enabled).show(ui);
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
    enabled: RowState,
) {
    let entries: Vec<Entry<T>> = entries::<T>(kind, words).into_iter().map(|(choice, text)| Entry::new(choice, text)).collect();
    field(ui, id, label, enabled, |ui| {
        let chosen = Select::new(label.clone(), Bind::given(*value), &entries).show(ui);
        if let Some(next) = chosen.value().cloned() {
            *value = next;
        }
    });
}

/// A list of the choices of `T` with a first entry, `words.profile_default`, that stands for `None`.
// PLAN: the contract's `unset: &Label` argument is dropped (it only ever is `words.profile_default`); it kept the fn over clippy's argument limit.
fn pick_or_unset<T: Choice + Copy + PartialEq + Send + Sync>(
    ui: &mut Ui,
    id: &'static str,
    kind: &str,
    label: &Label,
    words: &PdfExportWords,
    value: &mut Option<T>,
    enabled: RowState,
) {
    let mut options = vec![Entry::new(None, words.profile_default.clone())];
    options.extend(entries::<T>(kind, words).into_iter().map(|(choice, text)| Entry::new(Some(choice), text)));
    field(ui, id, label, enabled, |ui| {
        let chosen = Select::new(label.clone(), Bind::given(*value), &options).show(ui);
        if let Some(next) = chosen.value().cloned() {
            *value = next;
        }
    });
}

/// A list of names (`value`, `label`); a current value that is not among them is added.
fn name_row(ui: &mut Ui, id: &'static str, label: &Label, current: &mut String, mut names: Vec<(String, Label)>, enabled: RowState) {
    if !names.iter().any(|(value, _)| value == current) {
        names.push((current.clone(), Label::from(current.clone())));
    }
    let entries: Vec<Entry<String>> = names.into_iter().map(|(value, text)| Entry::new(value, text)).collect();
    field(ui, id, label, enabled, |ui| {
        let chosen = Select::new(label.clone(), Bind::given(current.clone()), &entries).show(ui);
        if let Some(next) = chosen.value().cloned() {
            *current = next;
        }
    });
}

fn text_row(ui: &mut Ui, id: &'static str, label: &Label, value: &mut String, enabled: RowState) {
    field(ui, id, label, enabled, |ui| {
        let typed = TextField::new(label.clone(), Bind::given(value.clone())).show(ui);
        if let Some(text) = typed.value().cloned() {
            *value = text;
        }
    });
}

fn password_row(ui: &mut Ui, id: &'static str, label: &Label, value: &mut String, enabled: RowState) {
    field(ui, id, label, enabled, |ui| {
        let typed = TextField::new(label.clone(), Bind::given(value.clone())).masked().show(ui);
        if let Some(text) = typed.value().cloned() {
            *value = text;
        }
    });
}

/// The check box that turns a password on. Unchecking it clears the password. Returns whether the password is on. In a row
/// without input it is while it is set: it stays in effect, and none can be typed. The box shows that in a row the app
/// disabled, whatever `switch` says.
fn password_switch(ui: &mut Ui, id: &'static str, label: &Label, switch: &mut bool, password: &mut String, enabled: RowState) -> bool {
    let takes_input = enabled.enabled;
    let shown = !password.is_empty() || (*switch && enabled.reason.is_none());
    let mut on = shown;
    flag(ui, id, label, &mut on, enabled);
    if on != shown {
        *switch = on;
        if !on {
            password.clear();
        }
    }
    if takes_input { on } else { !password.is_empty() }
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
    enabled: RowState,
}

/// A number of `setup.kind` in a field.
fn number_row(ui: &mut Ui, id: &'static str, label: &Label, value: &mut f64, setup: NumberSetup) {
    let NumberSetup { kind, range, enabled } = setup;
    field(ui, id, label, enabled, |ui| number(ui, label, value, kind, &range));
}

/// The field of a number of `kind`, without its row.
fn number(ui: &mut Ui, label: &Label, value: &mut f64, kind: UnitKind, range: &RangeInclusive<f64>) {
    let number = NumberField::new(label.clone(), Bind::given(Some(*value))).unit_kind(kind).range(range.clone()).show(ui);
    if let Some(typed) = number.edit.value().cloned().flatten() {
        *value = typed;
    }
}

/// A length stored in points and shown in `unit`: a length kind, else points.
fn length_row(ui: &mut Ui, id: &'static str, label: &Label, points: &mut f64, unit: UnitKind, enabled: RowState) {
    let (kind, scale) = match unit.per_inch(UnitKind::POINTS_PER_INCH) {
        Some(per_inch) => (unit, per_inch / UnitKind::POINTS_PER_INCH),
        None => (UnitKind::Points, 1.0),
    };
    let mut shown = *points * scale;
    number_row(ui, id, label, &mut shown, NumberSetup { kind, range: 0.0..=MAX_LENGTH * scale, enabled });
    if (shown - *points * scale).abs() > f64::EPSILON {
        *points = shown / scale;
    }
}
