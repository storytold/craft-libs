//! Stories of `LayersPanel`: a tree with groups, masks and effects; no active layer; a filtered
//! tree; extra columns; effects and Smart Filters open; filtered by Artboard and by Group, which keep each group open or
//! closed; header-less stacks, the empty mask slot, the solo marks, rename on the whole name column and no footer.

use craft_ui::contract::{Entry, Show as _, Tracked};
use craft_ui::list::ToggleCell;
use craft_ui::menu::MenuRow;
use craft_ui::runtime::env::Label;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

use super::{EyeAlt, LayerColumn, LayerRowLook, LayersEvent, LayersFooter, LayersOutput, LayersPanel, RenameOn, TrailingFit};
use crate::ui::filter::{FilterBy, LayerFilter};
use crate::ui::mock::FakeLayers;
use crate::ui::tree::{LayerInfo, LayerPart, LayerRowKey, LayerSelection};
use craft_behavior::{IconId, SelectionChange};
use craft_ui::display::Icon;
use craft_ui::primitives::IconSpec;

/// The sample tree with the masked layer active and its mask targeted.
fn selected() -> FakeLayers {
    let mut tree = FakeLayers::sample();
    tree.selection = LayerSelection::new(vec![3], Some(3), LayerPart::LayerMask);
    tree
}

/// The panel's output with the readout of its latest event, kept in the story's data across passes.
fn with_readout(data: &mut StoryData, shown: LayersOutput<u32>) -> StoryOutput {
    let last = data.note("last", None::<String>);
    if let Some(event) = shown.events.last() {
        *last = Some(format!("{event:?}"));
    }
    let readout = last.as_ref().map_or_else(|| "No event yet".to_owned(), |event| format!("Last event: {event}"));
    StoryOutput::from(shown).readout(readout)
}

#[story(LayersPanel<'static, FakeLayers>, covers = [Default], drive = Drive::Never)]
fn layers_panel_tree(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = selected();
    // PhotoCraft's Hide Layers key, which the app hands the panel.
    let hide_layers = craft_keymap::Chord::new(craft_keymap::Mods::CMD, craft_keymap::Key::Comma);
    let shown = LayersPanel::new(&Tracked::new(tree)).visibility_key(hide_layers).show(ui);
    with_readout(data, shown)
}

/// TextureCraft's row marks: the accent bar down the selected rows' start edge and the accent chip behind each shown
/// layer's eye, both from the theme's accent.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_selection_edge_and_eye_fill(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = selected();
    let env = craft_ui::runtime::env::Env::of(ui);
    let (edge, chip) = (super::row::paint_color(env.tokens.color.accent.border), super::row::paint_color(env.tokens.color.accent.soft));
    let shown = LayersPanel::new(&Tracked::new(tree))
        .selected_edge(craft_ui::style::DataColor::new(edge))
        .eye_fill(craft_ui::style::DataColor::new(chip))
        .show(ui);
    with_readout(data, shown)
}

#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_no_active_layer(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = FakeLayers::sample();
    let shown = LayersPanel::new(&Tracked::new(tree)).show(ui);
    with_readout(data, shown)
}

#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_filtered(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = selected();
    let (filter, filter_at) = data.value_at("filter", LayerFilter { by: FilterBy::Name, name: String::from("o"), ..LayerFilter::default() });
    let shown = LayersPanel::new(&Tracked::new(tree)).filter(filter_at.bind(filter)).show(ui);
    with_readout(data, shown)
}

/// Illustrator's target circle after each row's indicators: filled while the layer is shown.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_target_cell(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = selected();
    // Illustrator targets layers only: an effects or Smart Filter row has no circle.
    let target = |row: &LayerRowKey<u32>, info: &LayerInfo| {
        row.is_layer().then(|| Icon::new(IconSpec::svg(IconId::new(if info.visible { "target" } else { "circle" }))))
    };
    let shown = LayersPanel::new(&Tracked::new(tree)).trailing(target, |_, _| {}).show(ui);
    with_readout(data, shown)
}

#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_extra_columns(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = selected();
    let shown = LayersPanel::new(&Tracked::new(tree)).lock_column(true).show(ui);
    with_readout(data, shown)
}

