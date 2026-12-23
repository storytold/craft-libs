//! `LayersPanel` rows the app reads back: the hovered layer, a Smart Filter row selected on its own, its Blending
//! Options button, a frame's masks after its content thumbnail: linked and dragged by their own index, a header-less
//! mask-effects group, sub-rows selected and dragged together, and the glyph before a blend label.

use craft_behavior::{EditEvent, IconId, Mixed, SelectionChange};
use craft_layers::testing;
use craft_layers::ui::mock::{FakeLayers, sub_row};
use craft_layers::ui::options::LayersSettings;
use craft_layers::ui::panel::{ActivateOn, LayerDrop, LayersEvent, LayersPanel, MaskMove};
use craft_layers::ui::tree::{
    BlendIcon, LayerInfo, LayerKind, LayerPart, LayerProperties, LayerRowKey, LayerSelection, LayerTree, MaskInfo, SubRow, SubRowGroup, SubRows,
};
use craft_ui::contract::{Entry, PlainData, Tracked};
use craft_ui::list::{ThumbPoints, ThumbSize};
use craft_ui::style::DataColor;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Color32, Key, Modifiers, Pos2, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The panel's room: wide enough for a row's parts and inside the 800 by 600 screen of a fixture.
const PANEL: Vec2 = Vec2::new(420.0, 560.0);

/// The smart object of [`tree`].
const SMART: u32 = 2;

/// The app around the panel: the tree it shows, what it reported, the layer it last called hovered and the row it asks
/// the panel to rename, kept until the panel takes the request. With `stacks`, the app edits a stack ([`apply_stack`]) and
/// the rows take Delete.
struct App {
    tree: Tracked<FakeLayers>,
    events: Vec<LayersEvent<u32>>,
    hovered: Option<u32>,
    rename: Option<LayerRowKey<u32>>,
    stacks: bool,
}

type Shared = Rc<RefCell<App>>;

/// A type layer, a smart object with two Smart Filters shown, each with its Blending Options button, and the
/// Background.
fn tree() -> FakeLayers {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Title", LayerKind::Text), false);
    let mut smart = LayerInfo::new("Smart Object", LayerKind::SmartObject);
    smart.has_smart_filters = true;
    let id = tree.add(None, smart, false);
    let layer = tree.layer_mut(id);
    layer.effects_open = true;
    let filter = |label: &str| {
        let mut row = sub_row(label);
        row.options = true;
        row
    };
    let mut filters = SubRows::new(SubRow::new("Smart Filters"), vec![filter("Gaussian Blur"), filter("Sharpen")]);
    filters.reorderable = true;
    layer.smart_filters = Some(filters);
    tree.add(None, LayerInfo::new("Background", LayerKind::Pixel), false);
    tree.selection = LayerSelection::new(vec![1], Some(1), LayerPart::Pixels);
    tree
}

/// Applies a selection change as an app that keeps a selected sub-row does.
fn apply(tree: &mut FakeLayers, event: &LayersEvent<u32>) {
    if let LayersEvent::Select(select) = event
        && let SelectionChange::Set(layers) = &select.change
    {
        tree.selection = LayerSelection::new(layers.clone(), layers.last().copied(), select.part.unwrap_or(LayerPart::Pixels));
        tree.selection.sub_row = select.row.clone();
    }
}

/// Applies events as an app that edits a stack of mask effects does: it leads its selected items from the one clicked and
/// lists those an extending pick adds beside it, and the selection stays on the same items when they move.
fn apply_stack(tree: &mut FakeLayers, event: &LayersEvent<u32>) {
    if let LayersEvent::Select(select) = event
        && select.mods.shift
        && let (Some(LayerRowKey::MaskEffects(layer, Some(from))), Some(LayerRowKey::MaskEffects(_, Some(to)))) =
            (&tree.selection.sub_row, &select.row)
    {
        let (layer, from, to) = (*layer, *from, *to);
        let added = (from.min(to)..=from.max(to)).filter(|&at| at != from);
        tree.selection.sub_rows = added.map(|at| LayerRowKey::MaskEffects(layer, Some(at))).collect();
        return;
    }
    let LayersEvent::Drop(EditEvent::Set { after: LayerDrop::SubRows(mv), .. }) = event else { return apply(tree, event) };
    let items = &mut tree.layer_mut(mv.layer).mask_effects.as_mut().expect("the mask's effects").items;
    // The items' old places, in their new order.
    let mut order: Vec<usize> = (0..items.len()).filter(|at| !mv.rows.contains(at)).collect();
    order.splice(mv.to..mv.to, mv.rows.iter().copied());
    *items = order.iter().map(|&at| items[at].clone()).collect();
    let selection = &mut tree.selection;
    for row in selection.sub_row.iter_mut().chain(&mut selection.sub_rows) {
        if let LayerRowKey::MaskEffects(_, Some(at)) = row {
            *at = order.iter().position(|old| old == at).expect("an item of the stack");
        }
    }
}

fn rig(tree: FakeLayers) -> (Fixture, Shared) {
    rig_with(tree, None, None)
}

/// The panel of [`rig`], with an optional host tint for the hovered and highlighted rows, and the panel's saved
/// `settings`, when given.
fn rig_with(tree: FakeLayers, tint: Option<DataColor>, settings: Option<LayersSettings>) -> (Fixture, Shared) {
    let app = Rc::new(RefCell::new(App { tree: Tracked::new(tree), events: Vec::new(), hovered: None, rename: None, stacks: false }));
    let shared = Rc::clone(&app);
    let mut fixture = Fixture::new(move |ui| {
        let mut app = shared.borrow_mut();
        let App { tree, events, hovered, rename, stacks } = &mut *app;
        let mut panel = LayersPanel::new(tree).deletable(*stacks);
        if let Some(row) = rename.clone() {
            panel = panel.start_rename(row);
        }
        if let Some(color) = tint {
            panel = panel.hover_tint(color);
        }
        if let Some(settings) = &settings {
            panel = panel.settings(settings);
        }
        let out = panel.show(ui);
        if out.requests_taken {
            *rename = None;
        }
        for event in &out.events {
            if *stacks {
                apply_stack(tree, event);
            } else {
                apply(tree, event);
            }
        }
        events.extend(out.events);
        *hovered = out.hovered;
    });
    fixture.room(PANEL);
    fixture.settle();
    (fixture, app)
}

fn take(app: &Shared) -> Vec<LayersEvent<u32>> {
    std::mem::take(&mut app.borrow_mut().events)
}

fn node(fixture: &Fixture, label: &str) -> Target {
    fixture.by_label(label).unwrap_or_else(|| panic!("no node named {label:?}"))
}

