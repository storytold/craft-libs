//! What the Summary shows: the options, the ones that differ from the chosen preset, and the warnings. Also the check of
//! the artboard range.

use super::sections::{flattener_label, flattener_name};
use super::words::PdfExportWords;
use super::{PdfExportMode, PdfSection};
use crate::runtime::env::Label;
use craft_pdf::settings::{Choice, ImageCompression, PdfPreset, PdfSettings, ProfileCatalog, UNSET_CHOICE, default_preset_name};

/// The value of one setting as the Summary compares and words it.
#[derive(Clone, Debug, PartialEq)]
enum Shown {
    Flag(bool),
    Number(f64),
    Text(String),
    /// A choice of the closed list `kind` names, with its stable id and craft-pdf's English label.
    Choice {
        kind: &'static str,
        id: &'static str,
        label: &'static str,
    },
    /// A flattener preset, by its listed name.
    Flattener(String),
    /// Custom flattener options in place of a flattener preset.
    CustomFlattener,
}

/// The preset the Summary compares the settings with, out of `presets`: the one named `chosen`, or the default preset of
/// the application `app` in the preset editor and while no preset is chosen or listed by that name.
pub(super) fn compared<'p>(presets: &'p [PdfPreset], app: &str, mode: PdfExportMode, chosen: Option<&str>) -> Option<&'p PdfPreset> {
    let named = |name: &str| presets.iter().find(|preset| preset.name == name);
    chosen.filter(|_| mode != PdfExportMode::PresetEditor).and_then(named).or_else(|| named(&default_preset_name(app)))
}

