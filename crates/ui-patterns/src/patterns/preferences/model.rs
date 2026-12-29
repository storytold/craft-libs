//! The row model the host builds each frame, what the host implements, and what the window reports.

use std::ops::RangeInclusive;

use craft_behavior::IconId;
use craft_theme::{Rgba, Srgba};
use egui::{Response, Ui};

use crate::contract::{Entry, NoValue, Outcome};
use crate::runtime::env::{Label, LengthUnits, UnitKind};
use crate::runtime::requests::ColorRequest;

/// A setting's value as it crosses the boundary between the window and the host.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PrefValue {
    /// A check box or switch.
    Bool(bool),
    /// An integer field.
    Int(i64),
    /// A number field.
    Float(f64),
    /// A text field.
    Text(String),
    /// The id of the chosen option.
    Choice(String),
    /// A colour.
    Color(Rgba),
}

/// One page of the page list.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PageSpec<'a> {
    /// Stable id: `"general"`.
    pub id: &'a str,
    /// The translated name in the page list and over the page.
    pub title: &'a str,
    /// The page's groups; one untitled group for a plain page.
    pub groups: Vec<GroupSpec<'a>>,
    /// The settings of a custom page, for the search: the host draws them, each inside [`setting_row`](super::setting_row).
    pub settings: Vec<SettingSpec<'a>>,
    /// A note under the last group.
    pub footnote: Option<&'a str>,
    /// Extra search text of the page, for a custom page whose controls the search can't see.
    pub keywords: &'a str,
    /// The host draws the whole page ([`PreferencesModel::custom_page`]).
    pub custom: bool,
    /// Whether the page offers Reset Section.
    pub resettable: bool,
    /// The icon the page list row draws before the title.
    pub icon: Option<IconId>,
    /// How the page lays out its groups.
    pub arrangement: PageArrangement,
    /// The translated hint the page's tab or list entry shows under the pointer ("Audio settings"); none by default.
    pub hint: Option<&'a str>,
}

/// How a page lays out its groups.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PageArrangement {
    /// One under another, in order.
    #[default]
    Stacked,
    /// In two columns of equal width, the columns' tops level. Groups without a chosen column go to the shorter one
    /// (the first on a tie). Below `size.dialog.columns` the groups stack in order, with groups assigned to the
    /// second column last. Columns wider at their least than the room stand one under the other.
    Two,
}

/// The column a group occupies on a two-column preferences page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GroupColumn {
    /// The first column in reading order.
    First,
    /// The second column, below the first when the page stacks.
    Second,
}

impl<'a> PageSpec<'a> {
    /// Sets the icon the page list row draws before the title.
    #[must_use]
    pub fn icon(mut self, icon: IconId) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Whether the page offers Reset Section (default true).
    #[must_use]
    pub fn resettable(mut self, resettable: bool) -> Self {
        self.resettable = resettable;
        self
    }

    /// Lays the page's groups out as `arrangement` says.
    #[must_use]
    pub fn arrangement(mut self, arrangement: PageArrangement) -> Self {
        self.arrangement = arrangement;
        self
    }

    /// Sets the hint the page's tab or list entry shows under the pointer.
    #[must_use]
    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = Some(hint);
        self
    }

    /// A plain page of one untitled group.
    pub fn new(id: &'a str, title: &'a str, rows: Vec<RowSpec<'a>>) -> Self {
        Self {
            id,
            title,
            groups: vec![GroupSpec::new(None, rows)],
            settings: Vec::new(),
            footnote: None,
            keywords: "",
            custom: false,
            resettable: true,
            icon: None,
            arrangement: PageArrangement::Stacked,
            hint: None,
        }
    }

    /// A page the host draws ([`PreferencesModel::custom_page`]). Its [`group`](PageSpec::group)s follow the host's
    /// part, drawn and searched as a plain page's groups are.
    pub fn custom(id: &'a str, title: &'a str) -> Self {
        Self {
            id,
            title,
            groups: Vec::new(),
            settings: Vec::new(),
            footnote: None,
            keywords: "",
            custom: true,
            resettable: true,
            icon: None,
            arrangement: PageArrangement::Stacked,
            hint: None,
        }
    }

    /// Adds `group` under a custom page's own part, where the search sees its rows.
    #[must_use]
    pub fn group(mut self, group: GroupSpec<'a>) -> Self {
        self.groups.push(group);
        self
    }

    /// Sets the note shown under the last group.
    #[must_use]
    pub fn footnote(mut self, footnote: &'a str) -> Self {
        self.footnote = Some(footnote);
        self
    }

    /// Sets extra search text for the page.
    #[must_use]
    pub fn keywords(mut self, keywords: &'a str) -> Self {
        self.keywords = keywords;
        self
    }

    /// Names the settings a custom page draws, so the search lists each one. The search ignores them on any other page,
    /// which draws only its rows.
    #[must_use]
    pub fn settings(mut self, settings: Vec<SettingSpec<'a>>) -> Self {
        self.settings = settings;
        self
    }

    /// The settings a custom page draws itself; none for another page, which would not draw them.
    pub(super) fn own_settings(&self) -> &[SettingSpec<'a>] {
        if self.custom { &self.settings } else { &[] }
    }

    /// The label of the setting `key`, of a visible row or of a custom page's own.
    pub(super) fn setting_label(&self, key: &str) -> Option<&'a str> {
        let row = self.groups.iter().flat_map(|group| &group.rows).find(|row| row.visible && row.key == key).map(|row| row.label);
        row.or_else(|| self.own_settings().iter().find(|setting| setting.key == key).map(|setting| setting.label))
    }

    /// Whether the page has anything to show: a custom page, or a visible row.
    pub fn has_content(&self) -> bool {
        self.custom || self.groups.iter().any(|g| g.rows.iter().any(|r| r.visible))
    }
}

