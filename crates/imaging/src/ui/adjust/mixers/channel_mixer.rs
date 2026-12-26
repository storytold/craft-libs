//! Channel Mixer: its value and editor.

use craft_behavior::{EditEvent, IconId};
use craft_theme::Srgba;
use craft_theme::variant::Tone;
use craft_ui::choice::{Checkbox, RadioGroup, Swatch, SwatchShape};
use craft_ui::contract::{Bind, BodyCx, EditResponse, Entry, Gap, Pattern, Props as _, Remember as _, Show as _, ShowContainer as _};
use craft_ui::display::{Divider, Icon, Text};
use craft_ui::form::{AfterSlider, Field, FieldDecimals, Help, SliderField};
use craft_ui::layout_components::Row;
use craft_ui::pickers::Select;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::{Env, Label, UnitKind, Units};
use craft_ui::style::TypeRole;
use craft_ui::value_drag::TrackFace;
use egui::Ui;

use crate::ui::adjust::sliders::{Run, editor_group, lifted, read, words};
use crate::ui::adjust::style::{mix, tones};
use crate::ui::adjust::{AdjustContext, AdjustField, AdjustTrack, AdjustWords};
use crate::ui::curve::ToneRamp;

/// A Channel Mixer value: per output channel the Red, Green, Blue and Constant percentages.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ChannelMixer {
    /// The Red output: Red, Green, Blue, Constant.
    pub red: [f64; 4],
    /// The Green output.
    pub green: [f64; 4],
    /// The Blue output.
    pub blue: [f64; 4],
    /// The Gray output while Monochrome is on.
    pub gray: Option<[f64; 4]>,
}

impl ChannelMixer {
    /// A value of the three output rows and the Gray row of Monochrome.
    pub fn new(red: [f64; 4], green: [f64; 4], blue: [f64; 4], gray: Option<[f64; 4]>) -> Self {
        Self { red, green, blue, gray }
    }

    /// The Gray row Photoshop starts Monochrome with.
    pub const MONOCHROME_START: [f64; 4] = [40.0, 40.0, 20.0, 0.0];
}

impl Default for ChannelMixer {
    fn default() -> Self {
        Self { red: [100.0, 0.0, 0.0, 0.0], green: [0.0, 100.0, 0.0, 0.0], blue: [0.0, 0.0, 100.0, 0.0], gray: None }
    }
}

impl ChannelMixer {
    /// The row of output `out`; the one Gray row in Monochrome.
    fn shown_row(&self, out: usize) -> [f64; 4] {
        match (self.gray, out) {
            (Some(gray), _) => gray,
            (None, 0) => self.red,
            (None, 1) => self.green,
            (None, _) => self.blue,
        }
    }

    /// The value with the row of output `out` replaced, in whole percent.
    fn with_row(mut self, out: usize, row: [f64; 4]) -> Self {
        let row = row.map(f64::round);
        match (self.gray, out) {
            (Some(_), _) => self.gray = Some(row),
            (None, 0) => self.red = row,
            (None, 1) => self.green = row,
            (None, _) => self.blue = row,
        }
        self
    }

    /// The value with Monochrome turned `on` or off. On starts the Gray row at [`Self::MONOCHROME_START`]. Off hands
    /// the Gray row to each of the three outputs, as the reference application does, so the image stays gray until an
    /// output is edited (photocraft#14412).
    fn with_monochrome(self, on: bool) -> Self {
        match (on, self.gray) {
            (true, _) => Self { gray: Some(Self::MONOCHROME_START), ..self },
            (false, Some(gray)) => Self { red: gray, green: gray, blue: gray, gray: None },
            (false, None) => self,
        }
    }

    /// The sum of the three sources.
    fn total(row: [f64; 4]) -> f64 {
        row[0] + row[1] + row[2]
    }
}

/// Whole percent without a positive sign. Negative totals retain their existing unit formatting.
fn total_text(units: &Units, words: &AdjustWords, total: f64) -> String {
    let whole = total.round();
    if total < 0.0 {
        // Keep the previous signed formatter even for a negative imported value that rounds to zero.
        let text = units.text(UnitKind::Percent, whole, 0..=0);
        if whole < 0.0 { text } else { words.plus.fill(&[("n", &text)]) }
    } else {
        let number = units.number_ungrouped(whole, 0..=0);
        let (before, after) = units.affixes(UnitKind::Percent);
        // The measured dialog separates a trailing % (#14415). Keep other locales' affixes intact.
        if before.is_empty() && after == "%" { format!("{number} %") } else { format!("{before}{number}{after}") }
    }
}

