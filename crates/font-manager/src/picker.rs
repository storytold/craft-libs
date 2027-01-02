//! [`FontPicker`]: the font family field of the type tool, the Character panel, the style panels and the Glyphs
//! panel. A text field that filters the installed families as the user types, with a list under it of family rows
//! drawn in their own face, favourites (stars), recent families at the top, an opt-in section for the emoji families,
//! class, feature and Appearance filters above the list and a "similar fonts" filter. Behaviour follows Photoshop's
//! font menu.

pub(crate) mod banner;
#[cfg(feature = "suite")]
#[path = "picker/empty_text_tests.rs"]
pub(crate) mod empty_text_tests;
pub(crate) mod rank;
pub(crate) mod rows;
#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use craft_behavior::nav::{StepResult, ValueAxes, ValueSteps, wheel_step};
use craft_behavior::{CancelReason, Codec, EditEvent, IconId, Mixed, NotAValue, PartKey, Sense, Value};
use craft_behavior::{GesturePhase, HitLevel, HitPriority, NavMove, Preview, WheelPhase};
use craft_font_catalog::Catalog;
use craft_host::Section;
use craft_theme::Srgba;
use craft_ui::buttons::{ControlPlace, IconButton, IconButtonStyle};
use craft_ui::contract::{
    Bind, Common, Component, Cx, Edit as _, EditResponse, Focus as _, InBar, Input, MeasureCx, Outcome, OverlayUi, Overlays as _, PaintUi, PartsCx,
    Pointer as _, Props as _, Remember as _, Role, SaveKey, Styled as _, WordSetCx as _, step_stop,
};
use craft_ui::controls::disclosure::{DisclosureGlyph, DropdownArrow};
use craft_ui::fonts::FontRef;
use craft_ui::list::{ListRow, ThumbSize, TrailingPart};
use craft_ui::primitives::{IconSpec, TextKey, TextOptions, TextRun};
use craft_ui::runtime::edit::PreviewWatch;
use craft_ui::runtime::env::{EnvView, Label, Word};
use craft_ui::runtime::memory::StageAccess;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::style::{ComponentStyle, Metrics, Stateful, States, StyleColor, StyleCx, SurfaceKind, SurfaceLook};
use craft_ui::text::{Adornment, FieldStyle, adorned_height, place, reserve};
use egui::{Rect, Response, Vec2};
use serde::{Deserialize, Serialize};

use crate::missing::MissingFontsWords;
use crate::panel::browse::SCAN_POLL_SECONDS;
pub use banner::FontPreviewBannerStyle;
pub use rank::FamilyInfos;
use rank::{Info, NameLanguage, shown_name};
#[doc(hidden)]
#[cfg(feature = "screen-testing")]
pub use rank::{rankings, replaced_reads_hold, table_reads};

#[cfg(feature = "suite")]
#[path = "picker/tooltip_texts_tests.rs"]
pub(crate) mod tooltip_texts_tests;

craft_ui::words! {
    /// The picker's words, English by default.
    #[non_exhaustive]
    pub struct FontPickerWords {
        search: "fontPicker.search" = "Search and select fonts";
        collapse_classes: "fontPicker.collapseClasses" = "Collapse Class and Tag List";
        variable_tip: "fontPicker.variableTip" = "Show Variable Fonts";
        recent: "fontPicker.recent" = "Recent";
        /// The `Plain` picker's heading over the recent families.
        recently_used: "fontPicker.recentlyUsed" = "Recently Used Fonts";
        /// The `Plain` picker's heading over every family.
        all_fonts: "fontPicker.allFonts" = "All Fonts";
        /// The `Plain` picker's heading over the families that cover the interface language's script, with `{script}` for
        /// the script's name.
        language_fonts: template "fontPicker.languageFonts" = "{script} Fonts";
        favorites: "fontPicker.favorites" = "Show favorite fonts";
        similar: "fontPicker.similar" = "Show similar fonts";
        variable: "fontPicker.variable" = "Show variable fonts";
        classes: "fontPicker.classes" = "Filter by class";
        all_classes: "fontPicker.allClasses" = "All Classes";
        /// The filter row's button that turns every filter off.
        clear: "fontPicker.clear" = "Clear";
        /// The active filters, in toolbar order, under the filter controls.
        filtering: template "fontPicker.filtering" = "Filtering {filters}";
        filtering_variable: "fontPicker.filteringVariable" = "Variable fonts";
        filtering_favorites: "fontPicker.filteringFavorites" = "Favorites";
        filtering_similar: "fontPicker.filteringSimilar" = "Similar fonts";
        /// A chosen Appearance property in the active filters, as `{property}: {value}`.
        filtering_property: template "fontPicker.filteringProperty" = "{property}: {value}";
        sample: "fontPicker.sample" = "Sample";
        /// The name of the preview banner, with `{family}` for the family it shows.
        preview_of: template "fontPicker.previewOf" = "Font preview: {family}";
        no_match: "fontPicker.noMatch" = "No matches found.";
        /// The name of a row's star, with `{row}` for the row's label.
        favorite: template "fontPicker.favorite" = "Favorite {row}";
        list: "fontPicker.list" = "Fonts";
        hide_classes: "fontPicker.hideClasses" = "Hide Font Classes";
        show_classes: "fontPicker.showClasses" = "Show Font Classes";
        no_similar: "fontPicker.noSimilar" = "No similar fonts: that font doesn't say what it looks like.";
        no_favorites: "fontPicker.noFavorites" = "No favorite fonts yet: click the star beside a font to add it.";
        no_match_filters: "fontPicker.noMatchFilters" = "No matches found.";
        information_loading: "fontPicker.informationLoading" = "Font information is loading.";
        /// Announced when the open list stops waiting on font information and lists fonts.
        list_ready: "fontPicker.listReady" = "The font list is ready.";
        serif: "fontPicker.classSerif" = "Serif";
        slab_serif: "fontPicker.classSlabSerif" = "Slab Serif";
        sans_serif: "fontPicker.classSansSerif" = "Sans Serif";
        script: "fontPicker.classScript" = "Script";
        monospace: "fontPicker.classMonospace" = "Monospace";
        handwritten: "fontPicker.classHandwritten" = "Handwritten";
        blackletter: "fontPicker.classBlackletter" = "Blackletter";
        decorative: "fontPicker.classDecorative" = "Decorative";
        show_styles: "fontPicker.showStyles" = "Show styles";
        hide_styles: "fontPicker.hideStyles" = "Hide styles";
        format_open_type: "fontPicker.formatOpenType" = "OpenType";
        format_true_type: "fontPicker.formatTrueType" = "TrueType";
        format_variable: "fontPicker.formatVariable" = "Variable";
        served: "fontPicker.served" = "Not installed";
        all_scripts: "fontPicker.allScripts" = "All Scripts";
        no_indic_preset: "fontPicker.noIndicPreset" = "No Indic preset";
        script_filter: "fontPicker.scriptFilter" = "Script";
        script_latin: "fontPicker.scriptLatin" = "Latin";
        script_east_asian: "fontPicker.scriptEastAsian" = "East Asian";
        script_japanese: "fontPicker.scriptJapanese" = "Japanese";
        script_thai: "fontPicker.scriptThai" = "Thai";
        script_devanagari: "fontPicker.scriptDevanagari" = "Devanagari";
        script_bengali: "fontPicker.scriptBengali" = "Bengali";
        script_gurmukhi: "fontPicker.scriptGurmukhi" = "Gurmukhi";
        script_gujarati: "fontPicker.scriptGujarati" = "Gujarati";
        script_odia: "fontPicker.scriptOdia" = "Odia";
        script_tamil: "fontPicker.scriptTamil" = "Tamil";
        script_telugu: "fontPicker.scriptTelugu" = "Telugu";
        script_kannada: "fontPicker.scriptKannada" = "Kannada";
        script_malayalam: "fontPicker.scriptMalayalam" = "Malayalam";
        indic_fonts: "fontPicker.indicFonts" = "Indic fonts";
        indic_noto_sans_devanagari: "fontPicker.indicNotoSansDevanagari" = "Noto Sans - Devanagari";
        indic_noto_serif_devanagari: "fontPicker.indicNotoSerifDevanagari" = "Noto Serif - Devanagari";
        indic_noto_sans_gujarati: "fontPicker.indicNotoSansGujarati" = "Noto Sans - Gujarati";
        indic_noto_serif_gujarati: "fontPicker.indicNotoSerifGujarati" = "Noto Serif - Gujarati";
        indic_noto_sans_south_indian: "fontPicker.indicNotoSansSouthIndian" = "Noto Sans - South Indian";
        indic_noto_serif_south_indian: "fontPicker.indicNotoSerifSouthIndian" = "Noto Serif - South Indian";
        any_kind: "fontPicker.anyKind" = "Any Kind";
        font_technology: "fontPicker.fontTechnology" = "Font Technology";
        preview_size: "fontPicker.previewSize" = "Font Preview Size";
        preview_small: "fontPicker.previewSmall" = "Small";
        preview_medium: "fontPicker.previewMedium" = "Medium";
        preview_large: "fontPicker.previewLarge" = "Large";
        /// The dropdown of the host's sample texts, beside the preview size.
        sample_text: "fontPicker.sampleText" = "Sample Text";
        /// The heading of the property rows, and the chip that opens them.
        appearance: "fontPicker.appearance" = "Appearance";
        /// The choice of a property row that filters nothing.
        any_property: "fontPicker.anyProperty" = "Any";
        weight: "fontPicker.weight" = "Weight";
        weight_light: "fontPicker.weightLight" = "Light";
        weight_regular: "fontPicker.weightRegular" = "Regular";
        weight_heavy: "fontPicker.weightHeavy" = "Heavy";
        width: "fontPicker.width" = "Width";
        width_narrow: "fontPicker.widthNarrow" = "Narrow";
        width_normal: "fontPicker.widthNormal" = "Normal";
        width_wide: "fontPicker.widthWide" = "Wide";
        /// The x-height row.
        height: "fontPicker.height" = "Height";
        contrast: "fontPicker.contrast" = "Contrast";
        grade_low: "fontPicker.gradeLow" = "Low";
        grade_medium: "fontPicker.gradeMedium" = "Medium";
        grade_high: "fontPicker.gradeHigh" = "High";
        case: "fontPicker.case" = "Case";
        case_standard: "fontPicker.caseStandard" = "Standard";
        case_caps_only: "fontPicker.caseCapsOnly" = "Caps Only";
        figures: "fontPicker.figures" = "Figures";
        figures_lining: "fontPicker.figuresLining" = "Lining";
        figures_oldstyle: "fontPicker.figuresOldstyle" = "Oldstyle";
        /// The similar-fonts chip, with `{family}` for the reference family.
        similar_to: template "fontPicker.similarTo" = "≈ {family}";
        /// The `Toolbar` layout's line naming the reference family of Show Similar Fonts, with `{family}` for it.
        similar_view: template "fontPicker.similarView" = "Similar to {family}…";
        /// The same line when other filters are on too, with `{filtering}` for their "Filtering …" summary.
        similar_view_filtering: template "fontPicker.similarViewFiltering" = "Similar to {family}… {filtering}";
        clear_similar: "fontPicker.clearSimilar" = "Clear Similar Fonts";
        /// The name of a row's show-similar action, with `{row}` for the row's label.
        show_similar: template "fontPicker.showSimilar" = "Show fonts similar to {row}";
        /// The field's text while the installed fonts are still being read.
        loading: "fontPicker.loading" = "Loading fonts…";
    }
}

/// Photoshop's font classes, in its filter menu order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FontClass {
    /// Serif faces.
    Serif,
    /// Slab serif faces.
    SlabSerif,
    /// Sans serif faces.
    SansSerif,
    /// Script faces.
    Script,
    /// Monospaced faces.
    Monospace,
    /// Handwritten faces.
    Handwritten,
    /// Blackletter faces.
    Blackletter,
    /// Decorative faces.
    Decorative,
}

impl FontClass {
    /// Every class, in menu order.
    pub const ALL: [FontClass; 8] = [
        FontClass::Serif,
        FontClass::SlabSerif,
        FontClass::SansSerif,
        FontClass::Script,
        FontClass::Monospace,
        FontClass::Handwritten,
        FontClass::Blackletter,
        FontClass::Decorative,
    ];

    /// The class of a family from its PANOSE and OS/2 data, else from its name; `None` when the
    /// face can't be read.
    pub fn of(catalog: &Catalog, family: &str) -> Option<FontClass> {
        rank::class_of(catalog, family)
    }
}

/// Photoshop's Font Preview Size (Type › Font Preview Size): how large the sample in each row is,
/// or none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FontPreviewSize {
    /// No sample and no format badge in the rows.
    None,
    /// A small sample.
    Small,
    /// A medium sample (the default).
    #[default]
    Medium,
    /// A large sample.
    Large,
    /// An extra large sample.
    ExtraLarge,
    /// A huge sample.
    Huge,
}

