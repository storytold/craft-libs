//! `TextStyleOptions`: the body of the Character Style and Paragraph Style options dialogs, a name and one include
//! check with a field per row. The exception is the scale, Language and OpenType rows: they have no check. The scale and
//! Language rows take input while the style does not define them; the OpenType row's boxes always take input and never
//! report [`StyleOptionsChange::Include`].

use std::borrow::Cow;
use std::ops::RangeInclusive;
use std::sync::Arc;

use craft_behavior::{ColumnWidth, EditEvent, EditEvents, GestureId, IconId, Mixed};
use craft_theme::Srgba;
use craft_ui::buttons::IconButton;
use craft_ui::choice::{Checkbox, Swatch};
use craft_ui::contract::{
    Bind, Entry, FieldLayout, GlyphLabel, NoValue, Outcome, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing, clicked,
};
use craft_ui::display::{Divider, Text};
use craft_ui::form::Field;
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::patterns::form_dialogs::HostRequests;
use craft_ui::primitives::MixedMark;
use craft_ui::runtime::env::{Env, Label, UnitKind, with_env};
use craft_ui::style::TypeRole;
use craft_ui::text::{NumberEnter, NumberPick, RangeAlert, TextField};
use egui::{Response, Ui};

use super::paragraph::{INDENT_RANGE, SPACE_RANGE};
use super::rows::{
    LeadingField, LengthRow, Lengths, OrBlank, PlainRow, RowAlerts, RowLook, RowMode, Toggle, at_decimals, dressed_select_row, family_field,
    hidden_side, leading_menu, leading_row, mark, mixed, named_leading_row, named_style_leading_row, number_change, number_presets, plain,
    select_row, size_menu, string_entries, style_leading_row, toggle_row,
};
use super::{
    AUTO_LEADING, BaselinePosition, Caps, CharacterChange, CharacterValues, CharacterWords, FINE_LEADING_RANGE, FINE_SIZE_RANGE, Kerning,
    LEADING_RANGE, Leading, METRICS_ROW, OPTICAL_ROW, ParagraphChange, ParagraphValues, ParagraphWords, SCALE_RANGE, SHIFT_RANGE, SIZE_RANGE,
    TRACKING_PRESETS, TRACKING_RANGE, TWO_COLUMNS, TextAlign, kerning_of, kerning_shown,
};
use crate::ui::length::{DocUnit, fraction_decimals, report_decimals};

#[cfg(feature = "font-picker")]
use super::FontPickerSource;
#[cfg(feature = "font-picker")]
use craft_font_manager::picker::FontPick;

#[cfg(feature = "suite")]
pub(crate) mod stories;

craft_ui::words! {
    /// The words of the style options editor, English by default: the three short alignment names its rows show, and the
    /// names of the case, position and Roman alignment rows, what the Language list reads while the style sets no
    /// language, what the colour well tells assistive technology while the style sets no colour, and the two OpenType
    /// features the Character controls have no button for. The name field, the include checks and the close button are
    /// words the contract row does not list but the editor needs. The other labels come from the Character and Paragraph
    /// words.
    #[non_exhaustive]
    pub struct TextStyleOptionsWords {
        left: "styleOptions.left" = "Left";
        center: "styleOptions.center" = "Center";
        right: "styleOptions.right" = "Right";
        name: "styleOptions.name" = "Style name";
        include: template "styleOptions.include" = "Include {attribute}";
        close: "styleOptions.close" = "Close";
        case: "styleOptions.case" = "Case";
        position: "styleOptions.position" = "Position";
        normal: "styleOptions.normal" = "Normal";
        upright_roman: "styleOptions.uprightRoman" = "Standard vertical Roman alignment";
        no_language: "styleOptions.noLanguage" = "Multiple";
        not_set: "styleOptions.notSet" = "Not set";
        oldstyle: "styleOptions.oldstyle" = "Oldstyle";
        ornaments: "styleOptions.ornaments" = "Ornaments";
    }
}

/// The key of the colour request the colour well makes.
pub const STYLE_COLOR_KEY: &str = "textStyle.color";

/// An attribute a style may define; the rows of the options editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum StyleAttribute {
    /// Family.
    Font,
    /// Size.
    Size,
    /// Leading.
    Leading,
    /// Tracking.
    Tracking,
    /// Baseline shift.
    BaselineShift,
    /// Colour.
    Color,
    /// Faux bold.
    FauxBold,
    /// Faux italic.
    FauxItalic,
    /// Underline.
    Underline,
    /// Strikethrough.
    Strikethrough,
    /// Alignment.
    Align,
    /// First-line indent.
    FirstLineIndent,
    /// Start indent.
    StartIndent,
    /// End indent.
    EndIndent,
    /// Space before.
    SpaceBefore,
    /// Space after.
    SpaceAfter,
    /// Hyphenate.
    Hyphenate,
    /// Kerning. In a row list, a Kerning row right before Tracking shares its line.
    Kerning,
    /// Normal, All Caps or Small Caps; a line sets it apart from the rows above.
    Case,
    /// Normal, Superscript or Subscript.
    Position,
    /// The standard vertical alignment of Roman letters, which stands them upright in vertical type.
    UprightRoman,
    /// Vertical scale, a whole percentage. A scale has no include check: its field is blank while the style does not
    /// define it, takes input all the same; a committed value reports the attribute as included first, and emptying
    /// it reports the attribute as no longer included. With [`TextStyleOptions::unchecked`] or
    /// [`TextStyleOptions::blank_unset`] a committed value is reported alone: the app includes the attribute with it.
    /// In a row list, Vertical scale, Horizontal scale and Baseline shift share one line when they follow each other.
    VerticalScale,
    /// Horizontal scale, as [`VerticalScale`](Self::VerticalScale).
    HorizontalScale,
    /// Language, below a line. It has no include check and takes input while the style does not define it: the list
    /// then reads "Multiple"; a language picked reports the attribute as included first. With
    /// [`TextStyleOptions::unchecked`] or [`TextStyleOptions::blank_unset`] a language picked is reported alone: the
    /// app includes the attribute with it. The row shows once [`TextStyleOptions::languages`] is given.
    Language,
    /// Ten OpenType features as checkboxes in two columns. They have no include check: a box is ticked while its tag is
    /// in [`CharacterValues::opentype`], and a click reports [`CharacterChange::OpenType`]. An app whose text has a
    /// feature on by default leaves it out of the values of a style that does not set it.
    OpenType,
}

impl StyleAttribute {
    /// The rows every character style editor offers. The others are extra: an app that stores them lists them
    /// itself.
    pub const CHARACTER: [StyleAttribute; 10] = [
        StyleAttribute::Font,
        StyleAttribute::Size,
        StyleAttribute::Leading,
        StyleAttribute::Tracking,
        StyleAttribute::BaselineShift,
        StyleAttribute::Color,
        StyleAttribute::FauxBold,
        StyleAttribute::FauxItalic,
        StyleAttribute::Underline,
        StyleAttribute::Strikethrough,
    ];