/// VectorCraft's rows: each row's colour as a stripe (heavy on layers), the current sublayer's corner mark, the eye's
/// Preview, Outline and Template glyphs, an italic label and a solid and a dashed underline, rows with no thumbnail, two
/// guides and a spine with no eye or lock.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_color_bar(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = FakeLayers::row_looks();
    let shown = LayersPanel::new(&Tracked::new(tree)).row_look(LayerRowLook::ColorBar).lock_column(true).show(ui);
    with_readout(data, shown)
}

/// An app's own rows: a target at the end of each layer's row, the word "Hidden" after a hidden layer's name, and an empty
/// cell for an unlocked layer in the lock column.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_app_rows(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut tree = selected();
    for layer in tree.layers.iter_mut().skip(1).step_by(2) {
        layer.info.visible = false;
    }
    let panel = Tracked::new(tree);
    let shown = LayersPanel::new(&panel)
        .lock_column(true)
        .row(|at, row| {
            let row = row.change_toggle(LayerColumn::Lock.key(), ToggleCell::empty_off);
            let row = if at.info.visible { row } else { row.detail("Hidden") };
            row.trailing_field(Icon::new(IconSpec::svg(IconId::new("target"))), |_| {})
        })
        .show(ui);
    with_readout(data, shown)
}

/// The looks of the lock column: a filled lock for Lock All, an outlined one for a partial lock and a dimmed one for an
/// inherited lock, with no second lock at the row's end, so the host's cells line up. A hidden layer's eye cell is blank.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_lock_column(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = FakeLayers::locks();
    let target = |row: &LayerRowKey<u32>, _: &LayerInfo| row.is_layer().then(|| Icon::new(IconSpec::svg(IconId::new("target"))));
    let panel = Tracked::new(tree);
    let shown =
        LayersPanel::new(&panel).row_look(LayerRowLook::ColorBar).lock_column(true).hidden_eye_box(false).trailing(target, |_, _| {}).show(ui);
    with_readout(data, shown)
}

/// The host's own footer in the panel's footer slot, in place of the panel's buttons.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_host_footer(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = selected();
    let footer = |ui: &mut Ui| {
        let _ = Icon::new(IconSpec::svg(IconId::new("folder"))).show(ui);
    };
    let shown = LayersPanel::new(&Tracked::new(tree)).footer(LayersFooter::Host(Box::new(footer))).show(ui);
    with_readout(data, shown)
}

/// No footer region: the rows reach the panel's bottom edge.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_footer_off(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = selected();
    let shown = LayersPanel::new(&Tracked::new(tree)).footer(LayersFooter::Off).show(ui);
    with_readout(data, shown)
}

/// TextureCraft's stacks: "Rust"'s effect stack and its mask's stack listed under it with no header row, each opened
/// from the disclosure badge on its thumbnail, each item with its picture and its remove part, and the layers' detail
/// lines. The host's cell on each layer row drops before the name gets narrower than its least width.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_headless_stacks(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut tree = FakeLayers::stacks();
    // The host's open stacks, by layer. The mock keeps one flag for all of a layer's groups.
    let open = data
        .note("open", None::<Vec<u32>>)
        .get_or_insert_with(|| tree.layers.iter().filter(|layer| layer.effects_open).map(|layer| layer.id).collect())
        .clone();
    for layer in &mut tree.layers {
        layer.effects_open = open.contains(&layer.id);
    }
    let cell = |row: &LayerRowKey<u32>, _: &LayerInfo| row.is_layer().then(|| Icon::new(IconSpec::svg(IconId::new("target"))));
    let shown = LayersPanel::new(&Tracked::new(tree.clone())).trailing(cell, |_, _| {}).trailing_fit(TrailingFit::DropsFirst).show(ui);
    // A click, key or Expand/Collapse on a badged thumbnail selects with its part; the host opens or closes its stack.
    for event in &shown.events {
        let LayersEvent::Select(select) = event else { continue };
        let (SelectionChange::Set(layers), Some(part)) = (&select.change, select.part) else { continue };
        let Some(&layer) = layers.last() else { continue };
        let badged = tree.layers.iter().any(|held| held.id == layer && held.info.stack_thumbs.iter().any(|(shown, _)| *shown == part));
        if badged {
            let open = data.note("open", None::<Vec<u32>>).get_or_insert_with(Vec::new);
            match open.iter().position(|id| *id == layer) {
                Some(at) => {
                    open.remove(at);
                }
                None => open.push(layer),
            }
            ui.ctx().request_repaint();
        }
    }
    with_readout(data, shown)
}

