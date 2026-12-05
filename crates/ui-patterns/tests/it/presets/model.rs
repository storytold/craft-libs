//! The preset library's rules, the open-group state and the nesting rule, the panel menu and the file entries.

use craft_ui::patterns::presets::{GroupPath, PresetChange, PresetError, PresetFiles, PresetId, PresetKey, PresetLibrary, children_end};
use craft_ui::testing::trial;

type Key = PresetKey<PresetId>;

/// Root: Loose; A: Red, Green, folder Inner (Blue); B: Cyan; nesting 1.
fn sample() -> (PresetLibrary<u32>, [PresetId; 5]) {
    let mut lib = PresetLibrary::new().with_nesting(1);
    let root = GroupPath::root();
    let loose = lib.add(&root, "Loose", 0).unwrap();
    let a = lib.new_group(&root, "A").unwrap();
    let red = lib.add(&a, "Red", 1).unwrap();
    let green = lib.add(&a, "Green", 2).unwrap();
    let inner = lib.new_group(&a, "Inner").unwrap();
    let blue = lib.add(&inner, "Blue", 3).unwrap();
    let b = lib.new_group(&root, "B").unwrap();
    let cyan = lib.add(&b, "Cyan", 4).unwrap();
    (lib, [loose, red, green, blue, cyan])
}

/// The display position `target` has once `moved` and the rows inside them are taken out: the `to` a drop before it has.
fn before(lib: &PresetLibrary<u32>, moved: &[Key], target: &Key) -> usize {
    let rows = lib.rows();
    let mut gone = vec![false; rows.len()];
    for key in moved {
        let at = rows.iter().position(|row| row.key == *key).unwrap();
        gone[at..children_end(&rows, at)].fill(true);
    }
    rows.iter().zip(&gone).filter(|(_, gone)| !**gone).position(|(row, _)| row.key == *target).unwrap()
}

fn group_labels(lib: &PresetLibrary<u32>) -> Vec<String> {
    lib.rows().iter().filter(|row| row.is_group()).map(|row| row.label.clone()).collect()
}

/// A group dropped before another group becomes its sibling and takes its presets along; a drop past the end lands after
/// the last row, inside that row's group.
#[trial]
fn reordering_a_group_changes_its_parent_and_keeps_its_presets() {
    let (mut lib, [_loose, _red, _green, blue, _cyan]) = sample();
    let inner = PresetKey::group(["A", "Inner"]);
    let to = before(&lib, std::slice::from_ref(&inner), &PresetKey::group(["B"]));
    let changes = lib.reorder(std::slice::from_ref(&inner), to).unwrap();
    assert!(matches!(&changes[0], PresetChange::GroupMoved { from, to, .. } if from.names() == ["A", "Inner"] && to.names() == ["Inner"]));
    assert_eq!(lib.group_of(blue), Some(GroupPath::new(["Inner"])));
    assert_eq!(group_labels(&lib), ["A", "Inner", "B"]);

    let a = PresetKey::group(["A"]);
    let end = lib.rows().len();
    lib.reorder(std::slice::from_ref(&a), end).unwrap();
    assert!(lib.group(&GroupPath::new(["B", "A"])).is_some(), "after Cyan, which is in B");
}

/// The presets of a group, in order.
fn item_ids(lib: &PresetLibrary<u32>, path: &GroupPath) -> Vec<PresetId> {
    lib.group(path).map(|g| g.items.iter().map(|i| i.id).collect()).unwrap_or_default()
}

