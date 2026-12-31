//! `BrushesPanel`: the Brushes panel, a Size field over a preset browser.

use std::hash::Hash;

use craft_behavior::{EditEvents, IconId, Selection};
use craft_ui::buttons::IconButton;
use craft_ui::contract::{Bind, EditResponse, MemoProps, Outcome, Props as _, SelectMode, Show as _, ShowContainer as _, clicked};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::patterns::presets::{PresetBrowser, PresetEvent, PresetFooterEvent, PresetFooterOptions, PresetReorder, PresetSource, PresetState};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::drag::DropZone;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::sections::FooterAction;
use craft_ui::text::RangeAlert;
use craft_ui::tile_grid::TileZoom;
use craft_ui::value_drag::SliderScale;
use egui::{Id, Response, Ui};

use super::picker::BrushPick;
use super::settings::BrushPickerSettings;
use super::words::BrushPresetWords;
use crate::ui::brush_settings::BrushSizeField;

/// How far one key press changes the thumbnail scale.
const SCALE_STEP: f64 = 0.05;

/// The thumbnail zoom range of the brush lists: the picker and the panel share it.
pub(super) const BRUSH_THUMBS: TileZoom =
    TileZoom::bounded(*BrushPickerSettings::SCALE_RANGE.start() as f64, *BrushPickerSettings::SCALE_RANGE.end() as f64, SCALE_STEP, 1.0);

/// The Brushes panel: a Size field over a [`PresetBrowser`] of the brush presets, with Import as the footer's one
/// action.
///
/// The selection starts at the preset the host names ([`selected`](Self::selected)) and is the panel's own: Ctrl or Cmd
/// clicks and Shift clicks select several presets and load none. Delete reports each selected preset; on a group, the
/// Delete keys and the row menu's Delete Group report that group alone.
#[must_use = "show the panel with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
#[pattern(probe(BrushesPanel<'static, u32>))]
pub struct BrushesPanel<'a, K: Clone + Eq + Hash + Send + Sync + MemoProps + 'static> {
    label: Label,
    /// The id of the panel's preset browser, which `PresetBrowser::rekey_selection` names; one of its own when none is
    /// given.
    #[prop]
    browser_id: Option<Id>,
    source: &'a PresetSource<'a, K>,
    state: Bind<'a, PresetState<K>>,
    diameter: Bind<'a, f64>,
    max_size: f64,
    /// Whether the host's current tool has a size. Only the Size row is disabled and cleared;
    /// preset browsing and search remain available.
    #[prop]
    size_available: bool,
    /// How the Size slider's track spreads the sizes ([`BrushSizeField::scale`]); a log track without it.
    #[prop]
    size_scale: Option<SliderScale>,
    /// The selected preset, which the host keeps.
    #[prop]
    selected: Option<K>,
    /// Lets a click select a group (off by default), which the panel then outlines in place of the preset. The change
    /// comes as [`PresetEvent::Selection`] in [`BrushPick::List`]; the host's `selected` stays the preset. In the grid
    /// the click still opens or closes the group too.
    #[prop]
    select_groups: bool,
    /// Where files dropped on the panel go.
    #[prop]
    drop_zone: Option<DropZone>,
    /// Shows the footer's Import action.
    #[prop]
    import: bool,
    /// Shows a Brush Settings button right of the Size field; a click picks [`BrushPick::OpenSettings`].
    #[prop]
    settings: bool,
    /// Whether the footer's New can be clicked (on by default): off while the host's current tool has no brush preset.
    #[prop]
    new_available: bool,
    /// Delete and Backspace delete the selected preset or group (on by default). Off, the keys go on to the app; the
    /// row menu's Delete still deletes.
    #[prop]
    delete_keys: bool,
    /// A double click on a preset's or a group's name renames it in place (off by default).
    #[prop]
    label_double_click_rename: bool,
}

/// What [`BrushesPanel::show`] returns.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the panel's edits and picks"]
pub struct BrushesPanelOutput<K> {
    /// The panel.
    pub response: Response,
    /// The Size field's edit.
    pub diameter: EditResponse<f64>,
    /// A size typed outside 1 to the maximum and clamped, in the pass it committed. The host shows the range alert.
    pub size_out_of_range: Option<RangeAlert>,
    /// Enter committed Size text that is not a number, in that pass; the size stays. The host may say so.
    pub size_rejected: bool,
    /// The picks, in the order they happened.
    pub picks: Vec<BrushPick<K>>,
}

