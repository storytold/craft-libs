//! The Blending Options page: General Blending, Advanced Blending and Blend If.

use std::cell::RefCell;

use craft_behavior::{EditEvent, EditEvents};
use craft_theme::Srgba;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, EditResponse, Entry, Props as _, Remember, Show as _, ShowContainer as _};
use craft_ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout, SliderFieldOutput};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::UnitKind;
use craft_ui::runtime::env::{Env, Label, WheelScope, with_env};
use craft_ui::sections::{HeaderStrength, Section};
use craft_ui::text::RangeAlert;
use egui::Ui;

use super::BlendIfBar;
use super::labels::LayerStyleWords;
use super::page::{StyleOp, style_edit};
use crate::layer_style::{BlendIf, BlendIfRange, Blending, Knockout, LayerStyle};

/// What the Blending Options page reads.
pub(super) struct BlendingInput<'a> {
    /// The style the page edits.
    pub style: &'a LayerStyle,
    /// The Blend If entry shown.
    pub blend_if_channel: usize,
    /// The document's colour channels: one Channels check each.
    pub channel_names: &'a [String],
    /// The Blend If entries' names as the host gives them ([`blend_if_entry_label`]).
    pub blend_if_names: Option<&'a [String]>,
    /// The Blend If entries the host lists, in list order, each with its [`BlendIf::channel`] as its value. `None`
    /// lists every entry, named by [`blend_if_entry_label`]. These take the place of `blend_if_names`.
    pub blend_if_entries: Option<&'a [Entry<usize>]>,
    /// The blend modes the Blend Mode select offers; a separator entry divides the groups.
    pub blend_modes: &'a [Entry<String>],
    /// The Blend If ramps' end colours by entry position, the key of the "Blend If:" select's labels; an entry past
    /// the end ramps to white.
    pub blend_if_ramp_ends: &'a [Srgba],
}

/// What the Blending Options page reports in one pass.
#[derive(Default)]
pub(super) struct BlendingOutput {
    /// The edits of the style the controls made, in order.
    pub edit: EditEvents<LayerStyle>,
    /// The Blend If select picked another entry (view state).
    pub blend_if_channel: Option<usize>,
    /// A typed Opacity was clamped, with the editing stop the alert returns to.
    pub range_alert: Option<(RangeAlert, egui::Id)>,
    /// The Opacity field was emptied and keeps its value, with the editing stop the alert returns to.
    pub invalid_entry: Option<(RangeAlert, egui::Id)>,
}

/// What a Blending Options control did to the [`Blending`]: the operation a held event replays.
#[derive(Clone, Debug)]
pub(super) enum BlendingOp {
    Blend(String),
    Opacity(f32),
    FillOpacity(f32),
    /// Channel `index` of `of` channels blends or not.
    Channel {
        index: usize,
        of: usize,
        on: bool,
    },
    Knockout(Knockout),
    /// Advanced check `index` (Photoshop's order, [`ADVANCED_GETTERS`]).
    Check {
        index: usize,
        on: bool,
    },
    /// The range of This Layer or Underlying Layer of Blend If entry `entry`.
    BlendIf {
        entry: usize,
        underlying: bool,
        range: BlendIfRange,
    },
}

impl BlendingOp {
    /// Applies the operation to `blending`.
    pub(super) fn apply(&self, blending: &mut Blending) {
        match self {
            BlendingOp::Blend(blend) => blending.blend.clone_from(blend),
            BlendingOp::Opacity(opacity) => blending.opacity = *opacity,
            BlendingOp::FillOpacity(opacity) => blending.fill_opacity = *opacity,
            BlendingOp::Channel { index, of, on } => {
                blending.channels.resize((*of).max(*index + 1), true);
                blending.channels[*index] = *on;
            }
            BlendingOp::Knockout(knockout) => blending.knockout = *knockout,
            BlendingOp::Check { index, on } => (advanced_set(*index))(blending, *on),
            BlendingOp::BlendIf { entry, underlying, range } => {
                if let Some(entry) = blending.blend_if.get_mut(*entry) {
                    if *underlying {
                        entry.underlying = *range;
                    } else {
                        entry.this_layer = *range;
                    }
                }
            }
        }
    }
}

