//! [`LayerStyleDialog`]: the Layer Style dialog's body.

use std::borrow::Cow;
use std::collections::HashMap;

use craft_color_ui::gradient::GradientStops;
use craft_theme::{Srgba, TypeRole};
use craft_ui::contract::{Bind, CommandSet as _, Entry, NoValue, Outcome, Pages, Pattern, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Divider, Text};
use craft_ui::form::Field;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::patterns::presets::{PresetFns, PresetSource};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::text::{RangeAlert, TextField};
use egui::{Response, Ui};

use super::blending::{BlendingInput, blending_page};
use super::contour::{ContourAction, ContourRequest, ContourSampler};
use super::gradient::{GradientAction, GradientPresetGroup, GradientRequest};
use super::labels::LayerStyleWords;
use super::list::{LayerStyleCommand, ListAction, effect_list};
use super::page::{PageInput, PatternPickerFn, effect_page, push_edit};
use super::styles::styles_page;
use craft_behavior::{EditEvent, EditEvents, Mixed};

use crate::layer_style::{Contour, EffectId, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams, StyleValue};

/// What [`LayerStyleDialog::show`] reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the edit and answers the requests"]
pub struct LayerStyleOutput {
    /// The dialog's response.
    pub response: Response,
    /// The style after this pass's change: a slider drag is a gesture (`Begin`, `Update`…, `Commit`, Esc `Cancel`); a
    /// check, select or an instance added, removed or turned on or off is a `Set`. Only style changes are edits, so a
    /// page switch never reaches the host's history. The host keeps the value and previews it while the draft's
    /// `preview` is on; everything stays inside the dialog's outer gesture, and OK makes the one "Layer Style" history
    /// step.
    pub edit: EditEvents<LayerStyle>,
    /// The page the user chose this pass (a list row, an added or removed instance); the host keeps it in
    /// [`LayerStyleDraft::page`], and the dialog draws it from then on.
    pub page: Option<LayerStylePage>,
    /// The Blend If entry chosen this pass, an index into `blending.blend_if`; the host keeps it in
    /// [`LayerStyleDraft::blend_if_channel`].
    pub blend_if_channel: Option<usize>,
    /// A colour swatch was clicked: the host opens its colour picker and answers with [`LayerStyleDialog::set_color`].
    pub pick_color: Option<ColorRequest>,
    /// A style preset was picked on the Styles page (its key): the host looks it up and calls
    /// [`LayerStyleDraft::apply_preset`].
    pub apply_style: Option<String>,
    /// Make Default on an effect page: the kind and the page's shown values, to keep as the user's default for new
    /// instances of the kind.
    pub make_default: Option<(EffectKind, StyleParams)>,
    /// Reset to Default on an effect page: the host writes the user's default (or the spec's defaults before the first
    /// Make Default) into the instance's parameters.
    pub reset_to_default: Option<EffectId>,
    /// A request for the host's contour library from a contour field.
    pub contour_action: Option<ContourAction>,
    /// A contour field's thumbnail was clicked: the host opens a [`ContourEditorDialog`](super::ContourEditorDialog)
    /// over the request as a child of the Layer Style dialog, previews from its current contour and answers with
    /// [`LayerStyleDialog::set_contour`].
    pub edit_contour: Option<ContourRequest>,
    /// A gradient field's thumbnail was clicked (with [`LayerStyleDialog::gradient_dialog`]): the host opens its
    /// Gradient Editor over the request as a child of the Layer Style dialog and answers with
    /// [`LayerStyleDialog::set_gradient`] (OK), or leaves the gradient as it was (Cancel).
    pub edit_gradient: Option<GradientRequest>,
    /// A request for the host's gradient presets from a gradient field's gear menu or New button.
    pub gradient_action: Option<GradientAction>,
    /// A parameter value the page shows from a default the draft lacks (a Pattern Overlay with no pattern shows the
    /// first one): the instance, the parameter's key and the value. It is not an edit:
    /// [`apply_view`](LayerStyleOutput::apply_view) writes it into the draft without an undo step.
    pub fill_default: Option<(EffectId, String, StyleValue)>,
    /// Copy the shown Pattern Overlay pattern to the host library; no style or draft edit.
    pub new_pattern: Option<String>,
    /// A typed Bevel & Emboss value or Opacity was clamped, with the editing stop the alert should return to.
    pub range_alert: Option<(RangeAlert, egui::Id)>,
    /// The Opacity field was emptied and keeps its previous value, with the editing stop the alert should return to.
    pub invalid_entry: Option<(RangeAlert, egui::Id)>,
    /// The Name field's text after this pass, when it differs from [`LayerStyleDraft::name`]: what was typed, or the
    /// name from before the typing after an Escape. It is no style edit, so it never reaches the history;
    /// [`apply_view`](LayerStyleOutput::apply_view) writes it into the draft.
    pub name: Option<String>,
}

