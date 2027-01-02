//! [`GradientMapEditor`]: the Gradient Map adjustment: the preset picker, the [`GradientEditor`] stop bar with colour
//! stops only, Reverse and Dither.
//!
//! It lives here rather than with the other adjustment editors in craft-imaging because it picks from the palette's
//! [`GradientGroup`] presets, and a family crate depends on no other family crate but craft-color-ui.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{EditEvent, Mixed};
use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Pattern, Props as _, Remember as _, Show as _, ShowContainer as _, Sizing, clicked};
use craft_ui::display::{Shade, Text};
use craft_ui::form::Field;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::patterns::presets::{PickerField, PresetFns, PresetPicker, PresetRow, PresetSource};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::sections::GroupBox;
use craft_ui::style::TypeRole;
use craft_ui::{patterns::presets::ThumbInfo, primitives::ContentPainterCx};
use egui::{Rect, Response, Ui};
use std::sync::Arc;

use craft_color_ui::ui::gradient::{
    ColorStop, GradientEditor, GradientRamp, GradientStops, Sampler, StopColor, StopRows, StopRules, default_sampler,
};
use serde::{Deserialize, Serialize};

use super::{GradientGroup, GradientRef, GradientSwatch, palette::item_of};

const MAX_STOPS: usize = 64;
const MIN_STOPS: usize = 2;

/// An explicit pick wins when two presets have the same colour stops.
#[derive(Clone, Copy, Default)]
struct PickedPreset(Option<GradientRef>);

/// The Gradient Map adjustment's value: the gradient the image's luminance maps through, and its two options.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct GradientMap {
    /// The gradient: colour stops only.
    pub stops: GradientStops,
    /// Whether the gradient runs from its end to its start.
    pub reverse: bool,
    /// Whether the mapped colours are dithered.
    pub dither: bool,
}

impl GradientMap {
    /// The map through `stops`, with the two options.
    pub fn new(stops: GradientStops, reverse: bool, dither: bool) -> Self {
        Self { stops, reverse, dither }
    }
}

craft_ui::words! {
    /// The words of the Gradient Map editor.
    pub struct GradientMapWords {
        /// The editor's group.
        gradient_map: "gradientMap.title" = "Gradient Map";
        /// The stop bar.
        stops: "gradientMap.stops" = "Gradient stops";
        /// The preset picker.
        preset: "gradientMap.preset" = "Preset";
        /// The picker's placeholder while the stops are no preset.
        custom: "gradientMap.custom" = "Custom";
        /// How to add another stop on the gradient.
        add_stop_hint: "gradientMap.addStopHint" = "Click below the ramp to add a stop.";
        /// The command that imports presets.
        import_presets: "gradientMap.importPresets" = "Import .GRD";
        /// The Reverse option.
        reverse: "gradientMap.reverse" = "Reverse";
        /// The Dither option.
        dither: "gradientMap.dither" = "Dither";
    }
}

craft_ui::words! {
    /// Headings used only by the opt-in dialog.
    pub(crate) struct GradientMapDialogWords {
        mapping: "gradientMap.mapping" = "Mapping";
        options: "gradientMap.options" = "Options";
    }
}

/// What the editor reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct GradientMapOutput {
    /// The editor's group.
    pub response: Response,
    /// The edit of the map made this pass, from the preset, the stop bar or an option.
    pub event: Option<EditEvent<GradientMap>>,
    /// The colour of a stop to ask the user for.
    pub color_requested: Option<StopColor>,
    /// Import .GRD was chosen: the host opens its file dialog. The value is unchanged.
    pub import: bool,
    /// The dialog preview was activated: open a transactional editor for the current stops.
    pub edit_requested: bool,
}

/// Photoshop's Gradient Map editor: top to bottom the preset picker (a pick replaces the stops with the preset's colour
/// stops, opacity dropped), Import .GRD, the stop bar of two to 64 colour stops without midpoints, and the Reverse and
/// Dither options. Each change is one edit.
#[must_use = "show the editor with `show`"]
#[derive(Pattern, craft_ui::contract::Props)]
pub struct GradientMapEditor<'a> {
    label: Label,
    value: &'a GradientMap,
    /// The presets the picker offers.
    #[prop]
    presets: &'a [GradientGroup],
    /// Samples the stop bar's ramp; the default sampler of colour-only rows by default.
    #[prop]
    sampler: Option<&'a Sampler>,
    /// A preview field and options instead of the inline stop editor; off by default.
    #[prop]
    dialog: bool,
}

impl<'a> GradientMapEditor<'a> {
    /// An editor named `label` of `value`.
    pub fn new(label: impl Into<Label>, value: &'a GradientMap) -> Self {
        GradientMapEditor { label: label.into(), value, presets: &[], sampler: None, dialog: false }
    }