    /// The rows of a paragraph style.
    pub const PARAGRAPH: [StyleAttribute; 7] = [
        StyleAttribute::Align,
        StyleAttribute::FirstLineIndent,
        StyleAttribute::StartIndent,
        StyleAttribute::EndIndent,
        StyleAttribute::SpaceBefore,
        StyleAttribute::SpaceAfter,
        StyleAttribute::Hyphenate,
    ];
}

/// The values the options editor shows: the style's name, its attribute values, and which attributes it defines.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct StyleOptionValues {
    /// The style's name.
    pub name: String,
    /// The character attributes (a paragraph style's character part too).
    pub character: CharacterValues,
    /// The paragraph attributes; `None` for a character style.
    pub paragraph: Option<ParagraphValues>,
    /// The attributes the style defines; the others are inherited.
    pub included: Vec<StyleAttribute>,
}

impl StyleOptionValues {
    /// A style named `name` with `character` values, no paragraph part and no attribute included.
    pub fn new(name: impl Into<String>, character: CharacterValues) -> Self {
        StyleOptionValues { name: name.into(), character, paragraph: None, included: Vec::new() }
    }

    /// Whether the style defines `attribute`.
    pub fn includes(&self, attribute: StyleAttribute) -> bool {
        self.included.contains(&attribute)
    }
}

/// One change from the options editor.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum StyleOptionsChange {
    /// The style's new name.
    Rename(String),
    /// An include check switched; or a scale field was emptied (`on` false), or a scale value or a language was
    /// committed while the style did not define it (`on` true, reported before the value's change), the rows that have
    /// no check. With [`TextStyleOptions::unchecked`] or [`TextStyleOptions::blank_unset`] no `on` true comes before a
    /// value's change. [`TextStyleOptions::blank_unset`] also reports `on` false for other attributes, as it says.
    #[non_exhaustive]
    Include {
        /// The attribute.
        attribute: StyleAttribute,
        /// Whether the style defines it now.
        on: bool,
    },
    /// A character field.
    Character(CharacterChange),
    /// A paragraph field.
    Paragraph(ParagraphChange),
}

impl StyleOptionsChange {
    /// The include check of `attribute` switched to `on`; for a row without a check, the attribute included (`on`) by
    /// a value typed or picked, or left out (`!on`) by an emptied field.
    pub fn include(attribute: StyleAttribute, on: bool) -> Self {
        StyleOptionsChange::Include { attribute, on }
    }
}

/// What the options editor did this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct TextStyleOptionsOutput {
    /// The editor's response.
    pub response: Response,
    /// The edit events of this pass.
    pub edits: Vec<EditEvent<StyleOptionsChange>>,
    /// The key of the host's font row picked in this pass (only with `font-picker`).
    /// Such a row is no family, so [`Self::edits`] has no edit for it.
    pub host_picked: Option<String>,
    /// How the font picker picked the family or the host row of this pass: a row of the open list, a typed name, or a
    /// step of the closed field. `None` in a pass without such a pick.
    #[cfg(feature = "font-picker")]
    pub family_picked_by: Option<FontPick>,
    /// The colour well was clicked (key [`STYLE_COLOR_KEY`]).
    pub requests: HostRequests,
    /// The editor asks to close.
    pub closed: bool,
    /// With [`checked_entries`](TextStyleOptions::checked_entries), a number typed into the size, leading, kerning,
    /// tracking, baseline shift, indent or space field outside its range was clamped to the nearest limit, in the pass it committed.
    /// The edit in [`Self::edits`] carries the kept value; the host words the report as its out-of-range alert.
    pub out_of_range: Option<RangeAlert>,
    /// With [`checked_entries`](TextStyleOptions::checked_entries), the size field let go of text that is no number, in
    /// that pass. The size stays as it was; the host words the report as its invalid-entry alert over the range.
    pub invalid_size: Option<RangeAlert>,
    /// With [`checked_entries`](TextStyleOptions::checked_entries), an indent field let go of text that is no number, in
    /// that pass. The indent stays as it was; the host words the report as its invalid-entry alert over the range.
    pub invalid_indent: Option<RangeAlert>,
}

impl Outcome for TextStyleOptionsOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The alignment select's rows: each alignment and the key its entry carries.
const ALIGNS: [(TextAlign, &str); 7] = [
    (TextAlign::Left, "left"),
    (TextAlign::Center, "center"),
    (TextAlign::Right, "right"),
    (TextAlign::JustifyLeft, "justify-left"),
    (TextAlign::JustifyCenter, "justify-center"),
    (TextAlign::JustifyRight, "justify-right"),
    (TextAlign::JustifyAll, "justify-all"),
];

/// Whether the rows stand on the page of a dialog ([`TextStyleOptions::page`]): the check has a column of its own
/// width and the field takes the rest of the row, instead of half the row each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
struct OnPage(bool);

/// The columns of a row on the page of a dialog, or of one that shares its line: the include check only as wide as it is.
const NARROW_CHECK: [ColumnWidth; 2] = [ColumnWidth::Toggle, ColumnWidth::fill(1.0)];

/// The columns of a line of three rows.
const THREE_COLUMNS: [ColumnWidth; 3] = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];

/// Whether `next`, right after `row` in the row list, shares its line.
fn shares_line(row: StyleAttribute, next: StyleAttribute) -> bool {
    matches!(
        (row, next),
        (StyleAttribute::Kerning, StyleAttribute::Tracking)
            | (StyleAttribute::VerticalScale, StyleAttribute::HorizontalScale)
            | (StyleAttribute::HorizontalScale, StyleAttribute::BaselineShift)
    )
}

