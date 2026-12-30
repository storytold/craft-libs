//! Announcements.

use craft_ui::contract::announce;
use craft_ui::contract::{Politeness, Props as _, Role as UiRole, Show as _};
use craft_ui::runtime::access::announce_focus_entry;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{FocusTarget, release_keyboard_now, request};
use craft_ui::testing::focus::is_focused;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::{Probe, Seen};
use egui::{Context, FullOutput, Id, Plugin, RepaintCause, Ui};
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

struct DiscardFirstPass(Arc<AtomicBool>);

impl Plugin for DiscardFirstPass {
    fn debug_name(&self) -> &'static str {
        "discard the first announcement pass"
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        if !self.0.swap(true, Ordering::Relaxed) {
            ui.ctx().request_discard("the first status does not apply");
        }
    }
}

struct DiscardFirstOutput(Arc<AtomicBool>);

impl Plugin for DiscardFirstOutput {
    fn debug_name(&self) -> &'static str {
        "discard the first announcement output"
    }

    fn output_hook(&mut self, _: &Context, output: &mut FullOutput) {
        if !self.0.swap(true, Ordering::Relaxed) {
            output.platform_output.request_discard_reasons.push(RepaintCause::new_reason(self.debug_name()));
        }
    }
}

// The same text announced in two frames in a row reads as a change both times, and a discarded pass that
// announces again adds nothing.
#[trial]
fn a_repeated_announcement_changes_the_status_text_and_a_discarded_pass_adds_nothing() {
    let mut frames = Frames::new();
    let mut said = Vec::new();
    for _ in 0..3 {
        frames.frame(vec![], |ui| {
            announce(ui.ctx(), "Saved", Politeness::Polite);
            announce(ui.ctx(), "Saved", Politeness::Polite);
        });
        let tree = frames.tree();
        let status = tree.with_role(UiRole::STATUS);
        said.push(tree.name_of(status[0]).map(str::to_owned));
        assert_eq!(craft_ui::runtime::frame::take_output(&frames.ctx).announcements, ["Saved"]);
    }
    assert!(said.windows(2).all(|pair| pair[0] != pair[1]), "{said:?}");
    assert!(said.iter().all(|text| text.as_deref().is_some_and(|text| text.starts_with("Saved") && !text.contains(". "))));
}

// The host may drop the tree of a frame that follows the last handed one closely, so the status node keeps an
// announcement in the frames after its own, with the same text, until a quarter second has passed.
#[trial]
fn the_status_node_keeps_an_announcement_for_the_frames_after_it() {
    fn status_text(frames: &mut Frames) -> Option<String> {
        let tree = frames.tree();
        let status = tree.with_role(UiRole::STATUS);
        tree.name_of(status[0]).map(str::to_owned)
    }
    let mut frames = Frames::new();
    frames.frame(vec![], |ui| announce(ui.ctx(), "Saved", Politeness::Polite));
    let first = status_text(&mut frames);
    assert_eq!(first.as_deref(), Some("Saved"));
    assert_eq!(craft_ui::runtime::frame::take_output(&frames.ctx).announcements, ["Saved"]);

    for _ in 0..3 {
        frames.advance(0.03);
        frames.frame(vec![], |_| {});
        assert_eq!(status_text(&mut frames), first, "a frame inside the hold writes the same text again");
        assert!(craft_ui::runtime::frame::take_output(&frames.ctx).announcements.is_empty());
    }

    frames.advance(0.03);
    frames.frame(vec![], |ui| announce(ui.ctx(), "Moved", Politeness::Polite));
    assert_eq!(status_text(&mut frames).as_deref(), Some("Saved. Moved"));

    frames.advance(0.3);
    frames.frame(vec![], |_| {});
    assert_eq!(status_text(&mut frames), None, "past the hold the status node is empty");
}

#[trial]
fn a_later_plugin_cannot_publish_focus_from_a_discarded_pass() {
    a_discard_keeps_only_the_presented_focus(false);
}

#[trial]
fn an_output_hook_cannot_publish_focus_from_a_discarded_pass() {
    a_discard_keeps_only_the_presented_focus(true);
}

/// A group reports the item with the focus, and the pass then moves the focus to another item: the first item is not
/// announced, since no frame shows the focus on it, and the second one is.
#[trial]
fn focus_that_moves_on_after_its_report_announces_only_where_it_went() {
    let mut frames = Frames::new();
    let group = Id::unique("announced group");
    let items = [Id::unique("left item"), Id::unique("entered item")];
    let seen = RefCell::new(Seen::default());
    let moves_on = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        for item in items {
            Probe::new(&seen).id(item).show(ui);
        }
        for (item, text) in items.into_iter().zip(["Left description", "Entered description"]) {
            if is_focused(ui.ctx(), item) {
                announce_focus_entry(ui.ctx(), group, item, Some(Label::Static(text)));
            }
        }
        if !ui.is_sizing_pass() && is_focused(ui.ctx(), items[0]) && moves_on.replace(false) {
            release_keyboard_now(ui.ctx());
            request(ui.ctx(), FocusTarget::Id(items[1]));
        }
    };
    frames.idle(3, &mut show);
    let _ = craft_ui::runtime::frame::take_output(&frames.ctx);
    moves_on.set(true);
    request(&frames.ctx, FocusTarget::Id(items[0]));
    frames.idle(4, &mut show);
    assert!(!moves_on.get(), "the first item had the focus for a moment");
    assert!(is_focused(&frames.ctx, items[1]), "the focus moved on");
    assert_eq!(craft_ui::runtime::frame::take_output(&frames.ctx).announcements, ["Entered description"]);
}

fn a_discard_keeps_only_the_presented_focus(late_output: bool) {
    let mut frames = Frames::new();
    let discarded = Arc::new(AtomicBool::new(false));
    if late_output {
        frames.ctx.add_plugin(DiscardFirstOutput(Arc::clone(&discarded)));
    } else {
        frames.ctx.add_plugin(DiscardFirstPass(Arc::clone(&discarded)));
    }
    let group = Id::unique("announcement focus group");
    let item = Id::unique("focused item");
    let show = |ui: &mut Ui| {
        let text = if discarded.load(Ordering::Relaxed) { "Accepted description" } else { "Discarded description" };
        announce_focus_entry(ui.ctx(), group, item, Some(Label::Static(text)));
    };
    frames.frame(vec![], show);
    frames.idle(1, show);

    assert_eq!(craft_ui::runtime::frame::take_output(&frames.ctx).announcements, ["Accepted description"]);
    let tree = frames.tree();
    let status = tree.with_role(UiRole::STATUS);
    assert_eq!(tree.name_of(status[0]), Some("Accepted description"));
}
