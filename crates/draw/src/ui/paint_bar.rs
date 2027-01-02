//! [`PaintBar`]: the options bar members of the Brush, Pencil, Eraser and Mixer Brush tools after the preset picker.

use std::cell::RefCell;
use std::ops::RangeInclusive;
use std::sync::Arc;

use craft_behavior::{DocKey, EditEvent, EditEvents, EditedPart, IconId, Mixed, Value, newer_or_start};
use craft_theme::Srgba;
use craft_ui::buttons::{IconButton, ToggleButton};
use craft_ui::choice::{Checkbox, Swatch, SwatchFill, SwatchImage};
use craft_ui::contract::{
    Bind, BodyCx, Entry, FieldLayout, Gap, GlyphLabel, LabelKind, PopupKind, Props as _, Remember as _, Show as _, ShowContainer as _, SideLabel,
    Trigger, clicked,
};
use craft_ui::display::Divider;
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::pickers::Select;
use craft_ui::popover::Popover;
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::style::TextInk;
use craft_ui::text::{NumberField, PopupSliderEscape, RangeAlert};
use egui::{Response, Ui};

#[cfg(feature = "suite")]
pub(crate) mod stories;
mod words;

pub use words::PaintBarWords;

/// The icon of the toggles that let pen pressure control the opacity or the size.
const PRESSURE: &str = "target";

/// The degrees the Angle field holds.
const ANGLE_RANGE: RangeInclusive<f64> = -180.0..=180.0;

/// The painting tools the bar serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum PaintTool {
    /// The Brush tool.
    Brush,
    /// The Pencil tool.
    Pencil,
    /// The Eraser tool.
    Eraser,
    /// The Mixer Brush tool.
    MixerBrush,
}

/// The bar's values. The size and the hardness are the preset picker's, which comes before the bar.
#[derive(Clone, Debug, PartialEq, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub struct PaintValues<M> {
    /// The opacity.
    pub opacity: f64,
    /// The flow.
    pub flow: f64,
    /// The stroke smoothing.
    pub smoothing: Smoothing,
    /// Pressure controls the opacity.
    pub pressure_opacity: bool,
    /// Pressure controls the size.
    pub pressure_size: bool,
    /// Build-up (airbrush) is on.
    pub build_up: bool,
    /// The blend mode, as the app's blend key.
    pub mode: M,
    /// The eraser erases to history.
    pub erase_to_history: bool,
    /// The pencil erases where it starts on the foreground colour.
    pub auto_erase: bool,
    /// The brush tip's angle in degrees, -180 to 180; every bar shows it.
    pub angle: f64,
    /// The Mixer Brush's values.
    pub mixer: MixerValues,
}

impl<M> PaintValues<M> {
    /// Starting values for a host with no stored tool options, with `mode` as the blend mode; a host with stored
    /// options overwrites every field.
    pub fn new(mode: M) -> Self {
        PaintValues {
            opacity: 1.0,
            flow: 1.0,
            smoothing: Smoothing::default(),
            pressure_opacity: false,
            pressure_size: true,
            build_up: false,
            mode,
            erase_to_history: false,
            auto_erase: false,
            angle: 0.0,
            mixer: MixerValues::default(),
        }
    }
}

/// The stroke smoothing options.
#[derive(Clone, Copy, Debug, PartialEq, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub struct Smoothing {
    /// Smoothing is on. While it is off the Smoothing field is greyed: it shows the amount and takes no input. The
    /// options keep following the amount alone.
    pub enabled: bool,
    /// The amount, 0 to 1.
    pub amount: f64,
    /// Pulled string mode.
    pub pulled_string: bool,
    /// The stroke catches up when the pointer pauses.
    pub catch_up: bool,
    /// The stroke catches up at the end.
    pub catch_up_on_end: bool,
    /// The amount adjusts for zoom.
    pub adjust_for_zoom: bool,
}

impl Default for Smoothing {
    /// Smoothing on at no amount, every option off.
    fn default() -> Self {
        Smoothing { enabled: true, amount: 0.0, pulled_string: false, catch_up: false, catch_up_on_end: false, adjust_for_zoom: false }
    }
}

/// What the Mixer Brush holds: the paint its next stroke starts with.
#[derive(Clone, Debug, Default, PartialEq, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum MixerLoad {
    /// Nothing: the brush is clean.
    #[default]
    Clean,
    /// One colour.
    Color(Srgba),
    /// The tip image an Alt-click sampled.
    Image(SwatchImage),
}

/// The Mixer Brush's values.
#[derive(Clone, Debug, PartialEq, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub struct MixerValues {
    /// Load the brush after each stroke.
    pub load_after_stroke: bool,
    /// Clean the brush after each stroke.
    pub clean_after_stroke: bool,
    /// The wetness.
    pub wet: f64,
    /// The load.
    pub load: f64,
    /// The mix.
    pub mix: f64,
    /// The flow.
    pub flow: f64,
    /// Sample all layers.
    pub sample_all_layers: bool,
    /// The index into [`MIXER_COMBINATIONS`].
    pub combination: usize,
    /// What the brush holds, which the load swatch shows.
    pub current_load: MixerLoad,
    /// Only solid colours load.
    pub solid_colors_only: bool,
}