/// The options of a character or paragraph style: a name field, then one include check and field per row of `rows`.
/// A row that is not included shows the inherited value and takes no input; every length row is in the type unit. The
/// scale and Language rows are the exception: they have no include check, show a blank field (or "Multiple") instead of
/// the inherited value while not included, and take input; a value typed or picked there is reported after the change
/// that includes the attribute. The [`StyleAttribute::OpenType`] row has no check either: its boxes, one per feature,
/// always take input, whether or not [`StyleOptionValues::included`] holds the row, and never report
/// [`StyleOptionsChange::Include`]. With [`unchecked`](Self::unchecked) no row has an include check, and with
/// [`blank_unset`](Self::blank_unset) no character row has one; under either, a value typed or picked is reported
/// alone, with no change before it that includes the attribute.
#[must_use = "show the editor with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct TextStyleOptions<'a> {
    label: Label,
    values: &'a StyleOptionValues,
    rows: &'a [StyleAttribute],
    families: &'a [String],
    styles: &'a [String],
    /// The unit the length fields show. Default points.
    #[prop]
    unit: DocUnit,
    /// The name field takes input.
    #[prop]
    renamable: bool,
    /// The editor is the page of this name in a dialog, which has the title and the close button: no title row, the
    /// page's name as a heading with a line under it between the name field and the rows, and the Enter that ends an
    /// edit, or that the field refuses, stays in its field; an Enter with no edit under way reaches the dialog's OK.
    /// Under the app's [`NumberEnter::Commits`] the number fields keep every Enter.
    #[prop(into)]
    page: Option<Label>,
    /// The rows have no include check: every field shows its value and takes input, and an edit alone includes its
    /// attribute, which the app sets with the change. The scale and Language rows show their value too, and report no
    /// inclusion before a change; a missing language is a blank field. Emptying the kerning sets
    /// Metrics. The four switches are checkboxes with their names. For a style that always has a value to show, such as
    /// a paragraph style.
    #[prop(flag)]
    unchecked: bool,
    /// The number fields take values as a style's options do in the reference application (photocraft#28054, #29178): a
    /// size and a leading shown in points go down to 0.01 pt, automatic leading reads "(Auto)" and can be typed, and a
    /// typed tracking is rounded to a whole number. A typed number outside its range is reported in
    /// [`TextStyleOptionsOutput::out_of_range`]; the scale rows clamp without a report.
    ///
    /// For a character style, Shift+Up and Shift+Down add ten to a size in points as it is, and text that is no number
    /// in the size field is reported in [`TextStyleOptionsOutput::invalid_size`]. For a paragraph style (the values have
    /// a [`paragraph`](StyleOptionValues::paragraph)), Up and Down add 0.05 to a start indent in points as it is and
    /// 0.5 with Shift, and such text in an indent is reported in [`TextStyleOptionsOutput::invalid_indent`].
    #[prop(flag)]
    checked_entries: bool,
    /// The Language row's `(tag, name)` pairs, in the order of its list. Without them the editor shows no such row.
    #[prop]
    languages: Option<&'a [(String, String)]>,
    /// The character rows have no include check, and an attribute the style does not define looks unset instead of
    /// showing the inherited value (photocraft#28095): an empty field, Normal, no tick, or a white well with a question
    /// mark. Every field takes input, and an edit alone includes its attribute: the app sets it with the change. That
    /// goes for the scale and Language rows too: no [`StyleOptionsChange::Include`] with `on` true comes before their
    /// value, unlike without this option, so an app that keeps the included attributes adds the attribute when it
    /// applies the value. Emptying the size, the tracking, the baseline shift or a scale reports
    /// [`StyleOptionsChange::Include`] with `on` false; emptying the kerning sets Metrics, and emptying the leading, or
    /// passing it empty with Tab, sets Auto; a Tab that leaves text the field refuses sets nothing. An edit of an unset
    /// size, leading, kerning, tracking, baseline shift or scale reports the attribute not included as its value from
    /// before, so a cancelled one leaves it out. So does the [`EditEvent::Update`] of an unset one that is empty again
    /// while still being edited. The four switches are checkboxes with their names.
    /// The style list takes input once the style defines a family, and shows [`CharacterValues::style`] as given, so an
    /// app leaves it `None` for a style that defines none. The paragraph rows keep their checks.
    #[prop(flag)]
    blank_unset: bool,
    /// The family field is craft-font-manager's font picker over `source`.
    #[cfg(feature = "font-picker")]
    #[prop(name = "font_picker")]
    picker: Option<FontPickerSource<'a>>,
}

/// What Up and Down add to the start indent of a paragraph style, in points, and the decimals that show it.
const INDENT_ARROW_STEP: f64 = 0.05;
const INDENT_DECIMALS: usize = 2;

/// An indent row. With `checked` it reports a clamped number and text that is no number; with `fine_step` Up and Down
/// add [`INDENT_ARROW_STEP`] to the value as it is.
fn indent_row(lengths: &Lengths<'_>, ui: &mut Ui, row: LengthRow<'_>, checked: bool, fine_step: bool) -> (EditEvents<Option<f64>>, RowAlerts) {
    let look = RowLook { reports_text: checked, arrow_step: fine_step.then_some(INDENT_ARROW_STEP), ..RowLook::default() };
    let Some(out) = lengths.row_output(ui, row, None, fine_step.then_some(INDENT_DECIMALS), RowMode::Panel, look) else {
        return Default::default();
    };
    let alerts = if checked {
        RowAlerts { out_of_range: out.out_of_range, invalid_entry: out.invalid_entry, ..RowAlerts::default() }
    } else {
        RowAlerts::default()
    };
    (out.edit.events, alerts)
}

impl<'a> TextStyleOptions<'a> {
    /// The editor named `label` over `values`, with the `rows` to show, the installed `families` and the family's
    /// `styles`.
    pub fn new(
        label: impl Into<Label>,
        values: &'a StyleOptionValues,
        rows: &'a [StyleAttribute],
        families: &'a [String],
        styles: &'a [String],
    ) -> Self {
        TextStyleOptions {
            label: label.into(),
            values,
            rows,
            families,
            styles,
            unit: DocUnit::points(),
            renamable: true,
            page: None,
            unchecked: false,
            checked_entries: false,
            languages: None,
            blank_unset: false,
            #[cfg(feature = "font-picker")]
            picker: None,
        }
    }

