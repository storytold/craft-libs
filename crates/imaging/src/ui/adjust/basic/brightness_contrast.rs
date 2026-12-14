//! Brightness/Contrast: its value and editor.

use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, EditResponse, Pattern, Props as _, Remember as _, Show as _};
use craft_ui::runtime::env::Label;
use craft_ui::value_drag::SliderScale;
use egui::Ui;

use crate::ui::adjust::sliders::{Run, editor_group, lifted, read, words};
use crate::ui::adjust::{AdjustContext, AdjustField};

/// Brightness's furthest value from 0, and with Use Legacy.
const BRIGHTNESS_REACH: f64 = 150.0;
const LEGACY_BRIGHTNESS_REACH: f64 = 100.0;

/// Brightness's lowest value while Clip to SDR is off.
const UNCLIPPED_BRIGHTNESS_MIN: f64 = -100.0;

/// Contrast's lowest value, and with Use Legacy.
const CONTRAST_MIN: f64 = -50.0;
const LEGACY_CONTRAST_MIN: f64 = -100.0;

/// Position a zero-neutral adjustment track with its neutral at the midpoint while keeping model values unchanged.
fn neutral_center_position(value: f64, min: f64, max: f64) -> f64 {
    if value <= 0.0 { 0.5 * (value - min) / -min } else { 0.5 + 0.5 * value / max }
}

/// Inverse of [`neutral_center_position`].
fn neutral_center_value_at(position: f64, min: f64, max: f64) -> f64 {
    if position <= 0.5 { min + position * 2.0 * -min } else { (position - 0.5) * 2.0 * max }
}

const CENTER_NEUTRAL_SCALE: SliderScale = SliderScale::custom(neutral_center_position, neutral_center_value_at);

/// A Brightness/Contrast value.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BrightnessContrast {
    /// −150..=150, or −100..=100 with `legacy`; whole numbers.
    pub brightness: f64,
    /// −50..=100, or −100..=100 with `legacy`; whole numbers.
    pub contrast: f64,
    /// Use Legacy.
    pub legacy: bool,
}

impl BrightnessContrast {
    /// A value of `brightness`, `contrast` and Use Legacy.
    pub fn new(brightness: f64, contrast: f64, legacy: bool) -> Self {
        Self { brightness, contrast, legacy }
    }
}

/// What a Brightness/Contrast editor keeps between passes: the value its running gesture began with, and whether
/// Clip to SDR is off (it starts on each time the editor is shown anew).
#[derive(Clone, Default)]
struct BrightnessMemory {
    began: Option<BrightnessContrast>,
    unclipped: bool,
}

/// Brightness/Contrast: two slider rows and Use Legacy.
///
/// - Brightness −150..150 and Contrast −50..100, both −100..100 with Use Legacy; both default 0 on a reset, whole
///   numbers. Typed text with a letter and no digit ("abc") commits as 0.
/// - Turning Use Legacy on holds Brightness in −100..100, and turning it off clamps Contrast to at least −50, in the
///   same `Set`.
/// - With [`clip_to_sdr`](Self::clip_to_sdr), a Clip to SDR check box under Use Legacy, on each time the editor is
///   shown anew. Off, Brightness runs −100..150 (Use Legacy keeps −100..100), and turning it off holds Brightness at
///   −100 or more in one `Set`. The check box is the editor's own state: it is not part of the value.
/// - Keyboard and AccessKit as [`AdjustSliders`](super::super::AdjustSliders); the check boxes are Tab stops.
#[must_use = "show the editor with `show`"]
#[derive(Pattern)]
pub struct BrightnessContrastEditor<'a> {
    label: Label,
    value: Bind<'a, BrightnessContrast>,
    context: AdjustContext,
    clip_to_sdr: bool,
    center_contrast_neutral: bool,
}