impl Default for MixerValues {
    /// The Custom combination, loading after each stroke.
    fn default() -> Self {
        MixerValues {
            load_after_stroke: true,
            clean_after_stroke: false,
            wet: 0.2,
            load: 0.5,
            mix: 0.5,
            flow: 1.0,
            sample_all_layers: false,
            combination: 0,
            current_load: MixerLoad::Clean,
            solid_colors_only: false,
        }
    }
}

/// What the Eraser tool erases with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum EraserMode {
    /// A brush.
    #[default]
    Brush,
    /// A pencil.
    Pencil,
    /// A block.
    Block,
}

/// The mixer combinations as (wet, load, mix), fractions 0..1; `None` is Custom.
pub const MIXER_COMBINATIONS: [Option<(f64, f64, f64)>; 13] = [
    None,
    Some((0.0, 0.5, 0.0)),
    Some((0.0, 0.05, 0.0)),
    Some((0.0, 1.0, 0.0)),
    Some((0.1, 0.05, 0.5)),
    Some((0.1, 0.05, 0.0)),
    Some((0.1, 0.05, 1.0)),
    Some((0.5, 0.5, 0.5)),
    Some((0.5, 0.5, 0.0)),
    Some((0.5, 0.5, 1.0)),
    Some((1.0, 0.5, 0.5)),
    Some((1.0, 0.5, 0.0)),
    Some((1.0, 0.5, 1.0)),
];

/// The index of the first combination of each group (Dry, Moist, Wet, Very Wet); a separator goes above each.
pub const MIXER_GROUP_STARTS: [usize; 4] = [1, 4, 7, 10];

/// The percents a field of the bar holds, whether it takes input, whether it takes no letter and only the locale's
/// decimal separator as typed, the tooltip over the control, and whether a disabled field shows an empty field instead of
/// its value, which the Mixer Brush's Mix does while Wet is 0.
struct Percents {
    range: RangeInclusive<f64>,
    enabled: bool,
    pointer_caret: bool,
    leading_plus_absolute: bool,
    whole: bool,
    /// The field's document key, which a host names to move the keyboard into it.
    key: Option<DocKey>,
    /// The tooltip over the control; `None` where the control has none.
    tip: Option<Label>,
    /// Show an empty field while the field is disabled, and keep the value it holds.
    blank_when_disabled: bool,
    /// Empty text that commits is reported out of range; the value stays either way.
    alert_emptied: bool,
}

impl Percents {
    /// 0 to 100 %.
    fn any(enabled: bool) -> Self {
        Percents {
            range: 0.0..=100.0,
            enabled,
            pointer_caret: false,
            leading_plus_absolute: false,
            whole: false,
            key: None,
            tip: None,
            blank_when_disabled: false,
            alert_emptied: false,
        }
    }

    /// 1 to 100 %, for Opacity and Flow: a stroke at 0 % paints nothing, so a typed 0 is out of range like 150, and
    /// the range alert names 1 %.
    fn from_one(enabled: bool, pointer_caret: bool) -> Self {
        Percents { range: 1.0..=100.0, ..Percents::any(enabled) }.pointer_caret(pointer_caret)
    }

    /// The same percents, with the caret a pointer press makes kept when `on` is set.
    fn pointer_caret(self, on: bool) -> Self {
        Percents { pointer_caret: on, ..self }
    }

    /// The same percents, taking no letter and only the locale's decimal separator as typed when `whole` is set.
    fn whole_typing(self, whole: bool) -> Self {
        Percents { whole, ..self }
    }

    /// The same percents, with `tip` as the control's tooltip.
    fn tip(self, tip: &Label) -> Self {
        Percents { tip: Some(tip.clone()), ..self }
    }

    /// The same percents, showing an empty field while disabled.
    fn blank_when_disabled(self) -> Self {
        Percents { blank_when_disabled: true, ..self }
    }

    /// The same percents, reporting empty text that commits as out of range when `on` is set.
    fn alert_emptied(self, on: bool) -> Self {
        Percents { alert_emptied: on, ..self }
    }
}

/// How the Angle field reads typed text.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AngleEntry {
    /// The Pencil's: a fraction is rounded to whole degrees.
    Rounded,
    /// The other tools': a fraction is cut to whole degrees as it is typed and reported as an invalid entry when it is
    /// entered, as text that is no number is; empty text is reported out of range. Both keep the last valid angle.
    Checked,
}

/// What the Angle field's runs in one pass reported.
#[derive(Default)]
struct AngleCollected {
    events: EditEvents<Option<f64>>,
    alert: Option<RangeAlert>,
    invalid: Option<RangeAlert>,
    /// The field let go of text that is no number: Enter or leaving it ends the edit refused.
    rejected: bool,
}

/// The alert of an Angle entry the field does not report itself, worded as the field words its range; the angle is
/// kept at `kept`.
fn angle_alert(kept: f64) -> RangeAlert {
    let mut alert = RangeAlert::new(kept, kept, ANGLE_RANGE);
    alert.whole = true;
    alert.unit_kind = Some(UnitKind::Degrees);
    alert.decimals = UnitKind::Degrees.decimals();
    alert
}

/// Whether the smoothing options popover is open.
#[derive(Clone, Default)]
struct SmoothingOpen(bool);

