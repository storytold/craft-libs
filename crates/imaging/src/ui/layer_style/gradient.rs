//! `GradientField`: a gradient thumbnail whose arrow opens the gradient presets in folders, with a gear menu and a
//! New button; a click on the thumbnail asks the host for its Gradient Editor.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use craft_behavior::{EditEvents, IconId, Mixed};
use craft_color_ui::gradient::{ColorStop, GradientStops, StopRows, default_sampler};
use craft_color_ui::ui::gradient::GradientRamp;
use craft_ui::buttons::IconButton;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, EditResponse, NoValue, Outcome, Pattern, Props as _, Remember as _, Show as _, ShowContainer as _, Trigger, clicked};
use craft_ui::display::Divider;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::ThumbAspect;
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::patterns::presets::{
    CellShape, PickerField, PresetEvent, PresetFns, PresetListStyle, PresetPicker, PresetRow, PresetSource, PresetState, PresetView,
};
use craft_ui::primitives::{ContentPainterCx, FacePaint, IconSpec};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::memory::SaveKey;
use egui::{Rect, Response, Ui};

craft_ui::words! {
    /// The words of the gradient field: its popup's buttons and gear menu.
    #[non_exhaustive]
    pub struct GradientFieldWords {
        /// The gear button's accessible name and tooltip.
        options: "layerStyle.gradientOptions" = "Gradient options";
        /// The "+" button's accessible name and tooltip.
        new_button: "layerStyle.gradientNewButton" = "New gradient preset";
        edit: "layerStyle.gradientEdit" = "Edit Gradient…";
        new_preset: "layerStyle.gradientNewPreset" = "New Gradient Preset…";
        rename: "layerStyle.gradientRename" = "Rename Gradient…";
        delete: "layerStyle.gradientDelete" = "Delete Gradient…";
        text_only: "layerStyle.gradientTextOnly" = "Text Only";
        small_thumbnail: "layerStyle.gradientSmallThumbnail" = "Small Thumbnail";
        large_thumbnail: "layerStyle.gradientLargeThumbnail" = "Large Thumbnail";
        small_list: "layerStyle.gradientSmallList" = "Small List";
        large_list: "layerStyle.gradientLargeList" = "Large List";
        append_defaults: "layerStyle.gradientAppendDefaults" = "Append Default Gradients…";
        import: "layerStyle.gradientImport" = "Import Gradients…";
        export: "layerStyle.gradientExport" = "Export Selected Gradients…";
    }
}

/// The popup's thumbnails at the small sizes (Small Thumbnail, Small List), as a factor of the large ones.
const SMALL: f64 = 0.6;
/// The popup's thumbnails at the large sizes.
const LARGE: f64 = 1.0;

/// A folder of gradient presets. A folder with an empty name lists its presets at the top level, with no folder row.
#[derive(Clone, Debug, PartialEq, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub struct GradientPresetGroup {
    /// The folder's name.
    pub name: String,
    /// The presets in the folder: name and stops, with the colours resolved (foreground and background baked in).
    pub presets: Vec<(String, GradientStops)>,
}

impl GradientPresetGroup {
    /// A folder called `name` holding `presets`.
    pub fn new(name: impl Into<String>, presets: Vec<(String, GradientStops)>) -> Self {
        Self { name: name.into(), presets }
    }
}

/// A row of the gradient popup: a folder, or a preset of a folder, by their places in the groups the field shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum GradientKey {
    /// The folder at this place.
    Group(usize),
    /// A preset.
    #[non_exhaustive]
    Preset {
        /// The folder's place.
        group: usize,
        /// The preset's place in the folder.
        index: usize,
    },
}

impl GradientKey {
    /// Preset `index` of folder `group`.
    pub fn preset(group: usize, index: usize) -> Self {
        GradientKey::Preset { group, index }
    }
}

/// How the gradient popup shows its presets: the gear menu's view entries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GradientView {
    /// The names alone.
    TextOnly,
    /// A grid of small thumbnails.
    SmallThumbnail,
    /// A grid of large thumbnails.
    #[default]
    LargeThumbnail,
    /// Rows with a small thumbnail and the name.
    SmallList,
    /// Rows with a large thumbnail and the name.
    LargeList,
}

impl GradientView {
    /// The entries in the gear menu's order.
    const ALL: [GradientView; 5] =
        [GradientView::TextOnly, GradientView::SmallThumbnail, GradientView::LargeThumbnail, GradientView::SmallList, GradientView::LargeList];