/// Draws Photoshop's Blending Options page:
///
/// - General Blending: Blend Mode (a `Select` over `input.blend_modes`; the mode under the pointer in its open list is
///   proposed, as the keys' lead is), Opacity 0..=100 %.
/// - Advanced Blending: Fill Opacity 0..=100 %; "Channels:" with one check per name in `input.channel_names`, side
///   by side with each name after its box (checked: the channel blends); Knockout (None, Shallow, Deep); the five
///   checks in Photoshop's order (Blend Interior Effects as Group, Blend Clipped Layers as Group, Transparency Shapes
///   Layer, Layer Mask Hides Effects, Vector Mask Hides Effects).
/// - Blend If (hidden with no entries listed): the "Blend If:" select ([`blend_if_select_entries`] lists and names
///   the entries), then for This Layer and Underlying Layer a [`BlendIfBar`] with its readout, both ramping to the
///   shown entry's colour in `input.blend_if_ramp_ends` (white without one). The bars edit the entry
///   `input.blend_if_channel` when it is listed; otherwise the first listed entry with host entries, or the last
///   entry without them.
///
/// Every control shows the style's value and reports its edit; the page maps the edits of the pass to edits of
/// the style ([`style_edit`]) in `BlendingOutput::edit`.
pub(super) fn blending_page(ui: &mut Ui, input: &BlendingInput<'_>) -> BlendingOutput {
    let env = Env::of(ui);
    let words = env.words::<LayerStyleWords>();
    let style = input.style;
    let b = &style.blending;
    let out = RefCell::new(BlendingOutput::default());
    let push = |events: EditEvents<LayerStyle>| out.borrow_mut().edit.extend(events);

    Stack::new().show(ui, |ui, _| {
        Section::fixed(words.general_blending.clone()).strength(HeaderStrength::Caption).show(ui, |ui, _| {
            FieldGroup::new(words.general_blending.clone()).show(ui, |ui, _| {
                Field::new(words.blend_mode.clone()).show(ui, |ui, cx| {
                    let shown = with_current(ui, cx, input.blend_modes, &b.blend);
                    // The wheel over the dropdown steps the mode without a click first, as Photoshop's does.
                    let edit = with_env(
                        ui,
                        |scope| scope.wheel = Some(WheelScope::Free),
                        |ui| Select::new(words.blend_mode.clone(), Bind::given(b.blend.clone()), &shown).preview().show(ui),
                    );
                    settle_unlisted(cx, &edit);
                    push(style_edit(&edit, style, |v: &String| StyleOp::Blending(BlendingOp::Blend(v.clone()))));
                });
                Field::new(words.opacity.clone()).show(ui, |ui, _| {
                    let slider = percent(ui, &words.opacity, b.opacity);
                    push(style_edit(&slider.edit, style, |v: &f64| StyleOp::Blending(BlendingOp::Opacity(*v as f32))));
                    // In the inline SliderField, the number editor is the `field` child, after the track.
                    let field = slider.edit.response.id.with("field");
                    let mut out = out.borrow_mut();
                    out.range_alert = slider.out_of_range.map(|alert| (alert, field));
                    out.invalid_entry = slider.emptied.map(|alert| (alert, field));
                });
            });
        });

        Section::fixed(words.advanced_blending.clone()).strength(HeaderStrength::Caption).show(ui, |ui, _| {
            FieldGroup::new(words.advanced_blending.clone()).show(ui, |ui, _| {
                Field::new(words.fill_opacity.clone()).show(ui, |ui, _| {
                    let edit = percent(ui, &words.fill_opacity, b.fill_opacity).edit;
                    push(style_edit(&edit, style, |v: &f64| StyleOp::Blending(BlendingOp::FillOpacity(*v as f32))));
                });
                let of = input.channel_names.len();
                let mut channels = b.channels.clone();
                channels.resize(of, true);
                Field::new(words.channels.clone()).show(ui, |ui, _| {
                    // The checks stand side by side in a row, so each shows its channel's name after its box; one the
                    // field's body held directly would be named by "Channels:" and show no name of its own.
                    Row::new().show(ui, |ui, _| {
                        for (index, name) in input.channel_names.iter().enumerate() {
                            let edit = Checkbox::new(Bind::given(channels[index])).label(name.clone()).show(ui);
                            push(style_edit(&edit, style, |v: &bool| StyleOp::Blending(BlendingOp::Channel { index, of, on: *v })));
                        }
                    });
                });
                let knockouts = [
                    Entry::new(Knockout::None, words.knockout_none.clone()),
                    Entry::new(Knockout::Shallow, words.knockout_shallow.clone()),
                    Entry::new(Knockout::Deep, words.knockout_deep.clone()),
                ];
                Field::new(words.knockout.clone()).show(ui, |ui, _| {
                    let edit = Select::new(words.knockout.clone(), Bind::given(b.knockout), &knockouts).show(ui);
                    push(style_edit(&edit, style, |v: &Knockout| StyleOp::Blending(BlendingOp::Knockout(*v))));
                });
                for (index, (text, get)) in advanced_labels(&words).into_iter().zip(ADVANCED_GETTERS).enumerate() {
                    let edit = Checkbox::new(Bind::given(get(b))).label(text).show(ui);
                    push(style_edit(&edit, style, |v: &bool| StyleOp::Blending(BlendingOp::Check { index, on: *v })));
                }
            });
        });

        let choices = blend_if_select_entries(&b.blend_if, input, &words);
        // Each listed entry's index in the style, with the value its select entry reports.
        let listed: Vec<(usize, usize)> = choices
            .iter()
            .filter_map(|choice| choice.value().copied())
            .filter_map(|value| match input.blend_if_entries {
                Some(_) => Some((b.blend_if.iter().position(|entry| entry.channel == value)?, value)),
                None => Some((value, value)),
            })
            .collect();
        let (Some(&first), Some(&last)) = (listed.first(), listed.last()) else {
            return;
        };
        let (shown, shown_value) = match listed.iter().find(|(index, _)| *index == input.blend_if_channel) {
            Some(&held) => held,
            None if input.blend_if_entries.is_some() => first,
            None => last,
        };
        let Some(entry) = b.blend_if.get(shown).copied() else {
            return;
        };
        Section::fixed(words.blend_if.clone()).strength(HeaderStrength::Caption).show(ui, |ui, _| {
            FieldGroup::new(words.blend_if.clone()).show(ui, |ui, _| {
                Field::new(words.blend_if.clone()).show(ui, |ui, _| {
                    let edit = Select::new(words.blend_if.clone(), Bind::given(shown_value), &choices).show(ui);
                    if let Some(&picked) = edit.landed()
                        && let Some(&(index, _)) = listed.iter().find(|(_, value)| *value == picked)
                    {
                        out.borrow_mut().blend_if_channel = Some(index);
                    }
                });
                let ramp_end = input.blend_if_ramp_ends.get(shown).copied().unwrap_or(Srgba::WHITE);
                for (caption, underlying) in [(&words.this_layer, false), (&words.underlying_layer, true)] {
                    let range = if underlying { entry.underlying } else { entry.this_layer };
                    Stack::new().id_salt(("blendIf", shown, underlying)).show(ui, |ui, _| {
                        let edit = BlendIfBar::new(caption.clone(), Bind::given(range)).ramp_end(ramp_end).show(ui);
                        push(style_edit(&edit, style, |v: &BlendIfRange| {
                            StyleOp::Blending(BlendingOp::BlendIf { entry: shown, underlying, range: *v })
                        }));
                    });
                }
            });
        });
    });
    out.into_inner()
}