/// An eye sweep from a visible layer across a hidden one to another visible one, cancelled with Escape, puts each eye
/// back as it was: the sweep turns off only the eyes that were on, so the restore names those two and the hidden layer
/// it crossed gets no event at all.
#[trial]
fn an_escaped_sweep_restores_the_eyes_it_switched_and_leaves_the_rest() {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Title", LayerKind::Text), false);
    let mut hidden = LayerInfo::new("Background", LayerKind::Pixel);
    hidden.visible = false;
    tree.add(None, hidden, false);
    tree.add(None, LayerInfo::new("Shape", LayerKind::Pixel), false);
    let (mut fixture, app) = rig(tree);
    let (start, end) = (node(&fixture, "Visibility Title").center(), node(&fixture, "Visibility Shape").center());
    take(&app);
    fixture.frame(vec![pointer::moved(start)]);
    fixture.frame(vec![pointer::press(start)]);
    let mut events = Vec::new();
    for step in [0.25, 0.5, 0.75, 1.0] {
        fixture.frame(vec![pointer::moved(start + (end - start) * step)]);
        events.extend(take(&app));
    }
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    let cancelled = take(&app);
    let names = |events: &[LayersEvent<u32>], layer: u32| {
        events.iter().any(|event| matches!(event, LayersEvent::Toggle(toggle) if toggle.rows.iter().any(|row| *row.layer() == layer)))
    };
    assert!(!names(&events, 2) && !names(&cancelled, 2), "the hidden eye the sweep crossed is left as it is");
    let mut restored = Vec::new();
    for event in cancelled {
        if let LayersEvent::Toggle(toggle) = event
            && let EditEvent::Cancel { before: Some(Mixed::Same(before)), .. } = toggle.edit
        {
            restored.extend(toggle.rows.iter().map(|row| (*row.layer(), before)));
        }
    }
    restored.sort();
    assert_eq!(restored, [(1, true), (3, true)], "each switched eye goes back to visible");
}

/// The sub-rows the selections among `events` name.
fn picked_rows(events: &[LayersEvent<u32>]) -> Vec<Option<LayerRowKey<u32>>> {
    events.iter().filter_map(|event| if let LayersEvent::Select(select) = event { Some(select.row.clone()) } else { None }).collect()
}

/// The layer row under the pointer is reported as hovered; an effects or Smart Filter row and the room away from the rows
/// are not.
#[trial]
fn the_hovered_layer_row_is_reported_and_a_sub_row_is_not() {
    let (mut fixture, app) = rig(tree());
    let [title, smart, filter] = ["Title", "Smart Object", "Gaussian Blur"].map(|label| node(&fixture, label).center());
    let mut hovered = |at| {
        fixture.frame(vec![pointer::moved(at)]).idle(1);
        app.borrow().hovered
    };
    assert_eq!(hovered(title), Some(1), "over a layer row");
    assert_eq!(hovered(smart), Some(SMART), "over the next layer row");
    assert_eq!(hovered(filter), None, "over a Smart Filter row");
    fixture.frame(vec![pointer::gone()]).idle(1);
    assert_eq!(app.borrow().hovered, None, "with the pointer gone");
}

/// A click on a Smart Filter row selects its layer and names the row; once the app keeps that row selected it holds the
/// lead, so Down moves to the next filter. A click on a layer row names no sub-row.
#[trial]
fn a_smart_filter_row_is_selected_on_its_own_and_holds_the_lead() {
    let (mut fixture, app) = rig(tree());
    take(&app);
    fixture.click(&node(&fixture, "Gaussian Blur")).idle(2);
    let events = take(&app);
    assert!(
        events.iter().any(|event| matches!(event, LayersEvent::Select(select) if select.change == SelectionChange::Set(vec![SMART]))),
        "the click selects the smart object: {events:?}"
    );
    assert_eq!(picked_rows(&events), [Some(LayerRowKey::Filters(SMART, Some(0)))], "and names the filter row");
    fixture.key(Key::ArrowDown, Modifiers::NONE).idle(2);
    assert_eq!(picked_rows(&take(&app)), [Some(LayerRowKey::Filters(SMART, Some(1)))], "Down moves from the selected filter row");
    fixture.click(&node(&fixture, "Title")).idle(2);
    assert_eq!(picked_rows(&take(&app)), [None], "a layer row names no sub-row");
}

/// The Blending Options button of a Smart Filter row opens on a double click, not on one click, and leaves the selection.
#[trial]
fn the_blending_options_button_opens_on_a_double_click() {
    let (mut fixture, app) = rig(tree());
    let button = node(&fixture, "Blending Options (Gaussian Blur)").center();
    let options = |events: &[LayersEvent<u32>]| -> Vec<LayerRowKey<u32>> {
        events
            .iter()
            .filter_map(|event| match event {
                LayersEvent::Activate { row, on: ActivateOn::Options, .. } => Some(row.clone()),
                _ => None,
            })
            .collect()
    };
    take(&app);
    fixture.click_at(button).settle();
    let once = take(&app);
    assert!(options(&once).is_empty(), "one click opens nothing: {once:?}");
    fixture.click_at(button).settle();
    let twice = take(&app);
    assert_eq!(options(&twice), [LayerRowKey::Filters(SMART, Some(0))], "the double click opens the filter's options");
    assert!(!once.iter().chain(&twice).any(|event| matches!(event, LayersEvent::Select(_))), "the button leaves the selection");
}

/// A frame's masks come after its content thumbnail: the chain before its layer mask links that mask.
#[trial]
fn a_frames_mask_chain_links_the_mask_after_the_content() {
    let mut frame = LayerInfo::new("Frame 1", LayerKind::Frame);
    frame.masks.push(MaskInfo::new(LayerPart::LayerMask, true, true));
    let mut tree = FakeLayers::default();
    tree.add(None, frame, false);
    let (mut fixture, app) = rig(tree);
    take(&app);
    fixture.click(&node(&fixture, "Unlink layer mask of Frame 1")).idle(2);
    let links: Vec<_> = take(&app)
        .into_iter()
        .filter_map(|event| if let LayersEvent::MaskLink { layer, part, linked, .. } = event { Some((layer, part, linked)) } else { None })
        .collect();
    assert_eq!(links, [(1, LayerPart::LayerMask, false)]);
}

/// A mask without a link to its layer shows no chain before its thumbnail: nothing names a link to toggle.
#[trial]
fn a_mask_without_a_link_shows_no_chain() {
    let mut frame = LayerInfo::new("Frame 1", LayerKind::Frame);
    frame.masks.push(MaskInfo::new(LayerPart::LayerMask, true, true).without_link());
    let mut tree = FakeLayers::default();
    tree.add(None, frame, false);
    let (fixture, _app) = rig(tree);
    assert!(fixture.by_label("Frame 1").is_some(), "the row shows");
    assert!(
        fixture.by_label("Unlink layer mask of Frame 1").is_none() && fixture.by_label("Link layer mask of Frame 1").is_none(),
        "no chain names a link"
    );
}

/// A frame's layer mask thumbnail, after its content thumbnail, drags the mask: dropped on another layer it moves there.
#[trial]
fn a_frames_mask_thumbnail_drags_the_mask() {
    let mut frame = LayerInfo::new("Frame 1", LayerKind::Frame);
    frame.masks.push(MaskInfo::new(LayerPart::LayerMask, true, true));
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Title", LayerKind::Text), false);
    let id = tree.add(None, frame.clone(), false);
    let (mut fixture, app) = rig(tree);
    take(&app);
    let row = node(&fixture, "Frame 1").node.into();
    let from = testing::thumb_rect(fixture.ctx(), row, &frame, LayerPart::LayerMask).expect("the frame's layer mask thumbnail").center();
    let to = node(&fixture, "Title").center();
    fixture.drag_hold_at(from, to - from).release_at(to).idle(2);
    let moves: Vec<_> = take(&app)
        .into_iter()
        .filter_map(|event| match event {
            LayersEvent::Drop(EditEvent::Set { after: LayerDrop::Mask(mv), .. }) => Some(mv),
            _ => None,
        })
        .collect();
    assert_eq!(moves, [MaskMove::new(id, LayerPart::LayerMask, 1, false)]);
}