/// A key named twice moves its row once, in the place its first mention gives it; a preset inside a moved folder goes
/// with the folder.
#[trial]
fn a_reorder_moves_a_key_named_twice_once() {
    let (mut lib, [loose, red, green, blue, cyan]) = sample();
    let keys = [PresetKey::item(cyan), PresetKey::item(loose), PresetKey::item(cyan)];
    let to = before(&lib, &keys, &PresetKey::item(red));
    let changes = lib.reorder(&keys, to).unwrap();
    assert_eq!(changes.len(), 3, "{changes:?}");
    assert!(matches!(&changes[0], PresetChange::Moved { id, to, .. } if *id == cyan && to.names() == ["A"]));
    assert!(matches!(&changes[1], PresetChange::Moved { id, to, .. } if *id == loose && to.names() == ["A"]));
    assert_eq!(changes[2], PresetChange::Reordered(GroupPath::new(["A"])));
    assert_eq!(item_ids(&lib, &GroupPath::new(["A"])), [cyan, loose, red, green]);
    assert!(item_ids(&lib, &GroupPath::root()).is_empty());
    assert!(item_ids(&lib, &GroupPath::new(["B"])).is_empty());

    let (mut lib, _) = sample();
    let inner = PresetKey::group(["A", "Inner"]);
    let keys = [inner.clone(), PresetKey::item(blue), inner];
    let to = before(&lib, &keys, &PresetKey::group(["B"]));
    let changes = lib.reorder(&keys, to).unwrap();
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert!(matches!(&changes[0], PresetChange::GroupMoved { from, to, .. } if from.names() == ["A", "Inner"] && to.names() == ["Inner"]));
    assert_eq!(changes[1], PresetChange::Reordered(GroupPath::root()));
    assert_eq!(group_labels(&lib), ["A", "Inner", "B"]);
    assert_eq!(item_ids(&lib, &GroupPath::new(["Inner"])), [blue]);
}

/// A preset id or a group path the library does not have refuses the whole reorder, and nothing changes.
#[trial]
fn a_reorder_with_an_unknown_key_changes_nothing() {
    let (mut lib, [_loose, red, _green, _blue, cyan]) = sample();
    let kept = lib.clone();
    let keys = [PresetKey::item(cyan), PresetKey::item(PresetId::new(999))];
    let to = before(&lib, &keys[..1], &PresetKey::item(red));
    assert_eq!(lib.reorder(&keys, to), Err(PresetError::NoPreset));
    let keys = [PresetKey::item(cyan), PresetKey::group(["Nope"])];
    assert_eq!(lib.reorder(&keys, to), Err(PresetError::NoGroup));
    assert_eq!(lib, kept);
}

/// A saved library with two presets of one id, or two folders of one name side by side, keeps both through a reorder:
/// the first one moves and the other stays. A preset that only the second folder holds is refused with the whole move.
#[trial]
fn a_reorder_keeps_presets_and_folders_that_share_a_key() {
    let item = |id: u64, name: &str| serde_json::json!({ "id": id, "name": name, "value": 0 });
    let group = |name: &str, items: Vec<serde_json::Value>| serde_json::json!({ "name": name, "items": items, "groups": [] });
    let names = |lib: &PresetLibrary<u32>, path: &[&str]| -> Vec<String> {
        lib.group(&GroupPath::new(path.iter().copied())).map(|g| g.items.iter().map(|i| i.name.clone()).collect()).unwrap_or_default()
    };

    let saved = serde_json::json!({
        "root": { "name": "", "items": [], "groups": [group("A", vec![item(1, "X"), item(1, "Y"), item(2, "Z")])] },
        "nesting": 0,
        "next_id": 3,
    });
    let mut lib: PresetLibrary<u32> = serde_json::from_value(saved).unwrap();
    let end = lib.rows().len();
    lib.reorder(&[PresetKey::item(PresetId::new(1))], end).unwrap();
    assert_eq!(names(&lib, &["A"]), ["Y", "X", "Z"]);

    let folders = || vec![group("F", vec![item(1, "P")]), group("F", vec![item(2, "Q")]), group("G", vec![item(3, "R")])];
    let saved = serde_json::json!({ "root": { "name": "", "items": [], "groups": folders() }, "nesting": 1, "next_id": 4 });
    let mut lib: PresetLibrary<u32> = serde_json::from_value(saved).unwrap();
    let end = lib.rows().len();
    lib.reorder(&[PresetKey::group(["F"])], end).unwrap();
    assert_eq!(names(&lib, &["F"]), ["Q"]);
    assert_eq!(names(&lib, &["G", "F"]), ["P"]);
    assert_eq!(group_labels(&lib), ["F", "G", "F"]);

    // The path ["F"] names the first folder, which does not hold preset 2: the reorder is refused and nothing moves.
    let saved = serde_json::json!({ "root": { "name": "", "items": [], "groups": folders() }, "nesting": 1, "next_id": 4 });
    let mut lib: PresetLibrary<u32> = serde_json::from_value(saved).unwrap();
    let kept = lib.clone();
    let end = lib.rows().len();
    assert_eq!(lib.reorder(&[PresetKey::item(PresetId::new(1)), PresetKey::item(PresetId::new(2))], end), Err(PresetError::NoPreset));
    assert_eq!(lib, kept);
}