/// A setting that a custom page draws itself, as the search lists it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SettingSpec<'a> {
    /// The setting's key: `"cursors.painting"`.
    pub key: &'a str,
    /// The translated label the page draws.
    pub label: &'a str,
    /// What the setting does, translated.
    pub description: Option<&'a str>,
}

impl<'a> SettingSpec<'a> {
    /// The setting `key` with its label and, where it has one, its description.
    pub fn new(key: &'a str, label: &'a str, description: Option<&'a str>) -> Self {
        Self { key, label, description }
    }
}

/// A group of rows: a titled box, or the page itself when untitled. Its rows share one label column; a check box row
/// starts in the control column when the group has rows labelled beside their controls, else at the row's start.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct GroupSpec<'a> {
    /// A fixed column on a two-column page. By default the group goes to the shorter column.
    pub column: Option<GroupColumn>,
    /// The translated title of the box; `None` for the page's untitled group.
    pub title: Option<&'a str>,
    /// The group's rows, in order.
    pub rows: Vec<RowSpec<'a>>,
}

impl<'a> GroupSpec<'a> {
    /// A group titled `title` holding `rows`.
    pub fn new(title: Option<&'a str>, rows: Vec<RowSpec<'a>>) -> Self {
        Self { title, rows, column: None }
    }
}

/// One setting.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct RowSpec<'a> {
    /// The host's path, unique: `"general.language"`.
    pub key: &'a str,
    /// Translated; also the row's accessible name.
    pub label: &'a str,
    /// Extra search text: the key, the English label, synonyms. A [`RowKind::Custom`] or [`RowKind::CustomRows`] row,
    /// which the search can't look into, lists the terms of what the host draws here.
    pub keywords: &'a str,
    /// Help under the control: "Applies at next launch." A line break starts a new paragraph. The search matches it.
    pub help: Option<&'a str>,
    /// What the setting does, in a sentence or two. A window with [`descriptions`](super::PreferencesWindow::descriptions)
    /// shows the description of the row with a visible focus ring or the row under the pointer, in that order.
    /// When the pointer leaves the rows, the window keeps showing that description while the row is still on the page
    /// and no other row has a visible focus ring. The description wraps and scrolls beyond three caption lines or
    /// one third of the page's available height, whichever is less. The live region announces
    /// the description when focus enters the row. By default, the description shows under the control after the help.
    /// The search matches it.
    pub description: Option<&'a str>,
    /// Hover text for the row's control, shown after the host's tooltip delay, while the row is greyed too, and not at
    /// all while the host has tooltips off: a note the row shows only on demand, where `help` stays under the control.
    /// It paints no line under a row the window draws; the control's accessible description carries it. A row the host
    /// draws ([`RowKind::Custom`], [`RowKind::CustomRows`]) writes it as its line. The search matches it.
    pub tooltip: Option<&'a str>,
    /// False for hidden rows and rows hidden by another value.
    pub visible: bool,
    /// False: the control is drawn disabled.
    pub enabled: bool,
    /// The step of a [`RowKind::Float`] row (arrow keys, wheel, drag); without one the step comes from the range and
    /// decimals. Ignored by other kinds.
    pub step: Option<f64>,
    /// A choice row: `Some(true)` draws its options as a segmented (pill) control, `Some(false)` as a drop-down; by
    /// default a drop-down, and on a card ([`PreferencesLayout::Cards`](super::PreferencesLayout::Cards)) a short
    /// choice of up to five options is segmented. Ignored by other kinds.
    pub pills: Option<bool>,
    /// A [`RowKind::Text`] row: the translated text shown while the field is empty. Ignored by other kinds.
    pub placeholder: Option<&'a str>,
    /// The row stands in its group's second column: a group with such rows shows two columns of equal width side by side
    /// (one under the other where the room is too narrow), its other rows in order down the first, these down the second.
    pub second_column: bool,
    /// A [`RowKind::Choice`] row drawn as a drop-down: the width of its box, whatever its options ask; without one the
    /// box is as wide as its widest option asks. Ignored by other kinds and by a segmented choice.
    pub choice_width: Option<crate::contract::LeastWidth>,
    /// The control and the value it shows.
    pub kind: RowKind<'a>,
}

