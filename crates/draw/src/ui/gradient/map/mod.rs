//! [`GradientMapEditor`]: the Gradient Map adjustment: the preset picker, the [`GradientEditor`] stop bar with colour
//! stops only, Reverse and Dither.
//!
//! It lives here rather than with the other adjustment editors in craft-imaging because it picks from the palette's
//! [`GradientGroup`] presets, and a family crate depends on no other family crate but craft-color-ui.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{EditEvent, IconId, Mixed};
use craft_ui::buttons::{Button, IconButton};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Pattern, Props as _, Remember as _, Show as _, ShowContainer as _, Trigger, clicked};
use craft_ui::display::{Divider, Shade, Text};
use craft_ui::form::Field;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::patterns::presets::{PickerField, PresetFns, PresetListStyle, PresetPicker, PresetRow, PresetSource, PresetState, PresetView};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::TypeRole;
use craft_ui::{patterns::presets::ThumbInfo, primitives::ContentPainterCx};
use egui::{Rect, Response, Ui};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

use craft_color_ui::ui::gradient::{
    ColorStop, GradientEditor, GradientRamp, GradientStops, Sampler, StopColor, StopRows, StopRules, default_sampler,
};
use serde::{Deserialize, Serialize};

use super::{GradientGroup, GradientItem, GradientRef, palette::item_of};

const MAX_STOPS: usize = 64;
const MIN_STOPS: usize = 2;

/// Keep the picked item's semantic identity, not its position in a mutable library. The library has no stable IDs:
/// identical full items are ambiguous, and a removed item must not fall back to a different colour alias.
#[derive(Clone, Default)]
enum PickedPreset {
    #[default]
    Never,
    Picked(GradientItem),
    Invalidated,
}

impl PickedPreset {
    fn resolve(&mut self, presets: &[GradientGroup]) -> Option<GradientRef> {
        let resolved = {
            let Self::Picked(picked) = &*self else { return None };
            let mut matches = presets.iter().enumerate().flat_map(|(group, items)| {
                items.items.iter().enumerate().filter_map(move |(item, candidate)| (candidate == picked).then_some(GradientRef::Item { group, item }))
            });
            match (matches.next(), matches.next()) {
                (Some(key), None) => Some(key),
                _ => None,
            }
        };
        // Losing uniqueness permanently ends this explicit pick. Library changes cannot restore
        // authority to mutate/export it; only a fresh explicit user pick can do that.
        if resolved.is_none() {
            *self = Self::Invalidated;
        }
        resolved
    }
}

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
    /// The opt-in Gradient Map preset toolbar and menu. Separate from the original editor word set so existing
    /// hosts can keep constructing and overriding `GradientMapWords` with its original field surface.
    #[non_exhaustive]
    pub struct GradientMapPresetWords {
        /// The picker toolbar's menu.
        preset_options: "gradientMap.presetOptions" = "Gradient preset options";
        /// Save the current map as a preset.
        new_preset: "gradientMap.newPreset" = "New Gradient Preset…";
        /// Rename the selected preset.
        rename_preset: "gradientMap.renamePreset" = "Rename Gradient…";
        /// Delete the selected preset.
        delete_preset: "gradientMap.deletePreset" = "Delete Gradient…";
        /// Names without thumbnail slots.
        text_only: "gradientMap.textOnly" = "Text Only";
        /// Small thumbnails in a grid.
        small_thumbnail: "gradientMap.smallThumbnail" = "Small Thumbnail";
        /// Large thumbnails in a grid.
        large_thumbnail: "gradientMap.largeThumbnail" = "Large Thumbnail";
        /// Small thumbnails beside names.
        small_list: "gradientMap.smallList" = "Small List";
        /// Large thumbnails beside names.
        large_list: "gradientMap.largeList" = "Large List";
        /// Append the host's built-in library.
        append_defaults: "gradientMap.appendDefaults" = "Append Default Gradients…";
        /// Import a gradient preset file through the host.
        import_menu: "gradientMap.importMenu" = "Import Gradients…";
        /// Export the selected preset through the host.
        export_selected: "gradientMap.exportSelected" = "Export Selected Gradients…";
    }
}