impl FontPreviewSize {
    /// The nearest thumbnail setting; `ThumbSize::None` for no sample. The three largest sizes share the large setting.
    /// The picker's rows do not take their heights from it: they grow in steps of a plain row ([`FontPicker`]'s style).
    pub fn thumb(self) -> ThumbSize {
        match self {
            FontPreviewSize::None => ThumbSize::None,
            FontPreviewSize::Small => ThumbSize::Small,
            FontPreviewSize::Medium => ThumbSize::Medium,
            FontPreviewSize::Large | FontPreviewSize::ExtraLarge | FontPreviewSize::Huge => ThumbSize::Large,
        }
    }
}

/// A sample text the host offers in the Sample Text dropdown: the key the settings keep, its name in the dropdown and
/// the text every sample shows while it is chosen.
#[derive(Clone, Debug)]
pub struct SampleText<'a> {
    key: &'a str,
    label: Label,
    text: &'a str,
}

impl<'a> SampleText<'a> {
    /// The sample text `key` named `label`, showing `text`.
    pub fn new(key: &'a str, label: impl Into<Label>, text: &'a str) -> Self {
        SampleText { key, label: label.into(), text }
    }
}

/// The sample text the settings keep the key of, else the first of `texts`; `None` when the host offers none.
fn chosen_sample<'s, 'a>(texts: &'s [SampleText<'a>], settings: Option<&FontPickerSettings>) -> Option<&'s SampleText<'a>> {
    let key = settings.and_then(|s| s.sample_text.as_deref());
    texts.iter().find(|text| Some(text.key) == key).or_else(|| texts.first())
}

/// Coverage from the face: Latin, the basic Latin letters in the cmap; East Asian, the CJK Windows code pages
/// (JIS, Simplified/Traditional Chinese, Wansung, Johab) or CJK ideographs/kana/Hangul when no code pages are declared;
/// Japanese, the OS/2 kana or CJK unicode-range bits or the JIS code page bit, or a Japanese family name; Thai, U+0E01
/// and U+0E32 in the cmap; an Indic script, its letter KA and vowel sign AA in the cmap. Read lazily like the class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FontScript {
    /// The basic Latin letters.
    Latin,
    /// Chinese, Japanese or Korean fonts.
    EastAsian,
    /// Japanese kana and CJK.
    Japanese,
    /// Thai.
    Thai,
    /// Devanagari.
    Devanagari,
    /// Bengali.
    Bengali,
    /// Gurmukhi.
    Gurmukhi,
    /// Gujarati.
    Gujarati,
    /// Odia.
    Odia,
    /// Tamil.
    Tamil,
    /// Telugu.
    Telugu,
    /// Kannada.
    Kannada,
    /// Malayalam.
    Malayalam,
}

impl FontScript {
    /// Every script the script row can offer, in order.
    pub const ALL: [FontScript; 13] = [
        FontScript::Latin,
        FontScript::EastAsian,
        FontScript::Japanese,
        FontScript::Thai,
        FontScript::Devanagari,
        FontScript::Bengali,
        FontScript::Gurmukhi,
        FontScript::Gujarati,
        FontScript::Odia,
        FontScript::Tamil,
        FontScript::Telugu,
        FontScript::Kannada,
        FontScript::Malayalam,
    ];

    /// The script other than Latin that the picker reads and `language` (a code such as `ja`, `zh-Hant` or `pa-Arab`)
    /// is written in: its script subtag when it has one, else its language's usual script. `None` for a language
    /// written in Latin or in a script the picker does not read.
    pub fn of_language(language: &str) -> Option<FontScript> {
        // A single-character subtag starts an extension or private use, whose subtags name no script.
        let mut subtags = language.split(['-', '_']).take_while(|tag| tag.len() != 1);
        let primary = subtags.next().unwrap_or_default().to_ascii_lowercase();
        if let Some(script) = subtags.find(|tag| tag.len() == 4 && tag.chars().all(|c| c.is_ascii_alphabetic())) {
            return match script.to_ascii_lowercase().as_str() {
                "hans" | "hant" | "hani" | "hanb" | "hang" | "kore" => Some(FontScript::EastAsian),
                "jpan" | "hrkt" | "hira" | "kana" => Some(FontScript::Japanese),
                "thai" => Some(FontScript::Thai),
                "deva" => Some(FontScript::Devanagari),
                "beng" => Some(FontScript::Bengali),
                "guru" => Some(FontScript::Gurmukhi),
                "gujr" => Some(FontScript::Gujarati),
                "orya" => Some(FontScript::Odia),
                "taml" => Some(FontScript::Tamil),
                "telu" => Some(FontScript::Telugu),
                "knda" => Some(FontScript::Kannada),
                "mlym" => Some(FontScript::Malayalam),
                _ => None,
            };
        }
        match primary.as_str() {
            "zh" | "ko" | "yue" => Some(FontScript::EastAsian),
            "ja" => Some(FontScript::Japanese),
            "th" => Some(FontScript::Thai),
            "hi" | "mr" | "ne" | "sa" | "kok" | "mai" => Some(FontScript::Devanagari),
            "bn" | "as" => Some(FontScript::Bengali),
            "pa" => Some(FontScript::Gurmukhi),
            "gu" => Some(FontScript::Gujarati),
            "or" => Some(FontScript::Odia),
            "ta" => Some(FontScript::Tamil),
            "te" => Some(FontScript::Telugu),
            "kn" => Some(FontScript::Kannada),
            "ml" => Some(FontScript::Malayalam),
            _ => None,
        }
    }
}

/// A quick filter for Noto Sans or Noto Serif families covering an Indic script group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum IndicFontPreset {
    /// Noto Sans families covering Devanagari.
    NotoSansDevanagari,
    /// Noto Serif families covering Devanagari.
    NotoSerifDevanagari,
    /// Noto Sans families covering Gujarati.
    NotoSansGujarati,
    /// Noto Serif families covering Gujarati.
    NotoSerifGujarati,
    /// Noto Sans families covering a South Indian script.
    NotoSansSouthIndian,
    /// Noto Serif families covering a South Indian script.
    NotoSerifSouthIndian,
}

impl IndicFontPreset {
    /// Every preset, in display order.
    pub const ALL: [IndicFontPreset; 6] = [
        IndicFontPreset::NotoSansDevanagari,
        IndicFontPreset::NotoSerifDevanagari,
        IndicFontPreset::NotoSansGujarati,
        IndicFontPreset::NotoSerifGujarati,
        IndicFontPreset::NotoSansSouthIndian,
        IndicFontPreset::NotoSerifSouthIndian,
    ];

    fn family_prefix(self) -> &'static str {
        match self {
            IndicFontPreset::NotoSansDevanagari | IndicFontPreset::NotoSansGujarati | IndicFontPreset::NotoSansSouthIndian => "Noto Sans",
            IndicFontPreset::NotoSerifDevanagari | IndicFontPreset::NotoSerifGujarati | IndicFontPreset::NotoSerifSouthIndian => "Noto Serif",
        }
    }

    pub(super) fn scripts(self) -> &'static [FontScript] {
        const DEVANAGARI: &[FontScript] = &[FontScript::Devanagari];
        const GUJARATI: &[FontScript] = &[FontScript::Gujarati];
        const SOUTH_INDIAN: &[FontScript] = &[FontScript::Tamil, FontScript::Telugu, FontScript::Kannada, FontScript::Malayalam];
        match self {
            IndicFontPreset::NotoSansDevanagari | IndicFontPreset::NotoSerifDevanagari => DEVANAGARI,
            IndicFontPreset::NotoSansGujarati | IndicFontPreset::NotoSerifGujarati => GUJARATI,
            IndicFontPreset::NotoSansSouthIndian | IndicFontPreset::NotoSerifSouthIndian => SOUTH_INDIAN,
        }
    }

    pub(super) fn family_matches(self, family: &str) -> bool {
        family.get(..self.family_prefix().len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(self.family_prefix()))
    }
}

/// A grade of a font property, from least to most: for weight light, regular and heavy; for width narrow, normal and
/// wide; for height and contrast low, medium and high.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Grade {
    /// The least: light, narrow or low.
    Low,
    /// The middle: regular, normal or medium.
    Medium,
    /// The most: heavy, wide or high.
    High,
}

/// Whether a face has small letters of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FontCase {
    /// Capitals and small letters.
    Standard,
    /// Capitals only: each small letter is missing or draws as its capital.
    CapsOnly,
}

/// The style of a face's default figures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FontFigures {
    /// Figures as tall as the capitals.
    Lining,
    /// Figures near the x-height, some rising or falling past it.
    Oldstyle,
}

/// The Appearance filter: each property chosen keeps only the families that have it, and the chosen properties
/// combine. Nothing chosen keeps every family. The grades are the picker's own thresholds:
///
/// - weight: a family has a grade when any of its faces does; light below 350, regular 350 to 549, heavy 550 and up;
/// - width: a family has a grade when any of its faces does; narrow below 97.5% of normal, normal up to 102.5%, wide
///   above;
/// - height: the regular face's x-height (`OS/2` `sxHeight`, else the top of `x`) per em; low below 0.45, medium below
///   0.52, high from 0.52;
/// - contrast: the regular face's thickest stroke of `o` over its thinnest, from the boxes of its outer and inner
///   contours; low below 1.5, medium below 3, high from 3; without a measurable `o`, the PANOSE contrast digit of a
///   Latin text face (2 to 4 low, 5 to 7 medium, 8 and 9 high);
/// - case: caps only when every capital A to Z is mapped and every small letter is missing, maps to its capital's
///   glyph or draws its capital's box; standard when a comparable pair has different boxes. Without every capital
///   or with an unavailable outline comparison and no differing pair, the family is left out of both case filters;
/// - figures: oldstyle when the top of `0` is below halfway between the x-height and the cap height (`sCapHeight`,
///   else the top of `H`), lining otherwise. A face whose cap height is not above its x-height is left out of both
///   figures filters.
///
/// A family the property cannot be read for is left out while the property is chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct FontProperties {
    /// Only families with a face of this weight.
    pub weight: Option<Grade>,
    /// Only families with a face of this width.
    pub width: Option<Grade>,
    /// Only families of this x-height.
    pub height: Option<Grade>,
    /// Only families of this stroke contrast.
    pub contrast: Option<Grade>,
    /// Only families of this case.
    pub case: Option<FontCase>,
    /// Only families with these default figures.
    pub figures: Option<FontFigures>,
}

impl FontProperties {
    /// Whether any property is chosen.
    pub fn any(&self) -> bool {
        self.weight.is_some()
            || self.width.is_some()
            || self.height.is_some()
            || self.contrast.is_some()
            || self.case.is_some()
            || self.figures.is_some()
    }
}

/// A family set the host gives (VectorCraft: Document, Recently Added), one filter toggle each. An `ordered` set that
/// is on lists in its own order. A disabled set's toggle is off and dimmed, with its hint as the reason. The sets of a
/// [`menu`](FamilySet::menu) share one dropdown in place of toggles, for hosts with many of them (the collections and
/// tags of a font library).
pub struct FamilySet<'a> {
    key: &'a str,
    label: Label,
    hint: Option<Label>,
    families: &'a [String],
    ordered: bool,
    enabled: bool,
    menu: Option<Label>,
    section: Option<Label>,
    series: Option<u8>,
}

impl<'a> FamilySet<'a> {
    /// The set `key` named `label` over `families`.
    pub fn new(key: &'a str, label: impl Into<Label>, families: &'a [String]) -> Self {
        FamilySet { key, label: label.into(), hint: None, families, ordered: false, enabled: true, menu: None, section: None, series: None }
    }

    /// Lists the set in the dropdown named `menu`, with the other sets given the same name, instead of as a toggle of
    /// its own. One set of a dropdown filters at a time, the first one on in the host's order; its first entry, Any, turns them
    /// all off. Both filter layouts show it.
    pub fn menu(mut self, menu: impl Into<Label>) -> Self {
        self.menu = Some(menu.into());
        self
    }

    /// The heading the set is listed under in its [`menu`](FamilySet::menu). Consecutive sets of one section share it.
    pub fn section(mut self, section: impl Into<Label>) -> Self {
        self.section = Some(section.into());
        self
    }

    /// Marks the set in its [`menu`](FamilySet::menu) with a swatch of the theme's categorical color `index`. An index
    /// past the last color starts over at the first.
    pub fn series(mut self, index: u8) -> Self {
        self.series = Some(index);
        self
    }

    /// The reason shown while the set is disabled.
    pub fn hint(mut self, hint: impl Into<Label>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Lists the set in its own order while it is on.
    pub fn ordered(mut self) -> Self {
        self.ordered = true;
        self
    }

    /// Whether the set's toggle can be turned on.
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// The name of its menu. Menus are the same when their names read the same, however each label holds its text.
    fn menu_name(&self) -> Option<&str> {
        self.menu.as_ref().map(Label::as_str)
    }

    /// The set's families in ASCII lowercase, each with its first place in the set. A host may give canonical lowercase
    /// names, so case does not matter: look a family up by its lowercase name.
    fn places(&self) -> HashMap<String, usize> {
        let mut places = HashMap::with_capacity(self.families.len());
        for (at, family) in self.families.iter().enumerate() {
            places.entry(family.to_ascii_lowercase()).or_insert(at);
        }
        places
    }
}

/// Named layout of the list's filter area. `Toolbar`: the toggle row and class column. `Chips`: rows of chip toggles
/// (the script row; Favorites, the host sets, Any Kind and the classes; Font Technology and Variable; the Font
/// Preview Size row).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum FilterLayout {
    /// The toggle row and class column.
    #[default]
    Toolbar,
    /// Rows of chip toggles.
    Chips,
}