/// Source errors follow key order, even when an earlier valid key shares a source with a later missing preset.
#[trial]
fn a_reorder_reports_source_errors_in_key_order_without_changes() {
    let item = |id: u64| serde_json::json!({ "id": id, "name": format!("P{id}"), "value": 0 });
    let saved = serde_json::json!({
        "root": { "name": "", "items": [], "groups": [
            { "name": "F", "items": [item(1)], "groups": [] },
            { "name": "F", "items": [item(2)], "groups": [
                { "name": "Inner", "items": [item(3)], "groups": [] }
            ] },
            { "name": "Target", "items": [], "groups": [] }
        ] },
        "nesting": 1,
        "next_id": 4
    });
    let mut lib: PresetLibrary<u32> = serde_json::from_value(saved).unwrap();
    let kept = lib.clone();
    let target = GroupPath::new(["Target"]);
    for _ in 0..32 {
        for (ids, error) in [([1, 2, 3], PresetError::NoPreset), ([1, 3, 2], PresetError::NoGroup), ([3, 2, 1], PresetError::NoGroup)] {
            let keys: Vec<Key> = ids.into_iter().map(|id| PresetKey::item(PresetId::new(id))).collect();
            assert_eq!(lib.reorder_into(&keys, &target, usize::MAX), Err(error));
            assert_eq!(lib, kept);
        }
    }
}

/// Moving the first preset to an empty folder stops scanning the source after its first match.
#[trial]
fn a_reorder_of_an_early_preset_bounds_source_visits() {
    use craft_ui::patterns::presets::take_reorder_lookups;
    let visits = |count: usize| {
        let items: Vec<_> = (1..=count).map(|id| serde_json::json!({ "id": id, "name": format!("P{id}"), "value": 0 })).collect();
        let saved = serde_json::json!({
            "root": { "name": "", "items": items, "groups": [{ "name": "Target", "items": [], "groups": [] }] },
            "nesting": 0,
            "next_id": count + 1
        });
        let mut lib: PresetLibrary<u32> = serde_json::from_value(saved).unwrap();
        let target = GroupPath::new(["Target"]);
        let id = PresetId::new(1);
        take_reorder_lookups();
        lib.reorder_into(&[PresetKey::item(id)], &target, usize::MAX).unwrap();
        let visits = take_reorder_lookups();
        assert_eq!(item_ids(&lib, &target), [id]);
        assert_eq!(lib.group(&GroupPath::root()).unwrap().items.len(), count - 1);
        visits
    };
    let small = visits(32);
    let large = visits(1500);
    assert!(large <= 2 * small, "{large} visits for the large source, {small} for the small source");
}

