//! Selective Color: its value and editor.

use craft_theme::Srgba;
use craft_ui::choice::{Radio, RadioGroup, Swatch, SwatchShape};
use craft_ui::contract::{Bind, EditResponse, Outcome, Pattern, Props as _, Remember as _, Show as _, ShowContainer as _};
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::{Label, UnitKind};
use egui::Ui;

use crate::ui::adjust::sliders::{Run, editor_group, lifted, read, words};
use crate::ui::adjust::{AdjustContext, AdjustField};

/// Selective Color's method.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum SelectiveMethod {
    /// Adjusts by a share of the colour already there; the default.
    #[default]
    Relative,
    /// Adjusts by the amount given.
    Absolute,
}

/// A Selective Color value: per range (Reds, Yellows, Greens, Cyans, Blues, Magentas, Whites, Neutrals, Blacks) the
/// Cyan, Magenta, Yellow and Black shifts, −100..=100 %, whole numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SelectiveColor {
    /// The nine ranges.
    pub ranges: [[f64; 4]; 9],
    /// Relative or Absolute.
    pub method: SelectiveMethod,
}

impl SelectiveColor {
    /// A value of the nine ranges and the method.
    pub fn new(ranges: [[f64; 4]; 9], method: SelectiveMethod) -> Self {
        Self { ranges, method }
    }
}

/// What a Selective Color editor keeps between passes: the range shown and the value its running gesture began with.
#[derive(Clone, Default)]
struct SelectiveMemory {
    range: usize,
    began: Option<SelectiveColor>,
}

/// The number of ranges.
const RANGES: usize = 9;

/// The fill of each range's swatch, Reds … Blacks: the range's own colour, data and not a theme token. Neutrals is a
/// mid grey.
const RANGE_COLORS: [Srgba; RANGES] = [
    Srgba::rgb(1.0, 0.0, 0.0),
    Srgba::rgb(1.0, 1.0, 0.0),
    Srgba::rgb(0.0, 1.0, 0.0),
    Srgba::rgb(0.0, 1.0, 1.0),
    Srgba::rgb(0.0, 0.0, 1.0),
    Srgba::rgb(1.0, 0.0, 1.0),
    Srgba::rgb(1.0, 1.0, 1.0),
    Srgba::rgb(0.5, 0.5, 0.5),
    Srgba::rgb(0.0, 0.0, 0.0),
];

/// What a [`SelectiveColorEditor`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct SelectiveColorOutput {
    /// The edit of the value.
    pub edit: EditResponse<SelectiveColor>,
    /// The range shown after the pass, 0 Reds … 8 Blacks.
    pub shown_range: usize,
}

impl Outcome for SelectiveColorOutput {
    type Value = SelectiveColor;

    fn response(&self) -> &egui::Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

impl std::ops::Deref for SelectiveColorOutput {
    type Target = EditResponse<SelectiveColor>;

    fn deref(&self) -> &Self::Target {
        &self.edit
    }
}

/// Selective Color: one row of nine round swatches that picks the range (a radio group named Colors, each swatch filled
/// with its range's colour and named after it), the Cyan, Magenta, Yellow and Black rows of that range, and the
/// Relative or Absolute method.
///
/// The range shown is view state of the editor, Reds at first; a row edits the range shown only, and every range keeps
/// its own values.
#[must_use = "show the editor with `show`"]
#[derive(Pattern)]
pub struct SelectiveColorEditor<'a> {
    label: Label,
    value: Bind<'a, SelectiveColor>,
    context: AdjustContext,
}

impl<'a> SelectiveColorEditor<'a> {
    /// The editor named `label` of `value`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, SelectiveColor>) -> Self {
        Self { label: label.into(), value, context: AdjustContext::dialog(true) }
    }

    /// Dialog or Properties panel; a dialog by default.
    pub fn context(mut self, context: AdjustContext) -> Self {
        self.context = context;
        self
    }

    /// Shows the editor and returns this pass's edit of the `SelectiveColor` and the range shown.
    pub fn show(self, ui: &mut Ui) -> SelectiveColorOutput {
        let SelectiveColorEditor { label, mut value, context } = self;
        let words = words(ui);
        let mut out = None;
        let shown = editor_group(ui, label, context, |ui, cx| {
            let now = read(&mut value, cx).unwrap_or_default();
            let memory = cx.memory::<SelectiveMemory>().clone();
            let range = memory.range.min(RANGES - 1);
            let names = [
                &words.reds,
                &words.yellows,
                &words.greens,
                &words.cyans,
                &words.blues,
                &words.magentas,
                &words.whites,
                &words.neutrals,
                &words.blacks,
            ];
            let fields: Vec<AdjustField> = [("cyan", &words.cyan), ("magenta", &words.magenta), ("yellow", &words.yellow), ("black", &words.black)]
                .into_iter()
                // Signed, as the reference application shows a shift: "+24%", "-53%", "0%" (storytold/photocraft#26553).
                .map(|(key, name)| AdjustField::new(key, name.clone(), -100.0..=100.0, 0.0).unit_kind(UnitKind::Percent).signed())
                .collect();
            let mut run = Run::start(&mut value, context, now, memory.began);
            let picked = RadioGroup::new(words.colors.clone(), Bind::given(range))
                .show(ui, |ui, _| {
                    Row::new().show(ui, |ui, _| {
                        for (i, name) in names.iter().enumerate() {
                            Swatch::new((*name).clone(), RANGE_COLORS[i]).shape(SwatchShape::Round).member(i).show(ui);
                        }
                    });
                })
                .value()
                .copied();
            for (i, field) in fields.iter().enumerate() {
                run.slider_row(ui, cx, field, now.ranges[range][i], move |now: &SelectiveColor, x| {
                    let mut next = *now;
                    next.ranges[range][i] = x;
                    next
                });
            }
            let mut method = None;
            Field::new(words.relative_absolute.clone()).id_salt("method").show(ui, |ui, _| {
                let group = RadioGroup::new(words.relative_absolute.clone(), Bind::given(now.method)).show(ui, |ui, _| {
                    Row::new().wrap(true).show(ui, |ui, _| {
                        Radio::new(SelectiveMethod::Relative).label(words.relative.clone()).show(ui);
                        Radio::new(SelectiveMethod::Absolute).label(words.absolute.clone()).show(ui);
                    });
                });
                method = Some(group.output);
            });
            if let Some(method) = method {
                run.push(cx, method, |now, method| SelectiveColor { method: *method, ..*now });
            }
            let memory = cx.memory::<SelectiveMemory>();
            memory.began = run.began();
            memory.range = picked.unwrap_or(range);
            out = Some((run.finish(), picked.unwrap_or(range)));
        });
        let (edit, shown_range) = out.map_or((None, 0), |(edit, range)| (Some(edit), range));
        SelectiveColorOutput { edit: lifted(edit, shown.output), shown_range }
    }
}