impl Outcome for LayerStyleOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl LayerStyleOutput {
    /// Writes the view state this pass reported (page, Blend If channel), the Name field's text and the
    /// [`fill_default`](LayerStyleOutput::fill_default) into `draft`. The style edit is the host's, as its history rules
    /// apply it.
    pub fn apply_view(&self, draft: &mut LayerStyleDraft) {
        if let Some(name) = &self.name {
            draft.name = Some(name.clone());
        }
        if let Some(page) = self.page {
            draft.page = page;
        }
        // List actions ran on the pass's copy of the draft. Deleting the dragged instance moves the page off it.
        draft.end_left_pattern_drag();
        if let Some(channel) = self.blend_if_channel {
            draft.blend_if_channel = channel;
        }
        if let Some((id, key, value)) = &self.fill_default {
            draft.set_param(*id, key, value.clone());
        }
    }
}

/// The Layer Style dialog's body: the effect list on the leading side, the shown page beside it with a vertical divider
/// between. The host owns the frame (a dialog with OK, Cancel and Alt+Cancel Reset), the draft, the engine and the
/// preview.
///
/// - The Name field, above the list on every page, while the draft has a [`LayerStyleDraft::name`]: its text is
///   reported in [`LayerStyleOutput::name`]. It leaves Enter to the host's OK and Escape to the host's Cancel.
/// - The list ([`LayerStyleCommand`] holds its `+` and `−` keys): Styles, Blending Options, the effects, with muted
///   names for effects that are off and dimmed rows for absent ones. Under it its bar adds an effect through the fx
///   menu, moves the effect the page shows among those of its kind and deletes it; [`LayerStyleOutput::edit`] carries
///   what they did to the style, like any other list action.
/// - A page change is reported in [`LayerStyleOutput::page`] and drawn once the host has applied it. The page drawn in
///   the pass of a click is the one the click left, so its fields see their focus loss and commit what was typed
///   before the page changes.
/// - The page title is the effect's name, plain. New Style… and the Preview check box are the host's, in the button
///   column under OK and Cancel (Photoshop's place), the check over [`LayerStyleDraft::preview`].
/// - The Styles page ([`style_presets`](Self::style_presets)), the Blending Options page, or an effect page drawn from
///   the kind's [`EffectSpec`].
/// - Use Global Light: on an effect that uses it, the Angle edits the shared light angle of every such effect
///   ([`LayerStyleDraft::set_param`]).
///
/// ```ignore
/// let out = LayerStyleDialog::new("Layer Style", &draft, &channels).show(ui);
/// out.apply_view(&mut draft);
/// if let Some(value) = out.edit.value() {
///     draft.style = value.clone(); // and re-render the preview when `draft.render_hash()` changed
/// }
/// ```
#[must_use = "show the dialog body with `show`"]
#[derive(Pattern)]
pub struct LayerStyleDialog<'a> {
    label: Label,
    draft: &'a LayerStyleDraft,
    channel_names: &'a [String],
    blend_if_names: Option<&'a [String]>,
    blend_if_entries: Option<&'a [Entry<usize>]>,
    specs: Option<&'a [EffectSpec]>,
    blend_keys: Option<&'a HashMap<String, String>>,
    blend_modes: &'a [Entry<String>],
    blending_options_modes: Option<&'a [Entry<String>]>,
    patterns: Option<&'a PresetSource<'a, String>>,
    pattern_preset_creation: Option<&'a (dyn Fn(&str) -> bool + Send + Sync)>,
    pattern_picker: Option<&'a PatternPickerFn<'a>>,
    group_titles: Option<&'a HashMap<EffectKind, Label>>,
    user_contours: &'a [Contour],
    sampler: Option<ContourSampler>,
    style_presets: Option<&'a PresetSource<'a, String>>,
    gradient_presets: &'a [(String, GradientStops)],
    gradient_groups: &'a [GradientPresetGroup],
    gradient_dialog: bool,
    blend_if_ramp_ends: &'a [Srgba],
}

