//! Black & White: its value and editor.

use std::cell::Cell;

use craft_behavior::{EditEvent, GestureId};
use craft_theme::{Hsb, Srgba};
use craft_ui::buttons::Button;
use craft_ui::choice::{Checkbox, Swatch};
use craft_ui::contract::{Bind, EditResponse, Outcome, Pattern, Props as _, Remember as _, Show as _, ShowContainer as _, clicked};
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::with_env;
use craft_ui::runtime::env::{Label, UnitKind};
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::style::DataColor;
use egui::Ui;

use crate::ui::adjust::sliders::{Run, editor_group, lifted, read, words};
use crate::ui::adjust::style::{mix, tones};
use crate::ui::adjust::{AdjustContext, AdjustField, AdjustTrack};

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

/// What a Black & White editor keeps between passes: the value its running gesture began with.
#[derive(Clone, Default)]
struct BlackWhiteMemory {
    began: Option<BlackWhite>,
    /// RGB cannot encode a chosen hue while the tint is gray. This belongs to the shown editor, not its value.
    hue: Option<f32>,
    /// The chosen hue at the start of the Hue row's existing edit gesture, for Escape rollback.
    began_hue: Option<(GestureId, f32)>,
    /// The running Hue or Saturation gesture owns the complete value, not just its scalar component.
    tint_gesture: Option<GestureId>,
    /// Last host answer and own preview. A commit-only host can keep the former unchanged.
    tint_owner: Option<(BlackWhite, BlackWhite)>,
    tint_target: u64,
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

/// Black & White: six colour rows, Tint with a colour well, and the Auto and Default buttons.
///
/// - Rows Reds … Magentas, −200..300 %, each over a track from black to its colour while dynamic tracks are on; a
///   reset restores that row's default.
/// - Tint is a check box with a well that asks for a colour through [`BlackWhiteOutput::pick_color`]; the well is
///   off while Tint is.
/// - Hue and Saturation show the tint's encoded-sRGB HSB components, rounded to whole degrees/percent.
///   Edits preserve its brightness and alpha; both rows are disabled while Tint is off.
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

    /// Shows the editor and returns this pass's edit and requests.
    pub fn show(self, ui: &mut Ui) -> BlackWhiteOutput {
        let BlackWhiteEditor { label, mut value, context } = self;
        let words = words(ui);
        let mut out = None;
        let shown = editor_group(ui, label, context, |ui, cx| {
            let now = read(&mut value, cx).unwrap_or_default();
            let mut memory = cx.memory::<BlackWhiteMemory>().clone();
            let owner_changed = memory.tint_gesture.is_some() && memory.tint_owner.is_some_and(|(given, emitted)| now != given && now != emitted);
            if owner_changed {
                // Neither tint scalar alone can reveal a replacement of another component or weight.
                // A new edit target makes the existing scalar actor cancel and ignore the rest of this press.
                memory.tint_target = memory.tint_target.wrapping_add(1);
            }
            let mut hsb = now.tint_color.to_hsb();
            // A gray picker answer can change brightness or alpha without carrying a hue. Keep this editor's
            // chosen hue; install one only for its first value or an actual chromatic replacement.
            if memory.hue.is_none() || hsb.s > 0.0 {
                memory.hue = Some(hsb.h);
            }
            hsb.h = memory.hue.unwrap_or(hsb.h);
            let chosen_hue = Cell::new(None);
            let names = [&words.reds, &words.yellows, &words.greens, &words.cyans, &words.blues, &words.magentas];
            let keys = ["reds", "yellows", "greens", "cyans", "blues", "magentas"];
            // Whole-value replacement invalidates the old composite before any row
            // processes Escape or creates a new gesture in this pass.
            let mut run = Run::start(&mut value, context, now, if owner_changed { None } else { memory.began });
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
            let hue = AdjustField::new("tintHue", words.hue.clone(), 0.0..=359.0, 42.0)
                .unit_kind(UnitKind::Degrees)
                .track(AdjustTrack::Colors(crate::ui::adjust::hue_saturation::hue_stops(7)));
            let saturation = AdjustField::new("tintSaturation", words.saturation.clone(), 0.0..=100.0, 20.0)
                .unit_kind(UnitKind::Percent)
                .track(AdjustTrack::Colors([0.0, 1.0].map(|s| DataColor::new(Srgba::from_hsb(Hsb { s, ..hsb }).into())).to_vec()));
            with_env(
                ui,
                |scope| scope.enabled = Some(now.tint),
                |ui| {
                    run.slider_row_targeted(ui, cx, &hue, f64::from(hsb.h).round().clamp(0.0, 359.0), memory.tint_target, |now, h| {
                        chosen_hue.set(Some(h as f32));
                        let hsb = now.tint_color.to_hsb();
                        BlackWhite { tint_color: Srgba::from_hsb(Hsb { h: h as f32, ..hsb }).with_alpha(now.tint_color.a), ..*now }
                    });
                    run.slider_row_targeted(ui, cx, &saturation, f64::from(hsb.s * 100.0).round(), memory.tint_target, |now, s| {
                        let hsb = now.tint_color.to_hsb();
                        let h = chosen_hue.get().or(memory.hue).unwrap_or(hsb.h);
                        BlackWhite { tint_color: Srgba::from_hsb(Hsb { h, s: (s / 100.0) as f32, ..hsb }).with_alpha(now.tint_color.a), ..*now }
                    });
                },
            );
            memory.began = run.began();
            let landed = run.landed();
            let edit = run.finish();
            for event in &edit.events {
                match event {
                    EditEvent::Begin { id, label, .. } if label.as_ref() == words.hue.as_str() || label.as_ref() == words.saturation.as_str() => {
                        memory.tint_gesture = Some(*id);
                    }
                    EditEvent::Commit { id, .. } | EditEvent::Cancel { id, .. } if memory.tint_gesture == Some(*id) => {
                        memory.tint_gesture = None;
                    }
                    _ => {}
                }
                match event {
                    EditEvent::Begin { id, label, .. } if label.as_ref() == words.hue.as_str() => {
                        memory.began_hue = Some((*id, memory.hue.unwrap_or(hsb.h)));
                    }
                    EditEvent::Set { label, .. } if label.as_ref() == words.hue.as_str() => {
                        memory.hue = chosen_hue.get().or(memory.hue);
                        memory.began_hue = None;
                    }
                    EditEvent::Update { id, .. } if memory.began_hue.is_some_and(|(owner, _)| owner == *id) => {
                        memory.hue = chosen_hue.get().or(memory.hue);
                    }
                    EditEvent::Commit { id, .. } if memory.began_hue.is_some_and(|(owner, _)| owner == *id) => {
                        memory.hue = chosen_hue.get().or(memory.hue);
                        memory.began_hue = None;
                    }
                    EditEvent::Cancel { id, reason, .. } if memory.began_hue.is_some_and(|(owner, _)| owner == *id) => {
                        if let Some((_, hue)) = memory.began_hue.take()
                            && !reason.document_moved()
                            && !owner_changed
                        {
                            memory.hue = Some(hue);
                        }
                    }
                    _ => {}
                }
            }
            memory.tint_owner = memory.tint_gesture.map(|_| (now, landed));
            *cx.memory::<BlackWhiteMemory>() = memory;
            out = Some((edit, pick_color, auto));
        });
        let (edit, pick_color, auto) = out.map_or((None, None, false), |(edit, pick_color, auto)| (Some(edit), pick_color, auto));
        BlackWhiteOutput { edit: lifted(edit, shown.output), pick_color, auto }
    }
}