    fn label(self, words: &GradientFieldWords) -> &Label {
        match self {
            GradientView::TextOnly => &words.text_only,
            GradientView::SmallThumbnail => &words.small_thumbnail,
            GradientView::LargeThumbnail => &words.large_thumbnail,
            GradientView::SmallList => &words.small_list,
            GradientView::LargeList => &words.large_list,
        }
    }

    /// The browser's view, list style and thumbnail zoom.
    fn browser(self) -> (PresetView, PresetListStyle, f64) {
        match self {
            GradientView::TextOnly => (PresetView::List, PresetListStyle::TextOnly, LARGE),
            GradientView::SmallThumbnail => (PresetView::Grid, PresetListStyle::Zoom, SMALL),
            GradientView::LargeThumbnail => (PresetView::Grid, PresetListStyle::Zoom, LARGE),
            GradientView::SmallList => (PresetView::List, PresetListStyle::Zoom, SMALL),
            GradientView::LargeList => (PresetView::List, PresetListStyle::Zoom, LARGE),
        }
    }
}

/// What the gradient field's gear menu and New button ask of the host. The view entries are the field's own.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum GradientAction {
    /// New Gradient Preset… or the New button: save these stops as a preset.
    New(GradientStops),
    /// Rename the preset.
    Rename(GradientKey),
    /// Delete the preset.
    Delete(GradientKey),
    /// Add the default gradients to the presets.
    AppendDefaults,
    /// Add the gradients of a file to the presets.
    Import,
    /// Save the preset to a file.
    Export(GradientKey),
}

/// A request to open the Gradient Editor on a gradient: `key` names what the gradient belongs to (the field).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct GradientRequest {
    /// What the gradient belongs to.
    pub key: String,
    /// The gradient to edit.
    pub stops: GradientStops,
}

impl GradientRequest {
    /// A request to edit `stops`, which belong to `key`.
    #[must_use]
    pub fn new(key: impl Into<String>, stops: GradientStops) -> Self {
        Self { key: key.into(), stops }
    }
}

/// What [`GradientField::show`] returns.
#[derive(Debug)]
#[must_use = "the app applies the field's edits and requests"]
#[non_exhaustive]
pub struct GradientFieldOutput {
    /// The gradient picked from the presets.
    pub edit: EditResponse<GradientStops>,
    /// The Reverse check box's edit.
    pub reverse: EditEvents<Option<bool>>,
    /// The thumbnail was clicked: the field asks for the Gradient Editor.
    pub edit_gradient: Option<GradientRequest>,
    /// The gear menu or the New button asks for an action.
    pub action: Option<GradientAction>,
}

impl Outcome for GradientFieldOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.edit.response
    }
}

/// A row of the popup by what it holds, not by its place: a folder by its name and which of the folders of that name it
/// is, a preset by its folder, its name and stops, and which of the presets alike it is. An id outlives a change of
/// the groups around it, so a folder's open state, the pick and the row menu's target follow their row to its new
/// place, and a row that takes another's place is not taken for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui::contract::MemoProps)]
enum RowId {
    Folder(u64),
    Preset(u64),
}

/// The popup's view, kept per field while the app runs.
#[derive(Clone, Default)]
struct Kept {
    view: GradientView,
    browser: PresetState<RowId>,
    /// The preset last picked, which names the gradient while its stops are still the field's: of two presets with
    /// the same stops, the one picked.
    picked: Option<RowId>,
    /// The rows' ids and places last pass, to tell a renamed preset from one that went.
    places: Vec<(RowId, GradientKey)>,
}