/// The blend modes with the layer's own mode added at the end when the list lacks it (a mode an imported document
/// brings), so the select still shows it. The mode is kept in `cx`'s memory while the select's own preview holds the
/// draft on another mode, so a hovered or keyed row does not drop the layer's own mode from the open list. The kept
/// mode is forgotten as soon as the draft's mode is not the one the select last proposed (a Styles preset, Reset to
/// Default), when a pick commits ([`settle_unlisted`]), and when the page was not shown in the frame before (the
/// dialog closed and another opened).
pub(super) fn with_current(ui: &Ui, cx: &mut impl Remember, modes: &[Entry<String>], current: &str) -> Vec<Entry<String>> {
    let listed = |mode: &str| modes.iter().any(|entry| entry.value().is_some_and(|value| value == mode));
    let now = ui.ctx().cumulative_frame_nr();
    let slot = cx.memory::<Unlisted>();
    let held = std::mem::take(slot);
    let held = if now.saturating_sub(held.frame) <= 1 { held } else { Unlisted::default() };
    let kept = if listed(current) {
        let kept = Some(held).filter(|held| held.mode.is_some() && held.previewing.as_deref() == Some(current));
        if let Some(kept) = &kept {
            *slot = Unlisted { frame: now, ..kept.clone() };
        }
        kept.and_then(|kept| kept.mode)
    } else {
        // The draft's mode is the layer's own: a proposal the draft has not shown yet stays.
        let previewing = if held.mode.as_deref() == Some(current) { held.previewing } else { None };
        *slot = Unlisted { mode: Some(current.to_owned()), previewing, frame: now };
        Some(current.to_owned())
    };
    let mut entries = modes.to_vec();
    if let Some(mode) = kept.filter(|mode| !listed(mode)) {
        entries.push(Entry::new(mode.clone(), mode));
    }
    entries
}

