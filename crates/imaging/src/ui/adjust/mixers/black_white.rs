//! Black & White: its value, its presets and its editor.

use craft_theme::Srgba;
use craft_ui::buttons::Button;
use craft_ui::choice::{Checkbox, Swatch};
use craft_ui::contract::{Bind, EditResponse, Entry, Outcome, Pattern, Props as _, Remember as _, Show as _, ShowContainer as _, clicked};
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Label, UnitKind};
use craft_ui::runtime::requests::ColorRequest;
use egui::Ui;

use crate::ui::adjust::sliders::{Run, editor_group, lifted, read, words};
use crate::ui::adjust::style::{mix, tones};
use crate::ui::adjust::{AdjustContext, AdjustField, AdjustTrack, AdjustWords};

/// The key of the tint colour request.
const TINT_KEY: &str = "blackWhite.tint";

/// A Black & White value.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BlackWhite {
    /// Reds, Yellows, Greens, Cyans, Blues, Magentas, −200..=300 %.
    pub weights: [f64; 6],
    /// Tint is on.
    pub tint: bool,
    /// The tint colour.
    pub tint_color: Srgba,
}

impl BlackWhite {
    /// A value of the six `weights`, Tint and its colour.
    pub fn new(weights: [f64; 6], tint: bool, tint_color: Srgba) -> Self {
        Self { weights, tint, tint_color }
    }

    /// Photoshop's default weights: Reds 40, Yellows 60, Greens 40, Cyans 60, Blues 20, Magentas 80.
    pub const DEFAULT_WEIGHTS: [f64; 6] = [40.0, 60.0, 40.0, 60.0, 20.0, 80.0];
}

impl Default for BlackWhite {
    fn default() -> Self {
        Self { weights: Self::DEFAULT_WEIGHTS, tint: false, tint_color: Srgba::rgb(0.882, 0.827, 0.702) }
    }
}

/// Black & White's built-in mixes: original weights for tonal shifts and the effect of colour filters. A preset sets
/// the six weights and keeps the value's Tint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum BlackWhitePreset {
    /// [`BlackWhite::DEFAULT_WEIGHTS`].
    Default,
    /// 22, 38, 25, 36, 10, 50.
    Darker,
    /// 60, 77, 64, 78, 47, 92.
    Lighter,
    /// 8 in every row.
    DeepShadows,
    /// 92 in every row.
    BrightHighlights,
    /// 48 in every row.
    EvenColorWeights,
    /// 86, 65, 33, 23, 15, 72.
    RedFilter,
    /// 64, 91, 64, 41, 13, 53.
    YellowFilter,
    /// 28, 67, 91, 74, 17, 45.
    GreenFilter,
    /// 24, 35, 45, 77, 92, 53.
    BlueFilter,
    /// 100, 73, 24, 7, 5, 64.
    StrongRedFilter,
    /// 4, 12, 27, 71, 100, 44.
    StrongBlueFilter,
    /// 58, 89, 97, 38, 8, 33.
    InfraredFoliage,
}

impl BlackWhitePreset {
    /// Every preset, in menu order.
    pub const ALL: [BlackWhitePreset; 13] = [
        BlackWhitePreset::Default,
        BlackWhitePreset::Darker,
        BlackWhitePreset::Lighter,
        BlackWhitePreset::DeepShadows,
        BlackWhitePreset::BrightHighlights,
        BlackWhitePreset::EvenColorWeights,
        BlackWhitePreset::RedFilter,
        BlackWhitePreset::YellowFilter,
        BlackWhitePreset::GreenFilter,
        BlackWhitePreset::BlueFilter,
        BlackWhitePreset::StrongRedFilter,
        BlackWhitePreset::StrongBlueFilter,
        BlackWhitePreset::InfraredFoliage,
    ];

    /// The preset's weights, Reds to Magentas, as in each variant's doc.
    pub fn weights(self) -> [f64; 6] {
        match self {
            BlackWhitePreset::Default => BlackWhite::DEFAULT_WEIGHTS,
            BlackWhitePreset::Darker => [22.0, 38.0, 25.0, 36.0, 10.0, 50.0],
            BlackWhitePreset::Lighter => [60.0, 77.0, 64.0, 78.0, 47.0, 92.0],
            BlackWhitePreset::DeepShadows => [8.0; 6],
            BlackWhitePreset::BrightHighlights => [92.0; 6],
            BlackWhitePreset::EvenColorWeights => [48.0; 6],
            BlackWhitePreset::RedFilter => [86.0, 65.0, 33.0, 23.0, 15.0, 72.0],
            BlackWhitePreset::YellowFilter => [64.0, 91.0, 64.0, 41.0, 13.0, 53.0],
            BlackWhitePreset::GreenFilter => [28.0, 67.0, 91.0, 74.0, 17.0, 45.0],
            BlackWhitePreset::BlueFilter => [24.0, 35.0, 45.0, 77.0, 92.0, 53.0],
            BlackWhitePreset::StrongRedFilter => [100.0, 73.0, 24.0, 7.0, 5.0, 64.0],
            BlackWhitePreset::StrongBlueFilter => [4.0, 12.0, 27.0, 71.0, 100.0, 44.0],
            BlackWhitePreset::InfraredFoliage => [58.0, 89.0, 97.0, 38.0, 8.0, 33.0],
        }
    }