/// The Activate events on a thumbnail among `events`: the layer and the part.
fn thumb_activations(events: &[LayersEvent<u32>]) -> Vec<(LayerRowKey<u32>, LayerPart)> {
    events
        .iter()
        .filter_map(|event| match event {
            LayersEvent::Activate { row, on: ActivateOn::Thumbnail(part), .. } => Some((row.clone(), *part)),
            _ => None,
        })
        .collect()
}

/// A double click on a layer's thumbnail activates that thumbnail once; a single click only selects, and a double click on
/// the name activates no thumbnail.
#[trial]
fn a_double_click_on_a_thumbnail_activates_it_once() {
    let info = LayerInfo::new("Title", LayerKind::Text);
    let (mut fixture, app) = rig(tree());
    take(&app);
    let row = node(&fixture, "Title").node.into();
    let thumb = testing::thumb_rect(fixture.ctx(), row, &info, LayerPart::Pixels).expect("the layer's thumbnail").center();
    fixture.click_at(thumb).settle();
    let once = take(&app);
    assert!(thumb_activations(&once).is_empty(), "one click activates nothing: {once:?}");
    assert!(once.iter().any(|event| matches!(event, LayersEvent::Select(_))), "one click selects: {once:?}");
    fixture.click_at(thumb).settle();
    let twice = take(&app);
    assert_eq!(thumb_activations(&twice), [(LayerRowKey::Layer(1), LayerPart::Pixels)], "the double click: {twice:?}");
    assert!(
        !twice.iter().any(|event| matches!(event, LayersEvent::Activate { on: ActivateOn::Row, .. })),
        "the thumbnail is not also a row activation: {twice:?}"
    );
    let name = node(&fixture, "Smart Object").center();
    fixture.click_at(name).settle();
    fixture.click_at(name).settle();
    let named = take(&app);
    assert!(thumb_activations(&named).is_empty(), "a double click on the name is no thumbnail activation: {named:?}");
}

/// Whether a rename field is open in the panel.
fn renaming(fixture: &Fixture) -> bool {
    !fixture.by_role(craft_ui::runtime::access::Role::TEXT_INPUT).is_empty()
}

/// A double click on a layer's name opens its rename field; one on the empty part of the row after the name activates
/// the row instead (the app opens Layer Style there), as in the reference application.
#[trial]
fn a_double_click_renames_only_on_the_name_and_activates_the_row_elsewhere() {
    let (mut fixture, app) = rig(tree());
    take(&app);
    let row = node(&fixture, "Background").rect;
    let text = fixture.texts().iter().find(|run| run.text == "Background").map(|run| run.rect).expect("the layer's name is painted");
    let blank = egui::pos2((text.right() + row.right()) / 2.0, text.center().y);
    assert!(blank.x > text.right() + 20.0 && row.contains(blank), "room after the name: {text:?} in {row:?}");

    fixture.click_at(blank).settle();
    fixture.click_at(blank).settle();
    let events = take(&app);
    assert!(!renaming(&fixture), "no rename field after a double click beside the name");
    assert!(
        events.iter().any(|event| matches!(event, LayersEvent::Activate { row: LayerRowKey::Layer(3), on: ActivateOn::Row, .. })),
        "the double click beside the name activates the row: {events:?}"
    );

    fixture.click_at(text.center()).settle();
    fixture.click_at(text.center()).settle();
    let events = take(&app);
    assert!(renaming(&fixture), "a double click on the name opens its rename field");
    assert!(!events.iter().any(|event| matches!(event, LayersEvent::Activate { .. })), "and activates nothing: {events:?}");
}

/// In a row taller than the name's line (a large thumbnail size), a double click above the name, over its text,
/// activates the row: only the name's line renames.
#[trial]
fn a_double_click_above_the_name_in_a_tall_row_activates_the_row() {
    let mut settings = LayersSettings::default();
    settings.options.thumbnail_size = ThumbSize::Custom(ThumbPoints::new(72));
    let (mut fixture, app) = rig_with(tree(), None, Some(settings));
    take(&app);
    let row = node(&fixture, "Background").rect;
    let text = fixture.texts().iter().find(|run| run.text == "Background").map(|run| run.rect).expect("the layer's name is painted");
    let above = egui::pos2(text.center().x, row.top() + 2.0);
    assert!(text.top() > above.y + 20.0, "room above the name: {text:?} in {row:?}");

    fixture.click_at(above).settle();
    fixture.click_at(above).settle();
    let events = take(&app);
    assert!(!renaming(&fixture), "no rename field after a double click above the name");
    assert!(
        events.iter().any(|event| matches!(event, LayersEvent::Activate { row: LayerRowKey::Layer(3), on: ActivateOn::Row, .. })),
        "the double click above the name activates the row: {events:?}"
    );
}

/// A double click whose two clicks arrive in one frame, on a Smart Filter row of a smart object that is not active,
/// selects the row and then activates it, as two clicks in two frames do. No selection follows the activation: the app
/// opens the filter's editor on the selection the activation found.
#[trial]
fn a_double_click_in_one_frame_selects_a_smart_filter_row_and_activates_it() {
    let (mut fixture, app) = rig(tree());
    take(&app);
    let filter = node(&fixture, "Gaussian Blur").center();
    fixture.frame(vec![pointer::moved(filter)]).idle(1);
    fixture.frame(vec![pointer::press(filter), pointer::release(filter), pointer::press(filter), pointer::release(filter)]).settle();
    let row = LayerRowKey::Filters(SMART, Some(0));
    let events = take(&app);
    let selected = events.iter().position(|event| matches!(event, LayersEvent::Select(select) if select.row.as_ref() == Some(&row)));
    let activated = events.iter().position(|event| matches!(event, LayersEvent::Activate { row: on, on: ActivateOn::Row, .. } if *on == row));
    assert!(selected.is_some() && activated.is_some() && selected < activated, "selected, then activated: {events:?}");
    let last_select = events.iter().rposition(|event| matches!(event, LayersEvent::Select(_)));
    assert!(last_select < activated, "no selection after the activation: {events:?}");
}

/// The thumbnail parts the selections among `events` name.
fn picked_parts(events: &[LayersEvent<u32>]) -> Vec<Option<LayerPart>> {
    events.iter().filter_map(|event| if let LayersEvent::Select(select) = event { Some(select.part) } else { None }).collect()
}

