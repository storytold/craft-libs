//! Stories of `TextStyleOptions`: a character style with some rows included, a paragraph style and the Basic Paragraph.

use super::{StyleAttribute, StyleOptionValues, TextStyleOptions};
use crate::ui::character::{BaselinePosition, Caps, CharacterValues, Kerning, Leading, ParagraphValues, TextAlign};
use craft_theme::Rgba;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

fn families() -> Vec<String> {
    ["Hack", "Ubuntu", "Noto Serif"].map(str::to_owned).to_vec()
}

fn styles() -> Vec<String> {
    ["Regular", "Bold", "Italic"].map(str::to_owned).to_vec()
}

fn character_values() -> CharacterValues {
    CharacterValues {
        family: Some("Ubuntu".to_owned()),
        style: Some("Bold".to_owned()),
        size: Some(24.0),
        leading: Some(Leading::Auto),
        kerning: Some(Kerning::Metrics),
        tracking: Some(25.0),
        baseline_shift: Some(0.0),
        color: Some(Rgba([200, 60, 40, 255])),
        faux_bold: Some(false),
        faux_italic: Some(true),
        underline: Some(false),
        strikethrough: Some(false),
        ..CharacterValues::default()
    }
}

fn paragraph_values() -> ParagraphValues {
    ParagraphValues {
        align: Some(TextAlign::JustifyLeft),
        first_line_indent: Some(12.0),
        start_indent: Some(0.0),
        end_indent: Some(0.0),
        space_before: Some(0.0),
        space_after: Some(6.0),
        hyphenate: Some(true),
        ..ParagraphValues::default()
    }
}

#[story(TextStyleOptions<'static>, covers = [], drive = Drive::Never)]
fn character_style_with_some_rows_included(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut values = StyleOptionValues::new("Emphasis", character_values());
    values.included = vec![StyleAttribute::Font, StyleAttribute::Size, StyleAttribute::Color];
    let (families, styles) = (families(), styles());
    TextStyleOptions::new("Character Style Options", &values, &StyleAttribute::CHARACTER, &families, &styles).show(ui).into()
}

#[story(TextStyleOptions<'static>, covers = [], drive = Drive::Never)]
fn paragraph_style(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut values = StyleOptionValues::new("Heading", character_values());
    values.paragraph = Some(paragraph_values());
    values.included = vec![StyleAttribute::Align, StyleAttribute::SpaceAfter, StyleAttribute::Hyphenate];
    let rows: Vec<StyleAttribute> = StyleAttribute::PARAGRAPH.to_vec();
    let (families, styles) = (families(), styles());
    TextStyleOptions::new("Paragraph Style Options", &values, &rows, &families, &styles).show(ui).into()
}

#[story(TextStyleOptions<'static>, covers = [], drive = Drive::Never)]
fn basic_paragraph_not_renamable(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut values = StyleOptionValues::new("Basic Paragraph", character_values());
    values.paragraph = Some(paragraph_values());
    values.included = StyleAttribute::PARAGRAPH.to_vec();
    let rows: Vec<StyleAttribute> = StyleAttribute::PARAGRAPH.to_vec();
    let (families, styles) = (families(), styles());
    TextStyleOptions::new("Paragraph Style Options", &values, &rows, &families, &styles).renamable(false).show(ui).into()
}

#[story(TextStyleOptions<'static>, covers = [], drive = Drive::Never)]
fn page_of_a_character_style_dialog(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut values = StyleOptionValues::new("Emphasis", character_values());
    values.included = vec![StyleAttribute::BaselineShift];
    let (families, styles) = (families(), styles());
    TextStyleOptions::new("Character Style Options", &values, &[StyleAttribute::BaselineShift], &families, &styles)
        .page("Advanced Character Formats")
        .show(ui)
        .into()
}

#[story(TextStyleOptions<'static>, covers = [], drive = Drive::Never)]
fn page_with_kerning_case_position_and_roman_alignment(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let rows = [
        StyleAttribute::Size,
        StyleAttribute::Kerning,
        StyleAttribute::Tracking,
        StyleAttribute::Case,
        StyleAttribute::Position,
        StyleAttribute::Color,
        StyleAttribute::UprightRoman,
    ];
    let mut character = character_values();
    character.caps = Some(Caps::SmallCaps);
    character.position = Some(BaselinePosition::Normal);
    character.upright_roman = Some(true);
    let mut values = StyleOptionValues::new("Emphasis", character);
    values.included = vec![StyleAttribute::Kerning, StyleAttribute::Case, StyleAttribute::UprightRoman];
    let (families, styles) = (families(), styles());
    TextStyleOptions::new("Character Style Options", &values, &rows, &families, &styles).page("Basic Character Formats").show(ui).into()
}

#[story(TextStyleOptions<'static>, covers = [], drive = Drive::Never)]
fn page_of_a_paragraph_style_dialog_without_checks(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let rows = [StyleAttribute::Font, StyleAttribute::Size, StyleAttribute::Color, StyleAttribute::Underline, StyleAttribute::Align];
    let mut values = StyleOptionValues::new("Heading", character_values());
    values.paragraph = Some(paragraph_values());
    let (families, styles) = (families(), styles());
    TextStyleOptions::new("Paragraph Style Options", &values, &rows, &families, &styles).page("Basic Character Formats").unchecked().show(ui).into()
}

#[story(TextStyleOptions<'static>, covers = [], drive = Drive::Never)]
fn page_with_the_scales_baseline_shift_and_language(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let rows = [StyleAttribute::VerticalScale, StyleAttribute::HorizontalScale, StyleAttribute::BaselineShift, StyleAttribute::Language];
    let mut character = character_values();
    character.vertical_scale = Some(120.0);
    let mut values = StyleOptionValues::new("Emphasis", character);
    values.included = vec![StyleAttribute::VerticalScale];
    let languages = [("ar", "Arabic"), ("en-US", "English: USA")].map(|(tag, name)| (tag.to_owned(), name.to_owned()));
    let (families, styles) = (families(), styles());
    TextStyleOptions::new("Character Style Options", &values, &rows, &families, &styles)
        .page("Advanced Character Formats")
        .languages(&languages)
        .show(ui)
        .into()
}

#[story(TextStyleOptions<'static>, covers = [], drive = Drive::Never)]
fn page_whose_unset_attributes_look_blank(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut character = character_values();
    character.style = None;
    let mut values = StyleOptionValues::new("Emphasis", character);
    values.included = vec![StyleAttribute::Tracking, StyleAttribute::FauxItalic];
    let (families, styles) = (families(), styles());
    TextStyleOptions::new("Character Style Options", &values, &StyleAttribute::CHARACTER, &families, &styles)
        .page("Basic Character Formats")
        .blank_unset()
        .show(ui)
        .into()
}

#[story(TextStyleOptions<'static>, covers = [], drive = Drive::Never)]
fn page_with_the_opentype_features(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut character = character_values();
    character.opentype = vec!["liga", "onum", "frac"];
    let values = StyleOptionValues::new("Emphasis", character);
    let (families, styles) = (families(), styles());
    TextStyleOptions::new("Character Style Options", &values, &[StyleAttribute::OpenType], &families, &styles)
        .page("OpenType Features")
        .show(ui)
        .into()
}