/// The bar's members for one painting tool, after the preset picker that carries the size and the hardness: a rule,
/// Mode, Opacity and the pressure-for-opacity toggle, Flow and the build-up toggle (not the Pencil), Smoothing and its
/// options, the Angle (closed and empty for the Block eraser), the Pencil's rule and Auto Erase, Erase to History for
/// the Eraser, a rule and the pressure-for-size toggle. Opacity and Flow hold 1 to 100 %, Smoothing 0 to 100 %, Angle
/// whole degrees from -180 to 180. The Mixer Brush shows its load, combinations and mix values instead: its Load and
/// Flow fields keep 1 to 100 %, its Mix field closes and shows empty while Wet is 0, and its five controls carry
/// tooltips; after Flow it has the build-up toggle, Smoothing and its options and the Angle, and the pressure-for-size
/// toggle at its end.
#[must_use = "show the bar with `show`"]
#[derive(craft_ui::contract::Pattern)]
#[pattern(probe(PaintBar<'static, u32>))]
pub struct PaintBar<'a, M: Value> {
    tool: PaintTool,
    values: &'a mut PaintValues<M>,
    eraser_mode: Option<&'a mut EraserMode>,
    modes: &'a [Entry<M>],
    /// The percent fields step and scrub as an options bar's ([`bar_fields`](Self::bar_fields)).
    bar_fields: bool,
    /// The percent fields step as an options bar's ([`bar_steps`](Self::bar_steps)).
    bar_steps: bool,
    opacity_leading_plus_absolute: bool,
    erase_to_history_enabled: bool,
    erase_to_history_keeps_check: bool,
    whole_percent_typing: bool,
    opacity_key: Option<DocKey>,
}

/// What [`PaintBar::show`] reports.
#[non_exhaustive]
pub struct PaintBarOutput<M> {
    /// The bar's response.
    pub response: Response,
    /// The edits of the values, one gesture each.
    pub edits: EditEvents<PaintValues<M>>,
    /// The Eraser's mode changed; the bar has already set the mode it was given.
    pub eraser_mode: Option<EditEvent<EraserMode>>,
    /// Load Brush was chosen from the load swatch's menu.
    pub mixer_load: bool,
    /// Clean Brush was chosen from the load swatch's menu.
    pub mixer_clean: bool,
    /// A value was typed out of range, the last one this pass. The Brush's Flow or Smoothing emptied and committed is
    /// reported here too: the field keeps its value, and `typed` and `kept` are both that value.
    pub out_of_range: Option<RangeAlert>,
    /// A keystroke left a percent field's text outside its range in the pass it was typed, before any commit; the
    /// last one this pass. `Some` here means `values` holds the range's end the field wrote, not what was typed, so
    /// a host that applies only in-range keystrokes as they are typed leaves its own value where the last in-range
    /// keystroke left it. The pass that commits reports [`Self::out_of_range`] instead.
    pub live_out_of_range: Option<RangeAlert>,
    /// Text the Angle does not take was entered (a fraction, or no number; the Pencil's takes a fraction): the field
    /// shows the last valid angle again. The alert describes the field's range, as `out_of_range` does.
    pub invalid_entry: Option<RangeAlert>,
}

impl<'a, M: Value> PaintBar<'a, M> {
    /// The bar of `tool` over `values`.
    pub fn new(tool: PaintTool, values: &'a mut PaintValues<M>) -> Self {
        PaintBar {
            tool,
            values,
            eraser_mode: None,
            modes: &[],
            opacity_leading_plus_absolute: false,
            erase_to_history_enabled: true,
            erase_to_history_keeps_check: false,
            whole_percent_typing: false,
            opacity_key: None,
            bar_fields: false,
            bar_steps: false,
        }
    }

    /// Reads a leading `+` in Opacity as an absolute sign. Flow and Smoothing do so when
    /// [`whole_percent_typing`](Self::whole_percent_typing) is on; otherwise a leading `+` adds to the old value.
    pub fn opacity_leading_plus_absolute(mut self, on: bool) -> Self {
        self.opacity_leading_plus_absolute = on;
        self
    }

    /// The Eraser's mode, shown for the Eraser tool.
    pub fn eraser_mode(mut self, mode: &'a mut EraserMode) -> Self {
        self.eraser_mode = Some(mode);
        self
    }

    /// Whether Erase to History can be chosen. When disabled it is shown unchecked, while
    /// the host's stored flag stays in `PaintValues` and reappears when the option is enabled.
    pub fn erase_to_history_enabled(mut self, enabled: bool) -> Self {
        self.erase_to_history_enabled = enabled;
        self
    }

    /// Shows the host's stored Erase to History flag while the option is disabled, a greyed check mark, instead of
    /// unchecked (photocraft#17692). Clicks still change nothing.
    pub fn erase_to_history_keeps_check(mut self, keep: bool) -> Self {
        self.erase_to_history_keeps_check = keep;
        self
    }

    /// The blend modes the Mode list offers.
    pub fn modes(mut self, modes: &'a [Entry<M>]) -> Self {
        self.modes = modes;
        self
    }

    /// The percent fields (Opacity, Flow, Smoothing and the Mixer Brush's) step and scrub as an options bar's do:
    /// `NumberField::bar_steps` (Up and Down add a step to the value as it is, Shift ten, Alt no fine step, no Ctrl or
    /// Page key steps) and `NumberField::label_scrub_only` (a drag on the field selects its text; the label scrubs).
    /// Off by default.
    pub fn bar_fields(mut self) -> Self {
        self.bar_fields = true;
        self.bar_steps = true;
        self
    }