/// Forgets the unlisted mode [`with_current`] kept in `cx` when `edit` committed a value (the list is closed), and
/// notes the mode the select proposed otherwise, which is the one preview that keeps the unlisted mode listed. A
/// cancelled preview forgets the proposal, since the draft is back on the layer's own mode.
pub(super) fn settle_unlisted(cx: &mut impl Remember, edit: &EditResponse<String>) {
    let slot = cx.memory::<Unlisted>();
    if edit.events.committed().is_some() {
        *slot = Unlisted::default();
    } else if matches!(edit.events.last(), Some(EditEvent::Cancel { .. })) {
        // A cancelled preview put the draft back on the layer's own mode: no proposal is running any more.
        slot.previewing = None;
    } else if let Some(proposed) = edit.events.value()
        && slot.mode.is_some()
    {
        slot.previewing = Some(proposed.clone());
    }
}

/// The layer's own mode that the blend list lacks, kept while a preview of another mode holds the draft.
#[derive(Clone, Default)]
struct Unlisted {
    /// The layer's own mode; none when nothing is kept.
    mode: Option<String>,
    /// The mode the select last proposed, which the draft shows while the preview runs.
    previewing: Option<String>,
    /// The frame the page last showed the select.
    frame: u64,
}

/// A 0..=100 % slider and field, whole percent.
fn percent(ui: &mut Ui, label: &Label, value: f32) -> SliderFieldOutput {
    SliderField::new(label.clone(), Bind::given(f64::from(value)), 0.0..=100.0)
        .step(1.0)
        .unit_kind(UnitKind::Percent)
        .layout(SliderFieldLayout::Inline)
        .show(ui)
}

/// The Advanced Blending checks' values, in Photoshop's order.
const ADVANCED_GETTERS: [fn(&Blending) -> bool; 5] = [
    |b| b.blend_interior_effects_as_group,
    |b| b.blend_clipped_layers_as_group,
    |b| b.transparency_shapes_layer,
    |b| b.layer_mask_hides_effects,
    |b| b.vector_mask_hides_effects,
];

/// The setter of Advanced Blending check `index`.
fn advanced_set(index: usize) -> fn(&mut Blending, bool) {
    match index {
        0 => |b, v| b.blend_interior_effects_as_group = v,
        1 => |b, v| b.blend_clipped_layers_as_group = v,
        2 => |b, v| b.transparency_shapes_layer = v,
        3 => |b, v| b.layer_mask_hides_effects = v,
        _ => |b, v| b.vector_mask_hides_effects = v,
    }
}

/// The Advanced Blending checks' labels, in Photoshop's order.
fn advanced_labels(words: &LayerStyleWords) -> [Label; 5] {
    [
        words.blend_interior_effects.clone(),
        words.blend_clipped_layers.clone(),
        words.transparency_shapes_layer.clone(),
        words.layer_mask_hides_effects.clone(),
        words.vector_mask_hides_effects.clone(),
    ]
}

/// The Blend If select's entries, in list order.
///
/// - With the host's `input.blend_if_entries`: each one as given, reporting its [`BlendIf::channel`], except an entry
///   whose channel no entry of `blend_if` has or an earlier entry already lists. Entries of the style the host does
///   not list keep their ranges (a Lab host lists Lightness, a and b and leaves out Gray).
/// - Without them: every entry, reporting its index in `blend_if` and named by [`blend_if_entry_label`] (the host's
///   `input.blend_if_names` when given, else the channel names).
fn blend_if_select_entries(blend_if: &[BlendIf], input: &BlendingInput<'_>, words: &LayerStyleWords) -> Vec<Entry<usize>> {
    let entries = blend_if.len();
    match input.blend_if_entries {
        Some(host) => {
            let mut seen = Vec::new();
            host.iter()
                .filter(|choice| match choice.value() {
                    Some(channel) => {
                        let listed = !seen.contains(channel) && blend_if.iter().any(|entry| entry.channel == *channel);
                        seen.push(*channel);
                        listed
                    }
                    None => true,
                })
                .cloned()
                .collect()
        }
        None => (0..entries).map(|i| Entry::new(i, blend_if_entry_label(i, entries, input, words))).collect(),
    }
}

/// The name of Blend If entry `index` when the style has `entries` entries: the host's Blend If name `index` when it
/// gave them, as given. Otherwise from the document's channel names: with as many entries as names (a one-channel
/// document) the name itself; else entry 0 is Gray and entry `i` is name `i − 1`.
pub(super) fn blend_if_entry_label(index: usize, entries: usize, input: &BlendingInput<'_>, words: &LayerStyleWords) -> Label {
    if let Some(names) = input.blend_if_names {
        return Label::from(names.get(index).cloned().unwrap_or_default());
    }
    let channel_names = input.channel_names;
    let name = |i: usize| Label::from(channel_names.get(i).cloned().unwrap_or_default());
    if entries == channel_names.len() {
        name(index)
    } else if index == 0 {
        words.gray.clone()
    } else {
        name(index - 1)
    }
}