impl<'a> RowSpec<'a> {
    /// A visible, enabled row with no keywords, help or tooltip.
    pub fn new(key: &'a str, label: &'a str, kind: RowKind<'a>) -> Self {
        Self {
            key,
            label,
            keywords: "",
            help: None,
            description: None,
            tooltip: None,
            visible: true,
            enabled: true,
            step: None,
            pills: None,
            placeholder: None,
            second_column: false,
            choice_width: None,
            kind,
        }
    }

    /// Sets extra search text for the row.
    #[must_use]
    pub fn keywords(mut self, keywords: &'a str) -> Self {
        self.keywords = keywords;
        self
    }

    /// Sets the help text under the control.
    #[must_use]
    pub fn help(mut self, help: &'a str) -> Self {
        self.help = Some(help);
        self
    }

    /// Sets what the setting does: the line under the page of a window with
    /// [`descriptions`](super::PreferencesWindow::descriptions), else a line under the control.
    #[must_use]
    pub fn description(mut self, description: &'a str) -> Self {
        self.description = Some(description);
        self
    }

    /// Sets the hover text of the row's control; it shows after the host's tooltip delay, while the row is greyed too,
    /// and not while the host has tooltips off.
    #[must_use]
    pub fn tooltip(mut self, tooltip: &'a str) -> Self {
        self.tooltip = Some(tooltip);
        self
    }

    /// Shows or hides the row.
    #[must_use]
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    /// Enables or disables the control.
    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Chooses how a [`RowKind::Choice`] row draws its options: `true` as segments, `false` as a drop-down.
    #[must_use]
    pub fn pills(mut self, pills: bool) -> Self {
        self.pills = Some(pills);
        self
    }

    /// Sets the text a [`RowKind::Text`] row shows while empty.
    #[must_use]
    pub fn placeholder(mut self, placeholder: &'a str) -> Self {
        self.placeholder = Some(placeholder);
        self
    }

    /// Sets the step of a [`RowKind::Float`] row.
    #[must_use]
    pub fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }

    /// Puts the row in its group's second column, or back in the first.
    #[must_use]
    pub fn second_column(mut self, second: bool) -> Self {
        self.second_column = second;
        self
    }

    /// Sets the width of a [`RowKind::Choice`] row's drop-down.
    #[must_use]
    pub fn choice_width(mut self, width: crate::contract::LeastWidth) -> Self {
        self.choice_width = Some(width);
        self
    }
}

/// The units a number row's value is in, chosen from a drop-down after its field ([`RowKind::unit_choice`]): a
/// setting of its own, edited under `key` as a [`PrefValue::Choice`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct UnitChoice<'a> {
    /// The setting's key.
    pub key: &'a str,
    /// The id of the chosen unit.
    pub value: &'a str,
    /// The units, labelled in the host's language; each entry's value is the unit's id.
    pub options: Vec<Entry<&'a str>>,
}

impl<'a> UnitChoice<'a> {
    /// The units `options` of the setting `key`, with `value` chosen.
    pub fn new(key: &'a str, value: &'a str, options: Vec<Entry<&'a str>>) -> Self {
        UnitChoice { key, value, options }
    }
}