impl<'a> LayerStyleDialog<'a> {
    /// The body named `label` over `draft`; `channel_names` are the document's colour channels ("R", "G", "B"; "C", "M",
    /// "Y", "K"; "L", "a", "b"; "Gray") for the Channels checks, one check each, and for Blend If without
    /// [`blend_if_names`](Self::blend_if_names) and [`blend_if_entries`](Self::blend_if_entries). An empty list draws
    /// the "Channels:" label with no check.
    pub fn new(label: impl Into<Label>, draft: &'a LayerStyleDraft, channel_names: &'a [String]) -> Self {
        LayerStyleDialog {
            label: label.into(),
            draft,
            channel_names,
            blend_if_names: None,
            blend_if_entries: None,
            specs: None,
            blend_keys: None,
            blend_modes: &[],
            blending_options_modes: None,
            patterns: None,
            pattern_preset_creation: None,
            pattern_picker: None,
            group_titles: None,
            user_contours: &[],
            sampler: None,
            style_presets: None,
            gradient_presets: &[],
            gradient_groups: &[],
            gradient_dialog: false,
            blend_if_ramp_ends: &[],
        }
    }

    /// The names of the Blend If entries, one per entry of
    /// [`Blending::blend_if`](crate::layer_style::Blending::blend_if) in order ("Gray", "Red", "Green",
    /// "Blue"; "Lightness", "a", "b"), used as given. Without them the entries take the channel names, with Gray first
    /// when the style has one entry more than names. The Channels checks keep the channel names, so an empty list
    /// there draws the Channels label with no check box.
    pub fn blend_if_names(mut self, names: &'a [String]) -> Self {
        self.blend_if_names = Some(names);
        self
    }

    /// The Blend If entries the select lists, in this order and shown as given: each [`Entry`]'s value is the
    /// [`BlendIf::channel`](crate::layer_style::BlendIf::channel) it stands for (`Entry::new(0, "Gray")`,
    /// `Entry::new(1, "Red")`, …; for Lab `Entry::new(1, "Lightness")`, `Entry::new(2, "a")`, `Entry::new(3, "b")`).
    /// An entry of the style that none of them names is not listed and keeps its ranges; an entry whose channel the
    /// style lacks is skipped, and of several with one channel only the first is listed. When
    /// [`LayerStyleDraft::blend_if_channel`] is not a listed entry, the page shows the first listed one. Without this
    /// the select lists every entry, named from the channel names with Gray first unless there are as many entries as
    /// names, or by [`blend_if_names`](Self::blend_if_names) when given; these entries take its place. The Channels
    /// checks keep the channel names either way.
    pub fn blend_if_entries(mut self, entries: &'a [Entry<usize>]) -> Self {
        self.blend_if_entries = Some(entries);
        self
    }

    /// The colour each Blend If entry's bars ramp to from black, by the entry's position in the style's Blend If
    /// list (white, red, green, blue for Gray, Red, Green, Blue in an RGB document). An entry past the end of `colors`
    /// ramps to white, as every entry does by default.
    pub fn blend_if_ramp_ends(mut self, colors: &'a [Srgba]) -> Self {
        self.blend_if_ramp_ends = colors;
        self
    }

    /// The gradient presets a Gradient field's select offers, by name. Without presets the field shows only the editor.
    pub fn gradient_presets(mut self, presets: &'a [(String, GradientStops)]) -> Self {
        self.gradient_presets = presets;
        self
    }

    /// The gradient presets in folders, for the popup of a gradient field ([`gradient_dialog`](Self::gradient_dialog));
    /// without folders the popup lists [`gradient_presets`](Self::gradient_presets) at its top level.
    pub fn gradient_groups(mut self, groups: &'a [GradientPresetGroup]) -> Self {
        self.gradient_groups = groups;
        self
    }