/// A double click on the picture thumbnail of a fill layer with a mask, under the active layer, selects the layer on its
/// picture and activates the picture: no selection names no part, which would target the mask. The same holds when the
/// app has not taken the first click's selection by the second click, so the second click selects again, and for a
/// third click.
#[trial]
fn a_double_click_on_a_fill_thumbnail_selects_its_picture() {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Top", LayerKind::Pixel), false);
    let mut fill = LayerInfo::new("Color Fill 1", LayerKind::Fill);
    fill.masks.push(MaskInfo::new(LayerPart::LayerMask, true, true));
    let id = tree.add(None, fill.clone(), false);
    tree.selection = LayerSelection::new(vec![1], Some(1), LayerPart::Pixels);
    let (mut fixture, app) = rig(tree);
    take(&app);
    let row = node(&fixture, "Color Fill 1").node.into();
    let thumb = testing::thumb_rect(fixture.ctx(), row, &fill, LayerPart::Pixels).expect("the fill's picture thumbnail").center();
    fixture.click_at(thumb).settle();
    fixture.click_at(thumb).settle();
    let events = take(&app);
    assert!(!picked_parts(&events).is_empty(), "the double click selects the fill: {events:?}");
    assert!(picked_parts(&events).iter().all(|part| *part == Some(LayerPart::Pixels)), "on its picture: {events:?}");
    assert_eq!(thumb_activations(&events), [(LayerRowKey::Layer(id), LayerPart::Pixels)], "and activates the picture: {events:?}");

    app.borrow_mut().tree.selection = LayerSelection::new(vec![1], Some(1), LayerPart::Pixels);
    fixture.advance(1.0).idle(1);
    take(&app);
    fixture.click_at(thumb).settle();
    app.borrow_mut().tree.selection = LayerSelection::new(vec![1], Some(1), LayerPart::Pixels);
    fixture.click_at(thumb).settle();
    let events = take(&app);
    assert_eq!(picked_parts(&events), [Some(LayerPart::Pixels); 2], "each click selects the picture: {events:?}");
    assert_eq!(thumb_activations(&events), [(LayerRowKey::Layer(id), LayerPart::Pixels)], "and the double click activates it: {events:?}");

    app.borrow_mut().tree.selection = LayerSelection::new(vec![1], Some(1), LayerPart::Pixels);
    fixture.click_at(thumb).settle();
    let events = take(&app);
    assert_eq!(picked_parts(&events), [Some(LayerPart::Pixels)], "a third click selects the picture once: {events:?}");
    assert!(
        !events.iter().any(|event| matches!(event, LayersEvent::ThumbClick { .. } | LayersEvent::Activate { .. })),
        "and does nothing else: {events:?}"
    );
}

/// A Smart Filter row dragged onto another smart object's row moves the filter there, with the active layer changing to
/// the filter's smart object when the press selects its row. With the filter row selected beside its layer, a drag of
/// the layer's row carries the layer alone.
#[trial]
fn a_smart_filter_row_dragged_onto_another_smart_object_moves_there() {
    let mut tree = tree();
    let other = tree.add(None, LayerInfo::new("Other Smart Object", LayerKind::SmartObject), false);
    let (mut fixture, app) = rig(tree);
    take(&app);
    let from = node(&fixture, "Gaussian Blur").center();
    let onto = node(&fixture, "Other Smart Object").rect;
    let to = egui::pos2(onto.center().x, onto.bottom() - onto.height() / 4.0);
    fixture.drag_hold_at(from, to - from).release_at(to).idle(2);
    let events = take(&app);
    let transfers: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            LayersEvent::Drop(EditEvent::Set { after: LayerDrop::Transfer(t), .. }) => Some((t.rows.clone(), t.to, t.copy)),
            _ => None,
        })
        .collect();
    assert_eq!(transfers, [(vec![LayerRowKey::Filters(SMART, Some(0))], other, false)], "{events:?}");
    // The rig applies selections only, so the filter stays on its layer and its row stays selected for this drag.
    let from = node(&fixture, "Smart Object").center();
    fixture.drag_hold_at(from, to - from).release_at(to).idle(2);
    let events = take(&app);
    let moved: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            LayersEvent::Drop(EditEvent::Set { after: LayerDrop::Layers(mv), .. }) => Some(mv.layers.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(moved, [vec![SMART]], "{events:?}");
}

/// A host that keeps the trait's own rules: it answers only what every tree must.
#[derive(PlainData)]
struct DefaultRules(FakeLayers);

impl LayerTree for DefaultRules {
    type Id = u32;

    fn children(&self, parent: Option<&u32>) -> Vec<u32> {
        self.0.children(parent)
    }

    fn parent(&self, id: &u32) -> Option<u32> {
        self.0.parent(id)
    }

    fn is_open(&self, id: &u32) -> bool {
        self.0.is_open(id)
    }

    fn sub_rows_open(&self, id: &u32, group: SubRowGroup) -> bool {
        self.0.sub_rows_open(id, group)
    }

    fn info(&self, id: &u32) -> LayerInfo {
        self.0.info(id)
    }

    fn selection(&self) -> LayerSelection<u32> {
        self.0.selection()
    }

    fn sub_rows(&self, id: &u32, group: SubRowGroup) -> Option<SubRows> {
        self.0.sub_rows(id, group)
    }

    fn properties(&self) -> Option<LayerProperties> {
        self.0.properties()
    }

    fn blend_modes(&self, group: bool, current: &str) -> Vec<Entry<String>> {
        self.0.blend_modes(group, current)
    }
}

/// The Smart Filter transfers (rows, target, copy) a panel over `tree` reports when the Gaussian Blur row is dragged
/// to the row `onto` and released `share` of the way down it.
fn filter_transfers<T: LayerTree<Id = u32> + 'static>(tree: T, onto: &str, share: f32) -> Vec<(Vec<LayerRowKey<u32>>, u32, bool)> {
    let tree = Tracked::new(tree);
    let events: Rc<RefCell<Vec<LayersEvent<u32>>>> = Rc::default();
    let sink = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| sink.borrow_mut().extend(LayersPanel::new(&tree).show(ui).events));
    fixture.room(PANEL);
    fixture.settle();
    let from = node(&fixture, "Gaussian Blur").center();
    let row = node(&fixture, onto).rect;
    let to = egui::pos2(row.center().x, row.top() + row.height() * share);
    events.borrow_mut().clear();
    fixture.drag_hold_at(from, to - from).release_at(to).idle(2);
    events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            LayersEvent::Drop(EditEvent::Set { after: LayerDrop::Transfer(t), .. }) => Some((t.rows.clone(), t.to, t.copy)),
            _ => None,
        })
        .collect()
}

/// The transfers a drag of the "Gaussian Blur" Smart Filter row reports when released over the lower part of the row
/// named `onto`.
fn filter_transfers_onto(fixture: &mut Fixture, app: &Shared, onto: &str) -> Vec<(Vec<LayerRowKey<u32>>, u32, bool)> {
    take(app);
    let from = node(fixture, "Gaussian Blur").center();
    let onto = node(fixture, onto).rect;
    let to = egui::pos2(onto.center().x, onto.bottom() - onto.height() / 4.0);
    fixture.drag_hold_at(from, to - from).release_at(to).idle(2);
    take(app)
        .into_iter()
        .filter_map(|event| match event {
            LayersEvent::Drop(EditEvent::Set { after: LayerDrop::Transfer(t), .. }) => Some((t.rows, t.to, t.copy)),
            _ => None,
        })
        .collect()
}

/// A Smart Filter row dragged onto a pixel layer's row moves nothing by default (the trait's own rule), as only a
/// smart object takes Smart Filters; once the tree takes them on that layer (`LayerTree::accepts_filter_drop`, an app
/// that converts the layer on the drop), the same drag moves the filter there.
#[trial]
fn a_smart_filter_row_drops_on_a_pixel_layer_only_where_the_tree_takes_it() {
    let mut tree = tree();
    let photo = tree.add(None, LayerInfo::new("Photo", LayerKind::Pixel), false);
    let refused = filter_transfers(DefaultRules(tree.clone()), "Photo", 0.75);
    assert!(refused.is_empty(), "a pixel layer refuses by default: {refused:?}");
    tree.filter_targets.push(photo);
    let taken = filter_transfers(tree, "Photo", 0.75);
    assert_eq!(taken, [(vec![LayerRowKey::Filters(SMART, Some(0))], photo, false)], "a layer the tree takes");
}