    /// Shows the editor and returns the changes the user made.
    pub fn show(self, ui: &mut Ui) -> TextStyleOptionsOutput {
        let (label, values, rows) = (self.label, self.values, self.rows);
        let (families, styles, unit, renamable, page) = (self.families, self.styles, self.unit, self.renamable, self.page);
        let unchecked = self.unchecked;
        let checked = self.checked_entries;
        let languages = self.languages;
        let blank = self.blank_unset;
        let shown_character = if blank { Cow::Owned(without_unset(values)) } else { Cow::Borrowed(&values.character) };
        let c: &CharacterValues = &shown_character;
        #[cfg(feature = "font-picker")]
        let mut picker = self.picker;
        #[cfg(feature = "font-picker")]
        let picks_font = picker.is_some();
        #[cfg(not(feature = "font-picker"))]
        let picks_font = false;
        let env = Env::of(ui);
        let words = env.words::<TextStyleOptionsWords>();
        let cw = env.words::<CharacterWords>();
        let pw = env.words::<ParagraphWords>();
        let units = env.units();
        let lengths = Lengths { units: &units, unit, target: None };

        // Checked, a field in points goes down to 0.01 pt and paints the decimals its range ends in.
        let fine = checked && unit.kind == UnitKind::Points;
        let (size_range, leading_range) = if fine { (FINE_SIZE_RANGE, FINE_LEADING_RANGE) } else { (SIZE_RANGE, LEADING_RANGE) };
        let painted = |range: &RangeInclusive<f64>, held: Option<f32>| {
            if fine { fraction_decimals(&units, unit, range.clone(), held.map(f64::from)) } else { None }
        };
        let (mut out_of_range, mut invalid_size, mut invalid_indent) = (None, None, None);
        let mut host_picked = None;
        #[cfg(feature = "font-picker")]
        let mut family_picked_by = None;

        let size_presets = size_menu(&units, unit);
        let leading_presets = leading_menu(&cw, c.leading, &size_presets);
        let tracking_presets = number_presets(&units, TRACKING_PRESETS.iter().copied());

        // Metrics is what text has that sets no kerning, so it is checked for a missing value too.
        let by_metrics = !matches!(c.kerning, Some(Kerning::Optical | Kerning::Manual(_)));
        let kerning_presets = [
            Entry::new(NumberPick::Choice(METRICS_ROW), cw.metrics.clone()).checked(by_metrics),
            Entry::new(NumberPick::Choice(OPTICAL_ROW), cw.optical.clone()).checked(c.kerning == Some(Kerning::Optical)),
        ];
        let case_entries = [
            Entry::new(Caps::Normal, words.normal.clone()),
            Entry::new(Caps::AllCaps, cw.all_caps.clone()),
            Entry::new(Caps::SmallCaps, cw.small_caps.clone()),
        ];
        let position_entries = [
            Entry::new(BaselinePosition::Normal, words.normal.clone()),
            Entry::new(BaselinePosition::Superscript, cw.superscript.clone()),
            Entry::new(BaselinePosition::Subscript, cw.subscript.clone()),
        ];

        // The word of an unset language heads its list, greyed, as the reference application has it.
        // Without checks no word stands for one, so the field stays blank.
        let unset = (!unchecked).then(|| [Entry::new(String::new(), words.no_language.clone()).enabled(false), Entry::separator()]);
        let language_entries: Vec<Entry<String>> =
            unset.into_iter().flatten().chain(string_entries(languages.unwrap_or_default().iter().cloned())).collect();

        let style_entries = string_entries(styles.iter().map(|name| (name.clone(), name.clone())));
        let align_entries: Vec<Entry<String>> = ALIGNS
            .iter()
            .map(|&(align, key)| {
                let name = match align {
                    TextAlign::Left => &words.left,
                    TextAlign::Center => &words.center,
                    TextAlign::Right => &words.right,
                    TextAlign::JustifyLeft => &pw.justify_left,
                    TextAlign::JustifyCenter => &pw.justify_center,
                    TextAlign::JustifyRight => &pw.justify_right,
                    TextAlign::JustifyAll => &pw.justify_all,
                };
                Entry::new(key.to_owned(), name.as_str().to_owned())
            })
            .collect();
        let has_paragraph = values.paragraph.is_some();
        let paragraph = values.paragraph.clone().unwrap_or_default();

        let mut edits: Vec<EditEvent<StyleOptionsChange>> = Vec::new();
        let mut requests = HostRequests::new();
        let mut closed = false;

        let mut body = |ui: &mut Ui| {
            if page.is_none() {
                Row::new().fill_width().show(ui, |ui, _| {
                    Text::new(label.clone()).show(ui);
                    let close = IconButton::new(IconId::new("close")).label(words.close.clone()).show(ui);
                    closed = clicked(&close);
                });
            }
            let renamed = Field::new(words.name.clone()).show(ui, |ui, _| {
                let field = TextField::new(words.name.clone(), Bind::given(values.name.clone())).enabled(renamable);
                if page.is_some() { field.enter_ends_edit() } else { field }.show(ui).events
            });
            edits.extend(renamed.inner.unwrap_or_default().map(StyleOptionsChange::Rename));
            if let Some(page) = &page {
                Text::new(page.clone()).role(TypeRole::Heading).show(ui);
                Divider::horizontal().show(ui);
            }

            // A row that shares its line has room for a mark in its field only, as in the Character controls.
            let mut show_row = |ui: &mut Ui, attribute: StyleAttribute, shares: bool| {
                let on = values.includes(attribute);
                // Without include checks a scale or the language shows its value, and its edit alone includes it.
                let shown = on || unchecked;
                // With blank attributes an edit alone defines its attribute: no inclusion goes before it.
                let defined = shown || blank;
                let columns: Option<&'static [ColumnWidth]> =
                    match (unchecked || (blank && !StyleAttribute::PARAGRAPH.contains(&attribute)), shares || Env::of(ui).get::<OnPage>().0) {
                        (true, _) => None,
                        (false, true) => Some(&NARROW_CHECK),
                        (false, false) => Some(&TWO_COLUMNS),
                    };
                // A field without a check beside it has its name in front of it.
                let named = |label: &Label| if unchecked || blank { text_side(label) } else { hidden_side() };
                let number = |events, change: fn(f32) -> CharacterChange| {
                    if blank { emptied_unsets(events, attribute, change) } else { character(number_change(events, change)) }
                };
                let toggle = |ui: &mut Ui, name: &Label, icon, on, change: fn(bool) -> CharacterChange| {
                    if unchecked || blank {
                        character(Checkbox::new(Bind::given(mixed(on))).label(name.clone()).show(ui).events.map(change))
                    } else {
                        toggle_field(ui, name, icon, on, change)
                    }
                };
                match attribute {
                    StyleAttribute::Font => include_row(ui, &words, columns, attribute, on, |ui| {
                        let mut found = Vec::new();
                        let mut family = |ui: &mut Ui| {
                            #[cfg(feature = "font-picker")]
                            let family = family_field(ui, &cw, c, families, None, Some(Sizing::FillWidth), picker.as_mut());
                            #[cfg(not(feature = "font-picker"))]
                            let family = family_field(ui, &cw, c, families, None, Some(Sizing::FillWidth));
                            #[cfg(feature = "font-picker")]
                            {
                                family_picked_by = family.picked_by;
                            }
                            host_picked = family.host_picked;
                            found.extend(character(family.edits));
                        };
                        if !(unchecked || blank) {
                            family(ui);
                        } else if picks_font {
                            Field::new(cw.family.clone()).side(text_side(&cw.family)).show(ui, |ui, _| family(ui));
                        } else {
                            let family_entries = string_entries(families.iter().map(|name| (name.clone(), name.clone())));
                            let (side, value) = (text_side(&cw.family), mixed(c.family.clone()));
                            found.extend(character(dressed_select_row(
                                ui,
                                &cw.family,
                                side,
                                value,
                                &family_entries,
                                CharacterChange::Family,
                                |select| {
                                    let select = select.sizing(Sizing::FillWidth);
                                    if blank { select.mixed_label("") } else { select }
                                },
                            )));
                        }
                        let style = mixed(c.style.clone());
                        found.extend(character(dressed_select_row(
                            ui,
                            &cw.style,
                            named(&cw.style),
                            style,
                            &style_entries,
                            CharacterChange::Style,
                            |select| {
                                let select = select.sizing(Sizing::FillWidth);
                                if blank { select.enabled(on).mixed_label("") } else { select }
                            },
                        )));
                        found
                    }),
                    StyleAttribute::Size => include_row(ui, &words, columns, attribute, on, |ui| {
                        let row = LengthRow {
                            label: cw.size.clone(),
                            side: text_side(&cw.size),
                            value: c.size,
                            range: size_range.clone(),
                            presets: &size_presets,
                            disabled: None,
                        };
                        // In a paragraph style's options the size keeps its steps, and text that is no number goes unreported.
                        let of_character = values.paragraph.is_none();
                        let look =
                            RowLook { reports_text: checked && of_character, shift_adds_ten: fine && of_character, blank, ..RowLook::default() };
                        let Some(out) = lengths.row_output(ui, row, None, painted(&size_range, c.size), RowMode::Panel, look) else {
                            return Vec::new();
                        };
                        if checked {
                            let ends = report_decimals(&units, unit, size_range.clone());
                            out_of_range = out_of_range.take().or(at_decimals(out.out_of_range, ends));
                            invalid_size = invalid_size.take().or(at_decimals(out.invalid_entry, ends));
                        }
                        number(out.edit.events, CharacterChange::Size)
                    }),
                    StyleAttribute::Leading => include_row(ui, &words, columns, attribute, on, |ui| {
                        let side = text_side(&cw.leading);
                        // With blank attributes the value before an edit of an unset leading is none, which is the
                        // attribute not included.
                        let reported = |found: Vec<EditEvent<CharacterChange>>, went_unset: Option<GestureId>| {
                            if !blank {
                                return character(found);
                            }
                            let unset = |before: &Mixed<CharacterChange>| matches!(before, Mixed::Mixed);
                            found
                                .into_iter()
                                .map(|event| match event {
                                    EditEvent::Update { id, .. } if went_unset == Some(id) => {
                                        EditEvent::update(id, StyleOptionsChange::include(attribute, false))
                                    }
                                    // A picked Auto names no value before it, over a set leading too.
                                    EditEvent::Set { .. } if c.leading.is_some() => event.map(StyleOptionsChange::Character),
                                    _ => restoring_unset(event, attribute, unset, StyleOptionsChange::Character),
                                })
                                .collect()
                        };
                        if !checked {
                            if !blank {
                                return reported(leading_row(&lengths, ui, &cw, side, c.leading, c.size, &leading_presets), None);
                            }
                            let (found, went_unset) = style_leading_row(&lengths, ui, &cw, side, c.leading, c.size, &leading_presets);
                            return reported(found, went_unset);
                        }
                        let held = match c.leading {
                            Some(Leading::Fixed(points)) => Some(points),
                            Some(Leading::Auto) => c.size.map(|size| size * AUTO_LEADING),
                            None => None,
                        };
                        let setup = LeadingField {
                            range: leading_range.clone(),
                            decimals: painted(&leading_range, held),
                            report_decimals: report_decimals(&units, unit, leading_range.clone()),
                            presets: &leading_presets,
                            key: None,
                        };
                        let (found, alert, went_unset) = if blank {
                            named_style_leading_row(&lengths, ui, &cw, side, c.leading, c.size, setup)
                        } else {
                            let (found, alert) = named_leading_row(&lengths, ui, &cw, side, c.leading, c.size, setup);
                            (found, alert, None)
                        };
                        out_of_range = out_of_range.take().or(alert);
                        reported(found, went_unset)
                    }),
                    StyleAttribute::Tracking => include_row(ui, &words, columns, attribute, on, |ui| {
                        let row = PlainRow {
                            label: cw.tracking.clone(),
                            side: if shares {
                                mark(GlyphLabel::text("VA"), Some(cw.tracking_hint.clone()), FieldLayout::Inside)
                            } else {
                                text_side(&cw.tracking)
                            },
                            value: if blank { Mixed::Same(c.tracking.map(f64::from)) } else { plain(c.tracking) },
                            range: TRACKING_RANGE,
                            percent: false,
                            presets: &tracking_presets,
                            disabled: None,
                        };
                        let (event, _, alert) = lengths.plain_keyed(ui, row, None, checked);
                        out_of_range = out_of_range.take().or(alert.filter(|_| checked));
                        number(event, CharacterChange::Tracking)
                    }),
                    StyleAttribute::BaselineShift => include_row(ui, &words, columns, attribute, on, |ui| {
                        let row = LengthRow {
                            label: cw.baseline_shift.clone(),
                            side: if shares { mark(GlyphLabel::text("Aª"), None, FieldLayout::Inside) } else { text_side(&cw.baseline_shift) },
                            value: c.baseline_shift,
                            range: SHIFT_RANGE,
                            presets: &[],
                            disabled: None,
                        };
                        let look = RowLook { blank, ..RowLook::default() };
                        let Some(out) = lengths.row_output(ui, row, None, None, RowMode::Panel, look) else { return Vec::new() };
                        out_of_range = out_of_range.take().or(out.out_of_range.filter(|_| checked));
                        number(out.edit.events, CharacterChange::BaselineShift)
                    }),
                    StyleAttribute::Color => include_row(ui, &words, columns, attribute, on, |ui| {
                        let color = mixed(c.color.map(Srgba::from));
                        let well = Field::new(cw.text_color.clone()).side(named(&cw.text_color)).show(ui, |ui, _| {
                            let swatch = Swatch::new(cw.text_color.clone(), color).picker(STYLE_COLOR_KEY).sizing(Sizing::FillWidth);
                            let swatch =
                                if blank { swatch.mixed_mark(MixedMark::QuestionOnWhite).mixed_label(words.not_set.clone()) } else { swatch };
                            swatch.show(ui).pick_color
                        });
                        if let Some(request) = well.inner.flatten() {
                            requests.request_color(request);
                        }
                        Vec::new()
                    }),
                    StyleAttribute::FauxBold => include_row(ui, &words, columns, attribute, on, |ui| {
                        toggle(ui, &cw.faux_bold, "text_bold", c.faux_bold, CharacterChange::FauxBold)
                    }),
                    StyleAttribute::FauxItalic => include_row(ui, &words, columns, attribute, on, |ui| {
                        toggle(ui, &cw.faux_italic, "text_italic", c.faux_italic, CharacterChange::FauxItalic)
                    }),
                    StyleAttribute::Underline => include_row(ui, &words, columns, attribute, on, |ui| {
                        toggle(ui, &cw.underline, "text_underline", c.underline, CharacterChange::Underline)
                    }),
                    StyleAttribute::Strikethrough => include_row(ui, &words, columns, attribute, on, |ui| {
                        toggle(ui, &cw.strikethrough, "text_strikethrough", c.strikethrough, CharacterChange::Strikethrough)
                    }),
                    StyleAttribute::Align => include_row(ui, &words, columns, attribute, on, |ui| {
                        let key = paragraph.align.and_then(|align| ALIGNS.iter().find(|(a, _)| *a == align)).map(|(_, key)| (*key).to_owned());
                        // The entries come from ALIGNS, so every key is found.
                        let align_of = |key: String| {
                            ParagraphChange::Align(ALIGNS.iter().find(|(_, k)| *k == key).map_or_else(TextAlign::default, |(align, _)| *align))
                        };
                        paragraph_changes(select_row(
                            ui,
                            &pw.alignment,
                            named(&pw.alignment),
                            mixed(key),
                            &align_entries,
                            Some(Sizing::FillWidth),
                            align_of,
                        ))
                    }),
                    StyleAttribute::FirstLineIndent => include_row(ui, &words, columns, attribute, on, |ui| {
                        let row = LengthRow {
                            label: pw.first_line_indent.clone(),
                            side: text_side(&pw.first_line_indent),
                            value: paragraph.first_line_indent,
                            range: INDENT_RANGE,
                            presets: &[],
                            disabled: None,
                        };
                        let (event, alerts) = indent_row(&lengths, ui, row, checked, false);
                        out_of_range = out_of_range.take().or(alerts.out_of_range);
                        invalid_indent = invalid_indent.take().or(alerts.invalid_entry);
                        paragraph_changes(number_change(event, ParagraphChange::FirstLineIndent))
                    }),
                    StyleAttribute::StartIndent => include_row(ui, &words, columns, attribute, on, |ui| {
                        let row = LengthRow {
                            label: pw.start_indent.clone(),
                            side: text_side(&pw.start_indent),
                            value: paragraph.start_indent,
                            range: INDENT_RANGE,
                            presets: &[],
                            disabled: None,
                        };
                        let (event, alerts) = indent_row(&lengths, ui, row, checked, fine);
                        out_of_range = out_of_range.take().or(alerts.out_of_range);
                        invalid_indent = invalid_indent.take().or(alerts.invalid_entry);
                        paragraph_changes(number_change(event, ParagraphChange::StartIndent))
                    }),
                    StyleAttribute::EndIndent => include_row(ui, &words, columns, attribute, on, |ui| {
                        let row = LengthRow {
                            label: pw.end_indent.clone(),
                            side: text_side(&pw.end_indent),
                            value: paragraph.end_indent,
                            range: INDENT_RANGE,
                            presets: &[],
                            disabled: None,
                        };
                        let (event, alerts) = indent_row(&lengths, ui, row, checked, false);
                        out_of_range = out_of_range.take().or(alerts.out_of_range);
                        invalid_indent = invalid_indent.take().or(alerts.invalid_entry);
                        paragraph_changes(number_change(event, ParagraphChange::EndIndent))
                    }),
                    StyleAttribute::SpaceBefore => include_row(ui, &words, columns, attribute, on, |ui| {
                        let row = LengthRow {
                            label: pw.space_before.clone(),
                            side: text_side(&pw.space_before),
                            value: paragraph.space_before,
                            range: SPACE_RANGE,
                            presets: &[],
                            disabled: None,
                        };
                        let (event, _, alerts) = lengths.panel_row(ui, row, None, None, None, false);
                        out_of_range = out_of_range.take().or(alerts.out_of_range.filter(|_| checked));
                        paragraph_changes(number_change(event, ParagraphChange::SpaceBefore))
                    }),
                    StyleAttribute::SpaceAfter => include_row(ui, &words, columns, attribute, on, |ui| {
                        let row = LengthRow {
                            label: pw.space_after.clone(),
                            side: text_side(&pw.space_after),
                            value: paragraph.space_after,
                            range: SPACE_RANGE,
                            presets: &[],
                            disabled: None,
                        };
                        let (event, _, alerts) = lengths.panel_row(ui, row, None, None, None, false);
                        out_of_range = out_of_range.take().or(alerts.out_of_range.filter(|_| checked));
                        paragraph_changes(number_change(event, ParagraphChange::SpaceAfter))
                    }),
                    StyleAttribute::Hyphenate => include_row(ui, &words, columns, attribute, on, |ui| {
                        let out = Checkbox::new(Bind::given(mixed(paragraph.hyphenate))).label(pw.hyphenate.clone()).show(ui);
                        paragraph_changes(out.events.map(ParagraphChange::Hyphenate))
                    }),
                    StyleAttribute::Kerning => include_row(ui, &words, columns, attribute, on, |ui| {
                        let shown = c.kerning.map(kerning_shown);
                        let side = if shares {
                            mark(GlyphLabel::icon(IconId::new("text_cursor")), Some(cw.kerning_hint.clone()), FieldLayout::Inside)
                        } else {
                            text_side(&cw.kerning)
                        };
                        let field = (cw.kerning.clone(), side);
                        if blank {
                            let (event, alert) = lengths.kerning(ui, field, Mixed::Same(OrBlank(shown)), &kerning_presets, None, true);
                            out_of_range = out_of_range.take().or(alert.filter(|_| checked));
                            let change = |OrBlank(value): OrBlank<_>| {
                                StyleOptionsChange::Character(CharacterChange::Kerning(value.map_or(Kerning::Metrics, kerning_of)))
                            };
                            let unset = |before: &Mixed<OrBlank<_>>| matches!(before, Mixed::Same(OrBlank(None)));
                            return event
                                .into_iter()
                                .map(|event| match event {
                                    // Blank again while still being edited sets nothing; an edit that ends blank sets
                                    // Metrics.
                                    EditEvent::Update { id, value: OrBlank(None), .. } => {
                                        EditEvent::update(id, StyleOptionsChange::include(attribute, false))
                                    }
                                    event => restoring_unset(event, attribute, unset, change),
                                })
                                .collect();
                        }
                        // Without a check to unset it, the emptied field is Metrics, what text has that sets no kerning.
                        let (event, alert) = if unchecked {
                            let (event, alert) = lengths.kerning(ui, field, Mixed::Same(OrBlank(shown)), &kerning_presets, None, true);
                            (event.map(|OrBlank(value)| value.map_or(Kerning::Metrics, kerning_of)), alert)
                        } else {
                            let (event, alert) = lengths.kerning(ui, field, mixed(shown), &kerning_presets, None, true);
                            (event.map(kerning_of), alert)
                        };
                        out_of_range = out_of_range.take().or(alert.filter(|_| checked));
                        character(event.map(CharacterChange::Kerning))
                    }),
                    StyleAttribute::Case => include_row(ui, &words, columns, attribute, on, |ui| {
                        let (side, value) = (text_side(&words.case), mixed(c.caps));
                        character(dressed_select_row(ui, &words.case, side, value, &case_entries, CharacterChange::Caps, |select| {
                            let select = select.sizing(Sizing::FillWidth);
                            if blank { select.mixed_label(words.normal.clone()) } else { select }
                        }))
                    }),
                    StyleAttribute::Position => include_row(ui, &words, columns, attribute, on, |ui| {
                        let (side, value) = (text_side(&words.position), mixed(c.position));
                        character(dressed_select_row(ui, &words.position, side, value, &position_entries, CharacterChange::Position, |select| {
                            let select = select.sizing(Sizing::FillWidth);
                            if blank { select.mixed_label(words.normal.clone()) } else { select }
                        }))
                    }),
                    StyleAttribute::UprightRoman => include_row(ui, &words, columns, attribute, on, |ui| {
                        let out = Checkbox::new(Bind::given(mixed(c.upright_roman))).label(words.upright_roman.clone()).show(ui);
                        character(out.events.map(CharacterChange::UprightRoman))
                    }),
                    StyleAttribute::VerticalScale => unchecked_row(ui, columns, |ui| {
                        let field = (cw.vertical_scale.clone(), mark(GlyphLabel::text("↕T"), None, FieldLayout::Inside));
                        let event = lengths.blank_percent(ui, field, c.vertical_scale.filter(|_| shown), SCALE_RANGE);
                        unset_when_emptied(event, attribute, defined, &cw.vertical_scale, CharacterChange::VerticalScale)
                    }),
                    StyleAttribute::HorizontalScale => unchecked_row(ui, columns, |ui| {
                        let field = (cw.horizontal_scale.clone(), mark(GlyphLabel::text("↔T"), None, FieldLayout::Inside));
                        let event = lengths.blank_percent(ui, field, c.horizontal_scale.filter(|_| shown), SCALE_RANGE);
                        unset_when_emptied(event, attribute, defined, &cw.horizontal_scale, CharacterChange::HorizontalScale)
                    }),
                    StyleAttribute::Language => unchecked_row(ui, columns, |ui| {
                        // Without checks a missing language is what the text results in: a blank face, not a mix.
                        let tag = if unchecked {
                            Mixed::Same(c.language.clone().unwrap_or_default())
                        } else {
                            mixed(c.language.clone().filter(|tag| on && !tag.is_empty()))
                        };
                        let side = text_side(&cw.language);
                        let picked = dressed_select_row(ui, &cw.language, side, tag, &language_entries, CharacterChange::Language, |select| {
                            let select = select.sizing(Sizing::FillWidth);
                            // The word greys a row of its own into the list, for a style that leaves the language out.
                            if unchecked { select } else { select.mixed_label(words.no_language.clone()) }
                        });
                        including(character(picked), attribute, defined, &cw.language)
                    }),
                    StyleAttribute::OpenType => opentype_boxes(ui, &words, &cw, &c.opentype),
                }
            };
            let rows: Vec<StyleAttribute> = rows
                .iter()
                .copied()
                .filter(|row| has_paragraph || !StyleAttribute::PARAGRAPH.contains(row))
                .filter(|row| languages.is_some() || *row != StyleAttribute::Language)
                .collect();
            for (index, line) in rows.chunk_by(|row, next| shares_line(*row, *next)).enumerate() {
                // The heading of a page has its line already: a line is drawn between rows only.
                if let [StyleAttribute::Case | StyleAttribute::Language] = line
                    && (index > 0 || page.is_none())
                {
                    Divider::horizontal().show(ui);
                }
                match line {
                    [attribute] => edits.extend(show_row(ui, *attribute, false)),
                    _ => {
                        let columns: &'static [ColumnWidth] = if line.len() == 2 { &TWO_COLUMNS } else { &THREE_COLUMNS };
                        Grid::new(columns).fill_width().show(ui, |ui, _| {
                            for attribute in line {
                                edits.extend(show_row(ui, *attribute, true));
                            }
                        });
                    }
                }
            }
        };
        let shown = Stack::new().label(label.clone()).show(ui, |ui, _| {
            if page.is_some() {
                // An app that keeps every Enter in its number fields (`Commits`) keeps that on the page.
                let enter = match Env::of(ui).get::<NumberEnter>() {
                    NumberEnter::DefaultAction => NumberEnter::EndsEdit,
                    apps => apps,
                };
                with_env(
                    ui,
                    |env| {
                        env.values.set(enter);
                        env.values.set(OnPage(true));
                    },
                    &mut body,
                );
            } else {
                body(ui);
            }
        });
        TextStyleOptionsOutput {
            response: shown.output,
            edits,
            host_picked,
            #[cfg(feature = "font-picker")]
            family_picked_by,
            requests,
            closed,
            out_of_range,
            invalid_size,
            invalid_indent,
        }
    }
}