    /// The host opens a Gradient Editor dialog for [`LayerStyleOutput::edit_gradient`]: each Gradient field shows as a
    /// [`GradientField`](super::GradientField), a thumbnail with the arrow to the presets and the Check field that
    /// follows it in the spec (Gradient Overlay's Reverse) beside it, instead of the preset select over the stop bar.
    pub fn gradient_dialog(mut self, on: bool) -> Self {
        self.gradient_dialog = on;
        self
    }

    /// The effect tables in list order; Photoshop's ten ([`EffectSpec::photoshop`] for each of [`EffectKind::ALL`]) by
    /// default. A kind without a spec is not listed.
    pub fn specs(mut self, specs: &'a [EffectSpec]) -> Self {
        self.specs = Some(specs);
        self
    }

    /// Renames the blend defaults of every spec, the built-in ones included, from Photoshop's English names to the
    /// host's blend keys (`"Multiply"` to the host's key). Effects added in the dialog start from the renamed defaults,
    /// so their Blend selects show the host's entry; instances already in the draft are the host's to key.
    pub fn blend_keys(mut self, map: &'a HashMap<String, String>) -> Self {
        self.blend_keys = Some(map);
        self
    }

    /// The blend modes the Blend Mode selects offer (the host's list, with `Entry::separator()` between groups).
    pub fn blend_modes(mut self, modes: &'a [Entry<String>]) -> Self {
        self.blend_modes = modes;
        self
    }

    /// Overrides the blend-mode entries on the Blending Options page only.
    pub fn blending_options_modes(mut self, modes: &'a [Entry<String>]) -> Self {
        self.blending_options_modes = Some(modes);
        self
    }

    /// The patterns Pattern Overlay offers, keyed by the pattern's key.
    pub fn patterns(mut self, patterns: &'a PresetSource<'a, String>) -> Self {
        self.patterns = Some(patterns);
        self
    }

    /// Offers a Pattern Overlay copy button. The host decides which shown keys it can resolve, including aliases.
    /// Without this opt-in there is no button; [`LayerStyleOutput::new_pattern`] requests a library copy, not a style edit.
    pub fn pattern_preset_creation(mut self, copyable: &'a (dyn Fn(&str) -> bool + Send + Sync)) -> Self {
        self.pattern_preset_creation = Some(copyable);
        self
    }

    /// The host's settings for the picker of every Pattern field ([`PatternPickerFn`]): a gear menu, the field's
    /// thumbnail size, groups closed until the user opens one. Without them the picker keeps its defaults.
    pub fn pattern_picker(mut self, adjust: &'a PatternPickerFn<'a>) -> Self {
        self.pattern_picker = Some(adjust);
        self
    }

    /// The title of an effect page's group by effect, in place of the effect's name that heads the page above it
    /// (Pattern Overlay's group titled "Pattern"); an effect without one keeps its name.
    pub fn group_titles(mut self, titles: &'a HashMap<EffectKind, Label>) -> Self {
        self.group_titles = Some(titles);
        self
    }

    /// The host's contour library, after the built-in presets in every contour picker.
    pub fn user_contours(mut self, contours: &'a [Contour]) -> Self {
        self.user_contours = contours;
        self
    }

    /// The host's interpolation of a contour's points: the output of every input level through the points, so the
    /// contour fields draw the curve the engine renders; a monotone cubic by default.
    pub fn sampler(mut self, sample: ContourSampler) -> Self {
        self.sampler = Some(sample);
        self
    }

    /// The Styles page's presets, keyed by the preset's name and painted by the source's thumbnail painter; without
    /// them the page shows only its title.
    pub fn style_presets(mut self, presets: &'a PresetSource<'a, String>) -> Self {
        self.style_presets = Some(presets);
        self
    }

