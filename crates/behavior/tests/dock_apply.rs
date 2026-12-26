//! Dock transactions and workspaces.

use craft_behavior::Axis;
use craft_behavior::dock::{
    Action, Column, DockEdge, DockError, DockPlacement, DockSide, Floating, Group, Layout, NamedWorkspace, Node, PanelPlace, PanelState, Permissions,
    SplitSize, StackEntry, Target, Workspace, WorkspaceChrome, WorkspaceDeletes, WorkspaceEdits, WorkspaceError, WorkspaceKeeps, WorkspaceSet,
    node_at,
};
use emath::{Rect, pos2, vec2};
use std::sync::Arc;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}

fn window() -> Rect {
    rect(100.0, 100.0, 300.0, 400.0)
}

fn g(panels: &[u32], active: usize) -> Group<u32> {
    Group::new(panels.to_vec(), active)
}

fn tabs(panels: &[u32], active: usize) -> Node<u32> {
    Node::tabs(panels.to_vec(), active)
}

/// Canvas 1 above frame tabs [11, 12]; an end dock with column A ([2, 3], [4]) and column B ([5]); a floating
/// window with groups [6, 7] and [8].
fn docked() -> Layout<u32> {
    let middle = Node::split(Axis::Y, SplitSize::Ratio(0.7), tabs(&[1], 0), tabs(&[11, 12], 1));
    let dock = Node::dock(
        DockEdge::End,
        vec![Column::new(vec![g(&[2, 3], 1), g(&[4], 0)]).with_width(180.0), Column::new(vec![g(&[5], 0)]).with_width(120.0)],
    );
    let root = Node::split(Axis::X, SplitSize::FixedSecond(300.0), middle, dock);
    Layout::new(Some(root), vec![Floating::stack(100, vec![g(&[6, 7], 1), g(&[8], 0)], window()).unwrap()])
}

const ALL: [u32; 10] = [1, 2, 3, 4, 5, 6, 7, 8, 11, 12];

fn allow(_: &u32) -> Permissions {
    Permissions::ALL
}

fn sorted(layout: &Layout<u32>) -> Vec<u32> {
    let mut panels: Vec<u32> = layout.panels().into_iter().copied().collect();
    panels.sort_unstable();
    panels
}

fn group_members(layout: &Layout<u32>, panel: u32) -> Vec<u32> {
    match layout.place(&panel).unwrap() {
        place @ PanelPlace::Node(_) => match layout.node_of(&place).unwrap() {
            Node::Tabs { panels, .. } => panels.clone(),
            other => panic!("{other:?}"),
        },
        place => layout.group(&place).unwrap().panels.clone(),
    }
}

fn end_dock(layout: &Layout<u32>) -> &Vec<Column<u32>> {
    let path = layout.dock_path(DockEdge::End).unwrap();
    let Some(Node::Dock { columns, .. }) = node_at(layout.root.as_ref().unwrap(), &path) else { panic!() };
    columns
}

#[test]
fn apply_all_changes_everything_or_nothing_and_reports_the_closed_panels() {
    let mut layout = docked();
    let closed = layout.apply_all([Action::close_group(3), Action::activate(4)], allow).unwrap();
    assert_eq!(closed, [2, 3]);
    assert!(!layout.contains(&2));

    let before = layout.clone();
    let keep = |p: &u32| if *p == 4 { Permissions::ALL.closable(false) } else { Permissions::ALL };
    assert_eq!(layout.apply_all([Action::close(8), Action::close(4)], keep), Err(DockError::NotAllowed));
    assert_eq!(layout, before);
}

#[test]
fn reconcile_drops_unknown_panels_and_places_missing_registered_ones() {
    let default = Workspace::new(docked());
    let mut layout = docked();
    layout.apply(Action::close(5)).unwrap();
    layout.apply(Action::close(12)).unwrap();
    layout.apply(Action::open_at(99, 2, DockPlacement::tab(None))).unwrap();
    let stray = layout.location(&99).unwrap();
    let mut workspace = Workspace::from_parts(layout, vec![(98, stray)], Vec::new());
    let registered = |p: &u32| *p < 90;
    workspace.reconcile(registered, allow, &default);
    workspace.validate().unwrap();
    // Unregistered panels wait in `hidden` and come back once registered.
    assert_eq!(workspace.hidden().iter().map(|(p, _)| *p).collect::<Vec<_>>(), [98, 99]);
    assert_eq!(sorted(workspace.layout()), ALL);
    workspace.set_visible(99, true, None, false, allow).unwrap();
    assert_eq!(group_members(workspace.layout(), 2), [2, 3, 99]);
    assert_eq!(end_dock(workspace.layout()).len(), 2);
    assert_eq!(group_members(workspace.layout(), 11), [11, 12]);

    let mut layout = docked();
    layout.floating[0].rect = Rect::from_min_size(pos2(100.0, 100.0), vec2(-1.0, 400.0));
    let mut broken = Workspace::new(layout);
    broken.reconcile(registered, allow, &default);
    assert_eq!(broken.layout(), default.layout());
}

#[test]
fn a_workspace_set_with_a_floating_group_round_trips_through_json() {
    let layout = Layout::new(Some(Node::tabs(vec![1u32, 2], 0)), vec![Floating::single(5, vec![3u32], 0, rect(1.0, 2.0, 300.0, 200.0))]);
    let mut set = WorkspaceSet::new(vec![NamedWorkspace::new("essentials", "Essentials", Workspace::default())]);
    set.save("Mine", Workspace::new(layout), WorkspaceChrome::default(), WorkspaceKeeps::new(false, true, true)).unwrap();
    let saved = serde_json::to_string(&set).unwrap();
    let mut loaded: WorkspaceSet<u32> = serde_json::from_str(&saved).unwrap();
    assert!(loaded.builtin.is_empty(), "built-ins are code, not stored");
    loaded.builtin = set.builtin.clone();
    assert_eq!(loaded, set);
    assert!(loaded.saved[0].keeps.toolbar && loaded.saved[0].keeps.menus, "the captures are stored with the workspace");

    let older = saved.replace(",\"keeps_toolbar\":true", "");
    assert_ne!(older, saved, "the file names keeps_toolbar");
    let older: WorkspaceSet<u32> = serde_json::from_str(&older).unwrap();
    assert_eq!(older.saved[0].keeps, WorkspaceKeeps::new(false, true, false), "a file from before the toolbar box loads with it off");
}

/// A workspace whose layout has a bottom frame (Motion's Timeline) shows it when selected and drops it when another
/// workspace is selected; the host sees the switch in the live layout.
#[test]
fn a_workspace_with_a_bottom_pane_opens_and_closes_it_on_switch() {
    const TIMELINE: u32 = 9;
    let photography = Workspace::new(Layout::new(Some(tabs(&[1, 2], 0)), Vec::new()));
    let motion =
        Workspace::new(Layout::new(Some(Node::split(Axis::Y, SplitSize::FixedSecond(200.0), tabs(&[1, 2], 0), tabs(&[TIMELINE], 0))), Vec::new()));
    let mut set = WorkspaceSet::new(vec![
        NamedWorkspace::new("photography", "Photography", photography.clone()),
        NamedWorkspace::new("motion", "Motion", motion),
    ]);
    let mut live = photography;
    set.select("motion", &mut live).unwrap();
    let bottom = live.layout().place(&TIMELINE).unwrap();
    assert_eq!(bottom, PanelPlace::Node(vec![true]), "the Timeline is the second (bottom) frame of the split");
    set.select("photography", &mut live).unwrap();
    assert!(!live.layout().contains(&TIMELINE), "leaving Motion closes the Timeline");
    set.select("motion", &mut live).unwrap();
    assert!(live.layout().contains(&TIMELINE), "coming back opens it again");
}

/// Switching and resetting replace the live workspace and move it to a new generation; edits and selecting the shown
/// workspace keep it, and the generation is neither saved nor compared.
#[test]
fn only_a_replacement_changes_the_live_generation() {
    let essentials = Workspace::new(Layout::new(Some(tabs(&[1, 2], 0)), Vec::new()));
    let painting = Workspace::new(Layout::new(Some(tabs(&[3], 0)), Vec::new()));
    let mut set = WorkspaceSet::new(vec![
        NamedWorkspace::new("essentials", "Essentials", essentials.clone()),
        NamedWorkspace::new("painting", "Painting", painting),
    ]);
    let mut live = essentials.clone();
    let start = live.generation();
    live.apply(Action::activate(2), false, allow).unwrap();
    live.set_visible(1, false, None, false, allow).unwrap();
    set.select("essentials", &mut live).unwrap();
    assert_eq!(live.generation(), start, "edits and selecting the shown workspace keep the generation");
    set.select("painting", &mut live).unwrap();
    let switched = live.generation();
    assert!(switched != start && live.layout().contains(&3), "a switch replaces the live workspace");
    set.reset(&mut live).unwrap();
    assert!(live.generation() != switched, "a reset replaces it again");
    set.select("essentials", &mut live).unwrap();
    assert!(!live.layout().contains(&1), "the switch back shows the edited essentials");
    let loaded: Workspace<u32> = serde_json::from_str(&serde_json::to_string(&live).unwrap()).unwrap();
    assert_eq!(loaded, live, "the generation is not saved and not part of equality");
}

