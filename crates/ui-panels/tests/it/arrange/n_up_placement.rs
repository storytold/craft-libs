//! The n-up layouts from one tab strip: the active document's pane keeps the rest, each other pane takes one document
//! from the end of the tab order (photocraft#16884). The expected panes are the reference application's, measured with
//! six documents W1..W6; panes are listed in reading order.

use craft_behavior::dock::{DocumentGroup, DocumentWindows};
use craft_ui::docking::{ArrangeCommands, ArrangeSpace, Arranged, arrange};
use craft_ui::testing::trial;

use super::AREA;

/// The docked groups and the floating windows given, one document each.
fn windows(docked: &[&[u32]], floating: &[u32]) -> DocumentWindows<u32> {
    let mut windows = DocumentWindows::default();
    windows.docked = docked.iter().enumerate().map(|(id, tabs)| DocumentGroup::new(id as u64, tabs.to_vec())).collect();
    windows.floating = floating.iter().enumerate().map(|(i, id)| (DocumentGroup::new((i + docked.len()) as u64, vec![*id]), AREA)).collect();
    windows
}

/// Runs `command` with `active` active and returns the panes' documents in reading order.
fn panes(mut windows: DocumentWindows<u32>, command: ArrangeCommands, active: u32) -> (Vec<Vec<u32>>, DocumentWindows<u32>) {
    let space = ArrangeSpace::new(AREA, AREA.size() * 0.5, 24.0, Some(active));
    assert_eq!(arrange(&mut windows, command, &space), Arranged::Windows);
    assert!(windows.floating.is_empty(), "{command:?}: nothing floats");
    assert_eq!(windows.arrangement, Some(command.arrangement()), "{command:?}: the document area shows the layout");
    (windows.docked.iter().map(|group| group.documents.clone()).collect(), windows)
}

const SIX: &[u32] = &[1, 2, 3, 4, 5, 6];

/// A layout, the strip it starts from and the panes it gives.
type Case = (ArrangeCommands, &'static [u32], &'static [&'static [u32]]);

#[trial]
fn each_layout_splits_documents_off_the_end_of_the_strip() {
    let cases: [Case; 7] = [
        (ArrangeCommands::ThreeUpVertical, SIX, &[&[1, 2, 3, 4], &[6], &[5]]),
        (ArrangeCommands::ThreeUpHorizontal, &[1, 3, 4, 5, 2, 6], &[&[1, 3, 4, 5], &[6], &[2]]),
        (ArrangeCommands::ThreeUpStacked, SIX, &[&[1, 2, 3, 4], &[6], &[5]]),
        // Top left, top right, bottom left, bottom right: the split-out documents go down each column.
        (ArrangeCommands::FourUp, SIX, &[&[1, 2, 3], &[5], &[6], &[4]]),
        (ArrangeCommands::SixUp, SIX, &[&[1], &[5], &[3], &[6], &[4], &[2]]),
        (ArrangeCommands::TwoUpHorizontal, SIX, &[&[1, 2, 3, 4, 5], &[6]]),
        (ArrangeCommands::TwoUpVertical, SIX, &[&[1, 2, 3, 4, 5], &[6]]),
    ];
    for (command, strip, expected) in cases {
        let (placed, windows) = panes(windows(&[strip], &[]), command, 1);
        assert_eq!(placed, expected, "{command:?} from the strip {strip:?}");
        assert_eq!(windows.docked[0].shown, Some(1), "{command:?}: the active W1 is shown in the first pane");
        for group in &windows.docked[1..] {
            assert_eq!(group.shown, group.documents.first().copied(), "{command:?}: every other pane shows its document");
        }
    }
}

#[trial]
fn the_active_document_stays_in_the_first_pane_and_is_never_split_out() {
    for (active, expected) in [(3, &[&[1, 2, 3, 4][..], &[6], &[5]]), (6, &[&[1, 2, 3, 6][..], &[5], &[4]])] {
        let (placed, windows) = panes(windows(&[SIX], &[]), ArrangeCommands::ThreeUpVertical, active);
        assert_eq!(placed, expected, "3-up Vertical with W{active} active");
        assert_eq!(windows.docked[0].shown, Some(active), "W{active} is shown in the first pane");
    }
}

#[trial]
fn documents_split_up_already_are_cut_into_even_runs_as_before() {
    // Three panes left by an earlier layout, then 2-up: joined, then cut in halves.
    let (placed, _) = panes(windows(&[&[1, 2], &[3, 4], &[5, 6]], &[]), ArrangeCommands::TwoUpVertical, 1);
    assert_eq!(placed, [vec![1, 2, 3], vec![4, 5, 6]]);
    // A floating window beside the strip, then 3-up: docked, then cut in thirds.
    let (placed, _) = panes(windows(&[&[1, 2, 3, 4, 5]], &[6]), ArrangeCommands::ThreeUpVertical, 1);
    assert_eq!(placed, [vec![1, 2], vec![3, 4], vec![5, 6]]);
}