/// What narrows the list. Every filter off shows every installed family.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FontFilters {
    /// Only families of this class (`None`: All Classes).
    pub class: Option<FontClass>,
    /// Only starred families.
    pub favorites: bool,
    /// Only variable fonts.
    pub variable: bool,
    /// The reference family of Show Similar Fonts, most alike first ([`SIMILAR_COUNT`] of them); `None` is off.
    pub similar: Option<String>,
    /// Only families whose regular face covers the script.
    pub script: Option<FontScript>,
    /// The chosen Noto Indic family and script preset.
    pub indic_preset: Option<IndicFontPreset>,
    /// Keys of the host family sets that are on; each keeps only its families.
    pub sets: Vec<String>,
    /// The Appearance filter.
    pub properties: FontProperties,
}

impl FontFilters {
    /// Whether any filter narrows the list (Clear is enabled).
    pub fn any(&self) -> bool {
        self.class.is_some()
            || self.favorites
            || self.variable
            || self.similar.is_some()
            || self.script.is_some()
            || self.indic_preset.is_some()
            || !self.sets.is_empty()
            || self.properties.any()
    }

    /// Clear: every filter off.
    pub fn clear(&mut self) {
        *self = FontFilters::default();
    }
}

/// How many families "similar fonts" shows.
pub const SIMILAR_COUNT: usize = 30;

/// The picker's remembered state: starred families and the most recent picks, one settings
/// section shared by every picker of the app (`[font_picker]`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct FontPickerSettings {
    /// Starred families, in star order.
    pub favorites: Vec<String>,
    /// Most recent first, at most [`FontPickerSettings::recent_limit`]. Steps of a closed field that follow one another
    /// ([`FontPick::Step`]) add one family, the last one they picked, and none when they end on a host row. When something
    /// else changes this list between two steps, the family of the earlier step stays.
    pub recent: Vec<String>,
    /// How many recent families the list shows (Photoshop: Number of Recent Fonts to Display, 10).
    pub recent_limit: usize,
    /// How large the sample in each row is.
    pub preview: FontPreviewSize,
    /// Show family names in English rather than their own language (Type › Show Font Names in English).
    pub names_in_english: bool,
    /// Row samples and the banner paint black type on a white paper fill, in every theme.
    pub samples_on_white: bool,
    /// The key of the sample text chosen in the Sample Text dropdown; without one, or with a key the host no longer
    /// offers, the first of the host's sample texts.
    pub sample_text: Option<String>,
    /// The browse list (nothing typed, no filter on) lists the families that cover the interface language's script as
    /// a group under the recents, then every family as without it ([`FontScript::of_language`]). An interface in a
    /// language written in Latin, or in a script the picker does not read, lists as without it. Off by default.
    pub language_fonts_first: bool,
}

impl Default for FontPickerSettings {
    fn default() -> Self {
        FontPickerSettings {
            favorites: Vec::new(),
            recent: Vec::new(),
            recent_limit: 10,
            preview: FontPreviewSize::default(),
            names_in_english: false,
            samples_on_white: false,
            sample_text: None,
            language_fonts_first: false,
        }
    }
}

impl Section for FontPickerSettings {
    const KEY: &'static str = "font_picker";
}

impl FontPickerSettings {
    /// Put `family` first in the recents, dropping a duplicate and anything past the limit.
    // pc: crates/ui-egui/src/app.rs `note_recent_font`.
    pub fn note_recent(&mut self, family: &str) {
        self.recent.retain(|f| f != family);
        self.recent.insert(0, family.to_owned());
        self.recent.truncate(self.recent_limit);
    }

    /// Star or unstar `family`.
    pub fn set_favorite(&mut self, family: &str, on: bool) {
        let starred = self.favorites.iter().any(|f| f == family);
        if on && !starred {
            self.favorites.push(family.to_owned());
        } else if !on {
            self.favorites.retain(|f| f != family);
        }
    }
}

/// The format of a family's fonts, shown as a badge on its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FontFormat {
    /// CFF or composite outlines.
    OpenType,
    /// TrueType outlines.
    TrueType,
    /// Any face of the family is variable.
    Variable,
}

impl FontFormat {
    /// The badge text: "O", "TT" or "VAR".
    pub fn badge(self) -> &'static str {
        match self {
            FontFormat::OpenType => "O",
            FontFormat::TrueType => "TT",
            FontFormat::Variable => "VAR",
        }
    }
}

/// One row of the list, for apps that draw their own list from the picker's filtering ([`family_rows`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FamilyRow {
    /// The family as the catalog names it.
    pub family: String,
    /// The name shown: the family's name in the UI language unless `names_in_english`.
    pub shown: String,
    /// The family is a favourite.
    pub starred: bool,
    /// The family's class; `None` for a served row and a family no class fits.
    pub class: Option<FontClass>,
    /// The family's format; `None` only for a served row.
    pub format: Option<FontFormat>,
    /// How many styles the family has.
    pub styles: usize,
    /// The row is in the Recent group at the top.
    pub recent: bool,
    /// The row is in the group of the interface language's families under the recents
    /// ([`FontPickerSettings::language_fonts_first`]); the family is listed again below the group.
    pub language_group: bool,
    /// The row is in the emoji section after the recents ([`FontPicker`]'s `emoji_section`); the family is not listed
    /// again below it.
    pub(crate) emoji: bool,
}

/// The families `listing` would show, in list order: recents first (when the query is empty and no filter is on),
/// then, under [`FontPickerSettings::language_fonts_first`], the families that cover `language`'s script, then the
/// matching families, the best match first and ties in the order of `language` (its code, `ja`, `pt-BR`).
/// For apps that draw their own list from the picker's filtering. `infos` is [`FamilyInfos::of`] of `catalog`, built
/// again by the app when the catalog's generation moves.
///
/// Font files the list needs read are read on the calling thread and kept in `infos`. With
/// [`FontPickerSettings::language_fonts_first`] on, a `language` that has a script ([`FontScript::of_language`]) and
/// nothing typed or filtered, the first call with `infos` reads the regular face of every listed family, so an app
/// should not make that call on its UI thread.
pub fn family_rows(
    catalog: &Arc<Catalog>,
    infos: &FamilyInfos,
    query: &str,
    settings: Option<&FontPickerSettings>,
    filters: &FontFilters,
    sets: &[FamilySet<'_>],
    language: &str,
) -> Vec<FamilyRow> {
    let (folder, collator) = (craft_i18n::Folder::new(language), craft_i18n::Collator::new(language));
    let listing = rank::Listing { query, search_styles: false, settings, filters, language, served: &[], sets, emoji: false };
    rank::list(catalog, infos, &listing, &rank::Language { folder: &folder, collator: &collator }, true).0
}

/// The family data of `catalog` for the component `cx`: kept across passes while the catalog and its generation are unchanged.
pub(super) fn infos_of(ctx: &egui::Context, id: egui::Id, catalog: &Catalog) -> Arc<FamilyInfos> {
    craft_ui::runtime::derived::derived(ctx, id, &(catalog.id(), catalog.generation()), || FamilyInfos::of(catalog))
}

/// How a [`FontPicker`] lays out its list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum FontPickerKind {
    /// The library picker: stars, recents, filters and the class column.
    #[default]
    Library,
    /// Word's plain font box: recent fonts, actions and all fonts.
    Plain,
}

/// What a click on the name of a closed [`FontPicker`] does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum NameClick {
    /// The kind's own: the library picker opens the list on every family and selects the name; the `Plain` box
    /// selects the name on the click that focuses the field, without opening the list, and later clicks place the
    /// caret.
    #[default]
    ByKind,
    /// Opens the list on every family and selects the name in either kind, so typing still replaces it (a slide
    /// editor's font box, which opens on a click).
    OpensList,
}

/// What the note of a shown font that is not installed advises.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum MissingAdvice {
    /// The note alone.
    #[default]
    None,
    /// The note, then the advice to add the font file with the host's Add Font row.
    AddFont,
}

/// A group of host rows listed above the catalogue families, under an optional heading.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct HostFontGroup<'a> {
    /// The group's heading, if it has one.
    pub heading: Option<Label>,
    /// The group's rows, in order.
    pub rows: &'a [HostFontRow],
}

impl<'a> HostFontGroup<'a> {
    /// A group of `rows` under `heading`.
    pub fn new(heading: Option<Label>, rows: &'a [HostFontRow]) -> Self {
        HostFontGroup { heading, rows }
    }
}

/// A row the host adds to the picker: a face, an action or a notice.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct HostFontRow {
    /// The key `host_picked` reports when the row is run.
    pub key: String,
    /// The row's name.
    pub name: Label,
    /// What the row is.
    pub kind: HostFontKind,
}

impl HostFontRow {
    /// A face row; it shows its sample in `face` when given.
    pub fn face(key: impl Into<String>, name: impl Into<Label>, face: Option<FontRef>) -> Self {
        HostFontRow { key: key.into(), name: name.into(), kind: HostFontKind::Face(face) }
    }

    /// An action row; it runs and picks no family.
    pub fn action(key: impl Into<String>, name: impl Into<Label>) -> Self {
        HostFontRow { key: key.into(), name: name.into(), kind: HostFontKind::Action }
    }

    /// A notice row: disabled text.
    pub fn notice(name: impl Into<Label>) -> Self {
        HostFontRow { key: String::new(), name: name.into(), kind: HostFontKind::Notice }
    }
}

/// What a [`HostFontRow`] is.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum HostFontKind {
    /// A face to pick, with the face its sample shows in.
    Face(Option<FontRef>),
    /// An action that runs and picks no family.
    Action,
    /// Disabled text.
    Notice,
}

/// How a family or a host row of a [`FontPicker`] was picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FontPick {
    /// A row of the open list: a click on it, or Enter or Tab on it while no name is typed. While text is typed, Enter or
    /// Tab picks the row of the host, or with [`FontPicker::search_styles`] the row of a style. There, the whole name of
    /// the style's family, also as the list shows it, counts as [`Typed`](Self::Typed) until an arrow key is pressed.
    Row,
    /// A typed name, also when Enter or Tab commits it on the row the list found for it.
    Typed,
    /// A step of the closed field with an arrow key or the wheel. A wheel gesture picks a family when it ends, and a host
    /// row as soon as it reaches one. Steps that follow one another are one run. It goes on while the field keeps the
    /// focus, or without the focus while the pointer stays over the field. Another family or a host row that the host sets
    /// ends it, and so does a pick from the list or by name.
    Step,
}

/// What a [`FontPicker`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct FontPickerOutput {
    /// The field's edit: a pick commits the family.
    pub edit: EditResponse<String>,
    /// The style a row pick picked: a style row's own style, or for a family row the family's first listed style
    /// (the first style row under its chevron). `None` for a family picked any other way (a typed name, also when
    /// Enter or Tab commits it on the list's lead row; the wheel or arrows on the closed field) and for a family the
    /// catalog has no faces of.
    pub picked_style: Option<String>,
    /// The family the pointer or the keyboard has rested on, for the host to fetch it when it is served.
    pub rested: Option<String>,
    /// A family was picked: Enter or a click on a row, Enter on the exact typed name, or the wheel or arrows on the
    /// closed field. The picker has already recorded it in [the recent families](FontPickerSettings::recent).
    pub picked: Option<String>,
    /// How `picked` or `host_picked` was picked; `None` in a pass that reports neither, and for a family that a reset of
    /// the binding put back.
    pub picked_by: Option<FontPick>,
    /// What this pass did to the live preview of the selected text: the family under the pointer or the keyboard row
    /// of the open list (Photoshop previews on hover). It ends when the pointer leaves the rows, the list closes
    /// (Escape, a press outside) or a row is picked. The field's value and text stay.
    pub preview: Preview<String>,
    /// The style the live preview shows while the lead is on a style row of an expanded family; `None` while it
    /// shows a family row, which previews the family's own style. Set in the pass that reports `preview`.
    pub preview_style: Option<String>,
    /// The index of the action row picked, in the `actions` the host gave.
    pub action: Option<usize>,
    /// The key of the host face or action row run in this pass; a host pick does not write the `family` binding.
    pub host_picked: Option<String>,
}

