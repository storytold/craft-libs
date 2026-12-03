//! Synthetic pointer passes on the shell's frame clock. No sleeping or real pointer input.

use super::{Aim, Reveal, Tracking};
use crate::runtime::env::RevealEdge;
use crate::runtime::frame::ChromeToggle;
use crate::shell::ScreenMode;
use egui::{Pos2, Rect, pos2};

const WINDOW: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 600.0));
const START: Pos2 = pos2(4.0, 200.0);
const END: Pos2 = pos2(796.0, 200.0);
const BODY: Pos2 = pos2(400.0, 200.0);

fn pass(reveal: &mut Reveal, screen: ScreenMode, pointer: Pos2, now: f64) -> Option<f64> {
    reveal.track(Tracking::new(true, true, true), Aim::new(Some(pointer), false, WINDOW, false), true, screen, now)
}

#[test]
fn passing_the_edge_cancels_show_and_dwell_is_specific_to_the_edge_and_mode() {
    let mut reveal = Reveal::default();
    let mode = ScreenMode::Standard;
    assert!(pass(&mut reveal, mode, START, 0.0).is_some(), "dwell needs a repaint while the pointer rests");
    assert!(pass(&mut reveal, mode, BODY, 0.4).is_none(), "leaving cancels the pending show");
    let _ = pass(&mut reveal, mode, START, 0.5);
    let _ = pass(&mut reveal, mode, START, 1.0);
    assert!(!reveal.edge(RevealEdge::Start), "a fresh visit does not inherit the first visit's time");
    assert!(pass(&mut reveal, mode, START, 1.17).is_none());
    assert!(reveal.edge(RevealEdge::Start));

    for screen in [ScreenMode::Standard, ScreenMode::FullScreen] {
        reveal.clear();
        let _ = pass(&mut reveal, screen, END, 2.0);
        let _ = pass(&mut reveal, screen, END, 2.675);
        assert_eq!(reveal.edge(RevealEdge::End), screen == ScreenMode::Standard, "the end edge waits longer in full screen");
        let _ = pass(&mut reveal, screen, END, 2.72);
        assert!(reveal.edge(RevealEdge::End));
    }
}

#[test]
fn returning_to_the_panel_cancels_hide_and_a_later_exit_gets_a_full_delay() {
    let mut reveal = Reveal::default();
    let mode = ScreenMode::Standard;
    let _ = pass(&mut reveal, mode, START, 0.0);
    let _ = pass(&mut reveal, mode, START, 0.7);
    let rail = Rect::from_min_max(pos2(0.0, 0.0), pos2(60.0, 600.0));
    let inside_panel = pos2(40.0, 200.0);
    reveal.record(vec![(RevealEdge::Start, rail)]);
    assert!(pass(&mut reveal, mode, BODY, 1.0).is_some(), "hide also needs a wake-up");
    let _ = pass(&mut reveal, mode, BODY, 1.7);
    assert!(reveal.edge(RevealEdge::Start));
    assert!(pass(&mut reveal, mode, inside_panel, 1.8).is_none());
    let _ = pass(&mut reveal, mode, BODY, 1.9);
    let _ = pass(&mut reveal, mode, BODY, 2.7);
    assert!(reveal.edge(RevealEdge::Start), "a new exit starts a new delay");
    let _ = pass(&mut reveal, mode, BODY, 2.8);
    assert!(!reveal.edge(RevealEdge::Start));
}

#[test]
fn explicit_reveal_remains_immediate_while_pointer_reveal_is_delayed() {
    let mut reveal = Reveal::default();
    let mode = ScreenMode::FullScreen;
    let _ = pass(&mut reveal, mode, START, 0.0);
    reveal.apply(&[ChromeToggle::Reveal(Some(RevealEdge::End))], true, true, false);
    assert!(pass(&mut reveal, mode, BODY, 0.1).is_none());
    assert!(reveal.edge(RevealEdge::End));
    assert!(!reveal.edge(RevealEdge::Start));
    reveal.apply(&[ChromeToggle::Panels], true, true, false);
    assert!(reveal.tab(), "Tab reveals the slots immediately");
    assert!(pass(&mut reveal, mode, START, 0.2).is_none());
    reveal.apply(&[ChromeToggle::Panels], true, true, false);
    assert!(pass(&mut reveal, mode, START, 1.0).is_some(), "old pointer dwell does not survive the explicit reveal");
    assert!(!reveal.edge(RevealEdge::Start));
}