/// The empty add-mask well after "Paint"'s thumbnail: a click on it opens the row menu at the mask, hung under the
/// well, and selects nothing.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_mask_slot(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut tree = FakeLayers::stacks();
    tree.selection = LayerSelection::new(vec![3], Some(3), LayerPart::Pixels);
    let menu = |_: &super::MenuTarget<u32>| {
        vec![Entry::new(String::from("add_mask"), "Add Mask").into(), Entry::new(String::from("add_black_mask"), "Add Black Mask").into()]
    };
    let shown = LayersPanel::new(&Tracked::new(tree)).row_menu(menu).show(ui);
    with_readout(data, shown)
}

/// The solo marks: "Scratches" soloed, its row outlined and its eye in the warning tone, and "Rust"'s mask the view,
/// its thumbnail outlined. Alt and Alt+Shift on an eye are the host's (`EyeAlt::Host`): the readout shows the cell click.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_solo_marks(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = FakeLayers::stacks();
    let shown = LayersPanel::new(&Tracked::new(tree)).eye_alt(EyeAlt::Host).show(ui);
    with_readout(data, shown)
}

/// A double click anywhere on a row's name column opens its name for editing (`RenameOn::Column`), not only on the
/// painted name.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_rename_on_column(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = FakeLayers::stacks();
    let shown = LayersPanel::new(&Tracked::new(tree)).rename_on(RenameOn::Column).show(ui);
    with_readout(data, shown)
}

/// The host's row menu with a submenu among its rows, before the panel's Label Color submenu.
// PLAN: LayersPanel has no way to open a row menu from a button; the menu opens on a right-click on a row.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_row_submenu(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = selected();
    let menu = |_: &super::MenuTarget<u32>| {
        vec![
            Entry::new(String::from("rename"), "Rename Layer…").into(),
            MenuRow::Submenu(
                Label::from("Arrange"),
                vec![Entry::new(String::from("front"), "Bring to Front").into(), Entry::new(String::from("back"), "Send to Back").into()],
            ),
        ]
    };
    let shown = LayersPanel::new(&Tracked::new(tree)).row_menu(menu).show(ui);
    with_readout(data, shown)
}

/// The row kinds PhotoCraft adds: a compact artboard heading, a frame with its content thumbnail, a smart object's badge,
/// Smart Filter rows with their Blending Options buttons and one of them selected on its own, an artboard with a mask.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_row_kinds(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = FakeLayers::row_kinds();
    let shown = LayersPanel::new(&Tracked::new(tree)).show(ui);
    with_readout(data, shown)
}

/// A frame selected as a whole: the target line goes round its frame cell.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_frame_selected(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut tree = FakeLayers::row_kinds();
    tree.selection = LayerSelection::new(vec![2], Some(2), LayerPart::Pixels);
    let shown = LayersPanel::new(&Tracked::new(tree)).show(ui);
    with_readout(data, shown)
}

/// The sample tree with every layer's effects and Smart Filters open: each header's eye one step in from its layer,
/// each item's one step further, the eye column empty beside them, and no divider until the next layer.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_effects_open(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut tree = selected();
    for layer in &mut tree.layers {
        layer.effects_open = layer.effects.is_some() || layer.smart_filters.is_some();
    }
    let shown = LayersPanel::new(&Tracked::new(tree)).show(ui);
    with_readout(data, shown)
}

/// The artboard that holds the selected "Oak", with its contents.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_by_artboard(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = FakeLayers::boards();
    let (filter, filter_at) = data.value_at("filter", LayerFilter { by: FilterBy::Artboard, ..LayerFilter::default() });
    let shown = LayersPanel::new(&Tracked::new(tree)).filter(filter_at.bind(filter)).show(ui);
    with_readout(data, shown)
}

/// Every group with its contents; the closed groups stay closed.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_by_group(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = FakeLayers::fifty();
    let (filter, filter_at) = data.value_at("filter", LayerFilter { by: FilterBy::Group, ..LayerFilter::default() });
    let shown = LayersPanel::new(&Tracked::new(tree)).filter(filter_at.bind(filter)).show(ui);
    with_readout(data, shown)
}