fn hashed(parts: impl std::hash::Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

/// Each folder's and preset's id with its place, in row order. A folder with no name is listed too, though it has
/// no row of its own.
fn row_places(groups: &[GradientPresetGroup]) -> Vec<(RowId, GradientKey)> {
    let mut places = Vec::new();
    let mut folders: HashMap<&str, usize> = HashMap::new();
    for (group, g) in groups.iter().enumerate() {
        let folder = folders.entry(g.name.as_str()).or_default();
        let nth_folder = *folder;
        *folder += 1;
        places.push((RowId::Folder(hashed((&g.name, nth_folder))), GradientKey::Group(group)));
        let mut alike: HashMap<(&str, String), usize> = HashMap::new();
        for (index, (name, stops)) in g.presets.iter().enumerate() {
            let look = format!("{stops:?}");
            let nth = alike.entry((name.as_str(), look.clone())).or_default();
            let id = hashed((&g.name, nth_folder, name, &look, *nth));
            *nth += 1;
            places.push((RowId::Preset(id), GradientKey::preset(group, index)));
        }
    }
    places
}

/// The place of the row `id` names in `places`.
fn place_of(places: &[(RowId, GradientKey)], id: RowId) -> Option<GradientKey> {
    places.iter().find(|(row, _)| *row == id).map(|(_, key)| *key)
}

/// The id of the row at `key` in `places`.
fn id_at(places: &[(RowId, GradientKey)], key: GradientKey) -> Option<RowId> {
    places.iter().find(|(_, at)| *at == key).map(|(row, _)| *row)
}

/// A gradient to show for a mixed binding: black to white.
fn mixed_stops() -> GradientStops {
    GradientStops::new(vec![ColorStop::new(0.0, craft_theme::Srgba::BLACK), ColorStop::new(1.0, craft_theme::Srgba::WHITE)])
}

/// The stops of the preset `key` names.
fn stops_of(groups: &[GradientPresetGroup], key: GradientKey) -> Option<&GradientStops> {
    match key {
        GradientKey::Preset { group, index } => groups.get(group)?.presets.get(index).map(|(_, stops)| stops),
        GradientKey::Group(_) => None,
    }
}

/// The first preset whose stops are `stops`.
fn matching(groups: &[GradientPresetGroup], stops: &GradientStops) -> Option<GradientKey> {
    groups.iter().enumerate().find_map(|(group, g)| g.presets.iter().position(|(_, p)| p == stops).map(|index| GradientKey::preset(group, index)))
}

/// What the gradient popup's rows are built from.
#[derive(craft_ui::contract::MemoProps)]
struct GradientInputs<'a> {
    groups: &'a [GradientPresetGroup],
}

/// The rows of the popup: each named folder, then its presets inside it; the presets of a folder with no name at the
/// top level.
fn gradient_rows(inputs: &GradientInputs<'_>, _: &Env) -> Vec<PresetRow<RowId>> {
    let groups = inputs.groups;
    let mut rows = Vec::new();
    for (id, key) in row_places(groups) {
        match key {
            GradientKey::Group(group) => {
                if let Some(g) = groups.get(group).filter(|g| !g.name.is_empty()) {
                    rows.push(PresetRow::group(id, g.name.clone(), 0));
                }
            }
            GradientKey::Preset { group, index } => {
                let Some(g) = groups.get(group) else { continue };
                let Some((name, stops)) = g.presets.get(index) else { continue };
                let depth = usize::from(!g.name.is_empty());
                rows.push(PresetRow::item(id, name.clone(), depth).preview_face(chip_aspect(), ramp_face(stops)));
            }
        }
    }
    rows
}

fn chip_aspect() -> ThumbAspect {
    let (wide, high) = GradientRamp::CHIP_ASPECT;
    ThumbAspect::new(wide, high)
}

/// A thumbnail of `stops`: the ramp as a chip.
fn ramp_face(stops: &GradientStops) -> FacePaint {
    let mut key = DefaultHasher::new();
    format!("{stops:?}").hash(&mut key);
    let colors = GradientRamp::colors(stops, &default_sampler(StopRows::Split));
    FacePaint::new(key.finish(), move |painter: &ContentPainterCx<'_>, rect: Rect| {
        let (radius, edge) = GradientRamp::chip_look(&painter.style_cx());
        GradientRamp::paint_chip(painter, rect, radius, &colors, edge);
    })
}