/// A Smart Filter row released on the top half of its own smart object's row stays on that layer, even where the tree
/// takes Smart Filters on the layer above: that half means the gap above the row, which would hand the filter up.
#[trial]
fn a_smart_filter_row_released_on_its_own_layers_top_half_goes_nowhere_else() {
    let mut tree = tree();
    let title = 1;
    tree.filter_targets.push(title);
    let onto_title = filter_transfers(tree.clone(), "Title", 0.75);
    assert_eq!(onto_title, [(vec![LayerRowKey::Filters(SMART, Some(0))], title, false)], "the tree takes the layer above");
    let own = filter_transfers(tree, "Smart Object", 0.25);
    assert!(own.is_empty(), "released on its own layer's top half: {own:?}");
}

/// A Smart Filter row dropped onto a pixel layer moves there only when the tree says that layer takes Smart Filters,
/// as an app that converts the layer to a smart object on the drop does (photocraft#12991); by default a pixel layer
/// takes nothing.
#[trial]
fn a_smart_filter_row_drops_onto_a_pixel_layer_only_where_the_tree_takes_smart_filters() {
    let mut tree = tree();
    let plain = tree.add(None, LayerInfo::new("Plain", LayerKind::Pixel), false);
    {
        let (mut fixture, app) = rig(tree.clone());
        let transfers = filter_transfers_onto(&mut fixture, &app, "Plain");
        assert!(transfers.is_empty(), "a pixel layer takes no Smart Filters by default: {transfers:?}");
    }
    tree.takes_filters = vec![plain];
    let (mut fixture, app) = rig(tree);
    assert_eq!(
        filter_transfers_onto(&mut fixture, &app, "Plain"),
        [(vec![LayerRowKey::Filters(SMART, Some(0))], plain, false)],
        "a pixel layer the tree says takes Smart Filters takes the dragged row"
    );
}

/// A stacking key on a selected Smart Filter row, selected beside its layer, moves that filter within its stack.
#[trial]
fn a_stacking_key_on_a_selected_smart_filter_row_moves_the_filter() {
    let (mut fixture, app) = rig(tree());
    fixture.click(&node(&fixture, "Gaussian Blur")).idle(2);
    take(&app);
    fixture.key(Key::OpenBracket, Modifiers::COMMAND).idle(2);
    let events = take(&app);
    let moves: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            LayersEvent::Drop(EditEvent::Set { after: LayerDrop::SubRows(mv), .. }) => Some((mv.layer, mv.group, mv.from, mv.to)),
            _ => None,
        })
        .collect();
    assert_eq!(moves, [(SMART, SubRowGroup::SmartFilters, 0, 1)], "{events:?}");
}

/// `count` pixel layers above a closed group and a smart object with two Smart Filters shown, at a fixed revision;
/// returns the tree and the smart object.
fn long(count: usize) -> (FakeLayers, u32) {
    let mut tree = FakeLayers::flat(count);
    let group = tree.add(None, LayerInfo::new("Closed Group", LayerKind::Group), false);
    tree.add(Some(group), LayerInfo::new("Inside", LayerKind::Pixel), false);
    let mut smart = LayerInfo::new("Smart Object", LayerKind::SmartObject);
    smart.has_smart_filters = true;
    let id = tree.add(None, smart, false);
    let layer = tree.layer_mut(id);
    layer.effects_open = true;
    let mut filters = SubRows::new(SubRow::new("Smart Filters"), vec![sub_row("Gaussian Blur"), sub_row("Sharpen")]);
    filters.reorderable = true;
    layer.smart_filters = Some(filters);
    tree.selection = LayerSelection::new(vec![1], Some(1), LayerPart::Pixels);
    (tree, id)
}

/// FW15: a long layer list builds only the rows in view: a settled frame builds as many rows for 2,000 layers as
/// for 200, and an off-screen group or Smart Filter row lays out nothing.
/// Scrolled into view they show; a filter selected there stays selected after it scrolls away again.
#[trial]
fn a_long_layer_list_asks_only_for_the_rows_in_view() {
    let mut calls = Vec::new();
    for count in [200, 2_000] {
        let (tree, smart) = long(count);
        let (mut fixture, app) = rig(tree);
        fixture.frame(vec![]);
        calls.push(craft_ui::testing::row_builds(fixture.ctx()).iter().map(|(_, builds)| builds).sum::<u32>());
        for name in ["Closed Group", "Smart Object", "Gaussian Blur", "Sharpen"] {
            assert!(fixture.by_label(name).is_none(), "{count} layers: the off-screen row {name:?} lays out nothing");
        }

        let list = node(&fixture, "Layers").center();
        fixture.frame(vec![pointer::moved(list)]);
        // The list's extent grows as it measures the rows a wheel brings in, so the end takes a few wheels.
        for _ in 0..3 {
            fixture.frame(vec![pointer::wheel(-1.0e7)]).settle();
        }
        for name in ["Closed Group", "Smart Object", "Gaussian Blur", "Sharpen"] {
            assert!(fixture.by_label(name).is_some(), "{count} layers: scrolled to the bottom, {name:?} shows");
        }
        let blur = node(&fixture, "Gaussian Blur");
        fixture.click(&blur).settle();
        let selected = Some(LayerRowKey::Filters(smart, Some(0)));
        assert_eq!(app.borrow().tree.selection.sub_row, selected, "{count} layers: the filter is selected");
        take(&app);
        for _ in 0..3 {
            fixture.frame(vec![pointer::wheel(1.0e7)]).settle();
        }
        // The selected filter is the list's lead, which stays built out of view.
        let view = node(&fixture, "Layers").rect;
        let left = fixture.by_label("Gaussian Blur");
        assert!(left.is_none_or(|row| !row.rect.intersects(view)), "{count} layers: scrolled back to the top, the filter is out of view");
        assert!(take(&app).iter().all(|event| !matches!(event, LayersEvent::Select(_))), "{count} layers: scrolling selects nothing");
        assert_eq!(app.borrow().tree.selection.sub_row, selected, "{count} layers: the filter stays selected");
    }
    assert!(calls[0] > 0, "the rows in view are built");
    assert_eq!(calls[0], calls[1], "a settled frame builds as many rows for 2,000 layers as for 200");
}

/// "Rust" with its mask's effect stack open as a reorderable group with no header row, each item renamable and
/// removable, above "Base"; returns the tree and "Rust".
fn headless() -> (FakeLayers, u32) {
    let mut tree = FakeLayers::default();
    let id = tree.add(None, LayerInfo::new("Rust", LayerKind::Pixel), false);
    tree.add(None, LayerInfo::new("Base", LayerKind::Pixel), false);
    let item = |label: &str| {
        let mut row = sub_row(label);
        row.renamable = true;
        row.removable = true;
        row
    };
    let mut stack = SubRows::headless(vec![item("Edge Wear"), item("Noise"), item("Invert")]);
    stack.reorderable = true;
    let layer = tree.layer_mut(id);
    layer.effects_open = true;
    layer.mask_effects = Some(stack);
    tree.selection = LayerSelection::new(vec![id], Some(id), LayerPart::Pixels);
    (tree, id)
}