    /// Draws the list and the page and reports this pass's change. List actions and field edits become the style edit;
    /// the page and Blend If channel are reported beside it.
    pub fn show(self, ui: &mut Ui) -> LayerStyleOutput {
        let LayerStyleDialog {
            label,
            draft,
            channel_names,
            blend_if_names,
            blend_if_entries,
            specs,
            blend_keys,
            blend_modes,
            blending_options_modes,
            patterns,
            pattern_preset_creation,
            pattern_picker,
            group_titles,
            user_contours,
            sampler,
            style_presets,
            gradient_presets,
            gradient_groups,
            gradient_dialog,
            blend_if_ramp_ends,
        } = self;
        let env = Env::of(ui);
        let words = env.words::<LayerStyleWords>();
        let units = env.units();
        let base: Cow<'_, [EffectSpec]> = match specs {
            Some(specs) => Cow::Borrowed(specs),
            None => Cow::Owned(EffectKind::ALL.into_iter().map(EffectSpec::photoshop).collect()),
        };
        let keyed: Vec<EffectSpec>;
        let specs: &[EffectSpec] = match blend_keys {
            Some(map) => {
                keyed = base.iter().cloned().map(|spec| spec.with_blend_keys(map)).collect();
                &keyed
            }
            None => &base,
        };
        let none = PresetSource::new((), PresetFns::new(|_, _| Vec::new()));
        let patterns = patterns.unwrap_or(&none);
        let mut work = Work { next: draft.clone(), edit: EditEvents::new(), extras: Extras::default() };
        let title = page_title(draft.page, draft, &words);
        let name = label.as_str().to_owned();
        let mut renamed = None;
        let shown = Row::new().label(label.clone()).show(ui, |ui, _| {
            let list_column = |ui: &mut Ui, sizing: Sizing| {
                let column = Stack::new().command_scope(LayerStyleCommand::SCOPE);
                let column = if sizing.fills_width() { column.fill_width() } else { column };
                column.show(ui, |ui, cx| effect_list(ui, cx, draft, specs, &words, &units, sizing)).inner
            };
            // The Name field stands above the list, outside the list's command scope, so the list's keys never take what
            // is typed in it. The field can be wider than the list's content, so under it the list fills the column.
            let list = match draft.name.as_deref() {
                Some(text) => Stack::new()
                    .show(ui, |ui, _| {
                        if let Some(typed) = name_field(ui, text, &words) {
                            renamed = Some(typed);
                        }
                        list_column(ui, Sizing::FillWidth)
                    })
                    .inner
                    .flatten(),
                None => list_column(ui, Sizing::Content),
            };
            Divider::vertical().show(ui);
            Stack::new().label(title.clone()).show(ui, |ui, _| {
                let page = PageEnv {
                    draft,
                    specs,
                    blend_modes,
                    blending_options_modes: blending_options_modes.unwrap_or(blend_modes),
                    patterns,
                    pattern_preset_creation,
                    pattern_picker,
                    group_titles,
                    user_contours,
                    sampler,
                    gradient_presets,
                    gradient_groups,
                    gradient_dialog,
                    channel_names,
                    blend_if_names,
                    blend_if_entries,
                    blend_if_ramp_ends,
                    words: &words,
                    units: &units,
                };
                // Every page the list can open takes its turn in one place as large as the largest, so a page switch
                // neither moves nor resizes the dialog. An effect not added yet is measured with a fresh instance.
                let mut fresh = draft.clone();
                let mut keys = vec![PageKey(LayerStylePage::Styles, false), PageKey(LayerStylePage::Blending, false)];
                for kind in EffectKind::ALL {
                    let present: Vec<EffectId> = draft.style.instances(kind).collect();
                    if present.is_empty() {
                        let defaults = specs.iter().find(|spec| spec.kind == kind).map(|spec| spec.defaults.clone()).unwrap_or_default();
                        keys.push(PageKey(LayerStylePage::Effect(fresh.add_instance(kind, &defaults)), true));
                    } else {
                        keys.extend(present.into_iter().map(|id| PageKey(LayerStylePage::Effect(id), false)));
                    }
                }
                let fresh_env = PageEnv { draft: &fresh, ..page };
                // A hidden page is measured only: what it reports goes to a spare that nothing reads.
                let mut spare = Work { next: draft.clone(), edit: EditEvents::new(), extras: Extras::default() };
                let current = PageKey(draft.page, false);
                Pages::new("layer-style-pages", &keys, &current).show(ui, |ui, key| match *key {
                    shown if shown == current => work.page(ui, &page, style_presets, shown.0),
                    PageKey(hidden, false) => spare.page(ui, &page, style_presets, hidden),
                    PageKey(hidden, true) => spare.page(ui, &fresh_env, style_presets, hidden),
                });
            });
            if let Some(actions) = list {
                work.list_actions(actions, specs, &name);
            }
        });
        let Work { next, edit, extras } = work;
        LayerStyleOutput {
            response: shown.output,
            edit,
            page: (next.page != draft.page).then_some(next.page),
            blend_if_channel: (next.blend_if_channel != draft.blend_if_channel).then_some(next.blend_if_channel),
            pick_color: extras.pick_color,
            apply_style: extras.apply_style,
            make_default: extras.make_default,
            reset_to_default: extras.reset_to_default,
            contour_action: extras.contour_action,
            edit_contour: extras.edit_contour,
            edit_gradient: extras.edit_gradient,
            gradient_action: extras.gradient_action,
            fill_default: extras.fill_default,
            new_pattern: extras.new_pattern,
            range_alert: extras.range_alert,
            invalid_entry: extras.invalid_entry,
            name: renamed,
        }
    }

    /// Answers a [`ColorRequest`] the dialog made: sets the colour parameter its key names (`"fx2/color"`; the instance
    /// id, a slash, the parameter key) to `color`. Returns false, changing nothing, for a key that names no instance of
    /// `draft`.
    ///
    /// A key `"fx2/stops/1"` names colour stop 1 of the gradient `stops` of instance `fx2`: the stop takes the
    /// colour's red, green and blue and keeps its alpha, location, midpoint and tag. The instance's shown gradient is
    /// its own `stops`, else the spec default. A bad index changes nothing and returns false.
    pub fn set_color(draft: &mut LayerStyleDraft, key: &str, color: Srgba) -> bool {
        match key.split_once('/').and_then(|(id, field)| Some((id, field.strip_prefix("stops/")?))) {
            Some((id, index)) => Self::set_stop_color(draft, id, index, color),
            None => Self::set_param_by_key(draft, key, StyleValue::Color(color)),
        }
    }

    fn set_stop_color(draft: &mut LayerStyleDraft, id: &str, index: &str, color: Srgba) -> bool {
        let Some(id) = EffectId::from_key(id) else { return false };
        let Some(instance) = draft.style.effect(id) else { return false };
        let Ok(index) = index.parse::<usize>() else { return false };
        let shown = instance.params.over(&EffectSpec::photoshop(instance.kind).defaults);
        let Some(StyleValue::Gradient(stops)) = shown.get("stops") else { return false };
        let mut stops = stops.clone();
        let Some(stop) = stops.color.get_mut(index) else { return false };
        stop.color.r = color.r;
        stop.color.g = color.g;
        stop.color.b = color.b;
        draft.set_param(id, "stops", StyleValue::Gradient(stops));
        true
    }

    /// Answers a [`ContourRequest`] the dialog made: sets the contour parameter its key names to `contour` (the editor's
    /// live values and its OK; Cancel writes the editor's initial contour). Returns false, changing nothing, for a key
    /// that names no instance of `draft`.
    pub fn set_contour(draft: &mut LayerStyleDraft, key: &str, contour: Contour) -> bool {
        Self::set_param_by_key(draft, key, StyleValue::Contour(contour))
    }

    /// Answers a [`GradientRequest`] the dialog made: sets the gradient parameter its key names to `stops`. Returns
    /// false, changing nothing, for a key that names no instance of `draft`.
    pub fn set_gradient(draft: &mut LayerStyleDraft, key: &str, stops: GradientStops) -> bool {
        Self::set_param_by_key(draft, key, StyleValue::Gradient(stops))
    }

    fn set_param_by_key(draft: &mut LayerStyleDraft, key: &str, value: StyleValue) -> bool {
        let Some((id, field)) = key.split_once('/') else { return false };
        let Some(id) = EffectId::from_key(id).filter(|id| draft.style.effect(*id).is_some()) else { return false };
        if field.is_empty() {
            return false;
        }
        draft.set_param(id, field, value);
        true
    }
}