/// A gradient field: a thumbnail of the gradient that asks for the Gradient Editor, the arrow beside it that opens the
/// presets, and, with [`reverse`](GradientField::reverse), a check box after them.
///
/// - The popup lists the presets in their folders, which open and close. A click on a preset applies it and the popup
///   stays open; a double click or Enter applies it and closes; Escape closes and keeps the pick. The popup's edges
///   resize it.
/// - At the end of the popup's toolbar, a gear button opens its menu: Edit Gradient… (the keyboard's way to the editor,
///   like a click on the thumbnail); New Gradient Preset…; Rename Gradient… and Delete
///   Gradient…; the views Text Only, Small Thumbnail, Large Thumbnail, Small List, Large List; Append Default
///   Gradients…, Import Gradients…, Export Selected Gradients…. The views change the popup; the other entries, and the
///   "+" button after the gear, are reported as a [`GradientAction`] (Edit Gradient… as `edit_gradient`). Rename, Delete and Export need the gradient to
///   be one of the presets; a mixed binding is none. Of two presets with the same stops they name the one picked, also
///   after the host renames it.
/// - The thumbnail shows the gradient whether it is a preset or not.
#[must_use = "show the field with `show`"]
#[derive(Pattern)]
pub struct GradientField<'a> {
    label: Label,
    stops: Bind<'a, GradientStops>,
    groups: &'a [GradientPresetGroup],
    reverse: Option<(Label, Bind<'a, Option<bool>>)>,
}

impl<'a> GradientField<'a> {
    /// A field named `label` over `stops`, offering the presets of `groups`.
    pub fn new(label: impl Into<Label>, stops: Bind<'a, GradientStops>, groups: &'a [GradientPresetGroup]) -> Self {
        Self { label: label.into(), stops, groups, reverse: None }
    }

    /// Shows a check box named `label` over `reverse` after the arrow; `None` in the binding hides it.
    pub fn reverse(mut self, label: impl Into<Label>, reverse: Bind<'a, Option<bool>>) -> Self {
        self.reverse = Some((label.into(), reverse));
        self
    }