/// A mask-effects group with no header lists its items right under their layer, top first; a stacking key on a selected
/// item moves it within the group counted from its first item; the keyed rename request opens an item's rename field
/// and its commit names the item; and an item's remove part deletes that item though Delete is off for the rows.
#[trial]
fn a_headless_mask_effects_group_lists_its_items_reorders_top_first_and_renames_in_place() {
    let (tree, rust) = headless();
    let (mut fixture, app) = rig(tree);
    take(&app);
    let rows = ["Rust", "Edge Wear", "Noise", "Invert", "Base"].map(|label| node(&fixture, label).rect);
    assert!(rows.windows(2).all(|pair| pair[0].top() < pair[1].top()), "the items follow their layer top first: {rows:?}");
    assert!(rows[1].top() - rows[0].bottom() < rows[2].height() / 2.0, "no header row stands between the layer and its first item: {rows:?}");

    fixture.click(&node(&fixture, "Edge Wear")).idle(2);
    assert_eq!(picked_rows(&take(&app)), [Some(LayerRowKey::MaskEffects(rust, Some(0)))], "the click names the item");
    fixture.key(Key::OpenBracket, Modifiers::COMMAND).idle(2);
    let events = take(&app);
    let moves: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            LayersEvent::Drop(EditEvent::Set { after: LayerDrop::SubRows(mv), .. }) => Some((mv.layer, mv.group, mv.from, mv.to)),
            _ => None,
        })
        .collect();
    assert_eq!(moves, [(rust, SubRowGroup::MaskEffects, 0, 1)], "Send Backward moves the top item one down: {events:?}");

    app.borrow_mut().rename = Some(LayerRowKey::MaskEffects(rust, Some(1)));
    fixture.settle();
    fixture.type_text("Grain");
    fixture.settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let events = take(&app);
    let renames: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            LayersEvent::Rename { row, text, .. } => Some((row.clone(), text.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(renames, [(LayerRowKey::MaskEffects(rust, Some(1)), String::from("Grain"))], "the item renames in place: {events:?}");

    fixture.click(&node(&fixture, "Remove Invert")).idle(2);
    let events = take(&app);
    let deleted: Vec<_> = events.iter().filter_map(|event| if let LayersEvent::Delete(rows) = event { Some(rows.clone()) } else { None }).collect();
    assert_eq!(deleted, [vec![LayerRowKey::MaskEffects(rust, Some(2))]], "the remove part deletes its own item: {events:?}");
}

/// A sub-row move: the rows moved, top first, where the first of them lands, and whether they are copied.
type Moved = (Vec<usize>, usize, bool);

/// A drag: the leading and the other selected items, the row dragged, the row dropped on and how far down it, and the
/// move it makes.
type Case = (usize, &'static [usize], &'static str, &'static str, f32, Option<Moved>);

/// A selection event: its change, the sub-row it names, and whether Shift and Cmd are among its modifiers.
type Pick = (SelectionChange<u32>, Option<LayerRowKey<u32>>, bool, bool);

/// The sub-row moves among `events`.
fn moved_rows(events: &[LayersEvent<u32>]) -> Vec<Moved> {
    let moved = |event: &LayersEvent<u32>| match event {
        LayersEvent::Drop(EditEvent::Set { after: LayerDrop::SubRows(mv), .. }) => Some((mv.rows.clone(), mv.to, mv.copy)),
        _ => None,
    };
    events.iter().filter_map(moved).collect()
}

/// [`headless`] with several of its items selectable at once and the items `lead` and `others` selected.
fn several(lead: usize, others: &[usize]) -> (FakeLayers, u32) {
    let (mut tree, id) = headless();
    tree.layer_mut(id).mask_effects.as_mut().expect("the mask's effects").multi_select = true;
    tree.selection.sub_row = Some(LayerRowKey::MaskEffects(id, Some(lead)));
    tree.selection.sub_rows = others.iter().map(|at| LayerRowKey::MaskEffects(id, Some(*at))).collect();
    (tree, id)
}

/// Sub-rows selected together drag as one set, from any of them, and land next to each other at the slot counted
/// without them, also when they are dropped on one of themselves. A set that would stay as it is reports no move, and
/// a row outside the selection drags alone.
#[trial]
fn sub_rows_selected_together_drag_as_one_set() {
    let cases: [Case; 6] = [
        (0, &[2], "Edge Wear", "Noise", 0.8, Some((vec![0, 2], 1, false))),
        (0, &[2], "Invert", "Noise", 0.2, Some((vec![0, 2], 0, false))),
        (0, &[2], "Edge Wear", "Invert", 0.8, Some((vec![0, 2], 1, false))),
        (1, &[0], "Noise", "Edge Wear", 0.2, None),
        (1, &[0], "Noise", "Noise", 0.8, None),
        (0, &[1], "Invert", "Edge Wear", 0.2, Some((vec![2], 0, false))),
    ];
    for (lead, others, from, onto, down, expected) in cases {
        let (mut fixture, app) = rig(several(lead, others).0);
        let (start, target) = (node(&fixture, from).center(), node(&fixture, onto).rect);
        let end = Pos2::new(target.center().x, target.top() + target.height() * down);
        take(&app);
        fixture.drag_hold_at(start, end - start).release_at(end).idle(2);
        assert_eq!(moved_rows(&take(&app)), Vec::from_iter(expected), "{lead} and {others:?} selected, {from} dropped on {onto}");
    }

    // Alt copies every item of a group with no header row, which leaves none of its rows to mark the group's place: it
    // still starts after the layer's effects.
    let copy = (vec![0, 1, 2], 0, true);
    for (onto, down, expected) in [("Stroke", 0.2, None), ("Stroke", 0.8, Some(copy.clone())), ("Invert", 0.8, Some(copy))] {
        let (mut tree, rust) = several(0, &[1, 2]);
        tree.layer_mut(rust).effects = Some(SubRows::new(SubRow::new("Effects"), vec![sub_row("Stroke")]));
        let (mut fixture, app) = rig(tree);
        let (start, target) = (node(&fixture, "Edge Wear").center(), node(&fixture, onto).rect);
        let end = Pos2::new(target.center().x, target.top() + target.height() * down);
        take(&app);
        fixture.hold(Modifiers::ALT).drag_hold_at(start, end - start).release_at(end).idle(2);
        assert_eq!(moved_rows(&take(&app)), Vec::from_iter(expected), "Alt-drag of the whole stack onto {onto} at {down}");
    }
}

/// The rows each Delete among `events` names.
fn deleted_rows(events: &[LayersEvent<u32>]) -> Vec<Vec<LayerRowKey<u32>>> {
    events.iter().filter_map(|event| if let LayersEvent::Delete(rows) = event { Some(rows.clone()) } else { None }).collect()
}

/// Sub-row keys are positions, so once the app applies a move, the next stacking key or Delete still acts on the items
/// selected, not on the one now in the lead's old place: for a set and for a single item.
#[trial]
fn stacking_keys_and_delete_stay_on_the_items_they_moved() {
    let (tree, rust) = several(1, &[]);
    let (mut fixture, app) = rig(tree);
    app.borrow_mut().stacks = true;
    let item = |at| LayerRowKey::MaskEffects(rust, Some(at));
    // The app's `sub_row` stays on the clicked item, and a second Shift+Down still goes on from where the first one went.
    fixture.click(&node(&fixture, "Edge Wear")).idle(2);
    take(&app);
    for at in [1, 2] {
        fixture.key(Key::ArrowDown, Modifiers::SHIFT).idle(2);
        assert_eq!(picked_rows(&take(&app)), [Some(item(at))], "Shift+Down extends one item further");
    }

    fixture.click(&node(&fixture, "Noise")).idle(2);
    fixture.key(Key::ArrowUp, Modifiers::SHIFT).idle(2);
    take(&app);
    fixture.key(Key::OpenBracket, Modifiers::COMMAND).idle(2);
    assert_eq!(moved_rows(&take(&app)), [(vec![0, 1], 1, false)], "Send Backward moves both items one down");
    fixture.key(Key::OpenBracket, Modifiers::COMMAND).idle(2);
    assert!(moved_rows(&take(&app)).is_empty(), "the set is at the bottom, so nothing moves");
    fixture.key(Key::Delete, Modifiers::NONE).idle(2);
    assert_eq!(deleted_rows(&take(&app)), [vec![item(1), item(2)]], "Delete names both moved items");

    let (tree, _) = headless();
    let (mut fixture, app) = rig(tree);
    app.borrow_mut().stacks = true;
    fixture.click(&node(&fixture, "Edge Wear")).idle(2);
    take(&app);
    for expected in [(vec![0], 1, false), (vec![1], 2, false)] {
        fixture.key(Key::OpenBracket, Modifiers::COMMAND).idle(2);
        assert_eq!(moved_rows(&take(&app)), [expected], "Send Backward takes the same item further down");
    }
}

/// The lead also goes back to the app's selected item after a drag of another one, which leaves the selection alone,
/// and when the app changes its selection of items itself.
#[trial]
fn delete_names_the_selected_item_after_another_is_dragged_or_the_app_changes_the_selection() {
    let (tree, rust) = headless();
    let (mut fixture, app) = rig(tree);
    app.borrow_mut().stacks = true;
    let item = |at| LayerRowKey::MaskEffects(rust, Some(at));
    fixture.click(&node(&fixture, "Invert")).idle(2);
    let (start, target) = (node(&fixture, "Edge Wear").center(), node(&fixture, "Noise").rect);
    let end = Pos2::new(target.center().x, target.top() + target.height() * 0.8);
    take(&app);
    fixture.drag_hold_at(start, end - start).release_at(end).idle(2);
    assert_eq!(moved_rows(&take(&app)), [(vec![0], 1, false)], "the item that is not selected moves");
    fixture.key(Key::Delete, Modifiers::NONE).idle(2);
    assert_eq!(deleted_rows(&take(&app)), [vec![item(2)]], "Delete names the selected item");

    app.borrow_mut().tree.selection.sub_row = Some(item(0));
    fixture.settle();
    fixture.key(Key::Delete, Modifiers::NONE).idle(2);
    assert_eq!(deleted_rows(&take(&app)), [vec![item(0)]], "Delete names the item the app selected");

    // The app then moves the lead to another of its selected items, which stay the same two.
    app.borrow_mut().tree.selection.sub_rows = vec![item(2)];
    fixture.settle();
    app.borrow_mut().tree.selection.sub_row = Some(item(2));
    app.borrow_mut().tree.selection.sub_rows = vec![item(0)];
    fixture.settle();
    take(&app);
    fixture.key(Key::Enter, Modifiers::NONE).idle(2);
    let activated: Vec<_> =
        take(&app).iter().filter_map(|event| if let LayersEvent::Activate { row, .. } = event { Some(row.clone()) } else { None }).collect();
    assert_eq!(activated, [item(2)], "Enter activates the item that now leads");
}

/// In a group of which several items may be selected, a pick that extends or toggles, by the pointer or the keys, names
/// the item, its layer and how it picks; the stacking keys then move the items the app selected together. Without the
/// flag a toggling click still reports the layer alone.
#[trial]
fn a_pick_that_extends_or_toggles_names_the_item_where_several_may_be_selected() {
    let picks = |events: &[LayersEvent<u32>]| -> Vec<Pick> {
        let pick = |event: &LayersEvent<u32>| match event {
            LayersEvent::Select(select) => Some((select.change.clone(), select.row.clone(), select.mods.shift, select.mods.cmd)),
            _ => None,
        };
        events.iter().filter_map(pick).collect()
    };
    let (tree, rust) = several(0, &[]);
    let (mut fixture, app) = rig(tree);
    let item = |at| LayerRowKey::MaskEffects(rust, Some(at));
    for (mods, shift, cmd) in [(Modifiers::SHIFT, true, false), (Modifiers::COMMAND, false, true)] {
        fixture.click(&node(&fixture, "Edge Wear")).idle(2);
        take(&app);
        let at = node(&fixture, "Invert").center();
        fixture.hold(mods).click_at(at).idle(2);
        fixture.hold(Modifiers::NONE).idle(1);
        assert_eq!(picks(&take(&app)), [(SelectionChange::Set(vec![rust]), Some(item(2)), shift, cmd)], "a click with {mods:?}");
    }

    fixture.click(&node(&fixture, "Edge Wear")).idle(2);
    take(&app);
    fixture.key(Key::ArrowDown, Modifiers::SHIFT).idle(2);
    assert_eq!(picks(&take(&app)), [(SelectionChange::Set(vec![rust]), Some(item(1)), true, false)], "Shift+Down extends to the next item");
    app.borrow_mut().tree.selection.sub_rows = vec![item(0)];
    fixture.settle();
    fixture.key(Key::OpenBracket, Modifiers::COMMAND).idle(2);
    assert_eq!(moved_rows(&take(&app)), [(vec![0, 1], 1, false)], "Send Backward moves both items one down");

    let (tree, rust) = headless();
    let (mut fixture, app) = rig(tree);
    fixture.click(&node(&fixture, "Edge Wear")).idle(2);
    take(&app);
    let at = node(&fixture, "Invert").center();
    fixture.hold(Modifiers::COMMAND).click_at(at).idle(2);
    assert_eq!(picks(&take(&app)), [(SelectionChange::Toggle(rust), None, false, true)], "without the flag the layer toggles");
}

/// A host's row tint no theme paints: photocraft#18994's measured Yellow Panel Color on a hovered row, (148, 148, 76).
const TINT: Color32 = Color32::from_rgb(148, 148, 76);

/// The Background layer of [`tree`].
const BACKGROUND: u32 = 3;

/// The fills painted across a row at `at`: a rect or a one-colour mesh, at least most of the panel wide (the row's
/// own fill, not a glyph, a thumbnail or the eye), whose bounds hold the point.
fn fills_at(fixture: &mut Fixture, at: Pos2) -> Vec<Color32> {
    let wide = |w: f32| w >= PANEL.x * 0.5;
    fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if wide(rect.rect.width()) && rect.rect.contains(at) && rect.fill.a() > 0 => Some(rect.fill),
            egui::Shape::Mesh(mesh) => {
                let bounds = mesh.calc_bounds();
                if !wide(bounds.width()) || !bounds.contains(at) {
                    return None;
                }
                let first = mesh.vertices.first()?.color;
                (first.a() > 0 && mesh.vertices.iter().all(|v| v.color == first)).then_some(first)
            }
            _ => None,
        })
        .collect()
}