impl Outcome for FontPickerOutput {
    type Value = String;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// The text part.
const TEXT: PartKey = PartKey::new("text");
/// The chevron that opens and closes the list.
const CHEVRON: PartKey = PartKey::new("chevron");
/// The mark before the chevron of a shown font that is not installed; its tooltip is the note.
const WARNING: PartKey = PartKey::new("missing");
const WARNING_ICON: &str = "warning_filled";
/// The popup the chevron and Alt+Down toggle.
const POPUP: &str = "list";
/// The Show Similar part at the end of a family row, in the `Chips` layout.
const SIMILAR: TrailingPart = TrailingPart::new(0);
/// The share of the preview banner's band the sample's em takes.
const SAMPLE_EM: f32 = 0.7;
/// The list's samples from Small to Huge: the row's height in plain rows, the share of it the sample's band takes and
/// the share the sample's em takes. Capitals are about 0.72 em, so they grow from about 0.4 of the row to 0.6 from Large
/// on; a larger em would leave the band no room under the baseline for descenders, and `faces::sample_line` would shrink
/// the sample.
const LIST_SAMPLES: [(f32, f32, f32); 5] = [(1.0, 0.8, 0.58), (1.0, 1.0, 0.73), (1.3, 1.0, 0.86), (1.7, 1.0, 0.86), (2.6, 1.0, 0.86)];
/// The widest family names in common use, which the field's width is sized by.
const NAME_SAMPLE: &str = "Source Sans Pro Semibold Condensed";

fn text_key() -> TextKey<String> {
    TextKey::new(TEXT)
}

/// The family field's text: the family's name in the interface language, and a typed name read back as a family.
#[derive(Clone)]
struct FamilyCodec {
    infos: Arc<FamilyInfos>,
    language: String,
    /// A typed name that is no installed family is a value too (Word's font box applies it as typed).
    free: bool,
    /// The name of the host row shown as the field's value, which stands in for the family's name.
    host: Option<String>,
}

impl Codec for FamilyCodec {
    type Value = String;

    fn format(&self, family: &String) -> String {
        if let Some(name) = &self.host {
            return name.clone();
        }
        let language = NameLanguage::new(&self.language);
        self.infos.families.get(family).map_or_else(|| family.clone(), |info| shown_name(info, family, &language, false))
    }

    /// A family whose name, shown or in the catalog, is the text apart from case; for a `free` codec, else the
    /// trimmed text when it is not empty.
    fn parse(&self, text: &str, _: &String) -> Result<String, NotAValue> {
        let wanted = text.trim().to_lowercase();
        let language = NameLanguage::new(&self.language);
        let named = |(family, info): (&String, &Info)| {
            (family.to_lowercase() == wanted || shown_name(info, family, &language, false).to_lowercase() == wanted).then(|| family.clone())
        };
        match self.infos.families.iter().find_map(named) {
            Some(family) => Ok(family),
            None if self.free && !wanted.is_empty() => Ok(text.trim().to_owned()),
            None => Err(NotAValue),
        }
    }

    fn sample(&self, current: &String) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Owned(format!("{}{}", NAME_SAMPLE, self.format(current)))
    }
}

/// The field's text while the installed fonts are still being read: the loading words, whatever the family.
#[derive(Clone)]
struct Loading(Label);

impl Codec for Loading {
    type Value = String;

    fn format(&self, _: &String) -> String {
        self.0.as_str().to_owned()
    }

    fn parse(&self, _: &str, _: &String) -> Result<String, NotAValue> {
        Err(NotAValue)
    }
}

/// What the picker keeps between passes: the draft the list was last filtered for, the family the list previews,
/// whether the class column is hidden, the watch that reports a preview the picker stopped showing, and, for the open
/// list only, the highlighted family, the families whose styles show and the families already reported as rested. The
/// room the class column took and the width of the column and list are kept for the picker's lifetime.
#[derive(Clone, Default)]
struct Typing {
    /// Armed while a preview shows: the picker's eviction then ends the preview it proposed.
    watch: PreviewWatch,
    draft: Option<String>,
    lead: Option<String>,
    /// The style of the style row the lead previews; `None` on a family row.
    lead_style: Option<String>,
    /// The row on which the pointer proposed the lead's family, so its preview ends when the pointer leaves the rows or the
    /// row leaves the list. `None` for a family that the keys led.
    lead_row: Option<rows::SlotKey>,
    /// The row under the pointer whose preview waits to be reported as rested, and the time in seconds at which the wait
    /// ends.
    rest_wait: Option<(rows::SlotKey, f64)>,
    /// The family of the last family row the lead moved to while the list is open, kept after its preview ends: the
    /// family row the pointer last hovered or the keys last reached, which Show Similar Fonts takes as its reference.
    /// A host or action row leaves it on the earlier family.
    highlight: Option<String>,
    /// What moved the highlight in the style search whose rows have this stamp; another query or filter starts over.
    search_lead: (u64, SearchLead),
    /// The pointer was over the open list's rows in the last pass.
    over_rows: bool,
    hide_classes: bool,
    /// The room the class column took when it last showed, across (with the gap after it) and down: the similar view
    /// gives it to the list, so collapsing the column there keeps the menu's rect, and so does hiding the column.
    classes_room: Option<egui::Vec2>,
    /// How wide the class column and the list were together in the last pass: the toolbar's summary line is cut there.
    rows_width: Option<f32>,
    /// The fixed menu controls and a usable minimum list height measured on the last shown pass.
    popup_floor: Option<egui::Vec2>,
    /// The open list no longer brings the current row into view: its height stands, or a search began. False while it
    /// is closed.
    current_shown: bool,
    /// How high the list was in the last pass that brought the current row into view.
    list_height: f32,
    /// The stamp of the search results whose first row was brought into view. None without a query.
    search_shown: Option<u64>,
    /// The `Chips` layout's Appearance chip is on, so the property dropdowns show.
    properties_open: bool,
    expanded: Arc<Vec<String>>,
    rested: HashSet<String>,
    /// The field had the focus in its last update.
    focused: bool,
    /// Counts up in each pass in which the focus came to the field or left it, and in each in which the field had neither
    /// the focus nor the pointer over it. Steps with the same count can be one run.
    stay: u32,
    /// The closed field's arrow and wheel input that waits to replay in a later pass, at most [`MAX_QUEUED_INPUTS`] and
    /// one wheel end without steps after them. While the filtered order waits on font reads, it holds the input of every
    /// pass until the reads finish.
    steps: Vec<ClosedInput>,
    /// `steps` were deferred with the stops ready, only to keep two edits apart, so they replay after the focus leaves;
    /// steps that wait on font information do not.
    steps_ready: bool,
    steps_origin: Option<(Option<String>, Option<String>)>,
    /// `steps_origin` holds a family the replay wrote, so a host that clears its host row for it has not changed it.
    steps_origin_family: bool,
    discard_wheel: bool,
    /// The last wheel share the closed field took is one of a gesture that goes on. `steps` does not tell: parts of a
    /// notch and the input past a full queue are not in it.
    wheel_running: bool,
    /// The count [`Self::stay`] from the pass whose input made the last step: an arrow key that moved, or the first notch
    /// of a gesture that moved.
    step_stay: u32,
    /// The run of steps that the next step of the closed field goes on with.
    step_run: Option<StepRun>,
    /// The open list waited on font information in the last pass, so its loading and its result are announced once.
    loading: bool,
    /// The face whose unavailable preview the open list's banner announced last, so it is announced once.
    unavailable: Option<String>,
}

/// Steps of the closed field that follow one another, and the recent families around them.
#[derive(Clone)]
struct StepRun {
    /// The family the last step picked.
    family: String,
    /// The family in the binding and the host's row, as the last step left them or as the host has given them since. A
    /// host that writes its value itself gives the family from before the step until it has taken the step's.
    given: (Option<String>, Option<String>),
    /// The recent families from before the first step.
    before: Vec<String>,
    /// The recent families the last step left.
    after: Vec<String>,
    /// The last step's [`Typing::step_stay`].
    stay: u32,
}

/// What last moved the highlight of a style search off the first result, where every search starts.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SearchLead {
    /// Nothing yet: the first Down selects the first result, and Enter on a family's whole name commits that name.
    #[default]
    First,
    /// The pointer or a Page key: the next arrow goes on from the row it reached, and Enter works as from the first.
    Moved,
    /// An arrow key: Enter picks exactly the highlighted row. It stays so when the pointer or a Page key moves on.
    Arrows,
}

/// How many passes of closed-field input [`Typing::steps`] holds. A human cannot enter more before the next pass replays
/// them, and while the filtered order waits on font reads nothing replays, so the cap bounds the queue and the work of
/// replaying it.
const MAX_QUEUED_INPUTS: usize = 64;

#[derive(Clone)]
struct ClosedInput {
    moves: Vec<bool>,
    wheel_along: Option<(WheelPhase, f64)>,
    wheel_ended: bool,
    replay_alone: bool,
    /// The field's [`Typing::stay`] in the pass of the input.
    stay: u32,
}

/// Keeps `inputs` for the closed field to replay in the next pass, and asks for that pass now.
fn defer_inputs(cx: &mut Cx<'_, FontPicker<'_>>, inputs: Vec<ClosedInput>) {
    let typing = cx.memory::<Typing>();
    typing.steps = inputs;
    typing.steps_ready = true;
    craft_ui::runtime::frame::request_repaint_after(&cx.response.ctx, 0.0);
}

/// Records the selection the closed field holds once `last` is applied, which inputs deferred after it check against: the
/// family a family stop writes, the host row a host stop reports, else the value and host row as they are.
fn deferred_origin(cx: &mut Cx<'_, FontPicker<'_>>, current_host: Option<&String>, all: &[Stop], last: Option<(usize, Option<WheelPhase>)>) {
    let (origin, family) = match last.and_then(|(at, _)| all.get(at)) {
        Some(Stop::Family(family)) => ((Some(family.clone()), current_host.cloned()), true),
        Some(Stop::Host(key)) => ((cx.value().cloned(), Some(key.clone())), false),
        None => ((cx.value().cloned(), current_host.cloned()), false),
    };
    let typing = cx.memory::<Typing>();
    typing.steps_origin = Some(origin);
    typing.steps_origin_family = family;
}

/// Records `origin`, the selection a running wheel gesture turns over, while the gesture has no steps queued and no run
/// open: the part of a notch it carries is no input for another selection the host sets before the notch is whole.
fn watch_gesture(cx: &mut Cx<'_, FontPicker<'_>>, origin: (Option<String>, Option<String>)) {
    let in_run = cx.in_wheel_run();
    let typing = cx.memory::<Typing>();
    if typing.wheel_running && !in_run && typing.steps.is_empty() {
        typing.steps_origin = Some(origin);
    }
}

/// [`watch_gesture`] after a replay applied `last`, or committed the open run with `last` as `None`: the gesture turns
/// over the family that leaves. After a host row it waits for the host's answer, which the next pass records.
fn watch_picked(cx: &mut Cx<'_, FontPicker<'_>>, current_host: Option<&String>, all: &[Stop], last: Option<(usize, Option<WheelPhase>)>) {
    let host_row = last.is_some_and(|(at, _)| matches!(all.get(at), Some(Stop::Host(_))));
    if !host_row && cx.memory::<Typing>().wheel_running && !cx.in_wheel_run() {
        deferred_origin(cx, current_host, all, last);
        // The committed run's family clears the host row too.
        cx.memory::<Typing>().steps_origin_family = true;
    }
}

/// Takes the field's wheel share while the list is open, where it steps nothing, to hear whether its gesture goes on: a
/// gesture that ends under the open list leaves nothing to discard, and the first share after it can be a `Move`.
fn follow_unused_wheel(cx: &mut Cx<'_, FontPicker<'_>>) {
    let Some(wheel) = cx.take_wheel() else { return };
    let typing = cx.memory::<Typing>();
    typing.wheel_running = !matches!(wheel.phase, WheelPhase::End | WheelPhase::Cancel);
    typing.discard_wheel &= typing.wheel_running && wheel.phase != WheelPhase::Start;
}

/// Takes the wheel part of a canceled gesture out of the waiting `inputs`: those from the gesture's start (after the
/// last ended gesture, or at the last gesture's start). Their arrow moves stay.
fn cancel_waiting_gesture(inputs: &mut Vec<ClosedInput>) {
    let from = inputs
        .iter()
        .rposition(|input| input.wheel_ended || matches!(input.wheel_along, Some((WheelPhase::Start, _))))
        .map_or(0, |at| if inputs[at].wheel_ended { at + 1 } else { at });
    for input in &mut inputs[from..] {
        // The canceled gesture's start still ends the gesture before it.
        input.wheel_ended |= matches!(input.wheel_along, Some((WheelPhase::Start, _)));
        input.wheel_along = None;
    }
    inputs.retain(|input| !input.moves.is_empty() || input.wheel_along.is_some() || input.wheel_ended);
}

/// Adds a pass's input to the queue. It holds [`MAX_QUEUED_INPUTS`] passes' input: a pass past that is dropped, newest
/// first, so a held key or a spinning wheel cannot grow it while the passes before it wait. The steps of a dropped pass
/// are not replayed, but the first one that ends the queued gesture, by its end or by the next one's start, leaves an
/// end without steps, one input past the full queue. So the gesture is committed and no later one joins it.
fn queue_input(inputs: &mut Vec<ClosedInput>, input: ClosedInput) {
    let ClosedInput { moves, wheel_along, wheel_ended, .. } = &input;
    if inputs.len() < MAX_QUEUED_INPUTS {
        if !moves.is_empty() || wheel_along.is_some() || *wheel_ended {
            inputs.push(input);
        }
    } else if inputs.len() == MAX_QUEUED_INPUTS && (*wheel_ended || matches!(wheel_along, Some((WheelPhase::Start, _)))) {
        inputs.push(ClosedInput { moves: Vec::new(), wheel_along: None, wheel_ended: true, replay_alone: false, stay: input.stay });
    }
}