    /// The preset's menu name from `words` (Default is the Default button's word).
    pub fn label(self, words: &AdjustWords) -> Label {
        match self {
            BlackWhitePreset::Default => &words.default_button,
            BlackWhitePreset::Darker => &words.darker,
            BlackWhitePreset::Lighter => &words.lighter,
            BlackWhitePreset::DeepShadows => &words.deep_shadows,
            BlackWhitePreset::BrightHighlights => &words.bright_highlights,
            BlackWhitePreset::EvenColorWeights => &words.even_color_weights,
            BlackWhitePreset::RedFilter => &words.red_filter,
            BlackWhitePreset::YellowFilter => &words.yellow_filter,
            BlackWhitePreset::GreenFilter => &words.green_filter,
            BlackWhitePreset::BlueFilter => &words.blue_filter,
            BlackWhitePreset::StrongRedFilter => &words.strong_red_filter,
            BlackWhitePreset::StrongBlueFilter => &words.strong_blue_filter,
            BlackWhitePreset::InfraredFoliage => &words.infrared_foliage,
        }
        .clone()
    }

    /// The preset whose weights are exactly `weights`, if any.
    pub fn of(weights: [f64; 6]) -> Option<BlackWhitePreset> {
        BlackWhitePreset::ALL.into_iter().find(|preset| preset.weights() == weights)
    }
}

/// The Preset menu: Default, the other presets, and Custom, with separators between the groups.
fn preset_entries(words: &AdjustWords) -> Vec<Entry<Option<BlackWhitePreset>>> {
    let (default, named) = BlackWhitePreset::ALL.split_at(1);
    let mut entries: Vec<_> = default.iter().map(|&each| Entry::new(Some(each), each.label(words))).collect();
    entries.push(Entry::separator());
    entries.extend(named.iter().map(|&each| Entry::new(Some(each), each.label(words))));
    entries.push(Entry::separator());
    entries.push(Entry::new(None, words.custom.clone()));
    entries
}

/// A manual edit can land on exactly the weights of a preset. The editor remembers that edit so its value still shows
/// as Custom. The memory is keyed by the `Ui` the editor is shown in, so a host that shows one editor per target
/// (each with its own `Ui` id) keeps one memory per target.
#[derive(Clone, Copy, PartialEq)]
struct ManualValue {
    weights: [f64; 6],
    tint: Option<[u8; 3]>,
}

impl From<BlackWhite> for ManualValue {
    fn from(value: BlackWhite) -> Self {
        let [r, g, b, _] = value.tint_color.to_rgba().0;
        Self { weights: value.weights, tint: value.tint.then_some([r, g, b]) }
    }
}

fn manual_id(ui: &Ui) -> egui::Id {
    ui.make_persistent_id("black-white-manual-value")
}

/// What a Black & White editor keeps between passes: the value its running gesture began with.
#[derive(Clone, Default)]
struct BlackWhiteMemory {
    began: Option<BlackWhite>,
}

/// What [`BlackWhiteEditor::show`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct BlackWhiteOutput {
    /// The edit of the value.
    pub edit: EditResponse<BlackWhite>,
    /// The user clicked the Tint well: open the colour picker with this request (key `"blackWhite.tint"`) and write
    /// the answer into the value's `tint_color`.
    pub pick_color: Option<ColorRequest>,
    /// The user pressed Auto: the host computes the weights from the image and sets them.
    pub auto: bool,
}

impl Outcome for BlackWhiteOutput {
    type Value = BlackWhite;

    fn response(&self) -> &egui::Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

impl std::ops::Deref for BlackWhiteOutput {
    type Target = EditResponse<BlackWhite>;

    fn deref(&self) -> &Self::Target {
        &self.edit
    }
}

/// Black & White: the Preset menu, six colour rows, Tint with a colour well, and the Auto and Default buttons.
///
/// - The Preset menu lists [`BlackWhitePreset::ALL`] and Custom. It shows the preset whose weights the value has, or
///   Custom when none has them or the value came from a manual edit (an edit in the editor other than Default, or one
///   the host marks with [`BlackWhiteEditor::mark_custom`]). Picking a preset is one `Set` of its weights named
///   "Preset" that keeps Tint; picking Custom changes nothing and keeps the menu on Custom.
/// - Rows Reds … Magentas, −200..300 %, each over a track from black to its colour while dynamic tracks are on; a
///   reset restores that row's default.
/// - Tint is a check box with a well that asks for a colour through [`BlackWhiteOutput::pick_color`]; the well is
///   off while Tint is.
/// - Auto reports `auto`; Default sets the six default weights as one `Set`.
#[must_use = "show the editor with `show`"]
#[derive(Pattern)]
pub struct BlackWhiteEditor<'a> {
    label: Label,
    value: Bind<'a, BlackWhite>,
    context: AdjustContext,
}