/// Under `UntilSaved` only the current workspace's edit is kept; Save Changes on a built-in saves an override that
/// Reset returns to and Restore Original drops; a built-in keeps its name; deleting the current workspace shows the
/// first built-in; the overrides are stored, and a file without them loads.
#[test]
fn until_saved_workspaces_keep_only_the_current_edit_and_saved_changes() {
    let edit = Workspace::new(Layout::new(Some(tabs(&[1, 3, 4], 0)), Vec::new()));
    let color = Workspace::new(Layout::new(Some(tabs(&[2], 0)), Vec::new()));
    let mut set = WorkspaceSet::new(vec![NamedWorkspace::new("edit", "Edit", edit.clone()), NamedWorkspace::new("color", "Color", color)])
        .edits(WorkspaceEdits::UntilSaved)
        .deletes(WorkspaceDeletes::Current);
    let mut live = edit;

    // The host records the current workspace's edit as it is made; leaving the workspace drops it.
    live.set_visible(3, false, None, false, allow).unwrap();
    set.edited.insert(set.current.clone(), live.clone());
    set.select("color", &mut live).unwrap();
    assert!(set.edited.is_empty(), "leaving a workspace drops its edit");
    set.select("edit", &mut live).unwrap();
    assert!(live.layout().contains(&3), "coming back shows the layout without the dropped edit");

    // Save Changes over a built-in keeps the code layout and saves an override that Reset returns to.
    live.set_visible(3, false, None, false, allow).unwrap();
    set.edited.insert(set.current.clone(), live.clone());
    set.save_changes(&live).unwrap();
    assert!(set.overrides.contains_key("edit") && !set.edited.contains_key("edit"), "the edit became the override");
    live.set_visible(4, false, None, false, allow).unwrap();
    set.edited.insert(set.current.clone(), live.clone());
    set.reset(&mut live).unwrap();
    assert!(!live.layout().contains(&3) && live.layout().contains(&4), "Reset returns to the saved changes, not the code layout");
    assert_eq!(set.layout(), set.overrides.get("edit"), "the workspace shows its override");

    // The override is stored; a file from before overrides loads with none.
    let stored = serde_json::to_string(&set).unwrap();
    let mut loaded: WorkspaceSet<u32> = serde_json::from_str(&stored).unwrap();
    loaded.builtin = set.builtin.clone();
    loaded.edits = set.edits;
    loaded.deletes = set.deletes;
    assert_eq!(loaded, set, "the override round-trips");
    let mut older: serde_json::Value = serde_json::from_str(&stored).unwrap();
    assert!(older.as_object_mut().and_then(|file| file.remove("overrides")).is_some(), "the file names overrides");
    let older: WorkspaceSet<u32> = serde_json::from_value(older).unwrap();
    assert!(older.overrides.is_empty() && older.current == set.current, "a file without overrides loads");

    // Restore Original drops the override and shows the code layout; a workspace with no override refuses.
    set.restore_original("edit", &mut live).unwrap();
    assert!(set.overrides.is_empty() && live.layout().contains(&3), "Restore Original shows the code layout");
    assert_eq!(set.restore_original("color", &mut live), Err(WorkspaceError::UnknownId));

    // A built-in keeps its name; a saved workspace takes a free name and keeps its id, and the current one stays.
    let mine = set.save("Mine", live.clone(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    let other = set.save("Other", live.clone(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    assert_eq!(set.rename("edit", "Cut"), Err(WorkspaceError::BuiltinKeepsName));
    assert_eq!(set.rename(&mine, "other"), Err(WorkspaceError::NameTaken), "another saved workspace has the name");
    assert_eq!(set.rename(&mine, "Color"), Err(WorkspaceError::NameTaken), "a built-in has the name");
    set.rename(&mine, "Mine Too").unwrap();
    assert_eq!(set.find(&mine).map(|w| w.name.as_str()), Some("Mine Too"));
    assert_eq!(set.current, other, "a rename leaves the current workspace current");

    // Deleting the current workspace makes the first built-in current and shows the layout it shows (its override).
    set.select("edit", &mut live).unwrap();
    live.set_visible(3, false, None, false, allow).unwrap();
    set.save_changes(&live).unwrap();
    set.select(&other, &mut live).unwrap();
    assert!(live.layout().contains(&3), "the saved workspace shows its own layout");
    set.delete_live(&other, &mut live).unwrap();
    assert!(set.find(&other).is_none());
    assert_eq!(Some(&set.current), set.builtin.first().map(|w| &w.id), "the first built-in is current");
    assert!(!live.layout().contains(&3), "live shows the first built-in's override");

    // Restoring a workspace that is not current leaves the live layout alone.
    set.select("color", &mut live).unwrap();
    set.restore_original("edit", &mut live).unwrap();
    assert!(live.layout().contains(&2) && !live.layout().contains(&1), "live still shows the current workspace");
}

/// By default the current workspace can't be deleted and the live layout stays; another saved one can. A set that never
/// saved over a built-in stores no overrides.
#[test]
fn the_current_workspace_is_not_deleted_by_default() {
    let edit = Workspace::new(Layout::new(Some(tabs(&[1, 3], 0)), Vec::new()));
    let mut set = WorkspaceSet::new(vec![NamedWorkspace::new("edit", "Edit", edit.clone())]);
    let mut live = edit;
    let other = set.save("Other", live.clone(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    let mine = set.save("Mine", live.clone(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    live.set_visible(3, false, None, false, allow).unwrap();
    let before = live.clone();
    assert_eq!(set.delete_live(&mine, &mut live), Err(WorkspaceError::CurrentCannotBeDeleted));
    assert!(set.find(&mine).is_some() && set.current == mine && live == before, "the refused delete changes nothing");
    set.delete_live(&other, &mut live).unwrap();
    assert!(set.find(&other).is_none() && live == before, "another saved workspace is deleted, the live layout kept");
    let stored: serde_json::Value = serde_json::to_value(&set).unwrap();
    assert!(stored.get("overrides").is_none(), "no overrides are written while there are none: {stored}");
}

/// `delete` without the live workspace refuses the current one whatever `WorkspaceDeletes` says and deletes another
/// saved one; `delete_live` under `WorkspaceDeletes::Current` deletes the current one too.
#[test]
fn delete_without_the_live_workspace_never_deletes_the_current_one() {
    let edit = Workspace::new(Layout::new(Some(tabs(&[1, 3], 0)), Vec::new()));
    for deletes in [WorkspaceDeletes::NotCurrent, WorkspaceDeletes::Current] {
        let mut set = WorkspaceSet::new(vec![NamedWorkspace::new("edit", "Edit", edit.clone())]).deletes(deletes);
        let mut live = edit.clone();
        let other = set.save("Other", live.clone(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
        let mine = set.save("Mine", live.clone(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
        assert_eq!(set.delete(&mine), Err(WorkspaceError::CurrentCannotBeDeleted), "{deletes:?}");
        assert!(set.find(&mine).is_some() && set.current == mine, "the refused delete changes nothing ({deletes:?})");
        assert_eq!(set.delete("nowhere"), Err(WorkspaceError::UnknownId));
        set.delete(&other).unwrap();
        assert!(set.find(&other).is_none(), "another saved workspace is deleted ({deletes:?})");
        let current = set.delete_live(&mine, &mut live);
        assert_eq!(current.is_ok(), deletes == WorkspaceDeletes::Current, "delete_live follows {deletes:?}");
    }
}

/// Open of a hidden panel follows its record: a floating panel returns to its window; a record whose anchor is gone
/// falls back to the anchor Open names.
#[test]
fn opening_a_closed_floating_panel_restores_its_window_place() {
    let mut workspace = Workspace::new(docked());
    workspace.apply(Action::close(8), false, allow).unwrap();
    assert!(workspace.layout().place(&8).is_none());
    workspace.apply(Action::open(8, Some(11)), false, allow).unwrap();
    assert!(matches!(workspace.layout().place(&8), Some(PanelPlace::Floating { .. })), "back in its window");
    assert!(workspace.hidden().is_empty());

    let mut stray = workspace.layout().location(&5).unwrap();
    stray.anchor = Some(99);
    let mut workspace = Workspace::from_parts(workspace.layout().clone(), vec![(50, stray)], Vec::new());
    workspace.apply(Action::open(50, Some(11)), false, allow).unwrap();
    assert_eq!(group_members(workspace.layout(), 11), [11, 12, 50]);
}

/// The active tab of the dock or floating group holding `panel`.
fn front(layout: &Layout<u32>, panel: u32) -> u32 {
    *layout.group(&layout.place(&panel).unwrap()).unwrap().active_panel().unwrap()
}

/// Tabs closed in one batch (one at a time, as a preset does, or by Close Panel Group) come back together with whichever
/// of them reopens, in their order and with that one in front, after a save and a load; a tab closed in a batch of its
/// own stays closed.
#[test]
fn tabs_closed_together_reopen_together_and_a_tab_closed_alone_stays_closed() {
    let batches = [vec![Action::close(2), Action::close(3)], vec![Action::close(3), Action::close(2)], vec![Action::close_group(2)]];
    for batch in batches {
        for open in [2, 3] {
            let mut workspace = Workspace::new(docked());
            workspace.apply_all(batch.clone(), false, allow).unwrap();
            let saved = serde_json::to_string(&workspace).unwrap();
            let mut workspace: Workspace<u32> = serde_json::from_str(&saved).unwrap();
            workspace.apply(Action::open(open, None), false, allow).unwrap();
            let layout = workspace.layout();
            assert_eq!(group_members(layout, open), [2, 3], "{batch:?}, then {open} opens");
            assert_eq!(front(layout, open), open, "{batch:?}: the reopened tab is in front");
            assert_eq!(end_dock(layout)[0].groups[0].panels, [2, 3], "{batch:?}: back above 4 in its column");
            assert!(workspace.hidden().is_empty());
        }
    }

    let mut workspace = Workspace::new(docked());
    workspace.apply(Action::close(3), false, allow).unwrap();
    workspace.apply(Action::close(2), false, allow).unwrap();
    workspace.apply(Action::open(2, None), false, allow).unwrap();
    assert_eq!(group_members(workspace.layout(), 2), [2]);
    assert!(workspace.layout().place(&3).is_none(), "3 closed on its own stays closed");
    workspace.apply(Action::open(3, None), false, allow).unwrap();
    assert_eq!(group_members(workspace.layout(), 2), [2, 3], "it reopens beside 2");
}

/// A panel that floats keeps its docked place until it docks; floating again from the float keeps the first, and a
/// float that closes keeps it while it is closed and after it reopens floating.
#[test]
fn a_floated_panel_keeps_where_it_was_docked_until_it_docks() {
    let mut workspace = Workspace::new(docked());
    let docked_at = workspace.layout().location(&2).unwrap();
    workspace.apply(Action::float(2, rect(10.0, 10.0, 200.0, 200.0)), false, allow).unwrap();
    assert_eq!(workspace.floated(), [(2, docked_at.clone())]);
    workspace.apply(Action::float(2, rect(30.0, 30.0, 200.0, 200.0)), false, allow).unwrap();
    assert_eq!(workspace.floated(), [(2, docked_at)], "floating again from the float keeps the first record");
    workspace.apply(Action::move_beside(2, 11, DockPlacement::tab(None)), false, allow).unwrap();
    assert!(workspace.floated().is_empty(), "docking drops the record");
    let docked_at = workspace.layout().location(&3).unwrap();
    workspace.apply(Action::float(3, rect(10.0, 10.0, 200.0, 200.0)), false, allow).unwrap();
    workspace.apply(Action::close(3), false, allow).unwrap();
    assert_eq!(workspace.floated(), [(3, docked_at.clone())], "closing keeps the record");
    workspace.apply(Action::open(3, None), false, allow).unwrap();
    assert!(floats(workspace.layout(), 3), "it reopens floating");
    assert_eq!(workspace.floated(), [(3, docked_at.clone())], "reopening keeps the record");
    workspace.apply(Action::restore(3, docked_at), false, allow).unwrap();
    assert!(!floats(workspace.layout(), 3) && workspace.floated().is_empty(), "docking back drops the record");
}

/// A closed panel that floats by itself records the place it would reopen at, as opening it first records, and its old
/// group keeps its front tab; docking it then returns it to that group at its old index.
#[test]
fn a_closed_panel_that_floats_keeps_its_docked_place_and_its_old_group_keeps_its_front_tab() {
    let float = Action::float(2, rect(10.0, 10.0, 200.0, 200.0));
    let mut opened = Workspace::new(docked());
    opened.apply(Action::close(2), false, allow).unwrap();
    opened.apply_all([Action::open(2, None), float.clone()], false, allow).unwrap();

    let mut workspace = Workspace::new(docked());
    workspace.apply(Action::close(2), false, allow).unwrap();
    workspace.apply(float, false, allow).unwrap();
    let layout = workspace.layout();
    assert!(matches!(layout.place(&2), Some(PanelPlace::Floating { .. })));
    assert_eq!(group_members(layout, 3), [3]);
    assert_eq!(front(layout, 3), 3, "the old group keeps its front tab");
    assert_eq!(workspace.floated(), opened.floated(), "the record matches the one opening it first gives");

    let [(_, location)] = workspace.floated() else { panic!("one record: {:?}", workspace.floated()) };
    let back = Action::move_beside(2, location.anchor.unwrap(), location.placement.clone());
    workspace.apply(back, false, allow).unwrap();
    assert_eq!(end_dock(workspace.layout())[0].groups[0].panels, [2, 3], "Dock Panel returns it to its old index");

    let mut workspace = Workspace::new(docked());
    workspace.apply(Action::close(6), false, allow).unwrap();
    workspace.apply(Action::float(6, rect(10.0, 10.0, 200.0, 200.0)), false, allow).unwrap();
    assert!(workspace.floated().is_empty(), "a panel closed from a floating window has no docked place");
}

/// Canvas 1; an end dock with an expanded column [2] and a collapsed column [3], [4]; a floating window [6].
fn columns() -> Layout<u32> {
    let dock = Node::dock(DockEdge::End, vec![Column::new(vec![g(&[2], 0)]), Column::new(vec![g(&[3], 0), g(&[4], 0)]).with_iconic(true)]);
    Layout::new(Some(Node::split(Axis::X, SplitSize::FixedSecond(300.0), tabs(&[1], 0), dock)), vec![Floating::single(101, vec![6], 0, window())])
}

fn floats(layout: &Layout<u32>, panel: u32) -> bool {
    matches!(layout.place(&panel), Some(PanelPlace::Floating { .. }))
}

fn column_of(layout: &Layout<u32>, panel: u32) -> &Column<u32> {
    layout.column(&layout.place(&panel).unwrap()).unwrap()
}

/// A floating window's edge: a save without one loads none, so the area takes the edge nearer the rect as before; a
/// move or a float of a collapsed column that sets one keeps and saves it; collapsing the column clears it; an
/// expanded column floated with one keeps none.
#[test]
fn a_floating_windows_edge_is_saved_set_by_collapsed_moves_and_floats_and_cleared_by_collapsing() {
    let saved = r#"{"root": {"Tabs": {"panels": [1], "active": 0}}, "floating": [{"id": 5, "panels": [6], "active": 0, "rect": [100.0, 100.0, 300.0, 400.0]}]}"#;
    let mut layout: Layout<u32> = serde_json::from_str(saved).unwrap();
    assert_eq!(layout.floating[0].edge, None, "a save without an edge keeps to the edge nearer its rect");

    layout.apply(Action::set_iconic(6, true)).unwrap();
    layout.apply(Action::move_floating_with_edge(6, window(), Some(DockEdge::End))).unwrap();
    assert_eq!(layout.floating[0].edge, Some(DockEdge::End), "a collapsed window's move sets its edge");
    let back: Layout<u32> = serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
    assert_eq!(back, layout, "the edge is saved");
    layout.apply(Action::set_iconic(6, false)).unwrap();
    assert_eq!(layout.floating[0].edge, Some(DockEdge::End), "expanding keeps the edge the strip hung from");
    layout.apply(Action::set_iconic(6, true)).unwrap();
    assert_eq!(layout.floating[0].edge, None, "collapsing hangs the strip from the edge nearer the window");

    let mut moved = columns();
    moved.apply(Action::move_column(3, Target::float_with_edge(window(), Some(DockEdge::End)))).unwrap();
    let floated = moved.floating.iter().find(|window| window.contains(&3)).unwrap();
    assert_eq!(floated.edge, Some(DockEdge::End), "a collapsed column floats at the edge its strip was dropped near");
    let mut moved = columns();
    moved.apply(Action::move_group(2, Target::float_with_edge(window(), Some(DockEdge::End)))).unwrap();
    let floated = moved.floating.iter().find(|window| window.contains(&2)).unwrap();
    assert_eq!(floated.edge, None, "an expanded column keeps to the edge nearer its rect");
}

/// A group docked into a collapsed column keeps the width it was shown at as its flyout width: a floating window's
/// width, or an expanded column's. A width equal to the column's leaves the flyout following the column, and a group
/// moved between collapsed columns keeps its own flyout width.
#[test]
fn a_group_docked_into_a_collapsed_column_keeps_its_width_as_the_flyout_width() {
    let flyout = |layout: &Layout<u32>, panel: u32| layout.group(&layout.place(&panel).unwrap()).unwrap().flyout_width;

    let mut layout = columns();
    layout.apply(Action::move_floating(6, rect(100.0, 100.0, 420.0, 400.0))).unwrap();
    layout.apply(Action::move_group(6, Target::at(3, DockPlacement::group(true, None)))).unwrap();
    assert!(!floats(&layout, 6) && column_of(&layout, 6).iconic);
    assert_eq!(flyout(&layout, 6), Some(420.0), "the floating window's width");

    layout.apply(Action::resize_flyout_width(6, Some(380.0))).unwrap();
    layout.apply(Action::move_group(6, Target::float(rect(100.0, 100.0, 380.0, 400.0)))).unwrap();
    layout.apply(Action::set_iconic(6, false)).unwrap();
    layout.apply(Action::move_floating(6, rect(100.0, 100.0, 300.0, 400.0))).unwrap();
    layout.apply(Action::move_group(6, Target::at(4, DockPlacement::group(false, None)))).unwrap();
    assert_eq!(flyout(&layout, 6), Some(300.0), "the width the window was resized to, not the flyout width it left with");

    let mut layout = columns();
    layout.apply(Action::resize_column(2, 260.0)).unwrap();
    layout.apply(Action::move_group(2, Target::at(3, DockPlacement::group(true, None)))).unwrap();
    assert_eq!(flyout(&layout, 2), Some(260.0), "the expanded column's width");

    let mut layout = columns();
    layout.apply(Action::resize_column(3, 300.0)).unwrap();
    layout.apply(Action::move_group(6, Target::at(3, DockPlacement::group(true, None)))).unwrap();
    assert_eq!(flyout(&layout, 6), None, "a width equal to the column's follows the column");

    let mut layout = columns();
    let start = Node::dock(DockEdge::Start, vec![Column::new(vec![g(&[7], 0)]).with_iconic(true)]);
    let Some(root) = layout.root.take() else { panic!("no root") };
    layout.root = Some(Node::split(Axis::X, SplitSize::FixedFirst(48.0), start, root));
    layout.apply(Action::resize_flyout_width(3, Some(350.0))).unwrap();
    layout.apply(Action::move_group(3, Target::at(7, DockPlacement::group(true, None)))).unwrap();
    assert_eq!(flyout(&layout, 3), Some(350.0), "a group from another collapsed column keeps its own");

    let source = Column::new(vec![g(&[3], 0), g(&[4], 0)]).with_width(300.0).with_iconic(true);
    let target = Column::new(vec![g(&[7], 0)]).with_iconic(true);
    let mut layout = Layout::new(
        Some(Node::split(Axis::X, SplitSize::Ratio(0.5), Node::dock(DockEdge::Start, vec![target]), Node::dock(DockEdge::End, vec![source]))),
        vec![],
    );
    layout.apply(Action::resize_flyout_width(3, Some(350.0))).unwrap();
    layout.apply(Action::move_group(3, Target::at(7, DockPlacement::group(true, None)))).unwrap();
    assert_eq!(flyout(&layout, 3), Some(350.0), "a group from a collapsed column of its own width keeps its flyout width");
}

/// Collapse to icons is a state of every column: a floating window collapses and stays floating; a whole column
/// leaving floats in its state, and part of a collapsed column floats expanded; groups joining a column, docked or
/// floating, take that column's state.
#[test]
fn a_column_keeps_its_collapsed_state_when_it_floats_and_a_joined_column_decides() {
    let mut layout = columns();
    layout.apply(Action::set_iconic(6, true)).unwrap();
    assert!(floats(&layout, 6) && column_of(&layout, 6).iconic);
    assert_eq!(layout.panel_state(&6), PanelState::Open, "a collapsed floating panel is open, not showing");
    layout.apply(Action::set_iconic(6, false)).unwrap();
    assert_eq!(layout.panel_state(&6), PanelState::Front);

    let mut moved = columns();
    moved.apply(Action::move_column(3, Target::float(window()))).unwrap();
    assert!(floats(&moved, 3) && column_of(&moved, 3).iconic, "the whole collapsed column floats as icons");
    for action in [Action::move_group(3, Target::float(window())), Action::move_panel(3, Target::float(window()))] {
        let mut moved = columns();
        moved.apply(action.clone()).unwrap();
        assert!(floats(&moved, 3) && !column_of(&moved, 3).iconic, "{action:?} out of a column with another group floats expanded");
        assert!(column_of(&moved, 4).iconic, "the column it left stays collapsed");
        moved.apply(Action::move_group(4, Target::float(window()))).unwrap();
        assert!(floats(&moved, 4) && column_of(&moved, 4).iconic, "the column's last group floats as icons");
    }
    let mut tabbed = Layout::new(None, vec![Floating::new(102, Column::new(vec![g(&[3, 4, 5], 0)]).with_iconic(true), window())]);
    tabbed.apply(Action::move_panel(3, Target::float(window()))).unwrap();
    assert!(!column_of(&tabbed, 3).iconic, "a tab out of a collapsed column's only group floats expanded");
    tabbed.apply(Action::move_panel(5, Target::new_dock(DockEdge::End))).unwrap();
    assert!(!column_of(&tabbed, 5).iconic, "a tab out of a collapsed column docks expanded");
    tabbed.apply(Action::move_panel(4, Target::new_dock(DockEdge::Start))).unwrap();
    assert!(column_of(&tabbed, 4).iconic, "the column's last panel docks as icons");
    let mut moved = columns();
    moved.apply(Action::move_group(2, Target::float(window()))).unwrap();
    assert!(floats(&moved, 2) && !column_of(&moved, 2).iconic, "out of an expanded column it floats expanded");

    layout.apply(Action::move_group(2, Target::at(3, DockPlacement::group(true, None)))).unwrap();
    assert_eq!(layout.panel_state(&2), PanelState::Open, "into a collapsed column it shows as an icon");
    layout.apply(Action::move_group(2, Target::at(6, DockPlacement::group(false, None)))).unwrap();
    assert_eq!(layout.panel_state(&2), PanelState::Front, "into an expanded floating column it shows");

    layout.apply(Action::set_iconic(6, true)).unwrap();
    layout.apply(Action::move_group(3, Target::at(6, DockPlacement::Split(DockSide::Center)))).unwrap();
    assert_eq!(group_members(&layout, 6), [6, 3], "a group dropped on a floating icon group joins its tabs");
    assert_eq!(layout.panel_state(&3), PanelState::Open);
    layout.apply(Action::move_group(4, Target::float(window()))).unwrap();
    assert_eq!(layout.floating.len(), 2);
    layout.apply(Action::move_group(4, Target::at(6, DockPlacement::Split(DockSide::Center)))).unwrap();
    assert_eq!(layout.floating.len(), 1, "a floating icon group merged into another closes its window");
    assert_eq!(group_members(&layout, 6), [6, 4, 3], "it joins after the anchor");
}

/// A floating window is one column: drops above, below and into its groups land, and nothing goes beside it.
#[test]
fn a_floating_window_takes_drops_above_below_and_into_its_groups_and_none_beside() {
    let layout = columns();
    for side in [DockSide::Start, DockSide::End] {
        assert_eq!(DockPlacement::for_zone(&layout, &6, side), Err(DockError::InvalidPlacement), "{side:?}");
    }
    assert_eq!(DockPlacement::for_zone(&layout, &6, DockSide::Bottom), Ok(DockPlacement::group(true, None)));
    assert_eq!(DockPlacement::for_zone(&layout, &6, DockSide::Center), Ok(DockPlacement::Split(DockSide::Center)));
    for placement in [DockPlacement::column(true), DockPlacement::Split(DockSide::End), DockPlacement::Edge(DockSide::Start)] {
        let mut moved = layout.clone();
        assert_eq!(moved.apply(Action::move_group(2, Target::at(6, placement.clone()))), Err(DockError::InvalidPlacement), "{placement:?}");
        assert_eq!(moved, layout);
    }
}

/// A panel that does not collapse refuses a collapse of its column and a move into a collapsed one, so a drag's dry
/// run refuses alike; reconcile expands a saved collapsed column that holds it.
#[test]
fn a_panel_that_does_not_collapse_keeps_its_column_expanded() {
    let rigid = |p: &u32| if *p == 2 { Permissions::ALL.collapses(false) } else { Permissions::ALL };
    let mut layout = columns();
    let before = layout.clone();
    assert_eq!(layout.apply_with_permissions(Action::set_iconic(2, true), rigid), Err(DockError::NotAllowed));
    for to in [Target::at(3, DockPlacement::group(true, None)), Target::at(3, DockPlacement::tab(None))] {
        assert_eq!(layout.apply_with_permissions(Action::move_group(2, to), rigid), Err(DockError::NotAllowed));
    }
    assert_eq!(layout, before);
    layout.apply_with_permissions(Action::set_iconic(3, false), rigid).unwrap();
    layout.apply_with_permissions(Action::move_group(2, Target::at(3, DockPlacement::group(true, None))), rigid).unwrap();

    let mut layout = columns();
    layout.apply(Action::move_group(2, Target::at(3, DockPlacement::group(true, None)))).unwrap();
    let mut saved = Workspace::new(layout);
    assert!(column_of(saved.layout(), 2).iconic);
    saved.reconcile(|_| true, rigid, &Workspace::new(columns()));
    assert!(!column_of(saved.layout(), 2).iconic, "reconcile expands the column");
    assert_eq!(group_members(saved.layout(), 2), [2]);
}

/// A panel that shares no column (a toolbar) refuses every placement that puts it beside other panels in a column
/// or group, in either direction, and still moves to a new column, a new dock or a float; reconcile gives a saved
/// one a column of its own.
#[test]
fn a_panel_that_shares_no_column_moves_only_to_a_column_of_its_own() {
    let alone = |p: &u32| if *p == 2 { Permissions::ALL.shares_column(false) } else { Permissions::ALL };
    let layout = columns();
    let joins =
        [DockPlacement::tab(None), DockPlacement::Split(DockSide::Center), DockPlacement::group(true, None), DockPlacement::group(false, Some(80.0))];
    for placement in joins {
        for (panel, anchor) in [(2, 3), (3, 2), (2, 6), (6, 2)] {
            let mut moved = layout.clone();
            let action = Action::move_group(panel, Target::at(anchor, placement.clone()));
            assert_eq!(moved.apply_with_permissions(action, alone), Err(DockError::NotAllowed), "{panel} to {anchor}: {placement:?}");
        }
    }
    for to in [Target::at(3, DockPlacement::column(true)), Target::new_dock(DockEdge::Start), Target::float(window())] {
        let mut moved = layout.clone();
        moved.apply_with_permissions(Action::move_group(2, to.clone()), alone).unwrap_or_else(|e| panic!("{to:?}: {e}"));
        assert_eq!(column_of(&moved, 2).panels().count(), 1, "{to:?}");
    }

    let mut layout = columns();
    layout.apply(Action::move_group(2, Target::at(3, DockPlacement::group(true, None)))).unwrap();
    let mut saved = Workspace::new(layout);
    saved.reconcile(|_| true, alone, &Workspace::new(columns()));
    assert_eq!(column_of(saved.layout(), 2).panels().collect::<Vec<_>>(), [&2], "reconcile gives it a column of its own");
    assert_eq!(sorted(saved.layout()), [1, 2, 3, 4, 6]);
}

/// A panel that docks only in dock columns (a toolbar, photocraft#12517) refuses every placement that leaves it in a
/// frame of the docked tree: a split beside the canvas on any side and an edge of the docked area, so it never lies
/// across the window. A new dock, a column beside another and a float still take it, other panels still move while
/// one sits in a frame (only a new breach is refused), and reconcile moves a saved one into a dock column.
#[test]
fn a_panel_that_docks_only_in_columns_never_lands_in_a_frame() {
    let strip = |p: &u32| match p {
        2 => Permissions::ALL.shares_column(false).docks_outside_columns(false),
        1 => Permissions::PROTECTED.accepts_splits(true),
        _ => Permissions::ALL,
    };
    let layout = columns();
    let sides = [DockSide::Top, DockSide::Bottom, DockSide::Start, DockSide::End];
    let framed = sides.iter().map(|side| DockPlacement::Split(*side)).chain(sides.iter().map(|side| DockPlacement::Edge(*side)));
    for placement in framed {
        let mut moved = layout.clone();
        let action = Action::move_column(2, Target::at(1, placement.clone()));
        assert_eq!(moved.apply_with_permissions(action, strip), Err(DockError::NotAllowed), "{placement:?}");
        assert_eq!(moved, layout, "{placement:?}");
    }
    for to in [Target::new_dock(DockEdge::Start), Target::at(3, DockPlacement::column(true)), Target::float(window())] {
        let mut moved = layout.clone();
        moved.apply_with_permissions(Action::move_column(2, to.clone()), strip).unwrap_or_else(|e| panic!("{to:?}: {e}"));
        assert!(!matches!(moved.place(&2), Some(PanelPlace::Node(_))), "{to:?}");
    }
    // Without the right the same split takes it, so the refusal above is this right's.
    let mut split = layout.clone();
    split
        .apply_with_permissions(Action::move_column(2, Target::at(1, DockPlacement::Split(DockSide::Bottom))), |p: &u32| match p {
            2 => Permissions::ALL.shares_column(false),
            _ => Permissions::ALL,
        })
        .unwrap();
    assert!(matches!(split.place(&2), Some(PanelPlace::Node(_))));

    // A layout saved with the panel in a frame: other panels still move, and reconcile docks it in a column.
    let mut other = split.clone();
    other.apply_with_permissions(Action::move_group(6, Target::at(3, DockPlacement::column(false))), strip).unwrap();
    let mut saved = Workspace::new(split);
    saved.reconcile(|_| true, strip, &Workspace::new(columns()));
    assert!(matches!(saved.layout().place(&2), Some(PanelPlace::Dock { .. })), "reconcile docks it in a column: {:?}", saved.layout());
    assert_eq!(column_of(saved.layout(), 2).panels().collect::<Vec<_>>(), [&2]);
    assert_eq!(sorted(saved.layout()), [1, 2, 3, 4, 6]);
}

/// A location whose anchor, sibling and tab-before name `anchor`.
fn recorded(layout: &Layout<u32>, anchor: u32) -> craft_behavior::dock::Location<u32> {
    let mut location = layout.location(&5).unwrap();
    location.anchor = Some(anchor);
    location.sibling = vec![anchor];
    location.placement = DockPlacement::tab(Some(anchor));
    location
}

/// Every place of `workspace` that holds the panel `id`: the layout, the keys of the records and their locations.
fn mentions(workspace: &Workspace<u32>, id: u32) -> bool {
    let records = workspace.hidden().iter().chain(workspace.floated());
    let named = records.clone().any(|(panel, location)| {
        let before = matches!(&location.placement, DockPlacement::Tab { before: Some(p) } if *p == id);
        *panel == id || location.anchor == Some(id) || location.sibling.contains(&id) || before
    });
    named || workspace.layout().contains(&id)
}

/// A rename keeps the panel's place wherever the id sits (tab group, dock column, floating window, records and the
/// anchors of other records), refuses a missing source and a taken name, and leaves the workspace as it was then.
#[test]
fn a_renamed_panel_keeps_its_place_and_a_taken_name_changes_nothing() {
    for from in [11, 3, 7, 50, 51] {
        let layout = docked();
        let mut base = Workspace::default();
        base.replace(Workspace::from_parts(
            layout.clone(),
            vec![(50, recorded(&layout, from)), (52, recorded(&layout, 5))],
            vec![(51, recorded(&layout, from))],
        ));
        base.validate().unwrap();
        let swap = |panel: u32| if panel == from { 99 } else { panel };

        let mut renamed = base.clone();
        let (revision, generation) = (renamed.revision(), renamed.generation());
        renamed.rename(&from, 99).unwrap_or_else(|e| panic!("{from}: {e:?}"));
        let panels = |workspace: &Workspace<u32>| workspace.layout().panels().into_iter().copied().collect::<Vec<_>>();
        assert_eq!(panels(&renamed), panels(&base).into_iter().map(swap).collect::<Vec<_>>(), "{from}: the panel keeps its position");
        let keys = |records: &[(u32, _)]| records.iter().map(|(panel, _)| *panel).collect::<Vec<_>>();
        assert_eq!(keys(renamed.hidden()), keys(base.hidden()).into_iter().map(swap).collect::<Vec<_>>(), "{from}: hidden keys");
        assert_eq!(keys(renamed.floated()), keys(base.floated()).into_iter().map(swap).collect::<Vec<_>>(), "{from}: floated keys");
        assert!(!mentions(&renamed, from) && mentions(&renamed, 99), "{from}: no field holds the old id");
        renamed.validate().unwrap();
        assert!(renamed.revision() != revision && renamed.generation() == generation, "{from}: a rename is an edit");

        for (source, name, error) in [(40, 99, DockError::MissingPanel), (from, 4, DockError::DuplicatePanel), (from, 52, DockError::DuplicatePanel)]
        {
            let mut refused = base.clone();
            let revision = refused.revision();
            assert_eq!(refused.rename(&source, name), Err(error), "{from}: {source} to {name}");
            assert_eq!(refused, base, "{from}: a refused rename changes nothing");
            assert_eq!(refused.revision(), revision);
        }
    }
}

/// A stepped column (a toolbar's) keeps its step count docked, floating and through JSON, and its width moves only
/// by steps.
#[test]
fn a_stepped_column_keeps_its_step_count_and_refuses_a_width() {
    let mut layout = columns();
    assert_eq!(layout.apply(Action::set_column_steps(2, 0)), Err(DockError::InvalidGeometry));
    layout.apply(Action::set_column_steps(2, 2)).unwrap();
    assert_eq!(column_of(&layout, 2).steps, Some(2));
    let before = layout.clone();
    assert_eq!(layout.apply(Action::resize_column(2, 200.0)), Err(DockError::InvalidPlacement));
    assert_eq!(layout, before);
    let saved: Layout<u32> = serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
    assert_eq!(saved, layout);

    layout.apply(Action::move_column(2, Target::float(window()))).unwrap();
    assert!(floats(&layout, 2));
    assert_eq!(column_of(&layout, 2).steps, Some(2), "a floated stepped column keeps its steps");
    let saved: Layout<u32> = serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
    assert_eq!(saved, layout);
}

/// The names of the `pub fn` methods in `source` whose receiver is `&mut self`.
fn mutating_methods(source: &str) -> Vec<&str> {
    let mut names: Vec<&str> = source
        .split("pub fn ")
        .skip(1)
        .filter_map(|rest| {
            let name = &rest[..rest.find(|c: char| !(c.is_alphanumeric() || c == '_'))?];
            let receiver = rest[rest.find('(')? + 1..].trim_start();
            receiver.starts_with("&mut self").then_some(name)
        })
        .collect();
    names.sort_unstable();
    names
}

/// Every method that writes a workspace moves its revision, and only `replace` moves its generation. The trial reads
/// the workspace's source for its `&mut self` methods, so a new one fails here until it is walked.
#[test]
fn every_workspace_mutator_moves_the_revision() {
    let mut walked: Vec<&str> = Vec::new();
    let mut moves = |name: &'static str, edit: &dyn Fn(&mut Workspace<u32>)| {
        let mut workspace = Workspace::new(docked());
        let (revision, generation) = (workspace.revision(), workspace.generation());
        edit(&mut workspace);
        assert_ne!(workspace.revision(), revision, "`{name}` moves the revision");
        assert_eq!(workspace.generation() != generation, name == "replace", "only `replace` moves the generation, `{name}` included");
        walked.push(name);
    };
    moves("replace", &|workspace| workspace.replace(Workspace::new(columns())));
    moves("apply", &|workspace| drop(workspace.apply(Action::activate(6), false, allow).unwrap()));
    moves("apply_all", &|workspace| drop(workspace.apply_all([Action::close(5), Action::close(4)], false, allow).unwrap()));
    moves("set_visible", &|workspace| workspace.set_visible(5, false, None, false, allow).unwrap());
    moves("reconcile", &|workspace| workspace.reconcile(|panel| *panel != 5, allow, &Workspace::new(docked())));
    moves("raise_window_floor", &|workspace| workspace.raise_window_floor(1000));
    moves("rename", &|workspace| workspace.rename(&5, 99).unwrap());
    moves("forget_hidden", &|workspace| {
        workspace.apply(Action::close(5), false, allow).unwrap();
        let revision = workspace.revision();
        workspace.forget_hidden(|panel| *panel == 5);
        assert_ne!(workspace.revision(), revision, "`forget_hidden` moves the revision by itself");
    });
    walked.sort_unstable();
    assert_eq!(walked, mutating_methods(include_str!("../src/dock/workspace.rs")), "every `&mut self` method of `Workspace` is walked");

    let workspace = Workspace::new(docked());
    assert_ne!(workspace.clone().revision(), workspace.revision(), "a clone is a new source");
    let mut settled = Workspace::new(docked());
    let revision = settled.revision();
    settled.reconcile(|_| true, allow, &Workspace::new(docked()));
    assert_eq!(settled.revision(), revision, "a reconcile that changes nothing keeps the revision");
}

fn window_ids(workspace: &Workspace<u32>) -> Vec<u64> {
    workspace.layout().floating.iter().map(|window| window.id).collect()
}

/// Window ids come from a counter each layout owns: two workspaces edited side by side each keep their windows' ids
/// unique, a closed window's id is never drawn again, and a replacement's windows take ids the old layout never gave.
#[test]
fn window_ids_stay_unique_within_each_layout_and_are_never_reused() {
    let (mut a, mut b) = (Workspace::new(docked()), Workspace::new(docked()));
    for workspace in [&mut a, &mut b] {
        workspace.apply(Action::float(2, rect(10.0, 10.0, 200.0, 200.0)), false, allow).unwrap();
        workspace.apply(Action::float(5, rect(30.0, 30.0, 200.0, 200.0)), false, allow).unwrap();
        let mut ids = window_ids(workspace);
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 3, "three windows, three ids: {:?}", window_ids(workspace));
    }

    let seen = window_ids(&a);
    a.apply(Action::close(5), false, allow).unwrap();
    a.apply(Action::float(3, rect(50.0, 50.0, 200.0, 200.0)), false, allow).unwrap();
    let fresh: Vec<u64> = window_ids(&a).into_iter().filter(|id| !seen.contains(id)).collect();
    assert!(fresh.len() == 1 && fresh[0] > seen.iter().copied().max().unwrap(), "a new window takes a new id: {fresh:?} after {seen:?}");

    let held: Vec<u64> = seen.iter().chain(&fresh).copied().collect();
    a.replace(Workspace::new(docked()));
    let replaced = window_ids(&a);
    assert!(replaced.iter().all(|id| !held.contains(id)), "the replacement's window takes an id no earlier window had: {replaced:?} after {held:?}");

    let saved = r#"{"layout":{"root":null,"floating":[{"id":7,"panels":[1],"active":0,"rect":[0,0,100,100]},{"id":7,"panels":[2],"active":0,"rect":[0,0,100,100]},{"panels":[3],"active":0,"rect":[0,0,100,100]}]}}"#;
    let loaded: Workspace<u32> = serde_json::from_str(saved).unwrap();
    assert_eq!(window_ids(&loaded), [7, 8, 9], "a load keeps the first of a duplicate id and numbers the rest above every saved id");

    // A loaded layout draws above the ids it loaded with, not only the ones it drew: a closed window's id stays used.
    let saved = r#"{"layout":{"root":{"Tabs":{"panels":[4,5],"active":0}},"floating":[{"id":7,"panels":[1],"active":0,"rect":[0,0,100,100]},{"id":9,"panels":[3],"active":0,"rect":[0,0,100,100]}]}}"#;
    let mut loaded: Workspace<u32> = serde_json::from_str(saved).unwrap();
    loaded.apply(Action::close(3), false, allow).unwrap();
    loaded.apply(Action::float(4, rect(10.0, 10.0, 200.0, 200.0)), false, allow).unwrap();
    assert_eq!(window_ids(&loaded), [7, 10], "the new window does not take the closed window's id 9");

    // An undo brings back an older workspace whose counter is lower: raised to the floor the dock has shown, it draws
    // no id a later window had.
    let older = Workspace::new(docked());
    let mut later = older.clone();
    later.apply(Action::float(2, rect(10.0, 10.0, 200.0, 200.0)), false, allow).unwrap();
    let drawn: Vec<u64> = window_ids(&later).into_iter().filter(|id| !window_ids(&older).contains(id)).collect();
    let mut undone = older.clone();
    undone.raise_window_floor(later.layout().window_floor());
    undone.apply(Action::float(5, rect(30.0, 30.0, 200.0, 200.0)), false, allow).unwrap();
    assert!(window_ids(&undone).iter().all(|id| !drawn.contains(id)), "the undone workspace draws past {drawn:?}: {:?}", window_ids(&undone));

    // A saved id at the top of the range loads without overflow, and the windows still get unique ids.
    let saved = format!(
        r#"{{"layout":{{"root":null,"floating":[{{"id":{},"panels":[1],"active":0,"rect":[0,0,100,100]}},{{"panels":[2],"active":0,"rect":[0,0,100,100]}}]}}}}"#,
        u64::MAX
    );
    let loaded: Workspace<u32> = serde_json::from_str(&saved).unwrap();
    assert_eq!(window_ids(&loaded), [u64::MAX, 0], "a window without an id takes the least free one once the range above is used");
    let mut layout = loaded.layout().clone();
    let fresh = layout.fresh_window_id();
    assert!(!window_ids(&loaded).contains(&fresh), "a draw past the top of the range takes a free id: {fresh}");
}

/// Reveal shows a panel the layout already holds: in a column collapsed to icons the column opens and the panel's
/// tab is the group's active one.
#[test]
fn revealing_a_panel_in_a_collapsed_column_opens_the_column_with_the_panel_in_front() {
    let mut layout = docked();
    layout.apply(Action::set_iconic(2, true)).unwrap();
    assert_eq!(layout.panel_state(&2), PanelState::Open, "its tab is behind 3 and the column is collapsed");
    layout.apply(Action::reveal(2)).unwrap();
    assert!(!column_of(&layout, 2).iconic, "the column opens");
    assert_eq!(front(&layout, 2), 2, "and its tab is the group's active one");
    assert_eq!(layout.panel_state(&2), PanelState::Front);
}

/// Reveal of a panel in an expanded group selects its tab, in a column and in the docked tree alike.
#[test]
fn revealing_a_panel_takes_its_tab_to_the_front_of_its_group() {
    let mut layout = docked();
    assert_eq!(front(&layout, 3), 3, "the group shows its second tab");
    layout.apply(Action::reveal(2)).unwrap();
    assert_eq!(front(&layout, 2), 2, "the tab switches");
    assert_eq!(layout.panel_state(&2), PanelState::Front);
    assert_eq!(layout.panel_state(&3), PanelState::Open, "the panel it replaced is open behind it");

    let mut layout = docked();
    layout.apply(Action::reveal(11)).unwrap();
    let place = layout.place(&11).unwrap();
    let Some(Node::Tabs { active, .. }) = layout.node_of(&place) else { panic!("11 stays a tab node") };
    assert_eq!(*active, 0, "a tab of the docked tree is selected the same way");
}

/// Revealing a panel that already shows edits nothing at all.
#[test]
fn revealing_a_shown_panel_changes_nothing() {
    let mut layout = docked();
    let before = layout.clone();
    assert_eq!(layout.panel_state(&3), PanelState::Front);
    layout.apply(Action::reveal(3)).unwrap();
    assert_eq!(layout, before, "the whole layout is byte for byte what it was");

    let mut layout = columns();
    let before = layout.clone();
    layout.apply(Action::reveal(6)).unwrap();
    assert_eq!(layout, before, "a showing panel of a floating window changes nothing either");
}

/// Reveal opens only the panel's own column: other collapsed columns, the groups around it and the floating
/// window keep their state and sizes.
#[test]
fn revealing_a_panel_leaves_the_other_columns_and_the_rest_of_the_dock_as_they_are() {
    let mut layout = docked();
    layout.apply(Action::set_iconic(2, true)).unwrap();
    layout.apply(Action::set_iconic(5, true)).unwrap();
    let float_before = layout.floating.clone();
    layout.apply(Action::reveal(4)).unwrap();
    let columns = end_dock(&layout);
    assert!(!columns[0].iconic, "the panel's column opens");
    assert_eq!(columns[0].width, Some(180.0), "with the width the user gave it");
    assert!(columns[1].iconic, "the other collapsed column stays collapsed");
    assert_eq!(columns[1].width, Some(120.0), "with its width");
    assert_eq!(columns[0].groups[0].active_panel(), Some(&3), "its neighbour group keeps its active tab");
    assert_eq!(front(&layout, 4), 4);
    assert_eq!(layout.floating, float_before, "the floating window is untouched");
    assert_eq!(layout.panel_state(&1), PanelState::Front, "the docked tree is untouched");
}

/// A floating window's column is a column too: reveal opens a collapsed one, shows the panel, and keeps the
/// window's place and the edge its strip hung from.
#[test]
fn revealing_a_panel_in_a_collapsed_float_expands_the_window_and_shows_the_panel() {
    let mut layout = docked();
    layout.apply(Action::set_iconic(6, true)).unwrap();
    layout.apply(Action::move_floating_with_edge(6, window(), Some(DockEdge::End))).unwrap();
    assert_eq!(layout.panel_state(&6), PanelState::Open);
    layout.apply(Action::reveal(6)).unwrap();
    assert!(!column_of(&layout, 6).iconic, "the collapsed window opens");
    assert_eq!(front(&layout, 6), 6, "its tab comes to the front");
    assert_eq!(layout.panel_state(&6), PanelState::Front);
    assert_eq!(layout.floating[0].edge, Some(DockEdge::End), "the strip's edge survives the reveal");
    assert_eq!(layout.floating[0].rect, window(), "the window keeps its place");
}

/// A panel the layout does not hold is refused: closing and opening stay one call each, so a reveal never
/// silently re-places a closed panel.
#[test]
fn revealing_a_closed_panel_is_refused_and_changes_nothing() {
    let mut layout = docked();
    layout.apply(Action::close(5)).unwrap();
    let before = layout.clone();
    assert_eq!(layout.apply(Action::reveal(5)), Err(DockError::MissingPanel));
    assert_eq!(layout, before);
}

/// A group minimized to its tab strip hides all its panels: reveal expands the group as well as selecting
/// the tab, so the panel ends showing, and the group keeps the height the user gave it.
#[test]
fn revealing_a_panel_expands_its_minimized_group() {
    let mut layout = docked();
    layout.apply(Action::set_minimized(2, true)).unwrap();
    layout.apply(Action::resize_group(2, Some(120.0))).unwrap();
    assert_eq!(layout.panel_state(&2), PanelState::Open, "the group shows only its tab strip");
    layout.apply(Action::reveal(2)).unwrap();
    let group = layout.group(&layout.place(&2).unwrap()).unwrap();
    assert!(!group.minimized, "the group expands");
    assert_eq!(front(&layout, 2), 2, "and its tab is the active one");
    assert_eq!(group.height, Some(120.0), "the group keeps the height the user gave it");
    assert_eq!(layout.panel_state(&2), PanelState::Front);
}

/// A panel of the docked tree hidden as a closed accordion entry: reveal opens the entry, leaves the other
/// entries as they are, and ends with the panel showing.
#[test]
fn revealing_a_panel_opens_its_closed_accordion_entry() {
    let root = Node::stack(vec![StackEntry { panel: 11, open: false, height: Some(80.0) }, StackEntry { panel: 12, open: true, height: None }]);
    let mut layout = Layout::new(Some(root), Vec::new());
    assert_eq!(layout.panel_state(&11), PanelState::Open, "the closed entry");
    layout.apply(Action::reveal(11)).unwrap();
    let place = layout.place(&11).unwrap();
    let Some(Node::Stack { entries }) = layout.node_of(&place) else { panic!("11 stays an accordion entry") };
    assert!(entries[0].open, "the entry opens");
    assert_eq!(entries[0].height, Some(80.0), "and keeps its height");
    assert!(entries[1].open, "the entry that was open stays open");
    assert_eq!(layout.panel_state(&11), PanelState::Front);
}

/// Today's `Activate` keeps its meaning: it selects the tab but leaves the column collapsed, which is what the
/// Window menu's flyout path relies on. Reveal is the call that opens the column.
#[test]
fn activating_a_panel_in_a_collapsed_column_still_keeps_the_column_closed() {
    let mut layout = docked();
    layout.apply(Action::set_iconic(2, true)).unwrap();
    layout.apply(Action::activate(2)).unwrap();
    assert!(column_of(&layout, 2).iconic, "the column stays collapsed");
    assert_eq!(front(&layout, 2), 2, "the tab is selected under the closed column");
    assert_eq!(layout.panel_state(&2), PanelState::Open, "and the panel still does not show");
}

/// Today's `Workspace::set_visible` keeps its meaning too: showing a panel selects its tab and opens a minimized
/// group, but does not expand a column collapsed to icons.
#[test]
fn showing_a_panel_with_set_visible_still_leaves_a_collapsed_column_closed() {
    let mut workspace = Workspace::new(docked());
    workspace.apply(Action::set_iconic(2, true), false, allow).unwrap();
    workspace.set_visible(2, true, None, false, allow).unwrap();
    assert!(column_of(workspace.layout(), 2).iconic, "the column stays collapsed");
    assert_eq!(front(workspace.layout(), 2), 2, "the tab is selected");
}

#[test]
fn native_actions_record_restores_but_failed_transactions_keep_the_revision() {
    use craft_behavior::placement::Placement;
    let mut layout = Layout::new(None, vec![Floating::single(101, vec![1u32], 0, window())]);
    let before = layout.clone();
    let revision = layout.floating[0].native_revision();
    let receipt = before.floating[0].native_source().watch(0);
    layout.apply(Action::set_native(1, Some(Placement::new([300.0, 400.0], 1.0)))).unwrap();
    assert!(!receipt.accepted(), "a layout action leaves reports outstanding until installation");
    let mut live = Arc::new(Workspace::new(before.clone()));
    Workspace::install(&mut live, Arc::new(Workspace::new(layout.clone())));
    assert!(receipt.accepted(), "a snapshot observes the replacement when the workspace is installed");
    layout.apply(Action::set_native(1, None)).unwrap();
    assert_eq!(layout, before, "a restore preserves layout equality");
    assert_ne!(layout.floating[0].native_revision(), revision, "actions remain distinguishable after a restore");
    let snapshot = layout.clone();
    let receipt = snapshot.floating[0].native_source().watch(0);
    assert!(layout.apply_all([Action::set_native(1, None), Action::set_native(999, None)], |_| Permissions::ALL).is_err());
    assert!(!receipt.accepted(), "a rejected layout batch leaves the snapshot untouched");
    let mut workspace = Workspace::new(layout);
    let revision = workspace.layout().floating[0].native_revision();
    assert!(workspace.apply_all([Action::set_native(1, None), Action::set_native(999, None)], false, |_| Permissions::ALL).is_err());
    assert_eq!(workspace.layout().floating[0].native_revision(), revision, "a failed batch acknowledges no actions");
    assert!(!receipt.accepted(), "a rejected workspace batch leaves the snapshot untouched");
    let saved = serde_json::to_string(&workspace).unwrap();
    let loaded: Workspace<u32> = serde_json::from_str(&saved).unwrap();
    assert_eq!(loaded, workspace, "the transient revision changes no saved layout");
}

#[test]
fn reidentified_float_has_independent_native_report_receipts() {
    let first = Floating::single(101, vec![1u32], 0, window());
    let same = first.clone().with_id(first.id);
    let mut second = first.clone().with_id(102);
    second.column = Floating::single(102, vec![2], 0, window()).column;
    let mut third = second.clone();
    third.id = 103;
    third.column = Floating::single(103, vec![3], 0, window()).column;
    let first_receipt = first.native_source().watch(0);
    let same_receipt = same.native_source().watch(0);
    let second_receipt = second.native_source().watch(0);
    let third_receipt = third.native_source().watch(0);
    let mut live = Arc::new(Workspace::new(Layout::new(None, vec![first, second, third])));
    let mut candidate = Arc::clone(&live);
    assert!(Arc::make_mut(&mut candidate).apply(Action::set_native(999, None), false, allow).is_err());
    Workspace::install(&mut live, candidate);
    assert!(!first_receipt.accepted() && !second_receipt.accepted(), "a rejected edit supersedes neither window");

    let mut candidate = Arc::clone(&live);
    Arc::make_mut(&mut candidate).apply(Action::set_native(1, None), false, allow).unwrap();
    Workspace::install(&mut live, candidate);
    assert!(first_receipt.accepted() && same_receipt.accepted(), "same-window snapshots observe installation");
    assert!(!second_receipt.accepted(), "the second window still has its own outstanding report");
    let mut candidate = Arc::clone(&live);
    Arc::make_mut(&mut candidate).apply(Action::set_native(2, None), false, allow).unwrap();
    Workspace::install(&mut live, candidate);
    assert!(second_receipt.accepted() && !third_receipt.accepted(), "writing an ID directly also separates the receipts");

    let mut layout = live.layout().clone();
    layout.floating[2].native = Some(craft_behavior::placement::Placement::new([300.0, 400.0], 1.0));
    Workspace::install(&mut live, Arc::new(Workspace::new(layout)));
    assert!(third_receipt.accepted(), "installing a direct placement edit acknowledges its window's report");
}

#[test]
fn copies_of_a_workspace_in_two_dock_areas_keep_separate_native_report_receipts() {
    use craft_behavior::placement::Placement;
    let (first_dock, second_dock) = (11, 22);
    let shared = Workspace::new(Layout::new(None, vec![Floating::single(101, vec![1u32], 0, window())]));
    let (first, second) = (Arc::new(shared.clone()), Arc::new(shared));
    let first_receipt = first.layout().floating[0].native_source().watch(first_dock);
    let second_receipt = second.layout().floating[0].native_source().watch(second_dock);
    let snapshot_receipt = Workspace::clone(&first).layout().floating[0].native_source().watch(first_dock);

    let mut candidate = Arc::clone(&first);
    assert!(Arc::make_mut(&mut candidate).apply(Action::set_native(999, None), false, allow).is_err());
    first.acknowledge_native_changes(&candidate, Some(first_dock));
    assert!(!first_receipt.accepted() && !second_receipt.accepted(), "an unchanged placement supersedes no report");

    let mut candidate = Arc::clone(&first);
    Arc::make_mut(&mut candidate).apply(Action::set_native(1, Some(Placement::new([300.0, 400.0], 1.0))), false, allow).unwrap();
    first.acknowledge_native_changes(&candidate, Some(first_dock));
    assert!(first_receipt.accepted(), "the installing area's report is acknowledged");
    assert!(snapshot_receipt.accepted(), "a snapshot of the same area shares its receipt");
    assert!(!second_receipt.accepted(), "the other area's report on its own copy stays outstanding");

    let mut candidate = Arc::clone(&second);
    Arc::make_mut(&mut candidate).apply(Action::set_native(1, Some(Placement::new([300.0, 400.0], 1.0))), false, allow).unwrap();
    let mut live = Arc::clone(&second);
    Workspace::install(&mut live, candidate);
    assert!(second_receipt.accepted(), "an installation without an area acknowledges every area's report");
}

/// A panel floated to a rect with no size floats there: a window that fits its content takes only its place from the
/// rect (`PanelSpec::float_fits_content`). An inverted rect is still refused.
#[test]
fn a_panel_floats_at_a_place_with_no_size_and_not_at_an_inverted_rect() {
    let mut layout = docked();
    layout.apply(Action::move_panel(4, Target::float(rect(200.0, 150.0, 0.0, 0.0)))).unwrap();
    assert!(floats(&layout, 4), "the panel floats at the place");
    layout.validate().unwrap();
    let mut inverted = docked();
    assert_eq!(inverted.apply(Action::move_panel(4, Target::float(rect(200.0, 150.0, -1.0, 10.0)))), Err(DockError::InvalidGeometry));
}

/// A canvas (9) with the rows 1 and 2 under it, and what makes 9 the canvas.
fn rows_under_canvas() -> (Layout<u32>, impl Fn(&u32) -> Permissions + Copy) {
    let rows = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![1, 3], 0), Node::tabs(vec![2], 0));
    let root = Node::split(Axis::Y, SplitSize::Ratio(0.4), Node::tabs(vec![9], 0), rows);
    (Layout::new(Some(root), Vec::new()), |panel: &u32| if *panel == 9 { Permissions::PROTECTED } else { Permissions::ALL })
}

/// A row under the canvas with another row below it minimizes, is saved so and opens again as it was. The lowest row
/// and the canvas have no minimized state (storytold/photocraft#28302).
#[test]
fn a_row_under_the_canvas_minimizes_over_another_row() {
    let (mut layout, rights) = rows_under_canvas();
    let open = layout.clone();
    for panel in [2, 9] {
        assert_eq!(layout.apply_with_permissions(Action::set_minimized(panel, true), rights), Err(DockError::InvalidPlacement));
    }
    layout.apply_with_permissions(Action::set_minimized(1, true), rights).unwrap();
    assert!(layout.minimized(&1));
    assert_eq!(layout.panel_state(&1), PanelState::Open, "only its tab shows");
    let saved = serde_json::to_string(&layout).unwrap();
    assert_eq!(serde_json::from_str::<Layout<u32>>(&saved).unwrap(), layout);
    // Without the row below it, it stays minimized and still opens.
    let mut alone = layout.clone();
    alone.apply_with_permissions(Action::close(2), rights).unwrap();
    assert!(alone.minimized(&1));
    alone.apply_with_permissions(Action::set_minimized(1, false), rights).unwrap();
    assert!(!alone.minimized(&1));
    // A panel dropped beside it leaves no row to minimize.
    let mut beside = layout.clone();
    beside.apply_with_permissions(Action::move_beside(3, 1, DockPlacement::Split(DockSide::End)), rights).unwrap();
    assert!(!beside.minimized(&1));
    layout.apply_with_permissions(Action::set_minimized(1, false), rights).unwrap();
    assert_eq!(layout, open);
}

/// A minimized row dropped at another row position under the canvas stays minimized; one dropped beside another panel
/// opens.
#[test]
fn a_minimized_row_moved_to_another_row_position_keeps_its_state() {
    let rows = Node::split(Axis::Y, SplitSize::Ratio(0.4), tabs(&[1], 0), Node::split(Axis::Y, SplitSize::Ratio(0.5), tabs(&[2], 0), tabs(&[3], 0)));
    let root = Node::split(Axis::Y, SplitSize::Ratio(0.3), tabs(&[9], 0), rows);
    let rights = |panel: &u32| if *panel == 9 { Permissions::PROTECTED } else { Permissions::ALL };
    let mut layout = Layout::new(Some(root), Vec::new());
    layout.apply_with_permissions(Action::set_minimized(1, true), rights).unwrap();
    for placement in [DockPlacement::Split(DockSide::Top), DockPlacement::Split(DockSide::Bottom)] {
        let mut moved = layout.clone();
        moved.apply_with_permissions(Action::move_group(1, Target::at(3, placement)), rights).unwrap();
        assert!(moved.minimized(&1), "the row keeps its state at its new place");
    }
    let mut beside = layout.clone();
    beside.apply_with_permissions(Action::move_group(1, Target::at(3, DockPlacement::Split(DockSide::End))), rights).unwrap();
    assert!(!beside.minimized(&1), "beside another panel it is no row");
}

/// A hidden panel that comes back beside a minimized row opens the row, as a drop beside it does.
#[test]
fn a_panel_reopened_beside_a_minimized_row_opens_it() {
    let upper = Node::split(Axis::X, SplitSize::Ratio(0.5), tabs(&[1], 0), tabs(&[3], 0));
    let rows = Node::split(Axis::Y, SplitSize::Ratio(0.5), upper, tabs(&[2], 0));
    let root = Node::split(Axis::Y, SplitSize::Ratio(0.4), tabs(&[9], 0), rows);
    let rights = |panel: &u32| if *panel == 9 { Permissions::PROTECTED } else { Permissions::ALL };
    let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
    workspace.set_visible(3, false, None, false, rights).unwrap();
    workspace.apply(Action::set_minimized(1, true), false, rights).unwrap();
    assert!(workspace.layout().minimized(&1));
    workspace.set_visible(3, true, None, false, rights).unwrap();
    assert!(workspace.layout().contains(&3));
    assert!(!workspace.layout().minimized(&1), "the row has a panel beside it again");
}

/// A panel that shares no column, saved as a tab of a minimized row, goes beside the row when reconcile gives it a
/// frame of its own: the row opens, as after a drop there.
#[test]
fn a_row_that_reconcile_puts_a_panel_beside_opens() {
    let (mut layout, rights) = rows_under_canvas();
    layout.apply_with_permissions(Action::set_minimized(1, true), rights).unwrap();
    let alone = |panel: &u32| if *panel == 3 { Permissions::ALL.shares_column(false) } else { rights(panel) };
    let mut saved = Workspace::new(layout.clone());
    saved.reconcile(|_| true, alone, &Workspace::new(layout));
    assert_ne!(saved.layout().place(&3), saved.layout().place(&1), "the panel has a frame of its own");
    assert!(!saved.layout().minimized(&1), "beside it the group is no row under the canvas");
}

/// A lock takes rights away without making a canvas of a panel: with a row that takes no tabs, the upper one or the one
/// below it, the upper row still minimizes while the workspace is locked and stays minimized through a resize, and
/// through a panel reopening in the row below.
#[test]
fn a_lock_makes_no_canvas_of_a_row_that_takes_no_tabs() {
    assert!(!Permissions::ALL.accepts_tabs(false).locked().locked().is_protected());
    assert!(Permissions::PROTECTED.locked().is_protected());
    for tabless in [1, 2] {
        let rows = Node::split(Axis::Y, SplitSize::Ratio(0.5), tabs(&[1], 0), tabs(&[2, 3], 0));
        let root = Node::split(Axis::Y, SplitSize::Ratio(0.4), tabs(&[9], 0), rows);
        let rights = move |panel: &u32| match *panel {
            9 => Permissions::PROTECTED,
            panel if panel == tabless => Permissions::ALL.accepts_tabs(false),
            _ => Permissions::ALL,
        };
        let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
        workspace.set_visible(3, false, None, false, rights).unwrap();
        workspace.apply(Action::set_minimized(1, true), true, rights).expect("the row minimizes while locked");
        workspace.apply(Action::resize_split(vec![], SplitSize::Ratio(0.5)), true, rights).unwrap();
        assert!(workspace.layout().minimized(&1), "a resize keeps the row minimized: {tabless}");
        workspace.set_visible(3, true, None, true, rights).unwrap();
        assert!(workspace.layout().contains(&3));
        assert!(workspace.layout().minimized(&1), "a panel reopening elsewhere keeps the row minimized: {tabless}");
    }
}

/// A frame made of a group from a column lands open, and so does one made of a minimized row where no panel is a canvas
/// that could tell a row from any other frame; a minimized row split side by side opens there too.
#[test]
fn a_minimized_group_lands_open_where_it_is_no_row() {
    let column = Column::new(vec![Group::new(vec![4], 0)]);
    let (mut layout, rights) = rows_under_canvas();
    layout.apply_with_permissions(Action::set_minimized(1, true), rights).unwrap();
    let rows = layout.root.take().unwrap();
    layout.root = Some(Node::split(Axis::X, SplitSize::Ratio(0.8), rows, Node::dock(DockEdge::End, vec![column])));
    layout.apply_with_permissions(Action::set_minimized(4, true), rights).unwrap();
    for placement in [DockPlacement::Split(DockSide::End), DockPlacement::Split(DockSide::Bottom), DockPlacement::Edge(DockSide::Bottom)] {
        let to = || Action::move_group(4, Target::at(2, placement.clone()));
        let (mut plain, mut under) = (layout.clone(), layout.clone());
        plain.apply(to()).unwrap();
        under.apply_with_permissions(to(), rights).unwrap();
        assert!(!plain.minimized(&4) && !under.minimized(&4), "a column's group lands open: {placement:?}");
    }
    for placement in [DockPlacement::Split(DockSide::End), DockPlacement::Split(DockSide::Bottom), DockPlacement::Edge(DockSide::Bottom)] {
        let mut moved = layout.clone();
        moved.apply(Action::move_group(1, Target::at(2, placement.clone()))).unwrap();
        assert!(!moved.minimized(&1), "a moved row lands open without a canvas: {placement:?}");
    }
    let mut beside = layout.clone();
    beside.apply(Action::move_beside(2, 1, DockPlacement::Split(DockSide::End))).unwrap();
    assert!(!beside.minimized(&1), "a panel put beside the row leaves it no row");
}