/// A reorder of 750 of 1,500 presets in one group makes row visits and key comparisons that grow with the rows, not with
/// the rows times the presets moved.
#[trial]
fn a_reorder_of_many_presets_bounds_row_visits_and_key_comparisons() {
    use craft_ui::patterns::presets::take_reorder_lookups;
    const PRESETS: usize = 1500;
    let mut lib = PresetLibrary::new();
    let many = lib.new_group(&GroupPath::root(), "Many").unwrap();
    let ids: Vec<PresetId> = (0..PRESETS).map(|n| lib.add(&many, &format!("P{n}"), n as u32).unwrap()).collect();
    let rows = lib.rows().len();
    let moved: Vec<PresetId> = ids.iter().step_by(2).copied().collect();
    let keys: Vec<Key> = moved.iter().map(|id| PresetKey::item(*id)).collect();
    let last = PresetKey::item(ids[PRESETS - 1]);

    let to = before(&lib, &keys, &last);
    take_reorder_lookups();
    lib.reorder(&keys, to).unwrap();
    let lookups = take_reorder_lookups();
    assert!(lookups <= 16 * rows, "{lookups} row visits and key comparisons for {} keys in {rows} rows", keys.len());
    let stayed = ids.iter().skip(1).step_by(2).take(PRESETS / 2 - 1).copied();
    let expected: Vec<PresetId> = stayed.chain(moved.iter().copied()).chain([ids[PRESETS - 1]]).collect();
    assert_eq!(item_ids(&lib, &many), expected);

    lib.reorder_into(&keys, &many, 0).unwrap();
    let lookups = take_reorder_lookups();
    assert!(lookups <= 16 * rows, "{lookups} row visits and key comparisons for {} keys in {rows} rows", keys.len());
    let stayed = ids.iter().skip(1).step_by(2).copied();
    assert_eq!(item_ids(&lib, &many), stayed.chain(moved.iter().copied()).collect::<Vec<_>>());
}

/// Moving a chain of selected folders with many presets keeps descendant row visits proportional to the rows.
#[trial]
fn a_reorder_of_nested_folders_bounds_descendant_row_visits() {
    use craft_ui::patterns::presets::take_reorder_lookups;
    const FOLDERS: usize = 64;
    const PRESETS: usize = 128;
    let mut groups = Vec::new();
    for n in (0..FOLDERS).rev() {
        let items: Vec<_> =
            (0..PRESETS).map(|p| serde_json::json!({ "id": n * PRESETS + p + 1, "name": format!("P{n}_{p}"), "value": p as u32 })).collect();
        groups = vec![serde_json::json!({ "name": format!("Folder{n}"), "items": items, "groups": groups })];
    }
    groups.insert(0, serde_json::json!({ "name": "Target", "items": [], "groups": [] }));
    let saved = serde_json::json!({
        "root": { "name": "", "items": [], "groups": groups },
        "nesting": FOLDERS,
        "next_id": FOLDERS * PRESETS + 1
    });
    let mut lib: PresetLibrary<u32> = serde_json::from_value(saved).unwrap();
    let root = GroupPath::root();
    let target = root.child("Target");
    let mut source = root.clone();
    let mut keys: Vec<Key> = Vec::new();
    for n in 0..FOLDERS {
        source = source.child(format!("Folder{n}"));
        keys.push(PresetKey::Group(source.clone()));
    }
    let rows = lib.rows().len();
    take_reorder_lookups();
    let changes = lib.reorder_into(&keys, &target, usize::MAX).unwrap();
    let lookups = take_reorder_lookups();
    assert!(lookups <= 16 * rows, "{lookups} row visits and key comparisons for {} keys in {rows} rows", keys.len());
    assert!(lib.group(&root.child("Folder0")).is_none());
    assert_eq!(lib.rows().len(), rows);
    let deepest = (0..FOLDERS).fold(target.clone(), |path, n| path.child(format!("Folder{n}")));
    assert_eq!(lib.group(&deepest).unwrap().items.len(), PRESETS);
    assert_eq!(changes.len(), 2);
    assert!(matches!(&changes[0], PresetChange::GroupMoved { from, to, .. } if *from == root.child("Folder0") && *to == target.child("Folder0")));
    assert_eq!(changes[1], PresetChange::Reordered(target));
}