/// A library action requested by the opt-in Gradient Map picker. The host owns the library and its dialogs.
/// A request changes neither the gradient map nor the preset library by itself.
/// References address this pass's library. A host that delays an action for a dialog must capture the item's identity
/// and revalidate it before applying the result; positions alone do not survive library edits.
/// The editor identifies a picked item by its complete value, requiring a unique match. Without stable host IDs, an
/// exact full-value replacement is indistinguishable from the original item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GradientMapPresetAction {
    /// Save the current map's colour stops as a new preset.
    New,
    /// Rename this library preset.
    Rename(GradientRef),
    /// Delete this library preset.
    Delete(GradientRef),
    /// Append the host's default gradients, retaining the current library.
    AppendDefaults,
    /// Export this library preset. The host chooses and authorizes its destination.
    Export(GradientRef),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PickerView {
    TextOnly,
    #[default]
    SmallThumbnail,
    LargeThumbnail,
    SmallList,
    LargeList,
}

impl PickerView {
    // Use the existing preset browser's small and large zoom steps; the theme still sizes its pictures and rows.
    fn settings(self) -> (PresetView, PresetListStyle, f64) {
        match self {
            Self::TextOnly => (PresetView::List, PresetListStyle::TextOnly, 0.6),
            Self::SmallThumbnail => (PresetView::Grid, PresetListStyle::Zoom, 0.6),
            Self::LargeThumbnail => (PresetView::Grid, PresetListStyle::Zoom, 1.5),
            Self::SmallList => (PresetView::List, PresetListStyle::Zoom, 0.6),
            Self::LargeList => (PresetView::List, PresetListStyle::Zoom, 1.5),
        }
    }
}

#[derive(Clone, Default)]
struct PickerSettings {
    browser: PresetState<GradientRef>,
    view: PickerView,
}

struct PickerControls {
    view: Cell<PickerView>,
    action: RefCell<Option<GradientMapPresetAction>>,
    import: Cell<bool>,
}

fn picker_tools(ui: &mut Ui, words: &GradientMapPresetWords, selected: Option<GradientRef>, controls: &PickerControls) {
    Row::new().show(ui, |ui, _| {
        let add = IconButton::new(IconSpec::svg(IconId::new("plus"))).label(words.new_preset.clone()).tooltip(words.new_preset.clone()).show(ui);
        if clicked(&add) {
            *controls.action.borrow_mut() = Some(GradientMapPresetAction::New);
        }
        let gear = IconButton::new(IconSpec::svg(IconId::new("settings"))).label(words.preset_options.clone()).show(ui);
        let _ = Menu::new(words.preset_options.clone()).opened_by(&gear, Trigger::Click).show(ui, |ui, _| {
            if MenuItem::new(words.new_preset.clone()).show(ui).ran {
                *controls.action.borrow_mut() = Some(GradientMapPresetAction::New);
            }
            Divider::horizontal().show(ui);
            if MenuItem::new(words.rename_preset.clone()).enabled(selected.is_some()).show(ui).ran {
                *controls.action.borrow_mut() = selected.map(GradientMapPresetAction::Rename);
            }
            if MenuItem::new(words.delete_preset.clone()).enabled(selected.is_some()).show(ui).ran {
                *controls.action.borrow_mut() = selected.map(GradientMapPresetAction::Delete);
            }
            Divider::horizontal().show(ui);
            for (view, label) in [
                (PickerView::TextOnly, &words.text_only),
                (PickerView::SmallThumbnail, &words.small_thumbnail),
                (PickerView::LargeThumbnail, &words.large_thumbnail),
                (PickerView::SmallList, &words.small_list),
                (PickerView::LargeList, &words.large_list),
            ] {
                if MenuItem::new(label.clone()).radio_mark(view == controls.view.get()).keep_open(true).show(ui).ran {
                    controls.view.set(view);
                }
            }
            Divider::horizontal().show(ui);
            if MenuItem::new(words.append_defaults.clone()).show(ui).ran {
                *controls.action.borrow_mut() = Some(GradientMapPresetAction::AppendDefaults);
            }
            if MenuItem::new(words.import_menu.clone()).show(ui).ran {
                controls.import.set(true);
            }
            if MenuItem::new(words.export_selected.clone()).enabled(selected.is_some()).show(ui).ran {
                *controls.action.borrow_mut() = selected.map(GradientMapPresetAction::Export);
            }
        });
    });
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
    /// A library action from the opt-in preset menu or its New button. The host handles it.
    pub preset_action: Option<GradientMapPresetAction>,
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
    /// Show preset library actions and five display modes in the picker's toolbar. Off by default;
    /// only hosts that handle `GradientMapOutput::preset_action` opt in.
    #[prop]
    preset_menu: bool,
}

