//! Color Balance: its value, tone and editor.

use crate::ui::curve::ToneRamp;
use craft_behavior::EditEvent;
use craft_theme::Srgba;
use craft_ui::choice::{Checkbox, Radio, RadioGroup};
use craft_ui::contract::{Bind, EditResponse, Outcome, Pattern, Props as _, Remember as _, Show as _, ShowContainer as _};
use craft_ui::contract::{FieldLayout, SideLabel};
use craft_ui::form::{AfterSlider, Field, SliderField};
use craft_ui::layout_components::Row;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Label;
use craft_ui::value_drag::TrackFace;
use egui::Ui;

use crate::ui::adjust::sliders::{Run, editor_group, lifted, read, words};
use crate::ui::adjust::{AdjustContext, AdjustField};

/// The tone Color Balance shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum ColorBalanceTone {
    /// The shadows.
    Shadows,
    /// The default, and where a reset returns.
    #[default]
    Midtones,
    /// The highlights.
    Highlights,
}

/// A Color Balance value: per tone the Cyan–Red, Magenta–Green and Yellow–Blue shifts, −100..=100, whole numbers.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ColorBalance {
    /// Shifts for the shadows: Cyan–Red, Magenta–Green, Yellow–Blue.
    pub shadows: [f64; 3],
    /// Shifts for the midtones, in the same order.
    pub midtones: [f64; 3],
    /// Shifts for the highlights, in the same order.
    pub highlights: [f64; 3],
    /// Preserve Luminosity; on by default.
    pub preserve_luminosity: bool,
}

impl Default for ColorBalance {
    fn default() -> Self {
        Self { shadows: [0.0; 3], midtones: [0.0; 3], highlights: [0.0; 3], preserve_luminosity: true }
    }
}

impl ColorBalance {
    /// A value of the shifts of each tone and Preserve Luminosity.
    pub fn new(shadows: [f64; 3], midtones: [f64; 3], highlights: [f64; 3], preserve_luminosity: bool) -> Self {
        Self { shadows, midtones, highlights, preserve_luminosity }
    }

    /// Photoshop's reset to defaults (Alt+Cancel; the Properties panel's Reset once the layer is as the panel found
    /// it): every tone back to 0, Preserve Luminosity kept. The editor shows Midtones again when the host gives
    /// [`ColorBalanceEditor::tone`] `Midtones`.
    pub fn reset(&mut self) {
        self.shadows = [0.0; 3];
        self.midtones = [0.0; 3];
        self.highlights = [0.0; 3];
    }

    /// The shifts of `tone`.
    fn of_tone(&self, tone: ColorBalanceTone) -> [f64; 3] {
        match tone {
            ColorBalanceTone::Shadows => self.shadows,
            ColorBalanceTone::Midtones => self.midtones,
            ColorBalanceTone::Highlights => self.highlights,
        }
    }

    /// The value with the shifts of `tone` replaced.
    fn with_tone(mut self, tone: ColorBalanceTone, shifts: [f64; 3]) -> Self {
        match tone {
            ColorBalanceTone::Shadows => self.shadows = shifts,
            ColorBalanceTone::Midtones => self.midtones = shifts,
            ColorBalanceTone::Highlights => self.highlights = shifts,
        }
        self
    }
}

/// What a Color Balance editor keeps between passes: the tone it shows and the value its running gesture began with.
#[derive(Clone, Default)]
struct BalanceMemory {
    tone: Option<ColorBalanceTone>,
    began: Option<ColorBalance>,
}

/// What a [`ColorBalanceEditor`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct ColorBalanceOutput {
    /// The edit of the value.
    pub edit: EditResponse<ColorBalance>,
    /// The tone shown after the pass; a host that keeps the tone stores it.
    pub tone: ColorBalanceTone,
}

impl Outcome for ColorBalanceOutput {
    type Value = ColorBalance;

    fn response(&self) -> &egui::Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

impl std::ops::Deref for ColorBalanceOutput {
    type Target = EditResponse<ColorBalance>;

    fn deref(&self) -> &Self::Target {
        &self.edit
    }
}

/// Color Balance: the Tone radios, three two-colour slider rows for the shown tone, and Preserve Luminosity.
///
/// - The Tone radios (Shadows, Midtones, Highlights) pick the tone shown. The choice is view state: the editor keeps
///   it, Midtones at first, and it survives value changes. A host that keeps it sets [`tone`](Self::tone) and stores
///   the output's.
/// - Rows "Cyan · Red", "Magenta · Green", "Yellow · Blue", −100..100, with two-colour tracks while dynamic tracks are
///   on. A reset zeroes only that row of the shown tone.
/// - Preserve Luminosity is one `Set`.
/// - With [Lab controls](Self::lab), each tone shows only a and b, and Preserve Luminosity is hidden.
#[must_use = "show the editor with `show`"]
#[derive(Pattern)]
pub struct ColorBalanceEditor<'a> {
    label: Label,
    value: Bind<'a, ColorBalance>,
    tone: Option<ColorBalanceTone>,
    context: AdjustContext,
    lab: bool,
}

