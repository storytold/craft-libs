//! `LayersPanel` drags, menus and cursors: a mask thumbnail or the `fx` badge dropped on another layer, what a drag
//! carries for the app's own drop targets, a host payload released below the rows (filtered or not), the row menu's Label Color submenu,
//! the menu of the empty space and of the empty mask slot, a host payload released on that slot, a rename draft whose row leaves, and the load-selection
//! cursor over a thumbnail.

use craft_behavior::EditEvent;
use craft_behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor, SelectionChange};
use craft_host::target::Os;
use craft_layers::testing;
use craft_layers::ui::filter::{FilterBy, LayerFilter};
use craft_layers::ui::mock::{FakeLayers, sub_row};
use craft_layers::ui::options::LayersSettings;
use craft_layers::ui::panel::{
    LayerDrop, LayerMove, LayerPosition, LayerSelect, LayersDrag, LayersEvent, LayersFooterButton, LayersPanel, LayersPanelCommands, MaskMove,
    MenuTarget,
};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerRowKey, LayerTree as _, SubRow, SubRows};
use craft_theme::LabelColor;
use craft_ui::contract::{Bind, Entry, ListDrag, Tracked};
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Modifiers, Pos2, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Seen = Rc<RefCell<Vec<LayersEvent<u32>>>>;
/// The targets the host's row menu was asked for.
type Asked = Rc<RefCell<Vec<MenuTarget<u32>>>>;

/// The room of the panel: wide enough for a row's parts, tall enough for the sample tree and the footer.
const PANEL: Vec2 = Vec2::new(420.0, 560.0);

/// The panel over the sample tree, with a row menu of one entry, the events it reports and the rows its menu was
/// asked for.
fn rig() -> (Fixture, Seen, Asked) {
    let (seen, asked): (Seen, Asked) = (Rc::default(), Rc::default());
    let (sink, menus) = (Rc::clone(&seen), Rc::clone(&asked));
    let tree = Tracked::new(FakeLayers::sample());
    let mut fixture = Fixture::new(move |ui| {
        let out = LayersPanel::new(&tree)
            .row_menu(|target| {
                menus.borrow_mut().push(target.clone());
                vec![Entry::new(String::from("rename"), "Rename Layer…").into()]
            })
            .show(ui);
        sink.borrow_mut().extend(out.events);
    });
    fixture.room(PANEL);
    fixture.settle();
    (fixture, seen, asked)
}

/// A right-click at `at`.
fn right_click(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.idle(3);
}

/// The sample tree's layer with a layer mask.
const MASKED: u32 = 3;

/// The middle of the `fx` badge of the row named `layer`, found from the row's node as a host test finds it.
fn fx_badge(fixture: &Fixture, layer: &str) -> Pos2 {
    let row = node(fixture, layer);
    testing::fx_badge_rect(fixture.ctx(), row.node.into()).expect("the row's fx badge").center()
}

fn node(fixture: &Fixture, label: &str) -> Target {
    fixture.by_label(label).unwrap_or_else(|| panic!("no node named {label:?}"))
}

/// The middle of the thumbnail that shows `part` in the row of the sample tree's layer `id`, found from the row's
/// node as a host test finds it.
fn thumb(fixture: &Fixture, id: u32, part: LayerPart) -> Pos2 {
    let info = FakeLayers::sample().info(&id);
    let row = node(fixture, &info.name);
    testing::thumb_rect(fixture.ctx(), row.node.into(), &info, part).unwrap_or_else(|| panic!("no {part:?} thumbnail in {:?}", info.name)).center()
}

/// The middle of the layer mask thumbnail of the sample tree's layer `id`.
fn mask_thumb(fixture: &Fixture, id: u32) -> Pos2 {
    thumb(fixture, id, LayerPart::LayerMask)
}

/// Drags from `from` and releases at `to`.
fn drag_to(fixture: &mut Fixture, from: Pos2, to: Pos2) {
    fixture.drag_hold_at(from, to - from).release_at(to).idle(2);
}

/// Drags from `from` and releases on the middle of the row named `onto`.
fn drag_onto(fixture: &mut Fixture, from: Pos2, onto: &str) {
    let to = node(fixture, onto).center();
    drag_to(fixture, from, to);
}

/// Dragging a layer or group by its main thumbnail reorders the row as dragging its label does.
#[trial]
fn layer_and_group_thumbnails_drag_their_rows() {
    for (id, target_id) in [(1, 8), (MASKED, 8), (8, 5)] {
        let (mut fixture, seen, _) = rig();
        let from = thumb(&fixture, id, LayerPart::Pixels);
        let target = node(&fixture, &FakeLayers::sample().info(&target_id).name).rect;
        let to = Pos2::new(target.center().x, target.top() + target.height() * 0.2);
        drag_to(&mut fixture, from, to);

        let moves: Vec<_> = seen
            .borrow_mut()
            .drain(..)
            .filter_map(|event| match event {
                LayersEvent::Drop(EditEvent::Set { after: LayerDrop::Layers(mv), .. }) => Some(mv),
                _ => None,
            })
            .collect();
        assert_eq!(moves, [LayerMove::new(vec![id], target_id, LayerPosition::Before, false)]);
    }
}

/// The host payload drops among the events reported since the last call: the layer, the place and the copy flag.
fn host_drops(seen: &Seen) -> Vec<(u32, LayerPosition, bool)> {
    seen.borrow_mut()
        .drain(..)
        .filter_map(|event| match event {
            LayersEvent::HostDrop { target, position, copy, .. } => Some((target, position, copy)),
            _ => None,
        })
        .collect()
}

/// The mask drops among the events reported since the last call.
fn mask_drops(seen: &Seen) -> Vec<MaskMove<u32>> {
    seen.borrow_mut()
        .drain(..)
        .filter_map(|event| match event {
            LayersEvent::Drop(EditEvent::Set { after: LayerDrop::Mask(mv), .. }) => Some(mv),
            _ => None,
        })
        .collect()
}

/// The effects transfers among the events reported since the last call: the rows, the layer they go to and the copy flag.
fn transfers(seen: &Seen) -> Vec<(Vec<LayerRowKey<u32>>, u32, bool)> {
    seen.borrow_mut()
        .drain(..)
        .filter_map(|event| match event {
            LayersEvent::Drop(EditEvent::Set { after: LayerDrop::Transfer(t), .. }) => Some((t.rows, t.to, t.copy)),
            _ => None,
        })
        .collect()
}

/// A layer mask's thumbnail dropped on another layer's row moves the mask there and Alt copies it; a layer that has a
/// layer mask already takes none.
#[trial]
fn a_mask_thumbnail_dropped_on_another_layer_moves_the_mask_there() {
    let (mut fixture, seen, _) = rig();
    let from = mask_thumb(&fixture, MASKED);
    drag_onto(&mut fixture, from, "Title");
    assert_eq!(mask_drops(&seen), [MaskMove::new(MASKED, LayerPart::LayerMask, 4, false)], "onto Title");
    fixture.hold(Modifiers::ALT);
    drag_onto(&mut fixture, from, "Title");
    fixture.hold(Modifiers::NONE);
    assert_eq!(mask_drops(&seen), [MaskMove::new(MASKED, LayerPart::LayerMask, 4, true)], "Alt copies");
    drag_onto(&mut fixture, from, "Levels 1");
    assert_eq!(mask_drops(&seen), [], "Levels 1 has a layer mask already");
}