/// A page the body can show, and whether it is an effect not added yet, measured on a draft with a fresh instance.
#[derive(Clone, Copy, PartialEq, Hash)]
struct PageKey(LayerStylePage, bool);

/// What the page needs besides the draft's view state.
#[derive(Clone, Copy)]
struct PageEnv<'a> {
    draft: &'a LayerStyleDraft,
    specs: &'a [EffectSpec],
    blend_modes: &'a [Entry<String>],
    blending_options_modes: &'a [Entry<String>],
    patterns: &'a PresetSource<'a, String>,
    pattern_preset_creation: Option<&'a (dyn Fn(&str) -> bool + Send + Sync)>,
    pattern_picker: Option<&'a PatternPickerFn<'a>>,
    group_titles: Option<&'a HashMap<EffectKind, Label>>,
    user_contours: &'a [Contour],
    sampler: Option<ContourSampler>,
    gradient_presets: &'a [(String, GradientStops)],
    gradient_groups: &'a [GradientPresetGroup],
    gradient_dialog: bool,
    channel_names: &'a [String],
    blend_if_names: Option<&'a [String]>,
    blend_if_entries: Option<&'a [Entry<usize>]>,
    blend_if_ramp_ends: &'a [Srgba],
    words: &'a LayerStyleWords,
    units: &'a craft_ui::runtime::env::Units,
}

