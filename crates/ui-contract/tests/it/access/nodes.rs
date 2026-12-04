//! Announcements.

use craft_ui::contract::announce;
use craft_ui::contract::{Politeness, Role as UiRole};
use craft_ui::testing::{Frames, trial};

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