    /// Shows the field and returns this pass's edit and requests.
    pub fn show(self, ui: &mut Ui) -> GradientFieldOutput {
        let Self { label, mut stops, groups, mut reverse } = self;
        let words = Env::of(ui).words::<GradientFieldWords>();
        // The row menu offers what reaches the host: Delete of a preset. A rename in place and Move to have no
        // `GradientAction`; the gear menu's Rename Gradient… asks the host.
        let fns = PresetFns::new(gradient_rows).can_rename(|_, _| false).can_move(|_, _| false).can_delete(|_, key| matches!(key, RowId::Preset(_)));
        let source = PresetSource::new(GradientInputs { groups }, fns);
        let mut result: Option<GradientFieldOutput> = None;
        let shown = Stack::new().label(label.clone()).show(ui, |ui, root| {
            // The gradient the binding holds; a mixed binding holds none, and only shows black to white.
            let bound = stops.reborrow().read(root).and_then(|held| held.same().cloned());
            let held = bound.clone().unwrap_or_else(mixed_stops);
            let mut kept = root.memory::<Kept>().clone();
            let places = row_places(groups);
            let preset = |id: RowId| place_of(&places, id).and_then(|key| stops_of(groups, key));
            // A pick whose row is gone was renamed when a row new this pass sits at its last place: follow it there.
            let renamed =
                |id: RowId| place_of(&kept.places, id).and_then(|at| id_at(&places, at)).filter(|&now| place_of(&kept.places, now).is_none());
            let picked_id = kept.picked.map(|id| if place_of(&places, id).is_some() { id } else { renamed(id).unwrap_or(id) });
            // The pick, wherever it is now, while the field holds its stops; else the first preset that has them. A mixed
            // binding names no preset.
            let mut key = bound.as_ref().and_then(|bound| {
                picked_id.filter(|&id| preset(id) == Some(bound)).or_else(|| matching(groups, bound).and_then(|at| id_at(&places, at)))
            });
            let current = key.and_then(|id| place_of(&places, id));
            let action = RefCell::new(None);
            let view = Cell::new(kept.view);
            let mut edit_gradient = None;
            let edit_asked = Cell::new(false);
            let mut reverse_events = EditEvents::new();
            let mut picked = None;
            Row::new().show(ui, |ui, root| {
                let (browser_view, list_style, zoom) = kept.view.browser();
                kept.browser.zoom = zoom;
                let tools = |ui: &mut Ui| {
                    let icon = |name: &'static str| IconSpec::svg(IconId::new(name));
                    let gear = IconButton::new(icon("settings")).label(words.options.clone()).tooltip(words.options.clone()).show(ui);
                    let _ = Menu::new(words.options.clone()).opened_by(&gear, Trigger::Click).show(ui, |ui, _| {
                        let ask = |asked: GradientAction| *action.borrow_mut() = Some(asked);
                        if MenuItem::new(words.edit.clone()).show(ui).ran {
                            edit_asked.set(true);
                        }
                        Divider::horizontal().show(ui);
                        if MenuItem::new(words.new_preset.clone()).show(ui).ran {
                            ask(GradientAction::New(held.clone()));
                        }
                        Divider::horizontal().show(ui);
                        let on_preset = |row: MenuItem<'static>| row.enabled(current.is_some());
                        if on_preset(MenuItem::new(words.rename.clone())).show(ui).ran
                            && let Some(key) = current
                        {
                            ask(GradientAction::Rename(key));
                        }
                        if on_preset(MenuItem::new(words.delete.clone())).show(ui).ran
                            && let Some(key) = current
                        {
                            ask(GradientAction::Delete(key));
                        }
                        Divider::horizontal().show(ui);
                        for each in GradientView::ALL {
                            if MenuItem::new(each.label(&words).clone()).radio_mark(view.get() == each).show(ui).ran {
                                view.set(each);
                            }
                        }
                        Divider::horizontal().show(ui);
                        if MenuItem::new(words.append_defaults.clone()).show(ui).ran {
                            ask(GradientAction::AppendDefaults);
                        }
                        if MenuItem::new(words.import.clone()).show(ui).ran {
                            ask(GradientAction::Import);
                        }
                        if on_preset(MenuItem::new(words.export.clone())).show(ui).ran
                            && let Some(key) = current
                        {
                            ask(GradientAction::Export(key));
                        }
                    });
                    let new = IconButton::new(icon("plus")).label(words.new_button.clone()).tooltip(words.new_button.clone()).show(ui);
                    if clicked(&new) {
                        *action.borrow_mut() = Some(GradientAction::New(held.clone()));
                    }
                };
                let picker = PresetPicker::new(label.clone(), Bind::bound(&mut key), &source, Bind::bound(&mut kept.browser))
                    .field(PickerField::Thumbnail)
                    .cell_shape(CellShape::ratio(GradientRamp::CHIP_ASPECT.0, GradientRamp::CHIP_ASPECT.1))
                    .face_thumb(ramp_face(&held))
                    .view(browser_view)
                    .list_style(list_style)
                    .toolbar(true)
                    .search(false)
                    .tools(tools)
                    .keep_open()
                    .resizable(SaveKey::new("craft_imaging.layer_style.gradient_presets"))
                    .edit_face()
                    .show(ui);
                for event in &picker.events {
                    if let PresetEvent::Delete(id @ RowId::Preset(_)) = event
                        && let Some(key) = place_of(&places, *id)
                    {
                        *action.borrow_mut() = Some(GradientAction::Delete(key));
                    }
                }
                if picker.edit_requested || edit_asked.get() {
                    edit_gradient = Some(GradientRequest::new(label.as_str(), held.clone()));
                }
                picked = Some(picker.edit);
                // A mixed binding shows the dash; only `None` (no Reverse to show) hides the box.
                let shown = reverse.as_mut().and_then(|(name, bind)| match bind.reborrow().read(root) {
                    Some(Mixed::Same(Some(on))) => Some((name, bind, Mixed::Same(on))),
                    Some(Mixed::Mixed) => Some((name, bind, Mixed::Mixed)),
                    Some(Mixed::Same(None)) | None => None,
                });
                if let Some((name, bind, mut value)) = shown {
                    let check = Checkbox::new(Bind::bound_mixed(&mut value)).label(name.clone()).show(ui);
                    reverse_events = check.events.map(Some);
                    for event in &reverse_events {
                        bind.reborrow().write(root, event);
                    }
                }
            });
            kept.view = view.get();
            kept.picked = key;
            kept.places = places.clone();
            *root.memory::<Kept>() = kept;
            let from_key = |key: Option<RowId>| key.and_then(preset).cloned().unwrap_or_else(|| held.clone());
            let edit = picked.map(|edit| edit.map(from_key));
            if let Some(edit) = edit {
                for event in &edit.events {
                    stops.reborrow().write(root, event);
                }
                result = Some(GradientFieldOutput { edit, reverse: reverse_events, edit_gradient, action: action.into_inner() });
            }
        });
        result.unwrap_or_else(|| GradientFieldOutput {
            edit: EditResponse::lifted(shown.output, EditEvents::new(), None),
            reverse: EditEvents::new(),
            edit_gradient: None,
            action: None,
        })
    }
}