/// The requests of a pass besides the edit.
#[derive(Default)]
struct Extras {
    pick_color: Option<ColorRequest>,
    apply_style: Option<String>,
    make_default: Option<(EffectKind, StyleParams)>,
    reset_to_default: Option<EffectId>,
    contour_action: Option<ContourAction>,
    edit_contour: Option<ContourRequest>,
    edit_gradient: Option<GradientRequest>,
    gradient_action: Option<GradientAction>,
    fill_default: Option<(EffectId, String, StyleValue)>,
    new_pattern: Option<String>,
    range_alert: Option<(RangeAlert, egui::Id)>,
    invalid_entry: Option<(RangeAlert, egui::Id)>,
}

/// The pass's working copy of the draft, for the view state the pass changes, and what the pass reported.
struct Work {
    next: LayerStyleDraft,
    edit: EditEvents<LayerStyle>,
    extras: Extras,
}

impl Work {
    /// Apply the list's edits together, on top of any field edit the page reported on losing focus.
    fn list_actions(&mut self, actions: Vec<ListAction>, specs: &[EffectSpec], label: &str) {
        if actions.is_empty() {
            return;
        }
        if let Some(style) = self.edit.landed() {
            self.next.style = style.clone();
        }
        let before = self.next.style.clone();
        // The dialog's add: the spec's defaults, refused at its `max_instances`; a kind without a spec adds with no
        // defaults and no limit.
        let add = |draft: &mut LayerStyleDraft, kind: EffectKind| match specs.iter().find(|spec| spec.kind == kind) {
            Some(spec) => {
                draft.try_add_instance(spec);
            }
            None => {
                draft.add_instance(kind, &StyleParams::default());
            }
        };
        for action in actions {
            match action {
                ListAction::Select(page) => self.next.page = page,
                ListAction::Check(id, on) => {
                    if self.next.style.effect(id).is_some_and(|effect| effect.on != on) {
                        self.next.toggle(id);
                    }
                }
                ListAction::CheckAbsent(kind, on) => {
                    let present = self.next.style.instances(kind).next();
                    match (present, on) {
                        (None, true) => {
                            add(&mut self.next, kind);
                        }
                        (Some(id), false) => self.next.remove_instance(id),
                        _ => {}
                    }
                }
                ListAction::Add(kind) => add(&mut self.next, kind),
                ListAction::Copy(id) => {
                    // A copy is one more instance of its kind, so it stops at the spec's `max_instances` too.
                    let spec = self.next.style.effect(id).and_then(|effect| specs.iter().find(|spec| spec.kind == effect.kind));
                    if spec.is_none_or(|spec| self.next.can_add(spec)) {
                        self.next.copy_instance(id);
                    }
                }
                ListAction::AddCopy(id) => {
                    // The same limit for a copy the `+` on a selected Drop Shadow adds.
                    let spec = self.next.style.effect(id).and_then(|effect| specs.iter().find(|spec| spec.kind == effect.kind));
                    if spec.is_none_or(|spec| self.next.can_add(spec)) {
                        self.next.add_copy(id);
                    }
                }
                ListAction::Remove(id) => self.next.remove_instance(id),
                ListAction::Move(id, by) => {
                    self.next.move_instance(id, by);
                }
                ListAction::OpenOn(kind) => self.next.open_on(kind),
            }
        }
        if self.next.style != before {
            self.edit.push(EditEvent::set(Mixed::Same(before), self.next.style.clone(), label.into(), None));
        }
    }