/// Moving deep presets and unrelated folders checks selected ancestors once per path and preserves key order.
#[trial]
fn a_reorder_of_deep_presets_bounds_selected_ancestor_lookups() {
    use craft_ui::patterns::presets::take_reorder_lookups;
    const FOLDERS: usize = 256;
    const PRESETS: usize = 256;
    let mut groups = Vec::new();
    for n in (0..FOLDERS).rev() {
        let items: Vec<_> = if n == FOLDERS - 1 {
            (1..=PRESETS).map(|id| serde_json::json!({ "id": id, "name": format!("P{id}"), "value": 0 })).collect()
        } else {
            Vec::new()
        };
        groups = vec![serde_json::json!({ "name": format!("Folder{n}"), "items": items, "groups": groups })];
        if n == FOLDERS - 1 {
            groups.push(serde_json::json!({ "name": "Sibling", "items": [], "groups": [] }));
        }
    }
    groups.insert(0, serde_json::json!({ "name": "Target", "items": [], "groups": [] }));
    groups.push(serde_json::json!({ "name": "Shallow", "items": [], "groups": [] }));
    let saved = serde_json::json!({
        "root": { "name": "", "items": [], "groups": groups },
        "nesting": FOLDERS,
        "next_id": PRESETS + 1
    });
    let mut lib: PresetLibrary<u32> = serde_json::from_value(saved).unwrap();
    let root = GroupPath::root();
    let target = root.child("Target");
    let source = (0..FOLDERS).fold(root.clone(), |path, n| path.child(format!("Folder{n}")));
    let sibling = source.parent().unwrap().child("Sibling");
    let shallow = root.child("Shallow");
    let moved: Vec<PresetId> = (1..=PRESETS).rev().map(|id| PresetId::new(id as u64)).collect();
    let mut keys: Vec<Key> = moved.iter().map(|id| PresetKey::item(*id)).collect();
    keys.extend([PresetKey::Group(sibling.clone()), PresetKey::Group(shallow.clone())]);
    // Preset source paths and selected folder paths bound the total ancestor walk length.
    let moved_path_names = PRESETS * source.depth() + sibling.depth() + shallow.depth();
    let rows = lib.rows().len();
    take_reorder_lookups();
    let changes = lib.reorder_into(&keys, &target, usize::MAX).unwrap();
    let lookups = take_reorder_lookups();
    assert!(lookups <= 16 * (rows + moved_path_names), "{lookups} row visits and key comparisons for {} keys in {rows} rows", keys.len());
    assert_eq!(item_ids(&lib, &target), moved);
    assert!(item_ids(&lib, &source).is_empty());
    assert!(lib.group(&sibling).is_none());
    assert!(lib.group(&shallow).is_none());
    assert_eq!(lib.rows().len(), rows);
    assert_eq!(lib.group(&root).unwrap().groups.iter().map(|group| group.name.as_str()).collect::<Vec<_>>(), ["Target", "Folder0"]);
    assert_eq!(lib.group(&target).unwrap().groups.iter().map(|group| group.name.as_str()).collect::<Vec<_>>(), ["Sibling", "Shallow"]);
    assert_eq!(changes.len(), moved.len() + 3);
    for (change, id) in changes.iter().zip(&moved) {
        assert!(matches!(change, PresetChange::Moved { id: moved_id, to, .. } if moved_id == id && *to == target), "{change:?}");
    }
    for (change, from) in changes.iter().skip(moved.len()).zip([&sibling, &shallow]) {
        assert!(matches!(change, PresetChange::GroupMoved { from: old, to, .. } if old == from && *to == target.child(from.name())), "{change:?}");
    }
    assert_eq!(changes.last(), Some(&PresetChange::Reordered(target)));
}