impl<'a> GradientMapEditor<'a> {
    /// An editor named `label` of `value`.
    pub fn new(label: impl Into<Label>, value: &'a GradientMap) -> Self {
        GradientMapEditor { label: label.into(), value, presets: &[], sampler: None, preset_menu: false }
    }

    /// Shows the editor across the available width.
    pub fn show(self, ui: &mut Ui) -> GradientMapOutput {
        let words = Env::of(ui).words::<GradientMapWords>();
        let preset_words = Env::of(ui).words::<GradientMapPresetWords>();
        let base = self.value.clone();
        let label: Arc<str> = Arc::from(words.gradient_map.as_str());
        let set = |after: GradientMap| EditEvent::set(Mixed::Same(base.clone()), after, Arc::clone(&label), None);
        let mut event = None;
        let mut color_requested = None;
        let mut import = false;
        let mut preset_action = None;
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
            let picked_preset = cx.keep::<PickedPreset>();
            let preferred = picked_preset.resolve(self.presets).filter(matches);
            let explicitly_picked = !matches!(picked_preset, PickedPreset::Never);
            let mut items =
                self.presets.iter().enumerate().flat_map(|(group, g)| (0..g.items.len()).map(move |item| GradientRef::Item { group, item }));
            // Colour equality can name the displayed ramp, but cannot authorize a library mutation or export.
            let current = if self.preset_menu && explicitly_picked { preferred } else { preferred.or_else(|| items.find(matches)) };
            let mut settings = cx.keep::<PickerSettings>().clone();
            let controls = PickerControls { view: Cell::new(settings.view), action: RefCell::new(None), import: Cell::new(false) };
            let (view, list_style, zoom) = settings.view.settings();
            if self.preset_menu {
                settings.browser.zoom = zoom;
            }
            let picked = Field::new(preset_label.clone())
                .show(ui, |ui, _| {
                    let state = if self.preset_menu { Bind::bound(&mut settings.browser) } else { Bind::kept() };
                    let picker = PresetPicker::new(preset_label.clone(), Bind::given(current), &source, state)
                        .field(PickerField::Name)
                        .placeholder(custom.clone());
                    let picker = if self.preset_menu {
                        picker.toolbar(true).view(view).list_style(list_style).tools(|ui| picker_tools(ui, &preset_words, preferred, &controls))
                    } else {
                        picker
                    };
                    picker.show(ui).picked
                })
                .inner
                .flatten();
            settings.view = controls.view.get();
            *cx.keep::<PickerSettings>() = settings;
            preset_action = controls.action.take();
            import |= controls.import.get();
            if let Some(key) = picked
                && let Some(colors) = preset_colors(self.presets, key)
            {
                if let Some(item) = item_of(self.presets, key) {
                    *cx.keep::<PickedPreset>() = PickedPreset::Picked(item.clone());
                }
                event = Some(set(GradientMap { stops: GradientStops::new(colors.collect()), ..base.clone() }));
            }
            if !self.preset_menu && clicked(&Button::new(import_label.clone()).show(ui)) {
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
        GradientMapOutput { response: shown.output, event, color_requested, import, preset_action }
    }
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