/// Whether the Total is over what the channels can show.
fn total_warns(total: f64) -> bool {
    total > 100.0
}

/// Mixer dialogs select a focused number for immediate replacement. Properties keeps the shared
/// row's existing focus and gesture behavior; the dialog lifts the same rounded events through Run.
fn mixer_row(
    run: &mut Run<'_, '_, ChannelMixer>,
    ui: &mut Ui,
    cx: &mut BodyCx<'_>,
    field: &AdjustField,
    value: f64,
    context: AdjustContext,
    set: impl Fn(&ChannelMixer, f64) -> ChannelMixer,
) {
    if !context.is_dialog() {
        run.slider_row(ui, cx, field, value, set);
        return;
    }
    // Match AdjustField's existing NaN-to-lower-bound display guard without changing the bind.
    let value = if value.is_nan() { *field.range.start() } else { value.clamp(*field.range.start(), *field.range.end()) };
    let mut slider = SliderField::new(field.label.clone(), Bind::given(value).reset(field.default), field.range.clone())
        .id_salt(field.key)
        .step(1.0)
        .wheel_step(1.0)
        .field_decimals(FieldDecimals::Fixed(0))
        .after_slider(AfterSlider::FocusNumber)
        .select_on_focus();
    if context.dynamic_color_sliders()
        && let AdjustTrack::Colors(stops) = &field.track
    {
        slider = slider.track_face(TrackFace::new(ToneRamp::new(stops)));
    }
    let mut edit = slider.show(ui).edit;
    edit.events = std::mem::take(&mut edit.events)
        .into_iter()
        .map(|event| match event {
            EditEvent::Commit { .. } | EditEvent::Set { .. } => event.map(|value| field.round(value)),
            running => running,
        })
        .collect();
    run.push(cx, edit, |now, value| set(now, *value));
}

/// Pair the visible channel name with its swatch so colour is never the only way to identify it.
fn output_swatch(ui: &mut Ui, name: impl Into<Label>, color: Srgba, index: usize) {
    let name = name.into();
    Row::new().gap(Gap::Tight).show(ui, |ui, _| {
        Swatch::new(name.clone(), color).shape(SwatchShape::Round).member(index).show(ui);
        Text::new(name.clone()).role(TypeRole::Label).show(ui);
    });
}

/// What a Channel Mixer editor keeps between passes: the output channel shown and the value its running gesture began
/// with.
#[derive(Clone, Default)]
struct MixerMemory {
    output: usize,
    began: Option<ChannelMixer>,
}

/// Channel Mixer: output swatches, Monochrome, the three source rows, Total and Constant.
///
/// - The output channel is view state of the editor. With Monochrome on the one output is Gray, and turning it off
///   transfers the Gray mix to every colour output.
/// - Rows Red, Green, Blue (−200..200 %, tracks from black to the channel while dynamic tracks are on) start from the
///   identity of their output on a reset; Constant resets to 0.
/// - The Total readout is the sum of the three sources and warns above 100 %.
#[must_use = "show the editor with `show`"]
#[derive(Pattern)]
pub struct ChannelMixerEditor<'a> {
    label: Label,
    value: Bind<'a, ChannelMixer>,
    context: AdjustContext,
}