/// The Summary in words: its section shows it and Save Summary… writes it.
pub(super) struct SummaryPage {
    /// The standard, the version and the encryption, each with its row's id and its label.
    pub options: [(&'static str, Label, Label); 3],
    /// One line for each option that differs from the preset.
    pub changed: Vec<String>,
    /// The line that stands in place of `changed` while it is empty.
    pub unchanged: String,
    /// The warnings of the settings, then the host's.
    pub warnings: Vec<String>,
}

impl SummaryPage {
    /// The Summary of `settings` against the preset `compared` of the application `app`. With `custom_flattener` the
    /// flattener preset differs, whatever its name.
    pub fn new(
        words: &PdfExportWords,
        app: &str,
        settings: &PdfSettings,
        compared: Option<&PdfPreset>,
        custom_flattener: bool,
        warnings: Vec<String>,
    ) -> Self {
        let standard = words.choice("standard", settings.standard.id(), settings.standard.label());
        let compatibility = words.choice("compatibility", settings.compatibility.id(), settings.compatibility.label());
        let encryption = settings.encryption().map_or_else(|| words.no_encryption.clone(), |encryption| Label::from(encryption.label()));
        let base = compared.map(|preset| preset.settings.clone()).unwrap_or_default();
        let name = compared.map_or_else(Label::default, |preset| words.preset_name(&preset.name, app));
        SummaryPage {
            options: [
                ("standard", words.standard.clone(), standard),
                ("compatibility", words.compatibility.clone(), compatibility),
                ("encryption", words.encryption.clone(), encryption),
            ],
            changed: changed_lines(words, settings, &base, custom_flattener),
            unchanged: words.summary_matches.fill(&[("preset", name.as_str())]),
            warnings,
        }
    }

    /// The Summary as text: each heading with its lines under it, and an empty line between two groups. Its line breaks
    /// are LF (CR and CRLF in values become LF), and it ends in one.
    pub fn text(&self, words: &PdfExportWords) -> String {
        let line = |label: &Label, value: &Label| words.difference.fill(&[("setting", label.as_str()), ("value", value.as_str())]);
        let options: Vec<String> = self.options.iter().map(|(_, label, value)| line(label, value)).collect();
        let lines_or = |lines: &[String], none: &str| if lines.is_empty() { none.to_owned() } else { lines.join("\n") };
        let groups = [
            (&words.options, options.join("\n")),
            (&words.summary_changes, lines_or(&self.changed, &self.unchanged)),
            (&words.summary_warnings, lines_or(&self.warnings, words.no_warnings.as_str())),
        ];
        let groups = groups.map(|(heading, lines)| format!("{}\n{lines}\n", heading.as_str()));
        groups.join("\n").replace("\r\n", "\n").replace('\r', "\n")
    }
}

/// The warnings of `settings` against `catalog`, worded, the one about tags the app leaves out, then the host's: what
/// the Summary shows and Save Summary… writes.
pub(super) fn warning_lines(
    words: &PdfExportWords,
    settings: &PdfSettings,
    catalog: &dyn ProfileCatalog,
    tags_left_out: bool,
    host: &[String],
) -> Vec<String> {
    let mut lines: Vec<String> = settings.warnings(catalog).iter().map(|warning| words.warning_text(warning)).collect();
    if tags_left_out {
        lines.push(words.warn_tags_left_out.as_str().to_owned());
    }
    lines.extend(host.iter().cloned());
    lines
}

fn choice<T: Choice + PartialEq>(kind: &'static str, value: T) -> Shown {
    let at = T::ALL.iter().position(|candidate| *candidate == value).unwrap_or_default();
    Shown::Choice { kind, id: T::IDS.get(at).copied().unwrap_or_default(), label: T::LABELS.get(at).copied().unwrap_or_default() }
}

/// The paths of the settings of one kind of image, in the order `image` lists them.
struct ImagePaths {
    downsample: &'static str,
    ppi: &'static str,
    above_ppi: &'static str,
    compression: &'static str,
    quality: &'static str,
}

const COLOR: ImagePaths = ImagePaths {
    downsample: "compression.color.downsample",
    ppi: "compression.color.ppi",
    above_ppi: "compression.color.abovePpi",
    compression: "compression.color.compression",
    quality: "compression.color.quality",
};

const GRAY: ImagePaths = ImagePaths {
    downsample: "compression.gray.downsample",
    ppi: "compression.gray.ppi",
    above_ppi: "compression.gray.abovePpi",
    compression: "compression.gray.compression",
    quality: "compression.gray.quality",
};

fn image(out: &mut Vec<(&'static str, Shown)>, paths: &ImagePaths, image: &ImageCompression) {
    out.push((paths.downsample, choice("downsample", image.downsample)));
    out.push((paths.ppi, Shown::Number(image.ppi)));
    out.push((paths.above_ppi, Shown::Number(image.above_ppi)));
    out.push((paths.compression, choice("imageCodec", image.compression)));
    out.push((paths.quality, choice("jpegQuality", image.quality)));
}

/// Every setting of `settings` that has a row, by its path (`compression.color.ppi`). Passwords are not among them.
fn leaves(settings: &PdfSettings) -> Vec<(&'static str, Shown)> {
    let mut out = vec![
        ("standard", choice("standard", settings.standard)),
        ("compatibility", choice("compatibility", settings.compatibility)),
        ("preserveEditing", Shown::Flag(settings.preserve_editing)),
        ("thumbnails", Shown::Flag(settings.thumbnails)),
        ("fastWebView", Shown::Flag(settings.fast_web_view)),
        ("viewAfterSaving", Shown::Flag(settings.view_after_saving)),
        ("createLayers", Shown::Flag(settings.create_layers)),
        ("includeNonPrinting", Shown::Flag(settings.include_non_printing)),
        ("longPagesInPoints", Shown::Flag(settings.long_pages_in_points)),
        ("tagged", Shown::Flag(settings.tagged)),
    ];
    image(&mut out, &COLOR, &settings.compression.color);
    image(&mut out, &GRAY, &settings.compression.gray);
    let mono = &settings.compression.mono;
    out.push(("compression.mono.downsample", choice("downsample", mono.downsample)));
    out.push(("compression.mono.ppi", Shown::Number(mono.ppi)));
    out.push(("compression.mono.abovePpi", Shown::Number(mono.above_ppi)));
    out.push(("compression.mono.compression", choice("monoCodec", mono.compression)));
    out.push(("compression.compressText", Shown::Flag(settings.compression.compress_text)));
    let marks = &settings.marks;
    out.extend([
        ("marks.trim", Shown::Flag(marks.trim)),
        ("marks.registration", Shown::Flag(marks.registration)),
        ("marks.colorBars", Shown::Flag(marks.color_bars)),
        ("marks.pageInfo", Shown::Flag(marks.page_info)),
        ("marks.kind", choice("markKind", marks.kind)),
        ("marks.weight", Shown::Number(marks.weight)),
        ("marks.offset", Shown::Number(marks.offset)),
    ]);
    let bleed = &settings.bleed;
    out.extend([
        ("bleed.useDocument", Shown::Flag(bleed.use_document)),
        ("bleed.top", Shown::Number(bleed.top)),
        ("bleed.bottom", Shown::Number(bleed.bottom)),
        ("bleed.left", Shown::Number(bleed.left)),
        ("bleed.right", Shown::Number(bleed.right)),
    ]);
    let output = &settings.output;
    out.extend([
        ("output.conversion", choice("colorConversion", output.conversion)),
        ("output.destination", Shown::Text(output.destination.clone())),
        (
            "output.profiles",
            output.profiles.map_or(Shown::Choice { kind: "profileInclusion", id: UNSET_CHOICE, label: "Default" }, |profiles| {
                choice("profileInclusion", profiles)
            }),
        ),
        ("output.outputIntent", Shown::Text(output.output_intent.clone())),
        ("output.outputCondition", Shown::Text(output.output_condition.clone())),
        ("output.outputConditionId", Shown::Text(output.output_condition_id.clone())),
        ("output.registry", Shown::Text(output.registry.clone())),
        ("output.trapped", Shown::Flag(output.trapped)),
    ]);
    let advanced = &settings.advanced;
    out.extend([
        ("advanced.fontSubsetPercent", Shown::Number(advanced.font_subset_percent)),
        ("advanced.outlineText", Shown::Flag(advanced.outline_text)),
        ("advanced.overprint", choice("overprint", advanced.overprint)),
        ("flattenerPreset", Shown::Flattener(flattener_name(&settings.flattener_preset).to_owned())),
    ]);
    let security = &settings.security;
    out.extend([
        ("security.printing", choice("printing", security.printing)),
        ("security.changes", choice("changes", security.changes)),
        ("security.copy", Shown::Flag(security.copy)),
        ("security.screenReader", Shown::Flag(security.screen_reader)),
        ("security.plaintextMetadata", Shown::Flag(security.plaintext_metadata)),
    ]);
    out
}

/// The section that has a setting's row.
fn section_of(path: &str) -> PdfSection {
    match path.split('.').next().unwrap_or_default() {
        "compression" => PdfSection::Compression,
        "marks" | "bleed" => PdfSection::Marks,
        "output" => PdfSection::Output,
        "advanced" | "flattenerPreset" => PdfSection::Advanced,
        "security" => PdfSection::Security,
        _ => PdfSection::General,
    }
}

/// The words of one setting, by the last segment of its path; `None` for a setting without a row.
fn leaf_label<'a>(words: &'a PdfExportWords, path: &str) -> Option<&'a Label> {
    let leaf = path.rsplit('.').next().unwrap_or(path);
    Some(match leaf {
        "standard" => &words.standard,
        "compatibility" => &words.compatibility,
        "preserveEditing" => &words.preserve_editing,
        "thumbnails" => &words.thumbnails,
        "fastWebView" => &words.fast_web_view,
        "viewAfterSaving" => &words.view_after_saving,
        "createLayers" => &words.create_layers,
        "includeNonPrinting" => &words.include_non_printing,
        "longPagesInPoints" => &words.long_pages,
        "tagged" => &words.tagged,
        "flattenerPreset" => &words.flattener_preset,
        "downsample" => &words.downsampling,
        "ppi" => &words.to,
        "abovePpi" => &words.above,
        "compression" => &words.compression,
        "quality" => &words.quality,
        "compressText" => &words.compress_text,
        "trim" => &words.trim_marks,
        "registration" => &words.registration_marks,
        "colorBars" => &words.color_bars,
        "pageInfo" => &words.page_information,
        "kind" => &words.mark_type,
        "weight" => &words.mark_weight,
        "offset" => &words.mark_offset,
        "useDocument" => &words.use_document_bleed,
        "top" => &words.top,
        "bottom" => &words.bottom,
        "left" => &words.left,
        "right" => &words.right,
        "conversion" => &words.color_conversion,
        "destination" => &words.destination,
        "profiles" => &words.profile_inclusion,
        "outputIntent" => &words.intent_profile,
        "outputCondition" => &words.output_condition,
        "outputConditionId" => &words.condition_identifier,
        "registry" => &words.registry_name,
        "trapped" => &words.trapped,
        "fontSubsetPercent" => &words.subset_below,
        "outlineText" => &words.outline_text,
        "overprint" => &words.overprint,
        "printing" => &words.printing_allowed,
        "changes" => &words.changes_allowed,
        "copy" => &words.allow_copy,
        "screenReader" => &words.allow_reader,
        "plaintextMetadata" => &words.plaintext_metadata,
        _ => return None,
    })
}

/// `compression.color.abovePpi` as "Compression › Color images › above": the section, the group (`color`, `gray`,
/// `mono` images), then the setting.
pub(super) fn option_label(words: &PdfExportWords, path: &str) -> String {
    let mut parts = vec![section_of(path).title(words).as_str().to_owned()];
    let keys: Vec<&str> = path.split('.').collect();
    if let [_, group, _] = keys.as_slice() {
        parts.push(
            match *group {
                "color" => &words.color_images,
                "gray" => &words.gray_images,
                _ => &words.mono_images,
            }
            .as_str()
            .to_owned(),
        );
    }
    parts.push(leaf_label(words, path).map_or_else(|| humanize(keys.last().copied().unwrap_or(path)), |label| label.as_str().to_owned()));
    parts.join(words.path_separator.as_str())
}

/// `abovePpi` as "Above Ppi", for a setting without words.
fn humanize(key: &str) -> String {
    let mut out = String::new();
    for (at, c) in key.chars().enumerate() {
        if at == 0 {
            out.extend(c.to_uppercase());
        } else {
            if c.is_uppercase() {
                out.push(' ');
            }
            out.push(c);
        }
    }
    out
}

fn value_text(words: &PdfExportWords, shown: &Shown) -> String {
    match shown {
        Shown::Flag(true) => words.on.as_str().to_owned(),
        Shown::Flag(false) => words.off.as_str().to_owned(),
        Shown::Number(number) => number.to_string(),
        Shown::Text(text) => text.clone(),
        Shown::Choice { kind, id, label } => words.choice(kind, id, label).as_str().to_owned(),
        Shown::Flattener(name) => flattener_label(words, name).as_str().to_owned(),
        Shown::CustomFlattener => words.custom_flattener.as_str().to_owned(),
    }
}

/// One "Section › Setting: value" line for every setting of `settings` that differs from `base`, in the order of the
/// sections. Passwords are never part of the comparison.
pub fn differences(words: &PdfExportWords, settings: &PdfSettings, base: &PdfSettings) -> Vec<String> {
    changed_lines(words, settings, base, false)
}

/// [`differences`], with the flattener preset worded as the custom options that replace it while `custom_flattener`.
fn changed_lines(words: &PdfExportWords, settings: &PdfSettings, base: &PdfSettings, custom_flattener: bool) -> Vec<String> {
    let base = leaves(base);
    let mut shown = leaves(settings);
    if let Some((_, value)) = shown.iter_mut().find(|(path, _)| custom_flattener && *path == "flattenerPreset") {
        *value = Shown::CustomFlattener;
    }
    let mut diff: Vec<(&'static str, Shown)> =
        shown.into_iter().filter(|(path, shown)| base.iter().find(|(other, _)| other == path).is_none_or(|(_, held)| held != shown)).collect();
    diff.sort_by_key(|(path, _)| section_of(path));
    diff.iter()
        .map(|(path, shown)| words.difference.fill(&[("setting", option_label(words, path).as_str()), ("value", value_text(words, shown).as_str())]))
        .collect()
}

/// Why an artboard range was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RangeError {
    /// `part` is not a number from 1 to the artboard count.
    #[non_exhaustive]
    NotANumber {
        /// The part of the range.
        part: String,
    },
    /// A part of only a hyphen.
    #[non_exhaustive]
    NoNumber {
        /// The part of the range.
        part: String,
    },
    /// A part that runs from a larger number to a smaller one.
    #[non_exhaustive]
    Backwards {
        /// The part of the range.
        part: String,
    },
    /// No part at all.
    Empty,
}

/// Whether `text` (`"1-3, 5"`, 1-based; `all` for every artboard) names artboards of a document of `count`: each number
/// lies in `1..=count`, `3-` runs to the last, `-2` from the first, no part runs backwards.
pub(crate) fn check_range(text: &str, count: usize) -> Result<(), RangeError> {
    if text.trim().eq_ignore_ascii_case("all") {
        return Ok(());
    }
    let number = |part: &str, open: usize| -> Result<usize, RangeError> {
        let part = part.trim();
        if part.is_empty() {
            return Ok(open);
        }
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
            .filter(|n| (1..=count).contains(n))
            .ok_or_else(|| RangeError::NotANumber { part: part.to_owned() })
    };
    let mut any = false;
    for part in text.split(',').map(str::trim).filter(|part| !part.is_empty()) {
        let (from, to) = match part.replace('\u{2013}', "-").split_once('-') {
            Some((a, b)) if a.trim().is_empty() && b.trim().is_empty() => return Err(RangeError::NoNumber { part: part.to_owned() }),
            Some((a, b)) => (number(a, 1)?, number(b, count)?),
            None => {
                let n = number(part, 0)?;
                (n, n)
            }
        };
        if from > to {
            return Err(RangeError::Backwards { part: part.to_owned() });
        }
        any = true;
    }
    if any { Ok(()) } else { Err(RangeError::Empty) }
}