/// Drops the closed field's queued steps with the selection they were queued against. A wheel run that an earlier
/// replay began is committed, since its queued end is among the dropped steps, unless the host changed the selection
/// since, which cancels it as the replay does. A wheel gesture that goes on stays known as running, and its rest is
/// discarded after such a change.
fn drop_steps(cx: &mut Cx<'_, FontPicker<'_>>, current_host: Option<&String>) {
    let origin = (cx.value().cloned(), current_host.cloned());
    let typing = cx.memory::<Typing>();
    let had_steps = !typing.steps.is_empty();
    typing.steps.clear();
    typing.steps_ready = false;
    let family_written = std::mem::take(&mut typing.steps_origin_family);
    let before = typing.steps_origin.take();
    let changed = before.is_some_and(|before| before.0 != origin.0 || (before.1 != origin.1 && !(family_written && origin.1.is_none())));
    typing.discard_wheel |= changed && typing.wheel_running;
    if had_steps && cx.in_wheel_run() {
        if changed {
            cx.cancel(CancelReason::HostChanged);
        } else {
            cx.wheel_run(WheelPhase::End, None);
        }
    }
}

/// The list was open when the last `update` ended. While it is, the text part holds its draft: a press in the list (a
/// row's disclosure or star, a filter) keeps the field's focus and the typed query that filters the list.
#[derive(Clone, Copy, Default)]
struct ListOpen(bool);

/// The interface language code of the host, English without one.
fn ui_language(env: &EnvView<'_>) -> String {
    env.host().and_then(|host| host.i18n_shared().map(|i18n| i18n.code(host.lang()).to_owned())).unwrap_or_else(|| "en".to_owned())
}

/// Writes `event` to `bind` as the pipeline would: the binding's check and policy apply, and a given binding takes
/// nothing. Returns whether the value changed.
pub(crate) fn write_event<T: Value>(bind: &mut Bind<'_, T>, cx: &mut impl StageAccess, event: &EditEvent<T>) -> bool {
    bind.reborrow().write(cx, event)
}

/// Writes `after` to `bind` as one change named `label`.
pub(crate) fn write_bind<T: Value>(bind: &mut Bind<'_, T>, cx: &mut impl StageAccess, after: T, label: &str) {
    let mut at = bind.reborrow();
    let before = at.read(cx).unwrap_or(Mixed::Mixed);
    at.write(cx, &EditEvent::set(before, after, Arc::from(label), None));
}

/// The value of `bind`, if it holds one.
pub(crate) fn read_bind<T: Value>(bind: &mut Bind<'_, T>, cx: &mut impl StageAccess) -> Option<T> {
    match bind.reborrow().read(cx)? {
        Mixed::Same(value) => Some(value),
        Mixed::Mixed => None,
    }
}

fn write<T: Value>(bind: &mut Option<Bind<'_, T>>, cx: &mut impl StageAccess, after: T, label: &str) {
    if let Some(bind) = bind {
        write_bind(bind, cx, after, label);
    }
}

fn read<T: Value>(bind: &mut Option<Bind<'_, T>>, cx: &mut impl StageAccess) -> Option<T> {
    read_bind(bind.as_mut()?, cx)
}

/// A stop of the closed field's arrows and wheel: a host face or action row, or a family.
enum Stop {
    Host(String),
    Family(String),
}

/// Settings and filters shared by pickers whose components outlive the call that constructs them, such as table cells.
/// Reads return snapshots; writes take effect before returning so the next picker sees the change.
pub trait FontPickerStore {
    /// The current stars, recents and preview settings.
    fn settings(&self) -> FontPickerSettings;
    /// The current filters.
    fn filters(&self) -> FontFilters;
    /// Replace the stars, recents and preview settings.
    fn set_settings(&self, settings: FontPickerSettings);
    /// Replace the filters.
    fn set_filters(&self, filters: FontFilters);
}

/// The font family field. Typing filters the list to the families whose name (in any language) matches, the best
/// match first, and opens it; in the library picker a click on the name while the list is closed opens it on every
/// family and selects the name, whereas in `Plain` only a click that focuses the field selects the name without opening
/// the list (subsequent clicks place the caret), unless [`NameClick::OpensList`] opens it there too. The chevron and Alt+Down open the list on every family, and Alt+Up
/// closes it. Rows: a star, the
/// family name in the interface face, the sample text (the chosen one of `sample_texts`, the first while none is chosen,
/// or "Sample" without any) in the family's own face at the preview size and the class mark.
/// Recent families form a group at the top. Up, Down and Page keys move the keyboard row, which previews, Enter or a
/// click on a row picks it, Enter on a typed name that is a family picks that family, Escape closes the list and
/// restores the field, and Tab picks the keyboard row and moves on. While an input method composes, Enter, Escape
/// and the arrows are the composition's. On the closed, focused field the arrows and the wheel step to the previous
/// or next family in list order and pick it; of a run of steps, the recent families keep the last one only. The list is
/// the field's own popup: filter toggles above, the class
/// column at the reading start and the families beside it. Host groups (`host`) list above the families: a face or
/// action row is reported as `host_picked` and writes no family, and a notice row is disabled text.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(overlay)]
pub struct FontPicker<'a> {
    #[common]
    common: Common,
    family: Bind<'a, String>,
    catalog: &'a Arc<Catalog>,
    /// Stars, recents, the preview size and the names language; the picker records a pick as recent through it.
    #[prop]
    settings: Option<Bind<'a, FontPickerSettings>>,
    /// The filters, kept by the caller so they survive the list closing; without them the filter row is hidden.
    #[prop]
    filters: Option<Bind<'a, FontFilters>>,
    /// Shared settings and filters. When supplied, this store takes precedence over both bindings.
    #[prop]
    store: Option<&'a dyn FontPickerStore>,
    picked: Option<String>,
    /// How the list, an arrow key or a step onto a host row picked. `finish` reads it from the edit for a typed name and
    /// for the family of a wheel gesture.
    picked_by: Option<FontPick>,
    picked_style: Option<String>,
    rested: Option<String>,
    preview: Preview<String>,
    preview_style: Option<String>,
    /// The preview banner's text. When not given, the library list's banner shows the sample word and the plain list has
    /// no banner. The rows do not show it.
    #[prop]
    preview_text: Option<&'a str>,
    /// The sample texts the Sample Text dropdown offers, beside the preview size in the `Chips` layout; the chosen one
    /// shows in every row and takes the place of `preview_text` in the banner. Empty: no dropdown.
    #[prop]
    sample_texts: &'a [SampleText<'a>],
    /// Families the host can fetch but that are not installed, listed with the served mark.
    #[prop]
    served: &'a [String],
    /// The host's family sets. In the `Chips` layout their toggles follow Favorites; the `Toolbar` layout has none for
    /// them. The dropdowns of the sets with a [`FamilySet::menu`] show in both layouts.
    #[prop]
    sets: &'a [FamilySet<'a>],
    /// The scripts the script row offers (with All Scripts first); empty: no script row.
    #[prop]
    scripts: &'a [FontScript],
    /// Offers the Appearance dropdowns (weight, width, height, contrast, case and figures): under the toggle row in
    /// the `Toolbar` layout, and in the `Chips` layout behind an Appearance chip after Font Technology, which
    /// clears them when turned off. Off: no dropdowns, and only properties already in the bound filters narrow the list.
    /// Outline properties load through the host's jobs. The list shows a loading message until those reads finish.
    /// On WebAssembly each picker runs at most one queued family read per frame on the UI thread.
    /// Closed-field arrows and wheel steps wait until the filtered family order is ready; moving the focus away or
    /// opening the list cancels the steps that wait. Every picker queues and replays its closed-field steps the same
    /// way, with or without this option.
    #[prop]
    properties: bool,
    /// Picks the layout of the filter area.
    #[prop]
    filter_layout: FilterLayout,
    /// The library list shows the installed emoji families (a family whose name holds "emoji", ignoring case) in a
    /// section of their own after the recents and before the other families, set apart by a gap, while nothing is
    /// typed and no filter is on; each is not listed again among the families below, and a recent one also appears
    /// in the recents. With a search or a filter they list like any other family, and the closed field's arrows and
    /// wheel keep the families' own order. Off, and in the `Plain` box: no section.
    #[prop]
    emoji_section: bool,
    /// How the list is laid out: the library picker, or Word's plain font box.
    #[prop]
    kind: FontPickerKind,
    /// Search the library list by family and style and offer individual faces as results. Hosts that apply the
    /// reported `picked_style` can enable this while keeping the family list when no query is typed.
    #[prop]
    search_styles: bool,
    /// What a click on the closed field's name does.
    #[prop]
    name_click: NameClick,
    /// Escape leaves the focused Library family field, also when dismissing its popup.
    /// Off by default: other pickers and dialogs retain their existing focus behavior. Tab and Enter are unchanged.
    #[prop]
    escape_leaves: bool,
    /// Action rows after the families (the `Plain` box), reported through `FontPickerOutput::action`.
    #[prop]
    actions: &'a [Label],
    /// The face the shown font is displayed in when it is not installed, for the note beside it.
    #[prop]
    shown_as: Option<&'a str>,
    /// What the note advises beyond naming the face; `AddFont` when an action row adds a font.
    #[prop]
    advice: MissingAdvice,
    action: Option<usize>,
    /// Host groups listed above the catalogue families, in order, with a separator between groups.
    #[prop]
    host: &'a [HostFontGroup<'a>],
    /// The key of the host row shown as the field's value.
    #[prop]
    current_host: Option<String>,
    host_picked: Option<String>,
    /// Whether the font picker uses compact bar sizing (`size.length.field.sm` / `size.length.short`).
    #[style_key]
    #[prop]
    compact: bool,
    /// The width the field asks for, in characters ([`width_chars`](Self::width_chars)); `None` keeps the bar or form
    /// width.
    #[style_key]
    width_chars: Option<u16>,
    /// Lets the user resize the dropdown at its free corners and remembers its size under a host-owned key.
    /// Give related picker fields the same key to share their menu size, or distinct keys for independent sizes.
    #[prop(name = "remember_popup_size", must_use)]
    popup_size: Option<SaveKey>,
}

/// How many times a closed [`FontPicker`] built its stop list on `ctx`, for regression trials.
#[cfg(feature = "screen-testing")]
#[derive(Clone, Copy, Default)]
struct StopBuilds(u64);

/// Where the stop-build count lives in the context's memory.
#[cfg(feature = "screen-testing")]
fn stop_builds_id() -> egui::Id {
    craft_ui::runtime::memory::global("font_picker_stop_builds", ())
}

/// How many times a closed [`FontPicker`] built its stop list on `ctx`.
#[doc(hidden)]
#[cfg(feature = "screen-testing")]
pub fn stop_builds(ctx: &egui::Context) -> u64 {
    craft_ui::runtime::memory::with_session::<StopBuilds, _>(ctx, stop_builds_id(), |builds| builds.0)
}

impl<'a> FontPicker<'a> {
    /// A picker named `label` over the family `family` of `catalog`.
    pub fn new(label: impl Into<Label>, family: Bind<'a, String>, catalog: &'a Arc<Catalog>) -> Self {
        FontPicker {
            common: Common::new(),
            family,
            catalog,
            settings: None,
            filters: None,
            store: None,
            picked: None,
            picked_by: None,
            picked_style: None,
            rested: None,
            preview: Preview::Unchanged,
            preview_style: None,
            preview_text: None,
            sample_texts: &[],
            served: &[],
            sets: &[],
            scripts: &[],
            properties: false,
            filter_layout: FilterLayout::default(),
            emoji_section: false,
            kind: FontPickerKind::default(),
            search_styles: false,
            name_click: NameClick::default(),
            escape_leaves: false,
            actions: &[],
            shown_as: None,
            advice: MissingAdvice::default(),
            action: None,
            host: &[],
            current_host: None,
            host_picked: None,
            compact: false,
            width_chars: None,
            popup_size: None,
        }
        .label(label)
        .tooltip(Word::keyed("fontPicker.search", "Search and select fonts"))
        .enabled(catalog.is_ready())
    }

    /// The width the closed field asks for, in characters: `chars` times the width of a `0` in the body face, plus the
    /// field's padding (`FieldStyle::chars_width`), so it follows the text size and the face. Its adornments sit within
    /// that width. It is the width the field asks for, not a fixed one: a row that lacks room still narrows it, never
    /// below the theme's shortest field length (`size.length.short`), and a request below that length holds the field at
    /// it. Without it, bars keep their compact width and forms keep their usual width. `0` clears the request.
    #[must_use]
    pub fn width_chars(mut self, chars: u16) -> Self {
        self.width_chars = (chars > 0).then_some(chars);
        self
    }

    fn read_settings(&mut self, cx: &mut impl StageAccess) -> Option<FontPickerSettings> {
        match self.store {
            Some(store) => Some(store.settings()),
            None => read(&mut self.settings, cx),
        }
    }

    fn read_filters(&mut self, cx: &mut impl StageAccess) -> Option<FontFilters> {
        match self.store {
            Some(store) => Some(store.filters()),
            None => read(&mut self.filters, cx),
        }
    }

    fn write_settings(&mut self, cx: &mut impl StageAccess, settings: FontPickerSettings, label: &str) {
        match self.store {
            Some(store) => store.set_settings(settings),
            None => write(&mut self.settings, cx, settings, label),
        }
    }