    /// The percent fields' arrow keys step as an options bar's do (`NumberField::bar_steps`), and a drag on a field's
    /// body still scrubs it: the keys of [`bar_fields`](Self::bar_fields) without its label-only scrub. Off by default.
    pub fn bar_steps(mut self) -> Self {
        self.bar_steps = true;
        self
    }

    /// Whether Opacity, Flow and Smoothing take only digits, `-`, `%`, the locale's decimal separator and the
    /// arithmetic signs `*`, `×`, `/`, `÷`, `(` and `)` as typed, so "50/2" gives 25 while a letter or the other separator
    /// never reaches them: "a7b" types as 7, and with a decimal comma "5.5" as 55 while "5,5" rounds to 6. Flow and
    /// Smoothing then also take `+`, as an absolute sign when it leads ("+5" gives 5) or for a sum ("50+10"); Opacity
    /// takes it only with [`opacity_leading_plus_absolute`](Self::opacity_leading_plus_absolute), and a typed `+` is
    /// dropped there without it. Off by default; the Mixer Brush's fields always take any text.
    pub fn whole_percent_typing(mut self, on: bool) -> Self {
        self.whole_percent_typing = on;
        self
    }

    /// Gives the Opacity field the document key `key`, so the host can move the keyboard into it with
    /// `focus::request(ctx, FocusTarget::Doc(key))`; focus that arrives by request selects the whole value, so typing
    /// replaces it. A pointer press keeps the caret it makes, as without a key.
    pub fn opacity_key(mut self, key: DocKey) -> Self {
        self.opacity_key = Some(key);
        self
    }