impl<'a> ChannelMixerEditor<'a> {
    /// The editor named `label` of `value`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, ChannelMixer>) -> Self {
        Self { label: label.into(), value, context: AdjustContext::dialog(true) }
    }

    /// Dialog or Properties panel; a dialog by default.
    pub fn context(mut self, context: AdjustContext) -> Self {
        self.context = context;
        self
    }

    /// Shows the editor and returns this pass's edit of the `ChannelMixer`.
    pub fn show(self, ui: &mut Ui) -> EditResponse<ChannelMixer> {
        let ChannelMixerEditor { label, mut value, context } = self;
        let words = words(ui);
        let units = Env::of(ui).units();
        let dialog = context.is_dialog();
        let mut edit = None;
        let shown = editor_group(ui, label.clone(), context, |ui, cx| {
            let now = read(&mut value, cx).unwrap_or_default();
            let mono = now.gray.is_some();
            // Monochrome has the one output, Gray.
            let outputs = if mono { 1 } else { 3 };
            let memory = cx.memory::<MixerMemory>().clone();
            let out = if memory.output < outputs { memory.output } else { 0 };
            let row = now.shown_row(out);
            // A row starts from the identity of its output (Gray from Photoshop's mix).
            let identity: [f64; 4] = if mono { ChannelMixer::MONOCHROME_START } else { std::array::from_fn(|i| if i == out { 100.0 } else { 0.0 }) };
            let sources = [("red", &words.red), ("green", &words.green), ("blue", &words.blue)];
            let fields: Vec<AdjustField> = sources
                .iter()
                .enumerate()
                .map(|(i, (key, name))| {
                    let field = AdjustField::new(key, (*name).clone(), -200.0..=200.0, identity[i])
                        .step(1.0)
                        .track(AdjustTrack::Colors(vec![tones::BLACK, mix::SOURCES[i]]));
                    if dialog { field } else { field.unit_kind(UnitKind::Percent) }
                })
                .collect();
            let mut run = Run::start(&mut value, context, now, memory.began);
            let mut picked = None;
            Field::new(words.output_channel.clone()).id_salt(if dialog { "output" } else { "select" }).show(ui, |ui, _| {
                if !dialog {
                    let entries: Vec<Entry<usize>> = if mono {
                        vec![Entry::new(0, words.gray.clone())]
                    } else {
                        sources.iter().enumerate().map(|(i, (_, name))| Entry::new(i, (*name).clone())).collect()
                    };
                    picked = Select::new(words.output_channel.clone(), Bind::given(out), &entries).show(ui).value().copied();
                    return;
                }
                picked = RadioGroup::new(words.output_channel.clone(), Bind::given(out))
                    .show(ui, |ui, _| {
                        Row::new().show(ui, |ui, _| {
                            if mono {
                                output_swatch(ui, words.gray.clone(), Srgba::from(tones::GRAY.0), 0);
                            } else {
                                for (i, (_, name)) in sources.iter().enumerate() {
                                    output_swatch(ui, (*name).clone(), Srgba::from(mix::SOURCES[i].0), i);
                                }
                            }
                        });
                    })
                    .value()
                    .copied();
            });
            if dialog {
                let monochrome = Checkbox::new(Bind::given(mono)).label(words.monochrome.clone()).show(ui);
                run.push(cx, monochrome, |now, on| now.with_monochrome(*on));
            }
            let set = move |now: &ChannelMixer, i: usize, x: f64| {
                let mut row = now.shown_row(out);
                row[i] = x;
                now.with_row(out, row)
            };
            for (i, field) in fields.iter().enumerate() {
                mixer_row(&mut run, ui, cx, field, row[i], context, move |now, x| set(now, i, x));
            }
            let total = ChannelMixer::total(row);
            let warn = total_warns(total);
            let text = if dialog {
                total_text(&units, &words, total)
            } else {
                let text = units.text(UnitKind::Percent, total.round(), 0..=0);
                if total.round() < 0.0 { text } else { words.plus.fill(&[("n", &text)]) }
            };
            let mut readout = Field::new(words.total.clone()).id_salt("total");
            if dialog {
                readout = readout.value(text.clone());
            }
            if warn {
                let help = words.total_over.fill(&[("value", &text)]);
                readout = if dialog { readout.tooltip(help) } else { readout.help(Help::Status(Tone::Warn, Label::from(help))) };
            }
            readout.show(ui, |ui, _| {
                if !dialog {
                    let shown = Text::new(text.clone()).role(TypeRole::Mono);
                    let shown = if warn { shown.tone(Tone::Warn) } else { shown };
                    shown.show(ui);
                    return;
                }
                Row::new().show(ui, |ui, _| {
                    if warn && dialog {
                        Icon::new(IconSpec::svg(IconId::new("warning"))).label(words.total_over.fill(&[("value", &text)])).tone(Tone::Warn).show(ui);
                    }
                    let mut shown = Text::new(text.clone()).role(TypeRole::Mono);
                    if warn {
                        shown = shown.tone(Tone::Warn);
                    }
                    shown.show(ui);
                });
            });
            if dialog {
                Divider::horizontal().show(ui);
            }
            let constant = AdjustField::new("constant", words.constant.clone(), -200.0..=200.0, 0.0).step(1.0);
            let constant = if dialog { constant } else { constant.unit_kind(UnitKind::Percent) };
            mixer_row(&mut run, ui, cx, &constant, row[3], context, move |now: &ChannelMixer, x| set(now, 3, x));
            if !dialog {
                let monochrome = Checkbox::new(Bind::given(mono)).label(words.monochrome.clone()).show(ui);
                run.push(cx, monochrome, |now, on| now.with_monochrome(*on));
            }
            let memory = cx.memory::<MixerMemory>();
            memory.began = run.began();
            memory.output = picked.unwrap_or(out);
            edit = Some(run.finish());
        });
        lifted(edit, shown.output)
    }
}