    fn write_filters(&mut self, cx: &mut impl StageAccess, filters: FontFilters) {
        match self.store {
            Some(store) => store.set_filters(filters),
            None => write(&mut self.filters, cx, filters, "Font filters"),
        }
    }

    /// The adornments at the end of the field: the missing mark when `missing`, then the chevron. The mark is a glyph
    /// whose part carries the note.
    fn trailing(name: Label, missing: bool, arrow: DropdownArrow) -> Vec<Adornment> {
        let mut all = Vec::with_capacity(2);
        if missing {
            all.push(Adornment::glyph(IconSpec::svg(IconId::new(WARNING_ICON))));
        }
        all.push(Adornment::button(CHEVRON, DisclosureGlyph::dropdown_of(arrow), name));
        all
    }

    /// The replacement face when `family` is missing from the ready catalog and no host row is shown.
    fn missing_face(&self, family: &str) -> Option<&'a str> {
        let face = self.shown_as.filter(|_| !family.is_empty() && self.catalog.is_ready() && self.host_name().is_none())?;
        self.catalog.resolve(family, "").is_none().then_some(face)
    }

    /// The note for `family` when it is shown in another face because the catalog lacks it, by the rule the Missing
    /// Fonts dialog uses: the missing-font sentence, then the advice the host chose. A host row shown as the value
    /// has none.
    fn missing_note(&self, family: &str, words: &MissingFontsWords) -> Option<Label> {
        let face = self.missing_face(family)?;
        let mut note = words.shown_as.fill(&[("family", family), ("face", face)]);
        if self.advice == MissingAdvice::AddFont {
            note.push(' ');
            note.push_str(words.add_font.as_str());
        }
        Some(Label::from(note))
    }

    fn codec(&self, infos: Arc<FamilyInfos>, env: &EnvView<'_>) -> FamilyCodec {
        FamilyCodec { infos, language: ui_language(env), free: self.kind == FontPickerKind::Plain, host: self.host_name() }
    }

    /// The name of the host row `current_host` names, which the field shows in place of the family.
    fn host_name(&self) -> Option<String> {
        let key = self.current_host.as_deref()?;
        self.host
            .iter()
            .flat_map(|group| group.rows.iter())
            .find(|row| row.key == key && !matches!(row.kind, HostFontKind::Notice))
            .map(|row| row.name.as_str().to_owned())
    }

    /// What the closed field's arrows and wheel step through: the host face and action rows in group order, then the
    /// families in the list's narrowed order. A notice takes no step. `None` while that order still waits on font
    /// information reads.
    fn stops(&self, cx: &Cx<'_, Self>, settings: Option<&FontPickerSettings>, filters: &FontFilters) -> Option<Vec<Stop>> {
        #[cfg(feature = "screen-testing")]
        craft_ui::runtime::memory::with_session::<StopBuilds, _>(&cx.response.ctx, stop_builds_id(), |builds| builds.0 += 1);
        let folder = cx.env.folder();
        let host = rank::host_rows(self.host, "", &folder)
            .into_iter()
            .filter_map(|(group, at)| self.host.get(group)?.rows.get(at))
            .filter(|row| !matches!(row.kind, HostFontKind::Notice))
            .map(|row| Stop::Host(row.key.clone()));
        Some(host.chain(self.ordered(cx, settings, filters)?.into_iter().map(|row| Stop::Family(row.family))).collect())
    }

    /// The stop that `along` wheel steps reach from `from`: one stop per whole step, forward (as the down arrow) for a
    /// negative `along` and backward for a positive one, and
    /// at most one pass over `stops`, so a huge or non-finite delta takes bounded time.
    fn wheel_stop(stops: &[usize], from: Option<usize>, along: f64) -> Option<usize> {
        Self::wheel_walk(stops.len(), from, along, |stop, forward| step_stop(stops, stop, forward))
    }

    /// Takes `step` once per whole wheel step of `along` from `from`, at most `len` times: a step holds at the ends, so
    /// `len` steps reach either end. A non-finite `along` takes no step.
    fn wheel_walk(len: usize, from: Option<usize>, along: f64, mut step: impl FnMut(Option<usize>, bool) -> Option<usize>) -> Option<usize> {
        let steps = if along.is_finite() { (along.abs().round() as usize).min(len) } else { 0 };
        (0..steps).fold(from, |stop, _| step(stop, along < 0.0))
    }

    /// Notes the family `picked` in this pass as recent. A step that goes on `from` the family of the step before it, with
    /// the same [`Typing::step_stay`], takes that family's place in the recent families. Where such a step reached a host
    /// row, which is no family, the run's family leaves them. A host row that a wheel run reaches on its way changes
    /// nothing, since the family that the run commits goes on with the run of steps. A pick from the list or by name ends
    /// the run of steps.
    fn note_pick(&mut self, cx: &mut Cx<'_, Self>, picked: Option<&String>, by: Option<FontPick>, from: Option<&String>) {
        let stepped = by == Some(FontPick::Step);
        if stepped && picked.is_none() && cx.in_wheel_run() {
            return;
        }
        let typing = cx.memory::<Typing>();
        let (run, stay) = (typing.step_run.take(), typing.step_stay);
        let Some(mut settings) = self.read_settings(cx) else { return };
        let noted = settings.recent.clone();
        if stepped
            && let Some(run) = run
            && run.after == noted
            && run.stay == stay
            && from == Some(&run.family)
        {
            settings.recent = run.before;
            // The host can have lowered the limit during the run.
            settings.recent.truncate(settings.recent_limit);
        }
        if let Some(family) = picked {
            let before = stepped.then(|| settings.recent.clone());
            settings.note_recent(family);
            let given = (read_bind(&mut self.family, cx), self.current_host.clone());
            cx.memory::<Typing>().step_run =
                before.map(|before| StepRun { family: family.clone(), given, before, after: settings.recent.clone(), stay });
        }
        if settings.recent != noted {
            self.write_settings(cx, settings, "Recent font");
        }
    }

    /// Ends the run of steps when the host gives the field another family or a host row. It reads the selection before the
    /// pass's own steps change it.
    fn follow_step_run(&self, cx: &mut Cx<'_, Self>) {
        if cx.memory::<Typing>().step_run.is_none() {
            return;
        }
        // While a wheel gesture is open, the field holds the family it proposes, also in the pass that commits the gesture
        // before `update` (Escape in a dialog that keeps the typing). Only the host's row is the host's then.
        let proposing = cx.in_wheel_run() || cx.gesture() == Some(GesturePhase::Commit);
        let given = (cx.value().cloned(), self.current_host.clone());
        let typing = cx.memory::<Typing>();
        if let Some(run) = typing.step_run.as_mut() {
            let same_row = given.1.is_none() || given.1 == run.given.1;
            run.given.1 = given.1;
            let same_family = proposing || given.0 == run.given.0 || given.0.as_ref() == Some(&run.family);
            if !proposing {
                run.given.0 = given.0;
            }
            if !(same_family && same_row) {
                typing.step_run = None;
            }
        }
    }

    /// Applies the closed field's step onto `all[at]`: a host row is reported as `host_picked`; a family clears it and
    /// is written, by the wheel's run when `phase` is given, otherwise as the pick. Arrows that end where they started
    /// (`start`) apply nothing, and so does a wheel step that ends there while no wheel run is open. True when it
    /// applied the stop.
    fn apply_stop(&mut self, cx: &mut Cx<'_, Self>, all: &[Stop], start: Option<usize>, last: Option<(usize, Option<WheelPhase>)>) -> bool {
        let Some((at, phase)) = last else { return false };
        if start == Some(at) && (phase.is_none() || !cx.in_wheel_run()) {
            return false;
        }
        match (all.get(at), phase) {
            (Some(Stop::Host(key)), _) => {
                self.host_picked = Some(key.clone());
                self.picked_by = Some(FontPick::Step);
                if let Some(run) = cx.memory::<Typing>().step_run.as_mut() {
                    run.given.1 = Some(key.clone());
                }
            }
            (Some(Stop::Family(family)), Some(phase)) => {
                self.host_picked = None;
                cx.wheel_run(phase, Some(family.clone()));
            }
            (Some(Stop::Family(family)), None) => {
                self.host_picked = None;
                self.picked = Some(family.clone());
                self.picked_by = Some(FontPick::Step);
                cx.set(family.clone());
            }
            (None, _) => return false,
        }
        true
    }

    /// Replays the closed field's queued `inputs` over the stops `all`, from the stop `current` holds. False when it
    /// applied no stop and no wheel run was open, so the selection stays as it was.
    fn replay(&mut self, cx: &mut Cx<'_, Self>, all: &[Stop], mut current: Option<usize>, inputs: Vec<ClosedInput>) -> bool {
        let mut touched = cx.in_wheel_run();
        let stops: Vec<usize> = (0..all.len()).collect();
        let is_family = |stop: &Option<(usize, Option<WheelPhase>)>| matches!(stop, Some((at, _)) if matches!(all.get(*at), Some(Stop::Family(_))));
        // Queued inputs replay as one move: only the stop the last of them reaches is applied, so a family stepped
        // past on the way to a host row (or the other way round) is neither written nor reported. `last` holds that
        // stop, with the wheel phase when the wheel reached it (a run's start is kept).
        let mut last: Option<(usize, Option<WheelPhase>)> = None;
        // The stop the last wheel end applied, `None` when it committed the open run's proposal.
        let mut ended = None;
        let mut wheel_replays_alone = false;
        let mut wheel_moved = false;
        let mut start = current;
        // A lone input (this pass's) replays as it comes: a new gesture's start commits a run that is still open.
        let queued = inputs.len() > 1;
        let mut inputs = inputs.into_iter();
        while let Some(ClosedInput { moves, wheel_along, wheel_ended, replay_alone, stay }) = inputs.next() {
            // While a run from an earlier pass is open, the run's own ticks and end replay into it. Arrow moves or a
            // new gesture end the run here, in a queue or in a lone input, and they and the inputs after them replay in
            // the next pass, so the run's pick is reported on its own; arrows that cannot move leave it open. Once a
            // tick reached a host row, the inputs after it stay in this pass's one move, which goes on from that row
            // without running it.
            let arrows_move = moves.iter().fold(current, |at, &forward| step_stop(&stops, at, forward)) != current;
            if cx.in_wheel_run()
                && (last.is_none() || (is_family(&last) && matches!(last, Some((_, Some(_))))))
                && (arrows_move || matches!(wheel_along, Some((WheelPhase::Start, _))))
            {
                self.apply_stop(cx, all, start, last);
                cx.wheel_run(WheelPhase::End, None);
                deferred_origin(cx, self.current_host.as_ref(), all, last.take());
                cx.memory::<Typing>().steps_origin_family = true;
                defer_inputs(cx, std::iter::once(ClosedInput { moves, wheel_along, wheel_ended, replay_alone, stay }).chain(inputs).collect());
                return true;
            }
            // A new gesture that begins in the pass the last one ended commits that gesture's stop, and this input
            // (its arrow moves included) and the inputs after it replay in the next pass, from the value the commit
            // leaves. Each gesture stays its own edit, also for a caller that writes only committed picks back. A
            // gesture that ended where it started commits nothing, and the replay goes on in this pass. A gesture that
            // reached a host row stays in this pass's one move, so the row runs once.
            if (matches!(wheel_along, Some((WheelPhase::Start, _))) || (wheel_replays_alone && arrows_move))
                && matches!(last, Some((_, Some(_))))
                && is_family(&last)
                && let committed = last
                && (self.apply_stop(cx, all, start, last.take()) || cx.in_wheel_run())
            {
                cx.wheel_run(WheelPhase::End, None);
                deferred_origin(cx, self.current_host.as_ref(), all, committed);
                defer_inputs(cx, std::iter::once(ClosedInput { moves, wheel_along, wheel_ended, replay_alone, stay }).chain(inputs).collect());
                return true;
            }
            if arrows_move {
                cx.memory::<Typing>().step_stay = stay;
            }
            if !moves.is_empty() {
                let here = current;
                let mut to = here;
                for forward in moves {
                    to = step_stop(&stops, to, forward);
                }
                current = to;
                if to != here {
                    last = to.map(|at| (at, None));
                }
                // In a lone input the arrows' family stop is its own edit, so a wheel step in the same input starts
                // a separate one from there; only replayed queues fold the two into one move. An open wheel run, or
                // a wheel step that reaches a host row, keeps the one move.
                let wheel_to_family = wheel_along.is_some_and(|(_, along)| {
                    let stop = Self::wheel_stop(&stops, current, along);
                    matches!(stop.and_then(|at| all.get(at)), Some(Stop::Family(_)))
                });
                // The wheel's part replays in the next pass, from the value the caller applied for the arrow. From a
                // host row the next pass would start at that row again, so the two stay one move there.
                if !queued
                    && self.current_host.is_none()
                    && wheel_to_family
                    && !cx.in_wheel_run()
                    && is_family(&last)
                    && self.apply_stop(cx, all, start, last)
                {
                    deferred_origin(cx, self.current_host.as_ref(), all, last);
                    let wheel = ClosedInput { moves: Vec::new(), wheel_along, wheel_ended, replay_alone: true, stay };
                    defer_inputs(cx, std::iter::once(wheel).chain(inputs).collect());
                    return true;
                }
            }
            // The wheel steps one stop a line down for a step forward, as one run the wheel's end commits.
            if wheel_ended {
                wheel_moved = false;
                // Only a wheel run's commit of a family splits the replay. A host row and an arrow's stop stay
                // pending in this pass's one move, from the same start, for a later input to replace.
                if matches!(last, Some((_, None))) || (last.is_some() && !is_family(&last)) {
                    cx.wheel_run(WheelPhase::End, None);
                    continue;
                }
                let open = cx.in_wheel_run();
                let pending = last.take();
                let applied = self.apply_stop(cx, all, start, pending);
                let committed = applied || open;
                touched |= applied;
                ended = pending.filter(|_| applied);
                start = current;
                cx.wheel_run(WheelPhase::End, None);
                if committed && !inputs.as_slice().is_empty() {
                    // The next pass replays from the family this end committed: the pending stop when this pass applied
                    // one, else the open run's proposal. A host that clears its host row for that family keeps them.
                    deferred_origin(cx, self.current_host.as_ref(), all, pending);
                    cx.memory::<Typing>().steps_origin_family = true;
                    defer_inputs(cx, inputs.collect());
                    return true;
                }
            } else if let Some((phase, along)) = wheel_along {
                if phase == WheelPhase::Start {
                    wheel_moved = false;
                }
                let stop = Self::wheel_stop(&stops, current, along);
                // A tick that cannot move leaves a pending arrow stop as it is.
                let moved = stop != current;
                if moved && !cx.in_wheel_run() && !wheel_moved {
                    cx.memory::<Typing>().step_stay = stay;
                    wheel_moved = true;
                }
                current = stop;
                if let Some(at) = stop
                    && (moved || !matches!(last, Some((_, None))))
                {
                    let started = matches!(last, Some((_, Some(WheelPhase::Start))));
                    last = Some((at, Some(if started { WheelPhase::Start } else { phase })));
                }
            }
            wheel_replays_alone |= replay_alone;
        }
        let applied = self.apply_stop(cx, all, start, last);
        if applied || touched {
            watch_picked(cx, self.current_host.as_ref(), all, if applied { last } else { ended });
        }
        applied || touched
    }

    /// The families in the list's narrowed order (the bound filters and the host's sets apply) without the Recent
    /// group and the language's group, and without the emoji section, which the arrows and the wheel step through. `None`
    /// while that order still
    /// waits on font information reads.
    fn ordered(&self, cx: &Cx<'_, Self>, settings: Option<&FontPickerSettings>, filters: &FontFilters) -> Option<Vec<FamilyRow>> {
        let infos = infos_of(&cx.response.ctx, cx.id, self.catalog);
        let (folder, collator) = (cx.env.folder(), cx.env.collator());
        let language = ui_language(&cx.env);
        // Without the language's group, so the steps wait on no script reads for it.
        let settings = settings.map(|s| FontPickerSettings { language_fonts_first: false, ..s.clone() });
        let listing = rank::Listing {
            query: "",
            search_styles: false,
            settings: settings.as_ref(),
            filters,
            language: &language,
            served: &[],
            sets: self.sets,
            emoji: false,
        };
        let (found, _, pending) = rank::ui_list(self.catalog, &infos, &listing, &rank::Language { folder: &folder, collator: &collator }, cx);
        let mut rows = found.families;
        if pending {
            return None;
        }
        rows.retain(|row| !row.recent);
        Some(rows)
    }
}