impl<'a> BrightnessContrastEditor<'a> {
    /// The editor named `label` of `value`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, BrightnessContrast>) -> Self {
        Self { label: label.into(), value, context: AdjustContext::dialog(true), clip_to_sdr: false, center_contrast_neutral: false }
    }

    /// Dialog or Properties panel; a dialog by default.
    pub fn context(mut self, context: AdjustContext) -> Self {
        self.context = context;
        self
    }

    /// Whether the editor shows Clip to SDR, for a 32-bit document; off by default.
    pub fn clip_to_sdr(mut self, shown: bool) -> Self {
        self.clip_to_sdr = shown;
        self
    }

    /// Centers zero on the Contrast slider track without changing its displayed or stored values.
    ///
    /// Off by default so existing adjustment editors keep their current track mapping. Use this where the host's
    /// contrast control should give equal track space to decreases and increases.
    pub fn center_contrast_neutral(mut self) -> Self {
        self.center_contrast_neutral = true;
        self
    }

    /// Shows the editor and returns this pass's edit of the `BrightnessContrast`.
    pub fn show(self, ui: &mut Ui) -> EditResponse<BrightnessContrast> {
        let BrightnessContrastEditor { label, mut value, context, clip_to_sdr, center_contrast_neutral } = self;
        let words = words(ui);
        let mut edit = None;
        let shown = editor_group(ui, label, context, |ui, cx| {
            let now = read(&mut value, cx).unwrap_or_default();
            // Clip to SDR starts on each time the editor is shown anew, though its memory outlives a
            // brief absence.
            if cx.appeared() {
                cx.memory::<BrightnessMemory>().unclipped = false;
            }
            let unclipped = clip_to_sdr && cx.memory::<BrightnessMemory>().unclipped;
            let (reach, lowest) = if now.legacy { (LEGACY_BRIGHTNESS_REACH, LEGACY_CONTRAST_MIN) } else { (BRIGHTNESS_REACH, CONTRAST_MIN) };
            let brightness_min = if unclipped && !now.legacy { UNCLIPPED_BRIGHTNESS_MIN } else { -reach };
            let brightness = AdjustField::new("brightness", words.brightness.clone(), brightness_min..=reach, 0.0).unreadable_as(0.0);
            let contrast = AdjustField::new("contrast", words.contrast.clone(), lowest..=100.0, 0.0).unreadable_as(0.0);
            let mut run = Run::start(&mut value, context, now, cx.memory::<BrightnessMemory>().began);
            run.slider_row(ui, cx, &brightness, now.brightness, |now, x| BrightnessContrast { brightness: x, ..*now });
            let set_contrast = |now: &BrightnessContrast, x| BrightnessContrast { contrast: x, ..*now };
            if center_contrast_neutral {
                run.slider_row_scaled(ui, cx, &contrast, now.contrast, CENTER_NEUTRAL_SCALE, set_contrast);
            } else {
                run.slider_row(ui, cx, &contrast, now.contrast, set_contrast);
            }
            let legacy = Checkbox::new(Bind::given(now.legacy)).label(words.use_legacy.clone()).show(ui);
            // Turning Use Legacy on or off puts a value outside the new range back in it in the same `Set`.
            run.push(cx, legacy, |now, legacy| BrightnessContrast {
                legacy: *legacy,
                brightness: if *legacy { now.brightness.clamp(-LEGACY_BRIGHTNESS_REACH, LEGACY_BRIGHTNESS_REACH) } else { now.brightness },
                contrast: if *legacy { now.contrast } else { now.contrast.max(CONTRAST_MIN) },
            });
            if clip_to_sdr {
                let clip = Checkbox::new(Bind::given(!unclipped)).label(words.clip_to_sdr.clone()).show(ui);
                if let Some(&clipped) = clip.events.value() {
                    cx.memory::<BrightnessMemory>().unclipped = !clipped;
                    // Turning Clip to SDR off puts a Brightness below the unclipped range back in it, from the value a
                    // field committed earlier in this pass.
                    let landed = run.landed();
                    let held = landed.brightness.max(UNCLIPPED_BRIGHTNESS_MIN);
                    if !clipped && !landed.legacy {
                        run.set(cx, &words.clip_to_sdr, BrightnessContrast { brightness: held, ..landed });
                    }
                }
            }
            cx.memory::<BrightnessMemory>().began = run.began();
            edit = Some(run.finish());
        });
        lifted(edit, shown.output)
    }
}

#[cfg(test)]
mod tests {
    use super::{CENTER_NEUTRAL_SCALE, neutral_center_position};

    #[test]
    fn centered_contrast_scale_keeps_model_endpoints_and_places_neutral_halfway() {
        for (min, max) in [(-50.0, 100.0), (-100.0, 100.0)] {
            assert_eq!(neutral_center_position(min, min, max), 0.0);
            assert_eq!(neutral_center_position(0.0, min, max), 0.5);
            assert_eq!(neutral_center_position(max, min, max), 1.0);
            assert_eq!(CENTER_NEUTRAL_SCALE.value_at(&(min..=max), 0.5), 0.0);
            for value in [min, min / 2.0, 0.0, max / 2.0, max] {
                let position = CENTER_NEUTRAL_SCALE.position(&(min..=max), value);
                let returned = CENTER_NEUTRAL_SCALE.value_at(&(min..=max), position);
                assert!((returned - value).abs() < 1e-9, "{value} maps to {position} and back to {returned} over {min}..={max}");
            }
        }
    }
}