impl<'a> ColorBalanceEditor<'a> {
    /// The editor named `label` of `value`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, ColorBalance>) -> Self {
        Self { label: label.into(), value, tone: None, context: AdjustContext::dialog(true), lab: false }
    }

    /// The tone shown, kept by the host.
    pub fn tone(mut self, tone: ColorBalanceTone) -> Self {
        self.tone = Some(tone);
        self
    }

    /// Dialog or Properties panel; a dialog by default.
    pub fn context(mut self, context: AdjustContext) -> Self {
        self.context = context;
        self
    }

    /// Shows the a and b fields for a Lab document, without Preserve Luminosity.
    /// The first two entries of each tone carry a and b. The editor leaves the hidden entries untouched.
    pub fn lab(mut self, lab: bool) -> Self {
        self.lab = lab;
        self
    }

    /// Shows the editor and returns this pass's edit of the `ColorBalance` and the tone shown.
    pub fn show(self, ui: &mut Ui) -> ColorBalanceOutput {
        let ColorBalanceEditor { label, mut value, tone: host_tone, context, lab } = self;
        let words = words(ui);
        let mut out = None;
        let shown = editor_group(ui, label, context, |ui, cx| {
            let now = read(&mut value, cx).unwrap_or_default();
            let tone = host_tone.or(cx.memory::<BalanceMemory>().tone).unwrap_or_default();
            let mut picked = None;
            Field::new(words.tone.clone()).show(ui, |ui, _| {
                let group = RadioGroup::new(words.tone.clone(), Bind::given(tone)).show(ui, |ui, _| {
                    Row::new().wrap(true).show(ui, |ui, cx| {
                        for (member, name, sample) in [
                            (ColorBalanceTone::Shadows, &words.shadows, Srgba::BLACK),
                            (ColorBalanceTone::Midtones, &words.midtones, Srgba::rgb(128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0)),
                            (ColorBalanceTone::Highlights, &words.highlights, Srgba::WHITE),
                        ] {
                            if context.is_dialog() {
                                // A normal radio keeps the keyboard model and selected marker. Its tone sample
                                // belongs to the label's hit area, so the sample and translated text select it too.
                                let side = SideLabel::new().layout(FieldLayout::After).icon(IconSpec::swatch(sample));
                                cx.labelled(ui, member, name.clone(), side, Radio::new(member));
                            } else {
                                Radio::new(member).label(name.clone()).show(ui);
                            }
                        }
                    });
                });
                picked = group.output.value().copied();
            });
            let color_rows = [
                ("cyanRed", words.cyan_red.clone(), Some(super::super::style::balance::CYAN_RED)),
                ("magentaGreen", words.magenta_green.clone(), Some(super::super::style::balance::MAGENTA_GREEN)),
                ("yellowBlue", words.yellow_blue.clone(), Some(super::super::style::balance::YELLOW_BLUE)),
            ];
            let lab_rows = [("a", Label::from("a"), None), ("b", Label::from("b"), None)];
            let rows = if lab { lab_rows.as_slice() } else { color_rows.as_slice() };
            let mut run = Run::start(&mut value, context, now, cx.memory::<BalanceMemory>().began);
            let shifts = now.of_tone(tone);
            for (i, (key, name, stops)) in rows.iter().enumerate() {
                if context.is_dialog() {
                    // Keep the existing lower-bound fallback for a hostile NaN value.
                    let displayed = if shifts[i].is_nan() { -100.0 } else { shifts[i].clamp(-100.0, 100.0) };
                    let mut slider = SliderField::new(name.clone(), Bind::given(displayed).reset(0.0), -100.0..=100.0)
                        .id_salt(*key)
                        .step(1.0)
                        .wheel_step(1.0)
                        .after_slider(AfterSlider::FocusNumber)
                        .explicit_plus()
                        .select_on_focus();
                    if context.dynamic_color_sliders()
                        && let Some(stops) = stops
                    {
                        slider = slider.track_face(TrackFace::new(ToneRamp::new(stops)));
                    }
                    let mut edit = slider.show(ui).edit;
                    edit.events = std::mem::take(&mut edit.events)
                        .into_iter()
                        .map(|event| match event {
                            EditEvent::Commit { .. } | EditEvent::Set { .. } => event.map(f64::round),
                            running => running,
                        })
                        .collect();
                    run.push(cx, edit, move |now: &ColorBalance, x| {
                        let mut next = now.of_tone(tone);
                        next[i] = *x;
                        now.with_tone(tone, next)
                    });
                } else {
                    let mut field = AdjustField::new(key, name.clone(), -100.0..=100.0, 0.0);
                    if let Some(stops) = stops {
                        field = field.track(super::super::AdjustTrack::Colors(stops.to_vec()));
                    }
                    run.slider_row(ui, cx, &field, shifts[i], move |now: &ColorBalance, x| {
                        let mut next = now.of_tone(tone);
                        next[i] = x;
                        now.with_tone(tone, next)
                    });
                }
            }
            if !lab {
                let preserve = Checkbox::new(Bind::given(now.preserve_luminosity)).label(words.preserve_luminosity.clone()).show(ui);
                run.push(cx, preserve, |now, on| ColorBalance { preserve_luminosity: *on, ..*now });
            }
            let memory = cx.memory::<BalanceMemory>();
            memory.began = run.began();
            memory.tone = Some(picked.unwrap_or(tone));
            out = Some((run.finish(), picked.unwrap_or(tone)));
        });
        let (edit, tone) = out.map_or((None, host_tone.unwrap_or_default()), |(edit, tone)| (Some(edit), tone));
        ColorBalanceOutput { edit: lifted(edit, shown.output), tone }
    }
}
