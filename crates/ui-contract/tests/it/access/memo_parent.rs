//! A memoized view's stable content must remain attached to the Ui that currently owns it.

use craft_ui::contract::MemoView;
use craft_ui::testing::{Frames, MemoRun, last_frame_memo_runs, trial};
use egui::{Rect, Ui, UiBuilder, Vec2};

fn leaf(_: &mut u8, ui: &mut Ui) {
    ui.label("Memo leaf");
}

fn frame(frames: &mut Frames, parent: usize, access: bool) -> Vec<MemoRun> {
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
        MemoView::new("same-content", 0_u8, leaf).show(&mut child);
    });
    last_frame_memo_runs(&frames.ctx).into_iter().filter(|(name, _, _)| *name == std::any::type_name::<u8>()).map(|(_, _, run)| run).collect()
}

fn attached(frames: &mut Frames, parent: usize) {
    let tree = frames.tree();
    let update = tree.update();
    let (leaf, _) = update.nodes.iter().find(|(_, node)| node.label() == Some("Memo leaf")).expect("the real label exists");
    let (parent_id, _) =
        update.nodes.iter().find(|(_, node)| node.label() == Some(format!("Parent {parent}").as_str())).expect("the current parent exists");
    let mut at = *leaf;
    for _ in 0..32 {
        if at == *parent_id {
            return;
        }
        at = update.nodes.iter().find(|(_, node)| node.children().contains(&at)).map(|(id, _)| *id).expect("the leaf's ancestry stays attached");
    }
    panic!("the leaf never reaches its current owner");
}

#[trial]
fn changed_access_parent_reruns_stable_memo_content_with_attached_ancestry() {
    let mut frames = Frames::new();
    frames.ctx.enable_accesskit();
    for _ in 0..3 {
        frame(&mut frames, 0, true);
        attached(&mut frames, 0);
    }
    assert_eq!(frame(&mut frames, 1, true), [MemoRun::Ran]);
    attached(&mut frames, 1);
    for _ in 0..3 {
        assert_eq!(frame(&mut frames, 1, true), [MemoRun::Replayed]);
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
        assert_eq!(frame(&mut frames, 0, true), [MemoRun::Replayed]);
        attached(&mut frames, 0);
    }
}

#[trial]
fn changed_parent_without_accessibility_keeps_replaying_stable_memo_content() {
    let mut frames = Frames::new();
    frames.ctx.disable_accesskit();
    for _ in 0..3 {
        frame(&mut frames, 0, false);
    }
    assert_eq!(frame(&mut frames, 1, false), [MemoRun::Replayed]);
    assert!(frames.tree().update().nodes.is_empty());
}