    /// Draws `page`; its controls add their edits to the pass's.
    fn page(&mut self, ui: &mut Ui, env: &PageEnv<'_>, presets: Option<&PresetSource<'_, String>>, page: LayerStylePage) {
        let (words, draft) = (env.words, env.draft);
        let instance = match page {
            LayerStylePage::Effect(id) => draft.style.effect(id).cloned(),
            _ => None,
        };
        match (page, instance) {
            (LayerStylePage::Blending, _) => {
                Text::new(words.blending_options.clone()).role(TypeRole::Title).show(ui);
                let input = BlendingInput {
                    style: &draft.style,
                    blend_if_channel: self.next.blend_if_channel,
                    channel_names: env.channel_names,
                    blend_if_names: env.blend_if_names,
                    blend_if_entries: env.blend_if_entries,
                    blend_modes: env.blending_options_modes,
                    blend_if_ramp_ends: env.blend_if_ramp_ends,
                };
                let out = blending_page(ui, &input);
                push_edit(&mut self.edit, out.edit);
                if let Some(channel) = out.blend_if_channel {
                    self.next.blend_if_channel = channel;
                }
                self.extras.range_alert = out.range_alert;
                self.extras.invalid_entry = out.invalid_entry;
            }
            (LayerStylePage::Effect(id), Some(instance)) => {
                Text::new(words.effect(instance.kind).clone()).role(TypeRole::Title).show(ui);
                let Some(spec) = env.specs.iter().find(|spec| spec.kind == instance.kind) else { return };
                let input = PageInput {
                    spec,
                    instance: &instance,
                    style: &draft.style,
                    blend_modes: env.blend_modes,
                    patterns: env.patterns,
                    pattern_preset_creation: env.pattern_preset_creation,
                    pattern_picker: env.pattern_picker,
                    group_title: env.group_titles.and_then(|titles| titles.get(&instance.kind)),
                    user_contours: env.user_contours,
                    sampler: env.sampler,
                    gradient_presets: env.gradient_presets,
                    gradient_groups: env.gradient_groups,
                    gradient_dialog: env.gradient_dialog,
                    words,
                    units: env.units,
                };
                let out = effect_page(ui, &input);
                push_edit(&mut self.edit, out.edit);
                self.extras.pick_color = out.pick_color;
                self.extras.contour_action = out.contour_action;
                self.extras.edit_contour = out.edit_contour;
                self.extras.edit_gradient = out.edit_gradient;
                self.extras.gradient_action = out.gradient_action;
                self.extras.make_default = out.make_default.map(|params| (instance.kind, params));
                self.extras.reset_to_default = out.reset_to_default.then_some(id);
                self.extras.fill_default = out.fill_default.map(|(key, value)| (id, key, value));
                self.extras.new_pattern = out.new_pattern;
                if instance.kind == EffectKind::BevelEmboss {
                    self.extras.range_alert = out.range_alert;
                }
            }
            (LayerStylePage::Effect(_), None) => {}
            (LayerStylePage::Styles, _) => {
                let out = styles_page(ui, presets, words);
                self.extras.apply_style = out.apply_style;
            }
        }
    }
}

/// The Name field over `text`: the text the field holds after this pass when it differs from `text`, the typed name or,
/// after an Escape, the name from before the typing. A plain field leaves Enter to the dialog's OK and Escape to its
/// Cancel.
fn name_field(ui: &mut Ui, text: &str, words: &LayerStyleWords) -> Option<String> {
    let label = words.name.clone();
    let shown = Field::new(label.clone())
        .id_salt("layer-style-name")
        .sizing(Sizing::Content)
        .show(ui, |ui, _| TextField::new(label.clone(), Bind::given(text.to_owned())).limit(None).id_salt("layer-style-name-text").show(ui));
    shown.inner.and_then(|field| field.events.landed().cloned()).filter(|typed| typed != text)
}

/// The title of `page` of `draft`, for the page's AccessKit group.
fn page_title(page: LayerStylePage, draft: &LayerStyleDraft, words: &LayerStyleWords) -> Label {
    match page {
        LayerStylePage::Blending => words.blending_options.clone(),
        LayerStylePage::Effect(id) => match draft.style.effect(id) {
            Some(instance) => words.effect(instance.kind).clone(),
            None => words.styles.clone(),
        },
        LayerStylePage::Styles => words.styles.clone(),
    }
}