/// The style of [`FontPicker`]: the field look and the colour of the missing-font warning icon.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FontPickerStyle {
    /// The field's surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// The padding, the least size, the width the field takes where the room allows, and the gap between the name and the
    /// glyphs beside it.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The field look the adornments are sized by.
    #[style(closed = "an app changes `FieldStyle`, which it follows, or `surface` and `metrics` here")]
    field: FieldStyle,
    /// The ink of the missing-font warning icon (`status.warn.solid`, darkened or lightened to 3:1 on the field where it is paler), dimmed to `text.disabled` while disabled.
    pub warning: Stateful<StyleColor>,
    /// The list's sample height, its em and the family row height at each preview size, in the order of
    /// [`FontPreviewSize`], none first: in steps of a plain list row ([`LIST_SAMPLES`]), which is at least the caption
    /// line that a sample's "Unavailable" note takes.
    #[style(closed = "they are steps of the height of a plain list row; an `Adjust` of `ListRowStyle` changes both")]
    samples: [Sample; 6],
    /// The width of the list's name column: the widest family names in common use, in a row's text, with the
    /// disclosure, the check and the format badge around it.
    pub name_column: f32,
    /// The least the name column narrows to in a small window: `size.length.short` in place of the name.
    pub least_name_column: f32,
    /// The width of the list's star column: a toggle cell, a control and the inline gap.
    #[style(closed = "the list gives a toggle column this width from the same tokens; a `TokenAdjust` changes both")]
    star_column: f32,
    /// The line the filter area keeps for what only an active filter shows, the toolbar's summary or the chip of Show
    /// Similar Fonts with its button: a control's height, which holds a line of text in every face and size.
    #[style(closed = "it is the height of a control and of the button in the line; an `Adjust` of `IconButtonStyle` changes both")]
    kept_line: f32,
    /// The gap between the menu's stacked rows: `space.gap.row`.
    #[style(closed = "the menu's stack spaces its rows by the same token; a `TokenAdjust` changes both")]
    row_gap: f32,
    /// Padding surrounding a remembered dropdown's content.
    #[style(closed = "the popup pads its content by the same token; a `TokenAdjust` changes both")]
    popup_pad: f32,
    /// The categorical colors (`data.series.*`) a [`FamilySet::series`] swatch shows.
    pub series: [Srgba; 8],
}

/// The sample of a family row at one preview size: how high its band is, its em, and how high the row holding it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sample {
    /// The height of the sample's band, in points, 0 where no sample shows.
    pub(crate) side: f32,
    /// The size of the sample's text, in points.
    pub(crate) points: f32,
    /// The height of the row that holds the sample, in points.
    pub(crate) row: f32,
}

impl FontPickerStyle {
    /// The field look that places the adornments in this style's own padding and gap.
    fn adorned(&self) -> FieldStyle {
        let mut field = self.field.clone();
        field.metrics = self.metrics;
        field
    }

    /// The sample at the preview size `preview`.
    pub(crate) fn sample(&self, preview: FontPreviewSize) -> Sample {
        let at = match preview {
            FontPreviewSize::None => 0,
            FontPreviewSize::Small => 1,
            FontPreviewSize::Medium => 2,
            FontPreviewSize::Large => 3,
            FontPreviewSize::ExtraLarge => 4,
            FontPreviewSize::Huge => 5,
        };
        self.samples[at]
    }
}