/// A row's side label: its name as text beside the field.
fn text_side(label: &Label) -> SideLabel {
    mark(GlyphLabel::text(label.clone()), None, FieldLayout::Beside)
}

/// The name of the row of `attribute`, which the include check's accessible name carries.
fn attribute_name(attribute: StyleAttribute, words: &TextStyleOptionsWords, cw: &CharacterWords, pw: &ParagraphWords) -> Label {
    match attribute {
        StyleAttribute::Font => cw.family.clone(),
        StyleAttribute::Size => cw.size.clone(),
        StyleAttribute::Leading => cw.leading.clone(),
        StyleAttribute::Tracking => cw.tracking.clone(),
        StyleAttribute::BaselineShift => cw.baseline_shift.clone(),
        StyleAttribute::Color => cw.text_color.clone(),
        StyleAttribute::FauxBold => cw.faux_bold.clone(),
        StyleAttribute::FauxItalic => cw.faux_italic.clone(),
        StyleAttribute::Underline => cw.underline.clone(),
        StyleAttribute::Strikethrough => cw.strikethrough.clone(),
        StyleAttribute::Align => pw.alignment.clone(),
        StyleAttribute::FirstLineIndent => pw.first_line_indent.clone(),
        StyleAttribute::StartIndent => pw.start_indent.clone(),
        StyleAttribute::EndIndent => pw.end_indent.clone(),
        StyleAttribute::SpaceBefore => pw.space_before.clone(),
        StyleAttribute::SpaceAfter => pw.space_after.clone(),
        StyleAttribute::Hyphenate => pw.hyphenate.clone(),
        StyleAttribute::Kerning => cw.kerning.clone(),
        StyleAttribute::Case => words.case.clone(),
        StyleAttribute::Position => words.position.clone(),
        StyleAttribute::UprightRoman => words.upright_roman.clone(),
        StyleAttribute::VerticalScale => cw.vertical_scale.clone(),
        StyleAttribute::HorizontalScale => cw.horizontal_scale.clone(),
        StyleAttribute::Language => cw.language.clone(),
        // The boxes have names of their own and no include check.
        StyleAttribute::OpenType => Label::default(),
    }
}

