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

/// Panels that only the default layout has go behind the tabs that the loaded one shows, in a frame, a dock column
/// and a floating window. One that cannot close shows, and so does one with a group of its own. In a window that is
/// new as a whole, the default's tab shows.
#[test]
fn reconcile_keeps_the_selected_tabs_in_front_of_new_panels() {
    let default = Workspace::new(docked());
    let shown = |new: &[u32], permissions: &dyn Fn(&u32) -> Permissions| {
        let mut old = docked();
        for panel in new {
            old.apply(Action::close(*panel)).unwrap();
        }
        let mut workspace = Workspace::from_parts(old, Vec::new(), Vec::new());
        workspace.reconcile(|_| true, permissions, &default);
        workspace.validate().unwrap();
        let layout = workspace.layout();
        for tabs in [[2, 3], [6, 7], [11, 12]] {
            assert_eq!(group_members(layout, tabs[0]), tabs);
        }
        ALL.into_iter().filter(|p| layout.panel_state(p) == PanelState::Front).collect::<Vec<_>>()
    };
    let fixed = |p: &u32| Permissions::ALL.closable(![3, 7, 12].contains(p));
    assert_eq!(shown(&[3, 5, 7, 12], &allow), [1, 2, 4, 5, 6, 8, 11]);
    assert_eq!(shown(&[3, 5, 7, 12], &fixed), [1, 3, 4, 5, 7, 8, 12]);
    assert_eq!(shown(&[6, 7, 8], &allow), [1, 3, 4, 5, 7, 8, 12]);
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

/// Restoring the sizes of resizes brings back each one, those the user never set included, and keeps the edits made
/// beside them and the generation.
#[test]
fn restored_sizes_keep_the_other_edits() {
    let accordion = Node::stack(vec![StackEntry::new(21), StackEntry::new(22)]);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.2), accordion, docked().root.unwrap());
    let start = Workspace::new(Layout::new(Some(root), docked().floating));
    let resizes = [
        Action::resize_stack(21, Some(75.0)),
        Action::resize_group(22, Some(85.0)),
        Action::resize_group(2, Some(140.0)),
        Action::resize_flyout_height(2, Some(210.0)),
        Action::resize_flyout_width(2, Some(220.0)),
        Action::move_flyout_top(2, Some(30.0)),
        Action::resize_column(2, 250.0),
        Action::resize_iconic(2, Some(60.0)),
        Action::set_column_steps(5, 2),
    ];
    let mut kept = start.clone();
    kept.apply_all([Action::activate(2), Action::resize_group(4, Some(90.0))], false, allow).unwrap();
    for resize in &resizes {
        let mut resized = kept.clone();
        resized.apply(resize.clone(), false, allow).unwrap();
        assert_ne!(resized, kept, "{resize:?} changes the workspace");
        resized.restore_sizes(&start, std::slice::from_ref(resize));
        assert_eq!(resized, kept, "{resize:?} goes back alone");
    }
    let mut resized = kept.clone();
    resized.apply_all(resizes.clone(), false, allow).unwrap();
    let generation = resized.generation();
    resized.restore_sizes(&start, &resizes);
    assert_eq!(resized, kept);
    assert_eq!(resized.generation(), generation, "it is an edit");

    let revision = resized.revision();
    resized.restore_sizes(&start, &[Action::activate(3), Action::resize_group(99, None), Action::resize_column(6, 300.0)]);
    assert_eq!(resized, kept, "other actions, missing panels and the width of a floating window are skipped");
    assert_eq!(resized.revision(), revision, "nothing was written");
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
    set.reserved = vec!["Focus Room".to_owned()];
    assert_eq!(set.check_name(" focus room"), Err(WorkspaceError::NameTaken), "the app reserves the name");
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