/// The fills of the Background and the Smart Object rows of `fixture` once the pointer rests at `pointer` (off the
/// panel for `None`) and the hover has settled.
fn settled_fills(fixture: &mut Fixture, pointer: Option<Pos2>) -> (Vec<Color32>, Vec<Color32>) {
    let background = node(fixture, "Visibility Background").rect.center();
    let smart = node(fixture, "Visibility Smart Object").rect.center();
    let at = pointer.unwrap_or(Pos2::new(PANEL.x + 200.0, PANEL.y + 20.0));
    fixture.frame(vec![pointer::moved(at)]).settle();
    (fills_at(fixture, background), fills_at(fixture, smart))
}

/// photocraft#18994's Panel Color from the row: a host tint fills the row the pointer hovers with exactly the host's
/// colour; the other rows draw as they did with no hover.
#[trial]
fn a_hover_tint_fills_the_pointer_hovered_row_with_the_host_colour() {
    let (mut fixture, _app) = rig_with(tree(), Some(DataColor::new(TINT)), None);
    let (_, smart_at_rest) = settled_fills(&mut fixture, None);
    let background = node(&fixture, "Visibility Background").rect.center();
    let (hovered, smart) = settled_fills(&mut fixture, Some(background));
    assert_eq!(hovered, [TINT], "the row under the pointer is filled with the host tint");
    assert_eq!(smart, smart_at_rest, "a row the pointer does not hover draws as at rest");
    assert!(!smart.contains(&TINT), "the tint stays on the hovered row");
}