impl<K> Outcome for BrushesPanelOutput<K> {
    type Value = craft_ui::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + MemoProps + 'static> BrushesPanel<'a, K> {
    /// A panel named `label` over the presets of `source`, with its view in `state` and the brush
    /// size in `diameter` up to `max_size`.
    pub fn new(
        label: impl Into<Label>,
        source: &'a PresetSource<'a, K>,
        state: Bind<'a, PresetState<K>>,
        diameter: Bind<'a, f64>,
        max_size: f64,
    ) -> Self {
        BrushesPanel {
            label: label.into(),
            browser_id: None,
            source,
            state,
            diameter,
            max_size,
            selected: None,
            select_groups: false,
            drop_zone: None,
            import: false,
            size_available: true,
            size_scale: None,
            delete_keys: true,
            label_double_click_rename: false,
            settings: false,
            new_available: true,
        }
    }

    /// Shows the panel.
    pub fn show(self, ui: &mut Ui) -> BrushesPanelOutput<K> {
        let BrushesPanel {
            label,
            browser_id,
            source,
            mut state,
            mut diameter,
            max_size,
            selected,
            select_groups,
            drop_zone,
            import,
            delete_keys,
            label_double_click_rename,
            settings,
            new_available,
            size_available,
            size_scale,
        } = self;
        let words = Env::of(ui).words::<BrushPresetWords>();
        let shown = Stack::new().label(label.clone()).fill().show(ui, |ui, _| {
            let mut picks = Vec::new();
            let mut size_row = |ui: &mut Ui| {
                let mut field = BrushSizeField::new(words.size.clone(), diameter.reborrowed(), max_size).available(size_available);
                if let Some(scale) = size_scale {
                    field = field.scale(scale);
                }
                field.show(ui)
            };
            let size = if settings {
                let mut size = None;
                let _ = Row::new().fill_width().show(ui, |ui, _| {
                    size = Some(size_row(ui));
                    let button = IconButton::new(IconSpec::svg(IconId::new("adjustments")))
                        .label(words.settings.clone())
                        .tooltip(words.settings.clone())
                        .show(ui);
                    if clicked(&button) {
                        picks.push(BrushPick::OpenSettings);
                    }
                });
                size
            } else {
                Some(size_row(ui))
            };
            let mut footer = PresetFooterOptions::new().new_group(false).can_create(new_available);
            if import {
                footer = footer.action(FooterAction::new(IconId::new("folder_open"), words.menu_import.clone()));
            }
            let mut browser = PresetBrowser::new(label.clone(), state.reborrowed(), source)
                .toolbar(true)
                .group_search(true)
                .view_selection(true)
                .select(SelectMode::Multi)
                // Select All with the panel focused stays the app's (a document's pixels).
                .select_all(false)
                .select_groups(select_groups)
                .toggle_picked_groups(true)
                .reorder(PresetReorder::items_and_groups())
                .thumb_range(BRUSH_THUMBS)
                .delete_keys(delete_keys)
                .label_double_click_rename(label_double_click_rename)
                .footer(footer)
                .row_menu_needs_row(true);
            if let Some(id) = browser_id {
                browser = browser.browser_id(id);
            }
            if let Some(key) = selected.clone() {
                browser = browser.selection(Bind::given(Selection::single(key)));
            }
            if let Some(zone) = drop_zone {
                browser = browser.drop_zone(zone);
            }
            let listed = browser.show(ui);
            picks.extend(picks_of(listed.events));
            (size, picks)
        });
        let response = shown.output;
        let (size, picks) = shown.inner.unwrap_or_default();
        let (diameter, size_out_of_range, size_rejected) = match size {
            Some(size) => (size.edit, size.out_of_range, size.rejected),
            None => (EditResponse::lifted(response.clone(), EditEvents::new(), None), None, false),
        };
        BrushesPanelOutput { response, diameter, size_out_of_range, size_rejected, picks }
    }
}

/// Maps the browser's events to picks: `Select` and `Activate` to their picks, the footer's New to
/// `NewPreset`, the footer's one custom action to `Import`, every other event to `List`.
pub(super) fn picks_of<K>(events: Vec<PresetEvent<K>>) -> Vec<BrushPick<K>> {
    events
        .into_iter()
        .map(|event| match event {
            PresetEvent::Select { key, .. } => BrushPick::Select(key),
            PresetEvent::Activate { key, .. } => BrushPick::Activate(key),
            PresetEvent::Footer(PresetFooterEvent::New) => BrushPick::NewPreset,
            PresetEvent::Footer(PresetFooterEvent::Custom { index: 0, .. }) => BrushPick::Import,
            other => BrushPick::List(other),
        })
        .collect()
}
