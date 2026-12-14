//! A memoized view's stable content must remain attached to the Ui that currently owns it.

use craft_ui::contract::MemoView;
use craft_ui::testing::{Frames, MemoRun, last_frame_memo_runs, trial};
use egui::{Rect, Ui, UiBuilder, Vec2};
use std::cell::Cell;

struct Shown {
    runs: Vec<MemoRun>,
    parent: egui::Id,
    scope: egui::Id,
}

fn leaf(_: &mut u8, ui: &mut Ui) {
    ui.label("Memo leaf");
}

fn frame(frames: &mut Frames, parent: usize, access: bool) -> Shown {
    // Match the hosted replay audit even when the caller's environment does not enable it.
    craft_ui::testing::audit_replays(&frames.ctx, true);
    let identity = Cell::new(None);
    frames.frame(vec![], |ui| {
        assert_eq!(ui.ctx().with_accesskit_parents(|_| ()).is_some(), access);
        // Equal scope, room and content props keep the memo key unchanged. A preceding sibling
        // changes only this Ui's unique identity, as changing an inspector's body can do.
        ui.skip_ahead_auto_ids(parent);
        let room = Rect::from_min_size(ui.cursor().min, Vec2::new(200.0, 100.0));
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt("same-scope")
                .max_rect(room)
                .accessibility_role(egui::accesskit::Role::Group)
                .accessibility_label(format!("Parent {parent}")),
        );
        identity.set(Some((child.unique_id(), child.scope_id())));
        MemoView::new("same-content", 0_u8, leaf).show(&mut child);
    });
    let (parent, scope) = identity.get().expect("the real parent Ui ran");
    let runs =
        last_frame_memo_runs(&frames.ctx).into_iter().filter(|(name, _, _)| *name == std::any::type_name::<u8>()).map(|(_, _, run)| run).collect();
    Shown { runs, parent, scope }
}

fn attached(frames: &mut Frames, parent: usize) {
    let tree = frames.tree();
    let update = tree.update();
    // egui's raw Label writes its text as value, not label (Response::fill_accesskit_node_from_widget_info).
    let (leaf, _) = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == egui::accesskit::Role::Label && node.value() == Some("Memo leaf"))
        .expect("the real label exists");
    let (parent_id, _) =
        update.nodes.iter().find(|(_, node)| node.label() == Some(format!("Parent {parent}").as_str())).expect("the current parent exists");
    let mut at = *leaf;
    let root = update.tree.as_ref().expect("a real tree").root;
    let mut saw_parent = false;
    for _ in 0..32 {
        saw_parent |= at == *parent_id;
        if at == root {
            assert!(saw_parent, "the leaf reaches the root through its current named owner");
            return;
        }
        at = update.nodes.iter().find(|(_, node)| node.children().contains(&at)).map(|(id, _)| *id).expect("the leaf's ancestry stays attached");
    }
    panic!("the leaf never reaches the tree root");
}

#[trial]
fn changed_access_parent_reruns_stable_memo_content_with_attached_ancestry() {
    let mut frames = Frames::new();
    frames.ctx.enable_accesskit();
    for _ in 0..3 {
        frame(&mut frames, 0, true);
        attached(&mut frames, 0);
    }
    let before = frame(&mut frames, 0, true);
    let changed = frame(&mut frames, 1, true);
    assert_ne!(before.parent, changed.parent, "the actual AccessKit parent identity changed");
    assert_eq!(before.scope, changed.scope, "the memo's scope identity stayed unchanged");
    assert_eq!(changed.runs, [MemoRun::Ran]);
    attached(&mut frames, 1);
    for _ in 0..3 {
        assert_eq!(frame(&mut frames, 1, true).runs, [MemoRun::Replayed]);
        attached(&mut frames, 1);
    }
}

#[trial]
fn stable_access_parent_keeps_replaying_stable_memo_content() {
    let mut frames = Frames::new();
    frames.ctx.enable_accesskit();
    for _ in 0..3 {
        frame(&mut frames, 0, true);
    }
    for _ in 0..3 {
        assert_eq!(frame(&mut frames, 0, true).runs, [MemoRun::Replayed]);
        attached(&mut frames, 0);
    }
}

#[trial]
fn changed_parent_without_accessibility_reruns_then_replays_stable_memo_content() {
    let mut frames = Frames::new();
    frames.ctx.disable_accesskit();
    for _ in 0..3 {
        frame(&mut frames, 0, false);
    }
    let before = frame(&mut frames, 0, false);
    let changed = frame(&mut frames, 1, false);
    assert_ne!(before.parent, changed.parent);
    assert_eq!(before.scope, changed.scope);
    assert_eq!(changed.runs, [MemoRun::Ran], "widget rects also have an owner without AccessKit");
    assert_eq!(frame(&mut frames, 1, false).runs, [MemoRun::Replayed], "the new stable parent still replays");
    assert!(frames.tree().update().nodes.is_empty());
}