/// photocraft#18994's Panel Color from the canvas: the row of the layer the tree reports hovered (the layer under the
/// pointer on the canvas) is filled with the same host colour, with the pointer nowhere near the panel.
#[trial]
fn a_hover_tint_fills_the_row_of_the_layer_hovered_on_the_canvas() {
    let mut hovered = tree();
    hovered.hovered = Some(BACKGROUND);
    let (mut fixture, _app) = rig_with(hovered, Some(DataColor::new(TINT)), None);
    let (background, smart) = settled_fills(&mut fixture, None);
    assert_eq!(background, [TINT], "the canvas-hovered layer's row is filled with the host tint");
    assert!(!smart.contains(&TINT), "another row is not tinted");
    // Without a tint the same canvas hover keeps the theme's fill, which is not the host colour.
    let mut plain = tree();
    plain.hovered = Some(BACKGROUND);
    let (mut fixture, _app) = rig(plain);
    let (theme, _) = settled_fills(&mut fixture, None);
    assert!(!theme.is_empty() && !theme.contains(&TINT), "a panel without a tint highlights in the theme's fill: {theme:?}");
}

/// A host that gives no tint draws the pointer-hovered row in the theme's own hover fill, as it does today.
#[trial]
fn a_panel_without_a_hover_tint_keeps_the_theme_hover_fill() {
    let (mut fixture, _app) = rig(tree());
    let background = node(&fixture, "Visibility Background").rect.center();
    let (hovered, _) = settled_fills(&mut fixture, Some(background));
    let (tinted_fixture_fill, _) = {
        let (mut tinted, _app) = rig_with(tree(), Some(DataColor::new(TINT)), None);
        settled_fills(&mut tinted, Some(background))
    };
    assert!(!hovered.is_empty(), "the pointer hover paints a fill");
    assert!(!hovered.contains(&TINT), "no host colour is painted where no host set one: {hovered:?}");
    assert_ne!(hovered, tinted_fixture_fill, "the theme's hover fill is not the tinted one");
}

/// The fills of the Background and Smart Object rows of [`tree`] with the Background selected, the pointer off the
/// panel, in a panel that lays `tint` over the selected rows (none for `None`).
fn selected_fills(tint: Option<DataColor>) -> (Vec<Color32>, Vec<Color32>) {
    let mut selected = tree();
    selected.selection = LayerSelection::new(vec![BACKGROUND], Some(BACKGROUND), LayerPart::Pixels);
    let app = Rc::new(RefCell::new(App { tree: Tracked::new(selected), events: Vec::new(), hovered: None, rename: None, stacks: false }));
    let shared = Rc::clone(&app);
    let mut fixture = Fixture::new(move |ui| {
        let mut app = shared.borrow_mut();
        let mut panel = LayersPanel::new(&app.tree);
        if let Some(color) = tint {
            panel = panel.selected_tint(color);
        }
        let out = panel.show(ui);
        app.events.extend(out.events);
    });
    fixture.room(PANEL);
    fixture.settle();
    settled_fills(&mut fixture, None)
}

/// The red-most share of a fill: how far its red channel stands above the larger of green and blue.
fn redness(fill: Color32) -> i32 {
    let [r, g, b, _] = fill.to_srgba_unmultiplied();
    i32::from(r) - i32::from(g.max(b))
}

/// photocraft#17796: a host's selected tint (Quick Mask's overlay red at half strength) colours the selected row's
/// fill towards the tint; an unselected row and a panel with no tint draw as before.
#[trial]
fn a_selected_tint_colours_the_selected_row_and_no_other() {
    let (plain_selected, plain_other) = selected_fills(None);
    let half_red = DataColor::new(Color32::from_rgba_unmultiplied(255, 0, 0, 128));
    let (tinted_selected, tinted_other) = selected_fills(Some(half_red));
    assert!(!plain_selected.is_empty(), "the selected row paints a selection fill");
    assert_eq!(tinted_other, plain_other, "a row that is not selected draws as without the tint");
    assert_ne!(tinted_selected, plain_selected, "the selected row's fill changes with the tint");
    let reddest = |fills: &[Color32]| fills.iter().copied().map(redness).max().unwrap_or(i32::MIN);
    assert!(
        reddest(&tinted_selected) > reddest(&plain_selected) + 32,
        "the tinted selection leans to the tint's red: {tinted_selected:?} against {plain_selected:?}"
    );
}

/// A layer row's blend glyph (`LayerInfo::blend_icon`) sits just before its blend label on that row, is an image named
/// by the host for a screen reader, and joins the row's description; a blended row without one shows no glyph
/// (photocraft#18374).
#[trial]
fn a_blend_glyph_sits_just_before_the_blend_label_and_is_named() {
    let blended = |name: &str, key: &str, label: &str| {
        let mut info = LayerInfo::new(name, LayerKind::Pixel);
        info.blend_key = key.to_owned();
        info.blend_label = Some(label.to_owned());
        info
    };
    let mut tree = FakeLayers::default();
    let mut shading = blended("Shading", "overlay", "Overlay");
    shading.blend_icon = Some(BlendIcon::new(IconId::new("adjustments"), "Contrast modes"));
    tree.add(None, shading, false);
    tree.add(None, blended("Shadow", "multiply", "Multiply"), false);
    let (fixture, _) = rig(tree);

    // The run of `text` painted on `row`, not the one the blend select may show.
    let label_on = |row: &Target, text: &str| {
        fixture
            .texts()
            .iter()
            .find(|run| run.text == text && row.rect.y_range().contains(run.rect.center().y))
            .map(|run| run.rect)
            .unwrap_or_else(|| panic!("the {text} label is painted on its row"))
    };
    let row = node(&fixture, "Shading");
    let glyph = node(&fixture, "Contrast modes");
    let label = label_on(&row, "Overlay");
    assert!(row.rect.y_range().contains(glyph.center().y), "the glyph is on its layer's row: {:?} in {:?}", glyph.rect, row.rect);
    assert!(glyph.rect.right() <= label.left() + 0.5, "the glyph is before the label: {:?}, {label:?}", glyph.rect);
    assert!(label.left() - glyph.rect.right() < glyph.rect.width(), "nothing stands between the glyph and the label: {:?}, {label:?}", glyph.rect);
    let said = fixture.tree().description_of(row.node).unwrap_or_default().to_owned();
    assert!(said.contains("Contrast modes"), "the row's description names the glyph: {said:?}");

    let plain = node(&fixture, "Shadow");
    let _ = label_on(&plain, "Multiply");
    let said = fixture.tree().description_of(plain.node).unwrap_or_default().to_owned();
    assert!(!said.contains("Contrast modes"), "a row without a glyph names none: {said:?}");
    assert!(!plain.rect.y_range().contains(glyph.center().y), "the one glyph is on its own row");
}