/// Moving one preset from each sibling folder keeps source lookups proportional to the rows.
#[trial]
fn a_reorder_from_many_folders_bounds_source_lookups() {
    use craft_ui::patterns::presets::take_reorder_lookups;
    let mut lib = PresetLibrary::new();
    let root = GroupPath::root();
    let target = lib.new_group(&root, "Target").unwrap();
    let ids: Vec<PresetId> = (0..500)
        .map(|n| {
            let source = lib.new_group(&root, &format!("Source{n}")).unwrap();
            lib.add(&source, &format!("P{n}"), n as u32).unwrap()
        })
        .collect();
    let rows = lib.rows().len();
    // Reverse key order to check that source positions do not determine the moved preset order.
    let moved: Vec<PresetId> = ids.into_iter().rev().collect();
    let keys: Vec<Key> = moved.iter().map(|id| PresetKey::item(*id)).collect();
    take_reorder_lookups();
    let changes = lib.reorder_into(&keys, &target, usize::MAX).unwrap();
    let lookups = take_reorder_lookups();
    assert!(lookups <= 16 * rows, "{lookups} row visits and key comparisons for {} keys in {rows} rows", keys.len());
    assert_eq!(item_ids(&lib, &target), moved);
    assert!(lib.group(&root).unwrap().groups.iter().skip(1).all(|group| group.items.is_empty()));
    assert_eq!(changes.len(), moved.len() + 1);
    for (change, id) in changes.iter().zip(&moved) {
        assert!(matches!(change, PresetChange::Moved { id: moved_id, to, .. } if moved_id == id && *to == target), "{change:?}");
    }
    assert_eq!(changes.last(), Some(&PresetChange::Reordered(target)));
}

/// Moving many sibling folders keeps folder lookups proportional to the rows and preserves key order and contents.
#[trial]
fn a_reorder_of_many_folders_bounds_folder_lookups() {
    use craft_ui::patterns::presets::take_reorder_lookups;
    let mut lib = PresetLibrary::new().with_nesting(1);
    let root = GroupPath::root();
    let target = lib.new_group(&root, "Target").unwrap();
    let mut sources: Vec<_> = (0..500)
        .map(|n| {
            let source = lib.new_group(&root, &format!("Source{n}")).unwrap();
            let id = lib.add(&source, &format!("P{n}"), n as u32).unwrap();
            (source, id)
        })
        .collect();
    sources.reverse();
    let rows = lib.rows().len();
    let keys: Vec<Key> = sources.iter().map(|(path, _)| PresetKey::Group(path.clone())).collect();
    take_reorder_lookups();
    let changes = lib.reorder_into(&keys, &target, usize::MAX).unwrap();
    let lookups = take_reorder_lookups();
    assert!(lookups <= 16 * rows, "{lookups} row visits and key comparisons for {} keys in {rows} rows", keys.len());
    assert_eq!(lib.group(&root).unwrap().groups.len(), 1);
    let moved = &lib.group(&target).unwrap().groups;
    assert_eq!(moved.len(), sources.len());
    for ((group, change), (from, id)) in moved.iter().zip(&changes).zip(&sources) {
        assert_eq!(group.name, from.name());
        assert_eq!(group.items.iter().map(|item| item.id).collect::<Vec<_>>(), [*id]);
        assert!(matches!(change, PresetChange::GroupMoved { from: old, to, .. } if old == from && *to == target.child(from.name())));
    }
    assert_eq!(changes.len(), sources.len() + 1);
    assert_eq!(changes.last(), Some(&PresetChange::Reordered(target)));
}

/// Moving one child from each parent and an earlier top-level folder keeps lookups proportional to the rows and
/// preserves key order and contents.
#[trial]
fn a_reorder_of_folders_from_many_parents_bounds_folder_lookups() {
    use craft_ui::patterns::presets::take_reorder_lookups;
    let visits = |count: usize| {
        let mut lib = PresetLibrary::new().with_nesting(1);
        let root = GroupPath::root();
        let target = lib.new_group(&root, "Target").unwrap();
        let top = lib.new_group(&root, "Top").unwrap();
        let top_id = lib.add(&top, "Top preset", 0).unwrap();
        let mut sources: Vec<_> = (0..count)
            .map(|n| {
                let parent = lib.new_group(&root, &format!("Parent{n}")).unwrap();
                let source = lib.new_group(&parent, &format!("Source{n}")).unwrap();
                let id = lib.add(&source, &format!("P{n}"), n as u32).unwrap();
                (source, id)
            })
            .collect();
        sources.push((top, top_id));
        sources.reverse();
        let rows = lib.rows().len();
        let keys: Vec<Key> = sources.iter().map(|(path, _)| PresetKey::Group(path.clone())).collect();
        take_reorder_lookups();
        let changes = lib.reorder_into(&keys, &target, usize::MAX).unwrap();
        let visits = take_reorder_lookups();
        assert!(visits <= 16 * rows, "{visits} row visits and key comparisons for {} keys in {rows} rows", keys.len());
        assert!(lib.group(&root).unwrap().groups.iter().skip(1).all(|group| group.groups.is_empty()));
        let moved = &lib.group(&target).unwrap().groups;
        assert_eq!(moved.len(), sources.len());
        for ((group, change), (from, id)) in moved.iter().zip(&changes).zip(&sources) {
            assert_eq!(group.name, from.name());
            assert_eq!(group.items.iter().map(|item| item.id).collect::<Vec<_>>(), [*id]);
            assert!(matches!(change, PresetChange::GroupMoved { from: old, to, .. } if old == from && *to == target.child(from.name())));
        }
        assert_eq!(changes.len(), sources.len() + 1);
        assert_eq!(changes.last(), Some(&PresetChange::Reordered(target)));
        visits
    };
    let small = visits(32);
    let large = visits(512);
    assert!(large <= 24 * small, "{large} visits for the large move, {small} for the small move");
}