    /// Shows the members.
    pub fn show(self, ui: &mut Ui) -> PaintBarOutput<M> {
        let PaintBar {
            tool,
            values,
            mut eraser_mode,
            modes,
            opacity_leading_plus_absolute,
            erase_to_history_enabled,
            erase_to_history_keeps_check,
            whole_percent_typing,
            opacity_key,
            bar_fields,
            bar_steps,
        } = self;
        let words = Env::of(ui).words::<PaintBarWords>();
        let mut pass = Pass {
            values,
            edits: EditEvents::new(),
            eraser_edit: None,
            out_of_range: None,
            live_out_of_range: None,
            invalid_entry: None,
            load: false,
            clean: false,
            bar_fields,
            bar_steps,
        };
        let shown = Row::new().gap(Gap::Item).show(ui, |ui, cx| {
            if tool == PaintTool::MixerBrush {
                pass.mixer_load(ui, &words);
                pass.check(ui, &words.load_after_stroke, true, None, pass.values.mixer.load_after_stroke, |v, x| v.mixer.load_after_stroke = x);
                pass.check(ui, &words.clean_after_stroke, true, None, pass.values.mixer.clean_after_stroke, |v, x| v.mixer.clean_after_stroke = x);
                pass.combination(ui, &words);
                // Measured on the reference application: Wet and Mix keep 0 as their lowest value while Load and Flow
                // refuse anything below 1 %, and Mix is greyed out with an empty field while Wet is 0. The lowest Load
                // a combination offers is 5 %, so a pick stays inside these ranges.
                let wet = Percents::any(true).tip(&words.wet_tip);
                pass.percent(ui, "mixer-wet", &words.wet, wet, pass.values.mixer.wet, |v, x| v.mixer.wet = x);
                let load = Percents::from_one(true, false).tip(&words.load_tip);
                pass.percent(ui, "mixer-load", &words.load, load, pass.values.mixer.load, |v, x| v.mixer.load = x);
                // Mix takes input only while Wet is above 0, and shows an empty field then; the read comes after the
                // Wet field, so a gesture that lifts Wet opens Mix in the same pass.
                let mix_open = pass.values.mixer.wet > 0.0;
                let mix = Percents::any(mix_open).tip(&words.mix_tip).blank_when_disabled();
                pass.percent(ui, "mixer-mix", &words.mix, mix, pass.values.mixer.mix, |v, x| v.mixer.mix = x);
                let flow = Percents::from_one(true, false).tip(&words.mixer_flow_tip);
                pass.percent(ui, "mixer-flow", &words.flow, flow, pass.values.mixer.flow, |v, x| v.mixer.flow = x);
                // Measured on the reference application: Airbrush, Smoothing with its options gear and the tip's Angle
                // follow Flow, and Pressure for Size closes the bar after Sample All Layers. They edit the Mixer Brush's
                // own brush, as on the Brush's bar, and carry the Mixer Brush bar's tooltips; the Angle reads typed text
                // as the Brush's does (a fraction keeps its whole part, text that is no number keeps the angle).
                pass.tipped_toggle(ui, "sparkles", &words.build_up, &words.build_up_tip, pass.values.build_up, |v, x| v.build_up = x);
                let smoothing = Percents::any(pass.values.smoothing.enabled).tip(&words.smoothing_tip);
                pass.percent(ui, "smoothing", &words.smoothing, smoothing, pass.values.smoothing.amount, |v, x| v.smoothing.amount = x);
                pass.smoothing_options(ui, cx, &words, Some(&words.smoothing_options_tip));
                pass.angle(ui, &words, AngleEntry::Checked, true);
                pass.check(ui, &words.sample_all_layers, true, Some(&words.sample_all_layers_tip), pass.values.mixer.sample_all_layers, |v, x| {
                    v.mixer.sample_all_layers = x
                });
                pass.tipped_toggle(ui, PRESSURE, &words.pressure_size, &words.pressure_size_tip, pass.values.pressure_size, |v, x| {
                    v.pressure_size = x
                });
                return;
            }
            // The preset picker before the bar carries the size and the hardness.
            Divider::vertical().show(ui);
            if tool == PaintTool::Eraser {
                pass.eraser(ui, &words, eraser_mode.as_deref_mut());
            } else {
                pass.mode(ui, &words.mode, modes);
            }
            // Read after the Mode list, so the pass that picks a mode already shows its fields.
            let eraser = if tool == PaintTool::Eraser { eraser_mode.as_deref().copied().unwrap_or_default() } else { EraserMode::Brush };
            // The Block eraser has no brush engine behind it; the Pencil eraser has no soft edge and no flow.
            let sized = eraser != EraserMode::Block;
            let soft = eraser == EraserMode::Brush;
            let brush = tool == PaintTool::Brush;
            let mut opacity = Percents::from_one(sized, brush).whole_typing(whole_percent_typing);
            opacity.leading_plus_absolute = opacity_leading_plus_absolute;
            opacity.key = opacity_key;
            pass.percent(ui, "opacity", &words.opacity, opacity, pass.values.opacity, |v, x| v.opacity = x);
            pass.toggle(ui, PRESSURE, &words.pressure_opacity, sized, pass.values.pressure_opacity, |v, x| v.pressure_opacity = x);
            if tool != PaintTool::Pencil {
                let mut flow = Percents::from_one(sized && soft, brush).whole_typing(whole_percent_typing).alert_emptied(brush);
                flow.leading_plus_absolute = whole_percent_typing;
                pass.percent(ui, "flow", &words.flow, flow, pass.values.flow, |v, x| v.flow = x);
                pass.toggle(ui, "sparkles", &words.build_up, sized && soft, pass.values.build_up, |v, x| v.build_up = x);
            }
            let mut smoothing = Percents::any(pass.values.smoothing.enabled).whole_typing(whole_percent_typing).alert_emptied(brush);
            smoothing.leading_plus_absolute = whole_percent_typing;
            pass.percent(ui, "smoothing", &words.smoothing, smoothing, pass.values.smoothing.amount, |v, x| v.smoothing.amount = x);
            pass.smoothing_options(ui, cx, &words, None);
            // Measured on the reference application: the Eraser's Angle follows the gear as the Brush's does, and in Block
            // mode it is greyed out with an empty field.
            let entry = if tool == PaintTool::Pencil { AngleEntry::Rounded } else { AngleEntry::Checked };
            pass.angle(ui, &words, entry, sized);
            if tool == PaintTool::Pencil {
                Divider::vertical().show(ui);
                pass.check(ui, &words.auto_erase, true, Some(&words.auto_erase_tip), pass.values.auto_erase, |v, x| v.auto_erase = x);
            }
            if tool == PaintTool::Eraser {
                // Availability changes presentation, not the host's saved choice.
                let checked = (erase_to_history_enabled || erase_to_history_keeps_check) && pass.values.erase_to_history;
                pass.check(ui, &words.erase_to_history, erase_to_history_enabled, None, checked, |v, x| v.erase_to_history = x);
            }
            Divider::vertical().show(ui);
            pass.toggle(ui, PRESSURE, &words.pressure_size, sized, pass.values.pressure_size, |v, x| v.pressure_size = x);
        });
        PaintBarOutput {
            response: shown.output,
            edits: pass.edits,
            eraser_mode: pass.eraser_edit,
            mixer_load: pass.load,
            mixer_clean: pass.clean,
            out_of_range: pass.out_of_range,
            live_out_of_range: pass.live_out_of_range,
            invalid_entry: pass.invalid_entry,
        }
    }
}

/// One pass over the bar: the values the members edit and what they report.
struct Pass<'p, M: Value> {
    values: &'p mut PaintValues<M>,
    edits: EditEvents<PaintValues<M>>,
    eraser_edit: Option<EditEvent<EraserMode>>,
    out_of_range: Option<RangeAlert>,
    live_out_of_range: Option<RangeAlert>,
    invalid_entry: Option<RangeAlert>,
    load: bool,
    clean: bool,
    /// The percent fields scrub only by their labels, as an options bar's.
    bar_fields: bool,
    /// The percent fields' arrow keys step as an options bar's.
    bar_steps: bool,
}