/// A name is refused for the first rule it breaks and kept as typed (storytold/photocraft#29159); a stored one stays.
#[test]
fn a_workspace_name_refuses_some_characters_and_keeps_its_spaces() {
    let mut set: WorkspaceSet<u32> = WorkspaceSet::new(vec![NamedWorkspace::new("painting", "Painting", Workspace::default())]).reserved(["Kept"]);
    let save = |set: &mut WorkspaceSet<u32>, name: &str| set.save(name, Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE);
    for name in ["a&b", "a/b", "a:b", "a\\b", "a.b/c", "a*b&c"] {
        assert_eq!(save(&mut set, name), Err(WorkspaceError::SpecialCharacters), "{name}");
    }
    for name in ["a*b.c", " .", "Painting."] {
        assert_eq!(save(&mut set, name), Err(WorkspaceError::Period), "{name}");
    }
    assert_eq!(save(&mut set, "   "), Err(WorkspaceError::EmptyName));
    assert_eq!(save(&mut set, " painting "), Err(WorkspaceError::NameTaken));
    assert_eq!(save(&mut set, " kept "), Err(WorkspaceError::NameTaken));
    assert!(set.saved.is_empty(), "a refused name saves nothing");

    let id = save(&mut set, "Mine").unwrap();
    assert_ne!(save(&mut set, "\u{2028} Mine \n"), Ok(id), "a name with spaces around it is another name");
    save(&mut set, "a*?\"<>|").unwrap();
    for stored in ["a&b.", "Kept"] {
        set.save_stored(stored, Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    }
    let names: Vec<&str> = set.saved.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, ["Mine", " Mine ", "a*?\"<>|", "a&b.", "Kept"]);

    // A stored name with a control character at an end (the earlier trim kept it) stays its own workspace: a save under
    // it updates it and leaves the plain name's layout and edit alone.
    let plain = set.saved[0].id.clone();
    let legacy = set.save_stored("\u{1}Mine", Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    assert_ne!(legacy, plain);
    set.edited.insert(plain.clone(), Workspace::default());
    assert_eq!(save(&mut set, "\u{1}Mine"), Ok(legacy));
    assert!(set.edited.contains_key(&plain), "the plain name's edit is kept");
    assert_eq!(set.saved.iter().filter(|w| w.name.contains("Mine")).count(), 3, "no name took another's place");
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

/// Panels with `side_edge_columns` dropped at a side edge of the docked area take a dock column (photocraft#28295): the
/// innermost of that edge's dock, or a new dock where the edge has none, outside a row below the canvas. It collapses
/// to icons, closes and comes back as one. Without the permission, at the top and bottom, and where a frame stands
/// between the canvas and the dock, the drop still adds a frame.
#[test]
fn a_side_edge_drop_makes_a_dock_column_for_panels_that_ask_for_one() {
    let policy = |p: &u32| match p {
        1 => Permissions::PROTECTED,
        8 => Permissions::ALL,
        _ => Permissions::ALL.side_edge_columns(true),
    };
    let edge = |panel: u32, side: DockSide| Action::move_group(panel, Target::at(1, DockPlacement::Edge(side)));
    let node = |layout: &Layout<u32>, panel: u32| matches!(layout.place(&panel), Some(PanelPlace::Node(_)));

    let mut layout = docked();
    layout.apply_with_permissions(edge(6, DockSide::End), policy).unwrap();
    assert_eq!(end_dock(&layout).last().unwrap().panels().collect::<Vec<_>>(), [&6, &7], "innermost, with its tabs");
    assert_eq!(end_dock(&layout).len(), 3);
    layout.apply_with_permissions(edge(4, DockSide::Start), policy).unwrap();
    let start = layout.dock_path(DockEdge::Start).unwrap();
    assert_eq!(start.len(), 1, "a new dock beside everything else, past the row below the canvas: {layout:?}");
    layout.apply_with_permissions(edge(5, DockSide::Start), policy).unwrap();
    let Some(PanelPlace::Dock { path, column: 1, .. }) = layout.place(&5) else { panic!("inside the column before it: {layout:?}") };
    assert_eq!(path, layout.dock_path(DockEdge::Start).unwrap());

    layout.apply_with_permissions(Action::set_iconic(5, true), policy).unwrap();
    assert!(column_of(&layout, 5).iconic && !column_of(&layout, 4).iconic);
    let kept = layout.clone();
    layout.apply_with_permissions(edge(5, DockSide::Start), policy).unwrap();
    assert_eq!(layout, kept, "the innermost column dropped on its own edge stays");
    let mut workspace = Workspace::new(layout);
    workspace.apply(Action::close(5), false, policy).unwrap();
    workspace.apply(Action::open(5, None), false, policy).unwrap();
    assert_eq!(workspace.layout(), &kept, "it comes back to its column");

    for (panel, side) in [(8, DockSide::Start), (6, DockSide::Bottom), (6, DockSide::Top)] {
        let mut framed = docked();
        framed.apply_with_permissions(edge(panel, side), policy).unwrap();
        assert!(node(&framed, panel), "{panel} at {side:?}: {framed:?}");
    }

    // A layout saved with a frame beside the canvas: the edge between them keeps adding frames, the other makes a column.
    let mut old = docked();
    old.apply(Action::move_group(5, Target::at(1, DockPlacement::Edge(DockSide::Start)))).unwrap();
    assert!(node(&old, 5));
    let mut inside = old.clone();
    inside.apply_with_permissions(edge(6, DockSide::Start), policy).unwrap();
    assert!(node(&inside, 6), "{inside:?}");
    old.apply_with_permissions(edge(6, DockSide::End), policy).unwrap();
    assert!(!node(&old, 6) && node(&old, 5), "{old:?}");
}

/// A column at the theme's width moved to the side edge it stands at keeps that width instead of its neighbour's.
#[test]
fn a_column_moved_to_its_own_side_edge_keeps_its_width() {
    let columns = vec![Column::new(vec![g(&[2], 0)]).with_width(180.0), Column::new(vec![g(&[5], 0)])];
    let split = Node::split(Axis::X, SplitSize::FixedSecond(300.0), tabs(&[1], 0), Node::dock(DockEdge::End, columns));
    let before = Layout::new(Some(split), Vec::new());
    let policy = |p: &u32| if *p == 1 { Permissions::PROTECTED } else { Permissions::ALL.side_edge_columns(true) };
    let edge = || DockPlacement::Edge(DockSide::End);
    let to = || Target::at(1, edge());
    for action in [Action::move_beside(5, 1, edge()), Action::open_at(5, 1, edge()), Action::move_group(5, to()), Action::move_column(5, to())] {
        let mut layout = before.clone();
        layout.apply_with_permissions(action, policy).unwrap();
        assert_eq!(layout, before);
    }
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
    moves("restore_sizes", &|workspace| {
        let (start, resize) = (workspace.clone(), Action::resize_group(2, Some(140.0)));
        workspace.apply(resize.clone(), false, allow).unwrap();
        let revision = workspace.revision();
        workspace.restore_sizes(&start, &[resize]);
        assert_ne!(workspace.revision(), revision, "`restore_sizes` moves the revision by itself");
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

/// Canvas 1 over the rows 2 and 3, nested either way, with a share beside a length: closing a row leaves the other at
/// its height, and reopening brings the arrangement back (photocraft#28303).
#[test]
fn a_closed_row_below_the_canvas_gives_its_height_to_the_canvas() {
    let (area, gap) = (804.0, 4.0);
    // 440 for the canvas, 160 and 196 for the rows and two gaps.
    let heights = [160.0, 196.0];
    let above = Node::split(Axis::Y, SplitSize::Ratio(440.0 / 600.0), tabs(&[1], 0), tabs(&[2], 0));
    let nested_above = Node::split(Axis::Y, SplitSize::FixedSecond(196.0), above, tabs(&[3], 0));
    let below = Node::split(Axis::Y, SplitSize::FixedSecond(196.0), tabs(&[2], 0), tabs(&[3], 0));
    let nested_below = Node::split(Axis::Y, SplitSize::Ratio(440.0 / 800.0), tabs(&[1], 0), below);
    let permissions = |panel: &u32| if *panel == 1 { Permissions::PROTECTED.accepts_splits(true) } else { Permissions::ALL };
    let height_left = |workspace: &Workspace<u32>| match workspace.layout().root.as_ref().unwrap() {
        Node::Split { size: SplitSize::Ratio(ratio), .. } => (area - gap) * (1.0 - ratio),
        Node::Split { size: SplitSize::FixedSecond(height), .. } => *height,
        other => panic!("{other:?}"),
    };
    for (name, root) in [("above", nested_above), ("below", nested_below)] {
        for (closed, left) in [(2, heights[1]), (3, heights[0])] {
            let mut workspace = Workspace::new(Layout::new(Some(root.clone()), Vec::new()));
            workspace.note_row_heights(
                0,
                area,
                gap,
                vec![(1, 440.0, [120.0, f32::INFINITY]), (2, heights[0], [60.0, f32::INFINITY]), (3, heights[1], [60.0, f32::INFINITY])],
            );
            workspace.apply(Action::close(closed), false, permissions).unwrap();
            assert!((height_left(&workspace) - left).abs() < 0.01, "{name}: closing {closed} leaves {}", height_left(&workspace));
            let saved = serde_json::to_string(&workspace).unwrap();
            let back: Workspace<u32> = serde_json::from_str(&saved).unwrap();
            assert_eq!(back, workspace, "the height is saved with the closed panel");
            workspace.set_visible(closed, true, None, false, permissions).unwrap();
            workspace.apply(Action::close(5 - closed), false, permissions).unwrap();
            let own = heights[(closed - 2) as usize];
            assert!((height_left(&workspace) - own).abs() < 0.01, "{name}: {closed} came back {} high", height_left(&workspace));
        }
    }
}

const ROW_AREA: f32 = 804.0;
const ROW_GAP: f32 = 4.0;

/// Canvas 1 over the rows `first` and `second`, nested either way: `(canvas, first)` above `second`, and `canvas` above
/// `(first, second)`. The inner split holds 196 for `second`, and the canvas 440.
fn row_nestings(first: Node<u32>, second: Node<u32>) -> [(&'static str, Node<u32>); 2] {
    let above = Node::split(Axis::Y, SplitSize::Ratio(440.0 / 600.0), tabs(&[1], 0), first.clone());
    let nested_above = Node::split(Axis::Y, SplitSize::FixedSecond(196.0), above, second.clone());
    let below = Node::split(Axis::Y, SplitSize::FixedSecond(196.0), first, second);
    let nested_below = Node::split(Axis::Y, SplitSize::Ratio(440.0 / 800.0), tabs(&[1], 0), below);
    [("above", nested_above), ("below", nested_below)]
}

fn row_permissions(panel: &u32) -> Permissions {
    if *panel == 1 { Permissions::PROTECTED.accepts_splits(true) } else { Permissions::ALL }
}

/// The height each group of `workspace`'s docked tree is drawn at when its vertical splits have no limits.
fn drawn_heights(workspace: &Workspace<u32>) -> Vec<(u32, f32)> {
    fn walk(node: &Node<u32>, total: f32, out: &mut Vec<(u32, f32)>) {
        match node {
            Node::Split { axis: Axis::Y, size, first, second, .. } => {
                let available = total - ROW_GAP;
                let top = match size {
                    SplitSize::Ratio(ratio) => available * ratio,
                    SplitSize::FixedFirst(length) => *length,
                    SplitSize::FixedSecond(length) => available - length,
                };
                walk(first, top, out);
                walk(second, available - top, out);
            }
            Node::Tabs { panels, .. } => out.push((panels[0], total)),
            other => panic!("{other:?}"),
        }
    }
    let mut out = Vec::new();
    walk(workspace.layout().root.as_ref().unwrap(), ROW_AREA, &mut out);
    out
}

/// Notes the heights the groups are drawn at, with at least 120 for the canvas and 60 for a row.
fn note(workspace: &Workspace<u32>) {
    let groups = drawn_heights(workspace).into_iter().map(|(panel, height)| (panel, height, [if panel == 1 { 120.0 } else { 60.0 }, f32::INFINITY]));
    workspace.note_row_heights(0, ROW_AREA, ROW_GAP, groups.collect());
}

fn assert_heights(workspace: &Workspace<u32>, expected: &[(u32, f32)], case: &str) {
    for (panel, height) in expected {
        assert!((drawn_height(workspace, *panel) - height).abs() < 0.01, "{case}: {panel} in {:?}", drawn_heights(workspace));
    }
}

fn drawn_height(workspace: &Workspace<u32>, panel: u32) -> f32 {
    drawn_heights(workspace).into_iter().find(|(p, _)| *p == panel).map_or(f32::NAN, |(_, height)| height)
}

/// A two-tab row below the canvas: closing both tabs one by one and reopening the first one closed brings the row
/// back at its height, and the other row keeps its own.
#[test]
fn reopening_the_other_tab_of_a_closed_row_keeps_the_rows_heights() {
    for (name, root) in row_nestings(tabs(&[2, 4], 0), tabs(&[3], 0)) {
        let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
        workspace.note_row_heights(
            0,
            ROW_AREA,
            ROW_GAP,
            vec![
                (1, 440.0, [120.0, f32::INFINITY]),
                (2, 160.0, [60.0, f32::INFINITY]),
                (4, 160.0, [60.0, f32::INFINITY]),
                (3, 196.0, [60.0, f32::INFINITY]),
            ],
        );
        workspace.apply(Action::close(4), false, row_permissions).unwrap();
        workspace.apply(Action::close(2), false, row_permissions).unwrap();
        workspace.set_visible(4, true, None, false, row_permissions).unwrap();
        for (panel, height) in [(1, 440.0), (4, 160.0), (3, 196.0)] {
            assert!((drawn_height(&workspace, panel) - height).abs() < 0.01, "{name}: {panel} is {} high", drawn_height(&workspace, panel));
        }
    }
}

/// The rows below the canvas nest either way, and the remaining row was resized while the other was closed: reopening
/// gives the reopened row its height and the remaining one the height it has.
#[test]
fn reopening_a_row_after_the_remaining_row_was_resized_keeps_both_heights() {
    for (name, root) in row_nestings(tabs(&[2], 0), tabs(&[3], 0)) {
        let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
        workspace.note_row_heights(
            0,
            ROW_AREA,
            ROW_GAP,
            vec![(1, 440.0, [120.0, f32::INFINITY]), (2, 160.0, [60.0, f32::INFINITY]), (3, 196.0, [60.0, f32::INFINITY])],
        );
        workspace.apply(Action::close(2), false, row_permissions).unwrap();
        workspace.note_row_heights(
            0,
            ROW_AREA,
            ROW_GAP,
            vec![(1, ROW_AREA - ROW_GAP - 300.0, [120.0, f32::INFINITY]), (3, 300.0, [60.0, f32::INFINITY])],
        );
        workspace.set_visible(2, true, None, false, row_permissions).unwrap();
        for (panel, height) in [(1, ROW_AREA - 2.0 * ROW_GAP - 460.0), (2, 160.0), (3, 300.0)] {
            assert!((drawn_height(&workspace, panel) - height).abs() < 0.01, "{name}: {panel} is {} high", drawn_height(&workspace, panel));
        }
    }
}

/// Closing one row with Close Group, which gives the room to its neighbours, and the other with Close Panel, which gives
/// it to the canvas: every height is back when both rows are, in every order.
#[test]
fn rows_closed_as_a_group_and_as_a_panel_reopen_at_their_heights() {
    for (name, root) in row_nestings(tabs(&[2], 0), tabs(&[3], 0)) {
        for (group, group_first, reopened) in
            [2, 3].into_iter().flat_map(|g| [true, false].map(|f| (g, f))).flat_map(|(g, f)| [[2, 3], [3, 2]].map(|r| (g, f, r)))
        {
            let mut workspace = Workspace::new(Layout::new(Some(root.clone()), Vec::new()));
            note(&workspace);
            let mut closes = [Action::close_group(group), Action::close(5 - group)];
            if !group_first {
                closes.reverse();
            }
            for close in closes {
                workspace.apply(close, false, row_permissions).unwrap();
            }
            for panel in reopened {
                workspace.set_visible(panel, true, None, false, row_permissions).unwrap();
            }
            let case = format!("{name}, group {group} first {group_first}, reopened {reopened:?}");
            assert_heights(&workspace, &[(1, 440.0), (2, 160.0), (3, 196.0)], &case);
        }
    }
}

/// Three rows nested below the canvas: closing the middle one leaves the row above it and the row below it alone.
#[test]
fn closing_the_middle_of_three_rows_keeps_the_others() {
    let lower = Node::split(Axis::Y, SplitSize::Ratio(0.5), tabs(&[3], 0), tabs(&[4], 0));
    let rows = Node::split(Axis::Y, SplitSize::Ratio(0.5), tabs(&[2], 0), lower);
    let root = Node::split(Axis::Y, SplitSize::Ratio(0.25), tabs(&[1], 0), rows);
    let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
    note(&workspace);
    // 200 for the canvas, 298 for the first row, 147 for each of the others.
    workspace.apply(Action::close(3), false, row_permissions).unwrap();
    assert_heights(&workspace, &[(1, 351.0), (2, 298.0), (4, 147.0)], "closed");
    workspace.set_visible(3, true, None, false, row_permissions).unwrap();
    assert_heights(&workspace, &[(1, 200.0), (2, 298.0), (3, 147.0), (4, 147.0)], "reopened");
}

/// Rows that no longer fit beside the canvas give way together: the canvas keeps its least height, also in its split,
/// so it grows with the window.
#[test]
fn a_row_reopened_in_a_smaller_window_leaves_the_canvas_its_least_height() {
    for (name, root) in row_nestings(tabs(&[2], 0), tabs(&[3], 0)) {
        let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
        note(&workspace);
        workspace.apply(Action::close(2), false, row_permissions).unwrap();
        // The other row takes most of the window, as when the window got lower.
        workspace.note_row_heights(0, ROW_AREA, ROW_GAP, vec![(1, 180.0, [120.0, f32::INFINITY]), (3, 620.0, [60.0, f32::INFINITY])]);
        workspace.set_visible(2, true, None, false, row_permissions).unwrap();
        // 676 is left for 160 and 620.
        let share = 676.0 / 780.0;
        assert_heights(&workspace, &[(1, 120.0), (2, 160.0 * share), (3, 620.0 * share)], name);
    }
}

/// A resize that no renderer has drawn yet counts for the close that follows it, and for the reopen.
#[test]
fn a_row_closed_after_an_undrawn_resize_keeps_the_resize() {
    let (_, root) = row_nestings(tabs(&[2], 0), tabs(&[3], 0)).into_iter().next_back().unwrap();
    let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
    note(&workspace);
    let resize = Action::resize_split(Vec::new(), SplitSize::FixedSecond(500.0));
    workspace.apply(resize, false, row_permissions).unwrap();
    workspace.apply(Action::close(2), false, row_permissions).unwrap();
    assert_heights(&workspace, &[(1, 604.0), (3, 196.0)], "closed");
    workspace.set_visible(2, true, None, false, row_permissions).unwrap();
    assert_heights(&workspace, &[(1, 300.0), (2, 300.0), (3, 196.0)], "reopened");
}

/// Two dock areas of different heights show clones of one workspace: an edit does not use the heights of the wrong one,
/// so a close leaves the canvas's split alone.
#[test]
fn heights_drawn_by_two_areas_resize_no_row() {
    let (_, root) = row_nestings(tabs(&[2], 0), tabs(&[3], 0)).into_iter().next_back().unwrap();
    let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
    note(&workspace);
    workspace.clone().note_row_heights(
        1,
        404.0,
        ROW_GAP,
        vec![(1, 218.0, [120.0, f32::INFINITY]), (2, 60.0, [60.0, f32::INFINITY]), (3, 118.0, [60.0, f32::INFINITY])],
    );
    workspace.apply(Action::close(2), false, row_permissions).unwrap();
    assert_heights(&workspace, &[(1, 440.0), (3, 360.0)], "closed");
}

/// One of two areas is no longer shown, since its viewport shows something else or closed: the heights of the one that
/// remains are used again. While both show, in one viewport or in two, they are not.
#[test]
fn an_area_no_longer_shown_leaves_the_heights_to_the_one_that_remains() {
    // With the frame the other viewport is in now.
    let cases: [(&str, u64, u64, Option<u64>, f32); 5] = [
        ("both shown", 0, 9, None, 440.0),
        ("gone", 0, 5, None, 604.0),
        ("another viewport, idle", 1, 5, Some(6), 440.0),
        ("another viewport without the area", 1, 5, Some(7), 604.0),
        ("another viewport, closed", 1, 5, None, 604.0),
    ];
    for (name, viewport, last, other_now, canvas) in cases {
        let (_, root) = row_nestings(tabs(&[2], 0), tabs(&[3], 0)).into_iter().next_back().unwrap();
        let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
        let open = [60.0, f32::INFINITY];
        workspace.note_row_heights(1, 404.0, ROW_GAP, vec![(1, 218.0, [120.0, f32::INFINITY]), (2, 60.0, open), (3, 118.0, open)]);
        workspace.note_area_shown(1, viewport, last, |_| None);
        note(&workspace);
        workspace.note_area_shown(0, 0, 10, |at| other_now.filter(|_| at == 1));
        workspace.apply(Action::close(2), false, row_permissions).unwrap();
        assert_heights(&workspace, &[(1, canvas)], name);
    }
}

/// Three rows below the canvas, closed with Close Panel or Close Group in any order and reopened in any order: every
/// height comes back, however the splits nest.
#[test]
fn three_rows_closed_and_reopened_in_any_order_keep_their_heights() {
    let split = |first, second, share| Node::split(Axis::Y, SplitSize::Ratio(share), first, second);
    let row = |panel: u32| tabs(&[panel], 0);
    let roots = [
        split(row(1), split(row(2), split(row(3), row(4), 0.4), 0.3), 0.4),
        split(split(split(row(1), row(2), 0.6), row(3), 0.7), row(4), 0.8),
        split(split(row(1), row(2), 0.6), split(row(3), row(4), 0.4), 0.6),
    ];
    let orders = [[2, 3, 4], [2, 4, 3], [3, 2, 4], [3, 4, 2], [4, 2, 3], [4, 3, 2]];
    let cases = orders.into_iter().flat_map(|closed| orders.map(|reopened| (closed, reopened)));
    for (index, root) in roots.iter().enumerate() {
        for ((closed, reopened), groups) in cases.clone().flat_map(|case| (0..8).map(move |groups| (case, groups))) {
            let mut workspace = Workspace::new(Layout::new(Some(root.clone()), Vec::new()));
            note(&workspace);
            let start = drawn_heights(&workspace);
            for (at, panel) in closed.into_iter().enumerate() {
                let close = if groups >> at & 1 == 1 { Action::close_group(panel) } else { Action::close(panel) };
                workspace.apply(close, false, row_permissions).unwrap();
            }
            for panel in reopened {
                workspace.set_visible(panel, true, None, false, row_permissions).unwrap();
            }
            for (panel, height) in start {
                let back = drawn_height(&workspace, panel);
                // A row at its least height on the way leaves a rest below a point.
                assert!((back - height).abs() < 1.0, "{index}: closed {closed:?} ({groups:03b}), reopened {reopened:?}: {panel} {height} to {back}");
            }
        }
    }
}

/// A row at its greatest height takes none of the room a closed group leaves, so the reopen takes nothing back from it.
#[test]
fn a_row_at_its_greatest_height_keeps_it_when_its_neighbour_reopens() {
    let (_, root) = row_nestings(tabs(&[2], 0), tabs(&[3], 0)).into_iter().next_back().unwrap();
    let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
    let (open, full) = ([60.0, f32::INFINITY], [60.0, 196.0]);
    workspace.note_row_heights(0, ROW_AREA, ROW_GAP, vec![(1, 440.0, [120.0, f32::INFINITY]), (2, 160.0, open), (3, 196.0, full)]);
    workspace.apply(Action::close_group(2), false, row_permissions).unwrap();
    workspace.note_row_heights(0, ROW_AREA, ROW_GAP, vec![(1, 604.0, [120.0, f32::INFINITY]), (3, 196.0, full)]);
    workspace.set_visible(2, true, None, false, row_permissions).unwrap();
    assert_heights(&workspace, &[(1, 440.0), (2, 160.0), (3, 196.0)], "reopened");
}

/// A row that grew into a closed row's room gives it back under a new name too.
#[test]
fn a_renamed_row_gives_a_reopened_row_its_room_back() {
    let (_, root) = row_nestings(tabs(&[2], 0), tabs(&[3], 0)).into_iter().next_back().unwrap();
    let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
    note(&workspace);
    workspace.apply(Action::close_group(2), false, row_permissions).unwrap();
    workspace.rename(&3, 99).unwrap();
    workspace.set_visible(2, true, None, false, row_permissions).unwrap();
    assert_heights(&workspace, &[(1, 440.0), (2, 160.0), (99, 196.0)], "reopened");
}

/// The two rows below the canvas, the first closed as a group so the second grows into its room, then the second closed.
fn grown_row_closed() -> Workspace<u32> {
    let (_, root) = row_nestings(tabs(&[2], 0), tabs(&[3], 0)).into_iter().next_back().unwrap();
    let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
    note(&workspace);
    workspace.apply(Action::close_group(2), false, row_permissions).unwrap();
    note(&workspace);
    workspace.apply(Action::close(3), false, row_permissions).unwrap();
    workspace
}

fn grown_of(workspace: &Workspace<u32>, panel: u32) -> Vec<u32> {
    let (_, location) = workspace.hidden().iter().find(|(p, _)| *p == panel).unwrap();
    location.grown.iter().map(|(row, _)| *row).collect()
}

/// A row that grew into a closed row's room is no longer named once it is forgotten, so a panel that takes its name
/// is not resized when the closed row returns.
#[test]
fn a_forgotten_row_is_no_longer_named_as_grown_into_a_closed_rows_room() {
    let mut workspace = grown_row_closed();
    assert_eq!(grown_of(&workspace, 2), [3]);
    workspace.forget_hidden(|panel| *panel == 9);
    assert_eq!(grown_of(&workspace, 2), [3]);
    workspace.forget_hidden(|panel| *panel == 3);
    assert!(workspace.hidden().iter().all(|(panel, _)| *panel != 3));
    assert_eq!(grown_of(&workspace, 2), Vec::<u32>::new());
}

/// Forgetting a row that is still shown also takes its share out of the closed row's record, and moves the revision: it
/// keeps its height when the closed row returns.
#[test]
fn a_forgotten_row_that_is_shown_keeps_its_height_when_the_closed_row_returns() {
    let (_, root) = row_nestings(tabs(&[2], 0), tabs(&[3], 0)).into_iter().next_back().unwrap();
    let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
    note(&workspace);
    workspace.apply(Action::close_group(2), false, row_permissions).unwrap();
    note(&workspace);
    let (grown, revision) = (drawn_height(&workspace, 3), workspace.revision());
    workspace.forget_hidden(|panel| *panel == 3);
    assert_ne!(workspace.revision(), revision);
    workspace.set_visible(2, true, None, false, row_permissions).unwrap();
    assert!((drawn_height(&workspace, 3) - grown).abs() < 0.5);
}

/// A reopened row with no heights drawn gives up no room, so the closed row that grew into it keeps its height.
#[test]
fn reopening_a_row_without_drawn_heights_leaves_the_height_of_a_closed_neighbour() {
    let workspace = grown_row_closed();
    let height_of = |workspace: &Workspace<u32>, panel: u32| workspace.hidden().iter().find(|(p, _)| *p == panel).unwrap().1.row_height;
    let before = height_of(&workspace, 3);
    let mut loaded: Workspace<u32> = serde_json::from_str(&serde_json::to_string(&workspace).unwrap()).unwrap();
    assert!(before.is_some());
    loaded.set_visible(2, true, None, false, row_permissions).unwrap();
    assert!(loaded.layout().contains(&2));
    assert_eq!(height_of(&loaded, 3), before);
}

/// When a reopened row does not fit, the rows below the canvas give way, not a row above it.
#[test]
fn a_row_above_the_canvas_keeps_its_height_when_a_reopened_row_does_not_fit() {
    let lower = Node::split(Axis::Y, SplitSize::FixedSecond(200.0), tabs(&[1], 0), tabs(&[3], 0));
    let root = Node::split(Axis::Y, SplitSize::FixedFirst(600.0), tabs(&[2], 0), lower);
    let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
    workspace.note_row_heights(
        0,
        1204.0,
        ROW_GAP,
        vec![(1, 396.0, [120.0, f32::INFINITY]), (2, 600.0, [60.0, f32::INFINITY]), (3, 200.0, [60.0, f32::INFINITY])],
    );
    workspace.apply(Action::close(3), false, row_permissions).unwrap();
    note(&workspace);
    workspace.set_visible(3, true, None, false, row_permissions).unwrap();
    assert_heights(&workspace, &[(1, 120.0), (2, 600.0), (3, 76.0)], "reopened");
}

/// A reconciled clone drawn with fewer panels leaves the workspace it came from its own heights.
#[test]
fn heights_drawn_for_a_reconciled_clone_do_not_replace_the_originals() {
    let (_, root) = row_nestings(tabs(&[2], 0), tabs(&[3], 0)).into_iter().next_back().unwrap();
    let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
    note(&workspace);
    let mut fewer = workspace.clone();
    fewer.reconcile(|panel| *panel != 3, row_permissions, &workspace);
    note(&fewer);
    workspace.apply(Action::close(3), false, row_permissions).unwrap();
    assert_heights(&workspace, &[(1, 640.0), (2, 160.0)], "closed");
    workspace.set_visible(3, true, None, false, row_permissions).unwrap();
    assert_heights(&workspace, &[(1, 440.0), (2, 160.0), (3, 196.0)], "reopened");
}

/// Canvas 1 over the rows 2, 3 and the tabs 5 and 6, with 3 closed as a group so that the row of 5 and 6 grew.
fn tabbed_row_grown() -> Workspace<u32> {
    let row = |panels: &[u32]| tabs(panels, 0);
    let lower = Node::split(Axis::Y, SplitSize::Ratio(0.5), row(&[3]), row(&[5, 6]));
    let rows = Node::split(Axis::Y, SplitSize::Ratio(0.3), row(&[2]), lower);
    let root = Node::split(Axis::Y, SplitSize::Ratio(0.4), row(&[1]), rows);
    let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
    let limits = |panel: u32| [if panel == 1 { 120.0 } else { 60.0 }, f32::INFINITY];
    let mut groups: Vec<_> = drawn_heights(&workspace).into_iter().map(|(panel, height)| (panel, height, limits(panel))).collect();
    groups.push((6, drawn_height(&workspace, 5), limits(6)));
    workspace.note_row_heights(0, ROW_AREA, ROW_GAP, groups);
    workspace.apply(Action::close_group(3), false, row_permissions).unwrap();
    assert_eq!(grown_of(&workspace, 3), [5, 6]);
    workspace
}

/// A row that grew into a closed row's room gives it back also after it lost a tab, got it back or gained another one.
#[test]
fn a_grown_row_whose_tabs_changed_gives_the_room_back() {
    let into_row = |panel| Action::open_at(panel, 5, DockPlacement::Tab { before: None });
    let cases: [(&str, Vec<Action<u32>>); 3] =
        [("closed", vec![Action::close(6)]), ("closed and back", vec![Action::close(6), Action::open(6, None)]), ("opened", vec![into_row(7)])];
    for (name, edits) in cases {
        let mut workspace = tabbed_row_grown();
        let (canvas, upper) = (drawn_height(&workspace, 1), drawn_height(&workspace, 2));
        let grown = drawn_height(&workspace, 5);
        for edit in edits {
            workspace.apply(edit, false, row_permissions).unwrap();
        }
        workspace.set_visible(3, true, None, false, row_permissions).unwrap();
        assert_heights(&workspace, &[(1, canvas), (2, upper)], name);
        let (back, left) = (drawn_height(&workspace, 3), drawn_height(&workspace, 5));
        assert!((back + ROW_GAP + left - grown).abs() < 0.01 && (back - left).abs() < 0.01, "{name}: {grown} is shared as {back} and {left}");
    }
}

/// A reopened row that cannot be set to its height, in an area too low for the canvas, gives up no room, so the closed
/// row that grew into it keeps its height.
#[test]
fn a_reopened_row_that_does_not_settle_leaves_the_height_of_a_closed_neighbour() {
    let mut workspace = grown_row_closed();
    let height_of = |workspace: &Workspace<u32>| workspace.hidden().iter().find(|(p, _)| *p == 3).unwrap().1.row_height;
    let before = height_of(&workspace);
    assert!(before.is_some());
    workspace.note_row_heights(0, 100.0, ROW_GAP, vec![(1, 100.0, [120.0, f32::INFINITY])]);
    workspace.set_visible(2, true, None, false, row_permissions).unwrap();
    assert!(workspace.layout().contains(&2));
    assert_eq!(height_of(&workspace), before);
}

/// A tab of a row that grew into a closed row's room moves to another row: the closed row's return resizes neither row,
/// since the row it moved to never got the room, and the row it left gives the room back.
#[test]
fn a_tab_moved_to_another_row_is_not_resized_when_the_closed_row_returns() {
    let tab = DockPlacement::Tab { before: None };
    let moves = [
        ("move panel", Action::move_panel(6, Target::at(2, tab.clone()))),
        ("open at", Action::open_at(6, 2, tab.clone())),
        ("restore", Action::restore(6, craft_behavior::dock::Location::new(Some(2), tab))),
    ];
    for (name, action) in moves {
        let mut workspace = tabbed_row_grown();
        workspace.apply(action, false, row_permissions).unwrap();
        assert_eq!(grown_of(&workspace, 3), [5], "{name}: only the tab that stayed is in the row that grew");
        let upper = drawn_height(&workspace, 2);
        workspace.set_visible(3, true, None, false, row_permissions).unwrap();
        let after = drawn_height(&workspace, 2);
        assert!((after - upper).abs() < 0.01, "{name}: the row the tab moved to keeps {upper}, is {after}");
    }
}

/// Two dock areas drew a workspace; an edit, whichever way, does not make the first area to draw again the only one, also
/// when the other one drew after the edit in the same frame: a close after it leaves the canvas's split alone.
#[test]
fn an_edit_keeps_the_heights_of_two_areas_apart() {
    type Edit = fn(&mut Workspace<u32>);
    // Each with the canvas's height and the first tab of the lower row after it.
    let edits: [(&str, f32, u32, Edit); 5] = [
        ("resize", 300.0, 3, |workspace| {
            workspace.apply(Action::resize_split(Vec::new(), SplitSize::FixedSecond(500.0)), false, row_permissions).unwrap();
        }),
        ("reorder", 440.0, 4, |workspace| {
            workspace.apply(Action::move_panel(4, Target::at(3, DockPlacement::Tab { before: Some(3) })), false, row_permissions).unwrap();
        }),
        ("activate", 440.0, 3, |workspace| {
            workspace.set_visible(2, true, None, false, row_permissions).unwrap();
        }),
        ("rename", 440.0, 99, |workspace| workspace.rename(&3, 99).unwrap()),
        ("reconcile", 440.0, 3, |workspace| {
            let hidden = vec![(9, craft_behavior::dock::Location::new(None, DockPlacement::Tab { before: None }))];
            let default = Workspace::from_parts(workspace.layout().clone(), hidden, Vec::new());
            workspace.reconcile(|_| true, row_permissions, &default);
            assert_eq!(workspace.hidden().len(), 1);
        }),
    ];
    for (name, canvas, third, edit) in edits {
        let (_, root) = row_nestings(tabs(&[2], 0), tabs(&[3, 4], 0)).into_iter().next_back().unwrap();
        let mut workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
        note(&workspace);
        workspace.note_area_shown(0, 0, 10, |_| None);
        let other = workspace.clone();
        other.note_row_heights(
            1,
            404.0,
            ROW_GAP,
            vec![(1, 218.0, [120.0, f32::INFINITY]), (2, 60.0, [60.0, f32::INFINITY]), (3, 118.0, [60.0, f32::INFINITY])],
        );
        other.note_area_shown(1, 0, 9, |_| None);
        edit(&mut workspace);
        other.note_area_shown(1, 0, 10, |_| None);
        // The first area draws again, the other has not yet.
        let fourth = if third == 4 { 3 } else { 4 };
        let open = [60.0, f32::INFINITY];
        workspace.note_row_heights(
            0,
            ROW_AREA,
            ROW_GAP,
            vec![(1, canvas, [120.0, f32::INFINITY]), (2, 160.0, open), (third, 196.0, open), (fourth, 196.0, open)],
        );
        workspace.note_area_shown(0, 0, 11, |_| None);
        workspace.apply(Action::close(2), false, row_permissions).unwrap();
        assert_heights(&workspace, &[(1, canvas), (third, 800.0 - canvas)], name);
    }
}

/// Whether the tree group showing `panel` has its tabs hidden.
fn tabs_hidden(layout: &Layout<u32>, panel: u32) -> bool {
    let place = layout.place(&panel).expect("the panel is placed");
    let path = place.tree_path().expect("the panel is in the tree");
    match node_at(layout.root.as_ref().expect("a root"), path) {
        Some(Node::Tabs { tabs_hidden, .. }) => *tabs_hidden,
        node => panic!("{node:?}"),
    }
}

/// A group whose tabs are hidden keeps them hidden when it moves to a split or to an edge of the tree.
#[test]
fn a_group_with_hidden_tabs_keeps_them_hidden_when_it_moves_to_a_split_or_an_edge() {
    let start = || {
        let column = Node::split(Axis::Y, SplitSize::Ratio(0.5), tabs(&[2], 0), tabs(&[3], 0));
        let root = Node::split(Axis::X, SplitSize::Ratio(0.5), tabs(&[1], 0), column);
        let mut layout = Layout::new(Some(root), Vec::new());
        layout.apply(Action::set_tabs_hidden(3, true)).unwrap();
        layout
    };
    for placement in [DockPlacement::Split(DockSide::End), DockPlacement::Edge(DockSide::Bottom)] {
        let mut layout = start();
        layout.apply(Action::move_group(3, Target::at(1, placement.clone()))).unwrap();
        assert!(tabs_hidden(&layout, 3), "{placement:?}: the moved group keeps its tabs hidden");
        assert!(!tabs_hidden(&layout, 1), "{placement:?}: the anchor's tabs stay shown");
    }
}

#[test]
fn hiding_tabs_requires_a_tab_group() {
    let mut layout = Layout::new(Some(Node::stack(vec![StackEntry::new(1)])), Vec::new());
    let before = layout.clone();
    for (panel, error) in [(2, DockError::MissingPanel), (1, DockError::InvalidPlacement)] {
        assert_eq!(layout.apply(Action::set_tabs_hidden(panel, true)), Err(error));
        assert_eq!(layout, before, "a refused action leaves the layout unchanged");
    }
}

#[test]
fn a_sized_split_drop_keeps_hidden_tabs_only_for_a_single_group() {
    for multiple in [false, true] {
        let root = Node::split(Axis::X, SplitSize::Ratio(0.5), tabs(&[1], 0), tabs(&[2], 0));
        let mut groups = vec![g(&[3, 4], 0)];
        if multiple {
            groups.push(g(&[5], 0));
        }
        let mut layout = Layout::new(Some(root), vec![Floating::stack(1, groups, window()).unwrap()]);
        layout.apply(Action::set_tabs_hidden(3, true)).unwrap();
        let placement = DockPlacement::split_sized(DockSide::Start, SplitSize::Ratio(0.5), SplitSize::Ratio(0.25));
        layout.apply(Action::move_window(3, Target::at(2, placement))).unwrap();
        assert!(layout.floating.is_empty(), "the window docked");
        let place = layout.place(&3).expect("the moved tabs are in the split");
        assert_eq!(layout.place(&4), Some(place.clone()), "the original group stays together");
        if multiple {
            assert_eq!(layout.place(&5), Some(place), "both groups merge into one tab strip");
        }
        assert_eq!(tabs_hidden(&layout, 3), !multiple, "only the original group keeps its hidden strip");
        assert!(!tabs_hidden(&layout, 2), "the anchor's strip stays visible");
    }
}

/// A split of the shown group of 1 and the group of 2 and 3, whose tabs are hidden.
fn hidden_beside_shown() -> Layout<u32> {
    let mut layout = Layout::new(Some(Node::split(Axis::X, SplitSize::Ratio(0.5), tabs(&[1], 0), tabs(&[2, 3], 0))), Vec::new());
    layout.apply(Action::set_tabs_hidden(2, true)).unwrap();
    layout
}

/// A tree group whose tabs are hidden keeps them hidden when its last panel closes and comes back, alone in the tree
/// too; a panel that joins a group takes the group's strip as it is.
#[test]
fn a_restored_tree_group_keeps_its_tabs_hidden() {
    let mut layout = hidden_beside_shown();
    layout.apply(Action::close(3)).unwrap();
    let original = layout.clone();
    let location = layout.location(&2).unwrap();
    layout.apply(Action::close(2)).unwrap();
    layout.restore(2, &location).unwrap();
    assert_eq!(layout, original, "the group comes back with its tabs hidden");
    assert!(layout.location(&1).unwrap().group.is_none(), "a tree group that shows its tabs saves no group state");

    let mut alone = Layout::new(Some(tabs(&[2], 0)), Vec::new());
    alone.apply(Action::set_tabs_hidden(2, true)).unwrap();
    let location = alone.location(&2).unwrap();
    let mut empty = Layout::new(None, Vec::new());
    empty.restore(2, &location).unwrap();
    assert_eq!(empty, alone, "the only group comes back with its tabs hidden");

    let mut joined = hidden_beside_shown();
    let location = joined.location(&3).unwrap();
    joined.apply(Action::close(3)).unwrap();
    joined.apply(Action::set_tabs_hidden(2, false)).unwrap();
    joined.restore(3, &location).unwrap();
    assert!(!tabs_hidden(&joined, 2), "the group shown meanwhile stays shown when the panel joins it");
}

/// Closed panels that come back through a hidden neighbour's place bring their own strip: the hidden group comes back
/// hidden, and a group that showed its tabs does not take the neighbour's hidden ones.
#[test]
fn a_panel_restored_at_a_hidden_neighbours_place_keeps_its_own_tabs_state() {
    let mut workspace = Workspace::new(hidden_beside_shown());
    workspace.apply(Action::close(2), false, allow).unwrap();
    workspace.apply(Action::close(3), false, allow).unwrap();
    workspace.set_visible(2, true, None, false, allow).unwrap();
    assert!(tabs_hidden(workspace.layout(), 2), "the hidden group comes back hidden");

    let right = Node::split(Axis::Y, SplitSize::Ratio(0.5), tabs(&[2], 0), tabs(&[3], 0));
    let mut layout = Layout::new(Some(Node::split(Axis::X, SplitSize::Ratio(0.5), tabs(&[1], 0), right)), Vec::new());
    layout.apply(Action::set_tabs_hidden(3, true)).unwrap();
    let mut workspace = Workspace::new(layout);
    workspace.apply(Action::close(2), false, allow).unwrap();
    workspace.apply(Action::close(3), false, allow).unwrap();
    workspace.set_visible(2, true, None, false, allow).unwrap();
    assert!(!tabs_hidden(workspace.layout(), 2), "the shown group does not take its neighbour's hidden tabs");
    workspace.set_visible(3, true, None, false, allow).unwrap();
    assert!(tabs_hidden(workspace.layout(), 3), "the neighbour comes back with its own");
}

#[test]
fn a_hidden_tab_group_reopens_through_a_closed_accordion_neighbor() {
    let right = Node::split(Axis::Y, SplitSize::Ratio(0.5), tabs(&[2], 0), Node::stack(vec![StackEntry::new(3)]));
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), tabs(&[1], 0), right);
    let mut layout = Layout::new(Some(root), Vec::new());
    layout.apply(Action::set_tabs_hidden(2, true)).unwrap();
    let mut workspace = Workspace::new(layout);

    workspace.apply(Action::close(2), false, allow).unwrap();
    workspace.apply(Action::close(3), false, allow).unwrap();
    workspace.set_visible(2, true, None, false, allow).unwrap();
    assert_eq!(workspace.layout().tabs_hidden(&2), Some(true));

    workspace.set_visible(3, true, None, false, allow).unwrap();
    let layout = workspace.layout();
    assert_eq!(layout.tabs_hidden(&2), Some(true));
    let place = layout.place(&3).expect("the accordion entry reopened");
    assert!(matches!(layout.node_of(&place), Some(Node::Stack { .. })));
}