/// The character values of `values` with only what the style defines: the others are `None`, or off for a switch. The
/// font's style stays as given, since a style can define it without a family.
fn without_unset(values: &StyleOptionValues) -> CharacterValues {
    let mut shown = values.character.clone();
    let unset = |attribute| !values.includes(attribute);
    if unset(StyleAttribute::Font) {
        shown.family = None;
    }
    if unset(StyleAttribute::Size) {
        shown.size = None;
    }
    if unset(StyleAttribute::Leading) {
        shown.leading = None;
    }
    if unset(StyleAttribute::Kerning) {
        shown.kerning = None;
    }
    if unset(StyleAttribute::Tracking) {
        shown.tracking = None;
    }
    if unset(StyleAttribute::BaselineShift) {
        shown.baseline_shift = None;
    }
    if unset(StyleAttribute::Color) {
        shown.color = None;
    }
    if unset(StyleAttribute::Case) {
        shown.caps = None;
    }
    if unset(StyleAttribute::Position) {
        shown.position = None;
    }
    for (attribute, switch) in [
        (StyleAttribute::FauxBold, &mut shown.faux_bold),
        (StyleAttribute::FauxItalic, &mut shown.faux_italic),
        (StyleAttribute::Underline, &mut shown.underline),
        (StyleAttribute::Strikethrough, &mut shown.strikethrough),
        (StyleAttribute::UprightRoman, &mut shown.upright_roman),
    ] {
        if unset(attribute) {
            *switch = Some(false);
        }
    }
    shown
}