/// The same named slot is legal with the group's children open or closed.
#[trial]
fn a_host_rule_applies_to_the_resolved_layer_move() {
    for expanded in [false, true] {
        let mut tree = FakeLayers::sample();
        tree.layers[0].open = expanded;
        tree.keep_background_at_bottom = true;
        let tree = Tracked::new(tree);
        let seen: Seen = Rc::default();
        let sink = Rc::clone(&seen);
        let preview = Rc::new(RefCell::new(None));
        let pending = Rc::clone(&preview);
        let mut settings = LayersSettings::default();
        settings.options.preview_on_canvas_when_reordering = true;
        let mut fixture = Fixture::new(move |ui| {
            let out = LayersPanel::new(&tree).settings(&settings).show(ui);
            *pending.borrow_mut() = out.drop_preview;
            sink.borrow_mut().extend(out.events);
        });
        fixture.room(PANEL).settle();
        let from = node(&fixture, "Title").center();
        let background = node(&fixture, "Background").rect;
        let x = background.center().x;
        let above = Pos2::new(x, background.top() + 1.0);
        let below = Pos2::new(x, background.bottom() - 1.0);
        let expected = LayerMove::new(vec![4], 9, LayerPosition::Before, false);
        let drops = || {
            seen.borrow_mut()
                .drain(..)
                .filter_map(|event| match event {
                    LayersEvent::Drop(EditEvent::Set { after: LayerDrop::Layers(movement), .. }) => Some(movement),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        fixture.drag_hold_at(from, below - from).idle(2);
        assert_eq!(craft_ui::runtime::drag::mark(fixture.ctx()), None, "the refused destination has no hover marker");
        assert!(preview.borrow().is_none(), "the refused destination has no preview");
        fixture.release_at(below).idle(2);
        assert!(drops().is_empty(), "the refused destination emits no move");
        fixture.drag_hold_at(from, above - from).idle(2);
        assert!(craft_ui::runtime::drag::mark(fixture.ctx()).is_some(), "the accepted destination has a hover marker");
        assert_eq!(preview.borrow().as_ref(), Some(&expected));
        fixture.release_at(above).idle(2);
        assert_eq!(drops(), [expected]);
    }
}

/// The stacking commands move no layer to a place the host refuses, and still move it elsewhere.
#[trial]
fn a_host_rule_applies_to_the_stacking_commands() {
    let mut tree = FakeLayers::sample();
    tree.keep_background_at_bottom = true;
    tree.selection.layers = vec![8];
    for command in [LayersPanelCommands::MoveDown, LayersPanelCommands::MoveToBottom] {
        assert!(command.event(&tree, "Move").is_none(), "{command:?} would land below the Background");
    }
    assert!(LayersPanelCommands::MoveUp.event(&tree, "Move").is_some(), "a place above the Background is taken");

    // A place the host names as a drag reports it is refused to a command that reaches it from the other side.
    tree.selection.layers = vec![7];
    assert!(LayersPanelCommands::MoveDown.event(&tree, "Move").is_some());
    tree.refused_layer_move = Some((9, LayerPosition::Before));
    assert!(LayersPanelCommands::MoveDown.event(&tree, "Move").is_none(), "right above the Background is refused");
}

/// A stacking command names a place as a drag there does: into a group at its first slot, after a layer whose effects or
/// Smart Filter rows show above the place, else before the next sibling, else after the last one.
#[trial]
fn stacking_commands_name_a_place_as_a_drag_does() {
    let place = |sub_rows: bool, layer: u32, command: LayersPanelCommands| {
        let mut tree = FakeLayers::sample();
        for shown in &mut tree.layers {
            shown.effects_open = sub_rows;
        }
        tree.selection.layers = vec![layer];
        match command.event(&tree, "Move") {
            Some(LayersEvent::Drop(EditEvent::Set { after: LayerDrop::Layers(movement), .. })) => Some((movement.target, movement.position)),
            _ => None,
        }
    };
    use LayersPanelCommands::{MoveDown, MoveToTop, MoveUp};
    for sub_rows in [false, true] {
        assert_eq!(place(sub_rows, 3, MoveUp), Some((1, LayerPosition::Into)));
        assert_eq!(place(sub_rows, 3, MoveToTop), Some((1, LayerPosition::Into)));
        assert_eq!(place(sub_rows, 7, MoveDown), Some((9, LayerPosition::Before)));
        assert_eq!(place(sub_rows, 8, MoveDown), Some((9, LayerPosition::After)));
    }
    // Between "Smart Object" and "Styled", and between "Styled" and "Hidden", with and without their sub-rows.
    assert_eq!(place(false, 8, MoveUp), Some((7, LayerPosition::Before)));
    assert_eq!(place(true, 8, MoveUp), Some((6, LayerPosition::After)));
    assert_eq!(place(false, 6, MoveDown), Some((8, LayerPosition::Before)));
    assert_eq!(place(true, 6, MoveDown), Some((7, LayerPosition::After)));

    // Open effects with nothing to list show no row.
    let mut tree = FakeLayers::sample();
    tree.layers[6].effects = Some(SubRows::headless(Vec::new()));
    tree.layers[6].effects_open = true;
    tree.selection.layers = vec![6];
    tree.refused_layer_move = Some((8, LayerPosition::Before));
    assert!(MoveDown.event(&tree, "Move").is_none(), "the place is before the next layer, which is refused");
}

#[trial]
fn the_expanded_group_hover_checks_the_same_destination_as_the_drop() {
    for allow_into in [true, false] {
        let mut tree = FakeLayers::sample();
        tree.refused_layer_move = Some(if allow_into { (2, LayerPosition::Before) } else { (1, LayerPosition::Into) });
        let tree = Tracked::new(tree);
        let seen: Seen = Rc::default();
        let sink = Rc::clone(&seen);
        let preview = Rc::new(RefCell::new(None));
        let pending = Rc::clone(&preview);
        let mut settings = LayersSettings::default();
        settings.options.preview_on_canvas_when_reordering = true;
        let mut fixture = Fixture::new(move |ui| {
            let out = LayersPanel::new(&tree).settings(&settings).show(ui);
            *pending.borrow_mut() = out.drop_preview;
            sink.borrow_mut().extend(out.events);
        });
        fixture.room(PANEL).settle();
        let from = node(&fixture, "Title").center();
        let group = node(&fixture, "Group 1").center();
        let expected = allow_into.then(|| LayerMove::new(vec![4], 1, LayerPosition::Into, false));
        fixture.drag_hold_at(from, group - from).idle(2);
        let mark = craft_ui::runtime::drag::mark(fixture.ctx());
        if allow_into {
            assert!(matches!(mark, Some(craft_ui::runtime::drag::DropMark::Into(_))));
        } else {
            assert_eq!(mark, None);
        }
        assert_eq!(*preview.borrow(), expected);
        fixture.release_at(group).idle(2);
        let drops = seen
            .borrow_mut()
            .drain(..)
            .filter_map(|event| match event {
                LayersEvent::Drop(EditEvent::Set { after: LayerDrop::Layers(movement), .. }) => Some(movement),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(drops, expected.into_iter().collect::<Vec<_>>());
    }
}

/// The mask releases among the events reported since the last call: the layer, the mask and the row's layer, with
/// whether a drop was reported too.
fn mask_releases(seen: &Seen) -> (Vec<(u32, LayerPart, u32)>, bool) {
    let events: Vec<_> = seen.borrow_mut().drain(..).collect();
    let dropped = events.iter().any(|event| matches!(event, LayersEvent::Drop(_)));
    let releases = events
        .into_iter()
        .filter_map(|event| match event {
            LayersEvent::MaskReleased { layer, part, over, .. } => Some((layer, part, over)),
            _ => None,
        })
        .collect();
    (releases, dropped)
}

/// A mask thumbnail released over a row with no drop, onto its own row or onto a row that takes no mask, reports the
/// mask and that row; a drop that is taken reports only the drop.
#[trial]
fn a_mask_thumbnail_released_over_a_row_without_a_drop_reports_its_mask() {
    let (mut fixture, seen, _) = rig();
    let from = mask_thumb(&fixture, MASKED);
    seen.borrow_mut().clear();
    drag_onto(&mut fixture, from, "Masked");
    assert_eq!(mask_releases(&seen), (vec![(MASKED, LayerPart::LayerMask, MASKED)], false), "onto its own row");
    drag_onto(&mut fixture, from, "Levels 1");
    assert_eq!(mask_releases(&seen), (vec![(MASKED, LayerPart::LayerMask, 5)], false), "Levels 1 has a layer mask already");
    drag_onto(&mut fixture, from, "Title");
    assert_eq!(mask_releases(&seen), (vec![], true), "Title takes the mask");
    // The release counts where the button went up, though the pointer moves on in the same frame.
    let own = node(&fixture, "Masked").center();
    let beside = Pos2::new(PANEL.x + 40.0, own.y);
    fixture.drag_hold_at(from, own - from);
    fixture.frame(vec![pointer::release(own), pointer::moved(beside)]).idle(2);
    assert_eq!(mask_releases(&seen), (vec![(MASKED, LayerPart::LayerMask, MASKED)], false), "released on its own row, then moved away");
    fixture.drag_hold_at(from, beside - from);
    fixture.frame(vec![pointer::release(beside), pointer::moved(own)]).idle(2);
    assert_eq!(mask_releases(&seen), (vec![], false), "released beside the panel, then moved onto its own row");
}

/// A mask thumbnail drag released away from the rows, or cancelled with Escape over a row, reports no release.
#[trial]
fn a_mask_thumbnail_drag_away_from_the_rows_or_escaped_reports_no_release() {
    let (mut fixture, seen, _) = rig();
    let from = mask_thumb(&fixture, MASKED);
    let own = node(&fixture, "Masked").center();
    seen.borrow_mut().clear();
    drag_to(&mut fixture, from, Pos2::new(PANEL.x + 40.0, own.y));
    assert_eq!(mask_releases(&seen), (vec![], false), "released beside the panel");
    fixture.drag_hold_at(from, own - from);
    fixture.key(egui::Key::Escape, Modifiers::NONE).idle(2);
    fixture.release_at(own).idle(2);
    assert_eq!(mask_releases(&seen), (vec![], false), "Escape over its own row");
}

/// A mask thumbnail released after the pointer left the window reports no release, though the drag runtime keeps the last
/// place the pointer was in it.
#[trial]
fn a_mask_thumbnail_released_outside_the_window_reports_no_release() {
    let (mut fixture, seen, _) = rig();
    let from = mask_thumb(&fixture, MASKED);
    let own = node(&fixture, "Masked").center();
    seen.borrow_mut().clear();
    fixture.drag_hold_at(from, own - from);
    fixture.frame(vec![pointer::gone()]);
    fixture.frame(vec![pointer::gone()]).idle(2);
    fixture.frame(vec![pointer::release(own), pointer::gone()]).idle(2);
    assert_eq!(mask_releases(&seen), (vec![], false), "released after the pointer left the window");
}

/// A mask thumbnail released over its own row with the pointer leaving in the same frame (a touch lift) still reports it.
#[trial]
fn a_mask_thumbnail_lifted_over_a_row_reports_its_mask() {
    let (mut fixture, seen, _) = rig();
    let from = mask_thumb(&fixture, MASKED);
    let own = node(&fixture, "Masked").center();
    seen.borrow_mut().clear();
    fixture.drag_hold_at(from, own - from);
    fixture.frame(vec![pointer::release(own), pointer::gone()]).idle(2);
    assert_eq!(mask_releases(&seen), (vec![(3, LayerPart::LayerMask, 3)], false), "lifted over its own row");
}

/// A mask thumbnail released over a floating area that covers its own row reports no release for the row underneath.
#[trial]
fn a_mask_thumbnail_released_over_an_overlay_reports_no_release() {
    let (seen, over): (Seen, Rc<std::cell::Cell<Option<Rect>>>) = (Rc::default(), Rc::default());
    let (sink, cover) = (Rc::clone(&seen), Rc::clone(&over));
    let tree = Tracked::new(FakeLayers::sample());
    let area = egui::Id::unique("cover");
    let mut fixture = Fixture::new(move |ui| {
        let out = LayersPanel::new(&tree).show(ui);
        sink.borrow_mut().extend(out.events);
        if let Some(rect) = cover.get() {
            egui::Area::new(area).order(egui::Order::Foreground).fixed_pos(rect.min).show(ui.ctx(), |ui| {
                ui.allocate_exact_size(rect.size(), egui::Sense::click_and_drag());
            });
        }
    });
    fixture.room(PANEL);
    fixture.settle();
    let from = mask_thumb(&fixture, MASKED);
    let own = node(&fixture, "Masked").center();
    seen.borrow_mut().clear();
    drag_to(&mut fixture, from, own);
    assert_eq!(mask_releases(&seen), (vec![(MASKED, LayerPart::LayerMask, MASKED)], false), "nothing over the row");
    over.set(Some(Rect::from_center_size(own, Vec2::new(120.0, 40.0))));
    fixture.idle(3);
    fixture.drag_hold_at(from, own - from);
    fixture.release_at(own).idle(2);
    assert_eq!(mask_releases(&seen), (vec![], false), "released over the overlay");
}

/// A drag from another panel's row, whose `ListDrag` the target panel takes as the host's payload, is reported with the
/// place `LayerMove` encodes: onto the group `Into` it, between two sibling rows `Before` the lower; onto a layer the
/// host's `accepts` refuses it is not reported.
#[trial]
fn a_host_payload_dropped_onto_and_between_rows_reports_its_place() {
    const GROUP: u32 = 1;
    let seen: Seen = Rc::default();
    let sink = Rc::clone(&seen);
    let (target, source) = (Tracked::new(FakeLayers::sample()), Tracked::new(FakeLayers::flat(1)));
    let mut fixture = Fixture::new(move |ui| {
        let origin = ui.max_rect().min;
        in_region(ui, Rect::from_min_size(origin, PANEL), |ui| {
            let out = LayersPanel::new(&target)
                .document(1)
                .takes_drop(|_: &ListDrag<LayerRowKey<u32>>, layer: &u32, position| position != LayerPosition::Into || *layer == GROUP)
                .show(ui);
            sink.borrow_mut().extend(out.events);
        });
        in_region(ui, Rect::from_min_size(origin + Vec2::new(PANEL.x, 0.0), PANEL), |ui| {
            let _ = LayersPanel::new(&source).document(2).show(ui);
        });
    });
    fixture.room(Vec2::new(PANEL.x * 2.0, PANEL.y));
    fixture.settle();
    let from = node(&fixture, "Layer 1").center();
    drag_onto(&mut fixture, from, "Group 1");
    assert_eq!(host_drops(&seen), [(GROUP, LayerPosition::Into, false)], "onto the group");
    drag_onto(&mut fixture, from, "Title");
    assert_eq!(host_drops(&seen), [], "Into a layer that is no group is refused");
    let gap = node(&fixture, "Levels 1").rect.min + Vec2::new(10.0, 2.0);
    drag_to(&mut fixture, from, gap);
    assert_eq!(host_drops(&seen), [(5, LayerPosition::Before, false)], "between Title and Levels 1");
}

/// While layer rows are dragged, the drag session carries their layers for the app's targets outside the panel (a
/// document tab); a mask's drag carries no layers.
#[trial]
fn a_row_drag_carries_its_layers_for_targets_outside_the_panel() {
    let (mut fixture, ..) = rig();
    let held = |fixture: &Fixture| craft_ui::runtime::drag::active::<LayersDrag<u32>>(fixture.ctx()).expect("a drag of the panel is held");
    let title = node(&fixture, "Title").center();
    let away = Vec2::new(0.0, 40.0);
    fixture.drag_hold_at(title, away);
    assert_eq!(held(&fixture).layers(), [&4], "the dragged row's layer");
    fixture.release_at(title + away).idle(2);
    let mask = mask_thumb(&fixture, MASKED);
    fixture.drag_hold_at(mask, away);
    assert!(held(&fixture).layers().is_empty(), "a mask is no layer");
    fixture.release_at(mask + away).idle(2);
}

/// The effects badge can open a different host menu without changing the clicked row's identity.
#[trial]
fn right_click_reports_the_effects_badge_separately_from_the_row() {
    for badge in [true, false] {
        let (mut fixture, _, asked) = rig();
        let at = if badge { fx_badge(&fixture, "Styled") } else { node(&fixture, "Styled").center() };
        right_click(&mut fixture, at);
        let asked = asked.borrow();
        let target = asked.last().expect("the styled layer opened its context menu");
        assert_eq!(target.row, Some(LayerRowKey::Layer(7)));
        assert!(target.part.is_none(), "the badge is not a thumbnail");
        assert_eq!(target.on_effects_badge, badge);
    }
}

/// A right-click on a group's disclosure triangle opens the row's menu marked as asked on the triangle, and leaves
/// the group as it is; on the row's name it is not marked.
#[trial]
fn right_click_reports_a_groups_disclosure_separately_from_the_row() {
    for arrow in [true, false] {
        let (mut fixture, seen, asked) = rig();
        let row = node(&fixture, "Group 1");
        let at =
            if arrow { testing::disclosure_rect(fixture.ctx(), row.node.into()).expect("the group's disclosure").center() } else { row.center() };
        right_click(&mut fixture, at);
        let asked = asked.borrow();
        let target = asked.last().expect("the group opened its context menu");
        assert_eq!(target.row, Some(LayerRowKey::Layer(1)));
        assert!(target.part.is_none(), "the triangle is not a thumbnail");
        assert_eq!(target.on_disclosure, arrow);
        assert!(!seen.borrow().iter().any(|event| matches!(event, LayersEvent::Open(_))), "a right-click does not open or close the group");
    }
}

/// The row menu ends with the Label Color submenu, whose pick colours the row's layer as the eye's menu does.
#[trial]
fn the_row_menus_label_color_submenu_colours_the_layer() {
    let (mut fixture, seen, _) = rig();
    let title = node(&fixture, "Title").center();
    right_click(&mut fixture, title);
    let submenu = node(&fixture, "Label Color");
    fixture.click(&submenu).idle(3);
    let red = node(&fixture, "Red");
    fixture.click(&red).idle(2);
    let picked: Vec<(Vec<u32>, Option<LabelColor>)> = seen
        .borrow()
        .iter()
        .filter_map(|event| match event {
            LayersEvent::LabelColor { rows, color, .. } => Some((rows.clone(), *color)),
            _ => None,
        })
        .collect();
    assert_eq!(picked, [(vec![4], Some(LabelColor::Red))]);
}

/// The row menu the keyboard opens from a focused mask thumbnail (Shift+F10) gives the focus back to the thumbnail when
/// Escape closes it, as a menu button takes the focus back, not to the rows' list the menu hangs from. The keyboard
/// reaches the thumbnail: a click on the row gives the rows' list the focus (a press focuses the list's stop, not a
/// row's part), Right enters the row's parts and moves along them.
#[trial]
fn a_row_menu_opened_from_a_focused_thumbnail_returns_the_focus_to_it() {
    let (mut fixture, _, asked) = rig();
    let info = FakeLayers::sample().info(&MASKED);
    let mask = info.thumb(LayerPart::LayerMask).expect("the masked layer shows a mask thumbnail").part();
    let on_mask = |fixture: &Fixture| fixture.focused_stop().is_some_and(|(_, part)| part == Some(mask));
    let row = node(&fixture, &info.name).center();
    fixture.click_at(row).idle(3);
    for _ in 0..8 {
        if on_mask(&fixture) {
            break;
        }
        fixture.key(egui::Key::ArrowRight, Modifiers::NONE).idle(2);
    }
    let thumbnail = fixture.focused_stop();
    assert!(on_mask(&fixture), "Right reaches the mask thumbnail: {thumbnail:?}");
    fixture.key(egui::Key::F10, Modifiers::SHIFT).idle(3);
    assert!(!asked.borrow().is_empty(), "Shift+F10 opens the row menu");
    assert!(fixture.by_label("Rename Layer…").is_some(), "the menu shows");
    fixture.key(egui::Key::Escape, Modifiers::NONE).idle(3);
    assert!(fixture.by_label("Rename Layer…").is_none(), "Escape closes the menu");
    assert_eq!(fixture.focused_stop(), thumbnail, "the focus returns to the thumbnail");
}

/// The sample tree's panel whose tree titles a group's colour submenu Color, with the events it reports.
fn retitled() -> (Fixture, Seen) {
    let seen: Seen = Rc::default();
    let sink = Rc::clone(&seen);
    let mut sample = FakeLayers::sample();
    sample.group_color_menu = Some("Color".to_owned());
    let tree = Tracked::new(sample);
    let mut fixture = Fixture::new(move |ui| {
        let out = LayersPanel::new(&tree).row_menu(|_| vec![Entry::new(String::from("rename"), "Rename Layer…").into()]).show(ui);
        sink.borrow_mut().extend(out.events);
    });
    fixture.room(PANEL);
    fixture.settle();
    (fixture, seen)
}

/// A tree may retitle the colour submenu per row: the group's row reads its title and still colours the group, while
/// the other rows keep Label Color.
#[trial]
fn the_tree_retitles_the_colour_submenu_of_a_groups_row() {
    let (mut fixture, _) = retitled();
    let title = node(&fixture, "Title").center();
    right_click(&mut fixture, title);
    assert!(fixture.by_label("Label Color").is_some(), "a type layer's row keeps the panel's title");

    let (mut fixture, seen) = retitled();
    let group = node(&fixture, "Group 1").center();
    right_click(&mut fixture, group);
    assert!(fixture.by_label("Label Color").is_none(), "the group's row does not read Label Color");
    let submenu = node(&fixture, "Color");
    fixture.click(&submenu).idle(3);
    let red = node(&fixture, "Red");
    fixture.click(&red).idle(2);
    let picked: Vec<(Vec<u32>, Option<LabelColor>)> = seen
        .borrow()
        .iter()
        .filter_map(|event| match event {
            LayersEvent::LabelColor { rows, color, .. } => Some((rows.clone(), *color)),
            _ => None,
        })
        .collect();
    assert_eq!(picked, [(vec![1], Some(LabelColor::Red))]);
}

/// A right-click on the empty space below the rows opens the host's menu for no row.
#[trial]
fn a_right_click_below_the_rows_opens_the_menu_of_the_empty_space() {
    let (mut fixture, seen, asked) = rig();
    let last = node(&fixture, "Background").rect;
    right_click(&mut fixture, Pos2::new(last.center().x, last.bottom() + 20.0));
    assert_eq!(asked.borrow().last(), Some(&MenuTarget::new(None)), "the host's menu is asked for the empty space");
    assert!(!seen.borrow().iter().any(|event| matches!(event, LayersEvent::Select(_))), "the selection is left alone");
}

/// A right-click that moves before its release asks for no row's menu; the menu it still opens never acts on the row
/// right-clicked before (photocraft#23501: a moved right-click on a layer opened its group's menu, whose Label Color
/// coloured the group).
#[trial]
fn a_moved_right_click_never_opens_the_previous_rows_menu() {
    let (mut fixture, seen, asked) = rig();
    let group = node(&fixture, "Group 1").center();
    right_click(&mut fixture, group);
    assert_eq!(asked.borrow().last().and_then(|target| target.row.clone()), Some(LayerRowKey::Layer(1)), "the group's menu opened");
    fixture.key(egui::Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Rename Layer…").is_none(), "Escape closed the group's menu");
    seen.borrow_mut().clear();

    let title = node(&fixture, "Title").center();
    let moved = title + Vec2::new(12.0, 0.0);
    fixture.frame(vec![pointer::moved(title)]);
    fixture.frame(vec![pointer::secondary(title, true)]);
    fixture.frame(vec![pointer::moved(moved)]);
    fixture.frame(vec![pointer::secondary(moved, false)]);
    fixture.idle(3);
    // Whatever menu the release opened, its colour must not reach the group.
    if let Some(submenu) = fixture.by_label("Label Color") {
        fixture.click(&submenu).idle(3);
        let red = node(&fixture, "Red");
        fixture.click(&red).idle(2);
    }
    assert!(
        !seen.borrow().iter().any(|event| matches!(event, LayersEvent::LabelColor { rows, .. } if rows.contains(&1))),
        "no colour reaches the group"
    );
}

/// A right-click on another row while a row's menu is open opens that row's menu: the close of the menu it replaces
/// doesn't drop the new row's target.
#[trial]
fn a_right_click_on_another_row_with_a_menu_open_opens_that_rows_menu() {
    let (mut fixture, seen, _) = rig();
    let group = node(&fixture, "Group 1").center();
    right_click(&mut fixture, group);
    let title = node(&fixture, "Title").center();
    right_click(&mut fixture, title);
    let submenu = node(&fixture, "Label Color");
    fixture.click(&submenu).idle(3);
    let red = node(&fixture, "Red");
    fixture.click(&red).idle(2);
    let picked: Vec<Vec<u32>> = seen
        .borrow()
        .iter()
        .filter_map(|event| match event {
            LayersEvent::LabelColor { rows, .. } => Some(rows.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(picked, [vec![4]], "the colour reaches the row right-clicked last");
}

/// The `fx` badge drags every effect of its layer onto another layer, Alt copies; a click on it selects the row.
#[trial]
fn the_fx_badge_drags_the_layers_effects_and_a_click_on_it_selects_the_row() {
    let (mut fixture, seen, _) = rig();
    let badge = fx_badge(&fixture, "Styled");
    drag_onto(&mut fixture, badge, "Title");
    assert_eq!(transfers(&seen), [(vec![LayerRowKey::Effects(7, None)], 4, false)], "onto Title");
    fixture.hold(Modifiers::ALT);
    drag_onto(&mut fixture, badge, "Title");
    fixture.hold(Modifiers::NONE);
    assert_eq!(transfers(&seen), [(vec![LayerRowKey::Effects(7, None)], 4, true)], "Alt copies");
    fixture.click_at(badge).idle(2);
    let selects: Vec<LayerSelect<u32>> =
        seen.borrow().iter().filter_map(|event| if let LayersEvent::Select(select) = event { Some(select.clone()) } else { None }).collect();
    assert_eq!(selects.last().map(|select| &select.change), Some(&SelectionChange::Set(vec![7])), "the click selects Styled");
}

/// A Cmd/Ctrl click on a thumbnail a host test finds from the row's node loads that thumbnail's part: the layer's
/// pixels, then its layer mask.
#[trial]
fn a_cmd_click_on_a_thumbnail_found_from_its_row_loads_its_part() {
    for part in [LayerPart::Pixels, LayerPart::LayerMask] {
        let (mut fixture, seen, _) = rig();
        let at = thumb(&fixture, MASKED, part);
        fixture.hold(Modifiers::COMMAND);
        fixture.click_at(at).idle(2);
        fixture.hold(Modifiers::NONE);
        let loads: Vec<(u32, LayerPart)> = seen
            .borrow()
            .iter()
            .filter_map(|event| if let LayersEvent::ThumbClick { layer, part, .. } = event { Some((*layer, *part)) } else { None })
            .collect();
        assert_eq!(loads, [(MASKED, part)], "{part:?}");
    }
}

/// With Cmd/Ctrl held over a thumbnail a click would load as a selection, the cursor is the pointing hand, with the
/// mark of the operation Shift or Alt picks; without Cmd/Ctrl it is not.
#[trial]
fn cmd_over_a_thumbnail_shows_the_load_cursor() {
    let (mut fixture, ..) = rig();
    let cursor_over = |fixture: &mut Fixture, at: Pos2, mods: Modifiers| {
        fixture.hold(mods);
        fixture.frame(vec![pointer::moved(at)]).idle(2);
        let cursor = craft_ui::runtime::cursor::current(fixture.ctx());
        fixture.hold(Modifiers::NONE);
        cursor
    };
    let mask = mask_thumb(&fixture, MASKED);
    assert_eq!(cursor_over(&mut fixture, mask, Modifiers::COMMAND), Some(Cursor::System(CursorIcon::PointingHand)), "a new selection");
    assert_eq!(
        cursor_over(&mut fixture, mask, Modifiers::COMMAND | Modifiers::SHIFT),
        Some(Cursor::Painted(PaintedCursor::badged(CursorIcon::PointingHand, CursorBadge::Add))),
        "Shift adds"
    );
    assert_ne!(cursor_over(&mut fixture, mask, Modifiers::NONE), Some(Cursor::System(CursorIcon::PointingHand)), "no Cmd, no load cursor");
}

/// Alt-click on the line between two sibling layers clips the upper one, or releases it when it is clipped; the line
/// under an open group's row, which leads into the group, clips nothing.
#[trial]
fn alt_click_on_the_line_between_two_sibling_layers_clips_the_upper_one() {
    let (mut fixture, seen, _) = rig();
    let line = |fixture: &Fixture, upper: &str| {
        let rect = node(fixture, upper).rect;
        Pos2::new(rect.center().x, rect.bottom() - 1.0)
    };
    let alt_click = |fixture: &mut Fixture, at: Pos2| -> Vec<(u32, bool)> {
        seen.borrow_mut().clear();
        fixture.hold(Modifiers::ALT);
        fixture.frame(vec![pointer::moved(at)]).idle(1);
        fixture.click_at(at).idle(2);
        fixture.hold(Modifiers::NONE);
        seen.borrow()
            .iter()
            .filter_map(|event| if let LayersEvent::ClipLine { upper, release, .. } = event { Some((*upper, *release)) } else { None })
            .collect()
    };
    let title = line(&fixture, "Title");
    assert_eq!(alt_click(&mut fixture, title), [(4, false)], "Title clips to Levels 1");
    let clipped = line(&fixture, "Clipped");
    assert_eq!(alt_click(&mut fixture, clipped), [(2, true)], "Clipped is released");
    let group = line(&fixture, "Group 1");
    assert_eq!(alt_click(&mut fixture, group), [], "the line into an open group");
}

/// A host payload released in the empty space below the rows lands after the last top-level layer, not after the last
/// row shown: here that row is an effect of a layer nested in the bottom group, so the drop lands after the group.
#[trial]
fn a_host_payload_released_below_the_rows_lands_after_the_last_top_level_layer() {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Top", LayerKind::Pixel), false);
    let group = tree.add(None, LayerInfo::new("Bottom Group", LayerKind::Group), true);
    let mut inside = LayerInfo::new("Inside", LayerKind::Pixel);
    inside.has_effects = true;
    let nested = tree.add(Some(group), inside, false);
    tree.layer_mut(nested).effects_open = true;
    tree.layer_mut(nested).effects = Some(SubRows::new(SubRow::new("Effects"), vec![sub_row("Drop Shadow")]));
    let seen: Seen = Rc::default();
    let sink = Rc::clone(&seen);
    let (target, source) = (Tracked::new(tree), Tracked::new(FakeLayers::flat(1)));
    let mut fixture = Fixture::new(move |ui| {
        let origin = ui.max_rect().min;
        in_region(ui, Rect::from_min_size(origin, PANEL), |ui| {
            let out = LayersPanel::new(&target).document(1).takes_drop(|_: &ListDrag<LayerRowKey<u32>>, _: &u32, _| true).show(ui);
            sink.borrow_mut().extend(out.events);
        });
        in_region(ui, Rect::from_min_size(origin + Vec2::new(PANEL.x, 0.0), PANEL), |ui| {
            let _ = LayersPanel::new(&source).document(2).show(ui);
        });
    });
    fixture.room(Vec2::new(PANEL.x * 2.0, PANEL.y));
    fixture.settle();
    let from = node(&fixture, "Layer 1").center();
    let last = node(&fixture, "Drop Shadow").rect;
    drag_to(&mut fixture, from, Pos2::new(last.center().x, last.bottom() + 20.0));
    assert_eq!(host_drops(&seen), [(group, LayerPosition::After, false)], "after the bottom group, not after its nested layer");
}

/// In a filtered view, which lists nested layers at the top level, a host payload released below the rows lands after
/// the last row shown, matched by neighbours alone: here every row shown is nested in a group, and the drop is not lost.
#[trial]
fn a_host_payload_released_below_a_filtered_list_of_nested_layers_lands_after_the_last_row_shown() {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Top", LayerKind::Pixel), false);
    let group = tree.add(None, LayerInfo::new("Bottom Group", LayerKind::Group), true);
    tree.add(Some(group), LayerInfo::new("Inside A", LayerKind::Pixel), false);
    let last = tree.add(Some(group), LayerInfo::new("Inside B", LayerKind::Pixel), false);
    let mut filter = LayerFilter::default();
    (filter.by, filter.name) = (FilterBy::Name, String::from("inside"));
    let seen: Seen = Rc::default();
    let sink = Rc::clone(&seen);
    let (target, source) = (Tracked::new(tree), Tracked::new(FakeLayers::flat(1)));
    let mut fixture = Fixture::new(move |ui| {
        let origin = ui.max_rect().min;
        in_region(ui, Rect::from_min_size(origin, PANEL), |ui| {
            let out = LayersPanel::new(&target)
                .document(1)
                .filter(Bind::bound(&mut filter))
                .takes_drop(|_: &ListDrag<LayerRowKey<u32>>, _: &u32, _| true)
                .show(ui);
            sink.borrow_mut().extend(out.events);
        });
        in_region(ui, Rect::from_min_size(origin + Vec2::new(PANEL.x, 0.0), PANEL), |ui| {
            let _ = LayersPanel::new(&source).document(2).show(ui);
        });
    });
    fixture.room(Vec2::new(PANEL.x * 2.0, PANEL.y));
    fixture.settle();
    assert!(fixture.by_label("Top").is_none(), "the filter hides the top-level layer");
    let from = node(&fixture, "Layer 1").center();
    let shown = node(&fixture, "Inside B").rect;
    drag_to(&mut fixture, from, Pos2::new(shown.center().x, shown.bottom() + 20.0));
    assert_eq!(host_drops(&seen), [(last, LayerPosition::After, false)], "after the last row shown, not lost");
}

/// The panel over `tree` with a row menu of one entry, the row menu's targets (the row and the part) and the anchor
/// it last reported, the host keeping `rename` as its request until the panel takes it.
struct Host {
    tree: Tracked<FakeLayers>,
    events: Vec<LayersEvent<u32>>,
    asked: Vec<(Option<LayerRowKey<u32>>, Option<LayerPart>)>,
    anchor: Option<Rect>,
    rename: Option<LayerRowKey<u32>>,
    /// The host's `commit_rename` request, kept until the panel takes it.
    commit: bool,
}

fn host_rig(tree: FakeLayers) -> (Fixture, Rc<RefCell<Host>>) {
    let host =
        Rc::new(RefCell::new(Host { tree: Tracked::new(tree), events: Vec::new(), asked: Vec::new(), anchor: None, rename: None, commit: false }));
    let shared = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shared.borrow_mut();
        let Host { tree, events, asked, anchor, rename, commit } = &mut *host;
        let asked = RefCell::new(asked);
        let mut panel = LayersPanel::new(tree).row_menu(|target| {
            asked.borrow_mut().push((target.row.clone(), target.part));
            vec![Entry::new(String::from("add_mask"), "Add Mask").into()]
        });
        if let Some(row) = rename.clone() {
            panel = panel.start_rename(row);
        }
        if *commit {
            panel = panel.commit_rename();
        }
        let out = panel.show(ui);
        if out.requests_taken {
            *rename = None;
            *commit = false;
        }
        events.extend(out.events);
        *anchor = out.menu_anchor;
    });
    fixture.room(PANEL);
    fixture.settle();
    (fixture, host)
}

/// A rename draft whose row leaves the list ends with no rename: the field was open on "Title" with a new name typed
/// when the app removed the layer, and neither the passes that follow nor Enter commit it.
#[trial]
fn a_rename_draft_for_a_row_that_is_no_longer_listed_ends_without_committing() {
    let mut tree = FakeLayers::default();
    let title = tree.add(None, LayerInfo::new("Title", LayerKind::Text), false);
    tree.add(None, LayerInfo::new("Background", LayerKind::Pixel), false);
    let (mut fixture, host) = host_rig(tree);
    host.borrow_mut().rename = Some(LayerRowKey::Layer(title));
    fixture.settle();
    fixture.type_text("Heading");
    fixture.settle();
    assert!(host.borrow().rename.is_none(), "the panel took the rename request");
    host.borrow_mut().tree.layers.retain(|layer| layer.id != title);
    fixture.settle();
    fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
    let events = std::mem::take(&mut host.borrow_mut().events);
    assert!(fixture.by_label("Title").is_none(), "the row is no longer listed");
    assert!(!events.iter().any(|event| matches!(event, LayersEvent::Rename { .. })), "the draft commits nothing: {events:?}");
}

/// With `rename_max_utf16_units`, the name field keeps the first units of a longer text, typed or pasted, and never half a
/// character. A longer name the layer has already opens whole and leaving the field unchanged renames nothing.
#[trial]
fn a_rename_limit_cuts_entered_text_at_whole_characters_and_keeps_a_longer_name() {
    let old = "o".repeat(300);
    let renamed = |entered: Option<egui::Event>| -> Vec<String> {
        let mut tree = FakeLayers::default();
        let layer = tree.add(None, LayerInfo::new(old.clone(), LayerKind::Pixel), false);
        let tree = Tracked::new(tree);
        let seen: Seen = Rc::default();
        let sink = Rc::clone(&seen);
        let mut request = Some(LayerRowKey::Layer(layer));
        let mut fixture = Fixture::new(move |ui| {
            let mut panel = LayersPanel::new(&tree).rename_max_utf16_units(255);
            if let Some(row) = request.clone() {
                panel = panel.start_rename(row);
            }
            let out = panel.show(ui);
            if out.requests_taken {
                request = None;
            }
            sink.borrow_mut().extend(out.events);
        });
        fixture.room(PANEL);
        fixture.settle();
        if let Some(event) = entered {
            fixture.frame(vec![event]).settle();
        }
        fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
        let seen = seen.borrow();
        seen.iter()
            .filter_map(|event| match event {
                LayersEvent::Rename { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    };
    let long = "0123456789".repeat(30);
    assert_eq!(renamed(Some(egui::Event::Text(long.clone()))), [&long[..255]], "typed text keeps its first 255 units");
    assert_eq!(renamed(Some(egui::Event::Paste(long.clone()))), [&long[..255]], "pasted text keeps its first 255 units");
    // The emoji takes two units, and one is left.
    let edge = format!("{}\u{1F600}b", &long[..254]);
    assert_eq!(renamed(Some(egui::Event::Paste(edge))), [&long[..254]], "a character that does not fit is left out whole");
    assert!(renamed(None).is_empty(), "leaving a longer name unchanged does not cut it");
}

/// With `rename_first_line` the name field keeps the first line of a paste; without it the lines are joined by spaces.
#[trial]
fn a_first_line_rename_keeps_the_first_line_of_a_paste() {
    for (first_line, expected) in [(true, "one"), (false, "one two")] {
        let mut tree = FakeLayers::default();
        let layer = tree.add(None, LayerInfo::new("Old".to_owned(), LayerKind::Pixel), false);
        let tree = Tracked::new(tree);
        let seen: Seen = Rc::default();
        let sink = Rc::clone(&seen);
        let mut request = Some(LayerRowKey::Layer(layer));
        let mut fixture = Fixture::new(move |ui| {
            let mut panel = LayersPanel::new(&tree).rename_first_line(first_line);
            if let Some(row) = request.clone() {
                panel = panel.start_rename(row);
            }
            let out = panel.show(ui);
            if out.requests_taken {
                request = None;
            }
            sink.borrow_mut().extend(out.events);
        });
        fixture.room(PANEL);
        fixture.settle();
        fixture.frame(vec![egui::Event::Paste("one\ntwo".to_owned())]).settle();
        fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
        let seen = seen.borrow();
        let names: Vec<&str> =
            seen.iter().filter_map(|event| if let LayersEvent::Rename { text, .. } = event { Some(text.as_str()) } else { None }).collect();
        assert_eq!(names, [expected], "rename_first_line({first_line})");
    }
}

/// With `rename_ignores_down` the Down arrow leaves the name field open on its layer with the typed text, and the list has
/// its arrows back once the rename ends. Without it Down commits the name and selects the next layer.
#[trial]
fn a_rename_can_ignore_the_down_arrow() {
    let down = craft_keymap::Chord::plain(craft_keymap::Key::Down);
    let run = |ignores: bool, eye: Option<craft_keymap::Chord>| {
        let mut tree = FakeLayers::default();
        let top = tree.add(None, LayerInfo::new("Top", LayerKind::Pixel), false);
        tree.add(None, LayerInfo::new("Low", LayerKind::Pixel), false);
        let tree = Tracked::new(tree);
        let seen: Seen = Rc::default();
        let sink = Rc::clone(&seen);
        let mut request = Some(LayerRowKey::Layer(top));
        let mut fixture = Fixture::new(move |ui| {
            let mut panel = LayersPanel::new(&tree).rename_ignores_down(ignores);
            if let Some(key) = eye {
                panel = panel.visibility_key(key);
            }
            if let Some(row) = request.clone() {
                panel = panel.start_rename(row);
            }
            let out = panel.show(ui);
            if out.requests_taken {
                request = None;
            }
            sink.borrow_mut().extend(out.events);
        });
        fixture.room(PANEL).settle();
        fixture.type_text("New").settle();
        seen.borrow_mut().clear();
        fixture.key(egui::Key::ArrowDown, Modifiers::NONE).settle();
        (fixture, seen)
    };
    let renames = |seen: &Seen| seen.borrow().iter().filter(|event| matches!(event, LayersEvent::Rename { text, .. } if text == "New")).count();
    let (mut fixture, seen) = run(true, None);
    assert!(seen.borrow().is_empty(), "Down does nothing in the field: {:?}", seen.borrow());
    fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
    assert_eq!(renames(&seen), 1, "the field is still open with the typed name");
    seen.borrow_mut().clear();
    fixture.key(egui::Key::ArrowDown, Modifiers::NONE).settle();
    assert!(!seen.borrow().is_empty(), "Down on the list moves the selection");
    let (_fixture, seen) = run(true, Some(down));
    assert!(seen.borrow().is_empty(), "Down bound to the eyes does nothing in the field: {:?}", seen.borrow());
    let (_fixture, seen) = run(false, None);
    assert_eq!(renames(&seen), 1, "without the option Down commits the name");
}

/// With `rename_plain_enter` an Enter with Shift alone or Ctrl alone leaves the name field open, so Escape still ends the
/// rename with the old name. Enter and Alt+Enter rename, as Control+Enter does on macOS, and without the option every one of
/// them does.
#[trial]
fn a_plain_enter_rename_ignores_shift_enter_and_ctrl_enter() {
    let renamed_on = |os: Os, plain: bool, mods: Modifiers, then: egui::Key| -> Vec<String> {
        let mut tree = FakeLayers::default();
        let layer = tree.add(None, LayerInfo::new("Old", LayerKind::Pixel), false);
        let tree = Tracked::new(tree);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&seen);
        let mut request = Some(LayerRowKey::Layer(layer));
        let mut fixture = Fixture::new(move |ui| {
            let mut panel = LayersPanel::new(&tree).rename_plain_enter(plain);
            if let Some(row) = request.clone() {
                panel = panel.start_rename(row);
            }
            let out = panel.show(ui);
            if out.requests_taken {
                request = None;
            }
            sink.borrow_mut().extend(out.events.into_iter().filter_map(|event| match event {
                LayersEvent::Rename { text, .. } => Some(text),
                _ => None,
            }));
        });
        fixture.os(os).room(PANEL);
        fixture.settle();
        fixture.type_text("New");
        fixture.settle();
        fixture.key(egui::Key::Enter, mods).settle();
        fixture.key(then, Modifiers::NONE).settle();
        seen.borrow().clone()
    };
    let renamed = |plain, mods, then| renamed_on(Os::Linux, plain, mods, then);
    for mods in [Modifiers::SHIFT, Modifiers::CTRL, Modifiers::COMMAND] {
        assert!(renamed(true, mods, egui::Key::Escape).is_empty(), "{mods:?}: Escape still drops the typed name");
        assert_eq!(renamed(true, mods, egui::Key::Enter), ["New"], "{mods:?}: the field is open with the typed name");
        assert_eq!(renamed(false, mods, egui::Key::Escape), ["New"], "{mods:?} commits without the option");
    }
    for mods in [Modifiers::NONE, Modifiers::ALT] {
        assert_eq!(renamed(true, mods, egui::Key::Escape), ["New"], "{mods:?} commits");
    }
    assert!(renamed_on(Os::Mac, true, Modifiers::COMMAND, egui::Key::Escape).is_empty(), "Command+Enter commits nothing on macOS");
    assert_eq!(renamed_on(Os::Mac, true, Modifiers::CTRL, egui::Key::Escape), ["New"], "Control+Enter commits on macOS");
}

/// An app's command on Ctrl+Enter waits while the name field is open. A field that loses the keyboard focus ends the
/// rename, and the command runs again in the frame after the one that reports the name.
#[trial]
fn a_plain_enter_rename_gives_ctrl_enter_back_as_it_ends() {
    const RUN: &str = "app.run";
    let mut tree = FakeLayers::default();
    let layer = tree.add(None, LayerInfo::new("Old", LayerKind::Pixel), false);
    let tree = Tracked::new(tree);
    let renamed = Rc::new(Cell::new(false));
    let seen = Rc::clone(&renamed);
    let mut request = Some(LayerRowKey::Layer(layer));
    let mut fixture = Fixture::new(move |ui| {
        let mut panel = LayersPanel::new(&tree).rename_plain_enter(true);
        if let Some(row) = request.clone() {
            panel = panel.start_rename(row);
        }
        let out = panel.show(ui);
        if out.requests_taken {
            request = None;
        }
        seen.set(seen.get() || out.events.iter().any(|event| matches!(event, LayersEvent::Rename { .. })));
    });
    const RUN_SHIFT: &str = "app.run_shift";
    let chord = Binding::parse("Cmd+Enter").expect("the trial's chord parses");
    let shift = Binding::parse("Shift+Enter").expect("the trial's chord parses");
    let catalog = AppCatalog::new(
        vec![
            CommandDef::new(RUN, "Run", Scope::app()).with_default(chord),
            CommandDef::new(RUN_SHIFT, "Run Shifted", Scope::app()).with_default(shift),
        ],
        1,
    )
    .expect("the trial's catalog");
    fixture.room(PANEL).commands(CommandInput::new().catalog(catalog)).settle();
    fixture.type_text("New").settle();
    let runs = |fixture: &Fixture, id: &str| take_output(fixture.ctx()).fired.iter().filter(|fired| fired.command.id == id).count();
    let key = |pressed, modifiers| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers };
    let press = |modifiers| vec![key(true, modifiers), key(false, modifiers)];
    fixture.frame(press(Modifiers::COMMAND));
    assert_eq!(runs(&fixture, RUN), 0, "the open field holds Ctrl+Enter");
    fixture.frame(press(Modifiers::SHIFT));
    assert_eq!(runs(&fixture, RUN_SHIFT), 0, "the open field holds Shift+Enter");
    let field = fixture.focused().expect("the name field has the focus");
    fixture.ctx().memory_mut(|memory| memory.surrender_focus(field));
    fixture.frame(Vec::new());
    assert!(renamed.get(), "the field without the focus renames the layer");
    fixture.frame(press(Modifiers::COMMAND));
    assert_eq!(runs(&fixture, RUN), 1, "Ctrl+Enter runs the command in the frame after the rename");
    fixture.frame(press(Modifiers::SHIFT));
    assert_eq!(runs(&fixture, RUN_SHIFT), 1, "Shift+Enter runs the command in the frame after the rename");
}

/// The rename field reports the name as typed, outer spaces and a name of only spaces included; an emptied field
/// reports no rename.
#[trial]
fn a_rename_keeps_the_typed_spaces_and_an_emptied_field_renames_nothing() {
    for (typed, reported) in [("  a b  ", Some("  a b  ")), ("   ", Some("   ")), ("", None)] {
        let mut tree = FakeLayers::default();
        let title = tree.add(None, LayerInfo::new("Title", LayerKind::Text), false);
        let (mut fixture, host) = host_rig(tree);
        host.borrow_mut().rename = Some(LayerRowKey::Layer(title));
        fixture.settle();
        // The field opens with the whole name selected.
        if typed.is_empty() {
            fixture.key(egui::Key::Backspace, Modifiers::NONE);
        } else {
            fixture.type_text(typed);
        }
        fixture.settle();
        host.borrow_mut().events.clear();
        fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
        let events = std::mem::take(&mut host.borrow_mut().events);
        let renamed: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                LayersEvent::Rename { row, text, .. } => Some((row.clone(), text.as_str())),
                _ => None,
            })
            .collect();
        let expected: Vec<_> = reported.map(|text| (LayerRowKey::Layer(title), text)).into_iter().collect();
        assert_eq!(renamed, expected, "typed {typed:?}: {events:?}");
    }
}

/// A host that closes the effect stack holding a row being renamed commits the typed name first (`commit_rename`): the
/// rename ends with the typed name although the row is no longer shown, where without the commit it ends with none.
#[trial]
fn a_host_commit_keeps_the_typed_name_of_a_row_its_change_hides() {
    for commit in [true, false] {
        let tree = FakeLayers::stacks();
        let rust = tree.layers.iter().find(|layer| layer.info.name == "Rust").map(|layer| layer.id).expect("the Rust layer");
        let (mut fixture, host) = host_rig(tree);
        let levels = LayerRowKey::Effects(rust, Some(0));
        host.borrow_mut().rename = Some(levels.clone());
        fixture.settle();
        fixture.type_text("Contrast");
        fixture.settle();
        assert!(host.borrow().rename.is_none(), "the panel took the rename request");
        host.borrow_mut().events.clear();
        {
            let mut host = host.borrow_mut();
            host.tree.layer_mut(rust).effects_open = false;
            host.commit = commit;
        }
        fixture.settle();
        fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
        let events = std::mem::take(&mut host.borrow_mut().events);
        assert!(fixture.by_label("Contrast").is_none() && fixture.by_label("Levels").is_none(), "the stack is closed");
        let renamed: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                LayersEvent::Rename { row, text, .. } => Some((row.clone(), text.clone())),
                _ => None,
            })
            .collect();
        if commit {
            assert_eq!(renamed, [(levels.clone(), String::from("Contrast"))], "the commit keeps the typed name: {events:?}");
        } else {
            assert!(renamed.is_empty(), "without the commit the hidden row's draft ends with no rename: {events:?}");
        }
    }
}

/// A click on the empty add-mask slot opens the row menu for the layer's mask and selects nothing; the panel reports
/// the slot as the menu's anchor, not the whole list.
#[trial]
fn a_click_on_the_empty_mask_slot_opens_the_row_menu_at_the_mask_and_selects_nothing() {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Title", LayerKind::Text), false);
    let mut info = LayerInfo::new("Paint", LayerKind::Pixel);
    info.mask_slot = true;
    let paint = tree.add(None, info.clone(), false);
    let (mut fixture, host) = host_rig(tree);
    let row = node(&fixture, "Paint").node.into();
    let slot = testing::thumb_rect(fixture.ctx(), row, &info, LayerPart::LayerMask).expect("the empty mask slot");
    host.borrow_mut().events.clear();
    fixture.click_at(slot.center()).idle(3);
    let host = host.borrow();
    assert!(!host.events.iter().any(|event| matches!(event, LayersEvent::Select(_))), "the slot selects nothing: {:?}", host.events);
    assert_eq!(host.asked.last(), Some(&(Some(LayerRowKey::Layer(paint)), Some(LayerPart::LayerMask))), "the row menu is the mask's");
    let anchor = host.anchor.expect("the open row menu reports its anchor");
    assert!(slot.expand(0.5).contains_rect(anchor), "the anchor is the slot: {anchor:?} in {slot:?}");
    let list = node(&fixture, "Layers").rect;
    assert!(anchor.area() < list.area(), "the anchor is not the list: {anchor:?}");
}

/// A host payload released on an empty mask slot that takes it is the slot's drop, not the row's. Refused by the slot,
/// or on a panel whose slots take nothing, it falls to the row under it.
#[trial]
fn a_host_payload_on_the_empty_mask_slot_is_the_slots_drop_where_it_takes_it() {
    for (slots_take, accepted) in [(true, true), (true, false), (false, false)] {
        let mut tree = FakeLayers::default();
        tree.add(None, LayerInfo::new("Title", LayerKind::Text), false);
        let mut info = LayerInfo::new("Paint", LayerKind::Pixel);
        info.mask_slot = true;
        let paint = tree.add(None, info.clone(), false);
        let seen: Seen = Rc::default();
        let sink = Rc::clone(&seen);
        let (target, source) = (Tracked::new(tree), Tracked::new(FakeLayers::flat(1)));
        let mut fixture = Fixture::new(move |ui| {
            let origin = ui.max_rect().min;
            in_region(ui, Rect::from_min_size(origin, PANEL), |ui| {
                let mut panel = LayersPanel::new(&target).document(1).takes_drop(|_: &ListDrag<LayerRowKey<u32>>, _: &u32, _| true);
                if slots_take {
                    panel = panel.mask_slot_takes(move |_: &ListDrag<LayerRowKey<u32>>, _: &u32| accepted);
                }
                sink.borrow_mut().extend(panel.show(ui).events);
            });
            in_region(ui, Rect::from_min_size(origin + Vec2::new(PANEL.x, 0.0), PANEL), |ui| {
                let _ = LayersPanel::new(&source).document(2).show(ui);
            });
        });
        fixture.room(Vec2::new(PANEL.x * 2.0, PANEL.y));
        fixture.settle();
        let row = node(&fixture, "Paint").node.into();
        let slot = testing::thumb_rect(fixture.ctx(), row, &info, LayerPart::LayerMask).expect("the empty mask slot");
        let from = node(&fixture, "Layer 1").center();
        drag_to(&mut fixture, from, slot.center());
        let drops: Vec<(&str, u32)> = seen
            .borrow()
            .iter()
            .filter_map(|event| match event {
                LayersEvent::MaskSlotDrop { target, .. } => Some(("slot", *target)),
                LayersEvent::HostDrop { target, .. } => Some(("row", *target)),
                _ => None,
            })
            .collect();
        let taker = if slots_take && accepted { "slot" } else { "row" };
        assert_eq!(drops, [(taker, paint)], "slots take drops: {slots_take}, this one: {accepted}");
    }
}

/// Footer drops retain the button release's modifiers through deferred delivery, rather than
/// the modifiers at drag start or the keys held after release.
#[trial]
fn footer_mask_drops_keep_release_modifiers_when_keys_change_before_delivery() {
    // Hosts that synthesize a legacy two-argument event retain a plain, unmodified drop.
    assert!(matches!(LayersEvent::<u32>::footer_drop(LayersFooterButton::Delete, Vec::new()),
        LayersEvent::FooterDrop { mods, .. } if mods == craft_keymap::Mods::NONE));
    for (pressed, released, after) in [
        (Modifiers::NONE, Modifiers::ALT, Modifiers::NONE),
        (Modifiers::ALT, Modifiers::NONE, Modifiers::ALT),
        (Modifiers::NONE, Modifiers::SHIFT, Modifiers::NONE),
    ] {
        let (mut fixture, seen, _) = rig();
        let from = mask_thumb(&fixture, MASKED);
        let to = node(&fixture, "Delete Layer").center();
        fixture.hold(pressed).drag_hold_at(from, to - from);
        seen.borrow_mut().clear();
        fixture.hold(released).frame(vec![egui::Event::PointerButton {
            pos: to,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: released,
        }]);
        fixture.hold(after).frame(vec![egui::Event::ModifiersChanged(after)]).idle(3);
        let drops: Vec<_> = seen
            .borrow_mut()
            .drain(..)
            .filter_map(|event| match event {
                LayersEvent::FooterDrop { button, rows, mods, .. } => Some((button, rows, mods)),
                _ => None,
            })
            .collect();
        assert_eq!(
            drops,
            vec![(
                LayersFooterButton::Delete,
                vec![LayerRowKey::Mask(MASKED, LayerPart::LayerMask)],
                craft_keymap::Mods { alt: released.alt, shift: released.shift, ..craft_keymap::Mods::NONE }
            )]
        );
    }
}