impl Component for FontPicker<'_> {
    const ROLE: Role = Role::COMBO_BOX;
    const INPUT: Input = Input::Text;
    const KEYS: craft_ui::runtime::focus::KeyUse = craft_ui::runtime::focus::KeyUse::of(Input::Text).with_moves();
    type Style = FontPickerStyle;
    type Output = FontPickerOutput;

    /// A field; in a ribbon (`ControlPlace::Ribbon`) or toolbar (`InBar`), or when `compact` is set,
    /// held at the small field length (`size.length.field.sm`), as a ribbon's font box is:
    /// wide enough for a family name and its menu arrow, the same width whichever it shows.
    fn style(cx: &StyleCx<'_>, key: FontPickerStyleKey) -> FontPickerStyle {
        let field = FieldStyle::at(cx);
        let in_bar = cx.env::<InBar>().0;
        let ribbon = cx.env::<ControlPlace>() == ControlPlace::Ribbon;
        let field = if let Some(chars) = key.width_chars {
            field.held_at(FieldStyle::chars_width(cx, chars))
        } else if key.compact || ribbon || in_bar {
            field.held_at(cx.tokens.size.length.field.sm)
        } else {
            field
        };
        // As on the other fields, an app's changes run on the field at its final width.
        let field = cx.adjusted_style(field);
        // The solid warning ink, pushed to the non-text minimum on the field: light themes' solids are paler than 3:1.
        let well = craft_theme::Rgba::from(cx.surface(SurfaceKind::Well).fill);
        let warn = cx.color(craft_theme::ensure_contrast(cx.tokens.color.status.warn.solid, well, craft_theme::non_text_contrast_min(cx.contrast())));
        let off = cx.color(cx.tokens.color.text.disabled);
        // A row is at least the caption line high: the line of a sample's "Unavailable" note (`FontSample`), which the
        // row would otherwise clip in a theme whose caption line is taller than the row.
        let note_line = cx.tokens.typography.get(craft_theme::TypeRole::Caption).line_height;
        let plain_row = ListRow::row_height(cx, ThumbSize::None, false).max(note_line).ceil();
        let mut samples = [Sample { side: 0.0, points: 0.0, row: plain_row }; 6];
        for (sample, (rows, band, em)) in samples[1..].iter_mut().zip(LIST_SAMPLES) {
            let row = (plain_row * rows).round();
            *sample = Sample { side: row * band, points: row * em, row };
        }
        let warning = Stateful::new(warn).off(States::new(warn, warn, warn, off));
        let control = cx.control();
        // Around the name: the row's padding, the disclosure and the check before it, and the format badge after it.
        let badge = cx.text_width(craft_theme::TypeRole::Body, FontFormat::Variable.badge());
        let around = 2.0 * (control.pad_x + control.icon + control.gap) + control.gap + badge;
        let name_column = around + cx.text_width(craft_theme::TypeRole::Body, NAME_SAMPLE);
        let least_name_column = around + cx.tokens.size.length.short;
        let star_column = control.height + control.gap;
        FontPickerStyle {
            surface: field.surface.clone(),
            metrics: field.metrics(),
            field,
            warning,
            samples,
            name_column,
            least_name_column,
            star_column,
            kept_line: control.height.max(IconButtonStyle::grown_side(cx)),
            row_gap: cx.tokens.space.gap.row,
            popup_pad: cx.tokens.space.pad.control,
            series: cx.tokens.color.data.series.map(Srgba::from),
        }
    }

    /// The wheel steps the family through the list.
    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS | Sense::WHEEL_Y
    }

    /// The width of the longest family names in common use, so the field keeps its size whichever family is picked.
    /// In a ribbon or toolbar the name field is the short field length (`size.length.short`) wide whichever family it shows, a
    /// longer name scrolling in it as in a word processor's font box: that is its least, about the old ribbon's font
    /// name, so a row short of room never narrows the box to its menu arrow; where the room allows the style holds
    /// the box at the small field length (`FieldStyle::held_at`).
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let host = self.host_name();
        let current = host.as_deref().or(cx.value().map(String::as_str)).unwrap_or("");
        let compact = self.compact || cx.env.get::<ControlPlace>() == ControlPlace::Ribbon || cx.env.get::<InBar>().0;
        // At its least (a row or a value column too narrow for the whole name), the field is as a text field and a combo
        // box at theirs: only its adornments count, and it shows the start of the name in the room it is given, so a
        // row keeps its label beside it and a property row keeps it in its value column.
        let least = cx.proposal == craft_behavior::Proposal::Min;
        let look = FieldStyle::sample_text(&cx.style.field.text);
        let look = look.as_written();
        let widest = if compact || self.width_chars.is_some() {
            let height = cx.field_text(&TextRun::new(if current.is_empty() { " " } else { current }).look(&look)).y;
            Vec2::new(cx.tokens.size.length.short, height)
        } else {
            let widest = [NAME_SAMPLE, current].into_iter().map(|text| cx.field_text(&TextRun::new(text).look(&look))).fold(Vec2::ZERO, Vec2::max);
            if least { Vec2::new(0.0, widest.y) } else { widest }
        };
        let name = cx.words::<FontPickerWords>().list.clone();
        let has_note = self.missing_face(current).is_some();
        let (field, trailing) = (cx.style.adorned(), Self::trailing(name, has_note, cx.env.get()));
        let reserved = reserve(&field, &[], &trailing);
        let text_width = if self.width_chars.is_some() {
            // The held width includes the adornments and padding that the layout adds.
            // Keep at least one glyph of text, even if the request is very narrow.
            let width = cx.style.metrics.ideal_width;
            let padding = cx.style.metrics.padding;
            let glyph = cx.field_text(&TextRun::new("0").look(&look)).x;
            widest.x.min((width - padding.start - padding.end - reserved).max(glyph))
        } else {
            widest.x
        };
        Vec2::new(text_width + reserved, widest.y.max(adorned_height(&field, &[], &trailing)))
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let name = cx.words::<FontPickerWords>().list.clone();
        let family = cx.value().cloned().unwrap_or_default();
        let note = self.missing_note(&family, &cx.words::<MissingFontsWords>());
        let trailing = Self::trailing(name, note.is_some(), cx.env.get());
        let placed = place(cx.content_rect, &cx.style.adorned(), &[], &trailing, cx.flow.is_rtl());
        if let (Some(note), Some(at)) = (note, placed.trailing.first()) {
            cx.part(WARNING, *at).tooltip(note);
        }
        if let Some(at) = placed.trailing.last() {
            cx.part(CHEVRON, *at)
                .sense(Sense::CLICK | Sense::KEEP_FOCUS)
                .priority(HitPriority::new(HitLevel::Handle, 0))
                .pointer_only("Alt+Down opens the list")
                .toggles(POPUP)
                .borrows_focus();
        }
        let mut options = TextOptions::new().set_in(&cx.style.field.text);
        options.select_on_focus = true;
        // A selection of several families shows an empty field, as the reference applications do.
        options.mixed = cx.value().is_none();
        options.holds_drafts = cx.recall::<ListOpen>().0;
        options.holds_as_typed = true;
        if !self.catalog.is_ready() {
            // Keep any enclosing MemoView unsettled so the one-shot ready wakeup reruns it instead of replaying "Loading".
            craft_ui::runtime::frame::note_unsettled(cx.ui.ctx());
            let viewport = cx.ui.ctx().viewport_id();
            // The first scan runs on a background thread; register one wakeup per viewport instead of polling every frame.
            // `Catalog::notify_when_ready` retains its waiter across failed scans, so one registration per viewport suffices.
            let wake_id = craft_ui::runtime::memory::global("craft_font_picker_scan_wake", (self.catalog.id(), viewport));
            let should_register = craft_ui::runtime::memory::with_session::<bool, _>(cx.ui.ctx(), wake_id, |registered| {
                let first = !*registered;
                *registered = true;
                first
            });
            if should_register {
                let notify_ctx = cx.ui.ctx().clone();
                self.catalog.notify_when_ready(move || notify_ctx.request_repaint_of(viewport));
            }
            let retry_id = craft_ui::runtime::memory::global("craft_font_picker_scan_retry", (self.catalog.id(), viewport));
            let retry_flag =
                craft_ui::runtime::memory::with_session::<Arc<std::sync::atomic::AtomicBool>, _>(cx.ui.ctx(), retry_id, |flag| Arc::clone(flag));
            if !retry_flag.swap(true, std::sync::atomic::Ordering::AcqRel) {
                let retry_ctx = cx.ui.ctx().clone();
                let flag = Arc::clone(&retry_flag);
                self.catalog.notify_scan_failure(move || {
                    flag.store(false, std::sync::atomic::Ordering::Release);
                    retry_ctx.request_repaint_after_for(std::time::Duration::from_secs_f64(SCAN_POLL_SECONDS), viewport);
                });
            }
            self.catalog.scan_in_background();
            let loading = Loading(cx.words::<FontPickerWords>().loading.clone());
            cx.text(text_key(), placed.text, &loading, &family, &options);
            cx.text_escape_leaves(text_key(), self.escape_leaves && self.kind == FontPickerKind::Library);
            return;
        }
        let codec = self.codec(infos_of(cx.ui.ctx(), cx.id, self.catalog), &cx.env);
        cx.text(text_key(), placed.text, &codec, &family, &options);
        cx.text_escape_leaves(text_key(), self.escape_leaves && self.kind == FontPickerKind::Library);
    }

    fn bind(&mut self) -> Option<craft_ui::contract::BindMut<'_, String>> {
        Some(self.family.reborrow())
    }

    /// A changed draft filters the list: it opens on the matches, and closes when the draft ended (committed,
    /// cancelled or replaced by a pick). A preview that the list closed on without a pick is cancelled. While the
    /// list is closed, the arrows and the wheel step through the host rows and the families.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if !self.catalog.is_ready() {
            return;
        }
        self.follow_step_run(cx);
        let (focused, hovered) = (cx.is_focused(), cx.response.contains_pointer());
        let typing = cx.memory::<Typing>();
        let was_focused = std::mem::replace(&mut typing.focused, focused);
        if was_focused != focused || !(focused || hovered) {
            typing.stay = typing.stay.wrapping_add(1);
        }
        let stay = typing.stay;
        if was_focused && !focused && !typing.steps_ready {
            drop_steps(cx, self.current_host.as_ref());
        }
        let list = cx.popup(POPUP);
        let draft = cx.text(&text_key()).and_then(|outcome| outcome.draft.clone());
        let before = std::mem::replace(&mut cx.memory::<Typing>().draft, draft.clone());
        if before != draft {
            // A press on a row can take the focus from the text, which ends the draft: the list stays, filtered by
            // the draft, until the release picks the row.
            let pressing_rows =
                cx.memory::<Typing>().over_rows && cx.response.ctx.input(|input| input.pointer.any_down() || input.pointer.any_released());
            match &draft {
                Some(_) => list.open(cx),
                None if pressing_rows && list.is_open(cx) => cx.memory::<Typing>().draft = before,
                None => list.close(cx),
            }
        }
        // A click on the name while the list is closed opens it on every family and selects the name, so typing
        // replaces it (Photoshop's font field). In Word's plain font picker, clicking selects the name without
        // auto-opening the popup list so the user can immediately type a replacement family. Subsequent clicks on
        // an already-focused plain field place the caret rather than re-selecting all text.
        if !list.is_open(cx) && cx.text(&text_key()).is_some_and(|outcome| outcome.clicked) {
            if self.kind == FontPickerKind::Plain && self.name_click == NameClick::ByKind {
                if !was_focused {
                    cx.select_all_text();
                }
            } else {
                cx.select_all_text();
                list.open(cx);
            }
        }
        let open = list.is_open(cx);
        cx.memory::<ListOpen>().0 = open;
        if open {
            drop_steps(cx, self.current_host.as_ref());
            follow_unused_wheel(cx);
            let origin = (cx.value().cloned(), self.current_host.clone());
            watch_gesture(cx, origin);
            return;
        }
        // The one place the picker forgets what belongs to an open list.
        rows::end_preview(self, cx);
        let typing = cx.memory::<Typing>();
        typing.highlight = None;
        if !typing.expanded.is_empty() {
            typing.expanded = Arc::default();
        }
        typing.rested.clear();
        typing.unavailable = None;
        // Collect stepping input before building the sorted stop list: idle frames carry neither arrow moves nor
        // wheel ticks, so skipping `stops` avoids collating every installed family on every repaint.
        let mut moves: Vec<bool> = Vec::new();
        while let Some((step, mods)) = cx.intents().take_move() {
            match step {
                NavMove::Down if !mods.fine => moves.push(true),
                NavMove::Up if !mods.fine => moves.push(false),
                _ => {}
            }
        }
        let wheel = cx.take_value_wheel();
        let mut wheel_along = wheel.as_ref().and_then(|wheel| {
            if wheel.phase == WheelPhase::End {
                None
            } else if let StepResult::Set(along) =
                wheel_step(&ValueSteps::new(0.0, -f64::MAX, f64::MAX, 1.0, 1.0).fine(1.0), ValueAxes::Both, wheel, cx.flow.is_rtl())
                && along != 0.0
            {
                Some((wheel.phase, along))
            } else {
                None
            }
        });
        let part_start = wheel_along.is_none() && wheel.as_ref().is_some_and(|wheel| wheel.phase == WheelPhase::Start);
        let mut wheel_ended = wheel.as_ref().is_some_and(|wheel| wheel.phase == WheelPhase::End);
        let origin = (cx.value().cloned(), self.current_host.clone());
        let editable = cx.resolved.enabled && !cx.resolved.read_only;
        let typing = cx.memory::<Typing>();
        let mut inputs = std::mem::take(&mut typing.steps);
        typing.steps_ready = false;
        let wheel_was_running = typing.wheel_running;
        if let Some(wheel) = &wheel {
            typing.wheel_running = !matches!(wheel.phase, WheelPhase::End | WheelPhase::Cancel);
        }
        // A device that cancels its gesture takes back the gesture's queued notches.
        if wheel.as_ref().is_some_and(|wheel| wheel.phase == WheelPhase::Cancel) {
            cancel_waiting_gesture(&mut inputs);
        }
        // A picker that no longer takes edits drops what it deferred: replaying it could still report a pick.
        if !inputs.is_empty() && !editable {
            inputs.clear();
            cx.memory::<Typing>().steps_origin = None;
            if cx.in_wheel_run() {
                cx.cancel(CancelReason::Refused);
            }
        }
        let typing = cx.memory::<Typing>();
        // A host that clears its host row for a family the replay wrote keeps the deferred inputs.
        let family_written = std::mem::take(&mut typing.steps_origin_family);
        if typing.steps_origin.take().is_some_and(|before| before.0 != origin.0 || (before.1 != origin.1 && !(family_written && origin.1.is_none())))
        {
            // The rest of a gesture that runs since an earlier pass is not input for the host's new selection.
            typing.discard_wheel |= wheel_was_running;
            inputs.clear();
            if cx.in_wheel_run() {
                cx.cancel(CancelReason::HostChanged);
            }
        }
        let typing = cx.memory::<Typing>();
        if wheel.as_ref().is_some_and(|wheel| wheel.phase == WheelPhase::Start) {
            typing.discard_wheel = false;
        }
        if typing.discard_wheel {
            wheel_along = None;
            if wheel.as_ref().is_some_and(|wheel| matches!(wheel.phase, WheelPhase::End | WheelPhase::Cancel)) {
                typing.discard_wheel = false;
            }
            wheel_ended = false;
        }
        // A new gesture's start that is only part of a notch steps nothing. It replays as a start of no steps, so it
        // still ends the gesture before it, one whose steps wait or whose run is open.
        if part_start && (!inputs.is_empty() || cx.in_wheel_run()) {
            wheel_along = Some((WheelPhase::Start, 0.0));
        }
        if moves.is_empty() && wheel_along.is_none() && inputs.is_empty() {
            if wheel_ended {
                cx.wheel_run(WheelPhase::End, None);
            }
            watch_gesture(cx, origin);
            return;
        }
        queue_input(&mut inputs, ClosedInput { moves, wheel_along, wheel_ended, replay_alone: false, stay });
        let settings = self.read_settings(cx);
        let filters = self.read_filters(cx).unwrap_or_default();
        let Some(all) = self.stops(cx, settings.as_ref(), &filters) else {
            cx.memory::<Typing>().steps = inputs;
            cx.memory::<Typing>().steps_origin = Some(origin);
            return;
        };
        let current = match self.current_host.as_deref() {
            Some(key) => all.iter().position(|stop| matches!(stop, Stop::Host(host) if host == key)),
            None => cx.value().and_then(|current| all.iter().position(|stop| matches!(stop, Stop::Family(family) if family == current))),
        };
        if !self.replay(cx, &all, current, inputs) {
            watch_gesture(cx, origin);
        }
    }

    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        if self.catalog.is_ready() {
            rows::popup(self, ui, cx);
            // The Library list takes Escape before the text adapter can restore the selected family.
            if self.kind == FontPickerKind::Library
                && ui.closing(cx.popup(POPUP)) == Some(CloseReason::Escape)
                && cx.text(&text_key()).is_some_and(|text| text.draft.is_some() && !text.composing)
            {
                cx.set_draft(None);
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let name = cx.words::<FontPickerWords>().list.clone();
        let family = cx.value().cloned().unwrap_or_default();
        let missing = self.missing_face(&family).is_some();
        let trailing = Self::trailing(name.clone(), missing, cx.env.get());
        let placed = place(cx.content_rect, &cx.style.adorned(), &[], &trailing, cx.flow.is_rtl());
        if let (true, Some(at)) = (missing, placed.trailing.first()) {
            let color = cx.resolve(&cx.style.warning);
            ui.draw().icon(*at, &IconSpec::svg(IconId::new(WARNING_ICON)).color(color));
        }
        ui.face(CHEVRON, IconButton::new(DisclosureGlyph::dropdown_of(cx.env.get())).label(name));
    }

    fn finish(mut self, mut cx: Cx<'_, Self>) -> FontPickerOutput {
        let edit = cx.edit_response();
        let event = edit.events.iter().rev().find(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Set { .. }));
        let host_picked = self.host_picked.take();
        let (from, committed) = match event {
            Some(EditEvent::Commit { before, after, .. } | EditEvent::Set { before, after, .. }) => (before.same().cloned(), Some(after.clone())),
            // A host row writes no family, so the field still holds the one that a step onto the row left.
            _ => (host_picked.as_ref().and(cx.value()).cloned(), None),
        };
        // A host row is no family: it writes no binding and is not a recent family.
        let picked = if host_picked.is_some() { None } else { committed.or(self.picked.take()) };
        let picked_by = if picked.is_none() && host_picked.is_none() {
            None
        } else if self.picked_by.is_some() {
            self.picked_by
        } else if cx.text(&text_key()).is_some_and(|text| text.committed.is_some()) {
            Some(FontPick::Typed)
        } else if matches!(event, Some(EditEvent::Commit { .. })) {
            Some(FontPick::Step)
        } else {
            None
        };
        if picked.is_some() || host_picked.is_some() {
            self.note_pick(&mut cx, picked.as_ref(), picked_by, from.as_ref());
        }
        FontPickerOutput {
            edit,
            picked,
            picked_by,
            preview: self.preview,
            preview_style: self.preview_style,
            picked_style: self.picked_style,
            rested: self.rested,
            action: self.action,
            host_picked,
        }
    }
}

/// The closed field's wheel walk over `len` stops, `along` steps from `from`, taking each step with `step`.
#[doc(hidden)]
#[cfg(feature = "screen-testing")]
pub fn wheel_walk(len: usize, from: Option<usize>, along: f64, step: impl FnMut(Option<usize>, bool) -> Option<usize>) -> Option<usize> {
    FontPicker::wheel_walk(len, from, along, step)
}