    /// Shows the editor across the available width.
    pub fn show(self, ui: &mut Ui) -> GradientMapOutput {
        if self.dialog {
            return self.show_dialog(ui);
        }
        let words = Env::of(ui).words::<GradientMapWords>();
        let base = self.value.clone();
        let label: Arc<str> = Arc::from(words.gradient_map.as_str());
        let set = |after: GradientMap| EditEvent::set(Mixed::Same(base.clone()), after, Arc::clone(&label), None);
        let mut event = None;
        let mut color_requested = None;
        let mut import = false;
        let (preset_label, custom, import_label, stops_label) =
            (words.preset.clone(), words.custom.clone(), words.import_presets.clone(), words.stops.clone());
        let (reverse_label, dither_label) = (words.reverse.clone(), words.dither.clone());
        let shown = Stack::new().label(self.label.clone()).show(ui, |ui, cx| {
            let source = PresetSource::new(self.presets, PresetFns::new(preset_rows).thumb(paint_preset));
            // Stop tags identify host data, so they do not determine which preset's colours match.
            let matches = |&key: &GradientRef| {
                preset_colors(self.presets, key)
                    .is_some_and(|colors| colors.map(|s| s.with_tag(0)).eq(base.stops.color.iter().map(|s| s.with_tag(0))))
            };
            let preferred = cx.keep::<PickedPreset>().0.filter(matches);
            let mut items =
                self.presets.iter().enumerate().flat_map(|(group, g)| (0..g.items.len()).map(move |item| GradientRef::Item { group, item }));
            let current = preferred.or_else(|| items.find(matches));
            let picked = Field::new(preset_label.clone())
                .show(ui, |ui, _| {
                    PresetPicker::new(preset_label.clone(), Bind::given(current), &source, Bind::kept())
                        .field(PickerField::Name)
                        .placeholder(custom.clone())
                        .show(ui)
                        .picked
                })
                .inner
                .flatten();
            if let Some(key) = picked
                && let Some(colors) = preset_colors(self.presets, key)
            {
                cx.keep::<PickedPreset>().0 = Some(key);
                event = Some(set(GradientMap { stops: GradientStops::new(colors.collect()), ..base.clone() }));
            }
            if clicked(&Button::new(import_label.clone()).show(ui)) {
                import = true;
            }
            if base.stops.color.len() < MAX_STOPS {
                Text::new(words.add_stop_hint.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            }
            let rules = StopRules::new(StopRows::ColorOnly).stops(MIN_STOPS, MAX_STOPS);
            let mut editor =
                GradientEditor::new(stops_label.clone(), Bind::given(base.stops.clone())).rules(rules).midpoints(false).location_decimals(1);
            if let Some(sampler) = self.sampler {
                editor = editor.sampler(sampler);
            }
            let bar = editor.show(ui);
            if let Some(edit) = bar.edit.events.value().cloned() {
                event = Some(set(GradientMap { stops: edit, ..base.clone() }));
            }
            color_requested = bar.color_requested;
            let mut reverse = base.reverse;
            let toggled = !Checkbox::new(Bind::bound(&mut reverse)).label(reverse_label.clone()).show(ui).events.is_empty();
            if toggled {
                event = Some(set(GradientMap { reverse, ..base.clone() }));
            }
            let mut dither = base.dither;
            let toggled = !Checkbox::new(Bind::bound(&mut dither)).label(dither_label.clone()).show(ui).events.is_empty();
            if toggled {
                event = Some(set(GradientMap { dither, ..base.clone() }));
            }
        });
        GradientMapOutput { response: shown.output, event, color_requested, import, edit_requested: false }
    }
    fn show_dialog(self, ui: &mut Ui) -> GradientMapOutput {
        let env = Env::of(ui);
        let words = env.words::<GradientMapWords>();
        let headings = env.words::<GradientMapDialogWords>();
        let base = self.value.clone();
        let mut next = base.clone();
        let mut changed = false;
        let mut edit_requested = false;
        let mut import = false;
        let shown = Stack::new().fill_width().label(self.label.clone()).show(ui, |ui, _| {
            GroupBox::new(headings.mapping.clone(), None).show(ui, |ui, cx| {
                let source = PresetSource::new(self.presets, PresetFns::new(preset_rows).thumb(paint_preset));
                let matches = |key: GradientRef| {
                    preset_colors(self.presets, key)
                        .is_some_and(|colors| colors.map(|s| s.with_tag(0)).eq(base.stops.color.iter().map(|s| s.with_tag(0))))
                };
                let current = cx.keep::<PickedPreset>().0.filter(|key| matches(*key)).or_else(|| {
                    self.presets
                        .iter()
                        .enumerate()
                        .flat_map(|(group, g)| (0..g.items.len()).map(move |item| GradientRef::Item { group, item }))
                        .find(|key| matches(*key))
                });
                let access_value =
                    current.and_then(|key| item_of(self.presets, key)).map_or_else(|| words.custom.clone(), |item| Label::from(item.name.clone()));
                let mut picked = None;
                Row::new().fill_width().show(ui, |ui, _| {
                    let mut strip = GradientSwatch::new(words.stops.clone(), &base.stops)
                        .rows(StopRows::ColorOnly)
                        .reverse(base.reverse)
                        .has_popup()
                        .sizing(Sizing::FillWidth);
                    if let Some(sampler) = self.sampler {
                        strip = strip.sampler(sampler);
                    }
                    edit_requested = strip.show(ui).clicked;
                    picked = Some(
                        PresetPicker::new(words.preset.clone(), Bind::given(current), &source, Bind::kept())
                            .field(PickerField::Name)
                            .display_name(Label::Empty)
                            .placeholder(Label::Empty)
                            .access_value(access_value.clone())
                            .face_sizing(Sizing::Content)
                            .action_rows([words.import_presets.clone()])
                            .keep_open()
                            .show(ui),
                    );
                });
                let Some(picked) = picked else { return };
                import = picked.action == Some(0);
                if let Some(key) = picked.picked
                    && let Some(colors) = preset_colors(self.presets, key)
                {
                    cx.keep::<PickedPreset>().0 = Some(key);
                    next.stops = GradientStops::new(colors.collect());
                    changed = true;
                }
            });
            GroupBox::new(headings.options.clone(), None).show(ui, |ui, _| {
                // The host routes the keys we announce. Use distinct letters from
                // the actual captions and omit a key if no suitable letter exists.
                let mut used = None;
                let mut option = |value: &mut bool, label: &Label| {
                    let mut check = Checkbox::new(Bind::bound(value)).label(label.clone());
                    if let Some(key) = option_key(label.as_str(), used) {
                        used = Some(key);
                        check = check.access_key(key);
                    }
                    check.show(ui)
                };
                let dither = option(&mut next.dither, &words.dither);
                let reverse = option(&mut next.reverse, &words.reverse);
                if !dither.events.is_empty() || !reverse.events.is_empty() {
                    changed = true;
                }
            });
        });
        let event = changed.then(|| EditEvent::set(Mixed::Same(base), next, words.gradient_map.as_str().into(), None));
        GradientMapOutput { response: shown.output, event, color_requested: None, import, edit_requested }
    }
}

fn option_key(caption: &str, used: Option<char>) -> Option<char> {
    caption.chars().map(|c| c.to_ascii_lowercase()).find(|c| c.is_ascii_alphabetic() && Some(*c) != used)
}

/// The picker's rows: each group's header, then its presets. A header's key names no preset (`item == usize::MAX`).
fn preset_rows(presets: &&[GradientGroup], _: &Env) -> Vec<PresetRow<GradientRef>> {
    presets
        .iter()
        .enumerate()
        .flat_map(|(group, g)| {
            let header = PresetRow::group(GradientRef::Item { group, item: usize::MAX }, g.name.clone(), 0);
            let items = g.items.iter().enumerate().map(move |(item, p)| PresetRow::item(GradientRef::Item { group, item }, p.name.clone(), 1));
            std::iter::once(header).chain(items)
        })
        .collect()
}

/// A preset as Gradient Map uses it: opaque colour stops with centred midpoints.
fn preset_colors(presets: &[GradientGroup], key: GradientRef) -> Option<impl Iterator<Item = ColorStop> + '_> {
    let colors = &item_of(presets, key)?.stops.color;
    (colors.len() >= MIN_STOPS).then(|| {
        colors.iter().take(MAX_STOPS).map(|s| {
            let mut stop = s.with_midpoint(0.5);
            stop.color.a = 1.0;
            stop
        })
    })
}

fn paint_preset(presets: &&[GradientGroup], cx: &ContentPainterCx<'_>, rect: Rect, info: ThumbInfo<'_, GradientRef>) {
    let Some(colors) = preset_colors(presets, *info.key) else { return };
    let stops = GradientStops::new(colors.collect());
    let (radius, edge) = GradientRamp::chip_look(&cx.style_cx());
    let ramp = GradientRamp::colors(&stops, &default_sampler(StopRows::ColorOnly));
    GradientRamp::paint_chip(cx, rect, radius, &ramp, edge);
}