/// One row: the include check, named by the `include` template filled with the row's name, then the row's `field`, in
/// `columns`. A row that is not included shows the inherited value and takes no input; its check still does. Without
/// `columns` the row is its field alone, which takes input.
fn include_row(
    ui: &mut Ui,
    words: &TextStyleOptionsWords,
    columns: Option<&'static [ColumnWidth]>,
    attribute: StyleAttribute,
    on: bool,
    mut field: impl FnMut(&mut Ui) -> Vec<EditEvent<StyleOptionsChange>>,
) -> Vec<EditEvent<StyleOptionsChange>> {
    let Some(columns) = columns else { return Stack::new().fill_width().show(ui, |ui, _| field(ui)).inner.unwrap_or_default() };
    let env = Env::of(ui);
    let name = attribute_name(attribute, words, &env.words::<CharacterWords>(), &env.words::<ParagraphWords>());
    let include = Label::from(words.include.fill(&[("attribute", name.as_str())]));
    let mut found = Vec::new();
    Grid::new(columns).fill_width().show(ui, |ui, _| {
        let check = Field::new(include.clone()).side(hidden_side()).show(ui, |ui, _| Checkbox::new(Bind::given(Mixed::Same(on))).show(ui).events);
        found.extend(check.inner.unwrap_or_default().map(move |on| StyleOptionsChange::Include { attribute, on }));
        Stack::new().enabled(on).show(ui, |ui, _| found.extend(field(ui)));
    });
    found
}