/// What a row edits, with its value.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum RowKind<'a> {
    /// A check box.
    Bool(bool),
    /// One of `options`; each entry's value is the option's id.
    #[non_exhaustive]
    Choice {
        /// The id of the chosen option.
        value: &'a str,
        /// The options, labelled in the host's language.
        options: Vec<Entry<&'a str>>,
        /// What each option's id counts. The row then labels the options itself, spelling each id as a number of
        /// this unit in the user's language.
        unit: Option<UnitKind>,
        /// The colour of each option, by id, for a choice among colours ([`RowKind::colors`]); empty for a plain
        /// choice.
        colors: Vec<(&'a str, Rgba)>,
    },
    /// A swatch and a hex field. A press on the swatch reports [`PreferencesOutput::pick_color`]; the host opens its
    /// colour picker.
    Color(Rgba),
    /// An integer field.
    #[non_exhaustive]
    Int {
        /// The current value.
        value: i64,
        /// The values the field accepts.
        range: RangeInclusive<i64>,
        /// What the number counts, shown after the field in the user's language.
        unit: Option<UnitKind>,
        /// A translated unit after the number, for quantities with no `UnitKind`; `counting` wins when both are set.
        unit_text: Option<&'a str>,
    },
    /// A number field.
    #[non_exhaustive]
    Float {
        /// The current value.
        value: f64,
        /// The values the field accepts.
        range: RangeInclusive<f64>,
        /// How many decimal places the field shows.
        decimals: u8,
        /// What the number counts, shown after the field in the user's language.
        unit: Option<UnitKind>,
        /// A translated unit after the number, for quantities with no `UnitKind`; `counting` wins when both are set.
        unit_text: Option<&'a str>,
        /// A drop-down of the units the number is in, after the field on its line; it wins over `unit` and
        /// `unit_text`.
        unit_choice: Option<UnitChoice<'a>>,
    },
    /// A length: stored in `lengths.stored` and shown in `lengths.shown`; typed text accepts any length spelling.
    #[non_exhaustive]
    Length {
        /// The current value in the stored unit.
        value: f64,
        /// The values the field accepts, in the stored unit.
        range: RangeInclusive<f64>,
        /// The stored and the shown unit.
        lengths: LengthUnits,
    },
    /// A text field.
    Text(&'a str),
    /// The host draws the control ([`PreferencesModel::custom_row`]); the window labels it beside the control.
    Custom,
    /// The host draws whole rows, labels included ([`PreferencesModel::custom_row`]): the window adds no label, and
    /// shows the row's help under them and its enabled state on them. The row's label stays its search text and its
    /// group's name.
    CustomRows,
}

impl<'a> RowKind<'a> {
    /// A choice of `options`, with `value` chosen.
    pub fn choice(value: &'a str, options: Vec<Entry<&'a str>>) -> Self {
        RowKind::Choice { value, options, unit: None, colors: Vec::new() }
    }

    /// Makes a choice a choice among colours (a label colour): `colors` gives each option's colour by its id. The
    /// drop-down shows the option's colour as a swatch before its name, on the closed box and in each row of the list,
    /// and is as wide as its widest option, not the field length, so the colour and the name read as one pair. An
    /// option with no colour shows no swatch. Other kinds ignore it.
    #[must_use]
    pub fn colors(mut self, list: Vec<(&'a str, Rgba)>) -> Self {
        if let RowKind::Choice { colors, .. } = &mut self {
            *colors = list;
        }
        self
    }

    /// An integer field limited to `range`.
    pub fn int(value: i64, range: RangeInclusive<i64>) -> Self {
        RowKind::Int { value, range, unit: None, unit_text: None }
    }

    /// A number field limited to `range`, showing `decimals` decimal places.
    pub fn float(value: f64, range: RangeInclusive<f64>, decimals: u8) -> Self {
        RowKind::Float { value, range, decimals, unit: None, unit_text: None, unit_choice: None }
    }

    /// A length field limited to `range` in the stored unit, shown in the shown unit of `lengths`.
    pub fn length(value: f64, range: RangeInclusive<f64>, lengths: LengthUnits) -> Self {
        RowKind::Length { value, range, lengths }
    }

    /// A translated unit shown after an integer or number field, for quantities with no `UnitKind`; other kinds
    /// ignore it.
    #[must_use]
    pub fn unit_text(mut self, text: &'a str) -> Self {
        if let RowKind::Int { unit_text, .. } | RowKind::Float { unit_text, .. } = &mut self {
            *unit_text = Some(text);
        }
        self
    }

    /// A drop-down of units after a number field, on the field's line: the unit the number is in, kept as a setting of
    /// its own; other kinds ignore it.
    #[must_use]
    pub fn unit_choice(mut self, choice: UnitChoice<'a>) -> Self {
        if let RowKind::Float { unit_choice, .. } = &mut self {
            *unit_choice = Some(choice);
        }
        self
    }

    /// What an integer or number field counts, shown after it, or what the ids of a choice count (the choice labels its
    /// options with them); other kinds ignore it.
    #[must_use]
    pub fn counting(mut self, kind: UnitKind) -> Self {
        if let RowKind::Int { unit, .. } | RowKind::Float { unit, .. } | RowKind::Choice { unit, .. } = &mut self {
            *unit = Some(kind);
        }
        self
    }
}

/// How the window was answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Closed {
    /// OK: the host applied the draft.
    Ok,
    /// Cancel, Esc or the window's close: the host dropped the draft.
    Cancel,
}

/// What the window reports for one pass.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host closes the window when it is answered"]
pub struct PreferencesOutput {
    /// The window's response.
    pub response: Response,
    /// Set on the pass the window is answered; the host closes it.
    pub closed: Option<Closed>,
    /// The colour row whose swatch was pressed, for this pass only: the host opens its colour dialog and answers with
    /// [`PreferencesModel::set_color`] on the request's key.
    pub pick_color: Option<ColorRequest>,
    /// Apply ran this pass and succeeded (OK also applies, and closes).
    pub applied: bool,
    /// The id of the page shown, `None` when the search lists no page.
    pub page: Option<String>,
}

impl PreferencesOutput {
    /// The output of a pass in which nothing was answered, picked or applied.
    pub fn new(response: Response) -> Self {
        Self { response, closed: None, pick_color: None, applied: false, page: None }
    }
}

impl Outcome for PreferencesOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The app's side of a preferences page. The page shows the pages [`pages`](PreferencesModel::pages) returns, filters
/// them and reports each edit through [`set`](PreferencesModel::set) in the pass it lands in.
///
/// A [`PreferencesPage`](super::PreferencesPage) needs only this trait: its edits apply at once. A
/// [`PreferencesWindow`](super::PreferencesWindow) also needs [`PreferencesDraft`]: there `set` edits a draft that OK
/// or Apply commits and Cancel drops.
///
/// The page reads its words and numbers from the scope's language. To preview a language while the window is open,
/// install the host with the draft's language; the page follows on the next pass. [`PreferencesDraft::cancel`]
/// installs the saved language again.
pub trait PreferencesModel {
    /// The pages, built from the draft.
    fn pages(&self) -> Vec<PageSpec<'_>>;
    /// A row changed in the draft. A cancelled gesture reports the value from before it.
    fn set(&mut self, key: &str, value: PrefValue);
    /// The colour picker's answer to a [`PreferencesOutput::pick_color`] request: the colour row `key` changes in the
    /// draft.
    fn set_color(&mut self, key: &str, color: Srgba) {
        self.set(key, PrefValue::Color(color.into()));
    }
    /// Draws a [`RowKind::Custom`] row's control, which the window labels from the row's label (an empty label shows
    /// an empty one), or a [`RowKind::CustomRows`] row's whole rows, labels included. Returns whether the row changed
    /// the draft this pass, so an edit made there clears a failed apply's message as any row's edit does.
    fn custom_row(&mut self, ui: &mut Ui, key: &str) -> bool;
    /// Draws a [`PageSpec::custom`] page, returning whether it changed the draft this pass.
    fn custom_page(&mut self, ui: &mut Ui, page: &str) -> bool;
    /// Resets the page's rows in the draft to their defaults.
    fn reset_page(&mut self, page: &str);
    /// Draws the dialogs the host opened from this window (a colour picker) with the body's `Ui`, in the window's own
    /// viewport. Called last in every pass.
    fn nested(&mut self, _ui: &mut Ui) {}
    /// Whether a nested dialog is open: the window takes no keys then, and refuses OK.
    fn nested_open(&self) -> bool {
        false
    }
}

/// The draft side of a [`PreferencesModel`]: what a [`PreferencesWindow`](super::PreferencesWindow) with OK, Cancel and
/// Apply needs beyond the rows. A [`PreferencesPage`](super::PreferencesPage) never calls it.
pub trait PreferencesDraft: PreferencesModel {
    /// Whether the draft differs from the saved settings: enables Apply.
    fn differs(&self) -> bool;
    /// `Some(reason)` disables OK (and Enter) and Apply, and shows `reason` as OK's disabled reason and as an inline
    /// notice in the footer while no failed Apply's message shows there. The live modes
    /// ([`PreferencesMode`](super::PreferencesMode)) do not apply a blocked draft either; they apply it once nothing
    /// blocks it.
    fn ok_blocked(&self) -> Option<Label> {
        None
    }
    /// Commits the draft. `Err` keeps it and the window open and shows the message.
    fn apply(&mut self) -> Result<(), String>;
    /// Drops the draft and undoes previews (the language).
    fn cancel(&mut self);
}