impl<M: Value> Pass<'_, M> {
    /// Turns the events of one member into events of the whole values and writes each proposed value into them, so
    /// the members after it show the edit while its gesture runs.
    fn emit<T>(&mut self, events: EditEvents<T>, apply: impl Fn(&mut PaintValues<M>, T)) {
        for event in events {
            let snapshot = self.values.clone();
            let mapped = event.map(|member| {
                let mut next = snapshot.clone();
                apply(&mut next, member);
                next
            });
            match &mapped {
                EditEvent::Update { value, .. } => *self.values = value.clone(),
                EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => *self.values = after.clone(),
                EditEvent::Cancel { before: Some(Mixed::Same(before)), .. } => *self.values = before.clone(),
                _ => {}
            }
            self.edits.push(mapped);
        }
    }

    /// One `Set` of `change`, named `label`; nothing when it changes nothing.
    fn set_with(&mut self, label: &Label, change: impl FnOnce(&mut PaintValues<M>)) {
        let before = self.values.clone();
        change(&mut *self.values);
        if *self.values != before {
            self.edits.push(EditEvent::set(Mixed::Same(before), self.values.clone(), Arc::from(label.as_str()), None));
        }
    }

    /// A pen toggle over a flag: an icon button that stays pressed while on, named `caption`; a click is one `Set`.
    fn toggle(&mut self, ui: &mut Ui, icon: &'static str, caption: &Label, enabled: bool, current: bool, set: fn(&mut PaintValues<M>, bool)) {
        let button = ToggleButton::new(caption.clone(), Bind::given(current)).icon(IconId::new(icon)).icon_only().enabled(enabled);
        self.toggled(ui, button, caption, set);
    }

    /// A pen toggle that takes input, as [`Self::toggle`], with `tip` as its tooltip.
    fn tipped_toggle(&mut self, ui: &mut Ui, icon: &'static str, caption: &Label, tip: &Label, current: bool, set: fn(&mut PaintValues<M>, bool)) {
        let button = ToggleButton::new(caption.clone(), Bind::given(current)).icon(IconId::new(icon)).icon_only().tooltip(tip.clone());
        self.toggled(ui, button, caption, set);
    }

    /// Shows a pen toggle's `button`; a click is one `Set` named `caption`.
    fn toggled(&mut self, ui: &mut Ui, button: ToggleButton<'_>, caption: &Label, set: fn(&mut PaintValues<M>, bool)) {
        if let Some(next) = button.show(ui).value().copied() {
            self.set_with(caption, |v| set(v, next));
        }
    }

    /// A percent field over a fraction 0..1, holding `percents`: the range its values stay in (in shown percent), whether
    /// it takes input, its tooltip and what it shows while it is disabled.
    fn percent(&mut self, ui: &mut Ui, salt: &'static str, caption: &Label, percents: Percents, current: f64, set: fn(&mut PaintValues<M>, f64)) {
        let Percents { range, enabled, pointer_caret, leading_plus_absolute, whole, key, tip, blank_when_disabled, alert_emptied } = percents;
        let bar = self.bar_fields;
        let bar_steps = self.bar_steps;
        // The body may run more than once in a pass and only the run that reads the input reports its events, so every
        // run's events and alert are collected.
        // Named because three results in one inline tuple type reads worse than an alias, and the lint gate says so:
        // the events, the commit's alert, and the live keystroke's alert.
        type Collected = (EditEvents<f64>, Option<RangeAlert>, Option<RangeAlert>);
        let collected: RefCell<Collected> = RefCell::new((EditEvents::new(), None, None));
        // The range is in shown percent; the values themselves are fractions 0..1.
        let (low, high) = (*range.start() / 100.0, *range.end() / 100.0);
        // A field that shows empty when disabled keeps its stored value: only what the field paints changes.
        let shown = if enabled || !blank_when_disabled { Some(current * 100.0) } else { None };
        let _ = Field::new(caption.clone()).side(SideLabel::new().scrub(true)).id_salt(salt).enabled(enabled).show(ui, |ui, cx| {
            let field = NumberField::new(caption.clone(), Bind::given(shown))
                .leading_plus_absolute(leading_plus_absolute)
                .unit_kind(UnitKind::Percent)
                .range(range.clone())
                .popup_slider(range.clone())
                .popup_slider_escape(PopupSliderEscape::Restore)
                .commit_decimals(0)
                .pointer_caret_on_focus(pointer_caret)
                .whole_percent_typing(whole)
                .scrub_by_label();
            let field = if bar_steps { field.bar_steps() } else { field };
            let field = if bar { field.label_scrub_only() } else { field };
            let field = match key {
                Some(key) => field.doc_key(key),
                None => field,
            };
            let field = match &tip {
                Some(tip) => field.tooltip(tip.clone()),
                None => field,
            };
            let field = field.show(ui);
            let mut sink = collected.borrow_mut();
            // Only a typed number is held to the range. A cancel and a field left empty give the stored fraction back.
            let (mut fraction, part) = (current, cx.memory::<EditedPart<f64>>());
            let typed = |fraction: &mut f64, percent: f64| *fraction = (percent / 100.0).clamp(low, high);
            for event in part.lift(&field.edit.events, field.empty_draft, &mut fraction, |fraction| fraction, typed) {
                sink.0.push(event);
            }
            let alert = field.out_of_range.or(field.emptied.filter(|_| alert_emptied));
            if alert.is_some() {
                sink.1 = alert;
            }
            if field.live_out_of_range.is_some() {
                sink.2 = field.live_out_of_range;
            }
        });
        let (events, alert, live) = collected.into_inner();
        if alert.is_some() {
            self.out_of_range = alert;
        }
        if live.is_some() {
            self.live_out_of_range = live;
        }
        self.emit(events, set);
    }

    /// The brush tip's Angle: whole degrees in [`ANGLE_RANGE`] behind an angle icon, the caption its accessible name.
    /// `entry` says how it reads typed text; while not `enabled` it shows empty and the values keep their angle.
    fn angle(&mut self, ui: &mut Ui, words: &PaintBarWords, entry: AngleEntry, enabled: bool) {
        let shown = enabled.then_some(self.values.angle);
        let checked = entry == AngleEntry::Checked;
        // The body may run more than once in a pass and only the run that reads the input reports its events, so every
        // run's events and alerts are collected.
        let collected: RefCell<AngleCollected> = RefCell::new(AngleCollected::default());
        let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::icon(IconId::new("rotate_cw")))).layout(FieldLayout::Inside).scrub(true);
        let _ = Field::new(words.angle.clone()).side(side).id_salt("angle").enabled(enabled).show(ui, |ui, _| {
            let field = NumberField::new(words.angle.clone(), Bind::given(shown))
                .unit_kind(UnitKind::Degrees)
                .range(ANGLE_RANGE)
                .commit_decimals(0)
                .whole_only(checked)
                .tooltip(words.angle_tip.clone())
                .handle_ink(TextInk::Normal)
                .scrub_by_label();
            let field = if checked { field.truncate_typed().cancel_rejected_submit() } else { field }.show(ui);
            let mut sink = collected.borrow_mut();
            for event in field.edit.events.clone() {
                sink.events.push(event);
            }
            sink.rejected |= field.edit.rejected;
            match field.out_of_range {
                // A whole-only field reports a typed fraction like a number past its range; inside it, the Brush's
                // Angle takes it for text it does not take.
                Some(alert) if checked && ANGLE_RANGE.contains(&alert.typed) => sink.invalid = Some(alert),
                Some(alert) => sink.alert = Some(alert),
                None => {}
            }
        });
        let AngleCollected { events, alert, invalid, rejected } = collected.into_inner();
        let unparsed_end = checked && rejected;
        // An Angle left empty keeps the angle; the Brush's reports it with the range alert.
        let blank = |event: &EditEvent<Option<f64>>| matches!(event, EditEvent::Commit { after: None, .. } | EditEvent::Set { after: None, .. });
        let committed_blank = checked && events.iter().any(blank);
        // Only a proposed angle is made whole: a `before` keeps the host's angle, so a cancel or an undo restores it.
        let whole = |degrees: f64| degrees.round().clamp(*ANGLE_RANGE.start(), *ANGLE_RANGE.end());
        let events: EditEvents<f64> = events
            .filter_map_or_cancel(|degrees| degrees)
            .into_iter()
            .map(|event| match event {
                EditEvent::Update { id, value, .. } => EditEvent::update(id, whole(value)),
                EditEvent::Commit { id, before, after, .. } => EditEvent::commit(id, before, whole(after)),
                EditEvent::Set { before, after, label, doc_key, .. } => EditEvent::set(before, whole(after), label, doc_key),
                other => other,
            })
            .collect();
        self.emit(events, |v, degrees| v.angle = degrees);
        // The alerts the field does not report name the angle kept once the events applied: a refused edit's cancel
        // restores the angle it started from, not a number typed before.
        let alert = alert.or_else(|| committed_blank.then(|| angle_alert(self.values.angle)));
        if alert.is_some() {
            self.out_of_range = alert;
        }
        let invalid = invalid.or_else(|| unparsed_end.then(|| angle_alert(self.values.angle)));
        if invalid.is_some() {
            self.invalid_entry = invalid;
        }
    }

    /// A checkbox over a flag; a pick is one `Set`.
    fn check(&mut self, ui: &mut Ui, caption: &Label, enabled: bool, tip: Option<&Label>, current: bool, set: fn(&mut PaintValues<M>, bool)) {
        let mut checkbox = Checkbox::new(Bind::given(current)).label(caption.clone()).enabled(enabled);
        if let Some(tip) = tip {
            checkbox = checkbox.tooltip(tip.clone());
        }
        if let Some(next) = checkbox.show(ui).value().copied() {
            self.set_with(caption, |v| set(v, next));
        }
    }

    /// The Mode list over the host's entries.
    fn mode(&mut self, ui: &mut Ui, caption: &Label, entries: &[Entry<M>]) {
        let current = self.values.mode.clone();
        let pick = Field::new(caption.clone())
            .id_salt("mode")
            .show(ui, |ui, _| Select::new(caption.clone(), Bind::given(current.clone()), entries).show(ui).landed().cloned())
            .inner
            .flatten();
        if let Some(mode) = pick {
            self.set_with(caption, |v| v.mode = mode);
        }
    }

    /// The Eraser's mode list; the mode is not part of the values.
    fn eraser(&mut self, ui: &mut Ui, words: &PaintBarWords, mode: Option<&mut EraserMode>) {
        let Some(mode) = mode else { return };
        let entries = [
            Entry::new(EraserMode::Brush, words.eraser_brush.clone()),
            Entry::new(EraserMode::Pencil, words.eraser_pencil.clone()),
            Entry::new(EraserMode::Block, words.eraser_block.clone()),
        ];
        let current = *mode;
        let pick = Field::new(words.mode.clone())
            .id_salt("mode")
            .show(ui, |ui, _| Select::new(words.mode.clone(), Bind::given(current), &entries).show(ui).landed().copied())
            .inner
            .flatten();
        if let Some(next) = pick.filter(|next| *next != current) {
            *mode = next;
            self.eraser_edit = Some(EditEvent::set(Mixed::Same(current), next, Arc::from(words.mode.as_str()), None));
        }
    }

    /// The gear and its popover of the four smoothing options, enabled while the amount shows above 0 %. Pulled String
    /// Mode never catches up, so it disables the two catch-up options, which keep their values; `tip` is the gear's
    /// tooltip where it has one.
    fn smoothing_options(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, words: &PaintBarWords, tip: Option<&Label>) {
        let mut open = cx.memory::<SmoothingOpen>().0;
        let mut gear = IconButton::new(IconId::new("settings")).label(words.smoothing_options.clone()).popup(PopupKind::Dialog).expanded(open);
        if let Some(tip) = tip {
            gear = gear.tooltip(tip.clone());
        }
        let gear = gear.show(ui).response;
        if clicked(&gear) {
            open = !open;
        }
        let active = (self.values.smoothing.amount * 100.0).round() > 0.0;
        let _ = Popover::new(words.smoothing_options.clone(), Bind::bound(&mut open)).opened_by(&gear).show(ui, |ui, _| {
            let current = self.values.smoothing;
            let catches_up = active && !current.pulled_string;
            self.check(ui, &words.pulled_string, active, None, current.pulled_string, |v, x| v.smoothing.pulled_string = x);
            self.check(ui, &words.catch_up, catches_up, None, current.catch_up, |v, x| v.smoothing.catch_up = x);
            self.check(ui, &words.catch_up_on_end, catches_up, None, current.catch_up_on_end, |v, x| v.smoothing.catch_up_on_end = x);
            self.check(ui, &words.adjust_for_zoom, active, None, current.adjust_for_zoom, |v, x| v.smoothing.adjust_for_zoom = x);
        });
        cx.memory::<SmoothingOpen>().0 = open;
    }

    /// The Mixer Brush's load swatch, showing what the brush holds (a checkerboard when it is clean), and its menu.
    fn mixer_load(&mut self, ui: &mut Ui, words: &PaintBarWords) {
        let fill = match &self.values.mixer.current_load {
            MixerLoad::Clean => SwatchFill::Empty,
            MixerLoad::Color(color) => SwatchFill::Color(Mixed::Same(*color)),
            MixerLoad::Image(image) => SwatchFill::Image(image.clone()),
        };
        let solid = self.values.mixer.solid_colors_only;
        let swatch = Swatch::with_fill(words.load_swatch.clone(), fill).show(ui).response;
        let (mut load, mut clean, mut next_solid) = (false, false, None);
        let _ = Menu::new(words.load_swatch.clone()).opened_by(&swatch, Trigger::Click).show(ui, |ui, _| {
            load = MenuItem::new(words.load_brush.clone()).show(ui).ran;
            clean = MenuItem::new(words.clean_brush.clone()).show(ui).ran;
            Divider::horizontal().show(ui);
            next_solid = Checkbox::new(Bind::given(solid)).label(words.solid_colors_only.clone()).show(ui).value().copied();
        });
        self.load |= load;
        self.clean |= clean;
        if let Some(next) = next_solid {
            self.set_with(&words.solid_colors_only, |v| v.mixer.solid_colors_only = next);
        }
    }

    /// The combinations list: a pick writes Wet, Load and Mix in one `Set` and keeps Flow.
    fn combination(&mut self, ui: &mut Ui, words: &PaintBarWords) {
        let mut entries = Vec::with_capacity(MIXER_COMBINATIONS.len() + MIXER_GROUP_STARTS.len());
        for (index, name) in words.combinations.iter().enumerate() {
            if MIXER_GROUP_STARTS.contains(&index) {
                entries.push(Entry::separator());
            }
            entries.push(Entry::new(index, name.clone()));
        }
        let entry_of = |mixer: &MixerValues| mixer.combination.min(MIXER_COMBINATIONS.len() - 1);
        // Escape puts back what a combination sets, and keeps each value that the app changed in the meantime.
        let merged = |start: &MixerValues, left: &MixerValues, now: &MixerValues| MixerValues {
            combination: newer_or_start(&start.combination, &left.combination, &now.combination),
            wet: newer_or_start(&start.wet, &left.wet, &now.wet),
            load: newer_or_start(&start.load, &left.load, &now.load),
            mix: newer_or_start(&start.mix, &left.mix, &now.mix),
            ..now.clone()
        };
        let set = |mixer: &mut MixerValues, index: usize| {
            mixer.combination = index;
            if let Some(Some((wet, load, mix))) = MIXER_COMBINATIONS.get(index) {
                (mixer.wet, mixer.load, mixer.mix) = (*wet, *load, *mix);
            }
        };
        let mut next = self.values.mixer.clone();
        let shown =
            Field::new(words.combination.clone()).side(SideLabel::new().kind(LabelKind::Hidden)).id_salt("mixer-combination").show(ui, |ui, cx| {
                let edited = cx.memory::<EditedPart<MixerValues>>();
                // The Custom entry has no values of its own.
                let is_custom = |index: &usize| MIXER_COMBINATIONS.get(*index).is_some_and(Option::is_none);
                let entry = edited.entry(entry_of(&next), entry_of, is_custom);
                let pick = Select::new(words.combination.clone(), Bind::given(entry), &entries).show(ui);
                edited.land_entry(&pick.events, &mut next, merged, set);
            });
        if shown.inner.is_some() {
            self.set_with(&words.combination, |v| v.mixer = next);
        }
    }
}