/// A single toggle button as a row's field.
fn toggle_field(
    ui: &mut Ui,
    name: &Label,
    icon: &'static str,
    on: Option<bool>,
    change: fn(bool) -> CharacterChange,
) -> Vec<EditEvent<StyleOptionsChange>> {
    character(toggle_row(ui, None, &[Toggle::new(name, icon, on, Box::new(change))]))
}

/// The boxes of [`StyleAttribute::OpenType`], each ticked while its tag is in `on`.
fn opentype_boxes(ui: &mut Ui, words: &TextStyleOptionsWords, cw: &CharacterWords, on: &[&'static str]) -> Vec<EditEvent<StyleOptionsChange>> {
    let columns: [[(&'static str, &Label); 5]; 2] = [
        [
            ("liga", &cw.standard_ligatures),
            ("calt", &cw.contextual_alternates),
            ("dlig", &cw.discretionary_ligatures),
            ("swsh", &cw.swash),
            ("onum", &words.oldstyle),
        ],
        [
            ("salt", &cw.stylistic_alternates),
            ("titl", &cw.titling_alternates),
            ("ornm", &words.ornaments),
            ("ordn", &cw.ordinals),
            ("frac", &cw.fractions),
        ],
    ];
    let mut found = Vec::new();
    Grid::new(&TWO_COLUMNS).fill_width().show(ui, |ui, _| {
        for column in &columns {
            Stack::new().show(ui, |ui, _| {
                for &(tag, name) in column {
                    let out = Checkbox::new(Bind::given(Mixed::Same(on.contains(&tag)))).label(name.clone()).show(ui);
                    found.extend(character(out.events.map(|on| CharacterChange::OpenType { tag, on })));
                }
            });
        }
    });
    found
}

/// The edits of a field without an include check, named `label`: a number is the `change` it makes, after the
/// inclusion of `attribute` while the style does not define it (`on` false); an emptied field leaves `attribute` out of
/// the style.
fn unset_when_emptied(
    events: impl IntoIterator<Item = EditEvent<Option<f64>>>,
    attribute: StyleAttribute,
    on: bool,
    label: &Label,
    change: fn(f32) -> CharacterChange,
) -> Vec<EditEvent<StyleOptionsChange>> {
    including(emptied_unsets(events, attribute, change), attribute, on, label)
}

/// `event` of a blank field as the editor's `change`. Where `unset` says the value before the edit was none, that value
/// is `attribute` not included, so a cancelled or undone edit leaves it out again.
fn restoring_unset<T>(
    event: EditEvent<T>,
    attribute: StyleAttribute,
    unset: impl Fn(&Mixed<T>) -> bool,
    change: impl Fn(T) -> StyleOptionsChange,
) -> EditEvent<StyleOptionsChange> {
    let was_unset = match &event {
        EditEvent::Begin { before, .. } | EditEvent::Commit { before, .. } | EditEvent::Set { before, .. } => unset(before),
        EditEvent::Cancel { before, .. } => before.as_ref().is_some_and(&unset),
        _ => false,
    };
    let mut event = event.map(change);
    if was_unset {
        let left_out = Mixed::Same(StyleOptionsChange::include(attribute, false));
        match &mut event {
            EditEvent::Begin { before, .. } | EditEvent::Commit { before, .. } | EditEvent::Set { before, .. } => *before = left_out,
            EditEvent::Cancel { before, .. } => *before = Some(left_out),
            _ => {}
        }
    }
    event
}

/// The edits of a number field: a number is the `change` it makes, an emptied field leaves `attribute` out of the style.
fn emptied_unsets(
    events: impl IntoIterator<Item = EditEvent<Option<f64>>>,
    attribute: StyleAttribute,
    change: fn(f32) -> CharacterChange,
) -> Vec<EditEvent<StyleOptionsChange>> {
    let change = |value: Option<f64>| match value {
        Some(value) => StyleOptionsChange::Character(change(value as f32)),
        None => StyleOptionsChange::include(attribute, false),
    };
    events.into_iter().map(|event| event.map(change)).collect()
}

/// The `events` of a field without an include check, named `label`. While the style does not define `attribute` (`on`
/// false), each committed character value is preceded by the change that includes it, so a host that keeps the
/// included attributes from the `Include` changes defines it with the value. A running gesture reports no inclusion.
fn including(events: Vec<EditEvent<StyleOptionsChange>>, attribute: StyleAttribute, on: bool, label: &Label) -> Vec<EditEvent<StyleOptionsChange>> {
    if on {
        return events;
    }
    let mut found = Vec::with_capacity(events.len());
    for event in events {
        if let EditEvent::Set { after: StyleOptionsChange::Character(_), .. } | EditEvent::Commit { after: StyleOptionsChange::Character(_), .. } =
            &event
        {
            let off = StyleOptionsChange::include(attribute, false);
            found.push(EditEvent::set(Mixed::Same(off), StyleOptionsChange::include(attribute, true), Arc::from(label.as_str()), None));
        }
        found.push(event);
    }
    found
}

/// A row without an include check, in `columns`. Its field stands where the field of a row with a check does, alone on
/// its line or sharing one: after an empty cell as wide as the check. Without `columns` no row has a check, and the row
/// is its field alone.
fn unchecked_row(
    ui: &mut Ui,
    columns: Option<&'static [ColumnWidth]>,
    mut field: impl FnMut(&mut Ui) -> Vec<EditEvent<StyleOptionsChange>>,
) -> Vec<EditEvent<StyleOptionsChange>> {
    let Some(columns) = columns else { return Stack::new().fill_width().show(ui, |ui, _| field(ui)).inner.unwrap_or_default() };
    let mut found = Vec::new();
    Grid::new(columns).fill_width().show(ui, |ui, _| {
        Stack::new().show(ui, |_, _| {});
        found = field(ui);
    });
    found
}

/// Character edits as the editor's changes.
fn character(events: impl IntoIterator<Item = EditEvent<CharacterChange>>) -> Vec<EditEvent<StyleOptionsChange>> {
    events.into_iter().map(|event| event.map(StyleOptionsChange::Character)).collect()
}

/// Paragraph edits as the editor's changes.
fn paragraph_changes(events: impl IntoIterator<Item = EditEvent<ParagraphChange>>) -> Vec<EditEvent<StyleOptionsChange>> {
    events.into_iter().map(|event| event.map(StyleOptionsChange::Paragraph)).collect()
}