impl<'a> BlackWhiteEditor<'a> {
    /// The editor named `label` of `value`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, BlackWhite>) -> Self {
        Self { label: label.into(), value, context: AdjustContext::dialog(true) }
    }

    /// Dialog or Properties panel; a dialog by default.
    pub fn context(mut self, context: AdjustContext) -> Self {
        self.context = context;
        self
    }

    /// Marks `value` as a manual edit for the editor shown in `ui`, so the Preset menu shows Custom for it. For changes
    /// the host applies outside the editor's pass, such as an Auto result or a picked tint colour.
    pub fn mark_custom(ui: &Ui, value: &BlackWhite) {
        ui.data_mut(|d| d.insert_temp(manual_id(ui), ManualValue::from(*value)));
    }

    /// Forgets the manual edit of the editor shown in `ui`, so the Preset menu names a matching preset again; for a
    /// host's own reset of the value.
    pub fn clear_custom(ui: &Ui) {
        ui.data_mut(|d| d.remove::<ManualValue>(manual_id(ui)));
        ui.ctx().request_repaint();
    }

    /// Shows the editor and returns this pass's edit and requests.
    pub fn show(self, ui: &mut Ui) -> BlackWhiteOutput {
        let BlackWhiteEditor { label, mut value, context } = self;
        let words = words(ui);
        let id = manual_id(ui);
        let mut manual = ui.data(|d| d.get_temp::<ManualValue>(id));
        let mut out = None;
        let shown = editor_group(ui, label, context, |ui, cx| {
            let now = read(&mut value, cx).unwrap_or_default();
            let preset = BlackWhitePreset::of(now.weights).filter(|_| manual != Some(now.into()));
            let entries = preset_entries(&words);
            let picked = Field::new(words.preset.clone())
                .id_salt("preset")
                .show(ui, |ui, _| {
                    Select::new(words.preset.clone(), Bind::given(preset), &entries).id_salt("preset").show(ui).events.committed().copied()
                })
                .inner
                .flatten();
            let names = [&words.reds, &words.yellows, &words.greens, &words.cyans, &words.blues, &words.magentas];
            let keys = ["reds", "yellows", "greens", "cyans", "blues", "magentas"];
            let mut run = Run::start(&mut value, context, now, cx.memory::<BlackWhiteMemory>().began);
            if let Some(picked) = picked {
                manual = picked.is_none().then(|| now.into());
                if let Some(preset) = picked {
                    run.set(cx, &words.preset, BlackWhite { weights: preset.weights(), ..now });
                }
            }
            for (i, (name, key)) in names.into_iter().zip(keys).enumerate() {
                let field = AdjustField::new(key, name.clone(), -200.0..=300.0, BlackWhite::DEFAULT_WEIGHTS[i])
                    .unit_kind(UnitKind::Percent)
                    .track(AdjustTrack::Colors(vec![tones::BLACK, mix::RANGES[i]]));
                run.slider_row(ui, cx, &field, now.weights[i], move |now: &BlackWhite, x| {
                    let mut next = *now;
                    next.weights[i] = x;
                    next
                });
            }
            let (mut tint, mut pick_color, mut auto, mut reset) = (None, None, false, false);
            Row::new().show(ui, |ui, _| {
                tint = Some(Checkbox::new(Bind::given(now.tint)).label(words.tint.clone()).show(ui));
                pick_color = Swatch::new(words.tint_color.clone(), now.tint_color).picker(TINT_KEY).enabled(now.tint).show(ui).pick_color;
                auto = clicked(&Button::new(words.auto.clone()).id_salt("auto").show(ui));
                reset = clicked(&Button::new(words.default_button.clone()).id_salt("default").show(ui));
            });
            if let Some(tint) = tint {
                run.push(cx, tint, |now, on| BlackWhite { tint: *on, ..*now });
            }
            if reset {
                run.set(cx, &words.default_button, BlackWhite { weights: BlackWhite::DEFAULT_WEIGHTS, ..now });
            }
            cx.memory::<BlackWhiteMemory>().began = run.began();
            let edit = run.finish();
            // The Default button forgets a manual edit even when the value already has the default mix and so no edit.
            if reset {
                manual = None;
            } else if picked.is_none()
                && let Some(after) = edit.events.committed()
            {
                manual = Some((*after).into());
            }
            out = Some((edit, pick_color, auto));
        });
        ui.data_mut(|d| match manual {
            Some(manual) => {
                d.insert_temp(id, manual);
            }
            None => {
                d.remove::<ManualValue>(id);
            }
        });
        let (edit, pick_color, auto) = out.map_or((None, None, false), |(edit, pick_color, auto)| (Some(edit), pick_color, auto));
        BlackWhiteOutput { edit: lifted(edit, shown.output), pick_color, auto }
    }
}