/// Moving one folder does not index the contents of unrelated folders.
#[trial]
fn a_reorder_of_one_folder_bounds_unrelated_folder_visits() {
    use craft_ui::patterns::presets::take_reorder_lookups;
    let visits = |count: usize| {
        let mut lib = PresetLibrary::new().with_nesting(1);
        let root = GroupPath::root();
        let source = lib.new_group(&root, "Source").unwrap();
        let id = lib.add(&source, "P", 0).unwrap();
        let unrelated = lib.new_group(&root, "Unrelated").unwrap();
        for n in 0..count {
            lib.new_group(&unrelated, &format!("Folder{n}")).unwrap();
        }
        let target = lib.new_group(&root, "Target").unwrap();
        take_reorder_lookups();
        let changes = lib.reorder_into(&[PresetKey::Group(source.clone())], &target, usize::MAX).unwrap();
        let visits = take_reorder_lookups();
        assert!(lib.group(&source).is_none());
        assert_eq!(item_ids(&lib, &target.child("Source")), [id]);
        assert_eq!(lib.group(&unrelated).unwrap().groups.len(), count);
        assert_eq!(changes.len(), 2, "{changes:?}");
        assert!(matches!(&changes[0], PresetChange::GroupMoved { from, to, .. } if *from == source && *to == target.child("Source")));
        assert_eq!(changes[1], PresetChange::Reordered(target));
        visits
    };
    let small = visits(32);
    let large = visits(1500);
    assert!(large <= 2 * small, "{large} visits for the large unrelated folder, {small} for the small unrelated folder");
}

/// The panel menu checks the current view, enables Save… only as the files allow it for the selection, and its states
/// say the same as the per-command answers a host that draws the menu reads.
#[trial]
fn the_panel_menu_checks_the_view_and_gates_save_by_the_selection() {
    use craft_ui::patterns::presets::{PresetCommands, PresetPanelMenu, PresetView};
    use craft_ui::runtime::commands::CommandState;
    let files = PresetFiles::<u32>::new("styles", "Style Library", &["asl"]).export(|_| None).can_export(|selected| selected.is_some());
    let picked = 7;
    for selected in [None, Some(&picked)] {
        let menu = PresetPanelMenu::new(PresetView::List).new_group(true).files(&files).selected(selected);
        assert_eq!(menu.checked(PresetCommands::ListView), Some(true));
        assert_eq!(menu.checked(PresetCommands::GridView), Some(false));
        assert_eq!(menu.checked(PresetCommands::Save), None);
        assert_eq!(menu.enabled(PresetCommands::Save), selected.is_some());
        for (command, state) in menu.states() {
            let mut expected = CommandState::new().enabled(menu.enabled(command));
            if let Some(on) = menu.checked(command) {
                expected = expected.checked(on);
            }
            assert_eq!(state, expected, "{command:?}");
        }
    }
}
